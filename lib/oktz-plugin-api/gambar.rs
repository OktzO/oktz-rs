//! Kemampuan gambar (padanan `sharp`) untuk oktz-plugin-api.
//!
//! Pembungkus ringan di atas crate `image` (0.24, fitur jpeg/png/webp/gif)
//! yang sudah ditambahkan orkestrator ke `Cargo.toml`. Tidak ada dependensi
//! baru. API 0.24 dipakai karena di sinilah `ImageOutputFormat` masih ada.
//!
//! Tersedia:
//!   - `sharp(data)` — buat `Gambar` dari byte gambar (jpeg/png/webp/gif).
//!   - `ubah_ukuran(w, h)` — padanan `resize(w, h)` dengan `fit: 'cover'`
//!     (potong ke tengah agar mengisi, lalu ubah ukuran) seperti sharp default.
//!   - `pas_di_dalam()` — `fit: 'inside'` terhadap ukuran terakhir dari
//!     `ubah_ukuran` (masuk tanpa melebihi sisi, rasio aspek dipertahankan).
//!   - `tanpa_memperbesar()` — `withoutEnlargement: true` terhadap ukuran
//!     terakhir (hanya memperkecil, tidak memperbesar).
//!   - `putar_otomatis()` — `rotate()` tanpa argumen (saat ini placeholder,
//!     EXIF belum diparsing).
//!   - `pastikan_alfa()` — `ensureAlpha()` (saat ini placeholder, alfa standar
//!     dari format gambar).
//!   - `skala_abu()` — `grayscale()`.
//!   - `metadata()` — lebar/tinggi/format.
//!   - `ke_jpeg(kualitas)`, `ke_png()`, `ke_webp(kualitas)` — encode ke `Vec<u8>`.
//!
//! Belum tercakup (jalan naik untuk orchestrator/plugin lain):
//!   - komposit gambar (overlap/blend).
//!   - ekstensi metode baru di luar yang tercantum di atas.
//!   - GIF animasi (hanya frame pertama dibaca).
//!   - putar dengan sudut bebas (hanya `putar_otomatis` tanpa argumen).
//!   - kernel resize `nearest` (hanya filter default image).
//!
//! Komentar dalam bahasa Indonesia. Tidak ada huruf CJK.

use image::imageops::FilterType;
use image::io::Reader as ImageReader;
use image::{GenericImageView, ImageFormat, ImageOutputFormat};
use std::io::Cursor;

/// Batas decode = default `limitInputPixels` sharp (16383²). Semua titik
/// `sharp(buffer)` JS memakai default ini; satu-satunya pengecualian
/// `.topixel` (`topixel.js:27`, `limitInputPixels: false`) tidak lewat
/// helper ini.
pub(crate) const BATAS_PX: u64 = 268_402_689;

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn lewat_batas_px(lebar: u32, tinggi: u32) -> bool {
    (lebar as u64).saturating_mul(tinggi as u64) > BATAS_PX
}

/// Batas decode jalur thumbnail (32×32 hasil akhir). 4096² RGBA = 64 MB
/// sudah cukup untuk gambar apa pun yang pantas jadi thumbnail; 16383²
/// (batas plugin) = 1 GB, tidak sepadan.
pub(crate) const BATAS_THUMB_PX: u64 = 4096 * 4096;

fn cek_batas_dgn(data: &[u8], batas: u64) -> Result<(), String> {
    let dim = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok());
    let Some((lebar, tinggi)) = dim else {
        return Ok(());
    };
    if (lebar as u64).saturating_mul(tinggi as u64) > batas {
        return Err(format!(
            "dimensi {lebar}x{tinggi} melebihi batas {batas} piksel"
        ));
    }
    Ok(())
}

/// Tolak gambar di atas batas piksel SEBELUM decode (baca header saja).
/// Header yang tak terbaca diteruskan — biarkan decode menolaknya, supaya
/// pesan error tetap milik titik pemanggil (tidak berubah).
pub(crate) fn cek_batas(data: &[u8]) -> Result<(), String> {
    cek_batas_dgn(data, BATAS_PX)
}

/// Lebar yang diminta saat decode JPEG berukuran besar. `jpeg-decoder`
/// memakai kelipatan 1/8, jadi 512 menjamin hasil masih ≥ 320 px untuk
/// thumbnail link-preview tanpa menahan piksel penuh di RAM.
const SISI_THUMB_SKALA: u16 = 512;

/// Dimensi asli dari header gambar — tanpa decode piksel.
pub fn dimensi(data: &[u8]) -> Result<(u32, u32), String> {
    ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| format!("tidak bisa mendeteksi format gambar: {e}"))?
        .into_dimensions()
        .map_err(|e| format!("tidak bisa membaca dimensi gambar: {e}"))
}

/// [`sharp`] dengan batas [`BATAS_THUMB_PX`] — hanya untuk jalur thumbnail.
///
/// JPEG di atas batas tetap bisa dijadikan thumbnail: decoder diminta
/// mengecilkan saat decode (1/2–1/8), bukan menolak seluruh gambar.
pub fn sharp_thumbnail(data: &[u8]) -> Result<Gambar, String> {
    let jpeg = image::guess_format(data).ok() == Some(ImageFormat::Jpeg);
    let terlalu_besar = dimensi(data)
        .map(|(lebar, tinggi)| (lebar as u64) * (tinggi as u64) > BATAS_THUMB_PX)
        .unwrap_or(false);
    if jpeg && terlalu_besar {
        return jpeg_skala(data);
    }
    sharp_dgn(data, BATAS_THUMB_PX)
}

fn jpeg_skala(data: &[u8]) -> Result<Gambar, String> {
    use image::{ColorType, DynamicImage, ImageBuffer, ImageDecoder, Luma, Rgb};

    let mut decoder = image::codecs::jpeg::JpegDecoder::new(Cursor::new(data))
        .map_err(|e| format!("tidak bisa mendecode gambar: {e}"))?;
    let (lebar, tinggi) = decoder
        .scale(SISI_THUMB_SKALA, SISI_THUMB_SKALA)
        .map_err(|e| format!("tidak bisa mengecilkan JPEG: {e}"))?;
    let warna = decoder.color_type();
    let total = usize::try_from(decoder.total_bytes())
        .map_err(|_| "ukuran piksel JPEG melebihi address space".to_string())?;
    if total as u64 > BATAS_THUMB_PX * 3 {
        return Err(format!("hasil skala JPEG terlalu besar: {total} bytes"));
    }
    let mut piksel = vec![0u8; total];
    decoder
        .read_image(&mut piksel)
        .map_err(|e| format!("tidak bisa mendecode gambar: {e}"))?;
    let gagal = || "buffer JPEG tidak cocok dengan dimensinya".to_string();
    let dinamis = match warna {
        ColorType::L8 => DynamicImage::ImageLuma8(
            ImageBuffer::<Luma<u8>, _>::from_raw(u32::from(lebar), u32::from(tinggi), piksel)
                .ok_or_else(gagal)?,
        ),
        ColorType::Rgb8 => DynamicImage::ImageRgb8(
            ImageBuffer::<Rgb<u8>, _>::from_raw(u32::from(lebar), u32::from(tinggi), piksel)
                .ok_or_else(gagal)?,
        ),
        _ => {
            return Err(format!(
                "format piksel JPEG {warna:?} tidak didukung thumbnail"
            ));
        }
    };
    Ok(Gambar {
        dinamis,
        format: "jpeg".to_string(),
        target: None,
    })
}

/// Padanan `sharp(data)`.
///
/// Mengembalikan `Err` bila `data` bukan berkas gambar yang dikenali
/// (jpeg/png/webp/gif), bukan `panic`.
pub fn sharp(data: &[u8]) -> Result<Gambar, String> {
    sharp_dgn(data, BATAS_PX)
}

fn sharp_dgn(data: &[u8], batas: u64) -> Result<Gambar, String> {
    let cursor = Cursor::new(data);
    let reader = ImageReader::new(cursor)
        .with_guessed_format()
        .map_err(|e| format!("tidak bisa mendeteksi format gambar: {e}"))?;
    // Nama format mengikuti sharp().metadata().format (huruf kecil, tanpa
    // titik), bukan Debug enum.
    let format = match reader.format() {
        Some(ImageFormat::Jpeg) => "jpeg",
        Some(ImageFormat::Png) => "png",
        Some(ImageFormat::WebP) => "webp",
        Some(ImageFormat::Gif) => "gif",
        _ => "unknown",
    }
    .to_string();
    cek_batas_dgn(data, batas).map_err(|e| format!("tidak bisa mendecode gambar: {e}"))?;
    let gambar = reader
        .decode()
        .map_err(|e| format!("tidak bisa mendecode gambar: {e}"))?;
    Ok(Gambar {
        dinamis: gambar,
        format,
        target: None,
    })
}

/// Metadata gambar.
pub struct MetadataGambar {
    pub lebar: u32,
    pub tinggi: u32,
    pub format: String,
}

/// Gambar yang dapat dirantai (padanan instance `sharp`).
pub struct Gambar {
    dinamis: image::DynamicImage,
    format: String,
    /// Ukuran target terakhir yang diatur oleh `ubah_ukuran`, digunakan oleh
    /// `pas_di_dalam` dan `tanpa_memperbesar`.
    target: Option<(u32, u32)>,
}

impl Gambar {
    /// `resize(w, h)` — default `fit: 'cover'` seperti sharp.
    pub fn ubah_ukuran(mut self, lebar: u32, tinggi: u32) -> Self {
        let (lebar_sumber, tinggi_sumber) = self.dinamis.dimensions();
        if lebar == 0 || tinggi == 0 || lebar_sumber == 0 || tinggi_sumber == 0 {
            self.target = Some((lebar, tinggi));
            return self;
        }
        let rasio_target = lebar as f32 / tinggi as f32;
        let rasio_sumber = lebar_sumber as f32 / tinggi_sumber as f32;

        // Gunakan tampilan `SubImage` langsung ke `resize` tanpa `.to_image()`
        // agar tidak mengalokasikan salinan penuh RGBA kedua di RAM.
        let hasil = if rasio_sumber > rasio_target {
            // sumber lebih lebar relatif target: potong sisi kiri-kanan.
            let baru_lebar = ((tinggi_sumber as f32 * rasio_target) as u32)
                .clamp(1, lebar_sumber);
            let x = (lebar_sumber.saturating_sub(baru_lebar)) / 2;
            let view = image::imageops::crop_imm(&self.dinamis, x, 0, baru_lebar, tinggi_sumber);
            image::imageops::resize(&*view, lebar, tinggi, FilterType::Triangle)
        } else {
            // sumber lebih tinggi relatif target: potong atas-bawah.
            let baru_tinggi = ((lebar_sumber as f32 / rasio_target) as u32)
                .clamp(1, tinggi_sumber);
            let y = (tinggi_sumber.saturating_sub(baru_tinggi)) / 2;
            let view = image::imageops::crop_imm(&self.dinamis, 0, y, lebar_sumber, baru_tinggi);
            image::imageops::resize(&*view, lebar, tinggi, FilterType::Triangle)
        };

        self.dinamis = image::DynamicImage::ImageRgba8(hasil);
        self.target = Some((lebar, tinggi));
        self
    }

    /// `resize(w, h, { fit: 'inside' })` — masuk tanpa melebihi sisi.
    pub fn pas_di_dalam(mut self) -> Self {
        if let Some((target_lebar, target_tinggi)) = self.target {
            let (lebar_sumber, tinggi_sumber) = self.dinamis.dimensions();
            let skala = (target_lebar as f32 / lebar_sumber as f32)
                .min(target_tinggi as f32 / tinggi_sumber as f32);
            let baru_lebar = (lebar_sumber as f32 * skala) as u32;
            let baru_tinggi = (tinggi_sumber as f32 * skala) as u32;
            self.dinamis = image::DynamicImage::ImageRgba8(image::imageops::resize(
                &self.dinamis,
                baru_lebar,
                baru_tinggi,
                FilterType::Triangle,
            ));
        }
        self
    }

    /// `withoutEnlargement: true` (hanya memperkecil, tidak memperbesar).
    pub fn tanpa_memperbesar(mut self) -> Self {
        if let Some((target_lebar, target_tinggi)) = self.target {
            let (lebar_sumber, tinggi_sumber) = self.dinamis.dimensions();
            if lebar_sumber <= target_lebar && tinggi_sumber <= target_tinggi {
                return self;
            }
            let skala = (target_lebar as f32 / lebar_sumber as f32)
                .min(target_tinggi as f32 / tinggi_sumber as f32);
            let baru_lebar = (lebar_sumber as f32 * skala) as u32;
            let baru_tinggi = (tinggi_sumber as f32 * skala) as u32;
            self.dinamis = image::DynamicImage::ImageRgba8(image::imageops::resize(
                &self.dinamis,
                baru_lebar,
                baru_tinggi,
                FilterType::Triangle,
            ));
        }
        self
    }

    /// `rotate()` tanpa argumen — putar menurut EXIF.
    ///
    /// Saat ini placeholder: EXIF belum diparsing, mengembalikan `self` tanpa
    /// perubahan. Jalan naik: tambah parsing EXIF orientation.
    pub fn putar_otomatis(self) -> Self {
        self
    }

    /// `ensureAlpha()` — pastikan kanal alfa ada.
    ///
    /// Saat ini placeholder: alfa standar dari format gambar, mengembalikan
    /// `self` tanpa perubahan. Jalan naik: konversi ke RGBA bila belum ada.
    pub fn pastikan_alfa(self) -> Self {
        self
    }

    /// `grayscale()` — ubah ke skala abu-abu.
    pub fn skala_abu(mut self) -> Self {
        self.dinamis = image::DynamicImage::ImageLuma8(image::imageops::grayscale(&self.dinamis));
        self
    }

    pub fn metadata(&self) -> MetadataGambar {
        let (lebar, tinggi) = self.dinamis.dimensions();
        MetadataGambar {
            lebar,
            tinggi,
            format: self.format.clone(),
        }
    }

    pub fn ke_jpeg(self, kualitas: u8) -> Result<Vec<u8>, String> {
        // image 0.24 menulis lewat Seek, jadi pakai Cursor.
        let mut buf = Cursor::new(Vec::new());
        self.dinamis
            .write_to(&mut buf, ImageOutputFormat::Jpeg(kualitas))
            .map_err(|e| format!("gagal encode jpeg: {e}"))?;
        Ok(buf.into_inner())
    }

    pub fn ke_png(self) -> Result<Vec<u8>, String> {
        let mut buf = Cursor::new(Vec::new());
        self.dinamis
            .write_to(&mut buf, ImageOutputFormat::Png)
            .map_err(|e| format!("gagal encode png: {e}"))?;
        Ok(buf.into_inner())
    }

    /// sharp().webp({ quality }) — crate image 0.24 tidak menerima
    /// kualitas untuk WebP, jadi kualitas sengaja diabaikan. ponytail:
    /// pindah ke encoder webp lain kalau kualitas benar-benar harus diatur.
    pub fn ke_webp(self, _kualitas: u8) -> Result<Vec<u8>, String> {
        let mut buf = Cursor::new(Vec::new());
        self.dinamis
            .write_to(&mut buf, ImageOutputFormat::WebP)
            .map_err(|e| format!("gagal encode webp: {e}"))?;
        Ok(buf.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buat_png_lebar_tinggi(lebar: u32, tinggi: u32) -> Vec<u8> {
        let rgb = image::RgbImage::new(lebar, tinggi);
        let mut buf = Cursor::new(Vec::new());
        rgb.write_to(&mut buf, ImageOutputFormat::Png).unwrap();
        buf.into_inner()
    }

    #[test]
    fn dimensi_di_atas_batas_ditolak() {
        assert!(lewat_batas_px(16384, 16384));
        assert!(lewat_batas_px(u32::MAX, 2));
    }

    #[test]
    fn dimensi_persis_batas_lolos() {
        // sharp: "exceeds pixel limit" = > batas, bukan >= — 16383² lolos.
        assert!(!lewat_batas_px(16383, 16383));
        assert!(!lewat_batas_px(0, 0));
    }

    #[test]
    fn jpeg_raksasa_ditolak_sebelum_decode() {
        // SOF0 40000x40000: header valid, decode tidak sampai jalan.
        let d = vec![
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x9C, 0x40, 0x9C, 0x40, 0x01, 0x01, 0x11,
            0x00,
        ];
        let Err(e) = sharp(&d) else {
            panic!("harus ditolak");
        };
        assert!(e.contains("melebihi batas"), "pesan: {e}");
    }

    #[test]
    fn dimensi_dibaca_dari_header_tanpa_decode() {
        // SOF0 5000x4000 (20 MP) — di atas batas thumbnail, tapi header
        // dimensi tetap harus terbaca supaya `imageMessage.width/height`
        // tidak kosong (klien WA merender kotak abu-abu tanpa itu).
        let d = vec![
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x0F, 0xA0, 0x13, 0x88, 0x01, 0x01, 0x11,
            0x00,
        ];
        assert_eq!(dimensi(&d).unwrap(), (5000, 4000));
    }

    #[test]
    fn thumbnail_jpeg_di_atas_batas_tetap_decode() {
        let rgb = image::RgbImage::from_fn(4200, 4000, |x, y| {
            image::Rgb([
                (x % 256) as u8,
                ((x / 4 + y / 4) % 256) as u8,
                (y % 256) as u8,
            ])
        });
        let mut buf = Cursor::new(Vec::new());
        rgb.write_to(&mut buf, ImageOutputFormat::Jpeg(80)).unwrap();
        let jpeg = buf.into_inner();

        let gambar = sharp_thumbnail(&jpeg).expect("JPEG besar harus tetap bisa di-thumbnail");
        let meta = gambar.metadata();
        assert!(
            meta.lebar < 4200 && meta.tinggi < 4000,
            "{}x{}",
            meta.lebar,
            meta.tinggi
        );
        assert!(
            (meta.lebar as f32 / meta.tinggi as f32 - 1.05).abs() < 0.02,
            "rasio berubah: {}x{}",
            meta.lebar,
            meta.tinggi
        );
        assert!(!gambar.ke_jpeg(50).unwrap().is_empty());
    }

    #[test]
    fn sharp_resize_hasil_300x170() {
        let data = buat_png_lebar_tinggi(600, 400);
        let gambar = sharp(&data).unwrap().ubah_ukuran(300, 170);
        let meta = gambar.metadata();
        assert_eq!(meta.lebar, 300);
        assert_eq!(meta.tinggi, 170);
    }

    #[test]
    fn pas_di_dalam_tidak_melebihi() {
        let data = buat_png_lebar_tinggi(800, 200);
        let gambar = sharp(&data).unwrap().ubah_ukuran(300, 170).pas_di_dalam();
        let meta = gambar.metadata();
        assert!(meta.lebar <= 300);
        assert!(meta.tinggi <= 170);
    }

    #[test]
    fn ke_png_bisa_dibaca_ulang() {
        let data = buat_png_lebar_tinggi(50, 50);
        let encoded = sharp(&data).unwrap().ke_png().unwrap();
        let _ = sharp(&encoded).unwrap();
    }

    #[test]
    fn sharp_byte_sampah_err_bukan_panic() {
        let hasil = sharp(b"bukan gambar");
        assert!(hasil.is_err());
    }
}
