//! Static brat variants.

use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};

fn run(ctx: Ctx, tema: oktz_plugin_api::BratTema, judul: &str, contoh: &str) -> Reply {
    if ctx.text.is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.bratgreen.k36dfd4db64",
            &[
                ("p0", judul),
                ("p1", &ctx.prefix.to_string()),
                ("p2", contoh),
            ],
        ));
    }
    let (parsed, blur) = super::brat::parse_brat_args(&ctx.text);
    let png = oktz_plugin_api::render_brat(&parsed, tema, blur).unwrap_or_default();
    let cfg = ctx.config();
    let (pn, au) = (
        if cfg.sticker.packname.is_empty() {
            "Sticker".to_string()
        } else {
            cfg.sticker.packname.clone()
        },
        if cfg.sticker.author.is_empty() {
            "Bot".to_string()
        } else {
            cfg.sticker.author.clone()
        },
    );
    let webp = oktz_plugin_api::gambar_ke_stiker_webp(&png, &[]).unwrap_or(png.clone());
    let bytes =
        oktz_plugin_api::tempel_metadata_stiker(&webp, &pn, &au, &oktz_plugin_api::EXIF_EMOJIS)
            .unwrap_or(webp);
    Reply::sticker_opsi(
        MediaSource::bytes(bytes).with_mimetype("image/webp"),
        oktz_plugin_api::StickerOpsi::gambar()
            .with_packname(pn)
            .with_author(au),
    )
    .with_reaction("✅")
}

#[plugin(
    name = "bratgreen",
    alias = ["brat2"],
    category = "sticker",
    description = "Variant brat warna hijau",
    usage = ".bratgreen <text>",
    example = ".bratgreen Hai",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false
)]
pub fn bratgreen(ctx: Ctx) -> Reply {
    run(
        ctx,
        oktz_plugin_api::BratTema::Hijau,
        "BRAT GREEN",
        "bratgreen",
    )
}

#[plugin(
    name = "bratanime",
    alias = ["animebrat"],
    category = "sticker",
    description = "Variant brat anime",
    usage = ".bratanime <text>",
    example = ".bratanime Hai",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false
)]
pub fn bratanime(ctx: Ctx) -> Reply {
    run(
        ctx,
        oktz_plugin_api::BratTema::Anime,
        "ʙʀᴀᴛ ᴀɴɪᴍᴇ sᴛɪᴄᴋᴇʀ",
        "animebrat",
    )
}

#[plugin(
    name = "bratcewek",
    alias = ["cewekbrat", "bratperempuan", "bratgirl"],
    category = "sticker",
    description = "Variant brat cewek",
    usage = ".bratcewek <text>",
    example = ".bratcewek Hai",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false
)]
pub fn bratcewek(ctx: Ctx) -> Reply {
    run(
        ctx,
        oktz_plugin_api::BratTema::Cewek,
        "ʙʀᴀᴛ cᴇᴡᴇᴋ sᴛɪᴄᴋᴇʀ",
        "bratcewek",
    )
}
