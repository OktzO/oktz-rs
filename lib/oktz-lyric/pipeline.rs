use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::align::{align_lyrics, trim_audio, verify_alignment};
use crate::audio::analyze_beats;
use crate::camera::Pose;
use crate::encode::{FrameEncoder, fit_size_fallback};
use crate::images::{PreparedImage, list_custom_images, resolve_theme_images};
use crate::job::{
    JobMode, JobRequest, JobResult, JobSpec, ProbeData, Template, probe_path, write_result,
};
use crate::plan::slots_for_am;
use crate::scene::FontSet;
use crate::scene::am::{AmRenderer, plan_am};
use crate::scene::anime::{AnimeRenderer, plan_anime};
use crate::scene::mp::{MpRenderer, plan_mp};
use crate::song::{Lyrics, ResolvedSong, download_audio, http_agent, resolve_song};
use crate::text::TextProcessor;
use crate::types::Alignment;

#[derive(Debug, Clone)]
pub struct PipelineConfig {
    pub ffmpeg: PathBuf,
    pub yt_dlp: PathBuf,
    pub gallery_dl: PathBuf,
    pub python: PathBuf,
    pub max_send_bytes: u64,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            ffmpeg: PathBuf::from("ffmpeg"),
            yt_dlp: PathBuf::from("yt-dlp"),
            gallery_dl: PathBuf::from("gallery-dl"),
            python: PathBuf::from("python3"),
            max_send_bytes: 15 * 1024 * 1024,
        }
    }
}

impl PipelineConfig {
    pub fn from_env() -> Self {
        let mut c = Self::default();
        if let Ok(v) = std::env::var("FFMPEG_PATH").or_else(|_| std::env::var("OTKZ_FFMPEG_PATH")) {
            if !v.trim().is_empty() {
                c.ffmpeg = PathBuf::from(v);
            }
        }
        if let Ok(v) = std::env::var("YTDLP_PATH") {
            if !v.trim().is_empty() {
                c.yt_dlp = PathBuf::from(v);
            }
        }
        if let Ok(v) = std::env::var("GALLERYDL_PATH") {
            if !v.trim().is_empty() {
                c.gallery_dl = PathBuf::from(v);
            }
        }
        if let Ok(v) = std::env::var("LYRICS_PYTHON") {
            if !v.trim().is_empty() {
                c.python = PathBuf::from(v);
            }
        }
        c
    }
}

fn filter_lrc(lrc: &Lyrics, start: f64, end: f64, wide: bool) -> Option<Lyrics> {
    let lines: Vec<_> = lrc
        .lines
        .iter()
        .filter(|l| {
            if wide {
                l.time < end && l.time + 10.0 > start
            } else {
                l.time >= start && l.time < end - 0.5
            }
        })
        .cloned()
        .collect();
    if lines.is_empty() {
        None
    } else {
        Some(Lyrics {
            lines,
            ..lrc.clone()
        })
    }
}

pub fn compute_probe_need(
    template: Template,
    lrc: Option<&Lyrics>,
    start: f64,
    end: f64,
    aligned_lines: usize,
) -> usize {
    match template {
        Template::Anime => {
            let n = match lrc {
                Some(l) if !l.lines.is_empty() => l.lines.len(),
                _ => aligned_lines,
            };
            n.clamp(1, 15)
        }
        Template::Am => {
            let starts: Vec<f64> = match lrc {
                Some(l) if !l.lines.is_empty() => l
                    .lines
                    .iter()
                    .filter(|x| x.time >= start && x.time < end - 0.5)
                    .map(|x| x.time)
                    .collect(),
                _ => {
                    let n = ((end - start) / 4.0).ceil().max(1.0) as usize;
                    (0..n).map(|i| start + i as f64 * 4.0).collect()
                }
            };
            slots_for_am(&starts)
        }
        Template::Mp => {
            let starts: Vec<f64> = match lrc {
                Some(l) if !l.lines.is_empty() => l
                    .lines
                    .iter()
                    .filter(|x| x.time >= start && x.time < end - 0.5)
                    .map(|x| x.time)
                    .collect(),
                _ => {
                    let n = ((end - start) / 4.0).ceil().max(1.0) as usize;
                    (0..n).map(|i| start + i as f64 * 4.0).collect()
                }
            };
            crate::plan::slots_for_mp(&starts, Some(end))
        }
    }
}

fn find_audio(dir: &Path) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with("audio") && !n.ends_with(".part") {
            return Some(e.path());
        }
    }
    None
}

fn load_song(dir: &Path) -> Option<ResolvedSong> {
    let raw = std::fs::read(dir.join("song.json")).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn save_song(dir: &Path, song: &ResolvedSong) {
    if let Ok(data) = serde_json::to_vec(song) {
        let _ = std::fs::write(dir.join("song.json"), data);
    }
}

fn load_probe(dir: &Path) -> Option<ProbeData> {
    let raw = std::fs::read(probe_path(dir)).ok()?;
    serde_json::from_slice(&raw).ok()
}

pub fn run_probe(spec: &JobSpec, cfg: &PipelineConfig) -> Result<ProbeData, String> {
    let dir = &spec.work_dir;
    std::fs::create_dir_all(dir).map_err(|e| format!("create work dir: {e}"))?;
    let agent = http_agent(Duration::from_secs(20));
    let song = if let Some(s) = load_song(dir) {
        s
    } else {
        let s = resolve_song(&agent, &cfg.yt_dlp, &spec.song)?;
        save_song(dir, &s);
        s
    };
    let lrc_wide = song
        .lyr
        .as_ref()
        .and_then(|l| filter_lrc(l, spec.start, spec.end, true));
    if song.lyr.is_some() && lrc_wide.is_none() {
        return Err("Tidak ada lirik di rentang waktu itu, coba rentang lain".into());
    }
    let lrc_count = song
        .lyr
        .as_ref()
        .and_then(|l| filter_lrc(l, spec.start, spec.end, false));
    let mut alignment = Alignment::default();
    let mut words = Vec::new();
    let mut captions = Vec::new();
    let mut sync_ok = None;
    let mut duration = spec.end - spec.start;
    let mut beats = Vec::new();
    let need_alignment = spec.template == Template::Anime && lrc_wide.is_none();
    if need_alignment {
        let audio = match find_audio(dir) {
            Some(a) => a,
            None => download_audio(&cfg.yt_dlp, &song.url, dir)?,
        };
        let part = trim_audio(&cfg.ffmpeg, &audio, spec.start, spec.end, dir)?;
        let aligned = align_lyrics(&cfg.python, &part, lrc_wide.as_ref(), dir, spec.start)?;
        let (lines, ok) = verify_alignment(&aligned, lrc_wide.as_ref());
        alignment = Alignment {
            lang: aligned.lang.clone(),
            lines,
        };
        sync_ok = ok;
        let built = TextProcessor::new().build_words(
            &alignment.lines,
            alignment.lang.as_deref(),
            spec.start,
            spec.end,
            0.0,
        );
        words = built.words;
        captions = built.captions;
        let beat = analyze_beats(&cfg.ffmpeg, &audio, spec.start, spec.end - spec.start)?;
        duration = beat.duration;
        beats = beat.beats;
    }
    let need_images = match spec.template {
        Template::Anime => compute_probe_need(
            Template::Anime,
            lrc_wide.as_ref(),
            spec.start,
            spec.end,
            alignment.lines.len(),
        ),
        Template::Am => {
            compute_probe_need(Template::Am, lrc_count.as_ref(), spec.start, spec.end, 0)
        }
        Template::Mp => {
            compute_probe_need(Template::Mp, lrc_count.as_ref(), spec.start, spec.end, 0)
        }
    };
    let title = song
        .lyr
        .as_ref()
        .map(|l| l.title.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| song.title.clone());
    let data = ProbeData {
        song_title: song.title.clone(),
        lyric_title: song.lyr.as_ref().map(|l| l.title.clone()),
        artist: song.lyr.as_ref().map(|l| l.artist.clone()),
        alignment,
        words,
        captions,
        sync_ok,
        need_images,
        duration,
        beats,
    };
    let pp = probe_path(dir);
    std::fs::write(&pp, serde_json::to_vec(&data).map_err(|e| e.to_string())?)
        .map_err(|e| format!("tulis probe.json: {e}"))?;
    let res = JobResult {
        output: None,
        title,
        theme: spec.theme.clone(),
        source: String::new(),
        sync_ok,
        duration,
        need_images: Some(need_images),
        probe_path: Some(pp),
    };
    write_result(dir, &res)?;
    Ok(data)
}

enum Renderer {
    Anime(AnimeRenderer),
    Am(AmRenderer),
    Mp(MpRenderer),
}

impl Renderer {
    fn render(&mut self, t: f64) -> Result<&[u8], String> {
        match self {
            Renderer::Anime(r) => r.render_frame(t),
            Renderer::Am(r) => r.render_frame(t),
            Renderer::Mp(r) => r.render_frame(t),
        }
    }
}

pub fn run_render(
    spec: &JobSpec,
    req: &JobRequest,
    cfg: &PipelineConfig,
) -> Result<JobResult, String> {
    let dir = &spec.work_dir;
    std::fs::create_dir_all(dir).map_err(|e| format!("create work dir: {e}"))?;
    let agent = http_agent(Duration::from_secs(20));
    let song = if let Some(s) = load_song(dir) {
        s
    } else {
        let s = resolve_song(&agent, &cfg.yt_dlp, &spec.song)?;
        save_song(dir, &s);
        s
    };
    let lrc_wide = song
        .lyr
        .as_ref()
        .and_then(|l| filter_lrc(l, spec.start, spec.end, true));
    if song.lyr.is_some() && lrc_wide.is_none() {
        return Err("Tidak ada lirik di rentang waktu itu, coba rentang lain".into());
    }
    let audio = match find_audio(dir) {
        Some(a) => a,
        None => download_audio(&cfg.yt_dlp, &song.url, dir)?,
    };
    let probe = load_probe(dir);
    let mut alignment = Alignment::default();
    let mut sync_ok = None;
    if let Some(p) = &probe {
        if !p.alignment.lines.is_empty() {
            alignment = p.alignment.clone();
            sync_ok = p.sync_ok;
        }
    }
    if alignment.lines.is_empty() {
        let part = trim_audio(&cfg.ffmpeg, &audio, spec.start, spec.end, dir)?;
        let aligned = align_lyrics(&cfg.python, &part, lrc_wide.as_ref(), dir, spec.start)?;
        let (lines, ok) = verify_alignment(&aligned, lrc_wide.as_ref());
        alignment = Alignment {
            lang: aligned.lang.clone(),
            lines,
        };
        sync_ok = ok;
    }
    let built = TextProcessor::new().build_words(
        &alignment.lines,
        alignment.lang.as_deref(),
        spec.start,
        spec.end,
        spec.offset,
    );
    if built.words.is_empty() {
        return Err("Tidak ada lirik di rentang waktu itu, coba rentang lain".into());
    }
    let beat = analyze_beats(&cfg.ffmpeg, &audio, spec.start, spec.end - spec.start)?;
    let duration = beat.duration;
    if duration <= 0.0 {
        return Err("Rentang waktu melewati durasi lagu".into());
    }
    let (prepared, source) = if spec.custom {
        if req.images.is_empty() {
            return Err("Gambar custom kosong".into());
        }
        (list_custom_images(&req.images)?, "Custom".to_string())
    } else {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let set = resolve_theme_images(
            &spec.theme,
            spec.width,
            spec.height,
            dir,
            &agent,
            &cfg.gallery_dl,
            &cwd,
        )?;
        let mut imgs = Vec::new();
        for f in &set.files {
            imgs.push(crate::images::prepare_image(f, 1600)?);
        }
        (imgs, set.source)
    };
    let (width, height, fps) = (spec.width.max(16), spec.height.max(16), spec.fps.max(1));
    let images: Vec<PreparedImage> = prepared;
    let renderer = match spec.template {
        Template::Anime => {
            let plan = plan_anime(
                &built.words,
                &built.captions,
                &beat.beats,
                duration,
                spec.seed,
                spec.custom,
                images.len(),
                width,
                height,
            );
            Renderer::Anime(AnimeRenderer::new(
                plan, images, FontSet, width, height, fps,
            )?)
        }
        Template::Am => {
            let plan = plan_am(
                &built.words,
                &built.captions,
                duration,
                images.len(),
                spec.seed,
                width,
                height,
            );
            Renderer::Am(AmRenderer::new(plan, images, FontSet, width, height, fps)?)
        }
        Template::Mp => {
            let plan = plan_mp(
                &built.words,
                &built.captions,
                duration,
                images.len(),
                spec.seed,
                width,
                height,
            );
            Renderer::Mp(MpRenderer::new(plan, images, FontSet, width, height, fps)?)
        }
    };
    let out = dir.join("out.mp4");
    let enc_cfg = crate::encode::EncodeConfig {
        width,
        height,
        fps,
        duration,
        audio: audio.clone(),
        start: spec.start,
        out: out.clone(),
        max_send_bytes: cfg.max_send_bytes,
    };
    let mut enc = FrameEncoder::spawn(&cfg.ffmpeg, enc_cfg)?;
    let total = (duration * fps as f64).floor().max(1.0) as usize;
    let mut renderer = renderer;
    for f in 0..total {
        let t = f as f64 / fps as f64;
        let frame = renderer.render(t)?;
        enc.write_frame(frame)?;
    }
    enc.finish()?;
    fit_size_fallback(&cfg.ffmpeg, &out, duration, cfg.max_send_bytes)?;
    let title = song
        .lyr
        .as_ref()
        .map(|l| l.title.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| song.title.clone());
    let res = JobResult {
        output: Some(out),
        title,
        theme: spec.theme.clone(),
        source,
        sync_ok,
        duration,
        need_images: None,
        probe_path: probe.as_ref().map(|_| probe_path(dir)),
    };
    write_result(dir, &res)?;
    Ok(res)
}

pub fn sweep_stale_job_dirs(root: &Path, max_age: Duration) {
    crate::process::sweep_stale_job_dirs(root, max_age);
}

pub fn run_request(request: &JobRequest, cfg: &PipelineConfig) -> Result<(), String> {
    let dir = &request.spec.work_dir;
    std::fs::create_dir_all(dir).map_err(|e| format!("create work dir: {e}"))?;
    match request.mode {
        JobMode::Probe => {
            run_probe(&request.spec, cfg)?;
        }
        JobMode::Render => {
            run_render(&request.spec, request, cfg)?;
        }
    }
    Ok(())
}

#[allow(dead_code)]
fn _keep(_: Pose) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::align::aligned_from_lrc;

    #[test]
    fn compute_probe_need_uses_lrc_and_fallback() {
        let lrc = Lyrics {
            title: "t".into(),
            artist: "a".into(),
            duration: Some(10.0),
            lines: vec![
                crate::input::LrcLine {
                    time: 1.0,
                    text: "a".into(),
                },
                crate::input::LrcLine {
                    time: 3.0,
                    text: "b".into(),
                },
                crate::input::LrcLine {
                    time: 5.0,
                    text: "c".into(),
                },
            ],
        };
        assert_eq!(
            compute_probe_need(Template::Anime, Some(&lrc), 0.0, 10.0, 0),
            3
        );
        assert_eq!(compute_probe_need(Template::Anime, None, 0.0, 10.0, 4), 4);
        assert!(compute_probe_need(Template::Am, None, 0.0, 8.0, 0) >= 1);
        assert!(compute_probe_need(Template::Mp, Some(&lrc), 0.0, 10.0, 0) >= 1);
    }

    #[test]
    fn aligned_from_lrc_is_usable() {
        let lrc = vec![crate::input::LrcLine {
            time: 0.0,
            text: "abc".into(),
        }];
        let a = aligned_from_lrc(&lrc);
        assert_eq!(a.lines[0].chars.len(), 3);
    }
}
