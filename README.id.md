<div align="center">

# oktz-rs

**Bot WhatsApp berbasis Rust — implementasi ulang dari bot ourin-md versi lama, dengan sistem plugin, dukungan multi-bahasa, dan persistensi sesi.**

[![CI](https://img.shields.io/github/actions/workflow/status/OktzO/oktz-rs/ci.yml?branch=main&style=flat-square&label=CI&logo=github)](https://github.com/OktzO/oktz-rs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/OktzO/oktz-rs?style=flat-square&color=14b8a6&label=release)](https://github.com/OktzO/oktz-rs/releases/latest)
[![Lisensi](https://img.shields.io/badge/lisensi-ISC-0f766e?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.95%2B-CE422B?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![Node](https://img.shields.io/badge/node-18%2B-339933?style=flat-square&logo=nodedotjs&logoColor=white)](package.json)
[![Platform](https://img.shields.io/badge/platform-linux%20x86__64-334155?style=flat-square&logo=linux&logoColor=white)](.github/workflows/release.yml)
[![Plugin](https://img.shields.io/badge/plugin-500%2B-8b5cf6?style=flat-square)](plugin/src)
[![Bahasa](https://img.shields.io/badge/bahasa-id%20%7C%20en-f59e0b?style=flat-square)](locales)
[![WhatsApp](https://img.shields.io/badge/WhatsApp-multi--device-25D366?style=flat-square&logo=whatsapp&logoColor=white)](lib/oktz-wa)

[English](README.md) · **Bahasa Indonesia**

</div>

---

## Kenapa repo ini

`oktz-rs` adalah port Rust dari bot JavaScript lama. Perilaku Rust adalah acuan;
bot JS lama bukan lagi target kompatibilitas. Semua berjalan sebagai plugin:
command didaftarkan saat compile, dirutekan per kategori, lalu dieksekusi dengan
izin, cooldown, dan biaya energi per plugin.

Repo ini **tidak menyimpan binary**. Saat pertama dijalankan, `launcher.js`
mengunduh binary Linux x64 terbaru dari GitHub Release ke `bin/oktz`, jadi clone
tetap kecil dan panel tidak butuh toolchain Rust.

## Daftar isi

- [Mulai cepat](#mulai-cepat)
- [Panel Pterodactyl (egg Node.js)](#panel-pterodactyl-egg-nodejs)
- [Cara kerja](#cara-kerja)
- [Struktur proyek](#struktur-proyek)
- [Test](#test)
- [Menambah plugin](#menambah-plugin)
- [Konfigurasi](#konfigurasi)
- [Internasionalisasi](#internasionalisasi)
- [Build dari source](#build-dari-source)
- [Maintenance dan rilis](#maintenance-dan-rilis)
- [Batas yang diketahui](#batas-yang-diketahui)
- [Dokumentasi](#dokumentasi)

## Mulai cepat

Kebutuhan: Linux x86_64, Node.js 18+, dan akun WhatsApp untuk pairing.

```bash
git clone https://github.com/OktzO/oktz-rs
cd oktz-rs
cp .env.example .env      # isi minimal OWNER_NUMBERS / PAIRING_NUMBER
node launcher.js          # creds -> Turso -> pairing, lalu run
```

Mode launcher:

```bash
node launcher.js                   # alur bawaan (lihat di bawah)
node launcher.js pair-code 628xxx  # paksa pairing code untuk nomor
node launcher.js pair-qr           # paksa pairing QR
node launcher.js verify-db <path>  # cek database sesi
```

Alur bawaan:

1. `storage/session/creds.json` ada dan sudah paired → `run`.
2. Belum ada sesi lokal dan Turso aktif (`TURSO_URL` / `TURSO_AUTH_TOKEN`) →
   pulihkan snapshot `session_state` scope `main` (DB SQLite + creds + marker),
   tulis `database/wa/oktz-run.db`, `creds.json`, dan `.ident`, lalu `run`.
3. Belum ada sesi lokal dan tidak ada Turso → pairing code (atau QR bila
   `USE_PAIRING_CODE=false`), simpan `creds.json`, lalu `run`.

Launcher mencari `bin/oktz`, lalu `target/release/oktz`. Kalau tidak ada, launcher
mengunduh aset `oktz-linux-x64-static` dari rilis terbaru (fallback
`oktz-linux-x64`). Override binary lewat `OKTZ_BIN=/path/ke/oktz`.

Versi target diambil dari tag rilis terbaru GitHub lewat redirect
`releases/latest` (bukan API — IP panel sering kena rate limit 403). Penanda
versi disimpan di `bin/.oktz-versi`; kalau tag berbeda, binary diunduh ulang.
Kalau GitHub tidak bisa dihubungi, binary yang sudah ada tetap dipakai.

Unduh manual (misal mesin tanpa internet): ambil `oktz-linux-x64-static` dari
halaman release, simpan sebagai `bin/oktz`, lalu `chmod +x bin/oktz`.

Setelah pairing, creds tersimpan di `storage/session/creds.json` dan sesi ratchet
di `database/wa/oktz-run.db`. Dua direktori itu harus persisten.

## Panel Pterodactyl (egg Node.js)

1. Upload atau clone repo ini.
2. Startup command: `node launcher.js` (atau `npm start`).
3. Node 18+; tidak ada `npm install` (tanpa dependensi).
4. Panel harus Linux x86_64. Binary statis dipilih supaya tidak butuh loader
   glibc (panel Alpine/musl tetap jalan).
5. Set `TZ=Asia/Jakarta` supaya tanggal dan sapaan sama.
6. Isi `.env` (salin dari `.env.example`). Kalau belum ada sesi, launcher
   pairing sendiri lewat `PAIRING_NUMBER`; kalau Turso diisi, sesi dipulihkan
   dulu.
7. Deteksi "Running" panel: buka *Startup* → **Start Configuration** dan set
   `done` ke `oktz bot online` (baris yang dicetak saat tersambung ke WhatsApp).
   Tanpa itu server tetap "Starting" walau bot jalan. Bisa juga dikosongkan
   (`{}`) supaya panel menandai Running begitu proses jalan.

Sinyal stop panel diteruskan launcher ke binary; exit code binary = exit code
launcher.

## Cara kerja

```mermaid
flowchart LR
  WA[WhatsApp] -->|event multi-device| WA_CRATE[oktz-wa<br/>klien wacore]
  WA_CRATE --> ROUTER[oktz-router<br/>serialize + parse]
  ROUTER --> CMD[parser command]
  CMD --> GATES[izin / cooldown / energi]
  GATES --> REG[registry plugin<br/>linkme statis]
  REG --> PLUGIN[handler plugin<br/>Ctx -> Reply]
  PLUGIN --> WA_CRATE
  PLUGIN <--> STORE[oktz-store<br/>JSON + SQLite]
  STORE <--> TURSO[(snapshot Turso)]
```

- **Registry saat compile.** `#[plugin]` menghasilkan distributed slice
  `linkme`. Tidak ada dynamic loading atau file manifest. Binary root wajib
  mereferensikan crate plugin, kalau tidak linker membuang slice-nya dan
  registry menjadi kosong.
- **Satu bentuk handler.** Plugin adalah `fn(Ctx) -> Reply`; `Reply` adalah model
  bertipe (teks, kutipan, gambar, video, audio, sticker, kontak, tombol, …),
  jadi serialisasi pesan tetap milik router.
- **State lewat `Ctx`.** Unduh media, baca/tulis field user dan grup, kirim
  mention, baca config, terjemahkan teks, panggil HTTP, kelola jadibot, dan
  periksa pesan kutipan lewat accessor eksplisit.
- **Persistensi write-behind.** Store bot berupa blob JSON yang dicerminkan ke
  Turso; seluruh sesi (DB SQLite + creds) di-snapshot supaya panel bisa pindah
  mesin tanpa pairing ulang.

## Struktur proyek

```text
oktz-rs/
├── src/main.rs                  # entrypoint binary, allocator, subcommand
├── launcher.js                  # launcher Node: unduh, pairing, sinyal
├── lib/
│   ├── oktz-core/               # config, env, error, i18n, logging
│   ├── oktz-wa/                 # wrapper klien WhatsApp, media, reply variant
│   ├── oktz-router/             # serialize, parsing command, gates, izin
│   ├── oktz-plugin-api/         # Ctx, Reply, registry, helper sticker/ffmpeg
│   ├── oktz-plugin-macros/      # proc macro #[plugin]
│   ├── oktz-store/              # JSON store, DB sesi, kompatibilitas LowDB
│   └── oktz-scraper/            # scraper hasil port (YouTube, Google, …)
├── plugin/
│   ├── src/lib.rs               # 34 modul kategori + test registry
│   ├── src/<kategori>/          # satu modul per command
│   └── examples/dump_keys.rs    # cetak key plugin terdaftar
├── vendor/                      # wacore, whatsapp-rust, libsql, waproto (patch)
├── locales/                     # id.json, en.json (di-embed ke binary)
├── assets/                      # font, gambar, audio, video
├── tests/                       # test integrasi workspace
├── docs/
│   ├── superpowers/specs/       # dokumen desain
│   ├── superpowers/plans/       # rencana implementasi
│   └── arsip/                   # dokumen desain lama
├── database/                    # DB runtime (gitignored, persisten)
└── storage/session/             # creds + sesi (gitignored, persisten)
```

Kategori plugin (34): `ai`, `anime`, `asupan`, `canvas`, `cek`, `clan`,
`download`, `ephoto`, `fun`, `game`, `games`, `group`, `info`, `islamic`,
`jpm`, `main`, `media`, `nsfw`, `owner`, `panel`, `primbon`, `pushkontak`,
`random`, `religi`, `rpg`, `search`, `stalker`, `sticker`, `store`, `tools`,
`tts`, `user`, `utility`, `vps`.

## Test

CI menjalankan `cargo test --workspace` plus pemeriksaan identitas commit; job
release menjalankan build statis. Lokal:

```bash
cargo check --workspace                 # iterasi tercepat
cargo test --workspace                  # semua crate, termasuk test plugin
cargo test --release -p oktz-plugins    # suite plugin, teroptimasi
cargo test --release cekbaik            # satu plugin lewat filter nama
cargo test --test live_route            # test integrasi workspace
cargo clippy --release --all-targets
cargo fmt --check
node --test launcher.test.js            # logika versi rilis launcher
```

`Cargo.toml` menyetel `default-members = [".", "lib/*", "plugin"]`; tanpa itu,
`cargo test` di root hanya menguji binary dan ribuan test plugin tidak jalan
diam-diam.

Test registry di `plugin/src/lib.rs` memastikan registry berisi lebih dari 500
entri, nama unik, dan setiap alias bisa di-resolve. Kalau ada plugin yang lupa
didaftarkan (`pub mod` hilang) atau crate plugin tidak ter-link, test ini gagal
lebih dulu.

## Menambah plugin

Plugin adalah satu file plus satu baris `pub mod`. Contoh
(`plugin/src/cek/hello.rs`):

```rust
use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "hello",
    alias = ["hi"],
    category = "cek",
    description = "Sapa pengguna",
    usage = ".hello <nama>",
    example = ".hello Budi",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn hello(ctx: Ctx) -> Reply {
    let target = ctx.text.trim();
    if target.is_empty() {
        return Reply::text(format!("Usage: {}hello <nama>", ctx.prefix));
    }
    Reply::text(format!("Halo, {target}!")).with_reaction("👋")
}
```

Daftarkan di `plugin/src/cek/mod.rs` (atau file modul kategorinya):

```rust
pub mod hello;
```

Checklist:

1. **Buat file** di kategori yang sudah ada:
   `plugin/src/<kategori>/<nama>.rs`. Utamakan kategori yang sudah ada;
   menambah kategori baru juga butuh `pub mod <kategori>;` di
   `plugin/src/lib.rs`.
2. **Isi atribut.** `name` adalah nama command; `alias` berisi nama tambahan;
   `category`, `description`, `usage`, dan `example` dipakai `.menu` dan bantuan.
   Gate (`is_owner`, `is_premium`, `is_group`, `is_admin`, …) ditegakkan router
   sebelum handler dijalankan.
3. **Kembalikan `Reply`.** Pakai `Reply::text`, `.with_mentions(...)`,
   `.with_reaction(...)`, varian media, dan sebagainya. Jangan serialisasi pesan
   sendiri.
4. **Baca input dari `Ctx`.** `ctx.text`, `ctx.sender`, `ctx.mentioned`,
   `ctx.quoted()`, `ctx.download_media()`, `ctx.config()`, `ctx.tr("key")`,
   `ctx.http.call(...)`, serta `ctx.user_field` / `ctx.group_field`.
5. **Tambah test.** Taruh `#[cfg(test)] mod tests` di file yang sama dan jalankan
   handler dengan `Ctx { ..Default::default() }`; assert pada `Reply` dan metadata
   `find("nama")`, seperti `plugin/src/cek/cekbaik.rs`.
6. **Jalankan** `cargo test -p oktz-plugins <nama>` dan
   `cargo clippy --release --all-targets`.

Crate baru (bukan sekadar kategori baru): tambahkan ke dependency `Cargo.toml`,
ke `plugin/Cargo.toml`, dan referensikan satu handler di `use_plugin_crates()`
pada `src/main.rs`. Referensi itulah yang menjaga slice `linkme` tetap hidup.

Helper berguna ada di `plugin/src/common.rs` (template error, roll persentase,
waktu Jakarta, JS-truthiness) dan `oktz_plugin_api` (sticker, brat, ffmpeg,
media fetch, HTTP).

## Konfigurasi

Semua konfigurasi lewat `.env` (salin dari `.env.example`), dibaca binary Rust
dan launcher. Config JSON kompleks bisa lewat `OKTZ_CONFIG_JSON`.

| Grup | Key |
| --- | --- |
| Owner / identitas | `OWNER_NUMBERS`, `OWNER_NAME`, `BOT_NAME`, `BOT_VERSION`, `BOT_DEVELOPER`, `BOT_WEBSITE` |
| Pairing | `PAIRING_NUMBER`, `USE_PAIRING_CODE`, `OKTZ_PAIRING_CODE`, `SESSION_PAIRING_FALLBACK_TO_QR`, `SESSION_QR_*` |
| Database | `DATABASE_PATH`, `TURSO_URL`, `TURSO_AUTH_TOKEN`, `TURSO_SYNC_INTERVAL`, `TURSO_ENABLED` |
| Jadibot | `JADIBOT_MAX_TOTAL`, `JADIBOT_MAX_PER_USER`, `JADIBOT_MEM_GUARD_MB` |
| Sticker / saluran | `STICKER_PACKNAME`, `STICKER_AUTHOR`, `SALURAN_ID`, `SALURAN_NAME`, `SALURAN_LINK` |
| Energi / anti-spam | `ENERGI_*`, `ANTI_SPAM_ENABLED`, `AUTO_WORK_*` |
| Log | `OKTZ_LOG` (`off\|error\|warn\|info\|debug\|trace`, default `info`), `RUST_LOG` |
| Bahasa | `OKTZ_LANG`, `OKTZ_I18N_CACHE`, `OKTZ_LOCALE_DIR` |
| API key | `APIKEY_*`, `GROQ_API_KEY`, `OKTZ_HORDE_*`, `RULE34_*`, `DIGITALOCEAN_*` |
| Path | `OKTZ_BIN`, `OKTZ_ASSETS_JSON`, `OKTZ_PAYMENT_JSON`, `OKTZ_DONASI_JSON`, `OKTZ_MESSAGES_JSON` |

`OKTZ_LOG=off` mematikan seluruh log tracing. Nilai tidak valid atau kosong
memakai default bawaan; bot tidak crash karena key opsional yang salah format.

## Internasionalisasi

Teks sistem berasal dari katalog per bahasa: `locales/id.json` dan
`locales/en.json` sudah di-embed di dalam binary. `OKTZ_LANG` menentukan bahasa
default saat startup; admin grup bisa menggantinya per grup dengan `.lang en`,
`.lang id`, atau `.lang reset`. `.lang` tanpa argumen menampilkan bahasa aktif
beserta daftar kode.

Untuk menambah bahasa, taruh `locales/<kode>.json` (format `{"key": "teks"}`)
di panel; `OKTZ_LOCALE_DIR` bisa menunjuk folder lain. Katalog dibaca malas
dengan cache LRU (`OKTZ_I18N_CACHE`, default 4); bahasa default tidak pernah
diusir. File hilang atau JSON rusak fallback ke `en`, lalu `id`, bukan crash.
Key yang belum diterjemahkan otomatis memakai teks Indonesia, jadi bahasa baru
boleh diisi bertahap.

## Build dari source

Binary rilis di-link statis supaya panel tanpa loader glibc bisa menjalankannya:

```bash
RUSTFLAGS="-C target-feature=+crt-static" \
  cargo build --release --target x86_64-unknown-linux-gnu
cp target/x86_64-unknown-linux-gnu/release/oktz bin/oktz
```

Profil release dioptimalkan untuk ukuran: `opt-level = "z"`, `lto = "fat"`,
`codegen-units = 1`, `strip = true`, `panic = "unwind"` (unwind menjaga
`catch_unwind` tetap bisa mengisolasi handler plugin yang gagal). CI meng-override
LTO ke `thin` dan codegen units ke 16 supaya build lebih cepat.

`vendor/` membawa crate yang dipatch (wacore statis, payload `<biz>` minimal,
field sound sticker, satu salinan SQLite). Baca komentar di `Cargo.toml` sebelum
mengubahnya.

## Maintenance dan rilis

Identitas commit ditegakkan untuk author dan committer:

```text
OktzO <oktznih@outlook.com>
```

Aktifkan hook sekali per workspace:

```bash
git config core.hooksPath .githooks
```

Alur rilis:

1. Commit dengan pesan jelas (`feat:`, `fix:`, `chore:`).
2. Push ke `main` / `master`. CI menjalankan cek identitas,
   `cargo test --workspace`, dan `cargo build --workspace`.
3. Push tag `v*`. `release.yml` build dan upload:
   - `oktz-linux-x64-static` (utama, statis)
   - `oktz-linux-x64` (fallback, dinamis)
   - `ffmpeg-linux-x64-static.gz` + `.sha256`
   - `yt-dlp-linux-x64` + `.sha256`
4. Verifikasi workflow sukses dan aset release terbaru.

Launcher hanya mengunduh saat tag cache berbeda, jadi release adalah jalur
sungguhan perubahan perilaku sampai ke panel. Jangan pernah commit secret.

## Batas yang diketahui

- Welcome/goodbye baru tipe teks (1); tipe 2..8 (kartu/album), banner
  promote/demote, dan badge newsletter belum ada.
- Sebagian plugin JS belum diport (AI, stalker, game tertentu, arsip, dll);
  plugin stub tidak didaftarkan.
- Jadibot terpusat dan khusus premium: maksimal 2 nomor per pengguna, batas
  global lewat `.setjadibotlimit` atau `JADIBOT_MAX_TOTAL` (default 8). Sesi
  disimpan di scope `main:jadibot:<owner>:<number>` dan dibersihkan saat premium
  habis; `JADIBOT_MEM_GUARD_MB` (default 700, 0 = mati) menghentikan sesi bila
  RSS lewat. Kode pairing berlaku 3 menit; pairing yang gagal connect langsung
  di-logout otomatis. Balasan `.jadibot` punya tombol **Batalkan**, sama dengan
  `.bataljadibot <nomor>`.
- Turso menyimpan DB bot (blob JSON per store di tabel `stores`) dan snapshot
  sesi utuh (`session_state` scope `main`: DB SQLite gzip+base64, `creds.json`,
  marker `.ident`) — ditulis bot Rust berkala (write-behind), dibaca launcher
  saat lokal hilang. Logout dipercaya menghapus snapshot (backup
  `purged-<ts>` 24 jam). Tabel `session_creds` / `session_keys` lama tidak
  dipakai lagi.
- Pairing QR mencetak payload, belum dirender jadi gambar QR.

## Dokumentasi

- [`docs/superpowers/specs/`](docs/superpowers/specs) — dokumen desain fitur
  yang sudah diimplementasikan.
- [`docs/superpowers/plans/`](docs/superpowers/plans) — rencana implementasi.
- [`docs/arsip/`](docs/arsip) — desain lama untuk konteks.
- [`AGENTS.md`](AGENTS.md) — konvensi repo untuk kontributor dan agent.

<div align="center">

**[English](README.md)** · Dibangun dengan Rust 🦀

</div>
