//! Unduh video YouTube.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use oktz_plugin_api::{Ctx, HttpCall, HttpGet, MediaSource as Ms, Reply, plugin};
use serde_json::Value;

use super::douyindl::query_encode;
use super::ytmp3::{
    host_youtube, is_http_url, js_to_string, kanonik, url_field, url_nama, url_video_normal,
};

/// `AGGREGATORS.izuka.base` + path.
pub(crate) const ENDPOINT: &str = "https://my.izuka-api.xyz/api/downloader/ytmp4";

const UA_MEDIA: &str =
    "Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36 Chrome/130 Mobile Safari/537.36";

const BATAS_MEDIA: u64 = 100 * 1024 * 1024;

/// Link hilang.
pub(crate) fn contoh(prefix: &str) -> String {
    format!("Contoh: {prefix}ytmp4 https://youtube.com/watch?v=xxx")
}

/// Bukan host YouTube.
pub(crate) const BUKAN_YOUTUBE: &str = "❌ URL harus YouTube";

/// Cabang `catch`.
pub(crate) const GAGAL: &str = "Gagal mengunduh video.";

/// `normalize` untuk jalur video — membuka
/// amplop aggregator dan memeriksa `status`-nya dulu, lalu `urlUnduhan`:
/// `dl`/`download_url`/`download` → `video_normal` (array, ext mp4) → `url`
/// polos. `video_normal` non-array diabaikan seperti `Array.isArray` di versi awal.
pub(crate) fn normalize(isi: &Value) -> Result<String, ()> {
    let mut url = url_nama(isi);
    if url.is_empty() {
        url = url_video_normal(isi);
    }
    if url.is_empty() {
        url = url_media_izuka(isi);
    }
    if url.is_empty() {
        url = url_field(isi);
    }
    if url.is_empty() {
        return Err(());
    }
    Ok(url)
}

/// Bentuk baru izuka `result.data.medias[]`: hanya entri mp4 yang tidak
/// terkunci dan sudah punya URL, kualitas tertinggi menang.
fn url_media_izuka(isi: &Value) -> String {
    url_media_izuka_dengan(isi, None)
}

fn media_izuka_dengan(isi: &Value, target: Option<u32>) -> Option<(String, u32)> {
    let daftar = isi.pointer("/data/medias").and_then(Value::as_array)?;
    let mut terpilih: Option<&Value> = None;
    let mut kualitas_terpilih: i64 = 0;
    for item in daftar {
        if item.get("locked").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let format = item
            .get("format")
            .map(js_to_string)
            .unwrap_or_default()
            .to_lowercase();
        let url = item
            .get("url")
            .map(js_to_string)
            .unwrap_or_default()
            .trim()
            .to_string();
        let mp4 = format.contains("[.mp4]")
            || url.to_lowercase().contains("mime=video%2fmp4")
            || url.to_lowercase().contains("mime=video/mp4");
        if !mp4 || !is_http_url(&url) {
            continue;
        }
        let kualitas = item
            .get("quality")
            .map(js_to_string)
            .and_then(|raw| crate::common::parse_int(&raw))
            .unwrap_or(0);
        if target.is_some_and(|t| kualitas > i64::from(t)) {
            continue;
        }
        if terpilih.is_none() || kualitas > kualitas_terpilih {
            terpilih = Some(item);
            kualitas_terpilih = kualitas;
        }
    }
    let item = terpilih?;
    let url = item
        .get("url")
        .map(js_to_string)
        .unwrap_or_default()
        .trim()
        .to_string();
    if !is_http_url(&url) {
        return None;
    }
    Some((url, kualitas_terpilih as u32))
}

fn url_media_izuka_dengan(isi: &Value, target: Option<u32>) -> String {
    media_izuka_dengan(isi, target)
        .map(|(url, _)| url)
        .unwrap_or_default()
}

/// `pastikanBentuk` + `lewatIzuka` digabung: pemeriksaan
/// bentuk aggregator diletakkan di sini juga karena `izuka` tidak butuh key.
fn unduh_izuka(
    ctx: &Ctx,
    kanonik: &str,
    resolusi: Option<u32>,
) -> Result<(String, Option<u32>), ()> {
    let target = format!("{ENDPOINT}?url={}", query_encode(kanonik));
    let respons = ctx
        .http
        .call(&oktz_plugin_api::HttpCall::get(&target).with_timeout(60_000))
        .map_err(|_| ())?;
    if !(200..300).contains(&respons.status) {
        return Err(());
    }
    let body = respons.json().ok_or(())?;
    if body.get("status").and_then(Value::as_bool) != Some(true) {
        return Err(());
    }
    let result = body.get("result").filter(|r| r.is_object()).ok_or(())?;
    if let Some((url, tinggi)) = media_izuka_dengan(result, resolusi) {
        return Ok((url, Some(tinggi)));
    }
    Ok((normalize(result)?, None))
}

/// Tautan agregator boleh dipakai hanya kalau benar-benar media.
fn media_valid(http: &dyn HttpGet, url: &str) -> bool {
    if !is_http_url(url) {
        return false;
    }
    let res = match http.call(
        &HttpCall::get(url)
            .header("range", "bytes=0-15")
            .header("user-agent", UA_MEDIA),
    ) {
        Ok(r) => r,
        Err(_) => return false,
    };
    if !(200..300).contains(&res.status) {
        return false;
    }
    let tipe = res
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.to_lowercase())
        .unwrap_or_default();
    tipe.starts_with("video/") || tipe.starts_with("audio/")
}

/// Rantai fallback: izuka dulu, lalu SaveTube yang sudah divalidasi.
fn fallback(ctx: &Ctx, kanonik: &str, resolusi: Option<u32>) -> Result<(String, Option<u32>), ()> {
    if let Ok((url, tinggi)) = unduh_izuka(ctx, kanonik, resolusi)
        && media_valid(ctx.http.as_ref(), &url)
    {
        return Ok((url, tinggi));
    }
    if let Ok(v) = oktz_scraper::youtube::get_youtube_direct_url(&*ctx.http, kanonik, Some("360"))
        && let Some(url) = v.get("url").and_then(Value::as_str)
        && media_valid(ctx.http.as_ref(), url)
    {
        return Ok((url.to_string(), Some(360)));
    }
    Err(())
}

fn kaption(resolusi: Option<u32>, target: Option<u32>) -> String {
    match resolusi {
        Some(tinggi) if target.is_some_and(|t| tinggi < t) => crate::common::i18n_tr_fill(
            "plugins.ytmp4.k0d50dbd250",
            &[("p0", &format!("{}", tinggi))],
        ),
        Some(tinggi) => format!("YouTube · {tinggi}p"),
        None => "YouTube".to_string(),
    }
}

fn unduh_bytes(ctx: &Ctx, url: &str) -> Result<Vec<u8>, ()> {
    let res = ctx
        .http
        .call(
            &oktz_plugin_api::HttpCall::get(url)
                .header("range", "bytes=0-")
                .header("user-agent", UA_MEDIA)
                .with_timeout(180_000),
        )
        .map_err(|_| ())?;
    if !(200..300).contains(&res.status) {
        return Err(());
    }
    let data = res.body.bytes().to_vec();
    (!data.is_empty()).then_some(data).ok_or(())
}

fn unduh_ke_berkas(url: &str, ext: &str) -> Result<String, String> {
    if oktz_plugin_api::ffmpeg::jalur_ffmpeg().is_none() {
        return Err(crate::common::i18n_tr("plugins.ytmp4.k8ea10b1fe9"));
    }
    bersihkan_temp();
    let _ = std::fs::create_dir_all("temp");
    let keluaran = nama_temp(ext, crate::common::now_ms());
    let argumen: Vec<&str> = vec![
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-user_agent",
        UA_MEDIA,
        "-i",
        url,
        "-c",
        "copy",
        &keluaran,
    ];
    oktz_plugin_api::ffmpeg::jalankan_ke_berkas_dengan_batas(&argumen, Duration::from_secs(900))?;
    Ok(keluaran)
}

fn balas_url(
    ctx: &Ctx,
    url: &str,
    ext: &str,
    tinggi: Option<u32>,
    target: Option<u32>,
) -> Result<Reply, String> {
    let mime = if ext == "webm" {
        "video/webm"
    } else {
        "video/mp4"
    };
    if let Ok(data) = unduh_bytes(ctx, url) {
        return Ok(Reply::video(
            Ms::bytes(data).with_mimetype(mime),
            kaption(tinggi, target),
        ));
    }
    let berkas = unduh_ke_berkas(url, ext).map_err(|_| GAGAL.to_string())?;
    Ok(Reply::video(Ms::path(berkas), kaption(tinggi, target)))
}

fn balas_fallback(ctx: &Ctx, kanonik: &str, target: Option<u32>) -> Result<Reply, String> {
    if let Ok((tautan, tinggi)) = fallback(ctx, kanonik, target) {
        return balas_url(ctx, &tautan, "mp4", tinggi, target);
    }
    let berkas = unduh_lewat_ytdlp(kanonik, target).map_err(|_| GAGAL.to_string())?;
    Ok(Reply::video(Ms::path(berkas), kaption(None, target)))
}

fn unduh_lewat_ytdlp(url: &str, target: Option<u32>) -> Result<String, String> {
    let biner = crate::nsfw::ytdlp::jalur_ytdlp()
        .ok_or_else(|| crate::common::i18n_tr("plugins.ytmp4.ka99aafb62a"))?;
    bersihkan_temp();
    let _ = std::fs::create_dir_all("temp");
    let nama = format!(
        "ytmp4_{}_{}",
        crate::common::now_ms(),
        URUTAN.fetch_add(1, Ordering::Relaxed)
    );
    let pola =
        crate::common::i18n_tr_fill("plugins.ytmp4.k97ad9169ac", &[("p0", &format!("{}", nama))]);
    let tinggi = target.unwrap_or(2160);
    let format = format!("best[height<={tinggi}][ext=mp4]/best[height<={tinggi}]/worst");
    let argumen: Vec<String> = vec![
        "-f".into(),
        format,
        "--max-filesize".into(),
        "100M".into(),
        "--no-playlist".into(),
        "--no-part".into(),
        "--no-mtime".into(),
        "--no-cache-dir".into(),
        "--no-progress".into(),
        "--socket-timeout".into(),
        "20".into(),
        "--retries".into(),
        "2".into(),
        "--ignore-config".into(),
        "--no-warnings".into(),
        "-o".into(),
        pola,
        "--".into(),
        url.into(),
    ];
    crate::nsfw::ytdlp::jalankan(&biner, &argumen, Duration::from_secs(300))?;
    std::fs::read_dir("temp")
        .map_err(|e| format!("baca temp: {e}"))?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with(&nama))
        .map(|e| e.path().to_string_lossy().into_owned())
        .ok_or_else(|| crate::common::i18n_tr("plugins.ytmp4.k22e4cad8a1"))
}

fn target_dari(text: &str) -> Result<(Option<u32>, String), ()> {
    let mut target = Some(720);
    let mut sisa: Vec<&str> = Vec::new();
    for token in text.split_whitespace() {
        match token {
            "--hd" => target = Some(1080),
            "--high" | "--4k" => target = Some(2160),
            "--max" | "--8k" => target = None,
            t if t.starts_with("--") => return Err(()),
            t => sisa.push(t),
        }
    }
    Ok((target, sisa.join(" ")))
}

type Muxer = fn(&str, &str, &str) -> Result<String, String>;

static URUTAN: AtomicU64 = AtomicU64::new(0);

fn nama_temp(ext: &str, ms: i64) -> String {
    format!(
        "temp/ytmp4_{}_{}.{ext}",
        ms,
        URUTAN.fetch_add(1, Ordering::Relaxed)
    )
}

fn bersihkan_temp() {
    let Ok(entri) = std::fs::read_dir("temp") else {
        return;
    };
    let sekarang = crate::common::now_ms();
    for entri in entri.flatten() {
        let nama = entri.file_name().to_string_lossy().into_owned();
        let Some(angka) = nama
            .strip_prefix("ytmp4_")
            .and_then(|s| s.split(['_', '.']).next())
        else {
            continue;
        };
        if let Ok(stamp) = angka.parse::<i64>()
            && sekarang.saturating_sub(stamp) > 3_600_000
        {
            let _ = std::fs::remove_file(entri.path());
        }
    }
}

fn mux_ke_berkas(video: &str, audio: &str, ext: &str) -> Result<String, String> {
    if oktz_plugin_api::ffmpeg::jalur_ffmpeg().is_none() {
        return Err(crate::common::i18n_tr("plugins.ytmp4.k8ea10b1fe9"));
    }
    bersihkan_temp();
    let _ = std::fs::create_dir_all("temp");
    let keluaran = nama_temp(ext, crate::common::now_ms());
    let mut argumen: Vec<&str> = vec![
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-user_agent",
        UA_MEDIA,
        "-i",
        video,
        "-i",
        audio,
        "-c",
        "copy",
    ];
    if ext == "mp4" {
        argumen.extend(["-movflags", "+faststart"]);
    }
    argumen.push(&keluaran);
    oktz_plugin_api::ffmpeg::jalankan_ke_berkas_dengan_batas(&argumen, Duration::from_secs(900))?;
    Ok(keluaran)
}

fn proses(ctx: &Ctx, target: Option<u32>, url: &str, mux: Muxer) -> Result<Reply, String> {
    let kanonik = kanonik(url).map_err(|_| GAGAL.to_string())?;
    let id = super::ytmp3::id_video(&kanonik).map_err(|_| GAGAL.to_string())?;
    let pilihan = match oktz_scraper::ytplayer::resolve(ctx.http.as_ref(), &id, target) {
        Ok(p) => p,
        Err(_) => {
            return balas_fallback(ctx, &kanonik, target);
        }
    };

    if let Some(muxed) = pilihan.muxed {
        if muxed.content_length.is_some_and(|n| n > BATAS_MEDIA) {
            return Err(crate::common::i18n_tr("plugins.ytmp4.k557314a706"));
        }
        return balas_url(
            ctx,
            &muxed.url,
            if muxed.mime.contains("webm") {
                "webm"
            } else {
                "mp4"
            },
            Some(pilihan.height),
            target,
        );
    }
    let Some(audio) = pilihan.audio else {
        return balas_fallback(ctx, &kanonik, target);
    };
    let ukuran = pilihan.video.content_length.unwrap_or(0) + audio.content_length.unwrap_or(0);
    if ukuran > BATAS_MEDIA {
        return Err(ctx.tr_fill(
            "plugins.ytmp4.k03feac4f89",
            &[("p0", &format!("{}", ukuran / (1024 * 1024)))],
        ));
    }
    let ext = if pilihan.video.mime.contains("mp4") {
        "mp4"
    } else {
        "webm"
    };
    let berkas = match mux(&pilihan.video.url, &audio.url, ext) {
        Ok(p) => p,
        Err(_) => {
            return balas_fallback(ctx, &kanonik, target);
        }
    };
    let media = Ms::path(berkas);
    let teks_kartu = kaption(Some(pilihan.height), target);
    if target.is_none() || target >= Some(2160) {
        Ok(Reply::document(
            media,
            format!("ytmp4-{p}.{ext}", p = pilihan.height),
        ))
    } else {
        Ok(Reply::video(media, teks_kartu))
    }
}

#[plugin(
    name = "ytmp4",
    alias = ["youtubemp4", "ytvideo"],
    category = "download",
    description = "Download video YouTube",
    usage = ".ytmp4 [--hd|--high|--max] <url>",
    example = ".ytmp4 --hd https://youtube.com/watch?v=xxx",
    cooldown = 20,
    energi = 2,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn ytmp4(ctx: Ctx) -> Reply {
    let teks = ctx.text.trim();
    if teks.is_empty() {
        return Reply::text(contoh(&ctx.prefix));
    }
    let Ok((target, url)) = target_dari(teks) else {
        return Reply::text(contoh(&ctx.prefix));
    };
    if !host_youtube(&url) {
        return Reply::text(BUKAN_YOUTUBE);
    }

    let hasil = proses(&ctx, target, &url, mux_ke_berkas);
    if let Err(pesan) = &hasil {
        tracing::warn!(url, error = %pesan, "ytmp4: gagal mengunduh video");
    }
    match hasil {
        Ok(balasan) => balasan.with_reaction("✅"),
        Err(pesan) if pesan == GAGAL => Reply::text(GAGAL).with_reaction("❌"),
        Err(pesan) => {
            Reply::text(ctx.tr_fill("plugins.ytmp4.k64cf4e3ad0", &[("p0", &pesan.to_string())]))
                .with_reaction("❌")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Stub {
        /// Respons per-backend dicocokkan dari potongan URL: SaveTube
        /// `savetube`, izuka di `izuka`. `None` = transport error.
        per_backend: Vec<(&'static str, Option<Value>)>,
        seen: Mutex<Vec<String>>,
        tipe: Option<String>,
    }

    impl Stub {
        fn per_backend(per_backend: Vec<(&'static str, Option<Value>)>) -> Arc<Stub> {
            Arc::new(Stub {
                per_backend,
                seen: Mutex::new(Vec::new()),
                tipe: None,
            })
        }
        fn body(v: Value) -> Arc<Stub> {
            // Semua backend dapat jawaban yang sama.
            Self::per_backend(vec![("", Some(v))])
        }
        fn offline() -> Arc<Stub> {
            Self::per_backend(vec![("", None)])
        }
        fn dengan_tipe(per_backend: Vec<(&'static str, Option<Value>)>, tipe: &str) -> Arc<Stub> {
            Arc::new(Stub {
                per_backend,
                seen: Mutex::new(Vec::new()),
                tipe: Some(tipe.to_string()),
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            let (_, nilai) = self
                .per_backend
                .iter()
                .find(|(penanda, _)| url.contains(penanda))
                .ok_or(oktz_plugin_api::HttpError {
                    message: format!("URL tak dikenal stub: {url}"),
                })?;
            let text = nilai
                .clone()
                .ok_or(oktz_plugin_api::HttpError {
                    message: "offline".into(),
                })?
                .to_string();
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(text.into_bytes()),
                    mimetype: Some("application/json".into()),
                },
                headers: self
                    .tipe
                    .as_ref()
                    .map(|t| vec![("content-type".to_string(), t.clone())])
                    .unwrap_or_default(),
            })
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            // SaveTube mem-POST /v2/info di percobaannya; di stub, POST selalu
            // gagal supaya rantai jatuh ke backend berikutnya.
            Err(oktz_plugin_api::HttpError {
                message: "stub tidak melayani POST".into(),
            })
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("scraper ini cuma GET/POST-JSON")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
    }

    fn run(http: Arc<Stub>, text: &str) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "ytmp4".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: text.into(),
            args: vec![text.into()],
            http,
            ..Default::default()
        };
        (oktz_plugin_api::find("ytmp4").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn reaksi(r: &Reply) -> Option<&str> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji.as_str()),
            _ => None,
        }
    }

    fn ok_body() -> Value {
        serde_json::json!({
            "status": true,
            "result": {
                "title": "Video Contoh",
                "video_normal": [
                    { "ext": "webm", "quality": "720", "url": "https://cdn.example/v.webm" },
                    { "ext": "mp4", "quality": "360", "url": "https://rr1.googlevideo.com/v-360.mp4" },
                    { "ext": "mp4", "quality": "1080", "url": "https://rr1.googlevideo.com/v-1080.mp4" }
                ]
            }
        })
    }

    #[test]
    fn registers_with_the_js_plugin_config() {
        let p = oktz_plugin_api::find("ytmp4").unwrap();
        assert_eq!(p.meta.name, "ytmp4");
        assert_eq!(p.meta.alias, ["youtubemp4", "ytvideo"]);
        assert_eq!(p.meta.category, "download");
        assert_eq!(p.meta.description, "Download video YouTube");
        assert_eq!(p.meta.usage, ".ytmp4 [--hd|--high|--max] <url>");
        assert_eq!(
            p.meta.example,
            ".ytmp4 --hd https://youtube.com/watch?v=xxx"
        );
        assert_eq!(p.meta.cooldown, 20);
        assert_eq!(p.meta.energi, 2);
        // versi awal tidak menyebut satu pun flag permission.
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
        assert!(!p.meta.is_admin && !p.meta.is_bot_admin);
        assert!(p.meta.is_enabled);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["youtubemp4", "ytvideo"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "ytmp4");
        }
    }

    #[test]
    fn an_invalid_video_id_fails_fast_like_the_capability_target() {
        // `target()` melempar kalau `idVideo` null — ID
        // "xxx" bukan 11 karakter. menangkapnya jadi
        // "Gagal mengunduh video." Tidak ada request yang dibuang.
        let http = Stub::per_backend(vec![("", Some(ok_body()))]);
        let r = run(http.clone(), "https://youtube.com/watch?v=xxx");
        assert_eq!(text_of(&r), GAGAL);
        assert_eq!(reaksi(&r), Some("❌"));
        assert!(
            http.seen.lock().unwrap().is_empty(),
            "tak ada request sia-sia"
        );
    }

    #[test]
    fn the_izuka_mp4_backend_sends_the_video() {
        // `unduh_izuka` dipanggil langsung: menjalankan savetube di stub akan
        // menarik retry ber-sleep 24 detik (`MAX_COB` × 5 format) — jalur
        // SaveTube tidak layak diuji end-to-end di unit test. Wiring
        // `Reply::video` tetap ditutup handler test di atas lewat jalur gagal.
        let http = Stub::per_backend(vec![("izuka", Some(ok_body()))]);
        let ctx = Ctx {
            prefix: ".".into(),
            command: "ytmp4".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: "https://youtube.com/watch?v=dQw4w9WgXcQ".into(),
            args: vec!["https://youtube.com/watch?v=dQw4w9WgXcQ".into()],
            http: http.clone(),
            ..Default::default()
        };
        let kanonik = kanonik("https://youtube.com/watch?v=dQw4w9WgXcQ").unwrap();
        let (url, _) = unduh_izuka(&ctx, &kanonik, None).unwrap();
        assert_eq!(url, "https://rr1.googlevideo.com/v-1080.mp4");
        let seen = http.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        assert!(
            seen[0].starts_with(
                "https://my.izuka-api.xyz/api/downloader/ytmp4?url=https%3A%2F%2Fwww.youtube.com%2Fwatch%3Fv%3DdQw4w9WgXcQ"
            ),
            "backend menerima URL kanonik: {}",
            seen[0]
        );
    }

    #[test]
    fn the_izuka_media_list_picks_the_best_unlocked_mp4() {
        let body = serde_json::json!({
            "status": true,
            "result": {
                "code": "0000",
                "data": {
                    "title": "Video Contoh",
                    "medias": [
                        { "quality": "1080p", "format": "1080p [.mp4]", "locked": true, "url": null },
                        { "quality": "720p", "format": "720p [.mp4]", "locked": false, "url": "https://rr1.googlevideo.com/v-720.mp4" },
                        { "quality": "480p", "format": "480p [.mp4]", "locked": false, "url": "https://cdn.example/v-480.mp4" },
                        { "quality": "1080p", "format": "4K (342.00 MB) [.webm]", "locked": false, "url": "https://cdn.example/v.webm" },
                        { "quality": "1080p", "format": "3.29 MB [.m4a]", "locked": false, "url": "https://cdn.example/a.m4a" }
                    ]
                }
            }
        });
        let ctx = Ctx {
            prefix: ".".into(),
            command: "ytmp4".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: "https://youtube.com/watch?v=dQw4w9WgXcQ".into(),
            args: vec!["https://youtube.com/watch?v=dQw4w9WgXcQ".into()],
            http: Stub::per_backend(vec![("izuka", Some(body))]),
            ..Default::default()
        };
        let kanonik = kanonik("https://youtube.com/watch?v=dQw4w9WgXcQ").unwrap();
        assert_eq!(
            unduh_izuka(&ctx, &kanonik, None).unwrap().0,
            "https://rr1.googlevideo.com/v-720.mp4"
        );
    }

    #[test]
    fn the_izuka_string_video_normal_shape_is_rejected_like_javascript() {
        // `urlUnduhan` hanya memproses
        // `video_normal` bila berbentuk array. Bentuk string harus gagal agar
        // port sama persis dengan implementasi versi awal asli.
        let isi = serde_json::json!({
            "status": true,
            "result": {
                "title": "Rick Astley - Never Gonna Give You Up",
                "duration": "3:33",
                "video_normal": "https://rr1---sn-cx5o4aqj5-tt1l.googlevideo.com/videoplayback?expire=1792759764&itag=18"
            }
        });
        assert!(normalize(isi.get("result").unwrap()).is_err());
    }

    #[test]
    fn ties_keep_the_first_entry_like_a_stable_javascript_sort() {
        let isi = serde_json::json!({
            "video_normal": [
                { "ext": "mp4", "quality": "720", "url": "https://a/1.mp4" },
                { "ext": "mp4", "quality": "720", "url": "https://a/2.mp4" }
            ]
        });
        assert_eq!(normalize(&isi).unwrap(), "https://a/1.mp4");
    }

    #[test]
    fn a_missing_link_shows_the_example_without_reacting() {
        let http = Stub::body(ok_body());
        let r = run(http.clone(), "");
        assert_eq!(
            text_of(&r),
            "Contoh: .ytmp4 https://youtube.com/watch?v=xxx"
        );
        assert_eq!(reaksi(&r), None);
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn a_foreign_host_is_rejected_without_any_request() {
        let http = Stub::body(ok_body());
        let r = run(http.clone(), "https://notyoutube.com/x");
        assert_eq!(text_of(&r), BUKAN_YOUTUBE);
        assert_eq!(reaksi(&r), None);
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn a_response_without_video_normal_reports_the_failure_message() {
        // Dipanggil langsung ke `unduh_izuka`: lewat handler, kegagalan izuka
        // berarti savetube dicoba dulu dengan retry ber-sleep (24 detik per
        // input) — jalur itu tidak layak dikali lima di unit test.
        for body in [
            serde_json::json!({ "status": false, "msg": "gagal" }),
            serde_json::json!({ "status": true, "result": { "video_normal": [] } }),
            serde_json::json!({ "status": true, "result": {} }),
            // Hanya webm: kontrak host tetap `ext: "mp4"`.
            serde_json::json!({ "status": true, "result": { "video_normal": [
                { "ext": "webm", "quality": "720", "url": "https://cdn.example/v.webm" }
            ] } }),
            serde_json::json!({ "status": true }),
        ] {
            let ctx = Ctx {
                prefix: ".".into(),
                command: "ytmp4".into(),
                sender: "628111@s.whatsapp.net".into(),
                chat: "628111@s.whatsapp.net".into(),
                text: "https://youtube.com/watch?v=dQw4w9WgXcQ".into(),
                args: vec!["https://youtube.com/watch?v=dQw4w9WgXcQ".into()],
                http: Stub::per_backend(vec![("izuka", Some(body.clone()))]),
                ..Default::default()
            };
            let hasil = unduh_izuka(&ctx, "https://www.youtube.com/watch?v=dQw4w9WgXcQ", None);
            assert!(hasil.is_err(), "body {body} harus gagal");
        }
    }

    #[test]
    fn a_transport_failure_reports_the_same_message() {
        // Offline di semua backend — dipanggil langsung ke `unduh_izuka`
        // supaya retry ber-sleep milik savetube tidak ikut (lewat handler,
        // lima format × MAX_COB percobaan = 24 detik tidur).
        let ctx = Ctx {
            prefix: ".".into(),
            command: "ytmp4".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: "https://youtube.com/watch?v=dQw4w9WgXcQ".into(),
            args: vec!["https://youtube.com/watch?v=dQw4w9WgXcQ".into()],
            http: Stub::per_backend(vec![("izuka", None)]),
            ..Default::default()
        };
        let hasil = unduh_izuka(&ctx, "https://www.youtube.com/watch?v=dQw4w9WgXcQ", None);
        assert!(hasil.is_err());
        // Handler-level: ID tanpa 11 karakter gagal tanpa satu pun request,
        // pesan dan reaksinya yang sama.
        let r = run(Stub::offline(), "https://youtube.com/watch?v=xxx");
        assert_eq!(text_of(&r), GAGAL);
        assert_eq!(reaksi(&r), Some("❌"));
    }

    fn media_body() -> Value {
        serde_json::json!({
            "status": true,
            "result": {"data": {"medias": [
                {"quality": "360p", "format": "360p [.mp4]", "locked": false,
                 "url": "https://rr1.googlevideo.com/v-360.mp4"},
                {"quality": "720p", "format": "720p [.mp4]", "locked": false,
                 "url": "https://rr1.googlevideo.com/v-720.mp4"},
                {"quality": "1080p", "format": "1080p [.mp4]", "locked": false,
                 "url": "https://rr1.googlevideo.com/v-1080.mp4"}
            ]}}
        })
    }

    fn ctx_dari(http: Arc<Stub>) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "ytmp4".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: "https://youtube.com/watch?v=dQw4w9WgXcQ".into(),
            args: vec!["https://youtube.com/watch?v=dQw4w9WgXcQ".into()],
            http,
            ..Default::default()
        }
    }

    #[test]
    fn fallback_izuka_memilih_resolusi_target() {
        let ctx = ctx_dari(Stub::per_backend(vec![("izuka", Some(media_body()))]));
        let kanonik = kanonik(&ctx.text).unwrap();
        assert_eq!(
            unduh_izuka(&ctx, &kanonik, Some(720)).unwrap().0,
            "https://rr1.googlevideo.com/v-720.mp4"
        );
    }

    #[test]
    fn fallback_izuka_target_di_atas_kapasitas_memilih_terbaik() {
        let ctx = ctx_dari(Stub::per_backend(vec![("izuka", Some(media_body()))]));
        let kanonik = kanonik(&ctx.text).unwrap();
        assert_eq!(
            unduh_izuka(&ctx, &kanonik, Some(2160)).unwrap().0,
            "https://rr1.googlevideo.com/v-1080.mp4"
        );
    }

    #[test]
    fn media_valid_menerima_video_dan_menolak_html() {
        let http = Stub::dengan_tipe(vec![("googlevideo", Some(Value::Null))], "video/mp4");
        assert!(media_valid(
            http.as_ref(),
            "https://rr1.googlevideo.com/a.mp4"
        ));
        let http = Stub::dengan_tipe(vec![("googlevideo", Some(Value::Null))], "text/html");
        assert!(!media_valid(
            http.as_ref(),
            "https://rr1.googlevideo.com/a.mp4"
        ));
    }

    #[test]
    fn fallback_memakai_izuka_lewat_jalur_utama() {
        let http = Stub::dengan_tipe(
            vec![
                ("izuka", Some(media_body())),
                ("googlevideo", Some(serde_json::json!({}))),
            ],
            "video/mp4",
        );
        let ctx = ctx_dari(http);
        let kanonik = kanonik(&ctx.text).unwrap();
        assert_eq!(
            fallback(&ctx, &kanonik, Some(720)).unwrap().0,
            "https://rr1.googlevideo.com/v-720.mp4"
        );
    }

    #[derive(Debug)]
    struct StubPlayer {
        len: String,
        izuka: Option<Value>,
        muxed: bool,
        seen: Mutex<Vec<String>>,
        terakhir: Mutex<Option<Value>>,
    }

    impl StubPlayer {
        fn baru(len: &str, izuka: Option<Value>) -> Arc<StubPlayer> {
            Arc::new(StubPlayer {
                len: len.to_string(),
                izuka,
                muxed: false,
                seen: Mutex::new(Vec::new()),
                terakhir: Mutex::new(None),
            })
        }
        fn muxed(len: &str) -> Arc<StubPlayer> {
            Arc::new(StubPlayer {
                len: len.to_string(),
                izuka: None,
                muxed: true,
                seen: Mutex::new(Vec::new()),
                terakhir: Mutex::new(None),
            })
        }
    }

    fn player_body(len: &str) -> Value {
        serde_json::json!({
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "formats": [],
                "adaptiveFormats": [
                    {"itag": 136, "height": 720, "mimeType": "video/mp4; codecs=\"avc1.4d401f\"",
                     "contentLength": len,
                     "url": "https://rr1.googlevideo.com/videoplayback?itag=136"},
                    {"itag": 140, "height": 0, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                     "contentLength": "3449447",
                     "url": "https://rr1.googlevideo.com/videoplayback?itag=140"}
                ]
            }
        })
    }

    fn player_body_muxed(len: &str) -> Value {
        serde_json::json!({
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "formats": [{
                    "itag": 18, "height": 360,
                    "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                    "contentLength": len,
                    "url": "https://rr1.googlevideo.com/videoplayback?itag=18"
                }],
                "adaptiveFormats": []
            }
        })
    }

    impl HttpGet for StubPlayer {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            let nilai = if url.contains("izuka") {
                self.izuka.clone().ok_or_else(|| HttpError {
                    message: "izuka offline".into(),
                })?
            } else if url.contains("googlevideo") {
                serde_json::json!({})
            } else {
                return Err(HttpError {
                    message: format!("URL tak dikenal stub player: {url}"),
                });
            };
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(nilai.to_string().into_bytes()),
                    mimetype: Some("application/json".into()),
                },
                headers: vec![("content-type".into(), "video/mp4".into())],
            })
        }
        fn post_json(&self, url: &str, body: &Value) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            if !url.contains("youtubei/v1/player") {
                return Err(HttpError {
                    message: "POST tak dikenal stub player".into(),
                });
            }
            *self.terakhir.lock().unwrap() = Some(body.clone());
            let nilai = if self.muxed {
                player_body_muxed(&self.len)
            } else {
                player_body(&self.len)
            }
            .to_string();
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(nilai.into_bytes()),
                    mimetype: Some("application/json".into()),
                },
                headers: vec![],
            })
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            Err(HttpError {
                message: "stub player tanpa post_form".into(),
            })
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            Err(HttpError {
                message: "stub player tanpa multipart".into(),
            })
        }
    }

    fn ctx_player(http: Arc<StubPlayer>, text: &str) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "ytmp4".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: text.into(),
            args: vec![text.into()],
            http,
            ..Default::default()
        }
    }

    #[test]
    fn flag_resolusi_memilih_target_yang_benar() {
        assert_eq!(
            target_dari("--hd https://youtu.be/x").unwrap().0,
            Some(1080)
        );
        assert_eq!(
            target_dari("--high https://youtu.be/x").unwrap().0,
            Some(2160)
        );
        assert_eq!(
            target_dari("--4k https://youtu.be/x").unwrap().0,
            Some(2160)
        );
        assert_eq!(target_dari("--max https://youtu.be/x").unwrap().0, None);
        assert_eq!(target_dari("--8k https://youtu.be/x").unwrap().0, None);
        assert_eq!(target_dari("https://youtu.be/x").unwrap().0, Some(720));
        assert!(target_dari("--typo https://youtu.be/x").is_err());
    }

    #[test]
    fn player_menerima_id_video_bukan_url() {
        let url = "https://youtube.com/watch?v=dQw4w9WgXcQ";
        let http = StubPlayer::baru("1000000", None);
        let ctx = ctx_player(http.clone(), url);
        proses(
            &ctx,
            Some(720),
            url,
            |_, _, _| Ok("temp/ytmp4_1.mp4".into()),
        )
        .unwrap();
        let body = http
            .terakhir
            .lock()
            .unwrap()
            .clone()
            .expect("player dipanggil");
        assert_eq!(body["videoId"], "dQw4w9WgXcQ");
    }

    #[test]
    fn ukuran_di_atas_batas_ditolak_tanpa_mux() {
        let url = "https://youtube.com/watch?v=dQw4w9WgXcQ";
        let ctx = ctx_player(StubPlayer::baru("209715200", None), url);
        let hasil = proses(&ctx, Some(720), url, |_, _, _| {
            panic!("mux tidak boleh dipanggil")
        });
        assert!(hasil.unwrap_err().contains("100 MiB"));
    }

    #[test]
    fn mux_berhasil_mengirim_video_dari_berkas() {
        let url = "https://youtube.com/watch?v=dQw4w9WgXcQ";
        let ctx = ctx_player(StubPlayer::baru("1000000", None), url);
        let hasil = proses(&ctx, Some(720), url, |video, audio, ext| {
            assert!(video.contains("googlevideo"));
            assert!(audio.contains("googlevideo"));
            assert_eq!(ext, "mp4");
            Ok("temp/ytmp4_1.mp4".into())
        })
        .unwrap();
        assert!(matches!(hasil, Reply::Video { media: Some(_), .. }));
    }

    #[test]
    fn mux_gagal_jatuh_ke_fallback() {
        let url = "https://youtube.com/watch?v=dQw4w9WgXcQ";
        let izuka = media_body();
        let ctx = ctx_player(StubPlayer::baru("1000000", Some(izuka)), url);
        let hasil = proses(&ctx, Some(720), url, |_, _, _| Err("HTTP 403".into())).unwrap();
        let Reply::Video { caption, .. } = hasil else {
            panic!("harus video");
        };
        assert!(caption.contains("720p"), "{caption}");
    }

    #[test]
    fn nama_temp_tidak_bentrok_pada_ms_sama() {
        assert_ne!(nama_temp("mp4", 1000), nama_temp("mp4", 1000));
    }

    #[test]
    fn muxed_melaporkan_resolusi_asli() {
        let url = "https://youtube.com/watch?v=dQw4w9WgXcQ";
        let ctx = ctx_player(StubPlayer::muxed("1000000"), url);
        let hasil = proses(&ctx, Some(720), url, |_, _, _| {
            panic!("mux tidak dipakai untuk muxed")
        })
        .unwrap();
        let Reply::Video { caption, .. } = hasil else {
            panic!("harus video");
        };
        assert!(caption.contains("360p"), "{caption}");
    }

    #[test]
    #[ignore = "uji jaringan YouTube MP4; set OKTZ_TEST_YTMP4_URL"]
    fn live_ytmp4_mengambil_video() {
        // Uji live padanan.
        use crate::download::live_test::{assert_media, env_required, live_ctx};

        let url = env_required("OKTZ_TEST_YTMP4_URL");
        let (http, ctx) = live_ctx("ytmp4", &url, vec![url.clone()]);
        let reply = (oktz_plugin_api::find("ytmp4").unwrap().handler)(ctx);
        assert_media(&reply, &["video"], &http);
    }
}
