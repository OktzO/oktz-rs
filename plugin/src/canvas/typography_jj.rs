//! Video JJ dari tiga URL foto.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use oktz_plugin_api::{Ctx, JjOptions, MediaSource, Reply, plugin};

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

fn try_lock(ctx: &Ctx) -> Option<RenderGuard> {
    let key = lock_key(ctx);
    let mut set = rendering_set().lock().unwrap_or_else(|e| e.into_inner());
    if set.contains(&key) {
        return None;
    }
    set.insert(key.clone());
    Some(RenderGuard { key })
}

fn parse_args(text: &str) -> Option<(bool, Vec<String>)> {
    let mut s = text.trim();
    let mut light = false;
    let lower = s.to_lowercase();
    let is_ringan = if lower == "ringan" {
        true
    } else if lower.starts_with("ringan ") {
        s = s["ringan".len()..].trim();
        true
    } else {
        false
    };
    if is_ringan {
        light = true;
    }
    let urls: Vec<String> = s
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_string)
        .collect();
    if urls.len() != 3 {
        return None;
    }
    let valid = urls.iter().all(|u| {
        let l = u.to_lowercase();
        (l.starts_with("http://") || l.starts_with("https://")) && u.len() > 10
    });
    if !valid {
        return None;
    }
    Some((light, urls))
}

fn fetch_photo(ctx: &Ctx, url: &str) -> Result<Vec<u8>, String> {
    let res = ctx
        .http
        .get(url)
        .map_err(|e| format!("HTTP error: {}", e.message))?;
    if res.status >= 400 {
        return Err(format!("HTTP {}", res.status));
    }
    let bytes = res.body.bytes().to_vec();
    if bytes.is_empty() {
        return Err("file kosong".to_string());
    }
    Ok(bytes)
}

fn usage(ctx: &Ctx) -> String {
    format!(
        "Kirim 3 URL foto dipisah koma.\n\nFormat:\n{}{} url1,url2,url3 (1080p 60fps)\n{}{} ringan url1,url2,url3 (720p 30fps)",
        ctx.prefix, ctx.command, ctx.prefix, ctx.command
    )
}

fn produce(ctx: &Ctx, light: bool, urls: &[String]) -> Reply {
    let Some(guard) = try_lock(ctx) else {
        return Reply::text("Video kamu masih dirender.");
    };
    let _guard = guard;
    let mut photos = Vec::with_capacity(3);
    for (i, url) in urls.iter().enumerate() {
        match fetch_photo(ctx, url) {
            Ok(bytes) => photos.push(bytes),
            Err(e) => {
                return Reply::text(format!("Gagal mengunduh foto {}: {}", i + 1, e));
            }
        }
    }
    let ahead = oktz_plugin_api::typography_queue_length();
    let progress = if ahead > 0 {
        format!(
            "3 foto masuk, video jj lagi dirender. Bisa beberapa menit. Antrian di depanmu: {ahead}."
        )
    } else {
        "3 foto masuk, video jj lagi dirender. Bisa beberapa menit.".to_string()
    };
    let opts = if light {
        JjOptions { size: 720, fps: 30 }
    } else {
        JjOptions {
            size: 1080,
            fps: 60,
        }
    };
    let refs: [&[u8]; 3] = [
        photos[0].as_slice(),
        photos[1].as_slice(),
        photos[2].as_slice(),
    ];
    let sent_progress = ctx.sock().kirim_ke(&ctx.chat, &progress).is_ok();
    let video = match oktz_plugin_api::render_jj(&refs, opts) {
        Ok(v) => v,
        Err(e) => {
            tracing::error!(error = %e, "gagal membuat jj");
            return Reply::text(format!("Gagal membuat jj: {e}"));
        }
    };
    let video_reply = Reply::video(
        MediaSource::bytes(video).with_mimetype("video/mp4"),
        "Video jj kamu udah jadi",
    );
    if sent_progress {
        video_reply
    } else {
        Reply::sequence(vec![Reply::text(progress), video_reply])
    }
}

#[plugin(
    name = "jj",
    alias = ["typography2", "typo2"],
    category = "canvas",
    description = "Buat video JJ dari 3 URL foto dengan audio",
    usage = ".jj [ringan] url1,url2,url3",
    example = ".jj url1,url2,url3",
    cooldown = 10,
    energi = 2,
    is_group = false,
    is_private = false,
    is_premium = true
)]
pub fn jj(ctx: Ctx) -> Reply {
    let Some((light, urls)) = parse_args(&ctx.text) else {
        return Reply::text(usage(&ctx));
    };
    produce(&ctx, light, &urls)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tiga_url() {
        let (light, urls) =
            parse_args("https://a.test/1.jpg,https://b.test/2.jpg,https://c.test/3.jpg").unwrap();
        assert!(!light);
        assert_eq!(urls.len(), 3);
        let (light, urls) =
            parse_args("ringan https://a.test/1.jpg, https://b.test/2.jpg, https://c.test/3.jpg")
                .unwrap();
        assert!(light);
        assert_eq!(urls.len(), 3);
        assert!(parse_args("https://a.test/1.jpg").is_none());
        assert!(parse_args("a,b,c").is_none());
    }

    #[test]
    fn meta_terdaftar() {
        let p = oktz_plugin_api::find("jj").expect("terdaftar");
        assert_eq!(p.meta.name, "jj");
        assert!(p.meta.is_premium);
        assert_eq!(oktz_plugin_api::find("typo2").unwrap().meta.name, "jj");
    }
}
