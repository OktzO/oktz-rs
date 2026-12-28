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
const FONT_ROBOTO_BLACK: &[u8] = include_bytes!("../../assets/fonts/ArchivoBlack-Regular.ttf");

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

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
    glyph_pixels: usize,
    main: Vec<u8>,
    layer: Vec<u8>,
    temp: Vec<u8>,
    w: usize,
    h: usize,
    k: f64,
}

pub struct JjRenderer {
    inner: Renderer,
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
        glyph_pixels: 0,
        main: vec![0u8; w * h * 3],
        layer: vec![0u8; w * h * 4],
        temp: vec![0u8; w * h * 4],
        w,
        h,
        k: w as f64 / SCENE_W,
    };
    Ok(JjRenderer { inner })
}

impl JjRenderer {
    pub fn duration_ms(&self) -> f64 {
        SCENE_DURATION_MS
    }

    pub fn draw(&mut self, t_ms: f64) -> Result<(), String> {
        draw_frame(&mut self.inner, t_ms)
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
        let frame = renderer.rgba();
        if let Err(e) = stdin.write_all(&frame) {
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
        return nums(v);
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

fn progress(n: &Node, t_ms: f64) -> f64 {
    let st = start_ms(n);
    let en = end_ms(n);
    let denom = if (en - st).abs() < 1e-6 { 1.0 } else { en - st };
    (t_ms - st) / denom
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
        .map(|e| Wave {
            a1d: prop(Some(e), "a1d", t, 0.0),
            m1: prop(Some(e), "m1", t, 0.0),
            a2d: prop(Some(e), "a2d", t, 0.0),
            m2: prop(Some(e), "m2", t, 0.0),
            phase: prop(Some(e), "phase", t, 0.0),
        })
        .collect()
}

struct Wave {
    a1d: f64,
    m1: f64,
    a2d: f64,
    m2: f64,
    phase: f64,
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
    let a = x.rem_euclid(2.0);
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

fn sample_photo(photo: &Photo, u: f64, v: f64, out: &mut [f32; 4]) -> bool {
    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return false;
    }
    let fx = u * (photo.w as f64 - 1.0);
    let fy = v * (photo.h as f64 - 1.0);
    let x0 = (fx.floor() as usize).min(photo.w - 1);
    let y0 = (fy.floor() as usize).min(photo.h - 1);
    let x1 = (x0 + 1).min(photo.w - 1);
    let y1 = (y0 + 1).min(photo.h - 1);
    let tx = fx - x0 as f64;
    let ty = fy - y0 as f64;
    let i00 = (y0 * photo.w + x0) * 4;
    let i10 = (y0 * photo.w + x1) * 4;
    let i01 = (y1 * photo.w + x0) * 4;
    let i11 = (y1 * photo.w + x1) * 4;
    let w00 = (1.0 - tx) * (1.0 - ty);
    let w10 = tx * (1.0 - ty);
    let w01 = (1.0 - tx) * ty;
    let w11 = tx * ty;
    for c in 0..4 {
        out[c] = (photo.rgba[i00 + c] as f64 * w00
            + photo.rgba[i10 + c] as f64 * w10
            + photo.rgba[i01 + c] as f64 * w01
            + photo.rgba[i11 + c] as f64 * w11) as f32;
    }
    true
}

fn sample_layer_rgba(
    buf: &[u8],
    w: usize,
    h: usize,
    x: f64,
    y: f64,
    out: &mut [f32; 4],
    mirror_xy: bool,
) {
    let mut x = x;
    let mut y = y;
    if mirror_xy {
        x = SCENE_W - x;
        y = SCENE_H - y;
    }
    let fx = clamp(x, 0.0, SCENE_W - 0.001) * (w as f64 / SCENE_W) - 0.5;
    let fy = clamp(y, 0.0, SCENE_H - 0.001) * (h as f64 / SCENE_H) - 0.5;
    let x0f = fx.floor();
    let y0f = fy.floor();
    let tx = fx - x0f;
    let ty = fy - y0f;
    let x0 = (x0f as i32).clamp(0, w as i32 - 1) as usize;
    let y0 = (y0f as i32).clamp(0, h as i32 - 1) as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let i00 = (y0 * w + x0) * 4;
    let i10 = (y0 * w + x1) * 4;
    let i01 = (y1 * w + x0) * 4;
    let i11 = (y1 * w + x1) * 4;
    let w00 = ((1.0 - tx) * (1.0 - ty)) as f32;
    let w10 = (tx * (1.0 - ty)) as f32;
    let w01 = ((1.0 - tx) * ty) as f32;
    let w11 = (tx * ty) as f32;
    for c in 0..4 {
        out[c] = buf[i00 + c] as f32 * w00
            + buf[i10 + c] as f32 * w10
            + buf[i01 + c] as f32 * w01
            + buf[i11 + c] as f32 * w11;
    }
}

fn wave_offset(waves: &[Wave], x: f64, y: f64) -> (f64, f64) {
    let mut dx = 0.0;
    let mut dy = 0.0;
    for w in waves {
        let a1 = w.a1d.to_radians();
        let a2 = w.a2d.to_radians();
        let k1 = std::f64::consts::TAU / 135.0;
        let k2 = std::f64::consts::TAU / 92.0;
        let d1 =
            w.m1 * ((x * a1.cos() + y * a1.sin()) * k1 + w.phase * std::f64::consts::TAU).sin();
        let d2 =
            w.m2 * ((x * a2.cos() + y * a2.sin()) * k2 + w.phase * std::f64::consts::TAU).sin();
        let n1 = a1 + std::f64::consts::FRAC_PI_2;
        let n2 = a2 + std::f64::consts::FRAC_PI_2;
        dx += d1 * n1.cos() + d2 * n2.cos();
        dy += d1 * n1.sin() + d2 * n2.sin();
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

fn random_offset(x: f64, y: f64, mag: f64, evolution: f64, seed: f64) -> (f64, f64) {
    if mag.abs() < 0.05 {
        return (0.0, 0.0);
    }
    let cell = 38.0;
    let cx = (x / cell).floor() as i32 as u32;
    let cy = (y / cell).floor() as i32 as u32;
    let evo = (evolution * 3.0).floor() as i32 as u32;
    let sd = (seed * 1000.0) as i32 as u32;
    let hx = hash2(cx, cy, evo ^ sd.wrapping_mul(31)) * 2.0 - 1.0;
    let hy = hash2(
        cy.wrapping_add(17),
        cx.wrapping_add(41),
        evo ^ sd.wrapping_add(97),
    ) * 2.0
        - 1.0;
    (hx * mag, hy * mag)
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
    let wave = (std::f64::consts::TAU * (freq * r / SCENE_H + phase)).sin();
    let amt = strength * SCENE_W * 0.55 * wave * fall;
    (dx / r * amt, dy / r * amt)
}

fn turbulent_offset(x: f64, y: f64, intensity: f64, scale: f64, evolution: f64) -> (f64, f64) {
    if intensity.abs() < 0.001 {
        return (0.0, 0.0);
    }
    let sc = scale.max(0.05);
    let a = (x / (SCENE_W * 0.12 * sc) + evolution * 1.7).sin()
        * (y / (SCENE_H * 0.16 * sc) + evolution * 0.9).cos();
    let b = (x / (SCENE_W * 0.09 * sc) - evolution * 1.3).cos()
        * (y / (SCENE_H * 0.11 * sc) + evolution * 2.1).sin();
    (
        a * intensity * SCENE_W * 0.35,
        b * intensity * SCENE_W * 0.35,
    )
}

fn apply_sat(c: &mut [f32; 3], saturation: f64) {
    let s = (1.0 + saturation).clamp(0.0, 3.0) as f32;
    let luma = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    for ch in c.iter_mut() {
        *ch = luma + (*ch - luma) * s;
    }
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
    let rnd = effect(layer, "randomdisplace").map(|e| {
        (
            prop(Some(e), "mag", t, 0.0),
            prop(Some(e), "evolution", t, 0.0),
            prop(Some(e), "seed", t, 0.0),
        )
    });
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
    let layer_buf = &mut r.layer;
    for py in 0..h {
        let sy_scene = (py as f64 + 0.5) / k;
        for px in 0..w {
            let sx_scene = (px as f64 + 0.5) / k;
            let mut wx = sx_scene;
            let mut wy = sy_scene;
            if !waves.is_empty() {
                let (ox, oy) = wave_offset(&waves, wx, wy);
                wx -= ox;
                wy -= oy;
            }
            if let Some((mag, evo, seed)) = rnd {
                let (ox, oy) = random_offset(sx_scene, sy_scene, mag, evo, seed);
                wx -= ox;
                wy -= oy;
            }
            if let Some((st, fr, ph, ra)) = ripple {
                let (ox, oy) = ripple_offset(sx_scene, sy_scene, st, fr, ph, ra);
                wx -= ox;
                wy -= oy;
            }
            let dx = wx - world.x;
            let dy = wy - world.y;
            let rx = (dx * cos + dy * sin) / world.sx;
            let ry = (-dx * sin + dy * cos) / world.sy;
            let u0 = rx / hw * 0.5 + 0.5;
            let v0 = ry / hh * 0.5 + 0.5;
            let mut u = u0;
            let v = v0;
            if mirror_alpha.abs() > 1e-4 {
                u = u + mirror_alpha * (1.0 - 2.0 * u);
            }
            let (u2, v2) = wrap_uv(u, v, &tile, has_tile);
            let o = (py * w + px) * 4;
            let mut alpha = base_alpha as f32;
            if let Some((ws, we, wa, wf)) = wipe {
                alpha *= wipe_mask(sx_scene, sy_scene, ws, we, wa, wf) as f32;
            }
            if alpha <= 0.001 {
                layer_buf[o + 3] = 0;
                layer_buf[o] = 0;
                layer_buf[o + 1] = 0;
                layer_buf[o + 2] = 0;
                continue;
            }
            let mut c = [0.0f32; 4];
            let ok = sample_photo(photo, u2, v2, &mut c);
            if !ok {
                layer_buf[o + 3] = 0;
                layer_buf[o] = 0;
                layer_buf[o + 1] = 0;
                layer_buf[o + 2] = 0;
                continue;
            }
            let mut rgb = [c[0], c[1], c[2]];
            if exp_mul != 1.0 || exposure_off != 0.0 || inv_gamma != 1.0 {
                for ch in rgb.iter_mut() {
                    let mut val = ((*ch as f64 / 255.0) * exp_mul + exposure_off).clamp(0.0, 1.0);
                    if inv_gamma != 1.0 {
                        val = val.powf(inv_gamma);
                    }
                    *ch = (val * 255.0) as f32;
                }
            }
            if sat.abs() > 1e-4 {
                apply_sat(&mut rgb, sat);
            }
            layer_buf[o] = rgb[0].round().clamp(0.0, 255.0) as u8;
            layer_buf[o + 1] = rgb[1].round().clamp(0.0, 255.0) as u8;
            layer_buf[o + 2] = rgb[2].round().clamp(0.0, 255.0) as u8;
            layer_buf[o + 3] = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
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
    let a = x.rem_euclid(SCENE_W * 2.0);
    if a > SCENE_W { SCENE_W * 2.0 - a } else { a }
}

fn mirror_scene_y(y: f64) -> f64 {
    let a = y.rem_euclid(SCENE_H * 2.0);
    if a > SCENE_H { SCENE_H * 2.0 - a } else { a }
}

fn warp_buffer(
    buf: &mut [u8],
    tmp: &mut [u8],
    w: usize,
    h: usize,
    f: impl Fn(f64, f64) -> (f64, f64),
) {
    let k = w as f64 / SCENE_W;
    for py in 0..h {
        let sy = (py as f64 + 0.5) / k;
        for px in 0..w {
            let sx = (px as f64 + 0.5) / k;
            let (tx, ty) = f(sx, sy);
            let mut c = [0.0f32; 4];
            sample_layer_rgba(
                buf,
                w,
                h,
                mirror_scene_x(tx),
                mirror_scene_y(ty),
                &mut c,
                false,
            );
            let o = (py * w + px) * 4;
            tmp[o] = c[0].round().clamp(0.0, 255.0) as u8;
            tmp[o + 1] = c[1].round().clamp(0.0, 255.0) as u8;
            tmp[o + 2] = c[2].round().clamp(0.0, 255.0) as u8;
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
    let k = w as f64 / SCENE_W;
    let cx = SCENE_W * 0.5;
    let cy = SCENE_H * 0.5;
    let samples = 5;
    for py in 0..h {
        let sy = (py as f64 + 0.5) / k;
        for px in 0..w {
            let sx = (px as f64 + 0.5) / k;
            let mut acc = [0.0f64; 3];
            let mut wsum = 0.0f64;
            for i in 0..samples {
                let f = 1.0 - strength * 0.22 * (i as f64 / (samples - 1) as f64);
                let tx = cx + (sx - cx) * f;
                let ty = cy + (sy - cy) * f;
                let mut c = [0.0f32; 4];
                sample_layer_rgba(
                    buf,
                    w,
                    h,
                    mirror_scene_x(tx),
                    mirror_scene_y(ty),
                    &mut c,
                    false,
                );
                let wt = 1.0 - i as f64 / samples as f64 * 0.5;
                for ch in 0..3 {
                    acc[ch] += c[ch] as f64 * wt;
                }
                wsum += wt;
            }
            let o = (py * w + px) * 4;
            for ch in 0..3 {
                tmp[o + ch] = (acc[ch] / wsum).round().clamp(0.0, 255.0) as u8;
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
    let w = r.w;
    let h = r.h;
    let n = w * h;
    for i in 0..n {
        let o = i * 3;
        let lo = i * 4;
        r.layer[lo] = r.main[o];
        r.layer[lo + 1] = r.main[o + 1];
        r.layer[lo + 2] = r.main[o + 2];
        r.layer[lo + 3] = 255;
    }
    for e in layer.kids.iter().skip(lift_idx + 1) {
        if e.tag != "effect" {
            continue;
        }
        let id = e.attrs.get("id").map(String::as_str).unwrap_or("");
        let name = id.rsplit('.').next().unwrap_or("");
        match name {
            "wavewarp2" => {
                let waves = vec![Wave {
                    a1d: prop(Some(e), "a1d", t, 0.0),
                    m1: prop(Some(e), "m1", t, 0.0),
                    a2d: prop(Some(e), "a2d", t, 0.0),
                    m2: prop(Some(e), "m2", t, 0.0),
                    phase: prop(Some(e), "phase", t, 0.0),
                }];
                let mut buf = std::mem::take(&mut r.layer);
                let mut tmp = std::mem::take(&mut r.temp);
                warp_buffer(&mut buf, &mut tmp, w, h, |x, y| {
                    let (dx, dy) = wave_offset(&waves, x, y);
                    (x - dx, y - dy)
                });
                r.layer = buf;
                r.temp = tmp;
            }
            "tile" => {
                let tile = Tile {
                    scale: prop(Some(e), "scale", t, 1.0),
                    phase: prop(Some(e), "phase", t, 0.0),
                    mirror: prop(Some(e), "mirror", t, 1.0) > 0.5,
                    vertoffs: prop(Some(e), "vertoffs", t, 0.0) > 0.5,
                };
                if (tile.scale - 1.0).abs() > 0.005 || tile.phase.abs() > 0.005 {
                    let mut buf = std::mem::take(&mut r.layer);
                    let mut tmp = std::mem::take(&mut r.temp);
                    warp_buffer(&mut buf, &mut tmp, w, h, |x, y| {
                        let u = x / SCENE_W;
                        let v = y / SCENE_H;
                        let (u2, v2) = wrap_uv(u, v, &tile, true);
                        (u2 * SCENE_W, v2 * SCENE_H)
                    });
                    r.layer = buf;
                    r.temp = tmp;
                }
            }
            "circularripple2" => {
                let strength = prop(Some(e), "strength", t, 0.0);
                let freq = prop(Some(e), "frequency", t, 0.0);
                let phase = prop(Some(e), "phase", t, 0.0);
                let radius = prop(Some(e), "radius", t, 0.8);
                let mut buf = std::mem::take(&mut r.layer);
                let mut tmp = std::mem::take(&mut r.temp);
                warp_buffer(&mut buf, &mut tmp, w, h, |x, y| {
                    let (dx, dy) = ripple_offset(x, y, strength, freq, phase, radius);
                    (x - dx, y - dy)
                });
                r.layer = buf;
                r.temp = tmp;
            }
            "exposure" => {
                let exp = prop(Some(e), "exposure", t, 0.0);
                let gamma = prop(Some(e), "gamma", t, 1.0);
                let offset = prop(Some(e), "offset", t, 0.0);
                apply_exposure_params(&mut r.layer, exp, gamma, offset);
            }
            "satvib" => {
                let sat = prop(Some(e), "saturation", t, 0.0);
                apply_satvib_buf(&mut r.layer, sat);
            }
            "dblur" => {
                let strength = prop(Some(e), "strength", t, 0.0);
                let angle = prop(Some(e), "angle", t, 90.0);
                let radius = (strength * 48.0 * r.k).round().max(1.0) as usize;
                if strength > 0.001 {
                    directional_blur(
                        &mut r.layer,
                        &mut r.temp,
                        w,
                        h,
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
                    let mut buf = std::mem::take(&mut r.layer);
                    let mut tmp = std::mem::take(&mut r.temp);
                    rgb_split(&mut buf, &mut tmp, w, h, strength, angle, center);
                    r.layer = buf;
                    r.temp = tmp;
                }
            }
            "zoomblur3" => {
                let strength = prop(Some(e), "strength", t, 0.0);
                if strength > 0.0005 {
                    let mut buf = std::mem::take(&mut r.layer);
                    let mut tmp = std::mem::take(&mut r.temp);
                    zoom_blur(&mut buf, &mut tmp, w, h, strength);
                    r.layer = buf;
                    r.temp = tmp;
                }
            }
            "turbulentdisplace" => {
                let intensity = prop(Some(e), "intensity", t, 0.0);
                let scale = prop(Some(e), "scale", t, 1.0);
                let evolution = prop(Some(e), "evolution", t, 0.0);
                if intensity > 0.001 {
                    let mut buf = std::mem::take(&mut r.layer);
                    let mut tmp = std::mem::take(&mut r.temp);
                    warp_buffer(&mut buf, &mut tmp, w, h, |x, y| {
                        let (dx, dy) = turbulent_offset(x, y, intensity, scale, evolution);
                        (x - dx, y - dy)
                    });
                    r.layer = buf;
                    r.temp = tmp;
                }
            }
            "colorhot" => {
                for px in r.layer.chunks_exact_mut(4) {
                    let r0 = (px[0] as f64 / 255.0).powf(1.7);
                    let g0 = (px[1] as f64 / 255.0).powf(1.7);
                    let b0 = (px[2] as f64 / 255.0).powf(1.7);
                    px[0] = (r0 * 0.30 * 1.14 * 255.0).min(255.0) as u8;
                    px[1] = (g0 * 0.30 * 0.98 * 255.0).min(255.0) as u8;
                    px[2] = (b0 * 0.30 * 1.04 * 255.0).min(255.0) as u8;
                }
            }
            "gaussianblur" => {
                let strength = prop(Some(e), "strength", t, 0.0);
                let sigma = strength * 55.0 * r.k;
                blur_rgba_fast(&mut r.layer, &mut r.temp, w, h, sigma);
            }
            "fade" | "lift" => {}
            _ => {}
        }
    }
    let opacity = layer_opacity(layer, t) * eval_fade_effect(layer, t_ms);
    composite_rgba(&mut r.main, &r.layer, w, h, blending_of(layer), opacity);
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

fn draw_ring(r: &mut Renderer, layer: &Node, t_ms: f64) -> Result<(), String> {
    let t = progress(layer, t_ms);
    let world = world_of(layer, t_ms, &r.scene);
    let (hw, hh) = shape_size(layer);
    let wipe = effect(layer, "wipe2").map(|e| {
        (
            prop(Some(e), "start", t, 0.0),
            prop(Some(e), "end", t, 1.0),
            prop(Some(e), "angle", t, 0.0),
            prop(Some(e), "feather", t, 0.0),
        )
    });
    let fade = eval_fade_effect(layer, t_ms);
    let alpha0 = layer_opacity(layer, t) * fade;
    if alpha0 <= 0.0 {
        return Ok(());
    }
    let stroke = child(layer, "path-stroke")
        .and_then(|n| child(n, "size"))
        .and_then(|n| n.attrs.get("value"))
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(34.5);
    let blur_sigma = effect(layer, "gaussianblur")
        .map(|e| prop(Some(e), "strength", t, 0.0) * 55.0 * r.k)
        .unwrap_or(0.0);
    let glow_sigma = (blur_sigma + stroke * 0.9 * r.k).max(2.0);
    let ring_w = (stroke * 0.5 * r.k).max(1.5);
    let w = r.w;
    let h = r.h;
    let k = r.k;
    let cx = world.x;
    let cy = world.y;
    let layer_buf = &mut r.layer;
    for py in 0..h {
        let sy = (py as f64 + 0.5) / k;
        for px in 0..w {
            let sx = (px as f64 + 0.5) / k;
            let dx = (sx - cx) / world.sx.abs().max(0.01);
            let dy = (sy - cy) / world.sy.abs().max(0.01);
            let rr = (dx * dx + dy * dy).sqrt();
            let d = (rr - ((hw + hh) * 0.5)).abs();
            let mut a = (-(d * d) / (2.0 * (ring_w * 1.6) * (ring_w * 1.6))).exp();
            let glow = (-(d * d) / (2.0 * glow_sigma * glow_sigma)).exp() * 0.45;
            a = (a + glow).min(1.0);
            if let Some((ws, we, wa, wf)) = wipe {
                a *= wipe_mask(sx, sy, ws, we, wa, wf);
            }
            a *= alpha0;
            let o = (py * w + px) * 4;
            if a > 0.002 {
                layer_buf[o] = 255;
                layer_buf[o + 1] = 255;
                layer_buf[o + 2] = 255;
                layer_buf[o + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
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
    let opacity = (t / 0.18).min(1.0) * ((1.0 - t) / 0.22).clamp(0.0, 1.0).min(1.0);
    if opacity <= 0.0 {
        return Ok(());
    }
    let w = r.w;
    let h = r.h;
    let k = r.k;
    let elapsed = elapsed_sec(layer, t_ms);
    let spin = effect(layer, "spin")
        .map(|e| prop(Some(e), "rpm", t, 0.0))
        .unwrap_or(0.0)
        * elapsed
        * std::f64::consts::TAU
        / 60.0;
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
            let ang = dy.atan2(dx) + spin + swirl * (1.0 - rr) * std::f64::consts::TAU * 1.5;
            let u = rr * ang.cos() * 0.5 + 0.5;
            let v = rr * ang.sin() * 0.5 + 0.5;
            let g = ((u * 0.65 + v * 0.55) * 1.1).clamp(0.0, 1.0);
            let pulse = 0.5 + 0.5 * (rr * 8.0 - elapsed * 4.0).sin();
            let core = (1.0 - rr).powi(2);
            let r_c = 0.10 + 0.28 * g * pulse + 0.22 * core;
            let g_c = (0.62 + 0.38 * g) * (0.80 + 0.20 * pulse) + 0.15 * core;
            let b_c = 0.30 + 0.45 * (1.0 - g) * 0.7 + 0.25 * core;
            layer_buf[o] = (r_c * 255.0).clamp(0.0, 255.0) as u8;
            layer_buf[o + 1] = (g_c * 255.0).clamp(0.0, 255.0) as u8;
            layer_buf[o + 2] = (b_c * 255.0).clamp(0.0, 255.0) as u8;
            layer_buf[o + 3] = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    composite_rgba(&mut r.main, &r.layer, w, h, blending_of(layer), 1.0);
    Ok(())
}

fn blend_pixel_screen(main: &mut [u8], idx: usize, src: [f64; 3], alpha: f64) {
    let o = idx * 3;
    for c in 0..3 {
        let s = (src[c] * alpha).clamp(0.0, 1.0);
        let d = main[o + c] as f64 / 255.0;
        let out = 1.0 - (1.0 - s) * (1.0 - d);
        main[o + c] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
    }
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

fn draw_line_overlay(r: &mut Renderer, t_ms: f64) {
    let w = r.w;
    let h = r.h;
    let k = r.k;
    let tt = t_ms / 1000.0;
    let mut segs = Vec::new();
    for i in 0..18 {
        let f = i as f64;
        let ang = (f * 0.37 + tt * 0.16).sin() * 1.25 + 0.25;
        let speed = 0.55 + 0.45 * (f * 1.7).cos().abs();
        let x = SCENE_W * (0.5 + 0.46 * (f * 0.71 + tt * 0.055 * speed).sin());
        let y = SCENE_H * (0.5 + 0.46 * (f * 1.13 + tt * 0.075 * speed).cos());
        let len = 130.0 + 230.0 * (f * 2.1).sin().abs();
        segs.push((
            x,
            y,
            x + ang.cos() * len,
            y + ang.sin() * len,
            0.045 + 0.045 * (f * 0.9).cos().abs(),
        ));
    }
    let radius_px = (k * 0.85).ceil() as i32;
    for (x0, y0, x1, y1, a0) in segs {
        let steps = (((x1 - x0).hypot(y1 - y0)) * k).ceil().max(1.0) as usize;
        for step in 0..=steps {
            let f = step as f64 / steps as f64;
            let x = (x0 + (x1 - x0) * f) * k;
            let y = (y0 + (y1 - y0) * f) * k;
            let xi = x.round() as i32;
            let yi = y.round() as i32;
            for oy in -radius_px..=radius_px {
                for ox in -radius_px..=radius_px {
                    let px = xi + ox;
                    let py = yi + oy;
                    if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
                        continue;
                    }
                    let d2 = (px as f64 - x).powi(2) + (py as f64 - y).powi(2);
                    let lim = if radius_px > 0 {
                        0.75 * radius_px as f64 * radius_px as f64
                    } else {
                        0.75
                    };
                    let a = clamp01(1.0 - d2 / lim) * a0;
                    if a > 0.002 {
                        blend_pixel_screen(
                            &mut r.main,
                            py as usize * w + px as usize,
                            [255.0, 255.0, 255.0],
                            a,
                        );
                    }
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
    glow: Option<(f64, f64)>,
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
    let bw = (bx1 - bx0).max(0) as usize;
    let bh = (by1 - by0).max(0) as usize;
    if bw == 0 || bh == 0 {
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
    if let Some((blur, glow_alpha)) = glow {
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
            box_blur_plane_full(&mut plane, pw as usize, ph as usize, sigma);
        }
        let dx = bx0 - pad;
        let dy = by0 - pad;
        for j in 0..ph {
            let y = dy + j;
            if y < 0 || y >= mh as i32 {
                continue;
            }
            for i in 0..pw {
                let x = dx + i;
                if x < 0 || x >= mw as i32 {
                    continue;
                }
                let a = plane[(j as usize) * (pw as usize) + i as usize] as f64 * glow_alpha;
                if a > 0.002 {
                    blend_pixel_normal(
                        main,
                        y as usize * mw + x as usize,
                        [255.0, 255.0, 255.0],
                        a,
                    );
                }
            }
        }
    }
    let data = main;
    for j in 0..bh {
        for i in 0..bw {
            let a = src[j * bw + i] as f64;
            if a <= 0.0 {
                continue;
            }
            let oi = (((by0 as usize + j) * mw) + (bx0 as usize + i)) * 3;
            let inv_a = 1.0 - a.min(1.0);
            for c in 0..3 {
                data[oi + c] = (color[c] as f64 * a + data[oi + c] as f64 * inv_a)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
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

fn draw_poem(r: &mut Renderer, embed: &Node, t_ms: f64) {
    if !active(embed, t_ms) {
        return;
    }
    let emb_ms = t_ms - start_ms(embed);
    let emb_loc = transform(embed, "location", 0.0, &[540.0, 960.0, 0.0]);
    let off_x = emb_loc.first().copied().unwrap_or(540.0) - SCENE_W * 0.5;
    let off_y = emb_loc.get(1).copied().unwrap_or(960.0) - SCENE_H * 0.5;
    let Some(inner) = child(embed, "scene") else {
        return;
    };
    for layer in inner.kids.iter().filter(|n| n.tag == "text") {
        if emb_ms < start_ms(layer) || emb_ms >= end_ms(layer) {
            continue;
        }
        let p = ((emb_ms - start_ms(layer)) / (end_ms(layer) - start_ms(layer)).max(1.0))
            .clamp(0.0, 1.0);
        let t_real = (emb_ms - start_ms(layer)) / 1000.0;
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
        let world_x = loc.first().copied().unwrap_or(540.0) + off_x;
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
                                r.glyph_pixels = 0;
                            }
                            r.glyph_pixels += pixels;
                            r.glyphs.insert(key, mask);
                        }
                        if let Some(mask) = r.glyphs.get(&key) {
                            let ratio = px / sprite as f64;
                            draw_glyph_rgb(
                                &mut r.main,
                                r.w,
                                r.h,
                                mask,
                                ratio,
                                x,
                                y,
                                m,
                                [0, 0, 0],
                                a,
                                glow,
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
                        draw_line_overlay(r, t_ms);
                    } else if photo_index(layer).is_some() {
                        draw_photo(r, layer, t_ms)?;
                    }
                } else if fill_type == "color" || fill_type == "gradient" {
                    let id = layer.attrs.get("id").map(String::as_str).unwrap_or("");
                    let has_lift = effect(layer, "lift").is_some();
                    if id == "9971397255034" {
                        continue;
                    }
                    if id == "9971397255031" {
                        draw_scatter(r, layer, t_ms);
                    } else if id == "9971397255029" {
                        draw_orb(r, layer, t_ms)?;
                    } else if id == "9971397255026" {
                        draw_ring(r, layer, t_ms)?;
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
            "text" => {}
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
