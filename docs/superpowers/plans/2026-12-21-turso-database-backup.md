> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# Turso Database-Only Backup Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Backup all non-session databases (JSON + SQLite) to Turso with retry, dedupe, restore-missing, and final flush on shutdown.

**Architecture:** Keep `stores` table for `settings.json` top-level keys (add sha256/conditional upsert); add `database_files` table for other JSON files and non-session SQLite snapshots. One retrying worker in `PipelineWiring` handles boot sync, periodic sync, and final shutdown flush. Remove session snapshot writes/restore and duplicate logout backups.

**Tech Stack:** Rust, libsql remote (existing), tokio, diesel SQLite (`VACUUM INTO`), sha2? (no new dep: use std hash? For content hash use existing dependency? Check Cargo.lock for sha2. We can use `std::collections::hash_map::DefaultHasher`? Not stable across runs but only compare within same process/remote persisted hash must be deterministic. Need stable hash. Check existing deps: `sha2` maybe in tree (whatsapp uses). Search Cargo.lock.)

**Spec:** docs/superpowers/specs/2026-12-21-turso-database-backup-design.md

## Global Constraints

- No new dependency unless truly needed; use existing crates.
- Session/creds never backed up or restored from Turso.
- No duplicate rows/files/content; idempotent UPSERT + hash skip.
- Turso failure never fails bot boot; final shutdown flush bounded.
- `cargo fmt`, `cargo clippy --release --all-targets`, targeted tests.

## Review Focus

- Path traversal from remote `database_files.path` during restore → reject absolute/`..`.
- Local file newer than remote → never overwrite on restore, only restore missing.
- SQLite DB open/WAL active → use `VACUUM INTO` not raw file copy.
- Turso down at boot/flush/shutdown → retry + pending preserved, shutdown bounded.
- Partial config URL/token → no panic, warning only.

---

### Task 1: TursoStore schema, hash upsert, database_files, retry helper

**Files:**
- Modify: `lib/oktz-store/turso.rs`
- Modify: `lib/oktz-store/Cargo.toml` only if tokio `time` feature needed (already maybe via workspace? oktz-store tokio features rt/macros/sync; add `time`).
- Test: module tests in `turso.rs`.

**Interfaces:**
- `pub fn content_hash(bytes: &[u8]) -> String` — hex hash (use existing crate if available; else implement deterministic FNV-1a 128/64 hex in few lines; prefer sha2 if in lock).
- `put_store` computes hash, UPSERT only when data/hash differs (`WHERE stores.sha256 IS NOT excluded.sha256 OR stores.data IS NOT excluded.data`); returns `Result<bool>` changed? Keep existing signature returning `Result<()>` to avoid callers? Add `put_store_if_changed(...) -> Result<bool>` and keep `put_store` delegating. Plan decide exact.
- `pub async fn list_store_hashes(&self, conn) -> Result<HashMap<String,String>>`
- `pub struct DatabaseFile { pub path: String, pub kind: String, pub data: String, pub sha256: String }`
- `put_database_file(..., path, kind, data, sha256) -> Result<bool>` conditional upsert.
- `list_database_files(&self, conn) -> Result<HashMap<String, (String,String)>>` (path -> kind,sha256) or `Vec<DatabaseFile>` for restore.
- `get_database_file(..., path) -> Result<Option<DatabaseFile>>`
- `delete_database_file`, `delete_store` maybe.
- `ensure_tables` adds `database_files` and best-effort `ALTER TABLE stores ADD COLUMN sha256 TEXT`.
- Retry helper in oktz-store: `pub async fn retry<T, F, Fut>(attempts: usize, base_delay: Duration, mut f: F) -> Result<T>` generic? Error type fixed `Result<T>` (oktz_core::error::Result). Sleep only between attempts; don't retry `Error::Config` validation? Optional predicate. Test with counter.

### Task 2: Backup scanner + SQLite snapshot + safe restore

**Files:**
- Create: `lib/oktz-wa/turso_backup.rs`, export in `lib/oktz-wa/lib.rs`.
- Test: module tests in new file.

**Interfaces:**
- `pub const DATABASE_ROOT: &str = "database";`
- `pub struct BackupEntry { pub path: String, pub kind: &'static str, pub data: String, pub sha256: String }`
- `pub fn is_database_backup_path(rel: &str, settings_rel: Option<&str>) -> bool` filters JSON/SQLite, excludes settings file, session/wa artifacts, temp/quarantine/backups/cache, sidecars.
- `pub fn collect_database_files(root: &Path, settings_rel: Option<&str>) -> anyhow::Result<Vec<BackupEntry>>` walks sorted, JSON raw text, SQLite VACUUM INTO unique temp + gzip_b64, validates SQLite header/magic or extension; skips unreadable/broken with warn? Return entries; maybe errors per file not fail whole scan.
- `pub fn safe_rel_path(rel: &str) -> Option<PathBuf>` rejects empty, absolute, `..`, backslash? normalize `/`.
- `pub fn restore_missing_files(root: &Path, files: &[DatabaseFile]) -> anyhow::Result<usize>` only writes if dest missing; atomic write (use boot::atomic_write? pub(crate) in boot; make pub or local helper); validate kind/data decode.
- SQLite snapshot uses diesel `VACUUM INTO`, unique temp in same dir; cleanup.
- Hash stored in entry; use `oktz_store::turso::content_hash`.

### Task 3: Wiring worker + retry + final flush, remove session snapshot

**Files:**
- Modify: `lib/oktz-wa/bot.rs`
- Modify: `lib/oktz-wa/pipeline/store.rs` (flush_turso skip unchanged/hash maybe use put_store conditional)
- Tests in bot.rs / pipeline tests.

**Interfaces:**
- `PipelineWiring` fields replace split tasks with one `turso_task`; keep `turso` slot; add `backup_root: PathBuf` maybe default `Path::new("database")`; `settings_rel` derived from settings path; pending set/state.
- `boot_and_spawn_turso` spawns single loop: on each cycle (and immediately) sync_once; retry connect+ensure; boot sync once if not done (stores + restore missing database files); upload changed stores + database files; errors warn and keep pending; sleep interval; stop via `dihentikan`/Notify or abort.
- `sync_once_turso(&self, final_pass: bool) -> bool` public(crate)/tested; uses `TursoStore` from slot.
- `flush_once_turso` kept for tests/backwards; calls sync logic only stores+files if dirty/changed.
- `hentikan`: after live pipeline shutdown, abort/wait loop handles, run final full sync with bounded timeout+retries (using stored turso), then clear `turso` and tasks.
- Remove session snapshot fields/calls (`snapshot_session`, session mtime helpers) and old tests that test session snapshot timing; keep `TursoStore` session methods for legacy cleanup.
- `StoreContext::flush_turso` skip unchanged via store hashes/conditional put; maybe no change needed if put_store handles.

### Task 4: Boot/session/logout cleanup + shutdown order + i18n

**Files:**
- Modify: `lib/oktz-wa/boot.rs` (remove Turso session restore call/private fn; keep restore helper tests or adjust).
- Modify: `lib/oktz-wa/pairing_run.rs` (purge deletes `main` without `purged-*`; update tests).
- Modify: `src/main.rs` (on signal shutdown handle before ops.hentikan; maybe timeout; both branches).
- Modify: `lib/oktz-core/i18n.rs`, `locales/id/log.json`, `locales/en/log.json` only if new log keys needed (or reuse existing keys for warnings/restores; add minimal keys e.g. `BOT_TURSO_BACKUP_FINAL`, `BOT_TURSO_FILES_RESTORE`).
- Tests update/add.

### Task 5: Docs + validation

**Files:**
- Modify: `docs/architecture.md`, `README.md`, `README.id.md` Turso descriptions.
- Add ignored live test in `lib/oktz-store/turso.rs` reading env `OKTZ_TURSO_LIVE=1`, unique keys, cleanup.
- Run fmt, clippy, cargo check, targeted tests; run live test against configured Turso env; inspect existing tables non-destructively; verify no secret printed.
- Commit with identity + push + tag release per AGENTS.md, verify workflow/assets if network allows; report.
