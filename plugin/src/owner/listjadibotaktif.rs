use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "listjadibotaktif",
    alias = ["jadibotaktif", "activejadibots"],
    category = "owner",
    description = "Lihat jadibot yang sedang aktif dengan detail",
    usage = ".listjadibotaktif",
    example = ".listjadibotaktif",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn listjadibotaktif(ctx: Ctx) -> Reply {
    let info: Vec<_> = ctx
        .jadibot()
        .jadibot_info(None)
        .into_iter()
        .filter(|i| i.online)
        .collect();
    if info.is_empty() {
        return Reply::text(ctx.tr("plugins.listjadibotaktif.k2ede9cd012").to_string());
    }

    let mut teks = ctx.tr_fill(
        "plugins.listjadibotaktif.k9cec3b3445",
        &[("p0", &format!("{}", info.len()))],
    );
    for i in &info {
        teks.push_str(&ctx.tr_fill(
            "plugins.listjadibotaktif.k42e65fd62e",
            &[
                ("p0", &i.number.to_string()),
                (
                    "p1",
                    &crate::common::format_uptime_detik(i.uptime_secs).to_string(),
                ),
                ("p2", &i.owner.to_string()),
                ("p3", &i.scope.to_string()),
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
        listjadibotaktif(Ctx {
            command: "listjadibotaktif".into(),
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
        let p = oktz_plugin_api::find("listjadibotaktif").unwrap();
        assert_eq!(p.meta.name, "listjadibotaktif");
        assert_eq!(p.meta.alias, ["jadibotaktif", "activejadibots"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.cooldown, 5);
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn hanya_menampilkan_yang_online_dengan_uptime() {
        let jadibot = StubJadibot::default();
        *jadibot.info.lock().unwrap() = vec![
            sesi("628111", "628111", true, 3661),
            sesi("628222", "628222", false, 0),
        ];
        let t = teks(&run(Arc::new(jadibot)));
        assert!(t.contains("628111"));
        assert!(!t.contains("628222"));
        assert!(t.contains("1h 1m"));
    }

    #[test]
    fn kosong_memberi_pesan_jelas() {
        let t = teks(&run(Arc::new(StubJadibot::default())));
        assert!(t.to_lowercase().contains("tidak ada"));
    }
}
