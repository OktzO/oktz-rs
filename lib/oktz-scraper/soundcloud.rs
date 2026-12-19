//! Pencarian lagu lewat API seluler SoundCloud.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};

use crate::common::{encode_uri_component, field};

const BASE_URL: &str = "https://api-mobi.soundcloud.com/search";
const CLIENT_ID: &str = "KKzJxmw11tYpCs6T24P4uUYhqmjalG6M";

/// Encode komponen query dengan spasi `+` dan `:`, `$`, `,` dibiarkan.
fn encode_query(s: &str) -> String {
    encode_uri_component(s)
        .replace("%20", "+")
        .replace("%3A", ":")
        .replace("%24", "$")
        .replace("%2C", ",")
}

fn url_pencarian(query: &str) -> String {
    format!(
        "{BASE_URL}?q={}&client_id={}&stage=",
        encode_query(query),
        encode_query(CLIENT_ID)
    )
}

fn durasi_ms(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() {
                Some(0.0)
            } else {
                s.parse::<f64>().ok()
            }
        }
        Some(Value::Null) => Some(0.0),
        _ => None,
    }
}

/// Format durasi `m:ss`.
fn format_durasi(ms: Option<&Value>) -> String {
    let Some(ms) = durasi_ms(ms) else {
        return "-".to_string();
    };
    let total = (ms / 1000.0).floor();
    if !total.is_finite() || total < 0.0 {
        return "-".to_string();
    }
    let menit = (total / 60.0).floor() as u64;
    let detik = (total % 60.0) as u64;
    format!("{menit}:{detik:02}")
}

/// Objek kegagalan `{ success: false, query, status, message }`.
fn gagal(query: &str, status: u16, message: &str) -> Value {
    json!({
        "success": false,
        "query": query,
        "status": status,
        "message": message,
    })
}

/// Cari lagu SoundCloud dan kembalikan daftar hasil.
pub fn search_sound_cloud(http: &dyn HttpGet, query: &str) -> Result<Value, HttpError> {
    let res = match http.call(
        &HttpCall::get(url_pencarian(query))
            .header("Accept", "application/json, text/javascript, */*; q=0.1")
            .header("Content-Type", "application/json")
            .header("User-Agent", "Mozilla/5.0")
            .terima_semua_status(),
    ) {
        Ok(r) => r,
        Err(e) => return Ok(gagal(query, 500, &e.message)),
    };
    if !(200..300).contains(&res.status) {
        return Ok(gagal(
            query,
            res.status,
            &format!("Request failed with status code {}", res.status),
        ));
    }

    let data: Value = res.json().unwrap_or(Value::Null);
    let items: Vec<Value> = match data.get("collection") {
        Some(Value::Array(items)) => items.clone(),
        None | Some(Value::Null) => Vec::new(),
        Some(_) => return Ok(gagal(query, 500, "collection bukan array")),
    };

    let results: Vec<Value> = items.iter().map(petakan_lagu).collect();
    Ok(json!({
        "success": true,
        "query": query,
        "total": results.len(),
        "results": results,
    }))
}

fn teks_track(v: Option<&Value>) -> Value {
    match v.and_then(Value::as_str).filter(|s| !s.is_empty()) {
        Some(s) => Value::String(s.to_string()),
        None => Value::Null,
    }
}

fn angka_track(v: Option<&Value>) -> Value {
    match v {
        Some(Value::Number(n)) => Value::Number(n.clone()),
        Some(Value::String(s)) if !s.is_empty() => Value::String(s.clone()),
        Some(Value::Bool(true)) => Value::Bool(true),
        _ => json!(0),
    }
}

fn petakan_lagu(track: &Value) -> Value {
    let mut o = Map::new();
    for kunci in ["id", "title"] {
        if let Some(v) = track.get(kunci) {
            o.insert(kunci.to_string(), v.clone());
        }
    }
    o.insert(
        "artist".to_string(),
        teks_track(field(track, "user.username")),
    );
    if let Some(v) = track.get("duration") {
        o.insert("duration_ms".to_string(), v.clone());
    }
    o.insert(
        "duration".to_string(),
        Value::String(format_durasi(track.get("duration"))),
    );
    for (kunci, hasil) in [("permalink_url", "url"), ("artwork_url", "artwork")] {
        if let Some(v) = track.get(kunci) {
            o.insert(hasil.to_string(), v.clone());
        }
    }
    o.insert("genre".to_string(), teks_track(track.get("genre")));
    o.insert(
        "plays".to_string(),
        angka_track(track.get("playback_count")),
    );
    o.insert("likes".to_string(), angka_track(track.get("likes_count")));
    Value::Object(o)
}

#[cfg(test)]
fn dummy_res(status: u16, body: &str) -> oktz_plugin_api::HttpResponse {
    oktz_plugin_api::HttpResponse {
        status,
        body: oktz_plugin_api::HttpBody::Bytes {
            data: std::sync::Arc::from(body.as_bytes()),
            mimetype: None,
        },
        headers: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Stub HTTP yang mencatat permintaan dan membalas status/body tetap.
    #[derive(Debug)]
    struct StubHttp {
        permintaan: Mutex<Vec<HttpCall>>,
        status: u16,
        balasan: String,
        gagal: bool,
    }

    impl StubHttp {
        fn baru(status: u16, balasan: &str) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                status,
                balasan: balasan.to_string(),
                gagal: false,
            }
        }
    }

    impl oktz_plugin_api::HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_json(
            &self,
            _url: &str,
            _body: &Value,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini cuma GET")
        }
        fn post_form(
            &self,
            _url: &str,
            _form: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini cuma GET")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini cuma GET")
        }
        fn call(&self, req: &HttpCall) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            if self.gagal {
                return Err(HttpError {
                    message: "koneksi gagal".to_string(),
                });
            }
            Ok(dummy_res(self.status, &self.balasan))
        }
    }

    const KOLEKSI: &str = r#"{"collection":[
        {"id":123,"title":"Lagu Satu","user":{"username":"Artis"},
         "duration":215000,"permalink_url":"https://s/1","artwork_url":"https://a/1.jpg",
         "genre":"Jazz","playback_count":4321,"likes_count":10},
        {"id":124,"title":"Tanpa Data","user":{},"duration":null,
         "permalink_url":"https://s/2","genre":"","playback_count":0,"likes_count":null}
    ]}"#;

    #[test]
    fn memetakan_hasil_dan_menaati_format_durasi() {
        let http = StubHttp::baru(200, KOLEKSI);
        let hasil = search_sound_cloud(&http, "jazz").unwrap();

        assert_eq!(hasil["success"], true);
        assert_eq!(hasil["query"], "jazz");
        assert_eq!(hasil["total"], 2);
        let results = hasil["results"].as_array().unwrap();

        assert_eq!(results[0]["id"], 123);
        assert_eq!(results[0]["artist"], "Artis");
        assert_eq!(results[0]["duration_ms"], 215000);
        assert_eq!(results[0]["duration"], "3:35");
        assert_eq!(results[0]["url"], "https://s/1");
        assert_eq!(results[0]["artwork"], "https://a/1.jpg");
        assert_eq!(results[0]["genre"], "Jazz");
        assert_eq!(results[0]["plays"], 4321);
        assert_eq!(results[0]["likes"], 10);

        // `user: {}` menghasilkan `artist: null`, `duration: null` menjadi
        // `"0:00"`, `genre: ""` menjadi null, dan `artwork_url` yang hilang
        // tidak ikut.
        assert_eq!(results[1]["artist"], Value::Null);
        assert_eq!(results[1]["duration_ms"], Value::Null);
        assert_eq!(results[1]["duration"], "0:00");
        assert_eq!(results[1]["genre"], Value::Null);
        assert_eq!(results[1]["plays"], 0);
        assert_eq!(results[1]["likes"], 0);
        assert!(results[1].get("artwork").is_none());
        assert_eq!(
            results[0]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            [
                "id",
                "title",
                "artist",
                "duration_ms",
                "duration",
                "url",
                "artwork",
                "genre",
                "plays",
                "likes"
            ]
        );

        // Query `stage=` tetap ikut walau kosong.
        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(
            p[0].url,
            "https://api-mobi.soundcloud.com/search?q=jazz&client_id=KKzJxmw11tYpCs6T24P4uUYhqmjalG6M&stage="
        );
        let cari = |nama: &str| {
            p[0].headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(nama))
                .map(|(_, v)| v.clone())
        };
        assert_eq!(cari("User-Agent"), Some("Mozilla/5.0".to_string()));
        assert_eq!(cari("Content-Type"), Some("application/json".to_string()));
        assert_eq!(
            cari("Accept"),
            Some("application/json, text/javascript, */*; q=0.1".to_string())
        );
    }

    #[test]
    fn query_di_encode_dengan_spasi_plus() {
        let http = StubHttp::baru(200, KOLEKSI);
        search_sound_cloud(&http, "jazz hits & more").unwrap();
        // Spasi `+`, `&` jadi `%26`.
        {
            let p = http.permintaan.lock().unwrap();
            assert!(p[0].url.contains("q=jazz+hits+%26+more"), "{}", p[0].url);
        }

        // `:`, `$`, `,`, `!` dibiarkan; spasi menjadi `+`.
        search_sound_cloud(&http, "a:b$c,d!e").unwrap();
        let p = http.permintaan.lock().unwrap();
        assert!(p[1].url.contains("q=a:b$c,d!e"), "{}", p[1].url);
    }

    #[test]
    fn collection_kosong_hanya_menghasilkan_lagu_kosong() {
        for balasan in [r#"{"collection":[]}"#, r#"{}"#, "bukan json"] {
            let http = StubHttp::baru(200, balasan);
            let hasil = search_sound_cloud(&http, "x").unwrap();
            assert_eq!(hasil["success"], true, "balasan {balasan}");
            assert_eq!(hasil["total"], 0);
            assert_eq!(hasil["results"].as_array().unwrap().len(), 0);
        }
    }

    #[test]
    fn collection_non_array_menjadi_error() {
        let http = StubHttp::baru(200, r#"{"collection":{"a":1}}"#);
        let hasil = search_sound_cloud(&http, "x").unwrap();
        assert_eq!(hasil["success"], false);
        assert_eq!(hasil["status"], 500);
        assert_eq!(hasil["message"], "collection bukan array");
    }

    #[test]
    fn status_bukan_2xx_memakai_pesan_status() {
        let http = StubHttp::baru(404, "{}");
        let hasil = search_sound_cloud(&http, "x").unwrap();
        assert_eq!(hasil["success"], false);
        assert_eq!(hasil["query"], "x");
        assert_eq!(hasil["status"], 404);
        assert_eq!(hasil["message"], "Request failed with status code 404");
    }

    #[test]
    fn kegagalan_jaringan_memakai_status_500() {
        let mut http = StubHttp::baru(200, "{}");
        http.gagal = true;
        let hasil = search_sound_cloud(&http, "x").unwrap();
        assert_eq!(hasil["success"], false);
        assert_eq!(hasil["status"], 500);
        assert_eq!(hasil["message"], "koneksi gagal");
    }

    #[test]
    fn durasi_meniru_pembulatan_dan_pad_start() {
        assert_eq!(format_durasi(Some(&json!(0))), "0:00");
        assert_eq!(format_durasi(Some(&json!(1000))), "0:01");
        assert_eq!(format_durasi(Some(&json!(60000))), "1:00");
        assert_eq!(format_durasi(Some(&json!(3599000))), "59:59");
        // Pembulatan durasi ke bawah.
        assert_eq!(format_durasi(Some(&json!(1999))), "0:01");
        // String numerik tetap dihitung.
        assert_eq!(format_durasi(Some(&json!("90000"))), "1:30");
        assert_eq!(format_durasi(Some(&json!("abc"))), "-");
        assert_eq!(format_durasi(None), "-");
    }
}
