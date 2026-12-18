# i18n Rollout Plugin (ID/EN): Katalog per Kategori, Key Dinamis, & Migrasi Batch

## Intent & Why

Infrastruktur i18n Fase A–D (`oktz-core::i18n`, katalog modular `locales/{id,en}/{sys,log,router,pipeline,menu,meta}.json`, `Ctx::tr`, `Ctx::meta_*`, `.lang` per grup, `error_template`, console/log, router/pipeline, menu) sudah berjalan. Sisa terbesar adalah badan plugin: dari 886 file di `plugin/src/`, baru 5 file yang memakai i18n (`group/lang`, `main/menu`, `main/allmenu`, `main/carifitur`, `main/menucat`). Akibatnya, saat bahasa chat `en`, sebagian besar balasan, kartu gagal/sukses, dan petunjuk command (`help()`/`pakai()`/`usage()`) tetap berbahasa Indonesia yang di-hardcode.

Tujuan: memperluas i18n ke seluruh badan plugin secara bertahap tanpa mengubah perilaku/test bahasa Indonesia, dengan katalog per kategori dan API key dinamis yang hemat.

## Goals

- Katalog plugin modular di `locales/{id,en}/plugins/<kategori>.json` (plus `common.json` untuk helper bersama), ikut di-embed di binary seperti katalog domain lain.
- Key plugin memakai namespace `plugins.<nama_plugin>.<slug>` dan `plugins.common.<slug>` agar tidak bertabrakan dengan namespace sistem (`menu.*`, `sys.*`, dst.) maupun plugin bernama `menu`.
- `Ctx::tr` menerima `&str` (key dinamis) dan tetap mengembalikan `Arc<str>` dari katalog; `i18n::text` menerima `&str`; warning missing key tetap sekali per key (owned set untuk key dinamis).
- Migrasi badan plugin per batch kategori: semua teks yang dikirim ke user (balasan, caption, card, error/sukses, validasi, kartu usage/help) mengikuti `ctx.lang()`; teks ID lama disalin apa adanya ke katalog ID agar test ID tetap hijau.
- Validasi otomatis: parity ID↔EN, duplikat key, placeholder, dan test yang memastikan seluruh key `plugins.*` yang dipakai di `plugin/src` ada di katalog ID dan EN.
- Petunjuk command di badan plugin (mis. `help(prefix)`, `usage(prefix)`, `pakai(prefix)`) mengikuti bahasa chat; helper lama tetap tersedia sebagai wrapper default ID untuk test lama.

## Non-Goals

- **Tidak menyentuh metadata plugin / nama plugin**: `locales/{id,en}/meta.json`, key `meta.*`, atribut `#[plugin(name = "...")]`, alias/commands, dan drift metadata yang sudah ada (`ganti-*`, `deploy`, `ulartangga`) tidak diubah karena berisiko.
- Tidak mengubah `Ctx::lang()`, urutan precedence bahasa grup → config → default, `Ctx::meta_*`, `.lang`, atau katalog domain sistem (`sys`, `log`, `router`, `pipeline`, `menu`) kecuali tambahan minimal untuk helper bersama bila diperlukan.
- Tidak menerjemahkan dataset kuis (`data/*.json`), tabel data/konten yang di-embed di Rust (mis. `fun/pool_data.rs`, `fun/gachawaifu.rs`, `fun/fisch.rs`, `religi/asmaulhusna.rs`, `tools/styleteks.rs`, nama/deskripsi item, nama karakter, daftar nama), isi respons AI/LLM, konten hasil scraping dinamis, pesan error internal library/scraper upstream, komentar, nama command/alias, URL, kunci JSON/API, atau SQL.
- Tidak memindahkan key sistem yang sudah dipakai plugin yang sudah dimigrasi (`menu.*` di `main/menu.rs`, `main/allmenu.rs`, `main/menucat.rs`, `main/carifitur.rs`; `sys.*` di `group/lang.rs`) ke namespace `plugins.*`. File-file itu tidak diubah kecuali ada kebutuhan nyata di batch yang menyentuhnya.
- Tidak menambah dependency baru di `Cargo.toml` mana pun.
- Tidak mengubah signature `#[plugin(...)]` macro atau struktur registry plugin.
- Tidak menambah mekanisme plural/gender ICU atau bahasa per-user.

## Anti-Goals

- Jangan mengubah output ID yang di-assert test lama; `Ctx::default()` tetap `id` dan katalog ID memuat teks lama verbatim.
- Jangan membuat `Box::leak` atau alokasi string baru berulang di hot-path lookup yang sudah ada di katalog; `Arc<str>` dari katalog tetap dipakai.
- Jangan memecah log tracing menjadi bahasa per-grup; log global tetap mengikuti `OKTZ_LANG`.
- Jangan memigrasikan 886 plugin dengan satu codemod buta; batch harus lolos test dan review diff.

## Constraints

1. Runtime target panel Pterodactyl Linux x86_64 statis, RAM/CPU terbatas; katalog di-embed sebagai `include_str!` dan di-parse sekali per bahasa ke cache LRU yang ada.
2. Tanpa dependency baru; hanya `std`, `serde_json`, `tracing`, dan crate workspace.
3. `cargo fmt --all`, `cargo clippy --release --all-targets`, dan test relevan harus bersih.
4. Commit identity `OktzO <oktznih@outlook.com>`.
5. `ui::PENANDA_ONLINE` (`"oktz bot online"`) tidak boleh diterjemahkan.
6. Override operator (`ERROR_TEMPLATE`, `OKTZ_MESSAGES_JSON`) tetap hanya menang saat bahasa chat sama dengan bahasa global.
7. Perubahan yang sudah dirty di working tree (`lib/oktz-scraper/clotheschange.rs`, `plugin/src/ai/oktzbanana.rs`) bukan bagian tugas ini dan tidak boleh disentuh.

## Approaches

1. **Opsi A — Katalog per kategori + key dinamis untuk plugin (Dipilih).**
   - `locales/{id,en}/plugins/<kategori>.json` di-embed lewat daftar modul di `oktz-core::i18n`; lookup plugin memakai key string `ctx.tr("plugins.<plugin>.<slug>")`.
   - Key string tidak dicek compiler, tapi divalidasi test parity + test scan key di `plugin/src`.
   - Paling hemat konstanta dan realistis untuk 886 plugin; migrasi bisa per batch tanpa menyentuh sistem.
   - Trade-off: typo key baru ketahuan saat test/CI; dimitigasi test scan dan disiplin penamaan.

2. **Opsi B — Konstanta statis `keys::<kategori>::*` untuk semua plugin.**
   - Semua key dicek compiler.
   - Trade-off: ribuan konstanta di `i18n.rs`/modul key, compile time dan diff berat untuk rollout besar. Ditolak.

3. **Opsi C — Hanya metadata/kartu usage yang diterjemahkan, badan plugin tetap ID.**
   - Cepat, tapi tidak memperluas cakupan multi-bahasa dan tidak memenuhi permintaan. Ditolak.

Catatan keputusan user: perbaikan metadata/nama plugin (drift `meta.json`, rename `ganti-*`, tambah `deploy`/`ulartangga`) **tidak dikerjakan** pada rollout ini karena risiko. Fokus hanya badan plugin dan dukungan katalog/API/test-nya.

## Architecture & Design

### 1. Struktur Katalog Plugin

```text
locales/
  id/
    sys.json, log.json, router.json, pipeline.json, menu.json, meta.json
    plugins/
      common.json
      main.json
      group.json
      utility.json
      owner.json
      user.json
      tools.json
      ... (satu file per kategori plugin)
  en/
    ... struktur sama ...
```

- Nama file kategori mengikuti nama direktori di `plugin/src/` (`main`, `group`, `tools`, `rpg`, `cek`, dst.), plus `common.json` untuk helper bersama.
- Key: `plugins.<meta.name>.<slug>` untuk string milik satu plugin; `plugins.common.<slug>` untuk string bersama yang dipakai lintas plugin, termasuk helper di `plugin/src/common.rs` maupun modul helper kategori/engine bersama (mis. `vps/mod.rs`, `game/quiz.rs`) yang mengeluarkan teks ke user.
- Bila satu modul helper hanya dipakai satu plugin, key tetap milik plugin tersebut (`plugins.<meta.name>.*`). Bila dipakai beberapa plugin, pakai `plugins.common.*` di `common.json`.
- Nilai ID disalin verbatim dari literal lama; nilai EN adalah terjemahan dengan placeholder `{...}` identik.
- File kategori yang belum dimigrasi boleh berisi `{}`; loader tetap memuatnya.
- Tidak ada key plugin di `meta.json` atau domain sistem lain.

### 2. Embedding & Loader

- `lib/oktz-core/i18n.rs` menambah daftar modul plugin embedded untuk ID dan EN.
- Gunakan macro daftar nama file yang sama untuk menghasilkan pasangan ID/EN, misalnya `plugin_modules!("common", "main", "group", ...)` dengan `include_str!(concat!("../../locales/id/plugins/", $name, ".json"))` dan `.../en/...`; ini menjamin daftar modul ID/EN selalu sinkron.
- `load("id"|"en")` menggabungkan modul dasar + modul plugin; `id_reference()` juga menggabungkan semua modul ID agar fallback placeholder dan parity tahu seluruh key.
- Loader eksternal (`<code>/plugins/*.json`) yang sudah ada tetap dipertahankan.
- Parity test `oktz-core::i18n` diperluas: tidak ada key duplikat antar semua modul embedded (termasuk plugin), parity ID↔EN (allowlist `sys.test_id_only` tetap), dan placeholder identik.

### 3. API Key Dinamis

- Ubah `i18n::text(lang: &str, key: &'static str)` menjadi `text(lang: &str, key: &str)`; pemanggil lama dengan string literal/const tetap kompatibel.
- `warn_missing_key` berubah dari `HashSet<&'static str>` ke `HashSet<Box<str>>` (atau setara) supaya key dinamis tetap di-warn sekali per key unik; alokasi hanya terjadi saat key missing.
- `Ctx::tr(&self, key: &'static str)` diubah menjadi `Ctx::tr(&self, key: &str) -> Arc<str>` (backward-compatible untuk semua pemanggil yang ada).
- `ctx.tr("plugins.movieku.help")` mengembalikan `Arc<str>` dari cache dengan urutan fallback `lang chat → en → id → key`; tidak ada `String` copy di lookup. Pemakaian placeholder tetap lewat `oktz_core::i18n::fill`.
- Tidak menambah helper wrapper baru yang tidak perlu; bila migrasi berulang butuh `tr_fill`, builder boleh menambah satu helper kecil di `Ctx` hanya jika terbukti mengurangi duplikasi signifikan.

### 4. Pola Migrasi Badan Plugin

Per file plugin, migrasikan hanya teks yang dikirim ke user di luar `#[cfg(test)]`:

1. Literal statis di `Reply::text(...)`, `Reply::image(caption)`, `format!`, `push_str`, kartu/button/table/header/footer, dan pesan error/sukses/validasi.
2. Helper teks seperti `help(prefix)`, `usage(prefix)`, `pakai(prefix)`, `error_template` lokal:
   - Tambah varian yang menerima `&Ctx` atau `lang` (mis. `help_lang(ctx, prefix)` / `help_ctx(&ctx, prefix)`) untuk pemakaian handler.
   - Pertahankan wrapper lama dengan nilai default `id` bila test lama memanggil helper tanpa `Ctx`, sehingga test ID tidak perlu diubah massal.
   - Handler memakai varian bahasa chat; test EN baru ditambahkan per batch.
3. Konstanta string modul (`const ERR_...`, `const HELP`, `const CAPTION`) yang dipakai di handler diganti lookup katalog di handler. Bila test mengimpor konstanta untuk assert ID, biarkan konstanta di `#[cfg(test)]` atau ubah test ke katalog ID; jangan meninggalkan hardcode di jalur produksi.
4. `error_template`/`common::error_template` dan teks sistem lain tidak diduplikasi; hanya pesan khusus plugin yang masuk katalog.
5. Interpolasi dinamis memakai `fill` dengan placeholder `{nama}`; contoh command/prefix memakai `{prefix}`, `{command}`, `{query}`, dll.

Yang tidak dimigrasikan (tetap literal): label command/alias, kunci JSON, URL/endpoint, header HTTP/User-Agent, SQL, nama file/aset, magic string protokol, teks dataset kuis, tabel data/konten embedded (pool karakter/waifu, data game, daftar nama, peta font `styleteks.rs`), prompt LLM internal yang bukan output user, dan komentar.

Batas konten vs UI: chrome/kerangka pesan (judul, header, label, tombol, pesan sukses/gagal/validasi, petunjuk command) diterjemahkan. Nama/entri data di dalam tabel konten tetap verbatim. Bank frasa pendek yang seluruhnya berupa balasan bot (mis. `fun/tod.rs` truth/dare) boleh masuk katalog pada batch fun; jangan menerjemahkan tabel data besar yang isinya nama/entri konten.

### 5. Urutan Batch

Mengikuti prioritas Fase E lama, tiap batch menyelesaikan seluruh file kategori terkait dan menambah test EN perwakilan:

1. `main`, `group`, `utility`, `owner`, `user`
2. `tools`, `download`, `search`, `sticker`, `media`, `ai`, `info`
3. `fun`, `game`, `games`, `rpg`, `clan`
4. `canvas`, `ephoto`, `anime`, `asupan`, `cek`, `islamic`, `religi`, `primbon`, `nsfw`, `random`, `stalker`, `tts`
5. `panel`, `vps`, `store`, `jpm`, `pushkontak`

Batch boleh lebih kecil per PR/commit agar diff mudah direview, selama test kategori dan parity lulus. `games` saat ini hanya `lib.rs`; batch tetap mencakup modul yang ada.

### 6. Validasi & Testing

- `oktz-core::i18n::tests`: existing tests + parity seluruh modul embedded (termasuk `plugins/`), duplikat key, placeholder, fallback key dinamis, warning missing key tidak panic.
- Test baru di root package (mis. `tests/i18n_plugin_keys.rs`, tanpa dependency baru): scan file `plugin/src/**/*.rs` untuk literal key `plugins.*` yang diteruskan ke `tr`/`text`/lookup terkait; pastikan setiap key ada di katalog ID dan EN, dan placeholder key ID/EN sama.
- Test per plugin/batch: minimal satu skenario `group_data = json!({"lang":"en"})` untuk plugin yang dimigrasi per kategori; test ID lama tetap dipertahankan dan harus hijau.
- Perintah verifikasi minimum per batch:
  - `cargo fmt --all -- --check`
  - `cargo check -p oktz-core -p oktz-plugin-api -p oktz-plugins` (atau `cargo check --workspace` bila waktu memungkinkan)
  - `cargo test -p oktz-core i18n -q`
  - `cargo test -p oktz-plugins <kategori>:: -q` atau filter setara untuk batch yang disentuh
  - test root `cargo test --test i18n_plugin_keys -q`
- Clippy penuh `cargo clippy --release --all-targets` dijalankan sesuai aturan repo sebelum commit akhir/rilis; bila resource terbatas, minimal `cargo clippy --all-targets` untuk crate yang berubah dan dicatat.

## What Is Left to the Builder

- Daftar lengkap file kategori dan isi key per plugin ditentukan saat migrasi tiap batch; nama slug key mengikuti konvensi `plugins.<nama_plugin>.<slug>`.
- Memilih nama varian helper bahasa (`help_lang` vs `help_ctx`) per file selama pola konsisten dan wrapper default ID dipertahankan.
- Menentukan apakah key `common.*` benar-benar dipakai beberapa plugin sebelum menambahkannya (hindari abstraksi yang tidak diperlukan).
- Menjaga test ID tetap hijau; test EN boleh ditambah selektif per batch tanpa mengubah ekspektasi ID.
- Metadata plugin dan nama plugin sengaja tidak disentuh; drift yang sudah ada dicatat sebagai known issue di luar scope.
