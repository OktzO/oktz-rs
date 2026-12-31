# Integrasi `.rch` (React Channel WhatsApp) — Design

## Intent

Menambahkan command `.rch` untuk mengirim reaksi emoji atau vote ke pesan
WhatsApp Channel lewat alur web gratis `https://apiii-xrina.my.id/rch`.
Alur hanya memakai endpoint JSON yang dipakai halaman tersebut, termasuk
verifikasi Turnstile lewat solver lokal `bin/cf-solve`, sehingga panel bisa
memanggilnya tanpa browser.

## Goals

- `.rch <link> <emoji...>` mengirim react; maksimal 4 emoji, dipisah koma
  atau spasi.
- `.rch vote <link> <1|2|3>` mengirim vote polling.
- Validasi link pesan channel (`https://whatsapp.com/channel/<id>/<nomor>`,
  query/hash/trailing slash dibersihkan) sebelum request.
- Alur: `GET /rch/v/init` → solve Turnstile (`siteKey` dari respons, fallback
  `0x4AAAAAAFSt8uci-DnRwonJ`) → `POST /rch/v/check` → `POST /rch/send`.
- Proxy rotation per permintaan bersifat opt-in dari env `RCH_PROXIES` /
  `RCH_PROXY` (daftar dipisah koma/spasi); default koneksi langsung. Proxy
  tidak dipakai otomatis dari relay.
  - init, solve Turnstile (`cf-solve --proxy`), check, dan send memakai proxy
    yang sama dalam satu percobaan.
- Retry maksimal 3 percobaan hanya saat proxy opt-in tersedia; tanpa proxy
  hanya 1 percobaan.
- Respons sukses/gagal menampilkan pesan situs; sisa limit ditampilkan bila
  ada di respons.

## Non-Goals

- Redeem kode, VIP, status limit, alias command terpisah.
- Lease/report proxy otomatis lewat relay; proxy hanya dari env opt-in.
- Cookie jar persisten atau simulator browser.

## Approaches

1. **Direct saja** — paling sederhana, tapi IP panel non-Indonesia ditolak dan
   limit 1x/24 jam per IP. Ditolak.
2. **Relay endpoint komposit** — relay menjalankan seluruh alur; ditolak karena
   token Turnstile harus dibuat dari IP proxy yang sama dan `cf-solve` ada di
   panel, bukan relay.
3. **Bot-side proxy (dipilih)** — tambah proxy opsional di `HttpCall`/`UreqHttp`
   dan parameter proxy di solver Turnstile. Bot memakai proxy env yang sama untuk
   solve dan semua request; default off sehingga VPS panel test tetap direct.

## Constraints

- `oktz-scraper` tidak punya klien jaringan sendiri; semua HTTP lewat `HttpGet`.
- Feature `socks-proxy` pada `ureq` (tanpa dependency baru) untuk proxy
  `socks5://`/`socks5h://`.
- Jangan bocorkan credential proxy/secret relay di error atau log.
- Proxy off default; jangan aktifkan `RCH_PROXIES` saat testing di VPS panel.
- `RCH_PROXIES` mendukung skema `http://`, `https://`, `socks5://`,
  `socks5h://`, `socks4://`.
- Error aplikasi dari situs boleh ditampilkan (dipotong 300 karakter); error
  transport/solver memakai pesan generik.
- Tanpa komentar kode yang menjelaskan hal jelas; `Result`/`?`, hindari
  `unwrap()` di jalur produksi.
- Reuse `lib/oktz-scraper/turnstile.rs` (`token_proxy`), plugin archetype
  `plugin/src/tools/*`.

## File Structure

- `lib/oktz-plugin-api/registry.rs`: field `proxy` + builder `.proxy()` pada
  `HttpCall`.
- `lib/oktz-plugin-api/ureq_http.rs`: agent per-request dengan proxy.
- `Cargo.toml`: feature `socks-proxy` ureq.
- `lib/oktz-scraper/turnstile.rs`: `token_proxy(url, sitekey, proxy)`.
- `lib/oktz-scraper/rch.rs` (baru): validasi link/emoji, parsing proxy env
  opsional, alur init/solve/check/send, retry saat proxy aktif.
- `lib/oktz-scraper/lib.rs`: daftarkan `pub mod rch;`.
- `plugin/src/tools/rch.rs` (baru): command `.rch` + format balasan + tes.
- `plugin/src/tools/mod.rs`: daftarkan `pub mod rch;`.
- `.env.example`: dokumentasi `RCH_PROXIES`/`RCH_PROXY`.
- `README.md` / `README.id.md`: sebut `.rch` di daftar pemakai Turnstile solver.

## Review Focus

- Emoji lebih dari 4, kosong, atau ada whitespace di dalam entri → ditolak
  sebelum HTTP dan tidak memakai limit.
- Link profil channel tanpa angka atau domain bukan WhatsApp Channel → ditolak
  sebelum HTTP.
- Proxy dengan kredensial gagal → pesan error tidak memuat user/password proxy
  atau secret relay.
- Semua request situs dalam satu percobaan memakai proxy yang sama dengan
  `cf-solve`; tanpa env proxy tidak ada request yang memakai proxy.
- Default tanpa env `RCH_PROXIES` tetap satu percobaan langsung (tanpa retry).
