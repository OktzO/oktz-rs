//! Sakelar anti SPR/antirelay dan watermark Unicode tak terlihat.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::Value;

pub(crate) const ON: &str = "✅ *ᴀɴᴛɪsᴘʀ ᴀᴋᴛɪꜰ*\n\n> Pesan SPR/targeted dan watermark Unicode tak terlihat akan dihapus otomatis.";
pub(crate) const OFF: &str = "❌ *ᴀɴᴛɪsᴘʀ ɴᴏɴᴀᴋᴛɪꜰ*\n\n> Deteksi SPR/antirelay dinonaktifkan.";
pub(crate) const BAD_ACTION: &str = "❌ *ᴘɪʟɪʜᴀɴ ᴛɪᴅᴀᴋ ᴠᴀʟɪᴅ*\n\n> Gunakan: on atau off";

#[plugin(
    name = "antispr",
    alias = ["antirelay", "nochop"],
    category = "group",
    description = "Hapus pesan SPR/antirelay dan watermark Unicode tak terlihat di grup",
    usage = ".antispr <on/off>",
    example = ".antispr on",
    cooldown = 3,
    energi = 0,
    is_group = true,
    is_private = false,
    is_admin = true,
    is_bot_admin = true
)]
pub fn antispr(ctx: Ctx) -> Reply {
    let action = ctx
        .args
        .first()
        .map(|a| a.to_lowercase())
        .unwrap_or_default();

    if action.is_empty() {
        let status = ctx
            .group_field("antispr")
            .and_then(Value::as_str)
            .unwrap_or("off");
        return Reply::text(format!(
            "🛡️ *ᴀɴᴛɪsᴘʀ*\n\n> Status: *{}*\n\n> Deteksi pesan SPR/antirelay (targeted/pairwise, marker kosong) dan watermark Unicode tak terlihat, lalu hapus untuk semua.\n> Bot harus admin grup.\n\n> `{}antispr on`\n> `{}antispr off`",
            if status == "on" {
                "✅ Aktif"
            } else {
                "❌ Nonaktif"
            },
            ctx.prefix,
            ctx.prefix
        ));
    }

    let write = |message: &str, status: &str| {
        Reply::text(message).with_mutation(Mutation::SetGroup {
            jid: ctx.chat.clone(),
            data: serde_json::json!({ "antispr": status }),
        })
    };

    match action.as_str() {
        "on" => write(ON, "on"),
        "off" => write(OFF, "off"),
        _ => Reply::text(BAD_ACTION),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(group: Value, text: &str) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "antispr".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "120363@g.us".into(),
            is_group: true,
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            group_data: group,
            ..Default::default()
        };
        (oktz_plugin_api::find("antispr").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn written(r: &Reply) -> &Value {
        assert_eq!(r.mutations().len(), 1, "harus tepat satu mutasi");
        match &r.mutations()[0] {
            Mutation::SetGroup { jid, data } => {
                assert_eq!(jid, "120363@g.us");
                data
            }
            other => panic!("harus SetGroup, dapat {other:?}"),
        }
    }

    #[test]
    fn registers_plugin_metadata() {
        let p = oktz_plugin_api::find("antispr").unwrap();
        assert_eq!(p.meta.name, "antispr");
        assert_eq!(p.meta.alias, ["antirelay", "nochop"]);
        assert_eq!(p.meta.category, "group");
        assert_eq!(
            p.meta.description,
            "Hapus pesan SPR/antirelay dan watermark Unicode tak terlihat di grup"
        );
        assert_eq!(p.meta.usage, ".antispr <on/off>");
        assert_eq!(p.meta.example, ".antispr on");
        assert_eq!(p.meta.cooldown, 3);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_group && !p.meta.is_private);
        assert!(p.meta.is_admin && p.meta.is_bot_admin);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["antirelay", "nochop"] {
            assert_eq!(oktz_plugin_api::find(a).unwrap().meta.name, "antispr");
        }
    }

    #[test]
    fn no_argument_reports_status_and_writes_nothing() {
        let r = run(serde_json::json!({}), "");
        assert!(text_of(&r).contains("Nonaktif"), "{}", text_of(&r));
        assert!(text_of(&r).contains(".antispr on"), "{}", text_of(&r));
        assert!(r.mutations().is_empty());
        assert!(
            text_of(&run(serde_json::json!({"antispr": "on"}), "")).contains("Aktif"),
            "on literal must show aktif"
        );
        assert!(
            text_of(&run(serde_json::json!({"antispr": true}), "")).contains("Nonaktif"),
            "boolean true is not the on literal"
        );
    }

    #[test]
    fn on_and_off_write_a_string_and_do_not_react() {
        let on = run(serde_json::json!({}), "on");
        assert_eq!(text_of(&on), ON);
        assert_eq!(written(&on), &serde_json::json!({ "antispr": "on" }));
        assert!(!matches!(on.without_mutations(), Reply::Reaction { .. }));

        let off = run(serde_json::json!({"antispr": "on"}), "off");
        assert_eq!(text_of(&off), OFF);
        assert_eq!(written(&off), &serde_json::json!({ "antispr": "off" }));
    }

    #[test]
    fn an_unknown_action_is_refused_and_nothing_is_written() {
        let r = run(serde_json::json!({}), "mungkin");
        assert_eq!(text_of(&r), BAD_ACTION);
        assert!(r.mutations().is_empty());
    }
}
