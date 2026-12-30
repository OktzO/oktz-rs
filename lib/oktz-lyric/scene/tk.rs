//! Kinetic typography (`.lyrictk`): satu kata per layar, latar cokelat/krem
//! berbalik pada kata penting. Port setia dari `plugins/maker/lyrictk.js`
//! (planTK/buildCard/drawCard/renderFrame); engine-nya Rust: glyph di-raster
//! ab_glyph+tiny-skia, komposit langsung ke framebuffer.
//!
//! Catatan kesetiaan:
//! - Font JS: TKSans = Arimo bold (wght 700), TKTall = Bebas Neue. Aset repo
//!   `AMSans` adalah Arimo variable yang sama (default wght 400) dan
//!   `MPTall` Bebas Neue yang sama, jadi tidak ada binary baru; bold Arimo
//!   disintesis dengan stroke tipis sewarna (faux-bold) karena ab_glyph
//!   tidak menerapkan variasi font.
//! - Parameter `warp` pada drawCard JS tidak pernah dipakai di badannya
//!   (dead param); yang bekerja hanya warp statis per baris di buildCard,
//!   squeeze, dan blur. Port ini mengikuti perilaku nyatanya, bukan niatnya.

use std::collections::HashSet;

use ab_glyph::{Font, FontVec, OutlineCurve, PxScale, ScaleFont};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::fonts::{TKSANS, TKTALL, cjk_font_bytes, font_bytes};
use crate::raster::Framebuffer;
use crate::types::Word;

pub const THEMES: [([u8; 3], [u8; 3]); 2] = [
    ([72, 42, 3], [233, 220, 187]), // cokelat tua, huruf krem (#e9dcbb)
    ([231, 220, 191], [62, 34, 2]), // krem, huruf cokelat (#3e2202)
];

const STOP: &[&str] = &[
    "the", "a", "an", "of", "to", "you", "i", "and", "me", "my", "in", "on", "is", "it", "be",
    "we", "us", "so", "oh", "di", "ke", "yang", "aku", "kamu", "dan", "itu", "ini", "ku", "mu",
    "nya", "ft", "feat", "official", "lyrics", "video", "audio", "remix", "version",
];

const DISSOLVE: f64 = 0.1;
const TEAR: f64 = 0.065;

fn clamp(v: f64, a: f64, b: f64) -> f64 {
    v.min(b).max(a)
}
fn c01(v: f64) -> f64 {
    clamp(v, 0.0, 1.0)
}
fn smooth(k: f64) -> f64 {
    let k = c01(k);
    k * k * (3.0 - 2.0 * k)
}
fn lerp(a: f64, b: f64, k: f64) -> f64 {
    a + (b - a) * k
}
fn bare(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphabetic() || c.is_numeric() || *c == '\'')
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TkStyle {
    Lower,
    Caps,
    Tall,
}

#[derive(Debug, Clone)]
pub struct TkCard {
    pub text: String,
    pub size_as: String,
    pub s: f64,
    pub end: f64,
    pub style: TkStyle,
    pub theme: usize,
    pub flip: bool,
    pub syllable: bool,
    pub completes: bool,
    pub line_start: bool,
    pub line_end: bool,
    pub punct: bool,
    pub grown: bool,
    pub seed: f64,
}

#[derive(Debug, Clone)]
pub struct TkPlan {
    pub cards: Vec<TkCard>,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub seed: u32,
}

/// Suku kata pertama untuk efek "penggalan" (port firstSyllable JS).
pub fn first_syllable(word: &str) -> Option<String> {
    let w = bare(word);
    let b: Vec<char> = w.chars().collect();
    if b.len() < 5 || !b.iter().all(|c| c.is_ascii_lowercase() || *c == '\'') {
        return None;
    }
    let cut;
    if b.len() >= 6 && w.ends_with("ing") {
        cut = b.len() - 3;
    } else {
        let vowel = |i: usize| "aeiou".contains(b[i]) || (b[i] == 'y' && i > 0);
        let mut i = 0;
        while i < b.len() && !vowel(i) {
            i += 1;
        }
        while i < b.len() && vowel(i) {
            i += 1;
        }
        let mut j = i;
        while j < b.len() && !vowel(j) {
            j += 1;
        }
        if j >= b.len() {
            return None;
        }
        cut = if j - i <= 1 { i } else { i + 1 };
        let cut = if j - i == 1 && b[j] == 'e' && j + 2 < b.len() && !vowel(j + 1) {
            j + 1 // some|where
        } else {
            cut
        };
        return if cut >= 2 && b.len() - cut >= 2 {
            Some(b[..cut].iter().collect())
        } else {
            None
        };
    }
    if cut >= 2 && b.len() - cut >= 2 {
        Some(b[..cut].iter().collect())
    } else {
        None
    }
}

struct ListWord {
    text: String,
    s: f64,
    id: usize,
    dur: f64,
    line_end: bool,
    style: TkStyle,
}

/// Port planTK JS: kata -> kartu layar beserta gaya dan warna latarnya.
pub fn plan_tk(words: &[Word], duration: f64, title: &str) -> Vec<TkCard> {
    let mut list: Vec<ListWord> = words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let next_s = words.get(i + 1).map(|n| n.s).unwrap_or(duration);
            ListWord {
                text: w.text.trim().to_string(),
                s: w.s,
                id: w.line_id,
                dur: (next_s - w.s).clamp(0.0, 3.0),
                line_end: words.get(i + 1).map(|n| n.line_id) != Some(w.line_id),
                style: TkStyle::Lower,
            }
        })
        .collect();
    let hook: HashSet<String> = title
        .to_lowercase()
        .split(|c: char| !(c.is_alphabetic() || c.is_numeric() || c == '\''))
        .filter(|x| x.chars().count() >= 3 && !STOP.contains(x))
        .map(str::to_string)
        .collect();
    for i in 0..list.len() {
        let w = &list[i];
        let mut style = if hook.contains(&bare(&w.text)) {
            TkStyle::Tall
        } else if (w.line_end && w.dur >= 0.45) || w.dur >= 0.9 {
            TkStyle::Caps
        } else {
            TkStyle::Lower
        };
        if style == TkStyle::Caps
            && i > 0
            && list[i - 1].style == TkStyle::Caps
            && !list[i].line_end
        {
            style = TkStyle::Lower;
        }
        list[i].style = style;
    }
    // tiap rentang 8 detik punya minimal satu kata raksasa: yang ditahan paling lama
    let mut from = 0.0;
    while from < duration {
        let span: Vec<usize> = list
            .iter()
            .enumerate()
            .filter(|(_, w)| w.s >= from && w.s < from + 8.0)
            .map(|(i, _)| i)
            .collect();
        if !span.iter().any(|&i| list[i].style == TkStyle::Tall) {
            let best = span
                .iter()
                .copied()
                .filter(|&i| {
                    let w = &list[i];
                    w.dur >= 0.6
                        && bare(&w.text).chars().count() >= 4
                        && !STOP.contains(&bare(&w.text).as_str())
                })
                .fold(None::<usize>, |best, i| match best {
                    Some(b) if list[b].dur >= list[i].dur => Some(b),
                    _ => Some(i),
                });
            if let Some(best) = best {
                list[best].style = TkStyle::Tall;
            }
        }
        from += 8.0;
    }

    let mut cards: Vec<TkCard> = Vec::new();
    for i in 0..list.len() {
        let w = &list[i];
        let prev = if i > 0 { Some(&list[i - 1]) } else { None };
        let line_start = prev.map(|p| p.id != w.id).unwrap_or(true);
        let mut text = if w.style == TkStyle::Lower {
            w.text.to_lowercase()
        } else {
            w.text.to_uppercase()
        };
        // kata sangat pendek disusul kata berikutnya: tampil bertumbuh ("a" lalu "a b")
        let grow = w.style == TkStyle::Lower
            && prev
                .map(|p| {
                    !line_start
                        && p.style == TkStyle::Lower
                        && bare(&p.text).chars().count() <= 1
                        && w.s - p.s < 0.9
                })
                .unwrap_or(false)
            && cards.last().map(|c| !c.grown).unwrap_or(false);
        if grow {
            text = format!("{} {}", prev.unwrap().text.to_lowercase(), text);
        }
        let punct = w
            .text
            .chars()
            .last()
            .map(|c| matches!(c, ',' | '.' | ':' | '!' | '?'))
            .unwrap_or(false);
        let base = TkCard {
            text: text.clone(),
            size_as: text.clone(),
            s: w.s,
            end: duration,
            style: w.style,
            theme: 0,
            flip: false,
            syllable: false,
            completes: false,
            line_start,
            line_end: w.line_end,
            punct,
            grown: grow,
            seed: 0.0,
        };
        let syl = if !grow && w.dur >= if w.style == TkStyle::Lower { 1.0 } else { 0.75 } {
            first_syllable(&w.text)
        } else {
            None
        };
        if let Some(syl) = syl {
            let part = format!(
                "{}-",
                if w.style == TkStyle::Lower {
                    syl
                } else {
                    syl.to_uppercase()
                }
            );
            cards.push(TkCard {
                text: part,
                syllable: true,
                punct: false,
                line_end: false,
                ..base.clone()
            });
            cards.push(TkCard {
                // kata utuh muncul lebih cepat dari JS (0.42/0.3-0.6):
                // penggalan tidak boleh menahan kata penuh terlalu lama
                s: w.s + clamp(w.dur * 0.32, 0.22, 0.45),
                completes: true,
                line_start: false,
                ..base
            });
        } else {
            cards.push(base);
        }
    }

    // warna latar: berbalik pada kata penting, penggalan, dan pergantian frasa
    let mut theme = 0usize;
    let mut since = 0.0f64;
    for i in 0..cards.len() {
        let mut flip = false;
        if i > 0 {
            let (p, c) = (&cards[i - 1], &cards[i]);
            if c.completes {
                flip = c.style != TkStyle::Lower;
            } else if c.syllable || c.style != TkStyle::Lower {
                flip = true;
            } else if p.style != TkStyle::Lower && p.line_end {
                flip = true;
            } else if (c.line_start || (p.punct && p.style == TkStyle::Lower)) && c.s - since >= 1.2
            {
                flip = true;
            }
        }
        if flip {
            theme ^= 1;
            since = cards[i].s;
        }
        cards[i].theme = theme;
        cards[i].flip = flip;
        cards[i].end = cards.get(i + 1).map(|n| n.s).unwrap_or(duration);
        cards[i].seed = (i as f64 * 2.399) % 6.283;
    }
    cards
}

/// Geser kata lebih awal supaya teks sudah terbaca saat suara mulai,
/// adaptif tempo: kata rapat (audio cepat) dapat lead penuh `lead`,
/// kata renggang (tempo lambat) hanya ~sepertiganya — lead besar di
/// tempo lambat justru kelihatan mendahului suara. Tidak lebih dari
/// separuh jarak ke kata sebelumnya supaya kata cepat tidak saling
/// menelan. Koreksi bias timestamp alignment sendiri ditangani
/// snap onset audio sebelum plan ini.
pub fn shift_words_lead(words: &[Word], lead: f64) -> Vec<Word> {
    let mut out = Vec::with_capacity(words.len());
    for (i, w) in words.iter().enumerate() {
        let gap = if i == 0 {
            w.s
        } else {
            (w.s - words[i - 1].s).max(0.0)
        };
        let gap_next = words.get(i + 1).map(|n| n.s - w.s).unwrap_or(1.0);
        let factor = if gap_next <= 0.25 {
            1.0
        } else if gap_next >= 0.7 {
            0.35
        } else {
            1.0 - (gap_next - 0.25) / 0.45 * 0.65
        };
        let shift = (lead * factor).min(gap * 0.5).min(w.s).max(0.0);
        let mut w = w.clone();
        w.s -= shift;
        w.e -= shift;
        out.push(w);
    }
    out
}

/// Lead-in maksimum bawaan TK. Dikalibrasi Fase 1 sesudah koreksi bias
/// alignment +70ms (align::ALIGN_BIAS_S): dengan lead lama 90ms median
/// tk_show ground truth -80ms (tepi jendela -80..-30), dengan 75ms
/// median ~-70ms dan p90 tetap <= +45ms. Faktor tempo membuat kata
/// lambat dapat ~26ms. Env LYRICTK_LEAD_MS tetap menang.
pub const TK_LEAD_DEFAULT_S: f64 = 0.075;

pub fn tk_lead() -> f64 {
    parse_tk_lead(std::env::var("LYRICTK_LEAD_MS").ok().as_deref())
}

/// Env menang atas default terkalibrasi; nilai tidak valid jatuh ke
/// default. Dipisah dari pembacaan env supaya bisa di-test tanpa
/// mutasi env global (test paralel tidak hermetis kalau set_var).
fn parse_tk_lead(v: Option<&str>) -> f64 {
    v.and_then(|v| v.trim().parse::<f64>().ok())
        .map(|ms| (ms / 1000.0).clamp(0.0, 0.4))
        .unwrap_or(TK_LEAD_DEFAULT_S)
}

pub fn make_plan(
    words: &[Word],
    duration: f64,
    title: &str,
    seed: u32,
    width: u32,
    height: u32,
) -> TkPlan {
    make_plan_with_lead(words, duration, title, seed, width, height, tk_lead())
}

/// Sama seperti `make_plan` tapi lead eksplisit, tanpa membaca env.
/// Produksi tetap lewat `make_plan` (env `LYRICTK_LEAD_MS`); ini untuk
/// golden test yang harus hermetis terhadap env panel/CI.
pub fn make_plan_with_lead(
    words: &[Word],
    duration: f64,
    title: &str,
    seed: u32,
    width: u32,
    height: u32,
    lead: f64,
) -> TkPlan {
    let words = shift_words_lead(words, lead);
    TkPlan {
        cards: plan_tk(&words, duration, title),
        duration,
        width,
        height,
        seed,
    }
}

/* ---------- font & metrik (padanan measureText canvas) ---------- */

#[derive(Clone, Copy, PartialEq)]
enum Family {
    Sans,
    Tall,
}

struct Fonts {
    sans: FontVec,
    tall: FontVec,
    fallback: Option<FontVec>,
}

impl Fonts {
    fn load() -> Result<Self, String> {
        let load = |name: &str| {
            let bytes = font_bytes(name).ok_or_else(|| format!("font tidak dikenal: {name}"))?;
            FontVec::try_from_vec(bytes.to_vec()).map_err(|e| format!("parse font {name}: {e}"))
        };
        let fallback = cjk_font_bytes().ok().and_then(|bytes| {
            (0..4).find_map(|idx| FontVec::try_from_vec_and_index(bytes.clone(), idx).ok())
        });
        Ok(Self {
            sans: load(TKSANS)?,
            tall: load(TKTALL)?,
            fallback,
        })
    }

    fn primary(&self, family: Family) -> &FontVec {
        match family {
            Family::Sans => &self.sans,
            Family::Tall => &self.tall,
        }
    }

    /// Font yang benar-benar menggambar `ch` (stack JS jatuh ke Noto CJK).
    fn font_for(&self, family: Family, ch: char) -> &FontVec {
        let p = self.primary(family);
        if p.glyph_id(ch).0 != 0 || ch.is_whitespace() {
            return p;
        }
        match &self.fallback {
            Some(f) if f.glyph_id(ch).0 != 0 => f,
            _ => p,
        }
    }

    fn advance(&self, family: Family, ch: char, size: f64) -> f64 {
        let font = self.font_for(family, ch);
        let adv = font
            .as_scaled(PxScale::from(size as f32))
            .h_advance(font.glyph_id(ch)) as f64;
        // Arimo wght 700 (JS) punya advance lebih lebar ~0.0556em untuk
        // sebagian huruf (HVAR); aset variable default 400 tidak. Tanpa
        // koreksi ini kata lowercase Rust ~8% lebih sempit dari JS.
        // Diukur dari measureText canvas @napi-rs pada font aset yang sama.
        if family == Family::Sans {
            if ch == '\'' {
                return adv + size * 0.0469;
            }
            if "bcdfghijklmnopqstuvwxyz?!:".contains(ch) {
                return adv + size * 0.0556;
            }
        }
        adv
    }

    fn kern(&self, family: Family, a: char, b: char, size: f64) -> f64 {
        let font = self.primary(family);
        let sf = font.as_scaled(PxScale::from(size as f32)).scale_factor();
        font.kern_unscaled(font.glyph_id(a), font.glyph_id(b)) as f64 * sf.horizontal as f64
    }

    /// measureText(text).width pada ukuran `size`.
    fn measure(&self, family: Family, text: &str, size: f64) -> f64 {
        let chars: Vec<char> = text.chars().collect();
        let mut w = 0.0;
        for (i, &ch) in chars.iter().enumerate() {
            w += self.advance(family, ch, size);
            if i + 1 < chars.len() {
                w += self.kern(family, ch, chars[i + 1], size);
            }
        }
        w
    }

    fn text_width(&self, family: Family, text: &str, size: f64, track: f64) -> f64 {
        let n = text.chars().count();
        self.measure(family, text, size) + track * size * n.saturating_sub(1) as f64
    }

    /// actualBoundingBoxAscent pada 100px, dibagi 100.
    fn rise(&self, family: Family, ch: char) -> f64 {
        let font = self.primary(family);
        let gid = font.glyph_id(ch);
        let sf = font.as_scaled(PxScale::from(100.0)).scale_factor();
        match font.outline(gid) {
            Some(outline) => {
                let bounds = outline.px_bounds(sf, ab_glyph::point(0.0, 0.0));
                let ascent = -bounds.min.y as f64;
                if ascent > 0.0 { ascent / 100.0 } else { 0.72 }
            }
            None => 0.72,
        }
    }
}

/* ---------- kartu ter-raster (buildCard + warp statis) ---------- */

struct CardArt {
    /// RGBA premultiplied, sudah di-warp per baris seperti art.warped JS.
    img: Vec<u8>,
    w: u32,
    h: u32,
    x: f64,
    y: f64,
    /// Rentang x tak-transparan per baris (dilatasi 2px untuk bilinear):
    /// blit hanya menyentuh rentang ini, bukan seluruh bbox kartu yang
    /// sebagian besar transparan. Hasil piksel sama, jauh lebih cepat.
    spans: Vec<Option<(u32, u32)>>,
}

fn build_card(fonts: &Fonts, card: &TkCard, width: u32, height: u32) -> CardArt {
    let (w_f, h_f) = (width as f64, height as f64);
    let tall = card.style == TkStyle::Tall;
    let family = if tall { Family::Tall } else { Family::Sans };
    let track = if tall {
        0.012
    } else if card.style == TkStyle::Caps {
        -0.025
    } else {
        -0.04
    };
    let full = &card.size_as;
    let (mut size, squeeze, max_w);
    if tall {
        let cap = h_f * 0.7;
        size = cap / fonts.rise(Family::Tall, 'H');
        let letters: f64 = full
            .chars()
            .map(|ch| {
                if matches!(ch, ',' | '.' | '\'' | '!' | ':' | '-') {
                    0.45
                } else {
                    1.0
                }
            })
            .sum();
        squeeze = clamp(
            letters * 0.34 * cap / fonts.text_width(family, full, size, track),
            0.42,
            1.05,
        );
        max_w = w_f * 0.7;
    } else {
        size = if card.style == TkStyle::Caps {
            h_f * 0.222 / fonts.rise(Family::Sans, 'H')
        } else {
            h_f * 0.226 / fonts.rise(Family::Sans, 'b')
        };
        squeeze = if card.style == TkStyle::Caps {
            0.86
        } else {
            1.0
        };
        max_w = w_f * 0.76;
    }
    // penggalan seukuran kata utuhnya
    size *= (max_w / (fonts.text_width(family, full, size, track) * squeeze).max(1.0)).min(1.0);

    let text_w = fonts.text_width(family, &card.text, size, track) * squeeze;
    let cap = size * fonts.rise(family, 'H');
    let pad = (size * 0.12).ceil();
    let cw = (text_w + pad * 2.0).ceil().max(1.0) as u32;
    let above = (cap * 1.12 + pad).ceil();
    let ch = (above + size * 0.32 + pad).ceil().max(1.0) as u32;

    let ink = THEMES[card.theme].1;
    let mut pix = Pixmap::new(cw, ch).expect("card pixmap");
    let mut paint = Paint::default();
    paint.set_color_rgba8(ink[0], ink[1], ink[2], 255);
    paint.anti_alias = true;
    let chars: Vec<char> = card.text.chars().collect();
    let mut prefix = String::new();
    for (i, &letter) in chars.iter().enumerate() {
        let x_off = fonts.measure(family, &prefix, size) + track * size * i as f64;
        prefix.push(letter);
        if letter.is_whitespace() {
            continue;
        }
        let font = fonts.font_for(family, letter);
        let gid = font.glyph_id(letter);
        if gid.0 == 0 {
            continue; // tidak ada glyph di stack mana pun: lewati, advance tetap jalan
        }
        let Some(outline) = font.outline(gid) else {
            continue;
        };
        let sf = font
            .as_scaled(PxScale::from(size as f32))
            .scale_factor()
            .horizontal as f64;
        let map = |p: ab_glyph::Point| -> (f32, f32) {
            (
                (pad + squeeze * (x_off + p.x as f64 * sf)) as f32,
                (above - p.y as f64 * sf) as f32,
            )
        };
        let mut pb = PathBuilder::new();
        let mut current: Option<(f32, f32)> = None;
        for curve in &outline.curves {
            match curve {
                OutlineCurve::Line(p0, p1) => {
                    let (a, b) = (map(*p0), map(*p1));
                    if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01)
                    {
                        pb.move_to(a.0, a.1);
                    }
                    pb.line_to(b.0, b.1);
                    current = Some(b);
                }
                OutlineCurve::Quad(p0, p1, p2) => {
                    let (a, b, c) = (map(*p0), map(*p1), map(*p2));
                    if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01)
                    {
                        pb.move_to(a.0, a.1);
                    }
                    pb.quad_to(b.0, b.1, c.0, c.1);
                    current = Some(c);
                }
                OutlineCurve::Cubic(p0, p1, p2, p3) => {
                    let (a, b, c, d) = (map(*p0), map(*p1), map(*p2), map(*p3));
                    if current.is_none_or(|(x, y)| (x - a.0).abs() > 0.01 || (y - a.1).abs() > 0.01)
                    {
                        pb.move_to(a.0, a.1);
                    }
                    pb.cubic_to(b.0, b.1, c.0, c.1, d.0, d.1);
                    current = Some(d);
                }
            }
        }
        if let Some(path) = pb.finish() {
            pix.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
            if family == Family::Sans {
                // faux-bold: Arimo wght 700 di JS, aset variable default 400
                let mut stroke = Stroke::default();
                stroke.width = (size * 0.034) as f32;
                pix.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
    }
    let raw = pix.take();

    // warp statis: potongan baris digeser sinus kecil, sekali saja
    let step = ((h_f / 200.0).round() as u32).max(2);
    let still = h_f * 0.0011;
    let mut warped = vec![0u8; raw.len()];
    let row_bytes = cw as usize * 4;
    let mut row = 0u32;
    while row < ch {
        let hh = step.min(ch - row);
        let off = (still * (row as f64 * 0.045 + card.seed * 3.0).sin()).round() as i32;
        for r in row..row + hh {
            let src = &raw[r as usize * row_bytes..(r as usize + 1) * row_bytes];
            let dst_start = r as usize * row_bytes;
            if off >= 0 {
                let off_b = (off as usize * 4).min(row_bytes);
                warped[dst_start + off_b..dst_start + row_bytes]
                    .copy_from_slice(&src[..row_bytes - off_b]);
            } else {
                let off_b = ((-off) as usize * 4).min(row_bytes);
                warped[dst_start..dst_start + row_bytes - off_b].copy_from_slice(&src[off_b..]);
            }
        }
        row += hh;
    }

    let baseline = if tall { (h_f + cap) / 2.0 } else { h_f * 0.622 };
    let spans: Vec<Option<(u32, u32)>> = (0..ch)
        .map(|r| {
            let row = &warped[r as usize * row_bytes..(r as usize + 1) * row_bytes];
            let mut lo: Option<u32> = None;
            let mut hi = 0u32;
            for (i, px) in row.chunks_exact(4).enumerate() {
                if px[3] > 0 {
                    if lo.is_none() {
                        lo = Some(i as u32);
                    }
                    hi = i as u32;
                }
            }
            lo.map(|l| (l.saturating_sub(2), (hi + 2).min(cw - 1)))
        })
        .collect();
    CardArt {
        img: warped,
        w: cw,
        h: ch,
        x: (w_f - cw as f64) / 2.0,
        y: baseline - above,
        spans,
    }
}

/// Komposit art premultiplied ke fb, diskala (sx, sy) di posisi (x, y),
/// alpha global `alpha`, sampling bilinear seperti drawImage canvas.
fn blit(fb: &mut Framebuffer, art: &CardArt, x: f64, y: f64, sx: f64, sy: f64, alpha: f64) {
    if alpha <= 0.0 || sx <= 0.0 || sy <= 0.0 {
        return;
    }
    let dw = art.w as f64 * sx;
    let dh = art.h as f64 * sy;
    let x0 = x.floor().max(0.0) as i32;
    let y0 = y.floor().max(0.0) as i32;
    let x1 = (x + dw).ceil().min(fb.width as f64) as i32;
    let y1 = (y + dh).ceil().min(fb.height as f64) as i32;
    let a = alpha as f32;
    let inv_sx = (1.0 / sx) as f32;
    for dy in y0..y1 {
        let src_y = ((dy as f64 + 0.5 - y) / sy - 0.5).clamp(0.0, art.h as f64 - 1.0);
        let sy0 = src_y.floor() as u32;
        let sy1 = (sy0 + 1).min(art.h - 1);
        let fy = (src_y - sy0 as f64) as f32;
        // hanya rentang x yang mungkin tak-transparan di dua baris sumber
        let span = match (art.spans[sy0 as usize], art.spans[sy1 as usize]) {
            (Some(p), Some(q)) => (p.0.min(q.0), p.1.max(q.1)),
            (Some(p), None) | (None, Some(p)) => p,
            (None, None) => continue,
        };
        let dx_lo = ((x + (span.0 as f64 - 0.5) * sx).floor() as i32).clamp(x0, x1);
        let dx_hi = ((x + (span.1 as f64 + 1.5) * sx).ceil() as i32).clamp(x0, x1);
        let row0 = sy0 as usize * art.w as usize;
        let row1 = sy1 as usize * art.w as usize;
        let mut src_x = ((dx_lo as f64 + 0.5 - x) / sx - 0.5) as f32;
        for dx in dx_lo..dx_hi {
            let cx = src_x.clamp(0.0, art.w as f32 - 1.0);
            src_x += inv_sx;
            let sx0 = cx.floor() as u32;
            let sx1 = (sx0 + 1).min(art.w - 1);
            let fx = cx - sx0 as f32;
            let mut px = [0f32; 4];
            for (row, wy) in [(row0, 1.0 - fy), (row1, fy)] {
                for (xx, wx) in [(sx0, 1.0 - fx), (sx1, fx)] {
                    let o = (row + xx as usize) * 4;
                    let wgt = wx * wy;
                    px[0] += art.img[o] as f32 * wgt;
                    px[1] += art.img[o + 1] as f32 * wgt;
                    px[2] += art.img[o + 2] as f32 * wgt;
                    px[3] += art.img[o + 3] as f32 * wgt;
                }
            }
            let sa = px[3] / 255.0 * a;
            if sa <= 0.0 {
                continue;
            }
            let o = (dy as usize * fb.width as usize + dx as usize) * 4;
            let inv = 1.0 - sa;
            fb.data[o] = (px[0] * a + fb.data[o] as f32 * inv).clamp(0.0, 255.0) as u8;
            fb.data[o + 1] = (px[1] * a + fb.data[o + 1] as f32 * inv).clamp(0.0, 255.0) as u8;
            fb.data[o + 2] = (px[2] * a + fb.data[o + 2] as f32 * inv).clamp(0.0, 255.0) as u8;
            fb.data[o + 3] = 255;
        }
    }
}

fn draw_card(
    fb: &mut Framebuffer,
    art: &CardArt,
    card_s: f64,
    t: f64,
    height: u32,
    alpha: f64,
    blur: f64,
    squeeze: f64,
) {
    if alpha <= 0.01 {
        return;
    }
    let age = clamp(t - card_s, 0.0, 2.5);
    let sy = 1.0 + 0.036 * age;
    let sx = (1.0 - 0.01 * age) * squeeze;
    let x = art.x + art.w as f64 * (1.0 - sx) / 2.0 + age * height as f64 * 0.004;
    let y = art.y - art.h as f64 * (sy - 1.0) / 2.0;
    let sy_px = (art.h as f64 * sy + 0.7) / art.h as f64;
    if blur > 0.5 {
        for (dx, a) in [(-blur, 0.3), (blur, 0.3), (0.0, 0.55)] {
            blit(fb, art, x + dx, y, sx, sy_px, alpha * a);
        }
    } else {
        blit(fb, art, x, y, sx, sy_px, alpha);
    }
}

/* ---------- FX film: vignette, flicker, grain (createFx JS) ---------- */

struct Fx {
    vignette: Vec<[u8; 3]>,
    flicker: Vec<f64>,
    grain: [Vec<u8>; 3], // sudah di-upscale bilinear ke ukuran frame
}

fn rng(seed: &mut u32) -> f64 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    *seed as f64 / 4294967296.0
}

fn create_fx(seed: u32, width: u32, height: u32) -> Fx {
    let (w, h) = (width as f64, height as f64);
    let mut vignette = vec![[0u8; 3]; width as usize * height as usize];
    for y in 0..height {
        for x in 0..width {
            let ux = (x as f64 + 0.5 - w / 2.0) / (w / h);
            let uy = y as f64 + 0.5 - h / 2.0;
            let r = (ux * ux + uy * uy).sqrt();
            let t = clamp((r - h * 0.22) / (h * 0.52), 0.0, 1.0);
            let (a, b, k) = if t < 0.55 {
                ([255.0, 255.0, 255.0], [230.0, 230.0, 228.0], t / 0.55)
            } else {
                (
                    [230.0, 230.0, 228.0],
                    [170.0, 169.0, 164.0],
                    (t - 0.55) / 0.45,
                )
            };
            vignette[y as usize * width as usize + x as usize] = [
                lerp(a[0], b[0], k).round() as u8,
                lerp(a[1], b[1], k).round() as u8,
                lerp(a[2], b[2], k).round() as u8,
            ];
        }
    }
    let mut s = seed;
    let flicker: Vec<f64> = (0..97)
        .map(|_| {
            if rng(&mut s) < 0.55 {
                rng(&mut s) * 0.025
            } else {
                rng(&mut s) * 0.085
            }
        })
        .collect();
    let (gw, gh) = ((width >> 1).max(1), (height >> 1).max(1));
    let grain = std::array::from_fn(|_| {
        let small: Vec<u8> = (0..gw as usize * gh as usize)
            .map(|_| (rng(&mut s) * 255.0).round() as u8)
            .collect();
        // drawImage(grain, 0, 0, W, H) dengan smoothing: bilinear
        let mut full = vec![0u8; width as usize * height as usize];
        for y in 0..height {
            let src_y = ((y as f64 + 0.5) * gh as f64 / h - 0.5).clamp(0.0, gh as f64 - 1.0);
            let y0 = src_y.floor() as u32;
            let y1 = (y0 + 1).min(gh - 1);
            let fy = src_y - y0 as f64;
            for x in 0..width {
                let src_x = ((x as f64 + 0.5) * gw as f64 / w - 0.5).clamp(0.0, gw as f64 - 1.0);
                let x0 = src_x.floor() as u32;
                let x1 = (x0 + 1).min(gw - 1);
                let fx = src_x - x0 as f64;
                let v = |xx: u32, yy: u32| small[yy as usize * gw as usize + xx as usize] as f64;
                let top = lerp(v(x0, y0), v(x1, y0), fx);
                let bot = lerp(v(x0, y1), v(x1, y1), fx);
                full[y as usize * width as usize + x as usize] = lerp(top, bot, fy).round() as u8;
            }
        }
        full
    });
    Fx {
        vignette,
        flicker,
        grain,
    }
}

/* ---------- renderer ---------- */

pub struct TkRenderer {
    plan: TkPlan,
    fonts: Fonts,
    arts: Vec<Option<CardArt>>,
    fx: Fx,
    fade_in: f64,
    fb: Framebuffer,
    evicted_up_to: usize,
}

fn card_at(cards: &[TkCard], t: f64) -> Option<usize> {
    let mut lo: Option<usize> = None;
    let mut hi = cards.len();
    while lo.map(|l| l + 1).unwrap_or(0) < hi {
        let mid = (lo.map(|l| l + 1).unwrap_or(0) + hi) / 2;
        if cards[mid].s <= t {
            lo = Some(mid);
        } else {
            hi = mid;
        }
    }
    lo
}

fn mix_color(a: [u8; 3], b: [u8; 3], k: f64) -> [u8; 3] {
    [
        lerp(a[0] as f64, b[0] as f64, k).round() as u8,
        lerp(a[1] as f64, b[1] as f64, k).round() as u8,
        lerp(a[2] as f64, b[2] as f64, k).round() as u8,
    ]
}

impl TkRenderer {
    pub fn new(plan: TkPlan) -> Result<Self, String> {
        if plan.cards.is_empty() {
            return Err("Tidak ada lirik untuk dirender".into());
        }
        let fonts = Fonts::load()?;
        let fade_in = clamp(
            plan.cards.first().map(|c| c.s).unwrap_or(0.6) * 0.9,
            0.2,
            0.6,
        );
        let fx = create_fx(plan.seed, plan.width, plan.height);
        let arts = (0..plan.cards.len()).map(|_| None).collect();
        let fb = Framebuffer::new(plan.width, plan.height);
        Ok(Self {
            plan,
            fonts,
            arts,
            fx,
            fade_in,
            fb,
            evicted_up_to: 0,
        })
    }

    /// Gambar kartu `i` tanpa clone art per frame: art diambil keluar,
    /// digambar, lalu dikembalikan ke cache.
    fn draw_idx(&mut self, i: usize, t: f64, alpha: f64, blur: f64, squeeze: f64) {
        if self.arts[i].is_none() {
            let art = build_card(
                &self.fonts,
                &self.plan.cards[i],
                self.plan.width,
                self.plan.height,
            );
            self.arts[i] = Some(art);
        }
        let art = self.arts[i].take().unwrap();
        let card_s = self.plan.cards[i].s;
        draw_card(
            &mut self.fb,
            &art,
            card_s,
            t,
            self.plan.height,
            alpha,
            blur,
            squeeze,
        );
        self.arts[i] = Some(art);
    }

    pub fn render_frame(&mut self, t: f64) -> Result<&[u8], String> {
        let (width, height, duration) = (self.plan.width, self.plan.height, self.plan.duration);
        let h = height as f64;
        let i = card_at(&self.plan.cards, t);
        // pasangan kartu yang sedang larut silang (latar berbalik)
        let pair: Option<(usize, usize, f64)> = match i {
            Some(idx) => {
                let now = &self.plan.cards[idx];
                if let Some(next) = self.plan.cards.get(idx + 1) {
                    if next.flip && t >= next.s - DISSOLVE / 2.0 {
                        Some((idx, idx + 1, (t - next.s + DISSOLVE / 2.0) / DISSOLVE))
                    } else if now.flip && idx > 0 && t < now.s + DISSOLVE / 2.0 {
                        Some((idx - 1, idx, (t - now.s + DISSOLVE / 2.0) / DISSOLVE))
                    } else {
                        None
                    }
                } else if now.flip && idx > 0 && t < now.s + DISSOLVE / 2.0 {
                    Some((idx - 1, idx, (t - now.s + DISSOLVE / 2.0) / DISSOLVE))
                } else {
                    None
                }
            }
            // sebelum kartu pertama tidak ada pasangan dissolve
            // (kartu pertama tidak pernah flip)
            None => None,
        };

        if let Some((ai, bi, k)) = pair {
            let e = smooth(k);
            let bg = mix_color(
                THEMES[self.plan.cards[ai].theme].0,
                THEMES[self.plan.cards[bi].theme].0,
                e,
            );
            self.fb.clear([bg[0], bg[1], bg[2], 255]);
            let soft = h * 0.008 * (std::f64::consts::PI * c01(k)).sin();
            self.draw_idx(ai, t, 1.0 - e, soft, 1.0);
            self.draw_idx(bi, t, c01(e * 1.15), soft, 1.0);
        } else {
            let theme = i
                .map(|idx| self.plan.cards[idx].theme)
                .unwrap_or_else(|| self.plan.cards.first().map(|c| c.theme).unwrap_or(0));
            let bg = THEMES[theme].0;
            self.fb.clear([bg[0], bg[1], bg[2], 255]);
            if let Some(idx) = i {
                let (now_s, now_flip) = {
                    let now = &self.plan.cards[idx];
                    (now.s, now.flip)
                };
                let next = self.plan.cards.get(idx + 1);
                let born = c01((t - now_s) / TEAR);
                let dying = match next {
                    Some(n) if !n.flip => c01((t - (n.s - TEAR * 0.8)) / (TEAR * 0.8)),
                    _ => 0.0,
                };
                let (blur, squeeze) = if dying > 0.0 {
                    (h * 0.006 * dying, 1.0 - 0.22 * dying)
                } else if born < 1.0 && !now_flip && idx > 0 {
                    (h * 0.012 * (1.0 - born), 0.9 + 0.1 * born)
                } else {
                    (0.0, 1.0)
                };
                self.draw_idx(idx, t, 1.0, blur, squeeze);
            }
        }
        // art lama dibuang seperti JS (memori tidak menumpuk)
        if let Some(idx) = i {
            let upto = idx.saturating_sub(1);
            for k in self.evicted_up_to..upto {
                self.arts[k] = None;
            }
            self.evicted_up_to = self.evicted_up_to.max(upto);
        }
        let _ = width;

        // kedipan film, bintik, bayangan tepi, lalu fade gelap — satu pass,
        // urutan operasi sama dengan renderFrame JS.
        let tick = (t * 30.0).floor().max(0.0) as usize;
        let flick = self.fx.flicker[tick % self.fx.flicker.len()];
        let grain = &self.fx.grain[tick % 3];
        let dark = (1.0 - smooth(t / self.fade_in)).max(smooth((t - (duration - 0.4)) / 0.38));
        let dark = if dark > 0.003 { dark } else { 0.0 };
        // out = c*A*vig/255 + ((F*0.965 + g*0.035)*vig/255)*(1-dark) + D*dark
        let a_coef = ((1.0 - flick) * 0.965 * (1.0 - dark) / 255.0) as f32;
        let keep = (1.0 - dark) as f32;
        let b_rgb = [
            (20.0 * flick * 0.965 * (1.0 - dark)) as f32,
            (10.0 * flick * 0.965 * (1.0 - dark)) as f32,
            0.0,
        ];
        let d_rgb = [(3.0 * dark) as f32, dark as f32, 0.0];
        for ((px, vig), &g8) in self
            .fb
            .data
            .chunks_exact_mut(4)
            .zip(self.fx.vignette.iter())
            .zip(grain.iter())
        {
            let g = g8 as f32 * (0.035 * keep);
            px[0] = (vig[0] as f32 * (px[0] as f32 * a_coef + (b_rgb[0] + g) / 255.0) + d_rgb[0])
                .clamp(0.0, 255.0) as u8;
            px[1] = (vig[1] as f32 * (px[1] as f32 * a_coef + (b_rgb[1] + g) / 255.0) + d_rgb[1])
                .clamp(0.0, 255.0) as u8;
            px[2] = (vig[2] as f32 * (px[2] as f32 * a_coef + g / 255.0)).clamp(0.0, 255.0) as u8;
            px[3] = 255;
        }
        Ok(self.fb.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, s: f64, line: usize) -> Word {
        Word {
            text: text.into(),
            s,
            e: s + 0.3,
            line_id: line,
            from: 0,
            to: 0,
        }
    }

    #[test]
    fn syllable_cases() {
        assert_eq!(first_syllable("somewhere").as_deref(), Some("some"));
        assert_eq!(first_syllable("falling").as_deref(), Some("fall"));
        assert_eq!(first_syllable("hello").as_deref(), Some("hel"));
        assert_eq!(first_syllable("a"), None);
        assert_eq!(first_syllable("sky"), None);
        assert_eq!(first_syllable("日本語abc"), None);
    }

    #[test]
    fn plan_styles_hook_caps_lower_and_giant() {
        // hook dari judul -> tall; kata ditahan lama di akhir baris -> caps;
        // kata cepat -> lower; rentang 8 detik tanpa tall -> yang terlama jadi tall
        let words = vec![
            word("midnight", 0.0, 0),
            word("we", 0.4, 0),
            word("run", 0.7, 0),
            word("forever,", 1.2, 0),
            word("hold", 10.0, 1),
            word("on", 10.3, 1),
            word("tightly", 10.6, 1),
        ];
        let cards = plan_tk(&words, 12.0, "Midnight Run");
        assert_eq!(cards[0].style, TkStyle::Tall);
        assert_eq!(cards[0].text, "MIDNIGHT");
        // "run" juga hook
        assert!(
            cards
                .iter()
                .any(|c| c.text == "RUN" && c.style == TkStyle::Tall)
        );
        assert!(
            cards
                .iter()
                .any(|c| c.text == "we" && c.style == TkStyle::Lower)
        );
        // forever, ditahan sampai 10.0 (dur cap 3) -> caps + penggalan for-/FOREVER,
        assert!(cards.iter().any(|c| c.syllable && c.text == "FORE-"));
        assert!(cards.iter().any(|c| c.completes && c.text == "FOREVER,"));
        // rentang 8-12: tightly ditahan 1.4 -> raksasa
        assert!(
            cards
                .iter()
                .any(|c| c.text == "TIGHTLY" && c.style == TkStyle::Tall)
        );
    }

    #[test]
    fn plan_grow_short_word_and_flip_rules() {
        let words = vec![
            word("i", 0.0, 0),
            word("know", 0.3, 0),
            word("you", 0.6, 0),
            word("stay", 1.0, 1),
        ];
        let cards = plan_tk(&words, 3.0, "Judul Lain");
        assert_eq!(cards[0].text, "i");
        assert_eq!(cards[1].text, "i know");
        assert!(cards[1].grown);
        // kartu pertama tidak flip, tema 0
        assert!(!cards[0].flip && cards[0].theme == 0);
        // stay: ditahan 2 detik dan satu-satunya kandidat raksasa 8 detik -> tall, flip
        let stay = cards.iter().find(|c| c.text.contains("STAY")).unwrap();
        assert_eq!(stay.style, TkStyle::Tall);
        assert!(stay.flip);
    }

    #[test]
    fn giant_tie_break_picks_first_like_js() {
        // dua kata sama-sama ditahan 1 detik dalam rentang 8 detik yang
        // sama, tanpa hook: yang pertama jadi raksasa (sort stabil JS)
        let words = vec![
            word("alpha", 0.0, 0),
            word("bravo", 1.0, 0),
            word("charlie", 2.0, 0),
        ];
        let cards = plan_tk(&words, 3.0, "Judul Lain");
        let tall: Vec<&str> = cards
            .iter()
            .filter(|c| c.style == TkStyle::Tall)
            .map(|c| c.text.as_str())
            .collect();
        assert!(
            tall.contains(&"ALPHA") && !tall.iter().any(|t| t.contains("BRAVO")),
            "{tall:?}"
        );
    }

    #[test]
    fn lead_shift_adaptive_for_fast_words() {
        let words = vec![
            word("satu", 1.0, 0),
            word("dua", 2.0, 0),
            word("tiga", 2.2, 0),
            word("empat", 2.35, 0),
        ];
        let shifted = shift_words_lead(&words, 0.09);
        let starts: Vec<f64> = shifted
            .iter()
            .map(|w| (w.s * 1000.0).round() / 1000.0)
            .collect();
        // tempo lambat (gap_next >= 0.7): lead kecil 90*0.35 = 31.5ms
        // kata rapat (gap_next <= 0.25): lead penuh 90ms
        assert_eq!(starts, vec![0.969, 1.91, 2.11, 2.319]);
        assert!(shifted.windows(2).all(|p| p[1].s > p[0].s));
        // kata di t=0 tidak digeser ke negatif
        let at_zero = shift_words_lead(&[word("awal", 0.0, 0)], 0.09);
        assert_eq!(at_zero[0].s, 0.0);
    }

    #[test]
    fn tk_lead_default_75ms_env_wins() {
        // Default Fase 1 terkunci 75ms; env panel tetap menang dan
        // tetap di-clamp 0..400ms; env rusak jatuh ke default.
        assert_eq!(TK_LEAD_DEFAULT_S, 0.075);
        assert_eq!(parse_tk_lead(None), 0.075);
        assert_eq!(parse_tk_lead(Some("120")), 0.12);
        assert_eq!(parse_tk_lead(Some(" 90 ")), 0.09);
        assert_eq!(parse_tk_lead(Some("9999")), 0.4);
        assert_eq!(parse_tk_lead(Some("-5")), 0.0);
        assert_eq!(parse_tk_lead(Some("abc")), 0.075);
    }

    #[test]
    fn renderer_deterministic_and_theme_colors() {
        let words = vec![word("hello", 0.0, 0), word("world", 1.0, 0)];
        let plan = make_plan(&words, 2.0, "Hello", 7, 320, 180);
        let mut r = TkRenderer::new(plan).unwrap();
        // t=0.2: kartu penggalan HEL- tema 0; t=0.5 kartu utuh HELLO
        // (completes, gaya tall) membalik latar ke tema 1 krem
        let f1 = r.render_frame(0.2).unwrap().to_vec();
        let f2 = r.render_frame(0.2).unwrap().to_vec();
        assert_eq!(f1, f2);
        assert_eq!(f1.len(), 320 * 180 * 4);
        // sudut frame pada t=0.2: tema 0 cokelat —
        // piksel sudut harus cokelat gelap, bukan krem
        let corner = &f1[0..3];
        assert!(corner[0] > corner[2] && corner[0] < 90, "{corner:?}");
        // ada piksel krem terang (huruf) di frame
        let cream = f1
            .chunks_exact(4)
            .filter(|p| p[0] > 180 && p[1] > 160 && p[2] > 120)
            .count();
        assert!(cream > 50, "cream pixels {cream}");
        let f3 = r.render_frame(0.5).unwrap().to_vec();
        let corner3 = &f3[0..3];
        assert!(corner3[0] > 120 && corner3[0] > corner3[2], "{corner3:?}");
        for t in [0.0, 0.99, 1.0, 1.05, 1.9] {
            let _ = r.render_frame(t).unwrap();
        }
    }

    #[test]
    fn empty_plan_errors() {
        let plan = make_plan(&[], 2.0, "x", 1, 160, 90);
        assert!(TkRenderer::new(plan).is_err());
    }
}
