use std::collections::HashMap;

use ab_glyph::{Font, FontVec, OutlineCurve, PxScale, ScaleFont, point};
use image::RgbaImage;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::fonts::font_bytes;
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
    glyphs: HashMap<(String, char, GlyphStyle), Glyph>,
    em: f32,
}

impl GlyphCache {
    pub fn new(em: f32) -> Self {
        Self {
            fonts: HashMap::new(),
            glyphs: HashMap::new(),
            em,
        }
    }

    fn font(&mut self, name: &str) -> Result<&FontVec, String> {
        if !self.fonts.contains_key(name) {
            let bytes = font_bytes(name).ok_or_else(|| format!("font tidak dikenal: {name}"))?;
            let font = FontVec::try_from_vec(bytes.to_vec())
                .map_err(|e| format!("parse font {name}: {e}"))?;
            self.fonts.insert(name.to_string(), font);
        }
        Ok(self.fonts.get(name).unwrap())
    }

    pub fn glyph(
        &mut self,
        font_name: &str,
        ch: char,
        style: GlyphStyle,
    ) -> Result<&Glyph, String> {
        let key = (font_name.to_string(), ch, style);
        if !self.glyphs.contains_key(&key) {
            let em = self.em;
            let font = self.font(font_name)?;
            let scale = PxScale::from(em);
            let scaled = font.as_scaled(scale);
            let gid = font.glyph_id(ch);
            let adv = scaled.h_advance(gid);
            let sf = scaled.scale_factor();
            let Some(outline) = font.outline(gid) else {
                let img = RgbaImage::new(1, 1);
                let tex = texture_from_rgba(&img, 1);
                let g = Glyph {
                    tex,
                    adv: adv.max(em * 0.3),
                    ox: 0.0,
                    oy: 0.0,
                };
                self.glyphs.insert(key.clone(), g);
                return Ok(self.glyphs.get(&key).unwrap());
            };
            let bounds = outline.px_bounds(sf, point(0.0, 0.0));
            let _ = &outline;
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
                        if current
                            .is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01)
                        {
                            pb.move_to(a.0, a.1);
                        }
                        pb.line_to(b.0, b.1);
                        current = Some(b);
                    }
                    OutlineCurve::Quad(p0, p1, p2) => {
                        let a = map(*p0);
                        let b = map(*p1);
                        let c = map(*p2);
                        if current
                            .is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01)
                        {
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
                        if current
                            .is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01)
                        {
                            pb.move_to(a.0, a.1);
                        }
                        pb.cubic_to(b.0, b.1, c.0, c.1, d.0, d.1);
                        current = Some(d);
                    }
                }
            }
            let mut pix = Pixmap::new(w, h).ok_or_else(|| "pixmap glyph gagal".to_string())?;
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                let gray = match style {
                    GlyphStyle::Outline => 0.0,
                    _ => 1.0,
                };
                paint.set_color_rgba8(255, 255, 255, 255);
                let _ = gray;
                if style == GlyphStyle::Outline {
                    let mut stroke = tiny_skia::Stroke::default();
                    stroke.width = (em * 0.04).max(1.5);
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
            let mut img = RgbaImage::from_raw(w, h, pix.take())
                .ok_or_else(|| "glyph image invalid".to_string())?;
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
            let tex = texture_from_rgba(&img, 3);
            let g = Glyph {
                tex,
                adv,
                ox: 0.0,
                oy: 0.0,
            };
            self.glyphs.insert(key.clone(), g);
        }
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
}
