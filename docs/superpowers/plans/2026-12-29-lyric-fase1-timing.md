# Lyric Fase 1 (pre-roll + basis waktu + kalibrasi lead) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use subagent_driven_development or executing_plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** Teks tampil masuk jendela persepsi −80…+45 ms terhadap onset suara pada ground truth nyata, untuk semua template, tanpa mengubah tampilan/gambar scene.

**Architecture:** Tiga perubahan timing saja: (1) pre-roll alignment 2,5 dtk + hanya baris terdengar untuk semua template (menghapus filter wide +10 dtk), (2) satu basis waktu — koreksi bias alignment yang sama untuk baris AI/transcribe/fallback, dikalibrasi dari ground truth, bukan tebakan, (3) lead dikalibrasi ulang sesudah koreksi bias (lead TK dan kompensasi masuk per template/scene sejauh data mendukung). Diukur ulang dengan ground truth yang sama sebelum/sesudah.

**Tech Stack:** Rust `lib/oktz-lyric`, ground truth JamendoLyrics di `~/workspace/groundtruth-lyric/` (4 klip, 338 kata anotasi manusia, runner + venv stable-ts sudah ada di sana), dump timing Fase 0.

**Spec:** `~/workspace/your_files/proposal-engine-lyric-oktz-rs.md` §4 Fase 1 butir 1, 2, 7 (butir lain Fase 1 — spread berbobot, parser enhanced LRC, snap spectral-flux, center-sampling, encode — di luar scope putaran ini kecuali terbukti perlu untuk target).

## Global Constraints

- Basis: main v0.4.146 + diff Fase 0 belum commit di working tree. **Tanpa commit/push/tag/rilis.**
- Target terukur (signed error predicted−annotated): median per template di −80…−30 ms, p90 ≤ +45 ms, p10 tidak lebih buruk dari baseline secara material. Baseline: TK median −149,9 p10 −307 p90 −31 (n=248); AM median −69,6 p90 +109,4 (n=136). Strata AM tanpa LRC (transcribe gagal, outlier +10 dtk) tidak dipakai untuk konstanta.
- Konstanta hanya dari pengukuran ground truth + pemisahan tahap dump (s_before_onset / s_after_onset / tk_show_s). Dilarang menumpuk koreksi membabi buta: bias alignment, snap onset, dan lead adalah tiga hal berbeda dan harus dihitung terpisah.
- Tampilan tidak berubah: golden frame hanya boleh berubah bila lead TK berubah, dan itu harus disengaja + dicatat; scene/gambar lain diff-0.
- TDD, ponytail diff terkecil, reuse runner ground truth yang ada. RAM slim: tidak ada cache/model baru.
- Overfit waspada: 4 klip kecil. Konstanta dibatasi rentang masuk akal dan dilaporkan per klip, bukan hanya gabungan; perbaikan yang hanya menang di satu klip dan merusak klip lain ditolak.

## Review Focus

- Pre-roll untuk am/mp/anime mengubah jalur probe anime dan klip yang mulai di tengah baris; baris sebelum klip tidak boleh lagi menggeser timestamp, dan lirik di luar rentang tetap error bersih.
- Koreksi bias yang diterapkan ke baris AI juga menggeser kata yang sudah benar; ekor p90 AM yang terlambat tidak boleh makin terlambat.
- Fallback dan AI harus satu basis: baris bersebelahan beda sumber tidak boleh lompat basis.
- Lead TK env `LYRICTK_LEAD_MS` tetap berfungsi; default baru terkalibrasi.
- Kata pertama klip tidak boleh bergeser negatif / hilang karena koreksi+lead.

---

### Task 1: Pisahkan bias per tahap dari dump yang ada

- [x] Dari dump ground truth yang sudah ada, hitung signed error per tahap: s_before_onset, s_after_onset (TK), tk_show_s (TK), s kata AM; per klip dan per source. Ini menentukan berapa koreksi bias vs berapa lead.
- [x] Laporkan tabelnya sebelum mengubah kode.

### Task 2: Pre-roll semua template

**Files:** `lib/oktz-lyric/pipeline.rs` (+ test)

- [x] Test gagal: template non-TK memakai lrc_overlapping + pre-roll, bukan filter wide.
- [x] Samakan cabang alignment render untuk semua template; periksa jalur probe anime konsisten.
- [x] Test hijau; smoke lama tetap hijau.

### Task 3: Satu basis waktu (koreksi bias)

**Files:** `lib/oktz-lyric/align.rs` dan/atau `pipeline.rs` (+ test)

- [x] Test gagal: baris AI dan fallback menerima koreksi basis yang sama; transcribe tanpa LRC juga.
- [x] Implementasi koreksi terkalibrasi Task 1 (konstanta bernama + komentar sumber angka), diterapkan satu kali di satu titik.
- [x] Ukur ulang ground truth TK+AM; bandingkan per klip vs baseline.

### Task 4: Kalibrasi lead

**Files:** `lib/oktz-lyric/scene/tk.rs` dan kompensasi template lain hanya bila data mendukung (+ test, golden bila lead berubah)

- [x] Sesuaikan default lead TK dari sisa error sesudah Task 3; env tetap menang.
- [x] AM/MP/anime: ukur dulu predicted MP/anime di ground truth yang sama sebelum memutuskan kompensasi; jangan mengarang lead per scene tanpa angka.
- [x] Ukur ulang final: median/p10/p90 per template + per klip vs baseline dan target.
- [x] `cargo test -p oktz-lyric` penuh, fmt, golden deterministik; laporan angka sebelum/sesudah + keterbatasan (panel/WhatsApp belum terverifikasi).

## Hasil pelaksanaan 2026-12-29

- Bias per tahap (baseline dump): s_before_onset median -70ms konsisten
  antar-template; snap onset TK median delta 0ms; lead TK median -83,5ms
  menumpuk di atas bias -> tk_show median -150ms.
- Konstanta: ALIGN_BIAS_S +70ms di align_lyrics (AI+transcribe; fallback
  mewarisi lewat median off verify; fallback total tidak digeser),
  TK_LEAD_DEFAULT_S 90->75ms (env LYRICTK_LEAD_MS tetap menang),
  kompensasi masuk non-TK -50ms, pre-roll 2,5 dtk semua template
  termasuk probe anime.
- Sesudah (ground truth sama, dumps_fase1): TK median -65,1 p10 -248,6
  p90 +44,7 (n=174) — target tercapai. AM/MP median -50,3 p90 +95,5
  (n=144), anime median -61,9 p90 +87,5 (n=179) — median target
  tercapai, p90 belum: ekor slow_lrc (p90 +305ms) dan fast_lrc
  (+86ms) adalah error alignment per kata, tidak bisa diperbaiki
  konstanta tanpa merusak median/p10.
- Transcribe tanpa LRC nondeterministik antar-run (fast_nolrc: TK
  terpasang 91 kata baseline, 15 kata run pre-roll/Fase 1; MP 70 lalu
  13) — strata nolrc tidak stabil untuk konstanta.
- Test: 86 unit + 3 golden + 3 smoke hijau, golden deterministik
  (lead golden terkunci eksplisit, tidak berubah), fmt bersih.
  Panel/WhatsApp belum terverifikasi; 4 klip rawan overfit.
