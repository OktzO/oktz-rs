//! Sakelar NSFW per grup: `.nsfw on/off`.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::Value;

const PETUNJUK: &str = "🔞 *NSFW*\n\n> `.nsfw on/off`";
const DITOLAK: &str = "❌ Khusus *Owner/Premium/Partner*";

#[plugin(
    name = "nsfw",
    category = "nsfw",
    description = "Aktifkan NSFW: private premium saja, grup wajib `.nsfw on` (owner/premium/partner)",
    usage = ".nsfw <on/off>",
    example = ".nsfw on",
    cooldown = 3,
    energi = 0,
    is_group = true,
    is_private = false
)]
pub fn nsfw(ctx: Ctx) -> Reply {
    let action = ctx
        .args
        .first()
        .map(|a| a.to_lowercase())
        .unwrap_or_default();

    if action.is_empty() {
        let status = ctx
            .group_field("nsfw")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        return Reply::text(ctx.tr_fill(
            "plugins.nsfw.k01ab5a4c6f",
            &[("p0", (if status { "✅ Aktif" } else { "❌ Nonaktif" }))],
        ));
    }

    let izinkan = ctx.is_owner
        || crate::cek::cekowner::is_premium_gate(&ctx, &crate::common::id_dari_target(&ctx.sender));
    if !izinkan {
        return Reply::text(DITOLAK);
    }

    let write = |message: &str, on: bool| {
        Reply::text(message).with_mutation(Mutation::SetGroup {
            jid: ctx.chat.clone(),
            data: serde_json::json!({ "nsfw": on }),
        })
    };

    match action.as_str() {
        "on" => write("✅ *NSFW diaktifkan*", true).with_reaction("✅"),
        "off" => write("❌ *NSFW dinonaktifkan*", false).with_reaction("❌"),
        _ => Reply::text(PETUNJUK),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::Participant;
    use oktz_plugin_api::registry::GroupRoster;

    fn run(is_owner: bool, is_admin: bool, premium: bool, text: &str) -> Reply {
        run_as("628111@s.whatsapp.net", is_owner, is_admin, premium, text)
    }

    fn run_as(sender: &str, is_owner: bool, is_admin: bool, premium: bool, text: &str) -> Reply {
        run_roles(sender, is_owner, is_admin, premium, false, text)
    }

    fn run_roles(
        sender: &str,
        is_owner: bool,
        is_admin: bool,
        premium: bool,
        partner: bool,
        text: &str,
    ) -> Reply {
        let ctx = Ctx {
            command: "nsfw".into(),
            sender: sender.into(),
            chat: "120363@g.us".into(),
            is_group: true,
            is_owner,
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            roster: GroupRoster {
                participants: vec![Participant {
                    jid: "628111@s.whatsapp.net".into(),
                    is_admin,
                    is_owner: false,
                    data: serde_json::Value::Null,
                }],
                ..Default::default()
            },
            settings: serde_json::json!({
                "premiumUsers": if premium {
                    ["628111@s.whatsapp.net"].to_vec()
                } else {
                    Vec::new()
                },
                "partnerUsers": if partner {
                    ["628111@s.whatsapp.net"].to_vec()
                } else {
                    Vec::new()
                }
            }),
            ..Default::default()
        };
        (oktz_plugin_api::find("nsfw").unwrap().handler)(ctx)
    }

    fn written(r: &Reply) -> Value {
        assert_eq!(r.mutations().len(), 1, "harus tepat satu mutasi");
        match &r.mutations()[0] {
            Mutation::SetGroup { jid, data } => {
                assert_eq!(jid, "120363@g.us");
                data.clone()
            }
            other => panic!("harus SetGroup, dapat {other:?}"),
        }
    }

    #[test]
    fn owner_tanpa_premium_boleh_menyalakan() {
        let data = written(&run(true, false, false, "on"));
        assert_eq!(data["nsfw"], true);
    }

    #[test]
    fn admin_tanpa_premium_ditolak() {
        let r = run(false, true, false, "on");
        assert!(r.mutations().is_empty());
        assert!(
            r.without_mutations()
                .text_body()
                .unwrap()
                .contains("Premium")
        );
    }

    #[test]
    fn admin_premium_boleh_menyalakan() {
        let data = written(&run(false, true, true, "on"));
        assert_eq!(data["nsfw"], true);
    }

    #[test]
    fn premium_biasa_boleh_menyalakan_tanpa_jadi_admin() {
        let data = written(&run(false, false, true, "on"));
        assert_eq!(data["nsfw"], true);
    }

    #[test]
    fn partner_boleh_menyalakan() {
        let data = written(&run_roles(
            "628111@s.whatsapp.net",
            false,
            false,
            false,
            true,
            "on",
        ));
        assert_eq!(data["nsfw"], true);
    }

    #[test]
    fn admin_non_premium_bukan_partner_tetap_ditolak() {
        let r = run_roles("628111@s.whatsapp.net", false, true, false, false, "on");
        assert!(r.mutations().is_empty());
        assert!(
            r.without_mutations()
                .text_body()
                .unwrap()
                .contains("Owner/Premium/Partner")
        );
    }

    #[test]
    fn default_status_nonaktif() {
        let r = run(false, true, false, "");
        assert!(
            r.without_mutations()
                .text_body()
                .unwrap()
                .contains("Nonaktif")
        );
    }

    #[test]
    fn off_menulis_false() {
        let data = written(&run(true, false, false, "off"));
        assert_eq!(data["nsfw"], false);
    }

    #[test]
    fn admin_premium_dengan_device_boleh_menyalakan() {
        let data = written(&run_as("628111:5@s.whatsapp.net", false, true, true, "on"));
        assert_eq!(data["nsfw"], true);
    }

    #[test]
    fn argumen_salah_kasih_petunjuk() {
        let r = run(true, false, false, "mungkin");
        assert!(r.mutations().is_empty());
        assert!(
            r.without_mutations()
                .text_body()
                .unwrap()
                .contains(".nsfw on/off")
        );
    }
}
