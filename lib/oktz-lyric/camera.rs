use crate::raster::Camera;

#[derive(Debug, Clone, Copy, Default)]
pub struct Pose(pub [f32; 7]);

pub fn sample_track(track: &[Pose], t: f64) -> [f32; 7] {
    if track.is_empty() {
        return [0.0; 7];
    }
    if track.len() == 1 {
        return track[0].0;
    }
    let x = (t * 120.0).clamp(0.0, track.len() as f64 - 1.001);
    let i = x.floor() as usize;
    let k = (x - i as f64) as f32;
    let a = track[i].0;
    let b = track[(i + 1).min(track.len() - 1)].0;
    let mut out = [0.0f32; 7];
    for c in 0..7 {
        out[c] = a[c] + (b[c] - a[c]) * k;
    }
    out
}

pub fn rotate([x, y, z]: [f32; 3], yaw: f32, pitch: f32, roll: f32) -> [f32; 3] {
    let c = roll.cos();
    let s = roll.sin();
    let (x1, y1) = (x * c - y * s, x * s + y * c);
    let c = pitch.cos();
    let s = pitch.sin();
    let (y2, z2) = (y1 * c - z * s, y1 * s + z * c);
    let c = yaw.cos();
    let s = yaw.sin();
    [x1 * c + z2 * s, y2, -x1 * s + z2 * c]
}

pub fn basis(yaw: f32, pitch: f32, roll: f32) -> [[f32; 3]; 3] {
    let ex = rotate([1.0, 0.0, 0.0], yaw, pitch, roll);
    let ey = rotate([0.0, 1.0, 0.0], yaw, pitch, roll);
    let ez = rotate([0.0, 0.0, 1.0], yaw, pitch, roll);
    [ex, ey, ez]
}

pub fn to_world(b: &[[f32; 3]; 3], x: f32, y: f32, z: f32) -> [f32; 3] {
    [
        b[0][0] * x + b[1][0] * y + b[2][0] * z,
        b[0][1] * x + b[1][1] * y + b[2][1] * z,
        b[0][2] * x + b[1][2] * y + b[2][2] * z,
    ]
}

pub fn add(a: [f32; 3], b: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

pub fn make_camera(pose: [f32; 7]) -> Camera {
    let [x, y, z, yaw, pitch, roll, dist] = pose;
    let b = basis(yaw, pitch, roll);
    Camera {
        r: b[0],
        d: b[1],
        f: b[2],
        pos: add([x, y, z], b[2], -dist),
        focal: 0.0,
        near: 1.0,
    }
}

pub fn smooth_track(raw: Vec<[f32; 7]>, sigma_frames: f32) -> Vec<Pose> {
    let n = raw.len();
    if n == 0 {
        return Vec::new();
    }
    let radius = (sigma_frames * 3.0).ceil() as i32;
    let denom = 2.0 * sigma_frames * sigma_frames;
    let mut kernel = Vec::with_capacity((radius * 2 + 1) as usize);
    let mut sum = 0.0f32;
    for j in -radius..=radius {
        let w = (-((j * j) as f32) / denom).exp();
        kernel.push(w);
        sum += w;
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let mut row = [0.0f32; 7];
        for (k, j) in (-radius..=radius).enumerate() {
            let idx = (i as i32 + j).clamp(0, n as i32 - 1) as usize;
            let w = kernel[k] / sum;
            for c in 0..7 {
                row[c] += raw[idx][c] * w;
            }
        }
        out.push(Pose(row));
    }
    out
}

pub fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}
pub fn smooth(k: f32) -> f32 {
    let k = clamp01(k);
    k * k * (3.0 - 2.0 * k)
}
pub fn ease(k: f32) -> f32 {
    1.0 - (1.0 - clamp01(k)).powi(4)
}
pub fn out_expo(x: f64) -> f64 {
    if x >= 1.0 {
        1.0
    } else {
        1.0 - 2f64.powf(-10.0 * x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_single_pose_does_not_panic() {
        let p = Pose([1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 900.0]);
        assert_eq!(sample_track(&[p], 5.0), p.0);
    }
}
