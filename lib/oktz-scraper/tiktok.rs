//! Unduh TikTok lewat beberapa provider berurutan: rinn, TikWM, SaveTT,
//! YuuLabs, lalu MusicalDown. Kegagalan semua provider digabung ke pesan error.

use std::sync::OnceLock;

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::common::{decode_entitas, encode_uri_component, field};

const YUULABS_API: &str = "https://api.yuulabs.web.id/api/downloader/tiktok?url=";
const TIKWM_BASE: &str = "https://www.tikwm.com";

const UA: &str = "Mozilla/5.0 (Linux; Android 15; SM-F958 Build/AP3A.240905.015) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.6723.86 Mobile Safari/537.36";
const UA_SAVETT: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/139.0.0.0 Mobile Safari/537.36";

fn pola_pendek() -> &'static Regex {
    static P: OnceLock<Regex> = OnceLock::new();
    P.get_or_init(|| Regex::new(r"(?i)v[mt]\.tiktok\.com").expect("pola tiktok pendek"))
}

fn pola_csrf() -> &'static Regex {
    static P: OnceLock<Regex> = OnceLock::new();
    P.get_or_init(|| Regex::new(r#"name="csrf_token" value="([^"]+)""#).expect("pola csrf"))
}

fn pola_url_css() -> &'static Regex {
    static P: OnceLock<Regex> = OnceLock::new();
    P.get_or_init(|| Regex::new(r"url\((.*?)\)").expect("pola url css"))
}

/// Encode parameter query: spasi `+`, `!'()~` dibiarkan.
fn encode_query_param(s: &str) -> String {
    encode_uri_component(s).replace("%20", "+")
}

/// Encode `application/x-www-form-urlencoded`.
fn encode_form(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '*' | '-' | '.' | '_') {
            out.push(c);
        } else if c == ' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn teks_terisi(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn teks_atau(v: Option<&Value>, bawaan: &str) -> String {
    teks_terisi(v).unwrap_or(bawaan).to_string()
}

fn nilai_teks(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn prefix_tikwm(v: Option<&Value>) -> Value {
    match teks_terisi(v) {
        Some(path) => Value::String(format!("{TIKWM_BASE}{path}")),
        None => Value::Null,
    }
}

fn durasi_nol(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
        Some(Value::String(s)) => {
            let s = s.trim();
            !s.is_empty() && s.parse::<f64>().is_ok_and(|n| n == 0.0)
        }
        _ => false,
    }
}

fn url_dari_json(v: &Value) -> Option<Value> {
    match v {
        Value::String(s) if !s.is_empty() => Some(Value::String(s.clone())),
        Value::Array(items) => items
            .iter()
            .find_map(|item| teks_terisi(Some(item)))
            .map(|s| Value::String(s.to_string())),
        _ => None,
    }
}

fn unduhan(tipe: &str, label: &str, url: Value) -> Value {
    json!({ "type": tipe, "label": label, "url": url })
}

fn resolve_tiktok_url(http: &dyn HttpGet, url: &str) -> Result<String, HttpError> {
    if pola_pendek().is_match(url) {
        let _ = http.call(&HttpCall::get(url).header("User-Agent", UA));
    }
    Ok(url.to_string())
}

pub fn ttdown_from_tikwm(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let alamat = format!(
        "{TIKWM_BASE}/api/?url={}&count=12&cursor=0&web=1&hd=1",
        encode_query_param(url)
    );
    let res = http.call(
        &HttpCall::post(&alamat)
            .header("Accept", "application/json, text/javascript, */*; q=0.01")
            .header(
                "Content-Type",
                "application/x-www-form-urlencoded; charset=UTF-8",
            )
            .header("Origin", TIKWM_BASE)
            .header("Referer", "https://www.tikwm.com/")
            .header("User-Agent", UA)
            .header("X-Requested-With", "XMLHttpRequest")
            .raw(
                b"{}".to_vec(),
                "application/x-www-form-urlencoded; charset=UTF-8",
            ),
    )?;
    let raw = res.json().unwrap_or_else(|| Value::String(res.text()));

    if let Some(kode) = raw.get("code")
        && kode.as_f64() != Some(0.0)
    {
        let pesan = teks_terisi(raw.get("msg")).unwrap_or("TikWM error");
        return Err(HttpError {
            message: pesan.to_string(),
        });
    }

    let data = match raw.get("data") {
        Some(v) if !v.is_null() => v,
        _ => &raw,
    };
    if data.is_null() {
        return Err(HttpError {
            message: "TikWM no data".to_string(),
        });
    }

    let mut downloads: Vec<Value> = Vec::new();
    if durasi_nol(data.get("duration"))
        && let Some(images) = data.get("images").and_then(Value::as_array)
    {
        for gambar in images.iter().filter_map(|v| teks_terisi(Some(v))) {
            downloads.push(unduhan("photo", "Photo", Value::String(gambar.to_string())));
        }
    } else {
        for (tipe, label, kunci) in [
            ("nowatermark_hd", "Video HD", "hdplay"),
            ("nowatermark", "Video tanpa watermark", "play"),
            ("watermark", "Video watermark", "wmplay"),
        ] {
            if let Some(v) = teks_terisi(data.get(kunci)) {
                downloads.push(unduhan(
                    tipe,
                    label,
                    Value::String(format!("{TIKWM_BASE}{v}")),
                ));
            }
        }
    }

    if let Some(music) = teks_terisi(data.get("music")) {
        downloads.push(unduhan(
            "mp3",
            "Audio MP3",
            Value::String(format!("{TIKWM_BASE}{music}")),
        ));
    } else if let Some(play) = teks_terisi(field(data, "music_info.play")) {
        downloads.push(unduhan("mp3", "Audio MP3", Value::String(play.to_string())));
    }

    if downloads.is_empty() {
        return Err(HttpError {
            message: "TikWM tidak mengembalikan link download".to_string(),
        });
    }

    let mut penulis = Map::new();
    let username = teks_terisi(field(data, "author.nickname"))
        .or_else(|| teks_terisi(field(data, "author.unique_id")))
        .unwrap_or("");
    penulis.insert("username".to_string(), Value::String(username.to_string()));
    penulis.insert(
        "fullname".to_string(),
        Value::String(
            teks_terisi(field(data, "author.unique_id"))
                .unwrap_or("-")
                .to_string(),
        ),
    );
    penulis.insert(
        "avatar".to_string(),
        prefix_tikwm(field(data, "author.avatar")),
    );

    let mut statistik = Map::new();
    for (kunci, sumber) in [
        ("views", "play_count"),
        ("likes", "digg_count"),
        ("comment", "comment_count"),
        ("share", "share_count"),
        ("download", "download_count"),
    ] {
        statistik.insert(
            kunci.to_string(),
            Value::String(format_angka(data.get(sumber))),
        );
    }

    let mut musik = Map::new();
    musik.insert(
        "id".to_string(),
        Value::String(nilai_teks(field(data, "music_info.id"))),
    );
    musik.insert(
        "title".to_string(),
        Value::String(teks_atau(field(data, "music_info.title"), "-")),
    );
    musik.insert(
        "author".to_string(),
        Value::String(teks_atau(field(data, "music_info.author"), "-")),
    );
    musik.insert(
        "album".to_string(),
        prefix_tikwm(field(data, "music_info.album")),
    );
    musik.insert(
        "url".to_string(),
        match teks_terisi(data.get("music")) {
            Some(m) => Value::String(format!("{TIKWM_BASE}{m}")),
            None => prefix_tikwm(field(data, "music_info.play")),
        },
    );

    let durasi_num = data
        .get("duration")
        .and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_str()?.trim().parse::<f64>().ok())
        })
        .unwrap_or(0.0);

    let mut out = Map::new();
    out.insert(
        "title".to_string(),
        Value::String(nilai_teks(data.get("title"))),
    );
    out.insert("author".to_string(), Value::Object(penulis));
    out.insert("cover".to_string(), prefix_tikwm(data.get("cover")));
    out.insert("downloads".to_string(), Value::Array(downloads));
    out.insert("stats".to_string(), Value::Object(statistik));
    out.insert("music_info".to_string(), Value::Object(musik));
    out.insert("durations".to_string(), Value::from(durasi_num));
    out.insert(
        "duration".to_string(),
        Value::String(format!("{durasi_num} Seconds")),
    );
    out.insert(
        "region".to_string(),
        Value::String(teks_atau(data.get("region"), "-")),
    );
    out.insert("id".to_string(), Value::String(nilai_teks(data.get("id"))));
    out.insert(
        "taken_at".to_string(),
        Value::String(
            data.get("create_time")
                .and_then(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str()?.trim().parse::<i64>().ok())
                })
                .map(format_waktu)
                .unwrap_or_else(|| "-".to_string()),
        ),
    );
    out.insert("_provider".to_string(), Value::String("tikwm".to_string()));
    Ok(Value::Object(out))
}

fn format_angka(v: Option<&Value>) -> String {
    let n = match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    };
    let n = n.trunc() as i64;
    let s = n.abs().to_string();
    let mut bagian = Vec::new();
    let mut mulai = 0;
    while s.len() - mulai > 3 {
        bagian.push(s[mulai..mulai + 3].to_string());
        mulai += 3;
    }
    bagian.push(s[mulai..].to_string());
    let hasil = bagian.join(".");
    if n < 0 { format!("-{hasil}") } else { hasil }
}

/// Format waktu unggah dalam UTC.
fn format_waktu(epoch: i64) -> String {
    match chrono::DateTime::from_timestamp(epoch, 0) {
        Some(t) => t.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
        None => "-".to_string(),
    }
}

/// Ambil token CSRF dan cookie dari halaman SaveTT.
fn get_token_savett(http: &dyn HttpGet) -> Result<(String, String), HttpError> {
    let res = http
        .call(&HttpCall::get("https://savett.cc/en1/download").header("User-Agent", UA_SAVETT))?;
    let html = res.text();
    let csrf = pola_csrf()
        .captures(&html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default();
    let cookie = res
        .headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
        .map(|(_, v)| v.split(';').next().unwrap_or("").to_string())
        .collect::<Vec<_>>()
        .join("; ");
    if csrf.is_empty() || cookie.is_empty() {
        return Err(HttpError {
            message: "Gagal mendapatkan token saveTT".to_string(),
        });
    }
    Ok((csrf, cookie))
}

/// Opsi di dalam elemen `#formatselect`.
fn opsi_formatselect(akar: &Elemen) -> Vec<&Elemen> {
    semua_dalam_berlapis(
        akar,
        &|el| atribut(el, "id").as_deref() == Some("formatselect"),
        &|el| el.tag == "option",
    )
}

/// Unduh lewat SaveTT.
pub fn ttdown_from_save_tt(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let (csrf, cookie) = get_token_savett(http)?;
    let body = format!(
        "csrf_token={}&url={}",
        encode_uri_component(&csrf),
        encode_uri_component(url)
    );
    let res = http.call(
        &HttpCall::post("https://savett.cc/en1/download")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header(
                "Accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .header("Origin", "https://savett.cc")
            .header("Referer", "https://savett.cc/en1/download")
            .header("User-Agent", UA_SAVETT)
            .header("Cookie", &cookie)
            .form(body),
    )?;

    let akar = urai(&res.text());
    let mut downloads: Vec<Value> = Vec::new();

    let judul = semua_dalam_berlapis(
        &akar,
        &|el| atribut(el, "id").as_deref() == Some("video-info"),
        &|el| el.tag == "h3",
    )
    .first()
    .map(|el| teks_dari(el).trim().to_string())
    .unwrap_or_default();

    let slides = semua_dalam(&akar, &|el| {
        punya_kelas(el, "carousel-item") && atribut(el, "data-data").is_some()
    });

    if !slides.is_empty() {
        for el in &slides {
            let Some(isi) = atribut(el, "data-data") else {
                continue;
            };
            let Ok(json) = serde_json::from_str::<Value>(&isi) else {
                continue;
            };
            let Some(daftar) = json.get("URL").and_then(Value::as_array) else {
                continue;
            };
            let mut urls: Vec<&str> = daftar.iter().filter_map(|v| teks_terisi(Some(v))).collect();
            urls.sort_by_key(|u| std::cmp::Reverse(u.len()));
            if let Some(url) = urls.first() {
                downloads.push(unduhan("photo", "Photo", Value::String((*url).to_string())));
            }
        }

        for el in opsi_formatselect(&akar) {
            if !teks_dari(el).to_lowercase().contains("mp3") {
                continue;
            }
            let Some(nilai) = atribut(el, "value") else {
                continue;
            };
            let Ok(json) = serde_json::from_str::<Value>(&nilai) else {
                continue;
            };
            if let Some(u) = json.get("URL").and_then(url_dari_json) {
                downloads.push(unduhan("mp3", "Audio MP3", u));
            }
        }

        if downloads.is_empty() {
            return Err(HttpError {
                message: "SaveTT photo no downloads".to_string(),
            });
        }
        return Ok(bentuk_savett(judul, downloads));
    }

    for el in opsi_formatselect(&akar) {
        let label_kecil = teks_dari(el).to_lowercase();
        let Some(nilai) = atribut(el, "value").filter(|v| !v.is_empty()) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<Value>(&nilai) else {
            continue;
        };
        let Some(daftar) = json.get("URL").and_then(Value::as_array) else {
            continue;
        };
        let tipe = if label_kecil.contains("mp4") && !label_kecil.contains("watermark") {
            "nowatermark"
        } else if label_kecil.contains("watermark") {
            "watermark"
        } else if label_kecil.contains("mp3") {
            "mp3"
        } else {
            continue;
        };
        let semua_audio = daftar.iter().filter_map(|u| teks_terisi(Some(u))).all(|u| {
            u.split('?')
                .next()
                .unwrap_or("")
                .to_lowercase()
                .ends_with(".mp3")
        });
        if tipe == "nowatermark" && semua_audio {
            continue;
        }
        let label = teks_dari(el).trim().to_string();
        for u in daftar.iter().filter_map(|u| teks_terisi(Some(u))) {
            downloads.push(unduhan(tipe, &label, Value::String(u.to_string())));
        }
    }

    if downloads.is_empty() {
        return Err(HttpError {
            message: "SaveTT tidak mengembalikan link download".to_string(),
        });
    }
    Ok(bentuk_savett(judul, downloads))
}

/// Bentuk hasil SaveTT: `avatar` dan `cover` selalu `null`.
fn bentuk_savett(judul: String, downloads: Vec<Value>) -> Value {
    json!({
        "title": judul,
        "author": { "username": judul, "avatar": Value::Null },
        "cover": Value::Null,
        "downloads": downloads,
    })
}

/// Unduh lewat YuuLabs.
pub fn ttdown_from_yuu_labs(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let alamat = format!("{YUULABS_API}{}", encode_uri_component(url));
    let res = http.call(&HttpCall::get(&alamat).header("user-agent", UA))?;
    let data = res.json().unwrap_or(Value::Null);

    let status_ada = data.get("status").is_some_and(|v| {
        v.as_bool() == Some(true)
            || v.as_i64().is_some_and(|n| n != 0)
            || v.as_str().is_some_and(|s| !s.is_empty())
    });
    let result = data.get("result").filter(|v| v.is_object());
    let (true, Some(result)) = (status_ada, result) else {
        let pesan = teks_terisi(data.get("message")).unwrap_or("YuuLabs response invalid");
        return Err(HttpError {
            message: pesan.to_string(),
        });
    };

    let mut downloads = Vec::new();
    for (tipe, label, kunci) in [
        ("nowatermark", "Video tanpa watermark", "videoUrl"),
        ("nowatermark_hd", "Video HD", "hdVideo"),
        ("mp3", "Audio MP3", "audioUrl"),
    ] {
        if let Some(v) = teks_terisi(result.get(kunci)) {
            downloads.push(unduhan(tipe, label, Value::String(v.to_string())));
        }
    }
    if downloads.is_empty() {
        return Err(HttpError {
            message: "YuuLabs tidak mengembalikan link download".to_string(),
        });
    }

    Ok(json!({
        "title": nilai_teks(result.get("description")),
        "author": { "username": nilai_teks(result.get("author")), "avatar": Value::Null },
        "cover": Value::Null,
        "downloads": downloads,
    }))
}

/// Unduh lewat MusicalDown.
pub fn ttdown_from_musical_down(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let res = http.call(&HttpCall::get("https://musicaldown.com/en").header("user-agent", UA))?;
    let akar = urai(&res.text());

    let mut payload = Map::new();
    for el in semua_dalam_berlapis(
        &akar,
        &|el| atribut(el, "id").as_deref() == Some("submit-form"),
        &|el| el.tag == "input",
    ) {
        if let Some(name) = atribut(el, "name").filter(|v| !v.is_empty()) {
            let nilai = atribut(el, "value").unwrap_or_default();
            payload.insert(name, Value::String(nilai));
        }
    }

    if let Some(kunci) = payload
        .iter()
        .find(|(_, v)| v.as_str().is_some_and(str::is_empty))
        .map(|(k, _)| k.clone())
    {
        payload.insert(kunci, Value::String(url.to_string()));
    }

    let body = payload
        .iter()
        .map(|(k, v)| {
            format!(
                "{}={}",
                encode_form(k),
                encode_form(v.as_str().unwrap_or_default())
            )
        })
        .collect::<Vec<_>>()
        .join("&");

    let cookie = res
        .headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
        .map(|(_, v)| v.clone())
        .collect::<Vec<_>>()
        .join("; ");

    let res = http.call(
        &HttpCall::post("https://musicaldown.com/download")
            .header("user-agent", UA)
            .header(
                "content-type",
                "application/x-www-form-urlencoded; charset=UTF-8",
            )
            .header("Cookie", &cookie)
            .header("Origin", "https://musicaldown.com")
            .header("Referer", "https://musicaldown.com/")
            .form(body),
    )?;

    let akar = urai(&res.text());

    let cover = semua_dalam(&akar, &|el| punya_kelas(el, "video-header"))
        .first()
        .and_then(|el| atribut(el, "style"))
        .and_then(|s| {
            pola_url_css()
                .captures(&s)
                .and_then(|c| c.get(1))
                .map(|m| Value::String(m.as_str().to_string()))
        })
        .unwrap_or(Value::Null);

    let mut downloads = Vec::new();
    for el in semua_dalam(&akar, &|el| el.tag == "a" && punya_kelas(el, "download")) {
        let label = teks_dari(el).trim().to_string();
        // `data-event` MusicalDown mentah (`_hd`, atau tidak ada untuk
        // MP3) tidak dikenali konsumen `downloads[]` mana pun (plugin
        // tiktok/aio mencari `nowatermark_hd`/`mp3`), jadi dinormalkan
        // ke kosakata provider lain di sini, di sumbernya.
        let mentah = atribut(el, "data-event")
            .map(|v| v.replacen("_download_click", "", 1))
            .unwrap_or_default();
        let label_kecil = label.to_ascii_lowercase();
        let tipe = if mentah.contains("hd") || label_kecil.contains("mp4 hd") {
            "nowatermark_hd"
        } else if mentah.contains("mp3") || label_kecil.contains("mp3") {
            "mp3"
        } else if label_kecil.contains("mp4") {
            "video"
        } else if mentah.is_empty() {
            ""
        } else {
            mentah.as_str()
        };
        let tipe = (!tipe.is_empty()).then(|| Value::String(tipe.to_string()));
        let Some(url_unduh) = atribut(el, "href").filter(|v| !v.is_empty()) else {
            continue;
        };
        let mut item = Map::new();
        if let Some(t) = tipe {
            item.insert("type".to_string(), t);
        }
        item.insert("label".to_string(), Value::String(label));
        item.insert("url".to_string(), Value::String(url_unduh));
        downloads.push(Value::Object(item));
    }

    if downloads.is_empty() {
        return Err(HttpError {
            message: "MusicalDown tidak mengembalikan link download".to_string(),
        });
    }

    let judul = teks_semua(&semua_dalam(&akar, &|el| punya_kelas(el, "video-desc")));
    let penulis = teks_semua(&semua_dalam_berlapis(
        &akar,
        &|el| punya_kelas(el, "video-author"),
        &|el| el.tag == "b",
    ));
    let avatar = semua_dalam_berlapis(&akar, &|el| punya_kelas(el, "img-area"), &|el| {
        el.tag == "img"
    })
    .first()
    .and_then(|el| atribut(el, "src"))
    .map(Value::String);

    let mut obj_author = Map::new();
    obj_author.insert("username".to_string(), Value::String(penulis));
    if let Some(a) = avatar {
        obj_author.insert("avatar".to_string(), a);
    }

    Ok(json!({
        "title": judul,
        "author": Value::Object(obj_author),
        "cover": cover,
        "downloads": downloads,
    }))
}

/// Gabungan teks koleksi elemen, lalu di-trim.
fn teks_semua(elemen: &[&Elemen]) -> String {
    let gabung = elemen
        .iter()
        .map(|el| teks_dari(el))
        .collect::<Vec<_>>()
        .join("");
    gabung.trim().to_string()
}

/// Coba semua provider TikTok secara berurutan dan gabungkan galatnya.
pub fn ttdown(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    if !url.contains("tiktok.com") {
        return Err(HttpError {
            message: "Invalid url.".to_string(),
        });
    }
    let resolved = resolve_tiktok_url(http, url)?;

    let mut varian: Vec<String> = Vec::new();
    for u in [url.to_string(), resolved.clone()] {
        if !u.is_empty() && !varian.contains(&u) {
            varian.push(u);
        }
    }

    let mut errors: Vec<String> = Vec::new();

    // rinn dicoba lebih dulu karena mendukung video, slide foto, dan audio.
    match crate::rinn::tiktok(http, &resolved) {
        Ok(hasil) => return Ok(hasil),
        Err(e) => errors.push(format!("rinn: {}", e.message)),
    }

    match ttdown_from_tikwm(http, &resolved) {
        Ok(hasil) => return Ok(hasil),
        Err(e) => errors.push(format!("tikwm: {}", e.message)),
    }

    for v in &varian {
        match ttdown_from_save_tt(http, v) {
            Ok(hasil) => {
                if unduhan_ada(&hasil) {
                    return Ok(hasil);
                }
            }
            Err(e) => {
                let nama = if v == url { "raw" } else { "resolved" };
                errors.push(format!("savett({nama}): {}", e.message));
            }
        }
    }

    for nama in ["yuulabs", "musicaldown"] {
        let hasil = match nama {
            "yuulabs" => ttdown_from_yuu_labs(http, &resolved),
            _ => ttdown_from_musical_down(http, &resolved),
        };
        match hasil {
            Ok(hasil) => {
                if unduhan_ada(&hasil) {
                    return Ok(hasil);
                }
            }
            Err(e) => errors.push(format!("{nama}: {}", e.message)),
        }
    }

    let pesan = if errors.is_empty() {
        "Semua provider TikTok gagal".to_string()
    } else {
        errors.join(" | ")
    };
    Err(HttpError { message: pesan })
}

fn unduhan_ada(hasil: &Value) -> bool {
    hasil
        .get("downloads")
        .and_then(Value::as_array)
        .map(|a| !a.is_empty())
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Pengurai HTML mini
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Elemen {
    tag: String,
    attrs: Vec<(String, String)>,
    anak: Vec<Simpul>,
}

#[derive(Debug)]
enum Simpul {
    Teks(String),
    Elemen(Elemen),
}

/// Tag HTML tanpa tag penutup.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Isi tag ini tidak diurai sebagai HTML (isi `<script>` bisa penuh `<`).
const RAW: [&str; 2] = ["script", "style"];

/// Akhir tag (`>`) dari indeks `<`, menghormati tanda kutip nilai atribut.
fn akhir_tag(html: &str, mulai: usize) -> Option<usize> {
    let b = html.as_bytes();
    let mut i = mulai + 1;
    let mut kutip: Option<u8> = None;
    while i < b.len() {
        let c = b[i];
        match kutip {
            Some(q) => {
                if c == q {
                    kutip = None;
                }
            }
            None => match c {
                b'"' | b'\'' => kutip = Some(c),
                b'>' => return Some(i),
                _ => {}
            },
        }
        i += 1;
    }
    None
}

/// Nama tag dari potongan setelah `<` atau `</`, huruf kecil.
fn nama_tag(potongan: &str) -> String {
    potongan
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == ':')
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Urai `<tag attr="nilai" …>` jadi nama tag + atribut (nama huruf kecil).
fn urai_tag(potongan: &str) -> (String, Vec<(String, String)>) {
    let b = potongan.as_bytes();
    let mut i = 0;
    while i < b.len() && (b[i] as char).is_ascii_whitespace() {
        i += 1;
    }
    if i < b.len() && b[i] == b'<' {
        i += 1;
    }
    let mulai_nama = i;
    while i < b.len() && !(b[i] as char).is_ascii_whitespace() && b[i] != b'/' && b[i] != b'>' {
        i += 1;
    }
    let tag = potongan[mulai_nama..i].to_ascii_lowercase();

    let mut attrs = Vec::new();
    loop {
        while i < b.len() && (b[i] as char).is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] == b'>' || b[i] == b'/' {
            break;
        }
        let mulai = i;
        while i < b.len()
            && !(b[i] as char).is_ascii_whitespace()
            && b[i] != b'='
            && b[i] != b'>'
            && b[i] != b'/'
        {
            i += 1;
        }
        let nama = potongan[mulai..i].to_ascii_lowercase();
        while i < b.len() && (b[i] as char).is_ascii_whitespace() {
            i += 1;
        }
        let mut nilai = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && (b[i] as char).is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let kutip = b[i];
                i += 1;
                let mulai_nilai = i;
                while i < b.len() && b[i] != kutip {
                    i += 1;
                }
                nilai = potongan[mulai_nilai..i].to_string();
                if i < b.len() {
                    i += 1;
                }
            } else {
                let mulai_nilai = i;
                while i < b.len() && !(b[i] as char).is_ascii_whitespace() && b[i] != b'>' {
                    i += 1;
                }
                nilai = potongan[mulai_nilai..i].to_string();
            }
        }
        if !nama.is_empty() {
            attrs.push((nama, nilai));
        }
    }
    (tag, attrs)
}

/// Cari tag penutup `</tag` (tanpa peka huruf besar-kecil).
fn cari_penutup(sisa: &str, tag: &str) -> Option<(usize, usize)> {
    let rendah = sisa.to_ascii_lowercase();
    let pola = format!("</{tag}");
    let mut dari = 0;
    while let Some(p) = rendah[dari..].find(&pola) {
        let mulai = dari + p;
        let sisa_teks = &rendah[mulai + pola.len()..];
        let batas = sisa_teks
            .chars()
            .next()
            .map(|c| c.is_ascii_whitespace() || c == '>' || c == '/')
            .unwrap_or(true);
        if batas {
            let pos = sisa[mulai..].find('>')?;
            return Some((mulai, mulai + pos + 1));
        }
        dari = mulai + pola.len();
    }
    None
}

/// Urai HTML jadi pohon sederhana; komentar dan `<!DOCTYPE>` dibuang.
fn urai(html: &str) -> Elemen {
    let mut tumpukan: Vec<Elemen> = vec![Elemen::default()];
    let mut i = 0;
    while i < html.len() {
        if html.as_bytes()[i] != b'<' {
            let akhir = html[i..].find('<').map(|p| i + p).unwrap_or(html.len());
            if let Some(induk) = tumpukan.last_mut() {
                induk.anak.push(Simpul::Teks(html[i..akhir].to_string()));
            }
            i = akhir;
            continue;
        }

        if html[i..].starts_with("<!--") {
            match html[i..].find("-->") {
                Some(p) => {
                    i += p + 3;
                    continue;
                }
                None => break,
            }
        }
        if html[i..].starts_with("<!") || html[i..].starts_with("<?") {
            match html[i..].find('>') {
                Some(p) => {
                    i += p + 1;
                    continue;
                }
                None => break,
            }
        }

        if html[i..].starts_with("</") {
            let Some(pos) = html[i..].find('>') else {
                break;
            };
            let nama = nama_tag(&html[i + 2..i + pos]);
            if !nama.is_empty()
                && let Some(idx) = tumpukan.iter().rposition(|el| el.tag == nama)
            {
                while tumpukan.len() > idx + 1 {
                    let anak = tumpukan.pop().expect("lebih dari satu frame");
                    if let Some(induk) = tumpukan.last_mut() {
                        induk.anak.push(Simpul::Elemen(anak));
                    }
                }
                let anak = tumpukan.pop().expect("frame yang cocok");
                if let Some(induk) = tumpukan.last_mut() {
                    induk.anak.push(Simpul::Elemen(anak));
                }
            }
            // `pos` relatif terhadap `i`; tanpa `+i` parser bisa mundur dan
            // berputar tanpa henti.
            i += pos + 1;
            continue;
        }

        // `<` yang tidak diikuti huruf dianggap teks biasa.
        if !html[i + 1..]
            .chars()
            .next()
            .map(|c| c.is_ascii_alphabetic())
            .unwrap_or(false)
        {
            let akhir = html[i + 1..]
                .find('<')
                .map(|p| i + 1 + p)
                .unwrap_or(html.len());
            if let Some(induk) = tumpukan.last_mut() {
                induk.anak.push(Simpul::Teks(html[i..akhir].to_string()));
            }
            i = akhir;
            continue;
        }

        let Some(pos) = akhir_tag(html, i) else {
            break;
        };
        let buka = &html[i..=pos];
        let (tag, attrs) = urai_tag(buka);
        if tag.is_empty() {
            i = pos + 1;
            continue;
        }

        if RAW.contains(&tag.as_str()) {
            let sisa = &html[pos + 1..];
            let (isi, lewat) = match cari_penutup(sisa, &tag) {
                Some((mulai, lewat)) => (&sisa[..mulai], lewat),
                None => (sisa, sisa.len()),
            };
            if let Some(induk) = tumpukan.last_mut() {
                induk.anak.push(Simpul::Elemen(Elemen {
                    tag,
                    attrs,
                    anak: vec![Simpul::Teks(isi.to_string())],
                }));
            }
            i = pos + 1 + lewat;
            continue;
        }

        let tutup_sendiri = buka.trim_end().ends_with("/>") || VOID.contains(&tag.as_str());
        let el = Elemen {
            tag,
            attrs,
            anak: Vec::new(),
        };
        if tutup_sendiri {
            if let Some(induk) = tumpukan.last_mut() {
                induk.anak.push(Simpul::Elemen(el));
            }
        } else {
            tumpukan.push(el);
        }
        i = pos + 1;
    }

    while tumpukan.len() > 1 {
        let anak = tumpukan.pop().expect("lebih dari satu frame");
        if let Some(induk) = tumpukan.last_mut() {
            induk.anak.push(Simpul::Elemen(anak));
        }
    }
    tumpukan.pop().expect("akar")
}

/// Atribut pertama yang cocok; entitas HTML didekode.
fn atribut(el: &Elemen, nama: &str) -> Option<String> {
    el.attrs
        .iter()
        .find(|(k, _)| k == nama)
        .map(|(_, v)| decode_entitas(v))
}

/// True kalau elemen punya token kelas itu.
fn punya_kelas(el: &Elemen, kelas: &str) -> bool {
    el.attrs
        .iter()
        .filter(|(k, _)| k == "class")
        .flat_map(|(_, v)| v.split_whitespace())
        .any(|c| c == kelas)
}

/// Teks semua keturunan dengan entitas HTML didekode.
fn teks_dari(el: &Elemen) -> String {
    let mut out = String::new();
    for simpul in &el.anak {
        match simpul {
            Simpul::Teks(t) => out.push_str(&decode_entitas(t)),
            Simpul::Elemen(e) => out.push_str(&teks_dari(e)),
        }
    }
    out
}

/// Jelajah seluruh keturunan; `leluhur` berarti sudah berada di bawah elemen
/// yang cocok dengan `induk`. Setiap elemen hanya muncul sekali.
fn jelajah<'a>(
    el: &'a Elemen,
    induk: &dyn Fn(&Elemen) -> bool,
    cocok: &dyn Fn(&Elemen) -> bool,
    leluhur: bool,
    keluar: &mut Vec<&'a Elemen>,
) {
    let di_bawah = leluhur || induk(el);
    for simpul in &el.anak {
        if let Simpul::Elemen(e) = simpul
            && di_bawah
            && cocok(e)
            && !keluar.iter().any(|s| std::ptr::eq(*s, e))
        {
            keluar.push(e);
        }
    }
    for simpul in &el.anak {
        if let Simpul::Elemen(e) = simpul {
            jelajah(e, induk, cocok, di_bawah, keluar);
        }
    }
}

/// Semua keturunan yang cocok dalam urutan dokumen.
fn semua_dalam<'a>(akar: &'a Elemen, cocok: &dyn Fn(&Elemen) -> bool) -> Vec<&'a Elemen> {
    let mut keluar = Vec::new();
    jelajah(akar, &|_| true, cocok, true, &mut keluar);
    keluar
}

/// Keturunan yang cocok dan punya leluhur yang cocok.
fn semua_dalam_berlapis<'a>(
    akar: &'a Elemen,
    induk: &dyn Fn(&Elemen) -> bool,
    cocok: &dyn Fn(&Elemen) -> bool,
) -> Vec<&'a Elemen> {
    let mut keluar = Vec::new();
    jelajah(akar, induk, cocok, induk(akar), &mut keluar);
    keluar
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpMethod, HttpResponse};
    use std::sync::Mutex;

    /// Alias `(status, body, headers)` untuk stub HTTP.
    type Balasan = (u16, String, Vec<(String, String)>);

    /// Stub HTTP yang mencatat permintaan dan membalas berurutan.
    #[derive(Debug)]
    struct StubHttp {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: Mutex<Vec<Balasan>>,
        hitung: Mutex<usize>,
    }

    impl StubHttp {
        fn baru(balasan: Vec<Balasan>) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: Mutex::new(balasan),
                hitung: Mutex::new(0),
            }
        }

        fn tunggal(body: &str) -> Self {
            Self::baru(vec![(200, body.to_string(), Vec::new())])
        }

        fn dengan_headers(body: &str, headers: Vec<(&str, &str)>) -> Self {
            Self::baru(vec![(
                200,
                body.to_string(),
                headers
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            )])
        }
    }

    impl HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("semua permintaan lewat HttpCall::call")
        }
        fn post_json(&self, _url: &str, _body: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("semua permintaan lewat HttpCall::call")
        }
        fn post_form(&self, _url: &str, _form: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("semua permintaan lewat HttpCall::call")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("tiktok tidak multipart")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            let mut hitung = self.hitung.lock().unwrap();
            let balasan = self.balasan.lock().unwrap();
            let i = (*hitung).min(balasan.len().saturating_sub(1));
            *hitung += 1;
            let (status, teks, headers) = balasan[i].clone();
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: std::sync::Arc::from(teks.into_bytes()),
                    mimetype: None,
                },
                headers,
            })
        }
    }

    fn cari_header(p: &HttpCall, nama: &str) -> Option<String> {
        p.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.clone())
    }

    #[test]
    fn tikwm_video_menghasilkan_tiga_varian_plus_mp3() {
        let http = StubHttp::tunggal(
            r#"{"code":0,"data":{"title":"Judul","duration":30,"hdplay":"/hd.mp4",
                "play":"/sd.mp4","wmplay":"/wm.mp4","cover":"/cover.jpg",
                "music":"/music.mp3",
                "author":{"nickname":"Tok","avatar":"/a.jpg"}}}"#,
        );
        let hasil = ttdown_from_tikwm(&http, "https://vt.tiktok.com/abc").unwrap();
        assert_eq!(hasil["title"], "Judul");
        assert_eq!(hasil["author"]["username"], "Tok");
        assert_eq!(hasil["author"]["avatar"], "https://www.tikwm.com/a.jpg");
        assert_eq!(hasil["cover"], "https://www.tikwm.com/cover.jpg");
        let d = hasil["downloads"].as_array().unwrap();
        assert_eq!(d.len(), 4);
        assert_eq!(d[0]["type"], "nowatermark_hd");
        assert_eq!(d[0]["url"], "https://www.tikwm.com/hd.mp4");
        assert_eq!(d[1]["type"], "nowatermark");
        assert_eq!(d[2]["type"], "watermark");
        assert_eq!(d[3]["type"], "mp3");

        // Permintaan POST dengan query parameter, body `{}`, dan header tetap.
        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].method, HttpMethod::Post);
        assert_eq!(
            p[0].url,
            "https://www.tikwm.com/api/?url=https%3A%2F%2Fvt.tiktok.com%2Fabc&count=12&cursor=0&web=1&hd=1"
        );
        assert_eq!(
            p[0].body,
            Some(HttpBody::Bytes {
                data: std::sync::Arc::from(&b"{}"[..]),
                mimetype: Some("application/x-www-form-urlencoded; charset=UTF-8".to_string()),
            })
        );
        assert_eq!(
            cari_header(&p[0], "x-requested-with").as_deref(),
            Some("XMLHttpRequest")
        );
        assert_eq!(
            cari_header(&p[0], "origin").as_deref(),
            Some("https://www.tikwm.com")
        );
        assert_eq!(
            cari_header(&p[0], "user-agent").as_deref(),
            Some(UA),
            "header harus persis sama dengan REQUEST_HEADERS"
        );
    }

    #[test]
    fn tikwm_photo_menggunakan_images_karena_duration_nol() {
        // Durasi nol, termasuk string "0", memilih cabang foto.
        let http = StubHttp::tunggal(
            r#"{"code":0,"data":{"duration":"0","images":["https://a/1.jpg",2],
                "music_info":{"play":"https://a/m.mp3"}}}"#,
        );
        let hasil = ttdown_from_tikwm(&http, "https://vt.tiktok.com/x").unwrap();
        let d = hasil["downloads"].as_array().unwrap();
        // Hanya URL string yang dipakai sebagai foto; `music_info.play`
        // menambah satu audio MP3.
        assert_eq!(d.len(), 2);
        assert_eq!(d[0]["type"], "photo");
        assert_eq!(d[0]["url"], "https://a/1.jpg");
        assert_eq!(d[1]["type"], "mp3");
        assert_eq!(d[1]["url"], "https://a/m.mp3", "tanpa prefix tikwm");
        assert_eq!(hasil["author"]["username"], "");
        assert_eq!(hasil["cover"], Value::Null);
    }

    #[test]
    fn tikwm_kode_nol_string_tetap_diperlakukan_gagal() {
        // Kode harus angka 0; string "0" dianggap gagal.
        let http = StubHttp::tunggal(r#"{"code":"0","msg":"ditolak"}"#);
        assert_eq!(
            ttdown_from_tikwm(&http, "https://x").unwrap_err().message,
            "ditolak"
        );
        let http = StubHttp::tunggal(r#"{"code":9}"#);
        assert_eq!(
            ttdown_from_tikwm(&http, "https://x").unwrap_err().message,
            "TikWM error"
        );
    }

    #[test]
    fn tikwm_tanpa_link_melempar_pesan_yang_panjang_persis() {
        let http = StubHttp::tunggal(r#"{"code":0,"data":{"title":"x"}}"#);
        assert_eq!(
            ttdown_from_tikwm(&http, "https://x").unwrap_err().message,
            "TikWM tidak mengembalikan link download"
        );
        // Body bukan JSON diperlakukan sebagai data tanpa link download.
        let http = StubHttp::tunggal("bukan json");
        assert_eq!(
            ttdown_from_tikwm(&http, "https://x").unwrap_err().message,
            "TikWM tidak mengembalikan link download"
        );
        // Body JSON `null` masuk cabang "no data".
        let http = StubHttp::tunggal("null");
        assert_eq!(
            ttdown_from_tikwm(&http, "https://x").unwrap_err().message,
            "TikWM no data"
        );
    }

    #[test]
    fn savett_foto_membaca_data_data_dan_opsi_mp3() {
        let html = r#"
            <div id="video-info"><h3>  Judul Video  </h3></div>
            <div class="carousel-item" data-data="{&quot;URL&quot;:[&quot;https://p/pendek.jpg&quot;,&quot;https://p/panjang-lebih.jpg&quot;]}"></div>
            <div class="carousel-item" data-data="{&quot;URL&quot;:[]}"></div>
            <div class="carousel-item" data-data="bukan json"></div>
            <select id="formatselect">
              <option value="{&quot;URL&quot;:[&quot;https://a/1.mp3&quot;,&quot;https://a/2.mp3&quot;]}">MP3 128kbps</option>
              <option value="rusak">MP3 rusak</option>
            </select>
        "#;
        let http = StubHttp::baru(vec![
            (
                200,
                r#"<input name="csrf_token" value="TOKENSAYA">"#.to_string(),
                vec![
                    ("set-cookie".to_string(), "a=1; Path=/".to_string()),
                    ("set-cookie".to_string(), "b=2; HttpOnly".to_string()),
                ],
            ),
            (200, html.to_string(), Vec::new()),
        ]);
        let hasil = ttdown_from_save_tt(&http, "https://vt.tiktok.com/abc").unwrap();
        assert_eq!(hasil["title"], "Judul Video");
        assert_eq!(hasil["author"]["username"], "Judul Video");
        assert_eq!(hasil["author"]["avatar"], Value::Null);
        assert_eq!(hasil["cover"], Value::Null);
        let d = hasil["downloads"].as_array().unwrap();
        assert_eq!(d.len(), 2, "URL kosong dan JSON rusak dilewati");
        // URL foto terpanjang dipilih.
        assert_eq!(d[0]["type"], "photo");
        assert_eq!(d[0]["url"], "https://p/panjang-lebih.jpg");
        assert_eq!(d[1]["type"], "mp3");
        assert_eq!(d[1]["url"], "https://a/1.mp3");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].method, HttpMethod::Get);
        assert_eq!(p[0].url, "https://savett.cc/en1/download");
        assert_eq!(
            p[1].body,
            Some(HttpBody::Form(
                "csrf_token=TOKENSAYA&url=https%3A%2F%2Fvt.tiktok.com%2Fabc".to_string()
            ))
        );
        // Setiap `set-cookie` dipotong sebelum `;` lalu digabung.
        assert_eq!(cari_header(&p[1], "cookie").as_deref(), Some("a=1; b=2"));
    }

    #[test]
    fn savett_video_membaca_format_tanpa_carousel() {
        let html = r#"
            <select id="formatselect">
              <option value="{&quot;URL&quot;:[&quot;https://v/720.mp4&quot;,&quot;https://v/1080.mp4&quot;]}">MP4 1080p</option>
              <option value="{&quot;URL&quot;:[&quot;https://v/wm.mp4&quot;]}">MP4 Watermark</option>
              <option value="{&quot;URL&quot;:[&quot;https://v/a.mp3&quot;]}">MP3 Audio</option>
              <option value="{&quot;URL&quot;:[&quot;https://v/webm&quot;]}">WEBM lain</option>
              <option value="{&quot;URL&quot;:&quot;https://v/bukan-array&quot;}">MP4 string</option>
            </select>
        "#;
        let http = StubHttp::baru(vec![
            (
                200,
                r#"name="csrf_token" value="T""#.to_string(),
                vec![("set-cookie".to_string(), "s=1".to_string())],
            ),
            (200, html.to_string(), Vec::new()),
        ]);
        let hasil = ttdown_from_save_tt(&http, "https://x").unwrap();
        let d = hasil["downloads"].as_array().unwrap();
        // 2 (mp4) + 1 (watermark) + 1 (mp3); WEBM dan `URL` string dilewati.
        assert_eq!(d.len(), 4);
        assert_eq!(d[0]["type"], "nowatermark");
        assert_eq!(d[0]["label"], "MP4 1080p");
        assert_eq!(d[1]["url"], "https://v/1080.mp4");
        assert_eq!(d[2]["type"], "watermark");
        assert_eq!(d[3]["type"], "mp3");
        assert_eq!(d[3]["url"], "https://v/a.mp3");
    }

    #[test]
    fn savett_label_mp4_isi_mp3_dilewati() {
        // Opsi video yang isinya URL MP3 dilewati.
        let html = r#"
            <select id="formatselect">
              <option value="{&quot;URL&quot;:[&quot;https://a/song.mp3&quot;]}">MP4HD</option>
              <option value="{&quot;URL&quot;:[&quot;https://a/song.mp3&quot;]}">MP3</option>
              <option value="{&quot;URL&quot;:[&quot;https://v/ok.mp4?sig=x&quot;]}">MP4HD</option>
            </select>
        "#;
        let http = StubHttp::baru(vec![
            (
                200,
                r#"name="csrf_token" value="T""#.to_string(),
                vec![("set-cookie".to_string(), "s=1".to_string())],
            ),
            (200, html.to_string(), Vec::new()),
        ]);
        let hasil = ttdown_from_save_tt(&http, "https://x").unwrap();
        let d = hasil["downloads"].as_array().unwrap();
        // MP4 berisi MP3 dilewati; MP3 biasa dan MP4 asli lolos.
        assert_eq!(d.len(), 2);
        assert_eq!(d[0]["type"], "mp3");
        assert_eq!(d[1]["type"], "nowatermark");
        assert_eq!(d[1]["url"], "https://v/ok.mp4?sig=x");
    }

    #[test]
    fn savett_tanpa_token_atau_cookie_melempar_pesan_yang_sama() {
        let http = StubHttp::dengan_headers(r#"name="csrf_token" value="T""#, vec![]);
        assert_eq!(
            ttdown_from_save_tt(&http, "https://x").unwrap_err().message,
            "Gagal mendapatkan token saveTT"
        );
        let http = StubHttp::dengan_headers("<p>tanpa form</p>", vec![("set-cookie", "s=1")]);
        assert_eq!(
            ttdown_from_save_tt(&http, "https://x").unwrap_err().message,
            "Gagal mendapatkan token saveTT"
        );
    }

    #[test]
    fn savett_tanpa_unduhan_melempar_pesan_per_kasus() {
        let http = StubHttp::baru(vec![
            (
                200,
                r#"name="csrf_token" value="T""#.to_string(),
                vec![("set-cookie".to_string(), "s=1".to_string())],
            ),
            (
                200,
                "<div class=\"carousel-item\" data-data=\"{}\"></div>".to_string(),
                Vec::new(),
            ),
        ]);
        assert_eq!(
            ttdown_from_save_tt(&http, "https://x").unwrap_err().message,
            "SaveTT photo no downloads"
        );

        let http = StubHttp::baru(vec![
            (
                200,
                r#"name="csrf_token" value="T""#.to_string(),
                vec![("set-cookie".to_string(), "s=1".to_string())],
            ),
            (
                200,
                "<select id=\"formatselect\"></select>".to_string(),
                Vec::new(),
            ),
        ]);
        assert_eq!(
            ttdown_from_save_tt(&http, "https://x").unwrap_err().message,
            "SaveTT tidak mengembalikan link download"
        );
    }

    #[test]
    fn yukulabs_menolak_status_false_dengan_pesan_data() {
        let http = StubHttp::tunggal(r#"{"status":false,"message":"limit"}"#);
        assert_eq!(
            ttdown_from_yuu_labs(&http, "https://x")
                .unwrap_err()
                .message,
            "limit"
        );
        let http = StubHttp::tunggal(r#"{"status":true}"#);
        assert_eq!(
            ttdown_from_yuu_labs(&http, "https://x")
                .unwrap_err()
                .message,
            "YuuLabs response invalid"
        );
        // Body bukan JSON dianggap tidak memiliki status sukses.
        let http = StubHttp::tunggal("html");
        assert_eq!(
            ttdown_from_yuu_labs(&http, "https://x")
                .unwrap_err()
                .message,
            "YuuLabs response invalid"
        );
    }

    #[test]
    fn yukulabs_mengembalikan_video_hd_dan_audio() {
        let http = StubHttp::tunggal(
            r#"{"status":true,"result":{"description":"D","author":"A",
                "videoUrl":"https://v/sd.mp4","hdVideo":"https://v/hd.mp4",
                "audioUrl":"https://v/a.mp3"}}"#,
        );
        let hasil = ttdown_from_yuu_labs(&http, "https://vt.tiktok.com/x").unwrap();
        assert_eq!(hasil["title"], "D");
        assert_eq!(hasil["author"]["username"], "A");
        assert_eq!(hasil["author"]["avatar"], Value::Null);
        assert_eq!(hasil["cover"], Value::Null);
        let d = hasil["downloads"].as_array().unwrap();
        assert_eq!(d.len(), 3);
        assert_eq!(d[0]["type"], "nowatermark");
        assert_eq!(d[1]["type"], "nowatermark_hd");
        assert_eq!(d[2]["type"], "mp3");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(
            p[0].url,
            "https://api.yuulabs.web.id/api/downloader/tiktok?url=https%3A%2F%2Fvt.tiktok.com%2Fx"
        );
    }

    #[test]
    fn yukulabs_tanpa_link_melempar_pesannya() {
        let http = StubHttp::tunggal(r#"{"status":true,"result":{"description":"D"}}"#);
        assert_eq!(
            ttdown_from_yuu_labs(&http, "https://x")
                .unwrap_err()
                .message,
            "YuuLabs tidak mengembalikan link download"
        );
    }

    #[test]
    fn musicaldown_mengisi_field_kosong_dan_membaca_halaman_hasil() {
        let halaman_awal = r#"
            <form id="submit-form">
              <input name="q" value="tiktok">
              <input name="url" value="">
              <input name="lang" value="en">
            </form>
        "#;
        let halaman_hasil = r#"
            <div class="video-header" style="background:url(https://c/cover.jpg) center"></div>
            <div class="video-desc">  Deskripsi Video  </div>
            <div class="video-author"><b>  NamaAuthor  </b></div>
            <div class="img-area"><img src="https://c/av.jpg"></div>
            <a class="download" data-event="_download_click_hd" href="https://d/720.mp4"> MP4 HD </a>
            <a class="download" href="https://d/audio.mp3">MP3</a>
            <a class="download" data-event="_download_click_x">tanpa href</a>
        "#;
        let http = StubHttp::baru(vec![
            (
                200,
                halaman_awal.to_string(),
                vec![("set-cookie".to_string(), "k=v".to_string())],
            ),
            (200, halaman_hasil.to_string(), Vec::new()),
        ]);
        let hasil = ttdown_from_musical_down(&http, "https://x").unwrap();
        assert_eq!(hasil["title"], "Deskripsi Video");
        assert_eq!(hasil["author"]["username"], "NamaAuthor");
        assert_eq!(hasil["author"]["avatar"], "https://c/av.jpg");
        assert_eq!(hasil["cover"], "https://c/cover.jpg");
        let d = hasil["downloads"].as_array().unwrap();
        assert_eq!(d.len(), 2, "tanpa href dilewati");
        // Tipe mentah MusicalDown (`_hd`, tanpa data-event untuk MP3)
        // dinormalkan ke kosakata provider lain supaya konsumen
        // `downloads[]` (plugin tiktok/aio) mengenalinya.
        assert_eq!(d[0]["type"], "nowatermark_hd");
        assert_eq!(d[0]["label"], "MP4 HD");
        assert_eq!(d[1]["type"], "mp3");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].url, "https://musicaldown.com/en");
        assert_eq!(
            p[1].body,
            Some(HttpBody::Form(
                // Field kosong pertama (`url`) diisi URL yang diminta.
                "q=tiktok&url=https%3A%2F%2Fx&lang=en".to_string()
            ))
        );
        assert_eq!(cari_header(&p[1], "cookie").as_deref(), Some("k=v"));
        assert_eq!(
            cari_header(&p[1], "content-type").as_deref(),
            Some("application/x-www-form-urlencoded; charset=UTF-8")
        );
    }

    #[test]
    fn musicaldown_tanpa_link_melempar_pesannya() {
        let http = StubHttp::baru(vec![
            (
                200,
                "<form id=\"submit-form\"></form>".to_string(),
                Vec::new(),
            ),
            (200, "<p>kosong</p>".to_string(), Vec::new()),
        ]);
        assert_eq!(
            ttdown_from_musical_down(&http, "https://x")
                .unwrap_err()
                .message,
            "MusicalDown tidak mengembalikan link download"
        );
    }

    #[test]
    fn ttdown_menolak_url_bukan_tiktok_tanpa_permintaan() {
        let http = StubHttp::tunggal("{}");
        assert_eq!(
            ttdown(&http, "https://youtube.com/x").unwrap_err().message,
            "Invalid url."
        );
        assert_eq!(http.permintaan.lock().unwrap().len(), 0);
    }

    #[test]
    fn ttdown_menggabungkan_semua_galat_berurutan() {
        // Satu respons untuk semua permintaan membuat semua provider gagal
        // berurutan.
        let http = StubHttp::tunggal(r#"{"code":1,"msg":"gagal"}"#);
        let err = ttdown(&http, "https://www.tiktok.com/@a/video/1").unwrap_err();
        assert_eq!(
            err.message,
            "rinn: rinn: status false \
             | tikwm: gagal \
             | savett(raw): Gagal mendapatkan token saveTT \
             | yuulabs: YuuLabs response invalid \
             | musicaldown: MusicalDown tidak mengembalikan link download"
        );
        // URL panjang tidak memicu GET resolve; total enam permintaan.
        assert_eq!(http.permintaan.lock().unwrap().len(), 6);
    }

    #[test]
    fn ttdown_url_pendek_memicu_get_resolve_dulu() {
        let http = StubHttp::tunggal(
            r#"{"code":0,"data":{"duration":10,"play":"/p.mp4","music":"/m.mp3"}}"#,
        );
        let hasil = ttdown(&http, "https://vt.tiktok.com/abc").unwrap();
        assert_eq!(hasil["downloads"].as_array().unwrap().len(), 2);
        let p = http.permintaan.lock().unwrap();
        assert_eq!(p[0].method, HttpMethod::Get);
        assert_eq!(p[0].url, "https://vt.tiktok.com/abc");
        assert!(
            p[1].url
                .starts_with("https://apiii-xrina.my.id/download/tiktok2?url="),
            "rinn dicoba dulu, dapat {}",
            p[1].url
        );
        assert_eq!(
            p[2].method,
            HttpMethod::Post,
            "TikWM jalan setelah rinn gagal"
        );
    }

    #[test]
    fn encode_query_param_mempertahankan_spasi_plus() {
        assert_eq!(
            encode_query_param("https://vt.tiktok.com/a b?x=1"),
            "https%3A%2F%2Fvt.tiktok.com%2Fa+b%3Fx%3D1"
        );
        assert_eq!(encode_query_param("a!'()~b"), "a!'()~b");
        assert_eq!(encode_query_param("a:b"), "a%3Ab");
    }

    #[test]
    fn durasi_nol_menerima_angka_dan_string_nol() {
        assert!(durasi_nol(Some(&json!(0))));
        assert!(durasi_nol(Some(&json!("0"))));
        assert!(!durasi_nol(Some(&json!(""))));
        assert!(!durasi_nol(Some(&json!(false))));
        assert!(!durasi_nol(Some(&json!([]))));
        assert!(!durasi_nol(Some(&Value::Null)));
        assert!(!durasi_nol(None));
        assert!(!durasi_nol(Some(&json!(1))));
        assert!(!durasi_nol(Some(&json!("abc"))));
    }

    #[test]
    fn url_dari_json_menerima_array_dan_string() {
        assert_eq!(url_dari_json(&json!("https://a")), Some(json!("https://a")));
        assert_eq!(url_dari_json(&json!(["a", "b"])), Some(json!("a")));
        assert_eq!(url_dari_json(&json!([])), None);
        assert_eq!(url_dari_json(&json!(7)), None);
    }
}
