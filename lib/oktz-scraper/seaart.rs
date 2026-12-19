//! Unggah gambar ke pixhost.to, sunting lewat api-faa.my.id, dan pembuat
//! gambar flux lewat api.yuulabs.web.id.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet, MultipartPart};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

use crate::common::encode_uri_component;

/// User-Agent untuk permintaan pixhost.
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/110.0.0.0 Safari/537.36";

static DIRECT_LINK: LazyLock<Result<Regex, regex::Error>> =
    LazyLock::new(|| Regex::new(r#"class="image-img" src="(.+?)""#));

fn pesan_galat(data: &Value) -> String {
    for kunci in ["message", "error"] {
        if let Some(pesan) = data.get(kunci).and_then(Value::as_str)
            && !pesan.is_empty()
        {
            return pesan.to_string();
        }
    }
    "Gagal membuat gambar".to_string()
}

/// Unggah byte gambar ke pixhost dan kembalikan tautan langsungnya.
fn upload_buf(http: &dyn HttpGet, buf: &[u8]) -> Result<String, HttpError> {
    let res = http.call(
        &HttpCall::post("https://api.pixhost.to/images")
            .header("User-Agent", UA)
            .header("x-requested-with", "XMLHttpRequest")
            .multipart(vec![
                MultipartPart::field("content_type", "0"),
                MultipartPart::file("img", "img.jpg", buf.to_vec()).with_mimetype("image/jpeg"),
            ]),
    )?;
    let data = res.json().unwrap_or(Value::Null);
    let show_url = data
        .get("show_url")
        .and_then(Value::as_str)
        .filter(|url| !url.is_empty())
        .ok_or_else(|| HttpError {
            message: "respons pixhost tanpa show_url".to_string(),
        })?;

    let halaman = http.call(&HttpCall::get(show_url).header("User-Agent", UA))?;
    let pola = DIRECT_LINK.as_ref().map_err(|e| HttpError {
        message: e.to_string(),
    })?;
    pola.captures(&halaman.text())
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .ok_or_else(|| HttpError {
            message: format!("Direct link to image not found in page body: {show_url}"),
        })
}

/// Ubah gambar lewat api-faa.my.id dan kembalikan byte gambar mentah.
pub fn live3d(http: &dyn HttpGet, image_buffer: &[u8], prompt: &str) -> Result<Vec<u8>, HttpError> {
    let img_url = upload_buf(http, image_buffer)?;

    let alamat = format!(
        "https://api-faa.my.id/faa/nano-banana?url={}&prompt={}",
        encode_uri_component(&img_url),
        encode_uri_component(prompt)
    );
    let res = http.call(&HttpCall::get(alamat).with_timeout(120_000))?;
    Ok(res.body.bytes().to_vec())
}

/// Buat gambar flux dan kembalikan nilai `result` dari respons.
pub fn flux_image(http: &dyn HttpGet, message: &str, ratio: &str) -> Result<Value, HttpError> {
    let res = http.call(
        &HttpCall::post("https://api.yuulabs.web.id/api/ai/flux-img")
            .header("Content-Type", "application/json")
            .json(&json!({ "message": message, "ratio": ratio })),
    )?;

    let data = res.json().unwrap_or(Value::Null);
    let status_ok = data.get("status").and_then(Value::as_bool) == Some(true);
    let url_ok = data
        .pointer("/result/url")
        .and_then(Value::as_str)
        .is_some_and(|url| !url.is_empty());
    if !status_ok || !url_ok {
        return Err(HttpError {
            message: pesan_galat(&data),
        });
    }
    Ok(data.get("result").cloned().unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpCall, HttpMethod, HttpResponse};
    use std::sync::Mutex;

    /// Stub HTTP tanpa jaringan yang mencatat permintaan.
    #[derive(Debug)]
    struct StubHttp {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: Mutex<Vec<(u16, String)>>,
        hitung: Mutex<usize>,
    }

    impl StubHttp {
        fn new(balasan: Vec<(u16, String)>) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: Mutex::new(balasan),
                hitung: Mutex::new(0),
            }
        }
    }

    impl oktz_plugin_api::HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini lewat HttpCall::call")
        }
        fn post_json(&self, _url: &str, _body: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini lewat HttpCall::call")
        }
        fn post_form(&self, _url: &str, _form: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini lewat HttpCall::call")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini lewat HttpCall::call")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            let mut hitung = self.hitung.lock().unwrap();
            let balasan = self.balasan.lock().unwrap();
            let i = (*hitung).min(balasan.len().saturating_sub(1));
            *hitung += 1;
            let (status, teks) = balasan[i].clone();
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: std::sync::Arc::from(teks.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    fn cari_header(p: &HttpCall, nama: &str) -> Option<String> {
        p.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.clone())
    }

    fn alur_pixhost(gambar: &str) -> Vec<(u16, String)> {
        vec![
            (
                200,
                r#"{"show_url":"https://pixhost.example/show/1"}"#.to_string(),
            ),
            (
                200,
                "<html><div class=\"image-img\" src=\"https://cdn.example/img.jpg\"></div></html>"
                    .to_string(),
            ),
            (200, gambar.to_string()),
        ]
    }

    #[test]
    fn live3d_mengunggah_ke_pixhost_lalu_memanggil_api_faa() {
        let http = StubHttp::new(alur_pixhost("GAMBAR"));

        let gambar = live3d(&http, &[1u8, 2, 3], "ubah warna rambut jadi biru").unwrap();
        assert_eq!(gambar, b"GAMBAR".to_vec());

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 3);

        assert_eq!(p[0].method, HttpMethod::Post);
        assert_eq!(p[0].url, "https://api.pixhost.to/images");
        assert_eq!(
            cari_header(&p[0], "x-requested-with"),
            Some("XMLHttpRequest".to_string())
        );
        assert!(
            cari_header(&p[0], "user-agent")
                .unwrap()
                .contains("Chrome/110")
        );
        let Some(HttpBody::Multipart(parts)) = &p[0].body else {
            panic!("body bukan multipart");
        };
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].name, "content_type");
        assert_eq!(parts[0].body.bytes(), &b"0"[..]);
        assert_eq!(parts[1].name, "img");
        assert_eq!(parts[1].file_name.as_deref(), Some("img.jpg"));
        assert_eq!(parts[1].mimetype.as_deref(), Some("image/jpeg"));
        assert_eq!(parts[1].body.bytes(), &[1u8, 2, 3][..]);

        assert_eq!(p[1].url, "https://pixhost.example/show/1");
        assert!(
            cari_header(&p[1], "user-agent")
                .unwrap()
                .contains("Chrome/110")
        );

        assert_eq!(
            p[2].url,
            "https://api-faa.my.id/faa/nano-banana?url=https%3A%2F%2Fcdn.example%2Fimg.jpg&prompt=ubah%20warna%20rambut%20jadi%20biru"
        );
        assert_eq!(p[2].timeout_ms, Some(120_000));
    }

    #[test]
    fn live3d_gagal_tanpa_show_url() {
        let http = StubHttp::new(vec![(200, r#"{"show_url":""}"#.to_string())]);
        let err = live3d(&http, &[1u8], "ubah").unwrap_err();
        assert_eq!(err.message, "respons pixhost tanpa show_url");
        assert_eq!(http.permintaan.lock().unwrap().len(), 1);
    }

    #[test]
    fn live3d_gagal_tanpa_tautan_langsung_di_halaman() {
        let http = StubHttp::new(vec![
            (
                200,
                r#"{"show_url":"https://pixhost.example/show/1"}"#.to_string(),
            ),
            (200, "<html>tidak ada gambar</html>".to_string()),
        ]);
        let err = live3d(&http, &[1u8], "ubah").unwrap_err();
        assert_eq!(
            err.message,
            "Direct link to image not found in page body: https://pixhost.example/show/1"
        );
        assert_eq!(http.permintaan.lock().unwrap().len(), 2);
    }

    #[test]
    fn flux_image_mengirim_body_json_dan_mengembalikan_result() {
        let http = StubHttp::new(vec![(
            200,
            r#"{"status":true,"result":{"url":"https://x/gambar.png","id":7}}"#.to_string(),
        )]);
        let hasil = flux_image(&http, "kucing", "1:1").unwrap();
        assert_eq!(hasil["url"], "https://x/gambar.png");
        assert_eq!(hasil["id"], 7);

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p[0].url, "https://api.yuulabs.web.id/api/ai/flux-img");
        assert_eq!(
            cari_header(&p[0], "content-type"),
            Some("application/json".to_string())
        );
        let Some(HttpBody::Bytes { data, .. }) = &p[0].body else {
            panic!("body bukan JSON");
        };
        assert_eq!(data.as_ref(), &br#"{"message":"kucing","ratio":"1:1"}"#[..]);
    }

    #[test]
    fn flux_image_memakai_pesan_dari_data_lalu_jatuh_ke_pesan_bawaan() {
        let http = StubHttp::new(vec![(
            200,
            r#"{"status":false,"message":"kuota habis"}"#.to_string(),
        )]);
        assert_eq!(
            flux_image(&http, "kucing", "1:1").unwrap_err().message,
            "kuota habis"
        );

        let http = StubHttp::new(vec![(
            200,
            r#"{"status":false,"error":"kunci salah"}"#.to_string(),
        )]);
        assert_eq!(
            flux_image(&http, "kucing", "1:1").unwrap_err().message,
            "kunci salah"
        );

        let http = StubHttp::new(vec![(200, r#"{"status":false}"#.to_string())]);
        assert_eq!(
            flux_image(&http, "kucing", "1:1").unwrap_err().message,
            "Gagal membuat gambar"
        );

        let http = StubHttp::new(vec![(
            200,
            r#"{"status":true,"result":{"url":""}}"#.to_string(),
        )]);
        assert_eq!(
            flux_image(&http, "kucing", "1:1").unwrap_err().message,
            "Gagal membuat gambar"
        );
    }

    #[test]
    fn balasan_bukan_json_dianggap_gagal() {
        let http = StubHttp::new(vec![(200, "<html>gerbang</html>".to_string())]);
        assert_eq!(
            flux_image(&http, "kucing", "1:1").unwrap_err().message,
            "Gagal membuat gambar"
        );
    }
}
