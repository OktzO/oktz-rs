//! Narik ojek: 16 provider/kelas berbobot, dari bike murah sampai luxury.
//!
//! Event acak: customer cancel (kompensasi), surge hour (tarif x2),
//! dan tips bertingkat sampai tips sultan.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::Value;

use crate::common::int_field;
use crate::rpg::heal::MAX_KOIN;
use crate::rpg::jualan::{apply_exp, coalesce, or_default, roll_incl, rpg_int, rpg_map};
use crate::tools::kalkulatormbg::thousands_id;

pub(crate) const STAMINA_COST: i64 = 15;
const CANCEL_PERCENT: i64 = 5;
const SURGE_PERCENT: i64 = 8;

/// `ORDERS` — `(tipe, jarak, tarif min, tarif max, bobot)`.
/// Bobot total 1030: bike biasa paling sering, luxury paling langka.
pub(crate) const ORDERS: [(&str, &str, i64, i64, u32); 16] = [
    ("🏍️ GoRide Biasa", "3km", 12_000, 26_000, 180),
    ("🟢 GrabBike Biasa", "3km", 12_000, 26_000, 150),
    ("🟡 Maxim Bike", "3km", 10_000, 22_000, 120),
    ("🔵 inDrive Bike", "4km", 11_000, 24_000, 100),
    ("🍔 GoFood", "2km", 9_000, 22_000, 110),
    ("🍜 GrabFood", "2km", 9_000, 22_000, 90),
    ("🧡 ShopeeFood", "2km", 8_000, 20_000, 70),
    ("📦 GoSend", "5km", 12_000, 30_000, 60),
    ("📦 GrabExpress", "5km", 12_000, 30_000, 40),
    ("🛒 GoMart", "4km", 18_000, 42_000, 35),
    ("🛍️ GrabMart", "4km", 17_000, 38_000, 25),
    ("🚗 GoCar Biasa", "8km", 35_000, 80_000, 20),
    ("🚙 GrabCar Biasa", "8km", 35_000, 78_000, 15),
    ("✨🚗 GoCar Comfort", "10km", 65_000, 130_000, 8),
    ("💎🚙 GrabCar Premium", "12km", 90_000, 180_000, 5),
    ("👑🚘 GoCar Luxury", "15km", 150_000, 350_000, 2),
];

/// Baris order untuk `roll` di `[0, total bobot)`, kumulatif menurut bobot.
fn pick(roll: u32) -> &'static (&'static str, &'static str, i64, i64, u32) {
    let mut acc = 0u32;
    for order in &ORDERS {
        acc += order.4;
        if roll < acc {
            return order;
        }
    }
    &ORDERS[ORDERS.len() - 1]
}

fn total_weight() -> u32 {
    ORDERS.iter().map(|o| o.4).sum()
}

/// Tips bertingkat: 45% tidak ada, 35% kecil, 15% besar, 5% sultan.
fn roll_tips() -> i64 {
    match crate::common::roll(100) {
        0..=44 => 0,
        45..=79 => roll_incl(1_000, 5_999),
        80..=94 => roll_incl(6_000, 15_000),
        _ => roll_incl(20_000, 50_000),
    }
}

#[plugin(
    name = "ngojek",
    alias = ["ojek", "gojek", "ojol"],
    category = "rpg",
    description = "Ngojek untuk mendapat uang",
    usage = ".ngojek",
    example = ".ngojek",
    cooldown = 120,
    energi = 1,
    is_group = false,
    is_private = false
)]
pub fn ngojek(ctx: Ctx) -> Reply {
    let mut rpg = rpg_map(&ctx);
    let stamina = coalesce(rpg_int(&rpg, "stamina"), 100);
    if stamina < STAMINA_COST {
        return Reply::text(ctx.tr_fill(
            "plugins.ngojek.k078043469e",
            &[
                ("p0", &format!("{}", STAMINA_COST)),
                ("p1", &format!("{}", stamina)),
            ],
        ));
    }
    rpg.insert("stamina".into(), serde_json::json!(stamina - STAMINA_COST));

    let (kind, distance, min, max, _weight) = *pick(crate::common::roll(total_weight()));
    let old_exp = or_default(ctx.user_field("exp").and_then(Value::as_i64), 0);

    // Customer cancel di tengah jalan: cuma dapat kompensasi.
    if crate::common::roll(100) < CANCEL_PERCENT as u32 {
        let kompensasi = roll_incl(2_000, 5_000).max(min / 10);
        let exp_gain = kompensasi / 20;
        let new_exp = apply_exp(&mut rpg, old_exp, exp_gain);
        let txt = ctx.tr_fill(
            "plugins.ngojek.cancel",
            &[
                ("p0", kind),
                ("p1", &thousands_id(kompensasi as f64).to_string()),
                ("p2", &format!("{}", exp_gain)),
                ("p3", &format!("{}", STAMINA_COST)),
            ],
        );
        return Reply::text(txt).with_mutation(Mutation::SetUser {
            jid: ctx.sender.clone(),
            data: serde_json::json!({ "koin": (int_field(&ctx, "koin") + kompensasi).min(MAX_KOIN), "exp": new_exp, "rpg": rpg }),
        });
    }

    let surge = crate::common::roll(100) < SURGE_PERCENT as u32;
    let earning = roll_incl(min, max) * if surge { 2 } else { 1 };
    let tips = roll_tips();
    let total = earning + tips;

    let exp_gain = total / 20;
    let new_exp = apply_exp(&mut rpg, old_exp, exp_gain);

    let mut txt = ctx.tr_fill(
        "plugins.ngojek.k31dbf49e32",
        &[
            ("p0", kind),
            ("p1", &thousands_id(earning as f64).to_string()),
        ],
    );
    txt += &ctx.tr_fill("plugins.ngojek.jarak", &[("p0", distance)]);
    if surge {
        txt += &ctx.tr_fill("plugins.ngojek.surge", &[]);
    }
    if tips > 0 {
        txt += &ctx.tr_fill(
            "plugins.ngojek.k3ed2e079fd",
            &[("p0", &thousands_id(tips as f64).to_string())],
        );
    }
    txt += &ctx.tr_fill(
        "plugins.ngojek.k433949eba3",
        &[
            ("p0", &format!("{}", exp_gain)),
            ("p1", &format!("{}", STAMINA_COST)),
        ],
    );

    Reply::text(txt)
        .with_reaction("✅")
        .with_mutation(Mutation::SetUser {
            jid: ctx.sender.clone(),
            data: serde_json::json!({ "koin": (int_field(&ctx, "koin") + total).min(MAX_KOIN), "exp": new_exp, "rpg": rpg }),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENDER: &str = "628111@s.whatsapp.net";

    fn run(user: Value) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "ngojek".into(),
            sender: SENDER.into(),
            chat: SENDER.into(),
            user_data: user,
            ..Default::default()
        };
        (oktz_plugin_api::find("ngojek").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn written(r: &Reply) -> &Value {
        assert_eq!(r.mutations().len(), 1);
        match &r.mutations()[0] {
            Mutation::SetUser { jid, data } => {
                assert_eq!(jid, SENDER);
                data
            }
            other => panic!("harus SetUser, dapat {other:?}"),
        }
    }

    #[test]
    fn registers_with_expected_config() {
        let p = oktz_plugin_api::find("ngojek").unwrap();
        assert_eq!(p.meta.name, "ngojek");
        assert_eq!(p.meta.alias, ["ojek", "gojek", "ojol"]);
        assert_eq!(p.meta.category, "rpg");
        assert_eq!(p.meta.description, "Ngojek untuk mendapat uang");
        assert_eq!(p.meta.usage, ".ngojek");
        assert_eq!(p.meta.example, ".ngojek");
        assert_eq!(p.meta.cooldown, 120);
        assert_eq!(p.meta.energi, 1);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_admin);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["ojek", "gojek", "ojol"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "ngojek");
        }
    }

    #[test]
    fn a_hot_engine_ends_the_shift() {
        let r = run(serde_json::json!({"rpg": {"stamina": 14}}));
        let t = text_of(&r);
        assert!(t.starts_with("Mesin motornya udah panas banget kak"), "{t}");
        assert!(t.contains("sisa stamina kamu *14* doang"), "{t}");
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn every_ride_costs_fifteen_stamina() {
        for _ in 0..300 {
            let r = run(serde_json::json!({"rpg": {"stamina": 100}, "koin": 0, "exp": 0}));
            // 85 = 100-15; order luxury/surge bisa naik level dan stamina terisi ke max.
            let stamina = written(&r)["rpg"]["stamina"].as_i64().unwrap();
            assert!(stamina == 85 || stamina >= 105, "stamina {stamina}");
        }
    }

    #[test]
    fn the_fare_stays_inside_the_band_of_the_printed_order_type() {
        let mut seen = [false; 16];
        for _ in 0..20000 {
            let r = run(serde_json::json!({"rpg": {"stamina": 100}, "koin": 0, "exp": 0}));
            let t = text_of(&r);
            if t.contains("ORDERAN DI-CANCEL") {
                continue;
            }
            let (_, _, min, max, _) = ORDERS
                .iter()
                .find(|(kind, ..)| t.contains(&format!("📱 Tipe: *{kind}*")))
                .copied()
                .unwrap_or_else(|| panic!("tipe order tak dikenal: {t}"));
            let fare = fare_of(t);
            // Tarif tampil sudah termasuk surge x2 bila ada.
            assert!(
                (min..=max).contains(&fare) || (min * 2..=max * 2).contains(&fare),
                "{t}"
            );
            for (i, (kind, ..)) in ORDERS.iter().enumerate() {
                seen[i] |= t.contains(&format!("📱 Tipe: *{kind}*"));
            }
        }
        assert!(
            seen.iter().filter(|s| **s).count() >= 14,
            "hampir semua provider harus muncul: {seen:?}"
        );
    }

    #[test]
    fn order_weights_sum_and_luxury_is_the_rarest_highest() {
        assert_eq!(ORDERS.len(), 16);
        assert_eq!(total_weight(), 1030);
        let luxury = ORDERS[15];
        assert!(luxury.0.contains("Luxury"));
        assert_eq!(luxury.4, 2, "luxury paling langka");
        assert!(ORDERS.iter().all(|o| o.3 <= luxury.3));
        assert_eq!(pick(0).0, ORDERS[0].0);
        assert_eq!(pick(1029).0, luxury.0);
        assert_eq!(pick(1027).0, ORDERS[14].0);
    }

    #[test]
    fn the_tip_line_is_the_only_thing_that_separates_the_payout_from_the_fare() {
        let mut with = 0;
        let mut without = 0;
        for _ in 0..3000 {
            let r = run(serde_json::json!({"rpg": {"stamina": 100}, "koin": 0, "exp": 0}));
            let t = text_of(&r);
            let koin = written(&r)["koin"].as_i64().unwrap();
            assert_eq!(written(&r)["exp"], serde_json::json!(koin / 20), "{t}");
            if t.contains("ORDERAN DI-CANCEL") {
                assert!((2_000..=15_000).contains(&koin), "kompensasi: {t}");
            } else if t.contains("Tips Customer") {
                with += 1;
                assert!(
                    (fare_of(t) + 1000..=fare_of(t) + 50_000).contains(&koin),
                    "{t}"
                );
            } else {
                without += 1;
                assert_eq!(koin, fare_of(t), "tanpa tip total = tarif: {t}");
            }
        }
        assert!(with > 0 && without > 0, "{with}/{without}");
    }

    fn fare_of(t: &str) -> i64 {
        t.split("💵 Tarif: *+Rp ")
            .nth(1)
            .and_then(|s| s.split('*').next())
            .and_then(|s| s.replace('.', "").parse().ok())
            .unwrap_or_else(|| panic!("tidak ada tarif di: {t}"))
    }

    #[test]
    fn cancel_surge_and_sultan_tips_all_appear() {
        let (mut cancel, mut surge, mut sultan) = (0, 0, 0);
        for _ in 0..20000 {
            let r = run(serde_json::json!({"rpg": {"stamina": 100}, "koin": 0, "exp": 0}));
            let t = text_of(&r);
            if t.contains("ORDERAN DI-CANCEL") {
                cancel += 1;
            }
            if t.contains("SURGE") {
                surge += 1;
            }
            if t.contains("Tips Customer") {
                let koin = written(&r)["koin"].as_i64().unwrap();
                if koin - fare_of(t) >= 20_000 {
                    sultan += 1;
                }
            }
        }
        assert!(
            cancel > 0 && surge > 0 && sultan > 0,
            "{cancel}/{surge}/{sultan}"
        );
    }
}
