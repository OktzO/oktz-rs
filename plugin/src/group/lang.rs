//! Ganti bahasa bot untuk grup ini.

use oktz_core::i18n::keys;
use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};

#[plugin(
    name = "lang",
    alias = ["bahasa", "setlang"],
    category = "group",
    description = "Atur bahasa bot untuk grup ini",
    usage = ".lang [kode/reset]",
    example = ".lang en",
    cooldown = 5,
    energi = 0,
    is_group = true,
    is_private = false,
    is_admin = true
)]
pub fn lang(ctx: Ctx) -> Reply {
    let pilihan = ctx
        .args
        .first()
        .map(|a| a.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let tersedia = oktz_core::i18n::available().join(", ");

    if pilihan.is_empty() {
        let teks = ctx.tr(keys::SYS_LANG_STATUS);
        return Reply::text(oktz_core::i18n::fill(
            &teks,
            &[("code", &ctx.lang()), ("available", &tersedia)],
        ));
    }

    if pilihan == "reset" {
        let bawaan = oktz_core::i18n::default_lang();
        let teks = ctx.tr(keys::SYS_LANG_RESET);
        return Reply::text(oktz_core::i18n::fill(&teks, &[("code", &bawaan)])).with_mutation(
            Mutation::SetGroup {
                jid: ctx.chat.clone(),
                data: serde_json::json!({ "lang": null }),
            },
        );
    }

    if !oktz_core::i18n::is_available(&pilihan) {
        let teks = ctx.tr(keys::SYS_LANG_INVALID);
        return Reply::text(oktz_core::i18n::fill(
            &teks,
            &[("code", &pilihan), ("available", &tersedia)],
        ));
    }

    let teks = oktz_core::i18n::text(&pilihan, keys::SYS_LANG_SET);
    Reply::text(oktz_core::i18n::fill(&teks, &[("code", &pilihan)])).with_mutation(
        Mutation::SetGroup {
            jid: ctx.chat.clone(),
            data: serde_json::json!({ "lang": pilihan }),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn run(group: Value, text: &str) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "lang".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "120363@g.us".into(),
            is_group: true,
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            group_data: group,
            ..Default::default()
        };
        (oktz_plugin_api::find("lang").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn written(r: &Reply) -> &Value {
        assert_eq!(r.mutations().len(), 1, "harus tepat satu mutasi");
        match &r.mutations()[0] {
            Mutation::SetGroup { jid, data } => {
                assert_eq!(jid, "120363@g.us");
                data
            }
            other => panic!("harus SetGroup, dapat {other:?}"),
        }
    }

    #[test]
    fn meta_registered_as_group_admin_command() {
        let p = oktz_plugin_api::find("lang").unwrap();
        assert_eq!(p.meta.name, "lang");
        assert_eq!(p.meta.alias, ["bahasa", "setlang"]);
        assert!(p.meta.is_group && p.meta.is_admin);
    }

    #[test]
    fn set_writes_group_lang_and_confirms_in_the_new_language() {
        let r = run(json!({}), "en");
        assert_eq!(written(&r)["lang"], "en");
        assert!(
            text_of(&r).contains("language"),
            "konfirmasi harus Inggris, dapat {}",
            text_of(&r)
        );
    }

    #[test]
    fn unknown_code_is_rejected_without_writing() {
        let r = run(json!({}), "zz");
        assert!(r.mutations().is_empty());
        assert!(text_of(&r).contains("Tersedia"));
    }

    #[test]
    fn status_lists_available_codes_and_current_language() {
        let r = run(json!({"lang": "en"}), "");
        let t = text_of(&r);
        assert!(t.contains("en"), "kode aktif hilang: {t}");
        assert!(t.contains("id"), "daftar kode hilang: {t}");
    }

    #[test]
    fn reset_clears_group_language() {
        let r = run(json!({"lang": "en"}), "reset");
        assert!(written(&r)["lang"].is_null());
    }
}
