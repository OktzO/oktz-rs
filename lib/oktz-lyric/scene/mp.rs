use std::collections::HashMap;
use std::rc::Rc;

use crate::fonts::{MPBOLD, MPCLEAN, MPHAND, MPTALL};
use crate::images::PreparedImage;
use crate::plan::arrange_mp;
pub use crate::plan::slots_for_mp;
use crate::raster::{Camera, Framebuffer, Texture, quad};
use crate::scene::FontSet;
use crate::scene::canvas::{Canvas, Fill, polygon_path, radial_bg2, rgb, rgba};
use crate::scene::word3d::{
    GlyphCfg, GlyphKind, Letters, back_out, cam_at, cap, clamp01, ease_out, follow, lerp,
    make_camera_js, rng, rotate_js, sheet, smoother,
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
    pub scenes: Rc<[MpScene]>,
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
        scenes: scenes.into(),
        duration,
        width,
        height,
    }
}

const WHITE: [u8; 3] = [250, 250, 250];
const EM: f32 = 190.0;
const D0: f32 = 900.0;
const TUNNEL: f32 = 720.0;
const ROW: f32 = 175.0;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Hand,
    Tall,
    Bold,
    Clean,
}
impl Kind {
    fn font(self) -> &'static str {
        match self {
            Kind::Hand => MPHAND,
            Kind::Tall => MPTALL,
            Kind::Bold => MPBOLD,
            Kind::Clean => MPCLEAN,
        }
    }
    fn track(self) -> f32 {
        match self {
            Kind::Hand => 0.0,
            Kind::Tall => 0.012,
            Kind::Bold => -0.03,
            Kind::Clean => -0.008,
        }
    }
    /// faux-bold px EM untuk weight 700/600.
    fn faux(self) -> f32 {
        match self {
            Kind::Bold => EM * 0.052,
            Kind::Clean => EM * 0.036,
            _ => 0.0,
        }
    }
}

fn type_dur(w: &Word) -> f64 {
    ((w.e - w.s) * 0.6).clamp(0.08, 0.34)
}
fn typed(w: &Word, t: f64) -> String {
    let n = w.text.chars().count();
    let k = ((t - w.s) / type_dur(w)).clamp(0.0, 1.0);
    w.text
        .chars()
        .take((n as f64 * k).ceil() as usize)
        .collect()
}
fn word_index(words: &[Word], t: f64) -> usize {
    let mut i = 0;
    while i + 1 < words.len() && t >= words[i + 1].s - 0.06 {
        i += 1;
    }
    i
}
fn line_at(sc: &MpScene, t: f64) -> usize {
    let mut i = 0;
    while i + 1 < sc.queries.len() && t >= sc.queries[i + 1][0].s - 0.1 {
        i += 1;
    }
    i
}
fn punch_state(sc: &MpScene, t: f64) -> (usize, f64, bool) {
    let mut index = 0;
    while index + 1 < sc.words.len() && t >= sc.words[index + 1].s - 0.04 {
        index += 1;
    }
    let word = &sc.words[index];
    let beats = (((t - word.s) / 0.8).floor()).max(0.0) as i64;
    let since = if beats > 0 {
        word.s + beats as f64 * 0.8
    } else {
        word.s
    };
    (index, since, (index as i64 + beats) % 2 == 0)
}

#[derive(Clone)]
struct TurnItem {
    word: Word,
    size: f32,
    width: f32,
    lx: f32,
    ly: f32,
    x: f32,
    y: f32,
    angle: f32,
    block: usize,
    color: [u8; 3],
}
#[derive(Clone)]
struct TurnLayout {
    blocks: Vec<Vec<Vec<TurnItem>>>, // block -> rows -> items
    items: Vec<TurnItem>,
}
#[derive(Clone)]
struct TypeRow {
    items: Vec<(Word, f32, f32)>, // word, x, width
    width: f32,
    y: f32,
}
#[derive(Clone)]
struct TypeLayout {
    size: f32,
    rows: Vec<TypeRow>,
    stretch: Option<(Word, String, f32, f32, f32)>, // word, base, y, size, width
}

pub struct MpRenderer {
    plan: MpPlan,
    images: Vec<PreparedImage>,
    letters: Letters,
    tex: HashMap<String, Texture>,
    turn_layouts: HashMap<usize, TurnLayout>,
    type_layouts: HashMap<usize, TypeLayout>,
    tile_layouts: HashMap<(usize, i64), (Vec<(Word, String, f32, bool, f32, f32)>, f32)>,
    bgs: HashMap<&'static str, Rc<Vec<u8>>>,
    track: Vec<[f32; 7]>,
    fb: Framebuffer,
    acc: Vec<u16>,
    fps: u32,
}

struct Word3dOpts<'a> {
    kind: Kind,
    text: &'a str,
    x: f32,
    y: f32,
    z: f32,
    angle: f32,
    size: f32,
    color: [u8; 3],
    t: f64,
    at: f64,
    dur: f64,
    alpha: f32,
    style: GlyphKind,
    depth: i32,
    align_left: bool,
    fly: f32,
    yaw: f32,
}
impl<'a> Word3dOpts<'a> {
    fn new(kind: Kind, text: &'a str, size: f32, color: [u8; 3], t: f64, at: f64) -> Self {
        Self {
            kind,
            text,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            angle: 0.0,
            size,
            color,
            t,
            at,
            dur: 0.25,
            alpha: 1.0,
            style: GlyphKind::Solid,
            depth: 0,
            align_left: false,
            fly: 1.0,
            yaw: 0.0,
        }
    }
}

impl MpRenderer {
    pub fn new(
        plan: MpPlan,
        images: Vec<PreparedImage>,
        _fonts: FontSet,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<Self, String> {
        let mut r = Self {
            plan,
            images,
            letters: Letters::new(GlyphCfg {
                em: EM,
                pad: 36.0,
                h_mul: 1.3,
                stroke_w: 3.2,
            }),
            tex: HashMap::new(),
            turn_layouts: HashMap::new(),
            type_layouts: HashMap::new(),
            tile_layouts: HashMap::new(),
            bgs: HashMap::new(),
            track: Vec::new(),
            fb: Framebuffer::new(width, height),
            acc: vec![0; width as usize * height as usize * 4],
            fps: fps.max(1),
        };
        r.track = r.build_camera();
        Ok(r)
    }

    fn k(&self) -> f32 {
        self.fb.width.min(self.fb.height) as f32 / 720.0
    }
    fn focal(&self) -> f32 {
        D0 * self.k()
    }
    fn text_width(&mut self, kind: Kind, text: &str, size: f32) -> f32 {
        self.letters
            .text_width(kind.font(), text, size, kind.track())
    }
    fn fit(&mut self, kind: Kind, text: &str, size: f32, max_w: f32) -> f32 {
        let w = self.text_width(kind, text, size).max(1.0);
        size.min(size * max_w / w)
    }

    fn word3d(&mut self, cam: &Camera, o: Word3dOpts) {
        let width = self.text_width(o.kind, o.text, o.size);
        let left = if o.align_left { 0.0 } else { -width / 2.0 };
        let (c, s) = (o.angle.cos(), o.angle.sin());
        let chars: Vec<char> = o.text.chars().collect();
        struct Item {
            g: crate::scene::word3d::LetterGlyph,
            k: f32,
            pos: [f32; 3],
            a: f32,
            rz: f32,
            ry: f32,
        }
        let mut list: Vec<Item> = Vec::new();
        let mut x = left;
        for (i, ch) in chars.iter().enumerate() {
            let g = self
                .letters
                .glyph(o.kind.font(), *ch, o.style, o.kind.faux());
            let adv = g.adv * o.size / EM + o.size * o.kind.track();
            let lx = x + adv / 2.0;
            x += adv;
            let start = o.at + o.dur * i as f64 / chars.len().max(1) as f64;
            let k = clamp01(((o.t - start + 0.07) / 0.3) as f32);
            if k <= 0.0 || *ch == ' ' {
                continue;
            }
            let m = (1.0 - k).powi(3);
            let px = lx + m * o.size * 0.25 * o.fly;
            let py = m * o.size * 0.18 * o.fly;
            list.push(Item {
                g,
                k: o.size / EM,
                pos: [
                    o.x + px * c - py * s,
                    o.y + px * s + py * c,
                    o.z + m * 420.0 * o.fly,
                ],
                a: o.alpha * clamp01(k * 2.4),
                rz: o.angle,
                ry: o.yaw + m * 0.9 * o.fly,
            });
        }
        let side: [u8; 3] = [
            (o.color[0] as f32 * 0.45 + 70.0) as u8,
            (o.color[1] as f32 * 0.45 + 70.0) as u8,
            (o.color[2] as f32 * 0.45 + 70.0) as u8,
        ];
        for layer in (1..=o.depth).rev() {
            let extra = layer as f32 * 2.6;
            for it in &list {
                quad(
                    &mut self.fb,
                    cam,
                    &it.g.tex,
                    [
                        it.pos[0] + extra * 0.55,
                        it.pos[1] + extra * 0.55,
                        it.pos[2] + extra * 1.6,
                    ],
                    rotate_js([it.g.w / 2.0 * it.k, 0.0, 0.0], it.ry, 0.0, it.rz),
                    rotate_js([0.0, it.g.h / 2.0 * it.k, 0.0], it.ry, 0.0, it.rz),
                    it.a * 0.9,
                    side,
                    0.0,
                    1.0,
                );
            }
        }
        for it in &list {
            quad(
                &mut self.fb,
                cam,
                &it.g.tex,
                it.pos,
                rotate_js([it.g.w / 2.0 * it.k, 0.0, 0.0], it.ry, 0.0, it.rz),
                rotate_js([0.0, it.g.h / 2.0 * it.k, 0.0], it.ry, 0.0, it.rz),
                it.a,
                o.color,
                0.0,
                1.0,
            );
        }
    }

    fn made(&mut self, key: String, make: impl FnOnce(&mut Self) -> Texture) -> Texture {
        if let Some(t) = self.tex.get(&key) {
            return t.clone();
        }
        let t = make(self);
        self.tex.insert(key, t.clone());
        t
    }

    fn star(
        &mut self,
        cam: &Camera,
        outline: bool,
        x: f32,
        y: f32,
        z: f32,
        r: f32,
        angle: f32,
        a: f32,
    ) {
        let tex = self.made(format!("star{outline}"), |_| {
            let mut c = Canvas::new(256, 256);
            c.translate(128.0, 128.0);
            let pts: Vec<(f32, f32)> = (0..8)
                .map(|i| {
                    let ang = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 4.0;
                    let d = if i % 2 == 1 { 122.0 * 0.36 } else { 122.0 };
                    (ang.cos() * d, ang.sin() * d)
                })
                .collect();
            if let Some(p) = polygon_path(&pts) {
                if outline {
                    c.stroke_path(&p, 3.5, rgb([34, 34, 34]), tiny_skia::LineCap::Butt);
                } else {
                    c.fill_path(&p, &Fill::Color(rgb([42, 42, 44])));
                }
            }
            c.to_texture_mips(3)
        });
        sheet(
            &mut self.fb,
            cam,
            &tex,
            x,
            y,
            z,
            r * 2.0,
            r * 2.0,
            angle,
            0.0,
            0.0,
            a,
            [255, 255, 255],
        );
    }

    fn polaroid(&mut self, id: usize, curl: f32) -> Texture {
        let step = (clamp01(curl) * 8.0).round() as i32;
        let img = if self.images.is_empty() {
            None
        } else {
            Some(self.images[id % self.images.len()].image.clone())
        };
        self.made(format!("pol{id}:{step}"), |_| {
            let mut c = Canvas::new(620, 720);
            let fold = step as f32 * 17.0;
            let outline = [
                (30.0, 20.0),
                (590.0, 20.0),
                (590.0, 690.0 - fold),
                (590.0 - fold, 690.0),
                (30.0, 690.0),
            ];
            if let Some(p) = polygon_path(&outline) {
                c.shadow(rgba([0, 0, 0], 0.3), 16.0, 0.0, 8.0, |t| {
                    t.fill_path(&p, &Fill::Color(rgb([253, 253, 253])));
                });
                c.fill_path(&p, &Fill::Color(rgb([253, 253, 253])));
                c.stroke_path(&p, 3.0, rgb([42, 42, 44]), tiny_skia::LineCap::Butt);
            }
            if let Some(img) = &img {
                c.draw_image_cover(img, 62.0, 56.0, 496.0, 500.0);
            }
            if fold > 0.0 {
                let mut pb = tiny_skia::PathBuilder::new();
                pb.move_to(590.0, 690.0 - fold);
                pb.quad_to(590.0 - fold * 0.9, 690.0 - fold * 0.9, 590.0 - fold, 690.0);
                pb.line_to(590.0 - fold * 0.15, 690.0 - fold * 0.15);
                pb.close();
                if let Some(p) = pb.finish() {
                    c.fill_path(
                        &p,
                        &Fill::Linear {
                            x0: 590.0 - fold,
                            y0: 690.0 - fold,
                            x1: 590.0,
                            y1: 690.0,
                            stops: vec![
                                (0.0, rgb([255, 255, 255])),
                                (0.5, rgb([207, 209, 212])),
                                (1.0, rgb([141, 144, 150])),
                            ],
                        },
                    );
                    c.stroke_path(&p, 3.0, rgb([42, 42, 44]), tiny_skia::LineCap::Butt);
                }
            }
            c.to_texture_mips(2)
        })
    }

    fn turn_layout(&mut self, sc: &MpScene) -> TurnLayout {
        if let Some(l) = self.turn_layouts.get(&sc.i) {
            return l.clone();
        }
        let size = 140.0f32;
        let words: Vec<Word> = sc
            .words
            .iter()
            .map(|w| Word {
                text: cap(&w.text),
                ..w.clone()
            })
            .collect();
        let mut blocks: Vec<Vec<Vec<TurnItem>>> = Vec::new();
        let mut items: Vec<TurnItem> = Vec::new();
        let (mut ox, mut oy, mut angle, mut i) = (0.0f32, 0.0f32, 0.0f32, 0usize);
        while i < words.len() {
            let mut rows_idx: Vec<Vec<usize>> = Vec::new();
            if blocks.is_empty() {
                let pair: Vec<usize> = (0..words.len().min(2)).collect();
                if pair.len() == 2
                    && (words[0].text.chars().count() + words[1].text.chars().count()) <= 10
                {
                    rows_idx.push(pair);
                } else {
                    rows_idx.push(vec![0]);
                }
            } else {
                rows_idx.push(vec![i]);
                let next: Vec<usize> = (i + 1..(i + 3).min(words.len())).collect();
                if !next.is_empty() {
                    if next.len() == 2
                        && (words[next[0]].text.chars().count()
                            + words[next[1]].text.chars().count())
                            <= 8
                    {
                        rows_idx.push(next);
                    } else {
                        rows_idx.push(vec![next[0]]);
                    }
                }
            }
            let (c, s) = (angle.cos(), angle.sin());
            let block_idx = blocks.len();
            let mut block: Vec<Vec<TurnItem>> = Vec::new();
            for (r, row) in rows_idx.iter().enumerate() {
                let mut x = 0.0f32;
                let y = r as f32 * size * 1.05;
                let mut made_row = Vec::new();
                for &wi in row {
                    let w = &words[wi];
                    let width = self.text_width(Kind::Bold, &w.text, size);
                    let item = TurnItem {
                        word: w.clone(),
                        size,
                        width,
                        lx: x,
                        ly: y,
                        x: ox + x * c - y * s,
                        y: oy + x * s + y * c,
                        angle,
                        block: block_idx,
                        color: if (block_idx + r) % 2 == 1 { WINE } else { INK },
                    };
                    x += width + size * 0.27;
                    i += 1;
                    made_row.push(item.clone());
                    items.push(item);
                }
                block.push(made_row);
            }
            let tail = block.last().unwrap().last().unwrap().clone();
            let end_x = tail.lx + tail.width + size * 0.3;
            let end_y = tail.ly;
            let next_angle = angle + std::f32::consts::FRAC_PI_2;
            ox = ox + end_x * c - end_y * s + next_angle.cos() * size * 0.66;
            oy = oy + end_x * s + end_y * c + next_angle.sin() * size * 0.66;
            angle = next_angle;
            blocks.push(block);
        }
        let layout = TurnLayout { blocks, items };
        self.turn_layouts.insert(sc.i, layout.clone());
        layout
    }

    fn type_layout(&mut self, sc: &MpScene) -> TypeLayout {
        if let Some(l) = self.type_layouts.get(&sc.i) {
            return l.clone();
        }
        let size = 70.0f32;
        let mut lines: Vec<Vec<Word>> = sc
            .queries
            .iter()
            .map(|q| {
                q.iter()
                    .enumerate()
                    .map(|(i, w)| Word {
                        text: if i == 0 { cap(&w.text) } else { w.text.clone() },
                        ..w.clone()
                    })
                    .collect()
            })
            .collect();
        let last = lines.last().and_then(|l| l.last()).cloned();
        let held = last.as_ref().is_some_and(|last| {
            sc.end - last.s > 1.6 && {
                let t = last.text.to_lowercase();
                let chars: Vec<char> = t.chars().collect();
                let n = chars.len();
                let is_vowel = |c: char| "aiueo".contains(c);
                (n >= 1 && is_vowel(chars[n - 1]))
                    || (n >= 2 && is_vowel(chars[n - 2]) && !is_vowel(chars[n - 1]))
            }
        });
        if held {
            lines.last_mut().unwrap().pop();
        }
        let mut rows = Vec::new();
        for (r, line) in lines.iter().filter(|l| !l.is_empty()).enumerate() {
            let mut x = 0.0f32;
            let mut items = Vec::new();
            for w in line {
                let width = self.text_width(Kind::Clean, &w.text, size);
                items.push((w.clone(), x, width));
                x += width + size * 0.26;
            }
            rows.push(TypeRow {
                items,
                width: x - size * 0.26,
                y: r as f32 * size * 1.35,
            });
        }
        let stretch = if held {
            let last = last.unwrap();
            let vowel = last
                .text
                .chars()
                .rev()
                .find(|c| "aiueoAIUEO".contains(*c))
                .unwrap_or('a');
            let room = (sc.end - last.s - type_dur(&last) - 0.5).max(0.0);
            let extra = ((room / 0.13).floor() as usize).min(12);
            let text = format!("{}{}", last.text, vowel.to_string().repeat(extra));
            let width = self.text_width(Kind::Clean, &text, 92.0);
            Some((
                Word {
                    text,
                    ..last.clone()
                },
                last.text.clone(),
                rows.len() as f32 * size * 1.35 + 20.0,
                92.0,
                width,
            ))
        } else {
            None
        };
        let layout = TypeLayout {
            size,
            rows,
            stretch,
        };
        self.type_layouts.insert(sc.i, layout.clone());
        layout
    }

    fn tile_layout(
        &mut self,
        sc: &MpScene,
        t: f64,
    ) -> (Vec<(Word, String, f32, bool, f32, f32)>, f32) {
        let qi = line_at(sc, t);
        let key = (sc.i, (sc.queries[qi][0].s * 1000.0) as i64);
        if let Some(l) = self.tile_layouts.get(&key) {
            return l.clone();
        }
        let q = sc.queries[qi].clone();
        let mut rows: Vec<Vec<(Word, String, f32, bool)>> = vec![Vec::new()];
        let mut width = 0.0f32;
        for (i, w) in q.iter().enumerate() {
            let text = if i == 0 { cap(&w.text) } else { w.text.clone() };
            let wide = (self.letters.measure(Kind::Bold.font(), &text, 75.0) + 44.0).min(560.0);
            if !rows.last().unwrap().is_empty() && width + 16.0 + wide > 580.0 {
                rows.push(Vec::new());
                width = 0.0;
            }
            width += wide
                + if rows.last().unwrap().is_empty() {
                    0.0
                } else {
                    16.0
                };
            rows.last_mut()
                .unwrap()
                .push((w.clone(), text, wide, i % 3 == 1));
        }
        let mut tiles = Vec::new();
        let nrows = rows.len();
        for (r, row) in rows.iter().enumerate() {
            let mut x =
                -(row.iter().map(|t| t.2).sum::<f32>() + 16.0 * (row.len() - 1) as f32) / 2.0;
            for (w, text, wide, wine) in row {
                tiles.push((
                    w.clone(),
                    text.clone(),
                    *wide,
                    *wine,
                    x + wide / 2.0,
                    (r as f32 - (nrows - 1) as f32 / 2.0) * 150.0,
                ));
                x += wide + 16.0;
            }
        }
        let out = (tiles, nrows as f32 * 150.0);
        self.tile_layouts.insert(key, out.clone());
        out
    }

    fn caption(
        &mut self,
        cam: &Camera,
        sc: &MpScene,
        t: f64,
        y0: f32,
        z: f32,
        size0: f32,
        max: f32,
        kind: Kind,
        color: Option<[u8; 3]>,
        depth: i32,
    ) {
        let qi = line_at(sc, t);
        let q = sc.queries[qi].clone();
        let upper = kind == Kind::Tall;
        let words: Vec<Word> = q
            .iter()
            .enumerate()
            .map(|(i, w)| Word {
                text: if upper {
                    w.text.to_uppercase()
                } else if i == 0 {
                    cap(&w.text)
                } else {
                    w.text.clone()
                },
                ..w.clone()
            })
            .collect();
        let mut size = size0;
        let rows: Vec<Vec<(Word, f32)>>;
        loop {
            let space = size * 0.28;
            let mut rs: Vec<Vec<(Word, f32)>> = vec![Vec::new()];
            let mut width = 0.0f32;
            for w in &words {
                let ww = self.text_width(kind, &w.text, size);
                if !rs.last().unwrap().is_empty() && width + space + ww > max {
                    rs.push(Vec::new());
                    width = 0.0;
                }
                width += if rs.last().unwrap().is_empty() {
                    0.0
                } else {
                    space
                } + ww;
                rs.last_mut().unwrap().push((w.clone(), ww));
            }
            if size > 30.0 && (rs.len() > 2 || rs.iter().any(|r| r.iter().any(|w| w.1 > max))) {
                size *= 0.9;
                continue;
            }
            rows = rs;
            break;
        }
        let now_s = q[word_index(&q, t)].s;
        for (r, row) in rows.iter().enumerate() {
            let mut x = -(row.iter().map(|w| w.1).sum::<f32>()
                + size * 0.28 * (row.len() - 1) as f32)
                / 2.0;
            for (w, ww) in row {
                if t >= w.s - 0.08 {
                    let col = color.unwrap_or(if w.s == now_s { WINE } else { INK });
                    let mut o = Word3dOpts::new(kind, &w.text, size, col, t, w.s);
                    o.x = x;
                    o.y = y0 + r as f32 * size * 1.05;
                    o.z = z;
                    o.dur = type_dur(w);
                    o.align_left = true;
                    o.fly = 0.5;
                    o.depth = depth;
                    self.word3d(cam, o);
                }
                x += ww + size * 0.28;
            }
        }
    }

    fn scene(&mut self, cam: &Camera, sc: &MpScene, t: f64) {
        match sc.kind.as_str() {
            "orbit" => {
                let index = word_index(&sc.words, t);
                let now = sc.words[index].clone();
                let from = sc.words.get(1).map(|w| w.s).unwrap_or(sc.words[0].s + 0.4);
                let others: Vec<Word> = if sc.words.len() > 1 {
                    sc.words[1..].to_vec()
                } else {
                    sc.words.clone()
                };
                let step = ((sc.end - from - 0.5) / 12.0).clamp(0.09, 0.22);
                for j in (0..12).rev() {
                    let at = from + j as f64 * step;
                    if t < at - 0.08 {
                        continue;
                    }
                    let ring = j % 2;
                    let slot = j >> 1;
                    let a = -std::f32::consts::FRAC_PI_2
                        + slot as f32 * std::f32::consts::PI / 3.0
                        + ring as f32 * std::f32::consts::PI / 6.0
                        + (if ring == 1 { -0.14 } else { 0.2 }) * (t - from) as f32;
                    let radius = if ring == 1 { 425.0 } else { 290.0 };
                    let z = (if ring == 1 { -170.0 } else { 0.0 })
                        - (1.0 - ease_out(((t - at) / 0.55) as f32)) * 420.0;
                    let text = others[slot % others.len()].text.to_uppercase();
                    let size = self.fit(Kind::Tall, &text, 92.0, 128.0);
                    let mut o = Word3dOpts::new(
                        Kind::Tall,
                        &text,
                        size,
                        if j % 3 != 0 { INK } else { WINE },
                        t,
                        at,
                    );
                    o.style = GlyphKind::Grain;
                    o.x = a.cos() * radius;
                    o.y = a.sin() * radius;
                    o.z = z;
                    o.angle = a.cos() * 0.18;
                    o.dur = 0.05;
                    o.fly = 0.0;
                    o.alpha = clamp01(((t - at + 0.08) / 0.25) as f32);
                    o.depth = 2;
                    self.word3d(cam, o);
                }
                let halo = self.made("halo".into(), |_| {
                    let mut c = Canvas::new(256, 256);
                    c.fill_rect(
                        0.0,
                        0.0,
                        256.0,
                        256.0,
                        &Fill::Radial {
                            cx: 128.0,
                            cy: 128.0,
                            r0: 60.0,
                            r1: 126.0,
                            stops: vec![
                                (0.0, rgba([255, 255, 255], 1.0)),
                                (1.0, rgba([255, 255, 255], 0.0)),
                            ],
                        },
                    );
                    c.to_texture_mips(1)
                });
                sheet(
                    &mut self.fb,
                    cam,
                    &halo,
                    0.0,
                    0.0,
                    -4.0,
                    430.0,
                    260.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    [255, 255, 255],
                );
                let text = if index == 0 {
                    cap(&now.text)
                } else {
                    now.text.clone()
                };
                let size = self.fit(Kind::Hand, &text, 165.0, 320.0);
                let mut o = Word3dOpts::new(Kind::Hand, &text, size, INK, t, now.s);
                o.z = -8.0;
                o.dur = type_dur(&now);
                o.fly = 0.3;
                o.depth = 1;
                self.word3d(cam, o);
            }
            "punch" => {
                let (index, since, dark) = punch_state(sc, t);
                let w = sc.words[index].clone();
                let text = w.text.to_uppercase();
                let size = self.fit(Kind::Tall, &text, 470.0, 540.0);
                let enter = if index == 0 {
                    (1.0 - clamp01(((t - w.s + 0.1) / 0.6) as f32)).powi(3)
                } else {
                    0.0
                };
                let pop = 1.0 + 0.13 * (1.0 - clamp01(((t - since) / 0.45) as f32)).powi(3);
                let mut o = Word3dOpts::new(
                    Kind::Tall,
                    &text,
                    size * pop,
                    if dark { WINE } else { INK },
                    99.0,
                    0.0,
                );
                o.style = GlyphKind::Grain;
                o.z = -enter * 640.0;
                o.fly = 0.0;
                o.depth = 4;
                self.word3d(cam, o);
            }
            "turn" => {
                let layout = self.turn_layout(sc);
                let mut current = 0usize;
                for it in &layout.items {
                    if t >= it.word.s - 0.08 {
                        current = it.block;
                    }
                }
                for it in &layout.items {
                    if t < it.word.s - 0.08 || it.block + 1 < current {
                        continue;
                    }
                    let old = if it.block < current {
                        smoother(((t - layout.blocks[current][0][0].word.s) / 0.6) as f32)
                    } else {
                        0.0
                    };
                    let mut o =
                        Word3dOpts::new(Kind::Bold, &it.word.text, it.size, it.color, t, it.word.s);
                    o.x = it.x;
                    o.y = it.y;
                    o.angle = it.angle;
                    o.dur = type_dur(&it.word);
                    o.align_left = true;
                    o.fly = 0.8;
                    o.depth = 3;
                    o.alpha = 1.0 - old * 0.68;
                    self.word3d(cam, o);
                }
            }
            "photo" => {
                let age = t - sc.from;
                let key = sc
                    .words
                    .iter()
                    // JS reduce >= : kata terpanjang terakhir yang menang.
                    .max_by(|a, b| a.text.chars().count().cmp(&b.text.chars().count()))
                    .unwrap()
                    .text
                    .to_uppercase();
                for (j, (x, y, z, angle, size, max)) in [
                    (0.0, -318.0, 230.0, 0.03, 200.0, 640.0),
                    (-322.0, -60.0, 260.0, -1.5, 190.0, 500.0),
                    (322.0, -40.0, 280.0, 1.5, 190.0, 500.0),
                ]
                .iter()
                .enumerate()
                {
                    let at = sc.words[0].s + j as f64 * 0.14;
                    let size = self.fit(Kind::Clean, &key, *size, *max);
                    let mut o = Word3dOpts::new(Kind::Clean, &key, size, [150, 150, 154], t, at);
                    o.style = GlyphKind::Outline;
                    o.x = *x;
                    o.y = *y;
                    o.z = *z;
                    o.angle = *angle;
                    o.dur = 0.2;
                    o.fly = 0.8;
                    self.word3d(cam, o);
                }
                for (i, (x, y, z, r, o)) in [
                    (-232.0, -205.0, 150.0, 70.0, true),
                    (240.0, 95.0, 160.0, 64.0, true),
                    (214.0, -190.0, -80.0, 30.0, false),
                    (-214.0, 82.0, -90.0, 22.0, false),
                ]
                .iter()
                .enumerate()
                {
                    self.star(
                        cam,
                        *o,
                        *x,
                        *y,
                        *z,
                        r * back_out(((age - 0.05 - i as f64 * 0.07) / 0.45) as f32),
                        0.2 * i as f32 + age as f32 * 0.14 * if i % 2 == 1 { 1.0 } else { -1.0 },
                        1.0,
                    );
                }
                let in_t = ease_out((age / 0.55) as f32);
                let curl =
                    smoother(((t - sc.words[0].s - (sc.end - sc.words[0].s) * 0.45) / 0.7) as f32);
                let pol = self.polaroid(sc.imgs.first().copied().unwrap_or(0), curl);
                sheet(
                    &mut self.fb,
                    cam,
                    &pol,
                    0.0,
                    -72.0 + (1.0 - in_t) * 90.0,
                    -10.0 + (1.0 - in_t) * 300.0,
                    290.0,
                    337.0,
                    0.075 - (1.0 - in_t) * 0.25,
                    (1.0 - in_t) * 0.8,
                    0.0,
                    clamp01((age / 0.18) as f32),
                    [255, 255, 255],
                );
                self.caption(cam, sc, t, 172.0, -60.0, 84.0, 580.0, Kind::Bold, None, 2);
            }
            "card" => {
                let age = t - sc.from;
                let qi = line_at(sc, t);
                let seed = sc.seed;
                let zig = self.made(format!("zig{}", seed % 7), |_| {
                    let mut c = Canvas::new(1100, 1100);
                    let mut r = rng(seed);
                    for (y0, amp) in [(260.0, 170.0), (740.0, 150.0)] {
                        let pts: Vec<(f32, f32)> = (0..=8)
                            .map(|i| {
                                (
                                    i as f32 * 137.0,
                                    y0 + (if i % 2 == 1 { amp } else { -amp })
                                        * (0.45 + r() * 0.55),
                                )
                            })
                            .collect();
                        let mut pb = tiny_skia::PathBuilder::new();
                        pb.move_to(pts[0].0, pts[0].1);
                        for p in &pts[1..] {
                            pb.line_to(p.0, p.1);
                        }
                        if let Some(p) = pb.finish() {
                            c.stroke_path(&p, 3.0, rgb([34, 34, 34]), tiny_skia::LineCap::Butt);
                        }
                    }
                    c.to_texture_mips(2)
                });
                sheet(
                    &mut self.fb,
                    cam,
                    &zig,
                    0.0,
                    0.0,
                    170.0,
                    1000.0,
                    1000.0,
                    -0.14 + 0.05 * (age as f32 * 0.7).sin(),
                    0.0,
                    0.0,
                    clamp01((age / 0.3) as f32),
                    [255, 255, 255],
                );
                for (i, (x, y, z, r, o)) in [
                    (-245.0, -235.0, 90.0, 44.0, true),
                    (250.0, 40.0, 60.0, 30.0, true),
                    (-255.0, 70.0, -60.0, 38.0, false),
                    (110.0, 112.0, -90.0, 22.0, false),
                ]
                .iter()
                .enumerate()
                {
                    self.star(
                        cam,
                        *o,
                        *x,
                        *y,
                        *z,
                        r * back_out(((age - 0.1 - i as f64 * 0.09) / 0.45) as f32),
                        age as f32 * 0.4 * if i % 2 == 1 { 1.0 } else { -1.0 } + i as f32,
                        1.0,
                    );
                }
                let second = sc
                    .queries
                    .get(1)
                    .map(|q| q[0].s)
                    .unwrap_or(sc.from + (sc.end - sc.from) * 0.6);
                let out = smoother(((t - second + 0.1) / 0.6) as f32);
                let in_t = ease_out((age / 0.55) as f32);
                if out > 0.01 {
                    let pol = self.polaroid(sc.imgs.get(1).copied().unwrap_or(0), 0.0);
                    sheet(
                        &mut self.fb,
                        cam,
                        &pol,
                        105.0 * out,
                        -78.0,
                        12.0,
                        290.0,
                        337.0,
                        0.05 + 0.16 * out,
                        0.0,
                        0.0,
                        1.0,
                        [255, 255, 255],
                    );
                }
                let pol = self.polaroid(sc.imgs.first().copied().unwrap_or(0), 0.0);
                sheet(
                    &mut self.fb,
                    cam,
                    &pol,
                    -14.0 - 22.0 * out,
                    -70.0 + (1.0 - in_t) * 160.0,
                    -12.0 + (1.0 - in_t) * 260.0,
                    290.0,
                    337.0,
                    0.04 - 0.05 * out - (1.0 - in_t) * 0.3,
                    (1.0 - in_t) * -0.7,
                    0.0,
                    clamp01((age / 0.15) as f32),
                    [255, 255, 255],
                );
                // kapsul keterangan
                let query = sc.queries[qi].clone();
                let shown = query
                    .iter()
                    .filter(|w| t >= w.s)
                    .map(|w| typed(w, t))
                    .collect::<Vec<_>>()
                    .join(" ");
                let full = query
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let appear = back_out(((t - query[0].s + 0.2) / 0.4) as f32);
                if appear > 0.02 {
                    let pill = self.made(format!("pill{full}|{shown}"), |this| {
                        let tw = this
                            .letters
                            .measure(Kind::Bold.font(), &full, 56.0)
                            .max(1.0);
                        let size = 56.0f32.min(56.0 * 900.0 / tw);
                        let width =
                            this.letters.measure(Kind::Bold.font(), &full, size).ceil() + 80.0;
                        let mut c = Canvas::new(1000, 140);
                        c.fill_round_rect(
                            500.0 - width / 2.0,
                            16.0,
                            width,
                            108.0,
                            34.0,
                            &Fill::Color(rgb([35, 35, 37])),
                        );
                        let (asc, desc) =
                            this.letters.cache.ascent_descent(Kind::Bold.font(), size);
                        c.draw_text_weight(
                            &mut this.letters.cache,
                            Kind::Bold.font(),
                            size,
                            &shown,
                            500.0 - width / 2.0 + 40.0,
                            72.0 + (asc + desc) / 2.0,
                            0.0,
                            0.0,
                            &Fill::Color(rgb([255, 255, 255])),
                            size * 0.052,
                        );
                        c.to_texture_mips(2)
                    });
                    sheet(
                        &mut self.fb,
                        cam,
                        &pill,
                        -8.0,
                        172.0,
                        -70.0,
                        560.0 * appear,
                        78.0 * appear,
                        -0.035,
                        0.0,
                        0.0,
                        1.0,
                        [255, 255, 255],
                    );
                }
                let clock = self.made("clock".into(), |_| {
                    let mut c = Canvas::new(200, 200);
                    let col = rgb([35, 35, 37]);
                    c.stroke_circle(100.0, 110.0, 62.0, 13.0, col);
                    c.line(100.0, 76.0, 100.0, 110.0, 13.0, col);
                    c.line(100.0, 110.0, 124.0, 122.0, 13.0, col);
                    c.line(56.0, 160.0, 44.0, 180.0, 13.0, col);
                    c.line(144.0, 160.0, 156.0, 180.0, 13.0, col);
                    for x in [48.0, 152.0] {
                        c.fill_circle(x, 48.0, 26.0, &Fill::Color(col));
                    }
                    c.to_texture_mips(3)
                });
                sheet(
                    &mut self.fb,
                    cam,
                    &clock,
                    240.0,
                    232.0,
                    -40.0,
                    92.0,
                    92.0,
                    (age as f32 * 16.0).sin() * 0.12 * (1.0 - smoother(((age - 0.3) / 1.2) as f32))
                        + 0.05,
                    0.0,
                    0.0,
                    clamp01(((age - 0.25) / 0.2) as f32),
                    [255, 255, 255],
                );
            }
            "tunnel" => {
                let index = word_index(&sc.words, t);
                let hi = (sc.words.len() - 1).min(index + 1);
                let lo = index.saturating_sub(1);
                for i in (lo..=hi).rev() {
                    let w = sc.words[i].clone();
                    if t < w.s - 0.08 {
                        continue;
                    }
                    let text = w.text.to_uppercase();
                    let size = self.fit(Kind::Tall, &text, 230.0, 480.0);
                    let gone = if i < index {
                        smoother(((t - sc.words[index].s) / 0.3) as f32)
                    } else {
                        0.0
                    };
                    let mut o = Word3dOpts::new(
                        Kind::Tall,
                        &text,
                        size,
                        if i % 2 == 1 { INK } else { WINE },
                        t,
                        w.s,
                    );
                    o.style = GlyphKind::Grain;
                    o.x = if i % 2 == 1 { 46.0 } else { -46.0 };
                    o.y = (i % 3) as f32 * 40.0 - 40.0;
                    o.z = i as f32 * TUNNEL;
                    o.angle = if i % 2 == 1 { 0.05 } else { -0.05 };
                    o.dur = type_dur(&w);
                    o.fly = 0.5;
                    o.depth = 5;
                    o.alpha = 1.0 - gone;
                    self.word3d(cam, o);
                }
                for j in 0..22u32 {
                    let mut r = rng(sc.seed.wrapping_add(j));
                    let a = r() * std::f32::consts::PI * 2.0;
                    let far = 330.0 + r() * 260.0;
                    let z = r() * TUNNEL * sc.words.len().min(6) as f32;
                    let rad = 14.0 + r() * 22.0;
                    self.star(
                        cam,
                        j % 2 == 1,
                        a.cos() * far,
                        a.sin() * far,
                        z,
                        rad,
                        a + t as f32 * 0.5,
                        0.8,
                    );
                }
            }
            "stack" => {
                let index = word_index(&sc.words, t);
                for (i, w) in sc.words.iter().enumerate() {
                    if t < w.s - 0.08 || i + 3 < index {
                        continue;
                    }
                    let text = w.text.to_uppercase();
                    let size = self.fit(Kind::Tall, &text, 180.0, 560.0);
                    let mut o = Word3dOpts::new(
                        Kind::Tall,
                        &text,
                        size,
                        if i % 2 == 1 { WINE } else { INK },
                        t,
                        w.s,
                    );
                    o.style = GlyphKind::Grain;
                    o.x = if i % 2 == 1 { 30.0 } else { -30.0 };
                    o.y = i as f32 * ROW;
                    o.z = (i % 2) as f32 * 50.0;
                    o.angle = if i % 2 == 1 { 0.035 } else { -0.035 };
                    o.dur = type_dur(w);
                    o.fly = 0.9;
                    o.depth = 4;
                    self.word3d(cam, o);
                }
            }
            "flip" => {
                let (tiles, _) = self.tile_layout(sc, t);
                for (w, text, wide, wine, x, y) in tiles {
                    let k = clamp01(((t - w.s + 0.1) / 0.42) as f32);
                    if k <= 0.0 {
                        continue;
                    }
                    let tex = self.made(format!("tile{text}{wine}"), |this| {
                        let mut c = Canvas::new((wide * 2.0).ceil() as u32 + 8, 260);
                        c.fill_round_rect(
                            4.0,
                            4.0,
                            wide * 2.0,
                            244.0,
                            40.0,
                            &Fill::Color(if wine {
                                rgb([158, 50, 68])
                            } else {
                                rgb([35, 35, 37])
                            }),
                        );
                        // fillText maxWidth: menyusut horizontal bila perlu
                        let tw = this.letters.measure(Kind::Bold.font(), &text, 150.0);
                        let sx = if tw > wide * 2.0 - 50.0 {
                            (wide * 2.0 - 50.0) / tw
                        } else {
                            1.0
                        };
                        c.save();
                        c.translate(4.0 + wide, 132.0);
                        c.scale(sx, 1.0);
                        let (asc, desc) =
                            this.letters.cache.ascent_descent(Kind::Bold.font(), 150.0);
                        c.draw_text_weight(
                            &mut this.letters.cache,
                            Kind::Bold.font(),
                            150.0,
                            &text,
                            0.0,
                            (asc + desc) / 2.0,
                            0.5,
                            0.0,
                            &Fill::Color(rgb([255, 255, 255])),
                            150.0 * 0.035,
                        );
                        c.restore();
                        c.to_texture_mips(3)
                    });
                    let turn = (1.0 - back_out(k)) * 1.55;
                    for layer in (0..=3).rev() {
                        sheet(
                            &mut self.fb,
                            cam,
                            &tex,
                            x + layer as f32 * 2.0,
                            y + layer as f32 * 3.0,
                            layer as f32 * 8.0,
                            wide,
                            130.0,
                            0.0,
                            turn,
                            0.0,
                            clamp01(k * 3.0),
                            if layer > 0 {
                                [150, 150, 155]
                            } else {
                                [255, 255, 255]
                            },
                        );
                    }
                }
            }
            "strip" => {
                let qi = line_at(sc, t);
                let line = sc.queries[qi]
                    .iter()
                    .map(|w| w.text.to_uppercase())
                    .collect::<Vec<_>>()
                    .join("  ");
                let band = self.made(format!("band{line}"), |this| {
                    let mut c = Canvas::new(1800, 150);
                    let part = format!("{line}   ");
                    let w = this
                        .letters
                        .measure(Kind::Tall.font(), &part, 130.0)
                        .max(60.0);
                    let (asc, desc) = this.letters.cache.ascent_descent(Kind::Tall.font(), 130.0);
                    let mut x = 0.0;
                    while x < 1800.0 {
                        c.draw_text(
                            &mut this.letters.cache,
                            Kind::Tall.font(),
                            130.0,
                            &part,
                            x,
                            80.0 + (asc + desc) / 2.0,
                            0.0,
                            0.0,
                            &Fill::Color(rgb([154, 154, 158])),
                            Some(2.5),
                        );
                        x += w;
                    }
                    c.to_texture_mips(2)
                });
                for (y, dir) in [(-258.0, 1.0), (258.0, -1.0)] {
                    sheet(
                        &mut self.fb,
                        cam,
                        &band,
                        dir * (((t - sc.from) as f32 * 90.0) % 300.0 - 150.0),
                        y,
                        120.0,
                        1500.0,
                        125.0,
                        0.0,
                        0.0,
                        0.0,
                        clamp01(((t - sc.from) / 0.25) as f32),
                        [255, 255, 255],
                    );
                }
                self.caption(
                    cam,
                    sc,
                    t,
                    0.0,
                    -20.0,
                    150.0,
                    600.0,
                    Kind::Tall,
                    Some(WHITE),
                    4,
                );
            }
            "film" => {
                let age = t - sc.from;
                let shift = smoother((age / (sc.end - sc.from).max(1.0)) as f32) * 640.0;
                for i in 0..4 {
                    let x = -330.0 + i as f32 * 330.0 - shift;
                    let id = if sc.imgs.is_empty() {
                        0
                    } else {
                        sc.imgs[i % sc.imgs.len()]
                    };
                    let pol = self.polaroid(id, 0.0);
                    sheet(
                        &mut self.fb,
                        cam,
                        &pol,
                        x,
                        -82.0 + (i % 2) as f32 * 26.0,
                        20.0 + (i % 2) as f32 * 60.0,
                        270.0,
                        314.0,
                        if i % 2 == 1 { 0.07 } else { -0.06 },
                        0.0,
                        0.0,
                        clamp01(((age - i as f64 * 0.06) / 0.2) as f32),
                        [255, 255, 255],
                    );
                }
                for (i, (x, y, z, r, o)) in [
                    (-270.0, -270.0, -30.0, 26.0, false),
                    (270.0, -250.0, 90.0, 46.0, true),
                ]
                .iter()
                .enumerate()
                {
                    self.star(cam, *o, *x, *y, *z, *r, age as f32 * 0.5 + i as f32, 1.0);
                }
                self.caption(cam, sc, t, 190.0, -60.0, 96.0, 590.0, Kind::Hand, None, 2);
            }
            "echo" => {
                let index = word_index(&sc.words, t);
                let w = sc.words[index].clone();
                if t < w.s - 0.08 {
                    return;
                }
                let text = w.text.to_uppercase();
                let size = self.fit(Kind::Tall, &text, 300.0, 520.0);
                for j in (1..=5).rev() {
                    let open = ease_out(((t - w.s - j as f64 * 0.03) / 0.5) as f32);
                    let mut o = Word3dOpts::new(
                        Kind::Tall,
                        &text,
                        size,
                        if j % 2 == 1 { WINE } else { INK },
                        99.0,
                        0.0,
                    );
                    o.style = GlyphKind::Outline;
                    o.y = -(j as f32) * 58.0 * open;
                    o.z = j as f32 * 170.0 * open;
                    o.fly = 0.0;
                    o.alpha = open * (1.0 - j as f32 * 0.11);
                    self.word3d(cam, o);
                }
                let enter = (1.0 - clamp01(((t - w.s + 0.1) / 0.45) as f32)).powi(3);
                let mut o = Word3dOpts::new(
                    Kind::Tall,
                    &text,
                    size,
                    if index % 2 == 1 { WINE } else { INK },
                    99.0,
                    0.0,
                );
                o.style = GlyphKind::Grain;
                o.y = 26.0;
                o.z = -30.0 - enter * 460.0;
                o.fly = 0.0;
                o.depth = 5;
                self.word3d(cam, o);
            }
            _ => {
                // type
                let layout = self.type_layout(sc);
                for row in &layout.rows {
                    for (w, x, _) in &row.items {
                        if t < w.s - 0.08 {
                            continue;
                        }
                        let mut o = Word3dOpts::new(Kind::Clean, &w.text, layout.size, INK, t, w.s);
                        o.x = *x;
                        o.y = row.y;
                        o.dur = type_dur(w);
                        o.align_left = true;
                        o.fly = 0.35;
                        self.word3d(cam, o);
                    }
                }
                if let Some((st, base, y, size, _)) = &layout.stretch {
                    if t >= st.s - 0.08 {
                        let base_w = self.text_width(Kind::Clean, base, *size);
                        let grown = st.text.chars().count() - base.chars().count();
                        let mut o = Word3dOpts::new(Kind::Clean, base, *size, WINE, t, st.s);
                        o.y = *y;
                        o.dur = type_dur(st);
                        o.align_left = true;
                        o.fly = 0.6;
                        o.depth = 3;
                        self.word3d(cam, o);
                        if grown > 0 {
                            let rest: String = st.text.chars().skip(base.chars().count()).collect();
                            let mut o = Word3dOpts::new(
                                Kind::Clean,
                                &rest,
                                *size,
                                WINE,
                                t,
                                st.s + type_dur(st),
                            );
                            o.x = base_w;
                            o.y = *y;
                            o.dur = grown as f64 * 0.13;
                            o.align_left = true;
                            o.fly = 0.8;
                            o.depth = 3;
                            self.word3d(cam, o);
                        }
                    }
                }
            }
        }
    }

    #[allow(unused_assignments)] // nilai awal pose ditimpa tiap cabang adegan
    fn view(&mut self, sc: &MpScene, t: f64) -> [f32; 7] {
        let span = (sc.end - sc.from).max(0.8);
        let k = clamp01(((t - sc.from) / span) as f32);
        let u = 0.4 * k + 0.6 * smoother(k);
        let side = sc.side;
        let (mut x, mut y, mut z, mut yaw, mut pitch, mut roll, mut dist) =
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, D0);
        match sc.kind.as_str() {
            "tunnel" => {
                let keys: Vec<(f64, f32)> = sc
                    .words
                    .iter()
                    .enumerate()
                    .map(|(i, w)| (w.s, i as f32))
                    .collect();
                let at = follow(&keys, t, 0.55);
                z = at * TUNNEL;
                x = 46.0 * (std::f32::consts::PI * at + std::f32::consts::PI).cos() * 0.6;
                yaw = 0.2 * ((t - sc.from) as f32 * 1.4).sin() * side;
                pitch = 0.08 * ((t - sc.from) as f32 * 1.1).cos();
                roll = lerp(-0.1, 0.1, u) * side;
                dist = D0 * lerp(1.04, 0.9, u);
            }
            "stack" => {
                let keys: Vec<(f64, f32)> = sc
                    .words
                    .iter()
                    .enumerate()
                    .map(|(i, w)| (w.s, i as f32 * ROW - if i > 0 { 75.0 } else { 0.0 }))
                    .collect();
                y = follow(&keys, t, 0.6);
                yaw = lerp(-0.42, 0.3, u) * side;
                pitch = lerp(0.2, -0.05, u);
                roll = lerp(-0.08, 0.05, u) * side;
                dist = D0 * lerp(1.1, 0.96, u);
            }
            "flip" => {
                yaw = lerp(0.36, -0.3, u) * side;
                pitch = lerp(-0.14, 0.12, u);
                roll = lerp(-0.05, 0.05, u) * side;
                let (_, height) = self.tile_layout(sc, t);
                dist = D0 * (height / 520.0).max(1.0) * lerp(1.12, 0.92, u);
            }
            "strip" => {
                yaw = lerp(0.3, -0.24, u) * side;
                pitch = lerp(0.12, -0.08, u);
                roll = lerp(-0.14, -0.02, u) * side;
                dist = D0 * lerp(1.08, 0.94, u);
            }
            "film" => {
                yaw = lerp(-0.3, 0.26, u) * side;
                pitch = lerp(0.14, -0.08, u);
                roll = lerp(0.05, -0.04, u) * side;
                dist = D0 * lerp(1.14, 1.0, u);
            }
            "echo" => {
                yaw = lerp(-0.5, 0.46, u) * side;
                pitch = lerp(0.16, -0.12, u);
                roll = lerp(0.04, -0.04, u) * side;
                dist = D0 * lerp(1.18, 0.98, u);
                y = -30.0;
            }
            "orbit" => {
                let first = sc.words.get(1).map(|w| w.s).unwrap_or(sc.words[0].s + 0.4);
                let back = smoother(((t - first + 0.2) / (sc.end - first).max(1.0)) as f32);
                dist = D0 * lerp(0.82, 1.12, back);
                roll = lerp(-0.04, 0.09, u) * side;
                yaw = lerp(0.0, 0.2, back) * side * (1.2 + u * 2.0).sin();
                pitch = lerp(0.0, -0.1, back);
            }
            "punch" => {
                let (index, since, _) = punch_state(sc, t);
                dist = D0 * lerp(1.12, 0.9, u);
                yaw = lerp(-0.3, 0.3, u) * side;
                pitch = lerp(0.12, -0.08, u);
                roll = (if index % 2 == 1 { 0.035 } else { -0.035 })
                    * smoother(((t - since + 0.1) / 0.3) as f32);
                let rush = smoother(((t - sc.end + 0.45) / 0.45) as f32);
                if sc.end < self.plan.duration - 0.1 {
                    dist *= lerp(1.0, 0.36, rush * rush);
                }
            }
            "turn" => {
                let layout = self.turn_layout(sc);
                let mut keys: Vec<(f64, f32, f32, f32, f32)> = Vec::new();
                for block in &layout.blocks {
                    for (r, row) in block.iter().enumerate() {
                        for (n, it) in row.iter().enumerate() {
                            let mut list: Vec<&TurnItem> = row[..=n].iter().collect();
                            if r > 0 {
                                list.extend(block[r - 1].iter());
                            }
                            let x0 = list.iter().map(|i| i.lx).fold(f32::MAX, f32::min);
                            let x1 = list.iter().map(|i| i.lx + i.width).fold(f32::MIN, f32::max);
                            let y0 = list.iter().map(|i| i.ly).fold(f32::MAX, f32::min);
                            let y1 = list.iter().map(|i| i.ly).fold(f32::MIN, f32::max);
                            let o = &block[0][0];
                            let (c, s2) = (it.angle.cos(), it.angle.sin());
                            let mx = (x0 + x1) / 2.0 - o.lx;
                            let my = (y0 + y1) / 2.0 - o.ly;
                            keys.push((
                                it.word.s,
                                o.x + mx * c - my * s2,
                                o.y + mx * s2 + my * c,
                                it.angle,
                                ((x1 - x0) / 610.0).max((y1 - y0 + 150.0) / 560.0).max(0.55),
                            ));
                        }
                    }
                }
                let pick = |idx: usize| -> f32 {
                    let ks: Vec<(f64, f32)> = keys
                        .iter()
                        .map(|k| {
                            (
                                k.0,
                                match idx {
                                    0 => k.1,
                                    1 => k.2,
                                    2 => k.3,
                                    _ => k.4,
                                },
                            )
                        })
                        .collect();
                    follow(&ks, t, 0.62)
                };
                x = pick(0);
                y = pick(1);
                roll = pick(2);
                let fit_keys: Vec<(f64, f32)> = keys.iter().map(|k| (k.0, k.4)).collect();
                dist = D0 * follow(&fit_keys, t, 0.7) * lerp(1.07, 0.95, u);
                yaw = 0.17 * ((t - sc.from) as f32 * 1.3).sin() * side;
                pitch = 0.11 * ((t - sc.from) as f32 * 0.9).cos();
            }
            "photo" => {
                yaw = lerp(-0.34, 0.26, u) * side;
                pitch = lerp(0.17, -0.1, u);
                roll = lerp(-0.07, 0.05, u) * side;
                dist = D0 * lerp(1.2, 1.02, u);
                let rush = smoother(((t - sc.end + 0.4) / 0.4) as f32);
                if sc.end < self.plan.duration - 0.1 {
                    dist *= lerp(1.0, 0.72, rush * rush);
                }
            }
            "card" => {
                yaw = lerp(0.42, -0.34, u) * side;
                pitch = lerp(-0.16, 0.12, u);
                roll = lerp(0.09, -0.06, u) * side;
                let second = sc.queries.get(1).map(|q| q[0].s).unwrap_or(sc.end - 0.9);
                let zoom = smoother(((t - sc.words[0].s - 0.2) / 0.9) as f32)
                    * (1.0 - smoother(((t - second + 0.25) / 0.7) as f32));
                dist = D0 * lerp(lerp(1.1, 1.0, u), 0.78, zoom);
                y = lerp(0.0, 92.0, zoom);
            }
            _ => {
                let layout = self.type_layout(sc);
                let mut keys: Vec<(f64, f32)> = Vec::new();
                let mut down: Vec<(f64, f32)> = Vec::new();
                for row in &layout.rows {
                    for (w, wx, ww) in &row.items {
                        keys.push((
                            w.s,
                            if row.width <= 540.0 {
                                row.width / 2.0
                            } else {
                                (wx + ww - 215.0).clamp(270.0, row.width - 240.0)
                            },
                        ));
                        down.push((w.s, row.y));
                    }
                }
                if let Some((st, _, sy, _, sw)) = &layout.stretch {
                    keys.push((st.s, (sw / 2.0).min(250.0)));
                    down.push((st.s, *sy));
                    if *sw > 540.0 {
                        let grown = st.text.chars().count()
                            - layout.stretch.as_ref().unwrap().1.chars().count();
                        keys.push((st.s + type_dur(st) + grown as f64 * 0.1, sw - 250.0));
                    }
                }
                x = follow(&keys, t, 0.7);
                y = follow(&down, t, 0.7) - 10.0;
                yaw = lerp(-0.26, 0.22, u) * side;
                pitch = lerp(0.09, -0.06, u);
                roll = lerp(-0.03, 0.03, u) * side;
                dist = D0 * lerp(1.08, 0.86, u);
            }
        }
        yaw += 0.045 * (t as f32 * 0.95).sin();
        pitch += 0.03 * (t as f32 * 0.7 + 1.1).sin();
        roll += 0.012 * (t as f32 * 0.55).sin();
        [x, y, z, yaw, pitch, roll, dist]
    }

    fn build_camera(&mut self) -> Vec<[f32; 7]> {
        if self.plan.scenes.is_empty() {
            return Vec::new();
        }
        let duration = self.plan.duration;
        let n = (duration * 120.0).ceil() as usize + 3;
        let scenes = self.plan.scenes.clone();
        let mut raw: Vec<[f32; 7]> = Vec::with_capacity(n);
        let mut seg: Vec<usize> = Vec::with_capacity(n);
        let mut i = 0usize;
        for f in 0..n {
            let t = f as f64 / 120.0;
            while i + 1 < scenes.len() && t >= scenes[i + 1].from {
                i += 1;
            }
            raw.push(self.view(&scenes[i], t));
            seg.push(i);
        }
        let mut first = vec![usize::MAX; scenes.len()];
        let mut last = vec![0usize; scenes.len()];
        for (f, k) in seg.iter().enumerate() {
            if first[*k] == usize::MAX {
                first[*k] = f;
            }
            last[*k] = f;
        }
        let sigmas: Vec<f32> = scenes
            .iter()
            .map(|sc| {
                (((sc.end - sc.from) / sc.words.len().max(1) as f64 * 0.26).clamp(0.055, 0.135)
                    * 120.0) as f32
            })
            .collect();
        (0..n)
            .map(|f| {
                let k = seg[f];
                let sigma = sigmas[k];
                let radius = (sigma * 3.0).ceil() as i32;
                let mut out = [0.0f32; 7];
                let mut sum = 0.0f32;
                for j in -radius..=radius {
                    let idx = (f as i32 + j).clamp(first[k] as i32, last[k] as i32) as usize;
                    let w = (-((j * j) as f32) / (2.0 * sigma * sigma)).exp();
                    for c in 0..7 {
                        out[c] += raw[idx][c] * w;
                    }
                    sum += w;
                }
                out.map(|v| v / sum)
            })
            .collect()
    }

    fn background(&mut self, kind: &'static str) -> Rc<Vec<u8>> {
        if let Some(bg) = self.bgs.get(kind) {
            return bg.clone();
        }
        let (w, h) = (self.fb.width, self.fb.height);
        let min = w.min(h) as f32;
        let (c0, c1, r0, r1) = match kind {
            "black" => (rgb([0, 0, 0]), rgb([0, 0, 0]), min * 0.38, min * 0.56),
            "grey" => (
                rgb([233, 233, 233]),
                rgb([133, 133, 135]),
                min * 0.36,
                min * 0.6,
            ),
            _ => (
                rgb([255, 255, 255]),
                rgb([236, 236, 236]),
                min * 0.38,
                min * 0.56,
            ),
        };
        let bg = Rc::new(radial_bg2(
            w,
            h,
            w as f32 / 2.0,
            h as f32 / 2.0,
            r0,
            r1,
            c0,
            c1,
        ));
        self.bgs.insert(kind, bg.clone());
        bg
    }

    fn world(&mut self, sc: &MpScene, t: f64, pose: [f32; 7]) {
        let bg = if sc.kind == "strip" {
            "black"
        } else if sc.kind == "punch" {
            if t < sc.words[0].s - 0.02 {
                "white"
            } else if punch_state(sc, t).2 {
                "black"
            } else {
                "grey"
            }
        } else {
            "white"
        };
        let bg = self.background(bg);
        self.fb.data.copy_from_slice(&bg);
        let cam = make_camera_js(pose, self.focal(), 60.0);
        self.scene(&cam, sc, t);
    }

    pub fn render_frame(&mut self, t: f64) -> Result<&[u8], String> {
        if self.plan.scenes.is_empty() {
            self.fb.clear([255, 255, 255, 255]);
            return Ok(self.fb.as_slice());
        }
        let mut idx = 0usize;
        while idx + 1 < self.plan.scenes.len() && t >= self.plan.scenes[idx + 1].from {
            idx += 1;
        }
        let sc = self.plan.scenes[idx].clone();
        let a = cam_at(&self.track, t);
        let b = cam_at(&self.track, (t + 1.0 / self.fps as f64).min(sc.end - 0.001));
        let f = self.focal();
        let k = self.k();
        let move_ = (((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
            + (b[6] - a[6]).abs() * 0.6)
            * f
            / a[6].max(1.0)
            + ((b[5] - a[5]).abs() * 0.55 + (b[3] - a[3]).abs() + (b[4] - a[4]).abs()) * f * 0.6;
        let samples = if move_ > 6.0 * k {
            ((move_ / (4.0 * k)).clamp(2.0, 7.0)).round() as usize
        } else {
            1
        };
        if samples == 1 {
            self.world(&sc, t, a);
        } else {
            self.acc.iter_mut().for_each(|v| *v = 0);
            for s in 0..samples {
                let at =
                    (t + (s as f64 / samples as f64) * 0.5 / self.fps as f64).min(sc.end - 0.001);
                let pose = cam_at(&self.track, at);
                self.world(&sc, at, pose);
                for (acc, v) in self.acc.iter_mut().zip(self.fb.data.iter()) {
                    *acc += *v as u16;
                }
            }
            for (v, acc) in self.fb.data.iter_mut().zip(self.acc.iter()) {
                *v = (acc / samples as u16) as u8;
            }
        }
        // transisi kilas / sapuan
        let (w, h) = (self.fb.width as usize, self.fb.height as usize);
        for i in 1..self.plan.scenes.len() {
            let next = &self.plan.scenes[i];
            let d = t - next.from;
            if d.abs() >= next.half {
                continue;
            }
            let kk = smoother((1.0 - d.abs() / next.half) as f32);
            let wipe = next.kind == "turn";
            let value = if wipe || next.kind == "strip" {
                0.0
            } else {
                255.0
            };
            let sweep = if wipe && d < 0.0 { 1.0 - kk } else { 0.0 };
            let soft = w as f32 * 0.3;
            for y in 0..h {
                for x in 0..w {
                    let mix = if wipe && d < 0.0 {
                        clamp01((x as f32 - (sweep * (w as f32 + soft) - soft)) / soft)
                    } else {
                        kk
                    };
                    if mix <= 0.0 {
                        continue;
                    }
                    let o = (y * w + x) * 4;
                    for c in 0..3 {
                        self.fb.data[o + c] = (self.fb.data[o + c] as f32
                            + (value - self.fb.data[o + c] as f32) * mix)
                            .clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
        let end = clamp01(((t - (self.plan.duration - 0.45)) / 0.45) as f32);
        if end > 0.0 {
            for px in self.fb.data.chunks_exact_mut(4) {
                for c in 0..3 {
                    px[c] = (px[c] as f32 + (255.0 - px[c] as f32) * end).clamp(0.0, 255.0) as u8;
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

    fn sample() -> (MpPlan, Vec<PreparedImage>) {
        let lines = vec![
            AlignedLine {
                text: "hello world again".into(),
                chars: (0..17)
                    .map(|i| [i as f64 * 0.2, i as f64 * 0.2 + 0.18])
                    .collect(),
                ..Default::default()
            },
            AlignedLine {
                text: "dancing in moonlight".into(),
                chars: (0..20)
                    .map(|i| [4.0 + i as f64 * 0.2, 4.0 + i as f64 * 0.2 + 0.18])
                    .collect(),
                ..Default::default()
            },
        ];
        let bw = build_words(&lines, Some("en"), 0.0, 10.0, 0.0);
        let plan = plan_mp(&bw.words, &bw.captions, 10.0, 3, 42, 288, 288);
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 120, 80, 255]));
        (plan, vec![PreparedImage::new(img)])
    }

    #[test]
    fn plan_order_and_frames() {
        let (plan, imgs) = sample();
        assert_eq!(plan.scenes[0].kind, "orbit");
        assert_eq!(plan.scenes.last().unwrap().kind, "type");
        let mut r = MpRenderer::new(plan, imgs, FontSet, 288, 288, 30).unwrap();
        let f1 = r.render_frame(2.5).unwrap().to_vec();
        let f2 = r.render_frame(2.5).unwrap().to_vec();
        assert_eq!(f1.len(), 288 * 288 * 4);
        assert_eq!(f1, f2);
        // ada tinta gelap (teks) di atas bg putih
        assert!(f1.chunks_exact(4).any(|p| p[0] < 80 && p[1] < 80));
    }

    #[test]
    fn empty_words_no_panic() {
        let plan = plan_mp(&[], &[], 2.0, 0, 1, 144, 144);
        let mut r = MpRenderer::new(plan, vec![], FontSet, 144, 144, 30).unwrap();
        assert_eq!(r.render_frame(0.5).unwrap().len(), 144 * 144 * 4);
    }
}
