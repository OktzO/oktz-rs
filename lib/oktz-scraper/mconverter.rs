//! Konversi berkas lewat `mconverter.eu`: init session, unggah bertahap 10 MB,
//! lalu polling sampai selesai.
//!
//! - Header AJAX tetap (User-Agent, Origin, Referer, X-Requested-With) untuk
//!   endpoint AJAX; GET beranda tidak mengirim `X-Requested-With`.
//! - Unggah pertama 1 byte, lalu potongan 10 MB mulai byte 1. Respons dengan
//!   `awaiting_chunks` false menghentikan unggahan bertahap.
//! - Polling maksimal 100 kali dengan jeda 2 detik antar percobaan. Status
//!   `"error"` memakai `error_data.error_reason` (fallback `"Unknown error"`),
//!   `"finished"` mengembalikan URL unduhan.
//! - Kegagalan setelah berkas ditemukan dikembalikan sebagai
//!   `{ error: pesan }`; berkas tidak ada mengembalikan `{ error: "File tidak ada" }`
//!   tanpa request jaringan.
//! - Cookie disimpan per nama (nilai terakhir menimpa), dikirim sebagai satu
//!   header ke semua permintaan scraper ini.
//! - Sesi diinisialisasi per panggilan karena crate tidak menyimpan state
//!   global.
//! - Seluruh isi berkas dibaca ke memori sebelum dipecah menjadi potongan.
//! - Urutan target memakai perbandingan huruf-kecil lalu huruf-asing sebagai
//!   pemutus seri.

use std::sync::Arc;

use oktz_plugin_api::{HttpBody, HttpCall, HttpError, HttpGet, HttpResponse, MultipartPart};
use serde_json::{Map, Value, json};

use crate::common::field;

const BASE_URL: &str = "https://mconverter.eu";
const HOME: &str = "https://mconverter.eu/";
const UPLOAD: &str = "/cf_nocache/ajax/upload.php";
const PROGRESS: &str = "/cf_nocache/ajax/check_progress.php";
const GET_TARGETS: &str = "/cf_nocache/ajax/get_targets.php";
const DOWNLOAD: &str = "/cf_nocache/ajax/download.php";

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36";

const CHUNK_SIZE: u64 = 10 * 1024 * 1024;
const PERCOBAAN: u32 = 100;

/// Cookie jar per nama.
#[derive(Debug, Default)]
struct CookieSederhana {
    pasangan: Vec<(String, String)>,
}

impl CookieSederhana {
    /// Serap seluruh header `set-cookie` dari satu respons.
    fn serap(&mut self, res: &HttpResponse) {
        for (nama, nilai) in &res.headers {
            if !nama.eq_ignore_ascii_case("set-cookie") {
                continue;
            }
            let pasangan = nilai.split(';').next().unwrap_or("").trim();
            let Some((k, v)) = pasangan.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim().to_string(), v.trim().to_string());
            match self.pasangan.iter_mut().find(|(nama, _)| *nama == k) {
                Some(slot) => slot.1 = v,
                None => self.pasangan.push((k, v)),
            }
        }
    }

    /// Nilai header `cookie`, atau `None` kalau jar masih kosong.
    fn header(&self) -> Option<String> {
        if self.pasangan.is_empty() {
            return None;
        }
        Some(
            self.pasangan
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }
}

/// Header yang dikirim ke setiap endpoint AJAX.
fn header_ajax(req: HttpCall, jar: &CookieSederhana) -> HttpCall {
    let req = req
        .header("User-Agent", UA)
        .header("Origin", BASE_URL)
        .header("Referer", HOME)
        .header("X-Requested-With", "XMLHttpRequest");
    match jar.header() {
        Some(k) => req.header("cookie", k),
        None => req,
    }
}

/// Encode `application/x-www-form-urlencoded`: spasi menjadi `+`, hanya
/// `*-._` dan alfanumerik yang dibiarkan.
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

/// Ambil beranda untuk cookie sesi; kegagalan jaringan diabaikan.
fn init_session(http: &dyn HttpGet, jar: &mut CookieSederhana) {
    let req = HttpCall::get(HOME)
        .header("User-Agent", UA)
        .header("Origin", BASE_URL)
        .header("Referer", HOME)
        .header(
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .header("Sec-Fetch-Mode", "navigate");
    if let Ok(res) = http.call(&req) {
        jar.serap(&res);
    }
}

/// MIME berdasarkan ekstensi terakhir (huruf kecil); `None` kalau tidak dikenal.
fn mime_lookup(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?.to_lowercase();
    Some(match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "pdf" => "application/pdf",
        "psd" => "image/vnd.adobe.photoshop",
        "ai" | "eps" | "ps" => "application/postscript",
        "mp3" => "audio/mpeg",
        "m4a" | "aac" => "audio/mp4",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "wma" => "audio/x-ms-wma",
        "mid" => "audio/midi",
        "amv" => "video/amv",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "flv" => "video/x-flv",
        "3gp" | "3gpp" => "video/3gpp",
        "mpeg" | "mpg" => "video/mpeg",
        "tsv" => "text/tab-separated-values",
        "csv" => "text/csv",
        "txt" | "srt" | "sub" | "vtt" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "rtf" => "application/rtf",
        "xml" => "text/xml",
        "epub" => "application/epub+zip",
        "fb2" => "application/x-fictionbook+xml",
        "zip" => "application/zip",
        "rar" => "application/vnd.rar",
        "7z" => "application/x-7z-compressed",
        "gz" => "application/gzip",
        "tar" => "application/x-tar",
        "bz2" => "application/x-bzip2",
        "xz" => "application/x-xz",
        "iso" => "application/x-iso9660-image",
        "jar" => "application/java-archive",
        "apk" => "application/vnd.android.package-archive",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "ipynb" => "application/x-ipynb+json",
        "cab" => "application/vnd.ms-cab-compressed",
        "cbr" | "cbz" => "application/vnd.comicbook+zip",
        "cso" => "application/x-cso",
        _ => return None,
    })
}

/// Komponen terakhir path setelah `/`.
fn basename(p: &str) -> String {
    p.rsplit('/').next().unwrap_or(p).to_string()
}

/// Part multipart berkas tanpa `filename`, dengan mimetype
/// `application/octet-stream`.
fn part_berkas(nama: &str, isi: Vec<u8>) -> MultipartPart {
    MultipartPart {
        name: nama.to_string(),
        file_name: None,
        mimetype: Some("application/octet-stream".to_string()),
        body: HttpBody::Bytes {
            data: Arc::from(isi),
            mimetype: None,
        },
    }
}

/// Urutan target: case-insensitive, lalu case-sensitive sebagai pemutus seri.
fn urut_nama(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// Kumpulkan objek yang punya `name` dan `mime` string tidak kosong dari pohon
/// JSON apa pun. Array diproses berurutan.
fn kumpulkan_target(node: &Value, keluar: &mut Vec<Value>) {
    match node {
        Value::Array(a) => {
            for item in a {
                kumpulkan_target(item, keluar);
            }
        }
        Value::Object(o) => {
            let ada_nama = o
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            let ada_mime = o
                .get("mime")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            if ada_nama && ada_mime {
                keluar.push(node.clone());
            }
            for v in o.values() {
                kumpulkan_target(v, keluar);
            }
        }
        _ => {}
    }
}

/// Daftar format target yang tersedia untuk ekstensi berkas.
///
/// Kegagalan jaringan atau respons tidak valid menghasilkan `Ok([])`.
pub fn get_available_targets(http: &dyn HttpGet, filename: &str) -> Result<Value, HttpError> {
    let mut jar = CookieSederhana::default();
    init_session(http, &mut jar);

    let ext = filename
        .rsplit('.')
        .next()
        .unwrap_or(filename)
        .to_lowercase();

    let res = http.call(
        &header_ajax(HttpCall::post(format!("{BASE_URL}{GET_TARGETS}")), &jar)
            .multipart(vec![MultipartPart::field("extensions", ext.clone())]),
    );

    let Ok(res) = res else {
        return Ok(json!([]));
    };
    jar.serap(&res);

    let mut semua: Vec<Value> = Vec::new();
    if let Some(formats) = res.json().and_then(|d| d.get("formats").cloned()) {
        kumpulkan_target(&formats, &mut semua);
    }

    // Nama kembar menimpa isi tetapi mempertahankan posisi kemunculan pertama.
    let mut unik: Vec<Value> = Vec::new();
    for item in semua {
        let Some(nama) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        match unik
            .iter_mut()
            .find(|s| s.get("name").and_then(Value::as_str) == Some(nama))
        {
            Some(slot) => *slot = item,
            None => unik.push(item),
        }
    }
    unik.sort_by(|a, b| {
        let ka = a.get("name").and_then(Value::as_str).unwrap_or("");
        let kb = b.get("name").and_then(Value::as_str).unwrap_or("");
        urut_nama(ka, kb)
    });

    Ok(Value::Array(unik))
}

/// Konversi berkas lokal ke format target.
///
/// Seluruh isi berkas dibaca ke memori lalu diunggah bertahap. Kegagalan
/// setelah berkas ditemukan dikembalikan sebagai `{ error: pesan }`.
pub fn convert(
    http: &dyn HttpGet,
    input_path: &str,
    target_format: &str,
) -> Result<Value, HttpError> {
    if !std::path::Path::new(input_path).exists() {
        return Ok(json!({ "error": "File tidak ada" }));
    }
    let mut jar = CookieSederhana::default();
    init_session(http, &mut jar);

    match alur(http, input_path, target_format, &mut jar) {
        Ok(v) => Ok(v),
        Err(e) => Ok(json!({ "error": e.message })),
    }
}

/// Badan `convert` tanpa pembungkus error.
fn alur(
    http: &dyn HttpGet,
    input_path: &str,
    target_format: &str,
    jar: &mut CookieSederhana,
) -> Result<Value, HttpError> {
    let isi = std::fs::read(input_path).map_err(|e| HttpError {
        message: e.to_string(),
    })?;
    let ukuran = isi.len() as u64;
    let filename = basename(input_path);
    let mime_type = mime_lookup(input_path).unwrap_or("application/octet-stream");

    let params = format!(
        "target_format={}&total_size={}&source_mime={}&filename={}&abd=false&captcha=",
        encode_form(target_format),
        ukuran,
        encode_form(mime_type),
        encode_form(&filename),
    );
    let res = http.call(
        &header_ajax(HttpCall::post(format!("{BASE_URL}{UPLOAD}?{params}")), jar).multipart(vec![
            part_berkas("file", isi.iter().take(1).copied().collect()),
        ]),
    )?;
    jar.serap(&res);
    let data = res.json().unwrap_or(Value::Null);
    if let Some(error) = data.get("error").filter(|v| !v.is_null()) {
        let pesan = field(error, "message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        return Err(HttpError { message: pesan });
    }
    let token = data
        .get("token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| HttpError {
            message: "Gagal dapet token upload".to_string(),
        })?
        .to_string();

    let mut start_byte: u64 = 1;
    while start_byte < ukuran {
        let end_byte = (start_byte + CHUNK_SIZE).min(ukuran);
        let potong = isi[start_byte as usize..end_byte as usize].to_vec();
        let params = format!("token={}&start_byte={}", encode_form(&token), start_byte);
        let res = http.call(
            &header_ajax(HttpCall::post(format!("{BASE_URL}{UPLOAD}?{params}")), jar)
                .multipart(vec![part_berkas("file", potong)]),
        )?;
        jar.serap(&res);
        let data = res.json().unwrap_or(Value::Null);
        if let Some(error) = data.get("error").filter(|v| !v.is_null()) {
            let pesan = field(error, "message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            return Err(HttpError { message: pesan });
        }
        if !data
            .get("awaiting_chunks")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            break;
        }
        start_byte = end_byte;
    }

    let url_progress = format!("{BASE_URL}{PROGRESS}?token={token}");
    for percobaan in 0..PERCOBAAN {
        let res = http.call(&header_ajax(HttpCall::get(&url_progress), jar))?;
        jar.serap(&res);
        let data = res.json().unwrap_or(Value::Null);
        let status = field(&data, "conversion_data.status")
            .and_then(Value::as_str)
            .unwrap_or("");

        if status == "error" {
            return Err(HttpError {
                message: field(&data, "error_data.error_reason")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Unknown error")
                    .to_string(),
            });
        }

        if status == "finished" {
            let dl = format!(
                "token={}&file_idx=1&no_idx_in_name=1&orig_names=checked",
                encode_form(&token)
            );
            let mut out = Map::new();
            out.insert("success".to_string(), Value::Bool(true));
            out.insert(
                "url".to_string(),
                json!(format!("{BASE_URL}{DOWNLOAD}?{dl}")),
            );
            return Ok(Value::Object(out));
        }

        if percobaan + 1 < PERCOBAAN {
            jeda_polling();
        }
    }

    Ok(json!({ "error": "Timeout waiting for conversion" }))
}

/// Jeda antar polling.
#[cfg(not(test))]
fn jeda_polling() {
    std::thread::sleep(std::time::Duration::from_millis(2000));
}

/// Di test tidak menunggu.
#[cfg(test)]
fn jeda_polling() {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// `(status, body, headers)` untuk stub HTTP — alias biar tipe
    /// balancer-nya tidak memicu `clippy::type_complexity`.
    type Balasan = (u16, String, Vec<(String, String)>);

    /// Stub `HttpGet` tanpa jaringan: membalas berdasar URL persis dan
    /// menyimpan header respons (dipakai untuk menguji cookie).
    #[derive(Debug, Default)]
    struct StubHttp {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: Mutex<HashMap<String, Balasan>>,
    }

    impl StubHttp {
        fn baru(pasangan: &[(&str, &str)]) -> Self {
            let mut map = HashMap::new();
            for (k, v) in pasangan {
                map.insert(k.to_string(), (200u16, v.to_string(), Vec::new()));
            }
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: Mutex::new(map),
            }
        }

        fn jawab(&self, url: &str) -> Result<HttpResponse, HttpError> {
            match self.balasan.lock().unwrap().get(url) {
                Some((status, body, headers)) => Ok(HttpResponse {
                    status: *status,
                    body: HttpBody::Bytes {
                        data: Arc::from(body.as_bytes()),
                        mimetype: None,
                    },
                    headers: headers.clone(),
                }),
                None => Err(HttpError {
                    message: format!("tidak ada balasan untuk {url}"),
                }),
            }
        }
    }

    impl HttpGet for StubHttp {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(HttpCall::get(url));
            self.jawab(url)
        }
        fn post_json(&self, _url: &str, _body: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("mconverter lewat HttpCall::call")
        }
        fn post_form(&self, _url: &str, _form: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("mconverter lewat HttpCall::call")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("mconverter lewat HttpCall::call")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            self.jawab(&req.url)
        }
    }

    fn cari_header(p: &HttpCall, nama: &str) -> Option<String> {
        p.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.clone())
    }

    /// Berkas uji di temp dir. Nomor urut dipakai supaya dua test dengan nama
    /// yang sama tidak saling menimpa isi (test jalan paralel).
    fn nama_berkas_sementara(nama: &str, isi: &[u8]) -> std::path::PathBuf {
        static URUT: AtomicUsize = AtomicUsize::new(0);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "oktz-test-{}-{}-{nama}",
            std::process::id(),
            URUT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, isi).expect("tulis berkas uji");
        path
    }

    /// URL unggah pertama yang dibangun `alur`.
    ///
    /// `filename` di query diambil dari nama berkas di `path`; berkas uji
    /// tinggal di temp dir dengan prefix `oktz-test-<pid>-<n>-`, jadi nama di
    /// fixture harus dihitung dari `path`.
    fn url_unggah_awal(path: &std::path::Path, target: &str, mime: &str, ukuran: usize) -> String {
        let nama = path.file_name().unwrap().to_string_lossy();
        format!(
            "{BASE_URL}{UPLOAD}?target_format={}&total_size={ukuran}&source_mime={}&filename={}&abd=false&captcha=",
            encode_form(target),
            encode_form(mime),
            encode_form(&nama),
        )
    }

    #[test]
    fn targets_diekstrak_dari_pohon_format_dan_disoret() {
        let http = StubHttp::baru(&[(
            "https://mconverter.eu/cf_nocache/ajax/get_targets.php",
            r#"{"formats":{"images":[{"name":"PNG","mime":"image/png"},
                                     {"name":"jpg","mime":"image/jpeg"}],
                       "other":{"name":"PNG","mime":"image/png","x":1},
                       "bukan":{"name":"","mime":"image/gif"}}}"#,
        )]);
        let hasil = get_available_targets(&http, "foto.JPG").unwrap();
        let arr = hasil.as_array().unwrap();
        assert_eq!(
            arr.len(),
            2,
            "duplikat nama hilang, yang tanpa nama dibuang"
        );
        assert_eq!(arr[0]["name"], "jpg", "urutan locale: jpg sebelum PNG");
        assert_eq!(arr[1]["name"], "PNG");
        // Nilai terakhir untuk nama kembar menimpa isi pada posisi kemunculan
        // pertama, jadi entri PNG adalah objek `other` yang punya `x`.
        assert_eq!(arr[1]["mime"], "image/png");
        assert_eq!(arr[1]["x"], 1, "penimpaan pakai objek terbaru");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 2, "init session lalu get_targets");
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Get);
        assert_eq!(p[0].url, HOME);
        assert!(
            cari_header(&p[0], "x-requested-with").is_none(),
            "X-Requested-With tidak dikirim"
        );
        assert_eq!(
            cari_header(&p[0], "sec-fetch-mode"),
            Some("navigate".to_string())
        );

        let Some(HttpBody::Multipart(parts)) = &p[1].body else {
            panic!("body bukan multipart");
        };
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].name, "extensions");
        assert_eq!(parts[0].body.bytes(), b"jpg", "ekstensi huruf kecil");
        assert_eq!(
            cari_header(&p[1], "x-requested-with"),
            Some("XMLHttpRequest".to_string())
        );
        assert_eq!(cari_header(&p[1], "origin"), Some(BASE_URL.to_string()));
    }

    #[test]
    fn target_gagal_mengembalikan_daftar_kosong_bukan_error() {
        let http = StubHttp::baru(&[]);
        let hasil = get_available_targets(&http, "a.zip").unwrap();
        assert_eq!(hasil, json!([]));
    }

    #[test]
    fn konversi_satu_byte_mengambil_token_dan_url_unduhan() {
        let path = nama_berkas_sementara("kucing.png", b"ABCDEFGH");
        let up = url_unggah_awal(&path, "jpg", "image/png", 8);
        let http = StubHttp::baru(&[
            (up.as_str(), r#"{"token":"TOK"}"#),
            // `awaiting_chunks` false menghentikan loop.
            (
                "https://mconverter.eu/cf_nocache/ajax/upload.php?token=TOK&start_byte=1",
                r#"{"awaiting_chunks":false}"#,
            ),
            (
                "https://mconverter.eu/cf_nocache/ajax/check_progress.php?token=TOK",
                r#"{"conversion_data":{"status":"finished"}}"#,
            ),
        ]);

        let hasil = convert(&http, path.to_str().unwrap(), "jpg").unwrap();
        assert_eq!(hasil["success"], true);
        assert_eq!(
            hasil["url"],
            "https://mconverter.eu/cf_nocache/ajax/download.php?token=TOK&file_idx=1&no_idx_in_name=1&orig_names=checked"
        );

        let p = http.permintaan.lock().unwrap();
        // Urutan: beranda (cookie) → unggah 1 byte → potongan → polling.
        assert_eq!(p.len(), 4, "beranda, unggah awal, 1 potongan, 1 polling");
        assert_eq!(p[0].url, HOME, "permintaan pertama ambil cookie");
        let unggah = &p[1];
        assert_eq!(unggah.url, up, "kunci stub sama persis dengan URL nyata");
        let Some(HttpBody::Multipart(parts)) = &unggah.body else {
            panic!("body bukan multipart");
        };
        assert_eq!(parts[0].name, "file");
        assert_eq!(parts[0].file_name, None, "part berkas tanpa filename");
        assert_eq!(
            parts[0].body.bytes(),
            b"A",
            "hanya 1 byte pada unggah pertama"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn token_kosong_mengembalikan_pesan_gagal() {
        let path = nama_berkas_sementara("a.bin", b"xx");
        let up = url_unggah_awal(&path, "zip", "application/octet-stream", 2);
        let http = StubHttp::baru(&[(up.as_str(), r#"{"ok":true}"#)]);
        let hasil = convert(&http, path.to_str().unwrap(), "zip").unwrap();
        assert_eq!(hasil["error"], "Gagal dapet token upload");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn error_dari_server_dipakai_pesan_error_message() {
        let path = nama_berkas_sementara("a.bin", b"abc");
        let up = url_unggah_awal(&path, "jpg", "application/octet-stream", 3);
        let http = StubHttp::baru(&[(
            up.as_str(),
            r#"{"error":{"message":"format tidak didukung"}}"#,
        )]);
        let hasil = convert(&http, path.to_str().unwrap(), "jpg").unwrap();
        assert_eq!(hasil["error"], "format tidak didukung");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn status_error_mengakai_error_reason_lalu_unknown_error() {
        let path = nama_berkas_sementara("b.bin", b"abc");
        let up = url_unggah_awal(&path, "jpg", "application/octet-stream", 3);
        let poll = "https://mconverter.eu/cf_nocache/ajax/check_progress.php?token=T";
        let http = StubHttp::baru(&[
            (up.as_str(), r#"{"token":"T"}"#),
            (
                "https://mconverter.eu/cf_nocache/ajax/upload.php?token=T&start_byte=1",
                r#"{"awaiting_chunks":false}"#,
            ),
            (
                poll,
                r#"{"conversion_data":{"status":"error"},"error_data":{"error_reason":"server OUR"}}"#,
            ),
        ]);
        let hasil = convert(&http, path.to_str().unwrap(), "jpg").unwrap();
        assert_eq!(hasil["error"], "server OUR");

        let http = StubHttp::baru(&[
            (up.as_str(), r#"{"token":"T"}"#),
            (
                "https://mconverter.eu/cf_nocache/ajax/upload.php?token=T&start_byte=1",
                r#"{"awaiting_chunks":false}"#,
            ),
            (poll, r#"{"conversion_data":{"status":"error"}}"#),
        ]);
        let hasil = convert(&http, path.to_str().unwrap(), "jpg").unwrap();
        assert_eq!(hasil["error"], "Unknown error");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn seratus_polling_lalu_timeout() {
        let path = nama_berkas_sementara("c.bin", b"abc");
        let up = url_unggah_awal(&path, "jpg", "application/octet-stream", 3);
        let http = StubHttp::baru(&[
            (up.as_str(), r#"{"token":"T"}"#),
            (
                "https://mconverter.eu/cf_nocache/ajax/upload.php?token=T&start_byte=1",
                r#"{"awaiting_chunks":false}"#,
            ),
            (
                "https://mconverter.eu/cf_nocache/ajax/check_progress.php?token=T",
                r#"{"conversion_data":{"status":"processing"}}"#,
            ),
        ]);
        let hasil = convert(&http, path.to_str().unwrap(), "jpg").unwrap();
        assert_eq!(hasil["error"], "Timeout waiting for conversion");
        let p = http.permintaan.lock().unwrap();
        // Beranda (cookie, selalu di port) + unggah awal + 1 potongan + 100 polling.
        assert_eq!(p.len(), 103);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn berkas_tidak_ada_tanpa_request() {
        let http = StubHttp::baru(&[]);
        let hasil = convert(&http, "/tmp/tidak-ada-oktz-12345.zip", "jpg").unwrap();
        assert_eq!(hasil["error"], "File tidak ada");
        assert!(http.permintaan.lock().unwrap().is_empty());
    }

    #[test]
    fn cookie_dari_beranda_dikirim_ke_permintaan_berikutnya() {
        let http = StubHttp::baru(&[(
            "https://mconverter.eu/cf_nocache/ajax/get_targets.php",
            r#"{"formats":[]}"#,
        )]);
        http.balasan.lock().unwrap().insert(
            HOME.to_string(),
            (
                200,
                String::new(),
                vec![(
                    "set-cookie".to_string(),
                    "PHPSESSID=abc123; path=/; HttpOnly".to_string(),
                )],
            ),
        );
        get_available_targets(&http, "a.zip").unwrap();
        let p = http.permintaan.lock().unwrap();
        let cookie = cari_header(&p[1], "cookie").expect("cookie terkirim");
        assert_eq!(cookie, "PHPSESSID=abc123", "atribut di buang");
    }
}
