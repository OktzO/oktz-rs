# Integrasi `.rch` Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Command `.rch` mengirim react (maks 4 emoji) atau vote ke pesan WhatsApp Channel lewat API web `apiii-xrina.my.id/rch` dengan Turnstile solver lokal dan rotasi proxy.

**Architecture:** `oktz-scraper::rch` menjalankan alur init → solve Turnstile → check → send lewat `HttpGet`; `HttpCall` mendapat proxy opsional dan `turnstile::token_proxy` meneruskan `--proxy` ke `cf-solve`. Proxy opsional berasal dari env `RCH_PROXIES`/`RCH_PROXY` (off default, tanpa relay).

**Tech Stack:** Rust 2024, `ureq` 3.4 + feature `socks-proxy`, `serde_json`, `oktz-plugin-api`, `oktz-scraper`, `oktz-core`.

**Spec:** `docs/superpowers/specs/2026-12-31-rch-design.md`

## Global Constraints

- `.rch <link> <emoji...>`: maksimal 4 emoji, dipisah koma/spasi.
- `.rch vote <link> <1|2|3>`.
- Tanpa dependency baru selain mengaktifkan feature `socks-proxy` ureq.
- Tanpa secret/proxy credential di error, balasan, log, atau commit.
- Tanpa komentar kode tidak penting; `Result`/`?`; tanpa `unwrap()` di jalur produksi.
- `cargo fmt`, `cargo clippy --release --all-targets`, `cargo check` sebelum commit.
- Commit author/committer `OktzO <oktznih@outlook.com>`; push + tag release setelah selesai.

## Review Focus

- Emoji > 4/kosong/whitespace ditolak sebelum HTTP.
- Link profil/invalid ditolak sebelum HTTP.
- Error proxy tidak membocorkan credential.
- Satu percobaan memakai satu proxy untuk solve + init + check + send; request relay tidak lewat proxy itu.
- Limit habis pada percobaan pertama retry ke proxy berikutnya saat proxy tersedia.

---

### Task 1: Proxy opsional di `HttpCall` dan `UreqHttp`

**Files:**
- Modify: `Cargo.toml`
- Modify: `lib/oktz-plugin-api/registry.rs`
- Modify: `lib/oktz-plugin-api/ureq_http.rs`
- Test: inline `lib/oktz-plugin-api/ureq_http.rs`

**Interfaces:**
- Produces: `HttpCall { pub proxy: Option<String> }`; `HttpCall::proxy(self, impl Into<String>) -> Self`.

- [ ] **Step 1: Tulis test gagal** `proxy_tidak_valid_ditolak` di `ureq_http.rs`: panggil `UreqHttp::new().call(&HttpCall::get("https://example.com").proxy("ftp://127.0.0.1:21"))`, assert error memuat `"proxy"`.
- [ ] **Step 2: Jalankan test** `cargo test -p oktz-plugin-api proxy_tidak_valid_ditolak` → FAIL.
- [ ] **Step 3: Implementasi** field + builder di `registry.rs`; enable `socks-proxy` di `Cargo.toml`; di `UreqHttp::send` bila `req.proxy` terisi buat `ureq::Proxy::new`, agent config `.proxy(Some(proxy))` + timeout/redirect, pakai `ResolverPublik`.
- [ ] **Step 4: Jalankan test** → PASS.
- [ ] **Step 5: Commit** `feat(plugin-api): proxy per-request di HttpCall`.

### Task 2: `turnstile::token_proxy`

**Files:**
- Modify: `lib/oktz-scraper/turnstile.rs`

**Interfaces:**
- Produces: `pub fn token_proxy(url: &str, sitekey: &str, proxy: Option<&str>) -> Result<String, String>`; `token(url, sitekey)` delegasi ke `token_proxy(..., None)`.

- [ ] **Step 1: Update test** `argumen_sesuai_cli_cf_solve` untuk `None` dan tambah kasus `Some("socks5://127.0.0.1:1080")` menyertakan `--proxy`.
- [ ] **Step 2: Implementasi** parameter proxy di `argumen`/`jalankan_biner`/`token_proxy`.
- [ ] **Step 3: Jalankan test** `cargo test -p oktz-scraper turnstile::tests` → PASS.
- [ ] **Step 4: Commit** `feat(scraper): dukung proxy di solver Turnstile`.

### Task 3: Klien `oktz-scraper::rch`

**Files:**
- Create: `lib/oktz-scraper/rch.rs`
- Modify: `lib/oktz-scraper/lib.rs`
- Modify: `.env.example`

**Interfaces:**
- Produces:
  - `pub enum Aksi { React { reaksi: String }, Vote { pilihan: u8 } }`
  - `pub fn rapikan_link(raw: &str) -> Option<String>`
  - `pub fn pisah_emoji(raw: &str) -> Result<String, String>`
  - `pub fn parse_proxies(raw: &str) -> Vec<String>`
  - `pub fn proxies_env() -> Vec<String>`
  - `pub fn kirim<F>(http: &dyn HttpGet, relay: &Relay, proxies: &[String], url: &str, aksi: &Aksi, solver: F) -> Result<serde_json::Value, HttpError> where F: Fn(&str, &str, Option<&str>) -> Result<String, String>`

- [ ] **Step 1: Tulis test** inline: validasi link/emoji/proxy, alur react sukses (stub init/check/send), vote payload, proxy env list diteruskan ke semua request + solver, retry saat proxy ada.
- [ ] **Step 2: Implementasi** validasi, parsing proxy env opt-in, alur `init → solver → check → send`, retry maks 3 hanya saat proxy tersedia, pesan error transport generik.
- [ ] **Step 3: Jalankan test** `cargo test -p oktz-scraper rch::tests` → PASS.
- [ ] **Step 4: Commit** `feat(scraper): klien rch dengan turnstile dan rotasi proxy`.

### Task 4: Plugin `.rch` + dokumentasi

**Files:**
- Create: `plugin/src/tools/rch.rs`
- Modify: `plugin/src/tools/mod.rs`
- Modify: `README.md`, `README.id.md`

**Interfaces:**
- Consumes: `oktz_scraper::rch::{Aksi, kirim, proxies_env, rapikan_link, pisah_emoji}`, `oktz_scraper::turnstile::token_proxy`.

- [ ] **Step 1: Tulis test** plugin: meta `rch`, bantuan tanpa argumen, react sukses via `HttpStub` + solver stub, vote payload, tolak emoji > 4/link invalid/pilihan vote invalid tanpa HTTP.
- [ ] **Step 2: Implementasi** handler `.rch`: parse react/vote, panggil scraper, format balasan sukses/gagal + sisa limit, reaction ✅/❌.
- [ ] **Step 3: Jalankan test** `cargo test -p oktz-plugin rch::tests` → PASS.
- [ ] **Step 4: Update README** sebut `.rch` di daftar solver Turnstile.
- [ ] **Step 5: Commit** `feat(rch): plugin react/vote channel WhatsApp`.

### Task 5: Verifikasi & rilis

- [ ] **Step 1:** `cargo fmt --check`, `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo check --workspace`, `cargo clippy --release --all-targets`.
- [ ] **Step 2:** Bump `VERSION` ke `0.4.162`, commit `chore: bump version v0.4.162`.
- [ ] **Step 3:** Push `main` + tag `v0.4.162`; verifikasi workflow CI/release dan asset Release.
