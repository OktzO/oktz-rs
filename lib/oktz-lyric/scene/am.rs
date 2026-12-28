use std::collections::HashMap;

use crate::camera::{basis, make_camera, to_world};
use crate::fonts::{AMHAND, AMSANS};
use crate::glyph::{GlyphCache, GlyphStyle};
use crate::images::PreparedImage;
use crate::plan::arrange_am;
pub use crate::plan::slots_for_am;
use crate::raster::{Camera, Framebuffer, Texture, quad};
use crate::scene::{
    FontSet, TextTex, background_buffer, clear_from_bg, image_texture, make_text_tex, smoother,
};
use crate::types::Word;

#[derive(Debug, Clone)]
pub struct AmScene {
    pub i: usize,
    pub kind: String,
    pub groups: Vec<usize>,
    pub queries: Vec<Vec<Word>>,
    pub words: Vec<Word>,
    pub imgs: Vec<usize>,
    pub seed: u32,
    pub side: f32,
    pub start: f64,
    pub from: f64,
    pub end: f64,
    pub pos: [f32; 3],
    pub roll: f32,
    pub trans: f64,
}

#[derive(Debug, Clone)]
pub struct AmPlan {
    pub scenes: Vec<AmScene>,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
}

fn image_count(kind: &str) -> usize {
    match kind {
        "polaroid" => 1,
        "post" => 2,
        "search" => 2,
        _ => 0,
    }
}

pub fn plan_am(
    words: &[Word],
    _captions: &[crate::types::CaptionLine],
    duration: f64,
    image_count_avail: usize,
    seed: u32,
    width: u32,
    height: u32,
) -> AmPlan {
    let mut groups: Vec<(usize, Vec<Word>)> = Vec::new();
    for w in words {
        let item = Word {
            text: w.text.to_lowercase(),
            ..w.clone()
        };
        if let Some(last) = groups.last_mut() {
            if last.0 == w.line_id && last.1.len() < 8 {
                last.1.push(item);
                continue;
            }
        }
        groups.push((w.line_id, vec![item]));
    }
    let starts: Vec<f64> = groups.iter().map(|g| g.1[0].s).collect();
    let arranged = arrange_am(&starts);
    let imgs_total = image_count_avail.max(1);
    let mut next = 0usize;
    let mut rseed = seed;
    let mut rng = || {
        rseed = rseed.wrapping_mul(1664525).wrapping_add(1013904223);
        (rseed >> 8) as f32 / 16777216.0
    };
    let mut scenes = Vec::new();
    for (i, plan) in arranged.iter().enumerate() {
        let queries: Vec<Vec<Word>> = plan.groups.iter().map(|n| groups[*n].1.clone()).collect();
        let flat: Vec<Word> = queries.iter().flatten().cloned().collect();
        let imgs = (0..image_count(&plan.kind))
            .map(|_| {
                let v = next % imgs_total;
                next += 1;
                v
            })
            .collect();
        let start = flat.first().map(|w| w.s).unwrap_or(0.0);
        let side = if rng() < 0.5 { -1.0 } else { 1.0 };
        scenes.push(AmScene {
            i,
            kind: plan.kind.clone(),
            groups: plan.groups.clone(),
            queries,
            words: flat,
            imgs,
            seed: seed.wrapping_add(i as u32 * 71),
            side,
            start,
            from: 0.0,
            end: duration,
            pos: [0.0; 3],
            roll: 0.0,
            trans: 0.6,
        });
    }
    let mut pos = [0.0f32; 3];
    let mut roll = 0.0f32;
    for i in 0..scenes.len() {
        if i > 0 {
            let b = basis(0.0, 0.0, roll);
            match scenes[i].kind.as_str() {
                "highlight" => pos = crate::camera::add(pos, b[0], 1150.0),
                "blue3d" => {
                    pos = crate::camera::add(pos, b[0], -610.0);
                    roll += std::f32::consts::PI;
                }
                "kinetic" => pos = crate::camera::add(pos, b[0], 1500.0),
                "bottle" | "paper" => {}
                _ => pos = crate::camera::add(pos, b[1], 900.0),
            }
        }
        scenes[i].pos = pos;
        scenes[i].roll = roll;
        let prev_last = if i > 0 {
            scenes[i - 1].words.last().map(|w| w.s).unwrap_or(-1.0)
        } else {
            -1.0
        };
        let gap = scenes[i].start - prev_last;
        scenes[i].trans = if i > 0 {
            (gap * 0.8).clamp(
                0.34,
                if scenes[i].kind == "blue3d" {
                    0.95
                } else {
                    0.65
                },
            )
        } else {
            0.6
        };
        scenes[i].from = if i > 0 {
            (prev_last + (gap * 0.65).clamp(0.1, 0.38)).max(scenes[i].start - scenes[i].trans * 0.6)
        } else {
            0.0
        };
        if i == 0 {
            scenes[0].start = scenes[0]
                .start
                .min(scenes[0].words.first().map(|w| w.s - 0.1).unwrap_or(0.0))
                .max(0.0);
        }
        let end = scenes
            .get(i + 1)
            .and_then(|s| s.words.first())
            .map(|w| w.s)
            .unwrap_or(duration);
        scenes[i].end = end;
    }
    if let Some(first) = scenes.first_mut() {
        if let Some(w) = first.words.first() {
            first.start = w.s;
        }
    }
    AmPlan {
        scenes,
        duration,
        width,
        height,
    }
}

fn draw_word(
    fb: &mut Framebuffer,
    text: &HashMap<String, TextTex>,
    cam: &Camera,
    font: &str,
    word: &str,
    center: [f32; 3],
    size: f32,
    alpha: f32,
    tint: [u8; 3],
) {
    let key = format!("{}|{}", font, word.to_lowercase());
    let Some(tt) = text.get(&key) else {
        return;
    };
    let scale = (size / 64.0).max(0.3);
    let r = [tt.w * 0.5 * scale, 0.0, 0.0];
    let d = [0.0, tt.h * 0.5 * scale, 0.0];
    quad(fb, cam, &tt.tex, center, r, d, alpha, tint, 0.0, 1.0);
}

pub struct AmRenderer {
    plan: AmPlan,
    images: Vec<Texture>,
    _glyphs: GlyphCache,
    text: HashMap<String, TextTex>,
    white_bg: Vec<u8>,
    paper_bg: Vec<u8>,
    fb: Framebuffer,
}

impl AmRenderer {
    pub fn new(
        plan: AmPlan,
        images: Vec<PreparedImage>,
        _fonts: FontSet,
        width: u32,
        height: u32,
        _fps: u32,
    ) -> Result<Self, String> {
        let imgs: Vec<Texture> = images
            .iter()
            .map(|i| image_texture(i, (width / 2).max(16), (height / 2).max(16)))
            .collect();
        let white_bg = background_buffer(
            width as usize,
            height as usize,
            [255, 255, 255],
            [236, 236, 238],
        );
        let paper_bg = background_buffer(
            width as usize,
            height as usize,
            [236, 236, 238],
            [214, 214, 220],
        );
        let mut glyphs = GlyphCache::new(110.0);
        let mut text = HashMap::new();
        for sc in &plan.scenes {
            let font = match sc.kind.as_str() {
                "paper" | "bottle" => AMHAND,
                _ => AMSANS,
            };
            for w in &sc.words {
                let key = format!("{}|{}", font, w.text);
                if !text.contains_key(&key) {
                    let px = if matches!(sc.kind.as_str(), "paper" | "bottle") {
                        96.0
                    } else if sc.kind == "plain" {
                        48.0
                    } else {
                        64.0
                    };
                    let t = make_text_tex(&mut glyphs, font, &w.text, px, GlyphStyle::Solid)?;
                    text.insert(key, t);
                }
            }
        }
        Ok(Self {
            plan,
            images: imgs,
            _glyphs: glyphs,
            text,
            white_bg,
            paper_bg,
            fb: Framebuffer::new(width, height),
        })
    }

    pub fn render_frame(&mut self, t: f64) -> Result<&[u8], String> {
        if self.plan.scenes.is_empty() {
            self.fb.data.copy_from_slice(&self.white_bg);
            return Ok(self.fb.as_slice());
        }
        let AmRenderer {
            plan,
            images,
            text,
            white_bg,
            paper_bg,
            fb,
            ..
        } = self;
        let mut idx = 0;
        for (i, sc) in plan.scenes.iter().enumerate() {
            if t >= sc.from {
                idx = i;
            } else {
                break;
            }
        }
        let sc = &plan.scenes[idx];
        let bg = if matches!(sc.kind.as_str(), "paper" | "bottle") {
            &*paper_bg
        } else {
            &*white_bg
        };
        clear_from_bg(fb, bg);
        let age = (t - sc.start).max(0.0);
        let side = sc.side;
        let yaw =
            (0.42f64 * side as f64 * (smoother((t - sc.from) / (sc.end - sc.from).max(1.0)) * 0.4))
                .sin() as f32;
        let b = basis(0.0, 0.0, sc.roll);
        let cam = make_camera([sc.pos[0], sc.pos[1], sc.pos[2], yaw, 0.04, 0.0, 900.0]);
        let k = fb.width.min(fb.height) as f32 / 720.0;
        match sc.kind.as_str() {
            "kinetic" | "highlight" | "blue3d" => {
                let w = sc
                    .words
                    .iter()
                    .find(|w| t >= w.s - 0.05)
                    .or(sc.words.first());
                if let Some(w) = w {
                    let c = crate::camera::add(sc.pos, b[1], 20.0 * k);
                    draw_word(
                        fb,
                        text,
                        &cam,
                        AMSANS,
                        &w.text,
                        c,
                        96.0 * k,
                        1.0,
                        [6, 8, 12],
                    );
                    if sc.kind == "blue3d" {
                        draw_word(
                            fb,
                            text,
                            &cam,
                            AMSANS,
                            &w.text,
                            [c[0] + 4.0 * k, c[1] + 4.0 * k, c[2] + 20.0 * k],
                            96.0 * k,
                            1.0,
                            [38, 166, 246],
                        );
                    }
                }
            }
            "polaroid" | "post" | "search" => {
                if let Some(ii) = sc.imgs.first().and_then(|i| images.get(*i)) {
                    let c = crate::camera::add(sc.pos, b[1], -10.0 * k);
                    let r = to_world(&b, fb.width as f32 * 0.28, 0.0, 0.0);
                    let d = to_world(&b, 0.0, fb.height as f32 * 0.28, 0.0);
                    quad(fb, &cam, ii, c, r, d, 1.0, [255, 255, 255], 0.0, 1.0);
                }
                if let Some(w) = sc
                    .words
                    .iter()
                    .find(|w| t >= w.s - 0.05)
                    .or(sc.words.first())
                {
                    let c =
                        crate::camera::add(sc.pos, b[1], -150.0 * k - (age as f32 * 1.5).min(30.0));
                    draw_word(
                        fb,
                        text,
                        &cam,
                        AMSANS,
                        &w.text,
                        c,
                        52.0 * k,
                        1.0,
                        [6, 14, 24],
                    );
                }
                if sc.kind == "search" {
                    if let Some(second) = sc.imgs.get(1).and_then(|i| images.get(*i)) {
                        let c = crate::camera::add(sc.pos, b[1], 140.0 * k);
                        let r = to_world(&b, fb.width as f32 * 0.22, 0.0, 0.0);
                        let d = to_world(&b, 0.0, fb.height as f32 * 0.22, 0.0);
                        quad(fb, &cam, second, c, r, d, 0.9, [255, 255, 255], 0.0, 1.0);
                    }
                }
            }
            "paper" | "bottle" => {
                if let Some(w) = sc
                    .words
                    .iter()
                    .find(|w| t >= w.s - 0.05)
                    .or(sc.words.first())
                {
                    let c = crate::camera::add(sc.pos, b[1], 10.0 * k);
                    draw_word(
                        fb,
                        text,
                        &cam,
                        AMHAND,
                        &w.text,
                        c,
                        112.0 * k,
                        1.0,
                        [10, 13, 18],
                    );
                }
            }
            _ => {
                if let Some(w) = sc
                    .words
                    .iter()
                    .find(|w| t >= w.s - 0.05)
                    .or(sc.words.first())
                {
                    let c = crate::camera::add(sc.pos, b[1], 0.0);
                    draw_word(
                        fb,
                        text,
                        &cam,
                        AMSANS,
                        &w.text,
                        c,
                        48.0 * k,
                        1.0,
                        [6, 16, 28],
                    );
                }
            }
        }
        Ok(fb.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{TextProcessor, build_words};
    use crate::types::AlignedLine;

    fn words() -> (Vec<Word>, Vec<crate::types::CaptionLine>) {
        let lines = vec![
            AlignedLine {
                text: "hello world".into(),
                chars: (0..11)
                    .map(|i| [i as f64 * 0.1, i as f64 * 0.1 + 0.1])
                    .collect(),
            },
            AlignedLine {
                text: "second line".into(),
                chars: (0..11)
                    .map(|i| [1.5 + i as f64 * 0.1, 1.5 + i as f64 * 0.1 + 0.1])
                    .collect(),
            },
        ];
        let b = build_words(&lines, Some("en"), 0.0, 5.0, 0.0);
        (b.words, b.captions)
    }

    #[test]
    fn arrange_slots_and_plan() {
        assert_eq!(slots_for_am(&[]), 1);
        assert!(slots_for_am(&[0.0, 1.0, 2.0, 4.0]) >= 1);
        let (w, caps) = words();
        let p1 = plan_am(&w, &caps, 5.0, 4, 7, 160, 90);
        let p2 = plan_am(&w, &caps, 5.0, 4, 7, 160, 90);
        assert_eq!(p1.scenes.len(), p2.scenes.len());
        assert!(!p1.scenes.is_empty());
        let _ = TextProcessor::new();
    }

    #[test]
    fn renderer_frames_and_special_scenes() {
        let (w, caps) = words();
        let plan = plan_am(&w, &caps, 5.0, 4, 7, 160, 90);
        let img = crate::images::PreparedImage {
            image: image::RgbaImage::from_pixel(64, 64, image::Rgba([120, 180, 220, 255])),
        };
        let mut r = AmRenderer::new(plan, vec![img.clone(), img], FontSet, 160, 90, 30).unwrap();
        let f1 = r.render_frame(0.5).unwrap().to_vec();
        let f2 = r.render_frame(0.5).unwrap().to_vec();
        assert_eq!(f1, f2);
        assert_eq!(f1.len(), 160 * 90 * 4);
        let _ = r.render_frame(2.0).unwrap();
        let _ = r.render_frame(4.5).unwrap();
    }
}
