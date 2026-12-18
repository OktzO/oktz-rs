//! Konversi voice note / audio ke teks

use oktz_plugin_api::registry::MultipartPart;
use oktz_plugin_api::{Ctx, HttpCall, Reply, plugin};

const ENDPOINT: &str = "https://api.groq.com/openai/v1/audio/transcriptions";

fn cara_pakai(prefix: &str) -> String {
    format!(
        "🎤 *ᴛʀᴀɴsᴋʀɪᴘ*\n\n\
         > Reply voice note atau audio untuk mengonversi ke teks\n\
         > Contoh: reply VN → ketik `{prefix}transkrip`"
    )
}

fn tanpa_kunci() -> &'static str {
    "❌ *ɢᴀɢᴀʟ*\n\n\
     > API Key Groq belum diatur\n\
     > Set di config.js → APIkey.groq\n\
     > Gratis di https://console.groq.com"
}

fn terlalu_kecil() -> &'static str {
    "❌ Audio terlalu kecil atau gagal diunduh"
}

fn tidak_terdeteksi() -> &'static str {
    "❌ Tidak dapat mendeteksi suara. Pastikan audio jelas dan tidak terlalu pendek."
}

fn kunci_invalid() -> &'static str {
    "❌ API Key Groq invalid. Cek config.js → APIkey.groq"
}

fn rate_limit() -> &'static str {
    "❌ Rate limit Groq tercapai. Coba lagi nanti."
}

/// Groq menerima Ogg/Opus, WAV, MP3, M4A, WebM — audio asli bisa dikirim
/// langsung, tanpa konversi WAV lewat ffmpeg.
fn berkas_audio(data: &[u8], mimetype: Option<&str>) -> (&'static str, &'static str) {
    if data.starts_with(b"OggS") {
        ("audio.ogg", "audio/ogg")
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE") {
        ("audio.wav", "audio/wav")
    } else if data.get(4..8) == Some(b"ftyp") {
        ("audio.m4a", "audio/mp4")
    } else if data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        ("audio.webm", "audio/webm")
    } else if data.starts_with(b"fLaC") {
        ("audio.flac", "audio/flac")
    } else if data.starts_with(b"ID3")
        || [0xfb, 0xf3, 0xf2]
            .iter()
            .any(|b| data.starts_with(&[0xff, *b]))
    {
        ("audio.mp3", "audio/mpeg")
    } else {
        match mimetype.unwrap_or_default() {
            m if m.contains("mpeg") || m.contains("mp3") => ("audio.mp3", "audio/mpeg"),
            m if m.contains("mp4") || m.contains("m4a") => ("audio.m4a", "audio/mp4"),
            m if m.contains("webm") => ("audio.webm", "audio/webm"),
            m if m.contains("flac") => ("audio.flac", "audio/flac"),
            _ => ("audio.ogg", "audio/ogg"),
        }
    }
}

/// `transcribeWithGroq`.
fn transcribe(
    ctx: &Ctx,
    audio: &[u8],
    nama: &str,
    mimetype: &str,
    api_key: &str,
) -> Result<String, u16> {
    let parts = vec![
        MultipartPart::file("file", nama, audio.to_vec()).with_mimetype(mimetype),
        MultipartPart::field("model", "whisper-large-v3"),
        MultipartPart::field("language", "id"),
        MultipartPart::field("response_format", "json"),
    ];
    let req = HttpCall::post(ENDPOINT)
        .header("Authorization", format!("Bearer {api_key}"))
        .multipart(parts)
        .terima_semua_status();
    let res = ctx.http.call(&req).map_err(|_| 0u16)?;
    if res.status >= 400 {
        return Err(res.status);
    }
    Ok(res
        .json()
        .and_then(|v| v.get("text").and_then(|t| t.as_str()).map(str::to_string))
        .unwrap_or_default())
}

#[plugin(
    name = "transkrip",
    alias = ["stt", "speechtotext", "transcribe"],
    category = "tools",
    description = "Konversi voice note / audio ke teks (Speech-to-Text)",
    usage = ".transkrip (reply voice note)",
    example = ".transkrip",
    cooldown = 10,
    energi = 2,
    is_owner = false,
    is_premium = false,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn transkrip(ctx: Ctx) -> Reply {
    // `const quoted = m.quoted || m`.
    let (is_audio, dari_pemicu, mimetype) = match ctx.quoted() {
        Some(q) => {
            let audio = matches!(q.kind, oktz_plugin_api::QuotedKind::Audio)
                || q.mimetype.as_deref().is_some_and(|m| m.contains("audio"));
            (audio, false, q.mimetype.as_deref())
        }
        None => {
            let mimetype = ctx.media.as_ref().and_then(|m| m.mimetype.as_deref());
            let audio = matches!(ctx.media_type(), Some("audioMessage"))
                || mimetype.is_some_and(|m| m.contains("audio"));
            (audio, true, mimetype)
        }
    };

    if !is_audio {
        return Reply::text(cara_pakai(&ctx.prefix));
    }

    let groq_key = ctx.config().api_keys.groq.clone();
    if groq_key.is_empty() {
        return Reply::text(tanpa_kunci());
    }

    let buffer = if dari_pemicu {
        ctx.download_media()
    } else {
        ctx.download_quoted_media()
    };
    let buffer = match buffer {
        Ok(b) => b,
        Err(_) => return Reply::text(crate::common::error_template(&ctx)).with_reaction("❌"),
    };
    if buffer.len() < 1000 {
        return Reply::text(terlalu_kecil()).with_reaction("❌");
    }

    let (nama, mimetype_groq) = berkas_audio(&buffer, mimetype);
    let teks = match transcribe(&ctx, &buffer, nama, mimetype_groq, &groq_key) {
        Ok(t) => t,
        Err(401) => return Reply::text(kunci_invalid()).with_reaction("❌"),
        Err(429) => return Reply::text(rate_limit()).with_reaction("❌"),
        Err(_) => return Reply::text(crate::common::error_template(&ctx)).with_reaction("❌"),
    };

    if teks.trim().is_empty() {
        return Reply::text(tidak_terdeteksi()).with_reaction("❌");
    }

    // `(buffer.length / 1024).toFixed(1)`.
    let ukuran = format!("{:.1}", buffer.len() as f64 / 1024.0);
    let balasan = ctx.tr_fill(
        "plugins.transkrip.k51402e7556",
        &[("p0", &teks.to_string()), ("p1", &ukuran.to_string())],
    );

    Reply::text(balasan).with_reaction("✅")
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{
        Ctx, MediaError, MediaFetch, MediaOrigin, QuotedKind, QuotedMessage, Reply as R,
    };
    use std::sync::{Arc, Mutex};

    const ME: &str = "628111@s.whatsapp.net";

    #[derive(Debug)]
    struct PartTercatat {
        nama: Option<String>,
        mimetype: Option<String>,
        isi: Vec<u8>,
    }

    #[derive(Debug, Default)]
    struct Stub {
        balasan: Mutex<Option<(u16, String)>>,
        seen: Mutex<Vec<String>>,
        parts: Mutex<Vec<PartTercatat>>,
    }

    impl Stub {
        fn offline() -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Mutex::new(None),
                seen: Mutex::new(Vec::new()),
                parts: Mutex::new(Vec::new()),
            })
        }

        fn dengan_jawaban(teks: &str) -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Mutex::new(Some((200, serde_json::json!({ "text": teks }).to_string()))),
                seen: Mutex::new(Vec::new()),
                parts: Mutex::new(Vec::new()),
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

    impl oktz_plugin_api::HttpGet for Stub {
        fn get(
            &self,
            url: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            Err(oktz_plugin_api::HttpError {
                message: "offline".into(),
            })
        }
        fn post_json(
            &self,
            url: &str,
            _: &serde_json::Value,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            Err(oktz_plugin_api::HttpError {
                message: "offline".into(),
            })
        }
        fn post_form(
            &self,
            url: &str,
            _: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            Err(oktz_plugin_api::HttpError {
                message: "offline".into(),
            })
        }
        fn post_multipart(
            &self,
            url: &str,
            _: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            Err(oktz_plugin_api::HttpError {
                message: "offline".into(),
            })
        }
        fn call(
            &self,
            req: &oktz_plugin_api::HttpCall,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            self.seen.lock().unwrap().push(req.url.clone());
            if req.url == ENDPOINT
                && let Some(oktz_plugin_api::HttpBody::Multipart(parts)) = &req.body
            {
                self.parts
                    .lock()
                    .unwrap()
                    .extend(parts.iter().map(|p| PartTercatat {
                        nama: p.file_name.clone(),
                        mimetype: p.mimetype.clone(),
                        isi: p.body.bytes().to_vec(),
                    }));
            }
            let guard = self.balasan.lock().unwrap();
            match guard.as_ref() {
                Some((kode, body)) => Ok(oktz_plugin_api::HttpResponse {
                    status: *kode,
                    body: oktz_plugin_api::HttpBody::Bytes {
                        data: Arc::from(body.clone().into_bytes()),
                        mimetype: None,
                    },
                    headers: Vec::new(),
                }),
                None => Err(oktz_plugin_api::HttpError {
                    message: "offline".into(),
                }),
            }
        }
    }

    fn ctx_dengan(http: Arc<Stub>, quoted: Option<QuotedMessage>, kunci: &str) -> Ctx {
        Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "transkrip".into(),
            quoted,
            http,
            config: Arc::new(oktz_plugin_api::config::Runtime {
                api_keys: oktz_plugin_api::config::ApiKeys {
                    groq: kunci.to_string(),
                    ..oktz_plugin_api::config::ApiKeys::default()
                },
                ..oktz_plugin_api::config::Runtime::default()
            }),
            ..Ctx::default()
        }
    }

    fn body(r: &R) -> String {
        r.text_body().expect("harus ada teks").to_string()
    }

    fn ctx_dengan_media(http: Arc<Stub>, media: Vec<u8>, kunci: &str) -> Ctx {
        let q = QuotedMessage {
            id: "q1".into(),
            sender: ME.into(),
            chat: ME.into(),
            text: String::new(),
            kind: QuotedKind::Audio,
            mimetype: Some("audio/ogg; codecs=opus".into()),
            file_name: None,
            from_me: false,
            timestamp: 0,
        };
        Ctx {
            media_fetch: Arc::new(MediaStub(media)),
            ..ctx_dengan(http, Some(q), kunci)
        }
    }

    #[test]
    fn format_berkas_m4a_dan_webm_dikenali_dari_header() {
        assert_eq!(berkas_audio(b"\0\0\0\x18ftypisom", None).0, "audio.m4a");
        assert_eq!(
            berkas_audio(&[0x1a, 0x45, 0xdf, 0xa3], None).0,
            "audio.webm"
        );
    }

    #[test]
    fn format_berkas_memakai_mimetype_bila_header_tidak_dikenal() {
        assert_eq!(berkas_audio(b"data", Some("audio/mpeg")).0, "audio.mp3");
        assert_eq!(berkas_audio(b"data", Some("audio/mp4")).0, "audio.m4a");
    }

    #[test]
    fn transkrip_mengirim_byte_asli_ke_groq() {
        let mut audio = b"OggS".to_vec();
        audio.extend(vec![0u8; 1200]);
        let http = Stub::dengan_jawaban("halo dunia");
        let r = transkrip(ctx_dengan_media(http.clone(), audio.clone(), "KUNCI"));
        let parts = http.parts.lock().unwrap();
        let berkas: Vec<_> = parts.iter().filter(|p| p.nama.is_some()).collect();
        assert_eq!(berkas.len(), 1, "satu bagian berkas harus dikirim");
        assert_eq!(berkas[0].nama.as_deref(), Some("audio.ogg"));
        assert_eq!(berkas[0].mimetype.as_deref(), Some("audio/ogg"));
        assert_eq!(berkas[0].isi, audio, "audio asli tidak boleh diubah");
        assert!(body(&r).contains("halo dunia"));
    }

    #[test]
    fn output_sama_dengan_js_bukan_audio() {
        let r = transkrip(ctx_dengan(Stub::offline(), None, ""));
        assert_eq!(
            body(&r),
            "🎤 *ᴛʀᴀɴsᴋʀɪᴘ*\n\n\
             > Reply voice note atau audio untuk mengonversi ke teks\n\
             > Contoh: reply VN → ketik `.transkrip`"
        );
    }

    #[test]
    fn output_sama_dengan_js_tanpa_kunci_groq() {
        let q = QuotedMessage {
            id: "q1".into(),
            sender: ME.into(),
            chat: ME.into(),
            text: String::new(),
            kind: QuotedKind::Audio,
            mimetype: Some("audio/ogg; codecs=opus".into()),
            file_name: None,
            from_me: false,
            timestamp: 0,
        };
        let r = transkrip(ctx_dengan(Stub::offline(), Some(q), ""));
        assert_eq!(
            body(&r),
            "❌ *ɢᴀɢᴀʟ*\n\n\
             > API Key Groq belum diatur\n\
             > Set di config.js → APIkey.groq\n\
             > Gratis di https://console.groq.com"
        );
    }

    #[test]
    fn audio_terlalu_kecil_memberi_pesan_yang_sama() {
        let q = QuotedMessage {
            id: "q1".into(),
            sender: ME.into(),
            chat: ME.into(),
            text: String::new(),
            kind: QuotedKind::Audio,
            mimetype: Some("audio/ogg; codecs=opus".into()),
            file_name: None,
            from_me: false,
            timestamp: 0,
        };
        assert_eq!(terlalu_kecil(), "❌ Audio terlalu kecil atau gagal diunduh");
        let r = transkrip(ctx_dengan(Stub::offline(), Some(q), "KUNCI"));
        assert!(body(&r).contains("lagi ada kendala"), "{}", body(&r));
    }

    #[test]
    fn endpoint_groq_benar() {
        assert_eq!(
            ENDPOINT,
            "https://api.groq.com/openai/v1/audio/transcriptions"
        );
    }
}
