# `.ytmp4` langsung dari YouTube + fallback

## Tujuan

`.ytmp4` mengambil video langsung dari YouTube (InnerTube player), bukan
mengandalkan aggregator sebagai jalur utama. Resolusi bisa dipilih lewat flag.
Kalau YouTube menolak, baru turun ke backend aggregator yang uptime-nya paling
baik.

## Kenapa

SaveTube sekarang mengembalikan link `/file/` yang 302 ke HTML, sementara
`.ytmp4` memakai link itu tanpa validasi. Akibatnya `.ytmp4` selalu gagal
walaupun izuka sehat. Jalur langsung menghilangkan ketergantungan pada satu
situs perantara dan memberi kontrol resolusi.

## Bukti kelayakan (diuji 2026-12-09)

Permintaan probe yang lolos, dicatat supaya bisa direproduksi:

```
POST https://www.youtube.com/youtubei/v1/player?key=AIzaSyAO_FJ2SlqU8Q4STEHLGCilw_Y9_11qcW8
content-type: application/json
user-agent: Mozilla/5.0

{
  "context": {"client": {
    "clientName": "ANDROID_VR", "clientVersion": "1.62.27",
    "androidSdkVersion": 32, "osName": "Android", "osVersion": "12",
    "deviceMake": "Oculus", "deviceModel": "Quest 3",
    "hl": "en", "gl": "US"
  }},
  "videoId": "<id>", "contentCheckOk": true, "racyCheckOk": true
}
```

- Respons OK berisi `streamingData.adaptiveFormats` dengan `url`
  `*.googlevideo.com` LANGSUNG (tanpa `signatureCipher`).
- Video uji `dQw4w9WgXcQ`: tersedia 360p muxed, 720p, 1080p, 1440p, 2160p
  (AV1 mp4 dan VP9 webm). `contentLength` tersedia.
- URL tidak membawa parameter `&n=`; `GET Range: bytes=0-1023` membalas
  `206`.
- **Unduhan penuh tidak cepat**: 720p 26 MB butuh 108 detik dari sandbox ini
  (~240 KB/s). Bukan throttle `n`, kemungkinan egress. Panel bisa berbeda,
  tapi desain harus menganggap unduhan besar lambat: mux diberi batas waktu
  panjang, dan kalau lewat batas → fallback aggregator.
- `ffmpeg` tidak ada di sandbox pengembangan, jadi mux remote belum diuji.
  Panel menyediakan ffmpeg lewat launcher; kode tetap harus cek
  `jalur_ffmpeg().is_none()` sebelum memilih jalur mux.
- Client `IOS`/`TVHTML5`/`WEB` gagal dari mesin ini (400/UNPLAYABLE), jadi
  `ANDROID_VR` jadi client utama. `WEB` butuh decipher signature; tidak
  dikerjakan sekarang.

## Non-goal

- Tidak menyentuh `.ytmp3`, `.play`, `.play2` (scraper baru bisa dipakai ulang
  nanti).
- Tidak mengerjakan decipher `signatureCipher` / transform `n` client WEB.
- Tidak menjamin 8K; tergantung sumber. `--max` mengambil yang tertinggi yang
  tersedia.
- Tidak menambah dependency baru.

## Flag

| Perintah | Target | Kirim |
|---|---|---|
| `.ytmp4 <url>` | 720p | video kalau hasil ≤100 MiB, kalau tidak dokumen |
| `.ytmp4 --hd <url>` | 1080p | idem |
| `.ytmp4 --high <url>` (alias `--4k`) | 2160p | dokumen, wajib ≤100 MiB |
| `.ytmp4 --max <url>` (alias `--8k`) | tertinggi ≤4320p | dokumen, wajib ≤100 MiB |

Flag tidak dikenal → pesan contoh, tanpa request. `.ytmp4` tanpa URL tetap
menampilkan contoh seperti sekarang.

## Arsitektur

### 1. Scraper baru: `lib/oktz-scraper/ytplayer.rs`

- `resolve(http, video_id, target_height) -> Result<Pilihan, HttpError>`
- `Pilihan`:
  - `muxed: Option<Format>` (audio+video menyatu, itag 18, maks 360p)
  - `video: Format`, `audio: Option<Format>`
  - `height`, `mime`, `size`
- `Format`: `itag`, `url`, `mime`, `codec`, `height`, `content_length`.
- Client `ANDROID_VR`; context dan versi persis probe yang lolos.
- Pilih video tertinggi `height <= target`; utamakan `avc1` untuk ≤1080p
  (kompatibel WhatsApp), `av01` untuk di atasnya (container mp4), `vp9`
  hanya kalau AV1 tidak ada.
- `muxed` hanya dipakai kalau tidak ada adaptive video `<= target`
  (mis. video hanya punya 360p). Bukan jalur utama, karena target terendah
  720p.
- Audio: itag 140 (`audio/mp4`) kalau video mp4, itag 251 (`audio/webm`)
  kalau video webm.
- Container hasil ikut video: `avc1`/`av01` + `mp4a` → `.mp4`; `vp9` +
  `opus` → `.webm`. Dokumen memakai ekstensi itu, bukan selalu `.mp4`.
- `--max` tanpa batas target memakai tinggi tertinggi yang ada.
- Kalau `playabilityStatus != OK`, tidak ada format cocok, atau
  `contentLength` kosong → `Err`, lanjut fallback.

### 2. Plugin `.ytmp4`

- Parse flag + URL dari `ctx.text`. Ambil `video_id` lewat `kanonik`.
- Alur:
  1. `ytplayer::resolve`
  2. `muxed` (fallback resolusi rendah) → `Reply::video(Ms::url(...))`.
  3. selain itu mux video+audio.
  4. gagal semua → fallback aggregator.
- Fallback aggregator, urut uptime hasil ukur 2026-12-09:
  1. **izuka** (`my.izuka-api.xyz/api/downloader/ytmp4`) — sehat, 15 media
     mp4. Filter `result.data.medias[]` dengan `quality <= target`; pilih
     tertinggi yang ada; kalau tidak ada, pakai tertinggi yang ada dan tulis
     resolusi sebenarnya di caption.
  2. **SaveTube** (`youtube.rs`) — keluarga backend `.play`. Hanya bisa
     ≤1080p; link `/file/` sekarang 302 ke HTML, jadi hasilnya harus
     divalidasi (Range 0-15 + `content-type` media) sebelum dipakai.
  Backend yang menghasilkan link tidak tervalidasi tidak boleh menang diam-diam.
- Kalau semua gagal → `GAGAL` + reaksi ❌.

### 3. Mux

- `ffmpeg -user_agent <UA> -i <video_url> -i <audio_url> -c copy
  -movflags +faststart <tmp>`. `-user_agent` diperlukan karena googlevideo
  bisa menolak UA default ffmpeg.
- Preflight: kalau `jalur_ffmpeg().is_none()`, jalur mux dilewati dan langsung
  fallback aggregator.
- Pakai `MediaSource::path`, jadi byte tidak ditahan di memori.
- Tambah satu fungsi di `oktz-plugin-api/ffmpeg.rs` untuk batas waktu lebih
  panjang dari 60 detik. Unduhan 26 MB saja butuh ~108 detik di sandbox;
  batas mux 15 menit, pemanggil lama tetap 60 detik.
- Berkas sementara di `temp/ytmp4_<ms>.<ext>`. Sebelum mux, hapus berkas
  `ytmp4_*` yang lebih tua dari 1 jam.
- Batas ukuran: **100 MiB** (batas pipeline `BATAS_UNDUHAN_MEDIA`,
  `lib/oktz-wa/pipeline.rs`). Kalau `contentLength` video+audio >100 MiB,
  tolak lebih awal dan sarankan turun resolusi. Ini berarti 4K/8K panjang
  tidak terkirim tanpa perubahan pipeline (lihat "Batas yang perlu
  dikonfirmasi").

### 4. Cara kirim

- Video: `Reply::video(Ms::path(...))` untuk default/`--hd` selama hasil
  ≤100 MiB. WhatsApp bisa mengompres ulang; itu diterima.
- `--high`/`--max`: selalu `Reply::Document` dengan nama
  `judul-<res>.<ext>`, supaya kualitas asli tidak dikompres ulang.
- Dokumen >100 MiB ditolak pipeline, jadi tidak dicoba.
- Dokumen memakai file asli, tanpa transcode.

## Pendekatan yang tidak dipilih

- **yt-dlp**: paling tahan lama, tapi menambah binary + dependency besar di
  panel dan keluar dari pola repo. Ditolak.
- **Hanya flag di atas aggregator lama**: tidak memenuhi permintaan "langsung
  dari YouTube" dan tetap mati saat SaveTube berubah. Ditolak.
- **Decipher WEB sekarang**: paling lengkap resolusinya, tapi menambah
  pemeliharaan besar. Ditunda; `ANDROID_VR` sudah memberi URL langsung.

## Efisiensi

- Scraper hanya memegang metadata (`itag`, `url`, `contentLength`), bukan byte.
- Mux langsung dari URL `googlevideo` ke satu berkas temp: ffmpeg yang
  mengunduh dan menulis, plugin tidak menahan video+audio di RAM.
- `-c copy` saja. Tidak ada transcode. `-movflags +faststart` hanya untuk mp4.
- Satu berkas temp per permintaan; bersihkan `temp/ytmp4_*` yang lebih tua
  dari 1 jam pada awal permintaan berikutnya.
- Tolak dari `contentLength` sebelum mengunduh, bukan setelah.
- Fallback aggregator memakai `MediaSource::url`, jadi plugin tidak
  mengunduh ulang isinya.
- Jalur mux memakai semaphore ffmpeg yang sudah ada; tidak menambah thread
  encoder paralel.

## Batas yang perlu dikonfirmasi

Pipeline menolak media >100 MiB (`BATAS_UNDUHAN_MEDIA`) dan `client.upload`
menerima `Vec<u8>`, jadi semua jalur memuat byte ke RAM. Pilihan:

1. **Terima cap 100 MiB** — DIPILIH 2026-12-09. `--high`/`--max` hanya untuk
   klip pendek; 4K 4 menit (~240 MB) ditolak dengan pesan jelas.
2. Naikkan cap, mis. 300 MB. Cakupan 4K lebih luas, tapi RAM panel dan
   konkurensi berisiko.
3. Streaming upload. Paling benar untuk file besar, tapi proyek terpisah
   (menyentuh `oktz-wa`).

## Keputusan builder

- Nama modul dan bentuk struct boleh disesuaikan dengan pola scraper lain.
- Format pesan galat dan nama berkas dokumen.
- Detail context `ANDROID_VR` boleh diperbarui kalau YouTube mengubahnya,
  selama tidak menambah dependency.
