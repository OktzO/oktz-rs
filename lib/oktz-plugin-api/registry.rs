use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use serde::Serialize;
use serde_json::Value;

use crate::meta::PluginMeta;
use crate::sticker::StickerOpsi;

pub type HandlerFn = Arc<dyn Fn(Ctx) -> Reply + Send + Sync>;

thread_local! {
    static CURRENT_LANG: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

pub struct LangGuard(Option<String>);

impl Drop for LangGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.0.take() {
            CURRENT_LANG.with(|lang| {
                *lang.borrow_mut() = prev;
            });
        }
    }
}

pub fn enter_lang(lang: &str) -> LangGuard {
    let prev = CURRENT_LANG.with(|current| current.replace(lang.to_string()));
    LangGuard(Some(prev))
}

pub fn current_lang() -> String {
    let lang = CURRENT_LANG.with(|current| current.borrow().clone());
    if lang.is_empty() {
        oktz_core::i18n::default_lang()
    } else {
        lang
    }
}

pub fn i18n_tr(key: &str) -> String {
    oktz_core::i18n::text(&current_lang(), key).to_string()
}

pub fn i18n_tr_fill(key: &str, vars: &[(&str, &str)]) -> String {
    oktz_core::i18n::fill(&oktz_core::i18n::text(&current_lang(), key), vars)
}

/// Dari mana byte media [`Reply::Image`] / [`Reply::Sticker`] diambil.
///
/// Tiga bentuk, dipilih dari plugin JS yang benar-benar ada di repo — bukan
/// tebakan. Bentuk JS tidak bisa dipakai apa adanya karena whatsapp-rust hanya
/// menerima byte: `Client::upload` butuh `Vec<u8>`
/// (`whatsapp-rust-0.7.0/src/upload.rs:409`), tidak ada "kirim dari URL".
///
/// - `Bytes` — hasil canvas/API yang sudah di-buffer di memori
///   (`plugins/canvas/facepalm.js` `image: buffer`,
///   `plugins/search/bingimage.js` `image: Buffer.from(res.data)`).
/// - `Url` — `image: { url: ... }` dengan URL http(s): avatar, thumbnail, hasil
///   API (`plugins/stalker/githubstalk.js`, `plugins/group/welcome.js`,
///   `plugins/random/anime.js`).
/// - `Path` — file lokal. Di JS path diteruskan sebagai `{ url: outPath }` dan
///   Baileys yang membacanya dari disk (`plugins/canvas/buatquotes.js`,
///   `plugins/canvas/kalender.js`, `plugins/panel/linode.js`
///   `image: 'linode/ubuntu20.04'`). Dipisah dari `Url` karena jalurnya
///   benar-benar berbeda — baca disk vs HTTP GET; menyatukannya berarti menebak
///   yang mana yang dimaksud plugin, dan tebakan yang salah = file lokal
///   terkirim lewat jaringan atau sebaliknya.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaSource {
    /// Byte sudah di memori.
    Bytes {
        data: Arc<[u8]>,
        mimetype: Option<String>,
    },
    /// URL http(s), di-fetch saat kirim.
    Url {
        url: String,
        mimetype: Option<String>,
    },
    /// Path file lokal, dibaca saat kirim.
    Path {
        path: String,
        mimetype: Option<String>,
    },
}

impl MediaSource {
    pub fn bytes(data: impl Into<Vec<u8>>) -> Self {
        Self::Bytes {
            data: Arc::from(data.into()),
            mimetype: None,
        }
    }

    pub fn url(url: impl Into<String>) -> Self {
        Self::Url {
            url: url.into(),
            mimetype: None,
        }
    }

    pub fn path(path: impl Into<String>) -> Self {
        Self::Path {
            path: path.into(),
            mimetype: None,
        }
    }

    pub fn with_mimetype(mut self, mimetype: impl Into<String>) -> Self {
        let m = Some(mimetype.into());
        match &mut self {
            Self::Bytes { mimetype, .. }
            | Self::Url { mimetype, .. }
            | Self::Path { mimetype, .. } => *mimetype = m,
        }
        self
    }

    pub fn mimetype(&self) -> Option<&str> {
        match self {
            Self::Bytes { mimetype, .. }
            | Self::Url { mimetype, .. }
            | Self::Path { mimetype, .. } => mimetype.as_deref(),
        }
    }

    /// Ringkasan bentuk sumber untuk pesan error/log. Sengaja TIDAK memuat
    /// URL atau path: URL media sering membawa token bertanda tangan dan path
    /// bisa absolut — keduanya tidak belong di log.
    pub fn label(&self) -> String {
        match self {
            Self::Bytes { data, .. } => format!("bytes({})", data.len()),
            Self::Url { .. } => "url".to_string(),
            Self::Path { .. } => "path".to_string(),
        }
    }
}

/// Satu perubahan state yang diminta plugin.
///
/// Setara salah satu dari pemanggilan tulis di `src/lib/database.js`:
/// `setUser` (`:536`), `setGroup` (`:717`), `setting(key, value)` (`:753`).
///
/// Bentuknya disengaja mengikuti granularity yang benar-benar dipakai plugin,
/// bukan "patch JSON bebas": hanya tiga operasi store yang ada di
/// `database.js`, dan ketiganya punya semantik default sendiri
/// (lihat [`Mutation`] di `oktz-wa`). Tidak ada `set_users`/arbitrary key
/// karena tidak ada padanannya di JS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mutation {
    /// `db.setUser(jid, data)` (`database.js:536-603`).
    ///
    /// `data` adalah objek partial — field yang tidak ada di `data` memakai
    /// nilai lama, persis operator `??` di JS.
    SetUser { jid: String, data: Value },
    /// `db.setGroup(jid, data)` (`database.js:717-746`).
    SetGroup { jid: String, data: Value },
    /// `db.setting(key, value)` (`database.js:753-758`).
    SetSetting { key: String, value: Value },
    /// Hapus satu key `users` apa adanya, tanpa normalisasi JID.
    DeleteUser { key: String },
    /// Hapus satu key `groups` apa adanya, tanpa normalisasi JID.
    DeleteGroup { key: String },
}

/// Balasan plugin.
///
/// JS tidak `return` apa pun — plugin memanggil `m.reply(...)` / `sock.sendMessage(...)`
/// sebagai efek samping, lalu `return` `void`. Di sini dibalik jadi nilai balik supaya
/// router yang decide mengirim apa (dan plugin tetap pure + mudah dites).
///
/// Varietas dipilih dari plugin nyata, bukan tebakan: 178 plugin memanggil
/// `sock.sendMessage`, dan sebagian besar mengirim `text` + `mentions`.
/// Media ada karena ~22 plugin mengirim image/sticker/document — variant
/// `Image` dipakai class C (media), `Interactive` untuk card WA.
// `Eq` bisa: kartu native-flow memakai `kartu::Params`, wrapper JSON yang
// `Eq` (lihat `kartu.rs`).
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Reply {
    /// Tidak membalas (JS: handler yang hanya efek samping atau `return`).
    #[default]
    None,
    /// Balasan teks biasa. `mentions` diisijid yang harus di-mention (WA
    /// `contextInfo.mentionedJid`), bukan string — supaya router yang transmit.
    Text { text: String, mentions: Vec<String> },
    /// Balasan teks + reply ke pesan yang memicu (JS `m.reply`).
    TextQuoted { text: String, mentions: Vec<String> },
    /// `quoted: false` (`serialize.js:1000`) — balasan TIDAK mengutip pesan
    /// pemicu. Mention tetap mengikuti aturan default.
    NoQuote { text: String, mentions: Vec<String> },
    /// `mentions: []` (`serialize.js:994`) — mengutip tapi TIDAK menyebut
    /// pengirim. Plugin yang menulis `mentions: []` di JS/No, tapi JS tetap
    /// mengutip; jadi ini bukan "tanpa quote".
    TextNoMention { text: String },
    /// Kartu kontak (WA `contactMessage` / `contactsArrayMessage`) — padanan
    /// `sock.sendMessage(chat, { contacts: { displayName, contacts } })`
    /// (`plugins/main/owner.js:63-68`).
    ///
    /// `contacts` memuat vCard APA ADANYA: merakitnya tugas plugin karena
    /// bentuknya persis milik JS (`FN:`/`TEL;type=CELL;type=VOICE;waid=`)
    /// dan menurunkan nomor sendiri berarti menaruh aturan telepon di API.
    /// Satu vCard → `contactMessage`; lebih dari satu → `contactsArrayMessage`
    /// (`socket.js` mengirim keduanya, WA yang memilih tampilannya).
    Contacts {
        display_name: String,
        contacts: Vec<String>,
    },
    /// Balasan teks yang mengutip pesan yang BARU dikirim bot di balasan
    /// sebelumnya — padanan `{ quoted: zanne }` di mana `zanne` adalah hasil
    /// `sendMessage` (`plugins/main/owner.js:48-50`).
    ///
    /// Bukan [`Self::TextQuoted`]: yang dikutip kiriman BOT sendiri, bukan
    /// pesan pemicu. Tanpa ID kiriman itu balasan ini GAGAL eksplisit —
    /// jatuh ke kutipan pemicu berarti mengutip pesan yang salah dan user
    /// melihat thread yang bukan miliknya.
    TextQuotedPrevious { text: String },
    /// Image dengan caption, dari sumber media nyata.
    ///
    /// `media: None` = plugin tidak punya sumber yang bisa dikirim. Itu
    ///Reported sebagai `PipelineError::MediaSourceMissing`, TIDAK diam-diam
    /// dibuang. `Some` = pipeline baca byte-nya, upload ke CDN
    /// (`Client::upload`), lalu kirim `imageMessage`.
    Image {
        media: Option<MediaSource>,
        caption: String,
        mentions: Vec<String>,
    },
    /// Sticker (WA `stickerMessage`), dari sumber media nyata.
    ///
    /// Sama seperti `Image`: `None` = error eksplisit, bukan drop senyap.
    /// `opsi` membawa metadata wire/EXIF; bukan byte WebP-nya.
    Sticker {
        media: Option<MediaSource>,
        opsi: StickerOpsi,
    },
    /// Sticker pack (`stickerPackMessage`).
    ///
    /// Stiker pertama yang berhasil disiapkan jadi cover. Album tidak dipakai
    /// di Task 6; transport pack datang pada Task 7.
    StickerPack {
        stickers: Vec<Option<MediaSource>>,
        name: String,
        publisher: String,
        description: String,
        emojis: Vec<String>,
    },
    /// Video (WA `videoMessage`) — `sock.sendMedia(..., { type: 'video' })`
    /// (`src/lib/socket.js:786-793`).
    ///
    /// `gif_playback` = `options.gifPlayback` yang ikut tersebar ke payload
    /// (`socket.js:793` — `...options`): WA memutar video berulang tanpa suara.
    /// Dipakai `asupan/*` dan `cek/cekfemboy` (9 pemanggil di plugins/).
    Video {
        media: Option<MediaSource>,
        caption: String,
        mentions: Vec<String>,
        gif_playback: bool,
    },
    /// Audio (WA `audioMessage`) — `{ type: 'audio' }` (`socket.js:795-805`).
    ///
    /// `ptt` = voice note (`options.ptt || false` di JS). Mimetype bawaannya
    /// `audio/mpeg` kalau `MediaSource` tidak membawa mimetype sendiri —
    /// `socket.js:798` mengganti `application/octet-stream` jadi itu.
    Audio {
        media: Option<MediaSource>,
        ptt: bool,
    },
    /// Dokumen (WA `documentMessage`) — bentuk DEFAULT `sock.sendMedia` tanpa
    /// `type` (`socket.js:805-812`): `fileName` bawaannya `"file"` dan
    /// mimetype bawaannya `application/octet-stream`.
    Document {
        media: Option<MediaSource>,
        file_name: String,
        caption: String,
        mentions: Vec<String>,
    },
    /// Kartu pratinjau tautan (WA `extendedTextMessage` + thumbnail) —
    /// padanan `sock.sendPreview(jid, {...}, { quoted: m })`
    /// (`socket.js:1206-1274`).
    ///
    /// `url` = `matchedText`, `preview_type` = `previewType` JS (0 default,
    /// `.play` memakai 1 = `VIDEO`). `thumbnail: Some` = byte/URL gambar yang
    /// di-upload sebagai `thumbnail-link`; `None` = kartu teks tanpa gambar
    /// (`title`/`description` kosong tidak dikirim, `socket.js:1212-1213`).
    /// Kutipan pemicu ikut kontrak `contextInfo` pipeline, seperti
    /// `{ quoted: m }` JS (`socket.js:1251-1260`).
    Preview {
        text: String,
        url: String,
        title: String,
        description: String,
        preview_type: i32,
        thumbnail: Option<MediaSource>,
    },
    /// Kartu native-flow (WA `interactiveMessage`).
    ///
    /// Isinya [`crate::kartu::Kartu`]: body, footer, header (judul + media),
    /// tombol native-flow, `messageParamsJson`, dan mention. Pipeline yang
    /// memetakan ke proto dan mengirim; plugin cukup menyusun modelnya.
    Interactive { kartu: Box<crate::kartu::Kartu> },
    /// Tabel AI (WA `richResponseMessage`) — padanan `sock.sendTable` JS
    /// (`src/lib/socket.js:1298`).
    Tabel { tabel: crate::tabel::Tabel },
    /// Tabel V2 (`generateTableContentV2`, `rich-messages.js:978`) —
    /// `unifiedResponse` + outer `messageContextInfo`. JANGAN diratakan jadi
    /// `Tabel`: wire-nya beda (context score 2, bot JID
    /// `259786046210223@bot`), dan meratakan berarti tabel V1 ikut berubah.
    TabelV2(Box<crate::rich::RichV2>),
    /// Daftar V1 (`generateListContent`, `rich-messages.js:638`) — tanpa
    /// baris heading, context score 1, bot JID `867051314767696@bot`.
    TabelList(Box<crate::rich::RichList>),
    /// AIRich (`builder.js` `AIRich` — `deviceListMetadata` kosong,
    /// `botMetadata` disclaimer tanpa proof, bot JID `0@bot`).
    TabelAi(Box<crate::rich::RichAi>),
    /// `prepareRichResponseMessage` (`rich-messages.js:1502`) — proof acak +
    /// `botResponseId`, bot JID `867051314767696@bot`.
    PreparedRich(Box<crate::rich::PreparedRich>),
    /// Reaksi emoji pada pesan yang memicu (JS `m.react`).
    ///
    /// 502 plugin JS memakainya, jadi absen di enum berarti setiap plugin itu
    /// kehilangan konfirmasi. Reaksi tidak selalu mengirim teks balasan,
    /// jadi ini berdiri sendiri, bukan tempelan pada `Text`.
    Reaction { emoji: String, reply: Box<Reply> },
    /// Beberapa pesan berurutan dari satu pemanggilan handler.
    ///
    /// Plugin JS yang memanggil `m.reply`/`sock.sendMedia` beberapa kali tidak
    /// punya padanan sebelum ini — satu `Reply` hanya jadi satu pesan. Vektor
    /// kosong berarti "tidak balas", sama seperti `None`.
    ///
    /// Pipeline mengirim berurutan dan berhenti di error pertama, jadi pesan
    /// setelahnya tidak terkirim — meniru `await` berurutan di JS.
    Sequence(Vec<Reply>),
    /// Balasan PLUS mutasi store yang harus ditulis pipeline.
    ///
    /// Dipisah dari variant lain supaya 87 plugin lama yang `-> Reply` tidak
    /// perlu berubah sama sekali, dan supaya "balas tapi tidak menyimpan"
    /// tetap mungkin: `Mutate { reply: None }` = simpan tanpa kirim pesan
    /// (mis. `m.react('✅')` di JS yang tidak punya teks balasan).
    ///
    /// Kotak di dalam kotak: `Reply` adalah enum tanpa pointer, jadi
    /// recursive tanpa alokasi tambahan butuh `Box`. `new`/`with_mutation`
    /// meratakan nesting, jadi plugin tidak pernah melihat bentuk dalam.
    Mutate {
        reply: Box<Reply>,
        mutations: Vec<Mutation>,
    },
}

impl Reply {
    /// Konstruktor yang paling sering dipakai — teks polos tanpa mention.
    ///
    /// Mention dan kutipan TIDAK ditentukan di sini: `serialize.js` menambah
    /// keduanya di sisi pengiriman (`mentionedJid: options?.mentions ||
    /// [m.sender] || []` dan `quotedMsg = options.quoted !== false ? msg :
    /// undefined`), jadi `render_reply` yang memutuskan.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text {
            text: text.into(),
            mentions: Vec::new(),
        }
    }

    /// Beberapa pesan berurutan. Vektor kosong diratakan jadi
    /// [`Self::None`] supaya `is_none` benar tanpa penanganan khusus.
    pub fn sequence(list: Vec<Reply>) -> Self {
        if list.iter().all(Reply::is_none) {
            return Self::None;
        }
        Self::Sequence(list)
    }

    /// Bentuk `m.reply` berulang: vektor teks polos, mention mengikuti default.
    pub fn sequence_text(list: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::sequence(list.into_iter().map(|t| Reply::text(t.into())).collect())
    }

    pub fn text_mention(text: impl Into<String>, mention: impl Into<String>) -> Self {
        Self::Text {
            text: text.into(),
            mentions: vec![mention.into()],
        }
    }

    /// `quoted: false` — plugin ini memang tidak mau mengutip pemicunya.
    pub fn text_quoted(text: impl Into<String>) -> Self {
        Self::NoQuote {
            text: text.into(),
            mentions: Vec::new(),
        }
    }

    /// `mentions: []` — mengutip pemicu tapi tidak menyebut siapa pun.
    pub fn text_no_mention(text: impl Into<String>) -> Self {
        Self::TextNoMention { text: text.into() }
    }

    /// `previewType: 1` (WA `VIDEO`) — bentuk yang dipakai `.play`
    /// (`play.js:57-70`); `thumbnail` bisa `Some(MediaSource::url(...))`
    /// seperti `image: video.thumbnail` JS.
    pub fn preview(
        text: impl Into<String>,
        url: impl Into<String>,
        title: impl Into<String>,
        description: impl Into<String>,
        thumbnail: Option<MediaSource>,
    ) -> Self {
        Self::Preview {
            text: text.into(),
            url: url.into(),
            title: title.into(),
            description: description.into(),
            preview_type: 1,
            thumbnail,
        }
    }

    /// Reaksi yang berdiri sendiri, tanpa balasan lain — `m.react('✅')`
    /// sebagai pernyataan terakhir handler
    /// (`plugins/main/ping2.js:141`).
    ///
    /// Dipisah dari [`Self::with_reaction`] karena yang ini mengirim reaksi
    /// SESUDAH balasan lain, bukan mendahuluinya; keduanya jalan di satu
    /// handler yang menunggu (`await`) di antara keduanya.
    pub fn reaction(emoji: impl Into<String>) -> Self {
        Self::Reaction {
            emoji: emoji.into(),
            reply: Box::new(Self::None),
        }
    }

    /// Kartu native-flow tanpa tombol. Tambah tombol lewat
    /// [`Reply::with_button`] dan footer lewat [`Reply::with_footer`].
    pub fn interactive(body: impl Into<String>) -> Self {
        Self::Interactive {
            kartu: Box::new(crate::kartu::Kartu::baru(body)),
        }
    }

    /// `footer` pada kartu interaktif (JS `sendMessage({ footer })`).
    pub fn with_footer(mut self, footer: impl Into<String>) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.footer = Some(footer.into());
        }
        self
    }

    /// Tambah satu tombol native-flow ke [`Self::Interactive`].
    /// `Reply` non-interaktif dikembalikan apa adanya supaya pemanggil tidak
    /// perlu memeriksa varian.
    pub fn with_button(mut self, button: crate::kartu::Tombol) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.buttons.push(button);
        }
        self
    }

    /// Tambah satu kartu carousel; begitu ada kartu, `Interactive` dikirim
    /// sebagai `carouselMessage` horizontal.
    pub fn with_card(mut self, card: crate::kartu::Kartu) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.cards.push(card);
        }
        self
    }

    /// Header kartu (judul, subjudul, media) — JS `interactiveMessage.header`.
    pub fn with_header<H>(mut self, header: H) -> Self
    where
        H: Into<crate::kartu::KartuHeader>,
    {
        if let Self::Interactive { kartu } = &mut self {
            kartu.header = Some(header.into());
        }
        self
    }

    /// Kompatibilitas lama: header kartu model `CardHeader`.
    pub fn with_header_card(mut self, header: CardHeader) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            let media = match &header.media {
                Some(CardMedia::Image { source }) => Some(source.clone()),
                Some(CardMedia::Video { source }) => Some(source.clone()),
                _ => None,
            };
            kartu.header = Some(crate::kartu::KartuHeader {
                title: header.title.clone(),
                subtitle: header.subtitle.clone(),
                video: matches!(header.media, Some(CardMedia::Video { .. })),
                gif_playback: header.gif_playback,
                media,
            });
            kartu.header_card = Some(header);
        }
        self
    }

    /// Kompatibilitas lama: banyak tombol sekaligus (`interactiveButtons`).
    pub fn with_buttons(mut self, buttons: Vec<InteractiveButton>) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            for b in buttons {
                if let Some(t) = crate::kartu::Tombol::dari_nama(&b.name, b.params) {
                    kartu.buttons.push(t);
                }
            }
        }
        self
    }

    /// Kompatibilitas lama: satu tombol `InteractiveButton`.
    pub fn with_button_card(mut self, button: InteractiveButton) -> Self {
        if let Self::Interactive { kartu } = &mut self
            && let Some(t) = crate::kartu::Tombol::dari_nama(&button.name, button.params)
        {
            kartu.buttons.push(t);
        }
        self
    }

    /// Kompatibilitas lama: `contextInfo` kartu.
    pub fn with_context(mut self, context: CardContext) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.mentions = context.mentioned.clone();
            if context.is_forwarded {
                kartu.forwarded = true;
            }
            if context.forwarding_score > 0 {
                kartu.forwarding_score = Some(context.forwarding_score as u32);
            }
            kartu.participant = context.participant.clone();
            if context.quote_trigger {
                kartu.quote = true;
            }
            kartu.quote_order = context.quote_order;
            if let Some(q) = &context.quote
                && let CardQuote::Text(t) = q.as_ref()
            {
                kartu.quote_teks = Some(t.clone());
            }
            kartu.context_card = Some(Box::new(context));
        }
        self
    }

    /// Kirim kartu memakai `listMessage` + node `<biz><list/></biz>` —
    /// sistem list terbaru yang dirender WhatsApp iOS/Business. Tombol
    /// `single_select`/`quick_reply` jadi baris dalam satu daftar.
    pub fn dengan_list(mut self) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.list_message = true;
        }
        self
    }

    /// Pisahkan tombol `quick_reply` ke kartu native-flow tersendiri.
    ///
    /// `listMessage` tak punya slot gambar header, footer teks, maupun
    /// `messageParamsJson` (LTO). Kartu cepat mewarisi semuanya supaya
    /// gambar + LTO + tombol tampil seperti kartu lama; daftar tetap di
    /// `listMessage` agar bisa diklik di WA Business. Dikirim cepat dulu
    /// supaya gambar ada di atas.
    pub fn pisahkan_cepat(self) -> Self {
        match self {
            Self::Interactive { mut kartu } if kartu.list_message => {
                let cepat: Vec<_> = kartu
                    .buttons
                    .iter()
                    .filter(|b| b.aksi == crate::kartu::AksiTombol::BalasanCepat)
                    .cloned()
                    .collect();
                // Tidak ada tombol cepat dan tak ada gambar: tak perlu dipecah.
                if cepat.is_empty() && kartu.header.is_none() {
                    return Self::Interactive { kartu };
                }
                kartu
                    .buttons
                    .retain(|b| b.aksi != crate::kartu::AksiTombol::BalasanCepat);

                let mut cepat_kartu = (*kartu).clone();
                cepat_kartu.list_message = false;
                cepat_kartu.buttons = cepat;

                // Teks/footer ikut kartu gambar supaya tampil seperti desain
                // lama (gambar + teks + tombol). `listMessage` tinggal daftar.
                kartu.body.clear();
                kartu.footer = None;
                kartu.header = None;
                kartu.header_card = None;
                kartu.params = None;

                Self::Sequence(vec![
                    Self::Interactive {
                        kartu: Box::new(cepat_kartu),
                    },
                    Self::Interactive { kartu },
                ])
            }
            other => other,
        }
    }

    /// `nativeFlowMessage.messageParamsJson` — `bottom_sheet`,
    /// `limited_time_offer`, `tap_target_configuration` (JS `menu.js:755`).
    pub fn with_params(mut self, params: Value) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.params = Some(crate::kartu::Params::baru(params));
        }
        self
    }

    /// Alias lama.
    pub fn with_message_params(self, params: Value) -> Self {
        self.with_params(params)
    }

    /// `contextInfo.mentionedJid` — untuk kartu MAUPUN teks.
    ///
    /// Varian teks wajib ikut: sebelumnya fungsi ini hanya menyentuh
    /// `Interactive`, sehingga `Reply::text(..).with_mentions(..)` diam-diam
    /// mengirim tanpa `mentionedJid` dan mention tampil sebagai angka mentah.
    pub fn with_mentions(mut self, mentions: Vec<String>) -> Self {
        match &mut self {
            Self::Interactive { kartu } => kartu.mentions = mentions,
            Self::Text { mentions: m, .. }
            | Self::TextQuoted { mentions: m, .. }
            | Self::NoQuote { mentions: m, .. } => *m = mentions,
            _ => {}
        }
        self
    }

    /// Kartu mengutip pesan pemicu (JS `quoted: m`).
    pub fn with_quote(mut self) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.quote = true;
        }
        self
    }

    /// Kartu ditandai pesan ter-forward (JS `isForwarded: true`).
    pub fn with_forwarded(mut self) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.forwarded = true;
        }
        self
    }

    /// `contextInfo.forwardingScore` (JS `menucat.js:283`).
    pub fn with_forwarding_score(mut self, skor: u32) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.forwarding_score = Some(skor);
        }
        self
    }

    /// `contextInfo.participant` (JS: `"0@s.whatsapp.net"`).
    pub fn with_participant(mut self, participant: impl Into<String>) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.participant = Some(participant.into());
        }
        self
    }

    /// Kartu mengutip teks tetap (JS `quotedMessage: { conversation }`).
    pub fn with_quote_teks(mut self, teks: impl Into<String>) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.quote_teks = Some(teks.into());
        }
        self
    }

    /// Teks cadangan kalau kartu gagal terkirim (JS `catch` → `m.reply`).
    pub fn with_fallback_teks(mut self, teks: impl Into<String>) -> Self {
        if let Self::Interactive { kartu } = &mut self {
            kartu.fallback_teks = Some(teks.into());
        }
        self
    }

    /// Tabel AI baru (JS `sock.sendTable`).
    pub fn tabel(judul: impl Into<String>) -> Self {
        Self::Tabel {
            tabel: crate::tabel::Tabel::baru(judul),
        }
    }

    /// Tabel V2 baru (`generateTableContentV2`, `rich-messages.js:978`).
    ///
    /// Wire-nya BEDA dari [`Self::tabel`] (score 2 + bot JID lain +
    /// `unifiedResponse`), jadi constructor terpisah — bukan varian builder
    /// di atas model yang sama.
    pub fn tabel_v2(judul: impl Into<String>) -> Self {
        Self::TabelV2(Box::new(crate::rich::RichV2::baru(judul)))
    }

    /// Daftar V1 baru (`generateListContent`, `rich-messages.js:638`) —
    /// tanpa baris heading.
    pub fn tabel_list(judul: impl Into<String>) -> Self {
        Self::TabelList(Box::new(crate::rich::RichList::baru(judul)))
    }

    /// AIRich baru (`builder.js` `AIRich`) — section + submessages mentah.
    pub fn tabel_ai() -> Self {
        Self::TabelAi(Box::default())
    }

    /// Prepared rich baru (`prepareRichResponseMessage`,
    /// `rich-messages.js:1502`) — section + submessages mentah, plus proof.
    pub fn prepared_rich() -> Self {
        Self::PreparedRich(Box::default())
    }

    /// Baris heading tabel.
    ///
    /// Berlaku untuk `Tabel` (V1) dan `TabelV2` — keduanya punya baris
    /// heading, dan hanya wire-nya yang berbeda.
    pub fn with_table_header(
        mut self,
        header: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let header: Vec<String> = header.into_iter().map(Into::into).collect();
        match &mut self {
            Self::Tabel { tabel } => tabel.header = header,
            Self::TabelV2(v2) => v2.header = header,
            _ => {}
        }
        self
    }

    /// Tambah baris isi tabel.
    ///
    /// Untuk list V1, "baris" = satu item daftar (JS `generateListContent`
    /// memetakan tiap item jadi satu baris tabel).
    pub fn with_table_row(mut self, baris: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let row: Vec<String> = baris.into_iter().map(Into::into).collect();
        match &mut self {
            Self::Tabel { tabel } => tabel.baris.push(row),
            Self::TabelV2(v2) => v2.baris.push(row),
            Self::TabelList(list) => list.items.push(row),
            _ => {}
        }
        self
    }

    /// Teks sebelum tabel (JS `options.headerText`).
    ///
    /// V2 memetakannya ke section heading; V1 ke submessage teks.
    pub fn with_table_header_text(mut self, teks: impl Into<String>) -> Self {
        let teks = teks.into();
        match &mut self {
            Self::Tabel { tabel } => tabel.header_teks = Some(teks),
            Self::TabelV2(v2) => v2.heading = Some(teks),
            _ => {}
        }
        self
    }

    /// Teks setelah tabel (JS `options.footer`).
    pub fn with_table_footer(mut self, teks: impl Into<String>) -> Self {
        let teks = teks.into();
        match &mut self {
            Self::Tabel { tabel } => tabel.footer = Some(teks),
            Self::TabelV2(v2) => v2.footer = Some(teks),
            Self::TabelList(list) => list.footer = Some(teks),
            _ => {}
        }
        self
    }

    /// Image siap kirim. Caption kosong berarti tanpa caption — WA menerima
    /// `imageMessage` tanpa `caption`, tapi `Some("")` tidak.
    pub fn image(source: MediaSource, caption: impl Into<String>) -> Self {
        Self::Image {
            media: Some(source),
            caption: caption.into(),
            mentions: Vec::new(),
        }
    }

    pub fn sticker(source: MediaSource) -> Self {
        Self::Sticker {
            media: Some(source),
            opsi: StickerOpsi::default(),
        }
    }

    pub fn sticker_opsi(source: MediaSource, opsi: StickerOpsi) -> Self {
        Self::Sticker {
            media: Some(source),
            opsi,
        }
    }

    pub fn sticker_pack(
        stickers: Vec<MediaSource>,
        name: impl Into<String>,
        publisher: impl Into<String>,
        description: impl Into<String>,
        emojis: Vec<String>,
    ) -> Self {
        Self::StickerPack {
            stickers: stickers.into_iter().map(Some).collect(),
            name: name.into(),
            publisher: publisher.into(),
            description: description.into(),
            emojis,
        }
    }

    /// Video biasa — `sock.sendMedia(..., { type: 'video' })`.
    pub fn video(source: MediaSource, caption: impl Into<String>) -> Self {
        Self::Video {
            media: Some(source),
            caption: caption.into(),
            mentions: Vec::new(),
            gif_playback: false,
        }
    }

    /// Video mode GIF — `{ type: 'video', gifPlayback: true }`.
    pub fn video_gif(source: MediaSource, caption: impl Into<String>) -> Self {
        Self::Video {
            media: Some(source),
            caption: caption.into(),
            mentions: Vec::new(),
            gif_playback: true,
        }
    }

    /// Audio biasa — `{ type: 'audio' }`, bukan voice note.
    pub fn audio(source: MediaSource) -> Self {
        Self::Audio {
            media: Some(source),
            ptt: false,
        }
    }

    /// Voice note — `{ type: 'audio', ptt: true }`.
    pub fn voice_note(source: MediaSource) -> Self {
        Self::Audio {
            media: Some(source),
            ptt: true,
        }
    }

    /// Dokumen dengan nama berkas yang dilihat penerima.
    pub fn document(source: MediaSource, file_name: impl Into<String>) -> Self {
        Self::Document {
            media: Some(source),
            file_name: file_name.into(),
            caption: String::new(),
            mentions: Vec::new(),
        }
    }

    /// Set caption pada balasan media.
    ///
    /// `Image`/`Video` menerima caption sejak konstruktor, tapi `Document`
    /// tidak — JS sering mengirim `document` + `caption` sekaligus
    /// (`socket.js:756-820`), jadi tanpa ini plugin harus membentuk varian
    /// enum secara manual.
    ///
    /// Caption kosong TIDAK dipasang (WA menolak `Some("")`), sama seperti
    /// konstruktor [`Reply::image`].
    pub fn with_caption(mut self, caption: impl Into<String>) -> Self {
        let caption = caption.into();
        if caption.is_empty() {
            return self;
        }
        match &mut self {
            Self::Image { caption: c, .. }
            | Self::Video { caption: c, .. }
            | Self::Document { caption: c, .. } => *c = caption,
            _ => return self,
        }
        self
    }

    /// Bungkus balasan dengan mutasi store, diratakan.
    ///
    /// `Mutate` di dalam `Mutate` digabung ke vektor yang sama, jadi
    /// `with_mutation` boleh dipanggil berkali-kali tanpa membentuk
    /// sarang `Box` yang tidak perlu.
    pub fn mutating(self, mutations: Vec<Mutation>) -> Self {
        if mutations.is_empty() {
            return self;
        }
        match self {
            Self::Mutate {
                reply,
                mutations: mut existing,
            } => {
                existing.extend(mutations);
                Self::Mutate {
                    reply,
                    mutations: existing,
                }
            }
            other => Self::Mutate {
                reply: Box::new(other),
                mutations,
            },
        }
    }

    /// Menambah satu mutasi. Kalau reply ini sudah `Mutate`, digabung —
    /// tidak pernah membentuk `Mutate { reply: Mutate { .. } }`.
    pub fn with_mutation(self, mutation: Mutation) -> Self {
        self.mutating(vec![mutation])
    }

    /// Tambahkan reaksi pada pesan pemicu (JS `m.react(emoji)`).
    ///
    /// Reaksi dibungkus `Mutate` yang sudah ada, jadi tidak menambah field
    /// baru dan tidak mengubah bentuk plugin mana pun.
    pub fn with_reaction(self, emoji: impl Into<String>) -> Self {
        let (reply, mutations) = self.into_parts();
        Self::Mutate {
            reply: Box::new(Self::Reaction {
                emoji: emoji.into(),
                reply: Box::new(reply),
            }),
            mutations,
        }
    }
    /// Pisahkan jadi (balasan, mutasi). Reply biasa selalu mutate kosong.
    pub fn into_parts(self) -> (Self, Vec<Mutation>) {
        match self {
            Self::Mutate { reply, mutations } => (*reply, mutations),
            other => (other, Vec::new()),
        }
    }

    /// Balasan tanpa mutasi — untuk pipeline yang sudah menulis mutasi dan
    /// sekarang hanya perlu merender teksnya.
    pub fn without_mutations(&self) -> &Self {
        let mut cur = self;
        while let Self::Mutate { reply, .. } = cur {
            cur = reply;
        }
        cur
    }

    /// Balasan di balik `Reaction`, kalau ada (tanpa efek samping).
    ///
    /// `with_reaction` membungkus balasan di dalam `Mutate`+`Reaction`, jadi
    /// test yang ingin memeriksa jenis balasannya perlu melepas keduanya.
    pub fn tanpa_reaksi(&self) -> &Self {
        match self {
            Self::Reaction { reply, .. } => reply,
            _ => self,
        }
    }

    /// Mutasi yang dibawa reply ini (Kosong kalau bukan `Mutate`).
    pub fn mutations(&self) -> &[Mutation] {
        match self {
            Self::Mutate { mutations, .. } => mutations,
            _ => &[],
        }
    }

    /// `true` kalau plugin tidak mau membalas.
    ///
    /// `Mutate { reply: None }` = simpan tanpa balas, jadi ikut `true`.
    /// `Sequence` kosong juga `true` — tidak ada yang perlu dikirim.
    pub fn is_none(&self) -> bool {
        match self.without_mutations() {
            Self::None => true,
            Self::Sequence(list) => list.iter().all(Self::is_none),
            Self::Text { .. }
            | Self::TextQuoted { .. }
            | Self::NoQuote { .. }
            | Self::TextNoMention { .. }
            | Self::Contacts { .. }
            | Self::TextQuotedPrevious { .. }
            | Self::Image { .. }
            | Self::Sticker { .. }
            | Self::StickerPack { .. }
            | Self::Video { .. }
            | Self::Audio { .. }
            | Self::Document { .. }
            | Self::Interactive { .. }
            | Self::Tabel { .. }
            | Self::TabelV2 { .. }
            | Self::TabelList { .. }
            | Self::TabelAi { .. }
            | Self::PreparedRich { .. }
            | Self::Preview { .. }
            | Self::Reaction { .. }
            | Self::Mutate { .. } => false,
        }
    }

    /// [`Self::Mutate`] dan [`Self::Reaction`] diratakan: keduanya cuma
    /// pembungkus. `without_mutations` berhenti di `Reaction` karena pipeline
    /// perlu melihat reaksi itu sendiri; untuk mencari isi balasan, turunkan
    /// keduanya. Tanpa ini `Image.with_reaction(..)` terbaca sebagai "tidak
    /// ada media" padahal pipeline tetap meng-upload-nya.
    fn payload(&self) -> &Self {
        let mut cur = self;
        loop {
            cur = match cur {
                Self::Mutate { reply, .. } | Self::Reaction { reply, .. } => reply,
                other => return other,
            };
        }
    }

    /// `true` kalau reply ini butuh upload media sebelum bisa dikirim.
    pub fn has_media(&self) -> bool {
        // `Sequence` jadi `true` kalau satu elemen pun punya media.
        if let Self::Sequence(list) = self.payload() {
            return list.iter().any(Self::has_media);
        }
        if let Self::StickerPack { stickers, .. } = self.payload() {
            return stickers.iter().any(Option::is_some);
        }
        matches!(
            self.payload(),
            Self::Image { .. }
                | Self::Sticker { .. }
                | Self::Video { .. }
                | Self::Audio { .. }
                | Self::Document { .. }
        ) || self.payload().has_media_preview()
    }

    /// Thumbnail kartu [`Reply::Preview`] menunggu upload `thumbnail-link`.
    fn has_media_preview(&self) -> bool {
        match self {
            Self::Preview { thumbnail, .. } => thumbnail.is_some(),
            _ => false,
        }
    }

    /// Sumber media yang di-carry, kalau ada. `None` = tidak ada sumber yang
    /// bisa dikirim — pemanggil WAJIB memperlakukan itu sebagai error.
    ///
    /// `Sequence` sengaja mengembalikan `None` walau ada isinya: satu sequence
    /// bisa punya beberapa sumber berbeda, jadi pemanggil harus mengiterasi
    /// elemennya dan memanggil fungsi ini per elemen.
    pub fn media_source(&self) -> Option<&MediaSource> {
        match self.payload() {
            Self::Image { media, .. }
            | Self::Sticker { media, .. }
            | Self::Video { media, .. }
            | Self::Audio { media, .. }
            | Self::Document { media, .. } => media.as_ref(),
            // Thumbnail preview-link adalah satu-satunya media kartu.
            Self::Preview { thumbnail, .. } => thumbnail.as_ref(),
            _ => None,
        }
    }

    /// Teks balasan kalau ada (router butuh ini untuk log/permission reply).
    pub fn text_body(&self) -> Option<&str> {
        match self.without_mutations() {
            Self::Text { text, .. }
            | Self::TextQuoted { text, .. }
            | Self::NoQuote { text, .. }
            | Self::TextNoMention { text } => Some(text),
            Self::TextQuotedPrevious { text } => Some(text),
            Self::Image { caption, .. } => Some(caption),
            Self::Video { caption, .. } => Some(caption),
            Self::Document { caption, .. } => Some(caption),
            Self::Interactive { kartu } => Some(kartu.body.as_str()),
            // Teks kartu preview-link (caption `.play`).
            Self::Preview { text, .. } => Some(text),
            // Tabel AI tidak punya teks polos — isinya cuma baris tabel.
            Self::Tabel { .. } => None,
            // Rich replies juga tidak punya teks polos: judulnya ada di
            // section/section JSON, bukan di `conversation`.
            Self::TabelV2 { .. }
            | Self::TabelList { .. }
            | Self::TabelAi { .. }
            | Self::PreparedRich { .. } => None,
            // Kartu kontak: isinya vCard, bukan teks polos.
            Self::Contacts { .. } => None,
            Self::Reaction { reply, .. } => reply.text_body(),
            // `Sticker`/`Audio` tidak punya teks — router tidak boleh reply
            // teks kosong. Cabang `Mutate` mustahil (`without_mutations` sudah
            // turun), tapi tetap ditulis supaya menambah variant baru tidak
            // diam-diam jadi teks kosong yang terkirim ke user.
            // `Sequence` text_body = teks pesan PERTAMA yang punya teks; router
            // cuma butuh satu baris untuk log/permission. `None` kalau
            // tidak ada isinya.
            Self::Sequence(list) => list.iter().find_map(Self::text_body),
            Self::None
            | Self::Sticker { .. }
            | Self::StickerPack { .. }
            | Self::Audio { .. }
            | Self::Mutate { .. } => None,
        }
    }
}

/// Satu anggota grup — cerminan `m.groupMetadata.participants[]` di JS.
///
/// Datar, bukan struct bersarang, karena plugin JS hanya memakai tiga hal dari
/// tiap peserta: `.jid`, `.admin === 'admin'`, `.admin === 'superadmin'`
/// (`plugins/group/listadmin.js:25,32,33`). Bentuk wire-nya persis sama:
/// `admin` string `null`/`"admin"`/`"superadmin"`
/// (`wacore-0.7.0/src/iq/groups.rs:184` — `ParticipantType`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Participant {
    /// JID peserta persis seperti di wire (`…@s.whatsapp.net` atau `…@lid`).
    pub jid: String,
    /// `admin` atau `superadmin`.
    pub is_admin: bool,
    /// Hanya `superadmin` — pemilik grup. JS: `a.admin === 'superadmin'`.
    pub is_owner: bool,
    /// `db.getUser(p.jid)` — di JS tiap iterasi roster memanggilnya sendiri.
    /// `Null` kalau peserta belum pernah ada di store.
    ///
    /// Metadata grup menitipkan identitas yang tidak ada di store di kunci
    /// [`PN_KEY`]/[`NAME_KEY`]; pipeline yang menggabungkannya, jadi literal
    /// `Participant` di plugin tidak perlu tahu bentuk tambahan itu.
    pub data: Value,
}

/// Kunci cadangan di [`Participant::data`] untuk identitas dari wire.
/// Diawali `_` supaya tidak bentrok dengan field user store mana pun.
pub const PN_KEY: &str = "_pn";
pub const NAME_KEY: &str = "_name";

/// `jid.replace(/@.+/g, "")` lalu buang suffix device `:N`.
pub fn jid_user(jid: &str) -> &str {
    let tanpa_server = jid.split('@').next().unwrap_or(jid);
    tanpa_server.split(':').next().unwrap_or(tanpa_server)
}

fn is_same_user(a: &str, b: &str) -> bool {
    let (a, b) = (jid_user(a), jid_user(b));
    !a.is_empty() && a == b
}

/// `jid` menunjuk peserta ini, lewat wire JID maupun nomor teleponnya.
fn participant_matches(p: &Participant, jid: &str) -> bool {
    let want = jid_user(jid);
    jid_user(&p.jid) == want || p.phone_number().is_some_and(|pn| jid_user(pn) == want)
}

impl Participant {
    /// Nomor telepon asli peserta (`…@s.whatsapp.net`), kalau server
    /// mengirimkannya — dipakai untuk mention/teks, karena mention LID
    /// dirender klien sebagai deretan angka acak.
    pub fn phone_number(&self) -> Option<&str> {
        self.data.get(PN_KEY).and_then(Value::as_str)
    }

    /// Nama tampilan dari metadata grup atau store.
    pub fn name(&self) -> Option<&str> {
        self.data
            .get(NAME_KEY)
            .and_then(Value::as_str)
            .or_else(|| self.data.get("name").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains('\u{2022}'))
            .filter(|s| {
                !s.eq_ignore_ascii_case("unknown") && !s.eq_ignore_ascii_case("unknown group")
            })
    }

    /// JID untuk mention/teks: PN kalau diketahui, bukan LID.
    pub fn mention(&self) -> &str {
        self.phone_number().unwrap_or(&self.jid)
    }
}

/// Roster grup untuk satu pesan.
///
/// Diisi pipeline dari metadata grup yang benar-benar ada, TIDAK diambil plugin
/// sendiri: plugin tidak punya `sock`, dan roster yang dibaca plugin di saat
/// lain bisa berbeda dari yang dipakai gate permission untuk pesan yang sama.
///
/// Kosong (`Default`) berarti "tidak diketahui" — bukan grup, metadata tidak
/// bisa dibaca, atau `Client` belum tersambung. Plugin WAJIB memeriksa
/// `.is_empty()`, sama seperti JS yang memeriksa `participants.length === 0`
/// (`plugins/group/tagall.js:31`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GroupRoster {
    pub participants: Vec<Participant>,
    /// Bot sendiri punya hak admin. JS: `!!botParticipant?.admin`
    /// (`plugins/owner/onlythisgrup.js:43`). `false` berarti "tidak tahu atau
    /// bukan admin" — bukan bukti bahwa bot pasti bukan admin.
    pub is_bot_admin: bool,
}

impl GroupRoster {
    pub fn is_empty(&self) -> bool {
        self.participants.is_empty()
    }

    pub fn participant_is_admin(&self, jid: &str) -> bool {
        self.participants
            .iter()
            .any(|p| p.is_admin && participant_matches(p, jid))
    }

    /// JID semua anggota, urutan wire apa adanya. Bahan `tagall`
    /// (`plugins/group/tagall.js:29-47`).
    pub fn member_jids(&self) -> Vec<String> {
        self.participants.iter().map(|p| p.jid.clone()).collect()
    }

    /// Admin + superadmin — `participants.filter(p => p.admin)`.
    pub fn admins(&self) -> impl Iterator<Item = &Participant> {
        self.participants.iter().filter(|p| p.is_admin)
    }

    /// Superadmin saja — `admins.find(a => a.admin === 'superadmin')`.
    pub fn owners(&self) -> impl Iterator<Item = &Participant> {
        self.participants.iter().filter(|p| p.is_owner)
    }

    /// `true` kalau JID itu admin (superadmin ikut dihitung).
    pub fn is_admin(&self, jid: &str) -> bool {
        self.participants
            .iter()
            .any(|p| p.is_admin && participant_matches(p, jid))
    }

    /// Peserta yang identitasnya (wire JID atau PN) cocok dengan `jid`.
    pub fn find(&self, jid: &str) -> Option<&Participant> {
        if jid_user(jid).is_empty() {
            return None;
        }
        self.participants
            .iter()
            .find(|p| participant_matches(p, jid))
    }

    /// JID untuk mention: PN kalau metadata grup memberikannya, selain itu
    /// wire JID apa adanya. Mention LID dirender klien sebagai angka acak.
    pub fn mention_jid(&self, jid: &str) -> String {
        match self.find(jid) {
            Some(p) => p.mention().to_string(),
            None => jid.to_string(),
        }
    }
}

/// `m.quoted.type`. Baileys menyimpan nama field protobuf mentah dan plugin
/// membandingkan persis string itu, jadi `wire_type()` tidak diterjemahkan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotedKind {
    Text,
    ViewOnceText,
    Image,
    Video,
    Audio,
    Sticker,
    Document,
    Contact,
    Location,
    Reaction,
    Poll,
    Other(String),
}

impl QuotedKind {
    pub fn wire_type(&self) -> &str {
        match self {
            Self::Text | Self::ViewOnceText => "conversation",
            Self::Image => "imageMessage",
            Self::Video => "videoMessage",
            Self::Audio => "audioMessage",
            Self::Sticker => "stickerMessage",
            Self::Document => "documentMessage",
            Self::Contact => "contactMessage",
            Self::Location => "locationMessage",
            Self::Reaction => "reactionMessage",
            Self::Poll => "pollCreationMessage",
            Self::Other(s) => s,
        }
    }

    pub fn is_media(&self) -> bool {
        matches!(
            self,
            Self::Image | Self::Video | Self::Audio | Self::Sticker | Self::Document
        )
    }

    pub fn is_image(&self) -> bool {
        matches!(self, Self::Image)
    }
    pub fn is_video(&self) -> bool {
        matches!(self, Self::Video)
    }
    pub fn is_audio(&self) -> bool {
        matches!(self, Self::Audio)
    }
    pub fn is_sticker(&self) -> bool {
        matches!(self, Self::Sticker)
    }
    pub fn is_document(&self) -> bool {
        matches!(self, Self::Document)
    }
}

/// `m.quoted` — pesan yang di-reply pengirim.
///
/// Bacaan saja: method Baileys (`download()`, `delete()`, `react()`) butuh I/O
/// dan tidak ikut di-port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotedMessage {
    pub id: String,
    /// Participant asli di grup, bukan pengirim reply.
    pub sender: String,
    pub chat: String,
    /// Teks atau caption; `""` kalau media tanpa caption.
    pub text: String,
    pub kind: QuotedKind,
    pub mimetype: Option<String>,
    pub file_name: Option<String>,
    pub from_me: bool,
    /// `messageTimestamp` untuk album window.
    pub timestamp: i64,
}

impl QuotedMessage {
    pub fn is_media(&self) -> bool {
        self.kind.is_media()
    }
}

/// Konteks yang diterima handler.
///
/// Cerminan subset yang dipakai plugin class A. Field JS lain (`sock`, `db`,
/// `config`) sengaja tidak ada di sini: plugin yang butuh I/O, jaringan, atau media
/// belong ke class B/C/D dan akan dapat API sendiri nanti. Jangan diam-diam
/// menambah field — kalau port plugin butuh,itu keputusan sadar.
#[derive(Debug, Clone)]
pub struct Ctx {
    /// `m.text` — semua teks setelah command word.
    pub text: String,
    /// `m.args` — token split whitespace, tidak pernah mengandung string kosong.
    pub args: Vec<String>,
    /// `m.sender` — jid pengirim.
    pub sender: String,
    /// `m.chat` — jid tujuan (grup atau private).
    pub chat: String,
    /// JID akun WhatsApp yang menangani pesan ini — satu proses bisa punya
    /// beberapa jadibot yang tersambung sekaligus.
    pub bot_number: String,
    /// `m.mentionedJid` — jid yang di-mention di pesan.
    pub mentioned: Vec<String>,
    /// `m.command` — sudah lowercase.
    pub command: String,
    /// `m.prefix` — prefix yang cocok, `""` kalau mode noprefix.
    pub prefix: String,
    /// `m.quoted` — `None` kalau pengirim tidak me-reply.
    pub quoted: Option<QuotedMessage>,
    /// Map globalSessions milik JS. Keyed bebas, bukan per-plugin: beberapa
    /// plugin JS berbagi satu map yang sama.
    pub sessions: SessionStore,
    /// HTTP untuk plugin class B. Tidak pernah `None` — default-nya gagal dengan
    /// alasan jelas, bukan `Option` yang wajib di-unwrap di tiap plugin.
    pub http: Arc<dyn HttpGet>,
    pub is_group: bool,
    pub is_owner: bool,
    /// `m.isPremium` — pengirim terdaftar di daftar premium
    /// (`config.isPremium`, `src/lib/database.js:636`).
    pub is_premium: bool,
    /// `m.pushName` — nama tampilan pengirim. Kosong kalau WA tidak
    /// mengirimkan atribut `notify`.
    pub push_name: String,
    pub uptime_secs: u64,
    /// `m.groupMetadata.participants` — roster grup untuk pesan ini.
    /// Kosong kalau bukan grup atau metadata tidak bisa dibaca.
    pub roster: GroupRoster,
    /// Seluruh objek user dari store untuk `sender`, apa adanya.
    /// `Null` kalau user belum pernah ada. Plugin membacanya lewat
    /// [`Ctx::user_field`] / [`Ctx::user_list`], TIDAK lewat I/O sendiri —
    /// crate ini sengaja tidak punya dependensi store.
    pub user_data: Value,
    /// Seluruh objek grup dari store untuk `chat`, apa adanya.
    /// `Null` kalau grup belum pernah ada.
    pub group_data: Value,
    /// Seluruh objek settings global dari store (`settings.json`), apa adanya.
    /// `Null` kalau store belum punya key `settings`.
    ///
    /// Ini padanan `db.setting(key)` (`database.js:753-758`) — plugin yang
    /// butuh `storeLists`/`energi`/`capprem` membacanya lewat
    /// [`Ctx::setting`] dan turunan bertipe, bukan menggali JSON mentah.
    pub settings: Value,
    /// `m.isMedia` dkk untuk pesan PEMICU. `None` = pesan pemicu bukan media
    /// (teks biasa) — bukan berarti gagal dibaca.
    pub media: Option<IncomingMedia>,
    /// `m.download()` / `m.quoted.download()` (`serialize.js:1669`, `:543`).
    /// Selalu terisi; default-nya [`NoMediaFetch`] yang menolak dengan alasan.
    pub media_fetch: Arc<dyn MediaFetch>,
    /// `config.js` yang boleh dibaca plugin (`bot`, `owner`, `APIkey`,
    /// `assets`, `sticker`, `payment`, `donasi`, `saluran`, `info`).
    ///
    /// Default-nya [`oktz_core::config::Runtime::default`] yang SEMUA stringnya
    /// kosong — bukan nilai produksi. Tanpa itu plugin yang salah baca kunci
    /// akan diam-diam memakai API key milik orang lain di test.
    pub config: Arc<oktz_core::config::Runtime>,
    /// `sock.*` JS selain kirim pesan: cek nomor, foto profil, operasi grup.
    /// Default-nya [`SockMati`] yang menolak dengan alasan — bukan `Option`
    /// yang wajib di-unwrap di tiap plugin.
    pub sock: Arc<dyn crate::sock::Sock>,
    /// Manajemen sesi jadibot (`start`/`info`/`stop`/`limit`).
    /// Default-nya [`JadibotMati`](crate::jadibot::JadibotMati).
    pub jadibot: Arc<dyn crate::jadibot::JadibotControl>,
    /// Padanan `fs` Node. Default-nya [`BerkasPalsu`](crate::berkas::BerkasPalsu)
    /// (di memori) supaya test tidak menyentuh berkas nyata; jalur produksi
    /// memasang [`BerkasNyata`](crate::berkas::BerkasNyata) berakar ke folder aset.
    pub berkas: Arc<dyn crate::berkas::Berkas>,
    /// `Object.keys(db.db.data.users).length` (`stats.js:54`, `ping2.js:100`).
    ///
    /// SELURUH store, bukan entri pengirim: `user_data` hanya berisi objek
    /// milik `sender`, jadi menghitung dari sana akan melaporkan "1 user"
    /// untuk database berisi ribuan. Pipeline yang merangkum dari snapshot
    /// store yang SAMA dengan yang dibaca gate permission.
    pub store_users: usize,
    /// `Object.values(db.data.users).filter(u => u.isPremium).length`
    /// (`ping2.js:102`).
    pub store_premium: usize,
    /// `Object.keys(db.db.data.groups).length` (`stats.js:55`, `ping2.js:101`).
    pub store_groups: usize,
    /// `db.data.owner` — array owner yang ditulis plugin `owner/*`.
    ///
    /// Terpisah dari [`Ctx::config`] dan dari daftar otorisasi [`Ctx::is_owner`]:
    /// JS `.owner` menyatukan `botConfig.owner.number` + `db.data.owner`
    /// (`plugins/main/owner.js:22-24`), sedangkan izin owner hanya butuh daftar
    /// yang dikonfigurasi. Menggabungkannya akan membuat DB bisa menambah owner
    /// tanpa izin owner benar-benar berubah.
    pub db_owners: Vec<String>,
    /// Media masuk per chat untuk album `.s`.
    pub album_media: Vec<AlbumMedia>,
}

impl Ctx {
    /// `m.isMedia` — pesan pemicu membawa media.
    pub fn is_media(&self) -> bool {
        self.media.is_some()
    }

    /// `m.type` — `"imageMessage"` dst; `None` kalau pesan pemicu bukan media.
    pub fn media_type(&self) -> Option<&'static str> {
        self.media.as_ref().map(|m| m.kind.wire())
    }

    /// `m.isImage` / `m.isVideo` / `m.isAudio` / `m.isSticker` / `m.isDocument`.
    pub fn is_media_kind(&self, kind: IncomingKind) -> bool {
        self.media.as_ref().is_some_and(|m| m.kind == kind)
    }

    /// `await m.download()` — byte mentah media pesan pemicu.
    pub fn download_media(&self) -> Result<Vec<u8>, MediaError> {
        self.media_fetch.download(MediaOrigin::Trigger)
    }

    /// `await m.quoted.download()` — byte mentah media pesan yang di-reply.
    pub fn download_quoted_media(&self) -> Result<Vec<u8>, MediaError> {
        self.media_fetch.download(MediaOrigin::Quoted)
    }

    /// Audio yang menempel pada sound sticker di pesan yang di-reply.
    pub fn download_quoted_audio(&self) -> Result<Vec<u8>, MediaError> {
        self.media_fetch.download_quoted_audio()
    }

    /// `config.js` — nilai runtime yang dibaca plugin.
    pub fn config(&self) -> &oktz_core::config::Runtime {
        &self.config
    }

    /// Bahasa efektif untuk chat ini: `lang` grup → `lang` config → `id`.
    pub fn lang(&self) -> String {
        if let Some(group) = self
            .group_field("lang")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && oktz_core::i18n::is_available(group)
        {
            return group.to_ascii_lowercase();
        }
        oktz_core::i18n::normalize_lang(&self.config.lang)
    }

    /// Teks katalog untuk bahasa chat ini. `Arc` yang sama dikembalikan untuk
    /// key yang sama, jadi tidak ada salinan string di jalur balasan.
    pub fn tr(&self, key: &str) -> std::sync::Arc<str> {
        oktz_core::i18n::text(&self.lang(), key)
    }

    pub fn tr_fill(&self, key: &str, vars: &[(&str, &str)]) -> String {
        oktz_core::i18n::fill(&self.tr(key), vars)
    }

    /// `meta.description` versi bahasa chat ini; jatuh ke metadata compile-time
    /// kalau katalog EN belum punya key-nya.
    pub fn meta_description<'a>(&self, meta: &'a PluginMeta) -> Cow<'a, str> {
        self.meta_text(meta, "description", &meta.description)
    }

    /// `meta.usage` versi bahasa chat ini.
    pub fn meta_usage<'a>(&self, meta: &'a PluginMeta) -> Cow<'a, str> {
        self.meta_text(meta, "usage", &meta.usage)
    }

    /// `meta.example` versi bahasa chat ini.
    pub fn meta_example<'a>(&self, meta: &'a PluginMeta) -> Cow<'a, str> {
        self.meta_text(meta, "example", &meta.example)
    }

    fn meta_text<'a>(&self, meta: &'a PluginMeta, field: &str, teks: &'a str) -> Cow<'a, str> {
        let lang = self.lang();
        if lang == "id" {
            return Cow::Borrowed(teks);
        }
        let key = format!("meta.{}.{field}", meta.name);
        match oktz_core::i18n::try_text(&lang, &key) {
            Some(translated) => Cow::Owned(translated.to_string()),
            None => Cow::Borrowed(teks),
        }
    }

    /// `sock` JS: cek nomor, foto profil, operasi grup.
    pub fn sock(&self) -> &dyn crate::sock::Sock {
        self.sock.as_ref()
    }

    /// Manajemen sesi jadibot.
    pub fn jadibot(&self) -> &dyn crate::jadibot::JadibotControl {
        self.jadibot.as_ref()
    }

    /// Padanan `fs` Node, berakar ke folder aset.
    pub fn berkas(&self) -> &dyn crate::berkas::Berkas {
        self.berkas.as_ref()
    }

    /// Snapshot store yang sudah di-parse pipeline, kalau tersedia.
    ///
    /// Dipakai plugin yang butuh seluruh user; jangan mem-parse ulang
    /// `settings.json` lewat [`Ctx::berkas`] kalau ini ada.
    pub fn store(&self) -> Option<&dyn crate::store::StoreView> {
        self.berkas.store_view()
    }

    pub fn db_owners(&self) -> &[String] {
        &self.db_owners
    }

    /// Media masuk per chat untuk album `.s`.
    pub fn album_media(&self) -> &[AlbumMedia] {
        &self.album_media
    }

    /// Unduh media yang diindeks pipeline (album `.s`).
    pub fn download_album_media(&self, id: &str) -> Result<Vec<u8>, MediaError> {
        self.media_fetch
            .download(MediaOrigin::Indexed(id.to_string()))
    }
}

impl Ctx {
    /// Target mention pertama, atau sender — polanya yang dipakai plugin `cek*`
    /// (`m.mentionedJid?.[0] || m.sender`).
    pub fn mention_or_sender(&self) -> &str {
        self.mentioned
            .first()
            .map(String::as_str)
            .unwrap_or(&self.sender)
    }

    /// `m.quoted` — pesan yang di-reply, `None` kalau tidak reply.
    pub fn quoted(&self) -> Option<&QuotedMessage> {
        self.quoted.as_ref()
    }

    /// JID untuk mention di chat ini: PN kalau roster mengenal orangnya.
    ///
    /// Teks mention harus memakai bagian nomor dari NILAI INI, bukan dari JID
    /// mentah — kalau tidak, klien merender deretan angka acak (LID).
    pub fn mention_of(&self, jid: &str) -> String {
        self.roster.mention_jid(jid)
    }

    /// Nama tampilan untuk `jid`: nama metadata grup / nama di store /
    /// pushname (kalau itu pengirim). `None` kalau tak satu pun diketahui.
    pub fn name_of(&self, jid: &str) -> Option<String> {
        if let Some(nama) = self
            .roster
            .find(jid)
            .and_then(|p| p.name().map(str::to_string))
        {
            return Some(nama);
        }
        if is_same_user(jid, &self.sender) && !self.push_name.trim().is_empty() {
            return Some(self.push_name.trim().to_string());
        }
        None
    }

    /// `global.sessions.get(key)` — clone, bukan referensi, supaya plugin
    /// tidak bisa memegang borrow `Ctx` lintas `Mutex`.
    pub fn session_get(&self, key: &str) -> Option<Value> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned()
    }

    /// `global.sessions.set(key, value)`.
    pub fn session_set(&self, key: &str, value: Value) {
        let mut g = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if !g.contains_key(key) {
            batasi_sesi(&mut g);
        }
        g.insert(key.to_string(), value);
    }

    /// Baca-kemudian-hapus dalam satu lock. `None` kalau key tidak ada.
    pub fn session_take(&self, key: &str) -> Option<Value> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key)
    }

    /// Mutasi di bawah lock: `session_update(k, |v| …)`. `None` = key baru,
    /// jadi closure menerima `Value::Null`.
    pub fn session_update(&self, key: &str, f: impl FnOnce(&mut Value)) {
        let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.contains_key(key) {
            batasi_sesi(&mut guard);
        }
        let entry = guard.entry(key.to_string()).or_insert(Value::Null);
        f(entry);
    }

    /// Hapus satu field dari objek JSON di bawah `key` secara atomik.
    /// Jika objek menjadi kosong (atau bukan objek), key wadah ikut dihapus
    /// supaya tidak menyisakan `{}` atau `null` menggantung di RAM.
    pub fn session_remove_field(&self, key: &str, field: &str) -> Option<Value> {
        let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let (removed, remove_container) = match guard.get_mut(key) {
            Some(Value::Object(map)) => {
                let removed = map.remove(field);
                (removed, map.is_empty())
            }
            Some(_) => (None, true),
            None => return None,
        };
        if remove_container {
            guard.remove(key);
        }
        removed
    }

    /// Nomor saja dari jid (`628123@s.whatsapp.net` → `628123`), untuk seed
    /// acak plugin `cek*` yang hanya butuh angka.
    pub fn sender_number(&self) -> &str {
        self.sender.split('@').next().unwrap_or(&self.sender)
    }

    /// Field user dari store dengan jalur titik: `ctx.user_field("rpg.stamina")`.
    /// `None` kalau user tidak ada, jalurnya bukan objek, atau bukan field itu.
    pub fn user_field(&self, path: &str) -> Option<&Value> {
        value_at(&self.user_data, path)
    }

    /// Field grup dari store dengan jalur titik: `ctx.group_field("game")`.
    pub fn group_field(&self, path: &str) -> Option<&Value> {
        value_at(&self.group_data, path)
    }

    /// Array dari store milik user, mis. `ctx.user_list("access")`.
    /// Slice kosong kalau bukan array — pemanggil tidak perlu mengecek dua kali.
    pub fn user_list(&self, key: &str) -> &[Value] {
        self.user_field(key)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    /// Array dari store milik grup, mis. `ctx.group_list("members")`.
    pub fn group_list(&self, key: &str) -> &[Value] {
        self.group_field(key)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    /// `db.setting(key)` (`database.js:753`) — nilai mentah, `None` kalau
    /// key tidak ada. Plugin yang butuh bentuk mentah pakai ini; yang butuh
    /// bentuk bertipe pakai turunan di bawah.
    pub fn setting(&self, key: &str) -> Option<&Value> {
        self.settings.get(key)
    }

    /// `db.setting(key)` sebagai bool, dengan `default` kalau key tidak ada
    /// atau nilainya bukan bool.
    ///
    /// `default` wajib diberikan, bukan hardcode `false`: `db.setting("energi")`
    /// yang belum pernah di-set berarti "belum decided", dan memutuskan itu
    /// hak caller — `energi_enabled_setting` di pipeline memakai default
    /// yang BERBEDA (`EnergiSettings::enabled`) dari plugin mana pun.
    pub fn setting_bool(&self, key: &str, default: bool) -> bool {
        self.setting(key)
            .and_then(Value::as_bool)
            .unwrap_or(default)
    }

    /// `db.setting(key)` sebagai integer. `None` kalau bukan angka.
    pub fn setting_i64(&self, key: &str) -> Option<i64> {
        self.setting(key).and_then(Value::as_i64)
    }

    /// `db.setting(key) || []` (`database.js`, plugin `store/*.js`).
    /// Slice kosong kalau key tidak ada atau bukan array.
    pub fn setting_list(&self, key: &str) -> &[Value] {
        self.setting(key)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    /// `db.setting(key) || {}` (`capfree.js`, `whatrolethis.js`).
    /// Mengembalikan entry `(key, value)` dengan urutan key apa adanya —
    /// persis urutan iterasi `Object.entries` di JS, yang dipakai plugin
    /// untuk menyusun daftar fitur.
    pub fn setting_entries(&self, key: &str) -> impl Iterator<Item = (&str, &Value)> {
        self.setting(key)
            .and_then(Value::as_object)
            .map(|m| m.iter().map(|(k, v)| (k.as_str(), v)))
            .into_iter()
            .flatten()
    }

    /// `db.setting("capprem")?.[name]` — `middleware.js:65-69`.
    pub fn setting_bool_at(&self, key: &str, name: &str) -> Option<bool> {
        self.setting(key)?.get(name)?.as_bool()
    }
}

/// Ambil `Value` di jalur titik `"a.b.c"`. Segmen kosong dianggap programmer
/// error dan ditolak, bukan dianggap root — diam-diam mengembalikan objek
/// tersimpan utuh karena salah ketik adalah cara data bocor ke balasan.
fn value_at<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = root;
    for seg in path.split('.') {
        if seg.is_empty() {
            return None;
        }
        cur = cur.get(seg)?;
    }
    Some(cur)
}

#[derive(Clone)]
pub struct PluginEntry {
    pub meta: PluginMeta,
    pub handler: HandlerFn,
}

#[doc(hidden)]
pub type PluginInit = fn() -> &'static PluginEntry;

#[linkme::distributed_slice]
pub static PLUGINS: [PluginInit];

static CACHE: OnceLock<Vec<&'static PluginEntry>> = OnceLock::new();
static CACHE_ARC: OnceLock<Vec<Arc<PluginEntry>>> = OnceLock::new();

pub fn all_plugins() -> &'static [&'static PluginEntry] {
    CACHE.get_or_init(|| PLUGINS.iter().map(|f| f()).collect())
}

fn all_plugins_arc() -> &'static [Arc<PluginEntry>] {
    CACHE_ARC.get_or_init(|| {
        all_plugins()
            .iter()
            .map(|e| Arc::new((*e).clone()))
            .collect()
    })
}

pub fn count() -> usize {
    all_plugins().len()
}

fn find_index(command: &str) -> Option<usize> {
    let semua = all_plugins();
    // `plugins.js:539-544`: nama di `commands` dicek dulu, alias hanya dipakai
    // kalau nama tidak ada. Alias tidak boleh menimpa plugin yang namanya
    // persis sama (mis. alias `backupdb` di `savedb` vs nama `backupdb`).
    semua
        .iter()
        .position(|e| e.meta.name == command)
        .or_else(|| {
            semua
                .iter()
                .position(|e| e.meta.commands.iter().any(|c| c == command))
        })
        .or_else(|| {
            semua
                .iter()
                .position(|e| e.meta.alias.iter().any(|a| a == command))
        })
}

pub fn find(command: &str) -> Option<&'static PluginEntry> {
    find_index(command).map(|i| all_plugins()[i])
}

/// Versi stabil untuk pipeline: `Arc` yang sama dipakai ulang, bukan clone
/// per pesan — clone per lookup membuat cache wrapper tumbuh tanpa batas.
pub fn find_arc(command: &str) -> Option<Arc<PluginEntry>> {
    find_index(command).map(|i| all_plugins_arc()[i].clone())
}

// ---------------------------------------------------------------------------
// Entry point kedua: `answerHandler(m, sock)` (`src/handler.js:435-473`).
//
// Plugin game memakai jalur ini: jawaban main bukan command, jadi router
// biasa tidak akan pernah memanggilnya. Rantai berhenti di handler pertama
// yang mengembalikan `Some`, jadi `None` berarti "tidak menangani" — padanan
// `return false` di JS.
// ---------------------------------------------------------------------------

/// Handler answer menerima `&Ctx`: rantai menelusuri puluhan handler dan
/// tiap `Ctx` membawa roster + state store, jadi clone per handler (dulu)
/// membuang MB per pesan non-command di grup besar.
pub type AnswerHandlerFn = Arc<dyn Fn(&Ctx) -> Option<Reply> + Send + Sync>;

#[doc(hidden)]
pub type AnswerInit = fn() -> &'static [AnswerHandlerFn];

#[linkme::distributed_slice]
pub static ANSWER_HANDLERS: [AnswerInit];

static ANSWER_CACHE: OnceLock<Vec<&'static [AnswerHandlerFn]>> = OnceLock::new();

/// Semua answer handler, urut tautan seperti urutan pemanggilan di JS.
pub fn all_answer_handlers() -> &'static [&'static [AnswerHandlerFn]] {
    ANSWER_CACHE.get_or_init(|| ANSWER_HANDLERS.iter().map(|f| f()).collect())
}

pub fn run_answer_handlers(ctx: &Ctx) -> Option<Reply> {
    all_answer_handlers()
        .iter()
        .flat_map(|list| list.iter())
        .find_map(|f| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(ctx))).unwrap_or_else(|_| {
                tracing::error!("answer handler panik, ditahan");
                None
            })
        })
}

/// State volatil antar-pesan. Pakai suffix `""` kalau mau menyimpan JSON
/// utuh, bukan cuma [`Mutex`] biasa.
pub type SessionStore = Arc<std::sync::Mutex<HashMap<String, Value>>>;

const MAKS_SESI: usize = 4_096;
const AFK_NOTIFY_TTL_MS: i64 = 3_600_000;
const KUNCI_WADAH_TERLINDUNGI: [&str; 4] =
    ["gameSessions", "absensi", "tictactoeGames", "suitGames"];

fn batasi_sesi(g: &mut HashMap<String, Value>) {
    if g.len() < MAKS_SESI {
        return;
    }
    // 1. Bersihkan notifikasi AFK kedaluwarsa lebih dulu.
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    g.retain(|k, v| {
        if k.starts_with("afk_notify:")
            && let Some(ts) = v.as_i64()
        {
            return now_ms.saturating_sub(ts) < AFK_NOTIFY_TTL_MS;
        }
        true
    });
    // 2. Jika masih penuh, prioritaskan buang tombstone `Value::Null` seperlunya.
    if g.len() >= MAKS_SESI {
        let buang = g.len().saturating_sub(MAKS_SESI) + 1;
        let kunci_null: Vec<String> = g
            .iter()
            .filter(|(k, v)| v.is_null() && !KUNCI_WADAH_TERLINDUNGI.contains(&k.as_str()))
            .take(buang)
            .map(|(k, _)| k.clone())
            .collect();
        for k in kunci_null {
            g.remove(&k);
        }
    }
    // 3. Jika masih penuh, buang key non-wadah agar game aktif tidak terhapus massal.
    if g.len() >= MAKS_SESI {
        let buang = g.len().saturating_sub(MAKS_SESI) + 1;
        let kunci: Vec<String> = g
            .keys()
            .filter(|k| !KUNCI_WADAH_TERLINDUNGI.contains(&k.as_str()))
            .take(buang)
            .cloned()
            .collect();
        for k in kunci {
            g.remove(&k);
        }
    }
    if g.capacity() > MAKS_SESI * 2 && g.len() < MAKS_SESI / 2 {
        g.shrink_to_fit();
    }
}

pub fn new_session_store() -> SessionStore {
    Arc::new(std::sync::Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpBody {
    Bytes {
        data: Arc<[u8]>,
        mimetype: Option<String>,
    },
    Form(String),
    /// `form-data` multipart — `form.append("file", buf, { filename })` +
    /// `form.append("type", 13)`. Bentuk ini muncul di 10 scraper
    /// (`src/scraper/hd.js`, `imglarger`, `imgdrop`, `seaart`, `videy`, …)
    /// yang mengunggah buffer/gambar ke API pihak ketiga.
    Multipart(Vec<MultipartPart>),
}

/// Satu bagian `multipart/form-data`.
///
/// Field `file_name` adalah alasan variant ini ada: `post_multipart` lama
/// menamai part dengan NAMA FIELD (`form.append("file", buf)` jadi part
/// bernama `file`), sedangkan `form-data` JS mengirim `filename=` dari opsi
/// ketiga. Server yang memeriksa nama berkas menolak bentuk lama.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultipartPart {
    /// Nama field (`form.append("file", …)` → `"file"`).
    pub name: String,
    /// `{ filename }` untuk part berkas; `None` = field biasa.
    pub file_name: Option<String>,
    /// `content-type` part; `None` = biarkan implementasi memilih.
    pub mimetype: Option<String>,
    pub body: HttpBody,
}

impl MultipartPart {
    /// `form.append(nama, nilai)` — field teks.
    pub fn field(name: impl Into<String>, value: impl Into<String>) -> Self {
        let value: String = value.into();
        Self {
            name: name.into(),
            file_name: None,
            mimetype: None,
            body: HttpBody::Bytes {
                data: Arc::from(value.into_bytes()),
                mimetype: None,
            },
        }
    }

    /// `form.append(nama, buf, { filename })` — part berkas.
    pub fn file(
        name: impl Into<String>,
        file_name: impl Into<String>,
        data: impl Into<Vec<u8>>,
    ) -> Self {
        Self {
            name: name.into(),
            file_name: Some(file_name.into()),
            mimetype: None,
            body: HttpBody::Bytes {
                data: Arc::from(data.into()),
                mimetype: None,
            },
        }
    }

    pub fn with_mimetype(mut self, mimetype: impl Into<String>) -> Self {
        self.mimetype = Some(mimetype.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: HttpBody,
    pub headers: Vec<(String, String)>,
}

impl HttpBody {
    /// Byte datar untuk body. `Multipart` TIDAK punya bentuk datar — yang
    /// dikembalikan slice kosong, dan pemanggil yang butuh multipart harus
    /// menanganinya sendiri (lihat `UreqHttp::call`).
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Bytes { data, .. } => data.as_ref(),
            Self::Form(s) => s.as_bytes(),
            Self::Multipart(_) => &[],
        }
    }
}

impl HttpResponse {
    pub fn json(&self) -> Option<Value> {
        serde_json::from_slice(self.body.bytes()).ok()
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(self.body.bytes()).to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpError {
    pub message: String,
}

/// Metode HTTP untuk [`HttpCall`].
///
/// `HEAD` disertakan karena scraper `terabox`/`mediafire` memakainya untuk
/// mengecek tautan; `DELETE`/`PATCH` untuk API yang menolak selain POST/GET.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
}

impl HttpMethod {
    /// Nama wire, huruf besar seperti `axios` mengirimnya.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Head => "HEAD",
        }
    }
}

/// Permintaan HTTP dengan kendali penuh — padanan objek config `axios({...})`.
///
/// Empat method lama (`get`/`post_json`/`post_form`/`post_multipart`) cuma
/// menjangkau bentuk yang dipakai plugin class B lama. Scraper di
/// `src/scraper/` memakai `axios` dengan `headers: {...}` bebas
/// (`X-CSRF-TOKEN`, `Cookie`, `Referer`, `X-Forwarded-For`), metode `PUT`, dan
/// body mentah; semuanya lewat satu pintu ini.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpCall {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<HttpBody>,
    /// Padanan `validateStatus: () => true` di axios: status 4xx/5xx **tidak**
    /// jadi error, isi bodinya tetap dibaca scraper. Bawaannya `false` — axios
    /// melempar untuk 4xx/5xx, dan itu perilaku yang harus disalin.
    pub terima_semua_status: bool,
    /// Timeout per request dalam ms. `None` = timeout global `UreqHttp`.
    pub timeout_ms: Option<u64>,
}

impl HttpCall {
    pub fn new(method: HttpMethod, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            terima_semua_status: false,
            timeout_ms: None,
        }
    }

    /// `validateStatus: () => true` — lihat catatan di `terima_semua_status`.
    pub fn terima_semua_status(mut self) -> Self {
        self.terima_semua_status = true;
        self
    }

    pub fn with_timeout(mut self, ms: u64) -> Self {
        self.timeout_ms = Some(ms);
        self
    }

    pub fn get(url: impl Into<String>) -> Self {
        Self::new(HttpMethod::Get, url)
    }

    pub fn post(url: impl Into<String>) -> Self {
        Self::new(HttpMethod::Post, url)
    }

    pub fn put(url: impl Into<String>) -> Self {
        Self::new(HttpMethod::Put, url)
    }

    /// Tambah header. Nama yang sama dua kali: yang lama dibuang — pemanggil
    /// terakhir menang, sama seperti objek `headers` JS yang tidak bisa punya
    /// kunci kembar.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let name = name.into();
        self.headers.retain(|(k, _)| !k.eq_ignore_ascii_case(&name));
        self.headers.push((name, value.into()));
        self
    }

    /// Body JSON (`data: {...}` di axios). Content-type sengaja TIDAK dipasang
    /// di sini: implementasi klien yang memutuskan (lihat `UreqHttp::call`),
    /// dan pemanggil yang menulis header eksplisit tetap menang.
    pub fn json(mut self, value: &Value) -> Self {
        let data = serde_json::to_vec(value).unwrap_or_default();
        self.body = Some(HttpBody::Bytes {
            data: Arc::from(data),
            mimetype: Some("application/json".to_string()),
        });
        self
    }

    /// Body mentah dengan tipe isi eksplisit — `data: "url=..."` atau byte
    /// biner yang tidak masuk akal ditafsirkan.
    pub fn raw(mut self, data: impl Into<Vec<u8>>, content_type: &str) -> Self {
        self.body = Some(HttpBody::Bytes {
            data: Arc::from(data.into()),
            mimetype: Some(content_type.to_string()),
        });
        self
    }

    /// Body form-urlencoded (bentuk string yang sudah di-encode pemanggil).
    pub fn form(mut self, body: impl Into<String>) -> Self {
        self.body = Some(HttpBody::Form(body.into()));
        self
    }

    /// Body multipart — `form-data` JS (`form.append(...)`).
    pub fn multipart(mut self, parts: Vec<MultipartPart>) -> Self {
        self.body = Some(HttpBody::Multipart(parts));
        self
    }
}

/// Klien HTTP sinkron untuk plugin.
///
/// `ponytail:` trait, bukan implementasi. Default-nya [`NoHttp`] yang
/// selalu error, dipakai pipeline test/offline. `oktz-wa` yang menyediakan
/// [`UreqHttp`]-nya; pindah ke reqwest async tinggal ganti implementasinya.
pub trait HttpGet: Send + Sync + std::fmt::Debug {
    fn get(&self, url: &str) -> Result<HttpResponse, HttpError>;
    fn post_json(&self, url: &str, body: &Value) -> Result<HttpResponse, HttpError>;
    fn post_form(&self, url: &str, form: &str) -> Result<HttpResponse, HttpError>;
    fn post_multipart(
        &self,
        url: &str,
        parts: &[(&str, HttpBody)],
    ) -> Result<HttpResponse, HttpError>;

    /// Permintaan umum: header kustom, metode apa pun, body mentah.
    ///
    /// Implementasi default merutekan ke empat method lama. Dua alasannya:
    /// stub `HttpGet` di ratusan test plugin lama tetap jalan tanpa disentuh,
    /// dan klien yang tidak bisa lebih (mis. `NoHttp`) tidak perlu menyalin
    /// method ke-5.
    ///
    /// Batas yang jujur: header kustom DIBUANG di jalur default — stub test
    /// yang mencocokkan URL tetap benar, tapi klien nyata WAJIB menimpa
    /// method ini kalau plugin memakai header. `UreqHttp` menimpanya.
    fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
        match (req.method, req.body.as_ref()) {
            (HttpMethod::Get, _) | (HttpMethod::Head, None) => self.get(&req.url),
            (_, Some(HttpBody::Multipart(_))) => Err(HttpError {
                message: "klien HTTP ini tidak mendukung multipart umum".to_string(),
            }),
            (HttpMethod::Post, Some(HttpBody::Form(form))) => self.post_form(&req.url, form),
            (HttpMethod::Post, Some(HttpBody::Bytes { data, .. }))
            | (HttpMethod::Put, Some(HttpBody::Bytes { data, .. })) => {
                match serde_json::from_slice::<Value>(data) {
                    Ok(v) => self.post_json(&req.url, &v),
                    Err(e) => Err(HttpError {
                        message: format!("body bukan JSON: {e}"),
                    }),
                }
            }
            (HttpMethod::Post, None) | (HttpMethod::Put, None) => {
                self.post_json(&req.url, &Value::Null)
            }
            (m, _) => Err(HttpError {
                message: format!("metode {} belum didukung klien HTTP ini", m.as_str()),
            }),
        }
    }

    /// POST lewat HTTP/2. Server yang menolak HTTP/1.1 (mis. bot check
    /// Cloudflare) hanya bisa dijangkau lewat jalur ini.
    ///
    /// Implementasi default merutekan ke [`Self::call`], jadi stub test dan
    /// [`NoHttp`] tidak perlu berubah.
    fn post_h2(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
        self.call(req)
    }
}

/// Default [`Ctx::http`]. Selalu gagal, tidak pernah jaringan.
#[derive(Debug, Default)]
pub struct NoHttp;

fn no_http<T>() -> Result<T, HttpError> {
    Err(HttpError {
        message: "HTTP tidak tersedia di konteks ini".into(),
    })
}

impl HttpGet for NoHttp {
    fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
        no_http()
    }
    fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
        no_http()
    }
    fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
        no_http()
    }
    fn post_multipart(&self, _: &str, _: &[(&str, HttpBody)]) -> Result<HttpResponse, HttpError> {
        no_http()
    }
}

/// Jenis media pada pesan pemicu — nilai `m.type` di JS
/// (`serialize.js:getContentType`). Selalu media: tipe non-media tidak masuk
/// sini sama sekali, dan `None` di [`Ctx::media`] yang mewakilinya.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncomingKind {
    Image,
    Video,
    Audio,
    Sticker,
    Document,
}

impl IncomingKind {
    /// `m.type` — `"imageMessage"` dst, apa adanya seperti JS.
    pub fn wire(self) -> &'static str {
        match self {
            Self::Image => "imageMessage",
            Self::Video => "videoMessage",
            Self::Audio => "audioMessage",
            Self::Sticker => "stickerMessage",
            Self::Document => "documentMessage",
        }
    }
}

/// Media yang menempel pada pesan pemicu — padanan `m.isMedia`, `m.isImage`,
/// `m.mimetype`, `m.fileName`, `m.body` untuk pesan media.
///
/// Yang TIDAK ada di sini: byte-nya (itu tugas [`MediaFetch`]) dan jalur
/// `m.type.replace("Message", "")` (pemanggil memakai [`IncomingKind`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingMedia {
    pub kind: IncomingKind,
    /// `m.mimetype` — `None` kalau pesan tidak menyebutkannya (sticker JS
    /// sering `image/webp` tanpa field, dan `socket.js:791` yang mengisinya).
    pub mimetype: Option<String>,
    /// `m.fileName` — hanya dokumen yang punya.
    pub file_name: Option<String>,
    /// `getMessageBody(m)` untuk pesan media: caption, `""` kalau tidak ada.
    pub caption: String,
}

/// Media masuk per chat yang bisa dipakai album `.s`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumMedia {
    pub id: String,
    pub timestamp: i64,
    pub from_me: bool,
    pub media: Option<MediaSource>,
}

pub fn pilih_album_media(
    all: &[AlbumMedia],
    anchor_id: &str,
    anchor_ts: i64,
) -> (Vec<AlbumMedia>, usize) {
    let must = all.iter().any(|m| m.id == anchor_id);
    if !must {
        return (Vec::new(), 0);
    }
    let mut in_window: Vec<AlbumMedia> = all
        .iter()
        .filter(|m| !m.from_me && m.media.is_some())
        .filter(|m| m.id == anchor_id || (m.timestamp - anchor_ts).abs() <= 5)
        .cloned()
        .collect();
    in_window.sort_by_key(|m| m.timestamp);
    let skipped = in_window.len().saturating_sub(10);
    in_window.truncate(10);
    (in_window, skipped)
}

/// Asal media yang diunduh — `m.download()` atau `m.quoted.download()`
/// (`serialize.js:1669` dan `:543`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaOrigin {
    /// Pesan yang memicu command (`m.download()`).
    Trigger,
    /// Pesan yang di-reply (`m.quoted.download()`).
    Quoted,
    /// Pesan yang diindeks pipeline (`album `.s`).
    Indexed(String),
}

impl MediaOrigin {
    /// Nama yang dipakai pesan galat, biar pembaca tahu jalur mana yang gagal.
    pub fn label(self) -> String {
        match self {
            Self::Trigger => "pesan pemicu".to_string(),
            Self::Quoted => "pesan yang di-reply".to_string(),
            Self::Indexed(id) => id,
        }
    }
}

/// Kegagalan unduh media. Terpisah dari [`HttpError`] karena jalurnya bukan
/// HTTP biasa: media WA terenkripsi dan datang dari CDN WhatsApp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaError {
    pub message: String,
}

/// Unduh isi media pesan — kapabilitas `m.download()`.
///
/// JS mengembalikan `null` kalau pesannya bukan media; di sini pemanggil
/// memeriksa [`Ctx::media`] lebih dulu (itu `m.isMedia`), dan `Err` muncul
/// kalau memang tidak ada media atau CDN menolak.
pub trait MediaFetch: Send + Sync + std::fmt::Debug {
    fn download(&self, origin: MediaOrigin) -> Result<Vec<u8>, MediaError>;

    fn download_quoted_audio(&self) -> Result<Vec<u8>, MediaError> {
        Err(MediaError {
            message: "audio sticker yang di-reply tidak tersedia di konteks ini".to_string(),
        })
    }
}

/// Default [`Ctx::media_fetch`]: selalu gagal, tidak pernah menyentuh jaringan.
///
/// Dipasang pipeline kalau pengirim pesan bukan `Client` WA sungguhan (test,
/// stub) — sama seperti [`NoHttp`], gagal dengan alasan jelas lebih baik
/// daripada byte palsu.
#[derive(Debug, Default)]
pub struct NoMediaFetch;

impl MediaFetch for NoMediaFetch {
    fn download(&self, origin: MediaOrigin) -> Result<Vec<u8>, MediaError> {
        Err(MediaError {
            message: format!(
                "unduh media {} tidak tersedia di konteks ini",
                origin.label()
            ),
        })
    }
}

impl Default for Ctx {
    fn default() -> Self {
        Self {
            text: String::new(),
            args: Vec::new(),
            sender: String::new(),
            chat: String::new(),
            bot_number: String::new(),
            mentioned: Vec::new(),
            command: String::new(),
            prefix: String::new(),
            quoted: None,
            sessions: new_session_store(),
            http: Arc::new(NoHttp),
            is_group: false,
            is_owner: false,
            is_premium: false,
            push_name: String::new(),
            uptime_secs: 0,
            roster: GroupRoster::default(),
            user_data: Value::Null,
            group_data: Value::Null,
            settings: Value::Null,
            media: None,
            media_fetch: Arc::new(NoMediaFetch),
            config: Arc::new(oktz_core::config::Runtime::default()),
            sock: Arc::new(crate::sock::SockMati),
            jadibot: Arc::new(crate::jadibot::JadibotMati),
            berkas: Arc::new(crate::berkas::BerkasPalsu::baru()),
            store_users: 0,
            store_premium: 0,
            store_groups: 0,
            db_owners: Vec::new(),
            album_media: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_default_kosong_supaya_test_tidak_bocor_api_key() {
        let c = Ctx::default();
        assert_eq!(c.config().bot.name, "");
        assert_eq!(c.config().api_keys.firefly, "");
        assert_eq!(c.config().assets.get("foto"), None);
        assert_eq!(c.config().saluran.id, "");
    }

    #[test]
    fn session_set_penuh_tidak_menghapus_semua() {
        let c = Ctx::default();
        for i in 0..MAKS_SESI {
            c.session_set(&format!("uji:{i}"), Value::Null);
        }
        c.session_set("uji:baru", Value::Null);
        let g = c.sessions.lock().unwrap_or_else(|e| e.into_inner());
        assert!(g.len() <= MAKS_SESI, "session melewati cap: {}", g.len());
        assert!(
            g.len() > MAKS_SESI - 10,
            "eviction menghapus terlalu banyak"
        );
    }

    #[test]
    fn session_update_juga_dibatasi() {
        let c = Ctx::default();
        for i in 0..MAKS_SESI {
            c.session_set(&format!("uji:{i}"), Value::Null);
        }
        c.session_update("uji:baru", |v| *v = Value::Bool(true));
        let g = c.sessions.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            g.len() <= MAKS_SESI,
            "session_update melewati cap: {}",
            g.len()
        );
    }

    #[test]
    fn text_reply_has_no_mentions_by_default() {
        let r = Reply::text("halo");
        assert_eq!(r.text_body(), Some("halo"));
        assert!(!r.is_none());
    }

    #[test]
    fn with_mentions_also_applies_to_text_variants() {
        // Regresi: `with_mentions` dulu hanya menyentuh kartu, jadi mention
        // pada `Reply::text(..)` hilang sebelum render.
        let r = Reply::text("hai @628123").with_mentions(vec!["628123@s.whatsapp.net".into()]);
        match &r {
            Reply::Text { mentions, .. } => {
                assert_eq!(mentions, &["628123@s.whatsapp.net".to_string()]);
            }
            lain => panic!("harus Reply::Text: {lain:?}"),
        }
        let r = Reply::text_quoted("hai").with_mentions(vec!["628999@s.whatsapp.net".into()]);
        match &r {
            Reply::NoQuote { mentions, .. } => {
                assert_eq!(mentions, &["628999@s.whatsapp.net".to_string()]);
            }
            lain => panic!("harus Reply::NoQuote: {lain:?}"),
        }
    }

    #[test]
    fn mention_reply_carries_the_jid_not_a_string() {
        let r = Reply::text_mention("hai", "628123@s.whatsapp.net");
        match &r {
            Reply::Text { mentions, .. } => {
                assert_eq!(mentions, &["628123@s.whatsapp.net".to_string()]);
            }
            other => panic!("harus Text, dapat {other:?}"),
        }
    }

    fn set_user(jid: &str, koin: i64) -> Mutation {
        Mutation::SetUser {
            jid: jid.into(),
            data: serde_json::json!({ "koin": koin }),
        }
    }

    #[test]
    fn a_mutation_carries_its_payload_and_renders_the_wrapped_reply() {
        let r = Reply::text("tersimpan").with_mutation(set_user("628123@s.whatsapp.net", 5));
        assert_eq!(r.text_body(), Some("tersimpan"), "teks harus dari reply");
        assert_eq!(r.mutations().len(), 1);
        assert_eq!(
            r.mutations()[0],
            set_user("628123@s.whatsapp.net", 5),
            "mutasi harus utuh, tidak berubah oleh pembungkusan"
        );
        assert!(!r.is_none());
    }

    #[test]
    fn mutations_flatten_instead_of_nesting_boxes() {
        let r = Reply::text("x")
            .with_mutation(set_user("a@s.whatsapp.net", 1))
            .with_mutation(Mutation::SetSetting {
                key: "energi".into(),
                value: serde_json::json!(true),
            })
            .with_mutation(Mutation::SetGroup {
                jid: "g".into(),
                data: serde_json::json!({}),
            });
        assert_eq!(r.mutations().len(), 3, "tiga mutasi, bukan tiga sarang");
        let (inner, muts) = r.into_parts();
        assert_eq!(inner.text_body(), Some("x"));
        assert_eq!(muts.len(), 3);
    }

    // `Reply::Mutate { reply: None }` = plugin menyimpan tanpa membalas
    // (padanan `await m.react('✅')` di JS yang tidak punya teks).
    #[test]
    fn storing_without_replying_is_still_a_reply_that_says_nothing() {
        let r = Reply::None.with_mutation(set_user("a@s.whatsapp.net", 1));
        assert!(r.is_none(), "tidak ada pesan yang harus dikirim");
        assert_eq!(r.text_body(), None);
        assert_eq!(r.mutations().len(), 1, "tapi mutasinya tetap ada");
    }

    #[test]
    fn an_empty_mutation_list_does_not_wrap_the_reply() {
        let r = Reply::text("x").mutating(Vec::new());
        assert_eq!(r, Reply::text("x"), "harus identik, bukan Mutate kosong");
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn media_accessors_see_through_the_mutation_wrapper() {
        let r = Reply::image(MediaSource::url("https://x/y.png"), "cap")
            .with_mutation(set_user("a@s.whatsapp.net", 1));
        assert!(r.has_media());
        assert_eq!(
            r.media_source().map(MediaSource::label).as_deref(),
            Some("url"),
            "sumber media tidak boleh hilang di balik Mutate"
        );
        assert_eq!(r.text_body(), Some("cap"));
    }

    #[test]
    fn settings_are_read_by_key_with_typed_defaults() {
        let ctx = Ctx {
            settings: serde_json::json!({
                "energi": true,
                "capprem": {"ping": false, "tebak": true},
                "storeLists": [{"name": "S&K"}, {"name": "Order"}],
                "storeTrxCounter": 7,
            }),
            ..Default::default()
        };
        assert!(ctx.setting_bool("energi", false));
        // Key yang tidak ada dapat default yang diminta caller, bukan `false`
        // diam-diam: pipeline memakai default ENERGI sendiri.
        assert!(ctx.setting_bool("tidakAda", true));
        assert!(!ctx.setting_bool("tidakAda", false));
        assert_eq!(ctx.setting_i64("storeTrxCounter"), Some(7));
        assert_eq!(ctx.setting_list("storeLists").len(), 2);
        assert_eq!(
            ctx.setting_list("storeLists")[0]["name"].as_str(),
            Some("S&K")
        );
        assert_eq!(ctx.setting_bool_at("capprem", "ping"), Some(false));
        assert_eq!(ctx.setting_bool_at("capprem", "tebak"), Some(true));
        assert_eq!(ctx.setting_bool_at("capprem", "nope"), None);
    }

    #[test]
    fn missing_settings_yield_defaults_never_a_panic() {
        // `Ctx::default()` = settings belum pernah ada di store — persis
        // `db.setting("storeLists")` mengembalikan `undefined`.
        let ctx = Ctx::default();
        assert_eq!(ctx.setting("energi"), None);
        assert!(ctx.setting_bool("energi", true));
        assert_eq!(ctx.setting_i64("storeTrxCounter"), None);
        assert!(ctx.setting_list("storeLists").is_empty());
        assert_eq!(ctx.setting_entries("capprem").count(), 0);
        assert_eq!(ctx.setting_bool_at("capprem", "ping"), None);

        // Tipe salah juga tidak boleh panic — plugin JS Mana pun yang
        // menulis string ke key ini akan melihat `undefined`, bukan crash.
        let ctx = Ctx {
            settings: serde_json::json!({"energi": "ya", "storeLists": 5}),
            ..Default::default()
        };
        assert!(!ctx.setting_bool("energi", false), "bukan bool -> default");
        assert!(
            ctx.setting_list("storeLists").is_empty(),
            "bukan array -> kosong"
        );
        assert_eq!(
            ctx.setting_entries("energi").count(),
            0,
            "bukan objek -> kosong"
        );
    }

    #[test]
    fn setting_entries_preserve_key_order_and_dotted_access() {
        let ctx = Ctx {
            settings: serde_json::json!({"capprem": {"z": false, "a": true}}),
            ..Default::default()
        };
        let e: Vec<_> = ctx.setting_entries("capprem").collect();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].0, "z", "urutan key harus sama seperti di JSON");
        assert_eq!(e[1].0, "a");
    }

    #[test]
    fn none_is_default_and_reports_empty_body() {
        let r = Reply::default();
        assert!(r.is_none());
        assert_eq!(r.text_body(), None);
    }

    #[test]
    fn media_variants_expose_a_caption_for_logging() {
        assert_eq!(
            Reply::Image {
                media: None,
                caption: "c".into(),
                mentions: vec![]
            }
            .text_body(),
            Some("c")
        );
        // Sticker tidak punya teks — router tidak boleh reply teks kosong.
        assert_eq!(
            Reply::Sticker {
                media: None,
                opsi: Default::default()
            }
            .text_body(),
            None
        );
    }

    #[test]
    fn media_reply_carries_its_source() {
        let r = Reply::image(MediaSource::url("https://x/y.png"), "halo");
        assert!(r.has_media());
        assert_eq!(
            r.media_source().map(MediaSource::label).as_deref(),
            Some("url")
        );
        assert_eq!(r.media_source().and_then(MediaSource::mimetype), None);

        let with_mime = MediaSource::path("/tmp/a.png").with_mimetype("image/png");
        assert_eq!(with_mime.mimetype(), Some("image/png"));
        assert_eq!(
            Reply::sticker(with_mime)
                .media_source()
                .map(MediaSource::label)
                .as_deref(),
            Some("path")
        );
    }

    #[test]
    fn reply_without_media_reports_no_source() {
        assert!(!Reply::text("x").has_media());
        assert_eq!(Reply::text("x").media_source(), None);
        assert_eq!(Reply::None.media_source(), None);
        // `media: None` tetap variant media — sumbernya yang hilang, dan itu
        // yang harus jadi error di pipeline, bukan `has_media() == false`.
        assert!(
            Reply::Sticker {
                media: None,
                opsi: Default::default()
            }
            .has_media()
        );
        assert_eq!(
            Reply::Sticker {
                media: None,
                opsi: Default::default()
            }
            .media_source(),
            None
        );
    }

    #[test]
    fn media_source_label_hides_url_and_path() {
        assert_eq!(MediaSource::bytes(vec![1, 2, 3]).label(), "bytes(3)");
        assert_eq!(MediaSource::url("https://h/token123").label(), "url");
        assert_eq!(MediaSource::path("/home/user/a.png").label(), "path");
    }

    #[test]
    fn media_survives_the_reaction_wrapper() {
        let wrapped = Reply::image(MediaSource::bytes(vec![9]), "cap").with_reaction("✅");
        assert!(wrapped.has_media());
        assert_eq!(
            wrapped.media_source().map(MediaSource::label).as_deref(),
            Some("bytes(1)")
        );
        // Reaksi tanpa balasan tetap bukan media.
        assert!(!Reply::None.with_reaction("✅").has_media());
    }

    fn participant(jid: &str, admin: bool, owner: bool) -> Participant {
        Participant {
            jid: jid.into(),
            is_admin: admin,
            is_owner: owner,
            data: Default::default(),
        }
    }

    #[test]
    fn roster_separates_owner_from_admin() {
        let r = GroupRoster {
            participants: vec![
                participant("1@s.whatsapp.net", true, true),
                participant("2@s.whatsapp.net", true, false),
                participant("3@s.whatsapp.net", false, false),
            ],
            is_bot_admin: true,
        };
        assert_eq!(r.admins().count(), 2, "superadmin ikut terhitung admin");
        assert_eq!(r.owners().count(), 1);
        assert_eq!(r.member_jids().len(), 3);
        assert!(r.is_admin("2@s.whatsapp.net"));
        assert!(r.is_admin("1@s.whatsapp.net"));
        assert!(!r.is_admin("3@s.whatsapp.net"));
        assert!(r.is_bot_admin);
        assert!(!r.is_empty());
    }

    #[test]
    fn default_roster_is_empty_not_a_claim_of_no_members() {
        let r = GroupRoster::default();
        assert!(r.is_empty());
        assert!(!r.is_bot_admin);
        assert_eq!(r.member_jids(), Vec::<String>::new());
    }

    #[test]
    fn stored_state_is_read_by_dotted_path() {
        let ctx = Ctx {
            user_data: serde_json::json!({"rpg": {"stamina": 30, "bank": 0}, "koin": 5}),
            group_data: serde_json::json!({"game": false, "members": ["a", "b"]}),
            ..Default::default()
        };
        assert_eq!(
            ctx.user_field("rpg.stamina").and_then(|v| v.as_i64()),
            Some(30)
        );
        assert_eq!(ctx.user_field("rpg.bank").and_then(|v| v.as_i64()), Some(0));
        assert_eq!(ctx.user_field("koin").and_then(|v| v.as_i64()), Some(5));
        assert_eq!(
            ctx.group_field("game").and_then(|v| v.as_bool()),
            Some(false)
        );
        assert_eq!(ctx.group_list("members").len(), 2);
        assert_eq!(ctx.user_field("rpg.hp"), None);
        assert_eq!(ctx.user_field(""), None, "segmen kosong harus ditolak");
        assert_eq!(ctx.user_field("rpg."), None);
        assert_eq!(ctx.user_field("rpg.stamina.x"), None);
    }

    #[test]
    fn missing_stored_state_yields_empty_reads_not_a_panic() {
        // `Default` = `Value::Null`, sama seperti user/grup yang belum pernah
        // ada di store.
        let ctx = Ctx::default();
        assert_eq!(ctx.user_field("rpg.stamina"), None);
        assert_eq!(ctx.group_field("game"), None);
        assert!(ctx.user_list("access").is_empty());
        assert!(ctx.group_list("members").is_empty());
        // Tidak ada state, tapi roster tetap bisa dipakai kalau diisi manual.
        let ctx = Ctx {
            roster: GroupRoster {
                participants: vec![participant("1@s.whatsapp.net", false, false)],
                is_bot_admin: false,
            },
            ..Default::default()
        };
        assert_eq!(
            ctx.roster.member_jids(),
            vec!["1@s.whatsapp.net".to_string()]
        );
        assert_eq!(ctx.user_field("koin"), None);
    }

    #[test]
    fn mention_prefers_the_phone_number_over_the_lid() {
        let pid = Participant {
            jid: "247957890850846@lid".into(),
            is_admin: true,
            is_owner: false,
            data: serde_json::json!({"_pn": "628111@s.whatsapp.net", "_name": "Budi"}),
        };
        let r = GroupRoster {
            participants: vec![pid, participant("628999@s.whatsapp.net", false, false)],
            is_bot_admin: true,
        };
        assert_eq!(
            r.mention_jid("247957890850846@lid"),
            "628111@s.whatsapp.net"
        );
        assert_eq!(
            r.mention_jid("247957890850846:3@lid"),
            "628111@s.whatsapp.net"
        );
        assert_eq!(
            r.mention_jid("628111@s.whatsapp.net"),
            "628111@s.whatsapp.net",
            "PN yang dikenal roster tetap PN"
        );
        assert_eq!(
            r.mention_jid("628777@s.whatsapp.net"),
            "628777@s.whatsapp.net"
        );
        assert!(r.is_admin("247957890850846@lid"));
        assert!(r.is_admin("628111@s.whatsapp.net"));
        assert_eq!(
            r.find("628111@s.whatsapp.net").and_then(Participant::name),
            Some("Budi")
        );
        assert_eq!(
            r.find("628999@s.whatsapp.net").and_then(Participant::name),
            None,
            "tanpa nama di metadata/store"
        );
    }

    #[test]
    fn masked_display_name_is_not_shown() {
        let p = Participant {
            jid: "247957890850846@lid".into(),
            data: serde_json::json!({ "_name": "+62\u{2022}\u{2022}\u{2022}79" }),
            ..Default::default()
        };
        assert_eq!(p.name(), None);
    }

    #[test]
    fn ctx_mention_and_name_follow_the_roster() {
        let ctx = Ctx {
            sender: "247957890850846@lid".into(),
            push_name: "Budi".into(),
            roster: GroupRoster {
                participants: vec![Participant {
                    jid: "247957890850846@lid".into(),
                    data: serde_json::json!({ "_pn": "628111@s.whatsapp.net" }),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(ctx.mention_of(&ctx.sender), "628111@s.whatsapp.net");
        assert_eq!(ctx.name_of(&ctx.sender), Some("Budi".to_string()));
        assert_eq!(ctx.name_of("628999@s.whatsapp.net"), None);
    }

    #[test]
    fn mention_or_sender_falls_back_to_sender() {
        let mut ctx = Ctx {
            sender: "628999@s.whatsapp.net".into(),
            ..Default::default()
        };
        assert_eq!(ctx.mention_or_sender(), "628999@s.whatsapp.net");
        ctx.mentioned = vec!["628111@s.whatsapp.net".into()];
        assert_eq!(ctx.mention_or_sender(), "628111@s.whatsapp.net");
    }

    #[test]
    fn sender_number_strips_the_server() {
        let ctx = Ctx {
            sender: "628123456789:5@s.whatsapp.net".into(),
            ..Default::default()
        };
        assert_eq!(ctx.sender_number(), "628123456789:5");
    }

    /// Klien lama: cuma menimpa empat method asli, seperti ratusan stub test
    /// plugin yang sudah ada. `call` bawaan harus tetap merutekan ke sana.
    #[derive(Debug, Default)]
    struct KlienLama {
        jejak: std::sync::Mutex<Vec<String>>,
    }

    impl KlienLama {
        fn catat(&self, s: String) -> Result<HttpResponse, HttpError> {
            self.jejak.lock().unwrap().push(s);
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from("{}".as_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    impl HttpGet for KlienLama {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.catat(format!("get:{url}"))
        }
        fn post_json(&self, url: &str, body: &Value) -> Result<HttpResponse, HttpError> {
            self.catat(format!("post_json:{url}:{body}"))
        }
        fn post_form(&self, url: &str, form: &str) -> Result<HttpResponse, HttpError> {
            self.catat(format!("post_form:{url}:{form}"))
        }
        fn post_multipart(
            &self,
            url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            self.catat(format!("post_multipart:{url}"))
        }
    }

    #[test]
    fn call_bawaan_merute_ke_method_lama() {
        let klien = KlienLama::default();
        klien.call(&HttpCall::get("https://x/a")).unwrap();
        klien
            .call(&HttpCall::post("https://x/b").form("a=1"))
            .unwrap();
        klien
            .call(&HttpCall::post("https://x/c").json(&serde_json::json!({"k": 1})))
            .unwrap();
        let jejak = klien.jejak.lock().unwrap().clone();
        assert_eq!(
            jejak,
            vec![
                "get:https://x/a",
                "post_form:https://x/b:a=1",
                "post_json:https://x/c:{\"k\":1}",
            ]
        );
    }

    #[test]
    fn call_bawaan_menolak_metode_yang_tidak_bisa_dirutekan() {
        let klien = KlienLama::default();
        let err = klien
            .call(&HttpCall::new(HttpMethod::Delete, "https://x/d"))
            .unwrap_err();
        assert!(err.message.contains("DELETE"), "{}", err.message);
    }

    #[test]
    fn header_dengan_nama_sama_diganti_bukan_ditumpuk() {
        let call = HttpCall::get("https://x")
            .header("Referer", "lama")
            .header("referer", "baru");
        assert_eq!(
            call.headers,
            vec![("referer".to_string(), "baru".to_string())]
        );
    }
    #[test]
    fn sequence_kirim_berurutan_dan_teks_pertama_yang_punya_teks() {
        let r = Reply::sequence_text(["satu", "dua", "tiga"]);
        assert!(!r.is_none());
        assert_eq!(r.text_body(), Some("satu"));
        let Reply::Sequence(list) = &r else {
            panic!("harus Sequence, dapat {r:?}");
        };
        assert_eq!(list.len(), 3);
    }

    #[test]
    fn sequence_kosong_diratakan_jadi_none() {
        assert_eq!(Reply::sequence(Vec::new()), Reply::None);
        assert_eq!(Reply::sequence_text(Vec::<String>::new()), Reply::None);
        // Elemen yang semuanya diam juga dianggap tidak membalas.
        let campur = Reply::sequence(vec![Reply::None, Reply::None]);
        assert_eq!(campur, Reply::None);
    }

    #[test]
    fn sequence_dengan_media_terdeteksi_punya_media() {
        let tanpa = Reply::sequence_text(["a"]);
        assert!(!tanpa.has_media());
        let dengan = Reply::sequence(vec![
            Reply::text("foto dulu"),
            Reply::image(
                MediaSource::Url {
                    url: "https://a/b.jpg".into(),
                    mimetype: None,
                },
                "",
            ),
        ]);
        assert!(dengan.has_media());
        // Sumbernya per elemen, bukan di tingkat sequence.
        assert!(dengan.media_source().is_none());
    }

    #[test]
    fn sequence_membungkus_mutasi_dan_reaksi_seperti_varian_lain() {
        let r = Reply::sequence_text(["a"]).mutating(vec![]);
        assert_eq!(r.text_body(), Some("a"));
        let isi = Reply::sequence(vec![Reply::None]).with_reaction("OK");
        assert_eq!(isi.mutations().len(), 0);
    }

    #[test]
    fn reaction_sendiri_tanpa_balasan_ikut_sequence() {
        // `Reply::reaction` berdiri sendiri dan tidak membawa balasan lain,
        // jadi urutan reaksi → isi → reaksi bisa disusun dari satu sequence.
        let r = Reply::reaction("✅");
        assert!(matches!(&r, Reply::Reaction { reply, .. } if reply.is_none()));
        assert!(!r.is_none(), "reaksi tetap sesuatu yang perlu dikirim");
        assert_eq!(r.text_body(), None, "reaksi tanpa balasan tidak punya teks");

        // Reaksi pembuka dan penutup bisa hidup di satu sequence.
        let seq = Reply::sequence(vec![
            Reply::reaction("🕕"),
            Reply::text("isi"),
            Reply::reaction("✅"),
        ]);
        let Reply::Sequence(list) = &seq else {
            panic!("harus Sequence");
        };
        assert_eq!(list.len(), 3);
        assert_eq!(seq.text_body(), Some("isi"));
    }

    #[test]
    fn contacts_membawa_nama_dan_vcard_apa_adanya() {
        // Satu vCard = satu kontak; nama tampilan diteruskan ke wire.
        let satu = Reply::Contacts {
            display_name: "Oktz".into(),
            contacts: vec!["BEGIN:VCARD\nVERSION:3.0\nFN:Oktz\nEND:VCARD".into()],
        };
        assert_eq!(
            satu.text_body(),
            None,
            "kartu kontak tidak punya teks polos untuk router"
        );
        let banyak = Reply::Contacts {
            display_name: "Ini adalah owner kami".into(),
            contacts: vec!["BEGIN:VCARD".into(), "BEGIN:VCARD".into()],
        };
        let Reply::Contacts {
            display_name,
            contacts,
        } = &banyak
        else {
            panic!("harus Contacts");
        };
        assert_eq!(display_name, "Ini adalah owner kami");
        assert_eq!(contacts.len(), 2);
        // VCard tidak diturunkan di sini — plugin yang merakit bentuk JS-nya.
        assert!(contacts.iter().all(|v| v.starts_with("BEGIN:VCARD")));
    }

    #[test]
    fn previous_quote_membedakan_kiriman_bot_dari_pemicu() {
        let prev = Reply::TextQuotedPrevious {
            text: "terima kasih".into(),
        };
        assert_eq!(prev.text_body(), Some("terima kasih"));
        assert!(!prev.is_none());
        // Bukan kutipan pemicu: `TextQuoted` mengutip `m`, ini mengutip
        // kiriman bot sendiri.
        assert_ne!(
            prev,
            Reply::TextQuoted {
                text: "terima kasih".into(),
                mentions: Vec::new(),
            }
        );
    }

    #[test]
    fn store_counts_default_nol_bukan_tebakan() {
        // Tanpa pipeline (test plugin langsung), jumlah store harus 0 —
        // bukan `user_data.is_object() as usize` yang melaporkan 1.
        assert_eq!(Ctx::default().store_users, 0);
        assert_eq!(Ctx::default().store_premium, 0);
        assert_eq!(Ctx::default().store_groups, 0);
    }
}

/// Satu tombol native-flow — `interactiveButtons[]` JS apa adanya.
///
/// `name` adalah nama aksi WA (`cta_copy`, `quick_reply`, `single_select`,
/// `cta_url`, ...) dan `params` objek yang jadi `buttonParamsJson`. Bentuk
/// params sudah ditentukan WA, jadi plugin yang mengirimkannya mentah —
/// pipeline hanya memetakan `name`, bukan menafsir isi params.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractiveButton {
    pub name: String,
    pub params: Value,
}

impl InteractiveButton {
    pub fn new(name: impl Into<String>, params: Value) -> Self {
        Self {
            name: name.into(),
            params,
        }
    }

    /// `{ name: "cta_copy", buttonParamsJson: JSON.stringify({display_text, id, copy_code}) }`.
    pub fn copy(
        display_text: impl Into<String>,
        id: impl Into<String>,
        copy_code: impl Into<String>,
    ) -> Self {
        Self::new(
            "cta_copy",
            serde_json::json!({
                "display_text": display_text.into(),
                "id": id.into(),
                "copy_code": copy_code.into(),
            }),
        )
    }

    /// `{ name: "quick_reply", buttonParamsJson: JSON.stringify({display_text, id}) }`.
    ///
    /// `id` adalah PERINTAH yang dijalankan saat tombol ditekan — jadi di sini
    /// harus sudah berisi prefix, misalnya `.menucat tools`
    /// (`plugins/main/menu.js:620-624`).
    pub fn quick_reply(display_text: impl Into<String>, id: impl Into<String>) -> Self {
        Self::new(
            "quick_reply",
            serde_json::json!({ "display_text": display_text.into(), "id": id.into() }),
        )
    }

    /// `{ name: "cta_url", buttonParamsJson: JSON.stringify({display_text, url}) }`.
    pub fn url(display_text: impl Into<String>, url: impl Into<String>) -> Self {
        Self::new(
            "cta_url",
            serde_json::json!({ "display_text": display_text.into(), "url": url.into() }),
        )
    }

    /// `cta_url` dengan `merchant_url` — bentuk yang dipakai tombol "Owner"
    /// (`plugins/main/menu.js:510-516`).
    pub fn url_merchant(
        display_text: impl Into<String>,
        url: impl Into<String>,
        merchant_url: impl Into<String>,
    ) -> Self {
        Self::new(
            "cta_url",
            serde_json::json!({
                "display_text": display_text.into(),
                "url": url.into(),
                "merchant_url": merchant_url.into(),
            }),
        )
    }

    /// `{ name: "single_select", buttonParamsJson: JSON.stringify(list) }`.
    pub fn select(list: &CardList) -> Self {
        Self::new(
            "single_select",
            serde_json::to_value(list).unwrap_or(Value::Null),
        )
    }

    /// Tombol dengan nama aksi dan params kosong — dipakai `inapp_signup`
    /// (`serialize.js:1189-1194`) dan slot kosong pada varian menu 5/6
    /// (`plugins/main/menu.js:924-927`).
    pub fn empty(name: impl Into<String>) -> Self {
        Self::new(name, Value::String(String::new()))
    }
}

/// Satu baris di dalam `single_select` — `buttonParamsJson.sections[].rows[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CardRow {
    pub title: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl CardRow {
    pub fn new(title: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            id: id.into(),
            header: None,
            description: None,
        }
    }

    pub fn description(mut self, d: impl Into<String>) -> Self {
        self.description = Some(d.into());
        self
    }

    pub fn header(mut self, h: impl Into<String>) -> Self {
        self.header = Some(h.into());
        self
    }
}

/// Satu section di dalam `single_select`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CardSection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight_label: Option<String>,
    pub rows: Vec<CardRow>,
}

impl CardSection {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: Some(title.into()),
            ..Default::default()
        }
    }

    pub fn highlight_label(mut self, h: impl Into<String>) -> Self {
        self.highlight_label = Some(h.into());
        self
    }

    pub fn row(mut self, r: CardRow) -> Self {
        self.rows.push(r);
        self
    }

    pub fn rows(mut self, it: impl IntoIterator<Item = CardRow>) -> Self {
        self.rows.extend(it);
        self
    }
}

/// Isi `buttonParamsJson` untuk `single_select` — `builder.js:607-633`.
///
/// `icon` adalah penanda gaya tombol yang WhatsApp baca: `"DEFAULT"` atau
/// `"REVIEW"` (`plugins/main/menu.js:413, 442, 627, 715`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CardList {
    pub title: String,
    pub sections: Vec<CardSection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

impl CardList {
    pub fn new(title: impl Into<String>, sections: impl IntoIterator<Item = CardSection>) -> Self {
        Self {
            title: title.into(),
            sections: sections.into_iter().collect(),
            icon: None,
        }
    }

    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

/// Media header kartu interaktif.
///
/// `header` pada `interactiveMessage` bisa berisi gambar, video, atau lokasi
/// (`plugins/main/menu.js:473-478` gambar, `:722-727` video, `:1013-1022`
/// lokasi). Gambar dan video harus ter-upload ke CDN dulu seperti media biasa;
/// lokasi tidak perlu.
#[derive(Debug, Clone, PartialEq)]
pub enum CardMedia {
    Image { source: MediaSource },
    Video { source: MediaSource },
    Location(CardLocation),
}

/// `locationMessage` pada header kartu.
///
/// Koordinat `f64` karena proto-nya `double` — makanya tipe ini (dan yang
/// memegangnya) tidak bisa `Eq`.
#[derive(Debug, Clone, PartialEq)]
pub struct CardLocation {
    pub latitude: f64,
    pub longitude: f64,
    pub name: String,
    pub address: Option<String>,
    pub thumbnail: Option<Vec<u8>>,
}

/// Header kartu interaktif.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CardHeader {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub media: Option<CardMedia>,
    /// `gifPlayback` untuk header video. `false` = video biasa.
    pub gif_playback: bool,
}

impl CardHeader {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn title(mut self, t: impl Into<String>) -> Self {
        self.title = Some(t.into());
        self
    }

    pub fn subtitle(mut self, s: impl Into<String>) -> Self {
        self.subtitle = Some(s.into());
        self
    }

    pub fn image(mut self, source: MediaSource) -> Self {
        self.media = Some(CardMedia::Image { source });
        self
    }

    pub fn video(mut self, source: MediaSource) -> Self {
        self.media = Some(CardMedia::Video { source });
        self.gif_playback = false;
        self
    }

    /// Header video dengan `gifPlayback: true` — varian menu JS
    /// (`allmenu.js:319`, `menu.js:695,857`, `menucat.js:317,505`).
    pub fn video_gif(mut self, source: MediaSource) -> Self {
        self.media = Some(CardMedia::Video { source });
        self.gif_playback = true;
        self
    }

    pub fn location(mut self, loc: CardLocation) -> Self {
        self.media = Some(CardMedia::Location(loc));
        self
    }
}

/// Info surat berita untuk `forwardedNewsletterMessageInfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsletterInfo {
    pub jid: String,
    pub name: String,
    pub server_message_id: i64,
}

/// Pesan yang dirujuk kartu lewat `contextInfo.quotedMessage`.
///
/// Di JS ini `quoted` pada `generateWAMessageFromContent` — dan karena
/// `normalizeMessageContent` membuka wrapper `viewOnceMessage`, hasilnya
/// mendarat di `interactiveMessage.contextInfo.quotedMessage`, bukan di
/// `contextInfo` pesan luar (`onigis/lib/Utils/messages.js:558-610`).
#[derive(Debug, Clone, PartialEq)]
pub enum CardQuote {
    /// `contactMessage` — kartu "Yth. ..." (`plugins/main/menu.js:314-316`).
    Contact { display_name: String, vcard: String },
    /// `locationMessage` — kartu cuaca (`plugins/main/menu.js:652-662`).
    Location {
        latitude: f64,
        longitude: f64,
        name: String,
        thumbnail: Option<Vec<u8>>,
    },
    /// `videoMessage` — video palsu tanpa upload (`plugins/main/menu.js:678-692`).
    Video {
        caption: String,
        seconds: u32,
        mimetype: String,
        thumbnail: Option<Vec<u8>>,
        file_length: u64,
    },
    /// `stickerMessage` — stiker palsu; gambarnya tetap perlu di-upload
    /// (`plugins/main/menu.js:1151-1163`).
    Sticker { source: MediaSource },
    /// `conversation` — teks biasa (`plugins/main/menucat.js:262-264`).
    Text(String),
}

/// `contextInfo` kartu interaktif.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CardContext {
    pub mentioned: Vec<String>,
    pub is_forwarded: bool,
    pub forwarding_score: i64,
    pub forwarded_newsletter: Option<NewsletterInfo>,
    /// `participant` — siapa pemilik pesan yang dirujuk.
    pub participant: Option<String>,
    /// `stanzaId` — id pesan yang dirujuk.
    pub stanza_id: Option<String>,
    /// `remoteJid` — asal pesan yang dirujuk (dibutuhkan untuk grup).
    pub remote_jid: Option<String>,
    /// `quotedMessage` — pesan yang dirujuk.
    pub quote: Option<Box<CardQuote>>,
    /// `true` = kutip pesan yang memicu perintah ini, bukan pesan palsu.
    ///
    /// Di JS ini `quoted: m` pada `generateWAMessageFromContent`
    /// (`plugins/main/menu.js:1074` varian 6, `plugins/main/sc.js:63`).
    /// Berbeda dengan `quote` yang eksplisit: kalau ini aktif, pipeline yang
    /// mengisi `quotedMessage` dari pemicunya.
    pub quote_trigger: bool,
    /// `true` = kutip `orderMessage` akun resmi WhatsApp.
    pub quote_order: bool,
}

impl CardContext {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mention(mut self, jid: impl Into<String>) -> Self {
        self.mentioned.push(jid.into());
        self
    }

    pub fn forwarded(mut self, score: i64) -> Self {
        self.is_forwarded = true;
        self.forwarding_score = score;
        self
    }

    pub fn newsletter(mut self, jid: impl Into<String>, name: impl Into<String>) -> Self {
        self.forwarded_newsletter = Some(NewsletterInfo {
            jid: jid.into(),
            name: name.into(),
            server_message_id: 127,
        });
        self
    }

    pub fn quote(mut self, quote: CardQuote) -> Self {
        self.quote = Some(Box::new(quote));
        self
    }

    /// Kutip pesan yang memicu perintah — `quoted: m` di JS.
    pub fn quote_trigger(mut self) -> Self {
        self.quote_trigger = true;
        self
    }

    /// Kutip `orderMessage` akun resmi WhatsApp.
    pub fn quote_order(mut self) -> Self {
        self.quote_order = true;
        self
    }
}

#[cfg(test)]
mod i18n_tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn lang_prefers_group_then_config_then_default() {
        let mut c = Ctx::default();
        assert_eq!(c.lang(), "id");
        let mut cfg = (*c.config).clone();
        cfg.lang = "en".into();
        c.config = Arc::new(cfg);
        assert_eq!(c.lang(), "en");
        c.group_data = serde_json::json!({"lang": "id"});
        assert_eq!(c.lang(), "id");
        c.group_data = serde_json::json!({"lang": null});
        assert_eq!(c.lang(), "en");
    }

    #[test]
    fn unknown_group_lang_falls_back_to_config() {
        let mut c = Ctx::default();
        let mut cfg = (*c.config).clone();
        cfg.lang = "en".into();
        c.config = Arc::new(cfg);
        c.group_data = serde_json::json!({"lang": "zz"});
        assert_eq!(c.lang(), "en");
    }

    #[test]
    fn tr_returns_catalog_text_without_copying_the_string() {
        let mut c = Ctx::default();
        let mut cfg = (*c.config).clone();
        cfg.lang = "en".into();
        c.config = Arc::new(cfg);
        let a = c.tr(oktz_core::i18n::keys::SYS_OWNER_ONLY);
        let b = c.tr(oktz_core::i18n::keys::SYS_OWNER_ONLY);
        assert!(Arc::ptr_eq(&a, &b), "lookup tidak boleh menyalin teks");
        assert!(a.contains("Owner Only"));
    }

    #[test]
    fn current_lang_scope_affects_i18n_tr() {
        let en = enter_lang("en");
        assert!(i18n_tr("sys.owner_only").contains("Owner Only"));
        let out = i18n_tr_fill(
            "sys.lang_status",
            &[("code", "en"), ("available", "id, en")],
        );
        assert!(out.contains("Current language"), "{out}");
        drop(en);
        assert!(i18n_tr("plugins.common.data_unavailable").contains("tidak"));
    }

    #[test]
    fn tr_fill_substitutes_placeholders() {
        let c = Ctx::default();
        let out = c.tr_fill(
            "sys.lang_status",
            &[("code", "id"), ("available", "id, en")],
        );
        assert!(out.contains("id"));
        assert!(out.contains("id, en"));
    }

    #[test]
    fn tr_accepts_non_static_key() {
        let c = Ctx::default();
        let key = String::from("sys.lang_status");
        assert!(!c.tr(&key).is_empty());
    }

    #[test]
    fn meta_tr_returns_translated_en_or_falls_back_to_compile_time_meta() {
        let mut c = Ctx::default();
        let mut m = PluginMeta {
            name: "menu".into(),
            description: "Teks ID".into(),
            ..PluginMeta::default()
        };
        assert_eq!(c.meta_description(&m).as_ref(), "Teks ID");

        c.group_data = serde_json::json!({"lang": "en"});
        assert_ne!(c.meta_description(&m).as_ref(), "Teks ID");

        m.name = "__nonexistent_plugin__".into();
        assert_eq!(c.meta_description(&m).as_ref(), "Teks ID");
    }

    #[test]
    fn meta_tr_borrows_compile_time_text_for_default_lang() {
        let c = Ctx::default();
        let m = PluginMeta {
            name: "menu".into(),
            description: "Deskripsi".into(),
            usage: "Pemakaian".into(),
            example: "Contoh".into(),
            ..PluginMeta::default()
        };
        assert!(matches!(
            c.meta_description(&m),
            std::borrow::Cow::Borrowed(_)
        ));
        assert!(matches!(c.meta_usage(&m), std::borrow::Cow::Borrowed(_)));
        assert!(matches!(c.meta_example(&m), std::borrow::Cow::Borrowed(_)));
    }
}
