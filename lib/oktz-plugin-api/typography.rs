#![allow(clippy::chunks_exact_to_as_chunks, clippy::needless_range_loop)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use std::sync::{Arc, Mutex};

use ab_glyph::{Font, FontArc, OutlineCurve, PxScale, ScaleFont, point};
use image::RgbaImage;
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, Mask, PathBuilder, Pixmap, PixmapPaint, Rect,
    Transform,
};

const SCENE: f64 = 1080.0;
const CENTER: f64 = SCENE / 2.0;
const CAMERA: f64 = CENTER / 0.577_350_269_189_625_8;
const TEXT_UNIT: f64 = 3.09;
const DEPTH_BLUR: f64 = 80.0;
const FLASH_BLUR: f64 = 55.0;
const FLIP_CAMERA: f64 = 2200.0;
const CARD_PX: usize = 900;
const REVEAL_OVERLAP: f64 = 5.0;

const TYPO_XML: &[u8] = include_bytes!("../../assets/typography/TYPO.xml");
const PAPER_JPG: &[u8] = include_bytes!("../../assets/typography/paper.jpg");
const AUDIO_M4A: &[u8] = include_bytes!("../../assets/typography/audio.m4a");
const FONT_SERIF: &[u8] = include_bytes!("../../assets/typography/times-new-roman.ttf");
const FONT_ITALIC: &[u8] = include_bytes!("../../assets/typography/times-new-roman-italic.ttf");
const FONT_HEADING: &[u8] = include_bytes!("../../assets/typography/heading-now-16-bold.ttf");

static QUEUE_LOCK: Mutex<()> = Mutex::new(());
static QUEUE_PENDING: AtomicUsize = AtomicUsize::new(0);
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn typography_queue_length() -> usize {
    QUEUE_PENDING.load(Ordering::Relaxed)
}

pub(crate) fn serialized<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    QUEUE_PENDING.fetch_add(1, Ordering::Relaxed);
    let result = {
        let _serial = QUEUE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        f()
    };
    QUEUE_PENDING.fetch_sub(1, Ordering::Relaxed);
    oktz_core::purge_memory();
    result
}

#[derive(Clone, Copy, Debug)]
pub struct TypographyOptions {
    pub size: u32,
    pub fps: u32,
}

impl Default for TypographyOptions {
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
    total_time: f64,
    bgcolor: [u8; 4],
}

struct Fonts {
    serif: FontArc,
    italic: FontArc,
    heading: FontArc,
}

struct CardTex {
    raw: Vec<u8>,
}

#[derive(Clone, Copy)]
struct World {
    x: f64,
    y: f64,
    z: f64,
    rot: f64,
    sx: f64,
    sy: f64,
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    font: u8,
    ch: char,
    size: u32,
}

struct GlyphMask {
    w: u32,
    h: u32,
    ox: f64,
    oy: f64,
    data: Vec<u8>,
}

struct Renderer {
    scene: Arc<Scene>,
    paper: Pixmap,
    fonts: Fonts,
    main: Pixmap,
    cards: HashMap<String, CardTex>,
    photo: Pixmap,
    glyphs: HashMap<GlyphKey, GlyphMask>,
    glyph_pixels: usize,
    size: u32,
    k: f64,
    duration_ms: f64,
}

pub struct TypographyRenderer {
    inner: Renderer,
}

impl TypographyRenderer {
    pub fn duration_ms(&self) -> f64 {
        self.inner.duration_ms
    }

    pub fn draw(&mut self, t_ms: f64) -> Result<(), String> {
        draw_frame(&mut self.inner, t_ms)
    }

    pub fn rgba(&self) -> &[u8] {
        self.inner.main.data()
    }
}

pub fn create_typography_renderer(photo: &[u8], size: u32) -> Result<TypographyRenderer, String> {
    if size == 0 || size > 2160 {
        return Err("ukuran video tidak didukung".to_string());
    }
    let scene = Arc::new(parse_scene(
        std::str::from_utf8(TYPO_XML).map_err(|e| e.to_string())?,
    )?);
    let duration_ms = scene.total_time;
    let paper = paper_pixmap()?;
    let fonts = Fonts {
        serif: FontArc::try_from_slice(FONT_SERIF).map_err(|e| e.to_string())?,
        italic: FontArc::try_from_slice(FONT_ITALIC).map_err(|e| e.to_string())?,
        heading: FontArc::try_from_slice(FONT_HEADING).map_err(|e| e.to_string())?,
    };
    let photo = image::load_from_memory(photo)
        .map_err(|e| format!("foto tidak bisa dibaca: {e}"))?
        .to_rgba8();
    let photo = rgba_to_pixmap(&photo)?;
    let mut renderer = Renderer {
        scene,
        paper,
        fonts,
        main: Pixmap::new(size, size).ok_or_else(|| "gagal membuat kanvas".to_string())?,
        cards: HashMap::new(),
        photo,
        glyphs: HashMap::new(),
        glyph_pixels: 0,
        size,
        k: size as f64 / SCENE,
        duration_ms,
    };
    renderer.main.fill(Color::from_rgba8(255, 255, 255, 255));
    Ok(TypographyRenderer { inner: renderer })
}

pub fn render_typography_rgba(photo: &[u8], size: u32, t_ms: f64) -> Result<Vec<u8>, String> {
    let mut r = create_typography_renderer(photo, size)?;
    r.draw(t_ms)?;
    Ok(r.rgba().to_vec())
}

pub fn render_typography(photo: &[u8], opts: TypographyOptions) -> Result<Vec<u8>, String> {
    serialized(|| render_typography_inner(photo, opts))
}

fn render_typography_inner(photo: &[u8], opts: TypographyOptions) -> Result<Vec<u8>, String> {
    let mut renderer = create_typography_renderer(photo, opts.size)?;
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
    let audio_path = dir.join(format!("oktz-typo-{pid}-{seq}-{stamp}.m4a"));
    let out_path: PathBuf = dir.join(format!("oktz-typo-{pid}-{seq}-{stamp}.mp4"));
    std::fs::write(&audio_path, AUDIO_M4A).map_err(|e| format!("gagal menulis audio: {e}"))?;

    let out_arg = out_path.to_string_lossy().to_string();
    let audio_arg = audio_path.to_string_lossy().to_string();
    let size_arg = format!("{}x{}", opts.size, opts.size);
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
            "copy",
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
        if let Err(e) = stdin.write_all(renderer.rgba()) {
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

fn parse_scene(source: &str) -> Result<Scene, String> {
    let root = parse_xml(source);
    let scene = root
        .kids
        .into_iter()
        .find(|n| n.tag == "scene")
        .ok_or_else(|| "scene tidak ditemukan".to_string())?;
    let total_time = scene
        .attrs
        .get("totalTime")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    let bgcolor = parse_color(scene.attrs.get("bgcolor").map(String::as_str));
    let children = scene.kids;
    let mut by_id = HashMap::new();
    for (i, n) in children.iter().enumerate() {
        if let Some(id) = n.attrs.get("id") {
            by_id.insert(id.clone(), i);
        }
    }
    Ok(Scene {
        children,
        by_id,
        total_time,
        bgcolor,
    })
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
                let val = raw[vs..i].replace("&amp;", "&");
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

#[derive(Clone)]
struct Keyframe {
    t: f64,
    v: Vec<f64>,
    ease: Option<[f64; 4]>,
}

fn parse_ease(e: &str) -> Option<[f64; 4]> {
    if !e.starts_with("cubicBezier") {
        return None;
    }
    let vals: Vec<f64> = e
        .split_whitespace()
        .skip(1)
        .take(4)
        .filter_map(|s| s.parse::<f64>().ok())
        .collect();
    if vals.len() == 4 {
        Some([vals[0], vals[1], vals[2], vals[3]])
    } else {
        None
    }
}

fn value(node: Option<&Node>, p: f64, fallback: &[f64]) -> Vec<f64> {
    let Some(node) = node else {
        return fallback.to_vec();
    };
    if let Some(v) = node.attrs.get("value") {
        return nums(v);
    }
    let mut keys: Vec<Keyframe> = node
        .kids
        .iter()
        .filter(|n| n.tag == "kf")
        .map(|n| Keyframe {
            t: attr_f64(n, "t"),
            v: nums(n.attrs.get("v").map(String::as_str).unwrap_or("")),
            ease: n.attrs.get("e").and_then(|e| parse_ease(e)),
        })
        .collect();
    keys.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    if keys.is_empty() {
        return fallback.to_vec();
    }
    if p <= keys[0].t {
        return keys[0].v.clone();
    }
    for i in 1..keys.len() {
        let a = &keys[i - 1];
        let b = &keys[i];
        if p > b.t {
            continue;
        }
        let denom = if (b.t - a.t) == 0.0 { 1.0 } else { b.t - a.t };
        let mut q = (p - a.t) / denom;
        if let Some([x1, y1, x2, y2]) = b.ease {
            q = bezier(x1, y1, x2, y2, q);
        }
        let mut out = Vec::with_capacity(a.v.len().max(b.v.len()));
        for j in 0..a.v.len() {
            let v = a.v[j];
            let bv = b.v.get(j).copied().unwrap_or(v);
            out.push(v + (bv - v) * q);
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

fn prop(node: Option<&Node>, name: &str, p: f64, fallback: f64) -> f64 {
    value(prop_node(node, name), p, &[fallback])
        .first()
        .copied()
        .unwrap_or(fallback)
}

fn transform(layer: &Node, name: &str, p: f64, fallback: &[f64]) -> Vec<f64> {
    let node = child(layer, "transform").and_then(|t| child(t, name));
    value(node, p, fallback)
}

fn progress(layer: &Node, t: f64) -> f64 {
    let start = attr_f64(layer, "startTime");
    let end = attr_f64(layer, "endTime");
    let denom = if (end - start) == 0.0 {
        1.0
    } else {
        end - start
    };
    (t - start) / denom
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

fn world_of(layer: &Node, t: f64, scene: &Scene) -> World {
    let p = progress(layer, t);
    let loc = transform(layer, "location", p, &[0.0, 0.0, 0.0]);
    let rot = transform(layer, "rotation", p, &[0.0]);
    let scale = transform(layer, "scale", p, &[1.0, 1.0]);
    let x = loc.first().copied().unwrap_or(0.0);
    let y = loc.get(1).copied().unwrap_or(0.0);
    let z = loc.get(2).copied().unwrap_or(0.0);
    let rot = rot.first().copied().unwrap_or(0.0);
    let sx = scale.first().copied().unwrap_or(1.0);
    let sy = scale.get(1).copied().unwrap_or(sx);
    let parent = layer
        .attrs
        .get("parent")
        .and_then(|id| scene.by_id.get(id))
        .map(|&idx| &scene.children[idx]);
    let Some(parent) = parent else {
        return World {
            x,
            y,
            z,
            rot,
            sx,
            sy,
        };
    };
    let up = world_of(parent, t, scene);
    let a = up.rot.to_radians();
    let lx = x * up.sx;
    let ly = y * up.sy;
    World {
        x: up.x + lx * a.cos() - ly * a.sin(),
        y: up.y + lx * a.sin() + ly * a.cos(),
        z: up.z + z,
        rot: up.rot + rot,
        sx: up.sx * sx,
        sy: up.sy * sy,
    }
}

fn draw_frame(r: &mut Renderer, t: f64) -> Result<(), String> {
    let scene = Arc::clone(&r.scene);
    fill_rgba(&mut r.main, scene.bgcolor);
    let mut items: Vec<(usize, &Node, World)> = Vec::new();
    for (idx, layer) in scene.children.iter().enumerate() {
        if !matches!(layer.tag.as_str(), "text" | "shape" | "embedScene") {
            continue;
        }
        let start = attr_f64(layer, "startTime");
        let end = attr_f64(layer, "endTime");
        if t >= start && t < end {
            let world = world_of(layer, t, &scene);
            items.push((idx, layer, world));
        }
    }
    items.sort_by(|a, b| {
        b.2.z
            .partial_cmp(&a.2.z)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.0.cmp(&b.0))
    });
    for (_, layer, world) in items {
        let distance = CAMERA + world.z;
        if distance < 1.0 {
            continue;
        }
        let f = CAMERA / distance;
        let p = progress(layer, t);
        match layer.tag.as_str() {
            "embedScene" => draw_card(r, layer, t, p, world, f)?,
            "shape" => adjust(r, layer, p),
            "text" => {
                let alpha = transform(layer, "opacity", p, &[1.0])
                    .first()
                    .copied()
                    .unwrap_or(1.0);
                if alpha <= 0.0 {
                    continue;
                }
                let tx = CENTER + (world.x - CENTER) * f;
                let ty = CENTER + (world.y - CENTER) * f;
                let m = Affine::mul(
                    Affine::scale(r.k, r.k),
                    Affine::mul(
                        Affine::translate(tx, ty),
                        Affine::mul(
                            Affine::rotate(world.rot.to_radians()),
                            Affine::scale(world.sx * f, world.sy * f),
                        ),
                    ),
                );
                let unit = world.sx * f * r.k;
                draw_text(r, layer, p, unit, m, alpha)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn fill_rgba(pix: &mut Pixmap, color: [u8; 4]) {
    let data = pix.data_mut();
    for px in data.chunks_exact_mut(4) {
        px[0] = color[0];
        px[1] = color[1];
        px[2] = color[2];
        px[3] = 255;
    }
}

fn adjust(r: &mut Renderer, layer: &Node, p: f64) {
    let glow = effect(layer, "softglow");
    let blur = prop(effect(layer, "gaussianblur"), "strength", p, 0.0);
    let sigma =
        blur * if glow.is_some() {
            FLASH_BLUR
        } else {
            DEPTH_BLUR
        } * r.k;
    if sigma > 0.4 {
        apply_blur(&mut r.main, sigma as f32);
    }
    let Some(glow) = glow else {
        return;
    };
    let amount = clamp01(prop(Some(glow), "brightness", p, 0.0) / 2.0);
    if amount <= 0.01 {
        return;
    }
    let a1 = clamp01(amount.powf(0.6) * 1.2);
    let data = r.main.data_mut();
    for _ in 0..2 {
        for px in data.chunks_exact_mut(4) {
            for c in 0..3 {
                let v = px[c] as f64 / 255.0;
                let scr = 2.0 * v - v * v;
                let out = a1 * scr + (1.0 - a1) * v;
                px[c] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    let b = clamp01(amount * 0.2 + amount * amount * amount * 0.75);
    let white = [255.0, 252.0, 253.0];
    for px in data.chunks_exact_mut(4) {
        for c in 0..3 {
            let v = px[c] as f64;
            px[c] = (b * white[c] + (1.0 - b) * v).round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn box_blur_h(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let size = (2 * radius + 1) as f32;
    let inv = 1.0 / size;
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out = &mut dst[y * w..(y + 1) * w];
        let mut sum = 0.0f32;
        for &v in row.iter().take(radius.min(w.saturating_sub(1)) + 1) {
            sum += v;
        }
        for x in 0..w {
            out[x] = sum * inv;
            if x >= radius {
                sum -= row[x - radius];
            }
            let add = x + radius + 1;
            if add < w {
                sum += row[add];
            }
        }
    }
}

fn box_blur_v(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let inv = 1.0 / (2 * radius + 1) as f32;
    let mut sums = vec![0.0f32; w];
    let last = radius.min(h.saturating_sub(1));
    for y in 0..=last {
        let row = &src[y * w..(y + 1) * w];
        for (s, v) in sums.iter_mut().zip(row.iter()) {
            *s += *v;
        }
    }
    for y in 0..h {
        let out = &mut dst[y * w..(y + 1) * w];
        for (o, s) in out.iter_mut().zip(sums.iter()) {
            *o = *s * inv;
        }
        if y >= radius {
            let rem = &src[(y - radius) * w..(y - radius + 1) * w];
            for (s, v) in sums.iter_mut().zip(rem.iter()) {
                *s -= *v;
            }
        }
        let add = y + radius + 1;
        if add < h {
            let row = &src[add * w..(add + 1) * w];
            for (s, v) in sums.iter_mut().zip(row.iter()) {
                *s += *v;
            }
        }
    }
}

fn box_blur_rgba_h(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let inv = 1.0 / (2 * radius + 1) as f32;
    for y in 0..h {
        let row = &src[y * w * 4..(y + 1) * w * 4];
        let out = &mut dst[y * w * 4..(y + 1) * w * 4];
        let mut s0 = 0.0f32;
        let mut s1 = 0.0f32;
        let mut s2 = 0.0f32;
        let mut s3 = 0.0f32;
        let last = radius.min(w.saturating_sub(1));
        for k in 0..=last {
            let i = k * 4;
            s0 += row[i];
            s1 += row[i + 1];
            s2 += row[i + 2];
            s3 += row[i + 3];
        }
        for x in 0..w {
            let o = x * 4;
            out[o] = s0 * inv;
            out[o + 1] = s1 * inv;
            out[o + 2] = s2 * inv;
            out[o + 3] = s3 * inv;
            if x >= radius {
                let i = (x - radius) * 4;
                s0 -= row[i];
                s1 -= row[i + 1];
                s2 -= row[i + 2];
                s3 -= row[i + 3];
            }
            let add = x + radius + 1;
            if add < w {
                let i = add * 4;
                s0 += row[i];
                s1 += row[i + 1];
                s2 += row[i + 2];
                s3 += row[i + 3];
            }
        }
    }
}

fn box_blur_rgba_v(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let inv = 1.0 / (2 * radius + 1) as f32;
    let stride = w * 4;
    let mut sums = vec![0.0f32; stride];
    let last = radius.min(h.saturating_sub(1));
    for y in 0..=last {
        let row = &src[y * stride..(y + 1) * stride];
        for (s, v) in sums.iter_mut().zip(row.iter()) {
            *s += *v;
        }
    }
    for y in 0..h {
        let out = &mut dst[y * stride..(y + 1) * stride];
        for (o, s) in out.iter_mut().zip(sums.iter()) {
            *o = *s * inv;
        }
        if y >= radius {
            let rem = &src[(y - radius) * stride..(y - radius + 1) * stride];
            for (s, v) in sums.iter_mut().zip(rem.iter()) {
                *s -= *v;
            }
        }
        let add = y + radius + 1;
        if add < h {
            let row = &src[add * stride..(add + 1) * stride];
            for (s, v) in sums.iter_mut().zip(row.iter()) {
                *s += *v;
            }
        }
    }
}

fn blur_radius(sigma: f32) -> usize {
    let box_size = ((sigma as f64) * 3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0 + 0.5)
        .floor()
        .max(1.0) as usize;
    (box_size / 2).max(1)
}

fn blur_plane(plane: &mut [f32], w: usize, h: usize, sigma: f32) {
    if sigma <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let radius = blur_radius(sigma);
    let mut scratch = vec![0.0f32; w * h];
    for _ in 0..3 {
        box_blur_h(plane, &mut scratch, w, h, radius);
        box_blur_v(&scratch, plane, w, h, radius);
    }
}

fn apply_blur(pix: &mut Pixmap, sigma: f32) {
    let w = pix.width() as usize;
    let h = pix.height() as usize;
    let pad = (sigma * 3.0).ceil() as usize + 1;
    let pw = w + pad * 2;
    let ph = h + pad * 2;
    let n = pw * ph * 4;
    let mut buf = vec![0.0f32; n];
    {
        let src = pix.data();
        for y in 0..h {
            for x in 0..w {
                let si = (y * w + x) * 4;
                let di = ((y + pad) * pw + (x + pad)) * 4;
                buf[di] = src[si] as f32;
                buf[di + 1] = src[si + 1] as f32;
                buf[di + 2] = src[si + 2] as f32;
                buf[di + 3] = 255.0;
            }
        }
    }
    let radius = blur_radius(sigma);
    let mut scratch = vec![0.0f32; n];
    for _ in 0..3 {
        box_blur_rgba_h(&buf, &mut scratch, pw, ph, radius);
        box_blur_rgba_v(&scratch, &mut buf, pw, ph, radius);
    }
    let dst = pix.data_mut();
    for y in 0..h {
        for x in 0..w {
            let di = ((y + pad) * pw + (x + pad)) * 4;
            let a = clamp01(buf[di + 3] as f64 / 255.0);
            let inv = 1.0 - a;
            let oi = (y * w + x) * 4;
            for c in 0..3 {
                dst[oi + c] = (buf[di + c] as f64 + dst[oi + c] as f64 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
            dst[oi + 3] = 255;
        }
    }
}

fn blend_over(dst: &mut [u8], r: f64, g: f64, b: f64, a: f64) {
    if a <= 0.0 {
        return;
    }
    let a = clamp01(a);
    let inv = 1.0 - a;
    dst[0] = (r * a + dst[0] as f64 * inv).round().clamp(0.0, 255.0) as u8;
    dst[1] = (g * a + dst[1] as f64 * inv).round().clamp(0.0, 255.0) as u8;
    dst[2] = (b * a + dst[2] as f64 * inv).round().clamp(0.0, 255.0) as u8;
    dst[3] = 255;
}

#[allow(clippy::too_many_arguments)]
fn composite_plane(
    main: &mut Pixmap,
    plane: &[f32],
    pw: usize,
    ph: usize,
    dest_x: i32,
    dest_y: i32,
    rgb: [f64; 3],
    strength: f64,
) {
    let mw = main.width() as i32;
    let mh = main.height() as i32;
    let data = main.data_mut();
    for j in 0..ph {
        let y = dest_y + j as i32;
        if y < 0 || y >= mh {
            continue;
        }
        for i in 0..pw {
            let x = dest_x + i as i32;
            if x < 0 || x >= mw {
                continue;
            }
            let a = clamp01(plane[j * pw + i] as f64 * strength);
            if a <= 0.0 {
                continue;
            }
            let oi = ((y as usize) * (mw as usize) + x as usize) * 4;
            blend_over(&mut data[oi..oi + 4], rgb[0], rgb[1], rgb[2], a);
        }
    }
}

fn paper_pixmap() -> Result<Pixmap, String> {
    let img = image::load_from_memory(PAPER_JPG)
        .map_err(|e| e.to_string())?
        .to_rgba8();
    rgba_to_pixmap(&img)
}

fn rgba_to_pixmap(img: &RgbaImage) -> Result<Pixmap, String> {
    let mut data = img.as_raw().clone();
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a != 255 {
            px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
            px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
            px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(
        data,
        tiny_skia::IntSize::from_wh(img.width(), img.height())
            .ok_or_else(|| "ukuran gambar tidak valid".to_string())?,
    )
    .ok_or_else(|| "gagal membuat pixmap gambar".to_string())
}

fn demultiply(pix: &Pixmap) -> Vec<u8> {
    let mut out = vec![0u8; pix.data().len()];
    for (src, dst) in pix.data().chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        let a = src[3] as u32;
        if a == 0 {
            continue;
        }
        if a == 255 {
            dst.copy_from_slice(src);
        } else {
            dst[0] = ((src[0] as u32 * 255 + a / 2) / a).min(255) as u8;
            dst[1] = ((src[1] as u32 * 255 + a / 2) / a).min(255) as u8;
            dst[2] = ((src[2] as u32 * 255 + a / 2) / a).min(255) as u8;
            dst[3] = a as u8;
        }
    }
    out
}

fn build_card(
    photo: &Pixmap,
    paper: &Pixmap,
    ratio: f64,
    mirrored: bool,
) -> Result<CardTex, String> {
    let mut canvas = Pixmap::new(CARD_PX as u32, CARD_PX as u32)
        .ok_or_else(|| "gagal membuat pixmap kartu".to_string())?;
    let paper_scale = Transform::from_scale(
        CARD_PX as f32 / paper.width() as f32,
        CARD_PX as f32 / paper.height() as f32,
    );
    canvas.draw_pixmap(
        0,
        0,
        paper.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        },
        paper_scale,
        None,
    );

    let iw = photo.width() as f64;
    let ih = photo.height() as f64;
    let side = iw.min(ih);
    let inner = CARD_PX as f64 * ratio;
    let pad = (CARD_PX as f64 - inner) / 2.0;
    let x0 = (iw - side) / 2.0;
    let y0 = (ih - side) / 2.0;
    let scale = inner / side;
    let (sx, tx) = if mirrored {
        (-scale, CARD_PX as f64 - pad + x0 * scale)
    } else {
        (scale, pad - x0 * scale)
    };
    let transform = Transform::from_row(
        sx as f32,
        0.0,
        0.0,
        scale as f32,
        tx as f32,
        (pad - y0 * scale) as f32,
    );
    let mask = Rect::from_xywh(pad as f32, pad as f32, inner as f32, inner as f32).and_then(|r| {
        let mut pb = PathBuilder::new();
        pb.push_rect(r);
        let path = pb.finish()?;
        let mut mask = Mask::new(CARD_PX as u32, CARD_PX as u32)?;
        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        Some(mask)
    });
    canvas.draw_pixmap(
        0,
        0,
        photo.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        },
        transform,
        mask.as_ref(),
    );
    canvas.draw_pixmap(
        0,
        0,
        paper.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            blend_mode: BlendMode::Darken,
            ..Default::default()
        },
        paper_scale,
        None,
    );
    let raw = demultiply(&canvas);
    Ok(CardTex { raw })
}

fn sample(tex: &[u8], x: f64, y: f64, out: &mut [f64; 4], has_alpha: bool) -> bool {
    let cp = CARD_PX as f64;
    let u = (x + 0.5) * cp - 0.5;
    let v = (y + 0.5) * cp - 0.5;
    let cover = if u >= 0.0 && u <= cp - 1.0 && v >= 0.0 && v <= cp - 1.0 {
        1.0
    } else {
        let c = clamp01(u + 1.0) * clamp01(cp - u) * clamp01(v + 1.0) * clamp01(cp - v);
        if c <= 0.0 {
            return false;
        }
        c
    };
    let cu = clamp(u, 0.0, cp - 1.001);
    let cv = clamp(v, 0.0, cp - 1.001);
    let x0 = cu as usize;
    let y0 = cv as usize;
    let fx = cu - x0 as f64;
    let fy = cv - y0 as f64;
    let i = (y0 * CARD_PX + x0) * 4;
    let j = i + CARD_PX * 4;
    if has_alpha {
        let w00 = (1.0 - fx) * (1.0 - fy) * tex[i + 3] as f64;
        let w10 = fx * (1.0 - fy) * tex[i + 7] as f64;
        let w01 = (1.0 - fx) * fy * tex[j + 3] as f64;
        let w11 = fx * fy * tex[j + 7] as f64;
        let a = w00 + w10 + w01 + w11;
        if a < 1.0 {
            return false;
        }
        for c in 0..3 {
            out[c] = (tex[i + c] as f64 * w00
                + tex[i + 4 + c] as f64 * w10
                + tex[j + c] as f64 * w01
                + tex[j + 4 + c] as f64 * w11)
                / a;
        }
        out[3] = cover * a / 255.0;
        return true;
    }
    for c in 0..3 {
        let top = tex[i + c] as f64 + (tex[i + 4 + c] as f64 - tex[i + c] as f64) * fx;
        let bottom = tex[j + c] as f64 + (tex[j + 4 + c] as f64 - tex[j + c] as f64) * fx;
        out[c] = top + (bottom - top) * fy;
    }
    out[3] = cover;
    true
}

fn pts(s: &str) -> Vec<[f64; 2]> {
    s.split_whitespace()
        .map(|v| {
            let mut it = v.split(',');
            let x = it.next().and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
            let y = it.next().and_then(|y| y.parse::<f64>().ok()).unwrap_or(0.0);
            [x, y]
        })
        .collect()
}

struct CurlData {
    br: [Vec<[f64; 2]>; 2],
    tl: [Vec<[f64; 2]>; 2],
    gray_out: [Vec<[f64; 2]>; 2],
    gray_in: [Vec<[f64; 2]>; 2],
    flap_top: [Vec<[f64; 2]>; 2],
    flap_side: [Vec<[f64; 2]>; 2],
    flap_length: [f64; 2],
}

fn curl_data() -> CurlData {
    CurlData {
        br: [
            pts(
                "733,88 728,160 716,225 695,280 662,333 620,385 540,478 480,552 430,615 400,665 370,708 320,727 200,733 68,733",
            ),
            pts(
                "731,80 728,175 722,285 708,345 680,398 640,440 580,515 530,578 480,645 455,685 428,710 385,722 220,731 68,733",
            ),
        ],
        tl: [
            pts(
                "68,733 70,660 78,590 95,525 125,462 165,408 215,360 280,298 340,238 395,182 440,138 505,95 600,76 733,88",
            ),
            pts(
                "68,733 68,600 72,480 82,405 108,342 140,300 170,265 205,228 245,182 290,138 345,105 425,80 560,72 731,80",
            ),
        ],
        gray_out: [
            pts("150,420 215,350 280,285 340,225 402,170"),
            pts("162,270 180,245 200,220 225,192 256,165"),
        ],
        gray_in: [
            pts("385,212 372,262 362,310 357,353 300,357 240,368 200,385"),
            pts("246,190 237,204 227,214 216,222 204,232 192,240 180,250"),
        ],
        flap_top: [
            pts("358,440 420,428 495,412 560,394 610,370 650,342 672,318"),
            pts("443,508 500,493 555,476 595,458 625,442 655,424 678,400"),
        ],
        flap_side: [
            pts("385,720 385,692 402,652 403,600 394,540 380,490 358,440"),
            pts("455,720 455,688 466,650 466,610 462,570 455,540 443,508"),
        ],
        flap_length: [175.0, 120.0],
    }
}

fn blend_pts(pair: &[Vec<[f64; 2]>; 2], w: f64) -> Vec<[f64; 2]> {
    let a = &pair[0];
    let b = &pair[1];
    a.iter()
        .zip(b.iter())
        .map(|(pa, pb)| [pb[0] + (pa[0] - pb[0]) * w, pb[1] + (pa[1] - pb[1]) * w])
        .collect()
}

fn to_card(p: [f64; 2]) -> [f64; 2] {
    [(p[0] - 200.0 / 3.0) * 1.35, (p[1] - 200.0 / 3.0) * 1.35]
}

fn spline(pb: &mut PathBuilder, points: &[[f32; 2]]) {
    for i in 0..points.len().saturating_sub(1) {
        let p0 = if i > 0 { points[i - 1] } else { points[i] };
        let p1 = points[i];
        let p2 = points[i + 1];
        let p3 = if i + 2 < points.len() {
            points[i + 2]
        } else {
            points[i + 1]
        };
        pb.cubic_to(
            p1[0] + (p2[0] - p0[0]) / 6.0,
            p1[1] + (p2[1] - p0[1]) / 6.0,
            p2[0] - (p3[0] - p1[0]) / 6.0,
            p2[1] - (p3[1] - p1[1]) / 6.0,
            p2[0],
            p2[1],
        );
    }
}

fn curl_weight(node: &Node, p: f64) -> f64 {
    let measured = [0.078f64, 0.891f64];
    let a = prop(Some(node), "progress", measured[0], 0.0);
    let b = prop(Some(node), "progress", measured[1], 0.0);
    if a == b {
        return 1.0;
    }
    clamp(
        (prop(Some(node), "progress", p, 0.0) - b) / (a - b),
        -0.1,
        1.1,
    )
}

fn to_f32_pts(pts: &[[f64; 2]]) -> Vec<[f32; 2]> {
    pts.iter().map(|p| [p[0] as f32, p[1] as f32]).collect()
}

fn over_unpremul(dst: &mut [u8], sr: f64, sg: f64, sb: f64, sa: f64) {
    if sa <= 0.0 {
        return;
    }
    let sa = clamp01(sa);
    let da = dst[3] as f64 / 255.0;
    let oa = sa + da * (1.0 - sa);
    if oa <= 0.0 {
        return;
    }
    dst[0] = ((sr * sa + dst[0] as f64 * da * (1.0 - sa)) / oa)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[1] = ((sg * sa + dst[1] as f64 * da * (1.0 - sa)) / oa)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[2] = ((sb * sa + dst[2] as f64 * da * (1.0 - sa)) / oa)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[3] = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn mask_for_path(path: &tiny_skia::Path) -> Option<Mask> {
    let mut mask = Mask::new(CARD_PX as u32, CARD_PX as u32)?;
    mask.fill_path(path, FillRule::Winding, true, Transform::identity());
    Some(mask)
}

fn sample_base_bilinear(raw: &[u8], u: f64, v: f64) -> Option<[f64; 3]> {
    if !(0.0..=CARD_PX as f64).contains(&u) || !(0.0..=CARD_PX as f64).contains(&v) {
        return None;
    }
    let x = (u - 0.5).clamp(0.0, CARD_PX as f64 - 1.001);
    let y = (v - 0.5).clamp(0.0, CARD_PX as f64 - 1.001);
    let x0 = x as usize;
    let y0 = y as usize;
    let fx = x - x0 as f64;
    let fy = y - y0 as f64;
    let i = (y0 * CARD_PX + x0) * 4;
    let j = i + CARD_PX * 4;
    let mut out = [0.0; 3];
    for c in 0..3 {
        let top = raw[i + c] as f64 + (raw[i + 4 + c] as f64 - raw[i + c] as f64) * fx;
        let bot = raw[j + c] as f64 + (raw[j + 4 + c] as f64 - raw[j + c] as f64) * fx;
        out[c] = top + (bot - top) * fy;
    }
    Some(out)
}

fn gradient_color(stops: &[(f64, [f64; 4])], t: f64) -> [f64; 4] {
    let t = clamp01(t);
    if t <= stops[0].0 {
        return stops[0].1;
    }
    for i in 1..stops.len() {
        let (p0, c0) = stops[i - 1];
        let (p1, c1) = stops[i];
        if t <= p1 {
            let w = if (p1 - p0).abs() < 1e-12 {
                0.0
            } else {
                (t - p0) / (p1 - p0)
            };
            return [
                c0[0] + (c1[0] - c0[0]) * w,
                c0[1] + (c1[1] - c0[1]) * w,
                c0[2] + (c1[2] - c0[2]) * w,
                c0[3] + (c1[3] - c0[3]) * w,
            ];
        }
    }
    stops[stops.len() - 1].1
}

fn curled_texture(base_raw: &[u8], curls: &[&Node], p: f64) -> Vec<u8> {
    let data = curl_data();
    let w1 = curl_weight(curls[0], p);
    let w2 = curl_weight(curls.get(1).copied().unwrap_or(curls[0]), p);
    let br = to_f32_pts(
        &blend_pts(&data.br, w1)
            .iter()
            .map(|p| to_card(*p))
            .collect::<Vec<_>>(),
    );
    let tl = to_f32_pts(
        &blend_pts(&data.tl, w2)
            .iter()
            .map(|p| to_card(*p))
            .collect::<Vec<_>>(),
    );
    let cp = CARD_PX as f32;

    let mut pb = PathBuilder::new();
    pb.move_to(br[0][0], br[0][1]);
    spline(&mut pb, &br);
    spline(&mut pb, &tl);
    pb.close();
    let Some(card_mask) = pb.finish().and_then(|path| mask_for_path(&path)) else {
        return vec![0; CARD_PX * CARD_PX * 4];
    };
    let n = CARD_PX * CARD_PX;
    let mut out = vec![0u8; n * 4];
    for i in 0..n {
        let c = card_mask.data()[i];
        if c == 0 {
            continue;
        }
        let o = i * 4;
        out[o] = base_raw[o];
        out[o + 1] = base_raw[o + 1];
        out[o + 2] = base_raw[o + 2];
        out[o + 3] = c;
    }

    let out_pts = to_f32_pts(
        &blend_pts(&data.gray_out, w2)
            .iter()
            .map(|p| to_card(*p))
            .collect::<Vec<_>>(),
    );
    let inner_pts = to_f32_pts(
        &blend_pts(&data.gray_in, w2)
            .iter()
            .map(|p| to_card(*p))
            .collect::<Vec<_>>(),
    );
    let mut gray_pb = PathBuilder::new();
    gray_pb.move_to(out_pts[0][0], out_pts[0][1]);
    spline(&mut gray_pb, &out_pts);
    gray_pb.line_to(inner_pts[0][0], inner_pts[0][1]);
    spline(&mut gray_pb, &inner_pts[..4.min(inner_pts.len())]);
    if inner_pts.len() > 3 {
        spline(&mut gray_pb, &inner_pts[3..]);
    }
    gray_pb.close();
    if let Some(gray_path) = gray_pb.finish()
        && let Some(gray_mask) = mask_for_path(&gray_path)
    {
        for i in 0..n {
            let g = gray_mask.data()[i];
            if g == 0 {
                continue;
            }
            let cov = g as u16 * card_mask.data()[i] as u16;
            if cov == 0 {
                continue;
            }
            let o = i * 4;
            over_unpremul(
                &mut out[o..o + 4],
                145.0,
                145.0,
                145.0,
                cov as f64 / 65025.0,
            );
        }
    }

    let top = to_f32_pts(
        &blend_pts(&data.flap_top, w1)
            .iter()
            .map(|p| to_card(*p))
            .collect::<Vec<_>>(),
    );
    let side = to_f32_pts(
        &blend_pts(&data.flap_side, w1)
            .iter()
            .map(|p| to_card(*p))
            .collect::<Vec<_>>(),
    );
    let mut flap_pb = PathBuilder::new();
    flap_pb.move_to(top[0][0], top[0][1]);
    spline(&mut flap_pb, &top);
    flap_pb.line_to(cp + 40.0, top[top.len() - 1][1]);
    flap_pb.line_to(cp + 40.0, cp + 40.0);
    flap_pb.line_to(side[0][0], side[0][1]);
    spline(&mut flap_pb, &side);
    flap_pb.close();
    let Some(flap_path) = flap_pb.finish() else {
        return out;
    };
    let Some(mut flap_mask) = mask_for_path(&flap_path) else {
        return out;
    };
    let mut minx = CARD_PX as i32;
    let mut miny = CARD_PX as i32;
    let mut maxx = 0i32;
    let mut maxy = 0i32;
    for (i, v) in flap_mask.data_mut().iter_mut().enumerate() {
        *v = ((*v as u16 * card_mask.data()[i] as u16 + 127) / 255) as u8;
        if *v > 0 {
            let x = (i % CARD_PX) as i32;
            let y = (i / CARD_PX) as i32;
            if x < minx {
                minx = x;
            }
            if y < miny {
                miny = y;
            }
            if x > maxx {
                maxx = x;
            }
            if y > maxy {
                maxy = y;
            }
        }
    }
    if maxx < minx || maxy < miny {
        return out;
    }
    for y in miny..=maxy {
        for x in minx..=maxx {
            let idx = (y as usize) * CARD_PX + x as usize;
            let cov = flap_mask.data()[idx];
            if cov == 0 {
                continue;
            }
            let o = idx * 4;
            over_unpremul(&mut out[o..o + 4], 154.0, 154.0, 154.0, cov as f64 / 255.0);
        }
    }

    let [nx, ny] = [top[0][0] as f64, top[0][1] as f64];
    let length = (data.flap_length[1] + (data.flap_length[0] - data.flap_length[1]) * w1) * 1.35;
    let ax = top[top.len() - 1][0] as f64;
    let ay = top[top.len() - 1][1] as f64;
    let bx = side[1][0] as f64;
    let by = side[1][1] as f64;
    let len = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt();
    let mx = if len == 0.0 { 0.0 } else { (by - ay) / len };
    let my = if len == 0.0 { 0.0 } else { -(bx - ax) / len };
    let dot = ax * mx + ay * my;
    let ra = 1.0 - 2.0 * mx * mx;
    let rb = -2.0 * mx * my;
    let rd = 1.0 - 2.0 * my * my;
    let re = 2.0 * dot * mx;
    let rf = 2.0 * dot * my;
    for y in miny..=maxy {
        for x in minx..=maxx {
            let idx = (y as usize) * CARD_PX + x as usize;
            let cov = flap_mask.data()[idx];
            if cov == 0 {
                continue;
            }
            let px = x as f64 + 0.5;
            let py = y as f64 + 0.5;
            let u = ra * px + rb * py + re;
            let v = rb * px + rd * py + rf;
            let Some(rgb) = sample_base_bilinear(base_raw, u, v) else {
                continue;
            };
            let o = idx * 4;
            over_unpremul(
                &mut out[o..o + 4],
                rgb[0],
                rgb[1],
                rgb[2],
                cov as f64 / 255.0,
            );
        }
    }

    let stops = [
        (
            0.0,
            [
                205.0 * 217.0 / 255.0,
                205.0 * 217.0 / 255.0,
                205.0 * 217.0 / 255.0,
                217.0,
            ],
        ),
        (
            0.22,
            [
                255.0 * 245.0 / 255.0,
                255.0 * 245.0 / 255.0,
                255.0 * 245.0 / 255.0,
                245.0,
            ],
        ),
        (
            0.45,
            [
                135.0 * 184.0 / 255.0,
                135.0 * 184.0 / 255.0,
                135.0 * 184.0 / 255.0,
                184.0,
            ],
        ),
        (
            0.75,
            [
                92.0 * 161.0 / 255.0,
                92.0 * 161.0 / 255.0,
                92.0 * 161.0 / 255.0,
                161.0,
            ],
        ),
        (
            1.0,
            [
                135.0 * 204.0 / 255.0,
                135.0 * 204.0 / 255.0,
                135.0 * 204.0 / 255.0,
                204.0,
            ],
        ),
    ];
    let dx = 0.79 * length;
    let dy = 0.61 * length;
    let d2 = dx * dx + dy * dy;
    for y in miny..=maxy {
        for x in minx..=maxx {
            let idx = (y as usize) * CARD_PX + x as usize;
            let cov = flap_mask.data()[idx];
            if cov == 0 {
                continue;
            }
            let t = if d2 == 0.0 {
                0.0
            } else {
                ((x as f64 + 0.5 - nx) * dx + (y as f64 + 0.5 - ny) * dy) / d2
            };
            let c = gradient_color(&stops, t);
            let a = c[3] / 255.0;
            let sa = a * cov as f64 / 255.0;
            let o = idx * 4;
            if c[3] > 0.0 {
                over_unpremul(
                    &mut out[o..o + 4],
                    c[0] * 255.0 / c[3],
                    c[1] * 255.0 / c[3],
                    c[2] * 255.0 / c[3],
                    sa,
                );
            }
        }
    }
    out
}

fn solve(mut rows: Vec<[f64; 9]>) -> Option<[f64; 8]> {
    let n = rows.len();
    for c in 0..n {
        let mut best = c;
        for r in (c + 1)..n {
            if rows[r][c].abs() > rows[best][c].abs() {
                best = r;
            }
        }
        rows.swap(c, best);
        if rows[c][c].abs() < 1e-9 {
            return None;
        }
        for r in 0..n {
            if r == c {
                continue;
            }
            let f = rows[r][c] / rows[c][c];
            for k in c..=n {
                rows[r][k] -= f * rows[c][k];
            }
        }
    }
    let mut out = [0.0f64; 8];
    for (i, row) in rows.iter().enumerate() {
        out[i] = row[n] / row[i];
    }
    Some(out)
}

fn homography(from: &[[f64; 2]; 4], to: &[[f64; 2]; 4]) -> Option<[f64; 8]> {
    let mut rows = Vec::with_capacity(8);
    for i in 0..4 {
        let [x, y] = from[i];
        let [u, v] = to[i];
        rows.push([x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u]);
        rows.push([0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v]);
    }
    solve(rows)
}

fn rotate3d(p: [f64; 3], axis_deg: f64, angle_deg: f64) -> [f64; 3] {
    let axis = axis_deg.to_radians();
    let ux = axis.sin();
    let uy = axis.cos();
    let a = angle_deg.to_radians();
    let (sin, cos) = a.sin_cos();
    let [x, y, z] = p;
    let dot = (ux * x + uy * y) * (1.0 - cos);
    [
        x * cos + uy * z * sin + ux * dot,
        y * cos - ux * z * sin + uy * dot,
        z * cos + (ux * y - uy * x) * sin,
    ]
}

struct CardInfo {
    half: f64,
    ratio: f64,
    mirrored: bool,
}

fn card_of(group: &Node, t: f64) -> Option<CardInfo> {
    let inner = child(group, "scene")?;
    let local = t - attr_f64(group, "startTime");
    let shapes: Vec<&Node> = inner
        .kids
        .iter()
        .filter(|n| {
            n.tag == "shape" && local >= attr_f64(n, "startTime") && local < attr_f64(n, "endTime")
        })
        .collect();
    let is_photo = |n: &Node| {
        n.attrs
            .get("fillImage")
            .is_some_and(|s| s.starts_with("content:"))
    };
    let paper = shapes.iter().find(|n| !is_photo(n))?;
    let photo = shapes.iter().find(|n| is_photo(n))?;
    let scale_of = |n: &Node| -> f64 {
        transform(n, "scale", 0.0, &[1.0, 1.0])
            .first()
            .copied()
            .unwrap_or(1.0)
    };
    let half = prop_node(Some(paper), "size")
        .and_then(|n| n.attrs.get("value"))
        .and_then(|v| v.split(',').next())
        .and_then(|v| v.trim().parse::<f64>().ok())
        .unwrap_or(0.0)
        * scale_of(paper);
    let ps = scale_of(photo);
    let pas = scale_of(paper);
    Some(CardInfo {
        half,
        ratio: (ps / pas).abs(),
        mirrored: ps < 0.0,
    })
}

fn shadow_value(shadow: Option<&Node>, tag: &str, fallback: f64) -> f64 {
    shadow
        .and_then(|s| child(s, tag))
        .and_then(|n| n.attrs.get("value"))
        .and_then(|v| v.trim().parse::<f64>().ok())
        .unwrap_or(fallback)
}

fn draw_card(
    r: &mut Renderer,
    group: &Node,
    t: f64,
    p: f64,
    world: World,
    f: f64,
) -> Result<(), String> {
    let Some(card) = card_of(group, t) else {
        return Ok(());
    };
    let alpha = transform(group, "opacity", p, &[1.0])
        .first()
        .copied()
        .unwrap_or(1.0);
    if alpha <= 0.0 {
        return Ok(());
    }
    let flips: Vec<(f64, f64)> = effects(group, "flip3")
        .iter()
        .map(|n| {
            (
                prop(Some(n), "axis", p, 0.0),
                prop(Some(n), "angle", p, 0.0),
            )
        })
        .collect();
    let turn = world.rot.to_radians();
    let mut corners = [[0.0f64; 2]; 4];
    let signs = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    for (idx, [cx, cy]) in signs.iter().enumerate() {
        let mut point = [cx * card.half, cy * card.half, 0.0];
        for (axis, angle) in &flips {
            point = rotate3d(point, *axis, *angle);
        }
        let depth = FLIP_CAMERA / (FLIP_CAMERA + point[2]);
        let x = point[0] * depth * world.sx;
        let y = point[1] * depth * world.sy;
        let wx = world.x + x * turn.cos() - y * turn.sin();
        let wy = world.y + x * turn.sin() + y * turn.cos();
        corners[idx] = [
            (CENTER + (wx - CENTER) * f) * r.k,
            (CENTER + (wy - CENTER) * f) * r.k,
        ];
    }
    let target = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]];
    let Some(h) = homography(&corners, &target) else {
        return Ok(());
    };
    let width = r.size as f64;
    let height = r.size as f64;
    let minx = corners.iter().map(|c| c[0]).fold(f64::INFINITY, f64::min);
    let maxx = corners
        .iter()
        .map(|c| c[0])
        .fold(f64::NEG_INFINITY, f64::max);
    let miny = corners.iter().map(|c| c[1]).fold(f64::INFINITY, f64::min);
    let maxy = corners
        .iter()
        .map(|c| c[1])
        .fold(f64::NEG_INFINITY, f64::max);
    let x0f = clamp(minx.floor() - 1.0, 0.0, width);
    let y0f = clamp(miny.floor() - 1.0, 0.0, height);
    let x1f = clamp(maxx.ceil() + 1.0, 0.0, width);
    let y1f = clamp(maxy.ceil() + 1.0, 0.0, height);
    let x0 = x0f as i32;
    let y0 = y0f as i32;
    let w = (x1f - x0f) as usize;
    let hh = (y1f - y0f) as usize;
    if w == 0 || hh == 0 {
        return Ok(());
    }
    let key = format!("{:.4}{}", card.ratio, card.mirrored);
    if !r.cards.contains_key(&key) {
        let built = build_card(&r.photo, &r.paper, card.ratio, card.mirrored)?;
        r.cards.insert(key.clone(), built);
    }
    let curls = effects(group, "pagecurl");
    let curled = !curls.is_empty();
    let base_raw;
    let curl_raw;
    let tex: &[u8] = if curled {
        let base_ref = r
            .cards
            .get(&key)
            .ok_or_else(|| "kartu hilang".to_string())?;
        curl_raw = curled_texture(&base_ref.raw, &curls, p);
        &curl_raw
    } else {
        let base_ref = r
            .cards
            .get(&key)
            .ok_or_else(|| "kartu hilang".to_string())?;
        base_raw = &base_ref.raw;
        base_raw
    };
    let mut layer = vec![0u8; w * hh * 4];
    let mut out = [0.0f64; 4];
    for j in 0..hh {
        let py = y0 as f64 + j as f64 + 0.5;
        for i in 0..w {
            let px = x0 as f64 + i as f64 + 0.5;
            let d = h[6] * px + h[7] * py + 1.0;
            if d == 0.0 {
                continue;
            }
            let inv_d = 1.0 / d;
            if !sample(
                tex,
                (h[0] * px + h[1] * py + h[2]) * inv_d,
                (h[3] * px + h[4] * py + h[5]) * inv_d,
                &mut out,
                curled,
            ) {
                continue;
            }
            let o = (j * w + i) * 4;
            layer[o] = out[0].round().clamp(0.0, 255.0) as u8;
            layer[o + 1] = out[1].round().clamp(0.0, 255.0) as u8;
            layer[o + 2] = out[2].round().clamp(0.0, 255.0) as u8;
            layer[o + 3] = (out[3] * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    let shadow = child(group, "shadow");
    let reach = f * r.k * 1.05;
    let mut shadow_alpha = 0.0;
    let mut shadow_blur = 0.0;
    let mut shadow_ox = 0.0;
    let mut shadow_oy = 0.0;
    if curled {
        shadow_alpha = 0.46 * alpha;
        shadow_blur = 42.0 * f * r.k;
        shadow_ox = 15.0 * f * r.k;
        shadow_oy = 15.0 * f * r.k;
    } else if shadow.is_some() {
        let opacity = shadow_value(shadow, "opacity", 0.32);
        shadow_alpha = opacity;
        shadow_blur = shadow_value(shadow, "size", 10.0) * reach * 0.75;
        let offset = child(shadow.unwrap(), "offset")
            .and_then(|n| n.attrs.get("value"))
            .map(|v| nums(v))
            .unwrap_or_else(|| vec![0.0, 0.0]);
        shadow_ox = offset.first().copied().unwrap_or(0.0) * reach * 0.65;
        shadow_oy = offset.get(1).copied().unwrap_or(0.0) * reach * 0.65;
    }
    if shadow_alpha > 0.0 {
        let sigma = (shadow_blur * 0.5) as f32;
        let pad = (sigma * 3.0).ceil() as i32 + 1;
        let pw = w as i32 + pad * 2;
        let ph = hh as i32 + pad * 2;
        let mut plane = vec![0.0f32; (pw as usize) * (ph as usize)];
        for j in 0..hh {
            for i in 0..w {
                let a = layer[(j * w + i) * 4 + 3] as f32 / 255.0 * alpha as f32;
                plane[((j as i32 + pad) * pw + (i as i32 + pad)) as usize] = a;
            }
        }
        if sigma > 0.0 {
            blur_plane(&mut plane, pw as usize, ph as usize, sigma);
        }
        let dx = (x0 as f64 + shadow_ox).round() as i32 - pad;
        let dy = (y0 as f64 + shadow_oy).round() as i32 - pad;
        composite_plane(
            &mut r.main,
            &plane,
            pw as usize,
            ph as usize,
            dx,
            dy,
            [0.0, 0.0, 0.0],
            shadow_alpha,
        );
    }
    {
        let mw = r.size as usize;
        let data = r.main.data_mut();
        for j in 0..hh {
            let y = y0 as usize + j;
            if y >= mw {
                continue;
            }
            for i in 0..w {
                let x = x0 as usize + i;
                if x >= mw {
                    continue;
                }
                let o = (j * w + i) * 4;
                let la = layer[o + 3] as f64 / 255.0 * alpha;
                if la <= 0.0 {
                    continue;
                }
                let oi = (y * mw + x) * 4;
                blend_over(
                    &mut data[oi..oi + 4],
                    layer[o] as f64,
                    layer[o + 1] as f64,
                    layer[o + 2] as f64,
                    la,
                );
            }
        }
    }
    Ok(())
}

fn font_index(font: &str) -> u8 {
    let name = font.split("name=").nth(1).unwrap_or(font).trim();
    if name == "HeadingNowTrial-16Bold.ttf" {
        2
    } else if name == "times new roman italic.ttf" {
        1
    } else {
        0
    }
}

fn font_ref(fonts: &Fonts, idx: u8) -> &FontArc {
    match idx {
        2 => &fonts.heading,
        1 => &fonts.italic,
        _ => &fonts.serif,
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
    let scale = em_px * font_height_units(font) / upm;
    PxScale::from(scale as f32)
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
    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
    GlyphMask {
        w,
        h,
        ox: pb.min.x as f64,
        oy: pb.min.y as f64,
        data: mask.take(),
    }
}

fn sample_mask(mask: &GlyphMask, u: f64, v: f64) -> f64 {
    if mask.w == 0 || mask.h == 0 {
        return 0.0;
    }
    if u < 0.0 || v < 0.0 || u > mask.w as f64 || v > mask.h as f64 {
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

#[allow(clippy::too_many_arguments)]
fn draw_glyph(
    main: &mut Pixmap,
    mask: &GlyphMask,
    r: f64,
    pen_x: f64,
    pen_y: f64,
    m: Affine,
    color: [f64; 3],
    alpha: f64,
    shadow: Option<(f64, f64, f64)>,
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
    let mw = main.width() as i32;
    let mh = main.height() as i32;
    let bx0 = minx.floor().max(0.0) as i32;
    let by0 = miny.floor().max(0.0) as i32;
    let bx1 = (maxx.ceil() as i32).min(mw);
    let by1 = (maxy.ceil() as i32).min(mh);
    let bw = (bx1 - bx0).max(0) as usize;
    let bh = (by1 - by0).max(0) as usize;
    if bw == 0 || bh == 0 {
        return;
    }
    if shadow.is_none() {
        let data = main.data_mut();
        for j in 0..bh {
            let sy = by0 as f64 + j as f64 + 0.5;
            for i in 0..bw {
                let sx = bx0 as f64 + i as f64 + 0.5;
                let (u, v) = inv.apply(sx, sy);
                let cov = sample_mask(mask, u, v);
                if cov <= 0.0 {
                    continue;
                }
                let a = cov * alpha;
                let oi = (((by0 as usize + j) * mw as usize) + (bx0 as usize + i)) * 4;
                blend_over(&mut data[oi..oi + 4], color[0], color[1], color[2], a);
            }
        }
        return;
    }
    let mut src = vec![0.0f32; bw * bh];
    for j in 0..bh {
        let sy = by0 as f64 + j as f64 + 0.5;
        for i in 0..bw {
            let sx = bx0 as f64 + i as f64 + 0.5;
            let (u, v) = inv.apply(sx, sy);
            let cov = sample_mask(mask, u, v);
            src[j * bw + i] = (cov * alpha) as f32;
        }
    }
    let (blur, ox, oy) = shadow.unwrap();
    let sigma = (blur * 0.5) as f32;
    let pad = (sigma * 3.0).ceil() as i32 + 1;
    let pw = bw as i32 + pad * 2;
    let ph = bh as i32 + pad * 2;
    let mut plane = vec![0.0f32; (pw as usize) * (ph as usize)];
    for j in 0..bh {
        for i in 0..bw {
            plane[((j as i32 + pad) * pw + (i as i32 + pad)) as usize] = src[j * bw + i];
        }
    }
    if sigma > 0.0 {
        blur_plane(&mut plane, pw as usize, ph as usize, sigma);
    }
    let dx = (bx0 as f64 + ox).round() as i32 - pad;
    let dy = (by0 as f64 + oy).round() as i32 - pad;
    composite_plane(
        main,
        &plane,
        pw as usize,
        ph as usize,
        dx,
        dy,
        [0.0, 0.0, 0.0],
        0.9,
    );
    let data = main.data_mut();
    for j in 0..bh {
        for i in 0..bw {
            let a = src[j * bw + i] as f64;
            if a <= 0.0 {
                continue;
            }
            let oi = (((by0 as usize + j) * mw as usize) + (bx0 as usize + i)) * 4;
            blend_over(&mut data[oi..oi + 4], color[0], color[1], color[2], a);
        }
    }
}

fn reveal_ms(id: &str) -> Option<f64> {
    match id {
        "10095498" | "10095499" | "10095501" | "10095502" | "10095505" | "10095545" => Some(540.0),
        "10095512" => Some(2350.0),
        "10095528" => Some(1200.0),
        "10095530" => Some(1300.0),
        "10095542" => Some(640.0),
        _ => None,
    }
}

fn draw_text(
    r: &mut Renderer,
    layer: &Node,
    p: f64,
    unit: f64,
    m: Affine,
    alpha: f64,
) -> Result<(), String> {
    let content = child(layer, "content")
        .map(|n| n.text.clone())
        .unwrap_or_default();
    let px = attr_f64(layer, "size") * TEXT_UNIT;
    let font_name = layer.attrs.get("font").map(String::as_str).unwrap_or("");
    let fidx = font_index(font_name);
    let heading = fidx == 2;
    let fill = parse_color(
        child(layer, "fillColor")
            .and_then(|n| n.attrs.get("value"))
            .map(String::as_str),
    );
    let color_alpha = fill[3] as f64 / 255.0;
    let color = [fill[0] as f64, fill[1] as f64, fill[2] as f64];
    let spacing = effect(layer, "textspacing");
    let tracking = prop(spacing, "letterspacing", p, 0.0) * px;
    let font = font_ref(&r.fonts, fidx);
    let ascent = font.ascent_unscaled() as f64 * px / font_upm(font);
    let descent = font.descent_unscaled().abs() as f64 * px / font_upm(font);
    let baseline = if heading {
        px * 0.41
    } else {
        (ascent - descent) / 2.0
    };
    let advance =
        (if heading { px * 1.29 } else { ascent + descent }) * prop(spacing, "linespacing", p, 1.0);
    let lines: Vec<Vec<char>> = content
        .split('\n')
        .map(|l| l.trim_end().chars().collect())
        .collect();
    let total: usize = lines.iter().map(Vec::len).sum();
    let reveal = effect(layer, "texttransform");
    let elapsed = p * (attr_f64(layer, "endTime") - attr_f64(layer, "startTime"));
    let id = layer.attrs.get("id").map(String::as_str).unwrap_or("");
    let edge = if reveal.is_some() {
        clamp01(elapsed / reveal_ms(id).unwrap_or(700.0)) * (total as f64 + REVEAL_OVERLAP)
    } else {
        f64::INFINITY
    };
    let shift = if let Some(rev) = reveal {
        value(prop_node(Some(rev), "offset"), p, &[0.0, 0.0])
            .get(1)
            .copied()
            .unwrap_or(0.0)
    } else {
        0.0
    };
    let shadow_node = child(layer, "shadow");
    let shadow = shadow_node.map(|sh| {
        let size = shadow_value(Some(sh), "size", 0.0);
        let blur = size * unit.min(4.0) * 0.3;
        let off = size * unit.min(7.0) * 0.12;
        (blur, off, off)
    });
    let mut index = 0usize;
    for (row, chars) in lines.iter().enumerate() {
        let widths: Vec<f64> = chars.iter().map(|c| advance_px(font, *c, px)).collect();
        let width = widths.iter().fold(-tracking, |a, w| a + *w + tracking);
        let mut x = -width / 2.0;
        let y = baseline + (row as f64 - (lines.len() as f64 - 1.0) / 2.0) * advance;
        for (i, ch) in chars.iter().enumerate() {
            let shown = clamp01((edge - index as f64) / REVEAL_OVERLAP);
            index += 1;
            if shown > 0.0 && !ch.is_whitespace() {
                let a = color_alpha * alpha * shown * shown * (3.0 - 2.0 * shown);
                let gy = y + shift * TEXT_UNIT * 0.32 * (1.0 - shown).powi(3);
                let screen = px * unit;
                let target = screen.max(16.0);
                let mut sprite = 16u32;
                while (sprite as f64) < target {
                    sprite <<= 1;
                }
                let key = GlyphKey {
                    font: fidx,
                    ch: *ch,
                    size: sprite,
                };
                if !r.glyphs.contains_key(&key) {
                    let mask = build_glyph_mask(font_ref(&r.fonts, fidx), *ch, sprite);
                    let pixels = (mask.w * mask.h) as usize;
                    if r.glyph_pixels > 30_000_000 {
                        r.glyphs.clear();
                        r.glyph_pixels = 0;
                    }
                    r.glyph_pixels += pixels;
                    r.glyphs.insert(key, mask);
                }
                let mask = r
                    .glyphs
                    .get(&key)
                    .ok_or_else(|| "glyph hilang".to_string())?;
                let ratio = px / sprite as f64;
                draw_glyph(&mut r.main, mask, ratio, x, gy, m, color, a, shadow);
            }
            x += widths[i] + tracking;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHOTO: &[u8] = include_bytes!("../../assets/image/foto.jpeg");

    #[test]
    fn scene_parse_duration() {
        let s = parse_scene(std::str::from_utf8(TYPO_XML).unwrap()).unwrap();
        assert!((s.total_time - 14414.0).abs() < 0.01);
        assert_eq!(s.children.len() > 30, true);
    }

    #[test]
    fn keyframe_easing_evaluates() {
        let node = parse_xml(
            r#"<scene><property name="x"><kf t="0" v="0" /><kf t="1" v="10" e="cubicBezier 0.0 1.0 1.0 1.0" /></property></scene>"#,
        );
        let p = child(&node.kids[0], "property");
        let mid = value(p, 0.5, &[0.0]);
        assert!(mid[0] > 0.0 && mid[0] < 10.0);
    }

    #[test]
    fn render_frame_nonblank() {
        let rgba = render_typography_rgba(PHOTO, 180, 1500.0).unwrap();
        assert_eq!(rgba.len(), 180 * 180 * 4);
        let first = &rgba[0..3];
        let different = rgba.chunks_exact(4).any(|px| &px[0..3] != first);
        assert!(different);
    }

    #[test]
    fn font_metrics_match_scene_units() {
        let fonts = Fonts {
            serif: FontArc::try_from_slice(FONT_SERIF).unwrap(),
            italic: FontArc::try_from_slice(FONT_ITALIC).unwrap(),
            heading: FontArc::try_from_slice(FONT_HEADING).unwrap(),
        };
        let asc = fonts.serif.ascent_unscaled() as f64 / font_upm(&fonts.serif) * 100.0;
        let desc = fonts.serif.descent_unscaled().abs() as f64 / font_upm(&fonts.serif) * 100.0;
        assert!((asc - 89.1113).abs() < 0.01);
        assert!((desc - 21.6309).abs() < 0.01);
    }
}
