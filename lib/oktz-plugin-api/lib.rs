pub mod meta;
pub mod mutation;
pub mod registry;
pub mod store;
mod ureq_http;

pub use store::{LeaderboardRow, LeaderboardSnapshot, StoreView};

pub use meta::PluginMeta;
pub use oktz_plugin_macros::{answer_handler, plugin};
pub use ureq_http::{UreqHttp, agent_publik};

// Model kartu interaktif (native flow). Ada di plugin-api, bukan di
// `oktz-wa`, supaya plugin bisa menyusun kartu tanpa dependensi ke crate
// yang memegang protokol WA.
pub mod kartu;
pub use kartu::{AksiTombol, Bagian, Baris, Daftar, Kartu, KartuHeader, Tombol};

// Tabel AI (WA `richResponseMessage`).
pub mod tabel;
pub use tabel::Tabel;

// Balasan rich: V2, list, AI rich, prepared rich, rich media. Wire contract
// berbeda, jadi modelnya berdiri sendiri di sini.
pub mod rich;
pub use rich::{
    AiSubMessage, PreparedRich, RichAi, RichList, RichMedia, RichMediaItem, RichMediaKind, RichV2,
};

// Ekstraksi inline entity (link/sitasi/LaTeX) dan tokenisasi kode untuk
// builder kartu AI.
pub mod airich;
pub use airich::{Flag, HasilEkstrak, Highlight, KodeToken, extract_ie, tokenize_kode};

// Kontrak operasi WhatsApp (cek nomor, foto profil, operasi grup).
// Implementasinya di crate `oktz-wa`.
pub mod sock;
pub use sock::{
    AdaWhatsapp, AksiPeserta, HasilTargetGrup, Saluran, Sock, SockError, SockMati, TargetGrup,
};

// Kontrak manajemen jadibot untuk plugin. Implementasi nyata ada di
// `oktz-wa`, default-nya [`JadibotMati`] yang menolak.
pub mod jadibot;
pub use jadibot::{InfoJadibot, JadibotControl, JadibotMati};

pub mod process;
pub use process::{ProcessAction, ProcessControl, ProcessUnavailable};

// API berkas, ffmpeg, gambar, kanvas, dan stiker untuk plugin.
pub mod berkas;
pub mod ffmpeg;
pub mod gambar;
pub mod kanvas;
pub use kanvas::Kanvas;
pub mod typography;
pub use typography::{
    TypographyOptions, TypographyRenderer, render_typography, render_typography_rgba,
    typography_queue_length,
};
pub mod typography_jj;
pub use typography_jj::{JjOptions, JjRenderer, create_jj_renderer, render_jj, render_jj_rgba};
pub mod sticker;
pub use sticker::{
    EXIF_EMOJIS, OpsiS, STICKER_WEBP_VF, StickerOpsi, buat_kunci_media, gambar_ke_stiker_webp,
    nama_unik, opsi_s, tempel_metadata_stiker, tulis_berkas_sementara, video_ke_stiker_webp,
    video_ke_stiker_webp_durasi, video_ke_stiker_webp_filter,
};

// Plugin butuh menyusun `Runtime` sendiri di test (untuk menguji jalur
// config terisi), jadi tipe yang dibaca `Ctx::config()` harus bisa diakses
// tanpa menambah dependensi baru per crate plugin.
pub use mutation::{RpgStat, Scalar, UserFlag, UserSettingKey};
pub use oktz_core::config;
pub use registry::{
    AlbumMedia, AnswerHandlerFn, Ctx, GroupRoster, HandlerFn, HttpBody, HttpCall, HttpError,
    HttpGet, HttpMethod, HttpResponse, IncomingKind, IncomingMedia, MediaError, MediaFetch,
    MediaOrigin, MediaSource, MultipartPart, Mutation, NoHttp, NoMediaFetch, Participant,
    PluginEntry, QuotedKind, QuotedMessage, Reply, SessionStore, all_answer_handlers, all_plugins,
    count, find, find_arc, new_session_store, pilih_album_media, run_answer_handlers,
};

pub mod brat;
pub use brat::{
    BRAT_ANIM_FPS, BRAT_PROGRESIF_DURASI, BRAT_PROGRESIF_DURASI_AKHIR, BRAT_PROGRESIF_FPS,
    BratAnimasi, BratProgresif, BratTema, is_blank, render_brat, render_frame_raw,
};
