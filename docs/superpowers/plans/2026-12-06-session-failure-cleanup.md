# Session Failure Cleanup Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Stop the 15s `unable to open database file` spam and delete broken Signal sessions after two consecutive encrypt failures.

**Architecture:** The spam comes from r2d2 pools that keep opening a session DB whose directory was removed by jadibot teardown. Stop proactive pool refills and wait for the store release before deleting the jadibot directory. Encrypt failures are counted in the shared `SignalStoreCache`; on the second consecutive failure the session is dropped and the cache is flushed. `.clearsessiondb` is not changed because the automatic path now removes the broken sessions it used to leave behind.

**Tech Stack:** Rust, diesel/r2d2 SQLite pools, wacore send/encrypt, whatsapp-rust `SignalStoreCache`.

**Spec:** this plan (no separate spec; the requirements are in this document).

## Global Constraints

- Keep prekeys, signed prekeys, device row, app-state keys, and creds. Deleting those breaks pairing/decryption.
- Delete only the per-device Signal session after two consecutive encrypt failures.
- Do not add dependencies.
- Keep the change small; follow existing vendored-crate patterns.

## Review Focus

- A stale jadibot DB path must not be re-opened after teardown.
- A first encrypt failure must preserve the session (temporary network/bundle failure).
- A second consecutive failure must delete only that device's session.
- A successful encrypt must reset the failure counter.
- The main bot's DB must never be removed by teardown.

---

### Task 1: Stop r2d2 from refilling deleted session DBs

**Files:**
- Modify: `vendor/wa-sqlite-storage/src/sqlite_store.rs`

**Interfaces:**
- Consumes: `crate::pool::builder(thread_pool)`.
- Produces: writer pool with `min_idle(Some(0))` on native.

- [ ] **Step 1: Set writer pool `min_idle(0)`**

```rust
#[cfg(not(target_family = "wasm"))]
let builder = builder.min_idle(Some(0));
let pool = builder
    .max_size(pool_size)
    ...
```

- [ ] **Step 2: `cargo check -p whatsapp-rust-sqlite-storage`**

- [ ] **Step 3: Commit**

### Task 2: Wait for store release before deleting jadibot dir

**Files:**
- Modify: `lib/oktz-wa/jadibot.rs`

**Interfaces:**
- Consumes: `BotHandle::shutdown`, `Client::store_release`, `OpsPenutup::hentikan`.
- Produces: `async fn tutup_sesi(owner, number, client, handle, ops)`.

- [ ] **Step 1: Add `tutup_sesi`**
- [ ] **Step 2: Call it from `teardown_koneksi` before `remove_dir_all`**
- [ ] **Step 3: Call it from the stop loop before `remove_dir_all`**
- [ ] **Step 4: `cargo check -p oktz-wa`**

### Task 3: Drop sessions after two encrypt failures

**Files:**
- Modify: `vendor/wacore/src/store/signal_cache.rs`
- Modify: `vendor/wacore/src/send.rs`
- Modify: `vendor/wacore/src/send/encrypt.rs`
- Modify: `vendor/wacore/src/send/tests.rs`
- Modify: `vendor/whatsapp-rust/src/store/signal_adapter.rs`

**Interfaces:**
- Produces: `SignalStoreCache::note_session_encrypt_failure(&ProtocolAddress) -> bool`, `clear_session_encrypt_failure(&ProtocolAddress)`.
- Produces: `SessionFailureHook { on_failure, on_success }`.
- `SignalStores` gains `failure_hook: Option<Arc<dyn SessionFailureHook + Send + Sync>>`.

- [ ] **Step 1: Add failure counter to `SignalStoreCache`**
- [ ] **Step 2: Add `SessionFailureHook` and call it in `encrypt_one_device`**
- [ ] **Step 3: Implement hook for `SessionAdapter` (delete session + flush)**
- [ ] **Step 4: Add `failure_hook: Some(...)` in `SignalStoreAdapter::as_signal_stores` and `None` in test literals**
- [ ] **Step 5: Add unit test for two-failure counter**
- [ ] **Step 6: `cargo check` and targeted tests**

### Task 4: Release

- [ ] Commit with `fix(session): ...`
- [ ] Push main
- [ ] Push tag `v*`
- [ ] Verify release workflow and assets
