//! Qwen Image Edit 2511 NSFW lewat Gradio Space HuggingFace.
//!
//! Halaman `openmedia.tools/en/ai-tools/ai-image-edit/` memanggil Space
//! `aet256/Qwen-Image-Edit-Rapid-AIO-Loras-Experimental` langsung dari
//! browser. Alur yang sama dipakai di sini: POST `/gradio_api/call/infer`,
//! baca SSE `event: complete`, lalu unduh URL hasil.
//!
//! Gambar dikirim sebagai data URI base64 di `input_image_1.url`, jadi tidak
//! perlu unggah ke host lain. Kuota ZeroGPU dihitung per IP; fallback Space
//! hanya menolong kalau Space utama tidur/error.
//!
//! `ponytail:` parameter tetap ke nilai default UI; belum ada opsi steps,
//! LoRA, atau beberapa gambar input.

use base64::Engine;
use oktz_plugin_api::config::Relay;
use oktz_plugin_api::{HttpCall, HttpError, HttpGet, HttpResponse};
use serde_json::{Value, json};

use crate::unggah::mime_gambar;

const BASES: [&str; 3] = [
    "https://aet256-qwen-image-edit-rapid-aio-loras-experimental.hf.space",
    "https://ben372-qwen-image-edit-rapid-aio-loras-experimental.hf.space",
    "https://pgausl-qwen-image-edit-rapid-aio-loras-experimental.hf.space",
];

const TIMEOUT_GENERASI_MS: u64 = 180_000;

fn ambil(http: &dyn HttpGet, req: HttpCall) -> Result<HttpResponse, HttpError> {
    let res = http.call(&req)?;
    if res.status >= 400 {
        let body = res.text();
        let pesan = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if body.is_empty() {
                    format!("HTTP {}", res.status)
                } else {
                    body
                }
            });
        return Err(HttpError {
            message: format!("openmedia {}: {pesan}", res.status),
        });
    }
    Ok(res)
}

fn kuota_habis(pesan: &str) -> bool {
    let p = pesan.to_ascii_lowercase();
    p.contains("quota") || p.contains("gpu quota") || p.contains("429")
}

fn data_gambar(gambar: &[u8]) -> Value {
    let mime = mime_gambar(gambar);
    let b64 = base64::engine::general_purpose::STANDARD.encode(gambar);
    json!([{
        "path": Value::Null,
        "url": format!("data:{mime};base64,{b64}"),
        "size": gambar.len(),
        "orig_name": "image.jpg",
        "mime_type": mime,
        "is_stream": false,
        "meta": { "_type": "gradio.FileData" }
    }, Value::Null, [], "", "None", 0, true, 1.0, 4, 1.0, true, true, false, 32, 0.0,
       "qwen", false, true, 0.35])
}

fn payload(gambar: &[u8], prompt: &str) -> Value {
    let mut data = data_gambar(gambar);
    if let Some(arr) = data.as_array_mut() {
        arr[3] = Value::String(prompt.to_string());
    }
    json!({ "data": data })
}

fn event_selesai(body: &str) -> Result<Value, HttpError> {
    let mut event = "";
    for baris in body.lines() {
        if let Some(e) = baris.strip_prefix("event:") {
            event = e.trim();
        } else if let Some(d) = baris.strip_prefix("data:") {
            let d = d.trim();
            if event == "error" {
                let pesan = serde_json::from_str::<Value>(d)
                    .ok()
                    .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
                    .unwrap_or_else(|| d.to_string());
                return Err(HttpError { message: pesan });
            }
            if event == "complete" {
                return serde_json::from_str(d).map_err(|e| HttpError {
                    message: format!("openmedia: hasil SSE bukan JSON: {e}"),
                });
            }
        }
    }
    Err(HttpError {
        message: "openmedia: SSE selesai tanpa event complete".to_string(),
    })
}

fn url_hasil(base: &str, data: &Value) -> Option<String> {
    let pertama = data.as_array()?.first()?;
    if let Some(url) = pertama.get("url").and_then(Value::as_str) {
        if url.starts_with("http") {
            return Some(url.to_string());
        }
        return Some(format!("{base}{url}"));
    }
    let path = pertama.get("path").and_then(Value::as_str)?;
    Some(format!("{base}/gradio_api/file={path}"))
}

/// Edit `gambar` dengan `prompt`; hasil byte PNG/JPEG.
pub fn edit(http: &dyn HttpGet, gambar: &[u8], prompt: &str) -> Result<Vec<u8>, HttpError> {
    let body = payload(gambar, prompt);
    let mut terakhir = HttpError {
        message: "openmedia: semua Space gagal".to_string(),
    };

    for base in BASES {
        let call = HttpCall::post(format!("{base}/gradio_api/call/infer"))
            .header("accept", "application/json")
            .json(&body)
            .with_timeout(30_000);
        let res = match ambil(http, call) {
            Ok(r) => r,
            Err(e) => {
                if kuota_habis(&e.message) {
                    return Err(e);
                }
                terakhir = e;
                continue;
            }
        };
        let event_id = res.json().and_then(|v| {
            v.get("event_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
        let Some(event_id) = event_id else {
            terakhir = HttpError {
                message: format!("openmedia: {base} tidak memberi event_id"),
            };
            continue;
        };

        let sse = HttpCall::get(format!("{base}/gradio_api/call/infer/{event_id}"))
            .header("accept", "text/event-stream")
            .with_timeout(TIMEOUT_GENERASI_MS);
        let hasil = ambil(http, sse).and_then(|r| event_selesai(&r.text()));
        let data = match hasil {
            Ok(v) => v,
            Err(e) => {
                if kuota_habis(&e.message) {
                    return Err(e);
                }
                terakhir = e;
                continue;
            }
        };

        let Some(url) = url_hasil(base, &data) else {
            terakhir = HttpError {
                message: format!("openmedia: {base} tidak memberi URL hasil"),
            };
            continue;
        };
        match ambil(http, HttpCall::get(url).with_timeout(TIMEOUT_GENERASI_MS)) {
            Ok(r) => {
                let bytes = r.body.bytes().to_vec();
                if !bytes.is_empty() {
                    return Ok(bytes);
                }
                terakhir = HttpError {
                    message: "openmedia: hasil kosong".to_string(),
                };
            }
            Err(e) => {
                if kuota_habis(&e.message) {
                    return Err(e);
                }
                terakhir = e;
            }
        }
    }

    Err(terakhir)
}

/// Edit `gambar` lewat endpoint komposit relay; hasil byte PNG/JPEG.
pub fn edit_via_relay(
    http: &dyn HttpGet,
    relay: &Relay,
    gambar: &[u8],
    prompt: &str,
) -> Result<Vec<u8>, HttpError> {
    let body = json!({
        "image_base64": base64::engine::general_purpose::STANDARD.encode(gambar),
        "prompt": prompt,
    });
    let req = HttpCall::post(format!("{}/openmedia", relay.url.trim_end_matches('/')))
        .header("authorization", format!("Bearer {}", relay.secret))
        .json(&body)
        .with_timeout(relay.timeout_ms.saturating_add(30_000))
        .terima_semua_status();
    let res = if relay.is_lokal() {
        http.call_lokal(&req)?
    } else {
        http.call(&req)?
    };
    if res.status >= 400 {
        return Err(HttpError {
            message: format!("openmedia relay HTTP {}", res.status),
        });
    }
    Ok(res.body.bytes().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct Stub {
        seen: Mutex<Vec<String>>,
        balasan: Mutex<Vec<(u16, &'static str)>>,
    }

    impl Stub {
        fn baru(balasan: Vec<(u16, &'static str)>) -> Arc<Stub> {
            Arc::new(Stub {
                seen: Mutex::new(Vec::new()),
                balasan: Mutex::new(balasan),
            })
        }
    }

    impl HttpGet for Stub {
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.url.clone());
            let mut b = self.balasan.lock().unwrap();
            let (status, teks) = if b.len() > 1 { b.remove(0) } else { b[0] };
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(teks.as_bytes().to_vec()),
                    mimetype: None,
                },
                headers: Vec::new(),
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

    #[test]
    fn alur_penuh_mengirim_base64_dan_mengunduh_hasil() {
        let http = Stub::baru(vec![
            (200, r#"{"event_id":"ev1"}"#),
            (
                200,
                "event: complete\ndata: [{\"url\":\"https://cdn/x.png\"}]\n",
            ),
            (200, "GAMBAR"),
        ]);
        let hasil = edit(http.as_ref(), b"IMG", "make it blue").unwrap();
        assert_eq!(hasil, b"GAMBAR");
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        assert!(seen[0].contains("/gradio_api/call/infer"));
        assert!(seen[1].contains("/gradio_api/call/infer/ev1"));
        assert_eq!(seen[2], "https://cdn/x.png");
    }

    #[test]
    fn payload_memuat_prompt_dan_data_uri() {
        let p = payload(b"IMG", "ubah merah");
        let data = p["data"].as_array().unwrap();
        assert_eq!(data.len(), 19);
        assert_eq!(data[3], "ubah merah");
        assert!(
            data[0]["url"]
                .as_str()
                .unwrap()
                .starts_with("data:image/jpeg;base64,")
        );
        assert_eq!(data[13], 32);
    }

    type PermintaanRelay = (String, Vec<(String, String)>, Option<u64>);

    #[derive(Debug, Default)]
    struct RelayStub {
        permintaan: Mutex<Vec<PermintaanRelay>>,
        status: u16,
        teks: &'static str,
        lokal_saja: bool,
    }

    impl RelayStub {
        fn baru(status: u16, teks: &'static str) -> Arc<Self> {
            Arc::new(Self {
                status,
                teks,
                ..Default::default()
            })
        }
    }

    impl RelayStub {
        fn balas(&self, req: &HttpCall) -> HttpResponse {
            self.permintaan.lock().unwrap().push((
                req.url.clone(),
                req.headers.clone(),
                req.timeout_ms,
            ));
            HttpResponse {
                status: self.status,
                body: HttpBody::Bytes {
                    data: Arc::from(self.teks.as_bytes().to_vec()),
                    mimetype: None,
                },
                headers: Vec::new(),
            }
        }
    }

    impl HttpGet for RelayStub {
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            if self.lokal_saja {
                return Err(HttpError {
                    message: "alamat pribadi dilarang".into(),
                });
            }
            Ok(self.balas(req))
        }
        fn call_lokal(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            Ok(self.balas(req))
        }
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!()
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

    fn relay_uji(url: &str) -> oktz_plugin_api::config::Relay {
        oktz_plugin_api::config::Relay {
            url: url.into(),
            secret: "rahasia-relay-panjang-16".into(),
            timeout_ms: 200_000,
        }
    }

    #[test]
    fn relay_mengirim_gambar_prompt_dan_bearer() {
        let stub = RelayStub::baru(200, "GAMBAR");
        let relay = relay_uji("https://relay.oktzofc.cv");
        let hasil = edit_via_relay(stub.as_ref(), &relay, b"IMG", "ubah merah").unwrap();
        assert_eq!(hasil, b"GAMBAR");
        let seen = stub.permintaan.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "https://relay.oktzofc.cv/openmedia");
        assert_eq!(
            seen[0]
                .1
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.as_str()),
            Some("Bearer rahasia-relay-panjang-16")
        );
        assert_eq!(seen[0].2, Some(230_000));
    }

    #[test]
    fn relay_error_tidak_mengandung_secret() {
        let stub = RelayStub::baru(502, "GPU quota habis");
        let relay = relay_uji("https://relay.oktzofc.cv");
        let e = edit_via_relay(stub.as_ref(), &relay, b"IMG", "p").unwrap_err();
        assert!(e.message.contains("502"));
        assert!(!e.message.contains(&relay.secret));
    }

    #[test]
    fn relay_loopback_memakai_call_lokal() {
        let stub = Arc::new(RelayStub {
            status: 200,
            teks: "LOKAL",
            lokal_saja: true,
            ..Default::default()
        });
        let relay = relay_uji("http://127.0.0.1:8790");
        assert_eq!(
            edit_via_relay(stub.as_ref(), &relay, b"IMG", "p").unwrap(),
            b"LOKAL"
        );
    }

    #[test]
    fn relay_loopback_palsu_tidak_memakai_call_lokal() {
        let stub = Arc::new(RelayStub {
            status: 200,
            teks: "BOCAH",
            lokal_saja: true,
            ..Default::default()
        });
        let relay = relay_uji("http://localhost@evil.com");
        assert!(edit_via_relay(stub.as_ref(), &relay, b"IMG", "p").is_err());
    }

    #[test]
    fn error_quota_tidak_mencoba_space_lain() {
        let http = Stub::baru(vec![
            (200, r#"{"event_id":"ev1"}"#),
            (
                200,
                "event: error\ndata: {\"error\":\"You have exceeded your GPU quota\"}\n",
            ),
        ]);
        let e = edit(http.as_ref(), b"IMG", "p").unwrap_err();
        assert!(e.message.contains("GPU quota"));
        assert_eq!(http.seen.lock().unwrap().len(), 2);
    }
}
