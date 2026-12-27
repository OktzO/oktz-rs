//! All-in-one downloader lewat `oktz_scraper::aio`.

use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use serde_json::Value;

pub(crate) fn help(prefix: &str) -> String {
    crate::common::i18n_tr_fill("plugins.aio.k7d0d65f6dc", &[("p0", &format!("{}", prefix))])
}

const INVALID_URL: &str = "❌ URL tidak valid! Harus dimulai dengan http/https";
const NO_MEDIA: &str = "❌ Gagal mengambil media. Pastikan URL valid.";

/// Maksimal media per kiriman; sisanya diringkas satu baris teks. Sequence
/// tanpa batas berarti puluhan pesan untuk satu carousel/slide, dan
/// kegagalan kirim di tengah menghentikan sisanya tanpa penjelasan.
pub(crate) const MAKS_MEDIA: usize = 10;

/// Ambil semua URL http/https dari teks bebas (`.aio lihat <url> dong`
/// dan `.aio <url> caption` sama-sama jalan). Skema dan host dinormalkan
/// huruf kecil — host itu case-insensitive dan sebagian scraper
/// mencocokkan substring host apa adanya (`ttdown` menolak
/// `WWW.TIKTOK.COM`) — tapi path/query tidak disentuh karena
/// case-sensitive. Memakai ulang `ambil_semua_url` + `host_dari`.
fn urls_dari_teks(teks: &str) -> Vec<String> {
    crate::nsfw::web::ambil_semua_url(teks)
        .into_iter()
        .filter_map(|url| {
            let (skema, sisa) = url.split_once("://")?;
            let (otoritas, ekor) = match sisa.find(['/', '?', '#']) {
                Some(i) => sisa.split_at(i),
                None => (sisa, ""),
            };
            // Userinfo (jarang) dipertahankan apa adanya; host:port yang
            // di-lowercase hanya bagian host-nya.
            let (userinfo, hostport) = match otoritas.rsplit_once('@') {
                Some((u, h)) => (format!("{u}@"), h),
                None => (String::new(), otoritas),
            };
            let (host, port) = match hostport.split_once(':') {
                Some((h, p)) => (h, format!(":{p}")),
                None => (hostport, String::new()),
            };
            let url = format!(
                "{}://{userinfo}{}{port}{ekor}",
                skema.to_ascii_lowercase(),
                host.to_ascii_lowercase().trim_end_matches('.')
            );
            crate::common::host_dari(&url).map(|_| url)
        })
        .collect()
}

/// Ubah `media[]` hasil scraper jadi balasan: URL duplikat dan tipe tak
/// dikenal dibuang (bukan ditebak jadi gambar), caption hanya di media
/// pertama yang bisa membawa caption, maksimal [`MAKS_MEDIA`] media.
fn balasan_media(media: &[Value], judul: &str) -> Vec<Reply> {
    let mut terlihat = std::collections::HashSet::new();
    let valid: Vec<(&str, &str, &str)> = media
        .iter()
        .filter_map(|item| {
            let tipe = item.get("type").and_then(Value::as_str)?;
            if !matches!(tipe, "video" | "gif" | "audio" | "image") {
                return None;
            }
            let url = item.get("url").and_then(Value::as_str)?;
            // Hanya URL http/https berhost yang bisa diunduh pipeline.
            crate::common::host_dari(url)?;
            let kualitas = item.get("quality").and_then(Value::as_str).unwrap_or("");
            terlihat.insert(url).then_some((tipe, url, kualitas))
        })
        .collect();
    let total = valid.len();
    let mut caption_dipakai = false;
    let mut urutan: Vec<Reply> = valid
        .into_iter()
        .take(MAKS_MEDIA)
        .map(|(tipe, url, kualitas)| {
            let caption = if !caption_dipakai && tipe != "audio" {
                caption_dipakai = true;
                // Caption WA terbatas ~1024 karakter; judul post panjang
                // dipotong supaya kiriman pertama tidak gagal total.
                if judul.chars().count() > 1000 {
                    format!("{}…", judul.chars().take(1000).collect::<String>())
                } else {
                    judul.to_string()
                }
            } else {
                String::new()
            };
            let src = MediaSource::url(url);
            match tipe {
                "video" => Reply::video(src, caption),
                "gif" => Reply::video_gif(src, caption),
                // Savefbs bisa mengembalikan wav; jangan labeli mpeg.
                "audio" => Reply::audio(
                    src.with_mimetype(
                        if kualitas.eq_ignore_ascii_case("wav")
                            || url
                                .split(['?', '#'])
                                .next()
                                .is_some_and(|u| u.to_ascii_lowercase().ends_with(".wav"))
                        {
                            "audio/wav"
                        } else {
                            "audio/mpeg"
                        },
                    ),
                ),
                _ => Reply::image(src, caption),
            }
        })
        .collect();
    if total > MAKS_MEDIA {
        urutan.push(Reply::text(format!(
            "_…dan {} media lagi_",
            total - MAKS_MEDIA
        )));
    }
    urutan
}

#[plugin(
    name = "aio",
    alias = ["allinone", "download", "dl"],
    category = "download",
    description = "All in one downloader (IG, TikTok, FB, Twitter, YouTube, Pinterest, CapCut, dll)",
    usage = ".aio <url>",
    example = ".aio https://instagram.com/p/xxx",
    cooldown = 10,
    energi = 1,
    is_enabled = true,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn aio(ctx: Ctx) -> Reply {
    if ctx.text.trim().is_empty() {
        return Reply::text(help(&ctx.prefix));
    }
    let urls = urls_dari_teks(&ctx.text);
    if urls.is_empty() {
        return Reply::text(INVALID_URL);
    }
    // URL pertama yang platformnya dikenal yang dipakai, jadi URL lain
    // di depan link-nya tidak menghalangi. Platform tak dikenal adalah
    // kesalahan input, bukan kendala bot: jangan tampilkan template
    // error ☢ untuk itu.
    let Some(url) = urls
        .iter()
        .find(|u| oktz_scraper::aio::detect_platform(&*ctx.http, u).is_some())
    else {
        return Reply::text(NO_MEDIA).with_reaction("❌");
    };
    let url = url.clone();

    let hasil = oktz_scraper::aio::aiodl(&*ctx.http, &url);
    let Ok(result) = hasil else {
        return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
    };
    let Some(media) = result.get("media").and_then(Value::as_array) else {
        return Reply::text(NO_MEDIA).with_reaction("❌");
    };
    let judul = result.get("title").and_then(Value::as_str).unwrap_or("");
    let mut urutan = balasan_media(media, judul);
    if urutan.is_empty() {
        return Reply::text(NO_MEDIA).with_reaction("❌");
    }
    // Reaksi di akhir sequence: terkirim setelah media, bukan sebelumnya.
    urutan.push(Reply::reaction("✅"));
    Reply::sequence(urutan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpCall, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    /// Stub `call` berurutan — jalur scraper aio memakai `HttpCall::call`,
    /// bukan `get`, jadi stub lama yang hanya mengimplementasikan `get`
    /// tidak pernah bisa menguji jalur sukses.
    #[derive(Debug)]
    struct Stub {
        balasan: Mutex<Vec<Result<String, ()>>>,
        seen: Mutex<Vec<HttpCall>>,
    }

    impl Stub {
        fn antrean(daftar: Vec<Value>) -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Mutex::new(daftar.into_iter().map(|v| Ok(v.to_string())).collect()),
                seen: Mutex::new(Vec::new()),
            })
        }
        fn body(v: Value) -> Arc<Stub> {
            Self::antrean(vec![v])
        }
        fn offline() -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Mutex::new(vec![Err(())]),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for Stub {
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            let mut antrean = self.balasan.lock().unwrap();
            let isi = if antrean.is_empty() {
                Err(())
            } else {
                antrean.remove(0)
            };
            let text = isi.map_err(|()| HttpError {
                message: "offline".into(),
            })?;
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(text.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.call(&HttpCall::get(url))
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unimplemented!("scraper aio lewat call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("scraper aio lewat call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!("scraper aio lewat call")
        }
    }

    fn run(http: Arc<Stub>, text: &str) -> Reply {
        let ctx = Ctx {
            text: text.to_string(),
            args: text.split_whitespace().map(str::to_string).collect(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            prefix: ".".into(),
            command: "aio".into(),
            http,
            ..Ctx::default()
        };
        aio(ctx)
    }

    fn text_of(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }
    fn reaction_of(r: &Reply) -> Option<String> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji.clone()),
            _ => None,
        }
    }
    fn sequence_of(r: &Reply) -> Vec<Reply> {
        match r.without_mutations() {
            Reply::Sequence(list) => list.clone(),
            lain => panic!("harus sequence, dapat {lain:?}"),
        }
    }

    #[test]
    fn url_kosong_tampilkan_bantuan_tanpa_request() {
        let http = Stub::body(serde_json::json!({}));
        let r = run(http.clone(), "");
        assert_eq!(text_of(&r), help("."));
        assert_eq!(reaction_of(&r), None);
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn url_bukan_http_ditolak_tanpa_request() {
        for teks in [
            "belum-ada-protokol",
            "httpx://instagram.com/p/x",
            "ftp://x/y",
        ] {
            let http = Stub::body(serde_json::json!({}));
            let r = run(http.clone(), teks);
            assert_eq!(text_of(&r), INVALID_URL, "teks {teks}");
            assert!(http.seen.lock().unwrap().is_empty(), "teks {teks}");
        }
    }

    #[test]
    fn platform_tidak_dikenali_bukan_error_template_tanpa_request() {
        // Kesalahan input user, bukan kendala bot: bukan template ☢.
        let http = Stub::offline();
        let r = run(http.clone(), "https://contoh.example/x");
        assert_eq!(text_of(&r), NO_MEDIA);
        assert_eq!(reaction_of(&r), Some("❌".to_string()));
        assert!(http.seen.lock().unwrap().is_empty());

        // Host mirip platform juga tidak dikenal.
        let http = Stub::offline();
        let r = run(http.clone(), "https://notinstagram.com/p/x");
        assert_eq!(text_of(&r), NO_MEDIA);
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn url_di_tengah_teks_dan_skema_huruf_besar_diterima() {
        let capcut = serde_json::json!({
            "status": true,
            "title": "Template",
            "originalVideoUrl": "https://c/v.mp4"
        });
        for teks in [
            "lihat https://www.capcut.com/t/abc dong",
            "HTTPS://www.capcut.com/t/abc",
            "https://www.capcut.com/t/abc caption tambahan",
            // Host huruf besar dinormalkan (scraper mencocokkan substring).
            "https://WWW.CAPCUT.COM/t/abc",
            // URL tak dikenal di depan tidak menghalangi URL platform.
            "https://contoh.example/x https://www.capcut.com/t/abc",
        ] {
            let http = Stub::body(capcut.clone());
            let r = run(http.clone(), teks);
            let isi = sequence_of(&r);
            assert_eq!(isi.len(), 2, "video + reaksi, teks {teks}: {isi:?}");
            match &isi[0] {
                Reply::Video { media, caption, .. } => {
                    assert_eq!(
                        media.as_ref().unwrap(),
                        &MediaSource::url("https://c/v.mp4")
                    );
                    assert_eq!(caption, "Template");
                }
                lain => panic!("harus video, dapat {lain:?}"),
            }
            assert!(matches!(
                &isi[1],
                Reply::Reaction { emoji, .. } if emoji == "✅"
            ));
            // Yang dikirim ke backend hanya URL-nya, tanpa teks di sekitarnya.
            let seen = http.seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert!(
                seen[0].url.contains("capcut.com%2Ft%2Fabc")
                    && !seen[0].url.contains("dong")
                    && !seen[0].url.contains("caption"),
                "{}",
                seen[0].url
            );
        }
    }

    #[test]
    fn balasan_media_dedup_caption_sekali_dan_tipe_benar() {
        let media = serde_json::json!([
            { "type": "image", "url": "https://cdn/1.jpg" },
            { "type": "image", "url": "https://cdn/1.jpg" },
            { "type": "gif", "url": "https://cdn/g.mp4" },
            { "type": "audio", "url": "https://cdn/a.mp3" },
            { "type": "aneh", "url": "https://cdn/x.bin" },
            { "type": "video", "url": "bukan-url" },
            { "type": "video", "url": "" }
        ]);
        let isi = balasan_media(media.as_array().unwrap(), "Judul");
        assert_eq!(isi.len(), 3, "duplikat/aneh/bukan-url dibuang: {isi:?}");
        match &isi[0] {
            Reply::Image { caption, .. } => assert_eq!(caption, "Judul"),
            lain => panic!("harus image, dapat {lain:?}"),
        }
        match &isi[1] {
            Reply::Video {
                caption,
                gif_playback,
                ..
            } => {
                assert!(*gif_playback, "gif harus video_gif, bukan image");
                assert_eq!(caption, "", "caption hanya sekali");
            }
            lain => panic!("harus video gif, dapat {lain:?}"),
        }
        match &isi[2] {
            Reply::Audio { media, .. } => {
                assert_eq!(media.as_ref().unwrap().mimetype(), Some("audio/mpeg"));
            }
            lain => panic!("harus audio, dapat {lain:?}"),
        }
    }

    #[test]
    fn audio_wav_tidak_dilabeli_mpeg_dan_caption_panjang_dipotong() {
        let media = serde_json::json!([
            { "type": "audio", "url": "https://cdn/a.wav", "quality": "wav" },
            { "type": "image", "url": "https://cdn/1.jpg" }
        ]);
        let judul = "x".repeat(2000);
        let isi = balasan_media(media.as_array().unwrap(), &judul);
        match &isi[0] {
            Reply::Audio { media, .. } => {
                assert_eq!(media.as_ref().unwrap().mimetype(), Some("audio/wav"));
            }
            lain => panic!("harus audio, dapat {lain:?}"),
        }
        match &isi[1] {
            Reply::Image { caption, .. } => {
                assert_eq!(caption.chars().count(), 1001, "1000 + elipsis");
            }
            lain => panic!("harus image, dapat {lain:?}"),
        }
    }

    #[test]
    fn balasan_media_dibatasi_dengan_catatan_sisa() {
        let media: Vec<Value> = (0..13)
            .map(|i| serde_json::json!({ "type": "image", "url": format!("https://cdn/{i}.jpg") }))
            .collect();
        let isi = balasan_media(&media, "");
        assert_eq!(isi.len(), MAKS_MEDIA + 1);
        assert_eq!(text_of(isi.last().unwrap()), "_…dan 3 media lagi_");
    }
}
