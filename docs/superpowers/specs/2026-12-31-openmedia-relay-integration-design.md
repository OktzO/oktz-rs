# Integrasi openmedia.tools dengan relay proxy rotasi

## Intent

Bot WhatsApp `oktz-rs` sudah memiliki scraper `openmedia.tools` (`lib/oktz-scraper/openmedia.rs`)
sebagai fallback `.nanobanana`, tetapi memanggil Gradio Space `*.hf.space` langsung dari IP panel.
Kuota ZeroGPU dihitung per IP, sehingga pemakaian berulang cepat kena 429. Relay di
`~/rester/relay` sudah mengelola ~13k proxy publik dengan rotasi dan cooldown; tujuannya agar
setiap generasi openmedia keluar lewat IP yang berputar tanpa mengubah arsitektur bot.

## Goals

- Setiap pemanggilan openmedia dari bot memakai satu IP proxy yang di-lease dari pool relay,
  dan IP itu dilaporkan kembali (cooldown bila gagal).
- Alur Gradio 3 langkah (POST `infer` → SSE `complete` → unduh hasil) selesai dengan satu proxy
  yang sama, karena `event_id`/sesi dan kuota GPU terikat pada satu IP.
- Konfigurasi relay opsional lewat env bot; tanpa env, perilaku lama (langsung) tetap jalan.

## Non-goals

- Tidak mengganti endpoint `/fetch` menjadi proxy umum ke `*.hf.space`.
- Tidak menambah dukungan SOCKS5 / HTTP CONNECT atau TLS insecure ke `UreqHttp` di Rust.
- Tidak mengubah command, cooldown, energi, atau i18n `.nanobanana`.
- Tidak mengubah `proxy-store.ts`, sumber proxy, atau jadwal refresh relay.

## Anti-goals

- Relay tidak boleh menjadi open proxy: URL hasil dari respons Gradio wajib divalidasi host-nya.
- Tidak boleh mengulang POST `infer` berkali-kali pada proxy berbeda untuk satu perintah
  (membakar kuota ZeroGPU dan memperlama jawaban WhatsApp).

## Constraints

- `~/rester/AGENTS.md`: tidak push/deploy repo `rester` tanpa persetujuan owner. Kode relay
  disiapkan lokal; relay produksi (`https://relay.oktzofc.cv`) diperbarui owner sebelum env bot
  diaktifkan.
- `oktz-rs/AGENTS.md`: setiap commit+push wajib diikuti GitHub Release dengan asset statis;
  identitas `OktzO <oktznih@outlook.com>`; `cargo fmt`, `cargo clippy --release --all-targets`,
  `cargo check`; hemat RAM/CPU; tanpa dependency berat; tanpa secret di log/commit.
- Relay berjalan dengan anggaran ~1 core / 1 GB RAM; body request dan konkurensi wajib dibatasi.
- `oktz-scraper` tidak boleh punya klien jaringan sendiri — semua lewat `&dyn HttpGet`
  (invariant `lib/oktz-scraper/Cargo.toml`).

## Approaches

1. **Endpoint komposit `/openmedia` di relay (dipilih).** Bot mengirim satu POST berisi
   gambar + prompt; relay menjalankan 3 langkah Gradio dengan satu proxy yang di-lease/di-report.
   Kelebihan: satu IP per generasi, `/fetch` tetap terkurung allowlist lama, retry terkendali.
   Kekurangan: logika Gradio ada di dua tempat (Rust untuk direct, TS di relay).
2. **Perluas `/fetch`** (allowlist `hf.space`, body 8MB, timeout 200s, `retry:false`).
   Kode relay lebih sedikit, tapi 3 request = 3 proxy dan `/fetch` jadi lebih terbuka.
3. **Bot lease `/proxy/next` lalu SOCKS5 langsung.** Ditolak: butuh proxy client + TLS insecure
   baru di `UreqHttp`, melemahkan SSRF guard, dan mengekspos bot ke free proxy tidak tepercaya.

## Desain yang disetujui

### Relay (`~/rester/relay`)

- Berkas baru `relay/openmedia.ts`, di-wire di `relay/handler.ts` sebagai `POST /openmedia`,
  otorisasiBearer `RELAY_SECRET` sama seperti rute lain.
- Request JSON: `{"image_base64": string, "prompt": string, "fresh"?: boolean}`.
  Batas gambar mentah 6 MB; batas body server (`server.ts` `MAX_BODY`, Bun
  `maxRequestBodySize`, adapter Node) dinaikkan ke 8 MB. Respons: byte gambar dengan
  `content-type` terdeteksi (jpeg/png/webp/gif dari magic bytes), atau 4xx/5xx berupa teks
  error. Tidak ada `set-cookie` atau header hop-by-hop yang diteruskan.
- Payload Gradio identik dengan `openmedia.rs::data_gambar` (array 19 elemen,
  `input_image_1.url = data:<mime>;base64,...`, prompt di indeks 3).
- Eksekusi: untuk tiap base di `BASES` (3 Space, urutan sama dengan Rust), lease satu proxy
  lewat `pool.next(fresh)` (default `fresh: true`), lalu:
  1. `POST {base}/gradio_api/call/infer` — timeout 30 s, baca `event_id`.
  2. `GET {base}/gradio_api/call/infer/{event_id}` — `accept: text/event-stream`,
     timeout 200 s, parse `event: complete` / `event: error` SSE.
  3. Unduh URL hasil dari `data[0].url` atau `data[0].path`; URL absolut wajib `https`,
     tanpa username/password, dan host `*.hf.space` (validasi terhadap SSRF).
  `fetchViaProxy` (`relay/tunnel.ts`) menerima override `timeoutMs` per panggilan;
  handshake proxy tetap 15 s, timeout default `/fetch` tetap 25 s.
- Pelaporan proxy: `pool.report(proxy, ok, false)` (`prefer: false` agar rotasi tetap
  menyebar saat `fresh: true`). Error transport / HTTP >= 400 → `false` dan lanjut ke base
  berikutnya (maksimal 3 proxy per perintah). Error kuota GPU / 429 → `false` (cooldown IP
  itu) lalu berhenti, menyamai `kuota_habis` di `openmedia.rs`.
- Konkurensi: `OPENMEDIA_SLOTS` (default 2) dengan in-flight dedupe tidak dipakai (tiap
  gambar/prompt unik); bila penuh kembalikan 429.
- Env relay baru: `OPENMEDIA_SLOTS`, `OPENMEDIA_MAX_IMAGE_MB` (default 6),
  `OPENMEDIA_TIMEOUT_MS` (default 200000). Dokumentasikan di `relay/README.md`.
- Test baru `tests/relay-openmedia.test.ts` dengan `fetchImpl` stub: alur penuh, auth,
  batas ukuran, validasi URL hasil, kuota berhenti lebih awal, slot penuh, laporan proxy.

### Bot (`oktz-rs`)

- `lib/oktz-core/config.rs`: struct `Relay { url: String, secret: String }` di `Runtime`,
  dibaca dari `OPENMEDIA_RELAY_URL` / `OPENMEDIA_RELAY_SECRET` (both-or-none; `https`
  wajib kecuali loopback untuk dev). `Runtime::default()` tetap kosong. Tambahkan kedua
  kunci ke `.env.example`.
- `lib/oktz-scraper/openmedia.rs`: fungsi baru `edit_via_relay(http: &dyn HttpGet,
  url: &str, secret: &str, gambar: &[u8], prompt: &str) -> Result<Vec<u8>, HttpError>`
  yang mengirim satu `HttpCall::post("{url}/openmedia")` dengan header
  `Authorization: Bearer <secret>`, JSON `image_base64` + `prompt`, timeout
  `OPENMEDIA_TIMEOUT_MS + 30_000`, lalu mengembalikan byte respons. Untuk URL loopback
  pakai `http.call_lokal`, untuk https publik pakai `http.call`. Secret tidak pernah
  dimasukkan ke pesan error atau log.
- `plugin/src/ai/nanobanana.rs`: urutan menjadi `live3d` → (bila `ctx.config().relay`
  terisi) `openmedia::edit_via_relay` → fallback `openmedia::edit` bila relay gagal;
  bila relay tidak dikonfigurasi, tetap `live3d` → `openmedia::edit`. Warning log
  hanya memuat pesan error, bukan secret.
- Test: stub `HttpGet` di `openmedia.rs` memeriksa URL, header Bearer, body base64,
  dan propagasi error; test `nanobanana.rs` untuk pemilihan relay vs direct.

### Rollout

1. Implementasi + test lokal di `~/rester/relay` dan `oktz-rs`; tidak push/deploy relay.
2. `cargo fmt`, `cargo clippy --release --all-targets`, `cargo check` di `oktz-rs`,
   lalu commit/push + tag Release sesuai `oktz-rs/AGENTS.md`.
3. Owner men-deploy relay terbaru ke `relay.oktzofc.cv`, lalu mengisi
   `OPENMEDIA_RELAY_URL` + `OPENMEDIA_RELAY_SECRET` (nilai `RELAY_SECRET` yang sama)
   di panel Pterodactyl. sebelum env aktif, bot otomatis memakai jalur direct.

## Keputusan builder

- MIME gambar relay mengikuti `mime_gambar` di `lib/oktz-scraper/unggah.rs`.
- Nama header otorisasi dan format error relay mengikuti konvensi `/fetch` yang ada.
- Penempatan test relay mengikuti pola `tests/relay.test.ts`.
