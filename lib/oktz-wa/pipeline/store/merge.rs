//! Resolusi alias LID→PN dan merge row user duplikat (PN + LID).

use diesel::QueryableByName;
use diesel::RunQueryDsl;
use diesel::sql_types::{BigInt, Nullable, Text};
use serde_json::Value;

use super::StoreWriteError;
use super::mutations;

fn err(e: impl std::fmt::Display) -> StoreWriteError {
    StoreWriteError {
        path: std::path::PathBuf::from("oktz.db"),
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
struct TextVal {
    #[diesel(sql_type = Text)]
    v: String,
}

#[derive(QueryableByName)]
struct OptTextVal {
    #[diesel(sql_type = Nullable<Text>)]
    v: Option<String>,
}

#[derive(QueryableByName)]
struct IntVal {
    #[diesel(sql_type = BigInt)]
    n: i64,
}

fn clean_id(s: &str) -> &str {
    let s = s.strip_prefix("lid:").unwrap_or(s);
    s.split('@').next().unwrap_or(s)
}

/// Resolve key `lid:<id>` ke PN bila alias aktif ada di `lid_cache`.
/// Query langsung ke SQLite (tanpa cache RAM) supaya mapping baru langsung berlaku.
pub(super) fn resolve_key(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
) -> Result<String, StoreWriteError> {
    let Some(rest) = key.strip_prefix("lid:") else {
        return Ok(key.to_string());
    };
    let lid = clean_id(rest);
    if lid.is_empty() {
        return Ok(key.to_string());
    }
    let rows: Vec<OptTextVal> = diesel::sql_query(
        "SELECT pn AS v FROM lid_cache WHERE (lid = ?1 OR lid = ?2) AND deleted = 0 LIMIT 1",
    )
    .bind::<Text, _>(lid)
    .bind::<Text, _>(format!("{lid}@lid"))
    .load(conn)
    .map_err(err)?;
    let Some(pn) = rows.into_iter().next().and_then(|r| r.v) else {
        return Ok(key.to_string());
    };
    let pn = pn.strip_prefix("lid:").unwrap_or(&pn);
    let pn = pn.split('@').next().unwrap_or(pn).trim();
    if pn.is_empty() || pn.starts_with("lid:") || pn == lid {
        return Ok(key.to_string());
    }
    Ok(pn.to_string())
}

fn enqueue_delete(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    keys: &[(&str, String)],
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let rev = mutations::next_revision(conn)?;
    let rk = mutations::row_key(keys);
    diesel::sql_query(
        "INSERT INTO sync_outbox (table_name, row_key, op, revision, attempt, created_at)
         VALUES (?1, ?2, 'delete', ?3, 0, ?4)
         ON CONFLICT(table_name, row_key) DO UPDATE SET op = 'delete',
             revision = excluded.revision, attempt = 0, created_at = excluded.created_at",
    )
    .bind::<Text, _>(table)
    .bind::<Text, _>(&rk)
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
    .bind::<Text, _>(&rk)
    .bind::<BigInt, _>(rev)
    .bind::<BigInt, _>(now_ms)
    .execute(conn)
    .map_err(err)?;
    Ok(())
}

fn query_texts(
    conn: &mut diesel::sqlite::SqliteConnection,
    sql: &str,
    lid: &str,
) -> Result<Vec<String>, StoreWriteError> {
    let rows: Vec<TextVal> = diesel::sql_query(sql)
        .bind::<Text, _>(lid)
        .load(conn)
        .map_err(err)?;
    Ok(rows.into_iter().map(|r| r.v).collect())
}

fn query_ints(
    conn: &mut diesel::sqlite::SqliteConnection,
    sql: &str,
    lid: &str,
) -> Result<Vec<i64>, StoreWriteError> {
    let rows: Vec<IntVal> = diesel::sql_query(sql)
        .bind::<Text, _>(lid)
        .load(conn)
        .map_err(err)?;
    Ok(rows.into_iter().map(|r| r.n).collect())
}

fn opt_str(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn prefer_str(pn: Option<String>, lid: Option<String>) -> Option<String> {
    pn.filter(|s| !s.is_empty())
        .or(lid.filter(|s| !s.is_empty()))
}

fn usable_name(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && !t.eq_ignore_ascii_case("unknown") && !t.eq_ignore_ascii_case("unknown group")
}

fn merge_name(pn: Option<String>, lid: Option<String>) -> String {
    pn.clone()
        .filter(|s| usable_name(s))
        .or_else(|| lid.clone().filter(|s| usable_name(s)))
        .or_else(|| pn.filter(|s| !s.trim().is_empty()))
        .or_else(|| lid.filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| "Unknown".into())
}

fn merge_add(a: i64, b: i64, max: i64) -> i64 {
    if a == -1 || b == -1 {
        -1
    } else {
        a.saturating_add(b).clamp(0, max)
    }
}

fn merge_energi(a: i64, b: i64) -> i64 {
    if a == -1 || b == -1 { -1 } else { a.max(b) }
}

fn merge_user_scalar(
    conn: &mut diesel::sqlite::SqliteConnection,
    pn_key: &str,
    pn: &Value,
    lid: &Value,
    lid_digits: &str,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let koin = merge_add(
        pn.get("koin").and_then(Value::as_i64).unwrap_or(0),
        lid.get("koin").and_then(Value::as_i64).unwrap_or(0),
        9_000_000_000_000,
    );
    let saldo = merge_add(
        pn.get("saldo").and_then(Value::as_i64).unwrap_or(0),
        lid.get("saldo").and_then(Value::as_i64).unwrap_or(0),
        9_000_000_000_000,
    );
    let exp = merge_add(
        pn.get("exp").and_then(Value::as_i64).unwrap_or(0),
        lid.get("exp").and_then(Value::as_i64).unwrap_or(0),
        9_000_000_000,
    );
    let pn_level = pn.get("level").and_then(Value::as_i64).unwrap_or(1);
    let lid_level = lid.get("level").and_then(Value::as_i64).unwrap_or(1);
    let level = if exp == -1 {
        pn_level.max(lid_level)
    } else {
        exp.div_euclid(10_000) + 1
    };
    let energi = merge_energi(
        pn.get("energi").and_then(Value::as_i64).unwrap_or(99_999),
        lid.get("energi").and_then(Value::as_i64).unwrap_or(99_999),
    );
    let flag = |k: &str| {
        i64::from(
            pn.get(k).and_then(Value::as_bool).unwrap_or(false)
                || lid.get(k).and_then(Value::as_bool).unwrap_or(false),
        )
    };
    let max_i = |k: &str| {
        pn.get(k)
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(lid.get(k).and_then(Value::as_i64).unwrap_or(0))
    };
    let last_seen = match (opt_str(pn, "lastSeen"), opt_str(lid, "lastSeen")) {
        (Some(a), Some(b)) => Some(if a >= b { a } else { b }),
        (a, b) => a.or(b),
    };

    let jid = opt_str(pn, "jid")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| pn_key.to_string());
    let number = opt_str(pn, "number")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| pn_key.to_string());
    let name = merge_name(opt_str(pn, "name"), opt_str(lid, "name"));

    diesel::sql_query(
        "UPDATE users SET jid=?1, lid=?2, number=?3, name=?4, koin=?5, saldo=?6,
         energi=?7, exp=?8, level=?9, is_premium=?10, is_partner=?11, is_banned=?12,
         is_registered=?13, reg_name=?14, reg_age=?15, reg_gender=?16, registered_at=?17,
         last_registered_at=?18, registration_count=?19, has_claimed_register_reward=?20,
         unregistered_at=?21, last_seen=?22, clan_id=?23, birthday=?24, tempmail=?25,
         active_days=?26 WHERE user_key=?27",
    )
    .bind::<Text, _>(&jid)
    .bind::<Text, _>(lid_digits)
    .bind::<Text, _>(&number)
    .bind::<Text, _>(&name)
    .bind::<BigInt, _>(koin)
    .bind::<BigInt, _>(saldo)
    .bind::<BigInt, _>(energi)
    .bind::<BigInt, _>(exp)
    .bind::<BigInt, _>(level)
    .bind::<BigInt, _>(flag("isPremium"))
    .bind::<BigInt, _>(flag("isPartner"))
    .bind::<BigInt, _>(flag("isBanned"))
    .bind::<BigInt, _>(flag("isRegistered"))
    .bind::<Nullable<Text>, _>(prefer_str(opt_str(pn, "regName"), opt_str(lid, "regName")))
    .bind::<Nullable<Text>, _>(prefer_str(opt_str(pn, "regAge"), opt_str(lid, "regAge")))
    .bind::<Nullable<Text>, _>(prefer_str(
        opt_str(pn, "regGender"),
        opt_str(lid, "regGender"),
    ))
    .bind::<Nullable<Text>, _>(prefer_str(
        opt_str(pn, "registeredAt"),
        opt_str(lid, "registeredAt"),
    ))
    .bind::<Nullable<Text>, _>(prefer_str(
        opt_str(pn, "lastRegisteredAt"),
        opt_str(lid, "lastRegisteredAt"),
    ))
    .bind::<BigInt, _>(max_i("registrationCount"))
    .bind::<BigInt, _>(flag("hasClaimedRegisterReward"))
    .bind::<Nullable<Text>, _>(prefer_str(
        opt_str(pn, "unregisteredAt"),
        opt_str(lid, "unregisteredAt"),
    ))
    .bind::<Nullable<Text>, _>(last_seen)
    .bind::<Nullable<Text>, _>(prefer_str(opt_str(pn, "clanId"), opt_str(lid, "clanId")))
    .bind::<Nullable<Text>, _>(prefer_str(
        opt_str(pn, "birthday"),
        opt_str(lid, "birthday"),
    ))
    .bind::<Nullable<Text>, _>(prefer_str(
        opt_str(pn, "tempmail"),
        opt_str(lid, "tempmail"),
    ))
    .bind::<BigInt, _>(max_i("activeDays"))
    .bind::<Text, _>(pn_key)
    .execute(conn)
    .map_err(err)?;
    mutations::mark_row(conn, "users", &[("user_key", pn_key.to_string())], now_ms)
}

fn delete_user_key_rows(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    lid: &str,
) -> Result<(), StoreWriteError> {
    diesel::sql_query(format!("DELETE FROM {table} WHERE user_key = ?1"))
        .bind::<Text, _>(lid)
        .execute(conn)
        .map_err(err)?;
    Ok(())
}

fn merge_rpg(
    conn: &mut diesel::sqlite::SqliteConnection,
    pn: &str,
    lid: &str,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let n: Vec<IntVal> =
        diesel::sql_query("SELECT COUNT(*) AS n FROM user_rpg WHERE user_key = ?1")
            .bind::<Text, _>(lid)
            .load(conn)
            .map_err(err)?;
    if n.first().map(|r| r.n).unwrap_or(0) == 0 {
        return Ok(());
    }
    diesel::sql_query(
        "INSERT INTO user_rpg (user_key, stamina, max_stamina, health, max_health, mana, max_mana,
         attack, defense, luck, bank, spouse_key, married_at, love, guild_id, last_hourly,
         garden_max_plots, updated_at, revision, deleted, origin)
         SELECT ?1, stamina, max_stamina, health, max_health, mana, max_mana, attack, defense,
         luck, bank, spouse_key, married_at, love, guild_id, last_hourly, garden_max_plots,
         ?3, 0, 0, 'local' FROM user_rpg WHERE user_key = ?2
         ON CONFLICT(user_key) DO UPDATE SET
           stamina=MAX(user_rpg.stamina, excluded.stamina),
           max_stamina=MAX(user_rpg.max_stamina, excluded.max_stamina),
           health=MAX(user_rpg.health, excluded.health),
           max_health=MAX(user_rpg.max_health, excluded.max_health),
           mana=MAX(user_rpg.mana, excluded.mana),
           max_mana=MAX(user_rpg.max_mana, excluded.max_mana),
           attack=MAX(user_rpg.attack, excluded.attack),
           defense=MAX(user_rpg.defense, excluded.defense),
           luck=MAX(user_rpg.luck, excluded.luck),
           bank=CASE WHEN user_rpg.bank >= 9000000000000 - excluded.bank THEN 9000000000000
                     ELSE user_rpg.bank + excluded.bank END,
           spouse_key=COALESCE(user_rpg.spouse_key, excluded.spouse_key),
           married_at=COALESCE(user_rpg.married_at, excluded.married_at),
           love=MAX(user_rpg.love, excluded.love),
           guild_id=COALESCE(user_rpg.guild_id, excluded.guild_id),
           last_hourly=CASE WHEN user_rpg.last_hourly IS NULL THEN excluded.last_hourly
                            WHEN excluded.last_hourly IS NULL THEN user_rpg.last_hourly
                            WHEN excluded.last_hourly > user_rpg.last_hourly THEN excluded.last_hourly
                            ELSE user_rpg.last_hourly END,
           garden_max_plots=MAX(user_rpg.garden_max_plots, excluded.garden_max_plots)",
    )
    .bind::<Text, _>(pn)
    .bind::<Text, _>(lid)
    .bind::<BigInt, _>(now_ms)
    .execute(conn)
    .map_err(err)?;
    mutations::mark_row(conn, "user_rpg", &[("user_key", pn.to_string())], now_ms)?;
    delete_user_key_rows(conn, "user_rpg", lid)?;
    enqueue_delete(conn, "user_rpg", &[("user_key", lid.to_string())], now_ms)
}

fn merge_inventory(
    conn: &mut diesel::sqlite::SqliteConnection,
    pn: &str,
    lid: &str,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let items = query_texts(
        conn,
        "SELECT item AS v FROM user_inventory WHERE user_key = ?1",
        lid,
    )?;
    if items.is_empty() {
        return Ok(());
    }
    diesel::sql_query(
        "INSERT INTO user_inventory (user_key, item, qty, updated_at, revision, deleted, origin)
         SELECT ?1, item, qty, ?3, 0, 0, 'local' FROM user_inventory WHERE user_key = ?2
         ON CONFLICT(user_key, item) DO UPDATE SET qty = user_inventory.qty + excluded.qty",
    )
    .bind::<Text, _>(pn)
    .bind::<Text, _>(lid)
    .bind::<BigInt, _>(now_ms)
    .execute(conn)
    .map_err(err)?;
    delete_user_key_rows(conn, "user_inventory", lid)?;
    for item in items {
        mutations::mark_row(
            conn,
            "user_inventory",
            &[("user_key", pn.to_string()), ("item", item.clone())],
            now_ms,
        )?;
        enqueue_delete(
            conn,
            "user_inventory",
            &[("user_key", lid.to_string()), ("item", item)],
            now_ms,
        )?;
    }
    Ok(())
}

fn merge_feature_like(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    key_col: &str,
    queries: (&str, &str),
    pn: &str,
    lid: &str,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    let (select_sql, insert_sql) = queries;
    let keys = query_texts(conn, select_sql, lid)?;
    if keys.is_empty() {
        return Ok(());
    }
    diesel::sql_query(insert_sql)
        .bind::<Text, _>(pn)
        .bind::<Text, _>(lid)
        .bind::<BigInt, _>(now_ms)
        .execute(conn)
        .map_err(err)?;
    diesel::sql_query(format!("DELETE FROM {table} WHERE user_key = ?1"))
        .bind::<Text, _>(lid)
        .execute(conn)
        .map_err(err)?;
    for k in keys {
        mutations::mark_row(
            conn,
            table,
            &[("user_key", pn.to_string()), (key_col, k.clone())],
            now_ms,
        )?;
        enqueue_delete(
            conn,
            table,
            &[("user_key", lid.to_string()), (key_col, k)],
            now_ms,
        )?;
    }
    Ok(())
}

fn merge_single_user_child(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    columns: &str,
    pn: &str,
    lid: &str,
    now_ms: i64,
    upsert_set: &str,
) -> Result<(), StoreWriteError> {
    let n: Vec<IntVal> = diesel::sql_query(format!(
        "SELECT COUNT(*) AS n FROM {table} WHERE user_key = ?1"
    ))
    .bind::<Text, _>(lid)
    .load(conn)
    .map_err(err)?;
    if n.first().map(|r| r.n).unwrap_or(0) == 0 {
        return Ok(());
    }
    let conflict = if upsert_set.is_empty() {
        "DO NOTHING".to_string()
    } else {
        format!("DO UPDATE SET {upsert_set}")
    };
    let sql = format!(
        "INSERT INTO {table} (user_key, {columns}, updated_at, revision, deleted, origin)
         SELECT ?1, {columns}, ?3, 0, 0, 'local' FROM {table} WHERE user_key = ?2
         ON CONFLICT(user_key) {conflict}"
    );
    diesel::sql_query(sql)
        .bind::<Text, _>(pn)
        .bind::<Text, _>(lid)
        .bind::<BigInt, _>(now_ms)
        .execute(conn)
        .map_err(err)?;
    diesel::sql_query(format!("DELETE FROM {table} WHERE user_key = ?1"))
        .bind::<Text, _>(lid)
        .execute(conn)
        .map_err(err)?;
    mutations::mark_row(conn, table, &[("user_key", pn.to_string())], now_ms)?;
    enqueue_delete(conn, table, &[("user_key", lid.to_string())], now_ms)
}

fn merge_children(
    conn: &mut diesel::sqlite::SqliteConnection,
    pn_key: &str,
    lid_key: &str,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    // Tables whose PK is (user_key, <key>)
    merge_feature_like(
        conn,
        "user_features",
        "feature",
        (
        "SELECT feature AS v FROM user_features WHERE user_key = ?1",
        "INSERT OR IGNORE INTO user_features (user_key, feature, updated_at, revision, deleted, origin)
         SELECT ?1, feature, ?3, 0, 0, 'local' FROM user_features WHERE user_key = ?2",
        ),
        pn_key,
        lid_key,
        now_ms,
    )?;
    merge_feature_like(
        conn,
        "user_access",
        "cmd",
        (
        "SELECT cmd AS v FROM user_access WHERE user_key = ?1",
        "INSERT INTO user_access (user_key, cmd, expired_ms, updated_at, revision, deleted, origin)
         SELECT ?1, cmd, expired_ms, ?3, 0, 0, 'local' FROM user_access WHERE user_key = ?2
         ON CONFLICT(user_key, cmd) DO UPDATE SET expired_ms =
           CASE WHEN user_access.expired_ms IS NULL OR excluded.expired_ms IS NULL THEN NULL
                WHEN excluded.expired_ms > user_access.expired_ms THEN excluded.expired_ms
                ELSE user_access.expired_ms END",
        ),
        pn_key,
        lid_key,
        now_ms,
    )?;
    merge_feature_like(
        conn,
        "user_cooldowns",
        "command",
        (
        "SELECT command AS v FROM user_cooldowns WHERE user_key = ?1",
        "INSERT INTO user_cooldowns (user_key, command, until_ms, updated_at, revision, deleted, origin)
         SELECT ?1, command, until_ms, ?3, 0, 0, 'local' FROM user_cooldowns WHERE user_key = ?2
         ON CONFLICT(user_key, command) DO UPDATE SET until_ms = MAX(user_cooldowns.until_ms, excluded.until_ms)",
        ),
        pn_key,
        lid_key,
        now_ms,
    )?;
    merge_feature_like(
        conn,
        "user_stats",
        "stat_key",
        (
        "SELECT stat_key AS v FROM user_stats WHERE user_key = ?1",
        "INSERT INTO user_stats (user_key, stat_key, value, updated_at, revision, deleted, origin)
         SELECT ?1, stat_key, value, ?3, 0, 0, 'local' FROM user_stats WHERE user_key = ?2
         ON CONFLICT(user_key, stat_key) DO UPDATE SET value = user_stats.value + excluded.value",
        ),
        pn_key,
        lid_key,
        now_ms,
    )?;
    merge_feature_like(
        conn,
        "user_quests",
        "quest_id",
        (
        "SELECT quest_id AS v FROM user_quests WHERE user_key = ?1",
        "INSERT INTO user_quests (user_key, quest_id, progress, claimed, updated_at, revision, deleted, origin)
         SELECT ?1, quest_id, progress, claimed, ?3, 0, 0, 'local' FROM user_quests WHERE user_key = ?2
         ON CONFLICT(user_key, quest_id) DO UPDATE SET
           progress = MAX(user_quests.progress, excluded.progress),
           claimed = MAX(user_quests.claimed, excluded.claimed)",
        ),
        pn_key,
        lid_key,
        now_ms,
    )?;
    merge_feature_like(
        conn,
        "user_rpg_misc",
        "key",
        (
        "SELECT \"key\" AS v FROM user_rpg_misc WHERE user_key = ?1",
        "INSERT INTO user_rpg_misc (user_key, \"key\", kind, value_text, updated_at, revision, deleted, origin)
         SELECT ?1, \"key\", kind, value_text, ?3, 0, 0, 'local' FROM user_rpg_misc WHERE user_key = ?2
         ON CONFLICT(user_key, \"key\") DO UPDATE SET
           value_text = CASE WHEN user_rpg_misc.kind = 'int' AND excluded.kind = 'int'
             THEN CAST(COALESCE(CAST(user_rpg_misc.value_text AS INTEGER), 0) +
                       COALESCE(CAST(excluded.value_text AS INTEGER), 0) AS TEXT)
             ELSE user_rpg_misc.value_text END",
        ),
        pn_key,
        lid_key,
        now_ms,
    )?;
    merge_feature_like(
        conn,
        "user_enchants",
        "item",
        (
        "SELECT item AS v FROM user_enchants WHERE user_key = ?1",
        "INSERT INTO user_enchants (user_key, item, level, updated_at, revision, deleted, origin)
         SELECT ?1, item, level, ?3, 0, 0, 'local' FROM user_enchants WHERE user_key = ?2
         ON CONFLICT(user_key, item) DO UPDATE SET level = MAX(user_enchants.level, excluded.level)",
        ),
        pn_key,
        lid_key,
        now_ms,
    )?;

    // PK (user_key, plot_index) — plot_index numeric
    let plots = query_ints(
        conn,
        "SELECT plot_index AS n FROM user_garden_plots WHERE user_key = ?1",
        lid_key,
    )?;
    if !plots.is_empty() {
        diesel::sql_query(
            "INSERT OR IGNORE INTO user_garden_plots (user_key, plot_index, crop, planted_at, updated_at, revision, deleted, origin)
             SELECT ?1, plot_index, crop, planted_at, ?3, 0, 0, 'local'
             FROM user_garden_plots WHERE user_key = ?2",
        )
        .bind::<Text, _>(pn_key)
        .bind::<Text, _>(lid_key)
        .bind::<BigInt, _>(now_ms)
        .execute(conn)
        .map_err(err)?;
        diesel::sql_query("DELETE FROM user_garden_plots WHERE user_key = ?1")
            .bind::<Text, _>(lid_key)
            .execute(conn)
            .map_err(err)?;
        for i in plots {
            mutations::mark_row(
                conn,
                "user_garden_plots",
                &[
                    ("user_key", pn_key.to_string()),
                    ("plot_index", i.to_string()),
                ],
                now_ms,
            )?;
            enqueue_delete(
                conn,
                "user_garden_plots",
                &[
                    ("user_key", lid_key.to_string()),
                    ("plot_index", i.to_string()),
                ],
                now_ms,
            )?;
        }
    }

    // Primary key child + autoincrement / id: update owner key.
    for table in ["user_pet_storage", "user_expeditions", "group_warnings"] {
        let ids = query_ints(
            conn,
            &format!("SELECT id AS n FROM {table} WHERE user_key = ?1"),
            lid_key,
        )?;
        if ids.is_empty() {
            continue;
        }
        diesel::sql_query(format!(
            "UPDATE {table} SET user_key = ?1 WHERE user_key = ?2"
        ))
        .bind::<Text, _>(pn_key)
        .bind::<Text, _>(lid_key)
        .execute(conn)
        .map_err(err)?;
        for id in ids {
            mutations::mark_row(conn, table, &[("id", id.to_string())], now_ms)?;
        }
    }

    // Single-row child tables
    merge_single_user_child(
        conn,
        "user_settings",
        "levelup_notif, rpg_levelup_notif",
        pn_key,
        lid_key,
        now_ms,
        "levelup_notif = CASE WHEN COALESCE(user_settings.levelup_notif, 0) != 0 OR COALESCE(excluded.levelup_notif, 0) != 0 THEN 1 ELSE COALESCE(user_settings.levelup_notif, excluded.levelup_notif) END, rpg_levelup_notif = CASE WHEN COALESCE(user_settings.rpg_levelup_notif, 0) != 0 OR COALESCE(excluded.rpg_levelup_notif, 0) != 0 THEN 1 ELSE COALESCE(user_settings.rpg_levelup_notif, excluded.rpg_levelup_notif) END",
    )?;
    merge_single_user_child(
        conn,
        "user_afk",
        "reason, since",
        pn_key,
        lid_key,
        now_ms,
        "",
    )?;
    merge_single_user_child(
        conn,
        "user_social",
        "fun_partner_key, fun_tembak_target, fun_tembak_count, fun_ditolak_count, shooter, last_streamer",
        pn_key,
        lid_key,
        now_ms,
        "",
    )?;
    merge_single_user_child(
        conn,
        "user_pets",
        "pet_type, name, level, exp, hunger, attack, defense, luck",
        pn_key,
        lid_key,
        now_ms,
        "",
    )?;
    merge_single_user_child(
        conn,
        "user_daily_challenge",
        "name, challenge_type, target, reward_gold, reward_exp, progress, date_key, claimed",
        pn_key,
        lid_key,
        now_ms,
        "",
    )?;

    // user_rpg and inventory have dedicated merge rules
    merge_rpg(conn, pn_key, lid_key, now_ms)?;
    merge_inventory(conn, pn_key, lid_key, now_ms)?;

    // legacy_values (local only table, scope='user')
    diesel::sql_query(
        "INSERT OR IGNORE INTO legacy_values (scope, owner_key, path, kind, value_text)
         SELECT 'user', ?1, path, kind, value_text FROM legacy_values
         WHERE scope = 'user' AND owner_key = ?2",
    )
    .bind::<Text, _>(pn_key)
    .bind::<Text, _>(lid_key)
    .execute(conn)
    .map_err(err)?;
    diesel::sql_query("DELETE FROM legacy_values WHERE scope = 'user' AND owner_key = ?1")
        .bind::<Text, _>(lid_key)
        .execute(conn)
        .map_err(err)?;

    merge_identity_tables(conn, pn_key, lid_key, now_ms)?;
    Ok(())
}

fn merge_identity_tables(
    conn: &mut diesel::sqlite::SqliteConnection,
    pn: &str,
    lid: &str,
    now_ms: i64,
) -> Result<(), StoreWriteError> {
    // Single-row tables with user_key PK
    for (table, cols, set_sql) in [
        (
            "owner_users",
            "display_name",
            "display_name = COALESCE(NULLIF(owner_users.display_name, ''), excluded.display_name)",
        ),
        (
            "premium_users",
            "expired_at, added_at",
            "expired_at = CASE WHEN premium_users.expired_at IS NULL OR excluded.expired_at IS NULL THEN NULL WHEN excluded.expired_at > premium_users.expired_at THEN excluded.expired_at ELSE premium_users.expired_at END, added_at = MIN(premium_users.added_at, excluded.added_at)",
        ),
        (
            "partner_users",
            "expired_at, added_at",
            "expired_at = CASE WHEN partner_users.expired_at IS NULL OR excluded.expired_at IS NULL THEN NULL WHEN excluded.expired_at > partner_users.expired_at THEN excluded.expired_at ELSE partner_users.expired_at END, added_at = MIN(partner_users.added_at, excluded.added_at)",
        ),
        ("banned_users", "reason, banned_at", ""),
        ("legacy_sellers", "panel, added_at", ""),
    ] {
        let conflict = if set_sql.is_empty() {
            "DO NOTHING".to_string()
        } else {
            format!("DO UPDATE SET {set_sql}")
        };
        let sql = format!(
            "INSERT INTO {table} (user_key, {cols}, updated_at, revision, deleted, origin)
             SELECT ?1, {cols}, ?3, 0, 0, 'local' FROM {table} WHERE user_key = ?2
             ON CONFLICT(user_key) {conflict}"
        );
        let n: Vec<IntVal> = diesel::sql_query(format!(
            "SELECT COUNT(*) AS n FROM {table} WHERE user_key = ?1"
        ))
        .bind::<Text, _>(lid)
        .load(conn)
        .map_err(err)?;
        if n.first().map(|r| r.n).unwrap_or(0) == 0 {
            continue;
        }
        diesel::sql_query(sql)
            .bind::<Text, _>(pn)
            .bind::<Text, _>(lid)
            .bind::<BigInt, _>(now_ms)
            .execute(conn)
            .map_err(err)?;
        diesel::sql_query(format!("DELETE FROM {table} WHERE user_key = ?1"))
            .bind::<Text, _>(lid)
            .execute(conn)
            .map_err(err)?;
        mutations::mark_row(conn, table, &[("user_key", pn.to_string())], now_ms)?;
        enqueue_delete(conn, table, &[("user_key", lid.to_string())], now_ms)?;
    }

    // Composite key tables with user_key
    for (table, key_col, insert_sql) in [
        (
            "cpanel_role_entries",
            "role_id",
            "INSERT OR IGNORE INTO cpanel_role_entries (role_id, user_key, added_at, updated_at, revision, deleted, origin) SELECT role_id, ?1, added_at, ?3, 0, 0, 'local' FROM cpanel_role_entries WHERE user_key = ?2",
        ),
        (
            "guild_members",
            "guild_id",
            "INSERT OR IGNORE INTO guild_members (guild_id, user_key, joined_at, updated_at, revision, deleted, origin) SELECT guild_id, ?1, joined_at, ?3, 0, 0, 'local' FROM guild_members WHERE user_key = ?2",
        ),
        (
            "clan_members",
            "clan_id",
            "INSERT OR IGNORE INTO clan_members (clan_id, user_key, joined_at, updated_at, revision, deleted, origin) SELECT clan_id, ?1, joined_at, ?3, 0, 0, 'local' FROM clan_members WHERE user_key = ?2",
        ),
        (
            "group_muted_members",
            "chat_jid",
            "INSERT OR IGNORE INTO group_muted_members (chat_jid, user_key, updated_at, revision, deleted, origin) SELECT chat_jid, ?1, ?3, 0, 0, 'local' FROM group_muted_members WHERE user_key = ?2",
        ),
    ] {
        let keys = query_texts(
            conn,
            &format!("SELECT {key_col} AS v FROM {table} WHERE user_key = ?1"),
            lid,
        )?;
        if keys.is_empty() {
            continue;
        }
        diesel::sql_query(insert_sql)
            .bind::<Text, _>(pn)
            .bind::<Text, _>(lid)
            .bind::<BigInt, _>(now_ms)
            .execute(conn)
            .map_err(err)?;
        diesel::sql_query(format!("DELETE FROM {table} WHERE user_key = ?1"))
            .bind::<Text, _>(lid)
            .execute(conn)
            .map_err(err)?;
        for k in keys {
            mutations::mark_row(
                conn,
                table,
                &[(key_col, k.clone()), ("user_key", pn.to_string())],
                now_ms,
            )?;
            enqueue_delete(
                conn,
                table,
                &[(key_col, k), ("user_key", lid.to_string())],
                now_ms,
            )?;
        }
    }

    // group_chat_stats: additive messages
    let chats = query_texts(
        conn,
        "SELECT chat_jid AS v FROM group_chat_stats WHERE user_key = ?1",
        lid,
    )?;
    if !chats.is_empty() {
        diesel::sql_query(
            "INSERT INTO group_chat_stats (chat_jid, user_key, messages, updated_at, revision, deleted, origin)
             SELECT chat_jid, ?1, messages, ?3, 0, 0, 'local' FROM group_chat_stats WHERE user_key = ?2
             ON CONFLICT(chat_jid, user_key) DO UPDATE SET messages = group_chat_stats.messages + excluded.messages",
        )
        .bind::<Text, _>(pn)
        .bind::<Text, _>(lid)
        .bind::<BigInt, _>(now_ms)
        .execute(conn)
        .map_err(err)?;
        diesel::sql_query("DELETE FROM group_chat_stats WHERE user_key = ?1")
            .bind::<Text, _>(lid)
            .execute(conn)
            .map_err(err)?;
        for chat in chats {
            mutations::mark_row(
                conn,
                "group_chat_stats",
                &[("chat_jid", chat.clone()), ("user_key", pn.to_string())],
                now_ms,
            )?;
            enqueue_delete(
                conn,
                "group_chat_stats",
                &[("chat_jid", chat), ("user_key", lid.to_string())],
                now_ms,
            )?;
        }
    }

    Ok(())
}

/// Merge row `lid:<lid>` ke row PN dalam transaksi yang sudah terbuka.
/// Return `true` bila ada row LID yang dimerge/dihapus atau PN `lid` diisi.
pub(super) fn merge_lid_alias(
    conn: &mut diesel::sqlite::SqliteConnection,
    lid: &str,
    pn: &str,
    now_ms: i64,
) -> Result<bool, StoreWriteError> {
    let lid_digits = clean_id(lid);
    let pn_clean = clean_id(pn);
    if lid_digits.is_empty()
        || pn_clean.is_empty()
        || lid_digits == pn_clean
        || pn_clean.starts_with("lid:")
    {
        return Ok(false);
    }
    let lid_key = format!("lid:{lid_digits}");
    let pn_key = pn_clean.to_string();

    let lid_snapshot = super::read::user_snapshot(conn, &lid_key)
        .map_err(err)?
        .filter(|v| !v.is_null());
    if lid_snapshot.is_none() {
        let pn_snapshot = super::read::user_snapshot(conn, &pn_key).map_err(err)?;
        if pn_snapshot.is_none() {
            return Ok(false);
        }
        // Backfill `users.lid` pada row PN yang belum mencatat LID-nya.
        let currently = pn_snapshot
            .and_then(|v| v.get("lid").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        if currently == lid_digits {
            return Ok(false);
        }
        diesel::sql_query(
            "UPDATE users SET lid = ?1 WHERE user_key = ?2 AND (lid IS NULL OR lid = '' OR lid <> ?1)",
        )
        .bind::<Text, _>(lid_digits)
        .bind::<Text, _>(&pn_key)
        .execute(conn)
        .map_err(err)?;
        mutations::mark_row(conn, "users", &[("user_key", pn_key)], now_ms)?;
        return Ok(true);
    }

    mutations::ensure_user(conn, &pn_key, now_ms, 99_999)?;
    let pn_snapshot = super::read::user_snapshot(conn, &pn_key)
        .map_err(err)?
        .unwrap_or_else(|| serde_json::json!({}));
    let lid_snapshot = lid_snapshot.unwrap_or_else(|| serde_json::json!({}));

    merge_user_scalar(
        conn,
        &pn_key,
        &pn_snapshot,
        &lid_snapshot,
        lid_digits,
        now_ms,
    )?;
    merge_children(conn, &pn_key, &lid_key, now_ms)?;

    diesel::sql_query("DELETE FROM users WHERE user_key = ?1")
        .bind::<Text, _>(&lid_key)
        .execute(conn)
        .map_err(err)?;
    enqueue_delete(conn, "users", &[("user_key", lid_key)], now_ms)?;
    Ok(true)
}

/// Scan semua alias aktif `lid_cache` dan merge row LID yang masih ada.
/// Idempoten; dipanggil saat boot dan setelah pull Turso.
pub(super) fn merge_all_lid_duplicates(
    conn: &mut diesel::sqlite::SqliteConnection,
    now_ms: i64,
) -> Result<usize, StoreWriteError> {
    mutations::begin(conn)?;
    let res = (|| -> Result<usize, StoreWriteError> {
        let mut n = 0usize;
        let mut terakhir: Option<String> = None;
        loop {
            #[derive(QueryableByName)]
            struct PairRow {
                #[diesel(sql_type = Text)]
                lid: String,
                #[diesel(sql_type = Text)]
                pn: String,
            }
            let rows: Vec<PairRow> = diesel::sql_query(
                "SELECT lid, pn FROM lid_cache WHERE deleted = 0 AND (?1 IS NULL OR lid > ?1) ORDER BY lid LIMIT 512",
            )
            .bind::<Nullable<Text>, _>(terakhir.as_deref())
            .load(conn)
            .map_err(err)?;
            if rows.is_empty() {
                break;
            }
            terakhir = rows.last().map(|r| r.lid.clone());
            for row in rows {
                if merge_lid_alias(conn, &row.lid, &row.pn, now_ms)? {
                    n += 1;
                }
            }
        }
        Ok(n)
    })();
    match res {
        Ok(n) => {
            exec(conn, "COMMIT")?;
            Ok(n)
        }
        Err(e) => {
            let _ = exec(conn, "ROLLBACK");
            Err(e)
        }
    }
}
