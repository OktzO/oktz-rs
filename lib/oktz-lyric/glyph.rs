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

impl GlyphCache {
    pub fn new(em: f32) -> Self {
        Self {
            fonts: HashMap::new(),
            fallback: None,
            fallback_tried: false,
            glyphs: HashMap::new(),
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
        match crate::fonts::cjk_font_bytes() {
            Ok(_) => {
                let g = cache
                    .glyph_sized(LABEBAS, '你', GlyphStyle::Solid, 48.0)
                    .unwrap();
                assert!(g.tex.levels[0].w > 1);
                assert!(g.adv > 0.0);
            }
            Err(_) => {
                assert!(
                    cache
                        .glyph_sized(LABEBAS, '你', GlyphStyle::Solid, 48.0)
                        .is_err()
                );
            }
        }
        let small_h = cache
            .glyph_sized(LABEBAS, 'A', GlyphStyle::Solid, 48.0)
            .unwrap()
            .tex
            .levels[0]
            .h;
        let big_h = cache
            .glyph_sized(LABEBAS, 'A', GlyphStyle::Solid, 96.0)
            .unwrap()
            .tex
            .levels[0]
            .h;
        assert!(big_h > small_h);
    }
}
