use oktz_core::error::Result;
use serde_json::Value;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CleanupReport {
    pub msg_secrets: u64,
    pub sent_messages: u64,
    pub pending_inbound: u64,
    pub prekey_rusak: u64,
    pub identity_rusak: u64,
    pub sesi_kosong: u64,
    pub sesi_yatim: u64,
    pub child_basi: u64,
    pub registry_basi: u64,
    pub base_basi: u64,
}

impl CleanupReport {
    pub fn total(&self) -> u64 {
        self.msg_secrets
            + self.sent_messages
            + self.pending_inbound
            + self.prekey_rusak
            + self.identity_rusak
            + self.sesi_kosong
            + self.sesi_yatim
            + self.child_basi
            + self.registry_basi
            + self.base_basi
    }
}

const HARI: i64 = 86_400;
const REGISTRY_FRESH: i64 = 7 * HARI;
/// `sent_messages` hanya dibutuhkan untuk retry receipt (selaras TTL 2 jam).
const SENT_TTL: i64 = 7_200;
/// `pending_inbound_messages` >24 jam dianggap usang.
const PENDING_TTL: i64 = HARI;
/// `base_keys` adalah kunci sekali pakai saat handshake sesi (2 jam cukup).
const BASE_TTL: i64 = 7_200;
/// `sender_key_devices` dan `device_registry` yang tidak aktif >14 hari dibersihkan.
const CHILD_TTL: i64 = 14 * HARI;

pub async fn bersihkan(db_path: &str, now_secs: i64) -> Result<CleanupReport> {
    if !std::path::Path::new(db_path).exists() {
        return Ok(CleanupReport::default());
    }
    let path = db_path.to_string();
    tokio::task::spawn_blocking(move || bersihkan_lanjutan(&path, now_secs))
        .await
        .map_err(|e| oktz_core::error::Error::Config(format!("session_cleanup join: {e}")))?
}

fn bersihkan_lanjutan(db_path: &str, now: i64) -> Result<CleanupReport> {
    use diesel::connection::Connection;
    use diesel::sql_types::{Integer, Text};
    use diesel::{QueryableByName, RunQueryDsl};

    #[derive(QueryableByName)]
    struct PrekeyRow {
        #[diesel(sql_type = Integer)]
        id: i32,
        #[diesel(sql_type = Integer)]
        device_id: i32,
        #[diesel(sql_type = diesel::sql_types::Binary)]
        key: Vec<u8>,
    }
    #[derive(QueryableByName)]
    struct AddressRow {
        #[diesel(sql_type = Text)]
        address: String,
        #[diesel(sql_type = Integer)]
        device_id: i32,
    }
    #[derive(QueryableByName)]
    struct RegistryRow {
        #[diesel(sql_type = Text)]
        user_id: String,
        #[diesel(sql_type = Text)]
        devices_json: String,
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        updated_at: i64,
    }

    let mut conn = diesel::sqlite::SqliteConnection::establish(db_path)
        .map_err(|e| oktz_core::error::Error::Config(format!("session_cleanup buka: {e}")))?;
    diesel::sql_query("PRAGMA busy_timeout = 5000")
        .execute(&mut conn)
        .map_err(|e| oktz_core::error::Error::Config(format!("session_cleanup busy: {e}")))?;
    let _ = diesel::sql_query("PRAGMA cache_size = -512").execute(&mut conn);

    // Tabel ephemeral/sekali-pakai dibersihkan di koneksi Diesel yang sama
    // (menghindari membuka engine libsql lokal kedua setiap siklus prune).
    let mut out = CleanupReport {
        msg_secrets: diesel::sql_query(
            "DELETE FROM msg_secrets WHERE expires_at != 0 AND expires_at <= ?1",
        )
        .bind::<diesel::sql_types::BigInt, _>(now)
        .execute(&mut conn)
        .unwrap_or(0) as u64,
        sent_messages: diesel::sql_query("DELETE FROM sent_messages WHERE created_at < ?1")
            .bind::<diesel::sql_types::BigInt, _>(now.saturating_sub(SENT_TTL))
            .execute(&mut conn)
            .unwrap_or(0) as u64,
        pending_inbound: diesel::sql_query(
            "DELETE FROM pending_inbound_messages WHERE inserted_at < ?1",
        )
        .bind::<diesel::sql_types::BigInt, _>(now.saturating_sub(PENDING_TTL))
        .execute(&mut conn)
        .unwrap_or(0) as u64,
        ..Default::default()
    };

    // Buang prekey sekali-pakai yang tidak terunggah (yatim akibat gagal upload
    // sebelum watermark first_unupload_pre_key_id maju). Prekey valid yang sudah
    // terunggah (`uploaded = 1`) TIDAK disentuh agar pkmsg masuk tetap aman.
    let prekey_yatim = diesel::sql_query(
        "DELETE FROM prekeys WHERE uploaded = 0 AND EXISTS (\
            SELECT 1 FROM device d WHERE d.id = prekeys.device_id \
            AND d.first_unupload_pre_key_id > 0 \
            AND prekeys.id < d.first_unupload_pre_key_id\
        )",
    )
    .execute(&mut conn)
    .unwrap_or(0) as u64;
    out.prekey_rusak += prekey_yatim;

    let prekeys: Vec<PrekeyRow> = diesel::sql_query("SELECT id, device_id, key FROM prekeys")
        .load(&mut conn)
        .unwrap_or_default();
    for row in prekeys {
        if wacore::libsignal::protocol::PreKeyRecord::deserialize(&row.key).is_err() {
            diesel::sql_query("DELETE FROM prekeys WHERE id = ?1 AND device_id = ?2")
                .bind::<Integer, _>(row.id)
                .bind::<Integer, _>(row.device_id)
                .execute(&mut conn)
                .map_err(|e| oktz_core::error::Error::Config(format!("hapus prekey: {e}")))?;
            out.prekey_rusak += 1;
        }
    }

    out.identity_rusak = diesel::sql_query("DELETE FROM identities WHERE length(key) <> 32")
        .execute(&mut conn)
        .unwrap_or(0) as u64;
    out.sesi_kosong = diesel::sql_query("DELETE FROM sessions WHERE length(record) = 0")
        .execute(&mut conn)
        .unwrap_or(0) as u64;

    let rows: Vec<RegistryRow> =
        diesel::sql_query("SELECT user_id, devices_json, updated_at FROM device_registry")
            .load(&mut conn)
            .unwrap_or_default();
    let mut registry: std::collections::HashMap<String, std::collections::HashSet<u16>> =
        std::collections::HashMap::new();
    for row in rows {
        if row.updated_at < now.saturating_sub(REGISTRY_FRESH) {
            continue;
        }
        let Ok(Value::Array(devices)) =
            serde_json::from_str::<serde_json::Value>(&row.devices_json)
        else {
            continue;
        };
        if devices.is_empty() {
            continue;
        }
        let ids: std::collections::HashSet<u16> = devices
            .iter()
            .filter_map(|d| d.get("device_id")?.as_u64())
            .map(|d| d as u16)
            .collect();
        if !ids.is_empty() {
            registry.entry(row.user_id).or_default().extend(ids);
        }
    }
    if !registry.is_empty() {
        let addresses: Vec<AddressRow> =
            diesel::sql_query("SELECT address, device_id FROM sessions")
                .load(&mut conn)
                .unwrap_or_default();
        for row in addresses {
            let Some((user, device)) = pecah_alamat(&row.address) else {
                continue;
            };
            let Some(devices) = registry.get(&user) else {
                continue;
            };
            if devices.contains(&device) {
                continue;
            }
            for sql in [
                "DELETE FROM sessions WHERE address = ?1 AND device_id = ?2",
                "DELETE FROM identities WHERE address = ?1 AND device_id = ?2",
            ] {
                diesel::sql_query(sql)
                    .bind::<Text, _>(&row.address)
                    .bind::<Integer, _>(row.device_id)
                    .execute(&mut conn)
                    .map_err(|e| {
                        oktz_core::error::Error::Config(format!("hapus sesi yatim: {e}"))
                    })?;
            }
            out.sesi_yatim += 1;
        }
    }

    out.child_basi = diesel::sql_query("DELETE FROM sender_key_devices WHERE updated_at < ?1")
        .bind::<diesel::sql_types::BigInt, _>(now.saturating_sub(CHILD_TTL))
        .execute(&mut conn)
        .unwrap_or(0) as u64;
    out.registry_basi = diesel::sql_query("DELETE FROM device_registry WHERE updated_at < ?1")
        .bind::<Integer, _>((now.saturating_sub(CHILD_TTL)) as i32)
        .execute(&mut conn)
        .unwrap_or(0) as u64;
    out.base_basi = diesel::sql_query("DELETE FROM base_keys WHERE created_at < ?1")
        .bind::<Integer, _>((now.saturating_sub(BASE_TTL)) as i32)
        .execute(&mut conn)
        .unwrap_or(0) as u64;
    // Metadata grup yang tidak aktif >14 hari dibersihkan (akan di-fetch ulang
    // otomatis jika grup aktif kembali).
    let _ = diesel::sql_query("DELETE FROM group_metadata WHERE updated_at < ?1")
        .bind::<diesel::sql_types::BigInt, _>(now.saturating_sub(CHILD_TTL))
        .execute(&mut conn);

    // Kembalikan halaman WAL dan page-cache SQLite ke OS/allocator setelah prune.
    let _ = diesel::sql_query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&mut conn);
    let _ = diesel::sql_query("PRAGMA incremental_vacuum(256)").execute(&mut conn);
    let _ = diesel::sql_query("PRAGMA shrink_memory").execute(&mut conn);
    Ok(out)
}

fn pecah_alamat(address: &str) -> Option<(String, u16)> {
    let tanpa = address.strip_suffix(".0").unwrap_or(address);
    let user_dev = tanpa.split_once('@').map_or(tanpa, |(u, _)| u);
    let (user, device) = user_dev.rsplit_once(':')?;
    let device: u16 = device.parse().ok()?;
    if user.is_empty() || device == 0 {
        return None;
    }
    Some((user.to_string(), device))
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::connection::Connection;
    use diesel::prelude::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn db_uji() -> String {
        let path = std::env::temp_dir().join(format!(
            "oktz-cleanup-{}-{}.db",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        path.to_string_lossy().to_string()
    }

    fn conn(db: &str) -> diesel::sqlite::SqliteConnection {
        diesel::sqlite::SqliteConnection::establish(db).unwrap()
    }

    fn exec(db: &str, sql: &str) {
        diesel::sql_query(sql).execute(&mut conn(db)).unwrap();
    }

    fn buat_tabel(db: &str) {
        for sql in [
            "CREATE TABLE sessions (address TEXT NOT NULL, record BLOB NOT NULL, device_id INTEGER NOT NULL DEFAULT 1, PRIMARY KEY (address, device_id))",
            "CREATE TABLE identities (address TEXT NOT NULL, key BLOB NOT NULL, device_id INTEGER NOT NULL DEFAULT 1, PRIMARY KEY (address, device_id))",
            "CREATE TABLE prekeys (id INTEGER NOT NULL, key BLOB NOT NULL, uploaded BOOLEAN NOT NULL DEFAULT 0, device_id INTEGER NOT NULL DEFAULT 1, PRIMARY KEY (id, device_id))",
            "CREATE TABLE sender_key_devices (group_jid TEXT NOT NULL, device_jid TEXT NOT NULL, has_key INTEGER NOT NULL DEFAULT 0, device_id INTEGER NOT NULL DEFAULT 1, updated_at BIGINT NOT NULL DEFAULT 0, PRIMARY KEY (group_jid, device_jid, device_id))",
            "CREATE TABLE device_registry (user_id TEXT NOT NULL, devices_json TEXT NOT NULL, timestamp INTEGER NOT NULL, phash TEXT, device_id INTEGER NOT NULL DEFAULT 1, updated_at INTEGER NOT NULL DEFAULT 0, raw_id INTEGER, PRIMARY KEY (user_id, device_id))",
            "CREATE TABLE base_keys (address TEXT NOT NULL, message_id TEXT NOT NULL, base_key BLOB NOT NULL, device_id INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (address, message_id, device_id))",
            "CREATE TABLE msg_secrets (chat TEXT NOT NULL, sender TEXT NOT NULL, msg_id TEXT NOT NULL, secret BLOB NOT NULL, device_id INTEGER NOT NULL DEFAULT 1, expires_at BIGINT NOT NULL DEFAULT 0, message_ts BIGINT NOT NULL DEFAULT 0, PRIMARY KEY (chat, sender, msg_id, device_id))",
            "CREATE TABLE sent_messages (chat_jid TEXT NOT NULL, message_id TEXT NOT NULL, payload BLOB NOT NULL, created_at INTEGER NOT NULL, device_id INTEGER NOT NULL DEFAULT 1)",
            "CREATE TABLE pending_inbound_messages (chat TEXT NOT NULL, sender TEXT NOT NULL, id TEXT NOT NULL, message BLOB NOT NULL, device_id INTEGER NOT NULL DEFAULT 1, inserted_at BIGINT NOT NULL DEFAULT 0)",
        ] {
            exec(db, sql);
        }
    }

    fn prekey_valid_bytes() -> Vec<u8> {
        use wacore::libsignal::protocol::{KeyPair, PreKeyRecord, PrivateKey};
        let private = PrivateKey::deserialize(&[7u8; 32]).unwrap();
        let public = private.public_key().unwrap();
        let kp = KeyPair::new(public, private);
        PreKeyRecord::new(1.into(), &kp).serialize().unwrap()
    }

    fn tulis_prekey(db: &str, id: i32, bytes: &[u8]) {
        tulis_prekey_dev(db, id, 1, bytes);
    }

    fn tulis_prekey_dev(db: &str, id: i32, device_id: i32, bytes: &[u8]) {
        use diesel::sql_types::{Binary, Integer};
        diesel::sql_query(
            "INSERT INTO prekeys (id, key, uploaded, device_id) VALUES (?1, ?2, 0, ?3)",
        )
        .bind::<Integer, _>(id)
        .bind::<Binary, _>(bytes)
        .bind::<Integer, _>(device_id)
        .execute(&mut conn(db))
        .unwrap();
    }

    fn baca_prekey_ada(db: &str, id: i32) -> bool {
        baca_prekey_ada_dev(db, id, 1)
    }

    fn baca_prekey_ada_dev(db: &str, id: i32, device_id: i32) -> bool {
        use diesel::sql_types::Integer;
        #[derive(diesel::QueryableByName)]
        struct Baris {
            #[diesel(sql_type = Integer)]
            id: i32,
        }
        let rows: Vec<Baris> =
            diesel::sql_query("SELECT id FROM prekeys WHERE id = ?1 AND device_id = ?2")
                .bind::<Integer, _>(id)
                .bind::<Integer, _>(device_id)
                .load(&mut conn(db))
                .unwrap();
        rows.first().is_some_and(|r| r.id == id)
    }

    #[tokio::test]
    async fn prekey_rusak_dihapus_yang_valid_utuh() {
        let db = db_uji();
        buat_tabel(&db);
        exec(
            &db,
            "INSERT INTO prekeys (id, key, uploaded, device_id) VALUES (1, x'78', 0, 1)",
        );
        tulis_prekey(&db, 2, &prekey_valid_bytes());
        let r = bersihkan(&db, 1_700_000_000).await.unwrap();
        assert_eq!(r.prekey_rusak, 1);
        assert!(baca_prekey_ada(&db, 2), "prekey valid tidak boleh dihapus");
        assert!(!baca_prekey_ada(&db, 1), "prekey rusak dihapus");
    }

    #[tokio::test]
    async fn prekey_rusak_hanya_dihapus_untuk_device_yang_sama() {
        let db = db_uji();
        buat_tabel(&db);
        exec(
            &db,
            "INSERT INTO prekeys (id, key, uploaded, device_id) VALUES (1, x'78', 0, 1)",
        );
        tulis_prekey_dev(&db, 1, 2, &prekey_valid_bytes());
        let r = bersihkan(&db, 1_700_000_000).await.unwrap();
        assert_eq!(r.prekey_rusak, 1);
        assert!(!baca_prekey_ada_dev(&db, 1, 1));
        assert!(baca_prekey_ada_dev(&db, 1, 2), "device lain tetap utuh");
    }

    #[tokio::test]
    async fn sesi_yatim_hanya_dihapus_dengan_registry_segar() {
        let db = db_uji();
        buat_tabel(&db);
        exec(
            &db,
            "INSERT INTO sessions (address, record, device_id) VALUES ('6281:5@s.whatsapp.net.0', x'01', 1)",
        );
        exec(
            &db,
            "INSERT INTO device_registry (user_id, devices_json, timestamp, device_id, updated_at) VALUES ('6281', '[{\"device_id\":0}]', 100, 1, 86500)",
        );
        let r = bersihkan(&db, 100 + 86_400).await.unwrap();
        assert_eq!(r.sesi_yatim, 1);

        let db2 = db_uji();
        buat_tabel(&db2);
        exec(
            &db2,
            "INSERT INTO sessions (address, record, device_id) VALUES ('6282:5@s.whatsapp.net.0', x'01', 1)",
        );
        exec(
            &db2,
            "INSERT INTO device_registry (user_id, devices_json, timestamp, device_id, updated_at) VALUES ('6282', '[{\"device_id\":5}]', 100, 1, 86500)",
        );
        let r = bersihkan(&db2, 100 + 86_400).await.unwrap();
        assert_eq!(r.sesi_yatim, 0, "device masih ada");
    }

    #[tokio::test]
    async fn registry_basi_tidak_menghapus_sesi() {
        let db = db_uji();
        buat_tabel(&db);
        exec(
            &db,
            "INSERT INTO sessions (address, record, device_id) VALUES ('6283:5@s.whatsapp.net.0', x'01', 1)",
        );
        exec(
            &db,
            "INSERT INTO device_registry (user_id, devices_json, timestamp, device_id, updated_at) VALUES ('6283', '[{\"device_id\":0}]', 100, 1, 100)",
        );
        let r = bersihkan(&db, 100 + 30 * 86_400).await.unwrap();
        assert_eq!(r.sesi_yatim, 0);
    }

    #[tokio::test]
    async fn child_basi_dan_registry_basi_dihapus() {
        let db = db_uji();
        buat_tabel(&db);
        exec(
            &db,
            "INSERT INTO sender_key_devices (group_jid, device_jid, has_key, device_id, updated_at) VALUES ('g@g.us', '6281:5@s.whatsapp.net', 1, 1, 100)",
        );
        exec(
            &db,
            "INSERT INTO device_registry (user_id, devices_json, timestamp, device_id, updated_at) VALUES ('6284', '[]', 100, 1, 100)",
        );
        let r = bersihkan(&db, 100 + 31 * 86_400).await.unwrap();
        assert_eq!(r.child_basi, 1);
        assert_eq!(r.registry_basi, 1);
    }

    #[tokio::test]
    async fn identitas_rusak_dan_sesi_kosong_dihapus() {
        let db = db_uji();
        buat_tabel(&db);
        exec(
            &db,
            "INSERT INTO identities (address, key, device_id) VALUES ('a', x'00', 1), ('b', x'000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f', 1)",
        );
        exec(
            &db,
            "INSERT INTO sessions (address, record, device_id) VALUES ('kosong', x'', 1)",
        );
        let r = bersihkan(&db, 1_700_000_000).await.unwrap();
        assert_eq!(r.identity_rusak, 1);
        assert_eq!(r.sesi_kosong, 1);
    }

    #[tokio::test]
    async fn prekey_yatim_tidak_terunggah_dan_metadata_grup_basi_dibersihkan() {
        let db = db_uji();
        buat_tabel(&db);
        exec(
            &db,
            "CREATE TABLE IF NOT EXISTS device (id INTEGER PRIMARY KEY, first_unupload_pre_key_id INTEGER)",
        );
        exec(
            &db,
            "CREATE TABLE IF NOT EXISTS group_metadata (group_jid TEXT, device_id INTEGER, updated_at INTEGER)",
        );
        exec(
            &db,
            "INSERT INTO device (id, first_unupload_pre_key_id) VALUES (1, 10)",
        );
        let valid = prekey_valid_bytes();
        // id=5 uploaded=0 (< 10) -> yatim, harus dihapus.
        tulis_prekey(&db, 5, &valid);
        // id=12 uploaded=0 (>= 10) -> masih antri upload, tidak boleh dihapus.
        tulis_prekey(&db, 12, &valid);
        // id=6 uploaded=1 (< 10) -> sudah diunggah ke server, harus tetap utuh.
        {
            use diesel::sql_types::Binary;
            diesel::sql_query(
                "INSERT INTO prekeys (id, key, uploaded, device_id) VALUES (6, ?1, 1, 1)",
            )
            .bind::<Binary, _>(&valid)
            .execute(&mut conn(&db))
            .unwrap();
        }
        let now = 1_700_000_000i64;
        exec(
            &db,
            &format!(
                "INSERT INTO group_metadata (group_jid, device_id, updated_at) VALUES ('lama@g.us', 1, {}), ('baru@g.us', 1, {})",
                now - 20 * 86_400,
                now - 60,
            ),
        );

        let r = bersihkan(&db, now).await.unwrap();
        assert_eq!(r.prekey_rusak, 1);
        assert!(!baca_prekey_ada(&db, 5), "prekey yatim harus dihapus");
        assert!(baca_prekey_ada(&db, 6), "prekey uploaded=1 tetap utuh");
        assert!(
            baca_prekey_ada(&db, 12),
            "prekey >= first_unupload tetap utuh"
        );

        #[derive(diesel::QueryableByName)]
        struct GrupBaris {
            #[diesel(sql_type = diesel::sql_types::Text)]
            group_jid: String,
        }
        let sisa_grup: Vec<GrupBaris> = diesel::sql_query("SELECT group_jid FROM group_metadata")
            .load(&mut conn(&db))
            .unwrap();
        assert_eq!(sisa_grup.len(), 1);
        assert_eq!(sisa_grup[0].group_jid, "baru@g.us");
    }
}
