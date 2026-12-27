> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# GitHub repo monitor (`ghwatch`) Implementation Plan

> **For agentic workers:** Steps use checkbox syntax. Execute task-by-task; user already requested direct implementation in this session.

**Goal:** Bot memantau repo GitHub per interval grup (1m–1h), mengirim notifikasi event bergaya `『 emoji EVENT 』` ke grup + saluran bot dengan preview website besar.

**Architecture:** Plugin `ghwatch` menyimpan watch per grup di `settings.githubMonitor`; worker background di `Pipeline::attach` (sesi utama saja) polling GitHub Events API, dedupe ID di `database/github-monitor.json`, lalu kirim via `Reply::Preview` + `deliver` pipeline.

**Tech Stack:** Rust, tokio, ureq via `oktz_plugin_api::HttpGet`, serde_json, chrono.

**Spec:** `docs/superpowers/specs/2026-12-21-github-monitor-design.md`

## Global Constraints

- Hanya grup + `config.saluran.id`; chat pribadi ditolak.
- Command utama `.ghwatch <interval> <user/repo>`, interval 1m–1h.
- Format pesan persis contoh user; UTC `DD Mon YYYY, HH:MM UTC`.
- Token hanya dari env `GITHUB_TOKEN`, tidak pernah disimpan/dilog.
- Preview website besar via thumbnail Open Graph GitHub + dimensi asli.

## Review Focus

- Event body kosong/terpotong harus tidak menyisakan kutipan kosong.
- Event PushEvent multi-commit tidak boleh >10 notifikasi per repo per siklus.
- Grup `off`/repo dihapus harus berhenti kirim dan state repo dibersihkan.
- Gagal upload thumbnail tidak boleh membatalkan kirim pesan/event.
- Tanpa token, tambah watch yang melebihi 60 req/jam harus ditolak.

---

### Task 1: Preview besar + Reply::Preview website

**Files:**
- Modify: `lib/oktz-plugin-api/registry.rs` (builder `Reply::link_preview`)
- Modify: `lib/oktz-wa/pipeline/media.rs` (dimensi asli pada `patch_preview`)
- Modify: `lib/oktz-wa/pipeline/sender.rs` (teruskan dimensi asli)
- Test: `lib/oktz-wa/pipeline/tests.rs`

- [ ] **Step 1:** Test `Reply::link_preview` menghasilkan `Reply::Preview` preview_type 0 dan thumbnail; render menghasilkan `PendingPreview`.
- [ ] **Step 2:** Test helper dimensi preview memakai dimensi asli.
- [ ] **Step 3:** Implement builder + patch_preview parameter dims; sender kirim `dimensi_asli(&data)`.
- [ ] **Step 4:** Jalankan test terfokus preview.

### Task 2: Modul monitor GitHub di oktz-wa

**Files:**
- Create: `lib/oktz-wa/pipeline/github_monitor.rs`
- Modify: `lib/oktz-wa/pipeline.rs` (`mod github_monitor;`)
- Modify: `lib/oktz-wa/pipeline/events.rs` (spawn worker di `attach` untuk non-jadibot)
- Modify: `lib/oktz-wa/pipeline/delivery.rs` (method kirim notifikasi)
- Test: unit tests dalam modul baru

- [ ] **Step 1:** Test template exact untuk STAR, PR opened, COMMIT; fork/issue/release/closed/merged; format waktu UTC; excerpt 300 char; URL Open Graph.
- [ ] **Step 2:** Test parse event fixture + dedupe/baseline + batas 10 + config targets grup+saluran + GC state.
- [ ] **Step 3:** Implement config/state/fetch/notices/worker; spawn di `attach` hanya jika `plugin_src.jadibot_owner.is_empty()`.
- [ ] **Step 4:** Implement `kirim_notifikasi_github` via `render_reply`/`deliver`.
- [ ] **Step 5:** Jalankan test modul monitor.

### Task 3: Plugin `ghwatch`

**Files:**
- Create: `plugin/src/tools/ghwatch.rs`
- Modify: `plugin/src/tools/mod.rs`
- Test: unit tests dalam file plugin

- [ ] **Step 1:** Test metadata, `.ghwatch 5m owner/repo` set `settings.githubMonitor`, `.ghwatch del`, `.ghwatch off/on`, list read-only, interval 1m/1h valid + 59s/61m invalid, repo invalid, quota tanpa token ditolak, chat pribadi ditolak.
- [ ] **Step 2:** Implement plugin: is_group=true, is_admin=true, parse interval, validate repo, quota `sum(ceil(60000/intervalMs)) <= 60` tanpa token / `<=4500` dengan token, max 20 repo/grup, 100 repo unik; mutation SetSetting.
- [ ] **Step 3:** Jalankan test plugin ghwatch.

### Task 4: Validasi + commit + release

- [ ] `cargo fmt --all`
- [ ] `cargo check --workspace` (atau package terfokus)
- [ ] `cargo clippy --release --all-targets` (sesuai kemampuan mesin)
- [ ] Test terfokus plugin/oktz-wa lulus
- [ ] Update docs/architecture.md bila perlu
- [ ] Commit identitas `OktzO <oktznih@outlook.com>`, push, tag `v*`, verifikasi release workflow/asset.
