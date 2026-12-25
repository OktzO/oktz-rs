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

    let rpg_rows: Vec<RpgRow> = diesel::sql_query(
        "SELECT stamina, max_stamina, health, max_health, mana, max_mana, attack, defense, luck, bank, spouse_key, married_at, love, guild_id, last_hourly, garden_max_plots FROM user_rpg WHERE user_key = ?1",
    )
    .bind::<Text, _>(key)
    .load(conn)
    .map_err(|e| e.to_string())?;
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
    Ok(Some(Value::Object(u)))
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
    let settings: Vec<KeyValueRow> = diesel::sql_query(
        "SELECT \"key\", value_text AS value FROM group_settings WHERE chat_jid = ?1",
    )
    .bind::<Text, _>(jid)
    .load(conn)
    .map_err(|e| e.to_string())?;
    for kv in settings {
        if let Some(v) = kv.value {
            g.insert(kv.key, Value::String(v));
        }
    }
    Ok(Some(Value::Object(g)))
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
    let groups_rows: Vec<KeyValueRow> =
        diesel::sql_query("SELECT scope AS \"key\", group_jid AS value FROM bot_mode_groups")
            .load(conn)
            .map_err(|e| e.to_string())?;
    if !groups_rows.is_empty() {
        let mut m: std::collections::HashMap<String, Vec<Value>> = std::collections::HashMap::new();
        for r in groups_rows {
            if let Some(v) = r.value {
                m.entry(r.key.clone()).or_default().push(Value::String(v));
            }
        }
        for (k, v) in m {
            s.insert(k, Value::Array(v));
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
    let guilds: Vec<KeyValueRow> =
        diesel::sql_query("SELECT id AS \"key\", name AS value FROM guilds")
            .load(conn)
            .map_err(|e| e.to_string())?;
    if !guilds.is_empty() {
        let mut m = Map::new();
        for r in guilds {
            m.insert(r.key, serde_json::json!({"name": r.value}));
        }
        s.insert("guilds".into(), Value::Object(m));
    }
    Ok(Value::Object(s))
}

pub(super) fn all_snapshot(conn: &mut diesel::sqlite::SqliteConnection) -> Result<Value, String> {
    let mut root = Map::new();
    let keys: Vec<TextRow> = diesel::sql_query("SELECT user_key AS v FROM users")
        .load(conn)
        .map_err(|e| e.to_string())?;
    if !keys.is_empty() {
        let mut users = Map::new();
        for k in keys {
            if let Some(v) = user_snapshot(conn, &k.v)? {
                users.insert(k.v, v);
            }
        }
        root.insert("users".into(), Value::Object(users));
    }
    let gkeys: Vec<TextRow> = diesel::sql_query("SELECT chat_jid AS v FROM groups")
        .load(conn)
        .map_err(|e| e.to_string())?;
    if !gkeys.is_empty() {
        let mut groups = Map::new();
        for k in gkeys {
            if let Some(v) = group_snapshot(conn, &k.v)? {
                groups.insert(k.v, v);
            }
        }
        root.insert("groups".into(), Value::Object(groups));
    }
    root.insert("settings".into(), settings_snapshot(conn)?);
    Ok(Value::Object(root))
}
