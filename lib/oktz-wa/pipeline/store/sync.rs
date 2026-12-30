//! Sinkronisasi baris relasional ke Turso lewat outbox lokal.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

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

fn merge_report(dst: &mut SyncReport, src: SyncReport) {
    dst.pushed += src.pushed;
    dst.skipped += src.skipped;
    dst.failed += src.failed;
    dst.conflicts += src.conflicts;
    dst.errors.extend(src.errors);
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
struct ColDef {
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    ty: Option<String>,
    #[diesel(sql_type = BigInt)]
    nn: i64,
    #[diesel(sql_type = Nullable<Text>)]
    dflt: Option<String>,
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

#[derive(QueryableByName)]
struct MetaIntRow {
    #[diesel(sql_type = Nullable<BigInt>)]
    n: Option<i64>,
}

struct LocalRow {
    cols: Vec<(String, Option<String>)>,
    revision: i64,
    updated_at: i64,
    origin: String,
}

/// FK ke tabel yang PK-nya surrogate (id AUTOINCREMENT) tapi punya UNIQUE
/// natural key, mis. github_watch_channels.watch_id -> github_watches(id)
/// dengan UNIQUE(repo, chat_jid). Id lokal dan remote boleh beda untuk baris
/// yang sama, jadi FK diterjemahkan lewat natural key saat sync.
#[derive(Clone)]
pub(super) struct FkRef {
    pub(super) col: String,
    pub(super) ref_table: String,
    pub(super) ref_pk: String,
    pub(super) ref_unique: Vec<String>,
}

struct FkNatural {
    col: String,
    ref_table: String,
    ref_pk: String,
    pairs: Vec<(String, String)>,
}

struct TableMeta {
    name: String,
    cols: Vec<String>,
    pk_cols: Vec<String>,
    /// Identitas sync: UNIQUE natural key bila ada, selain itu PK. Tabel
    /// ber-id AUTOINCREMENT + UNIQUE (github_watches, github_watch_channels,
    /// notif_schedules) identitasnya natural key, id-nya lokal saja.
    identity_cols: Vec<String>,
    fk_refs: Vec<FkRef>,
    ddl: Option<String>,
}

struct PreparedItem {
    id: i64,
    ob_revision: i64,
    table_name: String,
    identity: Vec<(String, String)>,
    identity_cols: Vec<String>,
    /// PK surrogate yang tidak ikut dikirim (remote pakai id-nya sendiri).
    surrogate_pk: Option<String>,
    fk_natural: Vec<FkNatural>,
    row: LocalRow,
    tombstone: bool,
    tombstone_cols: Vec<(String, libsql::Value)>,
}

struct PreparedBatch {
    items: Vec<PreparedItem>,
    table_sql: HashMap<String, String>,
}

struct Ack {
    id: i64,
    revision: i64,
    bump: bool,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn lock_local(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
) -> MutexGuard<'_, diesel::sqlite::SqliteConnection> {
    local.lock().unwrap_or_else(|e| e.into_inner())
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

#[derive(QueryableByName)]
struct IndexRow {
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = BigInt)]
    uniq: i64,
    #[diesel(sql_type = Text)]
    origin: String,
    #[diesel(sql_type = BigInt)]
    partial: i64,
}

#[derive(QueryableByName)]
struct IndexColRow {
    #[diesel(sql_type = Nullable<Text>)]
    name: Option<String>,
}

/// UNIQUE constraint dari DDL (origin 'u'), bukan PK dan bukan index biasa.
pub(super) fn unique_keys(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
) -> Result<Vec<Vec<String>>> {
    let indexes: Vec<IndexRow> = diesel::sql_query(
        "SELECT name, \"unique\" AS uniq, origin, partial FROM pragma_index_list(?1)",
    )
    .bind::<Text, _>(table)
    .load(conn)
    .map_err(|e| Error::Config(e.to_string()))?;
    let mut out = Vec::new();
    for idx in indexes {
        if idx.uniq == 0 || idx.origin != "u" || idx.partial != 0 {
            continue;
        }
        let cols: Vec<IndexColRow> =
            diesel::sql_query("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
                .bind::<Text, _>(&idx.name)
                .load(conn)
                .map_err(|e| Error::Config(e.to_string()))?;
        let names: Option<Vec<String>> = cols.into_iter().map(|c| c.name).collect();
        if let Some(names) = names.filter(|n| !n.is_empty()) {
            out.push(names);
        }
    }
    out.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
    Ok(out)
}

fn identity_cols(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    pk_cols: &[String],
) -> Result<Vec<String>> {
    Ok(unique_keys(conn, table)?
        .into_iter()
        .next()
        .unwrap_or_else(|| pk_cols.to_vec()))
}

#[derive(QueryableByName)]
struct FkRow {
    #[diesel(sql_type = Text)]
    ref_table: String,
    #[diesel(sql_type = Text)]
    from_col: String,
    #[diesel(sql_type = Nullable<Text>)]
    to_col: Option<String>,
}

pub(super) fn fk_refs(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
) -> Result<Vec<FkRef>> {
    let rows: Vec<FkRow> = diesel::sql_query(
        "SELECT \"table\" AS ref_table, \"from\" AS from_col, \"to\" AS to_col \
         FROM pragma_foreign_key_list(?1)",
    )
    .bind::<Text, _>(table)
    .load(conn)
    .map_err(|e| Error::Config(e.to_string()))?;
    let mut out = Vec::new();
    for row in rows {
        let ref_cols = columns(conn, &row.ref_table)?;
        let ref_pk: Vec<String> = ref_cols
            .iter()
            .filter(|(_, p)| *p > 0)
            .map(|(c, _)| c.clone())
            .collect();
        if ref_pk.len() != 1 {
            continue;
        }
        if row.to_col.as_deref().is_some_and(|to| to != ref_pk[0]) {
            continue;
        }
        let Some(ref_unique) = unique_keys(conn, &row.ref_table)?.into_iter().next() else {
            continue;
        };
        out.push(FkRef {
            col: row.from_col,
            ref_table: row.ref_table,
            ref_pk: ref_pk[0].clone(),
            ref_unique,
        });
    }
    Ok(out)
}

fn tombstone_fill_columns(
    conn: &mut diesel::sqlite::SqliteConnection,
    table: &str,
    pk_cols: &[String],
) -> Result<Vec<(String, libsql::Value)>> {
    let defs: Vec<ColDef> = diesel::sql_query(
        "SELECT name, \"type\" AS ty, \"notnull\" AS nn, dflt_value AS dflt FROM pragma_table_info(?1)",
    )
    .bind::<Text, _>(table)
    .load(conn)
    .map_err(|e| Error::Config(e.to_string()))?;
    let mut out = Vec::new();
    for def in defs {
        if def.nn == 0
            || def.dflt.is_some()
            || pk_cols.contains(&def.name)
            || matches!(
                def.name.as_str(),
                "updated_at" | "revision" | "deleted" | "origin"
            )
        {
            continue;
        }
        let ty = def.ty.unwrap_or_default().to_ascii_uppercase();
        let value = if table == "settings_typed" && def.name == "kind" {
            libsql::Value::Text("null".into())
        } else if ty.contains("INT") {
            libsql::Value::Integer(0)
        } else if ty.contains("REAL") || ty.contains("FLOA") || ty.contains("DOUB") {
            libsql::Value::Real(0.0)
        } else if ty.contains("BLOB") {
            libsql::Value::Blob(Vec::new())
        } else {
            libsql::Value::Text(String::new())
        };
        out.push((def.name, value));
    }
    Ok(out)
}

pub(super) fn parse_row_key(key: &str) -> Vec<(String, String)> {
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
    let origin = local_cell(conn, table, pk, "origin")?.unwrap_or_default();
    Ok(Some(LocalRow {
        cols: values,
        revision: rev_s.parse().unwrap_or(0),
        updated_at,
        origin,
    }))
}

fn table_ddl(conn: &mut diesel::sqlite::SqliteConnection, table: &str) -> Result<Option<String>> {
    let rows: Vec<TableSql> =
        diesel::sql_query("SELECT sql FROM sqlite_master WHERE type='table' AND name = ?1")
            .bind::<Text, _>(table)
            .load(conn)
            .map_err(|e| Error::Config(e.to_string()))?;
    Ok(rows.into_iter().next().and_then(|r| r.sql))
}

fn remote_ddl(local: &mut diesel::sqlite::SqliteConnection, table: &str) -> Result<Option<String>> {
    Ok(table_ddl(local, table)?
        .map(|sql| sql.replacen("CREATE TABLE ", "CREATE TABLE IF NOT EXISTS ", 1)))
}

#[cfg(test)]
async fn ensure_remote_table(
    local: &mut diesel::sqlite::SqliteConnection,
    remote: &libsql::Connection,
    table: &str,
) -> Result<()> {
    let Some(sql) = remote_ddl(local, table)? else {
        return Err(Error::Config(format!("tabel lokal tidak ada: {table}")));
    };
    ensure_remote_ddl(remote, &sql).await
}

async fn ensure_remote_ddl(remote: &libsql::Connection, sql: &str) -> Result<()> {
    remote
        .execute(sql, ())
        .await
        .map_err(|e| Error::Config(format!("remote ddl: {e}")))?;
    Ok(())
}

async fn remote_newer_or_equal(
    remote: &libsql::Connection,
    table: &str,
    identity: &[(String, String)],
    row: &LocalRow,
) -> Result<Option<bool>> {
    let where_sql = identity
        .iter()
        .map(|(k, _)| format!("CAST({} AS TEXT) = ?", q(k)))
        .collect::<Vec<_>>()
        .join(" AND ");
    let sql = format!(
        "SELECT revision, updated_at, origin FROM {} WHERE {} LIMIT 1",
        q(table),
        where_sql
    );
    let params: Vec<libsql::Value> = identity
        .iter()
        .map(|pair| libsql::Value::Text(pair.1.clone()))
        .collect();
    let mut query = remote
        .query(&sql, libsql::params_from_iter(params))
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

#[allow(clippy::too_many_arguments)]
async fn write_remote(
    remote: &libsql::Connection,
    table: &str,
    identity_cols: &[String],
    surrogate_pk: Option<&str>,
    row: &LocalRow,
    tombstone: bool,
    tombstone_cols: &[(String, libsql::Value)],
    remote_exists: bool,
) -> Result<bool> {
    if tombstone {
        let where_sql = identity_cols
            .iter()
            .enumerate()
            .map(|(i, c)| format!("CAST({} AS TEXT) = ?{}", q(c), i + 4))
            .collect::<Vec<_>>()
            .join(" AND ");
        if remote_exists {
            let update_sql = format!(
                "UPDATE {} SET updated_at = ?1, revision = ?2, deleted = 1, origin = ?3 WHERE {} AND (revision < ?2 OR (revision = ?2 AND (updated_at < ?1 OR (updated_at = ?1 AND origin <= ?3))))",
                q(table),
                where_sql
            );
            let mut vals = vec![
                libsql::Value::Integer(row.updated_at),
                libsql::Value::Integer(row.revision),
                libsql::Value::Text(row.origin.clone()),
            ];
            for c in identity_cols {
                let v = row
                    .cols
                    .iter()
                    .find(|(n, _)| n == c)
                    .and_then(|(_, v)| v.clone())
                    .unwrap_or_default();
                vals.push(libsql::Value::Text(v));
            }
            let n = remote
                .execute(&update_sql, libsql::params_from_iter(vals))
                .await
                .map_err(|e| Error::Config(format!("remote tombstone: {e}")))?;
            return Ok(n > 0);
        }
        let mut cols: Vec<String> = identity_cols.iter().map(|c| q(c)).collect();
        let mut vals: Vec<libsql::Value> = Vec::new();
        for c in identity_cols {
            let v = row
                .cols
                .iter()
                .find(|(n, _)| n == c)
                .and_then(|(_, v)| v.clone())
                .unwrap_or_default();
            vals.push(libsql::Value::Text(v));
        }
        for (name, value) in tombstone_cols {
            if identity_cols.contains(name) || surrogate_pk == Some(name.as_str()) {
                continue;
            }
            cols.push(q(name));
            vals.push(value.clone());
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
        let conflict = identity_cols
            .iter()
            .map(|c| q(c))
            .collect::<Vec<_>>()
            .join(", ");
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
        let n = match remote.execute(&sql, libsql::params_from_iter(vals)).await {
            Ok(n) => n,
            Err(e) if e.to_string().contains("SQLITE_CONSTRAINT") => return Ok(true),
            Err(e) => return Err(Error::Config(format!("remote tombstone: {e}"))),
        };
        return Ok(n > 0);
    }
    let send_cols: Vec<&(String, Option<String>)> = row
        .cols
        .iter()
        .filter(|(c, _)| surrogate_pk != Some(c.as_str()))
        .collect();
    let cols: Vec<String> = send_cols.iter().map(|(c, _)| q(c)).collect();
    let ph = (1..=send_cols.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let vals: Vec<libsql::Value> = send_cols
        .iter()
        .map(|(_, v)| match v {
            Some(s) => libsql::Value::Text(s.clone()),
            None => libsql::Value::Null,
        })
        .collect();
    let updates = send_cols
        .iter()
        .filter(|(c, _)| !identity_cols.contains(c))
        .map(|(c, _)| format!("{} = excluded.{}", q(c), q(c)))
        .collect::<Vec<_>>()
        .join(", ");
    let conflict = identity_cols
        .iter()
        .map(|c| q(c))
        .collect::<Vec<_>>()
        .join(", ");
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

fn bump_attempt(conn: &mut diesel::sqlite::SqliteConnection, id: i64, attempt: i64) -> Result<()> {
    diesel::sql_query("UPDATE sync_outbox SET attempt = ?1 WHERE id = ?2")
        .bind::<BigInt, _>(attempt + 1)
        .bind::<BigInt, _>(id)
        .execute(conn)
        .map_err(|e| Error::Config(e.to_string()))?;
    Ok(())
}

fn delete_outbox_rev(conn: &mut diesel::sqlite::SqliteConnection, id: i64, rev: i64) -> Result<()> {
    diesel::sql_query("DELETE FROM sync_outbox WHERE id = ?1 AND revision = ?2")
        .bind::<BigInt, _>(id)
        .bind::<BigInt, _>(rev)
        .execute(conn)
        .map_err(|e| Error::Config(e.to_string()))?;
    Ok(())
}

fn bump_attempt_rev(conn: &mut diesel::sqlite::SqliteConnection, id: i64, rev: i64) -> Result<()> {
    diesel::sql_query(
        "UPDATE sync_outbox SET attempt = attempt + 1 WHERE id = ?1 AND revision = ?2",
    )
    .bind::<BigInt, _>(id)
    .bind::<BigInt, _>(rev)
    .execute(conn)
    .map_err(|e| Error::Config(e.to_string()))?;
    Ok(())
}

fn prepare_outbox_batch(
    local: &mut diesel::sqlite::SqliteConnection,
    limit: usize,
    report: &mut SyncReport,
) -> Result<PreparedBatch> {
    let rows: Vec<OutboxRow> = diesel::sql_query(
        "SELECT id, table_name, row_key, op, revision, attempt, created_at FROM sync_outbox ORDER BY id LIMIT ?1",
    )
    .bind::<BigInt, _>(limit as i64)
    .load(local)
    .map_err(|e| Error::Config(e.to_string()))?;
    // table -> (cols, pk_cols, identity_cols, fk_refs)
    type PreparedMeta = (Vec<(String, i64)>, Vec<String>, Vec<String>, Vec<FkRef>);
    let mut meta_cache: HashMap<String, PreparedMeta> = HashMap::new();
    let mut tombstone_cache: HashMap<String, Vec<(String, libsql::Value)>> = HashMap::new();
    let mut table_sql = HashMap::new();
    let mut items = Vec::with_capacity(rows.len());
    for ob in rows {
        let _ = (ob.op.as_str(), ob.attempt);
        let pairs = parse_row_key(&ob.row_key);
        if !meta_cache.contains_key(&ob.table_name) {
            let meta = (|| -> Result<_> {
                let cols = columns(local, &ob.table_name)?;
                let pk_cols: Vec<String> = cols
                    .iter()
                    .filter(|(_, p)| *p > 0)
                    .map(|(c, _)| c.clone())
                    .collect();
                let identity = identity_cols(local, &ob.table_name, &pk_cols)?;
                let fks = fk_refs(local, &ob.table_name)?;
                Ok((cols, pk_cols, identity, fks))
            })();
            match meta {
                Ok(m) => {
                    meta_cache.insert(ob.table_name.clone(), m);
                }
                Err(e) => {
                    report.failed += 1;
                    report.errors.push(e.to_string());
                    let _ = bump_attempt(local, ob.id, ob.attempt);
                    continue;
                }
            }
        }
        let (cols, pk_cols, table_identity, fks) = meta_cache.get(&ob.table_name).unwrap().clone();
        // row_key baru memakai identity (natural key); row_key lama memakai
        // PK (id=..). Keduanya diterima, pasangan ekstra (repo/chat_jid pada
        // channel) dipakai untuk terjemahan FK.
        let pick = |want: &[String]| -> Option<Vec<(String, String)>> {
            want.iter()
                .map(|c| {
                    pairs
                        .iter()
                        .find(|(k, _)| k == c)
                        .map(|(_, v)| (c.clone(), v.clone()))
                })
                .collect()
        };
        // Legacy row_key id= pada tabel natural-key: id lokal tidak boleh
        // jadi identitas remote (bisa menunjuk baris lain di Turso).
        // Baris lokal masih ada -> identity diturunkan dari kolomnya.
        // Baris sudah hilang -> natural key tidak diketahui, entri dibuang.
        let mut legacy_pk: Option<Vec<(String, String)>> = None;
        let (mut identity_cols_item, mut identity) = match pick(&table_identity) {
            Some(id) if !table_identity.is_empty() => (table_identity.clone(), id),
            _ => match pick(&pk_cols) {
                Some(id) if !pk_cols.is_empty() && table_identity == pk_cols => {
                    (pk_cols.clone(), id)
                }
                Some(id) if !pk_cols.is_empty() => {
                    legacy_pk = Some(id);
                    (table_identity.clone(), Vec::new())
                }
                _ => {
                    report.failed += 1;
                    report
                        .errors
                        .push(format!("pk tidak cocok {} {}", ob.table_name, ob.row_key));
                    let _ = bump_attempt(local, ob.id, ob.attempt);
                    continue;
                }
            },
        };
        if !table_sql.contains_key(&ob.table_name) {
            match remote_ddl(local, &ob.table_name) {
                Ok(Some(sql)) => {
                    table_sql.insert(ob.table_name.clone(), sql);
                }
                Ok(None) => {
                    report.failed += 1;
                    report
                        .errors
                        .push(format!("tabel lokal tidak ada: {}", ob.table_name));
                    let _ = bump_attempt(local, ob.id, ob.attempt);
                    continue;
                }
                Err(e) => {
                    report.failed += 1;
                    report.errors.push(e.to_string());
                    let _ = bump_attempt(local, ob.id, ob.attempt);
                    continue;
                }
            }
        }
        let lookup = legacy_pk.clone().unwrap_or_else(|| identity.clone());
        let (row, tombstone, tombstone_cols) =
            match local_row(local, &ob.table_name, &lookup, &cols) {
                Ok(Some(r)) => {
                    if legacy_pk.is_some() {
                        identity = table_identity
                            .iter()
                            .map(|c| {
                                let v = r
                                    .cols
                                    .iter()
                                    .find(|(n, _)| n == c)
                                    .and_then(|(_, v)| v.clone())
                                    .unwrap_or_default();
                                (c.clone(), v)
                            })
                            .collect();
                        identity_cols_item = table_identity.clone();
                    }
                    (r, false, Vec::new())
                }
                Ok(None) if legacy_pk.is_some() => {
                    tracing::warn!(
                        table = %ob.table_name,
                        row_key = %ob.row_key,
                        "[turso] outbox legacy id= tanpa natural key dibuang"
                    );
                    report.skipped += 1;
                    let _ = delete_outbox_rev(local, ob.id, ob.revision);
                    continue;
                }
                Ok(None) => {
                    let fill = match tombstone_cache.get(&ob.table_name) {
                        Some(v) => v.clone(),
                        None => {
                            let mut skip = pk_cols.clone();
                            skip.extend(table_identity.iter().cloned());
                            let v = match tombstone_fill_columns(local, &ob.table_name, &skip) {
                                Ok(v) => v,
                                Err(e) => {
                                    report.failed += 1;
                                    report.errors.push(e.to_string());
                                    let _ = bump_attempt(local, ob.id, ob.attempt);
                                    continue;
                                }
                            };
                            tombstone_cache.insert(ob.table_name.clone(), v.clone());
                            v
                        }
                    };
                    let cols_vals = identity
                        .iter()
                        .map(|(c, v)| (c.clone(), Some(v.clone())))
                        .collect();
                    (
                        LocalRow {
                            cols: cols_vals,
                            revision: ob.revision,
                            updated_at: ob.created_at,
                            origin: "local".into(),
                        },
                        true,
                        fill,
                    )
                }
                Err(e) => {
                    report.failed += 1;
                    report.errors.push(e.to_string());
                    let _ = bump_attempt(local, ob.id, ob.attempt);
                    continue;
                }
            };
        // Natural key FK: dari pasangan ekstra row_key, atau lookup lokal
        // lewat nilai FK baris ini. Watch yang sudah terhapus lokal hanya
        // bisa dari row_key (channel tombstone).
        let mut fk_natural = Vec::new();
        for fk in &fks {
            let extra: Option<Vec<(String, String)>> = fk
                .ref_unique
                .iter()
                .map(|c| {
                    pairs
                        .iter()
                        .find(|(k, _)| k == c)
                        .map(|(_, v)| (c.clone(), v.clone()))
                })
                .collect();
            let natural = match extra {
                Some(n) => Some(n),
                None => {
                    let fk_val = row
                        .cols
                        .iter()
                        .find(|(n, _)| n == &fk.col)
                        .and_then(|(_, v)| v.clone());
                    match fk_val {
                        Some(v) => {
                            let mut nat = Vec::new();
                            let mut ok = true;
                            for c in &fk.ref_unique {
                                match local_cell(
                                    local,
                                    &fk.ref_table,
                                    &[(fk.ref_pk.clone(), v.clone())],
                                    c,
                                ) {
                                    Ok(Some(val)) => nat.push((c.clone(), val)),
                                    _ => {
                                        ok = false;
                                        break;
                                    }
                                }
                            }
                            ok.then_some(nat)
                        }
                        None => None,
                    }
                }
            };
            if let Some(pairs) = natural {
                fk_natural.push(FkNatural {
                    col: fk.col.clone(),
                    ref_table: fk.ref_table.clone(),
                    ref_pk: fk.ref_pk.clone(),
                    pairs,
                });
            }
        }
        let surrogate_pk = if identity_cols_item != pk_cols && pk_cols.len() == 1 {
            Some(pk_cols[0].clone())
        } else {
            None
        };
        items.push(PreparedItem {
            id: ob.id,
            ob_revision: ob.revision,
            table_name: ob.table_name,
            identity,
            identity_cols: identity_cols_item,
            surrogate_pk,
            fk_natural,
            row,
            tombstone,
            tombstone_cols,
        });
    }
    Ok(PreparedBatch { items, table_sql })
}

/// Ganti nilai FK surrogate lokal dengan id remote untuk natural key yang
/// sama. False = baris referensi belum ada di remote (retry nanti).
async fn translate_fk_remote(remote: &libsql::Connection, item: &mut PreparedItem) -> Result<bool> {
    for fk in &item.fk_natural {
        let where_sql = fk
            .pairs
            .iter()
            .map(|(k, _)| format!("CAST({} AS TEXT) = ?", q(k)))
            .collect::<Vec<_>>()
            .join(" AND ");
        let sql = format!(
            "SELECT {} FROM {} WHERE {} LIMIT 1",
            q(&fk.ref_pk),
            q(&fk.ref_table),
            where_sql
        );
        let params: Vec<libsql::Value> = fk
            .pairs
            .iter()
            .map(|(_, v)| libsql::Value::Text(v.clone()))
            .collect();
        let mut query = remote
            .query(&sql, libsql::params_from_iter(params))
            .await
            .map_err(|e| Error::Config(format!("remote fk {}: {e}", fk.ref_table)))?;
        let Some(row) = query
            .next()
            .await
            .map_err(|e| Error::Config(format!("remote fk next {}: {e}", fk.ref_table)))?
        else {
            return Ok(false);
        };
        let remote_id = value_text(
            &row.get_value(0)
                .map_err(|e| Error::Config(format!("remote fk value {}: {e}", fk.ref_table)))?,
        );
        for (name, value) in item.row.cols.iter_mut() {
            if name == &fk.col {
                *value = Some(remote_id.clone());
            }
        }
        for (name, value) in item.identity.iter_mut() {
            if name == &fk.col {
                *value = remote_id.clone();
            }
        }
    }
    Ok(true)
}

async fn process_prepared(
    batch: PreparedBatch,
    remote: &libsql::Connection,
) -> (Vec<Ack>, SyncReport) {
    let mut report = SyncReport::default();
    let mut acks = Vec::new();
    let mut ensured: HashSet<String> = HashSet::new();
    let mut failed_tables: HashSet<String> = HashSet::new();
    // Baris referensi (watch) sebelum baris FK (channel), stabil per grup.
    let mut items = batch.items;
    items.sort_by_key(|item| !item.fk_natural.is_empty());
    for mut item in items {
        let table_owned = item.table_name.clone();
        let table = &table_owned;
        if failed_tables.contains(table) {
            report.failed += 1;
            acks.push(Ack {
                id: item.id,
                revision: item.ob_revision,
                bump: true,
            });
            continue;
        }
        if !ensured.contains(table) {
            let Some(sql) = batch.table_sql.get(table).cloned() else {
                report.failed += 1;
                report
                    .errors
                    .push(format!("tabel lokal tidak ada: {table}"));
                acks.push(Ack {
                    id: item.id,
                    revision: item.ob_revision,
                    bump: true,
                });
                continue;
            };
            if let Err(e) = ensure_remote_ddl(remote, &sql).await {
                report.failed += 1;
                report.errors.push(e.to_string());
                failed_tables.insert(table.clone());
                acks.push(Ack {
                    id: item.id,
                    revision: item.ob_revision,
                    bump: true,
                });
                continue;
            }
            ensured.insert(table.clone());
        }
        match translate_fk_remote(remote, &mut item).await {
            Ok(true) => {}
            Ok(false) => {
                report.failed += 1;
                report
                    .errors
                    .push(format!("fk {table} belum ada di remote"));
                acks.push(Ack {
                    id: item.id,
                    revision: item.ob_revision,
                    bump: true,
                });
                continue;
            }
            Err(e) => {
                report.failed += 1;
                report.errors.push(e.to_string());
                acks.push(Ack {
                    id: item.id,
                    revision: item.ob_revision,
                    bump: true,
                });
                continue;
            }
        }
        let remote_ge = match remote_newer_or_equal(remote, table, &item.identity, &item.row).await
        {
            Ok(v) => v,
            Err(e) => {
                report.failed += 1;
                report.errors.push(e.to_string());
                acks.push(Ack {
                    id: item.id,
                    revision: item.ob_revision,
                    bump: true,
                });
                continue;
            }
        };
        if remote_ge == Some(true) {
            report.conflicts += 1;
            report.skipped += 1;
            acks.push(Ack {
                id: item.id,
                revision: item.ob_revision,
                bump: false,
            });
            continue;
        }
        let remote_exists = remote_ge.is_some();
        match write_remote(
            remote,
            table,
            &item.identity_cols,
            item.surrogate_pk.as_deref(),
            &item.row,
            item.tombstone,
            &item.tombstone_cols,
            remote_exists,
        )
        .await
        {
            Ok(true) => {
                report.pushed += 1;
                acks.push(Ack {
                    id: item.id,
                    revision: item.ob_revision,
                    bump: false,
                });
            }
            Ok(false) => {
                report.conflicts += 1;
                report.skipped += 1;
                acks.push(Ack {
                    id: item.id,
                    revision: item.ob_revision,
                    bump: false,
                });
            }
            Err(e) => {
                report.failed += 1;
                report.errors.push(e.to_string());
                acks.push(Ack {
                    id: item.id,
                    revision: item.ob_revision,
                    bump: true,
                });
            }
        }
    }
    (acks, report)
}

fn apply_acks(local: &mut diesel::sqlite::SqliteConnection, acks: Vec<Ack>) -> Result<()> {
    for ack in acks {
        if ack.bump {
            bump_attempt_rev(local, ack.id, ack.revision)?;
        } else {
            delete_outbox_rev(local, ack.id, ack.revision)?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub async fn sync_outbox_batch(
    local: &mut diesel::sqlite::SqliteConnection,
    _turso: &TursoStore,
    remote: &libsql::Connection,
    limit: usize,
) -> Result<SyncReport> {
    let _ = super::schema::create_schema(local);
    let mut report = SyncReport::default();
    let batch = prepare_outbox_batch(local, limit, &mut report)?;
    let (acks, net) = process_prepared(batch, remote).await;
    merge_report(&mut report, net);
    apply_acks(local, acks)?;
    Ok(report)
}

fn prepare_shared(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
    limit: usize,
    report: &mut SyncReport,
) -> Result<PreparedBatch> {
    let mut conn = lock_local(local);
    prepare_outbox_batch(&mut conn, limit, report)
}

fn apply_acks_shared(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
    acks: Vec<Ack>,
) -> Result<()> {
    let mut conn = lock_local(local);
    apply_acks(&mut conn, acks)
}

pub async fn sync_outbox_batch_shared(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
    _turso: &TursoStore,
    remote: &libsql::Connection,
    limit: usize,
) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    let batch = prepare_shared(local, limit, &mut report)?;
    let (acks, net) = process_prepared(batch, remote).await;
    merge_report(&mut report, net);
    apply_acks_shared(local, acks)?;
    Ok(report)
}

fn meta_int(conn: &mut diesel::sqlite::SqliteConnection, key: &str) -> Result<Option<i64>> {
    let rows: Vec<MetaIntRow> =
        diesel::sql_query("SELECT value_int AS n FROM sync_meta WHERE \"key\" = ?1")
            .bind::<Text, _>(key)
            .load(conn)
            .map_err(|e| Error::Config(e.to_string()))?;
    Ok(rows.into_iter().next().and_then(|r| r.n))
}

fn set_meta_int(conn: &mut diesel::sqlite::SqliteConnection, key: &str, value: i64) -> Result<()> {
    diesel::sql_query(
        "INSERT INTO sync_meta (\"key\", value_int, value_text) VALUES (?1, ?2, NULL)
         ON CONFLICT(\"key\") DO UPDATE SET value_int = excluded.value_int",
    )
    .bind::<Text, _>(key)
    .bind::<BigInt, _>(value)
    .execute(conn)
    .map_err(|e| Error::Config(e.to_string()))?;
    Ok(())
}

fn bump_next_revision(conn: &mut diesel::sqlite::SqliteConnection, seen: i64) -> Result<()> {
    let current = meta_int(conn, "next_revision")?.unwrap_or(0);
    if seen > current {
        set_meta_int(conn, "next_revision", seen)?;
    }
    Ok(())
}

fn seed_outbox_once_conn(conn: &mut diesel::sqlite::SqliteConnection, now: i64) -> Result<()> {
    if meta_int(conn, "turso_seed")? == Some(1) {
        return Ok(());
    }
    let mut max_rev = meta_int(conn, "next_revision")?.unwrap_or(0);
    diesel::sql_query("BEGIN IMMEDIATE")
        .execute(conn)
        .map_err(|e| Error::Config(e.to_string()))?;
    let res = (|| -> Result<()> {
        for (table, _) in super::schema::SYNCED_TABLES {
            let cols = columns(conn, table)?;
            let pk_cols: Vec<String> = cols
                .iter()
                .filter(|(_, p)| *p > 0)
                .map(|(c, _)| c.clone())
                .collect();
            let identity = identity_cols(conn, table, &pk_cols)?;
            if identity.is_empty() {
                continue;
            }
            let expr = |alias: &str, c: &str| {
                format!(
                    "'{}=' || replace(replace(CAST({}.{} AS TEXT), '%', '%25'), char(31), '%1F')",
                    c.replace('\'', "''"),
                    alias,
                    q(c)
                )
            };
            let mut row_key_expr = identity
                .iter()
                .map(|c| expr("t", c))
                .collect::<Vec<_>>()
                .join(" || char(31) || ");
            // Ekstra natural key FK (repo/chat_jid channel) supaya entri
            // seed tetap bisa diterjemahkan sesudah watch terhapus lokal.
            let mut joins = String::new();
            for (i, fk) in fk_refs(conn, table)?.iter().enumerate() {
                let alias = format!("r{i}");
                joins.push_str(&format!(
                    " LEFT JOIN {} {alias} ON t.{} = {alias}.{}",
                    q(&fk.ref_table),
                    q(&fk.col),
                    q(&fk.ref_pk)
                ));
                let extra = fk
                    .ref_unique
                    .iter()
                    .map(|c| expr(&alias, c))
                    .collect::<Vec<_>>()
                    .join(" || char(31) || ");
                row_key_expr = format!(
                    "{row_key_expr} || CASE WHEN {alias}.{} IS NULL THEN '' ELSE char(31) || {extra} END",
                    q(&fk.ref_pk)
                );
            }
            let max_rows: Vec<MetaIntRow> =
                diesel::sql_query(format!("SELECT MAX(revision) AS n FROM {}", q(table)))
                    .load(conn)
                    .map_err(|e| Error::Config(format!("seed max {table}: {e}")))?;
            max_rev = max_rev.max(max_rows.first().and_then(|r| r.n).unwrap_or(0).max(1));
            let sql = format!(
                "INSERT INTO sync_outbox (table_name, row_key, op, revision, attempt, created_at)
                 SELECT ?1, {} AS row_key, 'upsert', MAX(t.revision, 1), 0, ?2 FROM {} t{} WHERE true
                 ON CONFLICT(table_name, row_key) DO NOTHING",
                row_key_expr,
                q(table),
                joins
            );
            diesel::sql_query(sql)
                .bind::<Text, _>(table)
                .bind::<BigInt, _>(now)
                .execute(conn)
                .map_err(|e| Error::Config(format!("seed outbox {table}: {e}")))?;
        }
        Ok(())
    })();
    match res {
        Ok(()) => {
            diesel::sql_query("COMMIT")
                .execute(conn)
                .map_err(|e| Error::Config(e.to_string()))?;
            bump_next_revision(conn, max_rev)?;
            Ok(())
        }
        Err(e) => {
            let _ = diesel::sql_query("ROLLBACK").execute(conn);
            Err(e)
        }
    }
}

pub(super) fn seed_outbox_once(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
    now: i64,
) -> Result<()> {
    let mut conn = lock_local(local);
    seed_outbox_once_conn(&mut conn, now)
}

fn mark_seeded_conn(conn: &mut diesel::sqlite::SqliteConnection) -> Result<()> {
    set_meta_int(conn, "turso_seed", 1)
}

fn mark_seeded_shared(local: &Mutex<diesel::sqlite::SqliteConnection>) -> Result<()> {
    let mut conn = lock_local(local);
    mark_seeded_conn(&mut conn)
}

fn collect_table_metas(conn: &mut diesel::sqlite::SqliteConnection) -> Result<Vec<TableMeta>> {
    let mut out = Vec::new();
    for (table, _) in super::schema::SYNCED_TABLES {
        let cols = columns(conn, table)?;
        let pk_cols: Vec<String> = cols
            .iter()
            .filter(|(_, p)| *p > 0)
            .map(|(c, _)| c.clone())
            .collect();
        let ddl = remote_ddl(conn, table)?;
        let identity = identity_cols(conn, table, &pk_cols)?;
        let fks = fk_refs(conn, table)?;
        out.push(TableMeta {
            name: (*table).to_string(),
            cols: cols.into_iter().map(|(c, _)| c).collect(),
            pk_cols,
            identity_cols: identity,
            fk_refs: fks,
            ddl,
        });
    }
    Ok(out)
}

fn collect_table_metas_shared(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
) -> Result<Vec<TableMeta>> {
    let mut conn = lock_local(local);
    collect_table_metas(&mut conn)
}

async fn ensure_all_remote_tables(metas: &[TableMeta], remote: &libsql::Connection) -> Result<()> {
    for meta in metas {
        if let Some(ddl) = &meta.ddl {
            ensure_remote_ddl(remote, ddl).await?;
        }
    }
    Ok(())
}

fn sql_literal(v: &libsql::Value) -> String {
    match v {
        libsql::Value::Null => "NULL".into(),
        libsql::Value::Integer(i) => i.to_string(),
        libsql::Value::Real(f) => {
            if f.is_finite() {
                f.to_string()
            } else {
                "NULL".into()
            }
        }
        libsql::Value::Text(s) => format!("'{}'", s.replace('\'', "''")),
        libsql::Value::Blob(b) => {
            let hex: String = b.iter().map(|x| format!("{x:02X}")).collect();
            format!("X'{hex}'")
        }
    }
}

fn value_text(v: &libsql::Value) -> String {
    match v {
        libsql::Value::Null => String::new(),
        libsql::Value::Integer(i) => i.to_string(),
        libsql::Value::Real(f) => f.to_string(),
        libsql::Value::Text(s) => s.clone(),
        libsql::Value::Blob(b) => b.iter().map(|x| format!("{x:02x}")).collect(),
    }
}

fn value_i64(v: &libsql::Value) -> i64 {
    match v {
        libsql::Value::Integer(i) => *i,
        libsql::Value::Real(f) => *f as i64,
        libsql::Value::Text(s) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn merge_remote_rows(
    conn: &mut diesel::sqlite::SqliteConnection,
    meta: &TableMeta,
    rows: Vec<Vec<libsql::Value>>,
) -> Result<(bool, i64)> {
    if meta.identity_cols.is_empty() {
        return Ok((false, 0));
    }
    let idx_of = |name: &str| meta.cols.iter().position(|c| c == name);
    let rev_idx = idx_of("revision");
    let updated_idx = idx_of("updated_at");
    let deleted_idx = idx_of("deleted");
    let origin_idx = idx_of("origin");
    let identity_indices: Vec<usize> = meta
        .identity_cols
        .iter()
        .map(|c| {
            idx_of(c)
                .ok_or_else(|| Error::Config(format!("kolom identity {c} hilang di {}", meta.name)))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut changed = false;
    let mut max_rev = 0;
    for vals in rows {
        if vals.len() != meta.cols.len() {
            continue;
        }
        let identity: Vec<(String, String)> = meta
            .identity_cols
            .iter()
            .zip(identity_indices.iter())
            .map(|(c, &i)| (c.clone(), value_text(&vals[i])))
            .collect();
        let remote_rev = rev_idx.map(|i| value_i64(&vals[i])).unwrap_or(0);
        let remote_updated = updated_idx.map(|i| value_i64(&vals[i])).unwrap_or(0);
        let remote_deleted = deleted_idx.map(|i| value_i64(&vals[i])).unwrap_or(0);
        let remote_origin = origin_idx.map(|i| value_text(&vals[i])).unwrap_or_default();
        max_rev = max_rev.max(remote_rev);
        let local_rev = local_cell(conn, &meta.name, &identity, "revision")?
            .and_then(|s| s.parse::<i64>().ok());
        let local_tuple = match local_rev {
            Some(r) => {
                let u = local_cell(conn, &meta.name, &identity, "updated_at")?
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                let o = local_cell(conn, &meta.name, &identity, "origin")?.unwrap_or_default();
                Some((r, u, o))
            }
            None => None,
        };
        let remote_tuple = (remote_rev, remote_updated, remote_origin.clone());
        if local_tuple.as_ref().is_some_and(|l| *l >= remote_tuple) {
            continue;
        }
        if local_tuple.is_none() && remote_deleted != 0 {
            continue;
        }
        let where_sql = identity
            .iter()
            .map(|(k, v)| format!("CAST({} AS TEXT) = '{}'", q(k), v.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(" AND ");
        if remote_deleted != 0 {
            let sql = format!("DELETE FROM {} WHERE {}", q(&meta.name), where_sql);
            diesel::sql_query(sql)
                .execute(conn)
                .map_err(|e| Error::Config(format!("merge delete {}: {e}", meta.name)))?;
            changed = true;
            continue;
        }
        // Id surrogate remote tidak dipaksakan: baris baru dapat id lokal,
        // baris lama mempertahankan id lokalnya (FK lokal tetap valid).
        let surrogate_pk = if meta.identity_cols != meta.pk_cols && meta.pk_cols.len() == 1 {
            Some(meta.pk_cols[0].as_str())
        } else {
            None
        };
        let send: Vec<(&String, &libsql::Value)> = meta
            .cols
            .iter()
            .zip(vals.iter())
            .filter(|(c, _)| surrogate_pk != Some(c.as_str()))
            .collect();
        let col_sql: Vec<String> = send.iter().map(|(c, _)| q(c)).collect();
        let val_sql: Vec<String> = send.iter().map(|(_, v)| sql_literal(v)).collect();
        let updates: Vec<String> = send
            .iter()
            .map(|(c, _)| *c)
            .filter(|c| !meta.identity_cols.contains(c))
            .map(|c| format!("{} = excluded.{}", q(c), q(c)))
            .collect();
        let conflict = meta
            .identity_cols
            .iter()
            .map(|c| q(c))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = if updates.is_empty() {
            format!(
                "INSERT INTO {} ({}) VALUES ({}) ON CONFLICT({}) DO NOTHING",
                q(&meta.name),
                col_sql.join(","),
                val_sql.join(","),
                conflict
            )
        } else {
            format!(
                "INSERT INTO {} ({}) VALUES ({}) ON CONFLICT({}) DO UPDATE SET {}",
                q(&meta.name),
                col_sql.join(","),
                val_sql.join(","),
                conflict,
                updates.join(", ")
            )
        };
        diesel::sql_query(sql)
            .execute(conn)
            .map_err(|e| Error::Config(format!("merge upsert {}: {e}", meta.name)))?;
        changed = true;
    }
    Ok((changed, max_rev))
}

/// Natural key baris referensi remote untuk tiap nilai FK surrogate di batch.
/// Kunci: (kolom FK, nilai FK remote). None = referensi tidak ada di remote.
type FkNaturalMap = HashMap<(String, String), Option<Vec<(String, String)>>>;

async fn fk_natural_map(
    remote: &libsql::Connection,
    meta: &TableMeta,
    rows: &[Vec<libsql::Value>],
) -> Result<FkNaturalMap> {
    let mut map = HashMap::new();
    for fk in &meta.fk_refs {
        let Some(col_idx) = meta.cols.iter().position(|c| c == &fk.col) else {
            continue;
        };
        let mut seen: HashSet<String> = HashSet::new();
        for vals in rows {
            if vals.len() != meta.cols.len() {
                continue;
            }
            let fk_val = value_text(&vals[col_idx]);
            if !seen.insert(fk_val.clone()) {
                continue;
            }
            let cols_sql = fk
                .ref_unique
                .iter()
                .map(|c| q(c))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT {} FROM {} WHERE CAST({} AS TEXT) = ? LIMIT 1",
                cols_sql,
                q(&fk.ref_table),
                q(&fk.ref_pk)
            );
            let mut query = remote
                .query(&sql, [fk_val.clone()])
                .await
                .map_err(|e| Error::Config(format!("remote fk {}: {e}", fk.ref_table)))?;
            let natural = match query
                .next()
                .await
                .map_err(|e| Error::Config(format!("remote fk next {}: {e}", fk.ref_table)))?
            {
                Some(row) => {
                    let mut pairs = Vec::new();
                    for (i, c) in fk.ref_unique.iter().enumerate() {
                        let v = row.get_value(i as i32).map_err(|e| {
                            Error::Config(format!("remote fk value {}: {e}", fk.ref_table))
                        })?;
                        pairs.push((c.clone(), value_text(&v)));
                    }
                    Some(pairs)
                }
                None => None,
            };
            map.insert((fk.col.clone(), fk_val), natural);
        }
    }
    Ok(map)
}

/// Tulis ulang FK surrogate remote jadi id lokal. Baris yang referensinya
/// tidak ada lokal (watch terhapus) dibuang, bukan FK error.
fn apply_fk_map(
    conn: &mut diesel::sqlite::SqliteConnection,
    meta: &TableMeta,
    rows: Vec<Vec<libsql::Value>>,
    map: &FkNaturalMap,
) -> Result<Vec<Vec<libsql::Value>>> {
    if meta.fk_refs.is_empty() {
        return Ok(rows);
    }
    let mut out = Vec::with_capacity(rows.len());
    'rows: for mut vals in rows {
        if vals.len() == meta.cols.len() {
            for fk in &meta.fk_refs {
                let Some(col_idx) = meta.cols.iter().position(|c| c == &fk.col) else {
                    continue;
                };
                let fk_val = value_text(&vals[col_idx]);
                let Some(Some(pairs)) = map.get(&(fk.col.clone(), fk_val)) else {
                    continue 'rows;
                };
                let Some(local_id) = local_cell(conn, &fk.ref_table, pairs, &fk.ref_pk)? else {
                    continue 'rows;
                };
                vals[col_idx] = match local_id.parse::<i64>() {
                    Ok(n) => libsql::Value::Integer(n),
                    Err(_) => libsql::Value::Text(local_id),
                };
            }
        }
        out.push(vals);
    }
    Ok(out)
}

async fn merge_remote_table_shared(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
    remote: &libsql::Connection,
    meta: &TableMeta,
    rows: Vec<Vec<libsql::Value>>,
) -> Result<(bool, i64)> {
    let map = fk_natural_map(remote, meta, &rows).await?;
    let mut conn = lock_local(local);
    let rows = apply_fk_map(&mut conn, meta, rows, &map)?;
    let (table_changed, max_rev) = merge_remote_rows(&mut conn, meta, rows)?;
    bump_next_revision(&mut conn, max_rev)?;
    Ok((table_changed, max_rev))
}

async fn pull_remote_shared(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
    remote: &libsql::Connection,
    metas: &[TableMeta],
) -> Result<bool> {
    const PULL_BATCH: usize = 256;
    let mut changed = false;
    for meta in metas {
        if meta.pk_cols.is_empty() {
            continue;
        }
        let cols: Vec<String> = meta.cols.iter().map(|c| q(c)).collect();
        let sql = format!("SELECT {} FROM {}", cols.join(","), q(&meta.name));
        let mut rows = remote
            .query(&sql, ())
            .await
            .map_err(|e| Error::Config(format!("remote pull {}: {e}", meta.name)))?;
        let mut batch = Vec::with_capacity(PULL_BATCH);
        while let Some(row) = rows
            .next()
            .await
            .map_err(|e| Error::Config(format!("remote pull next {}: {e}", meta.name)))?
        {
            let mut vals = Vec::with_capacity(meta.cols.len());
            for i in 0..meta.cols.len() {
                vals.push(
                    row.get_value(i as i32).map_err(|e| {
                        Error::Config(format!("remote pull value {}: {e}", meta.name))
                    })?,
                );
            }
            batch.push(vals);
            if batch.len() >= PULL_BATCH {
                let (table_changed, _) =
                    merge_remote_table_shared(local, remote, meta, std::mem::take(&mut batch))
                        .await?;
                changed |= table_changed;
            }
        }
        if !batch.is_empty() {
            let (table_changed, _) = merge_remote_table_shared(local, remote, meta, batch).await?;
            changed |= table_changed;
        }
    }
    Ok(changed)
}

#[cfg(test)]
async fn pull_remote_conn(
    local: &mut diesel::sqlite::SqliteConnection,
    remote: &libsql::Connection,
    metas: &[TableMeta],
) -> Result<()> {
    const PULL_BATCH: usize = 256;
    for meta in metas {
        if meta.pk_cols.is_empty() {
            continue;
        }
        let cols: Vec<String> = meta.cols.iter().map(|c| q(c)).collect();
        let sql = format!("SELECT {} FROM {}", cols.join(","), q(&meta.name));
        let mut rows = remote
            .query(&sql, ())
            .await
            .map_err(|e| Error::Config(format!("remote pull {}: {e}", meta.name)))?;
        let mut batch = Vec::with_capacity(PULL_BATCH);
        let mut max_rev = 0;
        while let Some(row) = rows
            .next()
            .await
            .map_err(|e| Error::Config(format!("remote pull next {}: {e}", meta.name)))?
        {
            let mut vals = Vec::with_capacity(meta.cols.len());
            for i in 0..meta.cols.len() {
                vals.push(
                    row.get_value(i as i32).map_err(|e| {
                        Error::Config(format!("remote pull value {}: {e}", meta.name))
                    })?,
                );
            }
            batch.push(vals);
            if batch.len() >= PULL_BATCH {
                let batch = std::mem::take(&mut batch);
                let map = fk_natural_map(remote, meta, &batch).await?;
                let batch = apply_fk_map(local, meta, batch, &map)?;
                let (_, rev) = merge_remote_rows(local, meta, batch)?;
                max_rev = max_rev.max(rev);
            }
        }
        if !batch.is_empty() {
            let map = fk_natural_map(remote, meta, &batch).await?;
            let batch = apply_fk_map(local, meta, batch, &map)?;
            let (_, rev) = merge_remote_rows(local, meta, batch)?;
            max_rev = max_rev.max(rev);
        }
        if max_rev > 0 {
            bump_next_revision(local, max_rev)?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub async fn boot_merge_relational(
    local: &mut diesel::sqlite::SqliteConnection,
    turso: &TursoStore,
    remote: &libsql::Connection,
) -> Result<()> {
    turso.ensure_relational_tables(remote).await?;
    let now = now_ms();
    seed_outbox_once_conn(local, now)?;
    let metas = collect_table_metas(local)?;
    ensure_all_remote_tables(&metas, remote).await?;
    loop {
        let r = sync_outbox_batch(local, turso, remote, 100).await?;
        // Gagal yang bisa sembuh batch berikutnya (FK watch belum ke-push
        // karena di belakang antrean) tidak boleh memblokir boot/pull.
        if r.pushed + r.skipped == 0 {
            if r.failed > 0 {
                return Err(Error::Config(r.errors.join("; ")));
            }
            break;
        }
    }
    mark_seeded_conn(local)?;
    pull_remote_conn(local, remote, &metas).await?;
    Ok(())
}

pub async fn boot_merge_relational_shared(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
    turso: &TursoStore,
    remote: &libsql::Connection,
) -> Result<()> {
    turso.ensure_relational_tables(remote).await?;
    let now = now_ms();
    seed_outbox_once(local, now)?;
    let metas = collect_table_metas_shared(local)?;
    ensure_all_remote_tables(&metas, remote).await?;
    loop {
        let r = sync_outbox_batch_shared(local, turso, remote, 100).await?;
        // Gagal yang bisa sembuh batch berikutnya (FK watch belum ke-push
        // karena di belakang antrean) tidak boleh memblokir boot/pull.
        if r.pushed + r.skipped == 0 {
            if r.failed > 0 {
                return Err(Error::Config(r.errors.join("; ")));
            }
            break;
        }
    }
    mark_seeded_shared(local)?;
    pull_remote_shared(local, remote, &metas).await?;
    Ok(())
}

pub async fn drain_outbox_relational(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
    turso: &TursoStore,
    remote: &libsql::Connection,
) -> Result<SyncReport> {
    let mut total = SyncReport::default();
    loop {
        let r = sync_outbox_batch_shared(local, turso, remote, 100).await?;
        let done = r.pushed + r.skipped == 0;
        merge_report(&mut total, r);
        if done {
            break;
        }
    }
    Ok(total)
}

#[cfg(test)]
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

fn cleanup_rows_shared(local: &Mutex<diesel::sqlite::SqliteConnection>) -> Result<Vec<CleanupRow>> {
    let mut conn = lock_local(local);
    diesel::sql_query(
        "SELECT path, kind FROM migration_cleanup WHERE kind IN ('turso_store','turso_file')",
    )
    .load(&mut *conn)
    .map_err(|e| Error::Config(e.to_string()))
}

fn delete_cleanup_marker_shared(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
    path: &str,
    kind: &str,
) -> Result<()> {
    let mut conn = lock_local(local);
    diesel::sql_query("DELETE FROM migration_cleanup WHERE path = ?1 AND kind = ?2")
        .bind::<Text, _>(path)
        .bind::<Text, _>(kind)
        .execute(&mut *conn)
        .map_err(|e| Error::Config(e.to_string()))?;
    Ok(())
}

pub async fn purge_turso_legacy_shared(
    local: &Mutex<diesel::sqlite::SqliteConnection>,
    _turso: &TursoStore,
    remote: &libsql::Connection,
) -> Result<usize> {
    let rows = cleanup_rows_shared(local)?;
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
            delete_cleanup_marker_shared(local, &row.path, &row.kind)?;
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
    async fn tombstone_handles_lid_cache_not_null_for_existing_and_missing_remote_rows() {
        let mut l = local();
        super::super::mutations::apply_mutations(
            &mut l,
            &[Mutation::UpsertLidCache {
                lid: "1@lid".into(),
                pn: "6281".into(),
            }],
            10,
        )
        .unwrap();
        let (t, r) = remote().await;
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.failed, 0, "{rep:?}");

        diesel::sql_query("DELETE FROM lid_cache WHERE lid = '1@lid'")
            .execute(&mut l)
            .unwrap();
        diesel::sql_query("INSERT INTO sync_outbox (table_name, row_key, op, revision, attempt, created_at) VALUES ('lid_cache', 'lid=1@lid', 'delete', 50, 0, 50), ('lid_cache', 'lid=2@lid', 'delete', 51, 0, 51)")
            .execute(&mut l)
            .unwrap();
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.failed, 0, "{rep:?}");
        assert_eq!(outbox_count(&mut l), 0);

        let mut rows = r
            .query("SELECT lid, pn, deleted FROM lid_cache ORDER BY lid", ())
            .await
            .unwrap();
        let first = rows.next().await.unwrap().unwrap();
        assert_eq!(first.get::<String>(0).unwrap(), "1@lid");
        assert_eq!(first.get::<String>(1).unwrap(), "6281");
        assert_eq!(first.get::<i64>(2).unwrap(), 1);
        let second = rows.next().await.unwrap().unwrap();
        assert_eq!(second.get::<String>(0).unwrap(), "2@lid");
        assert_eq!(second.get::<String>(1).unwrap(), "");
        assert_eq!(second.get::<i64>(2).unwrap(), 1);
    }

    #[tokio::test]
    async fn clear_users_syncs_tombstones_instead_of_resurrecting_remote_rows() {
        let mut l = local();
        super::super::mutations::apply_mutations(
            &mut l,
            &[
                Mutation::SetUser {
                    jid: "628111".into(),
                    data: serde_json::json!({"koin": 1}),
                },
                Mutation::SetUser {
                    jid: "628222".into(),
                    data: serde_json::json!({"koin": 2}),
                },
            ],
            10,
        )
        .unwrap();
        let (t, r) = remote().await;
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.failed, 0, "{rep:?}");
        super::super::mutations::apply_mutations(&mut l, &[Mutation::ClearUsers], 20).unwrap();
        assert!(outbox_count(&mut l) >= 2);
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.failed, 0, "{rep:?}");
        assert_eq!(outbox_count(&mut l), 0);
        let mut rows = r
            .query("SELECT COUNT(*) FROM users WHERE deleted = 0", ())
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn id_pk_mutations_sync_with_valid_row_keys() {
        let mut l = local();
        super::super::mutations::apply_mutations(
            &mut l,
            &[
                Mutation::SetUser {
                    jid: "628111".into(),
                    data: serde_json::json!({"koin": 1}),
                },
                Mutation::SetGroup {
                    jid: "120363@g.us".into(),
                    data: serde_json::json!({"name": "G"}),
                },
                Mutation::AddPetStorage {
                    jid: "628111".into(),
                    pet_type: "cat".into(),
                    name: "Miu".into(),
                    level: 1,
                    exp: 0,
                    hunger: 0,
                    attack: Some(1),
                    defense: Some(1),
                    luck: Some(1),
                    birth_date: 10,
                },
                Mutation::StartExpedition {
                    jid: "628111".into(),
                    kind: "forest".into(),
                    started_at: 10,
                    duration: 60,
                },
                Mutation::AddGroupWarning {
                    jid: "120363@g.us".into(),
                    user_key: "628111".into(),
                    reason: "spam".into(),
                    created_by: None,
                    created_at: 10,
                },
                Mutation::SetNotifSchedule {
                    id: None,
                    user_key: "628111".into(),
                    chat_jid: "120363@g.us".into(),
                    schedule_kind: "daily".into(),
                    schedule_time: "07:00".into(),
                    menu: Some("nasi".into()),
                },
            ],
            10,
        )
        .unwrap();
        let (t, r) = remote().await;
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.failed, 0, "{rep:?}");
        assert_eq!(outbox_count(&mut l), 0);
        let mut ddl_checks = vec![
            "SELECT COUNT(*) FROM user_pet_storage",
            "SELECT COUNT(*) FROM user_expeditions",
            "SELECT COUNT(*) FROM group_warnings",
            "SELECT COUNT(*) FROM notif_schedules",
        ];
        for sql in ddl_checks.drain(..) {
            let mut rows = r.query(sql, ()).await.unwrap();
            let row = rows.next().await.unwrap().unwrap();
            assert_eq!(row.get::<i64>(0).unwrap(), 1, "{sql}");
        }
    }

    #[tokio::test]
    async fn boot_merge_upserts_user_rpg_with_leaderboard_trigger() {
        let mut l = local();
        diesel::sql_query(
            "INSERT INTO users (user_key, jid, number, name, koin, energi, exp, level, updated_at, revision, deleted, origin)
             VALUES ('628111', '628111', '628111', 'A', 100, 99999, 0, 1, 1, 1, 0, 'local')",
        )
        .execute(&mut l)
        .unwrap();
        diesel::sql_query(
            "INSERT INTO user_rpg (user_key, bank, updated_at, revision, deleted, origin)
             VALUES ('628111', 50, 1, 1, 0, 'local')",
        )
        .execute(&mut l)
        .unwrap();
        let (t, r) = remote().await;
        let metas = super::collect_table_metas(&mut l).unwrap();
        super::ensure_all_remote_tables(&metas, &r).await.unwrap();
        r.execute(
            "INSERT INTO users (user_key, jid, number, name, koin, energi, exp, level, updated_at, revision, deleted, origin)
             VALUES ('628111', '628111', '628111', 'A', 100, 99999, 0, 1, 5, 5, 0, 'remote')",
            (),
        )
        .await
        .unwrap();
        r.execute(
            "INSERT INTO user_rpg (user_key, bank, updated_at, revision, deleted, origin)
             VALUES ('628111', 75, 5, 5, 0, 'remote')",
            (),
        )
        .await
        .unwrap();
        let local = Mutex::new(l);
        super::boot_merge_relational_shared(&local, &t, &r)
            .await
            .unwrap();
        let mut l = local.into_inner().unwrap();

        #[derive(QueryableByName)]
        struct N {
            #[diesel(sql_type = diesel::sql_types::Nullable<BigInt>)]
            n: Option<i64>,
        }

        let bank: Vec<N> =
            diesel::sql_query("SELECT bank AS n FROM user_rpg WHERE user_key = '628111'")
                .load(&mut l)
                .unwrap();
        assert_eq!(bank.first().and_then(|r| r.n), Some(75));
        let total: Vec<N> =
            diesel::sql_query("SELECT total AS n FROM leaderboard_koin WHERE user_key = '628111'")
                .load(&mut l)
                .unwrap();
        assert_eq!(total.first().and_then(|r| r.n), Some(175));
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

    // Regresi boot sync 2026-12-30: watch lokal id=7, remote id=3, repo/chat
    // sama. Identitas sync = UNIQUE(repo, chat_jid), bukan id AUTOINCREMENT.
    #[tokio::test]
    async fn boot_merge_github_watch_id_divergen_tidak_nabrak_unique() {
        let mut l = local();
        diesel::sql_query(
            "INSERT INTO github_watches (id, repo, chat_jid, interval_ms, updated_at, revision, deleted, origin)
             VALUES (7, 'a/b', '1@g.us', 300000, 1, 1, 0, 'local')",
        )
        .execute(&mut l)
        .unwrap();
        diesel::sql_query(
            "INSERT INTO github_watch_channels (id, watch_id, channel_jid, updated_at, revision, deleted, origin)
             VALUES (9, 7, '120@newsletter', 1, 1, 0, 'local')",
        )
        .execute(&mut l)
        .unwrap();
        let (t, r) = remote().await;
        let metas = super::collect_table_metas(&mut l).unwrap();
        super::ensure_all_remote_tables(&metas, &r).await.unwrap();
        // Remote: watch sama id beda + revision lebih baru, channel-nya, dan
        // watch lain yang id-nya kebetulan sama dengan id lokal a/b.
        for sql in [
            "INSERT INTO github_watches (id, repo, chat_jid, interval_ms, updated_at, revision, deleted, origin)
             VALUES (3, 'a/b', '1@g.us', 600000, 10, 10, 0, 'remote')",
            "INSERT INTO github_watch_channels (id, watch_id, channel_jid, updated_at, revision, deleted, origin)
             VALUES (4, 3, '120@newsletter', 10, 10, 0, 'remote')",
            "INSERT INTO github_watches (id, repo, chat_jid, interval_ms, updated_at, revision, deleted, origin)
             VALUES (7, 'c/d', '2@g.us', 300000, 10, 10, 0, 'remote')",
        ] {
            r.execute(sql, ()).await.unwrap();
        }
        boot_merge_relational(&mut l, &t, &r).await.unwrap();

        #[derive(QueryableByName)]
        struct W {
            #[diesel(sql_type = BigInt)]
            id: i64,
            #[diesel(sql_type = BigInt)]
            interval_ms: i64,
        }
        let ab: Vec<W> = diesel::sql_query(
            "SELECT id, interval_ms FROM github_watches WHERE repo='a/b' AND chat_jid='1@g.us'",
        )
        .load(&mut l)
        .unwrap();
        assert_eq!(ab.len(), 1);
        assert_eq!(ab[0].id, 7, "id lokal dipertahankan");
        assert_eq!(ab[0].interval_ms, 600000, "revision remote menang");
        let cd: Vec<W> = diesel::sql_query(
            "SELECT id, interval_ms FROM github_watches WHERE repo='c/d' AND chat_jid='2@g.us'",
        )
        .load(&mut l)
        .unwrap();
        assert_eq!(cd.len(), 1);
        assert_ne!(cd[0].id, 7, "id remote tidak dipaksakan ke lokal");
        #[derive(QueryableByName)]
        struct C {
            #[diesel(sql_type = BigInt)]
            n: i64,
        }
        let ch: Vec<C> = diesel::sql_query(
            "SELECT COUNT(*) AS n FROM github_watch_channels WHERE watch_id=7 AND channel_jid='120@newsletter'",
        )
        .load(&mut l)
        .unwrap();
        assert_eq!(ch[0].n, 1, "channel tetap nempel watch lokal");
    }

    // Push watch yang dibuat ulang (id lokal baru) melawan tombstone remote
    // id lama: harus menghidupkan baris remote yang sama, bukan UNIQUE error.
    #[tokio::test]
    async fn push_github_watch_melawan_tombstone_remote_id_beda() {
        let mut l = local();
        diesel::sql_query(
            "INSERT INTO github_watches (id, repo, chat_jid, interval_ms, updated_at, revision, deleted, origin)
             VALUES (7, 'a/b', '1@g.us', 600000, 5, 5, 0, 'local')",
        )
        .execute(&mut l)
        .unwrap();
        diesel::sql_query(
            "INSERT INTO sync_outbox (table_name, row_key, op, revision, attempt, created_at)
             VALUES ('github_watches', 'repo=a/b\u{1f}chat_jid=1@g.us', 'upsert', 5, 0, 5)",
        )
        .execute(&mut l)
        .unwrap();
        let (t, r) = remote().await;
        ensure_remote_table(&mut l, &r, "github_watches")
            .await
            .unwrap();
        r.execute(
            "INSERT INTO github_watches (id, repo, chat_jid, interval_ms, updated_at, revision, deleted, origin)
             VALUES (3, 'a/b', '1@g.us', 300000, 4, 4, 1, 'remote')",
            (),
        )
        .await
        .unwrap();
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.failed, 0, "{rep:?}");
        assert_eq!(outbox_count(&mut l), 0);
        let mut rows = r
            .query(
                "SELECT id, interval_ms, deleted FROM github_watches WHERE repo='a/b'",
                (),
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        assert_eq!(row.get::<i64>(0).unwrap(), 3, "id remote dipertahankan");
        assert_eq!(row.get::<i64>(1).unwrap(), 600000);
        assert_eq!(row.get::<i64>(2).unwrap(), 0, "tombstone hidup lagi");
        assert!(rows.next().await.unwrap().is_none(), "satu baris saja");
    }

    // Legacy outbox id=7 untuk a/b; remote a/b id=3, c/d id=7. Push tidak
    // boleh menimpa c/d dan tidak boleh gagal UNIQUE.
    #[tokio::test]
    async fn legacy_outbox_id_watch_tidak_menimpa_baris_lain() {
        let mut l = local();
        diesel::sql_query(
            "INSERT INTO github_watches (id, repo, chat_jid, interval_ms, updated_at, revision, deleted, origin)
             VALUES (7, 'a/b', '1@g.us', 600000, 5, 5, 0, 'local')",
        )
        .execute(&mut l)
        .unwrap();
        diesel::sql_query(
            "INSERT INTO sync_outbox (table_name, row_key, op, revision, attempt, created_at)
             VALUES ('github_watches', 'id=7', 'upsert', 5, 0, 5)",
        )
        .execute(&mut l)
        .unwrap();
        let (t, r) = remote().await;
        ensure_remote_table(&mut l, &r, "github_watches")
            .await
            .unwrap();
        for sql in [
            "INSERT INTO github_watches (id, repo, chat_jid, interval_ms, updated_at, revision, deleted, origin)
             VALUES (3, 'a/b', '1@g.us', 300000, 4, 4, 0, 'remote')",
            "INSERT INTO github_watches (id, repo, chat_jid, interval_ms, updated_at, revision, deleted, origin)
             VALUES (7, 'c/d', '2@g.us', 300000, 4, 4, 0, 'remote')",
        ] {
            r.execute(sql, ()).await.unwrap();
        }
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.failed, 0, "{rep:?}");
        let mut rows = r
            .query(
                "SELECT repo, interval_ms FROM github_watches ORDER BY repo",
                (),
            )
            .await
            .unwrap();
        let ab = rows.next().await.unwrap().unwrap();
        assert_eq!(ab.get::<String>(0).unwrap(), "a/b");
        assert_eq!(ab.get::<i64>(1).unwrap(), 600000);
        let cd = rows.next().await.unwrap().unwrap();
        assert_eq!(cd.get::<String>(0).unwrap(), "c/d");
        assert_eq!(cd.get::<i64>(1).unwrap(), 300000, "c/d tidak tertimpa");
    }

    // Legacy id= yang baris lokalnya sudah hilang: dibuang, bukan tombstone
    // baris remote yang kebetulan id-nya sama.
    #[tokio::test]
    async fn legacy_outbox_id_tanpa_baris_lokal_dibuang() {
        let mut l = local();
        diesel::sql_query(
            "INSERT INTO sync_outbox (table_name, row_key, op, revision, attempt, created_at)
             VALUES ('github_watches', 'id=7', 'delete', 5, 0, 5)",
        )
        .execute(&mut l)
        .unwrap();
        let (t, r) = remote().await;
        ensure_remote_table(&mut l, &r, "github_watches")
            .await
            .unwrap();
        r.execute(
            "INSERT INTO github_watches (id, repo, chat_jid, interval_ms, updated_at, revision, deleted, origin)
             VALUES (7, 'c/d', '2@g.us', 300000, 4, 4, 0, 'remote')",
            (),
        )
        .await
        .unwrap();
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.failed, 0, "{rep:?}");
        assert_eq!(outbox_count(&mut l), 0);
        let mut rows = r
            .query("SELECT deleted FROM github_watches WHERE repo='c/d'", ())
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            0,
            "c/d tidak ikut ter-tombstone"
        );
    }

    // DeleteGithubWatch menombstone channel-nya juga; push keduanya ke
    // remote yang id watch-nya beda.
    #[tokio::test]
    async fn delete_github_watch_tombstone_channel_ikut_push() {
        let mut l = local();
        super::super::mutations::apply_mutations(
            &mut l,
            &[
                Mutation::UpsertGithubWatch {
                    repo: "a/b".into(),
                    chat_jid: "1@g.us".into(),
                    interval_ms: 300000,
                },
                Mutation::AddGithubChannel {
                    repo: "a/b".into(),
                    chat_jid: "1@g.us".into(),
                    channel_jid: "120@newsletter".into(),
                },
            ],
            10,
        )
        .unwrap();
        let (t, r) = remote().await;
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.failed, 0, "{rep:?}");
        super::super::mutations::apply_mutations(
            &mut l,
            &[Mutation::DeleteGithubWatch {
                repo: "a/b".into(),
                chat_jid: "1@g.us".into(),
            }],
            20,
        )
        .unwrap();
        let rep = sync_outbox_batch(&mut l, &t, &r, 100).await.unwrap();
        assert_eq!(rep.failed, 0, "{rep:?}");
        assert_eq!(outbox_count(&mut l), 0);
        for sql in [
            "SELECT deleted FROM github_watches WHERE repo='a/b'",
            "SELECT deleted FROM github_watch_channels WHERE channel_jid='120@newsletter'",
        ] {
            let mut rows = r.query(sql, ()).await.unwrap();
            assert_eq!(
                rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
                1,
                "{sql}"
            );
        }
    }

    // Seed channel membawa repo/chat_jid di row_key.
    #[test]
    fn seed_channel_row_key_bawa_natural_key_watch() {
        let mut l = local();
        diesel::sql_query(
            "INSERT INTO github_watches (id, repo, chat_jid, interval_ms, updated_at, revision, deleted, origin)
             VALUES (7, 'a/b', '1@g.us', 300000, 1, 1, 0, 'local')",
        )
        .execute(&mut l)
        .unwrap();
        diesel::sql_query(
            "INSERT INTO github_watch_channels (id, watch_id, channel_jid, updated_at, revision, deleted, origin)
             VALUES (9, 7, '120@newsletter', 1, 1, 0, 'local')",
        )
        .execute(&mut l)
        .unwrap();
        super::seed_outbox_once_conn(&mut l, 10).unwrap();
        #[derive(QueryableByName)]
        struct K {
            #[diesel(sql_type = Text)]
            row_key: String,
        }
        let keys: Vec<K> = diesel::sql_query(
            "SELECT row_key FROM sync_outbox WHERE table_name='github_watch_channels'",
        )
        .load(&mut l)
        .unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(
            keys[0].row_key,
            "watch_id=7\u{1f}channel_jid=120@newsletter\u{1f}repo=a/b\u{1f}chat_jid=1@g.us"
        );
    }
}
