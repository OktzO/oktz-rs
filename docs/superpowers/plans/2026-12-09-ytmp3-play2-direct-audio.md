# `.ytmp3` + `.play2` audio langsung Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ganti link SaveTube yang mati dengan audio `googlevideo` dari InnerTube di `.ytmp3` dan `.play2`.

**Architecture:** `ytplayer` sudah memiliki request player `ANDROID_VR` untuk `.ytmp4`. Tambah satu fungsi pemilih audio di sana, lalu pakai dari kedua plugin. `.ytmp3` hanya meneruskan URL ke WA (tanpa buffer); `.play2` tetap mengunduh audio ke buffer karena audio ditanam di kartu HTML.

**Tech Stack:** Rust, `oktz-plugin-api`, `oktz-scraper`, `serde_json`, `oktz-plugins`.

**Spec:** `docs/superpowers/specs/2026-12-09-ytmp3-play2-direct-audio-design.md`

## Global Constraints

- Package plugin bernama `oktz-plugins` (bukan `oktz-plugin`).
- Jalankan iterasi dengan `CARGO_INCREMENTAL=0`; disk sandbox penuh kalau incremental aktif.
- `cargo fmt`, lalu scoped clippy pada file yang berubah: `cargo clippy -p oktz-plugins -p oktz-scraper -p oktz-plugin-api --all-targets --message-format short`. Repo punya ratusan warning bawaan; jangan pakai `-D warnings` global.
- Tanpa dependency baru. Tanpa komentar baru kecuali invariant/workaround.
- Identitas commit `OktzO <oktznih@outlook.com>`. Setiap push `main` wajib diikuti tag `v*` dan verifikasi aset Release.
- Jangan menyentuh file dirty milik user (`.env.example`, `jadibot*`, `pairing_run.rs`, `infojadibot.rs`, `gambar.rs`, `registry.rs`, `session_cleanup.rs`, `suitpvp.rs`).

## Review Focus

- `playabilityStatus != OK` / `LOGIN_REQUIRED` → tidak ada URL langsung, plugin jatuh ke backend lain tanpa panic. Test: Task 1 `status_bukan_ok_tanpa_audio`; Task 3 `galat_player_jatuh_ke_backend_lain`.
- SaveTube `/file/` tidak boleh menang balap `.ytmp3` lagi. Test: Task 2 `unduh_audio_cukup_dengan_player`.
- Audio `audio/mp4` harus jadi `format = "m4a"` (bukan `mp3`) supaya mimetype WA benar. Test: Task 2 `format_audio_diambil_dari_mime`.
- `.play2` gagal mengunduh URL langsung (403/HTML) → lanjut ke ytmp3.ing/`unduh_audio`, pesan galat menyebut tahap. Test: Task 3 `audiolangsung_gagal_jatuh_ke_ytmp3ing`.
- Tanpa audio sama sekali → `Err`, bukan URL kosong. Test: Task 1 `tanpa_audio_menjadi_error`.

---

### Task 1: Pemilih audio di `ytplayer`

**Files:**
- Modify: `lib/oktz-scraper/ytplayer.rs`

**Interfaces:**
- Consumes: konstanta `KEY`/`CLIENT`/`VERSI`, `format_dari`, `galat`, `resolve`.
- Produces: `pub fn resolve_audio(http: &dyn HttpGet, video_id: &str) -> Result<Format, HttpError>`.

- [ ] **Step 1: Tulis test gagal**

Tambah di modul test `ytplayer.rs`:
- `audio_mp4_dipilih_dari_adaptive`: stub `post_json` mengembalikan `playabilityStatus: OK` + `adaptiveFormats` berisi video mp4, `audio/mp4` itag 140, `audio/webm` itag 251. Assert `resolve_audio(...).unwrap().itag == 140` dan `.mime.contains("audio/mp4")`.
- `tanpa_audio_menjadi_error`: hanya video → `assert!(resolve_audio(...).is_err())`.
- `status_bukan_ok_tanpa_audio`: `status: LOGIN_REQUIRED` → `is_err()`.

- [ ] **Step 2: Verifikasi merah**

Run: `cargo test -p oktz-scraper ytplayer`
Expected: gagal, `cannot find function resolve_audio`.

- [ ] **Step 3: Implementasi**

Faktor request POST dari `resolve` ke `fn player(http: &dyn HttpGet, video_id: &str) -> Result<Value, HttpError>` supaya tidak diduplikasi. `resolve_audio` memanggil `player`, lalu memilih entri `adaptiveFormats` dengan `mime.starts_with("audio/")`, utamakan yang `contains("audio/mp4")`, lalu yang pertama. Tolak bila `url` kosong. `Format` sudah punya semua field yang diperlukan.

- [ ] **Step 4: Verifikasi hijau**

Run: `cargo test -p oktz-scraper ytplayer`
Expected: semua test lulus (9 total).

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-scraper/ytplayer.rs
git commit -m "feat(scraper): pemilih audio langsung YouTube"
```

---

### Task 2: `.ytmp3` pakai audio langsung

**Files:**
- Modify: `plugin/src/download/ytmp3.rs`

**Interfaces:**
- Consumes: `oktz_scraper::ytplayer::resolve_audio`, `AudioDownload`, `kanonik`, `mimetype_for`.
- Produces: `pub(crate) fn unduh_langsung(ctx: &Ctx, url: &str) -> Result<AudioDownload, ()>`; `unduh_audio` dengan backend `[unduh_langsung, unduh_ytdl, unduh_izuka, unduh_nexray]`.

- [ ] **Step 1: Tulis test gagal**

- `unduh_audio_cukup_dengan_player`: `Ctx` dengan stub yang hanya menjawab `POST youtubei/v1/player` (GET apa pun gagal). Assert `unduh_audio(&ctx, "https://youtube.com/watch?v=dQw4w9WgXcQ")` sukses. Sebelum perubahan ini semua backend lain offline → `Err`.
- `format_audio_diambil_dari_mime`: stub player sama; assert `audio.format == "m4a"` dan `mimetype_for(&audio.format) == "audio/mp4"`.

Siapkan stub player lokal di modul test (boleh salin bentuk `StubPlayer` dari `plugin/src/download/ytmp4.rs`), dengan `playabilityStatus: OK`, `adaptiveFormats: [{itag:140,height:0,mimeType:"audio/mp4; codecs=\"mp4a.40.2\"",url:"https://rr1.googlevideo.com/audioplayback?itag=140"}]`.

- [ ] **Step 2: Verifikasi merah**

Run: `cargo test -p oktz-plugins ytmp3`
Expected: gagal, `cannot find function unduh_langsung` / `unduh_audio` mengembalikan `Err`.

- [ ] **Step 3: Implementasi**

`unduh_langsung` memanggil `resolve_audio(ctx.http.as_ref(), &kanonik(url)?)`, memetakan `mimeType` lewat `format_from_mime` menjadi `format`, dan mengembalikan `AudioDownload { title: String::new(), format, url }`. Pasang sebagai elemen pertama array `backend` di `unduh_audio`; hapus `unduh_savetube` dari array dan hapus fungsi tersebut. Biarkan `unduh_audio_nexray` apa adanya. Perbarui komentar doc `unduh_audio` yang menyebut Savetube.

- [ ] **Step 4: Verifikasi hijau**

Run: `cargo test -p oktz-plugins ytmp3`
Expected: semua test lulus.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/download/ytmp3.rs
git commit -m "fix(ytmp3): audio langsung dari YouTube, buang SaveTube"
```

---

### Task 3: `.play2` pakai audio langsung lebih dulu

**Files:**
- Modify: `plugin/src/search/play2.rs`

**Interfaces:**
- Consumes: `crate::download::ytmp3::unduh_langsung`, `unduh_buffer`, `sebab: Vec<String>`, `stub_sukses`/`stub_dengan_audio` di test.
- Produces: perilaku `proses` dengan urutan: audio langsung → ytmp3.ing → `unduh_audio`.

- [ ] **Step 1: Tulis test gagal**

- `audiolangsung_dipakai_lebih_dulu`: stub player + `HASIL` + `LIRIK` + audio biner di `https://rr1.googlevideo.com/...`; panggil `run_http(stub, "another love tom odell")`. Assert reply sequence sukses dan `stub.seen` berisi `youtubei/v1/player` serta URL googlevideo, dan TIDAK ada `savetube`/`ytmp3.ing`.
- `audiolangsung_gagal_jatuh_ke_ytmp3ing`: stub player mengembalikan `status: LOGIN_REQUIRED`; ytmp3.ing tersedia (CSRF + POST multipart → base64 URL audio). Assert tetap sukses, `stub.seen` berisi `ytmp3.ing`, dan tidak panic.

Perluas `Stub` test dengan penanda `googlevideo` yang mengembalikan `self.audio` seperti cabang `cdn.example`, dan `post_multipart` yang menjawab JSON ytmp3.ing.

- [ ] **Step 2: Verifikasi merah**

Run: `cargo test -p oktz-plugins play2`
Expected: test baru gagal karena `proses` masih memanggil savetube dulu.

- [ ] **Step 3: Implementasi**

Di `proses`, ganti blok `savetube_download` dengan:
```rust
let langsung = match unduh_langsung(ctx, &video.url) {
    Ok(a) => unduh_buffer(ctx, &a.url).ok(),
    Err(()) => None,
};
let mut audio_utama = langsung;
```
Biarkan blok ytmp3.ing yang ada (hanya jalan kalau `audio_utama.is_none()`), lalu blok `unduh_audio` yang ada. Tambah `sebab` bila perlu supaya galat tetap informatif. Perbarui dua komentar header yang menyebut savetube sebagai jalur utama/fallback.

- [ ] **Step 4: Verifikasi hijau**

Run: `cargo test -p oktz-plugins play2`
Expected: semua test lulus.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/search/play2.rs
git commit -m "fix(play2): unduh audio langsung dari YouTube"
```

---

### Task 4: Verifikasi akhir dan rilis

**Files:**
- Tidak ada perubahan kode; hanya `docs/superpowers/specs/2026-12-09-ytmp3-play2-direct-audio-design.md` dan plan ini bila perlu disesuaikan.

**Interfaces:**
- Consumes: hasil Task 1–3.
- Produces: `main` ter-push, tag `v*`, Release dengan `oktz-linux-x64-static` dan `oktz-linux-x64`.

- [ ] **Step 1: Cek focused**

```bash
cargo fmt --check
CARGO_INCREMENTAL=0 cargo test -p oktz-scraper ytplayer
CARGO_INCREMENTAL=0 cargo test -p oktz-plugins ytmp3
CARGO_INCREMENTAL=0 cargo test -p oktz-plugins play2
CARGO_INCREMENTAL=0 cargo clippy -p oktz-plugins -p oktz-scraper -p oktz-plugin-api --all-targets --message-format short 2>&1 | grep -E 'ytplayer\.rs|ytmp3\.rs|play2\.rs'
```
Expected: bersih pada file yang berubah.

- [ ] **Step 2: Review seluruh branch**

Subagent reviewer membaca diff dari base sebelum Task 1 sampai HEAD, dengan Review Focus di atas. Tangani temuan penting dengan TDD sebelum rilis.

- [ ] **Step 3: Commit docs, push, rilis**

```bash
git add docs/superpowers/specs/2026-12-09-ytmp3-play2-direct-audio-design.md docs/superpowers/plans/2026-12-09-ytmp3-play2-direct-audio.md
git commit -m "docs: desain dan plan direct audio ytmp3 play2"
git push origin main
```
Tunggu `ci.yml` sukses. Push tag `v*` baru, tunggu `release.yml` sukses, verifikasi aset `oktz-linux-x64-static` dan `oktz-linux-x64` ada di Release.
