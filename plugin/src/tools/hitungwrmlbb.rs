//! Kalkulator win rate Mobile Legends.

use oktz_plugin_api::{Ctx, Reply, plugin};
use serde_json::Value;

const API_BASE: &str = "https://api.nexray.eu.cc/tools/winrate-mlbb";

/// Kartu pakai saat argumen kurang dari 3.
fn kartu_pakai(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.hitungwrmlbb.k1eaec412e3",
        &[
            ("p0", &format!("{}", "User")),
            ("p1", &format!("{}", prefix)),
            ("p2", &format!("{}", prefix)),
        ],
    )
}

/// Angka valid: bilangan real hingga yang bisa di-parse dari seluruh token.
fn angka_valid(s: &str) -> bool {
    s.trim().parse::<f64>().is_ok_and(|v| v.is_finite())
}

/// Susun teks hasil dari `data.result`.
fn hasil_teks(total_match: &str, wr_now: &str, wr_target: &str, result: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.hitungwrmlbb.k35394c25a8",
        &[
            ("p0", &format!("{}", total_match)),
            ("p1", &format!("{}", wr_now)),
            ("p2", &format!("{}", wr_target)),
            ("p3", &format!("{}", result)),
        ],
    )
}

#[plugin(
    name = "hitungwrmlbb",
    alias = ["wrml", "wrmlbb", "winrate"],
    category = "tools",
    description = "Hitung kebutuhan win tanpa lose untuk mencapai target win rate di Mobile Legends.",
    usage = ".hitungwrmlbb <total_match> <wr_sekarang> <wr_target>",
    example = ".hitungwrmlbb 4242 22 88",
    cooldown = 5,
    energi = 1,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn hitungwrmlbb(ctx: Ctx) -> Reply {
    if ctx.args.len() < 3 {
        return Reply::text(kartu_pakai(&ctx.prefix));
    }

    let total_match = &ctx.args[0];
    let wr_now = &ctx.args[1];
    let wr_target = &ctx.args[2];

    if !angka_valid(total_match) || !angka_valid(wr_now) || !angka_valid(wr_target) {
        return Reply::text(
            "❌ Angka tidak valid. Pastikan semua yang dimasukkan adalah angka (tanpa %).\n\n\
             Contoh: `.hitungwrmlbb 4242 22 88`",
        );
    }

    let url = format!(
        "{}?total_match={}&wr_now={}&wr_target={}",
        API_BASE, total_match, wr_now, wr_target
    );

    let Ok(res) = ctx.http.get(&url) else {
        return Reply::text(crate::common::error_template(&ctx)).with_reaction("❌");
    };

    let data =
        match res.json() {
            Some(v) => v,
            None => return Reply::text(
                "⚠️ Gagal menghitung Win Rate. Pastikan angkanya masuk akal atau coba lagi nanti.",
            )
            .with_reaction("❌"),
        };

    let status_ok = data.get("status").and_then(Value::as_bool) == Some(true);
    let Some(result) = data.get("result").and_then(Value::as_str) else {
        return Reply::text(
            "⚠️ Gagal menghitung Win Rate. Pastikan angkanya masuk akal atau coba lagi nanti.",
        )
        .with_reaction("❌");
    };

    if !status_ok {
        return Reply::text(
            "⚠️ Gagal menghitung Win Rate. Pastikan angkanya masuk akal atau coba lagi nanti.",
        )
        .with_reaction("❌");
    }

    Reply::text(hasil_teks(total_match, wr_now, wr_target, result)).with_reaction("✅")
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    const ME: &str = "628111@s.whatsapp.net";

    #[derive(Debug, Default)]
    struct Stub {
        balasan: Option<String>,
        seen: Mutex<Vec<String>>,
    }

    impl Stub {
        fn body(v: Value) -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Some(v.to_string()),
                seen: Mutex::new(Vec::new()),
            })
        }
        fn offline() -> Arc<Stub> {
            Arc::new(Stub {
                balasan: None,
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            match &self.balasan {
                Some(b) => Ok(HttpResponse {
                    status: 200,
                    body: HttpBody::Bytes {
                        data: Arc::from(b.clone().into_bytes()),
                        mimetype: None,
                    },
                    headers: Vec::new(),
                }),
                None => Err(oktz_plugin_api::HttpError {
                    message: "offline".into(),
                }),
            }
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
            _: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!()
        }
    }

    fn ctx(text: &str, http: Arc<Stub>) -> Ctx {
        let mut args = text.split_whitespace();
        Ctx {
            text: text.to_string(),
            args: args.by_ref().map(str::to_string).collect(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "hitungwrmlbb".into(),
            http,
            ..Ctx::default()
        }
    }

    fn text_of(r: &Reply) -> String {
        r.without_mutations().text_body().unwrap_or("").to_string()
    }

    fn reaction_of(r: &Reply) -> Option<&str> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji.as_str()),
            _ => None,
        }
    }

    #[test]
    fn argumen_kurang_dari_tiga_kembalikan_kartu_pakai() {
        for teks in ["", "4242", "4242 22"] {
            let r = hitungwrmlbb(ctx(teks, Stub::offline()));
            assert!(text_of(&r).contains("hitungwrmlbb <total_match>"), "{teks}");
            assert_eq!(reaction_of(&r), None, "{teks}");
        }
    }

    #[test]
    fn argumen_bukan_angka_ditolak() {
        let r = hitungwrmlbb(ctx("abc 22 88", Stub::offline()));
        assert!(text_of(&r).contains("Angka tidak valid"));
        assert_eq!(reaction_of(&r), None);
    }

    #[test]
    fn angka_valid_menolak_teks_dan_nilai_tak_hingga() {
        for bad in [
            "50px",
            "abc",
            "",
            "NaN",
            "inf",
            "0x10",
            "Infinity",
            "-Infinity",
        ] {
            assert!(!angka_valid(bad), "{bad:?} harus ditolak");
        }
        for good in ["4242", "22", " 22 ", "22.5"] {
            assert!(angka_valid(good), "{good:?} harus diterima");
        }
    }

    #[test]
    fn jaringan_gagal_kembalikan_pesan_error_dan_reaksi_sil() {
        let r = hitungwrmlbb(ctx("4242 22 88", Stub::offline()));
        assert_eq!(
            text_of(&r),
            "☢ Ehhh~ command `.hitungwrmlbb` lagi ada kendala, User\n\
             B-bukan karena kamu salah kok... coba lagi nanti ya (˃̣̣̥ᯅ˂̣̣̥)\n\n\
             _Jika masalah berlanjut, hubungi owner bot_"
        );
        assert_eq!(reaction_of(&r), Some("❌"));
    }

    #[test]
    fn status_false_atau_result_kosong_gagal() {
        for body in [
            serde_json::json!({ "status": false, "result": "x" }),
            serde_json::json!({ "status": true }),
            serde_json::json!({}),
            Value::Null,
        ] {
            let r = hitungwrmlbb(ctx("4242 22 88", Stub::body(body.clone())));
            assert!(
                text_of(&r).contains("Gagal menghitung Win Rate"),
                "body {body}"
            );
            assert_eq!(reaction_of(&r), Some("❌"), "body {body}");
        }
    }

    #[test]
    fn sukses_mengirim_hasil_dengan_reaksi_ceklis() {
        let body = serde_json::json!({
            "status": true,
            "result": "Kamu butuh 100 kemasan..."
        });
        let http = Stub::body(body.clone());
        let r = hitungwrmlbb(ctx("4242 22 88", http.clone()));
        assert_eq!(reaction_of(&r), Some("✅"));
        assert!(text_of(&r).contains("Total Match: *4242*"));
        assert!(text_of(&r).contains("WR Sekarang: *22%*"));
        assert!(text_of(&r).contains("WR Target: *88%*"));
        assert!(text_of(&r).contains("Kamu butuh 100 kemasan..."));
        assert_eq!(
            http.seen.lock().unwrap().as_slice(),
            &[
                "https://api.nexray.eu.cc/tools/winrate-mlbb?total_match=4242&wr_now=22&wr_target=88"
            ]
        );
    }

    #[test]
    fn url_membawa_parameter() {
        let _ = hitungwrmlbb(ctx("4242 22 88", Stub::offline()));
    }
}
