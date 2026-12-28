# Lyric Video Rust Rewrite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rewrite `.lyricanime`, `.lyricam`, and `.lyricmp` into one Rust engine with native 2D/3D rendering, single-pass ffmpeg encoding, and zero persistent task memory/cache.

**Architecture:** New crate `lib/oktz-lyric` owns all heavy work in a fresh child process (`oktz __lyric-job <request.json>`), so kernel releases 100% of task memory on exit. Three thin plugin handlers in `plugin/src/maker/` only parse input, manage quota/lock/session, spawn the child, and return `Reply::Video`. Custom mode uses a probe child to count images, collects captionless image replies through `answer_handler` + a narrow pipeline hook, then runs render child.

**Tech Stack:** Rust 2024, `tiny-skia`, `ab_glyph`, `image`, `fast_image_resize`, `unicode-normalization`, `unicode-segmentation`, `ib-romaji`, `ureq`, `serde_json`; existing external `ffmpeg`, `yt-dlp`, `gallery-dl`, `python3` + `stable-ts`.

**Spec:** `docs/superpowers/specs/2026-12-28-lyric-rust-rewrite-design.md`

## Global Constraints

- Panel target: Linux x86_64 static `oktz` binary, 4 vCPU / 8192 MiB; no new binary/release asset.
- No cache/state across jobs in bot parent: no global glyph/texture/font/image/plan/romanizer cache, no persistent HTTP agent, no worker daemon.
- All heavy allocations live in child process; parent only tiny JSON + `Reply::Video(MediaSource::path(...))`.
- Child killed with entire process group on timeout; Linux child sets `PR_SET_PDEATHSIG=SIGKILL`; temp dir cleaned.
- One heavy child at a time; custom image waiting does not hold render lock.
- Chinese romanization removed (Hanzi as-is); Japanese native via `ib-romaji`; accented Latin folded; other scripts as-is.
- GitHub upload and caption suffix removed; no token/network storage feature.
- Quota: per-command keys `lyricQuota`, `lyricAmQuota`, `lyricMpQuota`; owner infinite, admin 3, user 2; WIB day; take on render start, refund on failure.
- No progress edit messages; final reply only. No user cancel for active render.
- Commit local per task; do not push/tag release until final task.
- After Rust changes: `cargo fmt`, `cargo clippy --release --all-targets`, `cargo check --workspace`.
- Targeted test command: `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p <crate> <filter>`.

## Review Focus

- Captionless media without active lyric custom session must stay `NoBody`; no answer handler runs.
- Timeout/parent-death must leave no ffmpeg/yt-dlp/python/child process or temp files.
- Repeated failed/successful jobs must not grow parent RSS or leave static caches.
- Malformed range, missing LRC, end beyond audio, undecodable image, missing font, empty lyrics must fail cleanly without panic/partial output.
- Concurrent commands and quota refund on failure must not double-spend or exceed limit.

---

### Task 1: Crate skeleton, job protocol, hidden child lifecycle

**Files:**
- Create: `lib/oktz-lyric/Cargo.toml`
- Create: `lib/oktz-lyric/lib.rs`
- Create: `lib/oktz-lyric/job.rs`
- Create: `lib/oktz-lyric/process.rs`
- Modify: `Cargo.toml` add `oktz-lyric = { path = "lib/oktz-lyric" }`
- Modify: `src/main.rs` early hidden subcommand branch before async runtime setup

**Interfaces:**
- Produces in `job.rs`:
  - `pub enum Template { Anime, Am, Mp }` (`serde` snake_case)
  - `pub enum JobMode { Probe, Render }`
  - `pub struct JobSpec { pub template: Template, pub song: String, pub theme: String, pub start: f64, pub end: f64, pub width: u32, pub height: u32, pub fps: u32, pub offset: f64, pub seed: u32, pub custom: bool, pub work_dir: PathBuf }`
  - `pub struct JobRequest { pub mode: JobMode, pub spec: JobSpec, pub images: Vec<PathBuf> }`
  - `pub struct JobResult { pub output: Option<PathBuf>, pub title: String, pub theme: String, pub source: String, pub sync_ok: Option<f32>, pub duration: f64, pub need_images: Option<usize>, pub probe_path: Option<PathBuf> }`
  - `pub struct ProbeData { pub song_title: String, pub lyric_title: Option<String>, pub artist: Option<String>, pub alignment: Alignment, pub words: Vec<Word>, pub captions: Vec<CaptionLine>, pub sync_ok: Option<f32>, pub need_images: usize, pub duration: f64, pub beats: Vec<f64> }` (imports types defined Tasks 3–4)
  - `pub fn run_job_file(path: &Path) -> Result<(), String>`
- Produces in `process.rs`:
  - `pub fn spawn_job(exe: &Path, request: &JobRequest, timeout: Duration) -> Result<JobResult, String>`
  - Writes `request.json`, spawns `exe __lyric-job <request.json>` in new process group, sets `PR_SET_PDEATHSIG=SIGKILL`, waits with timeout, kills `-pgid` on timeout, reads `result.json`.
- `lib.rs` exports `job::*`, `process::spawn_job`.
- `main.rs`: `if args.get(1).map(String::as_str) == Some("__lyric-job") { ... }` executes before `bangun_runtime`; exit code 1 on error.

- [ ] Add `Cargo.toml` deps: workspace `serde`, `serde_json`, `tracing`; `ureq`, `url`, `image`, `tiny-skia`, `ab_glyph`, `libc = "0.2"`, new `unicode-normalization`, `unicode-segmentation`, `fast_image_resize = { version = "6", default-features = false }`, `ib-romaji = "0.2"`.
- [ ] Test `run_job_file` invalid/incomplete request returns `Err` with message and does not panic (`job::tests::invalid_request_fails_cleanly`).
- [ ] Test `spawn_job_timeout_kills_process_group_and_cleans_dir`: fake executable shell starts background `sleep 30`, writes child pid to file, wait timeout 100ms via `spawn_job`; assert `Err` contains timeout, both pids dead (`kill(pid,0)` ESRCH), `work_dir` removed/stale sweeper will remove; implement cleanup.
- [ ] Test `parent_death_kills_child`: a helper test process spawns `spawn_job` with fake long-running executable then exits abruptly; verify recorded child pid is dead after parent exits (`PR_SET_PDEATHSIG`).
- [ ] Run: `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-lyric job::`; Expected PASS.
- [ ] Commit: `git add lib/oktz-lyric Cargo.toml src/main.rs && git commit -m "feat(lyric): add rust lyric engine crate and child job lifecycle"`.

---

### Task 2: Input parser, time range, LRC parser

**Files:**
- Create: `lib/oktz-lyric/input.rs`
- Test in same file `#[cfg(test)]`

**Interfaces:**
- `pub struct ParsedInput { pub song: String, pub theme: String, pub start: f64, pub end: f64 }`
- `pub struct LrcLine { pub time: f64, pub text: String }`
- `pub fn parse_input(text: &str) -> Result<Option<ParsedInput>, String>`
- `pub fn parse_time(s: &str) -> f64`
- `pub fn parse_lrc(text: &str) -> Vec<LrcLine>`
- Constants: `MAX_PART: f64 = 60.0`.

- [ ] Tests: `parse_input("song | theme | 00:40-01:20") == Some(start 40, end 80)`; missing theme returns `Ok(None)`; `end <= start` err `"Format waktu salah"`; `end-start > 60` err `"Maksimal 60 detik"`; `parse_time("1:02.5") == 62.5`, invalid `f64::NAN`; `parse_lrc` handles multiple timestamps `[00:01.00][00:02.50]text`, strips `[...]` and `<...>`, ignores empty lyric, sorts by time.
- [ ] Write failing tests first, run filter `input::`; implement minimal.
- [ ] Run tests PASS.
- [ ] Commit `feat(lyric): port input and LRC parsing`.

---

### Task 3: Song, audio, alignment, beat analysis wrappers

**Files:**
- Create: `lib/oktz-lyric/song.rs`
- Create: `lib/oktz-lyric/align.rs`
- Create: `lib/oktz-lyric/audio.rs`
- Runtime helpers in `lib/oktz-lyric/exec.rs` (process timeout runner, max stderr tail)

**Interfaces:**
- `pub struct Lyrics { pub title: String, pub artist: String, pub duration: Option<f64>, pub lines: Vec<LrcLine> }`
- `pub struct ResolvedSong { pub url: String, pub title: String, pub lyr: Option<Lyrics> }`
- `pub struct AlignedLine { pub text: String, pub chars: Vec<[f64; 2]> }`
- `pub struct Alignment { pub lang: Option<String>, pub lines: Vec<AlignedLine> }`
- `pub struct Verified { pub lines: Vec<AlignedLine>, pub ok: Option<f32> }`
- `pub struct BeatAnalysis { pub beats: Vec<f64>, pub duration: f64 }`
- `pub fn resolve_song(http: &ureq::Agent, yt_dlp: &Path, song: &str) -> Result<ResolvedSong, String>`
- `pub fn download_audio(yt_dlp: &Path, url: &str, dir: &Path) -> Result<PathBuf, String>`
- `pub fn trim_audio(ffmpeg: &Path, audio: &Path, start: f64, end: f64, dir: &Path) -> Result<PathBuf, String>`
- `pub fn align_lyrics(python: &Path, audio: &Path, lrc: Option<&Lyrics>, dir: &Path, offset: f64) -> Result<Alignment, String>`
- `pub fn verify_alignment(aligned: &Alignment, lrc: Option<&Lyrics>) -> Verified`
- `pub fn analyze_beats(ffmpeg: &Path, audio: &Path, start: f64, dur: f64) -> Result<BeatAnalysis, String>`
- Keep `ALIGN_PY`, timeouts per spec (60/180/240/120/300), yt-dlp client retries, cookies env support.

- [ ] Tests pure: `verify_alignment_fills_lrc_lines_when_ai_offsets_bad` (median offset, 1.5s tolerance, replacement char step formula); `verify_alignment_without_lrc_returns_ai_lines`; `beat_analysis_parses_pcm_envelope` (synthetic f32le buffer passed to pure `beats_from_pcm(&[f32], rate, hop)` helper); `trim_and_command_args` test fake executable logs args for yt-dlp cookies/retry and ffmpeg trim/PCM.
- [ ] Implement minimal with injectable binary paths; no shell interpolation.
- [ ] Run `exec::`, `align::`, `audio::`, `song::` tests PASS.
- [ ] Commit `feat(lyric): port song resolution, alignment and beat analysis`.

---

### Task 4: Text normalization, JP romanization, words/captions

**Files:**
- Create: `lib/oktz-lyric/text.rs`
- Create: `lib/oktz-lyric/fonts.rs` (font asset constants + system CJK scan; used Task 6)
- Create asset dirs/files: `assets/fonts/lyric/*.ttf` copied from Google Fonts URLs already listed in JS (`LASerif`, `LABebas`, `LAAnton`, `LAPop`, `LAHand`, `AMSans`, `AMHand`, `MPHand`, `MPTall`, `MPBold`, `MPClean`) + OFL license text.

**Interfaces:**
- `pub struct Word { pub text: String, pub s: f64, pub e: f64, pub line_id: usize, pub from: usize, pub to: usize }`
- `pub struct CaptionLine { pub id: usize, pub tokens: Vec<String> }`
- `pub struct BuiltWords { pub words: Vec<Word>, pub captions: Vec<CaptionLine> }`
- `pub fn build_words(lines: &[AlignedLine], lang: Option<&str>, start: f64, end: f64, offset: f64) -> BuiltWords`
- `pub fn norm_text(s: &str) -> String` (NFKC, lowercase, keep letters/marks/numbers/spaces, collapse spaces)
- `pub fn split_words(line: &str) -> Vec<String>` (word boundary; JP suffix attach rules from JS)
- `pub fn romanize_word(word: &str, japanese: bool) -> String` (ib-romaji JP; Hanzi unchanged; Latin diacritics folded; other scripts unchanged; uppercase done by caller)
- `fonts.rs`: `pub fn font_bytes(name: &str) -> Option<&'static [u8]>`, `pub fn cjk_font_bytes() -> Result<Vec<u8>, String>` (`LYRIC_CJK_FONT` then system font scan; no global cache; returns error if none).

- [ ] Tests: `norm_text("ＡＢＣ!!  test") == "abc test"`; `split_words` JP suffix/word-like behavior with examples from JS; `build_words` maps char slices to word s/e, filters range, merges fast words (<0.24s, <=16 chars), creates captions tokens; `romanize_word("は", true) == "wa"`, `"を" -> "o"`, `"へ" -> "e"`, Japanese kanji kana output non-empty, Chinese `"你好"` remains unchanged, `"café"` -> `"cafe"`.
- [ ] Run text/fonts tests PASS.
- [ ] Commit `feat(lyric): port lyric text processing and asset fonts`.

---

### Task 5: Images provider, decode, SIMD resize

**Files:**
- Create: `lib/oktz-lyric/images.rs`

**Interfaces:**
- `pub struct ImageSet { pub files: Vec<PathBuf>, pub source: String }`
- `pub struct PreparedImage { pub image: image::RgbaImage }`
- `pub fn slug(theme: &str) -> String`
- `pub fn resolve_theme_images(theme: &str, width: u32, height: u32, dir: &Path, http: &ureq::Agent, gallery_dl: &Path, ffmpeg_dirs: &Path) -> Result<ImageSet, String>`
- `pub fn prepare_image(path: &Path, max_side: u32) -> Result<PreparedImage, String>` (decode `image`; resize with `fast_image_resize` without rayon; preserve alpha; max 1600).
- `pub fn list_custom_images(paths: &[PathBuf]) -> Result<Vec<PreparedImage>, String>`.

- [ ] Tests: temp PNG/JPEG decode/resize dimensions/order; `slug`; folder local with >=4 images returns source `"folder sendiri"` without invoking gallery-dl; fake gallery-dl binary writes images and source `"Pinterest"`; Jikan fallback with stub HTTP; too few custom images returns error; corrupt image error mentions file.
- [ ] Run `images::` tests PASS.
- [ ] Commit `feat(lyric): port image discovery and fast image preparation`.

---

### Task 6: Raster core, textures, mipmap, glyph cache

**Files:**
- Create: `lib/oktz-lyric/raster.rs`
- Create: `lib/oktz-lyric/glyph.rs`
- Modify: `lib/oktz-lyric/fonts.rs` to load glyph fonts per job.

**Interfaces:**
- `pub struct Framebuffer { pub width: u32, pub height: u32, pub data: Vec<u8> }` (`new`, `clear`, `as_slice_mut`)
- `pub struct Texture { pub levels: Vec<TextureLevel> }`, `pub struct TextureLevel { pub w: u32, pub h: u32, pub data: Vec<u8> }` (premultiplied RGBA)
- `pub struct Camera { pub r: [f32;3], pub d: [f32;3], pub f: [f32;3], pub pos: [f32;3] }`
- `pub fn texture_from_rgba(img: &image::RgbaImage, mips: u32) -> Texture`
- `pub fn quad(fb: &mut Framebuffer, cam: &Camera, tex: &Texture, center: [f32;3], half_r: [f32;3], half_d: [f32;3], alpha: f32, tint: [u8;3], v0: f32, v1: f32)`
- `pub struct GlyphCache` per job (`new`, `glyph(&mut self, font: FontId, ch: char, style: GlyphStyle) -> &Glyph`); `Glyph { tex: Texture, adv: f32, ox: f32, oy: f32 }`; cache lives inside render session only.
- `pub struct RenderSession` music: no static.

- [ ] Tests: `quad_solid_texture_center_pixel_matches_tint_and_alpha`; bilinear interpolation test 2x2 texture; offscreen/clipped quad doesn't panic; premultiplied alpha blend matches expected byte; mip selection; glyph cache reuse returns same texture and non-zero alpha for `A`; drop glyph cache releases memory (no static).
- [ ] Run `raster::`, `glyph::` tests PASS.
- [ ] Commit `feat(lyric): add native raster and per-job glyph cache`.

---

### Task 7: Camera track + Anime planner/renderer

**Files:**
- Create: `lib/oktz-lyric/camera.rs`
- Create: `lib/oktz-lyric/plan.rs`
- Create: `lib/oktz-lyric/scene/mod.rs`
- Create: `lib/oktz-lyric/scene/anime.rs`

**Interfaces:**
- `pub struct Pose(pub [f32; 7]);` / `pub fn sample_track(track: &[Pose], t: f64) -> [f32;7]`
- `pub fn build_anime_track(shots: &[AnimeShot], total: f64) -> Vec<Pose>`
- `pub fn plan_anime(words: &[Word], captions: &[CaptionLine], beats: &[f64], total: f64, seed: u32, custom: bool, image_count: usize, width: u32, height: u32) -> AnimePlan`
- `pub struct AnimeRenderer` with `pub fn new(plan: AnimePlan, images: Vec<PreparedImage>, fonts: FontSet, width: u32, height: u32, fps: u32) -> Result<Self, String>` and `pub fn render_frame(&mut self, t: f64) -> Result<&[u8], String>`.
- Scene parity values: `SCENES`, `ACCENTS`, `STYLES`, `MOVES`, `STEPS`, camera Gaussian smoothing, motion blur, caption blit, vignette, particles, background/props.

- [ ] Tests: deterministic `plan_anime` seed/shot boundaries with LRC/words; `build_anime_track` length = `ceil(total*120)+2`, pose finite; `AnimeRenderer` renders 2 frames at t=0/1s, pixel length = W*H*4, deterministic same seed; no panic on empty words.
- [ ] Run `camera::`, `planetests`, `scene::anime::` PASS.
- [ ] Commit `feat(lyric): add anime template planner and renderer`.

---

### Task 8: AM template planner/renderer

**Files:**
- Create: `lib/oktz-lyric/scene/am.rs`
- Modify: `lib/oktz-lyric/plan.rs` (`arrange_am`, `slots_for_am`, `plan_am`)

**Interfaces:**
- `pub fn slots_for_am(starts: &[f64]) -> usize`
- `pub fn plan_am(words, captions, duration, image_count, seed, width, height) -> AmPlan`
- `pub struct AmRenderer { pub fn new(...); pub fn render_frame(&mut self, t: f64) -> Result<&[u8], String> }`
- Scene types: `kinetic`, `highlight`, `blue3d`, `polaroid`, `post`, `search`, `paper`, `bottle`, `plain`; transitions/ENTER/motion blur/camera from JS; 2D scenes via tiny-skia into layer then quad; cache static textures/pill per job only.

- [ ] Tests: `slots_for_am` counts images for sample start lists matching JS `arrange` examples; plan scene order/groups/duration; renderer frame deterministic; `post`/`search` frame no panic with 2 images; frame buffer dimensions.
- [ ] Run `scene::am::` tests PASS.
- [ ] Commit `feat(lyric): add lyricam template planner and renderer`.

---

### Task 9: MP template planner/renderer

**Files:**
- Create: `lib/oktz-lyric/scene/mp.rs`
- Modify: `lib/oktz-lyric/plan.rs` (`arrange_mp`, `slots_for_mp`, `plan_mp`)

**Interfaces:**
- `pub fn slots_for_mp(starts: &[f64], end: Option<f64>) -> usize`
- `pub fn plan_mp(words, captions, duration, image_count, seed, width, height) -> MpPlan`
- `pub struct MpRenderer { pub fn new(...); pub fn render_frame(&mut self, t: f64) -> Result<&[u8], String> }`
- Scene types: `orbit`, `punch`, `turn`, `photo`, `card`, `tunnel`, `stack`, `flip`, `strip`, `film`, `echo`, `type`; allAt/memo per job only; transitions wipe/white/end squeeze; camera smoothing.

- [ ] Tests: `arrange_mp` scene selection n=1/n<=3/long; `slots_for_mp`; `MpRenderer` deterministic frames for `punch`, `tunnel`, `type` scenes; empty/single word no panic.
- [ ] Run `scene::mp::` tests PASS.
- [ ] Commit `feat(lyric): add lyricmp template planner and renderer`.

---

### Task 10: Single-pass encoder + job orchestration probe/render

**Files:**
- Create: `lib/oktz-lyric/encode.rs`
- Create: `lib/oktz-lyric/pipeline.rs`
- Modify: `lib/oktz-lyric/job.rs`

**Interfaces:**
- `pub fn target_video_kbps(width: u32, height: u32, fps: u32, duration: f64, max_bytes: u64) -> u32`
- `pub struct FrameEncoder { pub fn spawn(ffmpeg: &Path, cfg: EncodeConfig) -> Result<Self, String>; pub fn write_frame(&mut self, rgba: &[u8]) -> Result<(), String>; pub fn finish(self) -> Result<(), String> }`
- Single ffmpeg command: rawvideo RGBA stdin → libx264 `veryfast` CRF 19 maxrate/bufsize, yuv420p, audio input `-ss start -t duration`, `-c:a aac -b:a 160k`, `afade` out 0.6s, `-shortest -movflags +faststart`, output path. `fit_size_fallback` at most once/loop only if output > 15 MiB.
- `pipeline.rs`:
  - `pub struct PipelineConfig { pub ffmpeg: PathBuf, pub yt_dlp: PathBuf, pub gallery_dl: PathBuf, pub python: PathBuf, pub max_send_bytes: u64 }`
  - `pub fn run_probe(spec: &JobSpec, cfg: &PipelineConfig) -> Result<ProbeData, String>` writes `probe.json` + result.
  - `pub fn run_render(spec: &JobSpec, req: &JobRequest, cfg: &PipelineConfig) -> Result<JobResult, String>`
  - `pub fn sweep_stale_job_dirs(root: &Path, max_age: Duration)`; render/encode timeout 300s, fit-size fallback 600s.
- Job lifecycle: render child creates thread pool min(2, cores-1) max 4; bounded channel `workers+1`; each worker owns framebuffer; main thread writes frames in order to `FrameEncoder`; all per-job resources dropped before exit; parent sweeper.

- [ ] Tests: budget kbps clamps 900..=3600; fake ffmpeg script records args and stdin frame count; `run_probe` on custom with fake binaries returns `need_images` from LRC/slots (`lyricam`/`lyricmp` no-LRC fallback `ceil((end-start)/4)`, `lyricanime` no-LRC runs alignment) and writes probe.json; `run_render` with tiny fixture (2s, 160x90, 2 PNG, fake/small WAV or ffmpeg-generated audio) produces mp4 if real ffmpeg present (skip test if missing), otherwise fake encoder verifies frame order/size; sweeper removes stale dir only.
- [ ] Run `encode::`, `pipeline::` tests PASS.
- [ ] Commit `feat(lyric): add single-pass encoder and probe/render orchestration`.

---

### Task 11: Plugin shared orchestration, quota, lock, custom flow + pipeline hook

**Files:**
- Create: `plugin/src/maker/mod.rs`
- Create: `plugin/src/maker/shared.rs`
- Modify: `plugin/src/lib.rs` add `pub mod maker;`
- Modify: `plugin/Cargo.toml` add `oktz-lyric = { path = "../lib/oktz-lyric" }`
- Modify: `lib/oktz-wa/pipeline/process.rs` narrow media-only session hook
- Tests in `shared.rs`, `lib/oktz-wa/pipeline/tests.rs`

**Interfaces:**
- `pub(crate) fn quota_key(template: Template) -> &'static str` (`lyricQuota`/`lyricAmQuota`/`lyricMpQuota`)
- `pub(crate) fn quota_limit(is_owner: bool, is_admin: bool) -> Option<i64>` (`None` owner infinite, admin 3, user 2)
- `pub(crate) fn wib_day(now_ms: i64) -> String` (`YYYY-MM-DD`, UTC+7)
- `pub(crate) fn quota_used(settings: &serde_json::Value, key: &str, sender: &str, day: &str) -> i64`
- `pub(crate) fn quota_mutation(ctx: &Ctx, key: &str, sender: &str, day: &str, used: i64) -> Mutation`
- `pub(crate) fn run_lyric_command(ctx: &Ctx, template: Template) -> Reply`
- Global job lock/queue `static LYRIC_BUSY: Mutex<bool>/Condvar`: wait max 5 min, then busy reply; probe and render children acquire; custom image wait releases.
- `spawn_job` called with hard cap 20 menit; after every child return (success/error/timeout) call `oktz_core::purge_memory()`; schedule job-dir cleanup (remove after send grace; sweeper removes stale dirs).
- Custom session key `format!("lyric_custom:{}", ctx.chat)` contains `{ template, work_dir, need, count, paths, probe_path, song, theme, start, end, owner_sender }`; one active custom session per chat; session removes on done/cancel/timeout.
- `#[answer_handler] pub fn lyric_custom_answer(ctx: &Ctx) -> Option<Reply>` handles `batal|cancel`, media messages (image/document image), verifies owner sender (compare JID user part with `owner_sender`), downloads via `ctx.download_media()`, writes bytes straight to disk, increments count, clears on complete; no image bytes in session.
- Pipeline hook: move `let mut caller = self.caller_of(m);` before early `NoBody` check; before `if !has_body { return Ok(Outcome::NoBody); }`, if message has media and session key `lyric_custom:<caller.chat>` exists, allow through answer handler path with empty body; otherwise media-only remains `NoBody`.

- [ ] Tests pure: WIB day rollover, quota limits/used/reset/refund; lock rejects after wait / concurrent request blocked; custom session state transition count/cancel/wrong owner sender; pipeline test `media_only_without_session_is_nobody` and `media_only_with_active_lyric_session_reaches_answer_handler`; job dir cleanup after success/error.
- [ ] Implement; run `plugin` shared tests + `cargo test -p oktz-wa pipeline::tests::media_only` PASS.
- [ ] Commit `feat(lyric): add plugin job orchestration, quota and custom image flow`.

---

### Task 12: Three plugin handlers and registration

**Files:**
- Create: `plugin/src/maker/lyricanime.rs`
- Create: `plugin/src/maker/lyricam.rs`
- Create: `plugin/src/maker/lyricmp.rs`
- Modify: `plugin/src/maker/mod.rs`

**Interfaces:**
- `#[plugin(name="lyricanime", alias=["lyanime"], category="maker", description="Render video lirik anime (audio + gambar + subtitle)", usage=".lyricanime <judul/link YouTube> | <anime/game> | <00:40-01:20>", example=".lyricanime judul - artis | tamako market | 00:40 - 01:20", cooldown=30, energi=1, is_owner=false, is_premium=false, is_group=false, is_private=false, is_admin=true, is_bot_admin=false)] pub fn lyricanime(ctx: Ctx) -> Reply`
- Same for `lyricam` (alias `lyram`, description `"Video lirik gaya editan putih-biru"`) and `lyricmp` (alias `lyrmp`, description `"Video lirik tipografi 3D hitam-putih-marun"`), all call `shared::run_lyric_command`.
- Command input parse; custom probe → prompt → wait session; non-custom render child; final caption `🎵 {title}\n🖼️ {theme} ({source})\n🔤 {sync}` (no GitHub suffix/token); return `Reply::video(MediaSource::path(out), caption)` with reaction handling if API supports via with_reaction.
- `use_plugin_crates()` not needed because plugin crate referenced by root? verify registry test finds names; add explicit module `maker` so linkme links.

- [ ] Tests: metadata names/aliases/category/flags match; help text returned when no input; parse result forwarded; registry contains all three commands/aliases (`plugin/src/lib.rs` registry test already checks unique names; add test).
- [ ] Run `cargo test -p oktz-plugins maker::` and `cargo test -p oktz-plugins registry_test` PASS.
- [ ] Commit `feat: add rust lyric maker plugins`.

---

### Task 13: Smoke/benchmark/memory verification and final release

**Files:**
- Create: `lib/oktz-lyric/tests/smoke.rs`
- Create: `scripts/bench-lyric.sh` (optional simple bash measuring RSS/time)
- No production behavior change.

- [ ] Integration smoke test: generate 2s 160x90 video with ffmpeg (skip if ffmpeg missing); run probe/render through `spawn_job` on temp fixture images/audio; assert mp4 exists, size <= MAX_SEND budget, result metadata, child process gone, work dir cleaned after sweep.
- [ ] Memory test: run 3 sequential child jobs (including 1 failing timeout), read `/proc/<parent>/status` VmRSS before/after; after `oktz_core::purge_memory()` parent delta < 8 MiB; no stale child pids; no static cache assertions via code review.
- [ ] Run:
  - `cargo fmt`
  - `cargo clippy --release --all-targets`
  - `cargo check --workspace`
  - `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-lyric -p oktz-plugins maker::`
  - `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test -p oktz-wa pipeline::tests::media_only`
- [ ] Fix failures; record benchmark (render time, peak child RSS, ffmpeg process count = 1) in PR/commit message.
- [ ] Commit all local task commits, push main with identity `OktzO <oktznih@outlook.com>`, tag `v*` per AGENTS release flow, verify Actions + release asset `oktz-linux-x64-static`/`oktz-linux-x64`.
