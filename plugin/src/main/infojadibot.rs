use oktz_plugin_api::{Ctx, Reply, plugin};

const PREMIUM_ONLY: &str = "💎 *ᴘʀᴇᴍɪᴜᴍ ᴏɴʟʏ!*\n\n> `.infojadibot` hanya untuk pengguna premium.";

#[plugin(
    name = "infojadibot",
    category = "main",
    description = "Lihat status jadibot kamu",
    usage = ".infojadibot",
    example = ".infojadibot",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn infojadibot(ctx: Ctx) -> Reply {
    if !ctx.is_owner && !ctx.is_premium {
        return Reply::text(PREMIUM_ONLY);
    }
    let nomor = crate::common::id_dari_target(&ctx.sender);
    let entri = ctx
        .jadibot()
        .jadibot_info(if ctx.is_owner { None } else { Some(&nomor) });

    if entri.is_empty() {
        return Reply::text(if ctx.is_owner {
            "ℹ️ Belum ada jadibot yang tersimpan."
        } else {
            "ℹ️ Belum ada jadibot. Mulai dengan `.jadibot`."
        });
    }

    let mut teks = String::from("╭┈┈⬡「 🤖 *ɪɴꜰᴏ ᴊᴀᴅɪʙᴏᴛ* 」\n");
    if ctx.is_owner {
        teks.push_str(&format!(
            "┃ Total  : *{}/{}*\n",
            entri.len(),
            ctx.jadibot().jadibot_limit()
        ));
    }
    teks.push_str(&format!("┃ Sesi   : *{}*\n", entri.len()));
    for i in &entri {
        teks.push_str(&ctx.tr_fill(
            "plugins.infojadibot.msg_1",
            &[
                ("p0", &i.number.to_string()),
                ("p1", (if i.online { "🟢" } else { "🔴" })),
                ("p2", (if i.online { "online" } else { "offline" })),
                (
                    "p3",
                    &crate::common::format_uptime_detik(i.uptime_secs).to_string(),
                ),
                ("p4", &i.scope.to_string()),
            ],
        ));
    }
    teks.push_str("╰┈┈⬡");
    Reply::text(teks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_jadibot::{StubJadibot, sesi};
    use std::sync::Arc;

    const ME: &str = "628111@s.whatsapp.net";

    fn ctx(is_owner: bool, is_premium: bool, jadibot: Arc<StubJadibot>) -> Ctx {
        Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "infojadibot".into(),
            is_owner,
            is_premium,
            jadibot,
            ..Default::default()
        }
    }

    fn stub() -> Arc<StubJadibot> {
        let j = StubJadibot::default();
        *j.info.lock().unwrap() = vec![
            sesi("628111", "628111", true, 3661),
            sesi("628111", "628112", false, 61),
            sesi("628222", "628222", false, 5),
        ];
        *j.limit.lock().unwrap() = 8;
        Arc::new(j)
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .expect("harus ada teks")
            .to_string()
    }

    #[test]
    fn premium_hanya_melihat_sesi_miliknya() {
        let r = infojadibot(ctx(false, true, stub()));
        let t = teks(&r);
        assert!(t.contains("628111"));
        assert!(t.contains("628112"));
        assert!(!t.contains("628222"));
        assert!(t.contains("online"));
        assert!(t.contains("offline"));
        assert!(t.contains("1h 1m"));
    }

    #[test]
    fn owner_melihat_semua_dan_total_limit() {
        let r = infojadibot(ctx(true, false, stub()));
        let t = teks(&r);
        assert!(t.contains("628222"));
        assert!(t.contains("3/8"), "teks: {t}");
    }

    #[test]
    fn non_premium_ditolak() {
        let r = infojadibot(ctx(false, false, stub()));
        assert!(teks(&r).contains("ᴘʀᴇᴍɪᴜᴍ"));
    }

    #[test]
    fn kosong_memberi_pesan_jelas() {
        let r = infojadibot(ctx(false, true, Arc::new(StubJadibot::default())));
        assert!(teks(&r).to_lowercase().contains("belum ada jadibot"));
    }
}
