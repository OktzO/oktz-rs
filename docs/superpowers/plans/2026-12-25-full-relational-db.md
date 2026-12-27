> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# Full Relational DB Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Migrate every bot database system (users, groups, settings, koin/exp/energi, RPG, inventory, guild, clan, premium/partner/owner, sewa, sidecars, Turso) to normalized SQLite/Turso tables with zero JSON storage, then delete legacy JSON files and unused folders only after full validation succeeds.

**Architecture:** One local SQLite file `<database.path>/oktz.db` is the single source of truth. Typed `Mutation` transactions write normalized rows; `Ctx` builds read snapshots from relational tables until plugin read APIs are migrated separately. Turso mirrors the same tables via `sync_outbox`. Legacy JSON/SQLite-hybrid data is imported once inside a transaction, validated, committed, then legacy files and empty folders are deleted.

**Tech Stack:** Rust 2024, `diesel` SQLite (already in `oktz-wa`), `libsql` remote Turso, `serde_json::Value` only as runtime DTO (never persisted), `tokio`.

**Spec:** `docs/superpowers/specs/2026-12-25-full-relational-db-design.md`

## Global Constraints

- No JSON column, JSON blob, `data`/`value` JSON column, `stores` JSON table, or JSON storage file may remain for bot DB data.
- Session WA (`storage/session/**`, `database/wa/**`, `creds.json`) is excluded from migration and deletion.
- In-memory game/confirmation sessions stay ephemeral, not persisted.
- Legacy files may only be deleted after migration commit AND validation success; failed migration must leave source files intact.
- Cleanup must never delete unknown non-legacy files, `database/wa/**`, active SQLite DB files, or `storage/**`.
- All DB mutations run inside a single SQLite transaction; no read-modify-write absolute currency/RPG/inventory updates.
- Existing `SetUser`/`SetSetting` JSON mutations are transitional only and map to typed columns/tables; unknown legacy fields are flattened to `legacy_values` rows (never JSON text). Final task removes adapters completely.
- Migration requires exclusive lock/quiesce; build target in temp file, reject existing non-empty target/source/symlink/`database/wa` target, atomic rename only after validation commit; pre-existing target and sources must remain unchanged on failure.
- Migrate all legacy paths, both `<database.path>` and `database/` roots, plus sidecars in both main/root fallback and Turso `stores`/JSON `database_files`; cleanup deletes only allowlisted legacy files and directories emptied by those deletions, never following symlinks.
- All synced tables include `updated_at` and `revision`; outbox insertion is in same transaction as mutation; row_key encodes composite keys; tombstones prevent delete resurrection.
- Run `cargo fmt`, `cargo clippy --release --all-targets`, `cargo check --workspace`; local focused tests use `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`.
- Follow repo commit identity `OktzO <oktznih@outlook.com>` and release workflow after push.

## Review Focus

- Partial migration: a failure after importing some rows must roll back target DB and leave all legacy source files untouched.
- Cleanup edge: `database/main`/`database/backups` may be empty and removed, but `database/wa` and unknown user files must survive.
- Legacy values: unknown JSON fields must be flattened into `legacy_values` rows, not dropped or stored as JSON text.
- Concurrent mutations: two RPG/target/exp/transfer commands on same user must not lose updates or create negative inventory/currency.
- Turso retry: an outbox row deleted only after remote success; failed sync must not create duplicate or partial rows; composite key/tombstone/revision conflict must not resurrect deleted or stale rows.
- Scope coverage: every production DB reader/writer outside migration module must be migrated; remaining `SetUser`/`SetSetting`/`SetGroup` or sidecar JSON paths fail guard tests.
- Reset/backup: reset must not create JSON backup files; uses SQLite snapshot or explicit non-JSON path, while preserving required reply semantics.

---

### Task 1: Relational schema module

**Files:**
- Create: `lib/oktz-wa/pipeline/store/schema.rs`
- Modify: `lib/oktz-wa/pipeline/store.rs` (`mod schema; pub(super) use schema::*;`)
- Test: unit tests in `schema.rs`

**Interfaces:**
- Produces:
  - `pub const SCHEMA_VERSION: i64 = 1;`
  - `pub fn create_schema(conn: &mut diesel::sqlite::SqliteConnection) -> Result<(), String>`
  - `pub fn assert_relational_schema(conn: &mut diesel::sqlite::SqliteConnection) -> Result<(), String>`
- Tables exactly match the Spec: `schema_migrations`, `legacy_values`, `users`, `user_features`, `user_access`, `user_cooldowns`, `user_settings`, `user_afk`, `user_social`, `user_stats`, `user_quests`, `user_rpg_misc`, `user_rpg`, `user_garden_plots`, `user_pets`, `user_pet_storage`, `user_expeditions`, `user_enchants`, `user_daily_challenge`, `user_inventory`, `groups`, `group_settings`, `group_warnings`, `group_chat_stats`, `group_muted_members`, `group_custom_replies`, `group_antilink_rules`, `group_toxic_words`, `settings_typed`, `bot_mode_groups`, `owner_users`, `premium_users`, `partner_users`, `banned_users`, `only_this_groups`, `bot_modes`, `energy_caps`, `premium_caps`, `free_caps`, `jadibot_sessions`, `jadibot_limits`, `sewa_global`, `sewa_groups`, `github_groups`, `github_watches`, `github_watch_channels`, `github_repo_state`, `store_products`, `store_product_stock_items`, `store_lists`, `store_transactions`, `store_counters`, `cpanel_role_entries`, `legacy_sellers`, `sticker_commands`, `notif_schedules`, `notif_last_sent`, `autoai_personas`, `autoai_configs`, `guilds`, `guild_members`, `clans`, `clan_members`, `lid_cache`, `sync_outbox`, `sync_tombstones`, `migration_cleanup`, `sync_meta`.

- [ ] **Step 1: Write failing schema test**

In `schema.rs`, assert opening a temp SQLite file, calling `create_schema`, then querying `sqlite_master` finds all Spec tables, every synced table has standard `updated_at`, `revision`, `deleted`, `origin`, FK/index rules hold, and local-only `sync_meta` is classified, and no table/column named `data`, `blobs`, `json`, `value_json`, `extra_json`/JSON text columns exists. Also assert `schema_migrations` records `SCHEMA_VERSION` + checksum.

- [ ] **Step 2: Run test to verify it fails**

Run: `CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-wa --lib pipeline::store::schema::tests::creates_relational_schema -v`
Expected: FAIL because `create_schema` does not exist.

- [ ] **Step 3: Implement DDL and validation**

Use `diesel::sql_query` for each `CREATE TABLE IF NOT EXISTS` from the Spec with `PRAGMA foreign_keys = ON`, `journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000`. `assert_relational_schema` checks required tables exist, required columns exist, and rejects forbidden JSON/blob names.

- [ ] **Step 4: Run test to verify it passes**

Run same test; expected PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-wa/pipeline/store/schema.rs lib/oktz-wa/pipeline/store.rs
git commit -m "feat(store): add full relational sqlite schema"
```

---

### Task 2: Legacy migration engine, validation, and cleanup

**Files:**
- Create: `lib/oktz-wa/pipeline/store/migrate.rs`
- Create: `lib/oktz-wa/pipeline/store/legacy_json.rs` (read-only parser for old JSON/SQLite-hybrid input; never used at runtime after migration)
- Modify: `src/main.rs` add `migrate-db` subcommand
- Modify: `lib/oktz-wa/pipeline/store.rs`
- Test: `lib/oktz-wa/pipeline/store/migrate.rs` tests

**Interfaces:**
- Produces:
  - `pub struct RemoteStoreRow { pub key: String, pub value: Value, pub updated_at: Option<i64>, pub revision: Option<i64>, pub sha256: Option<String> }`
  - `pub struct LegacyRemote { pub stores: Vec<RemoteStoreRow>, pub database_files_json: Vec<String> }`
  - `pub struct MigrationReport { pub users: usize, pub groups: usize, pub guilds: usize, pub clans: usize, pub inventory_rows: usize, pub legacy_values: usize, pub conflicts: Vec<String>, pub dropped_ephemeral: Vec<String>, pub removed_files: Vec<PathBuf>, pub removed_dirs: Vec<PathBuf> }`
  - `pub fn migrate_legacy_db(database_root: &Path, settings_dir: &Path, target_db: &Path, remote: Option<&LegacyRemote>) -> Result<MigrationReport, String>`
  - `pub fn cleanup_legacy_files(database_root: &Path, target_db: &Path, removed: &mut MigrationReport) -> Result<(), String>` membaca `migration_cleanup` lokal (`kind='file'/'dir'`) dari DB target; boot retry memanggil ini di Task 4. Baris `kind='turso_store'/'turso_file'` dibiarkan untuk Task 10.
  - CLI `oktz migrate-db` async memuat `LegacyRemote` langsung memakai `TursoStore` yang sudah ada (`load_store`/`list_database_files`/`list_store_hashes` + query metadata `updated_at`/`revision` di `migrate.rs`) sebelum memanggil engine lokal. Task 2 hanya mencatat marker `migration_cleanup` remote (`turso_store`/`turso_file`); Task 10 yang memanggil `purge_turso_legacy` dan retry.
  - `struct LegacySources` reading hybrid sqlite, settings.json, owner/premium/partner/lid-cache/github-monitor/prefix/db/cpanel/ai_chat/sticker state, `src/data/autoanime_winbu_*.json`, both `<database.path>` and `database/` fallback roots, plus remote metadata.
- Cleanup allowlist: all legacy files listed in Spec §Migrasi step 8; prune only directories emptied by those deletions using `symlink_metadata`; never remove unknown files, `database/wa/**`, `storage/**`, or active target DB dir. Persist pending cleanup in `migration_cleanup` and retry on boot.

- [ ] **Step 1: Write failing migration tests**

Fixtures in temp dir:
- hybrid `settings.sqlite3` with `users.data` containing user with `koin=100`, `exp=-1`, `energi=5`, nested `rpg.garden.plots`, `inventory.carrotseed`, `settings.levelupNotif`, `balance`/`limit` legacy.
- `settings.json` with groups/settings/guilds/clans and unknown user field `legacyThing`.
- sidecars `owner.json`, `premium.json`, `partner.json`, `lid-cache.json`, `github-monitor.json`.
Tests assert:
- all mapped values exist in normalized tables;
- unknown `legacyThing` exists in `legacy_values(scope='user', owner_key='628111', path='legacyThing')`;
- invalid source causes error and no target DB / no source deletion / pre-existing target unchanged;
- successful migration removes all allowlisted legacy files and only directories emptied by those deletions, while `database/wa/oktz-run.db` and unknown `database/notes.txt` remain;
- cleanup failure leaves `migration_cleanup` row and boot retry deletes it; rerunning migration against existing target fails safely;
- source precedence conflict hybrid vs JSON and leaf parity failure are reported without deleting source;
- Turso remote cleanup markers (`turso_store`/`turso_file`) are recorded in `migration_cleanup` (Task 10 test owns purge/retry/deletion); JSON `database_files` legacy row is ignored by restore path after marker verification; ephemeral-drop fixture is reported separately and excluded from leaf parity; WAL/checkpoint test confirms committed temp data survives rename with no orphan `-wal`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-wa --lib pipeline::store::migrate:: -v`
Expected: FAIL because module/functions missing.

- [ ] **Step 3: Implement migration transaction + validation + cleanup**

Use explicit SQLite connection; set `PRAGMA foreign_keys = ON`; require quiesce/exclusive lock; reject target equal to source/symlink/inside `database/wa`/existing non-empty; create schema in temp target `.oktz-migrate-<ts>.db` in target directory with `journal_mode = DELETE` (or checkpoint+close before rename); `BEGIN IMMEDIATE`; import all local+remote sources with defined precedence (hybrid sqlite primary, JSON fills missing, sidecar union, remote only missing/merged, unknown fields flattened to `legacy_values`); validate full leaf parity excluding explicit ephemeral-drop list (assert dropped list separately) + counts/sums + schema guard; `COMMIT`; fsync temp file + parent, atomic rename temp→target, record pending cleanup rows (local `file`/`dir` + remote `turso_store`/`turso_file`); only then run `cleanup_legacy_files` for local rows. Remote cleanup markers are left in `migration_cleanup` for Task 10 `purge_turso_legacy`; Task 2 does not call Task 10 code. On any error rollback, remove temp file only, leave pre-existing target/sources untouched, return error. Cleanup failure logs warn and leaves `migration_cleanup` rows for boot retry.

- [ ] **Step 4: Wire `oktz migrate-db` in main**

Command accepts `--source <database.path>` and optional `--target <path>` default `<database.path>/oktz.db`; prints JSON `{ok,users,groups,guilds,clans,inventory_rows,removed_files,removed_dirs}`; exit non-zero on failure.

- [ ] **Step 5: Run migration tests**

Run same cargo test; expected PASS.

- [ ] **Step 6: Commit**

```bash
git add lib/oktz-wa/pipeline/store/migrate.rs lib/oktz-wa/pipeline/store/legacy_json.rs lib/oktz-wa/pipeline/store.rs src/main.rs
git commit -m "feat(store): migrate legacy json and hybrid db into relational sqlite"
```

---

### Task 3: Typed mutation API and transaction executor

**Files:**
- Create: `lib/oktz-plugin-api/mutation.rs`
- Modify: `lib/oktz-plugin-api/lib.rs`, `lib/oktz-plugin-api/registry.rs`
- Create: `lib/oktz-wa/pipeline/store/mutations.rs`
- Modify: `lib/oktz-wa/pipeline/store.rs`
- Test: `mutations.rs` tests

**Interfaces:**
- Produces:
  - `pub enum Scalar { Null, Bool(bool), Int(i64), Real(f64), Text(String) }`
  - `pub enum RpgStat { Stamina, MaxStamina, Health, MaxHealth, Mana, MaxMana, Attack, Defense, Luck, Bank }`
  - `pub enum UserFlag { Premium, Partner, Banned, Registered }`
  - `pub enum UserSettingKey { LevelupNotif, RpgLevelupNotif }`
  - `pub enum Mutation` variants exactly from Spec (including all collection/admin/SnapshotBackup variants); old `SetUser { jid, data: Value }`/`SetGroup`/`SetSetting` remain only as deprecated adapters during migration; known keys map typed, unknown keys flatten to `legacy_values`, never JSON.
  - `pub fn apply_mutations(conn: &mut diesel::sqlite::SqliteConnection, mutations: &[Mutation], now_ms: i64) -> Result<(), StoreWriteError>`
  - `pub fn classify_legacy_mutation(m: &Mutation) -> LegacyMapResult` untuk adapter transisi; key dikenal dipetakan ke typed table/column, key tak dikenal di-flatten ke `legacy_values` (scalar path), bukan JSON.
- Transaction invariant: all mutations in one `BEGIN IMMEDIATE`/`COMMIT`; `sync_outbox` insert + `sync_meta.next_revision` ada di transaksi yang sama; rollback on first error.

- [ ] **Step 1: Write failing mutation tests**

Tests in `mutations.rs`:
- `adjust_koin_exp_energi_clamps_limits_and_unlimited`: apply parallel/delta mutations, assert `-1` unlimited preserved, koin clamp `0..9_000_000_000_000`, exp clamp `0..9_000_000_000`, energi fallback.
- `transfer_koin_is_atomic_and_rejects_insufficient_funds`: insufficient leaves both balances unchanged.
- `inventory_delta_never_goes_negative`: subtract beyond qty returns error, transaction rolls back previous mutation in same batch.
- `legacy_set_user_unknown_field_is_flattened_not_json`: old adapter writes `legacy_values(scope='user',path='mystery')`, schema guard still sees no JSON column/text; after Task 11 adapter removed.
- `rpg_garden_pet_expedition_mutations_write_rows`: plant/create pet/start expedition create rows with typed columns.
- `snapshot_backup_writes_sqlite_and_rejects_traversal`: `SnapshotBackup` writes valid SQLite snapshot under `database/backups/`, rejects `..`/absolute/symlink targets, no JSON.

- [ ] **Step 2: Run tests to verify they fail**

Run: `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-wa --lib pipeline::store::mutations:: -v`
Expected: FAIL, missing types/functions.

- [ ] **Step 3: Implement mutation enum, executor, legacy adapter**

Implement all variants in Spec using typed SQL; use `UPDATE ...` / `INSERT ... ON CONFLICT`; check affected rows; no JSON serialization to DB. Keep `oktz_plugin_api::Mutation` re-export path stable for existing imports.

- [ ] **Step 4: Run tests**

Run same test command; expected PASS. Also run `cargo test -p oktz-plugin-api --lib -- mutation_exports` after adding export test.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-plugin-api/mutation.rs lib/oktz-plugin-api/lib.rs lib/oktz-plugin-api/registry.rs lib/oktz-wa/pipeline/store/mutations.rs lib/oktz-wa/pipeline/store.rs
git commit -m "feat(store): add typed atomic mutation api and executor"
```

---

### Task 4: Relational read projection and StoreContext integration

**Files:**
- Create: `lib/oktz-wa/pipeline/store/read.rs`
- Modify: `lib/oktz-wa/pipeline/store.rs`, `lib/oktz-wa/pipeline/plugin_ctx.rs`, `lib/oktz-wa/pipeline/exp.rs`, `lib/oktz-wa/bot.rs`, `lib/oktz-wa/pipeline/tests.rs`
- Remove runtime use of `JsonStore` for production store; keep `JsonStore` only until Task 11 cleanup where legacy tests are migrated.

**Interfaces:**
- Produces:
  - `pub fn load_user_snapshot(conn, key) -> Result<Option<Value>, String>` (DTO projection from typed tables; not persisted)
  - `pub fn load_group_snapshot(conn, chat_jid) -> Result<Option<Value>, String>`
  - `pub fn load_settings_snapshot(conn) -> Result<Value, String>`
  - `StoreContext::open_relational(settings_path: &Path) -> anyhow::Result<Self>`
  - `StoreContext::user_entry(&self, jid) -> Value` remains source-compatible.
- `StoreContext::open_relational` memeriksa `schema_migrations` versi/checksum; bila DB final belum ada dan source legacy valid jalankan migrasi otomatis via Task 2; bila versi salah/legacy JSON tanpa migrasi valid return error eksplisit. Saat boot, baca `migration_cleanup` dan panggil `cleanup_legacy_files` untuk retry cleanup yang tertunda.
- `StoreContext::apply` calls `apply_mutations` transactionally, reloads affected snapshots from SQLite, marks dirty for Turso; no `settings.json` write.

- [ ] **Step 1: Write failing integration tests**

Tests in `pipeline/tests.rs`:
- `relational_store_open_does_not_write_settings_json`: open relational on temp dir, assert `settings.json` absent, `oktz.db` exists.
- `user_snapshot_projects_all_rpg_and_inventory_without_json_column`: seed tables, assert `user_entry` has nested `rpg.garden.plots`, `rpg.pet`, `inventory`, `exp/koin/energi`.
- `apply_mutations_are_visible_to_next_message_and_survive_reopen`: apply koin/rpg/inventory mutation, reopen StoreContext, assert values.
- `group_and_settings_snapshots_read_typed_tables`: group field/stat/collection read projection.

- [ ] **Step 2: Run tests to verify they fail**

Run: `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-wa --lib pipeline::tests::relational_store -v`
Expected: FAIL because `open_relational` missing.

- [ ] **Step 3: Implement snapshot queries and StoreContext relational mode**

Query tables per key and build `serde_json::Value` DTO in memory only. Keep `StoreView` compatible. Ensure `StoreContext::take_dirty_turso` marks changes from outbox.

- [ ] **Step 4: Run tests**

Run targeted tests above plus existing `pipeline::tests::exp_` and `pipeline::tests::sqlite_store_migrates_json_and_applies_atomic_deltas`; expected PASS after updating old fixture path to relational.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-wa/pipeline/store/read.rs lib/oktz-wa/pipeline/store.rs lib/oktz-wa/pipeline/plugin_ctx.rs lib/oktz-wa/pipeline/exp.rs lib/oktz-wa/bot.rs lib/oktz-wa/pipeline/tests.rs
git commit -m "feat(store): serve ctx snapshots from relational tables"
```

---

### Task 5: Owner and economy plugin migration

**Files:**
- Modify: `plugin/src/owner/{addkoin,addexp,addlevel,delkoin,delexp,addenergi,delenergi,dellevel,addlimitall,akses,resetdb,hapusdata}.rs`
- Modify: `plugin/src/user/{buyenergi,buyfitur,daily,levelup,setbirthday}.rs`
- Test: plugin unit tests in same files.

**Interfaces:**
- Consumes: `Mutation::{AdjustKoin, AdjustExp, AdjustEnergi, SetUserSetting, SetUserFlag, SetUserProfile, SetUserAccess, DeleteUserAccess, SetSettingTyped, SnapshotBackup, ClearAllBotData}`.
- Removes all `SetUser`/`SetSetting`/`SetGroup` from these files; scalar setting becomes `SetSettingTyped`, collection setting becomes typed collection op. Setting/collection plugin lain tetap di Task 9, bukan di sini.

- [ ] **Step 1: Write failing plugin tests**

Add/update tests asserting mutation variants instead of `SetUser { data }`; add `addkoin_target_unlimited_from_store_is_refused`, `buyenergi_missing_energy_uses_tier`, `delenergi_unlimited_base_25`, `resetdb_calls_clear_all`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-plugins --lib owner:: user:: -v`
Expected failures in changed assertions.

- [ ] **Step 3: Migrate handlers and tests**

Replace read-compute-write with typed mutations; preserve reply text/i18n exactly. `resetdb`/`hapusdata` call `ClearUsers/ClearGroups/ClearGuilds/ClearClans/ClearAllBotData`; backup memakai `SnapshotBackup` (SQLite `VACUUM INTO database/backups/pre-reset-<ts>.sqlite3`) dan reply menunjuk path snapshot `.sqlite3`, tidak menulis JSON.

- [ ] **Step 4: Run tests**

Run same command; expected all owner/user tests pass.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/owner plugin/src/user
git commit -m "refactor(owner): use typed relational mutations"
```

---

### Task 6: RPG own-user plugins wave

**Files:**
- Modify: `plugin/src/rpg/{adventure,alchemy,bank,beg,berburu,berladang,blacksmith,boss,buykoin,casino,challenge,coinflip,cook,cooking,craft,crime,dice,enchant,expedition,fishing,freelance,garden,heal,hourly,hunt,inventory,jualan,kurir,leveluprpg,lottery,maling,meditation,merchant,mining,mulung,nambalban,ngamen,ngemis,ngojek,nulis,nyapu,parkir,pet,petshop,quest,sellall,shop,slot,stamina,steal,streamer,training,treasure,use,weekly,woodcut,work}.rs`
- Modify: `plugin/src/game/{dungeon,kyubigame,quiz,family100,fisch}.rs`
- Modify: `plugin/src/main/gacha.rs`, `plugin/src/sticker/stickerly.rs`, `plugin/src/search/comparation.rs`
- Test: unit tests in each file.

**Interfaces:**
- Consumes typed mutations for `AdjustKoin`, `AdjustExp`, `AdjustEnergi`, `AdjustRpgStat`, `SetRpgStat`, `InventoryDelta`, `SetSpouse`, `GardenPlant/Harvest`, `SetPet`, `AddPetStorage`, `StartExpedition/ClaimExpedition`, `SetEnchant`, `SetDailyChallenge`.
- No direct `rpg_map`/`inventory_map` absolute write mutations remain in these files.

- [ ] **Step 1: Write failing representative tests per subsystem**

Add tests:
- `jualan` writes `AdjustKoin` + `AdjustRpgStat{Stamina}` + `AdjustExp`.
- `garden` plant writes `InventoryDelta`, `GardenPlant`; harvest writes inventory deltas and `AdjustExp`.
- `pet` feed/train/evolve writes inventory delta, `SetPet`, `AdjustRpgStat`.
- `expedition` start/claim writes `StartExpedition`/`ClaimExpedition`.
- `enchant` writes `SetEnchant`, `AdjustRpgStat`, `AdjustKoin`, `AdjustExp`.
- `dungeon`/`fisch`/`quiz` use typed koin/exp/inventory mutations.

- [ ] **Step 2: Run targeted tests to verify they fail**

Run: `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-plugins --lib rpg:: garden:: pet:: expedition:: enchant:: user:: -v`
Expected: changed mutation assertions fail.

- [ ] **Step 3: Migrate handlers and helper functions**

Replace absolute maps with typed ops; delete `apply_exp`, `rpg_map`/`inventory_map` mutation usage where possible; keep reply text/i18n. Handle missing rows and clamped values through mutation outcomes / read projection.

- [ ] **Step 4: Run tests**

Run `cargo test -p oktz-plugins --lib rpg:: user:: game::`; expected all pass.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/rpg plugin/src/game plugin/src/main/gacha.rs plugin/src/sticker/stickerly.rs plugin/src/search/comparation.rs
git commit -m "refactor(rpg): migrate plugins to typed relational mutations"
```

---

### Task 7: RPG target/social wave

**Files:**
- Modify: `plugin/src/rpg/{transfer,gift,marry,divorce,rob,arena,duel,breeding}.rs`
- Test: same-file tests.

**Interfaces:**
- Consumes: `TransferKoin`, `TransferInventory`, `AdjustKoin`, `AdjustExp`, `SetSpouse`, `AdjustRpgStat`, `AddPetStorage`, `SetGuildId`.

- [ ] **Step 1: Write failing tests**

Add tests for target outside roster read from store, concurrent target delta, insufficient transfer rollback, spouse/gift atomic writes, duel/arena both sides koin delta, breeding partner pet read from relational `user_pets`.

- [ ] **Step 2: Run tests to verify fail**

Run: `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-plugins --lib rpg::transfer:: rpg::gift:: rpg::marry:: rpg::divorce:: rpg::rob:: rpg::arena:: rpg::duel:: rpg::breeding:: -v`

- [ ] **Step 3: Implement typed target mutations**

Use `ctx.user_entry`/relational lookup only for display/validation; all writes atomic through typed mutations in one batch.

- [ ] **Step 4: Run target tests**

Run same command; expected PASS.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/rpg/{transfer,gift,marry,divorce,rob,arena,duel,breeding}.rs
git commit -m "refactor(rpg): make target and social mutations atomic"
```

---

### Task 8: Guild, clan, and same-user game/clan plugins

**Files:**
- Modify: `plugin/src/rpg/guild.rs`
- Modify: `plugin/src/clan/*.rs`
- Modify: `plugin/src/fun/{tembak,tolak,gachawaifu,putus}.rs`, `plugin/src/game/tictactoe.rs`
- Create: `lib/oktz-wa/pipeline/store/collections.rs`
- Test: unit tests in changed files + `collections.rs` tests.

**Interfaces:**
- Produces: `GuildCreate/Join/Leave/Deposit/Delete`, `ClanCreate/Join/Leave/ClanWarResult`, `SetSpouse`, `AdjustKoin/Exp/Energi`, typed group/setting ops.
- `guilds`/`guild_members`/`clans`/`clan_members` are mutated with relational SQL, no `SetSetting` JSON maps.

- [ ] **Step 1: Write failing tests**

Tests: concurrent guild join/deposit keeps both members/treasury; clan create/join/leave/war updates rows and member relations; same-user fun/game plugins use typed mutations.

- [ ] **Step 2: Run tests to verify fail**

Run: `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-plugins --lib rpg::guild:: clan:: fun:: game:: -v`

- [ ] **Step 3: Implement collection mutations and migrate handlers**

Add SQL operations in `collections.rs`; remove `clans(ctx)`/`save_clans` map writes; adapt replies to read relational result.

- [ ] **Step 4: Run tests**

Run same command; expected PASS.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/rpg/guild.rs plugin/src/clan plugin/src/fun plugin/src/game/tictactoe.rs lib/oktz-wa/pipeline/store/collections.rs
git commit -m "refactor(game): migrate guild clan and user mutations"
```

---

### Task 9: Group/settings and sidecar migration

**Files:**
- Modify: `lib/oktz-wa/pipeline/process.rs`, `lib/oktz-wa/pipeline/group_runtime.rs`, `lib/oktz-wa/pipeline/plugin_ctx.rs`, `lib/oktz-wa/pipeline/github_monitor.rs`, `lib/oktz-wa/bot.rs`, `lib/oktz-wa/jadibot.rs`
- Modify: `plugin/src/common.rs`, `plugin/src/user/{profile,listdaftar}.rs`, `plugin/src/main/leaderboard.rs`
- Modify: seluruh `plugin/src/group/*.rs`, `plugin/src/store/*.rs`, `plugin/src/panel/*.rs`, `plugin/src/tools/{ghwatch,tempmail}.rs`, `plugin/src/utility/notif*.rs`, `plugin/src/ai/dpsteai.rs`, `plugin/src/anime/autoanimewinbu.rs`
- Modify: seluruh `plugin/src/owner/*.rs` sisanya di luar Task 5 (termasuk `ban/unban/listban/checkban/botmode/self/public/only*/cap*/setmenu/setallmenu/setreply/srt/setjadibotlimit/addowner/ganti-namaowner/setownertype/addprem/addpremall/delpremall/addpartner/listsewa/addsewa/delsewa/renewsewa/sewabot/prefix/savedb/custompayment/payment/backupdb/autobackup/setlimitdefault/setmenucat/cleanuser/dll`); premium/partner/owner/sewa dikerjakan di sini, bukan Task 5.
- Test: affected tests.

**Interfaces:**
- `lid_cache` read/write via SQLite table; no `lid-cache.json`.
- `owner/premium/partner` read via `owner_users/premium_users/partner_users`; no JSON fallback file; owner merge includes config owners + DB owner_users.
- `github-monitor` state via `github_groups`/`github_watches`/`github_watch_channels`/`github_repo_state`; supports multi-repo/multi-channel.
- Group scalar fields via `groups`/`group_settings`; collection fields via `group_*` tables (`custom_replies`, `antilink_rules`, `toxic_words`, `warnings`, `chat_stats`, `muted_members`).
- Settings collections via typed tables (`banned_users`, `bot_modes`, `energy_caps`, `premium_caps`, `free_caps`, `only_this_groups`, `jadibot_*`, `sewa_*`, `store_*`, `cpanel_role_entries`, `legacy_sellers`, `sticker_commands`, `notif_schedules`, `notif_last_sent`, `autoai_personas`, `autoai_configs`).

- [ ] **Step 1: Write failing tests**

Tests assert `save_peta_lid` writes `lid_cache` row and never creates file; `owner_entries/status_entries` read tables; group toggles/collections write typed rows; sewa/premium/partner/banned/jadibot/store/panel/notif updates are relational and concurrent-safe; `profile`/`leaderboard`/`common` read relational only; github multi-watch roundtrip.

- [ ] **Step 2: Run tests to verify fail**

Run: `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-wa --lib pipeline::tests::sidecar pipeline::tests::group_ plugin:: -v`

- [ ] **Step 3: Implement relational sidecar/group/settings reads/writes**

Add `store/collections.rs` helpers and SQLite queries; remove `JsonStore::open`, `Berkas::baca_teks` JSON paths, and `SetSetting` JSON maps from migrated code.

- [ ] **Step 4: Run tests**

Run same command; expected PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-wa/pipeline lib/oktz-wa/bot.rs lib/oktz-wa/jadibot.rs plugin/src/common.rs plugin/src/user plugin/src/main/leaderboard.rs plugin/src/group plugin/src/store plugin/src/panel plugin/src/tools plugin/src/utility plugin/src/ai plugin/src/anime plugin/src/owner
git commit -m "refactor(store): migrate groups settings and sidecars to tables"
```

---

### Task 10: Turso row-level sync

**Files:**
- Modify: `lib/oktz-store/turso.rs`
- Create: `lib/oktz-wa/pipeline/store/sync.rs`
- Modify: `lib/oktz-wa/bot.rs`, `lib/oktz-wa/turso_backup.rs`, `lib/oktz-wa/pipeline/store.rs`, `src/main.rs`
- Test: `sync.rs` tests + existing Turso tests updated.

**Interfaces:**
- Produces:
  - `TursoStore::ensure_relational_tables(conn)` + `migrate_turso_schema(conn)`
  - `sync_outbox_batch(conn_local, turso, conn_remote, limit) -> Result<SyncReport>`
  - `SyncReport { pushed: usize, skipped: usize, failed: usize, conflicts: usize, errors: Vec<String> }`
  - `boot_merge_relational(conn_local, turso, conn_remote) -> Result<()>`
  - `purge_turso_legacy(conn_local, turso, conn_remote) -> Result<usize>` memproses `migration_cleanup` rows `turso_store`/`turso_file`, verifikasi lalu delete/ignore legacy `stores` bot keys + JSON `database_files`, hapus marker setelah sukses; boot retry memanggil ini.
- Conflict model: per-row `revision` + `updated_at` + `deleted` + `origin`; CAS UPSERT/TOMBSTONE; delete sets remote `deleted=1` and keeps row; equal revision tie-break by `(updated_at, origin)`; outbox insert same transaction; `sync_tombstones`; composite row_key; outbox unique coalescing; attempt/dead-letter; per-row delete after durable success; boot merge drains local outbox first and never restores over unsynced local rows.

- [ ] **Step 1: Write failing tests**

Using in-memory libsql DB:
- local mutation inserts `sync_outbox` row in same transaction; sync pushes row to Turso table, deletes outbox row only after success.
- remote row with newer `revision` is not overwritten; equal revision uses `(updated_at, origin)` tie-break; failed remote write keeps outbox row for retry; partial batch replay idempotent.
- composite-key table (`user_inventory`) syncs without collision; delete sets remote tombstone row (`deleted=1`) and stale lower-revision upsert is rejected (no resurrection).
- boot merge with unsynced local outbox preserves local rows; legacy `stores` JSON migration into normalized tables then verified deleted/ignored; legacy JSON `database_files` cannot be restored; remote cleanup marker retried after simulated failure; retry/backoff/dead-letter and `SyncReport` fields tested.

- [ ] **Step 2: Run tests to verify fail**

Run: `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-wa --lib pipeline::store::sync:: -v`

- [ ] **Step 3: Implement row sync + outbox + legacy Turso migration**

Add schema initialization/migration, monotonic revision allocation, composite row_key encoding, outbox coalescing/tombstones, CAS conflict handling, retry/backoff/dead-letter, boot merge, shutdown flush. Remove runtime `flush_stores_turso` JSON blob path for bot data; restrict `restore_missing_files` to SQLite snapshots and delete/ignore legacy JSON `database_files` after verification.

- [ ] **Step 4: Run tests**

Run same command + `cargo test -p oktz-wa --lib bot::tests::flush_ pipeline::tests::boot_sync`; expected PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-store/turso.rs lib/oktz-wa/pipeline/store/sync.rs lib/oktz-wa/bot.rs lib/oktz-wa/turso_backup.rs lib/oktz-wa/pipeline/store.rs src/main.rs
git commit -m "feat(turso): sync relational rows via outbox"
```

---

### Task 11: Remove JSON storage path, legacy files code, and finalize cleanup

**Files:**
- Delete: legacy JSON runtime modules/code paths:
  - `lib/oktz-store/json_store.rs`
  - `lib/oktz-wa/pipeline/sqlite_store.rs` (replaced by `store/` relational modules)
  - JSON read/write helpers in `lib/oktz-wa/pipeline/store.rs`, `legacy_json.rs` only retained if migration command still needs read-only import
- Modify: `lib/oktz-store/lib.rs`, `lib/oktz-wa/pipeline.rs`, `lib/oktz-wa/bot.rs`, `src/main.rs`, `docs/architecture.md`
- Test: workspace full compile/tests.

**Interfaces:**
- No production code path opens `settings.json`/sidecar JSON for read/write.
- `Mutation::SetUser`, `Mutation::SetGroup`, `Mutation::SetSetting` removed from `oktz-plugin-api`; all plugins use typed variants.
- `resetdb`/`hapusdata` clear relational tables transactionally with pre-reset SQLite snapshot path output preserved (`SnapshotBackup`).
- Legacy `SetUser` adapters/test fixtures removed.

- [ ] **Step 1: Write failing guard tests**

Add guard tests in `oktz-wa` that scan production Rust files for `JsonStore::open`, direct DB-file `serde_json::from_str`/`to_string` persistence, `berkas().baca_teks/tulis_teks` on `database/**`, dynamic `format!("...json")` DB paths, and all legacy filenames (`settings.json`, `lid-cache.json`, `github-monitor.json`, `owner.json`, `premium.json`, `partner.json`, `prefix.json`, `db.json`, `stickerCommands.json`, etc.) outside migration module; assert schema guard from Task 1 still passes and reset/backup writes `.sqlite3`, never `.json`.

- [ ] **Step 2: Run guard tests to verify fail**

Run: `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-wa --lib relational_guard -v`
Expected: FAIL listing remaining legacy references.

- [ ] **Step 3: Delete legacy runtime code and update docs**

Remove `JsonStore` runtime usage and `SetUser`/`SetGroup`/`SetSetting` enum variants; update all plugin imports/tests including `src/main.rs` settings seed; verify reset/backup from Task 5 already writes SQLite snapshot (no JSON); update `docs/architecture.md` persistence section; keep migration read-only parser only if needed. Ensure Task 5-10 file coverage includes every production DB writer/reader before deleting adapters.

- [ ] **Step 4: Run full checks and tests**

Run:
```bash
cargo fmt --all -- --check
CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo check --workspace
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-wa --lib
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p oktz-plugins --lib
```
Expected: all pass; guard test passes; no `JsonStore` production references.

- [ ] **Step 5: Commit**

```bash
git add lib plugin docs src
git commit -m "refactor(store): remove json storage path and legacy mutation api"
```

---

### Task 12: Release and post-migration operational verification

**Files:**
- Modify: `docs/architecture.md`, `README.md` if runtime path/deletion behavior changed
- Optionally: migration fixture docs under `docs/superpowers/specs/2026-12-25-full-relational-db-design.md`

- [ ] **Step 1: Run release checks locally**

Run `cargo fmt --all -- --check`; `CARGO_PROFILE_DEV_DEBUG=0 cargo check --workspace`; focused + full test commands from Task 11.

- [ ] **Step 2: Commit/push/tag release**

Push main and tag next `v*`; verify `ci` and `release` workflows succeed and assets exist.

- [ ] **Step 3: Verify migration command dry-run/backup behavior in test env**

Use temp dir fixture with all legacy files + `database/wa/oktz-run.db` + unknown file; run `oktz migrate-db`; verify leaf parity/counts/sums, target DB valid, allowlisted legacy files/folders removed, session/unknown files preserved, pre-existing target safety, cleanup retry, and Turso JSON cannot resurrect files.

- [ ] **Step 4: Report migration summary**

Report changed schema, migrated systems, legacy deleted paths, tests, and release tag.
