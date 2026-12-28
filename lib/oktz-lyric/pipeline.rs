use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::align::{align_lyrics, trim_audio, verify_alignment};
use crate::audio::{analyze_beats, refine_words_onset};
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
use crate::scene::tk::{TkRenderer, make_plan as plan_tk};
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

fn resolve_binary_with(
    name: &str,
    env_candidates: &[&str],
    bin_dir: &Path,
    path_env: Option<&std::ffi::OsStr>,
) -> PathBuf {
    for candidate in env_candidates {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return p;
        }
    }
    let local = bin_dir.join(name);
    if local.is_file() {
        return std::fs::canonicalize(&local).unwrap_or(local);
    }
    if let Some(paths) = path_env {
        for dir in std::env::split_paths(paths) {
            let p = dir.join(name);
            if p.is_file() {
                return p;
            }
        }
    }
    PathBuf::from(name)
}

fn resolve_binary(name: &str, env_keys: &[&str]) -> PathBuf {
    let envs: Vec<String> = env_keys
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .filter(|v| !v.trim().is_empty())
        .collect();
    let refs: Vec<&str> = envs.iter().map(String::as_str).collect();
    let path_env = std::env::var_os("PATH");
    resolve_binary_with(name, &refs, Path::new("bin"), path_env.as_deref())
}

impl PipelineConfig {
    pub fn from_env() -> Self {
        Self {
            ffmpeg: resolve_binary("ffmpeg", &["OTKZ_FFMPEG_PATH", "FFMPEG_PATH"]),
            yt_dlp: resolve_binary("yt-dlp", &["OTKZ_YTDLP_PATH", "YTDLP_PATH"]),
            gallery_dl: resolve_binary("gallery-dl", &["GALLERYDL_PATH"]),
            python: resolve_binary("python3", &["LYRICS_PYTHON"]),
            max_send_bytes: 15 * 1024 * 1024,
        }
    }
}

/// Baris yang nyanyiannya tumpang tindih rentang [from, to): baris
/// mulai sebelum `to` dan baris berikutnya mulai setelah `from`.
/// Untuk alignment lyrictk dengan pre-roll: teks yang dikasih ke
/// aligner harus cocok dengan isi audio, bukan baris 10 detik
/// sebelumnya yang dipaksa masuk ke awal potongan (menggeser semua
/// timestamp kata sesudahnya).
fn lrc_overlapping(lrc: &Lyrics, from: f64, to: f64) -> Option<Lyrics> {
    let lines: Vec<_> = lrc
        .lines
        .iter()
        .enumerate()
        .filter(|(i, l)| {
            let next = lrc.lines.get(i + 1).map(|n| n.time).unwrap_or(l.time + 4.0);
            l.time < to && next > from
        })
        .map(|(_, l)| l.clone())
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
        // lyrictk tidak memakai gambar sama sekali, tidak pernah probe
        Template::Tk => 0,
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

fn align_or_lrc(
    python: &Path,
    part: &Path,
    lrc: Option<&Lyrics>,
    dir: &Path,
    start: f64,
    fast_fallback: bool,
) -> Result<(Alignment, Option<f32>), String> {
    match align_lyrics(python, part, lrc, dir, start) {
        Ok(aligned) => {
            let (lines, ok) = verify_alignment(&aligned, lrc, fast_fallback);
            Ok((
                Alignment {
                    lang: aligned.lang,
                    lines,
                },
                ok,
            ))
        }
        Err(e) => {
            let Some(lrc) = lrc else {
                return Err(e);
            };
            tracing::warn!(error = %e, "alignment AI gagal; pakai timing LRC");
            let text = lrc
                .lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let empty = Alignment {
                lang: crate::align::detect_lang(&text),
                lines: Vec::new(),
            };
            let (lines, _) = verify_alignment(&empty, Some(lrc), fast_fallback);
            Ok((
                Alignment {
                    lang: empty.lang,
                    lines,
                },
                Some(-1.0),
            ))
        }
    }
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
        (alignment, sync_ok) = align_or_lrc(
            &cfg.python,
            &part,
            lrc_wide.as_ref(),
            dir,
            spec.start,
            false,
        )?;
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
        Template::Tk => 0,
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
    Tk(TkRenderer),
}

impl Renderer {
    fn render(&mut self, t: f64) -> Result<&[u8], String> {
        match self {
            Renderer::Anime(r) => r.render_frame(t),
            Renderer::Am(r) => r.render_frame(t),
            Renderer::Mp(r) => r.render_frame(t),
            Renderer::Tk(r) => r.render_frame(t),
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
        if spec.template == Template::Tk {
            // Pre-roll 2.5 detik sebelum klip: aligner dapat konteks
            // suara sebelum kata pertama klip, dan hanya baris yang
            // benar-benar terdengar di rentang itu yang dialign.
            // Tanpa ini baris sebelum klip dipaksa masuk ke awal
            // potongan dan timestamp kata jadi telat, parah di
            // audio cepat. Encode tetap dari spec.start persis.
            let preroll = spec.start.min(2.5);
            let align_start = spec.start - preroll;
            let part = trim_audio(&cfg.ffmpeg, &audio, align_start, spec.end, dir)?;
            let lrc_align = song
                .lyr
                .as_ref()
                .and_then(|l| lrc_overlapping(l, align_start, spec.end));
            if song.lyr.is_some() && lrc_align.is_none() {
                // Ada lirik tapi tidak ada yang terdengar di rentang ini:
                // jangan diam-diam jatuh ke transcribe/halusinasi.
                return Err("Tidak ada lirik di rentang waktu itu, coba rentang lain".into());
            }
            (alignment, sync_ok) = align_or_lrc(
                &cfg.python,
                &part,
                lrc_align.as_ref(),
                dir,
                align_start,
                true,
            )?;
        } else {
            let part = trim_audio(&cfg.ffmpeg, &audio, spec.start, spec.end, dir)?;
            (alignment, sync_ok) = align_or_lrc(
                &cfg.python,
                &part,
                lrc_wide.as_ref(),
                dir,
                spec.start,
                false,
            )?;
        }
    }
    let processor = TextProcessor::new();
    let mut built = if spec.template == Template::Tk {
        processor.build_words_kinetic(
            &alignment.lines,
            alignment.lang.as_deref(),
            spec.start,
            spec.end,
            spec.offset,
        )
    } else {
        processor.build_words(
            &alignment.lines,
            alignment.lang.as_deref(),
            spec.start,
            spec.end,
            spec.offset,
        )
    };
    if built.words.is_empty() {
        return Err("Tidak ada lirik di rentang waktu itu, coba rentang lain".into());
    }
    let beat = analyze_beats(&cfg.ffmpeg, &audio, spec.start, spec.end - spec.start)?;
    let duration = beat.duration;
    if spec.template == Template::Tk {
        // Koreksi bias timestamp alignment dengan onset audio nyata
        // sebelum lead-in adaptif tempo di plan.
        refine_words_onset(&mut built.words, &beat.env, beat.hop_s);
    }
    if duration <= 0.0 {
        return Err("Rentang waktu melewati durasi lagu".into());
    }
    let (prepared, source) = if spec.template == Template::Tk {
        // lyrictk murni tipografi: tidak ada gambar tema/custom
        (Vec::new(), String::new())
    } else if spec.custom {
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
        (set.prepared, set.source)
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
            let hook_title = song
                .lyr
                .as_ref()
                .map(|l| l.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| song.title.clone());
            let plan = plan_am(
                &built.words,
                &built.captions,
                duration,
                images.len(),
                spec.seed,
                &hook_title,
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
        Template::Tk => {
            // kata hook diambil dari judul lirik (JS: song.lyr?.title || song.title)
            let hook_title = song
                .lyr
                .as_ref()
                .map(|l| l.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| song.title.clone());
            let plan = plan_tk(
                &built.words,
                duration,
                &hook_title,
                spec.seed,
                width,
                height,
            );
            Renderer::Tk(TkRenderer::new(plan)?)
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
    let title = if spec.template == Template::Tk {
        song.title.clone()
    } else {
        song.lyr
            .as_ref()
            .map(|l| l.title.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| song.title.clone())
    };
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
    fn lrc_overlapping_only_lines_heard_in_range() {
        let lrc = Lyrics {
            title: "t".into(),
            artist: "a".into(),
            duration: Some(30.0),
            lines: vec![
                crate::input::LrcLine {
                    time: 0.0,
                    text: "jauh sebelum".into(),
                },
                crate::input::LrcLine {
                    time: 6.0,
                    text: "sebelum klip".into(),
                },
                crate::input::LrcLine {
                    time: 9.0,
                    text: "masuk klip".into(),
                },
                crate::input::LrcLine {
                    time: 12.0,
                    text: "di klip".into(),
                },
                crate::input::LrcLine {
                    time: 20.0,
                    text: "sesudah".into(),
                },
            ],
        };
        // klip 10-15, pre-roll dari 7.5: baris 6 (nyanyi 6-9) terdengar
        // di pre-roll, baris 0 tidak, baris 20 di luar
        let got = lrc_overlapping(&lrc, 7.5, 15.0).unwrap();
        let texts: Vec<&str> = got.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["sebelum klip", "masuk klip", "di klip"]);
    }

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
    fn resolves_binary_env_bin_and_path() {
        let root = std::env::temp_dir().join(format!("oktz-lyric-bin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("bin");
        let path_dir = root.join("path");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&path_dir).unwrap();
        let env_bin = root.join("custom-yt");
        let path_bin = path_dir.join("yt-dlp");
        let local_bin = bin.join("yt-dlp");
        std::fs::write(&env_bin, b"x").unwrap();
        std::fs::write(&path_bin, b"x").unwrap();
        std::fs::write(&local_bin, b"x").unwrap();

        assert_eq!(
            resolve_binary_with("yt-dlp", &[env_bin.to_str().unwrap()], &bin, None),
            env_bin
        );
        assert_eq!(
            resolve_binary_with("yt-dlp", &[], &bin, None),
            std::fs::canonicalize(&local_bin).unwrap()
        );
        std::fs::remove_file(&local_bin).unwrap();
        assert_eq!(
            resolve_binary_with("yt-dlp", &[], &bin, Some(path_dir.as_os_str())),
            path_bin
        );
        assert_eq!(
            resolve_binary_with("nope", &[], &bin, Some(path_dir.as_os_str())),
            PathBuf::from("nope")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn align_falls_back_to_lrc_when_stable_ts_missing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("oktz-lyric-align-fb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let py = dir.join("fake-python");
        std::fs::write(
            &py,
            "#!/bin/sh\necho \"ModuleNotFoundError: No module named 'stable_whisper'\" >&2\nexit 1\n",
        )
        .unwrap();
        let mut perm = std::fs::metadata(&py).unwrap().permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&py, perm).unwrap();
        let part = dir.join("part.mp3");
        std::fs::write(&part, b"x").unwrap();
        let lrc = Lyrics {
            title: "t".into(),
            artist: "a".into(),
            duration: Some(10.0),
            lines: vec![
                crate::input::LrcLine {
                    time: 1.0,
                    text: "abc".into(),
                },
                crate::input::LrcLine {
                    time: 3.0,
                    text: "de".into(),
                },
            ],
        };
        let (al, ok) = align_or_lrc(&py, &part, Some(&lrc), &dir, 0.0, false).unwrap();
        assert_eq!(al.lines.len(), 2);
        assert_eq!(al.lines[0].chars.len(), 3);
        assert_eq!(ok, Some(-1.0));
        assert!((al.lines[0].chars[0][0] - 1.0).abs() < 1e-6);
        let err = align_or_lrc(&py, &part, None, &dir, 0.0, false).unwrap_err();
        assert!(err.contains("stable-ts"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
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
