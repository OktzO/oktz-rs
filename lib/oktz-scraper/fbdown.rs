//! Ambil tautan video Facebook dari agregator `api.nexray.eu.cc`.
//!
//! Satu GET tanpa API key. Query `url` di-encode dengan kebijakan yang
//! mempertahankan `:`, `$`, `,`, dan spasi menjadi `+`. Respons sukses wajib
//! memiliki `status: true` dan objek `result`; media `hd` lalu `sd` disusun
//! berurutan. Semua kegagalan, termasuk transport, dikembalikan sebagai
//! `{ status: false, message }` dan fungsi tidak mengembalikan `Err`.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};

const ENDPOINT: &str = "https://api.nexray.eu.cc/downloader/facebook";

/// Ambil tautan video Facebook; kegagalan menjadi `{ status: false, message }`.
pub fn fbdown(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    match alur(http, url) {
        Ok(v) => Ok(v),
        Err(e) => Ok(json!({ "status": false, "message": e.message })),
    }
}

fn alur(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let target = format!("{ENDPOINT}?url={}", encode_param(url));
    let res = http.call(&HttpCall::get(target))?;
    let body = res.json().unwrap_or(Value::Null);

    if body.get("status").and_then(Value::as_bool) != Some(true) {
        return Err(HttpError {
            message: "Gagal mengambil data dari API".to_string(),
        });
    }
    let Some(result) = body.get("result").filter(|r| r.is_object()) else {
        return Err(HttpError {
            message: "Gagal mengambil data dari API".to_string(),
        });
    };

    let mut medias = Vec::new();
    for (kunci, kualitas) in [("video_hd", "hd"), ("video_sd", "sd")] {
        if let Some(v) = result
            .get(kunci)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let mut m = Map::new();
            m.insert("quality".to_string(), Value::String(kualitas.to_string()));
            m.insert("url".to_string(), Value::String(v.to_string()));
            medias.push(Value::Object(m));
        }
    }

    let mut hasil = Map::new();
    hasil.insert("status".to_string(), Value::Bool(true));
    let mut isi = Map::new();
    isi.insert(
        "title".to_string(),
        Value::String(
            result
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ),
    );
    isi.insert("medias".to_string(), Value::Array(medias));
    hasil.insert("result".to_string(), Value::Object(isi));
    Ok(Value::Object(hasil))
}

/// Encode nilai query: alfanumerik dan `-_.!~*'()` dipertahankan, `:`, `$`,
/// `,` dibiarkan, spasi menjadi `+`, sisanya persen heksadesimal huruf besar.
fn encode_param(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric()
            || matches!(c, '-' | '_' | '.' | '!' | '~' | '*' | '\'' | '(' | ')')
        {
            out.push(c);
        } else {
            match b {
                b':' => out.push(':'),
                b'$' => out.push('$'),
                b',' => out.push(','),
                b' ' => out.push('+'),
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpResponse};
    use std::sync::{Arc, Mutex};

    /// Stub `HttpGet` tanpa jaringan: mencatat URL dan membalas JSON tetap.
    #[derive(Debug)]
    struct StubHttp {
        dilihat: Mutex<Vec<String>>,
        balasan: Mutex<String>,
    }

    impl StubHttp {
        fn baru(balasan: &str) -> Self {
            Self {
                dilihat: Mutex::new(Vec::new()),
                balasan: Mutex::new(balasan.to_string()),
            }
        }
    }

    impl HttpGet for StubHttp {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.dilihat.lock().unwrap().push(url.to_string());
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(self.balasan.lock().unwrap().clone().into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
        fn post_json(&self, _url: &str, _body: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini cuma GET")
        }
        fn post_form(&self, _url: &str, _form: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini cuma GET")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini cuma GET")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.dilihat.lock().unwrap().push(req.url.clone());
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(self.balasan.lock().unwrap().clone().into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    #[test]
    fn hd_dan_sd_masuk_urutan_hd_lalu_sd() {
        let http = StubHttp::baru(
            r#"{"status":true,"result":{"title":"Uji","video_hd":"https://cdn/hd.mp4",
                "video_sd":"https://cdn/sd.mp4"}}"#,
        );
        let hasil = fbdown(&http, "https://www.facebook.com/watch?v=xxx").unwrap();
        assert_eq!(hasil["status"], true);
        assert_eq!(hasil["result"]["title"], "Uji");
        let medias = hasil["result"]["medias"].as_array().unwrap();
        assert_eq!(medias.len(), 2);
        assert_eq!(medias[0]["quality"], "hd");
        assert_eq!(medias[0]["url"], "https://cdn/hd.mp4");
        assert_eq!(medias[1]["quality"], "sd");
        assert_eq!(medias[1]["url"], "https://cdn/sd.mp4");

        assert_eq!(
            http.dilihat.lock().unwrap()[0],
            "https://api.nexray.eu.cc/downloader/facebook\
             ?url=https:%2F%2Fwww.facebook.com%2Fwatch%3Fv%3Dxxx"
        );
    }

    #[test]
    fn hanya_satu_kualitas_tetap_valid() {
        let sd = StubHttp::baru(r#"{"status":true,"result":{"video_sd":"https://cdn/s.mp4"}}"#);
        let hasil = fbdown(&sd, "u").unwrap();
        assert_eq!(hasil["result"]["medias"].as_array().unwrap().len(), 1);
        assert_eq!(hasil["result"]["title"], "", "title hilang jadi kosong");

        // Dua-duanya kosong: `medias` kosong, tapi `status` tetap true.
        let kosong = StubHttp::baru(r#"{"status":true,"result":{"video_hd":"","video_sd":""}}"#);
        let hasil = fbdown(&kosong, "u").unwrap();
        assert_eq!(hasil["status"], true);
        assert!(hasil["result"]["medias"].as_array().unwrap().is_empty());
    }

    #[test]
    fn title_non_string_atau_hilang_menjadi_string_kosong() {
        for (body, hope) in [
            (r#"{"status":true,"result":{"title":0}}"#, json!("")),
            (r#"{"status":true,"result":{"title":false}}"#, json!("")),
            (r#"{"status":true,"result":{"title":""}}"#, json!("")),
            (r#"{"status":true,"result":{"title":null}}"#, json!("")),
            (r#"{"status":true,"result":{}}"#, json!("")),
        ] {
            let http = StubHttp::baru(body);
            let hasil = fbdown(&http, "u").unwrap();
            assert_eq!(hasil["result"]["title"], hope, "{body}");
        }
    }

    #[test]
    fn status_bukan_true_menghasilkan_pesan_bawaan() {
        for body in [
            r#"{"status":false,"result":{"video_hd":"https://cdn/hd.mp4"}}"#,
            r#"{"status":"true","result":{}}"#,
            r#"{"status":1,"result":{}}"#,
            r#"{"status":true}"#,
            r#"{"status":true,"result":null}"#,
            "{}",
        ] {
            let http = StubHttp::baru(body);
            let hasil = fbdown(&http, "u").unwrap();
            assert_eq!(hasil["status"], false, "{body}");
            assert_eq!(hasil["message"], "Gagal mengambil data dari API", "{body}");
            assert!(hasil.get("result").is_none(), "{body}");
        }
    }

    #[test]
    fn kegagalan_jaringan_juga_status_false_bukan_error() {
        // Kegagalan transport dikembalikan sebagai `Ok` dengan pesan klien.
        #[derive(Debug, Default)]
        struct Mati;
        impl HttpGet for Mati {
            fn get(&self, _u: &str) -> Result<HttpResponse, HttpError> {
                unreachable!("lewat HttpCall::call")
            }
            fn post_json(&self, _u: &str, _b: &Value) -> Result<HttpResponse, HttpError> {
                unreachable!("tidak dipakai")
            }
            fn post_form(&self, _u: &str, _f: &str) -> Result<HttpResponse, HttpError> {
                unreachable!("tidak dipakai")
            }
            fn post_multipart(
                &self,
                _u: &str,
                _p: &[(&str, HttpBody)],
            ) -> Result<HttpResponse, HttpError> {
                unreachable!("tidak dipakai")
            }
            fn call(&self, _r: &HttpCall) -> Result<HttpResponse, HttpError> {
                Err(HttpError {
                    message: "ECONNRESET".to_string(),
                })
            }
        }
        let hasil = fbdown(&Mati, "u").unwrap();
        assert_eq!(hasil, json!({ "status": false, "message": "ECONNRESET" }));
    }

    #[test]
    fn body_bukan_json_menghasilkan_pesan_bawaan() {
        let http = StubHttp::baru("<html>gateway</html>");
        let hasil = fbdown(&http, "u").unwrap();
        assert_eq!(hasil["status"], false);
        assert_eq!(hasil["message"], "Gagal mengambil data dari API");
    }

    #[test]
    fn encode_param_meloloskan_kolom_dan_menaruh_spasi_sebagai_plus() {
        assert_eq!(
            encode_param("https://www.facebook.com/watch?v=xxx"),
            "https:%2F%2Fwww.facebook.com%2Fwatch%3Fv%3Dxxx"
        );
        assert_eq!(encode_param("a b"), "a+b");
        assert_eq!(encode_param("a:b,c$d"), "a:b,c$d");
        assert_eq!(encode_param("!'()*-._~"), "!'()*-._~");
    }
}
