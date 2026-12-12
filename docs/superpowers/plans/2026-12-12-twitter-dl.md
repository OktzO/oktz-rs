# Twitter/X Downloader Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Tambah command `.xdl` / `.x` / `.twitter` yang mengunduh video dan foto satu post X/Twitter lewat syndication API dengan fallback fxtwitter.

**Architecture:** Satu fungsi scraper baru `x_dl` di `lib/oktz-scraper/twitter.rs` (1 GET syndication, fallback 1 GET fxtwitter) yang mengembalikan `serde_json::Value` ternormalisasi. Plugin tipis di `plugin/src/download/twitterdl.rs` memetakan hasil ke `Reply`.

**Tech Stack:** Rust, `oktz-plugin-api` (`HttpGet`, `HttpCall`, `Reply`, `MediaSource`), `serde_json`.

**Spec:** `docs/superpowers/specs/2026-12-12-twitter-dl-design.md`

## Global Constraints

- Identitas commit `OktzO <oktznih@outlook.com>`; hook di `.githooks`.
- Tanpa dependency baru.
- Tanpa komentar yang menjelaskan hal jelas.
- `cargo fmt`, `cargo clippy --release --all-targets`, `cargo test -p oktz-scraper twitter` + `cargo test -p oktz-plugins twitterdl` sebelum commit (test penuh di CI).
- Binary rilis lewat tag `v*`; jangan build release lokal.

## Review Focus

- Link share X (`?s=46&t=...`) dan `mobile.twitter.com` tetap menghasilkan ID yang benar.
- Tweet tanpa media (teks saja) harus balas "tidak ada media", bukan error sistem.
- Tweet privat/dihapus/NSFW: syndication balas `{}` → fallback fxtwitter; keduanya gagal → pesan gagal rapi.
- `animated_gif` harus dikirim sebagai video yang diputar berulang, bukan gambar.
- Lebih dari satu media tidak boleh hilang diam-diam (harus terkirim berurutan).
- Caption panjang tidak boleh melewati batas caption WhatsApp (~1024 char).

---

### Task 1: Scraper `x_dl`

**Files:**
- Modify: `lib/oktz-scraper/twitter.rs` (tambah fungsi + test di modul test yang sudah ada)

**Interfaces:**
- Produces: `pub fn x_dl(http: &dyn HttpGet, url: &str) -> Result<Value, HttpError>`.
  Nilai balasan: `{ "id": String, "author": String /*@screen_name*/, "name": String, "text": String, "media": [ { "type": "video"|"gif"|"image", "url": String } ] }`.
- Produces (internal, dipakai test): `fn tweet_id(url: &str) -> Option<String>`.

- [ ] **Step 1: Tulis test yang gagal**

Test di `mod tests` `lib/oktz-scraper/twitter.rs`:
- `tweet_id_menerima_semua_bentuk_link`: `https://x.com/a/status/123?s=46&t=x`, `https://twitter.com/a/statuses/123`, `https://mobile.twitter.com/a/status/123/video/1` → `Some("123")`; `https://example.com/a/status/123` dan `https://x.com/a` → `None`.
- `syndication_video_memilih_bitrate_tertinggi`: `StubHttp::baru(vec![StubHttp::isi(&json!({"__typename":"Tweet","text":"halo","user":{"screen_name":"bob","name":"Bob"},"mediaDetails":[{"type":"video","video_info":{"variants":[{"content_type":"application/x-mpegURL","url":"https://v/m.m3u8"},{"content_type":"video/mp4","bitrate":256000,"url":"https://v/low.mp4"},{"content_type":"video/mp4","bitrate":2176000,"url":"https://v/high.mp4"}]}},{"type":"photo","media_url_https":"https://p/a.jpg"}]}).to_string())])`, lalu assert media = `[video high.mp4, image a.jpg]` dan hanya 1 request.
- `syndication_kosong_jatuh_ke_fxtwitter`: balasan pertama `"{}"`, kedua `{"code":200,"tweet":{"text":"t","author":{"screen_name":"bob","name":"Bob"},"media":{"videos":[{"type":"gif","url":"https://f/g.mp4"}],"photos":[{"url":"https://f/a.jpg"}]}}}` → media `[gif, image]`, 2 request, request kedua URL `https://api.fxtwitter.com/status/123`.
- `tanpa_media_tidak_memanggil_fallback`: syndication valid tanpa `mediaDetails` → `media` kosong dan hanya 1 request.
- `dua_sumber_gagal_mengembalikan_err`: dua `StubHttp::galat`.
- `animated_gif_jadi_type_gif`: varian mp4 di `mediaDetails[].type = "animated_gif"` → `type == "gif"`.

- [ ] **Step 2: Jalankan, pastikan gagal**

Run: `cargo test -p oktz-scraper twitter::tests::tweet_id -- --nocapture`
Expected: gagal kompilasi, `x_dl`/`tweet_id` belum ada.

- [ ] **Step 3: Implementasi**

- `tweet_id`: cari `/status/` lalu `/statuses/` pada URL; ambil digit setelahnya; host harus mengandung `twitter.com`, `x.com`, `fxtwitter.com`, `vxtwitter.com`, atau `fixupx.com`.
- `x_dl`: `tweet_id` → GET `https://cdn.syndication.twimg.com/tweet-result?id={id}&lang=id&token={hex_acak(16)}` dengan UA modul. Parse bila `__typename == "Tweet"`.
  - `mediaDetails[]`: `type == "video"`/`"animated_gif"` → pilih `video_info.variants` dengan `content_type == "video/mp4"` dan bitrate terbesar; `"photo"` → `media_url_https` (fallback `url`).
  - `author` = `user.screen_name`, `name` = `user.name`, `text` = `text`.
- Fallback bila respons bukan Tweet valid: GET `https://api.fxtwitter.com/status/{id}`. `code == 200` dan `tweet` objek → `tweet.text`, `tweet.author.screen_name`/`name`, `tweet.media.videos[]` (`type == "gif"` → gif) + `tweet.media.photos[]`.
- Dua-duanya gagal → `Err(HttpError { message })` singkat.

- [ ] **Step 4: Test hijau**

Run: `cargo test -p oktz-scraper twitter::tests`
Expected: semua PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-scraper/twitter.rs
git commit -m "feat(scraper): unduh media X lewat syndication dengan fallback fxtwitter"
```

### Task 2: Plugin `.xdl`

**Files:**
- Create: `plugin/src/download/twitterdl.rs`
- Modify: `plugin/src/download/mod.rs` (`pub mod twitterdl;` urut alfabet)

**Interfaces:**
- Consumes: `oktz_scraper::twitter::x_dl`.
- Produces: plugin `twitterdl`, alias `["xdl", "x", "twitter"]`.

- [ ] **Step 1: Tulis test plugin yang gagal**

Di `plugin/src/download/twitterdl.rs`, `mod tests` dengan `Stub` seperti `threaddl.rs`:
- registrasi: name `twitterdl`, alias `["xdl","x","twitter"]`, category `download`, usage `.xdl <url>`.
- link bukan X (`""`, `"halo"`) → teks contoh, 0 request.
- satu video → `Reply::Video`, caption memuat `@bob` dan teks tweet, reaction `✅`.
- 4 foto → `Reply::Sequence` (teks + 4 media).
- `x_dl` gagal (dua stub error) → teks gagal + reaction `❌`.
- tweet tanpa media → teks "tidak ada media" + reaction `❌`.

- [ ] **Step 2: Jalankan, pastikan gagal**

Run: `cargo test -p oktz-plugins twitterdl`
Expected: module belum ada.

- [ ] **Step 3: Implementasi**

- Metadata: `cooldown = 10`, `energi = 1`, group/private/owner/premium/admin sesuai `threaddl`.
- Validasi link: kosong atau tanpa ID X → `BAD_LINK` (`.xdl https://x.com/user/status/123`), 0 request.
- Panggil `x_dl`; `Err` → pesan gagal + `❌`.
- `media` kosong → `TIDAK_ADA_MEDIA` + `❌`.
- Caption: header, `👤 *Author*: Name (@user)`, teks tweet dipotong ke 600 char + `…`, jumlah media. Video dengan `type == "gif"` → `Reply::video_gif`.
- Satu media → `Reply::image`/`Reply::video`/`Reply::video_gif` + caption. Banyak media → `Reply::sequence`: teks caption dulu, lalu media dengan caption kosong.
- Warnai reaction `✅`.

- [ ] **Step 4: Test hijau**

Run: `cargo test -p oktz-plugins twitterdl`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/download/twitterdl.rs plugin/src/download/mod.rs
git commit -m "feat(download): plugin .xdl/.x/.twitter"
```

### Task 3: Verifikasi + rilis

- [ ] **Step 1: Format & lint**

Run: `cargo fmt --all && cargo clippy --release --all-targets -- -D warnings`
Expected: bersih.

- [ ] **Step 2: Test paket terdampak**

Run: `cargo test -p oktz-scraper && cargo test -p oktz-plugins`
Expected: PASS.

- [ ] **Step 3: Uji jaringan nyata (opsional, butuh URL publik)**

Run: `OKTZ_TEST_TWITTER_URL=https://x.com/<user>/status/<id> cargo test -p oktz-plugins twitterdl_live -- --ignored`
Expected: PASS atau lewati bila env tidak diisi.

- [ ] **Step 4: Push + rilis**

```bash
git push origin main
git tag -a v<versi> -m "v<versi>"
git push origin v<versi>
```
Expected: `ci.yml` dan `release.yml` sukses, asset `oktz-linux-x64-static` terbaru di Release.
