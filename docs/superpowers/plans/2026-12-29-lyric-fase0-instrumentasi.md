# Lyric Fase 0 (instrumentasi + golden frame + ground truth) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use subagent_driven_development or executing_plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** Mengukur, bukan menebak: dump timing per kata, golden frame hash keempat template, tes offset encode impuls, dan harness ground truth — tanpa mengubah perilaku render/timing produksi sama sekali.

**Architecture:** Semua tambahan bersifat observasi: dump JSONL di balik env, field sumber per baris yang kompatibel serde, test golden dengan seed terkunci, dan tool/test pengukuran di luar jalur produksi. Fase 1 (perbaikan timing) dan Fase 2 (optimasi render) tidak disentuh.

**Tech Stack:** Rust workspace oktz-rs, `lib/oktz-lyric`, ffmpeg/ffprobe sistem untuk tes impuls.

**Spec:** `~/workspace/your_files/proposal-engine-lyric-oktz-rs.md` §4 Fase 0 (di luar repo; ringkasannya ada di plan ini).

## Global Constraints

- Basis: main v0.4.146 (`ad25dcdd`), lokal bersih. Hasil akhir di working tree lokal saja: **tanpa commit, push, tag, rilis** kecuali user memerintahkannya terpisah.
- Nol perubahan perilaku produksi: frame, timestamp, caption, dan output mp4 untuk input sama harus identik sebelum/sesudah. Dump hanya aktif bila env diset.
- Ponytail: pakai kode/dependensi yang sudah ada; jangan tambah dependensi baru kalau hash/JSON bisa dari yang sudah di workspace (cek dulu; `sha2` ada di Cargo.lock tapi belum tentu dependensi oktz-lyric — hash sederhana yang deterministik dan terdokumentasi boleh bila menambah dependensi tidak sepadan, tapi sebutkan tradeoff-nya).
- TDD: test gagal dulu untuk tiap perilaku baru.
- RAM slim: tidak ada cache statis baru, tidak ada alokasi per frame saat dump mati.
- Ground truth lagu nyata tidak boleh dikarang: klip nyata + anotasi manual adalah data yang belum ada. Yang dibangun sekarang harness + format datanya + ground truth sintetis yang onset-nya diketahui persis; laporan akhir menyebut persis apa yang masih butuh klip nyata dari user/panel.

## Review Focus

- Probe JSON lama (tanpa field sumber) harus tetap terbaca.
- Dump env diset ke path tidak valid: render tidak boleh gagal karenanya (atau gagal jelas sebelum render mahal — pilih satu, test-kan).
- Golden frame harus deterministik lintas run dan cache-hangat vs renderer segar.
- Seed template non-TK berasal dari `Date.now()%1000` di shared.rs — golden mengunci seed di level plan/renderer, bukan mengubah produksi.
- Tes impuls harus membedakan offset audio vs video, bukan cuma durasi total.

---

### Task 1: Sumber per baris + dump timing per kata

**Files:**
- Modify: `lib/oktz-lyric/types.rs`, `lib/oktz-lyric/align.rs`, `lib/oktz-lyric/pipeline.rs` (dan `text.rs`/`scene/tk.rs` hanya bila perlu untuk tahap merge/lead)
- Create: modul dump kecil bila perlu (mis. `lib/oktz-lyric/debug.rs`), daftarkan di `lib.rs`
- Test: unit test di modul terkait + `lib/oktz-lyric/tests/smoke.rs` bila jalur pipeline perlu dibuktikan

**Interfaces:**
- Produces: tiap baris alignment tahu sumbernya (`ai` / `fallback` / `transcribe` / `lrc` / kosong untuk data lama) dengan serde default; dump JSONL per kata berisi minimal: template, teks kata, line_id, sumber baris, `s`/`e` sebelum onset, `s` sesudah onset, dan untuk TK waktu kartu tampil (hasil lead) bila bisa diambil tanpa mengubah plan; kind scene per kata bila plan menyediakannya tanpa refactor besar — bila tidak, catat sebagai keterbatasan eksplisit di laporan, jangan refactor plan demi dump.

- [x] Test gagal: probe JSON lama tanpa field sumber tetap deserialize; `verify_alignment` menandai baris AI vs fallback dengan benar.
- [x] Implementasi field sumber + penandaan di semua jalur pembuatan alignment (verify, fallback total, transcribe, aligned_from_lrc).
- [x] Test gagal: dump mati tanpa env (tidak ada file), dump hidup menulis JSONL valid per kata dengan tahap sebelum/sesudah onset.
- [x] Implementasi dump env-gated di pipeline render; kegagalan tulis dump tidak menggagalkan render.
- [x] `cargo test -p oktz-lyric` hijau.

### Task 2: Golden frame keempat template

**Files:**
- Create: `lib/oktz-lyric/tests/golden.rs` + file hash golden di `lib/oktz-lyric/tests/`
- Modify: hanya bila renderer/plan butuh akses test yang sudah publik — utamakan API yang ada

**Interfaces:**
- Produces: daftar kasus (template, ukuran kecil tapi representatif, seed terkunci, kata/gambar sintetis tetap, daftar `t` mencakup awal kata, tengah transisi, motion blur/glide bila terpicu, fade akhir) → hash frame; mode update eksplisit via env; laporan mean/max diff saat mismatch sebatas yang bisa dihitung dari hash (bila hanya hash, sebutkan).

- [x] Test gagal dulu (golden belum ada / hash kosong), lalu generate golden dari kode saat ini dan kunci.
- [x] Buktikan deterministik: run dua kali + renderer segar vs cache-hangat di `t` sama menghasilkan hash sama.
- [x] Ukur dan laporkan ms/frame per template pada kasus golden (angka laporan, bukan assert rapuh) dan RSS proses test bila mudah diambil tanpa dependensi baru.
- [x] `cargo test -p oktz-lyric` hijau, termasuk smoke lama.

### Task 3: Tes offset encode impuls

**Files:**
- Create: test/tool pengukuran (ignored test atau contoh biner kecil di `lib/oktz-lyric/tests/` / `examples/`) yang memakai `FrameEncoder`/argumen encode produksi, bukan salinan argumen yang bisa drift
- Modify: `lib/oktz-lyric/encode.rs` hanya untuk mengekspos yang perlu diukur, tanpa mengubah argumen produksi

**Interfaces:**
- Produces: angka ms offset audio terhadap video pada output mp4 untuk impuls di `t` diketahui (ffprobe `start_time` kedua stream + deteksi onset impuls di audio hasil decode), dijalankan di VM ini dengan ffmpeg sistem; hasil dicatat di laporan akhir.

- [x] Bangun audio impuls sintetis + frame polos lewat jalur encode produksi.
- [x] Ukur offset; laporkan angka + metode + keterbatasan (ffmpeg VM ≠ ffmpeg panel/WhatsApp player).
- [x] Test tidak boleh membuat `cargo test` reguler lambat/flaky: tandai ignored bila perlu, dengan perintah menjalankannya tertulis.

### Task 4: Harness ground truth + laporan Fase 0

**Files:**
- Create: format data ground truth (JSON: klip, kata, onset anotasi, strata tempo/LRC) + penghitung signed error median/p90 per strata, sebagai modul/test/tool kecil yang bisa dipakai ulang di Fase 1
- Create: laporan hasil Fase 0 di `~/workspace/your_files/` (di luar repo) — atau serahkan datanya ke pemanggil untuk ditulis

**Interfaces:**
- Produces: penghitung statistik teruji dengan data sintetis yang error-nya diketahui persis (termasuk strata awal/tengah frasa, AI/fallback, kind scene); contoh format terisi data sintetis berlabel jelas sintetis.

- [x] Test gagal: median/p90 signed error per strata pada dataset sintetis yang jawabannya diketahui.
- [x] Implementasi penghitung + parser format.
- [x] Jalankan seluruh verifikasi: `cargo test -p oktz-lyric`, fmt check file yang disentuh, clippy sebatas feasible; catat kegagalan pre-existing dengan buktinya bila muncul.
- [x] Laporan: apa yang terukur (angka), apa yang belum (klip nyata, panel, WhatsApp), dan rekomendasi konstanta Fase 1 hanya sejauh data mendukung — tanpa mengarang.
