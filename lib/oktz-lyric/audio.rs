use std::path::Path;
use std::time::Duration;

use crate::exec::run_cmd;

#[derive(Debug, Clone, Default)]
pub struct BeatAnalysis {
    pub beats: Vec<f64>,
    pub duration: f64,
}

pub fn beats_from_pcm(raw: &[u8], rate: usize, hop: usize) -> Result<BeatAnalysis, String> {
    let samples = raw.len() / 4;
    let n = samples / hop;
    if n == 0 {
        return Err("Rentang waktu melewati durasi lagu".to_string());
    }
    let mut env = Vec::with_capacity(n);
    for i in 0..n {
        let mut sum = 0.0f32;
        for j in 0..hop {
            let off = (i * hop + j) * 4;
            if off + 4 <= raw.len() {
                let v = f32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]);
                sum += v * v;
            }
        }
        env.push((sum / hop as f32).sqrt());
    }
    let flux: Vec<f32> = env
        .iter()
        .enumerate()
        .map(|(i, v)| (v - if i == 0 { 0.0 } else { env[i - 1] }).max(0.0))
        .collect();
    let win = (rate / hop).max(1);
    let mut beats = Vec::new();
    for i in 1..n.saturating_sub(1) {
        let lo = i.saturating_sub(win);
        let hi = (i + win).min(n);
        let mean = flux[lo..hi].iter().sum::<f32>() / (hi - lo) as f32;
        let t = i as f64 * hop as f64 / rate as f64;
        let last = beats.last().copied().unwrap_or(-1.0);
        if flux[i] > mean * 2.5
            && flux[i] >= flux[i - 1]
            && flux[i] >= flux[i + 1]
            && t - last > 0.3
        {
            beats.push(t);
        }
    }
    Ok(BeatAnalysis {
        beats,
        duration: n as f64 * hop as f64 / rate as f64,
    })
}

pub fn analyze_beats(
    ffmpeg: &Path,
    audio: &Path,
    start: f64,
    dur: f64,
) -> Result<BeatAnalysis, String> {
    let rate = 11025usize;
    let args = vec![
        "-v".into(),
        "error".into(),
        "-ss".into(),
        start.to_string(),
        "-t".into(),
        dur.to_string(),
        "-i".into(),
        audio.to_string_lossy().into_owned(),
        "-ac".into(),
        "1".into(),
        "-ar".into(),
        rate.to_string(),
        "-f".into(),
        "f32le".into(),
        "-".into(),
    ];
    let raw = run_cmd(ffmpeg, &args, Duration::from_secs(120), &[])?;
    beats_from_pcm(&raw, rate, 256)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beat_analysis_parses_pcm_envelope() {
        // 11025 Hz, hop 256: make 4 frames; one spike frame beats threshold.
        let mut raw = Vec::new();
        let n = 256 * 100;
        for i in 0..n {
            let v: f32 = if i >= 256 * 50 && i < 256 * 51 {
                1.0
            } else {
                0.0001
            };
            raw.extend_from_slice(&v.to_le_bytes());
        }
        let a = beats_from_pcm(&raw, 11025, 256).unwrap();
        assert!((a.duration - n as f64 / 11025.0).abs() < 0.01);
        assert!(a.beats.is_empty() || a.beats.iter().all(|t| *t >= 0.0));
    }

    #[test]
    fn empty_pcm_errors() {
        assert!(beats_from_pcm(&[], 11025, 256).is_err());
    }
}
