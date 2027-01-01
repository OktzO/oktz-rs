//! `replyVariant` — variasi bentuk balasan berdasarkan setting `replyVariant`.
//!
//! Satu setting, dua belas bentuk pesan yang berbeda. Perbedaannya bukan hanya
//! nama field tetapi isi yang dilihat user: dokumen `package.json` dengan kutipan
//! kontak (varian 2), video GIF (3), link preview (4), teks dengan order palsu
//! (5), order card `WXX`/`CONTOL` (9), tagihan (10), favicon MMS (11). Karena
//! tampilan klien bergantung pada field wire tersebut, tiap varian punya builder
//! sendiri.
//!
//! # Matriks varian
//!
//! | varian | wire | kutipan | thumbnail | `forwardingScore` |
//! |---|---|---|---|---|
//! | 1 `Basic` | teks biasa | pemicu | — | — |
//! | 2 `DocumentContact` | dokumen + kontak palsu | kontak palsu | srt/foto2 | — |
//! | 3 `GifVideo` | video `gifPlayback` | pemicu | — | — |
//! | 4 `LinkPreview` | preview link | pemicu | srt/foto | 9 |
//! | 5 `FakeOrderQuote` | teks + order palsu | order palsu | srt/foto | — |
//! | 6 `TriggerDocument` | dokumen | pemicu | srt/foto2 | — |
//! | 7 `LocationCard` | viewOnce + kartu lokasi | — | srt/foto | 9 |
//! | 8 `SignupCard` | viewOnce + tombol signup | order palsu | srt/foto | 999 |
//! | 9 `Order` | `orderMessage` | pemicu (pesan asli) | srt/foto | — |
//! | 10 `Payment` | `requestPaymentMessage` | pemicu (di catatan) | — | — |
//! | 11 `FaviconPreview` | preview + favicon MMS | kontak palsu | srt/foto | 999 |
//! | 12 `OrderOfficial` | `orderMessage` | pemicu (pesan asli) | srt/foto | — |
//!
//! # Aturan dispatch
//!
//! 1. Hanya angka bulat 2..12 yang memilih builder khusus. `0`, `1`, pecahan,
//!    dan nilai di luar rentang jatuh ke [`ReplyVariant::Basic`]. String angka
//!    diterima karena setting dapat tersimpan sebagai string.
//! 2. Hanya balasan berbentuk teks yang memakai varian; kartu, tabel, dan media
//!    memiliki jalur render sendiri.
//!
//! Thumbnail di-resize ke JPEG baseline 300×300 lewat `oktz_plugin_api::gambar`
//! sebelum ditanam ke wire; byte mentah progressive/besar dapat ditolak klien.
//! Gagal decode memakai byte mentah sebagai fallback.

use std::path::{Path, PathBuf};

use oktz_core::config::Runtime;
use whatsapp_rust::prelude::wa;
use whatsapp_rust::wacore::proto_helpers::MessageBuilderExt;
use whatsapp_rust::waproto::protobuf::MessageField;
use whatsapp_rust::waproto::whatsapp::context_info::ForwardedNewsletterMessageInfo;
use whatsapp_rust::waproto::whatsapp::message::extended_text_message::PreviewType;
use whatsapp_rust::waproto::whatsapp::message::interactive_message::InteractiveMessage as ImOneof;
use whatsapp_rust::waproto::whatsapp::message::interactive_message::header::Media as HeaderMedia;
use whatsapp_rust::waproto::whatsapp::message::interactive_message::native_flow_message::NativeFlowButton;
use whatsapp_rust::waproto::whatsapp::message::interactive_message::{Body, Header};
use whatsapp_rust::waproto::whatsapp::message::order_message::{OrderStatus, OrderSurface};

use crate::pipeline::{MediaKind, PendingMedia, QuoteSource, Rendered, ReplyTarget, context_info};

/// Nama dokumen varian 2 dan 6, dibaca dari direktori kerja.
const PAKET_JSON: &str = "package.json";

/// Mimetype dokumen varian 2 dan 6.
const MIME_DOKUMEN: &str = "image/png";

/// Ukuran dokumen palsu yang tampil di judul dokumen varian 2 dan 6.
const FILE_LENGTH_DOKUMEN: u64 = 99_999_999_999_999;

/// vCard kontak palsu varian 2 dengan nomor `13135550002`.
const VCARD_KONTAK_PALSU: &str = "BEGIN:VCARD\nVERSION:3.0\nN:XL;ttname,;;;\nFN:ttname\nitem1.TEL;waid=13135550002:+1 (313) 555-0002\nitem1.X-ABLabel:Ponsel\nEND:VCARD";

/// Emoji karang untuk nama tampilan kontak palsu varian 2.
const EMAIL_BATU_KARANG: &str = "\u{1fab8}";

/// Alamat lokasi palsu varian 7.
const ALAMAT_BOT: &str = "Bot Wa Multi Device";

/// `forwardingScore` varian 4 dan 7.
const SKOR_LINK: u32 = 9;

/// `forwardingScore` varian 8 dan 11.
const SKOR_KARTU: u32 = 999;

/// Path aset cadangan jika `Runtime::assets` tidak mengisi nama tersebut.
const FOTO: &str = "./assets/image/foto.jpeg";
const FOTO2: &str = "./assets/image/foto2.jpeg";
const MP4: &str = "./assets/video/mp4.mp4";

/// Varian balasan yang dipilih dari setting `replyVariant`. Hanya angka bulat
/// 2..12 yang memiliki builder khusus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyVariant {
    /// Balasan teks biasa; juga fallback untuk nilai tidak dikenal.
    Basic,
    /// 2 — dokumen `package.json` dengan kutipan kontak palsu.
    DocumentContact,
    /// 3 — video `gifPlayback`.
    GifVideo,
    /// 4 — link preview (`sendPreview`).
    LinkPreview,
    /// 5 — teks dengan kutipan order palsu.
    FakeOrderQuote,
    /// 6 — dokumen dengan kutipan pemicu.
    TriggerDocument,
    /// 7 — kartu lokasi dalam `viewOnceMessage`.
    LocationCard,
    /// 8 — kartu signup dalam `viewOnceMessage`.
    SignupCard,
    /// 9 — `orderMessage` (jalan yang aktif di deployment).
    Order,
    /// 10 — `requestPaymentMessage`.
    Payment,
    /// 11 — preview link dengan `faviconMMSMetadata`.
    FaviconPreview,
    /// 12 — `orderMessage` dengan `participant` akun resmi WhatsApp.
    OrderOfficial,
}

/// Baca `replyVariant` dari setting JSON yang sudah dimuat. Menerima angka
/// bulat, angka float integral seperti `2.0`, dan string angka yang di-trim.
/// Nilai 2..12 dipetakan ke variannya; pecahan, string non-angka, dan angka
/// di luar rentang jatuh ke [`ReplyVariant::Basic`].
pub fn variant_from_value(value: &serde_json::Value) -> ReplyVariant {
    let angka = value
        .as_f64()
        .filter(|f| f.fract() == 0.0 && f.is_finite())
        .map(|f| f as i64)
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<i64>().ok()));
    match angka {
        Some(2) => ReplyVariant::DocumentContact,
        Some(3) => ReplyVariant::GifVideo,
        Some(4) => ReplyVariant::LinkPreview,
        Some(5) => ReplyVariant::FakeOrderQuote,
        Some(6) => ReplyVariant::TriggerDocument,
        Some(7) => ReplyVariant::LocationCard,
        Some(8) => ReplyVariant::SignupCard,
        Some(9) => ReplyVariant::Order,
        Some(10) => ReplyVariant::Payment,
        Some(11) => ReplyVariant::FaviconPreview,
        Some(12) => ReplyVariant::OrderOfficial,
        _ => ReplyVariant::Basic,
    }
}

pub fn variant_from(settings: &serde_json::Value) -> ReplyVariant {
    variant_from_value(
        settings
            .get("replyVariant")
            .unwrap_or(&serde_json::Value::Null),
    )
}

/// `true` kalau varian ini punya builder sendiri (`Basic` tidak).
pub fn needs_custom_render(variant: ReplyVariant) -> bool {
    !matches!(variant, ReplyVariant::Basic)
}

/// Semua data yang dibutuhkan builder varian: teks balasan, mention, target
/// pemicu, config, dan thumbnail srt opsional.
pub struct VariantInput<'a> {
    pub text: &'a str,
    pub mentions: &'a [String],
    pub target: &'a ReplyTarget,
    pub config: &'a Runtime,
    pub srt_enabled: bool,
    pub srt_image: Option<&'a [u8]>,
}

/// Hasil render: pesan wire siap kirim, atau media yang harus di-upload dulu.
///
/// Varian 2/3/4/6/11 membutuhkan upload media terlebih dahulu sehingga
/// menghasilkan `PendingMedia`; varian lain langsung menghasilkan `wa::Message`.
/// Pipeline yang memutuskan jalur kirim.
#[derive(Debug)]
// `Wire` membawa `wa::Message` yang jauh lebih besar dari `PendingMedia`.
// Boxing akan menambah alokasi pada setiap render balasan dan mengubah API
// publik crate ini, jadi selisih ukuran dibiarkan.
#[allow(clippy::large_enum_variant)]
pub enum VariantRender {
    Wire(wa::Message),
    Media(PendingMedia),
}

/// Render varian. `None` hanya untuk [`ReplyVariant::Basic`] — pemanggil
/// sudah memastikan varian itu tidak pernah masuk sini.
pub fn render(variant: ReplyVariant, input: &VariantInput<'_>) -> Option<VariantRender> {
    let media = |p: PendingMedia| Some(VariantRender::Media(p));
    match variant {
        ReplyVariant::Basic => None,
        ReplyVariant::DocumentContact => media(dokumen(input, Some(kontak_palsu(input)))),
        ReplyVariant::GifVideo => media(video(input)),
        ReplyVariant::LinkPreview => media(link_preview(input)),
        ReplyVariant::FakeOrderQuote => Some(VariantRender::Wire(order_palsu_teks(input))),
        ReplyVariant::TriggerDocument => media(dokumen(input, input.target.quote.clone())),
        ReplyVariant::LocationCard => Some(VariantRender::Wire(kartu_lokasi(input))),
        ReplyVariant::SignupCard => Some(VariantRender::Wire(kartu_signup(input))),
        ReplyVariant::Order => Some(VariantRender::Wire(order(input))),
        ReplyVariant::Payment => Some(VariantRender::Wire(pembayaran(input))),
        ReplyVariant::FaviconPreview => media(favicon(input)),
        ReplyVariant::OrderOfficial => Some(VariantRender::Wire(order_resmi(input))),
    }
}

// ---------------------------------------------------------------------------
// pembantu bersama
// ---------------------------------------------------------------------------

/// Baca aset dari `config.assets` atau path bawaan. File hilang menghasilkan
/// byte kosong, bukan panic.
fn asset(config: &Runtime, nama: &str, bawaan: &str) -> Vec<u8> {
    let path = config.assets.get(nama).unwrap_or(bawaan);
    std::fs::read(path).unwrap_or_default()
}

/// Ambil `srt_image` jika aktif dan tersedia; selain itu baca aset cadangan.
fn thumbnail(input: &VariantInput<'_>, nama: &str, bawaan: &str) -> Vec<u8> {
    let bytes = if input.srt_enabled
        && let Some(b) = input.srt_image
    {
        b.to_vec()
    } else {
        asset(input.config, nama, bawaan)
    };
    // Resize ke JPEG baseline 300×300; decode gagal memakai byte mentah.
    match oktz_plugin_api::gambar::sharp(&bytes) {
        Ok(g) => g.ubah_ukuran(300, 300).ke_jpeg(80).unwrap_or(bytes),
        Err(_) => bytes,
    }
}

/// Nama bot dari config; fallback "Bot".
fn nama_bot(config: &Runtime) -> String {
    if config.bot.name.is_empty() {
        "Bot".into()
    } else {
        config.bot.name.clone()
    }
}

/// String kosong menjadi `None` agar field tidak ditulis ke proto.
fn jid_atau_kosong(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_string())
}

/// Daftar mention diteruskan dari pemanggil, yang menghitungnya dari jenis
/// balasan (`mentions_of_reply` di pipeline).
fn mentions(input: &VariantInput<'_>) -> Vec<String> {
    input.mentions.to_vec()
}

/// `contextInfo` dengan mention dan kutipan pemicu.
fn context_kutipan(input: &VariantInput<'_>) -> wa::ContextInfo {
    context_info(&mentions(input), input.target.quote.as_ref())
}

/// Bagian lokal JID sebelum `@`.
fn nomor(sender: &str) -> &str {
    sender.split('@').next().unwrap_or("")
}

// ---------------------------------------------------------------------------
// varian 2 & 6 — dokumen `package.json`
// ---------------------------------------------------------------------------

/// Kontak palsu varian 2: participant `0@s.whatsapp.net`, display name bot,
/// dan vCard dengan nomor `13135550002`.
fn kontak_palsu(input: &VariantInput<'_>) -> QuoteSource {
    let mut msg = wa::Message::default();
    msg.contact_message = MessageField::some({
        let mut c = wa::message::ContactMessage::default();
        c.display_name = Some(format!("{EMAIL_BATU_KARANG} {}", nama_bot(input.config)));
        c.vcard = Some(VCARD_KONTAK_PALSU.to_string());
        c
    });
    QuoteSource {
        stanza_id: String::new(),
        participant: Some("0@s.whatsapp.net".into()),
        message: Box::new(msg),
    }
}

/// Varian 2 dan 6 memakai isi dokumen yang sama; yang berbeda hanya kutipan.
/// Thumbnail diambil dari `srt_image` atau aset `foto2`, lalu di-resize.
fn dokumen(input: &VariantInput<'_>, quote: Option<QuoteSource>) -> PendingMedia {
    PendingMedia {
        kind: MediaKind::Document,
        source: oktz_plugin_api::MediaSource::bytes(std::fs::read(PAKET_JSON).unwrap_or_default())
            .with_mimetype(MIME_DOKUMEN),
        caption: input.text.to_string(),
        mentions: mentions(input),
        quote,
        gif_playback: false,
        ptt: false,
        file_name: Some(nama_bot(input.config)),
        jpeg_thumbnail: Some(thumbnail(input, "foto2", FOTO2)),
        file_length: Some(FILE_LENGTH_DOKUMEN),
        preview: None,
        sticker: None,
        sticker_pack: None,
        width: None,
        height: None,
        duration_seconds: None,
    }
}

// ---------------------------------------------------------------------------
// varian 3 — video GIF
// ---------------------------------------------------------------------------

/// Video GIF dari aset mp4 dengan `gifPlayback: true` dan kutipan pemicu.
/// `jpeg_thumbnail` sengaja tidak diisi; thumbnail video bukan bagian dari
/// payload varian ini.
fn video(input: &VariantInput<'_>) -> PendingMedia {
    PendingMedia {
        kind: MediaKind::Video,
        source: oktz_plugin_api::MediaSource::path(MP4).with_mimetype("video/mp4"),
        caption: input.text.to_string(),
        mentions: mentions(input),
        quote: input.target.quote.clone(),
        gif_playback: true,
        ptt: false,
        file_name: None,
        jpeg_thumbnail: None,
        file_length: None,
        preview: None,
        sticker: None,
        sticker_pack: None,
        width: None,
        height: None,
        duration_seconds: None,
    }
}

// ---------------------------------------------------------------------------
// varian 4 — link preview
// ---------------------------------------------------------------------------

/// Link preview varian 4: teks berawalan website, `previewType: NONE`,
/// `forwardingScore` 9, metadata saluran dengan `server_message_id` acak.
fn link_preview(input: &VariantInput<'_>) -> PendingMedia {
    let website = if input.config.info.website.is_empty() {
        "https://github.com"
    } else {
        input.config.info.website.as_str()
    };
    let mut ci = context_kutipan(input);
    ci.is_forwarded = Some(true);
    ci.forwarding_score = Some(SKOR_LINK);
    ci.forwarded_newsletter_message_info = MessageField::some(newsletter_info(
        input,
        nama_saluran_atau_bot(input.config),
        true,
    ));

    let mut ext = wa::message::ExtendedTextMessage::default();
    ext.text = Some(format!("{website}\n\n{}", input.text));
    ext.matched_text = Some(website.to_string());
    // `canonicalUrl` hanya ada di ConsumerApplication.ExtendedTextMessage;
    // `matched_text` membawa URL yang sama pada Message.ExtendedTextMessage.
    ext.title = Some(nama_bot(input.config));
    ext.description = Some(format!(
        "Pengembang: {} | Versi: {}",
        input.config.bot.developer, input.config.bot.version
    ));
    ext.preview_type = Some(PreviewType::NONE);
    ext.jpeg_thumbnail = Some(thumbnail(input, "foto", FOTO));
    ext.context_info = MessageField::some(ci);

    let bytes = ext.jpeg_thumbnail.clone().unwrap_or_default();
    PendingMedia {
        kind: MediaKind::Image,
        source: oktz_plugin_api::MediaSource::bytes(bytes.clone()),
        caption: String::new(),
        mentions: Vec::new(),
        quote: None,
        gif_playback: false,
        ptt: false,
        file_name: None,
        jpeg_thumbnail: None,
        file_length: None,
        preview: Some(crate::pipeline::PendingPreview {
            message: {
                let mut m = wa::Message::default();
                m.extended_text_message = MessageField::some(ext);
                m
            },
            bytes,
            src: None,
            favicon: false,
        }),
        sticker: None,
        sticker_pack: None,
        width: None,
        height: None,
        duration_seconds: None,
    }
}

// ---------------------------------------------------------------------------
// varian 5 — teks dengan order palsu
// ---------------------------------------------------------------------------

/// Varian 5: balasan teks biasa dengan kutipan `orderMessage` palsu berisi
/// nilai statis.
fn order_palsu_teks(input: &VariantInput<'_>) -> wa::Message {
    let order = {
        let mut o = wa::message::OrderMessage::default();
        o.order_id = Some("123456".into());
        o.thumbnail = Some(thumbnail(input, "foto", FOTO));
        o.item_count = Some(999);
        o.status = Some(OrderStatus::Inquiry);
        o.surface = Some(OrderSurface::Catalog);
        o.message = Some(nama_bot(input.config));
        o.order_title = Some("System Notification".into());
        o.seller_jid = Some("0@s.whatsapp.net".into());
        o.token = Some("ARU1+".into());
        o.total_amount1000 = Some(1_000_000);
        o.total_currency_code = Some("IDR".into());
        // V9 (order yang dirender klien) memakai messageVersion 1; tanpa ini
        // kutipan order palsu V5 diabaikan klien dan balasan tampak teks polos.
        o.message_version = Some(1);
        o
    };
    let mut msg = wa::Message::default();
    msg.order_message = MessageField::some(order);
    let quote = QuoteSource {
        stanza_id: String::new(),
        participant: Some("0@s.whatsapp.net".into()),
        message: Box::new(msg),
    };
    crate::pipeline::text_message(input.text, &mentions(input), Some(&quote))
}

// ---------------------------------------------------------------------------
// varian 7 — kartu lokasi
// ---------------------------------------------------------------------------

/// Kartu lokasi varian 7 dalam `viewOnceMessage`: header `locationMessage`,
/// body teks, context ter-forward score 9. `messageContextInfo` sengaja kosong
/// tanpa `deviceListMetadata` dan `messageSecret`.
fn kartu_lokasi(input: &VariantInput<'_>) -> wa::Message {
    let mut ci = context_kutipan(input);
    ci.is_forwarded = Some(true);
    ci.forwarding_score = Some(SKOR_LINK);

    // LocationMessage dipakai langsung karena latitude/longitude/name/address
    // berada di tipe ini, bukan di ConsumerApplication.Location.
    let lokasi = {
        let mut l = wa::message::LocationMessage::default();
        l.degrees_latitude = Some(0.0);
        l.degrees_longitude = Some(0.0);
        l.name = Some(nama_bot(input.config));
        l.address = Some(ALAMAT_BOT.to_string());
        l.jpeg_thumbnail = Some(thumbnail(input, "foto", FOTO));
        l
    };
    let mut inner_msg = wa::message::InteractiveMessage::default();
    inner_msg.header = MessageField::some({
        let mut h = Header::default();
        h.has_media_attachment = Some(true);
        h.media = Some(HeaderMedia::LocationMessage(Box::new(lokasi)));
        h
    });
    inner_msg.body = MessageField::some({
        let mut b = Body::default();
        b.text = Some(input.text.to_string());
        b
    });
    inner_msg.context_info = MessageField::some(ci);
    inner_msg.interactive_message = Some(ImOneof::NativeFlowMessage(Box::new({
        // Bentuk kanonis nativeFlow: messageVersion 1 + params "{}".
        let mut nf = wa::message::interactive_message::NativeFlowMessage::default();
        nf.message_version = Some(1);
        nf.message_params_json = Some("{}".into());
        nf
    })));
    let mut inner = wa::Message::default();
    inner.message_context_info = MessageField::some(wa::MessageContextInfo::default());
    inner.interactive_message = MessageField::some(inner_msg);
    let mut out = wa::Message::default();
    out.view_once_message = MessageField::some({
        let mut fpm = wa::message::FutureProofMessage::default();
        fpm.message = MessageField::some(inner);
        fpm
    });
    out
}

// ---------------------------------------------------------------------------
// varian 8 — kartu signup
// ---------------------------------------------------------------------------

/// Kartu signup varian 8: tombol `inapp_signup`, header nama bot, dan
/// `quotedMessage` berisi `orderMessage` dengan body mentah pemicu.
fn kartu_signup(input: &VariantInput<'_>) -> wa::Message {
    let order = {
        let mut o = wa::message::OrderMessage::default();
        o.order_id = Some("8999999999999".into());
        o.thumbnail = Some(thumbnail(input, "foto", FOTO));
        o.item_count = Some(999);
        o.status = Some(OrderStatus::Inquiry);
        o.surface = Some(OrderSurface::Catalog);
        o.message = Some(input.target.body.clone());
        o.order_title = Some("blablabla".into());
        o.seller_jid = Some("0@s.whatsapp.net".into());
        o.total_amount1000 = Some(0);
        o.total_currency_code = Some("IDR".into());
        o
    };
    let ci = {
        let mut c = wa::ContextInfo::default();
        c.mentioned_jid = mentions(input);
        c.participant = jid_atau_kosong(&input.target.sender);
        c.quoted_message = MessageField::some({
            let mut q = wa::Message::default();
            q.order_message = MessageField::some(order);
            q
        });
        c.remote_jid = jid_atau_kosong(&input.target.chat);
        c.forwarding_score = Some(SKOR_KARTU);
        c.is_forwarded = Some(true);
        c
    };
    let mut interactive = wa::message::InteractiveMessage::default();
    interactive.header = MessageField::some({
        let mut h = Header::default();
        h.title = Some(nama_bot(input.config));
        h
    });
    interactive.body = MessageField::some({
        let mut b = Body::default();
        b.text = Some(input.text.to_string());
        b
    });
    interactive.context_info = MessageField::some(ci);
    interactive.interactive_message = Some(ImOneof::NativeFlowMessage(Box::new({
        let mut nf = wa::message::interactive_message::NativeFlowMessage::default();
        nf.buttons = vec![{
            let mut btn = NativeFlowButton::default();
            btn.name = Some("inapp_signup".into());
            btn.button_params_json = Some("{}".into());
            btn
        }];
        // Bentuk kanonis nativeFlow: messageVersion 1 + params "{}".
        nf.message_version = Some(1);
        nf.message_params_json = Some("{}".into());
        nf
    })));
    let mut inner = wa::Message::default();
    // Amplop viewOnce interactive wajib membawa messageContextInfo +
    // deviceListMetadata; tanpa ini kiriman ditolak.
    inner.message_context_info = MessageField::some({
        let mut mci = wa::MessageContextInfo::default();
        mci.device_list_metadata = MessageField::some(wa::DeviceListMetadata::default());
        mci.device_list_metadata_version = Some(2);
        mci
    });
    inner.interactive_message = MessageField::some(interactive);
    let mut out = wa::Message::default();
    out.view_once_message = MessageField::some({
        let mut fpm = wa::message::FutureProofMessage::default();
        fpm.message = MessageField::some(inner);
        fpm
    });
    out
}

// ---------------------------------------------------------------------------
// varian 9 — orderMessage
// ---------------------------------------------------------------------------

/// Order varian 9: `orderMessage` langsung tanpa `viewOnceMessage` dan tanpa
/// node `biz`. `participant` adalah pengirim pemicu, dan `quotedMessage` adalah
/// pesan pemicu apa adanya; jika tidak ada, dipakai teks pemicu.
fn order(input: &VariantInput<'_>) -> wa::Message {
    let mut ci = context_info(&mentions(input), None);
    ci.participant = jid_atau_kosong(&input.target.sender);
    ci.quoted_message = MessageField::some(match &input.target.trigger_message {
        Some(m) => (**m).clone(),
        None => wa::Message::text(&input.target.text),
    });

    let mut msg = wa::Message::default();
    msg.order_message = MessageField::some({
        let mut o = wa::message::OrderMessage::default();
        o.order_id = Some("WXX".into());
        o.thumbnail = Some(thumbnail(input, "foto", FOTO));
        o.item_count = Some(1);
        o.status = Some(OrderStatus::Inquiry);
        o.surface = Some(OrderSurface::Catalog);
        o.message = Some(input.text.to_string());
        o.order_title = Some("CONTOL".into());
        o.token = Some("SDsdafma".into());
        o.total_amount1000 = Some(0);
        o.total_currency_code = Some("IDR".into());
        o.message_version = Some(1);
        o.context_info = MessageField::some(ci);
        o
    });
    msg
}

/// Varian 12: `orderMessage` seperti varian 9 dengan `participant` akun
/// resmi WhatsApp (`0@s.whatsapp.net`), bukan pengirim pemicu.
fn order_resmi(input: &VariantInput<'_>) -> wa::Message {
    let mut ci = context_info(&mentions(input), None);
    ci.participant = Some("0@s.whatsapp.net".into());
    ci.quoted_message = MessageField::some(match &input.target.trigger_message {
        Some(m) => (**m).clone(),
        None => wa::Message::text(&input.target.text),
    });

    let mut msg = wa::Message::default();
    msg.order_message = MessageField::some({
        let mut o = wa::message::OrderMessage::default();
        o.order_id = Some("WXX".into());
        o.thumbnail = Some(thumbnail(input, "foto", FOTO));
        o.item_count = Some(1);
        o.status = Some(OrderStatus::Inquiry);
        o.surface = Some(OrderSurface::Catalog);
        o.message = Some(input.text.to_string());
        o.order_title = Some("CONTOL".into());
        o.token = Some("SDsdafma".into());
        o.total_amount1000 = Some(0);
        o.total_currency_code = Some("IDR".into());
        o.message_version = Some(1);
        o.context_info = MessageField::some(ci);
        o
    });
    msg
}

/// Helper varian 9 untuk pemanggil order9: tanpa pemicu, thumbnail dari
/// pemanggil.
pub fn render_variant_9(text: &str, target: &ReplyTarget, thumbnail: Option<&[u8]>) -> Rendered {
    let mentions = mentions_untuk_target(target);
    let input = VariantInput {
        text,
        mentions: &mentions,
        target,
        config: &Runtime::default(),
        srt_enabled: thumbnail.is_some(),
        srt_image: thumbnail,
    };
    let msg = render(ReplyVariant::Order, &input).and_then(|r| match r {
        VariantRender::Wire(m) => Some(m),
        VariantRender::Media(_) => None,
    });
    Rendered::wire(msg.unwrap_or_else(|| wa::Message::text(text)), Vec::new())
}

/// Mention default berisi sender target jika tidak kosong.
fn mentions_untuk_target(target: &ReplyTarget) -> Vec<String> {
    jid_atau_kosong(&target.sender)
        .map(|s| vec![s])
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// varian 10 — requestPaymentMessage
// ---------------------------------------------------------------------------

/// Varian 10: `requestPaymentMessage` dengan `noteMessage` berupa
/// `extendedTextMessage` dan kutipan pemicu seperti varian 9.
fn pembayaran(input: &VariantInput<'_>) -> wa::Message {
    let mut ci = context_info(&mentions(input), None);
    ci.participant = jid_atau_kosong(&input.target.sender);
    ci.quoted_message = MessageField::some(match &input.target.trigger_message {
        Some(m) => (**m).clone(),
        None => wa::Message::text(&input.target.text),
    });
    let note = {
        let mut n = wa::message::ExtendedTextMessage::default();
        n.text = Some(input.text.to_string());
        n.context_info = MessageField::some(ci);
        n
    };
    let mut msg = wa::Message::default();
    msg.request_payment_message = MessageField::some({
        let mut p = wa::message::RequestPaymentMessage::default();
        p.currency_code_iso4217 = Some("IDR".into());
        p.amount1000 = Some(75_000_000);
        p.request_from = Some(
            jid_atau_kosong(&input.target.sender).unwrap_or_else(|| "0@s.whatsapp.net".into()),
        );
        p.note_message = MessageField::some({
            let mut nm = wa::Message::default();
            nm.extended_text_message = MessageField::some(note);
            nm
        });
        p
    });
    msg
}

// ---------------------------------------------------------------------------
// varian 11 — favicon preview
// ---------------------------------------------------------------------------

/// Varian 11: preview link dengan `faviconMMSMetadata` dari upload
/// `thumbnail-link` dan kutipan kontak palsu. Byte favicon memakai thumbnail
/// yang dipilih sendiri oleh helper ini.
fn favicon(input: &VariantInput<'_>) -> PendingMedia {
    let config = input.config;
    let bot = nama_bot(config);

    let mut ci = context_kutipan(input);
    ci.is_forwarded = Some(true);
    ci.forwarding_score = Some(SKOR_KARTU);
    ci.forwarded_newsletter_message_info =
        MessageField::some(newsletter_info(input, config.saluran.name.clone(), false));
    let mut kontak = wa::Message::default();
    kontak.contact_message = MessageField::some({
        let mut c = wa::message::ContactMessage::default();
        c.display_name = Some(bot.clone());
        c.vcard = Some(format!(
            "BEGIN:VCARD\nVERSION:3.0\nFN:{bot}\nTEL;type=CELL;type=VOICE;waid={nomor}:+{nomor}\nEND:VCARD",
            nomor = nomor(&input.target.sender)
        ));
        c
    });
    ci.participant = Some("0@s.whatsapp.net".into());
    ci.quoted_message = MessageField::some(kontak);
    // Kutipan kontak palsu tidak memiliki stanza id; kosongkan stanza_id
    // pemicu agar quote tidak menunjuk pesan asli.
    ci.stanza_id = None;

    let mut ext = wa::message::ExtendedTextMessage::default();
    ext.text = Some(format!("{}\n{}", config.info.website, input.text));
    ext.matched_text = Some(config.info.website.clone());
    ext.title = Some(bot);
    ext.description = Some(format!(
        "Hello {}",
        if input.target.push_name.is_empty() {
            "User"
        } else {
            input.target.push_name.as_str()
        }
    ));
    ext.preview_type = Some(PreviewType::VIDEO);
    ext.jpeg_thumbnail = Some(thumbnail(input, "foto", FOTO));
    ext.context_info = MessageField::some(ci);
    let bytes = ext.jpeg_thumbnail.clone().unwrap_or_default();
    PendingMedia {
        kind: MediaKind::Image,
        source: oktz_plugin_api::MediaSource::bytes(bytes.clone()),
        caption: String::new(),
        mentions: Vec::new(),
        quote: None,
        gif_playback: false,
        ptt: false,
        file_name: None,
        jpeg_thumbnail: None,
        file_length: None,
        preview: Some(crate::pipeline::PendingPreview {
            message: {
                let mut m = wa::Message::default();
                m.extended_text_message = MessageField::some(ext);
                m
            },
            bytes,
            src: None,
            favicon: true,
        }),
        sticker: None,
        sticker_pack: None,
        width: None,
        height: None,
        duration_seconds: None,
    }
}

/// Info saluran untuk varian 4 dan 11. Varian 4 menulis `server_message_id`
/// acak; varian 11 hanya `newsletter_jid`/`newsletter_name`. Nama varian 4
/// memakai nama saluran atau fallback nama bot; varian 11 memakai nama saluran
/// apa adanya.
fn newsletter_info(
    input: &VariantInput<'_>,
    nama: String,
    server_message_id: bool,
) -> ForwardedNewsletterMessageInfo {
    let mut info = ForwardedNewsletterMessageInfo::default();
    info.newsletter_jid = jid_atau_kosong(&input.config.saluran.id);
    info.newsletter_name = jid_atau_kosong(&nama);
    info.server_message_id = server_message_id.then(|| pseudo_random_index(1_000_000) as i32);
    info
}

/// Nama saluran jika tersedia, jika tidak fallback ke nama bot.
fn nama_saluran_atau_bot(config: &Runtime) -> String {
    if !config.saluran.name.is_empty() {
        config.saluran.name.clone()
    } else {
        nama_bot(config)
    }
}

// ---------------------------------------------------------------------------
// srt image
// ---------------------------------------------------------------------------

/// Direktori thumbnail acak di bawah root proyek.
fn srt_dir(root: &Path) -> PathBuf {
    root.join("assets").join("image").join("shuffle")
}

/// Byte thumbnail JPEG 300×300 dari satu file acak di
/// `assets/image/shuffle`, tanpa peduli flag `srt_enabled`. Jika direktori
/// kosong atau tidak terbaca, fallback ke `assets/image/foto.jpeg`. File
/// dipilih acak tiap panggilan tanpa cache agar thumbnail berganti tiap
/// balasan.
pub fn thumbnail_bytes(root: &Path) -> Option<Vec<u8>> {
    let bytes = baca_shuffle(root)?;
    Some(match oktz_plugin_api::gambar::sharp(&bytes) {
        Ok(g) => g.ubah_ukuran(300, 300).ke_jpeg(80).unwrap_or(bytes),
        Err(_) => bytes,
    })
}

/// Byte JPEG 300×300 untuk `jpegThumbnail` kutipan `orderMessage` dari folder
/// shuffle di direktori kerja.
pub fn order_thumbnail() -> Option<Vec<u8>> {
    thumbnail_bytes(&std::env::current_dir().unwrap_or_default())
}

fn baca_shuffle(root: &Path) -> Option<Vec<u8>> {
    let dir = srt_dir(root);
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    matches!(
                        e.to_ascii_lowercase().as_str(),
                        "webp" | "jpg" | "jpeg" | "png"
                    )
                })
            })
            .collect();
        if !files.is_empty() {
            files.sort();
            let idx = pseudo_random_index(files.len());
            if let Ok(b) = std::fs::read(&files[idx]) {
                return Some(b);
            }
        }
    }
    // Shuffle kosong / tidak terbaca: foto.jpeg sebagai cadangan terakhir.
    std::fs::read(root.join("assets").join("image").join("foto.jpeg")).ok()
}

/// Indeks acak 0..len dari splitmix64 ber-seed waktu nanos. Bukan sumber
/// keacakan untuk keamanan.
fn pseudo_random_index(len: usize) -> usize {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut z = nanos.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z % len.max(1) as u64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::{MediaKind, QuoteSource, ReplyTarget};
    use oktz_plugin_api::registry::MediaSource;
    use serde_json::json;
    use whatsapp_rust::wacore::proto_helpers::MessageBuilderExt;

    /// Pemicu uji. `quote.participant` sengaja berbeda dari `sender` untuk
    /// memastikan varian 9/10 memakai sender pemicu, bukan peserta kutipan.
    fn target() -> ReplyTarget {
        ReplyTarget {
            quote: Some(QuoteSource {
                stanza_id: "STANZA7".into(),
                participant: Some("6281@s.whatsapp.net".into()),
                message: Box::new(wa::Message::text("pesan asal")),
            }),
            sender: "6289@s.whatsapp.net".into(),
            chat: "120363@g.us".into(),
            push_name: "Budi".into(),
            body: "body mentah pemicu".into(),
            text: "teks terparsing".into(),
            trigger_message: Some(Box::new(wa::Message::text("pesan asal"))),
            // Tanpa sequence: belum ada kiriman bot sebelumnya di balasan ini.
            previous_sent: None,
            bot_participant: None,
        }
    }

    /// Config default tanpa menyentuh disk.
    fn config() -> Runtime {
        Runtime::from_config()
    }

    /// Thumbnail srt fixture; pemilihan file acak diuji lewat `thumbnail_bytes`.
    fn srt() -> &'static [u8] {
        b"srt-image"
    }

    fn input<'a>(text: &'a str, t: &'a ReplyTarget, cfg: &'a Runtime) -> VariantInput<'a> {
        VariantInput {
            text,
            // Mention diisi pemanggil; test memakai sender target.
            mentions: std::slice::from_ref(&t.sender),
            target: t,
            config: cfg,
            srt_enabled: true,
            srt_image: Some(srt()),
        }
    }

    fn wire(variant: ReplyVariant, i: &VariantInput<'_>) -> wa::Message {
        match render(variant, i) {
            Some(VariantRender::Wire(m)) => m,
            lain => panic!("varian {variant:?} harus jadi pesan wire, dapat {lain:?}"),
        }
    }

    fn media(variant: ReplyVariant, i: &VariantInput<'_>) -> PendingMedia {
        match render(variant, i) {
            Some(VariantRender::Media(p)) => p,
            lain => panic!("varian {variant:?} butuh upload dulu, dapat {lain:?}"),
        }
    }

    fn body_of(m: &wa::Message) -> Option<&str> {
        m.conversation
            .as_deref()
            .or_else(|| m.extended_text_message.as_option()?.text.as_deref())
    }

    fn ctx_of(m: &wa::Message) -> Option<&wa::ContextInfo> {
        m.extended_text_message
            .as_option()?
            .context_info
            .as_option()
    }

    #[test]
    fn variant_missing_zero_or_invalid_string_selects_basic() {
        // Nilai tidak dikenal, non-angka, pecahan, dan di luar rentang
        // memakai balasan teks biasa.
        for nilai in [
            json!({}),
            json!({"replyVariant": 0}),
            json!({"replyVariant": 1}),
            json!({"replyVariant": "abc"}),
            json!({"replyVariant": "9.5"}),
            json!({"replyVariant": ""}),
            json!({"replyVariant": " "}),
            json!({"replyVariant": null}),
            json!({"replyVariant": 2.5}),
            json!({"replyVariant": -3}),
        ] {
            assert_eq!(variant_from(&nilai), ReplyVariant::Basic, "{nilai}");
        }
        assert!(!needs_custom_render(ReplyVariant::Basic));
        let (t, c) = (target(), config());
        assert!(render(ReplyVariant::Basic, &input("hai", &t, &c)).is_none());
    }

    #[test]
    fn variant_string_number_selects_same_as_integer() {
        // Setting dapat tersimpan sebagai string angka; `"9"` setara dengan
        // varian Order.
        assert_eq!(
            variant_from(&json!({ "replyVariant": "9" })),
            ReplyVariant::Order
        );
        assert_eq!(
            variant_from(&json!({ "replyVariant": "2" })),
            ReplyVariant::DocumentContact
        );
        assert_eq!(
            variant_from(&json!({ "replyVariant": " 11 " })),
            ReplyVariant::FaviconPreview
        );
        // String angka di luar 2..12 tetap Basic.
        for nilai in [
            json!({"replyVariant": "0"}),
            json!({"replyVariant": "1"}),
            json!({"replyVariant": "13"}),
        ] {
            assert_eq!(variant_from(&nilai), ReplyVariant::Basic, "{nilai}");
        }
        assert_eq!(
            variant_from(&json!({ "replyVariant": "12" })),
            ReplyVariant::OrderOfficial
        );
    }

    #[test]
    fn variant_only_numbers_2_through_12_dispatch_custom() {
        let harapan = [
            (2, ReplyVariant::DocumentContact),
            (3, ReplyVariant::GifVideo),
            (4, ReplyVariant::LinkPreview),
            (5, ReplyVariant::FakeOrderQuote),
            (6, ReplyVariant::TriggerDocument),
            (7, ReplyVariant::LocationCard),
            (8, ReplyVariant::SignupCard),
            (9, ReplyVariant::Order),
            (10, ReplyVariant::Payment),
            (11, ReplyVariant::FaviconPreview),
            (12, ReplyVariant::OrderOfficial),
        ];
        for (angka, varian) in harapan {
            let dipilih = variant_from(&json!({ "replyVariant": angka }));
            assert_eq!(dipilih, varian, "angka {angka}");
            assert!(needs_custom_render(dipilih), "varian {angka} butuh builder");
        }
        // Angka float integral tetap dipetakan ke variannya.
        assert_eq!(
            variant_from(&json!({ "replyVariant": 2.0 })),
            ReplyVariant::DocumentContact
        );
    }

    #[test]
    fn variant2_document_contact_quote_is_exact_fake_contact() {
        let (t, c) = (target(), config());
        let p = media(ReplyVariant::DocumentContact, &input("hai", &t, &c));
        assert_eq!(p.kind, MediaKind::Document);
        assert_eq!(p.caption, "hai");
        assert_eq!(p.file_name.as_deref(), Some("Oktz Bot"));
        assert_eq!(p.file_length, Some(99_999_999_999_999));
        assert_eq!(p.source.mimetype(), Some("image/png"));
        assert_eq!(p.jpeg_thumbnail.as_deref(), Some(&b"srt-image"[..]));
        assert!(matches!(p.source, MediaSource::Bytes { .. }));
        assert_eq!(p.mentions, vec!["6289@s.whatsapp.net".to_string()]);
        assert!(p.preview.is_none(), "varian 2 tidak upload thumbnail-link");

        let quote = p.quote.as_ref().expect("varian 2 mengutip kontak palsu");
        let kontak = quote
            .message
            .contact_message
            .as_option()
            .expect("kutipan varian 2 = contactMessage");
        assert_eq!(kontak.display_name.as_deref(), Some("🪸 Oktz Bot"));
        let vcard = kontak.vcard.as_deref().expect("vcard wajib terkirim");
        assert!(vcard.starts_with("BEGIN:VCARD\nVERSION:3.0\n"), "{vcard}");
        assert!(
            vcard.contains("item1.TEL;waid=13135550002:+1 (313) 555-0002"),
            "{vcard}"
        );
        assert!(vcard.contains("FN:ttname"), "{vcard}");
        assert_eq!(quote.participant.as_deref(), Some("0@s.whatsapp.net"));
    }

    #[test]
    fn variant3_gif_video_carries_caption_and_trigger_quote() {
        let (t, c) = (target(), config());
        let p = media(ReplyVariant::GifVideo, &input("hai", &t, &c));
        assert_eq!(p.kind, MediaKind::Video);
        assert!(p.gif_playback, "gifPlayback wajib true");
        assert_eq!(p.caption, "hai");
        assert!(
            matches!(&p.source, MediaSource::Path { path, .. } if path.ends_with("mp4.mp4")),
            "{:?}",
            p.source
        );
        assert!(p.jpeg_thumbnail.is_none(), "varian 3 tidak pakai foto2");
        let quote = p.quote.as_ref().expect("varian 3 mengutip pemicu");
        assert_eq!(quote.stanza_id, "STANZA7");
        assert_eq!(quote.message.conversation.as_deref(), Some("pesan asal"));
    }

    #[test]
    fn variant4_link_preview_forwards_score_nine() {
        let (t, c) = (target(), config());
        let p = media(ReplyVariant::LinkPreview, &input("hai", &t, &c));
        let preview = p.preview.as_ref().expect("varian 4 upload thumbnail-link");
        assert!(
            !preview.favicon,
            "varian 4 mengisi preview link, bukan favicon"
        );
        assert_eq!(preview.bytes, b"srt-image".to_vec());

        let ext = preview
            .message
            .extended_text_message
            .as_option()
            .expect("extendedTextMessage");
        assert_eq!(ext.text.as_deref(), Some("https://oktzz.xyz\n\nhai"));
        assert_eq!(ext.matched_text.as_deref(), Some("https://oktzz.xyz"));
        assert_eq!(ext.title.as_deref(), Some("Oktz Bot"));
        assert_eq!(
            ext.description.as_deref(),
            Some("Pengembang: Oktz | Versi: 3.3.1")
        );
        assert_eq!(
            ext.preview_type,
            Some(PreviewType::NONE),
            "previewType NONE"
        );
        assert_eq!(ext.jpeg_thumbnail.as_deref(), Some(&b"srt-image"[..]));

        let ci = ext.context_info.as_option().expect("contextInfo");
        assert_eq!(ci.forwarding_score, Some(9));
        assert_eq!(ci.is_forwarded, Some(true));
        assert_eq!(ci.mentioned_jid, vec!["6289@s.whatsapp.net".to_string()]);
        let info = ci
            .forwarded_newsletter_message_info
            .as_option()
            .expect("forwardedNewsletterMessageInfo");
        assert_eq!(
            info.newsletter_jid.as_deref(),
            Some("120363411617217441@newsletter")
        );
        assert_eq!(
            info.newsletter_name.as_deref(),
            Some("Join saluran resmi Oktz")
        );
        assert!(
            info.server_message_id.is_some(),
            "serverMessageId acak harus terisi"
        );
        // Kutipan pemicu dari pipeline.
        assert_eq!(ci.participant.as_deref(), Some("6281@s.whatsapp.net"));
        assert_eq!(ci.stanza_id.as_deref(), Some("STANZA7"));
        assert!(ci.quoted_message.as_option().is_some());
    }

    #[test]
    fn variant5_fake_order_uses_static_wire_values() {
        let (t, c) = (target(), config());
        let msg = wire(ReplyVariant::FakeOrderQuote, &input("hai", &t, &c));
        assert_eq!(body_of(&msg), Some("hai"), "varian 5 tetap kirim teks");
        let ci = ctx_of(&msg).expect("contextInfo");
        let order = ci
            .quoted_message
            .as_option()
            .expect("kutipan varian 5 = orderMessage palsu")
            .order_message
            .as_option()
            .expect("orderMessage");
        assert_eq!(order.order_id.as_deref(), Some("123456"));
        assert_eq!(order.item_count, Some(999));
        assert_eq!(order.status, Some(OrderStatus::INQUIRY));
        assert_eq!(order.surface, Some(OrderSurface::CATALOG));
        assert_eq!(order.message.as_deref(), Some("Oktz Bot"));
        assert_eq!(order.order_title.as_deref(), Some("System Notification"));
        assert_eq!(order.seller_jid.as_deref(), Some("0@s.whatsapp.net"));
        assert_eq!(order.token.as_deref(), Some("ARU1+"));
        assert_eq!(order.total_amount1000, Some(1_000_000));
        assert_eq!(order.total_currency_code.as_deref(), Some("IDR"));
        assert_eq!(
            order.message_version,
            Some(1),
            "order palsu perlu messageVersion seperti V9 agar kutipan dirender"
        );
        assert_eq!(order.thumbnail.as_deref(), Some(&b"srt-image"[..]));
        assert_eq!(ci.participant.as_deref(), Some("0@s.whatsapp.net"));
        assert!(ci.stanza_id.is_none(), "order palsu tidak punya stanzaId");
    }

    #[test]
    fn variant6_document_uses_trigger_quote() {
        let (t, c) = (target(), config());
        let p = media(ReplyVariant::TriggerDocument, &input("hai", &t, &c));
        // Isi dokumen identik dengan varian 2...
        assert_eq!(p.kind, MediaKind::Document);
        assert_eq!(p.caption, "hai");
        assert_eq!(p.file_name.as_deref(), Some("Oktz Bot"));
        assert_eq!(p.file_length, Some(99_999_999_999_999));
        assert_eq!(p.source.mimetype(), Some("image/png"));
        assert_eq!(p.jpeg_thumbnail.as_deref(), Some(&b"srt-image"[..]));
        // ...yang berbeda hanya kutipannya: pemicu, bukan kontak palsu.
        let quote = p.quote.as_ref().expect("varian 6 mengutip pemicu");
        assert_eq!(quote.stanza_id, "STANZA7");
        assert_eq!(quote.message.conversation.as_deref(), Some("pesan asal"));
        assert!(quote.message.contact_message.as_option().is_none());
    }

    #[test]
    fn variant7_location_card_has_empty_outer_context() {
        let (t, c) = (target(), config());
        let msg = wire(ReplyVariant::LocationCard, &input("hai", &t, &c));
        let inner = msg
            .view_once_message
            .as_option()
            .expect("viewOnceMessage")
            .message
            .as_option()
            .expect("viewOnceMessage.message");
        // `messageContextInfo: {}` ada tetapi kosong: tanpa deviceListMetadata
        // dan tanpa messageSecret seperti kartu native-flow.
        let outer = inner
            .message_context_info
            .as_option()
            .expect("messageContextInfo wajib ada");
        assert!(
            outer.device_list_metadata.as_option().is_none(),
            "{outer:?}"
        );
        assert!(outer.device_list_metadata_version.is_none());
        assert!(outer.message_secret.is_none());
        assert!(msg.message_context_info.as_option().is_none());

        let im = inner
            .interactive_message
            .as_option()
            .expect("interactiveMessage");
        assert_eq!(
            im.body.as_option().and_then(|b| b.text.as_deref()),
            Some("hai")
        );
        let header = im.header.as_option().expect("header");
        assert_eq!(header.has_media_attachment, Some(true));
        assert!(
            header.title.is_none(),
            "varian 7 tidak menulis header.title"
        );
        match &header.media {
            Some(HeaderMedia::LocationMessage(loc)) => {
                // LocationMessage membawa latitude/name langsung.
                assert_eq!(loc.degrees_latitude, Some(0.0));
                assert_eq!(loc.degrees_longitude, Some(0.0));
                assert_eq!(loc.name.as_deref(), Some("Oktz Bot"));
                assert_eq!(loc.address.as_deref(), Some("Bot Wa Multi Device"));
                // jpegThumbnail sudah di-resize 300×300.
                assert_eq!(loc.jpeg_thumbnail.as_deref(), Some(&b"srt-image"[..]));
            }
            lain => panic!("header media varian 7 harus locationMessage, dapat {lain:?}"),
        }
        let ci = im.context_info.as_option().expect("contextInfo");
        assert_eq!(ci.forwarding_score, Some(9));
        assert_eq!(ci.is_forwarded, Some(true));
        assert_eq!(ci.mentioned_jid, vec!["6289@s.whatsapp.net".to_string()]);
        match im.interactive_message.as_ref().expect("oneof native flow") {
            ImOneof::NativeFlowMessage(nf) => {
                assert!(nf.buttons.is_empty());
                assert_eq!(nf.message_version, Some(1));
                assert_eq!(nf.message_params_json.as_deref(), Some("{}"));
            }
            lain => panic!("varian 7 harus NativeFlowMessage, dapat {lain:?}"),
        }
    }

    #[test]
    fn variant8_signup_card_uses_raw_body_and_sender_participant() {
        let (t, c) = (target(), config());
        let msg = wire(ReplyVariant::SignupCard, &input("balasan", &t, &c));
        let inner = msg
            .view_once_message
            .as_option()
            .expect("viewOnceMessage")
            .message
            .as_option()
            .expect("viewOnceMessage.message");
        // Amplop viewOnce interactive wajib punya messageContextInfo +
        // deviceListMetadata; tanpanya kiriman ditolak.
        let mci = inner
            .message_context_info
            .as_option()
            .expect("varian 8 wajib messageContextInfo");
        assert!(
            mci.device_list_metadata.as_option().is_some(),
            "deviceListMetadata wajib"
        );
        assert_eq!(mci.device_list_metadata_version, Some(2));
        let im = inner
            .interactive_message
            .as_option()
            .expect("interactiveMessage");
        assert_eq!(
            im.header.as_option().and_then(|h| h.title.as_deref()),
            Some("Oktz Bot")
        );
        assert_eq!(
            im.body.as_option().and_then(|b| b.text.as_deref()),
            Some("balasan")
        );
        match im.interactive_message.as_ref().expect("oneof native flow") {
            ImOneof::NativeFlowMessage(nf) => {
                assert_eq!(nf.buttons.len(), 1);
                assert_eq!(nf.buttons[0].name.as_deref(), Some("inapp_signup"));
                assert_eq!(nf.buttons[0].button_params_json.as_deref(), Some("{}"));
                assert_eq!(nf.message_version, Some(1));
                assert_eq!(nf.message_params_json.as_deref(), Some("{}"));
            }
            lain => panic!("varian 8 harus NativeFlowMessage, dapat {lain:?}"),
        }
        let ci = im.context_info.as_option().expect("contextInfo");
        assert_eq!(ci.participant.as_deref(), Some("6289@s.whatsapp.net"));
        assert_eq!(
            ci.remote_jid.as_deref(),
            Some("120363@g.us"),
            "remoteJid harus berisi chat pemicu"
        );
        assert_eq!(ci.forwarding_score, Some(999));
        assert_eq!(ci.is_forwarded, Some(true));
        assert!(ci.stanza_id.is_none(), "varian 8 tidak menulis stanzaId");
        let order = ci
            .quoted_message
            .as_option()
            .expect("quotedMessage")
            .order_message
            .as_option()
            .expect("orderMessage");
        assert_eq!(order.order_id.as_deref(), Some("8999999999999"));
        assert_eq!(order.order_title.as_deref(), Some("blablabla"));
        assert_eq!(
            order.message.as_deref(),
            Some("body mentah pemicu"),
            "message harus memakai body mentah pemicu, bukan teks balasan"
        );
        assert_eq!(order.item_count, Some(999));
        assert_eq!(order.seller_jid.as_deref(), Some("0@s.whatsapp.net"));
        assert_eq!(order.total_amount1000, Some(0));
        assert_eq!(order.total_currency_code.as_deref(), Some("IDR"));
        assert_eq!(order.thumbnail.as_deref(), Some(&b"srt-image"[..]));
    }

    #[test]
    fn variant9_order_participant_is_trigger_sender() {
        let (t, c) = (target(), config());
        let msg = wire(ReplyVariant::Order, &input("hai", &t, &c));
        assert!(
            msg.view_once_message.as_option().is_none(),
            "varian 9 dikirim langsung, tanpa viewOnceMessage"
        );
        let order = msg.order_message.as_option().expect("orderMessage");
        assert_eq!(order.order_id.as_deref(), Some("WXX"));
        assert_eq!(order.item_count, Some(1));
        assert_eq!(order.message.as_deref(), Some("hai"));
        assert_eq!(order.order_title.as_deref(), Some("CONTOL"));
        assert_eq!(order.token.as_deref(), Some("SDsdafma"));
        assert_eq!(order.total_amount1000, Some(0));
        assert_eq!(order.total_currency_code.as_deref(), Some("IDR"));
        assert_eq!(order.message_version, Some(1));
        assert_eq!(order.thumbnail.as_deref(), Some(&b"srt-image"[..]));
        let ci = order.context_info.as_option().expect("contextInfo");
        assert_eq!(
            ci.participant.as_deref(),
            Some("6289@s.whatsapp.net"),
            "participant harus sender pemicu, bukan peserta kutipan (6281)"
        );
        assert_eq!(ci.mentioned_jid, vec!["6289@s.whatsapp.net".to_string()]);
        assert_eq!(
            ci.quoted_message.as_option().expect("quotedMessage"),
            &wa::Message::text("pesan asal"),
            "quotedMessage harus pesan pemicu apa adanya"
        );
        assert!(ci.stanza_id.is_none(), "varian 9 tidak menulis stanzaId");

        // Tanpa pemicu: cadangan conversation berisi teks pemicu.
        let tanpa = ReplyTarget {
            trigger_message: None,
            ..target()
        };
        let msg = wire(ReplyVariant::Order, &input("hai", &tanpa, &c));
        let ci = msg
            .order_message
            .as_option()
            .unwrap()
            .context_info
            .as_option()
            .unwrap();
        assert_eq!(
            ci.quoted_message
                .as_option()
                .unwrap()
                .conversation
                .as_deref(),
            Some("teks terparsing")
        );
    }

    #[test]
    fn variant12_order_official_quotes_official_whatsapp_account() {
        let (t, c) = (target(), config());
        let msg = wire(ReplyVariant::OrderOfficial, &input("hai", &t, &c));
        let order = msg.order_message.as_option().expect("orderMessage");
        assert_eq!(order.order_id.as_deref(), Some("WXX"));
        assert_eq!(order.message.as_deref(), Some("hai"));
        assert_eq!(order.message_version, Some(1));
        let ci = order.context_info.as_option().expect("contextInfo");
        assert_eq!(
            ci.participant.as_deref(),
            Some("0@s.whatsapp.net"),
            "participant akun resmi WhatsApp"
        );
        assert_eq!(
            ci.quoted_message.as_option().expect("quotedMessage"),
            &wa::Message::text("pesan asal")
        );
    }

    #[test]
    fn variant10_payment_note_uses_trigger_sender() {
        let (t, c) = (target(), config());
        let msg = wire(ReplyVariant::Payment, &input("hai", &t, &c));
        let pay = msg
            .request_payment_message
            .as_option()
            .expect("requestPaymentMessage");
        assert_eq!(pay.currency_code_iso4217.as_deref(), Some("IDR"));
        assert_eq!(pay.amount1000, Some(75_000_000));
        assert_eq!(pay.request_from.as_deref(), Some("6289@s.whatsapp.net"));
        let ext = pay
            .note_message
            .as_option()
            .expect("noteMessage")
            .extended_text_message
            .as_option()
            .expect("extendedTextMessage");
        assert_eq!(ext.text.as_deref(), Some("hai"));
        let ci = ext.context_info.as_option().expect("contextInfo");
        assert_eq!(ci.participant.as_deref(), Some("6289@s.whatsapp.net"));
        assert_eq!(ci.mentioned_jid, vec!["6289@s.whatsapp.net".to_string()]);
        assert_eq!(
            ci.quoted_message
                .as_option()
                .unwrap()
                .conversation
                .as_deref(),
            Some("pesan asal")
        );

        // Sender kosong fallback ke 0@s.whatsapp.net dan conversation kosong.
        let kosong = ReplyTarget {
            sender: String::new(),
            trigger_message: None,
            text: String::new(),
            quote: None,
            ..target()
        };
        let msg = wire(ReplyVariant::Payment, &input("hai", &kosong, &c));
        let pay = msg
            .request_payment_message
            .as_option()
            .expect("requestPaymentMessage");
        assert_eq!(pay.request_from.as_deref(), Some("0@s.whatsapp.net"));
        let ci = pay
            .note_message
            .as_option()
            .unwrap()
            .extended_text_message
            .as_option()
            .unwrap()
            .context_info
            .as_option()
            .unwrap();
        assert!(
            ci.participant.is_none(),
            "sender kosong = tanpa participant"
        );
        assert_eq!(
            ci.quoted_message
                .as_option()
                .unwrap()
                .conversation
                .as_deref(),
            Some("")
        );
    }

    #[test]
    fn variant11_favicon_metadata_and_push_name_description() {
        let (t, c) = (target(), config());
        let p = media(ReplyVariant::FaviconPreview, &input("hai", &t, &c));
        let preview = p.preview.as_ref().expect("varian 11 upload favicon dulu");
        assert!(preview.favicon, "varian 11 mengisi faviconMMSMetadata");
        assert_eq!(preview.bytes, b"srt-image".to_vec());

        let ext = preview
            .message
            .extended_text_message
            .as_option()
            .expect("extendedTextMessage");
        assert_eq!(ext.text.as_deref(), Some("https://oktzz.xyz\nhai"));
        assert_eq!(ext.matched_text.as_deref(), Some("https://oktzz.xyz"));
        assert_eq!(ext.title.as_deref(), Some("Oktz Bot"));
        assert_eq!(ext.description.as_deref(), Some("Hello Budi"));
        assert_eq!(
            ext.preview_type,
            Some(PreviewType::VIDEO),
            "previewType VIDEO"
        );
        assert_eq!(ext.jpeg_thumbnail.as_deref(), Some(&b"srt-image"[..]));
        assert!(
            ext.favicon_mms_metadata.as_option().is_none(),
            "favicon baru diisi setelah upload"
        );
        let ci = ext.context_info.as_option().expect("contextInfo");
        assert_eq!(ci.forwarding_score, Some(999));
        assert_eq!(ci.is_forwarded, Some(true));
        let info = ci
            .forwarded_newsletter_message_info
            .as_option()
            .expect("forwardedNewsletterMessageInfo");
        assert_eq!(
            info.newsletter_jid.as_deref(),
            Some("120363411617217441@newsletter")
        );
        assert_eq!(
            info.newsletter_name.as_deref(),
            Some("Join saluran resmi Oktz")
        );
        assert!(
            info.server_message_id.is_none(),
            "varian 11 hanya menulis newsletterJid/newsletterName"
        );
        assert!(
            ci.stanza_id.is_none(),
            "kutipan kontak palsu varian 11 tidak punya stanza id"
        );
        assert_eq!(ci.participant.as_deref(), Some("0@s.whatsapp.net"));
        let kontak = ci
            .quoted_message
            .as_option()
            .expect("quotedMessage")
            .contact_message
            .as_option()
            .expect("contactMessage");
        assert_eq!(kontak.display_name.as_deref(), Some("Oktz Bot"));
        let vcard = kontak.vcard.as_deref().expect("vcard");
        assert!(vcard.contains("FN:Oktz Bot"), "{vcard}");
        assert!(vcard.contains("waid=6289:+6289"), "{vcard}");

        // push_name kosong menjadi "User".
        let tanpa_nama = ReplyTarget {
            push_name: String::new(),
            ..target()
        };
        let p = media(ReplyVariant::FaviconPreview, &input("hai", &tanpa_nama, &c));
        let ext = p
            .preview
            .as_ref()
            .unwrap()
            .message
            .extended_text_message
            .as_option()
            .unwrap();
        assert_eq!(ext.description.as_deref(), Some("Hello User"));
    }

    #[test]
    fn render_variant_nine_still_serves_the_old_order9_caller() {
        // Helper order9 tetap melayani pemanggil varian 9.
        let t = ReplyTarget::default();
        let r = render_variant_9("hai", &t, Some(b"foto"));
        let order = r.message.order_message.as_option().expect("orderMessage");
        assert_eq!(order.order_id.as_deref(), Some("WXX"));
        assert_eq!(order.message.as_deref(), Some("hai"));
        assert_eq!(order.thumbnail.as_deref(), Some(&b"foto"[..]));
        assert!(r.extra_nodes.is_empty(), "tanpa node biz");
    }

    /// JPEG baseline 1×1 sah — sumber byte gambar nyata untuk uji resize.
    const JPEG_UJI: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AKp//2Q==";

    fn root_uji(nama: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("oktz-thumb-{}-{}", nama, std::process::id()));
        let shuffle = root.join("assets").join("image").join("shuffle");
        std::fs::create_dir_all(&shuffle).unwrap();
        std::fs::write(shuffle.join("a.jpeg"), b"AAA").unwrap();
        std::fs::write(root.join("assets").join("image").join("foto.jpeg"), b"FFF").unwrap();
        root
    }

    #[test]
    fn thumbnail_falls_back_when_nothing_is_on_disk() {
        // Root tanpa assets/ menghasilkan None, bukan panic.
        assert_eq!(thumbnail_bytes(Path::new("/tmp/tidak-ada-oktz")), None);
    }

    #[test]
    fn thumbnail_bytes_selalu_dari_shuffle_bukan_foto() {
        // Saat shuffle dan foto.jpeg sama-sama ada, shuffle yang dipakai.
        let root = root_uji("shuffle-menang");
        assert_eq!(thumbnail_bytes(&root).unwrap(), b"AAA");

        // Shuffle kosong -> foto.jpeg menjadi cadangan.
        std::fs::remove_dir_all(root.join("assets").join("image").join("shuffle")).ok();
        assert_eq!(thumbnail_bytes(&root).unwrap(), b"FFF");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn thumbnail_bytes_pilih_acak_beragam() {
        let root = std::env::temp_dir().join(format!("oktz-thumb-acak-{}", std::process::id()));
        let shuffle = root.join("assets").join("image").join("shuffle");
        std::fs::create_dir_all(&shuffle).unwrap();
        for (n, b) in [
            ("a.jpeg", &b"A"[..]),
            ("b.jpeg", &b"B"[..]),
            ("c.jpeg", &b"C"[..]),
        ] {
            std::fs::write(shuffle.join(n), b).unwrap();
        }
        let mut seen = std::collections::HashSet::new();
        for _ in 0..60 {
            seen.insert(thumbnail_bytes(&root).unwrap());
        }
        assert!(
            seen.len() >= 2,
            "tiap balasan harus ganti gambar acak, dapat {seen:?}"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn thumbnail_variant_dikecilkan_jadi_jpeg_300() {
        use base64::Engine;
        let jpeg_asli = base64::engine::general_purpose::STANDARD
            .decode(JPEG_UJI)
            .unwrap();
        let (t, c) = (target(), config());
        let mut i = input("hai", &t, &c);
        i.srt_image = Some(&jpeg_asli);
        let msg = wire(ReplyVariant::Order, &i);
        let thumb = msg
            .order_message
            .as_option()
            .unwrap()
            .thumbnail
            .clone()
            .unwrap();
        assert_ne!(
            thumb, jpeg_asli,
            "thumbnail harus di-encode ulang, bukan byte mentah"
        );
        let g = oktz_plugin_api::gambar::sharp(&thumb).expect("thumbnail harus jpeg sah");
        let m = g.metadata();
        assert_eq!((m.lebar, m.tinggi), (300, 300));
        assert_eq!(m.format, "jpeg");
    }

    #[test]
    fn pseudo_random_index_stays_in_range() {
        for len in 1..32usize {
            for _ in 0..8 {
                assert!(pseudo_random_index(len) < len);
            }
        }
    }

    #[test]
    fn pseudo_random_index_menjangkau_semua_nilai() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..600 {
            seen.insert(pseudo_random_index(3));
        }
        assert_eq!(
            seen.len(),
            3,
            "len=3 harus bisa menghasilkan 0,1,2; dapat {seen:?}"
        );
    }
}
