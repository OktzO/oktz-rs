use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Result;
use oktz_store::turso::{DatabaseFile, content_hash};

pub const DATABASE_ROOT: &str = "database";
pub const DEFAULT_SETTINGS_REL: &str = "main/settings.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupEntry {
    pub path: String,
    pub kind: &'static str,
    pub data: String,
    pub sha256: String,
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn rel_string(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            std::path::Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Root folder `database/` + path relatif `settings.json` dari path settings.
pub fn backup_paths(settings: &Path) -> (PathBuf, String) {
    let mut cur = settings.parent();
    while let Some(dir) = cur {
        if dir.file_name().and_then(|s| s.to_str()) == Some(DATABASE_ROOT) {
            let rel = rel_string(dir, settings).unwrap_or_else(|| DEFAULT_SETTINGS_REL.into());
            return (dir.to_path_buf(), rel);
        }
        cur = dir.parent();
    }
    let root = settings
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let rel = settings
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| DEFAULT_SETTINGS_REL.into());
    (root, rel)
}

pub fn safe_rel_path(rel: &str) -> Option<PathBuf> {
    let rel = rel.trim();
    if rel.is_empty() || rel.contains('\\') || rel.contains('\0') {
        return None;
    }
    let mut out = PathBuf::new();
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

fn skip_dir(name: &str) -> bool {
    matches!(name, "backups" | "cache" | "wa")
}

fn skip_file(name: &str) -> bool {
    name.starts_with('.')
        || name == "creds.json"
        || name == "oktz.db"
        || name.ends_with(".ident")
        || name.ends_with(".loggedout")
        || name.ends_with(".tmp")
        || name.contains(".broken-")
        || name.contains(".cadangan-")
        || name.ends_with("-wal")
        || name.ends_with("-shm")
        || name.ends_with("-journal")
}

pub fn is_backup_file(rel: &str, skip_settings_rel: Option<&str>) -> Option<&'static str> {
    if skip_settings_rel.is_some_and(|s| s == rel) {
        return None;
    }
    let mut parts = rel.split('/');
    let name = parts.next_back()?;
    if parts.any(skip_dir) || skip_file(name) {
        return None;
    }
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "db" | "sqlite" | "sqlite3" => Some("sqlite"),
        _ => None,
    }
}

fn snapshot_sqlite(path: &Path) -> Result<Vec<u8>> {
    use diesel::RunQueryDsl;
    use diesel::connection::Connection;

    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(format!(
        ".oktzbackup-{}-{}.tmp",
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = PathBuf::from(tmp);
    if let Some(parent) = tmp.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(&tmp);
    let hasil = (|| -> Result<Vec<u8>> {
        let db_str = path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("path tidak utf8"))?;
        let tmp_str = tmp
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("path tmp tidak utf8"))?;
        let mut c = diesel::sqlite::SqliteConnection::establish(db_str)?;
        let _ = diesel::sql_query("PRAGMA busy_timeout = 5000").execute(&mut c);
        let escaped = tmp_str.replace('\'', "''");
        diesel::sql_query(format!("VACUUM INTO '{escaped}'")).execute(&mut c)?;
        Ok(std::fs::read(&tmp)?)
    })();
    let _ = std::fs::remove_file(&tmp);
    hasil
}

pub fn collect_database_files(root: &Path, skip_settings_rel: Option<&str>) -> Vec<BackupEntry> {
    fn walk(root: &Path, dir: &Path, skip: Option<&str>, out: &mut Vec<BackupEntry>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                if !skip_dir(&name) {
                    walk(root, &path, skip, out);
                }
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let Some(rel) = rel_string(root, &path) else {
                continue;
            };
            let Some(kind) = is_backup_file(&rel, skip) else {
                continue;
            };
            let (data, sha256) = match kind {
                "json" => {
                    let Ok(bytes) = std::fs::read(&path) else {
                        continue;
                    };
                    let Ok(text) = std::str::from_utf8(&bytes) else {
                        continue;
                    };
                    (text.to_string(), content_hash(&bytes))
                }
                "sqlite" => {
                    let Ok(raw) = snapshot_sqlite(&path) else {
                        continue;
                    };
                    let Ok(data) = oktz_store::gzip_b64(&raw) else {
                        continue;
                    };
                    (data, content_hash(&raw))
                }
                _ => continue,
            };
            out.push(BackupEntry {
                path: rel,
                kind,
                data,
                sha256,
            });
        }
    }
    let mut out = Vec::new();
    if root.is_dir() {
        walk(root, root, skip_settings_rel, &mut out);
    }
    out
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = PathBuf::from(tmp);
    let hasil = (|| -> Result<()> {
        std::fs::write(&tmp, bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if hasil.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    hasil
}

/// Target restore untuk satu row `database_files`: hanya sqlite, path aman,
/// file backup yang dikenal, dan belum ada lokal. Dipakai boot sync untuk
/// melewati download blob yang akan di-skip `restore_missing_files`.
pub fn restore_target(root: &Path, path: &str, kind: &str) -> Option<PathBuf> {
    if kind != "sqlite" {
        return None;
    }
    let rel = safe_rel_path(path)?;
    let _ = is_backup_file(path, None)?;
    let dest = root.join(rel);
    (!dest.exists()).then_some(dest)
}

pub fn restore_missing_files(root: &Path, files: &[DatabaseFile]) -> Result<usize> {
    let mut restored = 0usize;
    for file in files {
        let Some(rel) = safe_rel_path(&file.path) else {
            tracing::warn!(path = %file.path, "[turso] skip restore path tidak aman");
            continue;
        };
        if is_backup_file(&file.path, None).is_none() {
            tracing::warn!(path = %file.path, "[turso] skip restore file non-database/sesi");
            continue;
        }
        let dest = root.join(rel);
        if dest.exists() {
            continue;
        }
        if file.kind == "json" {
            tracing::warn!(path = %file.path, "[turso] skip restore file JSON legacy");
            continue;
        }
        let bytes = match file.kind.as_str() {
            "sqlite" => match oktz_store::gunzip_b64(&file.data) {
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!(path = %file.path, error = %e, "[turso] skip restore sqlite rusak");
                    continue;
                }
            },
            _ => continue,
        };
        if !file.sha256.is_empty() && content_hash(&bytes) != file.sha256 {
            tracing::warn!(path = %file.path, "[turso] skip restore hash tidak cocok");
            continue;
        }
        if let Err(e) = atomic_write(&dest, &bytes) {
            tracing::warn!(path = %file.path, error = %e, "[turso] restore file gagal");
            continue;
        }
        restored += 1;
    }
    Ok(restored)
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oktz-backup-{name}-{}-{}",
            std::process::id(),
            TEST_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sqlite_file(path: &Path) {
        use diesel::RunQueryDsl;
        use diesel::connection::Connection;
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        let mut c = diesel::sqlite::SqliteConnection::establish(path.to_str().unwrap()).unwrap();
        diesel::sql_query("CREATE TABLE t (a TEXT)")
            .execute(&mut c)
            .unwrap();
        diesel::sql_query("INSERT INTO t (a) VALUES ('halo')")
            .execute(&mut c)
            .unwrap();
    }

    #[test]
    fn safe_rel_path_rejects_traversal_and_absolute() {
        assert_eq!(
            safe_rel_path("main/prefix.json"),
            Some(PathBuf::from("main/prefix.json"))
        );
        for bad in ["", "/etc/passwd", "../x", "a/../../b", "a\\b", ".", "a//b"] {
            assert!(safe_rel_path(bad).is_none(), "{bad:?} harus ditolak");
        }
    }

    #[test]
    fn collect_skips_settings_session_temp_and_backups() {
        let root = temp_root("collect");
        std::fs::create_dir_all(root.join("main")).unwrap();
        std::fs::create_dir_all(root.join("cpanel")).unwrap();
        std::fs::create_dir_all(root.join("cache")).unwrap();
        std::fs::create_dir_all(root.join("backups")).unwrap();
        std::fs::create_dir_all(root.join("wa")).unwrap();
        std::fs::write(root.join("main/settings.json"), r#"{"users":{}}"#).unwrap();
        std::fs::write(root.join("main/prefix.json"), r#"{"prefix":"!"}"#).unwrap();
        std::fs::write(root.join("cpanel/legacy_sellers.json"), r#"{"a":1}"#).unwrap();
        std::fs::write(root.join("cache/leaks.tsv"), "a\tb\n").unwrap();
        std::fs::write(root.join("backups/pre-reset.json"), "{}").unwrap();
        std::fs::write(root.join("wa/oktz-run.db"), "bukan sqlite").unwrap();
        std::fs::write(root.join("wa/oktz-pair.db"), "bukan sqlite").unwrap();
        std::fs::write(root.join("main/creds.json"), "{}").unwrap();
        std::fs::write(root.join("main/x.ident"), "id").unwrap();
        std::fs::write(root.join("main/tmp.json.tmp"), "{}").unwrap();
        std::fs::write(root.join("main/rusak.json.broken-1"), "{}").unwrap();
        std::fs::write(root.join("main/ngawur.txt"), "x").unwrap();
        std::fs::write(root.join("main/bad.json"), "{rusak").unwrap();
        sqlite_file(&root.join("main/oktz.db"));
        sqlite_file(&root.join("extra/data.db"));

        let got = collect_database_files(&root, Some("main/settings.json"));
        let paths: Vec<&str> = got.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, vec!["extra/data.db"]);

        let sql = got.iter().find(|e| e.path == "extra/data.db").unwrap();
        assert_eq!(sql.kind, "sqlite");
        let raw = oktz_store::gunzip_b64(&sql.data).unwrap();
        assert!(
            raw.starts_with(b"SQLite format 3\0"),
            "snapshot harus file sqlite"
        );
        assert_eq!(sql.sha256, content_hash(&raw));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_target_only_accepts_missing_sqlite_backup_files() {
        let root = temp_root("target");
        std::fs::create_dir_all(root.join("extra")).unwrap();
        std::fs::write(root.join("extra/ada.db"), b"x").unwrap();
        assert_eq!(
            restore_target(&root, "extra/ada.db", "sqlite"),
            None,
            "file lokal yang ada tidak perlu diunduh"
        );
        assert_eq!(
            restore_target(&root, "extra/baru.db", "sqlite"),
            Some(root.join("extra/baru.db"))
        );
        assert_eq!(restore_target(&root, "extra/ada.db", "json"), None);
        assert_eq!(restore_target(&root, "../evil.db", "sqlite"), None);
        assert_eq!(restore_target(&root, "wa/oktz-run.db", "sqlite"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_writes_missing_only_and_rejects_unsafe() {
        let root = temp_root("restore");
        std::fs::create_dir_all(root.join("cpanel")).unwrap();
        std::fs::write(root.join("cpanel/ada.json"), r#"{"lokal":true}"#).unwrap();

        let existing = DatabaseFile {
            path: "cpanel/ada.json".into(),
            kind: "json".into(),
            data: r#"{"remote":true}"#.into(),
            sha256: content_hash(br#"{"remote":true}"#),
        };
        let missing_json = DatabaseFile {
            path: "main/prefix.json".into(),
            kind: "json".into(),
            data: r#"{"prefix":"!"}"#.into(),
            sha256: content_hash(br#"{"prefix":"!"}"#),
        };
        let raw_sql = {
            let tmp = root.join("src.db");
            sqlite_file(&tmp);
            std::fs::read(&tmp).unwrap()
        };
        let sql = DatabaseFile {
            path: "extra/data.db".into(),
            kind: "sqlite".into(),
            data: oktz_store::gzip_b64(&raw_sql).unwrap(),
            sha256: content_hash(&raw_sql),
        };
        let unsafe_file = DatabaseFile {
            path: "../evil.json".into(),
            kind: "json".into(),
            data: "{}".into(),
            sha256: content_hash(b"{}"),
        };
        let bad_hash = DatabaseFile {
            path: "main/bad.json".into(),
            kind: "json".into(),
            data: "{}".into(),
            sha256: "salah".into(),
        };
        let creds = DatabaseFile {
            path: "main/creds.json".into(),
            kind: "json".into(),
            data: "{}".into(),
            sha256: content_hash(b"{}"),
        };

        let n = restore_missing_files(
            &root,
            &[existing, missing_json, sql, unsafe_file, bad_hash, creds],
        )
        .unwrap();
        assert_eq!(n, 1);
        assert_eq!(
            std::fs::read_to_string(root.join("cpanel/ada.json")).unwrap(),
            r#"{"lokal":true}"#,
            "file lokal yang sudah ada tidak boleh ditimpa"
        );
        assert!(
            !root.join("main/prefix.json").exists(),
            "file JSON legacy tidak boleh direstorasi"
        );
        assert_eq!(std::fs::read(root.join("extra/data.db")).unwrap(), raw_sql);
        assert!(!root.join("../evil.json").exists());
        assert!(!root.join("main/bad.json").exists());
        assert!(!root.join("main/creds.json").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
