//! Builder wire untuk balasan rich: `oktz_plugin_api::rich` -> proto WA.
//!
//! Empat builder dengan kontrak wire yang harus tetap terpisah:
//!
//! | builder | context score | bot JID | outer |
//! |---|---|---|---|
//! | V2 table | 2 | `259786046210223@bot` | `messageContextInfo` + `unifiedResponse` |
//! | list V1 | 1 | `867051314767696@bot` | — |
//! | AIRich | 1 | `867051314767696@bot` | `deviceListMetadata` + `botMetadata` disclaimer |
//! | prepared rich | 1 | `867051314767696@bot` | proof + `botResponseId` |
//!
//! `unifiedResponse.data` berisi byte JSON mentah `{...}`, bukan string base64;
//! versi base64 membuat kartu rich tidak dirender. Response ID berbentuk UUID v4
//! dan `messageSecret` 32 byte acak.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use oktz_plugin_api::rich::{
    AiSubMessage, PreparedRich, RichAi, RichList, RichMedia, RichMediaKind, RichV2,
};
use sha2::{Digest, Sha256};
use whatsapp_rust::prelude::*;
use whatsapp_rust::waproto::protobuf::MessageField;
use whatsapp_rust::waproto::whatsapp::ai_rich_response_code_metadata::AIRichResponseCodeBlock;
use whatsapp_rust::waproto::whatsapp::ai_rich_response_table_metadata::AIRichResponseTableRow;
use whatsapp_rust::waproto::whatsapp::bot_signature_verification_use_case_proof::BotSignatureUseCase;
use whatsapp_rust::waproto::whatsapp::bot_unified_response_mutation::MediaDetailsMetadata;
use whatsapp_rust::waproto::whatsapp::{
    AIRichResponseCodeMetadata, AIRichResponseMessage, AIRichResponseMessageType,
    AIRichResponseSubMessage, AIRichResponseSubMessageType, AIRichResponseTableMetadata,
    AIRichResponseUnifiedResponse, BotMediaMetadata, BotMessageSharingInfo, BotMetadata,
    BotMetricsEntryPoint, BotSignatureVerificationMetadata, BotSignatureVerificationUseCaseProof,
    BotSourcesMetadata, BotUnifiedResponseMutation, ContextInfo, DeviceListMetadata,
    ForwardedAIBotMessageInfo, LimitSharing, MessageContextInfo,
};

use crate::pipeline::QuoteSource;

/// Bot JID per builder; nilai harus persis karena klien WhatsApp memfilter
/// kartu berdasarkan bot JID.
mod bot {
    pub const V2: &str = "259786046210223@bot";
    pub const RICH: &str = "867051314767696@bot";
    pub const AI: &str = "867051314767696@bot";
}

/// Field proto opsional: `None` = field TIDAK ditulis sama sekali.
///
/// `unwrap_or_default()` di mana-mana menyamarkan niat; satu helper membuat
/// "tidak ada field" eksplisit dan bisa dibaca sekali lihat.
fn fld<T: Default>(v: Option<T>) -> MessageField<T> {
    match v {
        Some(x) => MessageField::some(x),
        None => MessageField::default(),
    }
}

/// 32 byte acak untuk `messageSecret`; fallback time+counter hanya dipakai
/// jika `/dev/urandom` tidak dapat dibaca.
fn secret_32() -> Vec<u8> {
    let mut out = vec![0u8; 32];
    use std::io::Read;
    if let Ok(mut f) = std::fs::File::open("/dev/urandom")
        && f.read_exact(&mut out).is_ok()
    {
        return out;
    }
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    for b in &mut out {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        *b = seed as u8;
    }
    out
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn verification_metadata() -> BotSignatureVerificationMetadata {
    let mut p = BotSignatureVerificationUseCaseProof::default();
    p.version = Some(1);
    p.use_case = Some(BotSignatureUseCase::WA_BOT_MSG);
    p.signature = Some(secret_32());
    p.certificate_chain = vec![secret_32(), secret_32()];
    let mut v = BotSignatureVerificationMetadata::default();
    v.proofs = vec![p];
    v
}

fn unique_id() -> String {
    let mut buf = [0u8; 16];
    use std::io::Read;
    let ok = std::fs::File::open("/dev/urandom")
        .map(|mut f| f.read_exact(&mut buf).is_ok())
        .unwrap_or(false);
    if !ok {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        buf[..8].copy_from_slice(&nanos.to_be_bytes());
        buf[8..].copy_from_slice(&n.to_be_bytes());
    }
    // UUID v4 (8-4-4-4-12, versi dan varian diset) karena klien mengharapkan UUID.
    buf[6] = (buf[6] & 0x0f) | 0x40;
    buf[8] = (buf[8] & 0x3f) | 0x80;
    let s: String = buf.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &s[..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..32]
    )
}

/// Submessage teks (`messageType: 2`).
fn sub_text(text: &str) -> AIRichResponseSubMessage {
    let mut m = AIRichResponseSubMessage::default();
    m.message_type = Some(AIRichResponseSubMessageType::AI_RICH_RESPONSE_TEXT);
    m.message_text = Some(text.to_string());
    m
}

/// Submessage tabel (`messageType: 4`).
fn sub_table(
    title: &str,
    header: &[String],
    baris: &[Vec<String>],
    header_heading: bool,
) -> AIRichResponseSubMessage {
    let mut m = AIRichResponseSubMessage::default();
    m.message_type = Some(AIRichResponseSubMessageType::AI_RICH_RESPONSE_TABLE);
    m.table_metadata = MessageField::some({
        let mut t = AIRichResponseTableMetadata::default();
        t.title = Some(title.to_string());
        t.rows = table_rows(header, baris, header_heading);
        t
    });
    m
}

/// Baris `tableMetadata`. Baris heading memakai `is_heading: Some(true)` dan
/// baris isi `None` agar field tidak ditulis ke wire. List V1 dikirim tanpa
/// baris heading (`header_heading = false`).
fn table_rows(
    header: &[String],
    baris: &[Vec<String>],
    header_heading: bool,
) -> Vec<AIRichResponseTableRow> {
    let mut rows = Vec::with_capacity(baris.len() + 1);
    if header_heading {
        let mut r = AIRichResponseTableRow::default();
        r.items = header.to_vec();
        r.is_heading = Some(true);
        rows.push(r);
    }
    for b in baris {
        let mut r = AIRichResponseTableRow::default();
        r.items = b.clone();
        r.is_heading = None;
        rows.push(r);
    }
    rows
}

/// Bungkus jadi `botForwardedMessage` + `messageContextInfo` outer.
///
/// Cuma V2 dan AIRich/prepared yang mengisi outer `messageContextInfo`;
/// jalur lain meninggalkannya kosong (`None`).
fn wrap(rich: AIRichResponseMessage, outer: Option<MessageContextInfo>) -> wa::Message {
    let mut msg = wa::Message::default();
    msg.bot_forwarded_message = MessageField::some({
        let mut fpm = wa::message::FutureProofMessage::default();
        fpm.message = MessageField::some({
            let mut inner = wa::Message::default();
            inner.rich_response_message = MessageField::some(rich);
            inner
        });
        fpm
    });
    msg.message_context_info = fld(outer);
    msg
}

/// `unifiedResponse.data` berisi byte JSON mentah.
fn unified_bytes(response_id: &str, sections: Vec<serde_json::Value>) -> Vec<u8> {
    let unified = serde_json::json!({
        "response_id": response_id,
        "sections": sections,
    });
    serde_json::to_vec(&unified).unwrap_or_default()
}

/// `richResponseMessage` untuk builder yang memakai `unifiedResponse`
/// (V2, AIRich, prepared rich).
fn rich_with_unified(
    submessages: Vec<AIRichResponseSubMessage>,
    response_id: &str,
    sections: Vec<serde_json::Value>,
    ci: ContextInfo,
) -> AIRichResponseMessage {
    let mut rich = AIRichResponseMessage::default();
    rich.message_type = Some(AIRichResponseMessageType::AI_RICH_RESPONSE_TYPE_STANDARD);
    rich.submessages = submessages;
    rich.unified_response = fld(Some({
        let mut u = AIRichResponseUnifiedResponse::default();
        u.data = Some(unified_bytes(response_id, sections));
        u
    }));
    rich.context_info = MessageField::some(ci);
    rich
}

// ---------------------------------------------------------------------------
// contextInfo inner
// ---------------------------------------------------------------------------

/// Context dasar bersama: ter-forward dari `META_AI` dan mengutip pemicu jika
/// ada. Builder menambahkan score dan bot JID masing-masing.
fn base_context(quoted: Option<&QuoteSource>) -> ContextInfo {
    crate::tabel::tabel_context_info(&[], quoted)
}

/// Context V2: score 2, bot JID Meta AI, dan `botMessageSharingInfo` dengan
/// `botEntryPointOrigin: 1`, `forwardScore: 2`.
fn v2_context(quoted: Option<&QuoteSource>) -> ContextInfo {
    let mut ci = base_context(quoted);
    ci.forwarding_score = Some(2);
    let mut info = ForwardedAIBotMessageInfo::default();
    info.bot_jid = Some(bot::V2.to_string());
    ci.forwarded_ai_bot_message_info = MessageField::some(info);
    ci.bot_message_sharing_info = fld(Some({
        let mut b = BotMessageSharingInfo::default();
        // `botEntryPointOrigin: 1` = FAVICON.
        b.bot_entry_point_origin = Some(BotMetricsEntryPoint::FAVICON);
        b.forward_score = Some(2);
        b
    }));
    ci
}

/// Context AIRich: score 1, bot JID default, dan `quoted_type = EXPLICIT`
/// ketika kutipan disertakan.
fn ai_context(quoted: Option<&QuoteSource>) -> ContextInfo {
    let mut ci = base_context(quoted);
    ci.forwarding_score = Some(1);
    let mut info = ForwardedAIBotMessageInfo::default();
    info.bot_jid = Some(bot::AI.to_string());
    ci.forwarded_ai_bot_message_info = MessageField::some(info);
    if quoted.is_some() {
        ci.quoted_type = Some(wa::context_info::QuotedType::EXPLICIT);
    }
    ci
}

// ---------------------------------------------------------------------------
// sections
// ---------------------------------------------------------------------------

/// Section teks `GenAIMarkdownTextUXPrimitive`.
fn text_section(text: &str) -> serde_json::Value {
    serde_json::json!({
        "view_model": {
            "primitive": {
                "text": text,
                "__typename": "GenAIMarkdownTextUXPrimitive",
            },
            "__typename": "GenAISingleLayoutViewModel",
        }
    })
}

/// Baris tabel V2 (`is_header` boolean). Sel di-padding string kosong sampai
/// panjang terpanjang agar kolom tabel tidak bergeser di klien.
fn v2_unified_rows(header: &[String], baris: &[Vec<String>]) -> Vec<serde_json::Value> {
    let max = header
        .len()
        .max(baris.iter().map(Vec::len).max().unwrap_or(0));
    let pad = |cells: &[String]| -> Vec<serde_json::Value> {
        let mut out: Vec<serde_json::Value> = cells
            .iter()
            .map(|c| serde_json::Value::String(c.clone()))
            .collect();
        while out.len() < max {
            out.push(serde_json::Value::String(String::new()));
        }
        out
    };
    let mut rows = vec![serde_json::json!({
        "is_header": true,
        "cells": pad(header),
    })];
    for b in baris {
        rows.push(serde_json::json!({
            "is_header": false,
            "cells": pad(b),
        }));
    }
    rows
}

/// Sections V2 berurutan: heading (`heading` atau judul tabel), teks opsional,
/// tabel, dan footer opsional.
fn v2_sections(input: &RichV2) -> Vec<serde_json::Value> {
    let mut sections = Vec::new();
    let heading = input
        .heading
        .as_deref()
        .filter(|h| !h.is_empty())
        .or_else(|| (!input.judul.is_empty()).then_some(input.judul.as_str()));
    if let Some(h) = heading {
        sections.push(text_section(h));
    }
    if let Some(t) = &input.teks {
        sections.push(text_section(t));
    }
    sections.push(serde_json::json!({
        "view_model": {
            "primitive": {
                "rows": v2_unified_rows(&input.header, &input.baris),
                "__typename": "GenATableUXPrimitive",
            },
            "__typename": "GenAISingleLayoutViewModel",
        }
    }));
    if let Some(f) = &input.footer {
        sections.push(text_section(f));
    }
    sections
}

// ---------------------------------------------------------------------------
// 1. V2 table
// ---------------------------------------------------------------------------

/// Submessage V2 kosong; seluruh isi dikirim lewat `unifiedResponse` agar tidak
/// tampil dobel di beberapa klien.
pub fn rich_v2_to_message(input: &RichV2, quote: Option<&QuoteSource>) -> wa::Message {
    let response_id = unique_id();
    let outer = {
        let mut m = MessageContextInfo::default();
        // deviceListMetadata berisi recipientKeyHash kosong dan recipientTimestamp
        // detik sekarang; indexes kosong.
        m.device_list_metadata = fld(Some({
            let mut d = DeviceListMetadata::default();
            d.recipient_key_hash = Some(Vec::new());
            d.recipient_timestamp = Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
            );
            d
        }));
        m.device_list_metadata_version = Some(2);
        m.message_secret = Some(secret_32());
        m
    };
    wrap(
        rich_with_unified(
            Vec::new(),
            &response_id,
            v2_sections(input),
            v2_context(quote),
        ),
        Some(outer),
    )
}

// ---------------------------------------------------------------------------
// 2. list V1
// ---------------------------------------------------------------------------

/// List V1 tanpa `unifiedResponse` dan tanpa baris heading; memakai context V1.
pub fn rich_list_to_message(input: &RichList, quote: Option<&QuoteSource>) -> wa::Message {
    let mut submessages: Vec<AIRichResponseSubMessage> = Vec::new();
    if let Some(h) = &input.heading {
        submessages.push(sub_text(h));
    }
    submessages.push(sub_table(&input.judul, &[], &input.items, false));
    if let Some(f) = &input.footer {
        submessages.push(sub_text(f));
    }
    wrap(
        {
            let mut m = AIRichResponseMessage::default();
            m.message_type = Some(AIRichResponseMessageType::AI_RICH_RESPONSE_TYPE_STANDARD);
            m.submessages = submessages;
            m.context_info = MessageField::some(base_context(quote));
            m
        },
        None,
    )
}

// ---------------------------------------------------------------------------
// 3. AIRich
// ---------------------------------------------------------------------------

/// Submessage AIRich: teks, tabel, atau blok kode.
fn ai_submessages(input: &[AiSubMessage]) -> Vec<AIRichResponseSubMessage> {
    use oktz_plugin_api::airich::Highlight;
    use whatsapp_rust::waproto::whatsapp::ai_rich_response_code_metadata::AIRichResponseCodeHighlightType as HT;
    let hl = |h: Highlight| match h {
        Highlight::Default => HT::AI_RICH_RESPONSE_CODE_HIGHLIGHT_DEFAULT,
        Highlight::Keyword => HT::AI_RICH_RESPONSE_CODE_HIGHLIGHT_KEYWORD,
        Highlight::Method => HT::AI_RICH_RESPONSE_CODE_HIGHLIGHT_METHOD,
        Highlight::Str => HT::AI_RICH_RESPONSE_CODE_HIGHLIGHT_STRING,
        Highlight::Number => HT::AI_RICH_RESPONSE_CODE_HIGHLIGHT_NUMBER,
        Highlight::Comment => HT::AI_RICH_RESPONSE_CODE_HIGHLIGHT_COMMENT,
    };
    let mut out = Vec::with_capacity(input.len());
    for s in input {
        match s {
            AiSubMessage::Teks { teks } => out.push(sub_text(teks)),
            AiSubMessage::Tabel {
                judul,
                baris,
                heading,
            } => {
                let rows: Vec<AIRichResponseTableRow> = baris
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let mut row = AIRichResponseTableRow::default();
                        row.items = r.clone();
                        row.is_heading = (*heading && i == 0).then_some(true);
                        row
                    })
                    .collect();
                let mut sub = AIRichResponseSubMessage::default();
                sub.message_type = Some(AIRichResponseSubMessageType::AI_RICH_RESPONSE_TABLE);
                sub.table_metadata = MessageField::some({
                    let mut t = AIRichResponseTableMetadata::default();
                    t.title = Some(judul.clone());
                    t.rows = rows;
                    t
                });
                out.push(sub);
            }
            AiSubMessage::Kode { bahasa, blok } => {
                let code_blocks: Vec<AIRichResponseCodeBlock> = blok
                    .iter()
                    .map(|t| {
                        let mut b = AIRichResponseCodeBlock::default();
                        b.highlight_type = Some(hl(t.jenis));
                        b.code_content = Some(t.isi.clone());
                        b
                    })
                    .collect();
                let mut sub = AIRichResponseSubMessage::default();
                sub.message_type = Some(AIRichResponseSubMessageType::AI_RICH_RESPONSE_CODE);
                sub.code_metadata = MessageField::some({
                    let mut m = AIRichResponseCodeMetadata::default();
                    m.code_language = Some(bahasa.clone());
                    m.code_blocks = code_blocks;
                    m
                });
                out.push(sub);
            }
        }
    }
    out
}

/// Outer AIRich: `deviceListMetadata` kosong, versi 2, dan `botMetadata`
/// berisi `botResponseId` per build serta disclaimer opsional. `sourcesMetadata`
/// hanya dikirim jika diminta. Tanpa `messageSecret`: klien Android menolak
/// kartu HTML yang membawa secret ini, sementara teks/tabel tetap dirender.
fn ai_outer(input: &RichAi, response_id: &str) -> MessageContextInfo {
    let mut m = MessageContextInfo::default();
    m.device_list_metadata = fld(Some(DeviceListMetadata::default()));
    m.device_list_metadata_version = Some(2);
    m.bot_metadata = fld(Some({
        let mut b = BotMetadata::default();
        b.message_disclaimer_text = input.disclaimer.clone();
        // botResponseId selalu ada; sources metadata hanya jika diminta.
        b.bot_response_id = Some(response_id.to_string());
        b.rich_response_sources_metadata =
            fld(input.sources_metadata.then(BotSourcesMetadata::default));
        b
    }));
    m
}

fn ai_sections(input: &[serde_json::Value]) -> Vec<serde_json::Value> {
    input.to_vec()
}

pub fn rich_ai_to_message(input: &RichAi, quote: Option<&QuoteSource>) -> wa::Message {
    let response_id = unique_id();
    let quote = if input.quoted { quote } else { None };
    let mut ci = ai_context(quote);
    // Override score context dalam jika diminta.
    if let Some(s) = input.skor {
        ci.forwarding_score = Some(s);
    }
    // Override bot JID context dalam jika diminta; default tetap bot::AI.
    if let Some(jid) = &input.bot_jid {
        let mut info = ForwardedAIBotMessageInfo::default();
        info.bot_jid = Some(jid.clone());
        ci.forwarded_ai_bot_message_info = MessageField::some(info);
    }
    wrap(
        rich_with_unified(
            ai_submessages(&input.submessages),
            &response_id,
            ai_sections(&input.sections),
            ci,
        ),
        Some(ai_outer(input, &response_id)),
    )
}

// ---------------------------------------------------------------------------
// 4. prepared rich
// ---------------------------------------------------------------------------

/// Outer prepared rich: `botMetadata` berisi `botResponseId` yang sama dengan
/// `unified.response_id`, disclaimer opsional, dan `verificationMetadata`
/// dengan satu proof (dua sertifikat + satu signature acak).
fn prepared_outer(response_id: &str, disclaimer: Option<&str>) -> MessageContextInfo {
    let mut m = MessageContextInfo::default();
    m.bot_metadata = fld(Some({
        let mut b = BotMetadata::default();
        b.message_disclaimer_text = disclaimer.map(str::to_string);
        b.bot_response_id = Some(response_id.to_string());
        b.verification_metadata = fld(Some(verification_metadata()));
        b
    }));
    m
}

/// Context prepared rich: score 1, bot JID default, `forwardOrigin: META_AI`,
/// tanpa field kutipan.
pub fn prepared_rich_to_message(input: &PreparedRich) -> wa::Message {
    let response_id = unique_id();
    let mut ci = crate::tabel::tabel_context_info(&[], None);
    ci.forwarding_score = Some(1);
    let mut info = ForwardedAIBotMessageInfo::default();
    info.bot_jid = Some(bot::RICH.to_string());
    ci.forwarded_ai_bot_message_info = MessageField::some(info);
    wrap(
        rich_with_unified(
            ai_submessages(&input.submessages),
            &response_id,
            ai_sections(&input.sections),
            ci,
        ),
        Some(prepared_outer(&response_id, input.disclaimer.as_deref())),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedRichMedia {
    pub file_sha256: [u8; 32],
    pub media_key: [u8; 32],
    pub file_enc_sha256: [u8; 32],
    pub direct_path: String,
    pub media_key_timestamp: i64,
    pub file_length: u64,
}

struct RichFile<'a> {
    item: &'a oktz_plugin_api::RichMediaItem,
    url: String,
    id: String,
    filename: String,
    sha_b64: String,
    enc_b64: String,
    key_b64: String,
    length: u64,
    timestamp: i64,
    media: BotMediaMetadata,
}

pub fn rich_media_to_message(input: &RichMedia, uploads: &[UploadedRichMedia]) -> wa::Message {
    let files: Vec<RichFile<'_>> = input
        .items
        .iter()
        .zip(uploads.iter())
        .map(|(item, up)| {
            let url = format!("jarvis-media://{}", sha256_hex(item.path.as_bytes()));
            let id = sha256_hex(url.as_bytes());
            let filename = item
                .path
                .rsplit('/')
                .next()
                .unwrap_or(item.path.as_str())
                .to_string();
            let sha_b64 = STANDARD.encode(up.file_sha256);
            let enc_b64 = STANDARD.encode(up.file_enc_sha256);
            let key_b64 = STANDARD.encode(up.media_key);
            let mut media = BotMediaMetadata::default();
            media.file_sha256 = Some(sha_b64.clone());
            media.media_key = Some(key_b64.clone());
            media.file_enc_sha256 = Some(enc_b64.clone());
            media.direct_path = Some(up.direct_path.clone());
            media.media_key_timestamp = Some(up.media_key_timestamp);
            media.mimetype = Some(item.mimetype.clone());
            RichFile {
                item,
                url,
                id,
                filename,
                sha_b64,
                enc_b64,
                key_b64,
                length: up.file_length,
                timestamp: up.media_key_timestamp,
                media,
            }
        })
        .collect();

    let mut display_text = input.caption.clone();
    for f in &files {
        display_text.push_str(&format!("\n\n![{}]({})", f.item.alt, f.item.path));
    }

    let mut sections = vec![text_section(&input.caption)];
    for f in &files {
        let prefix = match f.item.kind {
            RichMediaKind::Audio => "Audio",
            RichMediaKind::Image => "Photo",
        };
        sections.push(text_section(&format!(
            "{prefix}: \u{2068}{}\u{2069}",
            f.item.alt
        )));
    }
    sections.push(text_section(
        "Media in this message can be viewed in \u{2068}WhatsApp\u{2069} on a device that supports it.",
    ));

    let mut file_metadata = serde_json::Map::new();
    for f in &files {
        let kind = match f.item.kind {
            RichMediaKind::Audio => "audio",
            RichMediaKind::Image => "image",
        };
        file_metadata.insert(
            f.item.path.clone(),
            serde_json::json!({
                "content_hash": f.sha_b64,
                "encrypted_media": {
                    "direct_path": f.media.direct_path,
                    "file_enc_sha256_b64": f.enc_b64,
                    "file_length": f.length,
                    "file_sha256_b64": f.sha_b64,
                    "media_key_b64": f.key_b64,
                    "media_key_timestamp_ms": f.timestamp,
                    "media_transport": "mmg",
                    "media_type": kind,
                    "mime_type": f.item.mimetype,
                },
                "filename": f.filename,
                "mime_type": f.item.mimetype,
                "size_bytes": f.length,
                "url": f.url,
            }),
        );
    }

    let msg_id = unique_id();
    let now = now_ms();
    let envelope = serde_json::json!({
        "envelope_version": 1,
        "file_metadata": file_metadata,
        "stream_event_row": {
            "display_text": display_text,
            "display_text_ready": true,
            "display_text_updated_at_ms": now,
            "event_name": "message.assistant",
            "is_thread": true,
            "message_id": format!("assistant-msg-{msg_id}"),
            "occurred_at_ms": now,
            "parent_agent_id": unique_id(),
            "payload": {},
            "reply_to_message_id": msg_id,
            "resources": [],
            "role": "assistant",
            "seq": 1,
            "session_id": unique_id(),
            "transcript_surface": "main_chat",
            "visibility": "public",
        }
    });
    let jarvis_envelope = serde_json::to_string(&envelope).unwrap_or_default();

    let response_id = {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        URL_SAFE_NO_PAD.encode(&secret_32()[..9])
    };
    let unified = serde_json::json!({
        "response_id": response_id,
        "sections": sections,
        "passthrough_payload": {
            "__typename": "iEnzCommandTestAuthJobFetch",
            "envelope_schema_version": "1",
            "jarvis_envelope": jarvis_envelope,
        }
    });

    let mut ci = ContextInfo::default();
    ci.forwarding_score = Some(2);
    ci.is_forwarded = Some(true);
    ci.forward_origin = Some(wa::context_info::ForwardOrigin::UGC);
    let mut info = ForwardedAIBotMessageInfo::default();
    info.bot_jid = Some("1807055946647697@bot".to_string());
    ci.forwarded_ai_bot_message_info = MessageField::some(info);
    let mut sharing = BotMessageSharingInfo::default();
    sharing.forward_score = Some(2);
    ci.bot_message_sharing_info = MessageField::some(sharing);

    let mut rich = rich_with_unified(Vec::new(), &response_id, Vec::new(), ci);
    rich.unified_response = fld(Some({
        let mut u = AIRichResponseUnifiedResponse::default();
        u.data = Some(serde_json::to_vec(&unified).unwrap_or_default());
        u
    }));

    let mut outer = MessageContextInfo::default();
    outer.message_secret = Some(secret_32());
    outer.bot_metadata = fld(Some({
        let mut b = BotMetadata::default();
        b.verification_metadata = fld(Some(verification_metadata()));
        let mut mutation = BotUnifiedResponseMutation::default();
        mutation.media_details_metadata_list = files
            .iter()
            .map(|f| {
                let mut md = MediaDetailsMetadata::default();
                md.id = Some(f.id.clone());
                md.high_res_media = MessageField::some(f.media.clone());
                md.preview_media = MessageField::some(f.media.clone());
                md
            })
            .collect();
        b.unified_response_mutation = MessageField::some(mutation);
        b
    }));
    outer.limit_sharing_v2 = fld(Some({
        let mut l = LimitSharing::default();
        l.sharing_limited = Some(false);
        l.trigger = Some(wa::limit_sharing::TriggerType::CHAT_SETTING);
        l.limit_sharing_setting_timestamp = Some(now);
        l.initiated_by_me = Some(true);
        l
    }));

    wrap(rich, Some(outer))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn quote() -> QuoteSource {
        QuoteSource {
            stanza_id: "STANZA1".into(),
            participant: Some("6281@s.whatsapp.net".into()),
            message: Box::new(wa::Message::text("pesan asal")),
        }
    }

    fn rich_response(msg: &wa::Message) -> &AIRichResponseMessage {
        msg.bot_forwarded_message
            .as_option()
            .expect("wajib botForwardedMessage")
            .message
            .as_option()
            .expect("wajib ada message di dalamnya")
            .rich_response_message
            .as_option()
            .expect("wajib richResponseMessage")
    }

    fn unified_data(msg: &wa::Message) -> Vec<u8> {
        rich_response(msg)
            .unified_response
            .as_option()
            .expect("wajib unifiedResponse")
            .data
            .clone()
            .expect("data wajib byte JSON, bukan None")
    }

    fn unified_json(msg: &wa::Message) -> serde_json::Value {
        serde_json::from_slice(&unified_data(msg)).expect("data wajib JSON UTF-8")
    }

    fn inner_context(msg: &wa::Message) -> &ContextInfo {
        rich_response(msg)
            .context_info
            .as_option()
            .expect("wajib contextInfo di richResponseMessage")
    }

    fn bot_jid(msg: &wa::Message) -> Option<String> {
        inner_context(msg)
            .forwarded_ai_bot_message_info
            .as_option()
            .and_then(|i| i.bot_jid.clone())
    }

    fn outer(msg: &wa::Message) -> &MessageContextInfo {
        msg.message_context_info
            .as_option()
            .expect("wajib messageContextInfo")
    }

    fn bot_metadata(msg: &wa::Message) -> &BotMetadata {
        outer(msg)
            .bot_metadata
            .as_option()
            .expect("wajib botMetadata")
    }

    // ---------- V2 ----------

    #[test]
    fn rich_v2_preserves_parsed_rows_and_sections() {
        // Heading, teks, tabel, dan footer dikirim lewat `unifiedResponse`,
        // bukan `submessages`.
        let input = RichV2::baru("Judul")
            .header(["Metric", "Value"])
            .baris(["Status", "Online"])
            .baris(["Cores"])
            .heading("Judul Bagian")
            .teks("Catatan")
            .footer("Penutup");
        let msg = rich_v2_to_message(&input, None);
        let rich = rich_response(&msg);

        assert!(
            rich.submessages.is_empty(),
            "V2 tidak boleh menaruh tableMetadata di submessages"
        );

        let parsed = unified_json(&msg);
        let sections = parsed["sections"].as_array().expect("sections array");
        assert_eq!(sections.len(), 4, "heading + teks + tabel + footer");
        assert_eq!(
            sections[0]["view_model"]["primitive"]["text"],
            "Judul Bagian"
        );
        assert_eq!(
            sections[0]["view_model"]["primitive"]["__typename"],
            "GenAIMarkdownTextUXPrimitive"
        );
        assert_eq!(sections[1]["view_model"]["primitive"]["text"], "Catatan");
        assert_eq!(sections[3]["view_model"]["primitive"]["text"], "Penutup");

        let table = &sections[2]["view_model"]["primitive"];
        assert_eq!(table["__typename"], "GenATableUXPrimitive");
        let rows = table["rows"].as_array().expect("rows array");
        assert_eq!(rows.len(), 3, "header + 2 baris");
        assert_eq!(rows[0]["is_header"], json!(true));
        assert_eq!(rows[0]["cells"], json!(["Metric", "Value"]));
        assert_eq!(rows[1]["is_header"], json!(false));
        assert_eq!(rows[1]["cells"], json!(["Status", "Online"]));
        assert_eq!(
            rows[2]["cells"],
            json!(["Cores", ""]),
            "baris pendek wajib dipadding string kosong sampai panjang header"
        );
    }

    #[test]
    fn rich_v2_heading_section_falls_back_to_the_table_title() {
        // Heading kosong memakai judul tabel; jika keduanya kosong, section
        // heading tidak dibuat.
        let tanpa = rich_v2_to_message(&RichV2::baru("Judul"), None);
        assert_eq!(
            unified_json(&tanpa)["sections"][0]["view_model"]["primitive"]["text"],
            "Judul"
        );
        // Judul juga kosong: section heading tidak ada sama sekali.
        let kosong = rich_v2_to_message(&RichV2::baru(""), None);
        assert_eq!(
            unified_json(&kosong)["sections"].as_array().unwrap().len(),
            1
        );
    }

    #[test]
    fn rich_v2_unified_bytes_are_raw_json() {
        let input = RichV2::baru("Judul").header(["A"]).baris(["b"]);
        let msg = rich_v2_to_message(&input, None);
        let data = unified_data(&msg);
        assert_eq!(&data[..1], b"{", "byte pertama payload wajib JSON");
        let parsed: serde_json::Value =
            serde_json::from_slice(&data).expect("payload wajib JSON UTF-8");
        assert!(
            parsed["response_id"]
                .as_str()
                .is_some_and(|s| s.len() == 36),
            "response_id wajib UUID"
        );
        assert_eq!(
            parsed["sections"][0]["view_model"]["primitive"]["text"],
            "Judul"
        );
        assert_eq!(
            parsed["sections"][1]["view_model"]["primitive"]["rows"][1]["cells"],
            json!(["b"])
        );
    }

    #[test]
    fn rich_v2_outer_carries_device_metadata_and_thirty_two_byte_secret() {
        let msg = rich_v2_to_message(&RichV2::baru("J"), None);
        let outer = outer(&msg);
        assert_eq!(outer.device_list_metadata_version, Some(2));
        assert_eq!(
            outer.message_secret.as_deref().map(<[u8]>::len),
            Some(32),
            "messageSecret wajib 32 byte"
        );
    }

    #[test]
    fn rich_v2_context_score_is_two_and_bot_jid_is_meta() {
        let msg = rich_v2_to_message(&RichV2::baru("J"), None);
        let ci = inner_context(&msg);
        assert_eq!(ci.forwarding_score, Some(2), "V2 pakai score 2");
        assert_eq!(ci.is_forwarded, Some(true));
        assert_eq!(
            ci.forward_origin,
            Some(wa::context_info::ForwardOrigin::META_AI)
        );
        assert_eq!(bot_jid(&msg).as_deref(), Some("259786046210223@bot"));
    }

    #[test]
    fn rich_v2_context_carries_bot_message_sharing_info() {
        let msg = rich_v2_to_message(&RichV2::baru("J"), None);
        let sharing = inner_context(&msg)
            .bot_message_sharing_info
            .as_option()
            .expect("V2 wajib punya botMessageSharingInfo");
        assert_eq!(sharing.forward_score, Some(2));
    }

    #[test]
    fn rich_v2_keeps_the_quote_from_the_triggering_message() {
        let msg = rich_v2_to_message(&RichV2::baru("J"), Some(&quote()));
        let ci = inner_context(&msg);
        assert_eq!(ci.stanza_id.as_deref(), Some("STANZA1"));
        assert_eq!(ci.participant.as_deref(), Some("6281@s.whatsapp.net"));
        assert!(ci.quoted_message.as_option().is_some());
    }

    // ---------- list V1 ----------

    #[test]
    fn rich_list_body_rows_omit_is_heading_field() {
        let input = RichList::baru("Daftar").item(["a", "b"]).item(["c"]);
        let msg = rich_list_to_message(&input, None);
        let rich = rich_response(&msg);

        assert!(
            rich.unified_response.as_option().is_none(),
            "list V1 tidak punya unifiedResponse"
        );
        let table = rich
            .submessages
            .iter()
            .find_map(|s| s.table_metadata.as_option())
            .expect("wajib ada tableMetadata");
        assert_eq!(table.rows.len(), 2);
        for row in &table.rows {
            assert_eq!(row.is_heading, None, "list V1 tidak punya baris heading");
        }
    }

    // ---------- AIRich ----------

    #[test]
    fn ai_rich_classified_as_text_bukan_media() {
        // Regresi inti: `botForwardedMessage` dulu jatuh ke default media →
        // stanza `type="media"` tanpa `mediatype`, server ACK, klien render
        // kosong. Klasifikasi wajib text (upstream whatsapp-rust #1366).
        let msg = rich_ai_to_message(
            &RichAi {
                submessages: vec![AiSubMessage::Teks {
                    teks: "halo".into(),
                }],
                ..Default::default()
            },
            None,
        );
        assert_eq!(
            wacore::send::stanza_type_from_message(&msg),
            "text",
            "AIRich wajib text, bukan media"
        );
        assert_eq!(wacore::send::media_type_from_message(&msg), None);
    }

    #[test]
    fn ai_rich_context_score_and_bot_jid_match_default_rich() {
        // AIRich memakai score 1 dan bot JID default, berbeda dari V2.
        let ai = rich_ai_to_message(&RichAi::default(), None);
        let ci = inner_context(&ai);
        assert_eq!(ci.forwarding_score, Some(1), "AIRich pakai score 1");
        assert_eq!(
            ci.forward_origin,
            Some(wa::context_info::ForwardOrigin::META_AI)
        );
        assert_eq!(bot_jid(&ai).as_deref(), Some("867051314767696@bot"));
    }

    #[test]
    fn ai_rich_keeps_bot_metadata_without_verification_proof() {
        let msg = rich_ai_to_message(&RichAi::default(), None);
        let meta = bot_metadata(&msg);
        assert!(
            meta.verification_metadata.as_option().is_none(),
            "AIRich tidak punya proof (itu khusus prepared rich)"
        );
        assert!(meta.bot_response_id.is_some(), "botResponseId selalu ada");
        assert!(
            meta.rich_response_sources_metadata.as_option().is_none(),
            "sources metadata tidak dikirim secara default"
        );
        // deviceListMetadata berupa objek kosong, bukan None.
        assert!(outer(&msg).device_list_metadata.as_option().is_some());
        assert_eq!(outer(&msg).device_list_metadata_version, Some(2));
    }

    /// AIRich tidak membawa `messageSecret`: klien Android menolak kartu HTML
    /// jika field ini ada. Encode/decode wire memastikan `botMetadata` tetap
    /// terkirim.
    #[test]
    fn ai_rich_omits_message_secret_and_preserves_bot_metadata() {
        let msg = rich_ai_to_message(&RichAi::default(), None);
        assert!(
            outer(&msg).message_secret.is_none(),
            "AIRich tidak boleh membawa messageSecret — kartu HTML ditolak klien"
        );
        let pt = whatsapp_rust::wacore::messages::MessageUtils::encode_dm_plaintexts(
            &msg,
            None,
            "628111@s.whatsapp.net",
        );
        let n =
            whatsapp_rust::wacore::messages::MessageUtils::unpadded_message_len(&pt.recipient, 2)
                .unwrap();
        let back = whatsapp_rust::waproto::codec::message_decode(&pt.recipient[..n]).unwrap();
        let mci = back.message_context_info.as_option().expect("mci sampai");
        assert!(
            mci.message_secret.is_none(),
            "secret tidak boleh muncul di wire"
        );
        assert!(
            mci.bot_metadata.as_option().is_some(),
            "jalur kirim tidak boleh menghapus botMetadata"
        );
    }

    #[test]
    fn ai_rich_disclaimer_lands_in_bot_metadata() {
        let msg = rich_ai_to_message(
            &RichAi {
                disclaimer: Some("Syarat pakai".into()),
                ..Default::default()
            },
            None,
        );
        assert_eq!(
            bot_metadata(&msg).message_disclaimer_text.as_deref(),
            Some("Syarat pakai")
        );
    }

    #[test]
    fn ai_rich_sections_are_sent_verbatim() {
        let sections = vec![json!({
            "view_model": {
                "primitive": { "text": "hai", "__typename": "GenAIMarkdownTextUXPrimitive" },
                "__typename": "GenAISingleLayoutViewModel",
            }
        })];
        let msg = rich_ai_to_message(
            &RichAi {
                sections: sections.clone(),
                ..Default::default()
            },
            None,
        );
        assert_eq!(unified_json(&msg)["sections"], json!(sections));
    }

    #[test]
    fn ai_rich_quote_is_only_attached_when_the_plugin_asks() {
        let tanpa = rich_ai_to_message(
            &RichAi {
                sections: vec![text_section("x")],
                ..Default::default()
            },
            Some(&quote()),
        );
        let ci = inner_context(&tanpa);
        assert!(ci.stanza_id.is_none(), "default tidak boleh mengutip");

        let dengan = rich_ai_to_message(
            &RichAi {
                sections: vec![text_section("x")],
                quoted: true,
                ..Default::default()
            },
            Some(&quote()),
        );
        let ci = inner_context(&dengan);
        assert_eq!(ci.stanza_id.as_deref(), Some("STANZA1"));
        assert!(ci.quoted_message.as_option().is_some());
        // quotedType EXPLICIT ditulis saat kutipan disertakan.
        assert_eq!(
            ci.quoted_type,
            Some(wa::context_info::QuotedType::EXPLICIT),
            "AIRich dengan kutipan wajib quotedType EXPLICIT"
        );
        // Tanpa kutipan: quotedType TIDAK ditulis.
        assert_eq!(inner_context(&tanpa).quoted_type, None);
    }

    // ---------- prepared rich ----------

    #[test]
    fn ai_rich_card_uses_custom_bot_jid_and_score() {
        // Bot JID custom dan score 1; disclaimer string kosong tetap dikirim;
        // tanpa sources metadata kecuali diminta.
        let msg = rich_ai_to_message(
            &RichAi {
                disclaimer: Some(String::new()),
                bot_jid: Some("0@bot".into()),
                ..Default::default()
            },
            None,
        );
        let ci = inner_context(&msg);
        assert_eq!(ci.forwarding_score, Some(1));
        assert_eq!(bot_jid(&msg).as_deref(), Some("0@bot"));
        let meta = bot_metadata(&msg);
        let response_id = unified_json(&msg)["response_id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(meta.bot_response_id.as_deref(), Some(response_id.as_str()));
        assert_eq!(meta.message_disclaimer_text.as_deref(), Some(""));
        assert!(
            meta.rich_response_sources_metadata.as_option().is_none(),
            "bentuk L tanpa sources metadata"
        );
        // Mekanisme override skor tetap ada untuk pemakai lain.
        let skor999 = rich_ai_to_message(
            &RichAi {
                skor: Some(999),
                ..Default::default()
            },
            None,
        );
        assert_eq!(inner_context(&skor999).forwarding_score, Some(999));
    }

    #[test]
    fn ai_rich_override_bot_jid_dan_sources_metadata() {
        let msg = rich_ai_to_message(
            &RichAi {
                bot_jid: Some("0@bot".into()),
                sources_metadata: true,
                ..Default::default()
            },
            None,
        );
        assert_eq!(bot_jid(&msg).as_deref(), Some("0@bot"));
        let sources = bot_metadata(&msg)
            .rich_response_sources_metadata
            .as_option()
            .expect("sources_metadata diminta → field ada");
        assert!(sources.sources.is_empty(), "daftar sources kosong");
        let def = rich_ai_to_message(&RichAi::default(), None);
        assert_eq!(bot_jid(&def).as_deref(), Some("867051314767696@bot"));
        assert!(
            bot_metadata(&def)
                .rich_response_sources_metadata
                .as_option()
                .is_none(),
            "default tanpa sources metadata"
        );
    }

    #[test]
    fn prepared_rich_uses_separate_proof_and_bot_jid() {
        // Prepared memakai score 1 dan bot JID default; satu-satunya builder
        // yang membawa proof + botResponseId.
        let prepared = prepared_rich_to_message(&PreparedRich::default());
        let ci = inner_context(&prepared);
        assert_eq!(ci.forwarding_score, Some(1));
        assert_eq!(
            ci.forward_origin,
            Some(wa::context_info::ForwardOrigin::META_AI)
        );
        assert_eq!(bot_jid(&prepared).as_deref(), Some("867051314767696@bot"));

        let proofs = bot_metadata(&prepared)
            .verification_metadata
            .as_option()
            .expect("hanya prepared rich yang punya proof")
            .proofs
            .clone();
        assert_eq!(proofs.len(), 1);
        assert_eq!(proofs[0].certificate_chain.len(), 2);
        assert_eq!(proofs[0].signature.as_deref().map(<[u8]>::len), Some(32));
    }

    #[test]
    fn prepared_rich_bot_response_id_equals_unified_response_id() {
        let msg = prepared_rich_to_message(&PreparedRich::default());
        let parsed = unified_json(&msg);
        let response_id = parsed["response_id"].as_str().unwrap().to_string();
        assert_eq!(
            bot_metadata(&msg).bot_response_id.as_deref(),
            Some(response_id.as_str())
        );
    }

    #[test]
    fn prepared_rich_disclaimer_lands_in_bot_metadata() {
        let msg = prepared_rich_to_message(&PreparedRich {
            disclaimer: Some("Bukan nasihat medis".into()),
            ..Default::default()
        });
        assert_eq!(
            bot_metadata(&msg).message_disclaimer_text.as_deref(),
            Some("Bukan nasihat medis")
        );
    }

    #[test]
    fn prepared_rich_context_has_no_quote_fields() {
        let msg = prepared_rich_to_message(&PreparedRich::default());
        let ci = inner_context(&msg);
        assert!(ci.stanza_id.is_none());
        assert!(ci.participant.is_none());
        assert!(ci.quoted_message.as_option().is_none());
    }

    // ---------- submessages ----------

    #[test]
    fn ai_submessage_table_marks_first_row_heading() {
        let input = RichAi {
            submessages: vec![AiSubMessage::Tabel {
                judul: "J".into(),
                baris: vec![vec!["a".into()], vec!["b".into()]],
                heading: true,
            }],
            ..Default::default()
        };
        let msg = rich_ai_to_message(&input, None);
        let table = rich_response(&msg)
            .submessages
            .iter()
            .find_map(|s| s.table_metadata.as_option())
            .expect("tableMetadata");
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0].is_heading, Some(true));
        assert_eq!(table.rows[1].is_heading, None);
    }

    #[test]
    fn prepared_rich_submessage_text_is_sent_as_text() {
        let input = PreparedRich {
            submessages: vec![AiSubMessage::Teks {
                teks: "halo".into(),
            }],
            ..Default::default()
        };
        let msg = prepared_rich_to_message(&input);
        assert_eq!(
            rich_response(&msg).submessages[0].message_text.as_deref(),
            Some("halo")
        );
        assert_eq!(
            rich_response(&msg).submessages[0].message_type,
            Some(AIRichResponseSubMessageType::AI_RICH_RESPONSE_TEXT)
        );
    }

    // ---------- pagar regresi ----------

    /// Pagar: tabel V1 (model lama) tetap pakai builder lamanya. Regresi yang
    /// mengalihkan `Reply::Tabel` ke jalur rich akan memperbaiki test ini
    /// karena gagal.
    #[test]
    fn tabel_v1_is_untouched_by_the_rich_builders() {
        use oktz_plugin_api::tabel::Tabel;
        let tabel = Tabel::baru("⚡ System Performance")
            .header(["Metric", "Value"])
            .baris(["Status", "Online"]);
        let msg = crate::tabel::tabel_to_message(&tabel, None);
        let rich = rich_response(&msg);
        assert_eq!(
            rich.submessages.len(),
            1,
            "tanpa header_teks/footer = 1 submessage"
        );
        assert!(
            rich.unified_response.as_option().is_none(),
            "tabel V1 tidak punya unifiedResponse"
        );
        let table = rich.submessages[0].table_metadata.as_option().unwrap();
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0].is_heading, Some(true));
        assert_eq!(table.rows[1].is_heading, None);
    }

    #[test]
    fn each_builder_produces_a_distinct_wire_message() {
        // Bukti separasi empat jalur: bot JID, outer context, sources
        // metadata, dan proof membedakan builder satu sama lain.
        let input = RichAi::default();
        let ai = rich_ai_to_message(&input, None);
        let prepared = prepared_rich_to_message(&PreparedRich::default());
        let v2 = rich_v2_to_message(&RichV2::baru("J"), None);
        let list = rich_list_to_message(&RichList::baru("J"), None);
        assert_ne!(bot_jid(&ai), bot_jid(&v2));
        let ai_meta = bot_metadata(&ai);
        assert!(
            ai_meta.rich_response_sources_metadata.as_option().is_none(),
            "AIRich TANPA sources"
        );
        assert!(
            bot_metadata(&prepared)
                .verification_metadata
                .as_option()
                .is_some(),
            "prepared ADA proof"
        );
        assert_ne!(
            ai.message_context_info.as_option().is_some(),
            list.message_context_info.as_option().is_some(),
            "list V1 tidak punya messageContextInfo, AIRich punya"
        );
    }

    #[test]
    fn rich_ai_to_message_kode_submessage() {
        use oktz_plugin_api::airich::{Highlight, KodeToken};
        use whatsapp_rust::waproto::whatsapp::ai_rich_response_code_metadata::AIRichResponseCodeHighlightType as HT;
        let blok = vec![
            KodeToken {
                isi: "const".into(),
                jenis: Highlight::Keyword,
            },
            KodeToken {
                isi: " x".into(),
                jenis: Highlight::Default,
            },
        ];
        let input = RichAi {
            submessages: vec![AiSubMessage::Kode {
                bahasa: "rust".into(),
                blok,
            }],
            ..Default::default()
        };
        let msg = rich_ai_to_message(&input, None);
        let sub = &rich_response(&msg).submessages[0];
        assert_eq!(
            sub.message_type,
            Some(AIRichResponseSubMessageType::AI_RICH_RESPONSE_CODE)
        );
        let cm = sub.code_metadata.as_option().expect("code_metadata");
        assert_eq!(cm.code_language.as_deref(), Some("rust"));
        assert_eq!(
            cm.code_blocks[0].highlight_type,
            Some(HT::AI_RICH_RESPONSE_CODE_HIGHLIGHT_KEYWORD)
        );
        assert_eq!(
            cm.code_blocks[1].highlight_type,
            Some(HT::AI_RICH_RESPONSE_CODE_HIGHLIGHT_DEFAULT)
        );
    }

    #[test]
    fn ai_rich_disclaimer_hanya_saat_diisi() {
        let msg = rich_ai_to_message(&RichAi::default(), None);
        assert_eq!(bot_metadata(&msg).message_disclaimer_text, None);
        let msg2 = rich_ai_to_message(
            &RichAi {
                disclaimer: Some("Syarat".into()),
                ..Default::default()
            },
            None,
        );
        assert_eq!(
            bot_metadata(&msg2).message_disclaimer_text.as_deref(),
            Some("Syarat")
        );
    }

    #[test]
    fn unified_payload_preserves_unicode() {
        let input = RichAi {
            sections: vec![serde_json::json!({"text": "\u{1F680}"})],
            ..Default::default()
        };
        let msg = rich_ai_to_message(&input, None);
        let data = unified_data(&msg);
        let v: serde_json::Value = serde_json::from_slice(&data).expect("JSON valid");
        assert_eq!(v["sections"][0]["text"].as_str().unwrap(), "\u{1F680}");
    }

    fn rich_media_sample() -> (RichMedia, Vec<UploadedRichMedia>) {
        use oktz_plugin_api::{MediaSource, RichMediaItem};
        let input = RichMedia::baru("Podcast pilihan dari Artis.")
            .item(RichMediaItem::audio(
                MediaSource::bytes(b"audio".to_vec()),
                "sandbox://workspace/your_files/jarvis/track-1.mp3",
                "Lagu — Artis",
            ))
            .item(RichMediaItem::image(
                MediaSource::bytes(b"cover".to_vec()),
                "sandbox://workspace/podcasts/podcast-track-1/cover/cover.jpg",
                "Custom Cover",
            ));
        let uploads = vec![
            UploadedRichMedia {
                file_sha256: [1; 32],
                media_key: [2; 32],
                file_enc_sha256: [3; 32],
                direct_path: "/direct/audio".into(),
                media_key_timestamp: 1_700_000_000,
                file_length: 1234,
            },
            UploadedRichMedia {
                file_sha256: [4; 32],
                media_key: [5; 32],
                file_enc_sha256: [6; 32],
                direct_path: "/direct/cover".into(),
                media_key_timestamp: 1_700_000_001,
                file_length: 567,
            },
        ];
        (input, uploads)
    }

    #[test]
    fn rich_media_payload_carries_media_metadata_and_envelope() {
        let (input, uploads) = rich_media_sample();
        let msg = rich_media_to_message(&input, &uploads);
        let ci = inner_context(&msg);
        assert_eq!(ci.forwarding_score, Some(2));
        assert_eq!(ci.is_forwarded, Some(true));
        assert_eq!(
            ci.forward_origin,
            Some(wa::context_info::ForwardOrigin::UGC)
        );
        assert_eq!(bot_jid(&msg).as_deref(), Some("1807055946647697@bot"));
        let sharing = ci
            .bot_message_sharing_info
            .as_option()
            .expect("botMessageSharingInfo");
        assert_eq!(sharing.forward_score, Some(2));

        let parsed = unified_json(&msg);
        let response_id = parsed["response_id"].as_str().unwrap();
        assert_eq!(response_id.len(), 12);
        let sections = parsed["sections"].as_array().unwrap();
        assert_eq!(sections.len(), 4);
        assert_eq!(
            sections[0]["view_model"]["primitive"]["text"],
            "Podcast pilihan dari Artis."
        );
        assert_eq!(
            sections[1]["view_model"]["primitive"]["text"],
            "Audio: \u{2068}Lagu — Artis\u{2069}"
        );
        assert_eq!(
            sections[2]["view_model"]["primitive"]["text"],
            "Photo: \u{2068}Custom Cover\u{2069}"
        );
        assert_eq!(
            sections[3]["view_model"]["primitive"]["text"],
            "Media in this message can be viewed in \u{2068}WhatsApp\u{2069} on a device that supports it."
        );

        let passthrough = &parsed["passthrough_payload"];
        assert_eq!(passthrough["__typename"], "iEnzCommandTestAuthJobFetch");
        assert_eq!(passthrough["envelope_schema_version"], "1");
        let envelope: serde_json::Value =
            serde_json::from_str(passthrough["jarvis_envelope"].as_str().unwrap()).unwrap();
        assert_eq!(envelope["envelope_version"], 1);
        let audio_path = input.items[0].path.as_str();
        assert_eq!(
            envelope["file_metadata"][audio_path]["encrypted_media"]["media_type"],
            "audio"
        );
        assert_eq!(
            envelope["file_metadata"][audio_path]["encrypted_media"]["direct_path"],
            "/direct/audio"
        );
        assert_eq!(envelope["file_metadata"][audio_path]["size_bytes"], 1234);
        assert_eq!(
            envelope["file_metadata"][audio_path]["filename"],
            "track-1.mp3"
        );
        assert_eq!(
            envelope["file_metadata"][input.items[1].path.as_str()]["encrypted_media"]["media_type"],
            "image"
        );
        assert_eq!(
            envelope["file_metadata"][input.items[1].path.as_str()]["filename"],
            "cover.jpg"
        );
        let expected_display = format!(
            "Podcast pilihan dari Artis.\n\n![Lagu — Artis]({})\n\n![Custom Cover]({})",
            input.items[0].path, input.items[1].path
        );
        assert_eq!(
            envelope["stream_event_row"]["display_text"],
            expected_display
        );
        assert_eq!(
            envelope["stream_event_row"]["event_name"],
            "message.assistant"
        );

        let outer = outer(&msg);
        assert_eq!(outer.message_secret.as_deref().map(<[u8]>::len), Some(32));
        let meta = bot_metadata(&msg);
        assert!(meta.verification_metadata.as_option().is_some());
        let list = meta
            .unified_response_mutation
            .as_option()
            .unwrap()
            .media_details_metadata_list
            .clone();
        assert_eq!(list.len(), 2);
        let expected_url = format!(
            "jarvis-media://{}",
            sha256_hex(input.items[0].path.as_bytes())
        );
        assert_eq!(
            list[0].id.as_deref(),
            Some(sha256_hex(expected_url.as_bytes()).as_str())
        );
        let mut expected_media = BotMediaMetadata::default();
        expected_media.file_sha256 = Some(STANDARD.encode([1u8; 32]));
        expected_media.media_key = Some(STANDARD.encode([2u8; 32]));
        expected_media.file_enc_sha256 = Some(STANDARD.encode([3u8; 32]));
        expected_media.direct_path = Some("/direct/audio".into());
        expected_media.media_key_timestamp = Some(1_700_000_000);
        expected_media.mimetype = Some("audio/mpeg".into());
        assert_eq!(list[0].high_res_media.as_option(), Some(&expected_media));
        assert_eq!(list[0].preview_media.as_option(), Some(&expected_media));

        let limit = outer.limit_sharing_v2.as_option().expect("limitSharingV2");
        assert_eq!(limit.sharing_limited, Some(false));
        assert_eq!(
            limit.trigger,
            Some(wa::limit_sharing::TriggerType::CHAT_SETTING)
        );
        assert_eq!(limit.initiated_by_me, Some(true));
    }
}
