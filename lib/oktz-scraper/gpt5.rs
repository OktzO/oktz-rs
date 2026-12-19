//! Klien SSE GPT-5 lewat `api.overchat.ai`.
//!
//! `options.model` menggantikan model bawaan. `personaId` memakai
//! `gpt-4o-landing` dan tidak ada pesan sistem di `messages`; `accept-language`
//! panjang, dan hasil tidak memuat field `question`. Semua baris `data:`
//! diproses, termasuk baris terakhir tanpa newline. `id` dan `model` dari SSE
//! hanya dipakai bila bertipe string.

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};

const API: &str = "https://api.overchat.ai/v1/chat/completions";

const UA: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.0.0 Mobile Safari/537.36";

const MODEL_BAWAAN: &str = "openai/gpt-4.1-nano-2025-04-14";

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

fn opsi_teks(options: &Value, kunci: &str) -> Option<String> {
    options
        .get(kunci)
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// Kirim prompt ke overchat.ai dan rakit balasan SSE.
pub fn gpt5(http: &dyn HttpGet, prompt: &str, options: &Value) -> Result<Value, HttpError> {
    let chat_id = opsi_teks(options, "chatId").unwrap_or_else(uuid_v4);
    let device_id = opsi_teks(options, "deviceId").unwrap_or_else(uuid_v4);
    let model = opsi_teks(options, "model").unwrap_or_else(|| MODEL_BAWAAN.to_string());

    let mut messages: Vec<Value> = Vec::new();
    if let Some(riwayat) = options.get("history").and_then(Value::as_array) {
        for item in riwayat {
            let mut pesan = Map::new();
            pesan.insert("id".to_string(), json!(uuid_v4()));
            for kunci in ["role", "content"] {
                if let Some(v) = item.get(kunci) {
                    pesan.insert(kunci.to_string(), v.clone());
                }
            }
            messages.push(Value::Object(pesan));
        }
    }
    // Tidak ada pesan sistem.
    messages.push(json!({ "id": uuid_v4(), "role": "user", "content": prompt }));

    let body = json!({
        "chatId": chat_id,
        "model": model,
        "messages": messages,
        "personaId": "gpt-4o-landing",
        "frequency_penalty": 0,
        "max_tokens": 4000,
        "presence_penalty": 0,
        "stream": true,
        "temperature": 0.5,
        "top_p": 0.95,
    });

    let res = http.call(
        &HttpCall::post(API)
            .header("sec-ch-ua-platform", "\"Android\"")
            .header("x-device-uuid", &device_id)
            .header(
                "sec-ch-ua",
                "\"Google Chrome\";v=\"147\", \"Not.A/Brand\";v=\"8\", \"Chromium\";v=\"147\"",
            )
            .header("sec-ch-ua-mobile", "?1")
            .header("x-device-language", "id-ID")
            .header("x-device-platform", "web")
            .header("x-device-version", "1.0.44")
            .header("user-agent", UA)
            .header("accept", "*/*")
            .header("content-type", "application/json")
            .header("origin", "https://overchat.ai")
            .header("referer", "https://overchat.ai/")
            .header("accept-language", "id-ID,id;q=0.9,en-US;q=0.8,en;q=0.7")
            .header("priority", "u=1, i")
            .json(&body)
            .terima_semua_status(),
    )?;

    if !(200..300).contains(&res.status) {
        return Ok(json!({
            "status": false,
            "code": res.status,
            "error": res.text(),
        }));
    }

    let (jawaban, response_id, response_model) = rakit_sse(&res.text());

    Ok(json!({
        "status": true,
        "code": res.status,
        "chatId": chat_id,
        "deviceId": device_id,
        "responseId": response_id,
        "model": response_model.unwrap_or(model),
        "answer": jawaban,
    }))
}

/// Baris `data:` satu stream → (jawaban, id terakhir, model terakhir).
fn rakit_sse(teks: &str) -> (String, Option<String>, Option<String>) {
    let mut jawaban = String::new();
    let mut response_id = None;
    let mut response_model = None;
    for raw_line in teks.lines() {
        let line = raw_line.trim();
        let Some(sisa) = line.strip_prefix("data:") else {
            continue;
        };
        let data = sisa.trim();
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        let Ok(j) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        if let Some(s) = j
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            response_id = Some(s.to_string());
        }
        if let Some(s) = j
            .get("model")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            response_model = Some(s.to_string());
        }
        if let Some(content) = j
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("delta"))
            .and_then(|d| d.get("content"))
            .and_then(Value::as_str)
        {
            jawaban.push_str(content);
        }
    }
    (jawaban, response_id, response_model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Stub `HttpGet` tanpa jaringan: mencatat permintaan dan membalas
    /// (status, body) yang ditentukan test.
    #[derive(Debug)]
    struct StubHttp {
        permintaan: Mutex<Vec<oktz_plugin_api::HttpCall>>,
        balasan: Mutex<Vec<(u16, String)>>,
        hitung: Mutex<usize>,
    }

    impl StubHttp {
        fn new(balasan: Vec<(u16, String)>) -> Self {
            Self {
                permintaan: Mutex::new(Vec::new()),
                balasan: Mutex::new(balasan),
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
            unreachable!("scraper ini lewat HttpCall::call")
        }
        fn post_form(
            &self,
            _url: &str,
            _form: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini kirim JSON")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini tidak multipart")
        }
        fn call(
            &self,
            req: &oktz_plugin_api::HttpCall,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            let mut hitung = self.hitung.lock().unwrap();
            let balasan = self.balasan.lock().unwrap();
            let i = (*hitung).min(balasan.len().saturating_sub(1));
            *hitung += 1;
            let (status, teks) = balasan[i].clone();
            Ok(oktz_plugin_api::HttpResponse {
                status,
                body: oktz_plugin_api::HttpBody::Bytes {
                    data: std::sync::Arc::from(teks.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    fn body_json(p: &oktz_plugin_api::HttpCall) -> Value {
        match &p.body {
            Some(oktz_plugin_api::HttpBody::Bytes { data, .. }) => {
                serde_json::from_slice(data).expect("body JSON")
            }
            lain => panic!("body bukan JSON: {lain:?}"),
        }
    }

    fn cari_header(p: &oktz_plugin_api::HttpCall, nama: &str) -> Option<String> {
        p.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.clone())
    }

    fn uuid_berpola(s: &str) -> bool {
        let re = regex::Regex::new(
            r"^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$",
        )
        .unwrap();
        re.is_match(s)
    }

    #[test]
    fn mengirim_body_lengkap_dan_merakit_jawaban_sse() {
        let http = StubHttp::new(vec![(
            200,
            "data: {\"id\":\"resp-9\",\"choices\":[{\"delta\":{\"content\":\"Halo\"}}]}\n\
             data: {\"choices\":[{\"delta\":{\"content\":\" dunia\"}}]}\n\
             data: [DONE]\n"
                .to_string(),
        )]);
        let hasil = gpt5(
            &http,
            "hai",
            &json!({
                "chatId": "chat-1",
                "deviceId": "dev-1",
                "model": "openai/gpt-4.1",
                "history": [{"role": "user", "content": "halo"}]
            }),
        )
        .unwrap();

        assert_eq!(hasil["status"], true);
        assert_eq!(hasil["code"], 200);
        assert_eq!(hasil["answer"], "Halo dunia");
        assert_eq!(hasil["responseId"], "resp-9");
        assert_eq!(
            hasil["model"], "openai/gpt-4.1",
            "model dari options dipakai"
        );
        assert_eq!(hasil["chatId"], "chat-1");
        assert_eq!(hasil["deviceId"], "dev-1");
        assert!(
            hasil.get("question").is_none(),
            "respons tidak memuat question"
        );

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].url, API);
        assert_eq!(
            cari_header(&p[0], "x-device-uuid"),
            Some("dev-1".to_string())
        );
        assert_eq!(
            cari_header(&p[0], "accept-language"),
            Some("id-ID,id;q=0.9,en-US;q=0.8,en;q=0.7".to_string())
        );

        let body = body_json(&p[0]);
        assert_eq!(body["model"], "openai/gpt-4.1");
        assert_eq!(body["personaId"], "gpt-4o-landing");
        let pesan = body["messages"].as_array().unwrap();
        // Riwayat + user saja, tidak ada system.
        assert_eq!(pesan.len(), 2);
        assert_eq!(pesan[0]["content"], "halo");
        assert_eq!(pesan[1]["content"], "hai");
        for m in pesan {
            assert!(
                uuid_berpola(m["id"].as_str().unwrap()),
                "id bukan UUID v4: {}",
                m["id"]
            );
        }
    }

    #[test]
    fn model_bawaan_dipakai_bila_options_kosong() {
        let http = StubHttp::new(vec![(200, "data: [DONE]\n".to_string())]);
        let hasil = gpt5(&http, "hai", &json!({"model": ""})).unwrap();
        assert_eq!(hasil["model"], MODEL_BAWAAN);
        assert_eq!(hasil["responseId"], Value::Null);

        let p = http.permintaan.lock().unwrap();
        let device = cari_header(&p[0], "x-device-uuid").unwrap();
        assert!(uuid_berpola(&device), "device id bukan UUID v4: {device}");
        let body = body_json(&p[0]);
        assert_eq!(body["model"], MODEL_BAWAAN);
        assert!(uuid_berpola(body["chatId"].as_str().unwrap()));
    }

    #[test]
    fn id_dan_model_non_string_diabaikan() {
        let http = StubHttp::new(vec![(
            200,
            "data: {\"id\":123,\"model\":456,\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n"
                .to_string(),
        )]);
        let hasil = gpt5(&http, "hai", &json!({})).unwrap();
        assert_eq!(hasil["responseId"], Value::Null);
        assert_eq!(hasil["model"], MODEL_BAWAAN);
        assert_eq!(hasil["answer"], "ok");

        let http = StubHttp::new(vec![(
            200,
            "data: {\"id\":\"resp-1\"}\n\
             data: {\"id\":\"\"}\n"
                .to_string(),
        )]);
        let hasil = gpt5(&http, "hai", &json!({})).unwrap();
        assert_eq!(hasil["responseId"], "resp-1");
        assert_eq!(hasil["model"], MODEL_BAWAAN);
    }

    #[test]
    fn baris_terakhir_tanpa_newline_tetap_diproses_dan_baris_rusak_dilewati() {
        let http = StubHttp::new(vec![(
            200,
            "data: {rusak\n\
             data: {\"choices\":[{\"delta\":{\"content\":\"A\"}}]}\n\
             data: {\"choices\":[{\"delta\":{\"content\":\"B\"}}]}"
                .to_string(),
        )]);
        let hasil = gpt5(&http, "hai", &json!({})).unwrap();
        assert_eq!(hasil["answer"], "AB");
    }

    #[test]
    fn status_4xx_dikembalikan_sebagai_objek_error() {
        let http = StubHttp::new(vec![(500, "server meledak".to_string())]);
        let hasil = gpt5(&http, "hai", &json!({})).unwrap();
        assert_eq!(hasil["status"], false);
        assert_eq!(hasil["code"], 500);
        assert_eq!(hasil["error"], "server meledak");
        assert!(hasil.get("model").is_none());
        assert!(hasil.get("answer").is_none());
    }
}
