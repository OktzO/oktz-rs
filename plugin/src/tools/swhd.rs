//! Port `plugins/tools/swhd.js`: kirim media/link sebagai HD tanpa kompres
//! WhatsApp.
//!
//! `Keterbatasan:` ffprobe tidak ikut dirilis, jadi info hanya ukuran + durasi
//! (`ffmpeg::durasi_dari_masukan`), tanpa resolusi/codec/bitrate. Link http(s)
//! diteruskan ke pipeline sebagai `MediaSource::Url` (batas 100 MB) supaya
//! tidak kena batas body `HttpGet` 25 MB; remux `+faststart` hanya untuk media
//! yang diunduh dari pesan (reply/caption), karena byte link tidak pernah masuk
//! plugin. Kalau kirim-sebagai-video gagal di tahap upload, pipeline tidak
//! menyediakan fallback dokumen seperti `try/catch` JS.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use oktz_plugin_api::berkas::Berkas;
use oktz_plugin_api::ffmpeg;
use oktz_plugin_api::{Ctx, HttpCall, HttpMethod, IncomingKind, MediaSource, Reply, plugin};

const TEMP: &str = "temp";
const VIDEO_DOC_UKURAN: u64 = 60 * 1024 * 1024;
const VIDEO_DOC_DETIK: f64 = 600.0;
const GAMBAR_MAX: u64 = 16 * 1024 * 1024;
const AUDIO_MAX: u64 = 16 * 1024 * 1024;

static SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Jenis {
    Video,
    Gambar,
    Audio,
    Dokumen,
}

fn jenis_dari_mime(mime: &str) -> Jenis {
    if mime.starts_with("video/") {
        Jenis::Video
    } else if mime.starts_with("image/") {
        Jenis::Gambar
    } else if mime.starts_with("audio/") {
        Jenis::Audio
    } else {
        Jenis::Dokumen
    }
}

fn ext_dari_mime(mime: &str) -> &'static str {
    match mime {
        "video/mp4" => ".mp4",
        "video/quicktime" => ".mov",
        "video/x-matroska" => ".mkv",
        "video/webm" => ".webm",
        "video/x-msvideo" => ".avi",
        "image/jpeg" => ".jpg",
        "image/png" => ".png",
        "image/webp" => ".webp",
        "image/gif" => ".gif",
        "audio/mpeg" => ".mp3",
        "audio/ogg" => ".ogg",
        "audio/mp4" => ".m4a",
        "audio/wav" => ".wav",
        "application/pdf" => ".pdf",
        _ => "",
    }
}

fn mime_dari_nama(nama: &str) -> Option<&'static str> {
    let ext = nama.rsplit_once('.')?.1;
    Some(match ext.to_ascii_lowercase().as_str() {
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        _ => return None,
    })
}

fn mime_bawaan_quoted(kind: &oktz_plugin_api::QuotedKind) -> &'static str {
    match kind {
        oktz_plugin_api::QuotedKind::Video => "video/mp4",
        oktz_plugin_api::QuotedKind::Image => "image/jpeg",
        oktz_plugin_api::QuotedKind::Audio => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

fn mime_bawaan_incoming(kind: &IncomingKind) -> &'static str {
    match kind {
        IncomingKind::Video => "video/mp4",
        IncomingKind::Image => "image/jpeg",
        IncomingKind::Audio => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

fn format_bytes(b: u64) -> String {
    if b < 1024 {
        format!("{b} B")
    } else if b < 1024 * 1024 {
        format!("{:.2} KB", b as f64 / 1024.0)
    } else if b < 1024 * 1024 * 1024 {
        format!("{:.2} MB", b as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", b as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

fn format_durasi(detik: f64) -> String {
    let s = detik.floor().max(0.0) as u64;
    let (h, m, x) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}j {m}m {x}s")
    } else if m > 0 {
        format!("{m}m {x}s")
    } else {
        format!("{x}s")
    }
}

fn info_caption(ukuran: u64, durasi: Option<f64>) -> String {
    let mut baris = vec![format!("📦 *Size:* {}", format_bytes(ukuran))];
    if let Some(d) = durasi.filter(|d| *d > 0.0) {
        baris.push(format!("⏱️ *Durasi:* {}", format_durasi(d)));
    }
    baris.join("\n")
}

fn gabung_caption(caption: &str, info: &str) -> String {
    if caption.is_empty() {
        info.to_string()
    } else {
        format!("{caption}\n\n{info}")
    }
}

fn pisah_flag_doc(teks: &str) -> (String, bool) {
    let mut doc = false;
    let sisa: Vec<&str> = teks
        .split_whitespace()
        .filter(|kata| {
            if kata.eq_ignore_ascii_case("--doc") {
                doc = true;
                false
            } else {
                true
            }
        })
        .collect();
    (sisa.join(" "), doc)
}

fn is_url(s: &str) -> bool {
    let k = s.to_ascii_lowercase();
    k.starts_with("http://") || k.starts_with("https://")
}

fn nama_dari_url(url: &str) -> String {
    let tanpa_query = url.split(['?', '#']).next().unwrap_or(url);
    let nama = tanpa_query
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or("file");
    nama.to_string()
}

fn nama_dari_disposisi(nilai: &str) -> Option<String> {
    let idx = nilai.find("filename")?;
    let sesudah = &nilai[idx + "filename".len()..];
    let sesudah = sesudah.trim_start_matches('*').trim_start_matches('=');
    let sesudah = sesudah
        .trim_start_matches("UTF-8''")
        .trim_start_matches('"');
    let nama = sesudah.split(['"', ';']).next()?.trim();
    (!nama.is_empty()).then(|| nama.to_string())
}

struct Kepala {
    mime: String,
    ukuran: u64,
    nama: Option<String>,
}

fn kepala_url(ctx: &Ctx, url: &str) -> Kepala {
    let tanpa_kepala = || Kepala {
        mime: String::new(),
        ukuran: 0,
        nama: None,
    };
    let Ok(res) = ctx.http.call(
        &HttpCall::new(HttpMethod::Head, url)
            .terima_semua_status()
            .with_timeout(20_000),
    ) else {
        return tanpa_kepala();
    };
    let header = |kunci: &str| {
        res.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(kunci))
            .map(|(_, v)| v.as_str())
    };
    Kepala {
        mime: header("content-type")
            .map(|v| v.split(';').next().unwrap_or(v).trim().to_ascii_lowercase())
            .unwrap_or_default(),
        ukuran: header("content-length")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0),
        nama: header("content-disposition").and_then(nama_dari_disposisi),
    }
}

fn jalur_temp(ext: &str) -> String {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{TEMP}/swhd_{ts}_{}_{seq}{ext}", std::process::id())
}

fn ffmpeg_ke_berkas(berkas: &dyn Berkas, data: &[u8], transcode: bool) -> Result<Vec<u8>, String> {
    let masuk = jalur_temp(".bin");
    let keluar = jalur_temp(".mp4");
    berkas.buat_folder(TEMP)?;
    berkas.tulis(&masuk, data)?;

    let hasil = if transcode {
        ffmpeg::jalankan_ke_berkas_dengan_batas(
            &[
                "-y",
                "-i",
                &masuk,
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "20",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-movflags",
                "+faststart",
                &keluar,
            ],
            Duration::from_secs(600),
        )
    } else {
        ffmpeg::jalankan_ke_berkas_dengan_batas(
            &[
                "-y",
                "-i",
                &masuk,
                "-c",
                "copy",
                "-movflags",
                "+faststart",
                &keluar,
            ],
            Duration::from_secs(300),
        )
    };

    let data_keluar = hasil.and_then(|()| berkas.baca(&keluar));
    let _ = berkas.hapus(&masuk);
    let _ = berkas.hapus(&keluar);
    data_keluar
}

fn balas(
    jenis: Jenis,
    sumber: MediaSource,
    caption: String,
    nama: String,
    ukuran: u64,
    durasi: Option<f64>,
    paksa_doc: bool,
) -> Reply {
    let info = info_caption(ukuran, durasi);
    let teks = gabung_caption(&caption, &info);
    match jenis {
        Jenis::Video => {
            let berat = ukuran > VIDEO_DOC_UKURAN || durasi.is_some_and(|d| d > VIDEO_DOC_DETIK);
            if paksa_doc || berat {
                Reply::document(sumber, nama).with_caption(teks)
            } else {
                Reply::video(sumber, teks)
            }
        }
        Jenis::Gambar => {
            if paksa_doc || ukuran > GAMBAR_MAX {
                Reply::document(sumber, nama).with_caption(teks)
            } else {
                Reply::image(sumber, teks)
            }
        }
        Jenis::Audio => {
            if paksa_doc || ukuran > AUDIO_MAX {
                Reply::document(sumber, nama).with_caption(teks)
            } else {
                let audio = Reply::audio(sumber);
                if teks.is_empty() {
                    audio
                } else {
                    Reply::sequence(vec![audio, Reply::text(teks)])
                }
            }
        }
        Jenis::Dokumen => Reply::document(sumber, nama).with_caption(teks),
    }
}

pub(crate) fn help(prefix: &str, command: &str) -> String {
    format!(
        "⚠️ *Format Salah*\n\n\
         📌 *Cara Pakai:*\n\
         1. Reply/kirim media → `{prefix}{command} [caption]`\n\
         2. Pakai link → `{prefix}{command} <url> [caption]`\n\n\
         💡 *Tips Anti-Kompres:*\n\
         Upload dulu ke catbox.moe / litterbox / tmpfiles → copy link → kirim ke bot.\n\
         File bakal dikirim balik tanpa kompresi berlebih.\n\n\
         ⚙️ *Flag:*\n\
         • `--doc` di caption → kirim sebagai dokumen (0% kompresi, file asli)\n\n\
         📎 *Contoh:*\n\
         `{prefix}{command} https://files.catbox.moe/abc.mp4`\n\
         `{prefix}{command} https://files.catbox.moe/abc.mp4 --doc`"
    )
}

fn gagal(pesan: &str) -> Reply {
    let kecil = pesan.to_ascii_lowercase();
    let disk_penuh = kecil.contains("enospc") || kecil.contains("no space left");
    let detail = if disk_penuh {
        "Storage server penuh (ENOSPC). Owner perlu bersihin disk.".to_string()
    } else {
        pesan.to_string()
    };
    Reply::text(format!("❌ *Gagal convert (SWHD)*\n\n> {detail}")).with_reaction("❌")
}

#[plugin(
    name = "swhd",
    alias = ["antikompres"],
    category = "tools",
    description = "Convert media/link ke HD anti-buffering tanpa kompresi WhatsApp",
    usage = ".swhd [link / reply media] [caption] [--doc]",
    example = ".swhd https://catbox.moe/example.mp4 --doc",
    cooldown = 10,
    energi = 10,
    is_owner = false,
    is_premium = false,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn swhd(ctx: Ctx) -> Reply {
    let teks = ctx.text.trim();
    let token_pertama = teks.split_whitespace().next().unwrap_or("");
    let ada_url = is_url(token_pertama);

    if !ctx.is_media() && !ctx.quoted().is_some_and(|q| q.is_media()) && !ada_url {
        return Reply::text(help(&ctx.prefix, &ctx.command));
    }

    if ada_url {
        let sisa = teks[token_pertama.len()..].trim();
        let (caption, paksa_doc) = pisah_flag_doc(sisa);
        let kepala = kepala_url(&ctx, token_pertama);
        let nama = kepala.nama.unwrap_or_else(|| nama_dari_url(token_pertama));
        let mime = if kepala.mime.is_empty() || kepala.mime.contains("octet-stream") {
            mime_dari_nama(&nama)
                .unwrap_or("application/octet-stream")
                .to_string()
        } else {
            kepala.mime
        };
        return balas(
            jenis_dari_mime(&mime),
            MediaSource::url(token_pertama).with_mimetype(&mime),
            caption,
            nama,
            kepala.ukuran,
            None,
            paksa_doc,
        )
        .with_reaction("✅");
    }

    let sumber = ctx
        .quoted()
        .filter(|q| q.is_media())
        .map(|q| {
            (
                true,
                mime_bawaan_quoted(&q.kind),
                q.mimetype.clone(),
                q.file_name.clone(),
            )
        })
        .or_else(|| {
            ctx.media.as_ref().map(|m| {
                (
                    false,
                    mime_bawaan_incoming(&m.kind),
                    m.mimetype.clone(),
                    m.file_name.clone(),
                )
            })
        });
    let Some((dari_quoted, mime_bawaan, mime_awal, nama_awal)) = sumber else {
        return Reply::text(help(&ctx.prefix, &ctx.command));
    };

    let (caption, paksa_doc) = pisah_flag_doc(teks);
    let unduhan = if dari_quoted {
        ctx.download_quoted_media()
    } else {
        ctx.download_media()
    };
    let Ok(data) = unduhan else {
        return gagal("Gagal mengambil buffer media.");
    };
    if data.is_empty() {
        return gagal("File kosong / gagal diunduh.");
    }

    let mime = match mime_awal.filter(|m| !m.trim().is_empty()) {
        Some(m) => m.to_ascii_lowercase(),
        None => nama_awal
            .as_deref()
            .and_then(mime_dari_nama)
            .map(str::to_string)
            .unwrap_or_else(|| mime_bawaan.to_string()),
    };
    let jenis = jenis_dari_mime(&mime);
    let ext = ext_dari_mime(&mime);
    let nama = nama_awal
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| match jenis {
            Jenis::Video => format!("video_{}{ext}", timestamp_id()),
            Jenis::Gambar => format!("image_{}{ext}", timestamp_id()),
            Jenis::Audio => format!("audio_{}{ext}", timestamp_id()),
            Jenis::Dokumen => format!("file_{}{ext}", timestamp_id()),
        });

    match jenis {
        Jenis::Video => {
            let mp4 = mime.contains("mp4");
            let hasil = match ffmpeg_ke_berkas(ctx.berkas.as_ref(), &data, !mp4) {
                Ok(v) => v,
                Err(_) if mp4 => data.clone(),
                Err(e) => return gagal(&e),
            };
            let durasi = ffmpeg::durasi_dari_masukan(&hasil);
            let ukuran = hasil.len() as u64;
            balas(
                jenis,
                MediaSource::bytes(hasil).with_mimetype(&mime),
                caption,
                nama,
                ukuran,
                durasi,
                paksa_doc,
            )
            .with_reaction("✅")
        }
        _ => {
            let ukuran = data.len() as u64;
            balas(
                jenis,
                MediaSource::bytes(data).with_mimetype(&mime),
                caption,
                nama,
                ukuran,
                None,
                paksa_doc,
            )
            .with_reaction("✅")
        }
    }
}

fn timestamp_id() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_doc_dipisah_dari_caption() {
        assert_eq!(
            pisah_flag_doc("halo --doc dunia"),
            ("halo dunia".to_string(), true)
        );
        assert_eq!(pisah_flag_doc("--DOC"), (String::new(), true));
        assert_eq!(
            pisah_flag_doc("tanpa flag"),
            ("tanpa flag".to_string(), false)
        );
        assert_eq!(
            pisah_flag_doc("bukan--doc-flag"),
            ("bukan--doc-flag".to_string(), false)
        );
    }

    #[test]
    fn mime_dan_ext_bolak_balik() {
        for nama in ["a.mp4", "A.MOV", "x.MKV", "b.webm", "c.avi"] {
            let mime = mime_dari_nama(nama).expect(nama);
            assert!(mime.starts_with("video/"), "{nama}");
        }
        assert_eq!(mime_dari_nama("a.JPEG"), Some("image/jpeg"));
        assert_eq!(ext_dari_mime("video/quicktime"), ".mov");
        assert_eq!(ext_dari_mime("application/zip"), "");
        assert_eq!(mime_dari_nama("tanpa_ext"), None);
    }

    #[test]
    fn batas_dokumen_video() {
        let sumber = || MediaSource::bytes(b"x".to_vec());
        let kecil = balas(
            Jenis::Video,
            sumber(),
            String::new(),
            "video.mp4".into(),
            1024,
            Some(12.0),
            false,
        );
        assert!(matches!(kecil, Reply::Video { .. }));

        let berat = balas(
            Jenis::Video,
            sumber(),
            String::new(),
            "video.mp4".into(),
            VIDEO_DOC_UKURAN + 1,
            None,
            false,
        );
        assert!(matches!(berat, Reply::Document { .. }));

        let panjang = balas(
            Jenis::Video,
            sumber(),
            String::new(),
            "video.mp4".into(),
            1024,
            Some(VIDEO_DOC_DETIK + 1.0),
            false,
        );
        assert!(matches!(panjang, Reply::Document { .. }));
    }

    #[test]
    fn caption_info_mengikuti_ukuran_dan_durasi() {
        assert_eq!(
            gabung_caption("", &info_caption(2048, Some(65.0))),
            "📦 *Size:* 2.00 KB\n⏱️ *Durasi:* 1m 5s"
        );
        assert_eq!(
            gabung_caption("halo", &info_caption(1024, None)),
            "halo\n\n📦 *Size:* 1.00 KB"
        );
    }

    #[test]
    fn nama_dari_url_dan_disposisi() {
        assert_eq!(nama_dari_url("https://x/a.mp4?sig=1#t"), "a.mp4");
        assert_eq!(nama_dari_url("https://x/"), "file");
        assert_eq!(
            nama_dari_disposisi("attachment; filename=\"abc.mp4\""),
            Some("abc.mp4".to_string())
        );
        assert_eq!(
            nama_dari_disposisi("attachment; filename*=UTF-8''abc.mp4"),
            Some("abc.mp4".to_string())
        );
        assert_eq!(nama_dari_disposisi("inline"), None);
    }
}
