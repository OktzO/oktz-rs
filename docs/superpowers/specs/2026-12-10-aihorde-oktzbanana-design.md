# AI Horde untuk `.oktzbanana` + pindah fallback openmedia

Tanggal: 2026-12-10

## Intent
`.oktzbanana` butuh backend yang tahan lama. AI Horde (`aihorde.net`) punya
REST API resmi, gratis (kunci anonim `0000000000`), dan mendukung img2img.
Sementara itu fallback `openmedia` di `.oktzbanana` dipindahkan ke
`.nanobanana`, karena `openmedia` dan `live3d` sama-sama jalur Gradio/API
pihak ketiga dan `.oktzbanana` tidak perlu dua fallback.

## Goals
- `.oktzbanana`: AI Horde jadi backend utama; `clotheschange` tetap fallback.
- `.nanobanana`: `live3d` → `openmedia` fallback.
- Modul scraper `aihorde::img2img` yang teruji tanpa jaringan.

## Non-goals
- `.play` / pipeline WA / plugin lain tidak disentuh.
- Tidak menambah dependency baru.
- Tidak mendaftarkan akun atau menyimpan API key di repo; key opsional
  lewat env `OKTZ_HORDE_KEY`, model lewat `OKTZ_HORDE_MODEL`.

## Approaches
1. **Modul scraper `aihorde.rs` + polling** (dipilih): API Horde asinkron
   (submit → poll → ambil hasil), jadi logikanya butuh tempat yang bisa
   dites dengan stub HTTP berurutan. Plugin cukup memanggil satu fungsi.
2. Inline di plugin: menolak. Polling + timeout + cancel akan memenuhi file
   plugin dan tidak bisa dipakai ulang.
3. Webhook Horde: menolak. Butuh endpoint publik yang bot tidak punya.

## Design
- `lib/oktz-scraper/aihorde.rs`:
  - `pub fn img2img(http, gambar, prompt) -> Result<Vec<u8>, HttpError>`.
  - Gambar sumber diubah ke webp lewat `oktz_plugin_api::gambar`
    (`sharp` → `ke_webp`), lalu base64 standar.
  - `POST {API}/v2/generate/async` header `apikey`, `Client-Agent`,
    body `{prompt, params:{width,height,steps,denoising_strength,cfg_scale},
    source_image, source_processing:"img2img", nsfw:true, censor_nsfw:false,
    models}`. Ukuran diturunkan dari gambar sumber, kelipatan 64, maks 1024.
  - Poll `GET /v2/generate/check/{id}` tiap 3 dtk (maks 40×) → `faulted` =
    error; selesai → `GET /v2/generate/status/{id}` → `generations[0].img`
    base64 → decode. Habis waktu → `DELETE /v2/generate/status/{id}` lalu
    error.
  - Helper `img2img_dengan(..., tidur: &dyn Fn(u64), batas)` supaya test
    tidak benar-benar tidur.
  - Base64 encode/decode lokal (pola `gemini.rs`), tanpa crate baru.
- `plugin/src/ai/oktzbanana.rs`: `aihorde::img2img` dulu; gagal →
  `clotheschange::edit`. Import `openmedia` dihapus. Deskripsi/help
  disesuaikan (bukan Qwen lagi).
- `plugin/src/ai/nanobanana.rs`: `live3d` gagal → `openmedia::edit`.

## Yang diserahkan ke builder
Nilai `denoising_strength` (0.65), steps (30), cfg (6.5), sampler
(`k_euler_a`), interval poll, dan batas waktu (120 dtk) adalah default awal;
mudah disetel setelah uji nyata.
