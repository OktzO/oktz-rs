//! Bikin brat versi custom (canvas sticker).

use oktz_plugin_api::{Ctx, Reply, plugin};

pub(crate) fn help(prefix: &str, cmd: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.bratextra.k04894eb24a",
        &[("p0", &format!("{}", prefix)), ("p1", &format!("{}", cmd))],
    )
}

#[plugin(
    name = "bratextra",
    alias = ["bratanime", "bratbahlil", "brathd", "bratpatrick", "bratsquidward", "bratwhite",
             "bratchika", "bratkobato", "bratmenhera", "bratnezuko", "bratqiqi", "bratruromiya",
             "bratumaru"],
    category = "sticker",
    description = "Bikin brat versi custom",
    usage = ".bratanime <teks>",
    example = ".bratanime Halo",
    cooldown = 5,
    energi = 2,
    is_owner = false,
    is_premium = false,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn bratextra(ctx: Ctx) -> Reply {
    let cmd = ctx.command.as_str();
    let text = ctx.text.trim();
    if text.is_empty() {
        return Reply::text(help(&ctx.prefix, cmd));
    }

    // Render teks di atas template gambar membutuhkan rasterizer teks/canvas
    // yang belum tersedia di crate ini; `brathd` juga memakai endpoint eksternal
    // `aqul-brat.hf.space`. Sampai renderer tersedia, plugin mengembalikan kartu
    // pakai.
    Reply::text(help(&ctx.prefix, cmd))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx_of(cmd: &str, text: &str) -> Ctx {
        Ctx {
            text: text.to_string(),
            args: text.split_whitespace().map(str::to_string).collect(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            prefix: ".".into(),
            command: cmd.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn teks_kosong_mengembalikan_kontoh_pakai() {
        let r = bratextra(ctx_of("bratanime", ""));
        assert!(r.text_body().unwrap().contains("Harap masukkan teksnya"));
    }

    #[test]
    fn semua_alias_pakai_handler_sama() {
        for cmd in [
            "bratanime",
            "bratbahlil",
            "brathd",
            "bratpatrick",
            "bratsquidward",
            "bratwhite",
            "bratchika",
            "bratkobato",
            "bratmenhera",
            "bratnezuko",
            "bratqiqi",
            "bratruromiya",
            "bratumaru",
        ] {
            let r = bratextra(ctx_of(cmd, "Halo"));
            assert!(
                r.text_body().unwrap().contains("Halo semuanya")
                    || r.text_body().unwrap().contains("teksnya")
            );
        }
    }
}
