> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# Obscura lifecycle untuk download Nekopoi

**Status:** implemented
**Scope:** `plugin/src/nsfw/nekopoi.rs`, `lib/oktz-scraper/obscura.rs`

## Tujuan

Obscura hanya dipakai untuk melewati Cloudflare gate DoodStream. Browser tidak
boleh hidup saat bot boot, tab tidak boleh tertinggal, dan RAM proses harus
dibatasi 512 MB. Download video tetap memakai chunk range Rust yang sudah ada;
Obscura hanya menyelesaikan halaman + `pass_md5`.

## Lifecycle

```
boot
  └─ tidak ada proses Obscura

request .nekopoi dl (Dood)
  └─ HTTP Rust gagal 403 / CF challenge
      └─ Manager start `obscura mcp --http --port <ephemeral> --stealth` (lazy, 1x)
          └─ tab baru untuk task ini
              ├─ navigate halaman Dood (`domcontentloaded`)
              ├─ eval: validate Turnstile + fetch pass_md5
              └─ browser_clear_cookies + browser_close (selalu)
          └─ download CDN lewat Rust (setelah tab ditutup)
          └─ proses tetap hidup untuk cache maksimal 10 menit

10 menit tanpa request / RSS > 512 MB
  └─ SIGKILL process group, state child = None
  └─ request berikutnya start proses baru
```

### Aturan tab

- Satu task = satu tab.
- Cleanup dijalankan di `dengan_tab` walaupun task error atau panic:
  `browser_clear_cookies` lalu `browser_close`.
- `browser_close` menutup semua tab dan membuang state halaman.
- Tidak memakai `--storage-dir`; tidak ada cookie/cache persisten ke disk.

### Batas proses

| Setting | Default | Env |
| --- | --- | --- |
| Idle sebelum proses dimatikan | 600 detik | `OTKZ_OBSCURA_IDLE_SECS` |
| Batas RSS | 512 MB | `OTKZ_OBSCURA_RAM_MB` |
| Interval reaper | 5 detik | hardcoded |
| Path binary | `bin/obscura` | `OTKZ_OBSCURA_PATH` / `OBSCURA_PATH` |

Reaper membaca `VmRSS` dari `/proc/<pid>/status`. Jika melewati batas, seluruh
process group dibunuh (`kill(-pid, SIGKILL)`) dan state dikosongkan; request
berikutnya otomatis start ulang. Child di-spawn dari owner thread khusus yang
hidup selama bot, jadi `PR_SET_PDEATHSIG=SIGKILL` terikat ke thread yang benar
dan tidak membunuh Obscura saat thread blocking Tokio selesai. Kalau cleanup
tab/cookie gagal, proses langsung dibunuh agar tab tidak tertinggal.

### Serialisasi

Semua task Obscura dilindungi satu mutex operasi. Ini mencegah dua tab/download
bersamaan menghabiskan RAM dan membuat cleanup saling menutup tab. Kalau traffic
naik, naikkan ke pool kecil; jangan menghapus mutex tanpa mengganti model
lifecycle.

## Alur kode

1. `unduh_dood` mencoba HTTP Rust lebih dulu.
2. Jika error menunjukkan gate CF, `unduh_dood_obscura` dipanggil.
3. `dengan_tab` memastikan proses hidup, membuat tab, lalu menjalankan closure.
4. Closure:
   - `browser_navigate` (error deadline MCP tidak langsung fatal),
   - `browser_evaluate` mengambil `document.documentElement.outerHTML`,
   - jika belum ada `pass_md5`, solver Turnstile dipanggil,
   - `browser_evaluate` menjalankan validate + reload + fetch `pass_md5` di
     konteks halaman (cookie/Referer CF ikut),
   - hasil di-parse oleh `baca_hasil_obscura`,
5. Cleanup tab/cookie, update `last_used`, lalu `unduh_cdn` (range 16 MB) di
   luar `dengan_tab` supaya browser tidak ditahan selama unduhan besar.
6. Reaper menangani idle/RAM.

## Konfigurasi

```env
# opsional; default bin/obscura
OTKZ_OBSCURA_PATH=/path/ke/obscura
OTKZ_OBSCURA_IDLE_SECS=600
OTKZ_OBSCURA_RAM_MB=512
```

Binary yang dipakai: `obscura-x86_64-linux-no-render-stealth.tar.gz` dari
release Obscura. Build no-render cukup karena hanya butuh DOM/JS/fetch, bukan
screenshot.

### Solver Turnstile

`api.nexray.eu.cc` sudah tidak diandalkan (pembuat tidak melanjutkan). Default
sekarang solver lokal bergaya EzSolver:

```env
OTKZ_TURNSTILE_SOLVER_URL=http://127.0.0.1:8191/solve
OTKZ_TURNSTILE_SOLVER_MODE=ezsolver
```

Payload EzSolver: `POST /solve {"sitekey","siteurl","timeout"}` → `{"token"}`.
Untuk provider lama yang masih hidup, set URL `/tools/bypass/cf` dan mode
`nexray`; body kembali ke `{"url","siteKey","mode"}`. Solver API berbayar lain
bisa diarahkan lewat env yang sama selama bentuk request/response cocok.

### Testing

Unit test (selalu jalan):

```bash
cargo test -p oktz-plugins --offline nsfw
```

Test lifecycle nyata (butuh `bin/obscura` + jaringan, sengaja `#[ignore]`):

```bash
OTKZ_OBSCURA_PATH=$PWD/bin/obscura \
  cargo test -p oktz-plugins --offline live_satu_task_menutup_tab -- --ignored --test-threads=1

OTKZ_OBSCURA_PATH=$PWD/bin/obscura \
  cargo test -p oktz-plugins --offline live_tab_ditutup_setelah_task -- --ignored --test-threads=1

OTKZ_OBSCURA_PATH=$PWD/bin/obscura \
  cargo test -p oktz-plugins --offline live_proses_tetap_hidup_setelah_thread_blocking_selesai -- --ignored --test-threads=1

OTKZ_OBSCURA_PATH=$PWD/bin/obscura \
  cargo test -p oktz-plugins --offline live_loop_tidak_menumpuk_tab -- --ignored --test-threads=1

OTKZ_OBSCURA_PATH=$PWD/bin/obscura OTKZ_OBSCURA_IDLE_SECS=2 \
  cargo test -p oktz-plugins --offline live_idle_mematikan_proses -- --ignored --test-threads=1

OTKZ_OBSCURA_PATH=$PWD/bin/obscura \
  cargo test -p oktz-plugins --offline live_ram_limit_mematikan_dan_restart -- --ignored --test-threads=1

OTKZ_OBSCURA_PATH=$PWD/bin/obscura \
  cargo test -p oktz-plugins --offline live_dood_403_fallback_ke_obscura -- --ignored --test-threads=1

OTKZ_OBSCURA_PATH=$PWD/bin/obscura \
  cargo test -p oktz-plugins --offline live_dood_obscura_sampai_solver -- --ignored --test-threads=1
```

Yang diverifikasi test:

- `manajer_baru_tidak_langsung_spawn` memastikan constructor tidak spawn,
- proses start hanya saat task pertama,
- tab ditutup setelah task (`browser_tab_list` = `No tabs open.`),
- lima task berurutan tidak menumpuk tab,
- proses tetap hidup setelah thread blocking task selesai (PDEATHSIG owner thread),
- idle 2 detik mematikan proses,
- batas RAM 1 MB membunuh proses dan task berikutnya berhasil start ulang,
- HTTP 403 pada halaman Dood memicu fallback Obscura dan berhenti di solver
  dengan error yang bisa dibaca (bukan panic).

## Batasan yang diketahui

- Obscura tetap tidak menyelesaikan Turnstile interaktif. Token tetap dari
  solver eksternal; kalau solver mati, download berhenti dengan error jelas.
- RSS hanya dipantau di Linux (`/proc`).
- Proses serial; satu download Dood berat menahan download Dood lain.
- Navigasi MCP punya deadline internal 30 detik. Timeout navigasi tidak langsung
  fatal karena isi halaman masih dicoba lewat `browser_evaluate`; ini sengaja
  untuk halaman CF yang lambat.