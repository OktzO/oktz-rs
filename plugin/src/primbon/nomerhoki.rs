//! Cek keberuntungan nomor HP.

use oktz_plugin_api::{Ctx, Reply, plugin};
use serde_json::Value;

use crate::primbon::artinama::{display, has_content, payload};

const ENDPOINT: &str = "https://api.siputzx.my.id/api/primbon/nomorhoki";

fn only_digits(ctx: &Ctx) -> String {
    ctx.args
        .concat()
        .chars()
        .filter(char::is_ascii_digit)
        .collect()
}

/// Baca field dari objek; parent yang hilang/null menghasilkan `Err`.
fn nested_field<'a>(a: Option<&'a Value>, key: &str) -> Result<Option<&'a Value>, ()> {
    match a {
        None | Some(Value::Null) => Err(()),
        Some(Value::Object(o)) => Ok(o.get(key)),
        Some(_) => Ok(None),
    }
}

fn render(r: &Value) -> Result<String, ()> {
    let ep = nested_field(r.get("energi_positif"), "details")?;
    let en = nested_field(r.get("energi_negatif"), "details")?;
    let status = nested_field(r.get("analisis"), "status")?.is_some_and(has_content);

    Ok(crate::common::i18n_tr_fill(
        "plugins.nomerhoki.k81309fecfe",
        &[
            ("p0", &format!("{}", display(r.get("nomor")))),
            (
                "p1",
                &format!(
                    "{}",
                    display(nested_field(r.get("angka_bagua_shuzi"), "value")?)
                ),
            ),
            (
                "p2",
                &format!(
                    "{}",
                    display(nested_field(r.get("energi_positif"), "total")?)
                ),
            ),
            ("p3", &format!("{}", display(nested_field(ep, "kekayaan")?))),
            (
                "p4",
                &format!("{}", display(nested_field(ep, "kesehatan")?)),
            ),
            ("p5", &format!("{}", display(nested_field(ep, "cinta")?))),
            (
                "p6",
                &format!("{}", display(nested_field(ep, "kestabilan")?)),
            ),
            (
                "p7",
                &format!(
                    "{}",
                    display(nested_field(r.get("energi_negatif"), "total")?)
                ),
            ),
            (
                "p8",
                &format!("{}", display(nested_field(en, "perselisihan")?)),
            ),
            (
                "p9",
                &format!("{}", display(nested_field(en, "kehilangan")?)),
            ),
            (
                "p10",
                &format!("{}", display(nested_field(en, "malapetaka")?)),
            ),
            (
                "p11",
                &format!("{}", display(nested_field(en, "kehancuran")?)),
            ),
            (
                "p12",
                &format!("{}", if status { "✅ HOKI" } else { "❌ TIDAK HOKI" }),
            ),
        ],
    ))
}

#[plugin(
    name = "nomerhoki",
    alias = ["nomorhoki", "ceknomor"],
    category = "primbon",
    description = "Cek keberuntungan nomor HP",
    usage = ".nomerhoki <nomor>",
    example = ".nomerhoki 6281234567890",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false
)]
pub fn nomerhoki(ctx: Ctx) -> Reply {
    let nomor = only_digits(&ctx);
    if nomor.is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.nomerhoki.k41c0abe055",
            &[("p0", &ctx.prefix.to_string())],
        ));
    }

    let url = ctx.tr_fill(
        "plugins.nomerhoki.kc78c809174",
        &[("p0", ENDPOINT), ("p1", &nomor.to_string())],
    );
    let gagal =
        Reply::text(ctx.tr("plugins.nomerhoki.ka215196c85").to_string()).with_reaction("❌");
    let Ok(resp) = ctx.http.get(&url) else {
        return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
    };
    let Some(body) = resp.json() else {
        return gagal;
    };
    let Some(r) = payload(&body) else {
        return gagal;
    };

    // Parent field yang hilang/null menjadi balasan template error.
    match render(r) {
        Ok(text) => Reply::text(text).with_reaction("✅"),
        Err(()) => Reply::text(crate::common::error_template(&ctx)).with_reaction("☢"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse, NoHttp};
    use std::sync::Arc;

    #[derive(Debug)]
    struct Stub(Value);

    impl HttpGet for Stub {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(serde_json::to_vec(&self.0).unwrap()),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("tidak dipakai")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("tidak dipakai")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("tidak dipakai")
        }
    }

    fn run_with(http: Arc<dyn HttpGet>, args: &[&str]) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "nomerhoki".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: args.join(" "),
            args: args.iter().map(|a| a.to_string()).collect(),
            http,
            ..Default::default()
        };
        (oktz_plugin_api::find("nomerhoki").unwrap().handler)(ctx)
    }

    fn reply_text(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    /// `data` harus berisi objek; objek kosong ditolak oleh [`payload`].
    fn payload_with_status(status: Value) -> Value {
        serde_json::json!({
            "status": true,
            "data": {
                "nomor": "628123",
                "angka_bagua_shuzi": { "value": 8 },
                "energi_positif": { "total": 75, "details": {} },
                "energi_negatif": { "total": 25, "details": {} },
                "analisis": { "status": status }
            }
        })
    }

    #[test]
    fn registers_with_expected_config() {
        let p = oktz_plugin_api::find("nomerhoki").unwrap();
        assert_eq!(p.meta.name, "nomerhoki");
        assert_eq!(p.meta.alias, ["nomorhoki", "ceknomor"]);
        assert_eq!(p.meta.category, "primbon");
        assert_eq!(p.meta.description, "Cek keberuntungan nomor HP");
        assert_eq!(p.meta.usage, ".nomerhoki <nomor>");
        assert_eq!(p.meta.example, ".nomerhoki 6281234567890");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 0);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    /// Argumen tanpa digit apa pun — termasuk yang cuma simbol — kembali ke help.
    #[test]
    fn input_without_any_digit_prints_the_help_and_skips_http() {
        for args in [Vec::new(), vec!["abc"], vec!["😀", "!!!"], vec!["+ +"]] {
            let r = run_with(Arc::new(NoHttp), &args);
            let t = reply_text(&r);
            assert!(t.starts_with("🍀 *ɴᴏᴍᴏʀ ʜᴏᴋɪ*"), "{args:?}: {t}");
            assert!(t.contains("Masukkan nomor HP"), "{args:?}: {t}");
        }
    }

    /// `+62-81` masih menyisakan `6281`, jadi lolos ke HTTP — bukan help.
    #[test]
    fn an_input_with_at_least_one_digit_goes_to_http() {
        let r = run_with(Arc::new(NoHttp), &["+62-81"]);
        assert!(
            reply_text(&r).starts_with("☢ Ehhh~ command "),
            "{}",
            reply_text(&r)
        );
    }

    /// Argumen digabung tanpa spasi, lalu semua non-digit dibuang.
    #[test]
    fn digits_are_joined_without_a_separator_and_non_digits_dropped() {
        let ctx = |args: &[&str]| Ctx {
            args: args.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        };
        assert_eq!(only_digits(&ctx(&["628", "123"])), "628123");
        assert_eq!(only_digits(&ctx(&["62-81", "23"])), "628123");
        assert_eq!(only_digits(&ctx(&["abc"])), "");
        assert_eq!(only_digits(&ctx(&["😀7😀"])), "7");
    }

    #[test]
    fn a_good_payload_renders_the_tree_and_the_hoki_verdict() {
        let r = run_with(
            Arc::new(Stub(serde_json::json!({
                "status": true,
                "data": {
                    "nomor": "6281234567890",
                    "angka_bagua_shuzi": { "value": 8 },
                    "energi_positif": {
                        "total": 75,
                        "details": { "kekayaan": "Besar", "kesehatan": "Baik", "cinta": "Luang", "kestabilan": "Kuat" }
                    },
                    "energi_negatif": {
                        "total": 25,
                        "details": { "perselisihan": "Kecil", "kehilangan": "Sedang", "malapetaka": "Tidak ada", "kehancuran": "Rendah" }
                    },
                    "analisis": { "status": true }
                }
            }))),
            &["6281234567890"],
        );
        let t = reply_text(&r);
        assert!(t.starts_with("🍀 *ɴᴏᴍᴏʀ ʜᴏᴋɪ*"), "{t}");
        assert!(t.contains("> Nomor: *6281234567890*"), "{t}");
        assert!(t.contains("📊 *ᴀɴɢᴋᴀ ʙᴀɢᴜᴀ:* 8%"), "{t}");
        assert!(t.contains("✅ *ᴇɴᴇʀɢɪ ᴘᴏꜱɪᴛɪꜰ:* 75%"), "{t}");
        assert!(t.contains("├ Kekayaan: Besar"), "{t}");
        assert!(t.contains("└ Kestabilan: Kuat"), "{t}");
        assert!(t.contains("❌ *ᴇɴᴇʀɢɪ ɴᴇɢᴀᴛɪꜰ:* 25%"), "{t}");
        assert!(t.contains("└ Kehancuran: Rendah"), "{t}");
        assert!(t.ends_with("> Status: ✅ HOKI"), "{t}");
    }

    /// Status `0`, `""`, `null`, atau field hilang memilih TIDAK HOKI.
    #[test]
    fn false_analysis_status_prints_tidak_hoki() {
        for status in [
            serde_json::json!(false),
            serde_json::json!(0),
            serde_json::json!(""),
            serde_json::json!(null),
        ] {
            let r = run_with(
                Arc::new(Stub(payload_with_status(status.clone()))),
                &["628123"],
            );
            assert!(
                reply_text(&r).ends_with("> Status: ❌ TIDAK HOKI"),
                "{status}"
            );
        }
        // Objek kosong tidak dianggap berisi.
        let r = run_with(
            Arc::new(Stub(payload_with_status(serde_json::json!({})))),
            &["628123"],
        );
        let t = reply_text(&r);
        assert!(
            t.ends_with("> Status: ❌ TIDAK HOKI"),
            "`analisis.status` = `{{}}`: {t}"
        );
    }

    /// Parent field yang hilang/null menjadi template error, bukan balasan kosong.
    #[test]
    fn a_missing_parent_object_falls_into_the_error_template() {
        for data in [
            serde_json::json!({ "nomor": "628123" }),
            serde_json::json!({ "energi_positif": { "total": 1, "details": {} } }),
            serde_json::json!({ "energi_positif": null }),
        ] {
            let r = run_with(
                Arc::new(Stub(serde_json::json!({ "status": true, "data": data }))),
                &["628123"],
            );
            assert!(
                reply_text(&r).starts_with("☢ Ehhh~ command "),
                "{data}: {}",
                reply_text(&r)
            );
        }
    }

    #[test]
    fn false_top_level_status_or_data_gives_failure_message() {
        for body in [
            serde_json::json!({ "data": {} }),
            serde_json::json!({ "status": true }),
            serde_json::json!({}),
        ] {
            let r = run_with(Arc::new(Stub(body)), &["628123"]);
            assert_eq!(reply_text(&r), "❌ *ɢᴀɢᴀʟ*\n\n> Gagal menganalisa nomor");
        }
    }

    #[test]
    fn a_transport_error_uses_the_error_template() {
        let r = run_with(Arc::new(NoHttp), &["628123"]);
        let t = reply_text(&r);
        assert!(t.starts_with("☢ Ehhh~ command "), "{t}");
        assert!(t.contains(".nomerhoki"), "{t}");
    }
}
