# PN/LID Merge Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Canonicalize PN/LID identities, merge all duplicate LID rows aggressively with Turso tombstones, and flush stale RAM caches after merge.

**Architecture:** Add `store/merge.rs` holding SQLite alias resolution, one-alias merge, and full boot cleanup. `mutations.rs` resolves every user target through it and merges on `UpsertLidCache`. `store.rs` resolves reads and flushes caches after merge. Call cleanup on open and after Turso boot pull.

**Tech Stack:** Rust 2024, diesel SQLite, libsql remote Turso, existing mutation/outbox sync.

**Spec:** docs/superpowers/specs/2026-12-27-pn-lid-merge-design.md

## Review Focus

- Merge when only LID row exists and PN row is absent.
- Merge idempotency on repeated boot/Turso sync.
- Turbo/Turso tombstone: local LID deletes sync remotely without resurrection.
- Stale user cache/lid_cache after merge.
- Child rows with unique conflict keys (inventory, stats, access, memberships).

---

### Task 1: Failing behavior tests

**Files:** `lib/oktz-wa/pipeline/tests.rs`

- [ ] Add test: `pn_lid_alias_merge_sums_users_and_flushes_cache` — PN + LID rows, warm cache, `save_lid_pairs`; assert merged coin/bank/inventory, one user row, one leaderboard row, LID target mutation writes PN, cache cleared, lid column set.
- [ ] Add test: `boot_cleanup_merges_preexisting_mapped_lid_rows` — insert mapping directly into SQLite, reopen StoreContext; assert duplicate removed and idempotent on second open.
- [ ] Run targeted tests, expect FAIL.

### Task 2: Alias resolver + merge module

**Files:** create `lib/oktz-wa/pipeline/store/merge.rs`, modify `store.rs`, `mutations.rs`, `schema.rs` if needed.

- [ ] Implement `resolve_key(conn, key) -> String` reading `lid_cache` directly.
- [ ] Implement transactional merge: PN user scalar merge, child tables merge, physical delete LID rows, outbox delete + sync tombstones, PN `lid` backfill.
- [ ] Implement `merge_all_lid_duplicates(conn, now_ms)` scanning active `lid_cache`.
- [ ] `mutations::key_of(conn, jid)` canonicalizes targets; `UpsertLidCache` merges immediately.
- [ ] Store reads (`user_by_key`, `user_entry`, `user_exp`, `user_energi`, `leaderboard` me key) resolve aliases.
- [ ] After merge/cleanup/`UpsertLidCache`, call `clear_caches()` (invalidates caches + `PRAGMA shrink_memory`).
- [ ] Boot: cleanup on `open_relational`, cleanup after Turso boot merge + clear caches.
- [ ] Run targeted tests, expect PASS.

### Task 3: Verify and release

- [ ] `cargo fmt`
- [ ] `cargo clippy --release --all-targets` (or check)
- [ ] `cargo test -p oktz-wa` targeted + full relevant tests
- [ ] `cargo check --workspace`
- [ ] Commit, push main, tag release, verify GitHub Actions + release asset.
