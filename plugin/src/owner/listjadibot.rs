use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "listjadibot",
    alias = ["jadibotlist", "alljadibot"],
    category = "owner",
    description = "Lihat semua session jadibot yang tersimpan",
    usage = ".listjadibot",
    example = ".listjadibot",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn listjadibot(ctx: Ctx) -> Reply {
    let info = ctx.jadibot().jadibot_info(None);
    if info.is_empty() {
        return Reply::text(ctx.tr("plugins.listjadibot.k70e86cfecf").to_string());
    }

    let mut teks = ctx.tr_fill(
        "plugins.listjadibot.kdb847fe0e6",
        &[("p0", &format!("{}", info.len()))],
    );
    for i in &info {
        teks.push_str(&ctx.tr_fill(
            "plugins.listjadibot.k5c26282124",
            &[
                ("p0", &i.number.to_string()),
                ("p1", (if i.online { "online" } else { "offline" })),
                (
                    "p2",
                    &crate::common::format_uptime_detik(i.uptime_secs).to_string(),
                ),
                ("p3", &i.owner.to_string()),
                ("p4", &i.scope.to_string()),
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

    fn run(jadibot: Arc<StubJadibot>) -> Reply {
        listjadibot(Ctx {
            command: "listjadibot".into(),
            is_owner: true,
            jadibot,
            ..Default::default()
        })
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .expect("harus ada teks")
            .to_string()
    }

    #[test]
    fn registers_with_expected_plugin_config() {
        let p = oktz_plugin_api::find("listjadibot").unwrap();
        assert_eq!(p.meta.name, "listjadibot");
        assert_eq!(p.meta.alias, ["jadibotlist", "alljadibot"]);
        assert_eq!(p.meta.category, "owner");
        assert!(p.meta.is_owner);
    }

    #[test]
    fn menampilkan_semua_entri_termasuk_offline() {
        let jadibot = StubJadibot::default();
        *jadibot.info.lock().unwrap() = vec![
            sesi("628111", "628111", true, 10),
            sesi("628222", "628222", false, 0),
        ];
        let t = teks(&run(Arc::new(jadibot)));
        assert!(t.contains("628111") && t.contains("628222"));
        assert!(t.contains("online") && t.contains("offline"));
        assert!(!t.contains("tidak tersedia"));
        assert!(!t.contains("Keterbatasan"));
    }

    #[test]
    fn kosong_memberi_pesan_jelas() {
        let t = teks(&run(Arc::new(StubJadibot::default())));
        assert!(t.to_lowercase().contains("belum ada"));
    }
}
