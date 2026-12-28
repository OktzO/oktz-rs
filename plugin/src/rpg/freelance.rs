//! Project freelance acak dengan tier hasil: ghosting, revisi dibayar
//! sebagian, lokal, startup, dollar, sampai project sultan.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::Value;

use crate::rpg::heal::{
    MAX_KOIN, apply_exp, coalesce, or_default, roll_incl, roll_percent, rpg_int, rpg_map,
};
use crate::tools::kalkulatormbg::thousands_id;

const STAMINA_COST: i64 = 25;
const DOLLAR_RATE: i64 = 16_000;

const PROJECTS: [&str; 12] = [
    "🎨 Desain Logo",
    "🌐 Landing Page",
    "🤖 Bot WhatsApp",
    "🎬 Edit Video",
    "📱 UI/UX Aplikasi",
    "🛒 Toko Online",
    "✍️ Copywriting",
    "📊 Dashboard Data",
    "🎮 Game Mini",
    "🔌 API Backend",
    "🖼️ Ilustrasi Karakter",
    "📈 SEO & Iklan",
];

#[plugin(
    name = "freelance",
    alias = ["desain", "koding"],
    category = "rpg",
    description = "Mengerjakan project online klien bule",
    usage = ".freelance",
    example = ".freelance",
    cooldown = 200,
    energi = 0,
    is_group = false,
    is_private = false
)]
pub fn freelance(ctx: Ctx) -> Reply {
    let mut rpg = rpg_map(&ctx);
    let stamina = coalesce(rpg_int(&rpg, "stamina"), 100);
    if stamina < STAMINA_COST {
        return Reply::text(ctx.tr_fill(
            "plugins.freelance.k42422fb43f",
            &[
                ("p0", &format!("{}", STAMINA_COST)),
                ("p1", &format!("{}", stamina)),
            ],
        ));
    }
    rpg.insert("stamina".into(), serde_json::json!(stamina - STAMINA_COST));

    let koin = crate::common::int_field(&ctx, "koin");
    let project = PROJECTS[crate::common::random_index(PROJECTS.len())];
    let ngetik = ctx.tr_fill("plugins.freelance.proses", &[("p0", project)]);

    // Tier hasil: ghosting 12%, revisi 15%, lokal 42%, startup 14%,
    // dollar 12%, sultan 5%.
    let roll = roll_percent();

    // Cabang rugi: koin dan exp sama sekali tak tersentuh, hanya stamina.
    if roll < 12 {
        return Reply::sequence_text([
            ngetik,
            ctx.tr_fill(
                "plugins.freelance.kc311d54ef8",
                &[("p0", &format!("{}", STAMINA_COST))],
            ),
        ])
        .with_mutation(Mutation::SetUser {
            jid: ctx.sender.clone(),
            data: serde_json::json!({ "rpg": rpg }),
        });
    }

    let old_exp = or_default(ctx.user_field("exp").and_then(Value::as_i64), 0);

    // Dollar tetap format lama ($5-14 x kurs).
    if (83..95).contains(&roll) {
        let payment = roll_incl(5, 14);
        let total = payment * DOLLAR_RATE;
        let exp_gain = total / 30;
        let new_exp = apply_exp(&mut rpg, old_exp, exp_gain);
        return Reply::sequence_text([
            ngetik,
            ctx.tr_fill(
                "plugins.freelance.kd57dc10d27",
                &[
                    ("p0", &format!("{}", payment)),
                    ("p1", &thousands_id(total as f64).to_string()),
                    ("p2", &format!("{}", exp_gain)),
                    ("p3", &format!("{}", STAMINA_COST)),
                ],
            ),
        ])
        .with_mutation(Mutation::SetUser {
            jid: ctx.sender.clone(),
            data: serde_json::json!({ "koin": (koin + total).min(MAX_KOIN), "exp": new_exp, "rpg": rpg }),
        });
    }

    let (key, earning) = if roll < 27 {
        // Revisi berkali-kali: dibayar 40-70% dari tarif lokal.
        let base = roll_incl(15_000, 54_999);
        ("plugins.freelance.revisi", base * roll_incl(40, 70) / 100)
    } else if roll < 69 {
        ("plugins.freelance.k5617645ec1", roll_incl(15_000, 54_999))
    } else if roll < 83 {
        ("plugins.freelance.startup", roll_incl(55_000, 120_000))
    } else {
        ("plugins.freelance.sultan", roll_incl(150_000, 300_000))
    };
    let exp_gain = earning / 20;
    let new_exp = apply_exp(&mut rpg, old_exp, exp_gain);

    Reply::sequence_text([
        ngetik,
        ctx.tr_fill(
            key,
            &[
                ("p0", &thousands_id(earning as f64).to_string()),
                ("p1", &format!("{}", exp_gain)),
                ("p2", &format!("{}", STAMINA_COST)),
            ],
        ),
    ])
    .with_mutation(Mutation::SetUser {
        jid: ctx.sender.clone(),
        data: serde_json::json!({ "koin": (koin + earning).min(MAX_KOIN), "exp": new_exp, "rpg": rpg }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(user: Value) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "freelance".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            user_data: user,
            ..Default::default()
        };
        (oktz_plugin_api::find("freelance").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> String {
        let semua = crate::rpg::heal::reply_texts(r);
        assert!(!semua.is_empty(), "harus ada teks");
        semua[semua.len() - 1].clone()
    }

    fn write_of(r: &Reply) -> Value {
        assert_eq!(r.mutations().len(), 1);
        match &r.mutations()[0] {
            Mutation::SetUser { jid, data } => {
                assert_eq!(jid, "628111@s.whatsapp.net");
                data.clone()
            }
            other => panic!("harus SetUser, dapat {other:?}"),
        }
    }

    #[test]
    fn registers_with_expected_config() {
        let p = oktz_plugin_api::find("freelance").unwrap();
        assert_eq!(p.meta.name, "freelance");
        assert_eq!(p.meta.alias, ["desain", "koding"]);
        assert_eq!(p.meta.category, "rpg");
        assert_eq!(p.meta.description, "Mengerjakan project online klien bule");
        assert_eq!(p.meta.usage, ".freelance");
        assert_eq!(p.meta.example, ".freelance");
        assert_eq!(p.meta.cooldown, 200);
        assert_eq!(p.meta.energi, 0);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["desain", "koding"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "freelance");
        }
    }

    #[test]
    fn a_burned_out_brain_blocks_the_project() {
        for stamina in [0, 24] {
            let r = run(serde_json::json!({ "rpg": { "stamina": stamina } }));
            let t = text_of(&r);
            assert!(
                t.starts_with("Otak ngebul mikirin error!"),
                "stamina {stamina}: {t}"
            );
            assert!(t.contains(&format!("sisa stamina kamu *{stamina}*")), "{t}");
            assert!(r.mutations().is_empty(), "stamina {stamina}");
        }
    }

    #[test]
    fn all_six_tiers_appear_and_each_costs_the_stamina() {
        let (mut ghosted, mut revisi, mut dollar, mut local, mut startup, mut sultan) =
            (0, 0, 0, 0, 0, 0);
        for _ in 0..4000 {
            let r = run(serde_json::json!({ "rpg": { "stamina": 100 }, "koin": 0, "exp": 0 }));
            let t = text_of(&r);
            let data = write_of(&r);
            // 75 = 100-25; kalau naik level, apply_exp mengisi stamina ke max baru.
            let stamina = data["rpg"]["stamina"].as_i64().unwrap();
            assert!(stamina == 75 || stamina >= 105, "stamina {stamina}: {t}");
            if t.starts_with("KLIEN KABUR") {
                ghosted += 1;
                assert!(data.get("koin").is_none(), "klien tak bayar: {data}");
                assert!(data.get("exp").is_none(), "klien tak dapat exp");
            } else if t.starts_with("DIBAYAR PAKE DOLLAR") {
                dollar += 1;
                let paid = data["koin"].as_i64().unwrap();
                assert_eq!(paid % DOLLAR_RATE, 0, "bayar {paid} bukan kelipatan 16.000");
                let dollars = paid / DOLLAR_RATE;
                assert!((5..=14).contains(&dollars), "dolar {dollars}");
                assert_eq!(data["exp"], serde_json::json!(paid / 30));
                assert!(t.contains(&format!("ngasih ${dollars}")), "{t}");
            } else {
                let paid = data["koin"].as_i64().unwrap();
                assert_eq!(data["exp"], serde_json::json!(paid / 20), "{t}");
                assert!(
                    t.contains(&format!("+Rp {}", thousands_id(paid as f64))),
                    "{t}"
                );
                if t.starts_with("REVISI TERUS") {
                    revisi += 1;
                    assert!((6_000..=38_499).contains(&paid), "revisi {paid}");
                } else if t.starts_with("PROJECT STARTUP") {
                    startup += 1;
                    assert!((55_000..=120_000).contains(&paid), "startup {paid}");
                } else if t.starts_with("PROJECT SULTAN") {
                    sultan += 1;
                    assert!((150_000..=300_000).contains(&paid), "sultan {paid}");
                } else {
                    local += 1;
                    assert!((15_000..=54_999).contains(&paid), "bayar {paid}");
                }
            }
        }
        assert!(
            ghosted > 0 && revisi > 0 && dollar > 0 && local > 0 && startup > 0 && sultan > 0,
            "ghosted={ghosted} revisi={revisi} dollar={dollar} local={local} startup={startup} sultan={sultan}"
        );
    }

    #[test]
    fn the_project_name_is_shown_while_working() {
        for _ in 0..200 {
            let r = run(serde_json::json!({ "rpg": { "stamina": 100 }, "koin": 0, "exp": 0 }));
            let semua = crate::rpg::heal::reply_texts(&r);
            assert_eq!(semua.len(), 2);
            assert!(
                PROJECTS.iter().any(|p| semua[0].contains(p)),
                "project tak tampil: {}",
                semua[0]
            );
        }
    }

    /// Stamina nol tersimpan apa adanya dan langsung memblokir.
    #[test]
    fn a_zero_stamina_is_preserved() {
        let r = run(serde_json::json!({ "rpg": { "stamina": 0 } }));
        let t = text_of(&r);
        assert!(t.starts_with("Otak ngebul mikirin error!"), "{t}");
        assert!(t.contains("sisa stamina kamu *0*"), "{t}");
        assert!(r.mutations().is_empty(), "nol tak jadi 100");

        // `null` dan field yang hilang justru jatuh ke 100, lalu lolos gerbang.
        for user in [
            serde_json::json!({ "rpg": { "stamina": null } }),
            serde_json::json!({ "rpg": {} }),
        ] {
            assert!(
                !text_of(&run(user.clone())).starts_with("Otak ngebul"),
                "{user}"
            );
        }
    }

    #[test]
    fn a_missing_user_row_never_panics() {
        for user in [
            serde_json::json!(null),
            serde_json::json!({}),
            serde_json::json!({ "rpg": null }),
        ] {
            let r = run(user.clone());
            assert!(!text_of(&r).is_empty(), "input {user}");
        }
    }
}
