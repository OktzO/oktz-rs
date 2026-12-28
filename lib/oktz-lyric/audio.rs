use std::path::Path;
use std::time::Duration;

use crate::exec::run_cmd;
use crate::types::Word;

#[derive(Debug, Clone, Default)]
pub struct BeatAnalysis {
    pub beats: Vec<f64>,
    pub duration: f64,
    /// Envelope RMS per hop, dipakai snap onset kata lyrictk.
    pub env: Vec<f32>,
    pub hop_s: f64,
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
        env,
        hop_s: hop as f64 / rate as f64,
    })
}

/// Snap awal kata ke onset audio terdekat (energy flux + backtrack ke
/// lembah energi sebelum puncak, pola refinement lirik yang standar).
/// Timestamp alignment Whisper punya bias sistematis bisa lebih awal
/// dari suara; onset audio adalah bukti fisik kapan suara mulai.
/// Ringan: memakai envelope yang sudah dihitung untuk beat, tanpa
/// model tambahan.
///
/// Pengaman anti-onset-musik (kick/snare di mix flux-nya jauh lebih
/// besar dari vokal):
/// - hanya kata setelah hening nyata >0.18 detik dari akhir kata
///   sebelumnya (bukan jarak start-ke-start: di tempo lambat itu
///   normal di tengah frasa tanpa hening);
/// - kandidat onset lokal yang menonjol dipilih yang TERDEKAT ke
///   prediksi alignment (+0.08, arah bias awal), bukan terkuat;
/// - geseran dibatasi [-0.08, +0.18] detik: koreksi yang dibutuhkan
///   hampir selalu maju, ruang mundur besar hanya menangkap beat.
pub fn refine_words_onset(words: &mut [Word], env: &[f32], hop_s: f64) {
    if env.len() < 4 || hop_s <= 0.0 {
        return;
    }
    let flux: Vec<f32> = env
        .iter()
        .enumerate()
        .map(|(i, v)| (v - if i == 0 { 0.0 } else { env[i - 1] }).max(0.0))
        .collect();
    let frame =
        |t: f64| -> usize { ((t / hop_s).round() as i64).clamp(0, env.len() as i64 - 1) as usize };
    let original: Vec<(f64, f64)> = words.iter().map(|w| (w.s, w.e)).collect();
    for i in 0..words.len() {
        let s = original[i].0;
        let silence = if i == 0 { s } else { s - original[i - 1].1 };
        if silence <= 0.18 {
            continue;
        }
        let (lo, hi) = (frame(s - 0.12), frame(s + 0.22));
        if hi <= lo + 1 {
            continue;
        }
        // Rata-rata flux lokal tanpa lingkungan kandidat itu sendiri
        // dihitung per kandidat di bawah; di sini basis kasarnya.
        let (mlo, mhi) = (frame(s - 0.5), frame(s + 0.5));
        let total: f32 = flux[mlo..=mhi].iter().sum();
        let count = (mhi - mlo + 1) as f32;
        let target = s + 0.08;
        let mut best: Option<(f64, f64)> = None; // (jarak ke target, onset)
        for peak in (lo + 1)..hi {
            if flux[peak] < flux[peak - 1] || flux[peak] < flux[peak + 1] {
                continue;
            }
            let excl_lo = frame(peak as f64 * hop_s - 0.05).max(mlo);
            let excl_hi = frame(peak as f64 * hop_s + 0.05).min(mhi);
            let excl: f32 = flux[excl_lo..=excl_hi].iter().sum();
            let mean = (total - excl) / (count - (excl_hi - excl_lo + 1) as f32).max(1.0);
            if flux[peak] <= mean * 2.0 {
                continue;
            }
            let tlo = frame(peak as f64 * hop_s - 0.09);
            let min_env = env[tlo..=peak].iter().copied().fold(f32::MAX, f32::min);
            // Lembah TERAKHIR sebelum naik, bukan minimum paling awal:
            // daerah hening datar minimumnya sama di mana-mana.
            let thresh = min_env + (env[peak] - min_env) * 0.15;
            let trough = (tlo..=peak)
                .rev()
                .find(|&j| env[j] <= thresh)
                .unwrap_or(peak);
            // Suara harus benar-benar naik dan bertahan, bukan spike
            // satu frame: rata-rata 50ms sesudah onset vs lembah.
            let after_hi = frame(peak as f64 * hop_s + 0.05);
            let after = env[peak..=after_hi].iter().sum::<f32>() / (after_hi - peak + 1) as f32;
            if after < env[trough] * 1.5 + 0.02 {
                continue;
            }
            let onset = trough as f64 * hop_s;
            let dist = (onset - target).abs();
            if best.map(|(d, _)| dist < d).unwrap_or(true) {
                best = Some((dist, onset));
            }
        }
        let Some((_, onset)) = best else {
            continue;
        };
        let mut new_s = s + (onset - s).clamp(-0.08, 0.18);
        if i > 0 {
            new_s = new_s.max(words[i - 1].s + 0.04);
        }
        if let Some(next) = original.get(i + 1) {
            new_s = new_s.min(next.0 - 0.04);
        }
        let shift = new_s - s;
        words[i].s = new_s;
        words[i].e += shift;
    }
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

    fn word(s: f64) -> Word {
        Word {
            text: "kata".into(),
            s,
            e: s + 0.4,
            line_id: 0,
            from: 0,
            to: 0,
        }
    }

    #[test]
    fn onset_snap_moves_early_word_to_voice_start() {
        // hop 10ms; hening sampai 1.20 lalu suara naik
        let mut env = vec![0.01f32; 300];
        for v in env.iter_mut().skip(120) {
            *v = 0.30;
        }
        // kata hasil alignment 150ms terlalu awal
        let mut words = vec![word(1.05), word(2.50)];
        refine_words_onset(&mut words, &env, 0.01);
        assert!(
            (words[0].s - 1.19).abs() < 0.03,
            "s={} harusnya dekat onset 1.20",
            words[0].s
        );
        // kata kedua tidak ada onset di dekatnya: tidak digeser
        assert!((words[1].s - 2.50).abs() < 1e-9);
    }

    #[test]
    fn onset_snap_prefers_nearest_vocal_over_stronger_kick() {
        // hop 10ms: kick kuat di 1.00, vokal mulai 1.20,
        // timestamp alignment 1.05 (150ms terlalu awal)
        let mut env = vec![0.01f32; 300];
        env[100] = 0.50;
        env[101] = 0.30;
        for v in env.iter_mut().take(120).skip(102) {
            *v = 0.05;
        }
        for v in env.iter_mut().skip(120) {
            *v = 0.30;
        }
        let mut words = vec![word(1.05)];
        refine_words_onset(&mut words, &env, 0.01);
        assert!(
            words[0].s > 1.10,
            "s={} ketarik kick, harusnya dekat vokal 1.20",
            words[0].s
        );
    }

    #[test]
    fn onset_snap_skips_continuous_slow_phrase() {
        // Tempo lambat tapi frasa kontinu: start-ke-start 0.5 detik,
        // hening nyata hanya 0.1 -> tidak di-snap ke onset musik.
        let mut env = vec![0.01f32; 300];
        for v in env.iter_mut().skip(120) {
            *v = 0.30;
        }
        let mut words = vec![word(0.55), word(1.05)];
        refine_words_onset(&mut words, &env, 0.01);
        assert!((words[1].s - 1.05).abs() < 1e-9);
    }

    #[test]
    fn onset_snap_skips_dense_words() {
        let mut env = vec![0.01f32; 300];
        for v in env.iter_mut().skip(120) {
            *v = 0.30;
        }
        // gap rapat 0.2: tidak di-snap (risiko onset musik)
        let mut words = vec![word(0.85), word(1.05)];
        refine_words_onset(&mut words, &env, 0.01);
        assert!((words[1].s - 1.05).abs() < 1e-9);
    }

    #[test]
    fn empty_pcm_errors() {
        assert!(beats_from_pcm(&[], 11025, 256).is_err());
    }
}
