use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "bataljadibot",
    category = "main",
    description = "Batalkan pairing jadibot yang masih menunggu",
    usage = ".bataljadibot <nomor>",
    example = ".bataljadibot 628xxx",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn bataljadibot(ctx: Ctx) -> Reply {
    let owner = crate::common::id_dari_target(&ctx.sender);
    let Some(target) = ctx.args.first() else {
        return Reply::text(ctx.tr("plugins.bataljadibot.example").to_string());
    };
    let number = crate::common::id_dari_target(target);
    if number.is_empty() {
        return Reply::text(ctx.tr("plugins.bataljadibot.invalid").to_string());
    }
    match ctx.jadibot().jadibot_cancel(&owner, &number) {
        Ok(true) => {
            Reply::text(ctx.tr_fill("plugins.bataljadibot.cancelled", &[("number", &number)]))
        }
        Ok(false) => Reply::text(ctx.tr_fill("plugins.bataljadibot.none", &[("number", &number)])),
        Err(e) => {
            tracing::warn!(error = %e, "gagal membatalkan pairing jadibot");
            Reply::text(ctx.tr("plugins.bataljadibot.failed").to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_jadibot::StubJadibot;
    use oktz_plugin_api::{Ctx, Reply};
    use std::sync::Arc;

    const ME: &str = "628111@s.whatsapp.net";

    fn ctx(args: &[&str], jadibot: Arc<StubJadibot>) -> Ctx {
        Ctx {
            text: args.join(" "),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "bataljadibot".into(),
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
    fn membatalkan_pairing_nomor_target() {
        let api = Arc::new(StubJadibot::default());
        let r = bataljadibot(ctx(&["6282"], Arc::clone(&api)));
        assert_eq!(
            *api.dibatalkan.lock().unwrap(),
            [("628111".into(), "6282".into())]
        );
        assert!(teks(&r).contains("dibatalkan"));
    }

    #[test]
    fn batal_tanpa_pairing_memberi_pesan_jelas() {
        let api = Arc::new(StubJadibot::default());
        *api.hasil_cancel.lock().unwrap() = Ok(false);
        let r = bataljadibot(ctx(&["6282"], api));
        assert!(teks(&r).contains("Tidak ada pairing"));
    }

    #[test]
    fn batal_tanpa_argumen_memberi_contoh() {
        let api = Arc::new(StubJadibot::default());
        let r = bataljadibot(ctx(&[], api));
        assert!(teks(&r).contains("Contoh"));
    }

    #[test]
    fn english_output_uses_english_catalog() {
        let mut c = ctx(&["6282"], Arc::new(StubJadibot::default()));
        c.group_data = serde_json::json!({"lang": "en"});
        let r = bataljadibot(c);
        assert!(teks(&r).contains("cancelled"), "{}", teks(&r));
    }

    #[test]
    fn batal_error_generik_tanpa_detail_internal() {
        let api = Arc::new(StubJadibot::default());
        *api.hasil_cancel.lock().unwrap() = Err("rahasia internal".into());
        let r = bataljadibot(ctx(&["6282"], api));
        let isi = teks(&r);
        assert!(isi.contains("Gagal membatalkan"), "teks: {isi}");
        assert!(!isi.contains("rahasia internal"), "teks: {isi}");
    }
}
