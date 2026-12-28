//! Mancing: 18 varian tangkapan berbobot per-1000.
//!
//! Yang biasa ketangkep banyak (3-5 ekor), yang paling langka cuma 1.
//! Bobot total tepat 1000 — dulu tabel berhenti di 50 dan sisanya jatuh
//! ke paus, jadi paus keluar ~51% tiap lemparan.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::Value;

use crate::rpg::heal::{
    MAX_KOIN, apply_exp, coalesce, inventory_map, or_default, roll_incl, roll_percent, rpg_int,
    rpg_map,
};
use crate::tools::kalkulatormbg::thousands_id;

const STAMINA_COST: i64 = 15;
const BONUS_PERCENT: i64 = 15;

/// `DROPS` — `(item, bobot per-1000, nama, exp per ekor, qty min, qty max)`,
/// urut dari yang paling sering ke paling langka.
pub(crate) const DROPS: [(&str, u32, &str, i64, i64, i64); 18] = [
    ("fish", 220, "🐟 Ikan", 75, 3, 5),
    ("tropical", 140, "🐠 Ikan Tropis", 100, 3, 5),
    ("prawn", 110, "🦐 Udang", 120, 3, 5),
    ("shell", 100, "🐚 Kerang", 90, 3, 5),
    ("trash", 80, "🗑️ Sampah", 10, 1, 2),
    ("crab", 80, "🦀 Kepiting", 180, 2, 4),
    ("squid", 70, "🦑 Cumi-cumi", 240, 2, 3),
    ("jellyfish", 50, "🪼 Ubur-ubur", 270, 2, 3),
    ("puffer", 40, "🐡 Ikan Buntal", 450, 1, 2),
    ("octopus", 35, "🐙 Gurita", 600, 1, 2),
    ("lobster", 25, "🦞 Lobster", 900, 1, 1),
    ("coral", 18, "🪸 Karang Langka", 1000, 1, 1),
    ("seascorpion", 12, "🦂 Kalajengking Laut", 1200, 1, 1),
    ("seal", 8, "🦭 Anjing Laut", 1500, 1, 1),
    ("dolphin", 6, "🐬 Lumba-lumba", 2000, 1, 1),
    ("shark", 4, "🦈 Hiu", 2500, 1, 1),
    ("whale", 1, "🐳 Paus", 4000, 1, 1),
    ("bluewhale", 1, "🐋 Paus Biru", 5000, 1, 1),
];

/// Baris drop untuk `roll` di `[0, 1000)`, kumulatif menurut bobot.
fn pick(roll: u32) -> &'static (&'static str, u32, &'static str, i64, i64, i64) {
    let mut acc = 0u32;
    for drop in &DROPS {
        acc += drop.1;
        if roll < acc {
            return drop;
        }
    }
    &DROPS[DROPS.len() - 1]
}

#[plugin(
    name = "fishing",
    alias = ["rpgfish", "mancing"],
    category = "rpg",
    description = "Memancing untuk mendapatkan ikan (RPG)",
    usage = ".fishing",
    example = ".fishing",
    cooldown = 60,
    energi = 1,
    is_group = false,
    is_private = false
)]
pub fn fishing(ctx: Ctx) -> Reply {
    let mut rpg = rpg_map(&ctx);
    let mut inv = inventory_map(&ctx);

    let stamina = coalesce(rpg_int(&rpg, "stamina"), 100);
    if stamina < STAMINA_COST {
        return Reply::text(ctx.tr_fill(
            "plugins.fishing.k920bfaf22b",
            &[
                ("p0", &format!("{}", STAMINA_COST)),
                ("p1", &format!("{}", stamina)),
            ],
        ));
    }
    rpg.insert("stamina".into(), serde_json::json!(stamina - STAMINA_COST));

    let (item, _weight, name, exp_per, qty_min, qty_max) = *pick(crate::common::roll(1000));
    let qty = roll_incl(qty_min, qty_max);
    let exp_reward = exp_per * qty;
    let have = coalesce(inv.get(item).and_then(Value::as_i64), 0);
    inv.insert(item.to_string(), serde_json::json!(have + qty));

    // Bonus peti kecil yang ikut nyangkut di kail.
    let bonus = if roll_percent() < BONUS_PERCENT {
        roll_incl(3_000, 10_000)
    } else {
        0
    };

    let old_exp = or_default(ctx.user_field("exp").and_then(Value::as_i64), 0);
    let new_exp = apply_exp(&mut rpg, old_exp, exp_reward);

    let label = format!("{name} x{qty}");
    let mut catch_line = if item == "trash" {
        ctx.tr_fill(
            "plugins.fishing.k2c898c9f4e",
            &[("p0", &label), ("p1", &format!("{}", exp_reward))],
        )
    } else {
        ctx.tr_fill(
            "plugins.fishing.kbbb5c4440d",
            &[("p0", &label), ("p1", &format!("{}", exp_reward))],
        )
    };
    if bonus > 0 {
        catch_line += &ctx.tr_fill(
            "plugins.fishing.bonus",
            &[("p0", &thousands_id(bonus as f64).to_string())],
        );
    }

    let mut data = serde_json::json!({ "inventory": inv, "exp": new_exp, "rpg": rpg });
    if bonus > 0 {
        data["koin"] =
            serde_json::json!((crate::common::int_field(&ctx, "koin") + bonus).min(MAX_KOIN));
    }

    Reply::sequence_text([
        "Melempar kail ke air yang tenang... 🌊🎣\n\
         Sssttt, jangan berisik biar ikannya makan umpan! 🤫👀"
            .to_string(),
        ctx.tr_fill(
            "plugins.fishing.k666d3cffd3",
            &[
                ("p0", &catch_line.to_string()),
                ("p1", &format!("{}", STAMINA_COST)),
            ],
        ),
    ])
    .with_mutation(Mutation::SetUser {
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
            command: "fishing".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            user_data: user,
            ..Default::default()
        };
        (oktz_plugin_api::find("fishing").unwrap().handler)(ctx)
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
        let p = oktz_plugin_api::find("fishing").unwrap();
        assert_eq!(p.meta.name, "fishing");
        assert_eq!(p.meta.alias, ["rpgfish", "mancing"]);
        assert_eq!(p.meta.category, "rpg");
        assert_eq!(p.meta.description, "Memancing untuk mendapatkan ikan (RPG)");
        assert_eq!(p.meta.usage, ".fishing");
        assert_eq!(p.meta.example, ".fishing");
        assert_eq!(p.meta.cooldown, 60);
        assert_eq!(p.meta.energi, 1);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["rpgfish", "mancing"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "fishing");
        }
    }

    #[test]
    fn not_enough_stamina_costs_nothing() {
        for stamina in [1, 14] {
            let r = run(serde_json::json!({ "rpg": { "stamina": stamina } }));
            let t = text_of(&r);
            assert!(
                t.starts_with("Aduh kak, stamina kamu abis"),
                "stamina {stamina}: {t}"
            );
            assert!(t.contains(&format!("sisa *{stamina}*")), "{t}");
            assert!(r.mutations().is_empty(), "stamina {stamina}");
        }
    }

    #[test]
    fn drop_weights_sum_to_one_thousand_so_nothing_falls_through() {
        assert_eq!(DROPS.len(), 18);
        assert_eq!(DROPS.iter().map(|d| d.1).sum::<u32>(), 1000);
        // Dua yang paling langka: bobot 1/1000 dan cuma 1 ekor.
        assert_eq!(DROPS[16].0, "whale");
        assert_eq!(DROPS[17].0, "bluewhale");
        for d in &DROPS[16..] {
            assert_eq!(d.1, 1, "{} harus bobot 1", d.0);
            assert_eq!((d.4, d.5), (1, 1), "{} cuma 1 ekor", d.0);
        }
        // Yang biasa-biasa saja: 3-5 ekor sekali tangkep.
        for d in &DROPS[..4] {
            assert_eq!((d.4, d.5), (3, 5), "{} harus 3-5 ekor", d.0);
        }
    }

    #[test]
    fn pick_maps_every_roll_boundary_to_the_right_drop() {
        assert_eq!(pick(0).0, "fish");
        assert_eq!(pick(219).0, "fish");
        assert_eq!(pick(220).0, "tropical");
        assert_eq!(pick(997).0, "shark");
        assert_eq!(pick(998).0, "whale");
        assert_eq!(pick(999).0, "bluewhale");
    }

    #[test]
    fn every_cast_lands_the_catch_in_the_bag_and_pays_its_exp() {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..900 {
            let r = run(serde_json::json!({ "rpg": { "stamina": 100 }, "exp": 0 }));
            let t = text_of(&r);
            assert!(t.starts_with("HAPPP! Kailnya ditarik!"), "{t}");
            let data = write_of(&r);
            let inv = data["inventory"].as_object().unwrap().clone();
            assert_eq!(inv.len(), 1, "tepat satu item per lemparan: {data}");
            let (item, qty) = inv.iter().next().unwrap();
            let qty = qty.as_i64().unwrap();
            let exp = data["exp"].as_i64().unwrap();
            let row = DROPS
                .iter()
                .find(|(i, ..)| i == item)
                .expect("item di luar tabel");
            assert!(
                (row.4..=row.5).contains(&qty),
                "qty {qty} di luar {}..={} untuk {item}",
                row.4,
                row.5
            );
            assert_eq!(exp, row.3 * qty);
            assert!(t.contains(&format!("x{qty}")), "qty harus tampil: {t}");
            assert!(t.contains(&format!("*+{exp} EXP*")), "{t}");
            assert_eq!(data["rpg"]["stamina"], serde_json::json!(85));
            seen.insert(item.to_string());
        }
        assert!(seen.len() >= 8, "hanya terlihat {seen:?}");
    }

    #[test]
    fn trash_gets_its_own_sarcastic_line() {
        let mut trash = false;
        for _ in 0..900 {
            let r = run(serde_json::json!({ "rpg": { "stamina": 100 }, "exp": 0 }));
            if !text_of(&r).contains("🤢") {
                continue;
            }
            trash = true;
            assert!(text_of(&r).contains("🗑️ Sampah"), "{}", text_of(&r));
            assert!(
                text_of(&r).contains("pengalaman buang sampah"),
                "{}",
                text_of(&r)
            );
            let exp = write_of(&r)["exp"].as_i64().unwrap();
            assert!(
                (10..=20).contains(&exp) && exp % 10 == 0,
                "exp sampah {exp}"
            );
        }
        assert!(trash, "dalam 900 percobaan harus ada sampah");
    }

    #[test]
    fn a_non_trash_catch_is_celebrated_instead() {
        let mut good = false;
        for _ in 0..900 {
            let r = run(serde_json::json!({ "rpg": { "stamina": 100 }, "exp": 0 }));
            let t = text_of(&r);
            if t.contains("🎉✨") {
                good = true;
                assert!(!t.contains("🤢"), "{t}");
            }
        }
        assert!(good, "dalam 900 percobaan harus ada tangkapan bagus");
    }

    #[test]
    fn a_zero_stamina_blocks_fishing() {
        let r = run(serde_json::json!({ "rpg": { "stamina": 0 } }));
        let t = text_of(&r);
        assert!(t.starts_with("Aduh kak, stamina kamu abis"), "{t}");
        assert!(t.contains("sisa *0*"), "{t}");
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn an_existing_stack_grows_instead_of_being_replaced() {
        for _ in 0..900 {
            let r =
                run(serde_json::json!({ "rpg": { "stamina": 100 }, "inventory": { "fish": 4 } }));
            let inv = write_of(&r)["inventory"].as_object().unwrap().clone();
            // `fish` bawaan 4 jadi 7..=9 kalau yang tertangkap ikan (3-5 ekor),
            // kalau tidak ia tetap 4 dan satu item lain yang bertambah.
            match inv.get("fish").and_then(Value::as_i64) {
                Some(q) if (7..=9).contains(&q) => {
                    assert_eq!(inv.len(), 1, "4 + tangkapan, tak ada item lain: {inv:?}")
                }
                Some(4) => {
                    let (item, qty) = inv
                        .iter()
                        .find(|(k, _)| k.as_str() != "fish")
                        .expect("ikan lama + satu tangkapan baru");
                    let row = DROPS.iter().find(|d| d.0 == item).unwrap();
                    let qty = qty.as_i64().unwrap();
                    assert!((row.4..=row.5).contains(&qty), "qty {qty} untuk {item}");
                }
                other => panic!("fish di luar dugaan: {other:?} — {inv:?}"),
            }
        }
    }

    #[test]
    fn the_small_chest_bonus_sometimes_adds_coins() {
        let mut bonused = 0;
        for _ in 0..900 {
            let r = run(serde_json::json!({ "rpg": { "stamina": 100 }, "koin": 0, "exp": 0 }));
            let data = write_of(&r);
            if let Some(koin) = data.get("koin").and_then(Value::as_i64) {
                bonused += 1;
                assert!((3_000..=10_000).contains(&koin), "bonus {koin}");
                assert!(text_of(&r).contains("peti kecil"), "{}", text_of(&r));
            }
        }
        assert!(bonused > 0, "bonus 15% harus muncul dalam 900 lemparan");
    }
}
