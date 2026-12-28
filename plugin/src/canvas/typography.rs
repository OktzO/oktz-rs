//! Video typography dari satu foto.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use oktz_plugin_api::{
    Ctx, IncomingKind, MediaSource, Reply, TypographyOptions, answer_handler, plugin,
};

const WAIT_MS: i64 = 5 * 60 * 1000;

static RENDERING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn rendering_set() -> &'static Mutex<HashSet<String>> {
    RENDERING.get_or_init(|| Mutex::new(HashSet::new()))
}

struct RenderGuard {
    key: String,
}

impl Drop for RenderGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = rendering_set().lock() {
            set.remove(&self.key);
            if set.is_empty() {
                *set = HashSet::new();
            }
        }
    }
}

fn lock_key(ctx: &Ctx) -> String {
    format!("{}:{}", ctx.chat, ctx.sender)
}

fn session_key(ctx: &Ctx) -> String {
    format!("typography:{}:{}", ctx.chat, ctx.sender)
}

fn is_image(ctx: &Ctx) -> bool {
    ctx.media.as_ref().is_some_and(|m| {
        m.mimetype
            .as_deref()
            .is_some_and(|t| t.starts_with("image/"))
    }) || ctx.is_media_kind(IncomingKind::Image)
}

fn quoted_is_image(ctx: &Ctx) -> bool {
    ctx.quoted().is_some_and(|q| {
        q.kind.is_image()
            || q.mimetype
                .as_deref()
                .is_some_and(|t| t.starts_with("image/"))
    })
}

fn quality_of(arg: &str) -> bool {
    arg.trim().to_lowercase() == "ringan"
}

fn quality_session(value: Option<&serde_json::Value>) -> bool {
    value
        .and_then(|v| v.get("ringan"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

fn try_lock(ctx: &Ctx) -> Option<RenderGuard> {
    let key = lock_key(ctx);
    let mut set = rendering_set().lock().unwrap_or_else(|e| e.into_inner());
    if set.contains(&key) {
        return None;
    }
    set.insert(key.clone());
    Some(RenderGuard { key })
}

fn produce(ctx: &Ctx, light: bool, photo: Result<Vec<u8>, oktz_plugin_api::MediaError>) -> Reply {
    let Some(guard) = try_lock(ctx) else {
        return Reply::text("Video kamu masih dirender.");
    };
    let _guard = guard;
    let photo = match photo {
        Ok(bytes) if !bytes.is_empty() => bytes,
        Ok(_) => {
            return Reply::text("Gagal membuat typography: foto kosong");
        }
        Err(e) => {
            return Reply::text(format!("Gagal membuat typography: {}", e.message));
        }
    };
    let ahead = oktz_plugin_api::typography_queue_length();
    let progress = if ahead > 0 {
        format!(
            "Foto masuk, video typography lagi dirender. Bisa beberapa menit. Antrian di depanmu: {ahead}."
        )
    } else {
        "Foto masuk, video typography lagi dirender. Bisa beberapa menit.".to_string()
    };
    let opts = if light {
        TypographyOptions { size: 720, fps: 30 }
    } else {
        TypographyOptions {
            size: 1080,
            fps: 60,
        }
    };
    let video = match oktz_plugin_api::render_typography(&photo, opts) {
        Ok(v) => v,
        Err(e) => {
            tracing::error!(error = %e, "gagal membuat typography");
            return Reply::text(format!("Gagal membuat typography: {e}"));
        }
    };
    Reply::sequence(vec![
        Reply::text(progress),
        Reply::video(
            MediaSource::bytes(video).with_mimetype("video/mp4"),
            "Typography kamu udah jadi",
        ),
    ])
}

#[plugin(
    name = "typography",
    alias = ["typo"],
    category = "canvas",
    description = "Buat video typography dari satu foto",
    usage = ".typography (kirim 1 foto)",
    example = ".typography",
    cooldown = 10,
    energi = 2,
    is_group = false,
    is_private = false,
    is_premium = true
)]
pub fn typography(ctx: Ctx) -> Reply {
    let key = session_key(&ctx);
    let arg = ctx.text.trim().to_lowercase();
    if matches!(arg.as_str(), "batal" | "cancel" | "stop") {
        if ctx.session_take(&key).is_none() {
            return Reply::text("Nggak ada sesi typography yang aktif.");
        }
        return Reply::text("Sesi typography dibatalkan.");
    }
    if rendering_set()
        .lock()
        .map(|s| s.contains(&lock_key(&ctx)))
        .unwrap_or(false)
    {
        return Reply::text("Video kamu masih dirender.");
    }
    ctx.session_take(&key);
    let light = quality_of(&ctx.text);
    if is_image(&ctx) {
        return produce(&ctx, light, ctx.download_media());
    }
    if quoted_is_image(&ctx) {
        return produce(&ctx, light, ctx.download_quoted_media());
    }
    ctx.session_set(
        &key,
        serde_json::json!({
            "ringan": light,
            "chat": ctx.chat,
            "sender": ctx.sender,
            "startedAt": crate::common::now_ms(),
        }),
    );
    Reply::text(format!(
        "Kirim 1 foto ya.\n\n{}{} ringan = 720p 30fps (lebih cepat)\nBatal: {}{} batal",
        ctx.prefix, ctx.command, ctx.prefix, ctx.command
    ))
}

#[answer_handler]
pub fn typography_answer(ctx: &Ctx) -> Option<Reply> {
    if !ctx.command.is_empty() {
        return None;
    }
    let key = session_key(ctx);
    let sesi = ctx.session_get(&key)?;
    let started = sesi
        .get("startedAt")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0);
    if crate::common::now_ms().saturating_sub(started) >= WAIT_MS {
        ctx.session_take(&key);
        return Some(Reply::text(
            "Sesi typography habis karena nggak ada foto selama 5 menit.",
        ));
    }
    if !is_image(ctx) {
        return None;
    }
    ctx.session_take(&key);
    let light = quality_session(Some(&sesi));
    Some(produce(ctx, light, ctx.download_media()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{SessionStore, new_session_store};

    #[test]
    fn meta_terdaftar() {
        let p = oktz_plugin_api::find("typography").expect("terdaftar");
        assert_eq!(p.meta.name, "typography");
        assert!(p.meta.is_premium);
        assert_eq!(
            oktz_plugin_api::find("typo").unwrap().meta.name,
            "typography"
        );
    }

    #[test]
    fn tanpa_foto_membuat_sesi_dan_batal_menghapus() {
        let sessions: SessionStore = new_session_store();
        let ctx = Ctx {
            prefix: ".".into(),
            command: "typography".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            sessions: sessions.clone(),
            ..Default::default()
        };
        let r = typography(ctx);
        assert!(r.text_body().unwrap_or_default().contains("Kirim 1 foto"));
        assert!(
            sessions
                .lock()
                .unwrap()
                .contains_key("typography:628111@s.whatsapp.net:628111@s.whatsapp.net")
        );
        let ctx = Ctx {
            prefix: ".".into(),
            command: "typography".into(),
            text: "batal".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            sessions: sessions.clone(),
            ..Default::default()
        };
        let r = typography(ctx);
        assert_eq!(r.text_body(), Some("Sesi typography dibatalkan."));
        assert!(sessions.lock().unwrap().is_empty());
    }
}
