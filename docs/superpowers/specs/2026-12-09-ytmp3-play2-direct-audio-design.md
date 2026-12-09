# `.ytmp3` + `.play2`: audio langsung dari YouTube

## Tujuan

Hilangkan link SaveTube mati dari `.ytmp3` dan `.play2` memakai resolver
InnerTube yang sudah dibuat untuk `.ytmp4`.

## Kenapa

SaveTube `/download` mengembalikan `downloadUrl` `/file/` yang 302 ke HTML.
`.ytmp3` mengambil link itu sebagai "sukses" pertama dari balapan 4 backend,
lalu mengirimnya ke WA. `.play2` mengunduh HTML itu ke `Vec<u8>` dan ffmpeg
gagal. Akar masalahnya sama: link agregator dipercaya tanpa memastikan itu
benar-benar audio.

## Pendekatan

| Pendekatan | Trade-off | Dipilih |
|---|---|---|
| Resolver InnerTube langsung (`ytplayer`) | URL googlevideo bisa expire; unduhan bisa lambat. Tanpa HTML, tanpa buffer ekstra di `.ytmp3`. | ✅ |
| Validasi `content-type` tiap link (Range 0-15) | Generik, tapi `UreqHttp` tetap membaca sampai 25 MB hanya untuk header. | ❌ |
| Buang SaveTube dari kedua rantai | Diff paling kecil, tapi backend hilang permanen dan penyebabnya tidak ditemukan. | ❌ |

## Desain

- `lib/oktz-scraper/ytplayer.rs`: tambah `resolve_audio(http, video_id) ->
  Result<Format, HttpError>`. Pakai request player `ANDROID_VR` yang sama,
  pilih entri `audio/*` dari `adaptiveFormats`, utamakan `audio/mp4` (itag
  140), lalu `audio/webm`. `playabilityStatus != OK` / tanpa audio → `Err`.
- `plugin/src/download/ytmp3.rs`: tambah `unduh_langsung(ctx, url)` yang
  memetakan `Format` jadi `AudioDownload` dengan `format` dari `mimeType`
  (`m4a`, bukan `mp3`, supaya mimetype WA benar). Pasang sebagai backend
  pertama di `unduh_audio`; hapus `unduh_savetube` dari balapan karena linknya
  terbukti mati. `unduh_audio_nexray` (dipakai `.play`) tidak berubah.
- `plugin/src/search/play2.rs`: `proses` mencoba `unduh_langsung` +
  `unduh_buffer` lebih dulu, lalu ytmp3.ing, lalu `unduh_audio`. Perbarui
  komentar header yang menyebut SaveTube sebagai fallback.
- Error `resolve`/buffer masuk ke `sebab[]` yang sudah ada, jadi pesan galat
  `.play2` tetap menunjukkan tahap yang gagal.

## Non-goal

- Tidak menyentuh `.play`, metadata plugin, flag unduhan, dan pipeline WA.
- Tidak menambah dependency. Tidak menyimpan audio `.ytmp3` di RAM; `.play2`
  tetap perlu buffer karena audio ditanam di kartu HTML.
- Tidak memperbaiki SaveTube; backend itu dicopot dari dua jalur ini saja.

## Yang diserahkan ke builder

- Nama fungsi, urutan fallback, dan format pesan galat.
- Cakupan test: unit untuk pemilihan format audio dan integrasi stub untuk
  kedua plugin.
