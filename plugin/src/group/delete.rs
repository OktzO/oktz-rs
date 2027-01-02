//! Hapus pesan yang di-reply.
//!

use oktz_plugin_api::{Ctx, Participant, Reply, plugin};

pub(crate) const NO_QUOTE: &str = "⚠️ *Reply pesan yang ingin dihapus!*";
pub(crate) const BOT_NOT_ADMIN: &str = "⚠️ *Bot harus jadi admin untuk hapus pesan orang lain!*";
pub(crate) const NOT_ADMIN: &str = "⚠️ *Hanya admin yang bisa hapus pesan orang lain!*";
/// Hapus gagal karena pesan hilang/terlalu lama.
pub(crate) const GAGAL_HILANG: &str =
    "❌ *Gagal menghapus!*\n> Pesan mungkin sudah dihapus atau terlalu lama.";
/// `err.message` menyebut `not found`/`forbidden`.
pub(crate) fn pesan_hilang(error: &str) -> bool {
    let e = error.to_lowercase();
    e.contains("not found") || e.contains("forbidden")
}

/// untuk JID `@s.whatsapp.net`.
fn normalize(jid: &str) -> String {
    if let Some(base) = jid.trim().strip_suffix("@s.whatsapp.net")
        && let Some((head, _)) = base.split_once(':')
    {
        return format!("{head}@s.whatsapp.net");
    }
    jid.trim().to_string()
}

fn digits(jid: &str) -> String {
    jid.chars().filter(char::is_ascii_digit).collect()
}

/// `isSameParticipant`.
pub(crate) fn is_same_participant(a: &str, b: &str) -> bool {
    let (a, b) = (normalize(a), normalize(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let (na, nb) = (digits(&a), digits(&b));
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    na == nb || na.ends_with(&nb) || nb.ends_with(&na)
}

/// `findParticipantByNumber` — dicocokkan pada bagian
/// sebelum `@`; roster Rust hanya menyimpan satu JID per peserta.
fn find_by_number<'a>(roster: &'a [Participant], target: &str) -> Option<&'a Participant> {
    let want = oktz_plugin_api::registry::jid_user(target);
    roster.iter().find(|p| {
        oktz_plugin_api::registry::jid_user(&p.jid) == want
            || p.phone_number()
                .is_some_and(|pn| oktz_plugin_api::registry::jid_user(pn) == want)
    })
}

/// `isSameGroupMember`.
pub(crate) fn is_same_group_member(roster: &[Participant], a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if is_same_participant(a, b) {
        return true;
    }
    match (find_by_number(roster, a), find_by_number(roster, b)) {
        (Some(x), Some(y)) => x.jid == y.jid,
        _ => false,
    }
}

#[plugin(
    name = "delete",
    alias = ["del", "hapus", "d"],
    category = "group",
    description = "Hapus pesan dengan reply",
    usage = ".delete (reply pesan)",
    example = ".delete",
    cooldown = 3,
    energi = 0,
    is_group = true,
    is_private = false,
    is_admin = true
)]
pub fn delete(ctx: Ctx) -> Reply {
    let Some(quoted) = ctx.quoted() else {
        return Reply::text(NO_QUOTE);
    };

    let is_own_message = quoted.from_me
        || is_same_group_member(&ctx.roster.participants, &quoted.sender, &ctx.sender)
        // Grup LID: quoted sender LID, ctx.sender PN, roster tanpa `_pn`
        // tidak menjembatani; sender_raw LID adalah jembatan identitasnya.
        || (!ctx.sender_raw.is_empty()
            && is_same_group_member(
                &ctx.roster.participants,
                &quoted.sender,
                &ctx.sender_raw,
            ));
    let is_bot_message = quoted.from_me;

    if !is_own_message && !is_bot_message {
        if !ctx.roster.is_bot_admin {
            return Reply::text(BOT_NOT_ADMIN);
        }
        // `ctx.is_admin` adalah keputusan gate permission (termasuk cocok
        // LID mentah dan akun bot sendiri); roster saja bisa gagal
        // mencocokkan PN pengirim ke participant LID tanpa `_pn`.
        if !ctx.is_admin
            && !ctx.roster.is_admin(&ctx.sender)
            && !ctx.is_owner
            && !ctx.is_bot_controller
        {
            return Reply::text(NOT_ADMIN);
        }
    }

    // `participant` = `rawParticipant || quotedSender`; di Rust `sender`
    // sudah `ci.participant` (lihat `quoted_of` pipeline).
    // Sukses: reaksi ✅.
    match ctx
        .sock()
        .hapus_pesan(&ctx.chat, &quoted.id, &quoted.sender, quoted.from_me)
    {
        Ok(()) => Reply::reaction("✅"),
        Err(e) if pesan_hilang(&e.pesan) => Reply::text(GAGAL_HILANG),
        // Selain itu hanya reaksi ❌.
        Err(_) => Reply::reaction("❌"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::registry::GroupRoster;
    use oktz_plugin_api::{QuotedKind, QuotedMessage, Sock, SockError};
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct StubSock {
        err: Option<String>,
        seen: Mutex<Vec<(String, String, String, bool)>>,
    }

    impl Sock for StubSock {
        fn hapus_pesan(
            &self,
            chat: &str,
            message_id: &str,
            participant: &str,
            from_me: bool,
        ) -> Result<(), SockError> {
            self.seen.lock().unwrap().push((
                chat.to_string(),
                message_id.to_string(),
                participant.to_string(),
                from_me,
            ));
            match &self.err {
                Some(e) => Err(SockError::baru(e.clone())),
                None => Ok(()),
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
        fn metadata_grup(&self, _: &str) -> Result<serde_json::Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn semua_grup(&self) -> Result<serde_json::Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn ubah_peserta(
            &self,
            _: &str,
            _: &[String],
            _: oktz_plugin_api::AksiPeserta,
        ) -> Result<(), SockError> {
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
        fn info_undangan(&self, _: &str) -> Result<serde_json::Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn buat_grup(&self, _: &str, _: &[String]) -> Result<serde_json::Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn terima_undangan(&self, _: &str) -> Result<String, SockError> {
            Err(SockError::baru("x"))
        }
        fn tandai_dibaca(&self, _: &[serde_json::Value]) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn presence(&self, _: &str, _: &str) -> Result<(), SockError> {
            Err(SockError::baru("x"))
        }
        fn status_teks(&self, _: &str) -> Result<serde_json::Value, SockError> {
            Err(SockError::baru("x"))
        }
        fn nama_kontak(&self, _: &str) -> Result<String, SockError> {
            Err(SockError::baru("x"))
        }
        fn profil_bisnis(&self, _: &str) -> Result<Option<serde_json::Value>, SockError> {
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
            data: serde_json::json!({}),
        }
    }

    struct Opts {
        quoted_sender: Option<&'static str>,
        from_me: bool,
        bot_admin: bool,
        sender_admin: bool,
        is_owner: bool,
    }

    fn ctx_with(o: Opts) -> Ctx {
        ctx_with_sock(o, Arc::new(StubSock::default()))
    }

    fn ctx_with_sock(o: Opts, sock: Arc<StubSock>) -> Ctx {
        let roster = GroupRoster {
            participants: vec![
                p("628111@s.whatsapp.net", o.sender_admin),
                p("628999@s.whatsapp.net", false),
            ],
            is_bot_admin: o.bot_admin,
        };
        Ctx {
            prefix: ".".into(),
            command: "delete".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "120363@g.us".into(),
            is_group: true,
            is_owner: o.is_owner,
            roster,
            sock,
            quoted: o.quoted_sender.map(|s| QuotedMessage {
                id: "MSG1".into(),
                sender: s.into(),
                chat: "120363@g.us".into(),
                text: "halo".into(),
                kind: QuotedKind::Text,
                mimetype: None,
                file_name: None,
                from_me: o.from_me,
                timestamp: 0,
            }),
            ..Default::default()
        }
    }

    fn body(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    /// Gerbang lolos + hapus berhasil: reaksi ✅.
    fn assert_pending(r: &Reply) {
        assert!(
            matches!(r.without_mutations(), Reply::Reaction { emoji, .. } if emoji == "✅"),
            "harus bereaksi ✅: {r:?}"
        );
    }

    #[test]
    fn registers_plugin_metadata() {
        let p = oktz_plugin_api::find("delete").unwrap();
        assert_eq!(p.meta.name, "delete");
        assert_eq!(p.meta.alias, ["del", "hapus", "d"]);
        assert_eq!(p.meta.category, "group");
        assert_eq!(p.meta.description, "Hapus pesan dengan reply");
        assert_eq!(p.meta.usage, ".delete (reply pesan)");
        assert_eq!(p.meta.example, ".delete");
        assert_eq!(p.meta.cooldown, 3);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_group && p.meta.is_admin);
        assert!(!p.meta.is_bot_admin, "is_bot_admin false");
        assert!(!p.meta.is_private && !p.meta.is_owner && !p.meta.is_premium);
    }

    #[test]
    fn every_alias_resolves_back_to_this_plugin() {
        for a in ["del", "hapus", "d"] {
            assert_eq!(
                oktz_plugin_api::find(a).map(|p| p.meta.name.as_str()),
                Some("delete")
            );
        }
    }

    #[test]
    fn without_a_reply_it_asks_for_one() {
        let r = (oktz_plugin_api::find("delete").unwrap().handler)(Ctx {
            prefix: ".".into(),
            chat: "120363@g.us".into(),
            ..Default::default()
        });
        assert_eq!(body(&r), NO_QUOTE);
    }

    #[test]
    fn replying_to_your_own_message_needs_no_admin_rights() {
        let r = (oktz_plugin_api::find("delete").unwrap().handler)(ctx_with(Opts {
            quoted_sender: Some("628111@s.whatsapp.net"),
            from_me: true,
            bot_admin: false,
            sender_admin: false,
            is_owner: false,
        }));
        assert_pending(&r);
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn a_member_who_is_also_the_roster_sender_passes_the_own_check() {
        let r = (oktz_plugin_api::find("delete").unwrap().handler)(ctx_with(Opts {
            quoted_sender: Some("628111@s.whatsapp.net"),
            from_me: false,
            bot_admin: false,
            sender_admin: false,
            is_owner: false,
        }));
        assert_pending(&r);
    }

    #[test]
    fn deleting_someone_elses_message_needs_a_bot_that_is_admin() {
        let r = (oktz_plugin_api::find("delete").unwrap().handler)(ctx_with(Opts {
            quoted_sender: Some("628999@s.whatsapp.net"),
            from_me: false,
            bot_admin: false,
            sender_admin: true,
            is_owner: true,
        }));
        assert_eq!(body(&r), BOT_NOT_ADMIN);
    }

    #[test]
    fn with_the_bot_as_admin_the_caller_must_be_admin_or_owner() {
        let guest = (oktz_plugin_api::find("delete").unwrap().handler)(ctx_with(Opts {
            quoted_sender: Some("628999@s.whatsapp.net"),
            from_me: false,
            bot_admin: true,
            sender_admin: false,
            is_owner: false,
        }));
        assert_eq!(body(&guest), NOT_ADMIN);

        for is_owner in [true, false] {
            let allowed = (oktz_plugin_api::find("delete").unwrap().handler)(ctx_with(Opts {
                quoted_sender: Some("628999@s.whatsapp.net"),
                from_me: false,
                bot_admin: true,
                sender_admin: true,
                is_owner,
            }));
            assert_pending(&allowed);
        }
    }

    #[test]
    fn participant_matching_follows_the_number_rules() {
        let roster = vec![p("628999@lid", false)];
        assert!(is_same_participant("628999@s.whatsapp.net", "628999@lid"));
        assert!(is_same_participant(
            "628999:5@s.whatsapp.net",
            "628999@s.whatsapp.net"
        ));
        assert!(!is_same_participant(
            "628999@s.whatsapp.net",
            "628111@s.whatsapp.net"
        ));
        assert!(!is_same_participant("", "628999@s.whatsapp.net"));
        // Berbeda di roster tapi nomornya sama → tetap member yang sama.
        assert!(is_same_group_member(
            &roster,
            "628999@s.whatsapp.net",
            "628999:3@s.whatsapp.net"
        ));
        assert!(!is_same_group_member(
            &roster,
            "628999@s.whatsapp.net",
            "628111@s.whatsapp.net"
        ));
        // Roster kosong tidak mengubah apa pun: `isSameParticipant` memutuskan
        assert!(is_same_group_member(
            &[],
            "628999@s.whatsapp.net",
            "628999@lid"
        ));
        assert!(!is_same_group_member(&[], "628999@s.whatsapp.net", ""));
    }

    #[test]
    fn ctx_is_admin_dari_gate_mengalahkan_roster_yang_gagal_cocok() {
        // Roster tidak mencocokkan pengirim sebagai admin (LID/PN),
        // tapi gate permission sudah memutuskan dia admin.
        let mut ctx = ctx_with(Opts {
            quoted_sender: Some("628999@s.whatsapp.net"),
            from_me: false,
            bot_admin: true,
            sender_admin: false,
            is_owner: false,
        });
        ctx.is_admin = true;
        let r = (oktz_plugin_api::find("delete").unwrap().handler)(ctx);
        assert_pending(&r);
        // Pemilik jadibot juga lolos tanpa admin grup.
        let mut ctx = ctx_with(Opts {
            quoted_sender: Some("628999@s.whatsapp.net"),
            from_me: false,
            bot_admin: true,
            sender_admin: false,
            is_owner: false,
        });
        ctx.is_bot_controller = true;
        let r = (oktz_plugin_api::find("delete").unwrap().handler)(ctx);
        assert_pending(&r);
    }

    #[test]
    fn hapus_gagal_karena_hilang_menampilkan_teks() {
        let r = (oktz_plugin_api::find("delete").unwrap().handler)(ctx_with_sock(
            Opts {
                quoted_sender: Some("628999@s.whatsapp.net"),
                from_me: false,
                bot_admin: true,
                sender_admin: true,
                is_owner: false,
            },
            Arc::new(StubSock {
                err: Some("sendMessage{delete}: not found".into()),
                ..StubSock::default()
            }),
        ));
        assert_eq!(body(&r), GAGAL_HILANG);
    }

    #[test]
    fn hapus_gagal_lainnya_hanya_reaksi_silang() {
        let r = (oktz_plugin_api::find("delete").unwrap().handler)(ctx_with_sock(
            Opts {
                quoted_sender: Some("628999@s.whatsapp.net"),
                from_me: false,
                bot_admin: true,
                sender_admin: true,
                is_owner: false,
            },
            Arc::new(StubSock {
                err: Some("lainnya".into()),
                ..StubSock::default()
            }),
        ));
        assert!(
            matches!(r.without_mutations(), Reply::Reaction { emoji, .. } if emoji == "❌"),
            "harus bereaksi ❌: {r:?}"
        );
    }
}
