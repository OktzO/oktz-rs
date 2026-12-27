//! Downloader serba-platform.
//!
//! Alur `aiodl`: deteksi platform dari host URL, jalankan handler utamanya,
//! lalu bila handler gagal coba `handle_savefbs` sebagai cadangan (kecuali
//! Threads, yang memang langsung memakai Savefbs). Bila cadangan juga
//! gagal, error pertama yang dikembalikan.
//!
//! Handler utama memakai ulang scraper yang sama dengan plugin dedicated-nya
//! — TikTok lewat [`crate::tiktok::ttdown`] (rinn → TikWM → SaveTT → …),
//! Twitter lewat [`crate::twitter::x_dl`], Facebook lewat
//! [`crate::fbdown::fbdown`], CapCut lewat [`crate::btch::capcut`], Reddit
//! lewat [`crate::reddit::reddit_dl`] — supaya `.aio` tidak lebih sering
//! gagal daripada command dedicated-nya dan tidak ada implementasi kedua
//! yang harus dirawat.
//!
//! Respons memuat `platform`, `title`, `thumbnail`, opsional `author`, dan
//! `media`; field opsional yang tidak ada tidak disertakan. HTML Savefbs
//! diurai dengan parser ringan untuk selector yang dipakai modul ini.
//! Permintaan Savefbs memakai `.terima_semua_status()` agar respons 4xx/5xx
//! tetap bisa dibaca.

use std::sync::OnceLock;

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::common::{decode_entitas, host_cocok, host_dari};

const UA_SAVEFBS: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/137.0.0.0 Mobile Safari/537.36";

// ---------------------------------------------------------------------------
// Utilitas kecil
// ---------------------------------------------------------------------------

fn teks_atau(v: Option<&Value>, bawaan: &str) -> String {
    v.and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(bawaan)
        .to_string()
}

fn teks_atau_null(v: Option<&Value>) -> Value {
    v.and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| Value::String(s.to_string()))
        .unwrap_or(Value::Null)
}

/// Pola regex yang dipakai beberapa kali dalam file ini.
struct Pola {
    kutip: Regex,
}

fn pola() -> &'static Pola {
    static P: OnceLock<Pola> = OnceLock::new();
    P.get_or_init(|| Pola {
        kutip: Regex::new(r"'([^']+)'").expect("pola kutip"),
    })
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
            i += pos + 1 + lewat;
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

/// Atribut pertama yang cocok, entitas didekode.
fn atribut(el: &Elemen, nama: &str) -> Option<String> {
    el.attrs
        .iter()
        .find(|(k, _)| k == nama)
        .map(|(_, v)| decode_entitas(v))
}

/// Teks semua keturunan.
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

/// Apakah elemen memiliki token kelas tersebut.
fn punya_kelas(el: &Elemen, kelas: &str) -> bool {
    el.attrs
        .iter()
        .filter(|(k, _)| k == "class")
        .flat_map(|(_, v)| v.split_whitespace())
        .any(|c| c == kelas)
}

/// Semua keturunan dengan kelas tersebut, apa pun tag-nya.
fn dengan_kelas<'a>(akar: &'a Elemen, kelas: &str, keluar: &mut Vec<&'a Elemen>) {
    for simpul in &akar.anak {
        if let Simpul::Elemen(el) = simpul {
            if punya_kelas(el, kelas) {
                keluar.push(el);
            }
            dengan_kelas(el, kelas, keluar);
        }
    }
}

/// Elemen pertama dengan tag dan kelas tersebut.
fn cari_kelas<'a>(akar: &'a Elemen, tag: &str, kelas: &str) -> Option<&'a Elemen> {
    for simpul in &akar.anak {
        if let Simpul::Elemen(el) = simpul {
            if el.tag == tag && punya_kelas(el, kelas) {
                return Some(el);
            }
            if let Some(cocok) = cari_kelas(el, tag, kelas) {
                return Some(cocok);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Handler per platform
// ---------------------------------------------------------------------------

/// Domain per platform; host harus sama persis atau subdomainnya.
/// Pencocokan substring pada seluruh URL menerima `notinstagram.com`,
/// `max.com` (mengandung `x.com`), dan `evil.com/?u=instagram.com`.
const PLATFORM_DETECT: [(&str, &[&str]); 9] = [
    // Shortlink (`instagr.am`, `redd.it`, `t.co`) diteruskan ke handler
    // platformnya; bila handler tidak bisa membacanya, fallback Savefbs
    // yang mengikuti redirect-nya.
    ("instagram", &["instagram.com", "instagr.am"]),
    ("youtube", &["youtube.com", "youtu.be"]),
    ("tiktok", &["tiktok.com"]),
    ("facebook", &["facebook.com", "fb.watch", "fb.com"]),
    ("pinterest", &["pin.it"]),
    ("capcut", &["capcut.com"]),
    (
        "twitter",
        &[
            "twitter.com",
            "x.com",
            "fxtwitter.com",
            "vxtwitter.com",
            "fixupx.com",
            "t.co",
        ],
    ),
    ("threads", &["threads.net", "threads.com"]),
    ("reddit", &["reddit.com", "redd.it"]),
];

/// Deteksi platform dari host URL, tanpa memakai HTTP.
fn deteksi_platform(url: &str) -> Option<&'static str> {
    let host = host_dari(url)?;
    // Pinterest punya banyak ccTLD (`pinterest.co.uk`, `id.pinterest.com`),
    // tapi label `pinterest` saja tidak cukup: `pinterest.evil.com` bukan
    // Pinterest. Yang diterima: `[sub.]pinterest.<tld>` atau
    // `[sub.]pinterest.<co|com|org|net|ac>.<ccTLD 2 huruf>`.
    let label: Vec<&str> = host.split('.').collect();
    if let Some(i) = label.iter().position(|l| *l == "pinterest") {
        let sisa = &label[i + 1..];
        let sah = i <= 1
            && match sisa {
                [_tld] => true,
                [kedua, cctld] => {
                    matches!(*kedua, "co" | "com" | "org" | "net" | "ac") && cctld.len() == 2
                }
                _ => false,
            };
        if sah {
            return Some("pinterest");
        }
    }
    PLATFORM_DETECT
        .iter()
        .find(|(_, domain)| domain.iter().any(|d| host_cocok(&host, d)))
        .map(|(kunci, _)| *kunci)
}

/// Deteksi platform dari URL tanpa melakukan permintaan HTTP.
pub fn detect_platform(_http: &dyn HttpGet, url: &str) -> Option<&'static str> {
    deteksi_platform(url)
}

/// Handler Instagram.
fn handle_instagram(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let result = crate::ig::instagram_download(http, url)?;
    let mut media = Vec::new();
    if let Some(daftar) = result.get("media").and_then(Value::as_array) {
        for item in daftar {
            let Some(alamat) = item
                .get("url")
                .and_then(Value::as_str)
                .filter(|u| !u.is_empty())
            else {
                continue;
            };
            let tipe = item.get("type").and_then(Value::as_str);
            media.push(json!({
                "type": if matches!(tipe, Some("video") | Some("mp4")) { "video" } else { "image" },
                "url": alamat,
            }));
        }
    }
    if media.is_empty() {
        return Err(HttpError {
            message: "Instagram tidak mengembalikan media".to_string(),
        });
    }
    let mut out = Map::new();
    out.insert(
        "platform".to_string(),
        Value::String("instagram".to_string()),
    );
    out.insert(
        "title".to_string(),
        Value::String(teks_atau(
            result.get("title"),
            &teks_atau(result.get("username"), "Instagram"),
        )),
    );
    out.insert(
        "thumbnail".to_string(),
        teks_atau_null(result.get("thumbnail")),
    );
    out.insert("media".to_string(), Value::Array(media));
    Ok(Value::Object(out))
}

fn unduh_hasil(hasil: &Value) -> Option<&str> {
    hasil
        .get("results")
        .and_then(|r| r.get("download"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn judul_hasil(hasil: &Value) -> Option<&str> {
    hasil
        .get("results")
        .and_then(|r| r.get("title"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// Handler YouTube: satu konversi mp4 saja.
///
/// Dulu mp4 dan mp3 dikonversi serial dan keduanya dikirim: dua kali waktu
/// konversi untuk isi yang sama (audio ada command-nya sendiri), dan
/// kegagalan konversi pertama membatalkan semuanya. Media kosong juga
/// dulu dianggap sukses sehingga fallback Savefbs tidak pernah menyala.
fn handle_youtube(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let video = crate::ytdl::youtube_download(http, url, Some("mp4"))?;
    let Some(url_video) = unduh_hasil(&video) else {
        return Err(HttpError {
            message: "YouTube tidak mengembalikan media".to_string(),
        });
    };
    let mut out = Map::new();
    out.insert("platform".to_string(), Value::String("youtube".to_string()));
    let title = judul_hasil(&video).unwrap_or("YouTube").to_string();
    out.insert("title".to_string(), Value::String(title));
    out.insert("thumbnail".to_string(), Value::Null);
    out.insert(
        "media".to_string(),
        Value::Array(vec![
            json!({ "type": "video", "url": url_video, "quality": "mp4" }),
        ]),
    );
    Ok(Value::Object(out))
}

/// Handler Facebook lewat [`crate::fbdown::fbdown`] — scraper yang sama
/// dengan plugin `facebookdl`, mencoba empat core backend. Media pertama
/// (HD bila ada, urutan `medias` memang HD lalu SD) yang dikirim; mengirim
/// keduanya berarti video yang sama terkirim dua kali.
fn handle_facebook(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let gagal = || HttpError {
        message: "Facebook API returned no data".to_string(),
    };
    let data = crate::fbdown::fbdown(http, url).map_err(|_| gagal())?;
    if data.get("status").and_then(Value::as_bool) != Some(true) {
        return Err(gagal());
    }
    let hasil = data.get("result");
    let pertama = hasil
        .and_then(|r| r.get("medias"))
        .and_then(Value::as_array)
        .and_then(|daftar| {
            daftar.iter().find(|m| {
                m.get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|u| !u.is_empty())
            })
        });
    let Some(pertama) = pertama else {
        return Err(gagal());
    };
    let kualitas = pertama
        .get("quality")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_uppercase();
    let mut out = Map::new();
    out.insert(
        "platform".to_string(),
        Value::String("facebook".to_string()),
    );
    out.insert(
        "title".to_string(),
        Value::String(teks_atau(hasil.and_then(|r| r.get("title")), "Facebook")),
    );
    out.insert("thumbnail".to_string(), Value::Null);
    out.insert(
        "media".to_string(),
        Value::Array(vec![json!({
            "type": "video",
            "url": pertama.get("url").cloned().unwrap_or(Value::Null),
            "quality": kualitas,
        })]),
    );
    Ok(Value::Object(out))
}

/// Handler CapCut lewat [`crate::btch::capcut`] — klien yang sama dengan
/// plugin `capcutdl`, bukan salinan `btch_get` lokal.
fn handle_capcut(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let gagal = || HttpError {
        message: "No CapCut video".to_string(),
    };
    let data = crate::btch::capcut(http, url);
    if data.get("status").and_then(Value::as_bool) != Some(true) {
        return Err(gagal());
    }
    let Some(video_url) = data
        .get("originalVideoUrl")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Err(gagal());
    };
    let mut out = Map::new();
    out.insert("platform".to_string(), Value::String("capcut".to_string()));
    out.insert(
        "title".to_string(),
        Value::String(teks_atau(data.get("title"), "CapCut")),
    );
    out.insert(
        "thumbnail".to_string(),
        teks_atau_null(data.get("thumbnail")),
    );
    out.insert(
        "media".to_string(),
        Value::Array(vec![json!({ "type": "video", "url": video_url })]),
    );
    Ok(Value::Object(out))
}

/// Handler Pinterest.
fn handle_pinterest(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let result = crate::pindl::scrape_pinterest(http, url)?;
    let daftar = result.get("media").and_then(Value::as_array);
    if daftar.is_none_or(|a| a.is_empty()) {
        return Err(HttpError {
            message: "No media found".to_string(),
        });
    }
    let mut media = Vec::new();
    for item in daftar.map_or(&[][..], Vec::as_slice) {
        let Some(alamat) = item
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
        else {
            continue;
        };
        media.push(json!({
            "type": if item.get("type").and_then(Value::as_str) == Some("video") { "video" } else { "image" },
            "url": alamat,
            "quality": teks_atau_null(item.get("quality")),
        }));
    }
    if media.is_empty() {
        return Err(HttpError {
            message: "No media found".to_string(),
        });
    }
    let mut out = Map::new();
    out.insert(
        "platform".to_string(),
        Value::String("pinterest".to_string()),
    );
    out.insert(
        "title".to_string(),
        Value::String(teks_atau(result.get("title"), "Pinterest")),
    );
    out.insert("thumbnail".to_string(), Value::Null);
    out.insert("media".to_string(), Value::Array(media));
    Ok(Value::Object(out))
}

/// Handler TikTok lewat [`crate::tiktok::ttdown`] — rantai provider yang
/// sama dengan plugin `tiktok` (rinn → TikWM → SaveTT → yuulabs →
/// musicaldown). Implementasi TikWM+SaveTT lokal yang dulu ada di sini
/// tidak memakai rinn (TikWM sendiri tercatat 403, lihat header
/// `rinn.rs`) dan mengirim video HD + NoWM sekaligus, jadi user menerima
/// video yang sama dua kali.
fn handle_tiktok(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let hasil = crate::tiktok::ttdown(http, url)?;
    let unduhan = hasil
        .get("downloads")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    fn alamat(item: &Value) -> Option<&str> {
        item.get("url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
    }
    fn tipe(item: &Value) -> &str {
        item.get("type").and_then(Value::as_str).unwrap_or_default()
    }

    // Slide foto: semua foto + audio, tanpa mp4 slideshow-nya.
    let foto: Vec<Value> = unduhan
        .iter()
        .filter(|item| matches!(tipe(item), "photo" | "image"))
        .filter_map(|item| alamat(item).map(|u| json!({ "type": "image", "url": u })))
        .collect();
    // Video: satu varian terbaik saja, bukan semua kualitas sekaligus.
    let video = ["nowatermark_hd", "nowatermark", "video", "watermark"]
        .iter()
        .find_map(|cari| {
            unduhan
                .iter()
                .find(|item| tipe(item) == *cari)
                .and_then(|item| alamat(item))
        })
        .map(|u| json!({ "type": "video", "url": u }));
    let audio = unduhan
        .iter()
        .find(|item| matches!(tipe(item), "mp3" | "audio"))
        .and_then(|item| alamat(item))
        .map(|u| json!({ "type": "audio", "url": u, "quality": "mp3" }));

    let mut media = Vec::new();
    if foto.is_empty() {
        media.extend(video);
    } else {
        media.extend(foto);
    }
    media.extend(audio);
    if media.is_empty() {
        return Err(HttpError {
            message: "TikTok tidak mengembalikan media".to_string(),
        });
    }

    let penulis = hasil.get("author");
    let mut out = Map::new();
    out.insert("platform".to_string(), Value::String("tiktok".to_string()));
    out.insert(
        "title".to_string(),
        Value::String(teks_atau(hasil.get("title"), "TikTok")),
    );
    out.insert("thumbnail".to_string(), teks_atau_null(hasil.get("cover")));
    out.insert(
        "author".to_string(),
        teks_atau_null(penulis.and_then(|a| a.get("nickname").or_else(|| a.get("username")))),
    );
    out.insert("media".to_string(), Value::Array(media));
    Ok(Value::Object(out))
}

/// Handler Twitter/X lewat [`crate::twitter::x_dl`] — scraper yang sama
/// dengan plugin `twitterdl`, mengembalikan semua media post (foto, video,
/// gif). Savefbs hanya mengembalikan satu video dan tetap jadi cadangan
/// lewat mekanisme fallback `aiodl`.
fn handle_twitter(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let post = crate::twitter::x_dl(http, url)?;
    let media: Vec<Value> = post
        .get("media")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|item| {
            item.get("url")
                .and_then(Value::as_str)
                .is_some_and(|u| !u.is_empty())
        })
        .cloned()
        .collect();
    if media.is_empty() {
        return Err(HttpError {
            message: "Tweet tidak punya media".to_string(),
        });
    }
    let mut out = Map::new();
    out.insert("platform".to_string(), Value::String("twitter".to_string()));
    out.insert(
        "title".to_string(),
        Value::String(teks_atau(
            post.get("text"),
            &teks_atau(post.get("name"), "Twitter"),
        )),
    );
    out.insert("thumbnail".to_string(), Value::Null);
    out.insert("author".to_string(), teks_atau_null(post.get("author")));
    out.insert("media".to_string(), Value::Array(media));
    Ok(Value::Object(out))
}

/// Handler Reddit lewat [`crate::reddit::reddit_dl`] (redvid), yang selama
/// ini tidak punya pemanggil. `download_url` dari redvid bisa relatif
/// (`/download?token=…`), jadi diabsolutkan ke host-nya sebelum dikirim —
/// URL relatif tidak bisa diunduh pipeline.
fn handle_reddit(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let data = crate::reddit::reddit_dl(http, url)?;
    if data.get("status").and_then(Value::as_bool) != Some(true) {
        return Err(HttpError {
            message: teks_atau(data.get("error"), "Reddit tidak mengembalikan media"),
        });
    }
    let hasil = data
        .get("results")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut media = Vec::new();
    for item in hasil {
        let Some(alamat) = item
            .get("download_url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
        else {
            continue;
        };
        let alamat = if alamat.starts_with("http://") || alamat.starts_with("https://") {
            alamat.to_string()
        } else if let Some(sisa) = alamat.strip_prefix("//") {
            format!("https://{sisa}")
        } else if let Some(sisa) = alamat.strip_prefix('/') {
            format!("https://redvid.io/{sisa}")
        } else {
            format!("https://redvid.io/{alamat}")
        };
        media.push(json!({
            "type": if item.get("type").and_then(Value::as_str) == Some("video") { "video" } else { "image" },
            "url": alamat,
        }));
    }
    if media.is_empty() {
        return Err(HttpError {
            message: "Reddit tidak mengembalikan media".to_string(),
        });
    }
    let mut out = Map::new();
    out.insert("platform".to_string(), Value::String("reddit".to_string()));
    out.insert(
        "title".to_string(),
        Value::String(teks_atau(data.get("title"), "Reddit")),
    );
    out.insert(
        "thumbnail".to_string(),
        teks_atau_null(hasil.first().and_then(|item| item.get("thumbnail"))),
    );
    out.insert("media".to_string(), Value::Array(media));
    Ok(Value::Object(out))
}

/// Handler Savefbs untuk Threads dan cadangan platform lain.
fn handle_savefbs(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let base = "https://savefbs.com/api/v1/aio";
    let info = http.call(
        &HttpCall::post(format!("{base}/html"))
            .header("accept", "*/*")
            .header("content-type", "application/json")
            .header(
                "referer",
                "https://savefbs.com/all-in-one-video-downloader/",
            )
            .header("user-agent", UA_SAVEFBS)
            .terima_semua_status()
            .json(&json!({ "vid": url, "prefix": "savefbs.com", "ex": "", "format": "" })),
    )?;
    let dok = urai(&info.text());

    let title = cari_kelas(&dok, "h3", "text-sm")
        .map(teks_dari)
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    let thumb = cari_kelas(&dok, "img", "aio-thumbnail").and_then(|el| atribut(el, "src"));

    let mut tombol = Vec::new();
    dengan_kelas(&dok, "aio-format-btn", &mut tombol);
    let token = tombol
        .first()
        .and_then(|el| atribut(el, "data-loader-id"))
        .filter(|t| !t.is_empty());
    let mut formats: Vec<String> = Vec::new();
    for el in &tombol {
        let Some(onclick) = atribut(el, "onclick") else {
            continue;
        };
        if let Some(tangkapan) = pola().kutip.captures(&onclick).and_then(|c| c.get(1)) {
            formats.push(tangkapan.as_str().to_string());
        }
    }

    let Some(token) = token else {
        return Err(HttpError {
            message: "Savefbs returned no data".to_string(),
        });
    };
    if formats.is_empty() {
        return Err(HttpError {
            message: "Savefbs returned no data".to_string(),
        });
    }

    const VIDEO_PRIORITY: [&str; 4] = ["1080", "720", "480", "360"];
    const AUDIO_FORMATS: [&str; 2] = ["mp3", "wav"];
    let format = VIDEO_PRIORITY
        .iter()
        .find(|f| formats.iter().any(|x| x.as_str() == **f))
        .map(|f| (*f).to_string())
        .or_else(|| {
            formats
                .iter()
                .find(|f| !AUDIO_FORMATS.contains(&f.as_str()))
                .cloned()
        })
        .or_else(|| formats.first().cloned())
        .unwrap_or_default();

    let dl = http.call(
        &HttpCall::post(format!("{base}/download"))
            .header("accept", "*/*")
            .header("content-type", "application/json")
            .header(
                "referer",
                "https://savefbs.com/all-in-one-video-downloader/",
            )
            .header("user-agent", UA_SAVEFBS)
            .terima_semua_status()
            .json(&json!({ "token": token, "format": format })),
    )?;
    let dl_data = dl.json().unwrap_or(Value::Null);
    let unduh = dl_data
        .get("url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            dl_data
                .get("download")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            dl_data
                .get("data")
                .and_then(|d| d.get("url"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        });
    let Some(unduh) = unduh else {
        return Err(HttpError {
            message: "Savefbs no download URL".to_string(),
        });
    };

    let is_audio = AUDIO_FORMATS.contains(&format.as_str());
    // Post foto (mis. Threads) mengembalikan URL gambar; melabelinya
    // video membuat kiriman rusak. Ekstensi URL yang menentukan.
    let jalur = unduh
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let tipe = if is_audio {
        "audio"
    } else if jalur.ends_with(".jpg")
        || jalur.ends_with(".jpeg")
        || jalur.ends_with(".png")
        || jalur.ends_with(".webp")
    {
        "image"
    } else if jalur.ends_with(".gif") {
        "gif"
    } else {
        "video"
    };
    let mut media = Map::new();
    media.insert("type".to_string(), Value::String(tipe.to_string()));
    media.insert("url".to_string(), Value::String(unduh.to_string()));
    media.insert("quality".to_string(), Value::String(format));

    let mut out = Map::new();
    out.insert("platform".to_string(), Value::String("savefbs".to_string()));
    out.insert(
        "title".to_string(),
        Value::String(if title.is_empty() {
            "Downloaded".to_string()
        } else {
            title
        }),
    );
    out.insert(
        "thumbnail".to_string(),
        match thumb.filter(|t| !t.is_empty()) {
            Some(t) => Value::String(t),
            None => Value::Null,
        },
    );
    out.insert(
        "media".to_string(),
        Value::Array(vec![Value::Object(media)]),
    );
    Ok(Value::Object(out))
}

/// Unduh media dari URL platform yang dikenali.
pub fn aiodl(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError> {
    let Some(platform) = deteksi_platform(url) else {
        return Err(HttpError {
            message: "Platform tidak dikenali".to_string(),
        });
    };
    let hasil = match platform {
        "instagram" => handle_instagram(http, url),
        "youtube" => handle_youtube(http, url),
        "tiktok" => handle_tiktok(http, url),
        "facebook" => handle_facebook(http, url),
        "pinterest" => handle_pinterest(http, url),
        "capcut" => handle_capcut(http, url),
        "twitter" => handle_twitter(http, url),
        "reddit" => handle_reddit(http, url),
        "threads" => handle_savefbs(http, url),
        lain => Err(HttpError {
            message: format!("Handler untuk {lain} tidak tersedia"),
        }),
    };
    match hasil {
        Ok(v) => Ok(v),
        Err(err) => {
            // Cadangan Savefbs, kecuali Threads yang sudah memakainya.
            if platform != "threads"
                && let Ok(v) = handle_savefbs(http, url)
            {
                return Ok(v);
            }
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Stub `HttpGet` yang mencatat permintaan dan membalas berurutan.
    #[derive(Debug)]
    struct StubHttp {
        permintaan: Mutex<Vec<oktz_plugin_api::HttpCall>>,
        balasan: Mutex<Vec<String>>,
        header: Mutex<Vec<(String, String)>>,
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
            let mut antrean = self.balasan.lock().unwrap();
            let isi = if antrean.is_empty() {
                String::new()
            } else {
                antrean.remove(0)
            };
            Ok(oktz_plugin_api::HttpResponse {
                status: 200,
                body: oktz_plugin_api::HttpBody::Bytes {
                    data: std::sync::Arc::from(isi.into_bytes()),
                    mimetype: None,
                },
                headers: self.header.lock().unwrap().clone(),
            })
        }
    }

    fn stub(daftar: &[&str]) -> StubHttp {
        StubHttp {
            permintaan: Mutex::new(Vec::new()),
            balasan: Mutex::new(daftar.iter().map(|s| (*s).to_string()).collect()),
            header: Mutex::new(Vec::new()),
        }
    }

    #[test]
    fn platform_dikenali_sesuai_urutan_pola() {
        let h = oktz_plugin_api::NoHttp;
        assert_eq!(
            detect_platform(&h, "https://WWW.Instagram.com/p/abc"),
            Some("instagram")
        );
        assert_eq!(
            detect_platform(&h, "https://vt.tiktok.com/x/"),
            Some("tiktok")
        );
        assert_eq!(
            detect_platform(&h, "https://fb.watch/abc/"),
            Some("facebook")
        );
        assert_eq!(detect_platform(&h, "https://pin.it/abc"), Some("pinterest"));
        assert_eq!(
            detect_platform(&h, "https://x.com/a/status/1"),
            Some("twitter")
        );
        // Shortlink diteruskan ke handler platformnya (+ fallback Savefbs).
        assert_eq!(detect_platform(&h, "https://t.co/a"), Some("twitter"));
        assert_eq!(
            detect_platform(&h, "https://instagr.am/p/abc"),
            Some("instagram")
        );
        assert_eq!(detect_platform(&h, "https://redd.it/abc"), Some("reddit"));
        assert_eq!(
            detect_platform(&h, "https://instagram.com/reel/youtu.be"),
            Some("instagram")
        );
        // Deteksi per host, bukan substring: domain mirip dan URL yang
        // hanya menyebut platform di query bukan platform itu.
        for jahat in [
            "https://notinstagram.com/p/abc",
            "https://instagram.com.evil.com/p/abc",
            "https://evil.com/?u=instagram.com",
            "https://max.com/a/status/1",
            "https://nottiktok.com/@x/video/1",
            "https://pinterest.evil.com/pin/1",
            "https://x.pinterest.evil.com/pin/1",
            "https://pinterest.com.evil.com/pin/1",
        ] {
            assert_eq!(detect_platform(&h, jahat), None, "{jahat}");
        }
        // Domain yang dulu hilang: Threads .com dan Pinterest ccTLD.
        assert_eq!(
            detect_platform(&h, "https://www.threads.com/@x/post/1"),
            Some("threads")
        );
        assert_eq!(
            detect_platform(&h, "https://www.pinterest.co.uk/pin/1/"),
            Some("pinterest")
        );
        assert_eq!(
            detect_platform(&h, "https://www.reddit.com/r/x/comments/1"),
            Some("reddit")
        );
    }

    #[test]
    fn platform_tidak_dikenali_melempar_error() {
        let http = stub(&[]);
        let err = aiodl(&http, "https://contoh.example/nope").unwrap_err();
        assert_eq!(err.message, "Platform tidak dikenali");
        assert!(http.permintaan.lock().unwrap().is_empty());
    }

    #[test]
    fn instagram_melewati_scraper_modul_lain() {
        let http = stub(&[r#"[{"thumbnail":"t","url":"https://cdn/a.jpg"}]"#]);
        let hasil = aiodl(&http, "https://www.instagram.com/p/abc").unwrap();
        assert_eq!(hasil["platform"], "instagram");
        assert_eq!(hasil["title"], "Instagram");
        assert_eq!(hasil["thumbnail"], "t");
        assert_eq!(hasil["media"][0]["type"], "image");
        assert_eq!(hasil["media"][0]["url"], "https://cdn/a.jpg");
    }

    #[test]
    fn facebook_gagal_jadi_teks_tetap_bukan_pesan_klien_http() {
        let http = stub(&[r#"{"status":false,"message":"404 Not Found"}"#]);
        let err = aiodl(&http, "https://www.facebook.com/watch/?v=1").unwrap_err();
        // Cadangan Savefbs juga gagal (antrean habis), jadi error asli yang
        // dilempar.
        assert_eq!(err.message, "Facebook API returned no data");
    }

    #[test]
    fn facebook_mengambil_satu_video_terbaik_saja() {
        let http =
            stub(&[r#"{"status":true,"HD":"https://f/hd.mp4","Normal_video":"https://f/sd.mp4"}"#]);
        let hasil = aiodl(&http, "https://www.facebook.com/watch/?v=1").unwrap();
        assert_eq!(hasil["platform"], "facebook");
        let media = hasil["media"].as_array().unwrap();
        assert_eq!(media.len(), 1, "HD dan SD bukan dua kiriman");
        assert_eq!(media[0]["url"], "https://f/hd.mp4");
        assert_eq!(media[0]["quality"], "HD");
    }

    #[test]
    fn capcut_mengambil_video_asli_dan_thumbnail() {
        let http = stub(&[
            r#"{"status":true,"title":"Template","thumbnail":"https://c/cover.jpg","originalVideoUrl":"https://c/v.mp4"}"#,
        ]);
        let hasil = aiodl(
            &http,
            "https://www.capcut.com/template-detail/7299286607478181121",
        )
        .unwrap();
        assert_eq!(hasil["platform"], "capcut");
        assert_eq!(hasil["title"], "Template");
        assert_eq!(hasil["thumbnail"], "https://c/cover.jpg");
        assert_eq!(hasil["media"][0]["url"], "https://c/v.mp4");
    }

    #[test]
    fn pinterest_mengambil_dari_modul_scraper_lain() {
        let payload = serde_json::json!({
            "data": {"v3GetPinQueryv2": {"data": {
                "title": "Pin",
                "storyPinData": {"pages": [{"blocks": [{"videoDataV2": {"videoList": {
                    "videoList720P": {"v720P": {
                        "url": "https://v1.pinimg.com/videos/iht/720p/v.mp4",
                        "height": 1280, "width": 720
                    }}
                }}}]}]}
            }}}
        });
        let html = format!(
            r#"<html><script>window.__PWS_RELAY_REGISTER_COMPLETED_REQUEST__("%7B%7D", {payload});</script></html>"#
        );
        let http = stub(&[&html]);
        let hasil = aiodl(&http, "https://id.pinterest.com/pin/1/").unwrap();
        assert_eq!(hasil["platform"], "pinterest");
        assert_eq!(hasil["title"], "Pin");
        assert_eq!(hasil["media"][0]["type"], "video");
        assert_eq!(hasil["media"][0]["quality"], "1280p");
        assert_eq!(
            hasil["media"][0]["url"],
            "https://v1.pinimg.com/videos/iht/720p/v.mp4"
        );
    }

    #[test]
    fn tiktok_lewat_ttdown_rinn_satu_video_plus_audio() {
        // Balasan rinn `/download/tiktok2`: video + audio. Dulu aio
        // memakai TikWM sendiri dan mengirim HD + NoWM sekaligus.
        let http = stub(&[
            r#"{"status":true,"data":{"title":"Viral","duration":"0:12","author":{"username":"omag","nickname":"Omag","avatar":"https://a/av.jpg"},"statistics":{"likes":"1K"},"medias":[{"type":"video","url":"https://v/no.mp4","quality":"without_watermark"},{"type":"audio","url":"https://a/a.mp3"}]}}"#,
        ]);
        let hasil = aiodl(&http, "https://www.tiktok.com/@omag/video/1").unwrap();
        assert_eq!(hasil["platform"], "tiktok");
        assert_eq!(hasil["title"], "Viral");
        assert_eq!(hasil["author"], "Omag");
        let media = hasil["media"].as_array().unwrap();
        assert_eq!(media.len(), 2);
        assert_eq!(media[0]["type"], "video");
        assert_eq!(media[0]["url"], "https://v/no.mp4");
        assert_eq!(media[1]["type"], "audio");
        assert_eq!(media[1]["url"], "https://a/a.mp3");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1, "rinn langsung menjawab");
        assert!(
            p[0].url
                .starts_with("https://apiii-xrina.my.id/download/tiktok2?url="),
            "{}",
            p[0].url
        );
    }

    #[test]
    fn tiktok_slide_foto_tanpa_video_slideshow() {
        let http = stub(&[
            r#"{"status":true,"data":{"title":"Slide","duration":"0","author":{"username":"u","nickname":"N"},"medias":[{"type":"image","url":"https://p/1.jpg"},{"type":"image","url":"https://p/2.jpg"},{"type":"audio","url":"https://a/a.mp3"}]}}"#,
        ]);
        let hasil = aiodl(&http, "https://www.tiktok.com/@u/photo/1").unwrap();
        let media = hasil["media"].as_array().unwrap();
        let tipe: Vec<&str> = media.iter().map(|m| m["type"].as_str().unwrap()).collect();
        assert_eq!(tipe, ["image", "image", "audio"]);
    }

    #[test]
    fn twitter_lewat_x_dl_semua_media_termasuk_gif() {
        // Balasan syndication: satu foto + satu animated_gif.
        let http = stub(&[
            r#"{"__typename":"Tweet","text":"halo dunia","user":{"name":"Nama","screen_name":"pengguna"},"mediaDetails":[{"type":"photo","media_url_https":"https://p/1.jpg"},{"type":"animated_gif","video_info":{"variants":[{"content_type":"video/mp4","bitrate":0,"url":"https://v/g.mp4"}]}}]}"#,
        ]);
        let hasil = aiodl(&http, "https://x.com/pengguna/status/123").unwrap();
        assert_eq!(hasil["platform"], "twitter");
        assert_eq!(hasil["title"], "halo dunia");
        assert_eq!(hasil["author"], "pengguna");
        let media = hasil["media"].as_array().unwrap();
        assert_eq!(media.len(), 2);
        assert_eq!(media[0]["type"], "image");
        assert_eq!(media[1]["type"], "gif");
        assert_eq!(media[1]["url"], "https://v/g.mp4");
    }

    #[test]
    fn reddit_lewat_reddit_dl_url_relatif_diabsolutkan() {
        let view = r#"<div class="response-cinema-content">
  <h1 class="response-cinema-title">Judul Reddit</h1>
  <div class="response-cinema-gallery-item">
    <img class="thumbnail-image" src="https://t/1.jpg">
    <a href="/download?token=abc">Download Video</a>
  </div>
</div>"#;
        let badan = format!(
            r#"{{"success":true,"view":{}}}"#,
            serde_json::to_string(view).unwrap()
        );
        let http = stub(&[&badan]);
        let hasil = aiodl(&http, "https://www.reddit.com/r/x/comments/1").unwrap();
        assert_eq!(hasil["platform"], "reddit");
        assert_eq!(hasil["title"], "Judul Reddit");
        assert_eq!(hasil["thumbnail"], "https://t/1.jpg");
        assert_eq!(hasil["media"][0]["type"], "video");
        assert_eq!(
            hasil["media"][0]["url"],
            "https://redvid.io/download?token=abc"
        );
    }

    #[test]
    fn twitter_gagal_lalu_savefbs_menolong_sebagai_cadangan() {
        // x_dl: syndication bukan Tweet, fxtwitter bukan 200. Lalu Savefbs.
        let tombol = r#"<html><body><h3 class="text-sm"> Judul Savefbs </h3>
             <img class="aio-thumbnail" src="https://f/t.jpg">
             <button class="aio-format-btn" data-loader-id="TOK" onclick="dl('360')"></button>
             <button class="aio-format-btn" data-loader-id="TOK" onclick="dl('1080')"></button>
             <button class="aio-format-btn" data-loader-id="TOK" onclick="dl('mp3')"></button>
             </body></html>"#;
        let http = stub(&[
            r#"{"__typename":"TweetUnavailable"}"#,
            r#"{"code":404}"#,
            tombol,
            r#"{"url":"https://f/720.mp4"}"#,
        ]);
        let hasil = aiodl(&http, "https://x.com/satu/status/1").unwrap();
        assert_eq!(hasil["platform"], "savefbs");
        assert_eq!(hasil["title"], "Judul Savefbs");
        assert_eq!(hasil["thumbnail"], "https://f/t.jpg");
        // Prioritas 1080 menang dari 360 dan mp3.
        assert_eq!(hasil["media"][0]["type"], "video");
        assert_eq!(hasil["media"][0]["quality"], "1080");
        assert_eq!(hasil["media"][0]["url"], "https://f/720.mp4");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 4, "syndication, fxtwitter, lalu 2x savefbs");
        assert_eq!(p[2].url, "https://savefbs.com/api/v1/aio/html");
        assert_eq!(p[3].url, "https://savefbs.com/api/v1/aio/download");
        assert!(p[3].terima_semua_status, "status 4xx tetap dibaca");
    }

    #[test]
    fn savefbs_tanpa_token_melempar_error() {
        let http = stub(&[
            "<html><body><button class=\"aio-format-btn\" onclick=\"dl('360')\"></button></body></html>",
        ]);
        let err = aiodl(&http, "https://www.threads.net/@x/post/1").unwrap_err();
        assert_eq!(err.message, "Savefbs returned no data");
    }

    #[test]
    fn youtube_satu_konversi_video_saja() {
        let http = stub(&[
            r#"{"convertURL":"https://konv/c"}"#,
            r#"{"progressURL":"https://konv/p","downloadURL":"https://konv/v.mp4","title":"Vidi"}"#,
            r#"{"progress":3}"#,
        ]);
        let hasil = aiodl(&http, "https://youtu.be/dQw4w9WgXcQ").unwrap();
        assert_eq!(hasil["platform"], "youtube");
        assert_eq!(hasil["title"], "Vidi");
        assert_eq!(hasil["thumbnail"], json!(null));
        let media = hasil["media"].as_array().unwrap();
        assert_eq!(media.len(), 1, "tanpa konversi mp3 kedua");
        assert_eq!(
            media[0],
            json!({"type": "video", "url": "https://konv/v.mp4", "quality": "mp4"})
        );
        assert_eq!(
            http.permintaan.lock().unwrap().len(),
            3,
            "satu alur konversi saja"
        );
    }
}
