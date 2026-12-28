//! Huruf 3D bersama lyricmp/lyricam: glyph tekstur EM + word3d per huruf,
//! rotate urutan JS (yaw->pitch->roll), sheet, easing, follow.

use std::collections::HashMap;

use crate::glyph::GlyphCache;
use crate::raster::{Camera, Framebuffer, Texture, quad};
use crate::scene::canvas::{Canvas, Fill, rgb};

pub fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}
pub fn smoother(k: f32) -> f32 {
    let k = clamp01(k);
    k * k * k * (k * (k * 6.0 - 15.0) + 10.0)
}
pub fn ease_out(k: f32) -> f32 {
    1.0 - (1.0 - clamp01(k)).powi(3)
}
pub fn back_out(k: f32) -> f32 {
    let k = clamp01(k) - 1.0;
    1.0 + 2.7 * k * k * k + 1.7 * k * k
}
pub fn lerp(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}
pub fn rng(seed: u32) -> impl FnMut() -> f32 {
    let mut s = seed;
    move || {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        (s as f64 / 4294967296.0) as f32
    }
}
/// follow JS mp (span param) / am (span 0.5, geser 0.22 = 0.4*span lebih awal).
pub fn follow(keys: &[(f64, f32)], t: f64, span: f64) -> f32 {
    let mut v = keys.first().map(|k| k.1).unwrap_or(0.0);
    for i in 1..keys.len() {
        v += (keys[i].1 - keys[i - 1].1) * smoother(((t - keys[i].0 + span * 0.4) / span) as f32);
    }
    v
}
pub fn cap(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// rotate JS mp/am: yaw, lalu pitch, lalu roll.
pub fn rotate_js(v: [f32; 3], yaw: f32, pitch: f32, roll: f32) -> [f32; 3] {
    let (mut x, mut y, mut z) = (v[0], v[1], v[2]);
    let (c, s) = (yaw.cos(), yaw.sin());
    (x, z) = (x * c + z * s, -x * s + z * c);
    let (c, s) = (pitch.cos(), pitch.sin());
    (y, z) = (y * c - z * s, y * s + z * c);
    let (c, s) = (roll.cos(), roll.sin());
    [x * c - y * s, x * s + y * c, z]
}
pub fn basis_js(yaw: f32, pitch: f32, roll: f32) -> [[f32; 3]; 3] {
    [
        rotate_js([1.0, 0.0, 0.0], yaw, pitch, roll),
        rotate_js([0.0, 1.0, 0.0], yaw, pitch, roll),
        rotate_js([0.0, 0.0, 1.0], yaw, pitch, roll),
    ]
}
pub fn to_world_js(b: &[[f32; 3]; 3], x: f32, y: f32, z: f32) -> [f32; 3] {
    [
        b[0][0] * x + b[1][0] * y + b[2][0] * z,
        b[0][1] * x + b[1][1] * y + b[2][1] * z,
        b[0][2] * x + b[1][2] * y + b[2][2] * z,
    ]
}
pub fn make_camera_js(pose: [f32; 7], focal: f32, near: f32) -> Camera {
    let [x, y, z, yaw, pitch, roll, dist] = pose;
    let b = basis_js(yaw, pitch, roll);
    Camera {
        r: b[0],
        d: b[1],
        f: b[2],
        pos: [x - b[2][0] * dist, y - b[2][1] * dist, z - b[2][2] * dist],
        focal,
        near,
    }
}
pub fn cam_at(track: &[[f32; 7]], t: f64) -> [f32; 7] {
    if track.is_empty() {
        return [0.0; 7];
    }
    let x = (t * 120.0).clamp(0.0, track.len() as f64 - 1.001);
    let i = x.floor() as usize;
    let k = (x - i as f64) as f32;
    let a = track[i];
    let b = track[(i + 1).min(track.len() - 1)];
    let mut out = [0.0f32; 7];
    for c in 0..7 {
        out[c] = a[c] + (b[c] - a[c]) * k;
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlyphKind {
    Solid,
    Grain,
    Outline,
    FillStroke,
}

#[derive(Clone)]
pub struct LetterGlyph {
    pub tex: Texture,
    pub w: f32,
    pub h: f32,
    pub adv: f32,
}

/// Konfigurasi glyph per template.
#[derive(Clone, Copy)]
pub struct GlyphCfg {
    pub em: f32,
    pub pad: f32,
    pub h_mul: f32,
    /// lebar stroke outline (px EM); FillStroke memakai ini juga.
    pub stroke_w: f32,
}

pub struct Letters {
    pub cache: GlyphCache,
    glyphs: HashMap<(String, char, GlyphKind), LetterGlyph>,
    pub cfg: GlyphCfg,
}

impl Letters {
    pub fn new(cfg: GlyphCfg) -> Self {
        Self {
            cache: GlyphCache::new(cfg.em),
            glyphs: HashMap::new(),
            cfg,
        }
    }

    /// faux: lebar stroke faux-bold px EM (0 = tidak).
    pub fn glyph(&mut self, font: &str, ch: char, kind: GlyphKind, faux: f32) -> LetterGlyph {
        let key = (font.to_string(), ch, kind);
        if let Some(g) = self.glyphs.get(&key) {
            return g.clone();
        }
        let em = self.cfg.em;
        let adv = self.cache.adv(font, ch, em).unwrap_or(em * 0.5);
        let pad = self.cfg.pad;
        let w = adv.ceil() + pad * 2.0;
        let h = (em * self.cfg.h_mul).ceil() + pad;
        let mut c = Canvas::new(w as u32, h as u32);
        // textAlign center, textBaseline middle
        let (asc, desc) = self.cache.ascent_descent(font, em);
        let baseline = h / 2.0 + (asc + desc) / 2.0;
        let text = ch.to_string();
        let white = Fill::Color(rgb([255, 255, 255]));
        match kind {
            GlyphKind::Outline => {
                c.draw_text(
                    &mut self.cache,
                    font,
                    em,
                    &text,
                    w / 2.0,
                    baseline,
                    0.5,
                    0.0,
                    &white,
                    Some(self.cfg.stroke_w),
                );
            }
            GlyphKind::FillStroke => {
                c.draw_text(
                    &mut self.cache,
                    font,
                    em,
                    &text,
                    w / 2.0,
                    baseline,
                    0.5,
                    0.0,
                    &white,
                    Some(self.cfg.stroke_w),
                );
                c.draw_text(
                    &mut self.cache,
                    font,
                    em,
                    &text,
                    w / 2.0,
                    baseline,
                    0.5,
                    0.0,
                    &white,
                    None,
                );
            }
            _ => {
                c.draw_text_weight(
                    &mut self.cache,
                    font,
                    em,
                    &text,
                    w / 2.0,
                    baseline,
                    0.5,
                    0.0,
                    &white,
                    faux,
                );
            }
        }
        let tex = if kind == GlyphKind::Grain {
            // serat cetak JS: rng(ch+5), 2 draw per piksel ber-alpha
            let mut data = c.data().to_vec();
            let mut r = rng(ch as u32 + 5);
            for px in data.chunks_exact_mut(4) {
                if px[3] > 0 {
                    let v = 255.0 - (r() * r() * 150.0).floor();
                    let a = px[3] as f32 / 255.0;
                    px[0] = (v * a) as u8;
                    px[1] = (v * a) as u8;
                    px[2] = (v * a) as u8;
                }
            }
            crate::raster::texture_from_levels(mip_levels(c.width(), c.height(), data, 3))
        } else {
            c.to_texture_mips(3)
        };
        let g = LetterGlyph { tex, w, h, adv };
        self.glyphs.insert(key, g.clone());
        g
    }

    pub fn text_width(&mut self, font: &str, text: &str, size: f32, track: f32) -> f32 {
        text.chars()
            .map(|ch| {
                self.cache
                    .adv(font, ch, self.cfg.em)
                    .unwrap_or(self.cfg.em * 0.5)
                    * size
                    / self.cfg.em
                    + size * track
            })
            .sum()
    }

    /// measureText canvas pada ukuran px (untuk layout 2D).
    pub fn measure(&mut self, font: &str, text: &str, px: f32) -> f32 {
        text.chars()
            .map(|ch| self.cache.adv(font, ch, px).unwrap_or(px * 0.5))
            .sum()
    }
}

pub fn mip_levels(w: u32, h: u32, data: Vec<u8>, mips: u32) -> Vec<(u32, u32, Vec<u8>)> {
    let mut levels = vec![(w, h, data)];
    while (levels.len() as u32) < mips.max(1) {
        let (w, h, data) = levels.last().unwrap();
        if *w <= 16 || *h <= 16 {
            break;
        }
        let (nw, nh) = (w / 2, h / 2);
        let mut dst = vec![0u8; nw as usize * nh as usize * 4];
        for y in 0..nh {
            for x in 0..nw {
                let mut acc = [0u32; 4];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let o = (((y * 2 + dy) * w + x * 2 + dx) * 4) as usize;
                        for k in 0..4 {
                            acc[k] += data[o + k] as u32;
                        }
                    }
                }
                let o = ((y * nw + x) * 4) as usize;
                for k in 0..4 {
                    dst[o + k] = (acc[k] / 4) as u8;
                }
            }
        }
        levels.push((nw, nh, dst));
    }
    levels
}

/// sheet() JS mp: bidang datar di (x,y,z) sudut angle/yaw/pitch.
#[allow(clippy::too_many_arguments)]
pub fn sheet(
    fb: &mut Framebuffer,
    cam: &Camera,
    tex: &Texture,
    x: f32,
    y: f32,
    z: f32,
    w: f32,
    h: f32,
    angle: f32,
    yaw: f32,
    pitch: f32,
    alpha: f32,
    tint: [u8; 3],
) {
    quad(
        fb,
        cam,
        tex,
        [x, y, z],
        rotate_js([w / 2.0, 0.0, 0.0], yaw, pitch, angle),
        rotate_js([0.0, h / 2.0, 0.0], yaw, pitch, angle),
        alpha,
        tint,
        0.0,
        1.0,
    );
}
