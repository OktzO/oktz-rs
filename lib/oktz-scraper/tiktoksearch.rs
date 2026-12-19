//! Pencarian video TikTok lewat api.nexray.eu.cc.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};

use crate::common::{encode_uri_component, field};

const TTSEARCH_API: &str = "https://api.nexray.eu.cc/search/tiktok?q=";

/// Cari video TikTok dan kembalikan daftar item yang dinormalisasi.
pub fn tiktok_search_video(http: &dyn HttpGet, query: &str) -> Result<Value, HttpError> {
    let url = format!("{TTSEARCH_API}{}", encode_uri_component(query));
    let res = http.call(&HttpCall::get(&url).header("user-agent", "Mozilla/5.0"))?;
    let data = res.json().unwrap_or(Value::Null);

    let status_ok = data.get("status").is_some_and(|v| {
        v.as_bool() == Some(true)
            || v.as_i64().is_some_and(|n| n != 0)
            || v.as_str().is_some_and(|s| !s.is_empty())
    });
    let items = data
        .get("result")
        .and_then(Value::as_array)
        .filter(|_| status_ok);
    let Some(items) = items else {
        let pesan = data
            .get("message")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
            .unwrap_or("TikTok search gagal");
        return Err(HttpError {
            message: pesan.to_string(),
        });
    };

    let hasil = items
        .iter()
        .map(normalisasi_item)
        .filter(|item| {
            item.get("link")
                .and_then(Value::as_str)
                .is_some_and(|link| !link.is_empty())
        })
        .collect();
    Ok(Value::Array(hasil))
}

fn normalisasi_item(item: &Value) -> Value {
    let author = item.get("author");
    let stats = item.get("stats");
    let fullname = teks_terisi(author.and_then(|a| a.get("fullname"))).unwrap_or("");
    let nickname = teks_terisi(author.and_then(|a| a.get("nickname")))
        .or((!fullname.is_empty()).then_some(fullname))
        .unwrap_or("");

    let mut penulis = Map::new();
    penulis.insert("nickname".to_string(), json!(nickname));
    penulis.insert("fullname".to_string(), json!(fullname));
    penulis.insert(
        "avatar".to_string(),
        normalisasi_url(author.and_then(|a| a.get("avatar"))),
    );

    let mut statistik = Map::new();
    for (kunci, sumber) in [
        ("plays", "views"),
        ("likes", "likes"),
        ("comments", "comment"),
        ("shares", "share"),
        ("downloads", "download"),
    ] {
        statistik.insert(
            kunci.to_string(),
            normalisasi_angka(stats.and_then(|s| s.get(sumber))),
        );
    }

    let mut out = Map::new();
    out.insert("title".to_string(), nilai_atau_kosong(item.get("title")));
    out.insert("cover".to_string(), normalisasi_url(item.get("cover")));
    out.insert(
        "originCover".to_string(),
        normalisasi_url(item.get("cover")),
    );
    out.insert("link".to_string(), normalisasi_url(item.get("data")));
    out.insert(
        "watermarkLink".to_string(),
        normalisasi_url(item.get("data")),
    );
    out.insert(
        "music".to_string(),
        normalisasi_url(field(item, "music_info.url")),
    );
    out.insert(
        "duration".to_string(),
        nilai_atau_kosong(item.get("duration")),
    );
    out.insert("region".to_string(), nilai_atau_kosong(item.get("region")));
    out.insert("id".to_string(), nilai_atau_kosong(item.get("id")));
    out.insert("author".to_string(), Value::Object(penulis));
    out.insert("stats".to_string(), Value::Object(statistik));
    Value::Object(out)
}

fn teks_terisi(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn nilai_atau_kosong(v: Option<&Value>) -> Value {
    match v {
        None | Some(Value::Null) => json!(""),
        Some(v) => v.clone(),
    }
}

fn normalisasi_url(url: Option<&Value>) -> Value {
    let Some(s) = teks_terisi(url) else {
        return Value::Null;
    };
    let mut mulai = 0usize;
    let mut jumlah = 0usize;
    for (i, _) in s.match_indices("http") {
        if s[i..].starts_with("http://") || s[i..].starts_with("https://") {
            jumlah += 1;
            mulai = i;
        }
    }
    if jumlah <= 1 {
        Value::String(s.to_string())
    } else {
        Value::String(s[mulai..].to_string())
    }
}

fn normalisasi_angka(value: Option<&Value>) -> Value {
    let Some(v) = value else {
        return json!(0);
    };
    if let Value::Number(n) = v {
        return Value::Number(n.clone());
    }
    let Some(teks) = v.as_str() else {
        return json!(0);
    };
    let teks = teks.trim();
    if teks.is_empty() {
        return json!(0);
    }
    let bagian: String = teks
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let Ok(num) = bagian.trim_end_matches('.').parse::<f64>() else {
        return json!(0);
    };
    let faktor = match teks.chars().last().map(|c| c.to_ascii_uppercase()) {
        Some('B') => 1_000_000_000.0,
        Some('M') => 1_000_000.0,
        Some('K') => 1_000.0,
        _ => 1.0,
    };
    angka_bulat((num * faktor).round())
}

fn angka_bulat(f: f64) -> Value {
    if f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
        Value::Number(serde_json::Number::from(f as i64))
    } else {
        serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Debug, Default)]
    struct StubHttp {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: String,
    }

    impl HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini lewat HttpCall::call")
        }
        fn post_json(
            &self,
            _url: &str,
            _body: &Value,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("pencarian ini GET")
        }
        fn post_form(
            &self,
            _url: &str,
            _form: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("pencarian ini GET")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("pencarian ini GET")
        }
        fn call(&self, req: &HttpCall) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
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
    fn menormalkan_url_angka_dan_membuang_item_tanpa_link() {
        let http = stub(
            r#"{"status":true,"result":[
                {"title":"Video A",
                 "cover":"https://p16.akamaized.net/a.jpg/https://p16.akamaized.net/a.jpg",
                 "data":"https://www.tiktok.com/@a/video/1",
                 "music_info":{"url":"https://music/a.mp3"},
                 "duration":15,"region":"ID","id":"1",
                 "author":{"nickname":"","fullname":"Nama Lengkap","avatar":"https://a/av.jpg"},
                 "stats":{"views":"1.2M","likes":"3400","comment":"12","share":"1B","download":"abc"}},
                {"title":"Tanpa link"}
            ]}"#,
        );
        let hasil = tiktok_search_video(&http, "kucing lucu").unwrap();
        let arr = hasil.as_array().unwrap();
        assert_eq!(arr.len(), 1, "item tanpa link harus dibuang");
        let item = &arr[0];
        assert_eq!(item["title"], "Video A");
        assert_eq!(item["cover"], "https://p16.akamaized.net/a.jpg");
        assert_eq!(item["originCover"], "https://p16.akamaized.net/a.jpg");
        assert_eq!(item["link"], "https://www.tiktok.com/@a/video/1");
        assert_eq!(item["watermarkLink"], "https://www.tiktok.com/@a/video/1");
        assert_eq!(item["music"], "https://music/a.mp3");
        assert_eq!(item["duration"], 15);
        assert_eq!(item["region"], "ID");
        assert_eq!(item["id"], "1");
        assert_eq!(item["author"]["nickname"], "Nama Lengkap");
        assert_eq!(item["author"]["fullname"], "Nama Lengkap");
        assert_eq!(item["author"]["avatar"], "https://a/av.jpg");
        assert_eq!(item["stats"]["plays"], 1_200_000);
        assert_eq!(item["stats"]["likes"], 3_400);
        assert_eq!(item["stats"]["comments"], 12);
        assert_eq!(item["stats"]["shares"], 1_000_000_000);
        assert_eq!(item["stats"]["downloads"], 0);

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Get);
        assert_eq!(
            p[0].url,
            "https://api.nexray.eu.cc/search/tiktok?q=kucing%20lucu"
        );
        let cari = |nama: &str| {
            p[0].headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(nama))
                .map(|(_, v)| v.clone())
        };
        assert_eq!(cari("user-agent").unwrap(), "Mozilla/5.0");
    }

    #[test]
    fn angka_mentah_dilewatkan_apa_adanya() {
        // `typeof value === "number"` → tidak dibulatkan/dikonversi.
        let http =
            stub(r#"{"status":1,"result":[{"data":"https://x/1","stats":{"views":1234.5}}]}"#);
        let hasil = tiktok_search_video(&http, "q").unwrap();
        assert_eq!(hasil[0]["stats"]["plays"], 1234.5);
        assert_eq!(hasil[0]["stats"]["likes"], 0);
    }

    #[test]
    fn status_palsu_melempar_pesan_dari_data_atau_bawaan() {
        let http = stub(r#"{"status":false,"message":"batas tercapai"}"#);
        assert_eq!(
            tiktok_search_video(&http, "q").unwrap_err().message,
            "batas tercapai"
        );

        let http = stub(r#"{"status":true,"result":{}}"#);
        assert_eq!(
            tiktok_search_video(&http, "q").unwrap_err().message,
            "TikTok search gagal"
        );

        let http = stub("bukan json");
        assert_eq!(
            tiktok_search_video(&http, "q").unwrap_err().message,
            "TikTok search gagal"
        );
    }

    #[test]
    fn normalisasi_angka_membaca_sufiks() {
        assert_eq!(normalisasi_angka(Some(&json!("1.2"))), json!(1));
        assert_eq!(normalisasi_angka(Some(&json!(".5"))), json!(1));
        assert_eq!(normalisasi_angka(Some(&json!("3.7K"))), json!(3700));
        assert_eq!(normalisasi_angka(Some(&json!("1MB"))), json!(1_000_000_000));
        assert_eq!(normalisasi_angka(Some(&json!("abc"))), json!(0));
        assert_eq!(normalisasi_angka(None), json!(0));
    }
}
