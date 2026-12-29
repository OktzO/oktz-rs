//! Buat/edit gambar lewat ezmaker.ai (Turnstile lokal + API bertanda tangan).

use oktz_plugin_api::{Ctx, IncomingKind, MediaSource, Reply, plugin};
use oktz_scraper::ezmaker;
use oktz_scraper::unggah::mime_gambar;

const GAGAL: &str = "🍀 *Waduhh, sepertinya ini ada kendala*\n\
                     Silahkan coba lagi nanti, dimohon jangan spam";
const GAGAL_UNDUH: &str = "❌ *ɢᴀɢᴀʟ*\n\n> Gagal mengunduh gambar";

fn bantuan(prefix: &str) -> String {
    format!(
        "🍌 *BETA BANANA*\n\n\
         > Edit gambar atau buat gambar dengan AI\n\n\
         `Contoh: {prefix}betabanana make it anime style`\n\n\
         > Reply/kirim gambar untuk edit, atau langsung prompt untuk buat gambar"
    )
}

fn siapkan_gambar(hasil: Vec<u8>) -> Result<(Vec<u8>, &'static str), String> {
    let mime = mime_gambar(&hasil);
    if mime == "image/webp" {
        let png = oktz_plugin_api::gambar::sharp(&hasil)?.ke_png()?;
        return Ok((png, "image/png"));
    }
    oktz_plugin_api::gambar::dimensi(&hasil)?;
    Ok((hasil, mime))
}

#[plugin(
    name = "betabanana",
    alias = [],
    category = "ai",
    description = "Edit atau buat gambar dengan AI menggunakan prompt",
    usage = ".betabanana <prompt>",
    example = ".betabanana make it anime style",
    cooldown = 30,
    energi = 1,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = true,
    is_admin = false,
    is_bot_admin = false
)]
pub fn betabanana(ctx: Ctx) -> Reply {
    inti(&ctx, oktz_scraper::turnstile::token)
}

fn inti<F>(ctx: &Ctx, ambil_token: F) -> Reply
where
    F: FnOnce(&str, &str) -> Result<String, String>,
{
    let prompt = ctx.args.join(" ");
    if prompt.trim().is_empty() {
        return Reply::text(bantuan(&ctx.prefix));
    }

    let is_image =
        ctx.is_media_kind(IncomingKind::Image) || ctx.quoted().is_some_and(|q| q.kind.is_image());

    let buffer = if is_image {
        let hasil = if ctx.is_media_kind(IncomingKind::Image) {
            ctx.download_media()
        } else {
            ctx.download_quoted_media()
        };
        match hasil {
            Ok(b) => Some(b),
            Err(_) => return Reply::text(GAGAL_UNDUH).with_reaction("❌"),
        }
    } else {
        None
    };

    let token = match ambil_token(ezmaker::HALAMAN, ezmaker::SITEKEY) {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!(error = %e, "betabanana: solver Turnstile gagal");
            return Reply::text(GAGAL).with_reaction("❌");
        }
    };

    let hasil = match buffer.as_deref() {
        Some(gambar) => ezmaker::edit(ctx.http.as_ref(), gambar, &prompt, &token),
        None => ezmaker::generate(ctx.http.as_ref(), &prompt, &token),
    };
    match hasil {
        Ok(hasil) => match siapkan_gambar(hasil) {
            Ok((gambar, mime)) => Reply::image(
                MediaSource::bytes(gambar).with_mimetype(mime),
                String::new(),
            )
            .with_reaction("✅"),
            Err(e) => {
                tracing::warn!(error = %e, "betabanana: gambar hasil tidak valid");
                Reply::text(GAGAL).with_reaction("❌")
            }
        },
        Err(e) => {
            tracing::warn!(error = %e.message, "betabanana: ezmaker gagal");
            Reply::text(GAGAL).with_reaction("❌")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{
        HttpBody, HttpCall, HttpError, HttpGet, HttpResponse, IncomingMedia, MediaError,
        MediaFetch, MediaOrigin, QuotedKind, QuotedMessage,
    };
    use serde_json::Value;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct HttpStub {
        seen: Mutex<Vec<HttpCall>>,
        balasan: Mutex<VecDeque<HttpResponse>>,
    }

    impl HttpStub {
        fn baru(balasan: Vec<(u16, Vec<u8>)>) -> Arc<Self> {
            Arc::new(Self {
                seen: Mutex::new(Vec::new()),
                balasan: Mutex::new(
                    balasan
                        .into_iter()
                        .map(|(status, body)| HttpResponse {
                            status,
                            body: HttpBody::Bytes {
                                data: Arc::from(body),
                                mimetype: None,
                            },
                            headers: vec![],
                        })
                        .collect(),
                ),
            })
        }
        fn offline() -> Arc<Self> {
            Self::baru(vec![])
        }
    }

    impl HttpGet for HttpStub {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            self.balasan
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| HttpError {
                    message: "stub habis".into(),
                })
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
        quoted_image: bool,
        media_fail: bool,
        token: Result<&str, &str>,
        text: &str,
    ) -> Reply {
        let args: Vec<String> = text
            .split_whitespace()
            .skip(1)
            .map(str::to_string)
            .collect();
        let ctx = Ctx {
            text: text.to_string(),
            args,
            prefix: ".".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            command: "betabanana".into(),
            http,
            media: media.as_ref().map(|_| IncomingMedia {
                kind: IncomingKind::Image,
                mimetype: Some("image/jpeg".into()),
                file_name: None,
                caption: String::new(),
            }),
            media_fetch: Arc::new(MediaStub {
                bytes: media.unwrap_or_else(|| {
                    if quoted_image {
                        vec![0x89, b'P', b'N', b'G']
                    } else {
                        Vec::new()
                    }
                }),
                fail: media_fail,
            }),
            quoted: quoted_image.then(|| QuotedMessage {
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
        inti(&ctx, move |_, _| {
            token.map(str::to_string).map_err(str::to_string)
        })
    }

    fn body(r: &Reply) -> String {
        r.without_mutations().text_body().unwrap_or("").to_string()
    }

    fn json(status: u16, s: &str) -> (u16, Vec<u8>) {
        (status, s.as_bytes().to_vec())
    }

    fn png_kecil() -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([255, 0, 0, 255]),
        ))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
        out.into_inner()
    }

    fn sukses_http() -> Arc<HttpStub> {
        HttpStub::baru(vec![
            json(
                200,
                r#"{"code":200,"data":{"task_id":"t1","points_type":-1,"call_type":3}}"#,
            ),
            json(
                200,
                r#"{"code":200,"data":{"status":2,"result_image":"https://art-global.ezmaker.ai/a.png"}}"#,
            ),
            (200, png_kecil()),
        ])
    }

    #[test]
    fn terdaftar_dengan_meta() {
        let p = oktz_plugin_api::find("betabanana").unwrap();
        assert_eq!(p.meta.name, "betabanana");
        assert!(p.meta.alias.is_empty());
        assert_eq!(p.meta.category, "ai");
        assert_eq!(p.meta.cooldown, 30);
        assert_eq!(p.meta.energi, 1);
        assert!(p.meta.is_premium);
        assert!(p.meta.is_enabled);
    }

    #[test]
    fn tanpa_prompt_tampilkan_bantuan_tanpa_solver() {
        let r = run(
            HttpStub::offline(),
            None,
            false,
            false,
            Err("tidak boleh dipanggil"),
            ".betabanana",
        );
        assert!(body(&r).contains("BETA BANANA"));
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn solver_gagal_kembalikan_kendala() {
        let r = run(
            HttpStub::offline(),
            None,
            false,
            false,
            Err("solver mati"),
            ".betabanana apel",
        );
        assert!(body(&r).contains("kendala"));
        assert!(matches!(
            r.without_mutations(),
            Reply::Reaction { emoji, .. } if emoji == "❌"
        ));
    }

    #[test]
    fn unduh_gambar_gagal_kembalikan_pesan() {
        let r = run(
            HttpStub::offline(),
            Some(vec![1, 2, 3]),
            false,
            true,
            Ok("1.TOKEN"),
            ".betabanana anime",
        );
        assert!(body(&r).contains("Gagal mengunduh gambar"));
    }

    #[test]
    fn teks_ke_gambar_sukses_tanpa_gambar() {
        let http = sukses_http();
        let r = run(
            http.clone(),
            None,
            false,
            false,
            Ok("1.TOKEN"),
            ".betabanana apel merah",
        );
        match r.without_mutations() {
            Reply::Reaction { emoji, reply } => {
                assert_eq!(emoji, "✅");
                match reply.as_ref() {
                    Reply::Image { media, caption, .. } => {
                        assert!(caption.is_empty());
                        let Some(MediaSource::Bytes { data, mimetype }) = media else {
                            panic!("harus bytes");
                        };
                        assert!(data.starts_with(&[0x89, b'P', b'N', b'G']));
                        assert_eq!(mimetype.as_deref(), Some("image/png"));
                    }
                    other => panic!("harus image, dapat {other:?}"),
                }
            }
            other => panic!("harus reaction, dapat {other:?}"),
        }
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        let create: Value = serde_json::from_slice(seen[0].body.as_ref().unwrap().bytes()).unwrap();
        assert_eq!(create["fn_name"], "demo-ez-text2image");
        assert_eq!(create["input"]["prompt"], "apel merah");
        assert_eq!(create["input"]["cf_token"], "1.TOKEN");
    }

    #[test]
    fn webp_hasil_dikonversi_ke_png() {
        let mut webp = std::io::Cursor::new(Vec::new());
        let gambar = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([255, 0, 0, 255]),
        ));
        gambar
            .write_to(&mut webp, image::ImageFormat::WebP)
            .unwrap();
        let (hasil, mime) = siapkan_gambar(webp.into_inner()).unwrap();
        assert_eq!(mime, "image/png");
        assert!(hasil.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn hasil_bukan_gambar_ditolak() {
        assert!(siapkan_gambar(b"<html>bukan gambar</html>".to_vec()).is_err());
    }

    #[test]
    fn edit_gambar_reply_memakai_upload_dan_edit() {
        let http = HttpStub::baru(vec![
            json(
                200,
                r#"{"code":200,"data":{"url":"ai-demo/upload-res/x.jpg"}}"#,
            ),
            json(
                200,
                r#"{"code":200,"data":{"task_id":"t2","points_type":-1,"call_type":5}}"#,
            ),
            json(
                200,
                r#"{"code":200,"data":{"status":2,"result_image":"https://art-global.ezmaker.ai/b.png"}}"#,
            ),
            (200, png_kecil()),
        ]);
        let r = run(
            http.clone(),
            None,
            true,
            false,
            Ok("1.TOKEN"),
            ".betabanana jadi anime",
        );
        assert!(matches!(
            r.without_mutations(),
            Reply::Reaction { emoji, .. } if emoji == "✅"
        ));
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 4);
        assert!(seen[0].url.ends_with("/upload-img-cdn"));
        let create: Value = serde_json::from_slice(seen[1].body.as_ref().unwrap().bytes()).unwrap();
        assert_eq!(create["fn_name"], "demo-qwen-image-editor");
        assert_eq!(create["input"]["mode"], "Single Edit");
    }

    #[test]
    fn api_gagal_kembalikan_kendala() {
        let http = HttpStub::baru(vec![json(400, r#"{"detail":"verification failed"}"#)]);
        let r = run(http, None, false, false, Ok("1.TOKEN"), ".betabanana apel");
        assert!(body(&r).contains("kendala"));
        assert!(matches!(
            r.without_mutations(),
            Reply::Reaction { emoji, .. } if emoji == "❌"
        ));
    }

    #[test]
    #[ignore = "butuh bin/cf-solve + jaringan"]
    fn live_teks_ke_gambar() {
        let http = oktz_plugin_api::UreqHttp::new();
        let token = oktz_scraper::turnstile::token(ezmaker::HALAMAN, ezmaker::SITEKEY).unwrap();
        let hasil = ezmaker::generate(&http, "a simple red cube on a white table", &token).unwrap();
        let (hasil, _) = siapkan_gambar(hasil).unwrap();
        assert!(hasil.len() > 100);
    }

    #[test]
    #[ignore = "butuh bin/cf-solve + jaringan"]
    fn live_edit_gambar() {
        let mut buf = Vec::new();
        let img = image::RgbImage::from_fn(512, 512, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        let http = oktz_plugin_api::UreqHttp::new();
        let token = oktz_scraper::turnstile::token(ezmaker::HALAMAN, ezmaker::SITEKEY).unwrap();
        let hasil = ezmaker::edit(&http, &buf, "turn into anime style", &token).unwrap();
        let (hasil, _) = siapkan_gambar(hasil).unwrap();
        assert!(hasil.len() > 100);
    }
}
