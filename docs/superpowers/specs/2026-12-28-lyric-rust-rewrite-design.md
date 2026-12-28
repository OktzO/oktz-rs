# Rewrite Lyric Video Plugins ke Rust — Design

**Date:** 2026-12-28
**Status:** Approved (approach A + strict per-task memory flush)

## Problem

Tiga plugin JS (`plugins/maker/lyricanime.js`, `lyricam.js`, `lyricmp.js`) total 4.680 baris dengan ~70% duplikasi. Bottleneck:

- Rasterizer 3D per piksel di JavaScript (`quad()`), alokasi array per operasi.
- Scene 2D di-render ulang dan di-`getImageData` tiap frame (`lyricam`, `lyricmp`).
- Pipeline encode berlapis: proses/worker per segmen, banyak ffmpeg, concat, lalu `fitSize()` re-encode sampai 4x.
- Salinan frame RGBA penuh tiap frame; motion blur mengalikan render scene.
- Crate/proses eksternal: `yt-dlp`, `gallery-dl`, `stable-ts`, ffmpeg dipanggil berulang.
- RAM besar dan menetap: frame buffer, accumulator, copy, tekstur, gambar, worker ganda, cache global.

Target rewrite: satu engine Rust bersama untuk tiga template, performa lebih baik, dan **tidak ada cache/state berat yang bertahan setelah task selesai**.

## Goals

- Satu crate engine `lib/oktz-lyric`, tiga plugin tipis di `plugin/src/maker/`.
- Renderer native Rust CPU: 2D via `tiny-skia` + `ab_glyph`, 3D quad rasterizer Rust, glyph/texture cache **hanya per job**.
- Satu pass ffmpeg: rawvideo RGBA → libx264 + mux audio + `faststart`; tanpa segmen, concat, atau re-encode rutin.
- Semua memori berat task hidup di proses child yang mati setelah task selesai; OS langsung mereklaim 100% memori.
- Tidak ada cache lintas job: tanpa global glyph atlas, texture cache, font cache, image cache, plan cache, HTTP pool persisten, atau worker daemon.
- Peak RAM hanya lonjakan sementara selama job; setelah child exit, RAM bot kembali ke baseline.
- Romanisasi Chinese dihapus: Hanzi ditampilkan apa adanya (tanpa crate `pinyin`).

## Non-goals / anti-goals

- Bukan port pixel-identical Canvas JS; target gaya visual dan perilaku scene yang sama.
- Tidak mengganti `yt-dlp`, `gallery-dl`, `stable-ts`/Python, atau ffmpeg di fase ini.
- Tidak pakai GPU, `wgpu`, atau model Whisper native.
- Tidak menyimpan hasil/texture/gambar/audio antar job dengan alasan "hemat waktu".
- Tidak menambah cache global di proses bot utama.
- Upload GitHub dan caption suffix dihapus: hemat storage, tanpa token/network tambahan. Caption hanya metadata lagu/theme/sync.
- Progress edit pesan WhatsApp tidak masuk v1 karena plugin API belum punya edit-message; v1 kirim balasan akhir (log progres tetap terstruktur).

## Constraints

- Panel Pterodactyl: 4 vCPU / 8192 MiB, binary statis `oktz`; rilis tetap satu asset.
- Handler plugin sinkron dan sudah dijalankan lewat `spawn_blocking`.
- Satu child proses berat pada satu waktu (probe atau render) untuk membatasi peak RAM; menunggu gambar custom tidak memegang lock render.
- Jangan menyentuh perubahan lain di worktree; hanya crate baru + plugin baru + wiring minimal.
- Dependency baru hanya yang jelas untung; utamakan crate yang sudah ada di workspace/lock.

## Approaches

### A. Rust engine + child process per job + tool eksternal tetap (dipilih)

Semua pipeline berat (resolve, download, decode/resize, alignment, beat, render, encode) di crate Rust dan dijalankan di child process sekali pakai. Parent bot hanya orkestrasi ringan. `yt-dlp`, `gallery-dl`, `stable-ts`, ffmpeg tetap dipakai.

Trade-off: satu proses tambahan per job (~startup biasa), tetapi menjamin memori task hilang total saat exit dan menghindari cache global. Win performa utama tetap didapat dari rasterizer Rust dan single-pass encode.

### B. Lihat was: Rust engine in-process

Lebih sedikit proses, tetapi memori hanya kembali lewat allocator purge/decay dan rawan cache/static ikut menetap. Tidak memenuhi syarat "semua memori task langsung flush bersih".

### C. Renderer Rust saja, pipeline tetap JS

Diff lebih kecil, tetapi duplikasi 3 file, pipeline encode berlapis, dan manajemen memori JS tetap ada. Tidak dipilih.

## Design

### Struktur

```
lib/oktz-lyric/
  lib.rs        API Job, Template, run_job, hasil
  job.rs        protokol job JSON (parent <-> child), validasi
  input.rs      parseInput, parseTime, parseLRC
  song.rs       LRCLIB, wrapper yt-dlp resolve/download
  align.rs      subprocess stable-ts, verifikasi, char times
  text.rs       normalisasi NFKC, split, romanisasi JP, buildWords
  images.rs     folder/Pinterest/Jikan/custom, decode + resize
  audio.rs      trim, beat analysis PCM
  plan.rs       planner scene/shot tiga template
  camera.rs     buildTrack/buildCamera + Gaussian smoothing
  raster.rs     framebuffer RGBA, quad perspektif, bilinear, mipmap, blend, motion blur
  glyph.rs      glyph atlas/texture per job via ab_glyph + tiny-skia
  scene_anime.rs / scene_am.rs / scene_mp.rs
  encode.rs     ffmpeg single-pass, budget ukuran dari MAX_SEND
plugin/src/maker/
  lyricanime.rs
  lyricam.rs
  lyricmp.rs
  mod.rs        (daftar modul; kategori "maker")
src/main.rs     subcommand internal `__lyric-job <job.json>` (hidden)
```

### Lifecycle job dan memori

1. Handler plugin di proses bot hanya validasi input, cek quota, tulis `job.json` kecil ke temp dir `oktz-lyric-<pid>-<seq>/`, lalu spawn `current_exe() __lyric-job <job.json>`.
2. Child process melakukan seluruh pekerjaan berat:
   - resolve LRCLIB/yt-dlp, download audio, gambar, memuat font aset;
   - decode/resize gambar (`fast_image_resize`);
   - trim + stable-ts alignment;
   - beat analysis;
   - bangun plan/camera/texture/glyph atlas;
   - render frame dengan thread pool terbatas (default `min(2, cores-1)`, maks 4 via env);
   - stream frame RGBA berurutan lewat bounded channel (`workers + 1` slot) ke satu ffmpeg;
   - ffmpeg encode + mux audio + `faststart` ke `out.mp4`.
3. Child exit (sukses/gagal/timeout/dibatalkan) → kernel langsung membebaskan seluruh memori child (heap, mmap, thread, tekstur, font, image, framebuffer, cache). Tidak ada decay/arena yang tertinggal.
4. Parent menunggu child dengan timeout; jika timeout/batal, bunuh seluruh process group (`setpgid` + kill `-pgid`) supaya ffmpeg/yt-dlp/python ikut mati.
5. Parent membaca `result.json` kecil, memanggil `oktz_core::purge_memory()` untuk sisa alokasi parent, dan mengembalikan `Reply::video(MediaSource::path(out.mp4), caption)`.
6. Cleanup temp dir:
   - child menghapus file kerja internal sebelum exit bila memungkinkan;
   - parent menjadwalkan pembersihan `out.mp4` + dir setelah jendela kirim (sweeper ringan berbasis timestamp; tanpa memori bermakna), dan menyapu dir stale saat job berikutnya/boot.
   - Pipeline WA membaca video dari path saat kirim; tidak ada byte video disimpan di parent sebagai state.

Aturan cache:

- Semua resource masuk struct `JobSession` milik child; tidak ada `OnceLock`/`lazy_static` berisi texture/font/gambar/plan/romanizer.
- HTTP `ureq::Agent` dibuat per job dan ikut mati.
- Asset statis di disk (TTF dekoratif repo, font CJK sistem) boleh ada karena bukan cache RAM; isi font dibaca per child dan dibebaskan saat exit. Tidak ada cache font di parent.
- Tidak ada preload model/dictionary global di proses bot.
- `text.rs` menyimpan romanizer JP hanya di child per job; tidak disimpan di parent.

Guard memori:

- Sebelum tahap berat, child cek MemAvailable/cgroup v2 seperti kode JS; gagal cepat dengan pesan ramah bila di bawah ambang.
- Buffer frame dialokasikan sekali per worker thread lalu dipakai ulang; tanpa alokasi/salinan frame penuh per frame.
- `fitSize` bukan jalur normal: budget bitrate dihitung di awal dari `MAX_SEND`; fallback re-encode hanya bila output melebihi batas.

### Pipeline tahap

- Song resolve: `ureq` untuk LRCLIB; `yt-dlp` dengan argumen saat ini dan retry client list.
- Audio: satu trim sekali; file trim dipakai untuk stable-ts; decode PCM untuk beat analysis (tidak encode ulang berkali-kali).
- Alignment: subprocess Python `stable-ts` yang sama; verifikasi baris dan char timing di Rust.
- Text: NFKC via `unicode-normalization`, boundary via `unicode-segmentation`; Chinese dibiarkan Hanzi; Japanese romanisasi native via `ib-romaji` (lihat spike gate); aksen Latin di-fold ke ASCII; script non-Latin lain (Korea, Kiril, Thai, dll.) ditampilkan apa adanya tanpa transliterator baru.
- Images: folder lokal → Pinterest/gallery-dl → Jikan; decode `image`, resize SIMD `fast_image_resize`; hanya tekstur hasil resize yang disimpan selama render.
- Beat: analisis envelope/flux di Rust dari PCM ffmpeg.
- Render: planner + camera track deterministik; texture/glyph dibangun sekali per job; rasterizer f32 Rust.
- Encode: satu ffmpeg `-f rawvideo -pix_fmt rgba -s WxH -r FPS -i - ... audio ... -c:v libx264 -preset veryfast -crf 19 -maxrate ... -pix_fmt yuv420p -movflags +faststart`.

### Dependency

Sudah ada di lock/workspace, tinggal dipakai:

- `image` (JPEG/PNG/WebP), `tiny-skia` (std+simd), `ab_glyph`, `ureq`, `serde`, `serde_json`, `tracing`, `url`, `rand`.

Crate baru (ringan/terukur):

- `unicode-normalization` — NFKC.
- `unicode-segmentation` — grapheme/word boundary.
- `fast_image_resize` 6 dengan `default-features = false` — resize SIMD; benchmark publik ~3–15x lebih cepat dari resize `image`, tanpa menarik rayon/image feature. Integrasi via buffer mentah; bila API tidak cocok, fallback resize `image`.
- `ib-romaji` 0.2 (MIT, kamus embedded ~4,8 MiB) — romanisasi Jepang native; pengganti kuroshiro+kuromoji. **Spike gate:** ukur ukuran binary dan RSS; jika tidak layak, fallback helper Node kecil khusus romanisasi JP.

Tidak dipakai:

- `pinyin`/`pinyin_pro` — Chinese romanisasi dihapus.
- `rayon`/`crossbeam` — cukup `std::thread::scope` + `std::sync::mpsc::sync_channel`.
- `reqwest`, `resvg`, `cosmic-text`, `rustybuzz`, `wgpu`, `whisper-rs`, `ort`.

Tool eksternal tetap: ffmpeg, yt-dlp, gallery-dl, python3 + stable-ts.

### Font dan penanganan script

- Font dekoratif (`LASerif`, `LABebas`, `LAAnton`, `LAPop`, `LAHand`, `AMSans`, `AMHand`, `MPHand`, `MPTall`, `MPBold`, `MPClean`) disimpan sebagai asset statis repo di `assets/fonts/lyric/`; tidak diunduh per job.
- Font CJK memakai font sistem (`/usr/share/fonts/**`, mis. Noto Sans CJK) atau env `LYRIC_CJK_FONT`; operator memasang `fonts-noto-cjk` seperti instruksi plugin JS. Tidak ada download font CJK per job.
- Child memindai/memuat font ke memori hanya selama job; keluar child = bebas total. Parent tidak menyimpan `FontArc`/atlas.
- Jika font glyph tidak ditemukan, render pakai font fallback sistem; bila tetap tidak ada, gagal jelas sebelum render (bukan tofu diam-diam).
- Chinese/Hanzi tampil asli; Japanese kana/kanji diromanisasi; Huruf Latin beraksen di-fold; script lain tampil asli dan butuh glyph fallback sistem.

### Custom image mode

- Hook pipeline sempit: pesan media tanpa caption saat ini berhenti di `NoBody` sebelum `answer_handler`. Tambah cabang khusus di `Pipeline::process`: jika pesan membawa media, body kosong, dan `sessions` berisi penanda sesi custom lyric untuk `(chat, sender)`, teruskan ke `answer_handler`; selain itu perilaku `NoBody` tidak berubah. Ada test regresi untuk pesan media biasa tanpa sesi.
- Sesi custom hanya menyimpan metadata kecil (job id, jumlah gambar, path file); byte gambar langsung ditulis ke job dir disk lalu dibebaskan. Tidak ada `Vec<u8>` album di session.
- Penentuan jumlah gambar:
  - `lyricam`/`lyricmp`: hitung dari LRC lewat `slotsFor` di probe child ringan yang me-resolve lagu/LRC lalu exit.
  - `lyricanime`: jika LRC tersedia hitung dari baris dalam rentang; jika tidak, probe child menjalankan trim + alignment untuk mendapatkan jumlah baris.
  - Probe menulis `probe.json` kecil (metadata lagu + hasil alignment/words) ke job dir; render child membaca itu, jadi alignment tidak diulang. File probe dihapus setelah job selesai.
- Menunggu gambar custom (maks 5 menit, idle timeout 90 detik seperti JS) tidak memegang lock render; lock diambil saat probe dan saat render. `batal`/`cancel` memberi balasan batal lalu menghapus job dir dan mengosongkan sesi. Jika sesi dimulai saat job lain berjalan, probe menunggu giliran (bukan menolak).
- Setelah jumlah gambar cukup, parent spawn render child dengan `probe.json` + path gambar; quota diambil saat render dimulai dan dikembalikan bila gagal.

### Timeout, cancel, queue

- Batas per tahap di child mengikuti JS: resolve 60 detik, download audio 180 detik, alignment 240 detik, render/encode 300 detik, `fitSize` fallback 600 detik.
- Hard cap parent: 20 menit per job (probe + render), di luar waktu tunggu gambar custom.
- Antrean job: tunggu maksimal 5 menit bila child berat lain masih jalan, lalu tolak dengan pesan sibuk (setara lock JS).
- Cancel: hanya mode custom yang punya `batal`/`cancel` saat menunggu gambar; render aktif dibatalkan lewat timeout, error, atau shutdown bot. User tidak bisa cancel render lewat chat di v1.
- Child dibuat dalam process group sendiri; timeout/shutdown membunuh `-pgid` (ffmpeg/yt-dlp/python ikut mati). Di Linux child memasang `PR_SET_PDEATHSIG=SIGKILL` supaya mati bila parent mati. Sweeper startup menghapus job dir stale > 24 jam dan memastikan tidak ada child liar dari PID yang sudah mati.

### Plugin integration

- Tiga command `lyricanime`, `lyricam`, `lyricmp` + alias sama.
- Quota harian terkonfirmasi: pertahankan key legacy `lyricAmQuota` dan `lyricMpQuota`, tambah key `lyricQuota` untuk `lyricanime`; limit owner ∞, admin 3, user biasa 2, reset pukul 00:00 WIB; ambil saat render dimulai, kembalikan bila job gagal. Tiga command tidak berbagi kuota satu sama lain.
- Mode custom mengikuti bagian Custom image mode.
- Caption dan `Reply::Video(MediaSource::path(out.mp4))`. Tanpa upload GitHub: tidak ada `githubCaptionSuffix`, tidak ada request/asset storage tambahan.
- Error/timeout: child dibunuh, temp dir dihapus, kuota dikembalikan bila belum terkirim.
- Progress edit WhatsApp tidak ada di v1; plugin mengembalikan balasan akhir. `tracing` mencatat progres tahap.

## Testing

- Unit test Rust: parser input/waktu/LRC, verify alignment, planner/camera parameternya, layout/glyph metrics, romanisasi JP, memory guard parsing.
- Integration test lokal (ffmpeg opsional): 2–3 detik 320x180 dengan audio sintetis + 2 gambar fixture; assert output mp4 valid, ukuran di bawah budget, temp dir pembersih.
- Test lifecycle memori:
  - jalankan 3 job berurutan dan ukur RSS parent sebelum/sesudah; tidak boleh naik menetap setelah `purge_memory`;
  - pastikan child PID sudah tidak ada setelah selesai/timeout;
  - pastikan tidak ada file job tersisa setelah cleanup.
- Benchmark script: waktu fase render, total job, peak RSS child, jumlah proses ffmpeg/encode.
- Golden visual: ambil beberapa frame referensi dari JS lama untuk dibandingkan manual; bukan pixel-diff wajib.

## Tahapan

1. Spike dependency: `ib-romaji` vs helper JP, `fast_image_resize` + `tiny-skia` ukuran binary/RSS.
2. Skeleton crate `oktz-lyric` + job JSON + hidden subcommand + lifecycle child/timeout/cleanup + purge parent.
3. Pipeline native: input/LRC/song/align/beat/images/text + test.
4. Raster engine: framebuffer, quad, glyph/texture per job, camera, motion blur.
5. Tiga template scene + renderer.
6. Single-pass encode + worker pool bounded + budget ukuran.
7. Plugin handlers, quota, custom flow, caption/upload, lock.
8. Benchmark, memory verification, cutover.
