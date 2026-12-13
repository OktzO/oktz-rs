# i18n Full Rollout: Modularisasi Katalog, Error Template, Error Log, Menu, & 886 Plugin (ID/EN)

## Intent & Why

Infrastruktur i18n Fase 1–2 (`oktz-core::i18n`, `locales/{id,en}.json`, `OKTZ_LANG`, `Ctx::lang()`, `Ctx::tr()`, `.lang`) sudah ada, tetapi baru mencakup 26 key `sys.*`. Akibatnya, saat bot disetel ke bahasa Inggris (`OKTZ_LANG=en` atau `.lang en`), sebagian besar output tetap berbahasa Indonesia yang di-hardcode: pesan router/proteksi grup, antispam, level-up, welcome/goodbye, `error_template` lokal di beberapa plugin, log status/error console, seluruh varian `menu`/`allmenu`/`menucat`, dan badan 886 plugin.

Tujuan: meratakan sistem multi-bahasa secara modular agar seluruh lapisan bot (sistem, error template, error/console log, menu + deskripsi command, dan plugin) dapat berjalan penuh dalam bahasa `en` tanpa hardcode teks Indonesia di jalur produksi, sambil mempertahankan `id` sebagai default yang 100% kompatibel dengan seluruh test yang sudah ada.

## Goals, Non-Goals, Anti-Goals

### Goals
- **Modularitas katalog:** Memecah katalog terjemahan per domain/kategori (`locales/{id,en}/*.json`) agar mudah dirawat tanpa file JSON raksasa tunggal, tetap dengan zero runtime overhead (digabung saat load ke satu `Catalog` per bahasa di cache LRU) dan tetap mendukung file eksternal tunggal `locales/<code>.json` maupun folder `locales/<code>/*.json`.
- **Cakupan penuh lapisan non-plugin (Opsi A — prioritas pertama):**
  - `lib/oktz-router` (`lib.rs`, `mode.rs`, `group.rs`) mengikuti bahasa grup/chat.
  - `lib/oktz-wa` (`pipeline.rs`, `pesan_grup.rs`) mengikuti bahasa grup/chat untuk pesan ke user (antispam, level-up, sewabot, salam join, welcome/goodbye).
  - `error_template` terpadu: menghapus duplikasi `error_template` lokal yang hardcode ID di plugin agar semuanya memakai `common::error_template(&ctx)` berbasis `SYS_ERROR_TEMPLATE`.
  - **Error log & console UI** (`lib/oktz-wa/ui.rs`, `src/main.rs`, `bot.rs`, `pairing_run.rs`, `pipeline.rs`, `jadibot.rs`) mengikuti bahasa global `OKTZ_LANG`.
  - **Menu & metadata plugin** (`menu.rs`, `allmenu.rs`, `menucat.rs`, helper help/info lain, plus lookup dinamis `meta.<plugin>.{description,usage,example}`).
- **Migrasi bertahap 886 plugin** di `plugin/src/` (34 kategori) ke key katalog per kategori, dimulai dari kategori inti setelah lapisan sistem + menu + log rampung.
- **Validasi otomatis:** Cek duplikat key, parity key `id` ↔ `en`, dan parity placeholder `{var}` via unit test `oktz-core`.

### Non-Goals
- Tidak menerjemahkan pesan error internal dari library/scraper upstream pihak ketiga (`wacore`, API eksternal, JSON respons API) kecuali pesan pembungkus milik bot.
- Tidak menerjemahkan dataset kuis `data/*.json` (24 file, ~2,2 MB — tebak kata/lirik/caklontong Indonesia); hanya UI/prompt/header plugin kuis yang diterjemahkan agar RAM/ukuran binary tetap hemat dan pencocokan jawaban puzzle tidak rusak. (Bank frasa statis pendek di Rust seperti `fun/tod`, `fun/dare`, `fun/truth` tetap masuk katalog `plugins/fun.json`).
- Tidak menerjemahkan isi respons AI (LLM prompt/output) atau konten scraping dinamis.
- Tidak mengubah `#[plugin(...)]` macro signature di `oktz-plugin-macros` (atribut tetap sumber `id` compile-time).
- Tidak menambah dependency eksternal baru di `Cargo.toml` mana pun (tetap hemat RAM/compile-time untuk panel Pterodactyl).
- Tidak mengubah penanda startup Pterodactyl `ui::PENANDA_ONLINE` (`"oktz bot online"`).
- Tidak menambah mekanisme plural/gender ICU di iterasi ini.

### Anti-Goals
- **Jangan merusak kompatibilitas test ID lama:** `Ctx::default()` dan `DEFAULT_LANG` tetap `"id"`.
- **Jangan membocorkan/mengalokasikan string baru berulang kali** di hot-path (`Box::leak` dilarang; lookup dinamis `meta.*` harus memakai `&str` tanpa mengubah `&'static str` atau membuat `Arc<str>` baru selain yang sudah ada di `Catalog`).
- **Jangan memecah log tracing menjadi bahasa per-grup:** log server bersifat global dan harus deterministik mengikuti `OKTZ_LANG`.

## Constraints

1. **Runtime & Resource:** Panel Pterodactyl (Linux x86_64 statis, RAM/CPU terbatas). Cache LRU i18n tetap memakai `Arc<str>` zero-copy clone; binary size dijaga wajar.
2. **No new dependencies:** Hanya `std`, `serde_json`, `tracing`, dan crate workspace yang sudah ada.
3. **Code rules (`AGENTS.md`):** Tanpa `unwrap()`/`expect()` di jalur produksi; `cargo fmt` & `cargo clippy --release --all-targets` bersih; identitas commit `OktzO <oktznih@outlook.com>`.
4. **Pterodactyl online marker:** `ui::PENANDA_ONLINE` (`"oktz bot online"`) tidak boleh diterjemahkan karena Wings mencocokkan string literal tersebut sebagai regex.
5. **Precedence override operator:** `config.error_template` (`ERROR_TEMPLATE`) dan `MessagesOverride` (`OKTZ_MESSAGES_JSON` / `config.json`) hanya berlaku saat bahasa efektif chat sama dengan bahasa global `OKTZ_LANG` (`lang == config.lang`). Jika grup memilih bahasa berbeda lewat `.lang`, grup memakai katalog bahasa pilihannya secara utuh agar tidak tertimpa teks override berbahasa lain. (`%time%` tetap didukung pada override cooldown).

## Approaches

Dua pendekatan dipertimbangkan untuk urutan dan cakupan kerja:

1. **Opsi A — Sistem + Log + Menu Dulu, Lalu Plugin per Batch Kategori (Dipilih)**
   - **Cara kerja:** Meratakan dulu seluruh lapisan infrastruktur & permukaan utama (modularisasi `locales/`, lookup dinamis `meta.*`, penyatuan `error_template`, i18n `router` + `pipeline` + `pesan_grup`, i18n console/error log `ui.rs`/`tracing` mengikuti `OKTZ_LANG`, dan i18n penuh `menu`/`allmenu`/`menucat`), baru kemudian memigrasikan badan 886 plugin per batch kategori.
   - **Trade-off:** Setiap komponen sistem langsung 100% EN begitu fase pertama selesai tanpa menunggu 886 file plugin selesai dimigrasi; batch plugin bisa direview dan dirilis bertahap. Memerlukan penyesuaian beberapa assertion log di unit test jika ada yang menguji string log dengan bahasa non-default (tetapi default tetap `id` sehingga test lama aman).

2. **Opsi B — Pesan WA + Menu + Plugin Saja (Log Tetap ID)**
   - **Cara kerja:** Membiarkan `ui.rs`, `src/main.rs`, dan `tracing::error!/warn!` tetap hardcoded Indonesia, hanya menerjemahkan output ke user WhatsApp.
   - **Trade-off:** Diff sedikit lebih kecil di `oktz-wa`/`main.rs`, tetapi tidak memenuhi kebutuhan `errorlog` berbahasa EN di console/panel saat `OKTZ_LANG=en`.

User memilih **Opsi A**.

## Architecture & Design

### 1. Modularisasi Katalog (`locales/` & `lib/oktz-core/i18n.rs`)

Struktur direktori `locales/`:
```text
locales/
  id/
    sys.json        # isi dari locales/id.json saat ini (sys.*)
    log.json        # log.* (ui.rs, main.rs, bot, pairing, pipeline tracing)
    router.json     # router.* (group protection gpMsg, groupMode denied, duration units)
    pipeline.json   # pipeline.* (antispam, levelup, sewa, bot_joined, welcome/goodbye)
    menu.json       # menu.* (menu, allmenu, menucat: greeting, weather, headers, buttons)
    meta.json       # meta.<plugin>.{description,usage,example}
    plugins/        # per kategori: main.json, group.json, owner.json, ...
  en/
    sys.json
    log.json
    router.json
    pipeline.json
    menu.json
    meta.json
    plugins/
```

Catatan kompatibilitas:
- `locales/id.json` dan `locales/en.json` lama dipindahkan/dikonsolidasi ke `locales/{id,en}/sys.json` (atau dipertahankan sinkron selama transisi; keputusan desain: pindahkan menjadi `locales/{id,en}/sys.json` agar tidak ada dua sumber kebenaran).
- `i18n.rs` menyediakan `EMBEDDED_ID: &[(&str, &str)]` dan `EMBEDDED_EN: &[(&str, &str)]` berisi tuple `(module_name, include_str!(...))`.
- Saat `load(code)` dipanggil:
  - Untuk `id`/`en`: parse tiap slice modul dan gabungkan ke satu `Catalog { map }`. Jika ada key duplikat antar modul saat build/test, unit test parity menolaknya.
  - Untuk bahasa eksternal di `OKTZ_LOCALE_DIR`: dukung baik file tunggal `<code>.json` maupun direktori `<code>/*.json` (+ `<code>/plugins/*.json`), digabung berurutan. `available()` dan `is_available()` mengenali keduanya.

### 2. API Lookup di `lib/oktz-core/i18n.rs`

- Pertahankan `pub fn text(lang: &str, key: &'static str) -> Arc<str>` untuk key statis (zero-overhead, warn sekali per missing key).
- Tambah `pub fn try_text(lang: &str, key: &str) -> Option<Arc<str>>` untuk key dinamis seperti `meta.<plugin>.description`:
  - Urutan fallback: `lang` → `"en"` → `"id"` → `None` (tanpa memasukkan key dinamis ke `HashSet<&'static str>`, tanpa `Box::leak`, dan tanpa log warning kalau plugin memang belum punya entry `meta.*` — pemanggil langsung memakai nilai compile-time `PluginMeta`).
- Tambah helper untuk log global:
  - `pub fn log_text(key: &'static str) -> Arc<str>` → `text(&default_lang(), key)`.
  - `pub fn log_fill(key: &'static str, vars: &[(&str, &str)]) -> String` → `fill(&log_text(key), vars)`.
- Organisasi key di `lib/oktz-core/i18n.rs` (atau submodul `lib/oktz-core/i18n_keys/*.rs`):
  - `keys::sys::*` (re-export `SYS_*` lama di `keys::*` agar tidak memutus pemanggil yang ada),
  - `keys::log::*`, `keys::router::*`, `keys::pipeline::*`, `keys::menu::*`, dan modul per kategori plugin.

### 3. Penyatuan Error Template (`templateerror`)

- `plugin/src/common.rs::error_template(ctx: &Ctx) -> String` tetap menjadi satu-satunya implementasi produksi: memakai `ctx.config().error_template` hanya jika tidak kosong **dan** `ctx.lang() == ctx.config().lang`; selain itu memakai `ctx.tr(keys::SYS_ERROR_TEMPLATE)` lalu `fill` `{prefix}`, `{command}`, `{pushName}`.
- Jalur error di `lib/oktz-wa/pipeline.rs` (`kirim_pesan_error`) memakai aturan yang sama (`lang == self.plugin_src.config.lang`).
- 6 file plugin yang masih punya `error_template` lokal atau memanggil `error_template_bawaan`:
  - `plugin/src/canvas/pakustad.rs`, `plugin/src/canvas/watercolortext.rs`, `plugin/src/canvas/fakedana.rs`, `plugin/src/download/alightmotion.rs`, `plugin/src/fun/tod.rs`, `plugin/src/game/wwkill.rs` → diubah memakai `crate::common::error_template(&ctx)`.
- `common::error_template_bawaan(prefix, command)` diubah agar menerima atau hanya dipakai di `#[cfg(test)]` (atau diparameterisasi `error_template_lang(lang, prefix, command)` dengan wrapper default `id` untuk test lama).

### 4. Error Log & Console UI (`errorlog`)

- **Cakupan:**
  - `lib/oktz-wa/ui.rs`: status kirim (`Terkirim →` / `Gagal →`) memakai `log.status_sent` / `log.status_failed` via `i18n::log_fill`. Catatan: `baris_status` & `ui::sistem` tetap memanggil `observability::redaksi_log`.
  - `src/main.rs`, `lib/oktz-wa/bot.rs`, `lib/oktz-wa/pairing_run.rs`, `lib/oktz-wa/jadibot.rs`, `lib/oktz-wa/pipeline.rs`, `lib/oktz-router/lib.rs`: seluruh pesan `ui::sistem(...)`, CLI `println!/eprintln!`, pesan error `Result<_, String>` yang tampil ke operator, serta `tracing::error!` / `tracing::warn!` / `tracing::info!` dipindahkan ke key `log.*` menggunakan `i18n::log_text` / `i18n::log_fill`.
- **Invariants:**
  - `ui::PENANDA_ONLINE` (`"oktz bot online"`) tetap literal polos tanpa i18n.
  - Field terstruktur tracing (`error = %e`, `chat = %chat`, `plugin = %plugin`, dst.) dipertahankan persis; hanya message string-nya yang diambil dari `i18n::log_text(...)`.

### 5. Router & Pipeline (Group Protection, Mode, Antispam, Level-up, Welcome/Goodbye)

- **`lib/oktz-router/lib.rs`:**
  - `RouterContext` menyediakan `fn global_messages(&self) -> Option<&Messages>` (default `None`); `StoreContext` mengembalikan `Some(&self.plugin_src.config.messages)`. Di `Router::route()`: jika `chat_lang == self.ctx.global_lang()` dan `global_messages()` ada, pakai itu (menjaga `MessagesOverride`); selain itu pakai `Messages::for_lang(&chat_lang)`.
  - Panic/spawn error reply (`"❌ Plugin error, coba lagi nanti."`) → `i18n::text(&self.ctx.lang_for(&caller.chat), keys::SYS_PLUGIN_ERROR)`.
  - `group_mode_denied_message`: tambah `group_mode_denied_message_lang(lang, mode, category, prefix, command)` memakai key `router.group_mode_denied`; wrapper lama memanggil dengan `DEFAULT_LANG`.
- **`lib/oktz-router/mode.rs`:**
  - `format_afk_duration_lang(lang, ms)` memakai unit waktu dari katalog (`router.unit_day`, `router.unit_hour`, `router.unit_minute`, `router.unit_second`); `format_afk_duration(ms)` memanggil varian `DEFAULT_LANG`.
- **`lib/oktz-router/group.rs`:**
  - `GateEnv` mendapat `pub lang: String` (default `""` → `DEFAULT_LANG`).
  - Ke-20 pesan `gpMsg` (`NOT_ADMIN`, `ANTILINK`, `ANTILINK_KICK`, `ANTILINK_GC`, `ANTILINK_GC_KICK`, `ANTILINK_ALL`, `ANTILINK_ALL_KICK`, `ANTIHIDETAG`, `ANTIDOCUMENT`, `ANTIMEDIA`, `ANTISTICKER`, `ANTIBOT`, `ANTIJUDOL`, `ANTIJUDOL_KICK`, `ANTIPHISING`, `ANTIPHISING_KICK`, `ANTICUSTOM`, `ANTICUSTOM_KICK`, `ANTISWGC`, `ANTITAGSW`) dipindah ke `locales/{id,en}/router.json` dan diisi via `i18n::fill`. Konstanta lama tetap boleh ada di `#[cfg(test)]` atau helper `DEFAULT_LANG`.
- **`lib/oktz-wa/pipeline.rs` & `lib/oktz-wa/pesan_grup.rs`:**
  - `pipeline.rs` mengisi `GateEnv.lang = self.ctx.lang_for(&caller.chat)`.
  - `execute_group_spam`, `maybe_level_up`, `sewa_penolakan`, `salam_bot_bergabung` mengambil template dari `pipeline.*` sesuai `lang_for(&chat)`.
  - `pesan_grup.rs`: tambah `salam_lang`, `welcome_lang`, `goodbye_lang` (greetings, quotes, headers, label tanggal/hari/deskripsi/member) dari `pipeline.*`; `salam`/`welcome`/`goodbye` lama mendelegasikan ke `DEFAULT_LANG`.

### 6. Menu & Metadata Plugin (`menu`, `allmenu`, `menucat`, `meta.*`)

- **`plugin/src/main/{menu,allmenu,menucat}.rs`:**
  - Memindahkan seluruh literal UI ke `locales/{id,en}/menu.json`:
    - Sapaan waktu (`sapa_lang(ctx)`), unit durasi (`uptime`, `runtime`, `runtime_pendek`), nama role (`Owner`, `Premium`, `User`), status registrasi (`Sudah`/`Belum`), status limit (`∞ Unlimited`),
    - Kondisi cuaca (`CUACA_KODE` & `"Cuaca tidak tersedia"`),
    - Seluruh template body, header, footer, judul section/list, dan label tombol di semua varian (`menu` varian 1..8 + teks polos, `allmenu`, `menucat`).
- **`plugin/src/common.rs`:**
  - Tambah `format_duration_lang(lang, ms)` (dan `format_duration_ctx(ctx, ms)`), `format_duration(ms)` mendelegasikan ke `DEFAULT_LANG`.
- **Metadata `meta.*`:**
  - Tambah `Ctx::meta_description(&self, meta: &PluginMeta) -> String`, `Ctx::meta_usage(&self, meta: &PluginMeta) -> String`, `Ctx::meta_example(&self, meta: &PluginMeta) -> String` di `lib/oktz-plugin-api/registry.rs`:
    - Jika `self.lang() == "id"`, kembalikan `&meta.<field>` langsung (nol overhead).
    - Jika bahasa lain, lookup `i18n::try_text(&self.lang(), &format!("meta.{}.{}", meta.name, field))` dengan fallback ke `&meta.<field>`.
  - Renderer menu/help (`menucat`, `help`, `listcmd`, dll.) memakai method ini.
  - `locales/en/meta.json` diisi terjemahan EN untuk seluruh plugin aktif (800+ entri), sementara `locales/id/meta.json` opsional/kosong karena `id` membaca langsung dari `PluginMeta` (atau diekspor oleh helper agar parity test tahu daftar plugin).

### 7. Migrasi Badan 886 Plugin per Batch Kategori

Setelah komponen 1–6 selesai dan teruji:
- Migrasi dilakukan per kategori di `plugin/src/<kategori>/*.rs` dengan pola seragam:
  - String statis → `ctx.tr(keys::<CAT>_<KEY>)`
  - String ber-variabel → `i18n::fill(&ctx.tr(keys::<CAT>_<KEY>), &[...])`
  - Helper bersama (seperti `help(prefix)`, `format_hasil(...)`) menerima `&Ctx` atau `lang: &str`.
- Prioritas batch kategori:
  1. `main`, `group`, `utility`, `owner`, `user`
  2. `tools`, `download`, `search`, `sticker`, `media`, `ai`, `info`
  3. `fun`, `game`, `games`, `rpg`, `clan`
  4. `canvas`, `ephoto`, `anime`, `asupan`, `cek`, `islamic`, `religi`, `primbon`, `nsfw`, `random`, `stalker`, `tts`
  5. `panel`, `vps`, `store`, `jpm`, `pushkontak`
- Setiap batch wajib lolos: `cargo fmt`, `cargo clippy --release --all-targets`, test kategori + test EN baru, dan test parity `oktz-core`.

### 8. Parity & Regression Testing

Unit test di `lib/oktz-core/i18n.rs`:
- **No duplicate keys:** Tidak ada key ganda antar file modul di `id` maupun `en`.
- **Key parity (`id` ↔ `en`):** Setiap key di `id` (kecuali allowlist test seperti `sys.test_id_only`) wajib ada di `en`, dan sebaliknya.
- **Placeholder parity:** Himpunan `{placeholder}` tiap key di `en` harus identik dengan `id`.
- **Fallback & cache eviction:** Memverifikasi direktori modular eksternal (`OKTZ_LOCALE_DIR/<code>/*.json`) tetap berfungsi bersama file tunggal `<code>.json`.

## What's Left to the Builder (Implementation Plan Scope)

- Penamaan persis key di dalam masing-masing modul `log.*`, `router.*`, `pipeline.*`, `menu.*`, dan `<plugin>.*` mengikuti konvensi `<namespace>.<konteks>` yang konsisten.
- Pemecahan langkah eksekusi menjadi task-task terurut (Fase A: modularisasi `i18n.rs` + parity test + `locales/` split; Fase B: `error_template` + `errorlog`; Fase C: `router` + `pipeline` + `pesan_grup`; Fase D: `menu`/`allmenu`/`menucat` + `meta.*`; Fase E: batch migrasi 34 kategori plugin) akan disusun di implementation plan setelah dokumen desain ini disetujui.
