//! Buat alamat email sementara dan baca inbox lewat temp-mail.io.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/125.0.0.0 Safari/537.36";

/// Buat alamat email sementara baru.
pub fn temp_mail_create(http: &dyn HttpGet) -> Result<Value, HttpError> {
    match alur_buat(http) {
        Ok(v) => Ok(v),
        Err(e) => Ok(json!({ "status": false, "error": e.message })),
    }
}

fn alur_buat(http: &dyn HttpGet) -> Result<Value, HttpError> {
    let res = http.call(
        &header(HttpCall::post(
            "https://api.internal.temp-mail.io/api/v3/email/new",
        ))
        .json(&json!({ "min_name_length": 10, "max_name_length": 12 })),
    )?;
    let data = res.json().unwrap_or(Value::Null);

    let mut o = Map::new();
    o.insert("status".to_string(), Value::Bool(true));
    if let Some(email) = data.get("email") {
        o.insert("email".to_string(), email.clone());
    }
    Ok(Value::Object(o))
}

/// Ambil daftar pesan untuk alamat email sementara.
pub fn temp_mail_inbox(http: &dyn HttpGet, email: &str) -> Result<Value, HttpError> {
    match alur_inbox(http, email) {
        Ok(v) => Ok(v),
        Err(e) => Ok(json!({ "status": false, "error": e.message })),
    }
}

fn alur_inbox(http: &dyn HttpGet, email: &str) -> Result<Value, HttpError> {
    let res = http.call(&header(HttpCall::get(format!(
        "https://api.internal.temp-mail.io/api/v3/email/{email}/messages"
    ))))?;
    let messages = match res.json() {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    };

    let mut o = Map::new();
    o.insert("status".to_string(), Value::Bool(true));
    o.insert("email".to_string(), json!(email));
    o.insert("count".to_string(), Value::from(messages.len() as u64));
    o.insert("messages".to_string(), Value::Array(messages));
    Ok(Value::Object(o))
}

/// Header permintaan temp-mail.io dengan token CORS acak per permintaan.
fn header(req: HttpCall) -> HttpCall {
    req.header("Content-Type", "application/json")
        .header("Application-Name", "web")
        .header("Application-Version", "4.0.0")
        .header("X-CORS-Header", generate_cors(15))
        .header("User-Agent", UA)
        .header("Referer", "https://temp-mail.io/")
}

fn generate_cors(panjang: usize) -> String {
    const ABJAD: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    (0..panjang)
        .map(|_| ABJAD[rand::random_range(0..ABJAD.len())] as char)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpResponse};
    use std::sync::{Arc, Mutex};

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
    }

    impl HttpGet for Stub {
        fn get(&self, _url: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call supaya header tercatat")
        }
        fn post_json(&self, _url: &str, _body: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_form(&self, _url: &str, _form: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini tidak multipart")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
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

    fn cari_header<'a>(req: &'a HttpCall, nama: &str) -> Option<&'a str> {
        req.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.as_str())
    }

    /// Token acak, jadi hanya bentuknya yang diperiksa.
    fn token_bentuk_ok(v: &str) -> bool {
        v.len() == 15 && v.bytes().all(|b| b.is_ascii_alphanumeric())
    }

    #[test]
    fn buat_email_mengirim_body_dan_header_yang_benar() {
        let http = Stub::baru(r#"{"email":"abc1234567@temp-mail.io"}"#);
        let hasil = temp_mail_create(&http).unwrap();
        assert_eq!(hasil["status"], true);
        assert_eq!(hasil["email"], "abc1234567@temp-mail.io");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Post);
        assert_eq!(
            p[0].url,
            "https://api.internal.temp-mail.io/api/v3/email/new"
        );
        assert_eq!(cari_header(&p[0], "content-type"), Some("application/json"));
        assert_eq!(cari_header(&p[0], "application-name"), Some("web"));
        assert_eq!(cari_header(&p[0], "application-version"), Some("4.0.0"));
        assert_eq!(cari_header(&p[0], "referer"), Some("https://temp-mail.io/"));
        assert!(token_bentuk_ok(
            cari_header(&p[0], "x-cors-header").unwrap()
        ));
        assert_eq!(
            p[0].body,
            Some(HttpBody::Bytes {
                data: Arc::from(br#"{"min_name_length":10,"max_name_length":12}"#.as_slice()),
                mimetype: Some("application/json".to_string()),
            })
        );
    }

    #[test]
    fn token_cors_berbeda_untuk_tiap_panggilan() {
        let http = Stub::baru(r#"{"email":"a@b.c"}"#);
        temp_mail_create(&http).unwrap();
        temp_mail_create(&http).unwrap();
        let p = http.permintaan.lock().unwrap();
        assert_ne!(p[0].headers, p[1].headers, "token harus diacak ulang");
    }

    #[test]
    fn inbox_menghitung_pesan_dan_mengembalikan_email_yang_diminta() {
        let http = Stub::baru(r#"[{"id":"1","subject":"halo"},{"id":"2","subject":"dunia"}]"#);
        let hasil = temp_mail_inbox(&http, "abc@temp-mail.io").unwrap();
        assert_eq!(hasil["status"], true);
        assert_eq!(hasil["email"], "abc@temp-mail.io");
        assert_eq!(hasil["count"], 2);
        assert_eq!(hasil["messages"][1]["subject"], "dunia");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Get);
        assert_eq!(
            p[0].url,
            "https://api.internal.temp-mail.io/api/v3/email/abc@temp-mail.io/messages"
        );
        assert!(p[0].body.is_none());
    }

    #[test]
    fn respons_bukan_array_menjadi_pesan_kosong() {
        for balasan in [
            r#"null"#,
            r#"[]"#,
            r#"{"hydra:member":[]}"#,
            "<html>halo</html>",
        ] {
            let http = Stub::baru(balasan);
            let hasil = temp_mail_inbox(&http, "a@b.c").unwrap();
            assert_eq!(hasil["count"], 0, "balasan {balasan}");
            assert_eq!(hasil["messages"], json!([]), "balasan {balasan}");
        }
    }

    #[test]
    fn galat_transport_kembali_sebagai_objek_status_false() {
        let hasil = temp_mail_create(&Stub::gagal("HTTP 429")).unwrap();
        assert_eq!(hasil["status"], false);
        assert_eq!(hasil["error"], "HTTP 429");

        let hasil = temp_mail_inbox(&Stub::gagal("HTTP 429"), "a@b.c").unwrap();
        assert_eq!(hasil["status"], false);
        assert_eq!(hasil["error"], "HTTP 429");
    }
}
