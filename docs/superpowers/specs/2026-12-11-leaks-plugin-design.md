# Plugin `.leaks` — arsip kreator kemono/pawchive

## Intent

Pengguna mencari kreator di kemono.cr / pawchive.pw, memilih kreator, melihat
post miliknya 15 per halaman (terbaru → terlama), memilih satu post, lalu
memilih file mana dari post itu yang dikirim/diunduh. Semua menu dikirim
sebagai `single_select` interaktif; setiap baris adalah command, jadi tidak ada
state sesi.

## Keputusan yang sudah diambil

- Sumber digabung: kedua situs di-query, hasil kreator di-dedupe.
- Urutan post: `published` terbaru → terlama (urutan API).
- Pilih post menampilkan menu file; baris bawah menu = post berikutnya.
- File dikirim langsung oleh bot (`Reply::image` / `video` / `document`).

## Temuan recon

- API sama (Kemono). Tidak ada endpoint search kreator; `GET /api/v1/creators`
  mengembalikan seluruh kreator (kemono ±12 MB/108k, pawchive ±16 MB/101k) dan
  web client memfilter di browser.
- `GET /api/v1/{service}/user/{id}/posts?o=` hanya menerima offset kelipatan 50.
- Detail post: kemono `{post, attachments, previews, videos}`; pawchive flat
  dengan `temp_url` bertanda tangan yang bisa diunduh.
- Host media kemono (`n4.kemono.cr`) tidak terjangkau dari sandbox ini; URL
  tetap dibentuk dari response. Pawchive memakai `temp_url` bila ada.
- Kategori NSFW wajib menyaring kata terlarang lewat `nsfw::safety::terlarang`.

## Perilaku

```
.leaks <query>                        -> kreator, 10/hal, baris "Next" di bawah
.leaks s <page> <query...>            -> halaman kreator berikutnya
.leaks c <site> <service> <id> <page> -> post 15/hal, baris "Next" di bawah
.leaks p <site> <svc> <id> <post> <mpage>
                                      -> menu file post (8/hal) + "Next post"
.leaks m <site> <svc> <id> <post> <mpage> <index>
                                      -> kirim satu file
```

- `site` = `k` (kemono) atau `p` (pawchive).
- Cache daftar kreator di **disk** (`database/cache/leaks.ndjson`, lewat
  `ctx.berkas`), TTL 6 jam dari header baris pertama. RAM tidak menyimpan
  daftar penuh; tiap search membaca file baris per baris.
- Format baris TSV (`site`, `fav`, `service`, `id`, `nama`), ±8 MB; tab/baris
  baru di nama diganti spasi saat menulis. Satu search hanya menahan buffer
  file + maksimal 10 hasil, lalu semuanya di-drop di akhir handler — tidak ada
  cache list di static/RAM setelah command selesai.
- Refresh: dua situs di-fetch paralel, di-dedupe `(service, id)` dengan entri
  `updated` terbaru, diurut `favorited` menurun, lalu ditulis atomik. Gagal
  fetch saat cache basi → cache lama tetap dipakai.
- Search: substring lowercase pada `name`; karena file sudah terurut, berhenti
  setelah 10 hasil terkumpul.
- Parse refresh memakai `serde_json::Deserializer` streaming, bukan
  `Value`/`Vec<Value>`; puncak RAM ±30 MB hanya saat refresh.
- Post: offset API = `(page*15/50)*50`, ambil 1–2 batch 50, potong 15.
- Menu file: `file` + `attachments` + `videos`, dedupe `path`; URL
  `temp_url` > `{server}/data{path}` > `https://n4.{host}/data{path}`.
- Baris "Next post" memakai field `next` dari detail (post lebih lama).

## Keamanan dan kegagalan

- Judul/konten/tag dicek `terlarang`; kena → tolak, tidak kirim media.
- Media hanya dari host `kemono.cr`, `pawchive.pw` (termasuk subdomain).
- HTTP gagal / parsing gagal → template error plugin, reaction `☢`.
- Media gagal diunduh saat kirim: tidak ada fallback (batas `Reply`); pesan
  error tidak dikirim ulang.

## Batas

- Tidak ada unduh massal / zip; satu file per pilihan.
- Tidak ada pencarian judul post (parameter `q` API tidak dipakai).
- Tidak menyimpan riwayat pencarian.
