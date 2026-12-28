use std::collections::HashMap;

use crate::camera::{Pose, basis, make_camera, sample_track, smooth_track, to_world};
use crate::fonts::*;
use crate::glyph::{GlyphCache, GlyphStyle};
use crate::images::PreparedImage;
use crate::raster::{Camera, Framebuffer, Texture, quad};
use crate::scene::{
    FontSet, TextTex, background_buffer, clear_from_bg, image_texture, make_text_tex, smooth01,
};
use crate::types::{CaptionLine, Word};

pub const SCENES: &[&str] = &[
    "void", "full", "card", "void", "full", "card", "floor", "void", "full", "door", "card",
    "white",
];
pub const ACCENTS: [[u8; 3]; 5] = [
    [255, 70, 92],
    [45, 222, 255],
    [255, 208, 70],
    [176, 138, 255],
    [255, 126, 188],
];
pub const STYLE_FONTS: [&str; 5] = [LASERIF, LABEBAS, LAANTON, LAPOP, LAHAND];
pub const STYLE_SIZES: [f32; 5] = [1.0, 1.12, 0.92, 0.85, 1.2];

#[derive(Debug, Clone)]
pub struct AnimeShot {
    pub s: f64,
    pub e: f64,
    pub text: String,
    pub line_id: Option<usize>,
    pub from: usize,
    pub to: usize,
    pub kind: String,
    pub img: usize,
    pub style: usize,
    pub accent: [u8; 3],
    pub rot: [f32; 3],
    pub pos: [f32; 3],
    pub a: [f32; 4],
    pub b: [f32; 4],
    pub anim: usize,
    pub side: f32,
    pub size: f32,
    pub i: usize,
}

#[derive(Debug, Clone)]
pub struct AnimePlan {
    pub shots: Vec<AnimeShot>,
    pub track: Vec<Pose>,
    pub total: f64,
    pub width: u32,
    pub height: u32,
}

fn rng(seed: u32) -> impl FnMut() -> f32 {
    let mut s = seed;
    move || {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        s as f64 as f32 / 4294967296.0
    }
}

fn add(a: [f32; 3], b: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

pub fn plan_anime(
    words: &[Word],
    _captions: &[CaptionLine],
    beats: &[f64],
    total: f64,
    seed: u32,
    custom: bool,
    image_count: usize,
    width: u32,
    height: u32,
) -> AnimePlan {
    let u = width.min(height) as f32 / 720.0;
    let mut r = rng(seed);
    let mut shots: Vec<(f64, f64, String, Option<usize>, usize, usize)> = Vec::new();
    let push = |shots: &mut Vec<_>, s: f64, e: f64, w: Option<&Word>| {
        shots.push((
            s,
            e,
            w.map(|x| x.text.clone()).unwrap_or_default(),
            w.map(|x| x.line_id),
            w.map(|x| x.from).unwrap_or(0),
            w.map(|x| x.to).unwrap_or(0),
        ));
    };
    let fill = |shots: &mut Vec<_>, a: f64, b: f64| {
        let mut from = a;
        for &t in beats {
            if t > from + 1.6 && t < b - 0.8 {
                push(shots, from, t, None);
                from = t;
            }
        }
        if b - from > 0.05 {
            push(shots, from, b, None);
        }
    };
    let mut t = 0.0;
    for (i, w) in words.iter().enumerate() {
        if w.s - t > 0.7 {
            fill(&mut shots, t, w.s);
        } else if let Some(last) = shots.last_mut() {
            last.1 = w.s;
        }
        let from = shots.last().map(|s| s.1).unwrap_or(0.0);
        let next = words.get(i + 1).map(|w| w.s).unwrap_or(total);
        let end = if next - w.e > 1.3 { w.e + 0.7 } else { next };
        push(&mut shots, from.max(w.s), end.max(w.s + 0.12), Some(w));
        t = shots.last().map(|s| s.1).unwrap_or(t);
    }
    if total - t > 0.05 {
        fill(&mut shots, t, total);
    }
    if shots.is_empty() {
        shots.push((0.0, total.max(0.1), String::new(), None, 0, 0));
    }

    let moves: [[[f32; 4]; 2]; 7] = [
        [[-0.30, 0.04, 0.07, 1350.0], [-0.05, 0.00, 0.00, 900.0]],
        [[0.24, 0.00, -0.07, 780.0], [0.04, 0.00, -0.01, 1220.0]],
        [[-0.50, 0.07, 0.00, 1080.0], [0.28, -0.03, 0.02, 1000.0]],
        [[0.00, 0.00, -0.46, 1150.0], [0.00, 0.00, 0.08, 980.0]],
        [[0.10, -0.34, 0.10, 1100.0], [0.00, -0.08, 0.02, 950.0]],
        [[-0.12, 0.34, -0.14, 1150.0], [0.00, 0.06, 0.00, 980.0]],
        [[0.48, -0.06, 0.07, 980.0], [-0.28, 0.06, -0.03, 1060.0]],
    ];
    let steps: [[f32; 3]; 6] = [
        [950.0, 0.0, 120.0],
        [0.0, -620.0, 180.0],
        [-950.0, 0.0, 120.0],
        [0.0, 620.0, 180.0],
        [650.0, -360.0, 350.0],
        [-600.0, 330.0, 450.0],
    ];
    let mut k = (r() * SCENES.len() as f32) as usize;
    let mut mv = (r() * moves.len() as f32) as usize;
    let mut pos = [0.0f32, 0.0, 0.0];
    let base = (r() * 5.0) as usize;
    let total_img = image_count.max(1);
    let mut out = Vec::new();
    for (i, sh) in shots.iter().enumerate() {
        if i == 0 || sh.1 - sh.0 > 0.4 {
            k += 1;
        }
        let mut kind = SCENES[k % SCENES.len()].to_string();
        if sh.2.is_empty() && kind != "card" {
            kind = "full".into();
        }
        pos = add(pos, steps[(r() * steps.len() as f32) as usize], 1.0);
        mv += 1 + (r() * (moves.len() - 1) as f32) as usize;
        let rot = [(r() - 0.5) * 0.5, (r() - 0.5) * 0.2, (r() - 0.5) * 0.14];
        let [ma, mb] = moves[mv % moves.len()];
        let pose = |m: [f32; 4]| [rot[0] + m[0], rot[1] + m[1], rot[2] + m[2], m[3] * u];
        let id = base + sh.3.unwrap_or(i);
        let style = id % STYLE_FONTS.len();
        let accent = if kind == "door" {
            [222, 24, 42]
        } else {
            ACCENTS[id % ACCENTS.len()]
        };
        out.push(AnimeShot {
            s: sh.0,
            e: sh.1,
            text: sh.2.clone(),
            line_id: sh.3,
            from: sh.4,
            to: sh.5,
            kind,
            img: if custom { i % total_img } else { i },
            style,
            accent,
            rot,
            pos: [pos[0] * u, pos[1] * u, pos[2] * u],
            a: pose(ma),
            b: pose(mb),
            anim: (r() * 5.0) as usize,
            side: if r() < 0.5 { -1.0 } else { 1.0 },
            size: STYLE_SIZES[style],
            i,
        });
    }
    let track = build_anime_track(&out, total);
    AnimePlan {
        shots: out,
        track,
        total,
        width,
        height,
    }
}

pub fn build_anime_track(shots: &[AnimeShot], total: f64) -> Vec<Pose> {
    let n = (total * 120.0).ceil() as usize + 2;
    let mut raw = Vec::with_capacity(n);
    let mut c = 0usize;
    for i in 0..n {
        let t = i as f64 / 120.0;
        while c + 1 < shots.len() && t + 0.07 >= shots[c].e {
            c += 1;
        }
        let sh = &shots[c.min(shots.len().saturating_sub(1))];
        let u = ((t + 0.07 - sh.s) / (sh.e - sh.s).max(0.01)).clamp(0.0, 1.0) as f32;
        let mut row = [0.0f32; 7];
        row[0] = sh.pos[0];
        row[1] = sh.pos[1];
        row[2] = sh.pos[2];
        for k in 0..4 {
            row[3 + k] = sh.a[k] + (sh.b[k] - sh.a[k]) * u;
        }
        raw.push(row);
    }
    smooth_track(raw, 0.125 * 120.0)
}

pub struct AnimeRenderer {
    plan: AnimePlan,
    images: Vec<Texture>,
    cards: Vec<Texture>,
    glyphs: GlyphCache,
    text: HashMap<(String, String), TextTex>,
    bgs: HashMap<[u8; 3], Vec<u8>>,
    fb: Framebuffer,
    fps: u32,
}

impl AnimeRenderer {
    pub fn new(
        plan: AnimePlan,
        images: Vec<PreparedImage>,
        _fonts: FontSet,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<Self, String> {
        let fulls: Vec<Texture> = images
            .iter()
            .map(|i| image_texture(i, width, height))
            .collect();
        let cards: Vec<Texture> = images
            .iter()
            .map(|i| {
                image_texture(
                    i,
                    (width as f32 * 0.55) as u32,
                    (height as f32 * 0.55) as u32,
                )
            })
            .collect();
        let mut renderer = Self {
            plan,
            images: fulls,
            cards,
            glyphs: GlyphCache::new(150.0),
            text: HashMap::new(),
            bgs: HashMap::new(),
            fb: Framebuffer::new(width, height),
            fps,
        };
        for sh in &renderer.plan.shots {
            if sh.text.is_empty() {
                continue;
            }
            let px = (150.0 * sh.size).round() as f32;
            let key = (STYLE_FONTS[sh.style].to_string(), sh.text.clone());
            if !renderer.text.contains_key(&key) {
                let t = make_text_tex(
                    &mut renderer.glyphs,
                    STYLE_FONTS[sh.style],
                    &sh.text,
                    px,
                    GlyphStyle::Solid,
                )?;
                renderer.text.insert(key, t);
            }
        }
        Ok(renderer)
    }

    fn bg_for(&mut self, accent: [u8; 3], white: bool) -> Vec<u8> {
        let key = if white { [255, 255, 255] } else { accent };
        let w = self.fb.width;
        let h = self.fb.height;
        self.bgs
            .entry(key)
            .or_insert_with(|| {
                if white {
                    background_buffer(w as usize, h as usize, [255, 255, 255], [235, 235, 242])
                } else {
                    let top = [accent[0] / 6 + 10, accent[1] / 6 + 8, accent[2] / 6 + 18];
                    background_buffer(w as usize, h as usize, top, [2, 1, 5])
                }
            })
            .clone()
    }

    pub fn render_frame(&mut self, t: f64) -> Result<&[u8], String> {
        let mut idx = 0;
        for (i, sh) in self.plan.shots.iter().enumerate() {
            if t >= sh.s {
                idx = i;
            } else {
                break;
            }
        }
        let sh = self.plan.shots[idx].clone();
        let white = sh.kind == "white";
        let bg = self.bg_for(sh.accent, white);
        clear_from_bg(&mut self.fb, &bg);
        let pose = sample_track(&self.plan.track, t);
        let cam: Camera = make_camera(pose);
        let age = (t - sh.s).max(0.0) as f32;
        let b = basis(sh.rot[0], sh.rot[1], sh.rot[2]);
        let u = self.fb.width.min(self.fb.height) as f32 / 720.0;
        let center_base = sh.pos;
        let img_idx = if self.images.is_empty() {
            None
        } else {
            Some(sh.img % self.images.len())
        };
        if let Some(ii) = img_idx {
            match sh.kind.as_str() {
                "full" => {
                    let k = 1.7 + age * 0.035;
                    let c = add(center_base, b[1], -0.0);
                    let r = to_world(&b, self.fb.width as f32 * k * 0.5, 0.0, 0.0);
                    let d = to_world(&b, 0.0, self.fb.height as f32 * k * 0.5, 0.0);
                    quad(
                        &mut self.fb,
                        &cam,
                        &self.images[ii],
                        c,
                        r,
                        d,
                        1.0,
                        [165, 165, 175],
                        0.0,
                        1.0,
                    );
                }
                "card" | "floor" | "white" => {
                    if let Some(card) = self.cards.get(ii) {
                        let c = add(center_base, b[1], 120.0 * u);
                        let r = to_world(&b, self.fb.width as f32 * 0.34, 0.0, 0.0);
                        let d = to_world(&b, 0.0, self.fb.height as f32 * 0.34, 0.0);
                        quad(
                            &mut self.fb,
                            &cam,
                            card,
                            c,
                            r,
                            d,
                            1.0,
                            [255, 255, 255],
                            0.0,
                            1.0,
                        );
                    }
                }
                "door" => {
                    let c = add(center_base, b[1], -90.0 * u);
                    let r = to_world(&b, 180.0 * u, 0.0, 0.0);
                    let d = to_world(&b, 0.0, 380.0 * u, 0.0);
                    quad(
                        &mut self.fb,
                        &cam,
                        &self.images[ii],
                        c,
                        r,
                        d,
                        0.4,
                        [255, 255, 255],
                        0.0,
                        1.0,
                    );
                }
                _ => {
                    if sh.i % 2 == 1 {
                        if let Some(card) = self.cards.get(ii) {
                            let c = add(center_base, b[0], sh.side * 400.0 * u);
                            let r = to_world(&b, self.fb.width as f32 * 0.2, 0.0, 0.0);
                            let d = to_world(&b, 0.0, self.fb.height as f32 * 0.22, 0.0);
                            quad(
                                &mut self.fb,
                                &cam,
                                card,
                                c,
                                r,
                                d,
                                0.5,
                                [255, 255, 255],
                                0.0,
                                1.0,
                            );
                        }
                    }
                }
            }
        }
        if !sh.text.is_empty() {
            let key = (STYLE_FONTS[sh.style].to_string(), sh.text.clone());
            if let Some(tt) = self.text.get(&key).cloned() {
                let fade = smooth01((age / 0.25).clamp(0.0, 1.0));
                let scale = (1.0 + 0.04 * age).min(1.25);
                let y = if sh.kind == "full" { 60.0 * u } else { 0.0 };
                let c = add(center_base, b[1], y);
                let r = to_world(&b, tt.w * 0.5 * scale, 0.0, 0.0);
                let d = to_world(&b, 0.0, tt.h * 0.5 * scale, 0.0);
                let tint = if white { [20, 18, 28] } else { [255, 255, 255] };
                quad(&mut self.fb, &cam, &tt.tex, c, r, d, fade, tint, 0.0, 1.0);
            }
        }
        let _ = self.fps;
        Ok(self.fb.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::build_words;
    use crate::types::AlignedLine;

    fn sample_plan() -> (AnimePlan, Vec<PreparedImage>) {
        let lines = vec![AlignedLine {
            text: "hello world".into(),
            chars: vec![
                [0.0, 0.1],
                [0.1, 0.2],
                [0.2, 0.3],
                [0.3, 0.4],
                [0.4, 0.5],
                [0.5, 0.6],
                [0.6, 0.7],
                [0.7, 0.8],
                [0.8, 0.9],
                [0.9, 1.0],
                [1.0, 1.1],
            ],
        }];
        let bw = build_words(&lines, Some("en"), 0.0, 4.0, 0.0);
        let plan = plan_anime(
            &bw.words,
            &bw.captions,
            &[1.0, 2.0],
            4.0,
            42,
            false,
            0,
            160,
            90,
        );
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([80, 120, 160, 255]));
        let imgs = vec![
            PreparedImage { image: img.clone() },
            PreparedImage { image: img },
        ];
        (plan, imgs)
    }

    #[test]
    fn plan_and_track_deterministic() {
        let (p1, _) = sample_plan();
        let (p2, _) = sample_plan();
        assert_eq!(p1.shots.len(), p2.shots.len());
        assert!(!p1.shots.is_empty());
        assert_eq!(p1.track.len(), (4.0 * 120.0f64).ceil() as usize + 2);
        assert!(p1.track.iter().all(|p| p.0.iter().all(|v| v.is_finite())));
    }

    #[test]
    fn renderer_frames_are_valid_and_deterministic() {
        let (plan, imgs) = sample_plan();
        let mut r = AnimeRenderer::new(plan, imgs, FontSet, 160, 90, 30).unwrap();
        let f1 = r.render_frame(0.5).unwrap().to_vec();
        let f2 = r.render_frame(0.5).unwrap().to_vec();
        assert_eq!(f1.len(), 160 * 90 * 4);
        assert_eq!(f1, f2);
    }

    #[test]
    fn empty_words_render_does_not_panic() {
        let plan = plan_anime(&[], &[], &[], 1.0, 1, false, 0, 160, 90);
        let mut r = AnimeRenderer::new(plan, vec![], FontSet, 160, 90, 30).unwrap();
        let f = r.render_frame(0.2).unwrap();
        assert_eq!(f.len(), 160 * 90 * 4);
    }
}
