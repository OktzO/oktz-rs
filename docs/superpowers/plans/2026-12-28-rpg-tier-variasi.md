# RPG Tier Variasi Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use subagent_driven_development or executing_plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Adventure/fishing/ngojek/freelance jadi bervariasi dengan tier hasil berbobot dan peluang koin besar, termasuk fix bug paus 51% di fishing.

**Architecture:** Tabel konstanta berbobot di tiap plugin, reuse helper existing (`heal::roll_percent/roll_incl/math_random/apply_exp`, `common::roll/random_index`). Item fishing baru didaftarkan ke inventory/shop/sellall. Teks baru di locales id+en.

**Tech Stack:** Rust, oktz-plugins, serde_json, rand (existing).

**Spec:** `docs/superpowers/specs/2026-12-28-rpg-tier-variasi-design.md`

## Global Constraints

- Basis `main` v0.4.128; kerja di branch `feat/rpg-tier-variasi`.
- Stamina/cooldown/energi tiap plugin tidak berubah.
- Harga jual item lama tidak berubah; skema DB tidak berubah.
- Setiap tabel bobot harus teruji jumlahnya (fishing 1000, tier persen 100).

## Review Focus

- Roll di batas tier (0, 99, batas tiap tier) tidak jatuh ke tier salah.
- Qty fishing: biasa 3–5, langka tepat 1; stok lama bertambah, bukan tertimpa.
- Item fishing baru muncul di inventory dan bisa dijual (shop+sellall).
- Ngojek cancel tidak membayar tarif penuh; surge menggandakan tarif tampil.
- Mati di adventure tetap memotong EXP 50% dan tidak menulis koin.

---

### Task 1: Fishing varian + item baru

**Files:** Modify `plugin/src/rpg/fishing.rs`, `inventory.rs`, `shop.rs`,
`sellall.rs`, `locales/{id,en}/plugins/rpg.json` (kunci bonus).

- [ ] Test gagal dulu: bobot total 1000, 18 varian, qty per rarity,
  paus+paus biru masing-masing bobot 1, bonus koin muncul.
- [ ] Implementasi DROPS berbobot + qty + bonus; daftarkan 12 item baru.
- [ ] `cargo test -p oktz-plugins fishing inventory shop sellall` hijau.

### Task 2: Ngojek provider/kelas + event

**Files:** Modify `plugin/src/rpg/ngojek.rs`, locales id+en.

- [ ] Test gagal dulu: 16 order, luxury tarif tertinggi, cancel/surge/tips sultan muncul, total = tarif+tips.
- [ ] Implementasi ORDERS berbobot + cancel 5% + surge 8% + tips bertingkat.
- [ ] `cargo test -p oktz-plugins ngojek` hijau.

### Task 3: Adventure tier

**Files:** Modify `plugin/src/rpg/adventure.rs`, locales id+en.

- [ ] Test gagal dulu: 12 lokasi, tier jackpot/besar/biasa/temuan/kalah semua muncul dengan batas reward benar.
- [ ] Implementasi tier + item temuan ke inventory.
- [ ] `cargo test -p oktz-plugins adventure` hijau.

### Task 4: Freelance project + tier

**Files:** Modify `plugin/src/rpg/freelance.rs`, locales id+en.

- [ ] Test gagal dulu: 6 tier muncul, batas bayaran benar, nama project tampil.
- [ ] Implementasi PROJECTS + tier.
- [ ] `cargo test -p oktz-plugins freelance` hijau.

### Task 5: Verifikasi penuh + review

- [ ] `cargo fmt --check`, `cargo clippy -p oktz-plugins --all-targets`,
  `cargo test -p oktz-plugins` (lalu workspace bila waktu cukup).
- [ ] Reviewer subagent independen cari logic hole; perbaiki temuan.
