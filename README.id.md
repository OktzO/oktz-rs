<div align="center">

# oktz-rs

**Mesin bot WhatsApp modular berbasis Rust dengan plugin compile-time, dukungan multi-bahasa, dan sinkronisasi sesi Turso.**

<p>
  <a href="https://github.com/OktzO/oktz-rs/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/OktzO/oktz-rs/ci.yml?branch=main&style=flat&logo=githubactions&logoColor=white&label=CI&labelColor=18181b" alt="Status CI" /></a>
  <a href="https://github.com/OktzO/oktz-rs/releases/latest"><img src="https://img.shields.io/github/v/release/OktzO/oktz-rs?style=flat&logo=github&logoColor=white&label=rilis&labelColor=18181b&color=0ea5e9" alt="Rilis Terbaru" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/OktzO/oktz-rs?style=flat&logo=opensourceinitiative&logoColor=white&label=lisensi&labelColor=18181b&color=14b8a6" alt="Lisensi" /></a>
  <a href=".github/workflows/release.yml"><img src="https://img.shields.io/badge/linux-x86__64%20statis-475569?style=flat&logo=linux&logoColor=white&labelColor=18181b" alt="Platform Linux x86_64 Statis" /></a>
  <br />
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/rust-1.95%2B-ea580c?style=flat&logo=rust&logoColor=white&labelColor=18181b" alt="Rust 1.95+" /></a>
  <a href="package.json"><img src="https://img.shields.io/badge/node-18%2B-16a34a?style=flat&logo=nodedotjs&logoColor=white&labelColor=18181b" alt="Node.js 18+" /></a>
  <a href="lib/oktz-wa"><img src="https://img.shields.io/badge/WhatsApp-multi--device-25D366?style=flat&logo=whatsapp&logoColor=white&labelColor=18181b" alt="WhatsApp Multi-Device" /></a>
  <a href="plugin/src"><img src="https://img.shields.io/badge/plugin-500%2B-8b5cf6?style=flat&labelColor=18181b" alt="500+ Plugin" /></a>
  <a href="locales"><img src="https://img.shields.io/badge/bahasa-id%20%7C%20en-f59e0b?style=flat&logo=googletranslate&logoColor=white&labelColor=18181b" alt="Bahasa ID | EN" /></a>
</p>

<p>
  <a href="#mulai-cepat">Mulai Cepat</a> &nbsp;·&nbsp;
  <a href="#cara-kerja">Cara Kerja</a> &nbsp;·&nbsp;
  <a href="#panel-pterodactyl">Pterodactyl</a> &nbsp;·&nbsp;
  <a href="#struktur-proyek">Struktur</a> &nbsp;·&nbsp;
  <a href="#menambah-plugin">Plugin</a> &nbsp;·&nbsp;
  <a href="#konfigurasi">Konfigurasi</a> &nbsp;·&nbsp;
  <a href="#build-dari-source">Build</a>
</p>

<p>
  <a href="README.md">English</a> &nbsp;|&nbsp; <strong>Bahasa Indonesia</strong>
</p>

</div>

---

## Ringkasan

`oktz-rs` adalah implementasi ulang dari nol dalam bahasa Rust untuk bot WhatsApp `ourin-md` versi lama. Kode Rust kini menjadi acuan utama perilaku sistem—bot JavaScript lama bukan lagi target kompatibilitas. Setiap command berjalan sebagai plugin bertipe ketat yang dikompilasi langsung ke dalam satu binary statis lengkap dengan izin, cooldown, dan gate energi per plugin.

Repositori ini **tidak menyimpan binary hasil compile**. Saat pertama kali dijalankan, `launcher.js` tanpa dependensi otomatis mengunduh binary statis Linux `x86_64` terbaru dari GitHub Releases ke `bin/oktz`, menjaga ukuran clone tetap ringan sekaligus memungkinkan panel berjalan tanpa toolchain Rust.

<table>
  <tr>
    <td width="50%" valign="top">
      <strong>Registry Plugin Saat Compile</strong><br />
      Lebih dari <strong>500+ command</strong> dalam 34 kategori yang di-link secara statis lewat <code>linkme</code>—tanpa pemindaian runtime maupun file manifest.
    </td>
    <td width="50%" valign="top">
      <strong>Deploy Tanpa Toolchain</strong><br />
      Binary statis Linux <code>x86_64</code> (<code>+crt-static</code>) diunduh otomatis oleh launcher Node.js tanpa dependensi. Langsung jalan di panel Alpine/musl.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>Isolasi Error &amp; Kontrol Memori</strong><br />
      Handler plugin dibungkus <code>catch_unwind</code> agar panic tidak mematikan bot, dipadukan dengan <code>jemalloc</code> (decay 5 detik) untuk menahan lonjakan RSS.
    </td>
    <td width="50%" valign="top">
      <strong>Sinkronisasi Sesi Cloud</strong><br />
      Database ratchet SQLite lokal &amp; JSON store dicerminkan write-behind ke Turso lengkap dengan snapshot sesi untuk pindah panel tanpa pairing ulang.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>Multi-Bahasa Bawaan (i18n)</strong><br />
      Katalog <code>id</code> dan <code>en</code> tertanam langsung di binary dengan pengaturan per grup (<code>.lang</code>), cache LRU malas, dan rantai fallback aman.
    </td>
    <td width="50%" valign="top">
      <strong>Jadibot Terpusat</strong><br />
      Dukungan multi-sesi khusus premium dengan batas per user &amp; global, penjaga memori RSS, kedaluwarsa pairing 3 menit, dan tombol batalkan interaktif.
    </td>
  </tr>
</table>

---

## Cara Kerja

```mermaid
%%{init: {'themeVariables': {'fontSize': '16px'}, 'flowchart': {'nodeSpacing': 50, 'rankSpacing': 50, 'padding': 22, 'curve': 'basis'}}}%%
flowchart TD
  subgraph IN["Transport"]
    direction LR
    WA(["WhatsApp"]) -->|"event multi-device"| WA_CRATE["oktz-wa<br/>klien wacore"]
  end

  subgraph PIPE["Pipeline Routing"]
    direction LR
    ROUTER["oktz-router<br/>serialize + parse"] --> CMD["parser command"] --> GATES["izin / cooldown / energi"]
  end

  subgraph EXEC["Mesin Plugin"]
    direction LR
    REG["registry plugin<br/>linkme statis"] --> PLUGIN["handler plugin<br/>Ctx -> Reply"]
  end

  subgraph DATA["Persistensi"]
    direction LR
    STORE[("oktz-store<br/>JSON + SQLite")] <--> TURSO[("snapshot Turso")]
  end

  WA_CRATE --> ROUTER
  GATES --> REG
  PLUGIN -->|"Reply"| WA_CRATE
  PLUGIN <--> STORE

  classDef primary fill:#0a0a0a,stroke:#ffffff,stroke-width:2px,color:#ffffff
  classDef node fill:#171717,stroke:#a3a3a3,stroke-width:1.5px,color:#f5f5f5

  class WA,PLUGIN,TURSO primary
  class WA_CRATE,ROUTER,CMD,GATES,REG,STORE node

  style IN fill:transparent,stroke:#737373,stroke-width:1px,stroke-dasharray: 4 4
  style PIPE fill:transparent,stroke:#737373,stroke-width:1px,stroke-dasharray: 4 4
  style EXEC fill:transparent,stroke:#737373,stroke-width:1px,stroke-dasharray: 4 4
  style DATA fill:transparent,stroke:#737373,stroke-width:1px,stroke-dasharray: 4 4
```

- **Registry saat compile.** `#[plugin]` menghasilkan distributed slice `linkme`—tidak ada dynamic loading maupun file manifest. Binary root wajib mereferensikan crate plugin (`use_plugin_crates()`), kalau tidak linker membuang slice-nya dan registry menjadi kosong.
- **Satu bentuk handler.** Setiap plugin adalah `fn(Ctx) -> Reply`; `Reply` adalah model bertipe kuat (teks, kutipan, gambar, video, audio, stiker, kontak, tombol, …), sehingga serialisasi pesan tetap dikelola router dan `oktz-wa`.
- **State lewat `Ctx`.** Unduh media, baca/tulis field user dan grup, kirim mention, baca config, terjemahkan teks, panggil HTTP, kelola jadibot, dan periksa pesan kutipan lewat accessor eksplisit.
- **Persistensi write-behind.** Store bot berupa blob JSON yang dicerminkan ke Turso; seluruh sesi (DB SQLite + creds + marker) di-snapshot supaya panel bisa pindah mesin tanpa pairing ulang.

---

## Mulai Cepat

**Kebutuhan:** Linux `x86_64`, Node.js `18+`, dan akun WhatsApp untuk pairing.

```bash
git clone https://github.com/OktzO/oktz-rs
cd oktz-rs
cp .env.example .env      # isi minimal OWNER_NUMBERS dan PAIRING_NUMBER
node launcher.js          # creds lokal -> pulihkan Turso -> pairing -> run
```

### Mode Launcher

| Perintah | Perilaku |
| --- | --- |
| `node launcher.js` | Menjalankan alur bootstrap bawaan (lihat di bawah). |
| `node launcher.js pair-code 628xxx` | Memaksa autentikasi pairing code untuk nomor tertentu. |
| `node launcher.js pair-qr` | Memaksa mode pairing lewat QR. |
| `node launcher.js verify-db <path>` | Memeriksa dan memverifikasi database sesi SQLite. |

### Alur Startup Bawaan

1. **Sesi lokal ditemukan** — `storage/session/creds.json` ada dan sudah paired → bot langsung berjalan (`run`).
2. **Pemulihan dari Turso** — Belum ada sesi lokal, tetapi `TURSO_URL` dan `TURSO_AUTH_TOKEN` terisi → memulihkan snapshot `session_state` scope `main` (DB SQLite + creds + marker), menulis `database/wa/oktz-run.db`, `creds.json`, dan `.ident`, lalu menjalankan bot (`run`).
3. **Pairing baru** — Belum ada sesi lokal maupun Turso → menjalankan pairing code (atau QR saat `USE_PAIRING_CODE=false`), menyimpan `creds.json`, lalu menjalankan bot (`run`).

> [!IMPORTANT]
> Setelah pairing berhasil, kredensial disimpan di `storage/session/creds.json` dan sesi ratchet Signal disimpan di `database/wa/oktz-run.db`. Pastikan **kedua direktori tersebut bersifat persisten** antar-restart.

<details>
<summary><strong>Pencarian Binary, Pembaruan Otomatis &amp; Instalasi Offline</strong></summary>

- **Urutan pencarian:** `launcher.js` memeriksa `bin/oktz`, lalu `target/release/oktz`. Jika keduanya belum ada, launcher mengunduh aset `oktz-linux-x64-static` dari GitHub Releases terbaru (fallback ke `oktz-linux-x64`). Lokasi binary bisa di-override lewat `OKTZ_BIN=/path/ke/oktz`.
- **Cek versi bebas rate-limit:** Tag rilis terbaru diambil melalui redirect HTTP `releases/latest`, bukan GitHub REST API (IP panel bersama sering terkena batas `403`). Tag aktif disimpan di `bin/.oktz-versi`; tag baru memicu unduh ulang otomatis. Jika GitHub tidak terjangkau, binary yang ada tetap dipakai.
- **Instalasi manual / offline:** Unduh `oktz-linux-x64-static` dari halaman [Releases](https://github.com/OktzO/oktz-rs/releases/latest), simpan sebagai `bin/oktz`, lalu jalankan `chmod +x bin/oktz`.

</details>

---

## Panel Pterodactyl

`oktz-rs` dirancang langsung siap pakai di **egg Node.js** standar pada panel Linux `x86_64` (termasuk container Alpine/musl—tidak butuh loader glibc).

| Pengaturan | Nilai Disarankan |
| --- | --- |
| **Startup Command** | `node launcher.js` (atau `npm start`) |
| **Runtime** | Node.js `18+` — nol dependensi, tidak perlu `npm install` |
| **Zona Waktu** | `TZ=Asia/Jakarta` (menyamakan tanggal dan sapaan bot) |
| **Start Configuration (`done`)** | `oktz bot online` (atau `{}` agar langsung berstatus Running) |

1. Upload atau clone repositori ini ke direktori server.
2. Salin `.env.example` menjadi `.env` lalu isi kredensial (`PAIRING_NUMBER` untuk pairing baru, atau `TURSO_*` untuk memulihkan sesi otomatis).
3. Jalankan server—sinyal stop panel diteruskan bersih ke binary Rust, dan exit code binary menjadi exit code launcher.

> [!TIP]
> Buka **Startup → Start Configuration** lalu set `done` ke `oktz bot online` (baris yang dicetak saat WhatsApp tersambung). Tanpa itu, panel akan tertahan di status *Starting* meski bot sudah aktif. Mengisi `{}` juga akan menandai server *Running* begitu proses berjalan.

---

## Struktur Proyek

```text
oktz-rs/
├── src/main.rs                  # Entrypoint binary, setup jemalloc, subcommand
├── launcher.js                  # Launcher Node nol dependensi: unduh, pairing, sinyal
├── lib/
│   ├── oktz-core/               # Config, parsing env, error, i18n, logging
│   ├── oktz-wa/                 # Wrapper klien WhatsApp, media, varian Reply bertipe
│   ├── oktz-router/             # Serializer event, parser command, gate, izin
│   ├── oktz-plugin-api/         # Ctx, Reply, registry, helper stiker/ffmpeg/HTTP
│   ├── oktz-plugin-macros/      # Procedural macro #[plugin]
│   ├── oktz-store/              # JSON store, DB sesi, kompatibilitas LowDB, sync Turso
│   └── oktz-scraper/            # Scraper native Rust (YouTube, X/Twitter, Google, …)
├── plugin/
│   ├── src/lib.rs               # 34 modul kategori + test registry compile-time
│   ├── src/<kategori>/          # Satu modul mandiri per command
│   └── examples/dump_keys.rs    # Utilitas cetak seluruh key plugin terdaftar
├── vendor/                      # wacore, whatsapp-rust, libsql, waproto hasil patch
├── locales/                     # Katalog id.json & en.json (tertanam di binary)
├── assets/                      # Font, gambar, audio, video
├── tests/                       # Test integrasi workspace
├── docs/
│   ├── superpowers/specs/       # Dokumen spesifikasi desain fitur
│   ├── superpowers/plans/       # Rencana implementasi bertahap
│   └── arsip/                   # Arsip dokumen desain lama
├── database/                    # DB SQLite & store runtime (gitignored, persisten)
└── storage/session/             # Kredensial pairing & penanda sesi (gitignored, persisten)
```

### Kategori Plugin (34)

| Domain | Kategori |
| --- | --- |
| **Inti & Administrasi** | `main`, `info`, `owner`, `group`, `user`, `panel`, `vps` |
| **Media & Kreasi** | `download`, `media`, `sticker`, `canvas`, `ephoto`, `tts` |
| **AI, Pencarian & OSINT** | `ai`, `search`, `stalker`, `tools`, `utility` |
| **Hiburan & Game** | `fun`, `game`, `games`, `rpg`, `clan`, `cek`, `random`, `primbon` |
| **Komunitas & Niaga** | `store`, `jpm`, `pushkontak` |
| **Konten & Gaya Hidup** | `anime`, `asupan`, `islamic`, `religi`, `nsfw` |

---

## Menambah Plugin

Setiap plugin cukup berupa **satu file Rust** ditambah **satu baris ekspor `pub mod`**.

**1. Buat file handler** (contoh: `plugin/src/cek/hello.rs`):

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

**2. Daftarkan modul** di `plugin/src/cek/mod.rs`:

```rust
pub mod hello;
```

### Checklist Pembuatan Plugin

1. **Simpan file** pada kategori yang sudah ada (`plugin/src/<kategori>/<nama>.rs`). Jika membuat kategori baru, tambahkan juga `pub mod <kategori>;` di `plugin/src/lib.rs`.
2. **Isi metadata & gate** di `#[plugin(...)]`. `name`, `alias`, `category`, `description`, `usage`, dan `example` otomatis mengisi `.menu` dan halaman bantuan; gate (`is_owner`, `is_premium`, `is_group`, `is_admin`, `is_bot_admin`, `cooldown`, `energi`) ditegakkan router sebelum handler dijalankan.
3. **Kembalikan `Reply` bertipe** (`Reply::text`, `.with_mentions(...)`, `.with_reaction(...)`, varian media, dll.). Jangan serialisasi pesan wire secara manual.
4. **Ambil input lewat `Ctx`** (`ctx.text`, `ctx.sender`, `ctx.mentioned`, `ctx.quoted()`, `ctx.download_media()`, `ctx.config()`, `ctx.tr("key")`, `ctx.http.call(...)`, `ctx.user_field` / `ctx.group_field`). Helper bersama tersedia di `plugin/src/common.rs` dan `oktz_plugin_api`.
5. **Tambahkan unit test** dalam `#[cfg(test)] mod tests` memakai `Ctx { ..Default::default() }`, memverifikasi hasil `Reply` dan metadata `find("nama")` (lihat contoh di `plugin/src/cek/cekbaik.rs`).
6. **Verifikasi lokal** lewat `cargo test -p oktz-plugins <nama>` dan `cargo clippy --release --all-targets`.

> [!WARNING]
> Jika Anda menambah **crate plugin baru** (bukan sekadar kategori baru), tambahkan ke `Cargo.toml` serta `plugin/Cargo.toml`, lalu referensikan minimal satu handler di dalam `use_plugin_crates()` pada `src/main.rs`—tanpa referensi ini, linker akan membuang crate dan seluruh entri `linkme` di dalamnya hilang.

---

## Konfigurasi

Seluruh pengaturan runtime dibaca dari `.env` (salin dari `.env.example`) oleh binary Rust dan `launcher.js`. Konfigurasi JSON kompleks dapat disuntikkan lewat `OKTZ_CONFIG_JSON`.

| Grup | Key Environment |
| --- | --- |
| **Owner & Identitas** | `OWNER_NUMBERS`, `OWNER_NAME`, `BOT_NAME`, `BOT_VERSION`, `BOT_DEVELOPER`, `BOT_WEBSITE` |
| **Pairing** | `PAIRING_NUMBER`, `USE_PAIRING_CODE`, `OKTZ_PAIRING_CODE`, `SESSION_PAIRING_FALLBACK_TO_QR`, `SESSION_QR_*` |
| **Database & Turso** | `DATABASE_PATH`, `TURSO_URL`, `TURSO_AUTH_TOKEN`, `TURSO_SYNC_INTERVAL`, `TURSO_ENABLED` |
| **Jadibot** | `JADIBOT_MAX_TOTAL`, `JADIBOT_MAX_PER_USER`, `JADIBOT_MEM_GUARD_MB` |
| **Stiker & Saluran** | `STICKER_PACKNAME`, `STICKER_AUTHOR`, `SALURAN_ID`, `SALURAN_NAME`, `SALURAN_LINK` |
| **Energi & Anti-Spam** | `ENERGI_*`, `ANTI_SPAM_ENABLED`, `AUTO_WORK_*` |
| **Logging** | `OKTZ_LOG` (`off\|error\|warn\|info\|debug\|trace`, default `info`), `RUST_LOG` |
| **Bahasa (i18n)** | `OKTZ_LANG`, `OKTZ_I18N_CACHE`, `OKTZ_LOCALE_DIR` |
| **API Key Eksternal** | `APIKEY_*`, `GROQ_API_KEY`, `OKTZ_HORDE_*`, `RULE34_*`, `DIGITALOCEAN_*` |
| **Path Kustom** | `OKTZ_BIN`, `OKTZ_ASSETS_JSON`, `OKTZ_PAYMENT_JSON`, `OKTZ_DONASI_JSON`, `OKTZ_MESSAGES_JSON` |

> [!NOTE]
> Menyetel `OKTZ_LOG=off` mematikan log tracing sepenuhnya. Nilai opsional yang kosong atau salah format otomatis memakai default bawaan yang aman—bot tidak akan crash karenanya.

---

## Internasionalisasi

Teks sistem bersumber dari katalog JSON per bahasa. `locales/id.json` dan `locales/en.json` sudah tertanam langsung di dalam binary.

| Perintah | Fungsi |
| --- | --- |
| `.lang` | Menampilkan bahasa aktif beserta daftar kode bahasa yang tersedia. |
| `.lang en` / `.lang id` | Mengganti bahasa khusus untuk grup saat ini (khusus admin). |
| `.lang reset` | Mengembalikan bahasa grup ke default global `OKTZ_LANG`. |

- **Menambah bahasa kustom:** Letakkan file `locales/<kode>.json` (`{"key": "teks"}`) di sebelah bot (atau arahkan `OKTZ_LOCALE_DIR` ke folder lain).
- **Cache LRU malas:** Katalog eksternal dimuat saat dibutuhkan ke dalam cache LRU (`OKTZ_I18N_CACHE`, default `4`); bahasa default startup tidak pernah diusir dari cache.
- **Fallback tanpa crash:** File hilang atau JSON rusak otomatis fallback dengan aman (`kustom → en → id`), dan key yang belum diterjemahkan mewarisi teks Indonesia sehingga bahasa baru bisa dilengkapi bertahap.

---

## Pengujian

CI menjalankan `cargo test --workspace` beserta pemeriksaan identitas commit, sementara workflow rilis menjalankan pipeline build statis.

```bash
# Pengecekan kompilasi & lint cepat
cargo check --workspace
cargo clippy --release --all-targets
cargo fmt --check

# Suite pengujian Rust
cargo test --workspace                  # semua crate, termasuk 500+ test plugin
cargo test --release -p oktz-plugins    # suite plugin teroptimasi
cargo test --release cekbaik            # filter satu plugin lewat nama
cargo test --test live_route            # test integrasi workspace

# Pengujian launcher Node.js
node --test launcher.test.js            # logika versi rilis & unduhan
```

> [!NOTE]
> `Cargo.toml` menyetel `default-members = [".", "lib/*", "plugin"]` sehingga menjalankan `cargo test` di root workspace menguji seluruh crate dan tidak melewatkan ribuan test plugin secara diam-diam. Test registry di `plugin/src/lib.rs` memastikan **500+ entri terdaftar**, nama unik, dan seluruh alias valid—langsung menangkap `pub mod` yang terlewat atau crate yang belum ter-link.

---

## Build dari Source

Aset rilis di-link secara statis (`+crt-static`) supaya container tanpa loader dinamis glibc dapat menjalankan binary secara native:

```bash
RUSTFLAGS="-C target-feature=+crt-static" \
  cargo build --release --target x86_64-unknown-linux-gnu
cp target/x86_64-unknown-linux-gnu/release/oktz bin/oktz
```

| Pengaturan Profil | Nilai | Tujuan |
| --- | --- | --- |
| `opt-level` | `"z"` | Memperkecil ukuran binary agar unduhan panel cepat |
| `lto` | `"fat"` (`"thin"` di CI) | Optimasi link-time maksimal (`thin` + 16 unit di CI agar cepat) |
| `codegen-units` | `1` (`16` di CI) | Optimasi lintas modul yang lebih ketat |
| `strip` | `true` | Menghapus simbol debug dari binary rilis |
| `panic` | `"unwind"` | Menjaga isolasi `catch_unwind` di sekitar handler plugin |

Direktori `vendor/` memuat crate upstream hasil patch (`wacore` statis dengan alfabet pairing kustom, payload `<biz>` minimal, field protobuf sound sticker, serta tautan satu salinan SQLite bersama `libsql`). Baca komentar di [`Cargo.toml`](Cargo.toml) sebelum mengubah crate vendored.

---

## Maintenance & Rilis

> [!IMPORTANT]
> Identitas **author** dan **committer** ditegakkan ketat di CI sebagai `OktzO <oktznih@outlook.com>`. Aktifkan hook lokal sekali per workspace:
> ```bash
> git config core.hooksPath .githooks
> ```

### Alur Rilis

1. Commit perubahan dengan prefix konvensional (`feat:`, `fix:`, `chore:`). Jangan pernah commit secret.
2. Push ke `main` / `master` — CI memeriksa identitas commit, menjalankan `cargo test --workspace`, dan mem-build workspace.
3. Push tag `v*` — `.github/workflows/release.yml` mem-build dan mengunggah:
   - `oktz-linux-x64-static` *(binary statis utama)*
   - `oktz-linux-x64` *(fallback dinamis)*
   - `ffmpeg-linux-x64-static.gz` + `.sha256`
   - `yt-dlp-linux-x64` + `.sha256`
4. Pastikan workflow selesai dan aset rilis terbaru tersedia. Karena `launcher.js` hanya mengunduh ulang saat tag cache berbeda, membuat tag rilis adalah jalur utama pengiriman pembaruan ke panel.

---

## Batas yang Diketahui

- **Banner Welcome / Goodbye:** Saat ini baru mendukung tipe teks (`1`); tipe kartu/album `2..8`, banner promote/demote, serta badge newsletter belum diimplementasikan.
- **Paritas plugin JS lama:** Sebagian plugin JS lawas (sejumlah command AI, stalker, game, dan arsip tertentu) belum diport; plugin stub sengaja tidak didaftarkan.
- **Tampilan pairing QR:** Pairing QR mencetak payload mentah ke konsol, belum dirender menjadi gambar/ASCII QR.
- **Batasan Jadibot:** Terpusat dan khusus premium—maksimal 2 nomor per pengguna, batas global lewat `.setjadibotlimit` atau `JADIBOT_MAX_TOTAL` (default `8`). Sesi disimpan di scope `main:jadibot:<owner>:<number>` dan dibersihkan otomatis saat premium habis. `JADIBOT_MEM_GUARD_MB` (default `700`, `0` = mati) menghentikan sesi bila RSS melampaui batas. Kode pairing berlaku 3 menit dengan auto-logout jika gagal, dan balasan `.jadibot` menyertakan tombol **Batalkan** (setara `.bataljadibot <nomor>`).
- **Skema Turso:** Store bot disimpan sebagai blob JSON di tabel `stores`, dan snapshot sesi utuh berada di `session_state` scope `main` (DB SQLite gzip+base64, `creds.json`, `.ident`) yang ditulis berkala oleh bot Rust lalu dipulihkan `launcher.js` saat lokal kosong. Logout menghapus snapshot (menyimpan cadangan `purged-<ts>` selama 24 jam). Tabel lama `session_creds` / `session_keys` sudah tidak dipakai.

---

## Dokumentasi

| Referensi | Deskripsi |
| --- | --- |
| [`docs/superpowers/specs/`](docs/superpowers/specs) | Spesifikasi desain untuk fitur yang sudah diimplementasikan |
| [`docs/superpowers/plans/`](docs/superpowers/plans) | Rencana implementasi bertahap |
| [`docs/arsip/`](docs/arsip) | Arsip dokumen desain lama untuk konteks historis |
| [`AGENTS.md`](AGENTS.md) | Konvensi repositori dan panduan kerja bagi kontributor & agent |

---

<div align="center">

**[English](README.md)** &nbsp;·&nbsp; Dibangun dengan Rust 🦀

</div>
