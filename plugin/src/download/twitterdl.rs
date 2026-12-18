use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use serde_json::Value;

const BAD_LINK: &str = "❌ *Link X/Twitter-nya mana nih?*\n\n> Masukkan link post X yang mau diunduh.\n\nContoh: `.xdl https://x.com/user/status/123`";
const NO_MEDIA: &str = "❌ *Tweet ini tidak punya video atau foto.*";
const FAILED: &str =
    "⚠️ *Gagal mengambil tweet.*\n\n> Post privat, sudah dihapus, atau link-nya salah.";

fn media_reply(item: &Value, caption: &str) -> Reply {
    let url = item.get("url").and_then(Value::as_str).unwrap_or("");
    let source = MediaSource::url(url);
    match item.get("type").and_then(Value::as_str) {
        Some("video") => Reply::video(source, caption),
        Some("gif") => Reply::video_gif(source, caption),
        _ => Reply::image(source, caption),
    }
}

fn caption(post: &Value, jumlah: usize) -> String {
    let name = post.get("name").and_then(Value::as_str).unwrap_or("");
    let author = post.get("author").and_then(Value::as_str).unwrap_or("");
    let nama = if name.is_empty() { "Unknown" } else { name };
    let handle = if author.is_empty() {
        String::new()
    } else {
        format!(" (@{author})")
    };
    let teks = post.get("text").and_then(Value::as_str).unwrap_or("");
    let teks = if teks.is_empty() {
        crate::common::i18n_tr("plugins.twitterdl.kfb324aea92")
    } else if teks.chars().count() > 600 {
        format!("{}…", teks.chars().take(600).collect::<String>())
    } else {
        teks.to_string()
    };
    crate::common::i18n_tr_fill(
        "plugins.twitterdl.k18a1609976",
        &[
            ("p0", &format!("{}", nama)),
            ("p1", &format!("{}", handle)),
            ("p2", &format!("{}", teks)),
            ("p3", &format!("{}", jumlah)),
        ],
    )
}

#[plugin(
    name = "twitterdl",
    alias = ["xdl", "x", "twitter"],
    category = "download",
    description = "Download video dan foto dari post X/Twitter",
    usage = ".xdl <url>",
    example = ".xdl https://x.com/user/status/123",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn twitterdl(ctx: Ctx) -> Reply {
    let url = ctx.text.trim();
    if oktz_scraper::twitter::tweet_id(url).is_none() {
        return Reply::text(crate::common::i18n_tr("plugins.twitterdl.k24cc2c3c73"));
    }

    let Ok(post) = oktz_scraper::twitter::x_dl(&*ctx.http, url) else {
        return Reply::text(FAILED).with_reaction("❌");
    };
    let daftar = post
        .get("media")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if daftar.is_empty() {
        return Reply::text(NO_MEDIA).with_reaction("❌");
    }

    let teks = caption(&post, daftar.len());
    if let [satu] = daftar.as_slice() {
        return media_reply(satu, &teks).with_reaction("✅");
    }

    let mut balasan = vec![Reply::text(teks)];
    balasan.extend(daftar.iter().map(|item| media_reply(item, "")));
    balasan.push(Reply::Reaction {
        emoji: "✅".into(),
        reply: Box::new(Reply::None),
    });
    Reply::sequence(balasan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpCall, HttpError, HttpGet, HttpResponse};
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Stub {
        balasan: Vec<Result<String, ()>>,
        seen: Mutex<Vec<HttpCall>>,
    }

    impl Stub {
        fn body(values: Vec<Value>) -> Arc<Stub> {
            Arc::new(Stub {
                balasan: values.into_iter().map(|v| Ok(v.to_string())).collect(),
                seen: Mutex::new(Vec::new()),
            })
        }

        fn offline() -> Arc<Stub> {
            Arc::new(Stub {
                balasan: vec![Err(()), Err(())],
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.call(&HttpCall::get(url))
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            let mut seen = self.seen.lock().unwrap();
            let i = seen.len().min(self.balasan.len().saturating_sub(1));
            seen.push(req.clone());
            let text = self.balasan[i].clone().map_err(|()| HttpError {
                message: "offline".into(),
            })?;
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(text.into_bytes()),
                    mimetype: None,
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
            command: "xdl".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: text.into(),
            args: vec![text.into()],
            http,
            ..Default::default()
        };
        (oktz_plugin_api::find("twitterdl").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn reaction_of(r: &Reply) -> Option<&str> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji),
            _ => None,
        }
    }

    fn tweet(video: Option<&str>, photos: &[&str]) -> Value {
        let mut media = Vec::new();
        if let Some(url) = video {
            media.push(serde_json::json!({
                "type": "video",
                "video_info": { "variants": [{ "content_type": "video/mp4", "url": url }] }
            }));
        }
        for url in photos {
            media.push(serde_json::json!({ "type": "photo", "media_url_https": url }));
        }
        serde_json::json!({
            "__typename": "Tweet",
            "text": "halo dunia",
            "user": { "screen_name": "bob", "name": "Bob" },
            "mediaDetails": media
        })
    }

    #[test]
    fn registrasi_command_xdl() {
        let p = oktz_plugin_api::find("twitterdl").unwrap();
        assert_eq!(p.meta.name, "twitterdl");
        assert_eq!(p.meta.alias, ["xdl", "x", "twitter"]);
        assert_eq!(p.meta.category, "download");
        assert_eq!(p.meta.usage, ".xdl <url>");
        assert_eq!(p.meta.cooldown, 10);
        for alias in ["xdl", "x", "twitter"] {
            assert_eq!(oktz_plugin_api::find(alias).unwrap().meta.name, "twitterdl");
        }
    }

    #[test]
    fn link_bukan_x_ditolak_tanpa_request() {
        let http = Stub::body(vec![serde_json::json!({})]);
        for text in ["", "halo", "https://example.com/a/status/1"] {
            let r = run(http.clone(), text);
            assert!(text_of(&r).contains(".xdl"), "input {text:?}");
            assert!(reaction_of(&r).is_none(), "input {text:?}");
        }
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn satu_video_dikirim_dengan_caption() {
        let r = run(
            Stub::body(vec![tweet(Some("https://video/v.mp4"), &[])]),
            "https://x.com/bob/status/1",
        );
        let isi = match r.without_mutations() {
            Reply::Reaction { reply, .. } => reply.as_ref(),
            lain => lain,
        };
        match isi {
            Reply::Video { media, caption, .. } => {
                assert!(matches!(media.as_ref(), Some(m) if m.label() == "url"));
                assert!(caption.contains("@bob"), "{caption}");
                assert!(caption.contains("halo dunia"), "{caption}");
            }
            lain => panic!("harus video, dapat {lain:?}"),
        }
        assert_eq!(reaction_of(&r), Some("✅"));
    }

    #[test]
    fn beberapa_foto_dikirim_berurutan() {
        let r = run(
            Stub::body(vec![tweet(
                None,
                &["https://p/a.jpg", "https://p/b.jpg", "https://p/c.jpg"],
            )]),
            "https://x.com/bob/status/1",
        );
        match r.without_mutations() {
            Reply::Sequence(daftar) => {
                assert_eq!(daftar.len(), 5, "teks + 3 foto + reaksi");
                assert!(daftar[0].text_body().unwrap_or("").contains("3 file"));
                for item in &daftar[1..4] {
                    assert!(matches!(item, Reply::Image { .. }), "{item:?}");
                }
                assert!(matches!(&daftar[4], Reply::Reaction { emoji, .. } if emoji == "✅"));
            }
            lain => panic!("harus sequence, dapat {lain:?}"),
        }
    }

    #[test]
    fn media_kosong_dan_dua_sumber_gagal() {
        let r = run(
            Stub::body(vec![
                tweet(None, &[]),
                serde_json::json!({
                    "code": 200,
                    "tweet": {
                        "text": "halo dunia",
                        "author": { "screen_name": "bob", "name": "Bob" }
                    }
                }),
            ]),
            "https://x.com/bob/status/1",
        );
        assert!(text_of(&r).contains("tidak punya"), "{}", text_of(&r));
        assert_eq!(reaction_of(&r), Some("❌"));

        let r = run(Stub::offline(), "https://x.com/bob/status/1");
        assert_eq!(reaction_of(&r), Some("❌"));
    }

    #[test]
    #[ignore = "uji jaringan X; set OKTZ_TEST_TWITTER_URL"]
    fn live_twitterdl_mengambil_media() {
        use crate::download::live_test::{assert_media, env_required, live_ctx};

        let url = env_required("OKTZ_TEST_TWITTER_URL");
        let (http, ctx) = live_ctx("twitterdl", &url, vec![url.clone()]);
        let reply = (oktz_plugin_api::find("twitterdl").unwrap().handler)(ctx);
        assert_media(&reply, &["video", "image"], &http);
    }
}
