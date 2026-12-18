//! Unduh satu gambar Pixiv dari baris kartu `.pixiv`.

use oktz_plugin_api::{Ctx, HttpCall, HttpGet, MediaSource, Reply, plugin};
use serde_json::Value;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";
const REFERER: &str = "https://www.pixiv.net/";

/// Guard id kosong.
pub(crate) fn butuh_id() -> String {
    "❌ Pilih artwork lewat `.pixiv <query>` dulu.".to_string()
}

/// Endpoint detail ilust.
pub(crate) fn detail_url(id: &str) -> String {
    format!("https://www.pixiv.net/ajax/illust/{id}")
}

/// Id Pixiv selalu angka.
pub(crate) fn id_valid(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

fn teks(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => "-".to_string(),
        Some(other) => other.to_string(),
    }
}

/// `urls.original`, cadangan `urls.regular`.
fn url_gambar(body: &Value) -> Option<String> {
    let urls = body.get("body")?.get("urls")?;
    ["original", "regular"]
        .iter()
        .find_map(|k| urls.get(*k).and_then(Value::as_str))
        .filter(|u| u.starts_with("http"))
        .map(str::to_string)
}

fn mimetype(url: &str) -> &'static str {
    let tanpa_query = url.split(['?', '#']).next().unwrap_or(url);
    if tanpa_query.ends_with(".png") {
        "image/png"
    } else if tanpa_query.ends_with(".gif") {
        "image/gif"
    } else if tanpa_query.ends_with(".webp") {
        "image/webp"
    } else {
        "image/jpeg"
    }
}

fn caption(body: &Value, id: &str) -> String {
    let b = body.get("body").unwrap_or(&Value::Null);
    format!(
        "🎨 *{}*\n👤 {}\n🔗 https://www.pixiv.net/artworks/{id}",
        teks(b.get("title")),
        teks(b.get("userName")),
    )
}

#[plugin(
    name = "pixivdl",
    alias = ["pixiv-ambil", "pixivdownload"],
    category = "search",
    description = "Download gambar hasil .pixiv",
    usage = ".pixivdl <id>",
    example = ".pixivdl 153102365",
    cooldown = 5,
    energi = 1,
    is_enabled = true,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn pixivdl(ctx: Ctx) -> Reply {
    let id = ctx.text.trim();

    if id.is_empty() {
        return Reply::text(butuh_id());
    }
    if !id_valid(id) {
        return Reply::text(ctx.tr("plugins.pixivdl.kf8037e5cc4").to_string());
    }

    let detail = ctx.http.call(
        &HttpCall::get(detail_url(id))
            .header("user-agent", UA)
            .header("Referer", REFERER)
            .with_timeout(30_000),
    );
    let Ok(detail) = detail else {
        return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
    };
    let body = detail.json().unwrap_or(Value::Null);
    if body.get("error").and_then(Value::as_bool) != Some(false) {
        return Reply::text(ctx.tr("plugins.pixivdl.k37f6d9d304").to_string()).with_reaction("❌");
    }
    let Some(image_url) = url_gambar(&body) else {
        return Reply::text(ctx.tr("plugins.pixivdl.k665901aea6").to_string()).with_reaction("❌");
    };

    let gambar = ctx.http.call(
        &HttpCall::get(&image_url)
            .header("user-agent", UA)
            .header("Referer", REFERER)
            .with_timeout(30_000),
    );
    let Ok(gambar) = gambar else {
        return Reply::text(ctx.tr("plugins.pixivdl.k0f1b9ce52b").to_string()).with_reaction("❌");
    };
    if !(200..300).contains(&gambar.status) {
        return Reply::text(ctx.tr("plugins.pixivdl.k0f1b9ce52b").to_string()).with_reaction("❌");
    }
    let data = gambar.body.bytes().to_vec();
    if data.is_empty() {
        return Reply::text(ctx.tr("plugins.pixivdl.k0f1b9ce52b").to_string()).with_reaction("❌");
    }

    Reply::image(
        MediaSource::bytes(data).with_mimetype(mimetype(&image_url)),
        caption(&body, id),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    const ME: &str = "628111@s.whatsapp.net";

    #[derive(Debug)]
    struct Stub {
        detail: Option<Value>,
        gambar: Option<Vec<u8>>,
        seen: Mutex<Vec<HttpCall>>,
    }

    impl Stub {
        fn baru(detail: Value) -> Arc<Stub> {
            Arc::new(Stub {
                detail: Some(detail),
                gambar: Some(vec![0xff, 0xd8, 0xff]),
                seen: Mutex::new(Vec::new()),
            })
        }
        fn offline() -> Arc<Stub> {
            Arc::new(Stub {
                detail: None,
                gambar: None,
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    fn resp(data: Vec<u8>) -> HttpResponse {
        HttpResponse {
            status: 200,
            body: HttpBody::Bytes {
                data: Arc::from(data),
                mimetype: None,
            },
            headers: vec![],
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.call(&HttpCall::get(url))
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
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            if req.url.contains("/ajax/illust/") {
                return self
                    .detail
                    .clone()
                    .map(|v| resp(v.to_string().into_bytes()))
                    .ok_or_else(|| HttpError {
                        message: "offline".into(),
                    });
            }
            self.gambar.clone().map(resp).ok_or_else(|| HttpError {
                message: "offline".into(),
            })
        }
    }

    fn run(http: Arc<Stub>, text: &str) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "pixivdl".into(),
            sender: ME.into(),
            chat: ME.into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            http,
            ..Default::default()
        };
        (oktz_plugin_api::find("pixivdl").unwrap().handler)(ctx)
    }

    fn detail() -> Value {
        serde_json::json!({
            "error": false,
            "body": {
                "title": "Fanart",
                "userName": "Seniman",
                "urls": {
                    "original": "https://i.pximg.net/img-original/img/2026/12/11/16/57/48/153102365_p0.png",
                    "regular": "https://i.pximg.net/img-master/img/2026/12/11/16/57/48/153102365_p0_master1200.jpg",
                }
            }
        })
    }

    #[test]
    fn registers_with_the_plugin_config() {
        let p = oktz_plugin_api::find("pixivdl").unwrap();
        assert_eq!(p.meta.name, "pixivdl");
        assert_eq!(p.meta.alias, ["pixiv-ambil", "pixivdownload"]);
        assert_eq!(p.meta.category, "search");
        assert_eq!(p.meta.usage, ".pixivdl <id>");
        assert!(p.meta.is_enabled);
    }

    #[test]
    fn an_empty_or_non_numeric_id_is_refused_without_a_request() {
        let http = Stub::offline();
        assert_eq!(
            run(http.clone(), "").text_body(),
            Some("❌ Pilih artwork lewat `.pixiv <query>` dulu.")
        );
        assert_eq!(
            run(http.clone(), "abc").text_body(),
            Some("❌ ID artwork tidak valid.")
        );
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn the_original_is_downloaded_with_the_pixiv_referer_and_sent_as_an_image() {
        let http = Stub::baru(detail());
        let r = run(http.clone(), "153102365");
        match r.without_mutations() {
            Reply::Image { media, caption, .. } => {
                match media.as_ref().unwrap() {
                    MediaSource::Bytes { data, mimetype } => {
                        assert_eq!(data.as_ref(), &[0xff, 0xd8, 0xff]);
                        assert_eq!(mimetype.as_deref(), Some("image/png"));
                    }
                    lain => panic!("harus bytes, dapat {lain:?}"),
                }
                assert_eq!(
                    caption,
                    "🎨 *Fanart*\n👤 Seniman\n🔗 https://www.pixiv.net/artworks/153102365"
                );
            }
            lain => panic!("harus image, dapat {lain:?}"),
        }
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].url, "https://www.pixiv.net/ajax/illust/153102365");
        assert_eq!(
            seen[1].url,
            "https://i.pximg.net/img-original/img/2026/12/11/16/57/48/153102365_p0.png"
        );
        for req in seen.iter() {
            assert!(
                req.headers
                    .iter()
                    .any(|(k, v)| k == "Referer" && v == REFERER)
            );
        }
    }

    #[test]
    fn regular_is_the_fallback_when_original_is_missing() {
        let mut d = detail();
        d["body"]["urls"] = serde_json::json!({
            "regular": "https://i.pximg.net/img-master/img/x/153102365_p0_master1200.jpg"
        });
        let http = Stub::baru(d);
        let r = run(http.clone(), "153102365");
        assert!(r.media_source().is_some());
        assert!(http.seen.lock().unwrap()[1].url.ends_with("master1200.jpg"));
    }

    #[test]
    fn a_failed_detail_reports_the_template_and_a_failed_image_reports_the_branch() {
        let r = run(Stub::offline(), "153102365");
        assert_eq!(
            r.text_body(),
            Some(crate::common::error_template_bawaan(".", "pixivdl").as_str())
        );

        let http = Stub {
            detail: Some(detail()),
            gambar: None,
            seen: Mutex::new(Vec::new()),
        };
        let r = run(Arc::new(http), "153102365");
        assert_eq!(r.text_body(), Some("❌ Gagal mengunduh gambar."));
    }

    #[test]
    fn an_error_envelope_and_a_missing_image_url_are_refused() {
        let mut d = detail();
        d["error"] = serde_json::json!(true);
        assert_eq!(
            run(Stub::baru(d), "153102365").text_body(),
            Some("❌ Artwork tidak ditemukan.")
        );

        let mut d = detail();
        d["body"]["urls"] = serde_json::json!({});
        assert_eq!(
            run(Stub::baru(d), "153102365").text_body(),
            Some("❌ Gambar tidak ditemukan.")
        );
    }
}
