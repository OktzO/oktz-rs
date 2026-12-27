//! Cari gambar Pinterest dan kirimnya sebagai album.
//!
//! Pencarian memakai route `/search/pinterest` di `apiii-xrina.my.id`; gambar
//! diunduh sekali dengan header `Referer`, divalidasi dengan gate yang sama
//! seperti `pap` ([`super::pap::buffer_terima`]), lalu byte-nya yang dikirim.
//! Mengirim URL-nya saja membuat pipeline mengunduh ulang tanpa `Referer`
//! (Pinterest menolaknya, lihat `pap`) dan tanpa timeout.

use oktz_plugin_api::{Ctx, HttpCall, HttpGet, MediaSource, Reply, plugin};

/// Backend pencarian Pinterest.
#[cfg(test)]
pub(crate) const ENDPOINT: &str = "https://apiii-xrina.my.id/search/pinterest";

/// Kartu pakai.
pub(crate) fn help(prefix: &str) -> String {
    crate::common::i18n_tr_fill("plugins.pin.kf5d97effa6", &[("p0", &format!("{}", prefix))])
}

/// Resolver menjawab tapi tidak ada pin.
pub(crate) fn tidak_ditemukan(query: &str) -> String {
    format!("❌ Tidak ditemukan hasil untuk: {query}")
}

/// Ada pin tapi tidak satu pun buffer yang lolos unduhan.
pub(crate) const GAGAL_MEMUAT: &str = "❌ Gagal memuat gambar";

/// Maksimal gambar per album; hasil pencarian yang lebih dari ini dipotong
/// sebelum diunduh supaya satu command tidak memblokir worker terlalu lama.
pub(crate) const MAKS_GAMBAR: usize = 10;

/// Permintaan unduhan gambar dengan timeout 15 detik dan header Referer.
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

    // Reaksi jam dikirim sebelum pencarian.
    match resolve_pinterest(query, ctx.http.as_ref()) {
        Ok(results) => {
            if results.is_empty() {
                return Reply::text(tidak_ditemukan(query)).with_reaction("❌");
            }
            // Tiap URL diunduh sekali lewat `download_request`
            // (header `Referer`, timeout 15 s). Yang gagal, berstatus
            // non-2xx, atau bukan gambar sungguhan (`buffer_terima`:
            // magic JPEG/PNG/WebP dan > 1000 byte, gate yang sama dengan
            // `pap`) dilewati satu per satu. URL duplikat tidak diunduh
            // dua kali dan tidak terkirim dua kali.
            let mut terlihat = std::collections::HashSet::new();
            // Kandidat dicoba sampai album penuh; batas percobaan 2x cap
            // supaya pin mati di urutan awal tidak menghabiskan jatah,
            // tapi backend yang kelebihan kirim tidak diunduh semua.
            let unik: Vec<&String> = results
                .iter()
                .filter(|u| terlihat.insert(u.as_str()))
                .take(MAKS_GAMBAR * 2)
                .collect();
            let mut kirim: Vec<Reply> = Vec::new();
            for url in unik {
                if kirim.len() >= MAKS_GAMBAR {
                    break;
                }
                let Ok(resp) = ctx.http.call(&download_request(url)) else {
                    continue;
                };
                if !(200..300).contains(&resp.status) {
                    continue;
                }
                let data = resp.body.bytes().to_vec();
                if super::pap::buffer_terima(&data) {
                    // Byte hasil unduhan yang dikirim, bukan URL-nya:
                    // pipeline tidak membawa `Referer` saat mengunduh
                    // `MediaSource::Url`, jadi kiriman bisa 403 padahal
                    // unduhan di sini lolos. MIME dari magic byte, bukan
                    // tebakan ekstensi.
                    let mime = oktz_scraper::unggah::mime_gambar(&data);
                    kirim.push(Reply::image(
                        MediaSource::bytes(data).with_mimetype(mime),
                        "",
                    ));
                }
            }
            if kirim.is_empty() {
                // Ada pin tapi tidak satu pun lolos unduhan.
                return Reply::text(GAGAL_MEMUAT).with_reaction("❌");
            }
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
        /// Override balasan unduhan gambar: (status, byte).
        gambar: Option<(u16, Vec<u8>)>,
        seen: Mutex<Vec<(String, Vec<(String, String)>)>>,
    }

    impl Stub {
        fn new(v: serde_json::Value) -> Arc<Stub> {
            Arc::new(Stub {
                cari: Some(v.to_string()),
                gambar_ok: true,
                gambar: None,
                seen: Mutex::new(Vec::new()),
            })
        }
        fn offline() -> Arc<Stub> {
            Arc::new(Stub {
                cari: None,
                gambar_ok: false,
                gambar: None,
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

    /// JPEG > 1000 byte — lolos `pap::buffer_terima`.
    fn gambar_jpeg() -> Vec<u8> {
        let mut b = vec![b'x'; 2000];
        b[0..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        b
    }

    impl Stub {
        fn gambar_resp(&self) -> Result<HttpResponse, HttpError> {
            if let Some((status, data)) = &self.gambar {
                return Ok(HttpResponse {
                    status: *status,
                    body: HttpBody::Bytes {
                        data: Arc::from(data.clone()),
                        mimetype: Some("application/octet-stream".into()),
                    },
                    headers: vec![],
                });
            }
            if self.gambar_ok {
                Ok(HttpResponse {
                    status: 200,
                    body: HttpBody::Bytes {
                        data: Arc::from(gambar_jpeg()),
                        mimetype: Some("image/jpeg".into()),
                    },
                    headers: vec![],
                })
            } else {
                Err(HttpError {
                    message: "offline".into(),
                })
            }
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
            self.gambar_resp()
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
            self.gambar_resp()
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
    fn plugin_registers_with_expected_metadata() {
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
        // Album: byte hasil unduhan yang dikirim satu per satu, bukan
        // URL-nya — pipeline mengunduh `MediaSource::Url` tanpa Referer.
        let isi = r.without_mutations();
        let inner = match isi {
            Reply::Reaction { reply, .. } => reply.as_ref(),
            lain => lain,
        };
        match inner {
            Reply::Sequence(list) => {
                assert_eq!(list.len(), 2, "anggota non-https terbuang: {list:?}");
                for reply in list {
                    match reply {
                        Reply::Image { media, .. } => match media.as_ref().unwrap() {
                            MediaSource::Bytes { data, mimetype } => {
                                assert_eq!(data.as_ref(), gambar_jpeg().as_slice());
                                assert_eq!(mimetype.as_deref(), Some("image/jpeg"));
                            }
                            lain => panic!("harus bytes, dapat {lain:?}"),
                        },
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
            gambar: None,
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
    fn duplicate_pins_are_downloaded_and_sent_once() {
        let http = Stub::new(serde_json::json!({
            "status": true,
            "data": [
                { "image": "https://i.pinimg.com/a.jpg" },
                { "image": "https://i.pinimg.com/a.jpg" },
                { "image": "https://i.pinimg.com/b.jpg" },
            ]
        }));
        let r = run_with(http.clone(), "x");
        assert_eq!(http.seen_urls().len(), 3, "1 cari + 2 gambar unik");
        let isi = r.without_mutations();
        let inner = match isi {
            Reply::Reaction { reply, .. } => reply.as_ref(),
            lain => lain,
        };
        match inner {
            Reply::Sequence(list) => assert_eq!(list.len(), 2),
            lain => panic!("harus sequence, dapat {lain:?}"),
        }
    }

    #[test]
    fn a_non_image_or_error_status_download_is_not_sent() {
        // Halaman HTML error 200 yang besar bukan gambar.
        let mut http = Stub::new(serde_json::json!({
            "status": true,
            "data": [{ "image": "https://i.pinimg.com/a.jpg" }]
        }));
        Arc::get_mut(&mut http).unwrap().gambar =
            Some((200, b"<html>challenge</html>".repeat(100)));
        let r = run_with(http, "x");
        assert_eq!(text_of(&r), GAGAL_MEMUAT);
        assert_eq!(reaction_of(&r), Some("❌"));

        // Status error walau bodinya gambar sungguhan.
        let mut http = Stub::new(serde_json::json!({
            "status": true,
            "data": [{ "image": "https://i.pinimg.com/a.jpg" }]
        }));
        Arc::get_mut(&mut http).unwrap().gambar = Some((403, gambar_jpeg()));
        let r = run_with(http, "x");
        assert_eq!(text_of(&r), GAGAL_MEMUAT);

        // GIF ditolak gate yang sama dengan pap (hanya JPEG/PNG/WebP);
        // mime_gambar akan salah melabelinya JPEG bila diloloskan.
        let mut gif = vec![b'x'; 2000];
        gif[0..6].copy_from_slice(b"GIF89a");
        let mut http = Stub::new(serde_json::json!({
            "status": true,
            "data": [{ "image": "https://i.pinimg.com/a.gif" }]
        }));
        Arc::get_mut(&mut http).unwrap().gambar = Some((200, gif));
        let r = run_with(http, "x");
        assert_eq!(text_of(&r), GAGAL_MEMUAT);
    }

    #[test]
    fn a_png_pin_is_labelled_png_not_jpeg() {
        let mut png = vec![b'x'; 2000];
        png[0..4].copy_from_slice(&[0x89, b'P', b'N', b'G']);
        let mut http = Stub::new(serde_json::json!({
            "status": true,
            "data": [{ "image": "https://i.pinimg.com/a.png" }]
        }));
        Arc::get_mut(&mut http).unwrap().gambar = Some((200, png));
        let r = run_with(http, "x");
        let isi = r.without_mutations();
        let inner = match isi {
            Reply::Reaction { reply, .. } => reply.as_ref(),
            lain => lain,
        };
        match inner {
            Reply::Sequence(list) => match &list[0] {
                Reply::Image { media, .. } => {
                    assert_eq!(media.as_ref().unwrap().mimetype(), Some("image/png"));
                }
                lain => panic!("harus image, dapat {lain:?}"),
            },
            lain => panic!("harus sequence, dapat {lain:?}"),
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
