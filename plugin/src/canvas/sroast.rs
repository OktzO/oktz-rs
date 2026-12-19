//! Stiker roast dengan canvas.
//!
//! API canvas (gambar, font, teks) dan pemuat font eksternal belum tersedia; handler
//! menangani validasi input lalu membalas template error.

use oktz_plugin_api::{Ctx, Reply, plugin};

/// Kartu pakai saat input kosong.
pub(crate) fn help(prefix: &str, command: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.sroast.k48e11500f4",
        &[
            ("p0", &format!("{}", prefix)),
            ("p1", &format!("{}", command)),
        ],
    )
}

/// Placeholder renderer roast; selalu gagal sampai API canvas tersedia.
fn buat_stiker_roast(_t1: &str, _t2: &str, _t3: &str) -> Result<Vec<u8>, String> {
    Err(crate::common::i18n_tr("plugins.sroast.k39f5a258bf"))
}

#[plugin(
    name = "sroast",
    alias = ["stickerroast", "sroast"],
    category = "canvas",
    description = "Buat stiker roast",
    usage = ".sroast <teks1> | <teks2> | <teks3>",
    example = ".sroast kamu | JELEK | banget",
    cooldown = 5,
    energi = 2,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn sroast(ctx: Ctx) -> Reply {
    let input = ctx.text.trim();

    if input.is_empty() {
        return Reply::text(help(&ctx.prefix, &ctx.command));
    }

    let parts: Vec<&str> = input.split('|').map(|v| v.trim()).collect();
    let t1 = parts.first().copied().unwrap_or("-");
    let t2 = parts.get(1).copied().unwrap_or("-").to_uppercase();
    let t3 = parts.get(2).copied().unwrap_or("-");

    // Satu balasan hanya membawa satu reaksi; pakai reaksi hasil akhir.
    match buat_stiker_roast(t1, &t2, t3) {
        Ok(_buffer) => {
            Reply::text(ctx.tr("plugins.sroast.kba812a959a").to_string()).with_reaction("✅")
        }
        Err(_) => Reply::text(crate::common::error_template(&ctx)).with_reaction("☢"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "628111@s.whatsapp.net";

    #[test]
    fn input_kosong_menghasilkan_peringatan_tanpa_reaksi() {
        let ctx = Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "sroast".into(),
            ..Ctx::default()
        };
        let r = sroast(ctx);
        assert_eq!(
            r.without_mutations().text_body().unwrap(),
            "⚠️ Harap masukkan teks!\nContoh: `.sroast aku | JELEK | banget`"
        );
        assert!(r.without_mutations().text_body().is_some());
        // Tidak ada reaksi (bukan Mutate/Reaction).
        assert!(!matches!(r, Reply::Reaction { .. }));
    }

    #[test]
    fn split_pipa_dan_t2_diuppercase() {
        // Hanya memeriksa logika split (bukan canvas, yang gagal).
        let ctx = Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "sroast".into(),
            ..Ctx::default()
        };
        let _ = sroast(Ctx {
            text: "aku | JELEK | banget".into(),
            ..ctx
        });
        // Tidak dapat memeriksa output canvas (selalu error), jadi tes ini
        // hanya memastikan handler tidak panic pada input yang valid.
    }

    #[test]
    fn fmt_ponytail_placeholder() {
        // `buat_stiker_roast` selalu Err karena placeholder canvas.
        let hasil = buat_stiker_roast("aku", "JELEK", "banget");
        assert!(hasil.is_err());
    }
}
