//! `.richaudio` — kirim audio + cover sebagai rich response gaya Meta AI.

use std::time::{SystemTime, UNIX_EPOCH};

use oktz_plugin_api::{
    Ctx, HttpCall, IncomingKind, MediaSource, QuotedKind, Reply, RichMedia, RichMediaItem,
    RichMediaKind, plugin,
};

const COVER_PATH: &str = "media/menu.jpg";
const MAX_AUDIO_MB: usize = 16;
const MAX_AUDIO_SIZE: usize = MAX_AUDIO_MB * 1024 * 1024;

fn usage(prefix: &str, command: &str) -> String {
    format!(
        "Balas pesan audio atau beri URL mp3.\n\nContoh:\n*{}{} Judul Lagu* (sambil balas audio)\n*{}{} https://contoh.com/lagu.mp3 Judul Lagu*",
        prefix, command, prefix, command
    )
}

fn is_audio_mimetype(mimetype: Option<&str>) -> bool {
    mimetype.is_some_and(|m| m.to_ascii_lowercase().contains("audio"))
}

fn is_url(arg: Option<&String>) -> bool {
    arg.is_some_and(|s| {
        let s = s.to_ascii_lowercase();
        s.starts_with("http://") || s.starts_with("https://")
    })
}

fn split_title(title: &str, default_artist: &str) -> (String, String) {
    let mut title = title.trim().to_string();
    let mut artist = default_artist.to_string();
    if title.contains('|') {
        let mut parts = title.split('|');
        let head = parts.next().unwrap_or("").trim().to_string();
        let artist_baru = parts
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        title = head;
        if let Some(a) = artist_baru {
            artist = a;
        }
    }
    if title.is_empty() {
        title = "Audio".to_string();
    }
    (title, artist)
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn fetch_url(ctx: &Ctx, url: &str) -> Result<Vec<u8>, String> {
    let res = ctx
        .http
        .call(
            &HttpCall::get(url)
                .header("user-agent", "Mozilla/5.0")
                .with_timeout(30_000),
        )
        .map_err(|e| e.message)?;
    if res.status >= 400 {
        return Err(format!("HTTP {}", res.status));
    }
    Ok(res.body.bytes().to_vec())
}

/// `(mimetype, ekstensi path)` dari magic bytes gambar.
fn jenis_gambar(data: &[u8]) -> (&'static str, &'static str) {
    if data.starts_with(b"\x89PNG") {
        ("image/png", "png")
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        ("image/webp", "webp")
    } else {
        ("image/jpeg", "jpg")
    }
}

#[plugin(
    name = "richaudio",
    alias = ["audiorich"],
    category = "tools",
    description = "Kirim audio + cover sebagai rich response gaya Meta AI (podcast)",
    usage = ".richaudio <judul> | <artis>",
    example = ".richaudio Judul Lagu | Artis",
    cooldown = 5,
    energi = 0,
    is_enabled = true,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn richaudio(ctx: Ctx) -> Reply {
    let mut title = ctx.text.trim().to_string();
    let url = ctx.args.first().filter(|a| is_url(Some(a))).cloned();

    if url.is_some() {
        title = ctx
            .args
            .iter()
            .skip(1)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        title = title.trim().to_string();
    }

    let quoted_audio = ctx.quoted().is_some_and(|q| {
        matches!(q.kind, QuotedKind::Audio) || is_audio_mimetype(q.mimetype.as_deref())
    });
    let trigger_audio = ctx.media.as_ref().is_some_and(|m| {
        matches!(m.kind, IncomingKind::Audio) || is_audio_mimetype(m.mimetype.as_deref())
    });

    let default_artist = if ctx.config().bot.name.is_empty() {
        "Bot"
    } else {
        ctx.config().bot.name.as_str()
    };

    // `Judul | Artis` eksplisit; tanpa pipa, teks jadi query auto-play.
    let explicit = title
        .contains('|')
        .then(|| split_title(&title, default_artist));
    let query = explicit
        .as_ref()
        .map(|(t, a)| format!("{t} {a}"))
        .unwrap_or_else(|| title.clone());

    let mut auto_meta: Option<(String, String, String, String)> = None;
    let mut audio_mime = "audio/mpeg".to_string();

    let audio = if quoted_audio {
        ctx.download_quoted_media().map_err(|e| e.message)
    } else if ctx.quoted().is_none() && trigger_audio {
        ctx.download_media().map_err(|e| e.message)
    } else if let Some(url) = url.as_deref() {
        fetch_url(&ctx, url)
    } else if !query.is_empty() {
        match crate::search::play::cari_audio(&ctx, &query) {
            Ok((video, data, mime)) => {
                auto_meta = Some((
                    video.title,
                    video.author_name,
                    video.thumbnail,
                    video.video_id,
                ));
                audio_mime = mime;
                Ok(data)
            }
            Err(()) => return Reply::text(crate::search::play::GAGAL).with_reaction("😭"),
        }
    } else {
        Ok(Vec::new())
    };

    let audio_buf = match audio {
        Ok(b) => b,
        Err(e) => return Reply::text(format!("Gagal mengambil audio: {e}")),
    };

    if audio_buf.is_empty() {
        return Reply::text(usage(&ctx.prefix, &ctx.command));
    }
    if audio_buf.len() > MAX_AUDIO_SIZE {
        return Reply::text(format!("Audio terlalu besar, maksimal {MAX_AUDIO_MB} MB."));
    }

    let (auto_title_artist, album_urls) = match auto_meta {
        Some((t, a, thumb, video_id)) => {
            let mut urls = Vec::new();
            let id_sahih = video_id.len() == 11
                && video_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
            // Thumbnail YT Music 400x225; minta versi maxres dulu, fallback aslinya.
            if id_sahih && thumb.contains("i.ytimg.com") {
                urls.push(format!(
                    "https://i.ytimg.com/vi/{video_id}/maxresdefault.jpg"
                ));
            }
            if !thumb.is_empty() {
                urls.push(thumb);
            }
            (Some((t, a)), urls)
        }
        None => (None, Vec::new()),
    };
    let (title, artist) = match (explicit, auto_title_artist) {
        (Some(pair), _) => pair,
        (None, Some((t, a))) => {
            let t = t.trim();
            let a = a.trim();
            (
                if t.is_empty() {
                    "Audio".to_string()
                } else {
                    t.to_string()
                },
                if a.is_empty() {
                    default_artist.to_string()
                } else {
                    a.to_string()
                },
            )
        }
        (None, None) => split_title(&title, default_artist),
    };

    let stamp = now_ms();
    let alt = format!("{title} — {artist}");
    let audio_source = MediaSource::bytes(audio_buf).with_mimetype(audio_mime.clone());
    // Cover album dari thumbnail lagu; kalau gagal, pakai cover bawaan.
    let album_art = album_urls
        .iter()
        .find_map(|u| fetch_url(&ctx, u).ok().filter(|b| !b.is_empty()));
    let cover = album_art.or_else(|| ctx.berkas().baca(COVER_PATH).ok().filter(|b| !b.is_empty()));

    let audio_item = |path: String, alt: String| RichMediaItem {
        kind: RichMediaKind::Audio,
        source: audio_source.clone(),
        path,
        alt,
        mimetype: audio_mime.clone(),
    };

    let mut rich = RichMedia::baru(format!("Podcast pilihan dari {artist}."))
        .item(audio_item(
            format!("sandbox://workspace/your_files/jarvis/track-{stamp}.mp3"),
            alt.clone(),
        ))
        .item(audio_item(
            format!("sandbox://workspace/podcasts/podcast-track-{stamp}/podcast-track.mp3"),
            alt,
        ));

    if let Some(cover) = cover {
        let (image_mime, ext) = jenis_gambar(&cover);
        let cover_source = MediaSource::bytes(cover).with_mimetype(image_mime);
        let image_item = |path: String, alt: &str| RichMediaItem {
            kind: RichMediaKind::Image,
            source: cover_source.clone(),
            path,
            alt: alt.to_string(),
            mimetype: image_mime.to_string(),
        };
        rich = rich
            .item(image_item(
                format!("sandbox://workspace/podcasts/podcast-track-{stamp}/cover/cover.{ext}"),
                "Custom Cover",
            ))
            .item(image_item(
                format!("sandbox://workspace/imagine_media/{stamp}/image-{stamp}.{ext}"),
                "Custom Image",
            ));
    }

    Reply::RichMedia(Box::new(rich)).with_reaction("✅")
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use oktz_plugin_api::{
        HttpBody, HttpError, HttpGet, HttpResponse, MediaError, MediaFetch, MediaOrigin,
        QuotedMessage, berkas::Berkas,
    };

    use super::*;

    const ME: &str = "628111@s.whatsapp.net";

    #[derive(Debug, Default)]
    struct HttpStub {
        seen: Mutex<Vec<String>>,
        response: Option<(u16, Vec<u8>)>,
    }

    impl HttpGet for HttpStub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            match &self.response {
                Some((status, data)) => Ok(HttpResponse {
                    status: *status,
                    body: HttpBody::Bytes {
                        data: Arc::from(data.clone()),
                        mimetype: Some("audio/mpeg".into()),
                    },
                    headers: Vec::new(),
                }),
                None => Err(HttpError {
                    message: "offline".into(),
                }),
            }
        }
        fn post_json(&self, _: &str, _: &serde_json::Value) -> Result<HttpResponse, HttpError> {
            Err(HttpError {
                message: "offline".into(),
            })
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            Err(HttpError {
                message: "offline".into(),
            })
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            Err(HttpError {
                message: "offline".into(),
            })
        }
    }

    #[derive(Debug)]
    struct MediaStub(Vec<u8>);

    impl MediaFetch for MediaStub {
        fn download(&self, _: MediaOrigin) -> Result<Vec<u8>, MediaError> {
            Ok(self.0.clone())
        }
    }

    fn ctx() -> Ctx {
        Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "richaudio".into(),
            ..Ctx::default()
        }
    }

    fn rich(r: &Reply) -> &RichMedia {
        let Reply::Reaction { reply, .. } = r.without_mutations() else {
            panic!("harus bereaksi, dapat {r:?}");
        };
        let Reply::RichMedia(rich) = reply.as_ref() else {
            panic!("harus RichMedia, dapat {reply:?}");
        };
        rich
    }

    #[test]
    fn metadata_sesuai() {
        let p = oktz_plugin_api::find("richaudio").unwrap();
        assert_eq!(p.meta.name, "richaudio");
        assert_eq!(p.meta.alias, ["audiorich"]);
        assert_eq!(p.meta.category, "tools");
        assert_eq!(p.meta.usage, ".richaudio <judul> | <artis>");
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
    }

    #[test]
    fn tanpa_audio_menampilkan_cara_pakai() {
        let r = richaudio(ctx());
        assert_eq!(
            r.text_body().unwrap(),
            "Balas pesan audio atau beri URL mp3.\n\nContoh:\n*.richaudio Judul Lagu* (sambil balas audio)\n*.richaudio https://contoh.com/lagu.mp3 Judul Lagu*"
        );
    }

    #[test]
    fn judul_dan_artis_dipisah_dengan_pipa() {
        assert_eq!(
            split_title(" Lagu | Penyanyi ", "Bot"),
            ("Lagu".into(), "Penyanyi".into())
        );
        assert_eq!(
            split_title(" Lagu | ", "Bot"),
            ("Lagu".into(), "Bot".into())
        );
        assert_eq!(split_title(" | ", "Bot"), ("Audio".into(), "Bot".into()));
        assert_eq!(
            split_title("", "Oktz Bot"),
            ("Audio".into(), "Oktz Bot".into())
        );
    }

    #[test]
    fn url_diunduh_dan_menjadi_dua_audio() {
        let http = Arc::new(HttpStub {
            response: Some((200, b"ID3audio".to_vec())),
            ..Default::default()
        });
        let c = Ctx {
            http: http.clone(),
            text: "https://contoh.com/a.mp3 Lagu | Artis".into(),
            args: vec![
                "https://contoh.com/a.mp3".into(),
                "Lagu".into(),
                "|".into(),
                "Artis".into(),
            ],
            ..ctx()
        };
        let r = richaudio(c);
        let rm = rich(&r);
        assert_eq!(rm.caption, "Podcast pilihan dari Artis.");
        assert_eq!(rm.items.len(), 2);
        assert_eq!(rm.items[0].alt, "Lagu — Artis");
        assert_eq!(rm.items[1].alt, "Lagu — Artis");
        assert!(rm.items[0].path.contains("your_files/jarvis/track-"));
        assert!(rm.items[1].path.contains("podcasts/podcast-track-"));
        assert_eq!(
            http.seen.lock().unwrap().as_slice(),
            ["https://contoh.com/a.mp3"]
        );
    }

    #[test]
    fn cover_ditambahkan_dua_kali_bila_ada() {
        let berkas = Arc::new(oktz_plugin_api::berkas::BerkasPalsu::baru());
        berkas.tulis(COVER_PATH, b"jpeg").unwrap();

        let http = Arc::new(HttpStub {
            response: Some((200, b"ID3audio".to_vec())),
            ..Default::default()
        });
        let c = Ctx {
            http,
            args: vec!["https://contoh.com/a.mp3".into(), "Lagu".into()],
            text: "https://contoh.com/a.mp3 Lagu".into(),
            config: Arc::new(oktz_plugin_api::config::Runtime {
                bot: oktz_plugin_api::config::BotInfo {
                    name: "Oktz Bot".into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
            berkas,
            ..ctx()
        };
        let r = richaudio(c);
        let rm = rich(&r);
        assert_eq!(rm.caption, "Podcast pilihan dari Oktz Bot.");
        assert_eq!(rm.items.len(), 4);
        assert_eq!(rm.items[2].alt, "Custom Cover");
        assert_eq!(rm.items[3].alt, "Custom Image");
        assert_eq!(rm.items[2].mimetype, "image/jpeg");
    }

    #[test]
    fn audio_kutipan_diunduh_dari_media_fetch() {
        let quoted = QuotedMessage {
            id: "q1".into(),
            sender: ME.into(),
            chat: ME.into(),
            text: String::new(),
            kind: QuotedKind::Audio,
            mimetype: Some("audio/mpeg".into()),
            file_name: None,
            from_me: false,
            timestamp: 0,
        };
        let c = Ctx {
            quoted: Some(quoted),
            media_fetch: Arc::new(MediaStub(b"ID3audio".to_vec())),
            text: "Lagu | Artis".into(),
            ..ctx()
        };
        let rm_holder = richaudio(c);
        let rm = rich(&rm_holder);
        assert_eq!(rm.items.len(), 2);
        assert_eq!(rm.items[0].alt, "Lagu — Artis");
    }

    #[test]
    fn audio_lebih_dari_batas_ditolak() {
        let http = Arc::new(HttpStub {
            response: Some((200, vec![0u8; MAX_AUDIO_SIZE + 1])),
            ..Default::default()
        });
        let c = Ctx {
            http,
            args: vec!["https://contoh.com/a.mp3".into()],
            text: "https://contoh.com/a.mp3".into(),
            ..ctx()
        };
        let r = richaudio(c);
        assert_eq!(
            r.text_body().unwrap(),
            "Audio terlalu besar, maksimal 16 MB."
        );
    }

    #[test]
    fn error_http_menjadi_pesan_gagal() {
        let http = Arc::new(HttpStub {
            response: Some((404, Vec::new())),
            ..Default::default()
        });
        let c = Ctx {
            http,
            args: vec!["https://contoh.com/a.mp3".into()],
            text: "https://contoh.com/a.mp3".into(),
            ..ctx()
        };
        let r = richaudio(c);
        assert_eq!(r.text_body().unwrap(), "Gagal mengambil audio: HTTP 404");
    }

    /// Stub auto-play: YT Music kosong → pencarian YouTube → audio InnerTube.
    #[derive(Debug, Default)]
    struct AutoStub {
        seen: Mutex<Vec<String>>,
    }

    impl AutoStub {
        fn jawab(&self, url: &str) -> Result<HttpResponse, HttpError> {
            let (body, mime): (Vec<u8>, &str) = if url.contains("googlevideo") {
                (b"ID3data-audio-palsu".to_vec(), "audio/mpeg")
            } else if url.contains("i.ytimg.com") {
                (b"\xFF\xD8\xFF\xD9cover-album".to_vec(), "image/jpeg")
            } else if url.contains("music.youtube.com/youtubei/v1/search") {
                (br#"{"contents":{}}"#.to_vec(), "application/json")
            } else if url.contains("youtubei/v1/search") {
                (
                    br#"{"contents":{"tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[
      {"itemSectionRenderer":{"contents":[
        {"videoRenderer":{
          "videoId":"aaaaaaaaaaa",
          "title":{"runs":[{"text":"Lagu Uji"}]},
          "ownerText":{"runs":[{"text":"Channel Uji"}]},
          "viewCountText":{"simpleText":"1,234,567 views"},
          "publishedTimeText":{"simpleText":"2 years ago"},
          "lengthText":{"simpleText":"3:33"},
          "thumbnail":{"thumbnails":[{"url":"https://i.ytimg.com/vi/aaaaaaaaaaa/hq.jpg"}]},
          "detailedMetadataSnippets":[{"snippetText":{"runs":[{"text":"Deskripsi video."}]}}]
        }}
      ]}}
    ]}}}}]}}"#.to_vec(),
                    "application/json",
                )
            } else if url.contains("youtubei/v1/player") {
                (
                    br#"{"playabilityStatus":{"status":"OK"},"streamingData":{"formats":[],"adaptiveFormats":[{"itag":140,"mimeType":"audio/mp4; codecs=\"mp4a.40.2\"","contentLength":"3449447","url":"https://rr1.googlevideo.com/audioplayback?itag=140"}]}}"#.to_vec(),
                    "application/json",
                )
            } else {
                return Err(HttpError {
                    message: "offline".into(),
                });
            };
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(body.as_slice()),
                    mimetype: Some(mime.into()),
                },
                headers: Vec::new(),
            })
        }
    }

    impl HttpGet for AutoStub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            self.jawab(url)
        }
        fn post_json(&self, url: &str, _: &serde_json::Value) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            self.jawab(url)
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            Err(HttpError {
                message: "offline".into(),
            })
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            Err(HttpError {
                message: "offline".into(),
            })
        }
        fn call(&self, req: &oktz_plugin_api::HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.url.clone());
            self.jawab(&req.url)
        }
    }

    #[test]
    fn teks_lagu_otomatis_dicari_dan_diunduh() {
        let http = Arc::new(AutoStub::default());
        let c = Ctx {
            http: http.clone(),
            text: "Lagu Uji".into(),
            args: vec!["Lagu".into(), "Uji".into()],
            ..ctx()
        };
        let r = richaudio(c);
        let rm = rich(&r);
        assert_eq!(rm.caption, "Podcast pilihan dari Channel Uji.");
        assert_eq!(rm.items.len(), 4);
        assert_eq!(rm.items[0].alt, "Lagu Uji — Channel Uji");
        assert_eq!(rm.items[0].mimetype, "audio/mp4");
        assert_eq!(rm.items[2].alt, "Custom Cover");
        assert_eq!(rm.items[3].alt, "Custom Image");
        assert_eq!(rm.items[2].mimetype, "image/jpeg");
        assert!(rm.items[2].path.ends_with("/cover/cover.jpg"));
        assert!(rm.items[3].path.contains("/imagine_media/"));
        assert!(
            http.seen
                .lock()
                .unwrap()
                .iter()
                .any(|u| u.contains("googlevideo")),
            "audio InnerTube diunduh"
        );
        assert!(
            http.seen
                .lock()
                .unwrap()
                .iter()
                .any(|u| u.contains("i.ytimg.com")),
            "thumbnail album diunduh"
        );
    }

    #[test]
    fn judul_pipa_eksplisit_tetap_dipakai_saat_auto_play() {
        let http = Arc::new(AutoStub::default());
        let c = Ctx {
            http,
            text: "Judul Pilihan | Artis Pilihan".into(),
            args: vec![
                "Judul".into(),
                "Pilihan".into(),
                "|".into(),
                "Artis".into(),
                "Pilihan".into(),
            ],
            ..ctx()
        };
        let rm_holder = richaudio(c);
        let rm = rich(&rm_holder);
        assert_eq!(rm.caption, "Podcast pilihan dari Artis Pilihan.");
        assert_eq!(rm.items[0].alt, "Judul Pilihan — Artis Pilihan");
    }
}
