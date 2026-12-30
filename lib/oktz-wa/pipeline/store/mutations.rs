//! Executor transaksi untuk mutation typed (non-JSON).

use std::path::PathBuf;

use diesel::QueryableByName;
use diesel::RunQueryDsl;
use diesel::sql_types::{BigInt, Double, Nullable, Text};
use oktz_plugin_api::{Mutation, RpgStat, Scalar};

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

pub(super) fn begin(conn: &mut diesel::sqlite::SqliteConnection) -> Result<(), StoreWriteError> {
    match exec(conn, "BEGIN IMMEDIATE") {
        Ok(()) => Ok(()),
        Err(first) => {
            if exec(conn, "ROLLBACK").is_err() {
                return Err(first);
            }
            exec(conn, "BEGIN IMMEDIATE")
        }
    }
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

#[derive(QueryableByName)]
struct PkColRow {
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = BigInt)]
    pk: i64,
}

#[derive(QueryableByName)]
struct OutboxKeyRow {
    #[diesel(sql_type = Text)]
    key: String,
}

fn key_of(
    conn: &mut diesel::sqlite::SqliteConnection,
    jid: &str,
) -> Result<String, StoreWriteError> {
    let key = normalize_user_key(jid).ok_or_else(|| err(format!("jid tidak valid: {jid}")))?;
    super::merge::resolve_key(conn, &key).map_err(err)
}

fn clear_legacy_afk(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
) -> Result<(), StoreWriteError> {
    diesel::sql_query(
        "DELETE FROM legacy_values WHERE scope = 'user' AND owner_key = ?1 AND (path = 'afk' OR path LIKE 'afk/%')",
    )
    .bind::<Text, _>(key)
    .execute(conn)
    .map_err(err)?;
    Ok(())
}

pub(super) fn next_revision(
    conn: &mut diesel::sqlite::SqliteConnection,
) -> Result<i64, StoreWriteError> {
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

pub(super) fn row_key(cols: &[(&str, String)]) -> String {
    let mut parts = Vec::new();
    for (k, v) in cols {
        let esc = v.replace('%', "%25").replace('\u{1f}', "%1F");
        parts.push(format!("{k}={esc}"));
    }
    parts.join("\u{1f}")
}

pub(super) fn mark_row(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    keys: &[(&str, String)],
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    mark_row_key(conn, table, keys, keys, now_ms)
}

pub(super) fn mark_row_key(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    where_keys: &[(&str, String)],
    row_keys: &[(&str, String)],
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let rev = next_revision(conn)?;
    let mut sql =
        format!("UPDATE {table} SET updated_at = ?1, revision = ?2, deleted = 0, origin = 'local'");
    if !where_keys.is_empty() {
        sql.push_str(" WHERE ");
        let clauses: Vec<String> = where_keys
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
    let rk = row_key(row_keys);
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

#[derive(QueryableByName)]
struct ChannelKeyRow {
    #[diesel(sql_type = BigInt)]
    watch_id: i64,
    #[diesel(sql_type = Text)]
    channel_jid: String,
}

pub(super) fn mark_github_channel(
    conn: &mut diesel::sqlite::SqliteConnection,
    watch_id: i64,
    repo: &str,
    chat_jid: &str,
    channel_jid: &str,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    mark_row_key(
        conn,
        "github_watch_channels",
        &[
            ("watch_id", watch_id.to_string()),
            ("channel_jid", channel_jid.to_string()),
        ],
        &[
            ("watch_id", watch_id.to_string()),
            ("channel_jid", channel_jid.to_string()),
            ("repo", repo.to_string()),
            ("chat_jid", chat_jid.to_string()),
        ],
        now_ms,
    )
}

fn enqueue_table_tombstones(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let cols: Vec<PkColRow> = diesel::sql_query(format!(
        "PRAGMA table_info(\"{}\")",
        table.replace('"', "\"\"")
    ))
    .load(conn)
    .map_err(err)?;
    let pks: Vec<String> = cols
        .into_iter()
        .filter(|c| c.pk > 0)
        .map(|c| c.name)
        .collect();
    // Identitas sync = UNIQUE natural key bila ada (github_watches dll),
    // bukan id surrogate yang bisa beda antara lokal dan Turso.
    let identity = super::sync::unique_keys(conn, table)
        .map_err(err)?
        .into_iter()
        .next()
        .unwrap_or(pks);
    if identity.is_empty() {
        return Ok(());
    }
    let expr = |alias: &str, c: &str| {
        format!(
            "'{}=' || replace(replace(CAST({}.\"{}\" AS TEXT), '%', '%25'), char(31), '%1F')",
            c.replace('\'', "''"),
            alias,
            c.replace('"', "\"\"")
        )
    };
    let mut row_key_expr = identity
        .iter()
        .map(|c| expr("t", c))
        .collect::<Vec<_>>()
        .join(" || char(31) || ");
    // Ekstra natural key FK (repo/chat_jid untuk channel) supaya tombstone
    // tetap bisa diterjemahkan sesudah baris referensi ikut terhapus.
    let mut joins = String::new();
    for (i, fk) in super::sync::fk_refs(conn, table)
        .map_err(err)?
        .iter()
        .enumerate()
    {
        let alias = format!("r{i}");
        joins.push_str(&format!(
            " LEFT JOIN \"{}\" {alias} ON t.\"{}\" = {alias}.\"{}\"",
            fk.ref_table.replace('"', "\"\""),
            fk.col.replace('"', "\"\""),
            fk.ref_pk.replace('"', "\"\"")
        ));
        let extra = fk
            .ref_unique
            .iter()
            .map(|c| expr(&alias, c))
            .collect::<Vec<_>>()
            .join(" || char(31) || ");
        row_key_expr = format!(
            "{row_key_expr} || CASE WHEN {alias}.\"{}\" IS NULL THEN '' ELSE char(31) || {extra} END",
            fk.ref_pk.replace('"', "\"\"")
        );
    }
    let sql = format!(
        "SELECT {} AS \"key\" FROM \"{}\" t{}",
        row_key_expr,
        table.replace('"', "\"\""),
        joins
    );
    let rows: Vec<OutboxKeyRow> = diesel::sql_query(sql).load(conn).map_err(err)?;
    for row in rows {
        let rev = next_revision(conn)?;
        diesel::sql_query(
            "INSERT INTO sync_outbox (table_name, row_key, op, revision, attempt, created_at)
             VALUES (?1, ?2, 'delete', ?3, 0, ?4)
             ON CONFLICT(table_name, row_key) DO UPDATE SET op = 'delete',
                 revision = excluded.revision, attempt = 0, created_at = excluded.created_at",
        )
        .bind::<Text, _>(table)
        .bind::<Text, _>(&row.key)
        .bind::<BigInt, _>(rev)
        .bind::<BigInt, _>(now_ms)
        .execute(conn)
        .map_err(err)?;
        diesel::sql_query(
            "INSERT INTO sync_tombstones (table_name, row_key, revision, deleted_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(table_name, row_key) DO UPDATE SET
                 revision = excluded.revision, deleted_at = excluded.deleted_at",
        )
        .bind::<Text, _>(table)
        .bind::<Text, _>(&row.key)
        .bind::<BigInt, _>(rev)
        .bind::<BigInt, _>(now_ms)
        .execute(conn)
        .map_err(err)?;
    }
    Ok(())
}

fn enqueue_tables_matching(
    conn: &mut diesel::sqlite::SqliteConnection,
    include: impl Fn(&str) -> bool,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    for (table, _) in super::schema::SYNCED_TABLES {
        if include(table) {
            enqueue_table_tombstones(conn, table, now_ms)?;
        }
    }
    Ok(())
}

fn enqueue_named_tables(
    conn: &mut diesel::sqlite::SqliteConnection,
    tables: &[&str],
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    for table in tables {
        enqueue_table_tombstones(conn, table, now_ms)?;
    }
    Ok(())
}

pub(super) fn ensure_user(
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

fn last_insert_id(conn: &mut diesel::sqlite::SqliteConnection) -> Result<i64, StoreWriteError> {
    let rows: Vec<IntRow> = diesel::sql_query("SELECT last_insert_rowid() AS n")
        .load(conn)
        .map_err(err)?;
    Ok(rows.first().map(|r| r.n).unwrap_or(0))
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
    let key = key_of(conn, jid)?;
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
    let key = key_of(conn, jid)?;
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
             VALUES (?1,?2,?2,?3,?3,?4,?4,10,5,5,0,3,?5,0,0,'local')
             ON CONFLICT(user_key) DO UPDATE SET stamina=excluded.stamina, max_stamina=excluded.max_stamina,
               health=excluded.health, max_health=excluded.max_health, mana=excluded.mana, max_mana=excluded.max_mana",
        )
        .bind::<Text, _>(&key)
        .bind::<BigInt, _>(max_stamina)
        .bind::<BigInt, _>(max_health)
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
    let key = key_of(conn, jid)?;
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
    let key = key_of(conn, jid)?;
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
    let key = key_of(conn, jid)?;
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
    let from_key = key_of(conn, from)?;
    let to_key = key_of(conn, to)?;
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
    let from_key = key_of(conn, from)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_rpg (user_key, spouse_key, married_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET spouse_key=excluded.spouse_key, married_at=excluded.married_at")
                .bind::<Text, _>(&key).bind::<Nullable<Text>, _>(spouse.clone()).bind::<Nullable<BigInt>, _>(if spouse.is_some() { Some(*now) } else { None }).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_rpg", &[("user_key", key)], now_ms)
        }
        Mutation::SetGuildId { jid, guild_id } => {
            let key = key_of(conn, jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_rpg (user_key, guild_id, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET guild_id=excluded.guild_id")
                .bind::<Text, _>(&key).bind::<Nullable<Text>, _>(guild_id.clone()).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_rpg", &[("user_key", key)], now_ms)
        }
        Mutation::SetLastHourly { jid, at } => {
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_pets (user_key, pet_type, name, level, exp, hunger, attack, defense, luck, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET pet_type=excluded.pet_type, name=excluded.name, level=excluded.level, exp=excluded.exp, hunger=excluded.hunger, attack=excluded.attack, defense=excluded.defense, luck=excluded.luck")
                .bind::<Text, _>(&key).bind::<Text, _>(pet_type).bind::<Text, _>(name).bind::<BigInt, _>(*level).bind::<BigInt, _>(*exp).bind::<BigInt, _>(*hunger).bind::<BigInt, _>(*attack).bind::<BigInt, _>(*defense).bind::<BigInt, _>(*luck).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_pets", &[("user_key", key)], now_ms)
        }
        Mutation::ClearPet { jid } => {
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_pet_storage (user_key, pet_type, name, level, exp, hunger, attack, defense, luck, birth_date, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,0,0,'local')")
                .bind::<Text, _>(&key).bind::<Text, _>(pet_type).bind::<Text, _>(name).bind::<BigInt, _>(*level).bind::<BigInt, _>(*exp).bind::<BigInt, _>(*hunger).bind::<Nullable<BigInt>, _>(*attack).bind::<Nullable<BigInt>, _>(*defense).bind::<Nullable<BigInt>, _>(*luck).bind::<BigInt, _>(*birth_date).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            let id = last_insert_id(conn)?;
            mark_row(conn, "user_pet_storage", &[("id", id.to_string())], now_ms)
        }
        Mutation::RemovePetStorage { jid, id } => {
            let key = key_of(conn, jid)?;
            diesel::sql_query("DELETE FROM user_pet_storage WHERE user_key = ?1 AND id = ?2")
                .bind::<Text, _>(&key)
                .bind::<BigInt, _>(*id)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "user_pet_storage", &[("id", id.to_string())], now_ms)
        }
        Mutation::StartExpedition {
            jid,
            kind,
            started_at,
            duration,
        } => {
            let key = key_of(conn, jid)?;
            ensure_user(conn, &key, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_expeditions (user_key, kind, started_at, duration, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,0,0,'local')")
                .bind::<Text, _>(&key).bind::<Text, _>(kind).bind::<BigInt, _>(*started_at).bind::<BigInt, _>(*duration).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            let id = last_insert_id(conn)?;
            mark_row(conn, "user_expeditions", &[("id", id.to_string())], now_ms)
        }
        Mutation::ClaimExpedition { jid, id } => {
            let key = key_of(conn, jid)?;
            diesel::sql_query("DELETE FROM user_expeditions WHERE user_key = ?1 AND id = ?2")
                .bind::<Text, _>(&key)
                .bind::<BigInt, _>(*id)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "user_expeditions", &[("id", id.to_string())], now_ms)
        }
        Mutation::SetEnchant { jid, item, level } => {
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, jid)?;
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
            let key = key_of(conn, user_key)?;
            diesel::sql_query("INSERT INTO owner_users (user_key, display_name, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET display_name=excluded.display_name")
                .bind::<Text, _>(&key).bind::<Nullable<Text>, _>(display_name.clone()).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "owner_users", &[("user_key", key)], now_ms)
        }
        Mutation::SetPremiumStatus {
            user_key,
            expired_at,
        } => {
            let key = key_of(conn, user_key)?;
            diesel::sql_query("INSERT INTO premium_users (user_key, expired_at, added_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET expired_at=excluded.expired_at")
                .bind::<Text, _>(&key).bind::<Nullable<BigInt>, _>(*expired_at).bind::<BigInt, _>(now_ms).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "premium_users", &[("user_key", key)], now_ms)
        }
        Mutation::SetPartnerStatus {
            user_key,
            expired_at,
        } => {
            let key = key_of(conn, user_key)?;
            diesel::sql_query("INSERT INTO partner_users (user_key, expired_at, added_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET expired_at=excluded.expired_at")
                .bind::<Text, _>(&key).bind::<Nullable<BigInt>, _>(*expired_at).bind::<BigInt, _>(now_ms).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "partner_users", &[("user_key", key)], now_ms)
        }
        Mutation::SetBannedUser {
            user_key,
            reason,
            banned_at,
        } => {
            let key = key_of(conn, user_key)?;
            diesel::sql_query("INSERT INTO banned_users (user_key, reason, banned_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET reason=excluded.reason, banned_at=excluded.banned_at")
                .bind::<Text, _>(&key).bind::<Nullable<Text>, _>(reason.clone()).bind::<BigInt, _>(*banned_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "banned_users", &[("user_key", key)], now_ms)
        }
        Mutation::DeleteBannedUser { user_key } => {
            let key = key_of(conn, user_key)?;
            diesel::sql_query("DELETE FROM banned_users WHERE user_key = ?1")
                .bind::<Text, _>(&key)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "banned_users", &[("user_key", key)], now_ms)
        }
        Mutation::UpsertLidCache { lid, pn } => {
            diesel::sql_query("INSERT INTO lid_cache (lid, pn, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(lid) DO UPDATE SET pn=excluded.pn")
                .bind::<Text, _>(lid).bind::<Text, _>(pn).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "lid_cache", &[("lid", lid.clone())], now_ms)?;
            super::merge::merge_lid_alias(conn, lid, pn, now_ms)?;
            Ok(())
        }
        Mutation::SetGroupField { jid, field, value } => {
            let col = field.as_str();
            let core = [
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
            .contains(&col);
            if core {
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
            if core {
                mark_row(conn, "groups", &[("chat_jid", jid.clone())], now_ms)
            } else {
                mark_row(
                    conn,
                    "group_settings",
                    &[("chat_jid", jid.clone()), ("key", field.clone())],
                    now_ms,
                )
            }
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
            enqueue_tables_matching(conn, |t| t == "users" || t.starts_with("user_"), now_ms)?;
            diesel::sql_query("DELETE FROM users")
                .execute(conn)
                .map_err(err)?;
            Ok(())
        }
        Mutation::ClearGroups => {
            enqueue_tables_matching(conn, |t| t == "groups" || t.starts_with("group_"), now_ms)?;
            diesel::sql_query("DELETE FROM groups")
                .execute(conn)
                .map_err(err)?;
            Ok(())
        }
        Mutation::ClearGuilds => {
            enqueue_named_tables(conn, &["guild_members", "guilds"], now_ms)?;
            diesel::sql_query("DELETE FROM guilds")
                .execute(conn)
                .map_err(err)?;
            Ok(())
        }
        Mutation::ClearClans => {
            enqueue_named_tables(conn, &["clan_members", "clans"], now_ms)?;
            diesel::sql_query("DELETE FROM clans")
                .execute(conn)
                .map_err(err)?;
            Ok(())
        }
        Mutation::ClearAllBotData => {
            enqueue_tables_matching(
                conn,
                |t| {
                    t == "users"
                        || t.starts_with("user_")
                        || t == "groups"
                        || t.starts_with("group_")
                },
                now_ms,
            )?;
            enqueue_named_tables(
                conn,
                &[
                    "guild_members",
                    "guilds",
                    "clan_members",
                    "clans",
                    "premium_users",
                    "partner_users",
                    "owner_users",
                    "banned_users",
                    "sewa_groups",
                    "jadibot_sessions",
                ],
                now_ms,
            )?;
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
            let key = key_of(conn, jid)?;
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
        Mutation::DeleteUser { key } => {
            diesel::sql_query("DELETE FROM users WHERE user_key = ?1")
                .bind::<Text, _>(key)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "users", &[("user_key", key.clone())], now_ms)
        }
        Mutation::DeleteGroup { key } => {
            diesel::sql_query("DELETE FROM groups WHERE chat_jid = ?1")
                .bind::<Text, _>(key)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "groups", &[("chat_jid", key.clone())], now_ms)
        }
        Mutation::AddRpg { jid, key, amount } => {
            let k = key_of(conn, jid)?;
            ensure_user(conn, &k, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_rpg_misc (user_key, \"key\", kind, value_text, updated_at, revision, deleted, origin) VALUES (?1,?2,'int',?3,?4,0,0,'local') ON CONFLICT(user_key, \"key\") DO UPDATE SET value_text=CAST(COALESCE(CAST(user_rpg_misc.value_text AS INTEGER),0) + ?3 AS TEXT)")
                .bind::<Text, _>(&k).bind::<Text, _>(key).bind::<Text, _>(amount.to_string()).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "user_rpg_misc",
                &[("user_key", k), ("key", key.clone())],
                now_ms,
            )
        }
        Mutation::AddGroupWarning {
            jid,
            user_key,
            reason,
            created_by,
            created_at,
        } => {
            diesel::sql_query("INSERT INTO group_warnings (chat_jid, user_key, reason, created_by, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,0,0,'local')")
                .bind::<Text, _>(jid).bind::<Text, _>(user_key).bind::<Text, _>(reason)
                .bind::<Nullable<Text>, _>(created_by.clone()).bind::<BigInt, _>(*created_at).bind::<BigInt, _>(now_ms)
                .execute(conn).map_err(err)?;
            let id = last_insert_id(conn)?;
            mark_row(conn, "group_warnings", &[("id", id.to_string())], now_ms)
        }
        Mutation::ClearGroupWarnings { jid } => {
            let ids: Vec<IntRow> =
                diesel::sql_query("SELECT id AS n FROM group_warnings WHERE chat_jid = ?1")
                    .bind::<Text, _>(jid)
                    .load(conn)
                    .map_err(err)?;
            diesel::sql_query("DELETE FROM group_warnings WHERE chat_jid = ?1")
                .bind::<Text, _>(jid)
                .execute(conn)
                .map_err(err)?;
            for row in ids {
                mark_row(conn, "group_warnings", &[("id", row.n.to_string())], now_ms)?;
            }
            Ok(())
        }
        Mutation::SetGroupStat {
            jid,
            user_key,
            messages,
        } => {
            diesel::sql_query("INSERT INTO group_chat_stats (chat_jid, user_key, messages, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(chat_jid, user_key) DO UPDATE SET messages=excluded.messages")
                .bind::<Text, _>(jid).bind::<Text, _>(user_key).bind::<BigInt, _>(*messages).bind::<BigInt, _>(now_ms)
                .execute(conn).map_err(err)?;
            mark_row(
                conn,
                "group_chat_stats",
                &[("chat_jid", jid.clone()), ("user_key", user_key.clone())],
                now_ms,
            )
        }
        Mutation::MuteGroupMember { jid, user_key } => {
            diesel::sql_query("INSERT OR IGNORE INTO group_muted_members (chat_jid, user_key, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local')")
                .bind::<Text, _>(jid).bind::<Text, _>(user_key).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "group_muted_members",
                &[("chat_jid", jid.clone()), ("user_key", user_key.clone())],
                now_ms,
            )
        }
        Mutation::UnmuteGroupMember { jid, user_key } => {
            diesel::sql_query(
                "DELETE FROM group_muted_members WHERE chat_jid = ?1 AND user_key = ?2",
            )
            .bind::<Text, _>(jid)
            .bind::<Text, _>(user_key)
            .execute(conn)
            .map_err(err)?;
            mark_row(
                conn,
                "group_muted_members",
                &[("chat_jid", jid.clone()), ("user_key", user_key.clone())],
                now_ms,
            )
        }
        Mutation::AddGroupAntilinkRule { jid, pattern } => {
            diesel::sql_query("INSERT OR IGNORE INTO group_antilink_rules (chat_jid, pattern, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local')")
                .bind::<Text, _>(jid).bind::<Text, _>(pattern).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "group_antilink_rules",
                &[("chat_jid", jid.clone()), ("pattern", pattern.clone())],
                now_ms,
            )
        }
        Mutation::DeleteGroupAntilinkRule { jid, pattern } => {
            diesel::sql_query(
                "DELETE FROM group_antilink_rules WHERE chat_jid = ?1 AND pattern = ?2",
            )
            .bind::<Text, _>(jid)
            .bind::<Text, _>(pattern)
            .execute(conn)
            .map_err(err)?;
            mark_row(
                conn,
                "group_antilink_rules",
                &[("chat_jid", jid.clone()), ("pattern", pattern.clone())],
                now_ms,
            )
        }
        Mutation::AddGroupToxicWord { jid, word } => {
            diesel::sql_query("INSERT OR IGNORE INTO group_toxic_words (chat_jid, word, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local')")
                .bind::<Text, _>(jid).bind::<Text, _>(word).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "group_toxic_words",
                &[("chat_jid", jid.clone()), ("word", word.clone())],
                now_ms,
            )
        }
        Mutation::DeleteGroupToxicWord { jid, word } => {
            diesel::sql_query("DELETE FROM group_toxic_words WHERE chat_jid = ?1 AND word = ?2")
                .bind::<Text, _>(jid)
                .bind::<Text, _>(word)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "group_toxic_words",
                &[("chat_jid", jid.clone()), ("word", word.clone())],
                now_ms,
            )
        }
        Mutation::SetSewa { enabled } => {
            diesel::sql_query("INSERT INTO sewa_global (id, enabled, updated_at, revision, deleted, origin) VALUES (1,?1,?2,0,0,'local') ON CONFLICT(id) DO UPDATE SET enabled=excluded.enabled")
                .bind::<BigInt, _>(i64::from(*enabled)).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "sewa_global", &[("id", "1".to_string())], now_ms)
        }
        Mutation::SetBotModeGroups {
            scope,
            bot_key,
            groups,
        } => {
            let old: Vec<KeyRow> = diesel::sql_query(
                "SELECT group_jid AS \"key\" FROM bot_mode_groups WHERE scope = ?1 AND bot_key = ?2",
            )
            .bind::<Text, _>(scope)
            .bind::<Text, _>(bot_key)
            .load(conn)
            .map_err(err)?;
            diesel::sql_query("DELETE FROM bot_mode_groups WHERE scope = ?1 AND bot_key = ?2")
                .bind::<Text, _>(scope)
                .bind::<Text, _>(bot_key)
                .execute(conn)
                .map_err(err)?;
            for g in groups {
                diesel::sql_query("INSERT OR IGNORE INTO bot_mode_groups (scope, bot_key, group_jid, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local')")
                    .bind::<Text, _>(scope).bind::<Text, _>(bot_key).bind::<Text, _>(g).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            }
            let mut seen = Vec::new();
            for g in old.into_iter().map(|r| r.key).chain(groups.iter().cloned()) {
                if seen.contains(&g) {
                    continue;
                }
                seen.push(g.clone());
                mark_row(
                    conn,
                    "bot_mode_groups",
                    &[
                        ("scope", scope.clone()),
                        ("bot_key", bot_key.clone()),
                        ("group_jid", g),
                    ],
                    now_ms,
                )?;
            }
            Ok(())
        }
        Mutation::GuildCreate {
            id,
            name,
            leader_key,
            created_at,
        } => {
            diesel::sql_query("INSERT INTO guilds (id, name, leader_key, treasury, level, exp, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,1,0,?4,?5,0,0,'local') ON CONFLICT(id) DO UPDATE SET name=excluded.name, leader_key=excluded.leader_key")
                .bind::<Text, _>(id).bind::<Text, _>(name).bind::<Text, _>(leader_key).bind::<BigInt, _>(*created_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "guilds", &[("id", id.clone())], now_ms)
        }
        Mutation::GuildJoin {
            guild_id,
            user_key,
            joined_at,
        } => {
            diesel::sql_query("INSERT OR IGNORE INTO guild_members (guild_id, user_key, joined_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local')")
                .bind::<Text, _>(guild_id).bind::<Text, _>(user_key).bind::<BigInt, _>(*joined_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "guild_members",
                &[
                    ("guild_id", guild_id.clone()),
                    ("user_key", user_key.clone()),
                ],
                now_ms,
            )
        }
        Mutation::GuildLeave { guild_id, user_key } => {
            diesel::sql_query("DELETE FROM guild_members WHERE guild_id = ?1 AND user_key = ?2")
                .bind::<Text, _>(guild_id)
                .bind::<Text, _>(user_key)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "guild_members",
                &[
                    ("guild_id", guild_id.clone()),
                    ("user_key", user_key.clone()),
                ],
                now_ms,
            )
        }
        Mutation::GuildDeposit { guild_id, amount } => {
            diesel::sql_query("UPDATE guilds SET treasury = treasury + ?1 WHERE id = ?2")
                .bind::<BigInt, _>(*amount)
                .bind::<Text, _>(guild_id)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "guilds", &[("id", guild_id.clone())], now_ms)
        }
        Mutation::GuildDelete { guild_id } => {
            diesel::sql_query("DELETE FROM guilds WHERE id = ?1")
                .bind::<Text, _>(guild_id)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "guilds", &[("id", guild_id.clone())], now_ms)
        }
        Mutation::ClanCreate {
            id,
            name,
            leader_key,
            emblem,
            created_at,
        } => {
            diesel::sql_query("INSERT INTO clans (id, name, leader_key, emblem, level, exp, wins, losses, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,1,0,0,0,?5,?6,0,0,'local') ON CONFLICT(id) DO UPDATE SET name=excluded.name, emblem=excluded.emblem, leader_key=excluded.leader_key")
                .bind::<Text, _>(id).bind::<Text, _>(name).bind::<Text, _>(leader_key).bind::<Text, _>(emblem).bind::<BigInt, _>(*created_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "clans", &[("id", id.clone())], now_ms)
        }
        Mutation::ClanJoin {
            clan_id,
            user_key,
            joined_at,
        } => {
            diesel::sql_query("INSERT OR IGNORE INTO clan_members (clan_id, user_key, joined_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local')")
                .bind::<Text, _>(clan_id).bind::<Text, _>(user_key).bind::<BigInt, _>(*joined_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "clan_members",
                &[("clan_id", clan_id.clone()), ("user_key", user_key.clone())],
                now_ms,
            )
        }
        Mutation::ClanLeave { clan_id, user_key } => {
            diesel::sql_query("DELETE FROM clan_members WHERE clan_id = ?1 AND user_key = ?2")
                .bind::<Text, _>(clan_id)
                .bind::<Text, _>(user_key)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "clan_members",
                &[("clan_id", clan_id.clone()), ("user_key", user_key.clone())],
                now_ms,
            )
        }
        Mutation::ClanWarResult {
            winner_id,
            loser_id,
            winner_exp,
            loser_exp,
        } => {
            diesel::sql_query("UPDATE clans SET wins=wins+1, exp=exp+?1 WHERE id=?2")
                .bind::<BigInt, _>(*winner_exp)
                .bind::<Text, _>(winner_id)
                .execute(conn)
                .map_err(err)?;
            diesel::sql_query("UPDATE clans SET losses=losses+1, exp=exp+?1 WHERE id=?2")
                .bind::<BigInt, _>(*loser_exp)
                .bind::<Text, _>(loser_id)
                .execute(conn)
                .map_err(err)?;
            mark_row(conn, "clans", &[("id", winner_id.clone())], now_ms)?;
            mark_row(conn, "clans", &[("id", loser_id.clone())], now_ms)
        }
        Mutation::SetUserAfk { jid, reason, since } => {
            let k = key_of(conn, jid)?;
            ensure_user(conn, &k, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_afk (user_key, reason, since, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET reason=excluded.reason, since=excluded.since")
                .bind::<Text, _>(&k).bind::<Text, _>(reason).bind::<BigInt, _>(*since).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            clear_legacy_afk(conn, &k)?;
            mark_row(conn, "user_afk", &[("user_key", k)], now_ms)
        }
        Mutation::ClearUserAfk { jid } => {
            let k = key_of(conn, jid)?;
            diesel::sql_query("DELETE FROM user_afk WHERE user_key = ?1")
                .bind::<Text, _>(&k)
                .execute(conn)
                .map_err(err)?;
            clear_legacy_afk(conn, &k)?;
            mark_row(conn, "user_afk", &[("user_key", k)], now_ms)
        }
        Mutation::SetUserSocial {
            jid,
            fun_partner_key,
            fun_tembak_target,
            fun_tembak_count,
            fun_ditolak_count,
            shooter,
            last_streamer,
        } => {
            let k = key_of(conn, jid)?;
            ensure_user(conn, &k, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_social (user_key, fun_partner_key, fun_tembak_target, fun_tembak_count, fun_ditolak_count, shooter, last_streamer, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET fun_partner_key=excluded.fun_partner_key, fun_tembak_target=excluded.fun_tembak_target, fun_tembak_count=excluded.fun_tembak_count, fun_ditolak_count=excluded.fun_ditolak_count, shooter=excluded.shooter, last_streamer=excluded.last_streamer")
                .bind::<Text, _>(&k).bind::<Nullable<Text>, _>(fun_partner_key.clone()).bind::<Nullable<Text>, _>(fun_tembak_target.clone())
                .bind::<BigInt, _>(*fun_tembak_count).bind::<BigInt, _>(*fun_ditolak_count).bind::<BigInt, _>(i64::from(*shooter)).bind::<Nullable<BigInt>, _>(*last_streamer)
                .bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "user_social", &[("user_key", k)], now_ms)
        }
        Mutation::SetUserStat {
            jid,
            stat_key,
            value,
        } => {
            let k = key_of(conn, jid)?;
            ensure_user(conn, &k, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_stats (user_key, stat_key, value, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key, stat_key) DO UPDATE SET value=excluded.value")
                .bind::<Text, _>(&k).bind::<Text, _>(stat_key).bind::<BigInt, _>(*value).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "user_stats",
                &[("user_key", k), ("stat_key", stat_key.clone())],
                now_ms,
            )
        }
        Mutation::SetUserQuest {
            jid,
            quest_id,
            progress,
            claimed,
        } => {
            let k = key_of(conn, jid)?;
            ensure_user(conn, &k, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_quests (user_key, quest_id, progress, claimed, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,0,0,'local') ON CONFLICT(user_key, quest_id) DO UPDATE SET progress=excluded.progress, claimed=excluded.claimed")
                .bind::<Text, _>(&k).bind::<Text, _>(quest_id).bind::<BigInt, _>(*progress).bind::<BigInt, _>(i64::from(*claimed)).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "user_quests",
                &[("user_key", k), ("quest_id", quest_id.clone())],
                now_ms,
            )
        }
        Mutation::SetUserRpgMisc {
            jid,
            key,
            kind,
            value_text,
        } => {
            let k = key_of(conn, jid)?;
            ensure_user(conn, &k, now_ms, 99_999)?;
            diesel::sql_query("INSERT INTO user_rpg_misc (user_key, \"key\", kind, value_text, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,0,0,'local') ON CONFLICT(user_key, \"key\") DO UPDATE SET kind=excluded.kind, value_text=excluded.value_text")
                .bind::<Text, _>(&k).bind::<Text, _>(key).bind::<Text, _>(kind).bind::<Nullable<Text>, _>(value_text.clone()).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "user_rpg_misc",
                &[("user_key", k), ("key", key.clone())],
                now_ms,
            )
        }
        Mutation::SetOnlyThisGroup {
            chat_jid,
            name,
            link,
            active,
        } => {
            diesel::sql_query("INSERT INTO only_this_groups (chat_jid, name, link, active, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,0,0,'local') ON CONFLICT(chat_jid) DO UPDATE SET name=excluded.name, link=excluded.link, active=excluded.active")
                .bind::<Text, _>(chat_jid).bind::<Nullable<Text>, _>(name.clone()).bind::<Nullable<Text>, _>(link.clone())
                .bind::<BigInt, _>(i64::from(*active)).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "only_this_groups",
                &[("chat_jid", chat_jid.clone())],
                now_ms,
            )
        }
        Mutation::ClearOnlyThisGroup { chat_jid } => {
            diesel::sql_query("DELETE FROM only_this_groups WHERE chat_jid = ?1")
                .bind::<Text, _>(chat_jid)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "only_this_groups",
                &[("chat_jid", chat_jid.clone())],
                now_ms,
            )
        }
        Mutation::SetBotMode { bot_key, mode } => {
            diesel::sql_query("INSERT INTO bot_modes (bot_key, mode, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(bot_key) DO UPDATE SET mode=excluded.mode")
                .bind::<Text, _>(bot_key).bind::<Text, _>(mode).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "bot_modes", &[("bot_key", bot_key.clone())], now_ms)
        }
        Mutation::SetEnergyCap { plugin, cost } => {
            diesel::sql_query("INSERT INTO energy_caps (plugin, cost, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(plugin) DO UPDATE SET cost=excluded.cost")
                .bind::<Text, _>(plugin).bind::<BigInt, _>(*cost).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "energy_caps", &[("plugin", plugin.clone())], now_ms)
        }
        Mutation::SetPremiumCap { plugin, value } => {
            diesel::sql_query("INSERT INTO premium_caps (plugin, value, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(plugin) DO UPDATE SET value=excluded.value")
                .bind::<Text, _>(plugin).bind::<BigInt, _>(*value).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "premium_caps", &[("plugin", plugin.clone())], now_ms)
        }
        Mutation::SetFreeCap { plugin, value } => {
            diesel::sql_query("INSERT INTO free_caps (plugin, value, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(plugin) DO UPDATE SET value=excluded.value")
                .bind::<Text, _>(plugin).bind::<BigInt, _>(*value).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "free_caps", &[("plugin", plugin.clone())], now_ms)
        }
        Mutation::SetJadibotSession {
            owner_key,
            number_key,
            session_scope,
            status,
            created_at,
        } => {
            diesel::sql_query("INSERT INTO jadibot_sessions (owner_key, number_key, session_scope, status, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,0,0,'local') ON CONFLICT(owner_key, number_key) DO UPDATE SET session_scope=excluded.session_scope, status=excluded.status")
                .bind::<Text, _>(owner_key).bind::<Text, _>(number_key).bind::<Text, _>(session_scope).bind::<Text, _>(status)
                .bind::<BigInt, _>(*created_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "jadibot_sessions",
                &[
                    ("owner_key", owner_key.clone()),
                    ("number_key", number_key.clone()),
                ],
                now_ms,
            )
        }
        Mutation::DeleteJadibotSession {
            owner_key,
            number_key,
        } => {
            diesel::sql_query(
                "DELETE FROM jadibot_sessions WHERE owner_key = ?1 AND number_key = ?2",
            )
            .bind::<Text, _>(owner_key)
            .bind::<Text, _>(number_key)
            .execute(conn)
            .map_err(err)?;
            mark_row(
                conn,
                "jadibot_sessions",
                &[
                    ("owner_key", owner_key.clone()),
                    ("number_key", number_key.clone()),
                ],
                now_ms,
            )
        }
        Mutation::SetJadibotLimit {
            owner_key,
            max_sessions,
        } => {
            diesel::sql_query("INSERT INTO jadibot_limits (owner_key, max_sessions, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(owner_key) DO UPDATE SET max_sessions=excluded.max_sessions")
                .bind::<Text, _>(owner_key).bind::<BigInt, _>(*max_sessions).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "jadibot_limits",
                &[("owner_key", owner_key.clone())],
                now_ms,
            )
        }
        Mutation::SetGithubGroup { chat_jid, enabled } => {
            diesel::sql_query("INSERT INTO github_groups (chat_jid, enabled, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(chat_jid) DO UPDATE SET enabled=excluded.enabled")
                .bind::<Text, _>(chat_jid).bind::<BigInt, _>(i64::from(*enabled)).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "github_groups",
                &[("chat_jid", chat_jid.clone())],
                now_ms,
            )
        }
        Mutation::UpsertGithubWatch {
            repo,
            chat_jid,
            interval_ms,
        } => {
            diesel::sql_query("INSERT INTO github_watches (repo, chat_jid, interval_ms, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(repo, chat_jid) DO UPDATE SET interval_ms=excluded.interval_ms")
                .bind::<Text, _>(repo).bind::<Text, _>(chat_jid).bind::<BigInt, _>(*interval_ms).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "github_watches",
                &[("repo", repo.clone()), ("chat_jid", chat_jid.clone())],
                now_ms,
            )
        }
        Mutation::DeleteGithubWatch { repo, chat_jid } => {
            let channels: Vec<ChannelKeyRow> = diesel::sql_query(
                "SELECT c.watch_id, c.channel_jid FROM github_watch_channels c \
                 JOIN github_watches w ON w.id = c.watch_id \
                 WHERE w.repo = ?1 AND w.chat_jid = ?2",
            )
            .bind::<Text, _>(repo)
            .bind::<Text, _>(chat_jid)
            .load(conn)
            .map_err(err)?;
            diesel::sql_query("DELETE FROM github_watches WHERE repo = ?1 AND chat_jid = ?2")
                .bind::<Text, _>(repo)
                .bind::<Text, _>(chat_jid)
                .execute(conn)
                .map_err(err)?;
            for c in channels {
                mark_github_channel(conn, c.watch_id, repo, chat_jid, &c.channel_jid, now_ms)?;
            }
            mark_row(
                conn,
                "github_watches",
                &[("repo", repo.clone()), ("chat_jid", chat_jid.clone())],
                now_ms,
            )
        }
        Mutation::AddGithubChannel {
            repo,
            chat_jid,
            channel_jid,
        } => {
            diesel::sql_query("INSERT OR IGNORE INTO github_watch_channels (watch_id, channel_jid, updated_at, revision, deleted, origin) SELECT id, ?3, ?4, 0, 0, 'local' FROM github_watches WHERE repo = ?1 AND chat_jid = ?2")
                .bind::<Text, _>(repo).bind::<Text, _>(chat_jid).bind::<Text, _>(channel_jid).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            let rows: Vec<IntRow> = diesel::sql_query(
                "SELECT c.watch_id AS n FROM github_watch_channels c JOIN github_watches w ON w.id = c.watch_id WHERE w.repo = ?1 AND w.chat_jid = ?2 AND c.channel_jid = ?3",
            )
            .bind::<Text, _>(repo)
            .bind::<Text, _>(chat_jid)
            .bind::<Text, _>(channel_jid)
            .load(conn)
            .map_err(err)?;
            if let Some(row) = rows.first() {
                mark_row(
                    conn,
                    "github_watches",
                    &[("repo", repo.clone()), ("chat_jid", chat_jid.clone())],
                    now_ms,
                )?;
                mark_github_channel(conn, row.n, repo, chat_jid, channel_jid, now_ms)?;
            }
            Ok(())
        }
        Mutation::DeleteGithubChannel {
            repo,
            chat_jid,
            channel_jid,
        } => {
            let rows: Vec<IntRow> = diesel::sql_query(
                "SELECT c.watch_id AS n FROM github_watch_channels c JOIN github_watches w ON w.id = c.watch_id WHERE w.repo = ?1 AND w.chat_jid = ?2 AND c.channel_jid = ?3",
            )
            .bind::<Text, _>(repo)
            .bind::<Text, _>(chat_jid)
            .bind::<Text, _>(channel_jid)
            .load(conn)
            .map_err(err)?;
            diesel::sql_query("DELETE FROM github_watch_channels WHERE channel_jid = ?3 AND watch_id IN (SELECT id FROM github_watches WHERE repo = ?1 AND chat_jid = ?2)")
                .bind::<Text, _>(repo).bind::<Text, _>(chat_jid).bind::<Text, _>(channel_jid).execute(conn).map_err(err)?;
            for row in rows {
                mark_row(
                    conn,
                    "github_watches",
                    &[("repo", repo.clone()), ("chat_jid", chat_jid.clone())],
                    now_ms,
                )?;
                mark_github_channel(conn, row.n, repo, chat_jid, channel_jid, now_ms)?;
            }
            Ok(())
        }
        Mutation::SetGithubRepoState {
            repo,
            last_event_id,
            last_checked_at,
            etag,
        } => {
            diesel::sql_query("INSERT INTO github_repo_state (repo, last_event_id, last_checked_at, etag, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,0,0,'local') ON CONFLICT(repo) DO UPDATE SET last_event_id=excluded.last_event_id, last_checked_at=excluded.last_checked_at, etag=excluded.etag")
                .bind::<Text, _>(repo).bind::<Nullable<Text>, _>(last_event_id.clone()).bind::<Nullable<BigInt>, _>(*last_checked_at).bind::<Nullable<Text>, _>(etag.clone()).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "github_repo_state", &[("repo", repo.clone())], now_ms)
        }
        Mutation::UpsertStoreProduct {
            product_id,
            name,
            price,
            original_price,
            description,
            product_type,
            detail,
            image,
            video,
            stock,
            active,
        } => {
            diesel::sql_query("INSERT INTO store_products (product_id, name, price, original_price, description, product_type, detail, image, video, stock, active, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,0,0,'local') ON CONFLICT(product_id) DO UPDATE SET name=excluded.name, price=excluded.price, original_price=excluded.original_price, description=excluded.description, product_type=excluded.product_type, detail=excluded.detail, image=excluded.image, video=excluded.video, stock=excluded.stock, active=excluded.active")
                .bind::<Text, _>(product_id).bind::<Text, _>(name).bind::<BigInt, _>(*price)
                .bind::<Nullable<BigInt>, _>(*original_price).bind::<Nullable<Text>, _>(description.clone()).bind::<Nullable<Text>, _>(product_type.clone())
                .bind::<Nullable<Text>, _>(detail.clone()).bind::<Nullable<Text>, _>(image.clone()).bind::<Nullable<Text>, _>(video.clone())
                .bind::<BigInt, _>(*stock).bind::<BigInt, _>(i64::from(*active)).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "store_products",
                &[("product_id", product_id.clone())],
                now_ms,
            )
        }
        Mutation::SetStoreStockItem {
            id,
            product_id,
            detail,
            sold,
        } => {
            let row_id = if let Some(id) = id {
                diesel::sql_query("UPDATE store_product_stock_items SET detail=?1, sold=?2, updated_at=?3 WHERE id=?4")
                    .bind::<Text, _>(detail).bind::<BigInt, _>(i64::from(*sold)).bind::<BigInt, _>(now_ms).bind::<BigInt, _>(*id).execute(conn).map_err(err)?;
                *id
            } else {
                diesel::sql_query("INSERT INTO store_product_stock_items (product_id, detail, sold, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local')")
                    .bind::<Text, _>(product_id).bind::<Text, _>(detail).bind::<BigInt, _>(i64::from(*sold)).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
                last_insert_id(conn)?
            };
            mark_row(
                conn,
                "store_product_stock_items",
                &[("id", row_id.to_string())],
                now_ms,
            )
        }
        Mutation::DeleteStoreStockItem { id } => {
            diesel::sql_query("DELETE FROM store_product_stock_items WHERE id = ?1")
                .bind::<BigInt, _>(*id)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "store_product_stock_items",
                &[("id", id.to_string())],
                now_ms,
            )
        }
        Mutation::UpsertStoreList {
            list_id,
            name,
            description,
            content,
            image,
            video,
        } => {
            diesel::sql_query("INSERT INTO store_lists (list_id, name, description, content, image, video, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,0,0,'local') ON CONFLICT(list_id) DO UPDATE SET name=excluded.name, description=excluded.description, content=excluded.content, image=excluded.image, video=excluded.video")
                .bind::<Text, _>(list_id).bind::<Text, _>(name).bind::<Nullable<Text>, _>(description.clone()).bind::<Nullable<Text>, _>(content.clone()).bind::<Nullable<Text>, _>(image.clone()).bind::<Nullable<Text>, _>(video.clone()).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "store_lists", &[("list_id", list_id.clone())], now_ms)
        }
        Mutation::InsertStoreTransaction {
            trx_id,
            user_key,
            buyer_name,
            buyer_jid,
            product_id,
            product_name,
            product_type,
            price,
            qty,
            total,
            stock_item_detail,
            status,
            created_at,
            completed_at,
        } => {
            diesel::sql_query("INSERT INTO store_transactions (trx_id, user_key, buyer_name, buyer_jid, product_id, product_name, product_type, price, qty, total, stock_item_detail, status, created_at, completed_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,0,0,'local')")
                .bind::<Nullable<Text>, _>(trx_id.clone()).bind::<Nullable<Text>, _>(user_key.clone()).bind::<Nullable<Text>, _>(buyer_name.clone()).bind::<Nullable<Text>, _>(buyer_jid.clone())
                .bind::<Nullable<Text>, _>(product_id.clone()).bind::<Nullable<Text>, _>(product_name.clone()).bind::<Nullable<Text>, _>(product_type.clone()).bind::<Nullable<BigInt>, _>(*price)
                .bind::<Nullable<BigInt>, _>(*qty).bind::<Nullable<BigInt>, _>(*total).bind::<Nullable<Text>, _>(stock_item_detail.clone()).bind::<Nullable<Text>, _>(status.clone())
                .bind::<BigInt, _>(*created_at).bind::<Nullable<BigInt>, _>(*completed_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            let row_id = last_insert_id(conn)?;
            mark_row(
                conn,
                "store_transactions",
                &[("id", row_id.to_string())],
                now_ms,
            )
        }
        Mutation::SetStoreCounter { name, value } => {
            diesel::sql_query("INSERT INTO store_counters (name, value, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,0,0,'local') ON CONFLICT(name) DO UPDATE SET value=excluded.value")
                .bind::<Text, _>(name).bind::<BigInt, _>(*value).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(conn, "store_counters", &[("name", name.clone())], now_ms)
        }
        Mutation::SetCpanelRoleEntry {
            role_id,
            user_key,
            added_at,
        } => {
            diesel::sql_query("INSERT OR IGNORE INTO cpanel_role_entries (role_id, user_key, added_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local')")
                .bind::<Text, _>(role_id).bind::<Text, _>(user_key).bind::<BigInt, _>(*added_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "cpanel_role_entries",
                &[("role_id", role_id.clone()), ("user_key", user_key.clone())],
                now_ms,
            )
        }
        Mutation::DeleteCpanelRoleEntry { role_id, user_key } => {
            diesel::sql_query("DELETE FROM cpanel_role_entries WHERE role_id=?1 AND user_key=?2")
                .bind::<Text, _>(role_id)
                .bind::<Text, _>(user_key)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "cpanel_role_entries",
                &[("role_id", role_id.clone()), ("user_key", user_key.clone())],
                now_ms,
            )
        }
        Mutation::SetLegacySeller {
            user_key,
            panel,
            added_at,
        } => {
            diesel::sql_query("INSERT INTO legacy_sellers (user_key, panel, added_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(user_key) DO UPDATE SET panel=excluded.panel, added_at=excluded.added_at")
                .bind::<Text, _>(user_key).bind::<Nullable<Text>, _>(panel.clone()).bind::<Nullable<BigInt>, _>(*added_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "legacy_sellers",
                &[("user_key", user_key.clone())],
                now_ms,
            )
        }
        Mutation::DeleteLegacySeller { user_key } => {
            diesel::sql_query("DELETE FROM legacy_sellers WHERE user_key=?1")
                .bind::<Text, _>(user_key)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "legacy_sellers",
                &[("user_key", user_key.clone())],
                now_ms,
            )
        }
        Mutation::SetStickerCommand {
            trigger,
            sticker_path,
            created_by,
            created_at,
        } => {
            diesel::sql_query("INSERT INTO sticker_commands (trigger, sticker_path, created_by, created_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,0,0,'local') ON CONFLICT(trigger) DO UPDATE SET sticker_path=excluded.sticker_path, created_by=excluded.created_by, created_at=excluded.created_at")
                .bind::<Text, _>(trigger).bind::<Text, _>(sticker_path).bind::<Nullable<Text>, _>(created_by.clone()).bind::<BigInt, _>(*created_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "sticker_commands",
                &[("trigger", trigger.clone())],
                now_ms,
            )
        }
        Mutation::DeleteStickerCommand { trigger } => {
            diesel::sql_query("DELETE FROM sticker_commands WHERE trigger=?1")
                .bind::<Text, _>(trigger)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "sticker_commands",
                &[("trigger", trigger.clone())],
                now_ms,
            )
        }
        Mutation::SetNotifSchedule {
            id,
            user_key,
            chat_jid,
            schedule_kind,
            schedule_time,
            menu,
        } => {
            #[derive(QueryableByName)]
            struct NotifKeyRow {
                #[diesel(sql_type = Text)]
                user_key: String,
                #[diesel(sql_type = Text)]
                chat_jid: String,
                #[diesel(sql_type = Text)]
                schedule_kind: String,
                #[diesel(sql_type = Text)]
                schedule_time: String,
            }
            let natural = |u: &str, c: &str, k: &str, t: &str| {
                [
                    ("user_key", u.to_string()),
                    ("chat_jid", c.to_string()),
                    ("schedule_kind", k.to_string()),
                    ("schedule_time", t.to_string()),
                ]
            };
            // Natural key lama ditombstone bila update id= mengubahnya,
            // kalau tidak baris lama hidup lagi dari Turso.
            let old: Option<NotifKeyRow> = match id {
                Some(id) => diesel::sql_query(
                    "SELECT user_key, chat_jid, schedule_kind, schedule_time \
                     FROM notif_schedules WHERE id = ?1",
                )
                .bind::<BigInt, _>(*id)
                .load(conn)
                .map_err(err)?
                .into_iter()
                .next(),
                None => None,
            };
            if let Some(id) = id {
                diesel::sql_query("UPDATE notif_schedules SET user_key=?1, chat_jid=?2, schedule_kind=?3, schedule_time=?4, menu=?5, updated_at=?6, revision=0, deleted=0, origin='local' WHERE id=?7")
                    .bind::<Text, _>(user_key).bind::<Text, _>(chat_jid).bind::<Text, _>(schedule_kind).bind::<Text, _>(schedule_time).bind::<Nullable<Text>, _>(menu.clone()).bind::<BigInt, _>(now_ms).bind::<BigInt, _>(*id).execute(conn).map_err(err)?;
            } else {
                diesel::sql_query("INSERT INTO notif_schedules (user_key, chat_jid, schedule_kind, schedule_time, menu, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,?6,0,0,'local') ON CONFLICT(user_key, chat_jid, schedule_kind, schedule_time) DO UPDATE SET menu=excluded.menu, deleted=0")
                    .bind::<Text, _>(user_key).bind::<Text, _>(chat_jid).bind::<Text, _>(schedule_kind).bind::<Text, _>(schedule_time).bind::<Nullable<Text>, _>(menu.clone()).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            }
            if let Some(old) = old {
                if old.user_key != *user_key
                    || old.chat_jid != *chat_jid
                    || old.schedule_kind != *schedule_kind
                    || old.schedule_time != *schedule_time
                {
                    mark_row(
                        conn,
                        "notif_schedules",
                        &natural(
                            &old.user_key,
                            &old.chat_jid,
                            &old.schedule_kind,
                            &old.schedule_time,
                        ),
                        now_ms,
                    )?;
                }
            }
            mark_row(
                conn,
                "notif_schedules",
                &natural(user_key, chat_jid, schedule_kind, schedule_time),
                now_ms,
            )
        }
        Mutation::DeleteNotifSchedule { id } => {
            #[derive(QueryableByName)]
            struct NotifKeyRow {
                #[diesel(sql_type = Text)]
                user_key: String,
                #[diesel(sql_type = Text)]
                chat_jid: String,
                #[diesel(sql_type = Text)]
                schedule_kind: String,
                #[diesel(sql_type = Text)]
                schedule_time: String,
            }
            let old: Option<NotifKeyRow> = diesel::sql_query(
                "SELECT user_key, chat_jid, schedule_kind, schedule_time \
                 FROM notif_schedules WHERE id = ?1",
            )
            .bind::<BigInt, _>(*id)
            .load(conn)
            .map_err(err)?
            .into_iter()
            .next();
            diesel::sql_query("DELETE FROM notif_schedules WHERE id=?1")
                .bind::<BigInt, _>(*id)
                .execute(conn)
                .map_err(err)?;
            match old {
                Some(old) => mark_row(
                    conn,
                    "notif_schedules",
                    &[
                        ("user_key", old.user_key),
                        ("chat_jid", old.chat_jid),
                        ("schedule_kind", old.schedule_kind),
                        ("schedule_time", old.schedule_time),
                    ],
                    now_ms,
                ),
                None => Ok(()),
            }
        }
        Mutation::SetNotifLastSent {
            user_key,
            chat_jid,
            kind,
            last_sent_at,
        } => {
            diesel::sql_query("INSERT INTO notif_last_sent (user_key, chat_jid, kind, last_sent_at, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,?5,0,0,'local') ON CONFLICT(user_key, chat_jid, kind) DO UPDATE SET last_sent_at=excluded.last_sent_at")
                .bind::<Text, _>(user_key).bind::<Text, _>(chat_jid).bind::<Text, _>(kind).bind::<BigInt, _>(*last_sent_at).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "notif_last_sent",
                &[
                    ("user_key", user_key.clone()),
                    ("chat_jid", chat_jid.clone()),
                    ("kind", kind.clone()),
                ],
                now_ms,
            )
        }
        Mutation::SetAutoaiPersona {
            persona_id,
            name,
            prompt,
        } => {
            diesel::sql_query("INSERT INTO autoai_personas (persona_id, name, prompt, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(persona_id) DO UPDATE SET name=excluded.name, prompt=excluded.prompt")
                .bind::<Text, _>(persona_id).bind::<Text, _>(name).bind::<Text, _>(prompt).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "autoai_personas",
                &[("persona_id", persona_id.clone())],
                now_ms,
            )
        }
        Mutation::DeleteAutoaiPersona { persona_id } => {
            diesel::sql_query("DELETE FROM autoai_personas WHERE persona_id=?1")
                .bind::<Text, _>(persona_id)
                .execute(conn)
                .map_err(err)?;
            mark_row(
                conn,
                "autoai_personas",
                &[("persona_id", persona_id.clone())],
                now_ms,
            )
        }
        Mutation::SetAutoaiConfig {
            chat_jid,
            enabled,
            persona_id,
        } => {
            diesel::sql_query("INSERT INTO autoai_configs (chat_jid, enabled, persona_id, updated_at, revision, deleted, origin) VALUES (?1,?2,?3,?4,0,0,'local') ON CONFLICT(chat_jid) DO UPDATE SET enabled=excluded.enabled, persona_id=excluded.persona_id")
                .bind::<Text, _>(chat_jid).bind::<BigInt, _>(i64::from(*enabled)).bind::<Nullable<Text>, _>(persona_id.clone()).bind::<BigInt, _>(now_ms).execute(conn).map_err(err)?;
            mark_row(
                conn,
                "autoai_configs",
                &[("chat_jid", chat_jid.clone())],
                now_ms,
            )
        }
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
    begin(conn)?;
    let res = (|| -> Result<(), StoreWriteError> {
        for m in mutations {
            apply_one(conn, m, now_ms)?;
        }
        Ok(())
    })();
    let result = res.and_then(|()| exec(conn, "COMMIT"));
    if let Err(e) = result {
        let _ = exec(conn, "ROLLBACK");
        return Err(e);
    }
    Ok(())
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

    #[test]
    fn commit_failure_rolls_back_and_connection_can_apply_again() {
        let mut c = conn();
        diesel::sql_query("PRAGMA defer_foreign_keys = ON")
            .execute(&mut c)
            .unwrap();
        let failed = apply_mutations(
            &mut c,
            &[
                Mutation::AdjustKoin {
                    jid: "628111".into(),
                    delta: 25,
                },
                Mutation::AddGroupWarning {
                    jid: "120363@g.us".into(),
                    user_key: "628111".into(),
                    reason: "x".into(),
                    created_by: None,
                    created_at: 1,
                },
            ],
            10,
        );
        assert!(failed.is_err(), "commit harus gagal karena FK tertunda");
        apply_mutations(
            &mut c,
            &[Mutation::AdjustKoin {
                jid: "628111".into(),
                delta: 7,
            }],
            20,
        )
        .expect("apply setelah commit gagal tidak boleh nested transaction");
        let rows: Vec<IntRow> =
            diesel::sql_query("SELECT koin AS n FROM users WHERE user_key='628111'")
                .load(&mut c)
                .unwrap();
        assert_eq!(
            rows[0].n, 7,
            "batch yang commit-nya gagal harus di-rollback"
        );
    }

    #[test]
    fn apply_mutations_recovers_from_preexisting_open_transaction() {
        let mut c = conn();
        apply_mutations(
            &mut c,
            &[Mutation::AdjustKoin {
                jid: "628111".into(),
                delta: 5,
            }],
            1,
        )
        .unwrap();
        diesel::sql_query("BEGIN IMMEDIATE")
            .execute(&mut c)
            .unwrap();
        apply_mutations(
            &mut c,
            &[Mutation::AdjustKoin {
                jid: "628111".into(),
                delta: 7,
            }],
            2,
        )
        .expect("transaksi basi harus di-rollback sebelum BEGIN ulang");
        let rows: Vec<IntRow> =
            diesel::sql_query("SELECT koin AS n FROM users WHERE user_key='628111'")
                .load(&mut c)
                .unwrap();
        assert_eq!(rows[0].n, 12);
    }
}
