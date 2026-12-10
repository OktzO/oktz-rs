# .oktzbanana: ClothesChange utama, Qwen fallback

## Tujuan

`.oktzbanana` tetap menerima prompt + gambar (caption/reply), tapi provider
utamanya AI Photo Editor `clotheschange.ai`. Provider lama
(`oktz_scraper::openmedia`, Gradio HF Qwen Image Edit) dipakai sebagai fallback.

## Non-tujuan

- Tidak mengubah command, meta, cooldown, format balasan, atau reaction.
- Tidak menambah opsi model/ratio; pakai default UI: `image_to_image`,
  `clothes_change_ai`, `output_count=1`, `token_type=free`.
- Tidak login, tidak Credits, tidak proxy/IP rotation.

## Pendekatan

- `lib/oktz-scraper/clotheschange.rs` baru. Alur hasil scrape bundle Nuxt:
  1. `GET /v6.0/api/creation/image/models` dengan `X-Identity-Id` + `Referer`
     untuk mendapat `X-Next-Secret`.
  2. Dekripsi secret via RSA-OAEP-SHA256 memakai kunci privat yang memang
     dikirim situs di bundle JS.
  3. `GET /v6.0/api/creation/file/upload/request?count=1&file_suffix=<ext>`
     → `PUT` gambar ke URL presigned → pakai URL tanpa query.
  4. `POST /v6.0/api/creation/request` dengan body JSON di atas dan header
     `X-Timestamp` + `X-Signature` = HMAC-SHA256
     (`ts\nPOST\npath\nsha256(body)\nidentity`).
  5. Poll `GET /v6.0/api/creation/history` tiap 3 detik maks ~120 detik;
     `task.status=2` + `result_url` = sukses, `-1` = gagal.
  6. Download `result_url`, kembalikan byte.
- Semua request lewat `HttpGet`/`HttpCall` yang sudah ada. `POST /creation/request`
  wajib HTTP/2; `HttpGet` dapat method `post_h2` (default delegate ke `call`,
  implementasi nyata di `UreqHttp` pakai `h2` + `rustls` + `tokio`).
- `plugin/src/ai/oktzbanana.rs`: panggil `clotheschange::edit`; pada `Err`
  apapun panggil `openmedia::edit`. Pesan kuota hanya ditampilkan kalau kedua
  provider gagal dan error terakhir menyebut quota.
- Dependency baru di `oktz-scraper`: `rsa` (feature `sha2`), `sha2`, `hmac`.
  `base64` dan `rand` sudah ada.

## Batas yang diterima

- Skema signing ini milik situs; perubahan bundle/API bisa merusak provider
  utama. Fallback menjaga `.oktzbanana` tetap berfungsi.
- Create anonim dibatasi per IP. IP datacenter yang sudah banyak request dapat
  `601 Need Login`; plugin rotasi identity lalu fallback Qwen.
- Identity memakai pool 50 ID yang didaftarkan lewat browser asli saat
  implementasi; ID acak ditolak server (`601 Need Login`). Rotasi atomic,
  kuota gratis ~10 gambar/hari per ID.
- Free quota anonymous per identity/IP; kuota habis → fallback ke HF.
