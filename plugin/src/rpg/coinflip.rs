//! Gambling coin flip.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::Value;

fn format_idr(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    let mut formatted: String = out.chars().rev().collect();
    if n < 0 {
        formatted = crate::common::i18n_tr_fill(
            "plugins.coinflip.kac0e77a188",
            &[("p0", &format!("{}", formatted))],
        );
    }
    formatted
}

#[plugin(
    name = "coinflip",
    alias = ["cf", "flip", "toss"],
    category = "rpg",
    description = "Gambling coin flip",
    usage = ".coinflip <heads/tails> <bet>",
    example = ".coinflip heads 5000",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn coinflip(ctx: Ctx) -> Reply {
    let user = ctx.user_data.clone();

    let choice = ctx
        .args
        .first()
        .map(|a| a.to_lowercase())
        .unwrap_or_default();

    if choice.is_empty()
        || !(choice == "heads" || choice == "tails" || choice == "h" || choice == "t")
    {
        return Reply::text(
            "🪙 *Tebak Koin Bandar* 🪙\n\n\
             Pilih gambar Garuda (Heads) atau Angka (Tails)!\n\n\
             *Cara Main:*\n\
             👉 `.coinflip heads <taruhan>`\n\
             👉 `.coinflip tails <taruhan>`",
        );
    }

    let bet = ctx
        .args
        .get(1)
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);

    if bet < 1000 {
        return Reply::text(ctx.tr("plugins.coinflip.k413632d24e").to_string());
    }

    let koin = user.get("koin").and_then(Value::as_i64).unwrap_or(0);

    if koin < bet {
        return Reply::text(ctx.tr_fill(
            "plugins.coinflip.k4b9b04271c",
            &[
                ("p0", &format_idr(koin).to_string()),
                ("p1", &format_idr(bet).to_string()),
            ],
        ));
    }

    let user_choice = if choice == "heads" || choice == "h" {
        "heads"
    } else {
        "tails"
    };
    let result = if rand::random::<f64>() < 0.5 {
        "heads"
    } else {
        "tails"
    };
    let emoji = if result == "heads" { "🦅" } else { "🪙" };

    let is_win = user_choice == result;

    let mut new_user = user.clone();
    let rpg = new_user
        .get("rpg")
        .cloned()
        .unwrap_or(serde_json::json!({}));

    let remaining_koin = koin - bet;
    new_user["koin"] = serde_json::json!(remaining_koin);

    if is_win {
        let winnings = bet * 2;
        new_user["koin"] = serde_json::json!(remaining_koin + winnings);
        let txt = ctx.tr_fill(
            "plugins.coinflip.k6d20225066",
            &[
                ("p0", &user_choice.to_uppercase().to_string()),
                ("p1", &result.to_uppercase().to_string()),
                ("p2", emoji),
                ("p3", &format_idr(winnings).to_string()),
            ],
        );
        return Reply::text(txt).with_mutation(Mutation::SetUser {
            jid: ctx.sender.clone(),
            data: serde_json::json!({ "koin": new_user["koin"], "rpg": rpg }),
        });
    }

    let txt = ctx.tr_fill(
        "plugins.coinflip.k67e37a2ffd",
        &[
            ("p0", &user_choice.to_uppercase().to_string()),
            ("p1", &result.to_uppercase().to_string()),
            ("p2", emoji),
            ("p3", &format_idr(bet).to_string()),
        ],
    );
    Reply::text(txt).with_mutation(Mutation::SetUser {
        jid: ctx.sender.clone(),
        data: serde_json::json!({ "koin": remaining_koin, "rpg": rpg }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx_sender() -> Ctx {
        Ctx {
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            prefix: ".".into(),
            command: "coinflip".into(),
            user_data: serde_json::json!({ "koin": 10000 }),
            ..Ctx::default()
        }
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    #[test]
    fn metadata_matches_expected() {
        let p = oktz_plugin_api::find("coinflip").unwrap();
        assert_eq!(p.meta.name, "coinflip");
        assert_eq!(p.meta.alias, ["cf", "flip", "toss"]);
        assert_eq!(p.meta.category, "rpg");
        assert_eq!(p.meta.cooldown, 10);
        assert_eq!(p.meta.energi, 1);
        assert!(!p.meta.is_owner && !p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn setiap_alias_menunjuk_ke_plugin_ini() {
        for a in ["cf", "flip", "toss"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "coinflip");
        }
    }

    #[test]
    fn pilihan_tidak_valid_mengembalikan_panduan() {
        let r = coinflip(ctx_sender());
        assert!(text_of(&r).contains("🪙 *Tebak Koin Bandar*"));
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn taruhan_dibawah_1000_ditolak() {
        let mut c = ctx_sender();
        c.args = vec!["heads".into(), "500".into()];
        let r = coinflip(c);
        assert!(text_of(&r).contains("Taruhan receh ditolak!"));
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn saldo_tidak_cukup_ditolak() {
        let mut c = ctx_sender();
        c.user_data = serde_json::json!({ "koin": 500 });
        c.args = vec!["heads".into(), "5000".into()];
        let r = coinflip(c);
        assert!(text_of(&r).contains("Mana koin lu?"));
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn format_idr_pemisah_titik() {
        assert_eq!(format_idr(1000), "1.000");
        assert_eq!(format_idr(1000000), "1.000.000");
        assert_eq!(format_idr(500), "500");
        assert_eq!(format_idr(0), "0");
        assert_eq!(format_idr(-1000), "-1.000");
    }

    #[test]
    fn malformed_bets_are_rejected() {
        for bad in ["abc", "50px", "5000.5"] {
            let mut c = ctx_sender();
            c.args = vec!["heads".into(), bad.into()];
            let r = coinflip(c);
            assert!(
                text_of(&r).contains("Taruhan receh ditolak!"),
                "{bad}: {}",
                text_of(&r)
            );
            assert!(r.mutations().is_empty(), "{bad}");
        }
    }
}
