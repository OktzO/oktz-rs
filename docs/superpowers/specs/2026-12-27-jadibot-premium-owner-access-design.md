> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# Akses Owner Terbatas Jadibot Premium — Design

Tanggal: 2026-12-27
Status: disetujui user (pendekatan); menunggu review plan

## Intent

Pemilik jadibot (user premium yang membuat sesi jadibot) mendapat kontrol owner
terbatas hanya untuk botnya sendiri: `.onlypc`, `.onlygc`, `.self`, `.public`,
`.selfthisgc`, `.publicthisgc`, dan tampilan `.owner` milik jadibot. Bot utama,
jadibot user lain, dan semua plugin owner lain tidak boleh terpengaruh.

## Keputusan user

- `.private` yang dimaksud adalah `.self`; tidak menambah alias/command baru.
- `.owner` di sesi jadibot: tampilan awal memakai owner premium; stack contact
  card berisi kontak pertama `<Nama> (Premium💎)` nomor premium dan kontak kedua
  `<nama> (Owner👑)` owner asli bot.
- Akses premium hanya untuk command yang disebut di atas; bukan owner penuh.

## Goals

- `.onlypc` / `.onlygc` dari jadibot membaca/menulis flag milik nomor bot itu
  saja; bot utama dan jadibot lain tidak ikut berubah.
- `.self` / `.public` dan `.selfthisgc` / `.publicthisgc` tetap per-bot dan
  teruji untuk controller jadibot.
- `.owner` di jadibot: teks awal owner premium, lalu satu stacked `Contacts`
  berisi vcard premium pertama dan owner asli berikutnya.
- Normal user dan pemilik jadibot yang bukan controller tetap ditolak.

## Non-goals

- Alias/command `.private` baru.
- Perubahan izin global `permission.rs` untuk `is_bot_controller`.
- Isolasi setting global lain (`onlyThisGroup`, `onlyAdmin`, `selfAdmin`,
  `publicAdmin`, `botAfk`) yang tidak diminta.
- Perubahan perilaku `.owner` atau setting tombol pada bot utama.

## Constraints

- Tanpa dependency baru.
- Setting relasional hanya memuat scalar `settings_typed`, `botModes`, dan
  `bot_mode_groups`; map objek generik di `settings` tidak dibaca balik oleh
  `settings_snapshot`. Karena itu flag per-bot `.onlypc/.onlygc` disimpan sebagai
  scalar key `botOnlyPc:<bot_key>` / `botOnlyGc:<bot_key>`.
- Identitas controller jadibot memakai `jadibot_owner_ctx` dan
  `is_bot_controller_ctx` yang sudah ada di `lib/oktz-wa/pipeline/process.rs`.
- Ikuti `AGENTS.md`: `cargo fmt`, `cargo check`, `cargo clippy`, commit identitas
  `OktzO <oktznih@outlook.com>`, push + tag release setelah implementasi.

## Pendekatan

1. **Scalar key per-bot + gate handler (dipilih).** `onlypc`/`onlygc` diturunkan
   jadi plugin handler-gated seperti `.self`/`.public`; key dibaca lewat helper
   `only_pc_for`/`only_gc_for` di `store.rs`. Perubahan kecil, persisten di
   SQLite tanpa migrasi skema.
2. **Map objek `botOnlyPc`/`botOnlyGc` atau tabel baru.** Ditolak: butuh
   special-case `settings_snapshot`, migrasi, dan mutation typed baru untuk dua
   boolean.
3. **Longgarkan `permission.rs` agar controller lolos `is_owner`.** Ditolak:
   membuka seluruh plugin kategori owner (`addprem`, `eval`, `restart`,
   `stopalljadibot`, dll) ke user premium.

## Desain

### Flag only pc/gc per bot

- `lib/oktz-wa/pipeline/store.rs`:
  - `only_pc_key(bot_id) -> "botOnlyPc:<kunci_bot>"`,
    `only_gc_key(bot_id) -> "botOnlyGc:<kunci_bot>"`.
  - `only_pc_for(settings, bot_id, is_jadibot)` dan `only_gc_for(...)` membaca
    `onlyPc`/`onlyGc` untuk bot utama dan scalar key per-bot untuk jadibot
    (default `false`, tidak mewarisi global).
  - `mode_settings_for_bot` mengisi `m.only_pc` dan `m.only_gc` lewat helper itu.
- `plugin/src/owner/onlypc.rs` dan `onlygc.rs`:
  - status membaca helper yang sama;
  - `on`/`off` menulis key global untuk bot utama atau key per-bot untuk jadibot;
  - `on` hanya mematikan pasangannya pada bot yang sama;
  - meta `is_owner = false`, handler menolak bila bukan
    `ctx.is_owner` atau controller jadibot (`is_jadibot_ctx &&
    is_bot_controller_ctx`). Plugin owner lain tetap tertutup lewat
    `permission.rs`.

### `.owner` jadibot

- Deteksi jadibot: `is_jadibot_ctx(ctx)` dan `jadibot_owner_ctx(ctx)` menghasilkan
  nomor premium; hanya jalur jadibot yang berubah.
- Nama premium: `ownerNames[digit]` bila ada, fallback digit nomor premium.
- Nama owner asli: `owner_name(ctx, number)` yang sudah ada (`ownerNames` →
  `config.owner.name` → `Owner`).
- Urutan: satu `Reply::Text` (template `plugins.owner.msg_2` dengan nama premium)
  lalu satu `Reply::Contacts` berisi vcard:
  1. `FN:<premium> (Premium💎)`, `waid` nomor premium;
  2. owner asli pertama `FN:<nama> (Owner👑)`, lalu owner asli tambahan dengan
     badge sama; nomor yang sama dengan premium dibuang.
- `ownerType` 1/2 bot utama tidak berubah; jadibot selalu memakai stack di atas.

### `.self` / `.public` / `.selfthisgc` / `.publicthisgc`

Sudah per-bot (`botModes`, `botSelfGroups`, `botPublicGroups`) dan sudah
controller-gated. Cukup tambah test isolasi/otorisasi yang belum ada dan
pastikan tidak regresi.

## Yang diserahkan ke implementer

Detail langkah, signature, dan test ada di plan
`docs/superpowers/plans/2026-12-27-jadibot-premium-owner-access.md`.
