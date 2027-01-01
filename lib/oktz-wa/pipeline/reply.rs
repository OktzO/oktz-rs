//! Render Reply menjadi wire message.

use super::*;

/// Sumber untuk `Reply::TextQuoted` — pesan yang perlu di-quote.
#[derive(Debug, Clone)]
pub struct QuoteSource {
    pub stanza_id: String,
    pub participant: Option<String>,
    pub message: Box<wa::Message>,
}

impl QuoteSource {
    /// Dari pesan inbound yang memicu: ID stanza, pengirim, dan pesan yang
    /// sudah disiapkan untuk kutipan.
    pub fn from_inbound(m: &InboundMessage) -> Option<Self> {
        Some(Self {
            stanza_id: m.info.id.as_str().to_string(),
            participant: Some(m.info.source.sender.to_string()),
            message: m.message.as_ref().prepare_for_quote(),
        })
    }
}

/// `m` versi pipeline: pemicu (untuk kutipan) + pengirim (untuk mention
/// default) + data mentah yang dibutuhkan builder varian balasan.
///
/// Field di luar `quote`/`sender` dipakai varian kustom yang menulis `chat`,
/// `body`, `text`, `push_name`, dan `trigger_message` langsung ke wire. Tanpa
/// field-field itu, varian 8 akan mengutip teks balasan, bukan teks pemicu —
/// beda yang terlihat user.
#[derive(Debug, Clone, Default)]
pub struct ReplyTarget {
    pub quote: Option<QuoteSource>,
    pub sender: String,
    /// `m.chat` — varian 8 menulisnya sebagai `contextInfo.remoteJid`.
    pub chat: String,
    /// `m.pushName` — varian 11 memakainya di `description`.
    pub push_name: String,
    /// `m.body` — teks MENTAH pemicu (varian 8 `message: m?.body`).
    pub body: String,
    /// `m.text` — teks terparsing (cadangan kutipan varian 9/10).
    pub text: String,
    /// `m.message` — pesan pemicu APA ADANYA, bukan teksnya saja.
    pub trigger_message: Option<Box<wa::Message>>,
    /// Pesan terakhir yang berhasil dikirim di balasan ini — sumber kutipan
    /// [`oktz_plugin_api::Reply::TextQuotedPrevious`].
    ///
    /// Diisi pipeline saat mengirim [`oktz_plugin_api::Reply::Sequence`], lalu
    /// dibaca render untuk balasan berikutnya. `None` di awal; TIDAK diisi dari
    /// pemicu — mengutip pemicu saat datanya tidak ada akan menunjuk pesan
    /// yang salah.
    pub previous_sent: Option<SentMessage>,
    /// JID bot sendiri ([`MessageSender::bot_addressing_jid`]) — dipakai
    /// sebagai `contextInfo.participant` untuk kutipan kiriman bot, bukan
    /// `participant` pemicu. Di grup addressing LID keduanya berbeda.
    pub bot_participant: Option<String>,
}

/// `m` versi pipeline. Satu-satunya cara membuat target supaya tidak ada
/// tempat yang lupa mengirim `sender`.
///
/// Varian teks dengan daftar mention kosong memakai pengirim sebagai mention
/// default. `Reply::TextNoMention` adalah opt-out eksplisit untuk daftar
/// kosong; varian lain dengan daftar kosong memakai default pengirim.
pub(super) fn mentions_of_reply(reply: &Reply, target: &ReplyTarget) -> Vec<String> {
    if let Reply::TextNoMention { .. } = reply.without_mutations() {
        return Vec::new();
    }
    let list = match reply.without_mutations() {
        Reply::Text { mentions, .. }
        | Reply::TextQuoted { mentions, .. }
        | Reply::NoQuote { mentions, .. } => mentions.as_slice(),
        _ => &[],
    };
    if list.is_empty() {
        if target.sender.is_empty() {
            Vec::new()
        } else {
            vec![target.sender.clone()]
        }
    } else {
        list.to_vec()
    }
}

/// `true` kalau balasan ini berbentuk teks murni — satu-satunya bentuk yang
/// mengikuti varian balasan kustom.
///
/// Kartu, tabel, dan media punya wire contract sendiri (`render_reply`), jadi
/// varian kustom tidak boleh menimpanya.
pub(super) fn reply_is_text_like(reply: &Reply) -> bool {
    matches!(
        reply.without_mutations(),
        Reply::Text { .. }
            | Reply::TextQuoted { .. }
            | Reply::NoQuote { .. }
            | Reply::TextNoMention { .. }
    )
}

pub fn reply_target(m: &InboundMessage, sender: &str) -> ReplyTarget {
    let body = extract_body(&m.message).unwrap_or_default();
    ReplyTarget {
        quote: QuoteSource::from_inbound(m),
        sender: sender.to_string(),
        chat: m.info.source.chat.to_string(),
        push_name: m.info.push_name.clone().into(),
        body: body.clone(),
        text: parse_command(&body, &ParseOptions::default()).text,
        trigger_message: Some(Box::new(m.message.as_ref().clone())),
        previous_sent: None,
        bot_participant: None,
    }
}

/// Satu pesan siap kirim.
#[derive(Debug)]
pub struct Rendered {
    /// Berisi kalau reply ini sudah jadi wire-ready. KOSONG persis ketika
    /// [`Self::media`] `Some` — pesan aslinya baru ada setelah byte media
    /// di-upload, jadi tidak boleh dikirim apa adanya.
    pub message: wa::Message,
    /// Extra stanza node — hanya `biz` untuk kartu native-flow.
    pub extra_nodes: Vec<Node>,
    /// Media yang belum di-upload. `Some` = kirim lewat
    /// [`MessageSender::send_media`], bukan [`MessageSender::send`].
    pub media: Option<PendingMedia>,
    /// Kartu native-flow yang belum dirakit jadi proto. `Some` = kirim lewat
    /// [`MessageSender::send_card`].
    pub card: Option<oktz_plugin_api::kartu::Kartu>,
    /// Sticker pack yang belum di-upload.
    pub sticker_pack: Option<PendingStickerPack>,
    /// Media header kartu yang belum di-upload. Some = kartu harus lewat
    /// [`MessageSender::send_card`] supaya header gambarnya terpasang.
    pub card_header_media: Option<PendingMedia>,
    /// Pesan yang perlu dikutip di dalam kartu.
    pub card_quote: Option<QuoteSource>,
    pub rich_media: Option<oktz_plugin_api::RichMedia>,
}

impl Rendered {
    pub(crate) fn wire(message: wa::Message, extra_nodes: Vec<Node>) -> Self {
        Self {
            message,
            extra_nodes,
            media: None,
            card: None,
            card_header_media: None,
            sticker_pack: None,
            card_quote: None,
            rich_media: None,
        }
    }

    /// `false` kalau yang perlu dikirim media. Kalau `false`, `message`
    /// guaranteed terisi.
    pub fn needs_media(&self) -> bool {
        self.media.is_some()
            || self.rich_media.is_some()
            || self.card_header_media.is_some()
            || self.card.as_ref().is_some_and(|k| {
                k.cards
                    .iter()
                    .any(|c| c.header.as_ref().is_some_and(|h| h.media.is_some()))
            })
    }
}

/// Jenis media yang di-upload dan dikirim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Sticker,
    Video,
    Audio,
    Document,
}

impl MediaKind {
    /// Tipe untuk `Client::upload`. Dipisah supaya pemetaan ini bisa diuji
    /// tanpa jaringan.
    pub fn upload_type(self) -> MediaType {
        match self {
            Self::Image => MediaType::Image,
            Self::Sticker => MediaType::Sticker,
            Self::Video => MediaType::Video,
            Self::Audio => MediaType::Audio,
            Self::Document => MediaType::Document,
        }
    }
}

/// Satu balasan media yang menunggu di-upload dan dikirim.
#[derive(Debug, Clone)]
pub struct PendingMedia {
    pub kind: MediaKind,
    pub source: MediaSource,
    pub caption: String,
    pub mentions: Vec<String>,
    pub quote: Option<QuoteSource>,
    /// `{ type: 'video', gifPlayback: true }`.
    pub gif_playback: bool,
    /// `{ type: 'audio', ptt: true }`.
    pub ptt: bool,
    /// `fileName` dokumen. `None` → `"file"`.
    pub file_name: Option<String>,
    /// `jpegThumbnail` untuk dokumen/video.
    pub jpeg_thumbnail: Option<Vec<u8>>,
    /// `fileLength` — nilai yang ditampilkan di judul dokumen dan dikirim
    /// apa adanya bila ditentukan.
    pub file_length: Option<u64>,
    /// Link preview yang menunggu upload `thumbnail-link`.
    pub preview: Option<PendingPreview>,
    /// Opsi sticker: wire metadata + EXIF input. `None` untuk media non-sticker.
    pub sticker: Option<oktz_plugin_api::StickerOpsi>,
    /// Sticker pack yang menunggu upload ZIP/thumbnail.
    pub sticker_pack: Option<PendingStickerPack>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Durasi video/audio dalam detik untuk proto `seconds`.
    pub duration_seconds: Option<u32>,
}

/// Sticker pack yang menunggu upload ZIP/thumbnail.
#[derive(Debug, Clone)]
pub struct PendingStickerPack {
    pub stickers: Vec<Option<MediaSource>>,
    pub name: String,
    pub publisher: String,
    pub description: String,
    pub emojis: Vec<String>,
}

/// `extendedTextMessage` yang sudah lengkap kecuali field CDN, plus byte
/// thumbnail yang harus di-upload sebagai `thumbnail-link`.
#[derive(Debug, Clone)]
pub struct PendingPreview {
    /// `extendedTextMessage` yang sudah dirakit, tinggal field CDN.
    pub message: wa::Message,
    /// Byte yang di-upload sebagai `thumbnail-link`.
    pub bytes: Vec<u8>,
    /// Sumber byte yang belum di-fetch (`MediaSource::url`) — pipeline
    /// `load_media` dulu, lalu upload. `None` = byte-nya sudah di `bytes`.
    pub src: Option<oktz_plugin_api::MediaSource>,
    /// `true` = hasil upload mengisi `faviconMMSMetadata`, bukan field
    /// thumbnail `extendedTextMessage`.
    pub favicon: bool,
}

/// Ubah `Reply` menjadi pesan yang bisa dikirim.
///
/// `Ok(None)` = jangan kirim apa pun (`Reply::None`).
///
/// `Reply::Mutate` yang tiba di sini itu ERROR, bukan "ambil bagian
/// dalamnya": mutasi adalah efek samping yang harus ditulis store, dan
/// fungsi ini tidak punya akses ke store. `Pipeline::process` memanggil
/// [`Reply::into_parts`] lebih dulu supaya tulisnya terjadi sebelum
/// balasan dikirim. Kalau `Mutate` tetap sampai ke sini, ada pemanggil
/// yang melewatkan langkah itu — dan diam-diamnya membuang write
///ersistent adalah kegagalan yang paling mahal, jadi ia jadi error
/// bertipe.
///
/// Per-varian:
/// - `Text` → mengutip pemicu dan menyebut pengirim secara default. Tanpa
///   pemicu dan tanpa mention → `conversation` polos; kalau ada →
///   `extendedTextMessage` + `context_info.mentioned_jid`.
/// - `NoQuote` → `quoted: false`, `TextNoMention` → `mentions: []`.
/// - `TextQuoted` → sama, ditambah `context_info.quoted_message`. Tanpa
///   `quote`, teks tetap terkirim tapi quote hilang.
/// - `Interactive` → `Card::new(body).to_message()`; `<biz>` otomatis dari isi
///   pesan (bukan node manual, `crate::cards`).
/// - `Image` / `Sticker` / `Video` / `Audio` / `Document` → [`Rendered::media`]
///   terisi, `message` sengaja kosong: byte-nya harus di-upload dulu sebelum ada
///   pesan yang bisa dikirim. `media: None` → `Err(MediaSourceMissing)`, bukan
///   `Ok(None)` — drop senyap akan membuat plugin terlihat sukses padahal tidak
///   mengirim apa pun.
pub fn render_reply(
    reply: &Reply,
    target: &ReplyTarget,
) -> Result<Option<Rendered>, PipelineError> {
    let quote = target.quote.as_ref();
    // Daftar mention kosong berarti pakai default pengirim; sender kosong
    // berarti tidak ada pemicu nyata (test/kode non-WA), jadi tanpa mention.
    let default_mention = || {
        if target.sender.is_empty() {
            Vec::new()
        } else {
            vec![target.sender.clone()]
        }
    };
    let mentions_of = |m: &[String]| {
        if m.is_empty() {
            default_mention()
        } else {
            m.to_vec()
        }
    };
    let pending = |kind: MediaKind,
                   variant: &'static str,
                   src: &Option<MediaSource>,
                   caption: &str,
                   mentions: &[String]|
     -> Result<PendingMedia, PipelineError> {
        Ok(PendingMedia {
            kind,
            source: src
                .clone()
                .ok_or(PipelineError::MediaSourceMissing { variant })?,
            caption: caption.to_string(),
            mentions: mentions.to_vec(),
            quote: quote.cloned(),
            gif_playback: false,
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
        })
    };
    match reply {
        Reply::None => Ok(None),
        Reply::Sticker { media: src, opsi } => Ok(Some(Rendered {
            message: wa::Message::default(),
            extra_nodes: Vec::new(),
            media: Some(PendingMedia {
                kind: MediaKind::Sticker,
                source: src
                    .clone()
                    .ok_or(PipelineError::MediaSourceMissing { variant: "Sticker" })?,
                caption: String::new(),
                mentions: Vec::new(),
                quote: quote.cloned(),
                gif_playback: false,
                ptt: false,
                file_name: None,
                jpeg_thumbnail: None,
                file_length: None,
                preview: None,
                sticker: Some(opsi.clone()),
                sticker_pack: None,
                width: None,
                height: None,
                duration_seconds: None,
            }),
            card: None,
            card_header_media: None,
            sticker_pack: None,
            card_quote: None,
            rich_media: None,
        })),
        Reply::StickerPack {
            stickers,
            name,
            publisher,
            description,
            emojis,
        } => {
            if stickers.iter().all(Option::is_none) {
                return Err(PipelineError::MediaSourceMissing {
                    variant: "StickerPack",
                });
            }
            Ok(Some(Rendered {
                message: wa::Message::default(),
                extra_nodes: Vec::new(),
                media: None,
                card: None,
                card_header_media: None,
                sticker_pack: Some(PendingStickerPack {
                    stickers: stickers.clone(),
                    name: name.clone(),
                    publisher: publisher.clone(),
                    description: description.clone(),
                    emojis: emojis.clone(),
                }),
                card_quote: None,
                rich_media: None,
            }))
        }
        Reply::Image {
            media: src,
            caption,
            mentions,
        } => Ok(Some(Rendered {
            message: wa::Message::default(),
            extra_nodes: Vec::new(),
            media: Some(pending(MediaKind::Image, "Image", src, caption, mentions)?),
            card: None,
            card_header_media: None,
            sticker_pack: None,
            card_quote: None,
            rich_media: None,
        })),
        Reply::Video {
            media: src,
            caption,
            mentions,
            gif_playback,
        } => {
            let mut media = pending(MediaKind::Video, "Video", src, caption, mentions)?;
            media.gif_playback = *gif_playback;
            Ok(Some(Rendered {
                message: wa::Message::default(),
                extra_nodes: Vec::new(),
                media: Some(media),
                card: None,
                card_header_media: None,
                sticker_pack: None,
                card_quote: None,
                rich_media: None,
            }))
        }
        Reply::Audio { media: src, ptt } => {
            let mut media = pending(MediaKind::Audio, "Audio", src, "", &[])?;
            media.ptt = *ptt;
            Ok(Some(Rendered {
                message: wa::Message::default(),
                extra_nodes: Vec::new(),
                media: Some(media),
                card: None,
                card_header_media: None,
                sticker_pack: None,
                card_quote: None,
                rich_media: None,
            }))
        }
        Reply::Document {
            media: src,
            file_name,
            caption,
            mentions,
        } => {
            let mut media = pending(MediaKind::Document, "Document", src, caption, mentions)?;
            media.file_name = Some(file_name.clone());
            Ok(Some(Rendered {
                message: wa::Message::default(),
                extra_nodes: Vec::new(),
                media: Some(media),
                card: None,
                card_header_media: None,
                sticker_pack: None,
                card_quote: None,
                rich_media: None,
            }))
        }
        // `quotedMsg = options.quoted !== false ? msg : undefined` — jadi
        // yang TANPA kutipan harus opt-out eksplisit.
        Reply::Text { text, mentions } => Ok(Some(Rendered::wire(
            text_message(text, &mentions_of(mentions), quote),
            Vec::new(),
        ))),
        Reply::TextQuoted { text, mentions } => Ok(Some(Rendered::wire(
            text_message(text, &mentions_of(mentions), quote),
            Vec::new(),
        ))),
        Reply::NoQuote { text, mentions } => Ok(Some(Rendered::wire(
            text_message(text, &mentions_of(mentions), None),
            Vec::new(),
        ))),
        Reply::TextNoMention { text } => Ok(Some(Rendered::wire(
            text_message(text, &[], quote),
            Vec::new(),
        ))),
        // `extendedTextMessage` link-preview. `matchedText` membawa URL,
        // kutipan pemicu diisi kalau ada. Thumbnail lewat jalur `send_media`
        // (upload `thumbnail-link` + `patch_preview`), `previewType` dipetakan
        // ke enum proto.
        Reply::Preview {
            text,
            url,
            title,
            description,
            preview_type,
            thumbnail,
        } => {
            let mut ext = wa::message::ExtendedTextMessage::default();
            ext.text = Some(text.clone());
            ext.matched_text = Some(url.clone());
            ext.preview_type = Some(match *preview_type {
                1 => PreviewType::VIDEO,
                4 => PreviewType::PLACEHOLDER,
                5 => PreviewType::IMAGE,
                6 => PreviewType::PAYMENT_LINKS,
                7 => PreviewType::PROFILE,
                _ => PreviewType::NONE,
            });
            if !title.is_empty() {
                ext.title = Some(title.clone());
            }
            if !description.is_empty() {
                ext.description = Some(description.clone());
            }
            if quote.is_some() {
                ext.context_info = MessageField::some(context_info(&[], quote));
            }
            let mut message = wa::Message::default();
            message.extended_text_message = MessageField::some(ext);
            match thumbnail {
                None => Ok(Some(Rendered::wire(message, Vec::new()))),
                Some(src) => Ok(Some(Rendered {
                    message: wa::Message::default(),
                    extra_nodes: Vec::new(),
                    media: Some(PendingMedia {
                        kind: MediaKind::Image,
                        source: MediaSource::bytes(Vec::new()),
                        caption: String::new(),
                        mentions: Vec::new(),
                        quote: quote.cloned(),
                        gif_playback: false,
                        ptt: false,
                        file_name: None,
                        jpeg_thumbnail: None,
                        file_length: None,
                        preview: Some(PendingPreview {
                            message,
                            bytes: Vec::new(),
                            src: Some(src.clone()),
                            favicon: false,
                        }),
                        sticker: None,
                        sticker_pack: None,
                        width: None,
                        height: None,
                        duration_seconds: None,
                    }),
                    card: None,
                    card_header_media: None,
                    sticker_pack: None,
                    card_quote: None,
                    rich_media: None,
                })),
            }
        }
        // Satu vCard → `contactMessage`, lebih dari satu →
        // `contactsArrayMessage`. WA yang memilih cara menampilkannya.
        Reply::Contacts {
            display_name,
            contacts,
        } => {
            if contacts.is_empty() {
                return Err(PipelineError::Other(
                    i18n::log_text(i18n_log::PIPELINE_CONTACTS_NO_VCARD).to_string(),
                ));
            }
            let ci = context_info(&mentions_of(&[]), quote);
            let message = if let [vcard] = contacts.as_slice() {
                let mut m = wa::Message::default();
                m.contact_message = MessageField::some({
                    let mut c = wa::message::ContactMessage::default();
                    c.display_name = Some(display_name.clone());
                    c.vcard = Some(vcard.clone());
                    c.context_info = MessageField::some(ci);
                    c
                });
                m
            } else {
                let mut m = wa::Message::default();
                m.contacts_array_message = MessageField::some({
                    let mut ca = wa::message::ContactsArrayMessage::default();
                    ca.display_name = Some(display_name.clone());
                    ca.contacts = contacts
                        .iter()
                        .map(|vcard| {
                            let mut c = wa::message::ContactMessage::default();
                            c.display_name = Some(display_name.clone());
                            c.vcard = Some(vcard.clone());
                            c
                        })
                        .collect();
                    ca.context_info = MessageField::some(ci);
                    ca
                });
                m
            };
            Ok(Some(Rendered::wire(message, Vec::new())))
        }
        // Mengutip pesan yang BARU dikirim bot sendiri. Tanpa ID kiriman itu
        // balasan ini GAGAL — bukan jatuh ke kutipan pemicu: pemicu adalah
        // pesan orang lain, dan mengutipnya membuat user melihat thread yang
        // bukan milik balasan ini.
        Reply::TextQuotedPrevious { text } => {
            let previous = target.previous_sent.as_ref().ok_or_else(|| {
                PipelineError::Other(
                    i18n::log_text(i18n_log::PIPELINE_QUOTED_PREV_MISSING).to_string(),
                )
            })?;
            if previous.message_id.is_empty() {
                return Err(PipelineError::Other(
                    i18n::log_text(i18n_log::PIPELINE_QUOTED_PREV_EMPTY_ID).to_string(),
                ));
            }
            let quote_prev = QuoteSource {
                stanza_id: previous.message_id.clone(),
                // `participant` = JID bot, bukan pengirim pemicu: yang dikutip
                // kiriman bot sendiri. Tanpa `bot_participant` field-nya
                // dibiarkan kosong — jid pemicu bukan alamat bot, dan
                // memakainya membuat WA mengira kutipan milik orang lain.
                participant: target.bot_participant.clone(),
                // Payload kutipan tidak boleh membawa `contextInfo` sarang —
                // `prepare_for_quote` (`proto_helpers.rs:366`) yang membuangnya.
                message: previous.message.clone().prepare_for_quote(),
            };
            Ok(Some(Rendered::wire(
                text_message(text, &mentions_of(&[]), Some(&quote_prev)),
                Vec::new(),
            )))
        }
        Reply::Interactive { kartu } => {
            // Header kartu boleh punya gambar/video, dan medianya harus
            // di-upload lebih dulu. Jadi kartu tidak dirakit di sini:
            // `send_card` yang meng-upload lalu menyusun proto-nya. Carousel
            // meng-upload media tiap kartu di `send_card`.
            let header_media = if kartu.is_carousel() {
                None
            } else {
                kartu_header_pending(kartu)
            };
            // `listMessage` tidak mendapat `<biz>` otomatis dari library dan
            // ditolak 405 tanpa node `<biz><list type="product_list" v="2"/>`.
            // Native-flow tetap memakai `<biz>` hasil inferensi library.
            let extra_nodes = if kartu.list_message {
                vec![crate::cards::biz_list_node()]
            } else {
                Vec::new()
            };
            Ok(Some(Rendered {
                message: wa::Message::default(),
                extra_nodes,
                media: None,
                card: Some((**kartu).clone()),
                card_header_media: header_media,
                sticker_pack: None,
                card_quote: if kartu.quote { quote.cloned() } else { None },
                rich_media: None,
            }))
        }
        Reply::Tabel { tabel } => {
            // `relayMessage` tanpa node `biz`, dan `contextInfo` menandai pesan
            // ter-forward lalu mengutip pemicu.
            let ci = crate::tabel::tabel_context_info(&[], quote);
            Ok(Some(Rendered::wire(
                crate::tabel::tabel_to_message(tabel, Some(ci)),
                Vec::new(),
            )))
        }
        // Empat balasan rich punya wire contract masing-masing dan tidak boleh
        // diratakan satu sama lain (lihat `crate::rich`). V2 dan list menerima
        // kutipan pemicu; AIRich/prepared rich memakai `contextInfo` sendiri.
        Reply::TabelV2(v2) => Ok(Some(Rendered::wire(
            crate::rich::rich_v2_to_message(v2, quote),
            Vec::new(),
        ))),
        Reply::TabelList(list) => Ok(Some(Rendered::wire(
            crate::rich::rich_list_to_message(list, quote),
            Vec::new(),
        ))),
        Reply::TabelAi(ai) => Ok(Some(Rendered::wire(
            crate::rich::rich_ai_to_message(ai, quote),
            Vec::new(),
        ))),
        Reply::PreparedRich(p) => Ok(Some(Rendered::wire(
            crate::rich::prepared_rich_to_message(p),
            Vec::new(),
        ))),
        Reply::RichMedia(rich) => Ok(Some(Rendered {
            message: wa::Message::default(),
            extra_nodes: Vec::new(),
            media: None,
            card: None,
            card_header_media: None,
            sticker_pack: None,
            card_quote: None,
            rich_media: Some((**rich).clone()),
        })),
        // Reaksi bukan message; dikirim lewat `send_reaction`, bukan render.
        Reply::Reaction { .. } => Err(PipelineError::Unsupported(
            "Reaction harus lewat send_reaction, bukan render".into(),
        )),
        // `Sequence` handled pipeline sebelum `render_reply` dipanggil (satu
        // pemanggilan = satu pesan, sequence perlu loop). Kalau sampai sini,
        // pemanggilnya salah.
        Reply::Sequence(_) => Err(PipelineError::Unsupported(
            "Sequence harus dikirim lewat loop pipeline, bukan render_reply".into(),
        )),
        // Pagar: mutasi yang belum ditulis store TIDAK boleh dirender
        // menjadi pesan "✅ tersimpan" yang bohong. Lihat catatan fungsi.
        Reply::Mutate { mutations, .. } => Err(PipelineError::UnappliedMutation {
            count: mutations.len(),
        }),
    }
}

/// Teks polos vs `extendedTextMessage` — dipakai `render_reply`, kartu
/// cadangan, DAN builder varian (`reply_variant.rs`).
pub(crate) fn text_message(
    text: &str,
    mentions: &[String],
    quote: Option<&QuoteSource>,
) -> wa::Message {
    if mentions.is_empty() && quote.is_none() {
        // `MessageBuilderExt::text` (wacore/src/proto_helpers.rs:105) —
        // `conversation` polos, paling kecil di wire.
        wa::Message::text(text)
    } else {
        wa::Message::text_with_context(text, context_info(mentions, quote))
    }
}

/// Pesan ketika mode AFK aktif; alasan dan durasi datang dari `DenyMode::Afk`.
pub fn afk_text(reason: &str, elapsed_ms: i64) -> String {
    afk_text_lang(oktz_core::i18n::DEFAULT_LANG, reason, elapsed_ms)
}

pub fn afk_text_lang(lang: &str, reason: &str, elapsed_ms: i64) -> String {
    let durasi = oktz_router::mode::format_afk_duration_lang(lang, elapsed_ms);
    let tpl = oktz_core::i18n::text(lang, oktz_core::i18n::keys::SYS_AFK);
    oktz_core::i18n::fill(&tpl, &[("reason", reason), ("durasi", &durasi)])
}

/// Pesan ketika mode hanya-grup ini menolak chat lain.
pub fn only_this_group_text(name: &str, link: &str) -> String {
    only_this_group_text_lang(oktz_core::i18n::DEFAULT_LANG, name, link)
}

pub fn only_this_group_text_lang(lang: &str, name: &str, link: &str) -> String {
    let tpl = oktz_core::i18n::text(lang, oktz_core::i18n::keys::SYS_ONLY_GROUP);
    oktz_core::i18n::fill(&tpl, &[("name", name), ("link", link)])
}

/// `Decision` → balasan yang dikirim.
pub fn decision_to_reply(d: &Decision) -> Reply {
    decision_to_reply_lang(d, oktz_core::i18n::DEFAULT_LANG)
}

pub fn decision_to_reply_lang(d: &Decision, lang: &str) -> Reply {
    match d {
        Decision::Handled(r) => r.clone(),
        Decision::DeniedPermission(msg) | Decision::DeniedGroupMode(msg) => Reply::text(msg),
        Decision::DeniedMode(DenyMode::Afk { reason, elapsed_ms }) => {
            Reply::text(afk_text_lang(lang, reason, *elapsed_ms))
        }
        Decision::DeniedMode(DenyMode::OnlyThisGroup { name, link }) => {
            Reply::text(only_this_group_text_lang(lang, name, link))
        }
        // Self-group dan onlyGc/onlyPc menolak tanpa pesan; `DenyMode::Silent`
        // juga tidak membawa teks.
        Decision::DeniedMode(DenyMode::Silent | DenyMode::SelfGroup) => Reply::None,
        Decision::NotACommand | Decision::NoPlugin => Reply::None,
    }
}
