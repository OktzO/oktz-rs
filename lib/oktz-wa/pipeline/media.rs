//! Media download dan assembly wire.

use super::*;

/// Resolve [`MediaSource`] jadi byte. Satu-satunya tempat di pipeline yang
/// menyentuh disk atau jaringan — `oktz-plugin-api` tetap bebas I/O.
///
/// Kegagalan selalu error bertipe, tidak pernah `Ok(vec![])` diam-diam: byte
/// kosong akan terkirim ke CDN dan gagal jauh dari penyebabnya.
/// Batas unduhan media pipeline. Client WhatsApp default 2 GiB
/// (`DEFAULT_MAX_BODY_BYTES`) — satu video besar × semaphore pipeline
/// (8–32) cukup untuk menghabiskan RAM panel; 100 MB jauh di atas media
/// WA normal.
pub(super) const BATAS_UNDUHAN_MEDIA: usize = 100 * 1024 * 1024;

/// Agent khusus media URL. `UreqHttpClient` memaksa `max_redirects(0)` per
/// request demi refresh token media WhatsApp, jadi CDN seperti `googlevideo`
/// yang membalas 302 tidak pernah sampai ke byte-nya lewat jalur itu.
pub(super) fn agent_media() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(oktz_plugin_api::agent_publik)
}

pub(super) fn unduh_media_dengan(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, PipelineError> {
    let resp = agent.get(url).call().map_err(|e| {
        PipelineError::Media(i18n::log_fill(
            i18n_log::PIPELINE_MEDIA_FETCH_FAILED,
            &[("error", &e.to_string())],
        ))
    })?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(PipelineError::Media(i18n::log_fill(
            i18n_log::PIPELINE_MEDIA_FETCH_HTTP,
            &[("status", &status.to_string())],
        )));
    }
    let mut body = resp.into_body();
    let data = body
        .with_config()
        .limit((BATAS_UNDUHAN_MEDIA + 1) as u64)
        .read_to_vec()
        .map_err(|e| {
            PipelineError::Media(i18n::log_fill(
                i18n_log::PIPELINE_MEDIA_READ_FAILED,
                &[("error", &e.to_string())],
            ))
        })?;
    if data.is_empty() {
        return Err(PipelineError::Media(
            i18n::log_text(i18n_log::PIPELINE_MEDIA_EMPTY_BODY).to_string(),
        ));
    }
    if data.len() > BATAS_UNDUHAN_MEDIA {
        return Err(PipelineError::Media(i18n::log_fill(
            i18n_log::PIPELINE_MEDIA_DOWNLOAD_TOO_LARGE,
            &[("len", &data.len().to_string())],
        )));
    }
    Ok(data)
}

pub(super) fn unduh_media_url(url: &str) -> Result<Vec<u8>, PipelineError> {
    unduh_media_dengan(agent_media(), url)
}

pub(super) async fn proses_media_blocking<T, F>(data: Vec<u8>, f: F) -> Result<(Vec<u8>, T), String>
where
    T: Send + 'static,
    F: FnOnce(&[u8]) -> T + Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let hasil = f(&data);
        (data, hasil)
    })
    .await
    .map_err(|e| e.to_string())
}

pub(super) async fn load_media(source: &MediaSource) -> Result<Vec<u8>, PipelineError> {
    static IZIN_MUAT_MEDIA: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    let _izin = IZIN_MUAT_MEDIA
        .get_or_init(|| tokio::sync::Semaphore::new(4))
        .acquire()
        .await
        .ok();
    match source {
        MediaSource::Bytes { data, .. } => {
            if data.is_empty() {
                return Err(PipelineError::Media(
                    i18n::log_text(i18n_log::PIPELINE_MEDIA_BYTES_EMPTY).to_string(),
                ));
            }
            if data.len() > BATAS_UNDUHAN_MEDIA {
                return Err(PipelineError::Media(i18n::log_fill(
                    i18n_log::PIPELINE_MEDIA_SOURCE_TOO_LARGE,
                    &[("len", &data.len().to_string())],
                )));
            }
            Ok(data.to_vec())
        }
        // `tokio::fs`, bukan `std::fs` — `read` blocking di thread tokio
        // worker akan menahan seluruh dispatch event bot.
        MediaSource::Path { path, .. } => {
            let p = std::path::Path::new(path);
            // Tolak SEBELUM baca: file di atas batas tidak pernah masuk RAM.
            if let Ok(meta) = tokio::fs::metadata(p).await
                && meta.len() > BATAS_UNDUHAN_MEDIA as u64
            {
                return Err(PipelineError::Media(i18n::log_fill(
                    i18n_log::PIPELINE_MEDIA_FILE_TOO_LARGE,
                    &[("len", &meta.len().to_string())],
                )));
            }
            let data = tokio::fs::read(p).await.map_err(|e| {
                PipelineError::Media(i18n::log_fill(
                    i18n_log::PIPELINE_MEDIA_FILE_READ_FAILED,
                    &[("path", path), ("error", &e.to_string())],
                ))
            })?;
            if data.is_empty() {
                return Err(PipelineError::Media(i18n::log_fill(
                    i18n_log::PIPELINE_MEDIA_FILE_EMPTY,
                    &[("path", path)],
                )));
            }
            Ok(data)
        }
        MediaSource::Url { url, .. } => {
            let url = url.clone();
            tokio::task::spawn_blocking(move || unduh_media_url(&url))
                .await
                .map_err(|e| {
                    PipelineError::Media(i18n::log_fill(
                        i18n_log::PIPELINE_MEDIA_FETCH_FAILED,
                        &[("error", &e.to_string())],
                    ))
                })?
        }
    }
}

/// Sound sticker WA wajib dibungkus `audioStickerMessage` (field 134 → 1);
/// `stickerMessage.audioMessage` di pesan polos diabaikan klien.
pub(super) fn bungkus_audio_sticker(pesan: wa::Message) -> wa::Message {
    let mut dalam = wa::message::FutureProofMessage::default();
    dalam.message = MessageField::some(pesan);
    let mut luar = wa::Message::default();
    luar.audio_sticker_message = MessageField::some(dalam);
    luar
}

/// `UploadResponse` → `wa::Message` siap kirim.
///
/// Image memakai builder resmi library (`media::image_message`,
/// `whatsapp-rust/src/media.rs:67`) supaya tidak merakit sendiri field
/// CDN-nya. Untuk sticker library TIDAK menyediakan builder
/// (`media.rs:66-176` hanya `image_message`/`video_message`/
/// `document_message`/`audio_message`), jadi `stickerMessage` dirakit dari
/// `UploadResponse` dengan field yang sama seperti builder image
/// (`waproto/src/whatsapp.proto:1584-1609`).
pub(super) fn build_media_message(
    kind: MediaKind,
    up: UploadResponse,
    media: &PendingMedia,
) -> wa::Message {
    let mut ci = if media.mentions.is_empty() && media.quote.is_none() {
        None
    } else {
        Some(Box::new(context_info(
            &media.mentions,
            media.quote.as_ref(),
        )))
    };
    if let Some(opsi) = &media.sticker {
        if opsi.forwarded {
            let ci = ci.get_or_insert_with(|| Box::new(context_info(&[], None)));
            ci.is_forwarded = Some(true);
            ci.forwarding_score = Some(opsi.forwarding_score.unwrap_or(1));
        }
        if let Some(skor) = opsi.forwarding_score {
            let ci = ci.get_or_insert_with(|| Box::new(context_info(&[], None)));
            ci.forwarding_score = Some(skor);
        }
    }
    // WA menolak caption kosong; `Some("")` dikirim apa adanya.
    let caption = (!media.caption.is_empty()).then(|| media.caption.clone());
    // `fileLength` yang ditentukan plugin ditulis di atas nilai upload:
    // builder library selalu memakai `UploadResponse::file_length`.
    let override_length = |m: &mut wa::Message| {
        if let (Some(len), Some(dok)) = (media.file_length, m.document_message.as_option_mut()) {
            dok.file_length = Some(len);
        }
        if let (Some(w), Some(h)) = (media.width, media.height) {
            if let Some(img) = m.image_message.as_option_mut() {
                img.width = Some(w);
                img.height = Some(h);
            }
            if let Some(vid) = m.video_message.as_option_mut() {
                vid.width = Some(w);
                vid.height = Some(h);
            }
        }
    };
    let mut pesan = match kind {
        MediaKind::Image => image_message(up, image_options(media, caption, ci)),
        MediaKind::Video => video_message(up, video_options(media, caption, ci)),
        MediaKind::Audio => audio_message(up, audio_options(media, ci)),
        MediaKind::Document => document_message(up, document_options(media, caption, ci)),
        MediaKind::Sticker => {
            let mut stiker = wa::message::StickerMessage::default();
            stiker.url = Some(up.url);
            stiker.direct_path = Some(up.direct_path);
            stiker.media_key = Some(up.media_key.to_vec());
            stiker.file_sha256 = Some(up.file_sha256.to_vec());
            stiker.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
            stiker.file_length = Some(up.file_length);
            stiker.media_key_timestamp = Some(up.media_key_timestamp);
            stiker.mimetype = Some(media.source.mimetype().unwrap_or("image/webp").to_string());
            // Animasi sticker dideteksi klien dari chunk ANMF di file.
            stiker.is_animated = None;
            // Timestamp pengiriman sticker dalam milidetik.
            stiker.sticker_sent_ts = Some(now_ms());
            // `premium` dan `emojis` tidak ditulis ke proto: `ContextInfo`
            // tidak punya field `premium`, dan info pack sticker dibawa lewat
            // EXIF. Field wire tetap sama dengan klien resmi.
            stiker.context_info = ci.map_or_else(MessageField::none, |c| MessageField::some(*c));
            let mut m = wa::Message::default();
            m.sticker_message = MessageField::some(stiker);
            m
        }
    };
    override_length(&mut pesan);
    if let Some(vid) = pesan.video_message.as_option_mut() {
        if media.gif_playback {
            vid.gif_attribution = Some(wa::message::video_message::Attribution::NONE);
        }
        if vid.seconds.is_none() {
            vid.seconds = media.duration_seconds;
        }
    }
    pesan
}

/// Dimensi JPEG/PNG/WebP thumbnail — `Some((lebar, tinggi))`.
pub(super) fn dimensi_thumbnail(data: &[u8]) -> Option<(u32, u32)> {
    let g = oktz_plugin_api::gambar::sharp_thumbnail(data).ok()?;
    let m = g.metadata();
    Some((m.lebar, m.tinggi))
}

/// Field CDN dari upload `thumbnail-link` ditulis ke `extendedTextMessage`
/// yang sudah dirakit builder varian.
///
/// Dua pesan yang beda cabang, bukan satu nilai yang di-share: varian 4
/// mengisi field thumbnail pesan (WA menampilkannya sebagai gambar preview
/// link), varian 11 mengisi `faviconMMSMetadata` (ikon kecil di daftar chat).
/// Menukar keduanya berarti preview link kehilangan gambarnya.
pub(super) fn ukuran_pratinjau(
    dims: Option<(u32, u32)>,
    thumb: Option<&[u8]>,
) -> Option<(u32, u32)> {
    dims.or_else(|| thumb.and_then(dimensi_thumbnail))
}

pub(super) fn patch_preview(
    preview: PendingPreview,
    up: &UploadResponse,
    thumb: Option<Vec<u8>>,
    dims: Option<(u32, u32)>,
) -> wa::Message {
    let mut message = preview.message;
    let Some(ext) = message.extended_text_message.as_option_mut() else {
        return message;
    };
    if preview.favicon {
        let mut meta = wa::message::MMSThumbnailMetadata::default();
        meta.thumbnail_direct_path = Some(up.direct_path.clone());
        meta.thumbnail_sha256 = Some(up.file_sha256.to_vec());
        meta.thumbnail_enc_sha256 = Some(up.file_enc_sha256.to_vec());
        meta.media_key = Some(up.media_key.to_vec());
        meta.media_key_timestamp = Some(up.media_key_timestamp);
        // Upload tidak melaporkan dimensi; pakai ukuran kotak default.
        meta.thumbnail_height = Some(512);
        meta.thumbnail_width = Some(512);
        ext.favicon_mms_metadata = MessageField::some(meta);
    } else {
        ext.thumbnail_direct_path = Some(up.direct_path.clone());
        ext.thumbnail_sha256 = Some(up.file_sha256.to_vec());
        ext.thumbnail_enc_sha256 = Some(up.file_enc_sha256.to_vec());
        ext.media_key = Some(up.media_key.to_vec());
        ext.media_key_timestamp = Some(up.media_key_timestamp);
        if let Some((lebar, tinggi)) = ukuran_pratinjau(dims, thumb.as_deref()) {
            ext.thumbnail_width = Some(lebar);
            ext.thumbnail_height = Some(tinggi);
        }
        if let Some(t) = thumb {
            ext.jpeg_thumbnail = Some(t);
        }
    }
    message
}

/// Opsi per jenis media, dipisah dari `build_media_message` supaya bisa diuji
/// tanpa jaringan: `UploadResponse` itu `#[non_exhaustive]`, jadi tidak bisa
/// dibuat dari luar crate `whatsapp-rust`.
pub(super) fn thumb_fallback() -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode("/9j/4AAQSkZJRgABAQEASABIAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEDASIAAhEBAxEB/8QAFAABAAAAAAAAAAAAAAAAAAAAAP/EABQQAQAAAAAAAAAAAAAAAAAAAAD/xAAUAQEAAAAAAAAAAAAAAAAAAAAA/8QAFBEBAAAAAAAAAAAAAAAAAAAAAP/aAAwDAQACEQMRAD8AvwH/2Q==").ok()
}

pub(super) fn thumbnail_ffmpeg(
    biner: &std::path::Path,
    masukan: &std::path::Path,
    batas: std::time::Duration,
) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut anak = std::process::Command::new(biner)
        .arg("-nostdin")
        .arg("-ss")
        .arg("0")
        .arg("-i")
        .arg(masukan)
        .args(["-vframes", "1", "-vf", "scale=32:-1", "-f", "mjpeg", "-"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mulai = Instant::now();
    loop {
        match anak.try_wait() {
            Ok(Some(status)) => {
                let mut out = Vec::new();
                if let Some(mut stdout) = anak.stdout.take() {
                    stdout.read_to_end(&mut out).ok()?;
                }
                return (status.success() && !out.is_empty()).then_some(out);
            }
            Ok(None) => {
                if mulai.elapsed() >= batas {
                    let _ = anak.kill();
                    let _ = anak.wait();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(_) => {
                let _ = anak.kill();
                let _ = anak.wait();
                return None;
            }
        }
    }
}

pub(super) fn thumbnail_gambar(data: &[u8], lebar: u32, kualitas: u8) -> Option<Vec<u8>> {
    match oktz_plugin_api::gambar::sharp_thumbnail(data) {
        Ok(g) => {
            let meta = g.metadata();
            let tinggi =
                (lebar as u64 * meta.tinggi as u64 / meta.lebar.max(1) as u64).max(1) as u32;
            g.ubah_ukuran(lebar, tinggi).ke_jpeg(kualitas).ok()
        }
        Err(e) => {
            tracing::warn!(
                error = %e,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_THUMB_IMAGE_FALLBACK)
            );
            thumb_fallback()
        }
    }
}

pub(super) fn buat_thumbnail(data: &[u8], kind: MediaKind) -> Option<Vec<u8>> {
    match kind {
        MediaKind::Image | MediaKind::Document => thumbnail_gambar(data, 32, 50),
        MediaKind::Video => {
            // Header menu memakai file yang sama berulang kali. Cache kecil
            // berdasarkan hash isi mencegah tulis temp + spawn ffmpeg tiap
            // kirim; thumbnail 32px, jadi 32 entri tetap ringan.
            use std::collections::HashMap;
            use std::hash::{Hash, Hasher};
            static CACHE: std::sync::Mutex<Option<HashMap<(usize, u64), Option<Vec<u8>>>>> =
                std::sync::Mutex::new(None);
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            data.hash(&mut hasher);
            let kunci = (data.len(), hasher.finish());
            if let Ok(cache) = CACHE.lock()
                && let Some(hasil) = cache.as_ref().and_then(|c| c.get(&kunci))
            {
                return hasil.clone();
            }
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("oktz-thumb-{}-{}", std::process::id(), n));
            if std::fs::create_dir(&dir).is_err() {
                return thumb_fallback();
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            }
            let tmp = dir.join("masukan.mp4");
            let hasil = (|| -> Option<Vec<u8>> {
                use std::io::Write;
                let mut f = std::fs::File::create(&tmp).ok()?;
                f.write_all(data).ok()?;
                drop(f);
                let biner = oktz_plugin_api::ffmpeg::jalur_ffmpeg()
                    .unwrap_or_else(|| std::path::PathBuf::from("ffmpeg"));
                thumbnail_ffmpeg(&biner, &tmp, std::time::Duration::from_secs(20))
            })();
            let _ = std::fs::remove_dir_all(&dir);
            let hasil = match hasil {
                Some(out) => Some(out),
                None => {
                    tracing::warn!(
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_THUMB_VIDEO_FALLBACK)
                    );
                    thumb_fallback()
                }
            };
            if let Ok(mut cache) = CACHE.lock() {
                let cache = cache.get_or_insert_with(HashMap::new);
                if cache.len() >= 32 && !cache.contains_key(&kunci) {
                    cache.clear();
                }
                cache.insert(kunci, hasil.clone());
            }
            hasil
        }
        _ => None,
    }
}

/// Thumbnail link-preview — 320px, bukan `jpegThumbnail` media (32px).
pub(super) fn buat_thumbnail_pratinjau(data: &[u8]) -> Option<Vec<u8>> {
    thumbnail_gambar(data, 320, 75)
}

/// Metadata MP4 yang dibutuhkan proto `videoMessage`.
///
/// Baileys mengisi `seconds`/`width`/`height` dari file; builder
/// whatsapp-rust tidak. Tanpa dimensi, header video interaktif bisa
/// dirender sebagai kotak kosong/play manual sampai media selesai diunduh.
/// Parser ini hanya membaca box `moov` (`mvhd` + `trak/tkhd` + `hdlr`),
/// tidak mendekode frame dan tidak spawn ffmpeg.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MetadataVideo {
    pub width: u32,
    pub height: u32,
    pub seconds: u32,
}

fn kotak_mp4(data: &[u8]) -> Vec<(&[u8; 4], &[u8])> {
    let mut hasil = Vec::new();
    let mut offset = 0usize;
    // Cap box: file malformed 100 MB berisi box 8 byte tidak boleh
    // mengalokasikan Vec raksasa hanya untuk mencari `moov`.
    while offset + 8 <= data.len() && hasil.len() < 4096 {
        let ukuran32 = u32::from_be_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        let tipe: &[u8; 4] = data[offset + 4..offset + 8].try_into().unwrap();
        let (ukuran, header) = match ukuran32 {
            0 => (data.len() - offset, 8),
            1 => {
                if offset + 16 > data.len() {
                    break;
                }
                let besar = u64::from_be_bytes(data[offset + 8..offset + 16].try_into().unwrap());
                let Ok(besar) = usize::try_from(besar) else {
                    break;
                };
                (besar, 16)
            }
            n => (n, 8),
        };
        let Some(akhir) = offset.checked_add(ukuran) else {
            break;
        };
        if ukuran < header || akhir > data.len() {
            break;
        }
        hasil.push((tipe, &data[offset + header..akhir]));
        offset = akhir;
    }
    hasil
}

fn durasi_box(payload: &[u8]) -> Option<u32> {
    let versi = *payload.first()?;
    let (timescale, durasi) = if versi == 1 {
        if payload.len() < 32 {
            return None;
        }
        (
            u32::from_be_bytes(payload[20..24].try_into().ok()?) as u64,
            u64::from_be_bytes(payload[24..32].try_into().ok()?),
        )
    } else {
        if payload.len() < 20 {
            return None;
        }
        (
            u32::from_be_bytes(payload[12..16].try_into().ok()?) as u64,
            u32::from_be_bytes(payload[16..20].try_into().ok()?) as u64,
        )
    };
    if timescale == 0 || durasi == 0 {
        return None;
    }
    u32::try_from(durasi.div_ceil(timescale)).ok()
}

pub(super) fn metadata_mp4(data: &[u8]) -> Option<MetadataVideo> {
    let moov = kotak_mp4(data)
        .into_iter()
        .find(|(tipe, _)| *tipe == b"moov")?
        .1;
    let mut seconds = None;
    let mut terbaik_video: Option<(u32, u32)> = None;
    let mut terbaik_lain: Option<(u32, u32)> = None;
    for (tipe, payload) in kotak_mp4(moov) {
        match tipe {
            b"mvhd" => seconds = durasi_box(payload),
            b"trak" => {
                let mut dimensi = None;
                let mut handler_video = false;
                for (tipe_trak, payload_trak) in kotak_mp4(payload) {
                    match tipe_trak {
                        b"tkhd" if payload_trak.len() >= 8 => {
                            let akhir = &payload_trak[payload_trak.len() - 8..];
                            // Lebar/tinggi tkhd = fixed-point 16.16.
                            let width = u32::from_be_bytes(akhir[0..4].try_into().ok()?) >> 16;
                            let height = u32::from_be_bytes(akhir[4..8].try_into().ok()?) >> 16;
                            if width > 0 && height > 0 {
                                // Matrix tkhd 36 byte tepat sebelum
                                // width/height. Rotasi 90/270 menukar
                                // dimensi tampil dari dimensi simpan.
                                let rotasi = payload_trak.len() >= 44 && {
                                    let m = &payload_trak
                                        [payload_trak.len() - 44..payload_trak.len() - 8];
                                    let a = i32::from_be_bytes(m[0..4].try_into().unwrap());
                                    let b = i32::from_be_bytes(m[4..8].try_into().unwrap());
                                    let c = i32::from_be_bytes(m[12..16].try_into().unwrap());
                                    let d = i32::from_be_bytes(m[16..20].try_into().unwrap());
                                    a == 0 && d == 0 && b != 0 && c != 0
                                };
                                dimensi = Some(if rotasi {
                                    (height, width)
                                } else {
                                    (width, height)
                                });
                            }
                        }
                        b"mdia" => {
                            for (tipe_mdia, payload_mdia) in kotak_mp4(payload_trak) {
                                if tipe_mdia == b"hdlr" && payload_mdia.len() >= 12 {
                                    handler_video = &payload_mdia[8..12] == b"vide";
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(dimensi) = dimensi {
                    let terbaik = if handler_video {
                        &mut terbaik_video
                    } else {
                        &mut terbaik_lain
                    };
                    if terbaik.is_none_or(|lama| {
                        dimensi.0 as u64 * dimensi.1 as u64 > lama.0 as u64 * lama.1 as u64
                    }) {
                        *terbaik = Some(dimensi);
                    }
                }
            }
            _ => {}
        }
    }
    let (width, height) = terbaik_video.or(terbaik_lain)?;
    Some(MetadataVideo {
        width,
        height,
        seconds: seconds.unwrap_or(0),
    })
}

/// Lengkapi proto header video setelah upload: dimensi, durasi,
/// thumbnail, dan atribusi GIF kosong seperti WhatsApp Web/Baileys.
pub(super) fn lengkapi_video_header(
    msg: &mut wa::Message,
    metadata: Option<MetadataVideo>,
    thumbnail: Option<Vec<u8>>,
    gif_playback: bool,
) {
    let Some(vid) = msg.video_message.as_option_mut() else {
        return;
    };
    if let Some(metadata) = metadata {
        vid.width = Some(metadata.width);
        vid.height = Some(metadata.height);
        if metadata.seconds > 0 {
            vid.seconds = Some(metadata.seconds);
        }
    }
    if vid.jpeg_thumbnail.is_none() {
        vid.jpeg_thumbnail = thumbnail;
    }
    vid.gif_playback = Some(gif_playback);
    if gif_playback {
        vid.gif_attribution = Some(wa::message::video_message::Attribution::NONE);
    }
}

pub(super) fn dimensi_asli(data: &[u8]) -> Option<(u32, u32)> {
    oktz_plugin_api::gambar::dimensi(data).ok()
}

pub(super) fn image_options(
    media: &PendingMedia,
    caption: Option<String>,
    ci: Option<Box<wa::ContextInfo>>,
) -> ImageOptions {
    let mut o = ImageOptions::default();
    o.caption = caption;
    o.mimetype = media.source.mimetype().map(str::to_string);
    o.jpeg_thumbnail = media.jpeg_thumbnail.clone();
    o.context_info = ci;
    o
}

/// `video_message`; mimetype default `video/mp4`.
pub(super) fn video_options(
    media: &PendingMedia,
    caption: Option<String>,
    ci: Option<Box<wa::ContextInfo>>,
) -> VideoOptions {
    let mut o = VideoOptions::default();
    o.caption = caption;
    o.mimetype = media.source.mimetype().map(str::to_string);
    o.jpeg_thumbnail = media.jpeg_thumbnail.clone();
    o.duration_seconds = media.duration_seconds;
    o.gif_playback = Some(media.gif_playback);
    o.context_info = ci;
    o
}

/// `audio_message`. Mimetype default `audio/mpeg` bila sumber tidak
/// menyediakan mimetype.
pub(super) fn audio_options(
    media: &PendingMedia,
    ci: Option<Box<wa::ContextInfo>>,
) -> AudioOptions {
    let mut o = AudioOptions::default();
    o.mimetype = Some(media.source.mimetype().unwrap_or("audio/mpeg").to_string());
    o.duration_seconds = None;
    o.ptt = Some(media.ptt);
    o.waveform = None;
    o.context_info = ci;
    o
}

/// `document_message`. `fileName` default `"file"` dan mimetype default
/// `application/octet-stream`.
pub(super) fn document_options(
    media: &PendingMedia,
    caption: Option<String>,
    ci: Option<Box<wa::ContextInfo>>,
) -> DocumentOptions {
    let mut o = DocumentOptions::default();
    o.mimetype = Some(
        media
            .source
            .mimetype()
            .unwrap_or("application/octet-stream")
            .to_string(),
    );
    o.file_name = Some(
        media
            .file_name
            .clone()
            .unwrap_or_else(|| "file".to_string()),
    );
    o.title = None;
    o.caption = caption;
    o.page_count = None;
    o.jpeg_thumbnail = media.jpeg_thumbnail.clone();
    o.context_info = ci;
    o
}

pub(crate) fn context_info(mentions: &[String], quote: Option<&QuoteSource>) -> wa::ContextInfo {
    let mut ci = wa::ContextInfo::default();
    ci.mentioned_jid = mentions.to_vec();
    ci.quoted_message = quote
        .map(|q| MessageField::some(*q.message.clone()))
        .unwrap_or_default();
    // `stanzaId` kosong tidak dikirim: kutipan tanpa ID tetap harus valid
    // tanpa field kosong di wire.
    ci.stanza_id = quote.map(|q| q.stanza_id.clone()).filter(|s| !s.is_empty());
    ci.participant = quote.and_then(|q| q.participant.clone());
    ci
}

/// `contextInfo` untuk kartu native-flow.
///
/// Kartu hanya mengutip pemicu kalau plugin minta (`Kartu::with_quote`), dan
/// `quote_teks` menimpa quote pemicu dengan teks tetap.
pub(super) fn kartu_context_info(
    kartu: &oktz_plugin_api::kartu::Kartu,
    quote: Option<&QuoteSource>,
) -> Option<wa::ContextInfo> {
    let trigger = if kartu.quote { quote } else { None };
    let mut ci = context_info(&kartu.mentions, trigger);
    if let Some(teks) = &kartu.quote_teks {
        ci.quoted_message = MessageField::some(wa::Message::text(teks));
        ci.stanza_id = None;
        ci.participant = None;
    }
    if kartu.quote_order {
        let mut order = wa::message::OrderMessage::default();
        order.order_id = Some("WXX".into());
        order.thumbnail = reply_variant::order_thumbnail();
        order.item_count = Some(1);
        order.status = Some(OrderStatus::Inquiry);
        order.surface = Some(OrderSurface::Catalog);
        order.message = Some(kartu.body.clone());
        order.order_title = Some("System Notification".into());
        order.seller_jid = Some("0@s.whatsapp.net".into());
        order.token = Some("ARU1+".into());
        order.total_amount1000 = Some(1_000_000);
        order.total_currency_code = Some("IDR".into());
        order.message_version = Some(1);
        let mut quoted = wa::Message::default();
        quoted.order_message = MessageField::some(order);
        ci.quoted_message = MessageField::some(quoted);
        ci.stanza_id = None;
        ci.participant = Some("0@s.whatsapp.net".into());
    }
    if kartu.forwarded {
        ci.is_forwarded = Some(true);
    }
    if let Some(skor) = kartu.forwarding_score {
        ci.forwarding_score = Some(skor);
    }
    if let Some(participant) = &kartu.participant {
        ci.participant = Some(participant.clone());
    }
    if let Some(n) = &kartu.newsletter {
        let mut info = wa::context_info::ForwardedNewsletterMessageInfo::default();
        info.newsletter_jid = Some(n.jid.clone());
        info.newsletter_name = Some(n.name.clone());
        info.server_message_id = Some(n.server_message_id as i32);
        ci.forwarded_newsletter_message_info = MessageField::some(info);
    }
    if ci.mentioned_jid.is_empty()
        && ci.quoted_message.as_option().is_none()
        && ci.is_forwarded.is_none()
        && ci.participant.is_none()
        && kartu.newsletter.is_none()
    {
        None
    } else {
        Some(ci)
    }
}

/// `true` untuk balasan yang perjalanannya SELALU lewat jalur terurut
/// ([`Pipeline::deliver_reply`]) — `Sequence` dan `Reaction`. Untuk bentuk ini
/// tidak ada cabang "tidak dirender": sampai di sini berarti ada urutan yang
/// harus dijalankan, walau isinya ternyata `None` semua.
///
/// Dipakai `Outcome` supaya tetap sama seperti jalur lama, di mana
/// `Reply::Sequence`/`Reply::Reaction` mengembalikan `Sent`/`Denied` sementara
/// balasan tunggal yang tidak dirender jatuh ke `NotACommand`.
pub(super) fn is_ordered(reply: &Reply) -> bool {
    matches!(
        reply.without_mutations(),
        Reply::Sequence(_) | Reply::Reaction { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn proses_media_blocking_mengembalikan_data_dan_hasil() {
        let (data, hasil) = proses_media_blocking(vec![1, 2, 3], |b| b.to_vec())
            .await
            .unwrap();
        assert_eq!(data, vec![1, 2, 3]);
        assert_eq!(hasil, vec![1, 2, 3]);
    }
}
