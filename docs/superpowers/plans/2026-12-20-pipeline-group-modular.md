> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# Modularisasi Pipeline dan Group Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Pecah `oktz-wa/pipeline.rs` dan `oktz-router/group.rs` per tanggung jawab tanpa mengubah perilaku, plus hardening lifecycle/memory.

**Architecture:** `pipeline.rs` dan `group.rs` menjadi facade + lokasi tipe inti; implementasi pindah ke submodul di direktori bernama sama. Test lama dipindah utuh ke `tests.rs` masing-masing; API publik di-re-export dari facade. Perubahan perilaku dibatasi pada pembersihan lifecycle shutdown dan abort task yatim.

**Tech Stack:** Rust 2024, cargo workspace, tokio, serde_json, whatsapp-rust.

**Spec:** `docs/superpowers/specs/2026-12-20-pipeline-group-modular-design.md`

## Global Constraints

- Tidak ada dependency baru.
- Tidak mengubah urutan `default_gate_chain`, teks balasan, wire protobuf, atau skema store.
- API publik `oktz_wa` dan `oktz_router` yang dipakai crate lain/test integrasi tetap sama.
- Tanpa komentar yang menjelaskan hal jelas; pertahankan komentar invariant penting.
- Gunakan `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0` untuk test lokal berat.
- Commit identity `OktzO <oktznih@outlook.com>`.
- Worktree karantina: branch `refactor/pipeline-group-modular`.

## Review Focus

- Task per-pesan di `Pipeline::run` tidak boleh detached saat shutdown/reconnect (pegang `Arc<Pipeline>`/`ClientSender`).
- `Pipeline::shutdown` harus membersihkan + shrink `chat_timers`, session plugin, dedup, throttle, wrapped handlers, roster/media/lid, `spam`/auto-work, `antispr_retracted`, `GateState`, dan pending EXP/energi; `BanState` seen-cache juga dibersihkan.
- Tidak ada task per-pesan/child yang detached setelah reconnect (`attach`) atau shutdown; tidak ada `Arc<Pipeline>` tertahan.
- Urutan dan keputusan gate grup harus identik dengan baseline; semua test `group::tests` lulus.
- API lama tetap compile di `src/`, integration tests, `lib/oktz-wa/*`, `lib/oktz-router/*`.
- Hot path tidak boleh menambah clone/alokasi signifikan; pemisahan modul tidak mengubah `Arc`/lock behavior.
- Verifikasi akhir mencakup `cargo check --workspace --all-targets`, `cargo test --workspace --no-run`, test integrasi `live_route`/`menu_card`, `cargo fmt --check`, dan `cargo clippy --release --all-targets`.

---

### Task 1: Baseline dan dokumen

**Files:**
- Create: `docs/superpowers/specs/2026-12-20-pipeline-group-modular-design.md`
- Create: `docs/superpowers/plans/2026-12-20-pipeline-group-modular.md`

**Interfaces:**
- Consumes: repo pada commit `aee5468`.
- Produces: spesifikasi dan rencana yang menjadi acuan reviewer.

- [ ] **Step 1: Catat baseline build/test fokus**

Run: `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo check --workspace --all-targets`
Expected: sukses sebelum perubahan.

- [ ] **Step 2: Commit dokumen**

```bash
git add docs/superpowers
git commit -m "docs: add pipeline and group modularization plan"
```

### Task 2: Split `oktz-wa/pipeline` bagian data dan replay

**Files:**
- Create: `lib/oktz-wa/pipeline/jid.rs`
- Create: `lib/oktz-wa/pipeline/store.rs`
- Create: `lib/oktz-wa/pipeline/replay.rs`
- Modify: `lib/oktz-wa/pipeline.rs`

**Interfaces:**
- Consumes: API publik `normalize_user_key`, `StoreContext`, `StoreWriteError`, `apply_set_user`, `apply_set_group`, `iso_utc`, `Dedup`, `DEBOUNCE_MS`.
- Produces: `Dedup::clear(&mut self)`, `StoreContext::read` visibilitas internal; facade tetap mengekspor nama lama.

- [ ] **Step 1: Pindahkan JID, store, replay ke modul masing-masing**

`jid.rs` berisi `VALID_COUNTRY_CODES` dan fungsi JID. `store.rs` berisi `StoreContext`, mutasi, `StoreSnapshot`, `BerkasStore`, `iso_utc`. `replay.rs` berisi `DEBOUNCE_MS`, `Dedup`, `is_stale_replay`, dan method `clear` baru.

- [ ] **Step 2: Tambah re-export facade dan visibilitas internal**

`pipeline.rs` mendeklarasikan `mod jid; mod store; mod replay;` dan `pub use`/`pub(crate) use` sesuai pemakai lama. Field internal yang dipakai submodul/test saudara memakai `pub(super)`.

- [ ] **Step 3: Check compile**

Run: `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo check -p oktz-wa`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add lib/oktz-wa/pipeline.rs lib/oktz-wa/pipeline
git commit -m "refactor(wa): split pipeline jid store and replay modules"
```

### Task 3: Split pipeline sender, media, reply, message

**Files:**
- Create: `lib/oktz-wa/pipeline/sender.rs`
- Create: `lib/oktz-wa/pipeline/media.rs`
- Create: `lib/oktz-wa/pipeline/error.rs`
- Create: `lib/oktz-wa/pipeline/reply.rs`
- Create: `lib/oktz-wa/pipeline/message.rs`
- Modify: `lib/oktz-wa/pipeline.rs`

**Interfaces:**
- Consumes: `StoreContext`, `Dedup`, `RosterSource` placeholder belum dipindah; item lintas modul `pub(super)` atau `pub(crate)`.
- Produces: `MessageSender`, `ClientSender`, `SentMessage`, `SendBox`, `PipelineError`, `ReplyTarget`, `Rendered`, `PendingMedia`, `render_reply`, `extract_body`, `reply_target`, `text_message`, `context_info` tetap di-re-export dari `pipeline.rs`.

- [ ] **Step 1: Pindahkan pengiriman dan media**

`sender.rs`: trait sender, `ClientSender`, retry grup, timer ephemeral, upload header kartu. `media.rs`: download/load media, `build_media_message`, thumbnail, options. `error.rs`: `PipelineError`.

- [ ] **Step 2: Pindahkan render dan ekstraksi pesan**

`reply.rs`: tipe reply/media pending, `render_reply`, `decision_to_reply`, teks mode. `message.rs`: `extract_body`, wire type, quoted, mention, log helper.

- [ ] **Step 3: Pertahankan re-export publik dan internal**

Pastikan `crate::pipeline::{extract_body, MediaKind, PendingMedia, PendingPreview, QuoteSource, Rendered, ReplyTarget, context_info, text_message}` tetap resolve.

- [ ] **Step 4: Jalankan test pipeline yang relevan**

Run: `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-wa --lib pipeline::tests`
Expected: semua test lama lulus.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-wa/pipeline.rs lib/oktz-wa/pipeline
git commit -m "refactor(wa): split pipeline sender media reply and message"
```

### Task 4: Split pipeline roster, plugin context, identity

**Files:**
- Create: `lib/oktz-wa/pipeline/roster.rs`
- Create: `lib/oktz-wa/pipeline/plugin_ctx.rs`
- Create: `lib/oktz-wa/pipeline/identity.rs`
- Modify: `lib/oktz-wa/pipeline.rs`

**Interfaces:**
- Consumes: `ClientSender` dari `sender.rs`; `StoreContext`, `normalize_user_key`.
- Produces: `RosterSource`, `NoRoster`, `roster_from`, `roster_identitas`, `PluginCtxSource`, `WrappedHandlers`, `Identity`; semua field yang dipakai test (`RosterCache.map/ttl`, field `PluginCtxSource`, `WrappedHandlers.map`, `Dedup.entries`) ber-visibilitas `pub(super)` atau diakses lewat method `clear`.

- [ ] **Step 1: Pindahkan roster dan plugin context**

`roster.rs`: trait `RosterSource`, `NoRoster`, impl untuk `ClientSender`, cache roster, helper identitas. `plugin_ctx.rs`: `PluginCtxSource`, `WrappedHandlers`, LID cache. `identity.rs`: `Identity` dan helper inherited.

- [ ] **Step 2: Jaga test internal**

Beri `pub(super)` pada field/test-helper yang dipakai `pipeline::tests` (`RosterCache.map`, field `PluginCtxSource`, `WrappedHandlers.map` bila perlu).

- [ ] **Step 3: Check dan test**

Run: `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-wa --lib pipeline::tests`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add lib/oktz-wa/pipeline.rs lib/oktz-wa/pipeline
git commit -m "refactor(wa): split pipeline roster plugin ctx and identity"
```

### Task 5: Split pipeline rate limit, delivery, process, events, exp, group runtime

**Files:**
- Create: `lib/oktz-wa/pipeline/rate_limit.rs`
- Create: `lib/oktz-wa/pipeline/delivery.rs`
- Create: `lib/oktz-wa/pipeline/process.rs`
- Create: `lib/oktz-wa/pipeline/events.rs`
- Create: `lib/oktz-wa/pipeline/exp.rs`
- Create: `lib/oktz-wa/pipeline/group_runtime.rs`
- Modify: `lib/oktz-wa/pipeline.rs`
- Create: `lib/oktz-wa/pipeline/tests.rs`

**Interfaces:**
- Consumes: seluruh modul pipeline sebelumnya.
- Produces: `SendThrottle` dengan `wait(&self, chat: &str)`, `clear(&self)`, dan helper jeda; `process.rs` memuat `process`/`dispatch_target`/`caller_of`; `delivery.rs` memuat render/deliver/kirim; `events.rs` memuat `run`/`attach`/`shutdown`/handler; `exp.rs` memuat EXP/energi; `group_runtime.rs` memuat event grup/SPR; `pipeline::tests` memuat test lama.

- [ ] **Step 1: Pindahkan throttle kirim ke `rate_limit.rs`**

Buat `SendThrottle` berisi `last_send` dan `last_send_chat`; `throttle_send` memanggil `self.send_throttle.wait(chat).await`. Perilaku jeda 2–3 detik, gap global 300ms, prune 2048 entri identik.

- [ ] **Step 2: Pindahkan delivery/process/exp/events/group runtime**

Pindahkan blok `impl Pipeline` sesuai kategori. `Pipeline` struct tetap di `pipeline.rs` agar test child bisa mengakses field internal. Handler event, channel alias, `paralel_maks`, `now_ms` pindah ke `events.rs`; EXP dan energi pending ke `exp.rs`; event grup/welcome/anticulik/sewa/SPR ke `group_runtime.rs`.

- [ ] **Step 3: Pindahkan test utuh ke `pipeline/tests.rs`**

`#[cfg(test)] mod tests;` di facade; test menambah `use super::<modul>::*` seperlunya. Jangan ubah assertion perilaku.

- [ ] **Step 4: Verifikasi**

Run: `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-wa --lib pipeline::tests`
Expected: PASS semua test pipeline.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-wa/pipeline.rs lib/oktz-wa/pipeline
git commit -m "refactor(wa): split pipeline runtime into focused modules"
```

### Task 6: Split `oktz-router/group.rs`

**Files:**
- Create: `lib/oktz-router/group/types.rs`
- Create: `lib/oktz-router/group/runner.rs`
- Create: `lib/oktz-router/group/helpers.rs`
- Create: `lib/oktz-router/group/antispr.rs`
- Create: `lib/oktz-router/group/links.rs`
- Create: `lib/oktz-router/group/text.rs`
- Create: `lib/oktz-router/group/status.rs`
- Create: `lib/oktz-router/group/media.rs`
- Create: `lib/oktz-router/group/moderation.rs`
- Create: `lib/oktz-router/group/scanners.rs`
- Create: `lib/oktz-router/group/detection.rs`
- Create: `lib/oktz-router/group/mini_regex.rs`
- Create: `lib/oktz-router/group/custom.rs`
- Create: `lib/oktz-router/group/tests.rs`
- Modify: `lib/oktz-router/group.rs`

**Interfaces:**
- Consumes: API publik `GroupCaller`, `Participant`, `GroupSettings`, `Slowmode`, `CustomRule`, `GateEnv`, `GateOutcome`, `Decision`, `GateInput`, `Gate`, `GroupGuard`, `default_gate_chain`, `detect_hidden_watermark`, `sender_is_admin`, `bot_is_admin`, `detect_judol`, `detect_phishing`, `analyze_custom_pattern`, `match_custom_rule`, `MiniRegex`.
- Produces: facade `group.rs` dengan `mod` + `pub use`/`pub(super) use`; urutan gate dan semua signature sama.

- [ ] **Step 1: Pindahkan tipe dan runner**

``types.rs` berisi seluruh struct/enum data dan `Decision` impl. `runner.rs` berisi `GateFn`, `Gate`, `GroupGuard`, dan `default_gate_chain`; evaluasi slowmode tetap di `moderation.rs`.

- [ ] **Step 2: Pindahkan gate per kategori**

`antispr.rs`: watermark + gate. `links.rs`: tiga gate link. `text.rs`: judol, phising, custom. `status.rs`: antitagsw, antiswgc, hidetag. `media.rs`: antidocument/media/sticker. `moderation.rs`: antibot/analyze, mute/mutedmember/mutegc, slowmode + `SlowVerdict`/`eval_slowmode`/helper delay. `helpers.rs`: self-skip, pesan, admin matching, mode normalization.

- [ ] **Step 3: Pindahkan scanner, deteksi, regex, custom rule**

`scanners.rs`: TLD/link scanner termasuk `is_regex_whitespace` bersama. `detection.rs`: judol/phising dan helper URL. `mini_regex.rs`: compiler + engine. `custom.rs`: analyzer + cache regex + `match_custom_rule`.

- [ ] **Step 4: Pindahkan test dan check**

Run: `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-router --lib group::tests`
Expected: PASS, termasuk `default_chain_order_is_stable`.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-router/group.rs lib/oktz-router/group
git commit -m "refactor(router): split group protection into focused modules"
```

### Task 7: Split `oktz-router/gates.rs`

**Files:**
- Create: `lib/oktz-router/gates/rate_limit.rs`
- Create: `lib/oktz-router/gates/auto_work.rs`
- Create: `lib/oktz-router/gates/cooldown.rs`
- Create: `lib/oktz-router/gates/energy.rs`
- Create: `lib/oktz-router/gates/tests.rs`
- Modify: `lib/oktz-router/gates.rs`

**Interfaces:**
- Consumes: semua item `oktz_router::gates::*` lama, termasuk `ConsumeOk`, `ConsumeErr`, `RateLimiter`, `AutoWorkSettings`, `AutoWorkDecision`, `AutoWorkGuard`, `InMemoryCooldowns`, `EnergyTxn`, `InMemoryEnergi`, `EnergiSettings`, `EnergiDecision`.
- Produces: facade `gates.rs` dengan re-export lengkap; `RateLimiter::clear(&mut self)`; `gates/tests.rs` menggantikan `mod tests` lama sehingga filter `gates::tests` tetap ada.

- [ ] **Step 1: Pindahkan isi per kategori**

`rate_limit.rs`: `Entry`, `ConsumeOk`, `ConsumeErr`, `RateLimiter` + `clear`, `is_spamming`, `is_spam_exempt`. `auto_work.rs`: settings/decision/guard. `cooldown.rs`: trait/check/set/in-memory. `energy.rs`: txn/settings/charge/render helper.

- [ ] **Step 2: Facade dan pindahkan test**

`gates.rs` hanya modul + `pub use`; pindahkan test utuh ke `gates/tests.rs`; `#[cfg(test)] mod tests;`.

- [ ] **Step 3: Verifikasi dan commit**

Run: `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-router --lib gates::tests`
Expected: PASS.

```bash
git add lib/oktz-router/gates.rs lib/oktz-router/gates
git commit -m "refactor(router): split rate limit auto-work cooldown and energy gates"
```

### Task 8: Hardening lifecycle, memory, dan docs

**Files:**
- Modify: `lib/oktz-wa/pipeline.rs`
- Modify: `lib/oktz-wa/pipeline/{events,process,delivery,replay,rate_limit,exp,group_runtime}.rs`
- Modify: `lib/oktz-wa/pipeline_gate.rs`
- Modify: `lib/oktz-wa/ban.rs`
- Modify: `lib/oktz-wa/pipeline/tests.rs`
- Modify: `docs/architecture.md`
- Modify: `docs/ios-menu.md`

**Interfaces:**
- Consumes: `Dedup::clear`, `SendThrottle::clear`, `RateLimiter::clear`, `GateState`, `Pipeline` fields.
- Produces: `GateState::clear(&self)` (clear + shrink cooldown/energi/last_message/spam/in_flight), `BanState::clear_seen(&self)` (clear + shrink seen/seen_order), task ingest abort-on-drop, shutdown membersihkan semua cache per-koneksi.

- [ ] **Step 1: Tulis test lifecycle RED**

Test di `pipeline/tests.rs`:
- `shutdown_membersihkan_cache_sesi_dan_timers`: isi `chat_timers`, session plugin, dedup, throttle (global+per-chat), wrapped handler, roster, recent media/data, lid cache, spam, auto-work decisions/limiter, antispr set, gate state; panggil `shutdown`; assert semua kosong dan kapasitas map yang relevan 0/`shrink_to_fit` (cek `capacity() == 0`).
- `shutdown_membersihkan_pending_exp_dan_ban_seen`: isi `exp_pending`, `energi_pending`, `BanState::note_inbound`; shutdown; assert kosong/shrink.
- `drop_ingest_membatalkan_task_anak`: task pending di `run` (termasuk saat menunggu `prev`/semaphore), abort/drop `run`, yield, assert `Weak::strong_count`/abort handle selesai dan tidak ada task hidup.
- `attach_ulang_tidak_meninggalkan_worker_generasi_lama`: dua attach berturut-turut, pastikan worker lama selesai/aborted dan hanya satu generasi aktif.

Run test baru → FAIL (RED).

- [ ] **Step 2: Implementasi GREEN**

`Dedup::clear`, `SendThrottle::clear`, `RateLimiter::clear`, `GateState::clear`, `BanState::clear_seen`. `Pipeline::shutdown` memanggil semua clear + shrink termasuk `GateState`, `exp_pending`/`energi_pending` setelah flush attempt, `ban.clear_seen()`, `chat_timers`, `sessions`, `spam`, `auto_work_limiter`, `auto_work.decisions`, `antispr_retracted`, dedup, throttle, wrapped, roster/media/lid. `Pipeline::run` bungkus handle task per-chat dan `prev` dengan abort-on-drop; pastikan drop/abort `run` membatalkan anak. Jangan ubah perilaku proses selain cleanup.

- [ ] **Step 3: Update dokumentasi**

Update `docs/architecture.md`: peta modul pipeline (`jid/store/replay/sender/media/error/reply/message/roster/plugin_ctx/identity/rate_limit/delivery/process/events/exp/group_runtime`), group (`types/runner/helpers/antispr/links/text/status/media/moderation/scanners/detection/mini_regex/custom`), gates (`rate_limit/auto_work/cooldown/energy`), dan kontrak shutdown/cache lifecycle. Update line ref `docs/ios-menu.md:38` agar tidak menunjuk nomor baris lama.

- [ ] **Step 4: Verifikasi**

Run:
```bash
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo fmt --check
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo check --workspace --all-targets
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-router --lib group::tests
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-router --lib gates::tests
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-wa --lib pipeline::tests
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test --workspace --no-run
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-wa --test live_route --test menu_card
cargo clippy --release --all-targets
```
Expected: PASS; test lifecycle baru RED→GREEN.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-wa/pipeline.rs lib/oktz-wa/pipeline lib/oktz-wa/pipeline_gate.rs lib/oktz-wa/ban.rs docs/architecture.md docs/ios-menu.md
git commit -m "refactor: harden pipeline lifecycle and document module layout"
```

### Task 9: Reviewer subagent dan verifikasi docs

**Files:**
- Modify: hanya jika reviewer menemukan bug/docs mismatch.

**Interfaces:**
- Consumes: seluruh branch `refactor/pipeline-group-modular`.
- Produces: laporan review independen + perbaikan bila perlu.

- [ ] **Step 1: Dispatch subagent reviewer**

Minta reviewer membaca `docs/architecture.md`, spec, plan, dan diff branch; jalankan minimal check/test fokus; cek: struktur sesuai docs, perilaku gate/urutan sama, tidak ada API break, tidak ada task/cache leak, tidak ada regresi performa hot path, dan test lifecycle benar-benar menguji pembersihan.

- [ ] **Step 2: Tindak lanjuti temuan**

Perbaiki temuan valid, ulangi verifikasi Task 8 Step 4, commit perbaikan.

- [ ] **Step 3: Release setelah approval user**

Jangan push/tag sebelum user menyetujui hasil review. Setelah disetujui: merge ke main, push, verifikasi CI, lalu push tag `v*` dan cek aset Release `oktz-linux-x64`/`oktz-linux-x64-static` sesuai `AGENTS.md`.

- [ ] **Step 4: Lapor**

Sebutkan hasil test, temuan reviewer, status branch/worktree, dan catatan rilis (belum push/tag sebelum review user).
