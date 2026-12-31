//! Keluarkan member dari grup.
//!

use oktz_plugin_api::{AksiPeserta, Ctx, Participant, Reply, plugin};

use crate::group::delete::{is_same_group_member, is_same_participant};

/// `findParticipantByNumber` — cocokkan nomor pada wire JID
/// MAUPUN PN peserta, karena grup ber-addressing LID mengirim keduanya.
pub(crate) fn find_participant<'a>(
    roster: &'a [Participant],
    target: &str,
) -> Option<&'a Participant> {
    let want = oktz_plugin_api::registry::jid_user(target);
    roster.iter().find(|p| {
        oktz_plugin_api::registry::jid_user(&p.jid) == want
            || p.phone_number()
                .is_some_and(|pn| oktz_plugin_api::registry::jid_user(pn) == want)
    })
}

fn kick_target(ctx: &Ctx) -> Option<String> {
    if let Some(q) = ctx.quoted() {
        return Some(q.sender.clone());
    }
    ctx.mentioned.first().cloned()
}

///
fn no_target(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.kick.k57e7473ab6",
        &[("p0", &format!("{}", prefix))],
    )
}

const CANT_KICK_SELF: &str = "❌ *ɢᴀɢᴀʟ*\n\n> Tidak bisa kick diri sendiri!";
const NOT_IN_GROUP: &str = "❌ *ɢᴀɢᴀʟ*\n\n> User tidak ditemukan dalam grup!";
/// Pembuat grup (superadmin): server WA menolak remove-nya oleh admin lain.
const CANT_KICK_CREATOR: &str = "❌ *ɢᴀɢᴀʟ*\n\n> Tidak bisa kick pembuat grup!";
const CANT_KICK_OWNER: &str = "❌ *ɢᴀɢᴀʟ*\n\n> Tidak bisa kick owner bot!";
const CANT_KICK_BOT: &str = "❌ *ɢᴀɢᴀʟ*\n\n> Tidak bisa kick bot sendiri!";

/// Target adalah owner bot (config/db/setting) atau pemilik sesi jadibot.
/// Dicek pada wire JID maupun PN peserta: grup LID menyimpan keduanya.
fn target_is_bot_owner(ctx: &Ctx, p: &Participant) -> bool {
    let mut nomor = vec![oktz_plugin_api::registry::jid_user(&p.jid)];
    if let Some(pn) = p.phone_number() {
        nomor.push(oktz_plugin_api::registry::jid_user(pn));
    }
    nomor.iter().any(|n| {
        !n.is_empty()
            && (crate::cek::cekowner::is_owner_gate(ctx, n)
                || (!ctx.jadibot_owner.is_empty()
                    && oktz_plugin_api::registry::jid_user(&ctx.jadibot_owner) == *n))
    })
}

#[plugin(
    name = "kick",
    alias = ["remove", "tendang", "dor"],
    category = "group",
    description = "Kick member dari grup",
    usage = ".kick @user",
    example = ".kick @user",
    cooldown = 5,
    energi = 0,
    is_enabled = true,
    is_owner = false,
    is_premium = false,
    is_group = true,
    is_private = false,
    is_admin = true,
    is_bot_admin = true
)]
pub fn kick(ctx: Ctx) -> Reply {
    let Some(target) = kick_target(&ctx) else {
        return Reply::text(no_target(&ctx.prefix));
    };

    if is_same_participant(&target, &ctx.sender) {
        return Reply::text(CANT_KICK_SELF);
    }

    let Some(p) = find_participant(&ctx.roster.participants, &target) else {
        return Reply::text(NOT_IN_GROUP);
    };

    // `isSameGroupMember` menutup kasus PN di satu sisi, LID di sisi lain
    // ; daftar participant = kamusnya.
    if is_same_group_member(&ctx.roster.participants, &target, &ctx.sender) {
        return Reply::text(CANT_KICK_SELF);
    }

    // Admin biasa BOLEH di-kick admin lain. Yang dikecualikan hanya
    // pembuat grup (superadmin, server WA menolak remove-nya), owner bot,
    // dan bot sendiri.
    if p.is_owner {
        return Reply::text(CANT_KICK_CREATOR);
    }
    if target_is_bot_owner(&ctx, p) {
        return Reply::text(CANT_KICK_OWNER);
    }
    if !ctx.bot_number.is_empty()
        && is_same_group_member(&ctx.roster.participants, &target, &ctx.bot_number)
    {
        return Reply::text(CANT_KICK_BOT);
    }

    // Keluarkan, lalu lapor dengan mention.
    let target_number = crate::common::tampil_jid(&ctx, &target);
    match ctx
        .sock()
        .ubah_peserta(&ctx.chat, std::slice::from_ref(&p.jid), AksiPeserta::Keluar)
    {
        Ok(()) => Reply::text(ctx.tr_fill(
            "plugins.kick.k59023e7606",
            &[("p0", &target_number.to_string())],
        ))
        .with_mentions(
            crate::common::mention_jid(&ctx, &target)
                .into_iter()
                .collect(),
        ),
        Err(_) => Reply::text(crate::common::error_template(&ctx)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::find;
    use oktz_plugin_api::registry::GroupRoster;
    use oktz_plugin_api::{QuotedKind, QuotedMessage, Sock, SockError};
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct StubSock {
        gagal: bool,
        seen: Mutex<Vec<(String, Vec<String>, AksiPeserta)>>,
    }

    impl Sock for StubSock {
        fn ubah_peserta(
            &self,
            jid: &str,
            peserta: &[String],
            aksi: AksiPeserta,
        ) -> Result<(), SockError> {
            self.seen
                .lock()
                .unwrap()
                .push((jid.to_string(), peserta.to_vec(), aksi));
            if self.gagal {
                Err(SockError::baru("gagal"))
            } else {
                Ok(())
            }
        }
        fn ada_whatsapp(
            &self,
            _: &[String],
        ) -> Result<Vec<oktz_plugin_api::AdaWhatsapp>, SockError> {
            Err(SockError::baru("x"))
        }
        fn foto_profil(&self, _: &str, _: &str) -> Result<Option<String>, SockError> {
            Err(SockError::baru("x"))
        }
        fn metadata_grup(&self, _: &str) -> Result<Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn semua_grup(&self) -> Result<Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn set_foto_profil(&self, _: &str, _: &[u8]) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn keluar_grup(&self, _: &str) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn kode_undangan(&self, _: &str) -> Result<String, SockError> {
            Err(SockError::baru("x"))
        }
        fn info_undangan(&self, _: &str) -> Result<Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn buat_grup(&self, _: &str, _: &[String]) -> Result<Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn terima_undangan(&self, _: &str) -> Result<String, SockError> {
            Err(SockError::baru("x"))
        }
        fn tandai_dibaca(&self, _: &[Value]) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn presence(&self, _: &str, _: &str) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn status_teks(&self, _: &str) -> Result<Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn nama_kontak(&self, _: &str) -> Result<String, SockError> {
            Err(SockError::baru("x"))
        }
        fn profil_bisnis(&self, _: &str) -> Result<Option<Value>, SockError> {
            Err(SockError::baru("x"))
        }
        fn set_bio(&self, _: &str) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn set_nama(&self, _: &str) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn hapus_foto_bot(&self) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn blokir(&self, _: &str, _: bool) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
    }

    fn p(jid: &str, admin: bool) -> Participant {
        Participant {
            jid: jid.into(),
            is_admin: admin,
            is_owner: false,
            data: Value::Null,
        }
    }

    fn ctx_with(target: Option<&str>, target_admin: bool) -> Ctx {
        ctx_with_sock(target, target_admin, Arc::new(StubSock::default()))
    }

    fn ctx_with_sock(target: Option<&str>, target_admin: bool, sock: Arc<StubSock>) -> Ctx {
        let roster = GroupRoster {
            participants: vec![
                p("628111@s.whatsapp.net", false),
                p("628999@s.whatsapp.net", target_admin),
            ],
            is_bot_admin: true,
        };
        Ctx {
            prefix: ".".into(),
            command: "kick".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "120363@g.us".into(),
            is_group: true,
            mentioned: target.map(|t| vec![t.to_string()]).unwrap_or_default(),
            roster,
            sock,
            ..Default::default()
        }
    }

    fn body(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    #[test]
    fn registers_plugin_metadata() {
        let e = find("kick").unwrap();
        assert_eq!(e.meta.name, "kick");
        assert_eq!(e.meta.alias, ["remove", "tendang", "dor"]);
        assert_eq!(e.meta.category, "group");
        assert_eq!(e.meta.description, "Kick member dari grup");
        assert_eq!(e.meta.usage, ".kick @user");
        assert_eq!(e.meta.example, ".kick @user");
        assert_eq!(e.meta.cooldown, 5);
        assert_eq!(e.meta.energi, 0);
        assert!(e.meta.is_enabled);
        assert!(e.meta.is_group && e.meta.is_admin && e.meta.is_bot_admin);
        assert!(!e.meta.is_private && !e.meta.is_owner && !e.meta.is_premium);
    }

    #[test]
    fn every_alias_resolves_back_to_this_plugin() {
        for a in ["remove", "tendang", "dor"] {
            assert_eq!(
                find(a).map(|e| e.meta.name.as_str()),
                Some("kick"),
                "alias {a}"
            );
        }
    }

    #[test]
    fn without_quote_or_mention_it_asks_for_a_target() {
        let r = (find("kick").unwrap().handler)(ctx_with(None, false));
        assert_eq!(
            body(&r),
            "❌ *ᴛᴀʀɢᴇᴛ ᴛɪᴅᴀᴋ ᴅɪᴛᴇᴍᴜᴋᴀɴ*\n\n\
             > Reply pesan user atau mention!\n\
             > Contoh: `.kick @user`"
        );
    }

    #[test]
    fn the_usage_example_follows_the_live_prefix() {
        let mut ctx = ctx_with(None, false);
        ctx.prefix = "!".into();
        let r = (find("kick").unwrap().handler)(ctx);
        assert!(body(&r).contains("`!kick @user`"), "{}", body(&r));
    }

    #[test]
    fn kicking_yourself_is_refused_before_the_roster_lookup() {
        let r = (find("kick").unwrap().handler)(ctx_with(Some("628111@s.whatsapp.net"), false));
        assert_eq!(body(&r), CANT_KICK_SELF);
        // Device yang berbeda tapi orang sama.
        let r = (find("kick").unwrap().handler)(ctx_with(Some("628111:5@s.whatsapp.net"), false));
        assert_eq!(body(&r), CANT_KICK_SELF, "LID/PN device harus tetap kena");
    }

    #[test]
    fn a_target_outside_the_roster_is_reported_as_not_in_the_group() {
        let r = (find("kick").unwrap().handler)(ctx_with(Some("628777@s.whatsapp.net"), false));
        assert_eq!(body(&r), NOT_IN_GROUP);
    }

    #[test]
    fn an_admin_target_is_kicked_like_a_member() {
        let sock = Arc::new(StubSock::default());
        let r = (find("kick").unwrap().handler)(ctx_with_sock(
            Some("628999@s.whatsapp.net"),
            true,
            sock.clone(),
        ));
        assert_eq!(body(&r), "✅ @628999 telah dikeluarkan dari grup ini.");
        assert_eq!(sock.seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn the_group_creator_is_refused() {
        let mut ctx = ctx_with(Some("628999@s.whatsapp.net"), true);
        ctx.roster.participants[1].is_owner = true;
        let r = (find("kick").unwrap().handler)(ctx);
        assert_eq!(body(&r), CANT_KICK_CREATOR);
    }

    #[test]
    fn the_bot_owner_is_refused_even_as_plain_member() {
        let mut cfg = oktz_plugin_api::config::Runtime::default();
        cfg.owner.number = vec!["628999".into()];
        let ctx = Ctx {
            config: Arc::new(cfg),
            ..ctx_with(Some("628999@s.whatsapp.net"), false)
        };
        let r = (find("kick").unwrap().handler)(ctx);
        assert_eq!(body(&r), CANT_KICK_OWNER);
    }

    #[test]
    fn the_jadibot_owner_is_refused() {
        let ctx = Ctx {
            jadibot_owner: "628999".into(),
            ..ctx_with(Some("628999@s.whatsapp.net"), false)
        };
        let r = (find("kick").unwrap().handler)(ctx);
        assert_eq!(body(&r), CANT_KICK_OWNER);
    }

    #[test]
    fn the_bot_itself_is_refused() {
        let ctx = Ctx {
            bot_number: "628999@s.whatsapp.net".into(),
            ..ctx_with(Some("628999@s.whatsapp.net"), true)
        };
        let r = (find("kick").unwrap().handler)(ctx);
        assert_eq!(body(&r), CANT_KICK_BOT);
    }

    #[test]
    fn a_plain_member_is_kicked_and_reported_with_a_mention() {
        let sock = Arc::new(StubSock::default());
        let r = (find("kick").unwrap().handler)(ctx_with_sock(
            Some("628999@s.whatsapp.net"),
            false,
            sock.clone(),
        ));
        assert_eq!(body(&r), "✅ @628999 telah dikeluarkan dari grup ini.");
        assert_eq!(
            sock.seen.lock().unwrap().as_slice(),
            [(
                "120363@g.us".to_string(),
                vec!["628999@s.whatsapp.net".to_string()],
                AksiPeserta::Keluar
            )],
            "groupParticipantsUpdate(chat, [id], 'remove')"
        );
    }

    #[test]
    fn a_failed_kick_falls_back_to_the_error_template() {
        let r = (find("kick").unwrap().handler)(ctx_with_sock(
            Some("628999@s.whatsapp.net"),
            false,
            Arc::new(StubSock {
                gagal: true,
                ..StubSock::default()
            }),
        ));
        assert_eq!(body(&r), crate::common::error_template_bawaan(".", "kick"));
    }

    #[test]
    fn a_reply_wins_over_a_mention_just_like_order() {
        let ctx = Ctx {
            quoted: Some(QuotedMessage {
                id: "M1".into(),
                sender: "628999@s.whatsapp.net".into(),
                chat: "120363@g.us".into(),
                text: "hai".into(),
                kind: QuotedKind::Text,
                mimetype: None,
                file_name: None,
                from_me: false,
                timestamp: 0,
            }),
            mentioned: vec!["628777@s.whatsapp.net".into()],
            ..ctx_with(Some("628777@s.whatsapp.net"), false)
        };
        let r = (find("kick").unwrap().handler)(ctx);
        assert_eq!(
            body(&r),
            "✅ @628999 telah dikeluarkan dari grup ini.",
            "quoted yang dipakai, jadi bukan 'tidak ditemukan'"
        );
    }

    #[test]
    fn participant_lookup_ignores_the_server_part() {
        let roster = vec![p("628999@s.whatsapp.net", false), p("628000@lid", true)];
        assert_eq!(
            find_participant(&roster, "628999@lid").map(|p| p.jid.as_str()),
            Some("628999@s.whatsapp.net")
        );
        assert_eq!(
            find_participant(&roster, "628000@s.whatsapp.net").map(|p| p.jid.as_str()),
            Some("628000@lid")
        );
        assert!(find_participant(&roster, "628777@s.whatsapp.net").is_none());
        assert!(find_participant(&[], "628999@s.whatsapp.net").is_none());
        assert!(
            find_participant(&roster, "").is_none(),
            "target kosong tidak cocok"
        );
    }
}
