//! Scraper ezmaker.ai: teks-ke-gambar dan edit gambar lewat API guest.
//!
//! Semua request lewat [`HttpGet`]; tanda tangan `fp`/`fp1`/`x-guide`/`x-sign`
//! direproduksi dari bundle frontend (RSA PKCS#1 v1.5 + AES-128-CBC). Token
//! Turnstile didapat pemanggil dari solver lokal dan dikirim sebagai `cf_token`.

use std::time::{Duration, Instant};

use aes::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use oktz_plugin_api::{HttpCall, HttpError, HttpGet, MultipartPart};
use rand::RngExt;
use rsa::rand_core::OsRng;
use rsa::{Pkcs1v15Encrypt, RsaPublicKey, pkcs8::DecodePublicKey};
use serde_json::{Value, json};

use crate::common::{host_cocok, host_dari};
use crate::unggah::mime_gambar;

pub const HALAMAN: &str = "https://ezmaker.ai/";
pub const SITEKEY: &str = "0x4AAAAAAEut90OkT48pQ9ZJ";

const API: &str = "https://api.ezmaker.ai";
const BRAND_ID: i64 = 37;
const BRAND_KEY: &str = "eb2720d2be87a1f0";
const THEME_VERSION: &str = "83EmcUoQTUv50LhNx0VrdcK8rcGexcP35FcZDcpgWsAXEyO4xqL5shCY6sFIWB2Q";
const APP_ID: &str = "pixnova";
const TEMP_CDN: &str = "https://temp.ezmaker.ai/";
const FN_TEXT: &str = "demo-ez-text2image";
const FN_EDIT: &str = "demo-qwen-image-editor";
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const PUBLIC_KEY_B64: &str = "MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQCwlO+boC6cwRo3UfXVBadaYwcX0zKS2fuVNY2qZ0dgwb1NJ+/Q9FeAosL4ONiosD71on3PVYqRUlL5045mvH2K9i8bAFVMEip7E6RMK6tKAAif7xzZrXnP1GZ5Rijtqdgwh+YmzTo39cuBCsZqK9oEoeQ3r/myG9S+9cR5huTuFQIDAQAB";
const BATAS_WAKTU: Duration = Duration::from_secs(180);
const MAX_POLL: usize = 60;
const MAX_HASIL: usize = 25 * 1024 * 1024;

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;

fn galat(pesan: impl Into<String>) -> HttpError {
    HttpError {
        message: pesan.into(),
    }
}

fn acak_alnum(n: usize) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::rng();
    (0..n)
        .map(|_| CHARS[rng.random_range(0..CHARS.len())] as char)
        .collect()
}

fn acak_hex(n: usize) -> String {
    let mut rng = rand::rng();
    let mut out = String::with_capacity(n * 2);
    for _ in 0..n {
        out.push_str(&format!("{:02x}", rng.random::<u8>()));
    }
    out
}

fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    rand::rng().fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0],
        b[1],
        b[2],
        b[3],
        b[4],
        b[5],
        b[6],
        b[7],
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    )
}

fn sekarang_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn enkripsi_aes(plain: &str, kunci: &str) -> Result<String, HttpError> {
    let key: [u8; 16] = kunci
        .as_bytes()
        .try_into()
        .map_err(|_| galat("ezmaker: kunci AES harus 16 byte"))?;
    let cipher = Aes128CbcEnc::new(&key.into(), &key.into());
    let out = cipher.encrypt_padded_vec::<Pkcs7>(plain.as_bytes());
    Ok(STANDARD.encode(out))
}

fn enkripsi_rsa(plain: &str) -> Result<String, HttpError> {
    let der = STANDARD
        .decode(PUBLIC_KEY_B64)
        .map_err(|e| galat(format!("ezmaker: public key tidak valid: {e}")))?;
    let kunci = RsaPublicKey::from_public_key_der(&der)
        .map_err(|e| galat(format!("ezmaker: parse public key gagal: {e}")))?;
    let ct = kunci
        .encrypt(&mut OsRng, Pkcs1v15Encrypt, plain.as_bytes())
        .map_err(|e| galat(format!("ezmaker: enkripsi RSA gagal: {e}")))?;
    Ok(STANDARD.encode(ct))
}

fn header_umum() -> Vec<(String, String)> {
    vec![
        ("accept".into(), "application/json, text/plain, */*".into()),
        ("origin".into(), "https://ezmaker.ai".into()),
        ("referer".into(), "https://ezmaker.ai/".into()),
        ("user-agent".into(), UA.into()),
        ("brand-key".into(), BRAND_KEY.into()),
        ("theme-version".into(), THEME_VERSION.into()),
        ("X-code".into(), sekarang_ms().to_string()),
    ]
}

fn header_bertanda_tangan(nonce_header: Option<&str>) -> Result<Vec<(String, String)>, HttpError> {
    let aes_secret = acak_alnum(16);
    let x_guide = enkripsi_rsa(&aes_secret)?;
    let fp = acak_hex(16);
    let fp1 = enkripsi_aes(&format!("{APP_ID}:{fp}"), &aes_secret)?;
    let mut headers = header_umum();
    headers.push(("content-type".into(), "application/json".into()));
    headers.push(("fp".into(), fp));
    headers.push(("fp1".into(), fp1));
    headers.push(("x-guide".into(), x_guide));
    if let Some(nonce) = nonce_header {
        headers.push(("nonce".into(), nonce.to_string()));
    }
    Ok(headers)
}

fn header_unggah() -> Result<Vec<(String, String)>, HttpError> {
    let aes_secret = acak_alnum(16);
    let x_guide = enkripsi_rsa(&aes_secret)?;
    let nonce = uuid_v4();
    let x_sign = enkripsi_aes(&format!("{APP_ID}:{nonce}:{x_guide}"), &aes_secret)?;
    let mut headers = header_umum();
    headers.push(("x-guide".into(), x_guide));
    headers.push(("x-sign".into(), x_sign));
    Ok(headers)
}

fn potong(teks: &str) -> String {
    teks.chars().take(300).collect()
}

fn pesan_galat(status: u16, body: &Value) -> String {
    let detail = body.get("detail");
    let pesan = match detail {
        Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
        Some(Value::Object(m)) => m
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| m.get("msg").and_then(Value::as_str))
            .unwrap_or("")
            .to_string(),
        _ => body
            .get("message")
            .or_else(|| body.get("msg"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    };
    let pesan = if pesan.trim().is_empty() {
        potong(&body.to_string())
    } else {
        potong(&pesan)
    };
    format!("ezmaker HTTP {status}: {pesan}")
}

fn kirim_json(
    http: &dyn HttpGet,
    jalur: &str,
    body: &Value,
    nonce_header: Option<&str>,
) -> Result<Value, HttpError> {
    let headers = header_bertanda_tangan(nonce_header)?;
    let mut req = HttpCall::post(format!("{API}{jalur}"))
        .json(body)
        .terima_semua_status()
        .with_timeout(30_000);
    for (k, v) in headers {
        req = req.header(k, v);
    }
    let res = http.call(&req)?;
    let json = res.json().unwrap_or(Value::Null);
    if !(200..300).contains(&res.status) || json.get("code").and_then(Value::as_i64) != Some(200) {
        return Err(galat(pesan_galat(res.status, &json)));
    }
    Ok(json)
}

fn validasi_token(cf_token: &str) -> Result<(), HttpError> {
    let token = cf_token.trim();
    if token.is_empty()
        || token.len() > 2048
        || !token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(galat("ezmaker: token Turnstile tidak valid"));
    }
    Ok(())
}

fn url_gambar_valid(url: &str) -> bool {
    let Some(host) = host_dari(url) else {
        return false;
    };
    url.starts_with("https://") && host_cocok(&host, "ezmaker.ai")
}

fn unggah(http: &dyn HttpGet, buffer: &[u8]) -> Result<String, HttpError> {
    if buffer.is_empty() {
        return Err(galat("ezmaker: gambar kosong"));
    }
    let mime = mime_gambar(buffer);
    let filename = match mime {
        "image/png" => "input.png",
        "image/webp" => "input.webp",
        _ => "input.jpg",
    };
    let parts = vec![
        MultipartPart::file("file", filename, buffer.to_vec()).with_mimetype(mime),
        MultipartPart::field("fn_name", FN_EDIT),
        MultipartPart::field("request_from", BRAND_ID.to_string()),
        MultipartPart::field("origin_from", BRAND_KEY),
    ];
    let mut req = HttpCall::post(format!("{API}/api/v1/aikit/upload-img-cdn"))
        .multipart(parts)
        .terima_semua_status()
        .with_timeout(60_000);
    for (k, v) in header_unggah()? {
        req = req.header(k, v);
    }
    let res = http.call(&req)?;
    let json = res.json().unwrap_or(Value::Null);
    if !(200..300).contains(&res.status) || json.get("code").and_then(Value::as_i64) != Some(200) {
        return Err(galat(pesan_galat(res.status, &json)));
    }
    let mentah = json
        .pointer("/data/url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| galat("ezmaker: respons upload tanpa url"))?;
    let url = if mentah.starts_with("https://") {
        mentah.to_string()
    } else {
        format!("{TEMP_CDN}{}", mentah.trim_start_matches('/'))
    };
    if !url_gambar_valid(&url) {
        return Err(galat("ezmaker: host URL upload tidak valid"));
    }
    Ok(url)
}

struct Tugas {
    id: String,
    call_type: i64,
    consume_type: i64,
}

fn mulai_task(
    http: &dyn HttpGet,
    fn_name: &str,
    input: Value,
    cf_token: &str,
) -> Result<Tugas, HttpError> {
    validasi_token(cf_token)?;
    let mut input = input;
    if let Some(obj) = input.as_object_mut() {
        obj.insert("request_from".into(), json!(BRAND_ID));
        obj.insert("cf_token".into(), json!(cf_token.trim()));
    }
    let body = json!({
        "fn_name": fn_name,
        "call_type": 3,
        "input": input,
        "request_from": BRAND_ID,
        "origin_from": BRAND_KEY,
    });
    let json = kirim_json(http, "/api/v1/aikit/create", &body, Some(fn_name))?;
    let data = json.get("data").cloned().unwrap_or(Value::Null);
    let id = data
        .get("task_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| galat("ezmaker: create tanpa task_id"))?
        .to_string();
    let call_type = data.get("call_type").and_then(Value::as_i64).unwrap_or(3);
    let consume_type = data
        .get("points_type")
        .or_else(|| data.get("point_type"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    Ok(Tugas {
        id,
        call_type,
        consume_type,
    })
}

fn url_hasil(data: &Value) -> Result<Option<String>, HttpError> {
    let status = data.get("status").and_then(Value::as_i64).unwrap_or(-99);
    match status {
        0 | 1 => Ok(None),
        2 => {
            let gambar = data
                .get("result_image")
                .and_then(|v| v.as_array().and_then(|a| a.first()).or(Some(v)))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| galat("ezmaker: task sukses tanpa result_image"))?;
            let url = if gambar.starts_with("https://") {
                gambar.to_string()
            } else {
                format!("{TEMP_CDN}{}", gambar.trim_start_matches('/'))
            };
            if !url_gambar_valid(&url) {
                return Err(galat("ezmaker: URL hasil tidak valid"));
            }
            Ok(Some(url))
        }
        _ => {
            let pesan = data
                .get("error")
                .and_then(|e| {
                    e.as_str()
                        .or_else(|| e.get("message").and_then(Value::as_str))
                })
                .unwrap_or("task gagal");
            Err(galat(format!(
                "ezmaker: task gagal (status {status}): {}",
                potong(pesan)
            )))
        }
    }
}

#[cfg(not(test))]
fn jeda_polling(putaran: usize) {
    let ms = if putaran < 3 { 3000 } else { 5000 };
    std::thread::sleep(Duration::from_millis(ms));
}

#[cfg(test)]
fn jeda_polling(_putaran: usize) {}

fn tunggu_hasil(http: &dyn HttpGet, fn_name: &str, tugas: &Tugas) -> Result<String, HttpError> {
    let mulai = Instant::now();
    for putaran in 0..MAX_POLL {
        if mulai.elapsed() >= BATAS_WAKTU {
            break;
        }
        jeda_polling(putaran);
        let body = json!({
            "task_id": tugas.id,
            "fn_name": fn_name,
            "call_type": tugas.call_type,
            "consume_type": tugas.consume_type,
            "request_from": BRAND_ID,
            "origin_from": BRAND_KEY,
        });
        let json = kirim_json(http, "/api/v1/aikit/check-status", &body, None)?;
        let data = json.get("data").cloned().unwrap_or(Value::Null);
        if let Some(url) = url_hasil(&data)? {
            return Ok(url);
        }
    }
    Err(galat("ezmaker: timeout menunggu hasil"))
}

fn unduh(http: &dyn HttpGet, url: &str) -> Result<Vec<u8>, HttpError> {
    if !url_gambar_valid(url) {
        return Err(galat("ezmaker: URL hasil tidak valid"));
    }
    let res = http.call(
        &HttpCall::get(url)
            .terima_semua_status()
            .with_timeout(40_000),
    )?;
    if res.status != 200 {
        return Err(galat(format!("ezmaker: unduh hasil HTTP {}", res.status)));
    }
    let bytes = res.body.bytes().to_vec();
    if bytes.is_empty() || bytes.len() > MAX_HASIL {
        return Err(galat("ezmaker: ukuran hasil tidak valid"));
    }
    Ok(bytes)
}

fn jalankan(
    http: &dyn HttpGet,
    fn_name: &str,
    input: Value,
    cf_token: &str,
) -> Result<Vec<u8>, HttpError> {
    let tugas = mulai_task(http, fn_name, input, cf_token)?;
    let url = tunggu_hasil(http, fn_name, &tugas)?;
    unduh(http, &url)
}

/// Buat gambar dari prompt.
pub fn generate(http: &dyn HttpGet, prompt: &str, cf_token: &str) -> Result<Vec<u8>, HttpError> {
    if prompt.trim().is_empty() {
        return Err(galat("ezmaker: prompt kosong"));
    }
    jalankan(
        http,
        FN_TEXT,
        json!({
            "prompt": prompt.trim(),
            "aspect_ratio": "1:1",
            "style": "none",
        }),
        cf_token,
    )
}

/// Edit gambar dengan prompt.
pub fn edit(
    http: &dyn HttpGet,
    gambar: &[u8],
    prompt: &str,
    cf_token: &str,
) -> Result<Vec<u8>, HttpError> {
    if prompt.trim().is_empty() {
        return Err(galat("ezmaker: prompt kosong"));
    }
    validasi_token(cf_token)?;
    let sumber = unggah(http, gambar)?;
    jalankan(
        http,
        FN_EDIT,
        json!({
            "mode": "Single Edit",
            "source_images": [sumber],
            "prompt": prompt.trim(),
            "aspect_ratio": "auto",
        }),
        cf_token,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpMethod, HttpResponse};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Stub {
        seen: Mutex<Vec<HttpCall>>,
        balasan: Mutex<VecDeque<HttpResponse>>,
    }

    impl Stub {
        fn baru(balasan: Vec<HttpResponse>) -> Arc<Self> {
            Arc::new(Self {
                seen: Mutex::new(Vec::new()),
                balasan: Mutex::new(balasan.into_iter().collect()),
            })
        }
        fn offline() -> Arc<Self> {
            Self::baru(Vec::new())
        }
    }

    impl HttpGet for Stub {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            self.balasan
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| HttpError {
                    message: "stub habis".into(),
                })
        }
    }

    fn json_resp(status: u16, body: &str) -> HttpResponse {
        HttpResponse {
            status,
            body: HttpBody::Bytes {
                data: Arc::from(body.as_bytes()),
                mimetype: None,
            },
            headers: vec![],
        }
    }

    fn bytes_resp(data: &[u8]) -> HttpResponse {
        HttpResponse {
            status: 200,
            body: HttpBody::Bytes {
                data: Arc::from(data),
                mimetype: None,
            },
            headers: vec![],
        }
    }

    fn header(req: &HttpCall, nama: &str) -> Option<String> {
        req.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.clone())
    }

    #[test]
    fn aes_cbc_cocok_dengan_vektor_node() {
        assert_eq!(
            enkripsi_aes(
                "pixnova:6f1d2c3b4a59687766554433221100ff",
                "AbCdEfGhIjKlMnOp"
            )
            .unwrap(),
            "hl31zTC7XqbY6blcshKyX6C1kcztRBt8mWOKHllR1uDFyHgamcW0WuLlAAIaNdgI"
        );
        assert_eq!(
            enkripsi_aes(
                "pixnova:12345678-1234-4123-8123-123456789abc:GUIDE",
                "AbCdEfGhIjKlMnOp"
            )
            .unwrap(),
            "BiRdn37R+Yb2TEe9bPdiwT1lwGHvO35MOtWy7JhyNemyb0A6+W5a7rSPTFDFWHtLesCvo787XRaUtCMiUIXFOQ=="
        );
    }

    #[test]
    fn rsa_menghasilkan_ciphertext_128_byte() {
        let x = enkripsi_rsa("AbCdEfGhIjKlMnOp").unwrap();
        assert_eq!(STANDARD.decode(x).unwrap().len(), 128);
    }

    #[test]
    fn url_hasil_relatif_dan_host_asing() {
        let data = json!({"status": 2, "result_image": "demo/gen/x.webp"});
        assert_eq!(
            url_hasil(&data).unwrap().as_deref(),
            Some("https://temp.ezmaker.ai/demo/gen/x.webp")
        );
        assert!(
            url_hasil(&json!({"status": 2, "result_image": "https://evil.example/x.png"})).is_err()
        );
        assert!(
            url_hasil(
                &json!({"status": 2, "result_image": ["https://art-global.ezmaker.ai/a.png"]})
            )
            .is_ok()
        );
        assert!(url_hasil(&json!({"status": 3, "error": "gagal"})).is_err());
    }

    #[test]
    fn generate_mengirim_header_dan_polling() {
        let http = Stub::baru(vec![
            json_resp(
                200,
                r#"{"code":200,"message":"success","data":{"task_id":"t1","points_type":-1,"call_type":3}}"#,
            ),
            json_resp(200, r#"{"code":200,"data":{"status":0,"rank":1}}"#),
            json_resp(
                200,
                r#"{"code":200,"data":{"status":2,"result_image":"https://art-global.ezmaker.ai/x.webp"}}"#,
            ),
            bytes_resp(b"HASIL"),
        ]);
        let out = generate(http.as_ref(), "apel merah", "1.TOKEN_abc").unwrap();
        assert_eq!(out, b"HASIL");
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 4);

        let create = &seen[0];
        assert_eq!(create.method, HttpMethod::Post);
        assert!(create.url.ends_with("/api/v1/aikit/create"));
        assert_eq!(header(create, "brand-key").as_deref(), Some(BRAND_KEY));
        assert_eq!(header(create, "nonce").as_deref(), Some(FN_TEXT));
        assert!(header(create, "fp").is_some_and(|v| v.len() == 32));
        assert!(header(create, "fp1").is_some());
        assert!(header(create, "x-guide").is_some());
        let body: Value = serde_json::from_slice(create.body.as_ref().unwrap().bytes()).unwrap();
        assert_eq!(body["fn_name"], FN_TEXT);
        assert_eq!(body["call_type"], 3);
        assert_eq!(body["input"]["prompt"], "apel merah");
        assert_eq!(body["input"]["cf_token"], "1.TOKEN_abc");
        assert_eq!(body["input"]["request_from"], BRAND_ID);
        assert_eq!(body["origin_from"], BRAND_KEY);

        let poll = &seen[1];
        assert!(poll.url.ends_with("/api/v1/aikit/check-status"));
        assert!(header(poll, "nonce").is_none());
        let poll_body: Value = serde_json::from_slice(poll.body.as_ref().unwrap().bytes()).unwrap();
        assert_eq!(poll_body["task_id"], "t1");
        assert_eq!(poll_body["consume_type"], -1);
        assert_eq!(poll_body["call_type"], 3);

        assert_eq!(seen[3].method, HttpMethod::Get);
        assert_eq!(seen[3].url, "https://art-global.ezmaker.ai/x.webp");
    }

    #[test]
    fn edit_mengunggah_multipart_lalu_create() {
        let http = Stub::baru(vec![
            json_resp(
                200,
                r#"{"code":200,"message":"success","data":{"url":"ai-demo/upload-res/x.png"}}"#,
            ),
            json_resp(
                200,
                r#"{"code":200,"data":{"task_id":"t2","points_type":-1,"call_type":5}}"#,
            ),
            json_resp(
                200,
                r#"{"code":200,"data":{"status":2,"result_image":["https://art-global.ezmaker.ai/y.png"]}}"#,
            ),
            bytes_resp(b"EDIT"),
        ]);
        let out = edit(http.as_ref(), &[0x89, b'P', b'N', b'G'], "anime", "1.TOKEN").unwrap();
        assert_eq!(out, b"EDIT");
        let seen = http.seen.lock().unwrap();
        let up = &seen[0];
        assert!(up.url.ends_with("/api/v1/aikit/upload-img-cdn"));
        assert!(header(up, "x-guide").is_some());
        assert!(header(up, "x-sign").is_some());
        assert!(header(up, "fp").is_none());
        let HttpBody::Multipart(parts) = up.body.as_ref().unwrap() else {
            panic!("harus multipart");
        };
        assert!(
            parts
                .iter()
                .any(|p| p.name == "file" && p.file_name.is_some())
        );
        assert!(
            parts
                .iter()
                .any(|p| p.name == "fn_name" && p.body.bytes() == FN_EDIT.as_bytes())
        );

        let create: Value = serde_json::from_slice(seen[1].body.as_ref().unwrap().bytes()).unwrap();
        assert_eq!(
            create["input"]["source_images"][0],
            "https://temp.ezmaker.ai/ai-demo/upload-res/x.png"
        );
        assert_eq!(create["input"]["mode"], "Single Edit");
        assert!(header(&seen[2], "nonce").is_none());
        let poll: Value = serde_json::from_slice(seen[2].body.as_ref().unwrap().bytes()).unwrap();
        assert_eq!(poll["call_type"], 5);
    }

    #[test]
    fn error_api_diteruskan_dengan_pesan_detail() {
        let http = Stub::baru(vec![json_resp(
            400,
            r#"{"detail":"Oops! Verification didn’t go through. Please try again."}"#,
        )]);
        let err = generate(http.as_ref(), "x", "1.TOKEN").unwrap_err();
        assert!(err.message.contains("Verification"), "{}", err.message);
        assert!(err.message.contains("HTTP 400"), "{}", err.message);
    }

    #[test]
    fn token_kosong_ditolak_sebelum_http() {
        let http = Stub::offline();
        let err = generate(http.as_ref(), "x", "").unwrap_err();
        assert!(err.message.contains("token Turnstile"));
        assert!(http.seen.lock().unwrap().is_empty());
    }
}
