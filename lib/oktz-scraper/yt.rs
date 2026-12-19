//! Konversi link YouTube lewat ssyoutube.com dengan signature SHA-256.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

const BASE_URL: &str = "https://ssyoutube.com";

/// Path endpoint konversi.
const API: &str = "/api/convert";

/// Salt signature API.
const SALT: &str = "384d5028ee4a399f6cae0175025a1708aa924fc0ccb08be1aa359cd856dd1639";

/// Timestamp tetap untuk parameter `_ts`.
const FIXED_TS: &str = "1765962059039";

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

const SATUAN: [&str; 7] = ["Bytes", "KB", "MB", "GB", "TB", "PB", "EB"];

/// Milidetik sejak epoch.
fn milidetik_sekarang() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Encode komponen query gaya RFC 3986: hanya alfanumerik dan `-._~` yang
/// dibiarkan, spasi menjadi `%20`.
fn encode_qs(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~') {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).as_bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

fn parse_byte(v: Option<&Value>) -> Option<f64> {
    let n = match v? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    (n.is_finite() && n > 0.0).then_some(n)
}

/// Format dua angka desimal dengan pembulatan setengah ke atas.
fn to_fixed_2(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_string();
    }
    if !x.is_finite() {
        return if x.is_sign_positive() {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    let y = x * 100.0;
    let dasar = if y >= 0.0 { y.floor() } else { y.ceil() };
    let n = if (y - dasar).abs() >= 0.5 {
        if y >= 0.0 { dasar + 1.0 } else { dasar - 1.0 }
    } else {
        dasar
    };
    let negatif = n < 0.0;
    let a = n.abs() as u64;
    format!(
        "{}{}.{:02}",
        if negatif { "-" } else { "" },
        a / 100,
        a % 100
    )
}

fn format_size(bytes: Option<&Value>) -> String {
    let Some(n) = parse_byte(bytes) else {
        return "Unknown".to_string();
    };
    let i = (n.ln() / 1024f64.ln()).floor();
    let satuan = SATUAN.get(i.max(0.0) as usize).copied().unwrap_or("EB");
    let nilai = n / 1024f64.powf(i);
    let teks = to_fixed_2(nilai);
    let singkat = teks.trim_end_matches('0').trim_end_matches('.').to_string();
    format!("{singkat} {satuan}")
}

/// SHA-256 dalam bentuk hex.
fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Konversi link YouTube lewat ssyoutube.com.
pub fn ssyoutube_download(http: &dyn HttpGet, video_url: &str) -> Result<Value, HttpError> {
    if video_url.is_empty()
        || (!video_url.contains("youtube.com") && !video_url.contains("youtu.be"))
    {
        return Ok(json!({
            "error": "URL tidak valid. Harap gunakan URL YouTube.",
        }));
    }

    let ts = milidetik_sekarang().to_string();
    let signature = sha256_hex(format!("{video_url}{ts}{SALT}").as_bytes());

    let body = [
        format!("sf_url={}", encode_qs(video_url)),
        format!("ts={}", encode_qs(&ts)),
        format!("_ts={}", encode_qs(FIXED_TS)),
        format!("_tsc={}", encode_qs("0")),
        format!("_s={}", encode_qs(&signature)),
    ]
    .join("&");

    let res = http.call(
        &HttpCall::post(format!("{BASE_URL}{API}"))
            .header("user-agent", UA)
            .header("accept", "application/json, text/plain, */*")
            .header(
                "content-type",
                "application/x-www-form-urlencoded;charset=UTF-8",
            )
            .header("origin", BASE_URL)
            .header("referer", format!("{BASE_URL}/"))
            .form(body),
    )?;

    let data = res.json().unwrap_or(Value::Null);
    let Some(url_data) = data.get("url").and_then(Value::as_array) else {
        return Ok(json!({
            "error": "Gagal mengambil data. Server mungkin memblokir request.",
        }));
    };

    let mut meta = Map::new();
    for (sumber, kunci) in [
        (data.get("id"), "id"),
        (data.get("meta").and_then(|m| m.get("title")), "title"),
        (data.get("meta").and_then(|m| m.get("duration")), "duration"),
        (data.get("thumb"), "thumbnail"),
    ] {
        if let Some(v) = sumber {
            meta.insert(kunci.to_string(), v.clone());
        }
    }

    let mut downloads: Vec<Value> = Vec::new();
    for item in url_data {
        let no_audio = matches!(item.get("no_audio"), Some(Value::Bool(true)))
            || item
                .get("no_audio")
                .and_then(Value::as_i64)
                .is_some_and(|n| n != 0);
        if no_audio {
            continue;
        }
        let mut out = Map::new();
        let quality = item
            .get("quality")
            .filter(|v| match v {
                Value::Null | Value::Bool(false) => false,
                Value::String(s) => !s.is_empty(),
                Value::Number(n) => n.as_f64() != Some(0.0),
                _ => true,
            })
            .or_else(|| item.get("subname"));
        if let Some(q) = quality {
            out.insert("quality".to_string(), q.clone());
        }
        if let Some(v) = item.get("ext") {
            out.insert("format".to_string(), v.clone());
        }
        out.insert(
            "size".to_string(),
            Value::String(format_size(item.get("filesize"))),
        );
        if let Some(v) = item.get("url") {
            out.insert("url".to_string(), v.clone());
        }
        if let Some(v) = item.get("audio") {
            out.insert("audio".to_string(), v.clone());
        }
        downloads.push(Value::Object(out));
    }

    Ok(json!({
        "meta": Value::Object(meta),
        "downloads": Value::Array(downloads),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Stub HTTP yang mencatat permintaan dan membalas body tetap.
    #[derive(Debug)]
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
            unreachable!("scraper ini lewat HttpCall::call")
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

    fn cari_header(p: &oktz_plugin_api::HttpCall, nama: &str) -> Option<String> {
        p.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.clone())
    }

    fn form(p: &oktz_plugin_api::HttpCall) -> String {
        match &p.body {
            Some(oktz_plugin_api::HttpBody::Form(f)) => f.clone(),
            lain => panic!("body bukan form: {lain:?}"),
        }
    }

    #[test]
    fn sha256_sama_dengan_vektor_standar() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // Panjang melewati satu blok (64 byte) dan batas padding 55/56/64.
        assert_eq!(
            sha256_hex(&vec![b'a'; 1_000]),
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 55]),
            "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 64]),
            "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb"
        );
    }

    #[test]
    fn encode_qs_memakai_rfc3986() {
        assert_eq!(
            encode_qs("https://x/y?a=1&b=2"),
            "https%3A%2F%2Fx%2Fy%3Fa%3D1%26b%3D2"
        );
        assert_eq!(encode_qs("a b"), "a%20b", "qs tidak memakai +");
        // `!'()*` ikut di-escape, `~` dibiarkan.
        assert_eq!(encode_qs("!'()*~"), "%21%27%28%29%2A~");
        assert_eq!(encode_qs("-._azAZ09"), "-._azAZ09");
        assert_eq!(encode_qs("Kobo"), "Kobo");
    }

    #[test]
    fn format_size_memakai_satuan_dan_pembulatan() {
        assert_eq!(
            format_size(Some(&json!(0))),
            "Unknown",
            "nol dianggap tidak ada"
        );
        assert_eq!(format_size(None), "Unknown");
        assert_eq!(format_size(Some(&json!("0"))), "Unknown");
        assert_eq!(format_size(Some(&json!(3449447))), "3.29 MB");
        assert_eq!(format_size(Some(&json!(1231355))), "1.17 MB");
        assert_eq!(format_size(Some(&json!(1024))), "1 KB");
        assert_eq!(format_size(Some(&json!(500))), "500 Bytes");
        // 3.125 dibulatkan ke atas menjadi 3.13.
        assert_eq!(format_size(Some(&json!(3200))), "3.13 KB");
        // Satuan besar tetap didukung.
        assert_eq!(format_size(Some(&json!(1024u64.pow(5)))), "1 PB");
        assert_eq!(format_size(Some(&json!([]))), "Unknown");
        assert_eq!(format_size(Some(&json!("abc"))), "Unknown");
    }

    #[test]
    fn url_bukan_youtube_tidak_pernah_minta_jaringan() {
        let http = stub("{}");
        // URL yang mengandung substring `youtube.com` tetap dianggap valid.
        for url in [
            "https://vimeo.com/1",
            "",
            "https://google.com/search?q=youtube",
            "not a url",
        ] {
            let hasil = ssyoutube_download(&http, url).unwrap();
            assert_eq!(
                hasil["error"],
                "URL tidak valid. Harap gunakan URL YouTube."
            );
        }
        assert!(
            http.permintaan.lock().unwrap().is_empty(),
            "tidak ada request"
        );
    }

    #[test]
    fn alur_sukses_menampilkan_meta_dan_daftar_unduhan() {
        let http = stub(
            r#"{
              "id": "dQw4w9WgXcQ",
              "meta": {"title": "Rick Astley", "duration": "3:33"},
              "thumb": "https://i.ytimg.com/hq.jpg",
              "url": [
                {"quality": "720", "ext": "mp4", "filesize": 0, "url": "https://a", "audio": false},
                {"quality": "", "subname": "audio", "ext": "m4a", "filesize": 3449447,
                 "url": "https://b", "audio": true, "no_audio": false},
                {"ext": "opus", "url": "https://c", "audio": true, "no_audio": 1},
                {"quality": "49"}
              ]
            }"#,
        );
        let hasil = ssyoutube_download(&http, "https://youtu.be/dQw4w9WgXcQ").unwrap();
        assert_eq!(hasil["meta"]["id"], "dQw4w9WgXcQ");
        assert_eq!(hasil["meta"]["title"], "Rick Astley");
        assert_eq!(hasil["meta"]["duration"], "3:33");
        assert_eq!(hasil["meta"]["thumbnail"], "https://i.ytimg.com/hq.jpg");

        let dl = hasil["downloads"].as_array().unwrap();
        // `no_audio` bernilai 1 dibuang; yang lain ikut walau `no_audio` hilang.
        assert_eq!(dl.len(), 3);
        assert_eq!(dl[0]["quality"], "720");
        assert_eq!(dl[0]["format"], "mp4");
        assert_eq!(dl[0]["size"], "Unknown");
        assert_eq!(dl[0]["audio"], false);
        // `quality` kosong memakai `subname`.
        assert_eq!(dl[1]["quality"], "audio");
        assert_eq!(dl[1]["size"], "3.29 MB");
        // Kunci `url` yang tidak ada tidak disertakan.
        assert!(dl[2].get("url").is_none(), "tidak ada url");
        assert_eq!(dl[2]["quality"], "49");
        assert_eq!(dl[2]["size"], "Unknown");
        assert!(dl[2].get("format").is_none(), "ext tidak ada");
        assert!(dl[2].get("audio").is_none(), "audio tidak ada");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Post);
        assert_eq!(p[0].url, "https://ssyoutube.com/api/convert");
        assert_eq!(
            cari_header(&p[0], "origin").as_deref(),
            Some("https://ssyoutube.com")
        );
        assert_eq!(
            cari_header(&p[0], "referer").as_deref(),
            Some("https://ssyoutube.com/")
        );
        assert_eq!(cari_header(&p[0], "user-agent").as_deref(), Some(UA));
        assert_eq!(
            cari_header(&p[0], "content-type").as_deref(),
            Some("application/x-www-form-urlencoded;charset=UTF-8")
        );
        assert_eq!(
            cari_header(&p[0], "accept").as_deref(),
            Some("application/json, text/plain, */*")
        );

        // Body form: urutan kunci tetap, signature = sha256(url+ts+salt).
        let body = form(&p[0]);
        let bagian: Vec<&str> = body.split('&').collect();
        assert_eq!(bagian.len(), 5, "body: {body}");
        assert_eq!(bagian[0], "sf_url=https%3A%2F%2Fyoutu.be%2FdQw4w9WgXcQ");
        assert!(bagian[1].starts_with("ts="), "bagian[1] = {}", bagian[1]);
        let ts = bagian[1].trim_start_matches("ts=");
        assert!(
            ts.chars().all(|c| c.is_ascii_digit()) && ts.len() == 13,
            "ts = {ts}"
        );
        assert_eq!(bagian[2], "_ts=1765962059039");
        assert_eq!(bagian[3], "_tsc=0");
        assert_eq!(
            bagian[4],
            format!(
                "_s={}",
                sha256_hex(format!("https://youtu.be/dQw4w9WgXcQ{ts}{SALT}").as_bytes())
            )
        );
    }

    #[test]
    fn url_array_kosong_menghasilkan_downloads_kosong() {
        let http = stub(r#"{"id":"x","url":[]}"#);
        let hasil = ssyoutube_download(&http, "https://youtube.com/watch?v=x").unwrap();
        assert!(hasil.get("error").is_none());
        assert_eq!(hasil["downloads"].as_array().unwrap().len(), 0);
        assert_eq!(hasil["meta"]["id"], "x");
        assert!(hasil["meta"].get("title").is_none(), "meta tidak ada");
        assert!(hasil["meta"].get("thumbnail").is_none(), "thumb tidak ada");
    }

    #[test]
    fn url_hilang_atau_kosong_memberi_teks_error_yang_pasti() {
        for balasan in [
            r#"{"id":"x"}"#,
            r#"{"url":null}"#,
            r#"{"url":""}"#,
            r#"{"url":0}"#,
            "bukan json",
        ] {
            let http = stub(balasan);
            let hasil = ssyoutube_download(&http, "https://youtu.be/x").unwrap();
            assert_eq!(
                hasil["error"], "Gagal mengambil data. Server mungkin memblokir request.",
                "balasan: {balasan}"
            );
        }
    }

    #[test]
    fn kegagalan_transport_mengembalikan_error() {
        #[derive(Debug)]
        struct Mati;
        impl oktz_plugin_api::HttpGet for Mati {
            fn get(&self, _: &str) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
                Err(HttpError {
                    message: "HTTP 403".into(),
                })
            }
            fn post_json(
                &self,
                _: &str,
                _: &Value,
            ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
                unreachable!()
            }
            fn post_form(
                &self,
                _: &str,
                _: &str,
            ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
                unreachable!()
            }
            fn post_multipart(
                &self,
                _: &str,
                _: &[(&str, oktz_plugin_api::HttpBody)],
            ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
                unreachable!()
            }
            fn call(
                &self,
                _: &oktz_plugin_api::HttpCall,
            ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
                Err(HttpError {
                    message: "HTTP 403".into(),
                })
            }
        }

        let err = ssyoutube_download(&Mati, "https://youtu.be/x").unwrap_err();
        assert_eq!(err.message, "HTTP 403");
    }
}
