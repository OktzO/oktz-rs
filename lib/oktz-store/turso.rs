use std::collections::HashMap;
use std::time::Duration;

use oktz_core::error::{Error, Result};
use sha2::{Digest, Sha256};

/// Koneksi Turso/LibSQL.
///
/// Produksi: `Builder::new_remote(url, token)` — pure HTTP (Hrana), tanpa
/// proses C. Test: `with_conn` supaya `:memory:` bisa dipakai tanpa jaringan.
///
/// Skema tabel Turso yang dipakai bot:
/// - `stores(key TEXT PRIMARY KEY, data TEXT, updated_at INTEGER)` — blob JSON
///   per store (`users`, `groups`, `settings`, ...).
/// - `session_state(scope TEXT PRIMARY KEY, creds TEXT, db TEXT, ident TEXT, updated_at INTEGER)`
///   — snapshot sesi utuh per scope.
pub struct TursoStore {
    pub url: String,
    pub auth_token: String,
    /// Koneksi yang sudah jadi (test `:memory:`); produksi `None` —
    /// `connect()` membangun dari `url` + `auth_token`.
    conn: Option<libsql::Connection>,
    /// Database remote di-cache sekali agar HTTP/TLS pool dipakai ulang
    /// (tidak membangun ulang hyper + rustls + CA bundle setiap 15 detik).
    remote_db: std::sync::Arc<tokio::sync::OnceCell<libsql::Database>>,
}

impl TursoStore {
    pub fn from_env() -> Result<Self> {
        let url = oktz_core::env::Env::require("TURSO_URL")?;
        let auth_token = oktz_core::env::Env::require("TURSO_AUTH_TOKEN")?;
        Ok(Self {
            url,
            auth_token,
            conn: None,
            remote_db: std::sync::Arc::new(tokio::sync::OnceCell::new()),
        })
    }

    /// Test: pakai koneksi yang sudah dibangun (`Builder::new_local(":memory:")`).
    pub fn with_conn(conn: libsql::Connection) -> Self {
        Self {
            url: String::new(),
            auth_token: String::new(),
            conn: Some(conn),
            remote_db: std::sync::Arc::new(tokio::sync::OnceCell::new()),
        }
    }

    /// Produksi: URL + token dari `Config::load()` (bukan hanya env).
    pub fn bare(url: String, auth_token: String) -> Self {
        Self {
            url,
            auth_token,
            conn: None,
            remote_db: std::sync::Arc::new(tokio::sync::OnceCell::new()),
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.url.is_empty() && !self.auth_token.is_empty()
    }

    pub fn validate(&self) -> Result<()> {
        if self.conn.is_some() {
            return Ok(());
        }
        if self.url.is_empty() {
            return Err(Error::Config("TURSO_URL kosong".into()));
        }
        if ["libsql://", "https://", "http://"]
            .iter()
            .any(|skema| self.url.starts_with(skema))
        {
            Ok(())
        } else {
            Err(Error::Config(format!(
                "TURSO_URL skema tak dikenal: {}",
                self.url
            )))
        }
    }

    /// Koneksi baru. Produksi: remote (reuses cached `Database`/HTTP pool). Test: koneksi yang disuntik.
    pub async fn connect(&self) -> Result<libsql::Connection> {
        self.validate()?;
        match &self.conn {
            Some(conn) => Ok(conn.clone()),
            None => {
                let db = self
                    .remote_db
                    .get_or_try_init(|| async {
                        libsql::Builder::new_remote(self.url.clone(), self.auth_token.clone())
                            .build()
                            .await
                            .map_err(|e| Error::Config(format!("koneksi Turso gagal: {e}")))
                    })
                    .await?;
                db.connect()
                    .map_err(|e| Error::Config(format!("buka koneksi Turso gagal: {e}")))
            }
        }
    }

    /// Membuat tabel yang dipakai runtime bila belum ada — idempoten.
    pub async fn ensure_tables(&self, conn: &libsql::Connection) -> Result<()> {
        for sql in [
            "CREATE TABLE IF NOT EXISTS stores (key TEXT PRIMARY KEY, data TEXT, updated_at INTEGER, sha256 TEXT)",
            "CREATE TABLE IF NOT EXISTS database_files (path TEXT PRIMARY KEY, kind TEXT NOT NULL, data TEXT NOT NULL, sha256 TEXT NOT NULL, updated_at INTEGER NOT NULL)",
            "CREATE TABLE IF NOT EXISTS session_state (scope TEXT PRIMARY KEY, creds TEXT, db TEXT, ident TEXT, updated_at INTEGER)",
        ] {
            conn.execute(sql, ())
                .await
                .map_err(turso_err("ensure_tables"))?;
        }
        let _ = conn
            .execute("ALTER TABLE stores ADD COLUMN sha256 TEXT", ())
            .await;
        Ok(())
    }

    pub async fn migrate_turso_schema(&self, conn: &libsql::Connection) -> Result<()> {
        self.ensure_tables(conn).await?;
        conn.execute(
            "CREATE TABLE IF NOT EXISTS relational_meta (key TEXT PRIMARY KEY, value TEXT)",
            (),
        )
        .await
        .map_err(turso_err("migrate_turso_schema"))?;
        Ok(())
    }

    pub async fn ensure_relational_tables(&self, conn: &libsql::Connection) -> Result<()> {
        self.migrate_turso_schema(conn).await
    }

    /// Baca satu row `stores`; `None` kalau key belum ada.
    pub async fn load_store(
        &self,
        conn: &libsql::Connection,
        key: &str,
    ) -> Result<Option<serde_json::Value>> {
        let mut rows = conn
            .query("SELECT data FROM stores WHERE key = ?1", [key])
            .await
            .map_err(turso_err("load_store"))?;
        let Some(row) = rows.next().await.map_err(turso_err("load_store next"))? else {
            return Ok(None);
        };
        let data: String = row.get(0).map_err(turso_err("load_store get"))?;
        serde_json::from_str(&data).map(Some).map_err(Error::from)
    }

    /// UPSERT satu row `stores` — `INSERT ... ON CONFLICT DO UPDATE`.
    pub async fn put_store(
        &self,
        conn: &libsql::Connection,
        key: &str,
        v: &serde_json::Value,
    ) -> Result<()> {
        self.put_store_if_changed(conn, key, v).await.map(|_| ())
    }

    /// Seperti [`Self::put_store`], tetapi `Ok(false)` kalau data sama persis
    /// dengan row remote (tidak ada tulis ulang / duplikat).
    pub async fn put_store_if_changed(
        &self,
        conn: &libsql::Connection,
        key: &str,
        v: &serde_json::Value,
    ) -> Result<bool> {
        let data = serde_json::to_string(v).map_err(Error::from)?;
        let sha256 = content_hash(data.as_bytes());
        self.put_store_data_if_changed(conn, key, &data, &sha256)
            .await
    }

    /// Seperti [`Self::put_store_if_changed`], tetapi memakai JSON yang sudah
    /// diserialisasi pemanggil — menghindari clone nilai + serialisasi ulang
    /// untuk store besar.
    pub async fn put_store_data_if_changed(
        &self,
        conn: &libsql::Connection,
        key: &str,
        data: &str,
        sha256: &str,
    ) -> Result<bool> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let n = conn
            .execute(
                "INSERT INTO stores (key, data, updated_at, sha256) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(key) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at, sha256 = excluded.sha256
                 WHERE stores.data IS NOT excluded.data OR stores.sha256 IS NOT excluded.sha256",
                [key, data, &now.to_string(), sha256],
            )
            .await
            .map_err(turso_err("put_store"))?;
        Ok(n > 0)
    }

    /// Hash isi semua row `stores` (key → sha256). Row lama tanpa sha256
    /// dihitung dari `data` agar migrasi tidak memicu tulis ulang sia-sia.
    pub async fn list_store_hashes(
        &self,
        conn: &libsql::Connection,
    ) -> Result<HashMap<String, String>> {
        // `data` hanya dikirim untuk row legacy tanpa sha256; row normal tidak
        // perlu menarik seluruh blob JSON dari Turso tiap siklus flush.
        let mut rows = conn
            .query(
                "SELECT key, sha256,
                        CASE WHEN sha256 IS NULL OR sha256 = '' THEN data ELSE '' END
                 FROM stores ORDER BY key",
                (),
            )
            .await
            .map_err(turso_err("list_store_hashes"))?;
        let mut out = HashMap::new();
        while let Some(row) = rows
            .next()
            .await
            .map_err(turso_err("list_store_hashes next"))?
        {
            let key: String = row.get(0).map_err(turso_err("list_store_hashes key"))?;
            let sha: Option<String> = row.get(1).ok();
            let data: String = row.get(2).unwrap_or_default();
            let sha = sha
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| content_hash(data.as_bytes()));
            out.insert(key, sha);
        }
        Ok(out)
    }

    /// UPSERT metadata+isi satu file database. `Ok(false)` = hash & kind sama
    /// dengan remote (skip duplicate write).
    pub async fn put_database_file(
        &self,
        conn: &libsql::Connection,
        path: &str,
        kind: &str,
        data: &str,
        sha256: &str,
    ) -> Result<bool> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let n = conn
            .execute(
                "INSERT INTO database_files (path, kind, data, sha256, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(path) DO UPDATE SET kind = excluded.kind, data = excluded.data, sha256 = excluded.sha256, updated_at = excluded.updated_at
                 WHERE database_files.sha256 IS NOT excluded.sha256 OR database_files.kind IS NOT excluded.kind",
                [path, kind, data, sha256, &now.to_string()],
            )
            .await
            .map_err(turso_err("put_database_file"))?;
        Ok(n > 0)
    }

    pub async fn get_database_file(
        &self,
        conn: &libsql::Connection,
        path: &str,
    ) -> Result<Option<DatabaseFile>> {
        let mut rows = conn
            .query(
                "SELECT path, kind, data, sha256 FROM database_files WHERE path = ?1",
                [path],
            )
            .await
            .map_err(turso_err("get_database_file"))?;
        let Some(row) = rows
            .next()
            .await
            .map_err(turso_err("get_database_file next"))?
        else {
            return Ok(None);
        };
        Ok(Some(DatabaseFile {
            path: row.get(0).map_err(turso_err("get_database_file path"))?,
            kind: row.get(1).map_err(turso_err("get_database_file kind"))?,
            data: row.get(2).map_err(turso_err("get_database_file data"))?,
            sha256: row.get(3).map_err(turso_err("get_database_file sha256"))?,
        }))
    }

    pub async fn list_database_files(
        &self,
        conn: &libsql::Connection,
    ) -> Result<Vec<DatabaseFileMeta>> {
        let mut rows = conn
            .query(
                "SELECT path, kind, sha256 FROM database_files ORDER BY path",
                (),
            )
            .await
            .map_err(turso_err("list_database_files"))?;
        let mut out = Vec::new();
        while let Some(row) = rows
            .next()
            .await
            .map_err(turso_err("list_database_files next"))?
        {
            out.push(DatabaseFileMeta {
                path: row.get(0).map_err(turso_err("list_database_files path"))?,
                kind: row.get(1).map_err(turso_err("list_database_files kind"))?,
                sha256: row
                    .get(2)
                    .map_err(turso_err("list_database_files sha256"))?,
            });
        }
        Ok(out)
    }

    /// `Ok(true)` = ada row yang terhapus.
    pub async fn delete_database_file(
        &self,
        conn: &libsql::Connection,
        path: &str,
    ) -> Result<bool> {
        let n = conn
            .execute("DELETE FROM database_files WHERE path = ?1", [path])
            .await
            .map_err(turso_err("delete_database_file"))?;
        Ok(n > 0)
    }

    /// Seed guard: apakah tabel `stores` sudah berisi sesuatu.
    pub async fn has_any_store(&self, conn: &libsql::Connection) -> Result<bool> {
        let mut rows = conn
            .query("SELECT 1 FROM stores LIMIT 1", ())
            .await
            .map_err(turso_err("has_any_store"))?;
        Ok(rows
            .next()
            .await
            .map_err(turso_err("has_any_store next"))?
            .is_some())
    }

    /// Semua nama store di tabel `stores` — dipakai restore boot.
    pub async fn list_store_keys(&self, conn: &libsql::Connection) -> Result<Vec<String>> {
        let mut rows = conn
            .query("SELECT key FROM stores ORDER BY key", ())
            .await
            .map_err(turso_err("list_store_keys"))?;
        let mut out = Vec::new();
        while let Some(row) = rows
            .next()
            .await
            .map_err(turso_err("list_store_keys next"))?
        {
            out.push(
                row.get::<String>(0)
                    .map_err(turso_err("list_store_keys get"))?,
            );
        }
        Ok(out)
    }

    /// Snapshot sesi utuh: creds.json + db SQLite (gzip+base64) + sidik
    /// identitas — satu row per scope.
    pub async fn put_session_state(
        &self,
        conn: &libsql::Connection,
        scope: &str,
        creds: &str,
        db_b64: &str,
        ident: &str,
    ) -> Result<()> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        conn.execute(
            "INSERT INTO session_state (scope, creds, db, ident, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(scope) DO UPDATE SET creds = excluded.creds, db = excluded.db, ident = excluded.ident, updated_at = excluded.updated_at",
            [scope, creds, db_b64, ident, &now.to_string()],
        )
        .await
        .map_err(turso_err("put_session_state"))?;
        Ok(())
    }

    pub async fn get_session_state(
        &self,
        conn: &libsql::Connection,
        scope: &str,
    ) -> Result<Option<SessionState>> {
        let mut rows = conn
            .query(
                "SELECT creds, db, ident, updated_at FROM session_state WHERE scope = ?1",
                [scope],
            )
            .await
            .map_err(turso_err("get_session_state"))?;
        let Some(row) = rows
            .next()
            .await
            .map_err(turso_err("get_session_state next"))?
        else {
            return Ok(None);
        };
        let creds: String = row.get(0).map_err(turso_err("get_session_state creds"))?;
        let db: String = row.get(1).map_err(turso_err("get_session_state db"))?;
        let ident: String = row.get(2).map_err(turso_err("get_session_state ident"))?;
        let updated_at = row.get::<i64>(3).ok();
        Ok(Some(SessionState {
            creds,
            db,
            ident,
            updated_at,
        }))
    }

    /// `Ok(true)` = ada row yang terhapus.
    pub async fn delete_session_state(
        &self,
        conn: &libsql::Connection,
        scope: &str,
    ) -> Result<bool> {
        let n = conn
            .execute("DELETE FROM session_state WHERE scope = ?1", [scope])
            .await
            .map_err(turso_err("delete_session_state"))?;
        Ok(n > 0)
    }

    pub async fn list_session_scopes(&self, conn: &libsql::Connection) -> Result<Vec<String>> {
        let mut rows = conn
            .query("SELECT scope FROM session_state ORDER BY scope", ())
            .await
            .map_err(turso_err("list_session_scopes"))?;
        let mut out = Vec::new();
        while let Some(row) = rows
            .next()
            .await
            .map_err(turso_err("list_session_scopes next"))?
        {
            out.push(
                row.get::<String>(0)
                    .map_err(turso_err("list_session_scopes get"))?,
            );
        }
        Ok(out)
    }

    /// Bersihkan snapshot basi: scope non-`main`. `main` (sesi aktif) TIDAK
    /// disentuh. Backup `purged-<ms>` yang lebih muda dari 24 jam dipertahankan
    /// karena masih jadi satu-satunya jalur pulih manual.
    /// Mengembalikan jumlah backup yang terhapus.
    pub async fn clear_session_backups(
        &self,
        conn: &libsql::Connection,
        now_ms: i64,
    ) -> Result<usize> {
        let batas = now_ms - 24 * 3_600_000;
        let mut removed = 0usize;
        for scope in self.list_session_scopes(conn).await? {
            if scope == "main" || scope.starts_with("main:") {
                continue;
            }
            if let Some(ms) = scope
                .strip_prefix("purged-")
                .and_then(|s| s.parse::<i64>().ok())
                && ms >= batas
            {
                continue;
            }
            if self.delete_session_state(conn, &scope).await? {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

/// Helai isi file/blob database — hash konten untuk skip duplikat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseFileMeta {
    pub path: String,
    pub kind: String,
    pub sha256: String,
}

/// Satu row `database_files`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseFile {
    pub path: String,
    pub kind: String,
    pub data: String,
    pub sha256: String,
}

/// SHA-256 hex lowercase (deterministik lintas proses/versi).
pub fn content_hash(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Retry operasi async dengan exponential backoff. `attempts` minimal 1;
/// error terakhir dikembalikan setelah semua percobaan habis.
pub async fn with_retry<T, F, Fut>(attempts: usize, base_delay: Duration, mut f: F) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let attempts = attempts.max(1);
    let mut delay = base_delay.min(Duration::from_secs(2));
    let mut last = None;
    for i in 0..attempts {
        match f().await {
            Ok(v) => return Ok(v),
            Err(e) if i + 1 == attempts => last = Some(e),
            Err(_) => {
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        }
    }
    Err(last.unwrap_or_else(|| Error::Config("retry gagal".into())))
}

/// Isi satu row `session_state` (legacy — tidak ditulis runtime lagi).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionState {
    pub creds: String,
    /// db SQLite utuh, gzip + base64.
    pub db: String,
    /// Sidik identitas (`registration_id:hex ident`) — isi marker `.ident`.
    pub ident: String,
    pub updated_at: Option<i64>,
}

/// gzip + base64 — format kolom `db` di `session_state`.
pub fn gzip_b64(data: &[u8]) -> Result<String> {
    use base64::Engine;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(data)
        .map_err(|e| Error::Config(format!("gzip: {e}")))?;
    let gz = enc
        .finish()
        .map_err(|e| Error::Config(format!("gzip finish: {e}")))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(gz))
}

/// Batas ukuran hasil dekompresi snapshot DB (256 MiB) untuk mencegah OOM dari
/// blob rusak atau gzip bomb.
const MAX_GUNZIP_BYTES: u64 = 256 * 1024 * 1024;

/// Kebalikan [`gzip_b64`].
pub fn gunzip_b64(b64: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    use flate2::read::GzDecoder;
    use std::io::Read;
    let gz = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| Error::Config(format!("base64: {e}")))?;
    let mut out = Vec::new();
    GzDecoder::new(gz.as_slice())
        .take(MAX_GUNZIP_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|e| Error::Config(format!("gunzip: {e}")))?;
    if out.len() as u64 > MAX_GUNZIP_BYTES {
        return Err(Error::Config(format!(
            "gunzip melebihi batas {} MiB",
            MAX_GUNZIP_BYTES / (1024 * 1024)
        )));
    }
    Ok(out)
}

fn turso_err(konteks: impl Into<String>) -> impl FnOnce(libsql::Error) -> Error {
    move |e| Error::Config(format!("turso {}: {e}", konteks.into()))
}

impl Clone for TursoStore {
    fn clone(&self) -> Self {
        Self {
            url: self.url.clone(),
            auth_token: self.auth_token.clone(),
            conn: self.conn.clone(),
            remote_db: std::sync::Arc::clone(&self.remote_db),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn mem() -> (TursoStore, libsql::Connection) {
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let store = TursoStore::with_conn(conn.clone());
        store.ensure_tables(&conn).await.unwrap();
        (store, conn)
    }

    #[tokio::test]
    async fn validate_rejects_empty_url() {
        let s = TursoStore::bare(String::new(), "t".into());
        assert!(s.validate().is_err());
        assert!(!s.is_configured());
    }

    #[tokio::test]
    async fn validate_rejects_unknown_scheme() {
        let s = TursoStore::bare("postgres://x".into(), "t".into());
        assert!(s.validate().is_err());
    }

    #[tokio::test]
    async fn validate_accepts_libsql() {
        let s = TursoStore::bare("libsql://db.example.turso.io".into(), "t".into());
        assert!(s.validate().is_ok());
        assert!(s.is_configured());
    }

    #[tokio::test]
    async fn connect_menolak_url_tak_valid_sebelum_build() {
        let s = TursoStore::bare(":::".into(), "t".into());
        assert!(s.connect().await.is_err());
    }

    #[tokio::test]
    async fn validate_accepts_http() {
        let s = TursoStore::bare("http://127.0.0.1:8080".into(), "t".into());
        assert!(s.validate().is_ok());
    }

    #[tokio::test]
    async fn put_then_load_store_roundtrips() {
        let (store, conn) = mem().await;
        let v = serde_json::json!({ "628111": { "koin": 5, "exp": 10 } });
        store.put_store(&conn, "users", &v).await.unwrap();
        assert_eq!(store.load_store(&conn, "users").await.unwrap(), Some(v));
    }

    #[tokio::test]
    async fn load_missing_store_is_none() {
        let (store, conn) = mem().await;
        assert_eq!(store.load_store(&conn, "ngawur").await.unwrap(), None);
        assert!(!store.has_any_store(&conn).await.unwrap());
    }

    #[tokio::test]
    async fn has_any_store_after_put() {
        let (store, conn) = mem().await;
        store
            .put_store(&conn, "groups", &serde_json::json!({}))
            .await
            .unwrap();
        assert!(store.has_any_store(&conn).await.unwrap());
    }

    #[tokio::test]
    async fn ensure_tables_creates_only_active_schema() {
        let (store, conn) = mem().await;
        let mut rows = conn
            .query(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
                (),
            )
            .await
            .unwrap();
        let mut names = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            names.push(row.get::<String>(0).unwrap());
        }
        assert_eq!(names, vec!["database_files", "session_state", "stores"]);

        // Tabel legacy dari database lama tidak dibuat ulang.
        for table in ["session_creds", "session_keys"] {
            let mut check = conn
                .query(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                )
                .await
                .unwrap();
            let count: i64 = check.next().await.unwrap().unwrap().get(0).unwrap();
            assert_eq!(count, 0, "{table} tidak boleh dibuat");
        }
        store
            .put_store(&conn, "users", &serde_json::json!({}))
            .await
            .unwrap();
        store
            .put_session_state(&conn, "main", "c", "d", "i")
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn clear_session_backups_clears_old_scopes_and_keeps_main_and_legacy_data() {
        let (store, conn) = mem().await;
        store
            .put_session_state(&conn, "main", "c", "d", "i")
            .await
            .unwrap();
        store
            .put_session_state(&conn, "purged-100", "c1", "d1", "i1")
            .await
            .unwrap();
        store
            .put_session_state(&conn, "purged-200", "c2", "d2", "i2")
            .await
            .unwrap();
        // Database lama bisa masih punya tabel legacy; data itu tidak disentuh.
        conn.execute(
            "CREATE TABLE session_creds (scope TEXT PRIMARY KEY, creds TEXT, updated_at INTEGER)",
            (),
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO session_creds (scope, creds, updated_at) VALUES ('main', 'x', 1)",
            (),
        )
        .await
        .unwrap();

        let backups = store
            .clear_session_backups(&conn, 2_000_000_000_000)
            .await
            .unwrap();
        assert_eq!(backups, 2, "dua scope purged-* terhapus");

        // main UTUH — sesi aktif tidak tersentuh.
        assert!(
            store
                .get_session_state(&conn, "main")
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(
            store.list_session_scopes(&conn).await.unwrap(),
            vec!["main".to_string()],
            "hanya main yang tersisa"
        );
        let mut legacy = conn
            .query("SELECT COUNT(*) FROM session_creds", ())
            .await
            .unwrap();
        let legacy_count: i64 = legacy.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(legacy_count, 1, "data tabel legacy lama dipertahankan");

        // Kedua kali = no-op.
        let backups = store
            .clear_session_backups(&conn, 2_000_000_000_000)
            .await
            .unwrap();
        assert_eq!(backups, 0);
        assert!(
            store
                .get_session_state(&conn, "main")
                .await
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn backup_purged_lebih_muda_dari_24_jam_tidak_dihapus() {
        let (store, conn) = mem().await;
        let now = 1_800_000_000_000i64;
        store
            .put_session_state(&conn, "main", "c", "d", "i")
            .await
            .unwrap();
        store
            .put_session_state(&conn, "purged-barusan", "c1", "d1", "i1")
            .await
            .unwrap();
        store
            .put_session_state(&conn, &format!("purged-{}", now - 60_000), "c2", "d2", "i2")
            .await
            .unwrap();
        store
            .put_session_state(
                &conn,
                &format!("purged-{}", now - 25 * 3_600_000),
                "c3",
                "d3",
                "i3",
            )
            .await
            .unwrap();

        let removed = store.clear_session_backups(&conn, now).await.unwrap();
        assert_eq!(removed, 2, "backup lebih tua dari 24 jam ikut terhapus");
        assert!(
            store
                .get_session_state(&conn, &format!("purged-{}", now - 60_000))
                .await
                .unwrap()
                .is_some(),
            "backup 1 menit lalu harus bertahan untuk recovery manual"
        );
        assert!(
            store
                .get_session_state(&conn, "purged-barusan")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn gzip_roundtrip() {
        let data = b"SQLite format 3\x00halo dunia".repeat(1000);
        let enc = gzip_b64(&data).unwrap();
        assert_ne!(enc.len(), 0);
        assert_eq!(gunzip_b64(&enc).unwrap(), data);
    }

    #[tokio::test]
    async fn ensure_tables_migrates_stores_sha256_column() {
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        conn.execute(
            "CREATE TABLE stores (key TEXT PRIMARY KEY, data TEXT, updated_at INTEGER)",
            (),
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO stores (key, data, updated_at) VALUES ('users', '{}', 1)",
            (),
        )
        .await
        .unwrap();
        let store = TursoStore::with_conn(conn.clone());
        store.ensure_tables(&conn).await.unwrap();
        let hashes = store.list_store_hashes(&conn).await.unwrap();
        assert_eq!(
            hashes.get("users").map(String::as_str),
            Some(content_hash(b"{}").as_str())
        );
    }

    #[tokio::test]
    async fn put_store_if_changed_skips_identical_content() {
        let (store, conn) = mem().await;
        let v = serde_json::json!({"a": 1});
        assert!(
            store
                .put_store_if_changed(&conn, "users", &v)
                .await
                .unwrap()
        );
        let hash1 = store.list_store_hashes(&conn).await.unwrap()["users"].clone();
        assert!(
            !store
                .put_store_if_changed(&conn, "users", &v)
                .await
                .unwrap(),
            "isi sama tidak boleh ditulis ulang"
        );
        let hash2 = store.list_store_hashes(&conn).await.unwrap()["users"].clone();
        assert_eq!(hash1, hash2);
        assert!(
            store
                .put_store_if_changed(&conn, "users", &serde_json::json!({"a": 2}))
                .await
                .unwrap()
        );
        assert_ne!(
            store.list_store_hashes(&conn).await.unwrap()["users"],
            hash1
        );
    }

    #[tokio::test]
    async fn put_store_data_if_changed_skips_identical_content() {
        let (store, conn) = mem().await;
        let data = r#"{"a":1}"#;
        let hash = content_hash(data.as_bytes());
        assert!(
            store
                .put_store_data_if_changed(&conn, "users", data, &hash)
                .await
                .unwrap()
        );
        assert!(
            !store
                .put_store_data_if_changed(&conn, "users", data, &hash)
                .await
                .unwrap()
        );
        assert_eq!(
            store.load_store(&conn, "users").await.unwrap(),
            Some(serde_json::json!({"a": 1}))
        );
    }

    #[tokio::test]
    async fn database_files_roundtrip_and_hash_skip() {
        let (store, conn) = mem().await;
        assert!(
            store
                .put_database_file(
                    &conn,
                    "main/prefix.json",
                    "json",
                    r#"{"p":"!"}"#,
                    &content_hash(br#"{"p":"!"}"#)
                )
                .await
                .unwrap()
        );
        assert!(
            !store
                .put_database_file(
                    &conn,
                    "main/prefix.json",
                    "json",
                    r#"{"p":"!"}"#,
                    &content_hash(br#"{"p":"!"}"#)
                )
                .await
                .unwrap(),
            "hash sama = no-op"
        );
        let f = store
            .get_database_file(&conn, "main/prefix.json")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(f.kind, "json");
        assert_eq!(f.data, r#"{"p":"!"}"#);
        let metas = store.list_database_files(&conn).await.unwrap();
        assert_eq!(metas.len(), 1);
        assert_eq!(metas[0].path, "main/prefix.json");
        assert!(
            store
                .delete_database_file(&conn, "main/prefix.json")
                .await
                .unwrap()
        );
        assert!(
            !store
                .delete_database_file(&conn, "main/prefix.json")
                .await
                .unwrap()
        );
        assert!(
            store
                .get_database_file(&conn, "main/prefix.json")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn with_retry_retries_until_success_and_gives_up() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let n = AtomicUsize::new(0);
        let out: Result<u32> = with_retry(4, std::time::Duration::from_millis(1), || async {
            let i = n.fetch_add(1, Ordering::SeqCst);
            if i < 2 {
                Err(Error::Config("sementara".into()))
            } else {
                Ok(7)
            }
        })
        .await;
        assert_eq!(out.unwrap(), 7);
        assert_eq!(n.load(Ordering::SeqCst), 3);

        let n2 = AtomicUsize::new(0);
        let err: Result<u32> = with_retry(3, std::time::Duration::from_millis(1), || async {
            n2.fetch_add(1, Ordering::SeqCst);
            Err(Error::Config("gagal".into()))
        })
        .await;
        assert!(err.is_err());
        assert_eq!(n2.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn content_hash_stable_and_distinct() {
        assert_eq!(content_hash(b"abc"), content_hash(b"abc"));
        assert_ne!(content_hash(b"abc"), content_hash(b"abd"));
        assert_eq!(
            content_hash(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[tokio::test]
    #[ignore = "akses Turso nyata; set TURSO_URL/TURSO_AUTH_TOKEN lalu jalankan --ignored"]
    async fn live_turso_roundtrip_cleanup() {
        use std::time::{SystemTime, UNIX_EPOCH};
        oktz_core::env::Env::load_dotenv();
        let url = std::env::var("TURSO_URL").expect("TURSO_URL wajib");
        let token = std::env::var("TURSO_AUTH_TOKEN").expect("TURSO_AUTH_TOKEN wajib");
        let store = TursoStore::bare(url, token);
        let conn = with_retry(3, Duration::from_millis(500), || async {
            let c = store.connect().await?;
            store.ensure_tables(&c).await?;
            Ok(c)
        })
        .await
        .expect("connect + ensure_tables ke Turso nyata");
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let key = format!("__oktz_live_store_{}_{}", std::process::id(), stamp);
        let path = format!("__oktz_live_{}_{}.json", std::process::id(), stamp);
        let value = serde_json::json!({"live": true, "stamp": stamp});
        store
            .put_store_if_changed(&conn, &key, &value)
            .await
            .unwrap();
        assert!(
            !store
                .put_store_if_changed(&conn, &key, &value)
                .await
                .unwrap(),
            "isi sama = no-op"
        );
        assert_eq!(store.load_store(&conn, &key).await.unwrap(), Some(value));
        assert_eq!(
            store.list_store_hashes(&conn).await.unwrap().get(&key),
            Some(&content_hash(
                serde_json::to_string(&serde_json::json!({"live": true, "stamp": stamp}))
                    .unwrap()
                    .as_bytes()
            ))
        );
        let data = r#"{"ok":true}"#;
        let hash = content_hash(data.as_bytes());
        assert!(
            store
                .put_database_file(&conn, &path, "json", data, &hash)
                .await
                .unwrap()
        );
        assert!(
            !store
                .put_database_file(&conn, &path, "json", data, &hash)
                .await
                .unwrap()
        );
        let got = store
            .get_database_file(&conn, &path)
            .await
            .unwrap()
            .expect("row database_files kembali");
        assert_eq!(got.data, data);
        assert_eq!(got.sha256, hash);
        conn.execute("DELETE FROM stores WHERE key = ?1", [key.as_str()])
            .await
            .unwrap();
        assert!(store.delete_database_file(&conn, &path).await.unwrap());
    }

    #[tokio::test]
    async fn session_state_roundtrip_upsert_delete_list() {
        let (store, conn) = mem().await;
        assert_eq!(store.get_session_state(&conn, "main").await.unwrap(), None);

        store
            .put_session_state(&conn, "main", "creds-1", "db-b64-1", "sidik-1")
            .await
            .unwrap();
        store
            .put_session_state(&conn, "backup", "creds-2", "db-b64-2", "sidik-2")
            .await
            .unwrap();
        // UPSERT: tulis ulang scope sama tidak menduplikasi.
        store
            .put_session_state(&conn, "main", "creds-1b", "db-b64-1b", "sidik-1b")
            .await
            .unwrap();

        let st = store
            .get_session_state(&conn, "main")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(st.creds, "creds-1b");
        assert_eq!(st.db, "db-b64-1b");
        assert_eq!(st.ident, "sidik-1b");
        assert!(st.updated_at.is_some());

        let mut scopes = store.list_session_scopes(&conn).await.unwrap();
        scopes.sort();
        assert_eq!(scopes, vec!["backup".to_string(), "main".to_string()]);

        assert!(store.delete_session_state(&conn, "main").await.unwrap());
        assert!(!store.delete_session_state(&conn, "main").await.unwrap());
        assert_eq!(store.get_session_state(&conn, "main").await.unwrap(), None);
        assert_eq!(
            store.list_session_scopes(&conn).await.unwrap(),
            vec!["backup".to_string()]
        );
    }
}
