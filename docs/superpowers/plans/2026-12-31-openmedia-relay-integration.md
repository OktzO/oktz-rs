# Integrasi openmedia.tools dengan relay proxy Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Opsi pertama `.oktzbanana` (openmedia / Qwen Image Edit) memakai satu IP proxy yang di-lease dari relay `~/rester/relay` dengan rotasi per generasi, bukan IP panel.

**Architecture:** Relay mendapat endpoint komposit `POST /openmedia` yang menjalankan 3 langkah Gradio (POST `infer` → SSE → unduh hasil) dengan satu proxy; bot menambah jalur `edit_via_relay` yang memanggil endpoint itu bila `OPENMEDIA_RELAY_URL`/`OPENMEDIA_RELAY_SECRET` terisi. Openmedia dipindah dari fallback `.nanobanana` ke opsi pertama `.oktzbanana` (sebelum `aihorde` → `clotheschange`). Jalur direct lama tetap ada untuk bot tanpa konfigurasi relay.

**Tech Stack:** Bun/Node TypeScript di `~/rester/relay`; Rust 2024 (`ureq` 3.4, `serde_json`, `tracing`) di `oktz-rs`.

**Spec:** `docs/superpowers/specs/2026-12-31-openmedia-relay-integration-design.md`

## Global Constraints

- `~/rester/AGENTS.md`: jangan push/deploy repo `rester` tanpa persetujuan owner; semua kode relay hanya lokal.
- `oktz-rs/AGENTS.md`: commit/push wajib diikuti GitHub Release asset `oktz-linux-x64-static`; identitas `OktzO <oktznih@outlook.com>`; `cargo fmt`, `cargo clippy --release --all-targets`, `cargo check`; tanpa dependency baru; tanpa secret di log/commit.
- Relay anggaran ~1 core / 1 GB RAM: body request maks 10 MB, gambar mentah maks 6 MB, slot `OPENMEDIA_SLOTS` default 2, deadline `OPENMEDIA_TIMEOUT_MS` default 200000 ms.
- `oktz-scraper` tidak punya klien jaringan sendiri; semua lewat `&dyn HttpGet`.
- Tidak ada komentar kode kecuali invariant/workaround non-obvious; pakai `Result`/`?`, hindari `unwrap()` di produksi.

## Review Focus

- Relay aktif lalu balas 429 `slots_full`, 401, 413, atau 502 → bot **tidak** jatuh ke IP panel (tetap lanjut ke `aihorde`/`clotheschange`); test: `relay_error_tidak_fallback_ke_direct` (Task 5).
- Gambar 6 MB (base64 ~8 MB + prompt) → lolos; 6 MB + 1 byte → 413; test: `batas_gambar_dan_body` (Task 2).
- URL hasil Gradio redirect ke `huggingface.co` / `http://` → ditolak sebelum permintaan keluar; test: `redirect_hasil_divalidasi_tiap_hop` (Task 2).
- `OPENMEDIA_TIMEOUT_MS` dinaikkan operator → bot timeout ikut naik (`+30 s`) agar tidak memotong relay; test: `timeout_env_dipakai_bot` (Task 3).
- Env relay setengah terisi / skema `http://` non-loopback → warning, relay nonaktif, jalur direct jalan; test: `relay_tidak_aktif_bila_env_tidak_lengkap` (Task 3).

## File Structure

- `~/rester/relay/tunnel.ts`: tambah `timeoutMs` opsional di `UpstreamRequestOptions`, dipakai `fetchViaProxy`.
- `~/rester/relay/server.ts`: `MAX_BODY` 10 MB (Bun + adapter Node).
- `~/rester/relay/openmedia.ts` (baru): payload Gradio, parser SSE, validasi URL hasil, alur 3 langkah + slot + deadline.
- `~/rester/relay/handler.ts`: rute `POST /openmedia` dengan otorisasi Bearer yang sama.
- `~/rester/relay/setup.ts`: baca env `OPENMEDIA_*` dan teruskan ke `createRelay`.
- `~/rester/relay/README.md`: dokumentasi endpoint + env baru.
- `~/rester/tests/relay-openmedia.test.ts` (baru): seluruh test relay.
- `lib/oktz-core/config.rs`: `Relay`, field `Runtime.relay`, parsing env + warning.
- `.env.example`: `OPENMEDIA_RELAY_URL`, `OPENMEDIA_RELAY_SECRET`, `OPENMEDIA_TIMEOUT_MS`.
- `lib/oktz-scraper/openmedia.rs`: `edit_via_relay` + test stub.
- `plugin/src/ai/oktzbanana.rs`: openmedia sebagai opsi pertama + pemilihan relay + test.
- `plugin/src/ai/nanobanana.rs`: hapus fallback openmedia + sesuaikan test.

---

### Task 1: Transport relay mendukung timeout per panggilan dan body 10 MB

**Files:**
- Modify: `/data/home/rester/relay/tunnel.ts`
- Modify: `/data/home/rester/relay/server.ts`

**Interfaces:**
- Produces: `UpstreamRequestOptions.timeoutMs?: number`; `fetchViaProxy` memakai `options.timeoutMs ?? TIMEOUT_MS` (25000). `MAX_BODY` di `server.ts` = `10 * 1024 * 1024`.

- [ ] **Step 1: Tulis test gagal** di `~/rester/tests/relay-openmedia.test.ts` yang memanggil `fetchViaProxy` dengan stub soket/opsi `timeoutMs: 60000` dan memeriksa opsi diteruskan ke `requestHeaders`/timeout tidak memakai 25000; serta test `startServer` menolak body 10 MB + 1 byte dengan 413 (boleh memakai `fetch` ke server port ephemeral pada Node adapter).
- [ ] **Step 2: Jalankan test hingga gagal**
  Run: `cd /data/home/rester && bun test tests/relay-openmedia.test.ts`
  Expected: FAIL (`timeoutMs` belum dikenal / 413 belum sesuai).
- [ ] **Step 3: Implementasi perubahan di `tunnel.ts` dan `server.ts`**
  Tambah `timeoutMs?: number` ke `UpstreamRequestOptions`, terima di `fetchViaProxy`, ganti `setTimeout(..., TIMEOUT_MS)` dengan `options.timeoutMs ?? TIMEOUT_MS`. Ubah `MAX_BODY` jadi `10 * 1024 * 1024`.
- [ ] **Step 4: Jalankan test hingga lolos**
  Run: `cd /data/home/rester && bun test tests/relay-openmedia.test.ts`
  Expected: PASS.
- [ ] **Step 5: Commit lokal repo `rester` (TANPA push)**

```bash
cd /data/home/rester && git add relay/tunnel.ts relay/server.ts tests/relay-openmedia.test.ts && git commit -m "feat(relay): timeout per request dan batas body 10 MB"
```

### Task 2: Endpoint `POST /openmedia` di relay

**Files:**
- Create: `/data/home/rester/relay/openmedia.ts`
- Modify: `/data/home/rester/relay/handler.ts`
- Modify: `/data/home/rester/relay/setup.ts`
- Modify: `/data/home/rester/relay/README.md`
- Test: `/data/home/rester/tests/relay-openmedia.test.ts`

**Interfaces:**
- Consumes: `ProxyPool` (`next(fresh)`, `report(proxy, ok, prefer)`), `FetchImpl` (`fetchViaProxy`), `UpstreamRequestOptions.timeoutMs` (Task 1).
- Produces: `createOpenmediaHandler(options: OpenmediaOptions): (request: Request) => Promise<Response>` dengan `OpenmediaOptions = { pool: ProxyPool; insecure?: boolean; fetchImpl?: FetchImpl; slots?: number; maxImageBytes?: number; timeoutMs?: number }`. `RelayOptions` di `handler.ts` bertambah `openmedia?: OpenmediaOptions`. Ekspor helper `BASES`, `gradioPayload`, `mimeGambar`, `resultUrl`, `allowedResultUrl`, `parseSse` untuk test.

- [ ] **Step 1: Tulis test gagal** di `tests/relay-openmedia.test.ts` (stub `FetchImpl` yang mencatat proxy per panggilan):
  - `alur_penuh_satu_proxy`: POST infer → `{"event_id":"ev1"}`, SSE `event: complete\ndata: [{"url":"/gradio_api/file=x.png"}]`, GET hasil `PNG`; pastikan ketiga panggilan memakai proxy yang sama, `pool.report(proxy, true, false)` terpanggil, dan respons 200 berisi `PNG` + `content-type: image/png`.
  - `payload_sama_dengan_rust`: `gradioPayload` menghasilkan array 19 elemen, `data[0].url` diawali `data:image/jpeg;base64,`, `data[3]` = prompt, `data[13]` = 32.
  - `kuota_gpu_berhenti_lebih_awal`: SSE `event: error` berisi `GPU quota` → status 502, header `x-openmedia-error: quota`, hanya 1 proxy dipakai, `report(..., false)`.
  - `error_transport_pindah_proxy`: panggilan pertama throw, kedua sukses → 2 proxy berbeda dipakai.
  - `auth_dan_payload_invalid`: tanpa Bearer → 401; `image_base64` kosong → 422.
  - `batas_gambar_dan_body`: gambar 6 MB → 200; 6 MB + 1 byte → 413.
  - `slot_penuh`: `slots: 1`, kirim 2 request paralel dengan SSE tertahan → yang kedua 429 + `x-openmedia-error: slots_full`.
  - `redirect_hasil_divalidasi_tiap_hop`: hasil 302 ke `https://evil.example/x.png` → ditolak (502); 302 ke `https://aet256-qwen-image-edit-rapid-aio-loras-experimental.hf.space/gradio_api/file=y.png` → diikuti dan 200.
  - `deadline_total_diteruskan_ke_fetch`: dengan `timeoutMs: 3000`, opsi `timeoutMs` yang diterima stub tidak pernah melebihi sisa deadline.
- [ ] **Step 2: Jalankan test hingga gagal**
  Run: `cd /data/home/rester && bun test tests/relay-openmedia.test.ts`
  Expected: FAIL (`/openmedia` belum ada / helper belum ada).
- [ ] **Step 3: Implementasi `relay/openmedia.ts`, wiring `handler.ts`, env `setup.ts`, dokumentasi `README.md`**
  - `BASES` = 3 host `*.hf.space` persis urutan `lib/oktz-scraper/openmedia.rs`.
  - `mimeGambar` dari magic bytes (jpeg/png/webp/gif; default `image/jpeg`).
  - `allowedResultUrl` mewajibkan `https`, tanpa userinfo, host `*.hf.space`; ikuti ≤ 3 redirect dengan validasi ulang tiap hop, lewat proxy yang sama.
  - Deadline total `timeoutMs` dihitung dari `Date.now()` sekali per request; POST infer dibatasi `min(30_000, sisa)`; SSE dan unduh hasil memakai sisa deadline; habis → 502 `upstream`.
  - `pool.next(fresh !== false)`; `pool.report(proxy, ok, false)` sekali per base; error kuota/429 → report false lalu berhenti; error lain → lanjut base berikutnya (maks 3).
  - `slots` dengan semaphore sederhana (`activeSlots`, antrean atau tolak 429 `slots_full` sesuai test).
  - `setup.ts` membaca `OPENMEDIA_SLOTS` (2), `OPENMEDIA_MAX_IMAGE_MB` (6), `OPENMEDIA_TIMEOUT_MS` (200000) dan meneruskannya lewat `createRelay({ ..., openmedia: {...} })`.
  - `README.md`: tambah baris `POST /openmedia` dan tabel 3 env baru.
- [ ] **Step 4: Jalankan seluruh test relay**
  Run: `cd /data/home/rester && bun test`
  Expected: PASS.
- [ ] **Step 5: Commit lokal repo `rester` (TANPA push)**

```bash
cd /data/home/rester && git add relay/openmedia.ts relay/handler.ts relay/setup.ts relay/README.md tests/relay-openmedia.test.ts && git commit -m "feat(relay): endpoint openmedia dengan rotasi satu proxy per generasi"
```

### Task 3: Konfigurasi relay di bot (`oktz-core`)

**Files:**
- Modify: `/data/home/oktz-rs/lib/oktz-core/config.rs`
- Modify: `/data/home/oktz-rs/.env.example`
- Test: inline `#[cfg(test)] mod tests` di `config.rs`

**Interfaces:**
- Produces: `pub struct Relay { pub url: String, pub secret: String, pub timeout_ms: u64 }` dengan `Default`, `from_env() -> Self`, `enabled(&self) -> bool`; `pub relay: Relay` di `Runtime` (`Runtime::from_config()` mengisi dari `Relay::from_env()`, `Runtime::default()` kosong).

- [ ] **Step 1: Tulis test gagal** di `config.rs`:
  - `relay_aktif_dari_env`: url `https://relay.oktzofc.cv`, secret 16+ char, `OPENMEDIA_TIMEOUT_MS=210000` → `enabled()`, `timeout_ms == 210000`.
  - `relay_tidak_aktif_bila_env_tidak_lengkap`: hanya url, atau url `http://example.com`, → `!enabled()`, `url.is_empty()`, `secret.is_empty()`.
  - `relay_default_timeout_200000`: env kosong → `timeout_ms == 200000`.
  - `runtime_default_relay_kosong`: `Runtime::default().relay` kosong (tidak membaca env).
- [ ] **Step 2: Jalankan test hingga gagal**
  Run: `cd /data/home/oktz-rs && CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-core config::tests`
  Expected: FAIL (`Relay` belum ada).
- [ ] **Step 3: Implementasi `Relay` dan field `Runtime.relay`**
  `from_env()` membaca `OPENMEDIA_RELAY_URL`, `OPENMEDIA_RELAY_SECRET`, `OPENMEDIA_TIMEOUT_MS`; trim + strip trailing `/`; wajib `https` kecuali `http://127.0.0.1` / `http://localhost`; qty timeout 1000..600000 (default 200000); bila tidak valid / salah satu kosong → `tracing::warn!` sekali (tanpa nilai secret) dan kembalikan `Relay::default()`. Tambah 3 kunci ke `.env.example` di bagian API keys dengan komentar singkat.
- [ ] **Step 4: Jalankan test hingga lolos**
  Run: `cd /data/home/oktz-rs && CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-core config::tests`
  Expected: PASS.
- [ ] **Step 5: Commit** (`git add lib/oktz-core/config.rs .env.example && git commit -m "feat(config): env relay openmedia"`)

### Task 4: Jalur `edit_via_relay` di `oktz-scraper`

**Files:**
- Modify: `/data/home/oktz-rs/lib/oktz-scraper/openmedia.rs`
- Test: inline `#[cfg(test)] mod tests` di `openmedia.rs`

**Interfaces:**
- Consumes: `oktz_core::config::Relay`, `oktz_plugin_api::{HttpCall, HttpGet, HttpError, HttpResponse}`.
- Produces: `pub fn edit_via_relay(http: &dyn HttpGet, relay: &Relay, gambar: &[u8], prompt: &str) -> Result<Vec<u8>, HttpError>`.

- [ ] **Step 1: Tulis test gagal** dengan `Stub` yang sudah ada:
  - `relay_mengirim_gambar_prompt_dan_bearer`: seen[0] berakhir `/openmedia`, header `authorization` = `Bearer <secret>`, body JSON memuat `image_base64` (base64 dari `b"IMG"`) dan `prompt`, timeout = `relay.timeout_ms + 30_000`, hasil = byte respons.
  - `relay_error_tidak_mengandung_secret`: status 502 dengan body bebas → error message tidak mengandung secret dan memuat status.
  - `relay_loopback_memakai_call_lokal`: stub yang menolak `call` tapi mengizinkan `call_lokal` tetap lolos untuk `http://127.0.0.1:8790`.
- [ ] **Step 2: Jalankan test hingga gagal**
  Run: `cd /data/home/oktz-rs && CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-scraper openmedia::tests`
  Expected: FAIL (`edit_via_relay` belum ada).
- [ ] **Step 3: Implementasi `edit_via_relay`**
  Susun JSON `{"image_base64": ..., "prompt": ...}`, `HttpCall::post(format!("{}/openmedia", relay.url.trim_end_matches('/')))` + `.header("authorization", format!("Bearer {}", relay.secret))` + `.with_timeout(relay.timeout_ms + 30_000)`; panggil `http.call_lokal` bila host loopback, selain itu `http.call`; status >= 400 → `HttpError` tanpa body mentah/secret; sukses → `r.body.bytes().to_vec()`.
- [ ] **Step 4: Jalankan test hingga lolos**
  Run: `cd /data/home/oktz-rs && CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-scraper openmedia::tests`
  Expected: PASS.
- [ ] **Step 5: Commit** (`git add lib/oktz-scraper/openmedia.rs && git commit -m "feat(scraper): edit_via_relay untuk openmedia"`)

### Task 5: Openmedia sebagai opsi pertama `.oktzbanana` + hapus dari `.nanobanana`

**Files:**
- Modify: `/data/home/oktz-rs/plugin/src/ai/oktzbanana.rs`
- Modify: `/data/home/oktz-rs/plugin/src/ai/nanobanana.rs`
- Test: inline `#[cfg(test)] mod tests` di kedua file

**Interfaces:**
- Consumes: `ctx.config().relay` (`Relay`, Task 3), `openmedia::edit_via_relay` dan `openmedia::edit` (Task 4).

- [ ] **Step 1: Tulis test gagal**:
  di `oktzbanana.rs`:
  - `openmedia_dicoba_lebih_dulu`: `ctx.config` default, `HttpStub::urutan` 3 respons openmedia (`{"event_id":"ev1"}`, SSE complete, `GAMBAR`) → hasil `GAMBAR`, `seen[0]` mengandung `/gradio_api/call/infer`, **tidak** ada `/generate/async`.
  - `relay_dipakai_saat_aktif`: `ctx.config` berisi relay aktif, `HttpStub::urutan` 200 `GAMBAR` dari `/openmedia` → hasil `GAMBAR`, `seen` hanya 1 request ke `/openmedia`.
  - `relay_error_tidak_fallback_ke_direct`: relay aktif, `/openmedia` 429 → lanjut `aihorde` (`horde_sukses()`), **tidak** ada `hf.space` di `seen`.
  - `openmedia_gagal_lanjut_ke_aihorde`: relay tidak aktif, openmedia 500 lalu `horde_sukses()` → hasil dari Horde.
  Ubah helper `run` untuk menerima opsi `Relay` (atau tambah `run_dengan_relay`) tanpa mengubah test lama.
  di `nanobanana.rs`: hapus `fallback_openmedia_kalau_live3d_gagal`, ganti dengan `live3d_gagal_tidak_memanggil_openmedia` yang memastikan `seen` tidak mengandung `hf.space`.
- [ ] **Step 2: Jalankan test hingga gagal**
  Run: `cd /data/home/oktz-rs && CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-plugins oktzbanana`
  Expected: FAIL (plugin belum memakai openmedia lebih dulu).
- [ ] **Step 3: Implementasi**
  - `oktzbanana.rs`: jalankan openmedia lebih dulu (`edit_via_relay` bila `ctx.config().relay.enabled()`, selain itu `openmedia::edit`), lalu `.or_else` ke `aihorde::img2img` → `clotheschange::edit`; pesan kuota tetap mengikuti error akhir.
  - `nanobanana.rs`: hapus import `openmedia` dan fallback-nya, kembalikan `live3d` saja.
- [ ] **Step 4: Verifikasi penuh bot**
  Run: `cd /data/home/oktz-rs && cargo fmt --check && cargo clippy --release --all-targets && cargo check --workspace`
  Expected: PASS tanpa error/warning baru.
- [ ] **Step 5: Commit + push + release bot**

```bash
git add plugin/src/ai/oktzbanana.rs plugin/src/ai/nanobanana.rs && git commit -m "feat(oktzbanana): openmedia sebagai opsi pertama lewat relay" && git push origin main && git tag v$(cat VERSION) && git push origin v$(cat VERSION)
```

Verifikasi workflow `ci.yml` dan `release.yml` sukses serta asset `oktz-linux-x64-static` terbaru ada di Release.
