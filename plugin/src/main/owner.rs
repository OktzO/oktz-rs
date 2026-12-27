//! Teks owner + kartu kontak/vCard.

use oktz_plugin_api::{Ctx, Reply, plugin};
use serde_json::Value;

fn digits(raw: &str) -> String {
    raw.chars().filter(char::is_ascii_digit).collect()
}

fn first_nonempty(value: Option<&str>, fallback: &str) -> String {
    value
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn bot_name(ctx: &Ctx) -> String {
    first_nonempty(Some(ctx.config().bot.name.as_str()), "Bot")
}

fn owner_name(ctx: &Ctx, number: &str) -> String {
    if number.is_empty() {
        return first_nonempty(Some(ctx.config().owner.name.as_str()), "Owner");
    }
    let clean = digits(number);
    let mapped = ctx
        .setting("ownerNames")
        .and_then(Value::as_object)
        .and_then(|m| m.get(&clean))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if let Some(nama) = mapped {
        return nama.to_string();
    }
    let configured = ctx.config().owner.number.iter().any(|n| digits(n) == clean);
    if configured {
        first_nonempty(Some(ctx.config().owner.name.as_str()), "Owner")
    } else {
        crate::common::i18n_tr("plugins.owner.k89ff31225c")
    }
}

fn owner_numbers(ctx: &Ctx) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let added = ctx
        .setting_list("ownerNumbers")
        .iter()
        .filter_map(Value::as_str);
    for raw in ctx
        .config()
        .owner
        .number
        .iter()
        .map(String::as_str)
        .chain(ctx.db_owners().iter().map(String::as_str))
        .chain(added)
    {
        if !seen.iter().any(|s| s == raw) {
            seen.push(raw.to_string());
        }
    }
    seen
}

fn vcard_named(number: &str, fn_nama: &str) -> String {
    let clean = digits(number);
    format!(
        "BEGIN:VCARD\nVERSION:3.0\nFN:{fn_nama}\nTEL;type=CELL;type=VOICE;waid={clean}:+{clean}\nEND:VCARD"
    )
}

fn vcard(ctx: &Ctx, number: &str, normal: bool) -> String {
    let nama = owner_name(ctx, number);
    let fn_nama = if normal {
        ctx.tr_fill(
            "plugins.owner.msg_1",
            &[
                ("p0", &nama.to_string()),
                ("p1", &bot_name(ctx).to_string()),
            ],
        )
    } else {
        nama
    };
    vcard_named(number, &fn_nama)
}

fn premium_owner_name(ctx: &Ctx, number: &str) -> String {
    let clean = digits(number);
    ctx.setting("ownerNames")
        .and_then(Value::as_object)
        .and_then(|m| m.get(&clean))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| clean.clone())
}

fn owner_text_named(ctx: &Ctx, nama: &str) -> String {
    ctx.tr_fill(
        "plugins.owner.msg_2",
        &[("p0", nama), ("p1", &bot_name(ctx))],
    )
}

fn owner_text(ctx: &Ctx, numbers: &[String]) -> String {
    let names = numbers
        .iter()
        .map(|n| owner_name(ctx, n))
        .collect::<Vec<_>>()
        .join(", ");
    owner_text_named(ctx, &names)
}

fn jadibot_owner_reply(ctx: &Ctx, premium: &str) -> Reply {
    let premium_nama = premium_owner_name(ctx, premium);
    let premium_digits = digits(premium);
    let mut contacts = vec![vcard_named(
        premium,
        &format!("{premium_nama} (Premium💎)"),
    )];
    for n in owner_numbers(ctx)
        .into_iter()
        .filter(|n| digits(n) != premium_digits)
    {
        let nama = owner_name(ctx, &n);
        contacts.push(vcard_named(&n, &format!("{nama} (Owner👑)")));
    }
    Reply::sequence(vec![
        Reply::text(owner_text_named(ctx, &premium_nama)),
        Reply::Contacts {
            display_name: "Ini adalah owner kami".into(),
            contacts,
        },
    ])
}

fn owner_type_two(ctx: &Ctx) -> bool {
    ctx.setting("ownerType")
        .and_then(Value::as_f64)
        .is_some_and(|n| n == 2.0)
}

#[plugin(
    name = "owner",
    alias = ["creator", "dev", "developer"],
    category = "main",
    description = "Menampilkan kontak owner bot",
    usage = ".owner",
    example = ".owner",
    cooldown = 10,
    energi = 0,
    is_group = false,
    is_private = false
)]
pub fn owner(ctx: Ctx) -> Reply {
    if crate::common::is_jadibot_ctx(&ctx)
        && let Some(premium) = crate::common::jadibot_owner_ctx(&ctx)
    {
        return jadibot_owner_reply(&ctx, &premium);
    }
    let numbers = owner_numbers(&ctx);

    if owner_type_two(&ctx) {
        if numbers.is_empty() {
            return Reply::Contacts {
                display_name: "Ini adalah owner kami".into(),
                contacts: Vec::new(),
            };
        }
        let contacts = numbers.iter().map(|n| vcard(&ctx, n, false)).collect();
        return Reply::sequence(vec![
            Reply::Contacts {
                display_name: "Ini adalah owner kami".into(),
                contacts,
            },
            Reply::TextQuotedPrevious {
                text:
                    "💬 Jika kamu memiliki pertanyaan, jangan ragu untuk bertanya, owner ramah kok"
                        .into(),
            },
        ]);
    }

    let mut urutan = vec![Reply::text(owner_text(&ctx, &numbers))];
    for n in &numbers {
        urutan.push(Reply::Contacts {
            display_name: owner_name(&ctx, n),
            contacts: vec![vcard(&ctx, n, true)],
        });
    }
    Reply::sequence(urutan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_with_owner() -> oktz_plugin_api::config::Runtime {
        let mut cfg = oktz_plugin_api::config::Runtime::default();
        cfg.owner.name = "Oktz".into();
        cfg.owner.number = vec!["628999".into()];
        cfg.bot.name = "Oktz Bot".into();
        cfg
    }

    fn ctx(settings: Value) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "owner".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            settings,
            config: std::sync::Arc::new(cfg_with_owner()),
            ..Default::default()
        }
    }

    fn ctx_with_owners(settings: Value, db_owners: Vec<String>) -> Ctx {
        Ctx {
            db_owners,
            ..ctx(settings)
        }
    }

    fn ctx_jadibot(settings: Value) -> Ctx {
        let mut c = ctx(settings);
        c.is_jadibot = true;
        c.jadibot_owner = "628111".into();
        c.bot_number = "628222@s.whatsapp.net".into();
        c
    }

    fn contacts(reply: &Reply) -> &[String] {
        match reply {
            Reply::Contacts { contacts, .. } => contacts,
            _ => panic!("bukan Reply::Contacts: {reply:?}"),
        }
    }

    #[test]
    fn jadibot_owner_pakai_premium_dan_stack_dua_kontak() {
        let c = ctx_jadibot(serde_json::json!({"ownerNames": {"628111": "Zee"}}));
        let r = owner(c);
        let Reply::Sequence(list) = r else {
            panic!("harus sequence: {r:?}");
        };
        assert_eq!(list.len(), 2);
        let Reply::Text { text, .. } = &list[0] else {
            panic!("pesan pertama harus teks: {:?}", list[0]);
        };
        assert!(text.contains("Zee"), "{text}");
        let cs = contacts(&list[1]);
        assert_eq!(cs.len(), 2);
        assert_eq!(
            cs[0],
            "BEGIN:VCARD\nVERSION:3.0\nFN:Zee (Premium💎)\nTEL;type=CELL;type=VOICE;waid=628111:+628111\nEND:VCARD"
        );
        assert_eq!(
            cs[1],
            "BEGIN:VCARD\nVERSION:3.0\nFN:Oktz (Owner👑)\nTEL;type=CELL;type=VOICE;waid=628999:+628999\nEND:VCARD"
        );
    }

    #[test]
    fn jadibot_owner_tanpa_owner_names_pakai_nomor_premium() {
        let c = ctx_jadibot(serde_json::json!({}));
        let r = owner(c);
        let Reply::Sequence(list) = r else {
            panic!("harus sequence: {r:?}");
        };
        let cs = contacts(&list[1]);
        assert!(cs[0].contains("FN:628111 (Premium💎)"), "{}", cs[0]);
    }

    #[test]
    fn jadibot_owner_tidak_duplikasi_nomor_premium_di_kontak() {
        let mut c = ctx_jadibot(serde_json::json!({}));
        let mut config = cfg_with_owner();
        config.owner.number = vec!["628111".into(), "628888".into()];
        c.config = std::sync::Arc::new(config);
        let r = owner(c);
        let Reply::Sequence(list) = r else {
            panic!("harus sequence: {r:?}");
        };
        let cs = contacts(&list[1]);
        assert_eq!(cs.len(), 2, "harus premium + satu owner asli lain");
        assert!(cs[0].contains("FN:628111 (Premium💎)"), "{}", cs[0]);
        assert!(cs[1].contains("waid=628888"), "{}", cs[1]);
        assert!(!cs[1].contains("waid=628111"), "{}", cs[1]);
    }

    #[test]
    fn jadibot_owner_owner_type_two_tetap_satu_stack() {
        let c = ctx_jadibot(
            serde_json::json!({"ownerType": 2, "ownerNames": {"628111": "Zee"}}),
        );
        let r = owner(c);
        let Reply::Sequence(list) = r else {
            panic!("harus sequence: {r:?}");
        };
        assert_eq!(list.len(), 2);
        assert!(matches!(list[0], Reply::Text { .. }));
        let cs = contacts(&list[1]);
        assert_eq!(cs.len(), 2);
        assert!(cs[0].contains("(Premium💎)"));
        assert!(cs[1].contains("(Owner👑)"));
    }

    #[test]
    fn owner_union_config_then_db_preserves_raw_strings() {
        let c = ctx_with_owners(
            serde_json::json!({"owner": ["628111", "628111"]}),
            vec!["628111".into(), "+62 811-1".into(), "628999".into()],
        );
        assert_eq!(
            owner_numbers(&c),
            vec![
                "628999".to_string(),
                "628111".to_string(),
                "+62 811-1".to_string()
            ]
        );
    }

    #[test]
    fn owner_numbers_takes_config_db_and_setting_owner_numbers() {
        let c = ctx_with_owners(
            serde_json::json!({
                "owner": ["628111"],
                "ownerNumbers": ["628111", "628222"],
                "settings": {"owner": ["628333"]}
            }),
            Vec::new(),
        );
        assert_eq!(
            owner_numbers(&c),
            [
                "628999".to_string(),
                "628111".to_string(),
                "628222".to_string()
            ]
        );
    }

    #[test]
    fn owner_names_map_then_config_membership_then_default() {
        let c = ctx(serde_json::json!({
            "ownerNames": {"628111": "Zann", "": "Kosong"}
        }));
        assert_eq!(owner_name(&c, "628111"), "Zann");
        assert_eq!(owner_name(&c, "+62 899-9"), "Oktz");
        assert_eq!(owner_name(&c, "628000"), "Owner");
        assert_eq!(owner_name(&c, ""), "Oktz");
        assert_eq!(owner_name(&c, "  "), "Kosong");
    }

    #[test]
    fn owner_type_two_only_for_numeric_two() {
        assert!(owner_type_two(&ctx(serde_json::json!({"ownerType": 2}))));
        assert!(owner_type_two(&ctx(serde_json::json!({"ownerType": 2.0}))));
        assert!(!owner_type_two(&ctx(serde_json::json!({"ownerType": "2"}))));
        assert!(!owner_type_two(&ctx(serde_json::json!({"ownerType": 0}))));
        assert!(!owner_type_two(&ctx(serde_json::json!({}))));
    }

    #[test]
    fn normal_owner_sends_text_then_contact_per_owner() {
        let r = owner(ctx(serde_json::json!({})));
        let Reply::Sequence(list) = r else {
            panic!("harus sequence: {r:?}")
        };
        assert!(matches!(list[0], Reply::Text { .. }));
        assert_eq!(list.len(), 2);
        assert!(matches!(list[1], Reply::Contacts { .. }));
    }

    #[test]
    fn type_two_sends_combined_contacts_then_quoted_text() {
        let r = owner(ctx(serde_json::json!({"ownerType": 2})));
        let Reply::Sequence(list) = r else {
            panic!("harus sequence: {r:?}")
        };
        assert!(matches!(list[0], Reply::Contacts { .. }));
        assert!(matches!(list[1], Reply::TextQuotedPrevious { .. }));
        assert_eq!(contacts(&list[0]).len(), 1);
    }

    #[test]
    fn vcard_has_no_email_and_exact_display_name() {
        let c = ctx(serde_json::json!({}));
        assert_eq!(
            vcard(&c, "628999", true),
            "BEGIN:VCARD\nVERSION:3.0\nFN:Oktz (Owner Oktz Bot)\nTEL;type=CELL;type=VOICE;waid=628999:+628999\nEND:VCARD"
        );
        assert_eq!(
            vcard(&c, "628999", false),
            "BEGIN:VCARD\nVERSION:3.0\nFN:Oktz\nTEL;type=CELL;type=VOICE;waid=628999:+628999\nEND:VCARD"
        );
    }

    #[test]
    fn type_two_previous_text_uses_extended_text_not_variant_nine() {
        let r = owner(ctx(serde_json::json!({"ownerType": 2})));
        let Reply::Sequence(list) = r else {
            panic!("harus sequence: {r:?}")
        };
        assert!(matches!(list[1], Reply::TextQuotedPrevious { .. }));
    }

    #[test]
    fn zero_contacts_stops_trailing_text() {
        let mut config = cfg_with_owner();
        config.owner.number = Vec::new();
        let c = Ctx {
            config: std::sync::Arc::new(config),
            settings: serde_json::json!({"ownerType": 2}),
            ..Default::default()
        };
        let r = owner(c);
        let Reply::Contacts { contacts, .. } = r else {
            panic!("harus gagal eksplisit: {r:?}")
        };
        assert!(contacts.is_empty());
    }

    #[test]
    fn failed_contact_stops_trailing_text() {
        let r = owner(ctx(serde_json::json!({"ownerType": 2})));
        let Reply::Sequence(list) = r else {
            panic!("harus sequence: {r:?}")
        };
        assert_eq!(list.len(), 2);
        assert!(matches!(list[1], Reply::TextQuotedPrevious { .. }));
    }

    #[test]
    fn db_owners_not_added_to_identity_owners() {
        let c = ctx_with_owners(serde_json::json!({}), vec!["628111".into()]);
        assert_eq!(c.db_owners(), ["628111"]);
        assert!(!c.is_owner);
    }
}
