use super::*;

pub(super) const REAKSI_PROSES: &str = "🕛";
pub(super) const REAKSI_SELESAI: &str = "✅️";
pub(super) const REAKSI_LIMIT: &str = "⏱️";

impl Pipeline {
    pub(super) async fn kirim_reaksi_status(&self, chat: &str, key: &wa::MessageKey, emoji: &str) {
        if !self.ban.may_send(chat, Instant::now()) {
            tracing::warn!(
                emoji = %emoji,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_REACT_THROTTLED)
            );
            return;
        }
        if let Err(e) = self.sender.react(chat, key, emoji).await {
            tracing::warn!(
                error = %e,
                emoji = %emoji,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_REACT_FAILED)
            );
        }
    }
}

pub(super) fn buang_reaksi(reply: Reply) -> Reply {
    match reply {
        Reply::Reaction { reply, .. } => buang_reaksi(*reply),
        Reply::Mutate { reply, mutations } => Reply::Mutate {
            reply: Box::new(buang_reaksi(*reply)),
            mutations,
        },
        Reply::Sequence(list) => Reply::sequence(list.into_iter().map(buang_reaksi).collect()),
        other => other,
    }
}
