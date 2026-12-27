# Analisis Menu Tidak Kelihatan/Tidak Tappable di iOS — REVISI

> Revisi setelah cross-check kode repo (subagent) + riset web (subagent).
> Klaim awal draf pertama SEBAGIAN BESAR SALAH; koreksi dicatat di bawah.

## Kesimpulan Utama

Penyebab paling mungkin menu tidak tampil di iOS: **tombol `single_select`
(native flow) memang tidak dirender WhatsApp iOS** di ekosistem bot
unofficial (Baileys-style). Varian menu default bot (varian 3) memakai
`InteractiveButton::select` = `single_select`. Gejala cocok 1:1:
iOS tidak render, Android/Web normal.

## Bukti

- neonize #191 (pustaka Rust/Go berbasis wacore — sama seperti repo ini):
  `quick_reply` OK di iOS, `single_select` tidak render, Android normal.
  https://github.com/krypton-byte/neonize/issues/191
- baileys-buttons (npm): "the interactive `single_select` (native_flow) list
  does not render on iOS"; juga: top-level `interactiveMessage` tanpa wrapper
  `viewOnceMessage` + `messageContextInfo` render tombol abu-abu/disabled;
  tanpa node `biz → interactive(native_flow v=1) → native_flow(v=9, name=mixed)`
  client "silently drops" pesan.
  https://npm.io/package/baileys-buttons
- itsliaaa/baileys #25: `interactiveMessage` + gambar/list → gagal render di
  iOS saja; teks-only OK. iOS paling peka kombinasi media + native flow.
  https://github.com/itsliaaa/baileys/issues/25
- Evolution API release note: perbaikan persis area ini — inject node
  `biz <native_flow v=9 name=mixed/>` via `additionalNodes`.
  https://github.com/evolution-foundation/evolution-api/releases

## Status Kode Repo (revisi reviewer)

Kebutuhan wire utama untuk native flow sudah ada, tetapi klaim lama soal
`<biz>` perlu dikoreksi:

- Wrapper `viewOnceMessage` + `messageContextInfo` tetap ada (`cards.rs ~106-119`).
- JSON `nativeFlowMessage.messageParamsJson` ada (`cards.rs ~86-97`), tetapi
  kartu native-flow **tidak** memanggil `biz_node()`; `whatsapp-rust` yang
  menyisipkan node `<biz>` untuk native flow sesuai kode saat ini. `biz_node()`
  di `cards.rs` adalah helper tombol komunitas (sekitar `:226`).
- `reply.rs` saat ini hanya menambahkan `biz_list_node` untuk
  `kartu.list_message` (sekitar `:609-625`), bukan otomatis untuk semua
  `Reply::Interactive`.

Artinya diagnosis utama tetap: masalahnya pada JENIS TOMBOL yang iOS pilih
tidak render (`single_select`), bukan wrapper/node yang hilang.

Varian default = 3 (`plugin/src/main/menu.rs:24`), dan `varian_3` memakai
`InteractiveButton::select` (single_select) + tombol quick_reply + header
gambar — kombinasi yang persis dilaporkan gagal di iOS (itsliaaa #25).
Nomor baris di dokumen ini bisa bergeser; verifikasi ulang sebelum mengubah kode.

## Klaim Awal yang DIBUANG (salah)

1. "Placeholder `example.com` di `tap_target_configuration` menyebabkan iOS
   tidak render tombol" — TIDAK VALID. Contoh resmi Baileys justru memakai
   nilai dummy yang sama (`canonical_url: https://example.com/shop`,
   `domain: shop.example.com`) dan tetap jalan. Lokasi placeholder memang ada
   (`menu.rs:454,479`, `menucat.rs:564`, `allmenu.rs:610`) dan dikirim ke wire
   sebagai `nativeFlowMessage.messageParamsJson` (`lib/oktz-wa/cards.rs:86-97`),
   tapi nilainya bukan penyebab.
2. "Batas 24 jam Cloud API" — TIDAK berlaku untuk bot unofficial multi-device;
   itu kontrak business account Cloud API Meta.
3. Bug Reddit quick reply (Maret 2025) — fitur bawaan aplikasi WA Business
   (template jawaban `/`), tidak berhubungan dengan tombol bot.

## Cara Konfirmasi (diagnosis)

1. Isolasi jenis tombol: kirim menu sama tapi hanya `quick_reply` (tanpa
   `single_select`) ke iOS. Muncul → penyebab terkonfirmasi.
2. Uji tanpa media header (teks saja). Muncul → kombinasi media + native flow.
3. Cek WhatsApp Web: pesan tampil "unsupported message" vs hilang total.
   Hilang total = masalah node/wrapper (tapi repo ini sudah keduanya).

## Opsi Perbaikan

1. Ganti `single_select` → `quick_reply` untuk tampilan menu (iOS render
   quick_reply). Batas: maks 3 tombol quick_reply per pesan.
2. Fallback: deteksi perangkat/platform sulit dari proto; pendekatan pragmatis
   = sediakan `.menu` varian teks (sudah ada: `build_menu_text`) sebagai
   varian yang bisa owner pilih via `.setmenu` untuk audiens iOS.
3. Jalur `listMessage` sudah tersedia di repo: `Reply::dengan_list`,
   `kartu_to_list_message`, dan `biz_list_node` (`registry.rs`/`cards.rs`/
   `reply.rs`), tetapi `varian_3` belum memanggilnya. Ini bisa dicoba untuk
   iOS/WhatsApp Business sebelum menyimpulkan batasan permanen.
4. Catat sebagai batasan WhatsApp iOS jika semua varian tombol tetap gagal —
   bukan sekadar mengubah placeholder.

## Jika Tetap Mau Ganti Placeholder

Tidak wajib, tapi kalau diganti (hygiene): 3 file sumber
(`menu.rs`, `menucat.rs`, `allmenu.rs`) + assert test terkait.
Nomor baris di dokumen ini bisa bergeser; verifikasi ulang sebelum mengubah kode.
