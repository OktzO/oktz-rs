//! Ekstraksi pesan inbound.

use super::*;

/// `context_info` pertama yang ada di pesan. WA menaruhnya di variant yang
/// berbeda-beda; satu penjelajahuan dipakai untuk mention maupun quote supaya
/// keduanya tidak bisa melihat sumber berbeda untuk pesan yang sama.
pub(super) fn context_info_of(m: &wa::Message) -> Option<&wa::ContextInfo> {
    let b = m.get_base_message();
    [
        b.extended_text_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.image_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.video_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.document_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.audio_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.sticker_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.contact_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.location_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.buttons_response_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.list_response_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.template_button_reply_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.poll_creation_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.poll_creation_message_v2
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.poll_creation_message_v3
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.view_once_message
            .as_option()
            .and_then(|v| v.message.as_option())
            .and_then(context_info_of),
        b.ephemeral_message
            .as_option()
            .and_then(|v| v.message.as_option())
            .and_then(context_info_of),
    ]
    .into_iter()
    .flatten()
    .next()
}

/// Tipe SW yang benar-benar status grup (bukan notif tag): delete-nya wajib
/// membawa `<meta is_group_status="true"/>` selain `edit="8"` admin revoke.
pub(super) fn is_group_status_type(sw_type: &str) -> bool {
    matches!(
        sw_type,
        "message.groupStatusMessage" | "message.groupStatusMessageV2" | "meta.is_group_status"
    )
}

/// Satu lapis wrapper FutureProof/device-sent/edited → pesan dalamnya.
fn peel_wrapper(m: &wa::Message) -> Option<&wa::Message> {
    macro_rules! lapis {
        ($($field:ident),+ $(,)?) => {
            [$(
                (|m: &wa::Message| {
                    m.$field
                        .as_option()
                        .and_then(|w| w.message.as_option())
                }) as fn(&wa::Message) -> Option<&wa::Message>,
            )+]
        };
    }
    lapis!(
        device_sent_message,
        ephemeral_message,
        view_once_message,
        view_once_message_v2,
        view_once_message_v2_extension,
        document_with_caption_message,
        group_mentioned_message,
        bot_invoke_message,
        associated_child_message,
        poll_creation_option_image_message,
        event_cover_image,
        group_status_message,
        group_status_message_v2,
        group_status_mention_message,
        status_add_yours,
        status_mention_message,
        question_message,
        question_reply_message,
        spoiler_message,
        lottie_sticker_message,
        audio_sticker_message,
        limit_sharing_message,
        newsletter_admin_profile_message,
        newsletter_admin_profile_message_v2,
        poll_creation_message_v4,
        bot_forwarded_message,
        edited_message,
    )
    .into_iter()
    .find_map(|f| f(m))
}

/// Klasifikasi pesan SW di grup untuk gate antiswgc/antitagsw.
///
/// Wrapper status dicek di SETIAP lapis rantai wrapper, bukan di base
/// message: `get_base_message` melepas `group_status_message(_v2)` dan
/// `group_status_mention_message`, jadi mengeceknya di base tidak pernah
/// kena — itu sebab status grup murni lolos dari antiswgc. Pesan kutipan
/// (quoted) tidak dituruni. `is_group_status` adalah penanda stanza
/// (`<status>` di grup / `<meta is_group_status="true"/>`) untuk status
/// grup yang datang tanpa wrapper.
pub(super) fn sw_group_type_of(m: &wa::Message, is_group_status: bool) -> Option<String> {
    let mut cur = m;
    for _ in 0..16 {
        if cur.group_status_message_v2.as_option().is_some() {
            return Some("message.groupStatusMessageV2".to_string());
        }
        if cur.group_status_message.as_option().is_some() {
            return Some("message.groupStatusMessage".to_string());
        }
        if cur.group_status_mention_message.as_option().is_some() {
            return Some("message.groupStatusMentionMessage".to_string());
        }
        if cur.status_mention_message.as_option().is_some() {
            return Some("message.statusMentionMessage".to_string());
        }
        if cur.group_mentioned_message.as_option().is_some() {
            return Some("message.groupMentionedMessage".to_string());
        }
        match peel_wrapper(cur) {
            Some(inner) => cur = inner,
            None => break,
        }
    }
    if is_group_status {
        // Penanda stanza saja tidak cukup: addon ke status grup
        // (reaksi/protokol/poll-vote) bisa ikut membawa meta ini, dan
        // menghapus+memperingatkan pereaksi adalah false positive.
        // Meta-only hanya untuk konten status sungguhan.
        let b = m.get_base_message();
        let konten = !wire_type_of(m).is_empty()
            || b.location_message.as_option().is_some()
            || b.live_location_message.as_option().is_some()
            || b.contact_message.as_option().is_some()
            || b.contacts_array_message.as_option().is_some()
            || b.ptv_message.as_option().is_some();
        if konten {
            return Some("meta.is_group_status".to_string());
        }
    }
    let b = m.get_base_message();
    // Satu mention grup di `contextInfo` sudah cukup.
    let variants: [(&str, Option<&wa::ContextInfo>); 17] = [
        (
            "extendedTextMessage",
            b.extended_text_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "imageMessage",
            b.image_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "videoMessage",
            b.video_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "documentMessage",
            b.document_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "audioMessage",
            b.audio_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "stickerMessage",
            b.sticker_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "contactMessage",
            b.contact_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "locationMessage",
            b.location_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "buttonsResponseMessage",
            b.buttons_response_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "listResponseMessage",
            b.list_response_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "templateButtonReplyMessage",
            b.template_button_reply_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "pollCreationMessage",
            b.poll_creation_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "ptvMessage",
            b.ptv_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "liveLocationMessage",
            b.live_location_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "contactsArrayMessage",
            b.contacts_array_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "pollCreationMessageV3",
            b.poll_creation_message_v3
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "pollCreationMessageV2",
            b.poll_creation_message_v2
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
    ];
    for (nama, ci) in variants {
        if let Some(ci) = ci
            && !ci.group_mentions.is_empty()
        {
            return Some(format!("message.{nama}.contextInfo.groupMentions"));
        }
    }
    None
}

pub(super) fn mentioned_jids(m: &InboundMessage) -> Vec<String> {
    context_info_of(&m.message)
        .map(|c| c.mentioned_jid.clone())
        .unwrap_or_default()
}

/// `m.quoted` — pesan yang di-reply pengirim.
///
/// `from_me` berarti pesan yang dikutip dikirim oleh bot sendiri, bukan
/// `m.info.source.is_from_me` (itu from_me pesan pemicu). `participant` pesan
/// kutipan adalah penulis aslinya; bandingkan dengan JID bot (`pn`/`lid`) hasil
/// [`Pipeline::bot_jids`].
pub(super) fn quoted_of(m: &InboundMessage, bot_jids: &[String]) -> Option<QuotedMessage> {
    let ci = context_info_of(&m.message)?;
    let quoted = ci.quoted_message.as_option()?;
    let participant = ci.participant.clone();
    Some(QuotedMessage {
        id: ci.stanza_id.clone().unwrap_or_default(),
        sender: participant
            .clone()
            .unwrap_or_else(|| m.info.source.sender.to_string()),
        chat: m.info.source.chat.to_string(),
        text: quoted_body(quoted),
        kind: quoted_kind(quoted),
        mimetype: quoted_mimetype(quoted),
        file_name: quoted_file_name(quoted),
        from_me: participant
            .as_deref()
            .is_some_and(|p| bot_jids.iter().any(|b| b == p)),
        timestamp: 0,
    })
}

pub(super) fn quoted_kind(m: &wa::Message) -> QuotedKind {
    let b = m.get_base_message();
    if b.conversation.is_some() || b.extended_text_message.as_option().is_some() {
        if m.is_view_once() {
            QuotedKind::ViewOnceText
        } else {
            QuotedKind::Text
        }
    } else if b.image_message.as_option().is_some() {
        QuotedKind::Image
    } else if b.video_message.as_option().is_some() {
        QuotedKind::Video
    } else if b.audio_message.as_option().is_some() {
        QuotedKind::Audio
    } else if b.sticker_message.as_option().is_some() {
        QuotedKind::Sticker
    } else if b.document_message.as_option().is_some() {
        QuotedKind::Document
    } else if b.contact_message.as_option().is_some() {
        QuotedKind::Contact
    } else if b.location_message.as_option().is_some() {
        QuotedKind::Location
    } else if b.reaction_message.as_option().is_some() {
        QuotedKind::Reaction
    } else if b.poll_creation_message.as_option().is_some()
        || b.poll_creation_message_v2.as_option().is_some()
        || b.poll_creation_message_v3.as_option().is_some()
    {
        QuotedKind::Poll
    } else {
        QuotedKind::Other(wire_type_of(m).to_string())
    }
}

/// Body kutipan; string kosong bila tipe pesan tidak punya body.
pub(super) fn quoted_body(m: &wa::Message) -> String {
    extract_body(m).unwrap_or_default()
}

pub(super) fn quoted_mimetype(m: &wa::Message) -> Option<String> {
    let b = m.get_base_message();
    b.image_message
        .as_option()
        .and_then(|v| v.mimetype.clone())
        .or_else(|| b.video_message.as_option().and_then(|v| v.mimetype.clone()))
        .or_else(|| b.audio_message.as_option().and_then(|v| v.mimetype.clone()))
        .or_else(|| {
            b.sticker_message
                .as_option()
                .and_then(|v| v.mimetype.clone())
        })
        .or_else(|| {
            b.document_message
                .as_option()
                .and_then(|v| v.mimetype.clone())
        })
}

pub(super) fn quoted_file_name(m: &wa::Message) -> Option<String> {
    let b = m.get_base_message();
    b.document_message
        .as_option()
        .and_then(|v| v.file_name.clone())
}

pub(super) fn wire_type_of(m: &wa::Message) -> &'static str {
    use MessageKind as K;
    let b = m.get_base_message();
    let pick: Option<K> = if b.conversation.is_some() {
        Some(K::Conversation)
    } else if b.extended_text_message.as_option().is_some() {
        Some(K::ExtendedText)
    } else if b.image_message.as_option().is_some() {
        Some(K::Image)
    } else if b.video_message.as_option().is_some() {
        Some(K::Video)
    } else if b.audio_message.as_option().is_some() {
        return "audioMessage";
    } else if b.sticker_message.as_option().is_some() {
        return "stickerMessage";
    } else if b.document_message.as_option().is_some() {
        Some(K::Document)
    } else if b.buttons_response_message.as_option().is_some() {
        Some(K::ButtonsResponse)
    } else if b.list_response_message.as_option().is_some() {
        Some(K::ListResponse)
    } else if b.template_button_reply_message.as_option().is_some() {
        Some(K::TemplateButtonReply)
    } else if b.interactive_response_message.as_option().is_some() {
        Some(K::InteractiveResponse)
    } else if b.poll_creation_message.as_option().is_some() {
        Some(K::PollCreation)
    } else if b.poll_creation_message_v2.as_option().is_some() {
        Some(K::PollCreationV2)
    } else if b.poll_creation_message_v3.as_option().is_some() {
        Some(K::PollCreationV3)
    } else {
        None
    };

    if let Some(k) = pick {
        return k.wire_type();
    }
    // `messageContextInfo` + native-flow response → dipaksa jadi interactive
    // (`serialize.rs:111-120`).
    if b.message_context_info.as_option().is_some() && interactive_params_json(b).is_some() {
        return K::InteractiveResponse.wire_type();
    }
    ""
}

pub(super) fn interactive_params_json(m: &wa::Message) -> Option<String> {
    let ir = m
        .get_base_message()
        .interactive_response_message
        .as_option()?;
    match ir.interactive_response_message.as_ref()? {
        IrOneof::NativeFlowResponseMessage(nf) => nf.params_json.clone(),
        // oneof `#[non_exhaustive]` (waproto 0.8) — varian baru diabaikan.
        _ => None,
    }
}

/// Tipe chat untuk log/rail UI. Grup punya subjek; saluran (`@newsletter`) dan
/// status (`@broadcast`) bukan "pribadi" — keduanya chat tersendiri.
pub(super) fn tipe_chat_untuk(is_group: bool, chat: &str) -> ui::TipeChat {
    if is_group {
        ui::TipeChat::Group
    } else if chat.ends_with("@newsletter") {
        ui::TipeChat::Channel
    } else if chat.ends_with("@broadcast") {
        ui::TipeChat::Status
    } else {
        ui::TipeChat::Private
    }
}

/// Isi log pesan masuk: teks command apa adanya, sisanya cukup "NoCmd"
/// (pesan non-command bisa sangat panjang).
pub(super) fn isi_log(is_command: bool, body: &str) -> &str {
    if is_command { body } else { "NoCmd" }
}

/// Body pesan masuk; `None` bila tipe pesan tidak menghasilkan teks.
pub fn extract_body(m: &wa::Message) -> Option<String> {
    let wire = wire_type_of(m);
    if wire.is_empty() {
        return None;
    }
    let b = m.get_base_message();
    let params_json = interactive_params_json(b);
    let params = MessageParams {
        conversation: b.conversation.as_deref(),
        text: b
            .extended_text_message
            .as_option()
            .and_then(|e| e.text.as_deref()),
        caption: b
            .image_message
            .as_option()
            .and_then(|i| i.caption.as_deref())
            .or_else(|| {
                b.video_message
                    .as_option()
                    .and_then(|i| i.caption.as_deref())
            })
            .or_else(|| {
                b.document_message
                    .as_option()
                    .and_then(|i| i.caption.as_deref())
            }),
        selected_button_id: b
            .buttons_response_message
            .as_option()
            .and_then(|r| r.selected_button_id.as_deref()),
        selected_row_id: b
            .list_response_message
            .as_option()
            .and_then(|r| r.single_select_reply.as_option())
            .and_then(|s| s.selected_row_id.as_deref()),
        selected_id: b
            .template_button_reply_message
            .as_option()
            .and_then(|r| r.selected_id.as_deref()),
        params_json: params_json.as_deref(),
        name: b
            .poll_creation_message
            .as_option()
            .and_then(|p| p.name.as_deref())
            .or_else(|| {
                b.poll_creation_message_v2
                    .as_option()
                    .and_then(|p| p.name.as_deref())
            })
            .or_else(|| {
                b.poll_creation_message_v3
                    .as_option()
                    .and_then(|p| p.name.as_deref())
            }),
    };
    let kind = if wire == "messageContextInfo" {
        resolve_message_type(
            Some(wire),
            b.interactive_response_message.as_option().is_some(),
        )
        .as_deref()
        .map(MessageKind::from_wire_type)
        .unwrap_or(MessageKind::Other)
    } else {
        MessageKind::from_wire_type(wire)
    };
    let body = get_message_body(kind, &params);
    if body.is_empty() { None } else { Some(body) }
}

/// `MessageKey` untuk pesan inbound.
///
/// `MessageContext` adalah struct yang butuh `Arc<Client>`, sedangkan pipeline
/// hanya pegang `Arc<dyn MessageSender>` yang mungkin tidak punya Client sama
/// sekali (test, mode offline). Key di sini disusun tanpa Client; `participant`
/// hanya diisi untuk grup/status karena di sana saja WA membutuhkannya untuk
/// mengidentifikasi pengirim asli.
pub(super) fn message_key_of(m: &InboundMessage) -> wa::MessageKey {
    use whatsapp_rust::wacore_binary::JidExt;
    let needs_participant = m.info.source.is_group || m.info.source.chat.is_status_broadcast();
    let mut key = wa::MessageKey::default();
    key.remote_jid = Some(m.info.source.chat.to_string());
    key.from_me = Some(m.info.source.is_from_me);
    key.id = Some(m.info.id.as_str().to_string());
    key.participant = needs_participant.then(|| m.info.source.sender.to_string());
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_body_teks_kosong_dan_promosi_interactive() {
        assert_eq!(
            extract_body(&wa::Message::text("halo")),
            Some("halo".into())
        );
        let mut kosong = wa::Message::default();
        kosong.conversation = Some(String::new());
        assert_eq!(extract_body(&kosong), None);
        assert_eq!(extract_body(&wa::Message::default()), None);

        let mut m = wa::Message::default();
        m.message_context_info = MessageField::some(wa::MessageContextInfo::default());
        m.interactive_response_message = MessageField::some({
            let mut irm = wa::message::InteractiveResponseMessage::default();
            irm.interactive_response_message = Some(IrOneof::NativeFlowResponseMessage(Box::new(
                {
                    let mut nf = wa::message::interactive_response_message::NativeFlowResponseMessage::default();
                    nf.params_json = Some(r#"{"id":"btn_1"}"#.into());
                    nf
                },
            )));
            irm
        });
        assert_eq!(extract_body(&m), Some("btn_1".into()));
    }

    fn bungkus(
        inner: wa::Message,
        set: fn(&mut wa::Message, wa::message::FutureProofMessage),
    ) -> wa::Message {
        let mut fpm = wa::message::FutureProofMessage::default();
        fpm.message = MessageField::some(inner);
        let mut m = wa::Message::default();
        set(&mut m, fpm);
        m
    }

    fn sw_v2(inner: wa::Message) -> wa::Message {
        bungkus(inner, |m, w| {
            m.group_status_message_v2 = MessageField::some(w)
        })
    }

    #[test]
    fn sw_group_type_status_grup_di_lapis_luar_terdeteksi() {
        // Regresi akar antiswgc: wrapper di lapis luar dulu dicek di base
        // message, padahal get_base_message melepasnya, jadi tidak pernah kena.
        for inner in [
            wa::Message::text("halo"),
            {
                let mut m = wa::Message::default();
                m.image_message = MessageField::some(wa::message::ImageMessage::default());
                m
            },
            {
                let mut m = wa::Message::default();
                m.audio_message = MessageField::some(wa::message::AudioMessage::default());
                m
            },
            {
                let mut m = wa::Message::default();
                m.sticker_message = MessageField::some(wa::message::StickerMessage::default());
                m
            },
            {
                let mut m = wa::Message::default();
                m.poll_creation_message_v3 =
                    MessageField::some(wa::message::PollCreationMessage::default());
                m
            },
        ] {
            assert_eq!(
                sw_group_type_of(&sw_v2(inner), false).as_deref(),
                Some("message.groupStatusMessageV2")
            );
        }
        let v1 = bungkus(wa::Message::text("halo"), |m, w| {
            m.group_status_message = MessageField::some(w)
        });
        assert_eq!(
            sw_group_type_of(&v1, false).as_deref(),
            Some("message.groupStatusMessage")
        );
        assert!(is_group_status_type("message.groupStatusMessageV2"));
        assert!(is_group_status_type("message.groupStatusMessage"));
    }

    #[test]
    fn sw_group_type_wrapper_bertumpuk_dan_tagsw() {
        // ephemeral > groupStatusV2, viewOnce > groupStatusMention,
        // groupStatusV2 > ephemeral, deviceSent > statusMention.
        let m = bungkus(sw_v2(wa::Message::text("x")), |m, w| {
            m.ephemeral_message = MessageField::some(w)
        });
        assert_eq!(
            sw_group_type_of(&m, false).as_deref(),
            Some("message.groupStatusMessageV2")
        );
        let tag = bungkus(wa::Message::text("x"), |m, w| {
            m.group_status_mention_message = MessageField::some(w)
        });
        let m = bungkus(tag, |m, w| m.view_once_message = MessageField::some(w));
        assert_eq!(
            sw_group_type_of(&m, false).as_deref(),
            Some("message.groupStatusMentionMessage")
        );
        assert!(!is_group_status_type("message.groupStatusMentionMessage"));
        let m = sw_v2(bungkus(wa::Message::text("x"), |m, w| {
            m.ephemeral_message = MessageField::some(w)
        }));
        assert_eq!(
            sw_group_type_of(&m, false).as_deref(),
            Some("message.groupStatusMessageV2")
        );
        let m = {
            let mut dsm = wa::message::DeviceSentMessage::default();
            dsm.message = MessageField::some(bungkus(wa::Message::text("x"), |m, w| {
                m.status_mention_message = MessageField::some(w)
            }));
            let mut m = wa::Message::default();
            m.device_sent_message = MessageField::some(dsm);
            m
        };
        assert_eq!(
            sw_group_type_of(&m, false).as_deref(),
            Some("message.statusMentionMessage")
        );
        let m = bungkus(wa::Message::text("x"), |m, w| {
            m.group_mentioned_message = MessageField::some(w)
        });
        assert_eq!(
            sw_group_type_of(&m, false).as_deref(),
            Some("message.groupMentionedMessage")
        );
    }

    #[test]
    fn sw_group_type_penanda_stanza_tanpa_wrapper() {
        assert_eq!(
            sw_group_type_of(&wa::Message::text("halo"), true).as_deref(),
            Some("meta.is_group_status")
        );
        assert!(is_group_status_type("meta.is_group_status"));
        // Addon ke status grup (reaksi/protokol/poll-vote) yang stanzanya
        // membawa meta tidak boleh terklasifikasi status: bukan konten.
        let mut reaksi = wa::Message::default();
        reaksi.reaction_message = MessageField::some(wa::message::ReactionMessage::default());
        assert_eq!(sw_group_type_of(&reaksi, true), None);
        let mut protokol = wa::Message::default();
        protokol.protocol_message = MessageField::some(wa::message::ProtocolMessage::default());
        assert_eq!(sw_group_type_of(&protokol, true), None);
        let mut vote = wa::Message::default();
        vote.poll_update_message = MessageField::some(wa::message::PollUpdateMessage::default());
        assert_eq!(sw_group_type_of(&vote, true), None);
        assert_eq!(sw_group_type_of(&wa::Message::default(), true), None);
    }

    #[test]
    fn sw_group_type_pesan_biasa_dan_kutipan_tidak_kena() {
        assert_eq!(sw_group_type_of(&wa::Message::text("halo"), false), None);
        // Reply yang mengutip status grup bukan status grup.
        let mut ci = wa::ContextInfo::default();
        ci.quoted_message = MessageField::some(sw_v2(wa::Message::text("kutipan")));
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some("balasan".into());
        ext.context_info = MessageField::some(ci);
        let mut m = wa::Message::default();
        m.extended_text_message = MessageField::some(ext);
        assert_eq!(sw_group_type_of(&m, false), None);
        // Mention user biasa (tanpa groupMentions) tidak kena.
        let mut ci = wa::ContextInfo::default();
        ci.mentioned_jid = vec!["628111@s.whatsapp.net".into()];
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some("@628111 halo".into());
        ext.context_info = MessageField::some(ci);
        let mut m = wa::Message::default();
        m.extended_text_message = MessageField::some(ext);
        assert_eq!(sw_group_type_of(&m, false), None);
    }

    #[test]
    fn sw_group_type_context_info_group_mentions() {
        let mut ci = wa::ContextInfo::default();
        ci.group_mentions = vec![wa::GroupMention::default()];
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some("halo grup".into());
        ext.context_info = MessageField::some(ci);
        let mut m = wa::Message::default();
        m.extended_text_message = MessageField::some(ext);
        assert_eq!(
            sw_group_type_of(&m, false).as_deref(),
            Some("message.extendedTextMessage.contextInfo.groupMentions")
        );
    }
}
