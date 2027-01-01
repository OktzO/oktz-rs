use oktz_plugin_api::{Ctx, HttpCall};
use rand::RngExt;
use serde_json::Value;

use super::comic::{ChapterData, ChapterItem, Detail, Hasil};
use super::web;

const BASE: &str = "https://doujin.desu.xxx";
const API: &str = "https://doujin.desu.xxx/api";
const REF: &str = "https://doujin.desu.xxx/";
const WINDOW_MS: u64 = 3_600_000;
const APP_SECRET_BAWAAN: &str = "dfdf72051dbfdc7d76889ebd31324e74";
const SALT_BAWAAN: &str = "doujindesu-scrapers-cannot-read-this-super-secret-salt-2026-v2";

fn env_atau(nama: &str, bawaan: &str) -> String {
    oktz_core::env::Env::get(nama).unwrap_or_else(|| bawaan.to_string())
}

fn app_secret() -> String {
    env_atau("DESU_APP_SECRET", APP_SECRET_BAWAAN)
}

fn salt() -> String {
    env_atau("DESU_SALT", SALT_BAWAAN)
}

fn make_key(salt: &str, slot: i64) -> String {
    let s = format!("{salt}_{slot}");
    let mut l: i32 = 0;
    for ch in s.chars() {
        l = l.wrapping_shl(5).wrapping_sub(l).wrapping_add(ch as i32);
    }
    let mut x = i64::from(l).unsigned_abs() as u32;
    if x == 0 {
        x = 123_456_789;
    }
    let mut out = String::with_capacity(32);
    for _ in 0..32 {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        out.push(char::from(33 + (x % 93) as u8));
    }
    out
}

fn xor_decode(hex: &str, key: &str) -> Result<String, String> {
    let b = hex.as_bytes();
    if !b.len().is_multiple_of(2) {
        return Err("hex ganjil".to_string());
    }
    let keyb = key.as_bytes();
    if keyb.is_empty() {
        return Err("key kosong".to_string());
    }
    let mut n: u8 = 42;
    let mut out = Vec::with_capacity(b.len() / 2);
    for d in 0..b.len() / 2 {
        let w = u8::from_str_radix(&hex[d * 2..d * 2 + 2], 16).map_err(|e| e.to_string())?;
        let p = keyb[d % keyb.len()];
        let c = w ^ p ^ ((d as u8).wrapping_mul(13)) ^ n;
        out.push(c);
        n = n.wrapping_add(w);
    }
    String::from_utf8(out).map_err(|e| e.to_string())
}

fn decrypt_payload_dengan_salt(enc_hex: &str, salt: &str, now_ms: u64) -> Result<Value, String> {
    let slot = (now_ms / WINDOW_MS) as i64;
    let keys = [
        make_key(salt, slot),
        make_key(salt, slot - 1),
        make_key(salt, slot + 1),
    ];
    let mut last = String::new();
    for key in keys {
        match xor_decode(enc_hex, &key) {
            Ok(raw) => {
                let decoded = web::persen_decode(&raw);
                match serde_json::from_str(&decoded) {
                    Ok(v) => return Ok(v),
                    Err(e) => last = format!("JSON: {e}"),
                }
            }
            Err(e) => last = e,
        }
    }
    Err(format!("Gagal decrypt API response: {last}"))
}

fn decrypt_payload(enc_hex: &str, now_ms: u64) -> Result<Value, String> {
    decrypt_payload_dengan_salt(enc_hex, &salt(), now_ms)
}

fn api_get(ctx: &Ctx, path: &str) -> Result<Value, String> {
    let secret = app_secret();
    let mut bytes = [0u8; 6];
    rand::rng().fill(&mut bytes);
    let device = format!(
        "dev_ourin_{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    );
    let req = HttpCall::get(format!("{API}{path}"))
        .header("User-Agent", super::web::UA)
        .header("Accept", "application/json")
        .header("Referer", REF)
        .header("Origin", REF.trim_end_matches('/'))
        .header("X-App-Secret", secret)
        .header("x-device-id", device)
        .terima_semua_status()
        .with_timeout(40_000);
    let res = web::minta_semua(ctx.http.as_ref(), &req)?;
    if matches!(res.status, 401 | 403) {
        return Err(format!("Blocked HTTP {}", res.status));
    }
    if res.status >= 400 {
        return Err(format!("API HTTP {}", res.status));
    }
    let value = res
        .json()
        .ok_or_else(|| "respons API bukan JSON".to_string())?;
    if let Some(enc) = value.get("_enc_resp_").and_then(Value::as_str) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        return decrypt_payload(enc, now);
    }
    Ok(value)
}

fn daftar_dari(data: &Value, limit: usize) -> Vec<Hasil> {
    let arr = if let Some(a) = data.as_array() {
        a.clone()
    } else if let Some(a) = data.get("data").and_then(Value::as_array) {
        a.clone()
    } else if let Some(a) = data.get("results").and_then(Value::as_array) {
        a.clone()
    } else {
        Vec::new()
    };
    arr.iter()
        .take(limit)
        .filter_map(|m| {
            let slug = m.get("slug").and_then(Value::as_str)?.trim().to_string();
            if slug.is_empty() || slug.contains('/') || slug.contains(' ') {
                return None;
            }
            let title = m.get("title").and_then(Value::as_str)?.trim().to_string();
            if title.is_empty() {
                return None;
            }
            let cover = m
                .get("cover_url")
                .or_else(|| m.get("cover"))
                .or_else(|| m.get("thumbnail"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .and_then(|u| web::absolut(BASE, &u));
            let tipe = m.get("type").and_then(Value::as_str).unwrap_or("");
            let status = m.get("status").and_then(Value::as_str).unwrap_or("");
            let rating = m.get("rating").and_then(Value::as_f64);
            let mut desc = String::new();
            if !tipe.is_empty() {
                desc.push_str(tipe);
            }
            if !status.is_empty() {
                if !desc.is_empty() {
                    desc.push_str(" · ");
                }
                desc.push_str(status);
            }
            if let Some(r) = rating {
                if !desc.is_empty() {
                    desc.push_str(" · ");
                }
                desc.push_str(&format!("★ {r}"));
            }
            Some(Hasil {
                id: slug.clone(),
                title,
                url: format!("{BASE}/manga/{slug}"),
                cover,
                desc,
            })
        })
        .collect()
}

pub(crate) fn cari(ctx: &Ctx, query: &str, limit: usize) -> Result<Vec<Hasil>, String> {
    let data = api_get(
        ctx,
        &format!(
            "/manga?search={}&limit={limit}",
            oktz_scraper::common::encode_uri_component(query)
        ),
    )?;
    Ok(daftar_dari(&data, limit))
}

pub(crate) fn latest(ctx: &Ctx, limit: usize) -> Result<Vec<Hasil>, String> {
    let data = api_get(ctx, &format!("/manga?limit={limit}&sort=latest_chapter"))?;
    Ok(daftar_dari(&data, limit))
}

pub(crate) fn detail(ctx: &Ctx, slug: &str) -> Result<Detail, String> {
    let data = api_get(
        ctx,
        &format!(
            "/manga/{}",
            oktz_scraper::common::encode_uri_component(slug)
        ),
    )?;
    let title = data
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if title.is_empty() {
        return Err("Manga tidak ditemukan.".into());
    }
    let cover = data
        .get("cover_url")
        .or_else(|| data.get("cover"))
        .or_else(|| data.get("thumbnail"))
        .and_then(Value::as_str)
        .and_then(|u| web::absolut(BASE, u));
    let synopsis = data
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let mut chapters = Vec::new();
    if let Some(arr) = data.get("chapters").and_then(Value::as_array) {
        for c in arr {
            let id = c
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if id.is_empty() {
                continue;
            }
            let num = c
                .get("chapter_number")
                .and_then(Value::as_f64)
                .or_else(|| c.get("number").and_then(Value::as_f64));
            let judul = c.get("title").and_then(Value::as_str).unwrap_or("").trim();
            let nama = match (num, judul.is_empty()) {
                (Some(n), _) => format!(
                    "Ch. {}",
                    if n.fract() == 0.0 {
                        format!("{}", n as i64)
                    } else {
                        n.to_string()
                    }
                ),
                (None, false) => judul.to_string(),
                (None, true) => "Chapter".to_string(),
            };
            chapters.push(ChapterItem {
                title: nama,
                url: id.to_string(),
            });
        }
    }
    Ok(Detail {
        title,
        synopsis,
        cover,
        url: format!("{BASE}/manga/{slug}"),
        chapters,
    })
}

pub(crate) fn chapter(ctx: &Ctx, id: &str) -> Result<ChapterData, String> {
    let data = api_get(
        ctx,
        &format!(
            "/chapters/{}",
            oktz_scraper::common::encode_uri_component(id)
        ),
    )?;
    let mut images = Vec::new();
    if let Some(arr) = data.get("content_urls").and_then(Value::as_array) {
        for v in arr {
            if let Some(s) = v.as_str() {
                if let Some(abs) = web::absolut(BASE, s) {
                    images.push(abs);
                }
            } else if let Some(s) = v.get("url").and_then(Value::as_str) {
                if let Some(abs) = web::absolut(BASE, s) {
                    images.push(abs);
                }
            }
        }
    }
    if images.is_empty() {
        return Err("Chapter tanpa gambar.".into());
    }
    let manga_title = data
        .get("manga_title")
        .and_then(Value::as_str)
        .unwrap_or("Doujindesu");
    let num = data.get("chapter_number").and_then(Value::as_f64);
    let title = match num {
        Some(n) if n.fract() == 0.0 => format!("{manga_title} — Ch.{}", n as i64),
        Some(n) => format!("{manga_title} — Ch.{n}"),
        None => manga_title.to_string(),
    };
    let next = data
        .get("next_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|id| format!("{BASE}/reader/{id}"));
    let prev = data
        .get("prev_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|id| format!("{BASE}/reader/{id}"));
    let manga_url = data
        .get("manga_slug")
        .and_then(Value::as_str)
        .map(|s| format!("{BASE}/manga/{s}"));
    Ok(ChapterData {
        title,
        images,
        next,
        prev,
        manga_url,
        manga_title: Some(manga_title.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crypto_decrypt_vector() {
        let hex = "6af6947fd1298512226f6af8b162cfcb4ed7";
        let v = decrypt_payload_dengan_salt(hex, "test-salt", 100 * WINDOW_MS).unwrap();
        assert_eq!(v["ok"], 1);
        assert_eq!(
            make_key("test-salt", 100),
            "eXFcJ43>Axe{?X|.gRi{(n.H|tr{o9<s"
        );
    }

    #[test]
    fn daftar_parse() {
        let data = serde_json::json!({"data":[{"slug":"big-shot","title":"Big Shot","type":"manhwa","rating":8.9,"cover_url":"/c.jpg"}]});
        let list = daftar_dari(&data, 10);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "big-shot");
        assert_eq!(
            list[0].cover.as_deref(),
            Some("https://doujin.desu.xxx/c.jpg")
        );
    }
}
