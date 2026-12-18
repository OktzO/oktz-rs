//! Unduh audio YouTube.

use oktz_plugin_api::{Ctx, HttpCall, HttpGet, MediaSource as Ms, Reply, plugin};
use serde_json::Value;

use super::douyindl::query_encode;

/// `AGGREGATORS.izuka.base` + path.
pub(crate) const ENDPOINT: &str = "https://my.izuka-api.xyz/api/downloader/ytmp3";

/// `FORMAT_DEFAULT`.
pub(crate) const FORMAT_DEFAULT: &str = "mp3";

/// `MIMETYPE_DARI_FORMAT`.
#[allow(dead_code)] // dipakai `ytmp4.rs` lewat `super::`
const MIMETYPE_DARI_FORMAT: [(&str, &str); 14] = [
    ("mp3", "audio/mpeg"),
    ("m4a", "audio/mp4"),
    ("mp4", "audio/mp4"),
    ("m4v", "audio/mp4"),
    ("aac", "audio/aac"),
    ("ogg", "audio/ogg"),
    ("oga", "audio/ogg"),
    ("opus", "audio/ogg"),
    ("webm", "audio/webm"),
    ("wav", "audio/wav"),
    ("flac", "audio/flac"),
    ("amr", "audio/amr"),
    ("mkv", "audio/x-matroska"),
    ("3gp", "audio/3gpp"),
];

/// `FORMAT_DARI_MIME`.
const FORMAT_DARI_MIME: [(&str, &str); 23] = [
    ("audio/mpeg", "mp3"),
    ("audio/mpeg3", "mp3"),
    ("audio/x-mpeg-3", "mp3"),
    ("audio/mp4", "m4a"),
    ("audio/x-m4a", "m4a"),
    ("audio/aac", "aac"),
    ("audio/ogg", "ogg"),
    ("audio/opus", "opus"),
    ("audio/webm", "webm"),
    ("audio/wav", "wav"),
    ("audio/x-wav", "wav"),
    ("audio/vnd.wave", "wav"),
    ("audio/flac", "flac"),
    ("audio/x-flac", "flac"),
    ("audio/amr", "amr"),
    ("audio/3gpp", "3gp"),
    ("audio/x-matroska", "mkv"),
    ("video/mp4", "mp4"),
    ("video/webm", "webm"),
    ("video/quicktime", "mov"),
    ("video/x-matroska", "mkv"),
    ("video/3gpp", "3gp"),
    ("video/x-flv", "flv"),
];

/// `TOKEN_FORMAT` — gabungan kunci `MIMETYPE_DARI_FORMAT` dan nilai
/// `FORMAT_DARI_MIME`, bukan daftar terpisah: kalau
/// daftar ini melenceng dari dua tabel itu, bug "format yang berbohong" bisa
/// muncul lagi hanya di satu sisi.
const TOKEN_FORMAT: [&str; 17] = [
    "mp3", "m4a", "mp4", "m4v", "aac", "ogg", "oga", "opus", "webm", "wav", "flac", "amr", "mkv",
    "3gp", "mov", "flv", "avi",
];

/// `String(x)` untuk nilai JSON — `dasarMime`/`formatFromToken` di versi awal memanggil
/// bentuk ini sebelum membaca apa pun, jadi `null` ikut jadi string kosong.
pub(crate) fn js_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// `dasarMime` — parameter MIME dibuang, huruf kecil.
fn dasar_mime(raw: &str) -> String {
    raw.split(';').next().unwrap_or("").trim().to_lowercase()
}

/// `formatFromToken`.
pub(crate) fn format_from_token(v: Option<&Value>) -> Option<String> {
    let dasar = dasar_mime(&v.map(js_to_string).unwrap_or_default());
    let token = dasar.strip_prefix('.').unwrap_or(&dasar).to_string();
    TOKEN_FORMAT.contains(&token.as_str()).then_some(token)
}

/// `formatFromMime`.
pub(crate) fn format_from_mime(v: Option<&Value>) -> Option<String> {
    let dasar = dasar_mime(&v.map(js_to_string).unwrap_or_default());
    FORMAT_DARI_MIME
        .iter()
        .find(|(mime, _)| *mime == dasar)
        .map(|(_, format)| (*format).to_string())
}

/// `mimetypeFor`.
#[allow(dead_code)] // dipakai `ytmp4.rs` lewat `super::`
pub(crate) fn mimetype_for(format: &str) -> String {
    let token = format_from_token(Some(&Value::String(format.to_string()))).unwrap_or_default();
    let key = if token.is_empty() {
        format
    } else {
        token.as_str()
    };
    MIMETYPE_DARI_FORMAT
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| (*v).to_string())
        .or_else(|| {
            MIMETYPE_DARI_FORMAT
                .iter()
                .find(|(k, _)| *k == FORMAT_DEFAULT)
                .map(|(_, v)| (*v).to_string())
        })
        .unwrap_or_default()
}

/// `extensionFor`.
pub(crate) fn extension_for(format: &str) -> String {
    format_from_token(Some(&Value::String(format.to_string())))
        .unwrap_or_else(|| FORMAT_DEFAULT.to_string())
}

/// `new URL(x)` hanya untuk `searchParams.get("mime")` — tanpa dependensi URL.
/// `+` jadi spasi dan `%XX` jadi byte, persis `application/x-www-form-urlencoded`.
fn query_param(url: &str, key: &str) -> Option<String> {
    let query = url.split_once('?')?.1.split('#').next()?;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(k) == key {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `/^https?:\/\//i` — dipakai `urlUnduhan` dan `urlVideo` di kapabilitas.
pub(crate) fn is_http_url(s: &str) -> bool {
    let lower = s.to_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// `urlUnduhan` tiga nama pertama: `dl`, `download_url`,
/// `download`. Dipisah dari cabang `video_normal`/`url` supaya `ytmp4` bisa
/// menyisipkan cabangnya di posisi yang sama dengan versi awal.
pub(crate) fn url_nama(isi: &Value) -> String {
    for nama in ["dl", "download_url", "download"] {
        let kandidat = isi.get(nama).map(js_to_string).unwrap_or_default();
        let kandidat = kandidat.trim().to_string();
        if is_http_url(&kandidat) {
            return kandidat;
        }
    }
    String::new()
}

/// Cabang terakhir `urlUnduhan`: field `url` polos.
pub(crate) fn url_field(isi: &Value) -> String {
    let kandidat = isi.get("url").map(js_to_string).unwrap_or_default();
    let kandidat = kandidat.trim().to_string();
    if is_http_url(&kandidat) {
        kandidat
    } else {
        String::new()
    }
}

/// `formatDilaporan`.
pub(crate) fn format_dilaporkan(isi: &Value, url: &str) -> Option<String> {
    if let Some(token) = format_from_token(isi.get("format")) {
        return Some(token);
    }
    for nama in ["mime", "mimetype", "mimeType", "content_type"] {
        if let Some(format) = format_from_mime(isi.get(nama)) {
            return Some(format);
        }
    }
    query_param(url, "mime").and_then(|mime| format_from_mime(Some(&Value::String(mime))))
}

/// `normalize` — membuka ampel aggregator sendiri: `result`
/// objek (bukan array) dibuka, dan `status` yang ada TAPI bukan `true` berarti
/// gagal. Bentuk lokal `ytdl` membawa `status`-nya sendiri, jadi pemeriksaan
/// ditulis eksplisit — `!raw.status` akan salah memblokir bentuk SaveTube
/// tidak punya `status` sama sekali.
pub(crate) fn normalize(raw: &Value) -> Result<AudioDownload, ()> {
    if let Some(status) = raw.get("status")
        && status.as_bool() != Some(true)
    {
        return Err(());
    }
    let isi = match raw.get("result") {
        Some(r) if r.is_object() => r,
        _ => raw,
    };
    let mut url = url_nama(isi);
    if url.is_empty() {
        url = url_video_normal(isi);
    }
    if url.is_empty() {
        url = url_field(isi);
    }
    if url.is_empty() {
        return Err(());
    }
    let title = isi.get("title").map(js_to_string).unwrap_or_default();
    Ok(AudioDownload {
        title: title.trim().to_string(),
        format: format_dilaporkan(isi, &url).unwrap_or_else(|| FORMAT_DEFAULT.to_string()),
        url,
    })
}

/// `urlUnduhan` cabang `video_normal` — HANYA bentuk
/// array `[{ext, quality, url}]`; nilai `video_normal` string diabaikan
/// `Array.isArray` di versi awal. `ext` bukan `"mp4"` tidak pernah dipilih.
pub(crate) fn url_video_normal(isi: &Value) -> String {
    let Some(daftar) = isi.get("video_normal").and_then(Value::as_array) else {
        return String::new();
    };
    let mut terpilih: Option<&Value> = None;
    let mut kualitas_terpilih: i64 = 0;
    for item in daftar {
        if item.get("ext").and_then(Value::as_str) != Some("mp4") {
            continue;
        }
        let kualitas = item
            .get("quality")
            .map(js_to_string)
            .and_then(|raw| crate::common::parse_int(&raw))
            .unwrap_or(0);
        if terpilih.is_none() || kualitas > kualitas_terpilih {
            terpilih = Some(item);
            kualitas_terpilih = kualitas;
        }
    }
    let kandidat = terpilih
        .and_then(|item| item.get("url"))
        .map(js_to_string)
        .unwrap_or_default();
    let kandidat = kandidat.trim().to_string();
    if is_http_url(&kandidat) {
        kandidat
    } else {
        String::new()
    }
}

/// Bentuk yang `getAudioDownload` kembalikan: `{ title, format, url }`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AudioDownload {
    pub title: String,
    pub format: String,
    pub url: String,
}

/// `${title || "audio"}.${extensionFor(format)}`.
///
/// Di versi awal nama ini dioper sebagai `options.fileName` pada `sendMedia` audio,
/// tetapi `sendMedia` audio tidak menyalin `fileName` ke payload
/// , jadi `Reply::Audio` tidak membawanya. Fungsi ini
/// tetap dipertahankan sebagai padanan teks versi awal + untuk test.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn file_name(audio: &AudioDownload) -> String {
    let title = if audio.title.is_empty() {
        "audio"
    } else {
        &audio.title
    };
    format!("{title}.{}", extension_for(&audio.format))
}

/// `kanonikDari(idVideo(url))` — semua
/// backend versi awal menerima `https://www.youtube.com/watch?v=<id>`, bukan teks
/// mentah user. Pola ID = 11 karakter `[A-Za-z0-9_-]` (`POLA_ID`,
/// ); bentuk berbagi yang diterima: `youtu.be/<id>`,
/// `watch?v=<id>` (dengan parameter lain di sekitarnya),
/// `shorts|live|embed|v/<id>`.
///
/// `Err` = `idVideo` mengembalikan `null` — guard plugin `host_youtube` sudah
/// lolos, jadi ini hanya bentuk yang host-nya YouTube tapi tidak ada ID-nya.
pub(crate) fn kanonik(url: &str) -> Result<String, ()> {
    // `kandidatTautan`: tautan lengkap dulu, lalu token
    // yang memuat "youtu".
    let mentah = url.trim();
    let dasar = match tautan_lengkap(mentah) {
        Some(t) => t,
        None => mentah
            .split_whitespace()
            .find(|token| token.to_lowercase().contains("youtu"))
            .unwrap_or(mentah)
            .to_string(),
    };
    let dengan_skema = if ada_skema(&dasar) {
        dasar
    } else {
        format!("https://{dasar}")
    };
    // `parseTautan` + `hostYoutube`.
    let Some((_, host)) = host_dari(&dengan_skema) else {
        return Err(());
    };
    if host != "youtu.be" && host != "youtube.com" && !host.ends_with(".youtube.com") {
        return Err(());
    }

    // `idDariTautan`. `query` tidak dibaca langsung —
    // `query_param` memarsing URL utuh sendiri.
    let sisi = dengan_skema
        .split_once("://")
        .map(|(_, sisi)| sisi)
        .unwrap_or("");
    let sisi = sisi.split_once('/').map(|(_, ekor)| ekor).unwrap_or("");
    let path = sisi.split('?').next().unwrap_or("");
    let id: Option<String> = if host == "youtu.be" {
        // Short link resmi: seluruh segmen pertama path adalah ID-nya.
        path.split('/')
            .find(|segmen| !segmen.is_empty())
            .filter(|kandidat| pola_id(kandidat))
            .map(str::to_string)
    } else {
        // `watch?v=…` dengan parameter lain: `v` dibaca dari query.
        let mut id = query_param(&dengan_skema, "v").filter(|v| pola_id(v));
        if id.is_none() {
            // Bentuk berbagi lain: `shorts|live|embed|v/<id>`.
            let segmen: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
            for pasangan in segmen.windows(2) {
                if matches!(pasangan[0], "shorts" | "live" | "embed" | "v") && pola_id(pasangan[1])
                {
                    id = Some(pasangan[1].to_string());
                    break;
                }
            }
        }
        id
    };
    let Some(id) = id else {
        return Err(());
    };
    Ok(format!("https://www.youtube.com/watch?v={id}"))
}

/// `POLA_ID` — `^[A-Za-z0-9_-]{11}$`.
fn pola_id(s: &str) -> bool {
    s.len() == 11
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// `pastikanBentuk` + `lewatIzuka` digabung: pemeriksaan
/// bentuk aggregator diletakkan di sini juga karena `izuka` tidak butuh key.
fn unduh_izuka(http: &dyn HttpGet, kanonik: &str) -> Result<AudioDownload, ()> {
    let target = format!("{ENDPOINT}?url={}", query_encode(kanonik));
    let respons = http
        .call(&oktz_plugin_api::HttpCall::get(&target).with_timeout(60_000))
        .map_err(|_| ())?;
    if !(200..300).contains(&respons.status) {
        return Err(());
    }
    let body = respons.json().ok_or(())?;
    if body.get("status").and_then(Value::as_bool) != Some(true) {
        return Err(());
    }
    let result = body.get("result").filter(|r| r.is_object()).ok_or(())?;
    let punya = result
        .get("download_url")
        .map(crate::common::js_truthy_value)
        .unwrap_or(false);
    if !punya {
        return Err(());
    }
    normalize(result)
}

/// `lewatNexray` — backend mp3 terakhir. Nexray membawa
/// `result.url`, dipetakan versi awal jadi `download` sebelum `normalize`; ampelnya
/// dibuka [`normalize`], jadi di sini cukup status + `result.url`.
fn unduh_nexray(http: &dyn HttpGet, kanonik: &str) -> Result<AudioDownload, ()> {
    let target = format!(
        "https://api.nexray.eu.cc/downloader/ytmp3?url={}",
        query_encode(kanonik)
    );
    let respons = http
        .call(&oktz_plugin_api::HttpCall::get(&target).with_timeout(60_000))
        .map_err(|_| ())?;
    if !(200..300).contains(&respons.status) {
        return Err(());
    }
    let body = respons.json().ok_or(())?;
    if body.get("status").and_then(Value::as_bool) != Some(true) {
        return Err(());
    }
    let result = body.get("result").filter(|r| r.is_object()).ok_or(())?;
    let punya = result
        .get("url")
        .map(crate::common::js_truthy_value)
        .unwrap_or(false);
    if !punya {
        return Err(());
    }
    normalize(result)
}

/// SaveTube (`playytmp3::savetube_download`) — `/v2/info` + `/download`
/// menghasilkan URL mp3 publik `cdn*.savetube.vip`, biasanya < 2 dtk.
fn unduh_savetube(http: &dyn HttpGet, kanonik: &str) -> Result<AudioDownload, ()> {
    for _ in 0..2 {
        let v = match oktz_scraper::playytmp3::savetube_download(http, kanonik, "128") {
            Ok(v) => v,
            Err(_) => continue,
        };
        let url = v
            .get("downloadUrl")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|u| is_http_url(u))
            .ok_or(())?
            .to_string();
        if !url_audio_hidup(http, &url) {
            continue;
        }
        return Ok(AudioDownload {
            title: v
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            format: "mp3".to_string(),
            url,
        });
    }
    Err(())
}

/// yotomp3.com langsung: `/convert` mengembalikan `filename` publik
/// (`/download-file/...`). Ini backend yang dipakai izuka di belakang layar,
/// tetapi di sini tanpa amplop dan tanpa URL mati 123tokyo.
fn unduh_yotomp3(http: &dyn HttpGet, kanonik: &str) -> Result<AudioDownload, ()> {
    let respons = http
        .call(
            &HttpCall::post("https://yotomp3.com/convert")
                .header("user-agent", UA_MEDIA)
                .json(&serde_json::json!({"youtube_input": kanonik}))
                .with_timeout(90_000),
        )
        .map_err(|_| ())?;
    if !(200..300).contains(&respons.status) {
        return Err(());
    }
    let body = respons.json().ok_or(())?;
    let nama = body
        .get("filename")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(())?;
    Ok(AudioDownload {
        title: String::new(),
        format: "mp3".to_string(),
        url: format!("https://yotomp3.com/download-file/{nama}"),
    })
}

/// Backend `ytdl-native` — scraper lokal `d.ymcdn.org` (`ytdl.rs`).
/// `ytdl` tidak pernah `Err` (catch di scraper), gagalnya jadi
/// `{status:false}` yang ditolak [`normalize`].
fn unduh_ytdl(http: &dyn HttpGet, kanonik: &str) -> Result<AudioDownload, ()> {
    let v = oktz_scraper::ytdl::ytdl(http, kanonik, Some("mp3")).map_err(|_| ())?;
    normalize(&v)
}

/// ID video 11 karakter dari URL kanonik `watch?v=<id>`.
pub(crate) fn id_video(kanonik: &str) -> Result<String, ()> {
    query_param(kanonik, "v").ok_or(())
}

/// Backend InnerTube — URL `googlevideo` langsung, tanpa agregator.
pub(crate) fn unduh_langsung(ctx: &Ctx, url: &str) -> Result<AudioDownload, ()> {
    let kanonik = kanonik(url)?;
    let id = id_video(&kanonik)?;
    let format = oktz_scraper::ytplayer::resolve_audio(ctx.http.as_ref(), &id).map_err(|_| ())?;
    let bentuk = format_from_mime(Some(&Value::String(format.mime.clone())))
        .unwrap_or_else(|| FORMAT_DEFAULT.to_string());
    Ok(AudioDownload {
        title: String::new(),
        format: bentuk,
        url: format.url,
    })
}

type BackendMp3 = fn(&dyn HttpGet, &str) -> Result<AudioDownload, ()>;

fn backend_mp3() -> [BackendMp3; 5] {
    [
        unduh_savetube,
        unduh_yotomp3,
        unduh_ytdl,
        unduh_izuka,
        unduh_nexray,
    ]
}

/// `getAudioDownload` + resolver `resolve("youtube")` —
/// backend mp3: player InnerTube → `ytdl-native` (lokal) → `izuka` →
/// `nexray`. Keempatnya jalan paralel thread terpisah, yang pertama sukses
/// menang (latensi = backend tercepat, bukan jumlah); semua gagal = `Err`.
/// Thread yang kalah jalan sampai selesai lalu buang hasilnya via kanal putus.
///
/// SaveTube dicopot: `downloadUrl`-nya sekarang `/file/` yang 302 ke HTML.
pub(crate) fn unduh_audio(ctx: &Ctx, url: &str) -> Result<AudioDownload, ()> {
    let kanonik = kanonik(url)?;
    let http = ctx.http.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let backend = backend_mp3();
    let total = backend.len() + 1;
    let tx_langsung = tx.clone();
    let ctx_langsung = ctx.clone();
    let url_langsung = url.to_string();
    std::thread::spawn(move || {
        let _ = tx_langsung.send(unduh_langsung(&ctx_langsung, &url_langsung));
    });

    for f in backend {
        let tx = tx.clone();
        let http = http.clone();
        let kanonik = kanonik.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f(http.as_ref(), &kanonik));
        });
    }
    drop(tx);
    let mut gagal = 0;
    while let Ok(hasil) = rx.recv() {
        match hasil {
            Ok(audio) => return Ok(audio),
            Err(()) => {
                gagal += 1;
                if gagal == total {
                    break;
                }
            }
        }
    }
    Err(())
}

/// Link hilang.
pub(crate) fn contoh(prefix: &str) -> String {
    format!("Contoh: {prefix}ytmp3 https://youtube.com/watch?v=xxx")
}

/// Bukan host YouTube.
pub(crate) const BUKAN_YOUTUBE: &str = "❌ URL harus YouTube";

/// Cabang `catch`.
pub(crate) const GAGAL: &str = "Gagal mengunduh audio.";

/// `hostYoutube` tanpa crate regex.
pub(crate) fn host_youtube(url: &str) -> bool {
    let mentah = url.trim();
    let lengkap = tautan_lengkap(mentah);
    let dasar = match lengkap {
        Some(t) => t,
        None => mentah
            .split_whitespace()
            .find(|token| token.to_lowercase().contains("youtu"))
            .unwrap_or(mentah)
            .to_string(),
    };
    let dengan_skema = if ada_skema(&dasar) {
        dasar
    } else {
        format!("https://{dasar}")
    };
    let Some((_, host)) = host_dari(&dengan_skema) else {
        return false;
    };
    host == "youtu.be" || host == "youtube.com" || host.ends_with(".youtube.com")
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `/\bhttps?:\/\/[^\s<>"']+/i` — `\b` berarti posisi sebelum `h` bukan karakter
/// kata, jadi `xhhttp://` bukan awal tautan.
fn tautan_lengkap(mentah: &str) -> Option<String> {
    let bytes = mentah.as_bytes();
    for i in 0..bytes.len() {
        if !mentah.is_char_boundary(i) {
            continue;
        }
        if i > 0 && is_word_byte(bytes[i - 1]) {
            continue;
        }
        let rest = &mentah[i..];
        let rb = rest.as_bytes();
        let scheme_len = if rb.len() >= 7 && rb[..7].eq_ignore_ascii_case(b"http://") {
            7
        } else if rb.len() >= 8 && rb[..8].eq_ignore_ascii_case(b"https://") {
            8
        } else {
            continue;
        };
        let tail = &rest[scheme_len..];
        let cut = tail
            .find(|c: char| c.is_whitespace() || c == '<' || c == '>' || c == '"' || c == '\'')
            .unwrap_or(tail.len());
        return Some(rest[..scheme_len + cut].to_string());
    }
    None
}

/// `/^[a-z][a-z0-9+.-]*:/i`.
fn ada_skema(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphabetic() {
        return false;
    }
    for &c in &b[1..] {
        if c == b':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || c == b'+' || c == b'-' || c == b'.') {
            return false;
        }
    }
    false
}

/// `new URL(...)` yang dipakai plugin hanya untuk `protocol` + `hostname`:
/// protokol http(s), userinfo dan port dibuang, host berhenti di `/?#`.
fn host_dari(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    let host = match authority.split_once(':') {
        Some((h, _port)) => h,
        None => authority,
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme, host.to_lowercase()))
}

/// URL audio diunduh sendiri: googlevideo/aggregator mengikat URL ke IP
/// pengunduh, jadi WA tidak bisa mengambilnya dari servernya.
/// Signature berkas audio yang layak dikirim; URL mati kadang membalas
/// HTML/teks dengan status 200.
pub(crate) fn audio_magic(data: &[u8]) -> bool {
    data.starts_with(b"ID3")
        || data.starts_with(b"OggS")
        || data.get(4..8) == Some(b"ftyp")
        || (data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE"))
        || data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
        || (data.len() >= 2 && data[0] == 0xff && data[1] & 0xe0 == 0xe0)
}

const UA_MEDIA: &str =
    "Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36 Chrome/130 Mobile Safari/537.36";

fn url_audio_hidup(http: &dyn HttpGet, url: &str) -> bool {
    let res = match http.call(
        &HttpCall::get(url)
            .header("range", "bytes=0-15")
            .header("user-agent", UA_MEDIA)
            .with_timeout(20_000),
    ) {
        Ok(r) => r,
        Err(_) => return false,
    };
    (200..300).contains(&res.status) && audio_magic(res.body.bytes())
}

pub(crate) fn unduh_bytes(ctx: &Ctx, url: &str) -> Result<Vec<u8>, ()> {
    let res = ctx
        .http
        .call(
            &HttpCall::get(url)
                .header("range", "bytes=0-")
                .header("user-agent", UA_MEDIA)
                .with_timeout(120_000),
        )
        .map_err(|_| ())?;
    if !(200..300).contains(&res.status) {
        return Err(());
    }
    let data = res.body.bytes().to_vec();
    if data.is_empty() || !audio_magic(&data) {
        return Err(());
    }
    Ok(data)
}

/// Backend + unduhan bytes dalam satu balapan: backend yang URL-nya benar-benar
/// bisa diunduh yang menang. Aggregator kadang memberi URL mati/terikat IP,
/// jadi validasi harus terjadi sebelum hasilnya dipakai.
pub(crate) fn unduh_audio_bytes(ctx: &Ctx, url: &str) -> Result<(Vec<u8>, String), ()> {
    let kanonik = kanonik(url)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let total = backend_mp3().len() + 1;

    let tx_direct = tx.clone();
    let ctx_direct = ctx.clone();
    let url_direct = url.to_string();
    std::thread::spawn(move || {
        let hasil = unduh_langsung(&ctx_direct, &url_direct)
            .and_then(|audio| unduh_bytes(&ctx_direct, &audio.url).map(|b| (b, audio.format)));
        let _ = tx_direct.send(hasil);
    });

    for f in backend_mp3() {
        let tx = tx.clone();
        let ctx = ctx.clone();
        let kanonik = kanonik.clone();
        std::thread::spawn(move || {
            let hasil = f(ctx.http.as_ref(), &kanonik)
                .and_then(|audio| unduh_bytes(&ctx, &audio.url).map(|b| (b, audio.format)));
            let _ = tx.send(hasil);
        });
    }
    drop(tx);

    let mut gagal = 0;
    while let Ok(hasil) = rx.recv() {
        match hasil {
            Ok((data, format)) => return Ok((data, mimetype_for(&format))),
            Err(()) => {
                gagal += 1;
                if gagal == total {
                    break;
                }
            }
        }
    }
    Err(())
}

fn format_dari_magic(data: &[u8]) -> &'static str {
    if data.starts_with(b"ID3") || (data.len() >= 2 && data[0] == 0xff && data[1] & 0xe0 == 0xe0) {
        "mp3"
    } else if data.starts_with(b"OggS") {
        "opus"
    } else if data.get(4..8) == Some(b"ftyp") {
        "m4a"
    } else if data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        "webm"
    } else {
        "m4a"
    }
}

/// Backend terakhir: biner `yt-dlp` yang dipasang launcher (`bin/yt-dlp`).
/// Dipakai saat InnerTube dan semua aggregator gagal.
pub(crate) fn unduh_audio_ytdlp(url: &str) -> Result<(Vec<u8>, String), String> {
    let biner = crate::nsfw::ytdlp::jalur_ytdlp()
        .ok_or_else(|| crate::common::i18n_tr("plugins.ytmp3.ka99aafb62a"))?;
    let dir = std::env::temp_dir();
    let nama = format!(
        "oktz-yt-audio-{}-{}",
        std::process::id(),
        crate::common::now_ms()
    );
    let pola = dir.join(crate::common::i18n_tr_fill(
        "plugins.ytmp3.k31051ff4f2",
        &[("p0", &format!("{}", nama))],
    ));
    let argumen: Vec<String> = vec![
        "-f".into(),
        "bestaudio[ext=m4a]/bestaudio/best".into(),
        "--no-playlist".into(),
        "--no-part".into(),
        "--no-mtime".into(),
        "--no-cache-dir".into(),
        "--no-progress".into(),
        "--socket-timeout".into(),
        "20".into(),
        "--retries".into(),
        "2".into(),
        "--ignore-config".into(),
        "--no-warnings".into(),
        "-o".into(),
        pola.to_string_lossy().into_owned(),
        "--".into(),
        url.into(),
    ];
    crate::nsfw::ytdlp::jalankan(&biner, &argumen, std::time::Duration::from_secs(300))?;
    let entri = std::fs::read_dir(&dir)
        .map_err(|e| format!("baca temp: {e}"))?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with(&nama))
        .map(|e| e.path())
        .ok_or_else(|| crate::common::i18n_tr("plugins.ytmp3.k22e4cad8a1"))?;
    let data = std::fs::read(&entri).map_err(|e| {
        crate::common::i18n_tr_fill("plugins.ytmp3.k53069c4e1a", &[("p0", &format!("{}", e))])
    })?;
    let _ = std::fs::remove_file(&entri);
    if data.is_empty() {
        return Err(crate::common::i18n_tr("plugins.ytmp3.ka928579283"));
    }
    let format = format_dari_magic(&data).to_string();
    Ok((data, format))
}

#[plugin(
    name = "ytmp3",
    alias = ["youtubemp3", "ytaudio"],
    category = "download",
    description = "Download audio YouTube",
    usage = ".ytmp3 <url>",
    example = ".ytmp3 https://youtube.com/watch?v=xxx",
    cooldown = 20,
    energi = 2,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn ytmp3(ctx: Ctx) -> Reply {
    let url = ctx.text.trim();
    if url.is_empty() {
        return Reply::text(contoh(&ctx.prefix));
    }
    if !host_youtube(url) {
        return Reply::text(BUKAN_YOUTUBE);
    }

    match unduh_audio_bytes(&ctx, url) {
        Ok((data, mimetype)) => {
            Reply::audio(Ms::bytes(data).with_mimetype(mimetype)).with_reaction("✅")
        }
        Err(()) => match unduh_audio_ytdlp(url) {
            Ok((data, format)) => {
                Reply::audio(Ms::bytes(data).with_mimetype(mimetype_for(&format)))
                    .with_reaction("✅")
            }
            Err(e) => {
                tracing::warn!(url, error = %e, "ytmp3: semua backend gagal");
                Reply::text(GAGAL).with_reaction("❌")
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Stub {
        /// Respons per-backend dicocokkan dari potongan URL: backend `ytdl`
        /// di `d.ymcdn.org`, `izuka` di `my.izuka-api.xyz`, `nexray`
        /// `api.nexray.eu.cc`. `None` = transport error.
        per_backend: Vec<(&'static str, Option<Value>)>,
        seen: Mutex<Vec<String>>,
    }

    impl Stub {
        fn per_backend(per_backend: Vec<(&'static str, Option<Value>)>) -> Arc<Stub> {
            Arc::new(Stub {
                per_backend,
                seen: Mutex::new(Vec::new()),
            })
        }
        fn body(v: Value) -> Arc<Stub> {
            // Semua backend dapat jawaban yang sama.
            Self::per_backend(vec![("", Some(v))])
        }
        fn offline() -> Arc<Stub> {
            Self::per_backend(vec![("", None)])
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            if url.contains("cdn.example") || url.starts_with("https://n/") {
                return Ok(HttpResponse {
                    status: 200,
                    body: HttpBody::Bytes {
                        data: Arc::from(b"ID3audio".as_slice()),
                        mimetype: Some("audio/mpeg".into()),
                    },
                    headers: vec![],
                });
            }
            let (_, nilai) = self
                .per_backend
                .iter()
                .find(|(penanda, _)| url.contains(penanda))
                .ok_or(oktz_plugin_api::HttpError {
                    message: format!("URL tak dikenal stub: {url}"),
                })?;
            let text = nilai
                .clone()
                .ok_or(oktz_plugin_api::HttpError {
                    message: "offline".into(),
                })?
                .to_string();
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(text.into_bytes()),
                    mimetype: Some("application/json".into()),
                },
                headers: vec![],
            })
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            // Rantai mp3 hanya GET; POST tidak pernah ditunggu di sini.
            Err(oktz_plugin_api::HttpError {
                message: "stub tidak melayani POST".into(),
            })
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
    }

    fn run(http: Arc<Stub>, text: &str) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "ytmp3".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: text.into(),
            args: vec![text.into()],
            http,
            ..Default::default()
        };
        (oktz_plugin_api::find("ytmp3").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn reaksi(r: &Reply) -> Option<&str> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji.as_str()),
            _ => None,
        }
    }

    /// Isi balasan sebenarnya: `Reaction { reply }` dibuka satu lapis.
    fn isi(r: &Reply) -> &Reply {
        match r.without_mutations() {
            Reply::Reaction { reply, .. } => reply.as_ref(),
            lain => lain,
        }
    }

    fn ok_body() -> Value {
        serde_json::json!({
            "status": true,
            "result": {
                "title": "Lagu Contoh",
                "format": "mp3",
                "download_url": "https://cdn.example/a.mp3"
            }
        })
    }

    /// Bentuk `ytdl` yang sukses (`{status:true, title, dl}` — `ytdl.rs:269`).
    fn ytdl_ok() -> Value {
        serde_json::json!({
            "status": true,
            "title": "Lagu ytdl",
            "dl": "https://cdn.example/lokal.mp3"
        })
    }

    #[test]
    fn a_resolved_download_sends_the_audio_media() {
        // ytdl lokal gagal (status:false), izuka sukses → audio izuka.
        let http = Stub::per_backend(vec![
            (
                "ymcdn",
                Some(serde_json::json!({"status": false, "mess": "x"})),
            ),
            ("izuka", Some(ok_body())),
            (
                "nexray",
                Some(serde_json::json!({"status": true, "result": {"url": "https://n/a.mp3"}})),
            ),
        ]);
        let r = run(http.clone(), "https://youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(reaksi(&r), Some("✅"));
        match isi(&r) {
            Reply::Audio { media, .. } => {
                let m = media.as_ref().expect("audio harus punya sumber");
                assert_eq!(m.mimetype(), Some("audio/mpeg"), "format dilaporkan mp3");
            }
            lain => panic!("harus audio, dapat {lain:?}"),
        }
        // Balapan: backend yang menang tak tentu; yang pasti ia menerima URL
        // kanonik (bukan teks mentah user).
        let seen = http.seen.lock().unwrap().clone();
        assert!(
            seen.iter().any(|u| u.contains("watch%3Fv%3DdQw4w9WgXcQ")),
            "backend menerima URL kanonik: {seen:?}"
        );
    }

    #[test]
    fn the_local_ytdl_shape_is_normalized_directly() {
        // Bentuk sukses `ytdl` (`{status:true, title, dl}`) dibaca `normalize`
        // Dipanggil langsung karena menjalankan scraper ytdl di stub butuh
        // tiga balasan berantai (init → convert → progress); itu sudah ditutup
        // test scraper `oktz-scraper/ytdl.rs`.
        let audio = normalize(&ytdl_ok()).unwrap();
        assert_eq!(audio.url, "https://cdn.example/lokal.mp3");
        assert_eq!(audio.title, "Lagu ytdl");
        assert_eq!(
            audio.format, "mp3",
            "FORMAT_DEFAULT untuk backend yang diam"
        );
    }

    #[test]
    fn nexray_wins_when_it_is_the_only_successful_backend() {
        let gagal = serde_json::json!({"status": false});
        let http = Stub::per_backend(vec![
            ("ymcdn", Some(gagal.clone())),
            ("izuka", Some(gagal)),
            (
                "nexray",
                Some(serde_json::json!({"status": true, "result": {"url": "https://n/x.mp3"}})),
            ),
        ]);
        let r = run(http.clone(), "https://youtu.be/dQw4w9WgXcQ");
        assert_eq!(reaksi(&r), Some("✅"));
        assert!(matches!(isi(&r), Reply::Audio { .. }));
        let seen = http.seen.lock().unwrap().clone();
        assert!(
            seen.iter()
                .any(|u| u.contains("api.nexray.eu.cc/downloader/ytmp3")),
            "nexray dihubungi: {seen:?}"
        );
    }

    #[test]
    fn kanonik_mengikuti_kanonikdari_idvideo() {
        // `kanonikDari(idVideo(url))` — semua bentuk share
        // dipetakan ke watch?v=<id>.
        assert_eq!(
            kanonik("https://youtu.be/dQw4w9WgXcQ").unwrap(),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
        assert_eq!(
            kanonik("https://www.youtube.com/shorts/dQw4w9WgXcQ").unwrap(),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
        assert_eq!(
            kanonik("putar https://youtu.be/dQw4w9WgXcQ dong").unwrap(),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
        assert_eq!(
            kanonik("https://www.youtube.com/watch?app=desktop&v=dQw4w9WgXcQ&t=1s").unwrap(),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
        // Host YouTube tanpa ID → gagal (`idVideo` null).
        assert!(kanonik("https://www.youtube.com/").is_err());
        // Host lain dengan ID di query → bukan YouTube (`hostYoutube`).
        assert!(kanonik("https://evil.example/?v=dQw4w9WgXcQ").is_err());
    }

    #[test]
    fn registers_with_the_js_plugin_config() {
        let p = oktz_plugin_api::find("ytmp3").unwrap();
        assert_eq!(p.meta.name, "ytmp3");
        assert_eq!(p.meta.alias, ["youtubemp3", "ytaudio"]);
        assert_eq!(p.meta.category, "download");
        assert_eq!(p.meta.description, "Download audio YouTube");
        assert_eq!(p.meta.usage, ".ytmp3 <url>");
        assert_eq!(p.meta.example, ".ytmp3 https://youtube.com/watch?v=xxx");
        assert_eq!(p.meta.cooldown, 20);
        assert_eq!(p.meta.energi, 2);
        // versi awal tidak menyebut satu pun flag permission.
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
        assert!(!p.meta.is_admin && !p.meta.is_bot_admin);
        assert!(p.meta.is_enabled);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["youtubemp3", "ytaudio"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "ytmp3");
        }
    }

    #[test]
    fn only_youtube_hosts_pass_the_guard() {
        for good in [
            "https://youtube.com/watch?v=xxx",
            "https://m.youtube.com/watch?v=xxx",
            "https://youtu.be/xxx",
            "https://www.youtube.com/shorts/xxx",
            "youtu.be/xxx",
            "putar https://youtu.be/xxx dong",
            "  https://youtube.com/watch?v=xxx  ",
        ] {
            assert!(host_youtube(good), "harus lolos: {good}");
        }
        for bad in [
            "https://youtube.com.evil.example/x",
            "https://notyoutube.com/x",
            "https://evil.example/?r=youtube.com",
            "ftp://youtube.com/x",
            "",
            "   ",
            "halo dunia",
        ] {
            assert!(!host_youtube(bad), "harus ditolak: {bad}");
        }
    }

    #[test]
    fn a_missing_link_shows_the_example_without_reacting() {
        let http = Stub::body(ok_body());
        let r = run(http.clone(), "");
        assert_eq!(
            text_of(&r),
            "Contoh: .ytmp3 https://youtube.com/watch?v=xxx"
        );
        assert_eq!(reaksi(&r), None);
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn a_foreign_host_is_rejected_without_any_request() {
        let http = Stub::body(ok_body());
        let r = run(http.clone(), "https://youtube.com.evil.example/x");
        assert_eq!(text_of(&r), BUKAN_YOUTUBE);
        assert_eq!(reaksi(&r), None);
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn an_empty_title_becomes_audio_and_an_empty_format_becomes_mp3() {
        let audio = AudioDownload {
            title: String::new(),
            format: String::new(),
            url: "https://cdn.example/a".into(),
        };
        assert_eq!(file_name(&audio), "audio.mp3");
        assert_eq!(mimetype_for(""), "audio/mpeg");
        assert_eq!(extension_for(""), "mp3");
    }

    #[test]
    fn the_reported_format_wins_over_the_requested_one() {
        // ada karena aggregator menjawab `webm` untuk slot
        // mp3; nama berkas dan mimetype harus mengikuti yang dilaporkan host.
        let isi = serde_json::json!({
            "download_url": "https://cdn.example/a?mime=audio%2Fwebm",
            "mime": "audio/webm"
        });
        let audio = normalize(&isi).unwrap();
        assert_eq!(audio.format, "webm");
        assert_eq!(file_name(&audio), "audio.webm");
        assert_eq!(mimetype_for(&audio.format), "audio/webm");
    }

    #[test]
    fn the_mime_query_parameter_is_read_when_no_field_reports_a_format() {
        let isi = serde_json::json!({"url": "https://x.googlevideo.com/v?mime=audio%2Fogg%3B+codecs%3Dopus&id=1"});
        let audio = normalize(&isi).unwrap();
        assert_eq!(audio.format, "ogg");
        assert_eq!(mimetype_for(&audio.format), "audio/ogg");
    }

    #[test]
    fn an_unknown_format_token_falls_back_to_mp3() {
        assert_eq!(format_from_token(Some(&serde_json::json!("360"))), None);
        assert_eq!(
            format_from_token(Some(&serde_json::json!(".MP3"))),
            Some("mp3".into())
        );
        assert_eq!(format_from_token(Some(&Value::Null)), None);
        assert_eq!(format_from_token(None), None);
    }

    #[test]
    fn a_response_without_a_download_url_reports_the_failure_message() {
        for body in [
            serde_json::json!({ "status": false, "msg": "gagal" }),
            serde_json::json!({ "status": true, "result": {} }),
            serde_json::json!({ "status": true, "result": { "download_url": "" } }),
            serde_json::json!({ "status": true, "result": { "download_url": "ftp://x/a.mp3" } }),
            serde_json::json!({ "status": true }),
            serde_json::json!([]),
        ] {
            let r = run(
                Stub::body(body.clone()),
                "https://youtube.com/watch?v=dQw4w9WgXcQ",
            );
            assert_eq!(text_of(&r), GAGAL, "body {body}");
            assert_eq!(reaksi(&r), Some("❌"));
        }
    }

    #[test]
    fn a_transport_failure_reports_the_same_message() {
        let r = run(Stub::offline(), "https://youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(text_of(&r), GAGAL);
        assert_eq!(reaksi(&r), Some("❌"));
    }

    #[derive(Debug)]
    struct StubPlayer {
        terakhir: std::sync::Mutex<Option<Value>>,
    }

    impl StubPlayer {
        fn baru() -> Self {
            Self {
                terakhir: std::sync::Mutex::new(None),
            }
        }
    }

    fn player_body() -> Value {
        serde_json::json!({
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "formats": [],
                "adaptiveFormats": [{
                    "itag": 140,
                    "height": 0,
                    "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                    "contentLength": "3449447",
                    "url": "https://rr1.googlevideo.com/audioplayback?itag=140"
                }]
            }
        })
    }

    impl HttpGet for StubPlayer {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            Err(HttpError {
                message: "stub tanpa GET".into(),
            })
        }
        fn post_json(&self, _: &str, body: &Value) -> Result<HttpResponse, HttpError> {
            *self.terakhir.lock().unwrap() = Some(body.clone());
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(player_body().to_string().into_bytes()),
                    mimetype: Some("application/json".into()),
                },
                headers: vec![],
            })
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            Err(HttpError {
                message: "stub tanpa post_form".into(),
            })
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            Err(HttpError {
                message: "stub tanpa multipart".into(),
            })
        }
    }

    fn ctx_player() -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "ytmp3".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: "https://youtube.com/watch?v=dQw4w9WgXcQ".into(),
            args: vec!["https://youtube.com/watch?v=dQw4w9WgXcQ".into()],
            http: Arc::new(StubPlayer::baru()),
            ..Default::default()
        }
    }

    #[test]
    fn unduh_langsung_mengirim_id_video_bukan_url() {
        let http = Arc::new(StubPlayer::baru());
        let ctx = Ctx {
            http: http.clone(),
            ..ctx_player()
        };
        unduh_langsung(&ctx, "https://youtube.com/watch?v=dQw4w9WgXcQ").unwrap();
        let body = http
            .terakhir
            .lock()
            .unwrap()
            .clone()
            .expect("player dipanggil");
        assert_eq!(body["videoId"], "dQw4w9WgXcQ");
    }

    #[test]
    fn unduh_audio_cukup_dengan_player() {
        let ctx = ctx_player();
        let audio = unduh_audio(&ctx, "https://youtube.com/watch?v=dQw4w9WgXcQ").unwrap();
        assert_eq!(
            audio.url,
            "https://rr1.googlevideo.com/audioplayback?itag=140"
        );
    }

    #[test]
    fn format_audio_diambil_dari_mime() {
        let ctx = ctx_player();
        let audio = unduh_audio(&ctx, "https://youtube.com/watch?v=dQw4w9WgXcQ").unwrap();
        assert_eq!(audio.format, "m4a");
        assert_eq!(mimetype_for(&audio.format), "audio/mp4");
    }

    #[test]
    #[ignore = "uji jaringan YouTube MP3; set OKTZ_TEST_YTMP3_URL"]
    fn live_ytmp3_mengambil_audio() {
        // Uji live padanan.
        use crate::download::live_test::{assert_media, env_required, live_ctx};

        let url = env_required("OKTZ_TEST_YTMP3_URL");
        let (http, ctx) = live_ctx("ytmp3", &url, vec![url.clone()]);
        let reply = (oktz_plugin_api::find("ytmp3").unwrap().handler)(ctx);
        assert_media(&reply, &["audio"], &http);
    }
}
