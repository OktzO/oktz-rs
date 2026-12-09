# quotewarp Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Tambah plugin canvas `.quotewarp` yang membuat kartu quote perspektif (teks tebal kiri, karakter kanan).

**Architecture:** Satu file plugin baru `plugin/src/canvas/quotewarp.rs` berisi parser opsi, render mask teks via `ab_glyph`, warp perspektif via homografi, penempatan karakter via `image`, encode JPEG. Didaftarkan di `canvas/mod.rs`. Aset font Archivo Black ditambahkan ke `assets/fonts/`.

**Tech Stack:** Rust, `ab_glyph` 0.2, `image` 0.24 (sudah ada di `plugin/Cargo.toml`), `oktz-plugin-api`.

**Spec:** `docs/superpowers/specs/2026-12-09-quotewarp-design.md`

## Global Constraints

- Tanpa dependency baru.
- Identitas commit: author dan committer `OktzO <oktznih@outlook.com>`.
- Setelah commit + push, wajib push tag `v*` dan verifikasi GitHub Release berisi binary baru (`AGENTS.md`).
- Output plugin: JPEG quality 90, mimetype `image/jpeg`, reaksi `✅`.
- Batas render: mask 16 MP, karakter 12 MP, sisi karakter 1600 px.

## Review Focus

- Input teks sangat panjang: harus ditolak dengan pesan "Teks terlalu panjang", bukan OOM/panic.
- Byte gambar rusak: harus dibalas `❌`, bukan panic.
- Opsi tidak dikenal / NaN / warna salah: harus `❌` + reaksi, bukan diam.
- Em/en dash dari keyboard ponsel (`—side=kanan`): harus diperlakukan sebagai `--`.
- Quad di luar kanvas: harus ter-clip tanpa panic.

---

### Task 1: Aset font Archivo Black

**Files:**
- Create: `assets/fonts/ArchivoBlack-Regular.ttf`
- Create: `assets/fonts/OFL-ArchivoBlack.txt`

**Interfaces:**
- Produces: file font yang dipakai `include_bytes!("../../../assets/fonts/ArchivoBlack-Regular.ttf")`.

- [ ] **Step 1: Unduh font**

```bash
curl -fsSL -o assets/fonts/ArchivoBlack-Regular.ttf \
  https://github.com/google/fonts/raw/main/ofl/archivoblack/ArchivoBlack-Regular.ttf
```

- [ ] **Step 2: Unduh lisensi OFL**

```bash
curl -fsSL -o assets/fonts/OFL-ArchivoBlack.txt \
  https://raw.githubusercontent.com/google/fonts/main/ofl/archivoblack/OFL.txt
```

- [ ] **Step 3: Verifikasi font valid**

Run: `fc-scan --format '%{family} | %{style}\n' assets/fonts/ArchivoBlack-Regular.ttf`
Expected: `Archivo Black | Regular`

- [ ] **Step 4: Commit**

```bash
git add assets/fonts/ArchivoBlack-Regular.ttf assets/fonts/OFL-ArchivoBlack.txt
git commit -m "chore: tambah font Archivo Black untuk quotewarp"
```

### Task 2: Plugin quotewarp

**Files:**
- Create: `plugin/src/canvas/quotewarp.rs`
- Modify: `plugin/src/canvas/mod.rs`

**Interfaces:**
- Consumes: `oktz_plugin_api::{Ctx, IncomingKind, MediaSource, Reply}`, `crate::common::error_template`, `oktz_plugin_api::gambar::dimensi`.
- Produces: handler terdaftar dengan nama `quotewarp`, alias `qwarp`, `quotepersp`, `kutipwarp`, kategori `canvas`.

- [ ] **Step 1: Tulis file plugin**

Buat `plugin/src/canvas/quotewarp.rs` persis seperti implementasi yang diberikan
pengguna: konstanta `ARCHIVO`, `BASE_SIZE`, batas piksel; `Mask`, `Params`,
`parse`, `render_text_mask`, `warp_mask`, `solve_homography`,
`perspective_quad`, `place_character`, `render`, `decode_character`,
`encode_jpeg`, `load_font`, `ambil_gambar`; `#[plugin(...)] pub fn quotewarp`;
dan modul `tests` bawaan.

- [ ] **Step 2: Daftarkan modul**

Tambahkan di akhir `plugin/src/canvas/mod.rs`:

```rust
pub mod quotewarp;
```

- [ ] **Step 3: Jalankan test plugin**

Run: `cargo test -p oktz-plugins --lib quotewarp`
Expected: semua test `quotewarp::tests::*` PASS.

- [ ] **Step 4: Commit**

```bash
git add plugin/src/canvas/quotewarp.rs plugin/src/canvas/mod.rs
git commit -m "feat(canvas): tambah quotewarp kartu quote perspektif"
```

### Task 3: Verifikasi menyeluruh

**Files:** tidak ada file baru.

- [ ] **Step 1: Format**

Run: `cargo fmt --all -- --check`
Expected: tidak ada diff.

- [ ] **Step 2: Clippy**

Run: `cargo clippy --release --all-targets`
Expected: tidak ada warning/error baru.

- [ ] **Step 3: Check workspace**

Run: `cargo check --workspace`
Expected: sukses.

- [ ] **Step 4: Test penuh workspace**

Run: `cargo test --workspace`
Expected: sukses.

### Task 4: Rilis

**Files:** tidak ada file baru.

- [ ] **Step 1: Push commit**

```bash
git push origin main
```

- [ ] **Step 2: Push tag**

```bash
git tag v$(date +%Y%m%d%H%M)
git push origin --tags
```

- [ ] **Step 3: Verifikasi Actions dan Release**

Run: `gh run list --limit 5` lalu `gh release view --json tagName,assets`.
Expected: workflow `release.yml` sukses dan aset `oktz-linux-x64`, `oktz-linux-x64-static` ada.
