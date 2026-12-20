use super::helpers::{
    gp_msg, is_admin_check, is_bot_admin_check, is_muted_member, is_same_participant, sender_tag,
};
use super::types::{Decision, GateInput, GateOutcome, GroupCaller, Slowmode};

/// Kick senders whose message metadata matches the bot heuristic:
/// message ID, participant device, and push name (score >= 5).
///
/// Sinyal konten pesan yang belum tersedia di `GroupCaller` dilewati; bot yang
/// hanya terdeteksi lewat sinyal tersebut akan lolos.
pub(super) fn gate_antibot(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if c.is_owner || c.is_admin {
        return GateOutcome::Pass;
    }
    if !input.settings.antibot {
        return GateOutcome::Pass;
    }
    if !analyze_bot_message(c).is_bot {
        return GateOutcome::Pass;
    }
    if c.from_me || is_same_participant(&c.sender, &input.env.bot_number) {
        return GateOutcome::Pass;
    }
    if !input.env.metadata_available {
        return GateOutcome::Pass;
    }
    if !is_bot_admin_check(input.env) {
        return GateOutcome::Pass;
    }
    if is_admin_check(&input.env.participants, c.participant.as_deref(), &c.sender) {
        return GateOutcome::Pass;
    }
    let text = gp_msg(
        &input.env.lang,
        oktz_core::i18n::keys::router::GP_ANTIBOT,
        &[("user", &sender_tag(&c.sender))],
    );
    GateOutcome::Decide(Decision::KickAndReply(text))
}

struct BotAnalysis {
    is_bot: bool,
}

fn analyze_bot_message(c: &GroupCaller) -> BotAnalysis {
    let id = c.message_id.trim();
    if id.is_empty() {
        return BotAnalysis { is_bot: false };
    }
    if id.starts_with("WAMID.") || id.starts_with("false_") || id.starts_with("true_") {
        return BotAnalysis { is_bot: false };
    }
    let mut score: u32 = 0;
    let upper = id.to_ascii_uppercase();
    if upper.starts_with("BAE5")
        || upper.starts_with("B24E")
        || upper.starts_with("94DD")
        || upper.starts_with("B1E")
    {
        score += 5;
    } else if upper.starts_with("3EB0") && upper.len() == 22 {
        score += 4;
    } else if id.chars().all(|ch| ch.is_ascii_hexdigit()) && (28..=40).contains(&id.len()) {
        score += 2;
    } else if id.len() == 16 {
        score += 3;
    } else if id.len() < 20 && !id.contains('-') {
        score += 2;
    }
    if id.chars().any(|ch| ch.is_ascii_lowercase()) && !id.starts_with("3EB0") && !id.contains('-')
    {
        score += 4;
    }
    if ![16, 20, 22, 32].contains(&id.len()) && !id.contains('-') {
        score += 3;
    }
    // Device suffix `:NN@` on the participant JID.
    if let Some(part) = c.participant.as_deref()
        && let Some(at) = part.find(':')
        && part[at + 1..].starts_with(|ch: char| ch.is_ascii_digit())
        && let Some(device) = part[at + 1..]
            .split('@')
            .next()
            .and_then(|d| d.parse::<u32>().ok())
        && device > 20
    {
        score += 2;
    }
    let push = c.push_name.trim().to_lowercase();
    if push.is_empty() || push == "unknown" || push == "undefined" || push == "null" {
        score += 1;
    } else if ["bot", "system", "admin", "owner", "host", "panel"]
        .iter()
        .any(|w| push.contains(w))
    {
        score += 2;
    }
    BotAnalysis { is_bot: score >= 5 }
}

/// Stop muted chats. Deletes the message when the bot is an admin; never
/// replies. Admins and owners are exempt.
pub(super) fn gate_mute(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if c.is_admin || c.is_owner {
        return GateOutcome::Pass;
    }
    if !input.settings.mute {
        return GateOutcome::Pass;
    }
    GateOutcome::Decide(if c.is_bot_admin {
        Decision::DeleteAndStop
    } else {
        Decision::Stop
    })
}

/// Stop messages from muted members. Admins and owners are exempt.
pub(super) fn gate_muted_member(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if c.is_admin || c.is_owner {
        return GateOutcome::Pass;
    }
    if input.settings.muted_members.is_empty() {
        return GateOutcome::Pass;
    }
    if !is_muted_member(&input.settings.muted_members, &c.sender) {
        return GateOutcome::Pass;
    }
    GateOutcome::Decide(if c.is_bot_admin {
        Decision::DeleteAndStop
    } else {
        Decision::Stop
    })
}

/// Stop group activity when muted. Admins, owners, and partners are exempt.
/// Does not delete messages.
pub(super) fn gate_mutegc(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if c.is_admin || c.is_owner || c.is_partner {
        return GateOutcome::Pass;
    }
    if !input.settings.mutegc {
        return GateOutcome::Pass;
    }
    GateOutcome::Decide(Decision::Stop)
}

/// Enforce slowmode. When too fast, `onlycommand` stops silently without
/// deleting; other modes delete and stop. Exempt: admins and owners.
pub(super) fn gate_slowmode(input: &GateInput<'_>) -> GateOutcome {
    match eval_slowmode(input) {
        SlowVerdict::Pass => GateOutcome::Pass,
        SlowVerdict::Stop => GateOutcome::Decide(Decision::Stop),
        SlowVerdict::Delete => GateOutcome::Decide(Decision::DeleteAndStop),
    }
}

/// Slowmode evaluation result shared by the gate and timestamp-recording
/// decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlowVerdict {
    Pass,
    Stop,
    Delete,
}

fn eval_slowmode(input: &GateInput<'_>) -> SlowVerdict {
    let c = input.caller;
    if c.is_admin || c.is_owner {
        return SlowVerdict::Pass;
    }
    let Some(sm) = input.settings.slowmode.as_ref() else {
        return SlowVerdict::Pass;
    };
    if !sm.enabled {
        return SlowVerdict::Pass;
    }
    let mode = slowmode_mode(sm);
    if mode == "onlycommand" && !c.is_command {
        return SlowVerdict::Pass;
    }
    if !slowmode_is_too_fast(input, sm) {
        return SlowVerdict::Pass;
    }
    if mode == "onlycommand" {
        SlowVerdict::Stop
    } else {
        SlowVerdict::Delete
    }
}

fn slowmode_mode(sm: &Slowmode) -> &str {
    sm.mode
        .as_deref()
        .filter(|mode| !mode.is_empty())
        .unwrap_or("all")
}

fn slowmode_delay_ms(sm: &Slowmode) -> u64 {
    sm.delay_secs
        .filter(|delay| *delay > 0)
        .unwrap_or(30)
        .saturating_mul(1000)
}

fn slowmode_is_too_fast(input: &GateInput<'_>, sm: &Slowmode) -> bool {
    let elapsed_ms = i128::from(input.env.now_ms).saturating_sub(i128::from(input.last_message_ms));
    elapsed_ms < i128::from(slowmode_delay_ms(sm))
}

/// `true` kalau slowmode aktif untuk pesan ini DAN waktunya sudah cukup —
/// artinya caller harus menyimpan `now_ms` untuk `chat_sender`.
pub(super) fn slowmode_records_timestamp(input: &GateInput<'_>) -> bool {
    let c = input.caller;
    let Some(sm) = input.settings.slowmode.as_ref() else {
        return false;
    };
    if !sm.enabled {
        return false;
    }
    if slowmode_mode(sm) == "onlycommand" && !c.is_command {
        return false;
    }
    if c.is_admin || c.is_owner {
        return false;
    }
    !slowmode_is_too_fast(input, sm)
}
