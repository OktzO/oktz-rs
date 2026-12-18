use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};

#[plugin(
    name = "setjadibotlimit",
    category = "owner",
    description = "Atur batas total jadibot aktif",
    usage = ".setjadibotlimit <jumlah>",
    example = ".setjadibotlimit 8",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn setjadibotlimit(ctx: Ctx) -> Reply {
    let Some(limit) = ctx.args.first().and_then(|a| a.parse::<usize>().ok()) else {
        return Reply::text(ctx.tr_fill(
            "plugins.setjadibotlimit.k9119ea713a",
            &[("p0", &ctx.prefix.to_string())],
        ));
    };
    if limit == 0 {
        return Reply::text(ctx.tr("plugins.setjadibotlimit.k4de0b0cda4").to_string());
    }

    if let Err(e) = ctx.jadibot().jadibot_set_limit(limit) {
        return Reply::text(format!("❌ *ɢᴀɢᴀʟ*\n\n> {e}"));
    }
    Reply::text(ctx.tr_fill(
        "plugins.setjadibotlimit.k10474a37b0",
        &[("p0", &format!("{}", limit))],
    ))
    .with_mutation(Mutation::SetSetting {
        key: "jadibotLimits".into(),
        value: serde_json::json!({ "total": limit }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_jadibot::StubJadibot;
    use oktz_plugin_api::Mutation;
    use std::sync::Arc;

    const ME: &str = "628111@s.whatsapp.net";

    fn ctx(arg: &str, jadibot: Arc<dyn oktz_plugin_api::JadibotControl>) -> Ctx {
        Ctx {
            text: arg.into(),
            args: if arg.is_empty() {
                Vec::new()
            } else {
                vec![arg.to_string()]
            },
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "setjadibotlimit".into(),
            is_owner: true,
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
    fn meta_owner_only() {
        let p = oktz_plugin_api::find("setjadibotlimit").unwrap();
        assert_eq!(p.meta.name, "setjadibotlimit");
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.cooldown, 5);
        assert!(p.meta.is_owner);
    }

    #[test]
    fn limit_valid_disimpan_dan_diterapkan() {
        let jadibot = Arc::new(StubJadibot::default());
        let r = setjadibotlimit(ctx("12", jadibot.clone()));

        assert_eq!(*jadibot.limit.lock().unwrap(), 12);
        let value = r.mutations().iter().find_map(|m| match m {
            Mutation::SetSetting { key, value } if key == "jadibotLimits" => Some(value.clone()),
            _ => None,
        });
        assert_eq!(value, Some(serde_json::json!({"total": 12})));
        assert!(teks(&r).contains("12"));
    }

    #[test]
    fn error_dari_api_tidak_disimpan() {
        let r = setjadibotlimit(ctx("12", Arc::new(oktz_plugin_api::JadibotMati)));
        assert!(r.mutations().is_empty());
        assert!(teks(&r).contains("tidak tersedia"));
    }

    #[test]
    fn nol_dan_bukan_angka_ditolak() {
        for arg in ["0", "abc", ""] {
            let jadibot = Arc::new(StubJadibot::default());
            let r = setjadibotlimit(ctx(arg, jadibot.clone()));
            assert_eq!(*jadibot.limit.lock().unwrap(), 0, "arg: {arg}");
            assert!(r.mutations().is_empty(), "arg: {arg}");
        }
        let jadibot = Arc::new(StubJadibot::default());
        assert!(teks(&setjadibotlimit(ctx("0", jadibot.clone()))).contains("lebih dari 0"));
        assert!(teks(&setjadibotlimit(ctx("abc", jadibot))).contains("angka"));
    }
}
