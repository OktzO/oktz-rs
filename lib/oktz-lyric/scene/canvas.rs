//! Kanvas 2D ala @napi-rs/canvas JS: bentuk, gradasi, bayangan blur,
//! teks dari mask glyph, gambar cover, clip, transform save/restore.
//! Penyimpanan premultiplied (tiny-skia Pixmap), sama seperti texture() JS.

use image::RgbaImage;
use tiny_skia::{
    Color, FillRule, GradientStop, IntSize, LineCap, LineJoin, LinearGradient, Mask, Paint, Path,
    PathBuilder, Pixmap, PixmapPaint, Point, RadialGradient, Rect, SpreadMode, Stroke, Transform,
};

use crate::glyph::GlyphCache;
use crate::raster::{Framebuffer, Texture, texture_from_premultiplied};

/// Warna [r,g,b 0..255, a 0..1] seperti rgba() JS.
pub type Rgba = [f32; 4];

pub fn rgb(c: [u8; 3]) -> Rgba {
    [c[0] as f32, c[1] as f32, c[2] as f32, 1.0]
}
pub fn rgba(c: [u8; 3], a: f32) -> Rgba {
    [c[0] as f32, c[1] as f32, c[2] as f32, a]
}
pub fn mix(a: [u8; 3], b: [u8; 3], k: f32) -> [u8; 3] {
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * k) as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * k) as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * k) as u8,
    ]
}
pub fn mixf(a: Rgba, b: Rgba, k: f32) -> Rgba {
    [
        a[0] + (b[0] - a[0]) * k,
        a[1] + (b[1] - a[1]) * k,
        a[2] + (b[2] - a[2]) * k,
        a[3] + (b[3] - a[3]) * k,
    ]
}
fn ts_color(c: Rgba) -> Color {
    Color::from_rgba(
        (c[0] / 255.0).clamp(0.0, 1.0),
        (c[1] / 255.0).clamp(0.0, 1.0),
        (c[2] / 255.0).clamp(0.0, 1.0),
        c[3].clamp(0.0, 1.0),
    )
    .unwrap_or(Color::TRANSPARENT)
}

#[derive(Clone)]
pub enum Fill {
    Color(Rgba),
    Linear {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        stops: Vec<(f32, Rgba)>,
    },
    Radial {
        cx: f32,
        cy: f32,
        r0: f32,
        r1: f32,
        stops: Vec<(f32, Rgba)>,
    },
}

impl Fill {
    fn paint(&self, alpha: f32) -> Paint<'static> {
        let mut p = Paint::default();
        p.anti_alias = true;
        match self {
            Fill::Color(c) => {
                let mut c = *c;
                c[3] *= alpha;
                p.set_color(ts_color(c));
            }
            Fill::Linear {
                x0,
                y0,
                x1,
                y1,
                stops,
            } => {
                let stops: Vec<GradientStop> = stops
                    .iter()
                    .map(|(pos, c)| {
                        let mut c = *c;
                        c[3] *= alpha;
                        GradientStop::new(*pos, ts_color(c))
                    })
                    .collect();
                if let Some(sh) = LinearGradient::new(
                    Point::from_xy(*x0, *y0),
                    Point::from_xy(*x1, *y1),
                    stops,
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    p.shader = sh;
                }
            }
            Fill::Radial {
                cx,
                cy,
                r0,
                r1,
                stops,
            } => {
                let stops: Vec<GradientStop> = stops
                    .iter()
                    .map(|(pos, c)| {
                        let mut c = *c;
                        c[3] *= alpha;
                        GradientStop::new(*pos, ts_color(c))
                    })
                    .collect();
                if let Some(sh) = RadialGradient::new(
                    Point::from_xy(*cx, *cy),
                    *r0,
                    Point::from_xy(*cx, *cy),
                    *r1,
                    stops,
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    p.shader = sh;
                }
            }
        }
        p
    }
}

struct State {
    transform: Transform,
    alpha: f32,
    clip: Option<Mask>,
    lighter: bool,
}

pub struct Canvas {
    pix: Pixmap,
    transform: Transform,
    alpha: f32,
    clip: Option<Mask>,
    stack: Vec<State>,
    /// globalCompositeOperation "lighter" JS: aditif, dipakai tear lirikvid.
    lighter: bool,
}

pub fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn circle_path(cx: f32, cy: f32, r: f32) -> Option<Path> {
    PathBuilder::from_circle(cx, cy, r)
}

pub fn polygon_path(points: &[(f32, f32)]) -> Option<Path> {
    if points.len() < 2 {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(points[0].0, points[0].1);
    for p in &points[1..] {
        pb.line_to(p.0, p.1);
    }
    pb.close();
    pb.finish()
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            pix: Pixmap::new(w.max(1), h.max(1)).expect("pixmap"),
            transform: Transform::identity(),
            alpha: 1.0,
            clip: None,
            stack: Vec::new(),
            lighter: false,
        }
    }
    pub fn width(&self) -> u32 {
        self.pix.width()
    }
    pub fn height(&self) -> u32 {
        self.pix.height()
    }
    pub fn data(&self) -> &[u8] {
        self.pix.data()
    }
    pub fn data_mut(&mut self) -> &mut [u8] {
        self.pix.data_mut()
    }
    pub fn set_lighter(&mut self, on: bool) {
        self.lighter = on;
    }
    /// clearRect seluruh kanvas + reset transform/alpha/clip (layer lyricam).
    pub fn clear(&mut self) {
        for v in self.pix.data_mut().iter_mut() {
            *v = 0;
        }
        self.transform = Transform::identity();
        self.alpha = 1.0;
        self.clip = None;
        self.stack.clear();
        self.lighter = false;
    }
    /// setTransform(K,0,0,K,tx,ty) JS.
    pub fn set_transform_ks(&mut self, k: f32, tx: f32, ty: f32) {
        self.transform = Transform::from_translate(tx, ty).pre_concat(Transform::from_scale(k, k));
    }
    pub fn stroke_polyline(&mut self, points: &[(f32, f32)], width: f32, color: Rgba, close: bool) {
        if points.len() < 2 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(points[0].0, points[0].1);
        for p in &points[1..] {
            pb.line_to(p.0, p.1);
        }
        if close {
            pb.close();
        }
        if let Some(path) = pb.finish() {
            self.stroke_path(&path, width, color, LineCap::Round);
        }
    }
    pub fn save(&mut self) {
        self.stack.push(State {
            transform: self.transform,
            alpha: self.alpha,
            clip: self.clip.clone(),
            lighter: self.lighter,
        });
    }
    pub fn restore(&mut self) {
        if let Some(s) = self.stack.pop() {
            self.transform = s.transform;
            self.alpha = s.alpha;
            self.clip = s.clip;
            self.lighter = s.lighter;
        }
    }
    pub fn translate(&mut self, x: f32, y: f32) {
        self.transform = self.transform.pre_concat(Transform::from_translate(x, y));
    }
    pub fn rotate(&mut self, rad: f32) {
        self.transform = self
            .transform
            .pre_concat(Transform::from_rotate(rad.to_degrees()));
    }
    pub fn scale(&mut self, sx: f32, sy: f32) {
        self.transform = self.transform.pre_concat(Transform::from_scale(sx, sy));
    }
    pub fn set_alpha(&mut self, a: f32) {
        self.alpha = a.clamp(0.0, 1.0);
    }
    pub fn alpha(&self) -> f32 {
        self.alpha
    }

    fn clip_mask(&mut self, path: &Path) {
        let size = IntSize::from_wh(self.pix.width(), self.pix.height()).expect("size");
        let mut mask = Mask::new(size.width(), size.height()).expect("mask");
        mask.fill_path(path, FillRule::Winding, true, self.transform);
        if let Some(old) = &self.clip {
            // intersect: min per piksel
            let old_data = old.data().to_vec();
            for (i, v) in mask.data_mut().iter_mut().enumerate() {
                *v = (*v).min(old_data[i]);
            }
        }
        self.clip = Some(mask);
    }
    pub fn clip_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if let Some(rect) = Rect::from_xywh(x, y, w, h) {
            let path = PathBuilder::from_rect(rect);
            self.clip_mask(&path);
        }
    }
    pub fn clip_round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        if let Some(p) = round_rect_path(x, y, w, h, r) {
            self.clip_mask(&p);
        }
    }
    pub fn clip_circle(&mut self, cx: f32, cy: f32, r: f32) {
        if let Some(p) = circle_path(cx, cy, r) {
            self.clip_mask(&p);
        }
    }
    pub fn clip_path(&mut self, path: &Path) {
        self.clip_mask(path);
    }

    /// stroke_path dengan lineJoin miter + lineCap butt (default canvas JS).
    pub fn stroke_path_miter(&mut self, path: &Path, width: f32, color: Rgba) {
        let mut c = color;
        c[3] *= self.alpha;
        let mut paint = Paint::default();
        paint.anti_alias = true;
        paint.set_color(ts_color(c));
        let stroke = Stroke {
            width,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            ..Stroke::default()
        };
        self.pix
            .stroke_path(path, &paint, &stroke, self.transform, self.clip.as_ref());
    }
    pub fn fill_path(&mut self, path: &Path, fill: &Fill) {
        let paint = fill.paint(self.alpha);
        self.pix.fill_path(
            path,
            &paint,
            FillRule::Winding,
            self.transform,
            self.clip.as_ref(),
        );
    }
    pub fn stroke_path(&mut self, path: &Path, width: f32, color: Rgba, cap: LineCap) {
        let mut c = color;
        c[3] *= self.alpha;
        let mut paint = Paint::default();
        paint.anti_alias = true;
        paint.set_color(ts_color(c));
        let stroke = Stroke {
            width,
            line_cap: cap,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        self.pix
            .stroke_path(path, &paint, &stroke, self.transform, self.clip.as_ref());
    }
    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, fill: &Fill) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if let Some(rect) = Rect::from_xywh(x, y, w, h) {
            let path = PathBuilder::from_rect(rect);
            self.fill_path(&path, fill);
        }
    }
    pub fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32, width: f32, color: Rgba) {
        if let Some(rect) = Rect::from_xywh(x, y, w, h) {
            let path = PathBuilder::from_rect(rect);
            self.stroke_path(&path, width, color, LineCap::Butt);
        }
    }
    pub fn fill_round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, fill: &Fill) {
        if let Some(p) = round_rect_path(x, y, w, h, r) {
            self.fill_path(&p, fill);
        }
    }
    pub fn stroke_round_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        width: f32,
        color: Rgba,
    ) {
        if let Some(p) = round_rect_path(x, y, w, h, r) {
            self.stroke_path(&p, width, color, LineCap::Butt);
        }
    }
    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, fill: &Fill) {
        if r <= 0.0 {
            return;
        }
        if let Some(p) = circle_path(cx, cy, r) {
            self.fill_path(&p, fill);
        }
    }
    pub fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, width: f32, color: Rgba) {
        if let Some(p) = circle_path(cx, cy, r) {
            self.stroke_path(&p, width, color, LineCap::Butt);
        }
    }
    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: Rgba) {
        let mut pb = PathBuilder::new();
        pb.move_to(x1, y1);
        pb.line_to(x2, y2);
        if let Some(p) = pb.finish() {
            self.stroke_path(&p, width, color, LineCap::Round);
        }
    }

    /// Bayangan: gambar siluet ke kanvas sementara, blur alpha, tint,
    /// tempel di offset (dx,dy). Pemanggil menggambar bentuk aslinya sesudah.
    pub fn shadow(&mut self, color: Rgba, blur: f32, dx: f32, dy: f32, draw: impl Fn(&mut Canvas)) {
        let mut tmp = Canvas::new(self.pix.width(), self.pix.height());
        tmp.transform = self.transform;
        tmp.alpha = 1.0;
        tmp.clip = self.clip.clone();
        draw(&mut tmp);
        let (w, h) = (tmp.pix.width() as usize, tmp.pix.height() as usize);
        let mut alpha: Vec<f32> = tmp
            .pix
            .data()
            .chunks_exact(4)
            .map(|p| p[3] as f32 / 255.0)
            .collect();
        blur_alpha(&mut alpha, w, h, blur);
        let a_mul = color[3] * self.alpha;
        let (cr, cg, cb) = (color[0], color[1], color[2]);
        let clip_data: Option<Vec<u8>> = self.clip.as_ref().map(|m| m.data().to_vec());
        let data = self.pix.data_mut();
        for y in 0..h {
            for x in 0..w {
                let sx = x as i32 - dx.round() as i32;
                let sy = y as i32 - dy.round() as i32;
                if sx < 0 || sy < 0 || sx >= w as i32 || sy >= h as i32 {
                    continue;
                }
                let mut a = alpha[sy as usize * w + sx as usize] * a_mul;
                if let Some(cd) = &clip_data {
                    a *= cd[y * w + x] as f32 / 255.0;
                }
                if a <= 0.003 {
                    continue;
                }
                let o = (y * w + x) * 4;
                let keep = 1.0 - a;
                data[o] = (data[o] as f32 * keep + cr * a).clamp(0.0, 255.0) as u8;
                data[o + 1] = (data[o + 1] as f32 * keep + cg * a).clamp(0.0, 255.0) as u8;
                data[o + 2] = (data[o + 2] as f32 * keep + cb * a).clamp(0.0, 255.0) as u8;
                data[o + 3] = (data[o + 3] as f32 * keep + 255.0 * a).clamp(0.0, 255.0) as u8;
            }
        }
    }

    /// Tempel gambar (stretch) ke rect dengan transform+clip+alpha kini.
    pub fn draw_image_rect(&mut self, img: &RgbaImage, x: f32, y: f32, w: f32, h: f32) {
        let Some(src) = image_to_pixmap(img) else {
            return;
        };
        self.draw_pixmap_rect(src.as_ref(), img.width(), img.height(), x, y, w, h);
    }

    fn draw_pixmap_rect(
        &mut self,
        src: tiny_skia::PixmapRef,
        iw: u32,
        ih: u32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) {
        let t = self
            .transform
            .pre_concat(Transform::from_translate(x, y))
            .pre_concat(Transform::from_scale(
                w / iw.max(1) as f32,
                h / ih.max(1) as f32,
            ));
        let paint = PixmapPaint {
            opacity: self.alpha,
            ..PixmapPaint::default()
        };
        self.pix
            .draw_pixmap(0, 0, src, &paint, t, self.clip.as_ref());
    }

    /// draw_image_cover dengan pixmap premultiplied ter-cache di
    /// PreparedImage: tanpa clone+premultiply gambar utuh per frame.
    pub fn draw_image_cover_prepared(
        &mut self,
        img: &crate::images::PreparedImage,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) {
        let iw = img.image.width();
        let ih = img.image.height();
        let s = (w / iw as f32).max(h / ih as f32);
        let sw = w / s;
        let sh = h / s;
        let sx = (iw as f32 - sw) / 2.0;
        let sy = (ih as f32 - sh) / 2.0;
        let pix = img.pixmap.get_or_init(|| image_to_pixmap(&img.image));
        let Some(pix) = pix else { return };
        self.save();
        // Tujuan menutupi seluruh kanvas: clip mask 1280x720 per frame
        // mubazir, batas pixmap sudah memotongnya.
        if !(x <= 0.0
            && y <= 0.0
            && x + w >= self.pix.width() as f32
            && y + h >= self.pix.height() as f32)
        {
            self.clip_rect(x, y, w, h);
        }
        self.draw_pixmap_rect(
            pix.as_ref(),
            iw,
            ih,
            x - sx * s,
            y - sy * s,
            iw as f32 * s,
            ih as f32 * s,
        );
        self.restore();
    }

    /// cover() JS: skala max, potong tengah.
    pub fn draw_image_cover(&mut self, img: &RgbaImage, x: f32, y: f32, w: f32, h: f32) {
        let s = (w / img.width() as f32).max(h / img.height() as f32);
        let sw = w / s;
        let sh = h / s;
        let sx = (img.width() as f32 - sw) / 2.0;
        let sy = (img.height() as f32 - sh) / 2.0;
        self.save();
        self.clip_rect(x, y, w, h);
        self.draw_image_rect(
            img,
            x - sx * s,
            y - sy * s,
            img.width() as f32 * s,
            img.height() as f32 * s,
        );
        self.restore();
    }

    /// drawImage sumber sub-rect ke tujuan (untuk sprite/strip).
    pub fn draw_image_sub(
        &mut self,
        img: &RgbaImage,
        sx: f32,
        sy: f32,
        sw: f32,
        sh: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) {
        self.save();
        self.clip_rect(x, y, w, h);
        let kx = w / sw;
        let ky = h / sh;
        self.draw_image_rect(
            img,
            x - sx * kx,
            y - sy * ky,
            img.width() as f32 * kx,
            img.height() as f32 * ky,
        );
        self.restore();
    }

    /// drawImage(canvasLain, x, y) JS untuk layer shade/label lirikvid.
    pub fn draw_canvas(&mut self, other: &Canvas, x: f32, y: f32) {
        self.draw_canvas_rect(
            other,
            x,
            y,
            other.pix.width() as f32,
            other.pix.height() as f32,
        );
    }
    pub fn draw_canvas_rect(&mut self, other: &Canvas, x: f32, y: f32, w: f32, h: f32) {
        self.draw_pixmap_rect(
            other.pix.as_ref(),
            other.pix.width(),
            other.pix.height(),
            x,
            y,
            w,
            h,
        );
    }

    /// drawImage(canvasLain,0,0) ukuran sama: komposit premul manual.
    /// tiny-skia draw_pixmap bilinear full-frame ~50ms/frame di opt-z;
    /// loop ini di oktz-lyric opt-3 dan melewati piksel transparan
    /// (label/shade mayoritas transparan). Hasil source-over yang sama,
    /// pembulatan bisa beda +-1 dari tiny-skia.
    pub fn composite_over(&mut self, other: &Canvas) {
        if other.pix.width() != self.pix.width() || other.pix.height() != self.pix.height() {
            self.draw_canvas(other, 0.0, 0.0);
            return;
        }
        let src = other.pix.data();
        let dst = self.pix.data_mut();
        for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            let a = s[3] as u32;
            if a == 0 {
                continue;
            }
            if a == 255 {
                d.copy_from_slice(s);
                continue;
            }
            let keep = 255 - a;
            d[0] = (s[0] as u32 + d[0] as u32 * keep / 255) as u8;
            d[1] = (s[1] as u32 + d[1] as u32 * keep / 255) as u8;
            d[2] = (s[2] as u32 + d[2] as u32 * keep / 255) as u8;
            d[3] = (a + d[3] as u32 * keep / 255) as u8;
        }
    }

    pub fn measure(
        &self,
        cache: &mut GlyphCache,
        font: &str,
        px: f32,
        text: &str,
        tracking: f32,
    ) -> f32 {
        let mut w = 0.0f32;
        let mut n = 0usize;
        for ch in text.chars() {
            w += cache.adv(font, ch, px).unwrap_or(px * 0.5);
            n += 1;
        }
        if n > 1 {
            w += tracking * (n - 1) as f32;
        }
        w
    }

    /// fillText/strokeText: baseline alphabetic di (x,y) sebelum align.
    /// align: 0 kiri, 0.5 tengah, 1 kanan. paint: warna atau gradasi vertikal
    /// (stops, y0, y1 dalam koordinat teks). stroke: lebar garis bila Some.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        cache: &mut GlyphCache,
        font: &str,
        px: f32,
        text: &str,
        x: f32,
        y: f32,
        align: f32,
        tracking: f32,
        fill: &Fill,
        stroke: Option<f32>,
    ) {
        let total = self.measure(cache, font, px, text, tracking);
        let mut pen = x - total * align;
        for ch in text.chars() {
            let Ok(m) = cache.mask(font, ch, px, 2.0, stroke) else {
                pen += px * 0.5 + tracking;
                continue;
            };
            if ch != ' ' {
                let gx = pen - m.left - m.pad;
                let gy = y - m.asc - m.pad;
                self.blit_mask(&m.alpha, m.w, m.h, gx, gy, fill, y);
            }
            pen += m.adv + tracking;
        }
    }

    /// Tempel mask alpha berwarna (fill warna/gradasi vertikal relatif baseline_y).
    pub fn blit_mask(
        &mut self,
        alpha: &[u8],
        mw: u32,
        mh: u32,
        x: f32,
        y: f32,
        fill: &Fill,
        baseline_y: f32,
    ) {
        let inv = match self.transform.invert() {
            Some(t) => t,
            None => return,
        };
        // bbox tujuan dari 4 sudut mask
        let corners = [
            (x, y),
            (x + mw as f32, y),
            (x + mw as f32, y + mh as f32),
            (x, y + mh as f32),
        ];
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (cx, cy) in corners {
            let mut p = Point::from_xy(cx, cy);
            self.transform.map_point(&mut p);
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        let (w, h) = (self.pix.width() as i32, self.pix.height() as i32);
        let bx0 = (x0.floor() as i32).clamp(0, w);
        let by0 = (y0.floor() as i32).clamp(0, h);
        let bx1 = (x1.ceil() as i32).clamp(0, w);
        let by1 = (y1.ceil() as i32).clamp(0, h);
        let clip_data: Option<Vec<u8>> = self.clip.as_ref().map(|m| m.data().to_vec());
        let a_mul = self.alpha;
        let lighter = self.lighter;
        let data = self.pix.data_mut();
        for dy in by0..by1 {
            for dx in bx0..bx1 {
                let mut p = Point::from_xy(dx as f32 + 0.5, dy as f32 + 0.5);
                inv.map_point(&mut p);
                let u = p.x - x;
                let v = p.y - y;
                if u < 0.0 || v < 0.0 || u >= mw as f32 || v >= mh as f32 {
                    continue;
                }
                // bilinear mask
                let fx = u - 0.5;
                let fy = v - 0.5;
                let ix = fx.floor() as i32;
                let iy = fy.floor() as i32;
                let tx = fx - ix as f32;
                let ty = fy - iy as f32;
                let sample = |sx: i32, sy: i32| -> f32 {
                    if sx < 0 || sy < 0 || sx >= mw as i32 || sy >= mh as i32 {
                        0.0
                    } else {
                        alpha[sy as usize * mw as usize + sx as usize] as f32
                    }
                };
                let a8 = sample(ix, iy) * (1.0 - tx) * (1.0 - ty)
                    + sample(ix + 1, iy) * tx * (1.0 - ty)
                    + sample(ix, iy + 1) * (1.0 - tx) * ty
                    + sample(ix + 1, iy + 1) * tx * ty;
                if a8 < 1.0 {
                    continue;
                }
                let col = fill_color_at(fill, p.x, p.y, baseline_y);
                let mut a = a8 / 255.0 * col[3] * a_mul;
                if let Some(cd) = &clip_data {
                    a *= cd[dy as usize * w as usize + dx as usize] as f32 / 255.0;
                }
                if a <= 0.003 {
                    continue;
                }
                let o = (dy as usize * w as usize + dx as usize) * 4;
                if lighter {
                    // "lighter": dst premul + src premul, dijepit 255.
                    data[o] = (data[o] as f32 + col[0] * a).clamp(0.0, 255.0) as u8;
                    data[o + 1] = (data[o + 1] as f32 + col[1] * a).clamp(0.0, 255.0) as u8;
                    data[o + 2] = (data[o + 2] as f32 + col[2] * a).clamp(0.0, 255.0) as u8;
                    data[o + 3] = (data[o + 3] as f32 + 255.0 * a).clamp(0.0, 255.0) as u8;
                } else {
                    let keep = 1.0 - a;
                    data[o] = (data[o] as f32 * keep + col[0] * a).clamp(0.0, 255.0) as u8;
                    data[o + 1] = (data[o + 1] as f32 * keep + col[1] * a).clamp(0.0, 255.0) as u8;
                    data[o + 2] = (data[o + 2] as f32 * keep + col[2] * a).clamp(0.0, 255.0) as u8;
                    data[o + 3] = (data[o + 3] as f32 * keep + 255.0 * a).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    pub fn to_texture(&self) -> Texture {
        texture_from_premultiplied(
            self.pix.width(),
            self.pix.height(),
            self.pix.data().to_vec(),
        )
    }

    /// texture(canvas, mips) JS: level setengah-setengah (box average premul).
    pub fn to_texture_mips(&self, mips: u32) -> Texture {
        let mut levels = vec![(
            self.pix.width(),
            self.pix.height(),
            self.pix.data().to_vec(),
        )];
        while (levels.len() as u32) < mips.max(1) {
            let (w, h, data) = levels.last().unwrap();
            if *w <= 16 || *h <= 16 {
                break;
            }
            let (nw, nh) = (w / 2, h / 2);
            let mut dst = vec![0u8; nw as usize * nh as usize * 4];
            for y in 0..nh {
                for x in 0..nw {
                    let mut acc = [0u32; 4];
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let o = (((y * 2 + dy) * w + x * 2 + dx) * 4) as usize;
                            for k in 0..4 {
                                acc[k] += data[o + k] as u32;
                            }
                        }
                    }
                    let o = ((y * nw + x) * 4) as usize;
                    for k in 0..4 {
                        dst[o + k] = (acc[k] / 4) as u8;
                    }
                }
            }
            levels.push((nw, nh, dst));
        }
        crate::raster::texture_from_levels(levels)
    }

    /// Teks dengan faux-bold (stroke tipis sewarna) untuk weight 600/700
    /// font variabel yang tidak bisa dipilih instansnya via ab_glyph.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_weight(
        &mut self,
        cache: &mut GlyphCache,
        font: &str,
        px: f32,
        text: &str,
        x: f32,
        y: f32,
        align: f32,
        tracking: f32,
        fill: &Fill,
        faux: f32,
    ) {
        self.draw_text(cache, font, px, text, x, y, align, tracking, fill, None);
        if faux > 0.0 {
            self.draw_text(
                cache,
                font,
                px,
                text,
                x,
                y,
                align,
                tracking,
                fill,
                Some(faux),
            );
        }
    }

    /// blit() JS: tempel premultiplied ke fb opak di (x,y) sudut kiri-atas.
    pub fn blit_fb(&self, fb: &mut Framebuffer, x: i32, y: i32, alpha: f32) {
        blit_premul_fb(
            fb,
            self.pix.data(),
            self.pix.width(),
            self.pix.height(),
            x,
            y,
            alpha,
        );
    }
}

fn fill_color_at(fill: &Fill, x: f32, y: f32, _baseline_y: f32) -> Rgba {
    match fill {
        Fill::Color(c) => *c,
        Fill::Linear {
            x0,
            y0,
            x1,
            y1,
            stops,
        } => {
            let dx = x1 - x0;
            let dy = y1 - y0;
            let len2 = dx * dx + dy * dy;
            let k = if len2 > 0.0 {
                (((x - x0) * dx + (y - y0) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            stops_color(stops, k)
        }
        Fill::Radial {
            cx,
            cy,
            r0,
            r1,
            stops,
        } => {
            let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
            let k = if r1 > r0 {
                ((d - r0) / (r1 - r0)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            stops_color(stops, k)
        }
    }
}

fn stops_color(stops: &[(f32, Rgba)], k: f32) -> Rgba {
    if stops.is_empty() {
        return [0.0, 0.0, 0.0, 0.0];
    }
    if k <= stops[0].0 {
        return stops[0].1;
    }
    for w in stops.windows(2) {
        if k <= w[1].0 {
            let span = (w[1].0 - w[0].0).max(1e-6);
            return mixf(w[0].1, w[1].1, (k - w[0].0) / span);
        }
    }
    stops[stops.len() - 1].1
}

pub fn blit_premul_fb(
    fb: &mut Framebuffer,
    src: &[u8],
    sw: u32,
    sh: u32,
    x: i32,
    y: i32,
    alpha: f32,
) {
    for j in 0..sh as i32 {
        let ty = y + j;
        if ty < 0 || ty >= fb.height as i32 {
            continue;
        }
        for i in 0..sw as i32 {
            let tx = x + i;
            if tx < 0 || tx >= fb.width as i32 {
                continue;
            }
            let p = (j as usize * sw as usize + i as usize) * 4;
            let a = src[p + 3] as f32;
            if a < 1.0 {
                continue;
            }
            let o = (ty as usize * fb.width as usize + tx as usize) * 4;
            let keep = 1.0 - a * alpha / 255.0;
            fb.data[o] = (fb.data[o] as f32 * keep + src[p] as f32 * alpha).clamp(0.0, 255.0) as u8;
            fb.data[o + 1] =
                (fb.data[o + 1] as f32 * keep + src[p + 1] as f32 * alpha).clamp(0.0, 255.0) as u8;
            fb.data[o + 2] =
                (fb.data[o + 2] as f32 * keep + src[p + 2] as f32 * alpha).clamp(0.0, 255.0) as u8;
            fb.data[o + 3] = 255;
        }
    }
}

/// Blur alpha ala shadowBlur canvas: box blur 3 pass, radius ~ blur/2.
pub fn blur_alpha(alpha: &mut [f32], w: usize, h: usize, blur: f32) {
    let radius = (blur / 2.0).round().max(1.0) as i32;
    let mut tmp = vec![0f32; w * h];
    for _ in 0..3 {
        // horizontal
        for y in 0..h {
            let mut acc = 0.0f32;
            for x in -radius..=radius {
                acc += alpha[y * w + x.clamp(0, w as i32 - 1) as usize];
            }
            for x in 0..w {
                tmp[y * w + x] = acc / (2 * radius + 1) as f32;
                let out = alpha[y * w + (x as i32 - radius).clamp(0, w as i32 - 1) as usize];
                let inn = alpha[y * w + (x as i32 + radius + 1).clamp(0, w as i32 - 1) as usize];
                acc += inn - out;
            }
        }
        // vertical
        for x in 0..w {
            let mut acc = 0.0f32;
            for y in -radius..=radius {
                acc += tmp[y.clamp(0, h as i32 - 1) as usize * w + x];
            }
            for y in 0..h {
                alpha[y * w + x] = acc / (2 * radius + 1) as f32;
                let out = tmp[(y as i32 - radius).clamp(0, h as i32 - 1) as usize * w + x];
                let inn = tmp[(y as i32 + radius + 1).clamp(0, h as i32 - 1) as usize * w + x];
                acc += inn - out;
            }
        }
    }
}

fn image_to_pixmap(img: &RgbaImage) -> Option<Pixmap> {
    let mut pix = Pixmap::new(img.width().max(1), img.height().max(1))?;
    let data = pix.data_mut();
    for (dst, src) in data.chunks_exact_mut(4).zip(img.as_raw().chunks_exact(4)) {
        let a = src[3] as u16;
        dst[0] = (src[0] as u16 * a / 255) as u8;
        dst[1] = (src[1] as u16 * a / 255) as u8;
        dst[2] = (src[2] as u16 * a / 255) as u8;
        dst[3] = src[3];
    }
    Some(pix)
}

/// Background radial JS: gradasi pusat (cx,cy) r0=0..r1, premultiplied opak.
pub fn radial_bg(w: u32, h: u32, cx: f32, cy: f32, r1: f32, c0: Rgba, c1: Rgba) -> Vec<u8> {
    radial_bg2(w, h, cx, cy, 0.0, r1, c0, c1)
}

#[allow(clippy::too_many_arguments)]
pub fn radial_bg2(
    w: u32,
    h: u32,
    cx: f32,
    cy: f32,
    r0: f32,
    r1: f32,
    c0: Rgba,
    c1: Rgba,
) -> Vec<u8> {
    let mut data = vec![0u8; w as usize * h as usize * 4];
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let k = if r1 > r0 {
                ((d - r0) / (r1 - r0)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let c = mixf(c0, c1, k);
            let o = (y as usize * w as usize + x as usize) * 4;
            data[o] = c[0].clamp(0.0, 255.0) as u8;
            data[o + 1] = c[1].clamp(0.0, 255.0) as u8;
            data[o + 2] = c[2].clamp(0.0, 255.0) as u8;
            data[o + 3] = 255;
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::LABEBAS;

    #[test]
    fn canvas_shapes_text_and_shadow() {
        let mut c = Canvas::new(200, 100);
        c.fill_rect(0.0, 0.0, 200.0, 100.0, &Fill::Color(rgb([10, 10, 20])));
        c.fill_round_rect(20.0, 20.0, 80.0, 40.0, 10.0, &Fill::Color(rgb([255, 0, 0])));
        let o = (40 * 200 + 60) * 4;
        assert_eq!(&c.data()[o..o + 3], &[255, 0, 0]);
        let mut cache = GlyphCache::new(150.0);
        let w = c.measure(&mut cache, LABEBAS, 50.0, "HELLO", 2.0);
        assert!(w > 50.0, "{w}");
        c.draw_text(
            &mut cache,
            LABEBAS,
            50.0,
            "HELLO",
            100.0,
            80.0,
            0.5,
            2.0,
            &Fill::Color(rgb([255, 255, 255])),
            None,
        );
        let white = c
            .data()
            .chunks_exact(4)
            .filter(|p| p[0] > 200 && p[1] > 200)
            .count();
        assert!(white > 100, "{white}");
        // shadow menyebar alpha di luar rect
        let mut s = Canvas::new(100, 100);
        s.shadow(rgb([255, 255, 255]), 20.0, 0.0, 0.0, |t| {
            t.fill_rect(40.0, 40.0, 20.0, 20.0, &Fill::Color(rgb([255, 255, 255])));
        });
        let o = (50 * 100 + 30) * 4;
        assert!(s.data()[o + 3] > 0 && s.data()[o + 3] < 255);
    }

    #[test]
    fn glyph_mask_metrics_match_canvas_convention() {
        let mut cache = GlyphCache::new(150.0);
        let a = cache.mask(LABEBAS, 'A', 150.0, 4.0, None).unwrap();
        assert!(a.adv > 40.0 && a.asc > 80.0, "adv {} asc {}", a.adv, a.asc);
        assert_eq!(a.w as f32, a.left + a.right + 8.0);
        assert_eq!(a.h as f32, a.asc + a.desc + 8.0);
        let g = cache.mask(LABEBAS, 'g', 150.0, 4.0, None).unwrap();
        assert!(g.desc >= 0.0);
    }
}
