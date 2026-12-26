//! Klien API publik OKTZ untuk plugin NSFW.

use std::fmt;
use std::io::Cursor;
use std::sync::OnceLock;

use oktz_plugin_api::{HttpCall, HttpGet, HttpResponse, MediaSource};
use serde_json::{Value, json};

pub(crate) const BASE: &str = "https://oktzofc.cv/api/v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GalatApi {
    pub kode: String,
    pub pesan: String,
}

impl GalatApi {
    fn dari_respons(res: &HttpResponse) -> Self {
        let body = res.json();
        let kode = body
            .as_ref()
            .and_then(|v| v.pointer("/error/code"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let pesan = body
            .as_ref()
            .and_then(|v| v.pointer("/error/message"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("HTTP {}", res.status));
        Self { kode, pesan }
    }

    fn jaringan(pesan: String) -> Self {
        Self {
            kode: "NETWORK".to_string(),
            pesan,
        }
    }

    /// API search mengembalikan `ALL_PROVIDERS_FAILED` juga saat hasil kosong.
    pub(crate) fn kosong(&self) -> bool {
        matches!(
            self.kode.as_str(),
            "ALL_PROVIDERS_FAILED" | "MEDIA_EMPTY" | "NOT_FOUND"
        )
    }
}

impl fmt::Display for GalatApi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.pesan)
    }
}

fn kirim(
    http: &dyn HttpGet,
    path: &str,
    body: &Value,
    timeout_ms: u64,
) -> Result<HttpResponse, GalatApi> {
    let mut req = HttpCall::post(format!("{BASE}{path}"))
        .header("accept", "application/json")
        .json(body)
        .terima_semua_status()
        .with_timeout(timeout_ms);
    if let Some(key) = oktz_core::env::Env::get("OKTZ_API_KEY") {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    http.call(&req).map_err(|e| GalatApi::jaringan(e.message))
}

pub(crate) fn post_json(http: &dyn HttpGet, path: &str, body: &Value) -> Result<Value, GalatApi> {
    let res = kirim(http, path, body, 30_000)?;
    if res.status != 200 {
        return Err(GalatApi::dari_respons(&res));
    }
    let v: Value = serde_json::from_slice(res.body.bytes()).map_err(|_| GalatApi {
        kode: "INVALID_RESPONSE".to_string(),
        pesan: "respons API bukan JSON".to_string(),
    })?;
    if v.get("success").and_then(Value::as_bool) == Some(false) {
        return Err(GalatApi::dari_respons(&res));
    }
    Ok(v)
}

pub(crate) fn post_pdf(http: &dyn HttpGet, path: &str, body: &Value) -> Result<Vec<u8>, GalatApi> {
    let res = kirim(http, path, body, 180_000)?;
    if res.status != 200 {
        return Err(GalatApi::dari_respons(&res));
    }
    let bytes = res.body.bytes();
    if !bytes.starts_with(b"%PDF") {
        return Err(GalatApi {
            kode: "INVALID_RESPONSE".to_string(),
            pesan: "respons API bukan PDF".to_string(),
        });
    }
    Ok(bytes.to_vec())
}

pub(crate) fn get_json(http: &dyn HttpGet, url: &str) -> Result<Value, GalatApi> {
    let req = HttpCall::get(url)
        .header("accept", "application/json")
        .terima_semua_status()
        .with_timeout(15_000);
    let res = http.call(&req).map_err(|e| GalatApi::jaringan(e.message))?;
    if res.status != 200 {
        return Err(GalatApi::dari_respons(&res));
    }
    serde_json::from_slice(res.body.bytes()).map_err(|_| GalatApi {
        kode: "INVALID_RESPONSE".to_string(),
        pesan: "respons bukan JSON".to_string(),
    })
}

pub(crate) fn url_wp_posts(ids: &[String]) -> String {
    format!(
        "https://nekopoi.care/wp-json/wp/v2/posts?include={}&per_page={}&_fields=id,_links,_embedded&_embed=wp:featuredmedia",
        ids.join(","),
        ids.len()
    )
}

pub(crate) fn ambil_gambar(http: &dyn HttpGet, url: &str) -> Option<MediaSource> {
    if !url.starts_with("https://") {
        return None;
    }
    let req = HttpCall::get(url)
        .header(
            "accept",
            "image/avif,image/webp,image/png,image/jpeg,image/*,*/*;q=0.8",
        )
        .terima_semua_status()
        .with_timeout(6_000);
    let res = http.call(&req).ok()?;
    if res.status != 200 {
        return None;
    }
    let data = res.body.bytes();
    if data.len() < 32 || data.len() > 8 * 1024 * 1024 {
        return None;
    }
    let mime = if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if data.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else if data.starts_with(b"GIF8") {
        "image/gif"
    } else {
        return None;
    };
    Some(MediaSource::bytes(data.to_vec()).with_mimetype(mime))
}

pub(crate) fn gambar_card(http: &dyn HttpGet, url: Option<&str>) -> MediaSource {
    url.and_then(|u| ambil_gambar(http, u))
        .unwrap_or_else(gambar_placeholder)
}

pub(crate) fn gambar_placeholder() -> MediaSource {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    let bytes = BYTES
        .get_or_init(|| {
            use image::{DynamicImage, ImageBuffer, ImageOutputFormat, Rgb};
            let img = ImageBuffer::from_fn(480, 270, |x, y| {
                let r = 22 + (x * 28 / 480) as u8;
                let g = 12 + (y * 32 / 270) as u8;
                let b = 34 + ((x + y) * 46 / 750) as u8;
                Rgb([r, g, b])
            });
            let mut buf = Cursor::new(Vec::new());
            if DynamicImage::ImageRgb8(img)
                .write_to(&mut buf, ImageOutputFormat::Jpeg(78))
                .is_ok()
            {
                buf.into_inner()
            } else {
                Vec::new()
            }
        })
        .clone();
    MediaSource::bytes(bytes).with_mimetype("image/jpeg")
}

pub(crate) fn cari(
    http: &dyn HttpGet,
    platform: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<Value>, GalatApi> {
    let v = post_json(
        http,
        &format!("/search/{platform}"),
        &json!({ "query": query, "limit": limit }),
    )?;
    Ok(v.pointer("/data/results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}
