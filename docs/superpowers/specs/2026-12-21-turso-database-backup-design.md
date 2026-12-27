> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# Turso database-only backup (JSON + tabel) — Design

Tanggal: 2026-12-21
Status: disetujui (implementasi selesai, validasi lokal)

## Intent

Perbaiki sistem backup Turso: backup hanya database (bukan sesi WhatsApp),
retry saat error, flush final saat shutdown/stop, semua database JSON maupun
tabel non-sesi ikut dibackup, tanpa file/isi duplikat. Validasi koneksi,
backup, restore, dan shutdown end-to-end.

## Keputusan user

- Memilih opsi B: backup semua database di folder `database/`, baik JSON
  maupun SQLite (tabel), bukan hanya `stores`.
- Format penyimpanan di Turso bebas (tabel/JSON sama-sama boleh).
- `session_state` (creds + SQLite sesi WA) tidak lagi di-backup/direstore.

## Definisi istilah

**Database (dibackup):**
- Top-level key `database/main/settings.json` (`users`, `groups`, `settings`,
  dst) → tabel `stores` (sudah ada, dipertahankan untuk kompatibilitas).
- File JSON lain di bawah `database/` (rekursif): `prefix.json`, `premium.json`,
  `partner.json`, `cpanel/*.json`, `ai_chat/*.json`, `lid-cache.json`, dll.
- File SQLite non-sesi di bawah `database/` (`*.db`, `*.sqlite`, `*.sqlite3`)
  → snapshot konsisten `VACUUM INTO`, gzip+base64.

**Sesi (TIDAK dibackup):**
- `storage/session/**`, `storage/jadibot/**`, `creds.json` di mana pun.
- `database/wa/oktz-run.db*`, `oktz-pair.db*`, `database/wa/jadibot/**`,
  file `*.ident`, `*.loggedout`.
- Tabel Turso `session_state` tidak ditulis/direstore lagi.
- File non-database: `*.tmp`, `*.cadangan-*`, `*.broken-*`, `database/backups/**`,
  `database/cache/**`, sidecar `-wal`/`-shm`/`-journal`.

## Pendekatan

1. **Hybrid `stores` + `database_files` (dipilih).**
   `settings.json` tetap di `stores` (tanpa duplikat file); JSON lain dan
   SQLite non-sesi di tabel baru `database_files(path PK, kind, data, sha256,
   updated_at)`. Kompatibel dengan restore `stores` yang ada, diff kecil.
2. **Satu tabel generik untuk semua file termasuk `settings.json`.**
   Lebih seragam, tapi memutus kompatibilitas `stores`/restore lama dan
   menduplikasi data sampai migrasi selesai.
3. **Arsip tunggal (tar/zip) seluruh `database/`.**
   Satu upload per siklus, tapi tidak ada retry per item/dedupe dan seluruh
   arsip diunggah ulang walau satu file berubah. Ditolak.

## Desain

### Skema & dedupe
- `stores`: tambah kolom `sha256` (idempoten, `ALTER TABLE` best-effort).
  `put_store` hanya UPDATE kalau data berubah; hash sama = no-op. Key tidak
  dihapus otomatis.
- `database_files`: `path` relatif dari root `database/` (mis. `main/prefix.json`),
  `kind` = `json` | `sqlite`, `data` = teks JSON atau base64(gzip(snapshot
  SQLite)), `sha256` = hash isi. Upsert by `path` hanya jika hash beda.
- Tidak ada row/backup ganda; tidak ada salinan file lokal baru.

### Backup runtime
- Satu worker async di `PipelineWiring` menggantikan dua task boot+flush:
  connect + `ensure_tables` dengan retry/backoff eksponensial (beberapa
  percobaan per siklus, dibatasi), boot sync sekali (seed/restore `stores` +
  restore file `database_files` yang belum ada lokal; lokal selalu menang),
  lalu tiap interval: flush `stores` jika dirty dan scan/upload `database_files`
  yang berubah. Gagal = data tetap ditandai pending, dicoba lagi siklus
  berikutnya.
- Retry per operasi bersifat idempoten (UPSERT by PK), tidak retry error
  validasi konfigurasi.
- Restore file hanya untuk path yang belum ada lokal, tulis atomik, dan
  memvalidasi path relatif (tolak `..`/absolut) agar aman dari data remote
  jahat.

### Shutdown/stop
- Saat SIGINT/SIGTERM atau bot berhenti: hentikan koneksi/pipeline dulu agar
  tulisan database selesai, lalu `OpsPenutup::hentikan` menjalankan flush final
  penuh (stores + semua file berubah) dengan retry dan batas waktu, baru
  membersihkan state Turso. Tidak menggantung panel jika Turso mati.

### Sesi & legacy
- Hapus pemanggilan snapshot sesi di boot/flush dan restore sesi dari Turso di
  `oktz boot`.
- Purge logout menghapus row `session_state` legacy langsung tanpa membuat
  salinan `purged-<ts>` baru. Helper/table lama dipertahankan hanya untuk
  cleanup legacy (`.clearsessiondb`, jadibot).

### Validasi
- Unit test: skema, conditional upsert/hash skip, scan/filter file, snapshot
  SQLite, restore file missing + path traversal, retry/pending, flush final on
  hentikan, tidak ada penulisan `session_state` saat flush.
- Live check opsional via env `TURSO_URL`/`TURSO_AUTH_TOKEN` (key unik, cleanup
  setelah tes): connect, ensure tabel, put/load/hash-skip, `database_files`
  roundtrip, delete test rows. Tanpa menyentuh data lama.
- `cargo fmt`, `cargo clippy --release --all-targets`, `cargo check`, test
  terfokus; update README/docs.
