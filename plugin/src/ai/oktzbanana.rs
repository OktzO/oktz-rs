//! Edit gambar dengan Qwen Image Edit 2511 NSFW lewat Gradio Space HF.
//!
//! Kuota ZeroGPU dihitung per IP dan di luar kendali plugin; kalau habis,
//! pesan dari Space diteruskan apa adanya.

use oktz_plugin_api::{Ctx, IncomingKind, MediaSource, Reply, plugin};
use oktz_scraper::unggah::mime_gambar;
use oktz_scraper::{clotheschange, openmedia};

const GAGAL: &str = "🍀 *Waduhh, sepertinya ini ada kendala*\n\
                     Silahkan coba lagi nanti, dimohon jangan spam";

#[plugin(
    name = "oktzbanana",
    alias = [],
    category = "ai",
    description = "Edit gambar dengan Qwen Image Edit 2511 NSFW",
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
        return Reply::text(format!(
            "🍌 *OKTZ BANANA*\n\n\
             > Edit gambar dengan Qwen Image Edit 2511 NSFW\n\n\
             `Contoh: {}oktzbanana make it anime style`\n\n\
             > Reply atau kirim gambar dengan caption",
            ctx.prefix
        ));
    }

    let is_image =
        ctx.is_media_kind(IncomingKind::Image) || ctx.quoted().is_some_and(|q| q.kind.is_image());

    if !is_image {
        return Reply::text("🍌 *ᴏᴋᴛᴢ ʙᴀɴᴀɴᴀ*\n\n> Reply atau kirim gambar dengan caption");
    }

    let hasil_unduh = if ctx.is_media_kind(IncomingKind::Image) {
        ctx.download_media()
    } else {
        ctx.download_quoted_media()
    };
    let Ok(buffer) = hasil_unduh else {
        return Reply::text("❌ *ɢᴀɢᴀʟ*\n\n> Gagal mengunduh gambar").with_reaction("❌");
    };

    let hasil = clotheschange::edit(ctx.http.as_ref(), &buffer, &prompt).or_else(|e| {
        tracing::warn!(error = %e.message, "clotheschange gagal, fallback openmedia");
        openmedia::edit(ctx.http.as_ref(), &buffer, &prompt).inspect_err(|e2| {
            tracing::warn!(error = %e2.message, "openmedia gagal");
        })
    });

    match hasil {
        Ok(hasil) => {
            let mime = mime_gambar(&hasil);
            Reply::image(MediaSource::bytes(hasil).with_mimetype(mime), String::new())
                .with_reaction("✅")
        }
        Err(e) if e.message.to_ascii_lowercase().contains("quota") => {
            Reply::text(format!("🍌 *KUOTA HABIS*\n\n> {}", e.message)).with_reaction("❌")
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

    fn run(http: Arc<HttpStub>, media: Option<Vec<u8>>, text: &str) -> Reply {
        let args: Vec<String> = text
            .split_whitespace()
            .skip(1)
            .map(str::to_string)
            .collect();
        let ctx = Ctx {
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

    #[test]
    fn sukses_kirim_gambar_byte() {
        let http = HttpStub::urutan(vec![
            (200, r#"{"code":0,"data":[]}"#),
            (200, r#"{"event_id":"ev1"}"#),
            (
                200,
                "event: complete\ndata: [{\"url\":\"https://cdn/x.png\"}]\n",
            ),
            (200, "GAMBAR"),
        ]);
        let r = run(
            http.clone(),
            Some(vec![9, 8, 7]),
            ".oktzbanana make it anime",
        );
        assert_eq!(bytes_gambar(&r), b"GAMBAR");
        assert_eq!(http.seen.lock().unwrap().len(), 4);
    }

    #[test]
    fn fallback_ke_hf_kalau_clotheschange_gagal() {
        let http = HttpStub::urutan(vec![
            (200, r#"{"code":0,"data":[]}"#),
            (200, r#"{"event_id":"ev1"}"#),
            (
                200,
                "event: complete\ndata: [{\"url\":\"https://cdn/x.png\"}]\n",
            ),
            (200, "GAMBAR"),
        ]);
        let r = run(
            http.clone(),
            Some(vec![9, 8, 7]),
            ".oktzbanana make it anime",
        );
        assert_eq!(bytes_gambar(&r), b"GAMBAR");
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 4);
        assert!(seen[0].contains("/v6.0/api/creation/image/models"));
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
        let http = HttpStub::urutan(vec![
            (200, r#"{"code":0,"data":[]}"#),
            (200, r#"{"event_id":"ev1"}"#),
            (
                200,
                "event: complete\ndata: [{\"url\":\"https://cdn/x.png\"}]\n",
            ),
            (200, "GAMBAR"),
        ]);
        let ctx = Ctx {
            text: ".oktzbanana ubah".into(),
            prefix: ".".into(),
            args: vec!["ubah".into()],
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            command: "oktzbanana".into(),
            http,
            media_fetch: Arc::new(MediaStub {
                bytes: vec![9, 8, 7],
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
        assert_eq!(bytes_gambar(&r), b"GAMBAR");
    }
}
