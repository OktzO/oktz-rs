//! Scraper Dailymotion lewat `vidomon.com`.
//!
//! POST form ke endpoint video-data, lalu pilih media mp4 yang tersedia dengan
//! kualitas tertinggi. Kualitas yang tidak bisa diparse tidak mengubah urutan
//! kandidat.

use std::cmp::Ordering;

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};

use crate::common::encode_uri_component;

/// Empat oktet IP acak untuk header proxy.
fn ip_acak() -> String {
    (0..4)
        .map(|_| rand::random_range(0..255).to_string())
        .collect::<Vec<_>>()
        .join(".")
}

fn kualitas(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    if let Some(n) = v.as_f64() {
        return Some(n);
    }
    let s = v.as_str()?.trim_start();
    let akhir = s
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
        .unwrap_or(s.len());
    if akhir == 0 {
        return None;
    }
    s[..akhir].parse::<f64>().ok()
}

fn banding_kualitas(a: &Value, b: &Value) -> Ordering {
    let ka = kualitas(a.get("quality"));
    let kb = kualitas(b.get("quality"));
    match (ka, kb) {
        (Some(ka), Some(kb)) => kb.partial_cmp(&ka).unwrap_or(Ordering::Equal),
        _ => Ordering::Equal,
    }
}

/// Ambil media Dailymotion dan pilih mp4 terbaik.
pub fn dailymotion_dl(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let fake_ip = ip_acak();
    let body = format!("url={}", encode_uri_component(url));
    let res = http.call(
        &HttpCall::post("https://vidomon.com/wp-json/aio-dl/video-data/")
            .header(
                "user-agent",
                "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 Chrome/148.0.0.0 Mobile Safari/537.36",
            )
            .header(
                "referer",
                format!("https://vidomon.com/dailymotion-video-downloader/#url={url}"),
            )
            .header("x-forwarded-for", &fake_ip)
            .header("x-real-ip", &fake_ip)
            .form(body),
    )?;
    let data = res.json().ok_or_else(|| HttpError {
        message: "respons vidomon bukan JSON".to_string(),
    })?;

    let medias = match data.get("medias").and_then(Value::as_array) {
        Some(m) if !m.is_empty() => m,
        _ => {
            return Ok(json!({
                "status": false,
                "error": "Tidak ada media yang tersedia",
            }));
        }
    };

    let mut kandidat: Vec<&Value> = medias
        .iter()
        .filter(|m| {
            m.get("videoAvailable").and_then(Value::as_bool) == Some(true)
                && m.get("extension").and_then(Value::as_str) == Some("mp4")
        })
        .collect();
    kandidat.sort_by(|a, b| banding_kualitas(a, b));
    let best = kandidat.first().copied();

    let mut out = Map::new();
    out.insert("status".to_string(), Value::Bool(true));
    for kunci in ["title", "thumbnail", "duration", "source"] {
        if let Some(v) = data.get(kunci) {
            out.insert(kunci.to_string(), v.clone());
        }
    }
    let pilihan = best.unwrap_or(&medias[0]);
    out.insert(
        "video".to_string(),
        pilihan.get("url").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "quality".to_string(),
        pilihan.get("quality").cloned().unwrap_or(Value::Null),
    );
    out.insert("medias".to_string(), Value::Array(medias.clone()));
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Stub `HttpGet` yang mencatat permintaan dan membalas JSON tetap.
    #[derive(Debug, Default)]
    struct StubHttp {
        permintaan: Mutex<Vec<oktz_plugin_api::HttpCall>>,
        balasan: String,
    }

    impl oktz_plugin_api::HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini cuma POST")
        }
        fn post_json(
            &self,
            _url: &str,
            _body: &Value,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini pakai form, bukan JSON")
        }
        fn post_form(
            &self,
            _url: &str,
            _form: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini lewat HttpCall::call")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini tidak multipart")
        }
        fn call(
            &self,
            req: &oktz_plugin_api::HttpCall,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            Ok(oktz_plugin_api::HttpResponse {
                status: 200,
                body: oktz_plugin_api::HttpBody::Bytes {
                    data: std::sync::Arc::from(self.balasan.as_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    fn stub(balasan: &str) -> StubHttp {
        StubHttp {
            permintaan: Mutex::new(Vec::new()),
            balasan: balasan.to_string(),
        }
    }

    #[test]
    fn memilih_mp4_dengan_kualitas_tertinggi() {
        let http = stub(
            r#"{"title":"Judul","thumbnail":"https://t","duration":"1:2",
                "source":"dm","medias":[
                  {"videoAvailable":true,"extension":"mp4","quality":"360","url":"https://rendah"},
                  {"videoAvailable":true,"extension":"mp4","quality":"720","url":"https://tinggi"},
                  {"videoAvailable":false,"extension":"mp4","quality":"9999","url":"https://tidak"},
                  {"videoAvailable":true,"extension":"webm","quality":"8888","url":"https://bukanmp4"}
                ]}"#,
        );
        let hasil = dailymotion_dl(&http, "https://www.dailymotion.com/video/x").unwrap();
        assert_eq!(hasil["status"], true);
        assert_eq!(hasil["title"], "Judul");
        assert_eq!(hasil["video"], "https://tinggi");
        assert_eq!(hasil["quality"], "720");
        assert_eq!(hasil["medias"].as_array().unwrap().len(), 4);

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Post);
        assert_eq!(p[0].url, "https://vidomon.com/wp-json/aio-dl/video-data/");
        assert_eq!(
            p[0].body,
            Some(oktz_plugin_api::HttpBody::Form(
                "url=https%3A%2F%2Fwww.dailymotion.com%2Fvideo%2Fx".to_string()
            ))
        );
        let cari = |nama: &str| {
            p[0].headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(nama))
                .map(|(_, v)| v.clone())
        };
        assert!(cari("x-forwarded-for").unwrap().split('.').count() == 4);
        assert_eq!(cari("x-forwarded-for"), cari("x-real-ip"));
        assert_eq!(
            cari("referer").unwrap(),
            "https://vidomon.com/dailymotion-video-downloader/#url=https://www.dailymotion.com/video/x"
        );
    }

    #[test]
    fn tanpa_media_mengembalikan_status_false() {
        let http = stub(r#"{"medias":[]}"#);
        let hasil = dailymotion_dl(&http, "https://x").unwrap();
        assert_eq!(hasil["status"], false);
        assert_eq!(hasil["error"], "Tidak ada media yang tersedia");
    }

    #[test]
    fn kualitas_tidak_terparse_tidak_mengubah_urutan() {
        let http = stub(
            r#"{"medias":[
                 {"videoAvailable":true,"extension":"mp4","url":"https://a"},
                 {"videoAvailable":true,"extension":"mp4","quality":"abc","url":"https://b"}
               ]}"#,
        );
        let hasil = dailymotion_dl(&http, "https://x").unwrap();
        assert_eq!(hasil["video"], "https://a");
    }

    #[test]
    fn video_available_wajib_boolean_true() {
        let http = stub(
            r#"{"medias":[
                 {"videoAvailable":1,"extension":"mp4","quality":"1080","url":"https://a"},
                 {"videoAvailable":true,"extension":"mp4","quality":"720","url":"https://b"}
               ]}"#,
        );
        let hasil = dailymotion_dl(&http, "https://x").unwrap();
        assert_eq!(hasil["video"], "https://b");
    }
}
