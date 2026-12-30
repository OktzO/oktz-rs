//! Migrasi sekali jalan dari JSON/hybrid SQLite lama ke schema relasional.

use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug, Clone)]
pub struct RemoteStoreRow {
    pub key: String,
    pub value: Value,
    pub updated_at: Option<i64>,
    pub revision: Option<i64>,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct LegacyRemote {
    pub stores: Vec<RemoteStoreRow>,
    pub database_files_json: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct MigrationReport {
    pub users: usize,
    pub groups: usize,
    pub guilds: usize,
    pub clans: usize,
    pub inventory_rows: usize,
    pub legacy_values: usize,
    pub conflicts: Vec<String>,
    pub dropped_ephemeral: Vec<String>,
    pub removed_files: Vec<PathBuf>,
    pub removed_dirs: Vec<PathBuf>,
}

use std::collections::BTreeMap;

static MIGRATE_TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

use diesel::QueryableByName;
use diesel::RunQueryDsl;
use diesel::connection::Connection;
use diesel::sql_types::{BigInt, Text};
use serde_json::Map;

use super::schema::{assert_relational_schema, create_schema};

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn sql_exec(conn: &mut diesel::sqlite::SqliteConnection, sql: &str) -> Result<(), String> {
    diesel::sql_query(sql)
        .execute(conn)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn sql_begin(conn: &mut diesel::sqlite::SqliteConnection) -> Result<(), String> {
    match sql_exec(conn, "BEGIN IMMEDIATE") {
        Ok(()) => Ok(()),
        Err(first) => {
            if sql_exec(conn, "ROLLBACK").is_err() {
                return Err(first);
            }
            sql_exec(conn, "BEGIN IMMEDIATE")
        }
    }
}

#[derive(QueryableByName)]
struct KeyData {
    #[diesel(sql_type = Text)]
    key: String,
    #[diesel(sql_type = Text)]
    data: String,
}

fn table_exists(conn: &mut diesel::sqlite::SqliteConnection, table: &str) -> Result<bool, String> {
    let rows: Vec<KeyData> = diesel::sql_query(
        "SELECT name AS \"key\", name AS data FROM sqlite_master WHERE type='table' AND name = ?1",
    )
    .bind::<Text, _>(table)
    .load(conn)
    .map_err(|e| e.to_string())?;
    Ok(!rows.is_empty())
}

fn load_old_table(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
) -> Result<BTreeMap<String, Value>, String> {
    if !table_exists(conn, table)? {
        return Ok(BTreeMap::new());
    }
    let sql = match table {
        "settings" => "SELECT \"key\", value AS data FROM settings".to_string(),
        "groups" => "SELECT jid AS \"key\", data FROM groups".to_string(),
        _ => format!("SELECT \"key\", data FROM {table}"),
    };
    let rows: Vec<KeyData> = diesel::sql_query(sql)
        .load(conn)
        .map_err(|e| e.to_string())?;
    let mut out = BTreeMap::new();
    for row in rows {
        let value: Value = serde_json::from_str(&row.data)
            .map_err(|e| format!("parse {table}.{}: {e}", row.key))?;
        out.insert(row.key, value);
    }
    Ok(out)
}

fn load_hybrid(
    path: &Path,
) -> Result<
    (
        BTreeMap<String, Value>,
        BTreeMap<String, Value>,
        BTreeMap<String, Value>,
    ),
    String,
> {
    if !path.exists() {
        return Ok((BTreeMap::new(), BTreeMap::new(), BTreeMap::new()));
    }
    let mut conn =
        diesel::sqlite::SqliteConnection::establish(path.to_str().ok_or("path db bukan utf8")?)
            .map_err(|e| format!("buka legacy db {}: {e}", path.display()))?;
    let users = load_old_table(&mut conn, "users")?;
    let groups = load_old_table(&mut conn, "groups")?;
    let settings = load_old_table(&mut conn, "settings")?;
    Ok((users, groups, settings))
}

fn merge_json_root(
    value: &Value,
    users: &mut BTreeMap<String, Value>,
    groups: &mut BTreeMap<String, Value>,
    settings: &mut BTreeMap<String, Value>,
    conflicts: &mut Vec<String>,
) {
    let Some(obj) = value.as_object() else { return };
    for (key, val) in obj {
        match key.as_str() {
            "users" => {
                if let Some(m) = val.as_object() {
                    for (k, v) in m {
                        if !users.contains_key(k) {
                            users.insert(k.clone(), v.clone());
                        } else if users.get(k) != Some(v) {
                            conflicts.push(format!("user conflict {k}: hybrid menang"));
                        }
                    }
                }
            }
            "groups" => {
                if let Some(m) = val.as_object() {
                    for (k, v) in m {
                        if !groups.contains_key(k) {
                            groups.insert(k.clone(), v.clone());
                        } else if groups.get(k) != Some(v) {
                            conflicts.push(format!("group conflict {k}: hybrid menang"));
                        }
                    }
                }
            }
            "settings" => {
                if let Some(m) = val.as_object() {
                    for (k, v) in m {
                        if !settings.contains_key(k) {
                            settings.insert(k.clone(), v.clone());
                        } else if settings.get(k) != Some(v) {
                            conflicts.push(format!("setting conflict {k}: hybrid menang"));
                        }
                    }
                }
            }
            _ => {
                if !settings.contains_key(key) {
                    settings.insert(key.clone(), val.clone());
                }
            }
        }
    }
}

fn parse_sidecar(path: &Path) -> Result<Option<Value>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(path).map_err(|e| format!("baca {}: {e}", path.display()))?;
    let v = serde_json::from_str(&raw).map_err(|e| format!("parse {}: {e}", path.display()))?;
    Ok(Some(v))
}

fn scalar(value: &Value) -> Option<(bool, i64, f64, String)> {
    match value {
        Value::Null => Some((false, 0, 0.0, String::new())),
        Value::Bool(b) => Some((false, i64::from(*b), 0.0, String::new())),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some((true, i, 0.0, String::new()))
            } else {
                Some((false, 0, n.as_f64().unwrap_or(0.0), String::new()))
            }
        }
        Value::String(s) => Some((false, 0, 0.0, s.clone())),
        _ => None,
    }
}

fn scalar_kind_text(value: &Value) -> Option<(&'static str, Option<String>)> {
    match value {
        Value::Null => Some(("null", None)),
        Value::Bool(b) => Some(("bool", Some(if *b { "true" } else { "false" }.to_string()))),
        Value::Number(n) if n.is_i64() || n.is_u64() => Some(("int", Some(n.to_string()))),
        Value::Number(n) => Some(("real", Some(n.to_string()))),
        Value::String(s) => Some(("text", Some(s.clone()))),
        _ => None,
    }
}

fn flat_escape(seg: &str) -> String {
    seg.replace('~', "~0").replace('/', "~1")
}

fn join_path(parent: &str, seg: &str) -> String {
    let seg = flat_escape(seg);
    if parent.is_empty() {
        seg
    } else {
        format!("{parent}/{seg}")
    }
}

fn insert_legacy_scalar(
    conn: &mut diesel::sqlite::SqliteConnection,
    scope: &str,
    owner: &str,
    path: &str,
    kind: &str,
    value_text: Option<&str>,
    report: &mut MigrationReport,
) -> Result<(), String> {
    diesel::sql_query(
        "INSERT INTO legacy_values (scope, owner_key, path, kind, value_text) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(scope, owner_key, path) DO UPDATE SET kind=excluded.kind, value_text=excluded.value_text",
    )
    .bind::<Text, _>(scope)
    .bind::<Text, _>(owner)
    .bind::<Text, _>(path)
    .bind::<Text, _>(kind)
    .bind::<diesel::sql_types::Nullable<Text>, _>(value_text)
    .execute(conn)
    .map_err(|e| e.to_string())?;
    report.legacy_values += 1;
    Ok(())
}

fn flatten_value(
    conn: &mut diesel::sqlite::SqliteConnection,
    scope: &str,
    owner: &str,
    path: &str,
    value: &Value,
    report: &mut MigrationReport,
) -> Result<(), String> {
    match value {
        Value::Object(map) => {
            if map.is_empty() {
                insert_legacy_scalar(conn, scope, owner, path, "empty_object", None, report)?;
            } else {
                for (k, v) in map {
                    let child = join_path(path, k);
                    flatten_value(conn, scope, owner, &child, v, report)?;
                }
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                insert_legacy_scalar(conn, scope, owner, path, "empty_array", None, report)?;
            } else {
                for (i, v) in arr.iter().enumerate() {
                    let child = join_path(path, &i.to_string());
                    flatten_value(conn, scope, owner, &child, v, report)?;
                }
            }
        }
        Value::Null => insert_legacy_scalar(conn, scope, owner, path, "null", None, report)?,
        Value::Bool(b) => insert_legacy_scalar(
            conn,
            scope,
            owner,
            path,
            "bool",
            Some(if *b { "true" } else { "false" }),
            report,
        )?,
        Value::Number(n) => {
            let kind = if n.is_i64() || n.is_u64() {
                "int"
            } else {
                "real"
            };
            insert_legacy_scalar(conn, scope, owner, path, kind, Some(&n.to_string()), report)?;
        }
        Value::String(s) => {
            insert_legacy_scalar(conn, scope, owner, path, "text", Some(s), report)?
        }
    }
    Ok(())
}

pub(super) fn flatten_replace(
    conn: &mut diesel::sqlite::SqliteConnection,
    scope: &str,
    owner: &str,
    value: &Value,
    now_ms: i64,
) -> Result<(), String> {
    let _ = now_ms;
    diesel::sql_query("DELETE FROM legacy_values WHERE scope = ?1 AND owner_key = ?2")
        .bind::<Text, _>(scope)
        .bind::<Text, _>(owner)
        .execute(conn)
        .map_err(|e| e.to_string())?;
    let mut report = MigrationReport::default();
    flatten_value(conn, scope, owner, "$", value, &mut report)
}

fn setting_uses_legacy_fallback(key: &str) -> bool {
    matches!(
        key,
        "storeProducts"
            | "storeLists"
            | "storeTransactions"
            | "storeTrxCounter"
            | "cpanelRoles"
            | "stickerCommands"
            | "notifMakan"
            | "notifTidur"
            | "autoai"
            | "autoai_personas"
            | "autoai_global"
            | "guilds"
            | "clans"
    )
}

pub(super) fn import_setting_full(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Value,
    report: &mut MigrationReport,
) -> Result<(), String> {
    import_setting(conn, key, value, report)?;
    if setting_uses_legacy_fallback(key) {
        flatten_value(conn, "setting", key, "$", value, report)?;
    }
    Ok(())
}

fn upsert_setting_typed(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Value,
) -> Result<bool, String> {
    let Some((is_int, iv, rv, tv)) = scalar(value) else {
        return Ok(false);
    };
    let kind = match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_i64() || n.is_u64() => "int",
        Value::Number(_) => "real",
        Value::String(_) => "text",
        _ => return Ok(false),
    };
    let _ = is_int;
    diesel::sql_query(
        "INSERT INTO settings_typed (\"key\", kind, bool_value, int_value, real_value, text_value, updated_at, revision, deleted, origin)
         VALUES (?1,?2,?3,?4,?5,?6,?7,1,0,'migrate')
         ON CONFLICT(\"key\") DO UPDATE SET kind=excluded.kind, bool_value=excluded.bool_value,
           int_value=excluded.int_value, real_value=excluded.real_value, text_value=excluded.text_value, updated_at=excluded.updated_at",
    )
    .bind::<Text, _>(key)
    .bind::<Text, _>(kind)
    .bind::<diesel::sql_types::Nullable<BigInt>, _>(if matches!(value, Value::Bool(_)) { Some(if matches!(value, Value::Bool(true)) {1} else {0}) } else { None })
    .bind::<diesel::sql_types::Nullable<BigInt>, _>(if kind == "int" { Some(iv) } else { None })
    .bind::<diesel::sql_types::Nullable<diesel::sql_types::Double>, _>(if kind == "real" { Some(rv) } else { None })
    .bind::<diesel::sql_types::Nullable<Text>, _>(if kind == "text" { Some(tv) } else { None })
    .bind::<BigInt, _>(now_ms())
    .execute(conn)
    .map_err(|e| e.to_string())?;
    Ok(true)
}

fn upsert_user_columns(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    obj: &Map<String, Value>,
    exp_override: Option<i64>,
) -> Result<(), String> {
    let get_str = |k: &str| obj.get(k).and_then(Value::as_str).map(str::to_string);
    let get_i = |k: &str| obj.get(k).and_then(Value::as_i64);
    let get_b = |k: &str| i64::from(obj.get(k).and_then(Value::as_bool).unwrap_or(false));
    let balance = get_i("balance").unwrap_or(0);
    let limit = get_i("limit").unwrap_or(99_999);
    let koin = get_i("koin").unwrap_or(balance);
    let energi = get_i("energi").unwrap_or(limit);
    let exp = exp_override.or(get_i("exp")).unwrap_or(0);
    let level = get_i("level").unwrap_or_else(|| {
        if exp < 0 {
            1
        } else {
            exp.div_euclid(10_000) + 1
        }
    });
    let clean = key.strip_prefix("lid:").unwrap_or(key);
    let is_lid = key.starts_with("lid:");
    let jid = get_str("jid").unwrap_or_else(|| {
        if is_lid {
            String::new()
        } else {
            key.to_string()
        }
    });
    let lid = get_str("lid").unwrap_or_else(|| {
        if is_lid {
            clean.to_string()
        } else {
            String::new()
        }
    });
    let number = get_str("number").unwrap_or_else(|| {
        if is_lid {
            String::new()
        } else {
            key.to_string()
        }
    });
    diesel::sql_query(
        "INSERT INTO users (user_key, jid, lid, number, name, koin, saldo, energi, exp, level, is_premium, is_partner, is_banned, is_registered, reg_name, reg_age, reg_gender, registered_at, last_registered_at, registration_count, has_claimed_register_reward, unregistered_at, last_seen, clan_id, birthday, tempmail, active_days, updated_at, revision, deleted, origin)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,1,0,'migrate')
         ON CONFLICT(user_key) DO UPDATE SET jid=excluded.jid, lid=excluded.lid, number=excluded.number,
           name=excluded.name, koin=excluded.koin, saldo=excluded.saldo, energi=excluded.energi,
           exp=excluded.exp, level=excluded.level, updated_at=excluded.updated_at",
    )
    .bind::<Text, _>(key)
    .bind::<Text, _>(jid)
    .bind::<Text, _>(lid)
    .bind::<Text, _>(number)
    .bind::<Text, _>(get_str("name").unwrap_or_else(|| "Unknown".into()))
    .bind::<BigInt, _>(koin)
    .bind::<BigInt, _>(get_i("saldo").unwrap_or(0))
    .bind::<BigInt, _>(energi)
    .bind::<BigInt, _>(exp)
    .bind::<BigInt, _>(level)
    .bind::<BigInt, _>(get_b("isPremium"))
    .bind::<BigInt, _>(get_b("isPartner"))
    .bind::<BigInt, _>(get_b("isBanned"))
    .bind::<BigInt, _>(get_b("isRegistered"))
    .bind::<diesel::sql_types::Nullable<Text>, _>(get_str("regName"))
    .bind::<diesel::sql_types::Nullable<Text>, _>(get_str("regAge"))
    .bind::<diesel::sql_types::Nullable<Text>, _>(get_str("regGender"))
    .bind::<diesel::sql_types::Nullable<Text>, _>(get_str("registeredAt"))
    .bind::<diesel::sql_types::Nullable<Text>, _>(get_str("lastRegisteredAt"))
    .bind::<BigInt, _>(get_i("registrationCount").unwrap_or(0))
    .bind::<BigInt, _>(get_b("hasClaimedRegisterReward"))
    .bind::<diesel::sql_types::Nullable<Text>, _>(get_str("unregisteredAt"))
    .bind::<diesel::sql_types::Nullable<Text>, _>(get_str("lastSeen"))
    .bind::<diesel::sql_types::Nullable<Text>, _>(get_str("clanId"))
    .bind::<diesel::sql_types::Nullable<Text>, _>(get_str("birthday"))
    .bind::<diesel::sql_types::Nullable<Text>, _>(get_str("tempmail"))
    .bind::<BigInt, _>(get_i("activeDays").unwrap_or(0))
    .bind::<BigInt, _>(now_ms())
    .execute(conn)
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn upsert_user_rpg(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    rpg: &Map<String, Value>,
) -> Result<(), String> {
    let i = |k: &str, d: i64| rpg.get(k).and_then(Value::as_i64).unwrap_or(d);
    let s = |k: &str| rpg.get(k).and_then(Value::as_str).map(str::to_string);
    let garden = rpg.get("garden").and_then(Value::as_object);
    let max_plots = garden
        .and_then(|g| g.get("maxPlots"))
        .and_then(Value::as_u64)
        .unwrap_or(3) as i64;
    diesel::sql_query(
        "INSERT INTO user_rpg (user_key, stamina, max_stamina, health, max_health, mana, max_mana, attack, defense, luck, bank, spouse_key, married_at, love, guild_id, last_hourly, garden_max_plots, updated_at, revision, deleted, origin)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,1,0,'migrate')
         ON CONFLICT(user_key) DO UPDATE SET stamina=excluded.stamina, health=excluded.health, bank=excluded.bank, updated_at=excluded.updated_at",
    )
    .bind::<Text, _>(key)
    .bind::<BigInt, _>(i("stamina", 100))
    .bind::<BigInt, _>(i("maxStamina", 100))
    .bind::<BigInt, _>(i("health", 100))
    .bind::<BigInt, _>(i("maxHealth", 100))
    .bind::<BigInt, _>(i("mana", 100))
    .bind::<BigInt, _>(i("maxMana", 100))
    .bind::<BigInt, _>(i("attack", 10))
    .bind::<BigInt, _>(i("defense", 5))
    .bind::<BigInt, _>(i("luck", 5))
    .bind::<BigInt, _>(i("bank", 0))
    .bind::<diesel::sql_types::Nullable<Text>, _>(s("spouse"))
    .bind::<diesel::sql_types::Nullable<BigInt>, _>(rpg.get("marriedAt").and_then(Value::as_i64))
    .bind::<BigInt, _>(i("love", 0))
    .bind::<diesel::sql_types::Nullable<Text>, _>(s("guildId"))
    .bind::<diesel::sql_types::Nullable<BigInt>, _>(rpg.get("lastHourly").and_then(Value::as_i64))
    .bind::<BigInt, _>(max_plots)
    .bind::<BigInt, _>(now_ms())
    .execute(conn)
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn import_rpg_children(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    rpg: &Map<String, Value>,
    report: &mut MigrationReport,
) -> Result<(), String> {
    static KNOWN: &[&str] = &[
        "stamina",
        "maxStamina",
        "health",
        "maxHealth",
        "mana",
        "maxMana",
        "attack",
        "defense",
        "luck",
        "bank",
        "spouse",
        "marriedAt",
        "love",
        "guildId",
        "lastHourly",
        "garden",
        "pet",
        "petStorage",
        "expeditions",
        "enchants",
        "dailyChallenge",
        "exp",
        "level",
    ];
    if let Some(garden) = rpg.get("garden").and_then(Value::as_object) {
        if let Some(plots) = garden.get("plots").and_then(Value::as_array) {
            for (idx, plot) in plots.iter().enumerate() {
                let crop = plot.get("crop").and_then(Value::as_str).unwrap_or_default();
                let planted = plot.get("plantedAt").and_then(Value::as_i64).unwrap_or(0);
                if !crop.is_empty() {
                    diesel::sql_query("INSERT INTO user_garden_plots (user_key, plot_index, crop, planted_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,1,0,'migrate') ON CONFLICT(user_key, plot_index) DO UPDATE SET crop=excluded.crop, planted_at=excluded.planted_at")
                        .bind::<Text, _>(key)
                        .bind::<BigInt, _>(idx as i64)
                        .bind::<Text, _>(crop)
                        .bind::<BigInt, _>(planted)
                        .bind::<BigInt, _>(now_ms())
                        .execute(conn).map_err(|e| e.to_string())?;
                }
            }
        }
    }
    if let Some(pet) = rpg.get("pet").and_then(Value::as_object) {
        let stats = pet.get("stats").and_then(Value::as_object);
        let si = |k: &str| {
            stats
                .and_then(|s| s.get(k))
                .and_then(Value::as_i64)
                .unwrap_or(0)
        };
        diesel::sql_query("INSERT INTO user_pets (user_key, pet_type, name, level, exp, hunger, attack, defense, luck, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,1,0,'migrate') ON CONFLICT(user_key) DO UPDATE SET pet_type=excluded.pet_type, name=excluded.name, level=excluded.level, exp=excluded.exp, hunger=excluded.hunger, attack=excluded.attack, defense=excluded.defense, luck=excluded.luck, updated_at=excluded.updated_at")
            .bind::<Text, _>(key)
            .bind::<Text, _>(pet.get("type").and_then(Value::as_str).unwrap_or("cat"))
            .bind::<Text, _>(pet.get("name").and_then(Value::as_str).unwrap_or(""))
            .bind::<BigInt, _>(pet.get("level").and_then(Value::as_i64).unwrap_or(1))
            .bind::<BigInt, _>(pet.get("exp").and_then(Value::as_i64).unwrap_or(0))
            .bind::<BigInt, _>(pet.get("hunger").and_then(Value::as_i64).unwrap_or(0))
            .bind::<BigInt, _>(si("attack"))
            .bind::<BigInt, _>(si("defense"))
            .bind::<BigInt, _>(si("luck"))
            .bind::<BigInt, _>(now_ms())
            .execute(conn).map_err(|e| e.to_string())?;
    }
    if let Some(storage) = rpg.get("petStorage").and_then(Value::as_array) {
        for pet in storage {
            let stats = pet.get("stats").and_then(Value::as_object);
            let si = |k: &str| stats.and_then(|s| s.get(k)).and_then(Value::as_i64);
            diesel::sql_query("INSERT INTO user_pet_storage (user_key, pet_type, name, level, exp, hunger, attack, defense, luck, birth_date, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,1,0,'migrate')")
                .bind::<Text, _>(key)
                .bind::<Text, _>(pet.get("type").and_then(Value::as_str).unwrap_or("cat"))
                .bind::<Text, _>(pet.get("name").and_then(Value::as_str).unwrap_or(""))
                .bind::<BigInt, _>(pet.get("level").and_then(Value::as_i64).unwrap_or(1))
                .bind::<BigInt, _>(pet.get("exp").and_then(Value::as_i64).unwrap_or(0))
                .bind::<BigInt, _>(pet.get("hunger").and_then(Value::as_i64).unwrap_or(100))
                .bind::<diesel::sql_types::Nullable<BigInt>, _>(si("attack"))
                .bind::<diesel::sql_types::Nullable<BigInt>, _>(si("defense"))
                .bind::<diesel::sql_types::Nullable<BigInt>, _>(si("luck"))
                .bind::<BigInt, _>(pet.get("birthDate").and_then(Value::as_i64).unwrap_or(0))
                .bind::<BigInt, _>(now_ms())
                .execute(conn).map_err(|e| e.to_string())?;
        }
    }
    if let Some(trips) = rpg.get("expeditions").and_then(Value::as_array) {
        for trip in trips {
            diesel::sql_query("INSERT INTO user_expeditions (user_key, kind, started_at, duration, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,1,0,'migrate')")
                .bind::<Text, _>(key)
                .bind::<Text, _>(trip.get("type").and_then(Value::as_str).unwrap_or(""))
                .bind::<BigInt, _>(trip.get("startedAt").and_then(Value::as_i64).unwrap_or(0))
                .bind::<BigInt, _>(trip.get("duration").and_then(Value::as_i64).unwrap_or(0))
                .bind::<BigInt, _>(now_ms())
                .execute(conn).map_err(|e| e.to_string())?;
        }
    }
    if let Some(ench) = rpg.get("enchants").and_then(Value::as_object) {
        for (item, lv) in ench {
            if let Some(level) = lv.as_i64() {
                diesel::sql_query("INSERT INTO user_enchants (user_key, item, level, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(user_key, item) DO UPDATE SET level=excluded.level")
                    .bind::<Text, _>(key).bind::<Text, _>(item).bind::<BigInt, _>(level).bind::<BigInt, _>(now_ms())
                    .execute(conn).map_err(|e| e.to_string())?;
            } else {
                let p = format!("rpg/enchants/{}", flat_escape(item));
                flatten_value(conn, "user", key, &p, lv, report)?;
            }
        }
    }
    if let Some(dc) = rpg.get("dailyChallenge").and_then(Value::as_object) {
        let reward = dc.get("reward").and_then(Value::as_object);
        diesel::sql_query("INSERT INTO user_daily_challenge (user_key, name, challenge_type, target, reward_gold, reward_exp, progress, date_key, claimed, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,1,0,'migrate') ON CONFLICT(user_key) DO UPDATE SET name=excluded.name, challenge_type=excluded.challenge_type, target=excluded.target, reward_gold=excluded.reward_gold, reward_exp=excluded.reward_exp, progress=excluded.progress, date_key=excluded.date_key, claimed=excluded.claimed, updated_at=excluded.updated_at")
            .bind::<Text, _>(key)
            .bind::<Text, _>(dc.get("name").and_then(Value::as_str).unwrap_or(""))
            .bind::<Text, _>(dc.get("type").and_then(Value::as_str).unwrap_or(""))
            .bind::<BigInt, _>(dc.get("target").and_then(Value::as_i64).unwrap_or(0))
            .bind::<BigInt, _>(reward.and_then(|r| r.get("gold")).and_then(Value::as_i64).unwrap_or(0))
            .bind::<BigInt, _>(reward.and_then(|r| r.get("exp")).and_then(Value::as_i64).unwrap_or(0))
            .bind::<BigInt, _>(dc.get("progress").and_then(Value::as_i64).unwrap_or(0))
            .bind::<Text, _>(dc.get("date").and_then(Value::as_str).unwrap_or(""))
            .bind::<BigInt, _>(i64::from(dc.get("claimed").and_then(Value::as_bool).unwrap_or(false)))
            .bind::<BigInt, _>(now_ms())
            .execute(conn).map_err(|e| e.to_string())?;
    }
    for (k, v) in rpg {
        if !KNOWN.contains(&k.as_str()) {
            if let Some((kind, text)) = scalar_kind_text(v) {
                diesel::sql_query("INSERT INTO user_rpg_misc (user_key, \"key\", kind, value_text, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,1,0,'migrate') ON CONFLICT(user_key, \"key\") DO UPDATE SET kind=excluded.kind, value_text=excluded.value_text")
                    .bind::<Text, _>(key).bind::<Text, _>(k).bind::<Text, _>(kind).bind::<diesel::sql_types::Nullable<Text>, _>(text).bind::<BigInt, _>(now_ms())
                    .execute(conn).map_err(|e| e.to_string())?;
            } else {
                flatten_value(
                    conn,
                    "user",
                    key,
                    &format!("rpg/{}", flat_escape(k)),
                    v,
                    report,
                )?;
            }
        }
    }
    Ok(())
}

fn import_user(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Value,
    report: &mut MigrationReport,
) -> Result<(), String> {
    let Some(obj) = value.as_object() else {
        flatten_value(conn, "user", key, "$", value, report)?;
        return Ok(());
    };
    static KNOWN: &[&str] = &[
        "jid",
        "lid",
        "number",
        "name",
        "koin",
        "saldo",
        "energi",
        "exp",
        "level",
        "isPremium",
        "isPartner",
        "isBanned",
        "isRegistered",
        "regName",
        "regAge",
        "regGender",
        "registeredAt",
        "lastRegisteredAt",
        "registrationCount",
        "hasClaimedRegisterReward",
        "unregisteredAt",
        "lastSeen",
        "clanId",
        "birthday",
        "tempmail",
        "activeDays",
        "balance",
        "limit",
        "rpg",
        "inventory",
        "settings",
        "unlockedFeatures",
        "access",
        "cooldowns",
        "afk",
        "compare_session",
        "dungeon_session",
        "kyubigame_session",
        "stickerly_session",
    ];
    let rpg_opt = obj.get("rpg").and_then(Value::as_object);
    let rpg_exp = rpg_opt.and_then(|r| r.get("exp")).and_then(Value::as_i64);
    upsert_user_columns(conn, key, obj, rpg_exp)?;
    if let Some(rpg) = rpg_opt {
        upsert_user_rpg(conn, key, rpg)?;
        import_rpg_children(conn, key, rpg, report)?;
    }
    if let Some(inv) = obj.get("inventory").and_then(Value::as_object) {
        for (item, qty) in inv {
            if let Some(q) = qty.as_i64().filter(|q| *q >= 0) {
                diesel::sql_query("INSERT INTO user_inventory (user_key, item, qty, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(user_key, item) DO UPDATE SET qty=excluded.qty")
                    .bind::<Text, _>(key).bind::<Text, _>(item).bind::<BigInt, _>(q).bind::<BigInt, _>(now_ms())
                    .execute(conn).map_err(|e| e.to_string())?;
                report.inventory_rows += 1;
            } else {
                flatten_value(
                    conn,
                    "user",
                    key,
                    &format!("inventory/{}", flat_escape(item)),
                    qty,
                    report,
                )?;
            }
        }
    }
    if let Some(settings) = obj.get("settings").and_then(Value::as_object) {
        let lu = settings
            .get("levelupNotif")
            .and_then(Value::as_bool)
            .map(i64::from);
        let rlu = settings
            .get("rpgLevelupNotif")
            .and_then(Value::as_bool)
            .map(i64::from);
        if lu.is_some() || rlu.is_some() {
            diesel::sql_query("INSERT INTO user_settings (user_key, levelup_notif, rpg_levelup_notif, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(user_key) DO UPDATE SET levelup_notif=excluded.levelup_notif, rpg_levelup_notif=excluded.rpg_levelup_notif")
                .bind::<Text, _>(key)
                .bind::<diesel::sql_types::Nullable<BigInt>, _>(lu)
                .bind::<diesel::sql_types::Nullable<BigInt>, _>(rlu)
                .bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
        }
        for (k, v) in settings {
            if k != "levelupNotif" && k != "rpgLevelupNotif" {
                flatten_value(
                    conn,
                    "user",
                    key,
                    &format!("settings/{}", flat_escape(k)),
                    v,
                    report,
                )?;
            }
        }
    }
    if let Some(feats) = obj.get("unlockedFeatures").and_then(Value::as_array) {
        for feat in feats.iter().filter_map(Value::as_str) {
            diesel::sql_query("INSERT OR IGNORE INTO user_features (user_key, feature, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate')")
                .bind::<Text, _>(key).bind::<Text, _>(feat).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
        }
    }
    if let Some(access) = obj.get("access").and_then(Value::as_array) {
        for a in access {
            let cmd = a.get("cmd").and_then(Value::as_str).unwrap_or("");
            if !cmd.is_empty() {
                let exp = match a.get("expired") {
                    Some(Value::Null) | None => None,
                    Some(v) => v.as_i64(),
                };
                diesel::sql_query("INSERT INTO user_access (user_key, cmd, expired_ms, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(user_key, cmd) DO UPDATE SET expired_ms=excluded.expired_ms")
                    .bind::<Text, _>(key).bind::<Text, _>(cmd).bind::<diesel::sql_types::Nullable<BigInt>, _>(exp).bind::<BigInt, _>(now_ms())
                    .execute(conn).map_err(|e| e.to_string())?;
            }
        }
    }
    if let Some(cd) = obj.get("cooldowns").and_then(Value::as_object) {
        for (cmd, until) in cd {
            if let Some(u) = until.as_i64() {
                diesel::sql_query("INSERT INTO user_cooldowns (user_key, command, until_ms, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(user_key, command) DO UPDATE SET until_ms=excluded.until_ms")
                    .bind::<Text, _>(key).bind::<Text, _>(cmd).bind::<BigInt, _>(u).bind::<BigInt, _>(now_ms())
                    .execute(conn).map_err(|e| e.to_string())?;
            }
        }
    }
    if let Some(afk) = obj.get("afk").and_then(Value::as_object) {
        diesel::sql_query("INSERT INTO user_afk (user_key, reason, since, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(user_key) DO UPDATE SET reason=excluded.reason, since=excluded.since")
            .bind::<Text, _>(key)
            .bind::<diesel::sql_types::Nullable<Text>, _>(afk.get("reason").and_then(Value::as_str))
            .bind::<diesel::sql_types::Nullable<BigInt>, _>(afk.get("since").and_then(Value::as_i64))
            .bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
    }
    for (k, v) in obj {
        if k == "dungeon_session"
            || k == "compare_session"
            || k == "kyubigame_session"
            || k == "stickerly_session"
        {
            report.dropped_ephemeral.push(format!("{key}.{k}"));
            continue;
        }
        if KNOWN.contains(&k.as_str()) {
            continue;
        }
        flatten_value(conn, "user", key, &flat_escape(k), v, report)?;
    }
    Ok(())
}

fn import_group(
    conn: &mut diesel::sqlite::SqliteConnection,
    jid: &str,
    value: &Value,
    report: &mut MigrationReport,
) -> Result<(), String> {
    let Some(obj) = value.as_object() else {
        flatten_value(conn, "group", jid, "$", value, report)?;
        return Ok(());
    };
    static KNOWN: &[&str] = &[
        "jid",
        "name",
        "welcome",
        "leave",
        "goodbye",
        "antilink",
        "antitoxic",
        "mute",
        "game",
        "rpg",
        "nsfw",
        "welcomeMsg",
        "goodbyeMsg",
        "intro",
        "lang",
        "botMode",
        "selfAdmin",
        "publicAdmin",
        "onlyAdmin",
        "warnings",
        "chatStats",
        "mutedMembers",
        "customReplies",
        "antilinkList",
        "toxicWords",
    ];
    let b = |k: &str| obj.get(k).and_then(Value::as_bool).map(i64::from);
    let s = |k: &str| obj.get(k).and_then(Value::as_str).map(str::to_string);
    diesel::sql_query("INSERT INTO groups (chat_jid, jid, name, welcome, leave, goodbye, antilink, antitoxic, mute, game, rpg, nsfw, welcome_msg, goodbye_msg, intro, lang, bot_mode, self_admin, public_admin, only_admin, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,1,0,'migrate') ON CONFLICT(chat_jid) DO UPDATE SET name=excluded.name, rpg=excluded.rpg, updated_at=excluded.updated_at")
        .bind::<Text, _>(jid).bind::<Text, _>(s("jid").unwrap_or_else(|| jid.into())).bind::<Text, _>(s("name").unwrap_or_else(|| "Unknown Group".into()))
        .bind::<diesel::sql_types::Nullable<BigInt>, _>(b("welcome")).bind::<diesel::sql_types::Nullable<BigInt>, _>(b("leave")).bind::<diesel::sql_types::Nullable<BigInt>, _>(b("goodbye"))
        .bind::<diesel::sql_types::Nullable<BigInt>, _>(b("antilink")).bind::<diesel::sql_types::Nullable<BigInt>, _>(b("antitoxic")).bind::<diesel::sql_types::Nullable<BigInt>, _>(b("mute"))
        .bind::<diesel::sql_types::Nullable<BigInt>, _>(b("game")).bind::<diesel::sql_types::Nullable<BigInt>, _>(b("rpg")).bind::<diesel::sql_types::Nullable<BigInt>, _>(b("nsfw"))
        .bind::<diesel::sql_types::Nullable<Text>, _>(s("welcomeMsg")).bind::<diesel::sql_types::Nullable<Text>, _>(s("goodbyeMsg")).bind::<diesel::sql_types::Nullable<Text>, _>(s("intro"))
        .bind::<diesel::sql_types::Nullable<Text>, _>(s("lang")).bind::<diesel::sql_types::Nullable<Text>, _>(s("botMode"))
        .bind::<diesel::sql_types::Nullable<BigInt>, _>(b("selfAdmin")).bind::<diesel::sql_types::Nullable<BigInt>, _>(b("publicAdmin")).bind::<diesel::sql_types::Nullable<BigInt>, _>(b("onlyAdmin"))
        .bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
    let mut warning_entries: Vec<(String, Option<String>, Option<String>, i64)> = Vec::new();
    if let Some(warns) = obj.get("warnings") {
        match warns {
            Value::Array(items) => {
                for w in items {
                    warning_entries.push((
                        w.get("user")
                            .or_else(|| w.get("user_key"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        w.get("reason").and_then(Value::as_str).map(str::to_string),
                        w.get("by")
                            .or_else(|| w.get("createdBy"))
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        w.get("time")
                            .or_else(|| w.get("createdAt"))
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                    ));
                }
            }
            Value::Object(map) => {
                for (user, list) in map {
                    let Some(items) = list.as_array() else {
                        continue;
                    };
                    for w in items {
                        warning_entries.push((
                            user.clone(),
                            w.get("reason").and_then(Value::as_str).map(str::to_string),
                            w.get("by")
                                .or_else(|| w.get("createdBy"))
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            w.get("time")
                                .or_else(|| w.get("createdAt"))
                                .and_then(Value::as_i64)
                                .unwrap_or(0),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    for (user, reason, by, at) in warning_entries {
        diesel::sql_query("INSERT INTO group_warnings (chat_jid, user_key, reason, created_by, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,1,0,'migrate')")
            .bind::<Text, _>(jid).bind::<Text, _>(user)
            .bind::<diesel::sql_types::Nullable<Text>, _>(reason).bind::<diesel::sql_types::Nullable<Text>, _>(by).bind::<BigInt, _>(at).bind::<BigInt, _>(now_ms())
            .execute(conn).map_err(|e| e.to_string())?;
    }
    if let Some(stats) = obj.get("chatStats").and_then(Value::as_object) {
        for (user, count) in stats {
            let c = count
                .as_i64()
                .or_else(|| count.get("count").and_then(Value::as_i64));
            if let Some(c) = c {
                diesel::sql_query("INSERT INTO group_chat_stats (chat_jid, user_key, messages, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(chat_jid, user_key) DO UPDATE SET messages=excluded.messages")
                    .bind::<Text, _>(jid).bind::<Text, _>(user).bind::<BigInt, _>(c).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
            } else {
                flatten_value(
                    conn,
                    "group",
                    jid,
                    &format!("chatStats/{}", flat_escape(user)),
                    count,
                    report,
                )?;
            }
        }
    }
    if let Some(muted) = obj.get("mutedMembers").and_then(Value::as_array) {
        for m in muted.iter().filter_map(Value::as_str) {
            diesel::sql_query("INSERT OR IGNORE INTO group_muted_members (chat_jid, user_key, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate')")
                .bind::<Text, _>(jid).bind::<Text, _>(m).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
        }
    }
    if let Some(replies) = obj.get("customReplies") {
        let mut pairs: Vec<(String, String, Option<String>, i64)> = Vec::new();
        match replies {
            Value::Array(arr) => {
                for r in arr {
                    let trigger = r.get("trigger").and_then(Value::as_str).unwrap_or("");
                    let text = r.get("reply").and_then(Value::as_str).unwrap_or("");
                    if trigger.is_empty() {
                        continue;
                    }
                    pairs.push((
                        trigger.to_lowercase(),
                        text.to_string(),
                        r.get("createdBy")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        r.get("createdAt")
                            .and_then(Value::as_i64)
                            .unwrap_or_else(now_ms),
                    ));
                }
            }
            Value::Object(map) => {
                for (trigger, reply) in map {
                    if let Some(text) = reply.as_str() {
                        pairs.push((trigger.clone(), text.to_string(), None, now_ms()));
                    } else {
                        flatten_value(
                            conn,
                            "group",
                            jid,
                            &format!("customReplies/{}", flat_escape(trigger)),
                            reply,
                            report,
                        )?;
                    }
                }
            }
            _ => {}
        }
        for (trigger, text, by, at) in pairs {
            diesel::sql_query("INSERT INTO group_custom_replies (chat_jid, trigger, reply_text, created_by, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,1,0,'migrate') ON CONFLICT(chat_jid, trigger) DO UPDATE SET reply_text=excluded.reply_text")
                .bind::<Text, _>(jid).bind::<Text, _>(trigger).bind::<Text, _>(text)
                .bind::<diesel::sql_types::Nullable<Text>, _>(by).bind::<BigInt, _>(at).bind::<BigInt, _>(now_ms())
                .execute(conn).map_err(|e| e.to_string())?;
        }
    }
    for (key, table, col) in [
        ("antilinkList", "group_antilink_rules", "pattern"),
        ("toxicWords", "group_toxic_words", "word"),
    ] {
        if let Some(arr) = obj.get(key).and_then(Value::as_array) {
            for item in arr.iter().filter_map(Value::as_str) {
                let sql = format!(
                    "INSERT OR IGNORE INTO {table} (chat_jid, {col}, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate')"
                );
                diesel::sql_query(sql)
                    .bind::<Text, _>(jid)
                    .bind::<Text, _>(item)
                    .bind::<BigInt, _>(now_ms())
                    .execute(conn)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    for (k, v) in obj {
        if KNOWN.contains(&k.as_str()) {
            continue;
        }
        if let Some((kind, text)) = scalar_kind_text(v) {
            diesel::sql_query("INSERT INTO group_settings (chat_jid, \"key\", kind, value_text, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,1,0,'migrate') ON CONFLICT(chat_jid, \"key\") DO UPDATE SET kind=excluded.kind, value_text=excluded.value_text")
                .bind::<Text, _>(jid)
                .bind::<Text, _>(k)
                .bind::<Text, _>(kind)
                .bind::<diesel::sql_types::Nullable<Text>, _>(text)
                .bind::<BigInt, _>(now_ms())
                .execute(conn)
                .map_err(|e| e.to_string())?;
        } else {
            flatten_value(conn, "group", jid, &flat_escape(k), v, report)?;
        }
    }
    Ok(())
}

fn canon_key(s: &str) -> String {
    if let Some(k) = crate::pipeline::normalize_user_key(s) {
        return k;
    }
    if s.chars().all(|c| c.is_ascii_digit()) {
        if let Some(k) = crate::pipeline::normalize_user_key(&format!("{s}@s.whatsapp.net")) {
            return k;
        }
    }
    s.to_string()
}

fn insert_premium_like(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    value: &Value,
    report: &mut MigrationReport,
) -> Result<(), String> {
    let list: Vec<&Value> = match value {
        Value::Array(a) => a.iter().collect(),
        Value::Object(o) => o
            .get("premium")
            .or_else(|| o.get("partner"))
            .or_else(|| o.get("users"))
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_else(|| o.values().collect()),
        _ => vec![value],
    };
    for entry in list {
        let (id, expired, added) = match entry {
            Value::String(s) => (canon_key(s), None, now_ms()),
            Value::Object(o) => {
                let id = o
                    .get("id")
                    .or_else(|| o.get("jid"))
                    .or_else(|| o.get("number"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let exp = o
                    .get("expired")
                    .or_else(|| o.get("expiredAt"))
                    .and_then(Value::as_i64);
                let add = o
                    .get("addedAt")
                    .and_then(Value::as_i64)
                    .unwrap_or_else(now_ms);
                (canon_key(id), exp, add)
            }
            _ => continue,
        };
        if id.is_empty() {
            continue;
        }
        let sql = format!(
            "INSERT INTO {table} (user_key, expired_at, added_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(user_key) DO UPDATE SET expired_at=excluded.expired_at, added_at=excluded.added_at"
        );
        diesel::sql_query(sql)
            .bind::<Text, _>(id)
            .bind::<diesel::sql_types::Nullable<BigInt>, _>(expired)
            .bind::<BigInt, _>(added)
            .bind::<BigInt, _>(now_ms())
            .execute(conn)
            .map_err(|e| e.to_string())?;
    }
    let _ = report;
    Ok(())
}

fn import_setting(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Value,
    report: &mut MigrationReport,
) -> Result<(), String> {
    match key {
        "ownerNumbers" | "ownerNames" | "owners" => {
            if let Some(arr) = value.as_array() {
                for o in arr {
                    let (id, name) = match o {
                        Value::String(s) => (canon_key(s), None),
                        Value::Object(m) => {
                            let id = m
                                .get("id")
                                .or_else(|| m.get("number"))
                                .or_else(|| m.get("jid"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let nm = m.get("name").and_then(Value::as_str);
                            (canon_key(id), nm.map(str::to_string))
                        }
                        _ => continue,
                    };
                    if !id.is_empty() {
                        diesel::sql_query("INSERT INTO owner_users (user_key, display_name, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate') ON CONFLICT(user_key) DO UPDATE SET display_name=COALESCE(excluded.display_name, owner_users.display_name)")
                            .bind::<Text, _>(id)
                            .bind::<diesel::sql_types::Nullable<Text>, _>(name)
                            .bind::<BigInt, _>(now_ms())
                            .execute(conn).map_err(|e| e.to_string())?;
                    }
                }
            } else if let Some(obj) = value.as_object() {
                for (k, v) in obj {
                    let id = canon_key(k);
                    let name = v.as_str().map(str::to_string);
                    diesel::sql_query("INSERT INTO owner_users (user_key, display_name, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate') ON CONFLICT(user_key) DO UPDATE SET display_name=COALESCE(excluded.display_name, owner_users.display_name)")
                        .bind::<Text, _>(id).bind::<diesel::sql_types::Nullable<Text>, _>(name).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
                }
            }
        }
        "premiumUsers" | "premium" => insert_premium_like(conn, "premium_users", value, report)?,
        "partnerUsers" | "partner" | "partnerList" => {
            insert_premium_like(conn, "partner_users", value, report)?
        }
        "bannedUsers" => {
            let arr = value.as_array().cloned().unwrap_or_default();
            for b in arr {
                let (id, reason, at) = match b {
                    Value::String(s) => (canon_key(&s), None, now_ms()),
                    Value::Object(m) => {
                        let id = m
                            .get("id")
                            .or_else(|| m.get("jid"))
                            .or_else(|| m.get("number"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        (
                            canon_key(id),
                            m.get("reason").and_then(Value::as_str).map(str::to_string),
                            m.get("bannedAt")
                                .or_else(|| m.get("time"))
                                .and_then(Value::as_i64)
                                .unwrap_or(now_ms()),
                        )
                    }
                    _ => continue,
                };
                if !id.is_empty() {
                    diesel::sql_query("INSERT INTO banned_users (user_key, reason, banned_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(user_key) DO UPDATE SET reason=excluded.reason, banned_at=excluded.banned_at")
                        .bind::<Text, _>(id).bind::<diesel::sql_types::Nullable<Text>, _>(reason).bind::<BigInt, _>(at).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
                }
            }
        }
        "lidCache" => {
            if let Some(m) = value.as_object() {
                for (lid, pn) in m {
                    if let Some(pn) = pn.as_str() {
                        diesel::sql_query("INSERT INTO lid_cache (lid, pn, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate') ON CONFLICT(lid) DO UPDATE SET pn=excluded.pn")
                            .bind::<Text, _>(lid).bind::<Text, _>(pn).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
                    } else {
                        flatten_value(conn, "setting", key, &join_path("$", lid), pn, report)?;
                    }
                }
            } else {
                return flatten_value(conn, "setting", key, "$", value, report);
            }
        }
        "onlyThisGroup" => {
            let (jid, name, link) = match value {
                Value::String(s) => (s.clone(), None, None),
                Value::Object(m) => (
                    m.get("jid")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    m.get("name").and_then(Value::as_str).map(str::to_string),
                    m.get("link").and_then(Value::as_str).map(str::to_string),
                ),
                _ => return flatten_value(conn, "setting", key, "$", value, report),
            };
            diesel::sql_query("INSERT INTO only_this_groups (chat_jid, name, link, active, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,?4,1,0,'migrate') ON CONFLICT(chat_jid) DO UPDATE SET name=excluded.name, link=excluded.link, active=excluded.active")
                .bind::<Text, _>(jid).bind::<diesel::sql_types::Nullable<Text>, _>(name).bind::<diesel::sql_types::Nullable<Text>, _>(link).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
        }
        "botModes" => {
            if let Some(m) = value.as_object() {
                for (bot, mode) in m {
                    if let Some(mode) = mode.as_str() {
                        diesel::sql_query("INSERT INTO bot_modes (bot_key, mode, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate') ON CONFLICT(bot_key) DO UPDATE SET mode=excluded.mode")
                            .bind::<Text, _>(bot).bind::<Text, _>(mode).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        "selfGroups" | "publicGroups" | "botSelfGroups" | "botPublicGroups" => {
            let entries: Vec<(String, Vec<String>)> = match value {
                Value::Array(a) => vec![(
                    "main".to_string(),
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                )],
                Value::Object(m) => m
                    .iter()
                    .map(|(bot, v)| {
                        let groups = v
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect();
                        (bot.clone(), groups)
                    })
                    .collect(),
                _ => Vec::new(),
            };
            diesel::sql_query("DELETE FROM bot_mode_groups WHERE scope = ?1")
                .bind::<Text, _>(key)
                .execute(conn)
                .map_err(|e| e.to_string())?;
            for (bot, groups) in entries {
                for g in groups {
                    diesel::sql_query("INSERT OR IGNORE INTO bot_mode_groups (scope, bot_key, group_jid, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate')")
                        .bind::<Text, _>(key).bind::<Text, _>(&bot).bind::<Text, _>(&g).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
                }
            }
        }
        "capenergi" | "capprem" | "capfree" => {
            let table = match key {
                "capenergi" => "energy_caps",
                "capprem" => "premium_caps",
                _ => "free_caps",
            };
            let col = if table == "energy_caps" {
                "cost"
            } else {
                "value"
            };
            if let Some(m) = value.as_object() {
                for (plugin, v) in m {
                    if let Some(n) = v.as_i64() {
                        let sql = format!(
                            "INSERT INTO {table} (plugin, {col}, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate') ON CONFLICT(plugin) DO UPDATE SET {col}=excluded.{col}"
                        );
                        diesel::sql_query(sql)
                            .bind::<Text, _>(plugin)
                            .bind::<BigInt, _>(n)
                            .bind::<BigInt, _>(now_ms())
                            .execute(conn)
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        "sewa" => {
            if let Some(m) = value.as_object() {
                let enabled = i64::from(m.get("enabled").and_then(Value::as_bool).unwrap_or(false));
                diesel::sql_query("INSERT INTO sewa_global (id, enabled, updated_at, revision, deleted, origin) VALUES (1,?1,?2,1,0,'migrate') ON CONFLICT(id) DO UPDATE SET enabled=excluded.enabled")
                    .bind::<BigInt, _>(enabled).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
                if let Some(groups) = m.get("groups").and_then(Value::as_object) {
                    for (jid, g) in groups {
                        let gm = g.as_object();
                        let owner = gm
                            .and_then(|x| x.get("owner").or_else(|| x.get("owner_key")))
                            .and_then(Value::as_str)
                            .map(canon_key);
                        let exp = gm
                            .and_then(|x| x.get("expiresAt").or_else(|| x.get("expired")))
                            .and_then(Value::as_i64);
                        let name = gm.and_then(|x| x.get("name")).and_then(Value::as_str);
                        let added_at = gm.and_then(|x| x.get("addedAt")).and_then(Value::as_i64);
                        let added_by = gm.and_then(|x| x.get("addedBy")).and_then(Value::as_str);
                        let life = i64::from(
                            gm.and_then(|x| x.get("isLifetime"))
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                        );
                        let status = gm.and_then(|x| x.get("status")).and_then(Value::as_str);
                        diesel::sql_query("INSERT INTO sewa_groups (chat_jid, owner_key, expires_at, enabled, name, added_at, added_by, is_lifetime, status, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,?4,?5,?6,?7,?8,?9,1,0,'migrate') ON CONFLICT(chat_jid) DO UPDATE SET owner_key=excluded.owner_key, expires_at=excluded.expires_at, name=excluded.name, status=excluded.status")
                            .bind::<Text, _>(jid).bind::<diesel::sql_types::Nullable<Text>, _>(owner).bind::<diesel::sql_types::Nullable<BigInt>, _>(exp)
                            .bind::<diesel::sql_types::Nullable<Text>, _>(name.map(str::to_string)).bind::<diesel::sql_types::Nullable<BigInt>, _>(added_at)
                            .bind::<diesel::sql_types::Nullable<Text>, _>(added_by.map(str::to_string)).bind::<BigInt, _>(life).bind::<diesel::sql_types::Nullable<Text>, _>(status.map(str::to_string)).bind::<BigInt, _>(now_ms())
                            .execute(conn).map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        "guilds" => {
            if let Some(m) = value.as_object() {
                for (id, g) in m {
                    let go = g.as_object();
                    let name = go
                        .and_then(|x| x.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let leader = go
                        .and_then(|x| x.get("leader"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if name.is_empty() && leader.is_empty() {
                        continue;
                    }
                    let treasury = go
                        .and_then(|x| x.get("treasury"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let level = go
                        .and_then(|x| x.get("level"))
                        .and_then(Value::as_i64)
                        .unwrap_or(1);
                    let exp = go
                        .and_then(|x| x.get("exp"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let created = go
                        .and_then(|x| x.get("createdAt"))
                        .and_then(Value::as_i64)
                        .unwrap_or(now_ms());
                    diesel::sql_query("INSERT INTO guilds (id, name, leader_key, treasury, level, exp, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,1,0,'migrate') ON CONFLICT(id) DO UPDATE SET name=excluded.name, leader_key=excluded.leader_key, treasury=excluded.treasury, level=excluded.level, exp=excluded.exp")
                        .bind::<Text, _>(id).bind::<Text, _>(name).bind::<Text, _>(canon_key(leader)).bind::<BigInt, _>(treasury).bind::<BigInt, _>(level).bind::<BigInt, _>(exp).bind::<BigInt, _>(created).bind::<BigInt, _>(now_ms())
                        .execute(conn).map_err(|e| e.to_string())?;
                    report.guilds += 1;
                    if let Some(members) =
                        go.and_then(|x| x.get("members")).and_then(Value::as_array)
                    {
                        for mem in members.iter().filter_map(Value::as_str) {
                            diesel::sql_query("INSERT OR IGNORE INTO guild_members (guild_id, user_key, joined_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate')")
                                .bind::<Text, _>(id).bind::<Text, _>(canon_key(mem)).bind::<BigInt, _>(created).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
                        }
                    }
                }
            }
        }
        "clans" => {
            if let Some(m) = value.as_object() {
                for (id, c) in m {
                    let co = c.as_object();
                    let name = co
                        .and_then(|x| x.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let leader = co
                        .and_then(|x| x.get("leader"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if name.is_empty() && leader.is_empty() {
                        continue;
                    }
                    let emblem = co
                        .and_then(|x| x.get("emblem"))
                        .and_then(Value::as_str)
                        .unwrap_or("🏰");
                    let level = co
                        .and_then(|x| x.get("level"))
                        .and_then(Value::as_i64)
                        .unwrap_or(1);
                    let exp = co
                        .and_then(|x| x.get("exp"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let wins = co
                        .and_then(|x| x.get("wins"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let losses = co
                        .and_then(|x| x.get("losses"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let created = co
                        .and_then(|x| x.get("createdAt"))
                        .and_then(Value::as_i64)
                        .unwrap_or(now_ms());
                    diesel::sql_query("INSERT INTO clans (id, name, leader_key, emblem, level, exp, wins, losses, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,1,0,'migrate') ON CONFLICT(id) DO UPDATE SET name=excluded.name, leader_key=excluded.leader_key, emblem=excluded.emblem, level=excluded.level, exp=excluded.exp, wins=excluded.wins, losses=excluded.losses")
                        .bind::<Text, _>(id).bind::<Text, _>(name).bind::<Text, _>(canon_key(leader)).bind::<Text, _>(emblem).bind::<BigInt, _>(level).bind::<BigInt, _>(exp).bind::<BigInt, _>(wins).bind::<BigInt, _>(losses).bind::<BigInt, _>(created).bind::<BigInt, _>(now_ms())
                        .execute(conn).map_err(|e| e.to_string())?;
                    report.clans += 1;
                    if let Some(members) =
                        co.and_then(|x| x.get("members")).and_then(Value::as_array)
                    {
                        for mem in members.iter().filter_map(Value::as_str) {
                            diesel::sql_query("INSERT OR IGNORE INTO clan_members (clan_id, user_key, joined_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate')")
                                .bind::<Text, _>(id).bind::<Text, _>(canon_key(mem)).bind::<BigInt, _>(created).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
                        }
                    }
                }
            }
        }
        "jadibotSessions" => {
            if let Some(arr) = value.as_array() {
                for s in arr {
                    let owner = s
                        .get("owner")
                        .or_else(|| s.get("owner_key"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let num = s
                        .get("number")
                        .or_else(|| s.get("number_key"))
                        .or_else(|| s.get("jid"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if owner.is_empty() || num.is_empty() {
                        continue;
                    }
                    let scope = s
                        .get("scope")
                        .or_else(|| s.get("session_scope"))
                        .and_then(Value::as_str)
                        .unwrap_or("main:jadibot")
                        .to_string();
                    let status = s.get("status").and_then(Value::as_str).unwrap_or("active");
                    let created = s
                        .get("createdAt")
                        .and_then(Value::as_i64)
                        .unwrap_or(now_ms());
                    diesel::sql_query("INSERT INTO jadibot_sessions (owner_key, number_key, session_scope, status, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,1,0,'migrate') ON CONFLICT(owner_key, number_key) DO UPDATE SET status=excluded.status")
                        .bind::<Text, _>(canon_key(&owner)).bind::<Text, _>(canon_key(&num)).bind::<Text, _>(scope).bind::<Text, _>(status).bind::<BigInt, _>(created).bind::<BigInt, _>(now_ms())
                        .execute(conn).map_err(|e| e.to_string())?;
                }
            }
        }
        "jadibotLimits" => {
            if let Some(m) = value.as_object() {
                for (owner, limit) in m {
                    if let Some(n) = limit.as_i64() {
                        diesel::sql_query("INSERT INTO jadibot_limits (owner_key, max_sessions, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate') ON CONFLICT(owner_key) DO UPDATE SET max_sessions=excluded.max_sessions")
                            .bind::<Text, _>(canon_key(owner)).bind::<BigInt, _>(n).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        "githubMonitor" => import_github_monitor(conn, value)?,
        "storeProducts" => import_store_products(conn, value)?,
        "storeLists" => import_store_lists(conn, value)?,
        "storeTransactions" => import_store_transactions(conn, value)?,
        "storeTrxCounter" => {
            if let Some(n) = value.as_i64() {
                diesel::sql_query("INSERT INTO store_counters (name, value, updated_at, revision, deleted, origin) VALUES ('trx',?1,?2,1,0,'migrate') ON CONFLICT(name) DO UPDATE SET value=excluded.value")
                    .bind::<BigInt, _>(n).bind::<BigInt, _>(now_ms()).execute(conn).map_err(|e| e.to_string())?;
            }
        }
        "cpanelRoles" => import_cpanel_roles(conn, value)?,
        "stickerCommands" => import_sticker_commands(conn, value)?,
        "notifMakan" | "notifTidur" => import_notif(conn, key, value)?,
        "autoai" | "autoai_personas" | "autoai_global" => import_autoai(conn, key, value)?,
        _ => {
            if !upsert_setting_typed(conn, key, value)? {
                flatten_value(conn, "setting", key, "$", value, report)?;
            }
        }
    }
    Ok(())
}

fn import_github_monitor(
    conn: &mut diesel::sqlite::SqliteConnection,
    value: &Value,
) -> Result<(), String> {
    let now = now_ms();
    if let Some(groups) = value.get("groups").and_then(Value::as_object) {
        for (jid, cfg) in groups {
            let enabled = i64::from(cfg.get("enabled").and_then(Value::as_bool).unwrap_or(false));
            diesel::sql_query("INSERT INTO github_groups (chat_jid, enabled, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate') ON CONFLICT(chat_jid) DO UPDATE SET enabled=excluded.enabled, deleted=0")
                .bind::<Text, _>(jid).bind::<BigInt, _>(enabled).bind::<BigInt, _>(now).execute(conn).map_err(|e| e.to_string())?;
        }
    }
    if let Some(repos) = value.get("repos").and_then(Value::as_object) {
        for (repo, cfg) in repos {
            let Some(groups) = cfg.get("groups").and_then(Value::as_object) else {
                continue;
            };
            for (jid, g) in groups {
                let interval = g
                    .get("intervalMs")
                    .and_then(Value::as_i64)
                    .unwrap_or(900_000);
                diesel::sql_query("INSERT INTO github_watches (repo, chat_jid, interval_ms, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(repo, chat_jid) DO UPDATE SET interval_ms=excluded.interval_ms, deleted=0")
                    .bind::<Text, _>(repo).bind::<Text, _>(jid).bind::<BigInt, _>(interval).bind::<BigInt, _>(now).execute(conn).map_err(|e| e.to_string())?;
                let wid = query_i64(
                    conn,
                    "SELECT id AS n FROM github_watches WHERE repo=?1 AND chat_jid=?2",
                    repo,
                    jid,
                )?;
                if let Some(channels) = g.get("channels").and_then(Value::as_array) {
                    for ch in channels.iter().filter_map(Value::as_str) {
                        diesel::sql_query("INSERT INTO github_watch_channels (watch_id, channel_jid, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate') ON CONFLICT(watch_id, channel_jid) DO UPDATE SET deleted=0")
                            .bind::<BigInt, _>(wid).bind::<Text, _>(ch).bind::<BigInt, _>(now).execute(conn).map_err(|e| e.to_string())?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn query_i64(
    conn: &mut diesel::sqlite::SqliteConnection,
    sql: &str,
    a: &str,
    b: &str,
) -> Result<i64, String> {
    #[derive(QueryableByName)]
    struct N {
        #[diesel(sql_type = BigInt)]
        n: i64,
    }
    let rows: Vec<N> = diesel::sql_query(sql)
        .bind::<Text, _>(a)
        .bind::<Text, _>(b)
        .load(conn)
        .map_err(|e| e.to_string())?;
    Ok(rows.first().map(|r| r.n).unwrap_or(0))
}

fn import_store_products(
    conn: &mut diesel::sqlite::SqliteConnection,
    value: &Value,
) -> Result<(), String> {
    let now = now_ms();
    let Some(arr) = value.as_array() else {
        return Ok(());
    };
    for (idx, p) in arr.iter().enumerate() {
        let id = p
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("P{idx}"));
        let name = p.get("name").and_then(Value::as_str).unwrap_or("");
        let price = p.get("price").and_then(Value::as_i64).unwrap_or(0);
        let orig = p.get("originalPrice").and_then(Value::as_i64);
        let desc = p.get("description").and_then(Value::as_str);
        let ptype = p.get("type").and_then(Value::as_str);
        let detail = p.get("detail").and_then(Value::as_str);
        let image = p.get("image").and_then(Value::as_str);
        let video = p.get("video").and_then(Value::as_str);
        let stock = p.get("stock").and_then(Value::as_i64).unwrap_or(0);
        let active = p
            .get("active")
            .and_then(Value::as_bool)
            .map(i64::from)
            .unwrap_or(1);
        diesel::sql_query("INSERT INTO store_products (product_id, name, price, original_price, description, product_type, detail, image, video, stock, active, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,1,0,'migrate') ON CONFLICT(product_id) DO UPDATE SET name=excluded.name, price=excluded.price, stock=excluded.stock, active=excluded.active")
            .bind::<Text, _>(&id).bind::<Text, _>(name).bind::<BigInt, _>(price)
            .bind::<diesel::sql_types::Nullable<BigInt>, _>(orig)
            .bind::<diesel::sql_types::Nullable<Text>, _>(desc.map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(ptype.map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(detail.map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(image.map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(video.map(str::to_string))
            .bind::<BigInt, _>(stock).bind::<BigInt, _>(active).bind::<BigInt, _>(now)
            .execute(conn).map_err(|e| e.to_string())?;
        if let Some(items) = p.get("stockItems").and_then(Value::as_array) {
            for item in items {
                let text = item
                    .get("detail")
                    .and_then(Value::as_str)
                    .or_else(|| item.as_str())
                    .unwrap_or("");
                let sold = i64::from(item.get("sold").and_then(Value::as_bool).unwrap_or(false));
                diesel::sql_query("INSERT INTO store_product_stock_items (product_id, detail, sold, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate')")
                    .bind::<Text, _>(&id).bind::<Text, _>(text).bind::<BigInt, _>(sold).bind::<BigInt, _>(now)
                    .execute(conn).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

fn import_store_lists(
    conn: &mut diesel::sqlite::SqliteConnection,
    value: &Value,
) -> Result<(), String> {
    let now = now_ms();
    let Some(arr) = value.as_array() else {
        return Ok(());
    };
    for (idx, item) in arr.iter().enumerate() {
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("list-{idx}"));
        let desc = item.get("description").and_then(Value::as_str);
        let content = item.get("content").and_then(Value::as_str);
        let image = item.get("image").and_then(Value::as_str);
        let video = item.get("video").and_then(Value::as_str);
        diesel::sql_query("INSERT INTO store_lists (list_id, name, description, content, image, video, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,1,0,'migrate') ON CONFLICT(list_id) DO UPDATE SET name=excluded.name, description=excluded.description, content=excluded.content")
            .bind::<Text, _>(&id).bind::<Text, _>(name)
            .bind::<diesel::sql_types::Nullable<Text>, _>(desc.map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(content.map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(image.map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(video.map(str::to_string))
            .bind::<BigInt, _>(now).execute(conn).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn import_store_transactions(
    conn: &mut diesel::sqlite::SqliteConnection,
    value: &Value,
) -> Result<(), String> {
    let now = now_ms();
    let Some(map) = value.as_object() else {
        return Ok(());
    };
    for (key, t) in map {
        let trx = t.get("trxId").and_then(Value::as_str).unwrap_or(key);
        let created = t.get("createdAt").and_then(Value::as_i64).unwrap_or(now);
        diesel::sql_query("INSERT INTO store_transactions (trx_id, user_key, buyer_name, buyer_jid, product_id, product_name, product_type, price, qty, total, stock_item_detail, status, created_at, completed_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,1,0,'migrate')")
            .bind::<Text, _>(trx)
            .bind::<diesel::sql_types::Nullable<Text>, _>(t.get("userKey").and_then(Value::as_str).map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(t.get("buyerName").and_then(Value::as_str).map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(t.get("buyerJid").and_then(Value::as_str).map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(t.get("productId").and_then(Value::as_str).map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(t.get("productName").and_then(Value::as_str).map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(t.get("productType").and_then(Value::as_str).map(str::to_string))
            .bind::<diesel::sql_types::Nullable<BigInt>, _>(t.get("price").and_then(Value::as_i64))
            .bind::<diesel::sql_types::Nullable<BigInt>, _>(t.get("qty").and_then(Value::as_i64))
            .bind::<diesel::sql_types::Nullable<BigInt>, _>(t.get("total").and_then(Value::as_i64))
            .bind::<diesel::sql_types::Nullable<Text>, _>(t.get("stockItemDetail").and_then(Value::as_str).map(str::to_string))
            .bind::<diesel::sql_types::Nullable<Text>, _>(t.get("status").and_then(Value::as_str).map(str::to_string))
            .bind::<BigInt, _>(created)
            .bind::<diesel::sql_types::Nullable<BigInt>, _>(t.get("completedAt").and_then(Value::as_i64))
            .bind::<BigInt, _>(now)
            .execute(conn).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn import_cpanel_roles(
    conn: &mut diesel::sqlite::SqliteConnection,
    value: &Value,
) -> Result<(), String> {
    let now = now_ms();
    let Some(map) = value.as_object() else {
        return Ok(());
    };
    for (role_id, arr) in map {
        let Some(list) = arr.as_array() else { continue };
        for u in list.iter().filter_map(Value::as_str) {
            diesel::sql_query("INSERT OR IGNORE INTO cpanel_role_entries (role_id, user_key, added_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate')")
                .bind::<Text, _>(role_id).bind::<Text, _>(u).bind::<BigInt, _>(now).bind::<BigInt, _>(now)
                .execute(conn).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn import_sticker_commands(
    conn: &mut diesel::sqlite::SqliteConnection,
    value: &Value,
) -> Result<(), String> {
    let now = now_ms();
    let Some(map) = value.as_object() else {
        return Ok(());
    };
    for (hash, cmd) in map {
        let trigger = cmd.get("command").and_then(Value::as_str).unwrap_or("");
        if trigger.is_empty() {
            continue;
        }
        let by = cmd.get("addedBy").and_then(Value::as_str);
        let at = cmd.get("addedAt").and_then(Value::as_i64).unwrap_or(now);
        diesel::sql_query("INSERT INTO sticker_commands (trigger, sticker_path, created_by, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,1,0,'migrate') ON CONFLICT(trigger) DO UPDATE SET sticker_path=excluded.sticker_path")
            .bind::<Text, _>(trigger).bind::<Text, _>(hash)
            .bind::<diesel::sql_types::Nullable<Text>, _>(by.map(str::to_string))
            .bind::<BigInt, _>(at).bind::<BigInt, _>(now)
            .execute(conn).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn import_notif(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Value,
) -> Result<(), String> {
    let now = now_ms();
    let Some(map) = value.as_object() else {
        return Ok(());
    };
    for entry in map.values() {
        let sender = entry.get("sender").and_then(Value::as_str).unwrap_or("");
        let chat = entry.get("chatJid").and_then(Value::as_str).unwrap_or("");
        if sender.is_empty() || chat.is_empty() {
            continue;
        }
        if let Some(jadwal) = entry.get("jadwal").and_then(Value::as_array) {
            let menu = entry.get("menu").and_then(Value::as_str);
            for jam in jadwal.iter().filter_map(Value::as_str) {
                diesel::sql_query("INSERT INTO notif_schedules (user_key, chat_jid, schedule_kind, schedule_time, menu, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,1,0,'migrate') ON CONFLICT(user_key, chat_jid, schedule_kind, schedule_time) DO UPDATE SET menu=excluded.menu, deleted=0")
                    .bind::<Text, _>(sender).bind::<Text, _>(chat).bind::<Text, _>(key).bind::<Text, _>(jam)
                    .bind::<diesel::sql_types::Nullable<Text>, _>(menu.map(str::to_string)).bind::<BigInt, _>(now)
                    .execute(conn).map_err(|e| e.to_string())?;
            }
        }
        if let Some(last) = entry.get("lastSent").and_then(Value::as_object) {
            for (stamp, sent) in last {
                if sent.as_bool().unwrap_or(false) {
                    diesel::sql_query("INSERT INTO notif_last_sent (user_key, chat_jid, kind, last_sent_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,1,0,'migrate') ON CONFLICT(user_key, chat_jid, kind) DO UPDATE SET last_sent_at=excluded.last_sent_at, deleted=0")
                        .bind::<Text, _>(sender).bind::<Text, _>(chat).bind::<Text, _>(stamp).bind::<BigInt, _>(now).bind::<BigInt, _>(now)
                        .execute(conn).map_err(|e| e.to_string())?;
                }
            }
        }
    }
    Ok(())
}

fn import_autoai(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Value,
) -> Result<(), String> {
    let now = now_ms();
    match key {
        "autoai_personas" => {
            if let Some(map) = value.as_object() {
                for (id, p) in map {
                    let name = p.get("name").and_then(Value::as_str).unwrap_or(id);
                    let prompt = p.get("instruction").and_then(Value::as_str).unwrap_or("");
                    diesel::sql_query("INSERT INTO autoai_personas (persona_id, name, prompt, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(persona_id) DO UPDATE SET name=excluded.name, prompt=excluded.prompt")
                        .bind::<Text, _>(id).bind::<Text, _>(name).bind::<Text, _>(prompt).bind::<BigInt, _>(now)
                        .execute(conn).map_err(|e| e.to_string())?;
                }
            }
        }
        "autoai" => {
            if let Some(map) = value.as_object() {
                for (chat, cfg) in map {
                    let enabled =
                        i64::from(cfg.get("enabled").and_then(Value::as_bool).unwrap_or(false));
                    let persona = cfg.get("character").and_then(Value::as_str);
                    diesel::sql_query("INSERT INTO autoai_configs (chat_jid, enabled, persona_id, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,'migrate') ON CONFLICT(chat_jid) DO UPDATE SET enabled=excluded.enabled, persona_id=excluded.persona_id")
                        .bind::<Text, _>(chat).bind::<BigInt, _>(enabled)
                        .bind::<diesel::sql_types::Nullable<Text>, _>(persona.map(str::to_string)).bind::<BigInt, _>(now)
                        .execute(conn).map_err(|e| e.to_string())?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn insert_cleanup_marker(
    conn: &mut diesel::sqlite::SqliteConnection,
    path: &Path,
    kind: &str,
) -> Result<(), String> {
    diesel::sql_query("INSERT OR REPLACE INTO migration_cleanup (path, kind, state, updated_at) VALUES (?1,?2,'pending',?3)")
        .bind::<Text, _>(path.to_string_lossy().to_string())
        .bind::<Text, _>(kind)
        .bind::<BigInt, _>(now_ms())
        .execute(conn)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn legacy_candidates(
    database_root: &Path,
    settings_dir: &Path,
    settings_file: &Path,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut add = |p: PathBuf| {
        if p.is_file() {
            out.push(p);
        }
    };
    add(settings_file.to_path_buf());
    add(settings_dir.join("settings.sqlite3"));
    add(settings_dir.join("settings.sqlite3-wal"));
    add(settings_dir.join("settings.sqlite3-shm"));
    for name in ["owner.json", "premium.json", "partner.json"] {
        add(settings_dir.join(name));
    }
    for name in [
        "lid-cache.json",
        "github-monitor.json",
        "prefix.json",
        "db.json",
        "stickerCommands.json",
        "cpanel/legacy_sellers.json",
        "ai_chat/dpsteaai.json",
    ] {
        add(database_root.join(name));
    }
    add(database_root.join("main/owner.json"));
    add(database_root.join("main/premium.json"));
    add(database_root.join("main/partner.json"));
    add(database_root.join("premium.json"));
    add(database_root.join("partner.json"));
    if let Ok(rd) = std::fs::read_dir(database_root) {
        for e in rd.flatten() {
            let p = e.path();
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                if name.starts_with("db_backup_") && name.ends_with(".json") {
                    add(p);
                }
            }
        }
    }
    let src_data = std::path::Path::new("src/data");
    if let Ok(rd) = std::fs::read_dir(src_data) {
        for e in rd.flatten() {
            let p = e.path();
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                if name.starts_with("autoanime_winbu_") && name.ends_with(".json") {
                    add(p);
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

pub fn migrate_legacy_db(
    database_root: &Path,
    settings_dir: &Path,
    target_db: &Path,
    remote: Option<&LegacyRemote>,
) -> Result<MigrationReport, String> {
    migrate_with_settings(
        database_root,
        settings_dir,
        &settings_dir.join("settings.json"),
        target_db,
        remote,
    )
}

pub(super) fn migrate_with_settings(
    database_root: &Path,
    settings_dir: &Path,
    settings_file: &Path,
    target_db: &Path,
    remote: Option<&LegacyRemote>,
) -> Result<MigrationReport, String> {
    if target_db.exists()
        && std::fs::metadata(target_db)
            .map(|m| m.len() > 0)
            .unwrap_or(false)
    {
        return Err(format!(
            "target sudah ada dan tidak kosong: {}",
            target_db.display()
        ));
    }
    if target_db
        .to_string_lossy()
        .split(std::path::MAIN_SEPARATOR)
        .any(|p| p == "wa")
    {
        return Err("target tidak boleh berada di bawah database/wa".into());
    }
    let settings_json_path = settings_file.to_path_buf();
    let hybrid_path = settings_dir.join("settings.sqlite3");
    let mut report = MigrationReport::default();
    let (mut users, mut groups, mut settings) = load_hybrid(&hybrid_path)?;
    if let Some(root) = super::legacy_json::read_settings_json(&settings_json_path)? {
        merge_json_root(
            &root,
            &mut users,
            &mut groups,
            &mut settings,
            &mut report.conflicts,
        );
    }
    if let Some(rem) = remote {
        for row in &rem.stores {
            let root = &row.value;
            let mut conflicts = Vec::new();
            let before_u = users.len();
            let before_g = groups.len();
            let before_s = settings.len();
            merge_json_root(root, &mut users, &mut groups, &mut settings, &mut conflicts);
            if users.len() != before_u || groups.len() != before_g || settings.len() != before_s {
                report.conflicts.extend(
                    conflicts
                        .into_iter()
                        .map(|c| format!("remote {}: {c}", row.key)),
                );
            }
        }
    }
    let owner_side = parse_sidecar(&settings_dir.join("owner.json"))?;
    let premium_side = parse_sidecar(&settings_dir.join("premium.json"))?;
    let partner_side = parse_sidecar(&settings_dir.join("partner.json"))?;
    let lid_side = parse_sidecar(&database_root.join("lid-cache.json"))?;
    let gh_side = parse_sidecar(&database_root.join("github-monitor.json"))?;
    let prefix_side = parse_sidecar(&database_root.join("prefix.json"))?;
    let db_json_side = parse_sidecar(&database_root.join("db.json"))?;
    let cpanel_sellers_side = parse_sidecar(&database_root.join("cpanel/legacy_sellers.json"))?;
    let ai_side = parse_sidecar(&database_root.join("ai_chat/dpsteaai.json"))?;
    let sticker_side = parse_sidecar(&database_root.join("stickerCommands.json"))?;
    let settings_paths = legacy_candidates(database_root, settings_dir, settings_file);

    let parent = target_db
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let stamp = now_ms();
    let seq = MIGRATE_TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_db = parent.join(format!(
        ".oktz-migrate-{}-{stamp}-{seq}.db",
        std::process::id()
    ));
    if temp_db.exists() {
        let _ = std::fs::remove_file(&temp_db);
    }
    let result = (|| -> Result<(), String> {
        let mut conn = diesel::sqlite::SqliteConnection::establish(
            temp_db.to_str().ok_or("temp db bukan utf8")?,
        )
        .map_err(|e| e.to_string())?;
        sql_exec(&mut conn, "PRAGMA foreign_keys = ON")?;
        create_schema(&mut conn)?;
        sql_exec(&mut conn, "BEGIN IMMEDIATE")?;
        let res = (|| -> Result<(), String> {
            for (key, val) in &users {
                import_user(&mut conn, key, val, &mut report)?;
                report.users += 1;
            }
            for (jid, val) in &groups {
                import_group(&mut conn, jid, val, &mut report)?;
                report.groups += 1;
            }
            for (key, val) in &settings {
                import_setting_full(&mut conn, key, val, &mut report)?;
            }
            if let Some(v) = owner_side {
                let vals = match &v {
                    Value::Array(a) => a.clone(),
                    Value::Object(o) => o
                        .get("owner")
                        .and_then(Value::as_array)
                        .cloned()
                        .or_else(|| o.get("owners").and_then(Value::as_array).cloned())
                        .unwrap_or_else(|| o.values().cloned().collect()),
                    _ => vec![v],
                };
                for o in vals {
                    if let Some(s) = o.as_str() {
                        let id = canon_key(s);
                        diesel::sql_query("INSERT OR IGNORE INTO owner_users (user_key, display_name, updated_at, revision, deleted, origin) VALUES (?1,NULL,?2,1,0,'migrate')")
                            .bind::<Text, _>(id).bind::<BigInt, _>(now_ms()).execute(&mut conn).map_err(|e| e.to_string())?;
                    }
                }
            }
            if let Some(v) = premium_side {
                insert_premium_like(&mut conn, "premium_users", &v, &mut report)?;
            }
            if let Some(v) = partner_side {
                insert_premium_like(&mut conn, "partner_users", &v, &mut report)?;
            }
            if let Some(v) = lid_side {
                if let Some(m) = v.as_object() {
                    for (lid, pn) in m {
                        if let Some(pn) = pn.as_str() {
                            diesel::sql_query("INSERT INTO lid_cache (lid, pn, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,1,0,'migrate') ON CONFLICT(lid) DO UPDATE SET pn=excluded.pn")
                                .bind::<Text, _>(lid).bind::<Text, _>(pn).bind::<BigInt, _>(now_ms()).execute(&mut conn).map_err(|e| e.to_string())?;
                        } else {
                            flatten_value(
                                &mut conn,
                                "sidecar",
                                "lid-cache",
                                &flat_escape(lid),
                                pn,
                                &mut report,
                            )?;
                        }
                    }
                }
            }
            if let Some(v) = gh_side {
                flatten_value(&mut conn, "sidecar", "github-monitor", "$", &v, &mut report)?;
            }
            if let Some(v) = prefix_side {
                if let Some(p) = v.get("prefix").and_then(Value::as_str) {
                    upsert_setting_typed(&mut conn, "prefix", &Value::String(p.to_string()))?;
                }
                import_setting_full(&mut conn, "prefixConfig", &v, &mut report)?;
            }
            if let Some(v) = db_json_side {
                flatten_value(&mut conn, "sidecar", "db.json", "$", &v, &mut report)?;
            }
            if let Some(v) = cpanel_sellers_side {
                import_setting_full(&mut conn, "cpanelLegacy", &v, &mut report)?;
                if let Some(list) = v.get("sellers").and_then(Value::as_array) {
                    for u in list.iter().filter_map(Value::as_str) {
                        diesel::sql_query("INSERT OR IGNORE INTO legacy_sellers (user_key, panel, added_at, updated_at, revision, deleted, origin) VALUES (?1,'seller',?2,?3,1,0,'migrate')")
                            .bind::<Text, _>(u).bind::<BigInt, _>(now_ms()).bind::<BigInt, _>(now_ms())
                            .execute(&mut conn).map_err(|e| e.to_string())?;
                    }
                }
                if let Some(list) = v.get("ownerPanels").and_then(Value::as_array) {
                    for u in list.iter().filter_map(Value::as_str) {
                        diesel::sql_query("INSERT OR IGNORE INTO legacy_sellers (user_key, panel, added_at, updated_at, revision, deleted, origin) VALUES (?1,'owner_panel',?2,?3,1,0,'migrate')")
                            .bind::<Text, _>(u).bind::<BigInt, _>(now_ms()).bind::<BigInt, _>(now_ms())
                            .execute(&mut conn).map_err(|e| e.to_string())?;
                    }
                }
            }
            if let Some(v) = ai_side {
                import_setting_full(&mut conn, "dpsteaiSessions", &v, &mut report)?;
            }
            if let Some(v) = sticker_side {
                import_setting_full(&mut conn, "stickerCommands", &v, &mut report)?;
            }
            for (path, key) in [
                ("src/data/autoanime_winbu_state.json", "autoanimewinbuState"),
                ("src/data/autoanime_winbu_sent.json", "autoanimewinbuSent"),
            ] {
                if let Some(v) = parse_sidecar(Path::new(path))? {
                    import_setting_full(&mut conn, key, &v, &mut report)?;
                }
            }

            // Validate counts before commit.
            let check_count =
                |conn: &mut diesel::sqlite::SqliteConnection, table: &str| -> Result<i64, String> {
                    #[derive(QueryableByName)]
                    struct Count {
                        #[diesel(sql_type = BigInt)]
                        n: i64,
                    }
                    let rows: Vec<Count> =
                        diesel::sql_query(format!("SELECT COUNT(*) AS n FROM {table}"))
                            .load(conn)
                            .map_err(|e| e.to_string())?;
                    Ok(rows.first().map(|r| r.n).unwrap_or(0))
                };
            if check_count(&mut conn, "users")? as usize != users.len() {
                return Err("validasi jumlah users gagal".into());
            }
            if check_count(&mut conn, "groups")? as usize != groups.len() {
                return Err("validasi jumlah groups gagal".into());
            }
            assert_relational_schema(&mut conn)?;
            if let Some(rem) = remote {
                for row in &rem.stores {
                    insert_cleanup_marker(
                        &mut conn,
                        Path::new(&format!("turso:store:{}", row.key)),
                        "turso_store",
                    )?;
                }
                for path in &rem.database_files_json {
                    insert_cleanup_marker(
                        &mut conn,
                        Path::new(&format!("turso:file:{path}")),
                        "turso_file",
                    )?;
                }
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                sql_exec(&mut conn, "COMMIT")?;
                drop(conn);
                Ok(())
            }
            Err(e) => {
                let _ = sql_exec(&mut conn, "ROLLBACK");
                drop(conn);
                let _ = std::fs::remove_file(&temp_db);
                Err(e)
            }
        }
    })();
    result?;
    if target_db.exists() {
        std::fs::remove_file(target_db).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&temp_db, target_db).map_err(|e| e.to_string())?;

    // Record local cleanup markers then cleanup only after commit+validation.
    {
        let mut conn = diesel::sqlite::SqliteConnection::establish(
            target_db.to_str().ok_or("target db bukan utf8")?,
        )
        .map_err(|e| e.to_string())?;
        for p in &settings_paths {
            if p.is_file() {
                insert_cleanup_marker(&mut conn, p, "file")?;
            }
        }
    }
    if let Err(e) = cleanup_legacy_files(database_root, target_db, &mut report) {
        tracing::warn!(error = %e, "cleanup legacy gagal; marker disimpan untuk retry");
    }
    Ok(report)
}

pub(super) fn put_user_value(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Value,
    _now_ms: i64,
) -> Result<(), String> {
    diesel::sql_query("DELETE FROM users WHERE user_key = ?1")
        .bind::<Text, _>(key)
        .execute(conn)
        .map_err(|e| e.to_string())?;
    diesel::sql_query(
        "DELETE FROM legacy_values WHERE scope = 'user' AND owner_key = ?1 AND (path = 'afk' OR path LIKE 'afk/%')",
    )
    .bind::<Text, _>(key)
    .execute(conn)
    .map_err(|e| e.to_string())?;
    let mut report = MigrationReport::default();
    import_user(conn, key, value, &mut report)?;
    Ok(())
}

pub(super) fn put_group_value(
    conn: &mut diesel::sqlite::SqliteConnection,
    jid: &str,
    value: &Value,
    _now_ms: i64,
) -> Result<(), String> {
    diesel::sql_query("DELETE FROM groups WHERE chat_jid = ?1")
        .bind::<Text, _>(jid)
        .execute(conn)
        .map_err(|e| e.to_string())?;
    let mut report = MigrationReport::default();
    import_group(conn, jid, value, &mut report)?;
    Ok(())
}

/// Ganti config githubMonitor secara diff, BUKAN delete-all + re-import.
/// Delete-all mengganti id AUTOINCREMENT tiap perintah .ghwatch dan reset
/// revision tanpa outbox, sehingga baris lokal dan Turso beda id untuk
/// repo/chat yang sama dan boot sync nabrak UNIQUE(repo, chat_jid).
/// Di sini baris yang tidak berubah mempertahankan id + revision, yang
/// berubah/baru/terhapus di-mark ke outbox dengan natural key.
fn replace_github_monitor(
    conn: &mut diesel::sqlite::SqliteConnection,
    value: &Value,
) -> Result<(), String> {
    use diesel::RunQueryDsl;
    use diesel::sql_types::{BigInt, Text};
    use std::collections::BTreeMap;

    #[derive(QueryableByName)]
    struct GroupRow {
        #[diesel(sql_type = Text)]
        chat_jid: String,
        #[diesel(sql_type = BigInt)]
        enabled: i64,
        #[diesel(sql_type = BigInt)]
        deleted: i64,
    }
    #[derive(QueryableByName)]
    struct WatchRow {
        #[diesel(sql_type = Text)]
        repo: String,
        #[diesel(sql_type = Text)]
        chat_jid: String,
        #[diesel(sql_type = BigInt)]
        interval_ms: i64,
        #[diesel(sql_type = BigInt)]
        deleted: i64,
    }
    #[derive(QueryableByName)]
    struct ChannelRow {
        #[diesel(sql_type = BigInt)]
        watch_id: i64,
        #[diesel(sql_type = Text)]
        repo: String,
        #[diesel(sql_type = Text)]
        chat_jid: String,
        #[diesel(sql_type = Text)]
        channel_jid: String,
        #[diesel(sql_type = BigInt)]
        deleted: i64,
    }

    let old_groups: BTreeMap<String, (i64, i64)> =
        diesel::sql_query("SELECT chat_jid, enabled, deleted FROM github_groups")
            .load::<GroupRow>(conn)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|r| (r.chat_jid, (r.enabled, r.deleted)))
            .collect();
    let old_watches: BTreeMap<(String, String), (i64, i64)> =
        diesel::sql_query("SELECT repo, chat_jid, interval_ms, deleted FROM github_watches")
            .load::<WatchRow>(conn)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|r| ((r.repo, r.chat_jid), (r.interval_ms, r.deleted)))
            .collect();
    let old_channels: Vec<ChannelRow> = diesel::sql_query(
        "SELECT c.watch_id, w.repo, w.chat_jid, c.channel_jid, c.deleted \
         FROM github_watch_channels c JOIN github_watches w ON w.id = c.watch_id",
    )
    .load(conn)
    .map_err(|e| e.to_string())?;

    // Bentuk baru, persis yang dibaca import_github_monitor.
    let mut new_groups: BTreeMap<String, i64> = BTreeMap::new();
    if let Some(groups) = value.get("groups").and_then(Value::as_object) {
        for (jid, cfg) in groups {
            new_groups.insert(
                jid.clone(),
                i64::from(cfg.get("enabled").and_then(Value::as_bool).unwrap_or(false)),
            );
        }
    }
    let mut new_watches: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut new_channels: Vec<(String, String, String)> = Vec::new();
    if let Some(repos) = value.get("repos").and_then(Value::as_object) {
        for (repo, cfg) in repos {
            let Some(groups) = cfg.get("groups").and_then(Value::as_object) else {
                continue;
            };
            for (jid, g) in groups {
                new_watches.insert(
                    (repo.clone(), jid.clone()),
                    g.get("intervalMs")
                        .and_then(Value::as_i64)
                        .unwrap_or(900_000),
                );
                if let Some(channels) = g.get("channels").and_then(Value::as_array) {
                    for ch in channels.iter().filter_map(Value::as_str) {
                        new_channels.push((repo.clone(), jid.clone(), ch.to_string()));
                    }
                }
            }
        }
    }

    let _ = diesel::sql_query(
        "DELETE FROM legacy_values WHERE scope = 'setting' AND owner_key = 'githubMonitor'",
    )
    .execute(conn);
    let _ = diesel::sql_query("DELETE FROM settings_typed WHERE \"key\" = 'githubMonitor'")
        .execute(conn);
    import_github_monitor(conn, value)?;

    let now = now_ms();
    let mark = |conn: &mut diesel::sqlite::SqliteConnection,
                table: &str,
                keys: &[(&str, String)]|
     -> Result<(), String> {
        super::mutations::mark_row(conn, table, keys, now).map_err(|e| e.to_string())
    };
    let mark_channel = |conn: &mut diesel::sqlite::SqliteConnection,
                        watch_id: i64,
                        repo: &str,
                        chat_jid: &str,
                        channel_jid: &str|
     -> Result<(), String> {
        super::mutations::mark_github_channel(conn, watch_id, repo, chat_jid, channel_jid, now)
            .map_err(|e| e.to_string())
    };

    // Watch baru / interval berubah.
    for ((repo, chat_jid), interval) in &new_watches {
        let changed = old_watches
            .get(&(repo.clone(), chat_jid.clone()))
            .is_none_or(|(old_interval, deleted)| old_interval != interval || *deleted != 0);
        if changed {
            mark(
                conn,
                "github_watches",
                &[("repo", repo.clone()), ("chat_jid", chat_jid.clone())],
            )?;
        }
    }
    // Channel baru.
    for (repo, chat_jid, channel_jid) in &new_channels {
        let existed = old_channels.iter().any(|c| {
            &c.repo == repo
                && &c.chat_jid == chat_jid
                && &c.channel_jid == channel_jid
                && c.deleted == 0
        });
        if !existed {
            let wid = query_i64(
                conn,
                "SELECT id AS n FROM github_watches WHERE repo=?1 AND chat_jid=?2",
                repo,
                chat_jid,
            )?;
            if wid != 0 {
                // Watch lama tanpa outbox harus ikut ke-push, kalau tidak
                // channel gagal FK di remote selamanya.
                mark(
                    conn,
                    "github_watches",
                    &[("repo", repo.clone()), ("chat_jid", chat_jid.clone())],
                )?;
                mark_channel(conn, wid, repo, chat_jid, channel_jid)?;
            }
        }
    }
    // Channel terhapus (termasuk milik watch yang ikut terhapus).
    for c in &old_channels {
        let kept = new_channels
            .iter()
            .any(|(r, j, ch)| r == &c.repo && j == &c.chat_jid && ch == &c.channel_jid);
        if !kept && c.deleted == 0 {
            diesel::sql_query(
                "DELETE FROM github_watch_channels WHERE watch_id = ?1 AND channel_jid = ?2",
            )
            .bind::<BigInt, _>(c.watch_id)
            .bind::<Text, _>(&c.channel_jid)
            .execute(conn)
            .map_err(|e| e.to_string())?;
            if new_watches.contains_key(&(c.repo.clone(), c.chat_jid.clone())) {
                mark(
                    conn,
                    "github_watches",
                    &[("repo", c.repo.clone()), ("chat_jid", c.chat_jid.clone())],
                )?;
            }
            mark_channel(conn, c.watch_id, &c.repo, &c.chat_jid, &c.channel_jid)?;
        }
    }
    // Watch terhapus: tombstone natural key.
    for (repo, chat_jid) in old_watches.keys() {
        if !new_watches.contains_key(&(repo.clone(), chat_jid.clone())) {
            diesel::sql_query("DELETE FROM github_watches WHERE repo = ?1 AND chat_jid = ?2")
                .bind::<Text, _>(repo)
                .bind::<Text, _>(chat_jid)
                .execute(conn)
                .map_err(|e| e.to_string())?;
            mark(
                conn,
                "github_watches",
                &[("repo", repo.clone()), ("chat_jid", chat_jid.clone())],
            )?;
        }
    }
    // Grup baru / enabled berubah / terhapus.
    for (chat_jid, enabled) in &new_groups {
        if old_groups
            .get(chat_jid)
            .is_none_or(|(old_enabled, deleted)| old_enabled != enabled || *deleted != 0)
        {
            mark(conn, "github_groups", &[("chat_jid", chat_jid.clone())])?;
        }
    }
    for chat_jid in old_groups.keys() {
        if !new_groups.contains_key(chat_jid) {
            diesel::sql_query("DELETE FROM github_groups WHERE chat_jid = ?1")
                .bind::<Text, _>(chat_jid)
                .execute(conn)
                .map_err(|e| e.to_string())?;
            mark(conn, "github_groups", &[("chat_jid", chat_jid.clone())])?;
        }
    }
    Ok(())
}

/// Sama seperti replace_github_monitor untuk notifMakan/notifTidur: diff
/// scoped schedule_kind=key, bukan delete-all notif_schedules+last_sent
/// (yang juga menghapus kind sebelah dan mengganti id tiap perintah).
fn replace_notif(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Value,
) -> Result<(), String> {
    use diesel::RunQueryDsl;
    use diesel::sql_types::{BigInt, Nullable, Text};
    use std::collections::BTreeMap;

    #[derive(QueryableByName)]
    struct SchedRow {
        #[diesel(sql_type = Text)]
        user_key: String,
        #[diesel(sql_type = Text)]
        chat_jid: String,
        #[diesel(sql_type = Text)]
        schedule_time: String,
        #[diesel(sql_type = Nullable<Text>)]
        menu: Option<String>,
        #[diesel(sql_type = BigInt)]
        deleted: i64,
    }
    type SchedKey = (String, String, String);
    let old: BTreeMap<SchedKey, (Option<String>, i64)> = diesel::sql_query(
        "SELECT user_key, chat_jid, schedule_time, menu, deleted \
         FROM notif_schedules WHERE schedule_kind = ?1",
    )
    .bind::<Text, _>(key)
    .load::<SchedRow>(conn)
    .map_err(|e| e.to_string())?
    .into_iter()
    .map(|r| {
        (
            (r.user_key, r.chat_jid, r.schedule_time),
            (r.menu, r.deleted),
        )
    })
    .collect();
    #[derive(QueryableByName)]
    struct LastRow {
        #[diesel(sql_type = Text)]
        user_key: String,
        #[diesel(sql_type = Text)]
        chat_jid: String,
        #[diesel(sql_type = Text)]
        kind: String,
    }
    let old_last: Vec<(String, String, String)> =
        diesel::sql_query("SELECT user_key, chat_jid, kind FROM notif_last_sent")
            .load::<LastRow>(conn)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|r| (r.user_key, r.chat_jid, r.kind))
            .collect();

    // Bentuk baru, persis yang dibaca import_notif.
    let mut new_sched: BTreeMap<SchedKey, Option<String>> = BTreeMap::new();
    let mut new_last: Vec<(String, String, String)> = Vec::new();
    if let Some(map) = value.as_object() {
        for entry in map.values() {
            let sender = entry.get("sender").and_then(Value::as_str).unwrap_or("");
            let chat = entry.get("chatJid").and_then(Value::as_str).unwrap_or("");
            if sender.is_empty() || chat.is_empty() {
                continue;
            }
            if let Some(jadwal) = entry.get("jadwal").and_then(Value::as_array) {
                let menu = entry
                    .get("menu")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                for jam in jadwal.iter().filter_map(Value::as_str) {
                    new_sched.insert(
                        (sender.to_string(), chat.to_string(), jam.to_string()),
                        menu.clone(),
                    );
                }
            }
            if let Some(last) = entry.get("lastSent").and_then(Value::as_object) {
                for (stamp, sent) in last {
                    if sent.as_bool().unwrap_or(false) {
                        new_last.push((sender.to_string(), chat.to_string(), stamp.clone()));
                    }
                }
            }
        }
    }

    let _ =
        diesel::sql_query("DELETE FROM legacy_values WHERE scope = 'setting' AND owner_key = ?1")
            .bind::<Text, _>(key)
            .execute(conn);
    let mut report = MigrationReport::default();
    import_setting_full(conn, key, value, &mut report)?;

    let now = now_ms();
    let mark_sched =
        |conn: &mut diesel::sqlite::SqliteConnection, k: &SchedKey| -> Result<(), String> {
            super::mutations::mark_row(
                conn,
                "notif_schedules",
                &[
                    ("user_key", k.0.clone()),
                    ("chat_jid", k.1.clone()),
                    ("schedule_kind", key.to_string()),
                    ("schedule_time", k.2.clone()),
                ],
                now,
            )
            .map_err(|e| e.to_string())
        };
    for (k, menu) in &new_sched {
        let changed = old
            .get(k)
            .is_none_or(|(old_menu, deleted)| old_menu != menu || *deleted != 0);
        if changed {
            mark_sched(conn, k)?;
        }
    }
    for k in old.keys() {
        if !new_sched.contains_key(k) {
            diesel::sql_query(
                "DELETE FROM notif_schedules WHERE user_key = ?1 AND chat_jid = ?2 \
                 AND schedule_kind = ?3 AND schedule_time = ?4",
            )
            .bind::<Text, _>(&k.0)
            .bind::<Text, _>(&k.1)
            .bind::<Text, _>(key)
            .bind::<Text, _>(&k.2)
            .execute(conn)
            .map_err(|e| e.to_string())?;
            mark_sched(conn, k)?;
        }
    }
    // last_sent tidak dihapus lintas kind; stamp lama bertanggal, basi
    // dengan sendirinya. Yang baru di-mark supaya ikut sync.
    for (user_key, chat_jid, kind) in &new_last {
        if !old_last.contains(&(user_key.clone(), chat_jid.clone(), kind.clone())) {
            super::mutations::mark_row(
                conn,
                "notif_last_sent",
                &[
                    ("user_key", user_key.clone()),
                    ("chat_jid", chat_jid.clone()),
                    ("kind", kind.clone()),
                ],
                now,
            )
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub(super) fn replace_setting(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Value,
) -> Result<(), String> {
    if key == "githubMonitor" {
        return replace_github_monitor(conn, value);
    }
    if key == "notifMakan" || key == "notifTidur" {
        return replace_notif(conn, key, value);
    }
    let deletes: &[&str] = match key {
        "ownerNumbers" | "ownerNames" | "owners" => &["DELETE FROM owner_users"],
        "premiumUsers" | "premium" => &["DELETE FROM premium_users"],
        "partnerUsers" | "partner" | "partnerList" => &["DELETE FROM partner_users"],
        "bannedUsers" => &["DELETE FROM banned_users"],
        "onlyThisGroup" => &["DELETE FROM only_this_groups"],
        "botModes" => &["DELETE FROM bot_modes"],
        "capenergi" => &["DELETE FROM energy_caps"],
        "capprem" => &["DELETE FROM premium_caps"],
        "capfree" => &["DELETE FROM free_caps"],
        "sewa" => &["DELETE FROM sewa_groups", "DELETE FROM sewa_global"],
        "guilds" => &["DELETE FROM guilds"],
        "clans" => &["DELETE FROM clans"],
        "jadibotSessions" => &["DELETE FROM jadibot_sessions"],
        "jadibotLimits" => &["DELETE FROM jadibot_limits"],
        "storeProducts" => &[
            "DELETE FROM store_product_stock_items",
            "DELETE FROM store_products",
        ],
        "storeLists" => &["DELETE FROM store_lists"],
        "storeTransactions" => &["DELETE FROM store_transactions"],
        "storeTrxCounter" => &["DELETE FROM store_counters"],
        "cpanelRoles" => &["DELETE FROM cpanel_role_entries"],
        "stickerCommands" => &["DELETE FROM sticker_commands"],
        _ => &[],
    };
    for sql in deletes {
        let _ = diesel::sql_query(*sql).execute(conn);
    }
    let _ =
        diesel::sql_query("DELETE FROM legacy_values WHERE scope = 'setting' AND owner_key = ?1")
            .bind::<Text, _>(key)
            .execute(conn);
    if let Some((_, _, _, _)) = scalar(value) {
        // scalar: replace existing typed value
        let _ = diesel::sql_query("DELETE FROM settings_typed WHERE \"key\" = ?1")
            .bind::<Text, _>(key)
            .execute(conn);
    }
    let mut report = MigrationReport::default();
    import_setting_full(conn, key, value, &mut report)?;
    Ok(())
}

pub(super) fn restore_relational_root(
    conn: &mut diesel::sqlite::SqliteConnection,
    root: &Value,
    now_ms: i64,
) -> Result<(), String> {
    sql_begin(conn)?;
    let res = (|| -> Result<(), String> {
        for t in [
            "users",
            "groups",
            "settings_typed",
            "owner_users",
            "premium_users",
            "partner_users",
            "banned_users",
            "only_this_groups",
            "bot_modes",
            "energy_caps",
            "premium_caps",
            "free_caps",
            "jadibot_sessions",
            "jadibot_limits",
            "sewa_global",
            "sewa_groups",
            "github_groups",
            "github_watches",
            "github_repo_state",
            "store_products",
            "store_lists",
            "store_transactions",
            "store_counters",
            "cpanel_role_entries",
            "legacy_sellers",
            "sticker_commands",
            "notif_schedules",
            "notif_last_sent",
            "autoai_personas",
            "autoai_configs",
            "guilds",
            "clans",
            "lid_cache",
        ] {
            let _ = sql_exec(conn, &format!("DELETE FROM {t}"));
        }
        let mut report = MigrationReport::default();
        if let Some(obj) = root.as_object() {
            for (k, v) in obj {
                match k.as_str() {
                    "users" => {
                        if let Some(users) = v.as_object() {
                            for (key, user) in users {
                                import_user(conn, key, user, &mut report)?;
                            }
                        }
                    }
                    "groups" => {
                        if let Some(groups) = v.as_object() {
                            for (jid, group) in groups {
                                import_group(conn, jid, group, &mut report)?;
                            }
                        }
                    }
                    "settings" => {
                        if let Some(settings) = v.as_object() {
                            for (key, val) in settings {
                                import_setting_full(conn, key, val, &mut report)?;
                            }
                        }
                    }
                    _ => flatten_value(conn, "setting", k, "$", v, &mut report)?,
                }
            }
        }
        let _ = now_ms;
        Ok(())
    })();
    let result = res.and_then(|()| sql_exec(conn, "COMMIT"));
    if let Err(e) = result {
        let _ = sql_exec(conn, "ROLLBACK");
        return Err(e);
    }
    Ok(())
}

pub fn cleanup_legacy_files(
    database_root: &Path,
    target_db: &Path,
    removed: &mut MigrationReport,
) -> Result<(), String> {
    if !target_db.exists() {
        return Ok(());
    }
    let mut conn = diesel::sqlite::SqliteConnection::establish(
        target_db.to_str().ok_or("target db bukan utf8")?,
    )
    .map_err(|e| e.to_string())?;
    let rows: Vec<KeyData> = diesel::sql_query(
        "SELECT path AS \"key\", kind AS data FROM migration_cleanup WHERE kind IN ('file','dir')",
    )
    .load(&mut conn)
    .map_err(|e| e.to_string())?;
    for row in rows {
        let path = PathBuf::from(&row.key);
        let md = std::fs::symlink_metadata(&path);
        match (row.data.as_str(), md) {
            ("file", Ok(md)) if md.file_type().is_file() => {
                if std::fs::remove_file(&path).is_ok() {
                    removed.removed_files.push(path.clone());
                } else {
                    continue;
                }
            }
            ("file", Ok(md)) if md.file_type().is_symlink() => continue,
            ("dir", Ok(md)) if md.file_type().is_dir() => {
                if std::fs::remove_dir(&path).is_ok() {
                    removed.removed_dirs.push(path.clone());
                }
            }
            _ => {}
        }
        let _ = diesel::sql_query("DELETE FROM migration_cleanup WHERE path = ?1 AND kind = ?2")
            .bind::<Text, _>(&row.key)
            .bind::<Text, _>(&row.data)
            .execute(&mut conn);
        if row.data == "file" {
            let mut dir = path.parent();
            while let Some(d) = dir {
                if d == database_root || d.as_os_str().is_empty() {
                    break;
                }
                if d.file_name().and_then(|s| s.to_str()) == Some("wa") {
                    break;
                }
                if std::fs::symlink_metadata(d).is_ok_and(|m| m.file_type().is_dir()) {
                    if std::fs::remove_dir(d).is_err() {
                        break;
                    }
                    removed.removed_dirs.push(d.to_path_buf());
                } else {
                    break;
                }
                dir = d.parent();
            }
        }
    }
    // Also prune known-empty legacy directories caused by cleanup.
    for dir in [database_root.join("cpanel"), database_root.join("ai_chat")] {
        if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_dir()) {
            if std::fs::remove_dir(&dir).is_ok() {
                removed.removed_dirs.push(dir);
            }
        }
    }
    Ok(())
}

pub async fn load_remote_legacy(
    store: &oktz_store::turso::TursoStore,
) -> Result<LegacyRemote, String> {
    let conn = store.connect().await.map_err(|e| e.to_string())?;
    store
        .ensure_tables(&conn)
        .await
        .map_err(|e| e.to_string())?;
    let keys = store
        .list_store_keys(&conn)
        .await
        .map_err(|e| e.to_string())?;
    let hashes = store
        .list_store_hashes(&conn)
        .await
        .map_err(|e| e.to_string())?;
    let mut meta = std::collections::HashMap::new();
    if let Ok(mut rows) = conn.query("SELECT key, updated_at FROM stores", ()).await {
        while let Ok(Some(row)) = rows.next().await {
            if let (Ok(k), Ok(t)) = (row.get::<String>(0), row.get::<i64>(1)) {
                meta.insert(k, t);
            }
        }
    }
    let mut stores = Vec::new();
    for key in keys {
        if let Some(value) = store
            .load_store(&conn, &key)
            .await
            .map_err(|e| e.to_string())?
        {
            stores.push(RemoteStoreRow {
                updated_at: meta.get(&key).copied(),
                revision: None,
                sha256: hashes.get(&key).cloned(),
                key,
                value,
            });
        }
    }
    let files: Vec<String> = store
        .list_database_files(&conn)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|m| m.kind == "json")
        .map(|m| m.path)
        .collect();
    Ok(LegacyRemote {
        stores,
        database_files_json: files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::RunQueryDsl;
    use diesel::connection::Connection;
    use diesel::sql_types::Text;

    fn tmpdir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "oktz-mig-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn make_legacy_sqlite(path: &Path) {
        let mut conn = diesel::sqlite::SqliteConnection::establish(path.to_str().unwrap()).unwrap();
        for sql in [
            "CREATE TABLE users (key TEXT PRIMARY KEY, koin INTEGER, exp INTEGER, energi INTEGER, level INTEGER, data TEXT, updated_at INTEGER)",
            "CREATE TABLE groups (jid TEXT PRIMARY KEY, data TEXT, updated_at INTEGER)",
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT, updated_at INTEGER)",
            "CREATE TABLE blobs (key TEXT PRIMARY KEY, data TEXT, updated_at INTEGER)",
        ] {
            diesel::sql_query(sql).execute(&mut conn).unwrap();
        }
        let user = serde_json::json!({
            "jid": "628111",
            "koin": 100,
            "exp": -1,
            "energi": 5,
            "rpg": {
                "garden": {"plots": [{"crop": "carrot", "plantedAt": 123}], "maxPlots": 3},
                "pet": {"type": "cat", "name": "Miko", "level": 2, "exp": 5, "hunger": 20, "stats": {"attack": 7, "defense": 4, "luck": 6}},
                "expeditions": [{"type": "forest", "startedAt": 100, "duration": 200}],
                "enchants": {"sword": 3}
            },
            "inventory": {"carrotseed": 4, "wood": 2},
            "settings": {"levelupNotif": false},
            "legacyThing": "keep",
            "dungeon_session": "ephemeral"
        });
        diesel::sql_query("INSERT INTO users (key, koin, exp, energi, level, data, updated_at) VALUES (?1, 100, -1, 5, 1, ?2, 1)")
            .bind::<Text, _>("628111")
            .bind::<Text, _>(user.to_string())
            .execute(&mut conn)
            .unwrap();
        diesel::sql_query("INSERT INTO groups (jid, data, updated_at) VALUES (?1, ?2, 1)")
            .bind::<Text, _>("120363@g.us")
            .bind::<Text, _>(serde_json::json!({"name":"Grup Hybrid","rpg":true}).to_string())
            .execute(&mut conn)
            .unwrap();
    }

    #[test]
    fn migrates_hybrid_and_json_and_deletes_legacy_after_success() {
        let root = tmpdir("ok");
        let settings_dir = root.join("database/main");
        std::fs::create_dir_all(&settings_dir).unwrap();
        let db_root = root.join("database");
        std::fs::create_dir_all(db_root.join("wa")).unwrap();
        std::fs::write(db_root.join("wa/oktz-run.db"), b"session").unwrap();
        std::fs::write(db_root.join("notes.txt"), "keep").unwrap();
        make_legacy_sqlite(&settings_dir.join("settings.sqlite3"));
        std::fs::write(
            settings_dir.join("settings.json"),
            r#"{"users":{"628111":{"koin":100,"extraj":42}},"groups":{"120363@g.us":{"name":"G","rpg":true}},"settings":{"selfMode":false,"guilds":{"g1":{"id":"g1","name":"Guild","leader":"628111","members":["628111"],"treasury":5,"level":2,"exp":10,"createdAt":1}}}}"#,
        )
        .unwrap();
        std::fs::write(settings_dir.join("owner.json"), r#"["628111"]"#).unwrap();
        std::fs::write(
            settings_dir.join("premium.json"),
            r#"[{"id":"628222","expired":999}]"#,
        )
        .unwrap();
        std::fs::write(db_root.join("lid-cache.json"), r#"{"999888777":"628111"}"#).unwrap();
        std::fs::write(db_root.join("github-monitor.json"), r#"{"groups":{}}"#).unwrap();

        let target = settings_dir.join("oktz.db");
        let report = migrate_legacy_db(&db_root, &settings_dir, &target, None).unwrap();
        assert_eq!(report.users, 1);
        assert_eq!(report.groups, 1);
        assert_eq!(report.guilds, 1);
        assert!(target.exists());
        assert!(!settings_dir.join("settings.json").exists());
        assert!(!settings_dir.join("settings.sqlite3").exists());
        assert!(!db_root.join("lid-cache.json").exists());
        assert!(db_root.join("wa/oktz-run.db").exists());
        assert!(db_root.join("notes.txt").exists());

        let mut conn =
            diesel::sqlite::SqliteConnection::establish(target.to_str().unwrap()).unwrap();
        crate::pipeline::store::schema::assert_relational_schema(&mut conn).unwrap();
        let mut q = diesel::sql_query("SELECT koin FROM users WHERE user_key='628111'")
            .load::<Koin>(&mut conn)
            .unwrap();
        assert_eq!(q.pop().unwrap().koin, 100);
        let inv: Vec<Koin> = diesel::sql_query(
            "SELECT qty AS koin FROM user_inventory WHERE user_key='628111' AND item='carrotseed'",
        )
        .load(&mut conn)
        .unwrap();
        assert_eq!(inv[0].koin, 4);
        let seeds: Vec<NameRow> = diesel::sql_query("SELECT value_text AS name FROM legacy_values WHERE scope='user' AND owner_key='628111' AND path='legacyThing'").load(&mut conn).unwrap();
        assert_eq!(seeds[0].name, "keep");
        assert!(
            report
                .dropped_ephemeral
                .iter()
                .any(|s| s.contains("dungeon_session"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn migrasi_paralel_di_direktori_sama_tidak_bentrok() {
        let root = tmpdir("paralel");
        let n = 8usize;
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(n));
        let mut handles = Vec::new();
        for i in 0..n {
            let root = root.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                let settings = root.join(format!("s{i}.json"));
                let target = root.join(format!("t{i}.db"));
                std::fs::write(&settings, r#"{"settings":{"botMode":"public"}}"#).unwrap();
                barrier.wait();
                let hasil = migrate_with_settings(&root, &root, &settings, &target, None);
                assert!(hasil.is_ok(), "migrasi {i}: {:?}", hasil.err());
                assert!(target.exists());
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn invalid_source_fails_without_touching_sources_or_preexisting_target() {
        let root = tmpdir("bad");
        let settings_dir = root.join("database/main");
        std::fs::create_dir_all(&settings_dir).unwrap();
        std::fs::write(settings_dir.join("settings.json"), "{ rusak").unwrap();
        let target = settings_dir.join("oktz.db");
        std::fs::write(&target, "pre-existing").unwrap();
        assert!(migrate_legacy_db(&root.join("database"), &settings_dir, &target, None).is_err());
        assert!(settings_dir.join("settings.json").exists());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "pre-existing");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[derive(diesel::QueryableByName)]
    struct Koin {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        koin: i64,
    }

    #[derive(diesel::QueryableByName)]
    struct NameRow {
        #[diesel(sql_type = Text)]
        name: String,
    }
}
