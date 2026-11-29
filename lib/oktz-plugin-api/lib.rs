pub mod meta;
pub mod registry;
pub mod store;
mod ureq_http;

pub use store::StoreView;

pub use meta::PluginMeta;
pub use oktz_plugin_macros::{answer_handler, plugin};
pub use ureq_http::UreqHttp;

// Model kartu interaktif (native flow). Ada di plugin-api, bukan di
// `oktz-wa`, supaya plugin bisa menyusun kartu tanpa dependensi ke crate
// yang memegang protokol WA.
pub mod kartu;
pub use kartu::{AksiTombol, Bagian, Baris, Daftar, Kartu, KartuHeader, Tombol};

// Tabel AI (WA `richResponseMessage`) — padanan `sock.sendTable` JS.
pub mod tabel;
pub use tabel::Tabel;

// Balasan rich: V2, list, AI rich, prepared rich. Empat wire contract yang
// BERBEDA di JS, jadi empat model yang berdiri sendiri di sini.
pub mod rich;
pub use rich::{AiSubMessage, PreparedRich, RichAi, RichList, RichV2};

// Port `extractIE` (builder.js) — inline entity link/sitasi/LaTeX untuk
// builder kartu AI.
pub mod airich;
pub use airich::{Flag, HasilEkstrak, Highlight, KodeToken, extract_ie, tokenize_kode};

// `sock` JS (cek nomor, foto profil, operasi grup). Kontraknya di sini,
// implementasinya di crate `oktz-wa`.
pub mod sock;
pub use sock::{AdaWhatsapp, AksiPeserta, Sock, SockError, SockMati};

// Padanan `fs` dan ffmpeg Node untuk plugin yang menulis berkas atau
// memotong media.
pub mod berkas;
pub mod ffmpeg;
pub mod gambar;
pub mod kanvas;
pub use kanvas::Kanvas;
pub mod sticker;
pub use sticker::{
    EXIF_EMOJIS, OpsiS, STICKER_WEBP_VF, StickerOpsi, buat_kunci_media, gambar_ke_stiker_webp,
    nama_unik, opsi_s, tempel_metadata_stiker, tulis_berkas_sementara, video_ke_stiker_webp,
    video_ke_stiker_webp_durasi, video_ke_stiker_webp_filter,
};

// Plugin butuh menyusun `Runtime` sendiri di test (untuk menguji jalur
// config terisi), jadi tipe yang dibaca `Ctx::config()` harus bisa diakses
// tanpa menambah dependensi baru per crate plugin.
pub use oktz_core::config;
pub use registry::{
    AlbumMedia, AnswerHandlerFn, Ctx, HandlerFn, HttpBody, HttpCall, HttpError, HttpGet,
    HttpMethod, HttpResponse, IncomingKind, IncomingMedia, MediaError, MediaFetch, MediaOrigin,
    MediaSource, MultipartPart, Mutation, NoHttp, NoMediaFetch, Participant, PluginEntry,
    QuotedKind, QuotedMessage, Reply, SessionStore, all_answer_handlers, all_plugins, count, find,
    new_session_store, pilih_album_media, run_answer_handlers,
};

pub mod brat;
pub use brat::{
    BRAT_ANIM_FPS, BRAT_PROGRESIF_DURASI, BRAT_PROGRESIF_DURASI_AKHIR, BRAT_PROGRESIF_FPS,
    BratAnimasi, BratProgresif, BratTema, is_blank, render_brat, render_frame_raw,
};
