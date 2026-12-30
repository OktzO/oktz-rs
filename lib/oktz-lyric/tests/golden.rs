//! Golden frame Fase 0: hash frame keempat template dengan seed
//! terkunci, kata/gambar sintetis tetap. Tujuan: Fase 2 (optimasi
//! render) wajib membuktikan diff 0 terhadap hash ini.
//!
//! Cakupan kind di-ASSERT, bukan cuma dicetak: kasus sintetis dibuat
//! panjang (banyak baris, jarak antar-baris besar) supaya plan
//! benar-benar melewati semua kind AM (9), MP (11 + type), dan anime
//! (6 kind unik). Sampel diambil per scene/shot dari plan itu
//! sendiri (awal scene + tengah), jadi kind yang hilang dari plan
//! membuat test gagal, bukan diam-diam tidak tercakup. Ukuran frame
//! kecil (320px) demi kecepatan suite; itu keterbatasan yang
//! disadari — golden ini menjaga regresi piksel, bukan membuktikan
//! render ukuran produksi.
//!
//! Hash: FNV-1a 64-bit atas byte RGBA frame (bukan kripto; cukup
//! untuk deteksi regresi, tanpa dependensi baru). Karena yang disimpan
//! hanya hash, mismatch hanya bisa dilaporkan sebagai hash beda,
//! bukan mean/max diff piksel.
//!
//! Update golden (hanya bila perubahan visual memang disengaja, dan
//! hanya nilai persis "1"):
//!   OKTZ_LYRIC_UPDATE_GOLDEN=1 cargo test -p oktz-lyric --test golden

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use image::{Rgba, RgbaImage};
use oktz_lyric::images::PreparedImage;
use oktz_lyric::scene::FontSet;
use oktz_lyric::scene::am::{AmRenderer, plan_am};
use oktz_lyric::scene::anime::{AnimeRenderer, plan_anime};
use oktz_lyric::scene::mp::{MpRenderer, plan_mp};
use oktz_lyric::scene::tk::{TkRenderer, make_plan_with_lead};
use oktz_lyric::types::{CaptionLine, Word};

const SEED: u32 = 42;
/// Lead TK dikunci eksplisit (bawaan produksi 90 ms) supaya golden
/// hermetis terhadap env LYRICTK_LEAD_MS di panel/CI.
const TK_LEAD: f64 = 0.09;

const VOCAB: [&str; 12] = [
    "hello",
    "world",
    "dancing",
    "moonlight",
    "tonight",
    "shine",
    "electric",
    "heart",
    "forever",
    "young",
    "wild",
    "free",
];

/// Lagu sintetis: satu baris 3 kata per `starts`, kata di +0/+0.45/+0.9.
fn song(starts: &[f64]) -> (Vec<Word>, Vec<CaptionLine>) {
    let mut words = Vec::new();
    let mut captions = Vec::new();
    for (line_id, &start) in starts.iter().enumerate() {
        let mut tokens = Vec::new();
        for tok in 0..3 {
            let text = VOCAB[(line_id * 3 + tok) % VOCAB.len()];
            tokens.push(text.to_string());
            let s = start + tok as f64 * 0.45;
            words.push(Word {
                text: text.to_string(),
                s,
                e: s + 0.4,
                line_id,
                from: tok,
                to: tok,
            });
        }
        captions.push(CaptionLine {
            id: line_id,
            tokens,
        });
    }
    (words, captions)
}

fn images() -> Vec<PreparedImage> {
    (0..3)
        .map(|i| {
            let img = RgbaImage::from_fn(160, 120, |x, y| {
                Rgba([
                    ((x * 255 / 160) as u8).wrapping_add(i * 60),
                    (y * 255 / 120) as u8,
                    ((x + y) % 256) as u8,
                    255,
                ])
            });
            PreparedImage::new(img)
        })
        .collect()
}

fn fnv1a(frame: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in frame {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

enum Renderer {
    Anime(AnimeRenderer),
    Am(AmRenderer),
    Mp(MpRenderer),
    Tk(TkRenderer),
}

impl Renderer {
    fn render(&mut self, t: f64) -> String {
        let frame = match self {
            Renderer::Anime(r) => r.render_frame(t),
            Renderer::Am(r) => r.render_frame(t),
            Renderer::Mp(r) => r.render_frame(t),
            Renderer::Tk(r) => r.render_frame(t),
        }
        .unwrap();
        fnv1a(frame)
    }
}

/// Satu template: cara membuat renderer segar, sampel (label, t),
/// dan kind yang wajib tercakup plan-nya.
struct Case {
    template: &'static str,
    make: fn() -> Renderer,
    samples: Vec<(String, f64)>,
    kinds: BTreeSet<String>,
    expected_kinds: BTreeSet<String>,
}

fn kind_set(kinds: &[&str]) -> BTreeSet<String> {
    kinds.iter().map(|k| k.to_string()).collect()
}

/// Sampel awal+tengah tiap scene AM/MP dari (kind, waktu kata pertama).
fn scene_samples(scenes: &[(String, f64)], fade_t: f64) -> Vec<(String, f64)> {
    let mut samples = Vec::new();
    for (i, (kind, start)) in scenes.iter().enumerate() {
        samples.push((format!("{kind}#{i}"), start + 0.25));
        samples.push((format!("{kind}#{i}"), start + 1.05));
    }
    samples.push(("fade".to_string(), fade_t));
    samples
}

fn am_case() -> Case {
    // 10 baris jarak 5 dtk: arrange_am melewati pattern 0..7
    // (kinetic..bottle) lalu plain di ekor. Jarak 5 > min_dur
    // terbesar (search 4.6) jadi tiap scene tepat satu baris.
    let starts: Vec<f64> = (0..10).map(|i| 0.5 + i as f64 * 5.0).collect();
    let (words, captions) = song(&starts);
    let plan = plan_am(&words, &captions, 48.0, 3, SEED, "Golden Song", 320, 240);
    let scenes: Vec<(String, f64)> = plan
        .scenes
        .iter()
        .map(|s| {
            (
                s.kind.clone(),
                s.words.first().map(|w| w.s).unwrap_or(s.start),
            )
        })
        .collect();
    Case {
        template: "am",
        make: || {
            let starts: Vec<f64> = (0..10).map(|i| 0.5 + i as f64 * 5.0).collect();
            let (words, captions) = song(&starts);
            let plan = plan_am(&words, &captions, 48.0, 3, SEED, "Golden Song", 320, 240);
            Renderer::Am(AmRenderer::new(plan, images(), FontSet, 320, 240, 30).unwrap())
        },
        samples: scene_samples(&scenes, 47.8),
        kinds: scenes.iter().map(|(k, _)| k.clone()).collect(),
        expected_kinds: kind_set(&[
            "kinetic",
            "highlight",
            "blue3d",
            "polaroid",
            "post",
            "search",
            "paper",
            "bottle",
            "plain",
        ]),
    }
}

fn mp_starts() -> Vec<f64> {
    // 11 baris jarak 3.3 dtk (> min_dur terbesar card 3.2 dan >
    // share (36.2-0.5)/12=2.98) supaya orbit..film masing-masing
    // satu baris; dua baris rapat di ekor untuk echo + type.
    let mut starts: Vec<f64> = (0..11).map(|i| 0.5 + i as f64 * 3.3).collect();
    starts.push(34.0);
    starts.push(34.5);
    starts
}

fn mp_case() -> Case {
    let (words, captions) = song(&mp_starts());
    let plan = plan_mp(&words, &captions, 36.2, 3, SEED, 288, 288);
    let scenes: Vec<(String, f64)> = plan
        .scenes
        .iter()
        .map(|s| {
            (
                s.kind.clone(),
                s.queries
                    .first()
                    .and_then(|q| q.first())
                    .map(|w| w.s)
                    .unwrap_or(s.from),
            )
        })
        .collect();
    Case {
        template: "mp",
        make: || {
            let (words, captions) = song(&mp_starts());
            let plan = plan_mp(&words, &captions, 36.2, 3, SEED, 288, 288);
            Renderer::Mp(MpRenderer::new(plan, images(), FontSet, 288, 288, 30).unwrap())
        },
        samples: scene_samples(&scenes, 35.95),
        kinds: scenes.iter().map(|(k, _)| k.clone()).collect(),
        expected_kinds: kind_set(&[
            "orbit", "punch", "turn", "photo", "card", "tunnel", "stack", "flip", "strip", "film",
            "echo", "type",
        ]),
    }
}

fn anime_plan() -> oktz_lyric::scene::anime::AnimePlan {
    let starts: Vec<f64> = (0..9).map(|i| 0.5 + i as f64 * 2.2).collect();
    let (words, captions) = song(&starts);
    let beats: Vec<f64> = (0..40).map(|i| i as f64 * 0.55).collect();
    plan_anime(&words, &captions, &beats, 19.9, SEED, false, 3, 320, 180)
}

fn anime_case() -> Case {
    let plan = anime_plan();
    // Sampel shot pertama tiap kind; offset proporsional durasi shot
    // (shot kata bisa cuma 0.45 dtk) supaya tetap di dalam shot.
    let mut seen = BTreeSet::new();
    let mut samples = Vec::new();
    for shot in &plan.shots[..] {
        if seen.insert(shot.kind.clone()) {
            let dur = (shot.e - shot.s).max(0.03);
            samples.push((shot.kind.clone(), shot.s + dur / 3.0));
            samples.push((shot.kind.clone(), shot.s + dur * 2.0 / 3.0));
        }
    }
    samples.push(("fade".to_string(), 19.75));
    Case {
        template: "anime",
        make: || {
            Renderer::Anime(
                AnimeRenderer::new(anime_plan(), images(), FontSet, 320, 180, 30).unwrap(),
            )
        },
        samples,
        kinds: plan.shots.iter().map(|s| s.kind.clone()).collect(),
        expected_kinds: kind_set(&["void", "full", "card", "floor", "door", "white"]),
    }
}

fn tk_case() -> Case {
    let starts = [0.5, 2.6, 5.0];
    let (words, _) = song(&starts);
    let plan = make_plan_with_lead(&words, 7.2, "Golden Song", SEED, 320, 180, TK_LEAD);
    assert!(!plan.cards.is_empty(), "tk: plan tanpa kartu");
    let times = [
        0.55, 0.8, 1.0, 1.45, 1.7, 2.65, 3.0, 3.45, 4.0, 5.05, 5.7, 6.0, 6.9,
    ];
    Case {
        template: "tk",
        make: || {
            let (words, _) = song(&[0.5, 2.6, 5.0]);
            let plan = make_plan_with_lead(&words, 7.2, "Golden Song", SEED, 320, 180, TK_LEAD);
            Renderer::Tk(TkRenderer::new(plan).unwrap())
        },
        samples: times.iter().map(|&t| ("card".to_string(), t)).collect(),
        kinds: BTreeSet::new(),
        expected_kinds: BTreeSet::new(),
    }
}

/// Render semua sampel menaik (cache menghangat). Lalu dua bukti
/// cache: (1) t tengah dirender ulang cache-hangat, (2) renderer
/// SEGAR langsung render t tengah tanpa riwayat apa pun — keduanya
/// harus hash sama dengan run menaik. Plus run segar penuh kedua
/// untuk determinisme lintas instance.
fn render_case(case: &Case) -> (Vec<String>, f64) {
    // Frame sampel sendiri harus menyentuh tiap kind, bukan cuma plan.
    let sampled: BTreeSet<String> = case
        .samples
        .iter()
        .map(|(label, _)| label.split('#').next().unwrap().to_string())
        .collect();
    assert!(
        case.expected_kinds.is_subset(&sampled),
        "{}: kind tanpa frame sampel: {:?}",
        case.template,
        case.expected_kinds.difference(&sampled).collect::<Vec<_>>()
    );
    assert_eq!(
        case.kinds, case.expected_kinds,
        "{}: kind tercakup berubah (hilang/baru) — perbarui kasus sintetis atau expected dengan sadar",
        case.template
    );
    let mut r = (case.make)();
    let start = Instant::now();
    let hashes: Vec<String> = case.samples.iter().map(|(_, t)| r.render(*t)).collect();
    let ms_per_frame = start.elapsed().as_secs_f64() * 1000.0 / case.samples.len() as f64;
    let mid = case.samples.len() / 2;
    let mid_t = case.samples[mid].1;
    assert_eq!(
        r.render(mid_t),
        hashes[mid],
        "{}: cache-hangat beda di t={mid_t}",
        case.template
    );
    let mut fresh = (case.make)();
    assert_eq!(
        fresh.render(mid_t),
        hashes[mid],
        "{}: renderer segar langsung ke t={mid_t} beda dari cache-hangat",
        case.template
    );
    let mut r2 = (case.make)();
    let hashes2: Vec<String> = case.samples.iter().map(|(_, t)| r2.render(*t)).collect();
    assert_eq!(hashes, hashes2, "{}: tidak deterministik", case.template);
    (hashes, ms_per_frame)
}

fn update_requested(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Bandingkan baris golden hasil render dengan isi file: baris
/// hilang, ekstra/usang, duplikat, atau hash beda semuanya gagal.
fn check_golden(lines: &[String], golden_text: &str) -> Result<(), String> {
    let mut golden: BTreeMap<String, String> = BTreeMap::new();
    let mut problems = Vec::new();
    for (n, line) in golden_text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match line.rsplit_once(' ') {
            Some((key, hash)) => {
                if golden.insert(key.to_string(), hash.to_string()).is_some() {
                    problems.push(format!("baris {}: kunci duplikat {key}", n + 1));
                }
            }
            None => problems.push(format!("baris {}: format tidak dikenal {line:?}", n + 1)),
        }
    }
    let mut seen = BTreeSet::new();
    for line in lines {
        let (key, hash) = line.rsplit_once(' ').unwrap();
        seen.insert(key.to_string());
        match golden.get(key) {
            Some(g) if g == hash => {}
            Some(g) => problems.push(format!("{key}: golden {g} != sekarang {hash}")),
            None => problems.push(format!("{key}: tidak ada di golden")),
        }
    }
    for key in golden.keys() {
        if !seen.contains(key) {
            problems.push(format!("{key}: baris golden ekstra/usang"));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

#[test]
fn golden_frames_all_templates() {
    let mut lines = Vec::new();
    for case in [anime_case(), am_case(), mp_case(), tk_case()] {
        let (hashes, ms) = render_case(&case);
        eprintln!(
            "{}: kinds {:?}, {ms:.2} ms/frame ({} frame, {})",
            case.template,
            case.kinds,
            case.samples.len(),
            if cfg!(debug_assertions) {
                "debug build"
            } else {
                "release build"
            }
        );
        for ((label, t), h) in case.samples.iter().zip(&hashes) {
            lines.push(format!("{} {label} t={t:.2} {h}", case.template));
        }
    }
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(hwm) = status.lines().find(|l| l.starts_with("VmHWM")) {
            eprintln!("RSS puncak proses test: {}", hwm.trim());
        }
    }

    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden_frames.txt");
    if update_requested(std::env::var("OKTZ_LYRIC_UPDATE_GOLDEN").ok().as_deref()) {
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
        eprintln!("golden ditulis ke {path} ({} kasus)", lines.len());
        return;
    }
    let golden_text = std::fs::read_to_string(path).unwrap_or_default();
    if let Err(problems) = check_golden(&lines, &golden_text) {
        panic!(
            "golden mismatch ({} kasus sekarang):\n{problems}",
            lines.len()
        );
    }
}

#[test]
fn update_mode_only_exact_one() {
    assert!(update_requested(Some("1")));
    for v in [
        None,
        Some(""),
        Some("0"),
        Some("true"),
        Some(" 1"),
        Some("1 "),
    ] {
        assert!(
            !update_requested(v),
            "{v:?} tidak boleh mengaktifkan update"
        );
    }
}

#[test]
fn golden_check_rejects_extra_duplicate_missing_and_mismatch() {
    let lines = vec!["am kinetic#0 t=0.75 aaaa".to_string()];
    assert!(check_golden(&lines, "am kinetic#0 t=0.75 aaaa\n").is_ok());
    // Ekstra/usang
    assert!(check_golden(&lines, "am kinetic#0 t=0.75 aaaa\nam plain#9 t=1.00 bbbb\n").is_err());
    // Duplikat
    assert!(
        check_golden(
            &lines,
            "am kinetic#0 t=0.75 aaaa\nam kinetic#0 t=0.75 aaaa\n"
        )
        .is_err()
    );
    // Hilang
    assert!(check_golden(&lines, "").is_err());
    // Hash beda
    assert!(check_golden(&lines, "am kinetic#0 t=0.75 bbbb\n").is_err());
    // Baris rusak
    assert!(check_golden(&lines, "tanpa-hash\n").is_err());
}
