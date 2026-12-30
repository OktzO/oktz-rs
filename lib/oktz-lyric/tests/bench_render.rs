//! Bench render ukuran produksi Fase 2 (ignored, di luar jalur
//! produksi). Jalankan release, sekuensial:
//!   cargo test --release -p oktz-lyric --test bench_render -- --ignored --nocapture --test-threads=1
//! Kata/gambar sintetis tetap, seed terkunci, 10 detik frame
//! berurutan per template. Angka = ms/frame rata-rata termasuk
//! pemanasan cache (seperti job produksi), plus pass kedua
//! cache-hangat untuk pembanding.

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

fn song() -> (Vec<Word>, Vec<CaptionLine>) {
    let mut words = Vec::new();
    let mut captions = Vec::new();
    for line_id in 0..24usize {
        let start = 0.5 + line_id as f64 * 2.2;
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
            let img = RgbaImage::from_fn(640, 480, |x, y| {
                Rgba([
                    ((x * 255 / 640) as u8).wrapping_add(i * 60),
                    (y * 255 / 480) as u8,
                    ((x + y) % 256) as u8,
                    255,
                ])
            });
            PreparedImage::new(img)
        })
        .collect()
}

fn bench<F: FnMut(f64) -> usize>(name: &str, fps: u32, mut render: F) {
    let frames: usize = std::env::var("BENCH_FRAMES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(90);
    for pass in 0..1 {
        let start = Instant::now();
        let mut sink = 0usize;
        for f in 0..frames {
            // Tersebar 0..20 dtk: cakupan scene sama, bench tidak
            // menunggu 300-600 frame berurutan di opt-z.
            sink ^= render(0.5 + f as f64 * 20.0 / frames as f64);
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
        eprintln!(
            "BENCH {name} pass{pass} {ms:.2} ms/frame ({frames} frame @{fps}fps, sink {sink})"
        );
    }
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(hwm) = status.lines().find(|l| l.starts_with("VmHWM")) {
            eprintln!("BENCH {name} RSS {}", hwm.trim());
        }
    }
}

#[test]
#[ignore = "bench manual Fase 2"]
fn bench_production_sizes() {
    let (words, captions) = song();
    let beats: Vec<f64> = (0..100).map(|i| i as f64 * 0.55).collect();

    let plan = plan_anime(&words, &captions, &beats, 53.0, SEED, false, 3, 1280, 720);
    let mut r = AnimeRenderer::new(plan, images(), FontSet, 1280, 720, 30).unwrap();
    bench("anime1280x720", 30, |t| {
        r.render_frame(t).map(|f| f.len()).unwrap_or(0)
    });

    let plan = plan_am(&words, &captions, 53.0, 3, SEED, "Bench Song", 960, 720);
    let mut r = AmRenderer::new(plan, images(), FontSet, 960, 720, 30).unwrap();
    bench("am960x720", 30, |t| {
        r.render_frame(t).map(|f| f.len()).unwrap_or(0)
    });

    let plan = plan_mp(&words, &captions, 53.0, 3, SEED, 864, 864);
    let mut r = MpRenderer::new(plan, images(), FontSet, 864, 864, 30).unwrap();
    bench("mp864x864", 30, |t| {
        r.render_frame(t).map(|f| f.len()).unwrap_or(0)
    });

    let plan = make_plan_with_lead(&words, 53.0, "Bench Song", SEED, 1280, 720, 0.075);
    let mut r = TkRenderer::new(plan).unwrap();
    bench("tk1280x720", 60, |t| {
        r.render_frame(t).map(|f| f.len()).unwrap_or(0)
    });
}
