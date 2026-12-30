# Reaksi Status Terpusat — Design

## Intent

Semua reaksi status command dikelola pipeline pusat. Plugin tidak lagi menentukan
emoji proses/selesai/limit satu per satu; satu sumber konfigurasi mengatur tiga
emoji utama.

## Goal

- Command yang benar-benar mulai diproses: reaksi `🕛`.
- Command selesai: reaksi akhir `✅️` (U+2705 U+FE0F).
- Command ditolak karena limit (cooldown atau energi habis): reaksi `⏱️`.
- Reaksi milik plugin pada jalur command diabaikan; isi balasan tetap dikirim.
- Perubahan emoji cukup di satu modul pipeline.

## Non-Goals

- Tidak menghapus method `Reply::with_reaction` / `Reply::Reaction` dari API plugin.
  Plugin masih boleh membentuk payload lama, tetapi pipeline command tidak
  mengirim reaksinya.
- Tidak mengubah reaksi pada jalur non-command (jawaban game, gate grup pasif).
- Tidak menambah command owner untuk konfigurasi reaksi.

## Constraints

- Jalur pengiriman reaksi tetap menghormati `BanState` (`may_send`).
- Kegagalan reaksi best-effort: log, jangan gagalkan command.
- Tidak memakai revoke kosong (`""`); reaksi berikutnya menimpa reaksi sebelumnya.
- Tanpa dependency baru.

## Approach

Modul baru `lib/oktz-wa/pipeline/reaction.rs` memegang konstanta emoji dan helper
`Pipeline::kirim_reaksi_status`. `process.rs` memanggil helper pada tiga titik:
gate limit (cooldown/energi), sebelum route handler (`🕛`), dan setelah handler
selesai (`✅️`) termasuk jalur error setelah mulai. Sebelum `deliver_reply` pada
jalur command, `buang_reaksi` membuang `Reply::Reaction` secara rekursif dari
`Reply` (termasuk `Sequence` dan `Mutate`) sambil mempertahankan isi balasan.

## Review Focus

- Reaksi plugin `Reply::Reaction` tidak boleh muncul pada command, tetapi teks/media
  di dalamnya tetap terkirim.
- Cooldown dan energi habis harus mengirim `⏱️` tanpa mengeksekusi plugin dan tanpa
  reaksi `🕛`.
- Command dengan balasan kosong / hanya reaksi plugin tetap berakhir `✅️`.
- Reaksi non-command tetap seperti semula.
- `BanState` aktif menahan reaksi status tanpa menggagalkan alur command.
