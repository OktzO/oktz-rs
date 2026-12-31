use oktz_plugin_api::{Ctx, Reply, plugin};
use oktz_scraper::rch::{self, Aksi};
use serde_json::Value;

fn bantuan(prefix: &str) -> String {
    format!(
        "📣 *ʀᴇᴀᴄᴛ ᴄʜᴀɴɴᴇʟ*\n\n\
         > Kirim react atau vote ke pesan WhatsApp Channel\n\n\
         *React:* `{prefix}rch <link> <emoji1,emoji2>`\n\
         *Vote:* `{prefix}rch vote <link> <1-3>`\n\n\
         _Emoji maks 4, pisah pakai koma_\n\n\
         *Contoh:*\n\
         > `{prefix}rch https://whatsapp.com/channel/xxx/5 🔥❤️`\n\
         > `{prefix}rch vote https://whatsapp.com/channel/xxx/5 1`"
    )
}

fn gagal(pesan: &str) -> Reply {
    Reply::text(format!("❌ *ɢᴀɢᴀʟ*\n\n> {pesan}")).with_reaction("❌")
}

fn sukses(v: &Value, aksi: &Aksi) -> Reply {
    let bawaan = match aksi {
        Aksi::React { .. } => "Berhasil mengirim react ke pesan channel",
        Aksi::Vote { .. } => "Berhasil mengirim vote ke polling channel",
    };
    let pesan = v
        .get("message")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(bawaan);
    let mut teks = format!("✅ *ʀᴄʜ*\n\n> {pesan}");
    if let (Some(sukses), Some(total)) = (
        v.pointer("/data/success").and_then(Value::as_u64),
        v.pointer("/data/total").and_then(Value::as_u64),
    ) {
        teks.push_str(&format!("\n> Server: {sukses}/{total}"));
    }
    if let Some(sisa) = v.pointer("/limit/remaining").and_then(Value::as_i64) {
        teks.push_str(&format!("\n> Sisa limit: {sisa}"));
    }
    Reply::text(teks).with_reaction("✅")
}

#[plugin(
    name = "rch",
    alias = [],
    category = "tools",
    description = "React atau vote pesan WhatsApp Channel",
    usage = ".rch <link> <emoji1,emoji2> | .rch vote <link> <1-3>",
    example = ".rch https://whatsapp.com/channel/xxx/5 🔥❤️",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn rch(ctx: Ctx) -> Reply {
    inti(&ctx, |url, sitekey, proxy| {
        oktz_scraper::turnstile::token_proxy(url, sitekey, proxy)
    })
}

fn inti<F>(ctx: &Ctx, solver: F) -> Reply
where
    F: Fn(&str, &str, Option<&str>) -> Result<String, String>,
{
    let prefix = &ctx.prefix;
    let Some(pertama) = ctx.args.first() else {
        return Reply::text(bantuan(prefix));
    };

    let (aksi, link) = if pertama.eq_ignore_ascii_case("vote") {
        let Some(link) = ctx.args.get(1) else {
            return Reply::text(bantuan(prefix));
        };
        let Some(pilihan) = ctx.args.get(2) else {
            return Reply::text(bantuan(prefix));
        };
        let Ok(pilihan) = pilihan.parse::<u8>() else {
            return gagal("Pilihan vote harus angka 1, 2, atau 3");
        };
        if !(1..=3).contains(&pilihan) {
            return gagal("Pilihan vote harus angka 1, 2, atau 3");
        }
        (Aksi::Vote { pilihan }, link.as_str())
    } else {
        if ctx.args.len() < 2 {
            return Reply::text(bantuan(prefix));
        }
        let reaksi = match rch::pisah_emoji(&ctx.args[1..].join(",")) {
            Ok(r) => r,
            Err(e) => return gagal(&e),
        };
        (Aksi::React { reaksi }, pertama.as_str())
    };

    let Some(link) = rch::rapikan_link(link) else {
        return gagal("Link tidak valid; pakai link pesan channel /channel/<id>/<nomor>");
    };

    let proxies = rch::proxies_env();
    match rch::kirim(ctx.http.as_ref(), &proxies, &link, &aksi, solver) {
        Ok(v) => sukses(&v, &aksi),
        Err(e) => {
            tracing::warn!(error = %e.message, "rch gagal");
            gagal(&e.message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpCall, HttpError, HttpGet, HttpResponse};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct HttpStub {
        seen: Mutex<Vec<HttpCall>>,
        balasan: Mutex<VecDeque<(u16, String)>>,
    }

    impl HttpStub {
        fn urutan(daftar: Vec<(u16, &str)>) -> Arc<Self> {
            Arc::new(Self {
                seen: Mutex::new(Vec::new()),
                balasan: Mutex::new(
                    daftar
                        .into_iter()
                        .map(|(s, b)| (s, b.to_string()))
                        .collect(),
                ),
            })
        }
    }

    impl HttpGet for HttpStub {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            let (status, body) = self.balasan.lock().unwrap().pop_front().unwrap();
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
    }

    fn ctx(http: Arc<dyn HttpGet>, args: &[&str]) -> Ctx {
        Ctx {
            text: args.join(" "),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            prefix: ".".into(),
            command: "rch".into(),
            http,
            ..Ctx::default()
        }
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    fn sukses_stub() -> Arc<HttpStub> {
        HttpStub::urutan(vec![
            (
                200,
                r#"{"status":true,"cid":"cid","turnstile":{"enabled":true,"siteKey":"key"}}"#,
            ),
            (200, r#"{"status":true,"done":true,"token":"tok"}"#),
            (
                200,
                r#"{"status":true,"message":"Berhasil mengirim","data":{"success":1,"total":5},"limit":{"remaining":0}}"#,
            ),
        ])
    }

    #[test]
    fn terdaftar_dengan_meta() {
        let p = oktz_plugin_api::find("rch").unwrap();
        assert_eq!(p.meta.name, "rch");
        assert_eq!(p.meta.category, "tools");
        assert_eq!(
            p.meta.usage,
            ".rch <link> <emoji1,emoji2> | .rch vote <link> <1-3>"
        );
    }

    #[test]
    fn tanpa_argumen_tampil_bantuan() {
        let stub = HttpStub::urutan(vec![]);
        let r = inti(&ctx(stub.clone(), &[]), |_, _, _| Ok("ts".into()));
        assert!(teks(&r).contains(".rch <link> <emoji1,emoji2>"));
    }

    #[test]
    fn react_sukses() {
        let stub = sukses_stub();
        let r = inti(
            &ctx(
                stub.clone(),
                &["https://whatsapp.com/channel/ABC/12", "❤️,👍"],
            ),
            |_, _, _| Ok("ts".into()),
        );
        let t = teks(&r);
        assert!(t.contains("Berhasil mengirim"), "{t}");
        assert!(t.contains("Server: 1/5"), "{t}");
        assert!(t.contains("Sisa limit: 0"), "{t}");
        let seen = stub.seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        let body: Value = serde_json::from_slice(seen[2].body.as_ref().unwrap().bytes()).unwrap();
        assert_eq!(body["reaction"], "❤️,👍");
        assert_eq!(body["url"], "https://whatsapp.com/channel/ABC/12");
    }

    #[test]
    fn vote_mengirim_payload_vote() {
        let stub = sukses_stub();
        let r = inti(
            &ctx(
                stub.clone(),
                &["vote", "https://whatsapp.com/channel/ABC/12", "2"],
            ),
            |_, _, _| Ok("ts".into()),
        );
        assert!(teks(&r).contains("Berhasil"));
        let seen = stub.seen.lock().unwrap();
        let body: Value = serde_json::from_slice(seen[2].body.as_ref().unwrap().bytes()).unwrap();
        assert_eq!(body["type"], "vote");
        assert_eq!(body["choice"], 2);
    }

    #[test]
    fn emoji_lebih_dari_empat_ditolak_sebelum_http() {
        let stub = HttpStub::urutan(vec![]);
        let r = inti(
            &ctx(
                stub.clone(),
                &["https://whatsapp.com/channel/ABC/12", "1,2,3,4,5"],
            ),
            |_, _, _| Ok("ts".into()),
        );
        assert!(teks(&r).contains("maksimal 4 emoji"));
        assert!(stub.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn link_invalid_ditolak_sebelum_http() {
        let stub = HttpStub::urutan(vec![]);
        let r = inti(
            &ctx(stub.clone(), &["https://whatsapp.com/channel/ABC", "🔥"]),
            |_, _, _| Ok("ts".into()),
        );
        assert!(teks(&r).contains("Link tidak valid"));
        assert!(stub.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn vote_pilihan_invalid_ditolak() {
        let stub = HttpStub::urutan(vec![]);
        let r = inti(
            &ctx(
                stub.clone(),
                &["vote", "https://whatsapp.com/channel/ABC/12", "4"],
            ),
            |_, _, _| Ok("ts".into()),
        );
        assert!(teks(&r).contains("1, 2, atau 3"));
        assert!(stub.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn error_situs_ditampilkan() {
        let stub = HttpStub::urutan(vec![
            (
                200,
                r#"{"status":true,"cid":"cid","turnstile":{"enabled":false}}"#,
            ),
            (200, r#"{"status":true,"done":true,"token":"tok"}"#),
            (
                200,
                r#"{"status":false,"message":"Fitur hanya IP Indonesia"}"#,
            ),
        ]);
        let r = inti(
            &ctx(stub.clone(), &["https://whatsapp.com/channel/ABC/12", "🔥"]),
            |_, _, _| Ok("ts".into()),
        );
        assert!(teks(&r).contains("IP Indonesia"));
        assert!(matches!(
            r.without_mutations(),
            Reply::Reaction { emoji, .. } if emoji == "❌"
        ));
    }
}
