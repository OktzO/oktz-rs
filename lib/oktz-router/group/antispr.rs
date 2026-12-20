use super::helpers::{gate_self_skip, is_bot_admin_check};
use super::types::{Decision, GateInput, GateOutcome};

/// Detect invisible Unicode watermark/steganography commonly used by SPR
/// senders. Legitimate contextual joiners (emoji ZWJ, Persian/Arabic ZWNJ)
/// are left alone; clusters and non-contextual invisible controls are flagged.
pub fn detect_hidden_watermark(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let is_zero_width = |c: char| {
        matches!(
            c,
            '\u{200B}'
                | '\u{200C}'
                | '\u{200D}'
                | '\u{2060}'
                | '\u{FEFF}'
                | '\u{180E}'
                | '\u{034F}'
                | '\u{00AD}'
                | '\u{2061}'..='\u{2064}'
        )
    };
    let is_variation_selector =
        |c: char| matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}');
    let is_blank_filler = |c: char| {
        matches!(
            c,
            '\u{2800}' | '\u{3164}' | '\u{FFA0}' | '\u{115F}' | '\u{1160}'
        )
    };
    let mut zero_run = 0usize;
    let mut vs_run = 0usize;
    let mut blank_run = 0usize;
    let mut supplemental_vs = 0usize;
    let mut mark_count = 0usize;
    let mut emoji_tag_sequence = false;
    let mut tag_buf = String::with_capacity(6);
    for (i, &c) in chars.iter().enumerate() {
        if matches!(c, '\u{E0020}'..='\u{E007F}') {
            if !emoji_tag_sequence {
                if i.checked_sub(1).and_then(|j| chars.get(j)).copied() != Some('\u{1F3F4}') {
                    return true;
                }
                emoji_tag_sequence = true;
                tag_buf.clear();
            }
            if c == '\u{E007F}' {
                if !matches!(tag_buf.as_str(), "gbeng" | "gbsct" | "gbwls") {
                    return true;
                }
                emoji_tag_sequence = false;
                tag_buf.clear();
            } else {
                if tag_buf.len() >= 6 {
                    return true;
                }
                let Some(ascii) = char::from_u32(c as u32 - 0xE0000) else {
                    return true;
                };
                tag_buf.push(ascii);
            }
            zero_run = 0;
            vs_run = 0;
            blank_run = 0;
            supplemental_vs = 0;
            mark_count = 0;
            continue;
        }
        if emoji_tag_sequence {
            return true;
        }
        if matches!(
            c,
            '\u{200B}'
                | '\u{2060}'
                | '\u{FEFF}'
                | '\u{180E}'
                | '\u{034F}'
                | '\u{2061}'..='\u{2064}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{E0000}'..='\u{E0001}'
        ) {
            return true;
        }
        if matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}') {
            mark_count += 1;
            if mark_count >= 2 {
                return true;
            }
            zero_run = 0;
            vs_run = 0;
            blank_run = 0;
            supplemental_vs = 0;
            continue;
        }
        if is_zero_width(c) {
            zero_run += 1;
            vs_run = 0;
            blank_run = 0;
            supplemental_vs = 0;
            mark_count = 0;
            if zero_run >= 2 {
                return true;
            }
            if matches!(c, '\u{200C}' | '\u{200D}') {
                let prev = i.checked_sub(1).and_then(|j| chars.get(j)).copied();
                let next = chars.get(i + 1).copied();
                let suspicious = |n: char| n.is_ascii_alphanumeric() || n.is_whitespace();
                if prev.is_some_and(suspicious) || next.is_some_and(suspicious) {
                    return true;
                }
            }
            continue;
        }
        if is_variation_selector(c) {
            vs_run += 1;
            zero_run = 0;
            blank_run = 0;
            mark_count = 0;
            if vs_run >= 2 {
                return true;
            }
            if matches!(c, '\u{E0100}'..='\u{E01EF}') {
                supplemental_vs += 1;
                if supplemental_vs >= 4 {
                    return true;
                }
            }
            continue;
        }
        if is_blank_filler(c) {
            blank_run += 1;
            zero_run = 0;
            vs_run = 0;
            supplemental_vs = 0;
            mark_count = 0;
            if blank_run >= 2 {
                return true;
            }
            continue;
        }
        zero_run = 0;
        vs_run = 0;
        blank_run = 0;
        supplemental_vs = 0;
        mark_count = 0;
    }
    if emoji_tag_sequence {
        return true;
    }
    false
}

/// Delete SPR/targeted payloads and messages carrying invisible text
/// watermarks. Silent when the bot is not a group admin; owner/bot are exempt.
pub(super) fn gate_antispr(input: &GateInput<'_>) -> GateOutcome {
    let c = input.caller;
    if input.settings.antispr.as_deref() != Some("on") {
        return GateOutcome::Pass;
    }
    if !c.is_group_targeted && !detect_hidden_watermark(&c.body) {
        return GateOutcome::Pass;
    }
    if gate_self_skip(input, false) {
        return GateOutcome::Pass;
    }
    if !input.env.metadata_available || !is_bot_admin_check(input.env) {
        return GateOutcome::Pass;
    }
    GateOutcome::Decide(Decision::DeleteAndStop)
}
