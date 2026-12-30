use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::types::{Alignment, CaptionLine, Word};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Template {
    Anime,
    Am,
    Mp,
    Tk,
    /// lirikvid: video lagu penuh (bukan klip), jalur terpisah di vid.rs.
    Vid,
}

/// Parameter khusus lirikvid (render.js NimzzAI/fitur). `song` di JobSpec
/// tetap query mentah user; sisanya di sini supaya spec klip tidak berubah.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VidSpec {
    pub hd: bool,
    pub no_lyrics: bool,
    /// pushName pengirim, fallback artist bila judul kosong (JS: sender).
    #[serde(default)]
    pub sender: String,
    /// Audio kiriman user yang sudah ditulis plugin ke work dir.
    #[serde(default)]
    pub audio: Option<PathBuf>,
    /// Background foto user (reply/caption/tersimpan) di work dir.
    #[serde(default)]
    pub background: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobMode {
    Probe,
    Render,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSpec {
    pub template: Template,
    pub song: String,
    pub theme: String,
    pub start: f64,
    pub end: f64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub offset: f64,
    pub seed: u32,
    pub custom: bool,
    pub work_dir: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vid: Option<VidSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRequest {
    pub mode: JobMode,
    pub spec: JobSpec,
    pub images: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProbeData {
    pub song_title: String,
    pub lyric_title: Option<String>,
    pub artist: Option<String>,
    pub alignment: Alignment,
    pub words: Vec<Word>,
    pub captions: Vec<CaptionLine>,
    pub sync_ok: Option<f32>,
    pub need_images: usize,
    pub duration: f64,
    pub beats: Vec<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct JobResult {
    pub output: Option<PathBuf>,
    pub title: String,
    pub theme: String,
    pub source: String,
    pub sync_ok: Option<f32>,
    pub duration: f64,
    pub need_images: Option<usize>,
    pub probe_path: Option<PathBuf>,
    /// Field lirikvid (info render.js); default kosong untuk template klip.
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub has_lyrics: bool,
    #[serde(default)]
    pub lyrics_blocked: bool,
    #[serde(default)]
    pub lyrics_drift: f64,
    #[serde(default)]
    pub size: u64,
}

pub fn result_path(work_dir: &Path) -> PathBuf {
    work_dir.join("result.json")
}

pub fn request_path(work_dir: &Path) -> PathBuf {
    work_dir.join("request.json")
}

pub fn probe_path(work_dir: &Path) -> PathBuf {
    work_dir.join("probe.json")
}

pub fn write_result(work_dir: &Path, result: &JobResult) -> Result<(), String> {
    let path = result_path(work_dir);
    let data = serde_json::to_vec(result).map_err(|e| format!("serialize result: {e}"))?;
    std::fs::write(&path, data).map_err(|e| format!("write result {}: {e}", path.display()))
}

pub fn validate_spec(spec: &JobSpec) -> Result<(), String> {
    if spec.template == Template::Vid {
        // Jalur full-duration: batas klip 60 detik tidak berlaku, tapi
        // ukuran/fps dikunci persis JS (720p/1080p @30) supaya request
        // jahat tidak bisa memesan framebuffer raksasa.
        if !spec.offset.is_finite() || spec.vid.is_none() {
            return Err("request lirikvid tidak valid".to_string());
        }
        if !matches!((spec.width, spec.height), (1280, 720) | (1920, 1080)) || spec.fps != 30 {
            return Err("Ukuran video tidak valid".to_string());
        }
        return Ok(());
    }
    if !spec.start.is_finite()
        || !spec.end.is_finite()
        || !spec.offset.is_finite()
        || spec.start < 0.0
        || spec.end < 0.0
    {
        return Err("Format waktu salah, contoh: 00:40-01:20".to_string());
    }
    if spec.end <= spec.start {
        return Err("Format waktu salah, contoh: 00:40-01:20".to_string());
    }
    if spec.end - spec.start > 60.0 {
        return Err("Maksimal 60 detik".to_string());
    }
    if spec.width < 16 || spec.width > 8192 || spec.height < 16 || spec.height > 8192 {
        return Err("Ukuran video tidak valid".to_string());
    }
    if spec.fps == 0 || spec.fps > 240 {
        return Err("FPS tidak valid".to_string());
    }
    Ok(())
}

pub fn run_job_file(path: &Path) -> Result<(), String> {
    let raw = std::fs::read(path).map_err(|e| format!("read request {}: {e}", path.display()))?;
    let request: JobRequest =
        serde_json::from_slice(&raw).map_err(|e| format!("parse request: {e}"))?;
    validate_spec(&request.spec)?;
    let cfg = crate::pipeline::PipelineConfig::from_env();
    crate::pipeline::run_request(&request, &cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_request_fails_cleanly() {
        let dir = std::env::temp_dir().join(format!("oktz-lyric-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("bad.json");
        std::fs::write(&path, b"{\"mode\":\"probe\"}").unwrap();
        let err = run_job_file(&path).unwrap_err();
        assert!(
            err.contains("parse request") || err.contains("missing field"),
            "{err}"
        );
        let err2 = run_job_file(&dir.join("missing.json")).unwrap_err();
        assert!(err2.contains("read request"), "{err2}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_spec_rejects_bad_values() {
        let mut spec = JobSpec {
            template: Template::Anime,
            song: "s".into(),
            theme: "t".into(),
            start: 0.0,
            end: 2.0,
            width: 160,
            height: 90,
            fps: 30,
            offset: 0.0,
            seed: 1,
            custom: false,
            work_dir: std::path::PathBuf::from("/tmp"),
            vid: None,
        };
        assert!(validate_spec(&spec).is_ok());
        spec.start = -1.0;
        assert!(validate_spec(&spec).is_err());
        spec.start = 0.0;
        spec.end = f64::NAN;
        assert!(validate_spec(&spec).is_err());
        spec.end = 2.0;
        spec.width = 0;
        assert!(validate_spec(&spec).is_err());
    }
}
