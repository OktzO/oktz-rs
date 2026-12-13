# i18n Full Rollout (Fase A–D: Modular Catalog, Error Template, Error Log, Router/Pipeline, Menu & Meta) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Meratakan sistem i18n secara modular agar seluruh lapisan sistem (`error_template`, console/error log, router, pipeline, welcome/goodbye, dan seluruh varian menu + metadata plugin) berjalan penuh dengan bahasa `en` maupun `id` tanpa hardcode teks Indonesia.

**Architecture:** Katalog dipecah per domain di `locales/{id,en}/{sys,log,router,pipeline,menu,meta}.json` lalu digabung saat load ke satu `Catalog` per bahasa di cache LRU `oktz-core::i18n`. Lookup statis memakai `text(lang, &'static str)` / `log_text(key)`, sedangkan lookup dinamis `meta.<plugin>.*` memakai `try_text(lang, &str)` tanpa alokasi bocor (`Box::leak`). Override operator (`ERROR_TEMPLATE`, `OKTZ_MESSAGES_JSON`) hanya diterapkan saat bahasa chat sama dengan bahasa global `OKTZ_LANG`.

**Tech Stack:** Rust 2024, `serde_json` (sudah ada), `tracing`, `owo-colors`. Tanpa dependency baru.

**Spec:** `docs/superpowers/specs/2026-12-13-i18n-full-rollout-design.md`

## Global Constraints

- Tanpa dependency baru di `Cargo.toml` mana pun.
- `DEFAULT_LANG` tetap `"id"`; `Ctx::default()` dan test lama yang meng-assert teks Indonesia harus tetap hijau.
- Tanpa `unwrap()`/`expect()` di jalur produksi (`#[cfg(test)]` boleh).
- `ui::PENANDA_ONLINE` (`"oktz bot online"`) tidak boleh diterjemahkan.
- `ERROR_TEMPLATE` dan `MessagesOverride` hanya menang jika bahasa efektif chat sama dengan bahasa global (`normalize_lang(&config.lang)`).
- Identitas commit wajib `OktzO <oktznih@outlook.com>`.
- Wajib lulus `cargo fmt --all` dan `cargo clippy --release --all-targets`.
- Fase E (migrasi badan 886 plugin di 34 kategori) dikerjakan terpisah per batch setelah plan ini selesai dan diverifikasi.

## Review Focus

1. File bahasa eksternal tunggal (`OKTZ_LOCALE_DIR/ja.json`) dan direktori modular (`OKTZ_LOCALE_DIR/ja/*.json`) keduanya harus terbaca oleh `available()`, `is_available()`, `is_loadable()`, dan `text()` tanpa panik atau path traversal.
2. Key duplikat antar modul di dalam satu bahasa (`id` atau `en`) atau ketidakcocokan `{placeholder}` antar bahasa harus gagal langsung di unit test parity `oktz-core::i18n`.
3. Grup dengan `.lang en` saat `OKTZ_LANG=id` + `ERROR_TEMPLATE`/`OKTZ_MESSAGES_JSON` terisi tetap menerima error template dan pesan permission berbahasa Inggris, bukan tertimpa override Indonesia.
4. `Ctx::meta_description` / `meta_usage` / `meta_example` saat key `meta.<plugin>.*` belum tersedia atau bahasa `"id"` harus mengembalikan teks `PluginMeta` tanpa warning spam atau `Box::leak`.
5. `ui::baris_status` & `src/main.rs` dengan `OKTZ_LANG=en` mencetak status/error log berbahasa Inggris sambil tetap meredaksi nomor/token dan mempertahankan string literal `"oktz bot online"`.

---

### Task 1: Modularisasi `locales/` & `oktz-core::i18n` (`try_text`, `log_text`, `log_fill`, parity tests)

**Files:**
- Create: `locales/id/sys.json`, `locales/en/sys.json` (dipindahkan dari `locales/id.json` & `locales/en.json`), `locales/id/log.json`, `locales/en/log.json`, `locales/id/router.json`, `locales/en/router.json`, `locales/id/pipeline.json`, `locales/en/pipeline.json`, `locales/id/menu.json`, `locales/en/menu.json`, `locales/id/meta.json`, `locales/en/meta.json`
- Delete: `locales/id.json`, `locales/en.json`
- Modify: `lib/oktz-core/i18n.rs`

**Interfaces:**
- Consumes: `serde_json`, `std::fs`, `crate::env::Env`.
- Produces:
```rust
pub mod keys {
    pub mod sys { /* SYS_* + SYS_PLUGIN_ERROR */ }
    pub mod log { /* LOG_* */ }
    pub mod router { /* ROUTER_* */ }
    pub mod pipeline { /* PIPELINE_* */ }
    pub mod menu { /* MENU_* */ }
    pub use sys::*;
}
pub fn try_text(lang: &str, key: &str) -> Option<Arc<str>>;
pub fn log_text(key: &'static str) -> Arc<str>;
pub fn log_fill(key: &'static str, vars: &[(&str, &str)]) -> String;
```

- [ ] **Step 1: Tulis unit test yang gagal di `lib/oktz-core/i18n.rs`**

Tambahkan test di `lib/oktz-core/i18n.rs::tests`:
```rust
#[test]
fn try_text_returns_none_for_missing_dynamic_key_without_warning() {
    let _g = serial();
    assert!(try_text("en", "meta.__tidak_ada__.description").is_none());
}

#[test]
fn external_modular_locale_directory_loads_and_merges() {
    let _g = serial();
    // temp dir berisi fr/sys.json dan fr/extra.json, set OKTZ_LOCALE_DIR sementara
    // assert is_available("fr"), is_loadable("fr"), text("fr", keys::SYS_SUCCESS)
}

#[test]
fn id_and_en_embedded_modules_have_no_duplicates_and_full_parity() {
    // Parse setiap modul id dan en: pastikan tidak ada key ganda antar modul
    // dalam satu bahasa, setiap key id (kecuali sys.test_id_only) ada di en,
    // setiap key en ada di id, dan placeholders(&id_val) == placeholders(&en_val).
}
```

- [ ] **Step 2: Jalankan test untuk verifikasi gagal**

Run: `cargo test -p oktz-core i18n::tests -q`
Expected: FAIL (`try_text` belum ada, struktur modular belum ada).

- [ ] **Step 3: Pecah `locales/{id,en}.json` ke `locales/{id,en}/sys.json` + buat file modul awal `{log,router,pipeline,menu,meta}.json` kosong `{}` (selain `sys.json`) dan implementasi loader modular di `lib/oktz-core/i18n.rs`**

- Pindahkan isi `locales/id.json` ke `locales/id/sys.json` dan `locales/en.json` ke `locales/en/sys.json`; tambah `sys.plugin_error` di keduanya (`"❌ Plugin error, coba lagi nanti."` / `"❌ Plugin error, please try again later."`).
- Ganti `EMBEDDED` di `lib/oktz-core/i18n.rs` menjadi `EMBEDDED_ID: &[(&str, &str)]` dan `EMBEDDED_EN: &[(&str, &str)]` dengan `include_str!` untuk `sys.json`, `log.json`, `router.json`, `pipeline.json`, `menu.json`, `meta.json`.
- Update `available()`, `is_known()`, `load(code)`:
  - `id`/`en`: parse dan gabungkan semua slice di `EMBEDDED_ID` / `EMBEDDED_EN`.
  - Bahasa non-embedded di `lang_dir()`: dukung baik file `<code>.json` maupun folder `<code>/*.json` (+ `<code>/plugins/*.json`), gabungkan ke satu `Catalog`.
- Implementasi `try_text(lang: &str, key: &str) -> Option<Arc<str>>` (rantai `lang` → `"en"` → `"id"` → `None`), `log_text(key: &'static str) -> Arc<str>`, `log_fill(key: &'static str, vars: &[(&str, &str)]) -> String`.
- Tambah `keys::SYS_PLUGIN_ERROR` dan submodul `keys::{sys,log,router,pipeline,menu}` (tetap re-export `sys::*` di `keys::*`).

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-core i18n -q`
Expected: PASS seluruh test lama + 3 test baru.

- [ ] **Step 5: Commit**

```bash
git add locales/ lib/oktz-core/i18n.rs
git commit -m "feat(i18n): modularisasi katalog locales per domain dan try_text"
```

---

### Task 2: Penyatuan `error_template` & Precedence Override Operator

**Files:**
- Modify: `plugin/src/common.rs:940-988, 5306-5349`
- Modify: `lib/oktz-wa/pipeline.rs:6385-6399`
- Modify: `plugin/src/canvas/pakustad.rs`, `plugin/src/canvas/watercolortext.rs`, `plugin/src/canvas/fakedana.rs`, `plugin/src/download/alightmotion.rs`, `plugin/src/fun/tod.rs`, `plugin/src/game/wwkill.rs`

**Interfaces:**
- Consumes: `oktz_core::i18n::{normalize_lang, keys::SYS_ERROR_TEMPLATE, fill}`, `Ctx::lang()`, `Ctx::tr()`.
- Produces:
```rust
// plugin/src/common.rs
pub(crate) fn error_template(ctx: &oktz_plugin_api::Ctx) -> String
```

- [ ] **Step 1: Tulis unit test yang gagal di `plugin/src/common.rs::tests_error_template` & `lib/oktz-wa/pipeline.rs`**

```rust
// Di plugin/src/common.rs::tests_error_template:
#[test]
fn group_lang_overrides_global_error_template_when_different() {
    let mut c = ctx(".", "ping", "Zann");
    c.config = std::sync::Arc::new(oktz_plugin_api::config::Runtime {
        lang: "id".into(),
        error_template: "ERR ID {prefix}{command}".into(),
        ..Default::default()
    });
    c.group_data = serde_json::json!({"lang": "en"});
    let out = error_template(&c);
    assert!(!out.starts_with("ERR ID"), "grup EN tidak boleh tertimpa override ID: {out}");
    assert!(out.contains("hit a problem"), "{out}");
}
```
Dan tambahkan test di `pakustad.rs`, `watercolortext.rs`, `fakedana.rs`, `alightmotion.rs`, `tod.rs`, `wwkill.rs` (atau pastikan pakai `ctx.group_data = json!({"lang": "en"})`) bahwa output EN memakai `SYS_ERROR_TEMPLATE` bahasa Inggris.

- [ ] **Step 2: Jalankan test untuk verifikasi gagal**

Run: `cargo test -p oktz-plugins group_lang_overrides_global_error_template -q`
Expected: FAIL (`config.error_template` masih menimpa grup EN).

- [ ] **Step 3: Perbarui `common::error_template`, `pipeline::kirim_pesan_error`, dan hapus 6 duplikasi lokal**

- Di `plugin/src/common.rs::error_template`: pakai `ctx.config().error_template` hanya jika `!ctx.config().error_template.is_empty() && ctx.lang() == oktz_core::i18n::normalize_lang(&ctx.config().lang)`.
- Di `lib/oktz-wa/pipeline.rs:6386`: pakai aturan sama (`lang == oktz_core::i18n::normalize_lang(&self.plugin_src.config.lang)`).
- Di `pakustad.rs`, `watercolortext.rs`, `fakedana.rs`, `alightmotion.rs`, `tod.rs`, `wwkill.rs`: panggil `crate::common::error_template(&ctx)` di jalur handler; hapus fungsi `error_template` lokal (atau delegasikan di `#[cfg(test)]` jika test lama memanggil fungsi lokal dengan 2 argumen).

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-plugins tests_error_template pakustad watercolortext fakedana alightmotion tod wwkill -q && cargo test -p oktz-wa error_template -q`
Expected: PASS semua.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/common.rs lib/oktz-wa/pipeline.rs plugin/src/canvas/pakustad.rs plugin/src/canvas/watercolortext.rs plugin/src/canvas/fakedana.rs plugin/src/download/alightmotion.rs plugin/src/fun/tod.rs plugin/src/game/wwkill.rs
git commit -m "fix(i18n): satukan error_template dan hormati bahasa grup atas override"
```

---

### Task 3: i18n Error Log & Console UI (`ui.rs`, `main.rs`, `bot.rs`, `pairing_run.rs`, `jadibot.rs`, `pipeline.rs`)

**Files:**
- Modify: `locales/id/log.json`, `locales/en/log.json`
- Modify: `lib/oktz-core/i18n.rs` (konstanta `keys::log::*`)
- Modify: `lib/oktz-wa/ui.rs`
- Modify: `src/main.rs`
- Modify: `lib/oktz-wa/bot.rs`, `lib/oktz-wa/pairing_run.rs`, `lib/oktz-wa/jadibot.rs`, `lib/oktz-wa/pipeline.rs`, `lib/oktz-wa/sock_client.rs`

**Interfaces:**
- Consumes: `oktz_core::i18n::{log_text, log_fill, keys::log::*}`.
- Produces: Semua `ui::sistem`, `baris_status`, `println!/eprintln!` CLI, dan `tracing::error!/warn!/info!` berbahasa `OKTZ_LANG`; `ui::PENANDA_ONLINE` tetap `"oktz bot online"`.

- [ ] **Step 1: Tulis test yang gagal di `lib/oktz-wa/ui.rs`**

```rust
#[test]
fn baris_status_uses_lang_argument_for_sent_and_failed() {
    let ok = format_status_lang("en", contoh_ts(), true, "siti", 12.5, None, false);
    assert!(ok.contains("Sent → siti"), "{ok}");
    let fail = format_status_lang("en", contoh_ts(), false, "siti", 5.0, Some("timeout"), false);
    assert!(fail.contains("Failed → siti"), "{fail}");
    assert_eq!(PENANDA_ONLINE, "oktz bot online");
}
```

- [ ] **Step 2: Jalankan test untuk verifikasi gagal**

Run: `cargo test -p oktz-wa ui::tests -q`
Expected: FAIL (`format_status_lang` belum ada).

- [ ] **Step 3: Isi `locales/{id,en}/log.json`, tambah `keys::log::*`, dan migrasikan log/UI**

- Tambahkan key `log.*` di `locales/id/log.json` (nilai persis teks Indonesia saat ini) dan terjemahan EN di `locales/en/log.json`.
- Di `lib/oktz-wa/ui.rs`: buat `format_status_lang(lang, ...)` memakai `i18n::fill(&i18n::text(lang, keys::log::STATUS_SENT | STATUS_FAILED), ...)`; `format_status` memanggil dengan `i18n::default_lang()`.
- Migrasikan pesan `ui::sistem`, error `hasil_keluar_bot`, pesan CLI `src/main.rs`, serta `tracing::error!`/`tracing::warn!`/`tracing::info!` di `src/main.rs`, `bot.rs`, `pairing_run.rs`, `jadibot.rs`, `pipeline.rs`, `sock_client.rs` ke `i18n::log_text` / `i18n::log_fill` sambil mempertahankan seluruh field tracing terstruktur (`error = %e`, `chat = %chat`, dll.).

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-core i18n -q && cargo test -p oktz-wa ui::tests -q && cargo test --bin oktz -q`
Expected: PASS semua (`OKTZ_LANG` default `id` menjaga test lama hijau, parity test `id`↔`en` hijau).

- [ ] **Step 5: Commit**

```bash
git add locales/ lib/oktz-core/i18n.rs lib/oktz-wa/ui.rs src/main.rs lib/oktz-wa/bot.rs lib/oktz-wa/pairing_run.rs lib/oktz-wa/jadibot.rs lib/oktz-wa/pipeline.rs lib/oktz-wa/sock_client.rs
git commit -m "feat(i18n): lokalisasi console ui dan error log mengikuti OKTZ_LANG"
```

---

### Task 4: Router (`lib.rs`, `mode.rs`, `group.rs`) & Override `MessagesOverride`

**Files:**
- Modify: `locales/id/router.json`, `locales/en/router.json`
- Modify: `lib/oktz-core/i18n.rs` (konstanta `keys::router::*`)
- Modify: `lib/oktz-router/lib.rs`, `lib/oktz-router/mode.rs`, `lib/oktz-router/group.rs`
- Modify: `lib/oktz-wa/pipeline.rs` (`StoreContext` trait impl & `GateEnv.lang` + `afk_text_lang` durasi)

**Interfaces:**
- Consumes: `oktz_core::i18n`, `oktz_core::config::Messages`.
- Produces:
```rust
// lib/oktz-router/lib.rs
pub trait RouterContext {
    // ...existing...
    fn global_lang(&self) -> String { oktz_core::i18n::default_lang() }
    fn global_messages(&self) -> Option<&Messages> { None }
}
// lib/oktz-router/mode.rs
pub fn format_afk_duration_lang(lang: &str, ms: i64) -> String;
pub fn group_mode_denied_message_lang(lang: &str, mode: &GroupBotMode, category: &str, prefix: &str, command: &str) -> String;
// lib/oktz-router/group.rs
pub struct GateEnv { /* + pub lang: String */ }
```

- [ ] **Step 1: Tulis unit test yang gagal di `lib/oktz-router/{lib,mode,group}.rs`**

- `lib.rs`:
  1. `panic_plugin_uses_group_language_plugin_error`: grup `lang = "en"`, plugin panik → reply mengandung `"Plugin error, please try again later."`.
  2. `global_messages_override_applies_only_to_matching_global_lang`: `global_lang = "id"`, `global_messages.owner_only = "CUSTOM ID"`, grup `id` dapat `"CUSTOM ID"`, grup `en` tetap dapat teks EN katalog.
- `mode.rs`:
  1. `group_mode_denied_message_en_is_english`: assert mengandung `"COMMAND UNAVAILABLE"`, `"Contact a group admin"`.
  2. `format_afk_duration_en`: assert `1 day 2 hours`, `3 hours 4 minutes`, `5 minutes`, `6 seconds`.
- `group.rs`:
  1. `antilink_reply_in_english_when_env_lang_is_en`: `GateEnv { lang: "en".into(), .. }` → reply mengandung `"Message deleted."` dan bukan `"Pesan dihapus."`.

- [ ] **Step 2: Jalankan test untuk verifikasi gagal**

Run: `cargo test -p oktz-router -q`
Expected: FAIL pada 5 test baru.

- [ ] **Step 3: Implementasi di `locales/{id,en}/router.json`, `i18n.rs`, `oktz-router`, dan `pipeline.rs`**

- Isi `locales/{id,en}/router.json` untuk: 20 pesan `gpMsg` (`router.gp.*`), `router.group_mode_denied`, dan unit durasi `router.unit.{day,hour,minute,second}` (atau pakai `{n}` plural-neutral sesuai pola spec).
- `lib/oktz-router/lib.rs`:
  - `Router::route()`: pilih `global_messages` bila `chat_lang == self.ctx.global_lang()`, selain itu `Messages::for_lang(&chat_lang)`.
  - `DeniedGroupMode`: pakai `group_mode_denied_message_lang(&self.ctx.lang_for(&caller.chat), ...)`.
  - Panic/spawn error: pakai `i18n::text(&self.ctx.lang_for(&caller.chat), keys::SYS_PLUGIN_ERROR)`.
- `lib/oktz-router/mode.rs`: tambah `format_afk_duration_lang` & `group_mode_denied_message_lang`; fungsi lama delegasi ke `DEFAULT_LANG`.
- `lib/oktz-router/group.rs`: tambah `pub lang: String` di `GateEnv`, ganti pemakaian `const NOT_ADMIN..ANTITAGSW` di gate dengan helper `gp_msg(&input.env.lang, key, vars)` (konstanta lama dipertahankan di `#[cfg(test)]` jika dipakai test lama).
- `lib/oktz-wa/pipeline.rs`: isi `StoreContext::global_lang` & `global_messages` (mengambil dari `self.plugin_src.config`), isi `GateEnv.lang = self.ctx.lang_for(&caller.chat)`, dan pakai `format_afk_duration_lang(lang, elapsed_ms)` di `afk_text_lang`.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-core i18n -q && cargo test -p oktz-router -q && cargo test -p oktz-wa -q`
Expected: PASS semua.

- [ ] **Step 5: Commit**

```bash
git add locales/ lib/oktz-core/i18n.rs lib/oktz-router/ lib/oktz-wa/pipeline.rs
git commit -m "feat(router): i18n proteksi grup, mode, panic reply, dan override messages"
```

---

### Task 5: Pipeline Grup Messages & Welcome/Goodbye (`pipeline.rs` + `pesan_grup.rs`)

**Files:**
- Modify: `locales/id/pipeline.json`, `locales/en/pipeline.json`
- Modify: `lib/oktz-core/i18n.rs` (konstanta `keys::pipeline::*`)
- Modify: `lib/oktz-wa/pesan_grup.rs`, `lib/oktz-wa/pipeline.rs`

**Interfaces:**
- Consumes: `oktz_core::i18n::{text, fill, keys::pipeline::*}`.
- Produces:
```rust
// lib/oktz-wa/pesan_grup.rs
pub fn salam_lang(lang: &str, jam: u32) -> String;
pub fn welcome_lang(lang: &str, custom: Option<&str>, k: &KonteksPesan<'_>, acak: u64) -> String;
pub fn goodbye_lang(lang: &str, custom: Option<&str>, k: &KonteksPesan<'_>, acak: u64) -> String;
```

- [ ] **Step 1: Tulis unit test yang gagal di `lib/oktz-wa/pesan_grup.rs` & `lib/oktz-wa/pipeline.rs`**

- `pesan_grup.rs`:
  1. `welcome_and_goodbye_en_translate_greeting_header_quote_and_labels`: `welcome_lang("en", None, &k, 0)` dan `goodbye_lang("en", None, &k, 0)` mengandung bahasa Inggris dan tidak mengandung `"Selamat"`, `"Tanggal"`, `"Anggota"`.
  2. `salam_lang_en`: jam 7 → `"Good Morning 🌅"`, jam 12 → `"Good Afternoon ☀️"`, jam 16 → `"Good Evening 🌇"`, jam 22 → `"Good Night 🌙"`.
- `pipeline.rs`:
  1. `antispam_levelup_sewa_and_join_use_group_language`: test unit untuk formatter/helper `antispam`, `levelup`, `sewa_penolakan`, dan `salam_bot_bergabung` dengan grup `lang = "en"`.

- [ ] **Step 2: Jalankan test untuk verifikasi gagal**

Run: `cargo test -p oktz-wa pesan_grup -q`
Expected: FAIL (`welcome_lang`, `salam_lang` belum ada).

- [ ] **Step 3: Isi `locales/{id,en}/pipeline.json` dan implementasi `pesan_grup.rs` + `pipeline.rs`**

- Pindahkan seluruh teks `antispam` (`warn`, `max_warn`, `kick`, `not_admin`), `levelup`, `sewa_denied`, `bot_joined`, serta `salam`, `welcome` (7 greeting, 6 quote, 4 header, label), `goodbye` (7 farewell, 6 quote, 4 header, label), dan nama hari ke `locales/{id,en}/pipeline.json`.
- `pesan_grup.rs`: tambah `salam_lang`, `welcome_lang`, `goodbye_lang`; fungsi lama (`salam`, `welcome`, `goodbye`) mendelegasikan dengan `DEFAULT_LANG`.
- `pipeline.rs`: `execute_group_spam`, `maybe_level_up`, `sewa_penolakan`, `salam_bot_bergabung`, dan `tangani_update_grup` mengambil `lang = self.ctx.lang_for(&chat)` lalu memakai `i18n::text` / `i18n::fill` / `pesan_grup::{welcome_lang,goodbye_lang}`.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-core i18n -q && cargo test -p oktz-wa -q`
Expected: PASS semua.

- [ ] **Step 5: Commit**

```bash
git add locales/ lib/oktz-core/i18n.rs lib/oktz-wa/pesan_grup.rs lib/oktz-wa/pipeline.rs
git commit -m "feat(pipeline): i18n antispam, level-up, sewa, join, dan welcome/goodbye"
```

---

### Task 6: Menu System (`menu.rs`, `allmenu.rs`, `menucat.rs`, `common::format_duration`)

**Files:**
- Modify: `locales/id/menu.json`, `locales/en/menu.json`
- Modify: `lib/oktz-core/i18n.rs` (konstanta `keys::menu::*`)
- Modify: `plugin/src/common.rs` (`format_duration_lang`, `format_duration_ctx`)
- Modify: `plugin/src/main/menu.rs`, `plugin/src/main/allmenu.rs`, `plugin/src/main/menucat.rs`

**Interfaces:**
- Consumes: `Ctx::tr()`, `oktz_core::i18n::fill`.
- Produces: Semua varian `.menu` (teks polos, v1..v8, v16/rubby), `.allmenu`, dan `.menucat` mengikuti `ctx.lang()` (`id`/`en`/dll.).

- [ ] **Step 1: Tulis unit test yang gagal di `menu.rs`, `allmenu.rs`, `menucat.rs`, `common.rs`**

- `common.rs`: `format_duration_lang_en` (`1 day 2 hours`, `3 hours 4 minutes`, `5 minutes 6 seconds`, `7 seconds`).
- `menu.rs`: untuk setiap varian (default/teks, v1, v2, v3, v4, v5, v6, v7, v8, v16) dengan `group_data: json!({"lang": "en"})`, output tidak mengandung string Indonesia (`"Selamat Pagi"`, `"Selamat Siang"`, `"Selamat Sore"`, `"Selamat Malam"`, `"Sudah"`, `"Belum"`, `"Peraturan"`, `"Kembali Ke"`, `"Berikut adalah"`).
- `allmenu.rs`: dengan `group_data: json!({"lang": "en"})`, output memakai `"User Information"`, `"Bot Information"`, `"Bot Advantages"`, `"Back to Main Menu"`.
- `menucat.rs`: dengan `group_data: json!({"lang": "en"})`, cuaca fallback `"Weather unavailable"`, tombol `"📂 Back to Category List"`, `"🍅 Back to Main Menu"`.

- [ ] **Step 2: Jalankan test untuk verifikasi gagal**

Run: `cargo test -p oktz-plugins menu:: allmenu:: menucat:: -q`
Expected: FAIL pada test EN baru.

- [ ] **Step 3: Isi `locales/{id,en}/menu.json` & migrasikan `common.rs`, `menu.rs`, `allmenu.rs`, `menucat.rs`**

- Ekstrak semua literal UI di `menu.rs`, `allmenu.rs`, `menucat.rs` ke `locales/{id,en}/menu.json` (sapaan, unit waktu, label cuaca, role/status, header, body, footer, section title, button labels).
- Tambah `format_duration_lang(lang: &str, ms: i64)` & `format_duration_ctx(ctx: &Ctx, ms: i64)` di `plugin/src/common.rs`.
- Di `menu.rs`: perbarui `sapa`, `runtime`, `runtime_pendek`, `cuaca`, `build_menu_text`, `kutipan_kontak`, `varian_1`..`varian_8`, `varian_rubby` agar menerima `ctx` / menggunakan `ctx.tr(...)` + `i18n::fill(...)`.
- Di `allmenu.rs` dan `menucat.rs`: perbarui `sapa`, `CUACA_KODE`, `teks_menu`, semua kartu varian, dan tombol agar menggunakan `ctx.tr(...)` + `i18n::fill(...)`.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-core i18n -q && cargo test -p oktz-plugins menu:: allmenu:: menucat:: -q && cargo test -p oktz-plugins --test '*' -q`
Expected: PASS semua (termasuk `tests/menu_card.rs`).

- [ ] **Step 5: Commit**

```bash
git add locales/ lib/oktz-core/i18n.rs plugin/src/common.rs plugin/src/main/menu.rs plugin/src/main/allmenu.rs plugin/src/main/menucat.rs
git commit -m "feat(menu): i18n penuh untuk menu, allmenu, menucat, dan cuaca"
```

---

### Task 7: Metadata Plugin (`meta.*`) di `oktz-plugin-api` + Konsumen Metadata + Katalog `locales/{id,en}/meta.json`

**Files:**
- Modify: `lib/oktz-plugin-api/registry.rs` (`Ctx::meta_description`, `Ctx::meta_usage`, `Ctx::meta_example`)
- Modify: `plugin/src/main/carifitur.rs`, `plugin/src/main/menucat.rs`, `plugin/src/info/fiturpremium.rs` (konsumen `meta.{description,usage,example}`)
- Modify: `locales/id/meta.json`, `locales/en/meta.json`

**Interfaces:**
- Consumes: `oktz_core::i18n::try_text`, `PluginMeta`.
- Produces:
```rust
// lib/oktz-plugin-api/registry.rs
impl Ctx {
    pub fn meta_description<'a>(&self, meta: &'a PluginMeta) -> std::borrow::Cow<'a, str>;
    pub fn meta_usage<'a>(&self, meta: &'a PluginMeta) -> std::borrow::Cow<'a, str>;
    pub fn meta_example<'a>(&self, meta: &'a PluginMeta) -> std::borrow::Cow<'a, str>;
}
```

- [ ] **Step 1: Tulis unit test yang gagal di `lib/oktz-plugin-api/registry.rs` & `plugin/src/main/carifitur.rs`**

```rust
// Di registry.rs::i18n_tests:
#[test]
fn meta_tr_returns_translated_en_or_falls_back_to_compile_time_meta() {
    let mut c = Ctx::default();
    let mut m = PluginMeta::default();
    m.name = "menu".into();
    m.description = "Teks ID".into();
    assert_eq!(c.meta_description(&m).as_ref(), "Teks ID");

    c.group_data = serde_json::json!({"lang": "en"});
    assert_ne!(c.meta_description(&m).as_ref(), "Teks ID");

    m.name = "__nonexistent_plugin__".into();
    assert_eq!(c.meta_description(&m).as_ref(), "Teks ID");
}
```
Dan di `carifitur.rs`: cari fitur dalam bahasa `en` membaca `meta_description`/`meta_usage` EN dan menampilkan UI `.carifitur` dalam bahasa `en`.

- [ ] **Step 2: Jalankan test untuk verifikasi gagal**

Run: `cargo test -p oktz-plugin-api i18n_tests -q && cargo test -p oktz-plugins carifitur:: -q`
Expected: FAIL (`meta_description` belum ada).

- [ ] **Step 3: Implementasi `Ctx::meta_*`, update konsumen metadata, dan isi `locales/{id,en}/meta.json`**

- Di `lib/oktz-plugin-api/registry.rs`: tambah `meta_description`, `meta_usage`, `meta_example`:
  - Jika `lang == "id"`, kembalikan `Cow::Borrowed(&meta.<field>)`.
  - Selain `"id"`, panggil `oktz_core::i18n::try_text(&lang, &format!("meta.{}.{field}", meta.name))`:
    - Jika `Some(arc)` → `Cow::Owned(arc.to_string())` (atau `Cow::Borrowed` jika `meta` static), selain itu `Cow::Borrowed(&meta.<field>)`.
- Ekspor seluruh `(description, usage, example)` dari `all_plugins()` ke `locales/id/meta.json` (sehingga parity test `id`↔`en` menjamin 100% plugin tercakup) dan isi terjemahan EN akurat di `locales/en/meta.json`.
- Update `plugin/src/main/carifitur.rs` (dan konsumen `meta.description`/`usage`/`example` lain seperti `menucat.rs` jika ditampilkan) memakai `ctx.meta_description`, `ctx.meta_usage`, `ctx.meta_example` serta i18n teks handler `carifitur.rs`.

- [ ] **Step 4: Jalankan test + verifikasi penuh Fase A–D**

Run:
```bash
cargo fmt --all -- --check
cargo clippy --release --all-targets
cargo test -p oktz-core -q
cargo test -p oktz-plugin-api -q
cargo test -p oktz-router -q
cargo test -p oktz-wa -q
cargo test -p oktz-plugins main:: -q
```
Expected: semua PASS tanpa warning clippy.

- [ ] **Step 5: Commit + catatan Fase E**

```bash
git add locales/ lib/oktz-plugin-api/registry.rs plugin/src/main/carifitur.rs plugin/src/main/menucat.rs
git commit -m "feat(i18n): lookup meta plugin EN dan konsumen carifitur"
```

---

## Follow-up Plan (Fase E)

Setelah Fase A–D selesai dan terverifikasi: buat plan batch per kelompok kategori untuk migrasi badan 886 plugin ke `locales/{id,en}/plugins/<kategori>.json`:
1. Batch 1: `main`, `group`, `utility`, `owner`, `user`
2. Batch 2: `tools`, `download`, `search`, `sticker`, `media`, `ai`, `info`
3. Batch 3: `fun`, `game`, `games`, `rpg`, `clan`
4. Batch 4: `canvas`, `ephoto`, `anime`, `asupan`, `cek`, `islamic`, `religi`, `primbon`, `nsfw`, `random`, `stalker`, `tts`
5. Batch 5: `panel`, `vps`, `store`, `jpm`, `pushkontak`
