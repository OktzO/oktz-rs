//! Lapisan kirim WhatsApp.

use super::*;

// =============================================================================
// 4. Lapisan kirim — trait supaya pipeline bisa diuji tanpa koneksi WA
// =============================================================================

pub type SendBox<'a> = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

/// Hasil kirim yang tahu ID pesannya — sumber kutipan
/// [`oktz_plugin_api::Reply::TextQuotedPrevious`].
///
/// `message_id` Boleh kosong: tidak setiap implementasi tahu ID-nya (stub,
/// pengirim tanpa `Client`). Yang tidak boleh adalah mengarangnya — kutipan
/// dengan ID palsu menunjuk pesan yang tidak ada.
#[derive(Debug, Clone)]
pub struct SentMessage {
    pub message_id: String,
    pub message: wa::Message,
}

/// Kotak balik [`MessageSender::send_with_result`].
pub type SendMessageBox<'a> =
    Pin<Box<dyn Future<Output = Result<SentMessage, String>> + Send + 'a>>;

/// Kotak balik [`MessageSender::bot_addressing_jid`].
pub type AddressingBox<'a> = Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;

/// Tituhubung yang mengabstraksi `Client::send(SendRequest)`.
pub trait MessageSender: Send + Sync {
    fn send(&self, to: &str, message: wa::Message, extra_nodes: Vec<Node>) -> SendBox<'_>;

    /// Kirim lalu laporkan ID pesan yang terbit.
    ///
    /// Dipakai untuk merantai balasan: `Reply::TextQuotedPrevious` mengutip
    /// pesan yang BARU dikirim bot sendiri, dan itu butuh ID-nya. Default-nya
    /// memanggil [`Self::send`] dan membawa ID KOSONG — bukan ID karangan,
    /// supaya implementasi lama tetap compile DAN kutipan berikutnya gagal
    /// eksplisit alih-alih menunjuk pesan asing.
    ///
    /// `ClientSender` meng-override-nya supaya ID dari WA sungguhan terpakai.
    fn send_with_result(
        &self,
        to: &str,
        message: wa::Message,
        extra_nodes: Vec<Node>,
    ) -> SendMessageBox<'_> {
        let to = to.to_string();
        Box::pin(async move {
            self.send(&to, message.clone(), extra_nodes).await?;
            Ok(SentMessage {
                message_id: String::new(),
                message,
            })
        })
    }

    /// Kirim dengan ID stanza yang ditentukan. Default mendelegasikan ke
    /// [`Self::send_with_result`] supaya stub lama tetap jalan.
    fn send_with_id(
        &self,
        to: &str,
        message: wa::Message,
        extra_nodes: Vec<Node>,
        message_id: String,
    ) -> SendMessageBox<'_> {
        let _ = message_id;
        self.send_with_result(to, message, extra_nodes)
    }

    /// JID yang dipakai bot untuk MENGALAMATKAN DIRINYA SENDIRI di `chat` —
    /// `contextInfo.participant` saat yang dikutip adalah kiriman bot.
    ///
    /// Grup ber-addressing LID menyimpan `key.participant` sebagai LID, jadi
    /// di grup bot memakai JID LID-nya sendiri; di private chat tidak ada LID,
    /// jadi nomor telepon. Tidak pernah memakai jid pengirim pemicu maupun jid
    /// grup: keduanya bukan alamat bot, dan memakainya membuat WA mengira
    /// kutipan/reaksi milik orang lain.
    ///
    /// Default `Ok("")` berarti identitas bot belum diketahui. Pemanggil wajib
    /// memperlakukannya sebagai tidak diketahui, bukan sebagai JID.
    fn bot_addressing_jid(&self, _chat: &str) -> AddressingBox<'_> {
        Box::pin(async { Ok(String::new()) })
    }

    /// Klien WA sungguhan, kalau pengirim ini memegangnya.
    ///
    /// Dipakai satu hal: memasang [`oktz_plugin_api::MediaFetch`] untuk
    /// `m.download()`. Pengirim stub (test) mengembalikan `None`, dan itu
    /// membuat `Ctx::media_fetch` tetap `NoMediaFetch` — menolak dengan alasan
    /// jelas, bukan mengembalikan byte palsu.
    fn client(&self) -> Option<Arc<Client>> {
        None
    }

    /// Peta timer disappearing per-chat (`jid -> (detik, terlihat_ms)`),
    /// dipelajari dari `contextInfo.expiration` pesan masuk. Waktu lihat
    /// terakhir dipakai untuk prune saat peta membesar. Default: peta kosong
    /// (sender uji tidak menerapkan timer apa pun).
    fn chat_timers(&self) -> Arc<Mutex<HashMap<String, (u32, i64)>>> {
        Arc::new(Mutex::new(HashMap::new()))
    }

    /// Kirim media: baca sumbernya → upload ke CDN → kirim.
    ///
    /// Terpisah dari `send` karena butuh I/O (disk/HTTP/upload) yang `send`
    /// tidak punya, dan karena pemanggil harus memilih jalur yang benar.
    /// Default-nya error, BUKAN diam: implementasi yang tidak punya
    /// `Client` (test) akan menolak dengan jelas alih-alih menelan reply.
    fn send_media(&self, _to: &str, _media: PendingMedia) -> SendBox<'_> {
        Box::pin(async move { Err(i18n::log_text(i18n_log::PIPELINE_SENDER_NO_MEDIA).to_string()) })
    }

    fn send_rich_media(&self, _to: &str, _rich: oktz_plugin_api::RichMedia) -> SendBox<'_> {
        Box::pin(async move { Err(i18n::log_text(i18n_log::PIPELINE_SENDER_NO_MEDIA).to_string()) })
    }

    /// Sticker pack (`stickerPackMessage`) — upload ZIP + thumbnail.
    fn send_sticker_pack(&self, _to: &str, _pack: PendingStickerPack) -> SendBox<'_> {
        Box::pin(async move {
            Err(i18n::log_text(i18n_log::PIPELINE_SENDER_NO_STICKER_PACK).to_string())
        })
    }

    /// Kirim kartu native-flow (`interactiveMessage`; `<biz>` disisipkan
    /// whatsapp-rust dari isi pesan).
    ///
    /// Default-nya merakit kartu tanpa media header lalu mengirimnya — cukup
    /// untuk pengirim stub (test) dan untuk kartu tanpa gambar. Pengirim
    /// sungguhan meng-override supaya media header ter-upload dulu.
    fn send_card(
        &self,
        to: &str,
        kartu: oktz_plugin_api::kartu::Kartu,
        header_media: Option<PendingMedia>,
        quote: Option<QuoteSource>,
        extra_nodes: Vec<Node>,
    ) -> SendBox<'_> {
        let to = to.to_string();
        Box::pin(async move {
            let _ = header_media;
            let ci = kartu_context_info(&kartu, quote.as_ref());
            let message = if kartu.list_message {
                crate::cards::kartu_to_list_message(&kartu, ci)
            } else if kartu.is_carousel() {
                let media = vec![None; kartu.cards.len()];
                crate::cards::carousel_to_message(&kartu, &media, ci)
            } else {
                crate::cards::kartu_to_message(&kartu, None, ci)
            };
            self.send(&to, message, extra_nodes).await
        })
    }

    /// Hapus pesan untuk semua orang di chat. Dipakai rantai proteksi grup
    /// untuk pesan pelanggar.
    ///
    /// `original_sender` adalah pengirim pesan yang dihapus — WA membedakan
    /// revoke-sendiri dari revoke-admin, dan ini yang kedua: bot menghapus
    /// pesan orang lain, bukan pesan sendiri.
    ///
    /// Default-nya error dengan alasan yang sama seperti
    /// [`MessageSender::send_media`]: diam berarti pesan terlarangan tetap
    /// terlihat di grup, yaitu kegagalan yang paling mahal untuk tidak disadari.
    /// `group_status` = target status grup murni: stanza delete wajib
    /// membawa `<meta is_group_status="true"/>` selain `edit="8"`.
    fn delete_message(
        &self,
        _chat: &str,
        _message_id: &str,
        _original_sender: &str,
        _group_status: bool,
    ) -> SendBox<'_> {
        Box::pin(
            async move { Err(i18n::log_text(i18n_log::PIPELINE_SENDER_NO_DELETE).to_string()) },
        )
    }

    /// Reaksi ke pesan.
    ///
    /// Default-nya error dan hanya dilog, bukan dikembalikan sebagai kegagalan
    /// ke pemanggil — gagal bereaksi tidak boleh menggagalkan pipeline.
    fn react(&self, _chat: &str, _target: &wa::MessageKey, _emoji: &str) -> SendBox<'_> {
        Box::pin(async move { Err(i18n::log_text(i18n_log::PIPELINE_SENDER_NO_REACT).to_string()) })
    }
}

/// Sender sungguhan, membungkus `Arc<Client>`.
pub struct ClientSender {
    pub(super) client: Arc<Client>,
    /// Timer disappearing per-chat `(detik, terlihat_ms)`, dibagi dengan
    /// `Pipeline` (lihat [`MessageSender::chat_timers`]).
    pub(super) chat_timers: Arc<Mutex<HashMap<String, (u32, i64)>>>,
    /// `(private, group)` addressing JID, dihitung sekali dari `pn`/`lid`.
    addressing: Mutex<Option<(Option<String>, Option<String>)>>,
}

/// Setel `contextInfo.expiration` pada pesan keluar supaya tidak merusak
/// timer disappearing chat ("pesan ini tidak akan hilang / versi lama").
///
/// `SendOptions.ephemeral_expiration` sudah setel lewat
/// `set_ephemeral_expiration`, tapi kartu (`interactiveMessage`) dibungkus
/// `viewOnceMessage` sehingga field atasnya tidak terlihat — itu yang
/// jadi fallback di sini.
///
/// ponytail: timer hanya di memori — setelah restart diajar lagi dari pesan
/// masuk berikutnya; kalau bot kirim tanpa ada pesan masuk dulu, timer
/// terlewat. Persist ke store kalau itu jadi masalah nyata.
pub(crate) fn terapkan_timer_ephemeral(to: &str, exp: u32, message: &mut wa::Message) {
    if exp == 0 || to.ends_with("@newsletter") || to.ends_with("@status") {
        return;
    }
    if message.set_ephemeral_expiration(exp) {
        return;
    }
    if let Some(inner) = message
        .view_once_message
        .as_option_mut()
        .and_then(|v| v.message.as_option_mut())
    {
        inner.set_ephemeral_expiration(exp);
    }
}

/// Server menolak kiriman grup dengan `ack error="400"` biasanya karena
/// snapshot metadata grup (peserta/mode addressing) basi. Pesan pribadi tidak
/// terpengaruh, jadi hanya grup yang di-repair.
pub(super) fn perlu_repair_grup(chat: &str, err: &str) -> bool {
    chat.ends_with("@g.us") && err.contains("code=400")
}

/// Jalankan `buat` sekali; bila server menolak kiriman grup dengan 400,
/// segarkan metadata grup lalu jalankan sekali lagi. Media di-upload di luar
/// helper ini, jadi percobaan ulang hanya mengulang enkripsi + kirim.
async fn kirim_ulang_grup<T, F, Fut>(
    client: &Client,
    chat: &str,
    pesan: wa::Message,
    mut buat: F,
) -> Result<T, whatsapp_rust::SendError>
where
    F: FnMut(wa::Message) -> Fut,
    Fut: std::future::Future<Output = Result<T, whatsapp_rust::SendError>>,
{
    let cadangan = chat.ends_with("@g.us").then(|| pesan.clone());
    match buat(pesan).await {
        Err(e) if perlu_repair_grup(chat, &e.to_string()) => {
            let Ok(jid) = chat.parse::<Jid>() else {
                return Err(e);
            };
            if client.groups().refresh_routing_info(&jid).await.is_err() {
                return Err(e);
            }
            let Some(cadangan) = cadangan else {
                return Err(e);
            };
            buat(cadangan).await
        }
        lain => lain,
    }
}

impl ClientSender {
    pub fn new(client: Arc<Client>) -> Self {
        Self {
            client,
            chat_timers: Arc::new(Mutex::new(HashMap::new())),
            addressing: Mutex::new(None),
        }
    }

    fn addressing_jid(&self, chat: &str) -> Option<String> {
        let pilih = |pair: &(Option<String>, Option<String>)| {
            if chat.ends_with("@g.us") {
                pair.1.clone().or_else(|| pair.0.clone())
            } else {
                pair.0.clone().or_else(|| pair.1.clone())
            }
        };
        let mut slot = self.addressing.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pair) = slot.as_ref() {
            return pilih(pair);
        }
        let pn = self.client.pn().map(|j| j.to_string());
        let lid = self.client.lid().map(|j| j.to_string());
        if pn.is_none() && lid.is_none() {
            return None;
        }
        let pair = (pn, lid);
        let hasil = pilih(&pair);
        *slot = Some(pair);
        hasil
    }

    /// Satu jalur kirim untuk [`Self::send_with_result`] dan
    /// [`Self::send_with_id`]. `message_id` `Some` = kunci stanza memakai ID
    /// itu (`SendOptions::message_id`), bukan ID buatan klien.
    fn kirim(
        &self,
        to: &str,
        message: wa::Message,
        extra_nodes: Vec<Node>,
        message_id: Option<String>,
    ) -> SendMessageBox<'_> {
        let client = self.client.clone();
        let to = to.to_string();
        Box::pin(async move {
            let jid: Jid = to.parse::<Jid>().map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_JID_INVALID,
                    &[("jid", &to), ("error", &e.to_string())],
                )
            })?;
            let message_for_result = message.clone();
            let mut message = message;
            let exp = self
                .chat_timers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&to)
                .map(|(detik, _)| *detik)
                .unwrap_or(0);
            terapkan_timer_ephemeral(&to, exp, &mut message);
            let mut opts = if extra_nodes.is_empty() {
                SendOptions::default()
            } else {
                SendOptions::default().with_extra_stanza_nodes(extra_nodes)
            };
            if let Some(id) = message_id {
                opts = opts.with_message_id(MessageId::new(&id).map_err(|e| {
                    i18n::log_fill(
                        i18n_log::PIPELINE_MSG_ID_INVALID,
                        &[("id", &id), ("error", &e.to_string())],
                    )
                })?);
            }
            let sent = kirim_ulang_grup(&client, &to, message, |message| {
                client.send(SendRequest::new(&jid, message).with_options(opts.clone()))
            })
            .await
            .map_err(|e| e.to_string())?;
            // `SendResult::message_id` — ID stanza yang benar-benar terbit.
            // Kalau kosong, jangan dikarang: `TextQuotedPrevious` akan gagal
            // eksplisit.
            Ok(SentMessage {
                message_id: sent.message_id.into_string(),
                message: message_for_result,
            })
        })
    }
}

/// Helper upload header kartu (gambar/video) ke CDN WhatsApp.
pub(super) fn kartu_header_pending(kartu: &oktz_plugin_api::kartu::Kartu) -> Option<PendingMedia> {
    let header = kartu.header.as_ref()?;
    let source = header.media.clone()?;
    Some(PendingMedia {
        kind: if header.video {
            MediaKind::Video
        } else {
            MediaKind::Image
        },
        source,
        caption: String::new(),
        mentions: Vec::new(),
        quote: None,
        gif_playback: header.gif_playback && header.video,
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
}

async fn upload_card_header(client: &Client, media: &PendingMedia) -> Result<wa::Message, String> {
    let data = load_media(&media.source).await.map_err(|e| e.to_string())?;
    if media.kind == MediaKind::Video {
        // `gifPlayback` saja tidak cukup untuk render header yang stabil:
        // klien juga butuh dimensi/durasi/thumbnail sebelum media terunduh.
        let (data, (metadata, thumb)) = proses_media_blocking(data, |data| {
            (metadata_mp4(data), buat_thumbnail(data, MediaKind::Video))
        })
        .await?;
        let up = client
            .upload(data, MediaType::Video, UploadOptions::default())
            .await
            .map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_UPLOAD_HEADER_FAILED,
                    &[("error", &e.to_string())],
                )
            })?;
        let mut msg = video_message(up, video_options(media, None, None));
        lengkapi_video_header(&mut msg, metadata, thumb, media.gif_playback);
        return Ok(msg);
    }
    let (data, (thumb, dims)) = proses_media_blocking(data, |data| {
        (buat_thumbnail(data, MediaKind::Image), dimensi_asli(data))
    })
    .await?;
    let up = client
        .upload(data, MediaType::Image, UploadOptions::default())
        .await
        .map_err(|e| {
            i18n::log_fill(
                i18n_log::PIPELINE_UPLOAD_HEADER_FAILED,
                &[("error", &e.to_string())],
            )
        })?;
    let mut msg = image_message(up, {
        let mut o = ImageOptions::default();
        o.mimetype = media.source.mimetype().map(str::to_string);
        o.jpeg_thumbnail = thumb;
        o
    });
    // Tanpa `width`/`height` klien WA merender kotak abu sampai media
    // diunduh, jadi dimensi asli ikut disertakan bila diketahui.
    if let Some((w, h)) = dims
        && let Some(img) = msg.image_message.as_option_mut()
    {
        img.width = Some(w);
        img.height = Some(h);
    }
    Ok(msg)
}

impl MessageSender for ClientSender {
    fn client(&self) -> Option<Arc<Client>> {
        Some(self.client.clone())
    }

    fn chat_timers(&self) -> Arc<Mutex<HashMap<String, (u32, i64)>>> {
        self.chat_timers.clone()
    }

    fn send(&self, to: &str, message: wa::Message, extra_nodes: Vec<Node>) -> SendBox<'_> {
        let client = self.client.clone();
        let to = to.to_string();
        Box::pin(async move {
            let jid: Jid = to.parse::<Jid>().map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_JID_INVALID,
                    &[("jid", &to), ("error", &e.to_string())],
                )
            })?;
            let mut message = message;
            let exp = self
                .chat_timers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&to)
                .map(|(detik, _)| *detik)
                .unwrap_or(0);
            terapkan_timer_ephemeral(&to, exp, &mut message);
            let opts = if extra_nodes.is_empty() {
                SendOptions::default()
            } else {
                SendOptions::default().with_extra_stanza_nodes(extra_nodes)
            };
            kirim_ulang_grup(&client, &to, message, |message| {
                client.send(SendRequest::new(&jid, message).with_options(opts.clone()))
            })
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    /// Pesan yang terkirim membawa ID dari server, jadi ID-nya dibawa
    /// apa adanya untuk kutipan balasan berikutnya.
    fn send_with_result(
        &self,
        to: &str,
        message: wa::Message,
        extra_nodes: Vec<Node>,
    ) -> SendMessageBox<'_> {
        self.kirim(to, message, extra_nodes, None)
    }

    fn send_with_id(
        &self,
        to: &str,
        message: wa::Message,
        extra_nodes: Vec<Node>,
        message_id: String,
    ) -> SendMessageBox<'_> {
        self.kirim(to, message, extra_nodes, Some(message_id))
    }

    /// `client.pn()` / `client.lid()`
    /// (`whatsapp-rust/src/client/accessors.rs:356,361`).
    fn bot_addressing_jid(&self, chat: &str) -> AddressingBox<'_> {
        let chat = chat.to_string();
        Box::pin(async move {
            // Grup addressing LID menyimpan participant sebagai LID, jadi bot
            // memakai LID-nya sendiri di grup; private chat tidak punya LID.
            self.addressing_jid(&chat)
                .ok_or_else(|| i18n::log_text(i18n_log::PIPELINE_NO_JID_BOT).to_string())
        })
    }
    fn send_media(&self, to: &str, media: PendingMedia) -> SendBox<'_> {
        let client = self.client.clone();
        let to = to.to_string();
        Box::pin(async move {
            let jid: Jid = to.parse::<Jid>().map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_JID_INVALID,
                    &[("jid", &to), ("error", &e.to_string())],
                )
            })?;
            let message = if let Some(mut preview) = media.preview {
                let data = match preview.src.as_ref() {
                    Some(src) => load_media(src).await.map_err(|e| e.to_string())?,
                    None => std::mem::take(&mut preview.bytes),
                };
                // Upload thumbnail gagal bukan error fatal: pakai thumbnail
                // mentah sebagai `jpegThumbnail` lalu tetap kirim pesannya.
                let (data, (dims, thumb)) = proses_media_blocking(data, |data| {
                    (dimensi_asli(data), buat_thumbnail_pratinjau(data))
                })
                .await?;
                let upload = client
                    .upload(
                        data.clone(),
                        MediaType::LinkThumbnail,
                        UploadOptions::default(),
                    )
                    .await;
                match upload {
                    Ok(up) => patch_preview(preview, &up, thumb, dims),
                    Err(_) => {
                        let mut message = preview.message;
                        if let Some(ext) = message.extended_text_message.as_option_mut() {
                            if let Some((w, h)) = dims {
                                ext.thumbnail_width = Some(w);
                                ext.thumbnail_height = Some(h);
                            }
                            ext.jpeg_thumbnail = thumb.or(Some(data));
                        }
                        message
                    }
                }
            } else {
                let data = load_media(&media.source).await.map_err(|e| e.to_string())?;
                let mut media = media;
                let perlu_thumb = media.jpeg_thumbnail.is_none();
                let perlu_dimensi = media.width.is_none() && media.height.is_none();
                let perlu_durasi =
                    media.kind == MediaKind::Video && media.duration_seconds.is_none();
                let (data, (thumb, dims, durasi)) = if perlu_thumb || perlu_dimensi || perlu_durasi
                {
                    let kind = media.kind;
                    proses_media_blocking(data, move |data| {
                        let thumb = if perlu_thumb {
                            buat_thumbnail(data, kind)
                        } else {
                            None
                        };
                        let metadata = if perlu_dimensi || perlu_durasi {
                            metadata_mp4(data)
                        } else {
                            None
                        };
                        let dims = if perlu_dimensi {
                            dimensi_asli(data).or_else(|| metadata.map(|m| (m.width, m.height)))
                        } else {
                            None
                        };
                        let durasi = metadata.map(|m| m.seconds).filter(|detik| *detik > 0);
                        (thumb, dims, durasi)
                    })
                    .await?
                } else {
                    (data, (None, None, None))
                };
                if media.jpeg_thumbnail.is_none()
                    && let Some(t) = thumb
                {
                    media.jpeg_thumbnail = Some(t);
                }
                if media.width.is_none()
                    && media.height.is_none()
                    && let Some((w, h)) = dims
                {
                    media.width = Some(w);
                    media.height = Some(h);
                }
                if media.duration_seconds.is_none() {
                    media.duration_seconds = durasi;
                }
                // Diagnostik sticker blank: panjang + sha256 file, hanya
                // kalau OKTZ_DEBUG_STIKER=1.
                let dbg_len = std::env::var_os("OKTZ_DEBUG_STIKER").map(|_| data.len());
                let upload = client
                    .upload(data, media.kind.upload_type(), UploadOptions::default())
                    .await
                    .map_err(|e| {
                        i18n::log_fill(
                            i18n_log::PIPELINE_UPLOAD_MEDIA_FAILED,
                            &[("error", &e.to_string())],
                        )
                    })?;
                let mut pesan = build_media_message(media.kind, upload, &media);
                let mut ada_audio = false;
                if media.kind == MediaKind::Sticker
                    && let Some(audio_src) = media.sticker.as_ref().and_then(|o| o.audio.clone())
                {
                    let audio_data = load_media(&audio_src).await.map_err(|e| e.to_string())?;
                    let audio_up = client
                        .upload(audio_data, MediaType::Audio, UploadOptions::default())
                        .await
                        .map_err(|e| {
                            i18n::log_fill(
                                i18n_log::PIPELINE_UPLOAD_STICKER_AUDIO_FAILED,
                                &[("error", &e.to_string())],
                            )
                        })?;
                    let audio = audio_message(audio_up, {
                        let mut o = AudioOptions::default();
                        o.mimetype = Some(
                            audio_src
                                .mimetype()
                                .unwrap_or("audio/ogg; codecs=opus")
                                .to_string(),
                        );
                        // Sound sticker bukan voice note: `ptt=true` membuat
                        // klien memperlakukannya sebagai VN dan gagal memutar.
                        o
                    });
                    if let Some(stiker) = pesan.sticker_message.as_option_mut() {
                        stiker.audio = Some(wa::message::sticker_message::Audio::AudioMessage(
                            Box::new(audio.audio_message.into_option().unwrap_or_default()),
                        ));
                        ada_audio = true;
                    }
                }
                if ada_audio {
                    pesan = bungkus_audio_sticker(pesan);
                }
                if let Some(len) = dbg_len {
                    let b = whatsapp_rust::waproto::codec::message_to_vec(&pesan);
                    let mut hex = String::with_capacity(b.len() * 2);
                    for byte in &b {
                        use std::fmt::Write;
                        let _ = write!(hex, "{byte:02x}");
                    }
                    tracing::info!(
                        target: "oktz_wa::stiker",
                        len,
                        hex,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_STIKER_WIRE)
                    );
                }
                pesan
            };
            let mut message = message;
            let exp = self
                .chat_timers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&to)
                .map(|(detik, _)| *detik)
                .unwrap_or(0);
            terapkan_timer_ephemeral(&to, exp, &mut message);
            kirim_ulang_grup(&client, &to, message, |message| {
                client.send(SendRequest::new(&jid, message))
            })
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    fn send_rich_media(&self, to: &str, rich: oktz_plugin_api::RichMedia) -> SendBox<'_> {
        let client = self.client.clone();
        let to = to.to_string();
        Box::pin(async move {
            let jid: Jid = to.parse::<Jid>().map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_JID_INVALID,
                    &[("jid", &to), ("error", &e.to_string())],
                )
            })?;
            let mut uploads = Vec::with_capacity(rich.items.len());
            for item in &rich.items {
                let data = load_media(&item.source).await.map_err(|e| e.to_string())?;
                let kind = match item.kind {
                    oktz_plugin_api::RichMediaKind::Audio => MediaType::Audio,
                    oktz_plugin_api::RichMediaKind::Image => MediaType::Image,
                };
                let up = client
                    .upload(data, kind, UploadOptions::default())
                    .await
                    .map_err(|e| {
                        i18n::log_fill(
                            i18n_log::PIPELINE_UPLOAD_MEDIA_FAILED,
                            &[("error", &e.to_string())],
                        )
                    })?;
                uploads.push(crate::rich::UploadedRichMedia {
                    file_sha256: up.file_sha256,
                    media_key: up.media_key,
                    file_enc_sha256: up.file_enc_sha256,
                    direct_path: up.direct_path,
                    media_key_timestamp: up.media_key_timestamp,
                    file_length: up.file_length,
                });
            }
            let mut message = crate::rich::rich_media_to_message(&rich, &uploads);
            let exp = self
                .chat_timers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&to)
                .map(|(detik, _)| *detik)
                .unwrap_or(0);
            terapkan_timer_ephemeral(&to, exp, &mut message);
            kirim_ulang_grup(&client, &to, message, |message| {
                client.send(SendRequest::new(&jid, message))
            })
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    /// Sticker pack (`stickerPackMessage`) — upload ZIP + thumbnail.
    fn send_sticker_pack(&self, to: &str, pack: PendingStickerPack) -> SendBox<'_> {
        let client = self.client.clone();
        let to = to.to_string();
        Box::pin(async move {
            let jid: Jid = to.parse::<Jid>().map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_JID_INVALID,
                    &[("jid", &to), ("error", &e.to_string())],
                )
            })?;
            let mut sticker_bytes: Vec<Vec<u8>> = Vec::new();
            let mut cover = Vec::new();
            for source in pack.stickers {
                let Some(source) = source else {
                    continue;
                };
                // Satu sticker gagal tidak boleh menggagalkan seluruh pack:
                // lewati sticker itu dan lanjut ke berikutnya.
                let bytes = match load_media(&source).await {
                    Ok(b) => b,
                    Err(e) => {
                        tracing::warn!(
                            error = %e,
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_STICKER_SKIP)
                        );
                        continue;
                    }
                };
                // Isi pack WAJIB WebP; sumber Sticker.ly sering PNG. WebP lolos
                // apa adanya (animasi utuh), jadi cuma PNG yang dikonversi.
                let bytes = oktz_plugin_api::gambar_ke_stiker_webp(&bytes, &[]).unwrap_or(bytes);
                if cover.is_empty() {
                    cover = bytes.clone();
                }
                sticker_bytes.push(bytes);
            }
            if sticker_bytes.is_empty() {
                return Err(i18n::log_text(i18n_log::PIPELINE_STICKER_PACK_EMPTY).to_string());
            }
            let stickers: Vec<_> = sticker_bytes
                .iter()
                .map(|bytes| {
                    let mut input = whatsapp_rust::wacore::sticker_pack::StickerInput::new(bytes);
                    input.emojis = pack.emojis.clone();
                    input.accessibility_label = Some(String::new());
                    input
                })
                .collect();
            let pack_id = format!(
                "{}-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or_default(),
                std::process::id()
            );
            let zip = whatsapp_rust::wacore::sticker_pack::create_sticker_pack_zip(
                &pack_id, &stickers, &cover,
            )
            .map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_STICKER_PACK_ZIP_FAILED,
                    &[("error", &e.to_string())],
                )
            })?;
            let media_key = oktz_plugin_api::buat_kunci_media();
            let cover_jpeg = oktz_plugin_api::gambar::sharp(&cover)
                .and_then(|g| g.ke_jpeg(80))
                .unwrap_or_else(|_| cover.clone());
            let zip_bytes = zip.zip_bytes.clone();
            let zip_upload = client
                .upload(
                    zip_bytes,
                    MediaType::StickerPack,
                    UploadOptions::new().with_media_key(media_key),
                )
                .await
                .map_err(|e| {
                    i18n::log_fill(
                        i18n_log::PIPELINE_STICKER_PACK_ZIP_UPLOAD_FAILED,
                        &[("error", &e.to_string())],
                    )
                })?;
            let thumb_upload = client
                .upload(
                    cover_jpeg,
                    MediaType::StickerPackThumbnail,
                    UploadOptions::new().with_media_key(media_key),
                )
                .await
                .map_err(|e| {
                    i18n::log_fill(
                        i18n_log::PIPELINE_STICKER_PACK_THUMB_UPLOAD_FAILED,
                        &[("error", &e.to_string())],
                    )
                })?;
            let metadata = whatsapp_rust::wacore::sticker_pack::StickerPackMetadata::new(
                pack_id,
                pack.name,
                pack.publisher,
            )
            .with_description(pack.description);
            let message = whatsapp_rust::wacore::sticker_pack::build_sticker_pack_message(
                &zip,
                &zip_upload.into(),
                &thumb_upload.into(),
                metadata,
            )
            .map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_STICKER_PACK_BUILD_FAILED,
                    &[("error", &e.to_string())],
                )
            })?;
            let mut message = message;
            let exp = self
                .chat_timers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&to)
                .map(|(detik, _)| *detik)
                .unwrap_or(0);
            terapkan_timer_ephemeral(&to, exp, &mut message);
            kirim_ulang_grup(&client, &to, message, |message| {
                client.send(SendRequest::new(&jid, message))
            })
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    /// Kartu native-flow dengan header gambar.
    ///
    /// Upload media header dulu, rakit `interactiveMessage`-nya, lalu kirim —
    /// `<biz>` disisipkan whatsapp-rust dari isi pesan.
    fn send_card(
        &self,
        to: &str,
        kartu: oktz_plugin_api::kartu::Kartu,
        header_media: Option<PendingMedia>,
        quote: Option<QuoteSource>,
        extra_nodes: Vec<Node>,
    ) -> SendBox<'_> {
        let client = self.client.clone();
        let to = to.to_string();
        Box::pin(async move {
            let jid: Jid = to.parse::<Jid>().map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_JID_INVALID,
                    &[("jid", &to), ("error", &e.to_string())],
                )
            })?;
            // `listMessage` hanya punya header teks; media header diabaikan.
            let is_list = kartu.list_message;
            let is_carousel = kartu.is_carousel();
            let header_media_msg = if is_list || is_carousel {
                None
            } else {
                match header_media {
                    Some(media) => Some(upload_card_header(&client, &media).await?),
                    None => None,
                }
            };
            let card_media_msgs = if is_carousel && !is_list {
                let mut hasil = Vec::with_capacity(kartu.cards.len());
                for card in &kartu.cards {
                    let media = kartu_header_pending(card);
                    match media {
                        None => hasil.push(None),
                        Some(media) => hasil.push(Some(upload_card_header(&client, &media).await?)),
                    }
                }
                Some(hasil)
            } else {
                None
            };
            let ci = kartu_context_info(&kartu, quote.as_ref());
            let mut message = if is_list {
                crate::cards::kartu_to_list_message(&kartu, ci)
            } else if let Some(media) = card_media_msgs {
                crate::cards::carousel_to_message(&kartu, &media, ci)
            } else {
                crate::cards::kartu_to_message(&kartu, header_media_msg, ci)
            };
            let exp = self
                .chat_timers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&to)
                .map(|(detik, _)| *detik)
                .unwrap_or(0);
            terapkan_timer_ephemeral(&to, exp, &mut message);
            let opts = if extra_nodes.is_empty() {
                SendOptions::default()
            } else {
                SendOptions::default().with_extra_stanza_nodes(extra_nodes)
            };
            kirim_ulang_grup(&client, &to, message, |message| {
                client.send(SendRequest::new(&jid, message).with_options(opts.clone()))
            })
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    /// `Client::revoke_message_raw` — hapus pesan orang lain di grup.
    ///
    /// Bot menghapus pesan orang lain di grup, jadi `RevokeType::Admin` —
    /// `RevokeType::Sender`-meaning `from_me=true` akan membuat WA mengarang
    /// pesan kosong alih-alih menghapus (`actions.rs:33-38`), dan `Admin`
    /// memang menolak di luar grup (`actions.rs:41-45`).
    fn delete_message(
        &self,
        chat: &str,
        message_id: &str,
        original_sender: &str,
        group_status: bool,
    ) -> SendBox<'_> {
        let client = self.client.clone();
        let chat = chat.to_string();
        let message_id = message_id.to_string();
        let original_sender = original_sender.to_string();
        Box::pin(async move {
            let chat_jid: Jid = chat.parse::<Jid>().map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_JID_GROUP_INVALID,
                    &[("jid", &chat), ("error", &e.to_string())],
                )
            })?;
            let sender_jid: Jid = original_sender.parse::<Jid>().map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_JID_SENDER_INVALID,
                    &[("jid", &original_sender), ("error", &e.to_string())],
                )
            })?;
            let tipe = RevokeType::Admin {
                original_sender: sender_jid,
            };
            if group_status {
                client
                    .revoke_message_raw_group_status(chat_jid, message_id, tipe)
                    .await
            } else {
                client.revoke_message_raw(chat_jid, message_id, tipe).await
            }
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    /// `Client::send_reaction_raw` dengan `MessageKey` pesan pemicu sebagai
    /// target.
    fn react(&self, chat: &str, target: &wa::MessageKey, emoji: &str) -> SendBox<'_> {
        let client = self.client.clone();
        let chat = chat.to_string();
        let target = target.clone();
        let emoji = emoji.to_string();
        Box::pin(async move {
            let jid: Jid = chat.parse::<Jid>().map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_JID_INVALID,
                    &[("jid", &chat), ("error", &e.to_string())],
                )
            })?;
            client
                .send_reaction_raw(jid, target, &emoji)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }
}
