# `.ytmp4` Direct YouTube Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `.ytmp4` resolves video directly from YouTube InnerTube with resolution flags, merges DASH streams efficiently, and falls back to healthy aggregators.

**Architecture:** New `oktz-scraper::ytplayer` maps an InnerTube `ANDROID_VR` player response to a chosen video/audio format. The plugin streams both URLs through ffmpeg `-c copy` into one temp file, sends that file, and only falls back to izuka/SaveTube when direct resolution or mux fails.

**Tech Stack:** Rust, existing `oktz-plugin-api` HTTP/ffmpeg/Reply APIs, serde_json.

**Spec:** `docs/superpowers/specs/2026-12-09-ytmp4-direct-youtube-design.md`

## Global Constraints

- No new dependencies.
- Only `.ytmp4` changes; do not modify `.ytmp3`, `.play`, `.play2`.
- Hard media cap: 100 MiB (`BATAS_UNDUHAN_MEDIA`); reject from `contentLength` before download.
- No full media bytes held by plugin code; mux streams remote URLs to disk.
- `-c copy` only, no transcode. `+faststart` only for mp4.
- Follow `AGENTS.md`: `cargo fmt`, `cargo clippy`, `cargo check`; no noisy comments; commit identity `OktzO <oktznih@outlook.com>`.
- After push, release binary workflow must succeed (AGENTS.md).

## Review Focus

- Only 360p muxed available when 720p requested → must not crash; use muxed and report actual height.
- `LOGIN_REQUIRED` / player `status != OK` → fall through to aggregator, never panic.
- `contentLength` missing → do not pre-reject; let mux attempt and time out safely.
- `ffmpeg` missing or mid-download 403 → fall through to aggregator instead of returning a stale path.
- Result >100 MiB → explicit rejection message, no download.

---

### Task 1: ffmpeg file-output timeout

**Files:**
- Modify: `lib/oktz-plugin-api/ffmpeg.rs`

**Interfaces:**
- Produces: `pub fn jalankan_ke_berkas_dengan_batas(argumen: &[&str], batas: std::time::Duration) -> Result<(), String>`
- Keeps: `pub fn jalankan_ke_berkas(argumen: &[&str]) -> Result<(), String>` delegating with 60 seconds.

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn jalankan_ke_berkas_dengan_batas_menghormati_batas_kustom() {
    let _kunci = ENV_KUNCI.lock().unwrap_or_else(|e| e.into_inner());
    let (dir, bin, path_asal) = siapkan_env();
    std::fs::write(&bin, "#!/bin/sh\nsleep 2\n").unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    unsafe { std::env::set_var("OTKZ_FFMPEG_PATH", &bin); }
    let mulai = std::time::Instant::now();
    let hasil = jalankan_ke_berkas_dengan_batas(&[], std::time::Duration::from_millis(100));
    assert!(hasil.is_err(), "{hasil:?}");
    assert!(mulai.elapsed() < std::time::Duration::from_secs(2));
    bersihkan_env(&dir, &path_asal);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p oktz-plugin-api jalankan_ke_berkas_dengan_batas -- --nocapture`
Expected: FAIL, function not defined.

- [ ] **Step 3: Implement timeout parameter**

Change `tunggu_terbatas(anak, masukan, ambil_stdout)` to take `batas: std::time::Duration` and compare against it. Existing callers pass `FFMPEG_TIMEOUT`. Add:

```rust
pub fn jalankan_ke_berkas_dengan_batas(
    argumen: &[&str],
    batas: std::time::Duration,
) -> Result<(), String>
```

`jalankan_ke_berkas` calls it with `FFMPEG_TIMEOUT`.

- [ ] **Step 4: Run tests**

Run: `cargo test -p oktz-plugin-api ffmpeg -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-plugin-api/ffmpeg.rs
git commit -m "feat(ffmpeg): batas waktu file output yang bisa diatur"
```

---

### Task 2: InnerTube player scraper

**Files:**
- Create: `lib/oktz-scraper/ytplayer.rs`
- Modify: `lib/oktz-scraper/lib.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct Format { pub itag: u32, pub url: String, pub mime: String,
                      pub codec: String, pub height: u32,
                      pub content_length: Option<u64> }
  pub struct Pilihan { pub muxed: Option<Format>, pub video: Format,
                       pub audio: Option<Format>, pub height: u32 }
  pub fn parse_player(data: &serde_json::Value, target: Option<u32>)
      -> Result<Pilihan, HttpError>;
  pub fn resolve(http: &dyn HttpGet, video_id: &str, target: Option<u32>)
      -> Result<Pilihan, HttpError>;
  ```
- `target: None` means highest available.

- [ ] **Step 1: Write failing selection tests**

Fixture JSON mimics the probe: `formats` itag 18 height 360, `adaptiveFormats` itags 136/137/140/251/248/271/313/401 with `url`, `mimeType`, `contentLength`, `height`.

```rust
#[test]
fn target_1080_memilih_avc1_dan_audio_m4a() {
    let p = parse_player(&fixture(), Some(1080)).unwrap();
    assert_eq!(p.video.itag, 137);
    assert_eq!(p.audio.unwrap().itag, 140);
    assert_eq!(p.height, 1080);
}

#[test]
fn target_2160_memilih_av1_mp4() {
    let p = parse_player(&fixture(), Some(2160)).unwrap();
    assert_eq!(p.video.itag, 401);
    assert!(p.video.mime.contains("mp4"));
}

#[test]
fn tanpa_target_memilih_tertinggi() {
    assert_eq!(parse_player(&fixture(), None).unwrap().height, 2160);
}

#[test]
fn hanya_muxed_tersedia_menjadi_muxed() {
    let p = parse_player(&muxed_only(), Some(720)).unwrap();
    assert_eq!(p.muxed.unwrap().itag, 18);
    assert!(p.audio.is_none());
}

#[test]
fn status_bukan_ok_menjadi_error() {
    let mut data = fixture();
    data["playabilityStatus"]["status"] = "LOGIN_REQUIRED".into();
    assert!(parse_player(&data, Some(720)).is_err());
}

#[test]
fn content_length_hilang_tetap_ok() {
    let mut data = fixture();
    data["streamingData"]["adaptiveFormats"][0]
        .as_object_mut()
        .unwrap()
        .remove("contentLength");
    let p = parse_player(&data, Some(1080)).unwrap();
    assert_eq!(p.video.content_length, None);
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p oktz-scraper ytplayer -- --nocapture`
Expected: FAIL, module missing.

- [ ] **Step 3: Implement request and selection**

`resolve` POSTs exactly the request recorded in the spec (endpoint, key, `ANDROID_VR` context, headers). `parse_player`:

- Reject `playabilityStatus.status != "OK"`.
- Collect adaptive entries with `url`, `height > 0`.
- Filter `height <= target` when target is `Some`.
- Rank: `avc1` first when height `<= 1080`; `av01` first above 1080; `vp9` last. Within rank pick highest height.
- Audio: `audio/mp4` itag 140 for mp4 video, `audio/webm` itag 251 for webm.
- If no adaptive video fits, fall back to a muxed `formats` entry with `url`, any height; set `muxed`.
- Reject when chosen video has no `url` and no usable muxed.

- [ ] **Step 4: Run tests**

Run: `cargo test -p oktz-scraper ytplayer -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-scraper/ytplayer.rs lib/oktz-scraper/lib.rs
git commit -m "feat(scraper): resolver player YouTube langsung"
```

---

### Task 3: aggregator fallback by uptime + target

**Files:**
- Modify: `plugin/src/download/ytmp4.rs`

**Interfaces:**
- Consumes: existing `url_nama`, `url_video_normal`, `url_media_izuka`, `normalize`, `host_youtube`, `kanonik`.
- Produces:
  ```rust
  fn unduh_izuka(ctx: &Ctx, kanonik: &str, target: Option<u32>) -> Result<String, ()>;
  fn media_valid(http: &dyn HttpGet, url: &str) -> bool;
  fn fallback(ctx: &Ctx, kanonik: &str, target: Option<u32>) -> Result<String, ()>;
  ```

- [ ] **Step 1: Write failing fallback tests**

- izuka fixture with 360p/720p/1080p unlocked; `target 720` → 720p URL.
- `target 2160` but only 1080p → 1080p URL (best effort).
- SaveTube shape `{url}` whose `media_valid` returns `text/html` → rejected; izuka used.
- `media_valid` stub returns `206` + `video/mp4` → accepted.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p oktz-plugin ytmp4 -- --nocapture`
Expected: FAIL.

- [ ] **Step 3: Implement fallback**

- `unduh_izuka` filters `result.data.medias[]` by `quality` parsed int `<= target`, picks highest; no match → highest available.
- `media_valid`: GET with header `range: bytes=0-15`; require status 200/206 and `content-type` starting `video/` or `audio/`.
- `fallback`: izuka first; then `get_youtube_direct_url(..., Some("360"))` and `media_valid` before returning.
- Direct `proses` calls `fallback` when resolve/mux fails. All failures → `Err(())` → existing `GAGAL` + ❌.

- [ ] **Step 4: Run tests**

Run: `cargo test -p oktz-plugin ytmp4 -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/download/ytmp4.rs
git commit -m "fix(ytmp4): fallback aggregator terurut dan terfilter resolusi"
```

---

### Task 4: `.ytmp4` flags and direct handler

**Files:**
- Modify: `plugin/src/download/ytmp4.rs`

**Interfaces:**
- Consumes: `oktz_scraper::ytplayer::{resolve, Pilihan}`.
- Produces:
  ```rust
  fn target_dari(text: &str) -> Result<(Option<u32>, String), ()>;
  type Muxer = fn(&str, &str, &str) -> Result<String, String>;
  fn proses(ctx: &Ctx, target: Option<u32>, url: &str, mux: Muxer)
      -> Result<Reply, String>;
  ```

- [ ] **Step 1: Write failing flag tests**

```rust
#[test]
fn flag_resolusi_memilih_target_yang_benar() {
    assert_eq!(target_dari("--hd https://youtu.be/x").unwrap().0, Some(1080));
    assert_eq!(target_dari("--high https://youtu.be/x").unwrap().0, Some(2160));
    assert_eq!(target_dari("--4k https://youtu.be/x").unwrap().0, Some(2160));
    assert_eq!(target_dari("--max https://youtu.be/x").unwrap().0, None);
    assert_eq!(target_dari("--8k https://youtu.be/x").unwrap().0, None);
    assert_eq!(target_dari("https://youtu.be/x").unwrap().0, Some(720));
    assert!(target_dari("--typo https://youtu.be/x").is_err());
}

#[test]
fn ukuran_di_atas_batas_ditolak_tanpa_mux() {
    // stub resolve memberi contentLength 200 MiB; fake mux harus tidak dipanggil.
    let r = proses(&ctx_stub(), Some(720), "https://youtu.be/x", |_, _, _| {
        panic!("mux tidak boleh dipanggil")
    });
    assert!(r.unwrap_err().contains("100 MiB"));
}

#[test]
fn mux_gagal_jatuh_ke_fallback() {
    let r = proses(&ctx_stub_dengan_izuka(), Some(720), "https://youtu.be/x", |_, _, _| {
        Err("HTTP 403".to_string())
    })
    .unwrap();
    assert!(matches!(r, Reply::Video { media: Some(_), .. }));
}
```

Plus a handler test with a stub HTTP and fake muxer:

```rust
fn fake_mux(video: &str, audio: &str, ext: &str) -> Result<String, String> {
    assert!(video.contains("googlevideo"));
    assert!(audio.contains("googlevideo"));
    Ok(format!("temp/ytmp4_1.{ext}"))
}
```

Assert `Reply::video` for 720p file ≤100 MiB.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p oktz-plugin ytmp4 -- --nocapture`
Expected: FAIL, `target_dari` missing.

- [ ] **Step 3: Implement flags and direct path**

- `target_dari` scans whitespace tokens; known flags set/clear target and are removed from text; any unknown `--` token returns `Err(())` so the handler shows the example card.
- Default target `Some(720)`.
- `proses`:
  1. `kanonik(url)`.
  2. `ytplayer::resolve`.
  3. If `pilihan.muxed` exists: return `Reply::video(Ms::url(...))` when `contentLength` ≤100 MiB.
  4. Else compute `size = video+audio`; reject >100 MiB with message.
  5. `mux(&video.url, &audio.url, ext)`; ext `mp4` when video mime has `mp4`, else `webm`.
  6. Return `Reply::video(Ms::path(path))` for default/`--hd`; `Reply::Document` only for `--high`/`--max` (target `None` or `>=2160`).
- Real `Muxer` builds args:
  ```
  -hide_banner -loglevel error -y -user_agent <UA>
  -i <video> -i <audio> -c copy [-movflags +faststart]
  temp/ytmp4_<now_ms>.<ext>
  ```
  Only mp4 gets `+faststart`. Uses `jalankan_ke_berkas_dengan_batas(..., 900s)`.
- Preflight `jalur_ffmpeg().is_none()` → skip direct and return `Err(())`.
- Before mux, delete `temp/ytmp4_*` older than one hour by parsing the numeric stamp in the name.

- [ ] **Step 4: Run tests**

Run: `cargo test -p oktz-plugin ytmp4 -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/download/ytmp4.rs
git commit -m "feat(ytmp4): unduhan langsung YouTube dengan flag resolusi"
```

---

### Task 5: metadata and final verification

**Files:**
- Modify: `plugin/src/download/ytmp4.rs` (plugin metadata only)
- Modify: `docs/superpowers/specs/2026-12-09-ytmp4-direct-youtube-design.md` only if implementation deviates.

- [ ] **Step 1: Update usage/example**

Set usage `.ytmp4 [--hd|--high|--max] <url>` and example `.ytmp4 --hd https://youtube.com/watch?v=xxx`; extend registration test.

- [ ] **Step 2: Run focused checks**

Run:
```
cargo fmt --check
cargo clippy -p oktz-plugin -p oktz-scraper -p oktz-plugin-api --all-targets -- -D warnings
cargo test -p oktz-scraper ytplayer
cargo test -p oktz-plugin ytmp4
```
Expected: all clean.

- [ ] **Step 3: Commit**

```bash
git add plugin/src/download/ytmp4.rs
git commit -m "docs(ytmp4): tampilkan flag resolusi di metadata"
```

- [ ] **Step 4: Push and release**

Push to main, wait for `ci.yml`, then push tag `v*` for `release.yml`. Verify assets `oktz-linux-x64-static` and `oktz-linux-x64` exist. Report tag and asset status.
