//! Toggle global notifikasi potong limit.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::Value;

pub(crate) const SETTING_KEY: &str = "notiflimit";
pub(crate) const ON_LABEL: &str = "AKTIF ✅";
pub(crate) const OFF_LABEL: &str = "MATI ❌";

pub(crate) fn toggled(ctx: &Ctx) -> Value {
    let current = ctx
        .setting(SETTING_KEY)
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Value::Bool(!current)
}

pub(crate) fn text(value: &Value) -> String {
    let label = if value.as_bool().unwrap_or(false) {
        ON_LABEL
    } else {
        OFF_LABEL
    };
    crate::common::i18n_tr_fill(
        "plugins.notiflimit.kaba697c262",
        &[("p0", &format!("{}", label))],
    )
}

#[plugin(
    name = "notiflimit",
    alias = ["notifenergi"],
    category = "owner",
    description = "Mengaktifkan atau mematikan notifikasi potong limit secara global.",
    usage = ".notiflimit",
    example = ".notiflimit",
    cooldown = 0,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn notiflimit(ctx: Ctx) -> Reply {
    let next = toggled(&ctx);
    Reply::text(text(&next)).with_mutation(Mutation::SetSetting {
        key: SETTING_KEY.into(),
        value: next.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn run(settings: Value) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "notiflimit".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            settings,
            ..Default::default()
        };
        (oktz_plugin_api::find("notiflimit").unwrap().handler)(ctx)
    }

    fn stored(r: &Reply) -> Value {
        assert_eq!(r.mutations().len(), 1);
        match &r.mutations()[0] {
            Mutation::SetSetting { key, value } => {
                assert_eq!(key, SETTING_KEY);
                value.clone()
            }
            other => panic!("harus SetSetting, dapat {other:?}"),
        }
    }

    #[test]
    fn registers_plugin_metadata() {
        let p = oktz_plugin_api::find("notiflimit").unwrap();
        assert_eq!(p.meta.name, "notiflimit");
        assert_eq!(p.meta.alias, ["notifenergi"]);
        assert_eq!(
            p.meta.category, "owner",
            "category dari metadata, bukan folder"
        );
        assert_eq!(
            p.meta.description,
            "Mengaktifkan atau mematikan notifikasi potong limit secara global."
        );
        assert_eq!(p.meta.usage, ".notiflimit");
        assert_eq!(p.meta.example, ".notiflimit");
        assert_eq!(p.meta.cooldown, 0);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn the_alias_resolves_back_to_this_plugin() {
        assert_eq!(
            oktz_plugin_api::find("notifenergi").unwrap().meta.name,
            "notiflimit"
        );
    }

    #[test]
    fn a_missing_setting_turns_the_flag_on() {
        let r = run(serde_json::json!({}));
        assert_eq!(stored(&r), serde_json::json!(true));
        assert!(
            r.text_body()
                .unwrap()
                .contains("Status saat ini: *AKTIF ✅*")
        );
    }

    #[test]
    fn each_call_flips_the_stored_value() {
        let r = run(serde_json::json!({"notiflimit": true}));
        assert_eq!(stored(&r), serde_json::json!(false));
        assert!(
            r.text_body()
                .unwrap()
                .contains("Status saat ini: *MATI ❌*")
        );
    }

    #[test]
    fn an_explicit_null_is_treated_like_a_missing_key() {
        assert_eq!(
            stored(&run(serde_json::json!({"notiflimit": null}))),
            serde_json::json!(true)
        );
    }

    #[test]
    fn non_bool_values_are_treated_as_off_before_toggling() {
        assert_eq!(
            stored(&run(serde_json::json!({"notiflimit": 0}))),
            serde_json::json!(true)
        );
        assert_eq!(
            stored(&run(serde_json::json!({"notiflimit": ""}))),
            serde_json::json!(true)
        );
    }
}
