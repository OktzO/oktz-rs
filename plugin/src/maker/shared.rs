use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use oktz_lyric::job::{JobMode, JobRequest, JobSpec, Template};
use oktz_plugin_api::{Ctx, MediaSource, Mutation, Reply};
use serde_json::{Value, json};

static JOB_LOCK: Mutex<bool> = Mutex::new(false);
static JOB_CV: Condvar = Condvar::new();
static WORK_SEQ: AtomicU64 = AtomicU64::new(1);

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
    map.retain(|_, v| v.get("day").and_then(Value::as_str) == Some(day));
    map.insert(sender.to_string(), json!({"day": day, "used": used.max(0)}));
    Value::Object(map)
}

pub(crate) fn quota_mutation_store(key: &str, store: Value) -> Mutation {
    Mutation::SetSetting {
        key: key.to_string(),
        value: store,
    }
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

fn schedule_cleanup(dir: PathBuf) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(120));
        let _ = std::fs::remove_dir_all(&dir);
    });
}

fn caption(result: &oktz_lyric::job::JobResult) -> String {
    let sync = match result.sync_ok {
        None => "lirik didengar AI (bisa ada salah kata)".to_string(),
        Some(ok) => {
            let pct = (ok * 100.0).round() as u32;
            format!("{pct}% baris cocok langsung dengan suara")
        }
    };
    format!(
        "🎵 {}\n🖼️ {} ({})\n🔤 {}",
        result.title, result.theme, result.source, sync
    )
}

fn child_error(e: String) -> Reply {
    let msg: String = e.chars().take(500).collect();
    Reply::text(format!("❌ Gagal: {msg}"))
}

fn execute_child(request: &JobRequest) -> Result<oktz_lyric::job::JobResult, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let res = oktz_lyric::spawn_job(&exe, request, Duration::from_secs(1200));
    oktz_core::purge_memory();
    res
}

fn has_custom_limit(ctx: &Ctx, key: &str) -> bool {
    let day = wib_day(now_ms());
    let limit = quota_limit(ctx.is_owner, ctx.roster.is_admin(&ctx.sender));
    if let Some(l) = limit {
        if quota_used(ctx.setting(key), &ctx.sender, &day) >= l {
            return true;
        }
    }
    false
}

pub(crate) fn run_lyric_command(ctx: &Ctx, template: Template) -> Reply {
    let prefix = if ctx.prefix.is_empty() {
        "."
    } else {
        ctx.prefix.as_str()
    };
    let help = help_text(prefix, template);
    let parsed = match oktz_lyric::input::parse_input(ctx.text.trim()) {
        Ok(Some(p)) => p,
        Ok(None) => return Reply::text(help),
        Err(e) => return Reply::text(format!("❌ {e}\n\n{help}")),
    };
    let key = quota_key(template);
    if has_custom_limit(ctx, key) {
        let day = wib_day(now_ms());
        let limit = quota_limit(ctx.is_owner, ctx.roster.is_admin(&ctx.sender)).unwrap_or(0);
        let used = quota_used(ctx.setting(key), &ctx.sender, &day);
        return Reply::text(format!(
            "⏳ Kuota harian .{} habis ({used}/{limit}). Reset pukul 00:00 WIB.",
            command_name(template)
        ));
    }
    let custom = parsed.theme.trim().eq_ignore_ascii_case("custom");
    let seq = WORK_SEQ.fetch_add(1, Ordering::Relaxed);
    let work_dir = std::env::temp_dir().join(format!(
        "oktz-lyric-{}-{}-{}",
        std::process::id(),
        now_ms(),
        seq
    ));
    let seed = (parsed
        .song
        .bytes()
        .chain(parsed.theme.bytes())
        .fold((now_ms() % 1000) as u32, |a, c| {
            a.wrapping_mul(31).wrapping_add(c as u32)
        }));
    let spec = JobSpec {
        template,
        song: parsed.song.clone(),
        theme: parsed.theme.clone(),
        start: parsed.start,
        end: parsed.end,
        width: match template {
            Template::Anime => 1280,
            Template::Am => 960,
            Template::Mp => 864,
        },
        height: match template {
            Template::Anime => 720,
            Template::Am => 720,
            Template::Mp => 864,
        },
        fps: 30,
        offset: std::env::var("LYRICS_OFFSET")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0),
        seed,
        custom,
        work_dir: work_dir.clone(),
    };
    let day = wib_day(now_ms());
    let used_before = quota_used(ctx.setting(key), &ctx.sender, &day);
    let quota_after = quota_set_in_store(ctx.setting(key), &ctx.sender, &day, used_before + 1);

    if custom {
        if ctx
            .sessions
            .lock()
            .map(|s| s.contains_key(&session_key(&ctx.chat)))
            .unwrap_or(false)
        {
            return Reply::text(
                "⏳ Permintaan custom kamu masih menunggu gambar. Kirim gambarnya atau ketik *batal*.",
            );
        }
        let Some(_guard) = acquire_job_lock(Duration::from_secs(300)) else {
            return Reply::text("⏳ Masih ada video yang dirender, tunggu sebentar ya.");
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
                return child_error(e);
            }
        };
        drop(_guard);
        let need = result.need_images.unwrap_or(1).max(1);
        let session = json!({
            "template": template,
            "work_dir": work_dir.to_string_lossy(),
            "need": need,
            "count": 0,
            "paths": Vec::<String>::new(),
            "owner": ctx.sender,
            "created_ms": now_ms(),
            "quota_key": key,
            "quota_store": quota_after,
            "quota_used_before": used_before,
            "day": day,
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
            s.insert(session_key(&ctx.chat), session);
        }
        let tag = format!("@{}", jid_user_part(&ctx.sender));
        let text = format!(
            "🖼️ *CUSTOM GAMBAR*\n\n> {tag} video ini butuh *{need}* gambar.\n> Balas pesan ini lalu kirim *{need} gambar*, boleh album.\n> Batas tunggu 5 menit, ketik *batal* untuk membatalkan."
        );
        return Reply::text(text)
            .with_mentions(vec![ctx.sender.clone()])
            .with_mutation(quota_mutation_store(key, quota_after));
    }

    let Some(_guard) = acquire_job_lock(Duration::from_secs(300)) else {
        return Reply::text("⏳ Masih ada video yang dirender, tunggu sebentar ya.");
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
            return child_error(e);
        }
    };
    drop(_guard);
    let Some(out) = result.output.clone() else {
        return child_error("output kosong".into());
    };
    let cap = caption(&result);
    schedule_cleanup(work_dir);
    Reply::video(MediaSource::path(out.to_string_lossy()), cap)
        .with_mutation(quota_mutation_store(key, quota_after))
}

fn command_name(template: Template) -> &'static str {
    match template {
        Template::Anime => "lyricanime",
        Template::Am => "lyricam",
        Template::Mp => "lyricmp",
    }
}

#[oktz_plugin_api::answer_handler]
pub fn lyric_custom_answer(ctx: &Ctx) -> Option<Reply> {
    let key = session_key(&ctx.chat);
    let session = ctx.sessions.lock().ok()?.get(&key).cloned()?;
    if now_ms()
        - session
            .get("created_ms")
            .and_then(Value::as_i64)
            .unwrap_or(0)
        > 5 * 60 * 1000
    {
        if let Ok(mut s) = ctx.sessions.lock() {
            s.remove(&key);
        }
        if let Some(dir) = session.get("work_dir").and_then(Value::as_str) {
            let _ = std::fs::remove_dir_all(dir);
        }
        return Some(Reply::text(
            "⌛ Waktu tunggu gambar habis. Ulangi perintahnya ya.",
        ));
    }
    let owner = session.get("owner").and_then(Value::as_str).unwrap_or("");
    if jid_user_part(owner) != jid_user_part(&ctx.sender) {
        return None;
    }
    let text = ctx.text.trim();
    if text.eq_ignore_ascii_case("batal") || text.eq_ignore_ascii_case("cancel") {
        if let Ok(mut s) = ctx.sessions.lock() {
            s.remove(&key);
        }
        if let Some(dir) = session.get("work_dir").and_then(Value::as_str) {
            let _ = std::fs::remove_dir_all(dir);
        }
        let key_q = session
            .get("quota_key")
            .and_then(Value::as_str)
            .unwrap_or("");
        let store = session.get("quota_store").cloned().unwrap_or(Value::Null);
        let sender = session
            .get("owner")
            .and_then(Value::as_str)
            .unwrap_or(&ctx.sender);
        let day = session.get("day").and_then(Value::as_str).unwrap_or("");
        let before = session
            .get("quota_used_before")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let restored = quota_set_in_store(Some(&store), sender, day, before);
        return Some(
            Reply::text("✅ Dibatalkan.").with_mutation(quota_mutation_store(key_q, restored)),
        );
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
    let owner_sender = owner.to_string();
    let bytes = match ctx.download_media() {
        Ok(b) if !b.is_empty() => b,
        _ => return Some(Reply::text("⚠️ Satu gambar gagal diunduh, kirim ulang ya.")),
    };
    let dir = PathBuf::from(
        session
            .get("work_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    if dir.as_os_str().is_empty() {
        return None;
    }
    let _ = std::fs::create_dir_all(&dir);
    let count = session.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
    let need = session
        .get("need")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as usize;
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
    let tag = format!("@{}", jid_user_part(&owner_sender));
    if new_count < need {
        let mut updated = session.clone();
        updated["count"] = json!(new_count);
        updated["paths"] = json!(paths);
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
        s.remove(&key);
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
    let spec = JobSpec {
        template,
        song,
        theme: theme.clone(),
        start,
        end,
        width,
        height,
        fps,
        offset,
        seed,
        custom: true,
        work_dir: dir.clone(),
    };
    let req = JobRequest {
        mode: JobMode::Render,
        spec,
        images: paths.into_iter().map(PathBuf::from).collect(),
    };
    let Some(_guard) = acquire_job_lock(Duration::from_secs(300)) else {
        return Some(Reply::text(
            "⏳ Masih ada video yang dirender, tunggu sebentar ya.",
        ));
    };
    let result = match execute_child(&req) {
        Ok(r) => r,
        Err(e) => {
            let key_q = session
                .get("quota_key")
                .and_then(Value::as_str)
                .unwrap_or("");
            let store = session.get("quota_store").cloned().unwrap_or(Value::Null);
            let sender = session
                .get("owner")
                .and_then(Value::as_str)
                .unwrap_or(&ctx.sender);
            let day = session.get("day").and_then(Value::as_str).unwrap_or("");
            let before = session
                .get("quota_used_before")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let restored = quota_set_in_store(Some(&store), sender, day, before);
            let _ = std::fs::remove_dir_all(&dir);
            return Some(child_error(e).with_mutation(quota_mutation_store(key_q, restored)));
        }
    };
    drop(_guard);
    let Some(out) = result.output.clone() else {
        return Some(child_error("output kosong".into()));
    };
    schedule_cleanup(dir);
    Some(Reply::video(
        MediaSource::path(out.to_string_lossy()),
        caption(&result),
    ))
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
    fn lock_blocks_then_releases() {
        let g = acquire_job_lock(Duration::from_millis(10)).unwrap();
        assert!(acquire_job_lock(Duration::from_millis(20)).is_none());
        drop(g);
        let g2 = acquire_job_lock(Duration::from_millis(50));
        assert!(g2.is_some());
    }

    #[test]
    fn custom_answer_cancel_and_owner() {
        use oktz_plugin_api::new_session_store;
        let sessions = new_session_store();
        let dir = std::env::temp_dir().join(format!("oktz-lyric-sess-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let key = session_key("chat@g.us");
        sessions.lock().unwrap().insert(key.clone(), json!({
            "template": "anime", "work_dir": dir.to_string_lossy(), "need": 2, "count": 0,
            "paths": [], "owner": "6281@s.whatsapp.net", "created_ms": now_ms(),
            "quota_key": "lyricQuota", "quota_store": {"6281@s.whatsapp.net": {"day": wib_day(now_ms()), "used": 1}},
            "quota_used_before": 0, "day": wib_day(now_ms())
        }));
        let mut ctx = Ctx::default();
        ctx.chat = "chat@g.us".into();
        ctx.sender = "6282@s.whatsapp.net".into();
        ctx.text = "batal".into();
        ctx.sessions = sessions.clone();
        assert!(lyric_custom_answer(&ctx).is_none(), "wrong owner ignored");
        ctx.sender = "6281@s.whatsapp.net".into();
        let reply = lyric_custom_answer(&ctx).expect("cancel reply");
        assert!(reply.text_body().unwrap_or("").contains("Dibatalkan"));
        assert!(!sessions.lock().unwrap().contains_key(&key));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_key_is_chat_scoped() {
        assert_eq!(session_key("123@g.us"), "lyric_custom:123@g.us");
        assert_eq!(jid_user_part("628@lid"), "628");
    }
}
