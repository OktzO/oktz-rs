//! Skema SQLite relasional penuh untuk store bot.

use diesel::QueryableByName;
use diesel::connection::Connection;
use diesel::sql_types::Text;
use diesel::{RunQueryDsl, sql_query};
use sha2::{Digest, Sha256};

pub const SCHEMA_VERSION: i64 = 4;
const STANDARD_COLS: &str = "updated_at INTEGER NOT NULL DEFAULT 0, revision INTEGER NOT NULL DEFAULT 0, deleted INTEGER NOT NULL DEFAULT 0, origin TEXT NOT NULL DEFAULT '', ";

pub(super) const SYNCED_TABLES: &[(&str, &str)] = &[
    (
        "users",
        "user_key TEXT PRIMARY KEY, jid TEXT, lid TEXT, number TEXT, name TEXT, koin INTEGER NOT NULL DEFAULT 0, saldo INTEGER NOT NULL DEFAULT 0, energi INTEGER NOT NULL DEFAULT 99999, exp INTEGER NOT NULL DEFAULT 0, level INTEGER NOT NULL DEFAULT 1, is_premium INTEGER NOT NULL DEFAULT 0, is_partner INTEGER NOT NULL DEFAULT 0, is_banned INTEGER NOT NULL DEFAULT 0, is_registered INTEGER NOT NULL DEFAULT 0, reg_name TEXT, reg_age TEXT, reg_gender TEXT, registered_at TEXT, last_registered_at TEXT, registration_count INTEGER NOT NULL DEFAULT 0, has_claimed_register_reward INTEGER NOT NULL DEFAULT 0, unregistered_at TEXT, last_seen TEXT, clan_id TEXT, birthday TEXT, tempmail TEXT, active_days INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "user_features",
        "user_key TEXT NOT NULL REFERENCES users(user_key) ON DELETE CASCADE, feature TEXT NOT NULL, PRIMARY KEY(user_key, feature)",
    ),
    (
        "user_access",
        "user_key TEXT NOT NULL REFERENCES users(user_key) ON DELETE CASCADE, cmd TEXT NOT NULL, expired_ms INTEGER, PRIMARY KEY(user_key, cmd)",
    ),
    (
        "user_cooldowns",
        "user_key TEXT NOT NULL REFERENCES users(user_key) ON DELETE CASCADE, command TEXT NOT NULL, until_ms INTEGER NOT NULL, PRIMARY KEY(user_key, command)",
    ),
    (
        "user_settings",
        "user_key TEXT PRIMARY KEY REFERENCES users(user_key) ON DELETE CASCADE, levelup_notif INTEGER, rpg_levelup_notif INTEGER",
    ),
    (
        "user_afk",
        "user_key TEXT PRIMARY KEY REFERENCES users(user_key) ON DELETE CASCADE, reason TEXT, since INTEGER",
    ),
    (
        "user_social",
        "user_key TEXT PRIMARY KEY REFERENCES users(user_key) ON DELETE CASCADE, fun_partner_key TEXT, fun_tembak_target TEXT, fun_tembak_count INTEGER NOT NULL DEFAULT 0, fun_ditolak_count INTEGER NOT NULL DEFAULT 0, shooter INTEGER NOT NULL DEFAULT 0, last_streamer INTEGER",
    ),
    (
        "user_stats",
        "user_key TEXT NOT NULL REFERENCES users(user_key) ON DELETE CASCADE, stat_key TEXT NOT NULL, value INTEGER NOT NULL, PRIMARY KEY(user_key, stat_key)",
    ),
    (
        "user_quests",
        "user_key TEXT NOT NULL REFERENCES users(user_key) ON DELETE CASCADE, quest_id TEXT NOT NULL, progress INTEGER NOT NULL DEFAULT 0, claimed INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(user_key, quest_id)",
    ),
    (
        "user_rpg_misc",
        "user_key TEXT NOT NULL REFERENCES users(user_key) ON DELETE CASCADE, \"key\" TEXT NOT NULL, kind TEXT NOT NULL, value_text TEXT, PRIMARY KEY(user_key, \"key\")",
    ),
    (
        "user_rpg",
        "user_key TEXT PRIMARY KEY REFERENCES users(user_key) ON DELETE CASCADE, stamina INTEGER NOT NULL DEFAULT 100, max_stamina INTEGER NOT NULL DEFAULT 100, health INTEGER NOT NULL DEFAULT 100, max_health INTEGER NOT NULL DEFAULT 100, mana INTEGER NOT NULL DEFAULT 100, max_mana INTEGER NOT NULL DEFAULT 100, attack INTEGER NOT NULL DEFAULT 10, defense INTEGER NOT NULL DEFAULT 5, luck INTEGER NOT NULL DEFAULT 5, bank INTEGER NOT NULL DEFAULT 0, spouse_key TEXT, married_at INTEGER, love INTEGER NOT NULL DEFAULT 0, guild_id TEXT, last_hourly INTEGER, garden_max_plots INTEGER NOT NULL DEFAULT 3",
    ),
    (
        "user_garden_plots",
        "user_key TEXT NOT NULL REFERENCES users(user_key) ON DELETE CASCADE, plot_index INTEGER NOT NULL, crop TEXT NOT NULL, planted_at INTEGER NOT NULL, PRIMARY KEY(user_key, plot_index)",
    ),
    (
        "user_pets",
        "user_key TEXT PRIMARY KEY REFERENCES users(user_key) ON DELETE CASCADE, pet_type TEXT NOT NULL, name TEXT NOT NULL, level INTEGER NOT NULL DEFAULT 1, exp INTEGER NOT NULL DEFAULT 0, hunger INTEGER NOT NULL DEFAULT 0, attack INTEGER NOT NULL, defense INTEGER NOT NULL, luck INTEGER NOT NULL",
    ),
    (
        "user_pet_storage",
        "id INTEGER PRIMARY KEY AUTOINCREMENT, user_key TEXT NOT NULL REFERENCES users(user_key) ON DELETE CASCADE, pet_type TEXT NOT NULL, name TEXT NOT NULL, level INTEGER NOT NULL DEFAULT 1, exp INTEGER NOT NULL DEFAULT 0, hunger INTEGER NOT NULL DEFAULT 100, attack INTEGER, defense INTEGER, luck INTEGER, birth_date INTEGER NOT NULL",
    ),
    (
        "user_expeditions",
        "id INTEGER PRIMARY KEY AUTOINCREMENT, user_key TEXT NOT NULL REFERENCES users(user_key) ON DELETE CASCADE, kind TEXT NOT NULL, started_at INTEGER NOT NULL, duration INTEGER NOT NULL",
    ),
    (
        "user_enchants",
        "user_key TEXT NOT NULL REFERENCES users(user_key) ON DELETE CASCADE, item TEXT NOT NULL, level INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(user_key, item)",
    ),
    (
        "user_daily_challenge",
        "user_key TEXT PRIMARY KEY REFERENCES users(user_key) ON DELETE CASCADE, name TEXT NOT NULL, challenge_type TEXT NOT NULL, target INTEGER NOT NULL, reward_gold INTEGER NOT NULL, reward_exp INTEGER NOT NULL, progress INTEGER NOT NULL DEFAULT 0, date_key TEXT NOT NULL, claimed INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "user_inventory",
        "user_key TEXT NOT NULL REFERENCES users(user_key) ON DELETE CASCADE, item TEXT NOT NULL, qty INTEGER NOT NULL, PRIMARY KEY(user_key, item), CHECK(qty >= 0)",
    ),
    (
        "groups",
        "chat_jid TEXT PRIMARY KEY, jid TEXT, name TEXT, welcome INTEGER, leave INTEGER, goodbye INTEGER, antilink INTEGER, antitoxic INTEGER, mute INTEGER, game INTEGER, rpg INTEGER, nsfw INTEGER, welcome_msg TEXT, goodbye_msg TEXT, intro TEXT, lang TEXT, bot_mode TEXT, self_admin INTEGER, public_admin INTEGER, only_admin INTEGER",
    ),
    (
        "group_settings",
        "chat_jid TEXT NOT NULL REFERENCES groups(chat_jid) ON DELETE CASCADE, \"key\" TEXT NOT NULL, kind TEXT NOT NULL, value_text TEXT, PRIMARY KEY(chat_jid, \"key\")",
    ),
    (
        "group_warnings",
        "id INTEGER PRIMARY KEY AUTOINCREMENT, chat_jid TEXT NOT NULL REFERENCES groups(chat_jid) ON DELETE CASCADE, user_key TEXT NOT NULL, reason TEXT, created_by TEXT, created_at INTEGER NOT NULL",
    ),
    (
        "group_chat_stats",
        "chat_jid TEXT NOT NULL REFERENCES groups(chat_jid) ON DELETE CASCADE, user_key TEXT NOT NULL, messages INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(chat_jid, user_key)",
    ),
    (
        "group_muted_members",
        "chat_jid TEXT NOT NULL REFERENCES groups(chat_jid) ON DELETE CASCADE, user_key TEXT NOT NULL, PRIMARY KEY(chat_jid, user_key)",
    ),
    (
        "group_custom_replies",
        "chat_jid TEXT NOT NULL REFERENCES groups(chat_jid) ON DELETE CASCADE, trigger TEXT NOT NULL, reply_text TEXT NOT NULL, created_by TEXT, created_at INTEGER NOT NULL, PRIMARY KEY(chat_jid, trigger)",
    ),
    (
        "group_antilink_rules",
        "chat_jid TEXT NOT NULL REFERENCES groups(chat_jid) ON DELETE CASCADE, pattern TEXT NOT NULL, PRIMARY KEY(chat_jid, pattern)",
    ),
    (
        "group_toxic_words",
        "chat_jid TEXT NOT NULL REFERENCES groups(chat_jid) ON DELETE CASCADE, word TEXT NOT NULL, PRIMARY KEY(chat_jid, word)",
    ),
    (
        "settings_typed",
        "\"key\" TEXT PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('bool','int','real','text','null')), bool_value INTEGER, int_value INTEGER, real_value REAL, text_value TEXT",
    ),
    (
        "bot_mode_groups",
        "scope TEXT NOT NULL, bot_key TEXT NOT NULL, group_jid TEXT NOT NULL, PRIMARY KEY(scope, bot_key, group_jid)",
    ),
    (
        "owner_users",
        "user_key TEXT PRIMARY KEY, display_name TEXT",
    ),
    (
        "premium_users",
        "user_key TEXT PRIMARY KEY, expired_at INTEGER, added_at INTEGER NOT NULL",
    ),
    (
        "partner_users",
        "user_key TEXT PRIMARY KEY, expired_at INTEGER, added_at INTEGER NOT NULL",
    ),
    (
        "banned_users",
        "user_key TEXT PRIMARY KEY, reason TEXT, banned_at INTEGER NOT NULL",
    ),
    (
        "only_this_groups",
        "chat_jid TEXT PRIMARY KEY, name TEXT, link TEXT, active INTEGER NOT NULL DEFAULT 1",
    ),
    ("bot_modes", "bot_key TEXT PRIMARY KEY, mode TEXT NOT NULL"),
    (
        "energy_caps",
        "plugin TEXT PRIMARY KEY, cost INTEGER NOT NULL",
    ),
    (
        "premium_caps",
        "plugin TEXT PRIMARY KEY, value INTEGER NOT NULL",
    ),
    (
        "free_caps",
        "plugin TEXT PRIMARY KEY, value INTEGER NOT NULL",
    ),
    (
        "jadibot_sessions",
        "owner_key TEXT NOT NULL, number_key TEXT NOT NULL, session_scope TEXT NOT NULL, status TEXT NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY(owner_key, number_key)",
    ),
    (
        "jadibot_limits",
        "owner_key TEXT PRIMARY KEY, max_sessions INTEGER NOT NULL",
    ),
    (
        "sewa_global",
        "id INTEGER PRIMARY KEY CHECK(id = 1), enabled INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "sewa_groups",
        "chat_jid TEXT PRIMARY KEY, owner_key TEXT, expires_at INTEGER, enabled INTEGER NOT NULL DEFAULT 1, name TEXT, added_at INTEGER, added_by TEXT, is_lifetime INTEGER NOT NULL DEFAULT 0, status TEXT",
    ),
    (
        "github_groups",
        "chat_jid TEXT PRIMARY KEY, enabled INTEGER NOT NULL DEFAULT 1",
    ),
    (
        "github_watches",
        "id INTEGER PRIMARY KEY AUTOINCREMENT, repo TEXT NOT NULL, chat_jid TEXT NOT NULL, interval_ms INTEGER NOT NULL, UNIQUE(repo, chat_jid)",
    ),
    (
        "github_watch_channels",
        "id INTEGER PRIMARY KEY AUTOINCREMENT, watch_id INTEGER NOT NULL REFERENCES github_watches(id) ON DELETE CASCADE, channel_jid TEXT NOT NULL, UNIQUE(watch_id, channel_jid)",
    ),
    (
        "github_repo_state",
        "repo TEXT PRIMARY KEY, last_event_id TEXT, last_checked_at INTEGER, etag TEXT",
    ),
    (
        "store_products",
        "product_id TEXT PRIMARY KEY, name TEXT NOT NULL, price INTEGER NOT NULL, original_price INTEGER, description TEXT, product_type TEXT, detail TEXT, image TEXT, video TEXT, stock INTEGER NOT NULL DEFAULT 0, active INTEGER NOT NULL DEFAULT 1",
    ),
    (
        "store_product_stock_items",
        "id INTEGER PRIMARY KEY AUTOINCREMENT, product_id TEXT NOT NULL REFERENCES store_products(product_id) ON DELETE CASCADE, detail TEXT NOT NULL, sold INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "store_lists",
        "list_id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT, content TEXT, image TEXT, video TEXT",
    ),
    (
        "store_transactions",
        "id INTEGER PRIMARY KEY AUTOINCREMENT, trx_id TEXT, user_key TEXT, buyer_name TEXT, buyer_jid TEXT, product_id TEXT, product_name TEXT, product_type TEXT, price INTEGER, qty INTEGER, total INTEGER, stock_item_detail TEXT, status TEXT, created_at INTEGER NOT NULL, completed_at INTEGER",
    ),
    (
        "store_counters",
        "name TEXT PRIMARY KEY, value INTEGER NOT NULL",
    ),
    (
        "cpanel_role_entries",
        "role_id TEXT NOT NULL, user_key TEXT NOT NULL, added_at INTEGER NOT NULL, PRIMARY KEY(role_id, user_key)",
    ),
    (
        "legacy_sellers",
        "user_key TEXT PRIMARY KEY, panel TEXT, added_at INTEGER",
    ),
    (
        "sticker_commands",
        "trigger TEXT PRIMARY KEY, sticker_path TEXT NOT NULL, created_by TEXT, created_at INTEGER NOT NULL",
    ),
    (
        "notif_schedules",
        "id INTEGER PRIMARY KEY AUTOINCREMENT, user_key TEXT NOT NULL, chat_jid TEXT NOT NULL, schedule_kind TEXT NOT NULL, schedule_time TEXT NOT NULL, menu TEXT, UNIQUE(user_key, chat_jid, schedule_kind, schedule_time)",
    ),
    (
        "notif_last_sent",
        "user_key TEXT NOT NULL, chat_jid TEXT NOT NULL, kind TEXT NOT NULL, last_sent_at INTEGER NOT NULL, PRIMARY KEY(user_key, chat_jid, kind)",
    ),
    (
        "autoai_personas",
        "persona_id TEXT PRIMARY KEY, name TEXT NOT NULL, prompt TEXT NOT NULL",
    ),
    (
        "autoai_configs",
        "chat_jid TEXT PRIMARY KEY, enabled INTEGER NOT NULL DEFAULT 0, persona_id TEXT",
    ),
    (
        "guilds",
        "id TEXT PRIMARY KEY, name TEXT NOT NULL, leader_key TEXT NOT NULL, treasury INTEGER NOT NULL DEFAULT 0, level INTEGER NOT NULL DEFAULT 1, exp INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL",
    ),
    (
        "guild_members",
        "guild_id TEXT NOT NULL REFERENCES guilds(id) ON DELETE CASCADE, user_key TEXT NOT NULL, joined_at INTEGER NOT NULL, PRIMARY KEY(guild_id, user_key)",
    ),
    (
        "clans",
        "id TEXT PRIMARY KEY, name TEXT NOT NULL, leader_key TEXT NOT NULL, emblem TEXT NOT NULL, level INTEGER NOT NULL DEFAULT 1, exp INTEGER NOT NULL DEFAULT 0, wins INTEGER NOT NULL DEFAULT 0, losses INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL",
    ),
    (
        "clan_members",
        "clan_id TEXT NOT NULL REFERENCES clans(id) ON DELETE CASCADE, user_key TEXT NOT NULL, joined_at INTEGER NOT NULL, PRIMARY KEY(clan_id, user_key)",
    ),
    ("lid_cache", "lid TEXT PRIMARY KEY, pn TEXT NOT NULL"),
];

const LOCAL_TABLES: &[(&str, &str)] = &[
    (
        "schema_migrations",
        "version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL, checksum TEXT NOT NULL",
    ),
    (
        "legacy_values",
        "scope TEXT NOT NULL, owner_key TEXT NOT NULL, path TEXT NOT NULL, kind TEXT NOT NULL, value_text TEXT, PRIMARY KEY(scope, owner_key, path)",
    ),
    (
        "sync_outbox",
        "id INTEGER PRIMARY KEY AUTOINCREMENT, table_name TEXT NOT NULL, row_key TEXT NOT NULL, op TEXT NOT NULL CHECK(op IN ('upsert','delete')), revision INTEGER NOT NULL, attempt INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, UNIQUE(table_name, row_key)",
    ),
    (
        "sync_tombstones",
        "table_name TEXT NOT NULL, row_key TEXT NOT NULL, revision INTEGER NOT NULL, deleted_at INTEGER NOT NULL, PRIMARY KEY(table_name, row_key)",
    ),
    (
        "migration_cleanup",
        "path TEXT PRIMARY KEY, kind TEXT NOT NULL, state TEXT NOT NULL, updated_at INTEGER NOT NULL",
    ),
    (
        "sync_meta",
        "\"key\" TEXT PRIMARY KEY, value_int INTEGER, value_text TEXT",
    ),
    (
        "leaderboard_koin",
        "user_key TEXT PRIMARY KEY, total INTEGER NOT NULL DEFAULT 0",
    ),
];

const ALL_TABLES: &[&str] = &[
    "schema_migrations",
    "legacy_values",
    "users",
    "user_features",
    "user_access",
    "user_cooldowns",
    "user_settings",
    "user_afk",
    "user_social",
    "user_stats",
    "user_quests",
    "user_rpg_misc",
    "user_rpg",
    "user_garden_plots",
    "user_pets",
    "user_pet_storage",
    "user_expeditions",
    "user_enchants",
    "user_daily_challenge",
    "user_inventory",
    "groups",
    "group_settings",
    "group_warnings",
    "group_chat_stats",
    "group_muted_members",
    "group_custom_replies",
    "group_antilink_rules",
    "group_toxic_words",
    "settings_typed",
    "bot_mode_groups",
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
    "github_watch_channels",
    "github_repo_state",
    "store_products",
    "store_product_stock_items",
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
    "guild_members",
    "clans",
    "clan_members",
    "lid_cache",
    "leaderboard_koin",
    "sync_outbox",
    "sync_tombstones",
    "migration_cleanup",
    "sync_meta",
];

const LOCAL_ONLY: &[&str] = &[
    "schema_migrations",
    "legacy_values",
    "sync_outbox",
    "sync_tombstones",
    "migration_cleanup",
    "sync_meta",
    "leaderboard_koin",
];

fn ddl_statements() -> Vec<String> {
    let mut out = Vec::new();
    for (name, body) in SYNCED_TABLES {
        out.push(format!(
            "CREATE TABLE IF NOT EXISTS {name} ({STANDARD_COLS}{body})"
        ));
    }
    for (name, body) in LOCAL_TABLES {
        out.push(format!("CREATE TABLE IF NOT EXISTS {name} ({body})"));
    }
    for table in [
        "users",
        "user_garden_plots",
        "user_expeditions",
        "user_inventory",
        "group_warnings",
        "groups",
        "guild_members",
        "clan_members",
    ] {
        let cols = match table {
            "users" => "jid, lid, number, last_seen",
            "user_garden_plots" => "user_key",
            "user_expeditions" => "user_key",
            "user_inventory" => "user_key, item",
            "group_warnings" => "chat_jid, user_key",
            "groups" => "chat_jid",
            "guild_members" => "guild_id, user_key",
            "clan_members" => "clan_id, user_key",
            _ => "",
        };
        for col in cols.split(", ") {
            out.push(format!(
                "CREATE INDEX IF NOT EXISTS idx_{table}_{col} ON {table} ({col})"
            ));
        }
    }
    for sql in [
        "DROP INDEX IF EXISTS idx_users_deleted_exp",
        "DROP INDEX IF EXISTS idx_users_deleted_energi",
        "CREATE INDEX IF NOT EXISTS idx_sync_outbox_revision ON sync_outbox (revision)",
        "CREATE INDEX IF NOT EXISTS idx_users_deleted_exp ON users (deleted, exp DESC, user_key)",
        "CREATE INDEX IF NOT EXISTS idx_users_deleted_energi ON users (deleted, energi DESC, user_key)",
        "CREATE INDEX IF NOT EXISTS idx_user_pet_storage_user_key ON user_pet_storage (user_key)",
        "CREATE INDEX IF NOT EXISTS idx_store_product_stock_items_product_id ON store_product_stock_items (product_id)",
        "CREATE INDEX IF NOT EXISTS idx_leaderboard_koin_total ON leaderboard_koin (total DESC)",
        "DROP TRIGGER IF EXISTS trg_lb_koin_users_insert",
        "DROP TRIGGER IF EXISTS trg_lb_koin_users_update",
        "DROP TRIGGER IF EXISTS trg_lb_koin_users_deleted",
        "DROP TRIGGER IF EXISTS trg_lb_koin_users_delete",
        "DROP TRIGGER IF EXISTS trg_lb_koin_rpg_insert",
        "DROP TRIGGER IF EXISTS trg_lb_koin_rpg_update",
        "DROP TRIGGER IF EXISTS trg_lb_koin_rpg_delete",
        "CREATE TRIGGER trg_lb_koin_users_insert AFTER INSERT ON users WHEN new.deleted = 0 AND (new.user_key <> '' AND new.user_key <> '-' AND new.user_key <> 'lid:-' AND (new.user_key LIKE 'lid:%' OR (new.user_key NOT LIKE '120%' AND length(new.user_key) <= 15))) BEGIN INSERT INTO leaderboard_koin(user_key, total) VALUES (new.user_key, new.koin + COALESCE((SELECT bank FROM user_rpg WHERE user_key = new.user_key), 0)) ON CONFLICT(user_key) DO UPDATE SET total = excluded.total; END",
        "CREATE TRIGGER trg_lb_koin_users_update AFTER UPDATE OF koin ON users WHEN new.deleted = 0 AND (new.user_key <> '' AND new.user_key <> '-' AND new.user_key <> 'lid:-' AND (new.user_key LIKE 'lid:%' OR (new.user_key NOT LIKE '120%' AND length(new.user_key) <= 15))) BEGIN INSERT INTO leaderboard_koin(user_key, total) VALUES (new.user_key, new.koin + COALESCE((SELECT bank FROM user_rpg WHERE user_key = new.user_key), 0)) ON CONFLICT(user_key) DO UPDATE SET total = excluded.total; END",
        "CREATE TRIGGER trg_lb_koin_users_deleted AFTER UPDATE OF deleted ON users BEGIN DELETE FROM leaderboard_koin WHERE user_key = old.user_key; INSERT OR IGNORE INTO leaderboard_koin(user_key, total) SELECT new.user_key, new.koin + COALESCE((SELECT bank FROM user_rpg WHERE user_key = new.user_key), 0) WHERE new.deleted = 0 AND (new.user_key <> '' AND new.user_key <> '-' AND new.user_key <> 'lid:-' AND (new.user_key LIKE 'lid:%' OR (new.user_key NOT LIKE '120%' AND length(new.user_key) <= 15))); END",
        "CREATE TRIGGER trg_lb_koin_users_delete AFTER DELETE ON users BEGIN DELETE FROM leaderboard_koin WHERE user_key = old.user_key; END",
        "CREATE TRIGGER trg_lb_koin_rpg_insert AFTER INSERT ON user_rpg BEGIN INSERT INTO leaderboard_koin(user_key, total) SELECT new.user_key, u.koin + new.bank FROM users u WHERE u.user_key = new.user_key AND u.deleted = 0 AND (new.user_key <> '' AND new.user_key <> '-' AND new.user_key <> 'lid:-' AND (new.user_key LIKE 'lid:%' OR (new.user_key NOT LIKE '120%' AND length(new.user_key) <= 15))) ON CONFLICT(user_key) DO UPDATE SET total = excluded.total; END",
        "CREATE TRIGGER trg_lb_koin_rpg_update AFTER UPDATE OF bank ON user_rpg BEGIN INSERT INTO leaderboard_koin(user_key, total) SELECT new.user_key, u.koin + new.bank FROM users u WHERE u.user_key = new.user_key AND u.deleted = 0 AND (new.user_key <> '' AND new.user_key <> '-' AND new.user_key <> 'lid:-' AND (new.user_key LIKE 'lid:%' OR (new.user_key NOT LIKE '120%' AND length(new.user_key) <= 15))) ON CONFLICT(user_key) DO UPDATE SET total = excluded.total; END",
        "CREATE TRIGGER trg_lb_koin_rpg_delete AFTER DELETE ON user_rpg BEGIN UPDATE leaderboard_koin SET total = COALESCE((SELECT koin FROM users WHERE user_key = old.user_key), 0) WHERE user_key = old.user_key; END",
    ] {
        out.push(sql.to_string());
    }
    out
}

fn schema_checksum() -> String {
    let mut h = Sha256::new();
    h.update(format!("v{SCHEMA_VERSION}"));
    for sql in ddl_statements() {
        h.update(sql.as_bytes());
    }
    h.finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
}

fn exec(conn: &mut diesel::sqlite::SqliteConnection, sql: &str) -> Result<(), String> {
    sql_query(sql)
        .execute(conn)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn create_schema(conn: &mut diesel::sqlite::SqliteConnection) -> Result<(), String> {
    for sql in ["PRAGMA foreign_keys = ON", "PRAGMA busy_timeout = 5000"] {
        exec(conn, sql)?;
    }
    let checksum = schema_checksum();
    let existing: Vec<NameRow> =
        sql_query("SELECT checksum AS name FROM schema_migrations WHERE version = ?1")
            .bind::<diesel::sql_types::BigInt, _>(SCHEMA_VERSION)
            .load(conn)
            .unwrap_or_default();
    if existing.first().map(|r| r.name.as_str()) == Some(checksum.as_str()) {
        return Ok(());
    }
    for sql in ddl_statements() {
        exec(conn, &sql)?;
    }
    exec(
        conn,
        "INSERT OR REPLACE INTO leaderboard_koin(user_key, total) SELECT u.user_key, u.koin + COALESCE(r.bank, 0) FROM users u LEFT JOIN user_rpg r ON r.user_key = u.user_key WHERE u.deleted = 0 AND (u.user_key <> '' AND u.user_key <> '-' AND u.user_key <> 'lid:-' AND (u.user_key LIKE 'lid:%' OR (u.user_key NOT LIKE '120%' AND length(u.user_key) <= 15)))",
    )?;
    sql_query(
        "INSERT INTO schema_migrations (version, name, applied_at, checksum)
         VALUES (?1, 'relational-v1', ?2, ?3)
         ON CONFLICT(version) DO UPDATE SET name = excluded.name,
             applied_at = excluded.applied_at, checksum = excluded.checksum",
    )
    .bind::<diesel::sql_types::BigInt, _>(SCHEMA_VERSION)
    .bind::<diesel::sql_types::BigInt, _>(crate::pipeline::now_ms())
    .bind::<Text, _>(checksum)
    .execute(conn)
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(QueryableByName)]
struct NameRow {
    #[diesel(sql_type = Text)]
    name: String,
}

pub fn assert_relational_schema(conn: &mut diesel::sqlite::SqliteConnection) -> Result<(), String> {
    let mut table_rows: Vec<NameRow> =
        sql_query("SELECT name FROM sqlite_master WHERE type = 'table'")
            .load(conn)
            .map_err(|e| e.to_string())?;
    let mut tables: Vec<String> = table_rows.drain(..).map(|r| r.name).collect();
    tables.sort();
    for required in ALL_TABLES {
        if !tables.iter().any(|t| t == required) {
            return Err(format!("tabel wajib hilang: {required}"));
        }
    }
    for table in &tables {
        if table.starts_with("sqlite_") {
            continue;
        }
        if !ALL_TABLES.contains(&table.as_str()) {
            return Err(format!("tabel tidak dikenal di schema relasional: {table}"));
        }
        let low = table.to_ascii_lowercase();
        if low.contains("json") || low == "blobs" || low == "stores" {
            return Err(format!("nama tabel terlarang JSON/blob: {table}"));
        }
        let cols: Vec<NameRow> = sql_query("SELECT name FROM pragma_table_info(?1)")
            .bind::<Text, _>(table.as_str())
            .load(conn)
            .map_err(|e| e.to_string())?;
        let names: Vec<String> = cols
            .into_iter()
            .map(|r| r.name.to_ascii_lowercase())
            .collect();
        for col in &names {
            if col == "data"
                || col == "blobs"
                || col == "json"
                || col == "value_json"
                || col == "extra_json"
            {
                return Err(format!("kolom JSON/blob terlarang: {table}.{col}"));
            }
        }
        if !LOCAL_ONLY.contains(&table.as_str()) {
            for required in ["updated_at", "revision", "deleted", "origin"] {
                if !names.iter().any(|c| c == required) {
                    return Err(format!("kolom standar `{required}` hilang di {table}"));
                }
            }
        }
    }
    let row: Vec<NameRow> =
        sql_query("SELECT checksum AS name FROM schema_migrations WHERE version = ?1")
            .bind::<diesel::sql_types::BigInt, _>(SCHEMA_VERSION)
            .load(conn)
            .map_err(|e| e.to_string())?;
    if row.first().map(|r| r.name.as_str()) != Some(schema_checksum().as_str()) {
        return Err("schema_migrations versi/checksum tidak cocok".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_db(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "oktz-schema-{name}-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn creates_relational_schema() {
        let path = temp_db("create");
        let mut conn = diesel::sqlite::SqliteConnection::establish(path.to_str().unwrap()).unwrap();
        create_schema(&mut conn).unwrap();
        assert_relational_schema(&mut conn).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn upgrade_schema_adds_indexes_and_bumps_version() {
        let path = temp_db("upgrade");
        let mut conn = diesel::sqlite::SqliteConnection::establish(path.to_str().unwrap()).unwrap();
        create_schema(&mut conn).unwrap();
        exec(
            &mut conn,
            "INSERT INTO users (user_key, jid, number, name, koin, energi, exp, level, updated_at, revision, deleted, origin) VALUES ('628111', '628111', '628111', 'A', 100, 99999, 0, 1, 1, 1, 0, 'seed')",
        )
        .unwrap();
        exec(
            &mut conn,
            "INSERT INTO user_rpg (user_key, bank, updated_at, revision, deleted, origin) VALUES ('628111', 50, 1, 1, 0, 'seed')",
        )
        .unwrap();
        let new_indexes = [
            "idx_sync_outbox_revision",
            "idx_users_deleted_exp",
            "idx_users_deleted_energi",
            "idx_user_pet_storage_user_key",
            "idx_store_product_stock_items_product_id",
            "idx_leaderboard_koin_total",
        ];
        for idx in new_indexes {
            exec(&mut conn, &format!("DROP INDEX IF EXISTS {idx}")).unwrap();
        }
        for trg in [
            "trg_lb_koin_users_insert",
            "trg_lb_koin_users_update",
            "trg_lb_koin_users_deleted",
            "trg_lb_koin_users_delete",
            "trg_lb_koin_rpg_insert",
            "trg_lb_koin_rpg_update",
            "trg_lb_koin_rpg_delete",
        ] {
            exec(&mut conn, &format!("DROP TRIGGER IF EXISTS {trg}")).unwrap();
        }
        exec(&mut conn, "DROP TABLE IF EXISTS leaderboard_koin").unwrap();
        exec(
            &mut conn,
            "UPDATE schema_migrations SET version = 1, checksum = 'old'",
        )
        .unwrap();
        assert!(assert_relational_schema(&mut conn).is_err());
        create_schema(&mut conn).unwrap();
        assert_relational_schema(&mut conn).unwrap();
        let mut names: Vec<String> =
            sql_query("SELECT name FROM sqlite_master WHERE type = 'index' AND name LIKE 'idx_%'")
                .load::<NameRow>(&mut conn)
                .unwrap()
                .into_iter()
                .map(|r| r.name)
                .collect();
        names.sort();
        for idx in new_indexes {
            assert!(names.iter().any(|n| n == idx), "index hilang: {idx}");
        }
        let table: Vec<NameRow> = sql_query(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'leaderboard_koin'",
        )
        .load(&mut conn)
        .unwrap();
        assert_eq!(table.len(), 1, "tabel leaderboard_koin harus ada");
        let triggers: Vec<NameRow> = sql_query(
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'trg_lb_koin_%'",
        )
        .load(&mut conn)
        .unwrap();
        assert_eq!(triggers.len(), 7, "trigger leaderboard_koin harus lengkap");
        #[derive(QueryableByName)]
        struct LbRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            total: i64,
        }
        let lb: Vec<LbRow> =
            sql_query("SELECT total FROM leaderboard_koin WHERE user_key = '628111'")
                .load(&mut conn)
                .unwrap();
        assert_eq!(lb.first().map(|r| r.total), Some(150), "backfill koin+bank");
        let _ = std::fs::remove_file(&path);
    }
}
