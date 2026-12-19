//! Dua POST ke convertico.com: ambil info lagu lalu tautan unduhan.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value};

use crate::common::encode_uri_component;

const BASE: &str = "https://convertico.com/";
const ENDPOINT: &str = "https://convertico.com/soundcloud-downloader/soundcloud-downloader.php";

/// Encode `application/x-www-form-urlencoded`: spasi `+`, alfanumerik dan
/// `* - . _` dibiarkan.
fn form_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b' ' => out.push('+'),
            b'*' | b'-' | b'.' | b'_' => out.push(b as char),
            _ if b.is_ascii_alphanumeric() => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn form_body(bagian: &[(&str, String)]) -> String {
    bagian
        .iter()
        .map(|(k, v)| format!("{}={}", form_escape(k), form_escape(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Header umum kedua POST.
fn header_dasar(req: HttpCall) -> HttpCall {
    req.header("accept", "*/*")
        .header("origin", BASE)
        .header("referer", format!("{BASE}soundcloud-downloader/"))
        .header(
            "user-agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
        )
        .header("content-type", "application/x-www-form-urlencoded;charset=utf-8")
}

fn angka_opsional(v: Option<&Value>) -> Option<f64> {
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

fn status_benar(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        _ => false,
    }
}

fn angka_ribuan(n: f64) -> String {
    if n.is_nan() {
        return "NaN".to_string();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    let teks = format!("{n}");
    let (bulat, desimal) = match teks.split_once('.') {
        Some((a, b)) => (a.to_string(), Some(b.to_string())),
        None => (teks.clone(), None),
    };
    let negatif = bulat.starts_with('-');
    let digit = bulat.trim_start_matches('-');
    let mut keluar = String::new();
    for (i, c) in digit.chars().enumerate() {
        if i > 0 && (digit.len() - i) % 3 == 0 {
            keluar.push(',');
        }
        keluar.push(c);
    }
    if negatif {
        keluar.insert(0, '-');
    }
    match desimal {
        Some(d) => format!("{keluar}.{d}"),
        None => keluar,
    }
}

fn locale_number(v: &Value, nama: &str) -> Result<String, HttpError> {
    match v {
        Value::Null => Err(HttpError {
            message: format!("field {nama} tidak ada"),
        }),
        Value::String(s) => Ok(s.clone()),
        Value::Bool(b) => Ok(b.to_string()),
        Value::Number(n) => Ok(angka_ribuan(n.as_f64().unwrap_or(f64::NAN))),
        _ => Err(HttpError {
            message: format!("field {nama} bukan angka"),
        }),
    }
}

fn fixed2(n: f64) -> String {
    if n.is_nan() {
        "NaN".to_string()
    } else if n.is_infinite() {
        if n > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
    } else {
        format!("{n:.2}")
    }
}

/// Ambil info lagu dan tautan unduhan SoundCloud.
pub fn scdl(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let res_info = http.call(&header_dasar(HttpCall::post(ENDPOINT)).form(form_body(&[
        ("action", "fetch".to_string()),
        ("url", url.to_string()),
    ])))?;
    let info = res_info.json().unwrap_or(Value::Null);
    if !status_benar(info.get("status")) {
        return Err(HttpError {
            message: "Gagal mengambil info lagu".to_string(),
        });
    }

    let res_dl = http.call(&header_dasar(HttpCall::post(ENDPOINT)).form(form_body(&[
        ("action", "download".to_string()),
        ("url", url.to_string()),
        ("quality", "192".to_string()),
        ("is_playlist", "0".to_string()),
    ])))?;
    let dl = res_dl.json().unwrap_or(Value::Null);
    let Some(file_url) = dl
        .get("file_url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Err(HttpError {
            message: "Gagal generate link download".to_string(),
        });
    };
    let download_url = format!(
        "{BASE}soundcloud-downloader/{}",
        file_url
            .split('/')
            .map(encode_uri_component)
            .collect::<Vec<_>>()
            .join("/")
    );

    let views = info
        .get("view_count")
        .ok_or_else(|| HttpError {
            message: "field view_count tidak ada".to_string(),
        })
        .and_then(|v| locale_number(v, "view_count"))?;
    let likes = info
        .get("like_count")
        .ok_or_else(|| HttpError {
            message: "field like_count tidak ada".to_string(),
        })
        .and_then(|v| locale_number(v, "like_count"))?;

    let duration = match angka_opsional(info.get("duration")) {
        Some(durasi) if durasi.is_finite() && durasi >= 0.0 => {
            let menit = (durasi / 60.0).floor();
            let detik = durasi % 60.0;
            let detik = if detik.fract() == 0.0 {
                format!("{:02}", detik as u64)
            } else {
                format!("{detik}")
            };
            format!("{menit:.0}:{detik}")
        }
        _ => "-".to_string(),
    };

    let mut out = Map::new();
    for (kunci, sumber) in [("title", "title"), ("uploader", "author")] {
        if let Some(v) = info.get(sumber).filter(|v| !v.is_null()) {
            out.insert(kunci.to_string(), v.clone());
        }
    }
    out.insert("duration".to_string(), Value::String(duration));
    out.insert("views".to_string(), Value::String(views));
    out.insert("likes".to_string(), Value::String(likes));
    if let Some(v) = info.get("thumbnail").filter(|v| !v.is_null()) {
        out.insert("thumbnail".to_string(), v.clone());
    }
    let ukuran = angka_opsional(dl.get("size"))
        .filter(|n| n.is_finite())
        .map(|n| n / 1024.0 / 1024.0);
    out.insert(
        "size".to_string(),
        Value::String(match ukuran {
            Some(n) => format!("{} MB", fixed2(n)),
            None => "-".to_string(),
        }),
    );
    if let Some(v) = dl.get("format").filter(|v| !v.is_null()) {
        out.insert("format".to_string(), v.clone());
    }
    out.insert("download_url".to_string(), Value::String(download_url));
    Ok(Value::Object(out))
}

/// Bantu test: balas `HttpResponse` tetap tanpa jaringan.
#[cfg(test)]
fn dummy_res(body: &str) -> oktz_plugin_api::HttpResponse {
    oktz_plugin_api::HttpResponse {
        status: 200,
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
    use oktz_plugin_api::{HttpBody, HttpCall as Call};
    use serde_json::json;
    use std::sync::Mutex;

    /// Stub HTTP yang membalas body berurutan.
    #[derive(Debug)]
    struct StubHttp {
        permintaan: Mutex<Vec<Call>>,
        balasan: Mutex<Vec<String>>,
        hitung: Mutex<usize>,
    }

    impl StubHttp {
        fn baru(balasan: &[&str]) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: Mutex::new(balasan.iter().map(|s| s.to_string()).collect()),
                hitung: Mutex::new(0),
            }
        }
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
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_form(
            &self,
            _url: &str,
            _form: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini tidak multipart")
        }
        fn call(&self, req: &Call) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            let mut hitung = self.hitung.lock().unwrap();
            let balasan = self.balasan.lock().unwrap();
            let i = (*hitung).min(balasan.len().saturating_sub(1));
            *hitung += 1;
            Ok(dummy_res(&balasan[i]))
        }
    }

    const INFO: &str = r#"{"status":true,"title":"Judul Lagu","author":"Artis",
        "duration":215,"view_count":1234567,"like_count":890,
        "thumbnail":"https://t/1.jpg"}"#;
    const DL: &str = r#"{"file_url":"/mp3/lagu satu (remix).mp3","size":5242880,
        "format":"mp3"}"#;

    #[test]
    fn dua_post_dengan_body_form_dan_url_encode_uri_component() {
        let http = StubHttp::baru(&[INFO, DL]);
        let hasil = scdl(&http, "https://soundcloud.com/a/lagu").unwrap();

        assert_eq!(hasil["title"], "Judul Lagu");
        assert_eq!(hasil["uploader"], "Artis");
        assert_eq!(hasil["duration"], "3:35");
        assert_eq!(hasil["views"], "1,234,567");
        assert_eq!(hasil["likes"], "890");
        assert_eq!(hasil["thumbnail"], "https://t/1.jpg");
        assert_eq!(hasil["size"], "5.00 MB");
        assert_eq!(hasil["format"], "mp3");
        // `file_url` diawali `/`, jadi hasil join punya dua garis miring.
        assert_eq!(
            hasil["download_url"],
            "https://convertico.com/soundcloud-downloader//mp3/lagu%20satu%20(remix).mp3"
        );
        assert_eq!(
            hasil
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            [
                "title",
                "uploader",
                "duration",
                "views",
                "likes",
                "thumbnail",
                "size",
                "format",
                "download_url"
            ]
        );

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 2);
        for req in p.iter() {
            assert_eq!(req.url, ENDPOINT);
            let cari = |nama: &str| {
                req.headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(nama))
                    .map(|(_, v)| v.clone())
            };
            assert_eq!(cari("accept"), Some("*/*".to_string()));
            assert_eq!(cari("origin"), Some(BASE.to_string()));
            assert_eq!(
                cari("referer"),
                Some("https://convertico.com/soundcloud-downloader/".to_string())
            );
            assert!(cari("user-agent").unwrap().contains("Chrome/120.0.0.0"));
        }
        assert_eq!(
            p[0].body,
            Some(HttpBody::Form(
                "action=fetch&url=https%3A%2F%2Fsoundcloud.com%2Fa%2Flagu".to_string()
            ))
        );
        assert_eq!(
            p[1].body,
            Some(HttpBody::Form(
                "action=download&url=https%3A%2F%2Fsoundcloud.com%2Fa%2Flagu&quality=192&is_playlist=0"
                    .to_string()
            ))
        );
    }

    #[test]
    fn status_info_false_berhenti_di_permintaan_pertama() {
        for balasan in [r#"{"status":false}"#, "bukan json"] {
            let http = StubHttp::baru(&[balasan]);
            let galat = scdl(&http, "https://s/1").unwrap_err();
            assert_eq!(galat.message, "Gagal mengambil info lagu");
            assert_eq!(http.permintaan.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn file_url_kosong_berhenti_di_permintaan_kedua() {
        let http = StubHttp::baru(&[INFO, r#"{"status":true}"#]);
        let galat = scdl(&http, "https://s/1").unwrap_err();
        assert_eq!(galat.message, "Gagal generate link download");
        assert_eq!(http.permintaan.lock().unwrap().len(), 2);
    }

    #[test]
    fn view_count_atau_like_count_hilang_menjadi_error() {
        let tanpa_like = r#"{"status":true,"duration":10,"view_count":5}"#;
        let http = StubHttp::baru(&[tanpa_like, DL]);
        let galat = scdl(&http, "https://s/1").unwrap_err();
        assert_eq!(galat.message, "field like_count tidak ada");

        let tanpa_view = r#"{"status":true,"duration":10,"like_count":5}"#;
        let http = StubHttp::baru(&[tanpa_view, DL]);
        let galat = scdl(&http, "https://s/1").unwrap_err();
        assert_eq!(galat.message, "field view_count tidak ada");
    }

    #[test]
    fn field_hilang_tetap_menghasilkan_durasi_dan_size_nan() {
        let http = StubHttp::baru(&[
            r#"{"status":1,"view_count":0,"like_count":0}"#,
            r#"{"file_url":"/a.mp3"}"#,
        ]);
        let hasil = scdl(&http, "https://s/1").unwrap();
        assert_eq!(hasil["duration"], "-");
        assert_eq!(hasil["size"], "-");
        assert_eq!(hasil["views"], "0");
        assert_eq!(
            hasil["download_url"],
            "https://convertico.com/soundcloud-downloader//a.mp3"
        );
        assert!(hasil.get("title").is_none());
        assert!(hasil.get("thumbnail").is_none());
        assert!(hasil.get("format").is_none());
    }

    #[test]
    fn kelompok_ribuan_dan_bulat_dua_digit() {
        assert_eq!(locale_number(&json!(1234), "x").unwrap(), "1,234");
        assert_eq!(locale_number(&json!(-1234567), "x").unwrap(), "-1,234,567");
        assert_eq!(locale_number(&json!(999), "x").unwrap(), "999");
        assert_eq!(locale_number(&json!("1234"), "x").unwrap(), "1234");
        assert_eq!(locale_number(&json!(true), "x").unwrap(), "true");
        assert_eq!(
            locale_number(&Value::Null, "x").unwrap_err().message,
            "field x tidak ada"
        );
        assert_eq!(fixed2(f64::NAN), "NaN");
        assert_eq!(fixed2(2.5), "2.50");
        assert_eq!(fixed2(1.0 / 3.0), "0.33");
    }
}
