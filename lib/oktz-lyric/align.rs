use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::exec::run_cmd;
use crate::input::LrcLine;
use crate::song::Lyrics;
use crate::types::{AlignedLine, Alignment};

const ALIGN_PY: &str = r#"
import sys, json, difflib
import stable_whisper

cfg = json.load(open(sys.argv[1], encoding="utf-8"))
model = stable_whisper.load_faster_whisper(cfg["model"], device=cfg["device"],
    compute_type="float16" if cfg["device"] == "cuda" else "int8")
opts = {"denoiser": "demucs", "vad": True} if cfg["demucs"] else {}
lines = cfg["lines"]
lang = cfg["lang"]
if lines and not lang:
    _, info = model.transcribe_original(cfg["audio"], vad_filter=True)
    lang = info.language

def nospace(s):
    return "".join(s.split())

def char_times(words):
    text, times = "", []
    for w in words:
        t = nospace(w.word)
        if not t:
            continue
        step = max(w.end - w.start, 0) / len(t)
        for i in range(len(t)):
            times.append([w.start + step * i, w.start + step * (i + 1)])
        text += t
    return text, times

out = []
if lines:
    result = model.align(cfg["audio"], "\n".join(lines), language=lang, original_split=True, **opts)
    if result is None:
        raise SystemExit("alignment gagal")
    got, times = char_times(result.all_words())
    want = "".join(nospace(l) for l in lines)
    mapped = [None] * len(want)
    for a, b, n in difflib.SequenceMatcher(None, want, got, autojunk=False).get_matching_blocks():
        for i in range(n):
            mapped[a + i] = times[b + i]
    last = [0, 0]
    for i in range(len(mapped)):
        if mapped[i] is None:
            mapped[i] = [last[1], last[1]]
        last = mapped[i]
    pos = 0
    for l in lines:
        n = len(nospace(l))
        out.append({"text": l, "chars": mapped[pos:pos + n]})
        pos += n
else:
    result = model.transcribe(cfg["audio"], **opts)
    lang = result.language
    for seg in result.segments:
        text, times = char_times(seg.words)
        if text:
            out.append({"text": seg.text.strip(), "chars": times})

if cfg.get("offset"):
    for l in out:
        for ch in l["chars"]:
            ch[0] += cfg["offset"]; ch[1] += cfg["offset"]
json.dump({"lang": lang, "lines": out}, open(cfg["out"], "w", encoding="utf-8"))
"#;

#[derive(Debug, Serialize, Deserialize)]
struct AlignCfg {
    audio: String,
    lines: Vec<String>,
    lang: Option<String>,
    out: String,
    model: String,
    device: String,
    demucs: bool,
    offset: f64,
}

pub fn trim_audio(
    ffmpeg: &Path,
    audio: &Path,
    start: f64,
    end: f64,
    dir: &Path,
) -> Result<PathBuf, String> {
    let out = dir.join("part.mp3");
    let args = vec![
        "-v".into(),
        "error".into(),
        "-y".into(),
        "-ss".into(),
        start.to_string(),
        "-t".into(),
        (end - start).to_string(),
        "-i".into(),
        audio.to_string_lossy().into_owned(),
        "-codec:a".into(),
        "libmp3lame".into(),
        "-b:a".into(),
        "128k".into(),
        out.to_string_lossy().into_owned(),
    ];
    run_cmd(ffmpeg, &args, Duration::from_secs(120), &[])?;
    Ok(out)
}

pub fn detect_lang(text: &str) -> Option<String> {
    if text.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c)) {
        Some("ja".into())
    } else if text.chars().any(|c| ('\u{ac00}'..='\u{d7a3}').contains(&c)) {
        Some("ko".into())
    } else if text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)) {
        Some("zh".into())
    } else {
        None
    }
}

pub fn align_lyrics(
    python: &Path,
    audio: &Path,
    lrc: Option<&Lyrics>,
    dir: &Path,
    offset: f64,
) -> Result<Alignment, String> {
    let lines: Vec<String> = lrc
        .map(|l| l.lines.iter().map(|x| x.text.clone()).collect())
        .unwrap_or_default();
    let out = dir.join("align.json");
    let py = dir.join("align.py");
    let cfg_path = dir.join("cfg.json");
    std::fs::write(&py, ALIGN_PY).map_err(|e| format!("tulis align.py: {e}"))?;
    let cfg = AlignCfg {
        audio: audio.to_string_lossy().into_owned(),
        lang: detect_lang(&lines.join(" ")),
        lines,
        out: out.to_string_lossy().into_owned(),
        model: std::env::var("LYRICS_WHISPER_MODEL").unwrap_or_else(|_| "base".into()),
        device: std::env::var("LYRICS_DEVICE").unwrap_or_else(|_| "cpu".into()),
        demucs: std::env::var("LYRICANIME_DEMUCS")
            .map(|v| v == "1")
            .unwrap_or(false),
        offset,
    };
    std::fs::write(
        &cfg_path,
        serde_json::to_vec(&cfg).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("tulis cfg.json: {e}"))?;
    let args = vec![
        py.to_string_lossy().into_owned(),
        cfg_path.to_string_lossy().into_owned(),
    ];
    if let Err(e) = run_cmd(
        python,
        &args,
        Duration::from_secs(240),
        &[
            ("PYTHONIOENCODING", "utf-8"),
            ("OMP_NUM_THREADS", "2"),
            ("MKL_NUM_THREADS", "2"),
            ("OPENBLAS_NUM_THREADS", "2"),
            ("NUMEXPR_NUM_THREADS", "2"),
        ],
    ) {
        if e.contains("stable_whisper") && e.contains("No module named") {
            return Err(if lrc.is_some() {
                "stable-ts tidak terpasang di Python".into()
            } else {
                "Lirik sinkron tidak ditemukan dan alignment AI (stable-ts) tidak terpasang di Python"
                    .into()
            });
        }
        return Err(e);
    }
    let raw = std::fs::read(&out).map_err(|e| format!("baca align.json: {e}"))?;
    serde_json::from_slice(&raw).map_err(|e| format!("parse align.json: {e}"))
}

fn median(mut vals: Vec<f64>) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(f64::total_cmp);
    let n = vals.len();
    if n % 2 == 1 {
        vals[n / 2]
    } else {
        (vals[n / 2 - 1] + vals[n / 2]) / 2.0
    }
}

pub fn verify_alignment(
    aligned: &Alignment,
    lrc: Option<&Lyrics>,
    fast_fallback: bool,
) -> (Vec<AlignedLine>, Option<f32>) {
    let Some(lrc) = lrc else {
        return (aligned.lines.clone(), None);
    };
    let diffs: Vec<Option<f64>> = aligned
        .lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if l.chars.is_empty() || lrc.lines.get(i).is_none() {
                None
            } else {
                Some(l.chars[0][0] - lrc.lines[i].time)
            }
        })
        .collect();
    let finite: Vec<f64> = diffs.iter().flatten().copied().collect();
    let mut off = median(finite);
    let good: Vec<bool> = diffs
        .iter()
        .map(|d| d.map(|v| (v - off).abs() <= 1.5).unwrap_or(false))
        .collect();
    let good_count = good.iter().filter(|b| **b).count();
    let ok = good_count as f32 / (good.len().max(1) as f32);
    // Klip pendek (lyrictk pre-roll) bisa hanya 2-3 baris: median dari
    // sedikit baris tidak cukup bukti untuk menggeser fallback.
    if ok < 0.5 || good_count < 3 {
        off = 0.0;
    }
    let mut lines = Vec::new();
    for (i, lrc_line) in lrc.lines.iter().enumerate() {
        let n = lrc_line.text.chars().filter(|c| !c.is_whitespace()).count();
        let s = lrc_line.time + off;
        let next = lrc
            .lines
            .get(i + 1)
            .map(|l| l.time + off)
            .unwrap_or(lrc_line.time + 4.0 + off);
        let span = (next - s).max(0.08);
        // Sebaran fallback LRC lyrictk dirapatkan (0.13 dtk/karakter):
        // baris panjang yang dinyanyikan cepat lalu jeda tidak lagi
        // membuat kata akhir baris muncul jauh setelah suaranya lewat.
        // Template lain tetap 0.18 seperti semula.
        let (per_char, base) = if fast_fallback {
            (0.13, 0.4)
        } else {
            (0.18, 0.5)
        };
        let step = span.min(n as f64 * per_char + base) / (n.max(1) as f64);
        let ai = aligned.lines.get(i);
        if let Some(l) = ai {
            if good.get(i).copied().unwrap_or(false)
                && ok >= 0.5
                && l.chars.len() == n
                && !l.chars.is_empty()
            {
                lines.push(l.clone());
                continue;
            }
        }
        let chars: Vec<[f64; 2]> = (0..n)
            .map(|k| [s + k as f64 * step, s + (k + 1) as f64 * step])
            .collect();
        lines.push(AlignedLine {
            text: lrc_line.text.clone(),
            chars,
        });
    }
    (lines, Some(ok))
}

pub fn aligned_from_lrc(lrc: &[LrcLine]) -> Alignment {
    Alignment {
        lang: None,
        lines: lrc
            .iter()
            .map(|l| {
                let n = l.text.chars().filter(|c| !c.is_whitespace()).count().max(1);
                AlignedLine {
                    text: l.text.clone(),
                    chars: (0..n)
                        .map(|k| [l.time + k as f64 * 0.2, l.time + (k + 1) as f64 * 0.2])
                        .collect(),
                }
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song::Lyrics;

    fn lrc_line(t: f64, text: &str) -> LrcLine {
        LrcLine {
            time: t,
            text: text.into(),
        }
    }

    #[test]
    fn verify_alignment_fills_lrc_lines_when_ai_offsets_bad() {
        let lrc = Lyrics {
            title: "t".into(),
            artist: "a".into(),
            duration: Some(10.0),
            lines: vec![
                lrc_line(1.0, "abc"),
                lrc_line(3.0, "de"),
                lrc_line(5.0, "fg"),
            ],
        };
        let aligned = Alignment {
            lang: Some("en".into()),
            lines: vec![
                AlignedLine {
                    text: "abc".into(),
                    chars: vec![[1.0, 1.2], [1.2, 1.4], [1.4, 1.6]],
                },
                AlignedLine {
                    text: "de".into(),
                    chars: vec![[8.0, 8.2], [8.2, 8.4]],
                },
                AlignedLine {
                    text: "fg".into(),
                    chars: vec![[5.0, 5.2], [5.2, 5.4]],
                },
            ],
        };
        let (lines, ok) = verify_alignment(&aligned, Some(&lrc), false);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].chars.len(), 3);
        assert!((lines[1].chars[0][0] - 3.0).abs() < 1e-6);
        assert!((ok.unwrap() - (2.0 / 3.0)).abs() < 1e-3);
    }

    #[test]
    fn verify_alignment_two_lines_cannot_shift_fallback() {
        // diffs [0, 5]: median lama (elemen len/2) = 5 menggeser
        // fallback +5 detik. Sekarang off harus 0.
        let lrc = Lyrics {
            title: "t".into(),
            artist: "a".into(),
            duration: Some(10.0),
            lines: vec![lrc_line(1.0, "abc"), lrc_line(3.0, "de")],
        };
        let aligned = Alignment {
            lang: None,
            lines: vec![
                AlignedLine {
                    text: "abc".into(),
                    chars: vec![[1.0, 1.2], [1.2, 1.4], [1.4, 1.6]],
                },
                AlignedLine {
                    text: "de".into(),
                    chars: vec![[8.0, 8.2], [8.2, 8.4]],
                },
            ],
        };
        let (lines, _) = verify_alignment(&aligned, Some(&lrc), true);
        assert!((lines[1].chars[0][0] - 3.0).abs() < 1e-6);
    }

    #[test]
    fn verify_alignment_without_lrc_returns_ai_lines() {
        let aligned = Alignment {
            lang: None,
            lines: vec![AlignedLine {
                text: "x".into(),
                chars: vec![[0.0, 1.0]],
            }],
        };
        let (lines, ok) = verify_alignment(&aligned, None, false);
        assert_eq!(lines.len(), 1);
        assert!(ok.is_none());
    }
}
