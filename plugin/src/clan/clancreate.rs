use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::{Map, Value};

use crate::common::jid_number;
use crate::tools::kalkulatormbg::thousands_id;

/// Key global tempat peta `clans` disimpan.
pub(crate) const CLANS_KEY: &str = "clans";

/// Batas member per clan. tidak punya konstanta ini (ia
/// menulis `50` inline), empat plugin lain menyebut angka yang sama.
pub(crate) const MAX_MEMBERS: usize = 50;

pub(crate) const CLAN_CREATE_COST: f64 = 50_000.0;

pub(crate) const MAX_CLAN_NAME: usize = 20;

/// `MAX_KOIN = 9000000000000`. Bulat di semua sisi, jadi
/// clamp tidak pernah menghasilkan pecahan.
pub(crate) const MAX_KOIN: i64 = 9_000_000_000_000;

pub(crate) const CLAN_EMBLEMS: [&str; 10] =
    ["🐉", "🦅", "🐺", "🦁", "🔥", "⚡", "🌙", "☀️", "💎", "🗡️"];

/// Peta clan global, atau map kosong kalau key belum pernah ditulis —
pub(crate) fn clans(ctx: &Ctx) -> Map<String, Value> {
    ctx.setting(CLANS_KEY)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn save_clans(clans: Map<String, Value>) -> Mutation {
    Mutation::SetSetting {
        key: CLANS_KEY.to_string(),
        value: Value::Object(clans),
    }
}

///
/// Tiga langkah itu dipakai identik oleh `claninfo`, `clanjoin` dan `clanwar`,
/// jadi urutannya tidak boleh diubah per plugin.
pub(crate) fn find_clan<'a>(clans: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    find_clan_entry(clans, key).map(|(_, c)| c)
}

/// Versi [`find_clan`] yang juga mengembalikan kunci peta. `clanjoin`
/// untuk lookup, bukan dengan `clan.id`.
pub(crate) fn find_clan_entry<'a>(
    clans: &'a Map<String, Value>,
    key: &str,
) -> Option<(&'a String, &'a Value)> {
    if let Some((k, v)) = clans.get_key_value(key) {
        return Some((k, v));
    }
    let want = key.to_lowercase();
    clans
        .iter()
        .find(|(_, c)| field_str(c, "name").eq_ignore_ascii_case(&want))
        .or_else(|| {
            clans
                .iter()
                .find(|(_, c)| field_str(c, "id").eq_ignore_ascii_case(&want))
        })
}

/// Field string clan; string kosong atau field hilang memakai `default`.
pub(crate) fn field_str(clan: &Value, key: &str) -> String {
    match clan.get(key).and_then(Value::as_str) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn field_str_or(clan: &Value, key: &str, default: &str) -> String {
    let v = field_str(clan, key);
    if v.is_empty() { default.to_string() } else { v }
}

/// Field numerik clan; nilai yang hilang atau bukan angka dibaca 0.
pub(crate) fn field_num(clan: &Value, key: &str) -> f64 {
    clan.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

pub(crate) fn field_i64(clan: &Value, key: &str) -> i64 {
    field_num(clan, key) as i64
}

/// `clan.members` sebagai daftar JID. Field yang bukan array diperlakukan
/// sebagai array kosong sehingga pemanggil selalu meng-`len()`-nya.
pub(crate) fn members(clan: &Value) -> Vec<String> {
    clan.get("members")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn members_value(list: &[String]) -> Value {
    Value::Array(list.iter().map(|s| Value::String(s.clone())).collect())
}

pub(crate) fn emblem(clan: &Value) -> String {
    field_str_or(clan, "emblem", "🏰")
}

/// Emblem acak dari daftar.
pub(crate) fn random_emblem() -> &'static str {
    CLAN_EMBLEMS[crate::common::random_index(CLAN_EMBLEMS.len())]
}

pub(crate) fn clean_name(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_uppercase()
}

fn take(clean: &str, n: usize) -> String {
    clean.chars().take(n).collect()
}

/// Tiga karakter base-36 acak untuk bagian ID clan;
/// undian penuh 0..36³ di sini menyertakan Awalan `0` untuk 1 dari 36³ hasil.
/// ID ini hanya dipakai sebagai cadangan saat 104 kandidat lain sudah terpakai.
fn random_suffix() -> String {
    let mut n = crate::common::roll(36 * 36 * 36);
    let mut out = String::with_capacity(3);
    for _ in 0..3 {
        out.push(char::from_digit(n % 36, 36).unwrap_or('0'));
        n /= 36;
    }
    out.to_uppercase()
}

/// Berulang: 3 huruf, lalu 4 huruf, lalu 3 huruf + angka 1..99, lalu 3 huruf
/// acak. Jumlah kandidat sudah pasti (3 + 1 + 99 + 1), jadi fungsi ini tidak
/// pernah gagal dan tidak butuh `Option`.
pub(crate) fn short_id(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let clean = clean_name(name);

    let three = take(&clean, 3);
    let padded = if clean.chars().count() >= 3 {
        three.clone()
    } else {
        format!("{}{}", three, "X".repeat(3 - three.chars().count()))
    };
    if !taken(&padded) {
        return padded;
    }

    let four = take(&clean, 4);
    if !four.is_empty() && !taken(&four) {
        return four;
    }

    for i in 1..=99 {
        let attempt = format!("{three}{i}");
        if !taken(&attempt) {
            return attempt;
        }
    }

    format!("{}{}", take(&clean, 2), random_suffix())
}

pub(crate) fn add_koin(current: i64, amount: i64) -> i64 {
    if current == -1 {
        return -1;
    }
    current.saturating_add(amount).clamp(0, MAX_KOIN)
}

pub(crate) fn help() -> String {
    crate::common::i18n_tr_fill(
        "plugins.clancreate.k7e78a0fb6a",
        &[
            ("p0", &format!("{}", thousands_id(CLAN_CREATE_COST))),
            ("p1", &format!("{}", MAX_CLAN_NAME)),
        ],
    )
}

pub(crate) fn not_enough(koin: f64) -> String {
    crate::common::i18n_tr_fill(
        "plugins.clancreate.k533e560212",
        &[
            ("p0", &format!("{}", thousands_id(CLAN_CREATE_COST))),
            ("p1", &format!("{}", thousands_id(koin))),
        ],
    )
}

pub(crate) fn created(emblem: &str, name: &str, sender_num: &str, clan_id: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.clancreate.kfd632c621d",
        &[
            ("p0", &format!("{}", emblem)),
            ("p1", &format!("{}", name)),
            ("p2", &format!("{}", sender_num)),
            ("p3", &format!("{}", MAX_MEMBERS)),
            ("p4", &format!("{}", thousands_id(CLAN_CREATE_COST))),
            ("p5", &format!("{}", clan_id)),
        ],
    )
}

#[plugin(
    name = "clancreate",
    alias = ["createclan", "guildcreate"],
    category = "clan",
    description = "Buat clan baru",
    usage = ".clancreate <nama>",
    example = ".clancreate DragonSlayer",
    cooldown = 10,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn clancreate(ctx: Ctx) -> Reply {
    let clan_name = ctx.text.trim().to_string();

    if clan_name.is_empty() {
        return Reply::text(help());
    }

    // 1 di Rust, jadi batas 20 EMU di sini longgar 20 char.
    if clan_name.chars().count() > MAX_CLAN_NAME {
        return Reply::text(ctx.tr_fill(
            "plugins.clancreate.k2aa5eb8616",
            &[("p0", &format!("{}", MAX_CLAN_NAME))],
        ));
    }

    if !clan_name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c.is_whitespace())
    {
        return Reply::text(ctx.tr("plugins.clancreate.kc7115397c8").to_string());
    }

    if ctx
        .user_field("clanId")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
    {
        return Reply::text(ctx.tr("plugins.clancreate.kbd2ca7eee5").to_string());
    }

    let mut clans = clans(&ctx);
    let already = clans
        .values()
        .any(|c| field_str(c, "name").eq_ignore_ascii_case(&clan_name));
    if already {
        return Reply::text(ctx.tr_fill(
            "plugins.clancreate.kab16b4d8a4",
            &[("p0", &clan_name.to_string())],
        ));
    }

    let koin = ctx
        .user_field("koin")
        .and_then(Value::as_i64)
        .or_else(|| {
            ctx.user_field("koin")
                .and_then(Value::as_f64)
                .map(|f| f as i64)
        })
        .unwrap_or(0);
    if (koin as f64) < CLAN_CREATE_COST {
        return Reply::text(not_enough(koin as f64));
    }

    let emblem = random_emblem();
    let clan_id = short_id(&clan_name, |id| clans.contains_key(id));

    let clan = serde_json::json!({
        "id": clan_id,
        "name": clan_name,
        "emblem": emblem,
        "leader": ctx.sender,
        "members": [ctx.sender],
        "exp": 0,
        "level": 1,
        "wins": 0,
        "losses": 0,
        "createdAt": iso_now(),
        "description": "Belum ada deskripsi",
        "isOpen": true,
    });
    clans.insert(clan_id.clone(), clan);

    let text = created(emblem, &clan_name, jid_number(&ctx.sender), &clan_id);
    Reply::Text {
        text,
        mentions: vec![ctx.sender.clone()],
    }
    .with_mutation(save_clans(clans))
    .with_mutation(Mutation::SetUser {
        jid: ctx.sender.clone(),
        data: serde_json::json!({
            "clanId": clan_id,
            "koin": add_koin(koin, -(CLAN_CREATE_COST as i64)),
        }),
    })
}

/// `claninfo` bisa membacanya kembali. Timestamp di-shift -7h supaya
/// `jakarta_parts` (yang selalu +7) mengembalikan dinding jam UTC.
pub(crate) fn iso_now() -> String {
    let (y, mo, d, h, mi, s) = crate::common::jakarta_parts(crate::common::now_ms());
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.000Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(user: Value, text: &str, clans: Value) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "clancreate".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            user_data: user,
            settings: serde_json::json!({ CLANS_KEY: clans }),
            ..Default::default()
        };
        (oktz_plugin_api::find("clancreate").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn set_user(r: &Reply) -> &Value {
        let m = r
            .mutations()
            .iter()
            .find(|m| matches!(m, Mutation::SetUser { .. }))
            .expect("harus ada SetUser");
        match m {
            Mutation::SetUser { jid, data } => {
                assert_eq!(jid, "628111@s.whatsapp.net");
                data
            }
            _ => unreachable!(),
        }
    }

    fn set_clans(r: &Reply) -> &Map<String, Value> {
        let m = r
            .mutations()
            .iter()
            .find(|m| matches!(m, Mutation::SetSetting { .. }))
            .expect("harus ada SetSetting");
        match m {
            Mutation::SetSetting { key, value } => {
                assert_eq!(key, CLANS_KEY);
                value.as_object().expect("harus object")
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn registers_with_expected_config() {
        let p = oktz_plugin_api::find("clancreate").unwrap();
        assert_eq!(p.meta.name, "clancreate");
        assert_eq!(p.meta.alias, ["createclan", "guildcreate"]);
        assert_eq!(p.meta.category, "clan");
        assert_eq!(p.meta.description, "Buat clan baru");
        assert_eq!(p.meta.usage, ".clancreate <nama>");
        assert_eq!(p.meta.example, ".clancreate DragonSlayer");
        assert_eq!(p.meta.cooldown, 10);
        assert_eq!(p.meta.energi, 0);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
        assert!(!p.meta.is_admin && !p.meta.is_bot_admin);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["createclan", "guildcreate"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "clancreate");
        }
    }

    #[test]
    fn an_empty_name_shows_help_and_writes_nothing() {
        for msg in ["", "   "] {
            let r = run(
                serde_json::json!({"koin": 100_000}),
                msg,
                serde_json::json!({}),
            );
            assert!(text_of(&r).starts_with("⚔️ *CREATE CLAN*"), "input {msg:?}");
            assert!(
                text_of(&r).contains("Biaya: *Rp 50.000*"),
                "{}",
                text_of(&r)
            );
            assert!(r.mutations().is_empty(), "input {msg:?}");
        }
    }

    #[test]
    fn a_successful_create_writes_the_clan_and_charges_koin() {
        let r = run(
            serde_json::json!({"koin": 120_000}),
            "DragonSlayer",
            serde_json::json!({}),
        );
        let clans = set_clans(&r);
        assert_eq!(clans.len(), 1);
        let clan = &clans["DRA"];
        assert_eq!(clan["name"], serde_json::json!("DragonSlayer"));
        assert_eq!(clan["leader"], serde_json::json!("628111@s.whatsapp.net"));
        assert_eq!(
            clan["members"],
            serde_json::json!(["628111@s.whatsapp.net"])
        );
        assert_eq!(clan["level"], serde_json::json!(1));
        assert_eq!(clan["wins"], serde_json::json!(0));
        assert_eq!(clan["isOpen"], serde_json::json!(true));
        assert_eq!(set_user(&r)["clanId"], serde_json::json!("DRA"));
        assert_eq!(set_user(&r)["koin"], serde_json::json!(70_000));
        assert!(text_of(&r).contains("Status: Open · 1/50 members"));
        assert!(text_of(&r).contains("Leader: @628111"));
    }

    #[test]
    fn the_short_id_widens_then_numbers_when_the_prefix_is_taken() {
        // Suffix angka mulai dari 3 huruf + angka, bukan dari 4 huruf.
        let taken: Vec<String> = vec!["DRA".into(), "DRAG".into()];
        let id = short_id("DragonSlayer", |c| taken.iter().any(|t| t == c));
        assert_eq!(id, "DRA1");
        assert!(!id.starts_with("DRAG"), "4 huruf sudah dipakai");

        let mut taken: Vec<String> = vec!["DRA".into(), "DRAG".into()];
        taken.extend((1..=99).map(|i| format!("DRA{i}")));
        let id = short_id("DragonSlayer", |c| taken.iter().any(|t| t == c));
        assert!(id.starts_with("DR"), "jatuh ke `clean.slice(0,2)`: {id}");
        assert_eq!(id.chars().count(), 5);
    }

    #[test]
    fn a_short_name_is_padded_with_x_and_a_non_alpha_name_becomes_all_x() {
        assert_eq!(short_id("ab", |_| false), "ABX");
        assert_eq!(short_id("123", |_| false), "XXX");
        assert_eq!(short_id("", |_| false), "XXX");
    }

    #[test]
    fn invalid_names_are_refused_before_anything_is_written() {
        let r = run(
            serde_json::json!({"koin": 100_000}),
            "clan@evil",
            serde_json::json!({}),
        );
        assert_eq!(
            text_of(&r),
            "❌ Nama clan hanya boleh huruf, angka, dan spasi"
        );
        assert!(r.mutations().is_empty());

        let long = "a".repeat(MAX_CLAN_NAME + 1);
        let r = run(
            serde_json::json!({"koin": 100_000}),
            &long,
            serde_json::json!({}),
        );
        assert_eq!(
            text_of(&r),
            format!("❌ Nama clan maksimal {MAX_CLAN_NAME} karakter")
        );
        assert!(r.mutations().is_empty());

        // Tepat 20 huruf masih diterima.
        let ok = "a".repeat(MAX_CLAN_NAME);
        let r = run(
            serde_json::json!({"koin": 100_000}),
            &ok,
            serde_json::json!({}),
        );
        assert_eq!(set_clans(&r).len(), 1);
    }

    #[test]
    fn an_existing_clan_name_blocks_creation_case_insensitively() {
        let existing = serde_json::json!({ "ABC": { "id": "ABC", "name": "Dragon" } });
        let r = run(serde_json::json!({"koin": 100_000}), "dragon", existing);
        assert_eq!(text_of(&r), "❌ Nama *dragon* sudah dipakai");
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn a_member_of_another_clan_is_refused_before_the_coin_check() {
        let r = run(
            serde_json::json!({"clanId": "XYZ"}),
            "Baru",
            serde_json::json!({}),
        );
        assert_eq!(
            text_of(&r),
            "❌ Kamu sudah punya clan\nKeluar dulu: *.clanleave*"
        );
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn not_enough_koin_reports_both_sides_and_never_deducts() {
        let r = run(
            serde_json::json!({"koin": 49_999}),
            "Baru",
            serde_json::json!({}),
        );
        assert_eq!(text_of(&r), not_enough(49_999.0));
        assert!(
            text_of(&r).contains("Punya: *Rp 49.999*"),
            "{}",
            text_of(&r)
        );
        assert!(r.mutations().is_empty());

        // Tepat cukup → boleh.
        let r = run(
            serde_json::json!({"koin": 50_000}),
            "Baru",
            serde_json::json!({}),
        );
        assert_eq!(
            set_user(&r)["koin"],
            serde_json::json!(0),
            "50.000 - 50.000"
        );
        assert_eq!(set_user(&r)["koin"].as_i64(), Some(0));
    }

    #[test]
    fn a_negative_or_unlimited_koin_never_drops_below_zero() {
        assert_eq!(add_koin(10_000, -50_000), 0);
        assert_eq!(add_koin(-1, -50_000), -1, "sentinel -1 di-Freeze");
        assert_eq!(add_koin(MAX_KOIN, 50_000), MAX_KOIN);
        assert_eq!(add_koin(100, 50_000), 50_100);
    }

    #[test]
    fn a_user_row_without_koin_is_treated_as_zero() {
        for user in [
            serde_json::json!(null),
            serde_json::json!({}),
            serde_json::json!({"koin": null}),
        ] {
            let r = run(user.clone(), "Baru", serde_json::json!({}));
            assert_eq!(text_of(&r), not_enough(0.0), "input {user}");
            assert!(r.mutations().is_empty(), "input {user}");
        }
    }

    #[test]
    fn missing_clan_map_reads_as_an_empty_registry() {
        let ctx = Ctx::default();
        assert!(clans(&ctx).is_empty());
        assert_eq!(
            clans(&Ctx {
                settings: serde_json::json!("bukan object"),
                ..Default::default()
            })
            .len(),
            0
        );
    }

    #[test]
    fn field_readers_apply_defaults() {
        let c = serde_json::json!({"name": "", "wins": 0, "level": null, "exp": 7, "isOpen": true});
        assert_eq!(field_str(&c, "name"), "");
        assert_eq!(field_str_or(&c, "name", "🏰"), "🏰");
        assert_eq!(field_num(&c, "wins"), 0.0);
        assert_eq!(field_num(&c, "level"), 0.0);
        assert_eq!(field_i64(&c, "exp"), 7);
        assert_eq!(field_num(&c, "tidak-ada"), 0.0);
        assert_eq!(c.get("isOpen").and_then(Value::as_bool), Some(true));
    }

    #[test]
    fn find_clan_falls_back_from_id_to_name_to_lowercase_id() {
        let map: Map<String, Value> = serde_json::json!({
            "ABC": { "id": "AbC", "name": "Naga" },
        })
        .as_object()
        .unwrap()
        .clone();
        assert!(find_clan(&map, "ABC").is_some(), "kunci langsung");
        assert!(find_clan(&map, "naga").is_some(), "cocok nama");
        assert!(find_clan(&map, "abc").is_some(), "cocok id lowercase");
        assert!(find_clan(&map, "Zzz").is_none());
    }
}
