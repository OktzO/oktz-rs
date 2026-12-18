//! Daftar kontributor bot.
//!
//! `Keterbatasan:` `config.bot.name` tidak ada di `Ctx`, jadi nama bot di-hardcode — sama
//! seperti `info/benefitpartner.rs`.

use oktz_plugin_api::{Ctx, Reply, plugin};

/// `config.bot.name`.
pub(crate) const BOT_NAME: &str = "Oktz Bot";

/// `(name, role, icon)`.
pub(crate) const CREDITS: [(&str, &str, &str); 1] = [("Oktz", "Creator & Developer", "👨‍💻")];

/// `credits.map((c, i) => `*${i + 1}*. *${c.name}* [ ${c.icon} ${c.role} ]`)`.
pub(crate) fn credit_lines() -> Vec<String> {
    CREDITS
        .iter()
        .enumerate()
        .map(|(i, (name, role, icon))| format!("*{}. *{name}* [ {icon} {role} ]", i + 1))
        .collect()
}

#[plugin(
    name = "tqto",
    alias = ["thanksto", "credits", "kredit"],
    category = "main",
    description = "Menampilkan daftar kontributor bot",
    usage = ".tqto",
    example = ".tqto",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false
)]
pub fn tqto(_ctx: Ctx) -> Reply {
    Reply::text(crate::common::i18n_tr_fill(
        "plugins.tqto.k47f0be2df4",
        &[
            ("p0", &format!("{}", BOT_NAME)),
            ("p1", &format!("{}", credit_lines().join("\n"))),
        ],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run() -> String {
        (oktz_plugin_api::find("tqto").unwrap().handler)(Ctx {
            prefix: ".".into(),
            command: "tqto".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            ..Default::default()
        })
        .text_body()
        .expect("harus membalas teks")
        .to_string()
    }

    #[test]
    fn registers_with_the_js_plugin_config() {
        let p = oktz_plugin_api::find("tqto").unwrap();
        assert_eq!(p.meta.name, "tqto");
        assert_eq!(p.meta.alias, ["thanksto", "credits", "kredit"]);
        assert_eq!(p.meta.category, "main");
        assert_eq!(p.meta.description, "Menampilkan daftar kontributor bot");
        assert_eq!(p.meta.usage, ".tqto");
        assert_eq!(p.meta.example, ".tqto");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 0);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(p.meta.is_enabled);
        assert!(!p.meta.is_owner && !p.meta.is_premium && !p.meta.is_admin);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for key in ["tqto", "thanksto", "credits", "kredit"] {
            assert_eq!(
                oktz_plugin_api::find(key).map(|p| p.meta.name.as_str()),
                Some("tqto"),
                "key {key} salah resolve"
            );
        }
    }

    #[test]
    fn the_roster_only_credits_oktz() {
        assert_eq!(CREDITS, [("Oktz", "Creator & Developer", "👨‍💻")]);
    }

    #[test]
    fn every_credit_is_numbered_from_one_in_source_order() {
        let lines = credit_lines();
        assert_eq!(lines.len(), CREDITS.len());
        assert_eq!(lines[0], "*1. *Oktz* [ 👨‍💻 Creator & Developer ]");
    }

    #[test]
    fn the_reply_carries_the_header_and_every_line() {
        let out = run();
        assert!(
            out.starts_with(&format!(
                "🍟 *Berikut ini adalah orang orang yang sudah berkontribusi di bot {BOT_NAME}*"
            )),
            "{out}"
        );
        assert!(
            out.ends_with('}'),
            "penutup kurung kurawal dari template JS: {out}"
        );
        for (i, line) in credit_lines().iter().enumerate() {
            assert!(out.contains(line.as_str()), "baris hilang: {line}");
            if i == 0 {
                assert!(
                    out.contains(&format!(
                        "
{line}
"
                    )),
                    "{out}"
                );
            }
        }
    }

    #[test]
    fn the_header_keeps_the_js_whitespace_between_the_title_and_the_list() {
        // `\n \n` di versi awal — spasi ikut ke pengguna.
        let out = run();
        let idx = out.find("\n        \n").expect("jarak kosong JS hilang");
        assert!(out[idx + 10..].starts_with("*1. *Oktz*"), "{out}");
    }

    #[test]
    fn the_plugin_only_reads() {
        let ctx = Ctx::default();
        let r = (oktz_plugin_api::find("tqto").unwrap().handler)(ctx);
        assert!(r.mutations().is_empty());
    }
}
