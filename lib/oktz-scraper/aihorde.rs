//! AI Horde (`aihorde.net`) image generation API.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet, HttpResponse};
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

/// UA browser: `ureq` bawaan mudah ditolak Cloudflare di depan aihorde.net.
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// Percobaan ulang setelah 429; kunci anonim dipakai bersama semua klien
/// sehingga batas konkurensi anonim sering penuh sesaat.
const BATAS_429: u32 = 4;
const JEDA_429_MS: u64 = 2_000;
const MAKS_JEDA_429_MS: u64 = 15_000;

fn pesan_error(res: &HttpResponse) -> String {
    let nilai = serde_json::from_slice::<Value>(res.body.bytes()).ok();
    let pesan = nilai
        .as_ref()
        .and_then(|v| v.get("message").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("HTTP {}", res.status));
    let kode = nilai
        .as_ref()
        .and_then(|v| v.get("rc").and_then(Value::as_str))
        .filter(|s| !s.is_empty());
    match kode {
        Some(rc) => format!("AI Horde: {pesan} ({rc})"),
        None => format!("AI Horde: {pesan}"),
    }
}

fn jeda_429(res: &HttpResponse, bawaan: u64) -> u64 {
    res.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
        .and_then(|(_, v)| v.trim().parse::<u64>().ok())
        .map(|detik| detik.saturating_mul(1_000))
        .unwrap_or(bawaan)
        .min(MAKS_JEDA_429_MS)
}

/// Kirim dengan UA browser; ulangi 429 dengan backoff + `Retry-After`.
fn kirim(http: &dyn HttpGet, req: HttpCall, tidur: &dyn Fn(u64)) -> Result<Value, HttpError> {
    let req = req.header("user-agent", UA);
    let mut jeda = JEDA_429_MS;
    for percobaan in 1..=BATAS_429 {
        let res = http.call(&req)?;
        if res.status < 400 {
            return Ok(res.json().unwrap_or(Value::Null));
        }
        let pesan = pesan_error(&res);
        if res.status != 429 || percobaan == BATAS_429 {
            return Err(galat(pesan));
        }
        tidur(jeda_429(&res, jeda));
        jeda = jeda.saturating_mul(2).min(MAKS_JEDA_429_MS);
    }
    Err(galat("AI Horde: terlalu banyak permintaan"))
}

/// Satu poll tiap 3 detik, maksimal 40 poll (≈120 detik).
const JEDA_POLL_MS: u64 = 3_000;
const BATAS_POLL: u32 = 40;

/// Edit `gambar` dengan `prompt` lewat AI Horde img2img.
pub fn img2img(http: &dyn HttpGet, gambar: &[u8], prompt: &str) -> Result<Vec<u8>, HttpError> {
    let tidur = |ms: u64| std::thread::sleep(std::time::Duration::from_millis(ms));
    img2img_dengan(http, gambar, prompt, &tidur, BATAS_POLL)
}

fn ambil_hasil(
    http: &dyn HttpGet,
    id: &str,
    tidur: &dyn Fn(u64),
    batas: u32,
) -> Result<Vec<u8>, HttpError> {
    let mut selesai = false;
    for i in 0..batas {
        let cek = kirim(
            http,
            HttpCall::get(format!("{API}/generate/check/{id}")),
            tidur,
        )?;
        if cek.get("faulted").and_then(Value::as_bool) == Some(true) {
            return Err(galat("AI Horde: generasi gagal"));
        }
        if cek.get("done").and_then(Value::as_bool) == Some(true) {
            selesai = true;
            break;
        }
        if i + 1 < batas {
            tidur(JEDA_POLL_MS);
        }
    }
    if !selesai {
        return Err(galat("AI Horde: waktu habis"));
    }

    let status = kirim(
        http,
        HttpCall::get(format!("{API}/generate/status/{id}")),
        tidur,
    )?;
    if status.get("faulted").and_then(Value::as_bool) == Some(true) {
        return Err(galat("AI Horde: generasi gagal"));
    }
    let img = status
        .pointer("/generations/0/img")
        .and_then(Value::as_str)
        .unwrap_or("");
    let hasil = base64_deskep(img);
    if hasil.is_empty() {
        return Err(galat("AI Horde: hasil gambar kosong"));
    }
    oktz_plugin_api::gambar::dimensi(&hasil)
        .map_err(|e| galat(format!("AI Horde: hasil bukan gambar: {e}")))?;
    Ok(hasil)
}

fn img2img_dengan(
    http: &dyn HttpGet,
    gambar: &[u8],
    prompt: &str,
    tidur: &dyn Fn(u64),
    batas: u32,
) -> Result<Vec<u8>, HttpError> {
    let (lebar, tinggi) = ukuran(gambar)?;
    let webp = oktz_plugin_api::gambar::sharp(gambar)
        .and_then(|g| g.ubah_ukuran(lebar, tinggi).ke_webp(90))
        .map_err(|e| galat(format!("gambar: {e}")))?;
    let badan = payload(&base64_encode(&webp), prompt, lebar, tinggi);
    let res = kirim(
        http,
        HttpCall::post(format!("{API}/generate/async"))
            .header("apikey", kunci_api())
            .header("Client-Agent", KLIEN_AGEN)
            .json(&badan),
        tidur,
    )?;
    let id = res
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| galat("AI Horde: id permintaan kosong"))?
        .to_string();

    // Job yang sudah masuk antrean harus dibatalkan pada SEMUA jalur error,
    // bukan hanya saat waktu habis: kalau tidak, slot antrean + kudos hangus.
    let hasil = ambil_hasil(http, &id, tidur, batas);
    if hasil.is_err() {
        let _ = http.call(
            &HttpCall::new(
                oktz_plugin_api::HttpMethod::Delete,
                format!("{API}/generate/status/{id}"),
            )
            .header("user-agent", UA),
        );
    }
    hasil
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpCall, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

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

    /// `(method url, headers, body)` tiap request.
    type Request = (String, Vec<(String, String)>, String);

    #[derive(Debug)]
    struct Stub {
        balasan: Mutex<std::collections::VecDeque<(u16, String)>>,
        seen: Mutex<Vec<Request>>,
    }

    impl Stub {
        fn urutan(daftar: Vec<(u16, &str)>) -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Mutex::new(
                    daftar
                        .into_iter()
                        .map(|(s, t)| (s, t.to_string()))
                        .collect(),
                ),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for Stub {
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            let body = req
                .body
                .as_ref()
                .map(|b| String::from_utf8_lossy(b.bytes()).to_string())
                .unwrap_or_default();
            self.seen.lock().unwrap().push((
                format!("{} {}", req.method.as_str(), req.url),
                req.headers.clone(),
                body,
            ));
            let (status, teks) = self
                .balasan
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or((500, "{}".to_string()));
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(teks.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
    }

    fn tanpa_tidur(_: u64) {}

    /// PNG 1×1 yang sama dengan [`gambar_uji`], sebagai base64.
    const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";

    #[test]
    fn img2img_mengirim_payload_dan_mengambil_hasil() {
        let balasan = format!(r#"{{"generations":[{{"img":"{PNG_B64}"}}]}}"#);
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, &balasan),
        ]);
        let hasil = img2img_dengan(&*http, &gambar_uji(), "anime", &tanpa_tidur, 5).unwrap();
        assert_eq!(hasil, gambar_uji());
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(seen[0].0.contains("/generate/async"), "{}", seen[0].0);
        assert!(
            seen[0]
                .1
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("apikey")),
            "header apikey: {:?}",
            seen[0].1
        );
        assert!(seen[0].2.contains("\"source_processing\":\"img2img\""));
        assert!(seen[0].2.contains("\"source_image\""));
        assert!(seen[1].0.contains("/generate/check/abc"));
        assert!(seen[2].0.contains("/generate/status/abc"));
    }

    #[test]
    fn sumber_disesuaikan_ke_ukuran_param() {
        let balasan = format!(r#"{{"generations":[{{"img":"{PNG_B64}"}}]}}"#);
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, &balasan),
        ]);
        img2img_dengan(&*http, &gambar_uji(), "anime", &tanpa_tidur, 5).unwrap();
        let seen = http.seen.lock().unwrap();
        let body: Value = serde_json::from_str(&seen[0].2).unwrap();
        let sumber = base64_deskep(body["source_image"].as_str().unwrap());
        assert_eq!(
            oktz_plugin_api::gambar::dimensi(&sumber).unwrap(),
            (64, 64),
            "sumber harus ikut ukuran params"
        );
    }

    #[test]
    fn img_bukan_gambar_menjadi_error() {
        // "YWJj" = b"abc": base64 sah, tapi bukan berkas gambar.
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, r#"{"generations":[{"img":"YWJj"}]}"#),
        ]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
    }

    #[test]
    fn retry_429_berulang_lalu_sukses() {
        let balasan = format!(r#"{{"generations":[{{"img":"{PNG_B64}"}}]}}"#);
        let http = Stub::urutan(vec![
            (429, "{}"),
            (429, r#"{"message":"Queue full","rc":"TooManyPrompts"}"#),
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, &balasan),
        ]);
        let hasil = img2img_dengan(&*http, &gambar_uji(), "anime", &tanpa_tidur, 5).unwrap();
        assert_eq!(hasil, gambar_uji());
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 5, "{seen:?}");
        assert_eq!(seen[0].0, seen[2].0, "retry ke URL yang sama");
    }

    #[test]
    fn jeda_429_hormati_retry_after_dan_dibatasi() {
        let res = |retry: Option<&str>| HttpResponse {
            status: 429,
            body: HttpBody::Bytes {
                data: Arc::from(&b"{}"[..]),
                mimetype: None,
            },
            headers: retry
                .map(|v| vec![("Retry-After".to_string(), v.to_string())])
                .unwrap_or_default(),
        };
        assert_eq!(jeda_429(&res(None), 2_000), 2_000);
        assert_eq!(jeda_429(&res(Some("7")), 2_000), 7_000);
        assert_eq!(jeda_429(&res(Some("9999")), 2_000), MAKS_JEDA_429_MS);
    }

    #[test]
    fn batas_429_terlampaui_menjadi_error() {
        let daftar = (0..BATAS_429).map(|_| (429, "{}")).collect();
        let http = Stub::urutan(daftar);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
        assert_eq!(http.seen.lock().unwrap().len(), BATAS_429 as usize);
    }

    #[test]
    fn gagal_poll_membatalkan() {
        let http = Stub::urutan(vec![(200, r#"{"id":"abc"}"#), (500, "{}")]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
        let seen = http.seen.lock().unwrap();
        assert!(
            seen.iter()
                .any(|(m, _, _)| m.starts_with("DELETE") && m.contains("/generate/status/abc")),
            "{seen:?}"
        );
    }

    #[test]
    fn tanpa_id_menjadi_error() {
        let http = Stub::urutan(vec![(200, "{}")]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
    }

    #[test]
    fn faulted_di_check_menjadi_error() {
        let http = Stub::urutan(vec![(200, r#"{"id":"abc"}"#), (200, r#"{"faulted":true}"#)]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
    }

    #[test]
    fn faulted_di_status_menjadi_error() {
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, r#"{"faulted":true}"#),
        ]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
    }

    #[test]
    fn hasil_kosong_menjadi_error() {
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, r#"{"generations":[{"img":""}]}"#),
        ]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
    }

    #[test]
    fn gambar_bukan_media_menjadi_error_tanpa_jaringan() {
        let http = Stub::urutan(Vec::new());
        assert!(img2img_dengan(&*http, b"bukan gambar", "x", &tanpa_tidur, 3).is_err());
        assert!(
            http.seen.lock().unwrap().is_empty(),
            "tidak boleh ada request"
        );
    }

    #[test]
    fn waktu_habis_membatalkan() {
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":false}"#),
            (200, r#"{"done":false}"#),
        ]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 2).is_err());
        let seen = http.seen.lock().unwrap();
        assert!(
            seen.iter()
                .any(|(m, _, _)| m.starts_with("DELETE") && m.contains("/generate/status/abc")),
            "{seen:?}"
        );
    }
}
