//! Penajam video lewat `api.unwatermark.ai`: minta URL upload, PUT berkas ke
//! signed URL, buat job, lalu polling sampai selesai.
//!
//! Semua permintaan memakai `.terima_semua_status()` agar body respons 4xx/5xx
//! tetap bisa dibaca. Body yang bukan JSON dipertahankan sebagai string mentah
//! untuk pesan galat. Multipart memakai field biasa tanpa filename; boundary
//! dibuat klien HTTP. `wait_job` mencoba sampai 80 kali dengan jeda 5 detik.
//! Fungsi menerima path berkas dan membaca isinya sendiri.

use std::time::Duration;

use oktz_plugin_api::{HttpCall, HttpError, HttpGet, HttpResponse, MultipartPart};
use serde_json::{Map, Value};

use crate::common::field;

const API: &str = "https://api.unwatermark.ai";
const WEB: &str = "https://unblurimage.ai";

/// Resolusi hasil yang diminta.
const RESOLUTION: &str = "2k";
/// Penanda mode preview.
const IS_PREVIEW: &str = "false";

const UA: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.0.0 Mobile Safari/537.36";

/// Unggah video dari `file_path`, buat job penajam, dan tunggu hasilnya.
pub fn video_enhancer(http: &dyn HttpGet, file_path: &str) -> Result<Value, HttpError> {
    let stat = std::fs::metadata(file_path).map_err(|_| HttpError {
        message: format!("File tidak ditemukan: {file_path}"),
    })?;
    let data = std::fs::read(file_path).map_err(|e| HttpError {
        message: e.to_string(),
    })?;

    let upload = create_upload_url(http, file_path)?;
    let Some(signed_url) = upload.get("url").and_then(Value::as_str) else {
        return Err(HttpError {
            message: "Gagal ambil upload url: respons tidak punya result.url".to_string(),
        });
    };
    let signed_url = signed_url.to_string();
    let public_url = clean_public_url(&signed_url);

    let put = put_file(
        http,
        &signed_url,
        &data,
        ext_to_mime(file_path),
        stat.len() as usize,
    )?;
    if put.status >= 400 {
        return Err(HttpError {
            message: format!(
                "Upload file gagal HTTP {}: {}",
                put.status,
                body_text_display(&put)
            ),
        });
    }

    let job = create_job(http, &public_url)?;
    let job_id = field(&job, "job_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| HttpError {
            message: "Gagal create job: respons tidak punya result.job_id".to_string(),
        })?
        .to_string();
    let done = wait_job(http, &job_id)?;

    let result_url = field(&done, "result.output_url")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("")
        .to_string();

    let mut out = Map::new();
    out.insert("jobId".to_string(), Value::String(job_id));
    out.insert("resultUrl".to_string(), Value::String(result_url));
    Ok(Value::Object(out))
}

/// Minta URL upload video berdasarkan nama berkas.
fn create_upload_url(http: &dyn HttpGet, file_path: &str) -> Result<Value, HttpError> {
    let nama = std::path::Path::new(file_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");

    let res = post_form(
        http,
        "/api/web/common/upload/video",
        &[("video_file_name", nama)],
    )?;

    let body = body_json(&res);

    let code_ok = field(&body, "code").and_then(Value::as_i64) == Some(100000);
    if res.status >= 400 || !code_ok {
        return Err(HttpError {
            message: format!("Gagal ambil upload url: {}", body_json_display(&res)),
        });
    }
    Ok(field(&body, "result").cloned().unwrap_or(Value::Null))
}

/// Buat job penajam untuk URL video publik.
fn create_job(http: &dyn HttpGet, original_video_url: &str) -> Result<Value, HttpError> {
    let res = post_form(
        http,
        "/api/web/unblurimage/v1/video-enhancer/create-job",
        &[
            ("original_video_url", original_video_url),
            ("resolution", RESOLUTION),
            ("is_preview", IS_PREVIEW),
        ],
    )?;

    let body = body_json(&res);

    let ada_job = field(&body, "result.job_id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    if res.status >= 400 || !ada_job {
        return Err(HttpError {
            message: format!("Gagal create job: {}", body_json_display(&res)),
        });
    }
    Ok(field(&body, "result").cloned().unwrap_or(Value::Null))
}

/// Polling status job sampai ada `output_url` atau `status == 1`.
fn wait_job(http: &dyn HttpGet, job_id: &str) -> Result<Value, HttpError> {
    let max_try = 80;
    let delay_ms = 5000;
    let mut last = Value::Null;

    for _ in 1..=max_try {
        let res = get_json(
            http,
            &format!("/api/web/unblurimage/v1/video-enhancer/get-job/{job_id}"),
        )?;
        let data = body_json(&res);
        last = data.clone();

        if let Some(output) = field(&data, "result.output_url").and_then(Value::as_array)
            && !output.is_empty()
        {
            return Ok(data);
        }
        if field(&data, "result.status").and_then(Value::as_i64) == Some(1) {
            return Ok(data);
        }
        std::thread::sleep(Duration::from_millis(delay_ms));
    }

    Err(HttpError {
        message: format!(
            "Job belum selesai: {}",
            serde_json::to_string(&last).unwrap_or_default()
        ),
    })
}

/// POST multipart field ke endpoint API.
fn post_form(
    http: &dyn HttpGet,
    endpoint: &str,
    fields: &[(&str, &str)],
) -> Result<HttpResponse, HttpError> {
    let parts: Vec<MultipartPart> = fields
        .iter()
        .map(|(k, v)| MultipartPart::field(*k, *v))
        .collect();
    let call = base_headers(
        HttpCall::post(format!("{API}{endpoint}"))
            .multipart(parts)
            .terima_semua_status(),
    );
    http.call(&call)
}

/// GET JSON dari endpoint API.
fn get_json(http: &dyn HttpGet, endpoint: &str) -> Result<HttpResponse, HttpError> {
    let call = base_headers(HttpCall::get(format!("{API}{endpoint}")).terima_semua_status())
        .header("content-type", "application/json; charset=UTF-8");
    http.call(&call)
}

/// PUT body biner mentah ke signed URL tanpa header dasar API.
fn put_file(
    http: &dyn HttpGet,
    upload_url: &str,
    data: &[u8],
    mime: &str,
    size: usize,
) -> Result<HttpResponse, HttpError> {
    let call = HttpCall::put(upload_url)
        .header("content-type", mime)
        .header("content-length", size.to_string())
        .terima_semua_status()
        .raw(data.to_vec(), mime);
    http.call(&call)
}

/// Pasang header dasar API.
fn base_headers(call: HttpCall) -> HttpCall {
    call.header("accept", "*/*")
        .header("origin", WEB)
        .header("referer", format!("{WEB}/"))
        .header("user-agent", UA)
        .header("product-code", "067003")
        .header("product-serial", random_product_serial())
        .header("x-request-id", uuid_v4())
        .header("sec-ch-ua-platform", r#""Android""#)
        .header(
            "sec-ch-ua",
            r#""Google Chrome";v="147", "Not.A/Brand";v="8", "Chromium";v="147""#,
        )
        .header("sec-ch-ua-mobile", "?1")
}

/// Serial produk acak enam karakter huruf kecil/angka.
fn random_product_serial() -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    (0..6)
        .map(|_| CHARS[rand::random_range(0..CHARS.len())] as char)
        .collect()
}

/// UUID v4 huruf kecil untuk header `x-request-id`.
fn uuid_v4() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// Buang query string setelah `?`.
fn clean_public_url(url: &str) -> String {
    url.split_once('?').map_or(url, |(a, _)| a).to_string()
}

/// MIME untuk empat ekstensi video; lainnya `application/octet-stream`.
fn ext_to_mime(file: &str) -> &'static str {
    let ext = std::path::Path::new(file)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    match ext.as_str() {
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        _ => "application/octet-stream",
    }
}

/// Body respons sebagai JSON bila valid, selain itu string mentah.
fn body_json(res: &HttpResponse) -> Value {
    match res.json() {
        Some(v) => v,
        None => Value::String(res.text()),
    }
}

/// Representasi JSON body untuk pesan galat; string ikut diberi tanda kutip.
fn body_json_display(res: &HttpResponse) -> String {
    serde_json::to_string(&body_json(res)).unwrap_or_default()
}

/// Representasi body untuk pesan galat unggahan: string mentah tanpa tanda
/// kutip, nilai lain sebagai JSON.
fn body_text_display(res: &HttpResponse) -> String {
    match body_json(res) {
        Value::String(s) => s,
        other => serde_json::to_string(&other).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::HttpBody;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Stub {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: Mutex<VecDeque<(u16, String)>>,
        dipakai: Mutex<usize>,
    }

    impl Stub {
        fn baru(balasan: Vec<(u16, String)>) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: Mutex::new(VecDeque::from(balasan)),
                dipakai: Mutex::new(0),
            }
        }
    }

    impl HttpGet for Stub {
        fn get(&self, _url: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_json(&self, _u: &str, _b: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_form(&self, _u: &str, _f: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_multipart(
            &self,
            _u: &str,
            _p: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            let mut dipakai = self.dipakai.lock().unwrap();
            let balasan = self.balasan.lock().unwrap();
            let i = (*dipakai).min(balasan.len().saturating_sub(1));
            *dipakai += 1;
            let (status, body) = balasan[i].clone();
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    fn cari_header<'a>(req: &'a HttpCall, nama: &str) -> Option<&'a str> {
        req.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.as_str())
    }

    fn berkas_sementara(nama: &str, isi: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("oktz-hdvid2-{}-{nama}", std::process::id()));
        std::fs::write(&p, isi).unwrap();
        p
    }

    #[test]
    fn alur_lengkap_mengirim_multipart_put_dan_polling() {
        let path = berkas_sementara("klip.mp4", &[1u8, 2, 3, 4]);
        // Urutan balasan: upload url, PUT, create-job, get-job.
        let http = Stub::baru(vec![
            (
                200,
                r#"{"code":100000,"result":{"url":"https://cdn/x/v.mp4?sig=abc"}}"#.to_string(),
            ),
            // Balasan PUT dari signed URL: body kosong, yang penting statusnya.
            (200, String::new()),
            (
                200,
                r#"{"code":100000,"result":{"job_id":"job-7"}}"#.to_string(),
            ),
            (
                200,
                r#"{"code":100000,"result":{"status":1,"output_url":["https://cdn/out.mp4"]}}"#
                    .to_string(),
            ),
        ]);
        let hasil = video_enhancer(&http, path.to_str().unwrap()).unwrap();
        assert_eq!(hasil["jobId"], "job-7");
        assert_eq!(hasil["resultUrl"], "https://cdn/out.mp4");
        let _ = std::fs::remove_file(&path);

        let p = http.permintaan.lock().unwrap();
        assert_eq!(
            p.len(),
            4,
            "empat permintaan: upload, put, create-job, get-job"
        );

        // 1) POST multipart upload, satu field, tanpa `filename`.
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Post);
        assert_eq!(
            p[0].url,
            "https://api.unwatermark.ai/api/web/common/upload/video"
        );
        let Some(HttpBody::Multipart(parts)) = &p[0].body else {
            panic!("body bukan multipart");
        };
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].name, "video_file_name");
        assert_eq!(parts[0].file_name, None, "bukan part berkas");
        let nama_terkirim = String::from_utf8_lossy(parts[0].body.bytes()).to_string();
        assert!(
            nama_terkirim.starts_with("oktz-hdvid2-") && nama_terkirim.ends_with("klip.mp4"),
            "path.basename, bukan path penuh: {nama_terkirim}"
        );

        // 2) PUT biner ke signed URL lengkap dengan query, sebelum create-job.
        assert_eq!(p[1].method, oktz_plugin_api::HttpMethod::Put);
        assert_eq!(p[1].url, "https://cdn/x/v.mp4?sig=abc");
        assert_eq!(cari_header(&p[1], "content-type"), Some("video/mp4"));
        assert_eq!(cari_header(&p[1], "content-length"), Some("4"));
        assert_eq!(p[1].body.as_ref().unwrap().bytes(), &[1u8, 2, 3, 4][..]);

        // 3) POST multipart create-job, tiga field berurutan; query URL sudah dibuang.
        assert_eq!(
            p[2].url,
            "https://api.unwatermark.ai/api/web/unblurimage/v1/video-enhancer/create-job"
        );
        let Some(HttpBody::Multipart(parts)) = &p[2].body else {
            panic!("body bukan multipart");
        };
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0].name, "original_video_url");
        assert_eq!(parts[0].body.bytes(), b"https://cdn/x/v.mp4");
        assert_eq!(parts[1].body.bytes(), b"2k");
        assert_eq!(parts[2].body.bytes(), b"false");

        // 4) GET polling dengan job_id dari create-job.
        assert_eq!(p[3].method, oktz_plugin_api::HttpMethod::Get);
        assert_eq!(
            p[3].url,
            "https://api.unwatermark.ai/api/web/unblurimage/v1/video-enhancer/get-job/job-7"
        );

        // Semua permintaan menerima status 4xx/5xx.
        assert!(p.iter().all(|c| c.terima_semua_status));

        // Header `baseHeaders` hanya di POST/GET; PUT punya dua header sendiri.
        let h = &p[0];
        assert_eq!(cari_header(h, "origin"), Some("https://unblurimage.ai"));
        assert_eq!(cari_header(h, "referer"), Some("https://unblurimage.ai/"));
        assert_eq!(cari_header(h, "accept"), Some("*/*"));
        assert_eq!(cari_header(h, "product-code"), Some("067003"));
        assert_eq!(cari_header(h, "sec-ch-ua-mobile"), Some("?1"));
        assert_eq!(
            cari_header(h, "sec-ch-ua"),
            Some(r#""Google Chrome";v="147", "Not.A/Brand";v="8", "Chromium";v="147""#)
        );
        let serial = cari_header(h, "product-serial").unwrap();
        assert_eq!(serial.len(), 6);
        assert!(serial.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_eq!(cari_header(&p[1], "x-request-id"), None);
    }

    #[test]
    fn job_yang_sudah_selesai_tidak_perlu_menunggu() {
        // `output_url` terisi di percobaan pertama, jadi tidak ada yang perlu
        // ditidurkan — test tetap cepat.
        let path = berkas_sementara("cepat.mp4", &[0]);
        // Empat balasan: upload url, PUT, create-job, get-job.
        let http = Stub::baru(vec![
            (
                200,
                r#"{"code":100000,"result":{"url":"https://cdn/v.mp4"}}"#.to_string(),
            ),
            (200, String::new()),
            (
                200,
                r#"{"code":100000,"result":{"job_id":"j1"}}"#.to_string(),
            ),
            (
                200,
                r#"{"code":100000,"result":{"output_url":["https://cdn/o1.mp4"]}}"#.to_string(),
            ),
        ]);
        let hasil = video_enhancer(&http, path.to_str().unwrap()).unwrap();
        assert_eq!(hasil["jobId"], "j1");
        assert_eq!(hasil["resultUrl"], "https://cdn/o1.mp4");
        assert_eq!(http.permintaan.lock().unwrap().len(), 4);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn code_upload_bukan_100000_melempar_dengan_pesan_upload() {
        let path = berkas_sementara("a.mp4", &[0]);
        let http = Stub::baru(vec![(200, r#"{"code":1,"msg":"no"}"#.to_string())]);
        let galat = video_enhancer(&http, path.to_str().unwrap()).unwrap_err();
        assert_eq!(
            galat.message,
            r#"Gagal ambil upload url: {"code":1,"msg":"no"}"#
        );
        assert_eq!(http.permintaan.lock().unwrap().len(), 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn status_400_dibaca_bukan_dilempar_klien() {
        let path = berkas_semporary("b.mp4", &[0]);
        let http = Stub::baru(vec![(400, r#"{"code":1}"#.to_string())]);
        let galat = video_enhancer(&http, path.as_str()).unwrap_err();
        assert_eq!(
            galat.message, r#"Gagal ambil upload url: {"code":1}"#,
            "status 400 bukan error transport, tapi memicu pesan upload"
        );
        let _ = std::fs::remove_file(&path);
    }

    fn berkas_semporary(nama: &str, isi: &[u8]) -> String {
        berkas_sementara(nama, isi).to_str().unwrap().to_string()
    }

    #[test]
    fn put_gagal_memberi_pesanan_dengan_status_http() {
        let path = berkas_sementara("c.mp4", &[7, 7]);
        let http = Stub::baru(vec![
            (
                200,
                r#"{"code":100000,"result":{"url":"https://cdn/v.mp4?x=1"}}"#.to_string(),
            ),
            (500, "server meltdown".to_string()),
        ]);
        let galat = video_enhancer(&http, path.to_str().unwrap()).unwrap_err();
        assert_eq!(
            galat.message, "Upload file gagal HTTP 500: server meltdown",
            "body non-JSON dipakai sebagai string mentah"
        );

        // Body JSON ditampilkan sebagai objek JSON utuh.
        let http = Stub::baru(vec![
            (
                200,
                r#"{"code":100000,"result":{"url":"https://cdn/v.mp4"}}"#.to_string(),
            ),
            (503, r#"{"message":"server meltdown"}"#.to_string()),
        ]);
        let galat = video_enhancer(&http, path.to_str().unwrap()).unwrap_err();
        assert_eq!(
            galat.message,
            r#"Upload file gagal HTTP 503: {"message":"server meltdown"}"#
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn create_job_tanpa_job_id_melempar_pesan_create_job() {
        let path = berkas_sementara("d.mp4", &[1]);
        let http = Stub::baru(vec![
            (
                200,
                r#"{"code":100000,"result":{"url":"https://cdn/v.mp4"}}"#.to_string(),
            ),
            (200, String::new()),
            (200, r#"{"code":100000,"result":{}}"#.to_string()),
        ]);
        let galat = video_enhancer(&http, path.to_str().unwrap()).unwrap_err();
        assert_eq!(
            galat.message,
            r#"Gagal create job: {"code":100000,"result":{}}"#
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn file_tidak_ada_melempar_sebelum_permintaan_apa_pun() {
        let http = Stub::baru(vec![]);
        let galat = video_enhancer(&http, "/tmp/oktz-hilang-hdvid2/zz.mp4").unwrap_err();
        assert_eq!(
            galat.message,
            "File tidak ditemukan: /tmp/oktz-hilang-hdvid2/zz.mp4"
        );
        assert!(http.permintaan.lock().unwrap().is_empty());
    }

    #[test]
    fn helper_url_mime_serial_dan_uuid() {
        assert_eq!(
            clean_public_url("https://a/b.mp4?sig=1&x=2"),
            "https://a/b.mp4"
        );
        assert_eq!(clean_public_url("https://a/b.mp4"), "https://a/b.mp4");
        assert_eq!(clean_public_url("?x=1"), "");
        assert_eq!(ext_to_mime("/x/A.MP4"), "video/mp4");
        assert_eq!(ext_to_mime("a.mov"), "video/quicktime");
        assert_eq!(ext_to_mime("a.webm"), "video/webm");
        assert_eq!(ext_to_mime("a.mkv"), "video/x-matroska");
        assert_eq!(ext_to_mime("a.avi"), "application/octet-stream");
        assert_eq!(ext_to_mime("tanpa-ekstensi"), "application/octet-stream");
        // Serial hanya huruf kecil dan angka.
        let s = random_product_serial();
        assert!(
            s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        );
        let u = uuid_v4();
        assert_eq!(u.len(), 36);
        assert_eq!(u.as_bytes()[14], b'4', "versi UUID v4: {u}");
    }
}
