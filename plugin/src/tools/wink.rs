//! Tingkatkan media: video lewat `oktz_scraper::wink::wink_enhance`, gambar
//! lewat upscale AI agregator. Kalau AI gagal, ffmpeg lokal menaikkan resolusi
//! 2x supaya fitur tetap berguna.

use oktz_plugin_api::{
    Ctx, IncomingKind, MediaError, MediaSource, QuotedKind, Reply, ffmpeg, plugin,
};
use oktz_scraper::wink::{Rencana, plan_poll_budget, wink_enhance};

const MAX_BYTES: u64 = 50 * 1024 * 1024;

#[cfg(test)]
const HELP: &str = "✨ *ᴡɪɴᴋ ᴍᴇᴅɪᴀ ᴇɴʜᴀɴᴄᴇʀ*\n\n> Bikin video atau gambar buram jadi *Ultra HD*!\n\n*Cara pakai:*\n> Kirim/reply video atau gambar lalu caption `.wink`\n\n⚠️ _Fitur Premium, proses video bisa 1-4 menit._";
#[cfg(test)]
const GAGAL_UNDUH: &str = "❌ *GAGAL*\n\nMedianya gagal diunduh, coba kirim ulang ya!";
#[cfg(test)]
const TERLALU_BESAR: &str = "❌ *FILE TERLALU BESAR*\n\nMaksimal *50MB*";
#[cfg(test)]
const GAGAL_PROSES: &str =
    "❌ *ᴡɪɴᴋ ᴇɴʜᴀɴᴄᴇ ɢᴀɢᴀʟ*\n\n> Media tidak bisa diproses sekarang. Coba lagi nanti ya.";

/// MP4 ke `pipe:1` wajib fragmented (`empty_moov`); tanpa itu muxer menolak
/// output non-seekable dan fallback selalu gagal.
///
/// Upscale dibatasi 1920 px dan preset cepat: 2x tanpa batas pada video 1080p
/// menghasilkan 4K yang melewati timeout ffmpeg 60 detik, jadi fallback-nya
/// selalu gagal justru saat paling dibutuhkan.
const ARGUMEN_LOKAL: [&str; 23] = [
    "-hide_banner",
    "-loglevel",
    "error",
    "-y",
    "-i",
    "pipe:0",
    "-vf",
    "scale='trunc(min(iw*2,1920)/2)*2':-2:flags=lanczos,unsharp=5:5:1.0:5:5:0.0",
    "-c:v",
    "libx264",
    "-preset",
    "veryfast",
    "-crf",
    "23",
    "-pix_fmt",
    "yuv420p",
    "-c:a",
    "aac",
    "-movflags",
    "frag_keyframe+empty_moov",
    "-f",
    "mp4",
    "pipe:1",
];

/// JPEG ke `pipe:1` untuk gambar: upscale 2x + pertajam, dibatasi 4096 px.
const ARGUMEN_GAMBAR: [&str; 19] = [
    "-hide_banner",
    "-loglevel",
    "error",
    "-y",
    "-i",
    "pipe:0",
    "-vf",
    "scale='trunc(min(iw*2,4096)/2)*2':-2:flags=lanczos,unsharp=5:5:1.0:5:5:0.0",
    "-frames:v",
    "1",
    "-c:v",
    "mjpeg",
    "-q:v",
    "2",
    "-pix_fmt",
    "yuvj420p",
    "-f",
    "image2pipe",
    "pipe:1",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JenisMedia {
    Gambar,
    Video,
}

fn dari_mime(mime: Option<&str>) -> Option<JenisMedia> {
    let m = mime?.trim().to_ascii_lowercase();
    if m.starts_with("video/") {
        Some(JenisMedia::Video)
    } else if m.starts_with("image/") {
        Some(JenisMedia::Gambar)
    } else {
        None
    }
}

fn jenis_incoming(kind: &IncomingKind, mime: Option<&str>) -> Option<JenisMedia> {
    match kind {
        IncomingKind::Image => Some(JenisMedia::Gambar),
        IncomingKind::Video => Some(JenisMedia::Video),
        // Video/gambar besar sering dikirim sebagai dokumen.
        IncomingKind::Document => dari_mime(mime),
        IncomingKind::Audio | IncomingKind::Sticker => None,
    }
}

fn jenis_quoted(kind: &QuotedKind, mime: Option<&str>) -> Option<JenisMedia> {
    match kind {
        QuotedKind::Image => Some(JenisMedia::Gambar),
        QuotedKind::Video => Some(JenisMedia::Video),
        QuotedKind::Document => dari_mime(mime),
        _ => None,
    }
}

fn ambil_media(ctx: &Ctx) -> Option<(JenisMedia, Result<Vec<u8>, MediaError>)> {
    if let Some(q) = ctx.quoted()
        && let Some(jenis) = jenis_quoted(&q.kind, q.mimetype.as_deref())
    {
        return Some((jenis, ctx.download_quoted_media()));
    }
    let m = ctx.media.as_ref()?;
    let jenis = jenis_incoming(&m.kind, m.mimetype.as_deref())?;
    Some((jenis, ctx.download_media()))
}

fn tingkatkan_lokal(video: &[u8]) -> Option<Vec<u8>> {
    ffmpeg::jalankan_dengan_masukan(&ARGUMEN_LOKAL, video)
        .ok()
        .filter(|b| !b.is_empty())
}

fn tingkatkan_gambar_lokal(gambar: &[u8]) -> Option<Vec<u8>> {
    ffmpeg::jalankan_dengan_masukan(&ARGUMEN_GAMBAR, gambar)
        .ok()
        .filter(|b| !b.is_empty())
}

fn enhance_video(ctx: &Ctx, buffer: &[u8], rencana: &Rencana) -> Reply {
    match wink_enhance(&*ctx.http, buffer, Some("wink-video.mp4"), rencana) {
        Ok(url) => Reply::video(
            MediaSource::url(url),
            crate::common::i18n_tr("plugins.wink.video_done"),
        )
        .with_reaction("✅"),
        Err(e) => {
            let pesan = e.message;
            if pesan.contains("tidak selesai") {
                return Reply::text(ctx.tr("plugins.wink.k8b3d06a34d").to_string())
                    .with_reaction("❌");
            }
            if let Some(lokal) = tingkatkan_lokal(buffer) {
                return Reply::video(
                    MediaSource::bytes(lokal).with_mimetype("video/mp4"),
                    crate::common::i18n_tr("plugins.wink.video_local"),
                )
                .with_reaction("✅");
            }
            Reply::text(ctx.tr_fill(
                "plugins.wink.k50f615cd83",
                &[(
                    "p0",
                    &pesan.chars().take(160).collect::<String>().to_string(),
                )],
            ))
            .with_reaction("❌")
        }
    }
}

fn enhance_gambar(ctx: &Ctx, buffer: &[u8]) -> Reply {
    let hasil = crate::tools::hd2::lewat_izuka(ctx, buffer)
        .and_then(|url| crate::tools::hd2::ambil_gambar(ctx, &url))
        .or_else(|| crate::tools::hd::lewat_imglarger(ctx, buffer));
    if let Some((data, mime)) = hasil {
        return Reply::image(
            MediaSource::bytes(data).with_mimetype(mime),
            crate::common::i18n_tr("plugins.wink.image_done"),
        )
        .with_reaction("✅");
    }
    if let Some(lokal) = tingkatkan_gambar_lokal(buffer) {
        return Reply::image(
            MediaSource::bytes(lokal).with_mimetype("image/jpeg"),
            crate::common::i18n_tr("plugins.wink.image_local"),
        )
        .with_reaction("✅");
    }
    Reply::text(crate::common::i18n_tr("plugins.wink.gagal_proses")).with_reaction("❌")
}

#[plugin(
    name = "wink",
    alias = ["winkenhance", "winkhd", "wenhance"],
    category = "tools",
    description = "Meningkatkan kualitas video/gambar menjadi Ultra HD dengan Wink AI",
    usage = ".wink (reply video/gambar)",
    example = ".wink",
    cooldown = 120,
    energi = 3,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = true,
    is_admin = false,
    is_bot_admin = false
)]
pub fn wink(ctx: Ctx) -> Reply {
    wink_dengan_rencana(ctx, &plan_poll_budget())
}

/// Sama dengan `wink` tetapi mengizinkan pengujian menentukan `Rencana`
/// (tanpa jeda polling agar uji tidak menunggu menit-menitan).
pub(crate) fn wink_dengan_rencana(ctx: Ctx, rencana: &Rencana) -> Reply {
    let Some((jenis, hasil_unduh)) = ambil_media(&ctx) else {
        return Reply::text(crate::common::i18n_tr("plugins.wink.help"));
    };
    let Ok(buffer) = hasil_unduh else {
        return Reply::text(crate::common::i18n_tr("plugins.wink.gagal_unduh")).with_reaction("❌");
    };
    if buffer.len() as u64 > MAX_BYTES {
        let mb = (buffer.len() as f64) / 1024.0 / 1024.0;
        let too_big = crate::common::i18n_tr("plugins.wink.terlalu_besar");
        return Reply::text(crate::common::i18n_tr_fill(
            "plugins.wink.k0e4693c9c4",
            &[("p0", &too_big), ("p1", &format!("{:.1}", mb))],
        ))
        .with_reaction("❌");
    }
    match jenis {
        JenisMedia::Video => enhance_video(&ctx, &buffer, rencana),
        JenisMedia::Gambar => enhance_gambar(&ctx, &buffer),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{
        HttpBody, HttpCall, HttpGet, HttpResponse, IncomingMedia, MediaFetch, MediaOrigin,
    };
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct HttpStub {
        balasan: Mutex<Vec<(u16, Vec<u8>)>>,
        seen: Mutex<Vec<String>>,
        hitung: Mutex<usize>,
    }

    impl HttpStub {
        fn urutan(daftar: Vec<(u16, &[u8])>) -> Arc<HttpStub> {
            Arc::new(HttpStub {
                balasan: Mutex::new(daftar.into_iter().map(|(s, t)| (s, t.to_vec())).collect()),
                seen: Mutex::new(Vec::new()),
                hitung: Mutex::new(0),
            })
        }

        /// Balasan berikutnya dalam urutan, sekaligus mencatat URL.
        fn jawab(&self, url: &str) -> HttpResponse {
            self.seen.lock().unwrap().push(url.to_string());
            let mut h = self.hitung.lock().unwrap();
            let b = self.balasan.lock().unwrap();
            let i = (*h).min(b.len().saturating_sub(1));
            *h += 1;
            let (status, isi) = b[i].clone();
            HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(isi),
                    mimetype: None,
                },
                headers: Vec::new(),
            }
        }
    }

    impl HttpGet for HttpStub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            Ok(self.jawab(url))
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unimplemented!()
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!()
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!()
        }

        /// Scraper wink selalu lewat `HttpCall::call` (termasuk unggah
        /// multipart ke Qiniu, yang ditolak default trait) — produksi dilayani
        /// `UreqHttp::call`, jadi stub ini harus ikut menimpanya.
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            Ok(self.jawab(&req.url))
        }
    }

    // Tanpa `Default`: `Result<Vec<u8>, MediaError>` tidak punya `Default`.
    #[derive(Debug)]
    struct MediaStub(Result<Vec<u8>, MediaError>);
    impl MediaFetch for MediaStub {
        fn download(&self, _: MediaOrigin) -> Result<Vec<u8>, MediaError> {
            self.0.clone()
        }
    }

    use oktz_plugin_api::HttpError;
    use serde_json::Value;

    /// PNG 8 byte — cukup untuk `mime_gambar`.
    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

    fn tanpa_jeda() -> Rencana {
        Rencana {
            transcode_tries: 1,
            transcode_delay_ms: 0,
            result_tries: 1,
            result_delay_ms: 0,
        }
    }

    fn video_ctx(http: Arc<HttpStub>, unduh: Result<Vec<u8>, MediaError>) -> Ctx {
        Ctx {
            text: ".wink".into(),
            args: Vec::new(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            prefix: ".".into(),
            command: "wink".into(),
            media: Some(IncomingMedia {
                kind: IncomingKind::Video,
                mimetype: None,
                file_name: None,
                caption: String::new(),
            }),
            media_fetch: Arc::new(MediaStub(unduh)),
            http,
            ..Ctx::default()
        }
    }

    fn gambar_ctx(http: Arc<HttpStub>, unduh: Result<Vec<u8>, MediaError>) -> Ctx {
        Ctx {
            media: Some(IncomingMedia {
                kind: IncomingKind::Image,
                mimetype: Some("image/png".into()),
                file_name: None,
                caption: String::new(),
            }),
            ..video_ctx(http, unduh)
        }
    }

    fn run(http: Arc<HttpStub>, unduh: Result<Vec<u8>, MediaError>) -> Reply {
        wink_dengan_rencana(video_ctx(http, unduh), &tanpa_jeda())
    }

    fn video_url(r: &Reply) -> String {
        // membalas lewat `m.react("✅")` + `m.reply(video)`, jadi
        // balasan datang terbungkus Reaction.
        match r.without_mutations().tanpa_reaksi() {
            Reply::Video { media, .. } => match media {
                Some(MediaSource::Url { url, .. }) => url.clone(),
                m => panic!("harus URL video, dapat {m:?}"),
            },
            other => panic!("harus video, dapat {other:?}"),
        }
    }

    #[test]
    fn tidak_ada_media_tampilkan_bantuan() {
        let http = HttpStub::urutan(vec![]);
        let ctx = Ctx {
            text: ".wink".into(),
            args: Vec::new(),
            sender: "x".into(),
            chat: "x".into(),
            prefix: ".".into(),
            command: "wink".into(),
            http,
            ..Ctx::default()
        };
        let r = wink(ctx);
        assert!(
            r.without_mutations()
                .text_body()
                .unwrap()
                .contains("ᴡɪɴᴋ ᴍᴇᴅɪᴀ ᴇɴʜᴀɴᴄᴇʀ")
        );
    }

    #[test]
    fn unduhan_gagal() {
        let http = HttpStub::urutan(vec![]);
        let r = run(
            http,
            Err(MediaError {
                message: "cdn mati".into(),
            }),
        );
        assert_eq!(r.without_mutations().text_body().unwrap(), GAGAL_UNDUH);
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => assert_eq!(emoji, "❌"),
            other => panic!("harus reaksi ❌, dapat {other:?}"),
        }
    }

    #[test]
    fn berhasil_enhance_video() {
        let http = HttpStub::urutan(vec![
            (
                200,
                br#"{"code":0,"data":{"app":"A","count":3,"sig":"S","sig_time":"T","sig_version":"V","suffix":".mp4","type":"temp"}}"#,
            ),
            (
                200,
                br#"[{"qiniu":{"url":"https://upload.qiniu.com/","key":"K","token":"TOK"}}]"#,
            ),
            (200, br#"{"url":"https://cdn/asli.mp4"}"#),
            (200, br#"{"code":0,"data":{}}"#),
            (200, br#"{"code":0,"data":{"id":"T1"}}"#),
            (
                200,
                br#"{"code":0,"data":{"video":"https://cdn/asli.mp4","video_transcoded":"https://cdn/ultra.mp4"}}"#,
            ),
            (200, br#"{"code":0,"data":{"msg_id":"wpr_1"}}"#),
            (
                200,
                br#"{"code":0,"data":{"item_list":[{"result":{"error_code":0,"media_info_list":[{"media_data":"https://cdn/hasil.mp4"}]}}]}}"#,
            ),
        ]);
        let r = run(http.clone(), Ok(b"VIDEO".to_vec()));
        assert_eq!(video_url(&r), "https://cdn/hasil.mp4");
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => assert_eq!(emoji, "✅"),
            other => panic!("harus reaksi ✅, dapat {other:?}"),
        }
        let seen = http.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 8);
    }

    #[test]
    fn gambar_di_upscale_lewat_izuka() {
        let http = HttpStub::urutan(vec![
            (200, br#"{"status":true,"result":"https://x/hd.png"}"#),
            (200, PNG),
        ]);
        let r = wink_dengan_rencana(gambar_ctx(http, Ok(b"PNG".to_vec())), &tanpa_jeda());
        match r.without_mutations().tanpa_reaksi() {
            Reply::Image { media, .. } => match media {
                Some(MediaSource::Bytes { data, mimetype }) => {
                    assert_eq!(&data[..], PNG);
                    assert_eq!(mimetype.as_deref(), Some("image/png"));
                }
                lain => panic!("harus byte gambar, dapat {lain:?}"),
            },
            lain => panic!("harus image, dapat {lain:?}"),
        }
    }

    #[test]
    fn fallback_video_dan_gambar_menulis_format_pipe() {
        let video = ARGUMEN_LOKAL.join(" ");
        assert!(video.contains("frag_keyframe+empty_moov"), "{video}");
        assert!(video.contains("min(iw*2,1920)"), "{video}");
        assert!(video.ends_with("mp4 pipe:1"), "{video}");

        let gambar = ARGUMEN_GAMBAR.join(" ");
        assert!(gambar.contains("min(iw*2,4096)"), "{gambar}");
        assert!(gambar.ends_with("image2pipe pipe:1"), "{gambar}");
    }

    #[test]
    fn transcode_tidak_selesai() {
        let http = HttpStub::urutan(vec![
            (
                200,
                br#"{"code":0,"data":{"app":"A","count":3,"sig":"S","sig_time":"T","sig_version":"V","suffix":".mp4","type":"temp"}}"#,
            ),
            (
                200,
                br#"[{"qiniu":{"url":"https://upload.qiniu.com/","key":"K","token":"TOK"}}]"#,
            ),
            (200, br#"{"url":"https://cdn/asli.mp4"}"#),
            (200, br#"{"code":0,"data":{}}"#),
            (200, br#"{"code":0,"data":{"id":"T1"}}"#),
            (
                200,
                br#"{"code":0,"data":{"video":"https://cdn/asli.mp4","video_transcoded":"https://cdn/asli.mp4"}}"#,
            ),
        ]);
        let r = run(http, Ok(b"VIDEO".to_vec()));
        let t = r.without_mutations().text_body().unwrap();
        assert!(t.contains("kehulu") || t.contains("waktu"), "{t}");
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => assert_eq!(emoji, "❌"),
            other => panic!("harus reaksi ❌, dapat {other:?}"),
        }
    }
}
