use super::helpers::{
    gp_msg, is_admin_check, is_bot_admin_check, is_same_participant, normalize_comparable_jid,
    sender_tag,
};
use super::types::{Decision, GateInput, GateOutcome};

/// Delete status-tag wrappers (`groupStatusMentionMessage`,
/// `statusMentionMessage`, `groupMentionedMessage`): a personal status
/// tagging this group. This is the narrow subset; [`gate_anti_swgc`] is the
/// superset (group statuses posted into the group plus these tags) and acts
/// on tags even when this gate is off. Regular hidetags are handled by
/// [`gate_hidetag`], so this gate runs before [`gate_anti_swgc`].
pub(super) fn gate_antitagsw(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if input.settings.antitagsw.as_deref() != Some("on") {
        return GateOutcome::Pass;
    }
    let Some(sw_type) = c.sw_group_type.as_deref() else {
        return GateOutcome::Pass;
    };
    if !matches!(
        sw_type,
        "message.groupStatusMentionMessage"
            | "message.statusMentionMessage"
            | "message.groupMentionedMessage"
    ) {
        return GateOutcome::Pass;
    }
    if c.from_me || c.is_owner {
        return GateOutcome::Pass;
    }
    let sender = normalize_comparable_jid(c.participant.as_deref().unwrap_or(&c.sender));
    if is_same_participant(&sender, &input.env.bot_number) {
        return GateOutcome::Pass;
    }
    if let Some(lid) = &input.env.bot_lid
        && is_same_participant(c.participant.as_deref().unwrap_or(""), lid)
    {
        return GateOutcome::Pass;
    }
    if !input.env.metadata_available {
        return GateOutcome::Pass;
    }
    if is_admin_check(&input.env.participants, Some(&sender), "") {
        return GateOutcome::Pass;
    }
    if !is_bot_admin_check(input.env) {
        return GateOutcome::Decide(Decision::Reply(gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_NOT_ADMIN,
            &[],
        )));
    }
    let tag_source = if sender.is_empty() {
        if input.env.bot_number.is_empty() {
            "Unknown".to_string()
        } else {
            input.env.bot_number.clone()
        }
    } else {
        sender
    };
    GateOutcome::Decide(Decision::DeleteAndReply(gp_msg(
        &input.env.lang,
        oktz_core::i18n::keys::router::GP_ANTITAGSW,
        &[("user", &sender_tag(&tag_source))],
    )))
}

/// Delete SW-group messages when the bot is an admin. Superset of
/// [`gate_antitagsw`]: group statuses posted into the group
/// (`groupStatusMessage`/`groupStatusMessageV2`, stanza `is_group_status`)
/// plus status tags (`groupStatusMentionMessage` and friends) plus
/// `contextInfo.groupMentions` — every `sw_group_type` the pipeline
/// classifies. Admins, the owner, and the bot itself are exempt.
pub(super) fn gate_anti_swgc(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if input.settings.antiswgc.as_deref() != Some("on") {
        return GateOutcome::Pass;
    }
    let Some(sw_type) = c.sw_group_type.as_deref() else {
        return GateOutcome::Pass;
    };
    // Participant is authoritative; fall back to the bot JID for from-me and
    // the chat JID otherwise.
    let fallback = if c.from_me {
        input.env.bot_number.clone()
    } else {
        c.chat.clone()
    };
    let sender = normalize_comparable_jid(c.participant.as_deref().unwrap_or(&fallback));
    if c.from_me || c.is_owner || is_same_participant(&sender, &input.env.bot_number) {
        return GateOutcome::Pass;
    }
    if let Some(lid) = &input.env.bot_lid
        && is_same_participant(c.participant.as_deref().unwrap_or(""), lid)
    {
        return GateOutcome::Pass;
    }
    if !input.env.metadata_available {
        return GateOutcome::Pass;
    }
    if is_admin_check(&input.env.participants, Some(&sender), "") {
        return GateOutcome::Pass;
    }
    if !is_bot_admin_check(input.env) {
        return GateOutcome::Decide(Decision::Reply(gp_msg(
            &input.env.lang,
            oktz_core::i18n::keys::router::GP_NOT_ADMIN,
            &[],
        )));
    }
    let tag_source = if sender.is_empty() {
        if input.env.bot_number.is_empty() {
            "Unknown".to_string()
        } else {
            input.env.bot_number.clone()
        }
    } else {
        sender
    };
    let text = gp_msg(
        &input.env.lang,
        oktz_core::i18n::keys::router::GP_ANTISWGC,
        &[("user", &sender_tag(&tag_source)), ("type", sw_type)],
    );
    GateOutcome::Decide(Decision::DeleteAndReply(text))
}

/// Delete hidetags that mention at least as many JIDs as there are group
/// participants. Silent when the bot is not an admin.
pub(super) fn gate_hidetag(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if input.settings.antihidetag.as_deref() != Some("on") {
        return GateOutcome::Pass;
    }
    if c.mentioned_jid.is_empty() {
        return GateOutcome::Pass;
    }
    if !input.env.metadata_available {
        return GateOutcome::Pass;
    }
    if c.mentioned_jid.len() < c.participant_count {
        return GateOutcome::Pass;
    }
    if c.is_admin || c.is_owner || c.from_me {
        return GateOutcome::Pass;
    }
    if !c.is_bot_admin {
        return GateOutcome::Pass;
    }

    let text = gp_msg(
        &input.env.lang,
        oktz_core::i18n::keys::router::GP_ANTIHIDETAG,
        &[("user", &sender_tag(&c.sender))],
    );
    GateOutcome::Decide(Decision::DeleteAndReply(text))
}
