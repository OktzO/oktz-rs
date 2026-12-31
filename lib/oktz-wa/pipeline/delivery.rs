//! Render dan pengiriman balasan.

use super::*;

static CWD: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Ambang media byte di RAM yang sesudah terkirim + Reply drop langsung
/// di-flush ke OS (jemalloc purge), tidak menunggu decay 2 detik.
/// Di bawah ini purge semua arena per pesan lebih mahal dari manfaatnya.
pub(super) const PURGE_MEDIA_BYTES: usize = 1024 * 1024;

/// Total byte media yang sudah di RAM di dalam Reply (rekursif
/// Sequence/Reaction/Mutate). Url/Path tidak dihitung: byte-nya baru
/// ada sesaat di jalur upload dan drop bersama PendingMedia.
pub(super) fn reply_media_bytes(reply: &Reply) -> usize {
    fn src_bytes(src: &Option<MediaSource>) -> usize {
        match src {
            Some(MediaSource::Bytes { data, .. }) => data.len(),
            _ => 0,
        }
    }
    match reply {
        Reply::Image { media, .. }
        | Reply::Video { media, .. }
        | Reply::Audio { media, .. }
        | Reply::Document { media, .. }
        | Reply::Sticker { media, .. } => src_bytes(media),
        Reply::StickerPack { stickers, .. } => stickers.iter().map(src_bytes).sum(),
        Reply::Preview { thumbnail, .. } => src_bytes(thumbnail),
        Reply::Interactive { kartu } => {
            fn kartu_bytes(k: &oktz_plugin_api::kartu::Kartu) -> usize {
                let own = k
                    .header
                    .as_ref()
                    .map(|h| match &h.media {
                        Some(MediaSource::Bytes { data, .. }) => data.len(),
                        _ => 0,
                    })
                    .unwrap_or(0);
                own + k.cards.iter().map(kartu_bytes).sum::<usize>()
            }
            kartu_bytes(kartu)
        }
        Reply::RichMedia(rich) => rich
            .items
            .iter()
            .map(|i| match &i.source {
                MediaSource::Bytes { data, .. } => data.len(),
                _ => 0,
            })
            .sum(),
        Reply::Sequence(list) => list.iter().map(reply_media_bytes).sum(),
        Reply::Reaction { reply, .. } | Reply::Mutate { reply, .. } => reply_media_bytes(reply),
        _ => 0,
    }
}

/// Flush sesudah Reply media besar selesai dikirim/gagal dan di-drop
/// pemanggil: halaman bebas jemalloc langsung balik ke OS.
pub(super) fn purge_after_large_reply(bytes: usize) {
    if bytes >= PURGE_MEDIA_BYTES {
        oktz_core::purge_memory();
    }
}

impl Pipeline {
    /// Render balasan teks sesuai setting `replyVariant`.
    ///
    /// Yang ikut varian hanya balasan berbentuk teks (`Reply::Text` dan
    /// saudaranya); kartu, tabel, dan media punya wire contract sendiri.
    /// `Basic` (0, 1, pecahan, di luar 2..11, string non-angka) langsung
    /// jatuh ke [`render_reply`]; string angka (`"9"`) dipetakan
    /// [`reply_variant::variant_from`] ke variannya.
    ///
    /// Teks kosong tidak dikirim. Akar aset & srt image diambil dari direktori
    /// kerja.
    pub(super) fn render_with_reply_variant(
        &self,
        reply: &Reply,
        target: &ReplyTarget,
    ) -> Result<Option<Rendered>, PipelineError> {
        let reply_variant_value = self.ctx.setting("replyVariant");
        let variant = reply_variant::variant_from_value(&reply_variant_value);
        if !reply_variant::needs_custom_render(variant) || !reply_is_text_like(reply) {
            return render_reply(reply, target);
        }
        let Some(text) = reply.text_body() else {
            return render_reply(reply, target);
        };
        if text.is_empty() {
            return Ok(None);
        }
        let root = CWD.get_or_init(|| std::env::current_dir().unwrap_or_default());
        let srt_image = reply_variant::thumbnail_bytes(root);
        let mentions = mentions_of_reply(reply, target);
        let input = reply_variant::VariantInput {
            text,
            mentions: &mentions,
            target,
            config: &self.plugin_src.config,
            srt_enabled: srt_image.is_some(),
            srt_image: srt_image.as_deref(),
        };
        Ok(match reply_variant::render(variant, &input) {
            None => None,
            Some(reply_variant::VariantRender::Wire(m)) => Some(Rendered::wire(m, Vec::new())),
            Some(reply_variant::VariantRender::Media(p)) => Some(Rendered {
                message: wa::Message::default(),
                extra_nodes: Vec::new(),
                media: Some(p),
                card: None,
                card_header_media: None,
                sticker_pack: None,
                card_quote: None,
                rich_media: None,
            }),
        })
    }

    /// Kirim hasil render: media lewat jalur upload, teks lewat
    /// `send_with_result`.
    ///
    /// Mengembalikan [`SentMessage`] supaya pemanggil bisa memeta ID kiriman
    /// terakhir ([`ReplyTarget::previous_sent`]). Jalur media dan kartu TIDAK
    /// tahu ID-nya — byte-nya dirakit di dalam pengirim — jadi keduanya
    /// membawa ID KOSONG, bukan karangan.
    pub(super) async fn deliver(
        &self,
        chat: &str,
        rendered: Rendered,
    ) -> Result<SentMessage, PipelineError> {
        if !self.ban.may_send(chat, std::time::Instant::now()) {
            return Err(PipelineError::Other(
                i18n::log_text(i18n_log::PIPELINE_ACCOUNT_RESTRICTED).to_string(),
            ));
        }
        self.send_throttle.wait(chat).await;
        // `Rendered` untuk media sengaja punya `message` kosong, jadi TIDAK
        // mungkin terkirim apa adanya — harus lewat `send_media`.
        // Kartu ikut pola yang sama: proto-nya baru ada setelah media header
        // di-upload.
        if let Some(kartu) = rendered.card {
            let sent = self
                .sender
                .send_card(
                    chat,
                    kartu.clone(),
                    rendered.card_header_media,
                    rendered.card_quote,
                    rendered.extra_nodes,
                )
                .await;
            if let Err(e) = sent {
                // Kalau kartu gagal, tetap balas teks cadangan supaya user
                // tidak kehilangan menu.
                match kartu.fallback_teks.clone() {
                    Some(teks) => {
                        tracing::warn!(
                            error = %e,
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_CARD_FALLBACK)
                        );
                        let msg = text_message(&teks, &[], None);
                        let message = msg.clone();
                        self.sender
                            .send(chat, msg, Vec::new())
                            .await
                            .map_err(|e2| {
                                PipelineError::Other(i18n::log_fill(
                                    i18n_log::PIPELINE_SEND_FALLBACK_FAILED,
                                    &[("error", &e2.to_string())],
                                ))
                            })?;
                        return Ok(SentMessage {
                            message_id: String::new(),
                            message,
                        });
                    }
                    None => {
                        return Err(PipelineError::Other(i18n::log_fill(
                            i18n_log::PIPELINE_SEND_FAILED,
                            &[("error", &e.to_string())],
                        )));
                    }
                }
            }
            return Ok(SentMessage {
                message_id: String::new(),
                message: wa::Message::default(),
            });
        }
        if let Some(pack) = rendered.sticker_pack {
            self.sender
                .send_sticker_pack(chat, pack)
                .await
                .map_err(|e| {
                    PipelineError::Other(i18n::log_fill(
                        i18n_log::PIPELINE_SEND_FAILED,
                        &[("error", &e.to_string())],
                    ))
                })?;
            return Ok(SentMessage {
                message_id: String::new(),
                message: wa::Message::default(),
            });
        }
        if let Some(rich) = rendered.rich_media {
            self.sender.send_rich_media(chat, rich).await.map_err(|e| {
                PipelineError::Other(i18n::log_fill(
                    i18n_log::PIPELINE_SEND_FAILED,
                    &[("error", &e.to_string())],
                ))
            })?;
            return Ok(SentMessage {
                message_id: String::new(),
                message: wa::Message::default(),
            });
        }
        // Kartu dengan `botResponseId` memakai ID yang sama sebagai ID stanza
        // amplop dan `response_id` unified. Klien memakai ID itu untuk
        // mengikat primitif HTML ke respons bot; beda ID → kartu ditolak
        // sebagai pesan tak dikenal.
        let id_kartu = rendered
            .message
            .message_context_info
            .as_option()
            .and_then(|m| m.bot_metadata.as_option())
            .and_then(|b| b.bot_response_id.clone());
        match rendered.media {
            Some(pending) => {
                self.sender.send_media(chat, pending).await.map_err(|e| {
                    PipelineError::Other(i18n::log_fill(
                        i18n_log::PIPELINE_SEND_FAILED,
                        &[("error", &e.to_string())],
                    ))
                })?;
                Ok(SentMessage {
                    message_id: String::new(),
                    message: wa::Message::default(),
                })
            }
            None => {
                let sent = match id_kartu {
                    Some(id) => {
                        self.sender
                            .send_with_id(chat, rendered.message, rendered.extra_nodes, id)
                            .await
                    }
                    None => {
                        self.sender
                            .send_with_result(chat, rendered.message, rendered.extra_nodes)
                            .await
                    }
                };
                sent.map_err(|e| {
                    PipelineError::Other(i18n::log_fill(
                        i18n_log::PIPELINE_SEND_FAILED,
                        &[("error", &e.to_string())],
                    ))
                })
            }
        }
    }

    /// Kirim satu balasan APA ADANYA, termasuk sarangnya.
    ///
    /// Rekursif karena elemen `Reply::Sequence` dan balasan bersarang harus
    /// dikirim berurutan:
    /// - `Sequence` → tiap elemen dikirim berurutan; kegagalan di tengah
    ///   menghentikan sisanya.
    /// - `Reaction` → reaksi dulu (kegagalannya hanya di-log), lalu balasan
    ///   di dalamnya kalau ada.
    /// - sisanya → satu render + satu kirim, dan hasilnya dicatat ke
    ///   `target.previous_sent` supaya `Reply::TextQuotedPrevious` sesudahnya
    ///   punya sumber kutipan.
    ///
    /// Mengembalikan `true` kalau ada yang benar-benar dikirim, supaya
    /// `Outcome` tetap sama seperti jalur lama.
    pub(super) fn deliver_reply<'a>(
        &'a self,
        chat: &'a str,
        reply: &'a Reply,
        target: &'a mut ReplyTarget,
        key: &'a wa::MessageKey,
    ) -> Pin<Box<dyn Future<Output = Result<bool, PipelineError>> + Send + 'a>> {
        Box::pin(async move {
            match reply {
                Reply::None => Ok(false),
                Reply::Sequence(list) => {
                    for item in list {
                        self.deliver_reply(chat, item, target, key).await?;
                    }
                    // Sequence selalu punya sesuatu untuk dikirim — kalau tidak,
                    // `Reply::sequence` sudah meratakannya jadi `None`.
                    Ok(true)
                }
                Reply::Reaction {
                    emoji,
                    reply: inner,
                } => {
                    if !self.ban.may_send(chat, std::time::Instant::now()) {
                        tracing::warn!(
                            emoji = %emoji,
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_REACT_THROTTLED)
                        );
                    } else if let Err(e) = self.sender.react(chat, key, emoji).await {
                        tracing::warn!(
                            error = %e,
                            emoji = %emoji,
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_REACT_FAILED)
                        );
                    }
                    self.deliver_reply(chat, inner, target, key).await
                }
                // `with_reaction` selalu membungkus balasan di `Mutate` (0 mutasi)
                // — di top-level `process()` memisahnya via `into_parts()`, tapi
                // di dalam `Sequence` tidak. Tanpa unwrap ini elemen seperti
                // `TabelAi.with_reaction("✅")` jatuh ke `render_reply` dan
                // ditolak `UnappliedMutation`. Yang 0 mutasi dibiarkan lewat;
                // yang bermutasi tetap berisik (render akan error).
                Reply::Mutate {
                    reply: inner,
                    mutations,
                } if mutations.is_empty() => self.deliver_reply(chat, inner, target, key).await,
                other => {
                    let Some(rendered) = self.render_with_reply_variant(other, target)? else {
                        return Ok(false);
                    };
                    // Beberapa klien merender kartu HTML setelah edit-relay
                    // identik.
                    let kartu_edit = match other {
                        Reply::TabelAi(ai) if ai.edit_susulan => Some(rendered.message.clone()),
                        _ => None,
                    };
                    let sent = self.deliver(chat, rendered).await?;
                    if let Some(kartu) = kartu_edit {
                        self.kirim_edit_susulan(chat, &sent.message_id, kartu).await;
                    }
                    target.previous_sent = Some(sent);
                    Ok(true)
                }
            }
        })
    }

    /// Kirim ulang kartu sebagai edit dirinya sendiri supaya klien langsung
    /// merender tanpa prompt unduh. Edit wajib dibungkus `botForwardedMessage`
    /// seperti aslinya — tanpa bungkus itu ia tiba sebagai pesan rusak
    /// tersendiri. Kegagalan ditelan: kartu sudah tiba.
    pub(super) async fn kirim_edit_susulan(&self, chat: &str, id_kartu: &str, kartu: wa::Message) {
        if id_kartu.is_empty() {
            return;
        }
        let edit = {
            let mut key = wa::MessageKey::default();
            key.remote_jid = Some(chat.to_string());
            key.from_me = Some(true);
            key.id = Some(id_kartu.to_string());
            let mut protocol = wa::message::ProtocolMessage::default();
            protocol.key = MessageField::some(key);
            protocol.r#type = Some(wa::message::protocol_message::Type::MessageEdit);
            protocol.edited_message = MessageField::some(kartu);
            let mut inner = wa::Message::default();
            inner.protocol_message = MessageField::some(protocol);
            let mut fpm = wa::message::FutureProofMessage::default();
            fpm.message = MessageField::some(inner);
            let mut m = wa::Message::default();
            m.bot_forwarded_message = MessageField::some(fpm);
            m
        };
        if let Err(e) = self.sender.send(chat, edit, Vec::new()).await {
            tracing::warn!(
                error = %e,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_CARD_EDIT_FAILED)
            );
        }
    }

    /// Kirim teks ke sebuah chat; `mention` mengisi `mentions` (peserta yang
    /// baru masuk/keluar), `None` = tanpa mention.
    ///
    /// Hanya untuk teks sistem grup (salam/anticulik/sewa). Bukan untuk pesan
    /// error — error tetap lewat [`Pipeline::kirim_pesan_error`] yang dirender
    /// [`Pipeline::render_with_reply_variant`], jadi sengaja tidak lewat
    /// varian di sini.
    pub(super) async fn kirim_teks(
        &self,
        chat: &str,
        teks: &str,
        mention: Option<&str>,
    ) -> Result<(), PipelineError> {
        let target = ReplyTarget {
            quote: None,
            sender: mention.unwrap_or("").to_string(),
            ..Default::default()
        };
        let rendered = render_reply(&Reply::text(teks), &target)?;
        if let Some(r) = rendered {
            self.sender
                .send(chat, r.message, r.extra_nodes)
                .await
                .map_err(|e| {
                    PipelineError::Other(i18n::log_fill(
                        i18n_log::PIPELINE_SEND_FAILED,
                        &[("error", &e.to_string())],
                    ))
                })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_media_bytes_counts_bytes_only() {
        let video = Reply::video(MediaSource::bytes(vec![0u8; 2048]), "cap");
        assert_eq!(reply_media_bytes(&video), 2048);
        let url = Reply::video(MediaSource::url("https://x/y.mp4"), "cap");
        assert_eq!(reply_media_bytes(&url), 0);
        let seq = Reply::Sequence(vec![video, Reply::text("halo")]);
        assert_eq!(reply_media_bytes(&seq), 2048);
        assert_eq!(reply_media_bytes(&Reply::text("halo")), 0);
    }
}
