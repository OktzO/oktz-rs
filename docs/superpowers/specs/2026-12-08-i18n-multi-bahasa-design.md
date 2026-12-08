# i18n multi-bahasa (ID/EN dulu, siap N bahasa)

## Tujuan

- Semua teks yang dikirim bot berasal dari katalog per bahasa, bukan literal di
  kode, sehingga menambah bahasa baru = menambah satu file, tanpa edit kode
  dan tanpa rilis binary baru.
- Bahasa default tetap `id`; perilaku, teks, dan 800+ test yang ada tidak
  berubah.
- Bahasa bisa diganti per grup lewat `.lang`, default startup dari env.

## Non-tujuan

- Plural/gender/ICU (Arab, Rusia, Polandia) belum. Format JSON dipilih supaya
  bisa diekspor ke Fluent/`.po` nanti tanpa mengubah key.
- Per-user bahasa belum. Private memakai default config.
- Tidak menerjemahkan log/`tracing`, pesan scraper upstream, isi AI, atau
  metadata JSON pihak ketiga.
- Tidak menyentuh repo JS (`oktz-md`) dan fixture parity-nya.

## Pendekatan

Dipilih: **katalog key eksplisit**, karena umur proyek panjang dan key harus
stabil walau teks sumber berubah.

Alternatif yang ditolak:
- Teks Indonesia sebagai key (gettext style): setiap perbaikan teks sumber
  memaksa migrasi key di semua file bahasa.
- Config-only (hanya gate + menu): badan plugin tetap Indonesia.

## Bentuk katalog

```
locales/
  id.json   # di-embed (include_str!); nilai = teks lama apa adanya
  en.json   # di-embed
  ja.json   # dibaca runtime dari OKTZ_LOCALE_DIR (default ./locales)
```

```json
{
  "sys.owner_only": "🔒 *Owner Only!* Hmph! ...",
  "cekbaik.tier.1": "Mantappp! kamu adalah orang paling Baik di dunia ini! 😇✨",
  "user.limit_sisa": "🔋 Limit berkurang {amount}. Sisa: {sisa}."
}
```

Namespace:
- `sys.*` — `Messages`, `error_template`, teks sistem pipeline/router.
- `meta.<plugin>.<field>` — `description`/`usage`/`example` untuk menu.
- `<plugin>.*` — badan plugin (`common.*` untuk helper bersama).

Key unik per plugin; teks identik di dua plugin tetap dapat key berbeda. Dedupe
hanya di dalam satu plugin. Nama plugin sudah dijamin unik oleh registry test.

Placeholder hanya `{nama}`. `%time%` lama dimigrasikan ke `{time}`; override
config yang dikirim operator tetap menerima `%time%` (kompatibilitas).
`{...}` yang bukan identifier dianggap teks biasa, jadi contoh JSON/kode di
dalam pesan tidak ditolak.

## Runtime

`lib/oktz-core/i18n.rs`:

```rust
pub struct Catalog { map: HashMap<Box<str>, Arc<str>> }
pub fn available() -> Vec<String>;            // embedded + scan OKTZ_LOCALE_DIR
pub fn normalize_lang(raw: &str) -> String;   // ""/tak dikenal → "id"
pub fn text(lang: &str, key: &'static str) -> Arc<str>;
pub fn fill(template: &str, vars: &[(&str, &str)]) -> String;
```

`Ctx::tr` me-resolve bahasa per pesan dan mengembalikan `Arc<str>` dari cache
(nilai yang sama → `Arc` yang sama, tanpa salinan). `Ctx` tidak menambah field,
jadi 1600+ literal `Ctx { .. }` di test tidak berubah:

```rust
impl Ctx {
    pub fn lang(&self) -> String;                    // grup → config → id
    pub fn tr(&self, key: &'static str) -> Arc<str>; // i18n::text(&self.lang(), key)
}
```

Tidak ada `Cow<'static, str>` dan tidak ada `Box::leak`. Eviction hanya
menjatuhkan `Arc<Catalog>` dari cache; `Arc<str>` yang sudah dipegang pemanggil
tetap hidup, jadi katalog tidak bisa dicabut di tengah render.

`Ctx::default()` (dipakai test) memakai katalog `id`, jadi semua test lama
melihat teks yang sama persis.

`Ctx::lang()`: `group_data.lang` (kalau kodenya dikenal) → `config.lang`
(`OKTZ_LANG`) → `id`.

## Cache bahasa

- Sumber: `id`/`en` = `&'static str` hasil `include_str!`; bahasa lain = file.
  "Restore dari storage" = parse ulang sumbernya, bukan serialisasi.
- `static CACHE: RwLock<Lru<Arc<Catalog>>>` dengan counter generasi.
- **Bahasa default dipin**: tidak pernah diusir.
- Bahasa lain LRU; kapasitas `i18n.cache_capacity`, default
  `min(4, jumlah bahasa tersedia)`. `.env`: `OKTZ_I18N_CACHE=4`.
- Miss = parse 50–200 KB → 1–3 ms, lalu masuk cache. Evict = drop `Arc`.
- Baca: `Ctx::tr` = satu `RwLock::read` + `HashMap::get` + clone `Arc` (bump
  refcount). Tanpa salin string; nilai yang sama selalu `Arc` yang sama.
- File rusak: warn sekali, ditandai gagal di cache (tidak di-parse ulang tiap
  pesan), fallback `en` → `id`. Key yang tidak ada di semua katalog juga hanya
  di-warn sekali.
- `available()` dihitung saat startup dan di-refresh saat `.lang` dipanggil,
  jadi operator bisa menaruh file bahasa baru tanpa restart.

Kapasitas 1 sengaja tidak dipakai: dua grup dengan bahasa berbeda akan
bergantian evict/parse tiap pesan (thrash). Dengan cap 4, kasus nyata (ID+EN)
tidak pernah evict.

## `.lang` per grup

`plugin/src/group/lang.rs`, `name = "lang"`, `category = "group"`,
`is_group = true`, `is_admin = true` (owner lolos lewat router).

- `.lang` → bahasa aktif + daftar kode tersedia (dari `available()`, bukan
  hardcode).
- `.lang <code>` → validasi kode ada di daftar dan katalognya bisa diparse
  (`is_loadable`, bukan sekadar file ada); tulis `Mutation::SetGroup { lang }`.
  File rusak ditolak supaya tidak dipilih lalu di-parse ulang tiap pesan.
- `.lang reset` → hapus key, jatuh ke default config.
- Balasan konfirmasi memakai bahasa baru (resolve `lang` sekali di awal
  handler).
- Private chat: command tidak tersedia, tetap default config.

Pesan deny dari router ikut bahasa grup: tambah
`fn lang_for(&self, chat: &str) -> Locale` ke `RouterContext`
(`lib/oktz-router/lib.rs:86`), dipakai di baris 156 menggantikan
`reason.message()`.

## Pesan sistem dan urutan menang

`Messages` sekarang tidak pernah sampai ke runtime: `Ctx` membawa `Runtime`
tanpa field `messages`, dan `lib/oktz-router/permission.rs:121` memakai
`Messages::default()`. Perbaikan sekaligus:

- `Runtime` dapat `lang: Locale` + `messages: Messages`.
- `Messages::default()` tetap mengembalikan teks ID lama (test `config.rs:1105`
  hijau). `Messages::for_lang(cat)` membangun nilai dari `sys.*`.
- Override operator menang per-field: `config.json`/`OKTZ_MESSAGES_JSON` di-parse
  ke struct `Option<String>` lalu di-merge di atas nilai katalog. Field kosong
  tidak pernah menghasilkan string kosong.
- `error_template`: `config.error_template` (kalau di-set) → `sys.error_template`
  → teks ID.
- `cooldown_text` memakai `fill` dan tetap mendukung `%time%` untuk override
  lama.

## Cakupan teks non-plugin

Ikut fase 2 (bukan fase 4): `ENERGI_EXCEEDED` dan fallback error-template di
`lib/oktz-wa/pipeline.rs`, teks AFK/only-this-group, dan balasan
proteksi/mode di `lib/oktz-router/group.rs`. Semuanya diberi key `sys.*`
dan diterjemahkan saat dirender, karena dibuat di luar plugin.

## Layer mana yang menerjemahkan

- **Plugin**: saat konstruksi, lewat `t!(ctx, keys::X)`. `Reply` tidak membawa
  key, jadi tidak ada terjemahan ganda di `render_reply`.
- **Sistem/router**: saat render, karena tidak ada `Ctx` plugin. `render_reply`
  tetap titik sisip untuk `sys.*`, bukan untuk teks plugin.

## Fase

1. **Infra** — `i18n.rs` (catalog/LRU/fill/available), `Ctx.locale` +
   `Ctx::tr`, `lang` di `Config`/`Runtime`, makro, `keys.rs` generator
   (`lib/oktz-core/examples/gen_i18n.rs`), uji: fallback, eviction, validasi
   placeholder, parity key id/en.
2. **Sistem + `.lang`** — `sys.*`, `Messages` merge, `Runtime.messages`,
   perbaikan router deny, `.lang`, `RouterContext::lang_for`.
3. **Menu** — `meta.*` untuk 837 deskripsi. Lookup dinamis
   (`meta.<plugin>.description`) karena renderer membaca `PluginMeta` runtime;
   atribut `#[plugin]` tidak diubah dan tetap jadi sumber teks ID.
4. **Badan plugin** — codemod untuk literal statis langsung, lalu helper.
   Cakupan jujur: hanya ~359 pemanggilan `Reply::text("...")` yang literal
   langsung; ~2.4k sisanya lewat variabel/`format!`/helper (`help()`,
   `format_*`), yang perlu meneruskan `&Ctx`/`lang` ke helper. Jadi fase ini
   batch manual, bukan "5.2k otomatis".
5. **EN** — isi `en.json`; `gen_i18n --check` memastikan key id/en sama.

Tiap batch fase 4: `cargo check` + test kategori itu. Nilai `id.json` disalin
dari literal lama apa adanya, jadi test yang meng-assert teks Indonesia tetap
hijau.

## Distribusi file bahasa

- `id` + `en` di-embed → tidak butuh apa pun di panel.
- Bahasa lain butuh `locales/<code>.json` di panel. Default: operator upload
  manual (`OKTZ_LOCALE_DIR` bisa menunjuk folder itu). Launcher tidak diubah,
  `release.yml` tidak menambah aset.
- Upgrade path kalau nanti perlu: aset release `locales.tar.gz` + ekstraksi
  launcher. Tidak dikerjakan sekarang.

## Batasan yang diterima

- Selama fase 4 berjalan, sebagian output plugin tetap Indonesia walau
  `lang=en`. Itu fallback yang benar, bukan bug.
- Terjemahan EN hasil batch AI perlu review manusia; katalog memisahkan teks
  dari kode supaya review tidak menyentuh Rust.
- `id.json`+`en.json` di-embed menambah ukuran binary (~0.5–1 MB).

## Risiko

- Codemod salah menempel (literal yang bukan teks balasan, mis. URL). Mitigasi:
  dry-run + review diff per kategori; hanya argumen `Reply::*`/`reply()` dan
  `let` lokal yang mengalir ke situ.
- Key drift. Mitigasi: test parity `keys.rs` ↔ `id.json` ↔ `en.json`.
- Thrash cache kalau banyak bahasa dipakai bersamaan. Mitigasi: pinned default
  + LRU 4 + env override.
