//! Detail status premium dari `settings.premiumUsers`.

use oktz_plugin_api::{Ctx, Reply, plugin};

use crate::cek::cekowner::{
    energi, is_owner_gate, is_partner_gate, is_premium_gate, koin, level, normalize,
    resolve_target, thousands_id,
};
use crate::cek::cekpartner::{added_at, days_between, format_date, total_days};
use crate::common::{akses_aktif, akses_entries, akses_id, now_ms};
use oktz_wa::bot::status_expired;

fn find_premium(ctx: &Ctx, number: &str) -> Option<serde_json::Value> {
    akses_aktif(&akses_entries(ctx, "premiumUsers", &["premium"]), now_ms())
        .into_iter()
        .find(|p| akses_id(p).as_deref() == Some(number))
}

/// `user.exp ?? 0` dengan `toLocaleString('id-ID')`.
fn exp_of(user: &serde_json::Value) -> String {
    thousands_id(
        user.get("exp")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0),
    )
}

#[plugin(
    name = "cekprem",
    alias = ["cekpremium", "preminfo"],
    category = "cek",
    description = "Cek detail status premium user",
    usage = ".cekprem @user",
    example = ".cekprem",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_premium = true
)]
pub fn cekprem(ctx: Ctx) -> Reply {
    let (_, raw) = resolve_target(&ctx);
    let number = normalize(raw);
    let jid = format!("{number}@s.whatsapp.net");

    let prem = find_premium(&ctx, &number);
    let owner = is_owner_gate(&ctx, &number);

    if prem.is_none() && !is_premium_gate(&ctx, &number) {
        return Reply::Text {
            text: ctx.tr_fill(
                "plugins.cekprem.k4f80d86d7e",
                &[("p0", &number.to_string())],
            ),
            mentions: vec![jid],
        };
    }

    let mut txt = ctx.tr("plugins.cekprem.kd3b65897e5").to_string();
    txt.push_str(&ctx.tr_fill(
        "plugins.cekprem.k1b93c0d79b",
        &[("p0", &number.to_string())],
    ));

    let permanent = prem.as_ref().is_some_and(|p| match p {
        serde_json::Value::String(_) => true,
        other => status_expired(other).is_none(),
    });

    if owner {
        txt.push_str(&ctx.tr("plugins.cekprem.k0d85645711"));
    } else if let Some(info) = prem.as_ref() {
        if permanent {
            txt.push_str(&ctx.tr("plugins.cekprem.kd63d9105b1"));
        } else {
            let expired = info.get("expired").and_then(serde_json::Value::as_i64);
            let remaining = days_between(expired, now_ms());
            txt.push_str(
                &ctx.tr_fill(
                    "plugins.cekprem.k384a1f8093",
                    &[(
                        "p0",
                        info.get("name")
                            .and_then(serde_json::Value::as_str)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Unknown"),
                    )],
                ),
            );
            txt.push_str(&ctx.tr_fill(
                "plugins.cekprem.kbb3ede704f",
                &[("p0", &added_at(info).to_string())],
            ));
            txt.push_str(&format!(
                "⏳ Expired: *{}*\n",
                format_date(info.get("expired"))
            ));
            txt.push_str(&ctx.tr_fill(
                "plugins.cekprem.k6e62ae4004",
                &[("p0", &total_days(info).to_string())],
            ));
            txt.push_str(&format!(
                "📊 Sisa: *{}*\n",
                if remaining > 0 {
                    ctx.tr_fill(
                        "plugins.cekprem.kc297a19918",
                        &[("p0", &format!("{}", remaining))],
                    )
                } else {
                    crate::common::i18n_tr("plugins.cekprem.keba603745c")
                }
            ));
        }
    } else if is_partner_gate(&ctx, &number) {
        txt.push_str(&ctx.tr("plugins.cekprem.k88baf8fe03"));
    }

    let user = if ctx.sender == jid {
        (!ctx.user_data.is_null()).then_some(&ctx.user_data)
    } else {
        ctx.roster
            .participants
            .iter()
            .find(|p| p.jid == jid)
            .map(|p| &p.data)
            .filter(|d| !d.is_null())
    };
    if let Some(user) = user {
        txt.push_str(&ctx.tr_fill(
            "plugins.cekprem.kd21b978529",
            &[("p0", &energi(user).to_string())],
        ));
        txt.push_str(&ctx.tr_fill(
            "plugins.cekprem.k3ed4d468d7",
            &[("p0", &koin(user).to_string())],
        ));
        txt.push_str(&ctx.tr_fill(
            "plugins.cekprem.k7d2d27f50b",
            &[("p0", &exp_of(user).to_string())],
        ));
        txt.push_str(&ctx.tr_fill(
            "plugins.cekprem.ke3db4ade09",
            &[("p0", &level(user).to_string())],
        ));
    }

    Reply::Text {
        text: txt,
        mentions: vec![jid],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::date_long;
    use serde_json::Value;

    const ME: &str = "628111@s.whatsapp.net";

    fn run(ctx: Ctx) -> Reply {
        (oktz_plugin_api::find("cekprem").unwrap().handler)(ctx)
    }

    fn base() -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "cekprem".into(),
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

    fn ctx_with(settings: Value, user_data: Value) -> Ctx {
        Ctx {
            settings,
            user_data,
            ..base()
        }
    }

    #[test]
    fn registers_with_the_js_plugin_config() {
        let p = oktz_plugin_api::find("cekprem").unwrap();
        assert_eq!(p.meta.name, "cekprem");
        assert_eq!(p.meta.alias, ["cekpremium", "preminfo"]);
        assert_eq!(p.meta.category, "cek");
        assert_eq!(p.meta.description, "Cek detail status premium user");
        assert_eq!(p.meta.usage, ".cekprem @user");
        assert_eq!(p.meta.example, ".cekprem");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_premium);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_admin && p.meta.is_enabled);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for key in ["cekprem", "cekpremium", "preminfo"] {
            assert_eq!(
                oktz_plugin_api::find(key).map(|p| p.meta.name.as_str()),
                Some("cekprem"),
                "key {key} salah resolve"
            );
        }
    }

    #[test]
    fn a_plain_number_is_not_premium() {
        for settings in [
            serde_json::json!({}),
            serde_json::json!({"premium": []}),
            serde_json::json!({"premium": ["628999"]}),
        ] {
            let ctx = ctx_with(settings.clone(), serde_json::json!({}));
            let (text, mentions) = text_of(&run(ctx.clone()));
            assert_eq!(text, "❌ @628111 bukan premium", "{settings}");
            assert_eq!(mentions, vec![ME.to_string()], "{settings}");
        }
    }

    #[test]
    fn cekprem_memakai_kanonik() {
        let future = now_ms() + 86_400_000;
        let ctx = ctx_with(
            serde_json::json!({"premiumUsers": [{"id": "628111", "expired": future}]}),
            serde_json::json!({}),
        );
        let (text, _) = text_of(&run(ctx));
        assert!(text.starts_with("💎 *DETAIL PREMIUM*\n\n"), "{text}");
        assert!(!text.contains("bukan premium"), "{text}");
    }

    #[test]
    fn cekprem_expired_tetap_premium_lewat_partner() {
        let future = now_ms() + 86_400_000;
        let ctx = ctx_with(
            serde_json::json!({
                "premiumUsers": [{"id": "628111", "expired": 1}],
                "partnerUsers": [{"id": "628111", "expired": future}]
            }),
            serde_json::json!({}),
        );
        let (text, _) = text_of(&run(ctx));
        assert!(text.starts_with("💎 *DETAIL PREMIUM*\n\n"), "{text}");
        assert!(text.contains("via Partner"), "{text}");
    }

    #[test]
    fn a_bare_string_entry_is_reported_as_permanent() {
        let ctx = ctx_with(
            serde_json::json!({ "premium": ["628111"] }),
            serde_json::json!({}),
        );
        let (text, _) = text_of(&run(ctx.clone()));
        assert!(text.starts_with("💎 *DETAIL PREMIUM*\n\n"), "{text}");
        assert!(text.contains("👤 User: @628111"), "{text}");
        assert!(text.contains("🏷️ Role: *💎 Premium (Permanent)*"), "{text}");
        assert!(
            !text.contains("📊 Sisa"),
            "permanent tidak punya hitung mundur: {text}"
        );
    }

    #[test]
    fn an_entry_without_an_expiry_is_also_permanent() {
        for entry in [
            serde_json::json!({"id": "628111"}),
            serde_json::json!({"id": "628111", "expired": null}),
        ] {
            let ctx = ctx_with(
                serde_json::json!({ "premium": [entry.clone()] }),
                serde_json::json!({}),
            );
            let (text, _) = text_of(&run(ctx.clone()));
            assert!(
                text.contains("🏷️ Role: *💎 Premium (Permanent)*"),
                "{entry} -> {text}"
            );
        }
    }

    #[test]
    fn a_dated_entry_reports_the_whole_window() {
        let added = now_ms() - 10 * 86_400_000;
        let expired = now_ms() + 20 * 86_400_000;
        let ctx = ctx_with(
            serde_json::json!({"premium": [{"id": "628111", "name": "Lyoraaa", "addedAt": added, "expired": expired}]}),
            serde_json::json!({}),
        );
        let (text, _) = text_of(&run(ctx.clone()));
        assert!(text.contains("📛 Nama: *Lyoraaa*"), "{text}");
        assert!(text.contains("🗓️ Durasi: *30 hari*"), "{text}");
        assert!(text.contains("📊 Sisa: *20 hari*"), "{text}");
        assert!(!text.contains("Permanent"), "{text}");
    }

    #[test]
    fn an_owner_always_reports_the_permanent_owner_role_first() {
        // `isConfigOwner` diperiksa sebelum `premData`, dan owner selalu
        // lolos guard walau tidak ada di daftar premium.
        let ctx = ctx_with(
            serde_json::json!({ "ownerNumbers": ["628111"] }),
            serde_json::json!({}),
        );
        let (text, _) = text_of(&run(ctx.clone()));
        assert!(text.contains("🏷️ Role: *👑 Owner (Permanent)*"), "{text}");
        assert!(!text.contains("💎 Premium (Permanent)"), "{text}");
    }

    #[test]
    fn a_partner_is_premium_without_being_in_the_premium_list() {
        let future = now_ms() + 86_400_000;
        let ctx = ctx_with(
            serde_json::json!({ "partnerUsers": [{"id": "628111", "expired": future}] }),
            serde_json::json!({}),
        );
        let (text, _) = text_of(&run(ctx.clone()));
        assert!(
            text.contains("🏷️ Role: *💎 Premium (via Partner)*"),
            "{text}"
        );
    }

    #[test]
    fn a_stored_user_appends_energi_koin_exp_and_level() {
        let ctx = ctx_with(
            serde_json::json!({ "premium": ["628111"] }),
            serde_json::json!({"energi": -1, "koin": -1, "exp": 25000, "level": 7}),
        );
        let (text, _) = text_of(&run(ctx.clone()));
        assert!(text.contains("⚡ Energi: *∞*"), "{text}");
        assert!(text.contains("💰 Koin: *∞*"), "{text}");
        assert!(text.contains("⭐ Exp: *25.000*"), "{text}");
        assert!(text.contains("📊 Level: *7*"), "{text}");
    }

    #[test]
    fn missing_store_fields_use_the_js_defaults() {
        let ctx = ctx_with(
            serde_json::json!({ "premium": ["628111"] }),
            serde_json::json!({}),
        );
        let (text, _) = text_of(&run(ctx.clone()));
        assert!(text.contains("⚡ Energi: *0*"), "{text}");
        assert!(text.contains("💰 Koin: *0*"), "{text}");
        assert!(text.contains("⭐ Exp: *0*"), "{text}");
        assert!(text.contains("📊 Level: *1*"), "{text}");
    }

    #[test]
    fn the_plugin_only_reads() {
        let ctx = ctx_with(
            serde_json::json!({ "premium": ["628111"] }),
            serde_json::json!({}),
        );
        assert!(run(ctx.clone()).mutations().is_empty());
    }

    #[test]
    fn find_premium_accepts_both_entry_shapes() {
        let ctx = ctx_with(
            serde_json::json!({ "premium": ["628111", {"id": "628222"}] }),
            serde_json::json!({}),
        );
        assert!(matches!(
            find_premium(&ctx, "628111"),
            Some(Value::String(_))
        ));
        assert!(matches!(
            find_premium(&ctx, "628222"),
            Some(Value::Object(_))
        ));
        assert!(find_premium(&ctx, "628333").is_none());
    }

    /// Prefiks normalisasi nomor di versi awal:
    /// `targetNumber = '62' + targetNumber.slice(1)`.
    const PREFIX_NOL_JS: &str = "62";

    /// Locale tanggal di versi awal:
    /// `toLocaleDateString('id-ID', { day: 'numeric', month: 'long', year: 'numeric' })`.
    const LOCALE_TANGGAL_JS: &str = "id-ID";

    #[test]
    fn nomor_berawalan_nol_dinormalisasi_pakai_aturan_js() {
        let raw = "0812";
        let expect = format!("{PREFIX_NOL_JS}{}", &raw[1..]);
        assert_eq!(normalize(raw.to_string()), expect);
        // Nomor tanpa awalan nol tidak boleh disentuh.
        assert_eq!(normalize("62812".to_string()), "62812");
    }

    #[test]
    fn tanggal_dicetak_seperti_locale_id_id() {
        // `id-ID` + hari numerik (tanpa nol di depan), bulan nama panjang,
        // tahun numerik -> "1 Januari 2026".
        assert_eq!(LOCALE_TANGGAL_JS, "id-ID");
        assert_eq!(date_long(1_767_225_600_000), "1 Januari 2026");
    }
}
