//! Ambil tautan video Facebook dari backend `backend1.tioo.eu.org`.
//!
//! Satu GET tanpa API key. Query `url` di-encode dengan kebijakan yang
//! mempertahankan `:`, `$`, `,`, dan spasi menjadi `+`. Respons sukses wajib
//! memiliki `status: true`; `HD` lalu `Normal_video` disusun sebagai media
//! `hd`/`sd`. Semua kegagalan, termasuk transport, dikembalikan sebagai
//! `{ status: false, message }` dan fungsi tidak mengembalikan `Err`.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};

const CORES: [&str; 4] = [
    "https://backend1.tioo.eu.org",
    "https://backend2.tioo.eu.org",
    "https://backend3.tioo.eu.org",
    "https://backend4.tioo.eu.org",
];

/// Ambil tautan video Facebook; kegagalan menjadi `{ status: false, message }`.
pub fn fbdown(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    match alur(http, url) {
        Ok(v) => Ok(v),
        Err(e) => Ok(json!({ "status": false, "message": e.message })),
    }
}

fn bentuk_hasil(body: &Value) -> Value {
    let mut medias = Vec::new();
    for (kunci, kualitas) in [("HD", "hd"), ("Normal_video", "sd")] {
        if let Some(v) = body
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
            body.get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ),
    );
    isi.insert("medias".to_string(), Value::Array(medias));
    hasil.insert("result".to_string(), Value::Object(isi));
    Value::Object(hasil)
}

fn alur(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let encoded = encode_param(url);
    let mut error_pertama: Option<HttpError> = None;
    let mut kosong: Option<Value> = None;

    for base in CORES {
        let target = format!("{base}/fbdown?url={encoded}");
        let res = match http.call(
            &HttpCall::get(target)
                .header("content-type", "application/json")
                .header("user-agent", "btch/6.3.6")
                .header("x-client-version", "6.3.6"),
        ) {
            Ok(res) => res,
            Err(e) => {
                error_pertama.get_or_insert(e);
                continue;
            }
        };
        let body = res.json().unwrap_or(Value::Null);
        if body.get("status").and_then(Value::as_bool) != Some(true) {
            error_pertama.get_or_insert(HttpError {
                message: "Gagal mengambil data dari API".to_string(),
            });
            continue;
        }
        let hasil = bentuk_hasil(&body);
        let ada_media = hasil["result"]["medias"]
            .as_array()
            .is_some_and(|a| !a.is_empty());
        if ada_media {
            return Ok(hasil);
        }
        kosong.get_or_insert(hasil);
    }

    if let Some(hasil) = kosong {
        Ok(hasil)
    } else {
        Err(error_pertama.unwrap_or(HttpError {
            message: "Gagal mengambil data dari API".to_string(),
        }))
    }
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

    #[derive(Debug)]
    struct StubHttp {
        dilihat: Mutex<Vec<HttpCall>>,
        balasan: Mutex<Vec<String>>,
    }

    impl StubHttp {
        fn baru(balasan: &str) -> Self {
            Self::baru_urut(&[balasan])
        }

        fn baru_urut(balasan: &[&str]) -> Self {
            Self {
                dilihat: Mutex::new(Vec::new()),
                balasan: Mutex::new(balasan.iter().map(|s| (*s).to_string()).collect()),
            }
        }
    }

    impl HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat HttpCall::call")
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
            let idx = {
                let mut p = self.dilihat.lock().unwrap();
                p.push(req.clone());
                p.len() - 1
            };
            let body = {
                let b = self.balasan.lock().unwrap();
                b.get(idx).or_else(|| b.last()).cloned().unwrap_or_default()
            };
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    fn header(req: &HttpCall, nama: &str) -> Option<String> {
        req.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.clone())
    }

    #[test]
    fn hd_dan_sd_masuk_urutan_hd_lalu_sd() {
        let http = StubHttp::baru(
            r#"{"status":true,"title":"Uji","HD":"https://cdn/hd.mp4",
                "Normal_video":"https://cdn/sd.mp4"}"#,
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

        let p = http.dilihat.lock().unwrap();
        assert_eq!(
            p[0].url,
            "https://backend1.tioo.eu.org/fbdown\
             ?url=https:%2F%2Fwww.facebook.com%2Fwatch%3Fv%3Dxxx"
        );
        assert_eq!(header(&p[0], "user-agent").as_deref(), Some("btch/6.3.6"));
        assert_eq!(header(&p[0], "x-client-version").as_deref(), Some("6.3.6"));
        assert_eq!(
            header(&p[0], "content-type").as_deref(),
            Some("application/json")
        );
    }

    #[test]
    fn backend_pertama_kosong_jatuh_ke_backend_berikutnya() {
        let http = StubHttp::baru_urut(&[
            r#"{"status":true,"HD":null,"Normal_video":null}"#,
            r#"{"status":true,"HD":"https://cdn/hd.mp4","Normal_video":null}"#,
        ]);
        let hasil = fbdown(&http, "u").unwrap();
        assert_eq!(hasil["status"], true);
        assert_eq!(hasil["result"]["medias"][0]["url"], "https://cdn/hd.mp4");
        let p = http.dilihat.lock().unwrap();
        assert_eq!(p.len(), 2);
        assert!(p[0].url.starts_with("https://backend1.tioo.eu.org/"));
        assert!(p[1].url.starts_with("https://backend2.tioo.eu.org/"));
    }

    #[test]
    fn hanya_satu_kualitas_tetap_valid() {
        let sd = StubHttp::baru(r#"{"status":true,"Normal_video":"https://cdn/s.mp4"}"#);
        let hasil = fbdown(&sd, "u").unwrap();
        assert_eq!(hasil["result"]["medias"].as_array().unwrap().len(), 1);
        assert_eq!(hasil["result"]["title"], "", "title hilang jadi kosong");

        let kosong = StubHttp::baru(r#"{"status":true,"HD":"","Normal_video":""}"#);
        let hasil = fbdown(&kosong, "u").unwrap();
        assert_eq!(hasil["status"], true);
        assert!(hasil["result"]["medias"].as_array().unwrap().is_empty());
    }

    #[test]
    fn title_non_string_atau_hilang_menjadi_string_kosong() {
        for (body, hope) in [
            (
                r#"{"status":true,"title":0,"HD":"https://cdn/hd.mp4"}"#,
                json!(""),
            ),
            (
                r#"{"status":true,"title":false,"HD":"https://cdn/hd.mp4"}"#,
                json!(""),
            ),
            (
                r#"{"status":true,"title":null,"HD":"https://cdn/hd.mp4"}"#,
                json!(""),
            ),
            (r#"{"status":true,"HD":"https://cdn/hd.mp4"}"#, json!("")),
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
