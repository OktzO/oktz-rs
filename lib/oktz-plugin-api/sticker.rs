//! Sticker options, WebP EXIF, and `.s` conversion helpers.

use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use image::imageops::FilterType;
use image::{ColorType, DynamicImage, ImageEncoder, RgbaImage};

pub const STICKER_WEBP_VF: &str = "fps=12,scale='min(512,iw)':'min(512,ih)':force_original_aspect_ratio=decrease,format=rgba,pad=512:512:(ow-iw)/2:(oh-ih)/2:color=0x00000000,setsar=1";
pub const EXIF_PACK_ID: &str = "com.foto.sticker";
pub const EXIF_EMOJIS: [&str; 1] = ["🤖"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpsiS {
    Crop,
    Resize(u32, u32),
    Circle,
    Rounded,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StickerOpsi {
    pub packname: Option<String>,
    pub author: Option<String>,
    pub emojis: Vec<String>,
    pub forwarded: bool,
    pub forwarding_score: Option<u32>,
    pub premium: bool,
    pub animated: bool,
    /// Audio yang dikirim bersama sticker (`StickerMessage.audioMessage`).
    pub audio: Option<crate::registry::MediaSource>,
}

impl StickerOpsi {
    // `forwarded` dimatikan: sticker tanpa contextInfo tampil normal, sedangkan
    // forwarded+skor membuatnya blank.
    pub fn gambar() -> Self {
        Self::default()
    }

    pub fn video() -> Self {
        Self {
            animated: true,
            ..Default::default()
        }
    }

    pub fn with_packname(mut self, packname: impl Into<String>) -> Self {
        let value = packname.into();
        if !value.is_empty() {
            self.packname = Some(value);
        }
        self
    }

    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        let value = author.into();
        if !value.is_empty() {
            self.author = Some(value);
        }
        self
    }

    pub fn with_audio(mut self, audio: crate::registry::MediaSource) -> Self {
        self.audio = Some(audio);
        self
    }

    pub fn with_animated(mut self, animated: bool) -> Self {
        self.animated = animated;
        self
    }
}

fn is_webp(data: &[u8]) -> bool {
    data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP"
}

const MAX_RESIZE_SISI: u32 = 4096;

fn is_resize_value(value: &str) -> bool {
    if let Some((w, h)) = value.split_once('x') {
        return !w.is_empty()
            && !h.is_empty()
            && w.chars().all(|c| c.is_ascii_digit())
            && h.chars().all(|c| c.is_ascii_digit());
    }
    false
}

pub fn opsi_s(teks: &str) -> (Vec<OpsiS>, Option<String>, Option<String>) {
    let mut opsi: Vec<OpsiS> = Vec::new();
    let mut bebas: Vec<String> = Vec::new();
    let mut i = 0usize;
    let tokens: Vec<&str> = teks.split_whitespace().collect();

    while i < tokens.len() {
        let token = tokens[i];
        match token {
            "--crop" | "-c" => opsi.push(OpsiS::Crop),
            "--circle" => opsi.push(OpsiS::Circle),
            "--rounded" => opsi.push(OpsiS::Rounded),
            "--resize" | "-r" => {
                if let Some(nilai) = tokens.get(i + 1).filter(|n| is_resize_value(n)) {
                    let (w, h) = nilai.split_once('x').unwrap();
                    if let (Ok(w), Ok(h)) = (w.parse(), h.parse())
                        && w <= MAX_RESIZE_SISI
                        && h <= MAX_RESIZE_SISI
                    {
                        opsi.push(OpsiS::Resize(w, h));
                    }
                    i += 2;
                    continue;
                }
            }
            lain if !lain.starts_with('-') => bebas.push(lain.to_string()),
            _ => {}
        }
        i += 1;
    }

    let packname = bebas.first().cloned();
    let author = bebas.get(1).cloned();
    (opsi, packname, author)
}

fn to_rgba(data: &[u8]) -> Result<RgbaImage, String> {
    crate::gambar::cek_batas(data).map_err(|e| format!("gagal decode gambar: {e}"))?;
    let img = image::load_from_memory(data).map_err(|e| format!("gagal decode gambar: {e}"))?;
    Ok(img.to_rgba8())
}

fn contain(img: &RgbaImage, target_w: u32, target_h: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return RgbaImage::new(target_w, target_h);
    }
    let scale = (target_w as f32 / w as f32).min(target_h as f32 / h as f32);
    let new_w = ((w as f32 * scale).round() as u32).clamp(1, target_w);
    let new_h = ((h as f32 * scale).round() as u32).clamp(1, target_h);
    let scaled =
        DynamicImage::ImageRgba8(img.clone()).resize_exact(new_w, new_h, FilterType::Triangle);
    let mut out = RgbaImage::new(target_w, target_h);
    let x = (target_w.saturating_sub(new_w)) / 2;
    let y = (target_h.saturating_sub(new_h)) / 2;
    image::imageops::overlay(&mut out, &scaled.to_rgba8(), x as i64, y as i64);
    RgbaImage::from_raw(target_w, target_h, out.into_raw().to_vec()).unwrap_or_else(|| {
        let mut fallback = RgbaImage::new(target_w, target_h);
        image::imageops::overlay(&mut fallback, &scaled.to_rgba8(), x as i64, y as i64);
        fallback
    })
}

fn crop_center(img: &RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    let side = w.min(h);
    let x = (w.saturating_sub(side)) / 2;
    let y = (h.saturating_sub(side)) / 2;
    image::imageops::crop_imm(img, x, y, side, side).to_image()
}

fn circle_mask(img: &mut RgbaImage) {
    let (w, h) = img.dimensions();
    let radius = (w.min(h) as f32) / 2.0;
    let cx = w as f32 / 2.0;
    let cy = h as f32 / 2.0;
    for (x, y, px) in img.enumerate_pixels_mut() {
        let dx = x as f32 + 0.5 - cx;
        let dy = y as f32 + 0.5 - cy;
        if (dx * dx + dy * dy).sqrt() > radius {
            px[3] = 0;
        }
    }
}

fn rounded_mask(img: &mut RgbaImage, radius: u32) {
    let (w, h) = img.dimensions();
    let radius = radius.min(w / 2).min(h / 2) as f32;
    for (x, y, px) in img.enumerate_pixels_mut() {
        let near_x = x < radius as u32 || x + 1 + radius as u32 > w;
        let near_y = y < radius as u32 || y + 1 + radius as u32 > h;
        if !(near_x && near_y) {
            continue;
        }
        let corner_x = if x < radius as u32 {
            radius - x as f32
        } else {
            x as f32 + 1.0 - (w as f32 - radius)
        };
        let corner_y = if y < radius as u32 {
            radius - y as f32
        } else {
            y as f32 + 1.0 - (h as f32 - radius)
        };
        if corner_x * corner_x + corner_y * corner_y > radius * radius {
            px[3] = 0;
        }
    }
}

fn encode_webp(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    #[allow(deprecated)]
    let encoder = image::codecs::webp::WebPEncoder::new_with_quality(
        &mut buf,
        image::codecs::webp::WebPQuality::lossy(80),
    );
    encoder
        .write_image(img.as_raw(), img.width(), img.height(), ColorType::Rgba8)
        .map_err(|e| format!("gagal encode webp: {e}"))?;
    Ok(buf)
}

pub fn gambar_ke_stiker_webp(data: &[u8], opsi: &[OpsiS]) -> Result<Vec<u8>, String> {
    if is_webp(data) {
        return Ok(data.to_vec());
    }

    let mut img = to_rgba(data)?;
    if opsi.contains(&OpsiS::Crop) {
        img = crop_center(&img);
    }
    let mut target = (512u32, 512u32);
    for op in opsi {
        if let OpsiS::Resize(w, h) = op {
            target = (*w, *h);
        }
    }
    img = contain(&img, target.0, target.1);
    img = contain(&img, 512, 512);
    if opsi.contains(&OpsiS::Circle) {
        circle_mask(&mut img);
    }
    if opsi.contains(&OpsiS::Rounded) {
        rounded_mask(&mut img, 50);
    }
    encode_webp(&img)
}

pub fn video_ke_stiker_webp(data: &[u8], opsi: &[OpsiS]) -> Result<Vec<u8>, String> {
    video_ke_stiker_webp_durasi(data, opsi, 6)
}

pub fn video_ke_stiker_webp_durasi(
    data: &[u8],
    opsi: &[OpsiS],
    detik: u32,
) -> Result<Vec<u8>, String> {
    if is_webp(data) {
        return Ok(data.to_vec());
    }

    let mut prefix = String::from("fps=12,");
    if opsi.contains(&OpsiS::Crop) {
        prefix.push_str("crop='min(iw,ih)':'min(iw,ih)',");
    }
    for op in opsi {
        if let OpsiS::Resize(w, h) = op {
            prefix.push_str(&format!(
                "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=0x00000000,setsar=1,"
            ));
        }
    }
    let vf = format!("{prefix}{STICKER_WEBP_VF}");
    video_ke_stiker_webp_dengan_filter(data, &vf, detik, 50)
}

/// Konversi video ke WebP dengan filter, kualitas, dan durasi tertentu.
///
/// Dipakai untuk mengecilkan sticker animasi dari sumber videonya: ffmpeg 7
/// bisa meng-encode WebP animasi tetapi tidak bisa mendekodenya, jadi
/// mengompres WebP animasi yang sudah jadi selalu gagal.
pub fn video_ke_stiker_webp_filter(
    data: &[u8],
    vf: &str,
    quality: u32,
    detik: u32,
) -> Result<Vec<u8>, String> {
    video_ke_stiker_webp_dengan_filter(data, vf, detik, quality)
}

fn video_ke_stiker_webp_dengan_filter(
    data: &[u8],
    vf: &str,
    detik: u32,
    quality: u32,
) -> Result<Vec<u8>, String> {
    let q = quality.to_string();
    match webp_dari_video(data, vf, detik, &q) {
        Ok(webp) => Ok(webp),
        // Video WhatsApp sering membawa `color_space`/`color_primaries` =
        // `reserved`; ffmpeg 7 menolaknya di negosiasi filter graph dan TIDAK
        // ada `-vf` yang bisa memperbaikinya (ffmpeg trac #11020). Satu-satunya
        // jalan: tulis ulang metadata warna di bitstream tanpa re-encode, lalu
        // konversi ulang.
        Err(e) if e.contains("Invalid color range") || e.contains("Invalid color space") => {
            let diperbaiki = perbaiki_metadata_warna(data)?;
            webp_dari_video(&diperbaiki, vf, detik, &q)
                .map_err(|e2| format!("konversi video ke WebP gagal: {e2}"))
        }
        Err(e) => Err(format!("konversi video ke WebP gagal: {e}")),
    }
}

fn argumen_webp_dari_video<'a>(
    vf: &'a str,
    t: &'a str,
    q: &'a str,
    keluar: &'a str,
) -> Vec<&'a str> {
    vec![
        "-hide_banner",
        "-y",
        "-loglevel",
        "error",
        "-i",
        "pipe:0",
        "-t",
        t,
        "-vf",
        vf,
        "-c:v",
        "libwebp",
        "-q:v",
        q,
        "-loop",
        "0",
        "-an",
        "-f",
        "webp",
        keluar,
    ]
}

fn webp_dari_video(data: &[u8], vf: &str, detik: u32, q: &str) -> Result<Vec<u8>, String> {
    // Output HARUS ke berkas, bukan `pipe:1`: muxer webp ffmpeg menulis
    // RIFF size = 0 dan VP8X tanpa bit ANIM kalau output non-seekable —
    // WA menolak hasilnya. Bot JS menulis ke file temp juga
    // (`videoToWebp`, `socket.js:226`).
    let keluar = nama_unik("oktz-stiker", "webp");
    let t = detik.to_string();
    let args = argumen_webp_dari_video(vf, &t, q, keluar.to_str().unwrap_or("out.webp"));
    let hasil = crate::ffmpeg::jalankan_dengan_masukan(&args, data).and_then(|_| {
        std::fs::read(&keluar).map_err(|e| format!("gagal baca webp sementara: {e}"))
    });
    let _ = std::fs::remove_file(&keluar);
    match hasil {
        Ok(bytes) if !bytes.is_empty() => Ok(bytes),
        Ok(_) => Err("ffmpeg menghasilkan berkas kosong".to_string()),
        Err(e) => Err(e),
    }
}

/// Tulis ulang metadata warna yang salah (`reserved`) langsung di bitstream,
/// tanpa re-encode. Container Matroska supaya bisa lewat `pipe:1` (MP4 butuh
/// `seek`). H264 lalu HEVC; codec lain dibiarkan gagal seperti sebelumnya.
fn perbaiki_metadata_warna(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut terakhir = String::from("codec video tidak didukung");
    for bsf in [
        "h264_metadata=matrix_coefficients=1:transfer_characteristics=1:colour_primaries=1",
        "hevc_metadata=matrix_coefficients=1:transfer_characteristics=1:colour_primaries=1",
    ] {
        let args = vec![
            "-hide_banner",
            "-y",
            "-loglevel",
            "error",
            "-i",
            "pipe:0",
            "-map",
            "0:v:0",
            "-c",
            "copy",
            "-bsf:v",
            bsf,
            "-f",
            "matroska",
            "pipe:1",
        ];
        match crate::ffmpeg::jalankan_dengan_masukan(&args, data) {
            Ok(bytes) if !bytes.is_empty() => return Ok(bytes),
            Ok(_) => terakhir = "remux metadata warna menghasilkan keluaran kosong".to_string(),
            Err(e) => terakhir = e,
        }
    }
    Err(format!(
        "gagal memperbaiki metadata warna video: {terakhir}"
    ))
}

pub fn sticker_metadata_json(packname: &str, author: &str, emojis: &[&str]) -> Vec<u8> {
    // Urutan & isi kunci persis `Rubby-MD/lib/exif.js:143-148` (empat kunci,
    // pack-id dulu) — bot JS itu terbukti tampil normal di device yang sama.
    let q = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string());
    let emoji_list = emojis.iter().map(|e| q(e)).collect::<Vec<_>>().join(",");
    format!(
        "{{\"sticker-pack-id\":{},\"sticker-pack-name\":{},\"sticker-pack-publisher\":{},\"emojis\":[{}]}}",
        q(EXIF_PACK_ID),
        q(packname),
        q(author),
        emoji_list
    )
    .into_bytes()
}

fn exif_payload(metadata_json: &[u8]) -> Vec<u8> {
    let mut exif = vec![
        0x49, 0x49, 0x2A, 0x00, 0x08, 0x00, 0x00, 0x00, 0x01, 0x00, 0x41, 0x57, 0x07, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x16, 0x00, 0x00, 0x00,
    ];
    let len = metadata_json.len() as u32;
    exif[14..18].copy_from_slice(&len.to_le_bytes());
    exif.extend_from_slice(metadata_json);
    exif
}

fn put_chunk(out: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(id);
    let len = payload.len() as u32;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
}

fn parse_chunks(data: &[u8]) -> Option<Vec<([u8; 4], Vec<u8>)>> {
    if !is_webp(data) {
        return None;
    }
    let mut pos = 12usize;
    let mut chunks: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    while pos + 8 <= data.len() {
        let mut id = [0u8; 4];
        id.copy_from_slice(&data[pos..pos + 4]);
        let size = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]])
            as usize;
        let start = pos + 8;
        let end = start.saturating_add(size);
        if end > data.len() {
            return None;
        }
        chunks.push((id, data[start..end].to_vec()));
        pos = (end + (size % 2)).min(data.len());
    }
    Some(chunks)
}

pub fn tempel_metadata_stiker(
    webp: &[u8],
    packname: &str,
    author: &str,
    emojis: &[&str],
) -> Result<Vec<u8>, String> {
    if !is_webp(webp) {
        return Err("bukan WebP".to_string());
    }
    // Trim trailing slack (byte sisa di luar chunk terakhir). WA menolak
    // "garbage bytes at end". RIFF size tidak dipercaya: sticker dari WA bisa
    // membawa size 0/stale, dan memakainya akan memotong semua chunk.
    let mut end = 12usize;
    while end + 8 <= webp.len() {
        let size = u32::from_le_bytes([webp[end + 4], webp[end + 5], webp[end + 6], webp[end + 7]])
            as usize;
        let chunk_end = end + 8 + size;
        if chunk_end > webp.len() {
            break;
        }
        end = (chunk_end + (size % 2)).min(webp.len());
    }
    let clean = &webp[..end];
    // Recompute chunks from clean bytes.
    let chunks = parse_chunks(clean).ok_or_else(|| "WebP rusak".to_string())?;

    let has_alpha = chunks
        .iter()
        .any(|(id, p)| id == b"ALPH" || (id == b"VP8L" && p.len() >= 5 && (p[4] >> 4) & 1 == 1));
    let has_anim = chunks.iter().any(|(id, _)| id == b"ANIM" || id == b"ANMF");

    let exif = exif_payload(&sticker_metadata_json(packname, author, emojis));

    let mut body: Vec<u8> = Vec::new();
    let vp8x_asli = chunks
        .iter()
        .find(|(id, _)| id == b"VP8X")
        .map(|(_, payload)| payload.clone());
    let vp8x = match vp8x_asli {
        Some(mut payload) if payload.len() >= 10 => {
            payload[0] |=
                0x08 | (if has_alpha { 0x10 } else { 0 }) | (if has_anim { 0x02 } else { 0 });
            payload
        }
        _ => {
            let (width, height) = webp_dimensions(clean);
            let (width, height) = if width > 0 && height > 0 {
                (width, height)
            } else {
                (512, 512)
            };
            // `Rubby-MD/lib/exif.js:185-197` — bit RFC: EXIF 0x08, alpha 0x10,
            // animasi 0x02.
            let flags =
                0x08 | (if has_alpha { 0x10 } else { 0 }) | (if has_anim { 0x02 } else { 0 });
            let mut payload = vec![flags, 0, 0, 0];
            let cw = (width.max(1) - 1).min(0x00FF_FFFF);
            let ch = (height.max(1) - 1).min(0x00FF_FFFF);
            payload.push((cw & 0xFF) as u8);
            payload.push(((cw >> 8) & 0xFF) as u8);
            payload.push(((cw >> 16) & 0xFF) as u8);
            payload.push((ch & 0xFF) as u8);
            payload.push(((ch >> 8) & 0xFF) as u8);
            payload.push(((ch >> 16) & 0xFF) as u8);
            payload
        }
    };
    put_chunk(&mut body, b"VP8X", &vp8x);
    // copy non-exif/vp8x chunks (XMP dipertahankan — `Rubby-MD/lib/exif.js:179`)
    for (id, payload) in chunks
        .iter()
        .filter(|(id, _)| *id != *b"EXIF" && *id != *b"VP8X")
    {
        put_chunk(&mut body, id, payload);
    }
    put_chunk(&mut body, b"EXIF", &exif);

    let mut out = Vec::with_capacity(12 + body.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(4 + body.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&body);
    Ok(out)
}

fn webp_dimensions(data: &[u8]) -> (u32, u32) {
    // VP8X
    if let Some(pos) = find_chunk(data, b"VP8X")
        && pos + 18 <= data.len()
        && u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]) >= 10
    {
        let w =
            u32::from_le_bytes([data[pos + 12], data[pos + 13], data[pos + 14], 0]) & 0x00FF_FFFF;
        let h =
            u32::from_le_bytes([data[pos + 15], data[pos + 16], data[pos + 17], 0]) & 0x00FF_FFFF;
        return (w + 1, h + 1);
    }
    // VP8 (lossy)
    if let Some(pos) = find_chunk(data, b"VP8 ")
        && pos + 20 <= data.len()
        && u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]) >= 10
    {
        let w = u16::from_le_bytes([data[pos + 14], data[pos + 15]]) as u32 & 0x3FFF;
        let h = u16::from_le_bytes([data[pos + 16], data[pos + 17]]) as u32 & 0x3FFF;
        if w > 0 && h > 0 {
            return (w, h);
        }
    }
    // VP8L
    if let Some(pos) = find_chunk(data, b"VP8L")
        && pos + 13 <= data.len()
        && u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]) >= 5
    {
        let bits = u32::from_le_bytes([
            data[pos + 9],
            data[pos + 10],
            data[pos + 11],
            data[pos + 12],
        ]);
        let w = (bits & 0x3FFF) + 1;
        let h = ((bits >> 14) & 0x3FFF) + 1;
        if w > 0 && h > 0 {
            return (w, h);
        }
    }
    (0, 0)
}

fn find_chunk(data: &[u8], id: &[u8; 4]) -> Option<usize> {
    let mut pos = 12usize;
    while pos + 8 <= data.len() {
        if &data[pos..pos + 4] == id {
            return Some(pos);
        }
        let size = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]])
            as usize;
        let next = pos + 8 + size + (size % 2);
        if next > data.len() {
            return None;
        }
        pos = next;
    }
    None
}
pub fn buat_kunci_media() -> [u8; 32] {
    rand::random()
}

pub fn nama_unik(prefix: &str, ext: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut dir = std::env::temp_dir();
    dir.push(format!("{prefix}-{}-{nanos}.{ext}", std::process::id()));
    dir
}

pub fn tulis_berkas_sementara(
    prefix: &str,
    ext: &str,
    data: &[u8],
) -> Result<std::path::PathBuf, String> {
    let path = nama_unik(prefix, ext);
    std::fs::File::create(&path)
        .and_then(|mut f| f.write_all(data))
        .map_err(|e| format!("gagal menulis berkas sementara: {e}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::GenericImageView;
    use image::Rgba;

    fn vp8l_riff() -> Vec<u8> {
        let payload = [0x2f, 0x01, 0x02, 0x03, 0x04];
        let mut body = Vec::new();
        put_chunk(&mut body, b"VP8L", &payload);
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(4 + body.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WEBP");
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn option_parser_matches_js_first_two_named_tokens() {
        let (opsi, packname, author) = opsi_s("--resize 256x256 Pack Author ketiga");
        assert_eq!(opsi, vec![OpsiS::Resize(256, 256)]);
        assert_eq!(packname.as_deref(), Some("Pack"));
        assert_eq!(author.as_deref(), Some("Author"));

        let (opsi, packname, author) = opsi_s("--resize 256x256 -c Pack Author");
        assert_eq!(opsi, vec![OpsiS::Resize(256, 256), OpsiS::Crop]);
        assert_eq!(packname.as_deref(), Some("Pack"));
        assert_eq!(author.as_deref(), Some("Author"));

        let (opsi, packname, _) = opsi_s("--resize 256x256 Pack");
        assert_eq!(opsi, vec![OpsiS::Resize(256, 256)]);
        assert_eq!(packname.as_deref(), Some("Pack"));

        let (opsi, packname, author) = opsi_s("-r bogus Pack Author");
        assert_eq!(opsi, Vec::new());
        assert_eq!(packname.as_deref(), Some("bogus"));
        assert_eq!(author.as_deref(), Some("Pack"));
    }

    #[test]
    fn resize_above_pixel_budget_is_ignored() {
        let (opsi, _, _) = opsi_s("--resize 200000x200000 Pack");
        assert_eq!(opsi, Vec::new(), "resize raksasa harus ditolak, bukan OOM");
        let (opsi, _, _) = opsi_s("--resize 4096x4096 Pack");
        assert_eq!(opsi, vec![OpsiS::Resize(4096, 4096)]);
    }

    #[test]
    fn existing_webp_input_is_not_re_encoded() {
        let input = vp8l_riff();
        let out = gambar_ke_stiker_webp(&input, &[OpsiS::Circle]).unwrap();
        assert_eq!(out, input);

        let chunks = parse_chunks(&out).unwrap();
        let vp8l = chunks
            .iter()
            .find(|(id, _)| id == b"VP8L")
            .map(|(_, payload)| payload.clone())
            .unwrap();
        assert_eq!(vp8l, [0x2f, 0x01, 0x02, 0x03, 0x04]);
    }

    /// `perbaiki_metadata_warna` harus mencoba h264 lalu hevc dan memakai yang
    /// pertama menghasilkan byte. ffmpeg palsu: keluaran kosong untuk
    /// `h264_metadata` (codec bukan H264), lalu byte nyata untuk `hevc_metadata`.
    #[test]
    fn perbaiki_metadata_warna_pakai_bsf_yang_berhasil() {
        use std::os::unix::fs::PermissionsExt;
        static KUNCI: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _g = KUNCI.lock().unwrap_or_else(|e| e.into_inner());

        let path = std::env::temp_dir().join(format!("oktz-fake-ffmpeg-{}.sh", std::process::id()));
        let skrip = "#!/bin/sh\ncat >/dev/null\ncase \"$*\" in\n  *hevc_metadata*) printf 'MKVDATA';;\n  *) : ;;\nesac\nexit 0\n";
        std::fs::write(&path, skrip).unwrap();
        let mut izin = std::fs::metadata(&path).unwrap().permissions();
        izin.set_mode(0o755);
        std::fs::set_permissions(&path, izin).unwrap();

        let lama = std::env::var_os("OTKZ_FFMPEG_PATH");
        unsafe { std::env::set_var("OTKZ_FFMPEG_PATH", &path) };
        let hasil = perbaiki_metadata_warna(&[1, 2, 3]);
        match lama {
            Some(v) => unsafe { std::env::set_var("OTKZ_FFMPEG_PATH", v) },
            None => unsafe { std::env::remove_var("OTKZ_FFMPEG_PATH") },
        }
        let _ = std::fs::remove_file(&path);

        assert_eq!(hasil.unwrap(), b"MKVDATA".to_vec());
    }

    #[test]
    fn exif_writes_pack_name_publisher_emojis() {
        let input = vp8l_riff();
        let out = tempel_metadata_stiker(&input, "𝗙𝗢𝗧𝗢 𝗗𝗘𝗟𝗨𝗫𝗘", "Zann", &EXIF_EMOJIS).unwrap();
        assert!(is_webp(&out));
        let chunks = parse_chunks(&out).unwrap();
        assert!(chunks.iter().any(|(id, _)| id == b"VP8X"));
        assert!(chunks.iter().any(|(id, _)| id == b"EXIF"));
        let exif = chunks
            .iter()
            .find(|(id, _)| id == b"EXIF")
            .map(|(_, payload)| payload.clone())
            .unwrap();
        assert_eq!(&exif[..4], &[0x49, 0x49, 0x2A, 0x00]);
        let len = u32::from_le_bytes([exif[14], exif[15], exif[16], exif[17]]) as usize;
        let json = &exif[22..22 + len];
        let value: serde_json::Value = serde_json::from_slice(json).unwrap();
        assert_eq!(value["sticker-pack-name"], "𝗙𝗢𝗧𝗢 𝗗𝗘𝗟𝗨𝗫𝗘");
        assert_eq!(value["sticker-pack-publisher"], "Zann");
        assert_eq!(value["emojis"][0], "🤖");
        assert_eq!(value["sticker-pack-id"], "com.foto.sticker");
    }

    #[test]
    fn image_sticker_normalizes_to_512_transparent_contain() {
        let img = RgbaImage::from_fn(800, 400, |x, y| {
            if x < 200 && y < 100 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        });
        let mut encoded = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut encoded),
                image::ImageOutputFormat::Png,
            )
            .unwrap();
        let out = gambar_ke_stiker_webp(&encoded, &[]).unwrap();
        assert!(is_webp(&out));
        let decoded = image::load_from_memory(&out).unwrap();
        assert_eq!(decoded.dimensions(), (512, 512));
    }

    #[test]
    fn vp8l_flag_and_exif_chunk_size_are_valid() {
        let input = vp8l_riff();
        let out = tempel_metadata_stiker(&input, "P", "A", &["🤖"]).unwrap();
        let riff_size = u32::from_le_bytes([out[4], out[5], out[6], out[7]]) as usize;
        assert_eq!(riff_size + 8, out.len());
        let chunks = parse_chunks(&out).unwrap();
        let vp8x = chunks
            .iter()
            .find(|(id, _)| id == b"VP8X")
            .map(|(_, payload)| payload)
            .unwrap();
        // `Rubby-MD/lib/exif.js:187` — bit EXIF RFC 0x08; VP8L opaque tanpa alpha.
        assert_eq!(vp8x[0], 0x08);
    }

    #[test]
    fn exif_chunk_size_tidak_memuat_pad_di_dalam_payload() {
        let input = vp8l_riff();
        let out = tempel_metadata_stiker(&input, "test", "", &["🤖"]).unwrap();
        let exif = parse_chunks(&out)
            .unwrap()
            .into_iter()
            .find(|(id, _)| id == b"EXIF")
            .map(|(_, payload)| payload)
            .unwrap();
        let len = u32::from_le_bytes([exif[14], exif[15], exif[16], exif[17]]) as usize;
        assert_eq!(exif.len(), 22 + len, "pad byte harus di luar chunk");
        serde_json::from_slice::<serde_json::Value>(&exif[22..]).unwrap();
    }

    #[test]
    fn alpha_sticker_without_vp8x_sets_rfc_flag_bits() {
        let mut input = vp8l_riff();
        let mut body = Vec::new();
        let alpha = [0u8; 4];
        put_chunk(&mut body, b"ALPH", &alpha);
        body.extend_from_slice(&input[12..]);
        input.truncate(12);
        input.extend_from_slice(&body);
        input[4..8].copy_from_slice(&(4 + body.len() as u32).to_le_bytes());

        let out = tempel_metadata_stiker(&input, "P", "A", &["🤖"]).unwrap();
        let chunks = parse_chunks(&out).unwrap();
        let vp8x = chunks
            .iter()
            .find(|(id, _)| id == b"VP8X")
            .map(|(_, payload)| payload)
            .unwrap();
        assert_eq!(
            vp8x[0], 0x18,
            "EXIF 0x08 | alpha 0x10 — `Rubby-MD/lib/exif.js:197`"
        );
    }

    #[test]
    fn animated_sticker_keeps_animation_bit() {
        let mut input = vp8l_riff();
        let mut body = Vec::new();
        put_chunk(&mut body, b"VP8X", &[0x12, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        put_chunk(&mut body, b"ANIM", &[0; 6]);
        put_chunk(&mut body, b"ANMF", &[0; 16]);
        put_chunk(&mut body, b"VP8L", &[0x2f, 1, 2, 3, 4]);
        input.truncate(12);
        input.extend_from_slice(&body);
        input[4..8].copy_from_slice(&(4 + body.len() as u32).to_le_bytes());

        let out = tempel_metadata_stiker(&input, "P", "A", &["🤖"]).unwrap();
        let chunks = parse_chunks(&out).unwrap();
        let vp8x = chunks
            .iter()
            .find(|(id, _)| id == b"VP8X")
            .map(|(_, payload)| payload)
            .unwrap();
        assert_eq!(
            vp8x[0], 0x1A,
            "VP8X ffmpeg 0x12 | EXIF 0x08 — `exif.js:188`"
        );
    }

    #[test]
    fn vp8x_asli_dipertahankan_walau_riff_size_nol() {
        let mut body = Vec::new();
        let mut vp8x = vec![0x12, 0, 0, 0];
        vp8x.extend_from_slice(&[0x63, 0, 0]);
        vp8x.extend_from_slice(&[0x63, 0, 0]);
        put_chunk(&mut body, b"VP8X", &vp8x);
        put_chunk(&mut body, b"ANIM", &[0; 6]);
        put_chunk(&mut body, b"ANMF", &[0; 16]);
        put_chunk(&mut body, b"VP8L", &[0x2f, 1, 2, 3, 4]);
        let mut input = Vec::new();
        input.extend_from_slice(b"RIFF");
        input.extend_from_slice(&0u32.to_le_bytes());
        input.extend_from_slice(b"WEBP");
        input.extend_from_slice(&body);

        let out = tempel_metadata_stiker(&input, "P", "A", &["🤖"]).unwrap();
        let chunks = parse_chunks(&out).unwrap();
        let vp8x = chunks
            .iter()
            .find(|(id, _)| id == b"VP8X")
            .map(|(_, payload)| payload)
            .expect("VP8X asli harus dipertahankan");
        assert_eq!(vp8x[0], 0x1A, "flag EXIF + alpha + animasi");
        assert_eq!(&vp8x[4..10], &[0x63, 0, 0, 0x63, 0, 0]);
        assert!(chunks.iter().any(|(id, _)| id == b"ANIM"));
        assert!(chunks.iter().any(|(id, _)| id == b"ANMF"));
        assert!(chunks.iter().any(|(id, _)| id == b"VP8L"));
        assert!(chunks.iter().any(|(id, _)| id == b"EXIF"));
    }

    #[test]
    fn chunk_terakhir_tanpa_pad_tidak_dibuang() {
        let payload = [0x2f, 1, 2, 3, 4];
        let mut body = Vec::new();
        body.extend_from_slice(b"VP8L");
        body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        body.extend_from_slice(&payload);
        let mut input = Vec::new();
        input.extend_from_slice(b"RIFF");
        input.extend_from_slice(&(4 + body.len() as u32).to_le_bytes());
        input.extend_from_slice(b"WEBP");
        input.extend_from_slice(&body);

        let out = tempel_metadata_stiker(&input, "P", "A", &["🤖"]).unwrap();
        let chunks = parse_chunks(&out).unwrap();
        assert!(
            chunks.iter().any(|(id, _)| id == b"VP8L"),
            "chunk terakhir tanpa pad byte tidak boleh hilang"
        );
    }

    #[test]
    fn flag_animasi_dari_chunk_anim_ditambahkan() {
        let mut body = Vec::new();
        put_chunk(&mut body, b"VP8X", &[0x00, 0, 0, 0, 0x63, 0, 0, 0x63, 0, 0]);
        put_chunk(&mut body, b"ANIM", &[0; 6]);
        put_chunk(&mut body, b"ANMF", &[0; 16]);
        put_chunk(&mut body, b"VP8L", &[0x2f, 1, 2, 3, 4]);
        let mut input = Vec::new();
        input.extend_from_slice(b"RIFF");
        input.extend_from_slice(&(4 + body.len() as u32).to_le_bytes());
        input.extend_from_slice(b"WEBP");
        input.extend_from_slice(&body);

        let out = tempel_metadata_stiker(&input, "P", "A", &["🤖"]).unwrap();
        let chunks = parse_chunks(&out).unwrap();
        let vp8x = chunks
            .iter()
            .find(|(id, _)| id == b"VP8X")
            .map(|(_, payload)| payload)
            .unwrap();
        assert_eq!(vp8x[0] & 0x02, 0x02, "flag animasi dari ANIM/ANMF");
        assert!(chunks.iter().any(|(id, _)| id == b"ANIM"));
        assert!(chunks.iter().any(|(id, _)| id == b"ANMF"));
    }

    #[test]
    fn vp8x_pendek_tidak_membaca_dimensi_dari_chunk_berikutnya() {
        let mut body = Vec::new();
        put_chunk(&mut body, b"VP8X", &[0x00, 0, 0]);
        let bits = (10u32 - 1) | ((20u32 - 1) << 14);
        let mut vp8l = vec![0x2f];
        vp8l.extend_from_slice(&bits.to_le_bytes());
        put_chunk(&mut body, b"VP8L", &vp8l);
        let mut input = Vec::new();
        input.extend_from_slice(b"RIFF");
        input.extend_from_slice(&(4 + body.len() as u32).to_le_bytes());
        input.extend_from_slice(b"WEBP");
        input.extend_from_slice(&body);

        let out = tempel_metadata_stiker(&input, "P", "A", &["🤖"]).unwrap();
        let chunks = parse_chunks(&out).unwrap();
        let vp8x = chunks
            .iter()
            .find(|(id, _)| id == b"VP8X")
            .map(|(_, payload)| payload)
            .unwrap();
        assert_eq!(
            &vp8x[4..7],
            &[9, 0, 0],
            "lebar dari VP8L, bukan header chunk"
        );
        assert_eq!(&vp8x[7..10], &[19, 0, 0], "tinggi dari VP8L");
    }

    #[test]
    fn argumen_webp_dari_video_memakai_filter_dan_quality_yang_diberikan() {
        let args = argumen_webp_dari_video("fps=8", "3", "25", "keluar.webp");
        let vf = args
            .iter()
            .position(|a| *a == "-vf")
            .map(|i| args[i + 1])
            .expect("argumen harus punya -vf");
        let q = args
            .iter()
            .position(|a| *a == "-q:v")
            .map(|i| args[i + 1])
            .expect("argumen harus punya -q:v");
        assert_eq!(vf, "fps=8");
        assert_eq!(q, "25");
    }
}
