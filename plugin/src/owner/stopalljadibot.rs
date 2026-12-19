use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "stopalljadibot",
    alias = ["stopsemuajadibot", "killalljadibots"],
    category = "owner",
    description = "Hentikan semua jadibot yang aktif",
    usage = ".stopalljadibot",
    example = ".stopalljadibot",
    cooldown = 10,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn stopalljadibot(ctx: Ctx) -> Reply {
    let info = ctx.jadibot().jadibot_info(None);
    if info.is_empty() {
        return Reply::text(ctx.tr("plugins.stopalljadibot.k1414a05fba").to_string());
    }

    let mut berhasil = 0;
    let mut gagal = Vec::new();
    for i in &info {
        match ctx.jadibot().jadibot_stop(&i.scope) {
            Ok(()) => berhasil += 1,
            Err(e) => gagal.push(e),
        }
    }

    let mut teks = ctx.tr_fill(
        "plugins.stopalljadibot.kee67017811",
        &[("p0", &format!("{}", berhasil))],
    );
    if !gagal.is_empty() {
        teks.push_str(&ctx.tr_fill(
            "plugins.stopalljadibot.k57ff21e819",
            &[
                ("p0", &format!("{}", gagal.len())),
                ("p1", &gagal.join("; ").to_string()),
            ],
        ));
    }
    Reply::text(teks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_jadibot::{StubJadibot, sesi};
    use std::sync::Arc;

    fn ctx(jadibot: Arc<StubJadibot>) -> Ctx {
        Ctx {
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            prefix: ".".into(),
            command: "stopalljadibot".into(),
            is_owner: true,
            jadibot,
            ..Ctx::default()
        }
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .expect("harus ada teks")
            .to_string()
    }

    #[test]
    fn meta_sesuai_yang_diharapkan() {
        let p = oktz_plugin_api::find("stopalljadibot").unwrap();
        assert_eq!(p.meta.name, "stopalljadibot");
        assert_eq!(p.meta.alias, ["stopsemuajadibot", "killalljadibots"]);
        assert_eq!(p.meta.category, "owner");
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn menghentikan_semua_sesi_dari_info() {
        let jadibot = StubJadibot::default();
        *jadibot.info.lock().unwrap() = vec![
            sesi("628111", "628111", true, 5),
            sesi("628222", "628222", false, 0),
        ];
        let jadibot = Arc::new(jadibot);
        let r = stopalljadibot(ctx(Arc::clone(&jadibot)));

        assert_eq!(
            *jadibot.dihentikan.lock().unwrap(),
            ["main:jadibot:628111:628111", "main:jadibot:628222:628222"]
        );
        assert!(teks(&r).contains('2'));
    }

    #[test]
    fn kosong_memberi_pesan_jelas() {
        let r = stopalljadibot(ctx(Arc::new(StubJadibot::default())));
        assert!(teks(&r).to_lowercase().contains("tidak ada"));
    }
}
