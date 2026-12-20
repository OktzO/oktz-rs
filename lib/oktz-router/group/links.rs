use super::helpers::{gate_self_skip, gp_msg, is_admin_check, is_bot_admin_check, sender_tag};
use super::scanners::{contains_any_link, contains_link, contains_wa_specific_link};
use super::types::{Decision, GateInput, GateOutcome};

/// Anti-link gate for general links.
pub(super) fn gate_antilink(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if input.settings.antilink.as_deref() != Some("on") {
        return GateOutcome::Pass;
    }
    if !contains_link(&c.body) {
        return GateOutcome::Pass;
    }
    if gate_self_skip(input, false) {
        return GateOutcome::Pass;
    }
    let sender_tag = sender_tag(&c.sender);
    if !input.env.metadata_available {
        return GateOutcome::Pass;
    }

    if is_admin_check(&input.env.participants, c.participant.as_deref(), &c.sender) {
        return GateOutcome::Pass;
    }
    if !is_bot_admin_check(input.env) {
        // Gate ini replying "bot bukan admin" — berbeda dari Gc/All yang diam.
        return GateOutcome::Decide(Decision::Reply(gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_NOT_ADMIN,
            &[],
        )));
    }

    let kicked = input.settings.antilink_mode.as_deref() == Some("kick");
    let text = if kicked {
        gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_ANTILINK_KICK,
            &[("user", &sender_tag)],
        )
    } else {
        gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_ANTILINK,
            &[("user", &sender_tag)],
        )
    };
    GateOutcome::Decide(if kicked {
        Decision::KickAndReply(text)
    } else {
        Decision::DeleteAndReply(text)
    })
}

/// Anti-link gate for WhatsApp-specific links. Silent when the bot is not an
/// admin.
pub(super) fn gate_antilink_gc(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if input.settings.antilinkgc.as_deref() != Some("on") {
        return GateOutcome::Pass;
    }
    if !contains_wa_specific_link(&c.body) {
        return GateOutcome::Pass;
    }

    let sender_tag = sender_tag(&c.sender);
    if gate_self_skip(input, true) {
        return GateOutcome::Pass;
    }

    if !input.env.metadata_available {
        return GateOutcome::Pass;
    }

    if is_admin_check(&input.env.participants, c.participant.as_deref(), &c.sender) {
        return GateOutcome::Pass;
    }
    if !is_bot_admin_check(input.env) {
        return GateOutcome::Pass;
    }

    let kicked = input.settings.antilinkgc_mode.as_deref() == Some("kick");
    let remove_text = gp_msg(
        &input.env.lang,
        oktz_core::i18n::keys::router::GP_ANTILINK_GC,
        &[("user", &sender_tag)],
    );
    let text = if kicked {
        gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_ANTILINK_GC_KICK,
            &[("user", &sender_tag)],
        )
    } else {
        remove_text.clone()
    };
    GateOutcome::Decide(if kicked {
        Decision::KickAndReplyFallback {
            kick: text,
            fallback: remove_text,
        }
    } else {
        Decision::DeleteAndReply(text)
    })
}

/// Anti-link gate for any link with an allowlisted TLD. Silent when the bot is
/// not an admin.
pub(super) fn gate_antilink_all(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if input.settings.antilinkall.as_deref() != Some("on") {
        return GateOutcome::Pass;
    }
    if !contains_any_link(&c.body) {
        return GateOutcome::Pass;
    }

    let sender_tag = sender_tag(&c.sender);
    if gate_self_skip(input, true) {
        return GateOutcome::Pass;
    }

    if !input.env.metadata_available {
        return GateOutcome::Pass;
    }

    if is_admin_check(&input.env.participants, c.participant.as_deref(), &c.sender) {
        return GateOutcome::Pass;
    }
    if !is_bot_admin_check(input.env) {
        return GateOutcome::Pass;
    }

    let kicked = input.settings.antilinkall_mode.as_deref() == Some("kick");
    let remove_text = gp_msg(
        &input.env.lang,
        oktz_core::i18n::keys::router::GP_ANTILINK_ALL,
        &[("user", &sender_tag)],
    );
    let text = if kicked {
        gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_ANTILINK_ALL_KICK,
            &[("user", &sender_tag)],
        )
    } else {
        remove_text.clone()
    };
    GateOutcome::Decide(if kicked {
        Decision::KickAndReplyFallback {
            kick: text,
            fallback: remove_text,
        }
    } else {
        Decision::DeleteAndReply(text)
    })
}
