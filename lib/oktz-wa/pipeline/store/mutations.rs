//! Executor transaksi untuk mutation typed (non-JSON).

use std::path::PathBuf;

use diesel::QueryableByName;
use diesel::RunQueryDsl;
use diesel::sql_types::{BigInt, Double, Nullable, Text};
use oktz_plugin_api::{Mutation, RpgStat, Scalar};
use serde_json::Value;

use super::super::normalize_user_key;
use super::store::StoreWriteError;

fn err(e: impl std::fmt::Display) -> StoreWriteError {
    StoreWriteError {
        path: PathBuf::from("oktz.db"),
        detail: e.to_string(),
    }
}

fn exec(conn: &mut diesel::sqlite::SqliteConnection, sql: &str) -> Result<(), StoreWriteError> {
    diesel::sql_query(sql)
        .execute(conn)
        .map(|_| ())
        .map_err(err)
}

#[derive(QueryableByName)]
struct IntRow {
    #[diesel(sql_type = BigInt)]
    n: i64,
}

#[derive(QueryableByName)]
struct OptIntRow {
    #[diesel(sql_type = Nullable<BigInt>)]
    n: Option<i64>,
}

#[derive(QueryableByName)]
struct KeyRow {
    #[diesel(sql_type = Text)]
    key: String,
}

fn key_of(jid: &str) -> Result<String, StoreWriteError> {
    normalize_user_key(jid).ok_or_else(|| err(format!("jid tidak valid: {jid}")))
}

fn next_revision(conn: &mut diesel::sqlite::SqliteConnection) -> Result<i64, StoreWriteError> {
    let rows: Vec<OptIntRow> =
        diesel::sql_query("SELECT value_int AS n FROM sync_meta WHERE \"key\" = 'next_revision'")
            .load(conn)
            .map_err(err)?;
    let next = rows.first().and_then(|r| r.n).unwrap_or(0) + 1;
    diesel::sql_query(
        "INSERT INTO sync_meta (\"key\", value_int, value_text) VALUES ('next_revision', ?1, NULL)
         ON CONFLICT(\"key\") DO UPDATE SET value_int = excluded.value_int",
    )
    .bind::<BigInt, _>(next)
    .execute(conn)
    .map_err(err)?;
    Ok(next)
}

fn row_key(cols: &[(&str, String)]) -> String {
    let mut parts = Vec::new();
    for (k, v) in cols {
        let esc = v.replace('%', "%25").replace('\u{1f}', "%1F");
        parts.push(format!("{k}={esc}"));
    }
    parts.join("\u{1f}")
}

fn mark_row(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    keys: &[(&str, String)],
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let rev = next_revision(conn)?;
    let mut sql =
        format!("UPDATE {table} SET updated_at = ?1, revision = ?2, deleted = 0, origin = 'local'");
    if !keys.is_empty() {
        sql.push_str(" WHERE ");
        let clauses: Vec<String> = keys
            .iter()
            .map(|(c, v)| format!("\"{c}\" = '{}'", v.replace('\'', "''")))
            .collect();
        sql.push_str(&clauses.join(" AND "));
    }
    diesel::sql_query(sql)
        .bind::<BigInt, _>(now_ms)
        .bind::<BigInt, _>(rev)
        .execute(conn)
        .map_err(err)?;
    let rk = row_key(keys);
    diesel::sql_query(
        "INSERT INTO sync_outbox (table_name, row_key, op, revision, attempt, created_at)
         VALUES (?1, ?2, 'upsert', ?3, 0, ?4)
         ON CONFLICT(table_name, row_key) DO UPDATE SET op = 'upsert',
             revision = excluded.revision, attempt = 0, created_at = excluded.created_at",
    )
    .bind::<Text, _>(table)
    .bind::<Text, _>(rk)
    .bind::<BigInt, _>(rev)
    .bind::<BigInt, _>(now_ms)
    .execute(conn)
    .map_err(err)?;
    Ok(())
}

fn ensure_user(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    now_ms: i64,
    energi: i64,
) -> Result<(), StoreWriteError> {
    let rows: Vec<KeyRow> =
        diesel::sql_query("SELECT user_key AS \"key\" FROM users WHERE user_key = ?1")
            .bind::<Text, _>(key)
            .load(conn)
            .map_err(err)?;
    if rows.is_empty() {
        let clean = key.strip_prefix("lid:").unwrap_or(key);
        let is_lid = key.starts_with("lid:");
        let jid = if is_lid { "" } else { key };
        let lid = if is_lid { clean } else { "" };
        let number = if is_lid { "" } else { key };
        diesel::sql_query(
            "INSERT INTO users (user_key, jid, lid, number, name, koin, saldo, energi, exp, level, is_premium, is_partner, is_banned, is_registered, reg_name, reg_age, reg_gender, registered_at, last_registered_at, registration_count, has_claimed_register_reward, unregistered_at, last_seen, clan_id, birthday, tempmail, active_days, updated_at, revision, deleted, origin)
             VALUES (?1,?2,?3,?4,'Unknown',0,0,?5,0,1,0,0,0,0,NULL,NULL,NULL,NULL,NULL,0,0,NULL,NULL,NULL,NULL,NULL,0,?6,0,0,'local')",
        )
        .bind::<Text, _>(key)
        .bind::<Text, _>(jid)
        .bind::<Text, _>(lid)
        .bind::<Text, _>(number)
        .bind::<BigInt, _>(energi)
        .bind::<BigInt, _>(now_ms)
        .execute(conn)
        .map_err(err)?;
        mark_row(conn, "users", &[("user_key", key.to_string())], now_ms)?;
    }
    Ok(())
}

fn get_i64(
    conn: &mut diesel::sqlite::SqliteConnection,
    sql: &str,
    key: &str,
) -> Result<Option<i64>, StoreWriteError> {
    let rows: Vec<OptIntRow> = diesel::sql_query(sql)
        .bind::<Text, _>(key)
        .load(conn)
        .map_err(err)?;
    Ok(rows.first().and_then(|r| r.n))
}

fn set_user_i64(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    col: &str,
    value: i64,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let sql = format!("UPDATE users SET \"{col}\" = ?1 WHERE user_key = ?2");
    diesel::sql_query(sql)
        .bind::<BigInt, _>(value)
        .bind::<Text, _>(key)
        .execute(conn)
        .map_err(err)?;
    mark_row(conn, "users", &[("user_key", key.to_string())], now_ms)
}

fn adjust_koin(
    conn: &mut diesel::sqlite::SqliteConnection,
    jid: &str,
    delta: i64,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let key = key_of(jid)?;
    ensure_user(conn, &key, now_ms, 99_999)?;
    let cur = get_i64(
        conn,
        "SELECT koin AS n FROM users WHERE user_key = ?1",
        &key,
    )?
    .unwrap_or(0);
    let next = if cur == -1 {
        -1
    } else {
        cur.saturating_add(delta).clamp(0, 9_000_000_000_000)
    };
    set_user_i64(conn, &key, "koin", next, now_ms)
}

fn adjust_exp(
    conn: &mut diesel::sqlite::SqliteConnection,
    jid: &str,
    delta: i64,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let key = key_of(jid)?;
    ensure_user(conn, &key, now_ms, 99_999)?;
    let rows: Vec<OptIntRow> = diesel::sql_query("SELECT exp AS n FROM users WHERE user_key = ?1")
        .bind::<Text, _>(&key)
        .load(conn)
        .map_err(err)?;
    let old = rows.first().and_then(|r| r.n).unwrap_or(0);
    if old == -1 {
        set_user_i64(conn, &key, "exp", -1, now_ms)?;
        return Ok(());
    }
    let next = old.saturating_add(delta).clamp(0, 9_000_000_000);
    let old_level = old.div_euclid(10_000) + 1;
    let new_level = next.div_euclid(10_000) + 1;
    let sql = "UPDATE users SET exp = ?1, level = ?2 WHERE user_key = ?3";
    diesel::sql_query(sql)
        .bind::<BigInt, _>(next)
        .bind::<BigInt, _>(new_level)
        .bind::<Text, _>(&key)
        .execute(conn)
        .map_err(err)?;
    if new_level > old_level {
        let max_health = 100 + (new_level - 1) * 10;
        let max_mana = 100 + (new_level - 1) * 5;
        let max_stamina = 100 + (new_level - 1) * 5;
        diesel::sql_query(
            "INSERT INTO user_rpg (user_key, stamina, max_stamina, health, max_health, mana, max_mana, attack, defense, luck, bank, garden_max_plots, updated_at, revision, deleted, origin)
             VALUES (?1,?2,?3,?2,?4,?3,?5,10,5,5,0,3,?6,0,0,'local')
             ON CONFLICT(user_key) DO UPDATE SET stamina=excluded.stamina, max_stamina=excluded.max_stamina,
               health=excluded.health, max_health=excluded.max_health, mana=excluded.mana, max_mana=excluded.max_mana",
        )
        .bind::<Text, _>(&key)
        .bind::<BigInt, _>(max_stamina)
        .bind::<BigInt, _>(max_health)
        .bind::<BigInt, _>(max_mana)
        .bind::<BigInt, _>(max_mana)
        .bind::<BigInt, _>(now_ms)
        .execute(conn)
        .map_err(err)?;
        mark_row(conn, "user_rpg", &[("user_key", key.clone())], now_ms)?;
    }
    mark_row(conn, "users", &[("user_key", key)], now_ms)
}

fn adjust_energi(
    conn: &mut diesel::sqlite::SqliteConnection,
    jid: &str,
    delta: i64,
    fallback: i64,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let key = key_of(jid)?;
    ensure_user(conn, &key, now_ms, fallback)?;
    let cur = get_i64(
        conn,
        "SELECT energi AS n FROM users WHERE user_key = ?1",
        &key,
    )?
    .unwrap_or(fallback);
    let next = if cur == -1 {
        if delta < 0 {
            (25i64.saturating_add(delta)).max(0)
        } else {
            -1
        }
    } else {
        cur.saturating_add(delta).max(0)
    };
    set_user_i64(conn, &key, "energi", next, now_ms)
}

fn adjust_rpg_stat(
    conn: &mut diesel::sqlite::SqliteConnection,
    jid: &str,
    stat: RpgStat,
    value: Option<i64>,
    delta: Option<i64>,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let key = key_of(jid)?;
    ensure_user(conn, &key, now_ms, 99_999)?;
    let col = stat.column();
    let rows: Vec<OptIntRow> = diesel::sql_query(format!(
        "SELECT \"{col}\" AS n FROM user_rpg WHERE user_key = ?1"
    ))
    .bind::<Text, _>(&key)
    .load(conn)
    .map_err(err)?;
    if rows.is_empty() {
        diesel::sql_query("INSERT INTO user_rpg (user_key, updated_at, revision, deleted, origin) VALUES (?1,?2,0,0,'local')")
            .bind::<Text, _>(&key)
            .bind::<BigInt, _>(now_ms)
            .execute(conn)
            .map_err(err)?;
    }
    let default = match stat {
        RpgStat::Stamina
        | RpgStat::MaxStamina
        | RpgStat::Health
        | RpgStat::MaxHealth
        | RpgStat::Mana
        | RpgStat::MaxMana => 100,
        RpgStat::Attack => 10,
        RpgStat::Defense | RpgStat::Luck => 5,
        RpgStat::Bank => 0,
    };
    let cur = rows.first().and_then(|r| r.n).unwrap_or(default);
    let next = if let Some(v) = value {
        v
    } else {
        cur.saturating_add(delta.unwrap_or(0)).max(0)
    };
    diesel::sql_query(format!(
        "UPDATE user_rpg SET \"{col}\" = ?1 WHERE user_key = ?2"
    ))
    .bind::<BigInt, _>(next)
    .bind::<Text, _>(&key)
    .execute(conn)
    .map_err(err)?;
    mark_row(conn, "user_rpg", &[("user_key", key)], now_ms)
}

fn inventory_delta(
    conn: &mut diesel::sqlite::SqliteConnection,
    jid: &str,
    item: &str,
    delta: i64,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let key = key_of(jid)?;
    ensure_user(conn, &key, now_ms, 99_999)?;
    let rows: Vec<OptIntRow> =
        diesel::sql_query("SELECT qty AS n FROM user_inventory WHERE user_key = ?1 AND item = ?2")
            .bind::<Text, _>(&key)
            .bind::<Text, _>(item)
            .load(conn)
            .map_err(err)?;
    let cur = rows.first().and_then(|r| r.n).unwrap_or(0);
    let next = cur.saturating_add(delta);
    if next < 0 {
        return Err(err(format!(
            "inventory {item} tidak cukup: {cur} + {delta}"
        )));
    }
    diesel::sql_query("INSERT INTO user_inventory (user_key, item, qty, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key, item) DO UPDATE SET qty=excluded.qty")
        .bind::<Text, _>(&key)
        .bind::<Text, _>(item)
        .bind::<BigInt, _>(next)
        .bind::<BigInt, _>(now_ms)
        .execute(conn)
        .map_err(err)?;
    mark_row(
        conn,
        "user_inventory",
        &[("user_key", key), ("item", item.to_string())],
        now_ms,
    )
}

fn transfer_koin(
    conn: &mut diesel::sqlite::SqliteConnection,
    from: &str,
    to: &str,
    amount: i64,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    if amount <= 0 {
        return Err(err("transfer koin harus positif"));
    }
    let from_key = key_of(from)?;
    let to_key = key_of(to)?;
    ensure_user(conn, &from_key, now_ms, 99_999)?;
    ensure_user(conn, &to_key, now_ms, 99_999)?;
    let cur = get_i64(
        conn,
        "SELECT koin AS n FROM users WHERE user_key = ?1",
        &from_key,
    )?
    .unwrap_or(0);
    if cur == -1 || cur < amount {
        return Err(err("koin tidak cukup"));
    }
    let to_cur = get_i64(
        conn,
        "SELECT koin AS n FROM users WHERE user_key = ?1",
        &to_key,
    )?
    .unwrap_or(0);
    set_user_i64(conn, &from_key, "koin", cur - amount, now_ms)?;
    let to_next = if to_cur == -1 {
        -1
    } else {
        to_cur.saturating_add(amount).min(9_000_000_000_000)
    };
    set_user_i64(conn, &to_key, "koin", to_next, now_ms)?;
    Ok(())
}

fn transfer_inventory(
    conn: &mut diesel::sqlite::SqliteConnection,
    from: &str,
    to: &str,
    item: &str,
    amount: i64,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    if amount <= 0 {
        return Err(err("transfer inventory harus positif"));
    }
    let from_key = key_of(from)?;
    let rows: Vec<OptIntRow> =
        diesel::sql_query("SELECT qty AS n FROM user_inventory WHERE user_key = ?1 AND item = ?2")
            .bind::<Text, _>(&from_key)
            .bind::<Text, _>(item)
            .load(conn)
            .map_err(err)?;
    let cur = rows.first().and_then(|r| r.n).unwrap_or(0);
    if cur < amount {
        return Err(err("inventory tidak cukup"));
    }
    inventory_delta(conn, from, item, -amount, now_ms)?;
    inventory_delta(conn, to, item, amount, now_ms)?;
    Ok(())
}

fn set_setting_scalar(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Scalar,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let (kind, bv, iv, rv, tv) = match value {
        Scalar::Null => ("null", None, None, None, None),
        Scalar::Bool(b) => ("bool", Some(i64::from(*b)), None, None, None),
        Scalar::Int(i) => ("int", None, Some(*i), None, None),
        Scalar::Real(f) => ("real", None, None, Some(*f), None),
        Scalar::Text(s) => ("text", None, None, None, Some(s.clone())),
    };
    diesel::sql_query(
        "INSERT INTO settings_typed (\"key\", kind, bool_value, int_value, real_value, text_value, updated_at, revision, deleted, origin)
         VALUES (?1,?2,?3,?4,?5,?6,?7,0,0,'local')
         ON CONFLICT(\"key\") DO UPDATE SET kind=excluded.kind, bool_value=excluded.bool_value,
           int_value=excluded.int_value, real_value=excluded.real_value, text_value=excluded.text_value",
    )
    .bind::<Text, _>(key)
    .bind::<Text, _>(kind)
    .bind::<Nullable<BigInt>, _>(bv)
    .bind::<Nullable<BigInt>, _>(iv)
    .bind::<Nullable<Double>, _>(rv)
    .bind::<Nullable<Text>, _>(tv)
    .bind::<BigInt, _>(now_ms)
    .execute(conn)
    .map_err(err)?;
    mark_row(conn, "settings_typed", &[("key", key.to_string())], now_ms)
}

fn apply_one(
    conn: &mut diesel::sqlite::SqliteConnection,
    m: &Mutation,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    match m {
        Mutation::AdjustKoin { jid, delta } | Mutation::AddKoin { jid, amount: delta } => {
            adjust_koin(conn, jid, *delta, now_ms)
        }
        Mutation::AdjustExp { jid, delta } | Mutation::AddExp { jid, amount: delta } => {
            adjust_exp(conn, jid, *delta, now_ms)
        }
        Mutation::AdjustEnergi {
            jid,
            delta,
            fallback,
        } => adjust_energi(conn, jid, *delta, *fallback, now_ms),
        Mutation::AddEnergi {
            jid,
            amount,
            fallback,
        } => adjust_energi(conn, jid, *amount, *fallback, now_ms),
        Mutation::TransferKoin { from, to, amount } => {
            transfer_koin(conn, from, to, *amount, now_ms)
        }
        Mutation::InventoryDelta { jid, item, delta } => {
            inventory_delta(conn, jid, item, *delta, now_ms)
        }
        Mutation::AddInventory { jid, item, amount } => {
            inventory_delta(conn, jid, item, *amount, now_ms)
        }
        Mutation::TransferInventory {
            from,
            to,
            item,
            amount,
        } => transfer_inventory(conn, from, to, item, *amount, now_ms),
        Mutation::AdjustRpgStat { jid, stat, delta } => {
            adjust_rpg_stat(conn, jid, *stat, None, Some(*delta), now_ms)
        }
        Mutation::SetRpgStat { jid, stat, value } => {
            adjust_rpg_stat(conn, jid, *stat, Some(*value), None, now_ms)
        }
        Mutation::SetUserFlag { jid, flag, value } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            let col = flag.column();
            let sql = format!("UPDATE users SET \"{col}\" = ?1 WHERE user_key = ?2");
            diesel::sql_query(sql)
                .bind::<BigInt, _>(i64::from(*value))
                .bind::<Text, _>(&key)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "users", &[("user_key", key)], now_ms)
        }
        Mutation::SetUserSetting {
            jid,
            key: setting,
            value,
        } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            let col = setting.column();
            let sql = format!(
                "INSERT INTO user_settings (user_key, \"{col}\", updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET \"{col}\"=excluded.\"{col}\""
            );
            diesel::sql_query(sql)
                .bind::<Text, _>(&key)
                .bind::<BigInt, _>(i64::from(*value))
                .bind::<BigInt, _>(now_ms)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "user_settings", &[("user_key", key)], now_ms)
        }
        Mutation::SetUserAccess {
            jid,
            cmd,
            expired_ms,
        } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_access (user_key, cmd, expired_ms, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key, cmd) DO UPDATE SET expired_ms=excluded.expired_ms")
                .bind::<Text, _>(&key).bind::<Text, _>(cmd).bind::<Nullable<BigInt>, _>(*expired_ms).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "user_access",
                &[("user_key", key), ("cmd", cmd.clone())],
                now_ms,
            )
        }
        Mutation::DeleteUserAccess { jid, cmd } => {
            let key = key_of(jid)?;
            diesel::sql_query("DELETE FROM user_access WHERE user_key = ?1 AND cmd = ?2")
                .bind::<Text, _>(&key)
                .bind::<Text, _>(cmd)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "user_access",
                &[("user_key", key), ("cmd", cmd.clone())],
                now_ms,
            )
        }
        Mutation::SetCooldown {
            jid,
            command,
            until_ms,
        } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_cooldowns (user_key, command, until_ms, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key, command) DO UPDATE SET until_ms=excluded.until_ms")
                .bind::<Text, _>(&key).bind::<Text, _>(command).bind::<BigInt, _>(*until_ms).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "user_cooldowns",
                &[("user_key", key), ("command", command.clone())],
                now_ms,
            )
        }
        Mutation::AddUnlockedFeature { jid, feature } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT OR IGNORE INTO user_features (user_key, feature, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local')")
                .bind::<Text, _>(&key).bind::<Text, _>(feature).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "user_features",
                &[("user_key", key), ("feature", feature.clone())],
                now_ms,
            )
        }
        Mutation::RemoveUnlockedFeature { jid, feature } => {
            let key = key_of(jid)?;
            diesel::sql_query("DELETE FROM user_features WHERE user_key = ?1 AND feature = ?2")
                .bind::<Text, _>(&key)
                .bind::<Text, _>(feature)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "user_features",
                &[("user_key", key), ("feature", feature.clone())],
                now_ms,
            )
        }
        Mutation::SetUserProfile {
            jid,
            name,
            birthday,
            tempmail,
            reg_name,
            reg_age,
            reg_gender,
        } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            for (col, val) in [
                ("name", name),
                ("birthday", birthday),
                ("tempmail", tempmail),
                ("reg_name", reg_name),
                ("reg_age", reg_age),
                ("reg_gender", reg_gender),
            ] {
                if let Some(v) = val {
                    let sql = format!("UPDATE users SET \"{col}\" = ?1 WHERE user_key = ?2");
                    diesel::sql_query(sql)
                        .bind::<Text, _>(v)
                        .bind::<Text, _>(&key)
                        .execute(conn)
                        .map_err(err)?;
                }
            }
            mark_row(conn, "users", &[("user_key", key)], now_ms)
        }
        Mutation::SetSpouse { jid, spouse, now } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_rpg (user_key, spouse_key, married_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET spouse_key=excluded.spouse_key, married_at=excluded.married_at")
                .bind::<Text, _>(&key).bind::<Nullable<Text>, _>(spouse.clone()).bind::<Nullable<BigInt>, _>(if spouse.is_some() { Some(*now) } else { None }).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_rpg", &[("user_key", key)], now_ms)
        }
        Mutation::SetGuildId { jid, guild_id } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_rpg (user_key, guild_id, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET guild_id=excluded.guild_id")
                .bind::<Text, _>(&key).bind::<Nullable<Text>, _>(guild_id.clone()).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_rpg", &[("user_key", key)], now_ms)
        }
        Mutation::SetLastHourly { jid, at } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_rpg (user_key, last_hourly, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET last_hourly=excluded.last_hourly")
                .bind::<Text, _>(&key).bind::<BigInt, _>(*at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_rpg", &[("user_key", key)], now_ms)
        }
        Mutation::GardenPlant {
            jid,
            crop,
            planted_at,
        } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            let rows: Vec<IntRow> = diesel::sql_query(
                "SELECT COUNT(*) AS n FROM user_garden_plots WHERE user_key = ?1",
            )
            .bind::<Text, _>(&key)
            .load(conn)
            .map_err(err)?;
            let idx = rows.first().map(|r| r.n).unwrap_or(0);
            diesel::sql_query("INSERT INTO user_garden_plots (user_key, plot_index, crop, planted_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,0,0,'local') ON CONFLICT(user_key, plot_index) DO UPDATE SET crop=excluded.crop, planted_at=excluded.planted_at")
                .bind::<Text, _>(&key).bind::<BigInt, _>(idx).bind::<Text, _>(crop).bind::<BigInt, _>(*planted_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "user_garden_plots",
                &[("user_key", key), ("plot_index", idx.to_string())],
                now_ms,
            )
        }
        Mutation::GardenHarvest { jid, plot_index } => {
            let key = key_of(jid)?;
            diesel::sql_query(
                "DELETE FROM user_garden_plots WHERE user_key = ?1 AND plot_index = ?2",
            )
            .bind::<Text, _>(&key)
            .bind::<BigInt, _>(*plot_index)
            .execute(conn)
            .map_err(err)?;
            mark_row(
                conn,
                "user_garden_plots",
                &[("user_key", key), ("plot_index", plot_index.to_string())],
                now_ms,
            )
        }
        Mutation::SetGardenMaxPlots { jid, max_plots } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_rpg (user_key, garden_max_plots, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET garden_max_plots=excluded.garden_max_plots")
                .bind::<Text, _>(&key).bind::<BigInt, _>(*max_plots).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_rpg", &[("user_key", key)], now_ms)
        }
        Mutation::SetPet {
            jid,
            pet_type,
            name,
            level,
            exp,
            hunger,
            attack,
            defense,
            luck,
        } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_pets (user_key, pet_type, name, level, exp, hunger, attack, defense, luck, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET pet_type=excluded.pet_type, name=excluded.name, level=excluded.level, exp=excluded.exp, hunger=excluded.hunger, attack=excluded.attack, defense=excluded.defense, luck=excluded.luck")
                .bind::<Text, _>(&key).bind::<Text, _>(pet_type).bind::<Text, _>(name).bind::<BigInt, _>(*level).bind::<BigInt, _>(*exp).bind::<BigInt, _>(*hunger).bind::<BigInt, _>(*attack).bind::<BigInt, _>(*defense).bind::<BigInt, _>(*luck).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_pets", &[("user_key", key)], now_ms)
        }
        Mutation::ClearPet { jid } => {
            let key = key_of(jid)?;
            diesel::sql_query("DELETE FROM user_pets WHERE user_key = ?1")
                .bind::<Text, _>(&key)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "user_pets", &[("user_key", key)], now_ms)
        }
        Mutation::AddPetStorage {
            jid,
            pet_type,
            name,
            level,
            exp,
            hunger,
            attack,
            defense,
            luck,
            birth_date,
        } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_pet_storage (user_key, pet_type, name, level, exp, hunger, attack, defense, luck, birth_date, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,0,0,'local')")
                .bind::<Text, _>(&key).bind::<Text, _>(pet_type).bind::<Text, _>(name).bind::<BigInt, _>(*level).bind::<BigInt, _>(*exp).bind::<BigInt, _>(*hunger).bind::<Nullable<BigInt>, _>(*attack).bind::<Nullable<BigInt>, _>(*defense).bind::<Nullable<BigInt>, _>(*luck).bind::<BigInt, _>(*birth_date).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_pet_storage", &[("user_key", key)], now_ms)
        }
        Mutation::RemovePetStorage { jid, id } => {
            let key = key_of(jid)?;
            diesel::sql_query("DELETE FROM user_pet_storage WHERE user_key = ?1 AND id = ?2")
                .bind::<Text, _>(&key)
                .bind::<BigInt, _>(*id)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "user_pet_storage",
                &[("user_key", key), ("id", id.to_string())],
                now_ms,
            )
        }
        Mutation::StartExpedition {
            jid,
            kind,
            started_at,
            duration,
        } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_expeditions (user_key, kind, started_at, duration, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,0,0,'local')")
                .bind::<Text, _>(&key).bind::<Text, _>(kind).bind::<BigInt, _>(*started_at).bind::<BigInt, _>(*duration).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_expeditions", &[("user_key", key)], now_ms)
        }
        Mutation::ClaimExpedition { jid, id } => {
            let key = key_of(jid)?;
            diesel::sql_query("DELETE FROM user_expeditions WHERE user_key = ?1 AND id = ?2")
                .bind::<Text, _>(&key)
                .bind::<BigInt, _>(*id)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "user_expeditions",
                &[("user_key", key), ("id", id.to_string())],
                now_ms,
            )
        }
        Mutation::SetEnchant { jid, item, level } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_enchants (user_key, item, level, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key, item) DO UPDATE SET level=excluded.level")
                .bind::<Text, _>(&key).bind::<Text, _>(item).bind::<BigInt, _>(*level).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "user_enchants",
                &[("user_key", key), ("item", item.clone())],
                now_ms,
            )
        }
        Mutation::SetDailyChallenge {
            jid,
            name,
            challenge_type,
            target,
            reward_gold,
            reward_exp,
            progress,
            date_key,
            claimed,
        } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_daily_challenge (user_key, name, challenge_type, target, reward_gold, reward_exp, progress, date_key, claimed, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET name=excluded.name, challenge_type=excluded.challenge_type, target=excluded.target, reward_gold=excluded.reward_gold, reward_exp=excluded.reward_exp, progress=excluded.progress, date_key=excluded.date_key, claimed=excluded.claimed")
                .bind::<Text, _>(&key).bind::<Text, _>(name).bind::<Text, _>(challenge_type).bind::<BigInt, _>(*target).bind::<BigInt, _>(*reward_gold).bind::<BigInt, _>(*reward_exp).bind::<BigInt, _>(*progress).bind::<Text, _>(date_key).bind::<BigInt, _>(i64::from(*claimed)).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_daily_challenge", &[("user_key", key)], now_ms)
        }
        Mutation::SetSettingTyped { key, value } => set_setting_scalar(conn, key, value, now_ms),
        Mutation::SetOwnerStatus {
            user_key,
            display_name,
        } => {
            let key = key_of(user_key)?;
            diesel::sql_query("INSERT INTO owner_users (user_key, display_name, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET display_name=excluded.display_name")
                .bind::<Text, _>(&key).bind::<Nullable<Text>, _>(display_name.clone()).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "owner_users", &[("user_key", key)], now_ms)
        }
        Mutation::SetPremiumStatus {
            user_key,
            expired_at,
        } => {
            let key = key_of(user_key)?;
            diesel::sql_query("INSERT INTO premium_users (user_key, expired_at, added_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET expired_at=excluded.expired_at")
                .bind::<Text, _>(&key).bind::<Nullable<BigInt>, _>(*expired_at).bind::<BigInt, _>(now_ms).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "premium_users", &[("user_key", key)], now_ms)
        }
        Mutation::SetPartnerStatus {
            user_key,
            expired_at,
        } => {
            let key = key_of(user_key)?;
            diesel::sql_query("INSERT INTO partner_users (user_key, expired_at, added_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET expired_at=excluded.expired_at")
                .bind::<Text, _>(&key).bind::<Nullable<BigInt>, _>(*expired_at).bind::<BigInt, _>(now_ms).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "partner_users", &[("user_key", key)], now_ms)
        }
        Mutation::SetBannedUser {
            user_key,
            reason,
            banned_at,
        } => {
            let key = key_of(user_key)?;
            diesel::sql_query("INSERT INTO banned_users (user_key, reason, banned_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET reason=excluded.reason, banned_at=excluded.banned_at")
                .bind::<Text, _>(&key).bind::<Nullable<Text>, _>(reason.clone()).bind::<BigInt, _>(*banned_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "banned_users", &[("user_key", key)], now_ms)
        }
        Mutation::DeleteBannedUser { user_key } => {
            let key = key_of(user_key)?;
            diesel::sql_query("DELETE FROM banned_users WHERE user_key = ?1")
                .bind::<Text, _>(&key)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "banned_users", &[("user_key", key)], now_ms)
        }
        Mutation::UpsertLidCache { lid, pn } => {
            diesel::sql_query("INSERT INTO lid_cache (lid, pn, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(lid) DO UPDATE SET pn=excluded.pn")
                .bind::<Text, _>(lid).bind::<Text, _>(pn).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "lid_cache", &[("lid", lid.clone())], now_ms)
        }
        Mutation::SetGroupField { jid, field, value } => {
            let col = field.as_str();
            if [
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
                "welcome_msg",
                "goodbye_msg",
                "intro",
                "lang",
                "bot_mode",
                "self_admin",
                "public_admin",
                "only_admin",
            ]
            .contains(&col)
            {
                let (kind, v) = match value {
                    Scalar::Bool(b) => ("int", i64::from(*b).to_string()),
                    Scalar::Int(i) => ("int", i.to_string()),
                    Scalar::Real(f) => ("real", f.to_string()),
                    Scalar::Text(s) => ("text", s.clone()),
                    Scalar::Null => ("null", String::new()),
                };
                let sql = format!("UPDATE groups SET \"{col}\" = ?1 WHERE chat_jid = ?2");
                if kind == "int" {
                    let n: i64 = v.parse().unwrap_or(0);
                    diesel::sql_query(sql)
                        .bind::<BigInt, _>(n)
                        .bind::<Text, _>(jid)
                        .execute(conn)
                        .map_err(err)?;
                } else {
                    diesel::sql_query(sql)
                        .bind::<Text, _>(&v)
                        .bind::<Text, _>(jid)
                        .execute(conn)
                        .map_err(err)?;
                }
            } else {
                let text = match value {
                    Scalar::Bool(b) => b.to_string(),
                    Scalar::Int(i) => i.to_string(),
                    Scalar::Real(f) => f.to_string(),
                    Scalar::Text(s) => s.clone(),
                    Scalar::Null => "null".into(),
                };
                let kind = match value {
                    Scalar::Bool(_) => "bool",
                    Scalar::Int(_) => "int",
                    Scalar::Real(_) => "real",
                    Scalar::Text(_) => "text",
                    Scalar::Null => "null",
                };
                diesel::sql_query("INSERT INTO group_settings (chat_jid, \"key\", kind, value_text, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,0,0,'local') ON CONFLICT(chat_jid, \"key\") DO UPDATE SET kind=excluded.kind, value_text=excluded.value_text")
                    .bind::<Text, _>(jid).bind::<Text, _>(field).bind::<Text, _>(kind).bind::<Text, _>(text).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            }
            mark_row(conn, "groups", &[("chat_jid", jid.clone())], now_ms)
        }
        Mutation::SetGroupCustomReply {
            jid,
            trigger,
            reply_text,
            created_by,
            created_at,
        } => {
            diesel::sql_query("INSERT INTO group_custom_replies (chat_jid, trigger, reply_text, created_by, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,0,0,'local') ON CONFLICT(chat_jid, trigger) DO UPDATE SET reply_text=excluded.reply_text")
                .bind::<Text, _>(jid).bind::<Text, _>(trigger).bind::<Text, _>(reply_text).bind::<Nullable<Text>, _>(created_by.clone()).bind::<BigInt, _>(*created_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "group_custom_replies",
                &[("chat_jid", jid.clone()), ("trigger", trigger.clone())],
                now_ms,
            )
        }
        Mutation::DeleteGroupCustomReply { jid, trigger } => {
            diesel::sql_query(
                "DELETE FROM group_custom_replies WHERE chat_jid = ?1 AND trigger = ?2",
            )
            .bind::<Text, _>(jid)
            .bind::<Text, _>(trigger)
            .execute(conn)
            .map_err(err)?;
            mark_row(
                conn,
                "group_custom_replies",
                &[("chat_jid", jid.clone()), ("trigger", trigger.clone())],
                now_ms,
            )
        }
        Mutation::ClearUsers => {
            diesel::sql_query("DELETE FROM users")
                .execute(conn)
                .map_err(err)?;
            Ok(())
        }
        Mutation::ClearGroups => {
            diesel::sql_query("DELETE FROM groups")
                .execute(conn)
                .map_err(err)?;
            Ok(())
        }
        Mutation::ClearGuilds => {
            diesel::sql_query("DELETE FROM guilds")
                .execute(conn)
                .map_err(err)?;
            Ok(())
        }
        Mutation::ClearClans => {
            diesel::sql_query("DELETE FROM clans")
                .execute(conn)
                .map_err(err)?;
            Ok(())
        }
        Mutation::ClearAllBotData => {
            for t in [
                "users",
                "groups",
                "guilds",
                "clans",
                "premium_users",
                "partner_users",
                "owner_users",
                "banned_users",
                "sewa_groups",
                "jadibot_sessions",
            ] {
                diesel::sql_query(format!("DELETE FROM {t}"))
                    .execute(conn)
                    .map_err(err)?;
            }
            Ok(())
        }
        Mutation::SnapshotBackup { .. } => Ok(()),
        Mutation::SetUser { jid, data } => {
            let key = key_of(jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            let current = super::read::user_snapshot(conn, &key)
                .map_err(err)?
                .unwrap_or_else(|| serde_json::json!({}));
            let mut temp = serde_json::json!({});
            if let Some(obj) = temp.as_object_mut() {
                obj.insert(key.clone(), current);
            }
            super::apply_set_user(&mut temp, &key, data, now_ms);
            let merged = temp
                .get(&key)
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            super::migrate::put_user_value(conn, &key, &merged, now_ms).map_err(err)?;
            mark_row(conn, "users", &[("user_key", key)], now_ms)
        }
        Mutation::SetGroup { jid, data } => {
            if jid.is_empty() {
                return Ok(());
            }
            let current = super::read::group_snapshot(conn, jid)
                .map_err(err)?
                .unwrap_or_else(|| serde_json::json!({}));
            let mut temp = serde_json::json!({});
            if let Some(obj) = temp.as_object_mut() {
                obj.insert(jid.clone(), current);
            }
            super::apply_set_group(&mut temp, jid, data);
            let merged = temp
                .get(jid)
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            super::migrate::put_group_value(conn, jid, &merged, now_ms).map_err(err)?;
            mark_row(conn, "groups", &[("chat_jid", jid.clone())], now_ms)
        }
        Mutation::SetSetting { key, value } => {
            super::migrate::replace_setting(conn, key, value).map_err(err)?;
            mark_row(conn, "settings_typed", &[("key", key.clone())], now_ms)
        }
        _ => Err(err(format!("mutation belum didukung: {m:?}"))),
    }
}

fn run_backup(
    conn: &mut diesel::sqlite::SqliteConnection,
    path: &str,
) -> Result<(), StoreWriteError> {
    let p = std::path::Path::new(path);
    if p.is_absolute() || path.split(['/', '\\']).any(|s| s == "..") || path.contains('\0') {
        return Err(err("path backup tidak aman"));
    }
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(err)?;
    }
    let escaped = path.replace('\'', "''");
    diesel::sql_query(format!("VACUUM INTO '{escaped}'"))
        .execute(conn)
        .map_err(err)?;
    Ok(())
}

pub fn apply_mutations(
    conn: &mut diesel::sqlite::SqliteConnection,
    mutations: &[Mutation],
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    for m in mutations {
        if let Mutation::SnapshotBackup { path } = m {
            run_backup(conn, path)?;
        }
    }
    exec(conn, "BEGIN IMMEDIATE")?;
    let res = (|| -> Result<(), StoreWriteError> {
        for m in mutations {
            apply_one(conn, m, now_ms)?;
        }
        Ok(())
    })();
    match res {
        Ok(()) => exec(conn, "COMMIT"),
        Err(e) => {
            let _ = exec(conn, "ROLLBACK");
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::connection::Connection;

    fn conn() -> diesel::sqlite::SqliteConnection {
        let mut c = diesel::sqlite::SqliteConnection::establish(":memory:").unwrap();
        super::super::schema::create_schema(&mut c).unwrap();
        c
    }

    #[test]
    fn adjust_koin_exp_energi_clamps_limits_and_unlimited() {
        let mut c = conn();
        apply_mutations(
            &mut c,
            &[Mutation::AdjustKoin {
                jid: "628111".into(),
                delta: 100,
            }],
            1,
        )
        .unwrap();
        apply_mutations(
            &mut c,
            &[Mutation::AdjustKoin {
                jid: "628111".into(),
                delta: -500,
            }],
            2,
        )
        .unwrap();
        let k: Vec<IntRow> =
            diesel::sql_query("SELECT koin AS n FROM users WHERE user_key='628111'")
                .load(&mut c)
                .unwrap();
        assert_eq!(k[0].n, 0);
        apply_mutations(
            &mut c,
            &[Mutation::AdjustExp {
                jid: "628111".into(),
                delta: 10_000,
            }],
            3,
        )
        .unwrap();
        let e: Vec<IntRow> =
            diesel::sql_query("SELECT exp AS n FROM users WHERE user_key='628111'")
                .load(&mut c)
                .unwrap();
        assert_eq!(e[0].n, 10_000);
        apply_mutations(
            &mut c,
            &[Mutation::AdjustEnergi {
                jid: "628222".into(),
                delta: -5,
                fallback: 99_999,
            }],
            4,
        )
        .unwrap();
        let en: Vec<IntRow> =
            diesel::sql_query("SELECT energi AS n FROM users WHERE user_key='628222'")
                .load(&mut c)
                .unwrap();
        assert_eq!(en[0].n, 99_994);
    }

    #[test]
    fn transfer_koin_is_atomic_and_rejects_insufficient_funds() {
        let mut c = conn();
        apply_mutations(
            &mut c,
            &[Mutation::AdjustKoin {
                jid: "628111".into(),
                delta: 100,
            }],
            1,
        )
        .unwrap();
        let r = apply_mutations(
            &mut c,
            &[Mutation::TransferKoin {
                from: "628111".into(),
                to: "628222".into(),
                amount: 500,
            }],
            2,
        );
        assert!(r.is_err());
        let k: Vec<IntRow> =
            diesel::sql_query("SELECT koin AS n FROM users WHERE user_key='628111'")
                .load(&mut c)
                .unwrap();
        assert_eq!(k[0].n, 100);
        apply_mutations(
            &mut c,
            &[Mutation::TransferKoin {
                from: "628111".into(),
                to: "628222".into(),
                amount: 40,
            }],
            3,
        )
        .unwrap();
        let k: Vec<IntRow> =
            diesel::sql_query("SELECT koin AS n FROM users WHERE user_key='628111'")
                .load(&mut c)
                .unwrap();
        assert_eq!(k[0].n, 60);
    }

    #[test]
    fn inventory_delta_never_goes_negative() {
        let mut c = conn();
        apply_mutations(
            &mut c,
            &[Mutation::InventoryDelta {
                jid: "628111".into(),
                item: "wood".into(),
                delta: 2,
            }],
            1,
        )
        .unwrap();
        assert!(
            apply_mutations(
                &mut c,
                &[Mutation::InventoryDelta {
                    jid: "628111".into(),
                    item: "wood".into(),
                    delta: -3
                }],
                2
            )
            .is_err()
        );
        let q: Vec<IntRow> = diesel::sql_query(
            "SELECT qty AS n FROM user_inventory WHERE user_key='628111' AND item='wood'",
        )
        .load(&mut c)
        .unwrap();
        assert_eq!(q[0].n, 2);
    }

    #[test]
    fn legacy_set_user_unknown_field_is_flattened_not_json() {
        let mut c = conn();
        apply_mutations(
            &mut c,
            &[Mutation::SetUser {
                jid: "628111".into(),
                data: serde_json::json!({"mystery": 42}),
            }],
            1,
        )
        .unwrap();
        let v: Vec<KeyRow> = diesel::sql_query("SELECT value_text AS \"key\" FROM legacy_values WHERE scope='user' AND owner_key='628111' AND path='mystery'").load(&mut c).unwrap();
        assert_eq!(v[0].key, "42");
        super::super::schema::assert_relational_schema(&mut c).unwrap();
    }

    #[test]
    fn rpg_garden_pet_expedition_mutations_write_rows() {
        let mut c = conn();
        apply_mutations(
            &mut c,
            &[
                Mutation::GardenPlant {
                    jid: "628111".into(),
                    crop: "carrot".into(),
                    planted_at: 10,
                },
                Mutation::SetPet {
                    jid: "628111".into(),
                    pet_type: "cat".into(),
                    name: "Miko".into(),
                    level: 1,
                    exp: 0,
                    hunger: 10,
                    attack: 5,
                    defense: 3,
                    luck: 5,
                },
                Mutation::StartExpedition {
                    jid: "628111".into(),
                    kind: "forest".into(),
                    started_at: 1,
                    duration: 2,
                },
            ],
            1,
        )
        .unwrap();
        let n: Vec<IntRow> = diesel::sql_query(
            "SELECT COUNT(*) AS n FROM user_garden_plots WHERE user_key='628111'",
        )
        .load(&mut c)
        .unwrap();
        assert_eq!(n[0].n, 1);
        let n: Vec<IntRow> =
            diesel::sql_query("SELECT COUNT(*) AS n FROM user_pets WHERE user_key='628111'")
                .load(&mut c)
                .unwrap();
        assert_eq!(n[0].n, 1);
        let n: Vec<IntRow> =
            diesel::sql_query("SELECT COUNT(*) AS n FROM user_expeditions WHERE user_key='628111'")
                .load(&mut c)
                .unwrap();
        assert_eq!(n[0].n, 1);
    }

    #[test]
    fn snapshot_backup_writes_sqlite_and_rejects_traversal() {
        let mut c = conn();
        let rel = format!("database/backups/oktz-test-{}.sqlite3", std::process::id());
        let path = std::path::PathBuf::from(&rel);
        let _ = std::fs::remove_file(&path);
        assert!(
            apply_mutations(
                &mut c,
                &[Mutation::SnapshotBackup {
                    path: "../x.db".into()
                }],
                1
            )
            .is_err()
        );
        apply_mutations(&mut c, &[Mutation::SnapshotBackup { path: rel }], 1).unwrap();
        assert!(path.exists());
        let _ = std::fs::remove_file(&path);
    }
}
