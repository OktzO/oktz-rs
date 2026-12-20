/// Caller flags read by the protection gates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupCaller {
    pub sender: String,
    /// Group participant JID; may differ from `sender` in LID addressing.
    pub participant: Option<String>,
    pub chat: String,
    pub is_group: bool,
    pub is_newsletter: bool,
    pub is_owner: bool,
    pub is_admin: bool,
    pub is_partner: bool,
    pub is_bot_admin: bool,
    pub from_me: bool,
    pub is_command: bool,
    pub is_document: bool,
    /// `imageMessage` on the wire.
    pub is_image: bool,
    /// `videoMessage` on the wire.
    pub is_video: bool,
    /// `videoMessage.gifPlayback`.
    pub is_gif: bool,
    /// `audioMessage` on the wire.
    pub is_audio: bool,
    /// `stickerMessage` on the wire.
    pub is_sticker: bool,
    /// Message ID used by the antibot heuristic.
    pub message_id: String,
    /// Sender push name used by the antibot heuristic.
    pub push_name: String,
    /// Content type used to identify document and sticker messages.
    pub message_type: String,
    /// SW-group message path, such as `"message.groupMentionedMessage"`,
    /// `"message.groupStatusMessageV2"`, or
    /// `"message.extendedTextMessage.contextInfo.groupMentions"`.
    ///
    /// `None` means the message is not an SW-group message. Callers detect
    /// this from SW-group wrappers and `contextInfo.groupMentions` without
    /// descending into a quoted message.
    ///
    /// `ponytail:` `groupStatusMessageV2Extension` is unavailable in waproto
    /// 0.7, so that path is not detected yet.
    pub sw_group_type: Option<String>,
    /// Message text body.
    pub body: String,
    /// Mentioned JIDs from the message context.
    pub mentioned_jid: Vec<String>,
    /// Number of group participants.
    pub participant_count: usize,
    /// Group message decrypted from a pairwise session payload addressed to
    /// this account (targeted/SPR copy), not ordinary sender-key content.
    pub is_group_targeted: bool,
}

/// Participant grup, seperlunya untuk cek admin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Participant {
    /// Participant JID.
    pub id: String,
    pub lid: String,
    pub phone_number: String,
    pub admin: bool,
}

/// Group protection settings.
///
/// String toggles are enabled only by the exact value `"on"`. Missing
/// protection mode defaults to `"remove"`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupSettings {
    pub antilink: Option<String>,
    pub antilink_mode: Option<String>,
    pub antilinkgc: Option<String>,
    pub antilinkgc_mode: Option<String>,
    pub antilinkall: Option<String>,
    pub antilinkall_mode: Option<String>,
    pub antijudol: Option<String>,
    /// Raw anti-judol action mode, normalized by the gate.
    pub antijudol_mode: Option<String>,
    pub antiphising: Option<String>,
    pub antiphising_mode: Option<String>,
    pub anticustom: Option<String>,
    pub anticustom_mode: Option<String>,
    /// Admin-defined custom rules.
    pub anticustom_rules: Vec<CustomRule>,
    pub antiswgc: Option<String>,
    pub antihidetag: Option<String>,
    /// Anti-tag-status toggle (`"on"`).
    pub antitagsw: Option<String>,
    /// Anti targeted group payload / invisible watermark toggle (`"on"`).
    pub antispr: Option<String>,
    /// Boolean toggle.
    pub antidocument: bool,
    /// Boolean toggles.
    pub antimedia: bool,
    pub antisticker: bool,
    pub antibot: bool,
    pub mute: bool,
    pub muted_members: Vec<String>,
    pub mutegc: bool,
    pub slowmode: Option<Slowmode>,
}

/// Per-group slowmode configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Slowmode {
    pub enabled: bool,
    /// Delay in seconds; `None` or zero uses the 30-second default.
    pub delay_secs: Option<u64>,
    /// `None` or empty means `"all"`; `"onlycommand"` checks commands only.
    pub mode: Option<String>,
}

/// One admin-defined AntiCustom rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomRule {
    pub name: String,
    pub pattern: String,
    /// `"regex"` selects regex matching; any other value matches by substring.
    pub rule_type: String,
    /// Optional action override (`"kick"`/`"remove"`/`"delete"`).
    pub action: Option<String>,
    /// Raw regex flags, sanitized before compilation.
    pub flags: Option<String>,
}

/// Environment data shared by gates in addition to caller and group settings.
#[derive(Debug, Clone, Default)]
pub struct GateEnv {
    /// Bot phone-number JID.
    pub bot_number: String,
    /// Bot LID, used as a second identity for bot-admin checks.
    pub bot_lid: Option<String>,
    /// Global self-mode setting.
    pub self_mode: bool,
    /// Whether group metadata was loaded successfully.
    ///
    /// Gates that need the roster are skipped silently when metadata is
    /// unavailable, rather than misreading an empty roster as "bot not admin".
    pub metadata_available: bool,
    /// Precomputed bot-admin flag from full participant identities. Gates use
    /// this first and fall back to [`Self::participants`] when false.
    pub bot_admin: bool,
    pub participants: Vec<Participant>,
    /// Current epoch time in milliseconds.
    pub now_ms: i64,
    /// Group language for gate replies.
    pub lang: String,
}

/// Result of one gate evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateOutcome {
    /// Gate did not trigger; continue to the next gate.
    Pass,
    /// Gate produced a decision; stop the chain.
    Decide(Decision),
    /// Gate performed an action but the chain continues.
    Continue,
}

/// Action the caller must execute for a triggered gate.
///
/// Delete/reply and kick/reply variants stay explicit so no side effect is
/// silently lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Lolos semua gate — pesan lanjut ke pipeline router.
    Allow,
    /// Berhenti; balas teks. Pesan TIDAK dihapus.
    Reply(String),
    /// Berhenti; hapus pesan; tanpa balasan.
    DeleteAndStop,
    /// Berhenti tanpa aksi sama sekali.
    Stop,
    /// Delete the message, then send the reply.
    DeleteAndReply(String),
    /// Kick the sender, then send the reply. If the kick fails, send nothing.
    KickAndReply(String),
    /// Kick the sender and send `kick`, or send `fallback` if the kick fails.
    KickAndReplyFallback {
        /// Teks mode-kick — dikirim kalau kick BERHASIL.
        kick: String,
        /// Teks mode-remove — dikirim kalau kick GAGAL.
        fallback: String,
    },
}

impl Decision {
    /// Teks balasan, kalau decision ini punya balasan.
    pub fn reply_text(&self) -> Option<&str> {
        match self {
            Self::Reply(t) | Self::DeleteAndReply(t) | Self::KickAndReply(t) => Some(t),
            Self::KickAndReplyFallback { kick, .. } => Some(kick),
            Self::Allow | Self::DeleteAndStop | Self::Stop => None,
        }
    }

    /// Reply text to send when a kick fails, or `None` to send nothing.
    pub fn kick_fallback(&self) -> Option<&str> {
        match self {
            Self::KickAndReplyFallback { fallback, .. } => Some(fallback),
            _ => None,
        }
    }
}

/// Input passed to each gate.
pub struct GateInput<'a> {
    pub caller: &'a GroupCaller,
    pub settings: &'a GroupSettings,
    pub env: &'a GateEnv,
    /// Last recorded message time for this chat/sender pair; zero if none.
    pub last_message_ms: i64,
}
