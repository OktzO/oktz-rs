use super::custom::match_custom_rule;
use super::detection::{detect_judol, detect_phishing};
use super::helpers::{
    gate_self_skip, gp_msg, is_admin_check, is_bot_admin_check, normalize_protection_mode,
    sender_tag,
};
use super::types::{Decision, GateInput, GateOutcome, GroupCaller};

/// Shared action for text-protection gates after a detector matches: self-skip
/// and admin exemption, reply not-admin when the bot lacks admin rights,
/// then normalize the mode and return delete/kick plus reply.
fn text_protection_action(
    input: &GateInput<'_>,
    mode_raw: Option<&str>,
    remove_text: String,
    kick_text: String,
) -> GateOutcome {
    let c = input.caller;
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
        return GateOutcome::Decide(Decision::Reply(gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_NOT_ADMIN,
            &[],
        )));
    }
    if normalize_protection_mode(mode_raw) == "kick" {
        GateOutcome::Decide(Decision::KickAndReplyFallback {
            kick: kick_text,
            fallback: remove_text,
        })
    } else {
        GateOutcome::Decide(Decision::DeleteAndReply(remove_text))
    }
}

/// Trimmed message body used by text-protection detectors.
fn protection_text(c: &GroupCaller) -> &str {
    c.body.trim()
}

/// Anti-gambling gate using [`detect_judol`] and localized replies.
pub(super) fn gate_anti_judol(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if input.settings.antijudol.as_deref() != Some("on") {
        return GateOutcome::Pass;
    }
    let text = protection_text(c);
    if !detect_judol(text).matched {
        return GateOutcome::Pass;
    }
    let sender_tag = sender_tag(&c.sender);
    text_protection_action(
        input,
        input.settings.antijudol_mode.as_deref(),
        gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_ANTIJUDOL,
            &[("user", &sender_tag)],
        ),
        gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_ANTIJUDOL_KICK,
            &[("user", &sender_tag)],
        ),
    )
}

/// Anti-phishing gate using [`detect_phishing`] and localized replies.
pub(super) fn gate_anti_phising(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if input.settings.antiphising.as_deref() != Some("on") {
        return GateOutcome::Pass;
    }
    let text = protection_text(c);
    if !detect_phishing(text).matched {
        return GateOutcome::Pass;
    }
    let sender_tag = sender_tag(&c.sender);
    text_protection_action(
        input,
        input.settings.antiphising_mode.as_deref(),
        gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_ANTIPHISING,
            &[("user", &sender_tag)],
        ),
        gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_ANTIPHISING_KICK,
            &[("user", &sender_tag)],
        ),
    )
}

/// Anti-custom gate using admin-defined rules matched by [`match_custom_rule`].
/// A non-empty rule action overrides the group's anticustom mode.
pub(super) fn gate_anti_custom(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if input.settings.anticustom.as_deref() != Some("on") {
        return GateOutcome::Pass;
    }
    let text = protection_text(c);
    let Some(rule) = match_custom_rule(text, &input.settings.anticustom_rules) else {
        return GateOutcome::Pass;
    };
    let mode_raw = match rule.action.as_deref() {
        Some(a) if !a.is_empty() => Some(a),
        _ => input.settings.anticustom_mode.as_deref(),
    };
    let rule_label = if !rule.name.is_empty() {
        rule.name.clone()
    } else if !rule.pattern.is_empty() {
        rule.pattern.clone()
    } else {
        "custom-rule".to_string()
    };
    let sender_tag = sender_tag(&c.sender);
    text_protection_action(
        input,
        mode_raw,
        gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_ANTICUSTOM,
            &[("user", &sender_tag), ("rule", &rule_label)],
        ),
        gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_ANTICUSTOM_KICK,
            &[("user", &sender_tag), ("rule", &rule_label)],
        ),
    )
}
