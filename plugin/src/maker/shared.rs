use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use oktz_lyric::job::{JobMode, JobRequest, JobResult, JobSpec, Template};
use oktz_plugin_api::{Ctx, MediaSource, Mutation, Reply, SessionStore};
use serde_json::{Value, json};

static JOB_LOCK: Mutex<bool> = Mutex::new(false);
static JOB_CV: Condvar = Condvar::new();
static QUOTA_LIVE: Mutex<Option<HashMap<String, Value>>> = Mutex::new(None);
static CUSTOM_SESSION_LOCK: Mutex<()> = Mutex::new(());
static WORK_SEQ: AtomicU64 = AtomicU64::new(1);
static CLEANER: OnceLock<()> = OnceLock::new();

enum CleanupKind {
    Session {
        sessions: SessionStore,
        key: String,
        created_ms: i64,
        dir: PathBuf,
        qkey: String,
        sender: String,
        day: String,
    },
}

static CLEANUP_QUEUE: Mutex<Vec<CleanupKind>> = Mutex::new(Vec::new());

fn refund_quota_live(key: &str, sender: &str, day: &str) -> Option<Value> {
    let mut guard = QUOTA_LIVE.lock().unwrap_or_else(|e| e.into_inner());
    let live = guard.get_or_insert_with(HashMap::new);
    let store = live.get_mut(key)?;
    let used = quota_used(Some(store), sender, day);
    let next = quota_set_in_store(Some(store), sender, day, (used - 1).max(0));
    *store = next.clone();
    Some(next)
}

#[derive(Debug, PartialEq, Eq)]
enum WatchAction {
    /// Session hilang/terganti: buang watch saja, JANGAN hapus dir.
    /// finish_custom_render menghapus session sebelum render dimulai,
    /// jadi "session hilang" juga berarti render sedang jalan memakai
    /// dir itu. Semua jalur sah (batal/expire/selesai) menghapus
    /// dir-nya sendiri.
    Drop,
    Keep,
    Expire,
}

fn session_watch_action(current: Option<&Value>, created_ms: i64, now_ms: i64) -> WatchAction {
    let Some(cur) = current else {
        return WatchAction::Drop;
    };
    let cur_created = cur
        .get("created_ms")
        .and_then(Value::as_i64)
        .unwrap_or(created_ms);
    if cur_created != created_ms {
        return WatchAction::Drop;
    }
    let last = cur
        .get("last_ms")
        .and_then(Value::as_i64)
        .unwrap_or(cur_created);
    if now_ms - cur_created > 5 * 60 * 1000 || now_ms - last > 90_000 {
        WatchAction::Expire
    } else {
        WatchAction::Keep
    }
}

fn cleaner_loop() {
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let now_ms = now_ms();
        let mut actions = Vec::new();
        if let Ok(mut q) = CLEANUP_QUEUE.lock() {
            let mut keep = Vec::new();
            for item in q.drain(..) {
                match item {
                    CleanupKind::Session {
                        sessions,
                        key,
                        created_ms,
                        dir,
                        qkey,
                        sender,
                        day,
                    } => {
                        let current = sessions.lock().ok().and_then(|m| m.get(&key).cloned());
                        match session_watch_action(current.as_ref(), created_ms, now_ms) {
                            WatchAction::Drop => {}
                            WatchAction::Expire => {
                                if let Ok(mut m) = sessions.lock() {
                                    m.remove(&key);
                                }
                                refund_quota_live(&qkey, &sender, &day);
                                actions.push(CleanupAction::RemoveDir(dir));
                            }
                            WatchAction::Keep => {
                                keep.push(CleanupKind::Session {
                                    sessions,
                                    key,
                                    created_ms,
                                    dir,
                                    qkey,
                                    sender,
                                    day,
                                });
                            }
                        }
                    }
                }
            }
            *q = keep;
        }
        let mut did = false;
        for a in actions {
            match a {
                CleanupAction::RemoveDir(dir) => {
                    let _ = std::fs::remove_dir_all(dir);
                    did = true;
                }
            }
        }
        if did {
            oktz_core::purge_memory();
        }
    }
}

enum CleanupAction {
    RemoveDir(PathBuf),
}

fn ensure_cleaner() {
    CLEANER.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("lyric-cleaner".into())
            .spawn(cleaner_loop);
    });
}

fn enqueue_session_watch(
    sessions: SessionStore,
    key: String,
    created_ms: i64,
    dir: PathBuf,
    qkey: String,
    sender: String,
    day: String,
) {
    ensure_cleaner();
    if let Ok(mut q) = CLEANUP_QUEUE.lock() {
        q.push(CleanupKind::Session {
            sessions,
            key,
            created_ms,
            dir,
            qkey,
            sender,
            day,
        });
    }
}

fn session_expired(session: &Value, now: i64) -> bool {
    let created = session
        .get("created_ms")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let last = session
        .get("last_ms")
        .and_then(Value::as_i64)
        .unwrap_or(created);
    now - created > 5 * 60 * 1000 || now - last > 90_000
}

pub(crate) struct JobGuard;

impl Drop for JobGuard {
    fn drop(&mut self) {
        let mut g = JOB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        *g = false;
        JOB_CV.notify_all();
    }
}

pub(crate) fn acquire_job_lock(wait: Duration) -> Option<JobGuard> {
    let deadline = std::time::Instant::now() + wait;
    let mut g = JOB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    while *g {
        let now = std::time::Instant::now();
        if now >= deadline {
            return None;
        }
        let (ng, res) = JOB_CV
            .wait_timeout(g, deadline - now)
            .unwrap_or_else(|e| e.into_inner());
        g = ng;
        if res.timed_out() && *g {
            return None;
        }
    }
    *g = true;
    Some(JobGuard)
}

pub(crate) fn quota_key(template: Template) -> &'static str {
    match template {
        Template::Anime => "lyricQuota",
        Template::Am => "lyricAmQuota",
        Template::Mp => "lyricMpQuota",
        Template::Tk => "lyricTkQuota",
        Template::Vid => "lyricVidQuota",
    }
}

pub(crate) fn quota_limit(is_owner: bool, is_admin: bool) -> Option<i64> {
    if is_owner {
        None
    } else if is_admin {
        Some(3)
    } else {
        Some(2)
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn wib_day(now_ms: i64) -> String {
    let shifted = now_ms + 7 * 3600 * 1000;
    let days = shifted.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}")
}

pub(crate) fn quota_used(store: Option<&Value>, sender: &str, day: &str) -> i64 {
    store
        .and_then(|s| s.get(sender))
        .filter(|r| r.get("day").and_then(Value::as_str) == Some(day))
        .and_then(|r| r.get("used").and_then(Value::as_i64))
        .unwrap_or(0)
}

pub(crate) fn quota_set_in_store(
    store: Option<&Value>,
    sender: &str,
    day: &str,
    used: i64,
) -> Value {
    let mut map = store
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    // Hari sesudah `day` dipertahankan: refund job yang mulai sebelum
    // tengah malam tidak boleh menghapus entri hari baru.
    map.retain(|_, v| {
        v.get("day")
            .and_then(Value::as_str)
            .is_some_and(|d| d.len() == 10 && d >= day)
    });
    map.insert(sender.to_string(), json!({"day": day, "used": used.max(0)}));
    Value::Object(map)
}

pub(crate) fn quota_mutation_store(key: &str, store: Value) -> Mutation {
    Mutation::SetSetting {
        key: key.to_string(),
        value: store,
    }
}

pub(crate) struct QuotaReservation {
    pub key: &'static str,
    pub sender: String,
    pub day: String,
    pub store: Value,
}

fn quota_live_init(ctx: &Ctx, key: &str) -> Value {
    ctx.setting(key).cloned().unwrap_or_else(|| json!({}))
}

pub(crate) fn reserve_quota(
    ctx: &Ctx,
    template: Template,
    sender: &str,
    day: &str,
    limit: Option<i64>,
) -> Result<QuotaReservation, String> {
    let key = quota_key(template);
    let mut guard = QUOTA_LIVE.lock().unwrap_or_else(|e| e.into_inner());
    let live = guard.get_or_insert_with(HashMap::new);
    let store = live
        .entry(key.to_string())
        .or_insert_with(|| quota_live_init(ctx, key));
    let used = quota_used(Some(store), sender, day);
    if let Some(l) = limit {
        if used >= l {
            return Err(format!(
                "⏳ Kuota harian .{} habis ({used}/{l}). Reset pukul 00:00 WIB.",
                command_name(template)
            ));
        }
    }
    let next = quota_set_in_store(Some(store), sender, day, used + 1);
    *store = next.clone();
    Ok(QuotaReservation {
        key,
        sender: sender.to_string(),
        day: day.to_string(),
        store: next,
    })
}

pub(crate) fn refund_quota(key: &str, sender: &str, day: &str, ctx: &Ctx) -> Value {
    let mut guard = QUOTA_LIVE.lock().unwrap_or_else(|e| e.into_inner());
    let live = guard.get_or_insert_with(HashMap::new);
    let store = live
        .entry(key.to_string())
        .or_insert_with(|| quota_live_init(ctx, key));
    let used = quota_used(Some(store), sender, day);
    let next = quota_set_in_store(Some(store), sender, day, (used - 1).max(0));
    *store = next.clone();
    next
}

/// Store quota live saat ini, untuk mutasi sukses job panjang: snapshot
/// saat reserve bisa basi sesudah render puluhan menit.
pub(crate) fn quota_live_store(key: &str) -> Option<Value> {
    let guard = QUOTA_LIVE.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().and_then(|m| m.get(key)).cloned()
}

/// Refund hanya di live store (tanpa mutasi Reply), untuk guard Drop
/// saat panic. Persistensi menyusul mutasi quota berikutnya.
pub(crate) fn refund_quota_live_only(key: &str, sender: &str, day: &str) {
    let _ = refund_quota_live(key, sender, day);
}

pub(crate) fn refund_from_fields(ctx: &Ctx, key: &str, sender: &str, day: &str) -> Mutation {
    let store = refund_quota(key, sender, day, ctx);
    quota_mutation_store(key, store)
}

fn help_text(prefix: &str, template: Template) -> String {
    match template {
        Template::Anime => format!(
            "🎬 *LYRICANIME*\n\n> Format: {prefix}lyricanime judul / link | anime / game / custom | 00:40 - 01:20\n\n*Contoh:*\n> {prefix}lyricanime judul - artis | tamako market | 00:40 - 01:20\n> {prefix}lyricanime judul - artis | custom | 00:40 - 01:20 (kirim gambar sendiri saat diminta)"
        ),
        Template::Am => format!(
            "✨ *LYRICAM*\n\n> Format: {prefix}lyricam judul / link | anime / game / custom | 00:40 - 01:20\n\n*Contoh:*\n> {prefix}lyricam judul - artis | tokyo night | 00:40 - 01:10\n> {prefix}lyricam judul - artis | custom | 00:40 - 01:10"
        ),
        Template::Mp => format!(
            "🎬 *LYRICMP*\n\n> Format: {prefix}lyricmp judul / link | anime / game / custom | 00:40 - 01:20\n\n*Contoh:*\n> {prefix}lyricmp judul - artis | tokyo night | 00:40 - 01:10\n> {prefix}lyricmp judul - artis | custom | 00:40 - 01:10"
        ),
        Template::Vid => super::vid::usage_text(prefix),
        // persis help lyrictk.js
        Template::Tk => format!(
            "🔤 *LYRICTK* (kinetic typography)\n\n> Format: {prefix}lyrictk judul / link YouTube | 00:05-01:05\n> Maksimal 1 menit\n\n*Contoh:*\n> {prefix}lyrictk judul - artis | 00:05-01:05"
        ),
    }
}

pub(crate) fn session_key(chat: &str) -> String {
    format!("lyric_custom:{chat}")
}

fn jid_user_part(jid: &str) -> &str {
    jid.split('@')
        .next()
        .unwrap_or(jid)
        .split(':')
        .next()
        .unwrap_or(jid)
}

/// Baca video hasil ke memori lalu hapus work dir saat itu juga.
/// File temp tidak pernah disimpan: tidak ada lagi tunda 120 detik
/// yang menahan audio/gambar/video di temp sistem.
pub(crate) fn read_output_and_delete(dir: &Path, out: &Path) -> Result<Vec<u8>, String> {
    let data = std::fs::read(out).map_err(|e| format!("baca output: {e}"));
    let _ = std::fs::remove_dir_all(dir);
    match data {
        Ok(v) if v.is_empty() => Err("output kosong".into()),
        other => other,
    }
}

fn caption(result: &JobResult, template: Template) -> String {
    let sync = match result.sync_ok {
        None => "lirik didengar AI (bisa ada salah kata)".to_string(),
        Some(ok) if ok < 0.0 => "lirik sinkron pakai timestamp LRC".to_string(),
        Some(ok) => {
            let pct = (ok * 100.0).round() as u32;
            format!("{pct}% baris cocok langsung dengan suara")
        }
    };
    if template == Template::Tk {
        // caption lyrictk.js: tanpa baris tema/gambar
        return format!("🎵 {}\n🔤 {}", result.title, sync);
    }
    format!(
        "🎵 {}\n🖼️ {} ({})\n🔤 {}",
        result.title, result.theme, result.source, sync
    )
}

pub(crate) fn child_error(e: String) -> Reply {
    let msg: String = e.chars().take(500).collect();
    Reply::text(format!("❌ Gagal: {msg}"))
}

pub(crate) fn execute_child(request: &JobRequest) -> Result<JobResult, String> {
    execute_child_timeout(request, Duration::from_secs(1200))
}

pub(crate) fn execute_child_timeout(
    request: &JobRequest,
    timeout: Duration,
) -> Result<JobResult, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let res = oktz_lyric::spawn_job(&exe, request, timeout);
    oktz_core::purge_memory();
    res
}

pub(crate) fn sweep_temp() {
    // 2 jam: job klip sah maksimum ~27 menit, lirikvid 12 menit 1080p
    // bisa lebih lama; sisanya yatim/bocoran lama (termasuk _MEI*
    // extract yt-dlp) langsung dihapus.
    oktz_lyric::sweep_stale_job_dirs(&std::env::temp_dir(), Duration::from_secs(7200));
}

pub(crate) fn run_lyric_command(ctx: &Ctx, template: Template) -> Reply {
    let prefix = if ctx.prefix.is_empty() {
        "."
    } else {
        ctx.prefix.as_str()
    };
    let help = help_text(prefix, template);
    let parsed = match if template == Template::Tk {
        oktz_lyric::input::parse_input_tk(ctx.text.trim())
    } else {
        oktz_lyric::input::parse_input(ctx.text.trim())
    } {
        Ok(Some(p)) => p,
        Ok(None) => return Reply::text(help),
        Err(e) => return Reply::text(format!("❌ {e}\n\n{help}")),
    };
    sweep_temp();
    let key = quota_key(template);
    let day = wib_day(now_ms());
    let limit = quota_limit(ctx.is_owner, ctx.roster.is_admin(&ctx.sender));
    let reservation = match reserve_quota(ctx, template, &ctx.sender, &day, limit) {
        Ok(r) => r,
        Err(msg) => return Reply::text(msg),
    };
    let custom = parsed.theme.trim().eq_ignore_ascii_case("custom");
    let seq = WORK_SEQ.fetch_add(1, Ordering::Relaxed);
    let work_dir = std::env::temp_dir().join(format!(
        "oktz-lyric-{}-{}-{}",
        std::process::id(),
        now_ms(),
        seq
    ));
    let seed = if template == Template::Tk {
        // seed lyrictk.js: fold codepoint judul lagu mulai 7 (grain/flicker sama)
        parsed
            .song
            .chars()
            .fold(7u32, |a, c| a.wrapping_mul(31).wrapping_add(c as u32))
    } else {
        // seed JS: fold codepoint song+theme mulai Date.now()%1000
        parsed
            .song
            .chars()
            .chain(parsed.theme.chars())
            .fold((now_ms() % 1000) as u32, |a, c| {
                a.wrapping_mul(31).wrapping_add(c as u32)
            })
    };
    let (width, height, fps) = template_size_fps(template);
    let spec = JobSpec {
        template,
        song: parsed.song.clone(),
        theme: parsed.theme.clone(),
        start: parsed.start,
        end: parsed.end,
        width,
        height,
        fps,
        offset: std::env::var("LYRICS_OFFSET")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0),
        seed,
        custom,
        work_dir: work_dir.clone(),
        vid: None,
    };

    if custom {
        let skey = session_key(&ctx.chat);
        let expired = ctx
            .sessions
            .lock()
            .ok()
            .and_then(|s| s.get(&skey).cloned())
            .filter(|s| session_expired(s, now_ms()));
        if let Some(old) = expired {
            if let Ok(mut s) = ctx.sessions.lock() {
                s.remove(&skey);
            }
            if let Some(dir) = old.get("work_dir").and_then(Value::as_str) {
                let _ = std::fs::remove_dir_all(dir);
            }
            let oq = old.get("quota_key").and_then(Value::as_str).unwrap_or(key);
            let os = old
                .get("quota_sender")
                .and_then(Value::as_str)
                .unwrap_or(&ctx.sender);
            let od = old.get("quota_day").and_then(Value::as_str).unwrap_or(&day);
            refund_quota_live(oq, os, od);
        }
        if ctx
            .sessions
            .lock()
            .map(|s| s.contains_key(&skey))
            .unwrap_or(false)
        {
            let refunded = refund_from_fields(ctx, key, &reservation.sender, &reservation.day);
            return Reply::text(
                "⏳ Permintaan custom kamu masih menunggu gambar. Kirim gambarnya atau ketik *batal*.",
            )
            .with_mutation(refunded);
        }
        let guard = acquire_job_lock(Duration::from_secs(300));
        let Some(_guard) = guard else {
            let refunded = refund_from_fields(ctx, key, &reservation.sender, &reservation.day);
            return Reply::text("⏳ Masih ada video yang dirender, tunggu sebentar ya.")
                .with_mutation(refunded);
        };
        let req = JobRequest {
            mode: JobMode::Probe,
            spec: spec.clone(),
            images: Vec::new(),
        };
        let result = match execute_child(&req) {
            Ok(r) => r,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&work_dir);
                drop(_guard);
                let refunded = refund_from_fields(ctx, key, &reservation.sender, &reservation.day);
                return child_error(e).with_mutation(refunded);
            }
        };
        drop(_guard);
        let need = result.need_images.unwrap_or(1).max(1);
        let created_ms = now_ms();
        let session = json!({
            "template": template,
            "work_dir": work_dir.to_string_lossy(),
            "need": need,
            "count": 0,
            "paths": Vec::<String>::new(),
            "owner": ctx.sender,
            "created_ms": created_ms,
            "last_ms": created_ms,
            "quota_key": key,
            "quota_sender": reservation.sender,
            "quota_day": reservation.day,
            "title": result.title,
            "song": parsed.song,
            "theme": parsed.theme,
            "start": parsed.start,
            "end": parsed.end,
            "seed": seed,
            "width": spec.width,
            "height": spec.height,
            "fps": spec.fps,
            "offset": spec.offset,
        });
        if let Ok(mut s) = ctx.sessions.lock() {
            s.insert(skey.clone(), session);
        }
        enqueue_session_watch(
            ctx.sessions.clone(),
            skey,
            created_ms,
            work_dir.clone(),
            key.to_string(),
            reservation.sender.clone(),
            reservation.day.clone(),
        );
        let tag = format!("@{}", jid_user_part(&ctx.sender));
        let text = format!(
            "🖼️ *CUSTOM GAMBAR*\n\n> {tag} video ini butuh *{need}* gambar.\n> Balas pesan ini lalu kirim *{need} gambar*, boleh album.\n> Batas tunggu 5 menit, ketik *batal* untuk membatalkan."
        );
        return Reply::text(text)
            .with_mentions(vec![ctx.sender.clone()])
            .with_mutation(quota_mutation_store(reservation.key, reservation.store));
    }

    let Some(_guard) = acquire_job_lock(Duration::from_secs(300)) else {
        let refunded = refund_from_fields(ctx, key, &reservation.sender, &reservation.day);
        return Reply::text("⏳ Masih ada video yang dirender, tunggu sebentar ya.")
            .with_mutation(refunded);
    };
    let req = JobRequest {
        mode: JobMode::Render,
        spec,
        images: Vec::new(),
    };
    let result = match execute_child(&req) {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&work_dir);
            let refunded = refund_from_fields(ctx, key, &reservation.sender, &reservation.day);
            return child_error(e).with_mutation(refunded);
        }
    };
    drop(_guard);
    let Some(out) = result.output.clone() else {
        let _ = std::fs::remove_dir_all(&work_dir);
        let refunded = refund_from_fields(ctx, key, &reservation.sender, &reservation.day);
        return child_error("output kosong".into()).with_mutation(refunded);
    };
    let cap = caption(&result, template);
    let video = match read_output_and_delete(&work_dir, &out) {
        Ok(v) => v,
        Err(e) => {
            let refunded = refund_from_fields(ctx, key, &reservation.sender, &reservation.day);
            return child_error(e).with_mutation(refunded);
        }
    };
    Reply::video(MediaSource::bytes(video), cap)
        .with_mutation(quota_mutation_store(reservation.key, reservation.store))
}

fn command_name(template: Template) -> &'static str {
    match template {
        Template::Anime => "lyricanime",
        Template::Am => "lyricam",
        Template::Mp => "lyricmp",
        Template::Tk => "lyrictk",
        Template::Vid => "lirikvid",
    }
}

/// Ukuran/FPS lyrictk dari env seperti JS: LYRICTK_SIZE (bawaan 1280x720),
/// LYRICTK_FPS (bawaan 60). Nilai rusak jatuh ke bawaan, bukan NaN.
/// Beda dari JS yang tanpa batas: total piksel dibatasi 1920x1080 dan
/// dimensi dipaksa genap (yuv420p), supaya env ekstrem tidak menghabiskan
/// memori panel (framebuffer+vignette+grain sebanding total piksel).
/// Env SIZE/FPS per template seperti JS (LYRICANIME_SIZE/FPS dst),
/// dengan cap aman yang sama seperti lyrictk.
fn template_size_fps(template: Template) -> (u32, u32, u32) {
    let (size_key, fps_key, dw, dh, dfps) = match template {
        Template::Anime => ("LYRICANIME_SIZE", "LYRICANIME_FPS", 1280, 720, 30),
        Template::Am => ("LYRICAM_SIZE", "LYRICAM_FPS", 960, 720, 30),
        Template::Mp => ("LYRICMP_SIZE", "LYRICMP_FPS", 864, 864, 30),
        Template::Tk => ("LYRICTK_SIZE", "LYRICTK_FPS", 1280, 720, 60),
        // lirikvid ukuran dikunci flag --1080, env tidak dipakai
        Template::Vid => ("LYRICVID_SIZE", "LYRICVID_FPS", 1280, 720, 30),
    };
    size_fps_from(
        std::env::var(size_key).ok().as_deref(),
        std::env::var(fps_key).ok().as_deref(),
        dw,
        dh,
        dfps,
    )
}

fn tk_size_fps_from(size: Option<&str>, fps: Option<&str>) -> (u32, u32, u32) {
    size_fps_from(size, fps, 1280, 720, 60)
}

fn size_fps_from(
    size: Option<&str>,
    fps: Option<&str>,
    dw: u32,
    dh: u32,
    dfps: u32,
) -> (u32, u32, u32) {
    let (mut w, mut h) = (dw, dh);
    if let Some(size) = size {
        if let Some((a, b)) = size.trim().split_once('x') {
            if let (Ok(a), Ok(b)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) {
                let (a, b) = (a & !1, b & !1);
                if (16..=1920).contains(&a)
                    && (16..=1920).contains(&b)
                    && a as u64 * b as u64 <= 1920 * 1080
                {
                    (w, h) = (a, b);
                }
            }
        }
    }
    let fps = fps
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|f| (1..=240).contains(f))
        .unwrap_or(dfps);
    (w, h, fps)
}

fn finish_custom_render(ctx: &Ctx, key: &str, session: &Value, dir: &PathBuf) -> Reply {
    let Some(_guard) = acquire_job_lock(Duration::from_secs(300)) else {
        return Reply::text("⏳ Masih ada video yang dirender, tunggu sebentar ya.");
    };
    if let Ok(mut s) = ctx.sessions.lock() {
        s.remove(key);
    }
    let template: Template =
        serde_json::from_value(session.get("template").cloned().unwrap_or(Value::Null))
            .unwrap_or(Template::Anime);
    let song = session
        .get("song")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let theme = session
        .get("theme")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let start = session.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = session.get("end").and_then(Value::as_f64).unwrap_or(60.0);
    let seed = session.get("seed").and_then(Value::as_u64).unwrap_or(1) as u32;
    let width = session.get("width").and_then(Value::as_u64).unwrap_or(864) as u32;
    let height = session.get("height").and_then(Value::as_u64).unwrap_or(864) as u32;
    let fps = session.get("fps").and_then(Value::as_u64).unwrap_or(30) as u32;
    let offset = session.get("offset").and_then(Value::as_f64).unwrap_or(0.0);
    let paths: Vec<PathBuf> = session
        .get("paths")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(PathBuf::from))
                .collect()
        })
        .unwrap_or_default();
    let spec = JobSpec {
        template,
        song,
        theme,
        start,
        end,
        width,
        height,
        fps,
        offset,
        seed,
        custom: true,
        work_dir: dir.clone(),
        vid: None,
    };
    let req = JobRequest {
        mode: JobMode::Render,
        spec,
        images: paths,
    };
    let result = match execute_child(&req) {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_dir_all(dir);
            let key = session
                .get("quota_key")
                .and_then(Value::as_str)
                .unwrap_or("lyricQuota");
            let sender = session
                .get("quota_sender")
                .and_then(Value::as_str)
                .unwrap_or(&ctx.sender);
            let day = session
                .get("quota_day")
                .and_then(Value::as_str)
                .unwrap_or("");
            let refunded = refund_from_fields(ctx, key, sender, day);
            return child_error(e).with_mutation(refunded);
        }
    };
    drop(_guard);
    let Some(out) = result.output.clone() else {
        let _ = std::fs::remove_dir_all(dir);
        let key = session
            .get("quota_key")
            .and_then(Value::as_str)
            .unwrap_or("lyricQuota");
        let sender = session
            .get("quota_sender")
            .and_then(Value::as_str)
            .unwrap_or(&ctx.sender);
        let day = session
            .get("quota_day")
            .and_then(Value::as_str)
            .unwrap_or("");
        let refunded = refund_from_fields(ctx, key, sender, day);
        return child_error("output kosong".into()).with_mutation(refunded);
    };
    let cap = caption(&result, template);
    match read_output_and_delete(&dir, &out) {
        Ok(video) => Reply::video(MediaSource::bytes(video), cap),
        Err(e) => {
            let key = session
                .get("quota_key")
                .and_then(Value::as_str)
                .unwrap_or("lyricQuota");
            let sender = session
                .get("quota_sender")
                .and_then(Value::as_str)
                .unwrap_or(&ctx.sender);
            let day = session
                .get("quota_day")
                .and_then(Value::as_str)
                .unwrap_or("");
            let refunded = refund_from_fields(ctx, key, sender, day);
            child_error(e).with_mutation(refunded)
        }
    }
}

#[oktz_plugin_api::answer_handler]
pub fn lyric_custom_answer(ctx: &Ctx) -> Option<Reply> {
    let _serial = CUSTOM_SESSION_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let key = session_key(&ctx.chat);
    let session = ctx.sessions.lock().ok()?.get(&key).cloned()?;
    let owner = session.get("owner").and_then(Value::as_str).unwrap_or("");
    if jid_user_part(owner) != jid_user_part(&ctx.sender) {
        return None;
    }
    if session_expired(&session, now_ms()) {
        if let Ok(mut s) = ctx.sessions.lock() {
            s.remove(&key);
        }
        if let Some(dir) = session.get("work_dir").and_then(Value::as_str) {
            let _ = std::fs::remove_dir_all(dir);
        }
        let qkey = session
            .get("quota_key")
            .and_then(Value::as_str)
            .unwrap_or("lyricQuota");
        let sender = session
            .get("quota_sender")
            .and_then(Value::as_str)
            .unwrap_or(owner);
        let day = session
            .get("quota_day")
            .and_then(Value::as_str)
            .unwrap_or("");
        let refunded = refund_from_fields(ctx, qkey, sender, day);
        return Some(
            Reply::text("⌛ Waktu tunggu gambar habis. Ulangi perintahnya ya.")
                .with_mutation(refunded),
        );
    }
    let text = ctx.text.trim();
    if text.eq_ignore_ascii_case("batal") || text.eq_ignore_ascii_case("cancel") {
        if let Ok(mut s) = ctx.sessions.lock() {
            s.remove(&key);
        }
        if let Some(dir) = session.get("work_dir").and_then(Value::as_str) {
            let _ = std::fs::remove_dir_all(dir);
        }
        let qkey = session
            .get("quota_key")
            .and_then(Value::as_str)
            .unwrap_or("lyricQuota");
        let sender = session
            .get("quota_sender")
            .and_then(Value::as_str)
            .unwrap_or(owner);
        let day = session
            .get("quota_day")
            .and_then(Value::as_str)
            .unwrap_or("");
        let refunded = refund_from_fields(ctx, qkey, sender, day);
        return Some(Reply::text("✅ Dibatalkan.").with_mutation(refunded));
    }
    let dir = PathBuf::from(
        session
            .get("work_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    if dir.as_os_str().is_empty() {
        return None;
    }
    let count = session.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
    let need = session
        .get("need")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as usize;
    if count >= need {
        return Some(finish_custom_render(ctx, &key, &session, &dir));
    }
    let is_image = ctx.media_type() == Some("imageMessage")
        || (ctx.media_type() == Some("documentMessage")
            && ctx
                .media
                .as_ref()
                .and_then(|m| m.mimetype.as_deref())
                .map(|m| m.starts_with("image/"))
                .unwrap_or(false));
    if !is_image {
        return None;
    }
    let bytes = match ctx.download_media() {
        Ok(b) if !b.is_empty() => b,
        _ => return Some(Reply::text("⚠️ Satu gambar gagal diunduh, kirim ulang ya.")),
    };
    let _ = std::fs::create_dir_all(&dir);
    let mime = ctx
        .media
        .as_ref()
        .and_then(|m| m.mimetype.as_deref())
        .unwrap_or("");
    let ext = if mime.contains("png") {
        "png"
    } else if mime.contains("webp") {
        "webp"
    } else {
        "jpg"
    };
    let path = dir.join(format!("custom-{}.{}", count + 1, ext));
    if std::fs::write(&path, &bytes).is_err() {
        return Some(Reply::text("⚠️ 1 gambar gagal diproses, coba kirim ulang."));
    }
    drop(bytes);
    oktz_core::purge_memory();
    let mut paths: Vec<String> = session
        .get("paths")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    paths.push(path.to_string_lossy().into_owned());
    let new_count = count + 1;
    let tag = format!("@{}", jid_user_part(owner));
    let mut updated = session.clone();
    updated["count"] = json!(new_count);
    updated["paths"] = json!(paths);
    updated["last_ms"] = json!(now_ms());
    if new_count < need {
        if let Ok(mut s) = ctx.sessions.lock() {
            s.insert(key.clone(), updated);
        }
        return Some(
            Reply::text(format!(
                "🖼️ {tag} Gambar diterima {new_count}/{need}. Kirim {} gambar lagi.",
                need - new_count
            ))
            .with_mentions(vec![ctx.sender.clone()]),
        );
    }
    if let Ok(mut s) = ctx.sessions.lock() {
        s.insert(key.clone(), updated.clone());
    }
    Some(finish_custom_render(ctx, &key, &updated, &dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wib_day_rolls_at_utc17() {
        assert_eq!(wib_day(0), "1970-01-01");
        assert_eq!(wib_day(17 * 3600 * 1000), "1970-01-02");
    }

    #[test]
    fn quota_limits_and_store() {
        assert_eq!(quota_limit(true, false), None);
        assert_eq!(quota_limit(false, true), Some(3));
        assert_eq!(quota_limit(false, false), Some(2));
        let store = json!({"u": {"day": "2026-12-28", "used": 2}, "old": {"day": "x", "used": 1}});
        assert_eq!(quota_used(Some(&store), "u", "2026-12-28"), 2);
        assert_eq!(quota_used(Some(&store), "u", "2026-12-29"), 0);
        let next = quota_set_in_store(Some(&store), "u", "2026-12-29", 1);
        assert_eq!(quota_used(Some(&next), "u", "2026-12-29"), 1);
        assert!(next.get("old").is_none());
    }

    #[test]
    fn quota_reserve_serializes_and_refunds() {
        let mut ctx = Ctx::default();
        let sender = format!("race-{}", std::process::id());
        let day = "2026-12-28";
        ctx.settings = json!({});
        let ok = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..5 {
                let c = ctx.clone();
                let s = sender.clone();
                let ok = ok.clone();
                scope.spawn(move || {
                    if reserve_quota(&c, Template::Anime, &s, day, Some(2)).is_ok() {
                        ok.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                });
            }
        });
        assert_eq!(ok.load(std::sync::atomic::Ordering::SeqCst), 2);
        let store = refund_quota("lyricQuota", &sender, day, &ctx);
        assert_eq!(quota_used(Some(&store), &sender, day), 1);
    }

    #[test]
    fn lock_blocks_then_releases() {
        let g = acquire_job_lock(Duration::from_millis(10)).unwrap();
        assert!(acquire_job_lock(Duration::from_millis(20)).is_none());
        drop(g);
        assert!(acquire_job_lock(Duration::from_millis(50)).is_some());
    }

    #[test]
    fn custom_answer_cancel_and_owner() {
        use oktz_plugin_api::new_session_store;
        let sessions = new_session_store();
        let dir = std::env::temp_dir().join(format!("oktz-lyric-sess-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let key = session_key("chat@g.us");
        let qkey = "lyricQuota";
        let sender = "6281@s.whatsapp.net";
        let day = wib_day(now_ms());
        let mut ctx = Ctx::default();
        ctx.settings = json!({});
        let _ = reserve_quota(&ctx, Template::Anime, sender, &day, Some(2));
        sessions.lock().unwrap().insert(
            key.clone(),
            json!({
                "template": "anime", "work_dir": dir.to_string_lossy(), "need": 2, "count": 0,
                "paths": [], "owner": sender, "created_ms": now_ms(),
                "quota_key": qkey, "quota_sender": sender, "quota_day": day
            }),
        );
        ctx.chat = "chat@g.us".into();
        ctx.sender = "6282@s.whatsapp.net".into();
        ctx.text = "batal".into();
        ctx.sessions = sessions.clone();
        assert!(lyric_custom_answer(&ctx).is_none(), "wrong owner ignored");
        ctx.sender = sender.into();
        let reply = lyric_custom_answer(&ctx).expect("cancel reply");
        assert!(reply.text_body().unwrap_or("").contains("Dibatalkan"));
        assert!(!sessions.lock().unwrap().contains_key(&key));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn idle_and_total_session_expiry() {
        let now = now_ms();
        let fresh = json!({"created_ms": now, "last_ms": now});
        assert!(!session_expired(&fresh, now));
        let idle = json!({"created_ms": now - 1000, "last_ms": now - 90_001});
        assert!(session_expired(&idle, now));
        let old = json!({"created_ms": now - 300_001, "last_ms": now});
        assert!(session_expired(&old, now));
    }

    #[test]
    fn tk_size_fps_defaults_and_caps() {
        assert_eq!(tk_size_fps_from(None, None), (1280, 720, 60));
        assert_eq!(
            tk_size_fps_from(Some("1920x1080"), Some("30")),
            (1920, 1080, 30)
        );
        assert_eq!(tk_size_fps_from(Some("720x1280"), None), (720, 1280, 60));
        // ekstrem / ganjil / rusak jatuh aman
        assert_eq!(tk_size_fps_from(Some("8192x8192"), None), (1280, 720, 60));
        assert_eq!(tk_size_fps_from(Some("1279x719"), None), (1278, 718, 60));
        assert_eq!(tk_size_fps_from(Some("abc"), Some("30.5")), (1280, 720, 60));
        assert_eq!(tk_size_fps_from(Some("1920x1920"), None), (1280, 720, 60));
    }

    #[test]
    fn template_size_fps_defaults_and_env() {
        // bawaan JS: anime 1280x720@30, am 960x720@30, mp 864x864@30
        assert_eq!(size_fps_from(None, None, 1280, 720, 30), (1280, 720, 30));
        assert_eq!(size_fps_from(None, None, 960, 720, 30), (960, 720, 30));
        assert_eq!(size_fps_from(None, None, 864, 864, 30), (864, 864, 30));
        assert_eq!(
            size_fps_from(Some("720x1280"), Some("60"), 1280, 720, 30),
            (720, 1280, 60)
        );
        assert_eq!(
            size_fps_from(Some("8192x8192"), Some("0"), 864, 864, 30),
            (864, 864, 30)
        );
    }

    #[test]
    fn session_watch_never_deletes_on_missing_or_replaced() {
        // session hilang = render custom sedang jalan: jangan hapus dir
        assert_eq!(session_watch_action(None, 1000, 2000), WatchAction::Drop);
        let replaced = json!({"created_ms": 9999, "last_ms": 9999});
        assert_eq!(
            session_watch_action(Some(&replaced), 1000, 2000),
            WatchAction::Drop
        );
        let alive = json!({"created_ms": 1000, "last_ms": 1500});
        assert_eq!(
            session_watch_action(Some(&alive), 1000, 2000),
            WatchAction::Keep
        );
        assert_eq!(
            session_watch_action(Some(&alive), 1000, 1000 + 5 * 60 * 1000 + 1),
            WatchAction::Expire
        );
        let idle = json!({"created_ms": 1000, "last_ms": 1000});
        assert_eq!(
            session_watch_action(Some(&idle), 1000, 1000 + 90_001),
            WatchAction::Expire
        );
    }

    #[test]
    fn output_read_then_dir_deleted_immediately() {
        let dir = std::env::temp_dir().join(format!("oktz-lyric-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tmp/_MEI123")).unwrap();
        std::fs::write(dir.join("audio.m4a"), b"audio").unwrap();
        let out = dir.join("out.mp4");
        std::fs::write(&out, b"video-bytes").unwrap();
        let data = read_output_and_delete(&dir, &out).unwrap();
        assert_eq!(data, b"video-bytes");
        assert!(!dir.exists(), "work dir harus langsung terhapus");
    }

    #[test]
    fn session_key_is_chat_scoped() {
        assert_eq!(session_key("123@g.us"), "lyric_custom:123@g.us");
        assert_eq!(jid_user_part("628@lid"), "628");
    }
}
