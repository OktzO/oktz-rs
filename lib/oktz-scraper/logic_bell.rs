//! POST ke `api.termai.cc/api/chat/logic-bell`.
//!
//! Tiga nilai konfigurasi diberikan sebagai argumen: `api_key`, `bot_name`,
//! dan `owner_name`; nilai kosong memakai fallback.
//!
//! Perilaku:
//! - `message` kosong tanpa `image_buffer` → `Err("Message is required.")`;
//!   buffer kosong tetap dianggap gambar.
//! - `custom_profile` hanya disertakan kalau `instruction` tidak kosong.
//! - `image` disisipkan setelah field payload lain sebagai base64 standar.
//! - Respons sukses harus memiliki `status: true`; teks diambil dari
//!   `data.msg` lalu `msg`, `energy` dari `data.energy` (atau `null`).
//! - Pesan error diambil dari `msg` lalu `message`, fallback
//!   `Logic Bell request failed.`.

use base64::Engine;
use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};

use crate::common::encode_uri_component;

const API: &str = "https://api.termai.cc/api/chat/logic-bell";

fn opsi_teks(options: &Value, kunci: &str) -> Option<String> {
    options
        .get(kunci)
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn trim_atau(s: &str, bawaan: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        bawaan.to_string()
    } else {
        t.to_string()
    }
}

/// Kirim chat ke Logic Bell.
///
/// `options` berisi field tambahan (`message`, `instruction`, `senderId`,
/// `senderName`, `role`, `aiFullName`, `aiNickName`, `history`, `commands`).
pub fn chat(
    http: &dyn HttpGet,
    options: &Value,
    image_buffer: Option<&[u8]>,
    api_key: &str,
    bot_name: &str,
    owner_name: &str,
) -> Result<Value, HttpError> {
    let ada_gambar = image_buffer.is_some();
    let pesan = opsi_teks(options, "message").unwrap_or_default();

    if pesan.trim().is_empty() && !ada_gambar {
        return Err(HttpError {
            message: "Message is required.".to_string(),
        });
    }
    if api_key.is_empty() {
        return Err(HttpError {
            message: "API key logicBell belum diisi.".to_string(),
        });
    }

    let (full_name, nick_name) = nama_ai(options.get("aiFullName"), bot_name);

    let mut payload = Map::new();
    payload.insert(
        "text".to_string(),
        json!(teks_pesan(&pesan, options.get("history"), ada_gambar)),
    );
    let id = opsi_teks(options, "senderId")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "anonymous@s.whatsapp.net".to_string());
    payload.insert("id".to_string(), json!(id));
    payload.insert("fullainame".to_string(), json!(full_name));
    let nick = opsi_teks(options, "aiNickName")
        .map(|s| trim_atau(&s, &nick_name))
        .unwrap_or_else(|| nick_name.clone());
    payload.insert("nickainame".to_string(), json!(nick));
    let sender_name = trim_atau(
        &opsi_teks(options, "senderName").unwrap_or_default(),
        "User",
    );
    payload.insert("senderName".to_string(), json!(sender_name));
    payload.insert(
        "ownerName".to_string(),
        json!(trim_atau(owner_name, "Owner")),
    );
    payload.insert("date".to_string(), json!(iso8601_sekarang()));
    let role = trim_atau(
        &opsi_teks(options, "role").unwrap_or_default(),
        "Temen deket",
    );
    payload.insert("role".to_string(), json!(role));
    payload.insert(
        "msgtype".to_string(),
        json!(if ada_gambar { "image" } else { "text" }),
    );
    let custom_profile = opsi_teks(options, "instruction")
        .unwrap_or_default()
        .trim()
        .to_string();
    if !custom_profile.is_empty() {
        payload.insert("custom_profile".to_string(), json!(custom_profile));
    }
    payload.insert(
        "commands".to_string(),
        match options.get("commands") {
            Some(Value::Array(a)) => Value::Array(a.clone()),
            _ => json!([]),
        },
    );
    if let Some(gambar) = image_buffer {
        payload.insert(
            "image".to_string(),
            json!(base64::engine::general_purpose::STANDARD.encode(gambar)),
        );
    }

    let res = http.call(
        &HttpCall::post(format!("{API}?key={}", encode_uri_component(api_key)))
            .header("Content-Type", "application/json")
            .json(&Value::Object(payload)),
    )?;

    let data = res.json().unwrap_or(Value::Null);
    if data.get("status").and_then(Value::as_bool) != Some(true) {
        let pesan = data
            .get("msg")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                data.get("message")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("Logic Bell request failed.");
        return Err(HttpError {
            message: pesan.to_string(),
        });
    }

    let teks_lolos = data
        .get("data")
        .and_then(|d| d.get("msg"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            data.get("msg")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("")
        .trim()
        .to_string();
    let energy = data
        .get("data")
        .and_then(|d| d.get("energy"))
        .cloned()
        .unwrap_or(Value::Null);

    Ok(json!({
        "text": teks_lolos,
        "raw": data,
        "model": "logic-bell",
        "energy": energy,
    }))
}

/// Nama AI lengkap beserta nickname (kata pertama); fallback `bot_name` lalu
/// `"AI Assistant"`.
fn nama_ai(ai_full_name: Option<&Value>, bot_name: &str) -> (String, String) {
    let penuh = ai_full_name
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let bot = bot_name.trim();
            (!bot.is_empty()).then(|| bot.to_string())
        })
        .unwrap_or_else(|| "AI Assistant".to_string());
    let nickname = penuh
        .split_whitespace()
        .next()
        .unwrap_or("Foto")
        .to_string();
    (penuh, nickname)
}

/// Susun teks pesan: riwayat terakhir, penanda gambar, lalu pesan saat ini.
fn teks_pesan(message: &str, history: Option<&Value>, ada_gambar: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    let riwayat = teks_riwayat(history);
    if !riwayat.is_empty() {
        parts.push(riwayat);
    }
    if ada_gambar {
        parts.push(
            "User mengirim gambar. Jika gambar bisa dianalisis, gunakan konteks itu saat menjawab."
                .to_string(),
        );
    }
    let pesan = message.trim();
    let isi = if pesan.is_empty() {
        "(gambar tanpa teks)".to_string()
    } else {
        pesan.to_string()
    };
    parts.push(format!("Pesan user saat ini:\n{isi}"));
    parts.join("\n\n")
}

/// Sepuluh pesan terakhir dari riwayat, satu baris per pesan.
fn teks_riwayat(history: Option<&Value>) -> String {
    let Some(items) = history.and_then(Value::as_array) else {
        return String::new();
    };
    let mulai = items.len().saturating_sub(10);
    let mut lines: Vec<String> = Vec::new();
    for item in &items[mulai..] {
        let role = if item.get("role").and_then(Value::as_str) == Some("assistant") {
            "AI"
        } else {
            "User"
        };
        let Some(content) = item.get("content").and_then(Value::as_str) else {
            continue;
        };
        let content = content.trim();
        if !content.is_empty() {
            lines.push(format!("{role}: {content}"));
        }
    }
    if lines.is_empty() {
        return String::new();
    }
    format!("Riwayat percakapan:\n{}", lines.join("\n"))
}

/// Waktu sekarang dalam UTC format ISO 8601 dengan milidetik dan akhiran `Z`.
fn iso8601_sekarang() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Stub `HttpGet` tanpa jaringan: mencatat permintaan, membalas body tetap.
    #[derive(Debug, Default)]
    struct StubHttp {
        permintaan: Mutex<Vec<oktz_plugin_api::HttpCall>>,
        balasan: String,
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
            Ok(oktz_plugin_api::HttpResponse {
                status: 200,
                body: oktz_plugin_api::HttpBody::Bytes {
                    data: std::sync::Arc::from(self.balasan.as_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    fn stub(balasan: &str) -> StubHttp {
        StubHttp {
            permintaan: Mutex::new(Vec::new()),
            balasan: balasan.to_string(),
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

    #[test]
    fn sukses_mengirim_payload_lengkap() {
        let http = stub(r#"{"status":true,"data":{"msg":"Halo","energy":7}}"#);
        let hasil = chat(
            &http,
            &json!({
                "message": "halo",
                "instruction": "  prophet",
                "senderId": "628@s.whatsapp.net",
                "senderName": " Budi ",
                "role": "Teman dekat",
                "commands": ["a", "b"]
            }),
            None,
            "kunci api",
            "Aria Bot",
            "Owner Name",
        )
        .unwrap();

        assert_eq!(hasil["text"], "Halo");
        assert_eq!(hasil["model"], "logic-bell");
        assert_eq!(hasil["energy"], 7);
        assert_eq!(hasil["raw"]["data"]["msg"], "Halo");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(
            p[0].url,
            "https://api.termai.cc/api/chat/logic-bell?key=kunci%20api"
        );
        let cari = p[0]
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.clone());
        assert_eq!(cari.as_deref(), Some("application/json"));

        let body = body_json(&p[0]);
        assert_eq!(body["id"], "628@s.whatsapp.net");
        assert_eq!(body["fullainame"], "Aria Bot");
        assert_eq!(body["nickainame"], "Aria", "kata pertama dari fullName");
        assert_eq!(body["senderName"], "Budi", "selalu di-trim");
        assert_eq!(body["ownerName"], "Owner Name");
        assert_eq!(body["role"], "Teman dekat");
        assert_eq!(body["msgtype"], "text");
        assert_eq!(body["custom_profile"], "prophet");
        assert_eq!(body["commands"], json!(["a", "b"]));
        assert_eq!(body["text"], "Pesan user saat ini:\nhalo");
        assert!(
            body["date"].as_str().unwrap().ends_with('Z'),
            "date harus ISO dengan Z: {}",
            body["date"]
        );
        assert!(
            body.get("image").is_none(),
            "tanpa gambar tidak ada key image"
        );
    }

    #[test]
    fn nilai_bawaan_dipakai_kala_option_kosong() {
        let http = stub(r#"{"status":true}"#);
        chat(&http, &json!({"message": "hi"}), None, "k", "", "").unwrap();
        let p = http.permintaan.lock().unwrap();
        let body = body_json(&p[0]);
        assert_eq!(body["id"], "anonymous@s.whatsapp.net");
        assert_eq!(body["fullainame"], "AI Assistant");
        assert_eq!(body["nickainame"], "AI", "kata pertama dari 'AI Assistant'");
        assert_eq!(body["senderName"], "User");
        assert_eq!(body["ownerName"], "Owner");
        assert_eq!(body["role"], "Temen deket");
        assert_eq!(body["commands"], json!([]));
        assert_eq!(body["text"], "Pesan user saat ini:\nhi");
        assert!(
            body.get("custom_profile").is_none(),
            "instruction kosong berarti key tidak disertakan"
        );
    }

    #[test]
    fn pesan_kosong_tanpa_gambar_melempar_sebelum_request() {
        let http = stub(r#"{"status":true}"#);
        let salah = chat(&http, &json!({"message": "   "}), None, "k", "", "").unwrap_err();
        assert_eq!(salah.message, "Message is required.");
        assert!(http.permintaan.lock().unwrap().is_empty());

        // `message` tidak ada sama sekali juga ditolak.
        let salah = chat(&http, &json!({}), None, "k", "", "").unwrap_err();
        assert_eq!(salah.message, "Message is required.");
    }

    #[test]
    fn kunci_kosong_melempar_tanpa_request() {
        let http = stub(r#"{"status":true}"#);
        let salah = chat(&http, &json!({"message": "hi"}), None, "", "", "").unwrap_err();
        assert_eq!(salah.message, "API key logicBell belum diisi.");
        assert!(http.permintaan.lock().unwrap().is_empty());
    }

    #[test]
    fn status_salah_membawa_pesan_dari_msg_lalu_message_lalu_bawaan() {
        let http = stub(r#"{"status":false,"msg":"kuota habis"}"#);
        let salah = chat(&http, &json!({"message": "hi"}), None, "k", "", "").unwrap_err();
        assert_eq!(salah.message, "kuota habis");

        let http = stub(r#"{"message":"diminta tuyep"}"#);
        let salah = chat(&http, &json!({"message": "hi"}), None, "k", "", "").unwrap_err();
        assert_eq!(salah.message, "diminta tuyep");

        let http = stub(r#"{"status":false}"#);
        let salah = chat(&http, &json!({"message": "hi"}), None, "k", "", "").unwrap_err();
        assert_eq!(salah.message, "Logic Bell request failed.");
    }

    #[test]
    fn gambar_mengubah_msgtype_dan_menambah_base64() {
        let http = stub(r#"{"status":true,"data":{"msg":"ini kucing"}}"#);
        let hasil = chat(
            &http,
            &json!({"message": "", "aiFullName": "Zen Sensei"}),
            Some(b"PNG"),
            "k",
            "",
            "",
        )
        .unwrap();
        assert_eq!(hasil["text"], "ini kucing");
        assert_eq!(hasil["energy"], Value::Null, "energy hilang jadi null");

        let p = http.permintaan.lock().unwrap();
        let body = body_json(&p[0]);
        assert_eq!(body["msgtype"], "image");
        assert_eq!(body["image"], "UE5H");
        assert_eq!(body["fullainame"], "Zen Sensei");
        assert_eq!(body["nickainame"], "Zen");
        // Tanpa teks pesan, isi pesan memakai placeholder gambar.
        assert_eq!(
            body["text"],
            "User mengirim gambar. Jika gambar bisa dianalisis, gunakan konteks itu saat menjawab.\n\n\
             Pesan user saat ini:\n(gambar tanpa teks)"
        );
    }

    #[test]
    fn riwayat_mengambil_sepuluh_pesan_terakhir_dan_menandai_peran() {
        let mut items: Vec<Value> = (0..12)
            .map(|i| json!({"role": "user", "content": format!("pesan {i}")}))
            .collect();
        items.push(json!({"role": "assistant", "content": "  jawaban AI  "}));
        items.push(json!({"role": "user", "content": "   "}));
        let http = stub(r#"{"status":true,"data":{"msg":"ok"}}"#);
        chat(
            &http,
            &json!({"message": "sekarang", "history": items}),
            None,
            "k",
            "",
            "",
        )
        .unwrap();
        let p = http.permintaan.lock().unwrap();
        let body = body_json(&p[0]);
        let text = body["text"].as_str().unwrap();
        // 10 terakhir dari 14 pesan: mulai dari "pesan 4"; yang kosong terbuang.
        assert!(
            text.starts_with("Riwayat percakapan:\nUser: pesan 4\n"),
            "{text}"
        );
        // Riwayat dan pesan sekarang dipisah satu baris kosong.
        assert!(
            text.contains("AI: jawaban AI\n\nPesan user saat ini:\nsekarang"),
            "{text}"
        );
        assert!(!text.contains("pesan 3"), "{text}");
    }

    #[test]
    fn riwayat_bukan_array_menghasilkan_teks_tanpa_riwayat() {
        let http = stub(r#"{"status":true,"data":{"msg":"ok"}}"#);
        chat(
            &http,
            &json!({"message": "hi", "history": "bukan array"}),
            None,
            "k",
            "",
            "",
        )
        .unwrap();
        let p = http.permintaan.lock().unwrap();
        let body = body_json(&p[0]);
        assert_eq!(body["text"], "Pesan user saat ini:\nhi");
    }

    #[test]
    fn iso8601_memiliki_milidetik_dan_z() {
        let iso = iso8601_sekarang();
        assert_eq!(iso.len(), 24, "format YYYY-MM-DDTHH:MM:SS.mmmZ: {iso}");
        assert!(iso.ends_with('Z'), "{iso}");
        assert!(chrono::DateTime::parse_from_rfc3339(&iso).is_ok(), "{iso}");
    }
}
