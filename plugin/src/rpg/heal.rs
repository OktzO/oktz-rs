//! Istirahat gratis untuk memulihkan HP + stamina.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::{Map, Value};

/// `MAX_EXP`.
pub(crate) const MAX_EXP: i64 = 9_000_000_000;

pub(crate) const MAX_KOIN: i64 = 9_000_000_000_000;

pub(crate) fn math_random() -> f64 {
    use rand::RngExt as _;
    rand::rng().random_range(0.0..1.0)
}

pub(crate) fn roll_incl(min: i64, max: i64) -> i64 {
    min + crate::common::roll((max - min + 1) as u32) as i64
}

pub(crate) fn rpg_map(ctx: &Ctx) -> Map<String, Value> {
    ctx.user_field("rpg")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn inventory_map(ctx: &Ctx) -> Map<String, Value> {
    ctx.user_field("inventory")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// Field numerik di dalam objek `rpg`.
pub(crate) fn rpg_int(rpg: &Map<String, Value>, key: &str) -> Option<i64> {
    rpg.get(key).and_then(Value::as_i64)
}

/// Nilai tersimpan dipakai apa adanya; `d` hanya untuk field yang hilang.
pub(crate) fn or_default(v: Option<i64>, d: i64) -> i64 {
    v.unwrap_or(d)
}

/// Alias [`or_default`] untuk pembacaan field opsional.
pub(crate) fn coalesce(v: Option<i64>, d: i64) -> i64 {
    or_default(v, d)
}

pub(crate) fn thousands_en(n: i64) -> String {
    crate::tools::kalkulatormbg::thousands_id(n as f64).replace('.', ",")
}

pub(crate) fn exp_gain_only(old_exp: i64, gain: i64) -> i64 {
    if old_exp == -1 {
        -1
    } else {
        (old_exp + gain).clamp(0, MAX_EXP)
    }
}

pub(crate) fn apply_exp(rpg: &mut Map<String, Value>, old_exp: i64, gain: i64) -> i64 {
    let new_exp = exp_gain_only(old_exp, gain);
    let old_level = crate::user::exp::calculate_level(old_exp);
    let new_level = crate::user::exp::calculate_level(new_exp);
    if new_level > old_level {
        let max_health = 100 + (new_level - 1) * 10;
        let max_mana = 100 + (new_level - 1) * 5;
        let max_stamina = 100 + (new_level - 1) * 5;
        rpg.insert("level".into(), serde_json::json!(new_level));
        rpg.insert("maxHealth".into(), serde_json::json!(max_health));
        rpg.insert("maxMana".into(), serde_json::json!(max_mana));
        rpg.insert("maxStamina".into(), serde_json::json!(max_stamina));
        rpg.insert("health".into(), serde_json::json!(max_health));
        rpg.insert("mana".into(), serde_json::json!(max_mana));
        rpg.insert("stamina".into(), serde_json::json!(max_stamina));
    }
    new_exp
}

/// Level user dari field level atas; default 1 bila belum ada.
pub(crate) fn user_level(ctx: &Ctx) -> i64 {
    or_default(ctx.user_field("level").and_then(Value::as_i64), 1)
}

///
/// `Ctx` hanya membawa data sender; user lain hanya ada di roster grup
/// (`ctx.roster.participants[].data`). Di luar situ — termasuk private chat,
/// tempat roster selalu kosong — hasilnya `None`, sama seperti row yang tidak
/// pernah ada di store.
pub(crate) fn other_user<'a>(ctx: &'a Ctx, jid: &str) -> Option<&'a Value> {
    ctx.roster
        .find(jid)
        .map(|p| &p.data)
        .filter(|data| !data.is_null())
}

/// Seperti [`other_user`], tetapi membaca store terbaru dulu (bukan roster basi).
pub(crate) fn other_user_owned(ctx: &Ctx, jid: &str) -> Option<Value> {
    if let Some(v) = ctx.user_entry(jid).filter(Value::is_object) {
        return Some(v);
    }
    other_user(ctx, jid).cloned()
}

#[allow(dead_code)] // dipakai plugin rpg lain di batch ini
pub(crate) fn other_rpg_int(ctx: &Ctx, jid: &str, key: &str) -> i64 {
    other_user(ctx, jid)
        .and_then(|u| u.get("rpg"))
        .and_then(|r| r.get(key))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

pub(crate) fn roll_percent() -> i64 {
    crate::common::roll(100) as i64
}

pub(crate) fn random_rare_frame() -> &'static str {
    const FRAMES: [&str; 5] = ["🎰", "💫", "✨", "🌟", "💥"];
    FRAMES[crate::common::random_index(FRAMES.len())]
}

///
/// `thousands_id` di `tools::kalkulatormbg` memakai `abs()`, jadi angka
/// negatif kehilangan tanda minus; helper ini menutup celah itu.
#[allow(dead_code)] // dipakai plugin rpg lain di batch ini
pub(crate) fn idr(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    if n < 0 {
        out.insert(0, '-');
    }
    out
}

#[allow(dead_code)] // dipakai plugin rpg lain di batch ini
pub(crate) fn preview_caption(ctx: &Ctx, text: &str) -> String {
    format!("{} {}", ctx.config().info.website, text)
}

/// Semua teks balasan, urut. `Reply::Sequence` dipecah jadi beberapa teks;
/// balasan biasa cukup satu.
#[allow(dead_code)] // dipakai plugin rpg lain di batch ini
pub(crate) fn reply_texts(reply: &Reply) -> Vec<String> {
    match reply.without_mutations() {
        Reply::Sequence(list) => list.iter().flat_map(reply_texts).collect(),
        Reply::Reaction { reply: inner, .. } => reply_texts(inner),
        other => other
            .text_body()
            .map(|t| t.to_string())
            .into_iter()
            .collect(),
    }
}

#[plugin(
    name = "heal",
    alias = ["sembuh", "recover"],
    category = "rpg",
    description = "Pulihkan health dengan istirahat (gratis tapi lama)",
    usage = ".heal",
    example = ".heal",
    cooldown = 600,
    energi = 0,
    is_group = false,
    is_private = false
)]
pub fn heal(ctx: Ctx) -> Reply {
    let mut rpg = rpg_map(&ctx);

    let health = or_default(rpg_int(&rpg, "health"), 100);
    let max_health = or_default(rpg_int(&rpg, "maxHealth"), 100);
    let stamina = or_default(rpg_int(&rpg, "stamina"), 100);
    let max_stamina = or_default(rpg_int(&rpg, "maxStamina"), 100);

    if health >= max_health && stamina >= max_stamina {
        return Reply::text(
            "Eits, badan kamu masih seger bugar kak! 🏋️✨\n\
             Nggak usah istirahat dulu, mending lanjut petualang aja! 🚀",
        );
    }

    let new_health = (health + 30).min(max_health);
    let new_stamina = (stamina + 50).min(max_stamina);
    rpg.insert("health".into(), serde_json::json!(new_health));
    rpg.insert("stamina".into(), serde_json::json!(new_stamina));

    Reply::text(ctx.tr_fill(
        "plugins.heal.kbf2826fe1a",
        &[
            ("p0", &format!("{}", health)),
            ("p1", &format!("{}", new_health)),
            ("p2", &format!("{}", stamina)),
            ("p3", &format!("{}", new_stamina)),
        ],
    ))
    .with_reaction("🛌")
    .with_mutation(Mutation::SetUser {
        jid: ctx.sender.clone(),
        data: serde_json::json!({ "rpg": rpg }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(user: Value) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "heal".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            user_data: user,
            ..Default::default()
        };
        (oktz_plugin_api::find("heal").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn rpg_of(r: &Reply) -> Value {
        assert_eq!(r.mutations().len(), 1);
        match &r.mutations()[0] {
            Mutation::SetUser { jid, data } => {
                assert_eq!(jid, "628111@s.whatsapp.net");
                data["rpg"].clone()
            }
            other => panic!("harus SetUser, dapat {other:?}"),
        }
    }

    #[test]
    fn registers_with_expected_config() {
        let p = oktz_plugin_api::find("heal").unwrap();
        assert_eq!(p.meta.name, "heal");
        assert_eq!(p.meta.alias, ["sembuh", "recover"]);
        assert_eq!(p.meta.category, "rpg");
        assert_eq!(
            p.meta.description,
            "Pulihkan health dengan istirahat (gratis tapi lama)"
        );
        assert_eq!(p.meta.usage, ".heal");
        assert_eq!(p.meta.example, ".heal");
        assert_eq!(p.meta.cooldown, 600);
        assert_eq!(p.meta.energi, 0);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["sembuh", "recover"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "heal");
        }
    }

    /// `if (health >= maxHealth && stamina >= maxStamina)` — dua syarat, jadi
    /// salah satu saja belum pulih tetap boleh istirahat.
    #[test]
    fn a_body_that_is_only_half_recovered_still_gets_a_nap() {
        let r = run(serde_json::json!({"rpg": {"health": 100, "maxHealth": 100,
                                   "stamina": 20, "maxStamina": 100}}));
        assert!(text_of(&r).starts_with("Hooammm"), "{}", text_of(&r));
        assert_eq!(rpg_of(&r)["stamina"], serde_json::json!(70));
    }

    #[test]
    fn a_fully_recovered_body_is_refused_and_nothing_is_written() {
        for user in [
            serde_json::json!(null),
            serde_json::json!({}),
            serde_json::json!({"rpg": {"health": 100, "maxHealth": 100,
                           "stamina": 100, "maxStamina": 100}}),
        ] {
            let r = run(user.clone());
            assert!(
                text_of(&r).starts_with("Eits, badan kamu masih seger"),
                "input {user}"
            );
            assert!(r.mutations().is_empty(), "input {user}");
        }
    }

    #[test]
    fn recovery_is_capped_at_the_stored_maximum() {
        let r = run(serde_json::json!({"rpg": {"health": 480, "maxHealth": 500,
                                   "stamina": 90, "maxStamina": 100}}));
        let rpg = rpg_of(&r);
        assert_eq!(rpg["health"], serde_json::json!(500));
        assert_eq!(rpg["stamina"], serde_json::json!(100));
    }

    #[test]
    fn the_reply_names_the_old_and_the_new_value() {
        let r = run(serde_json::json!({"rpg": {"health": 40, "maxHealth": 100,
                                   "stamina": 30, "maxStamina": 100}}));
        let t = text_of(&r);
        assert!(t.contains("❤️ Health: 40 📈 *70*"), "{t}");
        assert!(t.contains("⚡ Stamina: 30 📈 *80*"), "{t}");
    }

    #[test]
    fn zero_valued_stats_are_healed_from_zero() {
        let r = run(serde_json::json!({"rpg": {"health": 0, "stamina": 0}}));
        let rpg = rpg_of(&r);
        assert_eq!(rpg["health"], serde_json::json!(30));
        assert_eq!(rpg["stamina"], serde_json::json!(50));
    }

    #[test]
    fn unrelated_rpg_fields_survive_the_write() {
        let r = run(
            serde_json::json!({"rpg": {"bank": 5000, "pet": {"type": "dog"},
                                   "health": 10}}),
        );
        let rpg = rpg_of(&r);
        assert_eq!(rpg["bank"], serde_json::json!(5000));
        assert_eq!(rpg["pet"], serde_json::json!({"type": "dog"}));
    }

    // - helper bersama batch ini ------------------------------------------

    #[test]
    fn apply_exp_only_rewrites_stats_when_the_level_actually_moves() {
        let mut rpg = Map::new();
        rpg.insert("stamina".into(), serde_json::json!(40));
        let same = apply_exp(&mut rpg, 0, 500);
        assert_eq!(same, 500);
        assert_eq!(rpg.len(), 1, "level belum naik -> stats tak boleh ditimpa");
        assert_eq!(rpg["stamina"], serde_json::json!(40));

        let mut rpg = Map::new();
        let crossed = apply_exp(&mut rpg, 9_000, 2_000);
        assert_eq!(crossed, 11_000);
        assert_eq!(rpg["level"], serde_json::json!(2));
        assert_eq!(rpg["maxHealth"], serde_json::json!(110));
        assert_eq!(rpg["health"], serde_json::json!(110));
        assert_eq!(rpg["maxStamina"], serde_json::json!(105));
    }

    #[test]
    fn exp_minus_one_means_unlimited_and_never_moves() {
        assert_eq!(exp_gain_only(-1, 5_000), -1);
        assert_eq!(apply_exp(&mut Map::new(), -1, 5_000), -1);
    }

    #[test]
    fn the_percent_roll_is_inclusive_on_both_ends() {
        for _ in 0..200 {
            assert!((0..=99).contains(&roll_percent()));
        }
    }

    #[test]
    fn another_user_is_only_readable_through_the_roster() {
        let ctx = Ctx {
            sender: "628111@s.whatsapp.net".into(),
            roster: oktz_plugin_api::registry::GroupRoster {
                participants: vec![oktz_plugin_api::registry::Participant {
                    jid: "628222@s.whatsapp.net".into(),
                    is_admin: false,
                    is_owner: false,
                    data: serde_json::json!({"koin": 42, "rpg": {"health": 55}}),
                }],
                is_bot_admin: false,
            },
            ..Default::default()
        };
        assert_eq!(other_rpg_int(&ctx, "628222@s.whatsapp.net", "health"), 55);
        assert_eq!(
            other_user(&ctx, "628222@s.whatsapp.net").unwrap()["koin"],
            serde_json::json!(42)
        );
        assert!(other_user(&ctx, "628999@s.whatsapp.net").is_none());
    }

    #[test]
    fn a_lid_participant_is_found_by_its_phone_number() {
        let ctx = Ctx {
            sender: "628111@s.whatsapp.net".into(),
            roster: oktz_plugin_api::registry::GroupRoster {
                participants: vec![oktz_plugin_api::registry::Participant {
                    jid: "247957890850846@lid".into(),
                    is_admin: false,
                    is_owner: false,
                    data: serde_json::json!({
                        "_pn": "628222@s.whatsapp.net",
                        "koin": 42,
                        "rpg": {"health": 55}
                    }),
                }],
                is_bot_admin: false,
            },
            ..Default::default()
        };
        assert_eq!(
            other_user(&ctx, "628222@s.whatsapp.net").unwrap()["koin"],
            serde_json::json!(42)
        );
        assert_eq!(other_rpg_int(&ctx, "628222@s.whatsapp.net", "health"), 55);
    }
}
