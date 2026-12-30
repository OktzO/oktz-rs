use std::collections::HashMap;
use std::rc::Rc;

use unicode_normalization::UnicodeNormalization;

use crate::fonts::{AMHAND, AMSANS};
use crate::images::PreparedImage;
use crate::plan::arrange_am;
pub use crate::plan::slots_for_am;
use crate::raster::{Camera, Framebuffer, Texture, quad};
use crate::scene::FontSet;
use crate::scene::canvas::{Canvas, Fill, polygon_path, rgb, rgba};
use crate::scene::word3d::{
    GlyphCfg, GlyphKind, LetterGlyph, Letters, back_out, basis_js, cam_at, clamp01, ease_out,
    follow, lerp, make_camera_js, rng, rotate_js, smoother, to_world_js,
};
use crate::types::Word;

#[derive(Debug, Clone)]
pub struct AmScene {
    pub i: usize,
    pub kind: String,
    pub heart: bool,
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
    pub scenes: Rc<[AmScene]>,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    /// Nama tampil adegan post: norm(title) tanpa spasi, maks 12 (JS L1399).
    pub name: String,
}

fn image_count(kind: &str) -> usize {
    match kind {
        "polaroid" => 1,
        "post" => 2,
        "search" => 2,
        _ => 0,
    }
}

/// norm() JS: lowercase, NFKC, selain huruf/mark/angka/spasi jadi spasi.
fn norm_name(title: &str) -> String {
    let lower: String = title.to_lowercase().nfkc().collect();
    let mut out = String::new();
    let mut last_space = true;
    for c in lower.chars() {
        if c.is_alphanumeric() {
            out.push(c);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    let name: String = out.trim().replace(' ', "").chars().take(12).collect();
    if name.is_empty() {
        "lyricam".into()
    } else {
        name
    }
}

pub fn plan_am(
    words: &[Word],
    _captions: &[crate::types::CaptionLine],
    duration: f64,
    image_count_avail: usize,
    seed: u32,
    title: &str,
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
    let total_scenes = arranged.len();
    let imgs_total = image_count_avail.max(1);
    let mut next = 0usize;
    let mut r = rng(seed);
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
        scenes.push(AmScene {
            i,
            kind: plan.kind.clone(),
            heart: plan.kind == "plain" && i + 1 < total_scenes,
            groups: plan.groups.clone(),
            queries,
            words: flat,
            imgs,
            seed: seed.wrapping_add(i as u32 * 71),
            side: if r() < 0.5 { -1.0 } else { 1.0 },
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
            let b = basis_js(0.0, 0.0, roll);
            let add = |p: [f32; 3], v: [f32; 3], s: f32| {
                [p[0] + v[0] * s, p[1] + v[1] * s, p[2] + v[2] * s]
            };
            match scenes[i].kind.as_str() {
                "highlight" => pos = add(pos, b[0], 1150.0),
                "blue3d" => {
                    pos = add(pos, b[0], -610.0);
                    roll += std::f32::consts::PI;
                }
                "kinetic" => pos = add(pos, b[0], 1500.0),
                "bottle" | "paper" => {}
                _ => pos = add(pos, b[1], 900.0),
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
            let first_s = scenes[0].words.first().map(|w| w.s).unwrap_or(0.0);
            scenes[0].start = scenes[0].start.min(first_s - 0.1).max(0.0);
        }
    }
    for i in 0..scenes.len() {
        scenes[i].end = scenes
            .get(i + 1)
            .and_then(|s| s.words.first())
            .map(|w| w.s)
            .unwrap_or(duration);
    }
    AmPlan {
        scenes: scenes.into(),
        duration,
        width,
        height,
        name: norm_name(title),
    }
}

const BLUE: [u8; 3] = [30, 170, 241];
const CYAN: [u8; 3] = [20, 196, 255];
const PALE: [u8; 3] = [166, 222, 252];
const EM: f32 = 180.0;
const TRACK: f32 = -0.014;
const D0: f32 = 900.0;
const PAD: f32 = 1.34;
const GLIDE: [&str; 4] = ["highlight", "blue3d", "polaroid", "kinetic"];

fn type_dur(w: &Word) -> f64 {
    ((w.e - w.s) * 0.6).clamp(0.07, 0.34)
}
fn typed(w: &Word, t: f64) -> String {
    let n = w.text.chars().count();
    let k = ((t - w.s) / type_dur(w)).clamp(0.0, 1.0);
    w.text
        .chars()
        .take((n as f64 * k).ceil() as usize)
        .collect()
}

#[derive(Clone)]
struct RowItem {
    word: Word,
    x: f32,
    w: f32,
}
#[derive(Clone)]
struct Row {
    items: Vec<RowItem>,
    width: f32,
    size: f32,
}

#[derive(Clone)]
struct PostLine {
    items: Vec<RowItem>,
    start: f64,
    end: f32,
}
#[derive(Clone)]
struct PostInfo {
    size: f32,
    lines: Vec<PostLine>,
    out_at: f64,
    width: f32,
    extra: f32,
}

struct LetterItem {
    g: LetterGlyph,
    k: f32,
    x: f32,
    y: f32,
    z: f32,
    rx: f32,
    ry: f32,
    rz: f32,
    a: f32,
    color: [u8; 3],
}

#[derive(Clone, Copy)]
struct Frame {
    pos: [f32; 3],
    b: [[f32; 3]; 3],
}

pub struct AmRenderer {
    plan: AmPlan,
    images: Vec<PreparedImage>,
    letters: Letters,
    tex: HashMap<String, Texture>,
    kinetic_items: HashMap<usize, Vec<RowItem>>,
    post_infos: HashMap<usize, PostInfo>,
    layer: Canvas,
    track: Vec<[f32; 7]>,
    fb: Framebuffer,
    acc: Vec<u16>,
    copy: Vec<u8>,
    fps: u32,
}

impl AmRenderer {
    pub fn new(
        plan: AmPlan,
        images: Vec<PreparedImage>,
        _fonts: FontSet,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<Self, String> {
        let lw = (width as f32 * PAD).round() as u32;
        let lh = (height as f32 * PAD).round() as u32;
        let mut r = Self {
            plan,
            images,
            letters: Letters::new(GlyphCfg {
                em: EM,
                pad: 30.0,
                h_mul: 1.36,
                stroke_w: EM * 0.042,
            }),
            tex: HashMap::new(),
            kinetic_items: HashMap::new(),
            post_infos: HashMap::new(),
            layer: Canvas::new(lw.max(1), lh.max(1)),
            track: Vec::new(),
            fb: Framebuffer::new(width, height),
            acc: vec![0; width as usize * height as usize * 4],
            copy: vec![0; width as usize * height as usize * 4],
            fps: fps.max(1),
        };
        r.track = r.build_camera();
        Ok(r)
    }

    fn kk(&self) -> f32 {
        (self.fb.width as f32 / 768.0).min(self.fb.height as f32 / 576.0)
    }
    fn focal(&self) -> f32 {
        D0 * self.kk()
    }

    fn word_width(&mut self, text: &str, size: f32) -> f32 {
        self.letters.text_width(AMSANS, text, size, TRACK)
    }

    /// letters() JS: (glyph, k, x pusat) per huruf mulai dari x kata.
    fn letters_of(&mut self, text: &str, x: f32, size: f32) -> Vec<(LetterGlyph, f32, f32)> {
        let k = size / EM;
        let mut cx = x;
        let mut out = Vec::new();
        for ch in text.chars() {
            let g = self.letters.glyph(AMSANS, ch, GlyphKind::FillStroke, 0.0);
            let adv = g.adv * k + size * TRACK;
            out.push((g, k, cx + adv / 2.0));
            cx += adv;
        }
        out
    }

    fn layout(&mut self, words: &[Word], font: &str, size: f32, max_w: f32) -> Vec<Row> {
        let mut s = size;
        loop {
            let space = s * 0.28;
            let mut rows: Vec<Vec<RowItem>> = vec![Vec::new()];
            let mut width = 0.0f32;
            for w in words {
                let ww = self.letters.measure(font, &w.text, s);
                if !rows.last().unwrap().is_empty() && width + space + ww > max_w {
                    rows.push(Vec::new());
                    width = 0.0;
                }
                width += if rows.last().unwrap().is_empty() {
                    0.0
                } else {
                    space
                } + ww;
                rows.last_mut().unwrap().push(RowItem {
                    word: w.clone(),
                    x: 0.0,
                    w: ww,
                });
            }
            if s > size * 0.45
                && (rows.len() > 3 || rows.iter().any(|r| r.iter().any(|w| w.w > max_w)))
            {
                s *= 0.9;
                continue;
            }
            return rows
                .into_iter()
                .map(|r| {
                    let total = r.iter().map(|w| w.w).sum::<f32>()
                        + space * (r.len() as f32 - 1.0).max(0.0);
                    let mut x = -total / 2.0;
                    let items = r
                        .into_iter()
                        .map(|mut w| {
                            w.x = x;
                            x += w.w + space;
                            w
                        })
                        .collect();
                    Row {
                        items,
                        width: total,
                        size: s,
                    }
                })
                .collect();
        }
    }

    fn layout3d(&mut self, words: &[Word], size: f32, max_w: f32) -> Vec<Row> {
        let mut s = size;
        loop {
            let space = s * 0.27;
            let mut rows: Vec<Vec<RowItem>> = vec![Vec::new()];
            let mut width = 0.0f32;
            for w in words {
                let ww = self.word_width(&w.text, s);
                if !rows.last().unwrap().is_empty() && width + space + ww > max_w {
                    rows.push(Vec::new());
                    width = 0.0;
                }
                width += if rows.last().unwrap().is_empty() {
                    0.0
                } else {
                    space
                } + ww;
                rows.last_mut().unwrap().push(RowItem {
                    word: w.clone(),
                    x: 0.0,
                    w: ww,
                });
            }
            if s > size * 0.55
                && (rows.len() > 3 || rows.iter().any(|r| r.iter().any(|w| w.w > max_w)))
            {
                s *= 0.92;
                continue;
            }
            return rows
                .into_iter()
                .map(|r| {
                    let total = r.iter().map(|w| w.w).sum::<f32>()
                        + space * (r.len() as f32 - 1.0).max(0.0);
                    let mut x = -total / 2.0;
                    let items = r
                        .into_iter()
                        .map(|mut w| {
                            w.x = x;
                            x += w.w + space;
                            w
                        })
                        .collect();
                    Row {
                        items,
                        width: total,
                        size: s,
                    }
                })
                .collect();
        }
    }

    fn kinetic_items(&mut self, sc: &AmScene) -> Vec<RowItem> {
        if let Some(v) = self.kinetic_items.get(&sc.i) {
            return v.clone();
        }
        let mut x = 0.0f32;
        let mut items = Vec::new();
        for w in &sc.words {
            let ww = self.word_width(&w.text, 172.0);
            items.push(RowItem {
                word: w.clone(),
                x,
                w: ww,
            });
            x += ww + 172.0 * 0.27;
        }
        self.kinetic_items.insert(sc.i, items.clone());
        items
    }

    fn post_info(&mut self, sc: &AmScene) -> PostInfo {
        if let Some(v) = self.post_infos.get(&sc.i) {
            return v.clone();
        }
        let size = 25.0f32;
        let name = self.plan.name.clone();
        let name_w = self.letters.measure(AMSANS, &name, size) + 11.0;
        let mut lines = Vec::new();
        for q in &sc.queries {
            let mut x = name_w;
            let mut items = Vec::new();
            for w in q {
                let ww = self.letters.measure(AMSANS, &w.text, size);
                items.push(RowItem {
                    word: w.clone(),
                    x,
                    w: ww,
                });
                x += ww + 7.0;
            }
            lines.push(PostLine {
                start: q.first().map(|w| w.s).unwrap_or(sc.start),
                end: x,
                items,
            });
        }
        if lines.is_empty() {
            lines.push(PostLine {
                items: Vec::new(),
                start: sc.start,
                end: name_w,
            });
        }
        let last = lines
            .last()
            .and_then(|l| l.items.last())
            .map(|i| i.word.clone());
        let out_at = match &last {
            Some(w) => {
                (w.s + type_dur(w) + 0.2).clamp(sc.start + 1.1, (sc.end - 1.15).max(sc.start + 1.1))
            }
            None => sc.start + 1.1,
        };
        let width = lines.iter().map(|l| l.end).fold(424.0f32, f32::max);
        let extra = (lines.len() as f32 - 1.0).max(0.0) * 38.0;
        let info = PostInfo {
            size,
            lines,
            out_at,
            width,
            extra,
        };
        self.post_infos.insert(sc.i, info.clone());
        info
    }

    fn made(&mut self, key: String, make: impl FnOnce(&mut Self) -> Texture) -> Texture {
        if let Some(t) = self.tex.get(&key) {
            return t.clone();
        }
        let t = make(self);
        self.tex.insert(key, t.clone());
        t
    }

    #[allow(clippy::too_many_arguments)]
    fn sheet(
        &mut self,
        cam: &Camera,
        frame: &Frame,
        tex: &Texture,
        x: f32,
        y: f32,
        z: f32,
        w: f32,
        h: f32,
        yaw: f32,
        pitch: f32,
        roll: f32,
        alpha: f32,
        tint: [u8; 3],
    ) {
        let c = to_world_js(&frame.b, x, y, z);
        let center = [
            frame.pos[0] + c[0],
            frame.pos[1] + c[1],
            frame.pos[2] + c[2],
        ];
        let r = to_world_js(
            &frame.b,
            rotate_js([w / 2.0, 0.0, 0.0], yaw, pitch, roll)[0],
            rotate_js([w / 2.0, 0.0, 0.0], yaw, pitch, roll)[1],
            rotate_js([w / 2.0, 0.0, 0.0], yaw, pitch, roll)[2],
        );
        let dv = rotate_js([0.0, h / 2.0, 0.0], yaw, pitch, roll);
        let d = to_world_js(&frame.b, dv[0], dv[1], dv[2]);
        quad(&mut self.fb, cam, tex, center, r, d, alpha, tint, 0.0, 1.0);
    }

    fn draw_letters(
        &mut self,
        cam: &Camera,
        frame: &Frame,
        list: &[LetterItem],
        side: Option<(i32, f32, f32, f32, [u8; 3])>,
    ) {
        let place = |l: &LetterItem, dx: f32, dy: f32, dz: f32| {
            let rx = l.g.w / 2.0 * l.k;
            let ry = l.g.h / 2.0 * l.k;
            let rv = rotate_js([rx, 0.0, 0.0], l.ry, l.rx, l.rz);
            let dv = rotate_js([0.0, ry, 0.0], l.ry, l.rx, l.rz);
            let r = to_world_js(&frame.b, rv[0], rv[1], rv[2]);
            let d = to_world_js(&frame.b, dv[0], dv[1], dv[2]);
            let c = to_world_js(&frame.b, l.x + dx, l.y + dy, l.z + dz);
            (
                [
                    frame.pos[0] + c[0],
                    frame.pos[1] + c[1],
                    frame.pos[2] + c[2],
                ],
                r,
                d,
            )
        };
        if let Some((n, dx, dy, dz, color)) = side {
            for i in (1..=n).rev() {
                for l in list {
                    let (c, r, d) = place(l, dx * i as f32, dy * i as f32, dz * i as f32);
                    quad(&mut self.fb, cam, &l.g.tex, c, r, d, l.a, color, 0.0, 1.0);
                }
            }
        }
        for l in list {
            let (c, r, d) = place(l, 0.0, 0.0, 0.0);
            quad(&mut self.fb, cam, &l.g.tex, c, r, d, l.a, l.color, 0.0, 1.0);
        }
    }

    fn stars3d(
        &mut self,
        cam: &Camera,
        frame: &Frame,
        sc: &AmScene,
        t: f64,
        spots: &[(f32, f32, f32, bool, f32)],
    ) {
        for (i, (x, y, r, kind, z)) in spots.iter().enumerate() {
            let k = back_out(((t - sc.start - 0.05 - i as f64 * 0.07) / 0.38) as f32);
            if k <= 0.0 {
                continue;
            }
            let pulse = 1.0 + (t as f32 * 3.0 + i as f32 * 2.0).sin() * 0.08;
            let kind = *kind;
            let tex = self.made(format!("star{kind}"), |_| {
                let mut c = Canvas::new(256, 256);
                if kind {
                    sparkle(&mut c, 128.0, 128.0, 122.0, 0.0);
                } else {
                    star(&mut c, 128.0, 128.0, 126.0, BLUE, 0.0);
                }
                c.to_texture_mips(4)
            });
            let size = r * 2.0 * k * pulse;
            self.sheet(
                cam,
                frame,
                &tex,
                *x,
                y + (t as f32 * 1.5 + i as f32).sin() * 4.0,
                *z,
                size,
                size,
                0.0,
                0.0,
                if kind { t as f32 * 0.7 + i as f32 } else { 0.0 },
                1.0,
                [255, 255, 255],
            );
        }
    }
}

use crate::glyph::GlyphCache;

fn star_path(cx: f32, cy: f32, r: f32, rot: f32) -> Vec<(f32, f32)> {
    // kurva kuadratik JS disampling: ujung (0,-r),(0.8r,0),(0,r),(-0.8r,0)
    let tips = [(0.0, -r), (r * 0.8, 0.0), (0.0, r), (-r * 0.8, 0.0)];
    let ctrls = [
        (r * 0.16, -r * 0.16),
        (r * 0.16, r * 0.16),
        (-r * 0.16, r * 0.16),
        (-r * 0.16, -r * 0.16),
    ];
    let mut pts = Vec::new();
    for i in 0..4 {
        let p0 = tips[i];
        let p1 = ctrls[i];
        let p2 = tips[(i + 1) % 4];
        for j in 0..8 {
            let u = j as f32 / 8.0;
            let x = (1.0 - u) * (1.0 - u) * p0.0 + 2.0 * (1.0 - u) * u * p1.0 + u * u * p2.0;
            let y = (1.0 - u) * (1.0 - u) * p0.1 + 2.0 * (1.0 - u) * u * p1.1 + u * u * p2.1;
            let (c, s) = (rot.cos(), rot.sin());
            pts.push((cx + x * c - y * s, cy + x * s + y * c));
        }
    }
    pts
}
fn star(c: &mut Canvas, x: f32, y: f32, r: f32, color: [u8; 3], rot: f32) {
    if r <= 0.5 {
        return;
    }
    if let Some(p) = polygon_path(&star_path(x, y, r, rot)) {
        c.fill_path(&p, &Fill::Color(rgb(color)));
    }
}
fn sparkle(c: &mut Canvas, x: f32, y: f32, r: f32, rot: f32) {
    if r <= 1.0 {
        return;
    }
    c.stroke_circle(x, y, r * 0.62, r * 0.13, rgb(PALE));
    star(c, x, y, r, PALE, rot);
}
fn decorate(c: &mut Canvas, sc: &AmScene, t: f64, spots: &[(f32, f32, f32, bool)]) {
    for (i, (x, y, r, kind)) in spots.iter().enumerate() {
        let k = back_out(((t - sc.start - 0.06 - i as f64 * 0.07) / 0.35) as f32);
        let pulse = 1.0 + (t as f32 * 3.0 + i as f32 * 2.0).sin() * 0.09;
        if *kind {
            sparkle(
                c,
                *x,
                y + (t as f32 * 1.6 + i as f32).sin() * 4.0,
                r * k * pulse,
                t as f32 * 0.7 + i as f32,
            );
        } else {
            star(
                c,
                *x,
                y + (t as f32 * 1.4 + i as f32).cos() * 4.0,
                r * k * pulse,
                BLUE,
                0.0,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn text_mid(
    c: &mut Canvas,
    cache: &mut GlyphCache,
    font: &str,
    px: f32,
    text: &str,
    x: f32,
    y: f32,
    align: f32,
    color: [u8; 3],
    faux: f32,
) {
    let (asc, desc) = cache.ascent_descent(font, px);
    c.draw_text_weight(
        cache,
        font,
        px,
        text,
        x,
        y + (asc + desc) / 2.0,
        align,
        0.0,
        &Fill::Color(rgb(color)),
        faux,
    );
}
#[allow(clippy::too_many_arguments)]
fn shadow_text(
    c: &mut Canvas,
    cache: &mut GlyphCache,
    font: &str,
    px: f32,
    text: &str,
    x: f32,
    y: f32,
    align: f32,
    color: [u8; 3],
    shadow: [u8; 3],
    depth: i32,
    faux: f32,
) {
    for i in (1..=depth).rev() {
        text_mid(
            c,
            cache,
            font,
            px,
            text,
            x - i as f32 * 0.9,
            y + i as f32 * 0.9,
            align,
            shadow,
            faux,
        );
    }
    text_mid(c, cache, font, px, text, x, y, align, color, faux);
}
fn sans_faux(px: f32) -> f32 {
    px * 0.052
}

impl AmRenderer {
    fn draw_flat(&mut self, sc: &AmScene, t: f64) {
        // layout dihitung dulu (butuh &mut self), baru gambar ke layer.
        let rows = match sc.kind.as_str() {
            "paper" => self.layout(&sc.words, AMHAND, 102.0, 600.0),
            "plain" => self.layout(&sc.words, AMSANS, 40.0, 420.0),
            _ => Vec::new(),
        };
        let bottle_rows: Vec<Vec<Row>> = if sc.kind == "bottle" {
            let half = sc.words.len().div_ceil(2);
            vec![
                self.layout(&sc.words[..half.min(sc.words.len())], AMHAND, 100.0, 290.0),
                if half < sc.words.len() {
                    self.layout(&sc.words[half..], AMHAND, 100.0, 290.0)
                } else {
                    Vec::new()
                },
            ]
        } else {
            Vec::new()
        };
        let sc = sc.clone();
        let Self {
            layer,
            letters,
            images,
            ..
        } = self;
        let cache = &mut letters.cache;
        match sc.kind.as_str() {
            "search" => {
                let size = 26.0f32;
                let mut queries: Vec<(Vec<RowItem>, f64, f64, f32)> = Vec::new();
                for q in &sc.queries {
                    let mut x = 190.0f32;
                    let mut items = Vec::new();
                    for w in q {
                        let ww = cache_adv(cache, AMSANS, &w.text, size);
                        items.push(RowItem {
                            word: w.clone(),
                            x,
                            w: ww,
                        });
                        x += ww + 8.0;
                    }
                    let typed_at = q.last().map(|w| w.s + type_dur(w)).unwrap_or(sc.start);
                    queries.push((
                        items,
                        q.first().map(|w| w.s).unwrap_or(sc.start),
                        typed_at,
                        x,
                    ));
                }
                if queries.is_empty() {
                    return;
                }
                let bar_w = queries
                    .iter()
                    .map(|q| q.3 - 165.0 + 40.0)
                    .fold(400.0f32, f32::max);
                let mut qi = 0usize;
                while qi + 1 < queries.len() && t >= queries[qi + 1].1 - 0.12 {
                    qi += 1;
                }
                let mut keys: Vec<(f64, f32)> = vec![(0.0, 0.0)];
                for (i, q) in queries.iter().enumerate() {
                    let next = queries.get(i + 1).map(|n| n.1).unwrap_or(sc.end);
                    if i > 0 && keys.last().map(|k| k.1) == Some(1.0) {
                        keys.push((q.1, 0.0));
                    }
                    let out = q.2 + 0.18;
                    if next - out > 0.85 {
                        keys.push((out + 0.22, 1.0));
                    }
                }
                let grid = clamp01(follow(&keys, t, 0.5));
                let first_out = keys
                    .iter()
                    .find(|k| k.1 == 1.0)
                    .map(|k| k.0)
                    .unwrap_or(sc.end);
                let query = &queries[qi];
                let mut cursor_keys: Vec<(f64, f32)> = vec![(0.0, 250.0)];
                for w in &query.0 {
                    cursor_keys.push((w.word.s, w.x + w.w));
                }
                let cursor = follow(&cursor_keys, t, 0.5);
                let wide = (660.0 / (bar_w + 120.0)).min(1.0);
                let breathe = 1.0 + 0.09 * ((t - first_out).max(0.0) as f32 * 1.5).sin();
                let zoom = lerp(1.9, wide * breathe, grid);
                let age = t - sc.start;
                let intro = smoother((age / 0.45) as f32);
                layer.translate(384.0, 288.0);
                layer.scale(zoom, zoom);
                layer.translate(
                    -lerp(
                        (cursor - 110.0).max(270.0),
                        (90.0 + 150.0 + bar_w) / 2.0,
                        grid,
                    ),
                    -lerp(100.0, 288.0, grid),
                );
                layer.save();
                layer.translate(118.0, 100.0 - (1.0 - back_out((age / 0.4) as f32)) * 220.0);
                layer.fill_circle(0.0, 0.0, 30.0, &Fill::Color(rgb(BLUE)));
                layer.stroke_circle(-4.0, -4.0, 11.0, 6.0, rgb([255, 255, 255]));
                layer.line(5.0, 5.0, 14.0, 14.0, 6.0, rgb([255, 255, 255]));
                layer.restore();
                layer.stroke_round_rect(
                    162.0,
                    70.0,
                    bar_w * intro,
                    60.0,
                    20.0,
                    3.5,
                    rgb([12, 15, 19]),
                );
                let mut caret = 190.0f32;
                for w in &query.0 {
                    if t >= w.word.s {
                        let part = typed(&w.word, t);
                        text_mid(
                            layer,
                            cache,
                            AMSANS,
                            size,
                            &part,
                            w.x,
                            102.0,
                            0.0,
                            [12, 15, 19],
                            sans_faux(size),
                        );
                        caret = w.x + cache_adv(cache, AMSANS, &part, size);
                    }
                }
                if (t * 2.4).floor() as i64 % 2 == 0 || t < query.2 {
                    layer.fill_rect(
                        caret + 4.0,
                        86.0,
                        3.0,
                        30.0,
                        &Fill::Color(rgb([12, 15, 19])),
                    );
                }
                let show_grid = clamp01(((t - first_out + 0.25) / 0.5) as f32);
                let out_at = first_out - 0.22;
                if show_grid > 0.01 {
                    let scroll = ((t - out_at).max(0.0) * 62.0) as f32;
                    layer.save();
                    layer.clip_rect(-2000.0, 148.0, 6000.0, 2000.0);
                    for i in 0..12usize {
                        let col = i % 2;
                        let row = i / 2;
                        let cx =
                            (90.0 + 150.0 + bar_w) / 2.0 + if col == 1 { 10.0 } else { -232.0 };
                        let cy = 165.0 + row as f32 * 232.0 - scroll
                            + (1.0 - smoother(show_grid)) * 420.0;
                        if cy > 640.0 || cy < -100.0 {
                            continue;
                        }
                        layer.save();
                        layer.clip_round_rect(cx, cy, 222.0, 212.0, 26.0);
                        if (row + col) % 2 == 1 {
                            if !images.is_empty() && !sc.imgs.is_empty() {
                                let img = &images[sc.imgs[(i / 2) % sc.imgs.len()] % images.len()];
                                layer.draw_image_cover_prepared(img, cx, cy, 222.0, 212.0);
                            }
                        } else {
                            layer.fill_rect(cx, cy, 222.0, 212.0, &Fill::Color(rgb([4, 6, 10])));
                            text_mid(
                                layer,
                                cache,
                                AMSANS,
                                30.0,
                                "?",
                                cx + 111.0,
                                cy + 108.0,
                                0.5,
                                [255, 255, 255],
                                sans_faux(30.0),
                            );
                        }
                        layer.restore();
                    }
                    layer.restore();
                }
                decorate(
                    layer,
                    &sc,
                    t,
                    &[
                        (150.0, 140.0, 18.0, true),
                        (cursor + 40.0, 62.0, 16.0, true),
                    ],
                );
            }
            "paper" => {
                if rows.is_empty() {
                    return;
                }
                let s = rows[0].size;
                let lh = s * 1.15;
                let h = rows.len() as f32 * lh + 46.0;
                let age = t - sc.start;
                layer.translate(384.0, 288.0);
                layer.rotate(-0.03 + 0.02 * smoother((age / 2.0) as f32));
                let zoom = 1.12 - 0.1 * smoother((age / 1.5) as f32);
                layer.scale(zoom, zoom);
                let open = smoother((age / 0.4) as f32);
                layer.save();
                let pts = deckled_pts(-335.0 * open, -h / 2.0, 670.0 * open, h, sc.seed);
                if let Some(p) = polygon_path(&pts) {
                    layer.fill_path(&p, &Fill::Color(rgb([236, 236, 238])));
                    layer.clip_path(&p);
                }
                let shine = -500.0 + ((age as f32 * 520.0) % 1400.0);
                if let Some(p) = polygon_path(&[
                    (shine, h),
                    (shine + 60.0, h),
                    (shine + 150.0, -h),
                    (shine + 90.0, -h),
                ]) {
                    layer.fill_path(&p, &Fill::Color(rgba([120, 205, 255], 0.55)));
                }
                layer.restore();
                for (ri, row) in rows.iter().enumerate() {
                    let y = (ri as f32 - (rows.len() as f32 - 1.0) / 2.0) * lh;
                    for w in &row.items {
                        let k = clamp01(((t - w.word.s) / type_dur(&w.word)) as f32);
                        if k <= 0.0 {
                            continue;
                        }
                        layer.save();
                        layer.clip_rect(w.x - 14.0, y - s, (w.w + 28.0) * k, s * 2.0);
                        text_mid(
                            layer,
                            cache,
                            AMHAND,
                            s,
                            &w.word.text,
                            w.x,
                            y,
                            0.0,
                            [10, 13, 18],
                            0.0,
                        );
                        layer.restore();
                    }
                }
                decorate(
                    layer,
                    &sc,
                    t,
                    &[
                        (295.0, -h / 2.0 - 20.0, 30.0, true),
                        (-305.0, h / 2.0 + 16.0, 26.0, true),
                    ],
                );
            }
            "bottle" => {
                let age = t - sc.start;
                let pulse =
                    1.0 + 0.08 * (std::f32::consts::PI * clamp01(((age - 0.6) / 0.8) as f32)).sin();
                layer.translate(384.0, 288.0);
                let zoom = 0.98 + age.min(4.0) as f32 * 0.022;
                layer.scale(zoom, zoom);
                for (side, rows) in bottle_rows.iter().enumerate() {
                    if rows.is_empty() {
                        continue;
                    }
                    let s = rows[0].size;
                    for (ri, row) in rows.iter().enumerate() {
                        let y = (ri as f32 - (rows.len() as f32 - 1.0) / 2.0) * s * 1.05;
                        let shift = if side == 1 {
                            70.0 - (-row.width / 2.0)
                        } else {
                            -70.0 - row.width / 2.0
                        };
                        for w in &row.items {
                            let k = clamp01(((t - w.word.s) / type_dur(&w.word)) as f32);
                            if k <= 0.0 {
                                continue;
                            }
                            layer.save();
                            layer.clip_rect(w.x + shift - 14.0, y - s, (w.w + 28.0) * k, s * 2.0);
                            shadow_text(
                                layer,
                                cache,
                                AMHAND,
                                s,
                                &w.word.text,
                                w.x + shift,
                                y,
                                0.0,
                                [10, 20, 32],
                                CYAN,
                                2,
                                0.0,
                            );
                            layer.restore();
                        }
                    }
                }
                layer.scale(pulse, pulse);
                let shape = bottle_pts();
                if let Some(p) = polygon_path(&shape) {
                    layer.fill_path(&p, &Fill::Color(rgb([255, 255, 255])));
                }
                let into = smoother((age / 0.6) as f32);
                let w = lerp(420.0, 36.0, into);
                let h = lerp(92.0, 150.0, into);
                let top = lerp(-46.0, -50.0, into);
                layer.fill_rect(-w / 2.0, top, w, h, &Fill::Color(rgb([233, 234, 236])));
                layer.fill_rect(
                    w / 2.0 - 12.0,
                    top,
                    5.0,
                    h,
                    &Fill::Color(rgb([169, 173, 179])),
                );
                layer.fill_rect(-4.0, top, 5.0, h * into, &Fill::Color(rgb([207, 210, 214])));
                if let Some(p) = polygon_path(&shape) {
                    layer.stroke_path(&p, 6.0, rgb([8, 10, 13]), tiny_skia::LineCap::Round);
                }
                let drop = back_out(((age - 0.55) / 0.4) as f32);
                if age > 0.55 {
                    layer.fill_round_rect(
                        -14.0,
                        -148.0 - (1.0 - drop) * 110.0,
                        28.0,
                        28.0,
                        4.0,
                        &Fill::Color(rgb([154, 91, 45])),
                    );
                }
                layer.scale(1.0 / pulse, 1.0 / pulse);
                decorate(
                    layer,
                    &sc,
                    t,
                    &[
                        (-190.0, -130.0, 24.0, true),
                        (150.0, 110.0, 30.0, true),
                        (230.0, -150.0, 14.0, true),
                    ],
                );
            }
            _ => {
                // plain
                if rows.is_empty() {
                    return;
                }
                let s = rows[0].size;
                let age = t - sc.start;
                layer.translate(384.0, 288.0);
                let zoom = 1.0 + age.min(4.0) as f32 * 0.05;
                layer.scale(zoom, zoom);
                if sc.heart && sc.words.len() >= 2 {
                    let pts: Vec<(f32, f32)> = (0..90)
                        .map(|i| {
                            let a = 0.55 + i as f32 / 89.0 * std::f32::consts::PI * 2.15;
                            let x = 16.0 * a.sin().powi(3);
                            let y = -(13.0 * a.cos()
                                - 5.0 * (2.0 * a).cos()
                                - 2.0 * (3.0 * a).cos()
                                - (4.0 * a).cos());
                            (x * 11.5, y * 7.6 + 6.0)
                        })
                        .collect();
                    let prog = smoother(((t - sc.words[1].s) / 0.9) as f32);
                    let n = ((pts.len() - 1) as f32 * clamp01(prog)).floor() as usize;
                    if n >= 1 {
                        layer.stroke_polyline(&pts[..=n], 4.0, rgb(BLUE), false);
                    }
                }
                for (ri, row) in rows.iter().enumerate() {
                    let y = (ri as f32 - (rows.len() as f32 - 1.0) / 2.0) * s * 1.2;
                    for w in &row.items {
                        if t < w.word.s {
                            continue;
                        }
                        let k = back_out(((t - w.word.s) / 0.26) as f32);
                        layer.save();
                        layer.translate(w.x + w.w / 2.0, y);
                        let sc2 = 0.7 + 0.3 * k;
                        layer.scale(sc2, sc2);
                        shadow_text(
                            layer,
                            cache,
                            AMSANS,
                            s,
                            &typed(&w.word, t),
                            0.0,
                            0.0,
                            0.5,
                            [6, 16, 28],
                            [92, 196, 255],
                            2,
                            sans_faux(s),
                        );
                        layer.restore();
                    }
                }
                decorate(
                    layer,
                    &sc,
                    t,
                    &[(-150.0, -46.0, 17.0, true), (120.0, 26.0, 13.0, true)],
                );
            }
        }
    }
}

fn cache_adv(cache: &mut GlyphCache, font: &str, text: &str, px: f32) -> f32 {
    text.chars()
        .map(|ch| cache.adv(font, ch, px).unwrap_or(px * 0.5))
        .sum()
}
fn deckled_pts(x: f32, y: f32, w: f32, h: f32, seed: u32) -> Vec<(f32, f32)> {
    let mut r = rng(seed);
    let mut pts = vec![(x, y)];
    let mut i = 0.0f32;
    while i <= w {
        pts.push((x + i, y + (r() - 0.5) * 9.0));
        i += 16.0;
    }
    let mut i = 0.0f32;
    while i <= w {
        pts.push((x + w - i, y + h + (r() - 0.5) * 9.0));
        i += 16.0;
    }
    pts
}
fn bottle_pts() -> Vec<(f32, f32)> {
    // path JS disampling kurva kuadratiknya
    let mut pts = vec![(-17.0, -122.0), (17.0, -122.0), (17.0, -88.0)];
    let quad = |pts: &mut Vec<(f32, f32)>, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32)| {
        for j in 1..=8 {
            let u = j as f32 / 8.0;
            pts.push((
                (1.0 - u) * (1.0 - u) * p0.0 + 2.0 * (1.0 - u) * u * p1.0 + u * u * p2.0,
                (1.0 - u) * (1.0 - u) * p0.1 + 2.0 * (1.0 - u) * u * p1.1 + u * u * p2.1,
            ));
        }
    };
    quad(&mut pts, (17.0, -88.0), (46.0, -78.0), (46.0, -48.0));
    pts.push((46.0, 112.0));
    quad(&mut pts, (46.0, 112.0), (46.0, 128.0), (28.0, 130.0));
    pts.push((-28.0, 130.0));
    quad(&mut pts, (-28.0, 130.0), (-46.0, 128.0), (-46.0, 112.0));
    pts.push((-46.0, -48.0));
    quad(&mut pts, (-46.0, -48.0), (-46.0, -78.0), (-17.0, -88.0));
    pts
}

fn cubic_pts(p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), p3: (f32, f32)) -> Vec<(f32, f32)> {
    (0..=16)
        .map(|j| {
            let u = j as f32 / 16.0;
            let v = 1.0 - u;
            (
                v * v * v * p0.0
                    + 3.0 * v * v * u * p1.0
                    + 3.0 * v * u * u * p2.0
                    + u * u * u * p3.0,
                v * v * v * p0.1
                    + 3.0 * v * v * u * p1.1
                    + 3.0 * v * u * u * p2.1
                    + u * u * u * p3.1,
            )
        })
        .collect()
}

impl AmRenderer {
    fn draw_scene3d(&mut self, cam: &Camera, sc: &AmScene, t: f64, frame: &Frame) {
        match sc.kind.as_str() {
            "kinetic" => {
                let size = 172.0f32;
                let items = self.kinetic_items(sc);
                let mut r = rng(sc.seed);
                let mut list: Vec<LetterItem> = Vec::new();
                for (wi, w) in items.iter().enumerate() {
                    let all = self.letters_of(&w.word.text, w.x, size);
                    let next_s = items
                        .get(wi + 1)
                        .map(|n| n.word.s)
                        .unwrap_or(w.word.s + 1.0);
                    let fly = ((next_s - w.word.s) * 1.5).clamp(0.2, 0.46);
                    let n = all.len().max(1);
                    for (i, (g, k, x)) in all.into_iter().enumerate() {
                        let start = w.word.s + type_dur(&w.word) * i as f64 / n as f64;
                        let fx = 90.0 + r() * 200.0;
                        let fy = (r() - 0.5) * 420.0;
                        let fz = 420.0 + r() * 700.0;
                        let fr = (r() - 0.5) * 2.0;
                        let rest = (r() - 0.5) * 16.0;
                        let lean = (r() - 0.5) * 0.09;
                        let kk = clamp01(((t - start + fly * 0.22) / fly) as f32);
                        if kk <= 0.0 {
                            continue;
                        }
                        let m = (1.0 - kk).powi(3);
                        list.push(LetterItem {
                            g,
                            k,
                            x: x + fx * m,
                            y: rest + fy * m,
                            z: fz * m,
                            rx: 0.0,
                            ry: fr * m * 0.6,
                            rz: lean + fr * m,
                            a: clamp01(kk * 2.6),
                            color: [6, 8, 12],
                        });
                    }
                }
                self.draw_letters(cam, frame, &list, Some((7, -1.7, 0.4, 2.2, [20, 186, 255])));
            }
            "highlight" => {
                let rows = self.layout3d(&sc.words, 104.0, 660.0);
                if rows.is_empty() {
                    return;
                }
                let s = rows[0].size;
                let lh = s * 1.3;
                let cyan = self.made("cyan".into(), |_| {
                    let mut c = Canvas::new(64, 64);
                    c.fill_rect(2.0, 2.0, 60.0, 60.0, &Fill::Color(rgb([20, 198, 255])));
                    c.to_texture()
                });
                let mut list: Vec<LetterItem> = Vec::new();
                for (ri, row) in rows.iter().enumerate() {
                    let y = (ri as f32 - (rows.len() as f32 - 1.0) / 2.0) * lh;
                    let left = -row.width / 2.0 - 16.0;
                    if row.items.is_empty() || t < row.items[0].word.s - 0.02 {
                        continue;
                    }
                    let mut keys: Vec<(f64, f32)> = vec![(0.0, left)];
                    for w in &row.items {
                        keys.push((w.word.s, w.x + w.w + 14.0));
                    }
                    let right = follow(&keys, t, 0.5);
                    if right - left < 4.0 {
                        continue;
                    }
                    for i in (1..=6).rev() {
                        self.sheet(
                            cam,
                            frame,
                            &cyan,
                            (left + right) / 2.0 - i as f32 * 0.9,
                            y + i as f32 * 0.9,
                            6.0 + i as f32 * 3.0,
                            right - left,
                            s * 1.18,
                            0.0,
                            0.0,
                            0.0,
                            1.0,
                            [150, 190, 215],
                        );
                    }
                    self.sheet(
                        cam,
                        frame,
                        &cyan,
                        (left + right) / 2.0,
                        y,
                        6.0,
                        right - left,
                        s * 1.18,
                        0.0,
                        0.0,
                        0.0,
                        1.0,
                        [255, 255, 255],
                    );
                    for w in &row.items {
                        if t < w.word.s - 0.04 {
                            continue;
                        }
                        let open = ease_out(
                            ((t - w.word.s + 0.04) / (type_dur(&w.word) + 0.16).min(0.42)) as f32,
                        );
                        for (g, k, x) in self.letters_of(&w.word.text, w.x, s) {
                            list.push(LetterItem {
                                g,
                                k,
                                x: lerp(w.x + s * 0.3, x, open),
                                y,
                                z: 0.0,
                                rx: 0.0,
                                ry: 0.0,
                                rz: 0.0,
                                a: clamp01(((t - w.word.s + 0.04) / 0.08) as f32),
                                color: [5, 9, 16],
                            });
                        }
                    }
                }
                self.draw_letters(cam, frame, &list, None);
                let wide = rows[0].width / 2.0;
                let tall = rows.len() as f32 * lh / 2.0;
                self.stars3d(
                    cam,
                    frame,
                    sc,
                    t,
                    &[
                        (-wide - 34.0, -tall - 22.0, 40.0, false, -40.0),
                        (wide + 56.0, tall + 30.0, 66.0, false, -90.0),
                        (wide - 24.0, -tall - 30.0, 46.0, true, -130.0),
                        (-wide + 30.0, tall + 16.0, 32.0, true, -60.0),
                        (wide + 2.0, tall + 70.0, 15.0, false, 40.0),
                        (-wide - 96.0, -tall - 66.0, 13.0, false, 120.0),
                    ],
                );
            }
            "blue3d" => {
                let rows = self.layout3d(&sc.words, 104.0, 660.0);
                if rows.is_empty() {
                    return;
                }
                let s = rows[0].size;
                let lh = s * 1.12;
                let mut list: Vec<LetterItem> = Vec::new();
                for (ri, row) in rows.iter().enumerate() {
                    let y = (ri as f32 - (rows.len() as f32 - 1.0) / 2.0) * lh;
                    for w in &row.items {
                        let all = self.letters_of(&w.word.text, w.x, s);
                        let n = all.len().max(1);
                        for (i, (g, k, x)) in all.into_iter().enumerate() {
                            let kk = clamp01(
                                ((t - w.word.s - type_dur(&w.word) * i as f64 / n as f64 + 0.05)
                                    / 0.26) as f32,
                            );
                            if kk <= 0.0 {
                                continue;
                            }
                            let m = (1.0 - kk).powi(3);
                            let color = [
                                lerp(190.0, 38.0, kk) as u8,
                                lerp(196.0, 166.0, kk) as u8,
                                lerp(204.0, 246.0, kk) as u8,
                            ];
                            list.push(LetterItem {
                                g,
                                k,
                                x,
                                y: y + m * 26.0,
                                z: m * 150.0,
                                rx: 0.0,
                                ry: m * 1.1,
                                rz: 0.0,
                                a: clamp01(kk * 2.0),
                                color,
                            });
                        }
                    }
                }
                self.draw_letters(cam, frame, &list, Some((8, -0.85, 0.7, 2.1, [9, 24, 44])));
                let wide = rows[0].width / 2.0;
                self.stars3d(
                    cam,
                    frame,
                    sc,
                    t,
                    &[
                        (-wide - 46.0, -58.0, 52.0, false, -80.0),
                        (wide + 34.0, 66.0, 48.0, false, -110.0),
                        (wide + 4.0, -54.0, 40.0, true, -150.0),
                        (-wide - 2.0, 54.0, 32.0, true, -60.0),
                        (-wide - 92.0, -104.0, 14.0, false, 60.0),
                        (wide - 30.0, 108.0, 11.0, false, 90.0),
                    ],
                );
            }
            "polaroid" => {
                let age = t - sc.start;
                let img_id = sc.imgs.first().copied().unwrap_or(0);
                let img = if self.images.is_empty() {
                    None
                } else {
                    Some(self.images[img_id % self.images.len()].image.clone())
                };
                let card = self.made(format!("pol{img_id}"), |_| {
                    let mut c = Canvas::new(660, 768);
                    c.fill_rect(14.0, 18.0, 646.0, 750.0, &Fill::Color(rgb([201, 206, 213])));
                    c.fill_rect(2.0, 2.0, 640.0, 744.0, &Fill::Color(rgb([252, 252, 253])));
                    if let Some(img) = &img {
                        c.draw_image_cover(img, 36.0, 36.0, 572.0, 582.0);
                    }
                    c.to_texture_mips(2)
                });
                let (w, h, cx, cy) = (320.0f32, 372.0f32, 62.0f32, -34.0f32);
                let yaw = -0.42 + 0.26 * smoother((age / 1.7) as f32);
                let roll = 0.2 - 0.09 * smoother((age / 1.5) as f32);
                let open = smoother((age / 0.75) as f32);
                let line = -h / 2.0 + h * open;
                let radius = 34.0f32;
                let n = 44usize;
                for i in 0..n {
                    let v0 = i as f32 / n as f32;
                    let v1 = (i + 1) as f32 / n as f32;
                    let mid = -h / 2.0 + h * (v0 + v1) / 2.0;
                    let (mut y, mut z, mut pitch, mut light) = (mid, 40.0f32, 0.0f32, 255.0f32);
                    if mid > line {
                        let a = ((mid - line) / radius).min(5.6);
                        y = line + radius * a.sin();
                        z = 40.0 - radius * (1.0 - a.cos());
                        pitch = -a;
                        light = 150.0 + 105.0 * a.cos().abs();
                    }
                    let turn = |v: [f32; 3]| {
                        let rv = rotate_js(v, yaw, 0.0, roll);
                        to_world_js(&frame.b, rv[0], rv[1], rv[2])
                    };
                    let base = to_world_js(&frame.b, cx, cy, 0.0);
                    let off = turn([0.0, y, z]);
                    let centre = [
                        frame.pos[0] + base[0] + off[0],
                        frame.pos[1] + base[1] + off[1],
                        frame.pos[2] + base[2] + off[2],
                    ];
                    let half = (h / n as f32 + 1.4) / 2.0;
                    crate::raster::quad(
                        &mut self.fb,
                        cam,
                        &card,
                        centre,
                        turn([w / 2.0, 0.0, 0.0]),
                        turn([0.0, half * pitch.cos(), half * pitch.sin()]),
                        1.0,
                        [light as u8, light as u8, light as u8],
                        v0,
                        v1,
                    );
                }
                let rows = self.layout3d(&sc.words, 104.0, 440.0);
                let mut list: Vec<LetterItem> = Vec::new();
                if !rows.is_empty() {
                    let s = rows[0].size;
                    let base_y = 150.0 - (rows.len() as f32 - 1.0) * s * 0.5;
                    for (ri, row) in rows.iter().enumerate() {
                        for word in &row.items {
                            let all = self.letters_of(&word.word.text, word.x, s);
                            let nn = all.len().max(1);
                            for (i, (g, k, x)) in all.into_iter().enumerate() {
                                let kk = clamp01(
                                    ((t - word.word.s
                                        - type_dur(&word.word) * i as f64 / nn as f64
                                        + 0.05)
                                        / 0.3) as f32,
                                );
                                if kk <= 0.0 {
                                    continue;
                                }
                                let m = (1.0 - kk).powi(3);
                                list.push(LetterItem {
                                    g,
                                    k,
                                    x: x - 80.0,
                                    y: base_y + ri as f32 * s * 1.02 + m * 40.0,
                                    z: -90.0 - m * 200.0,
                                    rx: 0.0,
                                    ry: 0.0,
                                    rz: -0.07,
                                    a: clamp01(kk * 2.0),
                                    color: [38, 166, 246],
                                });
                            }
                        }
                    }
                }
                let words: String = sc
                    .words
                    .iter()
                    .take(2)
                    .map(|v| v.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let script = self.made(format!("sig{words}"), |this| {
                    let mut c = Canvas::new(800, 300);
                    let wtext = cache_adv(&mut this.letters.cache, AMHAND, &words, 170.0);
                    c.save();
                    c.translate(400.0, 140.0);
                    let sx = (760.0 / wtext.max(1.0)).min(1.0);
                    c.scale(sx, 1.0);
                    text_mid(
                        &mut c,
                        &mut this.letters.cache,
                        AMHAND,
                        170.0,
                        &words,
                        0.0,
                        0.0,
                        0.5,
                        BLUE,
                        0.0,
                    );
                    c.restore();
                    c.line(60.0, 96.0, 740.0, 126.0, 5.0, rgb(BLUE));
                    c.line(250.0, 20.0, 130.0, 290.0, 5.0, rgb(BLUE));
                    c.to_texture_mips(2)
                });
                let first_s = sc.words.first().map(|w| w.s).unwrap_or(sc.start);
                self.sheet(
                    cam,
                    frame,
                    &script,
                    -92.0,
                    58.0,
                    -40.0,
                    400.0,
                    150.0,
                    0.0,
                    0.0,
                    -0.1,
                    smoother(((t - first_s) / 0.5) as f32),
                    [255, 255, 255],
                );
                self.draw_letters(cam, frame, &list, Some((8, -0.9, 0.8, 2.4, [9, 24, 44])));
                self.stars3d(
                    cam,
                    frame,
                    sc,
                    t,
                    &[
                        (-286.0, 104.0, 52.0, true, -130.0),
                        (226.0, -190.0, 58.0, true, -100.0),
                        (-120.0, 236.0, 19.0, false, -40.0),
                        (-178.0, -18.0, 15.0, true, 80.0),
                    ],
                );
            }
            "post" => {
                let info = self.post_info(sc);
                let slide = smoother(((t - info.out_at) / 0.7) as f32);
                let mut picture = Canvas::new(720, 640);
                for (i, id) in sc.imgs.iter().enumerate() {
                    if !self.images.is_empty() {
                        let img = &self.images[*id % self.images.len()];
                        picture.draw_image_cover_prepared(
                            img,
                            (i as f32 - slide) * 732.0,
                            0.0,
                            720.0,
                            640.0,
                        );
                    }
                }
                let picture = picture.to_texture_mips(2);
                let yaw = 0.2 * sc.side * (1.0 - 0.6 * smoother(((t - sc.start) / 1.2) as f32))
                    + 0.16 * sc.side * smoother(((t - info.out_at) / 0.9) as f32);
                self.sheet(
                    cam,
                    frame,
                    &picture,
                    0.0,
                    -46.0,
                    0.0,
                    424.0,
                    376.0,
                    yaw,
                    0.0,
                    0.0,
                    1.0,
                    [255, 255, 255],
                );
                let name = self.plan.name.clone();
                let header = self.made(format!("head{name}"), |this| {
                    let mut c = Canvas::new(1060, 100);
                    c.fill_circle(50.0, 50.0, 30.0, &Fill::Color(rgb([16, 20, 24])));
                    text_mid(
                        &mut c,
                        &mut this.letters.cache,
                        AMSANS,
                        36.0,
                        &name,
                        96.0,
                        52.0,
                        0.0,
                        [16, 20, 24],
                        sans_faux(36.0),
                    );
                    for i in -1..=1 {
                        c.fill_circle(
                            1030.0,
                            50.0 + i as f32 * 17.0,
                            5.0,
                            &Fill::Color(rgb([16, 20, 24])),
                        );
                    }
                    c.to_texture_mips(2)
                });
                self.sheet(
                    cam,
                    frame,
                    &header,
                    0.0,
                    -260.0,
                    0.0,
                    424.0,
                    40.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    [255, 255, 255],
                );
                let q = 2.5f32;
                let cw = ((info.width + 30.0) * q).ceil() as u32;
                let ch = ((120.0 + info.extra) * q).ceil() as u32;
                let mut c = Canvas::new(cw.max(1), ch.max(1));
                c.scale(q, q);
                let ink = rgb([16, 20, 24]);
                let mut heart = cubic_pts((14.0, 32.0), (-4.0, 19.0), (5.0, 6.0), (14.0, 17.0));
                heart.extend(cubic_pts(
                    (14.0, 17.0),
                    (23.0, 6.0),
                    (32.0, 19.0),
                    (14.0, 32.0),
                ));
                c.stroke_polyline(&heart, 2.4, ink, false);
                c.stroke_round_rect(80.0, 10.0, 22.0, 18.0, 8.0, 2.4, ink);
                c.stroke_polyline(&[(85.0, 27.0), (83.0, 33.0), (93.0, 27.0)], 2.4, ink, false);
                let share = cubic_pts((146.0, 32.0), (147.0, 20.0), (155.0, 15.0), (166.0, 15.0));
                c.stroke_polyline(&share, 2.4, ink, false);
                c.stroke_polyline(
                    &[(160.0, 8.0), (168.0, 15.0), (160.0, 22.0)],
                    2.4,
                    ink,
                    false,
                );
                let star_pts: Vec<(f32, f32)> = (0..10)
                    .map(|i| {
                        let a = -1.571 + i as f32 * 0.6283;
                        let rad = if i % 2 == 1 { 6.0 } else { 13.0 };
                        (408.0 + a.cos() * rad, 20.0 + a.sin() * rad)
                    })
                    .collect();
                c.stroke_polyline(&star_pts, 2.4, ink, true);
                for (txt, x) in [("13,1K", 36.0), ("77", 109.0), ("164", 174.0)] {
                    text_mid(
                        &mut c,
                        &mut self.letters.cache,
                        AMSANS,
                        15.0,
                        txt,
                        x,
                        21.0,
                        0.0,
                        [16, 20, 24],
                        sans_faux(15.0),
                    );
                }
                for (i, line) in info.lines.iter().enumerate() {
                    if i > 0 && t < line.start - 0.1 {
                        continue;
                    }
                    let y = 66.0 + i as f32 * 38.0;
                    text_mid(
                        &mut c,
                        &mut self.letters.cache,
                        AMSANS,
                        info.size,
                        &name,
                        0.0,
                        y,
                        0.0,
                        [16, 20, 24],
                        sans_faux(info.size),
                    );
                    for w in &line.items {
                        if t >= w.word.s {
                            text_mid(
                                &mut c,
                                &mut self.letters.cache,
                                AMSANS,
                                info.size,
                                &typed(&w.word, t),
                                w.x,
                                y,
                                0.0,
                                [35, 42, 49],
                                sans_faux(info.size),
                            );
                        }
                    }
                }
                let width = cw as f32 / q;
                let strip = c.to_texture_mips(2);
                self.sheet(
                    cam,
                    frame,
                    &strip,
                    -212.0 + width / 2.0,
                    208.0 + info.extra / 2.0,
                    -4.0,
                    width,
                    120.0 + info.extra,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    [255, 255, 255],
                );
                let nav = self.made("nav".into(), |_| {
                    let mut c = Canvas::new(1060, 130);
                    c.scale(2.5, 2.5);
                    let ink = rgb([16, 20, 24]);
                    if let Some(p) = polygon_path(&[
                        (20.0, 26.0),
                        (33.0, 14.0),
                        (46.0, 26.0),
                        (46.0, 40.0),
                        (20.0, 40.0),
                    ]) {
                        c.fill_path(&p, &Fill::Color(ink));
                    }
                    c.stroke_circle(144.0, 25.0, 10.0, 3.0, ink);
                    c.line(152.0, 33.0, 159.0, 40.0, 3.0, ink);
                    c.stroke_circle(265.0, 27.0, 14.0, 3.0, ink);
                    c.line(257.0, 27.0, 273.0, 27.0, 3.0, ink);
                    c.line(265.0, 19.0, 265.0, 35.0, 3.0, ink);
                    c.stroke_polyline(
                        &[(384.0, 15.0), (402.0, 27.0), (384.0, 39.0)],
                        3.0,
                        ink,
                        true,
                    );
                    c.to_texture_mips(2)
                });
                self.sheet(
                    cam,
                    frame,
                    &nav,
                    0.0,
                    264.0 + info.extra,
                    -18.0,
                    424.0,
                    52.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    [255, 255, 255],
                );
                self.stars3d(
                    cam,
                    frame,
                    sc,
                    t,
                    &[
                        (-214.0, -212.0, 30.0, true, -60.0),
                        (232.0, 108.0, 26.0, true, -60.0),
                    ],
                );
            }
            _ => {}
        }
    }

    fn view(&mut self, sc: &AmScene, t: f64) -> [f32; 7] {
        let (a, b): ([f32; 4], [f32; 4]) = match sc.kind.as_str() {
            "kinetic" => ([-0.42, 0.11, -0.07, 1.22], [0.20, -0.07, 0.04, 0.96]),
            "highlight" => ([0.34, 0.15, 0.02, 1.20], [-0.22, -0.09, -0.09, 0.93]),
            "blue3d" => ([-0.24, 0.09, 0.16, 1.08], [0.42, 0.14, -0.34, 0.94]),
            "polaroid" => ([0.44, 0.25, 0.09, 1.26], [-0.24, -0.09, -0.04, 0.97]),
            "post" => ([0.30, -0.12, 0.03, 1.12], [-0.22, 0.07, -0.02, 0.98]),
            "search" => ([-0.36, 0.17, -0.05, 1.12], [0.30, -0.09, 0.05, 0.95]),
            "paper" => ([0.38, 0.17, 0.05, 1.18], [-0.26, -0.07, -0.03, 0.94]),
            "bottle" => ([-0.40, 0.09, -0.02, 1.12], [0.34, -0.06, 0.02, 0.93]),
            _ => ([0.22, 0.11, 0.0, 1.10], [-0.20, -0.06, 0.0, 0.92]),
        };
        let span = (sc.end - sc.from).max(1.0);
        let k = clamp01(((t - sc.from) / span) as f32);
        let u = 0.45 * k + 0.55 * smoother(k);
        let mut yaw = lerp(a[0], b[0], u);
        let mut pitch = lerp(a[1], b[1], u);
        let mut roll = lerp(a[2], b[2], u);
        let far = lerp(a[3], b[3], u);
        let (mut x, mut y, mut dist) = (0.0f32, 0.0f32, D0 * far);
        if sc.side < 0.0 && sc.kind != "blue3d" {
            yaw = -yaw;
        }
        if sc.kind == "kinetic" {
            let items = self.kinetic_items(sc);
            if let Some(last) = items.last() {
                let total = last.x + last.w;
                let keys: Vec<(f64, f32)> = items
                    .iter()
                    .map(|w| {
                        (
                            w.word.s - 0.12,
                            if total <= 640.0 {
                                total / 2.0
                            } else {
                                (w.x + w.w - 185.0).clamp(300.0, total - 240.0)
                            },
                        )
                    })
                    .collect();
                x = follow(&keys, t, 0.5);
            }
        } else if sc.kind == "post" {
            let info = self.post_info(sc);
            let near = smoother(((t - sc.start - 0.15) / 0.8) as f32)
                * (1.0 - smoother(((t - info.out_at) / 0.85) as f32));
            let mut tail_keys: Vec<(f64, f32)> = vec![(0.0, 0.0)];
            for l in &info.lines {
                for w in &l.items {
                    tail_keys.push((w.word.s, w.x + w.w));
                }
            }
            let tail = follow(&tail_keys, t, 0.5);
            let down_keys: Vec<(f64, f32)> = info
                .lines
                .iter()
                .enumerate()
                .map(|(i, l)| (l.start, i as f32 * 38.0))
                .collect();
            let down = follow(&down_keys, t, 0.5);
            x = lerp(0.0, -212.0 + (tail - 95.0).max(125.0), near);
            y = lerp(info.extra * 0.4, 160.0 + down, near);
            dist = lerp(D0 * far * (1.02 + info.extra / 700.0), D0 * 0.43, near);
            yaw = lerp(yaw, -0.2 * sc.side, near);
            pitch = lerp(pitch, 0.06, near);
        }
        yaw += 0.075 * (t as f32 * 1.05).sin();
        pitch += 0.048 * (t as f32 * 0.8 + 1.3).sin();
        roll += 0.018 * (t as f32 * 0.6 + 0.4).sin();
        let bb = basis_js(0.0, 0.0, sc.roll);
        let p = [
            sc.pos[0] + bb[0][0] * x + bb[1][0] * y,
            sc.pos[1] + bb[0][1] * x + bb[1][1] * y,
            sc.pos[2] + bb[0][2] * x + bb[1][2] * y,
        ];
        [p[0], p[1], p[2], yaw, pitch, roll + sc.roll, dist]
    }

    fn build_camera(&mut self) -> Vec<[f32; 7]> {
        if self.plan.scenes.is_empty() {
            return Vec::new();
        }
        let duration = self.plan.duration;
        let n = (duration * 120.0).ceil() as usize + 3;
        let scenes = self.plan.scenes.clone();
        let takeover = |sc: &AmScene| {
            if GLIDE.contains(&sc.kind.as_str()) || sc.kind == "bottle" {
                sc.from
            } else {
                sc.from + sc.trans * 0.5
            }
        };
        let mut raw: Vec<[f32; 7]> = Vec::with_capacity(n);
        let mut seg: Vec<usize> = Vec::with_capacity(n);
        let (mut i, mut cut) = (0usize, 0usize);
        for f in 0..n {
            let t = f as f64 / 120.0;
            while i + 1 < scenes.len() && t >= takeover(&scenes[i + 1]) {
                i += 1;
                if !GLIDE.contains(&scenes[i].kind.as_str()) && scenes[i].kind != "bottle" {
                    cut += 1;
                }
            }
            let sc = &scenes[i];
            let mut pose = self.view(sc, t);
            if i > 0
                && (GLIDE.contains(&sc.kind.as_str()) || sc.kind == "bottle")
                && t < sc.from + sc.trans
            {
                let e = smoother(((t - sc.from) / sc.trans) as f32);
                let old = self.view(&scenes[i - 1], t);
                let mid = (std::f32::consts::PI * clamp01(((t - sc.from) / sc.trans) as f32)).sin();
                for k in 0..7 {
                    pose[k] = lerp(old[k], pose[k], e);
                }
                pose[6] += mid * mid * if sc.kind == "bottle" { 120.0 } else { 330.0 };
            }
            raw.push(pose);
            seg.push(cut);
        }
        let sigma = 12.0f32;
        let radius = (sigma * 3.0).ceil() as i32;
        let nseg = cut + 1;
        let mut first = vec![usize::MAX; nseg];
        let mut last = vec![0usize; nseg];
        for (f, k) in seg.iter().enumerate() {
            if first[*k] == usize::MAX {
                first[*k] = f;
            }
            last[*k] = f;
        }
        (0..n)
            .map(|f| {
                let mut out = [0.0f32; 7];
                let mut sum = 0.0f32;
                for j in -radius..=radius {
                    let idx =
                        (f as i32 + j).clamp(first[seg[f]] as i32, last[seg[f]] as i32) as usize;
                    let w = (-(j * j) as f32 / (2.0 * sigma * sigma)).exp();
                    for k in 0..7 {
                        out[k] += raw[idx][k] * w;
                    }
                    sum += w;
                }
                out.map(|v| v / sum)
            })
            .collect()
    }

    fn draw_scene(&mut self, cam: &Camera, sc: &AmScene, t: f64) {
        let frame = Frame {
            pos: sc.pos,
            b: basis_js(0.0, 0.0, sc.roll),
        };
        if matches!(
            sc.kind.as_str(),
            "kinetic" | "highlight" | "blue3d" | "polaroid" | "post"
        ) {
            self.draw_scene3d(cam, sc, t, &frame);
            return;
        }
        let kk = self.kk();
        let (lw, lh) = (self.layer.width(), self.layer.height());
        self.layer.clear();
        self.layer.set_transform_ks(
            kk,
            (lw as f32 - 768.0 * kk) / 2.0,
            (lh as f32 - 576.0 * kk) / 2.0,
        );
        self.layer.save();
        self.draw_flat(sc, t);
        self.layer.restore();
        let tex = self.layer.to_texture();
        self.sheet(
            cam,
            &frame,
            &tex,
            0.0,
            0.0,
            0.0,
            lw as f32 / kk,
            lh as f32 / kk,
            0.0,
            0.0,
            0.0,
            1.0,
            [255, 255, 255],
        );
    }

    fn world(&mut self, t: f64) -> (usize, f32) {
        self.fb.clear([255, 255, 255, 255]);
        if self.plan.scenes.is_empty() {
            return (0, 1.0);
        }
        let scenes = self.plan.scenes.clone();
        let mut i = 0usize;
        while i + 1 < scenes.len() && t >= scenes[i + 1].from {
            i += 1;
        }
        let sc = &scenes[i];
        let k = clamp01(((t - sc.from) / sc.trans) as f32);
        let cam = make_camera_js(cam_at(&self.track, t), self.focal(), 60.0);
        if i > 0 && GLIDE.contains(&sc.kind.as_str()) && k < 1.0 {
            self.draw_scene(&cam, &scenes[i - 1], t);
        }
        let swap = i > 0 && !GLIDE.contains(&sc.kind.as_str()) && sc.kind != "bottle" && k < 0.5;
        self.draw_scene(&cam, if swap { &scenes[i - 1] } else { sc }, t);
        (i, k)
    }

    pub fn render_frame(&mut self, t: f64) -> Result<&[u8], String> {
        if self.plan.scenes.is_empty() {
            self.fb.clear([255, 255, 255, 255]);
            return Ok(self.fb.as_slice());
        }
        let a = cam_at(&self.track, t);
        let b = cam_at(&self.track, t + 1.0 / self.fps as f64);
        let focal = self.focal();
        let kk = self.kk();
        let move_px = (((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2))
            .sqrt()
            + (b[6] - a[6]).abs() * 0.6)
            * focal
            / a[6].max(1.0)
            + ((b[5] - a[5]).abs() * 0.55 + (b[3] - a[3]).abs() + (b[4] - a[4]).abs())
                * focal
                * 0.6;
        let (idx, k) = self.world(t);
        let sc = self.plan.scenes[idx].clone();
        if move_px > 7.0 * kk && (GLIDE.contains(&sc.kind.as_str()) || k >= 1.0) {
            let samples = (move_px / (3.0 * kk)).clamp(2.0, 9.0).round() as usize;
            for v in self.acc.iter_mut() {
                *v = 0;
            }
            for s in 0..samples {
                self.world(t + (s as f64 / samples as f64) * 0.36 / self.fps as f64);
                for (acc, px) in self.acc.iter_mut().zip(self.fb.data.iter()) {
                    *acc += *px as u16;
                }
            }
            for (px, acc) in self.fb.data.iter_mut().zip(self.acc.iter()) {
                *px = (acc / samples as u16) as u8;
            }
        }
        let (w, h) = (self.fb.width as usize, self.fb.height as usize);
        if idx > 0 && k < 1.0 && sc.kind == "post" {
            let edge = lerp(h as f32 * 1.25, -(h as f32) * 0.25, smoother(k));
            let slant = h as f32 * 0.15;
            let half = h as f32 * 0.055;
            for x in 0..w {
                let mid = edge + slant - 2.0 * slant * x as f32 / w as f32;
                let y0 = (mid - half).floor().max(0.0) as usize;
                let y1 = ((mid + half).ceil() as usize).min(h);
                for y in y0..y1 {
                    let soft = clamp01((half - (y as f32 - mid).abs()) / 6.0);
                    let o = (y * w + x) * 4;
                    for c in 0..3 {
                        self.fb.data[o + c] =
                            (self.fb.data[o + c] as f32 * (1.0 - soft * 0.97)) as u8;
                    }
                }
            }
        }
        if idx > 0 && k < 1.0 && matches!(sc.kind.as_str(), "search" | "paper") {
            let power = smoother(if k < 0.5 { k * 2.0 } else { (1.0 - k) * 2.0 });
            self.copy.copy_from_slice(&self.fb.data);
            let mut r = rng(sc.seed);
            let step = (w / 220).max(3);
            let mut x = 0usize;
            while x < w {
                let jitter = (r() - 0.5) * power * h as f32 * 0.2;
                let stretch = 1.0 + power * (0.6 + r() * 1.4);
                let shift = (if k < 0.5 { -1.0 } else { 1.0 }) * power * h as f32 * 0.4 + jitter;
                for y in 0..h {
                    let from = (((y as f32 - h as f32 / 2.0 - shift) / stretch + h as f32 / 2.0)
                        .round() as i32)
                        .clamp(0, h as i32 - 1) as usize;
                    for i in x..(x + step).min(w) {
                        let o = (y * w + i) * 4;
                        let p = (from * w + i) * 4;
                        let white = power * power * 0.7;
                        for c in 0..3 {
                            self.fb.data[o + c] = (self.copy[p + c] as f32
                                + (255.0 - self.copy[p + c] as f32) * white)
                                as u8;
                        }
                    }
                }
                x += step;
            }
        }
        if sc.kind == "kinetic" {
            let blob = (std::f32::consts::PI * clamp01(((t - sc.from) / 0.7) as f32)).sin();
            if blob > 0.01 {
                for (x, y, rad) in [
                    (800.0, -30.0, 200.0),
                    (690.0, -60.0, 130.0),
                    (-40.0, 610.0, 190.0),
                    (100.0, 645.0, 115.0),
                ] {
                    self.disc(x * w as f32 / 768.0, y * h as f32 / 576.0, rad * kk * blob);
                }
            }
        }
        let end = clamp01(((t - (self.plan.duration - 0.3)) / 0.3) as f32);
        if end > 0.0 {
            self.copy.copy_from_slice(&self.fb.data);
            self.fb.clear([255, 255, 255, 255]);
            let sy = (1.0 - end * end).max(0.02);
            let sx = 1.0 + end * 0.8;
            for y in 0..h {
                let fy = ((y as f32 - h as f32 / 2.0) / sy + h as f32 / 2.0).round() as i32;
                if fy < 0 || fy >= h as i32 {
                    continue;
                }
                for x in 0..w {
                    let fx = (((x as f32 - w as f32 / 2.0) / sx + w as f32 / 2.0).round() as i32)
                        .clamp(0, w as i32 - 1) as usize;
                    let o = (y * w + x) * 4;
                    let p = (fy as usize * w + fx) * 4;
                    self.fb.data[o..o + 3].copy_from_slice(&self.copy[p..p + 3]);
                }
            }
        }
        Ok(self.fb.as_slice())
    }

    fn disc(&mut self, cx: f32, cy: f32, r: f32) {
        let (w, h) = (self.fb.width as i32, self.fb.height as i32);
        let y0 = (cy - r).floor() as i32;
        let y1 = (cy + r + 1.0).ceil() as i32;
        let x0 = (cx - r).floor() as i32;
        let x1 = (cx + r + 1.0).ceil() as i32;
        for y in y0.max(0)..y1.min(h) {
            for x in x0.max(0)..x1.min(w) {
                let a = clamp01(r - ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt());
                if a <= 0.0 {
                    continue;
                }
                let o = (y * w + x) as usize * 4;
                for (c, col) in BLUE.iter().enumerate() {
                    self.fb.data[o + c] = (self.fb.data[o + c] as f32
                        + (*col as f32 - self.fb.data[o + c] as f32) * a)
                        as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::build_words;
    use crate::types::AlignedLine;

    fn words() -> (Vec<Word>, Vec<crate::types::CaptionLine>) {
        let lines = vec![
            AlignedLine {
                text: "hello world".into(),
                chars: (0..11)
                    .map(|i| [i as f64 * 0.1, i as f64 * 0.1 + 0.1])
                    .collect(),
                ..Default::default()
            },
            AlignedLine {
                text: "second line".into(),
                chars: (0..11)
                    .map(|i| [1.5 + i as f64 * 0.1, 1.5 + i as f64 * 0.1 + 0.1])
                    .collect(),
                ..Default::default()
            },
        ];
        let b = build_words(&lines, Some("en"), 0.0, 5.0, 0.0);
        (b.words, b.captions)
    }

    #[test]
    fn arrange_slots_plan_and_name() {
        assert_eq!(slots_for_am(&[]), 1);
        assert!(slots_for_am(&[0.0, 1.0, 2.0, 4.0]) >= 1);
        let (w, caps) = words();
        let p1 = plan_am(&w, &caps, 5.0, 4, 7, "My Song Title!", 960, 720);
        let p2 = plan_am(&w, &caps, 5.0, 4, 7, "My Song Title!", 960, 720);
        assert_eq!(p1.scenes.len(), p2.scenes.len());
        assert!(!p1.scenes.is_empty());
        assert_eq!(p1.name, "mysongtitle");
        // start adegan 0 JS: max(0, min(start, kata0.s - 0.1))
        let first_s = p1.scenes[0].words[0].s;
        assert!((p1.scenes[0].start - first_s.min(first_s - 0.1).max(0.0)).abs() < 1e-9);
    }

    #[test]
    fn renderer_frames_deterministic() {
        let (w, caps) = words();
        let plan = plan_am(&w, &caps, 5.0, 4, 7, "test", 480, 360);
        let img = PreparedImage::new(image::RgbaImage::from_pixel(
            64,
            64,
            image::Rgba([120, 180, 220, 255]),
        ));
        let mut r = AmRenderer::new(plan, vec![img.clone(), img], FontSet, 480, 360, 30).unwrap();
        let f1 = r.render_frame(0.5).unwrap().to_vec();
        let f2 = r.render_frame(0.5).unwrap().to_vec();
        assert_eq!(f1, f2);
        assert_eq!(f1.len(), 480 * 360 * 4);
        // latar putih JS, ada tinta gelap/biru
        assert!(f1.chunks_exact(4).any(|p| p[2] > 150 && p[0] < 120));
        let _ = r.render_frame(2.0).unwrap();
        let _ = r.render_frame(4.5).unwrap();
    }

    #[test]
    fn empty_words_white_no_panic() {
        let plan = plan_am(&[], &[], 2.0, 0, 1, "", 160, 120);
        let mut r = AmRenderer::new(plan, vec![], FontSet, 160, 120, 30).unwrap();
        assert!(r.render_frame(0.5).unwrap().iter().all(|v| *v == 255));
    }
}
