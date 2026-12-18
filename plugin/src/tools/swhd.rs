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
    let mut baris = vec![crate::common::i18n_tr_fill(
        "plugins.swhd.k15ab423891",
        &[("p0", &format!("{}", format_bytes(ukuran)))],
    )];
    if let Some(d) = durasi.filter(|d| *d > 0.0) {
        baris.push(crate::common::i18n_tr_fill(
            "plugins.swhd.ka7d81f4190",
            &[("p0", &format!("{}", format_durasi(d)))],
        ));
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

/// Bentuk isi berkas dari magic number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bentuk {
    Gambar,
    Video,
    Audio,
    Dokumen,
}

/// `(mimetype, bentuk)` kalau isinya dikenali. Dipakai untuk mengoreksi
/// mimetype pesan yang kosong/salah: mengirim HTML sebagai "video" membuat
/// media terkirim tetapi tidak pernah bisa diunduh/dibuka penerima.
fn sniff_media(data: &[u8]) -> Option<(&'static str, Bentuk)> {
    if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some(("image/png", Bentuk::Gambar))
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("image/jpeg", Bentuk::Gambar))
    } else if data.len() > 11 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some(("image/webp", Bentuk::Gambar))
    } else if data.starts_with(b"GIF8") {
        Some(("image/gif", Bentuk::Gambar))
    } else if data.len() > 11 && &data[4..8] == b"ftyp" {
        Some(("video/mp4", Bentuk::Video))
    } else if data.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        Some(("video/webm", Bentuk::Video))
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"AVI ") {
        Some(("video/x-msvideo", Bentuk::Video))
    } else if data.starts_with(b"OggS") {
        Some(("audio/ogg", Bentuk::Audio))
    } else if data.starts_with(b"ID3") || data.starts_with(&[0xFF, 0xFB]) {
        Some(("audio/mpeg", Bentuk::Audio))
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE") {
        Some(("audio/wav", Bentuk::Audio))
    } else if data.starts_with(b"%PDF") {
        Some(("application/pdf", Bentuk::Dokumen))
    } else {
        None
    }
}

fn jenis_dari_bentuk(b: Bentuk) -> Jenis {
    match b {
        Bentuk::Gambar => Jenis::Gambar,
        Bentuk::Video => Jenis::Video,
        Bentuk::Audio => Jenis::Audio,
        Bentuk::Dokumen => Jenis::Dokumen,
    }
}

/// Isi yang jelas halaman/teks (HTML, XML, JSON) tidak layak dikirim sebagai
/// media: pesan sampai tetapi penerima tidak bisa mengunduh/membukanya.
fn tampak_teks(data: &[u8]) -> bool {
    let awal = data
        .iter()
        .skip_while(|b| b.is_ascii_whitespace())
        .take(64)
        .copied()
        .collect::<Vec<u8>>();
    let kecil = awal
        .iter()
        .map(|b| b.to_ascii_lowercase())
        .collect::<Vec<u8>>();
    kecil.starts_with(b"<!doctype")
        || kecil.starts_with(b"<html")
        || kecil.starts_with(b"<?xml")
        || kecil.starts_with(b"{\"")
        || kecil.starts_with(b"[{")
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
        crate::common::i18n_tr("plugins.swhd.kf90a8f2544")
    } else {
        pesan.to_string()
    };
    Reply::text(crate::common::i18n_tr_fill(
        "plugins.swhd.kc4d70a5935",
        &[("p0", &format!("{}", detail))],
    ))
    .with_reaction("❌")
}

fn gagal_link() -> Reply {
    Reply::text(
        "❌ *Link bukan media langsung*\n\n\
         > Link itu mengembalikan halaman/teks, bukan video atau gambar.\n\
         > Pakai URL file langsung (mis. catbox.moe) atau kirim medianya langsung.",
    )
    .with_reaction("❌")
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
        let jenis = jenis_dari_mime(&mime);
        // Halaman web/JSON bukan media: dikirim sebagai "video" pun tidak akan
        // pernah bisa diunduh penerima.
        if jenis == Jenis::Dokumen
            && (mime.starts_with("text/")
                || mime == "application/json"
                || mime == "application/xml")
        {
            return gagal_link();
        }
        return balas(
            jenis,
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

    let mime_awal = match mime_awal.filter(|m| !m.trim().is_empty()) {
        Some(m) => m.to_ascii_lowercase(),
        None => nama_awal
            .as_deref()
            .and_then(mime_dari_nama)
            .map(str::to_string)
            .unwrap_or_else(|| mime_bawaan.to_string()),
    };
    // Isi berkas lebih dipercaya daripada mimetype pesan: dokumen video,
    // caption tanpa mimetype, atau host yang salah label sering mismatch.
    let (mime, jenis) = match sniff_media(&data) {
        Some((m, bentuk)) => (m.to_string(), jenis_dari_bentuk(bentuk)),
        None => {
            let jenis = jenis_dari_mime(&mime_awal);
            if tampak_teks(&data) && matches!(jenis, Jenis::Video | Jenis::Gambar) {
                return gagal("Isi berkas bukan video/gambar (halaman atau teks).");
            }
            (mime_awal, jenis)
        }
    };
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
            // Transcode selalu menghasilkan MP4: label mime/nama harus ikut
            // hasil, bukan format asal. Mismatch container vs mimetype membuat
            // penerima gagal mengunduh/memutar videonya.
            let (mime_kirim, nama_kirim) = if mp4 {
                (mime.clone(), nama.clone())
            } else {
                ("video/mp4".to_string(), ganti_ext(&nama, ".mp4"))
            };
            let durasi = ffmpeg::durasi_dari_masukan(&hasil);
            let ukuran = hasil.len() as u64;
            balas(
                jenis,
                MediaSource::bytes(hasil).with_mimetype(&mime_kirim),
                caption,
                nama_kirim,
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

fn ganti_ext(nama: &str, ext: &str) -> String {
    match nama.rsplit_once('.') {
        Some((dasar, _)) if !dasar.is_empty() => format!("{dasar}{ext}"),
        _ => crate::common::i18n_tr_fill(
            "plugins.swhd.kc161211acb",
            &[("p0", &format!("{}", nama)), ("p1", &format!("{}", ext))],
        ),
    }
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

    #[test]
    fn sniff_media_mengenali_isi_bukan_label() {
        assert_eq!(
            sniff_media(&[0xFF, 0xD8, 0xFF, 0xD9]),
            Some(("image/jpeg", Bentuk::Gambar))
        );
        assert_eq!(
            sniff_media(&[0x89, b'P', b'N', b'G', 1]),
            Some(("image/png", Bentuk::Gambar))
        );
        // Kotak `ftyp` mp4 di offset 4.
        let mut mp4 = vec![0, 0, 0, 0x18];
        mp4.extend_from_slice(b"ftypisom");
        assert_eq!(sniff_media(&mp4), Some(("video/mp4", Bentuk::Video)));
        assert_eq!(
            sniff_media(b"OggS\x00\x02"),
            Some(("audio/ogg", Bentuk::Audio))
        );
        assert_eq!(
            sniff_media(b"%PDF-1.7"),
            Some(("application/pdf", Bentuk::Dokumen))
        );
        assert_eq!(sniff_media(b"<!DOCTYPE html><html>"), None);
        assert_eq!(sniff_media(b""), None);
    }

    #[test]
    fn teks_halaman_dikenali_sebagai_bukan_media() {
        assert!(tampak_teks(b"  <!DOCTYPE html>"));
        assert!(tampak_teks(b"<html><body>"));
        assert!(tampak_teks(b"<?xml version=\"1.0\"?>"));
        assert!(tampak_teks(b"{\"status\":false}"));
        assert!(!tampak_teks(&[0xFF, 0xD8, 0xFF]));
        assert!(!tampak_teks(b""));
    }

    #[test]
    fn ganti_ext_mengikuti_container_hasil() {
        assert_eq!(ganti_ext("video.mov", ".mp4"), "video.mp4");
        assert_eq!(ganti_ext("klip", ".mp4"), "klip.mp4");
        assert_eq!(ganti_ext("a.b.webm", ".mp4"), "a.b.mp4");
    }
}
