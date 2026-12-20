use super::helpers::{gp_msg, sender_tag};
use super::types::{Decision, GateInput, GateOutcome};

/// Delete document messages. Admin, owner, and from-me exemptions apply even
/// when the toggle is off.
pub(super) fn gate_antidocument(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if c.is_admin || c.is_owner || c.from_me {
        return GateOutcome::Pass;
    }
    if !input.settings.antidocument {
        return GateOutcome::Pass;
    }
    let is_document = c.is_document
        || c.message_type == "documentMessage"
        || c.message_type == "documentWithCaptionMessage";
    if !is_document {
        return GateOutcome::Pass;
    }

    let text = gp_msg(
        &input.env.lang,
        oktz_core::i18n::keys::router::GP_ANTIDOCUMENT,
        &[("user", &sender_tag(&c.sender))],
    );
    GateOutcome::Decide(Decision::DeleteAndReply(text))
}

/// Delete image, video, GIF, audio, and document messages.
pub(super) fn gate_antimedia(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if c.is_admin || c.is_owner || c.from_me {
        return GateOutcome::Pass;
    }
    if !input.settings.antimedia {
        return GateOutcome::Pass;
    }
    if !(c.is_image || c.is_video || c.is_gif || c.is_audio || c.is_document) {
        return GateOutcome::Pass;
    }
    let text = gp_msg(
        &input.env.lang,
        oktz_core::i18n::keys::router::GP_ANTIMEDIA,
        &[("user", &sender_tag(&c.sender))],
    );
    GateOutcome::Decide(Decision::DeleteAndReply(text))
}

/// Delete sticker messages.
pub(super) fn gate_antisticker(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if c.is_admin || c.is_owner || c.from_me {
        return GateOutcome::Pass;
    }
    if !input.settings.antisticker {
        return GateOutcome::Pass;
    }
    if !(c.is_sticker || c.message_type == "stickerMessage") {
        return GateOutcome::Pass;
    }
    let text = gp_msg(
        &input.env.lang,
        oktz_core::i18n::keys::router::GP_ANTISTICKER,
        &[("user", &sender_tag(&c.sender))],
    );
    GateOutcome::Decide(Decision::DeleteAndReply(text))
}
