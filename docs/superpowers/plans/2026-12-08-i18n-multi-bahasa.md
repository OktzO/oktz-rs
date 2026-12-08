# i18n Fase 1–2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Infrastruktur katalog bahasa (cache LRU, fallback, validasi) + `Messages`/error/gate yang benar-benar mengikuti bahasa, plus `.lang` per grup dan default `OKTZ_LANG`.

**Architecture:** `oktz-core::i18n` memuat `locales/{id,en}.json` (di-embed) dan file lain dari `OKTZ_LOCALE_DIR` secara lazy ke cache LRU dengan bahasa default dipin; lookup mengembalikan `Arc<str>` tanpa salin string. Teks plugin/sistem memanggil `i18n::text(lang, key)`; `Ctx::lang()` me-resolve bahasa per grup dan `Ctx::tr(key)` membungkusnya.

**Tech Stack:** Rust 2024, `serde_json` (sudah ada), `std::sync::{Arc, OnceLock, RwLock}`. Tanpa dependency baru.

**Spec:** `docs/superpowers/specs/2026-12-08-i18n-multi-bahasa-design.md`

## Global Constraints

- Tanpa dependency baru di `Cargo.toml` mana pun.
- `locales/id.json` nilai harus **byte-identik** dengan literal lama di kode; test yang meng-assert teks Indonesia tidak boleh diubah.
- `cargo fmt` dan `cargo clippy --release --all-targets` wajib lulus sebelum commit.
- Tidak ada `unwrap()`/`expect()` di jalur produksi; `#[cfg(test)]` boleh.
- Nama env: `OKTZ_LANG`, `OKTZ_I18N_CACHE`, `OKTZ_LOCALE_DIR`.
- Identitas commit `OktzO <oktznih@outlook.com>` (hook `.githooks` menolak selain itu).
- Setelah push: tag `v*`, tunggu `release.yml`, verifikasi aset Release.

## Review Focus

1. `.lang zz` (kode tak dikenal) → ditolak dengan daftar kode, tidak disimpan.
2. `locales/xx.json` JSON rusak → bot tetap jalan, fallback `en`→`id`, tanpa panic.
3. Pesan berisi `{`/`}` literal (contoh JSON/kode) → `fill` tidak merusak teks.
4. `OKTZ_LANG=xx` tak dikenal saat startup → fallback `id`, tidak menghasilkan string kosong.
5. Grup tanpa `lang` / `lang: null` → pesan gate/energi tetap Indonesia, tidak kosong.

---

### Task 1: Modul `oktz-core::i18n` + katalog `sys.*`

**Files:**
- Create: `lib/oktz-core/i18n.rs`
- Create: `locales/id.json`
- Create: `locales/en.json`
- Modify: `lib/oktz-core/lib.rs:1-5` (tambah `pub mod i18n;`)

**Interfaces:**
- Produces:
```rust
pub mod keys;                                  // konstanta &'static str
pub const DEFAULT_LANG: &str = "id";
pub fn available() -> Vec<String>;             // embedded + scan dir, terurut, unik
pub fn normalize_lang(raw: &str) -> String;    // "" / tak dikenal → "id"
pub fn default_lang() -> String;               // normalize_lang(OKTZ_LANG)
pub fn lang_dir() -> std::path::PathBuf;       // OKTZ_LOCALE_DIR | "./locales"
pub fn set_capacity(n: usize);                 // 0 = pakai bawaan min(4, jml bahasa)
pub fn is_available(code: &str) -> bool;       // file katalog ada
pub fn is_loadable(code: &str) -> bool;        // katalog bisa diparse
pub fn text(lang: &str, key: &'static str) -> Arc<str>;  // fallback requested → en → id → key
pub fn fill(template: &str, vars: &[(&str, &str)]) -> String;
#[cfg(test)] pub fn cached_langs() -> Vec<String>;
```

- [ ] **Step 1: Tulis test yang gagal**

Di `lib/oktz-core/i18n.rs` (modul `tests`):

```rust
#[test]
fn id_text_comes_from_embedded_catalog() {
    let t = text("id", keys::SYS_OWNER_ONLY);
    assert!(t.contains("Owner Only"));
    assert_eq!(&*t, "🔒 *Owner Only!* Hmph! Fitur ini cuma buat Owner bot. Kamu mana cukup? (｡•ˇ‸ˇ•｡)");
}

#[test]
fn unknown_key_returns_key_not_empty() {
    assert_eq!(&*text("id", "sys.__tidak_ada__"), "sys.__tidak_ada__");
}

#[test]
fn english_falls_back_to_id_for_untranslated_key() {
    // sys.test_id_only sengaja hanya ada di id.json
    assert_eq!(&*text("en", "sys.test_id_only"), "hanya indonesia");
}

#[test]
fn unknown_lang_falls_back_to_default_chain() {
    assert_eq!(&*text("zz", keys::SYS_OWNER_ONLY), &*text("id", keys::SYS_OWNER_ONLY));
}

#[test]
fn normalize_lang_rejects_unknown_and_empty_codes() {
    assert_eq!(normalize_lang(""), "id");
    assert_eq!(normalize_lang("zz"), "id");
    assert_eq!(normalize_lang("EN"), "en");
}

#[test]
fn eviction_drops_least_recently_used_but_never_the_default() {
    set_capacity(1);
    let _ = text("en", keys::SYS_OWNER_ONLY);
    let _ = text("id", keys::SYS_OWNER_ONLY);
    let cached = cached_langs();
    assert!(cached.contains(&"id".to_string()));
    assert!(!cached.contains(&"en".to_string()));
}

#[test]
fn fill_leaves_literal_braces_and_unknown_placeholders_alone() {
    assert_eq!(fill("Sisa: {sisa}", &[("sisa", "50")]), "Sisa: 50");
    assert_eq!(fill("contoh {\"a\":1}", &[]), "contoh {\"a\":1}");
    assert_eq!(fill("{tidak_dikenal}", &[]), "{tidak_dikenal}");
}
```

- [ ] **Step 2: Jalankan, pastikan gagal**

Run: `cargo test -p oktz-core i18n -q`
Expected: FAIL, `i18n` module belum ada.

- [ ] **Step 3: Implementasi**

`locales/id.json` diisi nilai **persis** dari `Messages::default()` (`lib/oktz-core/config.rs:496-546`), dengan key:
`sys.success`, `sys.error`, `sys.owner_only`, `sys.premium_only`, `sys.group_only`, `sys.private_only`, `sys.admin_only`, `sys.bot_admin_only`, `sys.cooldown` (nilai memakai `{time}`), `sys.energi_exceeded`, `sys.limit_deducted`, `sys.banned`, `sys.reject_call`, `sys.game_disabled`, `sys.rpg_disabled`, `sys.nsfw_disabled`, `sys.partner_only`, `sys.error_template` (nilai dari `Runtime::from_config`, `{prefix}`/`{command}`/`{pushName}`), `sys.test_id_only` = `"hanya indonesia"`.
`locales/en.json` berisi terjemahan Inggris untuk key di atas, **tanpa** `sys.test_id_only`.

Implementasi inti di `i18n.rs`:
- `Catalog { map: HashMap<Box<str>, Arc<str>> }`, `load(code)`: embedded untuk `id`/`en`, selain itu baca `lang_dir().join(format!("{code}.json"))`.
- `text`: `RwLock<Cache>` baca cepat; miss → upgrade tulis, double-check, load, insert, evict LRU non-default kalau `len > cap`. Nilai `Arc<str>`.
- Fallback: coba `lang`, lalu `"en"`, lalu `"id"`, lalu `Arc::from(key)` + `tracing::warn!` sekali per key.
- Validasi saat load katalog non-`id`: setiap entry yang punya placeholder di nilai `id` harus punya set placeholder sama; kalau beda, pakai nilai `id` dan warn. Fungsi `fn placeholders(s: &str) -> HashSet<&str>` hanya menangkap `{identifier}`.
- `default_lang()`: `normalize_lang(Env::get_or("OKTZ_LANG", "id"))`.
- `available()`: `["id","en"]` + nama file `*.json` di `lang_dir()`, lowercase, unik, terurut.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-core i18n -q`
Expected: PASS (7 test).

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-core/i18n.rs lib/oktz-core/lib.rs locales/
git commit -m "feat(i18n): katalog bahasa dengan cache LRU dan fallback"
```

---

### Task 2: `lang` di Config/Runtime + merge `Messages`

**Files:**
- Modify: `lib/oktz-core/config.rs` (`Config`, `Messages`, `Runtime`, `from_env`, `apply_file`, `runtime`)
- Test: `lib/oktz-core/config.rs` (modul `tests`)

**Interfaces:**
- Consumes: `i18n::text`, `i18n::fill`, `i18n::default_lang` dari Task 1.
- Produces:
```rust
impl Messages { pub fn for_lang(lang: &str) -> Self; }
pub struct MessagesOverride { /* Option<String> per field, serde(default) */ }
impl MessagesOverride { pub fn merge(self, base: Messages) -> Messages; }
// Config: +pub lang: String, +pub i18n_cache: usize, +pub messages: MessagesOverride
// Runtime: +pub lang: String, +pub messages: Messages
impl Messages { pub fn cooldown_text(&self, secs: u64) -> String; }  // sudah ada, kini via fill + %time%
```

- [ ] **Step 1: Tulis test yang gagal**

```rust
#[test]
fn runtime_carries_lang_and_resolved_messages() {
    let mut cfg = Config::default();
    cfg.lang = "id".into();
    let rt = cfg.runtime();
    assert_eq!(rt.lang, "id");
    assert_eq!(rt.messages.owner_only, Messages::default().owner_only);
}

#[test]
fn partial_messages_override_keeps_catalog_defaults() {
    let mut cfg = Config::default();
    cfg.lang = "id".into();
    cfg.apply_file(&serde_json::json!({"messages": {"ownerOnly": "X"}})).unwrap();
    let rt = cfg.runtime();
    assert_eq!(rt.messages.owner_only, "X");
    assert_eq!(rt.messages.premium_only, Messages::default().premium_only);
}

#[test]
fn messages_for_lang_en_is_english_and_id_is_unchanged() {
    assert_ne!(Messages::for_lang("en").owner_only, Messages::default().owner_only);
    assert_eq!(Messages::default().owner_only, Messages::for_lang("id").owner_only);
}

#[test]
fn cooldown_still_accepts_legacy_percent_time_override() {
    let mut cfg = Config::default();
    cfg.apply_file(&serde_json::json!({"messages": {"cooldown": "tunggu %time%"}})).unwrap();
    let m = cfg.runtime().messages;
    assert_eq!(m.cooldown_text(7), "tunggu 7");
}
```

- [ ] **Step 2: Jalankan, pastikan gagal**

Run: `cargo test -p oktz-core config:: -q`
Expected: FAIL (`runtime` belum punya `lang`/`messages`).

- [ ] **Step 3: Implementasi**

- `Messages::default()` jadi `Self::for_lang("id")`; `for_lang` membaca `i18n::text(lang, keys::SYS_*)` lalu `.to_string()`. `sys.cooldown` disimpan dengan `{time}`.
- `cooldown_text`: `i18n::fill(&self.cooldown, &[("time", &secs.to_string())])` lalu `.replace("%time%", …)` untuk override lama.
- `MessagesOverride` semua field `Option<String>` + `#[serde(default)]`; `merge` = `or_else` per field.
- `Config.messages: MessagesOverride`; `from_env` parse `OKTZ_MESSAGES_JSON` ke `MessagesOverride` (bukan `Messages`); `apply_file` parse `root["messages"]` bila ada.
- `Config.lang`: `Env::get_or("OKTZ_LANG", "id")`; `Config.i18n_cache`: `Env` parse usize default `0` (0 = bawaan); `Config.locale_dir` tidak perlu field, cukup env di `i18n::lang_dir`.
- `Config.runtime()`: set `rt.lang`, `rt.messages = self.messages.clone().merge(Messages::for_lang(&self.lang))`.
- `Runtime::default()`: `lang: String::new()`, `messages: Messages::default()`.
- `Config::load()` setelah parse: `i18n::set_capacity(cfg.i18n_cache)`.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-core config:: -q`
Expected: PASS, termasuk test lama `denial_texts_match_config_js_not_the_middleware_fallback`.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-core/config.rs
git commit -m "feat(config): lang runtime dan merge messages per-field"
```

---

### Task 3: `Ctx::lang` + `Ctx::tr`

**Files:**
- Modify: `lib/oktz-plugin-api/registry.rs` (`impl Ctx`, dekat `config()` baris 1423)
- Test: `lib/oktz-plugin-api/registry.rs` (modul `tests`)

**Interfaces:**
- Produces:
```rust
impl Ctx {
    pub fn lang(&self) -> String;              // group_data.lang → config.lang → "id"
    pub fn tr(&self, key: &'static str) -> Arc<str>;
}
```

- [ ] **Step 1: Tulis test yang gagal**

```rust
#[test]
fn lang_prefers_group_then_config_then_default() {
    let mut c = Ctx::default();
    assert_eq!(c.lang(), "id");
    let mut cfg = (*c.config).clone();
    cfg.lang = "en".into();
    c.config = Arc::new(cfg);
    assert_eq!(c.lang(), "en");
    c.group_data = serde_json::json!({"lang": "id"});
    assert_eq!(c.lang(), "id");
    c.group_data = serde_json::json!({"lang": null});
    assert_eq!(c.lang(), "en");
}

#[test]
fn tr_returns_catalog_text_without_allocating_a_new_string() {
    let mut c = Ctx::default();
    c.config = Arc::new({ let mut r = (*c.config).clone(); r.lang = "en".into(); r });
    let a = c.tr(oktz_core::i18n::keys::SYS_OWNER_ONLY);
    let b = c.tr(oktz_core::i18n::keys::SYS_OWNER_ONLY);
    assert!(Arc::ptr_eq(&a, &b), "lookup tidak boleh menyalin teks");
    assert!(a.contains("Owner Only"));
}
```

- [ ] **Step 2: Jalankan, pastikan gagal**

Run: `cargo test -p oktz-plugin-api lang_prefers_group -q`
Expected: FAIL, method belum ada.

- [ ] **Step 3: Implementasi**

`lang()`: `self.group_field("lang").and_then(Value::as_str)` → kalau kosong, `self.config.lang` → kalau kosong, `i18n::DEFAULT_LANG`. Tidak menambah field `Ctx`, jadi 1644 literal `Ctx { .. }` tidak berubah.

`tr(key)` = `oktz_core::i18n::text(&self.lang(), key)`.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-plugin-api lang_prefers_group tr_returns -q`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-plugin-api/registry.rs
git commit -m "feat(plugin-api): Ctx::lang dan Ctx::tr"
```

---

### Task 4: Router memakai bahasa grup untuk pesan deny

**Files:**
- Modify: `lib/oktz-router/lib.rs` (`RouterContext` baris 86, `route()` baris 155-157)
- Modify: `lib/oktz-wa/pipeline.rs:908-947` (`impl RouterContext for StoreContext`)
- Test: `lib/oktz-router/lib.rs` (`Stub` baris 285 + modul tests)

**Interfaces:**
- Consumes: `oktz_core::config::Messages::for_lang` (Task 2).
- Produces:
```rust
trait RouterContext {
    // ...method lama...
    fn lang_for(&self, _chat: &str) -> String { oktz_core::i18n::DEFAULT_LANG.to_string() }
}
Decision::DeniedPermission(String)  // isinya sudah diterjemahkan
```

- [ ] **Step 1: Tulis test yang gagal**

Di modul tests `lib/oktz-router/lib.rs`:

```rust
#[test]
fn deny_text_uses_the_group_language() {
    let mut ctx = Stub::default();
    ctx.lang = "en".into();                       // tambah field di Stub
    let r = Router::new(&ctx, ParseOptions::default(), 0)
        .route(&mut caller(), ".owneronly", |_| Some(owner_only_entry()))
        .await;
    match r {
        Decision::DeniedPermission(msg) => assert!(msg.contains("Owner Only")),
        other => panic!("harus DeniedPermission, dapat {other:?}"),
    }
}
```

(Anggap test lama untuk `DenyPermission` sudah ada; tiru `owner_only` di baris ~506.)

- [ ] **Step 2: Jalankan, pastikan gagal**

Run: `cargo test -p oktz-router deny_text_uses_the_group_language -q`
Expected: FAIL, `lang_for`/`Stub.lang` belum ada.

- [ ] **Step 3: Implementasi**

- Trait: method default `lang_for` → `DEFAULT_LANG`.
- `route()`: `Decision::DeniedPermission(reason.message_with(&Messages::for_lang(&self.ctx.lang_for(&caller.chat))).to_string())`.
- `StoreContext::lang_for`: baca `groups[chat].lang` (string non-kosong), fallback `i18n::default_lang()`.
- `Stub`: field `lang: String`, impl `lang_for` mengembalikan `self.lang.clone()`.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-router deny_text -q`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-router/lib.rs lib/oktz-wa/pipeline.rs
git commit -m "feat(router): pesan deny ikut bahasa grup"
```

---

### Task 5: Pesan sistem pipeline ikut bahasa chat

**Files:**
- Modify: `lib/oktz-wa/pipeline.rs` (energi `5826`, error template `6028-6040`, `afk_text` `3240`, `only_this_group_text` `3254`)
- Test: `lib/oktz-wa/pipeline.rs` (modul tests)

**Interfaces:**
- Consumes: `i18n::text`, `i18n::fill`, `RouterContext::lang_for`.
- Produces:
```rust
pub fn afk_text(reason: &str, elapsed_ms: i64) -> String;                 // tetap, kini menerima lang? TIDAK:
pub fn afk_text_lang(lang: &str, reason: &str, elapsed_ms: i64) -> String;
pub fn only_this_group_text_lang(lang: &str, name: &str, link: &str) -> String;
// pembungkus lama memanggil versi lang dengan DEFAULT_LANG supaya test lama tetap
```

- [ ] **Step 1: Tulis test yang gagal**

```rust
#[test]
fn energy_denied_message_uses_the_group_language() {
    // grup dengan lang "en" di store, energi habis
    // assert texts()[0] mengandung "Energy" (teks en), bukan "Energi habis"
}

#[test]
fn error_template_uses_the_group_language() {
    // plugin yang error di grup lang "en"
    // assert tidak mengandung "lagi ada kendala"
}
```

Susun setup dengan helper test yang sudah ada (`s.texts()`, store grup); jangan bikin harness baru.

- [ ] **Step 2: Jalankan, pastikan gagal**

Run: `cargo test -p oktz-wa energy_denied_message_uses -q`
Expected: FAIL, masih "⚡ Energi habis!".

- [ ] **Step 3: Implementasi**

- Hapus `const ENERGI_EXCEEDED`; ganti dengan `i18n::text(&self.ctx.lang_for(&caller.chat), i18n::keys::SYS_ENERGI_EXCEEDED)`.
- Error template: pakai `self.plugin_src.config.error_template` (sudah berisi hasil merge config/katalog dari Task 2); isi `{prefix}`, `{command}`, `{pushName}` lewat `i18n::fill` (tetap mendukung `%...%` tidak perlu).
- `afk_text`/`only_this_group_text`: tambah varian ber-`lang`; `decision_to_reply` diubah menjadi `decision_to_reply_lang(d, lang)` dan pemanggil produksi memakai `lang_for(chat)`. `decision_to_reply(d)` lama memanggil varian lang dengan `DEFAULT_LANG` agar test lama hijau.

Konstanta `i18n::keys` untuk `.lang` (`SYS_LANG_STATUS`, `SYS_LANG_SET`,
`SYS_LANG_INVALID`, `SYS_LANG_RESET`) ditambahkan di Task 6 bersama key katalognya.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-wa energy_denied_message error_template_uses -q`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-wa/pipeline.rs
git commit -m "feat(pipeline): pesan sistem ikut bahasa grup"
```

---

### Task 6: Plugin `.lang` per grup

**Files:**
- Create: `plugin/src/group/lang.rs`
- Modify: `plugin/src/group/mod.rs` (tambah `pub mod lang;`)
- Test: `plugin/src/group/lang.rs` (modul `tests`)

**Interfaces:**
- Consumes: `Ctx::lang`, `i18n::available`, `Mutation::SetGroup`.
- Produces: plugin `name = "lang"`, alias `["bahasa", "setlang"]`, `is_group = true`, `is_admin = true`.

- [ ] **Step 1: Tulis test yang gagal**

```rust
#[test]
fn meta_registered() {
    let p = oktz_plugin_api::find("lang").unwrap();
    assert_eq!(p.meta.name, "lang");
    assert_eq!(p.meta.alias, ["bahasa", "setlang"]);
    assert!(p.meta.is_group && p.meta.is_admin);
}

#[test]
fn set_writes_group_lang_and_confirms_in_the_new_language() {
    let r = run(json!({}), "en");
    assert_eq!(written(&r)["lang"], "en");
    assert!(text_of(&r).contains("English") || text_of(&r).contains("language"));
}

#[test]
fn unknown_code_is_rejected_without_writing() {
    let r = run(json!({}), "zz");
    assert!(r.mutations().is_empty());
    assert!(text_of(&r).contains("id"));
}

#[test]
fn status_lists_available_codes_and_current_language() {
    let r = run(json!({"lang": "en"}), "");
    let t = text_of(&r);
    assert!(t.contains("en"));
    assert!(t.contains("id"));
}

#[test]
fn reset_clears_group_language() {
    let r = run(json!({"lang": "en"}), "reset");
    assert!(written(&r)["lang"].is_null());
}
```

Tiru harness `run`/`written`/`text_of` dari `plugin/src/group/botmode.rs:158-200`, tetapi command-nya `lang`.

- [ ] **Step 2: Jalankan, pastikan gagal**

Run: `cargo test -p oktz-plugins lang:: -q`
Expected: FAIL, plugin belum ada.

- [ ] **Step 3: Implementasi**

Tambah key katalog baru di `locales/id.json` + `en.json`:
`sys.lang_status` = `"🌐 Bahasa aktif: *{code}*\nTersedia: {available}"`, `sys.lang_set` = `"✅ Bahasa grup diubah ke *{code}*"`, `sys.lang_invalid` = `"❌ Kode bahasa tidak dikenal: *{code}*\nTersedia: {available}"`, `sys.lang_reset` = `"✅ Bahasa grup kembali ke default (*{code}*)"`.

Handler:
- `code = args.first().lowercase()`.
- tanpa argumen → status; `reset` → `SetGroup {"lang": null}` + konfirmasi.
- validasi `i18n::available().contains(&code)`; kalau tidak → `sys.lang_invalid`, tanpa mutasi.
- valid → `SetGroup {"lang": code}` + konfirmasi memakai bahasa `code`.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-plugins lang:: -q`
Expected: PASS (5 test).

- [ ] **Step 5: Commit**

```bash
git add plugin/src/group/lang.rs plugin/src/group/mod.rs locales/
git commit -m "feat(group): command .lang per grup"
```

---

### Task 7: Dokumentasi env + verifikasi rilis

**Files:**
- Modify: `.env.example`
- Modify: `README.md` (bagian deploy: upload `locales/<code>.json`, `OKTZ_LOCALE_DIR`)

- [ ] **Step 1: Tambah tiga env ke `.env.example`**

```
# Bahasa default bot: id, en, atau kode lain yang ada di locales/
OKTZ_LANG=id
# Kapasitas cache katalog bahasa (0 = otomatis min(4, jumlah bahasa))
OKTZ_I18N_CACHE=0
# Folder file bahasa non-embed (default ./locales)
OKTZ_LOCALE_DIR=./locales
```

- [ ] **Step 2: Catatan deploy di README**

Satu paragraf: `id`/`en` sudah di dalam binary; bahasa lain = taruh `locales/<kode>.json` di panel; jika folder hilang, bot fallback ke `en`→`id` dan tidak crash.

- [ ] **Step 3: Verifikasi penuh**

Run:
```bash
cargo fmt --all
cargo clippy --release --all-targets
cargo test -p oktz-core -q
cargo test -p oktz-router -q
cargo test -p oktz-plugin-api -q
cargo test -p oktz-plugins lang:: -q
```
Expected: semua PASS, clippy tanpa warning baru.

- [ ] **Step 4: Commit + push + rilis**

```bash
git add .env.example README.md
git commit -m "docs: env bahasa dan deploy file locale"
git push
git tag v0.1.0-i18n && git push origin v0.1.0-i18n
```
Tunggu `release.yml`, lalu verifikasi aset `oktz-linux-x64` dan `oktz-linux-x64-static` ada
(`gh release view v0.1.0-i18n`). Kalau gagal, baca log, perbaiki, tag ulang.
