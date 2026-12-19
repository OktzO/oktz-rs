//! 10 karakter anime terpopuler dari izuka-api.

use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use serde_json::Value;

/// Endpoint tunggal.
const ENDPOINT: &str = "https://my.izuka-api.xyz/api/anime/top-anime";

/// Jumlah maksimum karakter yang ditampilkan.
const MAX_ITEMS: usize = 10;

/// Kalimat saat data tidak lengkap.
const NO_DATA: &str = "Maaf, sistem gagal mengambil daftar Top Anime.";

/// Kalimat saat request-nya sendiri gagal.
const SERVER_ERROR: &str = "Maaf, terjadi kesalahan saat menghubungi server. Silakan coba lagi.";

/// Nilai teks apa adanya; nilai JSON lain dirender kompak, field hilang `-`.
fn interp(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => "-".to_string(),
    }
}

/// Nilai JSON dianggap ada bila bukan `null`, `false`, `0`, atau string kosong.
fn has_value(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn render_list(list: &Value) -> String {
    let mut txt = crate::common::i18n_tr("plugins.topanime.k74d09a5e42");
    txt.push_str(&crate::common::i18n_tr("plugins.topanime.k54774de27c"));

    let entries = list.as_array().map(Vec::as_slice).unwrap_or(&[]);
    for character in entries.iter().take(MAX_ITEMS) {
        txt.push_str(&format!(
            "*{} - {}*\n",
            interp(character.get("rank")),
            interp(character.get("name"))
        ));
        txt.push_str(&format!(
            "- *Jepang:* {}\n",
            interp(character.get("japanese"))
        ));
        txt.push_str(&format!("- *Anime:* {}\n", interp(character.get("anime"))));
        txt.push_str(&format!(
            "- *Favorit:* {} | *Votes:* {}\n\n",
            interp(character.get("favorites")),
            interp(character.get("votes"))
        ));
    }

    let tampil = entries.len().min(MAX_ITEMS);
    txt.push_str(&format!("_Menampilkan {tampil} karakter teratas._"));
    txt
}

fn first_image(list: &Value) -> Option<String> {
    list.as_array()?
        .first()?
        .get("image")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[plugin(
    name = "topanime",
    alias = ["top-anime", "waifutop"],
    category = "anime",
    description = "Melihat daftar karakter anime / waifu terpopuler",
    usage = ".topanime",
    cooldown = 5,
    energi = 1,
    is_enabled = true,
    is_owner = false,
    is_premium = false,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn topanime(ctx: Ctx) -> Reply {
    let Ok(res) = ctx.http.get(ENDPOINT) else {
        return Reply::text(SERVER_ERROR).with_reaction("❌");
    };
    let Some(data) = res.json() else {
        return Reply::text(SERVER_ERROR).with_reaction("❌");
    };

    if !has_value(data.get("status")) {
        return Reply::text(NO_DATA).with_reaction("❌");
    }
    let Some(result) = data.get("result").filter(|v| has_value(Some(v))) else {
        return Reply::text(NO_DATA).with_reaction("❌");
    };
    let Some(list) = result.get("result").filter(|v| has_value(Some(v))) else {
        return Reply::text(NO_DATA).with_reaction("❌");
    };

    let txt = render_list(list);
    match first_image(list) {
        Some(url) => Reply::image(MediaSource::url(url), txt).with_reaction("✅"),
        None => Reply::text(txt).with_reaction("✅"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Stub {
        resp: Option<String>,
        seen: Mutex<Vec<String>>,
    }

    impl Stub {
        fn ok(body: &str) -> Arc<Stub> {
            Arc::new(Stub {
                resp: Some(body.to_string()),
                seen: Mutex::new(Vec::new()),
            })
        }
        fn offline() -> Arc<Stub> {
            Arc::new(Stub {
                resp: None,
                seen: Mutex::new(Vec::new()),
            })
        }
        fn respond(&self) -> Result<HttpResponse, HttpError> {
            let Some(text) = &self.resp else {
                return Err(oktz_plugin_api::HttpError {
                    message: "offline".into(),
                });
            };
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(text.clone().into_bytes()),
                    mimetype: Some("application/json".into()),
                },
                headers: vec![],
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.into());
            self.respond()
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unimplemented!("plugin ini hanya GET")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("plugin ini hanya GET")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!("plugin ini hanya GET")
        }
    }

    fn run(http: Arc<Stub>) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "topanime".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            http,
            ..Default::default()
        };
        (oktz_plugin_api::find("topanime").unwrap().handler)(ctx)
    }

    fn body(r: &Reply) -> &str {
        r.text_body().expect("harus ada teks")
    }

    fn emoji(r: &Reply) -> &str {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => emoji,
            other => panic!("harus dibungkus reaksi, dapat {other:?}"),
        }
    }

    /// Satu entri dengan field lengkap supaya render bisa diuji terpisah.
    fn entry(rank: i64, name: &str, image: Option<&str>) -> Value {
        serde_json::json!({
            "rank": rank,
            "name": name,
            "japanese": format!("{name} JP"),
            "anime": format!("Anime {name}"),
            "favorites": rank * 1000,
            "votes": rank * 10,
            "image": image,
        })
    }

    #[test]
    fn registers_with_expected_config() {
        let p = oktz_plugin_api::find("topanime").unwrap();
        assert_eq!(p.meta.name, "topanime");
        assert_eq!(p.meta.alias, ["top-anime", "waifutop"]);
        assert_eq!(p.meta.category, "anime");
        assert_eq!(
            p.meta.description,
            "Melihat daftar karakter anime / waifu terpopuler"
        );
        assert_eq!(p.meta.usage, ".topanime");
        assert_eq!(p.meta.example, "");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 1);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium && !p.meta.is_admin);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for k in ["topanime", "top-anime", "waifutop"] {
            assert_eq!(
                oktz_plugin_api::find(k).map(|p| p.meta.name.as_str()),
                Some("topanime"),
                "key {k} salah resolve"
            );
        }
    }

    #[test]
    fn a_normal_list_becomes_an_image_with_the_caption() {
        let payload = serde_json::json!({
            "status": true,
            "result": { "result": [
                entry(1, "Gojo", Some("https://cdn.example/gojo.png")),
                entry(2, "Yuji", Some("https://cdn.example/yuji.png")),
            ]}
        });
        let r = run(Stub::ok(&payload.to_string()));
        let Some(MediaSource::Url { url, .. }) = r.media_source() else {
            panic!("gambar entri pertama harus jadi media URL");
        };
        assert_eq!(url, "https://cdn.example/gojo.png");
        assert_eq!(emoji(&r), "✅");

        let t = body(&r);
        assert!(t.starts_with("🏆 *TOP ANIME CHARACTERS (WAIFU LIST)* 🏆\n\n"));
        assert!(t.contains("*1 - Gojo*"), "{t}");
        assert!(t.contains("- *Jepang:* Gojo JP"), "{t}");
        assert!(t.contains("- *Favorit:* 1000 | *Votes:* 10"), "{t}");
        assert!(t.ends_with("_Menampilkan 2 karakter teratas._"), "{t}");
    }

    #[test]
    fn at_most_ten_entries_are_rendered() {
        let list: Vec<Value> = (1..=15).map(|i| entry(i, &format!("C{i}"), None)).collect();
        let txt = render_list(&Value::Array(list));
        assert!(txt.contains("*10 - C10*"), "entri ke-10 ikut");
        assert!(!txt.contains("*11 - C11*"), "entri ke-11 harus terpotong");
        assert!(txt.ends_with("_Menampilkan 10 karakter teratas._"), "{txt}");
    }

    #[test]
    fn a_list_without_a_leading_image_falls_back_to_plain_text() {
        let payload = serde_json::json!({
            "status": true,
            "result": { "result": [entry(1, "Gojo", None)] }
        });
        let r = run(Stub::ok(&payload.to_string()));
        assert!(!r.has_media(), "tanpa gambar tidak boleh jadi Reply::Image");
        assert!(body(&r).contains("*1 - Gojo*"));
        assert_eq!(emoji(&r), "✅");
    }

    #[test]
    fn an_empty_list_still_renders_the_frame() {
        let payload = serde_json::json!({ "status": true, "result": { "result": [] } });
        let r = run(Stub::ok(&payload.to_string()));
        assert!(!r.has_media());
        assert!(body(&r).ends_with("_Menampilkan 0 karakter teratas._"));
    }

    #[test]
    fn missing_or_false_status_reports_failure() {
        for payload in [
            serde_json::json!({ "status": false, "result": { "result": [] } }),
            serde_json::json!({ "status": true }),
            serde_json::json!({ "status": true, "result": {} }),
            serde_json::json!({ "status": true, "result": { "result": null } }),
        ] {
            let r = run(Stub::ok(&payload.to_string()));
            assert_eq!(body(&r), NO_DATA, "{payload}");
            assert_eq!(emoji(&r), "❌");
        }
    }

    #[test]
    fn a_dead_server_or_a_non_json_body_reports_the_server_error() {
        let r = run(Stub::offline());
        assert_eq!(body(&r), SERVER_ERROR);
        assert_eq!(emoji(&r), "❌");

        let r = run(Stub::ok("bukan json"));
        assert_eq!(body(&r), SERVER_ERROR);
    }

    #[test]
    fn non_array_list_renders_an_empty_frame() {
        for payload in [
            r#"{"status":true,"result":{"result":{"a":1}}}"#,
            r#"{"status":true,"result":{"result":"abc"}}"#,
        ] {
            let r = run(Stub::ok(payload));
            assert!(!r.has_media(), "bukan array tidak punya gambar");
            let t = body(&r);
            assert!(t.ends_with("_Menampilkan 0 karakter teratas._"), "{t}");
            assert_eq!(emoji(&r), "✅");
        }
    }

    #[test]
    fn missing_fields_render_with_dash_fallback() {
        let txt = render_list(&serde_json::json!([{}]));
        assert!(txt.contains("*- - -*"), "{txt}");
    }
}
