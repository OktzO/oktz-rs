# Ratelimit Hardening Design

## Intent

Memperbaiki sistem rate limit Rust agar sesuai `config.js`, tidak memblokir
pesan non-command, menegakkan antispam grup, dan menyambungkan saldo energi user
ke gate. Target produksi: panel 1 GB RAM / 1 vCPU.

## Goals

- Gate energi membaca `users[].energi`, termasuk hasil `.buyenergi` dan
  `.addenergi`.
- Limiter command hanya berjalan untuk command.
- `antispam` grup berfungsi untuk `warning`, `kick`, dan `delete`.
- `config.json` `energi`, `features.antiSpam`, dan `autoWork` sampai ke
  `Pipeline`.
- Race memoization auto-work, cooldown ganda, dan throttle kirim diperbaiki.
- Tidak ada dependency baru dan tidak ada task Tokio baru.

## Non-goals

- Pairing rate-limit cooldown persisten.
- Scheduler daily limit reset.
- Berbagi `GateState` antara bot utama dan jadibot.

## Constraints

- RAM tambahan normal < 2 MB.
- Tidak ada tulis `database.json` tambahan; delta energi ikut flush exp.
- Antispam grup cap 1.024 key, prune 10 menit.
- Auto-work map cap 256.
- Cooldown in-flight cap 1.024.
- Semua perilaku baru punya unit test.

## Approaches

1. **Store sebagai sumber energi + delta batch** (dipilih). Gate membaca saldo
   store, potongan ditunda di map kecil dan ditulis bersama flush exp.
2. Store dibaca/tulis per command. Ditolak karena menulis seluruh dokumen JSON
   di hot path.
3. Saldo gate tetap in-memory. Ditolak karena `.buyenergi`/`.addenergi`
   tidak berpengaruh.

## Design

- `Config` mendapat `features.anti_spam` dan `auto_work` (enabled, points,
  durationSec, energi). `PipelineWiring` membawa `LimitSettings` ke `Pipeline`.
- `Pipeline` menyimpan `energi_pending: HashMap<String, EnergyPending>`.
  `charge_energi` memakai store + delta; flush menulis delta ke store.
- Gate spam dipindah setelah jalur non-command dan hanya untuk command.
- `GateState` menyimpan `spam: HashMap<String, SpamEntry>` untuk antispam grup.
  Pipeline menjalankan aksi spam sebelum chain slowmode, dengan skip yang sama
  seperti gate mute/mutegc.
- `AutoWorkSlot` menjadi map `(chat, message_id) -> AutoWorkDecision`.
- Cooldown memakai `CommandPermit` RAII untuk mencegah dua chat menjalankan
  command yang sama bersamaan.
- Throttle kirim memakai reservasi `next_allowed` sebelum sleep.
- `RateLimiter` prune maksimal sekali per detik, bukan setiap `consume`.
