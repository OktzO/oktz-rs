//! lirikvid worker.js (NimzzAI/fitur) ditulis ulang apa adanya: spectrum
//! 48 band, beat/drop, shake, fringe, panel visualizer, lirik glitch.
//! Semua konstanta di sini adalah spesifikasi JS, bukan pilihan baru.
//! Beda yang tidak bisa dihindari: raster tiny-skia + ab_glyph vs
//! @napi-rs/canvas (Skia), jadi antialiasing glyph tidak identik per bit.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use image::RgbaImage;
use serde::{Deserialize, Serialize};
use tiny_skia::PathBuilder;

use crate::exec::{configure_child, kill_group, run_cmd};
use crate::fonts::VIDSANS;
use crate::glyph::GlyphCache;
use crate::scene::canvas::{Canvas, Fill, Rgba, blur_alpha, rgb, rgba};

pub const FPS: u32 = 30;
const RATE: usize = 22050;
const BANDS: usize = 48;
const REST: f64 = 1.06;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VidLine {
    pub t: f64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct VidRenderInfo {
    pub duration: f64,
    pub beats: usize,
    pub drops: usize,
}

fn clamp(v: f64, a: f64, b: f64) -> f64 {
    v.min(b).max(a)
}
fn clamp01(v: f64) -> f64 {
    clamp(v, 0.0, 1.0)
}

/// hsla(h, s%, l%, a) CSS -> Rgba canvas.
fn hsla(h: f64, s: f64, l: f64, a: f32) -> Rgba {
    let s = s / 100.0;
    let l = l / 100.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h % 360.0) as i32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        ((r + m) * 255.0) as f32,
        ((g + m) * 255.0) as f32,
        ((b + m) * 255.0) as f32,
        a,
    ]
}

fn percentile(values: &[f32], q: f64) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    sorted[(clamp01(q) * (sorted.len() - 1) as f64).floor() as usize]
}

/// FFT radix-2 persis makeFFT JS (Float32Array, Hann, bit-reversal).
struct Fft {
    n: usize,
    cos: Vec<f32>,
    sin: Vec<f32>,
    rev: Vec<usize>,
    hann: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
    mag: Vec<f32>,
}

impl Fft {
    fn new(n: usize) -> Self {
        let bits = n.trailing_zeros();
        let cos = (0..n / 2)
            .map(|i| (-2.0 * std::f64::consts::PI * i as f64 / n as f64).cos() as f32)
            .collect();
        let sin = (0..n / 2)
            .map(|i| (-2.0 * std::f64::consts::PI * i as f64 / n as f64).sin() as f32)
            .collect();
        let rev = (0..n)
            .map(|i| {
                let mut r = 0usize;
                for b in 0..bits {
                    r |= ((i >> b) & 1) << (bits - 1 - b);
                }
                r
            })
            .collect();
        let hann = (0..n)
            .map(|i| {
                (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos()) as f32
            })
            .collect();
        Self {
            n,
            cos,
            sin,
            rev,
            hann,
            re: vec![0.0; n],
            im: vec![0.0; n],
            mag: vec![0.0; n / 2],
        }
    }

    fn mag(&mut self, samples: &[i16], start: i64) -> &[f32] {
        let n = self.n;
        for i in 0..n {
            let p = start + i as i64;
            let v = if p >= 0 && (p as usize) < samples.len() {
                samples[p as usize] as f32 / 32768.0
            } else {
                0.0
            };
            self.re[self.rev[i]] = v * self.hann[i];
            self.im[self.rev[i]] = 0.0;
        }
        let mut size = 2;
        while size <= n {
            let half = size / 2;
            let step = n / size;
            let mut i = 0;
            while i < n {
                for j in 0..half {
                    let a = i + j;
                    let b = a + half;
                    let k = j * step;
                    let tr = self.re[b] * self.cos[k] - self.im[b] * self.sin[k];
                    let ti = self.re[b] * self.sin[k] + self.im[b] * self.cos[k];
                    self.re[b] = self.re[a] - tr;
                    self.im[b] = self.im[a] - ti;
                    self.re[a] += tr;
                    self.im[a] += ti;
                }
                i += size;
            }
            size *= 2;
        }
        for i in 0..n / 2 {
            self.mag[i] = (self.re[i] as f64).hypot(self.im[i] as f64) as f32;
        }
        &self.mag
    }
}

fn analyze_spectrum(samples: &[i16], frames: usize) -> Vec<f32> {
    let n = 2048;
    let mut fft = Fft::new(n);
    let edges: Vec<f64> = (0..=BANDS)
        .map(|b| 40.0 * (9000.0f64 / 40.0).powf(b as f64 / BANDS as f64) * n as f64 / RATE as f64)
        .collect();
    let mut data = vec![0f32; frames * BANDS];
    for f in 0..frames {
        let start = ((f as f64 / FPS as f64) * RATE as f64).round() as i64 - (n / 2) as i64;
        let mag = fft.mag(samples, start).to_vec();
        for b in 0..BANDS {
            let lo = edges[b].floor() as usize;
            let hi = (lo + 1).max(edges[b + 1].ceil() as usize);
            let mut peak = 0f32;
            for k in lo..hi.min(n / 2) {
                peak = peak.max(mag[k]);
            }
            data[f * BANDS + b] = (20.0 * (peak as f64 + 1e-6).log10()) as f32;
        }
    }
    let mut refs = Vec::with_capacity(BANDS);
    let mut column = vec![0f32; frames];
    for b in 0..BANDS {
        for f in 0..frames {
            column[f] = data[f * BANDS + b];
        }
        refs.push(percentile(&column, 0.97));
    }
    let top = refs.iter().copied().fold(f32::MIN, f32::max);
    let mut prev = [0f32; BANDS];
    for f in 0..frames {
        for b in 0..BANDS {
            let r = refs[b].max(top - 30.0) as f64;
            let v = clamp01((data[f * BANDS + b] as f64 - (r - 26.0)) / 26.0).powf(1.7);
            let p = prev[b] as f64;
            prev[b] = (p + (v - p) * if v > p { 0.65 } else { 0.24 }) as f32;
            data[f * BANDS + b] = prev[b];
        }
    }
    data
}

#[derive(Debug, Clone, Copy)]
struct Beat {
    t: f64,
    strength: f64,
}

struct Rhythm {
    beats: Vec<Beat>,
    drops: Vec<f64>,
    level: Vec<f32>,
    step: f64,
}

impl Rhythm {
    fn level(&self, t: f64) -> f64 {
        if self.level.is_empty() {
            return 0.0;
        }
        let i = clamp((t / self.step).round(), 0.0, (self.level.len() - 1) as f64) as usize;
        self.level[i] as f64
    }
}

fn analyze_rhythm(samples: &[i16]) -> Rhythm {
    let n = 1024;
    let hop = 512;
    let step = hop as f64 / RATE as f64;
    let mut fft = Fft::new(n);
    let count = samples.len().div_ceil(hop);
    let mut flux = vec![0f32; count];
    let mut rms = vec![0f32; count];
    let mut last = vec![0f32; n / 2];
    for h in 0..count {
        let mag = fft.mag(samples, (h * hop) as i64 - (n / 2) as i64).to_vec();
        let mut low = 0.0f64;
        let mut all = 0.0f64;
        for k in 1..n / 2 {
            let v = (mag[k] as f64).ln_1p();
            let d = (v - last[k] as f64).max(0.0);
            if k <= 8 {
                low += d;
            }
            all += d;
            last[k] = v as f32;
        }
        flux[h] = (low / 8.0 + (all / (n / 2) as f64) * 2.5) as f32;
        let mut sum = 0.0f64;
        let mut cnt = 0usize;
        for i in h * hop..samples.len().min(h * hop + hop) {
            sum += (samples[i] as f64 / 32768.0).powi(2);
            cnt += 1;
        }
        rms[h] = (sum / cnt.max(1) as f64).sqrt() as f32;
    }
    let ceiling = {
        let c = percentile(&flux, 0.98);
        if c == 0.0 { 1.0 } else { c as f64 }
    };
    let mut beats: Vec<Beat> = Vec::new();
    if count > 6 {
        for h in 3..count - 3 {
            if (h - 3..=h + 3).any(|j| flux[j] > flux[h]) {
                continue;
            }
            let lo = h.saturating_sub(22);
            let hi = (h + 22).min(count);
            let mean: f64 = flux[lo..hi].iter().map(|v| *v as f64).sum::<f64>() / (hi - lo) as f64;
            let strength = clamp01((flux[h] as f64 - mean * 1.25) / (ceiling * 0.75));
            if strength < 0.14 {
                continue;
            }
            let t = h as f64 * step;
            if let Some(prev) = beats.last_mut() {
                if t - prev.t < 0.24 {
                    if strength > prev.strength {
                        *prev = Beat { t, strength };
                    }
                    continue;
                }
            }
            beats.push(Beat { t, strength });
        }
    }
    let span = (1.0 / step).round() as i64;
    let mut acc = vec![0f64; count + 1];
    for h in 0..count {
        acc[h + 1] = acc[h] + rms[h] as f64;
    }
    let mean = |a: i64, b: i64| -> f64 {
        let x = a.max(0) as usize;
        let y = b.min(count as i64).max(0) as usize;
        if y > x {
            (acc[y] - acc[x]) / (y - x) as f64
        } else {
            0.0
        }
    };
    let smooth: Vec<f32> = (0..count)
        .map(|h| mean(h as i64 - span, h as i64 + span) as f32)
        .collect();
    let lo = percentile(&smooth, 0.08) as f64;
    let hi = percentile(&smooth, 0.92) as f64;
    let range = (hi - lo).max(0.02);
    let level: Vec<f32> = smooth
        .iter()
        .map(|v| clamp01((*v as f64 - lo) / range) as f32)
        .collect();
    let window = (2.5 / step).round() as i64;
    let mut jumps: Vec<(f64, f64)> = Vec::new();
    let mut h = window;
    while h < count as i64 - window {
        let before = clamp01((mean(h - window, h) - lo) / range);
        let after = clamp01((mean(h, h + window) - lo) / range);
        if after - before > 0.22 && after > 0.6 {
            jumps.push((h as f64 * step, after - before));
        }
        h += 4;
    }
    jumps.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut drops: Vec<f64> = Vec::new();
    for (t, _) in jumps {
        if drops.iter().any(|d| (d - t).abs() < 12.0) {
            continue;
        }
        let near = beats
            .iter()
            .filter(|b| (b.t - t).abs() < 0.6)
            .max_by(|a, b| a.strength.total_cmp(&b.strength));
        drops.push(near.map(|b| b.t).unwrap_or(t));
    }
    drops.sort_by(|a, b| a.total_cmp(b));
    Rhythm {
        beats,
        drops,
        level,
        step,
    }
}

fn mulberry(seed: i32) -> impl FnMut() -> f64 {
    let mut seed = seed;
    move || {
        seed = seed.wrapping_add(0x6d2b79f5);
        let mut t = (seed ^ ((seed as u32 >> 15) as i32)).wrapping_mul(1 | seed);
        t = t.wrapping_add((t ^ ((t as u32 >> 7) as i32)).wrapping_mul(61 | t)) ^ t;
        ((t ^ ((t as u32 >> 14) as i32)) as u32) as f64 / 4294967296.0
    }
}

fn smooth_noise(seed: i32) -> impl Fn(f64) -> f64 {
    let mut random = mulberry(seed);
    let table: Vec<f32> = (0..512).map(|_| (random() * 2.0 - 1.0) as f32).collect();
    move |x: f64| {
        let i = x.floor();
        let f = x - i;
        let ease = f * f * (3.0 - 2.0 * f);
        let a = table[(i as i64 & 511) as usize] as f64;
        let b = table[((i as i64 + 1) & 511) as usize] as f64;
        a + (b - a) * ease
    }
}

fn shake_drive(spectrum: &[f32], frames: usize, rhythm: &Rhythm) -> Vec<f32> {
    let mut drive = vec![0f32; frames];
    let mut value = 0.0f64;
    let mut beat = 0usize;
    for i in 0..frames {
        let t = i as f64 / FPS as f64;
        let bass: f64 = (0..10).map(|b| spectrum[i * BANDS + b] as f64).sum::<f64>() / 10.0;
        while beat < rhythm.beats.len() && rhythm.beats[beat].t <= t {
            beat += 1;
        }
        let kick = if beat > 0 {
            let hit = rhythm.beats[beat - 1];
            hit.strength * (-(t - hit.t) / 0.22).exp()
        } else {
            0.0
        };
        let level = rhythm.level(t);
        let mut raw = (bass * 0.75 + kick * 0.55) * (0.34 + 0.66 * level * level);
        for drop in &rhythm.drops {
            if t >= *drop && t - drop < 1.0 {
                raw = raw.max((-(t - drop) / 0.35).exp());
            }
        }
        value += (raw - value) * if raw > value { 0.55 } else { 0.14 };
        drive[i] = clamp01((value - 0.06) / 0.7) as f32;
    }
    drive
}

fn fringe(canvas: &mut Canvas, w: usize, h: usize, shift: usize) {
    let source = canvas.data().to_vec();
    let px = canvas.data_mut();
    let row = w * 4;
    let step = shift * 4;
    for y in 0..h {
        let start = y * row;
        let mut x = start;
        while x < start + row - step {
            px[x] = source[x + step];
            x += 4;
        }
        let mut x = start + step + 2;
        while x < start + row {
            px[x] = source[x - step];
            x += 4;
        }
    }
}

fn accent_hue(base: &RgbaImage) -> f64 {
    let mut small = Canvas::new(64, 36);
    small.draw_image_rect(base, 0.0, 0.0, 64.0, 36.0);
    let px = small.data();
    let mut bins = [0f64; 36];
    for p in px.chunks_exact(4) {
        let (r, g, b) = (
            p[0] as f64 / 255.0,
            p[1] as f64 / 255.0,
            p[2] as f64 / 255.0,
        );
        let max = r.max(g).max(b);
        let d = max - r.min(g).min(b);
        if max < 0.2 || d / if max == 0.0 { 1.0 } else { max } < 0.25 {
            continue;
        }
        let mut hue = if max == r {
            ((g - b) / d) % 6.0
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        hue = (hue * 60.0 + 360.0) % 360.0;
        bins[((hue / 10.0).floor() as usize) % 36] += (d / max) * max;
    }
    let mut best: i64 = -1;
    let mut score = 20.0f64;
    for i in 0..36 {
        let v = bins[(i + 35) % 36] + bins[i] * 2.0 + bins[(i + 1) % 36];
        if v > score {
            score = v;
            best = i as i64;
        }
    }
    if best < 0 {
        215.0
    } else {
        best as f64 * 10.0 + 5.0
    }
}

fn build_shade(w: u32, h: u32, s: f64) -> Canvas {
    let (wf, hf) = (w as f32, h as f32);
    let mut c = Canvas::new(w, h);
    c.fill_rect(
        0.0,
        0.0,
        wf,
        hf * 0.17,
        &Fill::Linear {
            x0: 0.0,
            y0: 0.0,
            x1: 0.0,
            y1: hf * 0.17,
            stops: vec![
                (0.0, rgba([6, 4, 24], 0.62)),
                (0.5, rgba([6, 4, 24], 0.36)),
                (1.0, rgba([6, 4, 24], 0.0)),
            ],
        },
    );
    c.fill_rect(
        0.0,
        hf * 0.62,
        wf,
        hf * 0.38,
        &Fill::Linear {
            x0: 0.0,
            y0: hf * 0.62,
            x1: 0.0,
            y1: hf,
            stops: vec![(0.0, rgba([6, 4, 24], 0.0)), (1.0, rgba([6, 4, 24], 0.45))],
        },
    );
    c.fill_rect(
        0.0,
        0.0,
        wf,
        hf,
        &Fill::Radial {
            cx: wf / 2.0,
            cy: hf / 2.0,
            r0: hf * 0.45,
            r1: wf * 0.64,
            stops: vec![(0.0, rgba([0, 0, 0], 0.0)), (1.0, rgba([0, 0, 0], 0.38))],
        },
    );
    c.fill_rect(
        0.0,
        (h as f64 * 0.092).round() as f32,
        wf,
        (1.5 * s).round().max(1.0) as f32,
        &Fill::Color(rgba([255, 255, 255], 0.32)),
    );
    c
}

/// squeezed() JS: teks tengah di (x,y), skala x min(squeeze, maxWidth/width).
#[allow(clippy::too_many_arguments)]
fn squeezed(
    c: &mut Canvas,
    cache: &mut GlyphCache,
    text: &str,
    x: f64,
    y: f64,
    px: f32,
    max_width: f64,
    squeeze: f64,
    stroke: Option<f32>,
    color: Rgba,
) {
    let width = c.measure(cache, VIDSANS, px, text, 0.0) as f64;
    let width = if width == 0.0 { 1.0 } else { width };
    let k = squeeze.min(max_width / width);
    c.save();
    c.translate(x as f32, y as f32);
    c.scale(k as f32, 1.0);
    if let Some(sw) = stroke {
        c.draw_text(
            cache,
            VIDSANS,
            px,
            text,
            0.0,
            0.0,
            0.5,
            0.0,
            &Fill::Color(color),
            Some(sw),
        );
    }
    c.draw_text(
        cache,
        VIDSANS,
        px,
        text,
        0.0,
        0.0,
        0.5,
        0.0,
        &Fill::Color(color),
        None,
    );
    c.restore();
}

fn wrap_line(
    c: &Canvas,
    cache: &mut GlyphCache,
    text: &str,
    px: f32,
    max_width: f64,
) -> Vec<String> {
    if c.measure(cache, VIDSANS, px, text, 0.0) as f64 * 0.84 <= max_width * 1.2 {
        return vec![text.to_string()];
    }
    let has_space = text.contains(' ');
    let words: Vec<String> = if has_space {
        text.split_whitespace().map(str::to_string).collect()
    } else {
        text.chars().map(|ch| ch.to_string()).collect()
    };
    let joiner = if has_space { " " } else { "" };
    let mut best = vec![text.to_string()];
    let mut score = f64::INFINITY;
    for i in 1..words.len() {
        let pair = [words[..i].join(joiner), words[i..].join(joiner)];
        let widest = pair
            .iter()
            .map(|p| c.measure(cache, VIDSANS, px, p, 0.0) as f64)
            .fold(0.0, f64::max);
        if widest < score {
            score = widest;
            best = pair.to_vec();
        }
    }
    best
}

pub fn stamp(s: f64) -> String {
    format!(
        "{}:{:02}",
        (s / 60.0).floor() as i64,
        (s % 60.0).floor() as i64
    )
}

const BASE: [(f64, f64); 4] = [(0.0, 0.969), (0.33, 0.912), (0.6, 0.884), (1.0, 0.874)];

fn baseline(p: f64, h: f64) -> f64 {
    for i in 1..BASE.len() {
        if p <= BASE[i].0 {
            let (a, ya) = BASE[i - 1];
            let (b, yb) = BASE[i];
            return (ya + ((yb - ya) * (p - a)) / (b - a)) * h;
        }
    }
    BASE[BASE.len() - 1].1 * h
}

fn canvas_to_image(c: &Canvas) -> RgbaImage {
    let mut img = RgbaImage::from_raw(c.width(), c.height(), c.data().to_vec())
        .unwrap_or_else(|| RgbaImage::new(c.width(), c.height()));
    // Base dianggap opak (thumbnail/foto); alpha premul canvas tidak
    // boleh ter-premultiply dua kali di PreparedImage.
    for p in img.pixels_mut() {
        p[3] = 255;
    }
    img
}

fn fallback_background() -> RgbaImage {
    let mut c = Canvas::new(1280, 720);
    c.fill_rect(
        0.0,
        0.0,
        1280.0,
        720.0,
        &Fill::Linear {
            x0: 0.0,
            y0: 0.0,
            x1: 1280.0,
            y1: 720.0,
            stops: vec![
                (0.0, rgb([0x0b, 0x10, 0x30])),
                (0.55, rgb([0x2b, 0x3f, 0xae])),
                (1.0, rgb([0x7f, 0xd4, 0xff])),
            ],
        },
    );
    canvas_to_image(&c)
}

/// Decode gambar dengan cap dimensi (anti decompression bomb).
/// Cek format + dimensi dari header saja, tanpa decode piksel.
/// Untuk jalur simpan bg di proses bot utama; decode penuh di child.
pub fn validate_image_header(bytes: &[u8]) -> Result<(), String> {
    let reader = image::io::Reader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("gambar tidak dikenal: {e}"))?;
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| format!("gambar rusak: {e}"))?;
    if w == 0 || h == 0 || w > 8192 || h > 8192 || w as u64 * h as u64 > 40_000_000 {
        return Err(format!("gambar terlalu besar ({w}x{h})"));
    }
    Ok(())
}

pub fn decode_image_capped(bytes: &[u8]) -> Result<RgbaImage, String> {
    let reader = image::io::Reader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("gambar tidak dikenal: {e}"))?;
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| format!("gambar rusak: {e}"))?;
    if w == 0 || h == 0 || w > 8192 || h > 8192 || w as u64 * h as u64 > 40_000_000 {
        return Err(format!("gambar terlalu besar ({w}x{h})"));
    }
    let img = image::load_from_memory(bytes).map_err(|e| format!("decode gambar: {e}"))?;
    Ok(img.to_rgba8())
}

fn image_background(bg: Option<&Path>, bw: u32, bh: u32) -> Result<RgbaImage, String> {
    let image = match bg {
        Some(path) => {
            let bytes = std::fs::read(path).map_err(|e| format!("baca background: {e}"))?;
            decode_image_capped(&bytes)?
        }
        None => fallback_background(),
    };
    let mut c = Canvas::new(bw, bh);
    if image.width() as f64 / image.height() as f64 >= 1.3 {
        c.draw_image_cover(&image, 0.0, 0.0, bw as f32, bh as f32);
    } else {
        let mut small = Canvas::new(48, 27);
        small.draw_image_cover(&image, 0.0, 0.0, 48.0, 27.0);
        let mut mid = Canvas::new(192, 108);
        mid.draw_canvas_rect(&small, 0.0, 0.0, 192.0, 108.0);
        // ctx.filter blur(4px) saat drawImage small->mid; di sini blur
        // sesudah upscale, hasil visual setara untuk latar buram.
        let mut mid_img = canvas_to_image(&mid);
        blur_rgba(&mut mid_img, 8.0);
        c.draw_image_rect(&mid_img, 0.0, 0.0, bw as f32, bh as f32);
        c.fill_rect(
            0.0,
            0.0,
            bw as f32,
            bh as f32,
            &Fill::Color(rgba([0, 0, 0], 0.35)),
        );
        let scale = (bw as f64 / image.width() as f64).min(bh as f64 / image.height() as f64) * 0.9;
        let dw = image.width() as f64 * scale;
        let dh = image.height() as f64 * scale;
        c.draw_image_rect(
            &image,
            ((bw as f64 - dw) / 2.0) as f32,
            ((bh as f64 - dh) * 0.4) as f32,
            dw as f32,
            dh as f32,
        );
    }
    Ok(canvas_to_image(&c))
}

fn blur_rgba(img: &mut RgbaImage, blur: f32) {
    let (w, h) = (img.width() as usize, img.height() as usize);
    for ch in 0..3 {
        let mut alpha: Vec<f32> = img
            .as_raw()
            .chunks_exact(4)
            .map(|p| p[ch] as f32 / 255.0)
            .collect();
        blur_alpha(&mut alpha, w, h, blur);
        for (p, v) in img.as_mut().chunks_exact_mut(4).zip(alpha) {
            p[ch] = (v * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
}

fn decode_audio(ffmpeg: &Path, audio: &Path) -> Result<Vec<i16>, String> {
    // Audio bisa dari user: whitelist protokol supaya playlist jahat
    // (m3u8/concat) tidak membaca file/URL lain di panel.
    let args: Vec<String> = [
        "-nostdin",
        "-loglevel",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-i",
        &audio.to_string_lossy(),
        "-vn",
        "-map",
        "0:a:0",
        "-ac",
        "1",
        "-ar",
        &RATE.to_string(),
        "-f",
        "s16le",
        "pipe:1",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let raw = run_cmd(ffmpeg, &args, Duration::from_secs(300), &[])
        .map_err(|e| format!("Audio tidak bisa dibaca. {e}"))?;
    if raw.len() < RATE {
        return Err("Audio tidak bisa dibaca.".to_string());
    }
    // Durasi metadata bisa bohong; sampel nyata yang menentukan.
    // run_cmd memotong stdout di 64MiB, jadi yang menyentuh cap = kepanjangan.
    if raw.len() >= 64 * 1024 * 1024 - 2 || raw.len() as f64 / 2.0 / RATE as f64 > 725.0 {
        return Err("Videonya kepanjangan, maksimal 12 menit".to_string());
    }
    Ok(raw
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect())
}

/// maxrate render.js: budget 60MB (720p) / 95MB (1080p).
pub fn maxrate_kbps(hd: bool, duration: f64) -> i64 {
    let budget = (if hd { 95 } else { 60 }) as f64 * 1024.0 * 1024.0 * 8.0;
    let cap: f64 = if hd { 6000.0 } else { 3200.0 };
    (cap.min(300.0f64.max((budget / duration.max(1.0) - 128000.0) / 1000.0))).round() as i64
}

/// drawImage(base, sx, sy, sw, sh, 0, 0, W, H) JS: bilinear manual.
/// tiny-skia draw_pixmap full-frame opt-z ~60ms/frame; loop opt-3 ini
/// jauh lebih murah. Base opak (alpha dipaksa 255 di image_background).
fn blit_base(canvas: &mut Canvas, base: &RgbaImage, sx: f64, sy: f64, sw: f64, sh: f64) {
    let (dw, dh) = (canvas.width() as usize, canvas.height() as usize);
    let (bw, bh) = (base.width() as i64, base.height() as i64);
    let src = base.as_raw();
    let dst = canvas.data_mut();
    let kx = sw / dw as f64;
    let ky = sh / dh as f64;
    // peta kolom sekali per frame: (offset xa, offset xb, bobot tx 0..256)
    let cols: Vec<(usize, usize, u32)> = (0..dw)
        .map(|x| {
            let fx = sx + (x as f64 + 0.5) * kx - 0.5;
            let x0 = fx.floor() as i64;
            let tx = ((fx - x0 as f64) * 256.0).round() as u32;
            (
                x0.clamp(0, bw - 1) as usize * 4,
                (x0 + 1).clamp(0, bw - 1) as usize * 4,
                tx.min(256),
            )
        })
        .collect();
    for y in 0..dh {
        let fy = sy + (y as f64 + 0.5) * ky - 0.5;
        let y0 = fy.floor() as i64;
        let ty = (((fy - y0 as f64) * 256.0).round() as u32).min(256);
        let row_a = y0.clamp(0, bh - 1) as usize * bw as usize * 4;
        let row_b = (y0 + 1).clamp(0, bh - 1) as usize * bw as usize * 4;
        let drow = y * dw * 4;
        for (x, (xa, xb, tx)) in cols.iter().enumerate() {
            let o = drow + x * 4;
            for c in 0..3 {
                let top = (src[row_a + xa + c] as u32 * (256 - tx)
                    + src[row_a + xb + c] as u32 * tx)
                    >> 8;
                let bot = (src[row_b + xa + c] as u32 * (256 - tx)
                    + src[row_b + xb + c] as u32 * tx)
                    >> 8;
                dst[o + c] = ((top * (256 - ty) + bot * ty) >> 8) as u8;
            }
            dst[o + 3] = 255;
        }
    }
}

/// Render penuh worker.js: analisis + frame streaming ke ffmpeg.
#[allow(clippy::too_many_arguments)]
pub fn render_vid(
    ffmpeg: &Path,
    audio: &Path,
    bg: Option<&Path>,
    out: &Path,
    width: u32,
    height: u32,
    title: &str,
    artist: &str,
    lyrics: &[VidLine],
    progress: &mut dyn FnMut(f64),
) -> Result<VidRenderInfo, String> {
    let (w, h) = (width as f64, height as f64);
    let s = h / 720.0;
    // Math.ceil((W*1.1)/2)*2 persis, termasuk artefak float 720->794.
    let bw = ((w * 1.1) / 2.0).ceil() * 2.0;
    let bh = ((h * 1.1) / 2.0).ceil() * 2.0;

    let samples = decode_audio(ffmpeg, audio)?;
    let duration = samples.len() as f64 / RATE as f64;
    let frames = (duration * FPS as f64).ceil() as usize;
    progress(0.0);
    let spectrum = analyze_spectrum(&samples, frames);
    progress(0.0);
    let rhythm = analyze_rhythm(&samples);
    drop(samples);
    let base_img = image_background(bg, bw as u32, bh as u32)?;
    let hue = accent_hue(&base_img);
    let base = base_img;
    let drive = shake_drive(&spectrum, frames, &rhythm);
    let noise = [
        smooth_noise(11),
        smooth_noise(29),
        smooth_noise(47),
        smooth_noise(83),
    ];
    let accent = |a: f32| hsla(hue, 95.0, 64.0, a);

    let mut canvas = Canvas::new(width, height);
    let shade = build_shade(width, height, s);
    let column = (10.0 * s).round().max(6.0);
    let half = ((w / 2.0) / column).ceil() as usize;
    let block = (6.0 * s).round().max(3.0);
    let panel = Fill::Linear {
        x0: 0.0,
        y0: (h * 0.82) as f32,
        x1: 0.0,
        y1: height as f32,
        stops: vec![
            (0.0, hsla(hue, 62.0, 24.0, 0.93)),
            (1.0, hsla(hue, 58.0, 10.0, 0.97)),
        ],
    };

    let mut cache = GlyphCache::new(64.0);
    let mut label = Canvas::new(width, height);
    if !artist.is_empty() {
        squeezed(
            &mut label,
            &mut cache,
            &artist.to_uppercase(),
            w / 2.0,
            h * 0.924,
            (27.0 * s).round() as f32,
            w * 0.42,
            0.84,
            None,
            rgba([235, 238, 255], 0.86),
        );
    }
    squeezed(
        &mut label,
        &mut cache,
        &title.to_uppercase(),
        w / 2.0,
        if artist.is_empty() {
            h * 0.956
        } else {
            h * 0.975
        },
        (36.0 * s).round() as f32,
        w * 0.5,
        0.86,
        Some((0.8 * s) as f32),
        rgb([255, 255, 255]),
    );

    let maxrate = maxrate_kbps(height >= 1080, duration);
    let args: Vec<String> = vec![
        "-nostdin".into(),
        "-y".into(),
        "-loglevel".into(),
        "error".into(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgba".into(),
        "-s".into(),
        format!("{width}x{height}"),
        "-r".into(),
        FPS.to_string(),
        "-protocol_whitelist".into(),
        "file,pipe".into(),
        "-i".into(),
        "pipe:0".into(),
        "-protocol_whitelist".into(),
        "file,pipe".into(),
        "-i".into(),
        audio.to_string_lossy().into_owned(),
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "1:a:0".into(),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "veryfast".into(),
        "-tune".into(),
        "animation".into(),
        "-crf".into(),
        "23".into(),
        "-maxrate".into(),
        format!("{maxrate}k"),
        "-bufsize".into(),
        format!("{}k", maxrate * 2),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "128k".into(),
        "-ar".into(),
        "44100".into(),
        "-ac".into(),
        "2".into(),
        "-t".into(),
        format!("{duration:.3}"),
        "-movflags".into(),
        "+faststart".into(),
        out.to_string_lossy().into_owned(),
    ];
    let mut cmd = Command::new(ffmpeg);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    configure_child(&mut cmd);
    let mut encoder = cmd.spawn().map_err(|e| format!("spawn ffmpeg: {e}"))?;
    let pid = encoder.id();
    let stderr = Arc::new(Mutex::new(String::new()));
    if let Some(mut pipe) = encoder.stderr.take() {
        let buf = Arc::clone(&stderr);
        std::thread::spawn(move || {
            use std::io::Read;
            let mut b = [0u8; 2048];
            while let Ok(n) = pipe.read(&mut b) {
                if n == 0 {
                    break;
                }
                if let Ok(mut s) = buf.lock() {
                    s.push_str(&String::from_utf8_lossy(&b[..n]));
                    if s.len() > 4000 {
                        let mut drain = s.len() - 3000;
                        while drain < s.len() && !s.is_char_boundary(drain) {
                            drain += 1;
                        }
                        s.drain(..drain);
                    }
                }
            }
        });
    }
    let mut stdin = encoder.stdin.take().ok_or("ffmpeg stdin hilang")?;

    let mut wrapped: HashMap<usize, Vec<String>> = HashMap::new();
    let mut beat_index = 0usize;
    let mut lyric_index: i64 = -1;
    let mut bands_half = vec![0f64; half];
    let mut write_err: Option<String> = None;

    for i in 0..frames {
        if matches!(encoder.try_wait(), Ok(Some(_))) {
            break;
        }
        let t = i as f64 / FPS as f64;
        while beat_index < rhythm.beats.len() && rhythm.beats[beat_index].t <= t {
            beat_index += 1;
        }
        let level = rhythm.level(t);
        let punch = if beat_index > 0 {
            let hit = rhythm.beats[beat_index - 1];
            hit.strength * (-(t - hit.t) / 0.16).exp() * (0.35 + 0.65 * level)
        } else {
            0.0
        };
        let force = drive[i] as f64;

        let zoom = REST - 0.016 * force;
        let sw = bw / zoom;
        let sh = bh / zoom;
        let move_x = force * 12.5 * s * (noise[0](t * 3.2) + 0.45 * noise[1](t * 8.0));
        let move_y = force * 10.0 * s * (noise[2](t * 3.2) + 0.45 * noise[3](t * 8.0));
        canvas.set_alpha(1.0);
        blit_base(
            &mut canvas,
            &base,
            clamp((bw - sw) / 2.0 - move_x / zoom, 0.0, bw - sw),
            clamp((bh - sh) / 2.0 - move_y / zoom, 0.0, bh - sh),
            sw,
            sh,
        );
        let shift = (clamp01((force - 0.3) / 0.6) * 3.5 * s).round() as i64;
        if shift >= 1 {
            fringe(&mut canvas, width as usize, height as usize, shift as usize);
        }
        canvas.composite_over(&shade);

        let offset = i * BANDS;
        for c in 0..half {
            let p = clamp01((c as f64 * column + column / 2.0) / (w / 2.0));
            let f = if p >= 0.27 {
                (p - 0.27) / 0.73
            } else {
                ((0.27 - p) / 0.27) * 0.42
            };
            let pos = clamp01(f) * (BANDS - 1) as f64;
            let lo = pos.floor() as usize;
            let hi = (lo + 1).min(BANDS - 1);
            let value = spectrum[offset + lo] as f64 * (1.0 - (pos - lo as f64))
                + spectrum[offset + hi] as f64 * (pos - lo as f64);
            let taper = if p < 0.27 {
                0.35 + (p / 0.27) * 0.65
            } else {
                1.0 - (p - 0.27) * 0.62
            };
            let height_v = value * taper * h * 0.125 * (0.72 + 0.28 * level + 0.3 * punch);
            bands_half[c] = ((baseline(p, h) - height_v) / block).round() * block;
        }
        // Vertices panel: bentuk tangga yang sama dengan tops JS, titik
        // kolinear dibuang supaya stroke tiny-skia lebih murah.
        let y_of = |c: usize| -> f64 {
            if c < half {
                bands_half[c]
            } else {
                bands_half[half * 2 - 1 - c]
            }
        };
        let mut pb = PathBuilder::new();
        pb.move_to(0.0, y_of(0) as f32);
        let mut prev_y = y_of(0);
        for c in 1..half * 2 {
            let x = ((c as f64 * column).min(w)) as f32;
            let y = y_of(c);
            if y != prev_y {
                pb.line_to(x, prev_y as f32);
                pb.line_to(x, y as f32);
                prev_y = y;
            }
        }
        pb.line_to(width as f32, prev_y as f32);
        if let Some(path) = pb.clone().finish() {
            canvas.stroke_path_miter(
                &path,
                ((11.0 + 8.0 * punch) * s) as f32,
                accent((0.22 + 0.2 * punch) as f32),
            );
            canvas.stroke_path_miter(&path, (5.0 * s) as f32, accent(0.98));
        }
        pb.line_to(width as f32, height as f32);
        pb.line_to(0.0, height as f32);
        pb.close();
        if let Some(path) = pb.finish() {
            canvas.fill_path(&path, &panel);
        }

        canvas.composite_over(&label);
        let ts_px = (19.0 * s).round() as f32;
        for (text, x) in [(stamp(t), w * 0.2), (stamp(duration), w * 0.8)] {
            canvas.draw_text(
                &mut cache,
                VIDSANS,
                ts_px,
                &text,
                x as f32,
                (h * 0.966) as f32,
                0.5,
                0.0,
                &Fill::Color(rgba([225, 230, 255], 0.72)),
                None,
            );
        }
        canvas.fill_rect(
            0.0,
            (h - 4.0 * s) as f32,
            width as f32,
            (4.0 * s) as f32,
            &Fill::Color(rgba([255, 255, 255], 0.14)),
        );
        canvas.fill_rect(
            0.0,
            (h - 4.0 * s) as f32,
            (w * clamp01(t / duration)) as f32,
            (4.0 * s) as f32,
            &Fill::Color(accent(1.0)),
        );

        while (lyric_index + 1) < lyrics.len() as i64 && lyrics[(lyric_index + 1) as usize].t <= t {
            lyric_index += 1;
        }
        if !lyrics.is_empty() {
            let line = if lyric_index >= 0 {
                Some(&lyrics[lyric_index as usize])
            } else {
                None
            };
            let following = lyrics
                .iter()
                .skip((lyric_index + 1).max(0) as usize)
                .find(|x| !x.text.is_empty());
            if let Some(line) = line.filter(|l| !l.text.is_empty()) {
                let age = t - line.t;
                let until = lyrics
                    .get((lyric_index + 1) as usize)
                    .map(|n| n.t)
                    .unwrap_or_else(|| duration.min(line.t + 8.0))
                    - t;
                let alpha = clamp01((age / 0.18).min(until / 0.14));
                let ease = 1.0 - (1.0 - clamp01(age / 0.25)).powi(3);
                let idx = lyric_index as usize;
                if !wrapped.contains_key(&idx) {
                    let parts = wrap_line(
                        &canvas,
                        &mut cache,
                        &line.text,
                        (40.0 * s).round() as f32,
                        w * 0.9,
                    );
                    wrapped.insert(idx, parts);
                }
                let parts = wrapped.get(&idx).unwrap().clone();
                let size =
                    (((if parts.len() > 1 { 30.0 } else { 42.0 }) * s * (1.0 + 0.05 * punch))
                        .round()) as f32;
                for (n, part) in parts.iter().enumerate() {
                    let y = (if parts.len() > 1 {
                        h * 0.043 + n as f64 * h * 0.042
                    } else {
                        h * 0.062
                    }) + (1.0 - ease) * 12.0 * s;
                    let tear = if age < 0.18 {
                        (1.0 - age / 0.18) * 11.0 * s
                    } else {
                        0.0
                    };
                    if tear > 0.5 {
                        canvas.set_lighter(true);
                        canvas.set_alpha((alpha * 0.6) as f32);
                        squeezed(
                            &mut canvas,
                            &mut cache,
                            part,
                            w / 2.0 - tear,
                            y,
                            size,
                            w * 0.92,
                            0.84,
                            None,
                            rgb([0, 0xe5, 0xff]),
                        );
                        squeezed(
                            &mut canvas,
                            &mut cache,
                            part,
                            w / 2.0 + tear,
                            y,
                            size,
                            w * 0.92,
                            0.84,
                            None,
                            rgb([0xff, 0x2e, 0x88]),
                        );
                        canvas.set_lighter(false);
                    }
                    canvas.set_alpha((alpha * 0.55) as f32);
                    squeezed(
                        &mut canvas,
                        &mut cache,
                        part,
                        w / 2.0 + 2.0 * s,
                        y + 2.0 * s,
                        size,
                        w * 0.92,
                        0.84,
                        None,
                        rgb([0x08, 0x06, 0x1c]),
                    );
                    canvas.set_alpha(alpha as f32);
                    squeezed(
                        &mut canvas,
                        &mut cache,
                        part,
                        w / 2.0,
                        y,
                        size,
                        w * 0.92,
                        0.84,
                        None,
                        rgb([255, 255, 255]),
                    );
                }
            }
            if let Some(following) = following {
                canvas.set_alpha(0.7);
                squeezed(
                    &mut canvas,
                    &mut cache,
                    &following.text,
                    w / 2.0 + 1.5 * s,
                    h * 0.132 + 1.5 * s,
                    (24.0 * s).round() as f32,
                    w * 0.8,
                    0.84,
                    None,
                    rgb([0x08, 0x06, 0x1c]),
                );
                canvas.set_alpha(0.72);
                squeezed(
                    &mut canvas,
                    &mut cache,
                    &following.text,
                    w / 2.0,
                    h * 0.132,
                    (24.0 * s).round() as f32,
                    w * 0.8,
                    0.84,
                    None,
                    rgb([0xe8, 0xec, 0xff]),
                );
            }
            canvas.set_alpha(1.0);
        }

        let fade = (1.0 - t / 0.9).max(1.0 - (duration - t) / 1.6);
        if fade > 0.0 {
            // toFixed(3) JS
            let a = (clamp01(fade) * 1000.0).round() / 1000.0;
            canvas.fill_rect(
                0.0,
                0.0,
                width as f32,
                height as f32,
                &Fill::Color(rgba([0, 0, 0], a as f32)),
            );
        }

        if let Err(e) = stdin.write_all(canvas.data()) {
            write_err = Some(format!("tulis frame ke ffmpeg: {e}"));
            break;
        }
        if i % 30 == 0 {
            progress(i as f64 / frames as f64);
        }
    }
    drop(stdin);
    let status = encoder.wait().map_err(|e| format!("tunggu ffmpeg: {e}"))?;
    kill_group(pid);
    if !status.success() {
        let tail = stderr.lock().map(|s| s.clone()).unwrap_or_default();
        let tail: String = tail
            .chars()
            .rev()
            .take(600)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        return Err(if tail.trim().is_empty() {
            format!("ffmpeg keluar {}", status.code().unwrap_or(-1))
        } else {
            tail.trim().to_string()
        });
    }
    if let Some(e) = write_err {
        return Err(e);
    }
    Ok(VidRenderInfo {
        duration,
        beats: rhythm.beats.len(),
        drops: rhythm.drops.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baseline_panel_like_js() {
        assert!((baseline(0.0, 720.0) - 0.969 * 720.0).abs() < 1e-9);
        assert!((baseline(0.33, 720.0) - 0.912 * 720.0).abs() < 1e-9);
        assert!((baseline(1.0, 720.0) - 0.874 * 720.0).abs() < 1e-9);
        assert!((baseline(0.465, 720.0) - 0.898 * 720.0).abs() < 1e-6);
    }

    #[test]
    fn mulberry_and_noise_deterministic() {
        let mut a = mulberry(11);
        let mut b = mulberry(11);
        for _ in 0..8 {
            assert_eq!(a(), b());
        }
        let n = smooth_noise(11);
        assert!(n(0.0).abs() <= 1.0 && n(3.7).abs() <= 1.0);
        assert_eq!(n(2.5), smooth_noise(11)(2.5));
    }

    #[test]
    fn fft_peak_at_sine_frequency() {
        // sine 1000Hz di RATE 22050, N=2048: bin ~92.9
        let samples: Vec<i16> = (0..4096)
            .map(|i| {
                (0.8 * 32767.0
                    * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / RATE as f64).sin())
                    as i16
            })
            .collect();
        let mut fft = Fft::new(2048);
        let mag = fft.mag(&samples, 1024).to_vec();
        let peak = mag
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i)
            .unwrap();
        assert!((90..=96).contains(&peak), "peak bin {peak}");
        assert!(mag[peak] > 100.0, "mag {}", mag[peak]);
    }

    #[test]
    fn spectrum_and_rhythm_on_kicks() {
        // kick tiap 0.5 detik seperti harness referensi, 4 detik
        let mut samples = vec![0i16; RATE * 4];
        for (i, s) in samples.iter_mut().enumerate() {
            let t = i as f64 / RATE as f64;
            let lt = t % 0.5;
            let mut v = 0.2 * (2.0 * std::f64::consts::PI * 440.0 * t).sin();
            if t >= 0.5 {
                v += 0.7 * (-lt / 0.11).exp() * (2.0 * std::f64::consts::PI * 60.0 * lt).sin();
            }
            *s = (v.clamp(-1.0, 1.0) * 32767.0) as i16;
        }
        let spec = analyze_spectrum(&samples, 120);
        assert_eq!(spec.len(), 120 * BANDS);
        assert!(spec.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(spec.iter().any(|v| *v > 0.3), "spectrum harus hidup");
        let rhythm = analyze_rhythm(&samples);
        assert!(rhythm.beats.len() >= 5, "beats {}", rhythm.beats.len());
    }

    #[test]
    fn maxrate_budget_like_js() {
        assert_eq!(maxrate_kbps(false, 8.0), 3200);
        assert_eq!(maxrate_kbps(true, 8.0), 6000);
        // 720 detik 720p: (60MiB*8/720-128000)/1000 = 571.3 -> 571
        assert_eq!(maxrate_kbps(false, 720.0), 571);
        assert_eq!(maxrate_kbps(false, 100000.0), 300);
    }

    #[test]
    fn wrap_line_splits_long_text() {
        let c = Canvas::new(1280, 720);
        let mut cache = GlyphCache::new(64.0);
        let short = wrap_line(&c, &mut cache, "pendek", 40.0, 1152.0);
        assert_eq!(short.len(), 1);
        let long = wrap_line(&c, &mut cache, &"kata ".repeat(40), 40.0, 1152.0);
        assert_eq!(long.len(), 2, "{long:?}");
    }
}
