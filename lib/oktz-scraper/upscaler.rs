//! Kembangkan gambar lewat aienhancer.ai: buat tugas, lalu polling hasil
//! sampai sepuluh percobaan. Kegagalan dikembalikan sebagai objek
//! `{ status: "error", msg }`.

use std::time::Duration;

use base64::Engine as _;
use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};

const CREATE_URL: &str = "https://aienhancer.ai/api/v1/r/image-enhance/create";
const RESULT_URL: &str = "https://aienhancer.ai/api/v1/r/image-enhance/result";
const SETTINGS: &str = "kRpBbpnRCD2nL2RxnnuoMo7MBc0zHndTDkWMl9aW+Gw=";
const PERCOBAAN: u32 = 10;

/// Header umum kedua POST.
fn header_dasar(req: HttpCall) -> HttpCall {
    req.header("User-Agent", "Mozilla/5.0 (Linux; Android 10)")
        .header("Content-Type", "application/json")
        .header("origin", "https://aienhancer.ai")
        .header("referer", "https://aienhancer.ai/ai-image-upscaler")
}

fn nilai_terisi(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn ambil_jalur<'a>(v: &'a Value, jalur: &[&str]) -> Result<&'a Value, HttpError> {
    let mut cur = v;
    for kunci in jalur {
        cur = cur.get(*kunci).ok_or_else(|| HttpError {
            message: format!("respons tidak memiliki field `{kunci}`"),
        })?;
    }
    Ok(cur)
}

/// Kembangkan gambar dari path lokal; kegagalan dikembalikan sebagai objek.
pub fn upscaler(http: &dyn HttpGet, path: &str) -> Result<Value, HttpError> {
    match alur(http, path, 2500) {
        Ok(v) => Ok(v),
        Err(e) => Ok(json!({ "status": "error", "msg": e.message })),
    }
}

/// Jalur internal dengan jeda polling yang bisa diatur untuk test.
fn alur(http: &dyn HttpGet, path: &str, jeda_ms: u64) -> Result<Value, HttpError> {
    let img = std::fs::read(path).map_err(|e| HttpError {
        message: e.to_string(),
    })?;

    let res = http.call(&header_dasar(HttpCall::post(CREATE_URL)).json(&json!({
        "model": 3,
        "image": format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&img)
        ),
        "settings": SETTINGS,
    })))?;
    if !(200..300).contains(&res.status) {
        return Err(HttpError {
            message: format!("Request failed with status code {}", res.status),
        });
    }
    let body = res.json().unwrap_or(Value::Null);
    let id = ambil_jalur(&body, &["data", "id"])?.clone();

    for _ in 0..PERCOBAAN {
        // Jeda dilakukan sebelum percobaan, termasuk percobaan pertama.
        std::thread::sleep(Duration::from_millis(jeda_ms));
        let res =
            http.call(&header_dasar(HttpCall::post(RESULT_URL)).json(&json!({ "task_id": id })))?;
        if !(200..300).contains(&res.status) {
            return Err(HttpError {
                message: format!("Request failed with status code {}", res.status),
            });
        }
        let body = res.json().unwrap_or(Value::Null);
        let data = ambil_jalur(&body, &["data"])?;
        if let Some(output) = data.get("output").filter(|v| nilai_terisi(v)) {
            let mut out = Map::new();
            out.insert("id".to_string(), id.clone());
            out.insert("output".to_string(), output.clone());
            if let Some(v) = data.get("input") {
                out.insert("input".to_string(), v.clone());
            }
            return Ok(Value::Object(out));
        }
    }

    Ok(Value::Null)
}

#[cfg(test)]
fn dummy_res(status: u16, body: &str) -> oktz_plugin_api::HttpResponse {
    oktz_plugin_api::HttpResponse {
        status,
        body: oktz_plugin_api::HttpBody::Bytes {
            data: std::sync::Arc::from(body.as_bytes()),
            mimetype: None,
        },
        headers: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::HttpBody;
    use std::sync::Mutex;

    /// Stub HTTP yang membalas response berurutan.
    #[derive(Debug)]
    struct StubHttp {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: Mutex<Vec<(u16, String)>>,
        hitung: Mutex<usize>,
    }

    impl StubHttp {
        fn baru(balasan: &[(u16, &str)]) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: Mutex::new(
                    balasan
                        .iter()
                        .map(|(s, b)| (*s, b.to_string()))
                        .collect::<Vec<_>>(),
                ),
                hitung: Mutex::new(0),
            }
        }
    }

    impl oktz_plugin_api::HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini cuma POST")
        }
        fn post_json(
            &self,
            _url: &str,
            _body: &Value,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_form(
            &self,
            _url: &str,
            _form: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini tidak multipart")
        }
        fn call(&self, req: &HttpCall) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            let mut hitung = self.hitung.lock().unwrap();
            let balasan = self.balasan.lock().unwrap();
            let i = (*hitung).min(balasan.len().saturating_sub(1));
            *hitung += 1;
            let (status, body) = balasan[i].clone();
            Ok(dummy_res(status, &body))
        }
    }

    /// Berkas JPEG sementara dengan nama unik per pemanggilan.
    fn berkas_semu() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static URUT: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "oktz-upscaler-test-{}-{}.jpg",
            std::process::id(),
            URUT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&p, [0xFF, 0xD8, 0xFF, 0xD9]).expect("tulis berkas uji");
        p
    }

    #[test]
    fn membuat_tugas_lalu_mengembalikan_output_pada_percobaan_pertama() {
        let http = StubHttp::baru(&[
            (200, r#"{"data":{"id":"tugas-1"}}"#),
            (
                200,
                r#"{"data":{"output":"https://out/1.png","input":"https://in/1.png"}}"#,
            ),
        ]);
        let hasil = alur(&http, berkas_semu().to_str().unwrap(), 0).unwrap();

        assert_eq!(hasil["id"], "tugas-1");
        assert_eq!(hasil["output"], "https://out/1.png");
        assert_eq!(hasil["input"], "https://in/1.png");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].url, CREATE_URL);
        assert_eq!(p[1].url, RESULT_URL);
        let cari = |req: &HttpCall, nama: &str| {
            req.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(nama))
                .map(|(_, v)| v.clone())
        };
        assert_eq!(
            cari(&p[0], "origin"),
            Some("https://aienhancer.ai".to_string())
        );
        assert_eq!(
            cari(&p[0], "referer"),
            Some("https://aienhancer.ai/ai-image-upscaler".to_string())
        );
        assert_eq!(
            cari(&p[0], "User-Agent"),
            Some("Mozilla/5.0 (Linux; Android 10)".to_string())
        );
        let badan = String::from_utf8(p[0].body.as_ref().unwrap().bytes().to_vec()).unwrap();
        assert!(badan.contains(r#""model":3"#), "{badan}");
        assert!(
            badan.contains(r#""image":"data:image/jpeg;base64,/9j/2Q=="#),
            "{badan}"
        );
        assert!(
            badan.contains(r#""settings":"kRpBbpnRCD2nL2RxnnuoMo7MBc0zHndTDkWMl9aW+Gw=""#),
            "{badan}"
        );
        assert_eq!(
            String::from_utf8(p[1].body.as_ref().unwrap().bytes().to_vec()).unwrap(),
            r#"{"task_id":"tugas-1"}"#
        );
    }

    #[test]
    fn sepuluh_percobaan_tanpa_output_kembali_null() {
        let http = StubHttp::baru(&[
            (200, r#"{"data":{"id":7}}"#),
            (200, r#"{"data":{"output":null}}"#),
        ]);
        let hasil = alur(&http, berkas_semu().to_str().unwrap(), 0).unwrap();
        assert_eq!(hasil, Value::Null);
        // 1 create + 10 polling.
        assert_eq!(http.permintaan.lock().unwrap().len(), 11);
    }

    #[test]
    fn id_hilang_dikembalikan_sebagai_objek_error() {
        let http = StubHttp::baru(&[(200, r#"{"data":{}}"#)]);
        let hasil = upscaler(&http, berkas_semu().to_str().unwrap()).unwrap();
        assert_eq!(hasil["status"], "error");
        assert_eq!(hasil["msg"], "respons tidak memiliki field `id`");
        // Tidak ada permintaan polling kalau `create` gagal.
        assert_eq!(http.permintaan.lock().unwrap().len(), 1);
    }

    #[test]
    fn status_bukan_2xx_dan_berkas_hilang_menjadi_objek_error() {
        let http = StubHttp::baru(&[(503, "{}")]);
        let hasil = upscaler(&http, berkas_semu().to_str().unwrap()).unwrap();
        assert_eq!(hasil["status"], "error");
        assert_eq!(hasil["msg"], "Request failed with status code 503");

        let http = StubHttp::baru(&[(200, "{}")]);
        let hasil = upscaler(&http, "/tidak/ada/z.png").unwrap();
        assert_eq!(hasil["status"], "error");
        assert!(
            hasil["msg"].as_str().unwrap().contains("No such file"),
            "{}",
            hasil["msg"]
        );
        assert_eq!(http.permintaan.lock().unwrap().len(), 0);
    }
}
