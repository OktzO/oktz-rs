> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# SQLite Row Read-Through + Leaderboard Bank — Design

Tanggal: 2026-12-26
Status: disetujui user (pendekatan A)

## Intent

Menghapus beban snapshot penuh `JsonStore` pada mode relasional. Pipeline membaca
hanya row yang dibutuhkan lewat PK/index SQLite, menulis hanya row terdampak, dan
leaderboard menghitung ranking + total di SQL dengan saldo bank (`rpg.bank`)
tetap dihitung sebagai bagian koin.

## Baseline terukur (10.000 user / 200 grup, debug)

- `open_relational`: 1.558 ms CPU, +87.632 KB RSS (~8,7 KB/user).
- Flush 1.000 `AddExp`: 209 ms CPU, +8.540 KB RSS.
- Bank via `Mutation::SetUser`: 0,811 ms/op; `AddKoin`: 0,279 ms/op.
- Leaderboard snapshot: 34,6 ms/op; clone snapshot: +75.400 KB RSS.
- `sync_outbox WHERE revision >` dan ranking scan penuh (`EXPLAIN QUERY PLAN`).

## Keputusan

- Mode relasional tidak lagi memuat `all_snapshot` saat boot dan tidak lagi
  reload/patch snapshot setelah write.
- `user_entry`, `group_entry`, `settings_entry` query per-row lewat SQLite +
  cache bounded (user 512, grup 64, settings 1) di `StoreContext`.
- Cache diinvalidasi per key dari `sync_outbox` yang berubah setelah transaksi;
  `clear_caches()` dipanggil saat shutdown dan menjalankan `shrink_memory`.
- `apply_relational` hanya menulis SQLite, membaca key berubah, invalidasi cache,
  dan menandai dirty Turso.
- Hot path EXP/energi memakai query kolom spesifik (PK lookup), bukan clone user
  penuh; `tambah_exp_pesan` hanya membaca user saat level-up.
- Bank memakai mutasi typed atomik dalam satu transaksi:
  `AdjustKoin { delta: -amount }` + `AdjustRpgStat { stat: Bank, delta: +amount }`
  (kebalikan untuk withdraw), bukan `SetUser` yang DELETE+cascade+reimport.
- Leaderboard memakai method SQL di `StoreView`:
  `leaderboard(field, me, limit) -> Option<LeaderboardSnapshot>`; ranking koin =
  `users.koin + COALESCE(user_rpg.bank, 0)`, total SUM dan rank saya dihitung di
  SQL. Fallback in-memory tetap ada untuk test/non-relasional dan ikut menjumlahkan
  bank.
- Index baru: `sync_outbox(revision)`, `users(deleted, exp DESC)`,
  `users(deleted, energi DESC)`, `user_pet_storage(user_key)`,
  `store_product_stock_items(product_id)`, `leaderboard_koin(total DESC)`.
  Tabel lokal turunan `leaderboard_koin(user_key, total)` dijaga trigger SQLite
  untuk `koin + rpg.bank` (tidak dimirror ke Turso) agar leaderboard koin
  top-N/SUM/rank tidak scan penuh + join berulang; backfill saat upgrade.
  `SCHEMA_VERSION = 2`; buka DB lama menjalankan DDL `IF NOT EXISTS` + backfill
  + update checksum.
- PRAGMA koneksi: `cache_size = -2048`, `mmap_size = 0`, `journal_size_limit =
  67108864` (di samping WAL/NORMAL/busy_timeout/foreign_keys yang ada).
- Dokumentasi README/architecture diperbarui ke SQLite relasional + Turso
  row-level; dokumen ini dan benchmark menjadi bukti before/after.

## Non-goals

- Tidak migrasi 310 pemanggil `Mutation::SetUser` lain di luar bank.
- Tidak mengubah format balasan plugin kecuali angka leaderboard koin kini
  memasukkan bank.
- Tidak mengubah skema tabel/kolom domain (hanya index + versi skema).

## Verifikasi

- Test target `oktz-wa` pipeline store + plugin bank/leaderboard.
- `EXPLAIN QUERY PLAN` memakai index untuk outbox revision dan ranking exp/energi.
- Benchmark `lib/oktz-wa/tests/bench_store.rs` sebelum/sesudah pada 10.000 user.
- `cargo fmt`, `cargo clippy --release --all-targets`, `cargo check --workspace`.
