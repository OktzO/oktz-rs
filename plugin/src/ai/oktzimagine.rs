//! Text-to-image NSFW gratis lewat Pollinations Classic.
//!
//! Tanpa key, satu model (`sana`), maks 768x768, watermark, dan limit
//! 1 gambar/45 detik per IP. Error limit diteruskan dengan pesan host.

use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use oktz_scraper::pollinations::gambar;
use oktz_scraper::unggah::mime_gambar;

const GAGAL: &str = "🍀 *Waduhh, sepertinya ini ada kendala*\n\
                     Silahkan coba lagi nanti, dimohon jangan spam";

fn seed_acak() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

#[plugin(
    name = "oktzimagine",
    alias = [],
    category = "ai",
    description = "Buat gambar dari prompt dengan Pollinations",
    usage = ".oktzimagine <prompt>",
    example = ".oktzimagine cyberpunk city at night",
    cooldown = 45,
    energi = 1,
    is_enabled = true,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = true,
    is_admin = false,
    is_bot_admin = false
)]
pub fn oktzimagine(ctx: Ctx) -> Reply {
    let prompt = ctx.args.join(" ");
    if prompt.trim().is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.oktzimagine.k5dcaadd4e5",
            &[("p0", &ctx.prefix.to_string())],
        ));
    }

    match gambar(ctx.http.as_ref(), &prompt, 768, 768, seed_acak()) {
        Ok(hasil) => {
            let mime = mime_gambar(&hasil);
            Reply::image(MediaSource::bytes(hasil).with_mimetype(mime), String::new())
                .with_reaction("✅")
        }
        Err(e) if e.message.to_ascii_lowercase().contains("free limit") => {
            Reply::text(ctx.tr_fill(
                "plugins.oktzimagine.k2a041fecf6",
                &[("p0", &e.message.to_string())],
            ))
            .with_reaction("❌")
        }
        Err(_) => Reply::text(GAGAL).with_reaction("❌"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct HttpStub {
        seen: Mutex<Vec<String>>,
        status: u16,
        body: &'static str,
    }

    impl HttpStub {
        fn baru(status: u16, body: &'static str) -> Arc<HttpStub> {
            Arc::new(HttpStub {
                seen: Mutex::new(Vec::new()),
                status,
                body,
            })
        }
    }

    impl HttpGet for HttpStub {
        fn call(&self, req: &oktz_plugin_api::HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.url.clone());
            Ok(HttpResponse {
                status: self.status,
                body: HttpBody::Bytes {
                    data: Arc::from(self.body.as_bytes().to_vec()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.call(&oktz_plugin_api::HttpCall::get(url))
        }
        fn post_json(&self, _: &str, _: &serde_json::Value) -> Result<HttpResponse, HttpError> {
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
    }

    fn run(http: Arc<HttpStub>, text: &str) -> Reply {
        let args: Vec<String> = text
            .split_whitespace()
            .skip(1)
            .map(str::to_string)
            .collect();
        let ctx = Ctx {
            text: text.to_string(),
            prefix: ".".into(),
            args,
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            command: "oktzimagine".into(),
            http,
            ..Default::default()
        };
        oktzimagine(ctx)
    }

    fn body(r: &Reply) -> String {
        r.without_mutations().text_body().unwrap_or("").to_string()
    }

    fn bytes_gambar(r: &Reply) -> Vec<u8> {
        match r.without_mutations().tanpa_reaksi() {
            Reply::Image {
                media: Some(MediaSource::Bytes { data, .. }),
                ..
            } => data.to_vec(),
            lain => panic!("harus image bytes, dapat {lain:?}"),
        }
    }

    #[test]
    fn terdaftar_dengan_meta() {
        let p = oktz_plugin_api::find("oktzimagine").unwrap();
        assert_eq!(p.meta.name, "oktzimagine");
        assert_eq!(p.meta.usage, ".oktzimagine <prompt>");
        assert_eq!(p.meta.cooldown, 45);
    }

    #[test]
    fn tanpa_prompt_tampilkan_bantuan() {
        let r = run(HttpStub::baru(200, ""), ".oktzimagine");
        assert!(body(&r).contains("OKTZ IMAGINE"));
    }

    #[test]
    fn sukses_kirim_gambar_byte() {
        let http = HttpStub::baru(200, "GAMBAR");
        let r = run(http.clone(), ".oktzimagine kucing oranye");
        assert_eq!(bytes_gambar(&r), b"GAMBAR");
        let url = http.seen.lock().unwrap()[0].clone();
        assert!(url.contains("kucing%20oranye"), "{url}");
    }

    #[test]
    fn limit_pollinations_diteruskan() {
        let r = run(
            HttpStub::baru(
                402,
                r#"{"error":{"message":"Free limit reached: 1 image every 45 seconds per IP"}}"#,
            ),
            ".oktzimagine kucing",
        );
        assert!(body(&r).contains("LIMIT POLLINATIONS"));
    }
}
