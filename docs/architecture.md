# Arsitektur oktz-rs

Dokumen ini adalah rujukan arsitektur Rust saat ini. Perilaku bot ditentukan oleh
kode Rust di repositori ini; jangan menyalin perilaku, quirk, komentar, atau
pola lama dari implementasi JavaScript atau repositori referensi lain.

## Prinsip

- Rust adalah sumber kebenaran untuk perilaku, error, tipe data, dan alur runtime.
- Kompatibilitas protokol WhatsApp, format data tersimpan yang sudah ada, dan
  format kredensial lama hanya dipertahankan sebagai batas antarmuka eksplisit
  (wire protobuf, pembacaan data lama), bukan sebagai alasan meniru semantik JS.
- Gunakan tipe Rust yang jelas dan `Result`/`?`; jangan menambah helper coercition
  gaya dinamis bila tipe eksplisit bisa menyelesaikan masalah.
- Hindari komentar yang menjelaskan perilaku lama. Komentar hanya untuk invariant,
  alasan non-obvious, atau batas kompatibilitas yang harus dipertahankan.

## Peta Crate

| Lokasi | Tanggung jawab |
| --- | --- |
| `src/main.rs` | Binary `oktz`: subcommand `boot`, `run`, `pair*`, `migrate-db`, `verify-db`, `plugins`, `smoke`, `send-*`; inisialisasi jemalloc, logging, tokio, dan registrasi plugin. |
| `lib/oktz-core` | `Config` (env + `config.json` + override JSON), error, logging, i18n katalog modular, util env. |
| `lib/oktz-store` | Helper JSON legacy, DB sesi SQLite (prune), klien remote `TursoStore` untuk mirror baris relasional + cleanup backup. |
| `lib/oktz-wa` | Transport WhatsApp (`wacore`/`whatsapp-rust`), kredensial, pairing, `boot`, pipeline pesan, media, reply variant, rich/card/table wire, observability. |
| `lib/oktz-router` | Serialisasi event, parser command, gate izin/cooldown/energi, proteksi grup. |
| `lib/oktz-plugin-api` | `Ctx`, `Reply`, registry `linkme`, macro `#[plugin]`, helper HTTP/ffmpeg/sticker/kartu/tabel. |
| `lib/oktz-plugin-macros` | Prosedural macro `#[plugin]`. |
| `lib/oktz-scraper` | Scraper native Rust. |
| `plugin/src` | Handler command per kategori; setiap file adalah modul mandiri yang diregistrasi compile-time. |
| `launcher.js` | Bootstrap panel Node.js tanpa dependency: unduh/update binary, pasang ffmpeg/yt-dlp, teruskan sinyal, lalu jalankan `oktz boot` atau argumen operator. Bukan runtime bot. |

## Modul Pipeline dan Proteksi Grup

- `lib/oktz-wa/pipeline.rs` adalah facade `oktz_wa::pipeline`; struct `Pipeline`
  dan re-export API publik tetap di sana.
- Submodul pipeline: `jid` (normalisasi JID), `store` (SQLite relasional read-through + cache bounded + mutasi typed),
  `github_monitor` (poller notifikasi GitHub per grup + saluran),
  `replay` (dedup 100ms + filter replay), `rate_limit` (throttle kirim per-chat
  dan global), `sender`/`media` (kirim dan upload media), `error`, `reply`
  (render `Reply` ke wire), `message` (ekstraksi body/quoted/mention),
  `roster`, `plugin_ctx`, `identity`, `delivery`, `process`, `events`, `exp`,
  `group_runtime` (gate grup, welcome/goodbye, anticulik, sewa, SPR marker).
- `lib/oktz-router/group.rs` adalah facade; submodulnya: `types`, `runner`,
  `helpers`, `antispr`, `links`, `text`, `status`, `media`, `moderation`,
  `scanners`, `detection`, `mini_regex`, `custom`. Urutan
  `default_gate_chain()` adalah kontrak perilaku.
- `lib/oktz-router/gates.rs` adalah facade; submodulnya: `rate_limit`,
  `auto_work`, `cooldown`, `energy`.

## Lifecycle dan Memori

- `Pipeline::shutdown` melepas subscription, lease, dan worker, menunggu task
  pesan anak selesai di-drop, lalu flush EXP tertunda dan
  membersihkan/menyusutkan seluruh cache per-koneksi: roster,
  media terakhir, LID cache, wrapped handler, dedup, jadwal kirim, session
  plugin, chat timer, spam/auto-work limiter, `GateState`, pending EXP/energi,
  `antispr_retracted`, serta `BanState` seen-cache. Data EXP/energi pending yang
  gagal di-flush dipertahankan, tidak dibuang.
- Task per-pesan di `Pipeline::run` dibungkus abort-on-drop; membatalkan atau
  menjatuhkan loop ikut membatalkan task anak sehingga tidak menahan
  `Arc<Pipeline>` setelah reconnect/shutdown. Antrean serial per `user_key`
  (saat ini key `(user_key, "")`): pesan user yang sama berurutan lintas chat,
  user berbeda diproses paralel.
- Task housekeeping periodik (60 dtk) menyapu roster kedaluwarsa tanpa menunggu
  insert baru dan menjalankan `PRAGMA shrink_memory` untuk `oktz.db`.
- Batas cache tetap: roster 64 grup, recent media 512 chat/30 item per chat,
  LID cache 8192, live-looking limiter 16k, custom regex cache 200. Warm-up
  LID-PN dibatasi kapasitas cache (4096 utama / 2048 jadibot); cache wacore lain
  juga dipangkas (device registry 1024/512, sender-key 128/64, session lock
  1024/512, chat lane 512/256, memo device 64/32 + 128/64, resend 256/128).

## Alur Boot

1. Panel menjalankan `node launcher.js`. Launcher menyiapkan binary dan aset.
2. Tanpa argumen, launcher menjalankan `oktz boot`.
3. `oktz_wa::boot::ensure_session` mengurus sesi sepenuhnya di Rust:
   - memilih path creds (`storage/session/creds.json`, fallback layout tetangga);
   - jika creds valid: bersihkan penanda logout dan lanjut;
   - jika creds rusak: karantina ke `<creds>.broken-<ms>`;
   - sesi WhatsApp tidak dipulihkan dari Turso; jika belum ada sesi lokal, jalankan
     pairing code/QR lewat `pairing_run` dan ekspor `creds.json` + marker `.ident`;
   - lanjut ke jalur `run` dengan `ConnectionParams` eksplisit (tanpa mutasi env
     setelah runtime tokio dimulai).
4. `prepare_store` memakai ulang DB lokal bila sidik marker cocok; jika tidak,
   DB dibangun ulang dari creds.

## Persistensi

- Sumber kebenaran DB bot adalah SQLite relasional `<database.path>/oktz.db`
  (skema di `lib/oktz-wa/pipeline/store/schema.rs`: versi `4`): user/RPG/
  inventory/access/afk/social/stats/quests/rpg_misc, group beserta koleksinya,
  settings scalar/koleksi, guild/clan, owner/premium/partner, sewa, jadibot,
  store, panel, sticker, notif, autoai, github monitor, dan `lid_cache`.
  Tidak ada kolom JSON untuk data bot; fallback kompatibilitas memakai
  `legacy_values` (termasuk field legacy user/group/settings dan sidecar
  `github-monitor`). Command legacy seperti `.savedb`/`.backupdb` masih
  menargetkan file JSON lama dan belum menjadi jalur backup relasional.
- Mode relasional tidak memuat snapshot penuh ke RAM. `StoreContext` membaca
  row user/grup/settings lewat PK/index SQLite dengan cache bounded (user 128,
  grup 32, settings 1). Snapshot user memproyeksikan tabel anak yang relevan
  (rpg/child RPG, inventory, access, afk, social, stats, quests, cooldowns)
  lalu menggabungkan field legacy yang belum ada di snapshot; snapshot grup
  juga menggabungkan field legacy object seperti `slowmode`. Settings membaca
  `settings_typed` + tabel koleksi + fallback legacy. Shutdown memanggil
  `clear_caches()` (`shrink_to_fit` + `PRAGMA shrink_memory`). PRAGMA koneksi:
  WAL, `synchronous=NORMAL`, `busy_timeout=5000`, `foreign_keys=ON`,
  `cache_size=-1024`, `temp_store=FILE`, `mmap_size=0`,
  `journal_size_limit=67108864`. Tidak ada `PRAGMA optimize` periodik untuk
  `oktz.db`; housekeeping pipeline menjalankan `PRAGMA shrink_memory` tiap 60
  detik, sedangkan maintenance berkala `bot.rs` menyentuh `SqliteStore` sesi WA.
- Index penting: PK user/group, alias `users.jid/lid/number/last_seen`,
  `sync_outbox(revision)`, `users(deleted, exp DESC)`,
  `users(deleted, energi DESC)`, FK `user_pet_storage(user_key)` dan
  `store_product_stock_items(product_id)`, serta tabel lokal turunan
  `leaderboard_koin(user_key, total)` (trigger SQLite menjaga `koin + bank`,
  index `total DESC`, tidak dimirror ke Turso). Leaderboard (`koin` =
  `koin + bank`, `exp`, `energi`) dihitung SQL top-N + SUM + rank tanpa memuat
  semua user.
- Batch mutasi plugin berjalan dalam satu transaksi `BEGIN IMMEDIATE`.
  Mutasi typed (`AdjustKoin`, `AdjustExp`, `AdjustEnergi`, `AdjustRpgStat`,
  `InventoryDelta`, dll) menulis row/kolom terdampak; plugin masih banyak
  memakai adapter legacy `SetUser`/`SetGroup`/`SetSetting` yang menulis ulang
  parent/koleksi terdampak dan hanya meng-enqueue parent row ke `sync_outbox`
  (child row hasil impor adapter memakai `origin='migrate'`). `save_sidecar_value`
  melakukan `flatten_replace` pada `legacy_values` di luar batch transaksi
  plugin. Setiap baris tabel sinkron memiliki `updated_at`, `revision`,
  `deleted`, `origin`; `sync_tombstones` saat ini hanya dicatat lokal belum
  dikonsumsi untuk ack/cleanup.
- Migrasi legacy (`oktz migrate-db` / boot pertama) membaca sumber lama secara
  read-only, menulis ke DB temp, memvalidasi skema/jumlah user-grup, lalu
  atomic rename dan cleanup allowlist. File sesi WA (`creds.json`,
  `database/wa/**`, `storage/session/**`) dan file tak dikenal tidak pernah
  dihapus. Marker `migration_cleanup` disimpan; retry cleanup lokal saat boot
  belum diimplementasikan.
- Turso menyinkronkan baris per tabel lewat `sync_outbox` dengan CAS
  revision/updated_at/origin dan tombstone `deleted=1`. Cleanup baris legacy
  `stores`/file JSON `database_files` lewat marker `migration_cleanup`;
  restore file JSON legacy ditolak. `database_files` mengunggah snapshot
  SQLite non-relasional (gzip dari `VACUUM INTO`); `oktz.db` relasional
  dikecualikan dari snapshot file karena disinkronkan per baris, dan restore
  file hanya mengisi path yang belum ada.
- Backup/reset: `.resetdb`/`.hapusdata` memakai `Mutation::SnapshotBackup`
  (`VACUUM INTO`, ekstensi `.sqlite3`), tetapi saat ini belum menghapus semua
  user/group/clan dan hanya mereset sebagian setting/sewa. `.backupdb`/
  `.autobackup` hanya informasional. Snapshot SQLite tidak sama dengan file
  JSON legacy.
- Sesi WhatsApp (`creds.json`, `database/wa/oktz-run.db`, jadibot) tidak
  dibackup ke Turso. Logout terpercaya mem-purge artefak lokal dan menghapus
  row `session_state` legacy tanpa membuat salinan `purged-<ts>` baru.

## Aturan Kontribusi

- Perubahan perilaku harus disertai test yang gagal sebelum implementasi dan lulus
  sesudahnya.
- Jangan menambah dokumen historis berisi instruksi paritas/porting perilaku lama;
  perbarui dokumen ini bila arsitektur berubah.
- Jangan menambah dependency baru tanpa alasan kuat; utamakan stdlib dan crate
  workspace yang sudah ada.
- Jalankan `cargo fmt`, `cargo clippy --release --all-targets`, dan `cargo check
  --workspace`. Test penuh dijalankan di CI; di mesin terbatas gunakan target test
  yang relevan dengan `CARGO_INCREMENTAL=0` dan `CARGO_PROFILE_DEV_DEBUG=0`.
