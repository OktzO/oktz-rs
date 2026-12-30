# Reaksi Status Terpusat Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Memusatkan reaksi status command di pipeline: `🕛` saat proses, `✅️` saat selesai, `⏱️` saat limit.

**Architecture:** Modul `lib/oktz-wa/pipeline/reaction.rs` menjadi satu-satunya sumber emoji dan helper pengiriman best-effort yang menghormati `BanState`. `process.rs` memanggil helper pada lifecycle command dan membuang reaksi plugin dari `Reply` sebelum pengiriman; payload plugin tetap kompatibel.

**Tech Stack:** Rust 2024, `oktz-wa`, tokio tests.

**Spec:** `docs/superpowers/specs/2026-12-30-reaction-status-terpusat-design.md`

## Global Constraints

- Emoji persis: proses `🕛`, selesai `✅️` (U+2705 U+FE0F), limit `⏱️`.
- Semua emoji status didefinisikan di satu modul `pipeline/reaction.rs`.
- Reaksi best-effort; cek `self.ban.may_send(chat, Instant::now())` sebelum kirim.
- Tanpa revoke kosong; tanpa dependency baru.
- Jangan mengubah perilaku reaksi jalur non-command.
- Jalankan `cargo fmt` dan `cargo check -p oktz-wa` sebelum commit.

## Review Focus

- `Reply::Reaction` dari plugin pada command dibuang rekursif, isi tetap terkirim.
- Cooldown/energi habis mengirim `⏱️`, tidak mengeksekusi plugin, tidak mengirim `🕛`.
- Command dengan balasan kosong atau hanya reaksi tetap berakhir `✅️`.
- Reaksi non-command tetap dikirim.
- `BanState` aktif menahan reaksi status tanpa menggagalkan command.

---

### Task 1: Implementasi lifecycle reaksi terpusat

**Files:**
- Create: `lib/oktz-wa/pipeline/reaction.rs`
- Modify: `lib/oktz-wa/pipeline.rs`
- Modify: `lib/oktz-wa/pipeline/process.rs`
- Test: `lib/oktz-wa/pipeline/tests.rs`

**Interfaces:**
- Consumes: `Pipeline`, `MessageSender::react`, `BanState::may_send`, `Reply`.
- Produces:
  - `pub(super) const REAKSI_PROSES: &str = "🕛";`
  - `pub(super) const REAKSI_SELESAI: &str = "✅️";`
  - `pub(super) const REAKSI_LIMIT: &str = "⏱️";`
  - `impl Pipeline { pub(super) async fn kirim_reaksi_status(&self, chat: &str, key: &wa::MessageKey, emoji: &str) }`
  - `pub(super) fn buang_reaksi(reply: Reply) -> Reply`

- [ ] **Step 1: Tulis test pipeline yang gagal**

Tambahkan test di `lib/oktz-wa/pipeline/tests.rs`:
- command sukses dengan balasan polos menghasilkan reaksi berurutan `["🕛", "✅️"]`;
- command dengan `Reply::text("isi").with_reaction("❌")` dan `Reply::sequence([Reply::reaction("🔥"), Reply::text("isi")])` hanya mengirim `["🕛", "✅️"]` dan teks `isi`;
- command yang hanya `Reply::reaction("🔥")` tetap mengirim `["🕛", "✅️"]`;
- cooldown kedua mengirim `["🕛", "✅️", "⏱️"]` dan plugin hanya dipanggil sekali;
- energi habis mengirim `["⏱️"]`, teks penolakan ada, plugin tidak dipanggil;
- balasan non-command/answer tetap mempertahankan reaksi plugin.

- [ ] **Step 2: Jalankan test untuk memastikan gagal**

Run: `cargo test -p oktz-wa --lib reaksi_`
Expected: FAIL karena helper/reaksi terpusat belum ada atau asersi reaksi lama gagal.

- [ ] **Step 3: Implementasikan modul reaksi dan wiring**

Buat `reaction.rs` dengan tiga konstanta dan helper `kirim_reaksi_status`
(memakai `ban.may_send`, `tracing::warn!`, `sender.react`). Tambahkan
`buang_reaksi` rekursif untuk `Reaction`, `Mutate`, dan `Sequence` dengan
mempertahankan isi; `Reply::sequence` meratakan hasil kosong.

Daftarkan `mod reaction; use self::reaction::*;` di `pipeline.rs`. Di
`process.rs`:
- mulai `🕛` setelah gate cooldown/energi lolos dan target dispatch ada;
- kirim `⏱️` pada cabang cooldown dan energi habis;
- sebelum `deliver_reply` jalur command, buang reaksi plugin dengan `buang_reaksi`;
- kirim `✅️` setelah handler/delivery selesai, termasuk jalur `StoreWriteFailed`/error setelah `🕛`, serta balasan kosong; jangan kirim untuk jalur non-command.

- [ ] **Step 4: Perbarui test lama dan jalankan test fokus**

Perbarui asersi test lama yang mengharapkan reaksi plugin di jalur command
(`sequence_sends_reaction_media_then_reaction_in_order`,
`nested_sequence_reactions_are_rendered_not_unsupported`,
`plain_text_sends...`, dll.) agar mengharapkan urutan terpusat.

Run: `cargo test -p oktz-wa --lib pipeline::tests`
Expected: PASS.

- [ ] **Step 5: Format, cek, dan commit**

Run:
```bash
cargo fmt
cargo check -p oktz-wa
git add docs/superpowers/specs/2026-12-30-reaction-status-terpusat-design.md docs/superpowers/plans/2026-12-30-reaction-status-terpusat.md lib/oktz-wa/pipeline.rs lib/oktz-wa/pipeline/reaction.rs lib/oktz-wa/pipeline/process.rs lib/oktz-wa/pipeline/tests.rs
git commit -m "feat(pipeline): pusatkan reaksi status command"
```

### Task 2: Review independen dan verifikasi regresi

- [ ] **Step 1: Dispatch reviewer terpisah**

Reviewer memeriksa diff Task 1 terhadap spec, jalur error/limit, `BanState`,
dan memastikan tidak ada modifikasi plugin yang diperlukan.

- [ ] **Step 2: Perbaiki temuan dan jalankan verifikasi**

Jika ada temuan, perbaiki lalu jalankan `cargo check -p oktz-wa` dan
`cargo test -p oktz-wa --lib pipeline::tests`.
