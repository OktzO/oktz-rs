#![allow(
    clippy::too_many_arguments,
    clippy::needless_range_loop,
    clippy::chunks_exact_to_as_chunks
)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ab_glyph::{Font, FontArc, OutlineCurve, PxScale, ScaleFont, point};
use image::imageops::FilterType;
use tiny_skia::{FillRule, Mask, PathBuilder};

const SCENE_W: f64 = 1080.0;
const SCENE_H: f64 = 1920.0;
const SCENE_DURATION_MS: f64 = 29465.0;
const TEXT_UNIT: f64 = 3.09;

const JJ_XML: &[u8] = include_bytes!("../../assets/typography_jj/JJ.xml");
const AUDIO_MP3: &[u8] = include_bytes!("../../assets/typography_jj/audio.mp3");
const FONT_ROBOTO_BLACK: &[u8] = include_bytes!("../../assets/typography_jj/Roboto-Black.ttf");

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
static SIN_LUT: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();

fn fast_sin(x: f64) -> f64 {
    let table = SIN_LUT.get_or_init(|| {
        let mut t = Vec::with_capacity(4096);
        for i in 0..4096 {
            let a = i as f64 / 4096.0 * std::f64::consts::TAU;
            t.push(a.sin() as f32);
        }
        t
    });
    let idx = (x * (4096.0 / std::f64::consts::TAU)).round() as i64;
    table[idx.rem_euclid(4096) as usize] as f64
}

fn fast_cos(x: f64) -> f64 {
    fast_sin(x + std::f64::consts::FRAC_PI_2)
}

#[derive(Clone, Copy, Debug)]
pub struct JjOptions {
    pub size: u32,
    pub fps: u32,
}

impl Default for JjOptions {
    fn default() -> Self {
        Self {
            size: 1080,
            fps: 60,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Node {
    tag: String,
    attrs: HashMap<String, String>,
    kids: Vec<Node>,
    text: String,
}

struct Scene {
    children: Vec<Node>,
    by_id: HashMap<String, usize>,
}

struct Photo {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

struct GlyphMask {
    w: u32,
    h: u32,
    ox: f64,
    oy: f64,
    data: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    ch: char,
    size: u32,
}

struct Renderer {
    scene: Arc<Scene>,
    photos: [Photo; 3],
    font: FontArc,
    glyphs: HashMap<GlyphKey, GlyphMask>,
    glows: HashMap<(GlyphKey, u32), GlyphMask>,
    glyph_pixels: usize,
    glow_pixels: usize,
    main: Vec<u8>,
    layer: Vec<u8>,
    temp: Vec<u8>,
    small_a: Vec<u8>,
    small_b: Vec<u8>,
    bloom_cache: Vec<u8>,
    bloom_last_ms: f64,
    bloom_has: bool,
    bloom_reuse: bool,
    w: usize,
    h: usize,
    k: f64,
}

pub struct JjRenderer {
    inner: Renderer,
    frame_buf: Vec<u8>,
}

pub fn create_jj_renderer(photos: &[&[u8]; 3], size: u32) -> Result<JjRenderer, String> {
    if size == 0 || size > 2160 {
        return Err("ukuran video tidak didukung".to_string());
    }
    let w = size as usize;
    let h = (size as f64 * 16.0 / 9.0).round() as usize;
    let scene = Arc::new(parse_scene(
        std::str::from_utf8(JJ_XML).map_err(|e| e.to_string())?,
    )?);
    let decoded = [
        decode_photo(photos[0], w, h)?,
        decode_photo(photos[1], w, h)?,
        decode_photo(photos[2], w, h)?,
    ];
    let font = FontArc::try_from_slice(FONT_ROBOTO_BLACK).map_err(|e| e.to_string())?;
    let inner = Renderer {
        scene,
        photos: decoded,
        font,
        glyphs: HashMap::new(),
        glows: HashMap::new(),
        glyph_pixels: 0,
        glow_pixels: 0,
        main: vec![0u8; w * h * 3],
        layer: vec![0u8; w * h * 4],
        temp: vec![0u8; w * h * 4],
        small_a: Vec::new(),
        small_b: Vec::new(),
        bloom_cache: vec![0u8; w * h * 3],
        bloom_last_ms: -1e9,
        bloom_has: false,
        bloom_reuse: false,
        w,
        h,
        k: w as f64 / SCENE_W,
    };
    let frame_buf = vec![0u8; w * h * 4];
    Ok(JjRenderer { inner, frame_buf })
}

impl JjRenderer {
    pub fn duration_ms(&self) -> f64 {
        SCENE_DURATION_MS
    }

    pub fn draw(&mut self, t_ms: f64) -> Result<(), String> {
        draw_frame(&mut self.inner, t_ms)
    }

    pub fn frame(&mut self) -> &[u8] {
        for (src, dst) in self
            .inner
            .main
            .chunks_exact(3)
            .zip(self.frame_buf.chunks_exact_mut(4))
        {
            dst[0] = src[0];
            dst[1] = src[1];
            dst[2] = src[2];
            dst[3] = 255;
        }
        &self.frame_buf
    }

    pub fn rgba(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.inner.w * self.inner.h * 4];
        for (src, dst) in self.inner.main.chunks_exact(3).zip(out.chunks_exact_mut(4)) {
            dst[0] = src[0];
            dst[1] = src[1];
            dst[2] = src[2];
            dst[3] = 255;
        }
        out
    }
}

pub fn render_jj_rgba(photos: &[&[u8]; 3], size: u32, t_ms: f64) -> Result<Vec<u8>, String> {
    let mut r = create_jj_renderer(photos, size)?;
    r.draw(t_ms)?;
    Ok(r.rgba())
}

pub fn render_jj(photos: &[&[u8]; 3], opts: JjOptions) -> Result<Vec<u8>, String> {
    crate::typography::serialized(|| render_jj_inner(photos, opts))
}

fn render_jj_inner(photos: &[&[u8]; 3], opts: JjOptions) -> Result<Vec<u8>, String> {
    let mut renderer = create_jj_renderer(photos, opts.size)?;
    let duration = renderer.duration_ms() / 1000.0;
    let fps = opts.fps.max(1);
    let ffmpeg =
        crate::ffmpeg::jalur_ffmpeg().ok_or_else(|| "ffmpeg tidak ditemukan".to_string())?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let audio_path = dir.join(format!("oktz-jj-{pid}-{seq}-{stamp}.mp3"));
    let out_path: PathBuf = dir.join(format!("oktz-jj-{pid}-{seq}-{stamp}.mp4"));
    std::fs::write(&audio_path, AUDIO_MP3).map_err(|e| format!("gagal menulis audio: {e}"))?;

    let out_arg = out_path.to_string_lossy().to_string();
    let audio_arg = audio_path.to_string_lossy().to_string();
    let size_arg = format!("{}x{}", renderer.inner.w, renderer.inner.h);
    let fps_arg = fps.to_string();
    let duration_arg = format!("{duration:.6}");

    let mut child = Command::new(ffmpeg)
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            &size_arg,
            "-r",
            &fps_arg,
            "-i",
            "pipe:0",
            "-i",
            &audio_arg,
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-vf",
            "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "18",
            "-profile:v",
            "high",
            "-level",
            "4.2",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-t",
            &duration_arg,
            "-movflags",
            "+faststart",
            &out_arg,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("ffmpeg gagal dijalankan: {e}"))?;

    let stderr_handle = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = stderr.read_to_string(&mut buf);
            buf
        })
    });
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "stdin ffmpeg tidak tersedia".to_string())?;
    let frames = (duration * fps as f64).round() as u32;
    let mut render_err: Option<String> = None;
    for i in 0..frames {
        if let Err(e) = renderer.draw(i as f64 * 1000.0 / fps as f64) {
            render_err = Some(e);
            break;
        }
        if let Err(e) = stdin.write_all(renderer.frame()) {
            render_err = Some(format!("gagal menulis frame: {e}"));
            break;
        }
    }
    drop(stdin);
    drop(renderer);
    if render_err.is_some() {
        let _ = child.kill();
    }
    let status = child.wait();
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let _ = std::fs::remove_file(&audio_path);
    let result = match (render_err, status) {
        (Some(e), _) => Err(e),
        (None, Ok(s)) if s.success() => std::fs::read(&out_path).map_err(|e| e.to_string()),
        (None, Ok(s)) => Err(if stderr.trim().is_empty() {
            format!("ffmpeg keluar {}", s.code().unwrap_or(-1))
        } else {
            stderr.trim().to_string()
        }),
        (None, Err(e)) => Err(e.to_string()),
    };
    let _ = std::fs::remove_file(&out_path);
    result
}

fn decode_photo(bytes: &[u8], w: usize, h: usize) -> Result<Photo, String> {
    if bytes.is_empty() {
        return Err("foto kosong".to_string());
    }
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("foto tidak bisa dibaca: {e}"))?
        .to_rgba8();
    let iw = img.width();
    let ih = img.height();
    if iw == 0 || ih == 0 {
        return Err("ukuran foto tidak valid".to_string());
    }
    let target_ratio = w as f64 / h as f64;
    let src_ratio = iw as f64 / ih as f64;
    let (cx, cy, cw, ch) = if src_ratio > target_ratio {
        let cw = (ih as f64 * target_ratio).round().max(1.0) as u32;
        ((iw - cw) / 2, 0, cw, ih)
    } else {
        let ch = (iw as f64 / target_ratio).round().max(1.0) as u32;
        (0, (ih - ch) / 2, iw, ch)
    };
    let cropped = image::imageops::crop_imm(&img, cx, cy, cw, ch).to_image();
    let resized = image::imageops::resize(&cropped, w as u32, h as u32, FilterType::CatmullRom);
    Ok(Photo {
        w,
        h,
        rgba: resized.into_raw(),
    })
}

fn parse_scene(source: &str) -> Result<Scene, String> {
    let root = parse_xml(source);
    let scene = root
        .kids
        .into_iter()
        .find(|n| n.tag == "scene")
        .ok_or_else(|| "scene tidak ditemukan".to_string())?;
    let children = scene.kids;
    let mut by_id = HashMap::new();
    for (i, n) in children.iter().enumerate() {
        if let Some(id) = n.attrs.get("id") {
            by_id.insert(id.clone(), i);
        }
    }
    Ok(Scene { children, by_id })
}

fn parse_xml(source: &str) -> Node {
    let bytes = source.as_bytes();
    let mut root = Node {
        tag: "root".to_string(),
        ..Default::default()
    };
    let mut stack: Vec<Node> = Vec::new();
    let mut i = 0usize;
    let len = bytes.len();
    while i < len {
        if bytes[i] == b'<' {
            if source[i..].starts_with("<!--") {
                if let Some(pos) = source[i + 4..].find("-->") {
                    i += 4 + pos + 3;
                } else {
                    break;
                }
                continue;
            }
            if source[i..].starts_with("<?") {
                if let Some(pos) = source[i + 2..].find("?>") {
                    i += 2 + pos + 2;
                } else {
                    break;
                }
                continue;
            }
            if source[i..].starts_with("</") {
                if let Some(pos) = source[i + 2..].find('>') {
                    i += 2 + pos + 1;
                    if let Some(done) = stack.pop() {
                        if let Some(top) = stack.last_mut() {
                            top.kids.push(done);
                        } else {
                            root.kids.push(done);
                        }
                    }
                    continue;
                } else {
                    break;
                }
            }
            let mut end = i + 1;
            let mut in_quote = false;
            while end < len {
                let b = bytes[end];
                if b == b'"' {
                    in_quote = !in_quote;
                } else if b == b'>' && !in_quote {
                    break;
                }
                end += 1;
            }
            if end >= len {
                break;
            }
            let inner = &source[i + 1..end];
            let self_close = inner.trim_end().ends_with('/');
            let inner = inner.trim_end().trim_end_matches('/').trim();
            let mut parts = inner.splitn(2, char::is_whitespace);
            let tag = parts.next().unwrap_or("").trim().to_string();
            let raw_attrs = parts.next().unwrap_or("");
            let attrs = parse_attrs(raw_attrs);
            let node = Node {
                tag,
                attrs,
                kids: Vec::new(),
                text: String::new(),
            };
            if self_close {
                if let Some(top) = stack.last_mut() {
                    top.kids.push(node);
                } else {
                    root.kids.push(node);
                }
            } else {
                stack.push(node);
            }
            i = end + 1;
        } else {
            let next = source[i..].find('<').map(|p| i + p).unwrap_or(len);
            let text = &source[i..next];
            if !text.trim().is_empty()
                && let Some(top) = stack.last_mut()
            {
                top.text.push_str(text);
            }
            i = next;
        }
    }
    root
}

fn parse_attrs(raw: &str) -> HashMap<String, String> {
    let mut attrs = HashMap::new();
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        if start == i {
            i += 1;
            continue;
        }
        let key = raw[start..i].to_string();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
                let vs = i;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += 1;
                }
                let val = raw[vs..i].replace("&amp;", "&").replace("&#10;", "\n");
                attrs.insert(key, val);
                if i < bytes.len() {
                    i += 1;
                }
            }
        }
    }
    attrs
}

fn child<'a>(node: &'a Node, tag: &str) -> Option<&'a Node> {
    node.kids.iter().find(|n| n.tag == tag)
}

fn attr_f64(node: &Node, key: &str) -> f64 {
    node.attrs
        .get(key)
        .and_then(|s| s.trim().parse::<f64>().ok())
        .unwrap_or(0.0)
}

fn nums(v: &str) -> Vec<f64> {
    v.split(',')
        .map(|s| s.trim().parse::<f64>().unwrap_or(f64::NAN))
        .collect()
}

fn clamp(v: f64, a: f64, b: f64) -> f64 {
    v.max(a).min(b)
}

fn clamp01(v: f64) -> f64 {
    clamp(v, 0.0, 1.0)
}

fn bezier(x1: f64, y1: f64, x2: f64, y2: f64, p: f64) -> f64 {
    let at = |a: f64, b: f64, s: f64| -> f64 {
        3.0 * a * s * (1.0 - s) * (1.0 - s) + 3.0 * b * s * s * (1.0 - s) + s * s * s
    };
    let p = clamp01(p);
    let mut lo = 0.0;
    let mut hi = 1.0;
    for _ in 0..22 {
        let mid = (lo + hi) / 2.0;
        if at(x1, x2, mid) < p {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(y1, y2, (lo + hi) / 2.0)
}

fn elastic_out(t: f64, period: f64) -> f64 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let p = period.max(0.15);
    let s = (t - p / 4.0) * (std::f64::consts::TAU / p);
    1.0 + 2f64.powf(-9.0 * t) * s.sin()
}

fn apply_ease(e: &str, t: f64) -> f64 {
    let mut parts = e.split_whitespace();
    let name = parts.next().unwrap_or("");
    if name == "cubicBezier" {
        let vals: Vec<f64> = parts.take(4).filter_map(|s| s.parse().ok()).collect();
        if vals.len() == 4 {
            return bezier(vals[0], vals[1], vals[2], vals[3], t);
        }
        return t;
    }
    if name == "elastic" {
        let vals: Vec<f64> = parts.take(4).filter_map(|s| s.parse().ok()).collect();
        let period = vals.get(1).copied().unwrap_or(0.5);
        return elastic_out(t, period);
    }
    if name == "reverse" && e.starts_with("reverse elastic") {
        let vals: Vec<f64> = e
            .split_whitespace()
            .skip(2)
            .take(4)
            .filter_map(|s| s.parse().ok())
            .collect();
        let period = vals.get(1).copied().unwrap_or(0.5);
        return 1.0 - elastic_out(1.0 - t, period);
    }
    t
}

#[derive(Clone)]
struct Keyframe {
    t: f64,
    v: Vec<f64>,
    ease: Option<String>,
}

fn value_at(node: Option<&Node>, t: f64, fallback: &[f64]) -> Vec<f64> {
    let Some(node) = node else {
        return fallback.to_vec();
    };
    if let Some(v) = node.attrs.get("value") {
        return match v.trim() {
            "true" => vec![1.0],
            "false" => vec![0.0],
            _ => nums(v),
        };
    }
    let mut keys: Vec<Keyframe> = node
        .kids
        .iter()
        .filter(|n| n.tag == "kf")
        .map(|n| Keyframe {
            t: attr_f64(n, "t"),
            v: nums(n.attrs.get("v").map(String::as_str).unwrap_or("")),
            ease: n.attrs.get("e").cloned(),
        })
        .collect();
    keys.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    if keys.is_empty() {
        return fallback.to_vec();
    }
    if t <= keys[0].t {
        return keys[0].v.clone();
    }
    for i in 1..keys.len() {
        let a = &keys[i - 1];
        let b = &keys[i];
        if t > b.t {
            continue;
        }
        let denom = if (b.t - a.t) == 0.0 { 1.0 } else { b.t - a.t };
        let mut q = (t - a.t) / denom;
        if let Some(e) = &b.ease {
            q = apply_ease(e, q);
        }
        let mut out = Vec::with_capacity(a.v.len().max(b.v.len()));
        for j in 0..a.v.len() {
            let av = a.v[j];
            let bv = b.v.get(j).copied().unwrap_or(av);
            out.push(av + (bv - av) * q);
        }
        return out;
    }
    keys[keys.len() - 1].v.clone()
}

fn effects<'a>(layer: &'a Node, name: &str) -> Vec<&'a Node> {
    let suffix = format!(".{name}");
    layer
        .kids
        .iter()
        .filter(|n| n.tag == "effect" && n.attrs.get("id").is_some_and(|id| id.ends_with(&suffix)))
        .collect()
}

fn effect<'a>(layer: &'a Node, name: &str) -> Option<&'a Node> {
    let suffix = format!(".{name}");
    layer
        .kids
        .iter()
        .find(|n| n.tag == "effect" && n.attrs.get("id").is_some_and(|id| id.ends_with(&suffix)))
}

fn prop_node<'a>(node: Option<&'a Node>, name: &str) -> Option<&'a Node> {
    node?
        .kids
        .iter()
        .find(|n| n.tag == "property" && n.attrs.get("name").is_some_and(|v| v == name))
}

fn prop(node: Option<&Node>, name: &str, t: f64, fallback: f64) -> f64 {
    value_at(prop_node(node, name), t, &[fallback])
        .first()
        .copied()
        .unwrap_or(fallback)
}

fn transform(layer: &Node, name: &str, t: f64, fallback: &[f64]) -> Vec<f64> {
    let node = child(layer, "transform").and_then(|t| child(t, name));
    value_at(node, t, fallback)
}

fn parse_color(hex: Option<&str>) -> [u8; 4] {
    let h = hex.unwrap_or("#ffffffff");
    let byte = |i: usize| -> u8 {
        h.get(i..i + 2)
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .unwrap_or(255)
    };
    let a = byte(1);
    let r = byte(3);
    let g = byte(5);
    let b = byte(7);
    [r, g, b, a]
}

fn start_ms(n: &Node) -> f64 {
    n.attrs
        .get("startTime")
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0)
}

fn end_ms(n: &Node) -> f64 {
    n.attrs
        .get("endTime")
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(SCENE_DURATION_MS)
}

fn speed_of(n: &Node) -> f64 {
    n.attrs
        .get("speed")
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(1.0)
}

fn progress(n: &Node, t_ms: f64) -> f64 {
    ((t_ms - start_ms(n)) / 1000.0) * speed_of(n)
}

fn elapsed_sec(n: &Node, t_ms: f64) -> f64 {
    (t_ms - start_ms(n)) / 1000.0
}

fn active(n: &Node, t_ms: f64) -> bool {
    t_ms >= start_ms(n) && t_ms < end_ms(n)
}

#[derive(Clone, Copy)]
struct World {
    x: f64,
    y: f64,
    rot: f64,
    sx: f64,
    sy: f64,
}

fn wave_waves(layer: &Node, t: f64) -> Vec<Wave> {
    effects(layer, "wavewarp2")
        .into_iter()
        .map(|e| {
            make_wave(
                prop(Some(e), "a1d", t, 0.0),
                prop(Some(e), "m1", t, 0.0),
                prop(Some(e), "a2d", t, 0.0),
                prop(Some(e), "m2", t, 0.0),
                prop(Some(e), "phase", t, 0.0),
            )
        })
        .collect()
}

struct Wave {
    m1: f64,
    m2: f64,
    phase: f64,
    c1: f32,
    s1: f32,
    c2: f32,
    s2: f32,
    n1x: f32,
    n1y: f32,
    n2x: f32,
    n2y: f32,
}

fn make_wave(a1d: f64, m1: f64, a2d: f64, m2: f64, phase: f64) -> Wave {
    let a1 = a1d.to_radians();
    let a2 = a2d.to_radians();
    Wave {
        m1,
        m2,
        phase,
        c1: a1.cos() as f32,
        s1: a1.sin() as f32,
        c2: a2.cos() as f32,
        s2: a2.sin() as f32,
        n1x: (a1 + std::f64::consts::FRAC_PI_2).cos() as f32,
        n1y: (a1 + std::f64::consts::FRAC_PI_2).sin() as f32,
        n2x: (a2 + std::f64::consts::FRAC_PI_2).cos() as f32,
        n2y: (a2 + std::f64::consts::FRAC_PI_2).sin() as f32,
    }
}

struct Oscillate {
    angle: f64,
    freq: f64,
    mag: f64,
    phase: f64,
    tri: bool,
}

fn oscillates(layer: &Node, p: f64) -> Vec<Oscillate> {
    let mut out = Vec::new();
    for e in effects(layer, "oscillate3")
        .into_iter()
        .chain(effects(layer, "oscillate"))
    {
        out.push(Oscillate {
            angle: prop(Some(e), "angle", p, 0.0),
            freq: prop(Some(e), "freq", p, 0.0),
            mag: prop(Some(e), "mag", p, 0.0),
            phase: prop(Some(e), "phase", p, 0.0),
            tri: prop(Some(e), "type", p, 0.0) as i32 == 1,
        });
    }
    out
}

fn swing_angle(layer: &Node, p: f64, t_sec: f64) -> f64 {
    let mut total = 0.0;
    for e in effects(layer, "swing2") {
        let a1 = prop(Some(e), "a1", p, 0.0);
        let a2 = prop(Some(e), "a2", p, 0.0);
        let freq = prop(Some(e), "freq", p, 0.0);
        let phase = prop(Some(e), "phase", p, 0.0);
        let w = (std::f64::consts::TAU * freq * t_sec + phase.to_radians()).sin();
        total += (a1 + a2) * 0.5 + (a2 - a1) * 0.5 * w;
    }
    total
}

fn world_of(layer: &Node, t_ms: f64, scene: &Scene) -> World {
    let p = progress(layer, t_ms);
    let t_sec = elapsed_sec(layer, t_ms);
    let loc = transform(layer, "location", p, &[0.0, 0.0, 0.0]);
    let rot = transform(layer, "rotation", p, &[0.0]);
    let scale = transform(layer, "scale", p, &[1.0, 1.0]);
    let x0 = loc.first().copied().unwrap_or(0.0);
    let y0 = loc.get(1).copied().unwrap_or(0.0);
    let r = rot.first().copied().unwrap_or(0.0) + swing_angle(layer, p, t_sec);
    let sx0 = scale.first().copied().unwrap_or(1.0);
    let sy = scale.get(1).copied().unwrap_or(sx0);
    let mut x = x0;
    let mut y = y0;
    let mut sx = sx0;
    let mut offset = [0.0, 0.0];
    for osc in oscillates(layer, p) {
        let cyc = if osc.tri {
            4.0 * ((osc.freq * t_sec + osc.phase / 1000.0).fract() - 0.5).abs() - 1.0
        } else {
            (std::f64::consts::TAU * (osc.freq * t_sec + osc.phase / 1000.0)).sin()
        };
        let a = osc.angle.to_radians();
        offset[0] += osc.mag * cyc * a.cos();
        offset[1] += osc.mag * cyc * a.sin();
    }
    x += offset[0];
    y += offset[1];
    if let Some(f) = effect(layer, "flip3") {
        let angle = prop(Some(f), "angle", p, 0.0).to_radians();
        let c = angle.cos();
        sx *= c;
    }
    let parent = layer
        .attrs
        .get("parent")
        .and_then(|id| scene.by_id.get(id))
        .map(|&idx| &scene.children[idx]);
    let Some(parent) = parent else {
        return World {
            x,
            y,
            rot: r,
            sx,
            sy,
        };
    };
    let up = world_of(parent, t_ms, scene);
    let a = up.rot.to_radians();
    let lx = x * up.sx;
    let ly = y * up.sy;
    World {
        x: up.x + lx * a.cos() - ly * a.sin(),
        y: up.y + lx * a.sin() + ly * a.cos(),
        rot: up.rot + r,
        sx: up.sx * sx,
        sy: up.sy * sy,
    }
}

fn fade_alpha(layer: &Node, t_ms: f64) -> f64 {
    let mut alpha = 1.0;
    if let Some(fade) = effect(layer, "fade") {
        let t = elapsed_sec(layer, t_ms);
        let in_time = fade
            .kids
            .iter()
            .find(|n| n.tag == "property" && n.attrs.get("name").is_some_and(|v| v == "inTime"))
            .and_then(|n| n.attrs.get("value"))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let out_time = fade
            .kids
            .iter()
            .find(|n| n.tag == "property" && n.attrs.get("name").is_some_and(|v| v == "outTime"))
            .and_then(|n| n.attrs.get("value"))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let dur = (end_ms(layer) - start_ms(layer)) / 1000.0;
        if in_time > 0.0 && t < in_time {
            alpha *= clamp01(t / in_time);
        }
        if out_time > 0.0 && t > dur - out_time {
            alpha *= clamp01((dur - t) / out_time);
        }
    }
    alpha
}

fn layer_opacity(layer: &Node, t: f64) -> f64 {
    transform(layer, "opacity", t, &[1.0])
        .first()
        .copied()
        .unwrap_or(1.0)
}

fn blending_of(layer: &Node) -> &str {
    layer
        .attrs
        .get("blending")
        .map(String::as_str)
        .unwrap_or("normal")
}

fn mirror_mod(x: f64) -> f64 {
    let a = x - 2.0 * (x * 0.5).floor();
    if a > 1.0 { 2.0 - a } else { a }
}

fn mirror_mod_f32(x: f32) -> f32 {
    let a = x - 2.0 * (x * 0.5).floor();
    if a > 1.0 { 2.0 - a } else { a }
}

fn wrap_uv(mut u: f64, mut v: f64, tile: &Tile, has_tile: bool) -> (f64, f64) {
    if !has_tile {
        return (u, v);
    }
    let sc = if tile.scale.abs() < 0.01 {
        1.0
    } else {
        tile.scale
    };
    u = u * sc + tile.phase;
    v = v * sc + tile.phase;
    if tile.mirror {
        if tile.vertoffs {
            let row = v.floor();
            v += row.rem_euclid(2.0);
        }
        (mirror_mod(u), mirror_mod(v))
    } else {
        (u.rem_euclid(1.0), v.rem_euclid(1.0))
    }
}

struct Tile {
    scale: f64,
    phase: f64,
    mirror: bool,
    vertoffs: bool,
}

fn tile_of(layer: &Node, t: f64) -> Option<Tile> {
    let e = effect(layer, "tile")?;
    Some(Tile {
        scale: prop(Some(e), "scale", t, 1.0),
        phase: prop(Some(e), "phase", t, 0.0),
        mirror: prop(Some(e), "mirror", t, 1.0) > 0.5,
        vertoffs: prop(Some(e), "vertoffs", t, 0.0) > 0.5,
    })
}

fn wave_offset(waves: &[Wave], x: f64, y: f64) -> (f64, f64) {
    let mut dx = 0.0;
    let mut dy = 0.0;
    let xf = x as f32;
    let yf = y as f32;
    for w in waves {
        let k1 = std::f32::consts::TAU / 320.0;
        let k2 = std::f32::consts::TAU / 220.0;
        let a1 = (xf * w.c1 + yf * w.s1) * k1 + (w.phase as f32) * std::f32::consts::TAU;
        let a2 = (xf * w.c2 + yf * w.s2) * k2 + (w.phase as f32) * std::f32::consts::TAU;
        let d1 = w.m1 * fast_sin(a1 as f64);
        let d2 = w.m2 * fast_sin(a2 as f64);
        dx += d1 * w.n1x as f64 + d2 * w.n2x as f64;
        dy += d1 * w.n1y as f64 + d2 * w.n2y as f64;
    }
    (dx, dy)
}

fn hash2(a: u32, b: u32, c: u32) -> f64 {
    let mut h = a
        .wrapping_mul(0x9E3779B1)
        .wrapping_add(b.wrapping_mul(0x85EBCA77))
        .wrapping_add(c.wrapping_mul(0xC2B2AE3D));
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A2D39);
    h ^= h >> 15;
    (h & 0xFFFF) as f64 / 65535.0
}

fn ripple_offset(x: f64, y: f64, strength: f64, freq: f64, phase: f64, radius: f64) -> (f64, f64) {
    if strength.abs() < 0.0001 {
        return (0.0, 0.0);
    }
    let cx = SCENE_W * 0.5;
    let cy = SCENE_H * 0.5;
    let dx = x - cx;
    let dy = y - cy;
    let r = (dx * dx + dy * dy).sqrt();
    if r < 1.0 {
        return (0.0, 0.0);
    }
    let max_r = SCENE_H * radius.max(0.05);
    let fall = clamp01(1.0 - r / max_r);
    let wave = fast_sin(std::f64::consts::TAU * (freq * r / SCENE_H + phase));
    let amt = strength * SCENE_W * 0.55 * wave * fall;
    (dx / r * amt, dy / r * amt)
}

fn turbulent_offset(x: f64, y: f64, intensity: f64, scale: f64, evolution: f64) -> (f64, f64) {
    if intensity.abs() < 0.001 {
        return (0.0, 0.0);
    }
    let sc = scale.max(0.05);
    let a = fast_sin(x / (SCENE_W * 0.12 * sc) + evolution * 1.7)
        * fast_cos(y / (SCENE_H * 0.16 * sc) + evolution * 0.9);
    let b = fast_cos(x / (SCENE_W * 0.09 * sc) - evolution * 1.3)
        * fast_sin(y / (SCENE_H * 0.11 * sc) + evolution * 2.1);
    (
        a * intensity * SCENE_W * 0.35,
        b * intensity * SCENE_W * 0.35,
    )
}

fn composite_rgba(main: &mut [u8], layer: &[u8], w: usize, h: usize, blending: &str, opacity: f64) {
    let op = opacity.clamp(0.0, 1.0);
    let n = w * h;
    match blending {
        "screen" => {
            for i in 0..n {
                let a = layer[i * 4 + 3] as f64 / 255.0 * op;
                if a <= 0.0 {
                    continue;
                }
                let o = i * 3;
                for c in 0..3 {
                    let src = layer[i * 4 + c] as f64 / 255.0 * a;
                    let dst = main[o + c] as f64 / 255.0;
                    let out = 1.0 - (1.0 - src) * (1.0 - dst);
                    main[o + c] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        "linear-dodge" => {
            for i in 0..n {
                let a = layer[i * 4 + 3] as f64 / 255.0 * op;
                if a <= 0.0 {
                    continue;
                }
                let o = i * 3;
                for c in 0..3 {
                    let src = layer[i * 4 + c] as f64 * a;
                    let out = (main[o + c] as f64 + src).min(255.0);
                    main[o + c] = out.round() as u8;
                }
            }
        }
        _ => {
            for i in 0..n {
                let a = layer[i * 4 + 3] as f64 / 255.0 * op;
                if a <= 0.0 {
                    continue;
                }
                let o = i * 3;
                for c in 0..3 {
                    main[o + c] = (layer[i * 4 + c] as f64 * a + main[o + c] as f64 * (1.0 - a))
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

fn box_blur_rgba(buf: &mut [u8], tmp: &mut [u8], w: usize, h: usize, radius: usize) {
    if radius == 0 {
        return;
    }
    let inv = 1.0 / (2 * radius + 1) as f32;
    for y in 0..h {
        let row = y * w;
        let mut sums = [0.0f32; 3];
        let last = radius.min(w - 1);
        for k in 0..=last {
            let i = (row + k) * 4;
            for c in 0..3 {
                sums[c] += buf[i + c] as f32;
            }
        }
        for x in 0..w {
            let o = (row + x) * 4;
            for c in 0..3 {
                tmp[o + c] = (sums[c] * inv).round().clamp(0.0, 255.0) as u8;
            }
            tmp[o + 3] = buf[o + 3];
            if x >= radius {
                let i = (row + x - radius) * 4;
                for c in 0..3 {
                    sums[c] -= buf[i + c] as f32;
                }
            }
            let add = x + radius + 1;
            if add < w {
                let i = (row + add) * 4;
                for c in 0..3 {
                    sums[c] += buf[i + c] as f32;
                }
            }
        }
    }
    for x in 0..w {
        let mut sums = [0.0f32; 3];
        let last = radius.min(h - 1);
        for k in 0..=last {
            let i = (k * w + x) * 4;
            for c in 0..3 {
                sums[c] += tmp[i + c] as f32;
            }
        }
        for y in 0..h {
            let o = (y * w + x) * 4;
            for c in 0..3 {
                buf[o + c] = (sums[c] * inv).round().clamp(0.0, 255.0) as u8;
            }
            if y >= radius {
                let i = ((y - radius) * w + x) * 4;
                for c in 0..3 {
                    sums[c] -= tmp[i + c] as f32;
                }
            }
            let add = y + radius + 1;
            if add < h {
                let i = (add * w + x) * 4;
                for c in 0..3 {
                    sums[c] += tmp[i + c] as f32;
                }
            }
        }
    }
}

fn blur_rgba(buf: &mut [u8], tmp: &mut [u8], w: usize, h: usize, sigma: f64) {
    if sigma <= 0.4 || w == 0 || h == 0 {
        return;
    }
    let radius = ((sigma * 0.9).round() as usize).clamp(1, 180);
    let passes = if sigma > 8.0 { 3 } else { 2 };
    for _ in 0..passes {
        box_blur_rgba(buf, tmp, w, h, radius);
    }
}

fn wipe_mask(x: f64, y: f64, start: f64, end: f64, angle: f64, feather: f64) -> f64 {
    let a = angle.to_radians();
    let p = ((x - SCENE_W * 0.5) * a.cos() + (y - SCENE_H * 0.5) * a.sin()) / SCENE_H + 0.5;
    let f = feather.max(0.0001);
    let lo = clamp01((p - start) / f);
    let hi = clamp01((end - p) / f);
    lo.min(hi)
}

fn eval_fade_effect(layer: &Node, t_ms: f64) -> f64 {
    fade_alpha(layer, t_ms)
}

fn photo_index(layer: &Node) -> Option<usize> {
    let img = layer.attrs.get("fillImage")?;
    if img.ends_with("1000261290") {
        Some(0)
    } else if img.ends_with("1000261291") {
        Some(1)
    } else if img.ends_with("1000261292") {
        Some(2)
    } else {
        None
    }
}

fn draw_photo(r: &mut Renderer, layer: &Node, t_ms: f64) -> Result<(), String> {
    let Some(pidx) = photo_index(layer) else {
        return Ok(());
    };
    let t = progress(layer, t_ms);
    let t_sec = elapsed_sec(layer, t_ms);
    let world = world_of(layer, t_ms, &r.scene);
    if world.sx.abs() < 1e-4 || world.sy.abs() < 1e-4 {
        return Ok(());
    }
    let size_node = prop_node(Some(layer), "size");
    let size = size_node
        .and_then(|n| n.attrs.get("value"))
        .map(|v| nums(v))
        .unwrap_or_else(|| vec![540.0, 960.0]);
    let hw = size.first().copied().unwrap_or(540.0);
    let hh = size.get(1).copied().unwrap_or(960.0);
    if hw.abs() < 1e-6 || hh.abs() < 1e-6 {
        return Ok(());
    }
    let tile = tile_of(layer, t);
    let has_tile = tile.is_some();
    let tile = tile.unwrap_or(Tile {
        scale: 1.0,
        phase: 0.0,
        mirror: false,
        vertoffs: false,
    });
    let waves = wave_waves(layer, t);
    let rnd: Option<(f64, f64, f64)> = None;
    let ripple = effect(layer, "circularripple2").map(|e| {
        (
            prop(Some(e), "strength", t, 0.0),
            prop(Some(e), "frequency", t, 0.0),
            prop(Some(e), "phase", t, 0.0),
            prop(Some(e), "radius", t, 0.8),
        )
    });
    let exp = effect(layer, "exposure")
        .map(|e| {
            (
                prop(Some(e), "exposure", t, 0.0),
                prop(Some(e), "gamma", t, 1.0),
                prop(Some(e), "offset", t, 0.0),
            )
        })
        .unwrap_or((0.0, 1.0, 0.0));
    let sat = effect(layer, "satvib")
        .map(|e| prop(Some(e), "saturation", t, 0.0))
        .unwrap_or(0.0);
    let mirror_alpha = effect(layer, "mirror")
        .map(|e| prop(Some(e), "alpha", t, 0.0))
        .unwrap_or(0.0);
    let wipe = effect(layer, "wipe2").map(|e| {
        (
            prop(Some(e), "start", t, 0.0),
            prop(Some(e), "end", t, 1.0),
            prop(Some(e), "angle", t, 0.0),
            prop(Some(e), "feather", t, 0.0),
        )
    });
    let blur_sigma = effect(layer, "gaussianblur")
        .map(|e| prop(Some(e), "strength", t, 0.0) * 55.0 * r.k)
        .unwrap_or(0.0);
    let dblur = effect(layer, "dblur").map(|e| {
        (
            prop(Some(e), "strength", t, 0.0),
            prop(Some(e), "angle", t, 0.0),
        )
    });
    let blink = effect(layer, "blink2").map(|e| prop(Some(e), "freq", t, 0.0));
    let base_alpha = layer_opacity(layer, t) * eval_fade_effect(layer, t_ms);
    if base_alpha <= 0.0 {
        return Ok(());
    }
    if let Some(freq) = blink
        && freq > 0.0
        && (freq * t_sec).rem_euclid(1.0) >= 0.5
    {
        return Ok(());
    }
    let photo = &r.photos[pidx];
    let w = r.w;
    let h = r.h;
    let k = r.k;
    let cos = world.rot.to_radians().cos();
    let sin = world.rot.to_radians().sin();
    let exp_mul = 2f64.powf(exp.0);
    let exposure_off = exp.2;
    let inv_gamma = if exp.1 > 0.0 { 1.0 / exp.1 } else { 1.0 };
    let has_warp = !waves.is_empty() || rnd.is_some() || ripple.is_some();
    let simple_tile = has_tile
        && tile.mirror
        && !tile.vertoffs
        && (tile.scale - 1.0).abs() < 1e-4
        && tile.phase.abs() < 1e-4;
    let has_mirror = mirror_alpha.abs() > 1e-4;
    let direct = blending_of(layer) == "normal"
        && blur_sigma <= 0.4
        && dblur.is_none_or(|(s, _)| s <= 0.001)
        && !has_warp
        && wipe.is_none()
        && (exp.1 - 1.0).abs() < 1e-6;
    if direct {
        let kf = k as f32;
        let inv_k = 1.0 / kf;
        let wx = world.x as f32;
        let wy = world.y as f32;
        let inv_sx = 1.0 / world.sx as f32;
        let inv_sy = 1.0 / world.sy as f32;
        let cosf = world.rot.to_radians().cos() as f32;
        let sinf = world.rot.to_radians().sin() as f32;
        let inv_hw = 0.5 / hw as f32;
        let inv_hh = 0.5 / hh as f32;
        let pw = photo.w as f32 - 1.0;
        let ph = photo.h as f32 - 1.0;
        let pw_i = photo.w;
        let ph_i = photo.h;
        let pdata = &photo.rgba;
        let main = &mut r.main;
        let base_a = base_alpha as f32;
        let opaque = base_a >= 0.999;
        let exp_on = exp_mul != 1.0 || exposure_off != 0.0;
        let exp_mul32 = exp_mul as f32;
        let exp_off32 = (exposure_off * 255.0) as f32;
        let ma = mirror_alpha as f32;
        let tile_scale32 = if tile.scale.abs() < 0.01 {
            1.0
        } else {
            tile.scale as f32
        };
        let tile_phase32 = tile.phase as f32;
        let tile_mirror = tile.mirror;
        let tile_vertoffs = tile.vertoffs;
        let sat32 = sat as f32;
        let sat_on = sat32.abs() > 1e-4;
        let sf = (1.0 + sat32).clamp(0.0, 3.0);
        let ax = cosf * inv_sx;
        let ay = -sinf * inv_sy;
        let bx_coef = -wx * cosf * inv_sx - wy * sinf * inv_sx;
        let by_coef = wx * sinf * inv_sy - wy * cosf * inv_sy;
        let du = ax * inv_k * inv_hw;
        let dv = ay * inv_k * inv_hh;
        let u0_base = (ax * 0.5 * inv_k + bx_coef) * inv_hw + 0.5;
        let v0_base = (ay * 0.5 * inv_k + by_coef) * inv_hh + 0.5;
        let row_du = sinf * inv_sx * inv_k * inv_hw;
        let row_dv = cosf * inv_sy * inv_k * inv_hh;
        for py in 0..h {
            let mut u = u0_base + row_du * py as f32;
            let mut v = v0_base + row_dv * py as f32;
            let mut o = py * w * 3;
            for _px in 0..w {
                let mut uu = u;
                let mut vv = v;
                if has_mirror {
                    uu += ma * (1.0 - 2.0 * uu);
                }
                if has_tile {
                    let sc = tile_scale32;
                    uu = uu * sc + tile_phase32;
                    vv = vv * sc + tile_phase32;
                    if tile_mirror {
                        if tile_vertoffs {
                            let row = vv.floor();
                            vv += row - 2.0 * (row * 0.5).floor();
                        }
                        uu = mirror_mod_f32(uu);
                        vv = mirror_mod_f32(vv);
                    } else {
                        uu -= uu.floor();
                        vv -= vv.floor();
                    }
                } else if !(0.0..=1.0).contains(&uu) || !(0.0..=1.0).contains(&vv) {
                    u += du;
                    v += dv;
                    o += 3;
                    continue;
                }
                let fx = uu * pw;
                let fy = vv * ph;
                let x0 = (fx as usize).min(pw_i - 1);
                let y0 = (fy as usize).min(ph_i - 1);
                let x1 = (x0 + 1).min(pw_i - 1);
                let y1 = (y0 + 1).min(ph_i - 1);
                let tx = fx - x0 as f32;
                let ty = fy - y0 as f32;
                let i00 = (y0 * pw_i + x0) * 4;
                let i10 = (y0 * pw_i + x1) * 4;
                let i01 = (y1 * pw_i + x0) * 4;
                let i11 = (y1 * pw_i + x1) * 4;
                let wx1 = tx;
                let wx0 = 1.0 - tx;
                let wy1 = ty;
                let wy0 = 1.0 - ty;
                let mut r0 = (pdata[i00] as f32 * wx0 + pdata[i10] as f32 * wx1) * wy0
                    + (pdata[i01] as f32 * wx0 + pdata[i11] as f32 * wx1) * wy1;
                let mut g0 = (pdata[i00 + 1] as f32 * wx0 + pdata[i10 + 1] as f32 * wx1) * wy0
                    + (pdata[i01 + 1] as f32 * wx0 + pdata[i11 + 1] as f32 * wx1) * wy1;
                let mut b0 = (pdata[i00 + 2] as f32 * wx0 + pdata[i10 + 2] as f32 * wx1) * wy0
                    + (pdata[i01 + 2] as f32 * wx0 + pdata[i11 + 2] as f32 * wx1) * wy1;
                if exp_on {
                    r0 = (r0 * exp_mul32 + exp_off32).clamp(0.0, 255.0);
                    g0 = (g0 * exp_mul32 + exp_off32).clamp(0.0, 255.0);
                    b0 = (b0 * exp_mul32 + exp_off32).clamp(0.0, 255.0);
                }
                if sat_on {
                    let luma = 0.299 * r0 + 0.587 * g0 + 0.114 * b0;
                    r0 = luma + (r0 - luma) * sf;
                    g0 = luma + (g0 - luma) * sf;
                    b0 = luma + (b0 - luma) * sf;
                }
                if opaque {
                    main[o] = (r0 + 0.5).clamp(0.0, 255.0) as u8;
                    main[o + 1] = (g0 + 0.5).clamp(0.0, 255.0) as u8;
                    main[o + 2] = (b0 + 0.5).clamp(0.0, 255.0) as u8;
                } else {
                    let inv = 1.0 - base_a;
                    main[o] = (r0 * base_a + main[o] as f32 * inv + 0.5).clamp(0.0, 255.0) as u8;
                    main[o + 1] =
                        (g0 * base_a + main[o + 1] as f32 * inv + 0.5).clamp(0.0, 255.0) as u8;
                    main[o + 2] =
                        (b0 * base_a + main[o + 2] as f32 * inv + 0.5).clamp(0.0, 255.0) as u8;
                }
                u += du;
                v += dv;
                o += 3;
            }
        }
        return Ok(());
    }
    let layer_buf = &mut r.layer;
    if !has_warp && (!has_tile || simple_tile) {
        let kf = k as f32;
        let inv_k = 1.0 / kf;
        let wx = world.x as f32;
        let wy = world.y as f32;
        let inv_sx = 1.0 / world.sx as f32;
        let inv_sy = 1.0 / world.sy as f32;
        let cosf = world.rot.to_radians().cos() as f32;
        let sinf = world.rot.to_radians().sin() as f32;
        let inv_hw = 0.5 / hw as f32;
        let inv_hh = 0.5 / hh as f32;
        let ma = mirror_alpha as f32;
        let pw = photo.w as f32 - 1.0;
        let ph = photo.h as f32 - 1.0;
        let pw_i = photo.w;
        let ph_i = photo.h;
        let pdata = &photo.rgba;
        let base_a = base_alpha as f32;
        let exp_once = exp_mul != 1.0 || exposure_off != 0.0 || inv_gamma != 1.0;
        let exp_mul32 = exp_mul as f32;
        let exp_off32 = exposure_off as f32;
        let inv_gamma32 = inv_gamma as f32;
        let sat32 = sat as f32;
        let ax = cosf * inv_sx;
        let ay = -sinf * inv_sy;
        let bx_coef = -wx * cosf * inv_sx - wy * sinf * inv_sx;
        let by_coef = wx * sinf * inv_sy - wy * cosf * inv_sy;
        let _ = kf;
        for py in 0..h {
            let sy_scene = (py as f32 + 0.5) * inv_k;
            let bx = bx_coef + sy_scene * sinf * inv_sx;
            let by = by_coef + sy_scene * cosf * inv_sy;
            for px in 0..w {
                let sx_scene = (px as f32 + 0.5) * inv_k;
                let mut u = (ax * sx_scene + bx) * inv_hw + 0.5;
                let mut v = (ay * sx_scene + by) * inv_hh + 0.5;
                if has_mirror {
                    u += ma * (1.0 - 2.0 * u);
                }
                if has_tile {
                    if !(0.0..=1.0).contains(&u) {
                        let a = u.rem_euclid(2.0);
                        u = if a > 1.0 { 2.0 - a } else { a };
                    }
                    if !(0.0..=1.0).contains(&v) {
                        let a = v.rem_euclid(2.0);
                        v = if a > 1.0 { 2.0 - a } else { a };
                    }
                } else if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                    let o = (py * w + px) * 4;
                    layer_buf[o] = 0;
                    layer_buf[o + 1] = 0;
                    layer_buf[o + 2] = 0;
                    layer_buf[o + 3] = 0;
                    continue;
                }
                let o = (py * w + px) * 4;
                let mut alpha = base_a;
                if let Some((ws, we, wa, wf)) = wipe {
                    alpha *= wipe_mask(sx_scene as f64, sy_scene as f64, ws, we, wa, wf) as f32;
                }
                if alpha <= 0.001 {
                    layer_buf[o] = 0;
                    layer_buf[o + 1] = 0;
                    layer_buf[o + 2] = 0;
                    layer_buf[o + 3] = 0;
                    continue;
                }
                let fx = u * pw;
                let fy = v * ph;
                let x0 = (fx as usize).min(pw_i - 1);
                let y0 = (fy as usize).min(ph_i - 1);
                let x1 = (x0 + 1).min(pw_i - 1);
                let y1 = (y0 + 1).min(ph_i - 1);
                let tx = fx - x0 as f32;
                let ty = fy - y0 as f32;
                let i00 = (y0 * pw_i + x0) * 4;
                let i10 = (y0 * pw_i + x1) * 4;
                let i01 = (y1 * pw_i + x0) * 4;
                let i11 = (y1 * pw_i + x1) * 4;
                let w00 = (1.0 - tx) * (1.0 - ty);
                let w10 = tx * (1.0 - ty);
                let w01 = (1.0 - tx) * ty;
                let w11 = tx * ty;
                let mut r0 = pdata[i00] as f32 * w00
                    + pdata[i10] as f32 * w10
                    + pdata[i01] as f32 * w01
                    + pdata[i11] as f32 * w11;
                let mut g0 = pdata[i00 + 1] as f32 * w00
                    + pdata[i10 + 1] as f32 * w10
                    + pdata[i01 + 1] as f32 * w01
                    + pdata[i11 + 1] as f32 * w11;
                let mut b0 = pdata[i00 + 2] as f32 * w00
                    + pdata[i10 + 2] as f32 * w10
                    + pdata[i01 + 2] as f32 * w01
                    + pdata[i11 + 2] as f32 * w11;
                if exp_once {
                    if (inv_gamma32 - 1.0).abs() < 1e-4 {
                        r0 = (r0 * exp_mul32 + exp_off32 * 255.0).clamp(0.0, 255.0);
                        g0 = (g0 * exp_mul32 + exp_off32 * 255.0).clamp(0.0, 255.0);
                        b0 = (b0 * exp_mul32 + exp_off32 * 255.0).clamp(0.0, 255.0);
                    } else {
                        r0 = ((r0 / 255.0) * exp_mul32 + exp_off32)
                            .clamp(0.0, 1.0)
                            .powf(inv_gamma32)
                            * 255.0;
                        g0 = ((g0 / 255.0) * exp_mul32 + exp_off32)
                            .clamp(0.0, 1.0)
                            .powf(inv_gamma32)
                            * 255.0;
                        b0 = ((b0 / 255.0) * exp_mul32 + exp_off32)
                            .clamp(0.0, 1.0)
                            .powf(inv_gamma32)
                            * 255.0;
                    }
                }
                if sat32.abs() > 1e-4 {
                    let sf = (1.0 + sat32).clamp(0.0, 3.0);
                    let luma = 0.299 * r0 + 0.587 * g0 + 0.114 * b0;
                    r0 = luma + (r0 - luma) * sf;
                    g0 = luma + (g0 - luma) * sf;
                    b0 = luma + (b0 - luma) * sf;
                }
                layer_buf[o] = r0.round().clamp(0.0, 255.0) as u8;
                layer_buf[o + 1] = g0.round().clamp(0.0, 255.0) as u8;
                layer_buf[o + 2] = b0.round().clamp(0.0, 255.0) as u8;
                layer_buf[o + 3] = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    } else {
        let kf = k as f32;
        let inv_k = 1.0 / kf;
        let inv_sx = 1.0 / world.sx as f32;
        let inv_sy = 1.0 / world.sy as f32;
        let cosf = cos as f32;
        let sinf = sin as f32;
        let cux = cosf * inv_sx * (0.5 / hw as f32);
        let cuy = sinf * inv_sx * (0.5 / hw as f32);
        let cvx = -sinf * inv_sy * (0.5 / hh as f32);
        let cvy = cosf * inv_sy * (0.5 / hh as f32);
        let wx0 = world.x as f32;
        let wy0 = world.y as f32;
        let ma = mirror_alpha as f32;
        let tile_scale32 = if tile.scale.abs() < 0.01 {
            1.0
        } else {
            tile.scale as f32
        };
        let tile_phase32 = tile.phase as f32;
        let tile_mirror = tile.mirror;
        let tile_vertoffs = tile.vertoffs;
        let pw = photo.w as f32 - 1.0;
        let ph = photo.h as f32 - 1.0;
        let pw_i = photo.w;
        let ph_i = photo.h;
        let pdata = &photo.rgba;
        let base_a = base_alpha as f32;
        let exp_mul32 = exp_mul as f32;
        let exp_off32 = exposure_off as f32;
        let inv_gamma32 = inv_gamma as f32;
        let exp_on = exp_mul32 != 1.0 || exp_off32 != 0.0;
        let gamma_on = (inv_gamma32 - 1.0).abs() > 1e-4;
        let sat32 = sat as f32;
        let sat_on = sat32.abs() > 1e-4;
        let sf = (1.0 + sat32).clamp(0.0, 3.0);
        for py in 0..h {
            let sy_scene = (py as f32 + 0.5) * inv_k;
            for px in 0..w {
                let sx_scene = (px as f32 + 0.5) * inv_k;
                let mut wx = sx_scene;
                let mut wy = sy_scene;
                if !waves.is_empty() {
                    let (ox, oy) = wave_offset(&waves, sx_scene as f64, sy_scene as f64);
                    wx -= ox as f32;
                    wy -= oy as f32;
                }
                if let Some((st, fr, ph_, ra)) = ripple {
                    let (ox, oy) = ripple_offset(sx_scene as f64, sy_scene as f64, st, fr, ph_, ra);
                    wx -= ox as f32;
                    wy -= oy as f32;
                }
                let dx = wx - wx0;
                let dy = wy - wy0;
                let mut u = dx * cux + dy * cuy + 0.5;
                let mut v = dx * cvx + dy * cvy + 0.5;
                if has_mirror {
                    u += ma * (1.0 - 2.0 * u);
                }
                if has_tile {
                    let sc = tile_scale32;
                    u = u * sc + tile_phase32;
                    v = v * sc + tile_phase32;
                    if tile_mirror {
                        if tile_vertoffs {
                            let row = v.floor();
                            v += row - 2.0 * (row * 0.5).floor();
                        }
                        u = mirror_mod_f32(u);
                        v = mirror_mod_f32(v);
                    } else {
                        u -= u.floor();
                        v -= v.floor();
                    }
                }
                let o = (py * w + px) * 4;
                if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                    layer_buf[o] = 0;
                    layer_buf[o + 1] = 0;
                    layer_buf[o + 2] = 0;
                    layer_buf[o + 3] = 0;
                    continue;
                }
                let mut alpha = base_a;
                if let Some((ws, we, wa, wf)) = wipe {
                    alpha *= wipe_mask(sx_scene as f64, sy_scene as f64, ws, we, wa, wf) as f32;
                }
                if alpha <= 0.001 {
                    layer_buf[o] = 0;
                    layer_buf[o + 1] = 0;
                    layer_buf[o + 2] = 0;
                    layer_buf[o + 3] = 0;
                    continue;
                }
                let fx = u * pw;
                let fy = v * ph;
                let x0 = (fx as usize).min(pw_i - 1);
                let y0 = (fy as usize).min(ph_i - 1);
                let x1 = (x0 + 1).min(pw_i - 1);
                let y1 = (y0 + 1).min(ph_i - 1);
                let tx = fx - x0 as f32;
                let ty = fy - y0 as f32;
                let i00 = (y0 * pw_i + x0) * 4;
                let i10 = (y0 * pw_i + x1) * 4;
                let i01 = (y1 * pw_i + x0) * 4;
                let i11 = (y1 * pw_i + x1) * 4;
                let wx1 = tx;
                let wx0 = 1.0 - tx;
                let wy1 = ty;
                let wy0 = 1.0 - ty;
                let mut r0 = (pdata[i00] as f32 * wx0 + pdata[i10] as f32 * wx1) * wy0
                    + (pdata[i01] as f32 * wx0 + pdata[i11] as f32 * wx1) * wy1;
                let mut g0 = (pdata[i00 + 1] as f32 * wx0 + pdata[i10 + 1] as f32 * wx1) * wy0
                    + (pdata[i01 + 1] as f32 * wx0 + pdata[i11 + 1] as f32 * wx1) * wy1;
                let mut b0 = (pdata[i00 + 2] as f32 * wx0 + pdata[i10 + 2] as f32 * wx1) * wy0
                    + (pdata[i01 + 2] as f32 * wx0 + pdata[i11 + 2] as f32 * wx1) * wy1;
                if exp_on {
                    r0 = (r0 * exp_mul32 + exp_off32 * 255.0).clamp(0.0, 255.0);
                    g0 = (g0 * exp_mul32 + exp_off32 * 255.0).clamp(0.0, 255.0);
                    b0 = (b0 * exp_mul32 + exp_off32 * 255.0).clamp(0.0, 255.0);
                }
                if gamma_on {
                    r0 = ((r0 / 255.0).clamp(0.0, 1.0).powf(inv_gamma32)) * 255.0;
                    g0 = ((g0 / 255.0).clamp(0.0, 1.0).powf(inv_gamma32)) * 255.0;
                    b0 = ((b0 / 255.0).clamp(0.0, 1.0).powf(inv_gamma32)) * 255.0;
                }
                if sat_on {
                    let luma = 0.299 * r0 + 0.587 * g0 + 0.114 * b0;
                    r0 = luma + (r0 - luma) * sf;
                    g0 = luma + (g0 - luma) * sf;
                    b0 = luma + (b0 - luma) * sf;
                }
                layer_buf[o] = (r0 + 0.5).clamp(0.0, 255.0) as u8;
                layer_buf[o + 1] = (g0 + 0.5).clamp(0.0, 255.0) as u8;
                layer_buf[o + 2] = (b0 + 0.5).clamp(0.0, 255.0) as u8;
                layer_buf[o + 3] = (alpha.clamp(0.0, 1.0) * 255.0) as u8;
            }
        }
    }
    if blur_sigma > 0.4 {
        blur_rgba(&mut r.layer, &mut r.temp, w, h, blur_sigma);
    }
    if let Some((strength, _angle)) = dblur
        && strength > 0.001
    {
        let radius = (strength * 32.0 * k).round().max(1.0) as usize;
        box_blur_rgba(&mut r.layer, &mut r.temp, w, h, radius);
    }
    composite_rgba(&mut r.main, &r.layer, w, h, blending_of(layer), 1.0);
    Ok(())
}

fn mirror_scene_x(x: f64) -> f64 {
    let a = x - SCENE_W * 2.0 * (x / (SCENE_W * 2.0)).floor();
    if a > SCENE_W { SCENE_W * 2.0 - a } else { a }
}

fn mirror_scene_y(y: f64) -> f64 {
    let a = y - SCENE_H * 2.0 * (y / (SCENE_H * 2.0)).floor();
    if a > SCENE_H { SCENE_H * 2.0 - a } else { a }
}

fn warp_buffer(
    buf: &mut [u8],
    tmp: &mut [u8],
    w: usize,
    h: usize,
    f: impl Fn(f64, f64) -> (f64, f64),
) {
    let inv_k = SCENE_W as f32 / w as f32;
    let sx_scale = w as f32 / SCENE_W as f32;
    let sy_scale = h as f32 / SCENE_H as f32;
    let wi = w as i32;
    let hi = h as i32;
    for py in 0..h {
        let sy = (py as f32 + 0.5) * inv_k;
        let sy64 = sy as f64;
        for px in 0..w {
            let sx = (px as f32 + 0.5) * inv_k;
            let (tx, ty) = f(sx as f64, sy64);
            let tx = if (0.0..SCENE_W).contains(&tx) {
                tx
            } else {
                mirror_scene_x(tx)
            };
            let ty = if (0.0..SCENE_H).contains(&ty) {
                ty
            } else {
                mirror_scene_y(ty)
            };
            let fx = tx as f32 * sx_scale - 0.5;
            let fy = ty as f32 * sy_scale - 0.5;
            let x0f = fx.floor();
            let y0f = fy.floor();
            let tx = fx - x0f;
            let ty = fy - y0f;
            let x0 = (x0f as i32).clamp(0, wi - 1) as usize;
            let y0 = (y0f as i32).clamp(0, hi - 1) as usize;
            let x1 = (x0 + 1).min(w - 1);
            let y1 = (y0 + 1).min(h - 1);
            let i00 = (y0 * w + x0) * 4;
            let i10 = (y0 * w + x1) * 4;
            let i01 = (y1 * w + x0) * 4;
            let i11 = (y1 * w + x1) * 4;
            let wx1 = tx;
            let wx0 = 1.0 - tx;
            let wy1 = ty;
            let wy0 = 1.0 - ty;
            let o = (py * w + px) * 4;
            for c in 0..3 {
                let v = (buf[i00 + c] as f32 * wx0 + buf[i10 + c] as f32 * wx1) * wy0
                    + (buf[i01 + c] as f32 * wx0 + buf[i11 + c] as f32 * wx1) * wy1;
                tmp[o + c] = (v + 0.5).clamp(0.0, 255.0) as u8;
            }
            tmp[o + 3] = buf[o + 3];
        }
    }
    buf.copy_from_slice(tmp);
}

fn apply_exposure_params(buf: &mut [u8], exposure: f64, gamma: f64, offset: f64) {
    if exposure.abs() < 1e-6 && (gamma - 1.0).abs() < 1e-6 && offset.abs() < 1e-6 {
        return;
    }
    let mul = 2f64.powf(exposure);
    let g = if gamma > 0.0 { gamma } else { 1.0 };
    let mut lut = [0u8; 256];
    for i in 0..256 {
        let v = ((i as f64 / 255.0) * mul + offset)
            .clamp(0.0, 1.0)
            .powf(1.0 / g);
        lut[i] = (v * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    for px in buf.chunks_exact_mut(4) {
        px[0] = lut[px[0] as usize];
        px[1] = lut[px[1] as usize];
        px[2] = lut[px[2] as usize];
    }
}

fn apply_satvib_buf(buf: &mut [u8], saturation: f64) {
    if saturation.abs() < 1e-5 {
        return;
    }
    let s = (1.0 + saturation).clamp(0.0, 3.0);
    for px in buf.chunks_exact_mut(4) {
        let r = px[0] as f64;
        let g = px[1] as f64;
        let b = px[2] as f64;
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        px[0] = (luma + (r - luma) * s).round().clamp(0.0, 255.0) as u8;
        px[1] = (luma + (g - luma) * s).round().clamp(0.0, 255.0) as u8;
        px[2] = (luma + (b - luma) * s).round().clamp(0.0, 255.0) as u8;
    }
}

fn apply_exposure_rgb(buf: &mut [u8], exposure: f64, gamma: f64, offset: f64) {
    if exposure.abs() < 1e-6 && (gamma - 1.0).abs() < 1e-6 && offset.abs() < 1e-6 {
        return;
    }
    let mul = 2f64.powf(exposure);
    let g = if gamma > 0.0 { gamma } else { 1.0 };
    let mut lut = [0u8; 256];
    for i in 0..256 {
        let v = ((i as f64 / 255.0) * mul + offset)
            .clamp(0.0, 1.0)
            .powf(1.0 / g);
        lut[i] = (v * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    for px in buf.chunks_exact_mut(3) {
        px[0] = lut[px[0] as usize];
        px[1] = lut[px[1] as usize];
        px[2] = lut[px[2] as usize];
    }
}

fn apply_satvib_rgb(buf: &mut [u8], saturation: f64) {
    if saturation.abs() < 1e-5 {
        return;
    }
    let s = (1.0 + saturation).clamp(0.0, 3.0);
    for px in buf.chunks_exact_mut(3) {
        let r = px[0] as f64;
        let g = px[1] as f64;
        let b = px[2] as f64;
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        px[0] = (luma + (r - luma) * s).round().clamp(0.0, 255.0) as u8;
        px[1] = (luma + (g - luma) * s).round().clamp(0.0, 255.0) as u8;
        px[2] = (luma + (b - luma) * s).round().clamp(0.0, 255.0) as u8;
    }
}

fn apply_bloom_fast(r: &mut Renderer, sigma: f64, opacity: f64, t_ms: f64) {
    let w = r.w;
    let h = r.h;
    if r.bloom_has && (t_ms - r.bloom_last_ms).abs() < 100.0 {
        if r.bloom_reuse {
            r.bloom_reuse = false;
            for (m, c) in r.main.iter_mut().zip(r.bloom_cache.iter()) {
                *m = m.saturating_add(*c);
            }
            return;
        }
        r.bloom_reuse = true;
    } else {
        r.bloom_reuse = true;
    }
    r.bloom_has = true;
    r.bloom_last_ms = t_ms;
    let factor = if sigma > 48.0 {
        8usize
    } else if sigma > 18.0 {
        4
    } else {
        2
    };
    let sw = (w / factor).max(1);
    let sh = (h / factor).max(1);
    let mut small = std::mem::take(&mut r.small_a);
    let mut stmp = std::mem::take(&mut r.small_b);
    small.clear();
    small.resize(sw * sh * 4, 0);
    stmp.clear();
    stmp.resize(sw * sh * 4, 0);
    let area = (factor * factor) as u32;
    let mut hot_r = [0u8; 256];
    let mut hot_g = [0u8; 256];
    let mut hot_b = [0u8; 256];
    for i in 0..256 {
        let v = (i as f64 / 255.0).powf(1.7);
        hot_r[i] = (v * 0.30 * 1.14 * 255.0).min(255.0) as u8;
        hot_g[i] = (v * 0.30 * 0.98 * 255.0).min(255.0) as u8;
        hot_b[i] = (v * 0.30 * 1.04 * 255.0).min(255.0) as u8;
    }
    for sy in 0..sh {
        for sx in 0..sw {
            let mut sum = [0u32; 3];
            for dy in 0..factor {
                let y = (sy * factor + dy).min(h - 1);
                let row = y * w;
                for dx in 0..factor {
                    let x = (sx * factor + dx).min(w - 1);
                    let i = (row + x) * 3;
                    sum[0] += r.main[i] as u32;
                    sum[1] += r.main[i + 1] as u32;
                    sum[2] += r.main[i + 2] as u32;
                }
            }
            let o = (sy * sw + sx) * 4;
            small[o] = hot_r[(sum[0] / area) as usize];
            small[o + 1] = hot_g[(sum[1] / area) as usize];
            small[o + 2] = hot_b[(sum[2] / area) as usize];
            small[o + 3] = 255;
        }
    }
    let radius = ((sigma / factor as f64) * 0.9).round().clamp(1.0, 90.0) as usize;
    for _ in 0..2 {
        box_blur_rgba(&mut small, &mut stmp, sw, sh, radius);
    }
    let op32 = opacity as f32;
    let swf = sw as f32;
    let shf = sh as f32;
    let wf = w as f32;
    let hf = h as f32;
    let xscale = swf / wf;
    let mut xs0 = Vec::with_capacity(w);
    let mut xs1 = Vec::with_capacity(w);
    let mut xts = Vec::with_capacity(w);
    for px in 0..w {
        let fx = (px as f32 + 0.5) * xscale - 0.5;
        let x0 = fx.floor().max(0.0) as usize;
        let x1 = (x0 + 1).min(sw - 1);
        xs0.push(x0);
        xs1.push(x1);
        xts.push((fx - x0 as f32).clamp(0.0, 1.0));
    }
    for py in 0..h {
        let fy = (py as f32 + 0.5) * shf / hf - 0.5;
        let y0 = fy.floor().max(0.0) as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = (fy - y0 as f32).clamp(0.0, 1.0);
        let wy1 = ty;
        let wy0 = 1.0 - ty;
        let row0 = y0 * sw;
        let row1 = y1 * sw;
        let mut o = py * w * 3;
        for px in 0..w {
            let x0 = xs0[px];
            let x1 = xs1[px];
            let tx = xts[px];
            let wx1 = tx;
            let wx0 = 1.0 - tx;
            let i00 = (row0 + x0) * 4;
            let i10 = (row0 + x1) * 4;
            let i01 = (row1 + x0) * 4;
            let i11 = (row1 + x1) * 4;
            for c in 0..3 {
                let v = (small[i00 + c] as f32 * wx0 + small[i10 + c] as f32 * wx1) * wy0
                    + (small[i01 + c] as f32 * wx0 + small[i11 + c] as f32 * wx1) * wy1;
                let add = (v * op32 + 0.5).clamp(0.0, 255.0) as u8;
                r.bloom_cache[o + c] = add;
                r.main[o + c] = r.main[o + c].saturating_add(add);
            }
            o += 3;
        }
    }
    r.small_a = small;
    r.small_b = stmp;
}

fn blur_rgba_fast(buf: &mut [u8], tmp: &mut [u8], w: usize, h: usize, sigma: f64) {
    if sigma <= 0.4 {
        return;
    }
    if sigma <= 6.0 {
        blur_rgba(buf, tmp, w, h, sigma);
        return;
    }
    let factor = if sigma > 48.0 {
        8usize
    } else if sigma > 18.0 {
        4
    } else {
        2
    };
    let sw = (w / factor).max(1);
    let sh = (h / factor).max(1);
    let mut small = vec![0u8; sw * sh * 4];
    for sy in 0..sh {
        for sx in 0..sw {
            let mut sum = [0u32; 3];
            let mut count = 0u32;
            for dy in 0..factor {
                let y = (sy * factor + dy).min(h - 1);
                for dx in 0..factor {
                    let x = (sx * factor + dx).min(w - 1);
                    let i = (y * w + x) * 4;
                    for c in 0..3 {
                        sum[c] += buf[i + c] as u32;
                    }
                    count += 1;
                }
            }
            let o = (sy * sw + sx) * 4;
            for c in 0..3 {
                small[o + c] = (sum[c] / count) as u8;
            }
            small[o + 3] = 255;
        }
    }
    let mut stmp = vec![0u8; sw * sh * 4];
    let radius = ((sigma / factor as f64) * 0.9).round().clamp(1.0, 90.0) as usize;
    for _ in 0..2 {
        box_blur_rgba(&mut small, &mut stmp, sw, sh, radius);
    }
    for py in 0..h {
        let fy = (py as f64 * sh as f64 / h as f64) - 0.5;
        let y0 = fy.floor().max(0.0) as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = (fy - y0 as f64).clamp(0.0, 1.0);
        for px in 0..w {
            let fx = (px as f64 * sw as f64 / w as f64) - 0.5;
            let x0 = fx.floor().max(0.0) as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = (fx - x0 as f64).clamp(0.0, 1.0);
            let i00 = (y0 * sw + x0) * 4;
            let i10 = (y0 * sw + x1) * 4;
            let i01 = (y1 * sw + x0) * 4;
            let i11 = (y1 * sw + x1) * 4;
            let w00 = (1.0 - tx) * (1.0 - ty);
            let w10 = tx * (1.0 - ty);
            let w01 = (1.0 - tx) * ty;
            let w11 = tx * ty;
            let o = (py * w + px) * 4;
            for c in 0..3 {
                let v = small[i00 + c] as f64 * w00
                    + small[i10 + c] as f64 * w10
                    + small[i01 + c] as f64 * w01
                    + small[i11 + c] as f64 * w11;
                buf[o + c] = v.round().clamp(0.0, 255.0) as u8;
            }
            buf[o + 3] = 255;
        }
    }
}

fn directional_blur(
    buf: &mut [u8],
    tmp: &mut [u8],
    w: usize,
    h: usize,
    radius: usize,
    vertical: bool,
) {
    if radius == 0 {
        return;
    }
    let inv = 1.0 / (2 * radius + 1) as f32;
    if vertical {
        for x in 0..w {
            let mut sums = [0.0f32; 3];
            let last = radius.min(h - 1);
            for k in 0..=last {
                let i = (k * w + x) * 4;
                for c in 0..3 {
                    sums[c] += buf[i + c] as f32;
                }
            }
            for y in 0..h {
                let o = (y * w + x) * 4;
                for c in 0..3 {
                    tmp[o + c] = (sums[c] * inv).round().clamp(0.0, 255.0) as u8;
                }
                tmp[o + 3] = buf[o + 3];
                if y >= radius {
                    let i = ((y - radius) * w + x) * 4;
                    for c in 0..3 {
                        sums[c] -= buf[i + c] as f32;
                    }
                }
                let add = y + radius + 1;
                if add < h {
                    let i = (add * w + x) * 4;
                    for c in 0..3 {
                        sums[c] += buf[i + c] as f32;
                    }
                }
            }
        }
    } else {
        for y in 0..h {
            let row = y * w;
            let mut sums = [0.0f32; 3];
            let last = radius.min(w - 1);
            for k in 0..=last {
                let i = (row + k) * 4;
                for c in 0..3 {
                    sums[c] += buf[i + c] as f32;
                }
            }
            for x in 0..w {
                let o = (row + x) * 4;
                for c in 0..3 {
                    tmp[o + c] = (sums[c] * inv).round().clamp(0.0, 255.0) as u8;
                }
                tmp[o + 3] = buf[o + 3];
                if x >= radius {
                    let i = (row + x - radius) * 4;
                    for c in 0..3 {
                        sums[c] -= buf[i + c] as f32;
                    }
                }
                let add = x + radius + 1;
                if add < w {
                    let i = (row + add) * 4;
                    for c in 0..3 {
                        sums[c] += buf[i + c] as f32;
                    }
                }
            }
        }
    }
    buf.copy_from_slice(tmp);
}

fn rgb_split(
    buf: &mut [u8],
    tmp: &mut [u8],
    w: usize,
    h: usize,
    strength: f64,
    angle: f64,
    center_channel: i32,
) {
    if strength.abs() < 1e-4 {
        return;
    }
    let shift = strength * 220.0 * (w as f64 / SCENE_W);
    let a = angle.to_radians();
    let dx = (a.cos() * shift).round() as i32;
    let dy = (a.sin() * shift).round() as i32;
    let wi = w as i32;
    let hi = h as i32;
    for y in 0..hi {
        for x in 0..wi {
            let o = ((y as usize) * w + x as usize) * 4;
            let sample = |sx: i32, sy: i32, c: usize| -> u8 {
                let sx = sx.clamp(0, wi - 1) as usize;
                let sy = sy.clamp(0, hi - 1) as usize;
                buf[(sy * w + sx) * 4 + c]
            };
            let r = if center_channel == 0 {
                buf[o]
            } else {
                sample(x - dx, y - dy, 0)
            };
            let g = if center_channel == 1 {
                buf[o + 1]
            } else {
                sample(x, y, 1)
            };
            let b = if center_channel == 2 {
                buf[o + 2]
            } else {
                sample(x + dx, y + dy, 2)
            };
            tmp[o] = r;
            tmp[o + 1] = g;
            tmp[o + 2] = b;
            tmp[o + 3] = buf[o + 3];
        }
    }
    buf.copy_from_slice(tmp);
}

fn zoom_blur(buf: &mut [u8], tmp: &mut [u8], w: usize, h: usize, strength: f64) {
    if strength.abs() < 0.0005 {
        return;
    }
    let inv_k = SCENE_W as f32 / w as f32;
    let sx_scale = w as f32 / SCENE_W as f32;
    let sy_scale = h as f32 / SCENE_H as f32;
    let cx = (SCENE_W * 0.5) as f32;
    let cy = (SCENE_H * 0.5) as f32;
    let strength = strength as f32;
    let samples = 5;
    let wi = w as i32;
    let hi = h as i32;
    for py in 0..h {
        let sy = (py as f32 + 0.5) * inv_k;
        for px in 0..w {
            let sx = (px as f32 + 0.5) * inv_k;
            let mut acc = [0.0f32; 3];
            let mut wsum = 0.0f32;
            for i in 0..samples {
                let f = 1.0 - strength * 0.22 * (i as f32 / (samples - 1) as f32);
                let mut tx = cx + (sx - cx) * f;
                let mut ty = cy + (sy - cy) * f;
                if !(0.0..SCENE_W as f32).contains(&tx) {
                    tx = mirror_scene_x(tx as f64) as f32;
                }
                if !(0.0..SCENE_H as f32).contains(&ty) {
                    ty = mirror_scene_y(ty as f64) as f32;
                }
                let fx = tx * sx_scale - 0.5;
                let fy = ty * sy_scale - 0.5;
                let x0f = fx.floor();
                let y0f = fy.floor();
                let txw = fx - x0f;
                let tyw = fy - y0f;
                let x0 = (x0f as i32).clamp(0, wi - 1) as usize;
                let y0 = (y0f as i32).clamp(0, hi - 1) as usize;
                let x1 = (x0 + 1).min(w - 1);
                let y1 = (y0 + 1).min(h - 1);
                let i00 = (y0 * w + x0) * 4;
                let i10 = (y0 * w + x1) * 4;
                let i01 = (y1 * w + x0) * 4;
                let i11 = (y1 * w + x1) * 4;
                let wx1 = txw;
                let wx0 = 1.0 - txw;
                let wy1 = tyw;
                let wy0 = 1.0 - tyw;
                let wt = 1.0 - i as f32 / samples as f32 * 0.5;
                for ch in 0..3 {
                    let v = (buf[i00 + ch] as f32 * wx0 + buf[i10 + ch] as f32 * wx1) * wy0
                        + (buf[i01 + ch] as f32 * wx0 + buf[i11 + ch] as f32 * wx1) * wy1;
                    acc[ch] += v * wt;
                }
                wsum += wt;
            }
            let o = (py * w + px) * 4;
            for ch in 0..3 {
                tmp[o + ch] = (acc[ch] / wsum + 0.5).clamp(0.0, 255.0) as u8;
            }
            tmp[o + 3] = buf[o + 3];
        }
    }
    buf.copy_from_slice(tmp);
}

fn draw_adjustment(r: &mut Renderer, layer: &Node, t_ms: f64) -> Result<(), String> {
    let t = progress(layer, t_ms);
    let lift_idx = layer.kids.iter().position(|n| {
        n.tag == "effect" && n.attrs.get("id").is_some_and(|id| id.ends_with(".lift"))
    });
    let Some(lift_idx) = lift_idx else {
        return Ok(());
    };
    let lift = &layer.kids[lift_idx];
    let fill = prop(Some(lift), "fill", t, 0.0);
    if fill > 0.5 {
        return Ok(());
    }
    let opacity = layer_opacity(layer, t) * eval_fade_effect(layer, t_ms);
    if opacity <= 0.0 {
        return Ok(());
    }
    let names: Vec<&str> = layer
        .kids
        .iter()
        .skip(lift_idx + 1)
        .filter(|n| n.tag == "effect")
        .map(|e| {
            e.attrs
                .get("id")
                .and_then(|id| id.rsplit('.').next())
                .unwrap_or("")
        })
        .collect();
    let blending = blending_of(layer);
    if blending == "normal"
        && opacity >= 0.999
        && !names.is_empty()
        && names
            .iter()
            .all(|n| matches!(*n, "exposure" | "satvib" | "lift" | "fade"))
    {
        for e in layer.kids.iter().skip(lift_idx + 1) {
            if e.tag != "effect" {
                continue;
            }
            let id = e.attrs.get("id").map(String::as_str).unwrap_or("");
            match id.rsplit('.').next().unwrap_or("") {
                "exposure" => {
                    let exp = prop(Some(e), "exposure", t, 0.0);
                    let gamma = prop(Some(e), "gamma", t, 1.0);
                    let off = prop(Some(e), "offset", t, 0.0);
                    apply_exposure_rgb(&mut r.main, exp, gamma, off);
                }
                "satvib" => {
                    let sat = prop(Some(e), "saturation", t, 0.0);
                    apply_satvib_rgb(&mut r.main, sat);
                }
                _ => {}
            }
        }
        return Ok(());
    }
    if blending == "linear-dodge" && names.contains(&"colorhot") && names.contains(&"gaussianblur")
    {
        let mut sigma = 0.0;
        for e in layer.kids.iter().skip(lift_idx + 1) {
            if e.tag != "effect" {
                continue;
            }
            let id = e.attrs.get("id").map(String::as_str).unwrap_or("");
            if id.rsplit('.').next() == Some("gaussianblur") {
                sigma = prop(Some(e), "strength", t, 0.0) * 55.0 * r.k;
            }
        }
        apply_bloom_fast(r, sigma, opacity, t_ms);
        return Ok(());
    }
    let w = r.w;
    let h = r.h;
    let aw = (w / 2).max(1);
    let ah = (h / 2).max(1);
    let mut buf = std::mem::take(&mut r.small_a);
    let mut tmp = std::mem::take(&mut r.small_b);
    buf.clear();
    buf.resize(aw * ah * 4, 0);
    tmp.clear();
    tmp.resize(aw * ah * 4, 0);
    for sy in 0..ah {
        let y = (sy * 2).min(h - 1);
        let row = y * w;
        for sx in 0..aw {
            let x = (sx * 2).min(w - 1);
            let si = (row + x) * 3;
            let di = (sy * aw + sx) * 4;
            buf[di] = r.main[si];
            buf[di + 1] = r.main[si + 1];
            buf[di + 2] = r.main[si + 2];
            buf[di + 3] = 255;
        }
    }
    let mut i = lift_idx + 1;
    let kids = &layer.kids;
    while i < kids.len() {
        let e = &kids[i];
        i += 1;
        if e.tag != "effect" {
            continue;
        }
        let id = e.attrs.get("id").map(String::as_str).unwrap_or("");
        let name = id.rsplit('.').next().unwrap_or("");
        match name {
            "wavewarp2" => {
                let mut waves = Vec::with_capacity(2);
                waves.push(make_wave(
                    prop(Some(e), "a1d", t, 0.0),
                    prop(Some(e), "m1", t, 0.0),
                    prop(Some(e), "a2d", t, 0.0),
                    prop(Some(e), "m2", t, 0.0),
                    prop(Some(e), "phase", t, 0.0),
                ));
                while i < kids.len() {
                    let n = &kids[i];
                    if n.tag != "effect"
                        || n.attrs
                            .get("id")
                            .map(String::as_str)
                            .unwrap_or("")
                            .rsplit('.')
                            .next()
                            != Some("wavewarp2")
                    {
                        break;
                    }
                    waves.push(make_wave(
                        prop(Some(n), "a1d", t, 0.0),
                        prop(Some(n), "m1", t, 0.0),
                        prop(Some(n), "a2d", t, 0.0),
                        prop(Some(n), "m2", t, 0.0),
                        prop(Some(n), "phase", t, 0.0),
                    ));
                    i += 1;
                }
                warp_buffer(&mut buf, &mut tmp, aw, ah, |x, y| {
                    let (dx, dy) = wave_offset(&waves, x, y);
                    (x - dx, y - dy)
                });
            }
            "tile" => {
                let tile = Tile {
                    scale: prop(Some(e), "scale", t, 1.0),
                    phase: prop(Some(e), "phase", t, 0.0),
                    mirror: prop(Some(e), "mirror", t, 1.0) > 0.5,
                    vertoffs: prop(Some(e), "vertoffs", t, 0.0) > 0.5,
                };
                if (tile.scale - 1.0).abs() > 0.005 || tile.phase.abs() > 0.005 {
                    warp_buffer(&mut buf, &mut tmp, aw, ah, |x, y| {
                        let u = x / SCENE_W;
                        let v = y / SCENE_H;
                        let (u2, v2) = wrap_uv(u, v, &tile, true);
                        (u2 * SCENE_W, v2 * SCENE_H)
                    });
                }
            }
            "circularripple2" => {
                let strength = prop(Some(e), "strength", t, 0.0);
                let freq = prop(Some(e), "frequency", t, 0.0);
                let phase = prop(Some(e), "phase", t, 0.0);
                let radius = prop(Some(e), "radius", t, 0.8);
                warp_buffer(&mut buf, &mut tmp, aw, ah, |x, y| {
                    let (dx, dy) = ripple_offset(x, y, strength, freq, phase, radius);
                    (x - dx, y - dy)
                });
            }
            "exposure" => {
                let exp = prop(Some(e), "exposure", t, 0.0);
                let gamma = prop(Some(e), "gamma", t, 1.0);
                let offset = prop(Some(e), "offset", t, 0.0);
                apply_exposure_params(&mut buf, exp, gamma, offset);
            }
            "satvib" => {
                let sat = prop(Some(e), "saturation", t, 0.0);
                apply_satvib_buf(&mut buf, sat);
            }
            "dblur" => {
                let strength = prop(Some(e), "strength", t, 0.0);
                let angle = prop(Some(e), "angle", t, 90.0);
                let radius = (strength * 48.0 * (aw as f64 / SCENE_W)).round().max(1.0) as usize;
                if strength > 0.001 {
                    directional_blur(
                        &mut buf,
                        &mut tmp,
                        aw,
                        ah,
                        radius,
                        (angle - 90.0).abs() < 45.0,
                    );
                }
            }
            "rgbsep" => {
                let strength = prop(Some(e), "strength", t, 0.0);
                let angle = prop(Some(e), "angle", t, 0.0);
                let center = prop(Some(e), "centerChannel", t, 1.0) as i32;
                if strength > 0.0005 {
                    rgb_split(&mut buf, &mut tmp, aw, ah, strength, angle, center);
                }
            }
            "zoomblur3" => {
                let strength = prop(Some(e), "strength", t, 0.0);
                if strength > 0.0005 {
                    zoom_blur(&mut buf, &mut tmp, aw, ah, strength);
                }
            }
            "turbulentdisplace" => {
                let intensity = prop(Some(e), "intensity", t, 0.0);
                let scale = prop(Some(e), "scale", t, 1.0);
                let evolution = prop(Some(e), "evolution", t, 0.0);
                if intensity > 0.001 {
                    warp_buffer(&mut buf, &mut tmp, aw, ah, |x, y| {
                        let (dx, dy) = turbulent_offset(x, y, intensity, scale, evolution);
                        (x - dx, y - dy)
                    });
                }
            }
            "gaussianblur" => {
                let strength = prop(Some(e), "strength", t, 0.0);
                let sigma = strength * 55.0 * (aw as f64 / SCENE_W);
                blur_rgba_fast(&mut buf, &mut tmp, aw, ah, sigma);
            }
            "fade" | "lift" | "colorhot" => {}
            _ => {}
        }
    }
    let hf = h as f32;
    let ahf = ah as f32;
    let awf = aw as f32;
    let op = opacity as f32;
    let xscale = awf / w as f32;
    let mut xs0 = Vec::with_capacity(w);
    let mut xs1 = Vec::with_capacity(w);
    let mut xts = Vec::with_capacity(w);
    for px in 0..w {
        let fx = (px as f32 + 0.5) * xscale - 0.5;
        let x0 = fx.floor().max(0.0) as usize;
        let x1 = (x0 + 1).min(aw - 1);
        xs0.push(x0);
        xs1.push(x1);
        xts.push((fx - x0 as f32).clamp(0.0, 1.0));
    }
    for py in 0..h {
        let fy = (py as f32 + 0.5) * ahf / hf - 0.5;
        let y0 = fy.floor().max(0.0) as usize;
        let y1 = (y0 + 1).min(ah - 1);
        let ty = (fy - y0 as f32).clamp(0.0, 1.0);
        let wy1 = ty;
        let wy0 = 1.0 - ty;
        let row0 = y0 * aw;
        let row1 = y1 * aw;
        let mut o = py * w * 3;
        for px in 0..w {
            let x0 = xs0[px];
            let x1 = xs1[px];
            let tx = xts[px];
            let wx1 = tx;
            let wx0 = 1.0 - tx;
            let i00 = (row0 + x0) * 4;
            let i10 = (row0 + x1) * 4;
            let i01 = (row1 + x0) * 4;
            let i11 = (row1 + x1) * 4;
            for c in 0..3 {
                let v = (buf[i00 + c] as f32 * wx0 + buf[i10 + c] as f32 * wx1) * wy0
                    + (buf[i01 + c] as f32 * wx0 + buf[i11 + c] as f32 * wx1) * wy1;
                r.main[o + c] = if op >= 0.999 {
                    (v + 0.5).clamp(0.0, 255.0) as u8
                } else {
                    let dst = r.main[o + c] as f32;
                    (v * op + dst * (1.0 - op) + 0.5).clamp(0.0, 255.0) as u8
                };
            }
            o += 3;
        }
    }
    r.small_a = buf;
    r.small_b = tmp;
    Ok(())
}

fn shape_size(layer: &Node) -> (f64, f64) {
    let size = prop_node(Some(layer), "size")
        .and_then(|n| n.attrs.get("value"))
        .map(|v| nums(v))
        .unwrap_or_else(|| vec![100.0, 100.0]);
    (
        size.first().copied().unwrap_or(100.0),
        size.get(1).copied().unwrap_or(100.0),
    )
}

fn draw_color_rect(r: &mut Renderer, layer: &Node, t_ms: f64) -> Result<(), String> {
    let t = progress(layer, t_ms);
    let world = world_of(layer, t_ms, &r.scene);
    let (hw, hh) = shape_size(layer);
    let fill = parse_color(
        child(layer, "fillColor")
            .and_then(|n| n.attrs.get("value"))
            .map(String::as_str),
    );
    if fill[3] == 0 {
        return Ok(());
    }
    let mut cx = world.x;
    let mut cy = world.y;
    if let Some(dm) = effect(layer, "displacemap3") {
        let offs = prop_node(Some(dm), "offs")
            .map(|n| value_at(Some(n), t, &[0.0, 0.0]))
            .unwrap_or_else(|| vec![0.0, 0.0]);
        cx += offs.first().copied().unwrap_or(0.0);
        cy += offs.get(1).copied().unwrap_or(0.0);
    }
    let exp = effect(layer, "exposure")
        .map(|e| prop(Some(e), "exposure", t, 0.0))
        .unwrap_or(0.0);
    let sat = effect(layer, "satvib")
        .map(|e| prop(Some(e), "saturation", t, 0.0))
        .unwrap_or(0.0);
    let mul = 2f64.powf(exp);
    let mut col = [
        fill[0] as f64 * mul,
        fill[1] as f64 * mul,
        fill[2] as f64 * mul,
    ];
    let luma = 0.299 * col[0] + 0.587 * col[1] + 0.114 * col[2];
    let sf = (1.0 + sat).clamp(0.0, 3.0);
    for c in col.iter_mut() {
        *c = (luma + (*c - luma) * sf).clamp(0.0, 255.0);
    }
    let base_alpha =
        fill[3] as f64 / 255.0 * layer_opacity(layer, t) * eval_fade_effect(layer, t_ms);
    if base_alpha <= 0.0 {
        return Ok(());
    }
    let w = r.w;
    let h = r.h;
    let k = r.k;
    let cos = world.rot.to_radians().cos();
    let sin = world.rot.to_radians().sin();
    let layer_buf = &mut r.layer;
    for py in 0..h {
        let sy = (py as f64 + 0.5) / k;
        for px in 0..w {
            let sx = (px as f64 + 0.5) / k;
            let dx = sx - cx;
            let dy = sy - cy;
            let lx = (dx * cos + dy * sin) / world.sx;
            let ly = (-dx * sin + dy * cos) / world.sy;
            let o = (py * w + px) * 4;
            if lx.abs() <= hw && ly.abs() <= hh {
                layer_buf[o] = col[0].round() as u8;
                layer_buf[o + 1] = col[1].round() as u8;
                layer_buf[o + 2] = col[2].round() as u8;
                layer_buf[o + 3] = (base_alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            } else {
                layer_buf[o] = 0;
                layer_buf[o + 1] = 0;
                layer_buf[o + 2] = 0;
                layer_buf[o + 3] = 0;
            }
        }
    }
    composite_rgba(&mut r.main, &r.layer, w, h, blending_of(layer), 1.0);
    Ok(())
}

fn draw_orb(r: &mut Renderer, layer: &Node, t_ms: f64) -> Result<(), String> {
    let t = progress(layer, t_ms);
    let world = world_of(layer, t_ms, &r.scene);
    let opacity = layer_opacity(layer, t) * eval_fade_effect(layer, t_ms);
    if opacity <= 0.0 {
        return Ok(());
    }
    let w = r.w;
    let h = r.h;
    let k = r.k;
    let elapsed = elapsed_sec(layer, t_ms);
    let swirl = effect(layer, "swirl4")
        .map(|e| prop(Some(e), "strength", t, 0.0))
        .unwrap_or(0.0);
    let cx = world.x;
    let cy = world.y;
    let radius = (world.sx.abs() * shape_size(layer).0).max(1.0);
    let layer_buf = &mut r.layer;
    for py in 0..h {
        let sy = (py as f64 + 0.5) / k;
        for px in 0..w {
            let sx = (px as f64 + 0.5) / k;
            let dx = (sx - cx) / radius;
            let dy = (sy - cy) / radius;
            let rr = (dx * dx + dy * dy).sqrt();
            let o = (py * w + px) * 4;
            if rr > 1.0 {
                layer_buf[o] = 0;
                layer_buf[o + 1] = 0;
                layer_buf[o + 2] = 0;
                layer_buf[o + 3] = 0;
                continue;
            }
            let rot = swirl * (1.0 - rr) * std::f64::consts::TAU * 1.2 + elapsed * 0.15;
            let rc = fast_cos(rot);
            let rs = fast_sin(rot);
            let rx = dx * rc - dy * rs;
            let ry = dx * rs + dy * rc;
            let xn = sx / SCENE_W;
            let yn = sy / SCENE_H;
            let grad =
                (0.42 - 0.36 * xn + 0.06 * (yn - 0.5) + rx * 0.02 + ry * 0.02).clamp(0.0, 1.0);
            let pulse = 0.92 + 0.08 * fast_sin(elapsed * 2.0 + rr * 6.0);
            let v = (grad * pulse * opacity * 1.32 * 255.0).clamp(0.0, 255.0) as u8;
            layer_buf[o] = v;
            layer_buf[o + 1] = v;
            layer_buf[o + 2] = v;
            layer_buf[o + 4 - 1] = 255;
        }
    }
    composite_rgba(&mut r.main, &r.layer, w, h, "normal", 1.0);
    Ok(())
}

fn blend_pixel_normal(main: &mut [u8], idx: usize, src: [f64; 3], alpha: f64) {
    if alpha <= 0.0 {
        return;
    }
    let o = idx * 3;
    let inv = 1.0 - alpha;
    for c in 0..3 {
        main[o + c] = (src[c] * alpha + main[o + c] as f64 * inv)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
}

fn draw_scatter(r: &mut Renderer, layer: &Node, t_ms: f64) {
    let t = progress(layer, t_ms);
    let scatter = match effect(layer, "scatter") {
        Some(s) => s,
        None => return,
    };
    let count = prop(Some(scatter), "count", t, 35.0).round().max(1.0) as usize;
    let radius = prop(Some(scatter), "radius", t, 1200.0);
    let evolution = prop(Some(scatter), "evolution", t, 0.0);
    let seed = prop(Some(scatter), "scatterSeed", t, 0.0);
    let alpha = prop(Some(scatter), "alpha", t, 1.0)
        * layer_opacity(layer, t)
        * eval_fade_effect(layer, t_ms);
    if alpha <= 0.0 {
        return;
    }
    let color = parse_color(
        prop_node(Some(scatter), "fillColor")
            .and_then(|n| n.attrs.get("value"))
            .map(String::as_str),
    );
    let rgb = [color[0] as f64, color[1] as f64, color[2] as f64];
    let w = r.w;
    let h = r.h;
    let k = r.k;
    for i in 0..count {
        let h1 = hash2(i as u32, 11, (seed * 1000.0) as i32 as u32);
        let h2 = hash2(i as u32, 29, 7);
        let h3 = hash2(i as u32, 47, 13);
        let ang = std::f64::consts::TAU * h1 + evolution * 0.35;
        let rr = radius * (0.15 + 0.85 * h2.sqrt());
        let x = SCENE_W * 0.5 + ang.cos() * rr;
        let y = SCENE_H * 0.5 + ang.sin() * rr;
        if x < -20.0 || x > SCENE_W + 20.0 || y < -20.0 || y > SCENE_H + 20.0 {
            continue;
        }
        let rad = (2.0 + 4.0 * h3) * k;
        let cx = x * k;
        let cy = y * k;
        let x0 = (cx - rad).floor().max(0.0) as usize;
        let x1 = ((cx + rad).ceil() as usize).min(w.saturating_sub(1));
        let y0 = (cy - rad).floor().max(0.0) as usize;
        let y1 = ((cy + rad).ceil() as usize).min(h.saturating_sub(1));
        for py in y0..=y1 {
            for px in x0..=x1 {
                let dx = px as f64 + 0.5 - cx;
                let dy = py as f64 + 0.5 - cy;
                let d = (dx * dx + dy * dy).sqrt();
                let a = clamp01((rad - d) / 1.2) * alpha * 0.75;
                if a > 0.001 {
                    blend_pixel_normal(&mut r.main, py * w + px, rgb, a);
                }
            }
        }
    }
}

fn font_upm(font: &FontArc) -> f64 {
    font.units_per_em().unwrap_or(1000.0) as f64
}

fn font_height_units(font: &FontArc) -> f64 {
    (font.ascent_unscaled() - font.descent_unscaled()) as f64
}

fn em_scale(font: &FontArc, em_px: f64) -> PxScale {
    let upm = font_upm(font);
    PxScale::from((em_px * font_height_units(font) / upm) as f32)
}

fn advance_px(font: &FontArc, c: char, px: f64) -> f64 {
    let gid = font.glyph_id(c);
    font.h_advance_unscaled(gid) as f64 * px / font_upm(font)
}

fn build_glyph_mask(font: &FontArc, ch: char, sprite_size: u32) -> GlyphMask {
    let scale = em_scale(font, sprite_size as f64);
    let gid = font.glyph_id(ch);
    let Some(outline) = font.outline(gid) else {
        return GlyphMask {
            w: 0,
            h: 0,
            ox: 0.0,
            oy: 0.0,
            data: Vec::new(),
        };
    };
    let sf = font.as_scaled(scale).scale_factor();
    let pb = outline.px_bounds(sf, point(0.0, 0.0));
    let w = pb.width().max(0.0) as u32;
    let h = pb.height().max(0.0) as u32;
    if w == 0 || h == 0 {
        return GlyphMask {
            w: 0,
            h: 0,
            ox: 0.0,
            oy: 0.0,
            data: Vec::new(),
        };
    }
    let map = |p: ab_glyph::Point| -> (f32, f32) {
        (
            p.x * sf.horizontal - pb.min.x,
            p.y * -sf.vertical - pb.min.y,
        )
    };
    let mut pb_path = PathBuilder::new();
    let mut current: Option<(f32, f32)> = None;
    for curve in &outline.curves {
        match curve {
            OutlineCurve::Line(p0, p1) => {
                let a = map(*p0);
                let b = map(*p1);
                if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01) {
                    pb_path.move_to(a.0, a.1);
                }
                pb_path.line_to(b.0, b.1);
                current = Some(b);
            }
            OutlineCurve::Quad(p0, p1, p2) => {
                let a = map(*p0);
                let b = map(*p1);
                let c = map(*p2);
                if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01) {
                    pb_path.move_to(a.0, a.1);
                }
                pb_path.quad_to(b.0, b.1, c.0, c.1);
                current = Some(c);
            }
            OutlineCurve::Cubic(p0, p1, p2, p3) => {
                let a = map(*p0);
                let b = map(*p1);
                let c = map(*p2);
                let d = map(*p3);
                if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01) {
                    pb_path.move_to(a.0, a.1);
                }
                pb_path.cubic_to(b.0, b.1, c.0, c.1, d.0, d.1);
                current = Some(d);
            }
        }
    }
    let Some(path) = pb_path.finish() else {
        return GlyphMask {
            w: 0,
            h: 0,
            ox: 0.0,
            oy: 0.0,
            data: Vec::new(),
        };
    };
    let Some(mut mask) = Mask::new(w, h) else {
        return GlyphMask {
            w: 0,
            h: 0,
            ox: 0.0,
            oy: 0.0,
            data: Vec::new(),
        };
    };
    mask.fill_path(
        &path,
        FillRule::Winding,
        true,
        tiny_skia::Transform::identity(),
    );
    GlyphMask {
        w,
        h,
        ox: pb.min.x as f64,
        oy: pb.min.y as f64,
        data: mask.take(),
    }
}

fn sample_mask(mask: &GlyphMask, u: f64, v: f64) -> f64 {
    if mask.w == 0 || mask.h == 0 || u < 0.0 || v < 0.0 || u > mask.w as f64 || v > mask.h as f64 {
        return 0.0;
    }
    let x = u - 0.5;
    let y = v - 0.5;
    let x0f = x.floor();
    let y0f = y.floor();
    let fx = x - x0f;
    let fy = y - y0f;
    let x0 = x0f as i32;
    let y0 = y0f as i32;
    let get = |ix: i32, iy: i32| -> f64 {
        if ix < 0 || iy < 0 || ix >= mask.w as i32 || iy >= mask.h as i32 {
            0.0
        } else {
            mask.data[(iy as u32 * mask.w + ix as u32) as usize] as f64 / 255.0
        }
    };
    let v00 = get(x0, y0);
    let v10 = get(x0 + 1, y0);
    let v01 = get(x0, y0 + 1);
    let v11 = get(x0 + 1, y0 + 1);
    let top = v00 + (v10 - v00) * fx;
    let bot = v01 + (v11 - v01) * fx;
    top + (bot - top) * fy
}

#[derive(Clone, Copy)]
struct Affine {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

impl Affine {
    fn mul(x: Self, y: Self) -> Self {
        Self {
            a: x.a * y.a + x.c * y.b,
            b: x.b * y.a + x.d * y.b,
            c: x.a * y.c + x.c * y.d,
            d: x.b * y.c + x.d * y.d,
            e: x.a * y.e + x.c * y.f + x.e,
            f: x.b * y.e + x.d * y.f + x.f,
        }
    }
    fn translate(x: f64, y: f64) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: x,
            f: y,
        }
    }
    fn scale(x: f64, y: f64) -> Self {
        Self {
            a: x,
            b: 0.0,
            c: 0.0,
            d: y,
            e: 0.0,
            f: 0.0,
        }
    }
    fn rotate(rad: f64) -> Self {
        let (s, c) = rad.sin_cos();
        Self {
            a: c,
            b: s,
            c: -s,
            d: c,
            e: 0.0,
            f: 0.0,
        }
    }
    fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }
    fn invert(&self) -> Option<Self> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        Some(Self {
            a: self.d * inv,
            b: -self.b * inv,
            c: -self.c * inv,
            d: self.a * inv,
            e: (self.c * self.f - self.d * self.e) * inv,
            f: (self.b * self.e - self.a * self.f) * inv,
        })
    }
}

fn box_blur_plane_full(plane: &mut [f32], w: usize, h: usize, sigma: f32) {
    if sigma <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let box_size = ((sigma as f64) * 3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0 + 0.5)
        .floor()
        .max(1.0) as usize;
    let radius = (box_size / 2).max(1);
    let mut tmp = vec![0.0f32; w * h];
    for _ in 0..3 {
        let inv = 1.0 / (2 * radius + 1) as f32;
        for y in 0..h {
            let row = y * w;
            let mut sum = 0.0f32;
            let last = radius.min(w - 1);
            for k in 0..=last {
                sum += plane[row + k];
            }
            for x in 0..w {
                tmp[row + x] = sum * inv;
                if x >= radius {
                    sum -= plane[row + x - radius];
                }
                let add = x + radius + 1;
                if add < w {
                    sum += plane[row + add];
                }
            }
        }
        for x in 0..w {
            let mut sum = 0.0f32;
            let last = radius.min(h - 1);
            for k in 0..=last {
                sum += tmp[k * w + x];
            }
            for y in 0..h {
                plane[y * w + x] = sum * inv;
                if y >= radius {
                    sum -= tmp[(y - radius) * w + x];
                }
                let add = y + radius + 1;
                if add < h {
                    sum += tmp[add * w + x];
                }
            }
        }
    }
}

fn build_glow_mask(mask: &GlyphMask, sigma: f32) -> GlyphMask {
    let pad = (sigma * 3.0).ceil() as i32 + 1;
    let pw = mask.w as i32 + pad * 2;
    let ph = mask.h as i32 + pad * 2;
    let mut plane = vec![0.0f32; (pw as usize) * (ph as usize)];
    for j in 0..mask.h as i32 {
        for i in 0..mask.w as i32 {
            let src = j as usize * mask.w as usize + i as usize;
            let dst = ((j + pad) as usize * pw as usize) + (i + pad) as usize;
            plane[dst] = mask.data[src] as f32 / 255.0;
        }
    }
    if sigma > 0.0 {
        box_blur_plane_full(&mut plane, pw as usize, ph as usize, sigma);
    }
    let data = plane
        .into_iter()
        .map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
        .collect();
    GlyphMask {
        w: pw as u32,
        h: ph as u32,
        ox: mask.ox - pad as f64,
        oy: mask.oy - pad as f64,
        data,
    }
}

fn composite_mask(
    main: &mut [u8],
    mw: usize,
    mh: usize,
    mask: &GlyphMask,
    r: f64,
    pen_x: f64,
    pen_y: f64,
    m: Affine,
    color: [u8; 3],
    alpha: f64,
) {
    if mask.w == 0 || mask.h == 0 || alpha <= 0.0 {
        return;
    }
    let left = pen_x + mask.ox * r;
    let top = pen_y + mask.oy * r;
    let s = Affine {
        a: m.a * r,
        b: m.b * r,
        c: m.c * r,
        d: m.d * r,
        e: m.a * left + m.c * top + m.e,
        f: m.b * left + m.d * top + m.f,
    };
    let Some(inv) = s.invert() else {
        return;
    };
    let corners = [
        s.apply(0.0, 0.0),
        s.apply(mask.w as f64, 0.0),
        s.apply(mask.w as f64, mask.h as f64),
        s.apply(0.0, mask.h as f64),
    ];
    let minx = corners.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let maxx = corners
        .iter()
        .map(|p| p.0)
        .fold(f64::NEG_INFINITY, f64::max);
    let miny = corners.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let maxy = corners
        .iter()
        .map(|p| p.1)
        .fold(f64::NEG_INFINITY, f64::max);
    let bx0 = minx.floor().max(0.0) as i32;
    let by0 = miny.floor().max(0.0) as i32;
    let bx1 = (maxx.ceil() as i32).min(mw as i32);
    let by1 = (maxy.ceil() as i32).min(mh as i32);
    if bx1 <= bx0 || by1 <= by0 {
        return;
    }
    for j in by0..by1 {
        let sy = j as f64 + 0.5;
        for i in bx0..bx1 {
            let sx = i as f64 + 0.5;
            let (u, v) = inv.apply(sx, sy);
            let cov = sample_mask(mask, u, v);
            if cov <= 0.0 {
                continue;
            }
            let a = cov * alpha;
            let oi = (j as usize * mw + i as usize) * 3;
            let inv_a = 1.0 - a.min(1.0);
            for c in 0..3 {
                main[oi + c] = (color[c] as f64 * a + main[oi + c] as f64 * inv_a)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn draw_glyph_rgb(
    main: &mut [u8],
    mw: usize,
    mh: usize,
    mask: &GlyphMask,
    r: f64,
    pen_x: f64,
    pen_y: f64,
    m: Affine,
    color: [u8; 3],
    alpha: f64,
    glow: Option<(&GlyphMask, f64, f64, f64)>,
) {
    if let Some((gmask, gop, dx, dy)) = glow {
        let mg = Affine {
            e: m.e + dx,
            f: m.f + dy,
            ..m
        };
        composite_mask(
            main,
            mw,
            mh,
            gmask,
            r,
            pen_x,
            pen_y,
            mg,
            [0, 0, 0],
            gop * alpha,
        );
    }
    composite_mask(main, mw, mh, mask, r, pen_x, pen_y, m, color, alpha);
}

fn fade_alpha_local(layer: &Node, t_sec: f64) -> f64 {
    let mut alpha = 1.0;
    if let Some(fade) = effect(layer, "fade") {
        let in_time = fade
            .kids
            .iter()
            .find(|n| n.tag == "property" && n.attrs.get("name").is_some_and(|v| v == "inTime"))
            .and_then(|n| n.attrs.get("value"))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let out_time = fade
            .kids
            .iter()
            .find(|n| n.tag == "property" && n.attrs.get("name").is_some_and(|v| v == "outTime"))
            .and_then(|n| n.attrs.get("value"))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let dur = (end_ms(layer) - start_ms(layer)) / 1000.0;
        if in_time > 0.0 && t_sec < in_time {
            alpha *= clamp01(t_sec / in_time);
        }
        if out_time > 0.0 && t_sec > dur - out_time {
            alpha *= clamp01((dur - t_sec) / out_time);
        }
    }
    alpha
}

fn draw_scan_lines(r: &mut Renderer, t_ms: f64) {
    let w = r.w;
    let h = r.h;
    let k = r.k;
    let tt = t_ms / 1000.0;
    for i in 0..2 {
        let y_scene =
            SCENE_H * (0.5 + 0.42 * (tt * (0.11 + i as f64 * 0.05) + i as f64 * 1.7).sin());
        let y = y_scene * k;
        let fade = if t_ms > 27000.0 { 0.55 } else { 1.0 };
        let a0 = (0.06 + 0.055 * (tt * 1.7 + i as f64).sin().abs()) * fade;
        let half = (k * 0.9).max(0.5);
        let y0 = ((y - half).floor().max(0.0)) as usize;
        let y1 = ((y + half).ceil() as usize).min(h.saturating_sub(1));
        for py in y0..=y1 {
            let dy = (py as f64 + 0.5 - y).abs();
            let a = clamp01(1.0 - dy / (half + 0.5)) * a0;
            if a <= 0.0 {
                continue;
            }
            let row = py * w;
            for px in 0..w {
                let o = (row + px) * 3;
                for c in 0..3 {
                    let d = r.main[o + c] as f64 / 255.0;
                    let out = 1.0 - (1.0 - a) * (1.0 - d);
                    r.main[o + c] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

fn draw_watermark(r: &mut Renderer, layer: &Node, t_ms: f64) {
    if !active(layer, t_ms) || t_ms >= 27283.0 {
        return;
    }
    let content = "- 9:16 your photo -\ndikssajah".to_string();
    if content.trim().is_empty() {
        return;
    }
    let p = elapsed_sec(layer, t_ms);
    let loc = transform(layer, "location", p, &[540.0, 960.0, 0.0]);
    let scale = transform(layer, "scale", p, &[1.0, 1.0]);
    let sx = scale.first().copied().unwrap_or(1.0);
    let sy = scale.get(1).copied().unwrap_or(sx);
    let px = attr_f64(layer, "size") * TEXT_UNIT * 0.95;
    let font = &r.font;
    let upm = font_upm(font);
    let ascent = font.ascent_unscaled() as f64 * px / upm;
    let descent = font.descent_unscaled().abs() as f64 * px / upm;
    let baseline = (ascent - descent) * 0.5;
    let advance = (ascent + descent) * 1.0;
    let lines: Vec<Vec<char>> = content
        .split('\n')
        .map(|l| l.trim_end_matches('\r').chars().collect())
        .collect();
    let world_x = loc.first().copied().unwrap_or(540.0);
    let world_y = loc.get(1).copied().unwrap_or(960.0) - 10.0;
    let m = Affine::mul(
        Affine::scale(r.k, r.k),
        Affine::mul(Affine::translate(world_x, world_y), Affine::scale(sx, sy)),
    );
    let alpha = layer_opacity(layer, p);
    let glur = 36.0 * sx * r.k * 0.3;
    let gkey_base: u32 = (glur * 0.5 * 4.0).round().max(0.0) as u32;
    for (row, chars) in lines.iter().enumerate() {
        let widths: Vec<f64> = chars.iter().map(|c| advance_px(font, *c, px)).collect();
        let width = widths.iter().sum::<f64>();
        let mut x = -width * 0.5;
        let y = baseline + (row as f64 - (lines.len() as f64 - 1.0) * 0.5) * advance;
        for (i, ch) in chars.iter().enumerate() {
            if !ch.is_whitespace() {
                let screen = px * sx * r.k;
                if screen > 0.5 {
                    let target = screen.max(16.0);
                    let mut sprite = 16u32;
                    while (sprite as f64) < target && sprite < 2048 {
                        sprite <<= 1;
                    }
                    let key = GlyphKey {
                        ch: *ch,
                        size: sprite,
                    };
                    if !r.glyphs.contains_key(&key) {
                        let mask = build_glyph_mask(font, *ch, sprite);
                        let pixels = (mask.w * mask.h) as usize;
                        if r.glyph_pixels > 60_000_000 {
                            r.glyphs.clear();
                            r.glow_pixels = 0;
                        }
                        r.glyph_pixels += pixels;
                        r.glyphs.insert(key, mask);
                    }
                    let gk = (key, gkey_base);
                    if !r.glows.contains_key(&gk)
                        && let Some(mask) = r.glyphs.get(&key)
                    {
                        let gm = build_glow_mask(mask, gkey_base as f32 / 4.0);
                        let pixels = (gm.w * gm.h) as usize;
                        if r.glow_pixels > 80_000_000 {
                            r.glows.clear();
                            r.glow_pixels = 0;
                        }
                        r.glow_pixels += pixels;
                        r.glows.insert(gk, gm);
                    }
                    if let Some(mask) = r.glyphs.get(&key) {
                        let ratio = px / sprite as f64;
                        let glow_ref = r.glows.get(&gk).map(|g| (g, 0.9, 3.0 * r.k, 5.0 * r.k));
                        draw_glyph_rgb(
                            &mut r.main,
                            r.w,
                            r.h,
                            mask,
                            ratio,
                            x,
                            y,
                            m,
                            [255, 255, 255],
                            alpha,
                            glow_ref,
                        );
                    }
                }
            }
            x += widths[i];
        }
    }
}

fn draw_poem(r: &mut Renderer, embed: &Node, t_ms: f64) {
    if !active(embed, t_ms) {
        return;
    }
    let emb_ms = t_ms - start_ms(embed);
    let emb_loc = transform(embed, "location", 0.0, &[540.0, 960.0, 0.0]);
    let off_y = emb_loc.get(1).copied().unwrap_or(960.0) - SCENE_H * 0.5;
    let Some(inner) = child(embed, "scene") else {
        return;
    };
    for layer in inner.kids.iter().filter(|n| n.tag == "text") {
        if emb_ms < start_ms(layer) || emb_ms >= end_ms(layer) {
            continue;
        }
        let t_real = (emb_ms - start_ms(layer)) / 1000.0;
        let dur = (end_ms(layer) - start_ms(layer)).max(1.0);
        let p = ((emb_ms - start_ms(layer)) / dur).clamp(0.0, 1.0);
        let loc = transform(layer, "location", p, &[540.0, 960.0, 0.0]);
        let scale = transform(layer, "scale", p, &[1.0, 1.0]);
        let rot = transform(layer, "rotation", p, &[0.0]);
        let rot = rot.first().copied().unwrap_or(0.0);
        let sx = scale.first().copied().unwrap_or(1.0);
        let sy = scale.get(1).copied().unwrap_or(sx);
        let alpha = layer_opacity(layer, p) * fade_alpha_local(layer, t_real);
        if alpha <= 0.001 {
            continue;
        }
        let content = child(layer, "content")
            .map(|n| n.text.clone())
            .unwrap_or_default();
        if content.trim().is_empty() {
            continue;
        }
        let px = attr_f64(layer, "size") * TEXT_UNIT;
        let spacing = effect(layer, "textspacing");
        let tracking = prop(spacing, "letterspacing", p, 0.0) * px;
        let line_space = prop(spacing, "linespacing", p, 1.0);
        let font = &r.font;
        let upm = font_upm(font);
        let ascent = font.ascent_unscaled() as f64 * px / upm;
        let descent = font.descent_unscaled().abs() as f64 * px / upm;
        let baseline = (ascent - descent) * 0.5;
        let advance = (ascent + descent) * line_space;
        let lines: Vec<Vec<char>> = content
            .split('\n')
            .map(|l| l.trim_end_matches('\r').chars().collect())
            .collect();
        let total: usize = lines.iter().map(Vec::len).sum();
        let reveal = effect(layer, "texttransform");
        let edge = if let Some(rev) = reveal {
            let end_val = prop(Some(rev), "end", p, 1.0);
            end_val.clamp(0.0, 1.0) * (total as f64 + 0.5)
        } else {
            f64::INFINITY
        };
        let align = layer
            .attrs
            .get("align")
            .map(String::as_str)
            .unwrap_or("center");
        let shadow_size = child(layer, "shadow")
            .and_then(|s| child(s, "size"))
            .and_then(|n| n.attrs.get("value"))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let shadow_opacity = child(layer, "shadow")
            .and_then(|s| child(s, "opacity"))
            .and_then(|n| n.attrs.get("value"))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let glow = if shadow_size > 0.0 {
            Some((shadow_size * sx * r.k * 0.3, shadow_opacity))
        } else {
            None
        };
        let world_x = 44.0;
        let world_y = loc.get(1).copied().unwrap_or(960.0) + off_y;
        let m = Affine::mul(
            Affine::scale(r.k, r.k),
            Affine::mul(
                Affine::translate(world_x, world_y),
                Affine::mul(Affine::rotate(rot.to_radians()), Affine::scale(sx, sy)),
            ),
        );
        let unit = sx.abs() * r.k;
        let mut idx = 0usize;
        for (row, chars) in lines.iter().enumerate() {
            let widths: Vec<f64> = chars.iter().map(|c| advance_px(font, *c, px)).collect();
            let width = widths.iter().fold(-tracking, |a, w| a + *w + tracking);
            let mut x = match align {
                "left" => 0.0,
                "right" => -width,
                _ => -width * 0.5,
            };
            let y = baseline + (row as f64 - (lines.len() as f64 - 1.0) * 0.5) * advance;
            for (i, ch) in chars.iter().enumerate() {
                let shown = clamp01(edge - idx as f64);
                idx += 1;
                if shown > 0.0 && !ch.is_whitespace() {
                    let a = alpha * shown * shown * (3.0 - 2.0 * shown);
                    let screen = px * unit.abs();
                    if screen > 0.5 {
                        let target = screen.max(16.0);
                        let mut sprite = 16u32;
                        while (sprite as f64) < target && sprite < 2048 {
                            sprite <<= 1;
                        }
                        let key = GlyphKey {
                            ch: *ch,
                            size: sprite,
                        };
                        if !r.glyphs.contains_key(&key) {
                            let mask = build_glyph_mask(font, *ch, sprite);
                            let pixels = (mask.w * mask.h) as usize;
                            if r.glyph_pixels > 60_000_000 {
                                r.glyphs.clear();
                                r.glow_pixels = 0;
                            }
                            r.glyph_pixels += pixels;
                            r.glyphs.insert(key, mask);
                        }
                        let glow_key = glow.map(|(blur, _)| {
                            let sigma = (blur * 0.5).max(0.0);
                            (key, (sigma * 4.0).round() as u32)
                        });
                        if let Some(gk) = glow_key
                            && !r.glows.contains_key(&gk)
                            && let Some(mask) = r.glyphs.get(&key)
                        {
                            let gm = build_glow_mask(mask, gk.1 as f32 / 4.0);
                            let pixels = (gm.w * gm.h) as usize;
                            if r.glow_pixels > 80_000_000 {
                                r.glows.clear();
                                r.glow_pixels = 0;
                            }
                            r.glow_pixels += pixels;
                            r.glows.insert(gk, gm);
                        }
                        if let Some(mask) = r.glyphs.get(&key) {
                            let ratio = px / sprite as f64;
                            let glow_ref = glow_key.and_then(|gk| {
                                r.glows.get(&gk).map(|g| {
                                    (g, glow.map(|x| x.1).unwrap_or(0.0), 2.0 * r.k, 3.0 * r.k)
                                })
                            });
                            draw_glyph_rgb(
                                &mut r.main,
                                r.w,
                                r.h,
                                mask,
                                ratio,
                                x,
                                y,
                                m,
                                [255, 255, 255],
                                a,
                                glow_ref,
                            );
                        }
                    }
                }
                x += widths[i] + tracking;
            }
        }
    }
}

fn draw_frame(r: &mut Renderer, t_ms: f64) -> Result<(), String> {
    r.main.fill(0);
    let scene = Arc::clone(&r.scene);
    for layer in scene.children.iter() {
        if !active(layer, t_ms) {
            continue;
        }
        match layer.tag.as_str() {
            "shape" => {
                let fill_type = layer
                    .attrs
                    .get("fillType")
                    .map(String::as_str)
                    .unwrap_or("");
                if fill_type == "media" {
                    if layer.attrs.contains_key("fillVideo") {
                        draw_scan_lines(r, t_ms);
                    } else if photo_index(layer).is_some() {
                        draw_photo(r, layer, t_ms)?;
                    }
                } else if fill_type == "color" || fill_type == "gradient" {
                    if fill_type == "color" && !layer.attrs.contains_key("s") {
                        continue;
                    }
                    let id = layer.attrs.get("id").map(String::as_str).unwrap_or("");
                    let has_lift = effect(layer, "lift").is_some();
                    if id == "9971397255034" || id == "9971397255032" {
                        continue;
                    }
                    if id == "9971397255031" {
                        draw_scatter(r, layer, t_ms);
                    } else if id == "9971397255029" {
                        draw_orb(r, layer, t_ms)?;
                    } else if id == "9971397255026" {
                    } else if has_lift {
                        draw_adjustment(r, layer, t_ms)?;
                    } else if fill_type == "color" {
                        draw_color_rect(r, layer, t_ms)?;
                    }
                }
            }
            "embedScene" => {
                draw_poem(r, layer, t_ms);
            }
            "text" => {
                draw_watermark(r, layer, t_ms);
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const P1: &[u8] = include_bytes!("../../assets/image/foto.jpeg");
    const P2: &[u8] = include_bytes!("../../assets/image/foto2.jpeg");
    const P3: &[u8] = include_bytes!("../../assets/image/foto3.jpeg");

    #[test]
    fn frames_render() {
        for t in [200.0, 1500.0, 8000.0, 18000.0, 23000.0, 28500.0] {
            let rgba = render_jj_rgba(&[P1, P2, P3], 180, t).unwrap();
            assert_eq!(rgba.len(), 180 * 320 * 4);
            let first = &rgba[0..3];
            assert!(
                rgba.chunks_exact(4).any(|px| &px[0..3] != first),
                "frame {t} kosong"
            );
        }
    }
}
