# Plugin `.leaks` Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Tambah plugin NSFW `.leaks` untuk cari kreator kemono/pawchive, lihat post per 15, dan pilih file per post.

**Architecture:** Satu file `plugin/src/nsfw/leaks.rs`. Daftar kreator di-cache disk (TSV ±8MB) lewat `ctx.berkas`; tiap command membaca cache, tidak menyimpan state. Menu memakai `Reply::interactive` `single_select`; tiap baris berisi command balik.

**Tech Stack:** Rust 2024, `oktz-plugin-api` (`Ctx`, `Reply`, `HttpCall`, `Berkas`), `serde_json`, `ureq` lewat `ctx.http`.

**Spec:** `docs/superpowers/specs/2026-12-11-leaks-plugin-design.md`

## Global Constraints

- Tanpa dependency baru; tanpa komentar kode yang tidak perlu.
- Tanpa `unwrap()`/`expect()` di jalur produksi.
- Tidak ada state/static yang menahan daftar kreator setelah handler selesai.
- Semua media dicek `nsfw::safety::url_media_diizinkan` (host `kemono.cr`, `pawchive.pw`, `pawchive.st`).
- Judul/konten post dicek `nsfw::safety::aman` sebelum dikirim.
- Identitas commit `OktzO <oktznih@outlook.com>`; `git config core.hooksPath .githooks` sekali.

## Review Focus

- Query dengan karakter non-ASCII/`%` tidak boleh panic atau memotong nama; hasil hanya dicocokkan lowercase.
- Cache korup/terpotong (baris tanpa 5 kolom) dilewati, bukan bikin panic.
- Offset post di halaman batas (halaman 4 = index 45) tetap benar walau API hanya menerima kelipatan 50.
- Media tanpa `temp_url`/`server` dilewati; URL di luar whitelist tidak pernah dikirim.
- Post dengan 0 file tetap mengirim menu teks + tombol next, bukan crash.

---

### Task 1: Cache kreator disk + fetch + merge

**Files:**
- Create: `plugin/src/nsfw/leaks.rs`
- Modify: `plugin/src/nsfw/mod.rs` (tambah `pub mod leaks;`)
- Test: `plugin/src/nsfw/leaks.rs` modul `tests`

**Interfaces:**
- Consumes: `oktz_plugin_api::{Ctx, HttpGet, HttpCall, Reply, plugin}`, `oktz_plugin_api::berkas::Berkas`, `super::safety`.
- Produces:
  - `const CACHE: &str = "database/cache/leaks.tsv";`
  - `#[derive(Clone, Copy, PartialEq, Eq)] enum Situs { Kemono, Paw }` dengan `dari_kode(&str)->Option<Self>`, `kode(self)->&'static str`, `api(self)->&'static str`, `host(self)->&'static str`.
  - `struct Kreator { situs: Situs, fav: i64, updated: i64, service: String, id: String, nama: String }`
  - `fn gabung(kemono: Vec<Kreator>, paw: Vec<Kreator>) -> Vec<Kreator>` — dedupe `(service,id)`, pilih `updated` terbesar, urut `fav` menurun.
  - `fn tsv(kreator: &[Kreator], epoch: u64) -> String` — baris pertama `at\t{epoch}`, sisanya `{kode}\t{fav}\t{service}\t{id}\t{nama}` dengan tab/newline di nama diganti spasi.
  - `fn basi(cache: &str, now: u64) -> bool` — true bila header hilang atau `now - at > 6*3600`.
  - `fn segarkan(http: &dyn HttpGet, berkas: &dyn Berkas) -> Result<(), String>` — fetch dua situs paralel (`std::thread::scope`), `gabung`, `tsv`, `berkas.tulis(CACHE, ..)`.

- [ ] **Step 1: Tulis test gagal**

```rust
#[test]
fn gabung_dedupe_pakai_updated_terbaru() {
    let k = Kreator { situs: Situs::Kemono, fav: 5, updated: 10, service: "patreon".into(), id: "1".into(), nama: "A".into() };
    let p = Kreator { situs: Situs::Paw, fav: 5, updated: 20, ..k.clone() };
    let hasil = gabung(vec![k], vec![p]);
    assert_eq!(hasil.len(), 1);
    assert_eq!(hasil[0].situs, Situs::Paw);
}

#[test]
fn tsv_bulat_dan_basi() {
    let data = tsv(&[Kreator { situs: Situs::Kemono, fav: 9, updated: 1, service: "patreon".into(), id: "42".into(), nama: "a\tb\nc".into() }], 100);
    assert!(data.starts_with("at\t100\n"));
    assert!(data.contains("k\t9\tpatreon\t42\ta b c\n"));
    assert!(!basi(&data, 100 + 6 * 3600));
    assert!(basi(&data, 101 + 6 * 3600));
    assert!(basi("rusak", 0));
}
```

- [ ] **Step 2: Jalankan test, pastikan gagal**

Run: `cargo test -p oktz-plugins nsfw::leaks --lib`
Expected: FAIL (fungsi belum ada).

- [ ] **Step 3: Implementasi tipe, `gabung`, `tsv`, `basi`, `segarkan`**

Fetch: `HttpCall::get(format!("{}/api/v1/creators", situs.api())).header("accept", "text/css").with_timeout(45_000)`, status harus 200, parse `serde_json::Deserializer::from_slice(res.body.bytes()).into_iter::<Value>()`, ambil `id`/`name`/`service`/`favorited`/`updated` (default 0), lewati elemen rusak. `segarkan` gagal bila salah satu situs gagal.

- [ ] **Step 4: Jalankan test, pastikan lulus**

Run: `cargo test -p oktz-plugins nsfw::leaks --lib`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/nsfw/leaks.rs plugin/src/nsfw/mod.rs
git commit -m "feat(leaks): disk cache kreator kemono/pawchive"
```

---

### Task 2: Parser command + pencarian kreator

**Files:**
- Modify: `plugin/src/nsfw/leaks.rs`

**Interfaces:**
- Consumes: Task 1 (`Situs`, `Kreator`, `CACHE`, `basi`, `segarkan`).
- Produces:
  - `enum Perintah { Cari { page: usize, query: String }, Post { situs: Situs, service: String, id: String, page: usize }, Detail { situs: Situs, service: String, pemilik: String, post: String, mpage: usize }, Berkas { situs: Situs, service: String, pemilik: String, post: String, idx: usize } }`
  - `fn parse_args(args: &[String]) -> Result<Perintah, String>` — `s <page> <query...>`, `c <kode> <service> <id> <page>`, `p <kode> <service> <pemilik> <post> <mpage>`, `m <kode> <service> <pemilik> <post> <idx>`; argumen lain = `Cari { page: 1, query: args.join(" ") }`.
  - `fn cari(cache: &str, query: &str, page: usize) -> (Vec<Kreator>, bool)` — lewati header/baris rusak, cocokkan `nama` atau `id` lowercase, ambil 10 mulai `page*10`, bool = masih ada hasil berikutnya.
  - `fn kartu_cari(prefix: &str, query: &str, page: usize, hasil: &[Kreator], ada_next: bool) -> Reply`
  - Handler `leaks` (plugin macro `category = "nsfw"`, cooldown 10, energi 3, premium true) + `help` untuk argumen kosong.

- [ ] **Step 1: Tulis test gagal**

```rust
#[test]
fn parse_semua_bentuk() {
    assert!(matches!(parse_args(&[]), Ok(Perintah::Cari { page: 1, .. })));
    assert!(matches!(parse_args(&["mika".into()]), Ok(Perintah::Cari { query, .. }) if query == "mika"));
    assert!(matches!(parse_args(&["s".into(), "2".into(), "mika".into(), "art".into()]), Ok(Perintah::Cari { page: 2, query }) if query == "mika art"));
    assert!(matches!(parse_args(&["c".into(), "p".into(), "patreon".into(), "7".into(), "3".into()]), Ok(Perintah::Post { page: 3, .. })));
    assert!(parse_args(&["c".into(), "x".into(), "patreon".into(), "7".into(), "1".into()]).is_err());
}

#[test]
fn cari_paginasi_dan_halaman_terakhir() {
    let mut cache = String::from("at\t9999999999\n");
    for i in 0..25 {
        cache.push_str(&format!("k\t{}\tpatreon\t{i}\tmika {i}\n", 100 - i));
    }
    cache.push_str("k\t0\tpatreon\tx\tlain\n");
    let (hal1, next1) = cari(&cache, "mika", 0);
    assert_eq!((hal1.len(), next1), (10, true));
    let (hal3, next3) = cari(&cache, "mika", 2);
    assert_eq!((hal3.len(), next3), (5, false));
    assert!(cari(&cache, "mika", 9).0.is_empty());
}
```

- [ ] **Step 2: Jalankan test, pastikan gagal**

Run: `cargo test -p oktz-plugins nsfw::leaks --lib`
Expected: FAIL.

- [ ] **Step 3: Implementasi parser, `cari`, `kartu_cari`, handler `.leaks`**

Handler: parse → `Cari` → baca cache via `ctx.berkas.baca_teks(CACHE)`; bila gagal atau `basi` → `segarkan`, lalu baca ulang (bila segarkan gagal dan cache lama masih ada, pakai cache lama). Baris hasil: `header` `[K] {nama}`, `title` `{service} • ⭐ {fav}`, `id` `{prefix}leaks c {kode} {service} {id} 0`. Baris Next: `{prefix}leaks s {page+1} {query}`. Reaction `🔍`; kosong → `❌`.

- [ ] **Step 4: Jalankan test, pastikan lulus**

Run: `cargo test -p oktz-plugins nsfw::leaks --lib`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/nsfw/leaks.rs
git commit -m "feat(leaks): cari kreator gabungan kemono/pawchive"
```

---

### Task 3: Daftar post 15/halaman

**Files:**
- Modify: `plugin/src/nsfw/leaks.rs`

**Interfaces:**
- Consumes: Task 1–2.
- Produces:
  - `fn posisi_post(page: usize) -> (usize, usize)` — `(offset_api, index_dalam_batch)` dari 15 per halaman dan batch 50.
  - `fn iris_post(batch: &[Value], page: usize) -> (Vec<Value>, bool)`
  - `fn ambil_post(http, situs, service, id, page) -> Result<Vec<Value>, String>` — fetch `{api}/api/v1/{service}/user/{id}/posts?o={offset}` sampai cukup atau batch kosong.
  - `fn kartu_post(prefix, situs, service, id, page, posts, ada_next) -> Reply`

- [ ] **Step 1: Tulis test gagal**

```rust
#[test]
fn posisi_15_per_50() {
    assert_eq!(posisi_post(0), (0, 0));
    assert_eq!(posisi_post(3), (0, 45));
    assert_eq!(posisi_post(4), (50, 10));
}

#[test]
fn iris_post_halaman_batas() {
    let batch: Vec<Value> = (0..50).map(|i| serde_json::json!({ "id": i.to_string() })).collect();
    let (hal1, next1) = iris_post(&batch, 0);
    assert_eq!((hal1.len(), next1), (15, true));
    let (hal4, next4) = iris_post(&batch, 3);
    assert_eq!((hal4.len(), next4), (5, false));
}
```

- [ ] **Step 2: Jalankan test, pastikan gagal**

Run: `cargo test -p oktz-plugins nsfw::leaks --lib`
Expected: FAIL.

- [ ] **Step 3: Implementasi posisi/iris/ambil/kartu + cabang `Post`**

Ambil batch maksimal 2 request (`offset`, lalu `offset+50` bila `index+15 > 50`). Baris: `header` `#{(page*15)+i+1} {title}`, `title` `{published} • {jumlah file} file`, `id` `{prefix}leaks p {kode} {service} {id} {post_id} 0`. Baris Next `{prefix}leaks c {kode} {service} {id} {page+1}`. Reaction `📦`.

- [ ] **Step 4: Jalankan test, pastikan lulus**

Run: `cargo test -p oktz-plugins nsfw::leaks --lib`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/nsfw/leaks.rs
git commit -m "feat(leaks): daftar post kreator 15 per halaman"
```

---

### Task 4: Menu file post + kirim file

**Files:**
- Modify: `plugin/src/nsfw/leaks.rs`

**Interfaces:**
- Consumes: Task 1–3.
- Produces:
  - `#[derive(Clone, Copy, PartialEq, Eq)] enum Jenis { Gambar, Video, Dokumen }`
  - `struct Media { nama: String, url: String, jenis: Jenis }`
  - `fn jenis_dari(nama: &str) -> Jenis`
  - `fn media_dari(detail: &Value, situs: Situs) -> Vec<Media>` — `file` + `attachments` + `videos`, dedupe `path`, URL `temp_url` > `url` > `{server|default}/data{path}`, hanya host whitelist.
  - `fn strip_html(raw: &str) -> String`
  - `fn ambil_detail(http, situs, service, pemilik, post) -> Result<Value, String>` — kemono bungkus `{post,attachments,previews,videos}` di-flatten; pawchive flat.

- [ ] **Step 1: Tulis test gagal**

```rust
#[test]
fn media_pakai_temp_url_dan_whitelist() {
    let detail = serde_json::json!({
        "file": { "name": "a.jpg", "path": "/x/a.jpg", "temp_url": "https://t2.pawchive.pw/f/a.jpg?e=1" },
        "attachments": [
            { "name": "b.mp4", "path": "/x/b.mp4", "server": "https://n4.pawchive.pw" },
            { "name": "evil.jpg", "path": "/x/e.jpg", "temp_url": "https://evil.example/e.jpg" }
        ]
    });
    let m = media_dari(&detail, Situs::Paw);
    assert_eq!(m.len(), 2);
    assert_eq!(m[0].jenis, Jenis::Gambar);
    assert_eq!(m[1].jenis, Jenis::Video);
    assert_eq!(m[1].url, "https://n4.pawchive.pw/data/x/b.mp4");
}

#[test]
fn strip_html_sederhana() {
    assert_eq!(strip_html("<p>Halo <strong>dunia</strong></p>\n\nx"), "Halo dunia x");
}
```

- [ ] **Step 2: Jalankan test, pastikan gagal**

Run: `cargo test -p oktz-plugins nsfw::leaks --lib`
Expected: FAIL.

- [ ] **Step 3: Implementasi media/detail + cabang `Detail` dan `Berkas`**

`Detail`: body = judul + tanggal + `strip_html(content)` dipotong 800 char; tolak bila `!aman(judul+content)`. Baris file 8/halaman: `header` `#{(mpage*8)+i+1} {nama}`, `title` `{jenis}`, `id` `{prefix}leaks m {kode} {service} {pemilik} {post} {idx}`. Baris "➡️ Media lain" bila ada halaman berikut (`p ... {mpage+1}`); baris "➡️ Next post" bila `detail.post.next` ada (`p {kode} {service} {pemilik} {next} 0`). Maks 10 baris.

`Berkas`: ambil detail, `media_dari`, ambil `idx`; `Gambar` → `Reply::image`, `Video` → `Reply::video`, `Dokumen` → `Reply::document` + `.with_caption(nama)`.

- [ ] **Step 4: Jalankan test, pastikan lulus**

Run: `cargo test -p oktz-plugins nsfw::leaks --lib`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/nsfw/leaks.rs
git commit -m "feat(leaks): menu file post dan kirim media"
```

---

### Task 5: Registrasi, gate, rilis

**Files:**
- Modify: `plugin/src/nsfw/mod.rs` (bila belum), `plugin/src/nsfw/leaks.rs`

- [ ] **Step 1: Cek metadata plugin**

Test `registers_with_the_js_plugin_config`: `name == "leaks"`, `alias == []`, `category == "nsfw"`, `cooldown == 10`, `energi == 3`, `is_premium`.

- [ ] **Step 2: Jalankan gate**

Run: `cargo fmt --all -- --check && cargo clippy -p oktz-plugins --all-targets && cargo test -p oktz-plugins nsfw::leaks --lib`
Expected: bersih, semua PASS.

- [ ] **Step 3: Commit, push, rilis**

```bash
git add -A
git commit -m "feat(leaks): plugin arsip kreator kemono/pawchive"
git push
git tag v<versi-baru>
git push origin v<versi-baru>
```

Verifikasi workflow CI + `release` sukses dan asset `oktz-linux-x64-static` baru ada.
