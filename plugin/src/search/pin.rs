//! Cari gambar Pinterest dan kirimnya sebagai album.
//!
//! Pencarian memakai route `/search/pinterest` di `apiii-xrina.my.id`; unduhan
//! gambar tetap memakai header `Referer` dan ambang 1000 byte sebelum masuk daftar kirim.

use oktz_plugin_api::{Ctx, HttpCall, HttpGet, MediaSource, Reply, plugin};

/// Backend pencarian Pinterest.
#[cfg(test)]
pub(crate) const ENDPOINT: &str = "https://apiii-xrina.my.id/search/pinterest";

/// Kartu pakai.
pub(crate) fn help(prefix: &str) -> String {
    format!(
        "🔍 *ᴘɪɴᴛᴇʀᴇsᴛ sᴇᴀʀᴄʜ*\n\n\
         > Contoh:\n\
         `{prefix}pin Zhao Lusi`"
    )
}

/// Resolver menjawab tapi tidak ada pin.
pub(crate) fn tidak_ditemukan(query: &str) -> String {
    format!("❌ Tidak ditemukan hasil untuk: {query}")
}

/// Ada pin tapi tidak satu pun buffer yang lolos unduhan.
pub(crate) const GAGAL_MEMUAT: &str = "❌ Gagal memuat gambar";

/// Ambang ukuran; di bawah itu buffer diabaikan diam-diam.
pub(crate) const MIN_BYTES: usize = 1000;

/// `axios.get(imageUrl, { timeout: 15000, headers: { Referer } })`.
pub(crate) fn download_request(url: &str) -> HttpCall {
    HttpCall::get(url)
        .header("Referer", "https://www.pinterest.com/")
        .with_timeout(15_000)
}

/// `GET {ENDPOINT}?q=…&limit=10` lewat scraper `rinn`.
pub(crate) fn resolve_pinterest(query: &str, http: &dyn HttpGet) -> Result<Vec<String>, ()> {
    oktz_scraper::rinn::pinterest(http, query, 10).map_err(|_| ())
}

#[plugin(
    name = "pin",
    alias = ["pinsearch", "pinterestsearch", "pins"],
    category = "search",
    description = "Cari gambar di Pinterest (album)",
    usage = ".pin <query>",
    example = ".pin Zhao Lusi",
    cooldown = 10,
    energi = 1,
    is_enabled = true,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn pin(ctx: Ctx) -> Reply {
    let query = ctx.text.trim();

    if query.is_empty() {
        return Reply::text(help(&ctx.prefix));
    }

    // `await m.react("🕕")` di `:36` sudah jalan sebelum resolver.
    match resolve_pinterest(query, ctx.http.as_ref()) {
        Ok(results) => {
            if results.is_empty() {
                return Reply::text(tidak_ditemukan(query)).with_reaction("❌");
            }
            // Tiap URL diunduh lewat `download_request`
            // (header `Referer`, timeout 15 s); yang gagal atau `<= 1000`
            // byte dilewati satu per satu, persis `try/catch { continue }`.
            let mut media: Vec<String> = Vec::new();
            for url in &results {
                let Ok(resp) = ctx.http.call(&download_request(url)) else {
                    continue;
                };
                if resp.body.bytes().len() > MIN_BYTES {
                    media.push(url.clone());
                }
            }
            if media.is_empty() {
                // Ada pin tapi tidak satu pun lolos unduhan.
                return Reply::text(GAGAL_MEMUAT).with_reaction("❌");
            }
            // fallback album: kirim satu-satu. `Reply::image`
            // ber-URL (`MediaSource::Url`) — pipeline yang mengunduh byte saat
            // kirim, sama seperti `sendMessage({ image: buffer })` di versi awal.
            let kirim: Vec<Reply> = media
                .iter()
                .map(|u| Reply::image(MediaSource::url(u.clone()), ""))
                .collect();
            Reply::sequence(kirim).with_reaction("✅")
        }
        // `m.pushName` tidak ada di `Ctx`, jadi "User".
        Err(()) => Reply::text(crate::common::error_template(&ctx)).with_reaction("☢"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpCall, HttpError, HttpGet, HttpMethod, HttpResponse};
    use std::sync::{Arc, Mutex};

    /// Stub `HttpGet`: pencarian mengembalikan `cari`, gambar `gambar_ok`
    /// (byte besar) atau gagal. `call` di-override supaya header hasil
    /// `download_request` (Referer) ikut tercatat — default `call` membuang
    /// header (`registry.rs`).
    #[derive(Debug)]
    struct Stub {
        cari: Option<String>,
        gambar_ok: bool,
        seen: Mutex<Vec<(String, Vec<(String, String)>)>>,
    }

    impl Stub {
        fn new(v: serde_json::Value) -> Arc<Stub> {
            Arc::new(Stub {
                cari: Some(v.to_string()),
                gambar_ok: true,
                seen: Mutex::new(Vec::new()),
            })
        }
        fn offline() -> Arc<Stub> {
            Arc::new(Stub {
                cari: None,
                gambar_ok: false,
                seen: Mutex::new(Vec::new()),
            })
        }
        fn seen_urls(&self) -> Vec<String> {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .map(|(u, _)| u.clone())
                .collect()
        }
    }

    fn resp(body: &str) -> HttpResponse {
        HttpResponse {
            status: 200,
            body: HttpBody::Bytes {
                data: Arc::from(body.to_string().into_bytes()),
                mimetype: Some("application/octet-stream".into()),
            },
            headers: vec![],
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push((url.to_string(), vec![]));
            if url.starts_with(ENDPOINT) {
                return self
                    .cari
                    .clone()
                    .map(|b| resp(&b))
                    .ok_or_else(|| HttpError {
                        message: "offline".into(),
                    });
            }
            if self.gambar_ok {
                Ok(resp(&"x".repeat(2000)))
            } else {
                Err(HttpError {
                    message: "offline".into(),
                })
            }
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen
                .lock()
                .unwrap()
                .push((req.url.clone(), req.headers.clone()));
            if req.url.starts_with(ENDPOINT) {
                return self
                    .cari
                    .clone()
                    .map(|b| resp(&b))
                    .ok_or_else(|| HttpError {
                        message: "offline".into(),
                    });
            }
            if self.gambar_ok {
                Ok(resp(&"x".repeat(2000)))
            } else {
                Err(HttpError {
                    message: "offline".into(),
                })
            }
        }
        fn post_json(&self, _: &str, _: &serde_json::Value) -> Result<HttpResponse, HttpError> {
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

    fn run(text: &str) -> Reply {
        run_with(Stub::offline(), text)
    }

    fn run_with(http: Arc<Stub>, text: &str) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "pin".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            http,
            ..Default::default()
        };
        (oktz_plugin_api::find("pin").unwrap().handler)(ctx)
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
        let p = oktz_plugin_api::find("pin").unwrap();
        assert_eq!(p.meta.name, "pin");
        assert_eq!(p.meta.alias, ["pinsearch", "pinterestsearch", "pins"]);
        assert_eq!(p.meta.category, "search");
        assert_eq!(p.meta.description, "Cari gambar di Pinterest (album)");
        assert_eq!(p.meta.usage, ".pin <query>");
        assert_eq!(p.meta.example, ".pin Zhao Lusi");
        assert_eq!(p.meta.cooldown, 10);
        assert_eq!(p.meta.energi, 1);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["pinsearch", "pinterestsearch", "pins"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "pin");
        }
    }

    #[test]
    fn an_empty_query_shows_the_help_card() {
        for text in ["", "  ", "\t\n"] {
            assert_eq!(
                text_of(&run(text)),
                "🔍 *ᴘɪɴᴛᴇʀᴇsᴛ sᴇᴀʀᴄʜ*\n\n> Contoh:\n`.pin Zhao Lusi`",
                "input {text:?}"
            );
        }
        assert!(help("!").contains("`!pin Zhao Lusi`"));
        assert_eq!(reaction_of(&run("")), None);
    }

    #[test]
    fn a_query_with_a_dead_backend_hits_the_error_branch() {
        let r = run("Zhao Lusi");
        assert_eq!(
            text_of(&r),
            crate::common::error_template_bawaan(".", "pin")
        );
        assert_eq!(reaction_of(&r), Some("☢"));
    }

    #[test]
    fn a_search_hits_the_backend_and_sends_the_downloaded_images() {
        let http = Stub::new(serde_json::json!({
            "status": true,
            "data": [
                { "image": "https://i.pinimg.com/a.jpg" },
                { "image": "https://i.pinimg.com/b.jpg" },
                { "image": "ftp://tidak/http" },
            ]
        }));
        let r = run_with(http.clone(), "Zhao Lusi");
        let seen = http.seen_urls();
        assert_eq!(
            seen[0],
            "https://apiii-xrina.my.id/search/pinterest?q=Zhao%20Lusi&limit=10"
        );
        assert_eq!(seen.len(), 3, "1 cari + 2 gambar: {seen:?}");
        // Header Referer ikut terkirim pada unduhan gambar.
        let headers = http.seen.lock().unwrap()[1].1.clone();
        assert!(
            headers
                .iter()
                .any(|(k, v)| k == "Referer" && v == "https://www.pinterest.com/")
        );
        // Fallback album versi awal: gambar dikirim satu-satu.
        let isi = r.without_mutations();
        let inner = match isi {
            Reply::Reaction { reply, .. } => reply.as_ref(),
            lain => lain,
        };
        match inner {
            Reply::Sequence(list) => {
                assert_eq!(list.len(), 2, "anggota non-https terbuang: {list:?}");
                for (img, reply) in [
                    ("https://i.pinimg.com/a.jpg", &list[0]),
                    ("https://i.pinimg.com/b.jpg", &list[1]),
                ] {
                    match reply {
                        Reply::Image { media, .. } => {
                            assert!(matches!(
                                media.as_ref().unwrap(),
                                MediaSource::Url { url, .. } if url == img
                            ));
                        }
                        lain => panic!("harus image, dapat {lain:?}"),
                    }
                }
            }
            lain => panic!("harus sequence, dapat {lain:?}"),
        }
        assert_eq!(reaction_of(&r), Some("✅"));
    }

    #[test]
    fn an_empty_result_reports_not_found_and_a_dead_download_reports_failure() {
        let body = serde_json::json!({ "status": true, "data": [] });
        let r = run_with(Stub::new(body), "x");
        assert_eq!(text_of(&r), "❌ Tidak ditemukan hasil untuk: x");
        assert_eq!(reaction_of(&r), Some("❌"));

        // Ada pin, unduhan mati semua → `GAGAL_MEMUAT`.
        let http = Arc::new(Stub {
            cari: Some(
                serde_json::json!({
                    "status": true,
                    "data": [{ "image": "https://i.pinimg.com/a.jpg" }]
                })
                .to_string(),
            ),
            gambar_ok: false,
            seen: Mutex::new(Vec::new()),
        });
        let r = run_with(http, "x");
        assert_eq!(text_of(&r), GAGAL_MEMUAT);
        assert_eq!(reaction_of(&r), Some("❌"));
    }

    #[test]
    fn a_failed_envelope_hits_the_error_branch_and_a_missing_list_is_not_found() {
        let r = run_with(
            Stub::new(serde_json::json!({ "status": false, "message": "gagal" })),
            "x",
        );
        assert_eq!(
            text_of(&r),
            crate::common::error_template_bawaan(".", "pin")
        );
        assert_eq!(reaction_of(&r), Some("☢"));

        for body in [
            serde_json::json!({ "status": true }),
            serde_json::json!({ "status": true, "data": null }),
        ] {
            let r = run_with(Stub::new(body), "x");
            assert_eq!(text_of(&r), "❌ Tidak ditemukan hasil untuk: x");
            assert_eq!(reaction_of(&r), Some("❌"));
        }
    }

    #[test]
    fn the_pinterest_request_carries_the_referer_header() {
        let call = download_request("https://i.pinimg.com/originals/x.jpg");
        assert_eq!(call.method, HttpMethod::Get);
        assert_eq!(call.timeout_ms, Some(15_000));
        assert!(
            call.headers
                .iter()
                .any(|(k, v)| k == "Referer" && v == "https://www.pinterest.com/")
        );
    }

    #[test]
    fn odd_and_very_long_queries_do_not_panic() {
        for input in ["<b>", "a|b", "🎨", "'\"", "a\u{202e}b", &"x".repeat(5000)] {
            let r = run(input);
            assert!(!text_of(&r).is_empty(), "input {input:?}");
        }
    }

    #[test]
    fn the_not_found_and_load_failure_messages_are_kept() {
        assert_eq!(
            tidak_ditemukan("Zhao Lusi"),
            "❌ Tidak ditemukan hasil untuk: Zhao Lusi"
        );
        assert_eq!(GAGAL_MEMUAT, "❌ Gagal memuat gambar");
    }
}
