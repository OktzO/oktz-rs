//! Edit gambar dengan prompt lewat `oktz_scraper::seaart::live3d` (api-faa).
//!
//! `Keterbatasan:` versi awal bereaksi `🕕` lalu `✅`/`❌`; `Reply::with_reaction` hanya satu
//! emoji, jadi hanya reaksi penutup yang dibawa.

use oktz_plugin_api::{Ctx, IncomingKind, MediaSource, Reply, plugin};
use oktz_scraper::openmedia;
use oktz_scraper::seaart::live3d;
use oktz_scraper::unggah::mime_gambar;

const GAGAL: &str = "🍀 *Waduhh, sepertinya ini ada kendala*\n\
                     Silahkan coba lagi nanti, dimohon jangan spam";

#[plugin(
    name = "nanobanana",
    alias = [],
    category = "ai",
    description = "Edit gambar dengan AI menggunakan prompt",
    usage = ".nanobanana <prompt>",
    example = ".nanobanana make it anime style",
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
pub fn nanobanana(ctx: Ctx) -> Reply {
    let prompt = ctx.args.join(" ");
    if prompt.trim().is_empty() {
        return Reply::text(format!(
            "🍌 *RIMURU BANANA SUPER*\n\n\
             > Edit gambar dengan AI\n\n\
             `Contoh: {}nanobanana make it anime style`\n\n\
             > Reply atau kirim gambar dengan caption",
            ctx.prefix
        ));
    }

    let is_image =
        ctx.is_media_kind(IncomingKind::Image) || ctx.quoted().is_some_and(|q| q.kind.is_image());

    if !is_image {
        return Reply::text("🍌 *ɴᴀɴᴏ ʙᴀɴᴀɴᴀ*\n\n> Reply atau kirim gambar dengan caption");
    }

    let hasil_unduh = if ctx.is_media_kind(IncomingKind::Image) {
        ctx.download_media()
    } else {
        ctx.download_quoted_media()
    };
    let Ok(buffer) = hasil_unduh else {
        return Reply::text("❌ *ɢᴀɢᴀʟ*\n\n> Gagal mengunduh gambar").with_reaction("❌");
    };

    let hasil = live3d(ctx.http.as_ref(), &buffer, &prompt).or_else(|e| {
        tracing::warn!(error = %e.message, "live3d gagal, fallback openmedia");
        openmedia::edit(ctx.http.as_ref(), &buffer, &prompt)
    });

    match hasil {
        Ok(hasil) => {
            let mime = mime_gambar(&hasil);
            Reply::image(MediaSource::bytes(hasil).with_mimetype(mime), String::new())
                .with_reaction("✅")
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

    fn run(
        http: Arc<HttpStub>,
        media: Option<Vec<u8>>,
        media_fail: bool,
        quoted: bool,
        text: &str,
    ) -> Reply {
        run_dengan_prefix(".", http, media, media_fail, quoted, text)
    }

    fn run_dengan_prefix(
        prefix: &str,
        http: Arc<HttpStub>,
        media: Option<Vec<u8>>,
        media_fail: bool,
        quoted: bool,
        text: &str,
    ) -> Reply {
        let args: Vec<String> = text
            .split_whitespace()
            .skip(1)
            .map(str::to_string)
            .collect();
        let ctx = Ctx {
            text: text.to_string(),
            prefix: prefix.into(),
            args,
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            command: "nanobanana".into(),
            http,
            media: media.as_ref().map(|_| oktz_plugin_api::IncomingMedia {
                kind: oktz_plugin_api::IncomingKind::Image,
                mimetype: Some("image/jpeg".into()),
                file_name: None,
                caption: String::new(),
            }),
            media_fetch: Arc::new(MediaStub {
                bytes: media.unwrap_or_default(),
                fail: media_fail,
            }),
            quoted: if quoted {
                Some(QuotedMessage {
                    id: "q1".into(),
                    sender: "628999@s.whatsapp.net".into(),
                    chat: "628111@s.whatsapp.net".into(),
                    text: String::new(),
                    kind: QuotedKind::Image,
                    mimetype: None,
                    file_name: None,
                    from_me: false,
                    timestamp: 0,
                })
            } else {
                None
            },
            ..Default::default()
        };
        nanobanana(ctx)
    }

    fn alur_live3d(gambar: &'static str) -> Vec<(u16, &'static str)> {
        vec![
            (200, r#"{"show_url":"https://pixhost.example/show/1"}"#),
            (
                200,
                "<div class=\"image-img\" src=\"https://cdn.example/img.jpg\"></div>",
            ),
            (200, gambar),
        ]
    }

    fn body(r: &Reply) -> String {
        r.without_mutations().text_body().unwrap_or("").to_string()
    }

    fn reaksi(r: &Reply) -> Option<String> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji.clone()),
            _ => None,
        }
    }

    fn bytes_gambar(r: &Reply) -> (Vec<u8>, Option<String>) {
        match r.without_mutations().tanpa_reaksi() {
            Reply::Image { media, .. } => match media {
                Some(MediaSource::Bytes { data, mimetype }) => (data.to_vec(), mimetype.clone()),
                lain => panic!("harus bytes, dapat {lain:?}"),
            },
            lain => panic!("harus image, dapat {lain:?}"),
        }
    }

    #[test]
    fn terdaftar_dengan_meta() {
        let p = oktz_plugin_api::find("nanobanana").unwrap();
        assert_eq!(p.meta.name, "nanobanana");
        assert!(p.meta.alias.is_empty());
        assert_eq!(p.meta.category, "ai");
        assert_eq!(
            p.meta.description,
            "Edit gambar dengan AI menggunakan prompt"
        );
        assert_eq!(p.meta.usage, ".nanobanana <prompt>");
        assert_eq!(p.meta.example, ".nanobanana make it anime style");
        assert_eq!(p.meta.cooldown, 30);
        assert_eq!(p.meta.energi, 1);
        assert!(p.meta.is_enabled);
        assert!(!p.meta.is_group && !p.meta.is_private && !p.meta.is_owner);
        assert!(p.meta.is_premium && !p.meta.is_admin && !p.meta.is_bot_admin);
    }

    #[test]
    fn tanpa_prompt_tampilkan_bantuan() {
        let r = run(HttpStub::offline(), None, false, false, ".nanobanana");
        assert_eq!(
            body(&r),
            "🍌 *RIMURU BANANA SUPER*\n\n\
             > Edit gambar dengan AI\n\n\
             `Contoh: .nanobanana make it anime style`\n\n\
             > Reply atau kirim gambar dengan caption"
        );
        assert_eq!(reaksi(&r), None);
    }

    #[test]
    fn bantuan_memakai_prefix_dari_ctx() {
        let r = run_dengan_prefix("/", HttpStub::offline(), None, false, false, "/nanobanana");
        assert!(body(&r).contains("`Contoh: /nanobanana make it anime style`"));
    }

    #[test]
    fn tanpa_gambar_tampilkan_pesan() {
        let r = run(
            HttpStub::offline(),
            None,
            false,
            false,
            ".nanobanana make it anime style",
        );
        assert_eq!(
            body(&r),
            "🍌 *ɴᴀɴᴏ ʙᴀɴᴀɴᴀ*\n\n> Reply atau kirim gambar dengan caption"
        );
        assert_eq!(reaksi(&r), None);
    }

    #[test]
    fn sukses_kirim_gambar_byte_dari_api_faa() {
        let http = HttpStub::urutan(alur_live3d("GAMBAR"));
        let r = run(
            http.clone(),
            Some(vec![9, 8, 7]),
            false,
            false,
            ".nanobanana make it anime style",
        );
        assert_eq!(
            bytes_gambar(&r),
            (b"GAMBAR".to_vec(), Some("image/jpeg".into()))
        );
        assert_eq!(reaksi(&r), Some("✅".into()));
        let seen = http.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[0], "https://api.pixhost.to/images");
        assert_eq!(seen[1], "https://pixhost.example/show/1");
        assert_eq!(
            seen[2],
            "https://api-faa.my.id/faa/nano-banana?url=https%3A%2F%2Fcdn.example%2Fimg.jpg&prompt=make%20it%20anime%20style"
        );
    }

    #[test]
    fn quoted_dipakai_kalau_tidak_ada_media_trigger() {
        let http = HttpStub::urutan(alur_live3d("GAMBAR"));
        let r = run(http, None, false, true, ".nanobanana make it anime style");
        assert_eq!(bytes_gambar(&r).0, b"GAMBAR");
        assert_eq!(reaksi(&r), Some("✅".into()));
    }

    #[test]
    fn unduh_gagal_kembalikan_pesan_gagal() {
        let r = run(
            HttpStub::offline(),
            Some(vec![1, 2, 3]),
            true,
            false,
            ".nanobanana ubah merah",
        );
        assert_eq!(body(&r), "❌ *ɢᴀɢᴀʟ*\n\n> Gagal mengunduh gambar");
        assert_eq!(reaksi(&r), Some("❌".into()));
    }

    #[test]
    fn live3d_gagal_kembalikan_pesan_kendala() {
        let r = run(
            HttpStub::offline(),
            Some(vec![1, 2, 3]),
            false,
            false,
            ".nanobanana ubah merah",
        );
        assert_eq!(body(&r), GAGAL);
        assert_eq!(reaksi(&r), Some("❌".into()));
    }

    #[test]
    fn fallback_openmedia_kalau_live3d_gagal() {
        let http = HttpStub::urutan(vec![
            (500, "{}"),
            (200, r#"{"event_id":"ev1"}"#),
            (
                200,
                "event: complete\ndata: [{\"url\":\"https://cdn/x.png\"}]\n",
            ),
            (200, "GAMBAR"),
        ]);
        let r = run(
            http.clone(),
            Some(vec![1, 2, 3]),
            false,
            false,
            ".nanobanana ubah merah",
        );
        assert_eq!(bytes_gambar(&r).0, b"GAMBAR");
        let seen = http.seen.lock().unwrap();
        assert!(seen.iter().any(|u| u.contains("hf.space")), "{seen:?}");
    }
}
