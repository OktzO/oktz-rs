//! Sound sticker (sticker + audio), port.

use oktz_plugin_api::{
    Ctx, EXIF_EMOJIS, HttpCall, IncomingKind, MediaSource, QuotedKind, Reply, StickerOpsi,
    gambar_ke_stiker_webp, plugin, tempel_metadata_stiker, video_ke_stiker_webp_durasi,
};

use crate::sticker::sticker::metadata;

const MAKS_ANIMASI: usize = 1_000_000;
const DURASI_ANIMASI: u32 = 25;
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36";

fn kartu_bantuan(prefix: &str) -> String {
    format!(
        "🔊 *sᴏᴜɴᴅ sᴛɪᴄᴋᴇʀ ᴍᴀᴋᴇʀ* 🎵\n\n\
         ✦ *Cara Penggunaan:*\n\
         • Kirim *foto / stiker / video* dengan caption `{prefix}sd <URL audio>`.\n\
         • Reply foto / stiker / video lalu ketik `{prefix}sd <URL audio>`.\n\
         • Kirim/reply *video* dengan caption `{prefix}sd` → audio dari videonya.\n\n\
         📌 *Contoh:*\n\
         `{prefix}sd https://cdn.example.com/sound.mp3`"
    )
}

/// Foto/video/stiker yang dikirim BERSAMA caption sama-sama jadi target,
/// seperti `const target = m.quoted || m` di versi awal.
fn kind_dari_media(kind: IncomingKind) -> QuotedKind {
    match kind {
        IncomingKind::Image => QuotedKind::Image,
        IncomingKind::Video => QuotedKind::Video,
        IncomingKind::Sticker => QuotedKind::Sticker,
        IncomingKind::Audio => QuotedKind::Audio,
        IncomingKind::Document => QuotedKind::Document,
    }
}

pub(crate) fn url_audio(teks: &str) -> Option<&str> {
    teks.split_whitespace().find_map(|k| {
        let mulai = k.find("https://").or_else(|| k.find("http://"))?;
        let url = k[mulai..].trim_matches(|c: char| {
            matches!(c, '`' | '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']')
        });
        (!url.is_empty()).then_some(url)
    })
}

/// `checkIsAnimatedWebp`: flag animasi VP8X atau chunk `ANIM`.
pub(crate) fn webp_beranimasi(data: &[u8]) -> bool {
    if data.len() < 30 {
        return false;
    }
    if &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        if &data[12..16] == b"VP8X" && data.len() > 20 && data[20] & 0x02 != 0 {
            return true;
        }
        if data.windows(4).any(|w| w == b"ANIM") {
            return true;
        }
    }
    false
}

/// Tangga `(kanvas, quality, fps, detik)` kompres sound sticker. Rung pertama
/// WAJIB 512 (kanvas penuh, sama seperti `.s`) supaya sticker tidak mengecil
/// tanpa perlu; rung berikutnya hanya dipakai kalau byte masih di atas
/// [`MAKS_ANIMASI`]. Enam rung awal menurunkan kanvas/kualitas dengan durasi
/// penuh; sisanya menurunkan durasi sampai pasti muat, seperti bot JS
/// (`duration -= 1` sampai WebP ≤ 1 MB). Tanpa ekor ini WebP 25 detik bisa
/// tetap 1,2 MB dan WA menolak download stiker animasi.
const TANGGA_WEBP: [(u32, u32, u32, u32); 12] = [
    (512, 60, 12, DURASI_ANIMASI),
    (512, 45, 12, DURASI_ANIMASI),
    (448, 45, 10, DURASI_ANIMASI),
    (384, 45, 10, DURASI_ANIMASI),
    (320, 40, 10, DURASI_ANIMASI),
    (256, 35, 8, DURASI_ANIMASI),
    (256, 35, 8, 18),
    (256, 30, 8, 12),
    (256, 30, 8, 8),
    (256, 25, 6, 5),
    (256, 25, 6, 3),
    (256, 20, 6, 1),
];

// ffmpeg 7 meng-encode WebP animasi tetapi tidak bisa mendekodenya
// ("image data not found"), jadi WebP animasi yang sudah jadi tidak boleh
// dikirim ulang ke ffmpeg. Video dikompres ulang dari sumber aslinya.
fn perlu_kompres_video(kind: &QuotedKind, animasi: bool) -> bool {
    animasi && matches!(kind, QuotedKind::Video)
}

fn filter_kompres(kanvas: u32, fps: u32) -> String {
    format!(
        "fps={fps},scale={kanvas}:{kanvas}:force_original_aspect_ratio=decrease,\
         pad={kanvas}:{kanvas}:(ow-iw)/2:(oh-ih)/2:color=0x00000000,setsar=1"
    )
}

/// Turunkan ukuran WebP animasi sampai di bawah [`MAKS_ANIMASI`] dengan encode
/// ulang dari video asli. Rung pertama yang muat dipakai.
fn kompres_video(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut galat = crate::common::i18n_tr("plugins.saudio.k2f2eea1e17");
    for (size, quality, fps, detik) in TANGGA_WEBP {
        let vf = filter_kompres(size, fps);
        match oktz_plugin_api::video_ke_stiker_webp_filter(data, &vf, quality, detik) {
            Ok(bytes) if !bytes.is_empty() && bytes.len() <= MAKS_ANIMASI => return Ok(bytes),
            Ok(bytes) if bytes.is_empty() => {
                galat = crate::common::i18n_tr("plugins.saudio.ke111c6dfaa")
            }
            Ok(bytes) => galat = format!("masih {} KB", bytes.len() / 1024),
            Err(e) => galat = e,
        }
    }
    Err(crate::common::i18n_tr_fill(
        "plugins.saudio.k2d42f12e9c",
        &[("p0", &format!("{}", galat))],
    ))
}

/// Pass-1 dan pass-2 encode Opus.
///
/// WA menolak sound sticker dari encode Opus mono single-pass
/// "Tidak bisa memutar suara sticker". Resep yang terbukti (whatsapp-sound-sticker):
/// encode stereo 64k dulu, baru turunkan ke mono 32k.
fn argumen_opus_pass1() -> Vec<&'static str> {
    vec![
        "-hide_banner",
        "-loglevel",
        "error",
        "-i",
        "pipe:0",
        "-vn",
        "-c:a",
        "libopus",
        "-b:a",
        "64k",
        "-f",
        "ogg",
        "pipe:1",
    ]
}

fn argumen_opus_pass2() -> Vec<&'static str> {
    vec![
        "-hide_banner",
        "-loglevel",
        "error",
        "-i",
        "pipe:0",
        "-c:a",
        "libopus",
        "-b:a",
        "32k",
        "-ac",
        "1",
        "-f",
        "ogg",
        "pipe:1",
    ]
}

pub(crate) fn ke_opus(data: &[u8]) -> Result<Vec<u8>, String> {
    let stereo = oktz_plugin_api::ffmpeg::jalankan_dengan_masukan(&argumen_opus_pass1(), data)
        .map_err(|e| {
            crate::common::i18n_tr_fill("plugins.saudio.kbb6d7d0005", &[("p0", &format!("{}", e))])
        })?;
    oktz_plugin_api::ffmpeg::jalankan_dengan_masukan(&argumen_opus_pass2(), &stereo).map_err(|e| {
        crate::common::i18n_tr_fill("plugins.saudio.kbb6d7d0005", &[("p0", &format!("{}", e))])
    })
}

pub(crate) fn unduh_audio(ctx: &Ctx, url: &str) -> Option<Vec<u8>> {
    let res = ctx
        .http
        .call(&HttpCall::get(url).header("User-Agent", USER_AGENT))
        .ok()?;
    if !(200..300).contains(&res.status) {
        return None;
    }
    let data = res.body.bytes();
    (!data.is_empty()).then(|| data.to_vec())
}

fn siapkan_stiker(ctx: &Ctx, data: &[u8], kind: &QuotedKind) -> Result<(Vec<u8>, bool), String> {
    let (webp, animasi) = match kind {
        QuotedKind::Video => (
            video_ke_stiker_webp_durasi(data, &[], DURASI_ANIMASI).or_else(|video| {
                gambar_ke_stiker_webp(data, &[]).map_err(|gambar| {
                    ctx.tr_fill(
                        "plugins.saudio.kf6e1f02183",
                        &[("p0", &video.to_string()), ("p1", &gambar.to_string())],
                    )
                })
            })?,
            true,
        ),
        QuotedKind::Image => (
            gambar_ke_stiker_webp(data, &[]).or_else(|gambar| {
                video_ke_stiker_webp_durasi(data, &[], DURASI_ANIMASI).map_err(|video| {
                    ctx.tr_fill(
                        "plugins.saudio.k97ca06d1bc",
                        &[("p0", &gambar.to_string()), ("p1", &video.to_string())],
                    )
                })
            })?,
            false,
        ),
        QuotedKind::Sticker => (data.to_vec(), false),
        _ => return Err(crate::common::i18n_tr("plugins.saudio.k42c9cfb3d2")),
    };
    let (packname, author) = metadata(ctx, None, None);
    let webp = tempel_metadata_stiker(&webp, &packname, &author, &EXIF_EMOJIS).unwrap_or(webp);
    let animasi = animasi || webp_beranimasi(&webp);
    if webp.len() > MAKS_ANIMASI && perlu_kompres_video(kind, animasi) {
        let kecil = kompres_video(data)?;
        let kecil =
            tempel_metadata_stiker(&kecil, &packname, &author, &EXIF_EMOJIS).unwrap_or(kecil);
        if kecil.len() > MAKS_ANIMASI {
            return Err(format!(
                "animasi masih terlalu besar ({} KB) setelah dikompres",
                kecil.len() / 1024
            ));
        }
        return Ok((kecil, animasi));
    }
    Ok((webp, animasi))
}

fn gagal(pesan: &str) -> Reply {
    Reply::text(crate::common::i18n_tr_fill(
        "plugins.saudio.kf9c721df4e",
        &[("p0", &format!("{}", pesan))],
    ))
    .with_reaction("❌")
}

#[plugin(
    name = "saudio",
    alias = ["soundsticker", "stikersuara", "sd"],
    category = "sticker",
    description = "Membuat sticker dengan audio (sound sticker)",
    usage = ".sd <url audio> atau .saudio <url audio> (kirim/reply foto, video, stiker)",
    example = ".sd https://cdn.example.com/sound.mp3",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false
)]
pub fn saudio(ctx: Ctx) -> Reply {
    let (kind, teks_target, dari_kutipan) = if let Some(q) = ctx.quoted() {
        (q.kind.clone(), q.text.clone(), true)
    } else if let Some(media) = ctx.media.as_ref() {
        (kind_dari_media(media.kind), media.caption.clone(), false)
    } else {
        return Reply::text(kartu_bantuan(&ctx.prefix));
    };

    if !matches!(
        kind,
        QuotedKind::Sticker | QuotedKind::Image | QuotedKind::Video
    ) {
        return Reply::text(
            "❌ Harap *kirim/reply* stiker (statis/bergerak), video, atau foto \
             yang ingin dipasangkan suara — dengan caption `.sd <URL audio>`!",
        );
    }

    let dari_video = matches!(kind, QuotedKind::Video);
    let url = match url_audio(&ctx.text).or_else(|| url_audio(&teks_target)) {
        Some(url) => Some(url.to_string()),
        None if dari_video => None,
        None => {
            return Reply::text(
                "❌ *URL audio belum ada*\n\n\
                 > Video: kirim/reply dengan caption `.sd` untuk memakai audio videonya.\n\
                 > Foto/stiker: kirim/reply dengan caption `.sd <URL audio>`.",
            );
        }
    };

    let unduh = if dari_kutipan {
        ctx.download_quoted_media()
    } else {
        ctx.download_media()
    };
    let Ok(raw) = unduh else {
        return gagal("Gagal mengunduh stiker/media target!");
    };
    if raw.is_empty() {
        return gagal("Gagal mengunduh stiker/media target!");
    }

    let (webp, animasi) = match siapkan_stiker(&ctx, &raw, &kind) {
        Ok(hasil) => hasil,
        Err(e) => {
            tracing::warn!(error = %e, kind = ?kind, "saudio: gagal menyiapkan WebP stiker");
            return gagal(&ctx.tr_fill("plugins.saudio.ke439773403", &[("p0", &e.to_string())]));
        }
    };

    let (audio, dari_url) = match url {
        Some(url) => match unduh_audio(&ctx, &url) {
            Some(audio) => (audio, true),
            None => return gagal("Gagal mengunduh file audio dari URL!"),
        },
        None => (raw, false),
    };
    let opus = match ke_opus(&audio) {
        Ok(opus) => opus,
        Err(e) if !dari_url => return gagal(&e),
        Err(_) => audio,
    };

    let opus = MediaSource::bytes(opus).with_mimetype("audio/ogg; codecs=opus");
    let opsi = StickerOpsi::gambar()
        .with_audio(opus)
        .with_animated(animasi);
    Reply::sticker_opsi(MediaSource::bytes(webp).with_mimetype("image/webp"), opsi)
        .with_reaction("✅")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_diambil_dari_teks_apa_adanya() {
        assert_eq!(
            url_audio("https://cdn.example.com/sound.mp3"),
            Some("https://cdn.example.com/sound.mp3")
        );
        assert_eq!(
            url_audio("sd https://cdn.example.com/s.mp3 extra"),
            Some("https://cdn.example.com/s.mp3")
        );
        assert_eq!(
            url_audio("pakai `https://cdn.example.com/s.mp3` ya"),
            Some("https://cdn.example.com/s.mp3")
        );
        assert_eq!(
            url_audio("(https://cdn.example.com/s.mp3)"),
            Some("https://cdn.example.com/s.mp3")
        );
        assert_eq!(url_audio("bukan-url"), None);
    }

    #[test]
    fn media_pemicu_dipetakan_ke_kind_yang_benar() {
        assert_eq!(kind_dari_media(IncomingKind::Image), QuotedKind::Image);
        assert_eq!(kind_dari_media(IncomingKind::Video), QuotedKind::Video);
        assert_eq!(kind_dari_media(IncomingKind::Sticker), QuotedKind::Sticker);
    }

    #[test]
    fn animasi_terdeteksi_dari_flag_vp8x_dan_chunk_anim() {
        let mut vp8x = vec![0u8; 40];
        vp8x[0..4].copy_from_slice(b"RIFF");
        vp8x[8..12].copy_from_slice(b"WEBP");
        vp8x[12..16].copy_from_slice(b"VP8X");
        vp8x[20] = 0x02;
        assert!(webp_beranimasi(&vp8x));

        let mut anim = vec![0u8; 40];
        anim[0..4].copy_from_slice(b"RIFF");
        anim[8..12].copy_from_slice(b"WEBP");
        anim[20..24].copy_from_slice(b"ANIM");
        assert!(webp_beranimasi(&anim));

        assert!(!webp_beranimasi(&vp8x[..20]));
        vp8x[20] = 0;
        assert!(!webp_beranimasi(&vp8x));
    }

    /// WA menolak sound sticker dari Opus mono single-pass ("Tidak bisa memutar
    /// suara sticker"). Encode wajib dua pass: stereo 64k lalu mono 32k.
    #[test]
    fn opus_encode_dua_pass_stereo_lalu_mono() {
        let pass1 = argumen_opus_pass1();
        assert!(pass1.contains(&"-vn"), "pass-1 buang video track");
        assert!(pass1.contains(&"64k"), "pass-1 stereo 64k");
        assert!(!pass1.contains(&"-ac"), "pass-1 JANGAN paksa mono");

        let pass2 = argumen_opus_pass2();
        let idx = pass2
            .iter()
            .position(|a| *a == "-ac")
            .expect("pass-2 harus set -ac");
        assert_eq!(pass2[idx + 1], "1", "pass-2 mono");
        assert!(pass2.contains(&"32k"), "pass-2 32k");
    }

    /// Regresi: dulu kompres langsung ke kanvas 384 sehingga sticker `.sd`
    /// tampak lebih kecil dari `.s`. Rung pertama harus 512.
    #[test]
    fn kompres_mulai_dari_kanvas_512() {
        assert_eq!(TANGGA_WEBP[0].0, 512, "rung pertama wajib 512");
        for (size, quality, fps, _) in TANGGA_WEBP {
            assert!(size <= 512, "rung tidak boleh > 512: {size}");
            assert!(quality > 0 && fps > 0);
        }
    }

    #[test]
    fn kompres_punya_tangga_penyusut_durasi() {
        assert_eq!(
            TANGGA_WEBP[0].3, DURASI_ANIMASI,
            "rung pertama tetap 25 detik"
        );
        let mut sebelumnya = u32::MAX;
        for (_, _, _, detik) in TANGGA_WEBP {
            assert!(detik > 0);
            assert!(detik <= sebelumnya, "durasi tangga harus menurun");
            sebelumnya = detik;
        }
        let terakhir = TANGGA_WEBP.last().expect("tangga tidak kosong");
        assert!(
            terakhir.3 <= 2 && terakhir.0 <= 256,
            "rung terakhir harus cukup kecil untuk menjamin WebP < 1 MB"
        );
    }

    #[test]
    fn webp_animasi_dari_video_dikompres_ulang_dari_sumber_video() {
        assert!(perlu_kompres_video(&QuotedKind::Video, true));
    }

    #[test]
    fn webp_animasi_dari_stiker_tidak_dikompres_ulang_dengan_ffmpeg() {
        assert!(!perlu_kompres_video(&QuotedKind::Sticker, true));
        assert!(!perlu_kompres_video(&QuotedKind::Image, true));
    }

    #[test]
    fn video_statis_tidak_perlu_kompres_ulang() {
        assert!(!perlu_kompres_video(&QuotedKind::Video, false));
    }

    #[test]
    fn filter_kompres_memakai_kanvas_dan_fps_dari_tangga() {
        assert_eq!(
            filter_kompres(256, 8),
            "fps=8,scale=256:256:force_original_aspect_ratio=decrease,\
             pad=256:256:(ow-iw)/2:(oh-ih)/2:color=0x00000000,setsar=1"
        );
    }
}
