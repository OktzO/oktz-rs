//! Toggle `publicGroups`/`selfGroups`.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};

use crate::group::selfthisgc::{can_control_group, public_groups, self_groups};

pub(crate) fn is_public_group(ctx: &Ctx) -> bool {
    public_groups(ctx).iter().any(|g| g == &ctx.chat)
}

pub(crate) fn already_public(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.publicthisgc.k1c309138e2",
        &[("p0", &format!("{}", prefix))],
    )
}

pub(crate) fn applied(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.publicthisgc.k853d899543",
        &[("p0", &format!("{}", prefix))],
    )
}

/// Daftar `publicGroups` dengan `chat` ditambahkan kalau belum ada.
pub(crate) fn public_groups_after(ctx: &Ctx) -> Vec<serde_json::Value> {
    let mut list: Vec<serde_json::Value> = public_groups(ctx)
        .into_iter()
        .map(serde_json::Value::String)
        .collect();
    if !list.iter().any(|v| v.as_str() == Some(ctx.chat.as_str())) {
        list.push(serde_json::Value::String(ctx.chat.clone()));
    }
    list
}

/// Daftar `selfGroups` dengan `chat` dibuang — SELALU, bahkan kalau grup ini
/// kosong, dan hasilnya tetap ditulis).
pub(crate) fn self_groups_after(ctx: &Ctx) -> Vec<serde_json::Value> {
    self_groups(ctx)
        .into_iter()
        .filter(|g| g != &ctx.chat)
        .map(serde_json::Value::String)
        .collect()
}

#[plugin(
    name = "publicthisgc",
    alias = ["publicgc", "publicgroup", "publicthisgroup"],
    category = "group",
    description = "Aktifkan mode public hanya di grup ini",
    usage = ".publicthisgc",
    example = ".publicthisgc",
    cooldown = 3,
    energi = 0,
    is_group = true,
    is_private = false,
    is_owner = false
)]
pub fn publicthisgc(ctx: Ctx) -> Reply {
    if !can_control_group(&ctx) {
        return Reply::text(crate::owner::public::DENIED);
    }
    let is_self = self_groups(&ctx).iter().any(|g| g == &ctx.chat);
    // `isPublicGroup && !isSelfGroup` — dua-duanya harus benar.
    if is_public_group(&ctx) && !is_self {
        return Reply::text(already_public(&ctx.prefix));
    }

    let (self_key, self_value, public_key, public_value) = if crate::common::is_jadibot_ctx(&ctx) {
        let key = oktz_wa::pipeline::kunci_bot(&ctx.bot_number);
        (
            "botSelfGroups",
            crate::common::peta_bot_list_after(
                ctx.setting("botSelfGroups"),
                &key,
                self_groups_after(&ctx),
            ),
            "botPublicGroups",
            crate::common::peta_bot_list_after(
                ctx.setting("botPublicGroups"),
                &key,
                public_groups_after(&ctx),
            ),
        )
    } else {
        (
            "selfGroups",
            serde_json::Value::Array(self_groups_after(&ctx)),
            "publicGroups",
            serde_json::Value::Array(public_groups_after(&ctx)),
        )
    };
    Reply::text(applied(&ctx.prefix))
        .with_reaction("🌐")
        .with_mutation(Mutation::SetSetting {
            key: self_key.into(),
            value: self_value,
        })
        .with_mutation(Mutation::SetSetting {
            key: public_key.into(),
            value: public_value,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn run(settings: Value) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "publicthisgc".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "120363@g.us".into(),
            is_group: true,
            is_owner: true,
            settings,
            ..Default::default()
        };
        (oktz_plugin_api::find("publicthisgc").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn setting_of(r: &Reply, key: &str) -> Value {
        assert_eq!(r.mutations().len(), 2);
        r.mutations()
            .iter()
            .find_map(|m| match m {
                Mutation::SetSetting { key: k, value } if k == key => Some(value.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("key {key} tidak ditulis"))
    }

    fn list_of(v: &Value) -> Vec<String> {
        v.as_array()
            .expect("harus array")
            .iter()
            .map(|x| x.as_str().expect("harus string").to_string())
            .collect()
    }

    #[test]
    fn registers_plugin_metadata() {
        let p = oktz_plugin_api::find("publicthisgc").unwrap();
        assert_eq!(p.meta.name, "publicthisgc");
        assert_eq!(p.meta.alias, ["publicgc", "publicgroup", "publicthisgroup"]);
        assert_eq!(p.meta.category, "group");
        assert_eq!(p.meta.description, "Aktifkan mode public hanya di grup ini");
        assert_eq!(p.meta.usage, ".publicthisgc");
        assert_eq!(p.meta.example, ".publicthisgc");
        assert_eq!(p.meta.cooldown, 3);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["publicgc", "publicgroup", "publicthisgroup"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "publicthisgc");
        }
    }

    #[test]
    fn an_already_public_and_not_self_group_is_left_alone() {
        let r = run(serde_json::json!({"publicGroups": ["120363@g.us"]}));
        assert!(text_of(&r).starts_with("ℹ️ *ɢʀᴜᴘ ɪɴɪ sᴜᴅᴀʜ ᴍᴏᴅᴇ ᴘᴜʙʟɪᴄ*"));
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn a_group_that_is_both_public_and_self_is_still_switched() {
        // `isPublicGroup && !isSelfGroup` — kalau dua-duanya ada, plugin
        // lanjut supaya selfGroups dibersihkan.
        let r = run(serde_json::json!({
            "publicGroups": ["120363@g.us"],
            "selfGroups": ["120363@g.us", "a@g.us"],
        }));
        assert!(
            !text_of(&r).starts_with("ℹ️"),
            "harus lanjut, bukan berhenti"
        );
        assert_eq!(list_of(&setting_of(&r, "selfGroups")), ["a@g.us"]);
        assert_eq!(list_of(&setting_of(&r, "publicGroups")), ["120363@g.us"]);
    }

    #[test]
    fn the_chat_is_added_to_public_groups_when_absent() {
        let r = run(serde_json::json!({"publicGroups": ["x@g.us"]}));
        assert_eq!(
            list_of(&setting_of(&r, "publicGroups")),
            ["x@g.us", "120363@g.us"]
        );
    }

    #[test]
    fn the_chat_is_removed_from_self_groups_at_the_same_time() {
        let r = run(serde_json::json!({"selfGroups": ["120363@g.us", "a@g.us"]}));
        assert_eq!(list_of(&setting_of(&r, "selfGroups")), ["a@g.us"]);
    }

    #[test]
    fn both_settings_are_always_written_together() {
        for s in [
            serde_json::json!({}),
            serde_json::json!({"publicGroups": []}),
            serde_json::json!({"selfGroups": []}),
        ] {
            assert_eq!(run(s.clone()).mutations().len(), 2, "input {s}");
        }
    }

    #[test]
    fn an_absent_setting_becomes_an_empty_list() {
        let r = run(serde_json::json!({}));
        assert_eq!(list_of(&setting_of(&r, "publicGroups")), ["120363@g.us"]);
        assert!(list_of(&setting_of(&r, "selfGroups")).is_empty());
    }

    #[test]
    fn a_non_array_setting_reads_as_an_empty_list() {
        let r = run(serde_json::json!({"publicGroups": "x", "selfGroups": 7}));
        assert_eq!(list_of(&setting_of(&r, "publicGroups")), ["120363@g.us"]);
        assert!(list_of(&setting_of(&r, "selfGroups")).is_empty());
    }

    #[test]
    fn the_change_reacts_with_a_globe() {
        match run(serde_json::json!({})).without_mutations() {
            Reply::Reaction { emoji, .. } => assert_eq!(emoji, "🌐"),
            other => panic!("harus Reaction, dapat {other:?}"),
        }
    }

    #[test]
    fn jadibot_menulis_pengaturan_grup_per_bot_tanpa_menimpa_bot_lain() {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "publicthisgc".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "120363@g.us".into(),
            is_group: true,
            is_jadibot: true,
            jadibot_owner: "628111".into(),
            is_bot_controller: true,
            bot_number: "628222@s.whatsapp.net".into(),
            settings: serde_json::json!({
                "botSelfGroups": {"628222": ["120363@g.us"], "628999": ["x@g.us"]},
                "botPublicGroups": {"628999": ["y@g.us"]}
            }),
            ..Default::default()
        };
        let r = (oktz_plugin_api::find("publicthisgc").unwrap().handler)(ctx);
        assert!(!text_of(&r).starts_with("🚫"));
        let self_map = setting_of(&r, "botSelfGroups");
        assert_eq!(list_of(&self_map["628999"]), ["x@g.us"]);
        assert!(list_of(&self_map["628222"]).is_empty());
        let public_map = setting_of(&r, "botPublicGroups");
        assert_eq!(list_of(&public_map["628999"]), ["y@g.us"]);
        assert_eq!(list_of(&public_map["628222"]), ["120363@g.us"]);
    }

    #[test]
    fn jadibot_bukan_controller_tidak_bisa_publicthisgc() {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "publicthisgc".into(),
            sender: "628333@s.whatsapp.net".into(),
            chat: "120363@g.us".into(),
            is_group: true,
            is_jadibot: true,
            jadibot_owner: "628111".into(),
            is_bot_controller: false,
            bot_number: "628222@s.whatsapp.net".into(),
            settings: serde_json::json!({}),
            ..Default::default()
        };
        let r = (oktz_plugin_api::find("publicthisgc").unwrap().handler)(ctx);
        assert_eq!(text_of(&r), crate::owner::public::DENIED);
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn the_reply_names_the_counterpart_command() {
        let r = run(serde_json::json!({}));
        let t = text_of(&r);
        assert!(t.contains("selfthisgc"), "{t}");
        assert!(already_public("~").contains("~selfthisgc"));
    }
}
