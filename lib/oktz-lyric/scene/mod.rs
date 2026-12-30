use std::collections::HashMap;

use image::{Rgba, RgbaImage};

use crate::camera::{basis, to_world};
use crate::glyph::{GlyphCache, GlyphStyle};
use crate::images::PreparedImage;
use crate::raster::{Camera, Framebuffer, Texture, quad, texture_from_rgba};

pub mod am;
pub mod anime;
pub mod canvas;
pub mod mp;
pub mod tk;
pub mod vid;
pub mod word3d;

#[derive(Debug, Clone, Copy, Default)]
pub struct FontSet;

#[derive(Debug, Clone)]
pub struct TextTex {
    pub tex: Texture,
    pub w: f32,
    pub h: f32,
}

pub fn smooth01(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

pub fn ease_out(k: f32) -> f32 {
    1.0 - (1.0 - k.clamp(0.0, 1.0)).powi(3)
}

pub fn back_out(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.7 * k * k * k + 1.7 * k * k
}

pub fn smoother(k: f64) -> f64 {
    let k = k.clamp(0.0, 1.0);
    k * k * k * (k * (k * 6.0 - 15.0) + 10.0)
}

pub fn make_text_tex(
    cache: &mut GlyphCache,
    font: &str,
    text: &str,
    px: f32,
    style: GlyphStyle,
) -> Result<TextTex, String> {
    if text.trim().is_empty() {
        let img = RgbaImage::from_pixel(1, 1, Rgba([0, 0, 0, 0]));
        return Ok(TextTex {
            tex: texture_from_rgba(&img, 1),
            w: 1.0,
            h: 1.0,
        });
    }
    let mut glyphs = Vec::new();
    let mut width = 0.0f32;
    let mut max_h = 1u32;
    for ch in text.chars() {
        let g = cache.glyph_sized(font, ch, style, px)?.clone();
        let gh = g.tex.levels[0].h;
        width += g.adv;
        max_h = max_h.max(gh);
        glyphs.push((ch, g));
    }
    let total_w = width.ceil().max(1.0) as u32 + 8;
    let total_h = max_h + 8;
    let mut img = RgbaImage::from_pixel(total_w, total_h, Rgba([0, 0, 0, 0]));
    let mut x = 4.0f32;
    for (_ch, g) in glyphs {
        let gw = g.tex.levels[0].w;
        let gh = g.tex.levels[0].h;
        let src = &g.tex.levels[0].data;
        let dx = x.round() as i32;
        let dy = 4i32;
        for sy in 0..gh {
            for sx in 0..gw {
                let o = ((sy * gw + sx) * 4) as usize;
                let a = src[o + 3];
                if a == 0 {
                    continue;
                }
                let tx = dx + sx as i32;
                let ty = dy + sy as i32;
                if tx < 0 || ty < 0 || tx >= total_w as i32 || ty >= total_h as i32 {
                    continue;
                }
                let dst = img.get_pixel_mut(tx as u32, ty as u32);
                let fa = a as f32 / 255.0;
                let da = dst[3] as f32 / 255.0;
                let out_a = fa + da * (1.0 - fa);
                if out_a > 0.0 {
                    let sr = src[o] as f32;
                    let sg = src[o + 1] as f32;
                    let sb = src[o + 2] as f32;
                    let dr = dst[0] as f32 * da * (1.0 - fa);
                    let dg = dst[1] as f32 * da * (1.0 - fa);
                    let db = dst[2] as f32 * da * (1.0 - fa);
                    dst[0] = ((sr + dr) / out_a).clamp(0.0, 255.0) as u8;
                    dst[1] = ((sg + dg) / out_a).clamp(0.0, 255.0) as u8;
                    dst[2] = ((sb + db) / out_a).clamp(0.0, 255.0) as u8;
                    dst[3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
                }
            }
        }
        x += g.adv;
    }
    Ok(TextTex {
        tex: texture_from_rgba(&img, 2),
        w: total_w as f32,
        h: total_h as f32,
    })
}

pub fn background_buffer(w: usize, h: usize, top: [u8; 3], bottom: [u8; 3]) -> Vec<u8> {
    let mut data = vec![0u8; w * h * 4];
    for y in 0..h {
        let k = y as f32 / (h.saturating_sub(1).max(1)) as f32;
        let c = [
            (top[0] as f32 + (bottom[0] as f32 - top[0] as f32) * k) as u8,
            (top[1] as f32 + (bottom[1] as f32 - top[1] as f32) * k) as u8,
            (top[2] as f32 + (bottom[2] as f32 - top[2] as f32) * k) as u8,
        ];
        for x in 0..w {
            let o = (y * w + x) * 4;
            data[o] = c[0];
            data[o + 1] = c[1];
            data[o + 2] = c[2];
            data[o + 3] = 255;
        }
    }
    data
}

pub fn clear_from_bg(fb: &mut Framebuffer, bg: &[u8]) {
    if fb.data.len() == bg.len() {
        fb.data.copy_from_slice(bg);
    }
}

pub fn draw_image_panel(
    fb: &mut Framebuffer,
    cam: &Camera,
    tex: &Texture,
    center: [f32; 3],
    yaw: f32,
    pitch: f32,
    roll: f32,
    w: f32,
    h: f32,
    alpha: f32,
    tint: [u8; 3],
) {
    let b = basis(yaw, pitch, roll);
    let r = to_world(&b, w / 2.0, 0.0, 0.0);
    let d = to_world(&b, 0.0, h / 2.0, 0.0);
    quad(fb, cam, tex, center, r, d, alpha, tint, 0.0, 1.0);
}

pub fn cover_image(img: &PreparedImage, w: u32, h: u32) -> RgbaImage {
    let src = &img.image;
    let sw = src.width() as f32;
    let sh = src.height() as f32;
    let s = (w as f32 / sw).max(h as f32 / sh);
    let crop_w = w as f32 / s;
    let crop_h = h as f32 / s;
    let x = ((sw - crop_w) / 2.0).max(0.0) as u32;
    let y = ((sh - crop_h) / 2.0).max(0.0) as u32;
    let cw = crop_w.min(sw) as u32;
    let ch = crop_h.min(sh) as u32;
    let cropped = image::imageops::crop_imm(src, x, y, cw.max(1), ch.max(1)).to_image();
    image::imageops::resize(
        &cropped,
        w.max(1),
        h.max(1),
        image::imageops::FilterType::Triangle,
    )
}

pub fn image_texture(img: &PreparedImage, w: u32, h: u32) -> Texture {
    texture_from_rgba(&cover_image(img, w, h), 2)
}

pub fn tex_map(images: &[PreparedImage], w: u32, h: u32) -> Vec<Texture> {
    images.iter().map(|i| image_texture(i, w, h)).collect()
}

pub fn word_tex_cache(
    cache: &mut GlyphCache,
    font: &str,
    text: &str,
    px: f32,
    style: GlyphStyle,
) -> Result<TextTex, String> {
    make_text_tex(cache, font, text, px, style)
}

#[allow(dead_code)]
fn _unused(_: &mut HashMap<String, TextTex>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::LABEBAS;

    #[test]
    fn text_texture_honors_px_size() {
        let mut cache = GlyphCache::new(150.0);
        let t48 = make_text_tex(&mut cache, LABEBAS, "AA", 48.0, GlyphStyle::Solid).unwrap();
        let t96 = make_text_tex(&mut cache, LABEBAS, "AA", 96.0, GlyphStyle::Solid).unwrap();
        assert!(t96.h > t48.h * 1.2, "{} vs {}", t96.h, t48.h);
        assert!(t48.w >= 16.0);
        let alpha = t48.tex.levels[0]
            .data
            .chunks_exact(4)
            .filter(|p| p[3] > 0)
            .count();
        assert!(alpha > 0);
    }
}
