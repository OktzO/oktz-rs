//! Instrumentasi Fase 0: dump timing per kata (JSONL) di balik env
//! `OKTZ_LYRIC_TIMING_DUMP=<path-dasar>`. Murni observasi: tanpa env
//! tidak ada file dan tidak ada kerja per frame (env dibaca sekali
//! per render; clone kata sebelum onset hanya bila dump aktif), dan
//! kegagalan tulis tidak pernah menggagalkan render.
//!
//! Path env adalah path DASAR: file yang ditulis diberi pembeda
//! per job `<stem>-<pid>-<nanos>-<counter>.<ext>` di direktori yang
//! sama, jadi render paralel (job bersamaan / proses sama) tidak
//! saling menimpa. File lama tidak dihapus otomatis.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static DUMP_COUNTER: AtomicU64 = AtomicU64::new(0);

use crate::types::{Alignment, Word};

/// Path dump dari env, dibaca sekali per render (bukan per frame).
/// Kosong/tidak diset = dump mati.
pub fn dump_path_from_env() -> Option<PathBuf> {
    std::env::var_os("OKTZ_LYRIC_TIMING_DUMP")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Tulis satu baris JSON per kata: `s_before_onset` adalah basis
/// alignment murni (sebelum kompensasi masuk non-TK dan sebelum onset
/// snap TK), `s_after_onset` sesudah keduanya (non-TK: hanya
/// kompensasi masuk -50ms, tidak ada snap).
/// sumber baris alignment, dan untuk TK waktu tampil hasil lead
/// (`tk_show`, sejajar indeks kata; pemecahan suku kata di plan tidak
/// tercermin di sini). Kind scene per kata sengaja tidak ada: plan
/// tidak memetakan kata->kind tanpa menebak, jadi tidak dikarang.
/// File ditulis ke path unik turunan `path` (lihat header modul);
/// mengembalikan path yang benar-benar ditulis. Semua error ditelan
/// (warn saja) dan menghasilkan `None`.
pub fn dump_timing(
    path: Option<&Path>,
    template: &str,
    before_onset: &[Word],
    after_onset: &[Word],
    alignment: &Alignment,
    tk_show: Option<&[f64]>,
) -> Option<PathBuf> {
    let path = path?;
    let mut out = String::new();
    for (i, (b, a)) in before_onset.iter().zip(after_onset).enumerate() {
        let source = alignment
            .lines
            .get(a.line_id)
            .map(|l| l.source.as_str())
            .unwrap_or("");
        let row = serde_json::json!({
            "template": template,
            "idx": i,
            "text": a.text,
            "line_id": a.line_id,
            "from": a.from,
            "to": a.to,
            "source": source,
            "s_before_onset": b.s,
            "e_before_onset": b.e,
            "s_after_onset": a.s,
            "e_after_onset": a.e,
            "tk_show_s": tk_show.and_then(|v| v.get(i).copied()),
        });
        out.push_str(&row.to_string());
        out.push('\n');
    }
    let unique = unique_dump_path(path);
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&unique)?;
        f.write_all(out.as_bytes())
    };
    match write() {
        Ok(()) => Some(unique),
        Err(e) => {
            tracing::warn!(error = %e, path = %unique.display(), "dump timing gagal, render lanjut");
            None
        }
    }
}

/// `<stem>-<pid>-<nanos>-<counter>.<ext>`; counter menjamin unik
/// walau dua job di proses sama menulis pada nanos yang sama.
fn unique_dump_path(base: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = DUMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let stem = base
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "timing".into());
    let name = match base.extension() {
        Some(ext) => format!(
            "{stem}-{}-{nanos}-{n}.{}",
            std::process::id(),
            ext.to_string_lossy()
        ),
        None => format!("{stem}-{}-{nanos}-{n}", std::process::id()),
    };
    base.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{AlignedLine, Alignment, Word};

    fn words() -> Vec<Word> {
        vec![
            Word {
                text: "hello".into(),
                s: 0.50,
                e: 0.90,
                line_id: 0,
                from: 0,
                to: 0,
            },
            Word {
                text: "world".into(),
                s: 1.00,
                e: 1.40,
                line_id: 0,
                from: 1,
                to: 1,
            },
        ]
    }

    fn alignment() -> Alignment {
        Alignment {
            lang: Some("en".into()),
            lines: vec![AlignedLine {
                text: "hello world".into(),
                chars: vec![[0.5, 0.9]],
                source: "fallback".into(),
            }],
        }
    }

    #[test]
    fn dump_off_writes_nothing() {
        // Tanpa path (env tidak diset): tidak ada file dibuat di mana pun.
        dump_timing(None, "tk", &words(), &words(), &alignment(), None);
    }

    #[test]
    fn dump_writes_jsonl_per_word_with_onset_stages() {
        let dir = std::env::temp_dir().join(format!("oktz-lyric-dump-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("timing.jsonl");
        let before = words();
        let mut after = words();
        after[0].s = 0.58; // onset snap menggeser kata pertama
        after[0].e = 0.98;
        let written = dump_timing(
            Some(&path),
            "tk",
            &before,
            &after,
            &alignment(),
            Some(&[0.49, 0.97]),
        )
        .expect("dump harus menulis file unik");
        assert_ne!(written, path, "path dasar tidak boleh ditimpa langsung");
        let raw = std::fs::read_to_string(&written).unwrap();
        let rows: Vec<serde_json::Value> = raw
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["template"], "tk");
        assert_eq!(rows[0]["text"], "hello");
        assert_eq!(rows[0]["line_id"], 0);
        assert_eq!(rows[0]["source"], "fallback");
        assert_eq!(rows[0]["s_before_onset"], 0.50);
        assert_eq!(rows[0]["s_after_onset"], 0.58);
        assert_eq!(rows[0]["tk_show_s"], 0.49);
        assert_eq!(rows[1]["s_before_onset"], rows[1]["s_after_onset"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parallel_dumps_same_base_do_not_overwrite() {
        let dir = std::env::temp_dir().join(format!("oktz-lyric-dump-par-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("timing.jsonl");
        let a = dump_timing(Some(&base), "tk", &words(), &words(), &alignment(), None).unwrap();
        let b = dump_timing(Some(&base), "am", &words(), &words(), &alignment(), None).unwrap();
        assert_ne!(a, b);
        assert!(std::fs::read_to_string(&a).unwrap().contains("\"tk\""));
        assert!(std::fs::read_to_string(&b).unwrap().contains("\"am\""));
        assert!(!base.exists(), "path dasar sendiri tidak ditulis");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dump_invalid_path_does_not_fail() {
        // Path di direktori yang tidak ada: diam saja, render jalan terus.
        let path = std::path::Path::new("/nonexistent-dir-oktz/timing.jsonl");
        dump_timing(Some(path), "am", &words(), &words(), &alignment(), None);
    }
}
