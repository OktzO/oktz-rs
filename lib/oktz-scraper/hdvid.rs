//! Penajam video lewat `fgsi.dpdns.org`.
//!
//! Alur: `create_enhance_task` mengunggah berkas multipart (part `file` dengan
//! nama basename dan MIME dari ekstensi), `poll_enhance_task` menunggu status
//! selesai, dan `video_enhancer` merangkai keduanya. Status
//! `failed`/`error`/`cancelled`/`canceled` langsung menghentikan polling;
//! status pending mengulang sampai timeout. Kegagalan transient dihitung sampai
//! `max_transient_errors`. Byte video diterima langsung dan `api_key` kosong
//! tetap dikirim sebagai header `apikey: ""`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use oktz_plugin_api::{HttpBody, HttpCall, HttpError, HttpGet, MultipartPart};
use serde_json::{Map, Value};

const API_URL: &str = "https://fgsi.dpdns.org/api/tools/enchantVideo";

/// Status yang berarti tugas masih berjalan.
const PENDING: [&str; 4] = ["pending", "processing", "queued", "running"];

/// Status yang langsung menghentikan polling.
const GAGAL: [&str; 4] = ["failed", "error", "cancelled", "canceled"];

/// Kegagalan di dalam polling: terminal langsung berhenti, sementara dihitung.
struct PollingGagal {
    pesan: String,
    terminal: bool,
}

impl PollingGagal {
    fn terminal(pesan: String) -> Self {
        Self {
            pesan,
            terminal: true,
        }
    }

    fn sementara(pesan: String) -> Self {
        Self {
            pesan,
            terminal: false,
        }
    }

    fn transport(pesan: String) -> Self {
        Self {
            pesan,
            terminal: false,
        }
    }
}

fn pesan_teks(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn status_poll(payload: &Value) -> String {
    payload
        .get("data")
        .and_then(|d| d.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

/// UUID v4 huruf kecil.
fn uuid_v4() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40; // versi 4
    b[8] = (b[8] & 0x3f) | 0x80; // varian RFC 4122
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// Buat task penajam dari byte video. `file_path` hanya dipakai untuk nama
/// basename dan penentuan MIME.
pub fn create_enhance_task(
    http: &dyn HttpGet,
    file_path: &str,
    video: &[u8],
    api_key: &str,
) -> Result<Value, HttpError> {
    let nama = basename(file_path);
    let res = http.call(
        &HttpCall::post(API_URL)
            // Boundary multipart dibuat klien HTTP.
            .header("apikey", api_key)
            .multipart(vec![MultipartPart {
                name: "file".to_string(),
                file_name: Some(nama.clone()),
                mimetype: Some(mime_dari_nama(&nama).to_string()),
                body: HttpBody::Bytes {
                    data: Arc::from(video.to_vec()),
                    mimetype: None,
                },
            }]),
    )?;
    let payload = res.json().unwrap_or(Value::Null);

    let poll_url = payload
        .get("data")
        .and_then(|d| d.get("pollUrl"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if payload.get("status").and_then(Value::as_bool) != Some(true) || poll_url.is_none() {
        return Err(HttpError {
            message: pesan_teks(payload.get("message"))
                .unwrap_or_else(|| "Gagal membuat task HD video".to_string()),
        });
    }

    // Hanya kunci yang ada pada respons yang disertakan.
    let mut out = Map::new();
    for kunci in ["taskId", "createdAt", "pollUrl"] {
        if let Some(v) = payload.get("data").and_then(|d| d.get(kunci)) {
            out.insert(kunci.to_string(), v.clone());
        }
    }
    Ok(Value::Object(out))
}

/// Polling task sampai selesai. Hasil berupa `{ taskId, createdAt, ...result }`.
/// `poll_interval_ms` dan `timeout_ms` dapat diatur oleh pemanggil.
pub fn poll_enhance_task(
    http: &dyn HttpGet,
    poll_url: &str,
    api_key: &str,
    poll_interval_ms: u64,
    timeout_ms: u64,
    max_transient_errors: u32,
) -> Result<Value, HttpError> {
    let mulai = Instant::now();
    let batas = Duration::from_millis(timeout_ms);
    let mut transient = 0u32;
    // `last_payload` hanya diisi setelah respons berhasil dibaca.
    let mut last_payload: Option<Value> = None;

    while mulai.elapsed() < batas {
        match percobaan(http, poll_url, api_key) {
            // Respons yang berhasil dibaca menyetel ulang hitungan transient.
            Ok((hasil, payload)) => {
                last_payload = Some(payload);
                transient = 0;
                if !hasil.is_null() {
                    return Ok(hasil);
                }
            }
            Err(e) if e.terminal => return Err(HttpError { message: e.pesan }),
            Err(e) => {
                transient += 1;
                if transient >= max_transient_errors {
                    return Err(HttpError {
                        message: if e.pesan.is_empty() {
                            "Polling HD video gagal".to_string()
                        } else {
                            e.pesan
                        },
                    });
                }
            }
        }
        // Jeda setelah tiap percobaan.
        std::thread::sleep(Duration::from_millis(poll_interval_ms));
    }

    Err(HttpError {
        message: last_payload
            .as_ref()
            .and_then(|p| pesan_teks(p.get("message")))
            .unwrap_or_else(|| "Timeout menunggu hasil HD video".to_string()),
    })
}

/// Satu putaran polling: satu GET plus penilaian status.
///
/// `Ok((hasil, payload))` dengan `hasil` objek akhir atau `Value::Null` bila
/// masih menunggu; `payload` adalah respons mentah.
fn percobaan(
    http: &dyn HttpGet,
    poll_url: &str,
    api_key: &str,
) -> Result<(Value, Value), PollingGagal> {
    // Kegagalan transport diperlakukan transient.
    let payload = match http.call(&HttpCall::get(poll_url).header("apikey", api_key)) {
        Ok(res) => res.json().unwrap_or(Value::Null),
        Err(e) => return Err(PollingGagal::transport(e.message)),
    };

    let status = status_poll(&payload);
    let normalized = status.to_lowercase();
    let data = payload.get("data").cloned().unwrap_or(Value::Null);

    if normalized == "success" {
        let result = data.get("result").cloned().unwrap_or(Value::Null);
        if result
            .get("res_url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .is_none()
        {
            return Err(PollingGagal::sementara(
                "HD video selesai tetapi url hasil tidak ditemukan".to_string(),
            ));
        }
        let mut out = Map::new();
        for kunci in ["taskId", "createdAt"] {
            if let Some(v) = data.get(kunci) {
                out.insert(kunci.to_string(), v.clone());
            }
        }
        // Field `result` menimpa kunci di atas bila namanya sama.
        if let Some(obj) = result.as_object() {
            for (k, v) in obj {
                out.insert(k.clone(), v.clone());
            }
        }
        return Ok((Value::Object(out), payload));
    }

    if GAGAL.contains(&normalized.as_str()) {
        return Err(PollingGagal::terminal(
            pesan_teks(payload.get("message"))
                .or_else(|| pesan_teks(data.get("message")))
                .unwrap_or_else(|| format!("HD video gagal dengan status {status}")),
        ));
    }

    if payload.get("status").and_then(Value::as_bool) != Some(true)
        && !PENDING.contains(&normalized.as_str())
    {
        return Err(PollingGagal::terminal(
            pesan_teks(payload.get("message"))
                .unwrap_or_else(|| "Polling HD video gagal".to_string()),
        ));
    }

    Ok((Value::Null, payload))
}

/// Rangkai pembuatan task, polling, dan penggabungan hasil.
///
/// `video` berupa byte; `None` menghasilkan error. `filename` `None` atau
/// kosong memakai nama bawaan `hdvid-<uuid>.mp4`.
pub fn video_enhancer(
    http: &dyn HttpGet,
    video: Option<&[u8]>,
    filename: Option<&str>,
    api_key: &str,
    poll_interval_ms: u64,
    timeout_ms: u64,
) -> Result<Value, HttpError> {
    let Some(video) = video else {
        return Err(HttpError {
            message: "video is required".to_string(),
        });
    };
    let safe_name = match filename.filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => format!("hdvid-{}.mp4", uuid_v4()),
    };

    let task = create_enhance_task(http, &safe_name, video, api_key)?;
    let poll_url = task
        .get("pollUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| HttpError {
            message: "Gagal membuat task HD video".to_string(),
        })?
        .to_string();
    let result = poll_enhance_task(http, &poll_url, api_key, poll_interval_ms, timeout_ms, 5)?;

    let mut out = Map::new();
    for kunci in ["taskId", "pollUrl", "createdAt"] {
        if let Some(v) = task.get(kunci) {
            out.insert(kunci.to_string(), v.clone());
        }
    }
    if let Some(obj) = result.as_object() {
        for (k, v) in obj {
            out.insert(k.clone(), v.clone());
        }
    }
    // Sertakan resultUrl hanya bila res_url ada.
    if let Some(v) = result.get("res_url") {
        out.insert("resultUrl".to_string(), v.clone());
    }
    Ok(Value::Object(out))
}

/// Basename POSIX: garis miring di ujung diabaikan.
fn basename(jalur: &str) -> String {
    let mut s = jalur;
    while s.len() > 1 && s.ends_with('/') {
        s = &s[..s.len() - 1];
    }
    if s == "/" {
        return String::new();
    }
    match s.rfind('/') {
        Some(i) => s[i + 1..].to_string(),
        None => s.to_string(),
    }
}

/// MIME untuk berkas video; ekstensi lain menjadi `application/octet-stream`.
fn mime_dari_nama(nama: &str) -> &'static str {
    let ext = nama
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" => "video/mp4",
        "m4v" => "video/x-m4v",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "flv" => "video/x-flv",
        "mpg" | "mpeg" => "video/mpeg",
        "3gp" => "video/3gpp",
        "ogv" => "video/ogg",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::HttpResponse;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    /// Stub `HttpGet` tanpa jaringan: balasan berurutan, balasan terakhir diulang
    /// setelah habis (bikin percobaan polling yang sama terulang).
    #[derive(Debug, Default)]
    struct StubHttp {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: Mutex<VecDeque<(u16, String)>>,
    }

    impl StubHttp {
        fn baru(balasan: Vec<(u16, &str)>) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: Mutex::new(
                    balasan
                        .into_iter()
                        .map(|(s, b)| (s, b.to_string()))
                        .collect(),
                ),
            }
        }
    }

    impl HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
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
            _parts: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            let (status, body) = {
                let mut q = self.balasan.lock().unwrap();
                if q.len() > 1 {
                    q.pop_front().unwrap()
                } else {
                    q.front().cloned().unwrap_or_default()
                }
            };
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: std::sync::Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    fn cari<'a>(p: &'a HttpCall, nama: &str) -> Option<&'a str> {
        p.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.as_str())
    }

    /// Status polling dibaca dari `payload.data.status`.
    const SUKSES: &str = r#"{"status":true,"data":{"taskId":"t1","createdAt":"2024-01-01",
        "status":"success",
        "pollUrl":"https://fgsi.dpdns.org/api/poll/t1",
        "result":{"res_url":"https://cdn/hasil.mp4","durasi":"12s"}}}"#;

    #[test]
    fn create_task_mengirim_multipart_dengan_basename_dan_mime() {
        let http = StubHttp::baru(vec![(
            200,
            r#"{"status":true,"data":{"taskId":"t1","createdAt":"2024-01-01",
                "pollUrl":"https://fgsi/poll/t1"}}"#,
        )]);
        let hasil =
            create_enhance_task(&http, "/tmp/vid/klip.mp4", &[1u8, 2, 3], "kunci-rahasia").unwrap();
        assert_eq!(hasil["taskId"], "t1");
        assert_eq!(hasil["pollUrl"], "https://fgsi/poll/t1");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Post);
        assert_eq!(p[0].url, API_URL);
        let Some(HttpBody::Multipart(parts)) = &p[0].body else {
            panic!("body bukan multipart: {:?}", p[0].body);
        };
        assert_eq!(parts.len(), 1, "tidak ada part field lain");
        assert_eq!(parts[0].name, "file");
        assert_eq!(parts[0].file_name.as_deref(), Some("klip.mp4"));
        assert_eq!(parts[0].mimetype.as_deref(), Some("video/mp4"));
        assert_eq!(parts[0].body.bytes(), &[1u8, 2, 3][..]);
        assert_eq!(cari(&p[0], "apikey"), Some("kunci-rahasia"));
    }

    #[test]
    fn create_task_gagal_memakai_pesan_api_lalu_bawaan() {
        let dari_api = StubHttp::baru(vec![(
            200,
            r#"{"status":false,"message":"File terlalu besar"}"#,
        )]);
        assert_eq!(
            create_enhance_task(&dari_api, "a.mp4", &[1], "k")
                .unwrap_err()
                .message,
            "File terlalu besar"
        );

        let bawaan = StubHttp::baru(vec![(200, r#"{"status":true}"#)]);
        assert_eq!(
            create_enhance_task(&bawaan, "a.mp4", &[1], "k")
                .unwrap_err()
                .message,
            "Gagal membuat task HD video"
        );
    }

    #[test]
    fn kunci_tidak_ada_tidak_masuk_hasil_create_task() {
        let http = StubHttp::baru(vec![(
            200,
            r#"{"status":true,"data":{"pollUrl":"https://fgsi/poll/x"}}"#,
        )]);
        let hasil = create_enhance_task(&http, "a.mp4", &[1], "k").unwrap();
        let obj = hasil.as_object().unwrap();
        assert_eq!(obj.len(), 1, "{hasil}");
        assert_eq!(obj["pollUrl"], "https://fgsi/poll/x");
    }

    #[test]
    fn polling_berhenti_di_status_pending_lalu_sukses() {
        let http = StubHttp::baru(vec![
            (200, r#"{"status":true,"data":{"status":"pending"}}"#),
            (200, SUKSES),
        ]);
        let hasil = poll_enhance_task(&http, "https://fgsi/poll/t1", "k", 0, 60_000, 5).unwrap();
        assert_eq!(hasil["taskId"], "t1");
        assert_eq!(hasil["res_url"], "https://cdn/hasil.mp4");
        assert_eq!(hasil["durasi"], "12s");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Get);
        assert_eq!(p[0].url, "https://fgsi/poll/t1");
        assert_eq!(cari(&p[0], "apikey"), Some("k"));
    }

    #[test]
    fn status_gagal_langsung_melempar_tanpa_menghitung_transient() {
        for status in ["failed", "error", "cancelled", "canceled"] {
            let http = StubHttp::baru(vec![(
                200,
                &format!(r#"{{"status":true,"data":{{"status":"{status}"}}}}"#),
            )]);
            let err = poll_enhance_task(&http, "u", "k", 0, 60_000, 5).unwrap_err();
            assert_eq!(
                err.message,
                format!("HD video gagal dengan status {status}")
            );
            assert_eq!(
                http.permintaan.lock().unwrap().len(),
                1,
                "terminal tidak diulang: {status}"
            );
        }
    }

    #[test]
    fn pesan_terminal_mengutamakan_pesan_api() {
        let http = StubHttp::baru(vec![(
            200,
            r#"{"status":true,"message":"dana habis","data":{"status":"failed","message":"kurang"}}"#,
        )]);
        assert_eq!(
            poll_enhance_task(&http, "u", "k", 0, 60_000, 5)
                .unwrap_err()
                .message,
            "dana habis"
        );
    }

    #[test]
    fn tanpa_status_luar_daftar_pending_jadi_terminal_default() {
        let http = StubHttp::baru(vec![(200, r#"{"data":{"status":"unknown"}}"#)]);
        assert_eq!(
            poll_enhance_task(&http, "u", "k", 0, 60_000, 5)
                .unwrap_err()
                .message,
            "Polling HD video gagal"
        );
    }

    #[test]
    fn url_hilang_saat_sukses_dihitung_sampai_batas_transient() {
        let http = StubHttp::baru(vec![(
            200,
            r#"{"status":true,"data":{"status":"success","result":{}}}"#,
        )]);
        let err = poll_enhance_task(&http, "u", "k", 0, 60_000, 3).unwrap_err();
        assert_eq!(
            err.message,
            "HD video selesai tetapi url hasil tidak ditemukan"
        );
        assert_eq!(http.permintaan.lock().unwrap().len(), 3);
    }

    #[test]
    fn kegagalan_transport_sampai_batas_baru_keluar() {
        #[derive(Debug, Default)]
        struct Offline;
        impl HttpGet for Offline {
            fn get(&self, _u: &str) -> Result<HttpResponse, HttpError> {
                unreachable!("tidak dipakai")
            }
            fn post_json(&self, _u: &str, _b: &Value) -> Result<HttpResponse, HttpError> {
                unreachable!("tidak dipakai")
            }
            fn post_form(&self, _u: &str, _f: &str) -> Result<HttpResponse, HttpError> {
                unreachable!("tidak dipakai")
            }
            fn post_multipart(
                &self,
                _u: &str,
                _p: &[(&str, HttpBody)],
            ) -> Result<HttpResponse, HttpError> {
                unreachable!("tidak dipakai")
            }
            fn call(&self, _r: &HttpCall) -> Result<HttpResponse, HttpError> {
                Err(HttpError {
                    message: "ECONNREFUSED".to_string(),
                })
            }
        }
        let err = poll_enhance_task(&Offline, "u", "k", 0, 60_000, 2).unwrap_err();
        assert_eq!(err.message, "ECONNREFUSED");
    }

    #[test]
    fn batas_waktu_memakai_pesan_payload_terakhir() {
        // `timeout_ms: 0` membuat loop tidak pernah berjalan.
        let http = StubHttp::baru(vec![(
            200,
            r#"{"status":true,"data":{"status":"pending"}}"#,
        )]);
        let err = poll_enhance_task(&http, "u", "k", 0, 0, 5).unwrap_err();
        assert_eq!(err.message, "Timeout menunggu hasil HD video");
        assert!(http.permintaan.lock().unwrap().is_empty());
    }

    #[test]
    fn video_enhancer_menggabungkan_task_poll_dan_result_url() {
        let http = StubHttp::baru(vec![
            (
                200,
                r#"{"status":true,"data":{"taskId":"t1","createdAt":"2024-01-01",
                    "pollUrl":"https://fgsi/poll/t1"}}"#,
            ),
            (200, SUKSES),
        ]);
        // Batas waktu pendek supaya fixture yang salah bentuk cepat gagal, bukan
        // berputar sampai proses dibunuh.
        let hasil = video_enhancer(&http, Some(&[7u8, 8]), None, "kunci", 0, 2_000).unwrap();
        assert_eq!(hasil["taskId"], "t1");
        assert_eq!(hasil["pollUrl"], "https://fgsi/poll/t1");
        assert_eq!(hasil["createdAt"], "2024-01-01");
        assert_eq!(hasil["res_url"], "https://cdn/hasil.mp4");
        assert_eq!(hasil["resultUrl"], "https://cdn/hasil.mp4");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 2);
        let Some(HttpBody::Multipart(parts)) = &p[0].body else {
            panic!("unggahan harus multipart");
        };
        // Nama bawaan `hdvid-<uuid>.mp4` — bentuknya, bukan nilainya.
        let nama = parts[0].file_name.clone().unwrap();
        assert!(
            nama.starts_with("hdvid-") && nama.ends_with(".mp4"),
            "{nama}"
        );
        assert_eq!(nama.len(), "hdvid-".len() + 36 + ".mp4".len());
    }

    #[test]
    fn filename_kosong_jatuh_ke_nama_bawaan() {
        let http = StubHttp::baru(vec![(200, SUKSES), (200, SUKSES)]);
        video_enhancer(&http, Some(&[1]), Some(""), "k", 0, 60_000).unwrap();
        let p = http.permintaan.lock().unwrap();
        let Some(HttpBody::Multipart(parts)) = &p[0].body else {
            panic!("unggahan harus multipart")
        };
        assert!(parts[0].file_name.as_deref().unwrap().starts_with("hdvid-"));
    }

    #[test]
    fn tanpa_video_melempar_error_tanpa_request() {
        let http = StubHttp::baru(vec![(200, SUKSES)]);
        let err = video_enhancer(&http, None, None, "k", 0, 60_000).unwrap_err();
        assert_eq!(err.message, "video is required");
        assert!(http.permintaan.lock().unwrap().is_empty());
    }

    #[test]
    fn basename_dan_mime_dari_nama_berkas() {
        assert_eq!(basename("/tmp/a/b.mp4"), "b.mp4");
        assert_eq!(basename("b.mp4"), "b.mp4");
        assert_eq!(basename("/tmp/a/b/"), "b");
        assert_eq!(basename("/"), "");
        assert_eq!(mime_dari_nama("a.MP4"), "video/mp4");
        assert_eq!(mime_dari_nama("a.mov"), "video/quicktime");
        assert_eq!(mime_dari_nama("a.unknownext"), "application/octet-stream");
    }

    #[test]
    fn api_key_kosong_tetap_dikirim_sebagai_header() {
        let http = StubHttp::baru(vec![(
            200,
            r#"{"status":true,"data":{"pollUrl":"https://fgsi/poll/x"}}"#,
        )]);
        create_enhance_task(&http, "a.mp4", &[1], "").unwrap();
        let p = http.permintaan.lock().unwrap();
        assert_eq!(cari(&p[0], "apikey"), Some(""));
    }
}
