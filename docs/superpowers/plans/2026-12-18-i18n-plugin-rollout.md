# i18n Plugin Rollout (ID/EN) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Memperluas i18n ke badan plugin (ID/EN) dengan katalog per kategori, key dinamis `plugins.*`, validasi otomatis, dan migrasi bertahap tanpa mengubah metadata/nama plugin atau output ID lama.

**Architecture:** Katalog baru `locales/{id,en}/plugins/<kategori>.json` di-embed ke `oktz-core::i18n` lewat daftar modul ID/EN yang sinkron. `text`/`Ctx::tr` menerima `&str` agar plugin memakai key dinamis `plugins.<nama_plugin>.<slug>` / `plugins.common.<slug>`; teks ID lama disalin verbatim, EN diterjemahkan dengan placeholder sama. Migrasi dilakukan per batch kategori dengan wrapper default ID untuk test lama.

**Tech Stack:** Rust 2024, `serde_json`, `std::fs` untuk test scan; tanpa dependency baru.

**Spec:** `docs/superpowers/specs/2026-12-18-i18n-plugin-rollout-design.md`

## Global Constraints

- Tanpa dependency baru di `Cargo.toml` mana pun.
- `DEFAULT_LANG` tetap `"id"`; `Ctx::default()` tetap bahasa ID; output ID yang di-assert test lama tidak boleh berubah.
- Metadata/nama plugin tidak disentuh: `locales/{id,en}/meta.json`, key `meta.*`, `#[plugin(...)]`, alias/commands, drift `ganti-*`/`deploy`/`ulartangga` di luar scope.
- Key sistem yang sudah dipakai plugin lain (`menu.*`, `sys.*`) tidak dipindahkan ke `plugins.*`.
- Key plugin baru: `plugins.<meta.name>.<slug>` atau `plugins.common.<slug>`; key literal langsung di source agar scanner test menemukannya.
- Tabel data/konten embedded (pool_data, gachawaifu, fisch, asmaulhusna, styleteks, dataset kuis `data/*.json`) tidak diterjemahkan; hanya chrome/UI/help/pesan. Bank balasan pendek seperti `tod/dare/truth` boleh masuk katalog.
- `ui::PENANDA_ONLINE` tetap `"oktz bot online"`.
- Tanpa `Box::leak`; lookup katalog tetap `Arc<str>`.
- Perubahan dirty di `lib/oktz-scraper/clotheschange.rs` dan `plugin/src/ai/oktzbanana.rs` tidak disentuh.
- Setiap commit identity `OktzO <oktznih@outlook.com>`; push wajib diikuti pembaruan GitHub Release sesuai `AGENTS.md`.
- Lulus `cargo fmt --all -- --check`; clippy sesuai `AGENTS.md`; test relevan tiap task hijau.

## Review Focus

- Key `plugins.*` typo atau belum ada di salah satu katalog → scanner test `tests/i18n_plugin_keys.rs` harus gagal dan lookup tidak boleh menampilkan key mentah di test fungsional.
- Placeholder `{prefix}`/`{query}`/`{list}` beda antara ID dan EN → parity test `oktz-core` harus gagal dan pakai teks ID/fallback sesuai aturan `parse_map`.
- Bahasa grup `en` dengan `Ctx::default()` config ID harus memakai EN untuk handler plugin, bukan hardcode `en`/`id`; test EN memakai `group_data = json!({"lang":"en"})` atau helper setara.
- Signature helper berubah tanpa wrapper ID → test lama kategori harus tetap hijau; wrapper default ID dipertahankan.
- Tabel konten embedded ikut terbaca scanner/diterjemahkan → cek diff batch 3/4 agar nama/item/font map tidak masuk katalog.

## File Structure

- `lib/oktz-core/i18n.rs` — loader modul plugin embedded, `text(&str)`, warning key dinamis, parity seluruh modul.
- `lib/oktz-plugin-api/registry.rs` — `Ctx::tr(&str)`.
- `locales/{id,en}/plugins/*.json` — 35 file kategori: `common`, `ai`, `anime`, `asupan`, `canvas`, `cek`, `clan`, `download`, `ephoto`, `fun`, `game`, `games`, `group`, `info`, `islamic`, `jpm`, `main`, `media`, `nsfw`, `owner`, `panel`, `primbon`, `pushkontak`, `random`, `religi`, `rpg`, `search`, `stalker`, `sticker`, `store`, `tools`, `tts`, `user`, `utility`, `vps`.
- `tests/i18n_plugin_keys.rs` — validasi semua key literal `plugins.*` ada di katalog ID & EN.
- `plugin/src/common.rs` + file plugin per kategori — migrasi bertahap.

---

### Task 1: API Key Dinamis (`i18n::text` & `Ctx::tr`)

**Files:**
- Modify: `lib/oktz-core/i18n.rs`
- Modify: `lib/oktz-plugin-api/registry.rs`
- Test: `lib/oktz-core/i18n.rs` (mod tests), `lib/oktz-plugin-api/registry.rs` (`i18n_tests`)

**Interfaces:**
- Consumes: katalog yang ada.
- Produces: `oktz_core::i18n::text(lang: &str, key: &str) -> Arc<str>`; `Ctx::tr(&self, key: &str) -> Arc<str>`.

- [ ] **Step 1: Tulis test gagal**

Di `lib/oktz-core/i18n.rs::tests`:
```rust
#[test]
fn text_accepts_dynamic_key_and_returns_key_when_missing() {
    let _g = serial();
    let key = format!("plugins.__tidak_ada_{}__", 1);
    assert_eq!(&*text("id", &key), key.as_str());
}
```
Di `lib/oktz-plugin-api/registry.rs::i18n_tests`:
```rust
#[test]
fn tr_accepts_non_static_key() {
    let c = Ctx::default();
    let key = String::from("sys.lang_status");
    assert!(!c.tr(&key).is_empty());
}
```

- [ ] **Step 2: Jalankan test untuk verifikasi gagal**

Run: `cargo test -p oktz-core text_accepts_dynamic_key -q && cargo test -p oktz-plugin-api tr_accepts_non_static_key -q`
Expected: FAIL compile/lifetime karena signature masih `&'static str`.

- [ ] **Step 3: Implementasi signature dinamis**

- `i18n::text(lang: &str, key: &str) -> Arc<str>`; `warn_missing_key(key: &str)` dengan `OnceLock<Mutex<HashSet<Box<str>>>>`, warn hanya saat insert baru `true`.
- `Ctx::tr(&self, key: &str) -> Arc<str>` memanggil `oktz_core::i18n::text(&self.lang(), key)`.
- Pastikan seluruh pemanggil `text(..., keys::...)`/`ctx.tr(keys::...)` tetap compile.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-core i18n::tests -q && cargo test -p oktz-plugin-api i18n_tests -q`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-core/i18n.rs lib/oktz-plugin-api/registry.rs
git commit -m "feat(i18n): terima key dinamis di text dan Ctx::tr"
```

---

### Task 2: Embed Katalog Plugin per Kategori

**Files:**
- Create: `locales/id/plugins/<35 kategori>.json` dan `locales/en/plugins/<35 kategori>.json` (isi awal `{}`)
- Modify: `lib/oktz-core/i18n.rs`

**Interfaces:**
- Consumes: Task 1.
- Produces: modul embedded `locales/{id,en}/plugins/*.json` terbaca oleh `load`, `id_reference`, `text`, dan parity test.

- [ ] **Step 1: Tulis test gagal**

Di `lib/oktz-core/i18n.rs::tests`, tambah:
```rust
#[test]
fn embedded_plugin_modules_are_included_in_parity() {
    let _g = serial();
    assert!(EMBEDDED_ID_PLUGINS.iter().any(|(name, _)| *name == "common"));
    assert!(EMBEDDED_EN_PLUGINS.iter().any(|(name, _)| *name == "common"));
    assert_eq!(EMBEDDED_ID_PLUGINS.len(), 35);
    assert_eq!(EMBEDDED_EN_PLUGINS.len(), 35);
}
```

- [ ] **Step 2: Jalankan test untuk verifikasi gagal**

Run: `cargo test -p oktz-core embedded_plugin_modules_are_included_in_parity -q`
Expected: FAIL (`EMBEDDED_ID_PLUGINS` belum ada).

- [ ] **Step 3: Buat skeleton JSON & loader**

- Buat folder `locales/{id,en}/plugins/` dengan 35 file dari daftar File Structure, isi awal `{}` (`printf '{}\n' > ...`).
- Di `i18n.rs`, definisikan macro daftar modul yang menghasilkan dua const `EMBEDDED_ID_PLUGINS` / `EMBEDDED_EN_PLUGINS` dengan `include_str!(concat!("../../locales/id/plugins/", $name, ".json"))` dan `.../en/...`.
- `load("id"|"en")`, `id_reference()`, dan test parity (`id_and_en_embedded_modules_have_no_duplicates_and_full_parity`) menggabungkan modul dasar + plugin. Jangan ubah `EMBEDDED_ID`/`EMBEDDED_EN` lama selain menambah iterasi plugin.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-core i18n::tests -q`
Expected: PASS semua test lama + test baru.

- [ ] **Step 5: Commit**

```bash
git add locales lib/oktz-core/i18n.rs
git commit -m "feat(i18n): embed katalog plugin per kategori"
```

---

### Task 3: Scanner Key & Pilot Plugin `fiturpremium`

**Files:**
- Create: `tests/i18n_plugin_keys.rs`
- Modify: `locales/id/plugins/info.json`, `locales/en/plugins/info.json`
- Modify: `plugin/src/info/fiturpremium.rs`

**Interfaces:**
- Consumes: `Ctx::tr(&str)`, `i18n::fill`, loader Task 2.
- Produces: pola migrasi pilot; test root `tests/i18n_plugin_keys.rs`; key `plugins.fiturpremium.{empty,filled}`.

- [ ] **Step 1: Tulis test EN gagal di `fiturpremium.rs`**

Tambah test di `plugin/src/info/fiturpremium.rs::tests`:
```rust
#[test]
fn english_language_uses_english_output() {
    let ctx = Ctx {
        group_data: serde_json::json!({"lang": "en"}),
        ..Default::default()
    };
    let out = (oktz_plugin_api::find("fiturpremium").unwrap().handler)(ctx)
        .text_body()
        .unwrap()
        .to_string();
    assert!(out.contains("PREMIUM FEATURES LIST"), "{out}");
    assert!(out.contains("To subscribe to premium"), "{out}");
}
```
Run: `cargo test -p oktz-plugins fiturpremium::tests::english_language_uses_english_output -q`
Expected: FAIL (masih teks ID).

- [ ] **Step 2: Tambah key katalog ID/EN**

Isi `locales/id/plugins/info.json`:
```json
{
  "plugins.fiturpremium.empty": "📝 *DAFTAR FITUR PREMIUM*\n\nSaat ini belum ada fitur yang terdaftar sebagai fitur premium eksklusif.",
  "plugins.fiturpremium.filled": "💎 *DAFTAR FITUR PREMIUM*\n\nBerikut adalah seluruh daftar fitur eksklusif yang hanya bisa diakses oleh member berstatus Premium:\n\n{list}\n\n_Untuk berlangganan premium, silakan hubungi owner._"
}
```
Isi `locales/en/plugins/info.json`:
```json
{
  "plugins.fiturpremium.empty": "📝 *PREMIUM FEATURES LIST*\n\nThere are currently no features registered as exclusive premium features.",
  "plugins.fiturpremium.filled": "💎 *PREMIUM FEATURES LIST*\n\nThe complete list of exclusive features available only to Premium members:\n\n{list}\n\n_To subscribe to premium, please contact the owner._"
}
```

- [ ] **Step 3: Implementasi handler**

Di `fiturpremium.rs`: tambah `pub(crate) fn render_ctx(ctx: &Ctx, names: &[String]) -> String` yang memakai `ctx.tr("plugins.fiturpremium.empty")` / `ctx.tr("plugins.fiturpremium.filled")` + `oktz_core::i18n::fill(..., &[("list", &list)])`; pertahankan `pub(crate) fn render(names: &[String]) -> String` sebagai wrapper ID untuk test lama; handler `fiturpremium(ctx: Ctx)` memanggil `render_ctx(&ctx, &premium_lines())`. Konstanta `EMPTY` tetap hanya untuk test/wrapper ID.

- [ ] **Step 4: Tambah scanner test root**

Buat `tests/i18n_plugin_keys.rs` tanpa dependency baru:
- rekursif baca semua `.rs` di `plugin/src`, cari literal string yang diawali `plugins.` (scan `"plugins.` sampai kutip penutup; kunci valid karakter `[a-z0-9_.-]`);
- baca semua `*.json` di `locales/id` dan `locales/en` rekursif, kumpulkan key;
- assert setiap key `plugins.*` dari source ada di ID dan EN; assert semua key `plugins.*` di ID ada di EN;
- tambah unit test kecil `extracts_plugin_keys_from_source`.

Run: `cargo test --test i18n_plugin_keys -q && cargo test -p oktz-plugins fiturpremium:: -q`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add tests/i18n_plugin_keys.rs locales plugin/src/info/fiturpremium.rs
git commit -m "feat(i18n): pilot katalog plugin dan scanner key"
```

---

### Task 4: Helper Bersama `plugin/src/common.rs` (`plugins.common.*`)

**Files:**
- Modify: `plugin/src/common.rs`
- Modify: `locales/id/plugins/common.json`, `locales/en/plugins/common.json`
- Modify callers/tests yang terdampak signature `data_reply`/`render_probe`

**Interfaces:**
- Consumes: Task 1–3.
- Produces: key `plugins.common.{data_unavailable,user_fallback,probe_not_found}` dan `plugins.common.cek.{self,other}`; `data_reply(ctx: &Ctx, data: &[&'static str]) -> Reply`; `render_probe(ctx: &Ctx, header: &str, args: &[String], render: impl Fn(&str) -> String) -> String`.

- [ ] **Step 1: Tulis test EN gagal di `plugin/src/common.rs`**

Tambah test di modul test `common.rs`:
```rust
#[test]
fn helper_common_uses_group_language() {
    let ctx = Ctx {
        sender: "628111@s.whatsapp.net".into(),
        group_data: serde_json::json!({"lang": "en"}),
        ..Default::default()
    };
    let out = text_of(&data_reply(&ctx, &[]));
    assert_eq!(out, "❌ Data unavailable!");
    let out = text_of(&cek_reply(&ctx, 95, "creativity", ["a", "b", "c", "d", "e"]));
    assert!(out.contains("Your creativity level is *95%*"), "{out}");
    assert!(render_probe(&ctx, "", &["zzz".into()], |_| String::new()).contains("Not found!"));
}
```
Run: `cargo test -p oktz-plugins common::tests::helper_common_uses_group_language -q`
Expected: FAIL compile/test.

- [ ] **Step 2: Tambah key katalog**

`locales/id/plugins/common.json`:
```json
{
  "plugins.common.data_unavailable": "❌ Data tidak tersedia!",
  "plugins.common.user_fallback": "pengguna",
  "plugins.common.probe_not_found": "❌ *{key}* : Tidak ditemukan!\n\n",
  "plugins.common.cek.self": "Hai @{number}\n    \nTingkat {label} kamu *{percent}%*\n```{desc}```",
  "plugins.common.cek.other": "Kamu ingin ngecek tingkat {label} @{number} yak? \n    \nTingkat {label} dia sebesar *{percent}%*\n```{desc}```"
}
```
`locales/en/plugins/common.json`:
```json
{
  "plugins.common.data_unavailable": "❌ Data unavailable!",
  "plugins.common.user_fallback": "user",
  "plugins.common.probe_not_found": "❌ *{key}* : Not found!\n\n",
  "plugins.common.cek.self": "Hi @{number}\n    \nYour {label} level is *{percent}%*\n```{desc}```",
  "plugins.common.cek.other": "You want to check @{number}'s {label} level, huh? \n    \nTheir {label} level is *{percent}%*\n```{desc}```"
}
```

- [ ] **Step 3: Migrasi helper**

- `data_plugin!` macro meneruskan `&ctx` ke `data_reply`; `data_reply` memakai `ctx.tr("plugins.common.data_unavailable")`; update seluruh pemanggil direct/test (`data_reply(&ctx, ...)`).
- `cek_reply` memakai `ctx.tr("plugins.common.cek.self" / "other")` + `fill`; `tiers`/`label` tetap parameter.
- `render_probe` menerima `ctx: &Ctx` dan memakai `fill(&ctx.tr("plugins.common.probe_not_found"), &[("key", &key)])`; update pemanggil `info/whatrolethis.rs`, `info/howmuchenergy.rs`, test.
- `tampil_jid` fallback `"pengguna"` memakai `ctx.tr("plugins.common.user_fallback")`.
- `render_album` dan label lain yang hanya dipakai plugin fun ditunda ke batch 3.

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-plugins common:: -q && cargo test --test i18n_plugin_keys -q`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/common.rs plugin/src/info/whatrolethis.rs plugin/src/info/howmuchenergy.rs locales tests/i18n_plugin_keys.rs
git commit -m "feat(i18n): lokalisasi helper bersama plugin"
```

---

### Task 5: Batch 1a — `main`, `utility`, `user`

**Files:**
- Modify: `locales/id/plugins/{main,utility,user}.json`, `locales/en/plugins/{main,utility,user}.json`
- Modify: plugin di `plugin/src/main/`, `plugin/src/utility/`, `plugin/src/user/` kecuali `main/{menu,allmenu,menucat,carifitur}.rs`

**Interfaces:**
- Consumes: Task 1–4 (`ctx.tr("plugins.<name>.<slug>")`, `fill`).
- Produces: teks user-facing kategori ini mengikuti bahasa chat.

- [ ] **Step 1: Daftar file & tulis test EN perwakilan**

- `find plugin/src/main plugin/src/utility plugin/src/user -name '*.rs' | sort`; tandai 4 file main yang exempt.
- Tambah minimal satu test EN (group `lang=en`) di plugin yang punya balasan teks jelas (mis. `main/totalfitur.rs` atau `utility/inspect.rs`) yang gagal sebelum migrasi.
Run test tersebut; Expected: FAIL.

- [ ] **Step 2: Migrasi teks user-facing**

Untuk tiap file non-exempt: pindahkan literal/format user-facing ke `plugins.<meta.name>.<slug>` (ID verbatim, EN terjemahan, placeholder sama). Ganti pemakaian di handler dengan `ctx.tr(...)`/`fill`; helper teks memakai varian `ctx`/`lang` + wrapper default ID bila test lama memanggilnya tanpa `Ctx`. Jangan ubah metadata `#[plugin]`, key `menu.*`, atau teks test ID.

- [ ] **Step 3: Verifikasi**

Run:
```bash
cargo fmt --all
cargo check -p oktz-plugins
cargo test -p oktz-plugins main:: -q
cargo test -p oktz-plugins utility:: -q
cargo test -p oktz-plugins user:: -q
cargo test --test i18n_plugin_keys -q
```
Expected: PASS semua; test EN baru hijau.

- [ ] **Step 4: Commit**

```bash
git add plugin/src/main plugin/src/utility plugin/src/user locales
git commit -m "feat(i18n): lokalisasi plugin main, utility, dan user"
```

---

### Task 6: Batch 1b — `group`

**Files:**
- Modify: `locales/id/plugins/group.json`, `locales/en/plugins/group.json`
- Modify: plugin di `plugin/src/group/` kecuali `group/lang.rs` (sudah memakai `sys.*`)

**Interfaces:**
- Consumes: Task 1–4.
- Produces: balasan, kartu usage/help, validasi, dan caption kategori group mengikuti bahasa chat.

- [ ] **Step 1: Tulis test EN perwakilan yang gagal**

Pilih plugin group dengan usage card (mis. `group/antispam.rs` atau `group/slowmode.rs`), tambah test `group_data={"lang":"en"}` lalu run filter test; Expected: FAIL.

- [ ] **Step 2: Migrasi `plugin/src/group/`**

Migrasi seluruh file non-exempt dengan pola Task 5; `group/lang.rs` tidak diubah. Helper yang dipakai bersama beberapa plugin group masuk `plugins.common.*` di `common.json` dan update scanner.

- [ ] **Step 3: Verifikasi**

Run:
```bash
cargo fmt --all
cargo test -p oktz-plugins group:: -q
cargo test --test i18n_plugin_keys -q
```
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add plugin/src/group locales
git commit -m "feat(i18n): lokalisasi plugin group"
```

---

### Task 7: Batch 1c — `owner`

**Files:**
- Modify: `locales/id/plugins/owner.json`, `locales/en/plugins/owner.json`
- Modify: plugin di `plugin/src/owner/`

**Interfaces:**
- Consumes: Task 1–4.
- Produces: seluruh pesan owner-facing mengikuti bahasa chat.

- [ ] **Step 1: Tulis test EN perwakilan yang gagal**

Tambah test EN di satu plugin owner dengan balasan teks (mis. `owner/backupdb.rs` atau `owner/ganti_namabot.rs`); run filter; Expected: FAIL.

- [ ] **Step 2: Migrasi `plugin/src/owner/`**

Migrasi seluruh file dengan pola Task 5; jangan ubah `#[plugin(name = "...")]` (`ganti-*.jpg`, `ganti-mp3.mp3`, `ganti-mp4.mp4`) atau key `meta.*`. Teks usage/help pada `ganti_gambar.rs`/`ganti-asset.rs` ikut dimigrasikan ke `plugins.<plugin>.*`.

- [ ] **Step 3: Verifikasi**

Run:
```bash
cargo fmt --all
cargo test -p oktz-plugins owner:: -q
cargo test --test i18n_plugin_keys -q
```
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add plugin/src/owner locales
git commit -m "feat(i18n): lokalisasi plugin owner"
```

---

### Task 8: Batch 2a — `tools`, `download`, `search`

**Files:**
- Modify: `locales/{id,en}/plugins/{tools,download,search}.json`
- Modify: plugin di `plugin/src/{tools,download,search}/`

**Interfaces:**
- Consumes: Task 1–4.
- Produces: kartu usage/help, hasil, error, dan label kategori tools/download/search mengikuti bahasa chat.

- [ ] **Step 1: Tulis test EN perwakilan yang gagal**

Tambah test EN di `tools/ssweb.rs` (usage card `pakai`), `search/movieku.rs` (`help`), dan satu plugin `download`; run filter masing-masing; Expected: FAIL.

- [ ] **Step 2: Migrasi**

Migrasi seluruh file; ubah helper `help(prefix)`/`usage(prefix)`/`pakai(prefix)` menjadi varian `*_lang`/`*_ctx` untuk handler, pertahankan wrapper ID untuk test lama. Jangan terjemahkan URL, endpoint API, header, nama field JSON hasil scraping, atau pesan error mentah dari scraper upstream yang tidak dibungkus bot.

- [ ] **Step 3: Verifikasi**

Run:
```bash
cargo fmt --all
cargo test -p oktz-plugins tools:: -q
cargo test -p oktz-plugins download:: -q
cargo test -p oktz-plugins search:: -q
cargo test --test i18n_plugin_keys -q
```
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add plugin/src/tools plugin/src/download plugin/src/search locales
git commit -m "feat(i18n): lokalisasi plugin tools, download, dan search"
```

---

### Task 9: Batch 2b — `sticker`, `media`, `ai`, `info`

**Files:**
- Modify: `locales/{id,en}/plugins/{sticker,media,ai,info}.json`
- Modify: plugin di `plugin/src/{sticker,media,ai,info}/` (kecuali `info/fiturpremium.rs` yang sudah selesai)

**Interfaces:**
- Consumes: Task 1–4.
- Produces: teks kategori ini mengikuti bahasa chat.

- [ ] **Step 1: Tulis test EN perwakilan yang gagal**

Tambah test EN di satu plugin tiap kategori (mis. `sticker/swm.rs`, `media/music.rs`, `ai/aiassist.rs`, `info/whatrolethis.rs`); run filter; Expected: FAIL.

- [ ] **Step 2: Migrasi**

Migrasi sesuai pola; `ai` hanya teks UI/prompt_bot yang dikirim ke user atau pilihan template, bukan prompt LLM internal yang bukan output user; jangan terjemahkan nama model/API key.

- [ ] **Step 3: Verifikasi**

Run:
```bash
cargo fmt --all
cargo test -p oktz-plugins sticker:: -q
cargo test -p oktz-plugins media:: -q
cargo test -p oktz-plugins ai:: -q
cargo test -p oktz-plugins info:: -q
cargo test --test i18n_plugin_keys -q
```
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add plugin/src/sticker plugin/src/media plugin/src/ai plugin/src/info locales
git commit -m "feat(i18n): lokalisasi plugin sticker, media, ai, dan info"
```

---

### Task 10: Batch 3 — `fun`, `game`, `games`, `rpg`, `clan`

**Files:**
- Modify: `locales/{id,en}/plugins/{fun,game,games,rpg,clan}.json`
- Modify: plugin di `plugin/src/{fun,game,games,rpg,clan}/`
- Modify: `plugin/src/common.rs` bila `render_album`/label fun hendak dipindah ke `plugins.common.*`

**Interfaces:**
- Consumes: Task 1–4.
- Produces: chrome/UI, prompt, hasil, dan balasan pendek kategori ini mengikuti bahasa chat; tabel konten tetap verbatim.

- [ ] **Step 1: Tulis test EN perwakilan yang gagal**

Tambah test EN di `fun/tod.rs` (bank prompt), `game/tictactoe.rs`, dan `rpg/` satu plugin; run filter; Expected: FAIL.

- [ ] **Step 2: Migrasi dengan batas konten**

Migrasi teks UI/chrome, help, error, label, dan bank frasa pendek (mis. `tod/dare/truth`). Jangan migrasikan `fun/pool_data.rs`, `fun/gachawaifu.rs`, `fun/bucin.rs`, `game/fisch.rs`, `religi/asmaulhusna.rs`, `tools/styleteks.rs`, dataset `data/*.json`, atau nama/entri data konten. `games/lib.rs` cukup diperiksa apakah ada teks user-facing. `render_album` boleh dipindah ke `plugins.common.album.*` + varian `ctx` dengan wrapper ID.

- [ ] **Step 3: Verifikasi**

Run:
```bash
cargo fmt --all
git diff --name-only -- plugin/src/fun/pool_data.rs plugin/src/fun/gachawaifu.rs plugin/src/fun/bucin.rs plugin/src/game/fisch.rs plugin/src/religi/asmaulhusna.rs plugin/src/tools/styleteks.rs
cargo test -p oktz-plugins fun:: -q
cargo test -p oktz-plugins game:: -q
cargo test -p oktz-plugins games:: -q
cargo test -p oktz-plugins rpg:: -q
cargo test -p oktz-plugins clan:: -q
cargo test --test i18n_plugin_keys -q
```
Expected: PASS; perintah `git diff` untuk file data harus kosong; test data konten lama tetap hijau.

- [ ] **Step 4: Commit**

```bash
git add plugin/src/fun plugin/src/game plugin/src/games plugin/src/rpg plugin/src/clan plugin/src/common.rs locales
git commit -m "feat(i18n): lokalisasi plugin fun, game, rpg, dan clan"
```

---

### Task 11: Batch 4a — `canvas`, `ephoto`, `anime`, `asupan`, `cek`, `islamic`

**Files:**
- Modify: `locales/{id,en}/plugins/{canvas,ephoto,anime,asupan,cek,islamic}.json`
- Modify: plugin di `plugin/src/{canvas,ephoto,anime,asupan,cek,islamic}/`

**Interfaces:**
- Consumes: Task 1–4 (template `cek_reply` sudah memakai `plugins.common.cek.*`).
- Produces: teks UI/chrome kategori ini mengikuti bahasa chat; label/tier `cek` per plugin ikut dipindah ke key plugin masing-masing.

- [ ] **Step 1: Tulis test EN perwakilan yang gagal**

Tambah test EN di satu plugin `cek` (cek label/tier), `canvas`, dan `anime`; run filter; Expected: FAIL.

- [ ] **Step 2: Migrasi**

Migrasi sesuai pola; tetap jangan terjemahkan data nama/entri konten; `islamic` hanya UI chrome, bukan teks ayat/data quran; `canvas` jangan ubah teks yang merupakan output font/gambar. `cek` memakai `ctx.tr` untuk label/tier yang dikirim ke `cek_reply`, bukan hardcode ID.

- [ ] **Step 3: Verifikasi**

Run:
```bash
cargo fmt --all
cargo test -p oktz-plugins canvas:: -q
cargo test -p oktz-plugins ephoto:: -q
cargo test -p oktz-plugins anime:: -q
cargo test -p oktz-plugins asupan:: -q
cargo test -p oktz-plugins cek:: -q
cargo test -p oktz-plugins islamic:: -q
cargo test --test i18n_plugin_keys -q
```
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add plugin/src/canvas plugin/src/ephoto plugin/src/anime plugin/src/asupan plugin/src/cek plugin/src/islamic locales
git commit -m "feat(i18n): lokalisasi plugin canvas, ephoto, anime, asupan, cek, islamic"
```

---

### Task 12: Batch 4b — `religi`, `primbon`, `nsfw`, `random`, `stalker`, `tts`

**Files:**
- Modify: `locales/{id,en}/plugins/{religi,primbon,nsfw,random,stalker,tts}.json`
- Modify: plugin di `plugin/src/{religi,primbon,nsfw,random,stalker,tts}/`

**Interfaces:**
- Consumes: Task 1–4.
- Produces: UI/help/hasil kategori ini mengikuti bahasa chat.

- [ ] **Step 1: Tulis test EN perwakilan yang gagal**

Tambah test EN di satu plugin `primbon` (format/usage), `stalker`, dan `tts`; run filter; Expected: FAIL.

- [ ] **Step 2: Migrasi**

Migrasi sesuai pola; jangan terjemahkan tabel konten/nama data (mis. `religi/asmaulhusna.rs`), isi bacaan/ayat, atau data hasil scraper upstream; hanya chrome/help/error/label.

- [ ] **Step 3: Verifikasi**

Run:
```bash
cargo fmt --all
cargo test -p oktz-plugins religi:: -q
cargo test -p oktz-plugins primbon:: -q
cargo test -p oktz-plugins nsfw:: -q
cargo test -p oktz-plugins random:: -q
cargo test -p oktz-plugins stalker:: -q
cargo test -p oktz-plugins tts:: -q
cargo test --test i18n_plugin_keys -q
```
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add plugin/src/religi plugin/src/primbon plugin/src/nsfw plugin/src/random plugin/src/stalker plugin/src/tts locales
git commit -m "feat(i18n): lokalisasi plugin religi, primbon, nsfw, random, stalker, tts"
```

---

### Task 13: Batch 5 — `panel`, `vps`, `store`, `jpm`, `pushkontak`

**Files:**
- Modify: `locales/{id,en}/plugins/{panel,vps,store,jpm,pushkontak,common}.json` (common hanya bila helper lintas plugin)
- Modify: plugin di `plugin/src/{panel,vps,store,jpm,pushkontak}/`

**Interfaces:**
- Consumes: Task 1–4.
- Produces: UI/help/hasil kategori terakhir mengikuti bahasa chat.

- [ ] **Step 1: Tulis test EN perwakilan yang gagal**

Tambah test EN di satu plugin `panel`, `vps` (mis. `listvps`), dan `store`; run filter; Expected: FAIL.

- [ ] **Step 2: Migrasi**

Migrasi sesuai pola; `vps/mod.rs` BULAN/format tanggal yang dipakai beberapa plugin vps masuk `plugins.common.vps.*` di `common.json` atau namespace plugin pemakai bila hanya satu; jangan terjemahkan nama paket/server/JSON API.

- [ ] **Step 3: Verifikasi**

Run:
```bash
cargo fmt --all
cargo test -p oktz-plugins panel:: -q
cargo test -p oktz-plugins vps:: -q
cargo test -p oktz-plugins store:: -q
cargo test -p oktz-plugins jpm:: -q
cargo test -p oktz-plugins pushkontak:: -q
cargo test --test i18n_plugin_keys -q
```
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add plugin/src/panel plugin/src/vps plugin/src/store plugin/src/jpm plugin/src/pushkontak locales
git commit -m "feat(i18n): lokalisasi plugin panel, vps, store, jpm, pushkontak"
```

---

### Task 14: Verifikasi Akhir Rollout

**Files:** tidak ada file baru; verifikasi seluruh perubahan.

**Interfaces:**
- Consumes: Task 1–13.
- Produces: bukti rollout selesai dan siap commit/push/rilis.

- [ ] **Step 1: Cek tidak ada perubahan terlarang**

Run:
```bash
git diff --name-only HEAD -- locales/id/meta.json locales/en/meta.json
git status --short
```
Expected: dua file `meta.json` tidak muncul di diff; nama plugin di `#[plugin(...)]` tidak berubah; dua file dirty awal tidak ikut di-stage.

- [ ] **Step 2: Format, clippy, test**

Run:
```bash
cargo fmt --all -- --check
cargo clippy --release --all-targets
cargo test -p oktz-core i18n -q
cargo test --test i18n_plugin_keys -q
cargo test -p oktz-plugin-api i18n_tests -q
cargo test -p oktz-wa -q
```
Expected: semua PASS tanpa warning clippy; bila resource lokal tidak cukup untuk clippy release penuh, jalankan clippy crate terdampak dan catat di laporan.

- [ ] **Step 3: Commit final bila ada sisa perubahan**

```bash
git add docs/superpowers/specs/2026-12-18-i18n-plugin-rollout-design.md docs/superpowers/plans/2026-12-18-i18n-plugin-rollout.md
git commit -m "docs(i18n): tambah desain dan plan rollout plugin"
```
(Commit ini hanya bila doc belum ikut di-commit pada task sebelumnya; jangan commit file dirty milik user.)
