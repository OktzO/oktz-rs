//! Unduh media pesan dari CDN WhatsApp (`m.download()` dan
//! `m.quoted.download()`).
//!
//! Jalurnya lewat `Client::download` yang menerima proto media mentah sebagai
//! `Downloadable`.
//!
//! Tiga hal yang perlu diketahui pembaca modul ini:
//!
//! - Handler plugin sinkron, sedangkan `Client::download` async. Unduhan
//!   terjadi di dalam handler karena bufernya dipakai untuk resize/tulis
//!   sebelum balasan dikirim, jadi jalurnya menunggu I/O dari thread blocking
//!   lewat [`crate::bridge::blokir`] — pola yang sama dengan `UreqHttp` yang
//!   memblokir selama request (`oktz-plugin-api/src/ureq_http.rs:1-7`).
//!   Handler plugin dijalankan di thread blocking (router), jadi `blokir` sah
//!   di kedua flavor runtime; test tidak pernah masuk sini karena pengirimnya
//!   stub — `Ctx` memakai `NoMediaFetch` dan gagal dengan alasan jelas.
//! - Kegagalan CDN langsung menjadi `Err`; belum ada re-enkripsi sisi klien.
//! - `download(filename)` yang menulis ke `storage/temp` tidak disediakan;
//!   pemanggil menerima byte-nya dan yang berurusan dengan berkas lokal tetap
//!   terblokir seperti sebelumnya.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use oktz_plugin_api::{IncomingKind, IncomingMedia, MediaError, MediaFetch, MediaOrigin};
use whatsapp_rust::download::DownloadLimits;
use whatsapp_rust::prelude::*;
use whatsapp_rust::wacore::download::{Downloadable, MediaType};
use whatsapp_rust::waproto::whatsapp as wa;

use crate::pipeline::extract_body;

/// Field CDN satu media, disalin dari proto supaya hidup lebih lama dari
/// `InboundMessage` (handler plugin dipanggil setelah `m` tidak lagi dipinjam).
#[derive(Debug, Clone)]
pub struct MediaData {
    /// Field info yang dibaca plugin.
    pub info: IncomingMedia,
    direct_path: Option<String>,
    static_url: Option<String>,
    media_key: Vec<u8>,
    file_enc_sha256: Vec<u8>,
    file_sha256: Vec<u8>,
    file_length: u64,
    media_type: MediaType,
}

impl Downloadable for MediaData {
    fn direct_path(&self) -> Option<&str> {
        self.direct_path.as_deref()
    }

    fn media_key(&self) -> Option<&[u8]> {
        // `Some(vec![])` dan `None` sama-sama berarti "tidak ada kunci":
        // mengembalikan slice kosong akan bikin `is_encrypted()` bohong.
        (!self.media_key.is_empty()).then_some(self.media_key.as_slice())
    }

    fn file_enc_sha256(&self) -> Option<&[u8]> {
        (!self.file_enc_sha256.is_empty()).then_some(self.file_enc_sha256.as_slice())
    }

    fn file_sha256(&self) -> Option<&[u8]> {
        (!self.file_sha256.is_empty()).then_some(self.file_sha256.as_slice())
    }

    fn file_length(&self) -> Option<u64> {
        Some(self.file_length)
    }

    fn app_info(&self) -> MediaType {
        self.media_type
    }

    /// `staticUrl` — ada di `imageMessage`/`videoMessage` kiriman saluran;
    /// kalau ada, unduhan melewati konstruksi host (`wacore/src/download.rs:132`).
    fn static_url(&self) -> Option<&str> {
        self.static_url.as_deref()
    }
}

impl MediaData {
    /// Kunci yang cukup untuk unduh: E2EE (`mediaKey`) atau plaintext
    /// (`fileSha256`, jalur saluran). Dua-duanya kosong = media hangus/burned
    /// — wacore akan menempuh jalur plaintext dan gagal dengan pesan internal
    /// yang tidak ramah ("Missing file_sha256 for unencrypted media").
    fn kunci_lengkap(&self) -> bool {
        !self.media_key.is_empty() || !self.file_sha256.is_empty()
    }

    /// Baca media dari proto pesan; `None` kalau pesannya bukan media.
    ///
    /// Urutannya: image → video → audio → sticker → document. Satu pesan hanya
    /// boleh punya satu media (WA tidak pernah mengirim dua).
    pub fn of(m: &wa::Message) -> Option<Self> {
        let b = m.get_base_message();
        let caption = extract_body(m).unwrap_or_default();

        if let Some(i) = b.image_message.as_option() {
            return Some(Self {
                info: IncomingMedia {
                    kind: IncomingKind::Image,
                    mimetype: i.mimetype.clone(),
                    file_name: None,
                    caption,
                },
                direct_path: i.direct_path.clone(),
                static_url: i.static_url.clone(),
                media_key: i.media_key.clone().unwrap_or_default(),
                file_enc_sha256: i.file_enc_sha256.clone().unwrap_or_default(),
                file_sha256: i.file_sha256.clone().unwrap_or_default(),
                file_length: i.file_length.unwrap_or_default(),
                media_type: MediaType::Image,
            });
        }
        if let Some(v) = b.video_message.as_option() {
            return Some(Self {
                info: IncomingMedia {
                    kind: IncomingKind::Video,
                    mimetype: v.mimetype.clone(),
                    file_name: None,
                    caption,
                },
                direct_path: v.direct_path.clone(),
                static_url: v.static_url.clone(),
                media_key: v.media_key.clone().unwrap_or_default(),
                file_enc_sha256: v.file_enc_sha256.clone().unwrap_or_default(),
                file_sha256: v.file_sha256.clone().unwrap_or_default(),
                file_length: v.file_length.unwrap_or_default(),
                media_type: MediaType::Video,
            });
        }
        if let Some(a) = b.audio_message.as_option() {
            return Some(Self {
                info: IncomingMedia {
                    kind: IncomingKind::Audio,
                    mimetype: a.mimetype.clone(),
                    file_name: None,
                    caption,
                },
                direct_path: a.direct_path.clone(),
                static_url: None,
                media_key: a.media_key.clone().unwrap_or_default(),
                file_enc_sha256: a.file_enc_sha256.clone().unwrap_or_default(),
                file_sha256: a.file_sha256.clone().unwrap_or_default(),
                file_length: a.file_length.unwrap_or_default(),
                media_type: MediaType::Audio,
            });
        }
        if let Some(s) = b.sticker_message.as_option() {
            return Some(Self {
                info: IncomingMedia {
                    kind: IncomingKind::Sticker,
                    mimetype: s.mimetype.clone(),
                    file_name: None,
                    caption,
                },
                direct_path: s.direct_path.clone(),
                static_url: None,
                media_key: s.media_key.clone().unwrap_or_default(),
                file_enc_sha256: s.file_enc_sha256.clone().unwrap_or_default(),
                file_sha256: s.file_sha256.clone().unwrap_or_default(),
                file_length: s.file_length.unwrap_or_default(),
                media_type: MediaType::Sticker,
            });
        }
        if let Some(d) = b.document_message.as_option() {
            return Some(Self {
                info: IncomingMedia {
                    kind: IncomingKind::Document,
                    mimetype: d.mimetype.clone(),
                    file_name: d.file_name.clone(),
                    caption,
                },
                direct_path: d.direct_path.clone(),
                static_url: None,
                media_key: d.media_key.clone().unwrap_or_default(),
                file_enc_sha256: d.file_enc_sha256.clone().unwrap_or_default(),
                file_sha256: d.file_sha256.clone().unwrap_or_default(),
                file_length: d.file_length.unwrap_or_default(),
                media_type: MediaType::Document,
            });
        }
        None
    }
}

/// Unduhan media pesan masuk (pemicu dan kutipan).
pub struct WaMediaFetch {
    client: Arc<Client>,
    trigger: Option<MediaData>,
    quoted: Option<MediaData>,
    quoted_audio: Option<MediaData>,
    indexed: Arc<Mutex<HashMap<String, MediaData>>>,
}

impl std::fmt::Debug for WaMediaFetch {
    /// `Client` tidak `Debug`; yang berguna saat gagal cuma ada-tidaknya media.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaMediaFetch")
            .field("ada_media_pemicu", &self.trigger.is_some())
            .field("ada_media_kutipan", &self.quoted.is_some())
            .finish()
    }
}

/// Kunci hilang (mediaKey + fileSha256 dua-duanya kosong) = media view once
/// yang sudah hangus / dibakar server. Pesan diawali "Gagal download" supaya
/// `.rvo` memetakannya ke teks "kadaluarsa" alih-alih membocorkan galat
/// internal wacore ("Missing file_sha256 for unencrypted media").
fn validasi_kunci(data: &MediaData, origin: MediaOrigin) -> Result<(), MediaError> {
    if data.kunci_lengkap() {
        return Ok(());
    }
    Err(MediaError {
        message: format!(
            "Gagal download media {}: kunci media hilang (media view once sudah hangus)",
            origin.label()
        ),
    })
}

impl MediaFetch for WaMediaFetch {
    fn download(&self, origin: MediaOrigin) -> Result<Vec<u8>, MediaError> {
        let data = match origin {
            MediaOrigin::Trigger => self.trigger.clone(),
            MediaOrigin::Quoted => self.quoted.clone(),
            MediaOrigin::Indexed(ref id) => self
                .indexed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(id)
                .cloned(),
        };
        let Some(data) = data else {
            return Err(MediaError {
                message: format!("tidak ada media di {}", origin.label()),
            });
        };
        // Kunci hilang = media hangus; jangan sampai wacore melempar galat
        // internal yang tidak ramah ke pengguna.
        validasi_kunci(&data, origin.clone())?;
        let client = self.client.clone();
        let label = origin.label();
        // Handler sinkron memanggil ini dari thread blocking (router), jadi
        // `blokir` sah di kedua flavor runtime — lihat `crate::bridge`.
        crate::bridge::blokir(client.download(&data, DownloadLimits::default()))
            .map_err(|e| MediaError {
                message: format!("unduh media {label}: {e}"),
            })?
            .map_err(|e| MediaError {
                message: format!("unduh media {label} gagal: {e}"),
            })
    }

    fn download_quoted_audio(&self) -> Result<Vec<u8>, MediaError> {
        let Some(data) = self.quoted_audio.clone() else {
            return Err(MediaError {
                message: "tidak ada audio sticker di pesan yang di-reply".to_string(),
            });
        };
        validasi_kunci(&data, MediaOrigin::Quoted)?;
        let client = self.client.clone();
        crate::bridge::blokir(client.download(&data, DownloadLimits::default()))
            .map_err(|e| MediaError {
                message: format!("unduh audio sticker: {e}"),
            })?
            .map_err(|e| MediaError {
                message: format!("unduh audio sticker gagal: {e}"),
            })
    }
}

/// Media pesan yang di-reply, kalau ada (`contextInfo.quotedMessage`).
fn quoted_context_info(m: &wa::Message) -> Option<&wa::ContextInfo> {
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
    ]
    .into_iter()
    .flatten()
    .next()
}

fn quoted_media_of(m: &wa::Message) -> Option<MediaData> {
    MediaData::of(quoted_context_info(m)?.quoted_message.as_option()?)
}

fn quoted_audio_of(m: &wa::Message) -> Option<MediaData> {
    let quoted = quoted_context_info(m)?.quoted_message.as_option()?;
    let sticker = quoted.get_base_message().sticker_message.as_option()?;
    let audio = match sticker.audio.as_ref()? {
        wa::message::sticker_message::Audio::AudioMessage(audio) => audio,
        _ => return None,
    };
    Some(MediaData {
        info: IncomingMedia {
            kind: IncomingKind::Audio,
            mimetype: audio.mimetype.clone(),
            file_name: None,
            caption: String::new(),
        },
        direct_path: audio.direct_path.clone(),
        static_url: None,
        media_key: audio.media_key.clone().unwrap_or_default(),
        file_enc_sha256: audio.file_enc_sha256.clone().unwrap_or_default(),
        file_sha256: audio.file_sha256.clone().unwrap_or_default(),
        file_length: audio.file_length.unwrap_or_default(),
        media_type: MediaType::Audio,
    })
}

/// Susun isi `Ctx::media` dan `Ctx::media_fetch` untuk satu pesan masuk.
///
/// `client` = `None` untuk pengirim stub (test): `Ctx::media` tetap dibaca
/// plugin, tapi unduhannya menolak dengan alasan jelas lewat `NoMediaFetch`.
pub fn ctx_media(
    client: Option<Arc<Client>>,
    m: &InboundMessage,
    recent: &Arc<Mutex<HashMap<String, MediaData>>>,
) -> (Option<IncomingMedia>, Option<Arc<dyn MediaFetch>>) {
    let trigger = MediaData::of(&m.message);
    let quoted = quoted_media_of(&m.message);
    let quoted_audio = quoted_audio_of(&m.message);
    let info = trigger.as_ref().map(|d| d.info.clone());
    let fetch: Option<Arc<dyn MediaFetch>> = match client {
        Some(client)
            if trigger.is_some()
                || quoted.is_some()
                || quoted_audio.is_some()
                || !recent.lock().unwrap_or_else(|e| e.into_inner()).is_empty() =>
        {
            Some(Arc::new(WaMediaFetch {
                client,
                trigger,
                quoted,
                quoted_audio,
                indexed: Arc::clone(recent),
            }))
        }
        _ => None,
    };
    (info, fetch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::waproto::protobuf::MessageField;
    use whatsapp_rust::waproto::whatsapp as wa;

    fn gambar() -> wa::Message {
        let mut m = wa::Message::default();
        m.image_message = MessageField::some({
            let mut img = wa::message::ImageMessage::default();
            img.direct_path = Some("/v/t62/gambar".to_string());
            img.media_key = Some(vec![1, 2, 3]);
            img.file_enc_sha256 = Some(vec![4, 5]);
            img.file_sha256 = Some(vec![6, 7]);
            img.file_length = Some(1234);
            img.mimetype = Some("image/jpeg".to_string());
            img.caption = Some("kucing lucu".to_string());
            img
        });
        m
    }

    #[test]
    fn media_gambar_membawa_field_cdn_dan_info_wire() {
        let d = MediaData::of(&gambar()).expect("harus media");
        assert_eq!(d.info.kind, IncomingKind::Image);
        assert_eq!(d.info.mimetype.as_deref(), Some("image/jpeg"));
        assert_eq!(d.info.file_name, None);
        assert_eq!(d.info.caption, "kucing lucu");
        assert_eq!(d.direct_path(), Some("/v/t62/gambar"));
        assert_eq!(d.media_key(), Some([1u8, 2, 3].as_slice()));
        assert_eq!(d.file_length(), Some(1234));
        assert_eq!(d.app_info(), MediaType::Image);
        // Nilai tipe wire yang dipakai plugin.
        assert_eq!(d.info.kind.wire(), "imageMessage");
    }

    #[test]
    fn pesan_teks_bukan_media() {
        let mut m = wa::Message::default();
        m.conversation = Some("halo".to_string());
        assert!(MediaData::of(&m).is_none());
    }

    #[test]
    fn dokumen_membawa_nama_berkas() {
        let mut m = wa::Message::default();
        m.document_message = MessageField::some({
            let mut d = wa::message::DocumentMessage::default();
            d.direct_path = Some("/v/dok".to_string());
            d.media_key = Some(vec![9]);
            d.file_name = Some("laporan.pdf".to_string());
            d.file_length = Some(42);
            d
        });
        let d = MediaData::of(&m).expect("harus media");
        assert_eq!(d.info.kind, IncomingKind::Document);
        assert_eq!(d.info.file_name.as_deref(), Some("laporan.pdf"));
        assert_eq!(d.info.caption, "");
        assert_eq!(d.app_info(), MediaType::Document);
    }

    #[test]
    fn kunci_hilang_dua_duanya_tidak_bisa_diunduh() {
        // View once hangus: directPath ada, mediaKey & fileSha256 kosong.
        let d = MediaData {
            info: IncomingMedia {
                kind: IncomingKind::Image,
                mimetype: None,
                file_name: None,
                caption: String::new(),
            },
            direct_path: Some("/v/x".to_string()),
            static_url: None,
            media_key: Vec::new(),
            file_enc_sha256: Vec::new(),
            file_sha256: Vec::new(),
            file_length: 10,
            media_type: MediaType::Image,
        };
        assert!(
            !d.kunci_lengkap(),
            "mediaKey + fileSha256 dua-duanya kosong"
        );
        assert!(!d.is_encrypted());

        // E2EE biasa: mediaKey ada → bisa diunduh.
        let e2ee = MediaData {
            media_key: vec![1, 2, 3],
            ..d.clone()
        };
        assert!(e2ee.kunci_lengkap());
        assert!(e2ee.is_encrypted());
    }

    #[test]
    fn download_kunci_hilang_memberi_pesan_gagal_download() {
        // Tanpa client nyata: validasi kunci mencegah wacore melempar galat
        // internal "Missing file_sha256 for unencrypted media".
        let d = MediaData {
            info: IncomingMedia {
                kind: IncomingKind::Image,
                mimetype: None,
                file_name: None,
                caption: String::new(),
            },
            direct_path: Some("/v/x".to_string()),
            static_url: None,
            media_key: Vec::new(),
            file_enc_sha256: Vec::new(),
            file_sha256: Vec::new(),
            file_length: 10,
            media_type: MediaType::Image,
        };
        let e = validasi_kunci(&d, MediaOrigin::Quoted).expect_err("harus gagal");
        assert!(
            e.message.starts_with("Gagal download"),
            "pesan harus dipetakan ke kadaluarsa: {}",
            e.message
        );
        // E2EE: lolos.
        let e2ee = MediaData {
            media_key: vec![1, 2, 3],
            ..d
        };
        assert!(validasi_kunci(&e2ee, MediaOrigin::Quoted).is_ok());
    }

    #[test]
    fn media_tanpa_kunci_dianggap_tidak_terenkripsi() {
        // Kiriman saluran: `mediaKey` tidak ada dan `staticUrl` yang dipakai.
        let d = MediaData {
            info: IncomingMedia {
                kind: IncomingKind::Image,
                mimetype: None,
                file_name: None,
                caption: String::new(),
            },
            direct_path: None,
            static_url: Some("https://mmg.whatsapp.net/x".to_string()),
            media_key: Vec::new(),
            file_enc_sha256: Vec::new(),
            file_sha256: Vec::new(),
            file_length: 10,
            media_type: MediaType::Image,
        };
        assert!(!d.is_encrypted());
        assert_eq!(d.static_url(), Some("https://mmg.whatsapp.net/x"));
        assert_eq!(d.file_enc_sha256(), None);
    }

    #[test]
    fn kutipan_media_dibaca_dari_context_info() {
        let mut ci = wa::ContextInfo::default();
        ci.quoted_message = MessageField::some(gambar());
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some(".ganti-large".to_string());
        ext.context_info = MessageField::some(ci);
        let mut pesan = wa::Message::default();
        pesan.extended_text_message = MessageField::some(ext);
        let q = quoted_media_of(&pesan).expect("kutipan harus terbaca");
        assert_eq!(q.info.kind, IncomingKind::Image);
        assert_eq!(q.direct_path(), Some("/v/t62/gambar"));
        // Pesan pemicunya sendiri teks: `Ctx::media` harus kosong.
        assert!(MediaData::of(&pesan).is_none());
    }

    #[test]
    fn kutipan_sound_sticker_menyimpan_audio() {
        let mut audio = wa::message::AudioMessage::default();
        audio.mimetype = Some("audio/ogg; codecs=opus".to_string());
        audio.media_key = Some(vec![1, 2, 3]);
        audio.direct_path = Some("/v/audio".to_string());
        audio.file_sha256 = Some(vec![4, 5]);
        audio.file_enc_sha256 = Some(vec![6, 7]);
        audio.file_length = Some(99);
        let mut sticker = wa::message::StickerMessage::default();
        sticker.audio = Some(wa::message::sticker_message::Audio::AudioMessage(Box::new(
            audio,
        )));
        let mut inner = wa::Message::default();
        inner.sticker_message = MessageField::some(sticker);
        let mut wrapper = wa::message::FutureProofMessage::default();
        wrapper.message = MessageField::some(inner);

        let mut ci = wa::ContextInfo::default();
        ci.quoted_message = MessageField::some({
            let mut quoted = wa::Message::default();
            quoted.audio_sticker_message = MessageField::some(wrapper);
            quoted
        });
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some(".swm Foto-AI".to_string());
        ext.context_info = MessageField::some(ci);
        let mut pesan = wa::Message::default();
        pesan.extended_text_message = MessageField::some(ext);

        let q = quoted_audio_of(&pesan).expect("audio sticker harus terbaca");
        assert_eq!(q.info.kind, IncomingKind::Audio);
        assert_eq!(q.info.mimetype.as_deref(), Some("audio/ogg; codecs=opus"));
        assert_eq!(q.direct_path(), Some("/v/audio"));
        assert_eq!(q.media_key(), Some([1u8, 2, 3].as_slice()));
        assert_eq!(q.file_length(), Some(99));
    }
}
