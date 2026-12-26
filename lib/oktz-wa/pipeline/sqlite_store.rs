//! Backend SQLite lokal untuk store RPG (`users`/`groups`/`settings`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use diesel::QueryableByName;
use diesel::RunQueryDsl;
use diesel::connection::Connection;
use diesel::sql_types::{BigInt, Text};
use oktz_core::error::{Error, Result};
use serde_json::{Map, Value};

use oktz_plugin_api::Mutation;

use super::jid::normalize_user_key;
use super::store::{
    StoreWriteError, apply_set_group, apply_set_user, mutate_energi, mutate_exp, mutate_inventory,
    mutate_koin, mutate_rpg,
};

#[derive(QueryableByName)]
struct KeyData {
    #[diesel(sql_type = Text)]
    key: String,
    #[diesel(sql_type = Text)]
    data: String,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    n: i64,
}

pub(super) struct Changes {
    pub(super) users: HashMap<String, Option<Value>>,
    pub(super) groups: HashMap<String, Option<Value>>,
    pub(super) settings: HashMap<String, Option<Value>>,
}

impl Changes {
    fn new() -> Self {
        Self {
            users: HashMap::new(),
            groups: HashMap::new(),
            settings: HashMap::new(),
        }
    }
}

pub(super) struct SqliteBackend {
    conn: diesel::sqlite::SqliteConnection,
    path: PathBuf,
}

fn err_at(path: &Path, what: &str, e: impl std::fmt::Display) -> StoreWriteError {
    StoreWriteError {
        path: path.to_path_buf(),
        detail: format!("sqlite {what}: {e}"),
    }
}

fn exec(conn: &mut diesel::sqlite::SqliteConnection, sql: &str) -> std::result::Result<(), String> {
    diesel::sql_query(sql)
        .execute(conn)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn begin(conn: &mut diesel::sqlite::SqliteConnection) -> std::result::Result<(), String> {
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

fn load_user(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
) -> std::result::Result<Option<Value>, String> {
    let rows: Vec<KeyData> = diesel::sql_query("SELECT key, data FROM users WHERE key = ?1")
        .bind::<Text, _>(key)
        .load(conn)
        .map_err(|e| e.to_string())?;
    match rows.into_iter().next() {
        Some(row) => serde_json::from_str(&row.data)
            .map(Some)
            .map_err(|e| e.to_string()),
        None => Ok(None),
    }
}

fn load_group(
    conn: &mut diesel::sqlite::SqliteConnection,
    jid: &str,
) -> std::result::Result<Option<Value>, String> {
    let rows: Vec<KeyData> =
        diesel::sql_query("SELECT jid AS key, data FROM groups WHERE jid = ?1")
            .bind::<Text, _>(jid)
            .load(conn)
            .map_err(|e| e.to_string())?;
    match rows.into_iter().next() {
        Some(row) => serde_json::from_str(&row.data)
            .map(Some)
            .map_err(|e| e.to_string()),
        None => Ok(None),
    }
}

fn user_field_i64(user: &Value, key: &str, default: i64) -> i64 {
    user.get(key).and_then(Value::as_i64).unwrap_or(default)
}

fn upsert_user(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    user: &Value,
    now_ms: i64,
) -> std::result::Result<(), String> {
    let data = serde_json::to_string(user).map_err(|e| e.to_string())?;
    let koin = user_field_i64(user, "koin", 0);
    let exp = user_field_i64(user, "exp", 0);
    let energi = user_field_i64(user, "energi", 99_999);
    let level = user_field_i64(user, "level", 1);
    diesel::sql_query(
        "INSERT INTO users (key, koin, exp, energi, level, data, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(key) DO UPDATE SET koin = excluded.koin, exp = excluded.exp,
             energi = excluded.energi, level = excluded.level, data = excluded.data,
             updated_at = excluded.updated_at",
    )
    .bind::<Text, _>(key)
    .bind::<BigInt, _>(koin)
    .bind::<BigInt, _>(exp)
    .bind::<BigInt, _>(energi)
    .bind::<BigInt, _>(level)
    .bind::<Text, _>(data)
    .bind::<BigInt, _>(now_ms)
    .execute(conn)
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn upsert_group(
    conn: &mut diesel::sqlite::SqliteConnection,
    jid: &str,
    group: &Value,
    now_ms: i64,
) -> std::result::Result<(), String> {
    let data = serde_json::to_string(group).map_err(|e| e.to_string())?;
    diesel::sql_query(
        "INSERT INTO groups (jid, data, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(jid) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
    )
    .bind::<Text, _>(jid)
    .bind::<Text, _>(data)
    .bind::<BigInt, _>(now_ms)
    .execute(conn)
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn upsert_setting(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Value,
    now_ms: i64,
) -> std::result::Result<(), String> {
    let data = serde_json::to_string(value).map_err(|e| e.to_string())?;
    diesel::sql_query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind::<Text, _>(key)
    .bind::<Text, _>(data)
    .bind::<BigInt, _>(now_ms)
    .execute(conn)
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn upsert_blob(
    conn: &mut diesel::sqlite::SqliteConnection,
    key: &str,
    value: &Value,
    now_ms: i64,
) -> std::result::Result<(), String> {
    let data = serde_json::to_string(value).map_err(|e| e.to_string())?;
    diesel::sql_query(
        "INSERT INTO blobs (key, data, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
    )
    .bind::<Text, _>(key)
    .bind::<Text, _>(data)
    .bind::<BigInt, _>(now_ms)
    .execute(conn)
    .map(|_| ())
    .map_err(|e| e.to_string())
}

impl SqliteBackend {
    pub(super) fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::Config(format!("sqlite mkdir {}: {e}", parent.display())))?;
        }
        let path_str = path
            .to_str()
            .ok_or_else(|| Error::Config("path sqlite bukan utf8".into()))?;
        let mut conn = diesel::sqlite::SqliteConnection::establish(path_str)
            .map_err(|e| Error::Config(format!("buka sqlite {path_str}: {e}")))?;
        for sql in [
            "PRAGMA busy_timeout = 5000",
            "PRAGMA journal_mode = WAL",
            "PRAGMA synchronous = NORMAL",
            "CREATE TABLE IF NOT EXISTS users (key TEXT PRIMARY KEY, koin INTEGER NOT NULL DEFAULT 0, exp INTEGER NOT NULL DEFAULT 0, energi INTEGER NOT NULL DEFAULT 99999, level INTEGER NOT NULL DEFAULT 1, data TEXT NOT NULL, updated_at INTEGER NOT NULL)",
            "CREATE TABLE IF NOT EXISTS groups (jid TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at INTEGER NOT NULL)",
            "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL)",
            "CREATE TABLE IF NOT EXISTS blobs (key TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at INTEGER NOT NULL)",
        ] {
            exec(&mut conn, sql).map_err(|e| Error::Config(format!("sqlite init: {e}")))?;
        }
        Ok(Self {
            conn,
            path: path.to_path_buf(),
        })
    }

    pub(super) fn is_empty(&mut self) -> std::result::Result<bool, String> {
        for table in ["users", "groups", "settings", "blobs"] {
            let rows: Vec<CountRow> =
                diesel::sql_query(format!("SELECT COUNT(*) AS n FROM {table}"))
                    .load(&mut self.conn)
                    .map_err(|e| e.to_string())?;
            if rows.first().is_some_and(|r| r.n > 0) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn load_all(&mut self) -> Result<Value> {
        let mut root = Map::new();
        let user_rows: Vec<KeyData> = diesel::sql_query("SELECT key, data FROM users ORDER BY key")
            .load(&mut self.conn)
            .map_err(|e| Error::Config(format!("sqlite load users: {e}")))?;
        if !user_rows.is_empty() {
            let mut users = Map::new();
            for row in user_rows {
                let v: Value = serde_json::from_str(&row.data)?;
                users.insert(row.key, v);
            }
            root.insert("users".into(), Value::Object(users));
        }
        let group_rows: Vec<KeyData> =
            diesel::sql_query("SELECT jid AS key, data FROM groups ORDER BY jid")
                .load(&mut self.conn)
                .map_err(|e| Error::Config(format!("sqlite load groups: {e}")))?;
        if !group_rows.is_empty() {
            let mut groups = Map::new();
            for row in group_rows {
                let v: Value = serde_json::from_str(&row.data)?;
                groups.insert(row.key, v);
            }
            root.insert("groups".into(), Value::Object(groups));
        }
        let setting_rows: Vec<KeyData> =
            diesel::sql_query("SELECT key, value AS data FROM settings ORDER BY key")
                .load(&mut self.conn)
                .map_err(|e| Error::Config(format!("sqlite load settings: {e}")))?;
        if !setting_rows.is_empty() {
            let mut settings = Map::new();
            for row in setting_rows {
                let v: Value = serde_json::from_str(&row.data)?;
                settings.insert(row.key, v);
            }
            root.insert("settings".into(), Value::Object(settings));
        }
        let blob_rows: Vec<KeyData> = diesel::sql_query("SELECT key, data FROM blobs ORDER BY key")
            .load(&mut self.conn)
            .map_err(|e| Error::Config(format!("sqlite load blobs: {e}")))?;
        for row in blob_rows {
            let v: Value = serde_json::from_str(&row.data)?;
            root.insert(row.key, v);
        }
        Ok(Value::Object(root))
    }

    pub(super) fn import_root(
        &mut self,
        root: &Value,
        now_ms: i64,
    ) -> std::result::Result<(), String> {
        begin(&mut self.conn)?;
        let res = (|| -> std::result::Result<(), String> {
            for table in ["users", "groups", "settings", "blobs"] {
                exec(&mut self.conn, &format!("DELETE FROM {table}"))?;
            }
            let Some(obj) = root.as_object() else {
                return Ok(());
            };
            for (k, v) in obj {
                match k.as_str() {
                    "users" => {
                        if let Some(users) = v.as_object() {
                            for (key, user) in users {
                                upsert_user(&mut self.conn, key, user, now_ms)?;
                            }
                        }
                    }
                    "groups" => {
                        if let Some(groups) = v.as_object() {
                            for (jid, group) in groups {
                                upsert_group(&mut self.conn, jid, group, now_ms)?;
                            }
                        }
                    }
                    "settings" => {
                        if let Some(settings) = v.as_object() {
                            for (key, value) in settings {
                                upsert_setting(&mut self.conn, key, value, now_ms)?;
                            }
                        }
                    }
                    _ => upsert_blob(&mut self.conn, k, v, now_ms)?,
                }
            }
            Ok(())
        })();
        let result = res.and_then(|()| exec(&mut self.conn, "COMMIT"));
        if let Err(e) = result {
            let _ = exec(&mut self.conn, "ROLLBACK");
            return Err(e);
        }
        Ok(())
    }

    pub(super) fn apply(
        &mut self,
        mutations: &[Mutation],
        now_ms: i64,
    ) -> std::result::Result<Changes, StoreWriteError> {
        let path = self.path.clone();
        begin(&mut self.conn).map_err(|e| err_at(&path, "begin", e))?;
        let mut changes = Changes::new();
        let res = (|| -> std::result::Result<(), StoreWriteError> {
            for m in mutations {
                self.apply_one(m, now_ms, &mut changes)
                    .map_err(|e| err_at(&path, "apply", e))?;
            }
            Ok(())
        })();
        let result = res
            .and_then(|()| exec(&mut self.conn, "COMMIT").map_err(|e| err_at(&path, "commit", e)));
        if let Err(e) = result {
            let _ = exec(&mut self.conn, "ROLLBACK");
            return Err(e);
        }
        Ok(changes)
    }

    fn apply_user(
        conn: &mut diesel::sqlite::SqliteConnection,
        jid: &str,
        now_ms: i64,
        changes: &mut Changes,
        energi_fallback: Option<i64>,
        op: impl FnOnce(&mut Value),
    ) -> std::result::Result<(), String> {
        let Some(key) = normalize_user_key(jid) else {
            return Ok(());
        };
        let existing = load_user(conn, &key)?;
        let existing_energi = existing
            .as_ref()
            .and_then(|v| v.as_object())
            .and_then(|o| o.get("energi"))
            .and_then(Value::as_i64);
        let mut temp = Value::Object(Map::new());
        if let Some(v) = existing {
            temp.as_object_mut().unwrap().insert(key.clone(), v);
        }
        apply_set_user(&mut temp, &key, &Value::Object(Map::new()), now_ms);
        if let Some(user) = temp.get_mut(&key) {
            if let Some(fb) = energi_fallback {
                let base = existing_energi.unwrap_or(fb);
                if let Some(u) = user.as_object_mut() {
                    u.insert("energi".into(), Value::from(base));
                }
            }
            op(user);
        }
        let user = temp.get(&key).cloned().unwrap_or(Value::Null);
        upsert_user(conn, &key, &user, now_ms)?;
        changes.users.insert(key, Some(user));
        Ok(())
    }

    fn apply_one(
        &mut self,
        m: &Mutation,
        now_ms: i64,
        changes: &mut Changes,
    ) -> std::result::Result<(), String> {
        let conn = &mut self.conn;
        match m {
            Mutation::SetUser { jid, data } => {
                let Some(key) = normalize_user_key(jid) else {
                    return Ok(());
                };
                let existing = load_user(conn, &key)?;
                let mut temp = Value::Object(Map::new());
                if let Some(v) = existing {
                    temp.as_object_mut().unwrap().insert(key.clone(), v);
                }
                apply_set_user(&mut temp, &key, data, now_ms);
                let user = temp.get(&key).cloned().unwrap_or(Value::Null);
                upsert_user(conn, &key, &user, now_ms)?;
                changes.users.insert(key, Some(user));
            }
            Mutation::SetGroup { jid, data } => {
                if jid.is_empty() {
                    return Ok(());
                }
                let existing = load_group(conn, jid)?;
                let mut temp = Value::Object(Map::new());
                if let Some(v) = existing {
                    temp.as_object_mut().unwrap().insert(jid.clone(), v);
                }
                apply_set_group(&mut temp, jid, data);
                let group = temp.get(jid).cloned().unwrap_or(Value::Null);
                upsert_group(conn, jid, &group, now_ms)?;
                changes.groups.insert(jid.clone(), Some(group));
            }
            Mutation::SetSetting { key, value } => {
                upsert_setting(conn, key, value, now_ms)?;
                changes.settings.insert(key.clone(), Some(value.clone()));
            }
            Mutation::DeleteUser { key } => {
                diesel::sql_query("DELETE FROM users WHERE key = ?1")
                    .bind::<Text, _>(key)
                    .execute(conn)
                    .map_err(|e| e.to_string())?;
                changes.users.insert(key.clone(), None);
            }
            Mutation::DeleteGroup { key } => {
                diesel::sql_query("DELETE FROM groups WHERE jid = ?1")
                    .bind::<Text, _>(key)
                    .execute(conn)
                    .map_err(|e| e.to_string())?;
                changes.groups.insert(key.clone(), None);
            }
            Mutation::AddKoin { jid, amount } => {
                Self::apply_user(conn, jid, now_ms, changes, None, |u| {
                    mutate_koin(u, *amount)
                })?;
            }
            Mutation::AddExp { jid, amount } => {
                Self::apply_user(conn, jid, now_ms, changes, None, |u| mutate_exp(u, *amount))?;
            }
            Mutation::AddEnergi {
                jid,
                amount,
                fallback,
            } => {
                Self::apply_user(conn, jid, now_ms, changes, Some(*fallback), |u| {
                    mutate_energi(u, *amount, *fallback)
                })?;
            }
            Mutation::AddRpg { jid, key, amount } => {
                Self::apply_user(conn, jid, now_ms, changes, None, |u| {
                    mutate_rpg(u, key, *amount)
                })?;
            }
            Mutation::AddInventory { jid, item, amount } => {
                Self::apply_user(conn, jid, now_ms, changes, None, |u| {
                    mutate_inventory(u, item, *amount)
                })?;
            }
            _ => {}
        }
        Ok(())
    }
}
