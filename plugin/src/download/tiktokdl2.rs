//! Download video/slide TikTok tanpa watermark.

use oktz_plugin_api::{Ctx, HttpCall, MediaSource, Reply, plugin};
use serde_json::Value;

use super::tiktok::field;

/// Regex `/tiktok\.com|vt\.tiktok/i` tidak cocok.
pub(crate) const URL_TIDAK_VALID: &str = "❌ URL tidak valid. Gunakan link TikTok.";

/// Catatan saat kontennya cuma audio.
pub(crate) const NOTE_MP3: &str =
    "🍀 *NOTE*\n> Konten ini tidak memiliki video/slide, mengirim audio saja...";

/// UA unduhan video (Chrome 120, beda dari UA savett).
pub(crate) const UA_VIDEO: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36";

/// `Referer` unduhan video.
pub(crate) const REFERER_VIDEO: &str = "https://www.tiktok.com/";

/// Kartu pakai; `${m.prefix}` muncul dua kali.
pub(crate) fn bantuan(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.tiktok2.kbb210326aa",
        &[
            ("p0", &format!("{}", prefix)),
            ("p1", &format!("{}", prefix)),
        ],
    )
}

/// Caption. Stats dibaca dari hasil scraper (`stats` dari TikWM/rinn);
/// provider yang tidak membawa statistik tetap jatuh ke `-`.
/// Baris komentar memakai U+FFFD apa adanya dari versi awal (byte `ef bf bd`).
pub(crate) fn caption(hasil: &Value) -> String {
    let username = hasil
        .get("author")
        .and_then(|a| a.get("username"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("-");
    let stat = |kunci: &str| -> String {
        let v = field(hasil, &format!("stats.{kunci}"));
        if v.is_empty() || v == "-" {
            "-".to_string()
        } else {
            v
        }
    };
    crate::common::i18n_tr_fill(
        "plugins.tiktok2.k81c65f9633",
        &[
            ("p0", &format!("{}", username)),
            ("p1", &format!("{}", stat("views"))),
            ("p2", &format!("{}", stat("likes"))),
            ("p3", &format!("{}", stat("comment"))),
            ("p4", &format!("{}", stat("share"))),
            (
                "p5",
                &format!("{}", {
                    let d = field(hasil, "duration");
                    if d.is_empty() { "-".to_string() } else { d }
                }),
            ),
        ],
    )
}

/// `result.downloads.nowm[0]` — unduhan video TANPA
/// watermark pertama. `type` kosong/hilang dilewati: tanpa label, tidak
/// diketahui itu video atau bukan.
pub(crate) fn unduhan_video(hasil: &Value) -> Option<&Value> {
    hasil
        .get("downloads")
        .and_then(Value::as_array)?
        .iter()
        .find(|d| match d.get("type").and_then(Value::as_str) {
            Some(t) => !matches!(t, "watermark" | "mp3" | "audio" | "photo"),
            None => false,
        })
}

/// `result.slides` — pada port scraper, slide foto disimpan sebagai unduhan
/// bertipe `"photo"` (`oktz-scraper/src/tiktok.rs:532`).
pub(crate) fn unduhan_foto(hasil: &Value) -> Vec<&Value> {
    hasil
        .get("downloads")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|d| d.get("type").and_then(Value::as_str) == Some("photo"))
                .collect()
        })
        .unwrap_or_default()
}

/// `result.mp3[0]` — URL audio pertama.
pub(crate) fn unduhan_mp3(hasil: &Value) -> Option<&str> {
    hasil
        .get("downloads")
        .and_then(Value::as_array)?
        .iter()
        .find(|d| d.get("type").and_then(Value::as_str) == Some("mp3"))
        .and_then(|d| d.get("url"))
        .and_then(Value::as_str)
}

#[plugin(
    name = "tiktok2",
    commands = [
        "tt2",
    ],
    alias = ["tiktokdl2", "ttdown2"],
    category = "download",
    description = "Download video/slide TikTok tanpa watermark",
    usage = ".tiktok2 <url>",
    example = ".tiktok2 https://vt.tiktok.com/xxx",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn tiktokdl2(ctx: Ctx) -> Reply {
    let url = ctx.text.trim();
    if url.is_empty() {
        return Reply::text(bantuan(&ctx.prefix));
    }

    // `/tiktok\.com|vt\.tiktok/i` — pencocokan substring, bukan host.
    let kecil = url.to_lowercase();
    if !kecil.contains("tiktok.com") && !kecil.contains("vt.tiktok") {
        return Reply::text(crate::common::i18n_tr("plugins.tiktok2.k3d26fab256"));
    }

    // Keterbatasan: reaksi ⏱️ hilang — `Reply` hanya
    // membawa satu reaksi, jadi hanya reaksi penutup di bawah yang dikirim.

    // Catch membalas template error + reaksi ☢.
    let gagal = || Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");

    // Keterbatasan: versi awal cuma memakai savett; `ttdown` ditambahkan sebagai cadangan
    // (lihat header). Hapus `or_else` kalau ingin persis seperti versi awal.
    let hasil = match oktz_scraper::tiktok::ttdown_from_save_tt(&*ctx.http, url)
        .or_else(|_| oktz_scraper::tiktok::ttdown(&*ctx.http, url))
    {
        Ok(hasil) => hasil,
        Err(_) => return gagal(),
    };

    if let Some(video) = unduhan_video(&hasil) {
        // `axios.get(nowm[0])` dengan url kosong melempar di versi awal, jadi masuk
        // catch — bukan lanjut ke cabang mp3.
        let Some(alamat) = video
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
        else {
            return gagal();
        };
        let Ok(res) = ctx.http.call(
            &HttpCall::get(alamat)
                .header("User-Agent", UA_VIDEO)
                .header("Referer", REFERER_VIDEO),
        ) else {
            return gagal();
        };
        // axios melempar untuk 4xx/5xx.
        if !(200..300).contains(&res.status) {
            return gagal();
        }
        return Reply::video(
            MediaSource::bytes(res.body.bytes().to_vec()).with_mimetype("video/mp4"),
            caption(&hasil),
        )
        .with_reaction("✅");
    }

    // Cabang foto/slide.
    //
    // `Keterbatasan:` album slide butuh `albumMessage` + `relayMessage`
    // , tidak ada di kontrak `Reply`; slide dikirim
    // satu per satu sebagai gambar. Reaksi ✅ juga tidak bisa menempel
    // `Sequence` (pipeline melewati varian `Reaction`).
    let foto = unduhan_foto(&hasil);
    if !foto.is_empty() {
        let mut balasan = vec![Reply::text(ctx.tr_fill(
            "plugins.tiktok2.k8eb9abf30c",
            &[("p0", &format!("{}", foto.len()))],
        ))];
        for (i, slide) in foto.iter().enumerate() {
            // `if (!imgUrl) continue`: slide tanpa URL
            // dilewati, bukan dikirim sebagai `MediaSource::url("")` yang pasti
            // gagal fetch di pipeline.
            let Some(alamat) = slide
                .get("url")
                .and_then(Value::as_str)
                .filter(|u| !u.is_empty())
            else {
                continue;
            };
            // `caption: i === 0 ? caption: ''` — caption
            // menempel menurut indeks slide mentah, persis versi awal.
            let teks = if i == 0 {
                caption(&hasil)
            } else {
                String::new()
            };
            balasan.push(Reply::image(MediaSource::url(alamat.to_string()), teks));
        }
        // Semua slide gagal punya URL → `throw new Error('Gagal mengunduh
        // gambar slide')` → catch.
        if balasan.len() == 1 {
            return gagal();
        }
        // Audio MP3 menyusul album.
        if let Some(mp3) = unduhan_mp3(&hasil) {
            balasan.push(Reply::audio(
                MediaSource::url(mp3).with_mimetype("audio/mpeg"),
            ));
        }
        return Reply::sequence(balasan);
    }

    if let Some(mp3) = unduhan_mp3(&hasil) {
        // Keterbatasan: album slide butuh `albumMessage` + `relayMessage`
        // , tidak ada di kontrak `Reply`; cabang foto
        // diperlakukan seperti album kosong sehingga mendarat di note + audio
        // ini. Reaksi ✅ juga tidak bisa menempel
        // `Sequence` (pipeline melewati varian `Reaction`).
        return Reply::sequence(vec![
            Reply::text(NOTE_MP3),
            Reply::audio(MediaSource::url(mp3).with_mimetype("audio/mpeg")),
        ]);
    }

    // `throw new Error('Tidak ada media yang dapat diunduh')`.
    gagal()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpMethod, HttpResponse};
    use std::sync::{Arc, Mutex};

    const ME: &str = "628111@s.whatsapp.net";

    /// Caption yang diharapkan; baris komentar memuat U+FFFD seperti versi awal.
    const CAPTION_BUDI: &str = "✅ *Done kak*\n\n👤 *Budi*\n👁️ Views: - | ❤️ Likes: -\n\u{fffd} Comments: - | 🔗 Shares: -\n⏱️ Duration: -";
    const CAPTION_TOK: &str = "✅ *Done kak*\n\n👤 *Tok*\n👁️ Views: 1.234 | ❤️ Likes: 56\n\u{fffd} Comments: 7 | 🔗 Shares: 8\n⏱️ Duration: 12 Seconds";

    /// Hasil dengan stats lengkap (bentuk `ttdown`).
    fn hasil_tok() -> Value {
        serde_json::json!({
            "author": { "username": "Tok" },
            "duration": "12 Seconds",
            "stats": { "views": "1.234", "likes": "56", "comment": "7", "share": "8" }
        })
    }

    /// Caption untuk balasan TikWM stub di bawah: stats nol (stub tak bawa
    /// statistics) + `duration: 30` (detik mentah → "30 Seconds").
    const CAPTION_TOK_STUB: &str = "✅ *Done kak*\n\n👤 *Tok*\n👁️ Views: 0 | ❤️ Likes: 0\n\u{fffd} Comments: 0 | 🔗 Shares: 0\n⏱️ Duration: 30 Seconds";

    /// Balasan TikWM: `play` → nowatermark.
    const TIKWM_VIDEO: &str = r#"{"code":0,"data":{"title":"Judul","duration":30,"play":"/sd.mp4","music":"/m.mp3","author":{"nickname":"Tok"}}}"#;
    /// `(status, body, headers)` per permintaan.
    type Balasan = (u16, String, Vec<(String, String)>);

    /// Halaman token savett: csrf + cookie yang dipotong di `;`.
    fn halaman_token() -> Balasan {
        (
            200,
            r#"<input name="csrf_token" value="TOKENSAYA">"#.to_string(),
            vec![("set-cookie".to_string(), "sess=1; Path=/".to_string())],
        )
    }

    /// Halaman hasil savett berisi satu opsi MP4 tanpa watermark.
    fn halaman_video() -> Balasan {
        (
            200,
            r#"<div id="video-info"><h3>  Budi  </h3></div>
               <select id="formatselect">
                 <option value="{&quot;URL&quot;:[&quot;https://cdn.example/v.mp4&quot;]}">MP4 720p</option>
               </select>"#
                .to_string(),
            Vec::new(),
        )
    }

    /// Halaman hasil savett berisi slide + satu opsi MP3.
    fn halaman_foto_dan_mp3() -> Balasan {
        (
            200,
            r#"<div class="carousel-item" data-data="{&quot;URL&quot;:[&quot;https://cdn.example/1.jpg&quot;]}"></div>
               <select id="formatselect">
                 <option value="{&quot;URL&quot;:[&quot;https://cdn.example/a.mp3&quot;]}">MP3 Audio</option>
               </select>"#
                .to_string(),
            Vec::new(),
        )
    }

    /// Halaman hasil savett berisi slide tanpa opsi MP3.
    fn halaman_foto_saja() -> Balasan {
        (
            200,
            r#"<div class="carousel-item" data-data="{&quot;URL&quot;:[&quot;https://cdn.example/1.jpg&quot;]}"></div>"#
                .to_string(),
            Vec::new(),
        )
    }

    /// HTTP stub tanpa jaringan: balasan berurutan, habis berarti offline.
    #[derive(Debug)]
    struct Stub {
        balasan: Mutex<Vec<Balasan>>,
        hitung: Mutex<usize>,
        panggilan: Mutex<Vec<HttpCall>>,
    }

    impl Stub {
        fn baru(balasan: Vec<Balasan>) -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Mutex::new(balasan),
                hitung: Mutex::new(0),
                panggilan: Mutex::new(Vec::new()),
            })
        }

        fn offline() -> Arc<Stub> {
            Stub::baru(Vec::new())
        }
    }

    impl HttpGet for Stub {
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.panggilan.lock().unwrap().push(req.clone());
            let i = {
                let mut hitung = self.hitung.lock().unwrap();
                let i = *hitung;
                *hitung += 1;
                i
            };
            match self.balasan.lock().unwrap().get(i).cloned() {
                Some((status, teks, headers)) => Ok(HttpResponse {
                    status,
                    body: HttpBody::Bytes {
                        data: Arc::from(teks.into_bytes()),
                        mimetype: None,
                    },
                    headers,
                }),
                None => Err(HttpError {
                    message: "offline".into(),
                }),
            }
        }
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.call(&HttpCall::get(url))
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!("pakai call")
        }
    }

    fn cari_header(p: &HttpCall, nama: &str) -> Option<String> {
        p.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.clone())
    }

    fn run(http: Arc<Stub>, text: &str) -> Reply {
        let ctx = Ctx {
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "tiktok2".into(),
            http,
            ..Default::default()
        };
        (oktz_plugin_api::find("tiktok2").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn reaction_of(r: &Reply) -> Option<&str> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji),
            _ => None,
        }
    }

    /// `without_mutations` hanya membuang `Mutate`, jadi `Reaction { reply }`
    /// masih harus dibuka satu lapis.
    fn isi(r: &Reply) -> &Reply {
        match r.without_mutations() {
            Reply::Reaction { reply, .. } => reply.as_ref(),
            lain => lain,
        }
    }

    /// Daftar isi `Reply::Sequence` (dibuka dari reaksi kalau ada).
    fn urutan(r: &Reply) -> &[Reply] {
        match isi(r) {
            Reply::Sequence(list) => list,
            lain => panic!("harus sequence, dapat {lain:?}"),
        }
    }

    #[test]
    fn terdaftar_dengan_config_js() {
        let p = oktz_plugin_api::find("tiktok2").unwrap();
        assert_eq!(p.meta.name, "tiktok2");
        assert_eq!(p.meta.commands, ["tt2"]);
        assert_eq!(p.meta.alias, ["tiktokdl2", "ttdown2"]);
        assert_eq!(p.meta.category, "download");
        assert_eq!(
            p.meta.description,
            "Download video/slide TikTok tanpa watermark"
        );
        assert_eq!(p.meta.usage, ".tiktok2 <url>");
        assert_eq!(p.meta.example, ".tiktok2 https://vt.tiktok.com/xxx");
        assert_eq!(p.meta.cooldown, 10);
        assert_eq!(p.meta.energi, 1);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
        assert!(!p.meta.is_admin && !p.meta.is_bot_admin);
    }

    #[test]
    fn semua_alias_menunjuk_plugin_ini() {
        for a in ["tt2", "tiktokdl2", "ttdown2"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "tiktok2");
        }
    }

    #[test]
    fn argumen_kosong_atau_spasi_menampilkan_kartu_pakai() {
        for text in ["", "   "] {
            let http = Stub::offline();
            let r = run(http.clone(), text);
            assert_eq!(text_of(&r), bantuan("."), "input {text:?}");
            assert_eq!(reaction_of(&r), None, "input {text:?}");
            assert!(http.panggilan.lock().unwrap().is_empty(), "input {text:?}");
        }
    }

    #[test]
    fn url_bukan_tiktok_ditolak_tanpa_jaringan() {
        for text in [
            "https://contoh.example/video",
            "tiktok",
            "youtube.com/watch?v=1",
        ] {
            let http = Stub::offline();
            let r = run(http.clone(), text);
            assert_eq!(text_of(&r), URL_TIDAK_VALID, "input {text:?}");
            assert_eq!(reaction_of(&r), None, "input {text:?}");
            assert!(http.panggilan.lock().unwrap().is_empty(), "input {text:?}");
        }
    }

    #[test]
    fn url_hanya_perlu_memuat_penanda_tiktok_tanpa_peka_huruf_besar_kecil() {
        // `/tiktok\.com|vt\.tiktok/i` — pencocokan substring di teks
        // sudah di-trim, jadi host aneh dan huruf besar pun lolos.
        for text in [
            "https://www.tiktok.com/@budi/video/1",
            "https://vt.tiktok.com/abc",
            "https://contoh.example/?u=tiktok.com",
            "  HTTPS://VT.TIKTOK.COM/ABC  ",
        ] {
            let r = run(Stub::offline(), text);
            assert_ne!(text_of(&r), URL_TIDAK_VALID, "input {text:?} harus lolos");
            assert_eq!(reaction_of(&r), Some("☢"), "input {text:?}");
        }
    }

    #[test]
    fn kartu_pakai_memuat_prefix_dua_kali() {
        let teks = bantuan("#");
        assert_eq!(teks.matches("#tiktok2").count(), 2);
        assert!(teks.starts_with("╭┈┈⬡「 🎵 *ᴛɪᴋᴛᴏᴋ ᴅᴏᴡɴʟᴏᴀᴅ* 」"));
        assert!(teks.ends_with("> Contoh: #tiktok2 https://vt.tiktok.com/xxx"));
    }

    #[test]
    fn video_savett_dikirim_dengan_caption_dan_header_js() {
        let http = Stub::baru(vec![
            halaman_token(),
            halaman_video(),
            (200, "VIDEO".to_string(), Vec::new()),
        ]);
        let r = run(http.clone(), "https://www.tiktok.com/@budi/video/1");
        assert_eq!(reaction_of(&r), Some("✅"));
        match isi(&r) {
            Reply::Video { media, caption, .. } => {
                assert_eq!(caption, CAPTION_BUDI);
                assert_eq!(
                    media,
                    &Some(MediaSource::bytes(b"VIDEO".to_vec()).with_mimetype("video/mp4"))
                );
            }
            lain => panic!("harus video, dapat {lain:?}"),
        }
        let p = http.panggilan.lock().unwrap();
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].url, "https://savett.cc/en1/download");
        assert_eq!(p[2].method, HttpMethod::Get);
        assert_eq!(p[2].url, "https://cdn.example/v.mp4");
        assert_eq!(cari_header(&p[2], "user-agent").as_deref(), Some(UA_VIDEO));
        assert_eq!(
            cari_header(&p[2], "referer").as_deref(),
            Some(REFERER_VIDEO)
        );
    }

    #[test]
    fn unduhan_video_gagal_http_masuk_catch() {
        let http = Stub::baru(vec![
            halaman_token(),
            halaman_video(),
            (500, "gagal".to_string(), Vec::new()),
        ]);
        let r = run(http, "https://www.tiktok.com/@budi/video/1");
        assert_eq!(
            text_of(&r),
            crate::common::error_template_bawaan(".", "tiktok2")
        );
        assert_eq!(reaction_of(&r), Some("☢"));
    }

    #[test]
    fn foto_dan_mp3_mengirim_slide_lalu_audio_tanpa_reaksi() {
        let http = Stub::baru(vec![halaman_token(), halaman_foto_dan_mp3()]);
        let r = run(http.clone(), "https://www.tiktok.com/@budi/photo/1");
        assert_eq!(reaction_of(&r), None, "reaksi ✅ hilang di dalam Sequence");
        let bagian = urutan(&r);
        assert_eq!(bagian.len(), 3);
        assert_eq!(
            bagian[0].without_mutations().text_body(),
            Some("📸 *Mengirim 1 slide...*")
        );
        match bagian[1].without_mutations() {
            Reply::Image { media, .. } => {
                assert_eq!(media, &Some(MediaSource::url("https://cdn.example/1.jpg")))
            }
            lain => panic!("harus image, dapat {lain:?}"),
        }
        match bagian[2].without_mutations() {
            Reply::Audio { media, .. } => assert_eq!(
                media,
                &Some(MediaSource::url("https://cdn.example/a.mp3").with_mimetype("audio/mpeg"))
            ),
            lain => panic!("harus audio, dapat {lain:?}"),
        }
        assert_eq!(http.panggilan.lock().unwrap().len(), 2);
    }

    #[test]
    fn foto_tanpa_mp3_mengirim_slide() {
        let http = Stub::baru(vec![halaman_token(), halaman_foto_saja()]);
        let r = run(http.clone(), "https://www.tiktok.com/@budi/photo/1");
        let bagian = urutan(&r);
        assert_eq!(bagian.len(), 2);
        assert_eq!(
            bagian[0].without_mutations().text_body(),
            Some("📸 *Mengirim 1 slide...*")
        );
        match bagian[1].without_mutations() {
            Reply::Image { media, .. } => {
                assert_eq!(media, &Some(MediaSource::url("https://cdn.example/1.jpg")))
            }
            lain => panic!("harus image, dapat {lain:?}"),
        }
        assert_eq!(reaction_of(&r), None);
        assert_eq!(http.panggilan.lock().unwrap().len(), 2);
    }

    #[test]
    fn savett_gagal_jatuh_ke_ttdown() {
        let http = Stub::baru(vec![
            (200, "<p>tanpa form</p>".to_string(), Vec::new()),
            // Provider pertama di `ttdown` sekarang rinn; paksa gagal dulu.
            (
                200,
                r#"{"status":false,"message":"x"}"#.to_string(),
                Vec::new(),
            ),
            (200, TIKWM_VIDEO.to_string(), Vec::new()),
            (200, "VIDEO".to_string(), Vec::new()),
        ]);
        let r = run(http.clone(), "https://www.tiktok.com/@tok/video/2");
        assert_eq!(reaction_of(&r), Some("✅"));
        match isi(&r) {
            Reply::Video { media, caption, .. } => {
                assert_eq!(caption, CAPTION_TOK_STUB);
                assert_eq!(
                    media,
                    &Some(MediaSource::bytes(b"VIDEO".to_vec()).with_mimetype("video/mp4"))
                );
            }
            lain => panic!("harus video, dapat {lain:?}"),
        }
        let p = http.panggilan.lock().unwrap();
        assert_eq!(p.len(), 4);
        assert!(
            p[1].url
                .starts_with("https://apiii-xrina.my.id/download/tiktok2?url="),
            "provider pertama harus rinn, dapat {}",
            p[1].url
        );
        assert!(
            p[2].url.starts_with("https://www.tikwm.com/api/?url="),
            "provider cadangan dipakai, dapat {}",
            p[2].url
        );
        assert_eq!(p[3].url, "https://www.tikwm.com/sd.mp4");
    }

    #[test]
    fn semua_provider_gagal_masuk_catch() {
        let http = Stub::offline();
        let r = run(http.clone(), "https://www.tiktok.com/@budi/video/1");
        assert_eq!(
            text_of(&r),
            crate::common::error_template_bawaan(".", "tiktok2")
        );
        assert_eq!(reaction_of(&r), Some("☢"));
        // Urutannya: token savett, rinn, TikWM, savett, YuuLabs, MusicalDown —
        // url panjang tidak punya varian `resolved`, jadi tepat 6 percobaan.
        assert_eq!(http.panggilan.lock().unwrap().len(), 6);
    }

    #[test]
    fn caption_memakai_username_atau_strip() {
        let dengan = serde_json::json!({ "author": { "username": "Budi" } });
        assert_eq!(caption(&dengan), CAPTION_BUDI);
        // Stats lengkap ikut tampil (tikwm/rinn).
        assert_eq!(caption(&hasil_tok()), CAPTION_TOK);
        // memuat U+FFFD (byte ef bf bd) sebelum " Comments:".
        assert!(
            caption(&dengan)
                .as_bytes()
                .windows(3)
                .any(|w| w == b"\xef\xbf\xbd"),
            "caption harus memuat U+FFFD seperti JS"
        );
        for h in [
            serde_json::json!({}),
            serde_json::json!({ "author": {} }),
            serde_json::json!({ "author": { "username": "" } }),
            serde_json::json!({ "author": { "username": null } }),
        ] {
            assert!(caption(&h).contains("👤 *-*"), "bentuk {h}");
        }
    }

    #[test]
    fn unduhan_video_melewati_watermark_mp3_dan_foto() {
        let hasil = serde_json::json!({
            "downloads": [
                { "type": "watermark", "url": "https://a/wm.mp4" },
                { "type": "mp3", "url": "https://a/m.mp3" },
                { "type": "photo", "url": "https://a/1.jpg" },
                { "type": "nowatermark_hd", "url": "https://a/hd.mp4" },
                { "type": "nowatermark", "url": "https://a/sd.mp4" }
            ]
        });
        assert_eq!(unduhan_video(&hasil).unwrap()["url"], "https://a/hd.mp4");
        for h in [
            serde_json::json!({ "downloads": [] }),
            serde_json::json!({ "downloads": [{ "url": "https://a/x" }] }),
            serde_json::json!({ "downloads": [{ "type": "audio", "url": "https://a/m" }] }),
            serde_json::json!({}),
            serde_json::json!({ "downloads": "bukan array" }),
        ] {
            assert!(unduhan_video(&h).is_none(), "bentuk {h}");
        }
    }

    #[test]
    fn unduhan_mp3_mengambil_yang_pertama() {
        let hasil = serde_json::json!({
            "downloads": [
                { "type": "nowatermark", "url": "https://a/v.mp4" },
                { "type": "mp3", "url": "https://a/1.mp3" },
                { "type": "mp3", "url": "https://a/2.mp3" }
            ]
        });
        assert_eq!(unduhan_mp3(&hasil), Some("https://a/1.mp3"));
        assert_eq!(unduhan_mp3(&serde_json::json!({ "downloads": [] })), None);
        assert_eq!(
            unduhan_mp3(&serde_json::json!({ "downloads": [{ "type": "mp3" }] })),
            None,
            "url hilang berarti tidak ada yang bisa dikirim"
        );
    }

    #[test]
    fn plugin_tidak_pernah_mutasi_store() {
        let http = Stub::baru(vec![
            halaman_token(),
            halaman_video(),
            (200, "V".to_string(), Vec::new()),
        ]);
        let r = run(http, "https://www.tiktok.com/@budi/video/1");
        assert!(r.mutations().is_empty());
    }

    #[test]
    #[ignore = "uji jaringan TikTok2; set OKTZ_TEST_TIKTOK2_URL"]
    fn live_tiktokdl2_mengambil_video() {
        // Uji live padanan.
        use crate::download::live_test::{assert_media, env_required, live_ctx};

        let url = env_required("OKTZ_TEST_TIKTOK2_URL");
        let (http, ctx) = live_ctx("tiktokdl2", &url, vec![url.clone()]);
        let reply = (oktz_plugin_api::find("tiktokdl2").unwrap().handler)(ctx);
        assert_media(&reply, &["video"], &http);
    }
}
