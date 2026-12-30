# Lyric Fase 2 (optimasi render exact) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use subagent_driven_development or executing_plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** Render lyric lebih murah (CPU/RAM/IO) dengan frame RGBA **identik persis** — golden hash diff 0, tanpa mengubah tampilan, timing, atau output scene.

**Architecture:** Ukur dulu di ukuran produksi, lalu optimasi exact urut dampak terukur: hapus clone texture per frame/sampel (Rc/borrow), precompute statis per scene, cache premultiply, span/early-out konservatif di raster quad, akumulator motion-blur u16, lewati pass identitas, `opt-level=3` khusus oktz-lyric, overlap render↔encode. Tiap langkah dibuktikan golden diff-0 sebelum lanjut.

**Tech Stack:** Rust `lib/oktz-lyric`, golden 72 kasus Fase 0, bench render ukuran produksi (anime 1280×720@30, am 960×720@30, mp 864×864@30, tk 1280×720@60).

**Spec:** `~/workspace/your_files/proposal-engine-lyric-oktz-rs.md` §4 Fase 2. Fase 3 (paralel/SIMD) di luar scope putaran ini kecuali profil membuktikan perlu dan exact-nya bisa dibuktikan.

## Global Constraints

- Basis: v0.4.146 + diff Fase 0+1 belum commit. Remote sudah v0.4.149 tapi tidak menyentuh lyric/Cargo.toml. **Tanpa commit/push/tag/rilis.**
- **Golden diff wajib 0** sesudah tiap langkah. Hash berubah = langkah ditolak/diperbaiki, bukan golden di-update. Satu-satunya pengecualian: tidak ada.
- Dilarang optimasi pengubah piksel: kurangi sampel motion blur, fps/resolusi, PAD, depth layer, skip grain/vignette, preset x264, dirty-rect aproksimasi, FMA/reciprocal pengganti pembagian, reassociation float.
- Angka sebelum/sesudah dari bench yang sama di mesin yang sama: ms/frame per template ukuran produksi + RSS puncak bila bisa. Persen tanpa angka mentah ditolak.
- Ponytail: langkah yang tidak terukur menangnya tidak dikerjakan; diff terkecil; tanpa dependensi baru kecuali terbukti perlu.
- RAM slim: cache baru harus bounded atau hidup seumur renderer child per job seperti sekarang; tidak ada cache statis antar-job.

## Review Focus

- Rc/borrow tidak boleh mengubah urutan komposit atau mutasi texture bersama.
- Span/early-out quad: dilatasi ≥1 texel untuk footprint bilinear; piksel dilewati harus terbukti alpha nol.
- Akumulator u16: maks 255×9=2295 aman; buktikan sampel maks tiap template.
- opt-level=3: buktikan golden release = golden debug; laporkan delta ukuran biner bila mudah.
- Overlap encode: error ffmpeg di tengah tidak boleh deadlock/hilang; urutan frame tetap.
- rgb24 pipe hanya bila terbukti yuv hasil swscale sama; kalau tidak terbukti, lewati dan catat.

---

### Task 1: Baseline bench ukuran produksi

- [x] Bench render per template di ukuran/fps produksi, kata/gambar sintetis tetap, seed terkunci, cukup frame untuk angka stabil; catat ms/frame + RSS. Bench di luar jalur produksi (test ignored/example), tidak mengubah perilaku.
- [x] Profil kasar: bagian mana dominan per template (clone, quad, motion blur, pass full-frame, encode pipe) sebatas bisa diukur tanpa dependensi baru.

### Task 2: Hapus clone per frame/sampel

- [x] `Rc<Texture>`/borrow untuk glyph word3d/anime, `made()`, background, caption, decor, layout; clone `Vec<AmScene>` per sampel dihilangkan.
- [x] Golden diff-0 + bench ulang.

### Task 3: Precompute + cache premultiply

- [x] Layout/fit/glyph-list statis per scene/shot; AM post per gambar; premultiplied pixmap per gambar; buang gambar asli sesudah texture jadi; hapus `finish_set` PNG; decode hanya gambar terpakai.
- [x] Golden diff-0 + bench ulang.

### Task 4: Raster + pass exact

- [x] Span alpha per baris texture + early-out konservatif di `quad_uv`, fast-path opaque bila terbukti identitas.
- [x] Akumulator motion blur u16; lewati vignette identitas; fuse pass hanya bila urutan operasi per piksel sama.
- [x] Golden diff-0 + bench ulang.

### Task 5: Build + encode overlap

- [x] `opt-level=3` khusus package oktz-lyric; golden release diff-0.
- [x] Overlap render↔encode (thread penulis + channel terbatas) dengan error handling teruji; rgb24 hanya dengan bukti yuv sama.
- [x] Bench akhir + `cargo test -p oktz-lyric` penuh + fmt + golden dua run. Laporan angka sebelum/sesudah per template, langkah yang dilewati dan sebabnya, keterbatasan panel.
