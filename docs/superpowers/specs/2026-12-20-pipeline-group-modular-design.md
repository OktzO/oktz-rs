> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# Modularisasi pipeline dan proteksi grup — design

## Intent

Memecah `lib/oktz-wa/pipeline.rs` (15.260 baris) dan `lib/oktz-router/group.rs`
(7.675 baris) menjadi modul berdasarkan tanggung jawab: replay/dedup, rate limit,
pengiriman pesan, media, render, store, roster, event, lifecycle, dan gate
proteksi. Tujuannya mengurangi risiko satu perubahan menyentuh area lain,
memudahkan review, dan memberi batas yang jelas untuk perbaikan memory lifecycle.
Perilaku runtime dan API publik tidak berubah.

## Goals

- Pipeline terpecah menjadi submodul fokus di `lib/oktz-wa/pipeline/`; `pipeline.rs`
  menjadi facade dan tempat struct `Pipeline` agar test internal tetap bisa
  mengakses field-nya.
- `group.rs` menjadi facade; tipe, runner, gate per kategori, scanner, detektor,
  MiniRegex, dan custom rule hidup di `lib/oktz-router/group/`.
- Rate limit terpisah dari alur proses: limiter router tetap di `oktz-router`,
  throttle kirim pipeline menjadi tipe `SendThrottle` di `pipeline/rate_limit.rs`.
- Lifecycle lebih aman: task per-pesan tidak boleh tertinggal saat pipeline
  dihentikan/reconnect; cache per-koneksi dibersihkan dan di-shrink saat shutdown.
- Dokumentasi arsitektur diperbarui mengikuti struktur modul baru.

## Non-goals

- Tidak mengubah urutan gate, teks balasan, format wire, skema store, atau
  perilaku protokol WhatsApp.
- Tidak menambah dependency baru.
- Tidak melakukan refactor plugin (`plugin/src`).
- Tidak mengubah algoritma deteksi/proteksi selain pemindahan modul dan perbaikan
  lifecycle yang tercantum.

## Constraints

- Rust edition 2024, target panel Linux x86_64, hemat RAM/CPU.
- API publik `oktz_wa::pipeline::*`, `oktz_router::group::*`, dan re-export
  `lib/oktz-wa/lib.rs` harus tetap kompatibel.
- `GroupGuard::default_gate_chain` urutan gate adalah kontrak; test
  `default_chain_order_is_stable` wajib tetap lulus.
- Ikuti aturan `AGENTS.md`: tanpa komentar jelas, tanpa dependency baru, format
  dan clippy sebelum commit, test perilaku di CI.

## Approaches

1. **Facade + submodul, perilaku identik (dipilih).** File lama menjadi facade;
   kode dipindah utuh per kategori, item internal diberi visibilitas secukupnya
   (`pub(super)`/`pub(crate)`), test dipindah ke modul test terpisah. Diff besar
   tapi mekanis dan mudah dibuktikan lewat test yang sudah ada.
2. **Rewrite pipeline menjadi service terpisah.** Terlalu berisiko; mengubah
   urutan, state, dan API publik.
3. **Split hanya test.** Tidak menyelesaikan file kode gemuk dan lifecycle.

## Memory/lifecycle decisions

- Task pesan di `Pipeline::run` dibungkus abort-on-drop sehingga shutdown atau
  reconnect tidak meninggalkan task yatim yang memegang `Arc<Pipeline>`.
- `Pipeline::shutdown` membersihkan `sender.chat_timers`, session plugin,
  dedup, throttle kirim, wrapped handlers, roster/media/lid cache, spam limiter,
  auto-work state, `antispr_retracted`, `GateState`, pending EXP/energi, dan
  `BanState` seen-cache; map yang besar di-shrink.
- Tambah method `clear` terenkapsulasi pada `Dedup`, `SendThrottle`, dan
  `RateLimiter` agar pembersihan tidak membuka field internal.
- Batas cache yang sudah ada dipertahankan (roster 128, recent media 512,
  dedup prune, limiter 16k, custom regex cache 200).

## Verification

- `cargo check --workspace --all-targets`
- `cargo fmt --check`
- `cargo test -p oktz-router --lib group::tests`
- `cargo test -p oktz-router --lib gates::tests`
- `cargo test -p oktz-wa --lib pipeline::tests`
- `cargo test --workspace --no-run` dan `cargo test -p oktz-wa --test live_route --test menu_card`
- `cargo clippy --release --all-targets`
- Review independen oleh subagent: docs vs struktur, test coverage, potensi bug,
  performa hot path, dan lifecycle/RAM.
