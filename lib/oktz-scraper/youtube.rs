//! SaveTube (link langsung YouTube), pencarian InnerTube, dan dekripsi
//! payload SaveTube dengan AES-128-CBC.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use regex::{Captures, Regex};
use serde_json::{Map, Value, json};

use crate::common::field;

// ---------------------------------------------------------------------------
// Konstanta
// ---------------------------------------------------------------------------

/// Kunci AES-128 SaveTube, 16 byte dalam hex.
const KY: &str = "C5D58EF67A7584E4A29F6C35BBC4EB12";

/// Format yang diterima SaveTube.
const FMT: [&str; 7] = ["144", "240", "360", "480", "720", "1080", "mp3"];

/// User-Agent SaveTube.
const UA_SAVETUBE: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Mobile Safari/537.36";

/// Jumlah percobaan maksimum SaveTube.
const MAX_COB: u32 = 4;

const REFERER_SAVETUBE: &str = "https://save-tube.com/";

/// API key InnerTube.
const INNER_KEY: &str = "AIzaSyAO_FJ2SlqU8Q4STEHLGCilw_Y9_11qcW8";

/// User-Agent InnerTube.
const INNER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

// ---------------------------------------------------------------------------
// Pola regex (dikompilasi sekali)
// ---------------------------------------------------------------------------

/// Pola kata kunci judul yang dipakai dua regex turunan.
const LP: &str = r"lyrics?|official\s*(music\s*)?video|audio|visualizer|mv|m/v|hd|4k|8k|full\s*song|original\s*mix|remaster(ed)?|live|cover|clean|explicit|extended|radio\s*edit|slowed|reverb|sped\s*up|color\s*coded|sub\s*indo|terjemahan|lyric\s*video";

struct Pola {
    /// Grup tangkapan 3 adalah ID video.
    id_video: Regex,
    /// Uji apakah query sudah berupa URL YouTube.
    url_youtube: Regex,
    /// Pola kata kunci tanpa batas kata.
    lp: Regex,
    /// Pola kata kunci dengan batas kata.
    lp_kata: Regex,
    /// Emoji dan simbol yang dibuang dari judul.
    simbol: Regex,
    /// Grup dalam tanda kurung.
    kurung: Regex,

    garis_miring: Regex,

    pisah: Regex,

    tag: Regex,

    spasi_panjang: Regex,

    ekor: Regex,

    kepala: Regex,
}

fn pola() -> &'static Pola {
    static P: std::sync::OnceLock<Pola> = std::sync::OnceLock::new();
    P.get_or_init(|| Pola {
        id_video: Regex::new(
            r"^((?:https?:)?//)?((?:www|m|music)\.)?(?:youtube\.com|youtu\.be)/(?:watch\?v=)?(?:embed/)?(?:v/)?(?:shorts/)?([a-zA-Z0-9_-]{11})",
        )
        .expect("pola id video"),
        url_youtube: Regex::new(r"^((?:https?:)?//)?((?:www|m|music)\.)?(?:youtube\.com|youtu\.be)/")
            .expect("pola url youtube"),
        lp: Regex::new(&format!("(?i)(?:{LP})")).expect("pola lp"),
        lp_kata: Regex::new(&format!(r"(?i)\b(?:{LP})\b")).expect("pola lp kata"),
        simbol: Regex::new(
            r"[\x{1F300}-\x{1FAFF}\x{2600}-\x{27BF}\x{2190}-\x{21FF}\x{2B00}-\x{2BFF}\x{FE0F}\x{200D}]",
        )
        .expect("pola simbol"),
        kurung: Regex::new(r"[\(\[\{][^\)\]\}]*[\)\]\}]").expect("pola kurung"),
        garis_miring: Regex::new(r"//+").expect("pola garis miring"),
        pisah: Regex::new(r"[|:]{1,2}").expect("pola pisah"),
        tag: Regex::new(r"[#@]\S+").expect("pola tag"),
        spasi_panjang: Regex::new(r"\s{2,}").expect("pola spasi panjang"),
        ekor: Regex::new(r"\s+-\s*$").expect("pola ekor"),
        kepala: Regex::new(r"^\s*-\s+").expect("pola kepala"),
    })
}

// ---------------------------------------------------------------------------
// Fungsi publik
// ---------------------------------------------------------------------------

/// Cari video YouTube dan kembalikan URL watch-nya, atau kembalikan query
/// yang sudah berupa URL YouTube.
pub fn search_youtube(http: &dyn HttpGet, q: &str) -> Result<String, HttpError> {
    if pola().url_youtube.is_match(q) {
        return Ok(q.to_string());
    }
    let res = http.call(
        &HttpCall::post(format!(
            "https://www.youtube.com/youtubei/v1/search?key={INNER_KEY}"
        ))
        .header("content-type", "application/json")
        .header("user-agent", INNER_UA)
        .header("x-youtube-client-name", "1")
        .header("x-youtube-client-version", "2.20240101.00.00")
        .json(&json!({
            "context": {
                "client": {
                    "clientName": "WEB",
                    "clientVersion": "2.20240101.00.00",
                    "hl": "en",
                    "gl": "US"
                }
            },
            "query": q
        })),
    )?;

    if !(200..300).contains(&res.status) {
        return Err(HttpError {
            message: format!("Pencarian gagal HTTP {}", res.status),
        });
    }
    let data = res.json().unwrap_or(Value::Null);

    let mut ketemu: Vec<&Value> = Vec::new();
    kumpulkan_video_renderer(data.get("contents"), &mut ketemu);
    if ketemu.is_empty() {
        return Err(HttpError {
            message: "video tidak ditemukan".to_string(),
        });
    }
    let video_id = ketemu[0]
        .get("videoId")
        .and_then(Value::as_str)
        .unwrap_or("");
    Ok(format!("https://www.youtube.com/watch?v={video_id}"))
}

/// Unduh byte dari URL dengan beberapa percobaan.
pub fn to_buffer(http: &dyn HttpGet, url: &str, retries: u32) -> Result<Vec<u8>, HttpError> {
    let mut terakhir: Option<HttpError> = None;
    for i in 0..retries {
        match http.get(url) {
            Ok(res) => return Ok(res.body.bytes().to_vec()),
            Err(e) => {
                terakhir = Some(e);
                if i + 1 < retries {
                    std::thread::sleep(std::time::Duration::from_millis(800 * u64::from(i) + 800));
                }
            }
        }
    }

    Err(terakhir.unwrap_or(HttpError {
        message: String::new(),
    }))
}

/// Ambil URL video langsung YouTube dengan format yang diminta.
pub fn get_youtube_direct_url(
    http: &dyn HttpGet,
    url: &str,
    format: Option<&str>,
) -> Result<Value, HttpError> {
    let format = format.unwrap_or("360");

    let mut formats: Vec<&str> = Vec::new();
    for f in [format, "480", "720", "240", "144"] {
        if !formats.contains(&f) {
            formats.push(f);
        }
    }

    let mut terakhir: Option<HttpError> = None;
    for fmt in formats {
        match savetube_download(http, url, fmt) {
            Ok(v)
                if v.get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|u| !u.is_empty()) =>
            {
                return Ok(v);
            }
            Ok(_) => {}
            Err(e) => terakhir = Some(e),
        }
    }
    Err(terakhir.unwrap_or(HttpError {
        message: "Gagal mendapatkan link download video".to_string(),
    }))
}

// ---------------------------------------------------------------------------
// SaveTube
// ---------------------------------------------------------------------------

/// Ambil host CDN acak SaveTube.
fn ambil_cdn(http: &dyn HttpGet) -> Result<String, HttpError> {
    let res = http.get("https://media.savetube.vip/api/random-cdn")?;
    let data = res.json().unwrap_or(Value::Null);
    Ok(data
        .get("cdn")
        .and_then(Value::as_str)
        .unwrap_or("-")
        .to_string())
}

/// Unduh lewat SaveTube dengan retry.
fn savetube_download(http: &dyn HttpGet, url: &str, format: &str) -> Result<Value, HttpError> {
    let Some(id) = pola()
        .id_video
        .captures(url)
        .and_then(|c| c.get(3))
        .map(|m| m.as_str().to_string())
    else {
        return Err(HttpError {
            message: "ID tidak bisa diambil dari URL".to_string(),
        });
    };
    if !FMT.contains(&format) {
        return Err(HttpError {
            message: format!("Format tidak valid. Pilihan: {}", FMT.join(", ")),
        });
    }

    let mut terakhir: Option<HttpError> = None;
    for attempt in 1..=MAX_COB {
        match coba_savetube(http, &id, format) {
            Ok(v) => return Ok(v),
            Err(e) => {
                terakhir = Some(e);
                if attempt < MAX_COB {
                    std::thread::sleep(std::time::Duration::from_millis(800 * u64::from(attempt)));
                }
            }
        }
    }
    Err(HttpError {
        message: format!(
            "SaveTube gagal: {}",
            terakhir.map(|e| e.message).unwrap_or_default()
        ),
    })
}

/// Satu percobaan SaveTube.
fn coba_savetube(http: &dyn HttpGet, id: &str, format: &str) -> Result<Value, HttpError> {
    let cdn = ambil_cdn(http)?;

    let info_res = http.call(
        &HttpCall::post(format!("https://{cdn}/v2/info"))
            .header("content-type", "application/json")
            .header("user-agent", UA_SAVETUBE)
            .json(&json!({ "url": format!("https://www.youtube.com/watch?v={id}") })),
    )?;
    let info = dekrip(
        info_res
            .json()
            .unwrap_or(Value::Null)
            .get("data")
            .unwrap_or(&Value::Null),
    )?;

    let mut body = Map::new();
    body.insert(
        "downloadType".to_string(),
        json!(if format == "mp3" { "audio" } else { "video" }),
    );
    body.insert(
        "quality".to_string(),
        json!(if format == "mp3" { "128" } else { format }),
    );
    if let Some(k) = info.get("key") {
        body.insert("key".to_string(), k.clone());
    }

    let dl_res = http.call(
        &HttpCall::post(format!("https://{cdn}/download"))
            .header("content-type", "application/json")
            .header("user-agent", UA_SAVETUBE)
            .header("referer", REFERER_SAVETUBE)
            .json(&Value::Object(body)),
    )?;
    let dl = dl_res.json().unwrap_or(Value::Null);
    let dl_url = field(&dl, "data.downloadUrl")
        .cloned()
        .unwrap_or(Value::Null);
    if !dl_url.as_str().is_some_and(|u| !u.is_empty()) {
        return Err(HttpError {
            message: "downloadUrl tidak ditemukan".to_string(),
        });
    }

    let mut out = Map::new();
    out.insert(
        "title".to_string(),
        Value::String(clean_title(
            info.get("title").and_then(Value::as_str).unwrap_or(""),
        )),
    );
    if let Some(v) = info.get("title") {
        out.insert("rawTitle".to_string(), v.clone());
    }
    let thumb = info
        .get("thumbnail")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));
    out.insert("thumb".to_string(), Value::String(thumb));
    if let Some(v) = info.get("duration") {
        out.insert("duration".to_string(), v.clone());
    }
    out.insert("format".to_string(), Value::String(format.to_string()));
    out.insert("url".to_string(), dl_url);
    Ok(Value::Object(out))
}

// ---------------------------------------------------------------------------
// Pencarian InnerTube
// ---------------------------------------------------------------------------

/// Kumpulkan simpul `videoRenderer` dengan `videoId` yang tidak kosong.
fn kumpulkan_video_renderer<'a>(simpul: Option<&'a Value>, out: &mut Vec<&'a Value>) {
    let Some(simpul) = simpul.filter(|v| v.is_object() || v.is_array()) else {
        return;
    };
    if let Some(r) = simpul.get("videoRenderer")
        && r.get("videoId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
    {
        out.push(r);
        return;
    }
    match simpul {
        Value::Array(a) => {
            for v in a {
                kumpulkan_video_renderer(Some(v), out);
            }
        }
        Value::Object(m) => {
            for v in m.values() {
                kumpulkan_video_renderer(Some(v), out);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// `clean_title`
// ---------------------------------------------------------------------------

/// Trim spasi Unicode termasuk BOM.
fn trim_spasi(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

/// Bersihkan judul video: buang simbol, tag, dan kata kunci umum.
fn clean_title(raw: &str) -> String {
    let p = pola();
    let sumber = raw.to_string();
    let mut t: String = sumber.clone();

    t = p.simbol.replace_all(&t, "").into_owned();
    t = p
        .kurung
        // `lp.test(m)` tanpa flag `g`, jadi selalu posisi nol. Balikan
        // closure harus `String`: `&str` yang dipinjam dari `Captures`
        // hidup lebih singkat dari `Cow` yang sedang dibangun.
        .replace_all(&t, |m: &Captures| {
            let isi = m.get(0).map(|x| x.as_str()).unwrap_or("");
            if p.lp.is_match(isi) {
                String::new()
            } else {
                isi.to_string()
            }
        })
        .into_owned();
    t = p.garis_miring.replace_all(&t, " - ").into_owned();
    t = p.pisah.replace_all(&t, " ").into_owned();
    t = p.tag.replace_all(&t, "").into_owned();
    t = p.lp_kata.replace_all(&t, "").into_owned();
    t = p.spasi_panjang.replace_all(&t, " ").into_owned();
    t = p.ekor.replace_all(&t, "").into_owned();
    t = p.kepala.replace_all(&t, "").into_owned();
    let t = trim_spasi(&t);

    if t.is_empty() {
        trim_spasi(&sumber).to_string()
    } else {
        t.to_string()
    }
}

// ---------------------------------------------------------------------------
// Base64 dan hex
// ---------------------------------------------------------------------------

/// Decoder base64 toleran: alfabet URL-safe diterima, karakter asing dilewati,
/// padding boleh kurang, dan parsing berhenti di `=` pertama.
fn base64_decode(s: &str) -> Vec<u8> {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for c in s.bytes() {
        if c == b'=' {
            break;
        }
        let c = match c {
            b'-' => b'+',
            b'_' => b'/',
            lain => lain,
        };
        let Some(idx) = A.iter().position(|x| *x == c) else {
            continue;
        };
        acc = (acc << 6) | idx as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    out
}

/// Decode heksa per pasangan digit; digit ganjil diabaikan.
fn dari_hex(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len() / 2);
    let mut i = 0;
    while i + 1 < b.len() {
        if let (Some(hi), Some(lo)) = ((b[i] as char).to_digit(16), (b[i + 1] as char).to_digit(16))
        {
            out.push((hi * 16 + lo) as u8);
        }
        i += 2;
    }
    out
}

// ---------------------------------------------------------------------------
// AES-128-CBC (dekripsi saja)
// ---------------------------------------------------------------------------

/// Perkalian Galois `GF(2^8)` dengan polinom reduksi `0x11B`.
fn gmul(a: u8, b: u8) -> u8 {
    let mut a = a;
    let mut b = b;
    let mut r = 0u8;
    while b != 0 {
        if b & 1 != 0 {
            r ^= a;
        }
        let bawa = a & 0x80;
        a <<= 1;
        if bawa != 0 {
            a ^= 0x1B;
        }
        b >>= 1;
    }
    r
}

/// Tabel S-box dan inversnya. Dihitung dari invers multiplikatif supaya tidak
/// ada tabel 256 angka yang bisa salah ketik; `test` membandingkannya dengan
/// dua titik tetap (S-box[0x53] = 0xED, S-box[0] = 0x63).
struct Kotak {
    sbox: [u8; 256],
    inv_sbox: [u8; 256],
}

fn kotak() -> &'static Kotak {
    static K: std::sync::OnceLock<Kotak> = std::sync::OnceLock::new();
    K.get_or_init(|| {
        let mut inv = [0u8; 256];
        for b in 1..=255u8 {
            for a in 1..=255u8 {
                if gmul(a, b) == 1 {
                    inv[usize::from(b)] = a;
                    break;
                }
            }
        }
        let mut sbox = [0u8; 256];
        for i in 0..256usize {
            let b = inv[i];
            sbox[i] = b
                ^ b.rotate_left(1)
                ^ b.rotate_left(2)
                ^ b.rotate_left(3)
                ^ b.rotate_left(4)
                ^ 0x63;
        }
        let mut inv_sbox = [0u8; 256];
        for i in 0..256usize {
            inv_sbox[usize::from(sbox[i])] = i as u8;
        }
        Kotak { sbox, inv_sbox }
    })
}

const RCON: [u8; 11] = [
    0x00, 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36,
];

/// Ekspansi kunci AES-128 — 11 kunci ronde, 16 byte masing-masing.
fn kunci_ronde(key: &[u8]) -> [u8; 176] {
    let k = kotak();
    let mut rk = [0u8; 176];
    rk[..16].copy_from_slice(&key[..16]);
    let mut i = 16;
    while i < 176 {
        let mut t = [rk[i - 4], rk[i - 3], rk[i - 2], rk[i - 1]];
        if i % 16 == 0 {
            t = [
                k.sbox[usize::from(t[1])] ^ RCON[i / 16],
                k.sbox[usize::from(t[2])],
                k.sbox[usize::from(t[3])],
                k.sbox[usize::from(t[0])],
            ];
        }
        rk[i] = rk[i - 16] ^ t[0];
        rk[i + 1] = rk[i - 15] ^ t[1];
        rk[i + 2] = rk[i - 14] ^ t[2];
        rk[i + 3] = rk[i - 13] ^ t[3];
        i += 4;
    }
    rk
}

fn xor16(a: &[u8; 16], b: &[u8]) -> [u8; 16] {
    let mut o = [0u8; 16];
    for i in 0..16 {
        o[i] = a[i] ^ b[i];
    }
    o
}

fn ke_blok16(src: &[u8]) -> [u8; 16] {
    let mut o = [0u8; 16];
    o.copy_from_slice(&src[..16]);
    o
}

/// Dekripsi satu blok 16 byte (inverse cipher, 10 ronde).
fn dekrip_blok(rk: &[u8; 176], blok: &[u8]) -> [u8; 16] {
    let k = kotak();
    let mut st = xor16(&ke_blok16(blok), &rk[160..176]);
    for r in (1..=9usize).rev() {
        // InvShiftRows: baris r digeser ke kanan r kolom.
        let mut geser = [0u8; 16];
        for c in 0..4usize {
            for baris in 0..4usize {
                geser[baris + 4 * c] = st[baris + 4 * ((c + 4 - baris) % 4)];
            }
        }
        // InvSubBytes.
        let mut sub = [0u8; 16];
        for i in 0..16 {
            sub[i] = k.inv_sbox[usize::from(geser[i])];
        }
        st = xor16(&sub, &rk[r * 16..r * 16 + 16]);
        // InvMixColumns.
        let mut campur = [0u8; 16];
        for c in 0..4usize {
            let p = 4 * c;
            let (a0, a1, a2, a3) = (st[p], st[p + 1], st[p + 2], st[p + 3]);
            campur[p] = gmul(0x0E, a0) ^ gmul(0x0B, a1) ^ gmul(0x0D, a2) ^ gmul(0x09, a3);
            campur[p + 1] = gmul(0x09, a0) ^ gmul(0x0E, a1) ^ gmul(0x0B, a2) ^ gmul(0x0D, a3);
            campur[p + 2] = gmul(0x0D, a0) ^ gmul(0x09, a1) ^ gmul(0x0E, a2) ^ gmul(0x0B, a3);
            campur[p + 3] = gmul(0x0B, a0) ^ gmul(0x0D, a1) ^ gmul(0x09, a2) ^ gmul(0x0E, a3);
        }
        st = campur;
    }
    // Ronde terakhir tanpa InvMixColumns.
    let mut geser = [0u8; 16];
    for c in 0..4usize {
        for baris in 0..4usize {
            geser[baris + 4 * c] = st[baris + 4 * ((c + 4 - baris) % 4)];
        }
    }
    let mut sub = [0u8; 16];
    for i in 0..16 {
        sub[i] = k.inv_sbox[usize::from(geser[i])];
    }
    xor16(&sub, &rk[..16])
}

/// Dekripsi AES-128-CBC dengan pemotongan padding PKCS#7. Dipakai lintas
/// modul oleh `playytmp3.rs`.
pub(crate) fn aes128_cbc_dekrip(key: &[u8], iv: &[u8], ct: &[u8]) -> Result<Vec<u8>, HttpError> {
    if iv.len() != 16 {
        return Err(HttpError {
            message: "IV AES harus 16 byte".to_string(),
        });
    }
    if ct.is_empty() || !ct.len().is_multiple_of(16) {
        return Err(HttpError {
            message: "panjang ciphertext AES bukan kelipatan 16".to_string(),
        });
    }
    let rk = kunci_ronde(key);
    let mut sebelum = ke_blok16(iv);
    let mut out: Vec<u8> = Vec::with_capacity(ct.len());
    for blok in ct.chunks(16) {
        let b = ke_blok16(blok);
        let d = dekrip_blok(&rk, &b);
        let mut p = [0u8; 16];
        for i in 0..16 {
            p[i] = d[i] ^ sebelum[i];
        }
        out.extend_from_slice(&p);
        sebelum = b;
    }
    // PKCS#7: byte terakhir harus 1..=16 dan seluruh padding bernilai sama.
    let n = usize::from(*out.last().unwrap_or(&0));
    if n == 0
        || n > 16
        || n > out.len()
        || out[out.len() - n..].iter().any(|b| usize::from(*b) != n)
    {
        return Err(HttpError {
            message: "padding PKCS#7 tidak valid".to_string(),
        });
    }
    out.truncate(out.len() - n);
    Ok(out)
}

/// Decode payload base64, dekripsi AES-128-CBC, lalu parse JSON.
fn dekrip(enc: &Value) -> Result<Value, HttpError> {
    let Value::String(s) = enc else {
        return Err(HttpError {
            message: "data SaveTube bukan string base64".to_string(),
        });
    };
    let data = base64_decode(s);
    let batas = data.len().min(16);
    let polos = aes128_cbc_dekrip(&dari_hex(KY), &data[..batas], &data[batas..])?;
    serde_json::from_slice::<Value>(&polos).map_err(|e| HttpError {
        message: format!("JSON tidak valid dari SaveTube: {e}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpMethod, HttpResponse};
    use std::sync::{Arc, Mutex};

    /// Stub HTTP yang mencatat permintaan dan membalas berurutan.
    #[derive(Debug)]
    struct StubHttp {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: Mutex<Vec<(u16, String)>>,
        hitung: Mutex<usize>,
        gagal: Option<String>,
    }

    impl StubHttp {
        fn baru(balasan: Vec<(u16, String)>) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: Mutex::new(balasan),
                hitung: Mutex::new(0),
                gagal: None,
            }
        }

        fn gagal_selalu(pesan: &str) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: Mutex::new(Vec::new()),
                hitung: Mutex::new(0),
                gagal: Some(pesan.to_string()),
            }
        }

        fn balasan_berikut(&self) -> HttpResponse {
            let mut h = self.hitung.lock().unwrap();
            let b = self.balasan.lock().unwrap();
            let (status, body) = if b.is_empty() {
                (200, "{}".to_string())
            } else {
                b[(*h).min(b.len() - 1)].clone()
            };
            *h += 1;
            HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            }
        }
    }

    impl HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<HttpResponse, HttpError> {
            let req = HttpCall::get(_url);
            self.permintaan.lock().unwrap().push(req);
            match &self.gagal {
                Some(p) => Err(HttpError { message: p.clone() }),
                None => Ok(self.balasan_berikut()),
            }
        }
        fn post_json(&self, _url: &str, _body: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_form(&self, _url: &str, _form: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _p: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("tidak multipart")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            match &self.gagal {
                Some(p) => Err(HttpError { message: p.clone() }),
                None => Ok(self.balasan_berikut()),
            }
        }
    }

    fn cari_header(p: &HttpCall, nama: &str) -> Option<String> {
        p.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.clone())
    }

    /// Payload SaveTube terenkripsi AES-128-CBC untuk fixture test.
    const INFO_B64: &str = "ABEiM0RVZneImaq7zN3u/33XuKRoAeUtQx6uzFXIvimKBQ7KIM8Bg8jvJsoHEK8ZpSDihPcQdy6w4i783IM+BfN/BfIMUDA4h4niWJKLPMCJiGNA45WwXLrtvdxt6iVZhu2nbuWtKkIlg6pXvBHyLA==";

    #[test]
    fn aes128_cbc_sama_dengan_vektor_standar() {
        let k = kotak();
        assert_eq!(k.sbox[0], 0x63);
        assert_eq!(k.sbox[0x53], 0xED);
        assert_eq!(k.inv_sbox[0xED], 0x53);

        // FIPS-197 C.1 (AES-128): dekripsi satu blok tanpa padding.
        let rk = kunci_ronde(&dari_hex("000102030405060708090a0b0c0d0e0f"));
        let p = dekrip_blok(&rk, &dari_hex("69c4e0d86a7b0430d8cdb78070b4c55a"));
        let hex: String = p.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "00112233445566778899aabbccddeeff");

        // Ciphertext blok 1 SP 800-38A F.2.1 didekripsi tanpa XOR IV.
        let rk = kunci_ronde(&dari_hex("2b7e151628aed2a6abf7158809cf4f3c"));
        let d = dekrip_blok(&rk, &dari_hex("7649abac8119b246cee98e9b12e9197d"));
        let hex: String = d.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "6bc0bce12a459991e134741a7f9e1925");

        // Jalur CBC + PKCS#7 penuh, dua blok.
        let polos = aes128_cbc_dekrip(
            &dari_hex("2b7e151628aed2a6abf7158809cf4f3c"),
            &dari_hex("000102030405060708090a0b0c0d0e0f"),
            &dari_hex("7649abac8119b246cee98e9b12e9197d2e013f890472d82217b17f45f6e7f539"),
        )
        .unwrap();
        assert_eq!(polos, dari_hex("6bc1bee22e409f96e93d7e117393172aae2d8a57"));
        assert_eq!(
            aes128_cbc_dekrip(
                &dari_hex("2b7e151628aed2a6abf7158809cf4f3c"),
                &dari_hex("000102030405060708090a0b0c0d0e0f"),
                &dari_hex("deadbeef"),
            )
            .unwrap_err()
            .message,
            "panjang ciphertext AES bukan kelipatan 16"
        );

        // Validasi panjang blok dan IV.
        assert_eq!(
            aes128_cbc_dekrip(&dari_hex(KY), &[0u8; 16], &[0u8; 20])
                .unwrap_err()
                .message,
            "panjang ciphertext AES bukan kelipatan 16"
        );
        assert_eq!(
            aes128_cbc_dekrip(&dari_hex(KY), &[0u8; 8], &[0u8; 16])
                .unwrap_err()
                .message,
            "IV AES harus 16 byte"
        );
    }

    #[test]
    fn dekrip_membaca_payload_savetube() {
        let data = base64_decode(INFO_B64);
        // 16 byte IV + 96 byte ciphertext (6 blok) + padding PKCS#7.
        assert_eq!(data.len(), 112);
        assert_eq!(data.len() - 16, 6 * 16);
        let info = dekrip(&Value::String(INFO_B64.to_string())).unwrap();
        assert_eq!(info["key"], "K3Y9x");
        assert_eq!(info["title"], "Lagu Uji ‹Official Video› [HD]");
        assert_eq!(info["duration"], 213);
        assert_eq!(
            dekrip(&Value::Null).unwrap_err().message,
            "data SaveTube bukan string base64"
        );
    }

    #[test]
    fn base64_decode_toleran_terhadap_variasi() {
        assert_eq!(base64_decode("YWJj"), b"abc");
        assert_eq!(base64_decode("YWJj="), b"abc");
        assert_eq!(base64_decode("YWJ"), b"ab");
        assert_eq!(base64_decode("YW"), b"a");
        assert_eq!(base64_decode("Y"), b"");
        assert_eq!(base64_decode("YWJj\nZGVm"), b"abcdef");
        assert_eq!(base64_decode("YW-j_jg=="), [0x61, 0x6F, 0xA3, 0xFE, 0x38]);
        assert_eq!(base64_decode("YW!@#j"), [0x61, 0x68]);
        assert_eq!(base64_decode("===="), b"");
        assert_eq!(base64_decode(""), b"");
    }

    #[test]
    fn clean_title_membuang_simbol_dan_kata_kunci() {
        assert_eq!(clean_title("Lagu Uji ‹Official Video› [HD]"), "Lagu Uji ‹›");
        assert_eq!(
            clean_title("  -  Artist   -   Title (Official Music Video) [4K] -  "),
            "Artist - Title"
        );
        assert_eq!(
            clean_title("SONG//NAME :: LIVE @GORENG  #tag"),
            "SONG - NAME"
        );
        assert_eq!(clean_title("Dj - Judul (Lyrics)"), "Dj - Judul");
        assert_eq!(clean_title("Halo Dunia"), "Halo Dunia");
        assert_eq!(clean_title("M/V - Judul (Audio)"), "Judul");
        assert_eq!(clean_title("Judul | Outro"), "Judul Outro");
        assert_eq!(clean_title("\u{1F600} Emoji Lagu"), "Emoji Lagu");
        assert_eq!(clean_title("   "), "");
        assert_eq!(clean_title(""), "");
    }

    #[test]
    fn alur_savetube_mengirim_permintaan_yang_benar() {
        let http = StubHttp::baru(vec![
            (200, r#"{"cdn":"cdn.savetube.vip"}"#.to_string()),
            (200, format!(r#"{{"data":"{INFO_B64}"}}"#)),
            (
                200,
                r#"{"data":{"downloadUrl":"https://cdn.savetube.vip/file.mp4"}}"#.to_string(),
            ),
        ]);
        let hasil = get_youtube_direct_url(
            &http,
            "https://www.youtube.com/watch?v=abcdefghijk",
            Some("360"),
        )
        .unwrap();
        assert_eq!(hasil["title"], "Lagu Uji ‹›");
        assert_eq!(hasil["rawTitle"], "Lagu Uji ‹Official Video› [HD]");
        assert_eq!(
            hasil["thumb"],
            "https://i.ytimg.com/vi/abcdefghijk/hqdefault.jpg"
        );
        assert_eq!(hasil["duration"], 213);
        assert_eq!(hasil["format"], "360");
        assert_eq!(hasil["url"], "https://cdn.savetube.vip/file.mp4");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].url, "https://media.savetube.vip/api/random-cdn");
        assert_eq!(p[1].url, "https://cdn.savetube.vip/v2/info");
        assert_eq!(p[1].method, HttpMethod::Post);
        assert_eq!(
            p[1].body.as_ref().unwrap().bytes(),
            br#"{"url":"https://www.youtube.com/watch?v=abcdefghijk"}"#
        );
        assert_eq!(
            cari_header(&p[1], "user-agent").as_deref(),
            Some(UA_SAVETUBE)
        );

        assert_eq!(cari_header(&p[1], "referer"), None);
        assert_eq!(p[2].url, "https://cdn.savetube.vip/download");
        assert_eq!(
            p[2].body.as_ref().unwrap().bytes(),
            br#"{"downloadType":"video","quality":"360","key":"K3Y9x"}"#
        );
    }

    #[test]
    fn format_mp3_memetakan_download_type_audio_dan_kualitas_128() {
        let http = StubHttp::baru(vec![
            (200, r#"{"cdn":"c"}"#.to_string()),
            (200, format!(r#"{{"data":"{INFO_B64}"}}"#)),
            (
                200,
                r#"{"data":{"downloadUrl":"https://cdn.savetube.vip/a.m4a"}}"#.to_string(),
            ),
        ]);
        let hasil =
            get_youtube_direct_url(&http, "https://youtu.be/abcdefghijk", Some("mp3")).unwrap();
        assert_eq!(hasil["format"], "mp3");
        let p = http.permintaan.lock().unwrap();
        assert_eq!(
            p[2].body.as_ref().unwrap().bytes(),
            br#"{"downloadType":"audio","quality":"128","key":"K3Y9x"}"#
        );
    }

    #[test]
    fn id_kosong_memberi_pesan_yang_pasti_tanpa_jaringan() {
        // Cek ID ada di depan loop percobaan, jadi `get_youtube_direct_url`
        // gagal untuk kelima format tanpa satu pun permintaan atau jeda.
        let http = StubHttp::baru(vec![]);
        let err = get_youtube_direct_url(&http, "https://vimeo.com/1", Some("360")).unwrap_err();
        assert_eq!(err.message, "ID tidak bisa diambil dari URL");
        assert!(http.permintaan.lock().unwrap().is_empty());
    }

    #[test]
    fn format_tidak_valid_memberi_pesan_yang_pasti() {
        let http = StubHttp::baru(vec![]);
        let err = savetube_download(&http, "https://youtu.be/abcdefghijk", "mp4").unwrap_err();
        assert_eq!(
            err.message,
            "Format tidak valid. Pilihan: 144, 240, 360, 480, 720, 1080, mp3"
        );
        assert!(http.permintaan.lock().unwrap().is_empty());
    }

    #[test]
    fn semua_percobaan_gagal_membungkus_pesan_save_tube() {
        // `downloadUrl` tidak ada membuat empat percobaan gagal.
        let info = format!(r#"{{"data":"{INFO_B64}"}}"#);
        let mut balasan = Vec::new();
        for _ in 0..4 {
            balasan.push((200, r#"{"cdn":"c"}"#.to_string()));
            balasan.push((200, info.clone()));
            balasan.push((200, r#"{"data":{}}"#.to_string()));
        }
        let http = StubHttp::baru(balasan);
        let err = savetube_download(&http, "https://youtu.be/abcdefghijk", "720").unwrap_err();
        assert_eq!(err.message, "SaveTube gagal: downloadUrl tidak ditemukan");
        // Empat percobaan, tiga permintaan tiap percobaan.
        assert_eq!(http.permintaan.lock().unwrap().len(), 4 * 3);
    }

    #[test]
    fn kegagalan_transport_dibungkus_pesan_savetube() {
        let http = StubHttp::gagal_selalu("HTTP 403");
        let err = savetube_download(&http, "https://youtu.be/abcdefghijk", "480").unwrap_err();
        assert_eq!(err.message, "SaveTube gagal: HTTP 403");
    }

    #[test]
    fn search_youtube_mengembalikan_url_dan_mencari_video_renderer() {
        let http = StubHttp::baru(vec![(
            200,
            r#"{"contents":{"tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[
                 {"itemSectionRenderer":{"contents":[
                   {"videoRenderer":{"videoId":"aaaaaaaaaaa","title":{"runs":[{"text":"x"}]}}},
                   {"videoRenderer":{"videoId":""}}
                 ]}}
               ]}}}}]}}"#
                .to_string(),
        )]);
        let hasil = search_youtube(&http, "lagu uji").unwrap();
        assert_eq!(hasil, "https://www.youtube.com/watch?v=aaaaaaaaaaa");
        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].method, HttpMethod::Post);
        assert_eq!(
            p[0].url,
            "https://www.youtube.com/youtubei/v1/search?key=AIzaSyAO_FJ2SlqU8Q4STEHLGCilw_Y9_11qcW8"
        );
        assert_eq!(
            cari_header(&p[0], "x-youtube-client-name").as_deref(),
            Some("1")
        );
        assert_eq!(
            cari_header(&p[0], "x-youtube-client-version").as_deref(),
            Some("2.20240101.00.00")
        );
        let badan = String::from_utf8(p[0].body.as_ref().unwrap().bytes().to_vec()).unwrap();
        assert!(badan.contains(r#""query":"lagu uji""#), "{badan}");
        assert!(badan.contains(r#""clientName":"WEB""#), "{badan}");

        // Query yang sudah URL YouTube dikembalikan apa adanya, tanpa jaringan.
        let http = StubHttp::baru(vec![]);
        assert_eq!(
            search_youtube(&http, "https://youtu.be/abcdefghijk").unwrap(),
            "https://youtu.be/abcdefghijk"
        );
        assert!(http.permintaan.lock().unwrap().is_empty());
    }

    #[test]
    fn search_youtube_status_gagal_dan_tanpa_hasil() {
        let http = StubHttp::baru(vec![(503, r#"{"error":"busy"}"#.to_string())]);
        assert_eq!(
            search_youtube(&http, "apa saja").unwrap_err().message,
            "Pencarian gagal HTTP 503"
        );

        let http = StubHttp::baru(vec![(200, r#"{"contents":{"tabs":[]}}"#.to_string())]);
        assert_eq!(
            search_youtube(&http, "apa saja").unwrap_err().message,
            "video tidak ditemukan"
        );
    }

    #[test]
    fn to_buffer_mengembalikan_byte_mentah_dan_mengulang_saat_gagal() {
        let http = StubHttp::baru(vec![(200, "abc".to_string())]);
        assert_eq!(to_buffer(&http, "https://x/y", 3).unwrap(), b"abc");
        assert_eq!(http.permintaan.lock().unwrap().len(), 1);

        let http = StubHttp::gagal_selalu("HTTP 500");
        assert_eq!(
            to_buffer(&http, "https://x/y", 2).unwrap_err().message,
            "HTTP 500"
        );
        assert_eq!(http.permintaan.lock().unwrap().len(), 2);
    }
}
