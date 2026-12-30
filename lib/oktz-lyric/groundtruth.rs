//! Harness ground truth Fase 0: format anotasi onset kata + statistik
//! signed error per strata. `predicted_s` adalah waktu tampil yang
//! diukur (mis. dari dump timing / titik terbaca), `annotated_onset_s`
//! onset suara hasil anotasi manual. Error = predicted - annotated:
//! negatif = teks mendahului suara, positif = teks terlambat.
//!
//! Contoh format terisi ada di `tests/ground_truth_synthetic.json`
//! dan BERLABEL SINTETIS: itu data karangan untuk menguji penghitung,
//! bukan lagu nyata. Ground truth nyata belum ada.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroundTruth {
    /// Wajib true untuk data karangan; data nyata hasil anotasi false.
    #[serde(default)]
    pub synthetic: bool,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub clips: Vec<GtClip>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GtClip {
    pub id: String,
    /// "fast" / "slow" (bebas, dipakai apa adanya sebagai strata).
    pub tempo: String,
    pub has_lrc: bool,
    #[serde(default)]
    pub words: Vec<GtWord>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GtWord {
    pub text: String,
    pub annotated_onset_s: f64,
    pub predicted_s: f64,
    /// "start" (awal frasa sesudah hening) / "mid".
    #[serde(default)]
    pub phrase_position: String,
    /// "ai" / "fallback" / "transcribe" / "lrc" (dari dump timing).
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub scene_kind: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ErrorStats {
    pub n: usize,
    pub mean_ms: f64,
    pub median_ms: f64,
    /// Nearest-rank ekor negatif: elemen ke-ceil(0.1*n) sesudah sort
    /// menaik (teks terlalu awal), pasangan p90 untuk ekor terlambat.
    pub p10_ms: f64,
    /// Nearest-rank: elemen ke-ceil(0.9*n) sesudah sort menaik.
    pub p90_ms: f64,
}

fn stats(mut errs_ms: Vec<f64>) -> ErrorStats {
    errs_ms.sort_by(f64::total_cmp);
    let n = errs_ms.len();
    let median_ms = if n % 2 == 1 {
        errs_ms[n / 2]
    } else {
        (errs_ms[n / 2 - 1] + errs_ms[n / 2]) / 2.0
    };
    let rank = |q: f64| ((q * n as f64).ceil() as usize).clamp(1, n);
    ErrorStats {
        n,
        mean_ms: errs_ms.iter().sum::<f64>() / n as f64,
        median_ms,
        p10_ms: errs_ms[rank(0.1) - 1],
        p90_ms: errs_ms[rank(0.9) - 1],
    }
}

impl GroundTruth {
    /// Tolak onset/prediksi non-finite (NaN/inf dari JSON rusak atau
    /// anotasi kosong): statistik atasnya tidak bermakna.
    pub fn validate(&self) -> Result<(), String> {
        for clip in &self.clips {
            for w in &clip.words {
                if !w.annotated_onset_s.is_finite() || !w.predicted_s.is_finite() {
                    return Err(format!(
                        "ground truth non-finite: klip {} kata {:?} annotated={} predicted={}",
                        clip.id, w.text, w.annotated_onset_s, w.predicted_s
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Signed error (ms) per strata: all, tempo=, lrc=yes/no, phrase=,
/// source=, scene=. Strata kosong (field kosong) dilewati.
/// Panik bila ada nilai non-finite (lihat `validate`).
pub fn summarize(gt: &GroundTruth) -> BTreeMap<String, ErrorStats> {
    gt.validate().expect("ground truth tidak valid");
    let mut groups: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut push = |key: String, err: f64| groups.entry(key).or_default().push(err);
    for clip in &gt.clips {
        for w in &clip.words {
            let err = (w.predicted_s - w.annotated_onset_s) * 1000.0;
            push("all".into(), err);
            if !clip.tempo.is_empty() {
                push(format!("tempo={}", clip.tempo), err);
            }
            push(if clip.has_lrc { "lrc=yes" } else { "lrc=no" }.into(), err);
            if !w.phrase_position.is_empty() {
                push(format!("phrase={}", w.phrase_position), err);
            }
            if !w.source.is_empty() {
                push(format!("source={}", w.source), err);
            }
            if !w.scene_kind.is_empty() {
                push(format!("scene={}", w.scene_kind), err);
            }
        }
    }
    groups.into_iter().map(|(k, v)| (k, stats(v))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic() -> GroundTruth {
        serde_json::from_str(include_str!("tests/ground_truth_synthetic.json")).unwrap()
    }

    #[test]
    fn synthetic_example_is_labeled_and_parses() {
        let gt = synthetic();
        assert!(gt.synthetic, "contoh harus berlabel sintetis");
        assert_eq!(gt.clips.len(), 2);
        assert_eq!(gt.clips[0].words.len(), 4);
    }

    #[test]
    fn signed_error_median_p90_per_strata_known_values() {
        // Error sintetis (ms): fast/lrc -80,-40,+120,+200;
        // slow/no-lrc +30,+50. Semua jawaban dihitung tangan.
        let stats = summarize(&synthetic());
        let get = |k: &str| stats.get(k).unwrap_or_else(|| panic!("strata {k} hilang"));

        let all = get("all");
        assert_eq!(all.n, 6);
        assert!((all.median_ms - 40.0).abs() < 1e-6, "{all:?}");
        assert!((all.p90_ms - 200.0).abs() < 1e-6, "{all:?}");
        assert!((all.p10_ms - -80.0).abs() < 1e-6, "{all:?}");
        assert!((all.mean_ms - 280.0 / 6.0).abs() < 1e-6, "{all:?}");

        assert!((get("tempo=fast").median_ms - 40.0).abs() < 1e-6);
        assert!((get("tempo=slow").p90_ms - 50.0).abs() < 1e-6);
        assert!((get("lrc=yes").median_ms - 40.0).abs() < 1e-6);
        assert!((get("lrc=no").median_ms - 40.0).abs() < 1e-6);
        assert!((get("phrase=start").median_ms - -25.0).abs() < 1e-6);
        assert!((get("phrase=start").p90_ms - 30.0).abs() < 1e-6);
        assert!((get("source=fallback").median_ms - 160.0).abs() < 1e-6);
        assert!((get("source=ai").median_ms - -60.0).abs() < 1e-6);
        assert!((get("scene=kindB").p90_ms - 200.0).abs() < 1e-6);
        assert_eq!(get("scene=kindA").n, 4);
    }

    #[test]
    fn non_finite_values_are_rejected() {
        let mut gt = synthetic();
        gt.clips[0].words[0].predicted_s = f64::NAN;
        assert!(gt.validate().is_err());
        gt.clips[0].words[0].predicted_s = 1.0;
        gt.clips[0].words[0].annotated_onset_s = f64::INFINITY;
        assert!(gt.validate().is_err());
    }

    #[test]
    #[should_panic(expected = "non-finite")]
    fn summarize_panics_on_non_finite() {
        let mut gt = synthetic();
        gt.clips[0].words[0].annotated_onset_s = f64::NAN;
        let _ = summarize(&gt);
    }

    #[test]
    fn empty_ground_truth_has_no_stats() {
        let gt = GroundTruth::default();
        assert!(summarize(&gt).is_empty());
    }
}
