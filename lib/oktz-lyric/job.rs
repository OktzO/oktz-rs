use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::types::{Alignment, CaptionLine, Word};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Template {
    Anime,
    Am,
    Mp,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobResult {
    pub output: Option<PathBuf>,
    pub title: String,
    pub theme: String,
    pub source: String,
    pub sync_ok: Option<f32>,
    pub duration: f64,
    pub need_images: Option<usize>,
    pub probe_path: Option<PathBuf>,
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

pub fn run_job_file(path: &Path) -> Result<(), String> {
    let raw = std::fs::read(path).map_err(|e| format!("read request {}: {e}", path.display()))?;
    let request: JobRequest =
        serde_json::from_slice(&raw).map_err(|e| format!("parse request: {e}"))?;
    if request.spec.end <= request.spec.start {
        return Err("Format waktu salah, contoh: 00:40-01:20".to_string());
    }
    if request.spec.end - request.spec.start > 60.0 {
        return Err("Maksimal 60 detik".to_string());
    }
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
}
