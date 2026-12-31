//! Proyeksi baca dari table relasional ke DTO `serde_json::Value` runtime.

use diesel::QueryableByName;
use diesel::RunQueryDsl;
use diesel::sql_types::{BigInt, Nullable, Text};
use serde_json::{Map, Value};

#[derive(QueryableByName)]
struct UserRow {
    #[diesel(sql_type = Text)]
    user_key: String,
    #[diesel(sql_type = Nullable<Text>)]
    jid: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    lid: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    number: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    name: Option<String>,
    #[diesel(sql_type = BigInt)]
    koin: i64,
    #[diesel(sql_type = BigInt)]
    saldo: i64,
    #[diesel(sql_type = BigInt)]
    energi: i64,
    #[diesel(sql_type = BigInt)]
    exp: i64,
    #[diesel(sql_type = BigInt)]
    level: i64,
    #[diesel(sql_type = BigInt)]
    is_premium: i64,
    #[diesel(sql_type = BigInt)]
    is_partner: i64,
    #[diesel(sql_type = BigInt)]
    is_banned: i64,
    #[diesel(sql_type = BigInt)]
    is_registered: i64,
    #[diesel(sql_type = Nullable<Text>)]
    reg_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    reg_age: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    reg_gender: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    registered_at: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    last_registered_at: Option<String>,
    #[diesel(sql_type = BigInt)]
    registration_count: i64,
    #[diesel(sql_type = BigInt)]
    has_claimed_register_reward: i64,
    #[diesel(sql_type = Nullable<Text>)]
    unregistered_at: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    last_seen: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    clan_id: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    birthday: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    tempmail: Option<String>,
    #[diesel(sql_type = BigInt)]
    active_days: i64,
}

#[derive(QueryableByName)]
struct RpgRow {
    #[diesel(sql_type = BigInt)]
    stamina: i64,
    #[diesel(sql_type = BigInt)]
    max_stamina: i64,
    #[diesel(sql_type = BigInt)]
    health: i64,
    #[diesel(sql_type = BigInt)]
    max_health: i64,
    #[diesel(sql_type = BigInt)]
    mana: i64,
    #[diesel(sql_type = BigInt)]
    max_mana: i64,
    #[diesel(sql_type = BigInt)]
    attack: i64,
    #[diesel(sql_type = BigInt)]
    defense: i64,
    #[diesel(sql_type = BigInt)]
    luck: i64,
    #[diesel(sql_type = BigInt)]
    bank: i64,
    #[diesel(sql_type = Nullable<Text>)]
    spouse_key: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    married_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    love: i64,
    #[diesel(sql_type = Nullable<Text>)]
    guild_id: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    last_hourly: Option<i64>,
    #[diesel(sql_type = BigInt)]
    garden_max_plots: i64,
}

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    v: String,
}

#[derive(QueryableByName)]
struct KeyValueRow {
    #[diesel(sql_type = Text)]
    key: String,
    #[diesel(sql_type = Nullable<Text>)]
    value: Option<String>,
}

#[derive(QueryableByName)]
struct JadibotSessionRow {
    #[diesel(sql_type = Text)]
    owner_key: String,
    #[diesel(sql_type = Text)]
    number_key: String,
    #[diesel(sql_type = Text)]
    session_scope: String,
    #[diesel(sql_type = Nullable<Text>)]
    status: Option<String>,
}

#[derive(QueryableByName)]
struct InvRow {
    #[diesel(sql_type = Text)]
    item: String,
    #[diesel(sql_type = BigInt)]
    qty: i64,
}

#[derive(QueryableByName)]
struct PlotRow {
    #[diesel(sql_type = BigInt)]
    plot_index: i64,
    #[diesel(sql_type = Text)]
    crop: String,
    #[diesel(sql_type = BigInt)]
    planted_at: i64,
}

#[derive(QueryableByName)]
struct PetRow {
    #[diesel(sql_type = Nullable<Text>)]
    pet_type: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    name: Option<String>,
    #[diesel(sql_type = BigInt)]
    level: i64,
    #[diesel(sql_type = BigInt)]
    exp: i64,
    #[diesel(sql_type = BigInt)]
    hunger: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    attack: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    defense: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    luck: Option<i64>,
}

#[derive(QueryableByName)]
struct PetStorageRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    pet_type: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = BigInt)]
    level: i64,
    #[diesel(sql_type = BigInt)]
    exp: i64,
    #[diesel(sql_type = BigInt)]
    hunger: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    attack: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    defense: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    luck: Option<i64>,
    #[diesel(sql_type = BigInt)]
    birth_date: i64,
}

#[derive(QueryableByName)]
struct ExpRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    kind: String,
    #[diesel(sql_type = BigInt)]
    started_at: i64,
    #[diesel(sql_type = BigInt)]
    duration: i64,
}

#[derive(QueryableByName)]
struct EnchantRow {
    #[diesel(sql_type = Text)]
    item: String,
    #[diesel(sql_type = BigInt)]
    level: i64,
}

#[derive(QueryableByName)]
struct ChallengeRow {
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    challenge_type: String,
    #[diesel(sql_type = BigInt)]
    target: i64,
    #[diesel(sql_type = BigInt)]
    reward_gold: i64,
    #[diesel(sql_type = BigInt)]
    reward_exp: i64,
    #[diesel(sql_type = BigInt)]
    progress: i64,
    #[diesel(sql_type = Text)]
    date_key: String,
    #[diesel(sql_type = BigInt)]
    claimed: i64,
}

#[derive(QueryableByName)]
struct ExtraRow {
    #[diesel(sql_type = Text)]
    tag: String,
    #[diesel(sql_type = Nullable<Text>)]
    k: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    v1: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    v2: Option<String>,
}

#[derive(QueryableByName)]
struct GroupRow {
    #[diesel(sql_type = Text)]
    chat_jid: String,
    #[diesel(sql_type = Nullable<Text>)]
    jid: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    name: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    welcome: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    leave: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    goodbye: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    antilink: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    antitoxic: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    mute: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    game: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    rpg: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    nsfw: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    welcome_msg: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    goodbye_msg: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    intro: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    lang: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    bot_mode: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    self_admin: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    public_admin: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    only_admin: Option<i64>,
}

#[derive(QueryableByName)]
struct SettingRow {
    #[diesel(sql_type = Text)]
    key: String,
    #[diesel(sql_type = Text)]
    kind: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    bool_value: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    int_value: Option<i64>,
    #[diesel(sql_type = Nullable<diesel::sql_types::Double>)]
    real_value: Option<f64>,
    #[diesel(sql_type = Nullable<Text>)]
    text_value: Option<String>,
}

#[derive(QueryableByName)]
struct LegacyRow {
    #[diesel(sql_type = Text)]
    owner_key: String,
    #[diesel(sql_type = Text)]
    path: String,
    #[diesel(sql_type = Text)]
    kind: String,
    #[diesel(sql_type = Nullable<Text>)]
    value_text: Option<String>,
}

fn legacy_scalar(kind: &str, text: Option<String>) -> Value {
    match kind {
        "null" => Value::Null,
        "bool" => Value::Bool(text.as_deref() == Some("true")),
        "int" => Value::from(text.and_then(|s| s.parse::<i64>().ok()).unwrap_or(0)),
        "real" => Value::from(text.and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0)),
        "empty_array" => Value::Array(Vec::new()),
        "empty_object" => Value::Object(Map::new()),
        _ => Value::String(text.unwrap_or_default()),
    }
}

fn legacy_unescape(seg: &str) -> String {
    seg.replace("~1", "/").replace("~0", "~")
}

fn legacy_insert(root: &mut Map<String, Value>, segs: &[String], value: Value) {
    let Some((first, rest)) = segs.split_first() else {
        return;
    };
    if rest.is_empty() {
        root.insert(first.clone(), value);
        return;
    }
    let child = root
        .entry(first.clone())
        .or_insert_with(|| Value::Object(Map::new()));
    if !child.is_object() {
        *child = Value::Object(Map::new());
    }
    if let Some(map) = child.as_object_mut() {
        legacy_insert(map, rest, value);
    }
}

fn legacy_normalize(v: Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, val) in map {
                out.insert(k, legacy_normalize(val));
            }
            let all_idx = !out.is_empty() && out.keys().all(|k| k.parse::<usize>().is_ok());
            if all_idx {
                let mut idxs: Vec<usize> = out.keys().filter_map(|k| k.parse().ok()).collect();
                idxs.sort_unstable();
                if idxs.first() == Some(&0) && idxs.iter().enumerate().all(|(i, n)| i == *n) {
                    return Value::Array(
                        out.into_iter()
                            .filter_map(|(k, v)| k.parse::<usize>().ok().map(|i| (i, v)))
                            .collect::<std::collections::BTreeMap<_, _>>()
                            .into_values()
                            .collect(),
                    );
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.into_iter().map(legacy_normalize).collect()),
        other => other,
    }
}

fn merge_missing(dst: &mut Value, src: Value) {
    let (Value::Object(d), Value::Object(s)) = (dst, src) else {
        return;
    };
    for (k, v) in s {
        if let Some(existing) = d.get_mut(&k) {
            merge_missing(existing, v);
        } else {
            d.insert(k, v);
        }
    }
}

pub(super) fn legacy_owner_value(
    conn: &mut diesel::sqlite::SqliteConnection,
    scope: &str,
    owner: &str,
) -> Result<Option<Value>, String> {
    let rows: Vec<LegacyRow> = diesel::sql_query(
        "SELECT owner_key, path, kind, value_text FROM legacy_values WHERE scope = ?1 AND owner_key = ?2 ORDER BY path",
    )
    .bind::<Text, _>(scope)
    .bind::<Text, _>(owner)
    .load(conn)
    .map_err(|e| e.to_string())?;
    if rows.is_empty() {
        return Ok(None);
    }
    let mut root = Map::new();
    let mut direct = None;
    for row in rows {
        let value = legacy_scalar(&row.kind, row.value_text);
        if row.path == "$" {
            direct = Some(value);
            continue;
        }
        let segs: Vec<String> = row
            .path
            .split('/')
            .filter(|s| !s.is_empty() && *s != "$")
            .map(legacy_unescape)
            .collect();
        legacy_insert(&mut root, &segs, value);
    }
    Ok(Some(
        direct.unwrap_or_else(|| legacy_normalize(Value::Object(root))),
    ))
}

pub(super) fn legacy_scope_values(
    conn: &mut diesel::sqlite::SqliteConnection,
    scope: &str,
) -> Result<Map<String, Value>, String> {
    let rows: Vec<LegacyRow> = diesel::sql_query(
        "SELECT owner_key, path, kind, value_text FROM legacy_values WHERE scope = ?1 ORDER BY owner_key, path",
    )
    .bind::<Text, _>(scope)
    .load(conn)
    .map_err(|e| e.to_string())?;
    let mut roots: std::collections::BTreeMap<String, Map<String, Value>> =
        std::collections::BTreeMap::new();
    let mut direct: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    for row in rows {
        if row.path == "$" {
            direct.insert(row.owner_key, legacy_scalar(&row.kind, row.value_text));
            continue;
        }
        let segs: Vec<String> = row
            .path
            .split('/')
            .filter(|s| !s.is_empty() && *s != "$")
            .map(legacy_unescape)
            .collect();
        let root = roots.entry(row.owner_key).or_default();
        legacy_insert(root, &segs, legacy_scalar(&row.kind, row.value_text));
    }
    let mut out: Map<String, Value> = roots
        .into_iter()
        .map(|(k, v)| (k, legacy_normalize(Value::Object(v))))
        .collect();
    for (k, v) in direct {
        out.entry(k).or_insert(v);
    }
    Ok(out)
}

#[derive(QueryableByName)]
struct OptIntRow {
    #[diesel(sql_type = Nullable<BigInt>)]
    n: Option<i64>,
}

#[derive(QueryableByName)]
struct GhWatchRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    repo: String,
    #[diesel(sql_type = Text)]
    chat_jid: String,
    #[diesel(sql_type = BigInt)]
    interval_ms: i64,
}

#[derive(QueryableByName)]
struct GhChannelRow {
    #[diesel(sql_type = BigInt)]
    watch_id: i64,
    #[diesel(sql_type = Text)]
    channel_jid: String,
}

fn bool_val(v: i64) -> Value {
    Value::Bool(v != 0)
}
fn opt_bool(v: Option<i64>) -> Value {
    v.map(bool_val).unwrap_or(Value::Null)
}
fn opt_str(v: Option<String>) -> Value {
    v.map(Value::String).unwrap_or(Value::Null)
}

pub(super) fn user_snapshot(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
) -> Result<Option<Value>, String> {
    let rows: Vec<UserRow> = diesel::sql_query(
        "SELECT user_key, jid, lid, number, name, koin, saldo, energi, exp, level, is_premium, is_partner, is_banned, is_registered, reg_name, reg_age, reg_gender, registered_at, last_registered_at, registration_count, has_claimed_register_reward, unregistered_at, last_seen, clan_id, birthday, tempmail, active_days FROM users WHERE user_key = ?1",
    )
    .bind::<Text, _>(key)
    .load(conn)
    .map_err(|e| e.to_string())?;
    let Some(r) = rows.into_iter().next() else {
        return Ok(None);
    };
    let mut u = Map::new();
    u.insert("jid".into(), opt_str(r.jid));
    u.insert("lid".into(), opt_str(r.lid));
    u.insert("number".into(), opt_str(r.number));
    u.insert("name".into(), opt_str(r.name));
    u.insert("koin".into(), Value::from(r.koin));
    u.insert("saldo".into(), Value::from(r.saldo));
    u.insert("energi".into(), Value::from(r.energi));
    u.insert("exp".into(), Value::from(r.exp));
    u.insert("level".into(), Value::from(r.level));
    u.insert("isPremium".into(), bool_val(r.is_premium));
    u.insert("isPartner".into(), bool_val(r.is_partner));
    u.insert("isBanned".into(), bool_val(r.is_banned));
    u.insert("isRegistered".into(), bool_val(r.is_registered));
    u.insert("regName".into(), opt_str(r.reg_name));
    u.insert("regAge".into(), opt_str(r.reg_age));
    u.insert("regGender".into(), opt_str(r.reg_gender));
    u.insert("registeredAt".into(), opt_str(r.registered_at));
    u.insert("lastRegisteredAt".into(), opt_str(r.last_registered_at));
    u.insert(
        "registrationCount".into(),
        Value::from(r.registration_count),
    );
    u.insert(
        "hasClaimedRegisterReward".into(),
        bool_val(r.has_claimed_register_reward),
    );
    u.insert("unregisteredAt".into(), opt_str(r.unregistered_at));
    u.insert("lastSeen".into(), opt_str(r.last_seen));
    u.insert("clanId".into(), opt_str(r.clan_id));
    u.insert("birthday".into(), opt_str(r.birthday));
    u.insert("tempmail".into(), opt_str(r.tempmail));
    u.insert("activeDays".into(), Value::from(r.active_days));

    let extras: Vec<ExtraRow> = diesel::sql_query(
        "SELECT 'access' AS tag, cmd AS k, CAST(expired_ms AS TEXT) AS v1, NULL AS v2 FROM user_access WHERE user_key = ?1
         UNION ALL SELECT 'afk', reason, CAST(since AS TEXT), NULL FROM user_afk WHERE user_key = ?1
         UNION ALL SELECT 'fun', json_object('pasangan', fun_partner_key, 'tembakTarget', fun_tembak_target, 'tembakCount', fun_tembak_count, 'ditolakCount', fun_ditolak_count, 'shooter', shooter, 'lastStreamer', last_streamer), NULL, NULL FROM user_social WHERE user_key = ?1
         UNION ALL SELECT 'stats', stat_key, CAST(value AS TEXT), NULL FROM user_stats WHERE user_key = ?1
         UNION ALL SELECT 'quest', quest_id, CAST(progress AS TEXT), CAST(claimed AS TEXT) FROM user_quests WHERE user_key = ?1
         UNION ALL SELECT 'rpg_misc', \"key\", kind, value_text FROM user_rpg_misc WHERE user_key = ?1
         UNION ALL SELECT 'legacy', path, kind, value_text FROM legacy_values WHERE scope = 'user' AND owner_key = ?1",
    )
    .bind::<Text, _>(key)
    .load(conn)
    .map_err(|e| e.to_string())?;
    let mut access_vals = Vec::new();
    let mut afk_val = None;
    let mut fun_val = None;
    let mut stats_map = Map::new();
    let mut quest_map = Map::new();
    let mut rpg_misc = Vec::new();
    let mut legacy_root = Map::new();
    let mut legacy_direct = None;
    let mut legacy_seen = false;
    for extra in extras {
        let ExtraRow { tag, k, v1, v2 } = extra;
        match tag.as_str() {
            "access" => {
                if let Some(cmd) = k {
                    access_vals.push(serde_json::json!({
                        "cmd": cmd,
                        "expired": v1.and_then(|s| s.parse::<i64>().ok())
                    }));
                }
            }
            "afk" => {
                afk_val = Some(serde_json::json!({
                    "reason": k,
                    "since": v1.and_then(|s| s.parse::<i64>().ok())
                }));
            }
            "fun" => {
                if let Some(raw) = k
                    && let Ok(mut value) = serde_json::from_str::<Value>(&raw)
                {
                    if let Some(obj) = value.as_object_mut()
                        && let Some(shooter) = obj.get("shooter").and_then(Value::as_i64)
                    {
                        obj.insert("shooter".into(), Value::Bool(shooter != 0));
                    }
                    fun_val = Some(value);
                }
            }
            "stats" => {
                if let (Some(stat_key), Some(value)) =
                    (k, v1.as_deref().and_then(|s| s.parse::<i64>().ok()))
                {
                    stats_map.insert(stat_key, Value::from(value));
                }
            }
            "quest" => {
                if let Some(quest_id) = k {
                    quest_map.insert(
                        quest_id,
                        serde_json::json!({
                            "progress": v1.as_deref().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0),
                            "claimed": v2.as_deref() == Some("1")
                        }),
                    );
                }
            }
            "rpg_misc" => {
                if let Some(name) = k {
                    rpg_misc.push((name, legacy_scalar(v1.as_deref().unwrap_or("text"), v2)));
                }
            }
            "legacy" => {
                if let Some(path) = k {
                    legacy_seen = true;
                    let value = legacy_scalar(v1.as_deref().unwrap_or("text"), v2);
                    if path == "$" {
                        legacy_direct = Some(value);
                    } else {
                        let segs: Vec<String> = path
                            .split('/')
                            .filter(|s| !s.is_empty() && *s != "$")
                            .map(legacy_unescape)
                            .collect();
                        legacy_insert(&mut legacy_root, &segs, value);
                    }
                }
            }
            _ => {}
        }
    }

    let rpg_rows: Vec<RpgRow> = diesel::sql_query(
        "SELECT stamina, max_stamina, health, max_health, mana, max_mana, attack, defense, luck, bank, spouse_key, married_at, love, guild_id, last_hourly, garden_max_plots FROM user_rpg WHERE user_key = ?1",
    )
    .bind::<Text, _>(key)
    .load(conn)
    .map_err(|e| e.to_string())?;
    let mut rpg_out = None;
    if let Some(rp) = rpg_rows.into_iter().next() {
        let mut rpg = Map::new();
        rpg.insert("stamina".into(), Value::from(rp.stamina));
        rpg.insert("maxStamina".into(), Value::from(rp.max_stamina));
        rpg.insert("health".into(), Value::from(rp.health));
        rpg.insert("maxHealth".into(), Value::from(rp.max_health));
        rpg.insert("mana".into(), Value::from(rp.mana));
        rpg.insert("maxMana".into(), Value::from(rp.max_mana));
        rpg.insert("attack".into(), Value::from(rp.attack));
        rpg.insert("defense".into(), Value::from(rp.defense));
        rpg.insert("luck".into(), Value::from(rp.luck));
        rpg.insert("bank".into(), Value::from(rp.bank));
        rpg.insert("spouse".into(), opt_str(rp.spouse_key));
        rpg.insert(
            "marriedAt".into(),
            rp.married_at.map(Value::from).unwrap_or(Value::Null),
        );
        rpg.insert("love".into(), Value::from(rp.love));
        rpg.insert("guildId".into(), opt_str(rp.guild_id));
        rpg.insert(
            "lastHourly".into(),
            rp.last_hourly.map(Value::from).unwrap_or(Value::Null),
        );
        rpg.insert("level".into(), Value::from(r.level));
        let plots: Vec<PlotRow> = diesel::sql_query("SELECT plot_index, crop, planted_at FROM user_garden_plots WHERE user_key = ?1 ORDER BY plot_index")
            .bind::<Text, _>(key).load(conn).map_err(|e| e.to_string())?;
        if !plots.is_empty() || rp.garden_max_plots != 3 {
            let arr: Vec<Value> = plots
                .into_iter()
                .map(|p| serde_json::json!({"crop": p.crop, "plantedAt": p.planted_at}))
                .collect();
            rpg.insert(
                "garden".into(),
                serde_json::json!({"plots": arr, "maxPlots": rp.garden_max_plots}),
            );
        }
        let pets: Vec<PetRow> = diesel::sql_query("SELECT pet_type, name, level, exp, hunger, attack, defense, luck FROM user_pets WHERE user_key = ?1")
            .bind::<Text, _>(key).load(conn).map_err(|e| e.to_string())?;
        if let Some(p) = pets.into_iter().next() {
            rpg.insert("pet".into(), serde_json::json!({
                "type": p.pet_type.unwrap_or_default(),
                "name": p.name.unwrap_or_default(),
                "level": p.level, "exp": p.exp, "hunger": p.hunger,
                "stats": {"attack": p.attack.unwrap_or(0), "defense": p.defense.unwrap_or(0), "luck": p.luck.unwrap_or(0)}
            }));
        }
        let storage: Vec<PetStorageRow> = diesel::sql_query("SELECT id, pet_type, name, level, exp, hunger, attack, defense, luck, birth_date FROM user_pet_storage WHERE user_key = ?1 ORDER BY id")
            .bind::<Text, _>(key).load(conn).map_err(|e| e.to_string())?;
        if !storage.is_empty() {
            let arr: Vec<Value> = storage.into_iter().map(|p| serde_json::json!({"id": p.id, "type": p.pet_type, "name": p.name, "level": p.level, "exp": p.exp, "hunger": p.hunger, "stats": {"attack": p.attack, "defense": p.defense, "luck": p.luck}, "birthDate": p.birth_date})).collect();
            rpg.insert("petStorage".into(), Value::Array(arr));
        }
        let trips: Vec<ExpRow> = diesel::sql_query("SELECT id, kind, started_at, duration FROM user_expeditions WHERE user_key = ?1 ORDER BY id")
            .bind::<Text, _>(key).load(conn).map_err(|e| e.to_string())?;
        if !trips.is_empty() {
            let arr: Vec<Value> = trips.into_iter().map(|t| serde_json::json!({"id": t.id, "type": t.kind, "startedAt": t.started_at, "duration": t.duration})).collect();
            rpg.insert("expeditions".into(), Value::Array(arr));
        }
        let ench: Vec<EnchantRow> =
            diesel::sql_query("SELECT item, level FROM user_enchants WHERE user_key = ?1")
                .bind::<Text, _>(key)
                .load(conn)
                .map_err(|e| e.to_string())?;
        if !ench.is_empty() {
            let mut m = Map::new();
            for e in ench {
                m.insert(e.item, Value::from(e.level));
            }
            rpg.insert("enchants".into(), Value::Object(m));
        }
        let dc: Vec<ChallengeRow> = diesel::sql_query("SELECT name, challenge_type, target, reward_gold, reward_exp, progress, date_key, claimed FROM user_daily_challenge WHERE user_key = ?1")
            .bind::<Text, _>(key).load(conn).map_err(|e| e.to_string())?;
        if let Some(c) = dc.into_iter().next() {
            rpg.insert(
                "dailyChallenge".into(),
                serde_json::json!({
                    "name": c.name, "type": c.challenge_type, "target": c.target,
                    "reward": {"gold": c.reward_gold, "exp": c.reward_exp},
                    "progress": c.progress, "date": c.date_key, "claimed": c.claimed != 0
                }),
            );
        }
        rpg_out = Some(rpg);
    }
    if !rpg_misc.is_empty() {
        let rpg = rpg_out.get_or_insert_with(Map::new);
        for (key, value) in rpg_misc {
            rpg.insert(key, value);
        }
    }
    if let Some(rpg) = rpg_out {
        u.insert("rpg".into(), Value::Object(rpg));
    }

    let inv: Vec<InvRow> =
        diesel::sql_query("SELECT item, qty FROM user_inventory WHERE user_key = ?1 ORDER BY item")
            .bind::<Text, _>(key)
            .load(conn)
            .map_err(|e| e.to_string())?;
    if !inv.is_empty() {
        let mut m = Map::new();
        for i in inv {
            m.insert(i.item, Value::from(i.qty));
        }
        u.insert("inventory".into(), Value::Object(m));
    }
    let us: Vec<KeyValueRow> = diesel::sql_query("SELECT 'levelupNotif' AS \"key\", CAST(levelup_notif AS TEXT) AS value FROM user_settings WHERE user_key = ?1 AND levelup_notif IS NOT NULL UNION ALL SELECT 'rpgLevelupNotif', CAST(rpg_levelup_notif AS TEXT) FROM user_settings WHERE user_key = ?1 AND rpg_levelup_notif IS NOT NULL")
        .bind::<Text, _>(key).load(conn).map_err(|e| e.to_string())?;
    if !us.is_empty() {
        let mut m = Map::new();
        for kv in us {
            if let Some(v) = kv.value {
                m.insert(kv.key, Value::Bool(v != "0"));
            }
        }
        u.insert("settings".into(), Value::Object(m));
    }
    let feats: Vec<TextRow> =
        diesel::sql_query("SELECT feature AS v FROM user_features WHERE user_key = ?1")
            .bind::<Text, _>(key)
            .load(conn)
            .map_err(|e| e.to_string())?;
    if !feats.is_empty() {
        u.insert(
            "unlockedFeatures".into(),
            Value::Array(feats.into_iter().map(|f| Value::String(f.v)).collect()),
        );
    }
    let cooldowns: Vec<KeyValueRow> = diesel::sql_query(
        "SELECT command AS \"key\", CAST(until_ms AS TEXT) AS value FROM user_cooldowns WHERE user_key = ?1 ORDER BY command",
    )
    .bind::<Text, _>(key)
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !cooldowns.is_empty() {
        let mut m = Map::new();
        for kv in cooldowns {
            if let Some(v) = kv.value.and_then(|s| s.parse::<i64>().ok()) {
                m.insert(kv.key, Value::from(v));
            }
        }
        u.insert("cooldowns".into(), Value::Object(m));
    }
    if !access_vals.is_empty() {
        u.insert("access".into(), Value::Array(access_vals));
    }
    if let Some(afk) = afk_val {
        u.insert("afk".into(), afk);
    }
    if let Some(fun) = fun_val {
        u.insert("fun".into(), fun);
    }
    if !stats_map.is_empty() {
        u.insert("stats".into(), Value::Object(stats_map));
    }
    if !quest_map.is_empty() {
        u.insert("quest".into(), Value::Object(quest_map));
    }
    let mut user = Value::Object(u);
    if legacy_seen {
        let legacy = legacy_direct.unwrap_or_else(|| legacy_normalize(Value::Object(legacy_root)));
        merge_missing(&mut user, legacy);
    }
    Ok(Some(user))
}

pub(super) fn group_snapshot(
    conn: &mut diesel::sqlite::SqliteConnection,
    jid: &str,
) -> Result<Option<Value>, String> {
    let rows: Vec<GroupRow> = diesel::sql_query(
        "SELECT chat_jid, jid, name, welcome, leave, goodbye, antilink, antitoxic, mute, game, rpg, nsfw, welcome_msg, goodbye_msg, intro, lang, bot_mode, self_admin, public_admin, only_admin FROM groups WHERE chat_jid = ?1",
    )
    .bind::<Text, _>(jid).load(conn).map_err(|e| e.to_string())?;
    let Some(r) = rows.into_iter().next() else {
        return Ok(None);
    };
    let mut g = Map::new();
    g.insert("jid".into(), opt_str(r.jid).if_null(jid));
    g.insert("name".into(), opt_str(r.name));
    g.insert("welcome".into(), opt_bool(r.welcome));
    g.insert("leave".into(), opt_bool(r.leave));
    g.insert("goodbye".into(), opt_bool(r.goodbye));
    g.insert("antilink".into(), opt_bool(r.antilink));
    g.insert("antitoxic".into(), opt_bool(r.antitoxic));
    g.insert("mute".into(), opt_bool(r.mute));
    g.insert("game".into(), opt_bool(r.game));
    g.insert("rpg".into(), opt_bool(r.rpg));
    g.insert("nsfw".into(), opt_bool(r.nsfw));
    g.insert("welcomeMsg".into(), opt_str(r.welcome_msg));
    g.insert("goodbyeMsg".into(), opt_str(r.goodbye_msg));
    g.insert("intro".into(), opt_str(r.intro));
    g.insert("lang".into(), opt_str(r.lang));
    g.insert("botMode".into(), opt_str(r.bot_mode));
    g.insert("selfAdmin".into(), opt_bool(r.self_admin));
    g.insert("publicAdmin".into(), opt_bool(r.public_admin));
    g.insert("onlyAdmin".into(), opt_bool(r.only_admin));
    #[derive(QueryableByName)]
    struct GroupSettingRow {
        #[diesel(sql_type = Text)]
        key: String,
        #[diesel(sql_type = Text)]
        kind: String,
        #[diesel(sql_type = Nullable<Text>)]
        value_text: Option<String>,
    }
    let settings: Vec<GroupSettingRow> = diesel::sql_query(
        "SELECT \"key\", kind, value_text FROM group_settings WHERE chat_jid = ?1",
    )
    .bind::<Text, _>(jid)
    .load(conn)
    .map_err(|e| e.to_string())?;
    for kv in settings {
        let raw = kv.value_text;
        let v = match kv.kind.as_str() {
            "null" => Value::Null,
            "bool" => Value::Bool(raw.as_deref() == Some("true")),
            "int" => Value::from(
                raw.as_deref()
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(0),
            ),
            "real" => Value::from(
                raw.as_deref()
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0),
            ),
            _ => Value::String(raw.unwrap_or_default()),
        };
        g.insert(kv.key, v);
    }
    #[derive(QueryableByName)]
    struct WarnRow {
        #[diesel(sql_type = Text)]
        user_key: String,
        #[diesel(sql_type = Nullable<Text>)]
        reason: Option<String>,
        #[diesel(sql_type = Nullable<Text>)]
        created_by: Option<String>,
        #[diesel(sql_type = BigInt)]
        created_at: i64,
    }
    let warns: Vec<WarnRow> = diesel::sql_query(
        "SELECT user_key, reason, created_by, created_at FROM group_warnings WHERE chat_jid = ?1 ORDER BY id",
    )
    .bind::<Text, _>(jid)
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !warns.is_empty() {
        let mut map = Map::new();
        for w in warns {
            let entry = map
                .entry(w.user_key)
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Some(arr) = entry.as_array_mut() {
                arr.push(serde_json::json!({
                    "reason": w.reason.unwrap_or_default(),
                    "by": w.created_by.unwrap_or_default(),
                    "time": w.created_at,
                }));
            }
        }
        g.insert("warnings".into(), Value::Object(map));
    }
    #[derive(QueryableByName)]
    struct StatRow {
        #[diesel(sql_type = Text)]
        user_key: String,
        #[diesel(sql_type = BigInt)]
        messages: i64,
    }
    let stats: Vec<StatRow> = diesel::sql_query(
        "SELECT user_key, messages FROM group_chat_stats WHERE chat_jid = ?1 ORDER BY user_key",
    )
    .bind::<Text, _>(jid)
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !stats.is_empty() {
        let mut map = Map::new();
        for st in stats {
            map.insert(st.user_key, serde_json::json!({"count": st.messages}));
        }
        g.insert("chatStats".into(), Value::Object(map));
    }
    let muted: Vec<TextRow> = diesel::sql_query(
        "SELECT user_key AS v FROM group_muted_members WHERE chat_jid = ?1 ORDER BY user_key",
    )
    .bind::<Text, _>(jid)
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !muted.is_empty() {
        g.insert(
            "mutedMembers".into(),
            Value::Array(muted.into_iter().map(|m| Value::String(m.v)).collect()),
        );
    }
    #[derive(QueryableByName)]
    struct ReplyRow {
        #[diesel(sql_type = Text)]
        trigger: String,
        #[diesel(sql_type = Text)]
        reply_text: String,
        #[diesel(sql_type = Nullable<Text>)]
        created_by: Option<String>,
        #[diesel(sql_type = BigInt)]
        created_at: i64,
    }
    let replies: Vec<ReplyRow> = diesel::sql_query(
        "SELECT trigger, reply_text, created_by, created_at FROM group_custom_replies WHERE chat_jid = ?1 ORDER BY created_at, trigger",
    )
    .bind::<Text, _>(jid)
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !replies.is_empty() {
        let arr: Vec<Value> = replies
            .into_iter()
            .map(|r| {
                serde_json::json!({
                    "trigger": r.trigger,
                    "reply": r.reply_text,
                    "image": Value::Null,
                    "createdAt": r.created_at,
                    "createdBy": r.created_by,
                })
            })
            .collect();
        g.insert("customReplies".into(), Value::Array(arr));
    }
    let antilink: Vec<TextRow> = diesel::sql_query(
        "SELECT pattern AS v FROM group_antilink_rules WHERE chat_jid = ?1 ORDER BY pattern",
    )
    .bind::<Text, _>(jid)
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !antilink.is_empty() {
        g.insert(
            "antilinkList".into(),
            Value::Array(antilink.into_iter().map(|v| Value::String(v.v)).collect()),
        );
    }
    let toxic: Vec<TextRow> = diesel::sql_query(
        "SELECT word AS v FROM group_toxic_words WHERE chat_jid = ?1 ORDER BY word",
    )
    .bind::<Text, _>(jid)
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !toxic.is_empty() {
        g.insert(
            "toxicWords".into(),
            Value::Array(toxic.into_iter().map(|v| Value::String(v.v)).collect()),
        );
    }
    let mut group = Value::Object(g);
    if let Some(legacy) = legacy_owner_value(conn, "group", jid)? {
        merge_missing(&mut group, legacy);
    }
    Ok(Some(group))
}

trait IfNull {
    fn if_null(self, s: &str) -> Value;
}
impl IfNull for Value {
    fn if_null(self, s: &str) -> Value {
        if matches!(self, Value::Null) {
            Value::String(s.to_string())
        } else {
            self
        }
    }
}

pub(super) fn settings_snapshot(
    conn: &mut diesel::sqlite::SqliteConnection,
) -> Result<Value, String> {
    let rows: Vec<SettingRow> = diesel::sql_query(
        "SELECT \"key\", kind, bool_value, int_value, real_value, text_value FROM settings_typed",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    let mut s = Map::new();
    for r in rows {
        let v = match r.kind.as_str() {
            "bool" => Value::Bool(r.bool_value.unwrap_or(0) != 0),
            "int" => Value::from(r.int_value.unwrap_or(0)),
            "real" => Value::from(r.real_value.unwrap_or(0.0)),
            "text" => Value::String(r.text_value.unwrap_or_default()),
            _ => Value::Null,
        };
        s.insert(r.key, v);
    }
    // Premium/partner/owner arrays.
    let prem: Vec<KeyValueRow> = diesel::sql_query(
        "SELECT user_key AS \"key\", CAST(expired_at AS TEXT) AS value FROM premium_users",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !prem.is_empty() {
        let arr: Vec<Value> = prem
            .into_iter()
            .map(|p| match p.value {
                Some(e) => {
                    serde_json::json!({"id": p.key, "expired": e.parse::<i64>().unwrap_or(0)})
                }
                None => Value::String(p.key),
            })
            .collect();
        s.insert("premiumUsers".into(), Value::Array(arr));
    }
    let part: Vec<KeyValueRow> = diesel::sql_query(
        "SELECT user_key AS \"key\", CAST(expired_at AS TEXT) AS value FROM partner_users",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !part.is_empty() {
        let arr: Vec<Value> = part
            .into_iter()
            .map(|p| match p.value {
                Some(e) => {
                    serde_json::json!({"id": p.key, "expired": e.parse::<i64>().unwrap_or(0)})
                }
                None => Value::String(p.key),
            })
            .collect();
        s.insert("partnerUsers".into(), Value::Array(arr));
    }
    let owners: Vec<TextRow> = diesel::sql_query("SELECT user_key AS v FROM owner_users")
        .load(conn)
        .map_err(|e| e.to_string())?;
    if !owners.is_empty() {
        s.insert(
            "ownerNumbers".into(),
            Value::Array(owners.into_iter().map(|o| Value::String(o.v)).collect()),
        );
    }
    let banned: Vec<TextRow> = diesel::sql_query("SELECT user_key AS v FROM banned_users")
        .load(conn)
        .map_err(|e| e.to_string())?;
    if !banned.is_empty() {
        s.insert(
            "bannedUsers".into(),
            Value::Array(banned.into_iter().map(|b| Value::String(b.v)).collect()),
        );
    }
    let modes: Vec<KeyValueRow> =
        diesel::sql_query("SELECT bot_key AS \"key\", mode AS value FROM bot_modes")
            .load(conn)
            .map_err(|e| e.to_string())?;
    if !modes.is_empty() {
        let mut m = Map::new();
        for r in modes {
            if let Some(v) = r.value {
                m.insert(r.key, Value::String(v));
            }
        }
        s.insert("botModes".into(), Value::Object(m));
    }
    #[derive(QueryableByName)]
    struct BotGroupRow {
        #[diesel(sql_type = Text)]
        scope: String,
        #[diesel(sql_type = Text)]
        bot_key: String,
        #[diesel(sql_type = Text)]
        group_jid: String,
    }
    let groups_rows: Vec<BotGroupRow> = diesel::sql_query(
        "SELECT scope, bot_key, group_jid FROM bot_mode_groups ORDER BY scope, bot_key, group_jid",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !groups_rows.is_empty() {
        let mut grouped: std::collections::HashMap<
            String,
            std::collections::HashMap<String, Vec<Value>>,
        > = std::collections::HashMap::new();
        for r in groups_rows {
            grouped
                .entry(r.scope)
                .or_default()
                .entry(r.bot_key)
                .or_default()
                .push(Value::String(r.group_jid));
        }
        for (scope, bots) in grouped {
            if scope == "botSelfGroups" || scope == "botPublicGroups" {
                let mut map = Map::new();
                for (bot, list) in bots {
                    map.insert(bot, Value::Array(list));
                }
                s.insert(scope, Value::Object(map));
            } else {
                let list: Vec<Value> = bots.into_values().flatten().collect();
                s.insert(scope, Value::Array(list));
            }
        }
    }
    let caps: Vec<KeyValueRow> =
        diesel::sql_query("SELECT plugin AS \"key\", CAST(cost AS TEXT) AS value FROM energy_caps")
            .load(conn)
            .map_err(|e| e.to_string())?;
    if !caps.is_empty() {
        let mut m = Map::new();
        for r in caps {
            if let Some(v) = r.value {
                m.insert(r.key, Value::from(v.parse::<i64>().unwrap_or(0)));
            }
        }
        s.insert("capenergi".into(), Value::Object(m));
    }
    let prem_caps: Vec<KeyValueRow> = diesel::sql_query(
        "SELECT plugin AS \"key\", CAST(value AS TEXT) AS value FROM premium_caps",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !prem_caps.is_empty() {
        let mut m = Map::new();
        for r in prem_caps {
            if let Some(v) = r.value {
                m.insert(r.key, Value::from(v.parse::<i64>().unwrap_or(0)));
            }
        }
        s.insert("capprem".into(), Value::Object(m));
    }
    let free_caps: Vec<KeyValueRow> =
        diesel::sql_query("SELECT plugin AS \"key\", CAST(value AS TEXT) AS value FROM free_caps")
            .load(conn)
            .map_err(|e| e.to_string())?;
    if !free_caps.is_empty() {
        let mut m = Map::new();
        for r in free_caps {
            if let Some(v) = r.value {
                m.insert(r.key, Value::from(v.parse::<i64>().unwrap_or(0)));
            }
        }
        s.insert("capfree".into(), Value::Object(m));
    }
    #[derive(QueryableByName)]
    struct OnlyRow {
        #[diesel(sql_type = Text)]
        chat_jid: String,
        #[diesel(sql_type = Nullable<Text>)]
        name: Option<String>,
        #[diesel(sql_type = Nullable<Text>)]
        link: Option<String>,
    }
    let only: Vec<OnlyRow> = diesel::sql_query(
        "SELECT chat_jid, name, link FROM only_this_groups WHERE active != 0 LIMIT 1",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    if let Some(o) = only.into_iter().next() {
        let v = if o.name.is_some() || o.link.is_some() {
            serde_json::json!({"jid": o.chat_jid, "name": o.name, "link": o.link})
        } else {
            Value::String(o.chat_jid)
        };
        s.insert("onlyThisGroup".into(), v);
    }
    let mut sewa_groups = Map::new();
    #[derive(QueryableByName)]
    struct SewaRow {
        #[diesel(sql_type = Text)]
        chat_jid: String,
        #[diesel(sql_type = Nullable<Text>)]
        owner_key: Option<String>,
        #[diesel(sql_type = Nullable<BigInt>)]
        expires_at: Option<i64>,
        #[diesel(sql_type = Nullable<Text>)]
        name: Option<String>,
        #[diesel(sql_type = Nullable<BigInt>)]
        added_at: Option<i64>,
        #[diesel(sql_type = Nullable<Text>)]
        added_by: Option<String>,
        #[diesel(sql_type = BigInt)]
        is_lifetime: i64,
        #[diesel(sql_type = Nullable<Text>)]
        status: Option<String>,
    }
    let sewa_rows: Vec<SewaRow> = diesel::sql_query(
        "SELECT chat_jid, owner_key, expires_at, name, added_at, added_by, is_lifetime, status FROM sewa_groups",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    for r in sewa_rows {
        sewa_groups.insert(
            r.chat_jid,
            serde_json::json!({
                "owner": r.owner_key,
                "expiresAt": r.expires_at,
                "name": r.name,
                "addedAt": r.added_at,
                "addedBy": r.added_by,
                "isLifetime": r.is_lifetime != 0,
                "status": r.status,
            }),
        );
    }
    let sewa_enabled: Vec<OptIntRow> =
        diesel::sql_query("SELECT enabled AS n FROM sewa_global WHERE id = 1")
            .load(conn)
            .map_err(|e| e.to_string())?;
    if !sewa_rows_empty(&sewa_groups) || !sewa_enabled.is_empty() {
        s.insert(
            "sewa".into(),
            serde_json::json!({
                "enabled": sewa_enabled.first().and_then(|r| r.n).unwrap_or(0) != 0,
                "groups": Value::Object(sewa_groups),
            }),
        );
    }
    // `scope` wajib keluar: tanpa itu hapus entri sesi (stop jadibot) tidak
    // pernah cocok dan sweep grup ghwatch menuntut registrasi selamanya.
    // Baris `deleted=1` (tombstone merge Turso) bukan sesi hidup.
    let jadibot_s: Vec<JadibotSessionRow> = diesel::sql_query(
        "SELECT owner_key, number_key, session_scope, status FROM jadibot_sessions WHERE deleted = 0",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !jadibot_s.is_empty() {
        let arr: Vec<Value> = jadibot_s
            .into_iter()
            .map(|r| {
                let mut e = serde_json::json!({
                    "owner": r.owner_key,
                    "number": r.number_key,
                    "status": r.status,
                });
                // Scope legacy tak berbentuk `main:jadibot:<owner>:<number>`
                // (mis. default import "main:jadibot") dibuang supaya caller
                // menurunkan scope dari owner+number seperti jalur lama.
                let scope_valid = r
                    .session_scope
                    .strip_prefix("main:jadibot:")
                    .and_then(|sisa| sisa.split_once(':'))
                    .is_some_and(|(o, n)| !o.is_empty() && !n.is_empty() && !n.contains(':'));
                if scope_valid {
                    e["scope"] = Value::String(r.session_scope);
                }
                e
            })
            .collect();
        s.insert("jadibotSessions".into(), Value::Array(arr));
    }
    let jadibot_l: Vec<KeyValueRow> = diesel::sql_query(
        "SELECT owner_key AS \"key\", CAST(max_sessions AS TEXT) AS value FROM jadibot_limits",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    if !jadibot_l.is_empty() {
        let mut m = Map::new();
        for r in jadibot_l {
            if let Some(v) = r.value {
                m.insert(r.key, Value::from(v.parse::<i64>().unwrap_or(0)));
            }
        }
        s.insert("jadibotLimits".into(), Value::Object(m));
    }
    // GitHub monitor config from typed tables.
    let gh_groups: Vec<KeyValueRow> = diesel::sql_query(
        "SELECT chat_jid AS \"key\", CAST(enabled AS TEXT) AS value FROM github_groups",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    let gh_watches: Vec<GhWatchRow> =
        diesel::sql_query("SELECT id, repo, chat_jid, interval_ms FROM github_watches ORDER BY id")
            .load(conn)
            .map_err(|e| e.to_string())?;
    let gh_channels: Vec<GhChannelRow> =
        diesel::sql_query("SELECT watch_id, channel_jid FROM github_watch_channels ORDER BY id")
            .load(conn)
            .map_err(|e| e.to_string())?;
    if !gh_groups.is_empty() || !gh_watches.is_empty() {
        let mut groups = Map::new();
        for r in gh_groups {
            groups.insert(
                r.key,
                serde_json::json!({"enabled": r.value.as_deref() == Some("1")}),
            );
        }
        let mut repos = Map::new();
        for w in gh_watches {
            let channels: Vec<Value> = gh_channels
                .iter()
                .filter(|c| c.watch_id == w.id)
                .map(|c| Value::String(c.channel_jid.clone()))
                .collect();
            let repo = repos
                .entry(w.repo)
                .or_insert_with(|| serde_json::json!({"groups": {}}));
            if let Some(rg) = repo.get_mut("groups").and_then(Value::as_object_mut) {
                rg.insert(
                    w.chat_jid,
                    serde_json::json!({"intervalMs": w.interval_ms, "channels": channels}),
                );
            }
        }
        s.insert(
            "githubMonitor".into(),
            serde_json::json!({"groups": Value::Object(groups), "repos": Value::Object(repos)}),
        );
    }
    let legacy = legacy_scope_values(conn, "setting")?;
    for (k, v) in legacy {
        if k == "lidCache" {
            continue;
        }
        if !s.contains_key(&k) {
            s.insert(k, v);
        }
    }
    Ok(Value::Object(s))
}

fn sewa_rows_empty(m: &Map<String, Value>) -> bool {
    m.is_empty()
}

pub(super) fn user_i64(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    col: &str,
) -> Result<Option<i64>, String> {
    let sql = format!("SELECT \"{col}\" AS n FROM users WHERE user_key = ?1");
    let rows: Vec<OptIntRow> = diesel::sql_query(sql)
        .bind::<Text, _>(key)
        .load(conn)
        .map_err(|e| e.to_string())?;
    Ok(rows.first().and_then(|r| r.n))
}

pub(super) fn store_totals(
    conn: &mut diesel::sqlite::SqliteConnection,
) -> Result<(usize, usize, usize), String> {
    #[derive(QueryableByName)]
    struct TotalsRow {
        #[diesel(sql_type = BigInt)]
        users: i64,
        #[diesel(sql_type = BigInt)]
        premium: i64,
        #[diesel(sql_type = BigInt)]
        groups: i64,
    }
    let rows: Vec<TotalsRow> = diesel::sql_query(
        "SELECT (SELECT COUNT(*) FROM users) AS users, (SELECT COUNT(*) FROM users WHERE is_premium != 0) AS premium, (SELECT COUNT(*) FROM groups) AS groups",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    let r = rows.first();
    Ok((
        r.map(|r| r.users.max(0) as usize).unwrap_or(0),
        r.map(|r| r.premium.max(0) as usize).unwrap_or(0),
        r.map(|r| r.groups.max(0) as usize).unwrap_or(0),
    ))
}

pub(super) fn user_keys_after(
    conn: &mut diesel::sqlite::SqliteConnection,
    after: Option<&str>,
    limit: usize,
) -> Result<Vec<String>, String> {
    let rows: Vec<TextRow> = diesel::sql_query(
        "SELECT user_key AS v FROM users WHERE (?1 IS NULL OR user_key > ?1) ORDER BY user_key LIMIT ?2",
    )
    .bind::<Nullable<Text>, _>(after)
    .bind::<BigInt, _>(limit as i64)
    .load(conn)
    .map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|r| r.v).collect())
}

pub(super) fn group_keys_after(
    conn: &mut diesel::sqlite::SqliteConnection,
    after: Option<&str>,
    limit: usize,
) -> Result<Vec<String>, String> {
    let rows: Vec<TextRow> = diesel::sql_query(
        "SELECT chat_jid AS v FROM groups WHERE (?1 IS NULL OR chat_jid > ?1) ORDER BY chat_jid LIMIT ?2",
    )
    .bind::<Nullable<Text>, _>(after)
    .bind::<BigInt, _>(limit as i64)
    .load(conn)
    .map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|r| r.v).collect())
}

pub(super) fn lid_cache_pairs(
    conn: &mut diesel::sqlite::SqliteConnection,
) -> Result<std::collections::HashMap<String, String>, String> {
    let rows: Vec<KeyValueRow> = diesel::sql_query(
        "SELECT lid AS \"key\", pn AS value FROM lid_cache WHERE deleted = 0 ORDER BY updated_at DESC LIMIT 8192",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .filter_map(|r| r.value.map(|v| (r.key, v)))
        .collect())
}

pub(super) fn lid_for_number(
    conn: &mut diesel::sqlite::SqliteConnection,
    lid: &str,
) -> Result<Option<String>, String> {
    let rows: Vec<KeyValueRow> = diesel::sql_query(
        "SELECT lid AS \"key\", pn AS value FROM lid_cache WHERE lid = ?1 OR lid = ?2 LIMIT 1",
    )
    .bind::<Text, _>(lid)
    .bind::<Text, _>(format!("{lid}@lid"))
    .load(conn)
    .map_err(|e| e.to_string())?;
    if let Some(v) = rows.into_iter().next().and_then(|r| r.value) {
        return Ok(Some(v));
    }
    let legacy: Vec<KeyValueRow> = diesel::sql_query(
        "SELECT path AS \"key\", value_text AS value FROM legacy_values
         WHERE scope = 'setting' AND owner_key = 'lidCache' AND (path = ?1 OR path = ?2) LIMIT 1",
    )
    .bind::<Text, _>(format!("$/{lid}"))
    .bind::<Text, _>(format!("$/{lid}@lid"))
    .load(conn)
    .map_err(|e| e.to_string())?;
    Ok(legacy.into_iter().next().and_then(|r| r.value))
}

pub(super) fn owner_entries(
    conn: &mut diesel::sqlite::SqliteConnection,
) -> Result<Vec<String>, String> {
    let rows: Vec<TextRow> =
        diesel::sql_query("SELECT user_key AS v FROM owner_users ORDER BY user_key")
            .load(conn)
            .map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|r| r.v).collect())
}

pub(super) fn premium_entries(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
) -> Result<Vec<Value>, String> {
    let sql = format!("SELECT user_key AS \"key\", CAST(expired_at AS TEXT) AS value FROM {table}");
    let rows: Vec<KeyValueRow> = diesel::sql_query(sql)
        .load(conn)
        .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|p| match p.value {
            Some(e) => serde_json::json!({"id": p.key, "expired": e.parse::<i64>().unwrap_or(0)}),
            None => Value::String(p.key),
        })
        .collect())
}

const LEADERBOARD_VALID: &str = "(u.user_key <> '' AND u.user_key <> '-' AND u.user_key <> 'lid:-' AND (u.user_key LIKE 'lid:%' OR (u.user_key NOT LIKE '120%' AND length(u.user_key) <= 15)))";

#[derive(QueryableByName)]
struct LeaderboardDbRow {
    #[diesel(sql_type = Text)]
    user_key: String,
    #[diesel(sql_type = BigInt)]
    koin: i64,
    #[diesel(sql_type = BigInt)]
    bank: i64,
    #[diesel(sql_type = BigInt)]
    exp: i64,
    #[diesel(sql_type = BigInt)]
    energi: i64,
    #[diesel(sql_type = BigInt)]
    level: i64,
    #[diesel(sql_type = Nullable<Text>)]
    name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    lid: Option<String>,
}

#[derive(QueryableByName)]
struct LeaderboardTotalRow {
    #[diesel(sql_type = BigInt)]
    users: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    total: Option<i64>,
}

pub(super) fn leaderboard(
    conn: &mut diesel::sqlite::SqliteConnection,
    field: &str,
    me_key: Option<&str>,
    limit: usize,
) -> Result<oktz_plugin_api::LeaderboardSnapshot, String> {
    let limit = limit.clamp(1, 100) as i64;
    let (top_sql, total_sql, my_sql, rank_sql) = if field == "koin" {
        (
            "SELECT u.user_key, u.koin, (l.total - u.koin) AS bank, u.exp, u.energi, u.level, u.name, u.lid \
             FROM leaderboard_koin l JOIN users u ON u.user_key = l.user_key \
             ORDER BY l.total DESC LIMIT ?1"
                .to_string(),
            "SELECT COUNT(*) AS users, SUM(total) AS total FROM leaderboard_koin".to_string(),
            "SELECT total AS n FROM leaderboard_koin WHERE user_key = ?1".to_string(),
            "SELECT COUNT(*) AS n FROM leaderboard_koin WHERE total > ?1".to_string(),
        )
    } else {
        let expr = if field == "exp" { "u.exp" } else { "u.energi" };
        let from_sql = "users u LEFT JOIN user_rpg r ON r.user_key = u.user_key";
        (
            format!(
                "SELECT u.user_key, u.koin, COALESCE(r.bank, 0) AS bank, u.exp, u.energi, u.level, u.name, u.lid \
                 FROM {from_sql} WHERE u.deleted = 0 AND {LEADERBOARD_VALID} \
                 ORDER BY ({expr}) DESC LIMIT ?1"
            ),
            format!(
                "SELECT COUNT(*) AS users, SUM({expr}) AS total FROM users u WHERE u.deleted = 0 AND {LEADERBOARD_VALID}"
            ),
            format!("SELECT ({expr}) AS n FROM users u WHERE u.deleted = 0 AND u.user_key = ?1"),
            format!(
                "SELECT COUNT(*) AS n FROM users u WHERE u.deleted = 0 AND {LEADERBOARD_VALID} AND ({expr}) > ?1"
            ),
        )
    };
    let rows_db: Vec<LeaderboardDbRow> = diesel::sql_query(top_sql)
        .bind::<BigInt, _>(limit)
        .load(conn)
        .map_err(|e| e.to_string())?;
    let mut rows = Vec::with_capacity(rows_db.len());
    for r in rows_db {
        let clean = r.user_key.strip_prefix("lid:").unwrap_or(&r.user_key);
        let clean = clean.split('@').next().unwrap_or(clean);
        let value = match field {
            "koin" => r.koin.saturating_add(r.bank),
            "exp" => r.exp,
            _ => r.energi,
        };
        rows.push(oktz_plugin_api::LeaderboardRow {
            name: r
                .name
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| clean.to_string()),
            lid: r.lid.filter(|l| !l.is_empty()),
            jid: r.user_key,
            koin: r.koin,
            bank: r.bank,
            exp: r.exp,
            energi: r.energi,
            level: r.level,
            value,
        });
    }
    let totals: Vec<LeaderboardTotalRow> = diesel::sql_query(total_sql)
        .load(conn)
        .map_err(|e| e.to_string())?;
    let total_users = totals.first().map(|r| r.users.max(0) as usize).unwrap_or(0);
    let total_field = totals.first().and_then(|r| r.total).unwrap_or(0);

    let my_rank = if let Some(key) = me_key {
        let my: Vec<OptIntRow> = diesel::sql_query(my_sql)
            .bind::<Text, _>(key)
            .load(conn)
            .map_err(|e| e.to_string())?;
        match my.first().and_then(|r| r.n) {
            Some(v) => {
                let higher: Vec<OptIntRow> = diesel::sql_query(rank_sql)
                    .bind::<BigInt, _>(v)
                    .load(conn)
                    .map_err(|e| e.to_string())?;
                Some(higher.first().and_then(|r| r.n).unwrap_or(0).max(0) as usize + 1)
            }
            None => None,
        }
    } else {
        None
    };

    Ok(oktz_plugin_api::LeaderboardSnapshot {
        rows,
        total_field,
        total_users,
        my_rank,
    })
}
