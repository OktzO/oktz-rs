> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# SQLite Row Read-Through + Leaderboard Bank Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Hapus snapshot penuh dari mode relasional, baca/tulis row SQLite saja, hitung leaderboard + bank di SQL, dan tambah index/PRAGMA/lifecycle footprint.

**Architecture:** `StoreContext` mode relasional menjadi read-through SQLite dengan cache bounded dan invalidasi per-key. Mutasi hanya menulis SQLite lalu invalidasi cache; leaderboard punya query SQL top-N + total + rank; bank memakai mutasi typed.

**Tech Stack:** Rust 2024, diesel SQLite, serde_json DTO runtime, oktz-plugin-api `StoreView`.

**Spec:** `docs/superpowers/specs/2026-12-26-sqlite-row-optimization-design.md`

## Global Constraints

- Tidak ada kolom/tabel JSON baru; DTO `Value` hanya runtime.
- Pertahankan fallback non-relasional (`StoreContext::new(JsonStore)`) untuk test lama.
- Jangan tambah dependency baru.
- Test ditulis dulu dan gagal sebelum implementasi (RED→GREEN).
- Komentar hanya untuk invariant/alasan non-obvious.

## Review Focus

- Cache stale setelah mutasi user/group/settings/lid_cache → test invalidasi per key.
- DB lama versi 1 dibuka harus naik ke skema versi 2 tanpa kehilangan data.
- Leaderboard ties/kunci invalid/LID tetap tidak bocor sebagai `lid:` mentah.
- Shutdown harus membebaskan cache (capacity 0) tanpa panic.
- Bank deposit/withdraw tetap menolak saldo kurang/amount invalid dan atomik.

---

### Task 1: Index + skema versi 2

**Files:**
- Modify: `lib/oktz-wa/pipeline/store/schema.rs`
- Test: `lib/oktz-wa/pipeline/store/schema.rs`

**Interfaces:**
- Produces: `SCHEMA_VERSION = 2`; `create_schema(&mut conn)` idempotent menambah index dan update checksum.

- [x] Test `upgrade_schema_adds_indexes_and_bumps_version` membuat DB `create_schema`, drop index baru, set `schema_migrations` versi 1 checksum `'old'`, panggil `create_schema` lagi, assert versi 2 + index ada + `assert_relational_schema` lolos.
- [x] Jalankan test → FAIL (versi 1/index belum ada).
- [x] Tambah index ke `ddl_statements`, bump `SCHEMA_VERSION=2`, panggil `create_schema` di `open_relational` sebelum `assert_relational_schema`.
- [x] Jalankan test schema → PASS.

### Task 2: StoreContext read-through + cache lifecycle

**Files:**
- Modify: `lib/oktz-wa/pipeline/store.rs`, `lib/oktz-wa/pipeline/store/read.rs`, `lib/oktz-wa/pipeline/exp.rs`, `lib/oktz-wa/pipeline/process.rs`, `lib/oktz-wa/pipeline/events.rs`
- Test: `lib/oktz-wa/pipeline/tests.rs`

**Interfaces:**
- Produces: `StoreContext::clear_caches(&self)`, `StoreContext::user_exp(&self, jid: &str) -> Option<i64>`, `StoreContext::user_energi(&self, jid: &str) -> Option<i64>`, cache bounded internal; `open_relational` tidak memanggil `read::all_snapshot`.
- Produces: `read::user_exp`, `read::user_energi`, `read::store_totals`; `apply_relational` tanpa reload/patch snapshot.

- [x] Test `relational_cache_invalidates_after_writes_and_clear_shrinks` (create/update/delete user, group, setting, lid; `user_exp`/`user_energi` scalar; `clear_caches` tidak panic & data tetap terbaca dari DB).
- [x] Test `relational_shutdown_clears_cache_capacity` (via pipeline shutdown or `StoreContext::clear_caches` exposed test helper) → assert kapasitas cache 0.
- [x] Jalankan test target → FAIL.
- [x] Implement cache bounded `FifoCache` (HashMap + VecDeque, cap 512/64), settings cache Arc; `open_relational` buat snapshot kosong, buat schema/upgrade, tanpa `all_snapshot`; PRAGMA `cache_size=-2048`, `mmap_size=0`, `journal_size_limit=67108864`.
- [x] `apply_relational`: write → `outbox_changes_since` → invalidasi user/group/settings/totals; tidak sentuh snapshot/dirty sama.
- [x] `user_entry`/`group_entry`/`settings_entry`/`setting`/`store_totals`/RouterContext/StoreSnapshot relational memakai query/cache; `restore_all`/`reload_relational_snapshot` invalidasi cache.
- [x] `exp.rs` pakai `user_exp`/`user_energi`; `tambah_exp_pesan` hanya ambil user saat level-up; `process.rs` autoTyping pakai `ctx.setting("autoTyping")`.
- [x] `Pipeline::shutdown` panggil `self.ctx.clear_caches()`; `clear_caches` shrink cache + `PRAGMA shrink_memory`.
- [x] Jalankan test store/pipeline yang relevan → PASS.

### Task 3: Bank mutasi typed

**Files:**
- Modify: `plugin/src/rpg/bank.rs`
- Test: `plugin/src/rpg/bank.rs`

**Interfaces:**
- Consumes: `Mutation::AdjustKoin`, `Mutation::AdjustRpgStat` (`RpgStat::Bank`).
- Produces: deposit = `[AdjustKoin { delta: -amount }, AdjustRpgStat { stat: Bank, delta: +amount }]`, withdraw kebalikannya.

- [x] Update test `write_of` mengharapkan 2 mutasi typed; tambah test assert tidak ada `Mutation::SetUser`.
- [x] Jalankan test bank → FAIL.
- [x] Implement `bank.rs` pakai `.mutating(vec![...])`; reply saldo/bank tetap.
- [x] Jalankan test bank → PASS.

### Task 4: Leaderboard SQL + bank counted

**Files:**
- Modify: `lib/oktz-plugin-api/store.rs`, `lib/oktz-wa/pipeline/store.rs`, `lib/oktz-wa/pipeline/store/read.rs`, `plugin/src/main/leaderboard.rs`
- Test: `lib/oktz-wa/pipeline/tests.rs`, `plugin/src/main/leaderboard.rs`

**Interfaces:**
- Produces di `oktz_plugin_api::store`:
  `LeaderboardRow { jid, koin, bank, exp, energi, level, name, lid }`,
  `LeaderboardSnapshot { rows: Vec<LeaderboardRow>, total_field: i64, total_users: usize, my_rank: Option<usize> }`,
  `StoreView::leaderboard(&self, field: &str, me: &str, limit: usize) -> Option<LeaderboardSnapshot> { None }`.
- `StoreContext::leaderboard(&self, field, me, limit) -> Option<LeaderboardSnapshot>` publik untuk benchmark.
- `read::leaderboard(conn, field, me_key, limit)` query top-N + SUM + rank; koin = `koin + COALESCE(bank,0)`.

- [x] Test `relational_leaderboard_counts_bank_in_koin_ranking` (user A koin 100 bank 500, user B koin 400 bank 0 → A top, total 1000, rank benar).
- [x] Test plugin `koin_leaderboard_includes_bank_balance` (fallback settings path) → FAIL.
- [x] Jalankan test → FAIL.
- [x] Implement tipe + trait method + SQL query/index plan + `StoreSnapshot` override + `StoreContext` helper.
- [x] Update `leaderboard.rs` pakai `store.leaderboard`; fallback `load_users` hitung `koin+bank`; hapus clone Vec besar di jalur SQL.
- [x] Jalankan test leaderboard oktz-wa + plugin → PASS.

### Task 5: Docs + benchmark before/after

**Files:**
- Modify: `lib/oktz-wa/tests/bench_store.rs`, `README.md`, `README.id.md`, `docs/architecture.md`

- [x] Update bench: ukur open, reads, bank typed, add_koin, flush, leaderboard SQL, clear cache; jalankan `BENCH_USERS=10000 cargo test -p oktz-wa --test bench_store -- --ignored --nocapture`.
- [x] Catat hasil before/after di laporan akhir.
- [x] Update docs: relational SQLite + Turso row-level, row read-through/cache/index, hapus klaim blob JSON/Turso `stores` dan adapter JSON store.
- [x] Jalankan `cargo fmt`, `cargo clippy --release --all-targets`, `cargo check --workspace`, test relevan + full test yang memungkinkan.
