//! Ambil media Pinterest dari data relay di halaman pin.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

const BAHASA: &str = "id,en;q=0.9,en-GB;q=0.8,en-US;q=0.7";

const RELAY: &str = "__PWS_RELAY_REGISTER_COMPLETED_REQUEST__(";

fn teks_bersih(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn akhir_objek_json(s: &str, mulai: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    for (i, &c) in b.iter().enumerate().skip(mulai) {
        if in_str {
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn cari_pin(v: &Value) -> Option<Value> {
    match v {
        Value::Object(m) => {
            if let Some(p) = m.get("v3GetPinQueryv2").and_then(|p| p.get("data"))
                && p.is_object()
            {
                return Some(p.clone());
            }
            for x in m.values() {
                if let Some(p) = cari_pin(x) {
                    return Some(p);
                }
            }
            None
        }
        Value::Array(a) => a.iter().find_map(cari_pin),
        _ => None,
    }
}

fn ambil_pin(html: &str) -> Option<Value> {
    let mut idx = 0usize;
    while let Some(rel) = html[idx..].find(RELAY) {
        let start = idx + rel + RELAY.len();
        let bytes = html.as_bytes();
        let mut cursor = start;
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'"') {
            idx = start;
            continue;
        }
        cursor += 1;
        let mut esc = false;
        while let Some(&c) = bytes.get(cursor) {
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                cursor += 1;
                break;
            }
            cursor += 1;
        }
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b',') {
            idx = cursor;
            continue;
        }
        cursor += 1;
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'{') {
            idx = cursor;
            continue;
        }
        let Some(end) = akhir_objek_json(html, cursor) else {
            break;
        };
        if let Ok(v) = serde_json::from_str::<Value>(&html[cursor..end])
            && let Some(pin) = cari_pin(&v)
        {
            return Some(pin);
        }
        idx = end;
    }
    None
}

fn nilai_teks(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn kumpulkan_video(v: &Value, out: &mut Vec<(String, i64, i64)>) {
    match v {
        Value::Object(m) => {
            if let Some(url) = m.get("url").and_then(Value::as_str)
                && url.starts_with("http")
                && url.contains("/videos/")
                && url
                    .split('?')
                    .next()
                    .is_some_and(|u| u.to_ascii_lowercase().ends_with(".mp4"))
                && !out.iter().any(|(u, _, _)| u == url)
            {
                let height = m.get("height").and_then(Value::as_i64).unwrap_or(0);
                let width = m.get("width").and_then(Value::as_i64).unwrap_or(0);
                out.push((url.to_string(), height, width));
            }
            for x in m.values() {
                kumpulkan_video(x, out);
            }
        }
        Value::Array(a) => {
            for x in a {
                kumpulkan_video(x, out);
            }
        }
        _ => {}
    }
}

fn gambar_dari_pin(pin: &Value) -> Option<String> {
    for key in [
        "images_orig",
        "images_1200x",
        "images_736x",
        "images_600x315",
        "images_474x",
    ] {
        if let Some(url) = pin
            .get(key)
            .and_then(|v| v.get("url").or(Some(v)))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| s.starts_with("http"))
        {
            return Some(url.to_string());
        }
    }
    pin.get("imageLargeUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.starts_with("http"))
        .map(str::to_string)
}

fn pin_ke_hasil(pin: &Value) -> Value {
    let mut hasil = Map::new();
    let title = teks_bersih(pin.get("title"))
        .or_else(|| teks_bersih(pin.get("gridTitle")))
        .or_else(|| teks_bersih(pin.get("seoTitle")))
        .unwrap_or_default();
    hasil.insert("title".to_string(), Value::String(title));
    hasil.insert(
        "description".to_string(),
        Value::String(
            teks_bersih(pin.get("description"))
                .or_else(|| teks_bersih(pin.get("closeupUnifiedDescription")))
                .unwrap_or_else(|| "-".to_string()),
        ),
    );

    let attr = pin
        .get("pinner")
        .filter(|v| v.is_object())
        .or_else(|| pin.get("closeupAttribution"))
        .or_else(|| pin.get("nativeCreator"));
    let mut author = Map::new();
    if let Some(a) = attr {
        if let Some(name) =
            teks_bersih(a.get("fullName")).or_else(|| teks_bersih(a.get("full_name")))
        {
            author.insert("name".to_string(), Value::String(name));
        }
        if let Some(username) = teks_bersih(a.get("username")) {
            author.insert("username".to_string(), Value::String(username));
        }
        if let Some(avatar) = teks_bersih(a.get("imageLargeUrl"))
            .or_else(|| teks_bersih(a.get("imageMediumUrl")))
            .or_else(|| teks_bersih(a.get("userAvatar")))
        {
            author.insert("avatar".to_string(), Value::String(avatar));
        }
    }
    hasil.insert("author".to_string(), Value::Object(author));

    let mut stats = Map::new();
    if let Some(likes) = pin
        .get("reactionCountsData")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|r| r.get("reactionCount"))
        .and_then(nilai_teks)
    {
        stats.insert("likes".to_string(), Value::String(likes));
    }
    if let Some(shares) = pin.get("repinCount").and_then(nilai_teks) {
        stats.insert("shares".to_string(), Value::String(shares));
    }
    hasil.insert("stats".to_string(), Value::Object(stats));

    let mut videos = Vec::new();
    kumpulkan_video(pin, &mut videos);
    videos.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.0.cmp(&b.0))
    });
    let media: Vec<Value> = if !videos.is_empty() {
        videos
            .into_iter()
            .map(|(url, height, _)| {
                let quality = if height > 0 {
                    format!("{height}p")
                } else {
                    "HD".to_string()
                };
                serde_json::json!({
                    "type": "video",
                    "quality": quality,
                    "url": url,
                })
            })
            .collect()
    } else if let Some(url) = gambar_dari_pin(pin) {
        vec![serde_json::json!({
            "type": "image",
            "quality": "Original",
            "url": url,
        })]
    } else {
        Vec::new()
    };
    hasil.insert("media".to_string(), Value::Array(media));
    Value::Object(hasil)
}

fn scrape_inti(http: &dyn HttpGet, pin_url: &str) -> Result<Value, HttpError> {
    let res = http.call(
        &HttpCall::get(pin_url)
            .header("user-agent", UA)
            .header(
                "accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .header("accept-language", BAHASA),
    )?;
    let html = res.text();
    let pin = ambil_pin(&html).ok_or_else(|| HttpError {
        message: "Gagal membaca halaman Pinterest.".to_string(),
    })?;
    Ok(pin_ke_hasil(&pin))
}

/// Cari media Pinterest. Semua kegagalan dikembalikan sebagai `Value::Null`.
pub fn scrape_pinterest(http: &dyn HttpGet, pin_url: &str) -> Result<Value, HttpError> {
    match scrape_inti(http, pin_url) {
        Ok(v) => Ok(v),
        Err(_) => Ok(Value::Null),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::HttpBody;
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct StubHttp {
        permintaan: Mutex<Vec<oktz_plugin_api::HttpCall>>,
        balasan: Mutex<Vec<String>>,
    }

    impl oktz_plugin_api::HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini lewat HttpCall::call")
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
        fn call(
            &self,
            req: &oktz_plugin_api::HttpCall,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            let nomor = {
                let mut p = self.permintaan.lock().unwrap();
                p.push(req.clone());
                p.len() - 1
            };
            let isi = self
                .balasan
                .lock()
                .unwrap()
                .get(nomor)
                .cloned()
                .unwrap_or_default();
            Ok(oktz_plugin_api::HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(isi.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    fn stub(daftar: &[String]) -> StubHttp {
        StubHttp {
            permintaan: Mutex::new(Vec::new()),
            balasan: Mutex::new(daftar.to_vec()),
        }
    }

    fn halaman_relay(pin: Value) -> String {
        let payload = serde_json::json!({
            "data": {"v3GetPinQueryv2": {"__typename": "PinResponse", "data": pin}}
        });
        format!(
            r#"<html><script>window.__PWS_RELAY_REGISTER_COMPLETED_REQUEST__("%7B%7D", {payload});</script></html>"#
        )
    }

    fn pin_video() -> Value {
        serde_json::json!({
            "entityId": "123",
            "title": "Video Keren",
            "description": "  ",
            "images_orig": {"url": "https://i.pinimg.com/originals/thumb.jpg"},
            "closeupAttribution": {"username": "u"},
            "pinner": {
                "fullName": "Nama",
                "username": "u",
                "imageLargeUrl": "https://i.pinimg.com/avatar.jpg"
            },
            "reactionCountsData": [{"reactionType": 1, "reactionCount": 42}],
            "repinCount": 7,
            "storyPinData": {"pages": [{"blocks": [{
                "videoDataV2": {"videoList": {
                    "videoList720P": {"v720P": {
                        "url": "https://v1.pinimg.com/videos/iht/720p/abc.mp4",
                        "height": 1280, "width": 720
                    }},
                    "videoList480P": {"v480P": {
                        "url": "https://v1.pinimg.com/videos/iht/480p/abc.mp4",
                        "height": 854, "width": 480
                    }},
                    "vHLSV3MOBILE": {
                        "url": "https://v1.pinimg.com/videos/iht/hls/abc.m3u8",
                        "height": 1280, "width": 720
                    }
                }}
            }]}]}
        })
    }

    #[test]
    fn pin_video_parse_relay_dan_ambil_mp4_terbesar() {
        let http = stub(&[halaman_relay(pin_video())]);
        let hasil =
            scrape_pinterest(&http, "https://id.pinterest.com/pin/87186942777228203/").unwrap();
        assert_eq!(hasil["title"], "Video Keren");
        assert_eq!(hasil["description"], "-");
        assert_eq!(hasil["author"]["name"], "Nama");
        assert_eq!(hasil["author"]["username"], "u");
        assert_eq!(hasil["author"]["avatar"], "https://i.pinimg.com/avatar.jpg");
        assert_eq!(hasil["stats"]["likes"], "42");
        assert_eq!(hasil["stats"]["shares"], "7");

        let media = hasil["media"].as_array().unwrap();
        assert_eq!(media.len(), 2, "gambar dan m3u8 tidak diikutkan");
        assert_eq!(media[0]["type"], "video");
        assert_eq!(
            media[0]["url"],
            "https://v1.pinimg.com/videos/iht/720p/abc.mp4"
        );
        assert_eq!(
            media[1]["url"],
            "https://v1.pinimg.com/videos/iht/480p/abc.mp4"
        );

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].url, "https://id.pinterest.com/pin/87186942777228203/");
        let ua = p[0]
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
            .map(|(_, v)| v.as_str());
        assert_eq!(ua, Some(UA));
    }

    #[test]
    fn pin_gambar_pakai_images_orig() {
        let pin = serde_json::json!({
            "entityId": "456",
            "title": "Gambar",
            "description": " deskripsi ",
            "images_orig": {"url": "https://i.pinimg.com/originals/a.jpg"},
            "images_1200x": {"url": "https://i.pinimg.com/1200x/a.jpg"},
            "pinner": {"fullName": "H", "username": "h"}
        });
        let http = stub(&[halaman_relay(pin)]);
        let hasil = scrape_pinterest(&http, "https://pin.it/abc").unwrap();
        assert_eq!(hasil["title"], "Gambar");
        assert_eq!(hasil["description"], "deskripsi");
        assert_eq!(hasil["author"]["name"], "H");
        let media = hasil["media"].as_array().unwrap();
        assert_eq!(media.len(), 1);
        assert_eq!(media[0]["type"], "image");
        assert_eq!(media[0]["quality"], "Original");
        assert_eq!(media[0]["url"], "https://i.pinimg.com/originals/a.jpg");
    }

    #[test]
    fn relay_lain_dilewati_dan_json_dengan_kurung_di_string_tetap_terbaca() {
        let pin = serde_json::json!({
            "entityId": "1",
            "title": "A } ) \" B",
            "description": "x ) } y",
            "images_orig": {"url": "https://i.pinimg.com/originals/a.jpg"}
        });
        let payload = serde_json::json!({
            "data": {"v3GetPinQueryv2": {"__typename": "PinResponse", "data": pin}}
        });
        let html = format!(
            r#"<html><script>window.__PWS_RELAY_REGISTER_COMPLETED_REQUEST__("%7B%7D", {{"data":{{"other":1}}}});</script><script>window.__PWS_RELAY_REGISTER_COMPLETED_REQUEST__("%7B%7D", {payload});</script></html>"#
        );
        let http = stub(&[html]);
        let hasil = scrape_pinterest(&http, "https://pin.it/abc").unwrap();
        assert_eq!(hasil["title"], "A } ) \" B");
        assert_eq!(hasil["description"], "x ) } y");
    }

    #[test]
    fn gagal_menghasilkan_null() {
        for body in [
            "<html>tidak ada relay</html>".to_string(),
            r#"<html><script>window.__PWS_RELAY_REGISTER_COMPLETED_REQUEST__("%7B%7D", {bukan json});</script></html>"#.to_string(),
            halaman_relay(Value::Null),
        ] {
            let http = stub(&[body]);
            assert!(scrape_pinterest(&http, "https://x").unwrap().is_null());
        }
    }
}
