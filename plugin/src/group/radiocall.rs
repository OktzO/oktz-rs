//! Radio voice chat WhatsApp: putar audio di voice chat grup.
//!
//! Padanan Rust dari plugin JS `radiocall`: auto-join voice chat grup,
//! streaming audio lewat media call whatsapp-rust, dan kontrol
//! `join`/`stop`/`log`.

use oktz_plugin_api::{Ctx, Reply, ffmpeg, plugin};

use crate::search::play::cari_audio;

const MAX_AUDIO_BYTES: usize = 40 * 1024 * 1024;

fn gagal(ctx: &Ctx, err: &str) -> Reply {
    let _ = ctx.sock().catat_voice_chat(&format!("play gagal {err}"));
    Reply::text(format!(
        "❌ Radiocall gagal: {err}\nCek {}{} log",
        ctx.prefix, ctx.command
    ))
}

fn status_text(ctx: &Ctx, title: Option<&str>) -> String {
    let judul = match title {
        Some(t) if !t.is_empty() => format!(": {t}"),
        _ => String::new(),
    };
    format!(
        "📻 Radiocall lagi jalan sayang{judul}, ganti lagu pakai {}{} <judul>, matiin pakai {}{} stop",
        ctx.prefix, ctx.command, ctx.prefix, ctx.command
    )
}

fn play(ctx: &Ctx, query: &str) -> Reply {
    let _ = ctx
        .sock()
        .kirim_ke(&ctx.chat, &format!("Mencari \"{query}\"..."));
    let (video, data, _mime) = match cari_audio(ctx, query) {
        Ok(hasil) => hasil,
        Err(()) => return gagal(ctx, "Scraper tidak mengembalikan link unduhan."),
    };
    if data.len() > MAX_AUDIO_BYTES {
        return gagal(ctx, "Ukuran audio melebihi batas 40 MB.");
    }
    if data.is_empty() {
        return gagal(ctx, "Audio kosong.");
    }
    let pcm = match ffmpeg::jalankan_dengan_masukan(
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            "pipe:0",
            "-f",
            "s16le",
            "-ac",
            "1",
            "-ar",
            "16000",
            "pipe:1",
        ],
        &data,
    ) {
        Ok(bytes) => bytes,
        Err(e) => return gagal(ctx, &format!("ffmpeg: {e}")),
    };
    if pcm.len() < 2 {
        return gagal(ctx, "Hasil konversi audio kosong.");
    }
    let samples: Vec<i16> = pcm
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    // Buffer MP3 + PCM mentah sudah tidak dipakai; lepas sekarang juga supaya
    // RAM puncak tidak ikut tertahan selama voice chat berjalan.
    drop(data);
    drop(pcm);
    let judul = if video.title.trim().is_empty() {
        query.to_string()
    } else {
        video.title.clone()
    };
    let _ = ctx.sock().kirim_ke(
        &ctx.chat,
        &format!("Audio siap: {judul}\nMenunggu voice chat aktif, join dari banner atau panggilan grup ya sayang"),
    );
    if let Err(e) = ctx.sock().putar_voice_chat(&ctx.chat, samples, &judul) {
        return gagal(ctx, &e.to_string());
    }
    let _ = ctx
        .sock()
        .catat_voice_chat(&format!("play {} {judul}", ctx.chat));
    Reply::text(format!("📻 Memutar di voice chat: {judul}"))
}

#[plugin(
    name = "radiocall",
    alias = ["voicechat", "vc"],
    category = "group",
    description = "Radio voice chat di grup",
    usage = ".radiocall <judul>",
    example = ".radiocall komang",
    cooldown = 5,
    energi = 0,
    is_group = true,
    is_private = false,
    is_owner = false,
    is_premium = true
)]
pub fn radiocall(ctx: Ctx) -> Reply {
    if !ctx.is_group {
        return Reply::text("❌ Radiocall cuma bisa di grup sayang");
    }
    let query = ctx.text.trim().to_string();
    let sub = query.to_lowercase();

    if sub == "log" {
        let body = ctx.sock().log_voice_chat().unwrap_or_default();
        if body.trim().is_empty() {
            return Reply::text("Log kosong");
        }
        return Reply::text(format!("📻 *RADIOCALL LOG*\n{body}"));
    }
    if sub == "stop" || sub == "off" {
        return match ctx.sock().hentikan_voice_chat(&ctx.chat) {
            Ok(true) => Reply::text("📻 Radiocall dimatikan sayang"),
            Ok(false) => Reply::text("📻 Auto-join radiocall dimatikan sayang"),
            Err(e) => gagal(&ctx, &e.to_string()),
        };
    }
    if sub == "join" || sub == "on" {
        if let Err(e) = ctx.sock().auto_join_voice_chat(&ctx.chat, true) {
            return gagal(&ctx, &e.to_string());
        }
        return Reply::text(
            "📻 Auto-join radiocall ON sayang, mulai voice chat swipe terus ping bot dari dalam ya",
        );
    }

    let existing = match ctx.sock().status_voice_chat(&ctx.chat) {
        Ok(v) => v,
        Err(e) => return gagal(&ctx, &e.to_string()),
    };
    if let Some(title) = existing {
        if query.is_empty() {
            return Reply::text(status_text(&ctx, Some(&title)));
        }
        return play(&ctx, &query);
    }

    let target = ctx
        .mentioned
        .first()
        .cloned()
        .unwrap_or_else(|| ctx.sender.clone());
    if let Err(e) = ctx.sock().mulai_voice_chat(&ctx.chat, &target) {
        let pesan = e.to_string();
        if pesan.contains("411") {
            return Reply::text(format!(
                "❌ Radiocall gagal: voice chat grup masih aktif.\nTunggu voice chat lama selesai atau keluar dulu, lalu coba lagi. Cek {}{} log",
                ctx.prefix, ctx.command
            ));
        }
        return Reply::text(format!(
            "❌ Radiocall gagal: {pesan}\nCek {}{} log",
            ctx.prefix, ctx.command
        ));
    }
    if query.is_empty() {
        return Reply::text(
            "📻 Voice chat dimulai sayang, join dari banner voice chat atau panggilan grup ya",
        );
    }
    play(&ctx, &query)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_menampilkan_judul_bila_ada() {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "radiocall".into(),
            ..Default::default()
        };
        assert!(status_text(&ctx, Some("Komang")).contains(": Komang"));
        assert!(!status_text(&ctx, None).contains(": ,"));
    }

    #[test]
    fn registrasi_plugin() {
        let p = oktz_plugin_api::find("radiocall").unwrap();
        assert_eq!(p.meta.alias, ["voicechat", "vc"]);
        assert_eq!(p.meta.category, "group");
        assert!(p.meta.is_group && !p.meta.is_private && !p.meta.is_owner && p.meta.is_premium);
    }
}
