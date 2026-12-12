# Twitter/X Downloader (`.xdl`, `.x`, `.twitter`)

## Intent

Command buat mengunduh video/foto dari satu post X/Twitter. Prioritas: cepat.
Satu request JSON biasanya, media diunduh langsung dari `video.twimg.com`
(bukan proxy pihak ketiga). Ada cadangan kalau sumber utama gagal.

## Pendekatan yang dipilih

1. **Syndication publik** `cdn.syndication.twimg.com/tweet-result?id=<id>&lang=id&token=<acak>`
   - 1 GET, tanpa auth, JSON resmi X.
   - Media: `mediaDetails[].video_info.variants[]` (mp4) dan
     `media_url_https` / `url` untuk foto, plus `ext_alt_text` sebagai alt.
   - URL media langsung `video.twimg.com` / `pbs.twimg.com`.
2. **Fallback** `api.fxtwitter.com/status/<id>` kalau (1) gagal, `{}`, 404,
   429, atau tanpa media sama sekali padahal tweet ada.
   - Media: `tweet.media.videos[].url`, `tweet.media.photos[].url` (proxy
     `d.fxtwitter.com`).
3. Port lama `x2twitter_dl` tidak dipakai: 2 POST + parse HTML, lebih lambat.

Dipilih user (opsi 1: cepat + fallback).

## Perilaku

- Input: link post (`x.com`, `twitter.com`, `mobile.twitter.com`,
  `vxtwitter.com`/`fxtwitter.com` tidak wajib). ID diambil dari
  `/status(es)?/<id>`, termasuk share-link `?s=46`.
- Bukan link X → contoh pemakaian, tanpa request jaringan.
- Video: varian `video/mp4` bitrate tertinggi. `animated_gif` → `video_gif`.
- Foto: satu → `Reply::image`; banyak → `Reply::sequence` (teks caption dulu,
  lalu tiap media), karena tidak ada varian album di `Reply`.
- Campuran video+foto: video dulu (sama seperti `aio`).
- Caption: teks tweet, nama + `@screen_name`, jumlah media.
- Gagal total → pesan gagal + reaksi `❌`; error jaringan/parse → `☢`.

## Non-goal

- Thread lengkap, quote tweet, profil/timeline, unduh mp3 terpisah.
- Cache, retry berlapis, atau API berbayar.

## Yang diserahkan ke builder

- Nama modul scraper: `lib/oktz-scraper/twitter.rs` (fungsi baru
  `x_dl`, port lama dibiarkan) atau modul baru `twitter_dl.rs`.
- Bentuk nilai balasan fungsi scraper dan pemilihan varian bitrate.
