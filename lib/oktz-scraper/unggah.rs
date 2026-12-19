//! Unggah buffer gambar ke host publik dan kembalikan URL-nya.
//!
//! Dipakai API yang hanya menerima link gambar. Tiga provider dicoba
//! berurutan: uguu.se, kappa.lol, lalu cdn.nekohime.site.

use oktz_plugin_api::{HttpCall, HttpGet, MultipartPart};

const UA: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.0.0 Mobile Safari/537.36";

/// Nama berkas part multipart. Host yang memeriksa ekstensi menolak tanpa ini.
const NAMA_BERKAS: &str = "image.jpg";

/// MIME default part multipart.
const MIME_BERKAS: &str = "image/jpeg";

fn ok(res: &oktz_plugin_api::HttpResponse) -> bool {
    (200..300).contains(&res.status)
}

/// MIME dari magic number. `/ai-image/nanobanana` memulangkan byte PNG padahal
/// header-nya `image/jpeg`; kirim salah MIME = media ditolak klien.
pub fn mime_gambar(buf: &[u8]) -> &'static str {
    if buf.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if buf.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if buf.len() > 11 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/jpeg"
    }
}

/// Unggah ke uguu.se.
fn uguu(http: &dyn HttpGet, buffer: &[u8]) -> Result<String, String> {
    let res = http
        .call(
            &HttpCall::post("https://uguu.se/upload.php")
                .header("accept", "*/*")
                .header("origin", "https://uguu.se")
                .header("referer", "https://uguu.se/")
                .header("user-agent", UA)
                .multipart(vec![
                    MultipartPart::file("files[]", NAMA_BERKAS, buffer.to_vec())
                        .with_mimetype(MIME_BERKAS),
                ]),
        )
        .map_err(|e| e.message)?;
    if !ok(&res) {
        return Err("Uguu gagal".into());
    }
    let data = res.json().unwrap_or(serde_json::Value::Null);
    data.get("files")
        .and_then(serde_json::Value::as_array)
        .and_then(|files| files.first())
        .and_then(|f| f.get("url"))
        .and_then(serde_json::Value::as_str)
        .filter(|u| !u.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "Invalid response".into())
}

/// Unggah ke kappa.lol.
fn kappa(http: &dyn HttpGet, buffer: &[u8]) -> Result<String, String> {
    let res = http
        .call(
            &HttpCall::post("https://kappa.lol/api/upload")
                .header("User-Agent", UA)
                .header("Accept", "*/*")
                .header("Origin", "https://kappa.lol")
                .header("Referer", "https://kappa.lol/")
                .multipart(vec![
                    MultipartPart::file("file", NAMA_BERKAS, buffer.to_vec())
                        .with_mimetype(MIME_BERKAS),
                ]),
        )
        .map_err(|e| e.message)?;
    if !ok(&res) {
        return Err("Kappa gagal".into());
    }
    res.json()
        .unwrap_or(serde_json::Value::Null)
        .get("link")
        .and_then(serde_json::Value::as_str)
        .filter(|u| !u.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "Invalid response".into())
}

/// Unggah ke cdn.nekohime.site (field `file`, balasan `{files:[{url}]}`).
fn nekohime(http: &dyn HttpGet, buffer: &[u8]) -> Result<String, String> {
    let res = http
        .call(
            &HttpCall::post("https://cdn.nekohime.site/upload")
                .header("User-Agent", UA)
                .header("Accept", "*/*")
                .multipart(vec![
                    MultipartPart::file("file", NAMA_BERKAS, buffer.to_vec())
                        .with_mimetype(MIME_BERKAS),
                ]),
        )
        .map_err(|e| e.message)?;
    if !ok(&res) {
        return Err("Nekohime gagal".into());
    }
    res.json()
        .unwrap_or(serde_json::Value::Null)
        .get("files")
        .and_then(serde_json::Value::as_array)
        .and_then(|files| files.first())
        .and_then(|f| f.get("url"))
        .and_then(serde_json::Value::as_str)
        .filter(|u| !u.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "Invalid response".into())
}

/// Unggah gambar ke provider pertama yang berhasil.
pub fn gambar(http: &dyn HttpGet, buffer: &[u8]) -> Result<String, String> {
    match uguu(http, buffer) {
        Ok(url) => Ok(url),
        Err(_) => match kappa(http, buffer) {
            Ok(url) => Ok(url),
            Err(_) => nekohime(http, buffer),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Stub {
        gagal: Vec<&'static str>,
        urls: Mutex<Vec<String>>,
    }

    impl Stub {
        fn baru(gagal: Vec<&'static str>) -> Arc<Self> {
            Arc::new(Self {
                gagal,
                urls: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for Stub {
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.urls.lock().unwrap().push(req.url.clone());
            if self.gagal.iter().any(|h| req.url.contains(h)) {
                return Err(HttpError {
                    message: "gagal".into(),
                });
            }
            let body = if req.url.contains("nekohime") {
                r#"{"files":[{"url":"https://cdn.nekohime/x.jpg"}]}"#
            } else if req.url.contains("kappa") {
                r#"{"link":"https://kappa/x.jpg"}"#
            } else {
                r#"{"files":[{"url":"https://n.uguu/x.jpg"}]}"#
            };
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(body.as_bytes().to_vec().into_boxed_slice()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_json(&self, _: &str, _: &serde_json::Value) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
    }

    #[test]
    fn uguu_dulu_lalu_kappa() {
        let http = Stub::baru(vec!["uguu.se"]);
        assert_eq!(gambar(http.as_ref(), b"x").unwrap(), "https://kappa/x.jpg");
        let urls = http.urls.lock().unwrap();
        assert_eq!(urls.len(), 2);
        assert!(urls[1].contains("kappa.lol"));
    }

    #[test]
    fn dua_host_mati_jatuh_ke_nekohime() {
        let http = Stub::baru(vec!["uguu.se", "kappa.lol"]);
        assert_eq!(
            gambar(http.as_ref(), b"x").unwrap(),
            "https://cdn.nekohime/x.jpg"
        );
        let urls = http.urls.lock().unwrap();
        assert_eq!(urls.len(), 3);
        assert!(urls[2].contains("nekohime"));
    }

    #[test]
    fn semua_mati_kembalikan_error_terakhir() {
        let http = Stub::baru(vec!["uguu.se", "kappa.lol", "nekohime"]);
        assert_eq!(gambar(http.as_ref(), b"x"), Err("gagal".into()));
    }
}
