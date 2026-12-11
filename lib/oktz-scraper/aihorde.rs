//! AI Horde (`aihorde.net`) image generation API.

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use oktz_plugin_api::{HttpCall, HttpError, HttpGet, HttpResponse};
use serde_json::{Value, json};

pub const API: &str = "https://aihorde.net/api/v2";
/// Format resmi AI Horde: `nama:versi:kontak`.
pub const KLIEN_AGEN: &str = "oktz-rs:0.1:https://oktzz.xyz";
pub const KUNCI_ANONIM: &str = "0000000000";

/// Profil ukuran & langkah untuk menjaga permintaan tetap dalam batas kudos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProfilGambar {
    batas_sisi: u32,
    steps: u32,
    shared: bool,
}

/// Mode 0-kudos (<= 512x512, <= 50 steps, shared=true) untuk kunci anonim atau
/// akun baru tanpa saldo kudos.
const PROFIL_HEMAT: ProfilGambar = ProfilGambar {
    batas_sisi: 512,
    steps: 25,
    shared: true,
};

/// Mode standar untuk kunci pribadi dengan saldo kudos.
const PROFIL_STANDAR: ProfilGambar = ProfilGambar {
    batas_sisi: 1024,
    steps: 30,
    shared: false,
};

/// Pacing global antar submit `/generate/async` agar request paralel dari
/// banyak user WhatsApp tidak menabrak batas burst (`x-ratelimit-limit: 2`).
static JADWAL_KIRIM: Mutex<Option<Instant>> = Mutex::new(None);
const JEDA_ANTAR_KIRIM_MS: u64 = 1_100;

fn galat(pesan: impl Into<String>) -> HttpError {
    HttpError {
        message: pesan.into(),
    }
}

/// Kunci API dari `OKTZ_HORDE_KEY`, atau kunci anonim.
pub fn kunci_api() -> String {
    std::env::var("OKTZ_HORDE_KEY")
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| KUNCI_ANONIM.to_string())
}

/// Model dari `OKTZ_HORDE_MODEL`; `None` = biar Horde memilih.
pub fn model() -> Option<String> {
    std::env::var("OKTZ_HORDE_MODEL")
        .ok()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
}

fn adalah_anonim(kunci: &str) -> bool {
    kunci.trim().is_empty() || kunci.trim() == KUNCI_ANONIM
}

/// Tunggu giliran submit berikutnya supaya request paralel tidak bentrok burst.
fn tunggu_giliran_kirim() {
    let tunggu = {
        let mut slot = JADWAL_KIRIM.lock().unwrap_or_else(|e| e.into_inner());
        let sekarang = Instant::now();
        let jadwal = match *slot {
            Some(hingga) if hingga > sekarang => hingga,
            _ => sekarang,
        };
        *slot = Some(jadwal + Duration::from_millis(JEDA_ANTAR_KIRIM_MS));
        jadwal.saturating_duration_since(sekarang)
    };
    if !tunggu.is_zero() {
        std::thread::sleep(tunggu);
    }
}

/// Geser jadwal submit global saat server memberi sinyal 429 / `Retry-After`.
fn catat_jeda_global(ms: u64) {
    if ms == 0 {
        return;
    }
    let mut slot = JADWAL_KIRIM.lock().unwrap_or_else(|e| e.into_inner());
    let target = Instant::now() + Duration::from_millis(ms);
    if slot.is_none_or(|hingga| target > hingga) {
        *slot = Some(target);
    }
}

/// `Buffer.from(...).toString("base64")` — abjad standar dengan padding `=`.
fn base64_encode(data: &[u8]) -> String {
    const TABEL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for blok in data.chunks(3) {
        let ambil = |i: usize| u32::from(blok.get(i).copied().unwrap_or(0));
        let n = (ambil(0) << 16) | (ambil(1) << 8) | ambil(2);
        let jumlah = match blok.len() {
            3 => 4,
            2 => 3,
            _ => 2,
        };
        for i in 0..4 {
            if i < jumlah {
                out.push(TABEL[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `Buffer.from(s, "base64").toString()` — abaikan karakter luar abjad,
/// terima base64url tanpa padding.
fn base64_deskep(s: &str) -> Vec<u8> {
    let mut nilai = 0u32;
    let mut bit = 0u32;
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        } as u32;
        nilai = (nilai << 6) | v;
        bit += 6;
        if bit >= 8 {
            bit -= 8;
            out.push(((nilai >> bit) & 0xFF) as u8);
            nilai &= (1u32 << bit) - 1;
        }
    }
    out
}

/// Sisi gambar dibatasi `batas_sisi` dan dibulatkan ke kelipatan 64 (minimal 64)
/// — ukuran yang diterima worker Stable Diffusion.
fn ukuran_dari_batas(lebar: u32, tinggi: u32, batas_sisi: u32) -> (u32, u32) {
    let batas = batas_sisi.max(64);
    let terbesar = lebar.max(tinggi).max(1);
    let skala = (f64::from(batas) / f64::from(terbesar)).min(1.0);
    let bulat = |n: u32| {
        let diskala = (f64::from(n) * skala).round() as u32;
        (((diskala + 32) / 64) * 64).clamp(64, batas)
    };
    (bulat(lebar), bulat(tinggi))
}

#[cfg(test)]
fn ukuran_dari(lebar: u32, tinggi: u32) -> (u32, u32) {
    ukuran_dari_batas(lebar, tinggi, PROFIL_STANDAR.batas_sisi)
}

fn ukuran_dengan_batas(gambar: &[u8], batas_sisi: u32) -> Result<(u32, u32), HttpError> {
    let (lebar, tinggi) =
        oktz_plugin_api::gambar::dimensi(gambar).map_err(|e| galat(format!("gambar: {e}")))?;
    Ok(ukuran_dari_batas(lebar, tinggi, batas_sisi))
}

#[cfg(test)]
fn ukuran(gambar: &[u8]) -> Result<(u32, u32), HttpError> {
    ukuran_dengan_batas(gambar, PROFIL_STANDAR.batas_sisi)
}

fn payload_dengan_profil(
    gambar_b64: &str,
    prompt: &str,
    lebar: u32,
    tinggi: u32,
    profil: ProfilGambar,
) -> Value {
    json!({
        "prompt": prompt,
        "params": {
            "width": lebar,
            "height": tinggi,
            "steps": profil.steps,
            "denoising_strength": 0.65,
            "cfg_scale": 6.5,
            "sampler_name": "k_euler_a",
            "n": 1,
        },
        "source_image": gambar_b64,
        "source_processing": "img2img",
        "nsfw": true,
        "censor_nsfw": false,
        "slow_workers": true,
        "shared": profil.shared,
        "r2": true,
        "models": model().into_iter().collect::<Vec<_>>(),
    })
}

#[cfg(test)]
fn payload(gambar_b64: &str, prompt: &str, lebar: u32, tinggi: u32) -> Value {
    payload_dengan_profil(gambar_b64, prompt, lebar, tinggi, PROFIL_STANDAR)
}

/// UA browser: `ureq` bawaan mudah ditolak Cloudflare di depan aihorde.net.
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// Percobaan ulang setelah 429 / 502-504.
const BATAS_429: u32 = 5;
/// Saat pool anonim global penuh (`TooManyPrompts` + "anonymous"), jangan
/// membuang puluhan detik untuk retry yang hampir pasti gagal.
const BATAS_429_ANONIM: u32 = 2;
const JEDA_429_MS: u64 = 2_000;
const MAKS_JEDA_429_MS: u64 = 15_000;

struct DetailError {
    pesan: String,
    rc: Option<String>,
    pesan_mentah: String,
}

fn urai_error(res: &HttpResponse) -> DetailError {
    let nilai = serde_json::from_slice::<Value>(res.body.bytes()).ok();
    let pesan_mentah = nilai
        .as_ref()
        .and_then(|v| v.get("message").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("HTTP {}", res.status));
    let rc = nilai
        .as_ref()
        .and_then(|v| v.get("rc").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let pesan = match rc.as_deref() {
        Some(kode) => format!("AI Horde: {pesan_mentah} ({kode})"),
        None => format!("AI Horde: {pesan_mentah}"),
    };
    DetailError {
        pesan,
        rc,
        pesan_mentah,
    }
}

fn adalah_pool_anonim_penuh(detail: &DetailError) -> bool {
    detail.rc.as_deref() == Some("TooManyPrompts")
        && detail
            .pesan_mentah
            .to_ascii_lowercase()
            .contains("anonymous")
}

fn adalah_kudos_upfront(status: u16, detail: &DetailError) -> bool {
    status == 403 && detail.rc.as_deref() == Some("KudosUpfront")
}

fn status_sementara(status: u16) -> bool {
    matches!(status, 429 | 502 | 503 | 504)
}

fn epoch_sekarang() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cari_header<'a>(res: &'a HttpResponse, nama: &str) -> Option<&'a str> {
    res.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(nama))
        .map(|(_, v)| v.trim())
}

/// Hitung jeda retry dari `Retry-After` atau `X-RateLimit-Reset`, lalu ambil
/// nilai maksimum terhadap exponential backoff `bawaan` agar `Retry-After: 1`
/// tidak meruntuhkan backoff menjadi 1 detik terus-menerus.
fn jeda_429_pada(res: &HttpResponse, bawaan: u64, sekarang_epoch: u64) -> u64 {
    let dari_retry_after = cari_header(res, "retry-after")
        .and_then(|v| v.parse::<u64>().ok())
        .map(|detik| detik.saturating_mul(1_000));

    let dari_reset = if cari_header(res, "x-ratelimit-remaining") == Some("0") {
        cari_header(res, "x-ratelimit-reset")
            .and_then(|v| v.parse::<u64>().ok())
            .map(|reset| {
                reset
                    .saturating_sub(sekarang_epoch)
                    .max(1)
                    .saturating_mul(1_000)
            })
    } else {
        None
    };

    let dari_header = dari_retry_after.unwrap_or(0).max(dari_reset.unwrap_or(0));
    bawaan.max(dari_header).min(MAKS_JEDA_429_MS)
}

fn jeda_429(res: &HttpResponse, bawaan: u64) -> u64 {
    jeda_429_pada(res, bawaan, epoch_sekarang())
}

enum HasilKirim {
    Ok(Value),
    KudosUpfront(String),
}

/// Kirim dengan `.terima_semua_status()`, UA browser, dan `Client-Agent`;
/// ulangi 429 / 502-504 dengan exponential backoff + `Retry-After`.
fn kirim_rinci(
    http: &dyn HttpGet,
    req: HttpCall,
    tidur: &dyn Fn(u64),
    anonim: bool,
    catat_global: bool,
) -> Result<HasilKirim, HttpError> {
    let req = req
        .terima_semua_status()
        .header("user-agent", UA)
        .header("Client-Agent", KLIEN_AGEN);
    let mut jeda = JEDA_429_MS;
    for percobaan in 1..=BATAS_429 {
        let res = http.call(&req)?;
        if res.status < 400 {
            return Ok(HasilKirim::Ok(res.json().unwrap_or(Value::Null)));
        }
        let detail = urai_error(&res);
        if adalah_kudos_upfront(res.status, &detail) {
            return Ok(HasilKirim::KudosUpfront(detail.pesan));
        }
        let pool_anonim = anonim && res.status == 429 && adalah_pool_anonim_penuh(&detail);
        let batas = if pool_anonim {
            BATAS_429_ANONIM
        } else {
            BATAS_429
        };
        if !status_sementara(res.status) || percobaan >= batas {
            if pool_anonim {
                return Err(galat(format!(
                    "{} — pasang OKTZ_HORDE_KEY gratis dari https://aihorde.net/register",
                    detail.pesan
                )));
            }
            return Err(galat(detail.pesan));
        }
        let tunggu = jeda_429(&res, jeda);
        if catat_global && res.status == 429 {
            catat_jeda_global(tunggu);
        }
        tidur(tunggu);
        jeda = jeda.saturating_mul(2).min(MAKS_JEDA_429_MS);
    }
    Err(galat("AI Horde: terlalu banyak permintaan"))
}

fn kirim(
    http: &dyn HttpGet,
    req: HttpCall,
    tidur: &dyn Fn(u64),
    anonim: bool,
    catat_global: bool,
) -> Result<Value, HttpError> {
    match kirim_rinci(http, req, tidur, anonim, catat_global)? {
        HasilKirim::Ok(v) => Ok(v),
        HasilKirim::KudosUpfront(pesan) => Err(galat(pesan)),
    }
}

/// Poll adaptif 3–6 detik, maksimal 40 poll (≈2–4 menit tergantung antrean).
const JEDA_POLL_MIN_MS: u64 = 3_000;
const JEDA_POLL_SEDANG_MS: u64 = 5_000;
const JEDA_POLL_MAKS_MS: u64 = 6_000;
const BATAS_POLL: u32 = 40;

fn jeda_poll(cek: &Value) -> u64 {
    match cek.get("wait_time").and_then(Value::as_u64) {
        Some(t) if t >= 30 => JEDA_POLL_MAKS_MS,
        Some(t) if t >= 15 => JEDA_POLL_SEDANG_MS,
        _ => JEDA_POLL_MIN_MS,
    }
}

/// Edit `gambar` dengan `prompt` lewat AI Horde img2img.
pub fn img2img(http: &dyn HttpGet, gambar: &[u8], prompt: &str) -> Result<Vec<u8>, HttpError> {
    tunggu_giliran_kirim();
    let kunci = kunci_api();
    let tidur = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
    img2img_dengan_kunci(http, gambar, prompt, &kunci, &tidur, BATAS_POLL, true)
}

fn unduh_atau_deskep(http: &dyn HttpGet, img: &str) -> Result<Vec<u8>, HttpError> {
    let img = img.trim();
    if img.is_empty() {
        return Err(galat("AI Horde: hasil gambar kosong"));
    }
    let hasil = if img.starts_with("https://") || img.starts_with("http://") {
        let res = http.call(
            &HttpCall::get(img)
                .terima_semua_status()
                .header("user-agent", UA),
        )?;
        if res.status >= 400 {
            return Err(galat(format!(
                "AI Horde: gagal unduh hasil R2 (HTTP {})",
                res.status
            )));
        }
        res.body.bytes().to_vec()
    } else {
        base64_deskep(img)
    };
    if hasil.is_empty() {
        return Err(galat("AI Horde: hasil gambar kosong"));
    }
    oktz_plugin_api::gambar::dimensi(&hasil)
        .map_err(|e| galat(format!("AI Horde: hasil bukan gambar: {e}")))?;
    Ok(hasil)
}

fn ambil_hasil(
    http: &dyn HttpGet,
    id: &str,
    tidur: &dyn Fn(u64),
    batas: u32,
    anonim: bool,
    catat_global: bool,
) -> Result<Vec<u8>, HttpError> {
    let mut selesai = false;
    for i in 0..batas {
        let cek = kirim(
            http,
            HttpCall::get(format!("{API}/generate/check/{id}")),
            tidur,
            anonim,
            catat_global,
        )?;
        if cek.get("faulted").and_then(Value::as_bool) == Some(true) {
            return Err(galat("AI Horde: generasi gagal"));
        }
        if cek.get("is_possible").and_then(Value::as_bool) == Some(false) {
            return Err(galat("AI Horde: tidak ada worker yang cocok"));
        }
        if cek.get("done").and_then(Value::as_bool) == Some(true) {
            selesai = true;
            break;
        }
        if i + 1 < batas {
            tidur(jeda_poll(&cek));
        }
    }
    if !selesai {
        return Err(galat("AI Horde: waktu habis"));
    }

    let status = kirim(
        http,
        HttpCall::get(format!("{API}/generate/status/{id}")),
        tidur,
        anonim,
        catat_global,
    )?;
    if status.get("faulted").and_then(Value::as_bool) == Some(true) {
        return Err(galat("AI Horde: generasi gagal"));
    }
    let img = status
        .pointer("/generations/0/img")
        .and_then(Value::as_str)
        .unwrap_or("");
    unduh_atau_deskep(http, img)
}

fn siapkan_payload(gambar: &[u8], prompt: &str, profil: ProfilGambar) -> Result<Value, HttpError> {
    let (lebar, tinggi) = ukuran_dengan_batas(gambar, profil.batas_sisi)?;
    let webp = oktz_plugin_api::gambar::sharp(gambar)
        .and_then(|g| g.ubah_ukuran(lebar, tinggi).ke_webp(90))
        .map_err(|e| galat(format!("gambar: {e}")))?;
    Ok(payload_dengan_profil(
        &base64_encode(&webp),
        prompt,
        lebar,
        tinggi,
        profil,
    ))
}

fn kirim_job(
    http: &dyn HttpGet,
    gambar: &[u8],
    prompt: &str,
    kunci: &str,
    tidur: &dyn Fn(u64),
    catat_global: bool,
) -> Result<Value, HttpError> {
    let anonim = adalah_anonim(kunci);
    let profil_awal = if anonim { PROFIL_HEMAT } else { PROFIL_STANDAR };
    let badan = siapkan_payload(gambar, prompt, profil_awal)?;
    match kirim_rinci(
        http,
        HttpCall::post(format!("{API}/generate/async"))
            .header("apikey", kunci)
            .json(&badan),
        tidur,
        anonim,
        catat_global,
    )? {
        HasilKirim::Ok(v) => Ok(v),
        HasilKirim::KudosUpfront(pesan) => {
            if profil_awal == PROFIL_HEMAT {
                return Err(galat(pesan));
            }
            // Akun pribadi baru dengan 0 kudos: turunkan otomatis ke profil
            // gratis (<=512px, 25 steps, shared=true) lalu coba sekali lagi.
            let badan_hemat = siapkan_payload(gambar, prompt, PROFIL_HEMAT)?;
            kirim(
                http,
                HttpCall::post(format!("{API}/generate/async"))
                    .header("apikey", kunci)
                    .json(&badan_hemat),
                tidur,
                anonim,
                catat_global,
            )
        }
    }
}

fn img2img_dengan_kunci(
    http: &dyn HttpGet,
    gambar: &[u8],
    prompt: &str,
    kunci: &str,
    tidur: &dyn Fn(u64),
    batas: u32,
    catat_global: bool,
) -> Result<Vec<u8>, HttpError> {
    let anonim = adalah_anonim(kunci);
    let res = kirim_job(http, gambar, prompt, kunci, tidur, catat_global)?;
    let id = res
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| galat("AI Horde: id permintaan kosong"))?
        .to_string();

    // Job yang sudah masuk antrean harus dibatalkan pada SEMUA jalur error,
    // bukan hanya saat waktu habis: kalau tidak, slot antrean + kudos hangus.
    let hasil = ambil_hasil(http, &id, tidur, batas, anonim, catat_global);
    if hasil.is_err() {
        let _ = http.call(
            &HttpCall::new(
                oktz_plugin_api::HttpMethod::Delete,
                format!("{API}/generate/status/{id}"),
            )
            .terima_semua_status()
            .header("apikey", kunci)
            .header("Client-Agent", KLIEN_AGEN)
            .header("user-agent", UA),
        );
    }
    hasil
}

#[cfg(test)]
fn img2img_dengan(
    http: &dyn HttpGet,
    gambar: &[u8],
    prompt: &str,
    tidur: &dyn Fn(u64),
    batas: u32,
) -> Result<Vec<u8>, HttpError> {
    img2img_dengan_kunci(
        http,
        gambar,
        prompt,
        "kunci-pribadi-uji",
        tidur,
        batas,
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpCall, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    /// PNG 1×1 merah valid.
    fn gambar_uji() -> Vec<u8> {
        vec![
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92,
            0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ]
    }

    #[test]
    fn base64_bolak_balik() {
        assert_eq!(base64_encode(b"GAMBAR"), "R0FNQkFS");
        assert_eq!(base64_encode(b"G"), "Rw==");
        assert_eq!(base64_deskep("Rw"), b"G");
        assert_eq!(base64_deskep(&base64_encode(b"GAMBAR")), b"GAMBAR");
    }

    #[test]
    fn ukuran_dibatasi_1024_kelipatan_64() {
        assert_eq!(ukuran_dari(500, 300), (512, 320));
        assert_eq!(ukuran_dari(3000, 2000), (1024, 704));
        assert_eq!(ukuran_dari(100, 50), (128, 64));
        assert_eq!(ukuran_dari(1, 1), (64, 64));
    }

    #[test]
    fn ukuran_membaca_dimensi_gambar() {
        let png = gambar_uji();
        assert_eq!(ukuran(&png).unwrap(), (64, 64));
    }

    #[test]
    fn payload_img2img_membawa_sumber_dan_prompt() {
        let p = payload("QUJD", "jadikan anime", 512, 320);
        assert_eq!(p["source_image"], "QUJD");
        assert_eq!(p["source_processing"], "img2img");
        assert_eq!(p["prompt"], "jadikan anime");
        assert_eq!(p["params"]["width"], 512);
        assert_eq!(p["params"]["height"], 320);
        assert_eq!(p["params"]["denoising_strength"], 0.65);
        assert_eq!(p["nsfw"], true);
        assert_eq!(p["censor_nsfw"], false);
    }

    /// `(method url, headers, body, terima_semua_status)` tiap request.
    type Request = (String, Vec<(String, String)>, String, bool);
    /// `(status, body, headers)` balasan stub.
    type BalasanStub = (u16, Vec<u8>, Vec<(String, String)>);

    #[derive(Debug)]
    struct Stub {
        balasan: Mutex<std::collections::VecDeque<BalasanStub>>,
        seen: Mutex<Vec<Request>>,
    }

    impl Stub {
        fn urutan(daftar: Vec<(u16, &str)>) -> Arc<Stub> {
            Self::urutan_lengkap(
                daftar
                    .into_iter()
                    .map(|(s, t)| (s, t.as_bytes().to_vec(), Vec::new()))
                    .collect(),
            )
        }

        fn urutan_lengkap(daftar: Vec<BalasanStub>) -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Mutex::new(daftar.into_iter().collect()),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for Stub {
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            let body = req
                .body
                .as_ref()
                .map(|b| String::from_utf8_lossy(b.bytes()).to_string())
                .unwrap_or_default();
            self.seen.lock().unwrap().push((
                format!("{} {}", req.method.as_str(), req.url),
                req.headers.clone(),
                body,
                req.terima_semua_status,
            ));
            let (status, data, headers) = self.balasan.lock().unwrap().pop_front().unwrap_or((
                500,
                b"{}".to_vec(),
                Vec::new(),
            ));
            // Meniru `UreqHttp::guard`: status >= 400 jadi Err kalau lupa
            // `.terima_semua_status()`.
            if !req.terima_semua_status && status >= 400 {
                return Err(galat(format!("HTTP {status}")));
            }
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(data),
                    mimetype: None,
                },
                headers,
            })
        }
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
    }

    fn tanpa_tidur(_: u64) {}

    /// PNG 1×1 yang sama dengan [`gambar_uji`], sebagai base64.
    const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";

    #[test]
    fn img2img_mengirim_payload_dan_mengambil_hasil() {
        let balasan = format!(r#"{{"generations":[{{"img":"{PNG_B64}"}}]}}"#);
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, &balasan),
        ]);
        let hasil = img2img_dengan(&*http, &gambar_uji(), "anime", &tanpa_tidur, 5).unwrap();
        assert_eq!(hasil, gambar_uji());
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(
            seen.iter().all(|(_, _, _, semua)| *semua),
            "semua request harus memakai terima_semua_status"
        );
        assert!(
            seen.iter().all(|(_, h, _, _)| h
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("client-agent"))),
            "semua request Horde harus mengirim Client-Agent"
        );
        assert!(seen[0].0.contains("/generate/async"), "{}", seen[0].0);
        assert!(
            seen[0]
                .1
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("apikey")),
            "header apikey: {:?}",
            seen[0].1
        );
        assert!(seen[0].2.contains("\"source_processing\":\"img2img\""));
        assert!(seen[0].2.contains("\"source_image\""));
        assert!(seen[0].2.contains("\"r2\":true"));
        assert!(seen[1].0.contains("/generate/check/abc"));
        assert!(seen[2].0.contains("/generate/status/abc"));
    }

    #[test]
    fn img2img_mengunduh_hasil_url_r2() {
        let http = Stub::urutan_lengkap(vec![
            (200, br#"{"id":"abc"}"#.to_vec(), Vec::new()),
            (200, br#"{"done":true}"#.to_vec(), Vec::new()),
            (
                200,
                br#"{"generations":[{"img":"https://r2.aihorde.net/hasil.png"}]}"#.to_vec(),
                Vec::new(),
            ),
            (200, gambar_uji(), Vec::new()),
        ]);
        let hasil = img2img_dengan(&*http, &gambar_uji(), "anime", &tanpa_tidur, 5).unwrap();
        assert_eq!(hasil, gambar_uji());
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 4, "{seen:?}");
        assert_eq!(seen[3].0, "GET https://r2.aihorde.net/hasil.png");
        assert!(seen[3].3, "unduh R2 harus memakai terima_semua_status");
    }

    #[test]
    fn sumber_disesuaikan_ke_ukuran_param() {
        let balasan = format!(r#"{{"generations":[{{"img":"{PNG_B64}"}}]}}"#);
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, &balasan),
        ]);
        img2img_dengan(&*http, &gambar_uji(), "anime", &tanpa_tidur, 5).unwrap();
        let seen = http.seen.lock().unwrap();
        let body: Value = serde_json::from_str(&seen[0].2).unwrap();
        let sumber = base64_deskep(body["source_image"].as_str().unwrap());
        assert_eq!(
            oktz_plugin_api::gambar::dimensi(&sumber).unwrap(),
            (64, 64),
            "sumber harus ikut ukuran params"
        );
    }

    #[test]
    fn img_bukan_gambar_menjadi_error() {
        // "YWJj" = b"abc": base64 sah, tapi bukan berkas gambar.
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, r#"{"generations":[{"img":"YWJj"}]}"#),
        ]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
    }

    #[test]
    fn retry_429_berulang_lalu_sukses() {
        let balasan = format!(r#"{{"generations":[{{"img":"{PNG_B64}"}}]}}"#);
        let http = Stub::urutan(vec![
            (429, "{}"),
            (429, r#"{"message":"Queue full","rc":"TooManyPrompts"}"#),
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, &balasan),
        ]);
        let hasil = img2img_dengan(&*http, &gambar_uji(), "anime", &tanpa_tidur, 5).unwrap();
        assert_eq!(hasil, gambar_uji());
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 5, "{seen:?}");
        assert_eq!(seen[0].0, seen[2].0, "retry ke URL yang sama");
    }

    #[test]
    fn retry_503_sementara_lalu_sukses() {
        let balasan = format!(r#"{{"generations":[{{"img":"{PNG_B64}"}}]}}"#);
        let http = Stub::urutan(vec![
            (503, "{}"),
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, &balasan),
        ]);
        let hasil = img2img_dengan(&*http, &gambar_uji(), "anime", &tanpa_tidur, 5).unwrap();
        assert_eq!(hasil, gambar_uji());
    }

    #[test]
    fn pool_anonim_penuh_berhenti_cepat_dengan_petunjuk_kunci() {
        let pesan = r#"{"message":"Too many anonymous requests on using the AI Horde currently (702/500).","rc":"TooManyPrompts"}"#;
        let http = Stub::urutan(vec![(429, pesan), (429, pesan), (429, pesan)]);
        let err = img2img_dengan_kunci(
            &*http,
            &gambar_uji(),
            "anime",
            KUNCI_ANONIM,
            &tanpa_tidur,
            3,
            false,
        )
        .unwrap_err();
        assert_eq!(
            http.seen.lock().unwrap().len(),
            BATAS_429_ANONIM as usize,
            "pool anonim penuh tidak boleh retry sampai BATAS_429"
        );
        assert!(err.message.contains("OKTZ_HORDE_KEY"), "{}", err.message);
        assert!(err.message.contains("TooManyPrompts"), "{}", err.message);
    }

    #[test]
    fn kudos_upfront_turun_otomatis_ke_profil_hemat() {
        let balasan = format!(r#"{{"generations":[{{"img":"{PNG_B64}"}}]}}"#);
        let http = Stub::urutan(vec![
            (
                403,
                r#"{"message":"Need kudos upfront","rc":"KudosUpfront"}"#,
            ),
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, &balasan),
        ]);
        let hasil = img2img_dengan(&*http, &gambar_uji(), "anime", &tanpa_tidur, 5).unwrap();
        assert_eq!(hasil, gambar_uji());
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 4, "{seen:?}");
        let body_awal: Value = serde_json::from_str(&seen[0].2).unwrap();
        let body_hemat: Value = serde_json::from_str(&seen[1].2).unwrap();
        assert_eq!(body_awal["params"]["steps"], 30);
        assert_eq!(body_awal["shared"], false);
        assert_eq!(body_hemat["params"]["steps"], 25);
        assert_eq!(body_hemat["shared"], true);
    }

    #[test]
    fn jeda_429_hormati_retry_after_dan_tidak_turun_di_bawah_backoff() {
        let res = |headers: Vec<(&str, &str)>| HttpResponse {
            status: 429,
            body: HttpBody::Bytes {
                data: Arc::from(&b"{}"[..]),
                mimetype: None,
            },
            headers: headers
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        };
        assert_eq!(jeda_429_pada(&res(vec![]), 2_000, 1_000), 2_000);
        // `Retry-After: 1` tidak boleh mengecilkan exponential backoff 4_000ms.
        assert_eq!(
            jeda_429_pada(&res(vec![("Retry-After", "1")]), 4_000, 1_000),
            4_000
        );
        assert_eq!(
            jeda_429_pada(&res(vec![("Retry-After", "7")]), 2_000, 1_000),
            7_000
        );
        assert_eq!(
            jeda_429_pada(&res(vec![("Retry-After", "9999")]), 2_000, 1_000),
            MAKS_JEDA_429_MS
        );
        assert_eq!(
            jeda_429_pada(
                &res(vec![
                    ("X-RateLimit-Remaining", "0"),
                    ("X-RateLimit-Reset", "1009"),
                ]),
                2_000,
                1_000,
            ),
            9_000
        );
    }

    #[test]
    fn jeda_poll_adaptif_mengikuti_wait_time() {
        assert_eq!(jeda_poll(&json!({})), JEDA_POLL_MIN_MS);
        assert_eq!(jeda_poll(&json!({"wait_time": 10})), JEDA_POLL_MIN_MS);
        assert_eq!(jeda_poll(&json!({"wait_time": 20})), JEDA_POLL_SEDANG_MS);
        assert_eq!(jeda_poll(&json!({"wait_time": 45})), JEDA_POLL_MAKS_MS);
    }

    #[test]
    fn batas_429_terlampaui_menjadi_error() {
        let daftar = (0..BATAS_429).map(|_| (429, "{}")).collect();
        let http = Stub::urutan(daftar);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
        assert_eq!(http.seen.lock().unwrap().len(), BATAS_429 as usize);
    }

    #[test]
    fn gagal_poll_membatalkan() {
        let http = Stub::urutan(vec![(200, r#"{"id":"abc"}"#), (500, "{}")]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
        let seen = http.seen.lock().unwrap();
        assert!(
            seen.iter().any(|(m, h, _, semua)| m.starts_with("DELETE")
                && m.contains("/generate/status/abc")
                && *semua
                && h.iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("client-agent"))),
            "{seen:?}"
        );
    }

    #[test]
    fn is_possible_false_membatalkan_segera() {
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":false,"is_possible":false}"#),
        ]);
        let err = img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 10).unwrap_err();
        assert!(err.message.contains("worker"), "{}", err.message);
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 3, "async + 1 check + DELETE: {seen:?}");
        assert!(seen[2].0.starts_with("DELETE"));
    }

    #[test]
    fn tanpa_id_menjadi_error() {
        let http = Stub::urutan(vec![(200, "{}")]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
    }

    #[test]
    fn faulted_di_check_menjadi_error() {
        let http = Stub::urutan(vec![(200, r#"{"id":"abc"}"#), (200, r#"{"faulted":true}"#)]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
    }

    #[test]
    fn faulted_di_status_menjadi_error() {
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, r#"{"faulted":true}"#),
        ]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
    }

    #[test]
    fn hasil_kosong_menjadi_error() {
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (200, r#"{"generations":[{"img":""}]}"#),
        ]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 3).is_err());
    }

    #[test]
    fn gambar_bukan_media_menjadi_error_tanpa_jaringan() {
        let http = Stub::urutan(Vec::new());
        assert!(img2img_dengan(&*http, b"bukan gambar", "x", &tanpa_tidur, 3).is_err());
        assert!(
            http.seen.lock().unwrap().is_empty(),
            "tidak boleh ada request"
        );
    }

    #[test]
    fn waktu_habis_membatalkan() {
        let http = Stub::urutan(vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":false}"#),
            (200, r#"{"done":false}"#),
        ]);
        assert!(img2img_dengan(&*http, &gambar_uji(), "x", &tanpa_tidur, 2).is_err());
        let seen = http.seen.lock().unwrap();
        assert!(
            seen.iter()
                .any(|(m, _, _, _)| m.starts_with("DELETE") && m.contains("/generate/status/abc")),
            "{seen:?}"
        );
    }
}
