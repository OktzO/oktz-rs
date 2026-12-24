//! Google Text To Speech.

use oktz_plugin_api::{Ctx, HttpCall, MediaSource, Reply, plugin};

/// Panjang maksimum satu potongan yang diterima endpoint Google TTS.
const MAX_BYTE: usize = 190;

/// Batas jumlah potongan supaya satu pesan tidak memicu puluhan request.
const MAX_POTONGAN: usize = 8;

/// Bahasa bawaan.
const BAHASA: &str = "id";

/// URL endpoint Google TTS.
pub(crate) fn api_url(text: &str, lang: &str) -> String {
    format!(
        "https://translate.google.com/translate_tts?ie=UTF-8&client=tw-ob&tl={}&q={}",
        crate::tools::phisingataubukan::encode_uri_component(lang),
        crate::tools::phisingataubukan::encode_uri_component(text)
    )
}

/// Potong teks jadi bagian <= `max` karakter, sedekat mungkin di spasi.
pub(crate) fn potong_teks(text: &str, max: usize) -> Vec<String> {
    let mut hasil = Vec::new();
    let mut sisa = text.trim();
    while !sisa.is_empty() && hasil.len() < MAX_POTONGAN {
        if sisa.chars().count() <= max {
            hasil.push(sisa.to_string());
            break;
        }
        let mut potong = 0usize;
        let mut batas_spasi = None;
        for (i, c) in sisa.char_indices() {
            if i >= max {
                break;
            }
            potong = i + c.len_utf8();
            if c.is_whitespace() {
                batas_spasi = Some(i);
            }
        }
        let (ambil, sisa_baru) = match batas_spasi {
            Some(i) if i > 0 => (i, sisa[i..].trim_start()),
            _ => (potong, sisa[potong..].trim_start()),
        };
        hasil.push(sisa[..ambil].trim_end().to_string());
        sisa = sisa_baru;
    }
    hasil
}

#[plugin(
    name = "tts",
    alias = ["say"],
    category = "tts",
    description = "Google Text To Speech",
    usage = ".tts <text>",
    example = ".tts halo semua",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn tts(ctx: Ctx) -> Reply {
    let text = ctx.text.trim();

    if text.is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.tts.k75858e41c0",
            &[("p0", &ctx.prefix.to_string())],
        ));
    }

    let potongan = potong_teks(text, MAX_BYTE);
    let mut mp3 = Vec::new();
    for bagian in &potongan {
        let req = HttpCall::get(api_url(bagian, BAHASA))
            .header("User-Agent", "Mozilla/5.0")
            .terima_semua_status()
            .with_timeout(15_000);
        let Ok(res) = ctx.http.call(&req) else {
            return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
        };
        if res.status != 200 || res.body.bytes().is_empty() {
            return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
        }
        mp3.extend_from_slice(res.body.bytes());
    }

    let Ok(opus) = crate::tts::ttselon::konversi_ke_opus(ctx.berkas(), &mp3) else {
        return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
    };

    Reply::voice_note(MediaSource::bytes(opus)).with_reaction("✅")
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct Stub {
        panggilan: Mutex<Vec<String>>,
        gagal: bool,
    }

    impl Stub {
        fn ok() -> Arc<Stub> {
            Arc::new(Stub::default())
        }
        fn offline() -> Arc<Stub> {
            Arc::new(Stub {
                gagal: true,
                ..Default::default()
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.panggilan.lock().unwrap().push(url.to_string());
            if self.gagal {
                return Err(HttpError {
                    message: "offline".into(),
                });
            }
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(b"MP3DATA".as_slice()),
                    mimetype: Some("audio/mpeg".into()),
                },
                headers: Vec::new(),
            })
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.get(&req.url)
        }
    }

    fn ctx(http: Arc<dyn HttpGet>) -> Ctx {
        Ctx {
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            prefix: ".".into(),
            command: "tts".into(),
            http,
            berkas: Arc::new(oktz_plugin_api::berkas::BerkasPalsu::baru()),
            ..Ctx::default()
        }
    }

    fn text_of(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    #[test]
    fn metadata_sesuai_kontrak() {
        let p = oktz_plugin_api::find("tts").unwrap();
        assert_eq!(p.meta.name, "tts");
        assert_eq!(p.meta.alias, ["say"]);
        assert_eq!(p.meta.category, "tts");
        assert_eq!(p.meta.cooldown, 10);
        assert_eq!(p.meta.energi, 1);
        assert!(!p.meta.is_owner && !p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn alias_say_menunjuk_ke_tts() {
        assert_eq!(oktz_plugin_api::find("say").unwrap().meta.name, "tts");
    }

    #[test]
    fn tanpa_teks_mengembalikan_bantuan() {
        let http = Stub::offline();
        let r = tts(ctx(http.clone()));
        assert!(text_of(&r).contains("🎤 *Google TTS*"));
        assert!(text_of(&r).contains("Gunakan:"));
        assert!(http.panggilan.lock().unwrap().is_empty());
    }

    #[test]
    fn api_url_mengencode_teks() {
        assert_eq!(
            api_url("halo semua", "id"),
            "https://translate.google.com/translate_tts?ie=UTF-8&client=tw-ob&tl=id&q=halo%20semua"
        );
    }

    #[test]
    fn potong_teks_pendek_satu_potongan() {
        assert_eq!(potong_teks("halo semua", MAX_BYTE), ["halo semua"]);
    }

    #[test]
    fn potong_teks_panjang_di_spasi_dan_batas_kata() {
        let teks = "kata ".repeat(60);
        let bagian = potong_teks(&teks, MAX_BYTE);
        assert!(bagian.len() > 1);
        for b in &bagian {
            assert!(b.chars().count() <= MAX_BYTE, "{}", b.chars().count());
        }
        assert_eq!(bagian.join(" ").split_whitespace().count(), 60);
    }

    #[test]
    fn potong_teks_kata_sangat_panjang_dipotong_paksa() {
        let teks = "a".repeat(MAX_BYTE + 10);
        let bagian = potong_teks(&teks, MAX_BYTE);
        assert_eq!(bagian.len(), 2);
        assert_eq!(bagian[0].len(), MAX_BYTE);
        assert_eq!(bagian[1].len(), 10);
    }

    #[test]
    fn gagal_jaringan_error_template() {
        let mut c = ctx(Stub::offline());
        c.text = "halo".into();
        let r = tts(c);
        assert_eq!(
            text_of(&r),
            crate::common::error_template_bawaan(".", "tts")
        );
    }

    #[test]
    fn request_teks_pendek_satu_kali() {
        let http = Stub::ok();
        let mut c = ctx(http.clone());
        c.text = "halo".into();
        let _ = tts(c);
        let p = http.panggilan.lock().unwrap().clone();
        assert_eq!(p.len(), 1);
        assert!(p[0].contains("q=halo"));
    }
}
