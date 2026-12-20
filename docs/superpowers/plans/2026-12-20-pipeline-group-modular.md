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
- `sender.chat_timers`, session plugin, dedup, dan throttle map harus bersih + shrink setelah `Pipeline::shutdown`.
- Urutan dan keputusan gate grup harus identik dengan baseline; semua test `group::tests` lulus.
- API lama tetap compile di `src/`, integration tests, `lib/oktz-wa/*`, `lib/oktz-router/*`.
- Hot path tidak boleh menambah clone/alokasi signifikan; pemisahan modul tidak mengubah `Arc`/lock behavior.

---

### Task 1: Baseline dan dokumen

**Files:**
- Create: `docs/superpowers/specs/2026-12-20-pipeline-group-modular-design.md`
- Create: `docs/superpowers/plans/2026-12-20-pipeline-group-modular.md`

**Interfaces:**
- Consumes: repo pada commit `aee5468`.
- Produces: spesifikasi dan rencana yang menjadi acuan reviewer.

- [ ] **Step 1: Catat baseline build/test fokus**

Run: `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo check -p oktz-wa -p oktz-router`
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
- Produces: `RosterSource`, `NoRoster`, `roster_from`, `roster_identitas`, `PluginCtxSource`, `WrappedHandlers`, `Identity`; test internal tetap bisa membuat `RosterCache { map, ttl }` dan `PluginCtxSource { .. }` lewat visibilitas `pub(super)`.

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
- Produces: `SendThrottle` dengan `wait(&self, chat: &str)`, `clear(&self)`, dan helper jeda; `Pipeline::shutdown`, `run`, `attach`, `process`, delivery, exp, group update tersebar di modul masing-masing; `pipeline::tests` memuat test lama.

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

`types.rs` berisi seluruh struct/enum data dan `Decision` impl. `runner.rs` berisi `GateFn`, `Gate`, `GroupGuard`, `default_gate_chain`, `SlowVerdict`/slowmode eval.

- [ ] **Step 2: Pindahkan gate per kategori**

`antispr.rs`: watermark + gate. `links.rs`: tiga gate link. `text.rs`: judol, phising, custom. `status.rs`: antitagsw, antiswgc, hidetag. `media.rs`: antidocument/media/sticker. `moderation.rs`: antibot/analyze, mute/mutedmember/mutegc/slowmode. `helpers.rs`: self-skip, pesan, admin matching, mode normalization.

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

### Task 7: Split router rate limit/gates dan hardening lifecycle

**Files:**
- Create: `lib/oktz-router/gates/rate_limit.rs`
- Create: `lib/oktz-router/gates/auto_work.rs`
- Create: `lib/oktz-router/gates/cooldown.rs`
- Create: `lib/oktz-router/gates/energy.rs`
- Modify: `lib/oktz-router/gates.rs`
- Modify: `lib/oktz-wa/pipeline.rs`
- Modify: `lib/oktz-wa/pipeline/events.rs`
- Modify: `lib/oktz-wa/pipeline/replay.rs`
- Modify: `lib/oktz-wa/pipeline/rate_limit.rs`
- Modify: `lib/oktz-wa/pipeline/tests.rs`
- Modify: `docs/architecture.md`

**Interfaces:**
- Consumes: `RateLimiter`, `is_spamming`, `is_spam_exempt`, `AutoWorkSettings`, `AutoWorkGuard`, cooldown traits, `EnergiSettings`.
- Produces: `RateLimiter::clear(&mut self)`; facade `gates.rs` tetap mengekspor semua nama; task ingest abort-on-drop; shutdown membersihkan cache/session/timers; docs arsitektur memuat peta modul baru.

- [ ] **Step 1: Split `gates.rs` per kategori**

`rate_limit.rs`: `Entry`, `ConsumeOk`, `ConsumeErr`, `RateLimiter` + `clear`, `is_spamming`, `is_spam_exempt`. `auto_work.rs`: settings/decision/guard. `cooldown.rs`: traits/check/set/in-memory. `energy.rs`: txn/settings/charge/render helper. `gates.rs` jadi facade re-export.

- [ ] **Step 2: Tambah pembersihan lifecycle**

`Dedup::clear`, `SendThrottle::clear`, `RateLimiter::clear`. `Pipeline::shutdown` mengosongkan + shrink `chat_timers`, session plugin, spam, auto-work limiter/decisions, antispr retracted, dedup, throttle, wrapped handlers, roster/media/lid. `Pipeline::run` memakai wrapper abort-on-drop untuk task per-chat dan handle `prev`, sehingga drop/abort `run` membatalkan semua task anak.

- [ ] **Step 3: Tambah test lifecycle**

Test baru: shutdown mengosongkan `chat_timers` dan session plugin; `Dedup::clear`/`SendThrottle::clear`/`RateLimiter::clear` mengosongkan state; abort-on-drop membatalkan task pending; test lama shutdown tetap lulus. Jangan mengubah assertion perilaku lain.

- [ ] **Step 4: Verifikasi penuh fokus**

Run:
```bash
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo check --workspace
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-router --lib group::tests
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-router --lib gates::tests
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-wa --lib pipeline::tests
cargo clippy -p oktz-wa -p oktz-router --all-targets
```
Expected: semuanya PASS.

- [ ] **Step 5: Update docs dan commit**

Perbarui `docs/architecture.md` dengan modul pipeline/group/rate limit dan lifecycle shutdown. Commit:

```bash
git add lib/oktz-router/gates.rs lib/oktz-router/gates lib/oktz-wa/pipeline.rs lib/oktz-wa/pipeline docs/architecture.md
git commit -m "refactor: split router gates and harden pipeline lifecycle"
```

### Task 8: Reviewer subagent dan verifikasi docs

**Files:**
- Modify: hanya jika reviewer menemukan bug/docs mismatch.

**Interfaces:**
- Consumes: seluruh branch `refactor/pipeline-group-modular`.
- Produces: laporan review independen + perbaikan bila perlu.

- [ ] **Step 1: Dispatch subagent reviewer**

Minta reviewer membaca `docs/architecture.md`, spec, plan, dan diff branch; jalankan minimal check/test fokus; cek: struktur sesuai docs, perilaku gate/urutan sama, tidak ada API break, tidak ada task/cache leak, tidak ada regresi performa hot path, dan test lifecycle benar-benar menguji pembersihan.

- [ ] **Step 2: Tindak lanjuti temuan**

Perbaiki temuan valid, ulangi verifikasi Task 7 Step 4, commit perbaikan.

- [ ] **Step 3: Lapor**

Sebutkan hasil test, temuan reviewer, status branch/worktree, dan catatan rilis (belum push/tag sebelum review user).
