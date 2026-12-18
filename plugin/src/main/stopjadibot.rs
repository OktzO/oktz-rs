use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "stopjadibot",
    alias = ["berhentijadibot", "stopbot", "unjadibot"],
    category = "main",
    description = "Hentikan sesi jadibot kamu",
    usage = ".stopjadibot",
    example = ".stopjadibot",
    cooldown = 10,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn stopjadibot(ctx: Ctx) -> Reply {
    let nomor = crate::common::id_dari_target(&ctx.sender);
    let scopes = ctx.jadibot().jadibot_scopes(&nomor);
    if scopes.is_empty() {
        return Reply::text(ctx.tr("plugins.stopjadibot.msg_4").to_string());
    }

    let mut berhasil = 0;
    let mut gagal = Vec::new();
    for scope in &scopes {
        match ctx.jadibot().jadibot_stop(scope) {
            Ok(()) => berhasil += 1,
            Err(e) => gagal.push(e),
        }
    }

    if berhasil == 0 {
        return Reply::text(ctx.tr_fill(
            "plugins.stopjadibot.msg_1",
            &[("p0", &gagal.join("; ").to_string())],
        ));
    }
    let mut teks = ctx.tr_fill(
        "plugins.stopjadibot.msg_2",
        &[("p0", &format!("{}", berhasil))],
    );
    if !gagal.is_empty() {
        teks.push_str(&ctx.tr_fill(
            "plugins.stopjadibot.msg_3",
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
    use crate::test_jadibot::StubJadibot;
    use std::sync::Arc;

    const ME: &str = "628111@s.whatsapp.net";

    fn ctx(jadibot: Arc<StubJadibot>) -> Ctx {
        Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "stopjadibot".into(),
            jadibot,
            ..Default::default()
        }
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .expect("harus ada teks")
            .to_string()
    }

    #[test]
    fn meta_tidak_premium_supaya_bisa_dihapus_saat_premium_habis() {
        let p = oktz_plugin_api::find("stopjadibot").unwrap();
        assert_eq!(p.meta.category, "main");
        assert!(!p.meta.is_premium);
        assert!(!p.meta.is_owner);
        assert_eq!(p.meta.alias, ["berhentijadibot", "stopbot", "unjadibot"]);
    }

    #[test]
    fn menghentikan_semua_scope_milik_pengirim() {
        let jadibot = StubJadibot::default();
        jadibot.scopes.lock().unwrap().insert(
            "628111".into(),
            vec![
                "main:jadibot:628111:628111".into(),
                "main:jadibot:628111:628112".into(),
            ],
        );
        let jadibot = Arc::new(jadibot);
        let r = stopjadibot(ctx(Arc::clone(&jadibot)));

        assert_eq!(
            *jadibot.dihentikan.lock().unwrap(),
            ["main:jadibot:628111:628111", "main:jadibot:628111:628112"]
        );
        assert!(teks(&r).contains('2'));
    }

    #[test]
    fn tanpa_sesi_memberi_pesan_jelas() {
        let jadibot = Arc::new(StubJadibot::default());
        let r = stopjadibot(ctx(jadibot));
        assert!(teks(&r).to_lowercase().contains("tidak ada"));
    }
}
