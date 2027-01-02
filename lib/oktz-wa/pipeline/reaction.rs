use super::*;

pub(super) const REAKSI_PROSES: &str = "🕛";
pub(super) const REAKSI_SELESAI: &str = "✅️";
pub(super) const REAKSI_LIMIT: &str = "⏱️";

/// React-to-trigger: emoji reaksi → command plugin yang dijalankan seolah
/// pereaksi mengetik command itu sambil me-reply pesan target. Tambah
/// pasangan di sini untuk trigger baru; permission/cooldown/energi tetap
/// milik plugin tujuan lewat router, bukan jalur khusus.
const REACT_TRIGGER: &[(&str, &str)] = &[("🗑", "delete"), ("👙", "kick")];

pub(super) struct ReactTrigger {
    pub(super) command: &'static str,
    pub(super) quoted: QuotedMessage,
}

/// Dua nomor/JID orang yang sama, dari bagian user-nya saja.
pub(super) fn sama_nomor(a: &str, b: &str) -> bool {
    let user = |s: &str| {
        s.split('@')
            .next()
            .unwrap_or(s)
            .split(':')
            .next()
            .unwrap_or(s)
            .to_string()
    };
    let (a, b) = (user(a), user(b));
    !a.is_empty() && a == b
}

/// Claim trigger lintas pipeline (bot utama + jadibot satu proses): reaksi
/// yang sama terlihat semua pipeline, hanya satu yang boleh dispatch.
/// Sekalian meredam toggle cabut-pasang reaksi yang sama jadi spam teks
/// penolakan plugin. TTL pendek supaya retry sah tetap bisa.
static KLAIM_REACT: std::sync::LazyLock<Mutex<HashMap<String, i64>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
const KLAIM_REACT_TTL_MS: i64 = 30_000;

pub(super) fn klaim_react_trigger(key: &str, now_ms: i64) -> bool {
    let mut map = KLAIM_REACT.lock().unwrap_or_else(|e| e.into_inner());
    if map.len() >= 1024 {
        map.retain(|_, t| now_ms - *t < KLAIM_REACT_TTL_MS);
    }
    if map
        .get(key)
        .is_some_and(|t| now_ms - *t < KLAIM_REACT_TTL_MS)
    {
        return false;
    }
    map.insert(key.to_string(), now_ms);
    true
}

/// Kenali reaksi pemicu pada pesan inbound grup.
///
/// `text` kosong = reaksi dicabut, bukan trigger. Emoji dinormalisasi dari
/// variation selector (`🗑️` U+1F5D1 U+FE0F vs `🗑` U+1F5D1) karena klien
/// WA tidak konsisten mengirimkannya. Target diambil dari
/// `reactionMessage.key`: `id` pesan, `participant` penulisnya di grup,
/// `from_me` bila pesan target dari bot sendiri.
pub(super) fn react_trigger(m: &InboundMessage, bot_jids: &[String]) -> Option<ReactTrigger> {
    // `is_group` juga true untuk status@broadcast; trigger hanya grup asli.
    if !m.info.source.is_group || !m.info.source.chat.to_string().ends_with("@g.us") {
        return None;
    }
    let reaksi = m.message.get_base_message().reaction_message.as_option()?;
    let emoji: String = reaksi
        .text
        .as_deref()?
        .trim()
        .chars()
        .filter(|c| *c != '\u{fe0f}')
        .collect();
    let command = REACT_TRIGGER
        .iter()
        .find(|(e, _)| *e == emoji)
        .map(|(_, c)| *c)?;
    let key = reaksi.key.as_option()?;
    let chat = m.info.source.chat.to_string();
    if key
        .remote_jid
        .as_deref()
        .is_some_and(|r| !r.is_empty() && r != chat)
    {
        return None;
    }
    let id = key.id.clone().filter(|i| !i.is_empty())?;
    let from_me = key.from_me.unwrap_or(false);
    let sender = match key.participant.clone().filter(|p| !p.is_empty()) {
        Some(p) => p,
        // Pesan bot sendiri di grup kadang tanpa participant; penulisnya bot.
        None if from_me => bot_jids.first()?.clone(),
        None => return None,
    };
    Some(ReactTrigger {
        command,
        quoted: QuotedMessage {
            id,
            // `key.from_me` dari sudut PEREAKSI (target pesan dia sendiri),
            // bukan bot. Plugin delete membaca `from_me` sebagai "pesan
            // bot" untuk memilih revoke Sender vs Admin; menyalinnya mentah
            // membuat react ke pesan sendiri dikirim sebagai revoke Sender
            // oleh bot yang bukan pengirimnya dan diabaikan server.
            // `sama_nomor`, bukan string persis: participant bisa membawa
            // suffix device (`123:16@lid`) sementara JID bot tidak.
            from_me: bot_jids.iter().any(|b| sama_nomor(b, &sender)),
            sender,
            chat,
            text: String::new(),
            kind: QuotedKind::Other("reactionTarget".into()),
            mimetype: None,
            file_name: None,
            timestamp: 0,
        },
    })
}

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
