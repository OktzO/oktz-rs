//! Model kartu interaktif WhatsApp (native flow) untuk plugin.
//!
//! Bentuk yang dirender WA: `interactiveMessage` dibungkus `viewOnceMessage`
//! (tipe `FutureProofMessage`) + `messageContextInfo` berisi
//! `deviceListMetadata` versi 2 + stanza node `biz`. Bentuk legacy
//! (`ListMessage`, `interactiveButtons` telanjang) relay-nya sukses tapi
//! dibuang WA — jangan dipakai.
//!
//! `ponytail:` `AIRich` (kartu unifiedResponse) dan `templateMessage` belum
//! ada di sini. Carousel horizontal memakai [`Kartu::cards`].

use serde::Serialize;
use serde_json::Value;

use crate::registry::MediaSource;

/// Parameter tombol native-flow — JSON mentah yang jadi `buttonParamsJson`.
///
/// `serde_json::Value` biasa tidak bisa `Eq` (angka bisa NaN), padahal
/// `Reply` harus `Eq`. Wrapper ini tetap bisa diindeks
/// (`params["display_text"]`) dan dibandingkan lewat isi JSON-nya.
#[derive(Debug, Clone, Default)]
pub struct Params(Value);

impl Params {
    pub fn baru(nilai: Value) -> Self {
        Self(nilai)
    }

    /// Isi JSON-nya.
    pub fn nilai(&self) -> &Value {
        &self.0
    }

    /// Bentuk teks yang dikirim ke WA (`buttonParamsJson`).
    pub fn json(&self) -> String {
        self.0.to_string()
    }
}

impl PartialEq for Params {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for Params {}

impl From<Value> for Params {
    fn from(nilai: Value) -> Self {
        Self(nilai)
    }
}

impl std::ops::Index<&str> for Params {
    type Output = Value;

    fn index(&self, key: &str) -> &Value {
        &self.0[key]
    }
}

/// Nama aksi tombol native-flow. WA membaca `name` sebagai string literal;
/// nama yang salah membuat tombol hilang tanpa error sama sekali, jadi
/// daftar ini enum dan bukan string bebas.
///
/// Daftar aksi yang dikenali WA: `quick_reply`, `single_select`, `cta_url`,
/// `cta_copy`, `cta_call`, `cta_reminder`, `cta_cancel_reminder`,
/// `address_message`, `send_location`, dan slot kosong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AksiTombol {
    /// `quick_reply` — balasan cepat: isi `id` = command yang dijalankan.
    BalasanCepat,
    /// `single_select` — daftar pilihan; isinya `buttonParamsJson` berisi
    /// `title`, `sections[]`, dan `icon`.
    PilihSatuan,
    /// `cta_url` — tombol buka tautan.
    BukaUrl,
    /// `cta_copy` — tombol salin teks.
    Salin,
    /// `cta_call` — tombol telepon.
    Telepon,
    /// `cta_reminder` — tombol buat pengingat.
    Pengingat,
    /// `cta_cancel_reminder` — tombol batalkan pengingat.
    BatalPengingat,
    /// `address_message` — kirim alamat.
    Alamat,
    /// `send_location` — kirim lokasi.
    Lokasi,
    /// `""` — slot tombol tanpa aksi. WA memerlukan minimal satu tombol
    /// non-aksi agar native-flow dirender.
    Kosong,
}

impl AksiTombol {
    /// String yang dibaca WA (`name` di `NativeFlowButton`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BalasanCepat => "quick_reply",
            Self::PilihSatuan => "single_select",
            Self::BukaUrl => "cta_url",
            Self::Salin => "cta_copy",
            Self::Telepon => "cta_call",
            Self::Pengingat => "cta_reminder",
            Self::BatalPengingat => "cta_cancel_reminder",
            Self::Alamat => "address_message",
            Self::Lokasi => "send_location",
            Self::Kosong => "",
        }
    }

    /// Nama aksi wire. `None` = nama di luar daftar yang dikenal WA.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "quick_reply" => Self::BalasanCepat,
            "single_select" => Self::PilihSatuan,
            "cta_url" => Self::BukaUrl,
            "cta_copy" => Self::Salin,
            "cta_call" => Self::Telepon,
            "cta_reminder" => Self::Pengingat,
            "cta_cancel_reminder" => Self::BatalPengingat,
            "address_message" => Self::Alamat,
            "send_location" => Self::Lokasi,
            "" => Self::Kosong,
            _ => return None,
        })
    }
}

/// Satu tombol native-flow. `params` objek yang jadi `buttonParamsJson` —
/// bentuknya sudah ditentukan WA, jadi plugin yang menyusunnya, pipeline
/// hanya memetakan `aksi`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tombol {
    pub name: String,
    pub aksi: AksiTombol,
    pub params: Params,
}

impl Tombol {
    pub fn baru(aksi: AksiTombol, params: Value) -> Self {
        Self {
            name: aksi.as_str().to_string(),
            aksi,
            params: Params::baru(params),
        }
    }

    /// Tombol dari nama aksi wire.
    /// `None` = nama di luar daftar yang dikenal WA.
    pub fn dari_nama(name: &str, params: Value) -> Option<Self> {
        Some(Self::baru(AksiTombol::from_name(name)?, params))
    }

    /// `quick_reply` — `{"display_text", "id"}`. `id` = command yang
    /// dijalankan saat tombol ditekan.
    pub fn balas_cepat(display_text: impl Into<String>, id: impl Into<String>) -> Self {
        Self::baru(
            AksiTombol::BalasanCepat,
            serde_json::json!({
                "display_text": display_text.into(),
                "id": id.into(),
            }),
        )
    }

    /// `cta_copy` — `{"display_text", "id", "copy_code"}`.
    pub fn salin(
        display_text: impl Into<String>,
        id: impl Into<String>,
        copy_code: impl Into<String>,
    ) -> Self {
        Self::baru(
            AksiTombol::Salin,
            serde_json::json!({
                "display_text": display_text.into(),
                "id": id.into(),
                "copy_code": copy_code.into(),
            }),
        )
    }

    /// `cta_url` — `{"display_text", "url", "merchant_url"}`.
    pub fn buka_url(display_text: impl Into<String>, url: impl Into<String>) -> Self {
        let url = url.into();
        Self::baru(
            AksiTombol::BukaUrl,
            serde_json::json!({
                "display_text": display_text.into(),
                "url": url,
                "merchant_url": url,
            }),
        )
    }

    /// `cta_call` — `{"display_text", "phone_number"}`.
    pub fn telepon(display_text: impl Into<String>, nomor: impl Into<String>) -> Self {
        Self::baru(
            AksiTombol::Telepon,
            serde_json::json!({
                "display_text": display_text.into(),
                "phone_number": nomor.into(),
            }),
        )
    }

    /// `single_select` — `{"title", "sections", "icon"}`.
    pub fn pilih(daftar: &Daftar) -> Self {
        Self::baru(
            AksiTombol::PilihSatuan,
            serde_json::to_value(daftar).unwrap_or(Value::Null),
        )
    }
}

/// Satu baris di dalam `single_select`. Field yang tidak diisi dilewati dari
/// `buttonParamsJson` — bentuk akhir sudah ditentukan WA, bukan kita.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Baris {
    pub title: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl Baris {
    pub fn baru(title: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            id: id.into(),
            header: None,
            description: None,
        }
    }

    pub fn header(mut self, h: impl Into<String>) -> Self {
        self.header = Some(h.into());
        self
    }

    pub fn description(mut self, d: impl Into<String>) -> Self {
        self.description = Some(d.into());
        self
    }
}

/// Satu section `single_select`.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Bagian {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight_label: Option<String>,
    pub rows: Vec<Baris>,
}

impl Bagian {
    pub fn baru(title: impl Into<String>) -> Self {
        Self {
            title: Some(title.into()),
            highlight_label: None,
            rows: Vec::new(),
        }
    }

    pub fn highlight_label(mut self, h: impl Into<String>) -> Self {
        self.highlight_label = Some(h.into());
        self
    }

    pub fn baris(mut self, row: Baris) -> Self {
        self.rows.push(row);
        self
    }
}

/// Isi `buttonParamsJson` untuk `single_select`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Daftar {
    pub title: String,
    pub sections: Vec<Bagian>,
    /// `icon` — WA mengenal `"DEFAULT"` dan `"REVIEW"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

impl Daftar {
    pub fn baru(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            sections: Vec::new(),
            icon: None,
        }
    }

    pub fn bagian(mut self, bagian: Bagian) -> Self {
        self.sections.push(bagian);
        self
    }

    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

/// Header kartu: judul, subjudul, dan media yang jadi sampul
/// (`interactiveMessage.header`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KartuHeader {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    /// Media header. `None` = header tanpa gambar (WA tetap render judulnya).
    pub media: Option<MediaSource>,
    /// `true` = media header video. Harus terpisah dari `media` karena
    /// upload/kirim video beda jalur.
    pub video: bool,
    /// `gifPlayback: true` untuk header video.
    pub gif_playback: bool,
}

impl From<crate::registry::CardHeader> for KartuHeader {
    fn from(h: crate::registry::CardHeader) -> Self {
        let video = matches!(h.media, Some(crate::registry::CardMedia::Video { .. }));
        let media = match h.media {
            Some(crate::registry::CardMedia::Image { source }) => Some(source),
            Some(crate::registry::CardMedia::Video { source }) => Some(source),
            _ => None,
        };
        Self {
            title: h.title,
            subtitle: h.subtitle,
            video,
            gif_playback: h.gif_playback,
            media,
        }
    }
}

impl KartuHeader {
    pub fn baru() -> Self {
        Self::default()
    }

    pub fn judul(mut self, judul: impl Into<String>) -> Self {
        self.title = Some(judul.into());
        self
    }

    pub fn subjudul(mut self, sub: impl Into<String>) -> Self {
        self.subtitle = Some(sub.into());
        self
    }

    pub fn media(mut self, media: MediaSource) -> Self {
        self.media = Some(media);
        self
    }

    pub fn video(mut self) -> Self {
        self.video = true;
        self
    }

    pub fn video_gif(mut self) -> Self {
        self.video = true;
        self.gif_playback = true;
        self
    }
}

/// Kartu native-flow: body, footer, header, tombol, `messageParamsJson`, dan
/// mention.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Kartu {
    /// `body.text` — teks utama kartu.
    pub body: String,
    /// `footer.text`. `None` = footer tidak dikirim.
    pub footer: Option<String>,
    /// `header`. `None` = tanpa header.
    pub header: Option<KartuHeader>,
    /// Header model lama (kompatibilitas tes/plugin).
    pub header_card: Option<crate::registry::CardHeader>,
    /// `nativeFlowMessage.buttons`.
    pub buttons: Vec<Tombol>,
    /// `true` = kirim sebagai `listMessage` (sistem list terbaru WhatsApp),
    /// bukan `interactiveMessage` native-flow. Tombol `single_select` dan
    /// `quick_reply` jadi baris list; node `<biz><list/></biz>` disisipkan
    /// pipeline. Native-flow `single_select` tidak dirender di WA iOS/Business.
    pub list_message: bool,
    /// `nativeFlowMessage.messageParamsJson` — `bottom_sheet`,
    /// `limited_time_offer`, `tap_target_configuration`.
    pub params: Option<Params>,
    /// `contextInfo.mentionedJid` — mention di dalam kartu.
    pub mentions: Vec<String>,
    /// `true` = kartu mengutip pesan pemicu.
    ///
    /// Default `false`: mengutip pemicu harus diminta eksplisit.
    pub quote: bool,
    /// `contextInfo.isForwarded`.
    pub forwarded: bool,
    /// `contextInfo.forwardingScore`.
    pub forwarding_score: Option<u32>,
    /// `contextInfo.participant` (mis. `"0@s.whatsapp.net"`).
    pub participant: Option<String>,
    /// `contextInfo.quotedMessage` — teks yang dikutip (`conversation`).
    pub quote_teks: Option<String>,
    /// `true` = kartu mengutip `orderMessage` dari akun resmi WhatsApp
    /// (`0@s.whatsapp.net`).
    pub quote_order: bool,
    /// `contextInfo.forwardedNewsletterMessageInfo` — badge saluran.
    pub newsletter: Option<crate::registry::NewsletterInfo>,
    /// `contextInfo` model lama (kompatibilitas tes/plugin).
    pub context_card: Option<Box<crate::registry::CardContext>>,
    /// Teks cadangan kalau kartu gagal terkirim, supaya user tetap mendapat
    /// isi pesan walau WA menolak merender kartunya.
    pub fallback_teks: Option<String>,
    /// Kartu-kartu carousel horizontal (`interactiveMessage.carouselMessage`).
    ///
    /// Tidak kosong = kartu ini dikirim sebagai carousel; body/footer/context
    /// milik kartu luar dipakai, sedangkan tiap elemen di sini jadi satu kartu
    /// yang bisa digeser dan boleh punya header media + tombol sendiri.
    pub cards: Vec<Kartu>,
}

impl Kartu {
    pub fn baru(body: impl Into<String>) -> Self {
        Self {
            body: body.into(),
            ..Default::default()
        }
    }

    pub fn footer(mut self, footer: impl Into<String>) -> Self {
        self.footer = Some(footer.into());
        self
    }

    pub fn header(mut self, header: KartuHeader) -> Self {
        self.header = Some(header);
        self
    }

    pub fn tombol(mut self, tombol: Tombol) -> Self {
        self.buttons.push(tombol);
        self
    }

    pub fn kartu(mut self, kartu: Kartu) -> Self {
        self.cards.push(kartu);
        self
    }

    pub fn is_carousel(&self) -> bool {
        !self.cards.is_empty()
    }

    pub fn sebagai_list(mut self) -> Self {
        self.list_message = true;
        self
    }

    pub fn params(mut self, params: Value) -> Self {
        self.params = Some(Params::baru(params));
        self
    }

    pub fn mention(mut self, jid: impl Into<String>) -> Self {
        self.mentions.push(jid.into());
        self
    }

    /// Kartu mengutip pesan pemicu.
    pub fn with_quote(mut self) -> Self {
        self.quote = true;
        self
    }

    /// Kartu ditandai sebagai pesan ter-forward (`isForwarded: true`).
    pub fn forwarded(mut self) -> Self {
        self.forwarded = true;
        self
    }

    /// `contextInfo.forwardingScore`.
    pub fn forwarding_score(mut self, skor: u32) -> Self {
        self.forwarding_score = Some(skor);
        self
    }

    /// `contextInfo.participant` (mis. `"0@s.whatsapp.net"`).
    pub fn participant(mut self, participant: impl Into<String>) -> Self {
        self.participant = Some(participant.into());
        self
    }

    /// Kartu mengutip teks tertentu (`quotedMessage: { conversation }`).
    pub fn quote_teks(mut self, teks: impl Into<String>) -> Self {
        self.quote_teks = Some(teks.into());
        self
    }

    /// Kartu mengutip `orderMessage` dari akun resmi WhatsApp.
    pub fn quote_order(mut self) -> Self {
        self.quote_order = true;
        self
    }

    /// Teks cadangan kalau kartu gagal terkirim.
    pub fn fallback_teks(mut self, teks: impl Into<String>) -> Self {
        self.fallback_teks = Some(teks.into());
        self
    }

    /// Badge saluran.
    pub fn saluran(
        mut self,
        jid: impl Into<String>,
        nama: impl Into<String>,
        server_id: i64,
    ) -> Self {
        self.newsletter = Some(crate::registry::NewsletterInfo {
            jid: jid.into(),
            name: nama.into(),
            server_message_id: server_id,
        });
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nama_aksi_sesuai_daftar_wa() {
        assert_eq!(AksiTombol::BalasanCepat.as_str(), "quick_reply");
        assert_eq!(AksiTombol::PilihSatuan.as_str(), "single_select");
        assert_eq!(AksiTombol::BukaUrl.as_str(), "cta_url");
        assert_eq!(AksiTombol::Salin.as_str(), "cta_copy");
        assert_eq!(
            AksiTombol::from_name("quick_reply"),
            Some(AksiTombol::BalasanCepat)
        );
        assert_eq!(AksiTombol::from_name("cta_misterius"), None);
    }

    #[test]
    fn tombol_balas_cepat_memakai_display_text_dan_id() {
        let t = Tombol::balas_cepat("🧀 Owner", ".owner");
        assert_eq!(t.aksi, AksiTombol::BalasanCepat);
        assert_eq!(t.params["display_text"], "🧀 Owner");
        assert_eq!(t.params["id"], ".owner");
    }

    #[test]
    fn tombol_salin_memuat_copy_code() {
        let t = Tombol::salin("📋 Copy", "copy", "halo");
        assert_eq!(t.params["display_text"], "📋 Copy");
        assert_eq!(t.params["id"], "copy");
        assert_eq!(t.params["copy_code"], "halo");
    }

    #[test]
    fn tombol_url_menyalin_ke_merchant_url() {
        let t = Tombol::buka_url("🥐 GitHub", "https://github.com/OktzO");
        assert_eq!(t.params["url"], "https://github.com/OktzO");
        assert_eq!(t.params["merchant_url"], "https://github.com/OktzO");
    }

    #[test]
    fn single_select_menghasilkan_params() {
        let daftar = Daftar::baru("🍃 List Menu")
            .bagian(
                Bagian::baru("Berikut adalah pilihan nya (1 kategori)")
                    .baris(Baris::baru("🏠 main", ".menucat main").description("12 command")),
            )
            .icon("DEFAULT");
        let t = Tombol::pilih(&daftar);
        assert_eq!(t.aksi, AksiTombol::PilihSatuan);
        assert_eq!(t.params["title"], "🍃 List Menu");
        assert_eq!(t.params["icon"], "DEFAULT");
        assert_eq!(
            t.params["sections"][0]["title"],
            "Berikut adalah pilihan nya (1 kategori)"
        );
        assert_eq!(t.params["sections"][0]["rows"][0]["title"], "🏠 main");
        assert_eq!(
            t.params["sections"][0]["rows"][0]["description"],
            "12 command"
        );
        assert_eq!(t.params["sections"][0]["rows"][0]["id"], ".menucat main");
    }

    #[test]
    fn bagian_tanpa_judul_tidak_muncul_di_json() {
        let bagian = Bagian::default().baris(Baris::baru("a", ".a"));
        let json = serde_json::to_value(&bagian).unwrap();
        assert!(json.get("title").is_none(), "{json}");
        assert!(json.get("highlight_label").is_none(), "{json}");
        assert_eq!(json["rows"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn kartu_menyimpan_semua_bagian() {
        let kartu = Kartu::baru("body")
            .footer("footer")
            .header(KartuHeader::baru().judul("").subjudul("Bot"))
            .tombol(Tombol::balas_cepat("x", ".x"))
            .params(serde_json::json!({"bottom_sheet": {}}))
            .mention("628@s.whatsapp.net");
        assert_eq!(kartu.body, "body");
        assert_eq!(kartu.footer.as_deref(), Some("footer"));
        assert_eq!(kartu.header.unwrap().subtitle.as_deref(), Some("Bot"));
        assert_eq!(kartu.buttons.len(), 1);
        assert!(kartu.params.is_some());
        assert_eq!(kartu.mentions, vec!["628@s.whatsapp.net"]);
    }

    #[test]
    fn kartu_menyimpan_daftar_carousel() {
        let kartu = Kartu::baru("geser").kartu(Kartu::baru("satu"));
        assert!(kartu.is_carousel());
        assert_eq!(kartu.cards.len(), 1);
    }
}
