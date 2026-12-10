# ClothesChange .oktzbanana Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `.oktzbanana` memakai API `clotheschange.ai` sebagai provider utama dan Gradio HF Qwen sebagai fallback.

**Architecture:** Satu modul scraper baru `clotheschange.rs` meniru alur API situs: ambil secret, upload gambar lewat presigned PUT, buat creation bertanda tangan HMAC, poll history, unduh hasil. Plugin hanya memilih provider: ClothesChange dulu, `openmedia` kalau `Err`.

**Tech Stack:** Rust, `oktz-plugin-api` (`HttpGet`/`HttpCall`), `serde_json`, `base64`, `rand`, `rsa`, `sha2`, `hmac`.

**Spec:** `docs/superpowers/specs/2026-12-09-clotheschange-oktzbanana-design.md`

## Global Constraints

- Identitas commit: `OktzO <oktznih@outlook.com>` untuk author dan committer.
- Jangan ubah command, meta, cooldown, reaction, atau format balasan `.oktzbanana`.
- Jangan menambah klien jaringan baru; semua lewat `HttpGet`.
- Jangan commit secret/token/sesi. API key situs tidak ada; kunci RSA yang ditanam memang publik di bundle JS situs.
- `cargo fmt` dan `cargo clippy --release --all-targets` wajib bersih sebelum commit.
- Build/test berat di CI; lokal cukup `cargo test -p oktz-scraper` dan `cargo check -p oktz-plugins` (atau target terkait).

## Review Focus

- Secret hilang/berubah bentuk: `edit` harus `Err`, bukan panic, supaya fallback jalan.
- Upload PUT gagal: `Err` dan fallback, bukan mengirim `creation/request` dengan URL kosong.
- History memuat creation lain: cari `creation_id` yang dibuat, jangan ambil item pertama.
- Status `-1` / result kosong: `Err` cepat, jangan poll sampai timeout.
- Dua provider gagal: plugin tetap menampilkan pesan ramah; pesan kuota hanya dipakai kalau error terakhir menyebut quota.

---

### Task 1: Modul scraper `clotheschange`

**Files:**
- Create: `lib/oktz-scraper/clotheschange.rs`
- Modify: `lib/oktz-scraper/lib.rs` (tambah `pub mod clotheschange;`)
- Modify: `lib/oktz-scraper/Cargo.toml` (deps)
- Test: `lib/oktz-scraper/clotheschange.rs` (`#[cfg(test)]`)

**Interfaces:**
- Consumes: `oktz_plugin_api::{HttpCall, HttpError, HttpGet, HttpResponse}`, `crate::unggah::mime_gambar`.
- Produces: `pub fn edit(http: &dyn HttpGet, gambar: &[u8], prompt: &str) -> Result<Vec<u8>, HttpError>`.

- [ ] **Step 1: Tambah dependency**

Di `lib/oktz-scraper/Cargo.toml`:

```toml
rsa = { version = "0.9", features = ["sha2"] }
sha2 = "0.10"
hmac = "0.12"
```

- [ ] **Step 2: Tulis test yang gagal**

Di `clotheschange.rs` tambahkan test:

```rust
#[test]
fn tanda_tangan_cocok_dengan_contoh_situs() {
    let secret = b"00da6620360dd8ef6baca56386eba6f2b097700e1795a443d7ef46993ff7655b";
    let body = r#"{"app_code":"image_to_image","model_code":"clothes_change_ai","media_urls":["https://cc.stormforce.live/client/upload/x.png"],"user_prompt":"make it blue","output_count":1,"token_type":"free"}"#;
    let (ts, sig) = tanda_tangan(&secret, "POST", "/v6.0/api/creation/request", body, "26b480292c72b05134c2a9b50cd01cae", "1796856418").unwrap();
    assert_eq!(ts, "1796856418");
    assert_eq!(sig, "58591f5296e8e6d911a7dfbddf8975bb361c66f9fcfc1fd7fcd1c9ece461062d");
}

#[test]
fn secret_rsa_oaep_terdekripsi() {
    let enc = BASE64_SECRET_CONTOH;
    let secret = dekripsi_secret(enc).unwrap();
    assert_eq!(secret, b"00da6620360dd8ef6baca56386eba6f2b097700e1795a443d7ef46993ff7655b".to_vec());
}
```

Gunakan `BASE64_SECRET_CONTOH` = nilai header `x-next-secret` yang sudah ditangkap:

```
rdG9ZHTdSe179kpFblHmg3ZUHc7pAHN07KToaYVGcZsQ9mXLVzk1xNsw80AvETaDsVtY+Yf/XjqauXJno8+brEQYy3wW3j76/UfcmghUTOoOWcv2Xdsn/Raxp5jOAUDgd5abfFcl1dMMqbrodUizmmkYrz1XwTrbSubirtJ1Ss0tLhCvfudrQunJPvkF+EWyI2wAnKwYn3dvXv1nBOx2QMv9eg99eb89Yrn3OrXydj4k7i5RgRtrJ8cHy5jeUUHQyUiTiUcAUIjjWId7idpAkauJ28Jxom5izMt97phb6pCLPGqbiXZmF7SLYEK5zbMGncprJFm8XOosmI+lBtcT7A==
```

- [ ] **Step 3: Jalankan test, pastikan gagal**

Run: `cargo test -p oktz-scraper clotheschange`
Expected: FAIL karena `tanda_tangan`/`dekripsi_secret` belum ada.

- [ ] **Step 4: Implementasi helper**

Signature helper:

```rust
fn tanda_tangan(secret: &[u8], metode: &str, path: &str, body: &str, identitas: &str, ts: &str)
    -> Result<(String, String), HttpError>
```

- `edit` mengisi `ts` = detik Unix saat ini (`chrono::Utc::now().timestamp()`).
- Test mengisi `ts` tetap `"1796856418"`.
- Pesan = `format!("{ts}\n{metode}\n{path}\n{sha256_hex(body)}\n{identitas}")`.
- Signature = HMAC-SHA256 hex dari `secret`.
- `sha256_hex` = hex dari `Sha256::digest(bytes)`.

Decrypt helper:

```rust
fn dekripsi_secret(encrypted_base64: &str) -> Result<Vec<u8>, HttpError>
```

- Decode base64 standar.
- `RsaPrivateKey::from_pkcs8_der(&base64::decode(PRIVATE_KEY_DER_B64)?)`.
- `key.decrypt(Oaep::new::<Sha256>(), &encrypted)`.
- Semua error dipetakan ke `HttpError { message: format!("clotheschange: {e}") }`.

`PRIVATE_KEY_DER_B64` = isi PEM tanpa header/footer, sudah tersedia di spec/recon. Jangan tulis PEM utuh.

- [ ] **Step 5: Implementasi `edit`**

Urutan:

```rust
pub fn edit(http: &dyn HttpGet, gambar: &[u8], prompt: &str) -> Result<Vec<u8>, HttpError>
```

1. `identitas = identitas()` dari pool 50 ID browser-registered, rotasi `AtomicUsize`.
2. `secret = ambil_secret(http, &identitas)?` — GET `https://clotheschange.ai/v6.0/api/creation/image/models`, header `X-Identity-Id`, `Referer: https://clotheschange.ai/ai-photo-editor`; cari header `x-next-secret` case-insensitive.
3. `suffix = suffix_mime(mime_gambar(gambar))` (`png`/`jpg`/`webp`; default `jpg`).
4. GET `/v6.0/api/creation/file/upload/request?count=1&file_suffix={suffix}` dengan header sama → `data[0]`.
5. PUT URL itu dengan body `gambar` mentah dan `Content-Type: {mime}`.
6. URL final = buang query (`split('?').next()`).
7. Body create = JSON compact:
   `{"app_code":"image_to_image","model_code":"clothes_change_ai","media_urls":[url],"user_prompt":prompt,"output_count":1,"token_type":"free"}`
8. Tanda tangani POST `/v6.0/api/creation/request`, kirim body mentah + `Content-Type: application/json`, `X-Identity-Id`, `Referer`, `X-Timestamp`, `X-Signature`. Kirim lewat `HttpGet::post_h2` (server menolak HTTP/1.1 dengan `601`).
9. Ambil `creation_id`.
10. Poll tiap 3 detik maks 120 detik: GET `/v6.0/api/creation/history?page_no=1&page_size=20`; cari item `creation_id` sama.
    - `task.status == 2` dan `result_url` tidak kosong → lanjut.
    - `task.status == -1` → `Err` dengan `failure_code` bila ada.
    - selain itu tidur 3 detik lalu ulang.
11. GET `result_url` → `Vec<u8>`; kosong = `Err`.

Helper HTTP:

```rust
fn ambil(http: &dyn HttpGet, req: HttpCall) -> Result<HttpResponse, HttpError>
```

Status `>= 400` → ambil `message`/`error` JSON bila ada, selain itu `HTTP {status}`; prefix `clotheschange {status}: `.

- [ ] **Step 6: Tulis test alur penuh**

Stub `HttpGet` yang menyimpan `(method, url, headers, body)` dan mengembalikan urutan:

1. models, dengan header `x-next-secret: <BASE64_SECRET_CONTOH>`.
2. upload request → `{"code":0,"data":["https://cdn/up.png?expiry=1&sig=2"]}`.
3. PUT upload → `{"success":true}`.
4. create → `{"code":0,"data":{"creation_id":"c1","status":0}}`.
5. history → `{"code":0,"data":{"list":[{"creation_id":"c1","list":[{"status":2,"result_url":"https://cdn/out.png"}]}]}}`.
6. hasil → byte `GAMBAR`.

Assert: `edit(...) == b"GAMBAR"`; request PUT memakai URL tanpa query? (PUT memakai URL presigned penuh); body create memuat `image_to_image` dan prompt; header `X-Signature` ada.

- [ ] **Step 7: Jalankan test**

Run: `cargo test -p oktz-scraper clotheschange`
Expected: PASS.

- [ ] **Step 8: Commit**

```bash
git add lib/oktz-scraper/Cargo.toml lib/oktz-scraper/lib.rs lib/oktz-scraper/clotheschange.rs
git commit -m "feat(scraper): add clotheschange image editor provider"
```

---

### Task 2: Fallback di plugin `.oktzbanana`

**Files:**
- Modify: `plugin/src/ai/oktzbanana.rs`
- Test: `plugin/src/ai/oktzbanana.rs` (`#[cfg(test)]`)

**Interfaces:**
- Consumes: `oktz_scraper::clotheschange::edit`, `oktz_scraper::openmedia::edit`.
- Produces: perilaku `.oktzbanana` tidak berubah dari sisi pengguna.

- [ ] **Step 1: Ubah pemilihan provider**

Ganti `match edit(...)` menjadi:

```rust
let hasil = clotheschange::edit(ctx.http.as_ref(), &buffer, &prompt)
    .or_else(|_| openmedia::edit(ctx.http.as_ref(), &buffer, &prompt));
```

Lalu `match hasil` seperti sekarang. Jangan ubah pesan bantuan/ gambar.

- [ ] **Step 2: Sesuaikan test lama**

`sukses_kirim_gambar_byte` dan `quoted_dipakai_kalau_tidak_ada_media_trigger` sekarang memakai urutan: models (gagal karena stub tanpa header) → `openmedia` 3 langkah. Jadi total request = 4, bukan 3. Ubah assertion `len()` menjadi 4.

Tambahkan test regresi:

```rust
#[test]
fn fallback_ke_hf_kalau_clotheschange_gagal() {
    let http = HttpStub::urutan(vec![
        (200, r#"{"code":0,"data":[]}"#),
        (200, r#"{"event_id":"ev1"}"#),
        (200, "event: complete\ndata: [{\"url\":\"https://cdn/x.png\"}]\n"),
        (200, "GAMBAR"),
    ]);
    let r = run(http.clone(), Some(vec![9, 8, 7]), ".oktzbanana make it anime");
    assert_eq!(bytes_gambar(&r), b"GAMBAR");
    assert_eq!(http.seen.lock().unwrap().len(), 4);
}
```

- [ ] **Step 3: Jalankan test**

Run: `cargo test -p oktz-plugins oktzbanana`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add plugin/src/ai/oktzbanana.rs
git commit -m "feat(oktzbanana): use clotheschange with Qwen fallback"
```

---

### Task 3: Verifikasi, push, release

**Files:**
- Tidak ada file baru; hanya verifikasi dan artefak rilis.

- [ ] **Step 1: Format dan lint**

```bash
cargo fmt --all
cargo clippy --release --all-targets
cargo check -p oktz-scraper -p oktz-plugins
```

Expected: tanpa error; warning baru tidak ada.

- [ ] **Step 2: Test fokus**

```bash
cargo test -p oktz-scraper clotheschange
cargo test -p oktz-plugins oktzbanana
```

Expected: PASS.

- [ ] **Step 3: Commit sisa perubahan bila ada**

```bash
git status --short
git add <file-yang-berubah>
git commit -m "chore: format clotheschange integration"
```

- [ ] **Step 4: Push dan release**

```bash
git config core.hooksPath .githooks
git push origin HEAD
```

Lalu ikuti alur rilis repo: buat/push tag `v*` yang menaikkan versi terakhir, tunggu `release.yml`, verifikasi aset `oktz-linux-x64-static` + `oktz-linux-x64` ada di Release. Jangan mengarang tag; cek `git tag --sort=-v:refname | head`.

- [ ] **Step 5: Lapor**

Laporkan: provider utama/fallback, file berubah, hasil test, status Actions/Release.
