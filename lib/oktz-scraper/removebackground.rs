//! Hapus background lewat dua API: pixelcut lalu bgninja sebagai cadangan.
//!
//! Pemanggil wajib mengirim byte JPEG; modul ini tidak menormalkan format
//! gambar (tidak ada konversi webp/heic/png ke JPEG di crate ini).
//!
//! - Respons dengan status non-2xx atau `content-type` tanpa `image/`
//!   dianggap gagal.
//! - Pesan gagal diambil dari string tidak kosong pada field JSON
//!   (`error`/`message` untuk pixelcut, `error`/`detail` untuk bgninja); kalau
//!   body bukan JSON, dipakai `"{prefix} failed: {status} {200 karakter pertama}"`.
//! - Hasil sukses dikembalikan sebagai `Vec<u8>`.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet, HttpResponse, MultipartPart};

/// Header request pixelcut.
fn header_pixelcut(req: HttpCall) -> HttpCall {
    req.header(
        "User-Agent",
        "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/139.0.0.0 Mobile Safari/537.36",
    )
    .header("Accept", "application/json, text/plain, */*")
    .header("sec-ch-ua", "\"Chromium\";v=\"139\", \"Not;A=Brand\";v=\"99\"")
    .header("x-locale", "en")
    .header("x-client-version", "web:pixa.com:4a5b0af2")
    .header("sec-ch-ua-mobile", "?1")
    .header("sec-ch-ua-platform", "\"Android\"")
    .header("origin", "https://www.pixelcut.ai")
    .header("sec-fetch-site", "cross-site")
    .header("sec-fetch-mode", "cors")
    .header("sec-fetch-dest", "empty")
    .header("referer", "https://www.pixelcut.ai/")
    .header(
        "accept-language",
        "id-ID,id;q=0.9,en-AU;q=0.8,en;q=0.7,en-US;q=0.6",
    )
}

/// Nilai header `content-type`, atau string kosong.
fn content_type(res: &HttpResponse) -> String {
    res.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

/// Ambil pesan error dari JSON, atau potongan 200 karakter pertama untuk body
/// non-JSON.
fn pesan_gagal(res: &HttpResponse, prefix: &str, kunci: [&str; 2]) -> String {
    let teks = res.text();
    let status = res.status;
    match serde_json::from_str::<serde_json::Value>(&teks) {
        Ok(json) => {
            let terpilih = kunci.iter().find_map(|k| {
                json.get(*k)
                    .and_then(serde_json::Value::as_str)
                    .filter(|s| !s.is_empty())
            });
            terpilih
                .map(str::to_string)
                .unwrap_or_else(|| format!("{prefix} failed: {status}"))
        }
        Err(_) => format!(
            "{prefix} failed: {status} {}",
            teks.chars().take(200).collect::<String>()
        ),
    }
}

/// Hapus background lewat pixelcut.
pub fn pixelcut_remove(http: &dyn HttpGet, jpeg: &[u8]) -> Result<Vec<u8>, HttpError> {
    let res = http.call(
        &header_pixelcut(HttpCall::post("https://api2.pixelcut.app/image/matte/v1"))
            .multipart(vec![
                MultipartPart::file("image", "image.jpg", jpeg.to_vec())
                    .with_mimetype("image/jpeg"),
                MultipartPart::field("format", "png"),
                MultipartPart::field("model", "v1"),
            ])
            .terima_semua_status(),
    )?;

    let gagal = !(200..300).contains(&res.status) || !content_type(&res).contains("image/");
    if gagal {
        return Err(HttpError {
            message: pesan_gagal(&res, "pixelcut", ["error", "message"]),
        });
    }
    Ok(res.body.bytes().to_vec())
}

/// Hapus background lewat bgninja.
pub fn bgninja_remove(http: &dyn HttpGet, jpeg: &[u8]) -> Result<Vec<u8>, HttpError> {
    let res = http.call(
        &HttpCall::post("https://bgninja.com/api/remove")
            .header("User-Agent", "Mozilla/5.0")
            .multipart(vec![
                MultipartPart::file("file", "image.jpg", jpeg.to_vec()).with_mimetype("image/jpeg"),
                MultipartPart::field("src", "wa-bot"),
            ])
            .terima_semua_status(),
    )?;

    let gagal = !(200..300).contains(&res.status) || !content_type(&res).contains("image/");
    if gagal {
        return Err(HttpError {
            message: pesan_gagal(&res, "bgninja", ["error", "detail"]),
        });
    }
    Ok(res.body.bytes().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::HttpBody;
    use std::sync::Mutex;

    /// `(status, body, headers)` untuk stub HTTP — alias biar tipe
    /// balancer-nya tidak memicu `clippy::type_complexity`.
    type Balasan = (u16, String, Vec<(String, String)>);

    /// Stub `HttpGet` yang membalas berdasar URL dan bisa menyertakan header
    /// respons (dipakai untuk menguji syarat `content-type`).
    #[derive(Debug, Default)]
    struct StubHttp {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: Mutex<Vec<Balasan>>,
        hitung: Mutex<usize>,
    }

    impl StubHttp {
        fn baru(balasan: &[(u16, &str, &str)]) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: Mutex::new(
                    balasan
                        .iter()
                        .map(|(s, t, ct)| {
                            let headers = if ct.is_empty() {
                                Vec::new()
                            } else {
                                vec![("content-type".to_string(), ct.to_string())]
                            };
                            (*s, t.to_string(), headers)
                        })
                        .collect(),
                ),
                hitung: Mutex::new(0),
            }
        }
    }

    impl HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("removebackground cuma POST")
        }
        fn post_json(
            &self,
            _url: &str,
            _body: &serde_json::Value,
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat HttpCall::call")
        }
        fn post_form(&self, _url: &str, _form: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat HttpCall::call")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat HttpCall::call")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            let mut hitung = self.hitung.lock().unwrap();
            let balasan = self.balasan.lock().unwrap();
            let i = (*hitung).min(balasan.len().saturating_sub(1));
            *hitung += 1;
            let (status, body, headers) = balasan[i].clone();
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: std::sync::Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers,
            })
        }
    }

    fn cari_header(p: &HttpCall, nama: &str) -> Option<String> {
        p.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.clone())
    }

    #[test]
    fn pixelcut_mengirim_multipart_lengkap_dan_mengembalikan_byte() {
        let http = StubHttp::baru(&[(200, "PNG-BYTES", "image/png")]);
        let hasil = pixelcut_remove(&http, b"JPEG-BYTES").unwrap();
        assert_eq!(hasil, b"PNG-BYTES".to_vec());

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p[0].url, "https://api2.pixelcut.app/image/matte/v1");
        let Some(HttpBody::Multipart(parts)) = &p[0].body else {
            panic!("body bukan multipart");
        };
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0].name, "image");
        assert_eq!(parts[0].file_name.as_deref(), Some("image.jpg"));
        assert_eq!(parts[0].mimetype.as_deref(), Some("image/jpeg"));
        assert_eq!(parts[0].body.bytes(), b"JPEG-BYTES");
        assert_eq!(parts[1].name, "format");
        assert_eq!(parts[1].body.bytes(), b"png");
        assert_eq!(parts[2].name, "model");
        assert_eq!(parts[2].body.bytes(), b"v1");
        assert_eq!(
            cari_header(&p[0], "x-client-version"),
            Some("web:pixa.com:4a5b0af2".to_string())
        );
        assert_eq!(
            cari_header(&p[0], "origin"),
            Some("https://www.pixelcut.ai".to_string())
        );
        assert!(cari_header(&p[0], "sec-fetch-mode").is_some());
    }

    #[test]
    fn bgninja_mengirim_field_src_dan_tanpa_header_pixelcut() {
        let http = StubHttp::baru(&[(200, "PNG", "image/png")]);
        bgninja_remove(&http, b"JPEG").unwrap();
        let p = http.permintaan.lock().unwrap();
        assert_eq!(p[0].url, "https://bgninja.com/api/remove");
        assert_eq!(
            cari_header(&p[0], "user-agent"),
            Some("Mozilla/5.0".to_string())
        );
        assert_eq!(p[0].headers.len(), 1, "hanya User-Agent");
        let Some(HttpBody::Multipart(parts)) = &p[0].body else {
            panic!("body bukan multipart");
        };
        assert_eq!(parts[0].name, "file");
        assert_eq!(parts[1].name, "src");
        assert_eq!(parts[1].body.bytes(), b"wa-bot");
    }

    #[test]
    fn status_gagal_tetap_gagal_walaupun_content_type_gambar() {
        // Status 502 membuat pemeriksaan 2xx gagal; content-type gambar tidak
        // menolong.
        let http = StubHttp::baru(&[(502, r#"{"error":"server tumbang"}"#, "image/png")]);
        assert_eq!(
            pixelcut_remove(&http, b"J").unwrap_err().message,
            "server tumbang"
        );

        // Tanpa `error`/`message` -> bawaan, teks JSON ikut gagal parse.
        let http = StubHttp::baru(&[(404, "PNG", "image/png")]);
        assert_eq!(
            pixelcut_remove(&http, b"J").unwrap_err().message,
            "pixelcut failed: 404 PNG"
        );
    }

    #[test]
    fn content_type_bukan_gambar_membaca_pesan_dari_json() {
        let http = StubHttp::baru(&[(
            400,
            r#"{"error":"gambar terlalu besar"}"#,
            "application/json",
        )]);
        assert_eq!(
            pixelcut_remove(&http, b"J").unwrap_err().message,
            "gambar terlalu besar"
        );

        let http = StubHttp::baru(&[(400, r#"{"message":"kunci salah"}"#, "application/json")]);
        assert_eq!(
            pixelcut_remove(&http, b"J").unwrap_err().message,
            "kunci salah"
        );

        // Tidak ada `error`/`message` -> bawaan.
        let http = StubHttp::baru(&[(422, r#"{"detail":"x"}"#, "application/json")]);
        assert_eq!(
            pixelcut_remove(&http, b"J").unwrap_err().message,
            "pixelcut failed: 422"
        );
    }

    #[test]
    fn body_bukan_json_menggunakan_teks_200_karakter() {
        let panjang = "a".repeat(500);
        let http = StubHttp::baru(&[(500, &panjang, "text/html")]);
        let salah = pixelcut_remove(&http, b"J").unwrap_err();
        assert_eq!(
            salah.message,
            format!("pixelcut failed: 500 {}", "a".repeat(200))
        );
        assert!(!salah.message.contains(&"a".repeat(201)));
    }

    #[test]
    fn content_type_kosong_ikut_gagal_walaupun_status_200() {
        let http = StubHttp::baru(&[(200, r#"{"error":"ditolak"}"#, "")]);
        assert_eq!(pixelcut_remove(&http, b"J").unwrap_err().message, "ditolak");
    }

    #[test]
    fn bgninja_memakai_kunci_detail() {
        let http = StubHttp::baru(&[(403, r#"{"detail":"terlalu sering"}"#, "application/json")]);
        assert_eq!(
            bgninja_remove(&http, b"J").unwrap_err().message,
            "terlalu sering"
        );

        let http = StubHttp::baru(&[(403, "ditolak", "text/plain")]);
        assert_eq!(
            bgninja_remove(&http, b"J").unwrap_err().message,
            "bgninja failed: 403 ditolak"
        );
    }
}
