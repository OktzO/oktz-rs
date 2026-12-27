//! API `apiii-xrina.my.id` — pengganti provider yang sudah mati.
//!
//! Diperiksa 2026-11-15 (HTTP live):
//!   TikWM (`tikwm.com/api`) 403, `api.nexray.eu.cc/random/anime` 500,
//!   `api.nexray.web.id/api/search/pinterest` 404,
//!   `ihancer.com/api/enhance` 500, `kyzznekoo.zone.id/api/img/v2/nanobanana` 404.
//! Semua route di bawah ini dibaca dari `openapi.json` (365 route) dan sudah
//! dites satu per satu; `/ai-image/*` memulangkan byte gambar langsung.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Value, json};

use crate::common::encode_uri_component;

pub const BASE: &str = "https://apiii-xrina.my.id";

/// UA browser — Cloudflare di depan API menolak klien tanpa UA.
const UA: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36";

fn ambil(http: &dyn HttpGet, jalur: &str) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
    ambil_ms(http, jalur, None)
}

fn ambil_ms(
    http: &dyn HttpGet,
    jalur: &str,
    timeout_ms: Option<u64>,
) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
    let mut call = HttpCall::get(format!("{BASE}{jalur}")).header("User-Agent", UA);
    if let Some(ms) = timeout_ms {
        call = call.with_timeout(ms);
    }
    let res = http.call(&call)?;
    if !(200..300).contains(&res.status) {
        return Err(HttpError {
            message: format!("rinn {} untuk {}", res.status, jalur),
        });
    }
    Ok(res)
}

fn json(http: &dyn HttpGet, jalur: &str) -> Result<Value, HttpError> {
    let res = ambil(http, jalur)?;
    let data = res.json().unwrap_or(Value::Null);
    // Semua route memakai amplop `{ status, creator, data }`; `status: false`
    // membawa penjelasan di `message`.
    if data.get("status").and_then(Value::as_bool) != Some(true) {
        let pesan = data
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("rinn: status false");
        return Err(HttpError {
            message: pesan.to_string(),
        });
    }
    Ok(data)
}

fn bytes(http: &dyn HttpGet, jalur: &str) -> Result<Vec<u8>, HttpError> {
    bytes_ms(http, jalur, None)
}

fn bytes_ms(
    http: &dyn HttpGet,
    jalur: &str,
    timeout_ms: Option<u64>,
) -> Result<Vec<u8>, HttpError> {
    let res = ambil_ms(http, jalur, timeout_ms)?;
    let data = res.body.bytes().to_vec();
    if data.is_empty() {
        return Err(HttpError {
            message: format!("rinn: hasil kosong dari {jalur}"),
        });
    }
    Ok(data)
}

fn teks(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// `ttdown` versi `apiii-xrina`: `/download/tiktok2`.
///
/// Bentuk keluaran disamakan dengan [`crate::tiktok::ttdown`] supaya
/// `download/tiktok.rs` dan `download/ttmp3.rs` tidak perlu tahu providernya:
/// `downloads[]` dengan `type` = `nowatermark` / `watermark` / `mp3` / `photo`.
///
/// Tipe dibaca dari `medias[].type` yang dilaporkan host — bukan ditebak dari
/// `duration`, cara lama yang membuat foto slide bisa dikirim sebagai video.
pub fn tiktok(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let data = json(
        http,
        &format!("/download/tiktok2?url={}", encode_uri_component(url)),
    )?;
    let d = data.get("data").cloned().unwrap_or(Value::Null);

    let mut downloads: Vec<Value> = Vec::new();
    let mut sudah_video = false;
    let mut ada_image = false;
    let mut alamat_video = String::new();
    for m in d
        .get("medias")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let tipe = m.get("type").and_then(Value::as_str).unwrap_or_default();
        let alamat = m.get("url").and_then(Value::as_str).unwrap_or_default();
        if alamat.is_empty() {
            continue;
        }
        match tipe {
            "video" => {
                if sudah_video {
                    continue;
                }
                sudah_video = true;
                alamat_video = alamat.to_string();
            }
            "audio" => {
                downloads.push(json!({ "type": "mp3", "label": "Audio MP3", "url": alamat }));
            }
            "image" | "photo" | "images" => {
                ada_image = true;
                downloads.push(json!({ "type": "photo", "label": "Photo", "url": alamat }));
            }
            _ => {}
        }
    }
    // Ada gambar = post foto: entri "video"-nya mp4 slideshow, bukan video
    // asli. Foto dikirim sebagai video tampil rusak/foto-live di WA, jadi
    // unduhan videonya dibuang.
    if ada_image && sudah_video {
        sudah_video = false;
        alamat_video.clear();
    }
    if sudah_video {
        downloads.insert(
            0,
            json!({ "type": "nowatermark", "label": "Video", "url": alamat_video }),
        );
    }

    if downloads.is_empty() {
        return Err(HttpError {
            message: "rinn tiktok: tidak ada media".to_string(),
        });
    }

    let stats = d.get("statistics").cloned().unwrap_or(Value::Null);
    let stat = |kunci: &str| {
        stats
            .get(kunci)
            .map(|v| teks(Some(v)))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "-".to_string())
    };
    let durasi = teks(d.get("duration"));
    let avatar = teks(d.get("author").and_then(|a| a.get("avatar")));

    Ok(json!({
        "_provider": "rinn",
        "title": teks(d.get("title")),
        "author": {
            "username": teks(d.get("author").and_then(|a| a.get("nickname"))),
            "fullname": teks(d.get("author").and_then(|a| a.get("username"))),
            "nickname": teks(d.get("author").and_then(|a| a.get("nickname"))),
            "avatar": if avatar.is_empty() { Value::Null } else { Value::String(avatar) },
        },
        "music_info": { "title": "-", "author": "-" },
        "duration": durasi.clone(),
        "durations": if sudah_video { 1 } else { 0 },
        "taken_at": "-",
        "region": "-",
        "stats": {
            "views": "-",
            "likes": stat("likes"),
            "comment": stat("comments"),
            "share": stat("shares"),
            "download": "-",
        },
        "cover": Value::Null,
        "downloads": downloads,
    }))
}

/// `/search/pinterest?q=&limit=` → URL gambar. `limit` hanya menerima
/// 5/10/15/20/30, jadi nilainya dipaksa ke salah satu itu. Host kini
/// mengirim field `url` (bentuk lama `image` tetap diterima).
pub fn pinterest(http: &dyn HttpGet, q: &str, limit: u32) -> Result<Vec<String>, HttpError> {
    let limit = match limit {
        0..=5 => 5,
        6..=10 => 10,
        11..=15 => 15,
        16..=20 => 20,
        _ => 30,
    };
    let data = json(
        http,
        &format!(
            "/search/pinterest?q={}&limit={limit}",
            encode_uri_component(q)
        ),
    )?;
    Ok(data
        .get("data")
        .and_then(Value::as_array)
        .map(|pins| {
            pins.iter()
                .filter_map(|p| {
                    p.get("image")
                        .or_else(|| p.get("url"))
                        .and_then(Value::as_str)
                })
                .filter(|u| u.starts_with("http"))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default())
}

/// Timeout route AI edit. Generasi gambar makan 15-40 detik, jauh di atas
/// timeout global 20 detik; tanpa ini request sehat pun diputus di tengah.
const TIMEOUT_AI_MS: u64 = 90_000;

/// Edit gambar Nano Banana → byte gambar hasil.
///
/// `/ai-image/nanobanana` sering balas 500 dari providernya (mati sejak
/// 2026-11-21); `/ai-image/notegpt-nano` melayani model yang sama dan hidup.
/// Route dicoba berurutan, pola sama seperti [`hd`].
pub fn nanobanana(http: &dyn HttpGet, image_url: &str, prompt: &str) -> Result<Vec<u8>, HttpError> {
    let enc = encode_uri_component(image_url);
    let p = encode_uri_component(prompt);
    let jalur = [
        format!("/ai-image/notegpt-nano?image={enc}&prompt={p}"),
        format!("/ai-image/nanobanana?image={enc}&prompt={p}"),
    ];
    let mut terakhir = HttpError {
        message: "rinn: semua route nanobanana gagal".to_string(),
    };
    for j in jalur {
        match bytes_ms(http, &j, Some(TIMEOUT_AI_MS)) {
            Ok(data) => return Ok(data),
            Err(e) => terakhir = e,
        }
    }
    Err(terakhir)
}

/// `/ai-image/hd` → `/ai-image/hd2` → `/ai-image/unblur`.
///
/// Tiga route dilayani model berbeda; yang pertama berhasil dipakai supaya satu
/// model yang sedang rusak tidak mematikan fitur.
pub fn hd(http: &dyn HttpGet, image_url: &str) -> Result<Vec<u8>, HttpError> {
    let enc = encode_uri_component(image_url);
    let jalur = [
        format!("/ai-image/hd?url={enc}&scale=2"),
        format!("/ai-image/hd2?url={enc}"),
        format!("/ai-image/unblur?url={enc}"),
    ];
    let mut terakhir = HttpError {
        message: "rinn: semua route HD gagal".to_string(),
    };
    for j in jalur {
        match bytes(http, &j) {
            Ok(data) => return Ok(data),
            Err(e) => terakhir = e,
        }
    }
    Err(terakhir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct Stub {
        seen: Mutex<Vec<String>>,
        balasan: Mutex<Vec<(u16, Vec<u8>)>>,
    }

    impl Stub {
        fn baru(balasan: Vec<(u16, &str)>) -> Arc<Stub> {
            Arc::new(Stub {
                seen: Mutex::new(Vec::new()),
                balasan: Mutex::new(
                    balasan
                        .into_iter()
                        .map(|(s, b)| (s, b.as_bytes().to_vec()))
                        .collect(),
                ),
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            let mut b = self.balasan.lock().unwrap();
            let (status, data) = if b.len() > 1 {
                b.remove(0)
            } else {
                b[0].clone()
            };
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(data),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
    }

    #[test]
    fn tiktok_membaca_tipe_dari_medias() {
        let http = Stub::baru(vec![(
            200,
            r#"{"status":true,"data":{"title":"t","duration":"02:38","author":{"username":"u","nickname":"N","avatar":"a"},"statistics":{"likes":"1K","comments":"2","shares":"3"},"medias":[{"type":"video","url":"https://v/1.mp4","quality":"without_watermark"},{"type":"audio","url":"https://a/1.mp3"}]}}"#,
        )]);
        let hasil = tiktok(http.as_ref(), "https://vt.tiktok.com/x").unwrap();
        let tipe: Vec<&str> = hasil["downloads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["type"].as_str().unwrap())
            .collect();
        assert_eq!(tipe, ["nowatermark", "mp3"]);
        assert_eq!(hasil["durations"], 1);
        assert_eq!(hasil["stats"]["likes"], "1K");
    }

    #[test]
    fn tiktok_foto_tidak_punya_video() {
        let http = Stub::baru(vec![(
            200,
            r#"{"status":true,"data":{"title":"t","duration":"0","medias":[{"type":"image","url":"https://p/1.jpg"},{"type":"image","url":"https://p/2.jpg"}]}}"#,
        )]);
        let hasil = tiktok(http.as_ref(), "https://vt.tiktok.com/x").unwrap();
        assert_eq!(hasil["downloads"].as_array().unwrap().len(), 2);
        assert_eq!(hasil["downloads"][0]["type"], "photo");
        assert_eq!(hasil["durations"], 0);
    }

    #[test]
    fn status_false_jadi_error_dengan_pesan_host() {
        let http = Stub::baru(vec![(
            200,
            r#"{"status":false,"message":"URL tidak valid"}"#,
        )]);
        let e = pinterest(http.as_ref(), "kucing", 5).unwrap_err();
        assert_eq!(e.message, "URL tidak valid");
    }

    #[test]
    fn pinterest_memaksa_limit_ke_pilihan_host() {
        let http = Stub::baru(vec![(
            200,
            r#"{"status":true,"data":[{"image":"https://i.pinimg.com/a.jpg"},{"image":""}]}"#,
        )]);
        let urls = pinterest(http.as_ref(), "cewe cantik", 7).unwrap();
        assert_eq!(urls, ["https://i.pinimg.com/a.jpg"]);
        assert!(http.seen.lock().unwrap()[0].contains("limit=10"));
        assert!(http.seen.lock().unwrap()[0].contains("q=cewe%20cantik"));
    }

    #[test]
    fn pinterest_menerima_field_url_dari_host() {
        let http = Stub::baru(vec![(
            200,
            r#"{"status":true,"data":[{"type":"image","url":"https://i.pinimg.com/originals/a.jpg"},{"image":"https://i.pinimg.com/b.jpg"},{"url":"ftp://tidak/http"}]}"#,
        )]);
        let urls = pinterest(http.as_ref(), "Zhao Lusi", 10).unwrap();
        assert_eq!(
            urls,
            [
                "https://i.pinimg.com/originals/a.jpg",
                "https://i.pinimg.com/b.jpg"
            ]
        );
    }

    #[test]
    fn hd_mencoba_route_kedua_kalau_pertama_gagal() {
        let http = Stub::baru(vec![(500, ""), (200, "PNGDATA")]);
        let data = hd(http.as_ref(), "https://x/y.jpg").unwrap();
        assert_eq!(data, b"PNGDATA");
        assert_eq!(http.seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn nanobanana_coba_notegpt_lalu_bawa_prompt_terenkode() {
        let http = Stub::baru(vec![(200, "P")]);
        let data = nanobanana(http.as_ref(), "https://x/y.jpg", "ubah jadi anime").unwrap();
        assert_eq!(data, b"P");
        let url = http.seen.lock().unwrap()[0].clone();
        assert!(
            url.contains("/ai-image/notegpt-nano?image=https%3A%2F%2Fx%2Fy.jpg"),
            "{url}"
        );
        assert!(url.contains("prompt=ubah%20jadi%20anime"), "{url}");
    }

    #[test]
    fn nanobanana_jatuh_ke_route_kedua_kalau_pertama_gagal() {
        let http = Stub::baru(vec![(500, ""), (200, "Q")]);
        let data = nanobanana(http.as_ref(), "https://x/y.jpg", "p").unwrap();
        assert_eq!(data, b"Q");
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[1].contains("/ai-image/nanobanana?"), "{}", seen[1]);
    }
}
