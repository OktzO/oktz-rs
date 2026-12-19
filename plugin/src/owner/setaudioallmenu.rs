//! Pilih varian audio All Menu (1-4).

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};

const STORE: &str = "allmenuAudioStyle";

const MIN: i64 = 1;
const MAX: i64 = 4;

fn info(prefix: &str, current: i64) -> String {
    crate::common::i18n_tr_fill(
        "plugins.setaudioallmenu.k8f7055556a",
        &[
            ("p0", &format!("{}", prefix)),
            ("p1", &format!("{}", prefix)),
            ("p2", &format!("{}", prefix)),
            ("p3", &format!("{}", prefix)),
            ("p4", &format!("{}", current)),
        ],
    )
}

fn bad(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.setaudioallmenu.kfd8f592f55",
        &[("p0", &format!("{}", prefix))],
    )
}

fn ok(prefix: &str, style: i64) -> String {
    crate::common::i18n_tr_fill(
        "plugins.setaudioallmenu.k71414cfdfd",
        &[
            ("p0", &format!("{}", style)),
            ("p1", &format!("{}", prefix)),
        ],
    )
}

/// Ambil gaya tersimpan; nilai kosong/null/0 memakai default 1.
fn current(ctx: &Ctx) -> i64 {
    match ctx.setting_i64(STORE) {
        Some(n) if n != 0 => n,
        _ => 1,
    }
}

#[plugin(
    name = "setaudioallmenu",
    alias = ["setaudioam", "audioallmenu"],
    category = "owner",
    description = "Mengatur gaya audio untuk All Menu",
    usage = ".setaudioallmenu <1-4>",
    example = ".setaudioallmenu 1",
    cooldown = 0,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true
)]
pub fn setaudioallmenu(ctx: Ctx) -> Reply {
    let text = ctx.text.trim();
    if text.is_empty() {
        return Reply::text(info(&ctx.prefix, current(&ctx)));
    }

    let Some(style) = text.parse::<i64>().ok() else {
        return Reply::text(bad(&ctx.prefix));
    };
    if !(MIN..=MAX).contains(&style) {
        return Reply::text(bad(&ctx.prefix));
    }

    Reply::text(ok(&ctx.prefix, style))
        .with_reaction("✅")
        .with_mutation(Mutation::SetSetting {
            key: STORE.into(),
            value: serde_json::json!(style),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn run(text: &str, settings: Value) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "setaudioallmenu".into(),
            sender: "628111@s.whatsapp.net".into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            settings,
            ..Default::default()
        };
        (oktz_plugin_api::find("setaudioallmenu").unwrap().handler)(ctx)
    }

    fn body(r: &Reply) -> String {
        r.without_mutations().text_body().unwrap().to_string()
    }

    fn written(r: &Reply) -> Value {
        assert_eq!(r.mutations().len(), 1);
        match &r.mutations()[0] {
            Mutation::SetSetting { key, value } => {
                assert_eq!(key, STORE);
                value.clone()
            }
            other => panic!("harus SetSetting, dapat {other:?}"),
        }
    }

    #[test]
    fn registers_with_expected_plugin_config() {
        let p = oktz_plugin_api::find("setaudioallmenu").unwrap();
        assert_eq!(p.meta.name, "setaudioallmenu");
        assert_eq!(p.meta.alias, ["setaudioam", "audioallmenu"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.description, "Mengatur gaya audio untuk All Menu");
        assert_eq!(p.meta.usage, ".setaudioallmenu <1-4>");
        assert_eq!(p.meta.example, ".setaudioallmenu 1");
        assert_eq!(p.meta.cooldown, 0);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_premium);
    }

    #[test]
    fn both_aliases_resolve_back_to_this_plugin() {
        assert_eq!(
            oktz_plugin_api::find("setaudioam").unwrap().meta.name,
            "setaudioallmenu"
        );
        assert_eq!(
            oktz_plugin_api::find("audioallmenu").unwrap().meta.name,
            "setaudioallmenu"
        );
    }

    #[test]
    fn an_empty_argument_shows_the_legend_with_the_stored_style() {
        let __balasan = run("", serde_json::json!({"allmenuAudioStyle": 3}));
        let t = body(&__balasan);
        assert!(t.starts_with("⚠️ *PENGATURAN AUDIO ALL MENU*"), "{t}");
        assert!(
            t.contains("Saat ini All Menu menggunakan varian: *3*"),
            "{t}"
        );
        assert!(run("", serde_json::json!({})).mutations().is_empty());
    }

    #[test]
    fn nilai_tersimpan_nol_atau_null_ditampilkan_sebagai_satu() {
        for s in [
            serde_json::json!({"allmenuAudioStyle": 0}),
            serde_json::json!({"allmenuAudioStyle": null}),
        ] {
            assert!(
                body(&run("", s.clone())).contains("menggunakan varian: *1*"),
                "{s}"
            );
        }
    }

    #[test]
    fn a_style_in_range_is_stored_as_a_number() {
        for n in 1..=4 {
            let r = run(&n.to_string(), serde_json::json!({}));
            let t = body(&r);
            assert!(t.starts_with("✅ *BERHASIL*"), "varian {n}: {t}");
            assert!(t.contains(&format!("*Varian {n}*")), "{t}");
            assert!(t.contains("mengetik *.allmenu*."), "{t}");
            assert_eq!(written(&r), serde_json::json!(n));
        }
    }

    #[test]
    fn a_style_out_of_range_is_rejected_without_writing() {
        for input in ["0", "5", "-1", "99"] {
            let r = run(input, serde_json::json!({}));
            assert!(
                body(&r).starts_with("❌ *GAGAL*"),
                "input {input}: {}",
                body(&r)
            );
            assert!(
                body(&r).contains("harus berupa angka 1 sampai 4"),
                "input {input}"
            );
            assert!(r.mutations().is_empty(), "input {input}");
        }
    }

    #[test]
    fn non_numeric_input_is_rejected() {
        for input in [
            "abc",
            "x2",
            "--3",
            "e4",
            "+",
            "2x",
            "2 apa pun",
            "1-4",
            "3px",
        ] {
            let r = run(input, serde_json::json!({}));
            assert!(
                body(&r).starts_with("❌ *GAGAL*"),
                "input {input}: {}",
                body(&r)
            );
            assert!(r.mutations().is_empty(), "input {input}");
        }
    }

    #[test]
    fn a_successful_write_is_paired_with_the_success_reaction() {
        let r = run("4", serde_json::json!({}));
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => assert_eq!(emoji, "✅"),
            other => panic!("harus Reaction, dapat {other:?}"),
        }
        assert_eq!(r.mutations().len(), 1);
    }
}
