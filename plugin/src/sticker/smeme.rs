//! Sticker meme dari gambar (memegen.link).
//!
//! `Keterbatasan:` versi awal mengunggah gambar 512x512 `contain` transparan ke Telegraph;
//! `gambar` Rust tidak punya mode itu, jadi gambar diunggah apa adanya (dikonversi PNG
//! kalau bisa) — memegen menyesuaikan ukuran latar sendiri.

use oktz_plugin_api::registry::{IncomingKind, MultipartPart};
use oktz_plugin_api::{Ctx, EXIF_EMOJIS, HttpCall, MediaSource, Reply, StickerOpsi, plugin};

use crate::tools::phisingataubukan::encode_uri_component;

/// Kartu pakai saat tidak ada gambar.
pub(crate) fn pakai(prefix: &str, command: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.smeme.k2e1a2fa152",
        &[
            ("p0", &format!("{}", prefix)),
            ("p1", &format!("{}", command)),
        ],
    )
}

/// Format `top|bottom` salah.
pub(crate) fn format_salah(prefix: &str, command: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.smeme.kd8a5d6bfd6",
        &[
            ("p0", &format!("{}", prefix)),
            ("p1", &format!("{}", command)),
        ],
    )
}

/// Media gagal diunduh.
pub(crate) const GAGAL_UNDUH: &str = "❌ *ɢᴀɢᴀʟ*\n\n> Gagal mengunduh media";

/// Unggah gambar gagal.
pub(crate) const GAGAL_UPLOAD: &str = "❌ *ɢᴀɢᴀʟ*\n\n> Gagal upload gambar, coba lagi nanti";

/// `encodeText` untuk memegen: teks kosong jadi `_`, lalu
/// `encodeURIComponent` dengan `-` → `--`, `_` → `__`, `%20` → `_`.
pub(crate) fn encode_text(teks: &str) -> String {
    if teks.is_empty() {
        return "_".to_string();
    }
    encode_uri_component(teks)
        .replace('-', "--")
        .replace('_', "__")
        .replace("%20", "_")
}

/// URL meme.
pub(crate) fn url_meme(top: &str, bottom: &str, background: &str) -> String {
    format!(
        "https://api.memegen.link/images/custom/{}/{}.png?background={}",
        encode_text(top),
        encode_text(bottom),
        encode_uri_component(background)
    )
}

fn ada_media(ctx: &Ctx) -> bool {
    ctx.is_media_kind(IncomingKind::Image)
        || ctx.is_media_kind(IncomingKind::Sticker)
        || ctx.is_media_kind(IncomingKind::Video)
        || ctx
            .quoted()
            .is_some_and(|q| q.kind.is_image() || q.kind.is_sticker() || q.kind.is_video())
}

/// Unggah ke Nekohime; Telegraph sudah menolak upload (`400 Unknown error`).
fn unggah_gambar(ctx: &Ctx, png: Vec<u8>) -> Option<String> {
    let res = ctx
        .http
        .call(
            &HttpCall::post("https://cdn.nekohime.site/upload").multipart(vec![
                MultipartPart::file("file", "meme.png", png).with_mimetype("image/png"),
            ]),
        )
        .ok()?;
    let body = res.json()?;
    let files = body.get("files")?;
    let url = if files.is_array() {
        files.get(0)?.get("url")
    } else {
        files.get("url")
    }?;
    let url = url.as_str().filter(|s| !s.is_empty())?;
    Some(url.to_string())
}

/// Konversi gambar/video ke PNG. Sticker animasi dan video butuh frame
/// pertama lewat ffmpeg; kalau keduanya gagal, byte asli dipakai apa adanya.
fn ke_png(media: &[u8]) -> Vec<u8> {
    if let Ok(gambar) = oktz_plugin_api::gambar::sharp(media)
        && let Ok(png) = gambar.ke_png()
    {
        return png;
    }
    oktz_plugin_api::ffmpeg::jalankan_dengan_masukan(
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            "pipe:0",
            "-frames:v",
            "1",
            "-vf",
            "scale=512:512:force_original_aspect_ratio=decrease",
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "pipe:1",
        ],
        media,
    )
    .ok()
    .filter(|b| !b.is_empty())
    .unwrap_or_else(|| media.to_vec())
}

#[plugin(
    name = "smeme",
    alias = ["memesticker", "memes"],
    category = "sticker",
    description = "Membuat sticker meme dari gambar",
    usage = ".smeme <top>|<bottom>",
    example = ".smeme Ketika|Kamu Lupa",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn smeme(ctx: Ctx) -> Reply {
    if !ada_media(&ctx) {
        return Reply::text(pakai(&ctx.prefix, &ctx.command));
    }

    // `m.args.join(" ")`.
    let input = ctx.args.join(" ");
    if input.is_empty() || !input.contains('|') {
        return Reply::text(format_salah(&ctx.prefix, &ctx.command));
    }

    // `input.split("|").map(s => s.trim())` — hanya dua bagian pertama
    // dipakai.
    let mut bagian = input.split('|');
    let top = bagian.next().unwrap_or("").trim().to_string();
    let bottom = bagian.next().unwrap_or("").trim().to_string();

    // Media yang di-reply dulu kalau memang media, lalu
    // pesan pemicu.
    let media = if ctx.quoted().is_some_and(|q| q.is_media()) {
        ctx.download_quoted_media().ok()
    } else if ctx.is_media() {
        ctx.download_media().ok()
    } else {
        None
    };
    let Some(media) = media else {
        return Reply::text(GAGAL_UNDUH).with_reaction("❌");
    };

    let Some(background) = unggah_gambar(&ctx, ke_png(&media)) else {
        return Reply::text(GAGAL_UPLOAD).with_reaction("❌");
    };

    // Unduh meme jadi sticker.
    let Ok(res) = ctx
        .http
        .call(&HttpCall::get(url_meme(&top, &bottom, &background)).header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
        ))
    else {
        return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
    };
    let buf = res.body.bytes().to_vec();
    if buf.is_empty() {
        return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
    }

    // → `sendImageAsSticker`: hasil
    // memegen adalah PNG — WA menolak sticker yang byte-nya bukan WebP
    // (mimetype wire selalu `image/webp`), jadi wajib konversi + EXIF dulu.
    let (packname, author) = crate::sticker::sticker::metadata(&ctx, None, None);
    let webp = match oktz_plugin_api::gambar_ke_stiker_webp(&buf, &[]) {
        Ok(w) => w,
        Err(_) => return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢"),
    };
    let bytes = oktz_plugin_api::tempel_metadata_stiker(&webp, &packname, &author, &EXIF_EMOJIS)
        .unwrap_or(webp);
    Reply::sticker_opsi(
        MediaSource::bytes(bytes).with_mimetype("image/webp"),
        StickerOpsi::gambar()
            .with_packname(packname)
            .with_author(author),
    )
    .with_reaction("✅")
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{
        HttpBody, HttpError, HttpGet, HttpResponse, IncomingMedia, MediaError, MediaFetch,
        MediaOrigin,
    };
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    const ME: &str = "628111@s.whatsapp.net";

    #[derive(Debug)]
    struct Stub {
        balasan: Mutex<Vec<(String, Vec<u8>)>>,
        gagal: bool,
    }

    impl Stub {
        fn baru() -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Mutex::new(Vec::new()),
                gagal: false,
            })
        }
        fn gagal() -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Mutex::new(Vec::new()),
                gagal: true,
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.balasan
                .lock()
                .unwrap()
                .push((url.to_string(), b"PNG".to_vec()));
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(b"PNG".to_vec()),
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
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            if self.gagal {
                return Err(HttpError {
                    message: "offline".into(),
                });
            }
            if req.url.contains("nekohime.site") {
                return Ok(HttpResponse {
                    status: 200,
                    body: HttpBody::Bytes {
                        data: Arc::from(
                            br#"{"files":[{"url":"https://cdn.nekohime.site/file/abc.png"}]}"#
                                .to_vec(),
                        ),
                        mimetype: None,
                    },
                    headers: vec![],
                });
            }
            self.get(&req.url)
        }
    }

    #[derive(Debug)]
    struct MediaStub;

    impl MediaFetch for MediaStub {
        fn download(&self, _: MediaOrigin) -> Result<Vec<u8>, MediaError> {
            Ok(b"PNG".to_vec())
        }
    }

    fn ctx_of(http: Arc<dyn HttpGet>, gambar: bool, args: &[&str]) -> Ctx {
        Ctx {
            text: args.join(" "),
            args: args.iter().map(|a| (*a).to_string()).collect(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "smeme".into(),
            http,
            media: gambar.then(|| IncomingMedia {
                kind: IncomingKind::Image,
                mimetype: Some("image/png".into()),
                file_name: None,
                caption: String::new(),
            }),
            ..Ctx::default()
        }
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations().text_body().unwrap_or("").to_string()
    }

    fn reaksi(r: &Reply) -> Option<&str> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji.as_str()),
            _ => None,
        }
    }

    #[test]
    fn output_sama_dengan_js() {
        assert_eq!(
            pakai(".", "smeme"),
            "😂 *ᴍᴇᴍᴇ sᴛɪᴄᴋᴇʀ*\n\n> Reply atau kirim gambar/sticker/video dengan caption\n\n`Contoh: .smeme Top|Bottom`"
        );
        assert_eq!(
            format_salah(".", "smeme"),
            "😂 *ᴍᴇᴍᴇ sᴛɪᴄᴋᴇʀ*\n\n> Format: top|bottom\n\n`Contoh: .smeme Ketika|Kamu Lupa`"
        );
        assert_eq!(GAGAL_UNDUH, "❌ *ɢᴀɢᴀʟ*\n\n> Gagal mengunduh media");
        assert_eq!(
            GAGAL_UPLOAD,
            "❌ *ɢᴀɢᴀʟ*\n\n> Gagal upload gambar, coba lagi nanti"
        );
    }

    #[test]
    fn meta_sama_dengan_js() {
        let p = oktz_plugin_api::find("smeme").unwrap();
        assert_eq!(p.meta.name, "smeme");
        assert_eq!(p.meta.alias, ["memesticker", "memes"]);
        assert_eq!(p.meta.category, "sticker");
        assert_eq!(p.meta.description, "Membuat sticker meme dari gambar");
        assert_eq!(p.meta.usage, ".smeme <top>|<bottom>");
        assert_eq!(p.meta.example, ".smeme Ketika|Kamu Lupa");
        assert_eq!(p.meta.cooldown, 10);
        assert_eq!(p.meta.energi, 1);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
    }

    #[test]
    fn setiap_alias_menunjuk_plugin_ini() {
        for a in ["memesticker", "memes"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "smeme");
        }
    }

    #[test]
    fn encode_text_mengikuti_aturan_js() {
        assert_eq!(encode_text(""), "_");
        assert_eq!(encode_text("a-b"), "a--b");
        assert_eq!(encode_text("a_b"), "a__b");
        assert_eq!(encode_text("a b"), "a_b");
        assert_eq!(encode_text("Halo dunia"), "Halo_dunia");
    }

    #[test]
    fn url_meme_mengikuti_pola_js() {
        assert_eq!(
            url_meme("atas", "bawah", "https://telegra.ph/file/a.jpg"),
            "https://api.memegen.link/images/custom/atas/bawah.png?background=https%3A%2F%2Ftelegra.ph%2Ffile%2Fa.jpg"
        );
    }

    #[test]
    fn tanpa_gambar_menampilkan_kartu_pakai() {
        let r = smeme(ctx_of(Stub::baru(), false, &["a|b"]));
        assert_eq!(teks(&r), pakai(".", "smeme"));
        assert_eq!(reaksi(&r), None);
    }

    #[test]
    fn video_dan_sticker_diterima_sebagai_media() {
        let mut video = ctx_of(Stub::baru(), false, &["a|b"]);
        video.media = Some(IncomingMedia {
            kind: IncomingKind::Video,
            mimetype: Some("video/mp4".into()),
            file_name: None,
            caption: String::new(),
        });
        assert!(ada_media(&video));

        let mut stiker = ctx_of(Stub::baru(), false, &["a|b"]);
        stiker.media = Some(IncomingMedia {
            kind: IncomingKind::Sticker,
            mimetype: Some("image/webp".into()),
            file_name: None,
            caption: String::new(),
        });
        assert!(ada_media(&stiker));
        assert!(!ada_media(&ctx_of(Stub::baru(), false, &["a|b"])));
    }

    #[test]
    fn format_tanpa_pipes_menampilkan_pesan_format() {
        let r = smeme(ctx_of(Stub::baru(), true, &["niat"]));
        assert_eq!(teks(&r), format_salah(".", "smeme"));
        assert_eq!(reaksi(&r), None);
    }

    #[test]
    fn media_gagal_diunduh_menampilkan_pesan_gagal() {
        let r = smeme(ctx_of(Stub::baru(), true, &["a|b"]));
        // `Ctx::default()` memakai `NoMediaFetch` yang selalu gagal.
        assert_eq!(teks(&r), GAGAL_UNDUH);
        assert_eq!(reaksi(&r), Some("❌"));
    }

    #[test]
    fn gagal_upload_menampilkan_pesan_gagal_upload() {
        let mut ctx = ctx_of(Stub::gagal(), true, &["a|b"]);
        ctx.media_fetch = Arc::new(MediaStub);
        let r = smeme(ctx);
        assert_eq!(teks(&r), GAGAL_UPLOAD);
        assert_eq!(reaksi(&r), Some("❌"));
    }

    #[test]
    fn hasil_memegen_png_dikonversi_webp_dengan_exif() {
        // sendImageAsSticker: PNG dari memegen wajib jadi WebP,
        // bukan dikirim mentah — WA menolak sticker ber-byte PNG.
        let png = std::fs::read("../assets/image/foto.jpeg").expect("baca foto.jpeg");
        #[derive(Debug)]
        struct MemegenStub(Vec<u8>);
        impl HttpGet for MemegenStub {
            fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
                Ok(HttpResponse {
                    status: 200,
                    body: HttpBody::Bytes {
                        data: Arc::from(self.0.as_slice()),
                        mimetype: Some("image/png".into()),
                    },
                    headers: vec![],
                })
            }
            fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
                unimplemented!()
            }
            fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
                unimplemented!()
            }
            fn post_multipart(
                &self,
                _: &str,
                _: &[(&str, HttpBody)],
            ) -> Result<HttpResponse, HttpError> {
                unimplemented!()
            }
            fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
                if req.url.starts_with("https://cdn.nekohime.site") {
                    return Ok(HttpResponse {
                        status: 200,
                        body: HttpBody::Bytes {
                            data: Arc::from(
                                br#"{"files":[{"url":"https://cdn.nekohime.site/file/abc.png"}]}"#
                                    .to_vec(),
                            ),
                            mimetype: None,
                        },
                        headers: vec![],
                    });
                }
                self.get(&req.url)
            }
        }
        let mut ctx = ctx_of(Arc::new(MemegenStub(png)), true, &["a|b"]);
        ctx.media_fetch = Arc::new(MediaStub);
        let r = smeme(ctx);
        assert_eq!(reaksi(&r), Some("✅"));
        match r.without_mutations() {
            Reply::Reaction { reply, .. } => match reply.as_ref() {
                Reply::Sticker { media, .. } => {
                    let bytes = match media.as_ref().expect("sticker butuh sumber") {
                        MediaSource::Bytes { data, .. } => data.clone(),
                        m => panic!("harus bytes: {m:?}"),
                    };
                    assert!(
                        bytes.starts_with(b"RIFF"),
                        "harus WebP, dapat {bytes:?}",
                        bytes = &bytes[..16.min(bytes.len())]
                    );
                }
                lain => panic!("harus sticker, dapat {lain:?}"),
            },
            lain => panic!("harus reaction sticker, dapat {lain:?}"),
        }
    }
}
