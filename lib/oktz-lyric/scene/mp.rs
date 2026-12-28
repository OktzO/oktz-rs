use std::collections::HashMap;

use crate::camera::{basis, make_camera, to_world};
use crate::fonts::{MPBOLD, MPCLEAN, MPHAND, MPTALL};
use crate::glyph::{GlyphCache, GlyphStyle};
use crate::images::PreparedImage;
use crate::plan::arrange_mp;
pub use crate::plan::slots_for_mp;
use crate::raster::{Framebuffer, Texture, quad};
use crate::scene::{
    FontSet, TextTex, background_buffer, clear_from_bg, image_texture, make_text_tex, smoother,
};
use crate::types::Word;

pub const INK: [u8; 3] = [34, 34, 36];
pub const WINE: [u8; 3] = [158, 50, 68];

#[derive(Debug, Clone)]
pub struct MpScene {
    pub i: usize,
    pub kind: String,
    pub groups: Vec<usize>,
    pub queries: Vec<Vec<Word>>,
    pub words: Vec<Word>,
    pub imgs: Vec<usize>,
    pub seed: u32,
    pub side: f32,
    pub from: f64,
    pub end: f64,
    pub half: f64,
}

#[derive(Debug, Clone)]
pub struct MpPlan {
    pub scenes: Vec<MpScene>,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
}

fn image_count(kind: &str) -> usize {
    match kind {
        "photo" => 1,
        "card" => 2,
        "film" => 3,
        _ => 0,
    }
}

fn font_for(kind: &str) -> &'static str {
    match kind {
        "orbit" => MPHAND,
        "turn" | "card" | "flip" => MPBOLD,
        "photo" | "film" | "type" => MPCLEAN,
        _ => MPTALL,
    }
}

pub fn plan_mp(
    words: &[Word],
    _captions: &[crate::types::CaptionLine],
    duration: f64,
    image_count_avail: usize,
    seed: u32,
    width: u32,
    height: u32,
) -> MpPlan {
    let mut groups: Vec<(usize, Vec<Word>)> = Vec::new();
    for w in words {
        let item = Word {
            text: w.text.to_lowercase(),
            ..w.clone()
        };
        if let Some(last) = groups.last_mut() {
            if last.0 == w.line_id && last.1.len() < 9 {
                last.1.push(item);
                continue;
            }
        }
        groups.push((w.line_id, vec![item]));
    }
    let starts: Vec<f64> = groups.iter().map(|g| g.1[0].s).collect();
    let arranged = arrange_mp(&starts, Some(duration));
    let imgs_total = image_count_avail.max(1);
    let mut next = 0usize;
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
        scenes.push(MpScene {
            i,
            kind: plan.kind.clone(),
            groups: plan.groups.clone(),
            queries,
            words: flat,
            imgs,
            seed: seed.wrapping_add(i as u32 * 71),
            side: if i % 2 == 1 { -1.0 } else { 1.0 },
            from: 0.0,
            end: duration,
            half: 0.001,
        });
        if let Some(sc) = scenes.last_mut() {
            if sc.words.is_empty() {
                sc.words.push(Word {
                    text: "lyric".into(),
                    s: start,
                    e: start + 1.0,
                    line_id: 0,
                    from: 0,
                    to: 0,
                });
            }
        }
    }
    for i in 0..scenes.len() {
        if i == 0 {
            scenes[0].from = 0.0;
            scenes[0].half = 0.001;
            continue;
        }
        let prev_last = scenes[i - 1].words.last().map(|w| w.s).unwrap_or(0.0);
        let first = scenes[i].words.first().map(|w| w.s).unwrap_or(0.0);
        let gap = first - prev_last;
        scenes[i].from = (prev_last + (gap * 0.65).clamp(0.1, 0.5)).max(first - 0.16);
        scenes[i].half = ((scenes[i].from - prev_last - 0.08).min(gap * 0.4)).clamp(0.05, 0.2);
    }
    for i in 0..scenes.len() {
        scenes[i].end = scenes.get(i + 1).map(|s| s.from).unwrap_or(duration);
    }
    MpPlan {
        scenes,
        duration,
        width,
        height,
    }
}

pub struct MpRenderer {
    plan: MpPlan,
    images: Vec<Texture>,
    _glyphs: GlyphCache,
    text: HashMap<String, TextTex>,
    bgs: HashMap<&'static str, Vec<u8>>,
    fb: Framebuffer,
}

impl MpRenderer {
    pub fn new(
        plan: MpPlan,
        images: Vec<PreparedImage>,
        _fonts: FontSet,
        width: u32,
        height: u32,
        _fps: u32,
    ) -> Result<Self, String> {
        let imgs: Vec<Texture> = images
            .iter()
            .map(|i| image_texture(i, (width * 2 / 3).max(16), (height * 2 / 3).max(16)))
            .collect();
        let mut bgs = HashMap::new();
        bgs.insert(
            "black",
            background_buffer(width as usize, height as usize, [0, 0, 0], [0, 0, 0]),
        );
        bgs.insert(
            "grey",
            background_buffer(
                width as usize,
                height as usize,
                [233, 233, 233],
                [133, 133, 135],
            ),
        );
        bgs.insert(
            "white",
            background_buffer(
                width as usize,
                height as usize,
                [255, 255, 255],
                [236, 236, 236],
            ),
        );
        let mut glyphs = GlyphCache::new(150.0);
        let mut text = HashMap::new();
        for sc in &plan.scenes {
            let font = font_for(&sc.kind);
            for w in &sc.words {
                let key = format!("{}|{}", font, w.text);
                if !text.contains_key(&key) {
                    let px = match sc.kind.as_str() {
                        "orbit" => 120.0,
                        "type" => 60.0,
                        "strip" => 110.0,
                        _ => 96.0,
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
            bgs,
            fb: Framebuffer::new(width, height),
        })
    }

    fn draw_word(
        &mut self,
        cam: &crate::raster::Camera,
        kind: &str,
        text: &str,
        center: [f32; 3],
        scale: f32,
        alpha: f32,
        tint: [u8; 3],
    ) {
        let key = format!("{}|{}", font_for(kind), text.to_lowercase());
        let Some(tt) = self.text.get(&key) else {
            return;
        };
        let r = [tt.w * 0.5 * scale, 0.0, 0.0];
        let d = [0.0, tt.h * 0.5 * scale, 0.0];
        quad(
            &mut self.fb,
            cam,
            &tt.tex,
            center,
            r,
            d,
            alpha,
            tint,
            0.0,
            1.0,
        );
    }

    pub fn render_frame(&mut self, t: f64) -> Result<&[u8], String> {
        if self.plan.scenes.is_empty() {
            if let Some(bg) = self.bgs.get("white") {
                self.fb.data.copy_from_slice(bg);
            }
            return Ok(self.fb.as_slice());
        }
        let mut idx = 0;
        for (i, sc) in self.plan.scenes.iter().enumerate() {
            if t >= sc.from {
                idx = i;
            } else {
                break;
            }
        }
        let sc = self.plan.scenes[idx].clone();
        let age = t - sc.from;
        let bg_key = match sc.kind.as_str() {
            "strip" => "black",
            "punch" => {
                let word = sc.words.first();
                if let Some(w) = word {
                    let beat = ((t - w.s).max(0.0) / 0.8).floor() as i64;
                    let index = sc.words.iter().rposition(|x| t >= x.s - 0.04).unwrap_or(0);
                    if (index as i64 + beat) % 2 == 0 {
                        "black"
                    } else {
                        "grey"
                    }
                } else {
                    "white"
                }
            }
            _ => "white",
        };
        let bg = self.bgs.get(bg_key).cloned().unwrap_or_else(|| {
            background_buffer(
                self.fb.width as usize,
                self.fb.height as usize,
                [255, 255, 255],
                [234, 234, 234],
            )
        });
        clear_from_bg(&mut self.fb, &bg);
        let b = basis(0.0, 0.0, 0.0);
        let yaw = (0.3 * sc.side as f64 * smoother(age / (sc.end - sc.from).max(0.8))).sin() as f32;
        let cam = make_camera([0.0, 0.0, 0.0, yaw, 0.08, 0.0, 900.0]);
        let k = self.fb.width.min(self.fb.height) as f32 / 720.0;
        match sc.kind.as_str() {
            "photo" | "card" | "film" => {
                for (j, ii) in sc.imgs.iter().enumerate() {
                    if let Some(tex) = self.images.get(*ii).cloned() {
                        let c =
                            crate::camera::add(b[0], [0.0, 0.0, 0.0], (j as f32 - 1.0) * 140.0 * k);
                        let r = to_world(&b, self.fb.width as f32 * 0.25, 0.0, 0.0);
                        let d = to_world(&b, 0.0, self.fb.height as f32 * 0.25, 0.0);
                        quad(
                            &mut self.fb,
                            &cam,
                            &tex,
                            c,
                            r,
                            d,
                            0.95,
                            [255, 255, 255],
                            0.0,
                            1.0,
                        );
                    }
                }
                if let Some(w) = sc.words.first() {
                    let c = crate::camera::add(b[1], [0.0, 0.0, 0.0], -180.0 * k);
                    self.draw_word(&cam, &sc.kind, &w.text, c, 0.8 * k, 1.0, INK);
                }
            }
            "strip" => {
                if let Some(w) = sc.words.first() {
                    self.draw_word(
                        &cam,
                        "strip",
                        &w.text,
                        [0.0, 0.0, -20.0 * k],
                        1.1 * k,
                        1.0,
                        [250, 250, 250],
                    );
                }
            }
            "tunnel" | "stack" | "echo" | "flip" | "turn" => {
                let w = sc
                    .words
                    .iter()
                    .rposition(|x| t >= x.s - 0.06)
                    .map(|i| sc.words[i].clone())
                    .or_else(|| sc.words.first().cloned());
                if let Some(w) = w {
                    let idxw = sc.words.iter().position(|x| x.text == w.text).unwrap_or(0);
                    let tint = if idxw % 2 == 1 { WINE } else { INK };
                    let y = match sc.kind.as_str() {
                        "stack" => -(idxw as f32) * 40.0 * k,
                        "echo" => 20.0 * k,
                        _ => 0.0,
                    };
                    self.draw_word(
                        &cam,
                        &sc.kind,
                        &w.text,
                        if sc.kind == "tunnel" {
                            [0.0, y, idxw as f32 * 120.0 * k]
                        } else {
                            [0.0, y, 0.0]
                        },
                        1.0 * k,
                        1.0,
                        tint,
                    );
                }
            }
            "punch" => {
                let w = sc
                    .words
                    .iter()
                    .rposition(|x| t >= x.s - 0.04)
                    .map(|i| sc.words[i].clone())
                    .or_else(|| sc.words.first().cloned());
                if let Some(w) = w {
                    let index = sc.words.iter().position(|x| x.text == w.text).unwrap_or(0);
                    let tint = if index % 2 == 1 { WINE } else { INK };
                    self.draw_word(&cam, "punch", &w.text, [0.0, 0.0, 0.0], 1.4 * k, 1.0, tint);
                }
            }
            "orbit" => {
                let w = sc
                    .words
                    .iter()
                    .rposition(|x| t >= x.s - 0.05)
                    .map(|i| sc.words[i].clone())
                    .or_else(|| sc.words.first().cloned());
                if let Some(w) = w {
                    self.draw_word(
                        &cam,
                        "orbit",
                        &w.text,
                        [0.0, 0.0, -8.0 * k],
                        1.1 * k,
                        1.0,
                        INK,
                    );
                }
            }
            _ => {
                if let Some(w) = sc
                    .queries
                    .first()
                    .and_then(|q| q.iter().find(|w| t >= w.s - 0.08))
                    .or_else(|| sc.words.first())
                {
                    let row = sc
                        .queries
                        .iter()
                        .position(|q| q.iter().any(|x| x.text == w.text))
                        .unwrap_or(0) as f32;
                    self.draw_word(
                        &cam,
                        "type",
                        &w.text,
                        [-120.0 * k + row * 12.0 * k, row * 34.0 * k, 0.0],
                        0.7 * k,
                        1.0,
                        INK,
                    );
                }
            }
        }
        Ok(self.fb.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::build_words;
    use crate::types::AlignedLine;

    fn sample_words() -> (Vec<Word>, Vec<crate::types::CaptionLine>) {
        let lines = vec![
            AlignedLine {
                text: "one two".into(),
                chars: (0..7)
                    .map(|i| [i as f64 * 0.1, i as f64 * 0.1 + 0.1])
                    .collect(),
            },
            AlignedLine {
                text: "three four".into(),
                chars: (0..10)
                    .map(|i| [2.0 + i as f64 * 0.1, 2.0 + i as f64 * 0.1 + 0.1])
                    .collect(),
            },
            AlignedLine {
                text: "five six".into(),
                chars: (0..8)
                    .map(|i| [4.0 + i as f64 * 0.1, 4.0 + i as f64 * 0.1 + 0.1])
                    .collect(),
            },
        ];
        let b = build_words(&lines, Some("en"), 0.0, 6.0, 0.0);
        (b.words, b.captions)
    }

    #[test]
    fn arrange_slots_long() {
        assert_eq!(slots_for_mp(&[0.0], None), 1);
        assert!(slots_for_mp(&[0.0, 1.0, 2.0], Some(10.0)) >= 1);
        let starts: Vec<f64> = (0..15).map(|i| i as f64 * 1.2).collect();
        let arr = arrange_mp(&starts, Some(20.0));
        assert_eq!(arr[0].kind, "orbit");
        assert_eq!(arr[1].kind, "punch");
        assert_eq!(arr.last().unwrap().kind, "type");
    }

    #[test]
    fn renderer_deterministic_and_scene_safe() {
        let (w, caps) = sample_words();
        let plan = plan_mp(&w, &caps, 6.0, 4, 11, 160, 90);
        let img = crate::images::PreparedImage {
            image: image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 180, 160, 255])),
        };
        let mut r = MpRenderer::new(plan, vec![img.clone(), img], FontSet, 160, 90, 30).unwrap();
        let f1 = r.render_frame(0.5).unwrap().to_vec();
        let f2 = r.render_frame(0.5).unwrap().to_vec();
        assert_eq!(f1, f2);
        assert_eq!(f1.len(), 160 * 90 * 4);
        for t in [1.2, 2.5, 4.2, 5.8] {
            let _ = r.render_frame(t).unwrap();
        }
        let empty = plan_mp(&[], &[], 2.0, 1, 1, 160, 90);
        let mut e = MpRenderer::new(empty, vec![], FontSet, 160, 90, 30).unwrap();
        let _ = e.render_frame(0.5).unwrap();
    }
}
