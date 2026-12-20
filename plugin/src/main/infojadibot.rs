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
    let jadibot_ctx = crate::common::is_jadibot_ctx(&ctx);
    let controller = jadibot_ctx && crate::common::is_bot_controller_ctx(&ctx);
    if !ctx.is_owner && !ctx.is_premium && !controller {
        return Reply::text(PREMIUM_ONLY);
    }

    let entri = crate::common::jadibot_terlihat(&ctx);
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
    if jadibot_ctx {
        let bot = crate::common::id_dari_target(&ctx.bot_number);
        let bot = if bot.is_empty() {
            crate::common::id_dari_target(&ctx.sender)
        } else {
            bot
        };
        let owner = crate::common::jadibot_owner_ctx(&ctx).unwrap_or_default();
        let bot_display = if bot.is_empty() { "-".to_string() } else { bot };
        let owner_display = if owner.is_empty() {
            "-".to_string()
        } else {
            owner
        };
        teks.push_str(&ctx.tr_fill(
            "plugins.infojadibot.current",
            &[("p0", &bot_display), ("p1", &owner_display)],
        ));
    }
    teks.push_str("╰┈┈⬡\n\n");

    let mut pemilik: Vec<String> = Vec::new();
    for i in &entri {
        let owner = crate::common::id_dari_target(&i.owner);
        let owner = if owner.is_empty() {
            i.owner.clone()
        } else {
            owner
        };
        if !pemilik.contains(&owner) {
            pemilik.push(owner);
        }
    }
    pemilik.sort();

    teks.push_str(&format!(
        "╭┈┈⬡「 {} 」\n",
        ctx.tr("plugins.infojadibot.header_owner")
    ));
    for owner in &pemilik {
        let jumlah = entri
            .iter()
            .filter(|i| {
                let o = crate::common::id_dari_target(&i.owner);
                (if o.is_empty() { i.owner.clone() } else { o }) == *owner
            })
            .count();
        teks.push_str(&ctx.tr_fill(
            "plugins.infojadibot.owner_row",
            &[("p0", owner), ("p1", &jumlah.to_string())],
        ));
    }
    teks.push_str("╰┈┈⬡\n\n");

    teks.push_str(&format!(
        "╭┈┈⬡「 {} 」\n",
        ctx.tr("plugins.infojadibot.header_bot")
    ));
    for i in &entri {
        let owner = crate::common::id_dari_target(&i.owner);
        let owner = if owner.is_empty() {
            i.owner.clone()
        } else {
            owner
        };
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
                ("p4", &owner),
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
        assert!(t.contains("PEMILIK"));
        assert!(t.contains("NOMOR JADIBOT"));
    }

    #[test]
    fn owner_melihat_semua_dan_total_limit() {
        let r = infojadibot(ctx(true, false, stub()));
        let t = teks(&r);
        assert!(t.contains("628222"));
        assert!(t.contains("3/8"), "teks: {t}");
        assert!(t.contains("PEMILIK"));
        assert!(t.contains("NOMOR JADIBOT"));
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

    #[test]
    fn nomor_jadibot_bisa_melihat_info_sesinya_sendiri() {
        let c = Ctx {
            sender: "628112@s.whatsapp.net".into(),
            chat: "628112@s.whatsapp.net".into(),
            bot_number: "628112@s.whatsapp.net".into(),
            prefix: ".".into(),
            command: "infojadibot".into(),
            jadibot: stub(),
            ..Default::default()
        };
        let r = infojadibot(c);
        let t = teks(&r);
        assert!(!t.contains("ᴘʀᴇᴍɪᴜᴍ ᴏɴʟʏ"), "{t}");
        assert!(t.contains("628111"));
        assert!(t.contains("628112"));
        assert!(!t.contains("628222"), "{t}");
    }

    #[test]
    fn pemilik_jadibot_melihat_kategori_terpisah() {
        let c = Ctx {
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            is_premium: true,
            prefix: ".".into(),
            command: "infojadibot".into(),
            jadibot: stub(),
            ..Default::default()
        };
        let t = teks(&infojadibot(c));
        let pemilik = t.find("PEMILIK").unwrap();
        let nomor = t.find("NOMOR JADIBOT").unwrap();
        assert!(pemilik < nomor, "{t}");
    }
}
