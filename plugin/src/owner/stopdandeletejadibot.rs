use oktz_plugin_api::{Ctx, Reply, plugin};

pub(crate) fn help(prefix: &str) -> String {
    format!(
        "🗑️ *sᴛᴏᴘ & ᴅᴇʟᴇᴛᴇ ᴊᴀᴅɪʙᴏᴛ*\n\n> Pilih target dengan mention atau reply:\n\n> Contow: `{prefix}stopdandeletejadibot @628xxx`",
        prefix = prefix
    )
}

#[plugin(
    name = "stopdandeletejadibot",
    alias = ["deletejadibot", "removejadibot", "hapusjadibot"],
    category = "owner",
    description = "Stop dan hapus session jadibot user secara permanen",
    usage = ".stopdandeletejadibot @user",
    example = ".stopdandeletejadibot @628xxx",
    cooldown = 10,
    energi = 0,
    is_owner = true,
    is_premium = false,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn stop_dan_delete_jadibot(ctx: Ctx) -> Reply {
    let target = crate::owner::addprem::ekstrak_target(
        ctx.quoted.as_ref().map(|q| q.sender.as_str()),
        &ctx.mentioned,
        &ctx.args,
    );
    if target.is_empty() {
        return Reply::text(help(&ctx.prefix));
    }

    let scopes = ctx.jadibot().jadibot_scopes(&target);
    if scopes.is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.stopdandeletejadibot.k3e1a2a10ac",
            &[("p0", &target.to_string())],
        ));
    }

    let mut berhasil = 0;
    let mut gagal = Vec::new();
    for scope in &scopes {
        match ctx.jadibot().jadibot_stop(scope) {
            Ok(()) => berhasil += 1,
            Err(e) => gagal.push(e),
        }
    }

    let mut teks = ctx.tr_fill(
        "plugins.stopdandeletejadibot.k7128d86c8a",
        &[
            ("p0", &format!("{}", berhasil)),
            ("p1", &target.to_string()),
        ],
    );
    if !gagal.is_empty() {
        teks.push_str(&ctx.tr_fill(
            "plugins.stopdandeletejadibot.k57ff21e819",
            &[
                ("p0", &format!("{}", gagal.len())),
                ("p1", &gagal.join("; ").to_string()),
            ],
        ));
    }
    Reply::text(teks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_jadibot::StubJadibot;
    use oktz_plugin_api::{QuotedKind, QuotedMessage};
    use std::sync::Arc;

    fn ctx(
        jadibot: Arc<StubJadibot>,
        quoted: Option<&str>,
        mentioned: &[&str],
        args: &[&str],
    ) -> Ctx {
        Ctx {
            text: args.join(" "),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            prefix: ".".into(),
            command: "stopdandeletejadibot".into(),
            is_owner: true,
            jadibot,
            mentioned: mentioned.iter().map(|s| (*s).to_string()).collect(),
            quoted: quoted.map(|s| QuotedMessage {
                id: "ID".into(),
                sender: s.into(),
                chat: "628111@s.whatsapp.net".into(),
                text: String::new(),
                kind: QuotedKind::Text,
                mimetype: None,
                file_name: None,
                from_me: false,
                timestamp: 0,
            }),
            ..Default::default()
        }
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .expect("harus ada teks")
            .to_string()
    }

    fn scopes(jadibot: &StubJadibot, owner: &str, daftar: &[&str]) {
        jadibot.scopes.lock().unwrap().insert(
            owner.into(),
            daftar.iter().map(|s| (*s).to_string()).collect(),
        );
    }

    #[test]
    fn tanpa_target_menampilkan_kartu_pakai() {
        let r = stop_dan_delete_jadibot(ctx(Arc::new(StubJadibot::default()), None, &[], &[]));
        assert!(teks(&r).contains("sᴛᴏᴘ & ᴅᴇʟᴇᴛᴇ ᴊᴀᴅɪʙᴏᴛ"));
    }

    #[test]
    fn target_dari_reply_dinormalkan_dan_dihentikan() {
        let jadibot = StubJadibot::default();
        scopes(
            &jadibot,
            "628999",
            &["main:jadibot:628999:628999", "main:jadibot:628999:628998"],
        );
        let jadibot = Arc::new(jadibot);
        let r = stop_dan_delete_jadibot(ctx(
            Arc::clone(&jadibot),
            Some("628999:3@s.whatsapp.net"),
            &[],
            &[],
        ));
        assert_eq!(
            *jadibot.dihentikan.lock().unwrap(),
            ["main:jadibot:628999:628999", "main:jadibot:628999:628998"]
        );
        assert!(teks(&r).contains('2'));
    }

    #[test]
    fn target_dari_mention_dan_argumen_juga_dikenali() {
        let jadibot = StubJadibot::default();
        scopes(&jadibot, "628777", &["main:jadibot:628777:628777"]);
        scopes(&jadibot, "628888", &["main:jadibot:628888:628888"]);
        let jadibot = Arc::new(jadibot);

        stop_dan_delete_jadibot(ctx(
            Arc::clone(&jadibot),
            None,
            &["628777@s.whatsapp.net"],
            &[],
        ));
        stop_dan_delete_jadibot(ctx(Arc::clone(&jadibot), None, &[], &["628888"]));

        assert_eq!(
            *jadibot.dihentikan.lock().unwrap(),
            ["main:jadibot:628777:628777", "main:jadibot:628888:628888"]
        );
    }
}
