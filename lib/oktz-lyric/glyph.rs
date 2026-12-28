use std::collections::HashMap;

use ab_glyph::{Font, FontVec, OutlineCurve, PxScale, ScaleFont, point};
use image::RgbaImage;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::fonts::{cjk_font_bytes, font_bytes};
use crate::raster::{Texture, texture_from_rgba};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlyphStyle {
    Solid,
    Outline,
    Grain,
}

#[derive(Debug, Clone)]
pub struct Glyph {
    pub tex: Texture,
    pub adv: f32,
    pub ox: f32,
    pub oy: f32,
}

pub struct GlyphCache {
    fonts: HashMap<String, FontVec>,
    fallback: Option<FontVec>,
    fallback_tried: bool,
    glyphs: HashMap<(String, char, GlyphStyle, u32), Glyph>,
    masks: HashMap<(String, char, u32, u32, i32), GlyphMask>,
    em: f32,
}

fn rasterize(font: &FontVec, ch: char, px: f32, style: GlyphStyle) -> (Option<RgbaImage>, f32) {
    let scale = PxScale::from(px);
    let scaled = font.as_scaled(scale);
    let gid = font.glyph_id(ch);
    let adv = scaled.h_advance(gid);
    if ch.is_whitespace() {
        return (Some(RgbaImage::new(1, 1)), adv);
    }
    if gid.0 == 0 {
        return (None, adv);
    }
    let Some(outline) = font.outline(gid) else {
        return (None, adv);
    };
    let sf = scaled.scale_factor();
    let bounds = outline.px_bounds(sf, point(0.0, 0.0));
    let pad = 4.0f32;
    let w = (bounds.width().ceil() as u32 + pad as u32 * 2).max(1);
    let h = (bounds.height().ceil() as u32 + pad as u32 * 2).max(1);
    let map = |p: ab_glyph::Point| -> (f32, f32) {
        (
            p.x * sf.horizontal - bounds.min.x + pad,
            p.y * -sf.vertical - bounds.min.y + pad,
        )
    };
    let mut pb = PathBuilder::new();
    let mut current: Option<(f32, f32)> = None;
    for curve in &outline.curves {
        match curve {
            OutlineCurve::Line(p0, p1) => {
                let a = map(*p0);
                let b = map(*p1);
                if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01) {
                    pb.move_to(a.0, a.1);
                }
                pb.line_to(b.0, b.1);
                current = Some(b);
            }
            OutlineCurve::Quad(p0, p1, p2) => {
                let a = map(*p0);
                let b = map(*p1);
                let c = map(*p2);
                if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01) {
                    pb.move_to(a.0, a.1);
                }
                pb.quad_to(b.0, b.1, c.0, c.1);
                current = Some(c);
            }
            OutlineCurve::Cubic(p0, p1, p2, p3) => {
                let a = map(*p0);
                let b = map(*p1);
                let c = map(*p2);
                let d = map(*p3);
                if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01) {
                    pb.move_to(a.0, a.1);
                }
                pb.cubic_to(b.0, b.1, c.0, c.1, d.0, d.1);
                current = Some(d);
            }
        }
    }
    let mut pix = match Pixmap::new(w, h) {
        Some(p) => p,
        None => return (None, adv),
    };
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 255, 255, 255);
        if style == GlyphStyle::Outline {
            let mut stroke = tiny_skia::Stroke::default();
            stroke.width = (px * 0.04).max(1.5);
            pix.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        } else {
            pix.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
    let mut img = match RgbaImage::from_raw(w, h, pix.take()) {
        Some(i) => i,
        None => return (None, adv),
    };
    if style == GlyphStyle::Grain {
        let mut seed = ch as u32 + 5;
        for px in img.pixels_mut() {
            if px[3] == 0 {
                continue;
            }
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let r = (seed >> 8) as f32 / 16777216.0;
            let v = (255.0 - (r * r * 150.0)) as u8;
            px[0] = v;
            px[1] = v;
            px[2] = v;
        }
    }
    (Some(img), adv)
}

/// Mask alpha satu glyph + metrik ala canvas measureText:
/// left/right/asc/desc = ceil(actualBoundingBox*), pen di (pad+left, pad+asc).
#[derive(Debug, Clone)]
pub struct GlyphMask {
    pub alpha: Vec<u8>,
    pub w: u32,
    pub h: u32,
    pub adv: f32,
    pub left: f32,
    pub right: f32,
    pub asc: f32,
    pub desc: f32,
    pub pad: f32,
}

fn rasterize_mask(
    font: &FontVec,
    ch: char,
    px: f32,
    pad: f32,
    stroke: Option<f32>,
) -> Option<GlyphMask> {
    // canvas px = em; ab_glyph PxScale = tinggi font (ascent-descent).
    let scale = PxScale::from(px * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0));
    let scaled = font.as_scaled(scale);
    let gid = font.glyph_id(ch);
    let adv = scaled.h_advance(gid);
    if ch.is_whitespace() {
        return Some(GlyphMask {
            alpha: vec![0],
            w: 1,
            h: 1,
            adv,
            left: 0.0,
            right: 0.0,
            asc: 0.0,
            desc: 0.0,
            pad,
        });
    }
    if gid.0 == 0 {
        return None;
    }
    let outline = font.outline(gid)?;
    let sf = scaled.scale_factor();
    let bounds = outline.px_bounds(sf, point(0.0, 0.0));
    // bounds.min.x = tepi kiri relatif pen; min.y negatif di atas baseline.
    let left = (-bounds.min.x).ceil();
    let right = bounds.max.x.ceil();
    let asc = (-bounds.min.y).ceil();
    let desc = bounds.max.y.ceil();
    let w = (left + right + pad * 2.0).max(1.0) as u32;
    let h = (asc + desc + pad * 2.0).max(1.0) as u32;
    let map = |p: ab_glyph::Point| -> (f32, f32) {
        (
            p.x * sf.horizontal + pad + left,
            p.y * -sf.vertical + pad + asc,
        )
    };
    let mut pb = PathBuilder::new();
    let mut current: Option<(f32, f32)> = None;
    for curve in &outline.curves {
        match curve {
            OutlineCurve::Line(p0, p1) => {
                let a = map(*p0);
                let b = map(*p1);
                if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01) {
                    pb.move_to(a.0, a.1);
                }
                pb.line_to(b.0, b.1);
                current = Some(b);
            }
            OutlineCurve::Quad(p0, p1, p2) => {
                let a = map(*p0);
                let b = map(*p1);
                let c = map(*p2);
                if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01) {
                    pb.move_to(a.0, a.1);
                }
                pb.quad_to(b.0, b.1, c.0, c.1);
                current = Some(c);
            }
            OutlineCurve::Cubic(p0, p1, p2, p3) => {
                let a = map(*p0);
                let b = map(*p1);
                let c = map(*p2);
                let d = map(*p3);
                if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01) {
                    pb.move_to(a.0, a.1);
                }
                pb.cubic_to(b.0, b.1, c.0, c.1, d.0, d.1);
                current = Some(d);
            }
        }
    }
    let mut pix = Pixmap::new(w, h)?;
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 255, 255, 255);
        paint.anti_alias = true;
        if let Some(sw) = stroke {
            let mut st = tiny_skia::Stroke::default();
            st.width = sw;
            st.line_join = tiny_skia::LineJoin::Round;
            pix.stroke_path(&path, &paint, &st, Transform::identity(), None);
        } else {
            pix.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
    let alpha = pix.data().chunks_exact(4).map(|p| p[3]).collect();
    Some(GlyphMask {
        alpha,
        w,
        h,
        adv,
        left,
        right,
        asc,
        desc,
        pad,
    })
}

/// Advance font variabel pada weight JS: ab_glyph membaca instance
/// default (Arimo wght400, Figtree wght300), sedangkan JS memakai
/// wght700 (AMSans/MPBold, advance ~+10%) dan wght600 (MPClean, ~+3,5%
/// dari default). Skala seragam ini menyamakan measure/layout/kamera;
/// ketebalan stem ditangani faux-bold stroke. TKSans sengaja tidak
/// diskala supaya perilaku lyrictk tidak berubah.
fn adv_scale(font_name: &str) -> f32 {
    match font_name {
        "AMSans" | "MPBold" => 1.10,
        "MPClean" => 1.035,
        _ => 1.0,
    }
}

impl GlyphCache {
    pub fn new(em: f32) -> Self {
        Self {
            fonts: HashMap::new(),
            fallback: None,
            fallback_tried: false,
            glyphs: HashMap::new(),
            masks: HashMap::new(),
            em,
        }
    }

    fn ensure_font(&mut self, name: &str) -> Result<(), String> {
        if !self.fonts.contains_key(name) {
            let bytes = font_bytes(name).ok_or_else(|| format!("font tidak dikenal: {name}"))?;
            let font = FontVec::try_from_vec(bytes.to_vec())
                .map_err(|e| format!("parse font {name}: {e}"))?;
            self.fonts.insert(name.to_string(), font);
        }
        Ok(())
    }

    fn ensure_fallback(&mut self) {
        if self.fallback_tried {
            return;
        }
        self.fallback_tried = true;
        let Ok(bytes) = cjk_font_bytes() else {
            return;
        };
        for idx in 0..4 {
            if let Ok(font) = FontVec::try_from_vec_and_index(bytes.clone(), idx) {
                self.fallback = Some(font);
                return;
            }
        }
    }

    pub fn glyph(
        &mut self,
        font_name: &str,
        ch: char,
        style: GlyphStyle,
    ) -> Result<&Glyph, String> {
        self.glyph_sized(font_name, ch, style, self.em)
    }

    pub fn glyph_sized(
        &mut self,
        font_name: &str,
        ch: char,
        style: GlyphStyle,
        px: f32,
    ) -> Result<&Glyph, String> {
        let px_key = (px * 100.0).round().max(1.0) as u32;
        let key = (font_name.to_string(), ch, style, px_key);
        if self.glyphs.contains_key(&key) {
            return Ok(self.glyphs.get(&key).unwrap());
        }
        self.ensure_font(font_name)?;
        let mut img_adv = {
            let font = self.fonts.get(font_name).unwrap();
            rasterize(font, ch, px, style)
        };
        if img_adv.0.is_none() {
            self.ensure_fallback();
            if let Some(font) = self.fallback.as_ref() {
                img_adv = rasterize(font, ch, px, style);
            }
            if img_adv.0.is_none() {
                return Err(format!("glyph tidak tersedia untuk '{}' ({ch})", font_name));
            }
        }
        let (img, adv) = img_adv;
        let adv = adv * adv_scale(font_name);
        let tex = texture_from_rgba(&img.unwrap_or_else(|| RgbaImage::new(1, 1)), 3);
        let g = Glyph {
            tex,
            adv,
            ox: 0.0,
            oy: 0.0,
        };
        self.glyphs.insert(key.clone(), g);
        Ok(self.glyphs.get(&key).unwrap())
    }

    /// Mask glyph (fill bila stroke None) dengan pad; metrik canvas.
    pub fn mask(
        &mut self,
        font_name: &str,
        ch: char,
        px: f32,
        pad: f32,
        stroke: Option<f32>,
    ) -> Result<GlyphMask, String> {
        let key = (
            font_name.to_string(),
            ch,
            (px * 100.0).round().max(1.0) as u32,
            (pad * 100.0).round() as u32,
            stroke.map(|v| (v * 100.0).round() as i32).unwrap_or(-1),
        );
        if let Some(m) = self.masks.get(&key) {
            return Ok(m.clone());
        }
        self.ensure_font(font_name)?;
        // Pad harus menampung setengah lebar stroke, kalau tidak
        // ekspansi faux-bold/outline terpotong di tepi mask.
        let pad_eff = pad + stroke.map(|w| w / 2.0 + 1.0).unwrap_or(0.0);
        let mut out = {
            let font = self.fonts.get(font_name).unwrap();
            rasterize_mask(font, ch, px, pad_eff, stroke)
        };
        if out.is_none() {
            self.ensure_fallback();
            if let Some(font) = self.fallback.as_ref() {
                out = rasterize_mask(font, ch, px, pad_eff, stroke);
            }
        }
        let mut m =
            out.ok_or_else(|| format!("glyph tidak tersedia untuk '{font_name}' ({ch})"))?;
        m.adv *= adv_scale(font_name);
        self.masks.insert(key, m.clone());
        Ok(m)
    }

    /// Advance satu char (untuk measureText) tanpa raster.
    pub fn adv(&mut self, font_name: &str, ch: char, px: f32) -> Result<f32, String> {
        Ok(self.mask(font_name, ch, px, 0.0, None)?.adv)
    }

    /// (ascent, descent) font pada ukuran em px, descent negatif.
    pub fn ascent_descent(&mut self, font_name: &str, px: f32) -> (f32, f32) {
        if self.ensure_font(font_name).is_err() {
            return (px * 0.8, -px * 0.2);
        }
        let font = self.fonts.get(font_name).unwrap();
        let k = px / font.units_per_em().unwrap_or(1000.0);
        (font.ascent_unscaled() * k, font.descent_unscaled() * k)
    }

    pub fn len(&self) -> usize {
        self.glyphs.len()
    }
    pub fn em(&self) -> f32 {
        self.em
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::LABEBAS;

    #[test]
    fn glyph_cache_reuses_and_has_alpha() {
        let mut cache = GlyphCache::new(100.0);
        let g1 = cache.glyph(LABEBAS, 'A', GlyphStyle::Solid).unwrap();
        let adv = g1.adv;
        let len = g1.tex.levels[0]
            .data
            .chunks_exact(4)
            .filter(|px| px[3] > 0)
            .count();
        assert!(adv > 0.0);
        assert_eq!(cache.len(), 1);
        let g2 = cache.glyph(LABEBAS, 'A', GlyphStyle::Solid).unwrap();
        assert_eq!(g2.adv, adv);
        assert!(len > 0);
        assert!(cache.glyph("nope", 'A', GlyphStyle::Solid).is_err());
    }

    #[test]
    fn cjk_fallback_and_sized_glyph() {
        let mut cache = GlyphCache::new(150.0);
        match cache.glyph_sized(LABEBAS, '你', GlyphStyle::Solid, 48.0) {
            Ok(g) => {
                assert!(g.tex.levels[0].w > 1);
                assert!(g.adv > 0.0);
            }
            Err(e) => assert!(e.contains("glyph tidak tersedia"), "{e}"),
        }
    }
}
