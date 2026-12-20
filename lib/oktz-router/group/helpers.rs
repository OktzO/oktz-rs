use super::types::{GateEnv, GateInput, Participant};

/// Shared self-skip for message-protection gates: never act on the bot owner,
/// messages from this session, or the bot itself (matched by number or LID).
pub(super) fn gate_self_skip(input: &GateInput<'_>, cek_self_mode: bool) -> bool {
    let c = input.caller;
    if c.is_owner || c.from_me {
        return true;
    }
    if cek_self_mode && input.env.self_mode {
        return true;
    }
    if is_same_participant(
        c.participant.as_deref().unwrap_or(&c.sender),
        &input.env.bot_number,
    ) {
        return true;
    }
    if let Some(lid) = &input.env.bot_lid
        && is_same_participant(c.participant.as_deref().unwrap_or(""), lid)
    {
        return true;
    }
    false
}

/// Fill a localized gate template with placeholders `{user}`, `{rule}`, `{type}`.
pub(super) fn gp_msg(lang: &str, key: &'static str, vars: &[(&str, &str)]) -> String {
    oktz_core::i18n::fill(&oktz_core::i18n::text(lang, key), vars)
}

/// Sender local part before `@`.
pub(super) fn sender_tag(sender: &str) -> String {
    sender.split('@').next().unwrap_or(sender).to_string()
}

// ---------------------------------------------------------------------------
// Admin and participant matching helpers
// ---------------------------------------------------------------------------

/// Digits-only representation of a JID.
fn digits(value: &str) -> String {
    value.chars().filter(char::is_ascii_digit).collect()
}

/// Match numbers exactly first, then by suffix only when both sides have at
/// least 8 digits. Without the length guard, a short number could match everyone.
pub(super) fn num_hit(candidate_nums: &[String], num: &str) -> bool {
    if num.is_empty() {
        return false;
    }
    if candidate_nums.iter().any(|n| n == num) {
        return true;
    }
    if num.len() < 8 {
        return false;
    }
    candidate_nums
        .iter()
        .filter(|n| n.len() >= 8)
        .any(|n| n.ends_with(num) || num.ends_with(n.as_str()))
}

/// Numeric identities carried by a participant (JID, LID, phone number).
fn participant_nums(p: &Participant) -> Vec<String> {
    let mut nums: Vec<String> = Vec::new();
    let mut add = |v: &str| {
        let d = digits(v);
        if !d.is_empty() && !nums.contains(&d) {
            nums.push(d);
        }
    };
    add(&p.id);
    add(&p.lid);
    add(&p.phone_number);
    nums
}

/// Returns true when any sender candidate matches an admin participant.
/// Public so the pipeline derives `is_admin` from the same roster logic.
pub fn sender_is_admin(participants: &[Participant], candidates: &[&str]) -> bool {
    let sender_nums: Vec<String> = candidates
        .iter()
        .map(|c| digits(c))
        .filter(|d| !d.is_empty())
        .collect();
    if sender_nums.is_empty() {
        return false;
    }
    participants.iter().any(|p| {
        p.admin && {
            let nums = participant_nums(p);
            sender_nums.iter().any(|sn| num_hit(&nums, sn))
        }
    })
}

/// Returns true when any bot identity matches an admin participant.
/// Public so the pipeline shares bot-admin logic with gates.
pub fn bot_is_admin(participants: &[Participant], bot_jids: &[String]) -> bool {
    let bot_nums: Vec<String> = bot_jids
        .iter()
        .map(|c| digits(c))
        .filter(|d| !d.is_empty())
        .collect();
    if bot_nums.is_empty() {
        return false;
    }
    participants.iter().any(|p| {
        p.admin && {
            let nums = participant_nums(p);
            bot_nums.iter().any(|bn| num_hit(&nums, bn))
        }
    })
}

/// Admin check with candidates `[participant, sender]`.
pub(super) fn is_admin_check(
    participants: &[Participant],
    participant: Option<&str>,
    sender: &str,
) -> bool {
    let candidates: Vec<&str> = participant
        .into_iter()
        .chain(std::iter::once(sender))
        .collect();
    sender_is_admin(participants, &candidates)
}

/// Env-based bot-admin check using phone number and optional LID.
pub(super) fn is_bot_admin_check(env: &GateEnv) -> bool {
    if env.bot_admin {
        return true;
    }
    let mut bot_jids: Vec<String> = vec![env.bot_number.clone()];
    if let Some(lid) = &env.bot_lid {
        bot_jids.push(lid.clone());
    }
    bot_is_admin(&env.participants, &bot_jids)
}

/// Normalize a JID for comparison by removing the `:device` suffix from
/// `@s.whatsapp.net` JIDs.
pub(super) fn normalize_comparable_jid(jid: &str) -> String {
    let value = jid.trim();
    if value.is_empty() {
        return String::new();
    }
    if value.contains(':') && value.ends_with("@s.whatsapp.net") {
        return format!(
            "{}@s.whatsapp.net",
            value.split(':').next().unwrap_or(value)
        );
    }
    value.to_string()
}

/// Compare two participant identifiers, normalizing device suffixes and
/// matching by digits when both sides have numeric identity.
pub(super) fn is_same_participant(left: &str, right: &str) -> bool {
    let l = normalize_comparable_jid(left);
    let r = normalize_comparable_jid(right);
    if l.is_empty() || r.is_empty() {
        return false;
    }
    if l == r {
        return true;
    }
    let (ln, rn) = (digits(&l), digits(&r));
    if ln.is_empty() || rn.is_empty() {
        return false;
    }
    ln == rn || ln.ends_with(&rn) || rn.ends_with(&ln)
}

/// Match a muted-member entry by exact number or suffix, including stored LID
/// identifiers. Empty identifiers never match.
pub(super) fn is_muted_member(muted: &[String], sender: &str) -> bool {
    let strip = |v: &str| v.split('@').next().unwrap_or(v).to_string();
    let sender_number = strip(sender);
    if sender_number.is_empty() {
        return false;
    }
    muted.iter().any(|jid| {
        let candidate = strip(jid);
        !candidate.is_empty()
            && (candidate == sender_number
                || candidate.ends_with(&sender_number)
                || sender_number.ends_with(&candidate))
    })
}

/// Normalize a protection action. `"kick"` kicks; `"remove"` and `"delete"`
/// both mean remove. Missing or unknown values fall back to `"remove"`.
pub(super) fn normalize_protection_mode(mode: Option<&str>) -> &'static str {
    let Some(value) = mode else {
        return "remove";
    };
    match value.to_ascii_lowercase().as_str() {
        "kick" => "kick",
        "remove" | "delete" => "remove",
        _ => "remove",
    }
}
