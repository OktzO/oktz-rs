//! Kirim gambar ke `imageprompt.org` untuk mendapat prompt.
//!
//! - `base64Url` selalu diawali `data:image/webp;base64,` apa pun tipe byte
//!   sebenarnya; `imageModelId: 0` dan `language: "en"` ikut di body JSON.
//! - Hasil hanya memuat kunci `prompt`/`generatedAt` yang ada di respons.
//! - Kegagalan transport atau HTTP dikembalikan sebagai objek
//!   `{ status: "eror", msg }`; ejaan `eror` dipertahankan karena dibaca
//!   pemanggil.
//! - Body non-JSON menghasilkan objek kosong, bukan error.

use base64::Engine;
use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};

/// Kirim byte gambar dan kembalikan prompt hasil.
pub fn imgtoprompt(http: &dyn HttpGet, gambar: &[u8]) -> Result<Value, HttpError> {
    match alur(http, gambar) {
        Ok(v) => Ok(v),
        Err(e) => Ok(json!({ "status": "eror", "msg": e.message })),
    }
}

fn alur(http: &dyn HttpGet, gambar: &[u8]) -> Result<Value, HttpError> {
    let body = json!({
        "base64Url": format!(
            "data:image/webp;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(gambar)
        ),
        "imageModelId": 0,
        "language": "en",
    });
    let res = http.call(
        &HttpCall::post("https://imageprompt.org/api/ai/prompts/image")
            .header("User-Agent", "Mozilla/5.0 (Linux; Android 10)")
            .header("Content-Type", "application/json")
            .header("origin", "https://imageprompt.org")
            .header("referer", "https://imageprompt.org/image-to-prompt")
            .json(&body),
    )?;
    // Body non-JSON dianggap tidak punya field hasil.
    let data = res.json().unwrap_or(Value::Null);

    let mut o = Map::new();
    for kunci in ["prompt", "generatedAt"] {
        if let Some(v) = data.get(kunci) {
            o.insert(kunci.to_string(), v.clone());
        }
    }
    Ok(Value::Object(o))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpResponse};
    use std::sync::{Arc, Mutex};

    /// Stub `HttpGet` — mencatat `HttpCall`, membalas body tetap; tanpa
    /// jaringan.
    #[derive(Debug)]
    struct Stub {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: String,
        galat: Option<String>,
    }

    impl Stub {
        fn baru(balasan: &str) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: balasan.to_string(),
                galat: None,
            }
        }
        fn gagal(pesan: &str) -> Self {
            Self {
                galat: Some(pesan.to_string()),
                ..Self::baru("")
            }
        }
        fn jawab(&self) -> Result<HttpResponse, HttpError> {
            if let Some(pesan) = &self.galat {
                return Err(HttpError {
                    message: pesan.clone(),
                });
            }
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(self.balasan.as_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, _url: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini cuma POST")
        }
        fn post_json(&self, _url: &str, _body: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini lewat HttpCall::call")
        }
        fn post_form(&self, _url: &str, _form: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini kirim JSON")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini kirim JSON")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            self.jawab()
        }
    }

    fn cari_header<'a>(req: &'a HttpCall, nama: &str) -> Option<&'a str> {
        req.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.as_str())
    }

    fn badan(p: &HttpCall) -> String {
        String::from_utf8(p.body.as_ref().unwrap().bytes().to_vec()).unwrap()
    }

    #[test]
    fn sukses_mengembalikan_prompt_dan_generated_at() {
        let http = Stub::baru(r#"{"prompt":"a cat","generatedAt":"2024-01-01"}"#);
        let hasil = imgtoprompt(&http, b"abc").unwrap();
        assert_eq!(hasil["prompt"], "a cat");
        assert_eq!(hasil["generatedAt"], "2024-01-01");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Post);
        assert_eq!(p[0].url, "https://imageprompt.org/api/ai/prompts/image");
        assert_eq!(
            cari_header(&p[0], "user-agent"),
            Some("Mozilla/5.0 (Linux; Android 10)")
        );
        assert_eq!(cari_header(&p[0], "content-type"), Some("application/json"));
        assert_eq!(
            cari_header(&p[0], "origin"),
            Some("https://imageprompt.org")
        );
        assert_eq!(
            cari_header(&p[0], "referer"),
            Some("https://imageprompt.org/image-to-prompt")
        );
        // Awalan `image/webp` tetap walau byte-nya apa pun.
        assert_eq!(
            badan(&p[0]),
            r#"{"base64Url":"data:image/webp;base64,YWJj","imageModelId":0,"language":"en"}"#
        );
    }

    #[test]
    fn field_hilang_tidak_menghasilkan_kunci_kosong() {
        let http = Stub::baru(r#"{"prompt":"x"}"#);
        let hasil = imgtoprompt(&http, b"a").unwrap();
        assert_eq!(hasil["prompt"], "x");
        assert!(hasil.get("generatedAt").is_none());
    }

    #[test]
    fn galat_transport_kembali_sebagai_objek_eror() {
        let http = Stub::gagal("offline");
        let hasil = imgtoprompt(&http, b"a").unwrap();
        assert_eq!(hasil["status"], "eror");
        assert_eq!(hasil["msg"], "offline");
    }

    #[test]
    fn galat_4xx_dikembalikan_sebagai_objek_eror() {
        let http = Stub::gagal("Request failed with status code 400");
        let hasil = imgtoprompt(&http, b"a").unwrap();
        assert_eq!(hasil["status"], "eror");
        assert_eq!(hasil["msg"], "Request failed with status code 400");
    }

    #[test]
    fn badan_bukan_json_memberi_objek_kosong_bukan_error() {
        let http = Stub::baru("<html>halo</html>");
        let hasil = imgtoprompt(&http, b"a").unwrap();
        assert_eq!(hasil, json!({}));
        assert!(hasil.get("status").is_none());
    }
}
