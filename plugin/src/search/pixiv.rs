//! Cari artwork di Pixiv lewat endpoint pencarian publik `pixiv.net`.
//!
//! Hasil pencarian dikirim sebagai kartu `single_select` 1-10; tiap baris
//! menjalankan `pixivdl <id>` yang mengunduh gambar aslinya.

#![allow(clippy::unnecessary_map_or)]

use oktz_plugin_api::registry::InteractiveButton;
use oktz_plugin_api::{Ctx, Reply, plugin};
use serde_json::{Value, json};

use crate::tools::phisingataubukan::encode_uri_component;

const PIXIV_SEARCH: &str = "https://www.pixiv.net/ajax/search/artworks";

/// Guard kata kunci kosong.
pub(crate) fn butuh_query() -> String {
    crate::common::i18n_tr("plugins.pixiv.kd1e445338f")
}

/// Endpoint pencarian publik Pixiv.
pub(crate) fn api_url(query: &str) -> String {
    let q = encode_uri_component(query);
    format!("{PIXIV_SEARCH}/{q}?word={q}&order=date_d&mode=all&p=1&s_mode=s_tag&type=all&lang=en")
}

/// `${value}` di versi awal.
fn interp(value: Option<&Value>) -> String {
    match value {
        None => "-".to_string(),
        Some(Value::Null) => "null".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// `body.illustManga.data.slice(0, 10)`.
pub(crate) fn artworks(data: &Value) -> Vec<Value> {
    data.get("body")
        .and_then(|b| b.get("illustManga"))
        .and_then(|m| m.get("data"))
        .and_then(Value::as_array)
        .map(|a| a.iter().take(10).cloned().collect())
        .unwrap_or_default()
}

/// Kartu daftar: satu baris per artwork, id-nya command unduhan.
pub(crate) fn kartu(results: &[Value], query: &str, prefix: &str) -> Reply {
    let mut body = String::from("🎨 *ᴘɪxɪᴠ sᴇᴀʀᴄʜ*\n");
    body.push_str(&crate::common::i18n_tr_fill(
        "plugins.pixiv.k2fa1dfcb68",
        &[("p0", &format!("{}", query))],
    ));
    body.push_str(&crate::common::i18n_tr_fill(
        "plugins.pixiv.kbaa7bb9e54",
        &[("p0", &format!("{}", results.len()))],
    ));
    body.push_str(&crate::common::i18n_tr("plugins.pixiv.ka9ef94462d"));

    let rows: Vec<Value> = results
        .iter()
        .enumerate()
        .filter_map(|(i, art)| {
            let id = art.get("id").and_then(Value::as_str)?;
            let ai_label = if art.get("aiType").and_then(Value::as_i64) == Some(2) {
                " 🤖"
            } else {
                ""
            };
            let nsfw = if number_at_least_one(art.get("xRestrict")) {
                " 🔞"
            } else {
                ""
            };
            Some(json!({
                "header": format!("#{} {}", i + 1, interp(art.get("userName"))),
                "title": format!("{}{ai_label}{nsfw}", interp(art.get("title"))),
                "description": crate::common::i18n_tr_fill("plugins.pixiv.k960ffd07dd", &[("p0", &format!("{}", interp(art.get("width")))), ("p1", &format!("{}", interp(art.get("height")))), ("p2", &format!("{}", interp(art.get("pageCount"))))]),
                "id": format!("{prefix}pixivdl {id}"),
            }))
        })
        .collect();

    let params = json!({
        "title": "Pilih Artwork (1-10)",
        "sections": [{
            "title": "Klik salah satu untuk download",
            "highlight_label": "Artwork",
            "rows": rows,
        }],
    });

    Reply::interactive(body)
        .with_footer("Powered by Pixiv")
        .with_button_card(InteractiveButton::new("single_select", params))
}

/// `n > 0` — `ToNumber` versi awal: string angka ikut, `"abc"` jadi `NaN` (false),
/// `null` jadi `0` (false), `true` jadi `1` (true).
fn number_at_least_one(value: Option<&Value>) -> bool {
    let n = match value {
        None => return false,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else {
                t.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
        Some(Value::Bool(b)) => i32::from(*b) as f64,
        Some(Value::Null) => 0.0,
        Some(Value::Array(_)) | Some(Value::Object(_)) => f64::NAN,
    };
    n.is_finite() && n > 0.0
}

/// `data.error !== false` atau tidak ada artwork.
pub(crate) fn kosong(data: &Value) -> bool {
    data.get("error").and_then(Value::as_bool) != Some(false) || artworks(data).is_empty()
}

#[plugin(
    name = "pixiv",
    alias = ["pixivsearch", "caripixiv"],
    category = "search",
    description = "Cari artwork di Pixiv",
    usage = ".pixiv <query>",
    example = ".pixiv rem",
    cooldown = 5,
    energi = 2,
    is_enabled = true,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn pixiv(ctx: Ctx) -> Reply {
    let query = ctx.args.join(" ").trim().to_string();

    if query.is_empty() {
        return Reply::text(butuh_query());
    }

    // `await m.react("🔍")` di `:30` sudah jalan sebelum request.
    let Ok(res) = ctx.http.get(&api_url(&query)) else {
        return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
    };

    let data = res.json().unwrap_or(Value::Null);
    if kosong(&data) {
        return Reply::text(
            ctx.tr_fill("plugins.pixiv.kd96b81811d", &[("p0", &query.to_string())]),
        )
        .with_reaction("❌");
    }

    let results = artworks(&data);

    kartu(&results, &query, &ctx.prefix).with_reaction("🎨")
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    const ME: &str = "628111@s.whatsapp.net";

    #[derive(Debug)]
    struct Stub {
        body: Option<Value>,
        seen: Mutex<Vec<String>>,
    }

    impl Stub {
        fn with(v: Value) -> Arc<Stub> {
            Arc::new(Stub {
                body: Some(v),
                seen: Mutex::new(Vec::new()),
            })
        }
        fn offline() -> Arc<Stub> {
            Arc::new(Stub {
                body: None,
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            let v = self
                .body
                .clone()
                .ok_or_else(|| oktz_plugin_api::HttpError {
                    message: "offline".into(),
                })?;
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(v.to_string().into_bytes()),
                    mimetype: Some("application/json".into()),
                },
                headers: vec![],
            })
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
    }

    fn run(http: Arc<Stub>, text: &str) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "pixiv".into(),
            sender: ME.into(),
            chat: ME.into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            http,
            ..Default::default()
        };
        (oktz_plugin_api::find("pixiv").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .expect("harus ada teks")
            .to_string()
    }

    fn reaction_of(r: &Reply) -> Option<&str> {
        let mut cur = r;
        loop {
            match cur {
                Reply::Reaction { emoji, .. } => return Some(emoji),
                Reply::Mutate { reply, .. } => cur = reply,
                _ => return None,
            }
        }
    }

    #[test]
    fn registers_with_the_js_plugin_config() {
        let p = oktz_plugin_api::find("pixiv").unwrap();
        assert_eq!(p.meta.name, "pixiv");
        assert_eq!(p.meta.alias, ["pixivsearch", "caripixiv"]);
        assert_eq!(p.meta.category, "search");
        assert_eq!(p.meta.description, "Cari artwork di Pixiv");
        assert_eq!(p.meta.usage, ".pixiv <query>");
        assert_eq!(p.meta.example, ".pixiv rem");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 2);
        assert!(p.meta.is_enabled);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["pixivsearch", "caripixiv"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "pixiv");
        }
    }

    #[test]
    fn an_empty_query_asks_for_a_keyword() {
        let http = Stub::offline();
        for text in ["", "   ", "\t\n"] {
            assert_eq!(
                text_of(&run(http.clone(), text)),
                "❌ *Masukkan kata kunci pencarian!*\n\n> Contoh: .pixiv rem",
                "input {text:?}"
            );
        }
        assert!(http.seen.lock().unwrap().is_empty());
        assert_eq!(reaction_of(&run(Stub::offline(), "")), None);
    }

    #[test]
    fn a_hit_returns_a_single_select_card_with_ten_rows() {
        let http = Stub::with(serde_json::json!({
            "error": false,
            "body": { "illustManga": { "data": [
                { "id": "1", "title": "Fanart", "userName": "Seniman", "width": 1000,
                  "height": 1500, "pageCount": 2 },
            ] } },
        }));
        let r = run(http.clone(), "rem");
        let t = text_of(&r);
        assert_eq!(reaction_of(&r), Some("🎨"), "🔍 digantikan 🎨");
        assert!(
            t.starts_with("🎨 *ᴘɪxɪᴠ sᴇᴀʀᴄʜ*\n📝 *ᴋᴜᴇʀʛ:* rem\n📊 *ʜᴀsɪʟ:* 1 artwork\n\n"),
            "{t}"
        );
        assert!(t.contains("Pilih artwork 1-10"), "{t}");
        let mut cur = r.without_mutations();
        loop {
            cur = match cur {
                Reply::Reaction { reply, .. } | Reply::Mutate { reply, .. } => reply,
                lain => break,
            };
        }
        let Reply::Interactive { kartu } = cur else {
            panic!("harus kartu interaktif");
        };
        let rows = kartu.buttons[0].params["sections"][0]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["header"], "#1 Seniman");
        assert_eq!(rows[0]["title"], "Fanart");
        assert_eq!(rows[0]["description"], "📐 1000x1500 • 📄 2 page");
        assert_eq!(rows[0]["id"], ".pixivdl 1");
        assert_eq!(
            http.seen.lock().unwrap()[0],
            "https://www.pixiv.net/ajax/search/artworks/rem?word=rem&order=date_d&mode=all&p=1&s_mode=s_tag&type=all&lang=en"
        );
    }

    #[test]
    fn ai_and_nsfw_badges_attach_without_a_space() {
        let body = serde_json::json!({
            "error": false,
            "body": { "illustManga": { "data": [
                { "id": "1", "title": "AI", "aiType": 2, "xRestrict": 1 },
                { "id": "2", "title": "AI saja", "aiType": 2, "xRestrict": 0 },
                { "id": "3", "title": "NSFW saja", "xRestrict": 3 },
                { "id": "4", "title": "Bersih", "xRestrict": 0 },
            ] } },
        });
        let Reply::Interactive { kartu } = kartu(&artworks(&body), "q", ".") else {
            panic!("harus kartu interaktif");
        };
        let rows = kartu.buttons[0].params["sections"][0]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows[0]["title"], "AI 🤖 🔞");
        assert_eq!(rows[1]["title"], "AI saja 🤖");
        assert_eq!(rows[2]["title"], "NSFW saja 🔞");
        assert_eq!(rows[3]["title"], "Bersih");
    }

    #[test]
    fn only_ten_artworks_are_listed() {
        let data: Vec<Value> = (0..13)
            .map(|i| serde_json::json!({ "id": i.to_string(), "title": format!("Art {i}") }))
            .collect();
        let body =
            serde_json::json!({ "error": false, "body": { "illustManga": { "data": data } } });
        let Reply::Interactive { kartu } = kartu(&artworks(&body), "q", ".") else {
            panic!("harus kartu interaktif");
        };
        assert!(
            kartu.body.contains("📊 *ʜᴀsɪʟ:* 10 artwork"),
            "{}",
            kartu.body
        );
        let rows = kartu.buttons[0].params["sections"][0]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 10);
        assert_eq!(rows[9]["title"], "Art 9");
    }

    #[test]
    fn every_empty_or_broken_shape_reports_no_result() {
        for body in [
            serde_json::json!({ "error": true, "message": "Invalid request." }),
            serde_json::json!({ "error": false, "body": { "illustManga": { "data": [] } } }),
            serde_json::json!({ "error": false }),
            serde_json::json!({}),
            serde_json::json!(null),
            serde_json::json!("bukan json"),
        ] {
            assert!(kosong(&body), "body {body}");
            let r = run(Stub::with(body), "rem");
            assert_eq!(
                text_of(&r),
                "❌ *Tidak ditemukan hasil untuk:* rem",
                "body harus menolak"
            );
            assert_eq!(reaction_of(&r), Some("❌"));
        }
    }

    #[test]
    fn a_transport_failure_reports_the_error_template() {
        let r = run(Stub::offline(), "rem");
        assert_eq!(
            text_of(&r),
            crate::common::error_template_bawaan(".", "pixiv")
        );
        assert_eq!(reaction_of(&r), Some("☢"));
    }

    #[test]
    fn odd_and_very_long_queries_do_not_panic() {
        for input in ["<b>", "a|b", "🎨", "'\"", "a\u{202e}b", "%zz"] {
            let r = run(
                Stub::with(
                    serde_json::json!({ "error": false, "body": { "illustManga": { "data": [] } } }),
                ),
                input,
            );
            assert!(text_of(&r).contains("Tidak ditemukan"), "input {input:?}");
        }
        let panjang = "a".repeat(5000);
        let r = run(Stub::offline(), &panjang);
        assert_eq!(
            text_of(&r),
            crate::common::error_template_bawaan(".", "pixiv")
        );
    }

    #[test]
    fn missing_artwork_fields_print_a_dash() {
        let body = serde_json::json!({ "error": false, "body": { "illustManga": { "data": [ { "id": "9" } ] } } });
        let Reply::Interactive { kartu } = kartu(&artworks(&body), "q", ".") else {
            panic!("harus kartu interaktif");
        };
        let rows = kartu.buttons[0].params["sections"][0]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows[0]["header"], "#1 -");
        assert_eq!(rows[0]["title"], "-");
        assert_eq!(rows[0]["description"], "📐 -x- • 📄 - page");
        assert_eq!(rows[0]["id"], ".pixivdl 9");
    }
}
