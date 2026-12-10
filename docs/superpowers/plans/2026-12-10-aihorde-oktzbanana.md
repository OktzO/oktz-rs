# AI Horde untuk `.oktzbanana` + pindah fallback openmedia

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `.oktzbanana` memakai AI Horde sebagai backend utama dengan `clotheschange` sebagai fallback, dan fallback `openmedia` pindah ke `.nanobanana`.

**Architecture:** Modul scraper baru `aihorde` membungkus API img2img AI Horde (submit asinkron → poll → ambil hasil base64), dengan timeout dan pembatalan. Plugin `oktzbanana` memanggilnya lebih dulu, lalu `clotheschange`. `nanobanana` menambah `openmedia` setelah `live3d`.

**Tech Stack:** Rust, `oktz_plugin_api::{HttpGet, HttpCall}`, `oktz_plugin_api::gambar` (konversi webp), `serde_json`, tanpa dependency baru.

**Spec:** `docs/superpowers/specs/2026-12-10-aihorde-oktzbanana-design.md`

## Global Constraints
- Tanpa dependency baru.
- API key Horde opsional dari env `OKTZ_HORDE_KEY` (default anonim `0000000000`), model dari `OKTZ_HORDE_MODEL`.
- `.play`, pipeline WA, dan plugin lain tidak disentuh.
- `cargo fmt` dan `cargo clippy` bersih pada file yang diubah.
- Disk mesin terbatas: jalankan test per paket, bukan seluruh workspace sekaligus.

## Review Focus
- Server membalas 2xx tanpa `id` → `Err` dengan pesan, bukan panic.
- `faulted` muncul di `check` maupun `status` → `Err`, tidak pernah mengirim gambar kosong.
- Waktu habis → `DELETE /v2/generate/status/{id}` dikirim, lalu `Err`; plugin jatuh ke `clotheschange`.
- `generations[0].img` bukan base64 valid/kosong → `Err`, bukan panic.
- Gambar sumber bukan gambar yang bisa didecode → `Err` sebelum request jaringan; plugin menampilkan pesan gagal.

---

### Task 1: Modul `aihorde` dasar (helper + ukuran + payload)

**Files:**
- Create: `lib/oktz-scraper/aihorde.rs`
- Modify: `lib/oktz-scraper/lib.rs` (tambah `pub mod aihorde;`)

**Interfaces:**
- Produces: `pub fn img2img(http: &dyn HttpGet, gambar: &[u8], prompt: &str) -> Result<Vec<u8>, HttpError>` (dipakai Task 3), internal `base64_encode`, `base64_deskep`, `ukuran`, `payload`, `img2img_dengan`.

- [ ] **Step 1: Tulis test gagal** di modul test `aihorde.rs`:
  - `base64_bolak_balik`: `base64_deskep(&base64_encode(b"GAMBAR")) == b"GAMBAR"` dan padding benar.
  - `ukuran_dibatasi_1024_kelipatan_64`: sumber 500×300 → `(512, 320)`; 3000×2000 → maks 1024 → `(1024, 640)`; 100×50 → `(128, 64)`.
- [ ] **Step 2: Verifikasi merah** — `cargo test -p oktz-scraper aihorde` gagal (modul belum ada).
- [ ] **Step 3: Implementasi** `aihorde.rs`:
  - base64 encode/decode lokal (pola `gemini.rs`).
  - `fn ukuran(gambar: &[u8]) -> Result<(u32,u32), HttpError>`: `gambar::dimensi`, skala maks 1024, bulatkan tiap sisi ke kelipatan 64 (`max(64)`).
  - `fn payload(gambar_b64: &str, prompt: &str, w: u32, h: u32) -> Value` dengan `params {width, height, steps: 30, denoising_strength: 0.65, cfg_scale: 6.5, sampler_name: "k_euler_a"}`, `source_processing: "img2img"`, `nsfw: true`, `censor_nsfw: false`, `models` dari env.
  - `pub fn kunci_api() -> String`, `pub fn model() -> Option<String>`.
- [ ] **Step 4: Verifikasi hijau** lalu commit `feat(scraper): modul dasar AI Horde`.

### Task 2: `img2img` alur penuh (submit → poll → hasil / batal)

**Files:**
- Modify: `lib/oktz-scraper/aihorde.rs` (test + implementasi)

**Interfaces:**
- Consumes: helper Task 1.
- Produces: `pub fn img2img(...)`; internal `fn img2img_dengan(http, gambar, prompt, tidur: &dyn Fn(u64), batas: u32) -> Result<Vec<u8>, HttpError>`.

- [ ] **Step 1: Tulis test gagal** dengan stub `HttpGet` berurutan (rekam url + header + body):
  - `img2img_mengirim_payload_dan_mengambil_hasil`: urutan `POST async {"id":"abc"}` → `GET check {"done":true}` → `GET status {"generations":[{"img":"<b64>GAMBAR</b64>"}]}`. Assert hasil `b"GAMBAR"`, request pertama `.../generate/async` dengan header `apikey`, body JSON memuat `"source_processing":"img2img"` dan `"source_image"`.
  - `tanpa_id_menjadi_error`: async `{}` → `is_err()`.
  - `faulted_menjadi_error`: check `{"faulted":true}` → `is_err()`.
  - `waktu_habis_membatalkan`: check selalu `{"done":false}` dengan `batas=2`, `tidur` no-op → `is_err()` dan stub melihat `DELETE .../generate/status/abc`.
- [ ] **Step 2: Verifikasi merah**.
- [ ] **Step 3: Implementasi** `img2img_dengan`: konversi sumber `gambar::sharp` → `ke_webp(90)` → base64; POST; loop check (tidur antar poll); `faulted` → error; selesai → GET status; `faulted`/tanpa img → error; decode base64. Habis batas → `HttpCall::new(HttpMethod::Delete, status_url)` (abaikan hasil) lalu error. `img2img` memakai `thread::sleep` dan `BATAS_POLL = 40`.
- [ ] **Step 4: Verifikasi hijau** lalu commit `feat(scraper): img2img AI Horde dengan timeout dan batal`.

### Task 3: `.oktzbanana` pakai AI Horde utama, buang openmedia

**Files:**
- Modify: `plugin/src/ai/oktzbanana.rs`

**Interfaces:**
- Consumes: `oktz_scraper::aihorde::img2img`.

- [ ] **Step 1: Tulis test gagal** (perbarui stub urutan):
  - `sukses_kirim_gambar_byte`: urutan Horde (async → check done → status img) → assert bytes dan request pertama `/generate/async`.
  - `fallback_ke_clotheschange_kalau_horde_gagal`: Horde gagal (mis. async 500) lalu urutan clotheschange → assert sukses dan ada URL clotheschange.
  - `quoted_dipakai_kalau_tidak_ada_media_trigger` dan `unduh_gagal_kembalikan_pesan_gagal` disesuaikan.
  - Hapus asersi/test yang menyebut openmedia.
- [ ] **Step 2: Verifikasi merah**.
- [ ] **Step 3: Implementasi**: `aihorde::img2img(...).or_else(|e| { warn; clotheschange::edit(...) })`, hapus import `openmedia`, sesuaikan deskripsi/help.
- [ ] **Step 4: Verifikasi hijau** lalu commit `feat(oktzbanana): AI Horde utama, clotheschange fallback`.

### Task 4: `.nanobanana` openmedia fallback

**Files:**
- Modify: `plugin/src/ai/nanobanana.rs`

**Interfaces:**
- Consumes: `oktz_scraper::openmedia::edit`.

- [ ] **Step 1: Tulis test gagal**:
  - `fallback_openmedia_kalau_live3d_gagal`: stub live3d gagal lalu urutan openmedia sukses → assert bytes dan URL hf.space terlihat.
  - `semua_gagal_kembalikan_pesan_kendala` (test `live3d_gagal_kembalikan_pesan_kendala` diperbarui: kedua backend gagal).
- [ ] **Step 2: Verifikasi merah**.
- [ ] **Step 3: Implementasi**: `live3d(...).or_else(|e| { warn; openmedia::edit(...) })`.
- [ ] **Step 4: Verifikasi hijau** lalu commit `feat(nanobanana): fallback openmedia`.

### Task 5: Verifikasi akhir

- [ ] `cargo fmt --check`
- [ ] `CARGO_INCREMENTAL=0 cargo test -p oktz-scraper` (468+ test)
- [ ] `CARGO_INCREMENTAL=0 cargo test -p oktz-plugins` (7241+ test)
- [ ] `CARGO_INCREMENTAL=0 cargo clippy -p oktz-scraper -p oktz-plugins --all-targets --message-format short 2>&1 | grep -E 'aihorde\.rs|oktzbanana\.rs|nanobanana\.rs'`
- [ ] Commit docs desain + plan, laporkan hasil.
