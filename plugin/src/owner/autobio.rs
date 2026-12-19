//! Setelan bio WhatsApp bot yang diperbarui otomatis.
//!
//! Plugin ini hanya menulis tiga setting; scheduler yang memperbarui profil
//! berada di luar cakupan plugin.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};

pub(crate) const DEFAULT_INTERVAL_MS: i64 = 60_000;
pub(crate) const MIN_INTERVAL_MS: i64 = 10_000;
const DEFAULT_TEXT: &str = "Bot aktif | 🕒 {clock} | ⏳ {runtime}";

fn arg(ctx: &Ctx) -> String {
    ctx.text.trim().to_string()
}

fn status_text(ctx: &Ctx) -> String {
    let enabled = crate::owner::bernilai(ctx.setting("autobio_status"));
    let text = ctx
        .setting("autobio_text")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_TEXT);
    let interval = ctx
        .setting_i64("autobio_interval")
        .unwrap_or(DEFAULT_INTERVAL_MS);
    ctx.tr_fill(
        "plugins.autobio.kb5b6a5e643",
        &[
            ("p0", (if enabled { "Aktif ✅" } else { "Nonaktif ❌" })),
            ("p1", &format!("{}", interval / 1000)),
            ("p2", text),
            ("p3", &ctx.prefix.to_string()),
            ("p4", &ctx.prefix.to_string()),
            ("p5", &ctx.prefix.to_string()),
            ("p6", &ctx.prefix.to_string()),
        ],
    )
}

pub(crate) const BAD_FORMAT: &str =
    "❌ *Format Salah*\n\nContoh: `.autobio ganti_setiap 30 detik` atau `1 jam`";

/// Parse interval angka + satuan (`detik`/`s`, `menit`/`m`, `jam`/`j`/`h`,
/// `hari`/`d`); tanpa satuan dianggap menit.
pub(crate) fn interval_from(time_str: &str) -> Option<i64> {
    let t = time_str.trim().to_lowercase();
    let split = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    if split == 0 {
        return None;
    }
    let value: i64 = t[..split].parse().ok()?;
    let unit = t[split..].trim();
    let mult = match unit {
        "detik" | "s" => 1_000,
        "" | "menit" | "m" => 60_000,
        "jam" | "j" | "h" => 3_600_000,
        "hari" | "d" => 86_400_000,
        _ => return None,
    };
    value.checked_mul(mult)
}

#[plugin(
    name = "autobio",
    alias = ["autostatus"],
    category = "owner",
    description = "Mengatur pembaruan bio WhatsApp bot secara otomatis",
    usage = ".autobio on/off\n.autobio <teks>",
    example = ".autobio on\n.autobio Bot by Owner | 🕒 {clock} | ⏳ {runtime}",
    cooldown = 3,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn autobio(ctx: Ctx) -> Reply {
    let arg = arg(&ctx);
    if arg.is_empty() {
        return Reply::text(status_text(&ctx));
    }

    let option = arg.to_lowercase();
    if option == "on" || option == "off" {
        let on = option == "on";
        return Reply::text(format!(
            "{} *AUTO BIO {}*\n\nBio WhatsApp bot {}",
            if on { "✅" } else { "❌" },
            if on { "DIAKTIFKAN" } else { "DINONAKTIFKAN" },
            if on {
                "sekarang akan diperbarui secara otomatis setiap menit."
            } else {
                "tidak akan di-update lagi."
            }
        ))
        .with_reaction(if on { "✅" } else { "❌" })
        .with_mutation(Mutation::SetSetting {
            key: "autobio_status".into(),
            value: serde_json::json!(on),
        });
    }

    if option.starts_with("ganti_setiap") {
        let time_str = arg
            .to_lowercase()
            .replacen("ganti_setiap", "", 1)
            .trim()
            .to_string();
        if time_str.is_empty() {
            return Reply::text(crate::common::i18n_tr("plugins.autobio.k01f1c9cfab"));
        }
        let ms = match interval_from(&time_str) {
            Some(ms) => ms,
            None => {
                return Reply::text(
                    "❌ *Format Salah*\n\nMasukkan angka yang valid. Contoh: `.autobio ganti_setiap 30 detik`",
                );
            }
        };
        if ms < MIN_INTERVAL_MS {
            return Reply::text(
                "❌ *Gagal*\n\nInterval minimal adalah 10 detik agar tidak terkena spam dari server WhatsApp.",
            );
        }
        let unit: String = time_str
            .chars()
            .filter(|c| !c.is_ascii_digit() && !c.is_whitespace())
            .collect();
        let value: i64 = time_str
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0);
        return Reply::text(ctx.tr_fill(
            "plugins.autobio.k5e0a367401",
            &[
                ("p0", &format!("{}", value)),
                ("p1", &unit.to_string()),
                ("p2", &format!("{}", ms / 1000)),
            ],
        ))
        .with_reaction("✅")
        .with_mutation(Mutation::SetSetting {
            key: "autobio_interval".into(),
            value: serde_json::json!(ms),
        });
    }

    Reply::text(ctx.tr_fill("plugins.autobio.k9829607a57", &[("p0", &arg.to_string())]))
        .with_reaction("✅")
        .with_mutation(Mutation::SetSetting {
            key: "autobio_text".into(),
            value: serde_json::json!(arg),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn run(text: &str, settings: Value) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "autobio".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            settings,
            ..Default::default()
        };
        (oktz_plugin_api::find("autobio").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn stored(r: &Reply) -> (String, Value) {
        assert_eq!(r.mutations().len(), 1);
        match &r.mutations()[0] {
            Mutation::SetSetting { key, value } => (key.clone(), value.clone()),
            other => panic!("harus SetSetting, dapat {other:?}"),
        }
    }

    #[test]
    fn registers_with_expected_plugin_config() {
        let p = oktz_plugin_api::find("autobio").unwrap();
        assert_eq!(p.meta.name, "autobio");
        assert_eq!(p.meta.alias, ["autostatus"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(
            p.meta.description,
            "Mengatur pembaruan bio WhatsApp bot secara otomatis"
        );
        assert_eq!(p.meta.usage, ".autobio on/off\n.autobio <teks>");
        assert_eq!(
            p.meta.example,
            ".autobio on\n.autobio Bot by Owner | 🕒 {clock} | ⏳ {runtime}"
        );
        assert_eq!(p.meta.cooldown, 3);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn the_alias_resolves_to_this_plugin() {
        assert_eq!(
            oktz_plugin_api::find("autostatus").unwrap().meta.name,
            "autobio"
        );
    }

    #[test]
    fn no_argument_shows_status_and_writes_nothing() {
        let r = run("", serde_json::json!({}));
        assert!(
            text_of(&r).starts_with("📝 *AUTO BIO SETTINGS*"),
            "{}",
            text_of(&r)
        );
        assert!(r.mutations().is_empty());
        // Default: status mati, interval 60 detik, teks bawaan.
        assert!(text_of(&r).contains("Nonaktif ❌"), "{}", text_of(&r));
        assert!(text_of(&r).contains("60 detik"), "{}", text_of(&r));
        assert!(text_of(&r).contains(DEFAULT_TEXT), "{}", text_of(&r));
    }

    #[test]
    fn status_reflects_the_stored_values() {
        let r = run(
            "",
            serde_json::json!({"autobio_status": true, "autobio_interval": 30000, "autobio_text": "hai"}),
        );
        let t = text_of(&r);
        assert!(t.contains("Aktif ✅"), "{t}");
        assert!(t.contains("30 detik"), "{t}");
        assert!(t.contains("Teks Bio: hai"), "{t}");
    }

    #[test]
    fn on_and_off_write_their_own_flag_and_react_to_match() {
        let (k, v) = stored(&run("on", serde_json::json!({})));
        assert_eq!(k, "autobio_status");
        assert_eq!(v, serde_json::json!(true));
        let (k, v) = stored(&run("off", serde_json::json!({"autobio_status": true})));
        assert_eq!(k, "autobio_status");
        assert_eq!(v, serde_json::json!(false));
        match run("off", serde_json::json!({})).without_mutations() {
            Reply::Reaction { emoji, .. } => assert_eq!(emoji, "❌"),
            other => panic!("harus Reaction, dapat {other:?}"),
        }
    }

    #[test]
    fn a_unitless_number_defaults_to_minutes() {
        let (k, v) = stored(&run("ganti_setiap 5", serde_json::json!({})));
        assert_eq!(k, "autobio_interval");
        assert_eq!(v, serde_json::json!(300_000));
    }

    #[test]
    fn each_unit_maps_to_its_millisecond_count() {
        assert_eq!(interval_from("30 detik"), Some(30_000));
        assert_eq!(interval_from("2 menit"), Some(120_000));
        assert_eq!(interval_from("1 jam"), Some(3_600_000));
        assert_eq!(interval_from("1 hari"), Some(86_400_000));
        assert_eq!(interval_from("1d"), Some(86_400_000));
        assert_eq!(interval_from("1h"), Some(3_600_000));
        assert_eq!(interval_from("abc"), None);
        assert_eq!(interval_from("5 minggu"), None);
        assert_eq!(interval_from("5menitx"), None);
    }

    #[test]
    fn an_interval_below_ten_seconds_is_refused() {
        // 5.000 ms masih di bawah batas 10.000, walau nilainya > 0.
        let r = run("ganti_setiap 5 detik", serde_json::json!({}));
        assert!(text_of(&r).starts_with("❌ *Gagal*"), "{}", text_of(&r));
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn a_bare_unit_is_rejected_before_parsing() {
        for text in ["ganti_setiap", "ganti_setiap   "] {
            let r = run(text, serde_json::json!({}));
            assert_eq!(text_of(&r), BAD_FORMAT, "input {text:?}");
            assert!(r.mutations().is_empty(), "input {text:?}");
        }
    }

    #[test]
    fn free_text_is_stored_verbatim_as_the_bio_template() {
        let (k, v) = stored(&run("Halo {botname} v{version}", serde_json::json!({})));
        assert_eq!(k, "autobio_text");
        assert_eq!(v, serde_json::json!("Halo {botname} v{version}"));
        assert!(text_of(&run("Halo", serde_json::json!({}))).contains("> Halo"));
    }
}
