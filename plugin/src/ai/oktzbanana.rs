//! Edit gambar dengan openmedia (Qwen Image Edit, opsional lewat relay rotasi proxy),
//! fallback AI Horde (`aihorde.net`) lalu `clotheschange`.

use oktz_plugin_api::config::Relay;
use oktz_plugin_api::{Ctx, IncomingKind, MediaSource, Reply, plugin};
use oktz_scraper::unggah::mime_gambar;
use oktz_scraper::{aihorde, clotheschange, openmedia};

const GAGAL: &str = "🍀 *Waduhh, sepertinya ini ada kendala*\n\
                     Silahkan coba lagi nanti, dimohon jangan spam";

#[plugin(
    name = "oktzbanana",
    alias = [],
    category = "ai",
    description = "Edit gambar dengan AI",
    usage = ".oktzbanana <prompt>",
    example = ".oktzbanana make it anime style",
    cooldown = 30,
    energi = 1,
    is_enabled = true,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = true,
    is_admin = false,
    is_bot_admin = false
)]
pub fn oktzbanana(ctx: Ctx) -> Reply {
    let prompt = ctx.args.join(" ");
    if prompt.trim().is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.oktzbanana.k6505b1f4e4",
            &[("p0", &ctx.prefix.to_string())],
        ));
    }

    let is_image =
        ctx.is_media_kind(IncomingKind::Image) || ctx.quoted().is_some_and(|q| q.kind.is_image());

    if !is_image {
        return Reply::text(ctx.tr("plugins.oktzbanana.kf2c2f4fcc1").to_string());
    }

    let hasil_unduh = if ctx.is_media_kind(IncomingKind::Image) {
        ctx.download_media()
    } else {
        ctx.download_quoted_media()
    };
    let Ok(buffer) = hasil_unduh else {
        return Reply::text(ctx.tr("plugins.oktzbanana.k470d0b9da8").to_string())
            .with_reaction("❌");
    };

    let relay = &ctx.config().relay;
    let hasil = if relay.enabled() {
        openmedia::edit_via_relay(ctx.http.as_ref(), relay, &buffer, &prompt)
    } else {
        openmedia::edit(ctx.http.as_ref(), &buffer, &prompt)
    }
    .or_else(|e| {
        tracing::warn!(error = %e.message, "openmedia gagal, fallback aihorde");
        aihorde::img2img(ctx.http.as_ref(), &buffer, &prompt).or_else(|e2| {
            tracing::warn!(error = %e2.message, "aihorde gagal, fallback clotheschange");
            clotheschange::edit(ctx.http.as_ref(), &buffer, &prompt).inspect_err(|e3| {
                tracing::warn!(error = %e3.message, "clotheschange gagal");
            })
        })
    });

    match hasil {
        Ok(hasil) => {
            let mime = mime_gambar(&hasil);
            Reply::image(MediaSource::bytes(hasil).with_mimetype(mime), String::new())
                .with_reaction("✅")
        }
        Err(e)
            if {
                let pesan = e.message.to_ascii_lowercase();
                pesan.contains("quota") || pesan.contains("kuota")
            } =>
        {
            Reply::text(ctx.tr_fill(
                "plugins.oktzbanana.kbcafed0869",
                &[("p0", &e.message.to_string())],
            ))
            .with_reaction("❌")
        }
        Err(e)
            if e.message
                .to_ascii_lowercase()
                .contains("identity anonim ditolak") =>
        {
            Reply::text(format!("🍌 *IDENTITY DITOLAK*\n\n> {}", e.message)).with_reaction("❌")
        }
        Err(_) => Reply::text(GAGAL).with_reaction("❌"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{
        HttpBody, HttpError, HttpGet, HttpResponse, MediaError, MediaFetch, MediaOrigin,
        QuotedKind, QuotedMessage,
    };
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct HttpStub {
        seen: Mutex<Vec<String>>,
        balasan: Mutex<Vec<(u16, String)>>,
        hitung: Mutex<usize>,
    }

    impl HttpStub {
        fn urutan(daftar: Vec<(u16, &str)>) -> Arc<HttpStub> {
            Arc::new(HttpStub {
                seen: Mutex::new(Vec::new()),
                balasan: Mutex::new(
                    daftar
                        .into_iter()
                        .map(|(s, t)| (s, t.to_string()))
                        .collect(),
                ),
                hitung: Mutex::new(0),
            })
        }
        fn offline() -> Arc<HttpStub> {
            Self::urutan(Vec::new())
        }
    }

    impl HttpGet for HttpStub {
        fn call(&self, req: &oktz_plugin_api::HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.url.clone());
            let mut hitung = self.hitung.lock().unwrap();
            let balasan = self.balasan.lock().unwrap();
            let i = *hitung;
            *hitung += 1;
            let Some((status, teks)) = balasan.get(i).cloned() else {
                return Err(HttpError {
                    message: "offline".into(),
                });
            };
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(teks.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
        fn post_json(&self, _: &str, _: &serde_json::Value) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
    }

    #[derive(Debug, Default)]
    struct MediaStub {
        bytes: Vec<u8>,
        fail: bool,
    }

    impl MediaFetch for MediaStub {
        fn download(&self, _: MediaOrigin) -> Result<Vec<u8>, MediaError> {
            if self.fail {
                Err(MediaError {
                    message: "unduh gagal".into(),
                })
            } else {
                Ok(self.bytes.clone())
            }
        }
    }

    fn relay_uji() -> Relay {
        Relay {
            url: "https://relay.oktzofc.cv".into(),
            secret: "rahasia-relay-panjang-16".into(),
            timeout_ms: 200_000,
        }
    }

    fn run(http: Arc<HttpStub>, media: Option<Vec<u8>>, text: &str) -> Reply {
        run_dengan_relay(http, media, text, None)
    }

    fn run_dengan_relay(
        http: Arc<HttpStub>,
        media: Option<Vec<u8>>,
        text: &str,
        relay: Option<Relay>,
    ) -> Reply {
        let args: Vec<String> = text
            .split_whitespace()
            .skip(1)
            .map(str::to_string)
            .collect();
        let mut ctx = Ctx {
            text: text.to_string(),
            prefix: ".".into(),
            args,
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            command: "oktzbanana".into(),
            http,
            media: media.as_ref().map(|_| oktz_plugin_api::IncomingMedia {
                kind: IncomingKind::Image,
                mimetype: Some("image/jpeg".into()),
                file_name: None,
                caption: String::new(),
            }),
            media_fetch: Arc::new(MediaStub {
                bytes: media.unwrap_or_default(),
                fail: false,
            }),
            quoted: None,
            ..Default::default()
        };
        if let Some(relay) = relay {
            ctx.config = Arc::new(oktz_plugin_api::config::Runtime {
                relay,
                ..Default::default()
            });
        }
        oktzbanana(ctx)
    }

    fn body(r: &Reply) -> String {
        r.without_mutations().text_body().unwrap_or("").to_string()
    }

    fn bytes_gambar(r: &Reply) -> Vec<u8> {
        match r.without_mutations().tanpa_reaksi() {
            Reply::Image {
                media: Some(MediaSource::Bytes { data, .. }),
                ..
            } => data.to_vec(),
            lain => panic!("harus image bytes, dapat {lain:?}"),
        }
    }

    /// PNG 1×1 merah valid.
    fn gambar_uji() -> Vec<u8> {
        vec![
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92,
            0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ]
    }

    /// Urutan AI Horde sukses.
    fn horde_sukses() -> Vec<(u16, &'static str)> {
        vec![
            (200, r#"{"id":"abc"}"#),
            (200, r#"{"done":true}"#),
            (
                200,
                r#"{"generations":[{"img":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC"}]}"#,
            ),
        ]
    }

    #[test]
    fn terdaftar_dengan_meta() {
        let p = oktz_plugin_api::find("oktzbanana").unwrap();
        assert_eq!(p.meta.name, "oktzbanana");
        assert_eq!(p.meta.usage, ".oktzbanana <prompt>");
        assert_eq!(p.meta.cooldown, 30);
        assert!(p.meta.is_premium);
    }

    #[test]
    fn tanpa_prompt_tampilkan_bantuan() {
        let r = run(HttpStub::offline(), None, ".oktzbanana");
        assert!(body(&r).contains("OKTZ BANANA"));
    }

    #[test]
    fn tanpa_gambar_tampilkan_pesan() {
        let r = run(HttpStub::offline(), None, ".oktzbanana make it anime");
        assert!(body(&r).contains("Reply atau kirim gambar"));
    }

    fn openmedia_sukses() -> Vec<(u16, &'static str)> {
        vec![
            (200, r#"{"event_id":"ev1"}"#),
            (
                200,
                "event: complete\ndata: [{\"url\":\"https://cdn/x.png\"}]\n",
            ),
            (200, "GAMBAR-OPENMEDIA"),
        ]
    }

    fn gabung(
        mut a: Vec<(u16, &'static str)>,
        b: Vec<(u16, &'static str)>,
    ) -> Vec<(u16, &'static str)> {
        a.extend(b);
        a
    }

    #[test]
    fn sukses_kirim_gambar_byte() {
        let http = HttpStub::urutan(openmedia_sukses());
        let r = run(
            http.clone(),
            Some(gambar_uji()),
            ".oktzbanana make it anime",
        );
        assert_eq!(bytes_gambar(&r), b"GAMBAR-OPENMEDIA");
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        assert!(seen[0].contains("/gradio_api/call/infer"), "{seen:?}");
    }

    #[test]
    fn openmedia_gagal_lanjut_ke_aihorde() {
        let http = HttpStub::urutan(gabung(
            vec![(500, "{}"), (500, "{}"), (500, "{}")],
            horde_sukses(),
        ));
        let r = run(
            http.clone(),
            Some(gambar_uji()),
            ".oktzbanana make it anime",
        );
        assert_eq!(bytes_gambar(&r), gambar_uji());
        let seen = http.seen.lock().unwrap();
        assert!(seen[0].contains("hf.space"), "{seen:?}");
        assert!(
            seen.iter().any(|u| u.contains("/generate/async")),
            "{seen:?}"
        );
    }

    #[test]
    fn relay_dipakai_saat_aktif() {
        let http = HttpStub::urutan(vec![(200, "GAMBAR-RELAY")]);
        let r = run_dengan_relay(
            http.clone(),
            Some(gambar_uji()),
            ".oktzbanana make it anime",
            Some(relay_uji()),
        );
        assert_eq!(bytes_gambar(&r), b"GAMBAR-RELAY");
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].ends_with("/openmedia"), "{seen:?}");
    }

    #[test]
    fn relay_error_tidak_fallback_ke_direct() {
        for status in [401, 413, 429, 502] {
            let http = HttpStub::urutan(gabung(vec![(status, "relay error")], horde_sukses()));
            let r = run_dengan_relay(
                http.clone(),
                Some(gambar_uji()),
                ".oktzbanana make it anime",
                Some(relay_uji()),
            );
            assert_eq!(bytes_gambar(&r), gambar_uji(), "status {status}");
            let seen = http.seen.lock().unwrap();
            assert!(!seen.iter().any(|u| u.contains("hf.space")), "{seen:?}");
            assert!(
                seen.iter().any(|u| u.contains("/generate/async")),
                "{seen:?}"
            );
        }
    }

    #[test]
    fn fallback_ke_clotheschange_kalau_horde_gagal() {
        // Stub clotheschange tidak lengkap: cukup membuktikan jalurnya dicoba
        // setelah Horde gagal (keberhasilan clotheschange diuji di modulnya).
        let http = HttpStub::urutan(vec![(500, "{}")]);
        let r = run(
            http.clone(),
            Some(gambar_uji()),
            ".oktzbanana make it anime",
        );
        assert!(body(&r).contains("kendala"), "{}", body(&r));
        let seen = http.seen.lock().unwrap();
        assert!(
            seen.iter()
                .any(|u| u.contains("/v6.0/api/creation/app/config")),
            "{seen:?}"
        );
    }

    #[test]
    fn unduh_gagal_kembalikan_pesan_gagal() {
        let r = run(
            HttpStub::offline(),
            Some(vec![1, 2, 3]),
            ".oktzbanana ubah merah",
        );
        assert!(body(&r).contains("kendala"));
    }

    #[test]
    fn quoted_dipakai_kalau_tidak_ada_media_trigger() {
        let http = HttpStub::urutan(openmedia_sukses());
        let ctx = Ctx {
            text: ".oktzbanana ubah".into(),
            prefix: ".".into(),
            args: vec!["ubah".into()],
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            command: "oktzbanana".into(),
            http,
            media_fetch: Arc::new(MediaStub {
                bytes: gambar_uji(),
                fail: false,
            }),
            quoted: Some(QuotedMessage {
                id: "q1".into(),
                sender: "628999@s.whatsapp.net".into(),
                chat: "628111@s.whatsapp.net".into(),
                text: String::new(),
                kind: QuotedKind::Image,
                mimetype: None,
                file_name: None,
                from_me: false,
                timestamp: 0,
            }),
            ..Default::default()
        };
        let r = oktzbanana(ctx);
        assert_eq!(bytes_gambar(&r), b"GAMBAR-OPENMEDIA");
    }
}
