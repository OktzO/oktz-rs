use std::time::{Duration, Instant};

use super::antispr::gate_antispr;
use super::detection::{build_protection_text_variants, is_at_in_url, normalize_protection_text};
use super::helpers::{
    is_admin_check, is_bot_admin_check, is_same_participant, num_hit, sender_tag,
};
use super::links::{gate_antilink, gate_antilink_all, gate_antilink_gc};
use super::media::{gate_antidocument, gate_antimedia, gate_antisticker};
use super::mini_regex::MiniRegex;
use super::moderation::{gate_antibot, gate_mute, gate_muted_member, gate_mutegc, gate_slowmode};
use super::runner::GateFn;
use super::scanners::{contains_any_link, contains_link, contains_wa_specific_link};
use super::status::{gate_anti_swgc, gate_antitagsw, gate_hidetag};
use super::text::{gate_anti_custom, gate_anti_judol, gate_anti_phising};
use super::*;

const BOT: &str = "628999@s.whatsapp.net";

fn admin_participant(num: &str) -> Participant {
    Participant {
        id: format!("{num}@s.whatsapp.net"),
        admin: true,
        ..Default::default()
    }
}

fn member_participant(num: &str) -> Participant {
    Participant {
        id: format!("{num}@s.whatsapp.net"),
        ..Default::default()
    }
}

fn caller() -> GroupCaller {
    GroupCaller {
        sender: "628111@s.whatsapp.net".into(),
        chat: "120363@g.us".into(),
        is_group: true,
        // `is_bot_admin` is separate from roster checks; `env()` lists the
        // bot as an admin, so default to true for consistency.
        is_bot_admin: true,
        ..Default::default()
    }
}

/// Env standar: bot adalah admin, sender bukan admin.
fn env() -> GateEnv {
    GateEnv {
        bot_number: BOT.into(),
        // Metadata tersedia — roster-nya sudah ada, jadi gate boleh cek
        // admin. Metadata yang GAGAL diuji terpisah.
        metadata_available: true,
        participants: vec![
            admin_participant("628999"),
            admin_participant("628222"),
            member_participant("628111"),
            member_participant("628333"),
        ],
        now_ms: 100_000,
        ..Default::default()
    }
}

fn input<'a>(c: &'a GroupCaller, s: &'a GroupSettings, e: &'a GateEnv) -> GateInput<'a> {
    GateInput {
        caller: c,
        settings: s,
        env: e,
        last_message_ms: 0,
    }
}

/// Jalankan satu gate langsung, tanpa framework.
fn run_one(gate: GateFn, c: &GroupCaller, s: &GroupSettings, e: &GateEnv) -> GateOutcome {
    gate(&input(c, s, e))
}

// ==================================================================
// Framework
// ==================================================================

#[test]
fn non_group_message_skips_whole_chain() {
    let mut c = caller();
    c.is_group = false;
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    let e = env();
    assert_eq!(
        default_gate_chain().run(&input(&c, &s, &e)),
        Decision::Allow
    );
}

#[test]
fn newsletter_skips_whole_chain() {
    let mut c = caller();
    c.is_newsletter = true;
    c.body = "cek https://spam.com".into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    let e = env();
    assert_eq!(
        default_gate_chain().run(&input(&c, &s, &e)),
        Decision::Allow
    );
}

#[test]
fn nothing_configured_allows_everything() {
    let mut c = caller();
    c.body = "halo cek https://x.com sama wa.me/12345".into();
    let s = GroupSettings::default();
    let e = env();
    assert_eq!(
        default_gate_chain().run(&input(&c, &s, &e)),
        Decision::Allow
    );
}

#[test]
fn default_chain_order_is_stable() {
    assert_eq!(
        default_gate_chain().gate_names(),
        vec![
            "antispr",
            "antijudol",
            "antiphising",
            "anticustom",
            "antilink",
            "antilinkgc",
            "antilinkall",
            "antihidetag",
            "antitagsw",
            "antiswgc",
            "antidocument",
            "antibot",
            "mute",
            "mutedmember",
            "mutegc",
            "slowmode",
            "antisticker",
            "antimedia",
        ]
    );
}

// ---- ORDER: when two gates both match, the earlier gate wins ----

#[test]
fn antilink_reply_in_english_when_env_lang_is_en() {
    let mut c = caller();
    c.body = "https://spam.com".into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    let e = GateEnv {
        lang: "en".into(),
        ..env()
    };
    let d = run_one(gate_antilink, &c, &s, &e);
    match d {
        GateOutcome::Decide(Decision::DeleteAndReply(t)) => {
            assert!(t.contains("Message deleted."), "harus balas Inggris: {t}");
            assert!(!t.contains("Pesan dihapus."), "tidak boleh Indonesia: {t}");
        }
        other => panic!("harus hapus+balas, dapat {other:?}"),
    }
}

#[test]
fn order_first_gate_wins_antilink_beats_hidetag() {
    // A message with both a link and a full hidetag is caught by antilink
    // because antilink runs before antihidetag.
    let mut c = caller();
    c.body = "https://spam.com".into();
    c.mentioned_jid = vec!["1@s.whatsapp.net".into(); 4];
    c.participant_count = 4;
    let s = GroupSettings {
        antilink: Some("on".into()),
        antihidetag: Some("on".into()),
        ..Default::default()
    };
    let e = env();
    let d = default_gate_chain().run(&input(&c, &s, &e));
    assert_eq!(
        d,
        Decision::DeleteAndReply(ANTILINK.replace("%user%", "628111"))
    );
    // Bukan pesan hidetag.
    assert!(!d.reply_text().unwrap().contains("AntiHidetag"));
}

#[test]
fn order_hidetag_wins_when_antilink_does_not_match() {
    // Hidetag saja: antilink lolos (toggle on tapi tidak ada link), jadi
    // gate berikutnya yang	match.
    let mut c = caller();
    c.body = "halo semua".into();
    c.mentioned_jid = vec!["1@s.whatsapp.net".into(); 4];
    c.participant_count = 4;
    let s = GroupSettings {
        antilink: Some("on".into()),
        antihidetag: Some("on".into()),
        ..Default::default()
    };
    let e = env();
    let d = default_gate_chain().run(&input(&c, &s, &e));
    assert_eq!(
        d,
        Decision::DeleteAndReply(ANTIHIDETAG.replace("%user%", "628111"))
    );
}

#[test]
fn order_mute_wins_over_slowmode() {
    // mute runs before slowmode; both match here.
    let c = caller();
    let s = GroupSettings {
        mute: true,
        slowmode: Some(Slowmode {
            enabled: true,
            delay_secs: Some(30),
            mode: Some("all".into()),
        }),
        ..Default::default()
    };
    let e = env();
    // slowmode butuh last_message_ms baru; default 0 = sudah lama → lolos.
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms;
    assert_eq!(
        default_gate_chain().run(&i),
        Decision::DeleteAndStop,
        "gate mute lebih dulu, slowmode tidak boleh ikut dievaluasi"
    );
}

#[test]
fn order_slowmode_wins_when_mute_off() {
    let c = caller();
    let s = GroupSettings {
        slowmode: Some(Slowmode {
            enabled: true,
            delay_secs: Some(30),
            mode: Some("all".into()),
        }),
        ..Default::default()
    };
    let e = env();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms;
    assert_eq!(default_gate_chain().run(&i), Decision::DeleteAndStop);
}

#[test]
fn order_antidocument_wins_over_mute() {
    // antidocument replies while mute stops silently; order decides which
    // effect the user sees.
    let mut c = caller();
    c.is_document = true;
    let s = GroupSettings {
        antidocument: true,
        mute: true,
        ..Default::default()
    };
    let e = env();
    let d = default_gate_chain().run(&input(&c, &s, &e));
    assert!(d.reply_text().unwrap().contains("AntiDocument"));
}

#[test]
fn order_mutegc_wins_over_slowmode() {
    let c = caller();
    let s = GroupSettings {
        mutegc: true,
        slowmode: Some(Slowmode {
            enabled: true,
            delay_secs: Some(30),
            mode: Some("all".into()),
        }),
        ..Default::default()
    };
    let e = env();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms;
    assert_eq!(
        default_gate_chain().run(&i),
        Decision::Stop,
        "mutegc does not delete; slowmode would delete"
    );
}

#[test]
fn order_muted_member_wins_over_mutegc() {
    let c = caller();
    let s = GroupSettings {
        muted_members: vec!["628111@s.whatsapp.net".into()],
        mutegc: true,
        ..Default::default()
    };
    let e = env();
    assert_eq!(
        default_gate_chain().run(&input(&c, &s, &e)),
        Decision::DeleteAndStop
    );
}

/// Skenario lapangan: grup ber-addressing LID, pesan link channel dari LID,
/// roster memakai LID untuk member dan PN untuk bot. Dicek langsung ke gate.
#[test]
fn lid_group_channel_link_is_deleted() {
    let mut c = caller();
    c.sender = "258394745221199@lid".into();
    c.participant = Some("258394745221199@lid".into());
    c.body = "https://whatsapp.com/channel/0029Vb8z7S0KrWQvCa8i0J0I".into();
    let s = GroupSettings {
        antilinkgc: Some("on".into()),
        antilinkall: Some("on".into()),
        ..Default::default()
    };
    let mut e = env();
    e.bot_lid = Some("9998887771@lid".into());
    e.participants = vec![
        Participant {
            id: "628999@s.whatsapp.net".into(),
            admin: true,
            ..Default::default()
        },
        Participant {
            id: "258394745221199@lid".into(),
            ..Default::default()
        },
    ];
    assert!(
        matches!(
            run_one(gate_antilink_gc, &c, &s, &e),
            GateOutcome::Decide(Decision::DeleteAndReply(_))
        ),
        "link channel WA di grup LID harus dihapus"
    );
}

#[test]
fn order_antilink_gc_wins_over_antilink_all() {
    // ": wa.me/12345xyz" matches both gates, and antilinkgc runs first.
    let mut c = caller();
    c.body = "wa.me/12345".into();
    let s = GroupSettings {
        antilinkgc: Some("on".into()),
        antilinkall: Some("on".into()),
        ..Default::default()
    };
    let e = env();
    let d = default_gate_chain().run(&input(&c, &s, &e));
    assert!(d.reply_text().unwrap().contains("Antilink WA"));
}

#[test]
fn custom_chain_order_is_honoured() {
    // Framework, bukan urutan default, yang menentukan.
    let mut c = caller();
    c.is_document = true;
    let s = GroupSettings {
        antidocument: true,
        mute: true,
        ..Default::default()
    };
    let e = env();
    let reversed = GroupGuard::new(vec![
        Gate::new("mute", gate_mute),
        Gate::new("antidocument", gate_antidocument),
    ]);
    assert_eq!(
        reversed.run(&input(&c, &s, &e)),
        Decision::DeleteAndStop,
        "mute diletakkan duluan → mute yang menang"
    );
}

// ==================================================================
// gate_antilink
// ==================================================================

#[test]
fn antilink_off_lets_message_through() {
    let mut c = caller();
    c.body = "https://spam.com".into();
    let s = GroupSettings {
        antilink: Some("off".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink, &c, &s, &env()),
        GateOutcome::Pass,
        "`!== \"on\"` — nilai lain termasuk None tidak menyalakan"
    );
}

#[test]
fn antilink_on_without_link_passes() {
    let mut c = caller();
    c.body = "halo dunia".into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_antilink, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn antilink_deletes_and_replies() {
    let mut c = caller();
    c.body = "spesIAL cek https://spam.com sekarang".into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTILINK.replace("%user%", "628111")
        ))
    );
}

#[test]
fn antilink_kick_mode_returns_kick_decision() {
    let mut c = caller();
    c.body = "https://spam.com".into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        antilink_mode: Some("kick".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink, &c, &s, &env()),
        GateOutcome::Decide(Decision::KickAndReply(
            ANTILINK_KICK.replace("%user%", "628111")
        ))
    );
}

#[test]
fn antilink_non_kick_mode_value_is_remove() {
    let mut c = caller();
    c.body = "https://spam.com".into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        antilink_mode: Some("nonsense".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTILINK.replace("%user%", "628111")
        ))
    );
}

#[test]
fn antilink_admin_is_exempt() {
    let mut c = caller();
    c.body = "https://spam.com".into();
    c.sender = "628222@s.whatsapp.net".into(); // admin di participants
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_antilink, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn antilink_exemption_uses_participant_not_sender() {
    // Sender is not an admin, but the participant JID is.
    let mut c = caller();
    c.body = "https://spam.com".into();
    c.participant = Some("628222@s.whatsapp.net".into());
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_antilink, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn antilink_owner_without_admin_record_is_exempt() {
    // The global bot owner is exempt even without an admin participant
    // record.
    let mut c = caller();
    c.body = "https://spam.com".into();
    c.is_owner = true;
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_antilink, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn antilink_owners_own_message_never_deleted_via_lid() {
    // Grup LID: from_me + participant LID yang tidak cocok dengan
    // bot_number (PN) tetap harus Pass — dulu pesan bot sendiri kehapus.
    let mut c = caller();
    c.body = "https://chat.whatsapp.com/AbCd1234".into();
    c.from_me = true;
    c.sender = "258394745221199@lid".into();
    c.participant = Some("258394745221199@lid".into());
    let s = GroupSettings {
        antilink: Some("on".into()),
        antilinkgc: Some("on".into()),
        antilinkall: Some("on".into()),
        ..Default::default()
    };
    let mut e = env();
    e.bot_lid = Some("258394745221199@lid".into());
    for gate in [gate_antilink, gate_antilink_gc, gate_antilink_all] {
        assert_eq!(run_one(gate, &c, &s, &e), GateOutcome::Pass);
    }
}

#[test]
fn antilink_partner_is_not_exempt() {
    let mut c = caller();
    c.body = "https://spam.com".into();
    c.is_partner = true;
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    assert!(matches!(
        run_one(gate_antilink, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
}

#[test]
fn antilink_replies_notadmin_when_bot_is_not_admin() {
    // Asimetri penting: gate ini REPLY, Gc/All senyap.
    let mut c = caller();
    c.body = "https://spam.com".into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));
    assert_eq!(
        run_one(gate_antilink, &c, &s, &e),
        GateOutcome::Decide(Decision::Reply(NOT_ADMIN.into()))
    );
}

#[test]
fn antilink_skips_bots_own_message_even_in_self_mode() {
    // antilink does not use self_mode; it must still skip the bot's own
    // message to avoid revoking its own output.
    let mut c = caller();
    c.body = "https://spam.com".into();
    c.sender = BOT.into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    let mut e = env();
    e.self_mode = true;
    assert_eq!(run_one(gate_antilink, &c, &s, &e), GateOutcome::Pass);
}

#[test]
fn antilink_matches_bot_via_device_suffix() {
    let mut c = caller();
    c.body = "https://spam.com".into();
    c.sender = "628999@s.whatsapp.net".into();
    c.participant = Some("628999:12@s.whatsapp.net".into());
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_antilink, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn antilink_bot_lid_also_counts_for_bot_admin_check() {
    // Grup addressing LID: bot tercatat admin cuma lewat field `lid`.
    let mut c = caller();
    c.body = "https://spam.com".into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));
    e.participants.push(Participant {
        lid: "111222333@s.lid".into(),
        admin: true,
        ..Default::default()
    });
    e.bot_lid = Some("111222333@s.lid".into());
    assert!(matches!(
        run_one(gate_antilink, &c, &s, &e),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
}

// ==================================================================
// gate_antilink_gc
// ==================================================================

#[test]
fn antilink_gc_triggers_on_whatsapp_link() {
    let mut c = caller();
    c.body = "cek https://chat.whatsapp.com/AbCd1234".into();
    let s = GroupSettings {
        antilinkgc: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink_gc, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTILINK_GC.replace("%user%", "628111")
        ))
    );
}

#[test]
fn antilink_gc_ignores_non_whatsapp_link() {
    let mut c = caller();
    c.body = "cek https://contoh.com".into();
    let s = GroupSettings {
        antilinkgc: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_antilink_gc, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn antilink_gc_ignores_bare_prefix_without_payload() {
    let mut c = caller();
    c.body = "chat.whatsapp.com/".into();
    let s = GroupSettings {
        antilinkgc: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_antilink_gc, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn antilink_gc_matches_api_send_without_payload() {
    let mut c = caller();
    c.body = "api.whatsapp.com/send".into();
    let s = GroupSettings {
        antilinkgc: Some("on".into()),
        ..Default::default()
    };
    assert!(matches!(
        run_one(gate_antilink_gc, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
}

#[test]
fn antilink_gc_kick_mode() {
    let mut c = caller();
    c.body = "wa.me/62811".into();
    let s = GroupSettings {
        antilinkgc: Some("on".into()),
        antilinkgc_mode: Some("kick".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink_gc, &c, &s, &env()),
        GateOutcome::Decide(Decision::KickAndReplyFallback {
            kick: ANTILINK_GC_KICK.replace("%user%", "628111"),
            fallback: ANTILINK_GC.replace("%user%", "628111"),
        })
    );
}

#[test]
fn antilink_gc_admin_exempt() {
    let mut c = caller();
    c.body = "wa.me/12345".into();
    c.sender = "628222@s.whatsapp.net".into();
    let s = GroupSettings {
        antilinkgc: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_antilink_gc, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn antilink_gc_silent_when_bot_not_admin() {
    // A non-admin bot passes silently. If
    // diubah jadi reply, user tetap lihat pesan bot.
    let mut c = caller();
    c.body = "wa.me/12345".into();
    let s = GroupSettings {
        antilinkgc: Some("on".into()),
        ..Default::default()
    };
    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));
    assert_eq!(
        run_one(gate_antilink_gc, &c, &s, &e),
        GateOutcome::Pass,
        "harus senyap, bukan reply notAdmin"
    );
}

#[test]
fn antilink_gc_never_acts_on_bots_own_message() {
    // Whether the bot is admin or not, its own message passes: admin
    // sends skip via admin exemption, non-admin sends skip because the bot
    // cannot act.
    let s = GroupSettings {
        antilinkgc: Some("on".into()),
        ..Default::default()
    };
    let mut c = caller();
    c.body = "wa.me/12345".into();
    c.sender = BOT.into();

    for self_mode in [false, true] {
        let mut e = env();
        e.self_mode = self_mode;
        assert_eq!(
            run_one(gate_antilink_gc, &c, &s, &e),
            GateOutcome::Pass,
            "self_mode={self_mode}: pesan bot sendiri tidak pernah kena"
        );
    }
}

#[test]
fn antilink_gc_self_sender_skip_is_load_bearing_in_antilink() {
    // Unlike the antilinkgc/antilinkall gates, antilink has no self_mode
    // check. Removing the self-sender skip would let a non-admin bot's own
    // message reach the not-admin reply branch.
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    let mut c = caller();
    c.body = "https://spam.com".into();
    c.sender = BOT.into();
    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));

    assert_eq!(
        run_one(gate_antilink, &c, &s, &e),
        GateOutcome::Pass,
        "tanpa cek self-sender, hasilnya akan Reply(notAdmin)"
    );
    // Bandingkan: gate GC SENYAP di kondisi yang sama.
    let s_gc = GroupSettings {
        antilinkgc: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_antilink_gc, &c, &s_gc, &e), GateOutcome::Pass);
}

// ==================================================================
// gate_antilink_all
// ==================================================================

#[test]
fn antilink_all_triggers_on_any_tld_link() {
    let mut c = caller();
    c.body = "cek www.contoh.co.id/page".into();
    let s = GroupSettings {
        antilinkall: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink_all, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTILINK_ALL.replace("%user%", "628111")
        ))
    );
}

#[test]
fn antilink_all_ignores_unknown_tld() {
    let mut c = caller();
    c.body = "cek file.inventi".into();
    let s = GroupSettings {
        antilinkall: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink_all, &c, &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn antilink_all_kick_mode() {
    let mut c = caller();
    c.body = "x.dev".into();
    let s = GroupSettings {
        antilinkall: Some("on".into()),
        antilinkall_mode: Some("kick".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink_all, &c, &s, &env()),
        GateOutcome::Decide(Decision::KickAndReplyFallback {
            kick: ANTILINK_ALL_KICK.replace("%user%", "628111"),
            fallback: ANTILINK_ALL.replace("%user%", "628111"),
        })
    );
}

#[test]
fn antilink_all_admin_exempt() {
    let mut c = caller();
    c.body = "x.dev".into();
    c.sender = "628222@s.whatsapp.net".into();
    let s = GroupSettings {
        antilinkall: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink_all, &c, &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn antilink_all_silent_when_bot_not_admin() {
    let mut c = caller();
    c.body = "x.dev".into();
    let s = GroupSettings {
        antilinkall: Some("on".into()),
        ..Default::default()
    };
    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));
    assert_eq!(run_one(gate_antilink_all, &c, &s, &e), GateOutcome::Pass);
}

// ==================================================================
// gate_hidetag
// ==================================================================

#[test]
fn hidetag_full_mention_is_removed() {
    let mut c = caller();
    c.mentioned_jid = vec!["a@s.whatsapp.net".into(); 4];
    c.participant_count = 4;
    let s = GroupSettings {
        antihidetag: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_hidetag, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTIHIDETAG.replace("%user%", "628111")
        ))
    );
}

#[test]
fn hidetag_partial_mention_passes() {
    let mut c = caller();
    c.mentioned_jid = vec!["a@s.whatsapp.net".into(); 3];
    c.participant_count = 4;
    let s = GroupSettings {
        antihidetag: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_hidetag, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn hidetag_no_mention_passes() {
    let c = caller();
    let s = GroupSettings {
        antihidetag: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_hidetag, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn hidetag_off_passes() {
    let mut c = caller();
    c.mentioned_jid = vec!["a@s.whatsapp.net".into(); 4];
    c.participant_count = 4;
    let s = GroupSettings {
        antihidetag: Some("off".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_hidetag, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn hidetag_admin_owner_fromme_all_exempt() {
    let s = GroupSettings {
        antihidetag: Some("on".into()),
        ..Default::default()
    };
    for flag in ["is_admin", "is_owner", "from_me"] {
        let mut c = caller();
        c.mentioned_jid = vec!["a@s.whatsapp.net".into(); 4];
        c.participant_count = 4;
        match flag {
            "is_admin" => c.is_admin = true,
            "is_owner" => c.is_owner = true,
            _ => c.from_me = true,
        }
        assert_eq!(
            run_one(gate_hidetag, &c, &s, &env()),
            GateOutcome::Pass,
            "{flag} harus exempt"
        );
    }
}

#[test]
fn hidetag_partner_is_not_exempt() {
    let mut c = caller();
    c.mentioned_jid = vec!["a@s.whatsapp.net".into(); 4];
    c.participant_count = 4;
    c.is_partner = true;
    let s = GroupSettings {
        antihidetag: Some("on".into()),
        ..Default::default()
    };
    assert!(matches!(
        run_one(gate_hidetag, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
}

#[test]
fn hidetag_silent_when_bot_not_admin() {
    let mut c = caller();
    c.mentioned_jid = vec!["a@s.whatsapp.net".into(); 4];
    c.participant_count = 4;
    c.is_bot_admin = false;
    let s = GroupSettings {
        antihidetag: Some("on".into()),
        ..Default::default()
    };
    let e = GateEnv {
        bot_number: BOT.into(),
        metadata_available: true,
        participants: vec![member_participant("628111")],
        ..Default::default()
    };
    assert_eq!(run_one(gate_hidetag, &c, &s, &e), GateOutcome::Pass);
}

#[test]
fn hidetag_more_mentions_than_participants_still_triggers() {
    // `<` bukan `<=` — mention melebihi jumlah participant tetap kena.
    let mut c = caller();
    c.mentioned_jid = vec!["a@s.whatsapp.net".into(); 10];
    c.participant_count = 2;
    let s = GroupSettings {
        antihidetag: Some("on".into()),
        ..Default::default()
    };
    assert!(matches!(
        run_one(gate_hidetag, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
}

// ==================================================================
// gate_antidocument
// ==================================================================

#[test]
fn antidocument_deletes_document_message() {
    let mut c = caller();
    c.is_document = true;
    let s = GroupSettings {
        antidocument: true,
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antidocument, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTIDOCUMENT.replace("%user%", "628111")
        ))
    );
}

#[test]
fn antidocument_detects_document_message_type() {
    for t in ["documentMessage", "documentWithCaptionMessage"] {
        let mut c = caller();
        c.message_type = t.into();
        let s = GroupSettings {
            antidocument: true,
            ..Default::default()
        };
        assert!(
            matches!(
                run_one(gate_antidocument, &c, &s, &env()),
                GateOutcome::Decide(Decision::DeleteAndReply(_))
            ),
            "{t} harus terdeteksi"
        );
    }
}

#[test]
fn antidocument_ignores_other_types() {
    let mut c = caller();
    c.message_type = "imageMessage".into();
    let s = GroupSettings {
        antidocument: true,
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antidocument, &c, &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn antidocument_off_passes() {
    let mut c = caller();
    c.is_document = true;
    let s = GroupSettings {
        antidocument: false,
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antidocument, &c, &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn antidocument_admin_owner_fromme_exempt() {
    // Admin, owner, and from-me exemptions apply before the toggle check.
    let s = GroupSettings {
        antidocument: true,
        ..Default::default()
    };
    for flag in ["is_admin", "is_owner", "from_me"] {
        let mut c = caller();
        c.is_document = true;
        match flag {
            "is_admin" => c.is_admin = true,
            "is_owner" => c.is_owner = true,
            _ => c.from_me = true,
        }
        assert_eq!(
            run_one(gate_antidocument, &c, &s, &env()),
            GateOutcome::Pass,
            "{flag} harus exempt"
        );
    }
}

#[test]
fn antidocument_partner_is_not_exempt() {
    let mut c = caller();
    c.is_document = true;
    c.is_partner = true;
    let s = GroupSettings {
        antidocument: true,
        ..Default::default()
    };
    assert!(matches!(
        run_one(gate_antidocument, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
}

// ==================================================================
// gate_mute
// ==================================================================

#[test]
fn mute_stops_and_deletes_when_bot_admin() {
    let s = GroupSettings {
        mute: true,
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_mute, &caller(), &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndStop)
    );
}

#[test]
fn mute_stops_silently_when_bot_not_admin() {
    let s = GroupSettings {
        mute: true,
        ..Default::default()
    };
    let mut c = caller();
    c.is_bot_admin = false;
    let e = GateEnv {
        bot_number: BOT.into(),
        participants: vec![member_participant("628111")],
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_mute, &c, &s, &e),
        GateOutcome::Decide(Decision::Stop),
        "without delete rights the gate stops without deleting"
    );
}

#[test]
fn mute_off_passes() {
    let s = GroupSettings {
        mute: false,
        ..Default::default()
    };
    assert_eq!(run_one(gate_mute, &caller(), &s, &env()), GateOutcome::Pass);
}

#[test]
fn mute_admin_and_owner_exempt() {
    let s = GroupSettings {
        mute: true,
        ..Default::default()
    };
    for flag in ["is_admin", "is_owner"] {
        let mut c = caller();
        if flag == "is_admin" {
            c.is_admin = true;
        } else {
            c.is_owner = true;
        }
        assert_eq!(
            run_one(gate_mute, &c, &s, &env()),
            GateOutcome::Pass,
            "{flag} harus exempt"
        );
    }
}

#[test]
fn mute_partner_is_not_exempt() {
    let mut c = caller();
    c.is_partner = true;
    let s = GroupSettings {
        mute: true,
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_mute, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndStop)
    );
}

// ==================================================================
// gate_muted_member
// ==================================================================

#[test]
fn muted_member_blocked_and_deleted() {
    let s = GroupSettings {
        muted_members: vec!["628111@s.whatsapp.net".into()],
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_muted_member, &caller(), &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndStop)
    );
}

#[test]
fn muted_member_matches_by_suffix() {
    let s = GroupSettings {
        muted_members: vec!["628111@s.whatsapp.net".into()],
        ..Default::default()
    };
    let mut c = caller();
    c.sender = "120628111@s.whatsapp.net".into();
    assert!(matches!(
        run_one(gate_muted_member, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndStop)
    ));
}

#[test]
fn muted_member_other_user_passes() {
    let s = GroupSettings {
        muted_members: vec!["628999@s.whatsapp.net".into()],
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_muted_member, &caller(), &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn muted_member_empty_list_passes() {
    let s = GroupSettings::default();
    assert_eq!(
        run_one(gate_muted_member, &caller(), &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn muted_member_empty_identifiers_never_match() {
    let s = GroupSettings {
        muted_members: vec!["@s.whatsapp.net".into()],
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_muted_member, &caller(), &s, &env()),
        GateOutcome::Pass
    );
    let s = GroupSettings {
        muted_members: vec!["628111@s.whatsapp.net".into()],
        ..Default::default()
    };
    let mut c = caller();
    c.sender = "@s.whatsapp.net".into();
    assert_eq!(
        run_one(gate_muted_member, &c, &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn muted_member_admin_owner_exempt() {
    let s = GroupSettings {
        muted_members: vec!["628111@s.whatsapp.net".into()],
        ..Default::default()
    };
    let mut c = caller();
    c.is_owner = true;
    assert_eq!(
        run_one(gate_muted_member, &c, &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn muted_member_partner_is_not_exempt() {
    let s = GroupSettings {
        muted_members: vec!["628111@s.whatsapp.net".into()],
        ..Default::default()
    };
    let mut c = caller();
    c.is_partner = true;
    assert_eq!(
        run_one(gate_muted_member, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndStop)
    );
}

#[test]
fn muted_member_silent_when_bot_not_admin() {
    let s = GroupSettings {
        muted_members: vec!["628111@s.whatsapp.net".into()],
        ..Default::default()
    };
    let mut c = caller();
    c.is_bot_admin = false;
    let e = GateEnv {
        bot_number: BOT.into(),
        participants: vec![member_participant("628111")],
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_muted_member, &c, &s, &e),
        GateOutcome::Decide(Decision::Stop)
    );
}

// ==================================================================
// gate_mutegc
// ==================================================================

#[test]
fn mutegc_stops_without_deleting() {
    let s = GroupSettings {
        mutegc: true,
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_mutegc, &caller(), &s, &env()),
        GateOutcome::Decide(Decision::Stop),
        "mutegc tidak pernah menghapus pesan"
    );
}

#[test]
fn mutegc_off_passes() {
    let s = GroupSettings {
        mutegc: false,
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_mutegc, &caller(), &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn mutegc_exempts_admin_owner_and_partner() {
    // The only gate exempting admins, owners, and partners together.
    let s = GroupSettings {
        mutegc: true,
        ..Default::default()
    };
    for flag in ["is_admin", "is_owner", "is_partner"] {
        let mut c = caller();
        match flag {
            "is_admin" => c.is_admin = true,
            "is_owner" => c.is_owner = true,
            _ => c.is_partner = true,
        }
        assert_eq!(
            run_one(gate_mutegc, &c, &s, &env()),
            GateOutcome::Pass,
            "{flag} harus exempt"
        );
    }
}

#[test]
fn mutegc_ignores_bot_admin_and_from_me() {
    // Unlike antidocument/hidetag, `from_me` is not exempt here.
    let s = GroupSettings {
        mutegc: true,
        ..Default::default()
    };
    let mut c = caller();
    c.is_bot_admin = true;
    c.from_me = true;
    assert_eq!(
        run_one(gate_mutegc, &c, &s, &env()),
        GateOutcome::Decide(Decision::Stop)
    );
}

// ==================================================================
// gate_slowmode
// ==================================================================

fn slowmode_settings(mode: &str) -> GroupSettings {
    GroupSettings {
        slowmode: Some(Slowmode {
            enabled: true,
            delay_secs: Some(30),
            mode: Some(mode.into()),
        }),
        ..Default::default()
    }
}

#[test]
fn slowmode_deletes_when_too_fast() {
    let s = slowmode_settings("all");
    let e = env();
    let c = caller();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms - 1_000; // 1s < 30s
    assert_eq!(
        gate_slowmode(&i),
        GateOutcome::Decide(Decision::DeleteAndStop)
    );
}

#[test]
fn slowmode_onlycommand_stops_silently_without_deleting() {
    // onlycommand stops without deleting the message.
    let s = slowmode_settings("onlycommand");
    let e = env();
    let mut c = caller();
    c.is_command = true;
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms;
    assert_eq!(gate_slowmode(&i), GateOutcome::Decide(Decision::Stop));
}

#[test]
fn slowmode_onlycommand_passes_non_command_messages() {
    // onlycommand ignores non-command messages.
    let s = slowmode_settings("onlycommand");
    let e = env();
    let c = caller(); // is_command = false
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms;
    assert_eq!(gate_slowmode(&i), GateOutcome::Pass);
}

#[test]
fn slowmode_default_mode_is_all() {
    let s = GroupSettings {
        slowmode: Some(Slowmode {
            enabled: true,
            delay_secs: Some(30),
            mode: None,
        }),
        ..Default::default()
    };
    let e = env();
    let c = caller();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms;
    assert_eq!(
        gate_slowmode(&i),
        GateOutcome::Decide(Decision::DeleteAndStop)
    );
}

#[test]
fn slowmode_default_delay_is_30_seconds() {
    let s = GroupSettings {
        slowmode: Some(Slowmode {
            enabled: true,
            delay_secs: None,
            mode: Some("all".into()),
        }),
        ..Default::default()
    };
    let e = env();
    // 29s → masih diblokir.
    let c = caller();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms - 29_000;
    assert_eq!(
        gate_slowmode(&i),
        GateOutcome::Decide(Decision::DeleteAndStop)
    );
    // 31s → lolos.
    i.last_message_ms = e.now_ms - 31_000;
    assert_eq!(gate_slowmode(&i), GateOutcome::Pass);
}

#[test]
fn slowmode_boundary_is_strictly_less_than() {
    let s = slowmode_settings("all");
    let e = env();
    let c = caller();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms - 30_000; // tepat 30s
    assert_eq!(gate_slowmode(&i), GateOutcome::Pass, "tepat = lolos");
    i.last_message_ms = e.now_ms - 29_999;
    assert_eq!(
        gate_slowmode(&i),
        GateOutcome::Decide(Decision::DeleteAndStop)
    );
}

#[test]
fn slowmode_disabled_passes() {
    let s = GroupSettings {
        slowmode: Some(Slowmode {
            enabled: false,
            delay_secs: Some(0),
            mode: Some("all".into()),
        }),
        ..Default::default()
    };
    let e = env();
    let c = caller();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms;
    assert_eq!(gate_slowmode(&i), GateOutcome::Pass);
}

#[test]
fn slowmode_missing_config_passes() {
    let s = GroupSettings::default();
    let e = env();
    let c = caller();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms;
    assert_eq!(gate_slowmode(&i), GateOutcome::Pass);
}

#[test]
fn slowmode_admin_and_owner_exempt() {
    let s = slowmode_settings("all");
    let e = env();
    for flag in ["is_admin", "is_owner"] {
        let mut c = caller();
        if flag == "is_admin" {
            c.is_admin = true;
        } else {
            c.is_owner = true;
        }
        let mut i = input(&c, &s, &e);
        i.last_message_ms = e.now_ms;
        assert_eq!(gate_slowmode(&i), GateOutcome::Pass, "{flag} harus exempt");
    }
}

#[test]
fn slowmode_partner_and_fromme_are_not_exempt() {
    let s = slowmode_settings("all");
    let e = env();
    for flag in ["is_partner", "from_me"] {
        let mut c = caller();
        if flag == "is_partner" {
            c.is_partner = true;
        } else {
            c.from_me = true;
        }
        let mut i = input(&c, &s, &e);
        i.last_message_ms = e.now_ms;
        assert_eq!(
            gate_slowmode(&i),
            GateOutcome::Decide(Decision::DeleteAndStop),
            "{flag} TIDAK exempt di slowmode"
        );
    }
}

// ---- efek samping lastMessageTime.set() ----------------------------

#[test]
fn slowmode_records_timestamp_when_time_has_passed() {
    let s = slowmode_settings("all");
    let e = env();
    let c = caller();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms - 60_000;
    let (_, record) = default_gate_chain().run_with_record(&i);
    assert!(record, "waktu cukup → caller harus set lastMessageTime");
}

#[test]
fn slowmode_does_not_record_when_blocked() {
    let s = slowmode_settings("all");
    let e = env();
    let c = caller();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms;
    let (d, record) = default_gate_chain().run_with_record(&i);
    assert_eq!(d, Decision::DeleteAndStop);
    assert!(!record, "diblokir → tidak ada pencatatan waktu");
}

#[test]
fn slowmode_does_not_record_for_exempt_users() {
    let s = slowmode_settings("all");
    let e = env();
    let mut c = caller();
    c.is_owner = true;
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms - 60_000;
    let (_, record) = default_gate_chain().run_with_record(&i);
    assert!(!record, "exempt tidak masuk slowmode");
}

#[test]
fn slowmode_does_not_record_onlycommand_non_command() {
    let s = slowmode_settings("onlycommand");
    let e = env();
    let c = caller();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms - 60_000;
    let (_, record) = default_gate_chain().run_with_record(&i);
    assert!(!record, "early-return sebelum cek waktu");
}

#[test]
fn no_record_when_a_prior_gate_blocked() {
    let mut c = caller();
    c.body = "https://spam.com".into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..slowmode_settings("all")
    };
    let e = env();
    let mut i = input(&c, &s, &e);
    i.last_message_ms = e.now_ms - 60_000;
    let (d, record) = default_gate_chain().run_with_record(&i);
    assert!(matches!(d, Decision::DeleteAndReply(_)));
    assert!(!record, "chain berhenti di antilink → slowmode tidak jalan");
}

// ==================================================================
// link detection
// ==================================================================

#[test]
fn contains_link_positives() {
    for t in [
        "example.com",
        "https://example.com",
        "http://www.example.co.id/path?a=1",
        "coba vk.com/x",
        "halo 3.14 itu angka",
        "user@host.tld",
    ] {
        assert!(contains_link(t), "harusnya link: {t}");
    }
}

#[test]
fn contains_link_negatives() {
    for t in [
        "",
        "halo dunia",
        "tapi.",
        "gimana kabar?",
        "selamat pagi",
        "3.",
    ] {
        assert!(!contains_link(t), "harusnya bukan link: {t}");
    }
}

#[test]
fn contains_wa_specific_link_matches_each_pattern() {
    for t in [
        "chat.whatsapp.com/AbCd",
        "wa.me/628123",
        "wa.me/+628123",
        "whatsapp.com/channel/ABC",
        "whatsapp.com/c/ABC",
        "api.whatsapp.com/send",
    ] {
        assert!(contains_wa_specific_link(t), "harusnya cocok: {t}");
    }
}

#[test]
fn contains_wa_specific_link_is_case_insensitive() {
    assert!(contains_wa_specific_link("CHAT.WHATSAPP.COM/ABCD"));
    assert!(contains_wa_specific_link("WA.ME/628"));
}

#[test]
fn contains_wa_specific_link_negatives() {
    for t in [
        "",
        "https://facebook.com",
        "chat.whatsapp.com",
        "chat.whatsapp.com/",
        "wa.me/",
        "whatsapp.com/channel/",
    ] {
        assert!(!contains_wa_specific_link(t), "harusnya tidak cocok: {t}");
    }
}

#[test]
fn contains_any_link_uses_tld_allowlist() {
    for t in ["x.com", "a.b.co.id", "situs.xyz", "toko.shop", "main.ink"] {
        assert!(contains_any_link(t), "harusnya link: {t}");
    }
    for t in ["halo", "file.inventi", "3.5", "a.b_unknown"] {
        assert!(!contains_any_link(t), "harusnya bukan link: {t}");
    }
}

#[test]
fn contains_any_link_excluded_chars_only_stop_at_the_boundary() {
    // An excluded character before `.` stops that candidate, but scanning
    // can still start after it, so "<x.com" matches at `x.com`.
    assert!(contains_any_link("<x.com"));
    assert!(contains_any_link("\"x.com"));
    assert!(contains_any_link("normal.com"));
    // Yang benar-benar tidak match: char terlarang tepat sebelum `.`.
    assert!(!contains_any_link("a<.com"));
}

#[test]
fn link_scanners_use_regex_whitespace_semantics() {
    // The regex whitespace set excludes NEL (U+0085) and includes BOM
    // (U+FEFF), unlike Rust's `char::is_whitespace()`.
    assert!(contains_any_link("x\u{0085}.com"));
    assert!(!contains_any_link("x\u{feff}.com"));
    assert!(is_at_in_url("http://user@\u{0085}host"));
    assert!(!is_at_in_url("http://user@\u{feff}host"));
}

/// `(text, contains_link, contains_wa_specific_link, contains_any_link)`.
///
/// This table pins the hand-written scanners to the expected link
/// detection behavior.
const LINK_TABLE: &[(&str, bool, bool, bool)] = &[
    ("example.com", true, false, true),
    ("https://example.com", true, false, true),
    ("http://www.example.co.id/path?a=1", true, false, true),
    ("coba vk.com/x", true, false, true),
    ("halo 3.14 itu angka", true, false, false),
    ("user@host.tld", true, false, false),
    ("", false, false, false),
    ("halo dunia", false, false, false),
    ("tapi.", false, false, false),
    ("gimana kabar?", false, false, false),
    ("selamat pagi", false, false, false),
    ("3.", false, false, false),
    ("cek https://spam.com", true, false, true),
    ("wa.me/12345", true, true, true),
    ("wa.me/62811", true, true, true),
    ("cek https://contoh.com", true, false, true),
    ("chat.whatsapp.com/", true, false, true),
    ("api.whatsapp.com/send", true, true, true),
    ("api.whatsapp.com/sendXYZ", true, true, true),
    ("cek https://chat.whatsapp.com/AbCd1234", true, true, true),
    ("www.contoh.co.id/page", true, false, true),
    ("file.inventi", false, false, false),
    ("x.dev", true, false, true),
    ("situs.xyz", true, false, true),
    ("toko.shop", true, false, true),
    ("main.ink", true, false, true),
    ("a.b.co.id", true, false, true),
    ("3.5", true, false, false),
    ("a.b_unknown", false, false, false),
    ("<x.com", true, false, true),
    ("\"x.com", true, false, true),
    ("normal.com", true, false, true),
    ("hi chat.whatsapp.com/", true, false, true),
    ("wa.me/", true, false, true),
    ("whatsapp.com/channel/", true, false, true),
    ("CHAT.WHATSAPP.COM/ABCD", true, true, true),
    ("WA.ME/628", true, true, true),
    ("halo semua", false, false, false),
    ("cek https://facebook.com", true, false, true),
    ("chat.whatsapp.com", true, false, true),
    ("halo cek https://x.com sama wa.me/12345", true, true, true),
    ("1.5", true, false, false),
    ("a.b", true, false, false),
    ("halo.dunia", true, false, false),
    ("www.a.co", true, false, true),
    ("x.co.uk", true, false, true),
    ("   ", false, false, false),
    (".com", false, false, false),
    (".co", false, false, false),
    ("a.", false, false, false),
    ("a..b", true, false, false),
    ("cek ini: http://bit.ly/abc", true, false, true),
    ("t.co/abcdef", true, false, true),
    ("visit foo.bar/path#frag", true, false, false),
];

#[test]
fn link_detection_recognizes_expected_links() {
    for (text, want_link, want_wa, want_any) in LINK_TABLE {
        assert_eq!(contains_link(text), *want_link, "contains_link({text:?})");
        assert_eq!(
            contains_wa_specific_link(text),
            *want_wa,
            "contains_wa_specific_link({text:?})"
        );
        assert_eq!(
            contains_any_link(text),
            *want_any,
            "contains_any_link({text:?})"
        );
    }
}

// ==================================================================
// helper
// ==================================================================

#[test]
fn is_same_participant_normalizes_device_suffix() {
    assert!(is_same_participant(
        "628999:12@s.whatsapp.net",
        "628999@s.whatsapp.net"
    ));
    assert!(is_same_participant(
        "628999@s.whatsapp.net",
        "628999@s.whatsapp.net"
    ));
}

#[test]
fn is_same_participant_fuzzy_by_digits() {
    assert!(is_same_participant(
        "120628999@s.whatsapp.net",
        "628999@s.whatsapp.net"
    ));
}

#[test]
fn is_same_participant_rejects_empty_and_unrelated() {
    assert!(!is_same_participant("", "628999@s.whatsapp.net"));
    assert!(!is_same_participant("628999@s.whatsapp.net", ""));
    assert!(!is_same_participant("group", ""));
    assert!(!is_same_participant(
        "111@s.whatsapp.net",
        "222@s.whatsapp.net"
    ));
}

#[test]
fn num_hit_requires_8_digit_fuzzy_match() {
    // Tanpa guard panjang, "1" akan cocok dengan semua participant.
    let nums = vec!["628111111".to_string()];
    assert!(!num_hit(&nums, "1"));
    assert!(num_hit(&nums, "628111111"));
}

#[test]
fn admin_check_ignores_non_admin_participants() {
    let parts = vec![
        Participant {
            id: "628111@s.whatsapp.net".into(),
            admin: false,
            ..Default::default()
        },
        admin_participant("628222"),
    ];
    assert!(!is_admin_check(&parts, None, "628111@s.whatsapp.net"));
    assert!(is_admin_check(&parts, None, "628222@s.whatsapp.net"));
}

#[test]
fn admin_check_with_no_candidates_is_false() {
    let parts = vec![admin_participant("628222")];
    assert!(!is_admin_check(&parts, None, ""));
}

#[test]
fn bot_admin_check_false_without_bot_jid() {
    let e = GateEnv {
        participants: vec![admin_participant("628999")],
        ..Default::default()
    };
    assert!(!is_bot_admin_check(&e));
}

#[test]
fn sender_tag_strips_domain() {
    assert_eq!(sender_tag("628111@s.whatsapp.net"), "628111");
    assert_eq!(sender_tag("plain"), "plain");
    assert_eq!(sender_tag(""), "");
}

#[test]
fn decision_reply_text_returns_text_only_for_replying_variants() {
    assert_eq!(Decision::Reply("a".into()).reply_text(), Some("a"));
    assert_eq!(Decision::DeleteAndReply("b".into()).reply_text(), Some("b"));
    assert_eq!(Decision::KickAndReply("c".into()).reply_text(), Some("c"));
    assert_eq!(Decision::Allow.reply_text(), None);
    assert_eq!(Decision::Stop.reply_text(), None);
    assert_eq!(Decision::DeleteAndStop.reply_text(), None);
}

// ==================================================================
// normalize_protection_text / build_protection_text_variants
// ==================================================================

#[test]
fn normalize_protection_text_transforms_obfuscated_text() {
    // Leetspeak mapping runs before removing non-alphanumeric characters:
    // "!!!" becomes "iii".
    assert_eq!(normalize_protection_text("SLOT  GACOR!!!"), "slot gacoriii");
    assert_eq!(normalize_protection_text("j u d i"), "judi");
    assert_eq!(normalize_protection_text("jud0l"), "judol");
    assert_eq!(normalize_protection_text("s-l-o-t"), "slot");
    assert_eq!(normalize_protection_text("a b c d e f"), "abcdef");
    // A greedy run includes every single-letter token.
    assert_eq!(normalize_protection_text("x y z a b c"), "xyzabc");
    // "zz" is not a single-character token, so the run ends before it.
    assert_eq!(normalize_protection_text("x y zz"), "x y zz");
}

#[test]
fn build_protection_text_variants_dedup_and_order() {
    assert_eq!(
        build_protection_text_variants("Slot Gacor"),
        vec!["slot gacor".to_string(), "slotgacor".to_string()]
    );
    // `!` maps to `i` during normalization, so raw "!!!" and normalized
    // "iii" are both kept as variants.
    assert_eq!(
        build_protection_text_variants("!!!"),
        vec!["!!!".to_string(), "iii".to_string()]
    );
}

// ==================================================================
// detect_judol / detect_phishing scoring
// ==================================================================

#[test]
fn detect_judol_scores_content() {
    // "slot gacor": pattern scores 3+3+4 and compact keyword scores 3+3+4,
    // totaling 20; both sources contribute before label dedup.
    let r = detect_judol("slot gacor");
    assert!(r.matched);
    assert_eq!(r.score, 20);
    assert_eq!(r.matches, vec!["slot", "gacor", "slot gacor"]);

    // compact "slotgacor": slot(3)+gacor(3)+slotgacor(4) = 10.
    let r = detect_judol("slotgacor");
    assert!(r.matched);
    assert_eq!(r.score, 10);

    // "jud0l" → normalized "judol": pola judi(3) + compact judol(3).
    let r = detect_judol("jud0l");
    assert!(r.matched);
    assert_eq!(r.score, 6);
    assert_eq!(r.matches, vec!["judi", "judol"]);

    // "j u d i" → kompaksi "judi" → 6.
    assert!(detect_judol("j u d i").matched);

    // Ambang: 2 tanpa link gagal…
    let r = detect_judol("depo wd");
    assert!(!r.matched);
    assert_eq!(r.score, 2);
    // …dan 2 DENGAN link lolos (hasLink && >= 2).
    let r = detect_judol("depo wd http://x.com");
    assert!(r.matched);
    assert!(r.has_link);

    // Word boundary: "deposito" bukan "deposit"/"depo".
    let r = detect_judol("saya deposito di bank");
    assert!(!r.matched);
    assert_eq!(r.score, 0);

    // compact menangkap "casinoku" yang lolos dari \bcasino\b.
    let r = detect_judol("casinoku");
    assert!(r.matched);
    assert_eq!(r.score, 3);

    // Kompaksi huruf tunggal: "r t p" → "rtp".
    let r = detect_judol("r t p");
    assert!(r.matched);
    assert_eq!(r.score, 4);

    // \bwd\b gagal di "wdSlot" tapi compact "slot" kena.
    let r = detect_judol("wdSlot");
    assert!(r.matched);
    assert_eq!(r.matches, vec!["slot"]);

    // Sub-ambang: bet saja (1).
    assert!(!detect_judol("bet kecil").matched);
    // `taruhan` scores 2 and stays below the threshold 3 without a link.
    let r = detect_judol("taruhan online");
    assert!(!r.matched);
    assert_eq!(r.score, 2);
    assert_eq!(r.matches, vec!["taruhan"]);
    assert!(!detect_judol("halo dunia").matched);
}

#[test]
fn detect_phishing_scores_content() {
    let r = detect_phishing("klik link");
    assert!(r.matched);
    assert_eq!(r.score, 4);
    assert_eq!(r.matches, vec!["klik link"]);

    let r = detect_phishing("klik link http://bit.ly/xx");
    assert!(r.matched);
    assert_eq!(r.score, 6);
    assert_eq!(r.matches, vec!["klik link", "shortener"]);
    assert!(r.has_link);

    let r = detect_phishing("reset password");
    assert!(r.matched);
    assert_eq!(r.score, 8);
    assert_eq!(r.matches, vec!["credential", "reset", "reset password"]);

    // IP URL +2 tapi hasLink false (IP bukan TLD) dan skor 2 < 3 → gagal.
    let r = detect_phishing("cek http://192.168.1.1/login");
    assert!(!r.matched);
    assert_eq!(r.score, 2);
    assert_eq!(r.matches, vec!["ip-url"]);
    assert!(!r.has_link);

    // t.co +2 saja, tapi hasLink → (hasLink && >= 2) lolos.
    let r = detect_phishing("klik https://t.co/abc");
    assert!(r.matched);
    assert_eq!(r.score, 2);
    assert!(r.has_link);

    // URL heuristics are case-insensitive, so uppercase schemes still
    // score IP-host and userinfo links.
    let r = detect_phishing("HTTP://192.168.1.1/login");
    assert_eq!(r.score, 2);
    assert_eq!(r.matches, vec!["ip-url"]);
    let r = detect_phishing("HTTPS://user@example.com/x");
    assert_eq!(r.score, 2);
    assert_eq!(r.matches, vec!["url-userinfo"]);

    assert!(detect_phishing("verifikasi akun sekarang").matched);
    let r = detect_phishing("isi formulir");
    assert!(r.matched);
    assert_eq!(r.matches, vec!["form", "isi form"]);

    assert!(!detect_phishing("log in sini").matched);
    assert!(!detect_phishing("hadiah menanti").matched);
    assert!(!detect_phishing("halo dunia").matched);
}

// ==================================================================
// Mini regex engine — core semantics used by detector tables and rules
// ==================================================================

#[test]
fn mini_regex_matches_patterns() {
    let re = |src: &str| MiniRegex::new(src, "i").expect("pola uji valid");
    // Word boundary.
    assert!(re(r"\bslot\b").test("slot"));
    assert!(!re(r"\bslot\b").test("slotgacor"));
    assert!(!re(r"\bslot\b").test("meslot"));
    // Kelas + kuantifier terbatas: jud[iol]{1,4}.
    assert!(re(r"\bjud[iol]{1,4}\b").test("judol"));
    assert!(re(r"\bjud[iol]{1,4}\b").test("judi"));
    // Lima karakter setelah "jud" melewati batas `{1,4}`.
    assert!(!re(r"\bjud[iol]{1,4}\b").test("judolllll"));
    // Alternasi + \s? opsional.
    assert!(re(r"\bmax\s?win\b").test("maxwin"));
    assert!(re(r"\bmax\s?win\b").test("max win"));
    assert!(!re(r"\bmax\s?win\b").test("maxxwin"));
    // Kelompok alternasi dengan \s* di cabang.
    assert!(re(r"bonus\s+(member|new\s*member)").test("bonus new   member"));
    assert!(!re(r"bonus\s+(member|new\s*member)").test("bonusmember"));
    // Rentang kelas + nested quantifier bounded.
    assert!(re(r"[0-9]{4,12}").test("123456"));
    assert!(!re(r"[0-9]{4,12}").test("123"));
    // Flag i.
    assert!(re("anjing").test("ANJING"));
    // Alternasi: cabang pertama gagal harus mencoba cabang kedua, bukan
    // langsung menganggap regex cocok.
    assert!(re("anjing|goblok").test("anjing"));
    assert!(re("anjing|goblok").test("goblok"));
    assert!(!re("anjing|goblok").test("kamu baik"));
    // Kuantifier opsional tidak boleh melewati assertion di بعدnya.
    assert!(!re(r"\bfoo\d?\b").test("foox"));
    // Titik + lazy.
    assert!(MiniRegex::new("a.c", "").unwrap().test("abc"));
    assert!(!MiniRegex::new("a.c", "").unwrap().test("a\nc"));
    assert!(MiniRegex::new("a.c", "s").unwrap().test("a\nc"));
    // Anchor.
    assert!(MiniRegex::new("^anjing$", "").unwrap().test("anjing"));
    assert!(!MiniRegex::new("^anjing$", "").unwrap().test("xanjing"));
    // `{` literal bila bukan kuantifier valid.
    assert!(re(r"a{").test("a{"));
    // Backreference/lookahead ditolak (fail-closed).
    assert!(MiniRegex::new(r"(a*)\1", "").is_err());
    assert!(MiniRegex::new(r"(?=anjing)a", "").is_err());
}

#[test]
fn mini_regex_replace_all_replaces_non_overlapping_matches() {
    let re = MiniRegex::new(r"\b(?:[a-z0-9]\s+){2,}[a-z0-9]\b", "").unwrap();
    let out = re.replace_all("x y z a b c", |f: &str| {
        f.chars().filter(|c| !c.is_whitespace()).collect()
    });
    assert_eq!(out, "xyzabc");
}

#[test]
fn mini_regex_rejects_bounded_quantifier_with_max_less_than_min() {
    // A bounded quantifier whose maximum is smaller than its minimum is
    // invalid.
    assert!(MiniRegex::new("a{2,1}", "").is_err());
}

#[test]
fn mini_regex_dot_excludes_all_line_terminators() {
    let re = MiniRegex::new("a.c", "").unwrap();
    for terminator in ['\n', '\r', '\u{2028}', '\u{2029}'] {
        assert!(
            !re.test(&format!("a{terminator}c")),
            "dot harus berhenti sebelum {terminator:?}"
        );
    }
    assert!(MiniRegex::new("a.c", "s").unwrap().test("a\u{2028}c"));
}

#[test]
fn mini_regex_multiline_anchors_use_all_line_terminators() {
    let start = MiniRegex::new("^b", "m").unwrap();
    let end = MiniRegex::new("a$", "m").unwrap();
    for terminator in ['\n', '\r', '\u{2028}', '\u{2029}'] {
        assert!(
            start.test(&format!("a{terminator}b")),
            "^ harus cocok setelah {terminator:?}"
        );
        assert!(
            end.test(&format!("a{terminator}b")),
            "$ harus cocok sebelum {terminator:?}"
        );
    }
}

// ==================================================================
// analyze_custom_pattern / match_custom_rule
// ==================================================================

#[test]
fn analyze_custom_pattern_rejects_bad_list() {
    let bad: &[(&str, &str)] = &[
        (
            "(a+)+$",
            "ada kuantifier di dalam kelompok yang juga diulang (mis. `(a+)+`)",
        ),
        (
            "(?:a+)+",
            "ada kuantifier di dalam kelompok yang juga diulang (mis. `(a+)+`)",
        ),
        (
            "((a+)+)+$",
            "ada kuantifier di dalam kelompok yang juga diulang (mis. `(a+)+`)",
        ),
        (
            "([a-z]+)*$",
            "ada kuantifier di dalam kelompok yang juga diulang (mis. `(a+)+`)",
        ),
        (
            "(a{1,2})+$",
            "ada kuantifier di dalam kelompok yang juga diulang (mis. `(a+)+`)",
        ),
        (
            "(a|a)+$",
            "dua cabang alternasi di bawah kuantifier bisa cocok dengan teks yang sama (mis. `(a|ab)+`)",
        ),
        (
            "(a|ab)+c",
            "dua cabang alternasi di bawah kuantifier bisa cocok dengan teks yang sama (mis. `(a|ab)+`)",
        ),
        (
            "(anj|anjing)+",
            "dua cabang alternasi di bawah kuantifier bisa cocok dengan teks yang sama (mis. `(a|ab)+`)",
        ),
        (
            "(a|)+b",
            "isi kelompok yang diulang bisa kosong (mis. `(a*|b)+`)",
        ),
        (
            "a*a*b",
            "dua kuantifier bertumpuk menebak karakter yang sama (mis. `a*a*`)",
        ),
        (
            "[a-z]+[a-z]+",
            "dua kuantifier bertumpuk menebak karakter yang sama (mis. `a*a*`)",
        ),
        (
            "(a+)(a+)$",
            "karakter setelah kuantifier bisa ikut ditelan kuantifier itu (mis. `.*a`)",
        ),
        (
            "(a*|b)+",
            "ada kuantifier di dalam kelompok yang juga diulang (mis. `(a+)+`)",
        ),
        (
            "a*a*a*a*a*a*a*b",
            "dua kuantifier bertumpuk menebak karakter yang sama (mis. `a*a*`)",
        ),
        (
            "(a*)\\1",
            "karakter setelah kuantifier bisa ikut ditelan kuantifier itu (mis. `.*a`)",
        ),
    ];
    for (pattern, reason) in bad {
        assert_eq!(
            analyze_custom_pattern(pattern),
            Err(reason.to_string()),
            "{pattern}"
        );
    }
}

#[test]
fn analyze_custom_pattern_accepts_good_list() {
    for pattern in [
        "anjing",
        "anjing|goblok|tolol",
        "(anjing|goblok)+",
        "(anj|anjing|a+n+j+)",
        r"\banjing\b",
        "[0-9]{4,12}",
        r"\w+\s*\w+\s*\w+",
        r"\S+\s*\S+",
        ".*anjing",
        r"free\.fire",
        r"(anj|anjing|a+n+j+)\b",
    ] {
        assert!(analyze_custom_pattern(pattern).is_ok(), "{pattern}");
    }
}

#[test]
fn analyze_custom_pattern_does_not_treat_optional_as_unbounded() {
    assert!(analyze_custom_pattern("a?a?a?a?a?a?a?").is_ok());
}

#[test]
fn analyze_custom_pattern_limits() {
    assert_eq!(
        analyze_custom_pattern(&"a".repeat(CUSTOM_MAX_PATTERN_LEN + 1)),
        Err("pola terlalu panjang (maks 120 karakter)".to_string())
    );
    assert!(analyze_custom_pattern(&"a".repeat(CUSTOM_MAX_PATTERN_LEN)).is_ok());
    // Pattern length is counted in Unicode scalar values.
    let max_wide = format!("{}a", "😀".repeat(CUSTOM_MAX_PATTERN_LEN - 1));
    assert!(analyze_custom_pattern(&max_wide).is_ok());
    let too_long_wide = "😀".repeat(CUSTOM_MAX_PATTERN_LEN + 1);
    assert_eq!(
        analyze_custom_pattern(&too_long_wide),
        Err("pola terlalu panjang (maks 120 karakter)".to_string())
    );
    assert_eq!(analyze_custom_pattern(""), Err("pola kosong".to_string()));
    // Unterminated character classes are rejected as unparseable.
    assert_eq!(
        analyze_custom_pattern("[abc"),
        Err("pola tidak bisa diurai (kurung kurawal tidak seimbang)".to_string())
    );
}

fn cr(pattern: &str, r#type: &str, extra: CustomRule) -> CustomRule {
    CustomRule {
        pattern: pattern.to_string(),
        rule_type: r#type.to_string(),
        ..extra
    }
}

#[test]
fn match_custom_rule_contains_and_regex_cases() {
    // "rule contains biasa tetap jalan".
    let rule = cr(
        "Goblok",
        "contains",
        CustomRule {
            name: "kotor".into(),
            ..Default::default()
        },
    );
    assert!(match_custom_rule("halo bro ini GOBLOK banget", std::slice::from_ref(&rule)).is_some());
    assert!(match_custom_rule("halo bro ini bersih", std::slice::from_ref(&rule)).is_none());

    // "regex aman tetap jalan".
    let re = cr(
        "anjing|goblok",
        "regex",
        CustomRule {
            flags: Some("i".into()),
            ..Default::default()
        },
    );
    assert!(match_custom_rule("kamu anjing", std::slice::from_ref(&re)).is_some());
    assert!(match_custom_rule("kamu baik", &[re]).is_none());

    // "flag g tidak lagi membuat hasil bolong-balik" (deterministik).
    let sticky = cr(
        "anjing",
        "regex",
        CustomRule {
            flags: Some("gi".into()),
            ..Default::default()
        },
    );
    assert!(match_custom_rule("anjing", std::slice::from_ref(&sticky)).is_some());
    assert!(match_custom_rule("anjing", &[sticky]).is_some());

    // Conflicting `u` and `v` flags make the rule inert.
    let invalid_unicode_flags = cr(
        "anjing",
        "regex",
        CustomRule {
            flags: Some("uv".into()),
            ..Default::default()
        },
    );
    assert!(match_custom_rule("anjing", &[invalid_unicode_flags]).is_none());

    // "rule regex yang tersimpan sebelum patch tidak membekukan bot" —
    // rule berbahaya inert, dan cepat.
    let stale = vec![
        cr("(a+)+$", "regex", CustomRule::default()),
        cr("(a|a)+$", "regex", CustomRule::default()),
        cr("a*a*a*a*a*b", "regex", CustomRule::default()),
    ];
    let text = format!("{}X", "a".repeat(400));
    let t0 = Instant::now();
    assert!(
        match_custom_rule(&text, &stale).is_none(),
        "rule berbahaya tidak boleh match"
    );
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "eval harus cepat, bukan stall"
    );
}

#[test]
fn match_custom_rule_caps_subject_and_rule_count() {
    // Subjek dipotong ke 512 char: token di posisi 600 tidak terlihat.
    let far = cr(
        "zztoken",
        "contains",
        CustomRule {
            name: "far".into(),
            ..Default::default()
        },
    );
    assert!(
        match_custom_rule(
            &format!("{}zztoken", "x".repeat(600)),
            std::slice::from_ref(&far)
        )
        .is_none()
    );
    assert!(match_custom_rule(&format!("{}zztoken", "x".repeat(500)), &[far]).is_some());

    // Subject truncation counts Unicode scalar values.
    let wide_far = cr(
        "zztoken",
        "contains",
        CustomRule {
            name: "wide".into(),
            ..Default::default()
        },
    );
    let past_limit = format!("{}zztoken", "😀".repeat(CUSTOM_MAX_SUBJECT_LEN));
    assert!(match_custom_rule(&past_limit, &[wide_far.clone()]).is_none());
    let within_limit = format!("{}zztoken", "😀".repeat(CUSTOM_MAX_SUBJECT_LEN - 7));
    assert!(match_custom_rule(&within_limit, &[wide_far]).is_some());

    // Maks 50 rule per pesan: rule ke-51 tidak dievaluasi.
    let rules: Vec<CustomRule> = (0..=CUSTOM_MAX_RULES)
        .map(|i| {
            cr(
                &format!("zz{i:03}z"),
                "contains",
                CustomRule {
                    name: format!("r{i}"),
                    ..Default::default()
                },
            )
        })
        .collect();
    assert!(match_custom_rule("halo zz001z", &rules).is_some());
    let beyond = &rules[CUSTOM_MAX_RULES];
    assert!(match_custom_rule(&format!("halo {}", beyond.pattern), &rules).is_none());
}

// ==================================================================
// gate_anti_judol
// ==================================================================

#[test]
fn judol_off_lets_message_through() {
    let mut c = caller();
    c.body = "slot gacor".into();
    let s = GroupSettings {
        antijudol: Some("off".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_anti_judol, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn judol_below_threshold_passes() {
    // "depo wd" = 2 < 3 tanpa link → tidak trigger.
    let mut c = caller();
    c.body = "depo wd".into();
    let s = GroupSettings {
        antijudol: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_anti_judol, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn judol_deletes_and_replies() {
    let mut c = caller();
    c.body = "buruan slot gacor".into();
    let s = GroupSettings {
        antijudol: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_anti_judol, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTIJUDOL.replace("%user%", "628111")
        ))
    );
}

#[test]
fn antitagsw_deletes_status_tag_and_replies() {
    let mut c = caller();
    c.sw_group_type = Some("message.groupStatusMentionMessage".into());
    let s = GroupSettings {
        antitagsw: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antitagsw, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTITAGSW.replace("%user%", "628111")
        ))
    );
}

#[test]
fn antitagsw_ignores_non_status_sw_types_and_off_state() {
    // SW-group biasa (bukan tag status) bukan urusannya — antiswgc yang urus.
    let mut c = caller();
    c.sw_group_type = Some("message.groupStatusMessageV2".into());
    let s = GroupSettings {
        antitagsw: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_antitagsw, &c, &s, &env()), GateOutcome::Pass);

    // status tag tapi gate off → lolos.
    let mut c = caller();
    c.sw_group_type = Some("message.groupMentionedMessage".into());
    assert_eq!(
        run_one(gate_antitagsw, &c, &GroupSettings::default(), &env()),
        GateOutcome::Pass
    );
}

#[test]
fn antiswgc_superset_menindak_tagsw_walau_antitagsw_mati() {
    // Hierarki: antiswgc = superset (status grup + tagsw), antitagsw =
    // subset sempit (tagsw saja). Antiswgc on + antitagsw off tetap
    // menindak notif tagsw; antitagsw on saja tidak menindak status grup.
    let mut c = caller();
    c.sw_group_type = Some("message.groupStatusMentionMessage".into());
    let s = GroupSettings {
        antiswgc: Some("on".into()),
        antitagsw: Some("off".into()),
        ..Default::default()
    };
    let d = default_gate_chain().run(&input(&c, &s, &env()));
    assert!(
        matches!(d, Decision::DeleteAndReply(_)),
        "tagsw harus kena antiswgc: {d:?}"
    );

    let mut c = caller();
    c.sw_group_type = Some("message.groupStatusMessageV2".into());
    let s = GroupSettings {
        antitagsw: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        default_gate_chain().run(&input(&c, &s, &env())),
        Decision::Allow,
        "status grup murni bukan urusan antitagsw"
    );
}

#[test]
fn swgc_dan_tagsw_owner_tidak_ditindak() {
    let s = GroupSettings {
        antiswgc: Some("on".into()),
        antitagsw: Some("on".into()),
        ..Default::default()
    };
    for sw in [
        "message.groupStatusMessageV2",
        "message.groupStatusMentionMessage",
    ] {
        let mut c = caller();
        c.sw_group_type = Some(sw.into());
        c.is_owner = true;
        assert_eq!(
            default_gate_chain().run(&input(&c, &s, &env())),
            Decision::Allow,
            "owner tidak ditindak untuk {sw}"
        );
    }
}

#[test]
fn judol_link_lowers_threshold() {
    // hasLink && skor 2 → lolos ambang.
    let mut c = caller();
    c.body = "depo wd http://x.com".into();
    let s = GroupSettings {
        antijudol: Some("on".into()),
        ..Default::default()
    };
    assert!(matches!(
        run_one(gate_anti_judol, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
}

#[test]
fn judol_kick_mode_uses_normalized_mode() {
    // Mode normalization: "kick" → kick; "delete" → remove;
    // nilai aneh → fallback remove.
    let mut c = caller();
    c.body = "slot gacor".into();
    let s = GroupSettings {
        antijudol: Some("on".into()),
        antijudol_mode: Some("kick".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_anti_judol, &c, &s, &env()),
        GateOutcome::Decide(Decision::KickAndReplyFallback {
            kick: ANTIJUDOL_KICK.replace("%user%", "628111"),
            fallback: ANTIJUDOL.replace("%user%", "628111"),
        })
    );
    let s = GroupSettings {
        antijudol: Some("on".into()),
        antijudol_mode: Some("delete".into()),
        ..Default::default()
    };
    assert!(matches!(
        run_one(gate_anti_judol, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
    let s = GroupSettings {
        antijudol: Some("on".into()),
        antijudol_mode: Some("nonsense".into()),
        ..Default::default()
    };
    assert!(matches!(
        run_one(gate_anti_judol, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
}

#[test]
fn judol_admin_is_exempt() {
    let mut c = caller();
    c.body = "slot gacor".into();
    c.sender = "628222@s.whatsapp.net".into();
    let s = GroupSettings {
        antijudol: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_anti_judol, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn judol_replies_notadmin_when_bot_not_admin() {
    let mut c = caller();
    c.body = "slot gacor".into();
    let s = GroupSettings {
        antijudol: Some("on".into()),
        ..Default::default()
    };
    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));
    assert_eq!(
        run_one(gate_anti_judol, &c, &s, &e),
        GateOutcome::Decide(Decision::Reply(NOT_ADMIN.into()))
    );
}

#[test]
fn judol_skips_bot_only_when_self_mode_off() {
    // The bot always skips its own messages, including when self_mode is
    // off; the second half verifies non-self-mode behavior still applies
    // to the bot sender only via the shared self-skip.
    let s = GroupSettings {
        antijudol: Some("on".into()),
        ..Default::default()
    };
    let mut c = caller();
    c.body = "slot gacor".into();
    c.sender = BOT.into();

    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));
    assert_eq!(run_one(gate_anti_judol, &c, &s, &e), GateOutcome::Pass);

    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));
    e.self_mode = true;
    assert_eq!(run_one(gate_anti_judol, &c, &s, &e), GateOutcome::Pass);
}

// ==================================================================
// gate_anti_phising
// ==================================================================

#[test]
fn phising_off_lets_message_through() {
    let mut c = caller();
    c.body = "verifikasi akun sekarang".into();
    let s = GroupSettings {
        antiphising: Some("off".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_anti_phising, &c, &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn phising_triggers_and_replies() {
    let mut c = caller();
    c.body = "verifikasi akun sekarang".into();
    let s = GroupSettings {
        antiphising: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_anti_phising, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTIPHISING.replace("%user%", "628111")
        ))
    );
}

#[test]
fn phising_kick_mode() {
    let mut c = caller();
    c.body = "reset password kamu sekarang".into();
    let s = GroupSettings {
        antiphising: Some("on".into()),
        antiphising_mode: Some("kick".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_anti_phising, &c, &s, &env()),
        GateOutcome::Decide(Decision::KickAndReplyFallback {
            kick: ANTIPHISING_KICK.replace("%user%", "628111"),
            fallback: ANTIPHISING.replace("%user%", "628111"),
        })
    );
}

#[test]
fn phising_below_threshold_without_link_passes() {
    // "klik link" saja = 4 ≥ 3 → trigger; "hadiah menanti" = 1 → lolos.
    let mut c = caller();
    c.body = "hadiah menanti buat kamu".into();
    let s = GroupSettings {
        antiphising: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_anti_phising, &c, &s, &env()),
        GateOutcome::Pass
    );
}

// ==================================================================
// gate_anti_custom
// ==================================================================

fn custom_settings(rules: Vec<CustomRule>, mode: Option<&str>) -> GroupSettings {
    GroupSettings {
        anticustom: Some("on".into()),
        anticustom_mode: mode.map(str::to_string),
        anticustom_rules: rules,
        ..Default::default()
    }
}

#[test]
fn custom_off_lets_message_through() {
    let mut c = caller();
    c.body = "halo bro ini GOBLOK banget".into();
    let s = GroupSettings {
        anticustom: Some("off".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_anti_custom, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn custom_contains_rule_replies_with_rule_name() {
    let mut c = caller();
    c.body = "halo bro ini GOBLOK banget".into();
    let rule = CustomRule {
        name: "kotor".into(),
        pattern: "Goblok".into(),
        rule_type: "contains".into(),
        ..Default::default()
    };
    assert_eq!(
        run_one(
            gate_anti_custom,
            &c,
            &custom_settings(vec![rule], None),
            &env()
        ),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTICUSTOM
                .replace("%user%", "628111")
                .replace("%rule%", "kotor")
        ))
    );
}

#[test]
fn custom_regex_rule_matches() {
    let mut c = caller();
    c.body = "kamu anjing".into();
    let rule = CustomRule {
        pattern: "anjing|goblok".into(),
        rule_type: "regex".into(),
        flags: Some("i".into()),
        ..Default::default()
    };
    assert!(matches!(
        run_one(
            gate_anti_custom,
            &c,
            &custom_settings(vec![rule], None),
            &env()
        ),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
}

#[test]
fn custom_no_matching_rule_passes() {
    let mut c = caller();
    c.body = "kamu baik".into();
    let rule = CustomRule {
        pattern: "anjing|goblok".into(),
        rule_type: "regex".into(),
        ..Default::default()
    };
    assert_eq!(
        run_one(
            gate_anti_custom,
            &c,
            &custom_settings(vec![rule], None),
            &env()
        ),
        GateOutcome::Pass
    );
}

#[test]
fn custom_rule_action_overrides_group_mode() {
    // rule.action = "kick" overrides group mode "remove".
    let mut c = caller();
    c.body = "anjing".into();
    let rule = CustomRule {
        pattern: "anjing".into(),
        rule_type: "contains".into(),
        action: Some("kick".into()),
        ..Default::default()
    };
    assert!(matches!(
        run_one(
            gate_anti_custom,
            &c,
            &custom_settings(vec![rule], Some("remove")),
            &env()
        ),
        GateOutcome::Decide(Decision::KickAndReplyFallback { .. })
    ));
}

#[test]
fn custom_group_mode_used_when_rule_action_missing() {
    let mut c = caller();
    c.body = "anjing".into();
    let rule = CustomRule {
        pattern: "anjing".into(),
        rule_type: "contains".into(),
        ..Default::default()
    };
    assert!(matches!(
        run_one(
            gate_anti_custom,
            &c,
            &custom_settings(vec![rule], Some("kick")),
            &env()
        ),
        GateOutcome::Decide(Decision::KickAndReplyFallback { .. })
    ));
}

#[test]
fn custom_rule_label_falls_back_to_pattern() {
    // Empty rule.name falls back to the rule pattern in %rule%.
    let mut c = caller();
    c.body = "anjing".into();
    let rule = CustomRule {
        pattern: "anjing".into(),
        rule_type: "contains".into(),
        ..Default::default()
    };
    let outcome = run_one(
        gate_anti_custom,
        &c,
        &custom_settings(vec![rule], None),
        &env(),
    );
    match outcome {
        GateOutcome::Decide(Decision::DeleteAndReply(text)) => {
            assert!(text.contains("*anjing*"), "{text}");
        }
        other => panic!("harus DeleteAndReply, dapat {other:?}"),
    }
}

#[test]
fn custom_dangerous_rule_is_inert() {
    // Pola berbahaya dianalisis tidak aman → rule tidak pernah match.
    let mut c = caller();
    c.body = format!("{}X", "a".repeat(400));
    let rule = CustomRule {
        pattern: "(a+)+$".into(),
        rule_type: "regex".into(),
        ..Default::default()
    };
    assert_eq!(
        run_one(
            gate_anti_custom,
            &c,
            &custom_settings(vec![rule], None),
            &env()
        ),
        GateOutcome::Pass
    );
}

#[test]
fn custom_replies_notadmin_when_bot_not_admin() {
    let mut c = caller();
    c.body = "anjing".into();
    let rule = CustomRule {
        pattern: "anjing".into(),
        rule_type: "contains".into(),
        ..Default::default()
    };
    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));
    assert_eq!(
        run_one(gate_anti_custom, &c, &custom_settings(vec![rule], None), &e),
        GateOutcome::Decide(Decision::Reply(NOT_ADMIN.into()))
    );
}

// ==================================================================
// gate_anti_swgc
// ==================================================================

#[test]
fn swgc_off_lets_message_through() {
    let mut c = caller();
    c.sw_group_type = Some("message.groupMentionedMessage".into());
    let s = GroupSettings {
        antiswgc: Some("off".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_anti_swgc, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn swgc_passes_without_sw_type() {
    // Pesan biasa (sw_group_type None) tidak boleh disentuh.
    let c = caller();
    let s = GroupSettings {
        antiswgc: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_anti_swgc, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn swgc_deletes_and_replies_with_type() {
    let mut c = caller();
    c.sw_group_type = Some("message.groupMentionedMessage".into());
    // The gate uses the participant identity, not the resolved sender PN.
    c.participant = Some(c.sender.clone());
    let s = GroupSettings {
        antiswgc: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_anti_swgc, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTISWGC
                .replace("%type%", "message.groupMentionedMessage")
                .replace("%user%", "628111")
        ))
    );
}

#[test]
fn swgc_never_acts_on_bots_own_message() {
    // from_me, bot number, and bot LID all skip the gate (without
    // memandang selfMode).
    let s = GroupSettings {
        antiswgc: Some("on".into()),
        ..Default::default()
    };

    let mut c = caller();
    c.sw_group_type = Some("message.groupMentionedMessage".into());
    c.from_me = true;
    assert_eq!(run_one(gate_anti_swgc, &c, &s, &env()), GateOutcome::Pass);

    let mut c = caller();
    c.sw_group_type = Some("message.groupMentionedMessage".into());
    c.sender = BOT.into();
    c.participant = Some(BOT.into());
    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));
    assert_eq!(run_one(gate_anti_swgc, &c, &s, &e), GateOutcome::Pass);

    // LID bot di `env.bot_lid`.
    let mut c = caller();
    c.sw_group_type = Some("message.groupMentionedMessage".into());
    c.participant = Some("999888777666555@lid".into());
    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));
    e.bot_lid = Some("999888777666555@lid".into());
    assert_eq!(run_one(gate_anti_swgc, &c, &s, &e), GateOutcome::Pass);
}

#[test]
fn swgc_admin_exempt_via_participant_only() {
    // Admin check uses only the normalized participant identity.
    let mut c = caller();
    c.sw_group_type = Some("message.groupMentionedMessage".into());
    c.participant = Some("628222@s.whatsapp.net".into());
    let s = GroupSettings {
        antiswgc: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(run_one(gate_anti_swgc, &c, &s, &env()), GateOutcome::Pass);
}

#[test]
fn swgc_replies_notadmin_when_bot_not_admin() {
    let mut c = caller();
    c.sw_group_type = Some("message.groupMentionedMessage".into());
    let s = GroupSettings {
        antiswgc: Some("on".into()),
        ..Default::default()
    };
    let mut e = env();
    e.participants.retain(|p| !p.id.starts_with("628999"));
    assert_eq!(
        run_one(gate_anti_swgc, &c, &s, &e),
        GateOutcome::Decide(Decision::Reply(NOT_ADMIN.into()))
    );
}

// ==================================================================
// ORDER — posisi baru dalam rantai default.
// ==================================================================

#[test]
fn order_judol_wins_over_antilink() {
    // antijudol runs before antilink.
    let mut c = caller();
    c.body = "slot gacor https://spam.com".into();
    let s = GroupSettings {
        antijudol: Some("on".into()),
        antilink: Some("on".into()),
        ..Default::default()
    };
    let e = env();
    let d = default_gate_chain().run(&input(&c, &s, &e));
    assert!(
        d.reply_text().unwrap().contains("AntiJudol"),
        "antijudol must win over antilink: {d:?}"
    );
}

#[test]
fn order_antiswgc_beats_antidocument() {
    // antiswgc runs before antidocument.
    let mut c = caller();
    c.is_document = true;
    c.sw_group_type = Some("message.groupMentionedMessage".into());
    let s = GroupSettings {
        antiswgc: Some("on".into()),
        antidocument: true,
        ..Default::default()
    };
    let e = env();
    let d = default_gate_chain().run(&input(&c, &s, &e));
    assert!(
        d.reply_text().unwrap().contains("AntiSWGC"),
        "antiswgc must win over antidocument: {d:?}"
    );
}

// ==================================================================
// METADATA GRUP GAGAL — gate dilewati SENYAP
// ==================================================================

/// Env without metadata: empty roster + `metadata_available = false`.
///
/// In this state, roster-dependent gates are skipped without replying.
fn env_tanpa_metadata() -> GateEnv {
    GateEnv {
        bot_number: BOT.into(),
        metadata_available: false,
        participants: Vec::new(),
        now_ms: 100_000,
        ..Default::default()
    }
}

#[test]
fn metadata_gagal_makes_gate_antilink_dilewati_senyap() {
    // Without the flag, an empty roster would look like "bot is not
    // admin" and produce a spurious notAdmin reply.
    let mut c = caller();
    c.body = "https://spam.com".into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink, &c, &s, &env_tanpa_metadata()),
        GateOutcome::Pass
    );
}

#[test]
fn metadata_gagal_makes_gate_gc_dan_judol_dilewati_senyap() {
    let mut c = caller();
    c.body = "wa.me/12345".into();
    let s = GroupSettings {
        antilinkgc: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antilink_gc, &c, &s, &env_tanpa_metadata()),
        GateOutcome::Pass
    );

    let mut c = caller();
    c.body = "buruan slot gacor".into();
    let s = GroupSettings {
        antijudol: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_anti_judol, &c, &s, &env_tanpa_metadata()),
        GateOutcome::Pass
    );
}

#[test]
fn metadata_gagal_makes_gate_hidetag_dan_antiswgc_dilewati_senyap() {
    let mut c = caller();
    c.mentioned_jid = vec!["a@s.whatsapp.net".into()];
    c.participant_count = 0;
    let s = GroupSettings {
        antihidetag: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_hidetag, &c, &s, &env_tanpa_metadata()),
        GateOutcome::Pass
    );

    let mut c = caller();
    c.sw_group_type = Some("message.groupMentionedMessage".into());
    c.participant = Some(c.sender.clone());
    let s = GroupSettings {
        antiswgc: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_anti_swgc, &c, &s, &env_tanpa_metadata()),
        GateOutcome::Pass
    );
}

#[test]
fn metadata_tersedia_tetap_menghasilkan_keputusan_normal() {
    // Kebalikan dari test di atas: metadata ada → gate tetap sadar roster.
    let mut c = caller();
    c.body = "https://spam.com".into();
    let s = GroupSettings {
        antilink: Some("on".into()),
        ..Default::default()
    };
    assert!(matches!(
        run_one(gate_antilink, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
}

#[test]
fn kick_fallback_hanya_ada_pada_varian_yang_memilikinya() {
    // KickAndReply sends nothing on kick failure; KickAndReplyFallback
    // sends the remove-mode text instead.
    assert_eq!(
        Decision::KickAndReplyFallback {
            kick: "k".into(),
            fallback: "f".into()
        }
        .kick_fallback(),
        Some("f")
    );
    assert_eq!(Decision::KickAndReply("k".into()).kick_fallback(), None);
    assert_eq!(Decision::Reply("r".into()).kick_fallback(), None);
    assert_eq!(Decision::DeleteAndReply("d".into()).kick_fallback(), None);
    assert_eq!(
        Decision::KickAndReplyFallback {
            kick: "k".into(),
            fallback: "f".into()
        }
        .reply_text(),
        Some("k")
    );
}

// ==================================================================
// gate_antimedia / gate_antisticker / gate_antibot
// ==================================================================

#[test]
fn antimedia_deletes_media_types() {
    let s = GroupSettings {
        antimedia: true,
        ..Default::default()
    };
    for set in ["image", "video", "gif", "audio", "document"] {
        let mut c = caller();
        match set {
            "image" => c.is_image = true,
            "video" => c.is_video = true,
            "gif" => c.is_gif = true,
            "audio" => c.is_audio = true,
            _ => c.is_document = true,
        }
        assert_eq!(
            run_one(gate_antimedia, &c, &s, &env()),
            GateOutcome::Decide(Decision::DeleteAndReply(
                ANTIMEDIA.replace("%user%", "628111")
            )),
            "{set} harus kena"
        );
    }
}

#[test]
fn antimedia_off_and_text_pass() {
    let mut c = caller();
    c.is_image = true;
    assert_eq!(
        run_one(gate_antimedia, &c, &GroupSettings::default(), &env()),
        GateOutcome::Pass
    );
    let s = GroupSettings {
        antimedia: true,
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antimedia, &caller(), &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn antisticker_deletes_sticker() {
    let s = GroupSettings {
        antisticker: true,
        ..Default::default()
    };
    let mut c = caller();
    c.is_sticker = true;
    assert_eq!(
        run_one(gate_antisticker, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(
            ANTISTICKER.replace("%user%", "628111")
        ))
    );
    let mut c = caller();
    c.message_type = "stickerMessage".into();
    assert!(matches!(
        run_one(gate_antisticker, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndReply(_))
    ));
}

#[test]
fn antibot_bae5_id_is_kicked() {
    let s = GroupSettings {
        antibot: true,
        ..Default::default()
    };
    let mut c = caller();
    c.message_id = "BAE5abc123def456ghi".into();
    assert_eq!(
        run_one(gate_antibot, &c, &s, &env()),
        GateOutcome::Decide(Decision::KickAndReply(ANTIBOT.replace("%user%", "628111")))
    );
}

#[test]
fn antibot_normal_id_passes() {
    let s = GroupSettings {
        antibot: true,
        ..Default::default()
    };
    let mut c = caller();
    c.message_id = "3EB0ABCD1234567890AB".into();
    assert_eq!(run_one(gate_antibot, &c, &s, &env()), GateOutcome::Pass);
    assert_eq!(
        run_one(gate_antibot, &caller(), &s, &env()),
        GateOutcome::Pass
    );
}

#[test]
fn antibot_admin_exempt_and_off_passes() {
    let s = GroupSettings {
        antibot: true,
        ..Default::default()
    };
    let mut c = caller();
    c.message_id = "BAE5abc123def456ghi".into();
    c.is_admin = true;
    assert_eq!(run_one(gate_antibot, &c, &s, &env()), GateOutcome::Pass);
    let mut c = caller();
    c.message_id = "BAE5abc123def456ghi".into();
    assert_eq!(
        run_one(gate_antibot, &c, &GroupSettings::default(), &env()),
        GateOutcome::Pass
    );
}

fn spr_watermark(payload: &str) -> String {
    let mut out = String::from("\u{200d}");
    for byte in payload.bytes() {
        for bit in (0..8).rev() {
            out.push(if (byte >> bit) & 1 == 1 {
                '\u{200c}'
            } else {
                '\u{200b}'
            });
        }
    }
    out.push('\u{200d}');
    out
}

#[test]
fn antispr_detects_spr_zw_watermark_and_clean_chat_text_passes() {
    assert!(detect_hidden_watermark(&format!(
        "Halo{}",
        spr_watermark("Oktz. Rewrite Rust")
    )));
    assert!(!detect_hidden_watermark("Halo semua, apa kabar?"));
    assert!(!detect_hidden_watermark("👨‍👩‍👧‍👦 keluarga"));
    assert!(!detect_hidden_watermark("❤️❤️❤️❤️"));
    assert!(!detect_hidden_watermark("❤︎ ❤︎ ❤︎"));
    assert!(!detect_hidden_watermark("می‌رود می‌آید خانه‌ها"));
    assert!(!detect_hidden_watermark("🏴󠁧󠁢󠁥󠁮󠁧󠁿"));
    assert!(!detect_hidden_watermark("🏴󠁧󠁢󠁳󠁣󠁴󠁿"));
    assert!(!detect_hidden_watermark("abc\u{200e}def\u{200e}ghi"));
}

#[test]
fn antispr_detects_tag_bidi_and_variation_selector_watermarks() {
    assert!(detect_hidden_watermark("abc\u{e0041}\u{e0042}"));
    assert!(detect_hidden_watermark("🏴\u{e0041}\u{e0042}"));
    assert!(detect_hidden_watermark("abc\u{e0000}def"));
    assert!(detect_hidden_watermark("abc\u{202e}def"));
    assert!(detect_hidden_watermark("abc\u{e0100}\u{e0101}\u{e0102}"));
    assert!(detect_hidden_watermark("abc\u{2060}\u{2060}"));
    assert!(detect_hidden_watermark("a\u{fe00}\u{fe01}b"));
    assert!(detect_hidden_watermark("abc\u{2800}\u{2800}def"));
}

#[test]
fn antispr_deletes_watermarked_group_message_only_when_enabled() {
    let mut c = caller();
    c.body = format!("Halo{}", spr_watermark("Oktz. Rewrite Rust"));
    let enabled = GroupSettings {
        antispr: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antispr, &c, &enabled, &env()),
        GateOutcome::Decide(Decision::DeleteAndStop)
    );
    assert_eq!(
        run_one(gate_antispr, &c, &GroupSettings::default(), &env()),
        GateOutcome::Pass
    );
}

#[test]
fn antispr_deletes_structural_targeted_payload_without_watermark() {
    let mut c = caller();
    c.body = "pesan biasa".into();
    c.is_group_targeted = true;
    let s = GroupSettings {
        antispr: Some("on".into()),
        ..Default::default()
    };
    assert_eq!(
        run_one(gate_antispr, &c, &s, &env()),
        GateOutcome::Decide(Decision::DeleteAndStop)
    );
}

#[test]
fn antispr_skips_owner_bot_and_non_admin_bot() {
    let s = GroupSettings {
        antispr: Some("on".into()),
        ..Default::default()
    };
    let mut c = caller();
    c.is_group_targeted = true;
    c.is_owner = true;
    assert_eq!(run_one(gate_antispr, &c, &s, &env()), GateOutcome::Pass);
    c.is_owner = false;
    c.from_me = true;
    assert_eq!(run_one(gate_antispr, &c, &s, &env()), GateOutcome::Pass);
    c.from_me = false;
    let mut e = env();
    e.bot_admin = false;
    e.participants.retain(|p| p.id != BOT);
    assert_eq!(run_one(gate_antispr, &c, &s, &e), GateOutcome::Pass);
}
