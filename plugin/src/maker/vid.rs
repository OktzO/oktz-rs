//! lirikvid plugin JS (NimzzAI/fitur) di atas engine oktz-lyric:
//! bg tersimpan per sender, audio reply, antrian serial, status +
//! progress. Model eksekusi plugin sinkron dan tidak ada API edit pesan,
//! jadi progress dikirim sebagai pesan baru 25/50/75% (JS mengedit satu
//! pesan status); sisanya mengikuti teks dan urutan JS.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use oktz_lyric::job::{JobMode, JobRequest, JobResult, JobSpec, Template, VidSpec};
use oktz_lyric::vid::{parse_flags, parse_youtube};
use oktz_plugin_api::{Ctx, IncomingKind, MediaSource, QuotedKind, Reply};
use sha2::{Digest, Sha256};

use super::shared::{
    acquire_job_lock, execute_child_timeout, now_ms, quota_limit, quota_live_store,
    quota_mutation_store, read_output_and_delete, refund_from_fields, refund_quota_live_only,
    reserve_quota, sweep_temp, wib_day,
};

static RENDERING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static INFLIGHT: AtomicUsize = AtomicUsize::new(0);
static WORK_SEQ: AtomicU64 = AtomicU64::new(1);

const BG_CAP: usize = 10 * 1024 * 1024;
const AUDIO_CAP: usize = 100 * 1024 * 1024;
const DOCUMENT_OVER: u64 = 64 * 1024 * 1024;

/// Panic sesudah reserve: quota live di-refund dan work dir dihapus
/// lewat Drop. Jalur normal men-disarm guard (refund lewat mutasi Reply).
struct QuotaGuard {
    key: &'static str,
    sender: String,
    day: String,
    armed: std::cell::Cell<bool>,
}

impl Drop for QuotaGuard {
    fn drop(&mut self) {
        if self.armed.get() {
            refund_quota_live_only(self.key, &self.sender, &self.day);
        }
    }
}

struct WorkDirGuard(PathBuf);

impl Drop for WorkDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct RenderGuard {
    key: String,
}

impl Drop for RenderGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = RENDERING.get_or_init(|| Mutex::new(HashSet::new())).lock() {
            set.remove(&self.key);
        }
        INFLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

fn stamp(s: f64) -> String {
    format!(
        "{}:{:02}",
        (s / 60.0).floor() as i64,
        (s % 60.0).floor() as i64
    )
}

pub(crate) fn usage_text(cmd_prefix: &str) -> String {
    usage(&format!("{cmd_prefix}lirikvid"))
}

fn usage(cmd: &str) -> String {
    [
        "*🎬 CARA BIKIN VIDEO LIRIK*".to_string(),
        String::new(),
        "Bot akan membuat video berisi lagu, lirik berjalan, dan animasi.".into(),
        String::new(),
        "*1️⃣ Pakai judul lagu (paling gampang)*".into(),
        "Ketik seperti ini lalu kirim:".into(),
        format!("{cmd} Nadin Amizah - Bertaut"),
        String::new(),
        "*2️⃣ Pakai link YouTube*".into(),
        "• Buka YouTube, pilih videonya".into(),
        "• Tekan *Bagikan*, lalu *Salin link*".into(),
        format!("• Balik ke chat ini, ketik {cmd}, beri spasi, tempel link"),
        "Contoh:".into(),
        format!("{cmd} https://youtu.be/KODEVIDEO"),
        format!("Link sudah ada di chat? Tahan pesannya, pilih *Balas*, ketik {cmd}"),
        String::new(),
        "*3️⃣ Lirik tidak muncul atau salah?*".into(),
        "Tulis penyanyi dan judul setelah link:".into(),
        format!("{cmd} https://youtu.be/KODEVIDEO Nadin Amizah - Bertaut"),
        String::new(),
        "*4️⃣ Background foto sendiri*".into(),
        "Pilih foto dari galeri, di kolom keterangan ketik:".into(),
        format!("{cmd} Nadin Amizah - Bertaut"),
        String::new(),
        "*5️⃣ Simpan foto biar dipakai terus*".into(),
        format!("• Balas fotonya dengan: {cmd} bg"),
        format!("• Hapus lagi: {cmd} bg reset"),
        String::new(),
        "*6️⃣ Pakai audio atau VN sendiri*".into(),
        "Balas audionya, lalu ketik:".into(),
        format!("{cmd} Penyanyi - Judul"),
        String::new(),
        "*⚙️ Tambahan (taruh paling belakang)*".into(),
        "--1080 : video lebih tajam, render lebih lama".into(),
        "--nolirik : tanpa lirik".into(),
        "--offset=2 : kalau lirik kecepatan".into(),
        "--offset=-2 : kalau lirik telat".into(),
        "Contoh:".into(),
        format!("{cmd} Nadin Amizah - Bertaut --1080"),
        String::new(),
        "*📌 Catatan*".into(),
        "• Video dari link maksimal 12 menit".into(),
        "• Cukup kirim sekali lalu tunggu, render bisa beberapa menit".into(),
    ]
    .join("\n")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Trigger,
    Quoted,
}

fn trigger_is(ctx: &Ctx, kind: IncomingKind, mime_prefix: &str) -> bool {
    match &ctx.media {
        Some(m) if m.kind == kind => true,
        Some(m) if m.kind == IncomingKind::Document => m
            .mimetype
            .as_deref()
            .is_some_and(|t| t.starts_with(mime_prefix)),
        _ => false,
    }
}

fn quoted_is(ctx: &Ctx, kind: QuotedKind, mime_prefix: &str) -> bool {
    match &ctx.quoted {
        Some(q) if q.kind == kind => true,
        Some(q) if q.kind == QuotedKind::Document => q
            .mimetype
            .as_deref()
            .is_some_and(|t| t.starts_with(mime_prefix)),
        _ => false,
    }
}

fn image_origin(ctx: &Ctx) -> Option<Origin> {
    if trigger_is(ctx, IncomingKind::Image, "image/") {
        Some(Origin::Trigger)
    } else if quoted_is(ctx, QuotedKind::Image, "image/") {
        Some(Origin::Quoted)
    } else {
        None
    }
}

fn audio_origin(ctx: &Ctx) -> Option<Origin> {
    // JS: [m.quoted, m].find(audio)
    if quoted_is(ctx, QuotedKind::Audio, "audio/") {
        Some(Origin::Quoted)
    } else if trigger_is(ctx, IncomingKind::Audio, "audio/") {
        Some(Origin::Trigger)
    } else {
        None
    }
}

fn download(ctx: &Ctx, origin: Origin) -> Result<Vec<u8>, String> {
    let res = match origin {
        Origin::Trigger => ctx.download_media(),
        Origin::Quoted => ctx.download_quoted_media(),
    };
    res.map_err(|e| e.message)
}

fn bg_path(sender: &str) -> String {
    let digest = Sha256::digest(sender.as_bytes());
    let key: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("database/lirikvid/{}.img", &key[..20])
}

fn summary_text(info: &JobResult, cmd: &str, query: &str, no_lyrics: bool) -> String {
    let lyric_line = if info.has_lyrics {
        "Lirik: ada".to_string()
    } else if no_lyrics {
        "Lirik: dimatikan".to_string()
    } else if info.lyrics_blocked {
        "Lirik: pakai huruf yang fontnya belum ada di server, jadi dilewati".to_string()
    } else {
        let link = parse_youtube(query)
            .map(|l| l.url)
            .unwrap_or_else(|| "<link YouTube>".to_string());
        format!("Lirik: tidak ketemu. Coba: {cmd} {link} Penyanyi - Judul")
    };
    format!(
        "*{}{}*\nDurasi: {} • {}p\n{}",
        if info.artist.is_empty() {
            String::new()
        } else {
            format!("{} - ", info.artist)
        },
        info.title,
        stamp(info.duration),
        info.height,
        lyric_line
    )
}

fn caption_text(info: &JobResult) -> (String, String) {
    let raw = format!(
        "{}{}",
        if info.artist.is_empty() {
            String::new()
        } else {
            format!("{} - ", info.artist)
        },
        info.title
    );
    let mut name = String::new();
    let mut last_space = false;
    for c in raw.chars() {
        if matches!(
            c,
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r'
        ) {
            if !last_space {
                name.push(' ');
                last_space = true;
            }
        } else {
            name.push(c);
            last_space = false;
        }
    }
    let name: String = name.chars().take(80).collect();
    let mut caption = format!("*{name}*\n{} • {}p", stamp(info.duration), info.height);
    if info.lyrics_drift > 6.0 {
        caption.push_str("\nLirik mungkin kurang pas, atur pakai --offset=2 atau --offset=-2");
    }
    (name, caption)
}

pub fn run_lirikvid(ctx: &Ctx) -> Reply {
    let prefix = if ctx.prefix.is_empty() {
        "."
    } else {
        ctx.prefix.as_str()
    };
    let command = if ctx.command.is_empty() {
        "lirikvid"
    } else {
        ctx.command.as_str()
    };
    let cmd = format!("{prefix}{command}");
    let input = ctx.text.trim().to_string();
    let media = image_origin(ctx);
    let wrong_media = media.is_none()
        && (trigger_is(ctx, IncomingKind::Video, "video/")
            || quoted_is(ctx, QuotedKind::Video, "video/"));

    // `bg` / `bg reset|hapus|off`
    let lower = input
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let bg_reset = matches!(lower.as_str(), "bg reset" | "bg hapus" | "bg off");
    if lower == "bg" || bg_reset {
        if bg_reset {
            let _ = ctx.berkas().hapus(&bg_path(&ctx.sender));
            return Reply::text("Background tersimpan sudah dihapus.");
        }
        let Some(origin) = media else {
            return Reply::text(format!("Reply foto dengan {cmd} bg"));
        };
        let saved = (|| -> Result<(), String> {
            if ctx.sender.is_empty() {
                return Err("pengirim tidak dikenali".into());
            }
            let data = download(ctx, origin)?;
            if data.is_empty() {
                return Err("Background gagal diunduh".into());
            }
            if data.len() > BG_CAP {
                return Err("Background terlalu besar, maksimal 10MB".into());
            }
            oktz_lyric::scene::vid::validate_image_header(&data)
                .map_err(|e| format!("Background bukan gambar yang valid: {e}"))?;
            ctx.berkas().buat_folder("database/lirikvid")?;
            ctx.berkas().tulis(&bg_path(&ctx.sender), &data)
        })();
        return match saved {
            Ok(()) => Reply::text(format!(
                "Background disimpan. Sekarang tinggal {cmd} <artis - judul>"
            )),
            Err(e) => Reply::text(format!("Gagal simpan background: {e}")),
        };
    }

    let audio = audio_origin(ctx);
    let flags = parse_flags(&input);
    let mut effective_input = input.clone();
    if audio.is_none() && flags.query.is_empty() {
        if let Some(q) = &ctx.quoted {
            if let Some(link) = parse_youtube(&q.text) {
                // flag/query yang diketik user tetap ikut (--1080 dll)
                effective_input = format!("{} {}", link.url, input);
            }
        }
    }
    let flags = parse_flags(&effective_input);
    if audio.is_none() && flags.query.is_empty() {
        return Reply::text(usage(&cmd));
    }
    if wrong_media {
        return Reply::text("Background harus foto, bukan video.");
    }
    if ctx.sender.is_empty() {
        return Reply::text("Pengirim tidak dikenali, coba lagi ya.");
    }

    let key = format!("{}:{}", ctx.chat, ctx.sender);
    let ahead = INFLIGHT.load(Ordering::SeqCst);
    if ahead >= 4 {
        return Reply::text("Antrian video lirik lagi penuh, coba lagi nanti ya.");
    }
    {
        let mut set = RENDERING
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if set.contains(&key) {
            return Reply::text("Video kamu masih dirender.");
        }
        set.insert(key.clone());
    }
    INFLIGHT.fetch_add(1, Ordering::SeqCst);
    let _guard = RenderGuard { key };

    sweep_temp();
    let day = wib_day(now_ms());
    let limit = quota_limit(ctx.is_owner, ctx.roster.is_admin(&ctx.sender));
    let reservation = match reserve_quota(ctx, Template::Vid, &ctx.sender, &day, limit) {
        Ok(r) => r,
        Err(msg) => return Reply::text(msg),
    };
    let quota_guard = QuotaGuard {
        key: reservation.key,
        sender: reservation.sender.clone(),
        day: reservation.day.clone(),
        armed: std::cell::Cell::new(true),
    };
    let refund = |ctx: &Ctx| {
        quota_guard.armed.set(false);
        refund_from_fields(ctx, reservation.key, &reservation.sender, &reservation.day)
    };

    // Background + audio diunduh sebelum antrian, persis JS.
    let background: Option<Vec<u8>> = match media {
        Some(origin) => match download(ctx, origin) {
            Ok(data) if !data.is_empty() && data.len() <= BG_CAP => Some(data),
            Ok(data) if data.len() > BG_CAP => {
                return Reply::text(
                    "Gagal membuat video lirik: Background terlalu besar, maksimal 10MB",
                )
                .with_mutation(refund(ctx));
            }
            _ => {
                return Reply::text("Gagal membuat video lirik: Background gagal diunduh")
                    .with_mutation(refund(ctx));
            }
        },
        None => ctx
            .berkas()
            .baca(&bg_path(&ctx.sender))
            .ok()
            .filter(|d| !d.is_empty() && d.len() <= BG_CAP),
    };
    let audio_data: Option<Vec<u8>> = match audio {
        Some(origin) => match download(ctx, origin) {
            Ok(data) if !data.is_empty() && data.len() <= AUDIO_CAP => Some(data),
            Ok(data) if data.len() > AUDIO_CAP => {
                return Reply::text(
                    "Gagal membuat video lirik: Audio terlalu besar, maksimal 100MB",
                )
                .with_mutation(refund(ctx));
            }
            _ => {
                return Reply::text("Gagal membuat video lirik: Audio gagal diunduh")
                    .with_mutation(refund(ctx));
            }
        },
        None => None,
    };

    let seq = WORK_SEQ.fetch_add(1, Ordering::Relaxed);
    let work_dir: PathBuf = std::env::temp_dir().join(format!(
        "oktz-lyric-{}-{}-{}",
        std::process::id(),
        now_ms(),
        seq
    ));
    if let Err(e) = std::fs::create_dir_all(&work_dir) {
        return Reply::text(format!("Gagal membuat video lirik: create work dir: {e}"))
            .with_mutation(refund(ctx));
    }
    let _work_guard = WorkDirGuard(work_dir.clone());
    let fail = |ctx: &Ctx, msg: String| -> Reply {
        let _ = std::fs::remove_dir_all(&work_dir);
        let msg: String = msg.chars().take(500).collect();
        Reply::text(format!("Gagal membuat video lirik: {msg}")).with_mutation(refund(ctx))
    };
    let bg_file = match &background {
        Some(data) => {
            let p = work_dir.join("bg.img");
            if let Err(e) = std::fs::write(&p, data) {
                return fail(ctx, format!("tulis background: {e}"));
            }
            Some(p)
        }
        None => None,
    };
    let audio_file = match &audio_data {
        Some(data) => {
            let p = work_dir.join("audio.bin");
            if let Err(e) = std::fs::write(&p, data) {
                return fail(ctx, format!("tulis audio: {e}"));
            }
            Some(p)
        }
        None => None,
    };
    drop(background);
    drop(audio_data);
    oktz_core::purge_memory();

    let status = format!(
        "Sedang disiapkan...{}",
        if ahead > 0 {
            format!(" Antrian di depanmu: {ahead}.")
        } else {
            String::new()
        }
    );
    let mut sent_status = ctx.sock().kirim_ke(&ctx.chat, &status).is_ok();

    let Some(_job_guard) = acquire_job_lock(Duration::from_secs(5400)) else {
        return fail(
            ctx,
            "Masih ada video yang dirender, tunggu sebentar ya.".into(),
        );
    };

    let (width, height) = if flags.hd { (1920, 1080) } else { (1280, 720) };
    let spec = JobSpec {
        template: Template::Vid,
        song: effective_input.clone(),
        theme: String::new(),
        start: 0.0,
        end: 1.0,
        width,
        height,
        fps: 30,
        offset: flags.offset,
        seed: 0,
        custom: false,
        work_dir: work_dir.clone(),
        vid: Some(VidSpec {
            hd: flags.hd,
            no_lyrics: flags.no_lyrics,
            sender: ctx.push_name.clone(),
            audio: audio_file,
            background: bg_file,
        }),
    };

    let probe_req = JobRequest {
        mode: JobMode::Probe,
        spec: spec.clone(),
        images: Vec::new(),
    };
    let info = match execute_child_timeout(&probe_req, Duration::from_secs(900)) {
        Ok(r) => r,
        Err(e) => return fail(ctx, e),
    };
    let summary = summary_text(&info, &cmd, &flags.query, flags.no_lyrics);
    if sent_status {
        sent_status = ctx
            .sock()
            .kirim_ke(
                &ctx.chat,
                &format!("{summary}\n\nRender dimulai, lagu panjang bisa beberapa menit."),
            )
            .is_ok();
    }

    // Render di thread supaya progress bisa dilaporkan; JS mengedit satu
    // pesan, di sini pesan baru 25/50/75% (tidak ada API edit).
    let render_req = JobRequest {
        mode: JobMode::Render,
        spec,
        images: Vec::new(),
    };
    let progress_path = work_dir.join("progress.txt");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(execute_child_timeout(
            &render_req,
            Duration::from_secs(3600),
        ));
    });
    let mut shown = 0i64;
    let result = loop {
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(r) => break r,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if sent_status {
                    if let Ok(txt) = std::fs::read_to_string(&progress_path) {
                        if let Ok(pct) = txt.trim().parse::<i64>() {
                            let bucket = pct / 25 * 25;
                            if bucket > shown && bucket < 100 {
                                shown = bucket;
                                let _ = ctx
                                    .sock()
                                    .kirim_ke(&ctx.chat, &format!("{summary}\n\nRender {bucket}%"));
                            }
                        }
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                break Err("render berhenti tanpa hasil".to_string());
            }
        }
    };
    drop(_job_guard);
    let result = match result {
        Ok(r) => r,
        Err(e) => return fail(ctx, e),
    };
    let Some(out) = result.output.clone() else {
        return fail(ctx, "output kosong".into());
    };
    let size = result.size;
    let (name, caption) = caption_text(&result);
    let video = match read_output_and_delete(&work_dir, &out) {
        Ok(v) => v,
        Err(e) => {
            return Reply::text(format!("Gagal membuat video lirik: {e}"))
                .with_mutation(refund(ctx));
        }
    };
    let source = MediaSource::bytes(video).with_mimetype("video/mp4");
    let reply = if size > DOCUMENT_OVER {
        Reply::document(source, format!("{name}.mp4")).with_caption(caption)
    } else {
        Reply::video(source, caption)
    };
    quota_guard.armed.set(false);
    let store = quota_live_store(reservation.key).unwrap_or(reservation.store);
    reply.with_mutation(quota_mutation_store(reservation.key, store))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{IncomingMedia, MediaError, MediaFetch, MediaOrigin};
    use std::sync::Arc;

    #[derive(Debug)]
    struct FakeFetch(Vec<u8>);
    impl MediaFetch for FakeFetch {
        fn download(&self, _origin: MediaOrigin) -> Result<Vec<u8>, MediaError> {
            Ok(self.0.clone())
        }
    }

    fn png_1x1() -> Vec<u8> {
        // PNG 1x1 transparan
        vec![
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ]
    }

    #[test]
    fn usage_and_bg_save_reset() {
        let mut ctx = Ctx::default();
        ctx.prefix = ".".into();
        ctx.command = "lirikvid".into();
        ctx.sender = "6281@s.whatsapp.net".into();
        let r = run_lirikvid(&ctx);
        assert!(r.text_body().unwrap_or("").contains(".lirikvid Nadin"));

        ctx.text = "bg".into();
        let r = run_lirikvid(&ctx);
        assert_eq!(r.text_body(), Some("Reply foto dengan .lirikvid bg"));

        ctx.media = Some(IncomingMedia {
            kind: IncomingKind::Image,
            mimetype: Some("image/png".into()),
            file_name: None,
            caption: String::new(),
        });
        ctx.media_fetch = Arc::new(FakeFetch(png_1x1()));
        let r = run_lirikvid(&ctx);
        assert!(
            r.text_body().unwrap_or("").contains("Background disimpan"),
            "{:?}",
            r.text_body()
        );
        assert!(ctx.berkas().ada(&bg_path(&ctx.sender)));

        ctx.text = "bg reset".into();
        let r = run_lirikvid(&ctx);
        assert_eq!(r.text_body(), Some("Background tersimpan sudah dihapus."));
        assert!(!ctx.berkas().ada(&bg_path(&ctx.sender)));
    }

    #[test]
    fn summary_caption_like_js() {
        let info = JobResult {
            title: "Bertaut".into(),
            artist: "Nadin Amizah".into(),
            duration: 322.0,
            height: 720,
            has_lyrics: true,
            lyrics_drift: 9.0,
            ..Default::default()
        };
        let s = summary_text(&info, ".lirikvid", "x", false);
        assert_eq!(
            s,
            "*Nadin Amizah - Bertaut*\nDurasi: 5:22 • 720p\nLirik: ada"
        );
        let (name, caption) = caption_text(&info);
        assert_eq!(name, "Nadin Amizah - Bertaut");
        assert!(caption.contains("5:22 • 720p"));
        assert!(caption.contains("--offset=2"));
    }

    #[test]
    fn bg_key_stable_and_scoped() {
        assert_eq!(bg_path("a@s.whatsapp.net"), bg_path("a@s.whatsapp.net"));
        assert_ne!(bg_path("a@s.whatsapp.net"), bg_path("b@s.whatsapp.net"));
        assert!(bg_path("a").starts_with("database/lirikvid/"));
    }
}
