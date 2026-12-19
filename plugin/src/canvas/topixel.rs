//! Pixel art maker.
//!
//! Render piksel belum tersedia karena `oktz_plugin_api::gambar` tidak membuka
//! akses piksel mentah. Validasi input dan pemilihan blok tetap dijalankan;
//! langkah pixelate berakhir di pesan error standar.

use oktz_plugin_api::{Ctx, IncomingKind, Reply, plugin};

const LEVEL_DEFAULT: f64 = 12.0;

/// Hitung ukuran blok dari level 1..40; level kosong/tidak valid/0 memakai 12.
pub(crate) fn get_block(level: &str) -> u32 {
    let parsed = level.trim().parse::<f64>().unwrap_or(LEVEL_DEFAULT);
    let level = if parsed.is_nan() || parsed == 0.0 {
        LEVEL_DEFAULT
    } else {
        parsed
    };
    (41.0 - level.clamp(1.0, 40.0)).round() as u32
}

/// Kartu untuk pesan pemicu bukan gambar.
pub(crate) fn help(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.topixel.k491252ce4c",
        &[("p0", &format!("{}", prefix))],
    )
}

/// Sumber gambar: kutipan harus gambar, pemicu harus gambar, atau gagal baca.
pub(crate) enum Media {
    Bytes(Vec<u8>),
    BukanQuotedGambar,
    BukanGambar,
    TidakAda,
}

pub(crate) fn ambil_media(ctx: &Ctx) -> Media {
    if let Some(q) = &ctx.quoted {
        if !q.kind.is_image() {
            return Media::BukanQuotedGambar;
        }
        return match ctx.download_quoted_media() {
            Ok(b) => Media::Bytes(b),
            Err(_) => Media::TidakAda,
        };
    }
    if ctx.media.is_some() && !ctx.is_media_kind(IncomingKind::Image) {
        return Media::BukanGambar;
    }
    match ctx.download_media() {
        Ok(b) => Media::Bytes(b),
        Err(_) => Media::TidakAda,
    }
}

#[plugin(
    name = "topixel",
    alias = ["pixelate", "pixelart"],
    category = "canvas",
    description = "Ubah foto kamu jadi gambar pixel art yang keren",
    usage = ".topixel [level] (reply/kirim foto)",
    example = ".topixel 30",
    cooldown = 10,
    energi = 2,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn topixel(ctx: Ctx) -> Reply {
    let level = ctx.args.first().cloned().unwrap_or_else(|| "12".into());
    let _ = get_block(&level);

    let buffer = match ambil_media(&ctx) {
        Media::Bytes(b) => b,
        Media::BukanQuotedGambar => {
            return Reply::text(ctx.tr("plugins.topixel.k453dd1a09a").to_string());
        }
        Media::BukanGambar => return Reply::text(help(&ctx.prefix)),
        Media::TidakAda => return Reply::text(ctx.tr("plugins.topixel.kc079198d12").to_string()),
    };
    let _ = buffer;

    // Render pixel art belum tersedia.
    Reply::text(crate::common::error_template(&ctx)).with_reaction("☢")
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{
        IncomingMedia, MediaError, MediaFetch, MediaOrigin, QuotedKind, QuotedMessage,
    };
    use std::sync::Arc;

    const ME: &str = "628111@s.whatsapp.net";

    #[derive(Debug)]
    struct Unduh(Result<Vec<u8>, MediaError>);

    impl MediaFetch for Unduh {
        fn download(&self, _: MediaOrigin) -> Result<Vec<u8>, MediaError> {
            self.0.clone()
        }
    }

    fn ctx_of(text: &str) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "topixel".into(),
            sender: ME.into(),
            chat: ME.into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            ..Ctx::default()
        }
    }

    fn media_gambar() -> Option<IncomingMedia> {
        Some(IncomingMedia {
            kind: IncomingKind::Image,
            mimetype: Some("image/jpeg".into()),
            file_name: None,
            caption: String::new(),
        })
    }

    fn run(ctx: Ctx) -> Reply {
        (oktz_plugin_api::find("topixel").unwrap().handler)(ctx)
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    fn reaksi(r: &Reply) -> Option<String> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji.clone()),
            _ => None,
        }
    }

    #[test]
    fn plugin_metadata_and_aliases() {
        let p = oktz_plugin_api::find("topixel").unwrap();
        assert_eq!(p.meta.name, "topixel");
        assert_eq!(p.meta.alias, ["pixelate", "pixelart"]);
        assert_eq!(p.meta.category, "canvas");
        assert_eq!(
            p.meta.description,
            "Ubah foto kamu jadi gambar pixel art yang keren"
        );
        assert_eq!(p.meta.usage, ".topixel [level] (reply/kirim foto)");
        assert_eq!(p.meta.example, ".topixel 30");
        assert_eq!(p.meta.cooldown, 10);
        assert_eq!(p.meta.energi, 2);
        for k in ["topixel", "pixelate", "pixelart"] {
            assert_eq!(oktz_plugin_api::find(k).unwrap().meta.name, "topixel");
        }
    }

    #[test]
    fn get_block_clamps_levels_and_uses_default_when_invalid() {
        assert_eq!(get_block("30"), 11);
        assert_eq!(get_block("12"), 29);
        assert_eq!(get_block("1"), 40);
        assert_eq!(get_block("100"), 1);
        assert_eq!(get_block("-5"), 40);
        assert_eq!(get_block("2.9"), 38);
    }

    #[test]
    fn get_block_defaults_for_missing_invalid_or_zero_levels() {
        for level in ["", "  ", "abc", "12a", "0", "0.0", "NaN"] {
            assert_eq!(get_block(level), 29, "level {level:?}");
        }
    }

    #[test]
    fn get_block_accepts_decimals_exponents_and_whitespace() {
        assert_eq!(get_block(" 30 "), 11);
        assert_eq!(get_block("+7"), 34);
        assert_eq!(get_block("2.5"), 39);
        assert_eq!(get_block("1e1"), 31);
    }

    #[test]
    fn quoted_bukan_gambar_membalas_peringatan() {
        let mut ctx = ctx_of("");
        ctx.quoted = Some(QuotedMessage {
            id: "q1".into(),
            sender: "628999@s.whatsapp.net".into(),
            chat: ME.into(),
            text: String::new(),
            kind: QuotedKind::Text,
            mimetype: None,
            file_name: None,
            from_me: false,
            timestamp: 0,
        });
        let r = run(ctx);
        assert_eq!(teks(&r), "⚠️ Kak, tolong reply ke pesan gambar ya!");
        assert_eq!(reaksi(&r), None);
    }

    #[test]
    fn pemicu_bukan_gambar_membalas_help() {
        let mut ctx = ctx_of("");
        ctx.media = Some(IncomingMedia {
            kind: IncomingKind::Video,
            mimetype: Some("video/mp4".into()),
            file_name: None,
            caption: String::new(),
        });
        let r = run(ctx);
        assert_eq!(teks(&r), help("."));
        assert_eq!(reaksi(&r), None);
    }

    #[test]
    fn tanpa_media_membalas_gagal_membaca() {
        let r = run(ctx_of(""));
        assert_eq!(teks(&r), "❌ Gagal membaca media gambar, coba lagi!");
        assert_eq!(reaksi(&r), None);
    }

    #[test]
    fn gambar_tersedia_jalan_ke_cabang_catch_dengan_radiasi() {
        let mut ctx = ctx_of("30");
        ctx.media = media_gambar();
        ctx.media_fetch = Arc::new(Unduh(Ok(b"IMG".to_vec())));
        let r = run(ctx);
        assert_eq!(
            teks(&r),
            crate::common::error_template_bawaan(".", "topixel")
        );
        assert_eq!(reaksi(&r), Some("☢".into()));
    }

    #[test]
    fn unduhan_gagal_membalas_gagal_membaca() {
        let mut ctx = ctx_of("");
        ctx.media = media_gambar();
        ctx.media_fetch = Arc::new(Unduh(Err(MediaError {
            message: "gagal".into(),
        })));
        let r = run(ctx);
        assert_eq!(teks(&r), "❌ Gagal membaca media gambar, coba lagi!");
    }

    #[test]
    fn help_menggunakan_prefix_dari_ctx() {
        assert!(help("#").contains("`#topixel [level]`"));
    }
}
