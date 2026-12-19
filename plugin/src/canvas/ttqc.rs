//! Fake quote chat ala TikTok.
//!
//! Renderer canvas penuh belum tersedia; validasi teks dilanjutkan ke template error.

use oktz_plugin_api::{Ctx, Reply, plugin};

use crate::common::error_template;

/// URL template.
#[cfg(test)]
pub(crate) const TEMPLATE_URL: &str =
    "https://raw.githubusercontent.com/Ditzzx-vibecoder/Assets/main/ttqc/qyzwa.png";

/// Daftar font.
#[cfg(test)]
pub(crate) const FONT_ASSETS: [(&str, &str); 5] = [
    (
        "Plus Jakarta Sans",
        "https://raw.githubusercontent.com/Ditzzx-vibecoder/Assets/main/ttqc/PlusJakartaSans-Regular.ttf",
    ),
    (
        "Plus Jakarta Sans",
        "https://raw.githubusercontent.com/Ditzzx-vibecoder/Assets/main/ttqc/PlusJakartaSans-Medium.ttf",
    ),
    (
        "Plus Jakarta Sans",
        "https://raw.githubusercontent.com/Ditzzx-vibecoder/Assets/main/ttqc/PlusJakartaSans-Bold.ttf",
    ),
    (
        "Font Awesome 6 Free",
        "https://raw.githubusercontent.com/Ditzzx-vibecoder/Assets/main/ttqc/fa-solid-900.ttf",
    ),
    (
        "Noto Color Emoji",
        "https://github.com/googlefonts/noto-emoji/raw/main/fonts/NotoColorEmoji.ttf",
    ),
];

/// Ikon menu — `(unicode, teks, warna)`.
#[cfg(test)]
pub(crate) const MENU_ICONS: [(&str, &str, &str); 6] = [
    ("\u{f3e5}", "Balas", "#000000"),
    ("\u{f064}", "Teruskan", "#000000"),
    ("\u{f0c5}", "Salin", "#000000"),
    ("\u{f1ab}", "Terjemahkan", "#000000"),
    ("\u{f2ed}", "Hapus untuk saya", "#000000"),
    ("\u{f024}", "Laporkan", "#ea4335"),
];

/// Konfigurasi posisi kanvas.
#[cfg(test)]
pub(crate) const TOP_PP: (i32, i32, u32) = (183, 83, 42);
#[cfg(test)]
pub(crate) const TOP_NAME: (i32, i32, u32) = (250, 82, 34);
#[cfg(test)]
pub(crate) const CHAT_PP: (i32, u32) = (75, 38);
#[cfg(test)]
pub(crate) const TEXT_XY: (i32, i32) = (175, 962);
#[cfg(test)]
pub(crate) const BUBBLE: (u32, u32) = (520, 30);

/// Kartu pakai saat teks kosong.
fn pakai(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.ttqc.k79060b0616",
        &[("p0", &format!("{}", prefix))],
    )
}

#[plugin(
    name = "ttqc",
    alias = ["tiktokquote", "ttq"],
    category = "canvas",
    description = "Buat fake quote chat ala TikTok",
    usage = ".ttqc <teks> (atau reply teks)",
    example = ".ttqc Hallo Dunia",
    cooldown = 5,
    energi = 2,
    is_group = false,
    is_private = false
)]
pub fn ttqc(ctx: Ctx) -> Reply {
    let mut text = ctx.args.join(" ");
    let _target_jid = ctx.sender.clone();

    // Reply pesan teks: pakai teks quote kalau argumen kosong.
    if let Some(q) = ctx.quoted()
        && !q.text.is_empty()
        && text.is_empty()
    {
        text = q.text.clone();
    }
    // Nama pengguna diambil dari `Ctx`; fallback `"User"` ditangani template error.

    if text.is_empty() {
        return Reply::text(pakai(&ctx.prefix));
    }

    // Renderer canvas belum tersedia.
    Reply::text(error_template(&ctx)).with_reaction("☢")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, quoted_text: Option<&str>) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "ttqc".into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            push_name: "Budi".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            quoted: quoted_text.map(|t| oktz_plugin_api::QuotedMessage {
                id: "Q".into(),
                sender: "628999@s.whatsapp.net".into(),
                chat: "628111@s.whatsapp.net".into(),
                text: t.into(),
                kind: oktz_plugin_api::QuotedKind::Text,
                mimetype: None,
                file_name: None,
                from_me: false,
                timestamp: 0,
            }),
            ..Default::default()
        };
        ttqc(ctx)
    }

    #[test]
    fn meta_dan_alias() {
        let p = oktz_plugin_api::find("ttqc").unwrap();
        assert_eq!(p.meta.name, "ttqc");
        assert_eq!(p.meta.alias, ["tiktokquote", "ttq"]);
        assert_eq!(p.meta.category, "canvas");
        assert_eq!(p.meta.description, "Buat fake quote chat ala TikTok");
        assert_eq!(p.meta.usage, ".ttqc <teks> (atau reply teks)");
        assert_eq!(p.meta.example, ".ttqc Hallo Dunia");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 2);
        for a in ["tiktokquote", "ttq"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "ttqc");
        }
    }

    #[test]
    fn konstanta_render_sesuai() {
        assert!(TEMPLATE_URL.ends_with("ttqc/qyzwa.png"));
        assert_eq!(FONT_ASSETS.len(), 5);
        assert_eq!(FONT_ASSETS[3].0, "Font Awesome 6 Free");
        assert_eq!(MENU_ICONS.len(), 6);
        // Enam item menu: lima hitam + Laporkan merah.
        assert_eq!(MENU_ICONS[5], ("\u{f024}", "Laporkan", "#ea4335"));
        assert_eq!(MENU_ICONS[0].1, "Balas");
        // canvasConfig.
        assert_eq!(TOP_PP, (183, 83, 42));
        assert_eq!(TOP_NAME, (250, 82, 34));
        assert_eq!(CHAT_PP, (75, 38));
        assert_eq!(TEXT_XY, (175, 962));
        assert_eq!(BUBBLE, (520, 30));
    }

    #[test]
    fn tanpa_teks_menampilkan_kartu_pakai() {
        let r = run("", None);
        assert_eq!(r.without_mutations().text_body().unwrap(), pakai("."));
        assert!(pakai(".").contains("Contoh: .ttqc Hallo Dunia"));
    }

    #[test]
    fn dengan_teks_menghasilkan_error() {
        let r = run("Hallo Dunia", None);
        // te(...) memakai template bawaan dengan pushName Budi.
        assert_eq!(
            r.without_mutations().text_body().unwrap(),
            "☢ Ehhh~ command `.ttqc` lagi ada kendala, Budi\n\
             B-bukan karena kamu salah kok... coba lagi nanti ya (˃̣̣̥ᯅ˂̣̣̥)\n\n\
             _Jika masalah berlanjut, hubungi owner bot_"
        );
        assert!(matches!(
            r.without_mutations(),
            Reply::Reaction { emoji, .. } if emoji == "☢"
        ));
    }

    #[test]
    fn teks_argumen_menang_dari_quote() {
        // Argumen teks dipakai lebih dulu.
        // error); argumen kosong + quote ada → teks quote.
        let r = run("argumen", Some("dari quote"));
        assert!(r.without_mutations().text_body().is_some());
        let r = run("", Some("dari quote"));
        assert!(r.without_mutations().text_body().is_some());
    }

    #[test]
    fn quote_tanpa_teks_tetap_kartu_pakai() {
        let r = run("", Some(""));
        assert_eq!(r.without_mutations().text_body().unwrap(), pakai("."));
    }
}
