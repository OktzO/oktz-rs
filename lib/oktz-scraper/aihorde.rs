//! AI Horde (`aihorde.net`) image generation API.

use oktz_plugin_api::HttpError;
use serde_json::{Value, json};

pub const API: &str = "https://aihorde.net/api/v2";
pub const KLIEN_AGEN: &str = "oktz-rs:0.1";
pub const KUNCI_ANONIM: &str = "0000000000";

fn galat(pesan: impl Into<String>) -> HttpError {
    HttpError {
        message: pesan.into(),
    }
}

/// Kunci API dari `OKTZ_HORDE_KEY`, atau kunci anonim.
pub fn kunci_api() -> String {
    std::env::var("OKTZ_HORDE_KEY")
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| KUNCI_ANONIM.to_string())
}

/// Model dari `OKTZ_HORDE_MODEL`; `None` = biar Horde memilih.
pub fn model() -> Option<String> {
    std::env::var("OKTZ_HORDE_MODEL")
        .ok()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
}

/// `Buffer.from(...).toString("base64")` — abjad standar dengan padding `=`.
fn base64_encode(data: &[u8]) -> String {
    const TABEL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for blok in data.chunks(3) {
        let ambil = |i: usize| u32::from(blok.get(i).copied().unwrap_or(0));
        let n = (ambil(0) << 16) | (ambil(1) << 8) | ambil(2);
        let jumlah = match blok.len() {
            3 => 4,
            2 => 3,
            _ => 2,
        };
        for i in 0..4 {
            if i < jumlah {
                out.push(TABEL[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `Buffer.from(s, "base64").toString()` — abaikan karakter luar abjad,
/// terima base64url tanpa padding.
fn base64_deskep(s: &str) -> Vec<u8> {
    let mut nilai = 0u32;
    let mut bit = 0u32;
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        } as u32;
        nilai = (nilai << 6) | v;
        bit += 6;
        if bit >= 8 {
            bit -= 8;
            out.push(((nilai >> bit) & 0xFF) as u8);
            nilai &= (1u32 << bit) - 1;
        }
    }
    out
}

/// Sisi gambar dibatasi 1024 dan dibulatkan ke kelipatan 64 (minimal 64) —
/// ukuran yang diterima worker Stable Diffusion.
fn ukuran_dari(lebar: u32, tinggi: u32) -> (u32, u32) {
    let terbesar = lebar.max(tinggi).max(1);
    let skala = (1024.0 / f64::from(terbesar)).min(1.0);
    let bulat = |n: u32| {
        let diskala = (f64::from(n) * skala).round() as u32;
        (((diskala + 32) / 64) * 64).clamp(64, 1024)
    };
    (bulat(lebar), bulat(tinggi))
}

fn ukuran(gambar: &[u8]) -> Result<(u32, u32), HttpError> {
    let (lebar, tinggi) =
        oktz_plugin_api::gambar::dimensi(gambar).map_err(|e| galat(format!("gambar: {e}")))?;
    Ok(ukuran_dari(lebar, tinggi))
}

fn payload(gambar_b64: &str, prompt: &str, lebar: u32, tinggi: u32) -> Value {
    json!({
        "prompt": prompt,
        "params": {
            "width": lebar,
            "height": tinggi,
            "steps": 30,
            "denoising_strength": 0.65,
            "cfg_scale": 6.5,
            "sampler_name": "k_euler_a",
        },
        "source_image": gambar_b64,
        "source_processing": "img2img",
        "nsfw": true,
        "censor_nsfw": false,
        "models": model().into_iter().collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PNG 1×1 merah valid.
    fn gambar_uji() -> Vec<u8> {
        vec![
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92,
            0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ]
    }

    #[test]
    fn base64_bolak_balik() {
        assert_eq!(base64_encode(b"GAMBAR"), "R0FNQkFS");
        assert_eq!(base64_encode(b"G"), "Rw==");
        assert_eq!(base64_deskep("Rw"), b"G");
        assert_eq!(base64_deskep(&base64_encode(b"GAMBAR")), b"GAMBAR");
    }

    #[test]
    fn ukuran_dibatasi_1024_kelipatan_64() {
        assert_eq!(ukuran_dari(500, 300), (512, 320));
        assert_eq!(ukuran_dari(3000, 2000), (1024, 704));
        assert_eq!(ukuran_dari(100, 50), (128, 64));
        assert_eq!(ukuran_dari(1, 1), (64, 64));
    }

    #[test]
    fn ukuran_membaca_dimensi_gambar() {
        let png = gambar_uji();
        assert_eq!(ukuran(&png).unwrap(), (64, 64));
    }

    #[test]
    fn payload_img2img_membawa_sumber_dan_prompt() {
        let p = payload("QUJD", "jadikan anime", 512, 320);
        assert_eq!(p["source_image"], "QUJD");
        assert_eq!(p["source_processing"], "img2img");
        assert_eq!(p["prompt"], "jadikan anime");
        assert_eq!(p["params"]["width"], 512);
        assert_eq!(p["params"]["height"], 320);
        assert_eq!(p["params"]["denoising_strength"], 0.65);
        assert_eq!(p["nsfw"], true);
        assert_eq!(p["censor_nsfw"], false);
    }
}
