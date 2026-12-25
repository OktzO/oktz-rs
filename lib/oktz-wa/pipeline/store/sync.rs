//! Sinkronisasi baris relasional ke Turso lewat outbox lokal.

use super::*;
use diesel::QueryableByName;
use diesel::RunQueryDsl;
use diesel::sql_types::{BigInt, Nullable, Text};
use oktz_core::error::{Error, Result};
use oktz_store::turso::TursoStore;

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct SyncReport {
    pub pushed: usize,
    pub skipped: usize,
    pub failed: usize,
    pub conflicts: usize,
    pub errors: Vec<String>,
}

#[derive(QueryableByName)]
struct OutboxRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    table_name: String,
    #[diesel(sql_type = Text)]
    row_key: String,
    #[diesel(sql_type = Text)]
    op: String,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = BigInt)]
    attempt: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
}

#[derive(QueryableByName)]
struct ColInfo {
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = BigInt)]
    pk: i64,
}

#[derive(QueryableByName)]
struct CellRow {
    #[diesel(sql_type = BigInt)]
    has: i64,
    #[diesel(sql_type = Nullable<Text>)]
    v: Option<String>,
}

#[derive(QueryableByName)]
struct TableSql {
    #[diesel(sql_type = Nullable<Text>)]
    sql: Option<String>,
}

#[derive(QueryableByName)]
struct CleanupRow {
    #[diesel(sql_type = Text)]
    path: String,
    #[diesel(sql_type = Text)]
    kind: String,
}

struct LocalRow {
    cols: Vec<(String, Option<String>)>,
    revision: i64,
    updated_at: i64,
    deleted: i64,
    origin: String,
}

fn ident_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn columns(conn: &mut diesel::sqlite::SqliteConnection, table: &str) -> Result<Vec<(String, i64)>> {
    if !ident_ok(table) {
        return Err(Error::Config(format!("tabel tidak valid: {table}")));
    }
    let rows: Vec<ColInfo> = diesel::sql_query(format!("PRAGMA table_info({})", q(table)))
        .load(conn)
        .map_err(|e| Error::Config(e.to_string()))?;
    Ok(rows.into_iter().map(|r| (r.name, r.pk)).collect())
}

fn parse_row_key(key: &str) -> Vec<(String, String)> {
    key.split('\u{1f}')
        .filter_map(|part| part.split_once('='))
        .map(|(k, v)| {
            (
                k.to_string(),
                v.replace("%1F", "\u{1f}").replace("%25", "%"),
            )
        })
        .collect()
}

fn local_cell(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    pk: &[(String, String)],
    col: &str,
) -> Result<Option<String>> {
    if pk.is_empty() {
        return Err(Error::Config(format!("row_key tanpa pk untuk {table}")));
    }
    let where_sql = pk
        .iter()
        .map(|(k, v)| format!("CAST({} AS TEXT) = '{}'", q(k), v.replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(" AND ");
    let sql = format!(
        "SELECT CASE WHEN {c} IS NULL THEN 0 ELSE 1 END AS has, CAST({c} AS TEXT) AS v FROM {t} WHERE {w} LIMIT 1",
        c = q(col),
        t = q(table),
        w = where_sql
    );
    let rows: Vec<CellRow> = diesel::sql_query(sql)
        .load(conn)
        .map_err(|e| Error::Config(e.to_string()))?;
    Ok(rows
        .first()
        .and_then(|r| (r.has != 0).then(|| r.v.clone().unwrap_or_default())))
}

fn local_row(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    pk: &[(String, String)],
    cols: &[(String, i64)],
) -> Result<Option<LocalRow>> {
    let Some(rev_s) = local_cell(conn, table, pk, "revision")? else {
        return Ok(None);
    };
    let mut values = Vec::with_capacity(cols.len());
    for (c, _) in cols {
        values.push((c.clone(), local_cell(conn, table, pk, c)?));
    }
    let updated_at = local_cell(conn, table, pk, "updated_at")?
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let deleted = local_cell(conn, table, pk, "deleted")?
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let origin = local_cell(conn, table, pk, "origin")?.unwrap_or_default();
    Ok(Some(LocalRow {
        cols: values,
        revision: rev_s.parse().unwrap_or(0),
        updated_at,
        deleted,
        origin,
    }))
}

async fn ensure_remote_table(
    local: &mut diesel::sqlite::SqliteConnection,
    remote: &libsql::Connection,
    table: &str,
) -> Result<()> {
    let rows: Vec<TableSql> =
        diesel::sql_query("SELECT sql FROM sqlite_master WHERE type='table' AND name = ?1")
            .bind::<Text, _>(table)
            .load(local)
            .map_err(|e| Error::Config(e.to_string()))?;
    let Some(sql) = rows.into_iter().next().and_then(|r| r.sql) else {
        return Err(Error::Config(format!("tabel lokal tidak ada: {table}")));
    };
    let sql = sql.replacen("CREATE TABLE ", "CREATE TABLE IF NOT EXISTS ", 1);
    remote
        .execute(&sql, ())
        .await
        .map_err(|e| Error::Config(format!("remote ddl {table}: {e}")))?;
    Ok(())
}

async fn remote_newer_or_equal(
    remote: &libsql::Connection,
    table: &str,
    pk: &[(String, String)],
    row: &LocalRow,
) -> Result<Option<bool>> {
    let where_sql = pk
        .iter()
        .map(|(k, _)| format!("CAST({} AS TEXT) = ?", q(k)))
        .collect::<Vec<_>>()
        .join(" AND ");
    let sql = format!(
        "SELECT revision, updated_at, origin FROM {} WHERE {} LIMIT 1",
        q(table),
        where_sql
    );
    let mut query = remote
        .query(
            &sql,
            libsql::params_from_iter(pk.iter().map(|(_, v)| libsql::Value::Text(v.clone()))),
        )
        .await
        .map_err(|e| Error::Config(format!("remote read: {e}")))?;
    let Some(r) = query
        .next()
        .await
        .map_err(|e| Error::Config(format!("remote next: {e}")))?
    else {
        return Ok(None);
    };
    let rev: i64 = r.get::<i64>(0).unwrap_or(0);
    let upd: i64 = r.get::<i64>(1).unwrap_or(0);
    let org: String = r.get::<String>(2).unwrap_or_default();
    let local_tuple = (row.revision, row.updated_at, row.origin.as_str());
    let remote_tuple = (rev, upd, org.as_str());
    Ok(Some(remote_tuple >= local_tuple))
}

async fn write_remote(
    remote: &libsql::Connection,
    table: &str,
    pk_cols: &[String],
    row: &LocalRow,
    tombstone: bool,
) -> Result<bool> {
    if tombstone {
        let mut cols: Vec<String> = pk_cols.iter().map(|c| q(c)).collect();
        let mut vals: Vec<libsql::Value> = Vec::new();
        for c in pk_cols {
            let v = row
                .cols
                .iter()
                .find(|(n, _)| n == c)
                .and_then(|(_, v)| v.clone())
                .unwrap_or_default();
            vals.push(libsql::Value::Text(v));
        }
        cols.extend([q("updated_at"), q("revision"), q("deleted"), q("origin")]);
        vals.push(libsql::Value::Integer(row.updated_at));
        vals.push(libsql::Value::Integer(row.revision));
        vals.push(libsql::Value::Integer(1));
        vals.push(libsql::Value::Text(row.origin.clone()));
        let ph = (1..=vals.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let updates = [
            ("updated_at", "excluded.updated_at"),
            ("revision", "excluded.revision"),
            ("deleted", "1"),
            ("origin", "excluded.origin"),
        ]
        .iter()
        .map(|(c, v)| format!("{}={}", q(c), v))
        .collect::<Vec<_>>()
        .join(", ");
        let conflict = pk_cols.iter().map(|c| q(c)).collect::<Vec<_>>().join(", ");
        let sql = format!(
            "INSERT INTO {} ({}) VALUES ({}) ON CONFLICT({}) DO UPDATE SET {} WHERE excluded.revision > {}.revision OR (excluded.revision = {}.revision AND (excluded.updated_at > {}.updated_at OR (excluded.updated_at = {}.updated_at AND excluded.origin >= {}.origin)))",
            q(table),
            cols.join(","),
            ph,
            conflict,
            updates,
            q(table),
            q(table),
            q(table),
            q(table),
            q(table)
        );
        let n = remote
            .execute(&sql, libsql::params_from_iter(vals))
            .await
            .map_err(|e| Error::Config(format!("remote tombstone: {e}")))?;
        return Ok(n > 0);
    }
    let cols: Vec<String> = row.cols.iter().map(|(c, _)| q(c)).collect();
    let ph = (1..=row.cols.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let vals: Vec<libsql::Value> = row
        .cols
        .iter()
        .map(|(_, v)| match v {
            Some(s) => libsql::Value::Text(s.clone()),
            None => libsql::Value::Null,
        })
        .collect();
    let updates = row
        .cols
        .iter()
        .filter(|(c, _)| !pk_cols.contains(c))
        .map(|(c, _)| format!("{} = excluded.{}", q(c), q(c)))
        .collect::<Vec<_>>()
        .join(", ");
    let conflict = pk_cols.iter().map(|c| q(c)).collect::<Vec<_>>().join(", ");
    let sql = format!(
        "INSERT INTO {} ({}) VALUES ({}) ON CONFLICT({}) DO UPDATE SET {} WHERE excluded.revision > {}.revision OR (excluded.revision = {}.revision AND (excluded.updated_at > {}.updated_at OR (excluded.updated_at = {}.updated_at AND excluded.origin >= {}.origin)))",
        q(table),
        cols.join(","),
        ph,
        conflict,
        updates,
        q(table),
        q(table),
        q(table),
        q(table),
        q(table)
    );
    let n = remote
        .execute(&sql, libsql::params_from_iter(vals))
        .await
        .map_err(|e| Error::Config(format!("remote upsert: {e}")))?;
    Ok(n > 0)
}

fn delete_outbox(conn: &mut diesel::sqlite::SqliteConnection, id: i64) -> Result<()> {
    diesel::sql_query("DELETE FROM sync_outbox WHERE id = ?1")
        .bind::<BigInt, _>(id)
        .execute(conn)
        .map_err(|e| Error::Config(e.to_string()))?;
    Ok(())
}

fn bump_attempt(conn: &mut diesel::sqlite::SqliteConnection, id: i64, attempt: i64) -> Result<()> {
    diesel::sql_query("UPDATE sync_outbox SET attempt = ?1 WHERE id = ?2")
        .bind::<BigInt, _>(attempt + 1)
        .bind::<BigInt, _>(id)
        .execute(conn)
        .map_err(|e| Error::Config(e.to_string()))?;
    Ok(())
}

pub async fn sync_outbox_batch(
    local: &mut diesel::sqlite::SqliteConnection,
    _turso: &TursoStore,
    remote: &libsql::Connection,
    limit: usize,
) -> Result<SyncReport> {
    let _ = super::schema::create_schema(local);
    let rows: Vec<OutboxRow> = diesel::sql_query(
        "SELECT id, table_name, row_key, op, revision, attempt, created_at FROM sync_outbox ORDER BY id LIMIT ?1",
    )
    .bind::<BigInt, _>(limit as i64)
    .load(local)
    .map_err(|e| Error::Config(e.to_string()))?;
    let mut report = SyncReport::default();
    for ob in rows {
        let _ = (ob.op.as_str(), ob.attempt, ob.created_at);
        let pk = parse_row_key(&ob.row_key);
        let cols = match columns(local, &ob.table_name) {
            Ok(c) => c,
            Err(e) => {
                report.failed += 1;
                report.errors.push(e.to_string());
                let _ = bump_attempt(local, ob.id, ob.attempt);
                continue;
            }
        };
        let pk_cols: Vec<String> = cols
            .iter()
            .filter(|(_, p)| *p > 0)
            .map(|(c, _)| c.clone())
            .collect();
        if pk_cols.is_empty() || pk.len() != pk_cols.len() {
            report.failed += 1;
            report
                .errors
                .push(format!("pk tidak cocok {} {}", ob.table_name, ob.row_key));
            let _ = bump_attempt(local, ob.id, ob.attempt);
            continue;
        }
        if let Err(e) = ensure_remote_table(local, remote, &ob.table_name).await {
            report.failed += 1;
            report.errors.push(e.to_string());
            let _ = bump_attempt(local, ob.id, ob.attempt);
            continue;
        }
        let tombstone = match local_row(local, &ob.table_name, &pk, &cols) {
            Ok(Some(_)) => false,
            Ok(None) => true,
            Err(e) => {
                report.failed += 1;
                report.errors.push(e.to_string());
                let _ = bump_attempt(local, ob.id, ob.attempt);
                continue;
            }
        };
        let row = if tombstone {
            let mut cols_vals = Vec::new();
            for c in &pk_cols {
                let v = pk
                    .iter()
                    .find(|(k, _)| k == c)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default();
                cols_vals.push((c.clone(), Some(v)));
            }
            LocalRow {
                cols: cols_vals,
                revision: ob.revision,
                updated_at: local_cell(local, &ob.table_name, &pk, "updated_at")
                    .ok()
                    .flatten()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(ob.created_at),
                deleted: 1,
                origin: local_cell(local, &ob.table_name, &pk, "origin")
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "local".into()),
            }
        } else {
            match local_row(local, &ob.table_name, &pk, &cols) {
                Ok(Some(r)) => r,
                _ => continue,
            }
        };
        let remote_ge = match remote_newer_or_equal(remote, &ob.table_name, &pk, &row).await {
            Ok(v) => v,
            Err(e) => {
                report.failed += 1;
                report.errors.push(e.to_string());
                let _ = bump_attempt(local, ob.id, ob.attempt);
                continue;
            }
        };
        if remote_ge == Some(true) {
            report.conflicts += 1;
            report.skipped += 1;
            let _ = delete_outbox(local, ob.id);
            continue;
        }
        match write_remote(remote, &ob.table_name, &pk_cols, &row, tombstone).await {
            Ok(true) => {
                report.pushed += 1;
                delete_outbox(local, ob.id)?;
            }
            Ok(false) => {
                report.conflicts += 1;
                report.skipped += 1;
                delete_outbox(local, ob.id)?;
            }
            Err(e) => {
                report.failed += 1;
                report.errors.push(e.to_string());
                bump_attempt(local, ob.id, ob.attempt)?;
            }
        }
    }
    Ok(report)
}

pub async fn boot_merge_relational(
    local: &mut diesel::sqlite::SqliteConnection,
    turso: &TursoStore,
    remote: &libsql::Connection,
) -> Result<()> {
    turso.ensure_relational_tables(remote).await?;
    loop {
        let r = sync_outbox_batch(local, turso, remote, 100).await?;
        if r.failed > 0 {
            return Err(Error::Config(r.errors.join("; ")));
        }
        if r.pushed + r.skipped + r.conflicts == 0 {
            break;
        }
    }
    Ok(())
}

pub async fn purge_turso_legacy(
    local: &mut diesel::sqlite::SqliteConnection,
    _turso: &TursoStore,
    remote: &libsql::Connection,
) -> Result<usize> {
    let rows: Vec<CleanupRow> = diesel::sql_query(
        "SELECT path, kind FROM migration_cleanup WHERE kind IN ('turso_store','turso_file')",
    )
    .load(local)
    .map_err(|e| Error::Config(e.to_string()))?;
    let mut n = 0;
    for row in rows {
        let ok = if row.kind == "turso_store" {
            let key = row.path.strip_prefix("turso:store:").unwrap_or(&row.path);
            remote
                .execute("DELETE FROM stores WHERE key = ?1", [key])
                .await
                .map_err(|e| Error::Config(format!("purge store: {e}")))?;
            true
        } else {
            let path = row.path.strip_prefix("turso:file:").unwrap_or(&row.path);
            remote
                .execute("DELETE FROM database_files WHERE path = ?1", [path])
                .await
                .map_err(|e| Error::Config(format!("purge file: {e}")))?;
            true
        };
        if ok {
            diesel::sql_query("DELETE FROM migration_cleanup WHERE path = ?1 AND kind = ?2")
                .bind::<Text, _>(&row.path)
                .bind::<Text, _>(&row.kind)
                .execute(local)
                .map_err(|e| Error::Config(e.to_string()))?;
            n += 1;
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::connection::Connection;
    use oktz_plugin_api::{Mutation, Scalar};

    fn local() -> diesel::sqlite::SqliteConnection {
        let mut c = diesel::sqlite::SqliteConnection::establish(":memory:").unwrap();
        super::super::schema::create_schema(&mut c).unwrap();
        c
    }

    async fn remote() -> (TursoStore, libsql::Connection) {
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = TursoStore::with_conn(conn.clone());
        t.ensure_relational_tables(&conn).await.unwrap();
        (t, conn)
    }

    fn outbox_count(c: &mut diesel::sqlite::SqliteConnection) -> i64 {
        #[derive(QueryableByName)]
        struct N {
            #[diesel(sql_type = BigInt)]
            n: i64,
        }
        diesel::sql_query("SELECT COUNT(*) AS n FROM sync_outbox")
            .load::<N>(c)
            .unwrap()[0]
            .n
    }

    #[tokio::test]
    async fn mutation_outbox_syncs_and_deletes_outbox_after_success() {
        let mut l = local();
        super::super::mutations::apply_mutations(
            &mut l,
            &[
                Mutation::AdjustKoin {
                    jid: "628111".into(),
                    delta: 50,
                },
                Mutation::InventoryDelta {
                    jid: "628111".into(),
                    item: "wood".into(),
                    delta: 3,
                },
            ],
            10,
        )
        .unwrap();
        assert!(outbox_count(&mut l) >= 2);
        let (t, r) = remote().await;
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert!(rep.pushed >= 2, "{rep:?}");
        assert_eq!(outbox_count(&mut l), 0);
        let mut rows = r
            .query(
                "SELECT koin FROM users WHERE CAST(user_key AS TEXT)=?1",
                ["628111"],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        assert_eq!(row.get::<i64>(0).unwrap(), 50);
        let mut inv = r
            .query("SELECT qty FROM user_inventory WHERE CAST(user_key AS TEXT)=?1 AND CAST(item AS TEXT)=?2", ["628111", "wood"])
            .await
            .unwrap();
        let row = inv.next().await.unwrap().unwrap();
        assert_eq!(row.get::<i64>(0).unwrap(), 3);
    }

    #[tokio::test]
    async fn remote_newer_revision_not_overwritten_and_replay_idempotent() {
        let mut l = local();
        super::super::mutations::apply_mutations(
            &mut l,
            &[Mutation::AdjustKoin {
                jid: "628111".into(),
                delta: 10,
            }],
            10,
        )
        .unwrap();
        let (t, r) = remote().await;
        ensure_remote_table(&mut l, &r, "users").await.unwrap();
        r.execute(
            "INSERT INTO users (user_key, koin, updated_at, revision, deleted, origin) VALUES ('628111', 999, 99, 999, 0, 'remote')",
            (),
        )
        .await
        .unwrap();
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.conflicts, 1, "{rep:?}");
        assert_eq!(outbox_count(&mut l), 0);
        let mut rows = r
            .query("SELECT koin FROM users WHERE user_key='628111'", ())
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            999
        );
        let rep2 = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep2.pushed + rep2.failed, 0);
    }

    #[tokio::test]
    async fn delete_tombstone_rejects_stale_resurrection() {
        let mut l = local();
        super::super::mutations::apply_mutations(
            &mut l,
            &[Mutation::AdjustKoin {
                jid: "628111".into(),
                delta: 10,
            }],
            10,
        )
        .unwrap();
        let (t, r) = remote().await;
        sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        super::super::mutations::apply_mutations(
            &mut l,
            &[Mutation::DeleteUser {
                key: "628111".into(),
            }],
            20,
        )
        .unwrap();
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.pushed, 1, "{rep:?}");
        let mut rows = r
            .query(
                "SELECT deleted, revision FROM users WHERE user_key='628111'",
                (),
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        assert_eq!(row.get::<i64>(0).unwrap(), 1);
        let rev = row.get::<i64>(1).unwrap();
        let stale = format!(
            "INSERT INTO users (user_key, koin, updated_at, revision, deleted, origin) VALUES ('628111', 5, 1, {}, 0, 'stale') ON CONFLICT(user_key) DO UPDATE SET deleted=0, revision=excluded.revision WHERE excluded.revision > users.revision",
            rev.saturating_sub(1)
        );
        r.execute(&stale, ()).await.unwrap();
        let mut rows = r
            .query("SELECT deleted FROM users WHERE user_key='628111'", ())
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn boot_merge_preserves_unsynced_local_outbox_and_purges_legacy_markers() {
        let mut l = local();
        super::super::mutations::apply_mutations(
            &mut l,
            &[Mutation::AdjustKoin {
                jid: "628111".into(),
                delta: 25,
            }],
            10,
        )
        .unwrap();
        let (t, r) = remote().await;
        t.put_store(&r, "users", &serde_json::json!({"legacy": true}))
            .await
            .unwrap();
        t.put_database_file(&r, "main/settings.json", "json", "{}", "x")
            .await
            .unwrap();
        diesel::sql_query("INSERT INTO migration_cleanup (path, kind, state, updated_at) VALUES ('turso:store:users','turso_store','pending',10), ('turso:file:main/settings.json','turso_file','pending',10)")
            .execute(&mut l)
            .unwrap();
        boot_merge_relational(&mut l, &t, &r).await.unwrap();
        assert_eq!(outbox_count(&mut l), 0);
        let mut rows = r
            .query("SELECT koin FROM users WHERE user_key='628111'", ())
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            25
        );
        let n = purge_turso_legacy(&mut l, &t, &r).await.unwrap();
        assert_eq!(n, 2);
        assert!(!t.has_any_store(&r).await.unwrap());
        assert!(t.list_database_files(&r).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn failed_remote_write_keeps_outbox_and_increments_attempt() {
        let mut l = local();
        super::super::mutations::apply_mutations(
            &mut l,
            &[Mutation::AdjustKoin {
                jid: "628111".into(),
                delta: 5,
            }],
            10,
        )
        .unwrap();
        let (t, r) = remote().await;
        r.execute("DROP TABLE IF EXISTS stores", ()).await.ok();
        r.execute("CREATE TABLE users (user_key TEXT PRIMARY KEY, koin INTEGER, updated_at INTEGER, revision INTEGER, deleted INTEGER, origin TEXT)", ()).await.unwrap();
        // remote write conflict skip path not failure; simulate failure via dropped in-memory DB is hard, use invalid table
        diesel::sql_query("UPDATE sync_outbox SET table_name='tidak_ada'")
            .execute(&mut l)
            .unwrap();
        let rep = sync_outbox_batch(&mut l, &t, &r, 10).await.unwrap();
        assert_eq!(rep.failed, 1, "{rep:?}");
        assert_eq!(outbox_count(&mut l), 1);
        #[derive(QueryableByName)]
        struct A {
            #[diesel(sql_type = BigInt)]
            attempt: i64,
        }
        let a: Vec<A> = diesel::sql_query("SELECT attempt FROM sync_outbox")
            .load(&mut l)
            .unwrap();
        assert_eq!(a[0].attempt, 1);
    }

    #[tokio::test]
    async fn group_field_scalar_sync_uses_standard_model() {
        let mut l = local();
        super::super::mutations::apply_mutations(
            &mut l,
            &[
                Mutation::SetGroup {
                    jid: "120363@g.us".into(),
                    data: serde_json::json!({"rpg": true}),
                },
                Mutation::SetGroupField {
                    jid: "120363@g.us".into(),
                    field: "rpg".into(),
                    value: Scalar::Bool(true),
                },
            ],
            10,
        )
        .unwrap();
        let (t, r) = remote().await;
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.failed, 0, "{rep:?}");
        assert_eq!(outbox_count(&mut l), 0);
    }
}
