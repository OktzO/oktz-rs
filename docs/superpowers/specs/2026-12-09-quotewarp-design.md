# quotewarp — kartu quote perspektif

Tanggal: 2026-12-09
Status: disetujui (pendekatan 1)

## Tujuan

Plugin canvas baru `.quotewarp`: teks tebal Archivo Black di kiri dengan efek
perspektif menjorok ke dalam, karakter (PNG transparan) di kanan. Output JPEG
1080x1080 (default), caption kosong.

## Non-tujuan

- Tidak menambah dependency baru: `ab_glyph` dan `image` sudah ada di
  `plugin/Cargo.toml`.
- Tidak mengubah `launcher.js`, struktur plugin, atau helper kanvas bersama.
- Tidak menyentuh plugin canvas lain.

## Pendekatan

1. **Dipilih**: pasang implementasi yang diberikan apa adanya sebagai
   `plugin/src/canvas/quotewarp.rs`, daftarkan di `plugin/src/canvas/mod.rs`,
   tambah aset `assets/fonts/ArchivoBlack-Regular.ttf` (OFL) + lisensi.
2. Ditolak: ganti ke Manrope ExtraBold yang sudah ada — tidak setia dengan
   "teks tebal Archivo Black" dan nama opsi `--font=archivo`.
3. Ditolak: refactor ke helper kanvas bersama — berlebihan untuk satu plugin.

## Desain

- Parse opsi `--squeeze`, `--fore`, `--gap`, `--wrap`, `--char`, `--cdx`,
  `--cdy`, `--front`, `--mirror`, `--color`, `--bg`, `--side`, `--align`,
  `--canvas`, `--font`. Dukung `|` sebagai pemisah baris dan em/en dash dari
  keyboard ponsel.
- Render mask teks 2x lewat `ab_glyph`, lalu warp ke trapezoid memakai
  homografi + sampling bilinear.
- Karakter diambil dari reply (prioritas) atau media caption, di-decode
  dengan batas `MAX_CHAR_PX`, di-resize ke `CHAR_MAX_SIDE`, lalu ditempel
  di kanan (atau kiri kalau `--mirror`).
- Output JPEG quality 90, mimetype `image/jpeg`, reaksi `✅`.
- Font: `archivo` dari `include_bytes!`; nama lain dibaca dari
  `assets/fonts/quote/<nama>.ttf|otf` lewat `ctx.berkas()`.

## Batasan

- Aset font wajib ada saat compile karena `include_bytes!`.
- Render dikunci `RENDER_LOCK` supaya penggunaan CPU/RAM tidak menumpuk.
- Batas ukuran: mask 16 MP, karakter 12 MP, sisi karakter 1600 px.

## Verifikasi

- `cargo fmt`, `cargo clippy --release --all-targets`, `cargo check`.
- Unit test bawaan plugin: registrasi, parse, homografi, warp, render teks,
  karakter dari reply/caption, input rusak, teks raksasa.
- Commit + push + tag `v*` supaya GitHub Release berisi binary baru sesuai
  `AGENTS.md`.
