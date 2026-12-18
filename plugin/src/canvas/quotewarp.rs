//! Kartu quote: teks tebal di kiri dengan efek perspektif, karakter di kanan.

use std::io::Cursor;
use std::sync::Mutex;

use ab_glyph::{Font, FontArc, PxScale, PxScaleFont, ScaleFont, point};
use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageOutputFormat, Rgba, RgbaImage};
use oktz_plugin_api::{Ctx, IncomingKind, MediaSource, Reply, plugin};

const ARCHIVO: &[u8] = include_bytes!("../../../assets/fonts/ArchivoBlack-Regular.ttf");
const BASE_SIZE: f32 = 110.0;
const MAX_MASK_PX: u64 = 16_000_000;
const MAX_CHAR_PX: u64 = 12_000_000;
const CHAR_MAX_SIDE: u32 = 1600;

static RENDER_LOCK: Mutex<()> = Mutex::new(());

type Pt = (f64, f64);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
struct Params {
    text: String,
    font: String,
    canvas: (u32, u32),
    bg: [u8; 3],
    color: [u8; 3],
    squeeze: f64,
    fore: f64,
    near: Side,
    align: Align,
    line_gap: f32,
    wrap_em: f32,
    char_h: f32,
    char_dx: f32,
    char_dy: f32,
    char_front: bool,
    mirror: bool,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            text: String::new(),
            font: "archivo".into(),
            canvas: (1080, 1080),
            bg: [255, 255, 255],
            color: [0, 0, 0],
            squeeze: 0.70,
            fore: 0.457,
            near: Side::Left,
            align: Align::Center,
            line_gap: 1.0,
            wrap_em: 10.0,
            char_h: 1.0,
            char_dx: 0.0,
            char_dy: 0.0,
            char_front: true,
            mirror: false,
        }
    }
}

fn help(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.quotewarp.kc847e70378",
        &[
            ("p0", &format!("{}", prefix)),
            ("p1", &format!("{}", prefix)),
        ],
    )
}

fn parse_hex(s: &str) -> Result<[u8; 3], String> {
    let s = s.trim_start_matches('#');
    let full: String = match s.len() {
        3 => s.chars().flat_map(|c| [c, c]).collect(),
        6 => s.to_string(),
        _ => {
            return Err(crate::common::i18n_tr_fill(
                "plugins.quotewarp.kc83afd7ba8",
                &[("p0", &format!("{}", s))],
            ));
        }
    };
    let n = u32::from_str_radix(&full, 16).map_err(|_| {
        crate::common::i18n_tr_fill(
            "plugins.quotewarp.kc83afd7ba8",
            &[("p0", &format!("{}", s))],
        )
    })?;
    Ok([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

fn parse_num(k: &str, v: &str) -> Result<f32, String> {
    let n = v.replace(',', ".").parse::<f32>().map_err(|_| {
        crate::common::i18n_tr_fill(
            "plugins.quotewarp.ka16d97fffb",
            &[("p0", &format!("{}", k))],
        )
    })?;
    if n.is_finite() {
        Ok(n)
    } else {
        Err(crate::common::i18n_tr_fill(
            "plugins.quotewarp.ka16d97fffb",
            &[("p0", &format!("{}", k))],
        ))
    }
}

fn parse_flag(v: &str) -> bool {
    matches!(v, "1" | "ya" | "on" | "true" | "y")
}

fn parse(input: &str) -> Result<Params, String> {
    let mut p = Params::default();
    let mut lines: Vec<String> = Vec::new();
    for raw in input.lines() {
        let mut words: Vec<String> = Vec::new();
        for tok in raw.split_whitespace() {
            let norm = tok.replace(['\u{2014}', '\u{2013}'], "--");
            let Some((k, v)) = norm.strip_prefix("--").and_then(|kv| kv.split_once('=')) else {
                words.push(tok.to_string());
                continue;
            };
            let k = k.to_ascii_lowercase();
            let v_asal = v;
            let v = v.to_ascii_lowercase();
            let (k, v) = (k.as_str(), v.as_str());
            match k {
                "font" => p.font = v_asal.to_string(),
                "squeeze" => p.squeeze = f64::from(parse_num(k, v)?.clamp(0.3, 1.0)),
                "fore" => p.fore = f64::from(parse_num(k, v)?.clamp(0.2, 1.0)),
                "gap" => p.line_gap = parse_num(k, v)?.clamp(0.6, 1.6),
                "wrap" => p.wrap_em = parse_num(k, v)?.clamp(0.0, 40.0),
                "char" => p.char_h = parse_num(k, v)?.clamp(0.1, 1.5),
                "cdx" => p.char_dx = parse_num(k, v)?.clamp(-0.5, 0.5),
                "cdy" => p.char_dy = parse_num(k, v)?.clamp(-0.5, 0.5),
                "front" => p.char_front = parse_flag(v),
                "mirror" => p.mirror = parse_flag(v),
                "color" => p.color = parse_hex(v)?,
                "bg" => p.bg = parse_hex(v)?,
                "side" => {
                    p.near = match v {
                        "kiri" | "left" => Side::Left,
                        "kanan" | "right" => Side::Right,
                        _ => return Err("side: kiri atau kanan".into()),
                    }
                }
                "align" => {
                    p.align = match v {
                        "kiri" | "left" => Align::Left,
                        "tengah" | "center" => Align::Center,
                        "kanan" | "right" => Align::Right,
                        _ => return Err("align: kiri, tengah, atau kanan".into()),
                    }
                }
                "canvas" => {
                    let (a, b) = v.split_once('x').ok_or("canvas: contoh 1080x1080")?;
                    let w: u32 = a.parse().map_err(|_| "canvas: contoh 1080x1080")?;
                    let h: u32 = b.parse().map_err(|_| "canvas: contoh 1080x1080")?;
                    p.canvas = (w.clamp(256, 1600), h.clamp(256, 1600));
                }
                _ => {
                    return Err(crate::common::i18n_tr_fill(
                        "plugins.quotewarp.k2606e1d217",
                        &[("p0", &format!("{}", k))],
                    ));
                }
            }
        }
        lines.push(words.join(" "));
    }
    let joined = lines.join("\n");
    let text = joined
        .split(['|', '\n'])
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string();
    if text.is_empty() {
        return Err("teks kosong".into());
    }
    p.text = text;
    Ok(p)
}

#[derive(Clone)]
struct Mask {
    w: u32,
    h: u32,
    data: Vec<u8>,
}

impl Mask {
    fn new(w: u32, h: u32) -> Self {
        Mask {
            w,
            h,
            data: vec![0; w as usize * h as usize],
        }
    }

    fn sample(&self, x: f64, y: f64) -> f64 {
        let fx = x - 0.5;
        let fy = y - 0.5;
        let x0 = fx.floor();
        let y0 = fy.floor();
        let tx = fx - x0;
        let ty = fy - y0;
        let (x0, y0) = (x0 as i64, y0 as i64);
        let at = |xx: i64, yy: i64| -> f64 {
            if xx < 0 || yy < 0 || xx >= i64::from(self.w) || yy >= i64::from(self.h) {
                0.0
            } else {
                f64::from(self.data[yy as usize * self.w as usize + xx as usize])
            }
        };
        let top = at(x0, y0) * (1.0 - tx) + at(x0 + 1, y0) * tx;
        let bot = at(x0, y0 + 1) * (1.0 - tx) + at(x0 + 1, y0 + 1) * tx;
        top * (1.0 - ty) + bot * ty
    }
}

fn perspective_quad(x: f64, y: f64, w: f64, h: f64, squeeze: f64, near: Side) -> [Pt; 4] {
    let inset = h * (1.0 - squeeze.clamp(0.2, 1.0)) / 2.0;
    match near {
        Side::Left => [
            (x, y),
            (x + w, y + inset),
            (x + w, y + h - inset),
            (x, y + h),
        ],
        Side::Right => [
            (x, y + inset),
            (x + w, y),
            (x + w, y + h),
            (x, y + h - inset),
        ],
    }
}

fn solve_homography(from: [Pt; 4], to: [Pt; 4]) -> Option<[f64; 9]> {
    let mut m = [[0f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = from[i];
        let (u, v) = to[i];
        m[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        m[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    for col in 0..8 {
        let mut piv = col;
        for r in col + 1..8 {
            if m[r][col].abs() > m[piv][col].abs() {
                piv = r;
            }
        }
        if m[piv][col].abs() < 1e-9 {
            return None;
        }
        m.swap(col, piv);
        let d = m[col][col];
        for c in col..9 {
            m[col][c] /= d;
        }
        let row = m[col];
        for r in 0..8 {
            if r != col {
                let f = m[r][col];
                if f != 0.0 {
                    for c in col..9 {
                        m[r][c] -= f * row[c];
                    }
                }
            }
        }
    }
    let mut h = [0f64; 9];
    for i in 0..8 {
        h[i] = m[i][8];
    }
    h[8] = 1.0;
    Some(h)
}

fn warp_mask(src: &Mask, quad: [Pt; 4], out_w: u32, out_h: u32) -> Option<Mask> {
    let sw = f64::from(src.w);
    let sh = f64::from(src.h);
    let inv = solve_homography(quad, [(0.0, 0.0), (sw, 0.0), (sw, sh), (0.0, sh)])?;
    let lo = |f: fn(&Pt) -> f64| quad.iter().map(f).fold(f64::INFINITY, f64::min);
    let hi = |f: fn(&Pt) -> f64| quad.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
    let min_x = lo(|p| p.0).floor().max(0.0) as u32;
    let max_x = hi(|p| p.0).ceil().min(f64::from(out_w)) as u32;
    let min_y = lo(|p| p.1).floor().max(0.0) as u32;
    let max_y = hi(|p| p.1).ceil().min(f64::from(out_h)) as u32;
    let mut out = Mask::new(out_w, out_h);
    for y in min_y..max_y {
        let row = y as usize * out_w as usize;
        for x in min_x..max_x {
            let px = f64::from(x) + 0.5;
            let py = f64::from(y) + 0.5;
            let wd = inv[6] * px + inv[7] * py + inv[8];
            if wd.abs() < 1e-12 {
                continue;
            }
            let sx = (inv[0] * px + inv[1] * py + inv[2]) / wd;
            let sy = (inv[3] * px + inv[4] * py + inv[5]) / wd;
            if sx < -1.0 || sy < -1.0 || sx > sw + 1.0 || sy > sh + 1.0 {
                continue;
            }
            out.data[row + x as usize] = src.sample(sx, sy).round().clamp(0.0, 255.0) as u8;
        }
    }
    Some(out)
}

type Scaled<'a> = PxScaleFont<&'a FontArc>;

fn line_width(f: &Scaled, s: &str) -> f32 {
    let mut w = 0.0;
    let mut prev = None;
    for c in s.chars() {
        let id = f.glyph_id(c);
        if let Some(p) = prev {
            w += f.kern(p, id);
        }
        w += f.h_advance(id);
        prev = Some(id);
    }
    w
}

fn wrap_lines(f: &Scaled, text: &str, max: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        if max <= 0.0 {
            lines.push(para.trim().to_string());
            continue;
        }
        let mut cur = String::new();
        for word in para.split_whitespace() {
            if cur.is_empty() {
                cur = word.to_string();
                continue;
            }
            let cand = format!("{cur} {word}");
            if line_width(f, &cand) <= max {
                cur = cand;
            } else {
                lines.push(std::mem::replace(&mut cur, word.to_string()));
            }
        }
        lines.push(cur);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

fn render_text_mask(font: &FontArc, p: &Params) -> Result<Mask, String> {
    let ss = 2.0f32;
    let scale = PxScale::from(BASE_SIZE * ss);
    let f = font.as_scaled(scale);
    let lines = wrap_lines(&f, &p.text, p.wrap_em * BASE_SIZE * ss);
    if lines.is_empty() || lines.iter().all(|l| l.is_empty()) {
        return Err("teks kosong".into());
    }
    let line_h = f.ascent() - f.descent();
    let pitch = line_h * p.line_gap;
    let widths: Vec<f32> = lines.iter().map(|l| line_width(&f, l)).collect();
    let max_w = widths.iter().cloned().fold(0.0, f32::max);
    let pad = (BASE_SIZE * ss * 0.05).ceil();
    let w = (max_w + 2.0 * pad).ceil() as u32;
    let h = (pitch * (lines.len() - 1) as f32 + line_h + 2.0 * pad).ceil() as u32;
    if u64::from(w) * u64::from(h) > MAX_MASK_PX {
        return Err("teks terlalu panjang".into());
    }
    let mut mask = Mask::new(w, h);
    for (i, line) in lines.iter().enumerate() {
        let x0 = match p.align {
            Align::Left => pad,
            Align::Center => pad + (max_w - widths[i]) / 2.0,
            Align::Right => pad + max_w - widths[i],
        };
        let baseline = pad + i as f32 * pitch + f.ascent();
        let mut x = x0;
        let mut prev = None;
        for c in line.chars() {
            let id = f.glyph_id(c);
            if let Some(pv) = prev {
                x += f.kern(pv, id);
            }
            let glyph = id.with_scale_and_position(scale, point(x, baseline));
            x += f.h_advance(id);
            prev = Some(id);
            if let Some(og) = font.outline_glyph(glyph) {
                let b = og.px_bounds();
                let bx = b.min.x.floor() as i32;
                let by = b.min.y.floor() as i32;
                og.draw(|gx, gy, cov| {
                    let px = bx + gx as i32;
                    let py = by + gy as i32;
                    if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                        let idx = py as usize * w as usize + px as usize;
                        let v = u16::from(mask.data[idx]) + (cov * 255.0) as u16;
                        mask.data[idx] = v.min(255) as u8;
                    }
                });
            }
        }
    }
    Ok(mask)
}

fn paint_text(canvas: &mut RgbaImage, mask: &Mask, color: [u8; 3]) {
    for (px, &a) in canvas.pixels_mut().zip(mask.data.iter()) {
        if a == 0 {
            continue;
        }
        let a = u32::from(a);
        for c in 0..3 {
            px.0[c] =
                ((u32::from(px.0[c]) * (255 - a) + u32::from(color[c]) * a + 127) / 255) as u8;
        }
    }
}

fn place_character(canvas: &mut RgbaImage, img: &RgbaImage, p: &Params) {
    let (cw, ch) = (canvas.width() as f32, canvas.height() as f32);
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let mut h = ch * p.char_h;
    let mut w = iw * h / ih;
    if w > cw * 0.65 {
        w = cw * 0.65;
        h = ih * w / iw;
    }
    let resized = imageops::resize(
        img,
        (w as u32).max(1),
        (h as u32).max(1),
        FilterType::CatmullRom,
    );
    let off_x = p.char_dx * cw;
    let y = (ch - h + p.char_dy * ch) as i64;
    let x = if p.mirror { off_x } else { cw - w - off_x };
    imageops::overlay(canvas, &resized, x as i64, y);
}

fn flip(s: Side) -> Side {
    match s {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
    }
}

fn render(font: &FontArc, p: &Params, character: Option<&RgbaImage>) -> Result<RgbaImage, String> {
    let (cw, ch) = p.canvas;
    let (cwf, chf) = (f64::from(cw), f64::from(ch));
    let mut canvas = RgbaImage::from_pixel(cw, ch, Rgba([p.bg[0], p.bg[1], p.bg[2], 255]));
    let mask = render_text_mask(font, p)?;

    let (box_x, box_y, box_w, box_h) = (0.0278 * cwf, 0.0047 * chf, 0.491 * cwf, 1.010 * chf);
    let (mw, mh) = (f64::from(mask.w), f64::from(mask.h));
    let k = (box_h / mh).min(box_w / (mw * p.fore));
    let (rw, rh) = (mw * k * p.fore, mh * k);
    let ry = box_y + (box_h - rh) / 2.0;
    let (rx, near) = if p.mirror {
        let bx = cwf - box_x - box_w;
        (bx + box_w - rw, flip(p.near))
    } else {
        (box_x, p.near)
    };
    let quad = perspective_quad(rx, ry, rw, rh, p.squeeze, near);
    let warped = warp_mask(&mask, quad, cw, ch).ok_or("quad tidak valid")?;

    match (character, p.char_front) {
        (Some(img), false) => {
            place_character(&mut canvas, img, p);
            paint_text(&mut canvas, &warped, p.color);
        }
        (Some(img), true) => {
            paint_text(&mut canvas, &warped, p.color);
            place_character(&mut canvas, img, p);
        }
        (None, _) => paint_text(&mut canvas, &warped, p.color),
    }
    Ok(canvas)
}

fn decode_character(bytes: &[u8]) -> Result<RgbaImage, String> {
    let (w, h) = oktz_plugin_api::gambar::dimensi(bytes)?;
    if u64::from(w) * u64::from(h) > MAX_CHAR_PX {
        return Err(crate::common::i18n_tr_fill(
            "plugins.quotewarp.k4acbb42afc",
            &[("p0", &format!("{}", w)), ("p1", &format!("{}", h))],
        ));
    }
    let img = image::load_from_memory(bytes).map_err(|e| {
        crate::common::i18n_tr_fill(
            "plugins.quotewarp.ka77cef578a",
            &[("p0", &format!("{}", e))],
        )
    })?;
    let img = if w.max(h) > CHAR_MAX_SIDE {
        img.resize(CHAR_MAX_SIDE, CHAR_MAX_SIDE, FilterType::CatmullRom)
    } else {
        img
    };
    Ok(img.to_rgba8())
}

fn encode_jpeg(img: RgbaImage) -> Result<Vec<u8>, String> {
    let mut buf = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(img).to_rgb8())
        .write_to(&mut buf, ImageOutputFormat::Jpeg(90))
        .map_err(|e| {
            crate::common::i18n_tr_fill(
                "plugins.quotewarp.kb8ce3f4312",
                &[("p0", &format!("{}", e))],
            )
        })?;
    Ok(buf.into_inner())
}

fn load_font(ctx: &Ctx, name: &str) -> Result<FontArc, String> {
    if name.eq_ignore_ascii_case("archivo") {
        return FontArc::try_from_slice(ARCHIVO).map_err(|e| e.to_string());
    }
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(ctx.tr_fill("plugins.quotewarp.k0c3586f8af", &[("p0", name)]));
    }
    for ext in ["ttf", "otf"] {
        if let Ok(bytes) = ctx
            .berkas()
            .baca(&format!("assets/fonts/quote/{name}.{ext}"))
        {
            return FontArc::try_from_vec(bytes).map_err(|_| format!("font {name} rusak"));
        }
    }
    Err(ctx.tr_fill("plugins.quotewarp.ka476e7f677", &[("p0", name)]))
}

fn ambil_gambar(ctx: &Ctx) -> Option<Result<Vec<u8>, String>> {
    if ctx.quoted().is_some_and(|q| q.kind.is_image()) {
        return Some(ctx.download_quoted_media().map_err(|e| e.message));
    }
    if ctx.is_media_kind(IncomingKind::Image) {
        return Some(ctx.download_media().map_err(|e| e.message));
    }
    None
}

#[plugin(
    name = "quotewarp",
    alias = ["qwarp", "quotepersp", "kutipwarp"],
    category = "canvas",
    description = "Quote teks perspektif di kiri dengan karakter di kanan",
    usage = ".quotewarp <teks> (reply/kirim gambar karakter)",
    example = ".quotewarp Kesunyian mengajarkan | sesuatu yang tidak mampu diajarkan keramaian",
    cooldown = 8,
    energi = 2,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn quotewarp(ctx: Ctx) -> Reply {
    let input = ctx.text.trim();
    if input.is_empty() {
        return Reply::text(help(&ctx.prefix));
    }
    let params = match parse(input) {
        Ok(p) => p,
        Err(e) => {
            return Reply::text(format!("❌ {e}\n\n{}", help(&ctx.prefix))).with_reaction("❌");
        }
    };
    let font = match load_font(&ctx, &params.font) {
        Ok(f) => f,
        Err(e) => return Reply::text(format!("❌ {e}")).with_reaction("❌"),
    };
    let character_bytes = match ambil_gambar(&ctx) {
        None => None,
        Some(Err(_)) => {
            return Reply::text(ctx.tr("plugins.quotewarp.k7471e81093").to_string())
                .with_reaction("❌");
        }
        Some(Ok(bytes)) => Some(bytes),
    };

    let _guard = RENDER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let character = match character_bytes {
        None => None,
        Some(bytes) => match decode_character(&bytes) {
            Ok(img) => Some(img),
            Err(e) => return Reply::text(format!("❌ {e}")).with_reaction("❌"),
        },
    };
    let jpeg = render(&font, &params, character.as_ref()).and_then(encode_jpeg);
    match jpeg {
        Ok(bytes) => Reply::image(MediaSource::bytes(bytes).with_mimetype("image/jpeg"), "")
            .with_reaction("✅"),
        Err(e) if e == "teks terlalu panjang" => {
            Reply::text(ctx.tr("plugins.quotewarp.k005160afef").to_string()).with_reaction("❌")
        }
        Err(_) => Reply::text(crate::common::error_template(&ctx)).with_reaction("☢"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{
        IncomingMedia, MediaError, MediaFetch, MediaOrigin, QuotedKind, QuotedMessage,
    };
    use std::sync::Arc;

    const ME: &str = "628111@s.whatsapp.net";

    #[derive(Debug)]
    struct MediaStub(Result<Vec<u8>, MediaError>);

    impl MediaFetch for MediaStub {
        fn download(&self, _: MediaOrigin) -> Result<Vec<u8>, MediaError> {
            self.0.clone()
        }
    }

    fn ctx(text: &str) -> Ctx {
        Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "quotewarp".into(),
            text: text.into(),
            ..Ctx::default()
        }
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, Rgba([200, 30, 30, 255]));
        let mut buf = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, ImageOutputFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    fn text_of(r: &Reply) -> String {
        r.without_mutations().text_body().unwrap_or("").to_string()
    }

    fn reaction_of(r: &Reply) -> Option<&str> {
        match r {
            Reply::Mutate { reply, .. } => reaction_of(reply),
            Reply::Reaction { emoji, .. } => Some(emoji.as_str()),
            _ => None,
        }
    }

    fn image_bytes(r: &Reply) -> Vec<u8> {
        let mut cur = r;
        loop {
            match cur {
                Reply::Mutate { reply, .. } | Reply::Reaction { reply, .. } => cur = reply,
                Reply::Image {
                    media: Some(MediaSource::Bytes { data, .. }),
                    ..
                } => return data.to_vec(),
                other => panic!("bukan gambar: {other:?}"),
            }
        }
    }

    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() < eps
    }

    #[test]
    fn registers_with_expected_config() {
        let meta = oktz_plugin_api::find("quotewarp").unwrap().meta.clone();
        assert_eq!(meta.category, "canvas");
        assert_eq!(meta.alias, ["qwarp", "quotepersp", "kutipwarp"]);
        assert_eq!(meta.cooldown, 8);
        assert_eq!(meta.energi, 2);
        assert!(!meta.is_owner && !meta.is_group && !meta.is_private);
        for a in ["qwarp", "quotepersp", "kutipwarp"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "quotewarp");
        }
    }

    #[test]
    fn empty_input_shows_help() {
        let r = quotewarp(ctx("   "));
        assert_eq!(text_of(&r), help("."));
        assert_eq!(reaction_of(&r), None);
    }

    #[test]
    fn parses_text_options_and_pipe_breaks() {
        let p =
            parse("Halo dunia | baris dua --squeeze=0,6 --color=#ff0000 --font=Archivo").unwrap();
        assert_eq!(p.text, "Halo dunia\nbaris dua");
        assert!(close(p.squeeze, 0.6, 1e-6));
        assert_eq!(p.color, [255, 0, 0]);
        assert_eq!(p.font, "Archivo");
    }

    #[test]
    fn accepts_em_dash_from_phone_keyboards() {
        let p = parse("tes \u{2014}side=kanan \u{2014}mirror=1").unwrap();
        assert_eq!(p.near, Side::Right);
        assert!(p.mirror);
    }

    #[test]
    fn rejects_unknown_option_empty_text_and_nan() {
        assert!(parse("tes --foo=1").is_err());
        assert!(parse("--squeeze=0.5").is_err());
        assert!(parse("tes --squeeze=nan").is_err());
        assert!(parse("tes --color=zzz").is_err());
    }

    #[test]
    fn bad_option_replies_with_error_and_cross() {
        let r = quotewarp(ctx("tes --foo=1"));
        assert!(text_of(&r).starts_with("❌ opsi tidak dikenal: foo"));
        assert_eq!(reaction_of(&r), Some("❌"));
    }

    #[test]
    fn custom_font_from_berkas_is_loaded() {
        let c = ctx("Halo --font=Uji");
        c.berkas()
            .tulis("assets/fonts/quote/Uji.ttf", ARCHIVO)
            .unwrap();
        let r = quotewarp(c);
        assert_eq!(reaction_of(&r), Some("✅"));
    }

    #[test]
    fn unknown_font_is_refused() {
        let r = quotewarp(ctx("tes --font=tidakada"));
        assert!(text_of(&r).contains("tidakada"));
        assert_eq!(reaction_of(&r), Some("❌"));
        let r = quotewarp(ctx("tes --font=../x"));
        assert_eq!(reaction_of(&r), Some("❌"));
    }

    #[test]
    fn reference_quad_matches_measured_corners() {
        let q = perspective_quad(30.0, 5.0, 530.0, 1085.0, 0.70, Side::Left);
        assert_eq!(q[0], (30.0, 5.0));
        assert_eq!(q[3], (30.0, 1090.0));
        assert!(close(q[1].1, 167.75, 1e-9));
        assert!(close(q[2].1, 927.25, 1e-9));
    }

    #[test]
    fn homography_maps_corners_exactly() {
        let src = [(0.0, 0.0), (120.0, 0.0), (120.0, 90.0), (0.0, 90.0)];
        let dst = perspective_quad(30.0, 5.0, 530.0, 1085.0, 0.70, Side::Left);
        let h = solve_homography(src, dst).unwrap();
        for i in 0..4 {
            let w = h[6] * src[i].0 + h[7] * src[i].1 + h[8];
            let x = (h[0] * src[i].0 + h[1] * src[i].1 + h[2]) / w;
            let y = (h[3] * src[i].0 + h[4] * src[i].1 + h[5]) / w;
            assert!(
                close(x, dst[i].0, 1e-6) && close(y, dst[i].1, 1e-6),
                "corner {i}"
            );
        }
    }

    #[test]
    fn degenerate_quad_is_rejected() {
        let src = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        assert!(solve_homography(src, [(5.0, 5.0); 4]).is_none());
    }

    #[test]
    fn warped_area_equals_trapezoid_area() {
        let src = Mask {
            w: 100,
            h: 100,
            data: vec![255; 10_000],
        };
        let (x, y, w, h, s) = (50.0, 20.0, 300.0, 400.0, 0.6);
        let out = warp_mask(&src, perspective_quad(x, y, w, h, s, Side::Left), 500, 500).unwrap();
        let area: f64 = out.data.iter().map(|&v| f64::from(v) / 255.0).sum();
        let expect = w * h * (1.0 + s) / 2.0;
        assert!(
            (area - expect).abs() / expect < 0.005,
            "area {area} vs {expect}"
        );
    }

    #[test]
    fn quad_outside_canvas_is_clipped_without_panic() {
        let src = Mask {
            w: 50,
            h: 50,
            data: vec![255; 2500],
        };
        let q = perspective_quad(30.0, -40.0, 530.0, 1085.0, 0.70, Side::Left);
        let out = warp_mask(&src, q, 600, 600).unwrap();
        assert_eq!(out.data.len(), 600 * 600);
        assert!(out.data.iter().any(|&v| v > 0));
    }

    #[test]
    fn text_only_renders_a_jpeg_with_ink_and_perspective() {
        let r = quotewarp(ctx(
            "Kesunyian mengajarkan | sesuatu yang tidak mampu --wrap=14 --align=kiri",
        ));
        assert_eq!(reaction_of(&r), Some("✅"));
        let bytes = image_bytes(&r);
        assert_eq!(&bytes[..2], &[0xFF, 0xD8]);
        let img = image::load_from_memory(&bytes).unwrap().to_rgb8();
        assert_eq!(img.dimensions(), (1080, 1080));
        let ink = |x0: u32, x1: u32| {
            (0..1080u32)
                .filter(|&y| (x0..x1).any(|x| img.get_pixel(x, y).0[0] < 100))
                .count()
        };
        assert!(
            ink(30, 120) > ink(440, 530),
            "sisi kiri harus lebih tinggi dari kanan"
        );
    }

    #[test]
    fn character_from_reply_is_placed_on_the_right() {
        let mut c = ctx("Halo");
        c.quoted = Some(QuotedMessage {
            id: "x".into(),
            sender: ME.into(),
            chat: ME.into(),
            text: String::new(),
            kind: QuotedKind::Image,
            mimetype: Some("image/png".into()),
            file_name: None,
            from_me: false,
            timestamp: 0,
        });
        c.media_fetch = Arc::new(MediaStub(Ok(png(200, 400))));
        let r = quotewarp(c);
        assert_eq!(reaction_of(&r), Some("✅"));
        let img = image::load_from_memory(&image_bytes(&r)).unwrap().to_rgb8();
        let p = img.get_pixel(900, 900).0;
        assert!(
            p[0] > 150 && p[1] < 90 && p[2] < 90,
            "karakter merah di kanan bawah: {p:?}"
        );
    }

    #[test]
    fn character_from_caption_image_works_and_failure_is_reported() {
        let mut c = ctx("Halo");
        c.media = Some(IncomingMedia {
            kind: IncomingKind::Image,
            mimetype: Some("image/png".into()),
            file_name: None,
            caption: String::new(),
        });
        c.media_fetch = Arc::new(MediaStub(Ok(png(64, 64))));
        assert_eq!(reaction_of(&quotewarp(c.clone())), Some("✅"));
        c.media_fetch = Arc::new(MediaStub(Err(MediaError {
            message: "cdn mati".into(),
        })));
        let r = quotewarp(c);
        assert_eq!(text_of(&r), "❌ Gagal mengunduh gambar karakter");
        assert_eq!(reaction_of(&r), Some("❌"));
    }

    #[test]
    fn garbage_image_bytes_do_not_panic() {
        let mut c = ctx("Halo");
        c.media = Some(IncomingMedia {
            kind: IncomingKind::Image,
            mimetype: None,
            file_name: None,
            caption: String::new(),
        });
        c.media_fetch = Arc::new(MediaStub(Ok(b"bukan gambar".to_vec())));
        assert_eq!(reaction_of(&quotewarp(c)), Some("❌"));
    }

    #[test]
    fn huge_text_is_refused_not_rendered() {
        let r = quotewarp(ctx(&"kata ".repeat(5000)));
        assert_eq!(reaction_of(&r), Some("❌"));
        assert!(text_of(&r).contains("Teks terlalu panjang"));
    }

    #[test]
    fn right_side_option_flips_perspective() {
        let r = quotewarp(ctx(
            "Kesunyian mengajarkan | sesuatu yang tidak mampu --wrap=14 --align=kiri --side=kanan",
        ));
        let img = image::load_from_memory(&image_bytes(&r)).unwrap().to_rgb8();
        let ink = |x0: u32, x1: u32| {
            (0..1080u32)
                .filter(|&y| (x0..x1).any(|x| img.get_pixel(x, y).0[0] < 100))
                .count()
        };
        assert!(ink(440, 530) > ink(30, 120));
    }
}
