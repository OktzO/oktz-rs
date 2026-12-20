//! Group-protection gate chain.
//!
//! Gates run only for group messages that are not newsletters. Each gate
//! returns a [`GateOutcome`]; the first gate that returns a decision ends the
//! chain, so gate order is part of the behavior.
//!
//! [`GroupGuard`] provides the sequential runner, while [`default_gate_chain`]
//! defines the ordered default gates. All inputs (participant roster, settings,
//! message flags) are plain values supplied by the caller; this module does
//! no I/O.

mod antispr;
mod custom;
mod detection;
mod helpers;
mod links;
mod media;
mod mini_regex;
mod moderation;
mod runner;
mod scanners;
mod status;
mod text;
mod types;

pub use antispr::detect_hidden_watermark;
pub use custom::{
    CUSTOM_MATCH_BUDGET_MS, CUSTOM_MAX_PATTERN_LEN, CUSTOM_MAX_RULES, CUSTOM_MAX_SUBJECT_LEN,
    CUSTOM_MAX_UNBOUNDED_QUANTIFIERS, analyze_custom_pattern, match_custom_rule,
};
pub use detection::{DetectResult, detect_judol, detect_phishing};
pub use helpers::{bot_is_admin, sender_is_admin};
pub use mini_regex::MiniRegex;
pub use runner::{Gate, GroupGuard, default_gate_chain};
pub use types::{
    CustomRule, Decision, GateEnv, GateInput, GateOutcome, GroupCaller, GroupSettings, Participant,
    Slowmode,
};

#[cfg(test)]
pub const NOT_ADMIN: &str = "⚠ Bot bukan admin, tidak bisa menghapus pesan.";
#[cfg(test)]
pub const ANTILINK: &str = "⚠ *Antilink* — @%user% mengirim link.\nPesan dihapus.";
#[cfg(test)]
pub const ANTILINK_KICK: &str = "⚠ *Antilink* — @%user% di-kick karena mengirim link.";
#[cfg(test)]
pub const ANTILINK_GC: &str = "⚠ *Antilink WA* — @%user% mengirim link WA.\nPesan dihapus.";
#[cfg(test)]
pub const ANTILINK_GC_KICK: &str = "⚠ *Antilink WA* — @%user% di-kick karena mengirim link WA.";
#[cfg(test)]
pub const ANTILINK_ALL: &str = "⚠ *Antilink* — @%user% mengirim link.\nPesan dihapus.";
#[cfg(test)]
pub const ANTILINK_ALL_KICK: &str = "⚠ *Antilink* — @%user% di-kick karena mengirim link.";
#[cfg(test)]
pub const ANTIHIDETAG: &str = "⚠ *AntiHidetag* — Hidetag dari @%user% dihapus.";
#[cfg(test)]
pub const ANTIDOCUMENT: &str = "⚠ *AntiDocument* — Dokumen dari @%user% dihapus.";
#[cfg(test)]
pub const ANTIMEDIA: &str = "⚠ *AntiMedia* — Media dari @%user% dihapus.";
#[cfg(test)]
pub const ANTISTICKER: &str = "⚠ *AntiSticker* — Sticker dari @%user% dihapus.";
#[cfg(test)]
pub const ANTIBOT: &str = "🤖 *AntiBot* — @%user% terdeteksi sebagai bot dan di-kick.";
#[cfg(test)]
pub const ANTIJUDOL: &str =
    "⚠ *AntiJudol* — @%user% terdeteksi kirim konten judol.\nPesan dihapus.";
#[cfg(test)]
pub const ANTIJUDOL_KICK: &str = "⚠ *AntiJudol* — @%user% di-kick karena kirim konten judol.";
#[cfg(test)]
pub const ANTIPHISING: &str =
    "⚠ *AntiPhising* — @%user% terdeteksi kirim konten phising.\nPesan dihapus.";
#[cfg(test)]
pub const ANTIPHISING_KICK: &str = "⚠ *AntiPhising* — @%user% di-kick karena kirim konten phising.";
#[cfg(test)]
pub const ANTICUSTOM: &str =
    "⚠ *AntiCustom* — @%user% melanggar rule custom *%rule%*.\nPesan dihapus.";
#[cfg(test)]
pub const ANTICUSTOM_KICK: &str =
    "⚠ *AntiCustom* — @%user% di-kick karena melanggar rule custom *%rule%*.";
#[cfg(test)]
pub const ANTISWGC: &str = "⚠ *AntiSWGC* — SW group type *%type%* dari @%user% dihapus.";
#[cfg(test)]
pub const ANTITAGSW: &str = "⚠ *AntiTagSW* — Tag status dari @%user% dihapus.";

#[cfg(test)]
mod tests;
