use std::rc::Rc;

use image::RgbaImage;

#[derive(Debug, Clone)]
pub struct Framebuffer {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Framebuffer {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0; width as usize * height as usize * 4],
        }
    }
    pub fn clear(&mut self, rgba: [u8; 4]) {
        for px in self.data.chunks_exact_mut(4) {
            px.copy_from_slice(&rgba);
        }
    }
    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }
    pub fn as_slice_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }
}

#[derive(Debug, Clone)]
pub struct TextureLevel {
    pub w: u32,
    pub h: u32,
    /// Rc: tekstur immutable sesudah dibuat, clone cache per
    /// frame/sampel harus murah (Fase 2, piksel tidak berubah).
    pub data: Rc<[u8]>,
    /// Rentang x [min, max] inklusif alpha>0 per baris; kosong =
    /// (w, 0). Untuk early-out quad_uv yang exact: piksel yang
    /// keempat texel bilinear-nya di luar span pasti alpha 0.
    pub spans: Rc<[(u32, u32)]>,
}

#[derive(Debug, Clone)]
pub struct Texture {
    pub levels: Rc<[TextureLevel]>,
}

impl TextureLevel {
    fn new(w: u32, h: u32, data: Vec<u8>) -> Self {
        let spans: Vec<(u32, u32)> = (0..h)
            .map(|y| {
                let row = &data[(y * w * 4) as usize..((y + 1) * w * 4) as usize];
                let mut lo = w;
                let mut hi = 0u32;
                for x in 0..w {
                    if row[(x * 4 + 3) as usize] > 0 {
                        lo = lo.min(x);
                        hi = hi.max(x);
                    }
                }
                (lo, hi)
            })
            .collect();
        Self {
            w,
            h,
            data: data.into(),
            spans: spans.into(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub r: [f32; 3],
    pub d: [f32; 3],
    pub f: [f32; 3],
    pub pos: [f32; 3],
    /// Panjang fokal piksel; <=0 = rumus lama max(W,H)*0.9 (lyrictk).
    pub focal: f32,
    /// Bidang dekat; JS anime 40, mp/am 60, lama 1.
    pub near: f32,
}

impl Camera {
    pub fn identity() -> Self {
        Self {
            r: [1.0, 0.0, 0.0],
            d: [0.0, 1.0, 0.0],
            f: [0.0, 0.0, 1.0],
            pos: [0.0, 0.0, 0.0],
            focal: 0.0,
            near: 1.0,
        }
    }
}

fn premultiply(mut data: Vec<u8>) -> Vec<u8> {
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as u16;
        if a != 255 {
            px[0] = (px[0] as u16 * a / 255) as u8;
            px[1] = (px[1] as u16 * a / 255) as u8;
            px[2] = (px[2] as u16 * a / 255) as u8;
        }
    }
    data
}

pub fn texture_from_rgba(img: &RgbaImage, mips: u32) -> Texture {
    let w = img.width();
    let h = img.height();
    let mut levels = vec![TextureLevel::new(w, h, premultiply(img.as_raw().clone()))];
    let mut cw = w;
    let mut ch = h;
    while levels.len() < mips.max(1) as usize && cw > 16 && ch > 16 {
        let nw = (cw / 2).max(1);
        let nh = (ch / 2).max(1);
        let src = &levels.last().unwrap().data;
        let mut dst = vec![0u8; nw as usize * nh as usize * 4];
        for y in 0..nh {
            for x in 0..nw {
                let mut acc = [0u32; 4];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let sx = (x * 2 + dx).min(cw - 1);
                        let sy = (y * 2 + dy).min(ch - 1);
                        let o = ((sy * cw + sx) * 4) as usize;
                        for k in 0..4 {
                            acc[k] += src[o + k] as u32;
                        }
                    }
                }
                let o = ((y * nw + x) * 4) as usize;
                for k in 0..4 {
                    dst[o + k] = (acc[k] / 4) as u8;
                }
            }
        }
        levels.push(TextureLevel::new(nw, nh, dst));
        cw = nw;
        ch = nh;
    }
    Texture {
        levels: levels.into(),
    }
}

/// Tekstur 1 level dari data RGBA premultiplied (canvas tiny-skia / JS texture()).
pub fn texture_from_premultiplied(w: u32, h: u32, data: Vec<u8>) -> Texture {
    Texture {
        levels: vec![TextureLevel::new(w, h, data)].into(),
    }
}

pub fn texture_from_levels(levels: Vec<(u32, u32, Vec<u8>)>) -> Texture {
    Texture {
        levels: levels
            .into_iter()
            .map(|(w, h, data)| TextureLevel::new(w, h, data))
            .collect::<Vec<_>>()
            .into(),
    }
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn add3(a: [f32; 3], b: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}
fn cross(u: [f32; 3], v: [f32; 3]) -> [f32; 3] {
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

#[allow(clippy::too_many_arguments)]
pub fn quad(
    fb: &mut Framebuffer,
    cam: &Camera,
    tex: &Texture,
    center: [f32; 3],
    half_r: [f32; 3],
    half_d: [f32; 3],
    alpha: f32,
    tint: [u8; 3],
    v0: f32,
    v1: f32,
) {
    quad_uv(
        fb, cam, tex, center, half_r, half_d, alpha, tint, 0.0, 1.0, v0, v1,
    )
}

/// quad dengan crop UV (u0..u1, v0..v1) seperti varian JS mp/am.
#[allow(clippy::too_many_arguments)]
pub fn quad_uv(
    fb: &mut Framebuffer,
    cam: &Camera,
    tex: &Texture,
    center: [f32; 3],
    half_r: [f32; 3],
    half_d: [f32; 3],
    alpha: f32,
    tint: [u8; 3],
    u0: f32,
    u1: f32,
    v0: f32,
    v1: f32,
) {
    if alpha <= 0.01 || tex.levels.is_empty() {
        return;
    }
    let w = fb.width as f32;
    let h = fb.height as f32;
    let focal = if cam.focal > 0.0 {
        cam.focal
    } else {
        w.max(h) * 0.9
    };
    let near = if cam.near > 0.0 { cam.near } else { 1.0 };
    let to_cam = |v: [f32; 3]| [dot3(v, cam.r), dot3(v, cam.d), dot3(v, cam.f)];
    let c = to_cam(add3(center, cam.pos, -1.0));
    let r = to_cam(half_r);
    let d = to_cam(half_d);
    let mut x0 = w;
    let mut y0 = h;
    let mut x1 = 0.0f32;
    let mut y1 = 0.0f32;
    let mut behind = 0;
    for (i, j) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let p = [
            c[0] + r[0] * i + d[0] * j,
            c[1] + r[1] * i + d[1] * j,
            c[2] + r[2] * i + d[2] * j,
        ];
        if p[2] < near {
            behind += 1;
            continue;
        }
        let sx = w / 2.0 + focal * p[0] / p[2];
        let sy = h / 2.0 + focal * p[1] / p[2];
        x0 = x0.min(sx);
        x1 = x1.max(sx);
        y0 = y0.min(sy);
        y1 = y1.max(sy);
    }
    if behind == 4 {
        return;
    }
    if behind > 0 {
        x0 = 0.0;
        y0 = 0.0;
        x1 = w;
        y1 = h;
    }
    let on_screen = (x1 - x0).max(1.0);
    let bx0 = (x0.floor() as i32).clamp(0, fb.width as i32);
    let by0 = (y0.floor() as i32).clamp(0, fb.height as i32);
    let bx1 = (x1.ceil() as i32).clamp(0, fb.width as i32);
    let by1 = (y1.ceil() as i32).clamp(0, fb.height as i32);
    if bx1 <= bx0 || by1 <= by0 {
        return;
    }
    let abe = |p: [f32; 3]| {
        [
            focal * p[0] + w / 2.0 * p[2],
            focal * p[1] + h / 2.0 * p[2],
            p[2],
        ]
    };
    let a = abe(r);
    let b = abe(d);
    let e = abe(c);
    let inv0 = cross(b, e);
    let inv1 = cross(e, a);
    let inv2 = cross(a, b);
    let det = dot3(a, inv0);
    if det.abs() < 1e-6 {
        return;
    }
    let inv = [
        inv0.map(|v| v / det),
        inv1.map(|v| v / det),
        inv2.map(|v| v / det),
    ];
    let level = ((tex.levels[0].w as f32 / on_screen).max(1.0).log2() + 0.35).floor() as i32;
    let level = level.clamp(0, tex.levels.len() as i32 - 1) as usize;
    let tl = &tex.levels[level];
    let tw = tl.w as f32;
    let th = tl.h as f32;
    let tr = tint[0] as f32 / 255.0 * alpha;
    let tg = tint[1] as f32 / 255.0 * alpha;
    let tb = tint[2] as f32 / 255.0 * alpha;
    let ka = alpha / 255.0;
    let max_q = 1.0 / near;
    let u_base = u0 * (tw - 1.001);
    let u_span = (u1 - u0) * (tw - 1.001);
    let v_base = v0 * (th - 1.001);
    let v_span = (v1 - v0) * (th - 1.001);
    for y in by0..by1 {
        let mut qa = inv[0][0] * bx0 as f32 + inv[0][1] * y as f32 + inv[0][2];
        let mut qb = inv[1][0] * bx0 as f32 + inv[1][1] * y as f32 + inv[1][2];
        let mut qc = inv[2][0] * bx0 as f32 + inv[2][1] * y as f32 + inv[2][2];
        for x in bx0..bx1 {
            let o = ((y as u32 * fb.width + x as u32) * 4) as usize;
            if qc > 0.0 && qc <= max_q {
                let ua = qa / qc;
                let ub = qb / qc;
                if ua >= -1.0 && ua <= 1.0 && ub >= -1.0 && ub <= 1.0 {
                    let u = if tw <= 1.0 {
                        0.0
                    } else {
                        u_base + (ua + 1.0) * 0.5 * u_span
                    };
                    let v = if th <= 1.0 {
                        0.0
                    } else {
                        v_base + (ub + 1.0) * 0.5 * v_span
                    };
                    let ix = u.floor().max(0.0).min((tw - 1.0).max(0.0)) as usize;
                    let iy = v.floor().max(0.0).min((th - 1.0).max(0.0)) as usize;
                    let ix1 = (ix + 1).min(tl.w.saturating_sub(1) as usize);
                    let iy1 = (iy + 1).min(tl.h.saturating_sub(1) as usize);
                    // Early-out exact: keempat texel di luar span
                    // alpha barisnya => sa=0, jalur lama pun tidak
                    // menggambar (sa>=1 gagal).
                    let (lo0, hi0) = tl.spans[iy];
                    let (lo1, hi1) = tl.spans[iy1];
                    if (ix1 as u32) < lo0.min(lo1) || (ix as u32) > hi0.max(hi1) {
                        qa += inv[0][0];
                        qb += inv[1][0];
                        qc += inv[2][0];
                        continue;
                    }
                    let fx = if tw <= 1.0 {
                        0.0
                    } else {
                        (u - ix as f32).clamp(0.0, 1.0)
                    };
                    let fy = if th <= 1.0 {
                        0.0
                    } else {
                        (v - iy as f32).clamp(0.0, 1.0)
                    };
                    let w = tl.w as usize;
                    let p00 = (iy * w + ix) * 4;
                    let p10 = (iy * w + ix1) * 4;
                    let p01 = (iy1 * w + ix) * 4;
                    let p11 = (iy1 * w + ix1) * 4;
                    let k0 = (1.0 - fx) * (1.0 - fy);
                    let k1 = fx * (1.0 - fy);
                    let k2 = (1.0 - fx) * fy;
                    let k3 = fx * fy;
                    let td = &tl.data;
                    let sa = td[p00 + 3] as f32 * k0
                        + td[p10 + 3] as f32 * k1
                        + td[p01 + 3] as f32 * k2
                        + td[p11 + 3] as f32 * k3;
                    if sa >= 1.0 {
                        let keep = 1.0 - sa * ka;
                        let sr = td[p00] as f32 * k0
                            + td[p10] as f32 * k1
                            + td[p01] as f32 * k2
                            + td[p11] as f32 * k3;
                        let sg = td[p00 + 1] as f32 * k0
                            + td[p10 + 1] as f32 * k1
                            + td[p01 + 1] as f32 * k2
                            + td[p11 + 1] as f32 * k3;
                        let sb = td[p00 + 2] as f32 * k0
                            + td[p10 + 2] as f32 * k1
                            + td[p01 + 2] as f32 * k2
                            + td[p11 + 2] as f32 * k3;
                        fb.data[o] = (fb.data[o] as f32 * keep + sr * tr).clamp(0.0, 255.0) as u8;
                        fb.data[o + 1] =
                            (fb.data[o + 1] as f32 * keep + sg * tg).clamp(0.0, 255.0) as u8;
                        fb.data[o + 2] =
                            (fb.data[o + 2] as f32 * keep + sb * tb).clamp(0.0, 255.0) as u8;
                        fb.data[o + 3] = 255;
                    }
                }
            }
            qa += inv[0][0];
            qb += inv[1][0];
            qc += inv[2][0];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn solid_texture_center_pixel_matches_tint_and_alpha() {
        let img = RgbaImage::from_pixel(4, 4, Rgba([255, 0, 0, 255]));
        let tex = texture_from_rgba(&img, 1);
        let mut fb = Framebuffer::new(80, 80);
        fb.clear([0, 0, 0, 255]);
        let cam = Camera {
            pos: [0.0, 0.0, -500.0],
            ..Camera::identity()
        };
        quad(
            &mut fb,
            &cam,
            &tex,
            [0.0, 0.0, 0.0],
            [100.0, 0.0, 0.0],
            [0.0, 100.0, 0.0],
            1.0,
            [255, 255, 255],
            0.0,
            1.0,
        );
        let o = ((40 * 80 + 40) * 4) as usize;
        assert_eq!(&fb.data[o..o + 3], &[255, 0, 0]);
    }

    #[test]
    fn alpha_spans_mark_transparent_rows_empty() {
        let mut img = RgbaImage::from_pixel(8, 4, Rgba([0, 0, 0, 0]));
        img.put_pixel(3, 1, Rgba([255, 0, 0, 255]));
        img.put_pixel(5, 1, Rgba([255, 0, 0, 128]));
        let tex = texture_from_rgba(&img, 1);
        assert_eq!(tex.levels[0].spans[0], (8, 0));
        assert_eq!(tex.levels[0].spans[1], (3, 5));
        assert_eq!(tex.levels[0].spans[3], (8, 0));
    }

    #[test]
    fn quad_1x1_texture_is_safe() {
        let img = RgbaImage::from_pixel(1, 1, Rgba([10, 20, 30, 255]));
        let tex = texture_from_rgba(&img, 1);
        let mut fb = Framebuffer::new(16, 16);
        fb.clear([0, 0, 0, 255]);
        let cam = Camera {
            pos: [0.0, 0.0, -500.0],
            ..Camera::identity()
        };
        quad(
            &mut fb,
            &cam,
            &tex,
            [0.0, 0.0, 0.0],
            [100.0, 0.0, 0.0],
            [0.0, 100.0, 0.0],
            1.0,
            [255, 255, 255],
            0.0,
            1.0,
        );
        let o = ((8 * 16 + 8) * 4) as usize;
        assert_eq!(&fb.data[o..o + 3], &[10, 20, 30]);
    }

    #[test]
    fn quad_offscreen_and_alpha_blend_safe() {
        let img = RgbaImage::from_pixel(2, 2, Rgba([255, 255, 255, 128]));
        let tex = texture_from_rgba(&img, 2);
        let mut fb = Framebuffer::new(32, 32);
        fb.clear([0, 0, 0, 255]);
        let cam = Camera {
            pos: [0.0, 0.0, -500.0],
            ..Camera::identity()
        };
        quad(
            &mut fb,
            &cam,
            &tex,
            [10000.0, 10000.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            1.0,
            [255, 255, 255],
            0.0,
            1.0,
        );
        quad(
            &mut fb,
            &cam,
            &tex,
            [0.0, 0.0, 0.0],
            [100.0, 0.0, 0.0],
            [0.0, 100.0, 0.0],
            0.5,
            [255, 255, 255],
            0.0,
            1.0,
        );
        let o = ((16 * 32 + 16) * 4) as usize;
        assert!(fb.data[o] > 0 && fb.data[o] < 255);
    }
}
