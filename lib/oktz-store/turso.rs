use oktz_core::error::{Error, Result};

/// Koneksi Turso/LibSQL.
///
/// Produksi: `Builder::new_remote(url, token)` — pure HTTP (Hrana), tanpa
/// proses C. Test: `with_conn` supaya `:memory:` bisa dipakai tanpa jaringan.
///
/// Skema tabel Turso yang dipakai bot:
/// - `stores(key TEXT PRIMARY KEY, data TEXT, updated_at INTEGER)` — blob JSON
///   per store (`users`, `groups`, `settings`, ...).
/// - `session_creds(scope TEXT PRIMARY KEY, creds TEXT, updated_at INTEGER)`.
/// - `session_keys(scope, category, id, data, updated_at, PK(scope,category,id))`.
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

    /// Membuat tabel bila belum ada — idempoten.
    pub async fn ensure_tables(&self, conn: &libsql::Connection) -> Result<()> {
        for sql in [
            "CREATE TABLE IF NOT EXISTS stores (key TEXT PRIMARY KEY, data TEXT, updated_at INTEGER)",
            "CREATE TABLE IF NOT EXISTS session_creds (scope TEXT PRIMARY KEY, creds TEXT, updated_at INTEGER)",
            "CREATE TABLE IF NOT EXISTS session_keys (scope TEXT, category TEXT, id TEXT, data TEXT, updated_at INTEGER, PRIMARY KEY (scope, category, id))",
            "CREATE TABLE IF NOT EXISTS session_state (scope TEXT PRIMARY KEY, creds TEXT, db TEXT, ident TEXT, updated_at INTEGER)",
        ] {
            conn.execute(sql, ())
                .await
                .map_err(turso_err("ensure_tables"))?;
        }
        Ok(())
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
        let data = serde_json::to_string(v).map_err(Error::from)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        conn.execute(
            "INSERT INTO stores (key, data, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
            [key, data.as_str(), &now.to_string()],
        )
        .await
        .map_err(turso_err("put_store"))?;
        Ok(())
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

    /// Statistik `session_keys` per kategori.
    pub async fn session_key_stats(
        &self,
        conn: &libsql::Connection,
        scope: &str,
    ) -> Result<Vec<(String, i64, i64)>> {
        let mut rows = conn
            .query(
                "SELECT category, COUNT(*), SUM(LENGTH(data)) FROM session_keys WHERE scope = ?1 GROUP BY category",
                [scope],
            )
            .await
            .map_err(turso_err("session_key_stats"))?;
        let mut out = Vec::new();
        while let Some(row) = rows
            .next()
            .await
            .map_err(turso_err("session_key_stats next"))?
        {
            out.push((
                row.get::<String>(0).map_err(turso_err("stats cat"))?,
                row.get::<i64>(1).map_err(turso_err("stats cnt"))?,
                row.get::<i64>(2).map_err(turso_err("stats bytes"))?,
            ));
        }
        Ok(out)
    }

    /// UPSERT generik tabel mirror session — `v` = seluruh row sebagai JSON.
    ///
    /// `pub(crate)` juga dipakai `oktz-wa` yang membaca SQLite lokal via
    /// diesel lalu menyalinnya ke sini (mirror per-baris, plan Task 3).
    ///
    /// Nama tabel divalidasi `[a-zA-Z0-9_]` sebelum masuk SQL — pemanggil
    /// memakai konstanta, tapi fungsi ini `pub` (review M5).
    pub async fn upsert_mirror_rows(
        &self,
        conn: &libsql::Connection,
        table: &str,
        rows: &[(i64, &serde_json::Value)],
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        if !table
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || table.is_empty()
        {
            return Err(Error::Config(format!(
                "turso: nama tabel mirror tidak sah: {table:?}"
            )));
        }
        conn.execute(
            &format!("CREATE TABLE IF NOT EXISTS {table} (k INTEGER PRIMARY KEY, v TEXT)"),
            (),
        )
        .await
        .map_err(turso_err(&format!("buat tabel {table}")))?;
        // Satu statement multi-VALUES per chunk — N round-trip jadi N/chunk
        // (review I2; ribuan row session = ribuan HTTP request kalau per-baris).
        const CHUNK: usize = 100;
        for chunk in rows.chunks(CHUNK) {
            let mut sql = format!("INSERT INTO {table} (k, v) VALUES ");
            for (i, (_, json)) in chunk.iter().enumerate() {
                if i > 0 {
                    sql.push_str(", ");
                }
                // Escaping satu-satunya: kutip ganda di dalam JSON string.
                let data = serde_json::to_string(json).map_err(Error::from)?;
                let escaped = data.replace('\'', "''");
                sql.push_str(&format!("({}, '{}')", chunk[i].0, escaped));
            }
            sql.push_str(" ON CONFLICT(k) DO UPDATE SET v = excluded.v");
            conn.execute(&sql, ())
                .await
                .map_err(turso_err(&format!("upsert {table}")))?;
        }
        Ok(())
    }

    /// UPSERT satu baris (pembungkus `upsert_mirror_rows`).
    pub async fn upsert_mirror_row(
        &self,
        conn: &libsql::Connection,
        table: &str,
        k: i64,
        row_json: &serde_json::Value,
    ) -> Result<()> {
        self.upsert_mirror_rows(conn, table, &[(k, row_json)]).await
    }

    /// Snapshot sesi utuh: creds.json + db SQLite (gzip+base64) + sidik
    /// identitas — satu row per scope. Pengganti `session_creds` +
    /// `session_keys` + tabel mirror per-baris.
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

    /// Bersihkan snapshot basi: scope non-`main` + isi tabel legacy
    /// `session_creds`/`session_keys`. `main` (sesi aktif) TIDAK disentuh.
    /// Backup `purged-<ms>` yang lebih muda dari 24 jam dipertahankan karena
    /// masih jadi satu-satunya jalur pulih manual.
    /// `(jumlah backup terhapus, legacy ada isinya)`.
    pub async fn clear_session_backups(
        &self,
        conn: &libsql::Connection,
        now_ms: i64,
    ) -> Result<(usize, bool)> {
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
        let mut legacy = false;
        for sql in ["DELETE FROM session_creds", "DELETE FROM session_keys"] {
            let n = conn
                .execute(sql, ())
                .await
                .map_err(turso_err("clear_session_backups legacy"))?;
            legacy = legacy || n > 0;
        }
        Ok((removed, legacy))
    }
}

/// Isi satu row `session_state`.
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
    async fn upsert_mirror_row_upserts_not_duplicates() {
        let (store, conn) = mem().await;
        store
            .upsert_mirror_row(
                &conn,
                "identities",
                0,
                &serde_json::json!({"a":"satu","b":"0102"}),
            )
            .await
            .unwrap();
        store
            .upsert_mirror_row(&conn, "identities", 1, &serde_json::json!({"a":"dua"}))
            .await
            .unwrap();
        store
            .upsert_mirror_row(
                &conn,
                "identities",
                1,
                &serde_json::json!({"a":"dua-revisi"}),
            )
            .await
            .unwrap();
        let mut rows = conn
            .query("SELECT COUNT(*) FROM identities", ())
            .await
            .unwrap();
        let cnt: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(cnt, 2, "upsert tidak boleh menduplikasi row");
        let mut rows2 = conn
            .query("SELECT v FROM identities WHERE k = 1", ())
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(
            &rows2
                .next()
                .await
                .unwrap()
                .unwrap()
                .get::<String>(0)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(v["a"], "dua-revisi");
    }

    #[tokio::test]
    async fn session_key_stats_empty() {
        let (store, conn) = mem().await;
        let s = store.session_key_stats(&conn, "main").await.unwrap();
        assert!(s.is_empty());
    }

    #[tokio::test]
    async fn clear_session_backups_keeps_main_and_legacy_untouched() {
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
        conn.execute(
            "INSERT INTO session_creds (scope, creds, updated_at) VALUES ('main', 'x', 1)",
            (),
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO session_keys (scope, category, id, data, updated_at) VALUES ('main', 'session', 'k', 'v', 1)",
            (),
        )
        .await
        .unwrap();

        let (backups, legacy) = store
            .clear_session_backups(&conn, 2_000_000_000_000)
            .await
            .unwrap();
        assert_eq!(backups, 2, "dua scope purged-* terhapus");
        assert!(legacy, "tabel legacy dibersihkan");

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

        // Kedua kali = no-op.
        let (b2, l2) = store
            .clear_session_backups(&conn, 2_000_000_000_000)
            .await
            .unwrap();
        assert_eq!((b2, l2), (0, false));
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

        let (removed, _) = store.clear_session_backups(&conn, now).await.unwrap();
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
