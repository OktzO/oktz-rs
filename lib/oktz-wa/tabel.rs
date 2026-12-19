//! Tabel AI (`richResponseMessage`) untuk WhatsApp.
//!
//! Tabel dibungkus `botForwardedMessage` -> `richResponseMessage` dengan
//! submessages: teks judul opsional, `tableMetadata` (judul + baris), dan teks
//! footer opsional. Baris heading selalu ada dengan `is_heading = true`, termasuk
//! saat header kosong. Baris isi tidak menulis field `is_heading` sama sekali.
//! Context tabel ditandai ter-forward dengan asal `META_AI`.

use oktz_plugin_api::tabel::Tabel;
use whatsapp_rust::prelude::*;
use whatsapp_rust::waproto::protobuf::MessageField;
use whatsapp_rust::waproto::whatsapp::ai_rich_response_table_metadata::AIRichResponseTableRow;
use whatsapp_rust::waproto::whatsapp::{
    AIRichResponseMessage, AIRichResponseMessageType, AIRichResponseSubMessage,
    AIRichResponseSubMessageType, AIRichResponseTableMetadata,
};

use crate::pipeline::QuoteSource;

/// Tabel -> proto WA.
pub fn tabel_to_message(tabel: &Tabel, context_info: Option<wa::ContextInfo>) -> wa::Message {
    let mut submessages: Vec<AIRichResponseSubMessage> = Vec::new();
    if let Some(teks) = &tabel.header_teks {
        let mut m = AIRichResponseSubMessage::default();
        m.message_type = Some(AIRichResponseSubMessageType::AI_RICH_RESPONSE_TEXT);
        m.message_text = Some(teks.clone());
        submessages.push(m);
    }
    let mut rows: Vec<AIRichResponseTableRow> = Vec::new();
    let mut heading_row = AIRichResponseTableRow::default();
    heading_row.items = tabel.header.clone();
    heading_row.is_heading = Some(true);
    rows.push(heading_row);
    for baris in &tabel.baris {
        let mut r = AIRichResponseTableRow::default();
        r.items = baris.clone();
        rows.push(r);
    }
    let mut sub = AIRichResponseSubMessage::default();
    sub.message_type = Some(AIRichResponseSubMessageType::AI_RICH_RESPONSE_TABLE);
    sub.table_metadata = MessageField::some({
        let mut t = AIRichResponseTableMetadata::default();
        t.title = Some(tabel.judul.clone());
        t.rows = rows;
        t
    });
    submessages.push(sub);
    if let Some(teks) = &tabel.footer {
        let mut m = AIRichResponseSubMessage::default();
        m.message_type = Some(AIRichResponseSubMessageType::AI_RICH_RESPONSE_TEXT);
        m.message_text = Some(teks.clone());
        submessages.push(m);
    }

    let mut rich = AIRichResponseMessage::default();
    rich.message_type = Some(AIRichResponseMessageType::AI_RICH_RESPONSE_TYPE_STANDARD);
    rich.submessages = submessages;
    if let Some(ci) = context_info {
        rich.context_info = MessageField::some(ci);
    }

    let mut out = wa::Message::default();
    out.bot_forwarded_message = MessageField::some({
        let mut fpm = wa::message::FutureProofMessage::default();
        fpm.message = MessageField::some({
            let mut inner = wa::Message::default();
            inner.rich_response_message = MessageField::some(rich);
            inner
        });
        fpm
    });
    out
}

/// `contextInfo` tabel: ditandai ter-forward dengan asal `META_AI`, bot JID
/// Meta AI, dan mengutip pesan pemicu kalau ada.
pub fn tabel_context_info(mentions: &[String], quote: Option<&QuoteSource>) -> wa::ContextInfo {
    let mut ci = crate::pipeline::context_info(mentions, quote);
    ci.forwarding_score = Some(1);
    ci.is_forwarded = Some(true);
    ci.forward_origin = Some(wa::context_info::ForwardOrigin::META_AI);
    ci.forwarded_ai_bot_message_info = MessageField::some({
        let mut info = wa::ForwardedAIBotMessageInfo::default();
        info.bot_jid = Some("867051314767696@bot".to_string());
        info
    });
    ci
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(msg: &wa::Message) -> Vec<u8> {
        let mut buf = Vec::new();
        whatsapp_rust::waproto::codec::message_encode_into(msg, &mut buf);
        buf
    }

    fn rich(msg: &wa::Message) -> &AIRichResponseMessage {
        msg.bot_forwarded_message
            .as_option()
            .expect("tabel wajib dibungkus botForwardedMessage")
            .message
            .as_option()
            .expect("botForwardedMessage wajib berisi message")
            .rich_response_message
            .as_option()
            .expect("wajib ada richResponseMessage")
    }

    #[test]
    fn tabel_menjadi_bot_forwarded_rich_response() {
        let tabel = Tabel::baru("⚡ System Performance")
            .header(["Metric", "Value"])
            .baris(["Status", "Online"])
            .header_teks("🎄 Statistik")
            .footer("🍃 Realtime Monitoring");
        let msg = tabel_to_message(&tabel, None);
        let rich = rich(&msg);
        assert_eq!(
            rich.message_type,
            Some(AIRichResponseMessageType::AI_RICH_RESPONSE_TYPE_STANDARD)
        );
        assert_eq!(rich.submessages.len(), 3);
        assert_eq!(
            rich.submessages[0].message_text.as_deref(),
            Some("🎄 Statistik")
        );
        assert_eq!(
            rich.submessages[2].message_text.as_deref(),
            Some("🍃 Realtime Monitoring")
        );
        let table = rich.submessages[1].table_metadata.as_option().unwrap();
        assert_eq!(table.title.as_deref(), Some("⚡ System Performance"));
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0].is_heading, Some(true));
        assert_eq!(table.rows[0].items, vec!["Metric", "Value"]);
        assert_eq!(table.rows[1].items, vec!["Status", "Online"]);
    }

    #[test]
    fn tabel_empty_header_still_has_heading_row() {
        let tabel = Tabel::baru("T").baris(["a", "b"]);
        let msg = tabel_to_message(&tabel, None);
        let rich = rich(&msg);
        let table = rich.submessages[0].table_metadata.as_option().unwrap();
        assert_eq!(table.rows.len(), 2, "heading + 1 baris isi");
        assert_eq!(
            table.rows[0].is_heading,
            Some(true),
            "header kosong tetap baris heading"
        );
        assert!(table.rows[0].items.is_empty(), "sel heading kosong");
    }

    #[test]
    fn tabel_body_rows_omit_is_heading_field() {
        let tabel = Tabel::baru("T")
            .header(["Metric", "Value"])
            .baris(["1", "2"])
            .baris(["3", "4"]);
        let msg = tabel_to_message(&tabel, None);
        let rich = rich(&msg);
        let table = rich.submessages[0].table_metadata.as_option().unwrap();
        assert_eq!(table.rows.len(), 3);
        assert_eq!(table.rows[0].is_heading, Some(true));
        for (i, row) in table.rows.iter().enumerate().skip(1) {
            assert_eq!(
                row.is_heading, None,
                "baris isi #{i} tidak boleh menulis is_heading"
            );
        }
    }

    #[test]
    fn tabel_roundtrips_through_wire_encoding() {
        let tabel = Tabel::baru("Judul Tabel")
            .header(["Metric", "Value"])
            .baris(["1", "2"]);
        let encoded = payload(&tabel_to_message(&tabel, None));
        let decoded = whatsapp_rust::waproto::codec::message_decode(&encoded).unwrap();
        let table = rich(&decoded).submessages[0]
            .table_metadata
            .as_option()
            .unwrap();
        assert_eq!(table.title.as_deref(), Some("Judul Tabel"));
        assert_eq!(table.rows[0].is_heading, Some(true));
        assert_eq!(table.rows[1].items, vec!["1", "2"]);
        assert_eq!(table.rows[1].is_heading, None);
    }

    #[test]
    fn context_info_menandai_ter_forward_dengan_asal_meta_ai() {
        let ci = tabel_context_info(&[], None);
        assert_eq!(ci.is_forwarded, Some(true));
        assert_eq!(ci.forwarding_score, Some(1));
        assert_eq!(
            ci.forward_origin,
            Some(wa::context_info::ForwardOrigin::META_AI)
        );
        assert_eq!(
            ci.forwarded_ai_bot_message_info
                .as_option()
                .and_then(|i| i.bot_jid.clone()),
            Some("867051314767696@bot".to_string())
        );
    }
}
