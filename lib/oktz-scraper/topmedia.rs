//! Text-to-speech TopMediai.

use std::env;

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Value, json};

/// Speaker bawaan saat argumen kosong.
const SPEAKER_BAWAAN: &str = "001526de-3826-11ee-a861-00163e2ac61b";

/// Endpoint text-to-speech TopMediai.
const ENDPOINT: &str = "https://api.topmediai.com/v1/text2speech";

/// API key dibaca dari environment saat panggilan.
fn api_key() -> String {
    env::var("TOPMEDIA_API_KEY").unwrap_or_default()
}

/// Buat audio TTS dan kembalikan URL audio dari `data.oss_url`.
pub fn generate_custom_tts(
    http: &dyn HttpGet,
    speaker_id: &str,
    text: &str,
) -> Result<String, HttpError> {
    let speaker = if speaker_id.is_empty() {
        SPEAKER_BAWAAN
    } else {
        speaker_id
    };
    let body = json!({ "text": text, "speaker": speaker, "emotion": "Happy" });

    let res = http.call(
        &HttpCall::post(ENDPOINT)
            .header("content-type", "application/json")
            .header("x-api-key", api_key())
            .terima_semua_status()
            .json(&body),
    )?;
    let data = res.json().ok_or_else(|| HttpError {
        message: "respons topmedia bukan JSON".to_string(),
    })?;

    match data.get("data").and_then(|d| d.get("oss_url")) {
        Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
        _ => Err(HttpError {
            message: "No audio URL".to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpResponse};
    use std::sync::{Arc, Mutex};

    /// Stub HTTP yang mencatat permintaan dan membalas body tetap.
    #[derive(Debug)]
    struct Stub {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: String,
        status: u16,
        gagal: bool,
    }

    impl Stub {
        fn baru(balasan: &str) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: balasan.to_string(),
                status: 200,
                gagal: false,
            }
        }
        fn status(balasan: &str, status: u16) -> Self {
            Self {
                status,
                ..Self::baru(balasan)
            }
        }
        fn offline() -> Self {
            Self {
                gagal: true,
                ..Self::baru("")
            }
        }
        fn jawab(&self) -> Result<HttpResponse, HttpError> {
            if self.gagal {
                return Err(HttpError {
                    message: "offline".to_string(),
                });
            }
            Ok(HttpResponse {
                status: self.status,
                body: HttpBody::Bytes {
                    data: Arc::from(self.balasan.as_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, _url: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini cuma POST")
        }
        fn post_json(&self, _url: &str, _body: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini lewat HttpCall::call")
        }
        fn post_form(&self, _url: &str, _form: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini kirim JSON")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper ini kirim JSON")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            self.jawab()
        }
    }

    fn cari_header<'a>(req: &'a HttpCall, nama: &str) -> Option<&'a str> {
        req.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn mengembalikan_oss_url_dan_mengirim_body_yang_benar() {
        let http = Stub::baru(r#"{"code":0,"data":{"oss_url":"https://cdn.example/a.mp3"}}"#);
        let hasil =
            generate_custom_tts(&http, "001526de-3826-11ee-a861-00163e2ac61b", "halo").unwrap();
        assert_eq!(hasil, "https://cdn.example/a.mp3");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Post);
        assert_eq!(p[0].url, "https://api.topmediai.com/v1/text2speech");
        assert_eq!(
            p[0].body,
            Some(HttpBody::Bytes {
                data: Arc::from(
                    br#"{"text":"halo","speaker":"001526de-3826-11ee-a861-00163e2ac61b","emotion":"Happy"}"#
                        .as_slice()
                ),
                mimetype: Some("application/json".to_string()),
            })
        );
        assert_eq!(cari_header(&p[0], "content-type"), Some("application/json"));
        // `x-api-key` mengikuti environment proses.
        assert_eq!(
            cari_header(&p[0], "x-api-key"),
            Some(env::var("TOPMEDIA_API_KEY").unwrap_or_default().as_str())
        );
    }

    #[test]
    fn speaker_kosong_jatuh_ke_speaker_bawaan() {
        let http = Stub::baru(r#"{"data":{"oss_url":"https://cdn/x.mp3"}}"#);
        generate_custom_tts(&http, "", "hai").unwrap();
        let p = http.permintaan.lock().unwrap();
        let body = match &p[0].body {
            Some(HttpBody::Bytes { data, .. }) => String::from_utf8(data.to_vec()).unwrap(),
            other => panic!("harus Bytes JSON, dapat {other:?}"),
        };
        assert!(
            body.contains("001526de-3826-11ee-a861-00163e2ac61b"),
            "{body}"
        );
    }

    #[test]
    fn oss_url_kosong_atau_hilang_jadi_no_audio_url() {
        for balasan in [
            r#"{"data":{}}"#,
            r#"{"data":{"oss_url":""}}"#,
            r#"{"data":{"oss_url":null}}"#,
            r#"{}"#,
        ] {
            let http = Stub::baru(balasan);
            let err = generate_custom_tts(&http, "s", "t").unwrap_err();
            assert_eq!(err.message, "No audio URL", "balasan {balasan}");
        }
    }

    #[test]
    fn status_4xx_tetap_membaca_body_json() {
        let http = Stub::status(r#"{"error":"unauthorized"}"#, 401);
        let err = generate_custom_tts(&http, "s", "t").unwrap_err();
        assert_eq!(err.message, "No audio URL");
    }

    #[test]
    fn bukan_json_menghasilkan_error_bukan_ok() {
        let http = Stub::baru("<html>bukan json</html>");
        let err = generate_custom_tts(&http, "s", "t").unwrap_err();
        assert_eq!(err.message, "respons topmedia bukan JSON");
    }

    #[test]
    fn kegagalan_transport_diteruskan() {
        let http = Stub::offline();
        let err = generate_custom_tts(&http, "s", "t").unwrap_err();
        assert_eq!(err.message, "offline");
    }
}
