//! Pipeline live: pesan inbound → `oktz_router::Router` → balasan ke WhatsApp.
//!
//! File ini facade dan definisi [`Pipeline`] + [`Outcome`]; implementasi
//! dipecah per tanggung jawab di submodul `pipeline/`:
//! `jid`, `store`, `replay`, `rate_limit`, `sender`, `media`, `error`, `reply`,
//! `message`, `roster`, `plugin_ctx`, `identity`, `delivery`, `process`,
//! `events`, `exp`, dan `group_runtime`.
//!
//! - `DenyMode` tidak membawa payload, jadi pesan AFK/`onlyThisGroup` tidak
//!   bisa menginterpolasi `botAfk.reason`/durasi/`onlyThisGroup.link`. Yang
//!   dikirim adalah kalimat yang benar tanpa data yang dikarang.
//! - Kuota auto-work tidak dibakar per-pesan. `Reply` tidak punya field yang
//!   menandai konsumsi itu — membakarnya di sini akan menguras kuota untuk
//!   command biasa. Gate-nya tetap tersedia lewat [`Pipeline::allow_auto_work`].
//!
//! Media: `Reply::Image` / `Sticker` / `Video` / `Audio` / `Document` membawa
//! [`MediaSource`]. Tidak ada "kirim dari URL" di whatsapp-rust — `Client::upload`
//! (`whatsapp-rust/src/upload.rs:409`) hanya menerima `Vec<u8>`, jadi
//! `Url`/`Path` di-resolve ke byte dulu (`media::load_media`) sebelum upload.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Instant;

use crate::grup_event::{self, AksiGrup, UpdateGrup};
use crate::pesan_grup::{self, KonteksPesan};
use crate::reply_variant;
use crate::ui;
use oktz_plugin_api::berkas::Berkas;
use oktz_plugin_api::registry::{GroupRoster, HttpGet, MediaSource, Mutation, Participant};
use oktz_plugin_api::{AlbumMedia, Ctx, PluginEntry, Reply};
use oktz_plugin_api::{NoHttp, QuotedKind, QuotedMessage, SessionStore, new_session_store};
use oktz_plugin_api::{Sock, SockMati};
use oktz_router::gates::{
    AutoWorkDecision, AutoWorkSettings, EnergiDecision, EnergiSettings, EnergyTxn, UNLIMITED,
    charge_energi, resolve_energi_enabled,
};
use oktz_router::group::{self, GateEnv, GroupCaller};
use oktz_router::serialize::{MessageKind, MessageParams, get_message_body, resolve_message_type};
use oktz_router::{
    AccessGrant, Caller, Decision, DenyMode, GroupOverrides, GroupState, ModeSettings,
    PLUGIN_GAGAL, ParseOptions, RateLimiter, Router, RouterContext, UserState, consume_auto_work,
    is_spamming, parse_command,
};
use oktz_store::json_store::JsonStore;
use serde_json::Value;
use whatsapp_rust::GroupMetadata;
use whatsapp_rust::GroupParticipant;
use whatsapp_rust::MessageId;
use whatsapp_rust::RevokeType;
use whatsapp_rust::media::{
    AudioOptions, DocumentOptions, ImageOptions, VideoOptions, audio_message, document_message,
    image_message, video_message,
};
use whatsapp_rust::prelude::*;
use whatsapp_rust::upload::{UploadOptions, UploadResponse};
use whatsapp_rust::wacore::download::MediaType;
use whatsapp_rust::wacore::proto_helpers::MessageExt;
use whatsapp_rust::wacore_binary::Node;
use whatsapp_rust::waproto::protobuf::MessageField;
use whatsapp_rust::waproto::whatsapp::message::extended_text_message::PreviewType;
use whatsapp_rust::waproto::whatsapp::message::interactive_response_message::InteractiveResponseMessage as IrOneof;
use whatsapp_rust::waproto::whatsapp::message::order_message::{OrderStatus, OrderSurface};

use crate::pipeline_gate::{self, GateState};
use oktz_core::i18n::{self, keys::log as i18n_log, keys::pipeline as i18n_pipeline};

mod delivery;
mod error;
mod events;
mod exp;
mod github_monitor;
mod group_runtime;
mod identity;
mod jid;
mod media;
mod message;
mod plugin_ctx;
mod process;
mod process_control;
mod rate_limit;
mod reaction;
mod replay;
mod reply;
mod roster;
mod sender;
mod sqlite_store;
mod store;

use self::delivery::{purge_after_large_reply, reply_media_bytes};
use self::events::*;
use self::group_runtime::*;
use self::identity::*;
#[allow(unused_imports)]
use self::jid::*;
use self::media::*;
use self::message::*;
use self::plugin_ctx::*;
pub use self::process_control::PermintaanProses;
use self::rate_limit::*;
use self::reaction::*;
#[allow(unused_imports)]
use self::replay::*;
use self::reply::*;
use self::roster::*;
use self::sender::*;
#[allow(unused_imports)]
use self::sqlite_store::*;
use self::store::*;

pub use self::error::PipelineError;
pub use self::events::{GrupRx, IngestRx, SprMarkerJob, SprRx};
pub use self::identity::Identity;
pub use self::jid::{is_lid_converted, is_lid_like_jid, normalize_user_key};
pub(crate) use self::media::context_info;
pub use self::message::extract_body;
pub use self::plugin_ctx::PluginLookup;
pub use self::replay::{DEBOUNCE_MS, Dedup};
pub(crate) use self::reply::text_message;
pub use self::reply::{
    MediaKind, PendingMedia, PendingPreview, PendingStickerPack, QuoteSource, Rendered,
    ReplyTarget, afk_text, afk_text_lang, decision_to_reply, decision_to_reply_lang,
    only_this_group_text, only_this_group_text_lang, render_reply, reply_target,
};
pub(crate) use self::roster::roster_identitas;
pub use self::roster::{NoRoster, RosterSource, SendBoxRoster, roster_from};
#[allow(unused_imports)]
pub(crate) use self::sender::terapkan_timer_ephemeral;
pub use self::sender::{
    AddressingBox, ClientSender, MessageSender, SendBox, SendMessageBox, SentMessage,
};
pub use self::store::{
    HasilHapusGrupGithub, LegacyRemote, MigrationReport, RemoteStoreRow, StoreContext,
    StoreWriteError, apply_set_group, apply_set_user, capprem_from, cleanup_legacy_files,
    group_bot_mode_from, group_overrides_from, group_state_from, iso_utc, kunci_bot,
    load_remote_legacy, migrate_legacy_db, mode_for_bot, mode_settings_for_bot, mode_settings_from,
    normalisasi_nomor, only_gc_for, only_gc_key, only_pc_for, only_pc_key, public_groups_for,
    self_groups_for, user_state_from,
};

/// Hasil satu pesan masuk — dipakai test untuk memastikan tahap mana yang menahan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Tidak ada body teks (stiker, reaction, kontak, …).
    NoBody,
    /// Bukan command.
    NotACommand,
    /// Duplikat dalam 100 ms.
    Deduped,
    /// Kena rate limiter spam.
    SpamBlocked,
    /// Rantai proteksi grup menghentikan pesan. Pesan sudah dihapus kalau
    /// gate-nya `DeleteAndStop`, jadi tidak ada balasan yang dikirim — bedanya
    /// dari [`Outcome::Denied`] yang membalas.
    GroupStopped,
    /// Cooldown masih aktif: dispatch dibatalkan tanpa mengirim pesan.
    CooldownBlocked,
    /// Saldo energi kurang: user diberi tahu dan dispatch dibatalkan. Energi
    /// tidak dipotong.
    EnergiDenied,
    /// Mode/permission ditolak, dan memang ada pesan yang dikirim.
    Denied,
    /// Plugin jalan dan balasan terkirim.
    Sent,
    /// Plugin membalas media yang `Reply` tidak punya sumbernya.
    ///
    /// TIDAK lagi dipakai: kasus itu sekarang jadi
    /// [`PipelineError::MediaSourceMissing`], bukan `Outcome` —
    /// `process` mengembalikan `Err` supaya tidak ada yang mengira pesan terkirim.
    /// Varian dipertahankan supaya `Outcome` tidak berubah bentuk bagi
    /// pemanggil yang sudah mematch-nya.
    MediaMissing,
    /// Mutasi plugin gagal ditulis ke store. Balasan plugin TIDAK dikirim,
    /// karena hampir semua teksnya mengklaim data sudah tersimpan.
    ///
    /// `Outcome` dan bukan `Err`: kegagalan ini TERJADI pada jalur normal
    /// (disk penuh, file terkunci proses lain, file jadi rusak) dan tidak
    /// boleh menghentikan loop pesan — pesan berikutnya tetap diproses dan
    /// akan membaca store apa adanya. Yang akibatnya dicatat di sini dan
    /// di-`tracing::error!`, bukan hilang.
    StoreWriteFailed,
}

/// Satu keputusan auto-work per pesan.
///
/// Beberapa chat diproses paralel, jadi slot tunggal bisa saling menimpa.
/// Map kecil per `(chat, message_id)` membuat memoization tetap benar tanpa
/// alokasi per pesan.
#[derive(Default)]
struct AutoWorkSlot {
    decisions: HashMap<String, AutoWorkDecision>,
}

#[derive(Debug, Clone, Copy, Default)]
struct EnergyPending {
    delta: i64,
    fallback: i64,
}

pub struct Pipeline {
    ctx: Arc<StoreContext>,
    sender: Arc<dyn MessageSender>,
    dedup: Mutex<Dedup>,
    spam: Mutex<RateLimiter>,
    auto_work_limiter: Mutex<RateLimiter>,
    /// Rantai proteksi grup. `OnceLock` karena rantai itu konstan —
    /// daftar gate-nya sudah ditentukan saat compile.
    group_guard: OnceLock<group::GroupGuard>,
    /// Cooldown per `(user, command)`, saldo energi per user, dan timestamp
    /// slowmode. Satu proses = satu instance; lihat catatan disk di
    /// [`pipeline_gate`].
    gates: Arc<GateState>,
    /// Satu keputusan auto-work per pesan.
    /// Auto-AI, transkripsi, dan smart trigger semua memanggil `allowAutoWork`
    /// pada pesan yang sama; tanpa ini satu pesan bisa membakar kuota 6×.
    auto_work: Mutex<AutoWorkSlot>,
    /// Setelan energi global. Override biaya per-plugin dibaca per-message
    /// dari store, jadi tidak disimpan di sini.
    energi_settings: EnergiSettings,
    parse_opts: ParseOptions,
    bot_id: String,
    /// `RwLock`: plugin `addprem`/`delprem` menulis daftar premium lewat
    /// mutasi — identity harus bisa di-refresh tanpa restart.
    identity: RwLock<Identity>,
    anti_spam_enabled: bool,
    auto_work_settings: AutoWorkSettings,
    /// Sumber roster grup. Default [`NoRoster`] supaya konstruktor tetap
    /// kompatibel dengan pemanggil lama (`bot.rs`).
    roster: Arc<dyn RosterSource>,
    /// Registry plugin global, kecuali[`Pipeline::with_plugin_lookup`] menggantinya.
    plugin_lookup: PluginLookup,
    /// Yang boleh dibaca handler plugin: store + cache roster.
    plugin_src: PluginCtxSource,
    /// Handler yang sudah dibungkus — satu per plugin.
    wrapped: Mutex<WrappedHandlers>,
    /// Wajib disimpan: `Subscription` unsubscribe saat di-drop
    /// (wacore/src/types/events.rs:538-544).
    subscription: Mutex<Option<Subscription>>,
    worker_tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// Lease yang membuat `Event::EncDecryptFailed` dipancarkan. Disimpan
    /// selama pipeline terpasang ke client.
    enc_decrypt_failed_lease: Mutex<Option<whatsapp_rust::EncDecryptFailedLease>>,
    /// Message id yang sudah di-revoke oleh antispr pada chat ini.
    antispr_retracted: Mutex<HashSet<String>>,
    boot_ms: std::sync::atomic::AtomicI64,
    last_sweep_ms: std::sync::atomic::AtomicI64,
    jadibot: Option<Arc<crate::jadibot::JadibotManager>>,
    /// Scope sesi unik: `"main"` atau `"main:jadibot:<owner>:<number>"`.
    /// Kunci registry pengirim ghwatch; beda dari `bot_id` yang bisa
    /// fallback tanpa digit dan menabrak kunci bot utama.
    session_scope: String,
    /// Cache membership grup/saluran bot ini untuk dispatch ghwatch.
    gh_membership: Mutex<Option<github_monitor::MembershipCache>>,
    send_throttle: SendThrottle,
    /// Status pembatasan akun dari server. Dibaca jalur kirim supaya retry saat
    /// 402/463 berhenti sendiri.
    ban: Arc<crate::ban::BanState>,
    /// Exp per-pesan tertunda: jid → (exp_baru, level_lama, level_baru).
    /// Ditulis ke store oleh [`Pipeline::flush_exp`], bukan per pesan.
    exp_pending: Mutex<HashMap<String, (i64, i64, i64)>>,
    /// Delta energi yang belum ditulis ke store. Ikut flush exp.
    energi_pending: Mutex<HashMap<String, EnergyPending>>,
    /// Sinyal bangun untuk `run_exp_flush` saat ada EXP baru masuk setelah idle.
    exp_notify: Arc<tokio::sync::Notify>,
    active_children: Arc<std::sync::atomic::AtomicUsize>,
    children_notify: Arc<tokio::sync::Notify>,
    proses: Arc<PermintaanProses>,
}

impl Pipeline {
    pub fn new(
        ctx: StoreContext,
        sender: Arc<dyn MessageSender>,
        bot_id: impl Into<String>,
        parse_opts: ParseOptions,
    ) -> Self {
        let ctx = Arc::new(ctx);
        let bot_id = bot_id.into();
        let proses = Arc::new(PermintaanProses::default());
        Self {
            plugin_src: PluginCtxSource {
                store: Arc::clone(&ctx),
                rosters: Arc::new(Mutex::new(RosterCache {
                    map: HashMap::new(),
                    ttl: RosterCache::DEFAULT_TTL,
                })),
                sessions: new_session_store(),
                http: Arc::new(NoHttp),
                config: Arc::new(oktz_core::config::Runtime::default()),
                sock: Arc::new(SockMati),
                jadibot: Arc::new(oktz_plugin_api::JadibotMati),
                process: proses.clone(),
                berkas: Arc::new(BerkasStore::baru(
                    Arc::new(oktz_plugin_api::berkas::BerkasPalsu::baru()),
                    &ctx,
                )),
                db_owners: Vec::new(),
                bot_number: bot_id.clone(),
                jadibot_owner: String::new(),
                recent_media: Arc::new(Mutex::new(HashMap::new())),
                recent_media_data: Arc::new(Mutex::new(HashMap::new())),
                lid_cache: Arc::new(Mutex::new(None)),
            },
            ctx,
            sender,
            dedup: Mutex::new(Dedup::new()),
            spam: Mutex::new(RateLimiter::command_global()),
            auto_work_limiter: Mutex::new(RateLimiter::auto_work()),
            group_guard: OnceLock::new(),
            gates: Arc::new(GateState::new()),
            auto_work: Mutex::new(AutoWorkSlot::default()),
            energi_settings: EnergiSettings::default(),
            parse_opts,
            bot_id,
            identity: RwLock::new(Identity::default()),
            anti_spam_enabled: true,
            auto_work_settings: AutoWorkSettings::default(),
            roster: Arc::new(NoRoster),
            plugin_lookup: Arc::new(oktz_plugin_api::find_arc),
            wrapped: Mutex::new(WrappedHandlers::default()),
            subscription: Mutex::new(None),
            worker_tasks: Mutex::new(Vec::new()),
            enc_decrypt_failed_lease: Mutex::new(None),
            antispr_retracted: Mutex::new(HashSet::new()),
            boot_ms: std::sync::atomic::AtomicI64::new(0),
            last_sweep_ms: std::sync::atomic::AtomicI64::new(0),
            jadibot: None,
            session_scope: "main".to_string(),
            gh_membership: Mutex::new(None),
            send_throttle: SendThrottle::new(),
            ban: Arc::new(crate::ban::BanState::new()),
            exp_pending: Mutex::new(HashMap::new()),
            energi_pending: Mutex::new(HashMap::new()),
            exp_notify: Arc::new(tokio::sync::Notify::new()),
            active_children: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            children_notify: Arc::new(tokio::sync::Notify::new()),
            proses,
        }
    }

    pub const SELF_FLUSH_IDLE_TICKS: u32 = 4;
    const EXP_PENDING_MAX: usize = 100_000;

    /// Task berkala exp, dipakai jalur yang tidak lewat [`Pipeline::attach`]
    /// (test/smoke).
    pub fn spawn_exp_flush_task(self: &Arc<Self>) {
        let h = tokio::spawn(self.clone().run_exp_flush(Self::SELF_FLUSH_IDLE_TICKS));
        self.worker_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(h);
    }

    pub fn set_boot_ms(&self, boot_ms: i64) {
        self.boot_ms
            .store(boot_ms, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn with_identity(mut self, identity: Identity) -> Self {
        *self.identity.get_mut().unwrap_or_else(|e| e.into_inner()) = identity;
        self
    }

    pub fn with_jadibot_manager(
        mut self,
        manager: Option<Arc<crate::jadibot::JadibotManager>>,
    ) -> Self {
        self.plugin_src.jadibot = match &manager {
            Some(m) => crate::jadibot::JadibotApi::baru(Arc::clone(m)),
            None => Arc::new(oktz_plugin_api::JadibotMati),
        };
        self.jadibot = manager;
        self
    }

    pub fn with_jadibot_owner(mut self, owner: impl Into<String>) -> Self {
        self.plugin_src.jadibot_owner = owner.into();
        self
    }

    pub fn with_session_scope(mut self, scope: impl Into<String>) -> Self {
        self.session_scope = scope.into();
        self
    }

    /// Pasang sumber roster. Tanpa ini, `Ctx::roster` selalu kosong.
    pub fn with_roster_source(mut self, roster: Arc<dyn RosterSource>) -> Self {
        self.roster = roster;
        self
    }

    /// Klien HTTP untuk plugin class B. Default-nya [`NoHttp`] supaya unit
    /// test tidak pernah menembak jaringan.
    pub fn with_http(mut self, http: Arc<dyn HttpGet>) -> Self {
        self.plugin_src.http = http;
        self
    }

    /// Pasang config runtime untuk `ctx.config()`.
    pub fn with_config(mut self, config: oktz_core::config::Runtime) -> Self {
        self.ctx
            .set_global_messages(config.lang.clone(), config.messages.clone());
        self.plugin_src.config = Arc::new(config);
        self
    }

    /// Pasang `db.data.owner` untuk plugin `.owner`.
    pub fn with_owner_store(mut self, owners: Vec<String>) -> Self {
        self.plugin_src.db_owners = owners;
        self
    }

    pub fn with_process_control(mut self, proses: Arc<PermintaanProses>) -> Self {
        self.plugin_src.process = proses.clone();
        self.proses = proses;
        self
    }

    /// Pasang `sock` untuk `ctx.sock()`. Default-nya [`SockMati`].
    pub fn with_sock(mut self, sock: Arc<dyn Sock>) -> Self {
        self.plugin_src.sock = sock;
        self
    }

    /// Pasang `fs` untuk `ctx.berkas`. Default-nya [`BerkasPalsu`].
    pub fn with_berkas(mut self, berkas: Arc<dyn Berkas>) -> Self {
        let terbungkus = Arc::new(BerkasStore::baru(berkas, &self.plugin_src.store));
        self.plugin_src.berkas = terbungkus;
        self
    }

    pub fn with_anti_spam(mut self, enabled: bool) -> Self {
        self.anti_spam_enabled = enabled;
        self
    }

    /// Status pembatasan akun (402/463) — dipakai jalur kirim dan test.
    pub fn ban_state(&self) -> Arc<crate::ban::BanState> {
        Arc::clone(&self.ban)
    }

    /// Setelan gate energi.
    pub fn with_energi_settings(mut self, settings: EnergiSettings) -> Self {
        self.energi_settings = settings;
        self
    }

    /// Setelan kuota auto-work.
    pub fn with_auto_work_settings(mut self, settings: AutoWorkSettings) -> Self {
        self.auto_work_settings = settings;
        self.auto_work_limiter = Mutex::new(RateLimiter::new(
            settings.points.clamp(1, 1_000_000),
            (settings.duration_secs.clamp(1, 86_400) as i64) * 1000,
            0,
        ));
        self
    }

    /// Ganti sumber plugin (test). Produksi tidak pernah memanggil ini.
    pub fn with_plugin_lookup(mut self, lookup: PluginLookup) -> Self {
        self.plugin_lookup = lookup;
        self
    }

    /// State gate — tempat cooldown dan energi hidup. Dibaca test untuk
    /// membuktikan charge terjadi tepat sekali.
    pub fn gates(&self) -> &Arc<GateState> {
        &self.gates
    }

    /// Bagikan state gate dengan pipeline lain di proses yang sama (test).
    pub fn with_gate_state(self, gates: Arc<GateState>) -> Self {
        Self { gates, ..self }
    }

    pub fn ctx(&self) -> &StoreContext {
        &self.ctx
    }

    pub fn identity(&self) -> Identity {
        self.identity
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

#[cfg(test)]
mod tests;
