use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use oktz_core::config::Config;
use oktz_store::turso::{SessionState, TursoStore};
use serde_json::Value;

use crate::pairing_run;

pub struct BootOptions<'a> {
    pub cfg: &'a Config,
    pub creds_path: PathBuf,
    pub db_path: PathBuf,
    pub pairing_hold_secs: u64,
}

fn has_b64(v: Option<&Value>) -> bool {
    match v {
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Object(o)) => {
            o.get("type").and_then(Value::as_str) == Some("Buffer")
                && o.get("data")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
        }
        _ => false,
    }
}

pub fn creds_ready(raw: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    let paired = v.get("registered").and_then(Value::as_bool) == Some(true)
        || v.get("account").is_some_and(Value::is_object);
    if !paired {
        return false;
    }
    if !v
        .pointer("/me/id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return false;
    }
    if !v
        .get("registrationId")
        .is_some_and(|n| n.is_u64() || n.is_i64())
    {
        return false;
    }
    for path in [
        "/noiseKey/public",
        "/noiseKey/private",
        "/signedIdentityKey/public",
        "/signedIdentityKey/private",
        "/signedPreKey/keyPair/public",
        "/signedPreKey/keyPair/private",
        "/signedPreKey/signature",
        "/advSecretKey",
    ] {
        if !has_b64(v.pointer(path)) {
            return false;
        }
    }
    crate::creds::inspect_creds(raw).is_ok()
}

pub fn creds_ready_file(path: &Path) -> bool {
    fs::read_to_string(path)
        .map(|raw| creds_ready(&raw))
        .unwrap_or(false)
}

pub fn resolve_creds_path(base: &Path) -> PathBuf {
    let utama = base.join("storage/session/creds.json");
    let akar_tetangga = base
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf);
    let tetangga = akar_tetangga
        .as_ref()
        .map(|p| p.join("storage/session/creds.json"))
        .unwrap_or_else(|| base.join("../storage/session/creds.json"));
    if utama.exists() {
        return utama;
    }
    if tetangga.exists()
        || akar_tetangga
            .as_ref()
            .is_some_and(|p| p.join("storage").exists())
        || (!akar_tetangga.is_some() && base.join("../storage").exists())
    {
        return tetangga;
    }
    utama
}

pub fn restore_allowed(creds_ready: bool, logout_marker: bool, turso_active: bool) -> bool {
    !creds_ready && !logout_marker && turso_active
}

pub fn should_replace_db(remote_updated_at: Option<i64>, local_mtime_ms: Option<i64>) -> bool {
    match (remote_updated_at, local_mtime_ms) {
        (Some(remote), Some(local)) => remote >= local,
        _ => true,
    }
}

fn file_mtime_ms(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as i64)
}

pub fn restore_snapshot(creds_path: &Path, db_path: &Path, snapshot: &SessionState) -> Result<()> {
    if !creds_ready(&snapshot.creds) {
        bail!("creds Turso belum paired atau tidak lengkap");
    }
    let db_bytes = if snapshot.db.trim().is_empty() {
        None
    } else {
        Some(
            oktz_store::gunzip_b64(&snapshot.db)
                .with_context(|| "db Turso tidak bisa di-gunzip")?,
        )
    };
    let replace_db =
        db_bytes.is_some() && should_replace_db(snapshot.updated_at, file_mtime_ms(db_path));
    write_restore_artifacts(
        creds_path,
        snapshot.creds.as_bytes(),
        db_path,
        db_bytes.as_deref(),
        &snapshot.ident,
        replace_db,
    )
}

type WriteFn = dyn Fn(&Path, &[u8], u32) -> io::Result<()>;

static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn write_restore_artifacts_with(
    creds_path: &Path,
    creds_raw: &[u8],
    db_path: &Path,
    db_bytes: Option<&[u8]>,
    ident: &str,
    replace_db: bool,
    write: &WriteFn,
) -> Result<()> {
    struct Target<'a> {
        path: &'a Path,
        bytes: &'a [u8],
        is_db: bool,
    }

    let marker_path = db_path.with_extension("ident");
    let marker_path = marker_path.as_path();
    let mut targets = Vec::new();
    let pakai_db = replace_db && db_bytes.is_some();
    if pakai_db && let Some(bytes) = db_bytes {
        targets.push(Target {
            path: db_path,
            bytes,
            is_db: true,
        });
    }
    targets.push(Target {
        path: creds_path,
        bytes: creds_raw,
        is_db: false,
    });
    if pakai_db && !ident.is_empty() {
        targets.push(Target {
            path: marker_path,
            bytes: ident.as_bytes(),
            is_db: false,
        });
    }
    for t in &targets {
        if let Some(parent) = t.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
    }

    let mut backups: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut applied: Vec<PathBuf> = Vec::new();
    let backup = |path: &Path, backups: &mut Vec<(PathBuf, PathBuf)>| -> Result<()> {
        if !path.exists() {
            return Ok(());
        }
        let mut cad = path.as_os_str().to_os_string();
        cad.push(format!(
            ".cadangan-{}-{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let cad = PathBuf::from(cad);
        fs::copy(path, &cad).with_context(|| format!("backup {}", path.display()))?;
        backups.push((path.to_path_buf(), cad));
        Ok(())
    };
    let hasil = (|| -> Result<()> {
        for t in &targets {
            let sidecars: Vec<PathBuf> = if t.is_db {
                ["-wal", "-shm", "-journal"]
                    .into_iter()
                    .map(|suffix| {
                        let mut sidecar = t.path.as_os_str().to_os_string();
                        sidecar.push(suffix);
                        PathBuf::from(sidecar)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            for sidecar in &sidecars {
                backup(sidecar, &mut backups)?;
            }
            backup(t.path, &mut backups)?;
            for sidecar in &sidecars {
                let _ = fs::remove_file(sidecar);
            }
            write(t.path, t.bytes, 0o600).with_context(|| format!("tulis {}", t.path.display()))?;
            applied.push(t.path.to_path_buf());
        }
        Ok(())
    })();

    if let Err(e) = hasil {
        for path in applied.iter().rev() {
            let _ = fs::remove_file(path);
        }
        for (path, cad) in backups.iter().rev() {
            let _ = fs::remove_file(path);
            let _ = fs::rename(cad, path);
        }
        return Err(e);
    }
    for (_, cad) in backups {
        let _ = fs::remove_file(cad);
    }
    Ok(())
}

pub fn write_restore_artifacts(
    creds_path: &Path,
    creds_raw: &[u8],
    db_path: &Path,
    db_bytes: Option<&[u8]>,
    ident: &str,
    replace_db: bool,
) -> Result<()> {
    write_restore_artifacts_with(
        creds_path,
        creds_raw,
        db_path,
        db_bytes,
        ident,
        replace_db,
        &atomic_write,
    )
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let tmp = PathBuf::from(tmp);
    let hasil = (|| -> io::Result<()> {
        fs::write(&tmp, bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if hasil.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    hasil
}

pub fn quarantine_broken_creds(creds_path: &Path) -> Result<Option<PathBuf>> {
    if !creds_path.exists() || creds_ready_file(creds_path) {
        return Ok(None);
    }
    let mut nama = creds_path.as_os_str().to_os_string();
    nama.push(format!(".broken-{}", pairing_run::now_ms()));
    let tujuan = PathBuf::from(nama);
    fs::rename(creds_path, &tujuan)
        .with_context(|| format!("pindah creds rusak {}", creds_path.display()))?;
    Ok(Some(tujuan))
}

async fn restore_from_turso(opts: &BootOptions<'_>) -> Result<()> {
    let store = TursoStore::bare(
        opts.cfg.turso.url.trim().to_string(),
        opts.cfg.turso.auth_token.trim().to_string(),
    );
    let conn = store.connect().await?;
    let snapshot = store
        .get_session_state(&conn, "main")
        .await?
        .context("session_state kosong (scope main)")?;
    restore_snapshot(&opts.creds_path, &opts.db_path, &snapshot)
}

pub async fn ensure_session(opts: &BootOptions<'_>) -> Result<PathBuf> {
    let logout = pairing_run::logout_marker_path(&opts.creds_path);
    if creds_ready_file(&opts.creds_path) {
        let _ = fs::remove_file(&logout);
        return Ok(opts.creds_path.clone());
    }
    let turso_active = opts.cfg.turso.enabled && !opts.cfg.turso.url.trim().is_empty();
    let marker_ada = logout.exists();
    if marker_ada {
        tracing::warn!("sesi terakhir logout; restore Turso dilewati");
    }
    if restore_allowed(false, marker_ada, turso_active) {
        match restore_from_turso(opts).await {
            Ok(()) => {
                tracing::info!("sesi dipulihkan dari Turso");
                return Ok(opts.creds_path.clone());
            }
            Err(e) => tracing::error!(error = %e, "restore Turso gagal"),
        }
    }
    if let Some(tujuan) = quarantine_broken_creds(&opts.creds_path)? {
        tracing::warn!(path = %tujuan.display(), "creds tidak sah dikarantina");
    }
    let nomor: String = opts
        .cfg
        .session
        .pairing_number
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let db = opts
        .db_path
        .to_str()
        .context("path db tidak utf8")?
        .to_string();
    if opts.cfg.session.use_pairing_code {
        if nomor.is_empty() {
            bail!("PAIRING_NUMBER kosong; isi .env untuk pairing");
        }
        tracing::info!(phone = %nomor, "mulai pairing code");
        pairing_run::pair_code_flow_to(&db, &nomor, Some(&opts.creds_path), opts.pairing_hold_secs)
            .await?;
    } else {
        tracing::info!("mulai pairing QR");
        pairing_run::pair_qr_flow_to(&db, Some(&opts.creds_path), opts.pairing_hold_secs).await?;
    }
    if !creds_ready_file(&opts.creds_path) {
        bail!("pairing selesai tapi creds.json tidak terbentuk");
    }
    Ok(opts.creds_path.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oktz-boot-{name}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn valid_creds() -> String {
        let b64 = |n: usize| base64::engine::general_purpose::STANDARD.encode(vec![7u8; n]);
        serde_json::json!({
            "registered": true,
            "registrationId": 225,
            "me": {"id": "6281234567890:1@s.whatsapp.net", "name": "Bot"},
            "noiseKey": {
                "public": {"type": "Buffer", "data": b64(32)},
                "private": {"type": "Buffer", "data": b64(32)},
            },
            "signedIdentityKey": {"public": b64(32), "private": b64(32)},
            "signedPreKey": {
                "keyPair": {"public": b64(32), "private": b64(32)},
                "signature": b64(64),
                "keyId": 1,
            },
            "advSecretKey": b64(32),
        })
        .to_string()
    }

    #[test]
    fn creds_ready_rejects_minimal_registered_object() {
        assert!(!creds_ready(r#"{"registered":true}"#));
    }

    #[test]
    fn creds_ready_accepts_complete_creds() {
        assert!(creds_ready(&valid_creds()));
    }

    #[test]
    fn resolve_creds_path_prefers_existing_then_sibling_layout() {
        let root = temp_dir("creds-path");
        let base = root.join("app");
        let utama = base.join("storage/session/creds.json");
        let tetangga = root.join("storage/session/creds.json");
        fs::create_dir_all(utama.parent().unwrap()).unwrap();

        assert_eq!(resolve_creds_path(&base), utama);
        fs::create_dir_all(tetangga.parent().unwrap()).unwrap();
        assert_eq!(resolve_creds_path(&base), tetangga);
        fs::write(&utama, "{}").unwrap();
        assert_eq!(resolve_creds_path(&base), utama);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn should_replace_db_follows_timestamp_rules() {
        assert!(should_replace_db(None, Some(1000)));
        assert!(should_replace_db(Some(1000), None));
        assert!(should_replace_db(Some(1000), Some(1000)));
        assert!(should_replace_db(Some(2000), Some(1000)));
        assert!(!should_replace_db(Some(500), Some(1000)));
    }

    #[test]
    fn restore_snapshot_rejects_unpaired_creds() {
        let root = temp_dir("restore-bad-creds");
        let err = restore_snapshot(
            &root.join("creds.json"),
            &root.join("oktz-run.db"),
            &SessionState {
                creds: "{}".into(),
                db: String::new(),
                ident: String::new(),
                updated_at: None,
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("creds"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_snapshot_rejects_corrupt_gzip() {
        let root = temp_dir("restore-bad-gz");
        let err = restore_snapshot(
            &root.join("creds.json"),
            &root.join("oktz-run.db"),
            &SessionState {
                creds: valid_creds(),
                db: "bukan-base64!".into(),
                ident: "ident".into(),
                updated_at: None,
            },
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("db Turso"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_snapshot_writes_artifacts_and_removes_sidecars() {
        let root = temp_dir("restore-ok");
        let creds = root.join("creds.json");
        let db = root.join("oktz-run.db");
        let marker = db.with_extension("ident");
        fs::write(&db, b"lama").unwrap();
        fs::write(&marker, b"ident-lama").unwrap();
        fs::write(root.join("oktz-run.db-wal"), b"wal").unwrap();
        fs::write(root.join("oktz-run.db-shm"), b"shm").unwrap();
        fs::write(root.join("oktz-run.db-journal"), b"j").unwrap();
        let db_b64 = oktz_store::gzip_b64(b"db-baru").unwrap();

        restore_snapshot(
            &creds,
            &db,
            &SessionState {
                creds: valid_creds(),
                db: db_b64,
                ident: "ident-baru".into(),
                updated_at: Some(i64::MAX),
            },
        )
        .unwrap();

        assert!(creds_ready_file(&creds));
        assert_eq!(fs::read(&db).unwrap(), b"db-baru");
        assert_eq!(fs::read_to_string(&marker).unwrap(), "ident-baru");
        assert!(!root.join("oktz-run.db-wal").exists());
        assert!(!root.join("oktz-run.db-shm").exists());
        assert!(!root.join("oktz-run.db-journal").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_snapshot_keeps_newer_local_db() {
        let root = temp_dir("restore-older");
        let creds = root.join("creds.json");
        let db = root.join("oktz-run.db");
        let marker = db.with_extension("ident");
        fs::write(&db, b"db-lokal").unwrap();
        fs::write(&marker, b"ident-lama").unwrap();
        let db_b64 = oktz_store::gzip_b64(b"db-baru").unwrap();

        restore_snapshot(
            &creds,
            &db,
            &SessionState {
                creds: valid_creds(),
                db: db_b64,
                ident: "ident-baru".into(),
                updated_at: Some(1),
            },
        )
        .unwrap();

        assert_eq!(fs::read(&db).unwrap(), b"db-lokal");
        assert_eq!(fs::read_to_string(&marker).unwrap(), "ident-lama");
        assert!(creds_ready_file(&creds));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_failure_rolls_back_db_and_creds() {
        let root = temp_dir("restore-rollback");
        let creds = root.join("creds.json");
        let db = root.join("oktz-run.db");
        let marker = db.with_extension("ident");
        fs::write(&creds, b"creds-lama").unwrap();
        fs::write(&db, b"db-lokal").unwrap();
        fs::write(&marker, b"ident-lama").unwrap();
        fs::write(root.join("oktz-run.db-wal"), b"wal-lama").unwrap();
        fs::write(root.join("oktz-run.db-shm"), b"shm-lama").unwrap();
        fs::write(root.join("oktz-run.db-journal"), b"journal-lama").unwrap();

        let fail_path = creds.clone();
        let err = write_restore_artifacts_with(
            &creds,
            b"creds-baru",
            &db,
            Some(b"db-baru"),
            "ident-baru",
            true,
            &move |path, bytes, mode| {
                if path == fail_path {
                    return Err(io::Error::new(io::ErrorKind::StorageFull, "disk penuh"));
                }
                atomic_write(path, bytes, mode)
            },
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("disk penuh"));
        assert_eq!(fs::read(&creds).unwrap(), b"creds-lama");
        assert_eq!(fs::read(&db).unwrap(), b"db-lokal");
        assert_eq!(fs::read(&marker).unwrap(), b"ident-lama");
        assert_eq!(fs::read(root.join("oktz-run.db-wal")).unwrap(), b"wal-lama");
        assert_eq!(fs::read(root.join("oktz-run.db-shm")).unwrap(), b"shm-lama");
        assert_eq!(
            fs::read(root.join("oktz-run.db-journal")).unwrap(),
            b"journal-lama"
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 6);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn quarantine_moves_invalid_creds() {
        let root = temp_dir("quarantine");
        let creds = root.join("creds.json");
        fs::write(&creds, "{rusak").unwrap();
        let moved = quarantine_broken_creds(&creds).unwrap().unwrap();
        assert!(!creds.exists());
        assert!(moved.exists());
        assert!(
            moved
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains(".broken-")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn ensure_session_uses_ready_creds_and_clears_logout_marker() {
        let root = temp_dir("ensure-ready");
        let creds = root.join("creds.json");
        fs::write(&creds, valid_creds()).unwrap();
        let logout = pairing_run::logout_marker_path(&creds);
        fs::write(&logout, "1").unwrap();
        let opts = BootOptions {
            cfg: &Config::default(),
            creds_path: creds.clone(),
            db_path: root.join("oktz-run.db"),
            pairing_hold_secs: 1,
        };
        let got = ensure_session(&opts).await.unwrap();
        assert_eq!(got, creds);
        assert!(!logout.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_allowed_blocks_ready_logged_out_or_inactive() {
        assert!(restore_allowed(false, false, true));
        assert!(!restore_allowed(true, false, true));
        assert!(!restore_allowed(false, true, true));
        assert!(!restore_allowed(false, false, false));
    }

    #[test]
    fn atomic_write_creates_parent_and_replaces_content() {
        let root = temp_dir("atomic");
        let path = root.join("nested/out.bin");
        atomic_write(&path, b"satu", 0o600).unwrap();
        atomic_write(&path, b"dua", 0o600).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"dua");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&root);
    }
}
