//! Role owner/partner/premium + ringkasan store.

use oktz_plugin_api::{Ctx, Reply, plugin};

use crate::common::{akses_aktif, akses_entries, akses_id, id_dari_target, joined_strings, now_ms};

/// `Number.prototype.toLocaleString('id-ID')` untuk bilangan bulat.
pub(crate) fn thousands_id(n: i64) -> String {
    let digits = n.abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// Target + nomor, urutan `quoted` → `mentionedJid[0]` → `args[0]` → sender.
pub(crate) fn resolve_target(ctx: &Ctx) -> (String, String) {
    let jid = if let Some(q) = ctx.quoted() {
        q.sender.clone()
    } else if let Some(m) = ctx.mentioned.first() {
        m.clone()
    } else if let Some(a) = ctx.args.first() {
        format!("{}@s.whatsapp.net", id_dari_target(a))
    } else {
        ctx.sender.clone()
    };
    (jid.clone(), id_dari_target(&jid))
}

/// `targetNumber.startsWith('0') → '62' + slice(1)`.
pub(crate) fn normalize(mut number: String) -> String {
    if let Some(rest) = number.strip_prefix('0') {
        number = format!("62{rest}");
    }
    number
}

fn gate_number_eq(value: &str, number: &str) -> bool {
    id_dari_target(value) == number
}

fn active_ids(ctx: &Ctx, canonical: &str, legacy: &[&str]) -> Vec<String> {
    akses_aktif(&akses_entries(ctx, canonical, legacy), now_ms())
        .iter()
        .filter_map(akses_id)
        .collect()
}

pub(crate) fn is_owner_gate(ctx: &Ctx, number: &str) -> bool {
    ctx.config()
        .owner
        .number
        .iter()
        .any(|n| gate_number_eq(n, number))
        || ctx.db_owners.iter().any(|n| gate_number_eq(n, number))
        || joined_strings(ctx.setting_list("ownerNumbers"))
            .iter()
            .any(|n| gate_number_eq(n, number))
}

pub(crate) fn is_partner_gate(ctx: &Ctx, number: &str) -> bool {
    is_owner_gate(ctx, number)
        || active_ids(ctx, "partnerUsers", &["partner", "partnerList"])
            .iter()
            .any(|n| n == number)
}

pub(crate) fn is_premium_gate(ctx: &Ctx, number: &str) -> bool {
    is_partner_gate(ctx, number)
        || active_ids(ctx, "premiumUsers", &["premium"])
            .iter()
            .any(|n| n == number)
}

/// `user.energi === -1 ? '∞': (user.energi ?? 0)`.
pub(crate) fn energi(user: &serde_json::Value) -> String {
    match user.get("energi").and_then(serde_json::Value::as_i64) {
        Some(-1) => "∞".to_string(),
        Some(v) => v.to_string(),
        None => "0".to_string(),
    }
}

/// `user.koin === -1 ? '∞': (user.koin ?? 0).toLocaleString('id-ID')`.
pub(crate) fn koin(user: &serde_json::Value) -> String {
    match user.get("koin").and_then(serde_json::Value::as_i64) {
        Some(-1) => "∞".to_string(),
        Some(v) => thousands_id(v),
        None => "0".to_string(),
    }
}

/// `user.level ?? 1`.
pub(crate) fn level(user: &serde_json::Value) -> String {
    user.get("level")
        .and_then(serde_json::Value::as_i64)
        .map_or_else(|| "1".to_string(), |v| v.to_string())
}

#[plugin(
    name = "cekowner",
    alias = ["ownerinfo"],
    category = "cek",
    description = "Cek apakah user adalah owner bot",
    usage = ".cekowner @user",
    example = ".cekowner",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_premium = true
)]
pub fn cekowner(ctx: Ctx) -> Reply {
    let (target_jid, raw_number) = resolve_target(&ctx);
    let number = normalize(raw_number);

    let mut roles = Vec::new();
    if is_owner_gate(&ctx, &number) {
        roles.push("👑 Owner");
    }
    if is_partner_gate(&ctx, &number) {
        roles.push("🤝 Partner");
    }
    if is_premium_gate(&ctx, &number) {
        roles.push("💎 Premium");
    }
    if roles.is_empty() {
        roles.push("👤 Free User");
    }

    let mut txt = ctx.tr("plugins.cekowner.k4249081510").to_string();
    txt.push_str(&ctx.tr_fill(
        "plugins.cekowner.k1b93c0d79b",
        &[("p0", &number.to_string())],
    ));
    txt.push_str(&ctx.tr_fill(
        "plugins.cekowner.k75345ecb03",
        &[("p0", &roles.join(" • ").to_string())],
    ));
    txt.push_str(&ctx.tr_fill(
        "plugins.cekowner.k7f8233afc0",
        &[(
            "p0",
            (if ctx.db_owners.iter().any(|n| gate_number_eq(n, &number)) {
                "Ya"
            } else {
                "Tidak"
            }),
        )],
    ));

    // `db.getUser(targetJid)` hanya terbaca untuk `sender` atau member grup,
    // dan mengembalikan `null` untuk user yang belum pernah ada.
    let user = if target_jid == ctx.sender {
        (!ctx.user_data.is_null()).then_some(&ctx.user_data)
    } else {
        ctx.roster
            .participants
            .iter()
            .find(|p| p.jid == target_jid)
            .map(|p| &p.data)
            .filter(|d| !d.is_null())
    };
    if let Some(user) = user {
        txt.push_str(&ctx.tr_fill(
            "plugins.cekowner.kd21b978529",
            &[("p0", &energi(user).to_string())],
        ));
        txt.push_str(&ctx.tr_fill(
            "plugins.cekowner.k3ed4d468d7",
            &[("p0", &koin(user).to_string())],
        ));
        txt.push_str(&ctx.tr_fill(
            "plugins.cekowner.kae6e282a14",
            &[("p0", &level(user).to_string())],
        ));
    }

    Reply::Text {
        text: txt,
        mentions: vec![target_jid],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::{date_long, now_ms};
    use oktz_plugin_api::QuotedKind;
    use oktz_plugin_api::QuotedMessage;
    use serde_json::Value;
    use std::sync::Arc;

    const ME: &str = "628111@s.whatsapp.net";

    fn run(ctx: Ctx) -> Reply {
        (oktz_plugin_api::find("cekowner").unwrap().handler)(ctx)
    }

    fn base() -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "cekowner".into(),
            sender: ME.into(),
            chat: ME.into(),
            ..Default::default()
        }
    }

    fn text_of(r: &Reply) -> (String, Vec<String>) {
        match r {
            Reply::Text { text, mentions } => (text.clone(), mentions.clone()),
            other => panic!("harus Text, dapat {other:?}"),
        }
    }

    #[test]
    fn registers_with_the_js_plugin_config() {
        let p = oktz_plugin_api::find("cekowner").unwrap();
        assert_eq!(p.meta.name, "cekowner");
        assert_eq!(p.meta.alias, ["ownerinfo"]);
        assert_eq!(p.meta.category, "cek");
        assert_eq!(p.meta.description, "Cek apakah user adalah owner bot");
        assert_eq!(p.meta.usage, ".cekowner @user");
        assert_eq!(p.meta.example, ".cekowner");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_premium, "isPremium: true di JS");
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_admin && p.meta.is_enabled);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for key in ["cekowner", "ownerinfo"] {
            assert_eq!(
                oktz_plugin_api::find(key).map(|p| p.meta.name.as_str()),
                Some("cekowner"),
                "key {key} salah resolve"
            );
        }
    }

    #[test]
    fn target_resolution_follows_the_quoted_mention_arg_order() {
        let mut ctx = base();
        assert_eq!(resolve_target(&ctx), (ME.to_string(), "628111".to_string()));

        ctx.quoted = Some(QuotedMessage {
            id: "x".into(),
            sender: "628222@s.whatsapp.net".into(),
            chat: ME.into(),
            text: String::new(),
            kind: QuotedKind::Text,
            mimetype: None,
            file_name: None,
            from_me: false,
            timestamp: 0,
        });
        ctx.mentioned = vec!["628999@s.whatsapp.net".into()];
        ctx.args = vec!["628333".into()];
        assert_eq!(
            resolve_target(&ctx).0,
            "628222@s.whatsapp.net",
            "quoted menang"
        );

        ctx.quoted = None;
        assert_eq!(
            resolve_target(&ctx).0,
            "628999@s.whatsapp.net",
            "mention menang"
        );

        ctx.mentioned.clear();
        assert_eq!(
            resolve_target(&ctx),
            ("628333@s.whatsapp.net".to_string(), "628333".to_string()),
            "argumen jadi JID"
        );
    }

    #[test]
    fn resolve_target_membuang_sufiks_device() {
        let mut ctx = base();
        ctx.mentioned = vec!["628999:3@s.whatsapp.net".into()];
        assert_eq!(
            resolve_target(&ctx),
            ("628999:3@s.whatsapp.net".to_string(), "628999".to_string())
        );
        ctx.mentioned = vec!["0812:5@s.whatsapp.net".into()];
        assert_eq!(resolve_target(&ctx).1, "62812");
    }

    #[test]
    fn resolve_target_argumen_jid_device_dinormalisasi() {
        let mut ctx = base();
        ctx.args = vec!["628999:3@s.whatsapp.net".into()];
        assert_eq!(
            resolve_target(&ctx),
            ("628999@s.whatsapp.net".to_string(), "628999".to_string())
        );
    }

    #[test]
    fn gate_number_eq_menerima_sumber_owner_device() {
        assert!(gate_number_eq("628111:5@s.whatsapp.net", "628111"));
        assert!(gate_number_eq("0812:5@s.whatsapp.net", "62812"));
    }

    #[test]
    fn a_leading_zero_becomes_the_country_code() {
        assert_eq!(normalize("0812".into()), "62812");
        assert_eq!(normalize("62812".into()), "62812");
        assert_eq!(normalize("0".into()), "62");
        assert_eq!(normalize(String::new()), "");
    }

    #[test]
    fn cekowner_mengenali_owner_dari_config_db_dan_setting() {
        let mut ctx = base();
        ctx.config = Arc::new(oktz_core::config::Runtime {
            owner: oktz_core::config::Owner {
                number: vec!["628111".into()],
                ..Default::default()
            },
            ..Default::default()
        });
        let (text, _) = text_of(&run(ctx));
        assert!(text.contains("🏷️ Role: *👑 Owner"), "{text}");
        assert!(text.contains("📊 Owner DB: *Tidak*"), "{text}");

        let mut ctx = base();
        ctx.db_owners = vec!["628111@s.whatsapp.net".into()];
        let (text, _) = text_of(&run(ctx));
        assert!(text.contains("🏷️ Role: *👑 Owner"), "{text}");
        assert!(text.contains("📊 Owner DB: *Ya*"), "{text}");

        let ctx = Ctx {
            settings: serde_json::json!({"ownerNumbers": ["628111"]}),
            ..base()
        };
        let (text, _) = text_of(&run(ctx));
        assert!(text.contains("🏷️ Role: *👑 Owner"), "{text}");
        assert!(text.contains("📊 Owner DB: *Tidak*"), "{text}");
    }

    #[test]
    fn cekowner_tidak_mengenali_settings_owner_lama() {
        let ctx = Ctx {
            settings: serde_json::json!({"owner": ["628111"]}),
            ..base()
        };
        let (text, _) = text_of(&run(ctx));
        assert!(text.contains("🏷️ Role: *👤 Free User*"), "{text}");
        assert!(text.contains("📊 Owner DB: *Tidak*"), "{text}");
    }

    #[test]
    fn the_normal_branch_lists_every_role_the_number_holds() {
        let future = now_ms() + 86_400_000;
        let ctx = Ctx {
            mentioned: vec!["628111@s.whatsapp.net".into()],
            db_owners: vec!["628111".into()],
            settings: serde_json::json!({
                "ownerNumbers": ["628111"],
                "partnerUsers": [{"id":"628111","expired":future}],
                "premiumUsers": [{"id":"628111","expired":future}]
            }),
            ..base()
        };
        let (text, mentions) = text_of(&run(ctx.clone()));
        assert!(text.starts_with("📋 *CEK USER INFO*\n\n"), "{text}");
        assert!(text.contains("👤 User: @628111"), "{text}");
        assert!(
            text.contains("🏷️ Role: *👑 Owner • 🤝 Partner • 💎 Premium*"),
            "urutan role harus sama seperti push di JS: {text}"
        );
        assert!(text.contains("📊 Owner DB: *Ya*"), "{text}");
        assert_eq!(mentions, vec![ME.to_string()]);
    }

    #[test]
    fn a_free_user_reports_the_fallback_role_and_no_owner_db_entry() {
        let (text, _) = text_of(&run(base()));
        assert!(text.contains("🏷️ Role: *👤 Free User*"), "{text}");
        assert!(text.contains("📊 Owner DB: *Tidak*"), "{text}");
        assert!(
            !text.contains("⚡ Energi:"),
            "tanpa store, blok user disembunyikan: {text}"
        );
    }

    #[test]
    fn a_stored_user_appends_energi_koin_and_level() {
        let ctx = Ctx {
            user_data: serde_json::json!({"energi": -1, "koin": -1, "level": 12}),
            ..base()
        };
        let (text, _) = text_of(&run(ctx.clone()));
        assert!(text.contains("⚡ Energi: *∞*"), "{text}");
        assert!(text.contains("💰 Koin: *∞*"), "{text}");
        assert!(text.contains("⭐ Level: *12*"), "{text}");
    }

    #[test]
    fn missing_store_fields_use_the_js_defaults() {
        let ctx = Ctx {
            user_data: serde_json::json!({"koin": 12500}),
            ..base()
        };
        let (text, _) = text_of(&run(ctx.clone()));
        assert!(text.contains("⚡ Energi: *0*"), "energi null -> 0: {text}");
        assert!(text.contains("💰 Koin: *12.500*"), "{text}");
        assert!(text.contains("⭐ Level: *1*"), "level null -> 1: {text}");
    }

    #[test]
    fn koin_uses_the_indonesian_thousands_separator() {
        assert_eq!(thousands_id(0), "0");
        assert_eq!(thousands_id(999), "999");
        assert_eq!(thousands_id(1000), "1.000");
        assert_eq!(thousands_id(1_000_000), "1.000.000");
        assert_eq!(thousands_id(123_456_789), "123.456.789");
    }

    #[test]
    fn the_plugin_only_reads() {
        let ctx = Ctx {
            settings: serde_json::json!({"owner": ["628111"]}),
            user_data: serde_json::json!({"level": 3}),
            ..base()
        };
        assert!(run(ctx.clone()).mutations().is_empty());
    }

    #[test]
    fn date_long_is_reused_so_tanggal_terformat_sama_seperti_plugin_lain() {
        // Dijaga supaya plugin ini tidak diam-diam bergeser dari `birthday.rs`.
        assert_eq!(date_long(1_767_225_600_000), "1 Januari 2026");
    }

    #[test]
    fn helper_nilai_tidak_panic_untuk_user_kosong() {
        let empty = Value::Null;
        assert_eq!(energi(&empty), "0");
        assert_eq!(koin(&empty), "0");
        assert_eq!(level(&empty), "1");
    }
}
