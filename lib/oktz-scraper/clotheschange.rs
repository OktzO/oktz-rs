//! Edit gambar lewat API `clotheschange.ai` (AI Photo Editor).
//!
//! Alur situs: ambil `X-Next-Secret`, upload lewat presigned PUT, buat creation
//! bertanda tangan HMAC, poll history, unduh `result_url`. Kunci RSA dan pool
//! identity berasal dari bundle frontend situs; identity acak ditolak server
//! dengan `601 Need Login`.
//!
//! `ponytail:` pool identity tetap dan gratis ~10 gambar/hari per identity;
//! belum ada login/Credits.

use base64::Engine;
use hmac::{Hmac, Mac};
use oktz_plugin_api::{HttpCall, HttpError, HttpGet, HttpResponse};
use rsa::pkcs8::DecodePrivateKey;
use rsa::{Oaep, RsaPrivateKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::unggah::mime_gambar;

const BASE: &str = "https://clotheschange.ai";
const REFERER: &str = "https://clotheschange.ai/ai-photo-editor";
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/154.0.0.0 Safari/537.36";
const TIMEOUT_GENERASI_MS: u64 = 180_000;
#[cfg(not(test))]
const POLL_MS: u64 = 3_000;
#[cfg(test)]
const POLL_MS: u64 = 1;
#[cfg(not(test))]
const JEDA_UNDUH_MS: u64 = 1_500;
#[cfg(test)]
const JEDA_UNDUH_MS: u64 = 1;
const POLL_MAKS_MS: u64 = 120_000;
const GALAT_POLL_MAKS: u32 = 3;
const PERCOBAAN_UNDUH: usize = 3;
const PAGE_SIZE_HISTORY: u32 = 50;

const PRIVATE_KEY_DER_B64: &str = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQDCNDgxYbbANun4AsXaB8c12HtEPz9w7dnjGwWrWWXv5ozXc9Wxb86k0ka5I1j5hKftRcDHYGcdXGBcPQFK1ReOsosOsoJPZkSuwYONk39O3CHaRls+Fy93+HKlEafafhGdFOeEMAoMty4matKi7XVuVryh1NyPBAoSwLzGTl31VNkfLlX8+pxG8LMDSH6G78HivdnhGXotGmlXiBXZ3KzYYT6cjJpapQyF7Dzg2k+5vxJ5DOSQFGahz0X6aD2ITVBg9YhtUcv/wOWgbdlz5vKCJhswEGu0q8jcWrKyNnt4j1dg5smzFF7RxN879w/PuByCciFDk/Th55YUnbX3YRcjAgMBAAECggEACRX8sQwYyupmzOSC/DM+oJLLGu4jROB5QApXcWUCg2mpGjrAUIe3cSJTY723H8loj+MiZKbqfBxXzR5KOAWQj2u5XMvWPpUSzo2diYX76qUa7QWQpu7abjBQsM9gJ9/xFAUn2xk3nHuvgZBK4DY1jHQraXOLiXdkv0GG3iJJfBJSI2+KgB3R9sAj8h3jTo0ezPzANwOUkZDwIxhvoaczc8rFP0FAWHcXuCFiu2Y60U3AxObq5Wr+Oq45+zYoxlX0nDOYtwGJWtVzYLwJ8RQIjcUGh9ksZeNfoJkAdK9QF+tmZquA4MqDfK0g5ziBz5mgdvzCcCWXSHik6+iBPxBvjQKBgQDjMcRjGmIUAYCZ47YbcfCmyWLpbUg6vmTpDkl6+fF5rs0U/aQtrD/5NdaBWO6kLRJQZjqcEo2ZJJKwVj3rPr89H0nxAsF9XzBS45zsg4JBQ4eGzAal4YYSadiT+2th3E4AAx95lS/S0zEYEQjXeIs8N8BWYAJjfDx2yiJnkNtvTwKBgQDa06fSUvaJlljCeqIzgrmOObCrJV2zuXKUTrUIffgMfgo+oXfsvVvjzR5/K5wOcV36OQf8O/eEspd3QWH4TCNOuzspqFrCO4cppceBCzlge4/Ymaona/FOazhEVuFpL8ISqRwxPe9SaTNdt1RiN3et78fskmJfgWvxFnVdjGmF7QKBgDSTSb0dV+EFT/tMxNGpFmWiaO9XyMU/Vh7QnZSFzqm4F+FpqNqg59UF7nPUXrVDcN+GKL4BVR9BZWjFLGMKDDtayEOrvZcDti0YWzIoZLYxqGU7RbaRb/NG50WngvwMfUhncJs0OPLyyIOnPYKPdLkkta/HXAYls+BRepC45u7lAoGAMOVidoi7Nfs2Uh585+2p8LHLXDK5QVOK2sDLit468u+m8l+6IFgflENdMSVZdZC3YxYjRqVPpYMSfT9K2OSKbyk/CwvnW8dZaGD2t0r+wyRY/Bk6AB0Kim9C32Jac9qMDwdimU4xj8SaCbLRVDD4uRD/J0l+WcDdkb1m9ERPv/ECgYEAx0dWw6J+XY031bEPW+WQjVKvM4OyxgXbeWPhCWgm+C0P2DB8uPKybPVwmf+8/uijiUkJXLJCfXWAMUaZl/1LfWutjh1nNWQb3rKN2H7GvuOiJ6NLIcA8oUhZoJ34vcVkEeCRRbs3ZMBhGbc9AoruQvFQg5UJ0NMN5gLjnvqVmD0=";

const IDENTITAS: [&str; 50] = [
    "26b480292c72b05134c2a9b50cd01cae",
    "9a8c5d42d56cd7e349eec370765ba254",
    "3edc1882fd6fce16e01ac9aee68c110c",
    "042b0685d9cdb5046b3b9c62bc437618",
    "181024a3e31c53f97ca1619125425c38",
    "d5f6f36be43ef3758e4c8c42f779327a",
    "c90ce490c4bbcc7373f9f40213ef5607",
    "bc6ecb728aa559576b547433e58c06e0",
    "65cd94f34368362117da08daa3532ed0",
    "770f5c5d829bed2577d6b0a6d95e51da",
    "28ce8d0fcc22401fa26213ede86e5b42",
    "803e6c7028ece52e23ecf33212eadf09",
    "6a8a613722574163468f64f5e5b19638",
    "62a69decc7b3d99f1e531d4cc72a0d68",
    "201bc31cc1fc79b78e04d89db8fa64d3",
    "7e34efc3857592ad042b6bc14bb25139",
    "6b552870557b1d49a2117a4199ed0f2c",
    "ddd5c7d0b25affd43ce54c0a6bca6217",
    "5044063b47072a0b58629043e5d25880",
    "ac74cd15b4b098454e6d829f7510fd02",
    "aa22ac55f6acd832f6cb92ecb99be745",
    "8b118965beec2f28077b1351d1a5ed54",
    "f8918df8b5244371008b43a7a5634a2e",
    "213da47362ee8f3985d55fb1dd45145e",
    "265add8a9b41cdc2834274b6fc62710c",
    "721047f75e7be81ed3c1c2019a1f07be",
    "a6a0d372467269ae3a0edf92961df4bc",
    "5769fa666008deff57005d330509b8a6",
    "ec2cfb24070213411b4c353a46a20e41",
    "11046192dcb664311cb2a6b916317972",
    "ba1246b48f0534d9c1018894741c290c",
    "5f505ef179b94f166970b6292450aa35",
    "e03dcc9fb64efad70bd0228a965bc46f",
    "f99e67dc45f215d7ae5abcf25d2b8257",
    "f4ff44ff903cf1141735954be8b9810b",
    "48ed684f2b2d71d438657b937cf083d3",
    "7d89354b09ca94ee1a931b813df6248a",
    "c97b349652d181ad2780cb9e1b9f4379",
    "371989b75f73e2edd65e48bbc26b11a8",
    "ff4f9f32c6c6aa1721d94674d10475cd",
    "906e3dce0bb7ab2e4f9ff5154dc55e16",
    "62808db2b2f570a743afff2de3994138",
    "3a9e214371b20d9300855616897a5cfd",
    "c49b9b3719a2c5a8d7ebde3532e2ffa1",
    "695785104cd84e21fa540a71eeb13db1",
    "c46559fa4e96abfc84a512448c81fab8",
    "14db82544c6b3d91db0ff4d5bd47ecff",
    "73dc4223b53946f8a979640e26b5c25e",
    "cace2f6712ecb072dc92d5a0705ffe92",
    "45daab36534d692f97e48ce5730a9e8c",
];

const PERCOBAAN_IDENTITAS: usize = 8;
const BATAS_WAKTU_IDENTITAS: Duration = Duration::from_secs(45);
/// Saat server menolak dengan 601/need-login, identity diredam. Kuota gratis
/// pulih harian, jadi jeda tetap (bukan eksponensial) supaya identity dipakai
/// lagi setelah reset, bukan terparkir berjam-jam.
const PARK_IDENTITY: Duration = Duration::from_secs(5 * 60);

fn identitas_ke(i: usize) -> &'static str {
    IDENTITAS[i % IDENTITAS.len()]
}

fn boleh_ganti_identity(pesan: &str) -> bool {
    let p = pesan.to_ascii_lowercase();
    p.contains("code 601")
        || p.contains("code 633")
        || p.contains("need login")
        || p.contains("need_login")
}

#[derive(Clone, Debug, Default)]
struct StatusIdentity {
    cooldown_sampai: Option<Instant>,
    terakhir_dipakai: u64,
}

#[derive(Debug)]
struct PoolIdentity {
    status: Vec<StatusIdentity>,
    urutan: u64,
}

impl PoolIdentity {
    fn baru() -> Self {
        Self {
            status: vec![StatusIdentity::default(); IDENTITAS.len()],
            urutan: 0,
        }
    }

    /// Identity paling lama tidak dipakai yang tidak sedang cooldown.
    fn pilih(&mut self) -> Option<usize> {
        let sekarang = Instant::now();
        let i = self
            .status
            .iter()
            .enumerate()
            .filter(|(_, s)| s.cooldown_sampai.is_none_or(|c| c <= sekarang))
            .min_by_key(|(_, s)| s.terakhir_dipakai)
            .map(|(i, _)| i)?;
        self.urutan += 1;
        self.status[i].terakhir_dipakai = self.urutan;
        Some(i)
    }

    fn sukses(&mut self, i: usize) {
        self.status[i].cooldown_sampai = None;
    }

    fn park(&mut self, i: usize, lama: Duration) {
        self.status[i].cooldown_sampai = Some(Instant::now() + lama);
    }
}

static POOL: LazyLock<Mutex<PoolIdentity>> = LazyLock::new(|| Mutex::new(PoolIdentity::baru()));

/// Sisa kuota gratis identity. `Some(lama)` = diredam sampai reset harian
/// (atau 5 menit kalau server tidak memberi `reset_at`).
fn jeda_kuota_habis(http: &dyn HttpGet, identitas: &str) -> Option<Duration> {
    let req = dengan_identitas(
        HttpCall::get(format!(
            "{BASE}/v6.0/api/creation/quota/status?app_code=image_to_image&model_code=clothes_change_ai&output_count=1&has_input_images=true"
        )),
        identitas,
    )
    .with_timeout(15_000);
    let data = ambil(http, req, "quota").ok()?.json()?.get("data")?.clone();
    let sisa = data
        .get("free_remaining")
        .and_then(Value::as_i64)
        .unwrap_or(1);
    let tersedia = data
        .get("free_available")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if tersedia && sisa > 0 {
        return None;
    }
    let reset = data.get("reset_at").and_then(Value::as_i64)?;
    let detik = (reset - chrono::Utc::now().timestamp()).clamp(60, 24 * 60 * 60);
    Some(Duration::from_secs(detik as u64))
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn sha256_hex(body: &str) -> String {
    hex(&Sha256::digest(body.as_bytes()))
}

fn dekripsi_secret(encrypted_base64: &str) -> Result<Vec<u8>, HttpError> {
    let std = base64::engine::general_purpose::STANDARD;
    let der = std.decode(PRIVATE_KEY_DER_B64).map_err(|e| HttpError {
        message: format!("clotheschange: kunci RSA bukan base64: {e}"),
    })?;
    let encrypted = std.decode(encrypted_base64).map_err(|e| HttpError {
        message: format!("clotheschange: secret bukan base64: {e}"),
    })?;
    let key = RsaPrivateKey::from_pkcs8_der(&der).map_err(|e| HttpError {
        message: format!("clotheschange: kunci RSA tidak valid: {e}"),
    })?;
    key.decrypt(Oaep::new::<Sha256>(), &encrypted)
        .map_err(|e| HttpError {
            message: format!("clotheschange: gagal dekripsi secret: {e}"),
        })
}

fn tanda_tangan(
    secret: &[u8],
    metode: &str,
    path: &str,
    body: &str,
    identitas: &str,
    ts: &str,
) -> Result<(String, String), HttpError> {
    let pesan = format!("{ts}\n{metode}\n{path}\n{}\n{identitas}", sha256_hex(body));
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).map_err(|e| HttpError {
        message: format!("clotheschange: secret HMAC tidak valid: {e}"),
    })?;
    mac.update(pesan.as_bytes());
    Ok((ts.to_string(), hex(&mac.finalize().into_bytes())))
}

fn ambil(http: &dyn HttpGet, req: HttpCall, tahap: &str) -> Result<HttpResponse, HttpError> {
    cek(http.call(&req)?, tahap)
}

fn ambil_h2(http: &dyn HttpGet, req: HttpCall, tahap: &str) -> Result<HttpResponse, HttpError> {
    cek(http.post_h2(&req)?, tahap)
}

fn cek(res: HttpResponse, tahap: &str) -> Result<HttpResponse, HttpError> {
    let body = res.text();
    let value = serde_json::from_str::<Value>(&body).ok();
    let code = value
        .as_ref()
        .and_then(|v| v.get("code"))
        .and_then(Value::as_i64);
    if res.status < 400 && code.is_none_or(|c| c == 0) {
        return Ok(res);
    }
    let pesan = value
        .as_ref()
        .and_then(|v| v.get("message").or_else(|| v.get("error")))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if body.is_empty() {
                "body kosong".to_string()
            } else {
                body
            }
        });
    let kode = code.map(|c| format!(" code {c}")).unwrap_or_default();
    Err(HttpError {
        message: format!("clotheschange {tahap} {}{kode}: {pesan}", res.status),
    })
}

enum Hasil {
    Selesai(String),
    Gagal(String),
    Tunggu,
}

fn status_history(v: &Value, id: &str) -> Hasil {
    let Some(item) = v
        .get("data")
        .and_then(|d| d.get("list"))
        .and_then(Value::as_array)
        .and_then(|list| {
            list.iter()
                .find(|i| i.get("creation_id").and_then(Value::as_str) == Some(id))
        })
    else {
        return Hasil::Tunggu;
    };
    let Some(task) = item
        .get("list")
        .and_then(Value::as_array)
        .and_then(|list| list.first())
    else {
        return Hasil::Tunggu;
    };
    let status = task.get("status").and_then(Value::as_i64).unwrap_or(0);
    if status == 2 {
        return match task
            .get("result_url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
        {
            Some(url) => Hasil::Selesai(url.to_string()),
            None => Hasil::Gagal("hasil kosong".to_string()),
        };
    }
    if status < 0 {
        let kode = task
            .get("failure_code")
            .and_then(Value::as_str)
            .unwrap_or("");
        let pesan = if kode.is_empty() {
            format!("task gagal ({status})")
        } else {
            format!("task gagal ({status}): {kode}")
        };
        return Hasil::Gagal(pesan);
    }
    Hasil::Tunggu
}

fn dengan_identitas(call: HttpCall, identitas: &str) -> HttpCall {
    call.header("X-Identity-Id", identitas)
        .header("Referer", REFERER)
        .header("User-Agent", UA)
        .terima_semua_status()
}

fn suffix(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/webp" => "webp",
        _ => "jpg",
    }
}

/// Edit `gambar` dengan `prompt`; hasil byte gambar.
pub fn edit(http: &dyn HttpGet, gambar: &[u8], prompt: &str) -> Result<Vec<u8>, HttpError> {
    edit_dengan(http, gambar, prompt, &POOL)
}

fn edit_dengan(
    http: &dyn HttpGet,
    gambar: &[u8],
    prompt: &str,
    pool: &Mutex<PoolIdentity>,
) -> Result<Vec<u8>, HttpError> {
    let mulai = Instant::now();
    let mut terakhir = HttpError {
        message: "clotheschange: kuota identity habis (tidak ada identity tersedia)".to_string(),
    };
    for _ in 0..PERCOBAAN_IDENTITAS {
        if mulai.elapsed() >= BATAS_WAKTU_IDENTITAS {
            break;
        }
        let Some(i) = pool.lock().unwrap_or_else(|e| e.into_inner()).pilih() else {
            break;
        };
        match edit_identitas(http, gambar, prompt, identitas_ke(i)) {
            Ok(bytes) => {
                pool.lock().unwrap_or_else(|e| e.into_inner()).sukses(i);
                return Ok(bytes);
            }
            Err(e) => {
                if !boleh_ganti_identity(&e.message) {
                    return Err(e);
                }
                let jeda = jeda_kuota_habis(http, identitas_ke(i)).unwrap_or(PARK_IDENTITY);
                pool.lock().unwrap_or_else(|e| e.into_inner()).park(i, jeda);
                terakhir = e;
            }
        }
    }
    if boleh_ganti_identity(&terakhir.message) {
        return Err(HttpError {
            message: format!(
                "clotheschange: kuota identity habis, coba lagi nanti ({})",
                terakhir.message
            ),
        });
    }
    Err(terakhir)
}

fn edit_identitas(
    http: &dyn HttpGet,
    gambar: &[u8],
    prompt: &str,
    identitas: &str,
) -> Result<Vec<u8>, HttpError> {
    let secret = ambil_secret(http, identitas)?;
    let mime = mime_gambar(gambar);
    let upload_req = dengan_identitas(
        HttpCall::get(format!(
            "{BASE}/v6.0/api/creation/file/upload/request?count=1&file_suffix={}",
            suffix(mime)
        )),
        identitas,
    )
    .with_timeout(30_000);
    let upload = ambil(http, upload_req, "upload")?
        .json()
        .and_then(|v| {
            v.get("data")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .ok_or_else(|| HttpError {
            message: "clotheschange upload: tidak memberi URL".to_string(),
        })?;

    let put = HttpCall::put(&upload)
        .header("Content-Type", mime)
        .raw(gambar.to_vec(), mime)
        .with_timeout(60_000);
    ambil(http, put, "upload")?;

    let media_url = upload.split('?').next().unwrap_or(&upload).to_string();
    let data = json!({
        "app_code": "image_to_image",
        "model_code": "clothes_change_ai",
        "media_urls": [media_url],
        "user_prompt": prompt,
        "output_count": 1,
        "token_type": "free",
    });
    let body = serde_json::to_string(&data).map_err(|e| HttpError {
        message: format!("clotheschange: body JSON gagal: {e}"),
    })?;
    let ts = chrono::Utc::now().timestamp().to_string();
    let (_, sig) = tanda_tangan(
        &secret,
        "POST",
        "/v6.0/api/creation/request",
        &body,
        identitas,
        &ts,
    )?;
    let create = dengan_identitas(
        HttpCall::post(format!("{BASE}/v6.0/api/creation/request"))
            .header("Content-Type", "application/json")
            .header("X-Timestamp", &ts)
            .header("X-Signature", &sig)
            .raw(body, "application/json"),
        identitas,
    )
    .with_timeout(30_000);
    let creation_id = ambil_h2(http, create, "create")?
        .json()
        .and_then(|v| {
            v.get("data")
                .and_then(|d| d.get("creation_id"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .ok_or_else(|| HttpError {
            message: "clotheschange create: tidak memberi creation_id".to_string(),
        })?;

    let mulai = Instant::now();
    let mut galat_beruntun = 0u32;
    loop {
        let hist_req = dengan_identitas(
            HttpCall::get(format!(
                "{BASE}/v6.0/api/creation/history?page_no=1&page_size={PAGE_SIZE_HISTORY}"
            )),
            identitas,
        )
        .with_timeout(30_000);
        match ambil(http, hist_req, "history") {
            Ok(hist) => {
                galat_beruntun = 0;
                let value = hist.json().ok_or_else(|| HttpError {
                    message: "clotheschange history: bukan JSON".to_string(),
                })?;
                match status_history(&value, &creation_id) {
                    Hasil::Selesai(url) => return unduh_hasil(http, &url),
                    Hasil::Gagal(pesan) => return Err(HttpError { message: pesan }),
                    Hasil::Tunggu => {}
                }
            }
            Err(e) => {
                if boleh_ganti_identity(&e.message) {
                    return Err(e);
                }
                galat_beruntun += 1;
                if galat_beruntun >= GALAT_POLL_MAKS {
                    return Err(e);
                }
            }
        }
        if mulai.elapsed() >= Duration::from_millis(POLL_MAKS_MS) {
            return Err(HttpError {
                message: "clotheschange: waktu tunggu hasil habis".to_string(),
            });
        }
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
}

fn unduh_hasil(http: &dyn HttpGet, url: &str) -> Result<Vec<u8>, HttpError> {
    let mut terakhir = HttpError {
        message: "clotheschange hasil: kosong".to_string(),
    };
    for n in 0..PERCOBAAN_UNDUH {
        match ambil(
            http,
            HttpCall::get(url)
                .terima_semua_status()
                .with_timeout(TIMEOUT_GENERASI_MS),
            "hasil",
        ) {
            Ok(res) => {
                let bytes = res.body.bytes().to_vec();
                if !bytes.is_empty() {
                    return Ok(bytes);
                }
            }
            Err(e) => terakhir = e,
        }
        if n + 1 < PERCOBAAN_UNDUH {
            std::thread::sleep(Duration::from_millis(JEDA_UNDUH_MS));
        }
    }
    Err(terakhir)
}

fn ambil_secret(http: &dyn HttpGet, identitas: &str) -> Result<Vec<u8>, HttpError> {
    let req = dengan_identitas(
        HttpCall::get(format!("{BASE}/v6.0/api/creation/image/models")),
        identitas,
    )
    .with_timeout(30_000);
    let res = ambil(http, req, "models")?;
    let encrypted = res
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("x-next-secret"))
        .map(|(_, v)| v.as_str())
        .ok_or_else(|| HttpError {
            message: "clotheschange models: X-Next-Secret tidak ada".to_string(),
        })?;
    dekripsi_secret(encrypted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::HttpBody;
    use std::sync::{Arc, Mutex};

    const SECRET_CONTOH: &[u8] =
        b"00da6620360dd8ef6baca56386eba6f2b097700e1795a443d7ef46993ff7655b";
    const SECRET_TERENKRIPSI: &str = "rdG9ZHTdSe179kpFblHmg3ZUHc7pAHN07KToaYVGcZsQ9mXLVzk1xNsw80AvETaDsVtY+Yf/XjqauXJno8+brEQYy3wW3j76/UfcmghUTOoOWcv2Xdsn/Raxp5jOAUDgd5abfFcl1dMMqbrodUizmmkYrz1XwTrbSubirtJ1Ss0tLhCvfudrQunJPvkF+EWyI2wAnKwYn3dvXv1nBOx2QMv9eg99eb89Yrn3OrXydj4k7i5RgRtrJ8cHy5jeUUHQyUiTiUcAUIjjWId7idpAkauJ28Jxom5izMt97phb6pCLPGqbiXZmF7SLYEK5zbMGncprJFm8XOosmI+lBtcT7A==";

    type Balasan = (u16, String, Vec<(String, String)>);
    type BalasanMasuk<'a> = (u16, &'a str, Vec<(String, String)>);

    #[derive(Debug, Default)]
    struct Stub {
        replies: Mutex<Vec<Balasan>>,
        seen: Mutex<Vec<HttpCall>>,
    }

    impl Stub {
        fn baru(replies: Vec<BalasanMasuk<'_>>) -> Arc<Stub> {
            Arc::new(Stub {
                replies: Mutex::new(
                    replies
                        .into_iter()
                        .map(|(s, b, h)| (s, b.to_string(), h))
                        .collect(),
                ),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for Stub {
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            let mut replies = self.replies.lock().unwrap();
            if replies.is_empty() {
                return Err(HttpError {
                    message: "offline".into(),
                });
            }
            let (status, body, headers) = replies.remove(0);
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers,
            })
        }
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.call(&HttpCall::get(url))
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
    }

    fn edit_uji(http: &dyn HttpGet, gambar: &[u8], prompt: &str) -> Result<Vec<u8>, HttpError> {
        edit_dengan(http, gambar, prompt, &Mutex::new(PoolIdentity::baru()))
    }

    #[test]
    fn tanda_tangan_cocok_dengan_contoh_situs() {
        let body = r#"{"app_code":"image_to_image","model_code":"clothes_change_ai","media_urls":["https://cc.stormforce.live/client/upload/x.png"],"user_prompt":"make it blue","output_count":1,"token_type":"free"}"#;
        let (ts, sig) = tanda_tangan(
            SECRET_CONTOH,
            "POST",
            "/v6.0/api/creation/request",
            body,
            "26b480292c72b05134c2a9b50cd01cae",
            "1796856418",
        )
        .unwrap();
        assert_eq!(ts, "1796856418");
        assert_eq!(
            sig,
            "58591f5296e8e6d911a7dfbddf8975bb361c66f9fcfc1fd7fcd1c9ece461062d"
        );
    }

    #[test]
    fn secret_rsa_oaep_terdekripsi() {
        assert_eq!(
            dekripsi_secret(SECRET_TERENKRIPSI).unwrap(),
            SECRET_CONTOH.to_vec()
        );
    }

    #[test]
    fn ambil_menolak_code_bukan_nol() {
        let http = Stub::baru(vec![(
            200,
            r#"{"code":601,"data":{},"message":"Need Login"}"#,
            Vec::new(),
        )]);
        let e = ambil(http.as_ref(), HttpCall::get("https://x/y"), "models").unwrap_err();
        assert!(e.message.contains("601"));
        assert!(e.message.contains("Need Login"));
        assert!(e.message.contains("models"));
    }

    #[test]
    fn alur_penuh_upload_buat_poll_unduh() {
        let http = Stub::baru(vec![
            (
                200,
                r#"{"code":0,"data":[]}"#,
                vec![("x-next-secret".into(), SECRET_TERENKRIPSI.into())],
            ),
            (
                200,
                r#"{"code":0,"data":["https://cdn/up.png?expiry=1&sig=2"]}"#,
                Vec::new(),
            ),
            (200, r#"{"success":true}"#, Vec::new()),
            (
                200,
                r#"{"code":0,"data":{"creation_id":"c1","status":0}}"#,
                Vec::new(),
            ),
            (
                200,
                r#"{"code":0,"data":{"list":[{"creation_id":"lain","list":[{"status":2,"result_url":"https://cdn/salah.png"}]},{"creation_id":"c1","list":[{"status":2,"result_url":"https://cdn/out.png"}]}]}}"#,
                Vec::new(),
            ),
            (200, "GAMBAR", Vec::new()),
        ]);

        let hasil = edit_uji(http.as_ref(), b"IMG", "make it blue").unwrap();
        assert_eq!(hasil, b"GAMBAR");

        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 6);
        assert!(seen[0].url.ends_with("/v6.0/api/creation/image/models"));
        assert!(
            seen[1]
                .url
                .contains("/file/upload/request?count=1&file_suffix=jpg")
        );
        assert_eq!(
            seen[2].body.as_ref().and_then(|b| b.bytes().first()),
            Some(&b'I')
        );
        assert!(seen[3].url.ends_with("/v6.0/api/creation/request"));
        assert!(
            seen[3]
                .headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("X-Signature"))
        );
        assert!(
            seen[4]
                .url
                .contains(&format!("/history?page_no=1&page_size={PAGE_SIZE_HISTORY}"))
        );
        assert!(
            seen[4]
                .headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("X-Identity-Id"))
        );
        assert_eq!(seen[5].url, "https://cdn/out.png");
    }

    #[test]
    fn ganti_identity_kalau_601() {
        let secret = vec![("x-next-secret".to_string(), SECRET_TERENKRIPSI.to_string())];
        let http = Stub::baru(vec![
            (200, r#"{"code":0,"data":[]}"#, secret.clone()),
            (
                200,
                r#"{"code":0,"data":["https://cdn/up.png"]}"#,
                Vec::new(),
            ),
            (200, r#"{"success":true}"#, Vec::new()),
            (
                200,
                r#"{"code":601,"data":{},"message":"Need Login"}"#,
                Vec::new(),
            ),
            (
                200,
                &format!(
                    r#"{{"code":0,"data":{{"free_remaining":0,"reset_at":{}}}}}"#,
                    chrono::Utc::now().timestamp() + 600
                ),
                Vec::new(),
            ),
            (200, r#"{"code":0,"data":[]}"#, secret),
            (
                200,
                r#"{"code":0,"data":["https://cdn/up2.png"]}"#,
                Vec::new(),
            ),
            (200, r#"{"success":true}"#, Vec::new()),
            (
                200,
                r#"{"code":0,"data":{"creation_id":"c2","status":0}}"#,
                Vec::new(),
            ),
            (
                200,
                r#"{"code":0,"data":{"list":[{"creation_id":"c2","list":[{"status":2,"result_url":"https://cdn/out.png"}]}]}}"#,
                Vec::new(),
            ),
            (200, "GAMBAR", Vec::new()),
        ]);
        let hasil = edit_uji(http.as_ref(), b"IMG", "ubah").unwrap();
        assert_eq!(hasil, b"GAMBAR");
        let seen = http.seen.lock().unwrap();
        let identitas = |i: usize| {
            seen[i]
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("X-Identity-Id"))
                .map(|(_, v)| v.clone())
        };
        assert_ne!(identitas(3), identitas(8));
    }

    #[test]
    fn jeda_kuota_habis_mengikuti_reset() {
        let reset = chrono::Utc::now().timestamp() + 600;
        let http = Stub::baru(vec![
            (
                200,
                &format!(r#"{{"code":0,"data":{{"free_remaining":0,"reset_at":{reset}}}}}"#),
                Vec::new(),
            ),
            (
                200,
                r#"{"code":0,"data":{"free_remaining":10,"reset_at":0}}"#,
                Vec::new(),
            ),
        ]);
        let jeda = jeda_kuota_habis(http.as_ref(), "id").unwrap();
        assert!(jeda.as_secs() > 500 && jeda.as_secs() <= 600);
        assert!(jeda_kuota_habis(http.as_ref(), "id").is_none());
    }

    #[test]
    fn status_negatif_dianggap_gagal() {
        let v: Value = serde_json::from_str(
            r#"{"code":0,"data":{"list":[{"creation_id":"c1","list":[{"status":-2,"failure_code":"timeout"}]}]}}"#,
        )
        .unwrap();
        assert!(matches!(
            status_history(&v, "c1"),
            Hasil::Gagal(ref m) if m.contains("timeout")
        ));
    }

    #[test]
    fn pool_melewati_identity_yang_cooldown() {
        let mut pool = PoolIdentity::baru();
        let pertama = pool.pilih().unwrap();
        pool.park(pertama, PARK_IDENTITY);
        let kedua = pool.pilih().unwrap();
        assert_ne!(pertama, kedua);
    }

    #[test]
    fn pool_kosong_kalau_semua_identity_cooldown() {
        let mut pool = PoolIdentity::baru();
        for _ in 0..IDENTITAS.len() {
            let i = pool.pilih().unwrap();
            pool.park(i, PARK_IDENTITY);
        }
        assert!(pool.pilih().is_none());
    }

    #[test]
    fn sukses_mengembalikan_identity_ke_pool() {
        let mut pool = PoolIdentity::baru();
        let i = pool.pilih().unwrap();
        pool.park(i, PARK_IDENTITY);
        assert!(pool.status[i].cooldown_sampai.is_some());
        pool.sukses(i);
        assert!(pool.status[i].cooldown_sampai.is_none());
    }

    #[test]
    fn hanya_galat_login_yang_mengganti_identity() {
        assert!(boleh_ganti_identity(
            "clotheschange models 200 code 601: Need Login"
        ));
        assert!(boleh_ganti_identity("clotheschange create 200: Need Login"));
        assert!(boleh_ganti_identity("task gagal (-1): need_login"));
        assert!(!boleh_ganti_identity(
            "clotheschange models: X-Next-Secret tidak ada"
        ));
        assert!(!boleh_ganti_identity("clotheschange history 500: rusak"));
        assert!(!boleh_ganti_identity("openmedia 429: GPU quota"));
    }

    #[test]
    fn poll_mengulang_galat_sementara() {
        let http = Stub::baru(vec![
            (
                200,
                r#"{"code":0,"data":[]}"#,
                vec![("x-next-secret".into(), SECRET_TERENKRIPSI.into())],
            ),
            (
                200,
                r#"{"code":0,"data":["https://cdn/up.png"]}"#,
                Vec::new(),
            ),
            (200, r#"{"success":true}"#, Vec::new()),
            (
                200,
                r#"{"code":0,"data":{"creation_id":"c9","status":0}}"#,
                Vec::new(),
            ),
            (500, "rusak", Vec::new()),
            (
                200,
                r#"{"code":0,"data":{"list":[{"creation_id":"c9","list":[{"status":2,"result_url":"https://cdn/out9.png"}]}]}}"#,
                Vec::new(),
            ),
            (200, "GAMBAR", Vec::new()),
        ]);
        let hasil = edit_uji(http.as_ref(), b"IMG", "ubah").unwrap();
        assert_eq!(hasil, b"GAMBAR");
        assert_eq!(http.seen.lock().unwrap().len(), 7);
    }

    #[test]
    fn unduh_hasil_diulang_kalau_kosong() {
        let http = Stub::baru(vec![
            (
                200,
                r#"{"code":0,"data":[]}"#,
                vec![("x-next-secret".into(), SECRET_TERENKRIPSI.into())],
            ),
            (
                200,
                r#"{"code":0,"data":["https://cdn/up.png"]}"#,
                Vec::new(),
            ),
            (200, r#"{"success":true}"#, Vec::new()),
            (
                200,
                r#"{"code":0,"data":{"creation_id":"c7","status":0}}"#,
                Vec::new(),
            ),
            (
                200,
                r#"{"code":0,"data":{"list":[{"creation_id":"c7","list":[{"status":2,"result_url":"https://cdn/out7.png"}]}]}}"#,
                Vec::new(),
            ),
            (200, "", Vec::new()),
            (200, "GAMBAR", Vec::new()),
        ]);
        let hasil = edit_uji(http.as_ref(), b"IMG", "ubah").unwrap();
        assert_eq!(hasil, b"GAMBAR");
        assert_eq!(http.seen.lock().unwrap().len(), 7);
    }
}
