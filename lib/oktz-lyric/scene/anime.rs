use std::collections::HashMap;
use std::rc::Rc;

use crate::camera::{Pose, basis, rotate, sample_track, smooth_track, to_world};
use crate::fonts::*;
use crate::glyph::GlyphCache;
use crate::images::PreparedImage;
use crate::raster::{Camera, Framebuffer, Texture, quad};
use crate::scene::FontSet;
use crate::scene::canvas::{Canvas, Fill, mix, radial_bg, rgb, rgba};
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
    pub shots: Rc<[AnimeShot]>,
    pub track: Vec<Pose>,
    pub total: f64,
    pub width: u32,
    pub height: u32,
    pub beats: Vec<f64>,
    pub captions: Vec<CaptionLine>,
    pub seed: u32,
}

fn rng(seed: u32) -> impl FnMut() -> f32 {
    let mut s = seed;
    move || {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        (s as f64 / 4294967296.0) as f32
    }
}

fn add(a: [f32; 3], b: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

pub fn plan_anime(
    words: &[Word],
    captions: &[CaptionLine],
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
    // custom JS: gambar berikutnya tiap shot, sesekali (14%) sama dengan sebelumnya
    let shot_img: Vec<usize> = if custom {
        let mut dup_rng = rng(seed ^ 0x9e37_79b1);
        let max_dup = shots.len().saturating_sub(total_img);
        let (mut cur, mut dup_used, mut last_dup) = (0usize, 0usize, false);
        (0..shots.len())
            .map(|pos| {
                if pos > 0 {
                    let can_dup = total_img > 1 && !last_dup && dup_used < max_dup;
                    if can_dup && dup_rng() < 0.14 {
                        dup_used += 1;
                        last_dup = true;
                    } else {
                        cur = (cur + 1) % total_img;
                        last_dup = false;
                    }
                }
                cur
            })
            .collect()
    } else {
        Vec::new()
    };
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
            img: if custom { shot_img[i] } else { i },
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
        shots: out.into(),
        track,
        total,
        width,
        height,
        beats: beats.to_vec(),
        captions: captions.to_vec(),
        seed,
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

const EM: f32 = 150.0;

fn ease(k: f32) -> f32 {
    1.0 - (1.0 - k.clamp(0.0, 1.0)).powi(4)
}
fn smooth(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}
/// Skala kata JS: min(1.75*U*size, W*0.76/width).
pub fn word_scale(width: f32, size: f32, u: f32, w: f32) -> f32 {
    (1.75 * u * size).min(w * 0.76 / width.max(1.0))
}

#[derive(Clone)]
struct Layer {
    tex: Texture,
    w: f32,
    h: f32,
    ox: f32,
    oy: f32,
}
#[derive(Clone)]
struct GlyphLayers {
    adv: f32,
    face: Layer,
    glow: Layer,
    line: Layer,
}
#[derive(Clone)]
struct DecorPart {
    tex: Texture,
    w: f32,
    h: f32,
    x: f32,
    y: f32,
    z: f32,
}

fn local(b: &[[f32; 3]; 3], o: [f32; 3], x: f32, y: f32, z: f32) -> [f32; 3] {
    let v = to_world(b, x, y, z);
    [o[0] + v[0], o[1] + v[1], o[2] + v[2]]
}

pub struct AnimeRenderer {
    plan: AnimePlan,
    images: Vec<PreparedImage>,
    img_tex: HashMap<usize, (Texture, Texture)>, // (card, full)
    props: Option<(Texture, Texture, Texture)>,  // floor, door, spill
    glyphs: GlyphCache,
    glyph_layers: HashMap<(char, usize, [u8; 3], bool), GlyphLayers>,
    decor: HashMap<(usize, [u8; 3], i32, bool), Vec<DecorPart>>,
    bgs: HashMap<([u8; 3], bool), Rc<Vec<u8>>>,
    captions: HashMap<(usize, usize, usize, bool), (Rc<Vec<u8>>, u32, u32)>,
    dust: Vec<([f32; 3], f32)>,
    vignette: Vec<f32>,
    fb: Framebuffer,
    acc: Vec<u16>,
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
        let mut r = rng(plan.seed.wrapping_add(7));
        let dust = (0..520)
            .map(|_| {
                let p = [r(), r(), r()];
                let rad = 2.0 + r() * r() * 12.0;
                (p, rad)
            })
            .collect();
        let vignette = (0..height)
            .flat_map(|y| {
                (0..width).map(move |x| {
                    let d = ((x as f32 - width as f32 / 2.0) / width as f32)
                        .hypot((y as f32 - height as f32 / 2.0) / height as f32);
                    1.0 - 0.5 * ((d - 0.3) / 0.42).clamp(0.0, 1.0)
                })
            })
            .collect();
        Ok(Self {
            plan,
            images,
            img_tex: HashMap::new(),
            props: None,
            glyphs: GlyphCache::new(EM),
            glyph_layers: HashMap::new(),
            decor: HashMap::new(),
            bgs: HashMap::new(),
            captions: HashMap::new(),
            dust,
            vignette,
            fb: Framebuffer::new(width, height),
            acc: vec![0; width as usize * height as usize * 4],
            fps: fps.max(1),
        })
    }

    fn u(&self) -> f32 {
        self.fb.width.min(self.fb.height) as f32 / 720.0
    }
    fn focal(&self) -> f32 {
        1000.0 * self.fb.width.min(self.fb.height) as f32 / 720.0
    }

    fn glyph(&mut self, ch: char, style: usize, accent: [u8; 3], ink: bool) -> GlyphLayers {
        let key = (ch, style, accent, ink);
        if let Some(g) = self.glyph_layers.get(&key) {
            return g.clone();
        }
        let font = STYLE_FONTS[style];
        let probe = self
            .glyphs
            .mask(font, ch, EM, 0.0, None)
            .unwrap_or(crate::glyph::GlyphMask {
                alpha: vec![0],
                w: 1,
                h: 1,
                adv: EM * 0.5,
                left: 0.0,
                right: 0.0,
                asc: 0.0,
                desc: 0.0,
                pad: 0.0,
            });
        let (adv, left, right, asc, desc) =
            (probe.adv, probe.left, probe.right, probe.asc, probe.desc);
        let make = |cache: &mut GlyphCache,
                    pad: f32,
                    paint: &dyn Fn(&mut Canvas, &mut GlyphCache, f32, f32)|
         -> Layer {
            let w = (left + right + pad * 2.0).max(1.0);
            let h = (asc + desc + pad * 2.0).max(1.0);
            let mut c = Canvas::new(w as u32, h as u32);
            paint(&mut c, cache, pad + left, pad + asc);
            Layer {
                tex: c.to_texture(),
                w: c.width() as f32,
                h: c.height() as f32,
                ox: -adv / 2.0 - pad - left + c.width() as f32 / 2.0,
                oy: 52.0 - pad - asc + c.height() as f32 / 2.0,
            }
        };
        let ink_c = [14u8, 12, 20];
        let face = make(&mut self.glyphs, 4.0, &|c, cache, px, py| {
            let stops = if ink {
                vec![(0.0, rgb(ink_c)), (0.55, rgb(ink_c)), (1.0, rgb(ink_c))]
            } else {
                vec![
                    (0.0, rgb([255, 255, 255])),
                    (0.55, rgb(mix([255, 255, 255], accent, 0.12))),
                    (1.0, rgb(mix([255, 255, 255], accent, 0.75))),
                ]
            };
            let fill = Fill::Linear {
                x0: 0.0,
                y0: py - EM * 0.72,
                x1: 0.0,
                y1: py,
                stops,
            };
            c.draw_text(
                cache,
                font,
                EM,
                &ch.to_string(),
                px,
                py,
                0.0,
                0.0,
                &fill,
                None,
            );
        });
        let glow = make(&mut self.glyphs, 36.0, &|c, cache, px, py| {
            let s = ch.to_string();
            c.shadow(rgb(accent), 30.0, 0.0, 0.0, |t| {
                let mut cc = GlyphCache::new(EM);
                t.draw_text(
                    &mut cc,
                    font,
                    EM,
                    &s,
                    px,
                    py,
                    0.0,
                    0.0,
                    &Fill::Color(rgb(accent)),
                    None,
                );
            });
            c.draw_text(
                cache,
                font,
                EM,
                &s,
                px,
                py,
                0.0,
                0.0,
                &Fill::Color(rgb(accent)),
                None,
            );
        });
        let line = make(&mut self.glyphs, 8.0, &|c, cache, px, py| {
            c.draw_text(
                cache,
                font,
                EM,
                &ch.to_string(),
                px,
                py,
                0.0,
                0.0,
                &Fill::Color(rgb(accent)),
                Some(3.5),
            );
        });
        let g = GlyphLayers {
            adv,
            face,
            glow,
            line,
        };
        self.glyph_layers.insert(key, g.clone());
        g
    }

    fn decor_parts(&mut self, sh: &AnimeShot, width: f32) -> Vec<DecorPart> {
        let light = sh.kind == "white";
        let key = (sh.style, sh.accent, (width / 8.0).round() as i32, light);
        if let Some(d) = self.decor.get(&key) {
            return d.clone();
        }
        let col = rgb(sh.accent);
        let w = width.max(260.0);
        let h = EM;
        let mut parts: Vec<DecorPart> = Vec::new();
        let mut part =
            |pw: f32, ph: f32, x: f32, y: f32, z: f32, paint: &dyn Fn(&mut Canvas, f32, f32)| {
                let mut c = Canvas::new((pw + 8.0).ceil() as u32, (ph + 8.0).ceil() as u32);
                c.translate(4.0, 4.0);
                paint(&mut c, pw, ph);
                parts.push(DecorPart {
                    tex: c.to_texture(),
                    w: c.width() as f32,
                    h: c.height() as f32,
                    x,
                    y,
                    z,
                });
            };
        match sh.style {
            0 => part(w * 1.1, 26.0, 0.0, h * 0.68, 0.0, &|g, pw, _| {
                g.fill_rect(0.0, 12.0, pw / 2.0 - 26.0, 3.0, &Fill::Color(col));
                g.fill_rect(
                    pw / 2.0 + 26.0,
                    12.0,
                    pw / 2.0 - 26.0,
                    3.0,
                    &Fill::Color(col),
                );
                g.translate(pw / 2.0, 13.0);
                g.rotate(std::f32::consts::FRAC_PI_4);
                g.fill_rect(-7.0, -7.0, 14.0, 14.0, &Fill::Color(rgb([255, 255, 255])));
            }),
            2 => {
                let bar = |g: &mut Canvas, pw: f32, ph: f32| {
                    if let Some(p) = crate::scene::canvas::polygon_path(&[
                        (24.0, 0.0),
                        (pw, 0.0),
                        (pw - 24.0, ph),
                        (0.0, ph),
                    ]) {
                        g.fill_path(&p, &Fill::Color(col));
                    }
                };
                part(w + 90.0, h * 1.08, 16.0, 14.0, 44.0, &|g, pw, ph| {
                    if let Some(p) = crate::scene::canvas::polygon_path(&[
                        (24.0, 0.0),
                        (pw, 0.0),
                        (pw - 24.0, ph),
                        (0.0, ph),
                    ]) {
                        g.fill_path(&p, &Fill::Color(rgba([255, 255, 255], 0.35)));
                    }
                });
                part(w + 90.0, h * 1.08, 0.0, 0.0, 18.0, &bar);
            }
            3 => part(w + 100.0, h * 1.35, 0.0, 0.0, 30.0, &|g, pw, ph| {
                if !light {
                    g.fill_rect(0.0, 0.0, pw, ph, &Fill::Color(rgba([0, 0, 0], 0.30)));
                }
                let line_c = if light {
                    rgba([20, 18, 28], 0.45)
                } else {
                    rgba([255, 255, 255], 0.45)
                };
                g.stroke_rect(12.0, 12.0, pw - 24.0, ph - 24.0, 2.0, line_c);
                for (x, y, dx, dy) in [
                    (0.0, 0.0, 1.0, 1.0),
                    (pw, 0.0, -1.0, 1.0),
                    (0.0, ph, 1.0, -1.0),
                    (pw, ph, -1.0, -1.0),
                ] {
                    g.fill_rect(
                        x.min(x + 46.0 * dx),
                        y.min(y + 7.0 * dy),
                        46.0,
                        7.0,
                        &Fill::Color(col),
                    );
                    g.fill_rect(
                        x.min(x + 7.0 * dx),
                        y.min(y + 46.0 * dy),
                        7.0,
                        46.0,
                        &Fill::Color(col),
                    );
                }
            }),
            4 => part(w * 1.05, 70.0, 0.0, h * 0.66, 12.0, &|g, pw, _| {
                let mut r = rng(width as i32 as u32);
                for _ in 0..9 {
                    let lw = 2.0 + r() * 7.0;
                    g.set_alpha(0.35 + r() * 0.5);
                    let mut pb = tiny_skia::PathBuilder::new();
                    pb.move_to(8.0 + r() * 40.0, 30.0 + r() * 22.0);
                    pb.quad_to(
                        pw / 2.0,
                        8.0 + r() * 30.0,
                        pw - 8.0 - r() * 40.0,
                        20.0 + r() * 24.0,
                    );
                    if let Some(p) = pb.finish() {
                        g.stroke_path(&p, lw, col, tiny_skia::LineCap::Round);
                    }
                }
                g.set_alpha(1.0);
            }),
            _ => {}
        }
        self.decor.insert(key, parts.clone());
        parts
    }

    fn image_tex(&mut self, n: usize) -> Option<(Texture, Texture)> {
        if self.images.is_empty() {
            return None;
        }
        let i = n % self.images.len();
        if let Some(t) = self.img_tex.get(&i) {
            return Some(t.clone());
        }
        let img = self.images[i].image.clone();
        let mut card = Canvas::new(704, 416);
        card.shadow(rgba([255, 255, 255], 0.8), 26.0, 0.0, 0.0, |t| {
            t.fill_rect(32.0, 32.0, 640.0, 352.0, &Fill::Color(rgb([255, 255, 255])));
        });
        card.fill_rect(32.0, 32.0, 640.0, 352.0, &Fill::Color(rgb([255, 255, 255])));
        card.draw_image_cover(&img, 42.0, 42.0, 620.0, 332.0);
        let mut full = Canvas::new(964, 544);
        full.draw_image_cover(&img, 2.0, 2.0, 960.0, 540.0);
        let t = (card.to_texture(), full.to_texture());
        self.img_tex.insert(i, t.clone());
        Some(t)
    }

    fn props(&mut self) -> (Texture, Texture, Texture) {
        if let Some(p) = &self.props {
            return p.clone();
        }
        let mut floor = Canvas::new(516, 516);
        floor.translate(2.0, 2.0);
        floor.fill_rect(
            0.0,
            0.0,
            512.0,
            512.0,
            &Fill::Linear {
                x0: 0.0,
                y0: 0.0,
                x1: 0.0,
                y1: 512.0,
                stops: vec![(0.0, rgb([58, 31, 12])), (1.0, rgb([141, 90, 52]))],
            },
        );
        let mut r = rng(9);
        let mut x = 0.0;
        while x < 512.0 {
            floor.fill_rect(
                x,
                0.0,
                62.0,
                512.0,
                &Fill::Color(rgba([30, 12, 2], 0.08 + r() * 0.2)),
            );
            floor.fill_rect(x, 0.0, 4.0, 512.0, &Fill::Color(rgba([20, 8, 2], 0.7)));
            floor.fill_rect(
                x,
                r() * 500.0,
                64.0,
                4.0,
                &Fill::Color(rgba([20, 8, 2], 0.7)),
            );
            x += 64.0;
        }
        let mut door = Canvas::new(200, 440);
        door.shadow(rgb([255, 255, 255]), 40.0, 0.0, 0.0, |t| {
            t.fill_rect(45.0, 45.0, 110.0, 390.0, &Fill::Color(rgb([255, 255, 255])));
        });
        door.fill_rect(45.0, 45.0, 110.0, 390.0, &Fill::Color(rgb([255, 255, 255])));
        let mut spill = Canvas::new(260, 260);
        if let Some(p) = crate::scene::canvas::polygon_path(&[
            (90.0, 256.0),
            (170.0, 256.0),
            (256.0, 4.0),
            (4.0, 4.0),
        ]) {
            spill.fill_path(
                &p,
                &Fill::Linear {
                    x0: 0.0,
                    y0: 256.0,
                    x1: 0.0,
                    y1: 0.0,
                    stops: vec![
                        (0.0, rgb([255, 255, 255])),
                        (1.0, rgba([255, 255, 255], 0.1)),
                    ],
                },
            );
        }
        let p = (floor.to_texture(), door.to_texture(), spill.to_texture());
        self.props = Some(p.clone());
        p
    }

    fn background(&mut self, accent: [u8; 3], white: bool) -> Rc<Vec<u8>> {
        let key = (accent, white);
        if let Some(bg) = self.bgs.get(&key) {
            return bg.clone();
        }
        let (w, h) = (self.fb.width, self.fb.height);
        let (c0, c1) = if white {
            (rgb([255, 255, 255]), rgb([220, 219, 228]))
        } else {
            (rgb(mix([10, 8, 18], accent, 0.16)), rgb([2, 1, 5]))
        };
        let bg = Rc::new(radial_bg(
            w,
            h,
            w as f32 / 2.0,
            h as f32 * 0.45,
            w.max(h) as f32 * 0.65,
            c0,
            c1,
        ));
        self.bgs.insert(key, bg.clone());
        bg
    }

    fn draw_word(&mut self, cam: &Camera, sh: &AnimeShot, age: f32, center: [f32; 3], alpha: f32) {
        let white = sh.kind == "white";
        let ink = white || sh.style == 2;
        let list: Vec<char> = sh.text.chars().collect();
        let glyphs: Vec<GlyphLayers> = list
            .iter()
            .map(|ch| self.glyph(*ch, sh.style, sh.accent, ink))
            .collect();
        let track = if sh.style == 3 || sh.style == 0 {
            4.0
        } else {
            2.0
        };
        let width: f32 = glyphs.iter().map(|g| g.adv + track).sum::<f32>() - track;
        let u = self.u();
        let scale = word_scale(width, sh.size, u, self.fb.width as f32);
        let b = basis(sh.rot[0], sh.rot[1], sh.rot[2]);
        let vec = |x: f32, y: f32, z: f32| to_world(&b, x, y, z);

        let grow = ease(age / 0.55);
        for p in self.decor_parts(sh, width) {
            quad(
                &mut self.fb,
                cam,
                &p.tex,
                local(&b, center, p.x * scale, p.y * scale, p.z * u),
                vec(p.w / 2.0 * scale * grow, 0.0, 0.0),
                vec(0.0, p.h / 2.0 * scale, 0.0),
                alpha * smooth(age / 0.2),
                [255, 255, 255],
                0.0,
                1.0,
            );
        }

        let dur = (sh.e - sh.s) as f32;
        let length = (dur * 0.7).clamp(0.2, 0.6);
        let stagger = (dur * 0.3 / list.len().max(1) as f32).min(0.045);
        struct Part {
            g: GlyphLayers,
            cx: f32,
            dy: f32,
            dz: f32,
            yaw: f32,
            pitch: f32,
            roll: f32,
            a: f32,
        }
        let mut parts: Vec<Part> = Vec::new();
        let mut x = -width / 2.0;
        for (i, g) in glyphs.into_iter().enumerate() {
            let cx = x + g.adv / 2.0;
            x += g.adv + track;
            if list[i] == ' ' {
                continue;
            }
            let k = ((age + 0.05 - i as f32 * stagger) / length).clamp(0.0, 1.0);
            if k <= 0.0 {
                continue;
            }
            let m = 1.0 - ease(k);
            let (mut dy, mut dz, mut yaw, mut pitch, mut roll) = (0.0, 0.0, 0.0, 0.0, 0.0);
            match sh.anim {
                0 => {
                    dz = m * 520.0;
                    yaw = m * 0.9;
                }
                1 => {
                    pitch = -m * 1.25;
                    dy = m * 40.0;
                }
                2 => dz = -m * 330.0,
                3 => {
                    dy = m * 120.0;
                    roll = m * 0.35;
                }
                _ => yaw = m * 1.3,
            }
            parts.push(Part {
                g,
                cx,
                dy,
                dz,
                yaw,
                pitch,
                roll,
                a: alpha * smooth(k * 2.2),
            });
        }
        // place(): pusat + vektor R/D lapis, persis JS
        let place = |p: &Part, layer: &Layer, z: f32, grow: f32| {
            let r = rotate(
                [layer.w / 2.0 * scale * grow, 0.0, 0.0],
                p.yaw,
                p.pitch,
                p.roll,
            );
            let d = rotate(
                [0.0, layer.h / 2.0 * scale * grow, 0.0],
                p.yaw,
                p.pitch,
                p.roll,
            );
            (
                local(
                    &b,
                    center,
                    (p.cx + layer.ox) * scale * grow,
                    (p.dy + layer.oy) * scale * grow,
                    p.dz * u + z,
                ),
                vec(r[0], r[1], r[2]),
                vec(d[0], d[1], d[2]),
            )
        };
        if sh.style == 1 && !white {
            for p in &parts {
                let (c, r, d) = place(p, &p.g.line, 130.0 * u, 1.2);
                quad(
                    &mut self.fb,
                    cam,
                    &p.g.line.tex,
                    c,
                    r,
                    d,
                    p.a * 0.55,
                    [255, 255, 255],
                    0.0,
                    1.0,
                );
            }
        }
        if !white && sh.style != 2 {
            for p in &parts {
                let (c, r, d) = place(p, &p.g.glow, 42.0 * u, 1.0);
                quad(
                    &mut self.fb,
                    cam,
                    &p.g.glow.tex,
                    c,
                    r,
                    d,
                    p.a * 0.8,
                    [255, 255, 255],
                    0.0,
                    1.0,
                );
            }
        }
        let depth = match sh.style {
            0 | 4 => 3,
            2 => 2,
            _ => 6,
        };
        let side = if white {
            [125, 122, 135]
        } else {
            mix(sh.accent, [20, 10, 35], 0.3)
        };
        for layer in (1..=depth).rev() {
            for p in &parts {
                let (c, r, d) = place(p, &p.g.face, layer as f32 * 5.5 * u, 1.0);
                let tint = if ink { [255, 255, 255] } else { side };
                quad(
                    &mut self.fb,
                    cam,
                    &p.g.face.tex,
                    c,
                    r,
                    d,
                    p.a,
                    tint,
                    0.0,
                    1.0,
                );
            }
        }
        for p in &parts {
            let (c, r, d) = place(p, &p.g.face, 0.0, 1.0);
            quad(
                &mut self.fb,
                cam,
                &p.g.face.tex,
                c,
                r,
                d,
                p.a,
                [255, 255, 255],
                0.0,
                1.0,
            );
        }
    }

    fn draw_shot(&mut self, cam: &Camera, sh: &AnimeShot, t: f64, alpha: f32) {
        let age = (t - sh.s).max(0.0) as f32;
        let b = basis(sh.rot[0], sh.rot[1], sh.rot[2]);
        let u = self.u();
        let at = |x: f32, y: f32, z: f32| local(&b, sh.pos, x * u, y * u, z * u);
        let vec = |x: f32, y: f32, z: f32| to_world(&b, x * u, y * u, z * u);
        let wide = self.fb.width as f32 / u;
        let tall = self.fb.height as f32 / u;
        let tex = self.image_tex(sh.img);
        let plane = |fb: &mut Framebuffer,
                     tx: &Texture,
                     c: [f32; 3],
                     w: f32,
                     h: f32,
                     rot: [f32; 3],
                     a: f32,
                     tint: [u8; 3]| {
            let r = rotate([w / 2.0, 0.0, 0.0], rot[0], rot[1], rot[2]);
            let d = rotate([0.0, h / 2.0, 0.0], rot[0], rot[1], rot[2]);
            quad(
                fb,
                cam,
                tx,
                at(c[0], c[1], c[2]),
                vec(r[0], r[1], r[2]),
                vec(d[0], d[1], d[2]),
                a * alpha,
                tint,
                0.0,
                1.0,
            );
        };
        let mut word_y = 0.0f32;
        match sh.kind.as_str() {
            "full" => {
                if let Some((_, full)) = &tex {
                    let k = 1.7 + age * 0.035;
                    plane(
                        &mut self.fb,
                        full,
                        [sh.side * age * 26.0, 0.0, 480.0],
                        wide * k,
                        tall * k,
                        [0.0; 3],
                        1.0,
                        [165, 165, 175],
                    );
                }
                word_y = tall * 0.09;
            }
            "card" => {
                if let Some((card, _)) = &tex {
                    let swing = (1.0 - ease(age / 1.1)) * 0.7;
                    plane(
                        &mut self.fb,
                        card,
                        [sh.side * 150.0, -110.0, 260.0],
                        wide * 0.62,
                        wide * 0.62 * 416.0 / 704.0,
                        [-sh.side * (0.36 + swing), 0.0, sh.side * 0.04],
                        1.0,
                        [255, 255, 255],
                    );
                }
                word_y = 100.0;
            }
            "floor" => {
                let (floor, _, _) = self.props();
                quad(
                    &mut self.fb,
                    cam,
                    &floor,
                    at(0.0, 260.0, 300.0),
                    vec(1500.0, 0.0, 0.0),
                    vec(0.0, 0.0, -1400.0),
                    alpha,
                    [255, 255, 255],
                    0.0,
                    1.0,
                );
                if let Some((card, _)) = &tex {
                    plane(
                        &mut self.fb,
                        card,
                        [-sh.side * 270.0, 30.0, 440.0],
                        640.0,
                        378.0,
                        [sh.side * 0.45, 0.0, 0.0],
                        1.0,
                        [255, 255, 255],
                    );
                }
                word_y = 80.0;
            }
            "door" => {
                let (_, door, spill) = self.props();
                plane(
                    &mut self.fb,
                    &door,
                    [0.0, -90.0, 500.0],
                    330.0,
                    730.0,
                    [0.0; 3],
                    1.0,
                    [255, 255, 255],
                );
                quad(
                    &mut self.fb,
                    cam,
                    &spill,
                    at(0.0, 260.0, 0.0),
                    vec(520.0, 0.0, 0.0),
                    vec(0.0, 0.0, 500.0),
                    alpha,
                    [255, 255, 255],
                    0.0,
                    1.0,
                );
            }
            "white" => {
                if let Some((card, _)) = &tex {
                    plane(
                        &mut self.fb,
                        card,
                        [sh.side * 120.0, -130.0, 280.0],
                        700.0,
                        414.0,
                        [-sh.side * 0.32, 0.05, 0.0],
                        1.0,
                        [255, 255, 255],
                    );
                }
                word_y = 100.0;
            }
            _ => {
                if sh.i % 2 == 1 {
                    if let Some((card, _)) = &tex {
                        plane(
                            &mut self.fb,
                            card,
                            [sh.side * 600.0, -220.0, 700.0],
                            520.0,
                            307.0,
                            [-sh.side * 0.8, 0.0, 0.1],
                            0.6,
                            [255, 255, 255],
                        );
                    }
                }
            }
        }
        if !sh.text.is_empty() {
            let center = at(0.0, word_y, 0.0);
            self.draw_word(cam, sh, age, center, alpha);
        }
    }

    fn particles(&mut self, cam: &Camera, target: [f32; 3], color: [u8; 3], t: f64) {
        let u = self.u();
        let f = self.focal();
        let (w, h) = (self.fb.width as f32, self.fb.height as f32);
        let box_ = 2600.0 * u;
        let dust = self.dust.clone();
        for (p, pr) in dust {
            let mut world = [0.0f32; 3];
            for i in 0..3 {
                let v = p[i] * box_ + if i == 1 { -t as f32 * 24.0 * u } else { 0.0 };
                world[i] = v + box_ * ((target[i] - v) / box_).round();
            }
            let q = [
                world[0] - cam.pos[0],
                world[1] - cam.pos[1],
                world[2] - cam.pos[2],
            ];
            let dot = |a: [f32; 3]| q[0] * a[0] + q[1] * a[1] + q[2] * a[2];
            let z = dot(cam.f);
            if z < 150.0 * u {
                continue;
            }
            let x = w / 2.0 + f * dot(cam.r) / z;
            let y = h / 2.0 + f * dot(cam.d) / z;
            let rad = (pr * u * f / z).clamp(1.2, 24.0 * u);
            if x < -rad || x > w + rad || y < -rad || y > h + rad {
                continue;
            }
            let edge = ((1300.0 * u
                - (0..3)
                    .map(|i| (world[i] - target[i]).abs())
                    .fold(0.0f32, f32::max))
                / (260.0 * u))
                .clamp(0.0, 1.0);
            let alpha = edge
                * (1.5 - z / (1700.0 * u)).clamp(0.0, 1.0)
                * ((z - 150.0 * u) / (200.0 * u)).clamp(0.0, 1.0)
                * if rad > 9.0 * u { 0.3 } else { 0.75 };
            if alpha < 0.02 {
                continue;
            }
            let j0 = ((y - rad).floor() as i32).max(0);
            let j1 = ((y + rad + 1.0).floor() as i32).min(h as i32);
            let i0 = ((x - rad).floor() as i32).max(0);
            let i1 = ((x + rad + 1.0).floor() as i32).min(w as i32);
            for j in j0..j1 {
                for i in i0..i1 {
                    let a = ((rad - (i as f32 - x).hypot(j as f32 - y)) / (rad * 0.45 + 0.7))
                        .clamp(0.0, 1.0)
                        * alpha;
                    if a <= 0.0 {
                        continue;
                    }
                    let o = (j as usize * self.fb.width as usize + i as usize) * 4;
                    for c in 0..3 {
                        self.fb.data[o + c] = (self.fb.data[o + c] as f32
                            + (color[c] as f32 - self.fb.data[o + c] as f32) * a)
                            .clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }

    fn caption_tex(&mut self, sh: &AnimeShot) -> Option<(Rc<Vec<u8>>, u32, u32)> {
        let line_id = sh.line_id?;
        let white = sh.kind == "white";
        let key = (line_id, sh.from, sh.to, white);
        if let Some(t) = self.captions.get(&key) {
            return Some(t.clone());
        }
        let all = self
            .plan
            .captions
            .iter()
            .find(|c| c.id == line_id)?
            .tokens
            .clone();
        let first = (sh.from as i32 - 3).clamp(0, (all.len() as i32 - 7).max(0)) as usize;
        let tokens: Vec<String> = all.iter().skip(first).take(7).cloned().collect();
        let u = self.u();
        let w = self.fb.width;
        let mut size = 25.0 * u;
        let measure = |cache: &mut GlyphCache, size: f32| -> f32 {
            tokens
                .iter()
                .map(|t| {
                    t.chars()
                        .map(|ch| cache.adv(LAPOP, ch, size).unwrap_or(size * 0.5))
                        .sum::<f32>()
                        + size * 0.65
                })
                .sum::<f32>()
                - size * 0.65
        };
        let mut total = measure(&mut self.glyphs, size);
        if total > w as f32 * 0.9 {
            size *= w as f32 * 0.9 / total;
            total = measure(&mut self.glyphs, size);
        }
        let mut c = Canvas::new(w, (70.0 * u).ceil() as u32);
        let mut x = (w as f32 - total) / 2.0;
        for (i, word) in tokens.iter().enumerate() {
            let on = first + i >= sh.from && first + i <= sh.to;
            let ww: f32 = word
                .chars()
                .map(|ch| self.glyphs.adv(LAPOP, ch, size).unwrap_or(size * 0.5))
                .sum();
            let col = if on {
                rgb(sh.accent)
            } else if white {
                rgba([20, 18, 28], 0.55)
            } else {
                rgba([255, 255, 255], 0.6)
            };
            // textBaseline middle: baseline kira-kira tengah + 0.35em
            let baseline = c.height() as f32 / 2.0 + size * 0.35;
            c.draw_text(
                &mut self.glyphs,
                LAPOP,
                size,
                word,
                x,
                baseline,
                0.0,
                0.0,
                &Fill::Color(col),
                None,
            );
            if on {
                c.fill_rect(
                    x,
                    c.height() as f32 / 2.0 + size * 0.72,
                    ww,
                    3.0 * u,
                    &Fill::Color(rgb(sh.accent)),
                );
            }
            x += ww + size * 0.65;
        }
        let t = (Rc::new(c.data().to_vec()), c.width(), c.height());
        self.captions.insert(key, t.clone());
        Some(t)
    }

    fn scene3d(&mut self, t: f64, sh: &AnimeShot, prev: Option<&AnimeShot>) {
        let pose = sample_track(&self.plan.track, t);
        let [x, y, z, yaw, pitch, roll, dist] = pose;
        let mut beat = -9.0f64;
        for b in &self.plan.beats {
            if *b > t {
                break;
            }
            beat = *b;
        }
        let q = (t - beat) * 11.0;
        let pulse = if q > 0.0 { q * (1.0 - q).exp() } else { 0.0 } as f32;
        let b = basis(
            yaw + (t * 0.9).sin() as f32 * 0.018,
            pitch + (t * 0.7).cos() as f32 * 0.012,
            roll,
        );
        let target = [x, y, z];
        let d = dist * (1.0 - pulse * 0.022);
        let cam = Camera {
            r: b[0],
            d: b[1],
            f: b[2],
            pos: [
                target[0] - b[2][0] * d,
                target[1] - b[2][1] * d,
                target[2] - b[2][2] * d,
            ],
            focal: self.focal(),
            near: 40.0,
        };
        let age = (t - sh.s).max(0.0) as f32;
        let white = sh.kind == "white";
        let bg = self.background(sh.accent, white);
        self.fb.data.copy_from_slice(&bg);
        if let Some(prev) = prev {
            if age < 0.2 && (prev.kind == "white") != white {
                let old = self.background(prev.accent, !white);
                let k = 1.0 - smooth(age / 0.2);
                for o in 0..self.fb.data.len() {
                    self.fb.data[o] = (self.fb.data[o] as f32
                        + (old[o] as f32 - self.fb.data[o] as f32) * k)
                        .clamp(0.0, 255.0) as u8;
                }
            }
        }
        let color = if white {
            [30, 28, 40]
        } else {
            mix(sh.accent, [255, 255, 255], 0.55)
        };
        self.particles(&cam, target, color, t);
        if let Some(prev) = prev {
            if (prev.kind == "white") == white {
                let fade = 1.0 - smooth((age - 0.05) / 0.5);
                if fade > 0.0 {
                    let prev = prev.clone();
                    self.draw_shot(&cam, &prev, t, fade);
                }
            }
        }
        self.draw_shot(&cam, sh, t, 1.0);
    }

    pub fn render_frame(&mut self, t: f64) -> Result<&[u8], String> {
        if self.plan.shots.is_empty() {
            self.fb.clear([2, 1, 5, 255]);
            return Ok(self.fb.as_slice());
        }
        let mut idx = self.plan.shots.len() - 1;
        for (i, sh) in self.plan.shots.iter().enumerate() {
            if t < sh.e {
                idx = i;
                break;
            }
        }
        let sh = self.plan.shots[idx].clone();
        let prev = if idx > 0 {
            Some(self.plan.shots[idx - 1].clone())
        } else {
            None
        };
        let age = (t - sh.s).max(0.0) as f32;
        // motion blur JS: sampel berdasarkan kecepatan kamera
        let a = sample_track(&self.plan.track, t);
        let b = sample_track(&self.plan.track, t + 1.0 / self.fps as f64);
        let u = self.u();
        let f = self.focal();
        let speed = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt()
            * f
            / a[6].max(1.0)
            + ((b[3] - a[3]).powi(2) + (b[4] - a[4]).powi(2) + (b[5] - a[5]).powi(2)).sqrt()
                * f
                * 0.6;
        let samples = if speed > 34.0 * u {
            3
        } else if speed > 12.0 * u {
            2
        } else {
            1
        };
        if samples == 1 {
            self.scene3d(t, &sh, prev.as_ref());
        } else {
            self.acc.iter_mut().for_each(|v| *v = 0);
            for s in 0..samples {
                self.scene3d(
                    t + (s as f64 / samples as f64) * 0.7 / self.fps as f64,
                    &sh,
                    prev.as_ref(),
                );
                for (acc, v) in self.acc.iter_mut().zip(self.fb.data.iter()) {
                    *acc += *v as u16;
                }
            }
            for (v, acc) in self.fb.data.iter_mut().zip(self.acc.iter()) {
                *v = (acc / samples as u16) as u8;
            }
        }
        let flash = if sh.i % 5 == 0 && sh.i > 0 && age < 0.22 {
            0.28 * (1.0 - smooth(age / 0.22))
        } else {
            0.0
        };
        let white = sh.kind == "white";
        // Identitas persis: v=1, flash=0 => (x*1+0).clamp = x dan
        // alpha sudah 255 dari scene3d; pass bisa dilewati.
        if !(white && flash == 0.0) {
            for p in 0..self.vignette.len() {
                let v = if white { 1.0 } else { self.vignette[p] };
                let o = p * 4;
                for c in 0..3 {
                    self.fb.data[o + c] =
                        (self.fb.data[o + c] as f32 * v + 255.0 * flash).clamp(0.0, 255.0) as u8;
                }
                self.fb.data[o + 3] = 255;
            }
        }
        if sh.line_id.is_some() {
            if let Some((data, cw, ch)) = self.caption_tex(&sh) {
                let alpha = if sh.from == 0 { smooth(age / 0.2) } else { 1.0 };
                let top = (self.fb.height as f32 * 0.935 - ch as f32 / 2.0).round() as i32;
                crate::scene::canvas::blit_premul_fb(&mut self.fb, &data, cw, ch, 0, top, alpha);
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
            ..Default::default()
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
        (
            plan,
            vec![PreparedImage::new(img.clone()), PreparedImage::new(img)],
        )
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
    fn custom_image_dup_matches_js() {
        // ekspektasi dari logika dup JS (rng seed^0x9e3779b1, 14%)
        let words: Vec<Word> = (0..20)
            .map(|i| Word {
                text: format!("W{i}"),
                s: i as f64,
                e: i as f64 + 0.5,
                line_id: 0,
                from: i,
                to: i,
            })
            .collect();
        let plan = plan_anime(&words, &[], &[], 20.0, 42, true, 3, 1280, 720);
        let imgs: Vec<usize> = plan.shots.iter().map(|s| s.img).collect();
        assert_eq!(
            imgs,
            vec![0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 0, 1, 2, 0, 1, 2, 2, 0, 1, 2]
        );
    }

    #[test]
    fn word_scale_matches_js() {
        // kata pendek: 1.75*U*size; kata panjang: cap 0.76W/width
        assert!((word_scale(100.0, 1.0, 1.0, 1280.0) - 1.75).abs() < 1e-6);
        assert!((word_scale(2000.0, 1.12, 1.0, 1280.0) - 1280.0 * 0.76 / 2000.0).abs() < 1e-6);
    }

    #[test]
    fn renderer_frames_are_valid_and_deterministic() {
        let (plan, imgs) = sample_plan();
        let mut r = AnimeRenderer::new(plan, imgs, FontSet, 160, 90, 30).unwrap();
        let f1 = r.render_frame(0.5).unwrap().to_vec();
        let f2 = r.render_frame(0.5).unwrap().to_vec();
        assert_eq!(f1.len(), 160 * 90 * 4);
        assert_eq!(f1, f2);
        // ada piksel terang (teks/panel), bukan bg polos
        assert!(f1.chunks_exact(4).any(|p| p[0] > 180 && p[1] > 180));
    }

    #[test]
    fn empty_words_render_does_not_panic() {
        let plan = plan_anime(&[], &[], &[], 1.0, 1, false, 0, 160, 90);
        let mut r = AnimeRenderer::new(plan, vec![], FontSet, 160, 90, 30).unwrap();
        let f = r.render_frame(0.2).unwrap();
        assert_eq!(f.len(), 160 * 90 * 4);
    }
}
