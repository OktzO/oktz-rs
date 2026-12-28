//! Petualangan acak dengan tier hasil: jackpot peti naga, menang besar,
//! menang biasa, temuan/kabur selamat, atau disergap monster.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::{Map, Value};

use crate::rpg::heal::{
    MAX_KOIN, apply_exp, coalesce, inventory_map, or_default, roll_incl, roll_percent, rpg_int,
    rpg_map,
};
use crate::tools::kalkulatormbg::thousands_id;

const LOCATIONS: [&str; 12] = [
    "🌲 Hutan Gelap",
    "🏔️ Gunung Es Abadi",
    "🏜️ Padang Pasir Kematian",
    "🌋 Gunung Berapi",
    "🏰 Kastil Tua Berhantu",
    "🌊 Pantai Misterius",
    "🕳️ Gua Kristal",
    "🏝️ Pulau Terlarang",
    "🌌 Menara Bintang",
    "🐉 Sarang Naga Tua",
    "🏛️ Reruntuhan Kuno",
    "🌑 Lembah Bayangan",
];

/// Item temuan saat kabur selamat — semua item existing yang bisa dijual.
const TEMUAN: [(&str, &str); 3] = [
    ("herb", "🌿 Herba"),
    ("leather", "👞 Kulit"),
    ("mysterybox", "📦 Mystery Box"),
];

fn current_health(rpg: &Map<String, Value>) -> i64 {
    or_default(rpg_int(rpg, "health"), 100)
}

#[plugin(
    name = "adventure",
    alias = ["adv", "petualangan"],
    category = "rpg",
    description = "Berpetualang untuk mendapat Exp dan hadiah",
    usage = ".adventure",
    example = ".adventure",
    cooldown = 120,
    energi = 1,
    is_group = false,
    is_private = false
)]
pub fn adventure(ctx: Ctx) -> Reply {
    let mut rpg = rpg_map(&ctx);
    let health = current_health(&rpg);

    if health < 30 {
        return Reply::text(ctx.tr_fill(
            "plugins.adventure.k06a784a12e",
            &[("p0", &format!("{}", health))],
        ));
    }

    let location = LOCATIONS[crate::common::random_index(LOCATIONS.len())];
    let persiapan = ctx.tr_fill("plugins.adventure.k3f0f9f78a6", &[("p0", location)]);
    let koin = crate::common::int_field(&ctx, "koin");
    let old_exp = or_default(ctx.user_field("exp").and_then(Value::as_i64), 0);

    // Tier hasil: jackpot 5%, besar 15%, biasa 35%, temuan 15%, kalah 30%.
    let roll = roll_percent();
    if roll < 55 {
        let (key, money_gain, exp_gain) = if roll < 5 {
            (
                "plugins.adventure.jackpot",
                roll_incl(30_000, 75_000),
                roll_incl(2_000, 4_000),
            )
        } else if roll < 20 {
            (
                "plugins.adventure.besar",
                roll_incl(12_000, 30_000),
                roll_incl(1_000, 2_500),
            )
        } else {
            (
                "plugins.adventure.kf4c2d3e1bb",
                roll_incl(2_000, 11_999),
                roll_incl(500, 2_499),
            )
        };
        let new_exp = apply_exp(&mut rpg, old_exp, exp_gain);
        let hasil = ctx.tr_fill(
            key,
            &[
                ("p0", location),
                ("p1", &thousands_id(money_gain as f64).to_string()),
                ("p2", &thousands_id(exp_gain as f64).to_string()),
            ],
        );
        return Reply::sequence_text([persiapan, hasil]).with_mutation(Mutation::SetUser {
            jid: ctx.sender.clone(),
            data: serde_json::json!({ "koin": (koin + money_gain).min(MAX_KOIN), "exp": new_exp, "rpg": rpg }),
        });
    }

    if roll < 70 {
        // Kabur selamat sambil bawa temuan: HP utuh, koin+exp kecil, +1 item.
        let money_gain = roll_incl(500, 2_000);
        let exp_gain = roll_incl(200, 600);
        let (item, item_name) = TEMUAN[crate::common::random_index(TEMUAN.len())];
        let mut inv = inventory_map(&ctx);
        let have = coalesce(inv.get(item).and_then(Value::as_i64), 0);
        inv.insert(item.to_string(), serde_json::json!(have + 1));
        let new_exp = apply_exp(&mut rpg, old_exp, exp_gain);
        let hasil = ctx.tr_fill(
            "plugins.adventure.temuan",
            &[
                ("p0", location),
                ("p1", item_name),
                ("p2", &thousands_id(money_gain as f64).to_string()),
                ("p3", &thousands_id(exp_gain as f64).to_string()),
            ],
        );
        return Reply::sequence_text([persiapan, hasil]).with_mutation(Mutation::SetUser {
            jid: ctx.sender.clone(),
            data: serde_json::json!({ "koin": (koin + money_gain).min(MAX_KOIN), "exp": new_exp, "inventory": inv, "rpg": rpg }),
        });
    }

    let health_loss = roll_incl(10, 39);
    let left = (health - health_loss).max(0);
    rpg.insert("health".into(), serde_json::json!(left));

    let mut msg = ctx.tr_fill(
        "plugins.adventure.k83e2552be6",
        &[
            ("p0", location),
            ("p1", &format!("{}", health_loss)),
            ("p2", &format!("{}", left)),
        ],
    );

    let exp_after = if left <= 0 {
        msg.push_str(
            "💀 *KAMU MATI!*\n\
             Yaampun kak... Kamu tewas di tempat. EXP kamu kena penalti 50% nih. 💔🥀",
        );
        Some(old_exp / 2)
    } else {
        msg.push_str(
            "Untung kamu masih sempet kabur kak! Mending istirahat dulu buat ngeheal ya! 🏃💨",
        );
        None
    };

    let data = match exp_after {
        Some(exp) => serde_json::json!({ "exp": exp, "rpg": rpg }),
        None => serde_json::json!({ "rpg": rpg }),
    };
    Reply::sequence_text([persiapan, msg]).with_mutation(Mutation::SetUser {
        jid: ctx.sender.clone(),
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(user: Value) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "adventure".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            user_data: user,
            ..Default::default()
        };
        (oktz_plugin_api::find("adventure").unwrap().handler)(ctx)
    }

    /// Teks balasan TERAKHIR — pesan hasil. mengirim satu
    /// pesan lagi sebelum jeda, jadi `Reply::Sequence` berisi dua teks.
    fn text_of(r: &Reply) -> String {
        let semua = crate::rpg::heal::reply_texts(r);
        assert!(!semua.is_empty(), "harus ada teks");
        semua[semua.len() - 1].clone()
    }

    /// Semua teks balasan, urut.
    fn semua_teks(r: &Reply) -> Vec<String> {
        crate::rpg::heal::reply_texts(r)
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
        let p = oktz_plugin_api::find("adventure").unwrap();
        assert_eq!(p.meta.name, "adventure");
        assert_eq!(p.meta.alias, ["adv", "petualangan"]);
        assert_eq!(p.meta.category, "rpg");
        assert_eq!(
            p.meta.description,
            "Berpetualang untuk mendapat Exp dan hadiah"
        );
        assert_eq!(p.meta.usage, ".adventure");
        assert_eq!(p.meta.example, ".adventure");
        assert_eq!(p.meta.cooldown, 120);
        assert_eq!(p.meta.energi, 1);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["adv", "petualangan"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "adventure");
        }
    }

    #[test]
    fn a_weak_body_is_turned_away_without_writing_anything() {
        for health in [1, 10, 29] {
            let r = run(serde_json::json!({ "rpg": { "health": health }, "koin": 100 }));
            let t = text_of(&r);
            assert!(
                t.starts_with("Aduh kak, HP kamu sekarat"),
                "health {health}: {t}"
            );
            assert!(t.contains(&format!("sisa *{health} HP*")), "{t}");
            assert!(r.mutations().is_empty(), "health {health}");
        }
    }

    /// `health < 30` — ambangnya strict, jadi 30 tetap boleh petualang.
    #[test]
    fn the_threshold_is_exactly_thirty() {
        let mut went_through = false;
        for _ in 0..200 {
            let r = run(serde_json::json!({ "rpg": { "health": 30 }, "koin": 0 }));
            if !text_of(&r).starts_with("Aduh kak, HP kamu sekarat") {
                went_through = true;
                assert_eq!(r.mutations().len(), 1);
            }
        }
        assert!(went_through, "health 30 harus lolos ambang");
    }

    #[test]
    fn an_absent_health_reads_as_one_hundred_and_is_never_blocked() {
        for user in [
            serde_json::json!(null),
            serde_json::json!({}),
            serde_json::json!({ "rpg": null }),
        ] {
            let r = run(user.clone());
            assert!(
                !text_of(&r).starts_with("Aduh kak, HP kamu sekarat"),
                "input {user}"
            );
        }
    }

    #[test]
    fn a_win_pays_coins_and_exp_and_leaves_health_alone() {
        let mut won = false;
        for _ in 0..400 {
            let r = run(serde_json::json!({ "rpg": { "health": 100 }, "koin": 500, "exp": 0 }));
            let t = text_of(&r);
            if !t.starts_with("🗡️ *PETUALANGAN BERHASIL!!*") {
                continue;
            }
            won = true;
            let data = write_of(&r);
            assert_eq!(
                data["rpg"],
                serde_json::json!({ "health": 100 }),
                "k menang tak boleh dikurangi HP"
            );
            let gained_koin = data["koin"].as_i64().unwrap() - 500;
            let gained_exp = data["exp"].as_i64().unwrap();
            assert!(
                (2_000..=11_999).contains(&gained_koin),
                "koin {gained_koin}"
            );
            assert!((500..=2_499).contains(&gained_exp), "exp {gained_exp}");
            assert!(
                t.contains(&format!("+Rp {}", thousands_id(gained_koin as f64))),
                "{t}"
            );
            assert!(
                t.contains(&format!("*+{}*", thousands_id(gained_exp as f64))),
                "{t}"
            );
        }
        assert!(won, "dalam 400 percobaan harus ada yang menang");
    }

    #[test]
    fn a_loss_without_death_only_costs_hp_and_keeps_exp() {
        let mut lost = false;
        for _ in 0..400 {
            let r = run(serde_json::json!({ "rpg": { "health": 60 }, "koin": 500, "exp": 900 }));
            let t = text_of(&r);
            if !t.starts_with("☠️ *DISERGAP MONSTER!!*") {
                continue;
            }
            let data = write_of(&r);
            let left = data["rpg"]["health"].as_i64().unwrap();
            assert!((21..=50).contains(&left), "sisa HP {left}");
            lost = true;
            assert!(
                data.get("exp").is_none(),
                "exp hanya ditulis kalau mati: {data}"
            );
            assert!(t.contains("sempet kabur"), "{t}");
        }
        assert!(lost, "dalam 400 percobaan harus ada kalah tanpa mati");
    }

    #[test]
    fn dying_clamps_health_to_zero_and_halves_the_exp() {
        let mut died = false;
        for _ in 0..400 {
            let r = run(serde_json::json!({ "rpg": { "health": 30 }, "koin": 7, "exp": 901 }));
            let t = text_of(&r);
            if !t.contains("💀 *KAMU MATI!*") {
                continue;
            }
            died = true;
            let data = write_of(&r);
            assert_eq!(data["rpg"]["health"], serde_json::json!(0));
            assert_eq!(
                data["exp"],
                serde_json::json!(450),
                "pembagian bulat 901 / 2, bukan 451"
            );
            assert!(
                data.get("koin").is_none(),
                "kalah tak menulis koin sama sekali"
            );
        }
        assert!(died, "dalam 400 percobaan harus ada yang mati");
    }

    #[test]
    fn the_location_is_always_one_of_the_twelve() {
        for _ in 0..200 {
            let r = run(serde_json::json!({ "rpg": { "health": 100 } }));
            let t = text_of(&r);
            assert!(
                LOCATIONS
                    .iter()
                    .any(|loc| t.contains(&format!("📍 Lokasi: *{loc}*"))),
                "lokasi di luar tabel: {t}"
            );
        }
    }

    /// Pesan sebelum jeda dan teks hasil harus persis
    #[test]
    fn output_matches_expected() {
        for _ in 0..400 {
            let r = run(serde_json::json!({ "rpg": { "health": 100 }, "koin": 0, "exp": 0 }));
            let semua = semua_teks(&r);
            assert_eq!(semua.len(), 2, "dua pesan: {semua:?}");
            assert!(
                semua[0].starts_with("Mengepak ransel dan menyalakan obor... Memasuki *"),
                "{}",
                semua[0]
            );
            assert!(semua[0].ends_with("... ⚔️🗺️\nHati-hati ya kak, auranya lumayan mencekam!"));
            let hasil = &semua[1];
            assert!(
                hasil.starts_with("🗡️ *PETUALANGAN BERHASIL!!* 🗡️")
                    || hasil.starts_with("☠️ *DISERGAP MONSTER!!* ☠️")
                    || hasil.starts_with("🐉 *JACKPOT PETI NAGA!!* 🐉")
                    || hasil.starts_with("🏆 *MENANG BESAR!!* 🏆")
                    || hasil.starts_with("🍀 *KABUR SAMBIL BAWA TEMUAN!* 🍀"),
                "{hasil}"
            );
        }
    }

    #[test]
    fn kalimat_kematian_matches_expected() {
        for _ in 0..600 {
            let r = run(serde_json::json!({ "rpg": { "health": 30 }, "koin": 7, "exp": 901 }));
            let t = text_of(&r);
            if !t.contains("💀 *KAMU MATI!*") {
                continue;
            }
            assert!(
                t.ends_with(
                    "💀 *KAMU MATI!*\nYaampun kak... Kamu tewas di tempat. \
                     EXP kamu kena penalti 50% nih. 💔🥀"
                ),
                "{t}"
            );
            return;
        }
        panic!("tidak pernah mati dalam 600 percobaan");
    }

    #[test]
    fn every_tier_appears_with_rewards_inside_its_band() {
        let (mut jackpot, mut besar, mut temuan) = (0, 0, 0);
        for _ in 0..4000 {
            let r = run(serde_json::json!({ "rpg": { "health": 100 }, "koin": 0, "exp": 0 }));
            let t = text_of(&r);
            let data = write_of(&r);
            if t.starts_with("🐉 *JACKPOT") {
                jackpot += 1;
                let k = data["koin"].as_i64().unwrap();
                assert!((30_000..=75_000).contains(&k), "jackpot {k}");
            } else if t.starts_with("🏆 *MENANG BESAR") {
                besar += 1;
                let k = data["koin"].as_i64().unwrap();
                assert!((12_000..=30_000).contains(&k), "besar {k}");
            } else if t.starts_with("🍀 *KABUR") {
                temuan += 1;
                let k = data["koin"].as_i64().unwrap();
                assert!((500..=2_000).contains(&k), "temuan {k}");
                let inv = data["inventory"].as_object().unwrap();
                assert_eq!(inv.len(), 1);
                assert!(TEMUAN.iter().any(|(item, _)| inv.contains_key(*item)));
                assert_eq!(data["rpg"]["health"], serde_json::json!(100));
            }
        }
        assert!(
            jackpot > 0 && besar > 0 && temuan > 0,
            "{jackpot}/{besar}/{temuan}"
        );
    }
}
