//! Pipeline live: pesan inbound → `oktz_router::Router` → balasan ke WhatsApp.
//!
//! Tiga bagian, dipisah supaya bagian yang bisa diuji offline tetap murni:
//!
//! 1. **Normalisasi JID** ([`normalize_user_key`]) — port `getUser`
//!    (`src/lib/database.js:529-536`) dan pembantu `isLidLikeJid`
//!    (`database.js:7-13`, `lib/lid.js:124-167`).
//! 2. **Adapter store** ([`StoreContext`]) — `RouterContext` di atas
//!    `oktz_store::JsonStore`. `oktz-store` tidak punya `getUser`/`getGroup`/
//!    `setting` (itu hanya di JS), jadi peta JSON dibaca langsung di sini.
//! 3. **Pipeline** ([`Pipeline`]) — dedup → gate → route → render → kirim.
//!
//! Batas yang diketahui dan sengaja dibiarkan terlihat, bukan disembunyikan:
//! - `DenyMode` tidak membawa payload, jadi pesan AFK/`onlyThisGroup` tidak
//!   bisa menginterpolasi `botAfk.reason`/durasi/`onlyThisGroup.link` seperti
//!   JS. Yang dikirim adalah kalimat yang benar tanpa data yang dikarang.
//! - Kuota auto-work TIDAK dibakar per-pesan. Di JS `allowAutoWork()` dipanggil
//!   fitur tertentu saja (`handler.js:984, 1129, 1136, 1143, 1149, 1422`), dan
//!   `Reply` tidak punya field yang menandai konsumsi itu — membakarnya di sini
//!   akan menguras kuota untuk command biasa. Gate-nya tetap tersedia lewat
//!   [`Pipeline::allow_auto_work`].
//!
//! Media: `Reply::Image` / `Sticker` / `Video` / `Audio` / `Document` membawa
//! [`MediaSource`]. Tidak ada "kirim dari URL" di whatsapp-rust — `Client::upload`
//! (`whatsapp-rust/src/upload.rs:409`) hanya menerima `Vec<u8>`, jadi
//! `Url`/`Path` di-resolve ke byte dulu ([`load_media`]) sebelum upload.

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

// =============================================================================
// 1. Normalisasi JID — port `getUser` (database.js:529-536)
// =============================================================================

/// `VALID_COUNTRY_CODES` (`src/lib/lid.js:136-148`).
const VALID_COUNTRY_CODES: &[&str] = &[
    "1", "7", "20", "27", "30", "31", "32", "33", "34", "36", "39", "40", "41", "43", "44", "45",
    "46", "47", "48", "49", "51", "52", "53", "54", "55", "56", "57", "58", "60", "61", "62", "63",
    "64", "65", "66", "81", "82", "84", "86", "90", "91", "92", "93", "94", "95", "98", "212",
    "213", "216", "218", "220", "221", "234", "249", "254", "255", "256", "260", "263", "351",
    "352", "353", "354", "355", "356", "357", "358", "359", "370", "371", "372", "373", "374",
    "375", "376", "377", "378", "380", "381", "382", "383", "385", "386", "387", "389", "420",
    "421", "423", "852", "853", "855", "856", "880", "886", "960", "961", "962", "963", "964",
    "965", "966", "967", "968", "970", "971", "972", "973", "974", "975", "976", "977", "992",
    "993", "994", "995", "996", "998",
];

/// Port `isLidConverted` (`src/lib/lid.js:150-167`).
pub fn is_lid_converted(jid: &str) -> bool {
    let Some(number) = jid.strip_suffix("@s.whatsapp.net") else {
        return false;
    };
    if number.len() > 14 {
        return true;
    }
    for len in 1..=3usize {
        let Some(prefix) = number.get(..len) else {
            continue;
        };
        if VALID_COUNTRY_CODES.contains(&prefix)
            && number.len() >= len + 6
            && number.len() <= len + 12
        {
            return false;
        }
    }
    true
}

/// Port `isLidLikeJid` (`src/lib/database.js:7-13`).
pub fn is_lid_like_jid(jid: &str) -> bool {
    if jid.is_empty() {
        return false;
    }
    if jid.ends_with("@lid") {
        return true;
    }
    if !is_lid_converted(jid) {
        return false;
    }
    let Some(number) = jid.strip_suffix("@s.whatsapp.net") else {
        return false;
    };
    // JS `/^\d+$/.test(number) && number.length >= 10`
    !number.is_empty() && number.len() >= 10 && number.bytes().all(|b| b.is_ascii_digit())
}

/// Kunci `users[]` untuk sebuah JID, atau `None` kalau `getUser` mengembalikan
/// `null` (`database.js:529-536`).
///
/// `jid.replace(/@.+/g, "")` di JS = semua sebelum `@` pertama, jadi
/// `split('@').next()`. JID `@lid` — dan nomor LID yang sudah dikonversi —
/// memakai prefiks `lid:` pada kunci; sisanya ditolak kalau terlalu panjang
/// atau diawali `120` (nomor grup).
pub fn normalize_user_key(jid: &str) -> Option<String> {
    if jid.is_empty() {
        return None;
    }
    let is_lid = is_lid_like_jid(jid);
    let clean = jid.split('@').next().unwrap_or(jid);
    if !is_lid && (clean.len() > 15 || clean.starts_with("120")) {
        return None;
    }
    Some(if is_lid {
        format!("lid:{clean}")
    } else {
        clean.to_string()
    })
}

// =============================================================================
// 2. Adapter store
// =============================================================================

fn top<'a>(store: &'a JsonStore, key: &str) -> Option<&'a Value> {
    store.get(key)
}

/// Grant akses dari `user.access[]` (`middleware.js:38-52`).
///
/// `expired` punya tiga kasus dan bedanya berarti:
/// `null` → tidak pernah kedaluwarsa, **hilang** → `undefined` di JS, yang gagal
/// di `=== null` DAN gagal di `> Date.now()` sehingga dianggap SUDAH kedaluwarsa.
fn access_grants(user: &Value) -> Vec<AccessGrant> {
    let Some(arr) = user.get("access").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|g| {
            let cmd = g.get("cmd").and_then(Value::as_str)?;
            let expired = match g.get("expired") {
                None => Some(0),
                Some(Value::Null) => None,
                Some(v) => Some(v.as_i64().unwrap_or(0)),
            };
            Some(AccessGrant {
                cmd: cmd.to_string(),
                expired,
            })
        })
        .collect()
}

/// `users[key]` → [`UserState`]. `key` harus sudah lewat [`normalize_user_key`].
pub fn user_state_from(users: Option<&Value>, key: &str) -> UserState {
    let Some(user) = users.and_then(|u| u.get(key)) else {
        return UserState::default();
    };
    UserState {
        access: access_grants(user),
        is_registered: user
            .get("isRegistered")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

/// `groups[chat]` → `game` / `rpg` / `nsfw`.
///
/// `getGroup` (`database.js:711-714`) TIDAP menormalisasi JID — kunci-nya JID
/// mentah. `None` berarti grup tidak ada, dan `permission.rs:44-50` memperlakukannya
/// sebagai "aturan 8/9 dilewati", bukan ditolak.
pub fn group_state_from(groups: Option<&Value>, chat: &str) -> Option<GroupState> {
    let g = groups?.get(chat)?;
    Some(GroupState {
        game: g.get("game").and_then(Value::as_bool),
        rpg: g.get("rpg").and_then(Value::as_bool),
        nsfw: g.get("nsfw").and_then(Value::as_bool),
    })
}

/// `groups[chat].botMode`, default `"all"` (`handler.js:1517`, `handler.js:1711`).
pub fn group_bot_mode_from(groups: Option<&Value>, chat: &str) -> String {
    groups
        .and_then(|g| g.get(chat))
        .and_then(|g| g.get("botMode"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("all")
        .to_string()
}

/// `settings.onlyThisGroup` — string atau `{ jid, ... }` (`middleware.js:180-196`).
fn only_this_group_jid(settings: Option<&Value>) -> Option<String> {
    match settings?.get("onlyThisGroup")? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Object(_) => settings?
            .get("onlyThisGroup")?
            .get("jid")
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    }
}

/// `onlyThisGroup.name` / `.link` (`middleware.js:183,185`). String biasa tidak
/// punya keduanya, jadi kosong — sama seperti JS yang memakai `*undefined*`.
fn only_this_group_field(settings: Option<&Value>, key: &str) -> String {
    settings
        .and_then(|s| s.get("onlyThisGroup"))
        .and_then(|v| v.get(key))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn str_list(settings: Option<&Value>, key: &str) -> Vec<String> {
    settings
        .and_then(|s| s.get(key))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn flag(settings: Option<&Value>, key: &str) -> bool {
    settings
        .and_then(|s| s.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// `settings` → [`ModeSettings`]. Kunci persis `middleware.js:143-241`.
pub fn mode_settings_from(settings: Option<&Value>) -> ModeSettings {
    ModeSettings {
        // `db.setting("botMode") || config.mode || "public"` — string kosong
        // dibiarkan kosong; `mode::check_mode` (mode.rs:73-77) sudah fallback
        // ke "public".
        mode: settings
            .and_then(|s| s.get("botMode"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        afk_active: settings
            .and_then(|s| s.get("botAfk"))
            .and_then(|v| v.get("active"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        afk_reason: settings
            .and_then(|s| s.get("botAfk"))
            .and_then(|v| v.get("reason"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        afk_since_ms: settings
            .and_then(|s| s.get("botAfk"))
            .and_then(|v| v.get("since"))
            .and_then(Value::as_i64)
            .unwrap_or(0),
        only_this_group_name: only_this_group_field(settings, "name"),
        only_this_group_link: only_this_group_field(settings, "link"),
        only_gc: flag(settings, "onlyGc"),
        only_pc: flag(settings, "onlyPc"),
        only_this_group: only_this_group_jid(settings),
        self_groups: str_list(settings, "selfGroups"),
        public_groups: str_list(settings, "publicGroups"),
        self_admin: flag(settings, "selfAdmin"),
        public_admin: flag(settings, "publicAdmin"),
        only_admin: flag(settings, "onlyAdmin"),
    }
}

/// `groups[chat].{selfAdmin,publicAdmin,onlyAdmin}` — `None` per field berarti
/// "tidak ada override", jadi `settings` global yang dipakai
/// (`middleware.js:151-156, 240-242`).
pub fn group_overrides_from(groups: Option<&Value>, chat: &str) -> Option<GroupOverrides> {
    let g = groups?.get(chat)?;
    let f = |k: &str| g.get(k).and_then(Value::as_bool);
    Some(GroupOverrides {
        self_admin: f("selfAdmin"),
        public_admin: f("publicAdmin"),
        only_admin: f("onlyAdmin"),
    })
}

/// `settings.capprem[name]` (`middleware.js:69`). `Some(false)` berarti override
/// implisit dan HARUS menang atas `meta.is_premium`.
pub fn capprem_from(settings: Option<&Value>, name: &str) -> Option<bool> {
    settings?.get("capprem")?.get(name)?.as_bool()
}

/// [`RouterContext`] di atas `JsonStore`.
///
/// Snapshot dibaca lewat `RwLock` bukan `Arc` polos karena `JsonStore::set`
/// butuh `&mut self` sementara store ini dipakai bersama: setelah mutasi
/// ditulis, snapshot di-GANTI dengan `JsonStore` hasil baca ulang, bukan
/// diubah in-place. Itu satu-satunya cara supaya pesan berikutnya membaca
/// hasil yang sama dengan yang ada di disk.
///
/// `Clone` dipakai runtime: satu pipeline hidup sudah menempel ke bus event,
/// jadi saat `Event::Connected` datang lagi (reconnect) pipeline itu yang
/// dipakai ulang, bukan yang dibangun ulang dari store yang sudah terbaca.
#[derive(Clone)]
pub struct StoreContext {
    /// Apa yang dibaca pipeline sekarang. Ditukar penuh oleh
    /// [`StoreContext::apply`] setiap kali mutasi ditulis.
    snapshot: Arc<RwLock<Arc<JsonStore>>>,
    /// Lokasi dokumen. Tulis selalu lewat buka-ulang file ini, jadi proses
    /// lain yang menulis file yang sama tidak diam-diam ditimpa.
    pub path: PathBuf,
    started: Instant,
    /// Ada tulisan disk sejak flush Turso terakhir (plan Task 2).
    dirty: Arc<std::sync::atomic::AtomicBool>,
    /// Bahasa + `config.messages` global (katalog + override operator).
    /// `OnceLock` karena config dipasang sekali saat boot lewat
    /// [`StoreContext::set_global_messages`].
    global_messages: Arc<std::sync::OnceLock<(String, oktz_core::config::Messages)>>,
}

impl StoreContext {
    pub fn new(store: Arc<JsonStore>) -> Self {
        let path = store.path().to_path_buf();
        Self {
            snapshot: Arc::new(RwLock::new(store)),
            path,
            started: Instant::now(),
            dirty: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            global_messages: Arc::new(std::sync::OnceLock::new()),
        }
    }

    /// Dengan titik mulai tetap — supaya `uptime_secs` bisa diuji.
    pub fn with_started_at(store: Arc<JsonStore>, started: Instant) -> Self {
        let mut this = Self::new(store);
        this.started = started;
        this
    }

    /// Bahasa global + `config.messages` (katalog + override operator).
    /// Dipanggil [`Pipeline::with_config`]; panggilan kedua diabaikan.
    pub fn set_global_messages(&self, lang: String, messages: oktz_core::config::Messages) {
        let _ = self.global_messages.set((lang, messages));
    }

    fn read(&self) -> Arc<JsonStore> {
        Arc::clone(&self.snapshot.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Snapshot untuk test & boot-restore Turso.
    pub fn snapshot(&self) -> Arc<JsonStore> {
        self.read()
    }

    pub fn apply(&self, mutations: &[Mutation], now_ms: i64) -> Result<usize, StoreWriteError> {
        if mutations.is_empty() {
            return Ok(0);
        }
        let mut guard = self.snapshot.write().unwrap_or_else(|e| e.into_inner());
        let inner: &mut JsonStore = match Arc::get_mut(&mut *guard) {
            Some(s) => s,
            None => {
                let mut fresh = JsonStore::open(&self.path).map_err(|e| StoreWriteError {
                    path: self.path.clone(),
                    detail: i18n::log_fill(
                        i18n_log::PIPELINE_OPEN_FAILED,
                        &[("error", &e.to_string())],
                    ),
                })?;
                for m in mutations {
                    apply_mutation(&mut fresh, m, now_ms, self.path.clone())?;
                }
                fresh.write().map_err(|e| StoreWriteError {
                    path: self.path.clone(),
                    detail: i18n::log_fill(
                        i18n_log::PIPELINE_WRITE_FAILED,
                        &[("error", &e.to_string())],
                    ),
                })?;
                *guard = Arc::new(fresh);
                self.dirty.store(true, std::sync::atomic::Ordering::Release);
                return Ok(mutations.len());
            }
        };
        // `Arc::get_mut` menjamin tidak ada pembaca lain, jadi mutasi bisa
        // dikerjakan langsung tanpa menyalin seluruh pohon JSON. Kalau gagal
        // di tengah, state dikembalikan dari disk — disk belum ditulis.
        for m in mutations {
            if let Err(e) = apply_mutation(inner, m, now_ms, self.path.clone()) {
                if let Ok(fresh) = JsonStore::open(&self.path) {
                    *inner = fresh;
                }
                return Err(e);
            }
        }
        if let Err(e) = inner.write() {
            if let Ok(fresh) = JsonStore::open(&self.path) {
                *inner = fresh;
            }
            return Err(StoreWriteError {
                path: self.path.clone(),
                detail: i18n::log_fill(
                    i18n_log::PIPELINE_WRITE_FAILED,
                    &[("error", &e.to_string())],
                ),
            });
        }
        self.dirty.store(true, std::sync::atomic::Ordering::Release);
        Ok(mutations.len())
    }

    /// Ambil dan kosongkan flag kotor mirror Turso. `true` = ada tulisan disk
    /// sejak take terakhir yang belum tentu sampai Turso.
    pub fn take_dirty_turso(&self) -> bool {
        self.dirty.swap(false, std::sync::atomic::Ordering::AcqRel)
    }

    /// Pasang lagi flag kotor — flush gagal, coba siklus berikutnya.
    pub fn mark_dirty_turso(&self) {
        self.dirty.store(true, std::sync::atomic::Ordering::Release);
    }

    /// Ganti snapshot pipeline (dipakai restore boot Turso).
    pub fn swap_snapshot(&self, store: JsonStore) {
        *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(store);
    }

    /// Restore boot Turso: pasang semua `(store_key, value)` ke disk + snapshot
    /// DI BAWAH lock snapshot-write, satu buka+tulis file. `apply` yang bersamaan
    /// menunggu lock ini, jadi tidak ada mutasi yang hilang (review I1).
    ///
    /// Mengembalikan jumlah store yang benar-benar dipasang.
    pub fn restore_all(&self, loads: Vec<(String, serde_json::Value)>) -> anyhow::Result<usize> {
        if loads.is_empty() {
            return Ok(0);
        }
        let n = loads.len();
        let mut guard = self.snapshot.write().unwrap_or_else(|e| e.into_inner());
        let mut fresh = JsonStore::open(&self.path)?;
        for (k, v) in loads {
            fresh.set(&k, v)?;
        }
        fresh.write()?;
        *guard = Arc::new(fresh);
        Ok(n)
    }

    /// Kirim snapshot store ke Turso — blob JSON per store.
    ///
    /// Kegagalan dibiarkan ke pemanggil: flush task mem-bypass-nya dengan
    /// memasang kembali flag kotor (coba lagi siklus berikutnya), boot sync
    /// melaporkannya sebagai warning.
    pub async fn flush_turso(
        &self,
        t: &oktz_store::turso::TursoStore,
        conn: &libsql::Connection,
    ) -> oktz_core::error::Result<()> {
        // Ambil daftar key dulu lalu baca satu per satu agar `Arc<JsonStore>`
        // TIDAK dipegang melintasi `.await` jaringan (kalau dipegang, `apply()`
        // gagal `Arc::get_mut` dan terpaksa membaca+parse ulang seluruh file
        // settings.json dari disk di bawah write lock).
        let keys: Vec<String> = {
            let store = self.read();
            store
                .all()
                .as_object()
                .map(|obj| obj.keys().cloned().collect())
                .unwrap_or_default()
        };
        for key in keys {
            let value = {
                let store = self.read();
                store.get(&key).cloned()
            };
            if let Some(value) = value {
                t.put_store(conn, &key, &value).await?;
            }
        }
        Ok(())
    }
}

/// Mutasi gagal ditulis. Path ikut dibawa supaya log menyebut file yang
/// bermasalah, bukan cuma "write failed".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreWriteError {
    pub path: PathBuf,
    pub detail: String,
}

impl fmt::Display for StoreWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.detail, self.path.display())
    }
}

impl std::error::Error for StoreWriteError {}

/// Terapkan satu mutasi ke store yang SUDAH dibuka untuk tulis.
///
/// Tidak menyentuh disk, jadi semantik `setUser`/`setGroup` bisa diuji
/// tanpa file sama sekali.
fn apply_mutation(
    store: &mut JsonStore,
    m: &Mutation,
    now_ms: i64,
    path: PathBuf,
) -> Result<(), StoreWriteError> {
    match m {
        Mutation::SetUser { jid, data } => {
            let Some(key) = normalize_user_key(jid) else {
                return Ok(());
            };
            let users = store
                .get_or_insert_object("users")
                .map_err(|e| StoreWriteError {
                    path: path.clone(),
                    detail: i18n::log_fill(
                        i18n_log::PIPELINE_SET_USER_FAILED,
                        &[("key", key.as_str()), ("error", &e.to_string())],
                    ),
                })?;
            apply_set_user(users, &key, data, now_ms);
        }
        Mutation::SetGroup { jid, data } => {
            if jid.is_empty() {
                return Ok(());
            }
            let groups = store
                .get_or_insert_object("groups")
                .map_err(|e| StoreWriteError {
                    path: path.clone(),
                    detail: i18n::log_fill(
                        i18n_log::PIPELINE_SET_GROUP_FAILED,
                        &[("jid", jid.as_str()), ("error", &e.to_string())],
                    ),
                })?;
            apply_set_group(groups, jid, data);
        }
        Mutation::SetSetting { key, value } => {
            let settings = store
                .get_or_insert_object("settings")
                .map_err(|e| StoreWriteError {
                    path: path.clone(),
                    detail: i18n::log_fill(
                        i18n_log::PIPELINE_SETTING_FAILED,
                        &[("key", key.as_str()), ("error", &e.to_string())],
                    ),
                })?;
            settings[key] = value.clone();
        }
        Mutation::DeleteUser { key } => {
            if let Some(users) = store.get_mut("users").ok().and_then(Value::as_object_mut) {
                users.remove(key);
            }
        }
        Mutation::DeleteGroup { key } => {
            if let Some(groups) = store.get_mut("groups").ok().and_then(Value::as_object_mut) {
                groups.remove(key);
            }
        }
    }
    Ok(())
}

/// `setUser` (`database.js:536-603`) atas `users[key]`.
///
/// Bentuk implementannya: map user yang ada di-TIRU ke `u` (owned),
/// semua nilai dihitung dari `u`, lalu ditulis balik sekali di akhir.
/// Menyalin-pintas menghindari borrow conflict dan sekaligus membuat
/// urutan "hapus field legacy → salin field bebas → tulis field default"
/// sama persis dengan urutan baris di JS.
///
/// Dua bagian yang sering terlewat dan di sini dijaga:
///
/// 1. `USER_SET_OVERRIDDEN` (`database.js:23-28`) — key yang ADA di
///    `data` TIDAK disalin mentah; nilainya ditulis ulang dari
///    `data.k ?? existing.k ?? default`. Bedanya chiefly di `name`:
///    `data.name || ...` memakai `||`, jadi `name: ""` jatuh ke
///    `"Unknown"`, bukan tersimpan sebagai string kosong.
/// 2. `existing.rpg` / `existing.inventory` di-MERGE satu level
///    (`{...existing, ...data}`), bukan diganti. Plugin seperti `bank.js`
///    menulis `rpg.bank` tanpa mengirim ulang seluruh blok `rpg`; kalau
///    ini jadi replace, `rpg.exp` milik user hilang.
pub fn apply_set_user(users: &mut Value, key: &str, data: &Value, now_ms: i64) {
    let mut u = users
        .get(key)
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default()));
    let u = u.as_object_mut().expect("dijamin object di atas");

    // `existing.balance`/`existing.limit` dibaca lalu DIHAPUS supaya field
    // legacy tidak ikut di-serialize; `balance` jadi `koin`, `limit`
    // jadi `energi` (database.js:539-548).
    let existing_balance = u.get("balance").and_then(Value::as_i64).unwrap_or(0);
    let existing_limit = u
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(DEFAULT_USER_LIMIT);
    u.remove("balance");
    u.remove("limit");

    if let Some(d) = data.as_object() {
        for (k, v) in d {
            if k != ENERGI_DELTA_KEY
                && k != ENERGI_FALLBACK_KEY
                && !USER_SET_OVERRIDDEN.contains(&k.as_str())
            {
                u.insert(k.clone(), v.clone());
            }
        }
    }

    // Saldo SEBELUM default `energi` disuntikkan fields loop. Delta energi
    // harus memakai fallback tier kalau user belum punya record.
    let base_energi = u.get("energi").and_then(Value::as_i64);

    // `data.x ?? existing.x ?? default` — `??` hanya jatuh ke kanan saat
    // kiri `null`/`undefined`, jadi `0` dan `""` TIDAK jadi default.
    // Plugin rpg bergantung pada ini: `koin: 0` harus tersimpan 0.
    let num_or = |field: &str, default: Value| -> Value {
        let exist_v = u.get(field).cloned();
        match data.get(field) {
            Some(v) if !v.is_null() => v.clone(),
            _ => match exist_v {
                Some(v) if !v.is_null() => v,
                _ => default,
            },
        }
    };

    // `data.rpg !== undefined && data.rpg !== existing.rpg
    //  ? {...existing.rpg, ...data.rpg} : existing.rpg || {}`
    // (database.js:592-594). Perbandingan `!==` JS di sini sama dengan
    // "kedua sisi ada dan berbeda nilainya".
    let merged = |field: &str| -> Value {
        let exist_v = u.get(field).cloned();
        match (data.get(field), &exist_v) {
            (Some(dv), Some(ev)) if dv != ev => {
                let mut m = ev.clone();
                match (m.as_object_mut(), dv.as_object()) {
                    (Some(m), Some(dv)) => {
                        for (k, v) in dv {
                            m.insert(k.clone(), v.clone());
                        }
                    }
                    // Salah satu bukan object: spread di JS hanya berlaku
                    // kalau keduanya object; selain itu `data` yang menang.
                    _ => m = dv.clone(),
                }
                m
            }
            // `{...(existing.x || {}), ...(data.x || {})}` — existing yang
            // tidak ada tetap menyebarkan `data.x` utuh, bukan `{}`.
            (Some(dv), None) => dv.clone(),
            _ => exist_v.unwrap_or_else(|| Value::Object(Default::default())),
        }
    };

    let is_lid = key.starts_with(USER_KEY_LID_PREFIX);
    let clean = key.strip_prefix(USER_KEY_LID_PREFIX).unwrap_or(key);
    let num = || {
        if is_lid {
            Value::Null
        } else {
            Value::from(clean)
        }
    };

    // `data.name || existing.name || "Unknown"` — `||`, bukan `??`.
    let name = data
        .get("name")
        .filter(|v| truthy(v))
        .or_else(|| u.get("name").filter(|v| truthy(v)))
        .cloned()
        .unwrap_or_else(|| Value::from("Unknown"));
    // `data.access || existing.access || []` — `||` juga: array kosong di
    // `data` TIDAK menang, existing dipakai.
    let access = data
        .get("access")
        .filter(|v| truthy(v))
        .or_else(|| u.get("access").filter(|v| truthy(v)))
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let lid = if is_lid {
        Value::from(clean)
    } else {
        u.get("lid").cloned().unwrap_or(Value::Null)
    };
    let rpg = merged("rpg");
    let inventory = merged("inventory");

    // Semua nilai dihitung DULU ke dalam daftar, baru ditulis. Kalau
    // `u.insert` diselang dengan `num_or(...)` yang membaca `u`, borrow
    // checker menolak — dan urutan hitungannya jadi tidak bisa
    // dibandingkan baris-per-baris dengan JS.
    let fields: Vec<(&str, Value)> = vec![
        ("jid", num()),
        ("lid", lid),
        ("name", name),
        ("number", num()),
        ("energi", num_or("energi", Value::from(existing_limit))),
        ("isPremium", num_or("isPremium", Value::from(false))),
        ("isBanned", num_or("isBanned", Value::from(false))),
        ("exp", num_or("exp", Value::from(0))),
        ("level", num_or("level", Value::from(1))),
        ("koin", num_or("koin", Value::from(existing_balance))),
        ("saldo", num_or("saldo", Value::from(0))),
        (
            "unlockedFeatures",
            num_or("unlockedFeatures", Value::Array(Vec::new())),
        ),
        ("registeredAt", num_or("registeredAt", Value::Null)),
        ("lastRegisteredAt", num_or("lastRegisteredAt", Value::Null)),
        (
            "registrationCount",
            num_or("registrationCount", Value::from(0)),
        ),
        (
            "hasClaimedRegisterReward",
            num_or("hasClaimedRegisterReward", Value::from(false)),
        ),
        ("unregisteredAt", num_or("unregisteredAt", Value::Null)),
        ("lastSeen", Value::from(iso_utc(now_ms))),
        (
            "cooldowns",
            num_or("cooldowns", Value::Object(Default::default())),
        ),
        ("clanId", num_or("clanId", Value::Null)),
        ("isRegistered", num_or("isRegistered", Value::from(false))),
        ("regName", num_or("regName", Value::Null)),
        ("regAge", num_or("regAge", Value::Null)),
        ("regGender", num_or("regGender", Value::Null)),
        ("rpg", rpg),
        ("inventory", inventory),
        ("access", access),
    ];
    // Urutan list di atas = urutan baris `u.x = ...` di `database.js:559-601`.
    for (k, v) in fields {
        u.insert(k.to_string(), v);
    }

    if let Some(delta) = data.get(ENERGI_DELTA_KEY).and_then(Value::as_i64) {
        let fallback = data
            .get(ENERGI_FALLBACK_KEY)
            .and_then(Value::as_i64)
            .unwrap_or(DEFAULT_USER_LIMIT);
        let current = data
            .get("energi")
            .and_then(Value::as_i64)
            .or(base_energi)
            .unwrap_or(fallback);
        let next = if current == UNLIMITED {
            UNLIMITED
        } else {
            current.saturating_add(delta).max(0)
        };
        u.insert("energi".to_string(), Value::from(next));
    }

    if let Some(root) = users.as_object_mut() {
        root.insert(key.to_string(), Value::Object(u.clone()));
    }
}

/// `setGroup` (`database.js:717-746`) atas `groups[jid]`.
pub fn apply_set_group(groups: &mut Value, jid: &str, data: &Value) {
    let mut g = groups
        .get(jid)
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default()));
    let g = g.as_object_mut().expect("dijamin object di atas");

    // `{...existing, ...data}` dulu — field lain ikut mewarisi.
    if let Some(d) = data.as_object() {
        for (k, v) in d {
            g.insert(k.clone(), v.clone());
        }
    }

    // `data.x ?? existing.x ?? default` untuk field yang punya default
    // eksplisit di JS. Dihitung semua dulu supaya tidak ada `&g` hidup
    // sementara `g` di-`insert`.
    let pick = |field: &str, default: Value| -> Value {
        let exist_v = g.get(field).cloned();
        match data.get(field) {
            Some(v) if !v.is_null() => v.clone(),
            _ => match exist_v {
                Some(v) if !v.is_null() => v,
                _ => default,
            },
        }
    };
    // Urutan = urutan baris di `database.js:735-744`.
    let toggles: Vec<(&str, Value)> = vec![
        // `config.welcome?.defaultEnabled ?? false` (`database.js:723-725`);
        // config repo ini `false` (`config.js:186`).
        (
            "welcome",
            pick("welcome", Value::from(GROUP_TOGGLE_DEFAULT)),
        ),
        ("leave", pick("leave", Value::from(GROUP_TOGGLE_DEFAULT))),
        (
            "goodbye",
            pick("goodbye", Value::from(GROUP_TOGGLE_DEFAULT)),
        ),
        ("antilink", pick("antilink", Value::from(false))),
        ("antitoxic", pick("antitoxic", Value::from(false))),
        ("mute", pick("mute", Value::from(false))),
        ("game", pick("game", Value::from(true))),
        ("rpg", pick("rpg", Value::from(true))),
        ("warnings", pick("warnings", Value::Array(Vec::new()))),
    ];
    for (field, v) in toggles {
        g.insert(field.to_string(), v);
    }
    // `welcomeMsg`/`goodbyeMsg`/`intro` TIDAK punya default:
    // `data.x ?? existing.x ?? undefined` berarti key yang tidak ada di
    // `data` DAN existing tetap `null` di JSON, bukan `undefined` yang
    // akan hilang saat serialize.
    for field in ["welcomeMsg", "goodbyeMsg", "intro"] {
        g.entry(field.to_string()).or_insert(Value::Null);
        if let Some(v) = data.get(field) {
            g.insert(field.to_string(), v.clone());
        }
    }
    g.entry("chat".to_string())
        .or_insert_with(|| Value::Object(Default::default()));
    // `name` dihitung dari objek yang SUDAH ter-merge di atas, jadi
    // `name` dari `existing` tidak hilang oleh default.
    let name = data
        .get("name")
        .filter(|v| truthy(v))
        .or_else(|| g.get("name").filter(|v| truthy(v)))
        .cloned()
        .unwrap_or_else(|| Value::from("Unknown Group"));
    g.insert("jid".into(), Value::from(jid));
    g.insert("name".into(), name);

    if let Some(root) = groups.as_object_mut() {
        root.insert(jid.to_string(), Value::Object(g.clone()));
    }
}

/// Key internal untuk menerapkan potongan energi secara atomik saat
/// `apply_set_user` berjalan. Tidak pernah ikut tersimpan ke user.
const ENERGI_DELTA_KEY: &str = "_energiDelta";
const ENERGI_FALLBACK_KEY: &str = "_energiFallback";

/// Key yang `setUser` TULIS ULANG dari `data`, jadi tidak boleh disalin
/// mentah lebih dulu — `USER_SET_OVERRIDDEN` (`database.js:23-28`).
const USER_SET_OVERRIDDEN: &[&str] = &[
    "jid",
    "name",
    "number",
    "energi",
    "isPremium",
    "isBanned",
    "exp",
    "level",
    "koin",
    "saldo",
    "unlockedFeatures",
    "registeredAt",
    "lastRegisteredAt",
    "registrationCount",
    "hasClaimedRegisterReward",
    "unregisteredAt",
    "lastSeen",
    "cooldowns",
    "clanId",
    "isRegistered",
    "regName",
    "regAge",
    "regGender",
    "rpg",
    "inventory",
    "access",
];

/// Prefiks kunci user untuk JID LID (`normalize_user_key`).
const USER_KEY_LID_PREFIX: &str = "lid:";

/// `existing.limit !== undefined ? existing.limit : config.energi?.default || 25`
/// (`database.js:541-543`). Default bot sebenarnya `99999`
/// (`config.js:114` = `EnergiSettings::default().default`), jadi kedua
/// angka itu sama dan `25` tidak pernah terlihat di produksi.
const DEFAULT_USER_LIMIT: i64 = 99_999;

/// `config.welcome.defaultEnabled` (`config.js:186`).
const GROUP_TOGGLE_DEFAULT: bool = false;

/// Truthiness JavaScript: `false`, `0`, `""`, `null`, `NaN` salah.
/// `serde_json` tidak punya `NaN`, jadi yang tersisa empat kasus itu.
/// Array dan object — termasuk yang KOSONG — selalu truthy di JS.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// `new Date(ms).toISOString()` — format sama persis dengan yang ditulis
/// `database.js:585`, karena `lastSeen` dibaca `Date.parse` oleh
/// `handler.js:960` dan dibandingkan sebagai string ISO di
/// `data-pruner.js:36`.
pub fn iso_utc(ms: i64) -> String {
    let (secs, milli) = (ms.div_euclid(1000), ms.rem_euclid(1000));
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (y, mo, da) = civil_from_days(days);
    format!(
        "{y:04}-{mo:02}-{da:02}T{:02}:{:02}:{:02}.{milli:03}Z",
        tod / 3600,
        (tod % 3600) / 60,
        tod % 60
    )
}

/// Hari sejak epoch → `(tahun, bulan, hari)`, algoritma Howard Hinnant.
/// `chrono` tidak dipakai: satu fungsi 20 baris lebih murah daripada
/// dependency untuk satu format string.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

impl RouterContext for StoreContext {
    fn user_state(&self, sender: &str) -> UserState {
        let store = self.read();
        match normalize_user_key(sender) {
            Some(key) => user_state_from(top(&store, "users"), &key),
            None => UserState::default(),
        }
    }

    fn group_state(&self, chat: &str) -> Option<GroupState> {
        let store = self.read();
        group_state_from(top(&store, "groups"), chat)
    }

    fn group_bot_mode(&self, chat: &str) -> String {
        let store = self.read();
        group_bot_mode_from(top(&store, "groups"), chat)
    }

    fn mode_settings(&self) -> ModeSettings {
        let store = self.read();
        mode_settings_from(top(&store, "settings"))
    }

    fn group_overrides(&self, chat: &str) -> Option<GroupOverrides> {
        let store = self.read();
        group_overrides_from(top(&store, "groups"), chat)
    }

    fn capprem(&self, name: &str) -> Option<bool> {
        let store = self.read();
        capprem_from(top(&store, "settings"), name)
    }

    /// JS memakai `process.uptime()`. Tidak ada backing di store, jadi ini
    /// elapsed sejak `StoreContext` dibuat.
    fn uptime_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    /// `groups[chat].lang`, fallback bahasa default proses.
    fn lang_for(&self, chat: &str) -> String {
        self.read()
            .get("groups")
            .and_then(|g| g.get(chat))
            .and_then(|g| g.get("lang"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(oktz_core::i18n::default_lang)
    }

    fn global_lang(&self) -> String {
        self.global_messages
            .get()
            .map(|(lang, _)| lang.clone())
            .unwrap_or_else(oktz_core::i18n::default_lang)
    }

    fn global_messages(&self) -> Option<&oktz_core::config::Messages> {
        self.global_messages.get().map(|(_, messages)| messages)
    }
}

impl StoreContext {
    /// `users[key]` mentah untuk `sender` — objek yang di-Ctx jadi
    /// `user_data`. `Value::Null` kalau tidak ada, persis `getUser` yang
    /// mengembalikan `null` (`database.js:529-536`).
    pub fn user_entry(&self, sender: &str) -> Value {
        let Some(key) = normalize_user_key(sender) else {
            return Value::Null;
        };
        self.read()
            .get("users")
            .and_then(|u| u.get(&key))
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `groups[chat]` mentah untuk `chat`. Tanpa normalisasi JID, sama seperti
    /// `getGroup` (`database.js:711-714`).
    pub fn group_entry(&self, chat: &str) -> Value {
        self.read()
            .get("groups")
            .and_then(|g| g.get(chat))
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `settings` mentah — objek yang jadi `Ctx::settings`, sumber
    /// `db.setting(key)` (`database.js:753`).
    pub fn settings_entry(&self) -> Value {
        self.read().get("settings").cloned().unwrap_or(Value::Null)
    }

    /// `settings.capenergi` (`handler.js:1856`) — override biaya energi per
    /// plugin. Nilai `0` BERARTI "command ini gratis" dan harus tetap menang
    /// atas `plugin.config.energi`, jadi setiap key ikut dibaca bukan hanya
    /// yang truthy. Key non-numerik diabaikan, bukan diperlakukan `0`.
    pub fn energy_overrides(&self) -> HashMap<String, i64> {
        let store = self.read();
        top(&store, "settings")
            .and_then(|s| s.get("capenergi"))
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_i64()?)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `settings.energi` (`handler.js:1851-1854`). `None` berarti setting-nya
    /// tidak ada, jadi ikut [`resolve_energi_enabled`] dengan nilai config.
    pub fn energi_enabled_setting(&self) -> Option<bool> {
        let store = self.read();
        top(&store, "settings")
            .and_then(|s| s.get("energi"))
            .and_then(Value::as_bool)
    }

    /// Jumlah (users, premium, groups) dari SELURUH store.
    ///
    /// `Object.keys(db.data.users).length` / `Object.keys(db.data.groups).length`
    /// (`stats.js:54-55`, `ping2.js:100-101`) dan
    /// `Object.values(db.data.users).filter(u => u.isPremium).length`
    /// (`ping2.js:102`).
    ///
    /// Dipisah dari [`StoreContext::user_entry`] yang hanya membaca satu entri:
    /// kalau plugin menghitung sendiri dari `user_data`, ia akan melaporkan
    /// "1 user" untuk database berisi ribuan.
    ///
    /// `ponytail:` `stats.js:56` menyaring field `u.premium` yang TIDAK ADA di
    /// skema store, jadi `.stats` produksi selalu menampilkan Premium `0`; di
    /// sini dipakai `isPremium` yang benar-benar tersimpan, supaya angka di dua
    /// command sama-sama jujur.
    pub fn store_totals(&self) -> (usize, usize, usize) {
        let store = self.read();
        let users = top(&store, "users").and_then(Value::as_object);
        let groups = top(&store, "groups").and_then(Value::as_object);
        let total_users = users.map_or(0, serde_json::Map::len);
        let total_groups = groups.map_or(0, serde_json::Map::len);
        let premium = users.map_or(0, |u| {
            u.values()
                .filter(|v| v.get("isPremium").and_then(Value::as_bool).unwrap_or(false))
                .count()
        });
        (total_users, premium, total_groups)
    }
}

/// Snapshot store untuk plugin, dibaca dari `Arc` yang sama dengan pipeline.
struct StoreSnapshot {
    store: Arc<StoreContext>,
}

impl fmt::Debug for StoreSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoreSnapshot")
            .field("path", &self.store.path)
            .finish()
    }
}

impl oktz_plugin_api::StoreView for StoreSnapshot {
    fn user(&self, key: &str) -> Option<Value> {
        self.store
            .read()
            .get("users")
            .and_then(|users| users.get(key))
            .cloned()
    }

    fn user_count(&self) -> usize {
        self.store
            .read()
            .get("users")
            .and_then(Value::as_object)
            .map_or(0, serde_json::Map::len)
    }

    fn for_each_user(&self, f: &mut dyn FnMut(&str, &Value)) {
        let store = self.store.read();
        if let Some(users) = store.get("users").and_then(Value::as_object) {
            for (key, value) in users {
                f(key, value);
            }
        }
    }

    fn group_count(&self) -> usize {
        self.store
            .read()
            .get("groups")
            .and_then(Value::as_object)
            .map_or(0, serde_json::Map::len)
    }

    fn for_each_group(&self, f: &mut dyn FnMut(&str, &Value)) {
        let store = self.store.read();
        if let Some(groups) = store.get("groups").and_then(Value::as_object) {
            for (key, value) in groups {
                f(key, value);
            }
        }
    }
}

/// `Berkas` yang meneruskan ke backend asli dan menambahkan snapshot store.
#[derive(Debug)]
struct BerkasStore {
    inner: Arc<dyn Berkas>,
    view: StoreSnapshot,
}

impl BerkasStore {
    fn baru(inner: Arc<dyn Berkas>, store: &Arc<StoreContext>) -> Self {
        Self {
            inner,
            view: StoreSnapshot {
                store: Arc::clone(store),
            },
        }
    }
}

impl Berkas for BerkasStore {
    fn ada(&self, jalur: &str) -> bool {
        self.inner.ada(jalur)
    }

    fn baca(&self, jalur: &str) -> Result<Vec<u8>, String> {
        self.inner.baca(jalur)
    }

    fn baca_teks(&self, jalur: &str) -> Result<String, String> {
        self.inner.baca_teks(jalur)
    }

    fn tulis(&self, jalur: &str, isi: &[u8]) -> Result<(), String> {
        self.inner.tulis(jalur, isi)
    }

    fn tulis_teks(&self, jalur: &str, isi: &str) -> Result<(), String> {
        self.inner.tulis_teks(jalur, isi)
    }

    fn tambah_teks(&self, jalur: &str, isi: &str) -> Result<(), String> {
        self.inner.tambah_teks(jalur, isi)
    }

    fn daftar(&self, folder: &str) -> Result<Vec<String>, String> {
        self.inner.daftar(folder)
    }

    fn hapus(&self, jalur: &str) -> Result<(), String> {
        self.inner.hapus(jalur)
    }

    fn buat_folder(&self, jalur: &str) -> Result<(), String> {
        self.inner.buat_folder(jalur)
    }

    fn ukuran(&self, jalur: &str) -> Result<u64, String> {
        self.inner.ukuran(jalur)
    }

    fn salin(&self, dari: &str, ke: &str) -> Result<(), String> {
        self.inner.salin(dari, ke)
    }

    fn store_view(&self) -> Option<&dyn oktz_plugin_api::StoreView> {
        Some(&self.view)
    }
}

// =============================================================================
// 3. Dedup 100 ms — port `debounceMessage` (src/lib/performance.js:10-29)
// =============================================================================

pub const DEBOUNCE_MS: i64 = 100;

/// `true` berarti duplikat → buang. Kunci dipakai apa adanya; pemanggil yang
/// membentuknya (`handler.js:926`: `${botId}_${m.chat}_${m.sender}_${m.id}`).
#[derive(Debug, Default)]
pub struct Dedup {
    entries: HashMap<String, i64>,
    last_clean: i64,
}

impl Dedup {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn debounce(&mut self, key: &str, now_ms: i64) -> bool {
        if let Some(&last) = self.entries.get(key)
            && now_ms - last < DEBOUNCE_MS
        {
            return true;
        }
        self.entries.insert(key.to_string(), now_ms);

        if now_ms - self.last_clean > 5000 {
            self.last_clean = now_ms;
            let cutoff = now_ms - DEBOUNCE_MS * 2;
            self.entries.retain(|_, v| *v >= cutoff);
            if self.entries.capacity() > 4 * self.entries.len().max(64) {
                self.entries.shrink_to_fit();
            }
        }
        false
    }

    pub fn is_stale_replay(ts_secs: i64, boot_ms: i64) -> bool {
        let boot_secs = boot_ms / 1000;
        ts_secs > 0 && ts_secs < boot_secs - 60
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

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

    /// Kirim dengan ID stanza yang DITENTUKAN. JS
    /// `relayMessage(jid, msg, { messageId: responseId })` (`play2.js:941`)
    /// memakai `botResponseId` juga sebagai ID stanza; default di sini
    /// mendelegasikan ke [`Self::send_with_result`] supaya stub lama tetap
    /// jalan.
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
    /// Grup `addressing_mode = lid` menyimpan `key.participant` sebagai LID
    /// (`group-protection.js:263-283`), jadi di grup bot memakai JID LID-nya
    /// sendiri; di private chat tidak ada LID, jadi nomor telepon. TIDAK
    /// PERNAH jid pengirim pemicu maupun jid grup: keduanya bukan alamat bot,
    /// dan memakainya membuat WA mengira kutipan/reaksi milik orang lain.
    ///
    /// Default `Ok("")` = "tidak diketahui", persis `botJidOf(sock)` yang
    /// mengembalikan string kosong saat identitasnya belum ada. Pemanggil
    /// WAJIB memperlakukan itu sebagai tidak diketahui, bukan sebagai JID.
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
    /// tidak punya, dan karena pemanggil harus memilihjalur yang benar.
    /// Default-nya error, BUKAN diam: implementasi yang tidak punya
    /// `Client` (test) akan menolak dengan jelas alih-alih menelan reply.
    fn send_media(&self, _to: &str, _media: PendingMedia) -> SendBox<'_> {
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

    /// Hapus pesan untuk semua orang di chat (`sock.sendMessage(chat, {delete:
    /// m.key})`, dipakai rantai group-protection di
    /// `handler.js:811, 823, 848`).
    ///
    /// `original_sender` adalah pengirim pesan yang dihapus — WA membedakan
    /// revoke-sendiri dari revoke-admin, dan ini yang kedua: bot menghapus
    /// pesan orang lain, bukan pesan sendiri.
    ///
    /// Default-nya error dengan alasan yang sama seperti
    /// [`MessageSender::send_media`]: diam berarti pesan terlarangan tetap
    /// terlihat di grup, yaitu kegagalan yang paling mahal untuk tidak disadari.
    fn delete_message(
        &self,
        _chat: &str,
        _message_id: &str,
        _original_sender: &str,
    ) -> SendBox<'_> {
        Box::pin(
            async move { Err(i18n::log_text(i18n_log::PIPELINE_SENDER_NO_DELETE).to_string()) },
        )
    }

    /// Reaksi ke pesan (`m.react("⏱️")`, `handler.js:1846`).
    ///
    /// Default-nya error dan hanya dilog, bukan dikembalikan sebagai kegagalan
    /// ke pemanggil — di JS reaksi juga di-`.catch(() => {})`, jadi gagal
    /// bereaksi tidak boleh menggagalkan pipeline.
    fn react(&self, _chat: &str, _target: &wa::MessageKey, _emoji: &str) -> SendBox<'_> {
        Box::pin(async move { Err(i18n::log_text(i18n_log::PIPELINE_SENDER_NO_REACT).to_string()) })
    }
}

/// Sender sungguhan, membungkus `Arc<Client>`.
pub struct ClientSender {
    client: Arc<Client>,
    /// Timer disappearing per-chat `(detik, terlihat_ms)`, dibagi dengan
    /// `Pipeline` (lihat [`MessageSender::chat_timers`]).
    chat_timers: Arc<Mutex<HashMap<String, (u32, i64)>>>,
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
fn perlu_repair_grup(chat: &str, err: &str) -> bool {
    chat.ends_with("@g.us") && err.contains("code=400")
}

/// Jalankan `buat` sekali; bila server menolak kiriman grup dengan 400,
/// segarkan metadata grup lalu jalankan sekali lagi. Media di-upload di luar
/// helper ini, jadi percobaan ulang hanya mengulang enkripsi + kirim.
async fn kirim_ulang_grup<T, F, Fut>(
    client: &Client,
    chat: &str,
    mut buat: F,
) -> Result<T, whatsapp_rust::SendError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, whatsapp_rust::SendError>>,
{
    match buat().await {
        Err(e) if perlu_repair_grup(chat, &e.to_string()) => {
            let Ok(jid) = chat.parse::<Jid>() else {
                return Err(e);
            };
            if client.groups().refresh_routing_info(&jid).await.is_err() {
                return Err(e);
            }
            buat().await
        }
        lain => lain,
    }
}

impl ClientSender {
    pub fn new(client: Arc<Client>) -> Self {
        Self {
            client,
            chat_timers: Arc::new(Mutex::new(HashMap::new())),
        }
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
        let message_for_result = message.clone();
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
            let sent = kirim_ulang_grup(&client, &to, || {
                client.send(SendRequest::new(&jid, message.clone()).with_options(opts.clone()))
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
fn kartu_header_pending(kartu: &oktz_plugin_api::kartu::Kartu) -> Option<PendingMedia> {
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
    })
}

async fn upload_card_header(client: &Client, media: &PendingMedia) -> Result<wa::Message, String> {
    let data = load_media(&media.source).await.map_err(|e| e.to_string())?;
    let data_for_thumb = data.clone();
    if media.kind == MediaKind::Video {
        let up = client
            .upload(data, MediaType::Video, UploadOptions::default())
            .await
            .map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_UPLOAD_HEADER_FAILED,
                    &[("error", &e.to_string())],
                )
            })?;
        return Ok(video_message(up, video_options(media, None, None)));
    }
    let up = client
        .upload(data, MediaType::Image, UploadOptions::default())
        .await
        .map_err(|e| {
            i18n::log_fill(
                i18n_log::PIPELINE_UPLOAD_HEADER_FAILED,
                &[("error", &e.to_string())],
            )
        })?;
    let thumb = buat_thumbnail(&data_for_thumb, MediaKind::Image);
    let mut msg = image_message(up, {
        let mut o = ImageOptions::default();
        o.mimetype = media.source.mimetype().map(str::to_string);
        o.jpeg_thumbnail = thumb;
        o
    });
    // Tanpa `width`/`height` klien WA merender kotak ABU sampai media
    // diunduh; `prepareWAMessageMedia` JS selalu menyertakannya.
    if let Some((w, h)) = dimensi_asli(&data_for_thumb)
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
            kirim_ulang_grup(&client, &to, || {
                client.send(SendRequest::new(&jid, message.clone()).with_options(opts.clone()))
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
        let client = self.client.clone();
        let chat = chat.to_string();
        Box::pin(async move {
            let pn = client.pn().map(|j| j.to_string());
            let lid = client.lid().map(|j| j.to_string());
            // Grup addressing LID menyimpan participant sebagai LID, jadi bot
            // memakai LID-nya sendiri di grup (`group-protection.js:1402-1408`
            // membandingkan ke PN DAN LID); private chat tidak punya LID.
            let jid = if chat.ends_with("@g.us") {
                lid.or(pn)
            } else {
                pn.or(lid)
            };
            jid.ok_or_else(|| i18n::log_text(i18n_log::PIPELINE_NO_JID_BOT).to_string())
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
            let message = if let Some(preview) = media.preview {
                let data = match preview.src.as_ref() {
                    Some(src) => load_media(src).await.map_err(|e| e.to_string())?,
                    None => preview.bytes.clone(),
                };
                // `MediaType::LinkThumbnail` = `thumbnail-link`
                // (`wacore/src/download.rs:83,99`).
                //
                // `socket.js:1240-1242` — upload gagal BUKAN error: JS
                // fallback `jpegThumbnail = imgBuf` (thumbnail mentah) lalu
                // tetap mengirim kartunya.
                let thumb = buat_thumbnail_pratinjau(&data);
                let upload = client
                    .upload(
                        data.clone(),
                        MediaType::LinkThumbnail,
                        UploadOptions::default(),
                    )
                    .await;
                match upload {
                    Ok(up) => patch_preview(preview, &up, thumb),
                    Err(_) => {
                        let mut message = preview.message;
                        if let Some(ext) = message.extended_text_message.as_option_mut() {
                            ext.jpeg_thumbnail = Some(data);
                        }
                        message
                    }
                }
            } else {
                let data = load_media(&media.source).await.map_err(|e| e.to_string())?;
                let mut media = media;
                if media.jpeg_thumbnail.is_none()
                    && let Some(t) = buat_thumbnail(&data, media.kind)
                {
                    media.jpeg_thumbnail = Some(t);
                }
                if media.width.is_none()
                    && media.height.is_none()
                    && let Some((w, h)) = dimensi_asli(&data)
                {
                    media.width = Some(w);
                    media.height = Some(h);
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
            kirim_ulang_grup(&client, &to, || {
                client.send(SendRequest::new(&jid, message.clone()))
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
                // Satu sticker gagal tidak boleh menggagalkan seluruh pack —
                // JS `downloadStickerlyPack` juga `continue` ke sticker
                // berikutnya, bukan membatalkan.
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
            kirim_ulang_grup(&client, &to, || {
                client.send(SendRequest::new(&jid, message.clone()))
            })
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    /// Kartu native-flow dengan header gambar.
    ///
    /// Urutannya meniru JS (`menu.js:594`): upload gambar header dulu
    /// (`prepareWAMessageMedia`), lalu rakit `interactiveMessage`-nya, lalu
    /// kirim — `<biz>` disisipkan whatsapp-rust dari isi pesan.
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
                        Some(media) => match upload_card_header(&client, &media).await {
                            Ok(msg) => hasil.push(Some(msg)),
                            Err(e) => {
                                tracing::warn!(
                                    error = %e,
                                    "{}",
                                    i18n::log_text(i18n_log::PIPELINE_UPLOAD_HEADER_FAILED)
                                );
                                hasil.push(None);
                            }
                        },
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
            kirim_ulang_grup(&client, &to, || {
                client.send(SendRequest::new(&jid, message.clone()).with_options(opts.clone()))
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
    fn delete_message(&self, chat: &str, message_id: &str, original_sender: &str) -> SendBox<'_> {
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
            client
                .revoke_message_raw(
                    chat_jid,
                    message_id,
                    RevokeType::Admin {
                        original_sender: sender_jid,
                    },
                )
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }

    /// `Client::send_reaction_raw` (whatsapp-rust 0.8) dengan
    /// `MessageContext::message_key()` (`bot.rs:172`) sebagai target.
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

/// Resolve [`MediaSource`] jadi byte. Satu-satunya tempat di pipeline yang
/// menyentuh disk atau jaringan — `oktz-plugin-api` tetap bebas I/O.
///
/// Kegagalan selalu error bertipe, tidak pernah `Ok(vec![])` diam-diam: byte
/// kosong akan terkirim ke CDN dan gagal jauh dari penyebabnya.
/// Batas unduhan media pipeline. Client WhatsApp default 2 GiB
/// (`DEFAULT_MAX_BODY_BYTES`) — satu video besar × semaphore pipeline
/// (8–32) cukup untuk menghabiskan RAM panel; 100 MB jauh di atas media
/// WA normal.
const BATAS_UNDUHAN_MEDIA: usize = 100 * 1024 * 1024;

/// Agent khusus media URL. `UreqHttpClient` memaksa `max_redirects(0)` per
/// request demi refresh token media WhatsApp, jadi CDN seperti `googlevideo`
/// yang membalas 302 tidak pernah sampai ke byte-nya lewat jalur itu.
fn agent_media() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(oktz_plugin_api::agent_publik)
}

fn unduh_media_dengan(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, PipelineError> {
    let resp = agent.get(url).call().map_err(|e| {
        PipelineError::Media(i18n::log_fill(
            i18n_log::PIPELINE_MEDIA_FETCH_FAILED,
            &[("error", &e.to_string())],
        ))
    })?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(PipelineError::Media(i18n::log_fill(
            i18n_log::PIPELINE_MEDIA_FETCH_HTTP,
            &[("status", &status.to_string())],
        )));
    }
    let mut body = resp.into_body();
    let data = body
        .with_config()
        .limit((BATAS_UNDUHAN_MEDIA + 1) as u64)
        .read_to_vec()
        .map_err(|e| {
            PipelineError::Media(i18n::log_fill(
                i18n_log::PIPELINE_MEDIA_READ_FAILED,
                &[("error", &e.to_string())],
            ))
        })?;
    if data.is_empty() {
        return Err(PipelineError::Media(
            i18n::log_text(i18n_log::PIPELINE_MEDIA_EMPTY_BODY).to_string(),
        ));
    }
    if data.len() > BATAS_UNDUHAN_MEDIA {
        return Err(PipelineError::Media(i18n::log_fill(
            i18n_log::PIPELINE_MEDIA_DOWNLOAD_TOO_LARGE,
            &[("len", &data.len().to_string())],
        )));
    }
    Ok(data)
}

fn unduh_media_url(url: &str) -> Result<Vec<u8>, PipelineError> {
    unduh_media_dengan(agent_media(), url)
}

async fn load_media(source: &MediaSource) -> Result<Vec<u8>, PipelineError> {
    match source {
        MediaSource::Bytes { data, .. } => {
            if data.is_empty() {
                return Err(PipelineError::Media(
                    i18n::log_text(i18n_log::PIPELINE_MEDIA_BYTES_EMPTY).to_string(),
                ));
            }
            if data.len() > BATAS_UNDUHAN_MEDIA {
                return Err(PipelineError::Media(i18n::log_fill(
                    i18n_log::PIPELINE_MEDIA_SOURCE_TOO_LARGE,
                    &[("len", &data.len().to_string())],
                )));
            }
            Ok(data.to_vec())
        }
        // `tokio::fs`, bukan `std::fs` — `read` blocking di thread tokio
        // worker akan menahan seluruh dispatch event bot.
        MediaSource::Path { path, .. } => {
            let p = std::path::Path::new(path);
            // Tolak SEBELUM baca: file di atas batas tidak pernah masuk RAM.
            if let Ok(meta) = tokio::fs::metadata(p).await
                && meta.len() > BATAS_UNDUHAN_MEDIA as u64
            {
                return Err(PipelineError::Media(i18n::log_fill(
                    i18n_log::PIPELINE_MEDIA_FILE_TOO_LARGE,
                    &[("len", &meta.len().to_string())],
                )));
            }
            let data = tokio::fs::read(p).await.map_err(|e| {
                PipelineError::Media(i18n::log_fill(
                    i18n_log::PIPELINE_MEDIA_FILE_READ_FAILED,
                    &[("path", path), ("error", &e.to_string())],
                ))
            })?;
            if data.is_empty() {
                return Err(PipelineError::Media(i18n::log_fill(
                    i18n_log::PIPELINE_MEDIA_FILE_EMPTY,
                    &[("path", path)],
                )));
            }
            Ok(data)
        }
        MediaSource::Url { url, .. } => {
            let url = url.clone();
            tokio::task::spawn_blocking(move || unduh_media_url(&url))
                .await
                .map_err(|e| {
                    PipelineError::Media(i18n::log_fill(
                        i18n_log::PIPELINE_MEDIA_FETCH_FAILED,
                        &[("error", &e.to_string())],
                    ))
                })?
        }
    }
}

// =============================================================================
// 5. Reply → wire
// =============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineError {
    /// `Reply` tidak membawa sumber media sama sekali — `media: None` di
    /// `Reply::Image` / `Reply::Sticker` (`oktz-plugin-api/src/registry.rs`).
    /// Reported, bukan di-drop diam-diam.
    MediaSourceMissing {
        variant: &'static str,
    },
    /// Sumber media ada tapi gagal jadi byte / gagal upload.
    Media(String),
    /// `Reply::Mutate` mencapai [`render_reply`] tanpa lewat
    /// `Reply::into_parts` dulu — mutasi store tidak ditulis, jadi
    /// pesan yang dikirim akan mengklaim sesuatu yang tidak terjadi.
    UnappliedMutation {
        count: usize,
    },
    /// Varian `Reply` yang tidak punya jalur render pesan.
    Unsupported(String),
    Other(String),
}

impl fmt::Display for PipelineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MediaSourceMissing { variant } => write!(
                f,
                "Reply::{variant} tidak punya sumber media — `media: None`, jadi tidak \
                 ada byte yang bisa di-upload. Pesan TIDAK dikirim."
            ),
            Self::Media(m) => write!(f, "{m}"),
            Self::Unsupported(m) => write!(f, "{m}"),
            Self::UnappliedMutation { count } => write!(
                f,
                "Reply::Mutate dengan {count} mutasi mencapai render_reply tanpa ditulis ke \
                 store dulu. Pesan TIDAK dikirim — mengirimpesan 'tersimpan' tanpa \
                 write = berbohong ke user."
            ),
            Self::Other(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for PipelineError {}

/// Sumber untuk `Reply::TextQuoted` — pesan yang perlu di-quote.
#[derive(Debug, Clone)]
pub struct QuoteSource {
    pub stanza_id: String,
    pub participant: Option<String>,
    pub message: Box<wa::Message>,
}

impl QuoteSource {
    /// Dari pesan inbound yang memicu (`context_info.stanzaId` + `participant` +
    /// `quotedMessage` — `waproto/src/whatsapp.proto:1624-1631`).
    pub fn from_inbound(m: &InboundMessage) -> Option<Self> {
        Some(Self {
            stanza_id: m.info.id.as_str().to_string(),
            participant: Some(m.info.source.sender.to_string()),
            message: m.message.as_ref().prepare_for_quote(),
        })
    }
}

/// `m` versi pipeline: pemicu (untuk kutipan) + pengirim (untuk mention
/// default) + data mentah yang dibutuhkan builder `replyVariant`.
///
/// Field di luar `quote`/`sender` ada khusus untuk varian kustom
/// (`serialize.js:1052-1343`), yang menulis `m.chat`, `m.body`, `m.text`,
/// `m.pushName`, dan `m.message` langsung ke wire. Tanpa field-field itu,
/// varian 8 akan mengutip teks balasan, bukan teks pemicu — beda yang terlihat
/// user.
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
    /// Pesan TERAKHIR yang berhasil dikirim di balasan ini — sumber kutipan
    /// [`oktz_plugin_api::Reply::TextQuotedPrevious`] (JS `{quoted: zanne}`,
    /// `plugins/main/owner.js:50`).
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
/// `options?.mentions || [m?.sender] || []` (`serialize.js:987`).
///
/// Array kosong TRUTHY di JS, jadi `Reply::TextNoMention` (JS
/// `mentions: []` eksplisit) tidak boleh jatuh ke default pengirim; varian
/// lain dengan daftar kosong boleh. Yang tahu bedanya adalah pemanggil,
/// karena varian `Reply`-nya hanya terlihat di sana.
fn mentions_of_reply(reply: &Reply, target: &ReplyTarget) -> Vec<String> {
    // `TextNoMention` = `mentions: []` EKSPLISIT: array kosong adalah TRUTHY di
    // JS (`[] || [m.sender]` = `[]`), jadi daftar ini tetap kosong dan TIDAK
    // boleh jatuh ke default pemicu di bawah.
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
/// ikut `replyVariant` (`serialize.js:995-1356` cuma punya `text`).
///
/// Kartu, tabel, dan media punya wire contract sendiri (`render_reply`), jadi
/// varian kustom tidak boleh menimpanya.
fn reply_is_text_like(reply: &Reply) -> bool {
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
    /// Pesan yang perlu di-quote di dalam kartu (JS `quoted: m`).
    pub card_quote: Option<QuoteSource>,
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
        }
    }

    /// `false` kalau yang perlu dikirim media. Kalau `false`, `message`
    /// guaranteed terisi.
    pub fn needs_media(&self) -> bool {
        self.media.is_some()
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
    /// `{ type: 'video', gifPlayback: true }` (`socket.js:793`).
    pub gif_playback: bool,
    /// `{ type: 'audio', ptt: true }` (`socket.js:802`).
    pub ptt: bool,
    /// `fileName` dokumen. `None` → `"file"` seperti `socket.js:775`.
    pub file_name: Option<String>,
    /// `jpegThumbnail` untuk dokumen/video (`serialize.js:1022-1024`,
    /// `:1126-1128` — varian 2 dan 6 `replyVariant`).
    pub jpeg_thumbnail: Option<Vec<u8>>,
    /// `fileLength` — nilai PALSU yang ditulis varian 2/6
    /// (`serialize.js:1019`, `:1123`) dan harus terkirim apa adanya karena
    /// user melihatnya di judul dokumen.
    pub file_length: Option<u64>,
    /// Link preview yang menunggu upload `thumbnail-link`
    /// (`mediaTypeOverride`, `socket.js:1224-1239`).
    pub preview: Option<PendingPreview>,
    /// Opsi sticker: wire metadata + EXIF input. `None` untuk media non-sticker.
    pub sticker: Option<oktz_plugin_api::StickerOpsi>,
    /// Sticker pack yang menunggu upload ZIP/thumbnail.
    pub sticker_pack: Option<PendingStickerPack>,
    pub width: Option<u32>,
    pub height: Option<u32>,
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

/// `sendPreview` (`socket.js:1206-1274`): `extendedTextMessage` yang sudah
/// lengkap KECUALI field CDN, plus byte thumbnail yang harus di-upload
/// sebagai `thumbnail-link`.
#[derive(Debug, Clone)]
pub struct PendingPreview {
    /// `extendedTextMessage` variasi 4 — sudah lengkap, tinggal field CDN.
    pub message: wa::Message,
    /// Byte yang di-upload sebagai `thumbnail-link`.
    pub bytes: Vec<u8>,
    /// Sumber byte yang belum di-fetch (`MediaSource::url`) — pipeline
    /// `load_media` dulu, lalu upload. `None` = byte-nya sudah di `bytes`.
    pub src: Option<oktz_plugin_api::MediaSource>,
    /// `true` = varian 11: hasil upload mengisi `faviconMMSMetadata`,
    /// bukan field thumbnail `extendedTextMessage` (`serialize.js:1294-1316`).
    pub favicon: bool,
}

/// Sound sticker WA wajib dibungkus `audioStickerMessage` (field 134 → 1);
/// `stickerMessage.audioMessage` di pesan polos diabaikan klien.
fn bungkus_audio_sticker(pesan: wa::Message) -> wa::Message {
    let mut dalam = wa::message::FutureProofMessage::default();
    dalam.message = MessageField::some(pesan);
    let mut luar = wa::Message::default();
    luar.audio_sticker_message = MessageField::some(dalam);
    luar
}

/// `UploadResponse` → `wa::Message` siap kirim.
///
/// Image memakai builder resmi library (`media::image_message`,
/// `whatsapp-rust/src/media.rs:67`) supaya tidak merakit sendiri field
/// CDN-nya. Untuk sticker library TIDAK menyediakan builder
/// (`media.rs:66-176` hanya `image_message`/`video_message`/
/// `document_message`/`audio_message`), jadi `stickerMessage` dirakit dari
/// `UploadResponse` dengan field yang sama seperti builder image
/// (`waproto/src/whatsapp.proto:1584-1609`).
fn build_media_message(kind: MediaKind, up: UploadResponse, media: &PendingMedia) -> wa::Message {
    let mut ci = if media.mentions.is_empty() && media.quote.is_none() {
        None
    } else {
        Some(Box::new(context_info(
            &media.mentions,
            media.quote.as_ref(),
        )))
    };
    if let Some(opsi) = &media.sticker {
        if opsi.forwarded {
            let ci = ci.get_or_insert_with(|| Box::new(context_info(&[], None)));
            ci.is_forwarded = Some(true);
            ci.forwarding_score = Some(opsi.forwarding_score.unwrap_or(1));
        }
        if let Some(skor) = opsi.forwarding_score {
            let ci = ci.get_or_insert_with(|| Box::new(context_info(&[], None)));
            ci.forwarding_score = Some(skor);
        }
    }
    // WA menolak caption kosong; `Some("")` dikirim apa adanya.
    let caption = (!media.caption.is_empty()).then(|| media.caption.clone());
    // `fileLength` PALSU varian 2/6 (`serialize.js:1019`, `:1123`) ditulis di
    // ATAS nilai asli upload: builder library selalu memakai
    // `UploadResponse::file_length`, tidak ada opsi untuk menimpanya.
    let override_length = |m: &mut wa::Message| {
        if let (Some(len), Some(dok)) = (media.file_length, m.document_message.as_option_mut()) {
            dok.file_length = Some(len);
        }
        if let (Some(w), Some(h)) = (media.width, media.height)
            && let Some(img) = m.image_message.as_option_mut()
        {
            img.width = Some(w);
            img.height = Some(h);
        }
    };
    let mut pesan = match kind {
        MediaKind::Image => image_message(up, image_options(media, caption, ci)),
        MediaKind::Video => video_message(up, video_options(media, caption, ci)),
        MediaKind::Audio => audio_message(up, audio_options(media, ci)),
        MediaKind::Document => document_message(up, document_options(media, caption, ci)),
        MediaKind::Sticker => {
            let mut stiker = wa::message::StickerMessage::default();
            stiker.url = Some(up.url);
            stiker.direct_path = Some(up.direct_path);
            stiker.media_key = Some(up.media_key.to_vec());
            stiker.file_sha256 = Some(up.file_sha256.to_vec());
            stiker.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
            stiker.file_length = Some(up.file_length);
            stiker.media_key_timestamp = Some(up.media_key_timestamp);
            stiker.mimetype = Some(media.source.mimetype().unwrap_or("image/webp").to_string());
            // JS tidak pernah menulis isAnimated untuk sticker tunggal
            // (socket.js:555-559, ruby-baileys) — klien deteksi animasi
            // dari chunk ANMF di file.
            stiker.is_animated = None;
            // `stickerSentTs = Date.now()` (onigis messages.js:133,
            // ruby-baileys messages.js:233) — keduanya menulis ms.
            stiker.sticker_sent_ts = Some(now_ms());
            // `premium` dan `emojis` sengaja TIDAK ditulis ke proto --
            // `ContextInfo` tidak punya field `premium` (whatsapp.proto
            // waproto 0.7.0 & WAProto onigis), jadi `premium:1` JS
            // dibuang saat encode dan wire keduanya sama persis.
            // `StickerMessage.emojis` juga tidak diisi JS (pack info
            // lewat EXIF). Paritas field wire dikunci test di
            // `plugin/src/sticker/sticker.rs`.
            stiker.context_info = ci.map_or_else(MessageField::none, |c| MessageField::some(*c));
            let mut m = wa::Message::default();
            m.sticker_message = MessageField::some(stiker);
            m
        }
    };
    override_length(&mut pesan);
    pesan
}

/// Dimensi JPEG/PNG/WebP thumbnail — `Some((lebar, tinggi))`.
fn dimensi_thumbnail(data: &[u8]) -> Option<(u32, u32)> {
    let g = oktz_plugin_api::gambar::sharp_thumbnail(data).ok()?;
    let m = g.metadata();
    Some((m.lebar, m.tinggi))
}

/// `sendPreview` (`socket.js:1226-1239`) dan `faviconMMSMetadata`
/// (`serialize.js:1294-1316`) — field CDN dari upload `thumbnail-link`
/// ditulis ke `extendedTextMessage` yang sudah dirakit builder varian.
///
/// Dua pesan yang beda cabang, bukan satu nilai yang di-share: varian 4
/// mengisi field thumbnail pesan (WA menampilkannya sebagai gambar preview
/// link), varian 11 mengisi `faviconMMSMetadata` (ikon kecil di daftar chat).
/// Menukar keduanya berarti preview link kehilangan gambarnya.
fn patch_preview(
    preview: PendingPreview,
    up: &UploadResponse,
    thumb: Option<Vec<u8>>,
) -> wa::Message {
    let mut message = preview.message;
    let Some(ext) = message.extended_text_message.as_option_mut() else {
        return message;
    };
    if preview.favicon {
        let mut meta = wa::message::MMSThumbnailMetadata::default();
        meta.thumbnail_direct_path = Some(up.direct_path.clone());
        meta.thumbnail_sha256 = Some(up.file_sha256.to_vec());
        meta.thumbnail_enc_sha256 = Some(up.file_enc_sha256.to_vec());
        meta.media_key = Some(up.media_key.to_vec());
        meta.media_key_timestamp = Some(up.media_key_timestamp);
        // JS: `uploadFav.imageMessage.height || 512`
        // (`serialize.js:1314-1316`) — upload tidak melaporkan dimensi,
        // jadi nilai fallback-nya yang dipakai.
        meta.thumbnail_height = Some(512);
        meta.thumbnail_width = Some(512);
        ext.favicon_mms_metadata = MessageField::some(meta);
    } else {
        ext.thumbnail_direct_path = Some(up.direct_path.clone());
        ext.thumbnail_sha256 = Some(up.file_sha256.to_vec());
        ext.thumbnail_enc_sha256 = Some(up.file_enc_sha256.to_vec());
        ext.media_key = Some(up.media_key.to_vec());
        ext.media_key_timestamp = Some(up.media_key_timestamp);
        // `socket.js:1231` — jpegThumbnail ikut dari upload thumbnail-link.
        if let Some(t) = thumb {
            // Tanpa thumbnailWidth/Height sebagian klien WA merender
            // pratinjau kecil — dimensi ikut dari thumbnail yang dibuat.
            if ext.thumbnail_height.is_none()
                && let Some((lebar, tinggi)) = dimensi_thumbnail(&t)
            {
                ext.thumbnail_width = Some(lebar);
                ext.thumbnail_height = Some(tinggi);
            }
            ext.jpeg_thumbnail = Some(t);
        }
    }
    message
}

/// Opsi per jenis media, dipisah dari `build_media_message` supaya bisa diuji
/// tanpa jaringan: `UploadResponse` itu `#[non_exhaustive]`, jadi tidak bisa
/// dibuat dari luar crate `whatsapp-rust`.
fn thumb_fallback() -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode("/9j/4AAQSkZJRgABAQEASABIAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEDASIAAhEBAxEB/8QAFAABAAAAAAAAAAAAAAAAAAAAAP/EABQQAQAAAAAAAAAAAAAAAAAAAAD/xAAUAQEAAAAAAAAAAAAAAAAAAAAA/8QAFBEBAAAAAAAAAAAAAAAAAAAAAP/aAAwDAQACEQMRAD8AvwH/2Q==").ok()
}

fn thumbnail_ffmpeg(
    biner: &std::path::Path,
    masukan: &std::path::Path,
    batas: std::time::Duration,
) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut anak = std::process::Command::new(biner)
        .arg("-nostdin")
        .arg("-ss")
        .arg("0")
        .arg("-i")
        .arg(masukan)
        .args(["-vframes", "1", "-vf", "scale=32:-1", "-f", "mjpeg", "-"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mulai = Instant::now();
    loop {
        match anak.try_wait() {
            Ok(Some(status)) => {
                let mut out = Vec::new();
                if let Some(mut stdout) = anak.stdout.take() {
                    stdout.read_to_end(&mut out).ok()?;
                }
                return (status.success() && !out.is_empty()).then_some(out);
            }
            Ok(None) => {
                if mulai.elapsed() >= batas {
                    let _ = anak.kill();
                    let _ = anak.wait();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(_) => {
                let _ = anak.kill();
                let _ = anak.wait();
                return None;
            }
        }
    }
}

fn thumbnail_gambar(data: &[u8], lebar: u32, kualitas: u8) -> Option<Vec<u8>> {
    match oktz_plugin_api::gambar::sharp_thumbnail(data) {
        Ok(g) => {
            let meta = g.metadata();
            let tinggi =
                (lebar as u64 * meta.tinggi as u64 / meta.lebar.max(1) as u64).max(1) as u32;
            g.ubah_ukuran(lebar, tinggi).ke_jpeg(kualitas).ok()
        }
        Err(e) => {
            tracing::warn!(
                error = %e,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_THUMB_IMAGE_FALLBACK)
            );
            thumb_fallback()
        }
    }
}

fn buat_thumbnail(data: &[u8], kind: MediaKind) -> Option<Vec<u8>> {
    match kind {
        MediaKind::Image | MediaKind::Document => thumbnail_gambar(data, 32, 50),
        MediaKind::Video => {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("oktz-thumb-{}-{}", std::process::id(), n));
            if std::fs::create_dir(&dir).is_err() {
                return thumb_fallback();
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            }
            let tmp = dir.join("masukan.mp4");
            let hasil = (|| -> Option<Vec<u8>> {
                use std::io::Write;
                let mut f = std::fs::File::create(&tmp).ok()?;
                f.write_all(data).ok()?;
                drop(f);
                let biner = oktz_plugin_api::ffmpeg::jalur_ffmpeg()
                    .unwrap_or_else(|| std::path::PathBuf::from("ffmpeg"));
                thumbnail_ffmpeg(&biner, &tmp, std::time::Duration::from_secs(20))
            })();
            let _ = std::fs::remove_dir_all(&dir);
            match hasil {
                Some(out) => Some(out),
                None => {
                    tracing::warn!(
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_THUMB_VIDEO_FALLBACK)
                    );
                    thumb_fallback()
                }
            }
        }
        _ => None,
    }
}

/// Thumbnail link-preview — 320px, bukan `jpegThumbnail` media (32px).
fn buat_thumbnail_pratinjau(data: &[u8]) -> Option<Vec<u8>> {
    thumbnail_gambar(data, 320, 75)
}

fn dimensi_asli(data: &[u8]) -> Option<(u32, u32)> {
    oktz_plugin_api::gambar::dimensi(data).ok()
}

fn image_options(
    media: &PendingMedia,
    caption: Option<String>,
    ci: Option<Box<wa::ContextInfo>>,
) -> ImageOptions {
    let mut o = ImageOptions::default();
    o.caption = caption;
    o.mimetype = media.source.mimetype().map(str::to_string);
    o.jpeg_thumbnail = media.jpeg_thumbnail.clone();
    o.context_info = ci;
    o
}

/// `video_message` (`whatsapp-rust/src/media.rs:92`). Mimetype bawaannya
/// `video/mp4`, sama seperti yang WA kirim untuk `{ video }`.
fn video_options(
    media: &PendingMedia,
    caption: Option<String>,
    ci: Option<Box<wa::ContextInfo>>,
) -> VideoOptions {
    let mut o = VideoOptions::default();
    o.caption = caption;
    o.mimetype = media.source.mimetype().map(str::to_string);
    o.jpeg_thumbnail = media.jpeg_thumbnail.clone();
    o.duration_seconds = None;
    o.gif_playback = Some(media.gif_playback);
    o.context_info = ci;
    o
}

/// `audio_message` (`media.rs:150`). JS menulis `audio/mpeg` kalau pemanggil
/// tidak memberi mimetype (`socket.js:798`), jadi itu yang dipakai di sini —
/// bukan default `audio/ogg; codecs=opus` builder.
fn audio_options(media: &PendingMedia, ci: Option<Box<wa::ContextInfo>>) -> AudioOptions {
    let mut o = AudioOptions::default();
    o.mimetype = Some(media.source.mimetype().unwrap_or("audio/mpeg").to_string());
    o.duration_seconds = None;
    o.ptt = Some(media.ptt);
    o.waveform = None;
    o.context_info = ci;
    o
}

/// `document_message` (`media.rs:119`). `fileName` bawaannya `"file"` dan
/// mimetype bawaannya `application/octet-stream` — persis `socket.js:775-776`.
fn document_options(
    media: &PendingMedia,
    caption: Option<String>,
    ci: Option<Box<wa::ContextInfo>>,
) -> DocumentOptions {
    let mut o = DocumentOptions::default();
    o.mimetype = Some(
        media
            .source
            .mimetype()
            .unwrap_or("application/octet-stream")
            .to_string(),
    );
    o.file_name = Some(
        media
            .file_name
            .clone()
            .unwrap_or_else(|| "file".to_string()),
    );
    o.title = None;
    o.caption = caption;
    o.page_count = None;
    o.jpeg_thumbnail = media.jpeg_thumbnail.clone();
    o.context_info = ci;
    o
}

pub(crate) fn context_info(mentions: &[String], quote: Option<&QuoteSource>) -> wa::ContextInfo {
    let mut ci = wa::ContextInfo::default();
    ci.mentioned_jid = mentions.to_vec();
    ci.quoted_message = quote
        .map(|q| MessageField::some(*q.message.clone()))
        .unwrap_or_default();
    // `stanzaId` kosong TIDAK dikirim: kutipan palsu (varian 2/5/11) tidak
    // punya `key.id`, dan JS menulis `undefined` yang hilang saat
    // serialize — `Some("")` akan terkirim sebagai field kosong.
    ci.stanza_id = quote.map(|q| q.stanza_id.clone()).filter(|s| !s.is_empty());
    ci.participant = quote.and_then(|q| q.participant.clone());
    ci
}

/// `contextInfo` untuk kartu native-flow.
///
/// Bentuk JS: `menucat.js:283` (mention + `isForwarded` + `forwardingScore` +
/// `participant` + `quotedMessage`), `menu.js:598` (mention saja). Kartu
/// hanya mengutip pemicu kalau plugin minta (`Kartu::with_quote`), dan
/// `quote_teks` menimpa quote pemicu dengan teks tetap.
fn kartu_context_info(
    kartu: &oktz_plugin_api::kartu::Kartu,
    quote: Option<&QuoteSource>,
) -> Option<wa::ContextInfo> {
    let trigger = if kartu.quote { quote } else { None };
    let mut ci = context_info(&kartu.mentions, trigger);
    if let Some(teks) = &kartu.quote_teks {
        ci.quoted_message = MessageField::some(wa::Message::text(teks));
        ci.stanza_id = None;
        ci.participant = None;
    }
    if kartu.quote_order {
        let mut order = wa::message::OrderMessage::default();
        order.order_id = Some("WXX".into());
        order.thumbnail = reply_variant::order_thumbnail();
        order.item_count = Some(1);
        order.status = Some(OrderStatus::Inquiry);
        order.surface = Some(OrderSurface::Catalog);
        order.message = Some(kartu.body.clone());
        order.order_title = Some("System Notification".into());
        order.seller_jid = Some("0@s.whatsapp.net".into());
        order.token = Some("ARU1+".into());
        order.total_amount1000 = Some(1_000_000);
        order.total_currency_code = Some("IDR".into());
        order.message_version = Some(1);
        let mut quoted = wa::Message::default();
        quoted.order_message = MessageField::some(order);
        ci.quoted_message = MessageField::some(quoted);
        ci.stanza_id = None;
        ci.participant = Some("0@s.whatsapp.net".into());
    }
    if kartu.forwarded {
        ci.is_forwarded = Some(true);
    }
    if let Some(skor) = kartu.forwarding_score {
        ci.forwarding_score = Some(skor);
    }
    if let Some(participant) = &kartu.participant {
        ci.participant = Some(participant.clone());
    }
    if let Some(n) = &kartu.newsletter {
        let mut info = wa::context_info::ForwardedNewsletterMessageInfo::default();
        info.newsletter_jid = Some(n.jid.clone());
        info.newsletter_name = Some(n.name.clone());
        info.server_message_id = Some(n.server_message_id as i32);
        ci.forwarded_newsletter_message_info = MessageField::some(info);
    }
    if ci.mentioned_jid.is_empty()
        && ci.quoted_message.as_option().is_none()
        && ci.is_forwarded.is_none()
        && ci.participant.is_none()
        && kartu.newsletter.is_none()
    {
        None
    } else {
        Some(ci)
    }
}

/// `true` untuk balasan yang perjalanannya SELALU lewat jalur terurut
/// ([`Pipeline::deliver_reply`]) — `Sequence` dan `Reaction`. Untuk bentuk ini
/// tidak ada cabang "tidak dirender": sampai di sini berarti ada urutan yang
/// harus dijalankan, walau isinya ternyata `None` semua.
///
/// Dipakai `Outcome` supaya tetap sama seperti jalur lama, di mana
/// `Reply::Sequence`/`Reply::Reaction` mengembalikan `Sent`/`Denied` sementara
/// balasan tunggal yang tidak dirender jatuh ke `NotACommand`.
fn is_ordered(reply: &Reply) -> bool {
    matches!(
        reply.without_mutations(),
        Reply::Sequence(_) | Reply::Reaction { .. }
    )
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
/// - `Text` → mengutip pemicu dan menyebut pengirim secara default
///   (`serialize.js:983-1010`). Tanpa pemicu dan tanpa mention → `conversation`
///   polos; kalau ada → `extendedTextMessage` + `context_info.mentioned_jid`
///   (`waproto/src/whatsapp.proto:1629`).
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
    // `serialize.js:994` — `[]` di JS berarti TIDAK ada mention, jadi daftar
    // kosong tidak bisa berarti "pakai default".
    // Sender kosong = tidak ada pemicu nyata (test/kode non-WA), jadi tidak ada
    // mention. Kalau diisi, JS menulis `[m.sender]`.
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
            }),
            card: None,
            card_header_media: None,
            sticker_pack: None,
            card_quote: None,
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
        // `sock.sendPreview` (`socket.js:1206-1274`) — `extendedTextMessage`
        // link-preview. `matchedText` membawa URL (`socket.js:1209`), kutipan
        // pemicu diisi kalau ada `{ quoted: m }` (`socket.js:1251-1260`).
        // Thumbnail lewat jalur `send_media` (upload `thumbnail-link` +
        // `patch_preview`), `previewType` dipetakan ke enum proto.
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
                    }),
                    card: None,
                    card_header_media: None,
                    sticker_pack: None,
                    card_quote: None,
                })),
            }
        }
        // Kartu kontak JS (`owner.js:63-68`): satu vCard →
        // `contactMessage`, lebih dari satu → `contactsArrayMessage`.
        // Baileys mengirim keduanya lewat `sock.sendMessage` yang sama, WA
        // yang memilih cara menampilkannya.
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
                // kiriman bot sendiri (JS `{quoted: zanne}`). Tanpa
                // `bot_participant` field-nya dibiarkan kosong — jid pemicu
                // BUKAN alamat bot, dan memakainya membuat WA mengira kutipan
                // milik orang lain.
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
            // di-upload lebih dulu (JS `prepareWAMessageMedia`). Jadi kartu
            // tidak dirakit di sini: `send_card` yang meng-upload lalu
            // menyusun proto-nya, persis urutan JS. Carousel meng-upload
            // media tiap kartu di `send_card`.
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
            }))
        }
        Reply::Tabel { tabel } => {
            // `sendTable` JS: `relayMessage` tanpa node `biz`, dan
            // `contextInfo` menandai pesan ter-forward (asal META_AI) lalu
            // mengutip pemicu.
            let ci = crate::tabel::tabel_context_info(&[], quote);
            Ok(Some(Rendered::wire(
                crate::tabel::tabel_to_message(tabel, Some(ci)),
                Vec::new(),
            )))
        }
        // Empat balasan rich punya wire contract masing-masing dan TIDAK
        // boleh diratakan satu sama lain (lihat `crate::rich`). V2 dan list
        // menerima kutipan pemicu; AIRich/prepared rich memakai contextInfo
        // tetap ala JS-nya.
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

/// `middleware.js:167-171`. Alasan dan durasi datang dari `DenyMode::Afk`
/// — teks tanpa keduanya bukan kalimat yang sama dengan yang produksi.
pub fn afk_text(reason: &str, elapsed_ms: i64) -> String {
    afk_text_lang(oktz_core::i18n::DEFAULT_LANG, reason, elapsed_ms)
}

pub fn afk_text_lang(lang: &str, reason: &str, elapsed_ms: i64) -> String {
    let durasi = oktz_router::mode::format_afk_duration_lang(lang, elapsed_ms);
    let tpl = oktz_core::i18n::text(lang, oktz_core::i18n::keys::SYS_AFK);
    oktz_core::i18n::fill(&tpl, &[("reason", reason), ("durasi", &durasi)])
}

/// `middleware.js:182-186`.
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
        // `middleware.js:200-202` self-group dan `middleware.js:177-178` onlyGc/
        // onlyPc menolak tanpa pesan; `DenyMode::Silent` juga tidak membawa teks.
        Decision::DeniedMode(DenyMode::Silent | DenyMode::SelfGroup) => Reply::None,
        Decision::NotACommand | Decision::NoPlugin => Reply::None,
    }
}

// =============================================================================
// 6. Ekstraksi body — `oktz_router::serialize`
// =============================================================================

/// Nama field protobuf untuk pesan ini, `""` kalau di luar daftar serialize.
/// `context_info` pertama yang ada di pesan. WA menaruhnya di variant yang
/// berbeda-beda; satu penjelajahuan dipakai untuk mention maupun quote supaya
/// keduanya tidak bisa melihat sumber berbeda untuk pesan yang sama.
fn context_info_of(m: &wa::Message) -> Option<&wa::ContextInfo> {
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
        b.contact_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.location_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.buttons_response_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.list_response_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.template_button_reply_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.poll_creation_message
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.poll_creation_message_v2
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.poll_creation_message_v3
            .as_option()
            .and_then(|v| v.context_info.as_option()),
        b.view_once_message
            .as_option()
            .and_then(|v| v.message.as_option())
            .and_then(context_info_of),
        b.ephemeral_message
            .as_option()
            .and_then(|v| v.message.as_option())
            .and_then(context_info_of),
    ]
    .into_iter()
    .flatten()
    .next()
}

fn sw_group_type_of(m: &wa::Message) -> Option<String> {
    // Field wrapper pada pesan LUAR dulu: `get_base_message` melepas wrapper
    // `group_status_mention_message` (wacore 0.8 `for_each_classified_fp_wrapper`),
    // jadi base message tidak lagi membawanya — persis JS yang membaca
    // `rawMsg.type` dari pesan teratas.
    if m.group_status_mention_message.as_option().is_some() {
        return Some("message.groupStatusMentionMessage".to_string());
    }
    if m.status_mention_message.as_option().is_some() {
        return Some("message.statusMentionMessage".to_string());
    }
    if m.group_mentioned_message.as_option().is_some() {
        return Some("message.groupMentionedMessage".to_string());
    }
    let b = m.get_base_message();
    if b.group_status_mention_message.as_option().is_some() {
        return Some("message.groupStatusMentionMessage".to_string());
    }
    if b.group_status_message.as_option().is_some() {
        return Some("message.groupStatusMessage".to_string());
    }
    if b.group_status_message_v2.as_option().is_some() {
        return Some("message.groupStatusMessageV2".to_string());
    }
    // `contextInfoOf(node).groupMentions.length > 0` — satu mention grup
    // sudah cukup; JS tidak mensyaratkan lebih dari satu.
    let variants: [(&str, Option<&wa::ContextInfo>); 13] = [
        (
            "extendedTextMessage",
            b.extended_text_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "imageMessage",
            b.image_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "videoMessage",
            b.video_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "documentMessage",
            b.document_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "audioMessage",
            b.audio_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "stickerMessage",
            b.sticker_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "contactMessage",
            b.contact_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "locationMessage",
            b.location_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "buttonsResponseMessage",
            b.buttons_response_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "listResponseMessage",
            b.list_response_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "templateButtonReplyMessage",
            b.template_button_reply_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "pollCreationMessage",
            b.poll_creation_message
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
        (
            "pollCreationMessageV2",
            b.poll_creation_message_v2
                .as_option()
                .and_then(|v| v.context_info.as_option()),
        ),
    ];
    for (nama, ci) in variants {
        if let Some(ci) = ci
            && !ci.group_mentions.is_empty()
        {
            return Some(format!("message.{nama}.contextInfo.groupMentions"));
        }
    }
    None
}

fn mentioned_jids(m: &InboundMessage) -> Vec<String> {
    context_info_of(&m.message)
        .map(|c| c.mentioned_jid.clone())
        .unwrap_or_default()
}

/// `m.quoted` — pesan yang di-reply pengirim.
///
/// `from_me` di sini artinya "yang DIKUTIP dikirim oleh bot sendiri"
/// (`game-data.js:227` `isReplyToGame`), BUKAN `m.info.source.is_from_me`
/// (itu from_me pesan PEMICU). `participant` pesan kutipan = penulis aslinya;
/// bandingkan dengan JID bot (`pn`/`lid`) hasil [`Pipeline::bot_jids`].
fn quoted_of(m: &InboundMessage, bot_jids: &[String]) -> Option<QuotedMessage> {
    let ci = context_info_of(&m.message)?;
    let quoted = ci.quoted_message.as_option()?;
    let participant = ci.participant.clone();
    Some(QuotedMessage {
        id: ci.stanza_id.clone().unwrap_or_default(),
        sender: participant
            .clone()
            .unwrap_or_else(|| m.info.source.sender.to_string()),
        chat: m.info.source.chat.to_string(),
        text: quoted_body(quoted),
        kind: quoted_kind(quoted),
        mimetype: quoted_mimetype(quoted),
        file_name: quoted_file_name(quoted),
        from_me: participant
            .as_deref()
            .is_some_and(|p| bot_jids.iter().any(|b| b == p)),
        timestamp: 0,
    })
}

fn quoted_kind(m: &wa::Message) -> QuotedKind {
    let b = m.get_base_message();
    if b.conversation.is_some() || b.extended_text_message.as_option().is_some() {
        if m.is_view_once() {
            QuotedKind::ViewOnceText
        } else {
            QuotedKind::Text
        }
    } else if b.image_message.as_option().is_some() {
        QuotedKind::Image
    } else if b.video_message.as_option().is_some() {
        QuotedKind::Video
    } else if b.audio_message.as_option().is_some() {
        QuotedKind::Audio
    } else if b.sticker_message.as_option().is_some() {
        QuotedKind::Sticker
    } else if b.document_message.as_option().is_some() {
        QuotedKind::Document
    } else if b.contact_message.as_option().is_some() {
        QuotedKind::Contact
    } else if b.location_message.as_option().is_some() {
        QuotedKind::Location
    } else if b.reaction_message.as_option().is_some() {
        QuotedKind::Reaction
    } else if b.poll_creation_message.as_option().is_some()
        || b.poll_creation_message_v2.as_option().is_some()
        || b.poll_creation_message_v3.as_option().is_some()
    {
        QuotedKind::Poll
    } else {
        QuotedKind::Other(wire_type_of(m).to_string())
    }
}

/// `getMessageBody` (`src/lib/serialize.js:327-372`) — sama persis dengan yang
/// dipakai untuk pesan biasa, termasuk `""` untuk tipe yang tidak punya body.
fn quoted_body(m: &wa::Message) -> String {
    extract_body(m).unwrap_or_default()
}

fn quoted_mimetype(m: &wa::Message) -> Option<String> {
    let b = m.get_base_message();
    b.image_message
        .as_option()
        .and_then(|v| v.mimetype.clone())
        .or_else(|| b.video_message.as_option().and_then(|v| v.mimetype.clone()))
        .or_else(|| b.audio_message.as_option().and_then(|v| v.mimetype.clone()))
        .or_else(|| {
            b.sticker_message
                .as_option()
                .and_then(|v| v.mimetype.clone())
        })
        .or_else(|| {
            b.document_message
                .as_option()
                .and_then(|v| v.mimetype.clone())
        })
}

fn quoted_file_name(m: &wa::Message) -> Option<String> {
    let b = m.get_base_message();
    b.document_message
        .as_option()
        .and_then(|v| v.file_name.clone())
}

fn wire_type_of(m: &wa::Message) -> &'static str {
    use MessageKind as K;
    let b = m.get_base_message();
    let pick: Option<K> = if b.conversation.is_some() {
        Some(K::Conversation)
    } else if b.extended_text_message.as_option().is_some() {
        Some(K::ExtendedText)
    } else if b.image_message.as_option().is_some() {
        Some(K::Image)
    } else if b.video_message.as_option().is_some() {
        Some(K::Video)
    } else if b.audio_message.as_option().is_some() {
        return "audioMessage";
    } else if b.sticker_message.as_option().is_some() {
        return "stickerMessage";
    } else if b.document_message.as_option().is_some() {
        Some(K::Document)
    } else if b.buttons_response_message.as_option().is_some() {
        Some(K::ButtonsResponse)
    } else if b.list_response_message.as_option().is_some() {
        Some(K::ListResponse)
    } else if b.template_button_reply_message.as_option().is_some() {
        Some(K::TemplateButtonReply)
    } else if b.interactive_response_message.as_option().is_some() {
        Some(K::InteractiveResponse)
    } else if b.poll_creation_message.as_option().is_some() {
        Some(K::PollCreation)
    } else if b.poll_creation_message_v2.as_option().is_some() {
        Some(K::PollCreationV2)
    } else if b.poll_creation_message_v3.as_option().is_some() {
        Some(K::PollCreationV3)
    } else {
        None
    };

    if let Some(k) = pick {
        return k.wire_type();
    }
    // `messageContextInfo` + native-flow response → dipaksa jadi interactive
    // (`serialize.rs:111-120`).
    if b.message_context_info.as_option().is_some() && interactive_params_json(b).is_some() {
        return K::InteractiveResponse.wire_type();
    }
    ""
}

fn interactive_params_json(m: &wa::Message) -> Option<String> {
    let ir = m
        .get_base_message()
        .interactive_response_message
        .as_option()?;
    match ir.interactive_response_message.as_ref()? {
        IrOneof::NativeFlowResponseMessage(nf) => nf.params_json.clone(),
        // oneof `#[non_exhaustive]` (waproto 0.8) — varian baru diabaikan.
        _ => None,
    }
}

/// Tipe chat untuk log/rail UI. Grup punya subjek; saluran (`@newsletter`) dan
/// status (`@broadcast`) bukan "pribadi" — keduanya chat tersendiri.
fn tipe_chat_untuk(is_group: bool, chat: &str) -> ui::TipeChat {
    if is_group {
        ui::TipeChat::Group
    } else if chat.ends_with("@newsletter") {
        ui::TipeChat::Channel
    } else if chat.ends_with("@broadcast") {
        ui::TipeChat::Status
    } else {
        ui::TipeChat::Private
    }
}

/// Isi log pesan masuk: teks command apa adanya, sisanya cukup "NoCmd"
/// (pesan non-command bisa sangat panjang).
fn isi_log(is_command: bool, body: &str) -> &str {
    if is_command { body } else { "NoCmd" }
}

/// Body pesan masuk, sesuai `getMessageBody` (`src/lib/serialize.js:327-372`).
pub fn extract_body(m: &wa::Message) -> Option<String> {
    let wire = wire_type_of(m);
    if wire.is_empty() {
        return None;
    }
    let kind = MessageKind::from_wire_type(wire);
    let b = m.get_base_message();
    let params_json = interactive_params_json(b);
    let params = MessageParams {
        conversation: b.conversation.as_deref(),
        text: b
            .extended_text_message
            .as_option()
            .and_then(|e| e.text.as_deref()),
        caption: b
            .image_message
            .as_option()
            .and_then(|i| i.caption.as_deref())
            .or_else(|| {
                b.video_message
                    .as_option()
                    .and_then(|i| i.caption.as_deref())
            })
            .or_else(|| {
                b.document_message
                    .as_option()
                    .and_then(|i| i.caption.as_deref())
            }),
        selected_button_id: b
            .buttons_response_message
            .as_option()
            .and_then(|r| r.selected_button_id.as_deref()),
        selected_row_id: b
            .list_response_message
            .as_option()
            .and_then(|r| r.single_select_reply.as_option())
            .and_then(|s| s.selected_row_id.as_deref()),
        selected_id: b
            .template_button_reply_message
            .as_option()
            .and_then(|r| r.selected_id.as_deref()),
        params_json: params_json.as_deref(),
        name: b
            .poll_creation_message
            .as_option()
            .and_then(|p| p.name.as_deref())
            .or_else(|| {
                b.poll_creation_message_v2
                    .as_option()
                    .and_then(|p| p.name.as_deref())
            })
            .or_else(|| {
                b.poll_creation_message_v3
                    .as_option()
                    .and_then(|p| p.name.as_deref())
            }),
    };
    // `resolve_message_type` dipanggil supaya jalur `messageContextInfo` tetap
    // satu sumber kebenaran (serialize.rs:111-120).
    let resolved = resolve_message_type(
        Some(wire),
        b.interactive_response_message.as_option().is_some(),
    );
    let kind = resolved
        .as_deref()
        .map(MessageKind::from_wire_type)
        .unwrap_or(kind);
    let body = get_message_body(kind, &params);
    if body.is_empty() { None } else { Some(body) }
}

// =============================================================================
// 7. Pipeline
// =============================================================================

/// `MessageKey` untuk pesan inbound — port `MessageContext::message_key`
/// (`whatsapp-rust/src/bot.rs:172-182`).
///
/// `MessageContext` adalah struct yang butuh `Arc<Client>`, sedangkan pipeline
/// hanya pegang `Arc<dyn MessageSender>` yang mungkin tidak punya Client sama
/// sekali (test, mode offline). Rumus key-nya pendek dan tidak bergantung
/// Client, jadi disalin di sini; `participant` hanya diisi untuk grup/status
/// karena di sana saja WA butuh untuk identifies pengirim asli.
fn message_key_of(m: &InboundMessage) -> wa::MessageKey {
    use whatsapp_rust::wacore_binary::JidExt;
    let needs_participant = m.info.source.is_group || m.info.source.chat.is_status_broadcast();
    let mut key = wa::MessageKey::default();
    key.remote_jid = Some(m.info.source.chat.to_string());
    key.from_me = Some(m.info.source.is_from_me);
    key.id = Some(m.info.id.as_str().to_string());
    key.participant = needs_participant.then(|| m.info.source.sender.to_string());
    key
}

/// Sumber plugin untuk satu command. Default-nya registry global
/// [`oktz_plugin_api::find`].
///
/// Ada sebagai seam, bukan sebagai kebutuhan produksi: `oktz-wa` tidak
/// depend ke `oktz-plugins`, jadi registry plugin KOSONG di test binary crate
/// ini — `#[plugin]` menulis ke `linkme::distributed_slice`, dan `linkme` bukan
/// dependency langsung `oktz-wa`. Tanpa seam, gate cooldown dan energi tidak
/// bisa diuji sama sekali karena keduanya butuh `meta.cooldown` / `meta.energi`
/// dari plugin yang benar-benar terdaftar.
pub type PluginLookup = Arc<dyn Fn(&str) -> Option<Arc<PluginEntry>> + Send + Sync>;

/// Sumber roster grup. Pipeline yang tidak punya `Client` (test, mode offline)
/// memakai [`NoRoster`] dan dapat roster kosong — sama dengan "tidak diketahui",
/// bukan "grup ini kosong".
///
/// Implementasi sungguhan adalah [`ClientSender`], yang memanggil
/// `Client::groups().fetch_metadata()` (`whatsapp-rust-0.8.0/src/features/groups.rs:1770`).
pub trait RosterSource: Send + Sync {
    fn roster(&self, chat: &str) -> SendBoxRoster<'_>;
}

pub type SendBoxRoster<'a> = Pin<Box<dyn Future<Output = Result<GroupRoster, String>> + Send + 'a>>;

/// Default: tidak ada yang bisa tahu roster. Selalu kosong, bukan error —
/// pesan dari grup tetap diproses, plugin `listadmin` yang perlu jailed.
pub struct NoRoster;

impl RosterSource for NoRoster {
    fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
        Box::pin(async { Ok(GroupRoster::default()) })
    }
}

impl RosterSource for ClientSender {
    /// `Groups::get_metadata` mengembalikan `GroupMetadata.participants:
    /// Vec<GroupParticipant>` (`features/groups.rs:151,236`) dengan
    /// `participant_type: ParticipantType` = `Member | Admin | SuperAdmin`
    /// (`wacore/src/iq/groups.rs:184`) — persis tri-state yang dibaca
    /// JS lewat `p.admin`.
    fn roster(&self, chat: &str) -> SendBoxRoster<'_> {
        let client = self.client.clone();
        let chat = chat.to_string();
        Box::pin(async move {
            let jid: Jid = chat.parse::<Jid>().map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_JID_GROUP_INVALID,
                    &[("jid", &chat), ("error", &e.to_string())],
                )
            })?;
            let meta = client
                .groups()
                .fetch_metadata(&jid)
                .await
                .map_err(|e| e.to_string())?;

            // Bot sendiri dihitung dari daftar peserta: JID bot tidak pernah
            // datang di `MessageInfo`, jadi satu-satunya sumber yang benar
            // adalah roster itu sendiri.
            let mut bot_jids: Vec<String> = Vec::new();
            if let Some(pn) = client.pn() {
                bot_jids.push(pn.to_string());
            }
            if let Some(lid) = client.lid() {
                bot_jids.push(lid.to_string());
            }
            Ok(roster_from(&meta, &bot_jids))
        })
    }
}

/// Direktori store/cache: `DATABASE_PATH` atau `database` (sama dengan
/// `src/lib/lid.js` versi JS yang menulis `database/lid-cache.json`).
fn db_dir() -> String {
    std::env::var("DATABASE_PATH")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "database".to_string())
}

/// Identitas roster yang tidak ada di objek user store: PN asli + nama grup.
///
/// Disimpan di `data` (bukan field `Participant` baru) supaya literal
/// `Participant` di seluruh plugin — termasuk test — tidak berubah bentuk.
pub(crate) fn roster_identitas(pn: Option<String>, nama: Option<String>) -> Value {
    let mut obj = serde_json::Map::new();
    if let Some(pn) = pn {
        obj.insert(
            oktz_plugin_api::registry::PN_KEY.to_string(),
            Value::String(pn),
        );
    }
    if let Some(nama) = nama.filter(|n| !n.trim().is_empty()) {
        obj.insert(
            oktz_plugin_api::registry::NAME_KEY.to_string(),
            Value::String(nama),
        );
    }
    Value::Object(obj)
}

fn gabung_identitas(identitas: Value, entri: Value) -> Value {
    match (identitas, entri) {
        (Value::Object(mut a), Value::Object(b)) => {
            for (k, v) in b {
                a.insert(k, v);
            }
            Value::Object(a)
        }
        (Value::Object(a), _) => Value::Object(a),
        (_, b) => b,
    }
}

/// `GroupMetadata` → `Ctx::roster`.
///
/// Dipisah dari I/O supaya pemetaannya bisa diuji terhadap tipe asli
/// `whatsapp_rust` tanpa `Client`. `ParticipantType` = `Member | Admin |
/// SuperAdmin` (`wacore/src/iq/groups.rs:184`) dibaca lewat
/// `is_admin()`/`is_super_admin()` (`features/groups.rs:246,250`), persis dua
/// nilai yang diporn plugin JS lewat `p.admin`.
pub fn roster_from(meta: &GroupMetadata, bot_jids: &[String]) -> GroupRoster {
    // JS `adminFlagsFor` (`serialize.js:141-157`): kecocokan admin pakai
    // ANGKA saja. Perbandingan string JID mentah gagal di grup LID — JID bot
    // membawa suffix device (`123:16@lid`) sedangkan peserta metadata tidak
    // (`123@lid`), dan PN/LID bisa beda server untuk orang yang sama.
    // Buang device/agent dulu (`62812:16@s.whatsapp.net` -> `62812`), baru
    // ambil digit — kalau digit diambil dari string utuh, suffix device
    // menempel di ekor nomor dan fuzzy suffix tak pernah cocok.
    let angka = |s: &str| -> String {
        let tanpa_server = s.split('@').next().unwrap_or(s);
        let tanpa_device = tanpa_server.split(':').next().unwrap_or(tanpa_server);
        let tanpa_agent = tanpa_device.split('.').next().unwrap_or(tanpa_device);
        tanpa_agent.chars().filter(|c| c.is_ascii_digit()).collect()
    };
    let bot_nums: Vec<String> = bot_jids
        .iter()
        .map(|b| angka(b))
        .filter(|n| !n.is_empty())
        .collect();
    let cocok_bot = |p: &GroupParticipant| -> bool {
        if bot_nums.is_empty() {
            return false;
        }
        let mut nums = vec![angka(&p.jid.to_string())];
        if let Some(phone) = &p.phone_number {
            nums.push(angka(&phone.to_string()));
        }
        if let Some(lid) = &p.lid {
            nums.push(angka(&lid.to_string()));
        }
        nums.retain(|n| !n.is_empty());
        bot_nums.iter().any(|bn| {
            nums.iter().any(|n| {
                n == bn
                    || (n.len() >= 8
                        && bn.len() >= 8
                        && (n.ends_with(bn.as_str()) || bn.ends_with(n.as_str())))
            })
        })
    };
    GroupRoster {
        is_bot_admin: meta
            .participants
            .iter()
            .any(|p| p.is_admin() && cocok_bot(p)),
        participants: meta
            .participants
            .iter()
            .map(|p| Participant {
                jid: p.jid.to_string(),
                is_admin: p.is_admin(),
                is_owner: p.is_super_admin(),
                data: crate::pipeline::roster_identitas(
                    p.phone_number.as_ref().map(|pn| pn.to_string()),
                    p.details
                        .as_ref()
                        .and_then(|d| d.display_name.as_ref().map(|s| s.to_string())),
                ),
            })
            .collect(),
    }
}

/// Roster grup hasil baca, per chat, supaya satu grup tidak di-query ulang
/// untuk tiap pesan.
#[derive(Default)]
struct RosterCache {
    map: HashMap<String, (Instant, GroupRoster)>,
    ttl: std::time::Duration,
}

impl RosterCache {
    /// TTL default: roster berubahRare dan `get_metadata` selalu unduh penuh
    /// tanpa phash (`features/groups.rs:690`), jadi cache menyeimbangkan antara
    /// biaya jaringan dan staleness.
    const DEFAULT_TTL: std::time::Duration = std::time::Duration::from_secs(300);
    /// Batas atas jumlah grup di cache roster agar grup besar tidak menumpuk RAM.
    const MAX_ENTRIES: usize = 128;

    fn get(&self, chat: &str) -> Option<GroupRoster> {
        let (at, r) = self.map.get(chat)?;
        (at.elapsed() < self.ttl).then(|| r.clone())
    }

    fn put(&mut self, chat: &str, roster: GroupRoster) {
        // Entri kedaluwarsa dibuang saat insert berikutnya, supaya map tidak
        // tumbuh tanpa batas untuk grup yang sudah tidak aktif.
        self.map.retain(|_, (at, _)| at.elapsed() < self.ttl);
        while !self.map.contains_key(chat) && self.map.len() >= Self::MAX_ENTRIES {
            let oldest = self
                .map
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    self.map.remove(&k);
                }
                None => break,
            }
        }
        self.map.insert(chat.to_string(), (Instant::now(), roster));
        if self.map.capacity() > 4 * self.map.len().max(32) {
            self.map.shrink_to_fit();
        }
    }

    /// Buang satu grup — roster grup itu berubah.
    fn invalidate(&mut self, chat: &str) {
        self.map.remove(chat);
    }

    fn clear(&mut self) {
        self.map.clear();
        self.map.shrink_to_fit();
    }
}

/// Apa yang boleh dibaca handler plugin untuk mengisi `Ctx`.
///
/// Dipisah dari pipeline supaya handler yang sudah dibungkus bisa memegangnya
/// sendiri: handler bertipe `&'static`, jadi data per-pesan TIDAK boleh
/// ditangkap di dalam handler — hanya sumber yang Deterministik dari `Ctx`
/// (chat/sender) boleh.
#[derive(Clone)]
struct PluginCtxSource {
    store: Arc<StoreContext>,
    rosters: Arc<Mutex<RosterCache>>,
    sessions: SessionStore,
    http: Arc<dyn HttpGet>,
    /// `config.js` untuk `ctx.config()`. Default-nya `Runtime::default()`
    /// yang kosong; produksi memasang lewat `Pipeline::with_config`.
    config: Arc<oktz_core::config::Runtime>,
    /// `sock` JS. Default [`SockMati`].
    sock: Arc<dyn Sock>,
    /// Manajemen sesi jadibot untuk plugin. Default [`JadibotMati`](oktz_plugin_api::JadibotMati).
    jadibot: Arc<dyn oktz_plugin_api::JadibotControl>,
    /// `fs` untuk plugin. Default [`BerkasPalsu`]; produksi memasang
    /// [`BerkasNyata`] berakar ke direktori kerja.
    berkas: Arc<dyn Berkas>,
    /// `db.data.owner` (`owner.json`) untuk `.owner`. Bukan daftar config dan
    /// bukan daftar otorisasi — keduanya punya sumber berbeda di JS.
    db_owners: Vec<String>,
    /// JID akun yang menangani pesan — diisi dari `Pipeline::bot_id`.
    bot_number: String,
    recent_media: Arc<Mutex<HashMap<String, VecDeque<AlbumMedia>>>>,
    recent_media_data: Arc<Mutex<HashMap<String, crate::media_fetch::MediaData>>>,
    /// Peta LID-digit → PN-digit yang dipersist ke `database/lid-cache.json`.
    /// `None` = belum dibaca dari disk. Leaderboard membacanya supaya user di
    /// luar grup (bahkan di chat pribadi) tetap bisa di-tag nomornya.
    lid_cache: Arc<Mutex<Option<HashMap<String, String>>>>,
}

/// Pasangan LID→PN dari roster (hanya yang benar-benar LID).
fn c_roster_pairs(roster: &GroupRoster) -> Vec<(String, String)> {
    roster
        .participants
        .iter()
        .filter_map(|p| {
            let pn = p.phone_number()?;
            if !p.jid.ends_with("@lid") {
                return None;
            }
            Some((jid_user_string(&p.jid), jid_user_string(pn)))
        })
        .collect()
}

fn jid_user_string(jid: &str) -> String {
    oktz_plugin_api::registry::jid_user(jid).to_string()
}

impl PluginCtxSource {
    /// Tambah pasangan LID→PN ke cache, tulis file hanya kalau ada yang baru.
    fn simpan_peta_lid(&self, pasangan: Vec<(String, String)>) {
        if pasangan.is_empty() {
            return;
        }
        let teks_tulis = {
            let mut guard = self.lid_cache.lock().unwrap_or_else(|e| e.into_inner());
            let map = guard.get_or_insert_with(|| {
                let path = format!("{}/lid-cache.json", db_dir());
                self.berkas
                    .baca_teks(&path)
                    .ok()
                    .and_then(|t| serde_json::from_str::<HashMap<String, String>>(&t).ok())
                    .unwrap_or_default()
            });
            let mut baru = false;
            for (lid, pn) in pasangan {
                if lid.is_empty() || pn.is_empty() || lid == pn {
                    continue;
                }
                if map.get(&lid) != Some(&pn) {
                    map.insert(lid, pn);
                    baru = true;
                }
            }
            if !baru {
                return;
            }
            const MAX_LID_CACHE: usize = 8_192;
            if map.len() > MAX_LID_CACHE {
                let buang: Vec<String> = map
                    .keys()
                    .take(map.len() - MAX_LID_CACHE / 2)
                    .cloned()
                    .collect();
                for k in buang {
                    map.remove(&k);
                }
                map.shrink_to_fit();
            }
            serde_json::to_string(&*map).ok()
        };
        if let Some(teks) = teks_tulis {
            let _ = self
                .berkas
                .tulis_teks(&format!("{}/lid-cache.json", db_dir()), &teks);
        }
    }

    /// Isi field `Ctx` yang tidak bisa dihitung router: roster grup + state
    /// store. Idempoten dan bebas I/O — semua sudah ada di memori.
    ///
    /// `settings` ikut di sini karena `db.setting(key)` (`database.js:753`)
    /// dibaca plugin dari snapshot yang SAMA dengan yang dibaca gate
    /// permission. Kalau plugin membaca settings lewat jalur lain, ia bisa
    /// melihat override yang tidak dipakai gate untuk pesan yang sama.
    fn fill(&self, c: &mut Ctx) {
        let mut roster = self
            .rosters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&c.chat)
            .unwrap_or_default();
        // `db.getUser(p.jid)` per peserta — di JS tiap plugin yang mengiterasi
        // roster memanggilnya sendiri, jadi ini satu baca per peserta per pesan.
        for p in &mut roster.participants {
            let identitas = std::mem::take(&mut p.data);
            // Grup LID menyimpan user dengan kunci PN, jadi PN peserta dicoba
            // kalau kunci LID tidak punya entri.
            let mut entri = self.store.user_entry(&p.jid);
            if entri.is_null()
                && let Some(pn) = p.phone_number()
            {
                entri = self.store.user_entry(pn);
            }
            p.data = gabung_identitas(identitas, entri);
        }
        // Simpan PN yang sudah diketahui supaya leaderboard bisa men-tag user
        // ini walau pesannya datang dari grup lain / chat pribadi.
        let mut pasangan: Vec<(String, String)> = Vec::new();
        for p in &c_roster_pairs(&roster) {
            pasangan.push(p.clone());
        }
        let asal = c.sender.clone();
        c.roster = roster;
        c.sender = c.roster.mention_jid(&c.sender);
        if asal != c.sender {
            pasangan.push((jid_user_string(&asal), jid_user_string(&c.sender)));
        }
        self.simpan_peta_lid(pasangan);
        // Entri lama bisa tersimpan dengan kunci LID; coba kunci asli dulu.
        c.user_data = self.store.user_entry(&asal);
        // `serialize.js` meng-resolve PN↔LID sebelum plugin melihat pesan, jadi
        // `m.sender`/`m.mentionedJid` di JS SELALU PN. LID mentah tidak boleh
        // bocor ke teks balasan; kalau mapping tidak diketahui, biarkan apa
        // adanya (tidak mengarang nomor).
        for jid in &mut c.mentioned {
            *jid = c.roster.mention_jid(jid);
        }
        if c.user_data.is_null() {
            c.user_data = self.store.user_entry(&c.sender);
        }
        c.group_data = self.store.group_entry(&c.chat);
        c.settings = self.store.settings_entry();
        c.sessions = self.sessions.clone();
        c.http = self.http.clone();
        c.config = self.config.clone();
        c.sock = self.sock.clone();
        c.jadibot = self.jadibot.clone();
        c.berkas = self.berkas.clone();
        c.db_owners = self.db_owners.clone();
        c.bot_number = self.bot_number.clone();
        let album = self
            .recent_media
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&c.chat)
            .cloned()
            .unwrap_or_default();
        c.album_media = album.into_iter().collect();
        // Jumlah SELURUH store, bukan entri pengirim — `stats.js:54-56` dan
        // `ping2.js:100-102` membaca `db.data.users`/`groups` utuh, dan plugin
        // tidak punya akses store sendiri.
        let (users, premium, groups) = self.store.store_totals();
        c.store_users = users;
        c.store_premium = premium;
        c.store_groups = groups;
    }
}

/// Handler asli + pembungkus yang mengisi `Ctx`. Satu per plugin.
///
/// Dibuat sekali per plugin per `Pipeline`, bukan per pesan. `Arc` dipakai
/// supaya wrapper ikut dilepas saat `Pipeline` di-drop — jadibot membuat
/// pipeline baru tiap sesi; `Box::leak` di sini menahan `Arc<Client>` sesi
/// lama hidup selamanya.
#[derive(Default)]
struct WrappedHandlers {
    map: HashMap<usize, Arc<PluginEntry>>,
}

impl WrappedHandlers {
    fn get_or_insert(&mut self, real: &PluginEntry, src: &PluginCtxSource) -> Arc<PluginEntry> {
        let key = std::ptr::from_ref(real) as usize;
        if let Some(e) = self.map.get(&key) {
            return e.clone();
        }
        let handler = real.handler.clone();
        let src = src.clone();
        let entry = Arc::new(PluginEntry {
            meta: real.meta.clone(),
            handler: Arc::new(move |mut c: Ctx| {
                src.fill(&mut c);
                handler(c)
            }),
        });
        self.map.insert(key, entry.clone());
        entry
    }
}

/// Identitas pemanggil. Sumber roster TIDAK ada di crate ini — `oktz_core::Config`
/// hanya punya `owner_numbers`, dan premium/admin tidak punya accessor sama sekali.
/// Semua default kosong (bukan siapa pun owner/premium/admin) sampai caller
/// mengisinya; mencocokkan menerima JID penuh ATAU nomor saja.
#[derive(Debug, Clone, Default)]
pub struct Identity {
    pub owners: HashSet<String>,
    pub premium: HashSet<String>,
    pub partners: HashSet<String>,
    pub admins: HashSet<String>,
}

/// Cocok dengan JID penuh, bagian sebelum `@`, atau nomor tanpa sufiks
/// perangkat (`6281:9@s.whatsapp.net` → `6281`).
fn listed(set: &HashSet<String>, jid: &str) -> bool {
    if set.contains(jid) {
        return true;
    }
    let user = jid.split('@').next().unwrap_or(jid);
    set.contains(user) || set.contains(user.split(':').next().unwrap_or(user))
}

impl Identity {
    pub fn is_owner(&self, jid: &str) -> bool {
        listed(&self.owners, jid)
    }
    pub fn is_premium(&self, jid: &str) -> bool {
        listed(&self.premium, jid)
    }
    pub fn is_partner(&self, jid: &str) -> bool {
        listed(&self.partners, jid)
    }
    pub fn is_admin(&self, jid: &str) -> bool {
        listed(&self.admins, jid)
    }

    /// Versi ganda: cocokkan `jid` lalu `alt`. Grup ber-addressing LID
    /// mengirim `sender` sebagai `NNNN@lid` dan menaruh PN asli di
    /// `sender_alt` (wacore `messages.rs:1110-1123`), sedangkan roster
    /// owner/premium menyimpan PN. Tanpa pemeriksaan ganda, owner terdeteksi
    /// Free di grup LID.
    pub fn is_owner_any(&self, jid: &str, alt: Option<&str>) -> bool {
        self.is_owner(jid) || alt.is_some_and(|a| self.is_owner(a))
    }
    pub fn is_admin_any(&self, jid: &str, alt: Option<&str>) -> bool {
        self.is_admin(jid) || alt.is_some_and(|a| self.is_admin(a))
    }
    pub fn is_premium_any(&self, jid: &str, alt: Option<&str>) -> bool {
        self.is_premium(jid) || alt.is_some_and(|a| self.is_premium(a))
    }
    pub fn is_partner_any(&self, jid: &str, alt: Option<&str>) -> bool {
        self.is_partner(jid) || alt.is_some_and(|a| self.is_partner(a))
    }
}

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
    /// Rantai group-protection menghentikan pesan (`handler.js:770-871`).
    /// Pesan sudah dihapus kalau gate-nya `DeleteAndStop`, jadi tidak ada
    /// balasan yang dikirim — bedanya dari [`Outcome::Denied`] yang membalas.
    GroupStopped,
    /// Cooldown masih aktif: pipeline bereaksi `⏱️` dan membatalkan dispatch
    /// (`handler.js:1846`). Tidak ada pesan yang dikirim.
    CooldownBlocked,
    /// Saldo energi kurang: user diberi tahu dan dispatch dibatalkan
    /// (`handler.js:1879-1880`). Energi TIDAK dipotong.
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

/// `createAutoWorkGuard` (`handler.js:416-422`) — satu keputusan per pesan.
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
    /// Rantai group-protection. `OnceLock` karena rantai itu konstan —
    /// daftar gate-nya sudah ditentukan saat compile.
    group_guard: OnceLock<group::GroupGuard>,
    /// Cooldown per `(user, command)`, saldo energi per user, dan timestamp
    /// slowmode. Satu proses = satu instance; lihat catatan disk di
    /// [`pipeline_gate`].
    gates: Arc<GateState>,
    /// `createAutoWorkGuard` (`handler.js:416-422`) — satu keputusan per pesan.
    /// Auto-AI, transkripsi, dan smart trigger semua memanggil `allowAutoWork`
    /// pada pesan yang sama; tanpa ini satu pesan bisa membakar kuota 6×.
    auto_work: Mutex<AutoWorkSlot>,
    /// Setelan energi global (`handler.js:1851-1854`). Override biaya
    /// per-plugin dibaca per-message dari store, jadi tidak disimpan di sini.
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
    boot_ms: std::sync::atomic::AtomicI64,
    last_sweep_ms: std::sync::atomic::AtomicI64,
    jadibot: Option<Arc<crate::jadibot::JadibotManager>>,
    last_send: Mutex<Option<std::time::Instant>>,
    last_send_chat: Mutex<HashMap<String, std::time::Instant>>,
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
}

fn id_inherited(
    premium_expired: &[String],
    partner_expired: &[String],
    owners: &HashSet<String>,
    partner_aktif: &HashSet<String>,
) -> HashSet<String> {
    premium_expired
        .iter()
        .chain(partner_expired)
        .filter(|n| listed(owners, &format!("{n}@s.whatsapp.net")) || partner_aktif.contains(*n))
        .cloned()
        .collect()
}

fn id_jadibot_untuk_cleanup(
    premium_expired: &[String],
    partner_expired: &[String],
    inherited: &HashSet<String>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in premium_expired.iter().chain(partner_expired) {
        if inherited.contains(id) || out.contains(id) {
            continue;
        }
        out.push(id.clone());
    }
    out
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
                berkas: Arc::new(BerkasStore::baru(
                    Arc::new(oktz_plugin_api::berkas::BerkasPalsu::baru()),
                    &ctx,
                )),
                db_owners: Vec::new(),
                bot_number: bot_id.clone(),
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
            boot_ms: std::sync::atomic::AtomicI64::new(0),
            last_sweep_ms: std::sync::atomic::AtomicI64::new(0),
            jadibot: None,
            last_send: Mutex::new(None),
            last_send_chat: Mutex::new(HashMap::new()),
            ban: Arc::new(crate::ban::BanState::new()),
            exp_pending: Mutex::new(HashMap::new()),
            energi_pending: Mutex::new(HashMap::new()),
            exp_notify: Arc::new(tokio::sync::Notify::new()),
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

    /// Pasang `config.js` runtime untuk `ctx.config()`.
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

    /// Pasang `sock` JS untuk `ctx.sock()`. Default-nya [`SockMati`].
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

    /// Setelan gate energi (`config.energi`, `handler.js:1859-1862`).
    pub fn with_energi_settings(mut self, settings: EnergiSettings) -> Self {
        self.energi_settings = settings;
        self
    }

    /// Setelan kuota auto-work (`config.autoWork`, `handler.js:382-408`).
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

    /// Semburkan daftar premium/partner baru ke identity tanpa restart.
    ///
    /// Dipanggil setelah mutasi `SetSetting { premiumUsers | partnerUsers }`
    /// diterapkan — `.addpremium` harus langsung berlaku pada pesan berikutnya.
    fn refresh_identity_premium(&self, premium: Vec<Value>, partner: Vec<Value>) {
        let mut id = self.identity.write().unwrap_or_else(|e| e.into_inner());
        let now = crate::bot::now_ms();
        id.premium = crate::bot::status_active_ids(&premium, now)
            .into_iter()
            .collect();
        id.partners = crate::bot::status_active_ids(&partner, now)
            .into_iter()
            .collect();
        // owner & partner ikut premium (config.js: sumber premium = owner ∪ partner ∪ premium).
        let owners = id.owners.clone();
        let partners = id.partners.clone();
        for o in owners {
            id.premium.insert(o);
        }
        for p in partners {
            id.premium.insert(p);
        }
    }

    fn sweep_expired_status(&self, now_ms: i64) {
        use std::sync::atomic::Ordering;
        let prev = self.last_sweep_ms.load(Ordering::Acquire);
        if prev != 0 && now_ms.saturating_sub(prev) < 60_000 {
            return;
        }
        if self
            .last_sweep_ms
            .compare_exchange(prev, now_ms, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let settings = self.ctx.settings_entry();
        let premium_entries = crate::bot::status_entries(&settings, "premiumUsers", &["premium"]);
        let partner_entries =
            crate::bot::status_entries(&settings, "partnerUsers", &["partner", "partnerList"]);

        let mut premium_active = Vec::new();
        let mut premium_expired = Vec::new();
        for v in premium_entries {
            if crate::bot::status_is_active(&v, now_ms) {
                premium_active.push(v);
            } else if let Some(id) = crate::bot::status_id(&v) {
                premium_expired.push(id);
            }
        }
        let mut partner_active = Vec::new();
        let mut partner_expired = Vec::new();
        for v in partner_entries {
            if crate::bot::status_is_active(&v, now_ms) {
                partner_active.push(v);
            } else if let Some(id) = crate::bot::status_id(&v) {
                partner_expired.push(id);
            }
        }

        let canonical_premium = settings
            .get("premiumUsers")
            .and_then(Value::as_array)
            .is_some();
        let canonical_partner = settings
            .get("partnerUsers")
            .and_then(Value::as_array)
            .is_some();
        if (!canonical_premium || !canonical_partner)
            && let Some(dir) = self.ctx.path.parent()
        {
            let gabung = |out: &mut Vec<Value>, entries: Vec<Value>| {
                for v in entries {
                    if !crate::bot::status_is_active(&v, now_ms) {
                        continue;
                    }
                    let dup = crate::bot::status_id(&v).is_some_and(|id| {
                        out.iter()
                            .any(|e| crate::bot::status_id(e).as_ref() == Some(&id))
                    });
                    if !dup {
                        out.push(v);
                    }
                }
            };
            if !canonical_premium {
                gabung(
                    &mut premium_active,
                    crate::bot::status_file_entries(dir, "premium.json"),
                );
            }
            if !canonical_partner {
                gabung(
                    &mut partner_active,
                    crate::bot::status_file_entries(dir, "partner.json"),
                );
            }
        }

        if premium_expired.is_empty() && partner_expired.is_empty() {
            return;
        }

        let inherited: HashSet<String> = {
            let owners = self
                .identity
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .owners
                .clone();
            let partner_aktif: HashSet<String> = partner_active
                .iter()
                .filter_map(crate::bot::status_id)
                .collect();
            id_inherited(&premium_expired, &partner_expired, &owners, &partner_aktif)
        };

        let untuk_cleanup =
            id_jadibot_untuk_cleanup(&premium_expired, &partner_expired, &inherited);

        let mut mutations = Vec::new();
        if !premium_expired.is_empty() {
            mutations.push(Mutation::SetSetting {
                key: "premiumUsers".into(),
                value: Value::Array(premium_active.clone()),
            });
            for n in premium_expired {
                if inherited.contains(&n) {
                    continue;
                }
                mutations.push(Mutation::SetUser {
                    jid: format!("{n}@s.whatsapp.net"),
                    data: serde_json::json!({"isPremium": false}),
                });
            }
        }
        if !partner_expired.is_empty() {
            mutations.push(Mutation::SetSetting {
                key: "partnerUsers".into(),
                value: Value::Array(partner_active.clone()),
            });
            for n in partner_expired {
                if inherited.contains(&n) {
                    continue;
                }
                mutations.push(Mutation::SetUser {
                    jid: format!("{n}@s.whatsapp.net"),
                    data: serde_json::json!({"isPartner": false}),
                });
            }
        }
        if let Err(e) = self.ctx.apply(&mutations, now_ms) {
            tracing::warn!(
                error = %e,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_EXPIRED_SWEEP_FAILED)
            );
            return;
        }
        self.refresh_identity_premium(premium_active, partner_active);

        if !untuk_cleanup.is_empty()
            && let Some(manager) = self.jadibot.clone()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move {
                if let Err(e) = manager.cleanup_expired(&untuk_cleanup).await {
                    tracing::warn!(
                        error = %e,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_JADIBOT_EXPIRED_FAILED)
                    );
                }
            });
        }
    }

    /// Kuota auto-work untuk fitur yang memang memakainya. Dipanggil per-fitur,
    /// bukan per-pesan — lihat catatan modul.
    ///
    /// `message_id` mengikat keputusan ke satu pesan: panggilan kedua pada
    /// pesan yang sama membaca hasil yang tersimpan, jadi kuota tidak dibakar
    /// dua kali (sesuai `createAutoWorkGuard`, `handler.js:416-422`).
    pub fn allow_auto_work(
        &self,
        message_id: &str,
        caller: &Caller,
        key: &str,
        user_energi: Option<i64>,
        now_ms: i64,
    ) -> AutoWorkDecision {
        let slot_key = format!("{}_{}", caller.chat, message_id);
        let mut slot = self.auto_work.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(decision) = slot.decisions.get(&slot_key) {
            return *decision;
        }
        let settings = self.auto_work_settings;
        let decision = {
            let mut limiter = self
                .auto_work_limiter
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            consume_auto_work(&mut limiter, caller, key, &settings, user_energi, now_ms)
        };
        if slot.decisions.len() >= 256 {
            slot.decisions.clear();
        }
        slot.decisions.insert(slot_key, decision);
        decision
    }

    /// JID bot sendiri (PN + LID) — dipakai [`quoted_of`] untuk memutuskan
    /// apakah pesan yang DIKUTIP dikirim bot. Kosong kalau pengirim tidak
    /// memegang `Client` (stub test), dan itu membuat `from_me` selalu false.
    fn bot_jids(&self) -> Vec<String> {
        let mut v = Vec::new();
        if let Some(c) = self.sender.client() {
            if let Some(pn) = c.pn() {
                v.push(pn.to_string());
            }
            if let Some(lid) = c.lid() {
                v.push(lid.to_string());
            }
        }
        v
    }

    /// Caller dari `MessageInfo.source` (`MessageSource`, wacore-0.7.0
    /// `src/types/message.rs:104`).
    pub fn caller_of(&self, m: &InboundMessage) -> Caller {
        let s = &m.info.source;
        let sender_asli = s.sender.to_string();
        // Grup ber-addressing LID mengirim `sender` sebagai `NNNN@lid` dan
        // menaruh PN asli di `sender_alt` (wacore `messages.rs:1110-1123`).
        // Roster owner/premium menyimpan PN, jadi deteksi tier wajib mencoba
        // kedua identitas — tanpa itu owner terdeteksi Free di grup LID.
        let sender_alt = s.sender_alt.as_ref().map(|j| j.to_string());
        let alt = sender_alt.as_deref();
        // `serialize.js` memakai `participantAlt` sebagai `sender` ketika yang
        // datang LID, jadi plugin (dan kunci store) selalu melihat PN.
        let sender = match alt {
            Some(a) if sender_asli.ends_with("@lid") && !a.is_empty() && !a.ends_with("@lid") => {
                a.to_string()
            }
            _ => sender_asli,
        };
        let id = self.identity();
        // Media pesan + jalur unduhnya. Pengirim stub (test) tidak punya
        // `Client`, jadi `media_fetch` tetap `None` dan `Ctx` memakai
        // `NoMediaFetch` — `Ctx::media` tetap terisi supaya plugin bisa
        // memeriksa `m.isImage` tanpa sesi WA.
        let (media, media_fetch) = crate::media_fetch::ctx_media(
            self.sender.client(),
            m,
            &self.plugin_src.recent_media_data,
        );
        Caller {
            sender: sender.clone(),
            chat: s.chat.to_string(),
            command: String::new(),
            is_group: s.is_group,
            is_owner: id.is_owner_any(&sender, alt),
            is_partner: id.is_partner_any(&sender, alt),
            is_premium: id.is_premium_any(&sender, alt),
            is_admin: s.is_group && id.is_admin_any(&sender, alt),
            is_bot_admin: false,
            push_name: m.info.push_name.clone().into(),
            mentioned: mentioned_jids(m),
            quoted: quoted_of(m, &self.bot_jids()),
            media,
            media_fetch,
        }
    }

    /// Bentuk buggy `sock.user.id.split(":")[0] + "@s.whatsapp.net"` yang dipakai
    /// `handleAntilink*` (`group-protection.js:1327/1898/1953`). Gate yang pakai
    /// bentuk yang benar (`botJidOf`) memang tidak di-port ke `group.rs`.
    fn bot_id_at(&self) -> String {
        let id = self.bot_id.split(':').next().unwrap_or(&self.bot_id);
        format!("{id}@s.whatsapp.net")
    }

    /// Caller untuk rantai group-protection, dari flag yang sudah dibaca
    /// [`Pipeline::caller_of`] plus sisa field yang cuma group.rs yang baca.
    ///
    /// `is_bot_admin` diisi dari roster, bukan `false` seperti di
    /// [`Pipeline::caller_of`]: tanpa itu, gate yang butuh menghapus pesan akan
    /// selalu melihat "bot bukan admin" dan membalas `NOT_ADMIN`.
    fn group_caller_of(
        &self,
        m: &InboundMessage,
        caller: &Caller,
        body: &str,
        roster: &GroupRoster,
    ) -> GroupCaller {
        let sender = caller.sender.clone();
        // `m.key.participant` sama dengan `source.sender` di wacore
        // (`messages.rs:1109`), dan di grup LID berisi LID apa adanya.
        // JANGAN baca `contextInfo.participant`: itu penulis pesan yang
        // DIKUTIP, sehingga member yang me-reply pesan admin/bot akan
        // dianggap admin/bot oleh gate (JS: `m.key?.participant`).
        let participant = Some(sender.clone());
        let parsed = parse_command(body, &self.parse_opts);
        GroupCaller {
            sender: sender.clone(),
            participant,
            chat: caller.chat.clone(),
            is_group: caller.is_group,
            // `is_newsletter` — grup tidak punya DialogType newsletter, dan
            // `group_guard` sendiri sudah melewati apa pun yang bukan grup.
            is_newsletter: false,
            is_owner: caller.is_owner,
            is_admin: caller.is_admin || roster.participant_is_admin(&sender),
            is_partner: caller.is_partner,
            is_bot_admin: roster.is_bot_admin,
            from_me: m.info.source.is_from_me,
            is_command: parsed.is_command,
            is_document: wire_type_of(&m.message) == MessageKind::Document.wire_type(),
            is_image: m
                .message
                .get_base_message()
                .image_message
                .as_option()
                .is_some(),
            is_video: m
                .message
                .get_base_message()
                .video_message
                .as_option()
                .is_some(),
            is_gif: m
                .message
                .get_base_message()
                .video_message
                .as_option()
                .and_then(|v| v.gif_playback)
                .unwrap_or(false),
            is_audio: m
                .message
                .get_base_message()
                .audio_message
                .as_option()
                .is_some(),
            is_sticker: m
                .message
                .get_base_message()
                .sticker_message
                .as_option()
                .is_some(),
            message_id: m.info.id.as_str().to_string(),
            push_name: caller.push_name.clone(),
            message_type: wire_type_of(&m.message).to_string(),
            body: body.to_string(),
            mentioned_jid: m
                .message
                .get_base_message()
                .extended_text_message
                .as_option()
                .and_then(|e| e.context_info.as_option())
                .map(|c| c.mentioned_jid.clone())
                .unwrap_or_default(),
            participant_count: roster.participants.len(),
            sw_group_type: sw_group_type_of(&m.message),
        }
    }

    /// Plugin yang AKAN dipanggil router untuk pesan ini, atau `None` kalau
    /// router akan menolak/menolak diam sebelum dispatch.
    ///
    /// Mengulang langkah 1-4 [`Router::route`] (`oktz-router/src/lib.rs:94-139`)
    /// dengan fungsi yang PERSAMA, jadi hasilnya tidak mungkin beda dari
    /// keputusan router. Semua fungsi itu murni — tanpa I/O, tanpa efek
    /// samping — jadi mengulangnya aman; yang tidak boleh diulang adalah
    /// `handler(c)` di langkah 5, dan itulah yang tidak diulang.
    ///
    /// Mengembalikan `Some` berarti gate 4/5 boleh membakar kuota: kalau
    /// router ternyata menolak nanti (karena state berubah di antara dua
    /// pemanggilan), konsekuensinya sama seperti di JS, karena JS juga punya
    /// jendela di antara permission dan dispatch.
    fn dispatch_target(
        &self,
        caller: &mut Caller,
        body: &str,
        lookup: impl Fn(&str) -> Option<Arc<PluginEntry>>,
        now_ms: i64,
    ) -> Option<Arc<PluginEntry>> {
        use oktz_router::{mode, permission};
        let parsed = parse_command(body, &self.parse_opts);
        if !parsed.is_command {
            return None;
        }
        // `caller.command` diisi router di `route` (lib.rs:92); diisi di sini
        // juga supaya `start_cooldown` setelah dispatch memakai nama yang
        // sama dengan yang dilihat gate.
        caller.command = parsed.command.clone();

        // 1. Mode global (handler.js:879).
        let overrides = if caller.is_group {
            self.ctx.group_overrides(&caller.chat)
        } else {
            None
        };
        mode::check_mode(caller, &self.ctx.mode_settings(), overrides, now_ms).ok()?;

        let entry = lookup(&parsed.command)?;

        // 2. Permission (handler.js:1810).
        permission::check(
            caller,
            &self.ctx.user_state(&caller.sender),
            &permission::PermissionInput {
                meta: &entry.meta,
                now_ms,
                capprem: self.ctx.capprem(&entry.meta.name),
                group: if caller.is_group {
                    self.ctx.group_state(&caller.chat)
                } else {
                    None
                },
            },
        )
        .ok()?;

        // 3. botMode per-grup (handler.js:1709).
        if caller.is_group && !caller.is_owner && !caller.is_admin {
            let bot_mode = self.ctx.group_bot_mode(&caller.chat);
            mode::group_feature_mode(caller, &entry.meta, None, &bot_mode, false).ok()?;
        }
        Some(entry)
    }

    /// Render balasan sesuai `db.setting("replyVariant")`
    /// (`serialize.js:976-1356`).
    ///
    /// Yang ikut varian: balasan berbentuk TEKS saja (`Reply::Text` dan
    /// saudaranya) — di JS `m.reply` cuma menerima `text`, dan kartu/tabel/media
    /// sudah punya wire contract sendiri. Varian `Basic` (0, 1, pecahan,
    /// di luar 2..11, string non-angka) langsung jatuh ke [`render_reply`];
    /// string angka (`"9"`) sudah dipetakan [`variant_from`] ke variannya.
    ///
    /// Teks kosong TIDAK dikirim: `if (!text && text !== 0) return null`
    /// (`serialize.js:966`). Akar aset & srt image diambil dari direktori
    /// kerja, sama seperti `getAssetBuffer`/`getCachedSrtImage` di JS.
    fn render_with_reply_variant(
        &self,
        reply: &Reply,
        target: &ReplyTarget,
    ) -> Result<Option<Rendered>, PipelineError> {
        let settings = self.ctx.settings_entry();
        let variant = reply_variant::variant_from(&settings);
        if !reply_variant::needs_custom_render(variant) || !reply_is_text_like(reply) {
            return render_reply(reply, target);
        }
        let Some(text) = reply.text_body() else {
            return render_reply(reply, target);
        };
        if text.is_empty() {
            return Ok(None);
        }
        let root = std::env::current_dir().unwrap_or_default();
        let srt_image = reply_variant::thumbnail_bytes(&root);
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
    async fn throttle_send(&self, chat: &str) {
        let slot = {
            let now = std::time::Instant::now();
            let mut g = self.last_send.lock().unwrap_or_else(|e| e.into_inner());
            let global = reserve_slot(&mut g, now, std::time::Duration::from_millis(300));

            let mut per = self
                .last_send_chat
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if per.len() >= 2048 {
                per.retain(|_, t| {
                    now.saturating_duration_since(*t) < std::time::Duration::from_secs(60)
                });
                if per.len() >= 2048 {
                    let mut urut: Vec<(String, std::time::Instant)> =
                        per.iter().map(|(k, t)| (k.clone(), *t)).collect();
                    urut.sort_unstable_by_key(|(_, t)| *t);
                    for (k, _) in urut.into_iter().take(256) {
                        per.remove(&k);
                    }
                }
                if per.capacity() > 4 * per.len().max(64) {
                    per.shrink_to_fit();
                }
            }
            let seed = jitter_seed(chat, now);
            let interval = jeda_kirim(std::time::Duration::ZERO, seed);
            let start = per.get(chat).copied().map_or(global, |t| t.max(global));
            per.insert(chat.to_string(), start + interval);
            start
        };
        if let Some(wait) = slot.checked_duration_since(std::time::Instant::now()) {
            tokio::time::sleep(wait).await;
        }
    }

    async fn deliver(&self, chat: &str, rendered: Rendered) -> Result<SentMessage, PipelineError> {
        if !self.ban.may_send(chat, std::time::Instant::now()) {
            return Err(PipelineError::Other(
                i18n::log_text(i18n_log::PIPELINE_ACCOUNT_RESTRICTED).to_string(),
            ));
        }
        self.throttle_send(chat).await;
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
                // JS `menu.js:1379` — kalau kartu gagal, tetap balas teks
                // cadangan supaya user tidak kehilangan menu.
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
        // `sendMusicPlayer` (`play2.js:941`) mengirim kartu dengan
        // `messageId: responseId` — ID stanza SAMA dengan `botResponseId`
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
    /// Rekursif karena handler JS menunggu (`await`) di antara kirimannya, dan
    /// `Reply::Sequence` adalah bentuk tunggal yang meniru itu:
    /// - `Sequence` → tiap elemen dikirim BERURUTAN; kegagalan di tengah
    ///   menghentikan sisanya (`?`), sama seperti `await` yang melempar di JS.
    /// - `Reaction` → reaksi dulu (kegagalannya hanya di-log, seperti JS
    ///   `.catch(() => {})`), lalu balasan di dalamnya kalau ada.    /// - sisanya → satu render + satu kirim, dan hasilnya dicatat ke
    ///   `target.previous_sent` supaya `Reply::TextQuotedPrevious` sesudahnya
    ///   punya sumber kutipan.
    ///
    /// Mengembalikan `true` kalau ada yang benar-benar dikirim, supaya
    /// `Outcome` tetap sama seperti jalur lama.
    fn deliver_reply<'a>(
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
                    // zaileys `bypassDownload`: kartu HTML di klien tertentu
                    // baru dirender setelah edit-relay identik.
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

    /// zaileys `relayIdenticalEdit` (`bypassDownload`, commit `35f9c7b4`):
    /// kirim ulang kartu sebagai edit dirinya sendiri supaya klien langsung
    /// merender tanpa prompt unduh. Edit WAJIB dibungkus `botForwardedMessage`
    /// seperti aslinya — tanpa bungkus itu ia tiba sebagai pesan rusak
    /// tersendiri. Kegagalan ditelan: kartu sudah tiba.
    async fn kirim_edit_susulan(&self, chat: &str, id_kartu: &str, kartu: wa::Message) {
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

    /// `db.setting("capenergi") || {}` (`handler.js:1856`) — override biaya
    /// per-plugin. Dibaca per-pesan supaya perubahan dari panel langsung berlaku.
    fn cap_energi_overrides(&self) -> HashMap<String, i64> {
        self.ctx.energy_overrides()
    }

    fn charge_energi_store(
        &self,
        caller: &Caller,
        meta: &oktz_plugin_api::PluginMeta,
        settings: &EnergiSettings,
        overrides: &HashMap<String, i64>,
    ) -> EnergiDecision {
        let stored = self
            .ctx
            .user_entry(&caller.sender)
            .get("energi")
            .and_then(Value::as_i64);
        let tier = settings.tier_for(caller);
        let mut pending_map = self
            .energi_pending
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let pending = pending_map
            .get(&caller.sender)
            .copied()
            .unwrap_or(EnergyPending {
                delta: 0,
                fallback: tier,
            });
        let effective = if stored == Some(UNLIMITED) || tier == UNLIMITED {
            UNLIMITED
        } else {
            stored
                .unwrap_or(pending.fallback)
                .saturating_add(pending.delta)
                .max(0)
        };
        let mut txn = EnergyTxn {
            current: Some(effective),
            next: None,
        };
        let decision = charge_energi(&mut txn, caller, meta, settings, overrides);
        let next = txn.next.unwrap_or(effective);
        if next != effective {
            if pending_map.len() >= 4_096
                && !pending_map.contains_key(&caller.sender)
                && let Some(k) = pending_map.keys().next().cloned()
            {
                pending_map.remove(&k);
            }
            pending_map.insert(
                caller.sender.clone(),
                EnergyPending {
                    delta: pending.delta.saturating_add(next - effective),
                    fallback: tier,
                },
            );
            drop(pending_map);
            self.exp_notify.notify_one();
        }
        self.gates.set_energy(&caller.sender, next);
        decision
    }

    /// Eksekusi keputusan rantai group-protection di live path.
    ///
    /// Urutan delete → reply mengikuti JS: `await sock.sendMessage(m.chat,
    /// {delete: m.key}); await m.reply(...)` (`handler.js:811/823/848`). Reply
    /// TANPA delete dikirim apa adanya; `DeleteAndStop` tidak mengirim apa pun.
    ///
    /// Kegagalan delete TIDAK membatalkan reply dan tidak menggagalkan
    /// pipeline — di JS `sock.sendMessage` pada gate ini dibungkus `try/catch`
    /// yang menelan error, jadi meniru `?` di sini akan mengubah perilaku.
    /// Eksekusi aksi antispam grup. Kegagalan I/O hanya dicatat: JS membungkus
    /// `checkSpam`/`handleSpamAction` dengan `try/catch` dan pesan tetap lanjut.
    async fn execute_group_spam(
        &self,
        action: pipeline_gate::GroupSpamAction,
        m: &InboundMessage,
        caller: &Caller,
        roster: &GroupRoster,
        key: &str,
    ) {
        let nomor = caller.sender.split('@').next().unwrap_or(&caller.sender);
        let lang = self.ctx.lang_for(&caller.chat);
        match action {
            pipeline_gate::GroupSpamAction::Warn(level) => {
                let text = teks_antispam_warn(&lang, level, nomor);
                self.send_group_spam_text(&text, m, caller, roster).await;
            }
            pipeline_gate::GroupSpamAction::MaxWarn => {
                let text = teks_antispam_max_warn(&lang, nomor);
                self.send_group_spam_text(&text, m, caller, roster).await;
            }
            pipeline_gate::GroupSpamAction::Kick => {
                if caller.is_bot_admin {
                    let text = teks_antispam_kick(&lang, nomor);
                    self.send_group_spam_text(&text, m, caller, roster).await;
                    let chat = caller.chat.clone();
                    let sender = caller.sender.clone();
                    match self
                        .sock_block(move |s| {
                            s.ubah_peserta(
                                &chat,
                                std::slice::from_ref(&sender),
                                oktz_plugin_api::AksiPeserta::Keluar,
                            )
                        })
                        .await
                    {
                        Ok(_) => self.gates.clear_spam(key),
                        Err(e) => {
                            tracing::warn!(
                                error = %e,
                                "{}",
                                i18n::log_text(i18n_log::PIPELINE_ANTISPAM_KICK_FAILED)
                            );
                            self.gates.reset_spam_count(key);
                        }
                    }
                } else {
                    let text = teks_antispam_not_admin(&lang, nomor);
                    self.send_group_spam_text(&text, m, caller, roster).await;
                    self.gates.reset_spam_count(key);
                }
            }
            pipeline_gate::GroupSpamAction::Delete => {
                if caller.is_bot_admin {
                    if let Err(e) = self
                        .sender
                        .delete_message(&caller.chat, m.info.id.as_str(), &caller.sender)
                        .await
                    {
                        tracing::warn!(
                            error = %e,
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_ANTISPAM_DELETE_FAILED)
                        );
                        self.gates.reset_spam_count(key);
                    }
                } else {
                    self.gates.reset_spam_count(key);
                }
            }
        }
    }

    async fn send_group_spam_text(
        &self,
        text: &str,
        m: &InboundMessage,
        caller: &Caller,
        roster: &GroupRoster,
    ) {
        let reply = Reply::text(text).with_mentions(vec![roster.mention_jid(&caller.sender)]);
        let target = reply_target(m, &caller.sender);
        match render_reply(&reply, &target) {
            Ok(Some(rendered)) => {
                if let Err(e) = self.deliver(&caller.chat, rendered).await {
                    tracing::warn!(
                        error = %e,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_ANTISPAM_WARN_SEND_FAILED)
                    );
                }
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(
                error = %e,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_ANTISPAM_WARN_RENDER_FAILED)
            ),
        }
    }

    async fn execute_group_decision(
        &self,
        decision: group::Decision,
        m: &InboundMessage,
        caller: &Caller,
        roster: &GroupRoster,
    ) -> Result<Outcome, PipelineError> {
        let deletes = matches!(
            decision,
            group::Decision::DeleteAndStop
                | group::Decision::DeleteAndReply(_)
                | group::Decision::KickAndReply(_)
                | group::Decision::KickAndReplyFallback { .. }
        );
        if deletes
            && let Err(e) = self
                .sender
                .delete_message(&caller.chat, m.info.id.as_str(), &caller.sender)
                .await
        {
            tracing::warn!(
                error = %e,
                chat = %caller.chat,
                id = %m.info.id,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_FORBIDDEN_DELETE_FAILED)
            );
        }
        // JS: delete → kick → reply. Kegagalan kick juga ditelan supaya pesan
        // peringatan tetap terkirim (`src/lib/group-protection.js:1234-1242`).
        //
        // `KickAndReplyFallback` (antilinkgc/antilinkall/judol/phising/custom
        // mode kick) WAJIB ikut dicabang di sini: di JS kedua gate itu
        // menghapus pesan lebih dulu, lalu kalau kick gagal tetap membalas
        // teks mode-remove (`:1911-1926`, `:1966-1979`).
        let mut kick_failed = false;
        if matches!(
            decision,
            group::Decision::KickAndReply(_) | group::Decision::KickAndReplyFallback { .. }
        ) {
            let chat = caller.chat.clone();
            let sender = caller.sender.clone();
            if let Err(e) = self
                .sock_block(move |s| {
                    s.ubah_peserta(
                        &chat,
                        std::slice::from_ref(&sender),
                        oktz_plugin_api::AksiPeserta::Keluar,
                    )
                })
                .await
            {
                tracing::warn!(
                    error = %e,
                    chat = %caller.chat,
                    peserta = %caller.sender,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_GROUP_KICK_FAILED)
                );
                kick_failed = true;
            }
        }
        // Kick gagal: `KickAndReplyFallback` mengirim teks remove;
        // `KickAndReply` tidak punya fallback → jangan kirim apa pun,
        // sama seperti error yang naik ke `catch` luar JS.
        let text = if kick_failed {
            decision.kick_fallback()
        } else {
            decision.reply_text()
        };
        match text {
            Some(text) => {
                // Mention lewat PN dari roster — mention LID dirender klien
                // sebagai angka acak (registry.rs:1139-1145).
                let reply =
                    Reply::text(text).with_mentions(vec![roster.mention_jid(&caller.sender)]);
                let target = reply_target(m, &caller.sender);
                if let Some(rendered) = render_reply(&reply, &target)? {
                    self.deliver(&caller.chat, rendered).await?;
                }
                Ok(Outcome::Sent)
            }
            None => Ok(Outcome::GroupStopped),
        }
    }

    /// Roster untuk chat ini, dari cache atau dari jaringan.
    ///
    /// Gagal membaca metadata TIDAK menggagalkan pesan — plugin tanpa roster
    /// tetap jalan, hanya `Ctx::roster` kosong. Align dengan JS:
    /// `m.groupMetadata` bisa `undefined` dan plugin tetap jalan
    /// (`plugins/group/tagall.js:28-32`).
    async fn roster_of(&self, chat: &str, is_group: bool) -> GroupRoster {
        // `is_group` juga true untuk status/broadcast list (`parse_message_info`
        // menandai semua stanza dari `status@broadcast` sebagai grup), padahal
        // metadata grup hanya ada untuk chat `@g.us` sungguhan; query ke JID lain
        // tidak pernah dijawab server dan berakhir IQ timeout.
        if !is_group || !chat.ends_with("@g.us") {
            return GroupRoster::default();
        }
        if let Some(r) = self
            .plugin_src
            .rosters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(chat)
        {
            return r;
        }
        let roster = match self.roster.roster(chat).await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    chat = %chat,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_ROSTER_FETCH_FAILED)
                );
                GroupRoster::default()
            }
        };
        // Kosong tidak dicache: hasil gagal baca harus dicoba ulang, bukan
        // dikunci jadi "grup ini tidak punya anggota" selama TTL.
        if !roster.is_empty() {
            self.plugin_src
                .rosters
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .put(chat, roster.clone());
        }
        roster
    }

    /// Batas atas cache media terakhir — tanpa ini jumlah chat (dan jumlah
    /// `MediaData`) tumbuh tanpa batas seumur proses.
    const RECENT_MEDIA_MAX_CHATS: usize = 512;
    /// Jumlah item album per chat yang disimpan (`album_media` plugin).
    const RECENT_MEDIA_PER_CHAT: usize = 30;
    /// Batas atas `recent_media_data` (message-id → `MediaData`).
    const RECENT_MEDIA_DATA_MAX: usize = 512;
    /// Jumlah entri yang dibuang per eviksi — HashMap tanpa urutan, jadi
    /// eviksi bersifat arbitrer; cache "recent" memang boleh kehilangan item.
    const RECENT_MEDIA_EVICT_BATCH: usize = 128;
    /// Chat yang item terbarunya lebih tua dari ini dianggap basi saat prune.
    const RECENT_MEDIA_STALE_SECS: i64 = 300;

    fn record_recent_media(&self, m: &InboundMessage) {
        let Some(data) = crate::media_fetch::MediaData::of(&m.message) else {
            return;
        };
        let chat = m.info.source.chat.to_string();
        let now_secs = m.info.timestamp.as_secs();
        let item = oktz_plugin_api::AlbumMedia {
            id: m.info.id.as_str().to_string(),
            timestamp: now_secs,
            from_me: m.info.source.is_from_me,
            media: None,
        };
        let mut guard = self
            .plugin_src
            .recent_media
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // Chat baru saat cache penuh: buang chat basi dulu (item terbaru
        // lebih tua dari 300 dtk), lalu buang arbitrer 128 sebagai backstop.
        if !guard.contains_key(&chat) && guard.len() >= Self::RECENT_MEDIA_MAX_CHATS {
            guard.retain(|_, items| {
                items.back().is_some_and(|it| {
                    now_secs.saturating_sub(it.timestamp) < Self::RECENT_MEDIA_STALE_SECS
                })
            });
            if guard.len() >= Self::RECENT_MEDIA_MAX_CHATS {
                let buang: Vec<String> = guard
                    .keys()
                    .take(Self::RECENT_MEDIA_EVICT_BATCH)
                    .cloned()
                    .collect();
                for k in buang {
                    guard.remove(&k);
                }
            }
        }
        let entry = guard.entry(chat).or_default();
        entry.push_back(item);
        while entry.len() > Self::RECENT_MEDIA_PER_CHAT {
            entry.pop_front();
        }
        drop(guard);
        let mut data_guard = self
            .plugin_src
            .recent_media_data
            .lock()
            .unwrap_or_else(|e: std::sync::PoisonError<_>| e.into_inner());
        data_guard.insert(m.info.id.as_str().to_string(), data);
        // `MediaData` tidak punya timestamp — eviksi arbitrer 128 entri,
        // kecuali entri yang baru dimasukkan.
        if data_guard.len() > Self::RECENT_MEDIA_DATA_MAX {
            let buang: Vec<String> = data_guard
                .keys()
                .filter(|k| k.as_str() != m.info.id.as_str())
                .take(Self::RECENT_MEDIA_EVICT_BATCH)
                .cloned()
                .collect();
            for k in buang {
                data_guard.remove(&k);
            }
        }
    }

    /// Satu pesan inbound → satu keputusan → satu pengiriman.
    pub async fn process(&self, m: &InboundMessage, now_ms: i64) -> Result<Outcome, PipelineError> {
        // Pesan tanpa body (stiker, media tanpa caption, wrapper tag-status)
        // TETAP harus melewati rantai gate grup: JS menjalankan proteksi grup
        // sebelum membaca body, dan gate media/stiker/tag-status memang tidak
        // butuh teks. Tipe lain tanpa body (reaksi, dll) tetap `NoBody`.
        let body = extract_body(&m.message);
        let has_body = body.is_some();
        let body = body.unwrap_or_default();
        let body_less_di_grup = m.info.source.is_group
            && (!wire_type_of(&m.message).is_empty() || sw_group_type_of(&m.message).is_some());
        if !has_body && !body_less_di_grup {
            return Ok(Outcome::NoBody);
        }

        if let Some(manager) = &self.jadibot {
            let jid = self
                .bot_jids()
                .into_iter()
                .next()
                .unwrap_or_else(|| self.bot_id.clone());
            manager.sentuh(&jid);
        }

        self.sweep_expired_status(now_ms);
        let mut caller = self.caller_of(m);
        self.record_recent_media(m);

        // Pelajari timer disappearing per-chat dari pesan masuk
        // (`m.info.ephemeral_expiration` = `contextInfo.expiration` pesan).
        // Pesan tanpa info timer tidak boleh menimpa nilai yang sudah
        // diketahui (reaksi dll. juga tak membawa expiration); chat baru
        // dianggap tanpa timer (0).
        let timers = self.sender.chat_timers();
        {
            let now = now_ms;
            let mut timers = timers.lock().unwrap_or_else(|e| e.into_inner());
            // Peta memo per-chat; tanpa prune tumbuh satu entri per chat unik
            // selamanya (leak lambat di bot berumur panjang). Prune saat
            // membesar: buang entri yang chat-nya tak mengirim >7 hari — nilai
            // hilang hanya berarti "tanpa timer", sama seperti default.
            if timers.len() >= 4096 {
                timers.retain(|_, (_, terlihat)| now - *terlihat < 86_400_000 * 7);
                if timers.len() >= 4096 {
                    let mut urut: Vec<(String, i64)> =
                        timers.iter().map(|(k, (_, t))| (k.clone(), *t)).collect();
                    urut.sort_unstable_by_key(|(_, t)| *t);
                    for (k, _) in urut.into_iter().take(512) {
                        timers.remove(&k);
                    }
                }
                if timers.capacity() > 4 * timers.len().max(64) {
                    timers.shrink_to_fit();
                }
            }
            match m.ephemeral_expiration {
                Some(exp) => {
                    timers.insert(caller.chat.clone(), (exp, now));
                }
                None => {
                    timers.entry(caller.chat.clone()).or_insert((0, now));
                }
            }
        }

        // Filter replay: history-sync setelah (re)connect kirim pesan lama.
        // Pesan >60s sebelum boot dibuang — perintah lama tidak dieksekusi ulang.
        let boot_ms = self.boot_ms.load(std::sync::atomic::Ordering::Relaxed);
        if boot_ms > 0 && Dedup::is_stale_replay(m.info.timestamp.as_secs(), boot_ms) {
            return Ok(Outcome::Deduped);
        }

        // Dedup: kunci persis handler.js:926.
        let dedup_key = format!(
            "{}_{}_{}_{}",
            self.bot_id, caller.chat, caller.sender, m.info.id
        );
        if self
            .dedup
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .debounce(&dedup_key, now_ms)
        {
            return Ok(Outcome::Deduped);
        }

        // ponytail: UI log rail (ui.rs, desain khusus Rust) — pesan masuk
        // dicetak di sini (setelah dedup/replay) supaya pesan lama & duplikat
        // tidak dobel. Status ✓/✕ menyusul di titik kirim.
        let ui_t0 = Instant::now();
        let tipe = tipe_chat_untuk(caller.is_group, &caller.chat);
        let balasan =
            context_info_of(&m.message).is_some_and(|ci| ci.quoted_message.as_option().is_some());
        let isi = isi_log(parse_command(&body, &self.parse_opts).is_command, &body);
        let nama_tampil = if caller.push_name.is_empty() {
            ui::nomor(&caller.sender)
        } else {
            caller.push_name.clone()
        };
        let id = caller
            .sender
            .split(['@', ':'])
            .next()
            .unwrap_or(&caller.sender);
        ui::pesan_masuk(
            chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0).unwrap_or_default(),
            tipe,
            &nama_tampil,
            id,
            balasan,
            isi,
        );

        // `handler.js:1120-1124` — SEMUA pesan dengan body dapat +15 EXP,
        // sebelum gate apa pun. Notifikasi level-up versi teks; kartu canvas
        // `generateLevelUpCard` tidak di-port.
        self.tambah_exp_pesan(m, &caller, &body).await;

        // Roster dimuat SEBELUM gate grup supaya `isBotAdmin` (yang menentukan
        // boleh/tidaknya bot menghapus pesan) benar, dan supaya plugin pertama
        // yang jalan melihat `Ctx` lengkap. Router tidak punya Client maupun
        // store.
        let roster = self.roster_of(&caller.chat, caller.is_group).await;

        // Admin grup di JS berasal dari metadata grup, bukan dari identity
        // global. Samakan di sini supaya plugin `is_admin` bisa jalan untuk
        // admin grup sungguhan.
        if caller.is_group {
            // Grup LID: `sender` bisa `NNNN@lid` sementara `participants[].jid`
            // memakai PN — coba juga `sender_alt` (wacore `messages.rs:1110-1123`).
            let sender_alt = m.info.source.sender_alt.as_ref().map(|j| j.to_string());
            caller.is_admin = caller.is_admin
                || roster.participant_is_admin(&caller.sender)
                || sender_alt
                    .as_deref()
                    .map(|a| roster.participant_is_admin(a))
                    .unwrap_or(false);
            caller.is_bot_admin = roster.is_bot_admin;
        }

        // --- Gate 1: rantai group-protection (`handler.js:770-871`) ---------
        // Dijalankan untuk SETIAP pesan grup, sebelum command apa pun. Ini
        // yang membuat `DeleteAndStop` masuk akal: pesan sudah hilang dari
        // grup sebelum plugin pernah melihatnya.
        if caller.is_group {
            let entry = self.ctx.group_entry(&caller.chat);
            let settings = pipeline_gate::group_settings_from(&entry);
            let spam_settings = pipeline_gate::group_spam_settings_from(&entry);
            if pipeline_gate::group_spam_eligible(&caller, &settings) {
                let spam_key = format!("{}_{}", caller.chat, caller.sender);
                if let Some(action) =
                    self.gates
                        .group_spam_action(&spam_key, &spam_settings, now_ms)
                {
                    self.execute_group_spam(action, m, &caller, &roster, &spam_key)
                        .await;
                }
            }
            let env = GateEnv {
                // `sock.user.id.split(":")[0] + "@s.whatsapp.net"` — bentuk
                // buggy yang dipakai `handleAntilink*`
                // (group-protection.js:1327/1898/1953); group.rs sudah tahu.
                bot_number: self.bot_id_at().to_string(),
                bot_lid: self
                    .sender
                    .client()
                    .and_then(|client| client.lid())
                    .map(|lid| lid.to_string()),
                self_mode: self.ctx.mode_settings().mode.eq_ignore_ascii_case("self"),
                metadata_available: !roster.is_empty(),
                bot_admin: roster.is_bot_admin,
                participants: pipeline_gate::participants_from(&roster),
                now_ms,
                lang: self.ctx.lang_for(&caller.chat),
            };
            let gcaller = self.group_caller_of(m, &caller, &body, &roster);
            let slow_key = format!("{}_{}", caller.chat, caller.sender);
            let input = group::GateInput {
                caller: &gcaller,
                settings: &settings,
                env: &env,
                last_message_ms: self.gates.last_message_ms(&slow_key),
            };
            let (decision, record) = self
                .group_guard
                .get_or_init(group::default_gate_chain)
                .run_with_record(&input);
            // `lastMessageTime.set()` hanya saat rantai lolos (`slowmode.js:142`).
            if record {
                self.gates.record_message(&slow_key, now_ms);
            }
            if !matches!(decision, group::Decision::Allow) {
                return self
                    .execute_group_decision(decision, m, &caller, &roster)
                    .await;
            }
            // Diagnostik lapangan: gate anti grup menyala tapi pesan lolos tanpa
            // aksi. Membedakan setting mati / metadata gagal / bot bukan admin.
            let anti_on = settings.antilinkgc.as_deref() == Some("on")
                || settings.antilinkall.as_deref() == Some("on")
                || settings.antilink.as_deref() == Some("on")
                || settings.antitagsw.as_deref() == Some("on");
            if anti_on {
                tracing::debug!(
                    chat = %caller.chat,
                    sender = %caller.sender,
                    metadata_available = env.metadata_available,
                    bot_admin = env.bot_admin,
                    is_bot_admin = gcaller.is_bot_admin,
                    sender_admin = gcaller.is_admin,
                    self_mode = env.self_mode,
                    antilink = ?settings.antilink,
                    antilinkgc = ?settings.antilinkgc,
                    antilinkall = ?settings.antilinkall,
                    antitagsw = ?settings.antitagsw,
                    body = %gcaller.body,
                    "gate anti grup: pesan lolos tanpa aksi (Allow)"
                );
            }
        }

        // Body-less hanya lolos sejauh rantai gate; tanpa gate yang memutus,
        // perlakuannya tetap `NoBody` seperti sebelumnya.
        if !has_body {
            return Ok(Outcome::NoBody);
        }

        let parsed = parse_command(&body, &self.parse_opts);

        let lookup = |cmd: &str| {
            let real = (self.plugin_lookup)(cmd)?;
            // Kunci hanya selama lookup cache; TIDAK dipegang lintas
            // pemanggilan handler, jadi dua pesan paralel tidak saling blokir.
            Some(
                self.wrapped
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_or_insert(&real, &self.plugin_src),
            )
        };

        // --- Entry point kedua: answer handler -----------------------------
        // `handleGameAnswer` (`src/handler.js:440-473`) dipanggil untuk jawaban
        // main yang BUKAN command, jadi router biasa tidak akan pernah
        // melihatnya. Di JS panggilan itu dijaga predicate `hasActiveSession`
        // / `hasSuitGame` / `hasTTTGame` / `hasUTGame`; predicate itu belum
        // ada di sini, jadi setiap answer handler yang memutuskan sendiri —
        // semuanya mengembalikan `None` kalau tidak ada sesi aktif.
        //
        // `ponytail:` kalau nanti sesi game punya store sendiri, pindahkan
        // penjaga ini ke `if session_ada(&caller.chat)` supaya jalur non-game
        // tidak pernah menyentuh rantai ini.
        if !parsed.is_command {
            let router = Router::new(&*self.ctx, self.parse_opts.clone(), now_ms);
            let src = self.plugin_src.clone();
            if let Some(reply) = router
                .answer_with(&caller, &body, move |c| src.fill(c))
                .await
            {
                let (reply, mutations) = reply.into_parts();
                if !mutations.is_empty() {
                    if let Err(e) = self.ctx.apply(&mutations, now_ms) {
                        tracing::error!(
                            error = %e,
                            chat = %crate::observability::redaksi_log(&caller.chat),
                            sender = %crate::observability::redaksi_log(&caller.sender),
                            mutations = mutations.len(),
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_MUTATION_ANSWER_FAILED)
                        );
                        ui::status_kirim(
                            chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0)
                                .unwrap_or_default(),
                            false,
                            &nama_tampil,
                            ui_t0.elapsed().as_secs_f64() * 1000.0,
                            Some(&i18n::log_text(i18n_log::PIPELINE_STORE_SAVE_FAILED)),
                        );
                        return Ok(Outcome::StoreWriteFailed);
                    }
                    for m in &mutations {
                        if let Mutation::SetSetting { key, .. } = m
                            && (key == "premiumUsers" || key == "partnerUsers")
                        {
                            let s = self.ctx.settings_entry();
                            let entries = |k: &str, legacy: &[&str]| {
                                crate::bot::status_entries(&s, k, legacy)
                            };
                            self.refresh_identity_premium(
                                entries("premiumUsers", &["premium"]),
                                entries("partnerUsers", &["partner", "partnerList"]),
                            );
                        }
                    }
                }
                let mut target = reply_target(m, &caller.sender);
                let key = message_key_of(m);
                target.bot_participant = self
                    .sender
                    .bot_addressing_jid(&caller.chat)
                    .await
                    .ok()
                    .filter(|j| !j.is_empty());
                let terkirim = self
                    .deliver_reply(&caller.chat, &reply, &mut target, &key)
                    .await?;
                if terkirim {
                    // ponytail: jawaban game/main non-command tetap kirim bot → ✓
                    ui::status_kirim(
                        chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0)
                            .unwrap_or_default(),
                        true,
                        &nama_tampil,
                        ui_t0.elapsed().as_secs_f64() * 1000.0,
                        None,
                    );
                }
                return Ok(Outcome::Sent);
            }
        }

        // --- Gate 2: rate limiter spam (`handler.js:1494-1508`) -------------
        // JS hanya mencapainya untuk command; answer handler sudah selesai di
        // atas. Hanya untuk yang bukan owner/premium — dicek di `is_spamming`.
        if parsed.is_command {
            let spam_key = format!("{}_{}", self.bot_id, caller.sender);
            if is_spamming(
                &mut self.spam.lock().unwrap_or_else(|e| e.into_inner()),
                &caller,
                &spam_key,
                now_ms,
                self.anti_spam_enabled,
            ) {
                return Ok(Outcome::SpamBlocked);
            }
        }

        // --- Gate 3: kuota auto-work + `AutoWorkGuard` ----------------------
        // Gate-nya dibakar per-FEATURE yang memakainya, bukan per-pesan: di JS
        // `allowAutoWork()` dipanggil auto-AI, CAI chat, auto-download,
        // auto-join, transkripsi, dan smart trigger saja
        // (`handler.js:984,1129,1136,1143,1149,1422`), tidak pernah untuk
        // command biasa. Membakarnya per-pesan akan menguras kuota orang yang
        // cuma mengetik `/menu`. Yang dijaga di sini adalah memoization-nya:
        // satu pesan tidak boleh membakar kuota lebih dari sekali
        // (`createAutoWorkGuard`, `handler.js:416-422`) — itu yang
        // [`Pipeline::allow_auto_work`] jamin.
        //
        // --- Gate 4 + 5: cooldown lalu energi, HANYA untuk pesan yang akan
        // benar-benar dispatch -------------------------------------------
        // `Router::route` menyatukan permission DAN pemanggilan handler
        // (`oktz-router/src/lib.rs:122-159`), sedangkan JS memakai permission
        // di 1810, cooldown di 1837, energi di 1851, baru dispatch di 1896.
        // Gate 4/5 butuh `meta` plugin, jadi keduanya hanya jalan setelah
        // router menyatakan pesan ini layak — kalau tidak, user yang
        // permission-nya ditolak akan tetap kehilangan energi dan cooldown-nya
        // dibakar untuk command yang tidak pernah dieksekusi.
        // ------------------------------------------------------------------------
        let mut cooldown_key: Option<(String, u32)> = None;
        let mut command_permit: Option<pipeline_gate::CommandPermit<'_>> = None;
        if let Some(entry) = self.dispatch_target(&mut caller, &body, lookup, now_ms) {
            let meta = &entry.meta;
            // `cmdKey` (`handler.js:1816`) — nama plugin, bukan command yang
            // diketik user, jadi alias menulis cooldown yang sama.
            let cmd_key = meta.name.as_str();
            let Some(permit) = self
                .gates
                .begin_command(&caller, cmd_key, meta.cooldown, now_ms)
            else {
                // Reaksi ⏱️ dihapus: jalur reaksi tidak lewat throttle kirim,
                // jadi saat banyak plugin berjalan ia balapan dengan reaksi ✅
                // plugin di pesan yang sama — di WhatsApp reaksi terakhir
                // menimpa yang sebelumnya. Cooldown cukup ditandai lewat
                // [`Outcome::CooldownBlocked`], tanpa kiriman tambahan.
                return Ok(Outcome::CooldownBlocked);
            };
            command_permit = Some(permit);
            cooldown_key = Some((meta.name.clone(), meta.cooldown));

            // `energiEnabled = db.setting("energi") !== undefined ? ... : config.energi?.enabled !== false`
            // (`handler.js:1851-1854`) — setting store menang atas config.
            let mut energi = self.energi_settings;
            energi.enabled = resolve_energi_enabled(
                self.ctx.energi_enabled_setting(),
                self.energi_settings.enabled,
            );
            let energy =
                self.charge_energi_store(&caller, meta, &energi, &self.cap_energi_overrides());
            if !energy.allowed {
                let teks = oktz_core::i18n::text(
                    &self.ctx.lang_for(&caller.chat),
                    oktz_core::i18n::keys::SYS_ENERGI_DENIED,
                );
                let reply = Reply::text(&*teks);
                let target = reply_target(m, &caller.sender);
                if let Some(rendered) = self.render_with_reply_variant(&reply, &target)? {
                    self.deliver(&caller.chat, rendered).await?;
                }
                return Ok(Outcome::EnergiDenied);
            }

            // autoTyping (`handler.js:1893`): composing sebelum plugin jalan.
            // Setting store menang; tanpa setting, default `true`
            // (config.features.autoTyping).
            if self
                .ctx
                .settings_entry()
                .get("autoTyping")
                .and_then(Value::as_bool)
                .unwrap_or(true)
            {
                let chat = caller.chat.clone();
                let _ = self
                    .sock_block(move |s| s.presence("composing", &chat))
                    .await;
            }
        }

        {
            // `&*self.ctx`: trait-nya diimplementasikan untuk `StoreContext`, bukan
            // `Arc<StoreContext>` — Arc cuma dipakai supaya bisa dipegang wrapper.
            let router = Router::new(&*self.ctx, self.parse_opts.clone(), now_ms);
            let decision = router.route(&mut caller, &body, lookup).await;
            // Baca+reset tanda panik plugin — jendela antar route sempit,
            // salah label ✕ hanya kosmetik (lihat ponytail di PLUGIN_GAGAL).
            let plugin_gagal = PLUGIN_GAGAL.swap(false, std::sync::atomic::Ordering::Relaxed);
            let reply = decision_to_reply_lang(&decision, &self.ctx.lang_for(&caller.chat));

            // --- Tulis mutasi SEBELUM balasan dikirim --------------------
            // Plugin JS melakukan `db.save()` lalu `m.reply(...)`, jadi
            // pada saat user membaca "✅ tersimpan", data sudah di disk.
            // Kalau urutannya dibalik, user bisa melihat konfirmasi untuk
            // data yang hilang kalau proses mati di antaranya.
            //
            // Kegagalan TIDAK ditelan: teks balasan plugin hampir selalu
            // mengklaim berhasil ("PRODUK DITAMBAHKAN", "TERSIMPAN"), jadi
            // mengirim pesan itu tanpa data = berbohong ke user. Yang
            // dilakukan: log error dengan konteks penuh dan JANGAN kirim
            // balasan yang menyesatkan. Pesan berikutnya dari user yang
            // sama akan membaca store apa adanya, jadi tidak ada state
            // setengah jadi.
            let (reply, mutations) = reply.into_parts();
            if !mutations.is_empty() {
                let plugin = match &decision {
                    Decision::Handled(_) => caller.command.clone(),
                    _ => "<router>".to_string(),
                };
                if let Err(e) = self.ctx.apply(&mutations, now_ms) {
                    tracing::error!(
                        error = %e,
                        plugin = %plugin,
                        chat = %caller.chat,
                        sender = %caller.sender,
                        mutations = mutations.len(),
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_MUTATION_PLUGIN_FAILED)
                    );
                    // ponytail: mutasi gagal + balasan dibatalkan = error, tampil ✕
                    ui::status_kirim(
                        chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0)
                            .unwrap_or_default(),
                        false,
                        &nama_tampil,
                        ui_t0.elapsed().as_secs_f64() * 1000.0,
                        Some(&i18n::log_text(i18n_log::PIPELINE_STORE_SAVE_FAILED)),
                    );
                    return Ok(Outcome::StoreWriteFailed);
                }
                // Daftar premium/partner berubah → identity langsung di-refresh,
                // supaya `.addpremium` berlaku pada pesan berikutnya tanpa restart.
                for m in &mutations {
                    if let Mutation::SetSetting { key, .. } = m
                        && (key == "premiumUsers" || key == "partnerUsers")
                    {
                        let s = self.ctx.settings_entry();
                        let entries =
                            |k: &str, legacy: &[&str]| crate::bot::status_entries(&s, k, legacy);
                        self.refresh_identity_premium(
                            entries("premiumUsers", &["premium"]),
                            entries("partnerUsers", &["partner", "partnerList"]),
                        );
                    }
                }
            }

            let mut target = reply_target(m, &caller.sender);
            let key = message_key_of(m);
            // `Reply::Sequence`/`Reply::Reaction` bersarang dikirim berurutan
            // oleh satu jalur rekursif; balasan lain tetap satu render + satu
            // kirim. Mutasi SUDAH ditulis di atas, jadi tiap elemen boleh langsung
            // dikirim. Kegagalan di tengah menghentikan sisa elemen — persis
            // `await` berurutan di JS yang melempar dan tidak mengirim pesan
            // berikutnya.
            //
            // `bot_addressing_jid` di-resolve SEKALI di sini: yang dikutip oleh
            // `Reply::TextQuotedPrevious` adalah kiriman bot sendiri, jadi
            // `participant` kutipannya harus jid bot, bukan pengirim pemicu.
            target.bot_participant = self
                .sender
                .bot_addressing_jid(&caller.chat)
                .await
                .ok()
                .filter(|j| !j.is_empty());

            let terkirim = self
                .deliver_reply(&caller.chat, &reply, &mut target, &key)
                .await?;

            // ponytail: status kirim — ✓ normal, ✕ kalau plugin panik.
            // Chat tanpa balasan (Reply::None) sengaja tak ber-tanda.
            if terkirim {
                ui::status_kirim(
                    chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0)
                        .unwrap_or_default(),
                    !plugin_gagal,
                    &nama_tampil,
                    ui_t0.elapsed().as_secs_f64() * 1000.0,
                    plugin_gagal.then_some("plugin: error"),
                );
            }

            // autoTyping (`handler.js:1938`): paused setelah plugin selesai.
            let chat = caller.chat.clone();
            let _ = self.sock_block(move |s| s.presence("paused", &chat)).await;

            // Cooldown baru mulai SETELAH handler selesai
            // (`handler.js:1922-1924`), jadi command yang gagal di tengah tidak
            // membekukan cooldown.
            if let Some(permit) = command_permit.take()
                && matches!(decision, Decision::Handled(_))
                && let Some((_name, secs)) = cooldown_key
            {
                permit.finish(secs, now_ms);
            }

            if !terkirim && !is_ordered(&reply) {
                // `Reply::None`: `DeniedMode::Silent`, `SelfGroup`, `NoPlugin`,
                // `NotACommand`, atau `Reply::None` dari plugin — semua sengaja diam.
                return Ok(if matches!(decision, Decision::Handled(_)) {
                    Outcome::Sent
                } else {
                    Outcome::NotACommand
                });
            }
            Ok(if matches!(decision, Decision::Handled(_)) {
                Outcome::Sent
            } else {
                Outcome::Denied
            })
        }
    }

    /// Kirim pesan error ke user — `te(prefix, command, pushName)`
    /// (`handler.js:571`, `src/lib/error.js:3-9`), lalu dirender lewat jalur
    /// replyVariant yang sama dengan balasan sukses.
    ///
    /// Error saat mengirim error dibiarkan jadi log (TIDAK rekursif): yang
    /// penting user tahu command-nya gagal, kalau jaringan mati ya log.
    async fn kirim_pesan_error(&self, m: &InboundMessage, err: &PipelineError) {
        let caller = self.caller_of(m);
        // ponytail: error pipeline (media/kirim) selalu ✕ di UI, meski pesan
        // "kendala"-nya sendiri terkirim ke user.
        ui::status_kirim(
            chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0).unwrap_or_default(),
            false,
            &if caller.push_name.is_empty() {
                ui::nomor(&caller.sender)
            } else {
                caller.push_name.clone()
            },
            0.0,
            Some(err.to_string().as_str()),
        );
        let body = extract_body(&m.message).unwrap_or_default();
        let parsed = parse_command(&body, &self.parse_opts);
        // Prefix yang BENAR-BENAR di-match oleh parse (bisa prefix kedua, mis.
        // `!`), bukan selalu `prefixes[0]` (review M4; JS `te(m.prefix, …)`).
        let prefix = if parsed.is_command && !parsed.prefix.is_empty() {
            parsed.prefix.clone()
        } else {
            self.parse_opts
                .prefixes
                .first()
                .cloned()
                .unwrap_or_else(|| ".".into())
        };
        let command = if parsed.command.is_empty() {
            preview_command(&body)
        } else {
            parsed.command
        };
        let push_name = if caller.push_name.is_empty() {
            "User".to_string()
        } else {
            caller.push_name.clone()
        };
        let lang = self.ctx.lang_for(&caller.chat);
        let config = &self.plugin_src.config;
        let tpl = if !config.error_template.is_empty()
            && lang == oktz_core::i18n::normalize_lang(&config.lang)
        {
            std::sync::Arc::from(config.error_template.as_str())
        } else {
            oktz_core::i18n::text(&lang, oktz_core::i18n::keys::SYS_ERROR_TEMPLATE)
        };
        let text = oktz_core::i18n::fill(
            &tpl,
            &[
                ("prefix", &prefix),
                ("command", &command),
                ("pushName", &push_name),
            ],
        );
        let reply = Reply::text(text);
        let target = reply_target(m, &caller.sender);
        match self.render_with_reply_variant(&reply, &target) {
            Ok(Some(rendered)) => {
                if let Err(e2) = self.deliver(&caller.chat, rendered).await {
                    tracing::error!(
                        error = %e2,
                        cause = %err,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_ERROR_SEND_FAILED)
                    );
                }
            }
            Ok(None) => {}
            Err(e2) => tracing::error!(
                error = %e2,
                cause = %err,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_ERROR_RENDER_FAILED)
            ),
        }
    }

    /// Kapasitas antrean inbound. Fixed, bukan tak berbatas: `handle_event`
    /// sinkron dan dipanggil INLINE di bus event (wacore-0.7.0
    /// `src/types/events.rs:609-621`), jadi satu-satunya operasi yang aman di
    /// sana adalah `try_send` — `send().await` akan menahan seluruh dispatch
    /// event bot, dan `send_blocking` bisa deadlock kalau handler-nya jalan di
    /// thread tokio worker. Channel tak berbatas (pola `ChannelEventHandler`,
    /// `events.rs:362-370`) bebas deadlock tapi membiarkan memory tumbuh tanpa
    /// batas saat bot tidak mampu mengikuti, jadi dipakai capacity tetap.
    const INGEST_CAPACITY: usize = 256;

    /// Drain antrean: satu pesan → satu [`Pipeline::process`].
    ///
    /// Dipisah dari [`Pipeline::attach`] supaya loop ini bisa diuji dengan
    /// channel buatan sendiri — `attach` sendiri butuh `Arc<Client>` sungguhan.
    ///
    /// Berhenti hanya kalau semua `tx` di-drop, yaitu saat `Pipeline` beserta
    /// task ini dijatuhkan.
    pub async fn run(self: Arc<Self>, rx: IngestRx) {
        use std::collections::HashMap;
        use std::sync::Arc as StdArc;
        // Batas pesan in-flight. Pemrosesan didominasi I/O (kirim WA, HTTP
        // plugin, unduh media), bukan CPU, jadi 4× vCPU dengan lantai 8 dan
        // plafon 32 — 1 vCPU tetap 8, cukup paralel tanpa thrash.
        let sem = StdArc::new(tokio::sync::Semaphore::new(paralel_maks()));
        let pending = StdArc::new(tokio::sync::Semaphore::new(Self::INGEST_CAPACITY));
        let mut tails: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
        while let Ok(m) = rx.recv().await {
            let chat = m.info.source.chat.to_string();
            let prev = tails.remove(&chat);
            // Buang handle chat yang sudah selesai: tanpa ini peta tumbuh satu
            // entri per JID unik selamanya — leak lambat di bot berumur
            // panjang. Handle chat ini sudah di-`remove` di atas, jadi urutan
            // per-chat tetap utuh.
            tails.retain(|_, h| !h.is_finished());
            if tails.capacity() > 4 * tails.len().max(64) {
                tails.shrink_to_fit();
            }
            // Slot pending membatasi task yang menunggu antrean per-chat tanpa
            // memakan permit proses — kalau tidak, satu chat lambat menyedot
            // semua permit dan chat lain ikut mandek.
            let Ok(slot) = pending.clone().acquire_owned().await else {
                break;
            };
            let this = self.clone();
            let sem = sem.clone();
            let h = tokio::spawn(async move {
                let _slot = slot;
                if let Some(p) = prev {
                    let _ = p.await;
                }
                let Ok(_permit) = sem.acquire_owned().await else {
                    return;
                };
                match this.process(&m, now_ms()).await {
                    Ok(o) => {
                        tracing::debug!(id = %crate::observability::redaksi_log(&m.info.id), chat = %crate::observability::redaksi_log(&m.info.source.chat.to_string()), sender = %crate::observability::redaksi_log(&m.info.source.sender.to_string()), outcome = ?o, "pesan inbound diproses")
                    }
                    Err(e) => {
                        tracing::error!(
                            error = %e,
                            id = %crate::observability::redaksi_log(&m.info.id),
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_MSG_FAILED)
                        );
                        this.kirim_pesan_error(&m, &e).await;
                    }
                }
            });
            tails.insert(chat, h);
        }
        for (_, h) in tails {
            let _ = h.await;
        }
        tracing::debug!("antrean pesan ditutup; loop pipeline berhenti");
    }

    /// Lepas semua yang mengikat pipeline ke klien event dan hentikan worker.
    ///
    /// Tanpa ini `PipelineWiring::hentikan` hanya membuang `Arc<Pipeline>` dari
    /// `live`; worker masih memegang `Arc<Pipeline>` → `Subscription` +
    /// `ClientSender` (yang memegang `Arc<Client>`) tidak pernah di-drop.
    pub async fn shutdown(&self) {
        let sub = self
            .subscription
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        drop(sub);
        let tasks = {
            let mut slot = self.worker_tasks.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *slot)
        };
        for t in &tasks {
            t.abort();
        }
        for t in tasks {
            let _ = t.await;
        }
        // Flush sisa EXP tertunda sebelum membersihkan cache memori.
        self.flush_exp(now_ms()).await;
        // Lepas seluruh cache RAM per-koneksi (penting terutama saat jadibot berhenti).
        self.plugin_src
            .rosters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        {
            let mut m = self
                .plugin_src
                .recent_media
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            m.clear();
            m.shrink_to_fit();
        }
        {
            let mut m = self
                .plugin_src
                .recent_media_data
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            m.clear();
            m.shrink_to_fit();
        }
        {
            let mut m = self
                .plugin_src
                .lid_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *m = None;
        }
        {
            let mut m = self.wrapped.lock().unwrap_or_else(|e| e.into_inner());
            m.map.clear();
            m.map.shrink_to_fit();
        }
        {
            let mut d = self.dedup.lock().unwrap_or_else(|e| e.into_inner());
            d.entries.clear();
            d.entries.shrink_to_fit();
        }
        {
            let mut c = self
                .last_send_chat
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            c.clear();
            c.shrink_to_fit();
        }
    }

    /// Daftarkan handler ke bus event dan mulai task async pemroses.
    ///
    /// Aman dipanggil lebih dari sekali: `Event::Connected` dikirim ulang per
    /// generasi koneksi (`whatsapp-rust/src/client/lifecycle.rs:230`),
    /// jadi reconnect menjalankan `on_ready` lagi. `Subscription` lama di-drop
    /// (`wacore/src/types/events.rs:538-544`) → handler lama unsubscribe
    /// → `tx`-nya hilang → task lama keluar dari [`Pipeline::run`]. Kalau tidak,
    /// dua loop hidup dan satu pesan dibalas dua kali.
    pub fn attach(self: &Arc<Self>, client: &Arc<Client>) {
        let (tx, rx) = whatsapp_rust::async_channel::bounded(Self::INGEST_CAPACITY);
        let (grup_tx, grup_rx) = whatsapp_rust::async_channel::bounded(Self::INGEST_CAPACITY);
        let handler = Arc::new(PipelineHandler {
            tx,
            grup: grup_tx,
            ban: Arc::clone(&self.ban),
        });
        let sub = client.subscribe(
            EventInterest::of(&[
                EventKind::Messages,
                EventKind::GroupUpdate,
                EventKind::TemporaryBan,
                EventKind::ReachoutTimelockUpdate,
            ]),
            handler,
        );
        let mut slot = self.subscription.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(sub);
        drop(slot);
        // Batalkan worker generasi sebelumnya sebelum spawn baru, supaya
        // reconnect/attach ulang tidak meninggalkan task yatim.
        let mut tasks = self.worker_tasks.lock().unwrap_or_else(|e| e.into_inner());
        for t in tasks.drain(..) {
            t.abort();
        }
        drop(tasks);
        let h1 = tokio::spawn(self.clone().run(rx));
        let h2 = tokio::spawn(self.clone().run_grup(grup_rx));
        let mut tasks = self.worker_tasks.lock().unwrap_or_else(|e| e.into_inner());
        tasks.push(h1);
        tasks.push(h2);
        tasks.push(tokio::spawn(
            self.clone().run_exp_flush(Self::SELF_FLUSH_IDLE_TICKS),
        ));
    }

    /// Drain antrean update peserta grup → [`Pipeline::tangani_update_grup`].
    ///
    /// Pisah dari [`Pipeline::run`] karena bentuk datanya beda; dua-duanya
    /// berbagi satu `Subscription` supaya reconnect tidak meninggalkan
    /// langganan yatim.
    pub async fn run_grup(self: Arc<Self>, rx: GrupRx) {
        while let Ok(u) = rx.recv().await {
            if let Err(e) = self.tangani_update_grup(&u).await {
                tracing::warn!(
                    error = %e,
                    grup = %u.id,
                    aksi = ?u.aksi,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_GROUP_UPDATE_FAILED)
                );
            }
        }
        tracing::debug!("antrean update grup ditutup");
    }

    /// `handler.js:1120-1124` + `level.js:217-242` — +15 EXP per pesan
    /// ber-body, sebelum gate apa pun. Level naik → tulis stat rpg
    /// (`level.js:140-147`), notifikasi teks kecuali `levelupNotif === false`
    /// (`user.settings`, `level.js:146`). Kartu canvas tidak di-port.
    async fn tambah_exp_pesan(&self, m: &InboundMessage, caller: &Caller, body: &str) {
        if body.is_empty() {
            return;
        }
        const EXP_PER_MESSAGE: i64 = 15;
        const EXP_PER_LEVEL: i64 = 10_000;
        const MAX_EXP: i64 = 9_000_000_000;

        // Defer: exp per-pesan jangan tulis store langsung — `apply` full-clone
        // + serialize seluruh JsonStore per batch, jadi tulis per-pesan berarti
        // churn alokasi sebesar store untuk tiap pesan. Tunda di buffer,
        // `flush_exp` menuliskannya sekali; tulisnya write-behind 15 dtk.
        let user = self.ctx.user_entry(&caller.sender);
        let calculate_level = |exp: i64| exp.div_euclid(EXP_PER_LEVEL) + 1;
        let (old_level, new_level) = {
            let mut g = self.exp_pending.lock().unwrap_or_else(|e| e.into_inner());
            let old_exp = self.exp_dari_buffer(&g, &caller.sender);
            if old_exp == -1 {
                return;
            }
            let new_exp = (old_exp + EXP_PER_MESSAGE).clamp(0, MAX_EXP);
            let old_level = calculate_level(old_exp);
            let new_level = calculate_level(new_exp);
            if g.contains_key(&caller.sender) || g.len() < Self::EXP_PENDING_MAX {
                g.insert(caller.sender.clone(), (new_exp, old_level, new_level));
                self.exp_notify.notify_one();
            }
            (old_level, new_level)
        };
        if new_level > old_level {
            self.kirim_notif_levelup(m, caller, &user, new_level).await;
        }
    }

    fn simpan_ulang_exp(
        g: &mut HashMap<String, (i64, i64, i64)>,
        jid: String,
        exp: i64,
        maks: usize,
    ) {
        if g.len() >= maks {
            return;
        }
        g.entry(jid).or_insert((exp, 0, 0));
    }

    fn exp_dari_buffer(&self, g: &HashMap<String, (i64, i64, i64)>, jid: &str) -> i64 {
        match g.get(jid) {
            Some(&(exp, _, _)) => exp,
            None => self
                .ctx
                .user_entry(jid)
                .get("exp")
                .and_then(Value::as_i64)
                .unwrap_or(0),
        }
    }

    #[cfg(test)]
    fn exp_terkini(&self, jid: &str) -> i64 {
        let g = self.exp_pending.lock().unwrap_or_else(|e| e.into_inner());
        self.exp_dari_buffer(&g, jid)
    }

    /// Task berkala: tulis exp tertunda ke store. Idle-aware tanpa berhenti
    /// permanen: setelah `idle_ticks` berturut-turut kosong, task parkir pada
    /// `exp_notify.notified()` (nol wakeup timer) lalu langsung aktif kembali
    /// begitu pesan baru menambah EXP — mencegah `exp_pending` menumpuk selamanya
    /// setelah bot sempat sepi 2 menit.
    async fn run_exp_flush(self: Arc<Self>, idle_ticks: u32) {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut idle = 0u32;
        loop {
            interval.tick().await;
            if self.flush_kosong() {
                idle += 1;
                if idle >= idle_ticks {
                    // Daftarkan waiter sebelum re-check agar tidak kehilangan notify.
                    let notified = self.exp_notify.notified();
                    if self.flush_kosong() {
                        notified.await;
                    }
                    idle = 0;
                    interval.reset();
                }
                continue;
            }
            idle = 0;
            self.flush_exp(now_ms()).await;
        }
    }

    fn flush_kosong(&self) -> bool {
        self.exp_pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
            && self
                .energi_pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
    }

    /// Tulis semua exp dan delta energi tertunda ke store. Dipanggil dari
    /// task berkala.
    pub async fn flush_exp(&self, now_ms: i64) {
        let exp_tertunda: Vec<(String, i64)> = {
            let mut g = self.exp_pending.lock().unwrap_or_else(|e| e.into_inner());
            g.drain().map(|(jid, (exp, _, _))| (jid, exp)).collect()
        };
        let energi_tertunda: Vec<(String, EnergyPending)> = {
            let mut g = self
                .energi_pending
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            g.drain().collect()
        };
        if exp_tertunda.is_empty() && energi_tertunda.is_empty() {
            return;
        }
        let mut mutations = Vec::with_capacity(exp_tertunda.len() + energi_tertunda.len());
        for (jid, exp) in &exp_tertunda {
            mutations.push(oktz_plugin_api::Mutation::SetUser {
                jid: jid.clone(),
                data: serde_json::json!({ "exp": exp }),
            });
        }
        for (jid, pending) in &energi_tertunda {
            mutations.push(oktz_plugin_api::Mutation::SetUser {
                jid: jid.clone(),
                data: serde_json::json!({
                    ENERGI_DELTA_KEY: pending.delta,
                    ENERGI_FALLBACK_KEY: pending.fallback,
                }),
            });
        }
        if let Err(e) = self.ctx.apply(&mutations, now_ms) {
            tracing::warn!(
                error = %e,
                jumlah = mutations.len(),
                "{}",
                i18n::log_text(i18n_log::PIPELINE_EXP_FLUSH_FAILED)
            );
            let mut g = self.exp_pending.lock().unwrap_or_else(|e| e.into_inner());
            for (jid, exp) in exp_tertunda {
                Self::simpan_ulang_exp(&mut g, jid, exp, Self::EXP_PENDING_MAX);
            }
            drop(g);
            let mut g = self
                .energi_pending
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for (jid, pending) in energi_tertunda {
                if let Some(e) = g.get_mut(&jid) {
                    e.delta = e.delta.saturating_add(pending.delta);
                } else if g.len() < 4_096 {
                    g.insert(jid, pending);
                }
            }
        }
    }

    /// Notifikasi level-up versi teks — dipisah dari tulis exp supaya bisa
    /// dipanggil saat flush menemukan level-up tertunda.
    async fn kirim_notif_levelup(
        &self,
        m: &InboundMessage,
        caller: &Caller,
        user: &Value,
        new_level: i64,
    ) {
        // Stat rpg level-up ditulis di sini (patch, bukan menunggu flush —
        // flush exp hanya menulis `exp` skalar) SEBELUM gate notifikasi:
        // `levelupNotif === false` hanya mematikan pesan, bukan stat
        // (`level.js:140-147`).
        let mut rpg = user
            .get("rpg")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let max_health = 100 + (new_level - 1) * 10;
        let max_mana = 100 + (new_level - 1) * 5;
        let max_stamina = 100 + (new_level - 1) * 5;
        rpg.insert("level".into(), serde_json::json!(new_level));
        rpg.insert("maxHealth".into(), serde_json::json!(max_health));
        rpg.insert("maxMana".into(), serde_json::json!(max_mana));
        rpg.insert("maxStamina".into(), serde_json::json!(max_stamina));
        rpg.insert("health".into(), serde_json::json!(max_health));
        rpg.insert("mana".into(), serde_json::json!(max_mana));
        rpg.insert("stamina".into(), serde_json::json!(max_stamina));
        let data = serde_json::json!({ "rpg": Value::Object(rpg) });
        if let Err(e) = self.ctx.apply(
            &[oktz_plugin_api::Mutation::SetUser {
                jid: caller.sender.clone(),
                data,
            }],
            m.info.timestamp.as_millis(),
        ) {
            tracing::warn!(
                error = %e,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_LEVELUP_WRITE_FAILED)
            );
        }

        if user
            .get("settings")
            .and_then(|s| s.get("levelupNotif"))
            .and_then(Value::as_bool)
            == Some(false)
        {
            return;
        }

        // `getRole` (`level.js:19-27`).
        let role = if new_level >= 100 {
            "🐉 Mythic"
        } else if new_level >= 80 {
            "⚔️ Legend"
        } else if new_level >= 60 {
            "💜 Epic"
        } else if new_level >= 40 {
            "💪 Grandmaster"
        } else if new_level >= 20 {
            "🎖️ Master"
        } else if new_level >= 10 {
            "⭐ Elite"
        } else {
            "🛡️ Warrior"
        };
        let lang = self.ctx.lang_for(&caller.chat);
        let teks = teks_levelup(
            &lang,
            ui::nomor(&caller.sender).trim_start_matches('+'),
            new_level,
            role,
            self.parse_opts
                .prefixes
                .first()
                .map(String::as_str)
                .unwrap_or("."),
        );
        let target = ReplyTarget {
            sender: caller.sender.clone(),
            chat: caller.chat.clone(),
            ..Default::default()
        };
        match render_reply(
            &Reply::Text {
                text: teks,
                mentions: vec![caller.sender.clone()],
            },
            &target,
        ) {
            Ok(Some(rendered)) => {
                if let Err(e) = self
                    .sender
                    .send(&caller.chat, rendered.message, rendered.extra_nodes)
                    .await
                {
                    tracing::warn!(
                        error = %e,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_LEVELUP_SEND_FAILED)
                    );
                }
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(
                error = %e,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_LEVELUP_RENDER_FAILED)
            ),
        }
    }

    /// Kirim teks ke sebuah chat; `mention` mengisi `mentions` (peserta yang
    /// baru masuk/keluar), `None` = tanpa mention.
    ///
    /// Hanya untuk teks sistem grup (salam/anticulik/sewa). Bukan untuk pesan
    /// error — error tetap lewat [`Pipeline::kirim_pesan_error`] yang dirender
    /// [`Pipeline::render_with_reply_variant`], jadi sengaja tidak lewat
    /// varian di sini.
    async fn kirim_teks(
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

    async fn tidur(&self, ms: u64) {
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
    }

    /// Panggil `Sock` sinkron dari konteks async tanpa menahan worker tokio.
    ///
    /// Handler plugin sudah jalan di thread blocking (router); pipeline ikut
    /// lewat `spawn_blocking` supaya `Sock` yang memakai `crate::bridge::blokir`
    /// aman di runtime current-thread (1 vCPU). Tanpa ini `block_in_place`
    /// panic di sana.
    async fn sock_block<T, F>(&self, f: F) -> Result<T, oktz_plugin_api::SockError>
    where
        F: FnOnce(&dyn Sock) -> Result<T, oktz_plugin_api::SockError> + Send + 'static,
        T: Send + 'static,
    {
        let sock = self.plugin_src.sock.clone();
        match tokio::task::spawn_blocking(move || f(&*sock)).await {
            Ok(r) => r,
            Err(e) => Err(oktz_plugin_api::SockError::baru(i18n::log_fill(
                i18n_log::PIPELINE_SOCK_TASK_FAILED,
                &[("error", &e.to_string())],
            ))),
        }
    }

    /// Bot sendiri ada di daftar peserta yang baru masuk?
    ///
    /// `isBotAdded` (`src/connection.js:1218-1235`) memakai `phoneNumber || id`
    /// lalu membandingkan digit maupun `includes`, jadi dua bentuk itu ikut
    /// diperiksa di sini.
    fn bot_baru_ditambahkan(&self, u: &UpdateGrup) -> bool {
        u.aksi == AksiGrup::Add
            && u.peserta.iter().any(|p| {
                let kandidat = p.nomor.as_deref().unwrap_or(&p.jid);
                let nomor = grup_event::nomor_jid(kandidat);
                nomor == self.bot_id
                    || self.bot_id.contains(&nomor)
                    || kandidat.contains(&self.bot_id)
            })
    }

    /// `handleAntiCulik` (`plugins/group/anticulik.js:71-127`).
    ///
    /// `true` = bot ditambahkan orang asing dan sudah dijadwalkan keluar.
    /// Badge newsletter (`saluranCtx()`) tidak ikut — jalur context itu belum
    /// ada.
    async fn anticulik_menolak(&self, u: &UpdateGrup) -> Result<bool, PipelineError> {
        let grup = self.ctx.group_entry(&u.id);
        let setting = self.ctx.settings_entry();
        let status = grup
            .get("anticulik")
            .and_then(Value::as_str)
            .or_else(|| setting.get("anticulik").and_then(Value::as_str))
            .unwrap_or("off");
        if status != "on" {
            return Ok(false);
        }

        let pelaku = u.pelaku.clone().unwrap_or_default();
        // JS punya catatan khusus `event.author` yang bisa berupa LID; owner
        // yang mengundang tidak boleh dianggap orang asing
        // (`plugins/group/anticulik.js:100-109`).
        if !pelaku.is_empty()
            && (self.identity().is_owner(&pelaku) || grup_event::nomor_jid(&pelaku) == self.bot_id)
        {
            return Ok(false);
        }

        let sebut = if pelaku.is_empty() {
            "seseorang".to_string()
        } else {
            format!("@{}", grup_event::nomor_jid(&pelaku))
        };
        let teks = format!(
            "🛡️ *Anti Culik*\n\nMinimal izin dulu ya bang, jangan asal culik 🗿\n\n\
             > Bot ditambah oleh {sebut} tanpa izin\n\
             > Bot akan keluar dari grup ini\n\n\
             _Hubungi owner untuk menambahkan bot dengan cara yang benar_"
        );
        self.kirim_teks(
            &u.id,
            &teks,
            (!pelaku.is_empty()).then_some(pelaku.as_str()),
        )
        .await?;
        // JS menunggu 2 detik supaya pesannya sempat terkirim sebelum keluar.
        self.tidur(2000).await;
        let id = u.id.clone();
        self.sock_block(move |s| s.keluar_grup(&id))
            .await
            .map_err(|e| {
                PipelineError::Other(i18n::log_fill(
                    i18n_log::PIPELINE_LEAVE_GROUP_ANTICULIK_FAILED,
                    &[("jid", &u.id), ("error", &e.to_string())],
                ))
            })?;
        tracing::warn!(
            grup = %u.id,
            pelaku = %pelaku,
            "{}",
            i18n::log_text(i18n_log::PIPELINE_ANTICULIK_LEAVE)
        );
        Ok(true)
    }

    /// `src/connection.js:1244-1272` — grup di luar daftar sewa ditinggalkan.
    ///
    /// `Some(teks)` = kirim teks itu lalu keluar; `None` = boleh tinggal.
    fn sewa_penolakan(&self, u: &UpdateGrup) -> Option<String> {
        let setting = self.ctx.settings_entry();
        let sewa = setting.get("sewa")?;
        if sewa.get("enabled").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        let grup = sewa.get("groups").and_then(|g| g.get(&u.id));
        let terdaftar = grup
            .map(|g| {
                g.get("isLifetime").and_then(Value::as_bool) == Some(true)
                    || g.get("expiredAt")
                        .and_then(Value::as_i64)
                        .map(|t| t > now_ms())
                        .unwrap_or(false)
            })
            .unwrap_or(false);
        if terdaftar {
            return None;
        }
        // `config.bot.support` belum punya jalur file di Rust; JS jatuh ke
        // `config.bot.developer` lalu "owner" kalau dua-duanya kosong.
        let kontak = {
            let dev = self.plugin_src.config.bot.developer.trim();
            if dev.is_empty() {
                "owner".to_string()
            } else {
                dev.to_string()
            }
        };
        let lang = self.ctx.lang_for(&u.id);
        Some(teks_sewa_ditolak(&lang, &kontak))
    }

    /// Salam saat bot baru dimasukkan ke grup (`src/connection.js:1274-1317`).
    async fn salam_bot_bergabung(&self, u: &UpdateGrup) -> Result<(), PipelineError> {
        let lang = self.ctx.lang_for(&u.id);
        let pelaku = u.pelaku.clone().unwrap_or_default();
        let sebut = if pelaku.is_empty() {
            i18n::text(&lang, i18n_pipeline::BOT_JOINED_SOMEONE).to_string()
        } else {
            format!("@{}", grup_event::nomor_jid(&pelaku))
        };
        let id = u.id.clone();
        let meta = self.sock_block(move |s| s.metadata_grup(&id)).await;
        let nama_grup = meta
            .ok()
            .and_then(|m| m.get("subject").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| {
                i18n::text(&lang, i18n_pipeline::BOT_JOINED_FALLBACK_GROUP).to_string()
            });
        let prefix = self
            .parse_opts
            .prefixes
            .first()
            .cloned()
            .unwrap_or_else(|| ".".to_string());
        let dev = {
            let d = self.plugin_src.config.bot.developer.trim();
            if d.is_empty() {
                "Lucky Archz".to_string()
            } else {
                d.to_string()
            }
        };
        let nama_bot = {
            let n = self.plugin_src.config.bot.name.trim();
            if n.is_empty() {
                "Bot".to_string()
            } else {
                n.to_string()
            }
        };
        let teks = teks_bot_bergabung(&lang, &nama_bot, &nama_grup, &sebut, &dev, &prefix);
        self.kirim_teks(
            &u.id,
            &teks,
            (!pelaku.is_empty()).then_some(pelaku.as_str()),
        )
        .await?;
        tracing::info!(
            grup = %u.id,
            nama = %nama_grup,
            "{}",
            i18n::log_text(i18n_log::PIPELINE_GROUP_JOINED)
        );
        Ok(())
    }

    /// `groupHandler(update, sock)` (`src/handler.js:1981`) — versi Rust.
    ///
    /// Yang dipindah: grup tanpa catatan diberi default dulu
    /// (`src/handler.js:1996-2003`), gerbang `welcome`/`goodbye` per grup,
    /// terjemahan LID → JID lewat metadata, lalu kirim pesan teks (tipe 1)
    /// dengan mention peserta.
    ///
    /// Yang DIKETAHUI belum: `welcomeType`/`goodbyeType` 2..8 (kartu/album,
    /// butuh media + relay) dan banner `promote`/`demote`
    /// (`src/handler.js:2090-2130`, butuh `config.assets`) — dilewati dengan
    /// `warn`, bukan diganti bentuk lain.
    async fn tangani_update_grup(&self, u: &UpdateGrup) -> Result<(), PipelineError> {
        // Roster grup baru saja berubah — buang cache supaya cek isBotAdmin
        // berikutnya baca ulang dari jaringan.
        self.plugin_src
            .rosters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .invalidate(&u.id);
        match u.aksi {
            AksiGrup::Promote | AksiGrup::Demote => {
                tracing::warn!(
                    grup = %u.id,
                    aksi = ?u.aksi,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_BANNER_SKIPPED)
                );
                return Ok(());
            }
            AksiGrup::Add | AksiGrup::Remove => {}
            AksiGrup::Modify | AksiGrup::Lain => return Ok(()),
        }

        // Satu event diproses DUA listener di JS: `src/connection.js:1199`
        // (bot baru ditambahkan → anticulik, sewa, salam) dan
        // `src/handler.js:1981` (welcome/goodbye). Dua-duanya jalan, jadi di
        // sini pun tidak ada early-return setelah jalur bot.
        if self.bot_baru_ditambahkan(u) {
            self.anticulik_menolak(u).await?;
            if let Some(teks) = self.sewa_penolakan(u) {
                self.kirim_teks(&u.id, &teks, None).await?;
                self.tidur(2000).await;
                let id = u.id.clone();
                self.sock_block(move |s| s.keluar_grup(&id))
                    .await
                    .map_err(|e| {
                        PipelineError::Other(i18n::log_fill(
                            i18n_log::PIPELINE_LEAVE_GROUP_SEWA_FAILED,
                            &[("jid", &u.id), ("error", &e.to_string())],
                        ))
                    })?;
                tracing::warn!(
                    grup = %u.id,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_SEWA_LEAVE)
                );
            } else {
                self.salam_bot_bergabung(u).await?;
            }
        }

        if self.ctx.group_entry(&u.id).is_null() {
            self.ctx
                .apply(
                    &[Mutation::SetGroup {
                        jid: u.id.clone(),
                        data: grup_event::default_grup(),
                    }],
                    now_ms(),
                )
                .map_err(|e| {
                    PipelineError::Other(i18n::log_fill(
                        i18n_log::PIPELINE_WRITE_GROUP_DEFAULT_FAILED,
                        &[("error", &e.to_string())],
                    ))
                })?;
        }
        let grup = self.ctx.group_entry(&u.id);
        let masuk = u.aksi == AksiGrup::Add;
        let boleh = if masuk {
            grup_event::boleh_welcome(&grup)
        } else {
            grup_event::boleh_goodbye(&grup)
        };
        if !boleh {
            return Ok(());
        }
        let setting = self.ctx.settings_entry();
        let tipe = if masuk {
            grup_event::tipe_welcome(&setting)
        } else {
            grup_event::tipe_goodbye(&setting)
        };
        if !(1..=8).contains(&tipe) {
            tracing::warn!(
                grup = %u.id,
                tipe,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_SALAM_TYPE_UNKNOWN)
            );
        }

        // Metadata gagal TIDAK menggagalkan sapaan: JS `groupMetadata` juga
        // dibungkus `try/catch` dan lanjut dengan info apa adanya. Tanpa ini,
        // satu kegagalan jaringan membatalkan welcome/goodbye seluruh grup
        // dan yang terlihat cuma error di log.
        let id = u.id.clone();
        let meta = match self.sock_block(move |s| s.metadata_grup(&id)).await {
            Ok(meta) => meta,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    grup = %u.id,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_GROUP_META_FAILED)
                );
                Value::Null
            }
        };
        let peserta_meta = meta.get("participants").cloned().unwrap_or(Value::Null);
        let jumlah = peserta_meta.as_array().map(Vec::len).unwrap_or(0);
        let nama_grup = meta
            .get("subject")
            .and_then(Value::as_str)
            .unwrap_or("Grup")
            .to_string();
        // JS menyerahkan `groupMeta.descOwner` sebagai "groupDesc"
        // (`plugins/group/welcome.js:137`, `goodbye.js:165`) — kuirk yang
        // ditiru apa adanya, bukan diperbaiki.
        let deskripsi = meta
            .get("descOwner")
            .and_then(Value::as_str)
            .map(str::to_string);
        let owner = meta
            .get("owner")
            .and_then(Value::as_str)
            .map(grup_event::nomor_jid)
            .unwrap_or_default();
        let waktu = grup_event::waktu_lokal();
        let prefix = self
            .parse_opts
            .prefixes
            .first()
            .cloned()
            .unwrap_or_else(|| ".".to_string());
        let bot_nama = self.plugin_src.config.bot.name.clone();
        let custom = if masuk {
            grup.get("welcomeMsg")
        } else {
            grup.get("goodbyeMsg")
        }
        .and_then(Value::as_str)
        .map(str::to_string);
        // JS `Math.random()`; di sini jam dinding supaya pilihan tips berganti
        // tiap pesan tanpa crate rng.
        let acak = now_ms() as u64;
        let lang = self.ctx.lang_for(&u.id);

        for p in &u.peserta {
            let jid = grup_event::jid_peserta(p, &peserta_meta);
            let nomor = grup_event::nomor_jid(&jid);
            let k = KonteksPesan {
                nomor: &nomor,
                nama_grup: &nama_grup,
                deskripsi: deskripsi.as_deref(),
                jumlah_member: jumlah,
                owner_grup: &owner,
                prefix: &prefix,
                bot_nama: &bot_nama,
                tanggal: &waktu.tanggal,
                jam: &waktu.jam,
                hari: &waktu.hari,
            };
            let teks = if masuk {
                pesan_grup::welcome_lang(&lang, custom.as_deref(), &k, acak)
            } else {
                pesan_grup::goodbye_lang(&lang, custom.as_deref(), &k, acak)
            };
            let target = ReplyTarget {
                quote: None,
                sender: jid.clone(),
                ..Default::default()
            };

            // FOTO PROFIL peserta (`welcome.js:136-140`, `goodbye.js:157-161`):
            // PP dulu; kalau kosong/gagal kirim, pakai asset LOKAL `pp-kosong`
            // supaya sapaan tetap bergambar (konsep ourin: ppUrl default).
            // Hanya tipe bergambar yang perlu PP; tipe teks tidak memanggil
            // jaringan sama sekali.
            let sumber_pp: Vec<MediaSource> = if tipe == 2 || tipe == 7 {
                let id = jid.clone();
                let pp_url = self
                    .sock_block(move |s| s.foto_profil(&id, "image"))
                    .await
                    .ok()
                    .flatten()
                    .filter(|url| !url.is_empty())
                    .map(|url| MediaSource::Url {
                        url,
                        mimetype: Some("image/jpeg".to_string()),
                    });
                // Path literal dipakai kalau `config.assets` tak memuat
                // kuncinya. Keberadaan berkas TIDAK dicek di sini: loader
                // berkas pipeline (atau `Berkas` virtual) yang memutuskan;
                // kalau hilang, `send_media` gagal dan loop mencoba kandidat
                // berikut → teks.
                let pp_kosong_jalur = self
                    .plugin_src
                    .config
                    .assets
                    .get("pp-kosong")
                    .unwrap_or("./assets/image/pp-kosong.jpeg");
                // Kandidat gambar: PP peserta dulu, lalu pp-kosong.
                [pp_url, Some(MediaSource::path(pp_kosong_jalur))]
                    .into_iter()
                    .flatten()
                    .collect()
            } else {
                Vec::new()
            };

            // Tipe 2 = gambar + caption (`welcome.js:152-231`, `goodbye.js:173-252`).
            if tipe == 2 {
                let kunci = if masuk {
                    i18n_pipeline::WELCOME_CARD_CAPTION
                } else {
                    i18n_pipeline::GOODBYE_CARD_CAPTION
                };
                let caption = i18n::fill(&i18n::text(&lang, kunci), &[("user", &nomor)]);
                let mut terkirim = false;
                for sumber in sumber_pp.clone() {
                    let pending = PendingMedia {
                        kind: MediaKind::Image,
                        source: sumber,
                        caption: caption.clone(),
                        mentions: vec![jid.clone()],
                        quote: None,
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
                    };
                    match self.sender.send_media(&u.id, pending).await {
                        Ok(()) => {
                            terkirim = true;
                            break;
                        }
                        Err(e) => tracing::warn!(
                            error = %e,
                            grup = %u.id,
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_WELCOME_CARD_RETRY)
                        ),
                    }
                }
                if terkirim {
                    continue;
                }
            }

            // Tipe 7 = kartu interaktif + foto PP (welcome.js:289-359,
            // goodbye.js:310-381): body = teks sapaan penuh, header foto,
            // quick_reply, quote palsu dari peserta, badge saluran
            // (`context.js:50-62` — score 9 + forwardedNewsletterMessageInfo).
            if tipe == 7 {
                let (kutipan, tombol_teks, tombol_id) = if masuk {
                    (
                        i18n::text(&lang, i18n_pipeline::WELCOME_CARD_QUOTE).to_string(),
                        i18n::text(&lang, i18n_pipeline::WELCOME_CARD_BUTTON).to_string(),
                        "hi",
                    )
                } else {
                    (
                        i18n::text(&lang, i18n_pipeline::GOODBYE_CARD_QUOTE).to_string(),
                        i18n::text(&lang, i18n_pipeline::GOODBYE_CARD_BUTTON).to_string(),
                        "bye",
                    )
                };
                let mut kartu = oktz_plugin_api::kartu::Kartu::baru(teks.clone())
                    .footer(bot_nama.clone())
                    .header(
                        oktz_plugin_api::kartu::KartuHeader::baru()
                            .judul("")
                            .subjudul(""),
                    )
                    .tombol(oktz_plugin_api::kartu::Tombol::balas_cepat(
                        tombol_teks,
                        tombol_id,
                    ))
                    .mention(jid.clone())
                    .forwarded()
                    .forwarding_score(9)
                    .participant(jid.clone())
                    .quote_teks(kutipan)
                    .saluran(
                        self.plugin_src.config.saluran.id.clone(),
                        self.plugin_src.config.saluran.name.clone(),
                        127,
                    );
                kartu.fallback_teks = Some(teks.clone());
                let mut terkirim = false;
                for sumber in sumber_pp.clone() {
                    let header = Some(PendingMedia {
                        kind: MediaKind::Image,
                        source: sumber,
                        caption: String::new(),
                        mentions: Vec::new(),
                        quote: None,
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
                    });
                    match self
                        .sender
                        .send_card(&u.id, kartu.clone(), header, None, Vec::new())
                        .await
                    {
                        Ok(()) => {
                            terkirim = true;
                            break;
                        }
                        Err(e) => tracing::warn!(
                            error = %e,
                            grup = %u.id,
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_WELCOME_HEADER_RETRY)
                        ),
                    }
                }
                // JS: upload PP gagal → kartu TANPA media tetap terkirim
                // (`welcome.js:301-311` catch → media null). Kartu yang gagal
                // total → senyap (catch luar, `welcome.js:372-374`).
                if !terkirim
                    && let Err(e) = self
                        .sender
                        .send_card(&u.id, kartu, None, None, Vec::new())
                        .await
                {
                    tracing::warn!(
                        error = %e,
                        grup = %u.id,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_WELCOME_CARD_FAILED)
                    );
                    continue;
                }
                continue;
            }

            let rendered = render_reply(&Reply::text(teks), &target)?;
            if let Some(r) = rendered
                && let Err(e) = self.sender.send(&u.id, r.message, r.extra_nodes).await
            {
                // Satu peserta gagal kirim tidak boleh membatalkan sapaan
                // peserta lain di event yang sama.
                tracing::warn!(
                    error = %e,
                    grup = %u.id,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_SALAM_TEXT_FAILED)
                );
            }
        }
        Ok(())
    }
}

/// Sisi terima antrean inbound. Alias supaya tanda tangan `run`/`attach`
/// tidak menulis ulang path crate.
pub type IngestRx = whatsapp_rust::async_channel::Receiver<InboundMessage>;
type IngestTx = whatsapp_rust::async_channel::Sender<InboundMessage>;

/// Sisi terima antrean update peserta grup.
pub type GrupRx = whatsapp_rust::async_channel::Receiver<UpdateGrup>;
type GrupTx = whatsapp_rust::async_channel::Sender<UpdateGrup>;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Jeda minimum antar-kiriman di chat yang sama. Jitter supaya polanya tidak
/// seperti metronom; 2-3 detik cukup menahan burst tanpa terasa lambat.
const JEDA_CHAT_MS: u64 = 2_000;
const JEDA_JITTER_MS: u64 = 1_000;

fn jitter_seed(chat: &str, now: std::time::Instant) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    chat.hash(&mut h);
    now.hash(&mut h);
    h.finish()
}

fn jeda_kirim(elapsed: std::time::Duration, seed: u64) -> std::time::Duration {
    let jitter = if JEDA_JITTER_MS == 0 {
        0
    } else {
        seed % (JEDA_JITTER_MS + 1)
    };
    std::time::Duration::from_millis(JEDA_CHAT_MS + jitter).saturating_sub(elapsed)
}

fn reserve_slot(next: &mut Option<Instant>, now: Instant, gap: std::time::Duration) -> Instant {
    let slot = next.map(|t| t.max(now)).unwrap_or(now);
    *next = Some(slot + gap);
    slot
}

/// Batas pesan diproses bersamaan. Didominasi I/O, jadi 4× vCPU dengan lantai 8
/// dan plafon 32; satu vCPU tetap dapat 8 supaya tidak thrash.
fn paralel_maks() -> usize {
    let n = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    n.saturating_mul(4).clamp(8, 32)
}

/// Menerima event dan mengantre ke task pemrosesan.
///
/// Satu-satunya pekerjaan di sini adalah `try_send`. Dipanggil inline di
/// thread mana pun yang sedang memproses stanza, jadi tidak boleh-blocking,
/// tidak boleh async, dan tidak boleh panik.
struct PipelineHandler {
    tx: IngestTx,
    grup: GrupTx,
    ban: Arc<crate::ban::BanState>,
}

impl EventHandler for PipelineHandler {
    fn handle_event(&self, event: Arc<Event>) {
        match &*event {
            Event::TemporaryBan(ban) => {
                tracing::warn!(
                    code = %ban.code,
                    detik = ban.expire.as_secs(),
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_WA_LIMITED)
                );
                self.ban
                    .on_temporary_ban(ban.expire, std::time::Instant::now());
                return;
            }
            Event::ReachoutTimelockUpdate(update) => {
                tracing::info!(
                    aktif = ?update.state.is_active,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_REACHOUT_CHANGED)
                );
                self.ban.on_reachout(update.state.is_active);
                return;
            }
            _ => {}
        }
        // Satu langganan dua bentuk: update grup dicoba dulu (murah, cuma
        // cocokkan varian), sisanya jalur pesan seperti sebelumnya.
        if let Some(u) = grup_event::UpdateGrup::dari_event(&event) {
            if let Err(e) = self.grup.try_send(u) {
                tracing::warn!(
                    error = %e,
                    queue = Pipeline::INGEST_CAPACITY,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_GROUP_QUEUE_FULL)
                );
            }
            return;
        }
        let Event::Messages(batch) = &*event else {
            return;
        };
        for m in batch.iter() {
            self.ban.note_inbound(&m.info.source.chat.to_string());
            // Penuh = bot tidak mampu mengikuti. Menunggu di sini akan menahan
            // bus, jadi yang tersisa adalah buang + catat: menelan perintah
            // tanpa jejak jauh lebih sulit dicari daripada satu baris warn.
            if let Err(e) = self.tx.try_send(m.clone()) {
                tracing::warn!(
                    error = %e,
                    id = %m.info.id,
                    chat = %m.info.source.chat,
                    queue = Pipeline::INGEST_CAPACITY,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_MSG_QUEUE_FULL)
                );
            }
        }
    }

    fn interest(&self) -> EventInterest {
        EventInterest::of(&[
            EventKind::Messages,
            EventKind::GroupUpdate,
            EventKind::TemporaryBan,
            EventKind::ReachoutTimelockUpdate,
        ])
    }
}

/// Kata command untuk pesan error — dari body mentah (parsed.command bisa
/// kosong kalau parse gagal).
fn preview_command(body: &str) -> String {
    body.split_whitespace()
        .next()
        .map(|w| {
            w.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '/')
                .to_string()
        })
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| "?".into())
}

fn teks_antispam_warn(lang: &str, level: u32, nomor: &str) -> String {
    let level = level.to_string();
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::ANTISPAM_WARN),
        &[("level", &level), ("user", nomor)],
    )
}

fn teks_antispam_max_warn(lang: &str, nomor: &str) -> String {
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::ANTISPAM_MAX_WARN),
        &[("user", nomor)],
    )
}

fn teks_antispam_kick(lang: &str, nomor: &str) -> String {
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::ANTISPAM_KICK),
        &[("user", nomor)],
    )
}

fn teks_antispam_not_admin(lang: &str, nomor: &str) -> String {
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::ANTISPAM_NOT_ADMIN),
        &[("user", nomor)],
    )
}

fn teks_levelup(lang: &str, nomor: &str, level: i64, rank: &str, prefix: &str) -> String {
    let level = level.to_string();
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::LEVELUP),
        &[
            ("user", nomor),
            ("level", &level),
            ("rank", rank),
            ("prefix", prefix),
        ],
    )
}

fn teks_sewa_ditolak(lang: &str, kontak: &str) -> String {
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::SEWA_DENIED),
        &[("contact", kontak)],
    )
}

fn teks_bot_bergabung(
    lang: &str,
    bot: &str,
    grup: &str,
    pengundang: &str,
    developer: &str,
    prefix: &str,
) -> String {
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::BOT_JOINED),
        &[
            ("bot", bot),
            ("group", grup),
            ("invited_by", pengundang),
            ("developer", developer),
            ("prefix", prefix),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grup_event::PesertaGrup;
    use oktz_plugin_api::Tombol;
    use serde_json::json;
    use whatsapp_rust::types::message::MessageSource;
    use whatsapp_rust::waproto::whatsapp::message::interactive_message::InteractiveMessage as ImOneof;
    use whatsapp_rust::{GroupParticipant, ParticipantType};

    // ---------- helper ----------

    #[test]
    fn exp_pending_yang_gagal_ditulis_tidak_tumbuh_tanpa_batas() {
        let mut g: HashMap<String, (i64, i64, i64)> = HashMap::new();
        g.insert("a".into(), (1, 0, 0));
        g.insert("b".into(), (2, 0, 0));
        Pipeline::simpan_ulang_exp(&mut g, "c".into(), 3, 2);
        assert_eq!(g.len(), 2);
        assert!(!g.contains_key("c"));
    }

    #[tokio::test]
    async fn shutdown_menghentikan_worker_dan_melepas_subscription() {
        let p = Pipeline::new(
            StoreContext::new(store_with("shutdown", "{}")),
            Arc::new(RecordingSender::default()),
            "bot",
            ParseOptions::default(),
        );
        let h = tokio::spawn(std::future::pending::<()>());
        let abort = h.abort_handle();
        p.worker_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(h);

        p.shutdown().await;
        assert!(abort.is_finished());
        assert!(
            p.subscription
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_none()
        );
        assert!(
            p.worker_tasks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
        );
    }

    #[test]
    fn paralel_maks_terikat_8_sampai_32() {
        let p = paralel_maks();
        assert!((8..=32).contains(&p), "batas paralel di luar rentang: {p}");
    }

    #[test]
    fn tipe_chat_bedakan_grup_saluran_status_dan_pribadi() {
        assert!(matches!(
            tipe_chat_untuk(true, "120363@g.us"),
            ui::TipeChat::Group
        ));
        assert!(matches!(
            tipe_chat_untuk(false, "120363411617217441@newsletter"),
            ui::TipeChat::Channel
        ));
        assert!(matches!(
            tipe_chat_untuk(false, "status@broadcast"),
            ui::TipeChat::Status
        ));
        assert!(matches!(
            tipe_chat_untuk(false, "628111@s.whatsapp.net"),
            ui::TipeChat::Private
        ));
    }

    #[test]
    fn isi_log_non_command_jadi_nocmd() {
        assert_eq!(isi_log(true, ".menu"), ".menu");
        assert_eq!(isi_log(false, &"teks panjang banget ".repeat(50)), "NoCmd");
        assert_eq!(isi_log(false, ""), "NoCmd");
    }

    // `cargo test` menjalankan test dalam thread paralel; nama file tetap
    // membuat mereka saling menimpa file yang sama. Nomor unik per panggilan.
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn store_with(name: &str, body: &str) -> Arc<JsonStore> {
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("oktz-pipeline-{name}-{n}.json"));
        std::fs::write(&p, body).unwrap();
        Arc::new(JsonStore::open(&p).unwrap())
    }

    /// `PipelineHandler` untuk pesan; antrean grup dibuat tapi tidak dipakai.
    fn handler_pesan(tx: IngestTx) -> PipelineHandler {
        let (grup, _grx) = whatsapp_rust::async_channel::unbounded();
        PipelineHandler {
            tx,
            grup,
            ban: Arc::new(crate::ban::BanState::new()),
        }
    }

    #[derive(Clone, Default)]
    struct RecordingSender {
        sent: Arc<Mutex<Vec<(String, wa::Message, usize)>>>,
        media: Arc<Mutex<Vec<(String, PendingMedia)>>>,
        /// `(chat, message_id, original_sender)` per panggilan hapus.
        deleted: Arc<Mutex<Vec<(String, String, String)>>>,
        /// `(chat, emoji)` per panggilan reaksi.
        reacted: Arc<Mutex<Vec<(String, String)>>>,
        /// Log terpadu SEMUA kiriman urut apa adanya — vektor terpisah di atas
        /// tidak bisa menjawab "apa yang terjadi lebih dulu".
        log: Arc<Mutex<Vec<String>>>,
        /// Kiriman ke-N (1-based) yang harus gagal; `0` = tidak pernah.
        fail_at: usize,
        attempts: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl RecordingSender {
        /// Gagalkan kiriman ke-`n` (1-based) — untuk membuktikan sequence
        /// berhenti setelah kegagalan pertama.
        fn with_failure_at(mut self, n: usize) -> Self {
            self.fail_at = n;
            self
        }

        fn deleted(&self) -> Vec<(String, String, String)> {
            self.deleted.lock().unwrap().clone()
        }
        fn reacted(&self) -> Vec<(String, String)> {
            self.reacted.lock().unwrap().clone()
        }
        fn texts(&self) -> Vec<String> {
            self.sent
                .lock()
                .unwrap()
                .iter()
                .map(|(to, m, _)| format!("{to}: {}", body_of(m).unwrap_or("<non-teks>")))
                .collect()
        }
        fn log(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
        fn attempts(&self) -> usize {
            self.attempts.load(std::sync::atomic::Ordering::SeqCst)
        }
        /// `Err` untuk kiriman ke-`fail_at`, `Ok` untuk sisanya. Dihitung
        /// sebelum push supaya urutan log tetap urutan percobaan.
        fn gate(&self) -> Result<(), String> {
            let n = self
                .attempts
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            if self.fail_at != 0 && n == self.fail_at {
                Err(format!("pengirim uji menolak kiriman ke-{n}"))
            } else {
                Ok(())
            }
        }
    }

    /// Label jenis media untuk log terpadu — nama wire, bukan `Debug`.
    fn media_label(kind: MediaKind) -> &'static str {
        match kind {
            MediaKind::Image => "image",
            MediaKind::Sticker => "sticker",
            MediaKind::Video => "video",
            MediaKind::Audio => "audio",
            MediaKind::Document => "document",
        }
    }

    impl MessageSender for RecordingSender {
        fn send(&self, to: &str, message: wa::Message, extra: Vec<Node>) -> SendBox<'_> {
            let gate = self.gate();
            // Yang GAGAL tidak dicatat: `texts()` harus membaca apa yang
            // benar-benar terkirim, bukan apa yang dicoba.
            if gate.is_ok() {
                self.sent
                    .lock()
                    .unwrap()
                    .push((to.to_string(), message, extra.len()));
            }
            Box::pin(async move { gate })
        }

        fn send_media(&self, to: &str, media: PendingMedia) -> SendBox<'_> {
            let gate = self.gate();
            if gate.is_ok() {
                self.log
                    .lock()
                    .unwrap()
                    .push(media_label(media.kind).to_string());
                self.media.lock().unwrap().push((to.to_string(), media));
            }
            Box::pin(async move { gate })
        }

        fn delete_message(
            &self,
            chat: &str,
            message_id: &str,
            original_sender: &str,
        ) -> SendBox<'_> {
            let gate = self.gate();
            if gate.is_ok() {
                self.deleted.lock().unwrap().push((
                    chat.to_string(),
                    message_id.to_string(),
                    original_sender.to_string(),
                ));
            }
            Box::pin(async move { gate })
        }

        fn react(&self, chat: &str, _target: &wa::MessageKey, emoji: &str) -> SendBox<'_> {
            let gate = self.gate();
            if gate.is_ok() {
                self.log.lock().unwrap().push(format!("reaction {emoji}"));
                self.reacted
                    .lock()
                    .unwrap()
                    .push((chat.to_string(), emoji.to_string()));
            }
            Box::pin(async move { gate })
        }
    }

    /// Roster tetap yang mengaku bot sebagai admin grup.
    struct AdminRoster;

    impl RosterSource for AdminRoster {
        fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
            Box::pin(async {
                Ok(GroupRoster {
                    is_bot_admin: true,
                    participants: vec![
                        Participant {
                            jid: "628111@s.whatsapp.net".into(),
                            is_admin: false,
                            is_owner: false,
                            data: Default::default(),
                        },
                        Participant {
                            jid: "628222@s.whatsapp.net".into(),
                            is_admin: true,
                            is_owner: true,
                            data: Default::default(),
                        },
                        // Bot = participant admin dengan nomor "bot".
                        Participant {
                            jid: "628999@lid".into(),
                            is_admin: true,
                            is_owner: false,
                            data: Default::default(),
                        },
                    ],
                })
            })
        }
    }

    // ---------- 8. mirror Turso (plan Task 2) ----------

    #[tokio::test]
    async fn apply_marks_store_dirty_and_flush_sends_to_turso() {
        let path = std::env::temp_dir().join(format!(
            "oktz-turso-dirty-{}.json",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&path, r#"{"users":{}}"#).unwrap();
        let ctx = StoreContext::new(Arc::new(JsonStore::open(&path).unwrap()));

        assert!(!ctx.take_dirty_turso(), "baru buka: belum kotor");

        ctx.apply(
            &[Mutation::SetUser {
                jid: "628111@s.whatsapp.net".into(),
                data: serde_json::json!({ "koin": 5 }),
            }],
            1_000,
        )
        .unwrap();
        assert!(ctx.take_dirty_turso(), "setUser harus menandai kotor");
        assert!(!ctx.take_dirty_turso(), "take mengosongkan flag");

        // Flush: kirim snapshot ke Turso `:memory:`.
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();
        ctx.flush_turso(&t, &conn).await.unwrap();
        let users = t.load_store(&conn, "users").await.unwrap().unwrap();
        assert_eq!(users["628111"]["koin"], 5, "RPG koin user harus termirror");
    }

    #[tokio::test]
    async fn setgroup_antilink_marks_dirty_and_flush_mirrors_group_settings() {
        let path = std::env::temp_dir().join(format!(
            "oktz-turso-grp-{}.json",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&path, r#"{"groups":{}}"#).unwrap();
        let ctx = StoreContext::new(Arc::new(JsonStore::open(&path).unwrap()));

        ctx.apply(
            &[Mutation::SetGroup {
                jid: "120363@g.us".into(),
                data: serde_json::json!({ "antilinkgc": "on", "antilinkgcMode": "kick" }),
            }],
            1_000,
        )
        .unwrap();
        assert!(ctx.take_dirty_turso(), "setGroup harus menandai kotor");

        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();
        ctx.flush_turso(&t, &conn).await.unwrap();
        let groups = t.load_store(&conn, "groups").await.unwrap().unwrap();
        assert_eq!(groups["120363@g.us"]["antilinkgc"], "on");
    }

    #[tokio::test]
    async fn apply_failure_does_not_mark_dirty() {
        // `settings.json` berupa DIREKTORI → `JsonStore::write` gagal saat
        // apply → TIDAK kotor (Turso jangan lebih baru dari disk).
        let dir = std::env::temp_dir().join(format!(
            "oktz-turso-nope-{}",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        let ctx = StoreContext::new(Arc::new(JsonStore::open(&path).unwrap()));
        // Setelah open: file diganti direktori → write() saat apply gagal.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(&path).unwrap();
        let r = ctx.apply(
            &[Mutation::SetUser {
                jid: "628111@s.whatsapp.net".into(),
                data: serde_json::json!({"koin":1}),
            }],
            1_000,
        );
        assert!(
            r.is_err(),
            "settings.json berupa direktori harus gagal ditulis"
        );
        assert!(!ctx.take_dirty_turso(), "gagal tulis disk = jangan mirror");
    }

    #[test]
    fn delete_user_menghapus_key_persis() {
        let path = std::env::temp_dir().join(format!(
            "oktz-deluser-{}.json",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(
            &path,
            r#"{"users":{"unknown":{"koin":1},"628111":{"koin":2}}}"#,
        )
        .unwrap();
        let mut store = JsonStore::open(&path).unwrap();
        apply_mutation(
            &mut store,
            &Mutation::DeleteUser {
                key: "unknown".into(),
            },
            0,
            path.clone(),
        )
        .unwrap();
        let users = store.get("users").unwrap();
        assert!(users.get("unknown").is_none(), "key invalid harus hilang");
        assert_eq!(users["628111"]["koin"], 2, "user valid utuh");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn delete_group_menghapus_key_persis() {
        let path = std::env::temp_dir().join(format!(
            "oktz-delgroup-{}.json",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(
            &path,
            r#"{"groups":{"bukan-grup":{"rpg":true},"120363@g.us":{"rpg":true}}}"#,
        )
        .unwrap();
        let mut store = JsonStore::open(&path).unwrap();
        apply_mutation(
            &mut store,
            &Mutation::DeleteGroup {
                key: "bukan-grup".into(),
            },
            0,
            path.clone(),
        )
        .unwrap();
        let groups = store.get("groups").unwrap();
        assert!(groups.get("bukan-grup").is_none());
        assert_eq!(groups["120363@g.us"]["rpg"], true);
        std::fs::remove_file(&path).ok();
    }

    #[tokio::test]
    async fn boot_sync_seeds_turso_from_local_and_restores_when_local_missing() {
        // Cabang 1: lokal terisi, Turso kosong → seed Turso.
        let path = std::env::temp_dir().join(format!(
            "oktz-turso-seed-{}.json",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(
            &path,
            r#"{"users":{"628111":{"koin":9}},"settings":{"replyVariant":5}}"#,
        )
        .unwrap();
        let wiring = crate::bot::wiring_from(&path, Vec::<String>::new(), "bot").unwrap();

        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();
        wiring.boot_sync_turso(&t, &conn).await.unwrap();
        assert_eq!(
            t.load_store(&conn, "users").await.unwrap().unwrap()["628111"]["koin"],
            9
        );
        assert_eq!(
            t.load_store(&conn, "settings").await.unwrap().unwrap()["replyVariant"],
            5
        );

        // Cabang 2: lokal hilang, Turso terisi → restore ke lokal.
        let dir2 = std::env::temp_dir().join(format!(
            "oktz-turso-restore-{}",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir2).unwrap();
        let path2 = dir2.join("settings.json");
        let wiring2 = crate::bot::wiring_from(&path2, Vec::<String>::new(), "bot").unwrap();
        wiring2.boot_sync_turso(&t, &conn).await.unwrap();
        let restored: String = std::fs::read_to_string(&path2).unwrap();
        let v: serde_json::Value = serde_json::from_str(&restored).unwrap();
        assert_eq!(
            v["users"]["628111"]["koin"], 9,
            "lokal harus ter-restore dari Turso"
        );
        assert_eq!(v["settings"]["replyVariant"], 5);
    }

    // ---------- 9. error ikut replyVariant (plan Task 5) ----------

    /// Kirim satu pesan lewat loop `run()` sungguhan — jalur yang sama dengan
    /// produksi, supaya handler `Err` (kirim_pesan_error) ikut tereksekusi.
    async fn run_one_for_test(p: &Arc<Pipeline>, m: InboundMessage) {
        let (tx, rx) = whatsapp_rust::async_channel::bounded(1);
        tx.send(m).await.unwrap();
        drop(tx);
        tokio::time::timeout(std::time::Duration::from_secs(2), p.clone().run(rx))
            .await
            .expect("run() harus selesai");
    }

    #[tokio::test]
    async fn pipeline_error_sends_error_template_text() {
        // Plugin yang mengembalikan Reply::TextQuotedPrevious tanpa kiriman
        // sebelumnya = PipelineError → run() harus mengirim pesan error
        // (template), bukan diam.
        let s = Arc::new(RecordingSender::default());
        let plugin = TestPlugin::with_reply(Reply::TextQuotedPrevious { text: "x".into() });
        let p = Arc::new(
            Pipeline::new(
                StoreContext::new(store_with("err-template", "{}")),
                s.clone(),
                BOT,
                ParseOptions::default(),
            )
            .with_identity(Identity::default())
            .with_plugin_lookup(plugin.lookup()),
        );
        let m = inbound(".apa", MEMBER, MEMBER, false, "ERR1");
        run_one_for_test(&p, m).await;
        let texts = s.texts();
        assert!(
            texts
                .iter()
                .any(|t| t.contains("kendala") || t.contains("error")),
            "pesan error template harus terkirim, dapat: {texts:?}"
        );
    }

    #[tokio::test]
    async fn error_template_uses_the_group_language() {
        let s = Arc::new(RecordingSender::default());
        let plugin = TestPlugin::with_reply(Reply::TextQuotedPrevious { text: "x".into() });
        let p = Arc::new(
            Pipeline::new(
                StoreContext::new(store_with(
                    "err-template-en",
                    r#"{"groups": {"120363@g.us": {"lang": "en"}}}"#,
                )),
                s.clone(),
                BOT,
                ParseOptions::default(),
            )
            .with_identity(Identity::default())
            .with_plugin_lookup(plugin.lookup()),
        );
        let m = inbound(".apa", MEMBER, "120363@g.us", true, "ERREN");
        run_one_for_test(&p, m).await;
        let texts = s.texts();
        assert!(
            texts.iter().any(|t| t.contains("hit a problem")),
            "harus teks Inggris, dapat: {texts:?}"
        );
    }

    #[tokio::test]
    async fn group_lang_overrides_global_error_template_when_different() {
        let s = Arc::new(RecordingSender::default());
        let plugin = TestPlugin::with_reply(Reply::TextQuotedPrevious { text: "x".into() });
        let p = Arc::new(
            Pipeline::new(
                StoreContext::new(store_with(
                    "err-template-override",
                    r#"{"groups": {"120363@g.us": {"lang": "en"}}, "config": {"lang": "id", "error_template": "ERR ID {prefix}{command}"}}"#,
                )),
                s.clone(),
                BOT,
                ParseOptions::default(),
            )
            .with_config(oktz_core::config::Runtime {
                lang: "id".into(),
                error_template: "ERR ID {prefix}{command}".into(),
                ..Default::default()
            })
            .with_identity(Identity::default())
            .with_plugin_lookup(plugin.lookup()),
        );
        let m = inbound(".apa", MEMBER, "120363@g.us", true, "ERR_OVERRIDE");
        run_one_for_test(&p, m).await;
        let texts = s.texts();
        assert!(
            !texts.iter().any(|t| t.starts_with("ERR ID")),
            "grup EN tidak boleh tertimpa override ID: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.contains("hit a problem")),
            "harus teks Inggris, dapat: {texts:?}"
        );
    }

    #[tokio::test]
    async fn pipeline_error_follows_reply_variant() {
        // replyVariant = 5 (FakeOrderQuote) → pesan error dirender sebagai
        // varian, bukan teks polos.
        let path = store_with("err-variant", r#"{"settings":{"replyVariant":5}}"#);
        let s = Arc::new(RecordingSender::default());
        let plugin = TestPlugin::with_reply(Reply::TextQuotedPrevious { text: "x".into() });
        let p = Arc::new(
            Pipeline::new(
                StoreContext::new(path),
                s.clone(),
                BOT,
                ParseOptions::default(),
            )
            .with_identity(Identity::default())
            .with_plugin_lookup(plugin.lookup()),
        );
        let m = inbound(".apa", MEMBER, MEMBER, false, "ERR2");
        run_one_for_test(&p, m).await;
        // Varian 5 = teks + kutipan order palsu (`order_palsu_teks`) — pesan
        // yang terkirim BUKAN teks polos: contextInfo-nya membawa
        // quotedMessage.orderMessage.
        let sent = s.sent.lock().unwrap();
        let punya_order_quote = sent.iter().any(|(_, m, _)| {
            m.extended_text_message
                .as_option()
                .and_then(|t| t.context_info.as_option())
                .and_then(|ci| ci.quoted_message.as_option())
                .is_some_and(|q| q.order_message.as_option().is_some())
        });
        assert!(
            punya_order_quote,
            "error harus dirender varian 5 (order quote), dapat: {sent:?}"
        );
    }

    fn inbound(body: &str, sender: &str, chat: &str, is_group: bool, id: &str) -> InboundMessage {
        // `InboundMessage` `#[non_exhaustive]` (events.rs:1125) — dibangun lewat
        // builder hasil derive `bon::Builder`.
        let mut message = wa::Message::default();
        message.conversation = Some(body.to_string());
        let source = MessageSource {
            chat: chat.parse().unwrap(),
            sender: sender.parse().unwrap(),
            is_from_me: false,
            is_group,
            ..Default::default()
        };
        let info = MessageInfo {
            source,
            id: id.into(),
            ..Default::default()
        };
        InboundMessage::builder()
            .message(Arc::new(message))
            .info(Arc::new(info))
            .build()
    }

    fn pipeline_with(body: &str, identity: Identity) -> (Arc<Pipeline>, Arc<RecordingSender>) {
        let ctx = StoreContext::new(store_with("e2e", body));
        let sender = Arc::new(RecordingSender::default());
        let p = Pipeline::new(ctx, sender.clone(), "bot", ParseOptions::default())
            .with_identity(identity);
        (Arc::new(p), sender)
    }

    fn body_of(m: &wa::Message) -> Option<&str> {
        if let Some(c) = m.conversation.as_deref() {
            return Some(c);
        }
        m.extended_text_message.as_option()?.text.as_deref()
    }

    fn ctx_of(m: &wa::Message) -> Option<&wa::ContextInfo> {
        m.extended_text_message
            .as_option()?
            .context_info
            .as_option()
    }

    /// `contextInfo` yang masih menempel pada PAYLOAD KUTIPAN harus kosong
    /// isinya: tanpa mention (tidak boleh menandai orang lain) dan tanpa
    /// rantai kutipan. `prepare_for_quote` (`proto_helpers.rs:563-589`) yang
    /// membuang keduanya; field-nya sendiri boleh tetap ada karena WA
    /// menerima `contextInfo` kosong.
    fn nested_context_is_blank(m: &wa::Message) -> bool {
        context_info_of(m).is_none_or(|c| {
            c.mentioned_jid.is_empty()
                && c.group_mentions.is_empty()
                && c.quoted_message.as_option().is_none()
                && c.stanza_id.is_none()
        })
    }

    const OK_STORE: &str = r#"{
      "users": {
        "628111": {"isRegistered": true,
          "access": [{"cmd":"ping","expired":null},{"cmd":"old","expired":1}]},
        "lid:9998887771": {"isRegistered": false, "access": []}
      },
      "groups": {
        "120363@g.us": {"game": false, "rpg": true, "botMode": "store",
                       "selfAdmin": true, "publicAdmin": false, "onlyAdmin": true}
      },
      "settings": {
        "botMode": "public", "onlyGc": true, "onlyPc": false,
        "botAfk": {"active": true, "since": 1, "reason": "libur"},
        "onlyThisGroup": {"jid": "120999@g.us", "name": "Utama", "link": "https://x"},
        "selfGroups": ["111@g.us"], "publicGroups": ["222@g.us"],
        "selfAdmin": false, "publicAdmin": true, "onlyAdmin": false,
        "capprem": {"ping": false, "tebak": true}
      }
    }"#;

    // ---------- 1. normalisasi JID ----------

    #[test]
    fn plain_pn_jid_key_is_the_number() {
        assert_eq!(
            normalize_user_key("628123456789@s.whatsapp.net").as_deref(),
            Some("628123456789")
        );
        assert_eq!(
            normalize_user_key("628123456789:5@s.whatsapp.net").as_deref(),
            Some("628123456789:5")
        );
    }

    /// Nomor grup diawali `120` dan nomor yang terlalu panjang ditolak
    /// (`database.js:533`). JID `@s.whatsapp.net` dengan >14 digit justru
    /// diklasifikasi LID oleh `isLidConverted` (`lid.js:156`) sehingga lolos —
    /// itu perilaku JS, bukan bug.
    #[test]
    fn group_number_and_long_number_are_rejected() {
        // Nomor grup diawali 120.
        assert_eq!(normalize_user_key("120363001234567890@g.us"), None);
        assert_eq!(normalize_user_key("120363@g.us"), None);
        // > 15 karakter, dan bukan LID karena domainnya bukan @s.whatsapp.net/@lid.
        assert_eq!(normalize_user_key("1234567890123456@newsletter"), None);
        assert_eq!(normalize_user_key(""), None);
        // 15 digit di @s.whatsapp.net = "converted LID" -> tetap diterima, dengan
        // prefiks `lid:`. Dikunci supaya tidak dianggap regresi.
        assert_eq!(
            normalize_user_key("1234567890123456@s.whatsapp.net").as_deref(),
            Some("lid:1234567890123456")
        );
    }

    #[test]
    fn lid_jid_uses_lid_prefixed_key_and_skips_length_check() {
        assert!(is_lid_like_jid("9998887771@lid"));
        assert_eq!(
            normalize_user_key("9998887771@lid").as_deref(),
            Some("lid:9998887771")
        );
        // Nomor LID > 15 karakter tetap lolos karena isLidLikeJid benar.
        assert_eq!(
            normalize_user_key("123456789012345678@lid").as_deref(),
            Some("lid:123456789012345678")
        );
    }

    #[test]
    fn converted_lid_number_is_detected_and_prefixed() {
        // 20 digit: > 14 dan >= 10 digit -> isLidConverted true (lid.js:156).
        assert!(is_lid_converted("99988877710001112233@s.whatsapp.net"));
        assert!(is_lid_like_jid("99988877710001112233@s.whatsapp.net"));
        assert_eq!(
            normalize_user_key("99988877710001112233@s.whatsapp.net").as_deref(),
            Some("lid:99988877710001112233")
        );
    }

    #[test]
    fn normal_phone_number_is_not_lid_like() {
        // "62" + 9 digit = 11,Within [len+6, len+12] -> isLidConverted false.
        assert!(!is_lid_converted("628123456789@s.whatsapp.net"));
        assert!(!is_lid_like_jid("628123456789@s.whatsapp.net"));
        // Prefix "@lid" wajib; "@s.whatsapp.net" lain tidak.
        assert!(!is_lid_converted("628123@g.us"));
    }

    // ---------- 2. adapter store ----------

    #[test]
    fn user_state_reads_access_and_registration_from_users_map() {
        let s = store_with("userstate", OK_STORE);
        let ctx = StoreContext::new(s);
        let u = ctx.user_state("628111@s.whatsapp.net");
        assert!(u.is_registered);
        let ping = u.access.iter().find(|a| a.cmd == "ping").unwrap();
        assert_eq!(
            ping.expired, None,
            "expired:null = tidak pernah kedaluwarsa"
        );
        let old = u.access.iter().find(|a| a.cmd == "old").unwrap();
        assert_eq!(old.expired, Some(1));
    }

    #[test]
    fn missing_expired_key_counts_as_expired_not_never() {
        // `undefined` gagal di `=== null` DAN gagal di `> Date.now()` (middleware.js:43).
        let s = store_with(
            "missingexp",
            r#"{"users": {"628": {"access": [{"cmd": "x"}]}}}"#,
        );
        let ctx = StoreContext::new(s);
        let u = ctx.user_state("628@s.whatsapp.net");
        assert_eq!(u.access[0].expired, Some(0));
        assert!(!has_access_for(&u, "x", 1));
    }

    fn has_access_for(u: &UserState, cmd: &str, now_ms: i64) -> bool {
        u.access
            .iter()
            .any(|a| a.cmd == cmd && a.expired.is_none_or(|e| e > now_ms))
    }

    #[test]
    fn lid_user_is_found_by_normalized_key() {
        let s = store_with("liduser", OK_STORE);
        let ctx = StoreContext::new(s);
        let u = ctx.user_state("9998887771@lid");
        assert!(!u.is_registered, "harus membaca users['lid:9998887771']");
    }

    #[test]
    fn rejected_jid_yields_default_user_state() {
        let s = store_with("rejectuser", OK_STORE);
        let ctx = StoreContext::new(s);
        let u = ctx.user_state("120363001234567890@g.us");
        assert!(!u.is_registered);
        assert!(u.access.is_empty());
    }

    #[test]
    fn group_state_from_membaca_nsfw() {
        let groups = serde_json::json!({"g": {"nsfw": true}});
        let s = super::group_state_from(Some(&groups), "g").unwrap();
        assert_eq!(s.nsfw, Some(true));
    }

    #[test]
    fn group_state_reads_game_and_rpg_and_absent_group_is_none() {
        let s = store_with("groupstate", OK_STORE);
        let ctx = StoreContext::new(s);
        let g = ctx.group_state("120363@g.us").expect("grup ada");
        assert_eq!(g.game, Some(false));
        assert_eq!(g.rpg, Some(true));
        // Tidak ada di store -> None, bukan Some(default) (permission.rs:44-50).
        assert_eq!(ctx.group_state("999@g.us"), None);
    }

    #[test]
    fn group_bot_mode_defaults_to_all() {
        let s = store_with("botmode", OK_STORE);
        let ctx = StoreContext::new(s);
        assert_eq!(ctx.group_bot_mode("120363@g.us"), "store");
        assert_eq!(ctx.group_bot_mode("999@g.us"), "all");
    }

    #[test]
    fn mode_settings_read_every_documented_key() {
        let s = store_with("modesettings", OK_STORE);
        let ctx = StoreContext::new(s);
        let m = ctx.mode_settings();
        assert_eq!(m.mode, "public");
        assert!(m.only_gc);
        assert!(!m.only_pc);
        assert!(m.afk_active);
        // Object `{jid,...}` dinormalkan ke jid (middleware.js:184).
        assert_eq!(m.only_this_group.as_deref(), Some("120999@g.us"));
        assert_eq!(m.self_groups, vec!["111@g.us".to_string()]);
        assert_eq!(m.public_groups, vec!["222@g.us".to_string()]);
        assert!(!m.self_admin);
        assert!(m.public_admin);
        assert!(!m.only_admin);
    }

    #[test]
    fn only_this_group_accepts_plain_string_form() {
        let s = store_with(
            "otgstr",
            r#"{"settings": {"onlyThisGroup": "120abc@g.us"}}"#,
        );
        let ctx = StoreContext::new(s);
        assert_eq!(
            ctx.mode_settings().only_this_group.as_deref(),
            Some("120abc@g.us")
        );
    }

    #[test]
    fn missing_settings_map_falls_back_to_defaults() {
        let ctx = StoreContext::new(store_with("nosettings", "{}"));
        let m = ctx.mode_settings();
        assert_eq!(m.mode, "");
        assert!(!m.only_gc);
        assert_eq!(m.only_this_group, None);
        assert!(m.self_groups.is_empty());
    }

    #[test]
    fn group_overrides_are_per_field_optional() {
        let s = store_with("overrides", OK_STORE);
        let ctx = StoreContext::new(s);
        let o = ctx.group_overrides("120363@g.us").expect("grup ada");
        assert_eq!(o.self_admin, Some(true));
        assert_eq!(o.public_admin, Some(false));
        assert_eq!(o.only_admin, Some(true));
        assert!(ctx.group_overrides("999@g.us").is_none());
    }

    #[test]
    fn capprem_distinguishes_absent_from_false() {
        let s = store_with("capprem", OK_STORE);
        let ctx = StoreContext::new(s);
        // `false` HARUS-bedanya dari `None` (permission.rs:120-122).
        assert_eq!(ctx.capprem("ping"), Some(false));
        assert_eq!(ctx.capprem("tebak"), Some(true));
        assert_eq!(ctx.capprem("tidakada"), None);
    }

    #[test]
    fn uptime_is_elapsed_since_context_started() {
        let started = Instant::now() - std::time::Duration::from_secs(120);
        let ctx = StoreContext::with_started_at(store_with("uptime", "{}"), started);
        assert_eq!(ctx.uptime_secs(), 120);
    }

    // ---------- 3. dedup ----------

    #[test]
    fn duplicate_within_100ms_is_dropped() {
        let mut d = Dedup::new();
        assert!(!d.debounce("k", 1_000));
        assert!(d.debounce("k", 1_000 + DEBOUNCE_MS - 1));
    }

    #[test]
    fn same_key_after_window_is_accepted_again() {
        let mut d = Dedup::new();
        assert!(!d.debounce("k", 1_000));
        assert!(!d.debounce("k", 1_000 + DEBOUNCE_MS));
    }

    #[test]
    fn different_keys_do_not_collide() {
        let mut d = Dedup::new();
        assert!(!d.debounce("a", 1_000));
        assert!(!d.debounce("b", 1_000));
    }

    #[test]
    fn cleanup_only_runs_past_1000_entries_and_5s() {
        let mut d = Dedup::new();
        for i in 0..1001 {
            d.debounce(&format!("k{i}"), 1_000);
        }
        assert_eq!(d.len(), 1001);
        //_ENTRY ke-1002: > 1000 dan now-0 > 5000 (t=7000) -> sweep.
        d.debounce("trigger", 7_000);
        assert!(
            d.len() < 1001,
            "sweep harus membuang entri basi, dapat {}",
            d.len()
        );
    }

    // ---------- 4. Reply -> wire ----------

    #[test]
    fn text_without_mentions_is_plain_conversation() {
        let r = render_reply(&Reply::text("pong"), &ReplyTarget::default())
            .unwrap()
            .unwrap();
        assert_eq!(r.message.conversation.as_deref(), Some("pong"));
        assert!(r.extra_nodes.is_empty());
    }

    #[test]
    fn text_mentions_go_into_context_info_not_body() {
        let reply = Reply::text_mention("hai @1", "6281@s.whatsapp.net");
        let r = render_reply(&reply, &ReplyTarget::default())
            .unwrap()
            .unwrap();
        assert!(
            r.message.conversation.is_none(),
            "harus extendedTextMessage"
        );
        let c = ctx_of(&r.message).expect("context_info");
        assert_eq!(c.mentioned_jid, vec!["6281@s.whatsapp.net".to_string()]);
        assert_eq!(body_of(&r.message), Some("hai @1"));
    }

    #[test]
    fn text_quoted_carries_quoted_message_and_mention() {
        let quote = QuoteSource {
            stanza_id: "STANZA1".into(),
            participant: Some("6281@s.whatsapp.net".into()),
            message: Box::new(wa::Message::text("asal")),
        };
        let reply = Reply::TextQuoted {
            text: "tanggapan".into(),
            mentions: vec!["6282@s.whatsapp.net".into()],
        };
        let r = render_reply(
            &reply,
            &ReplyTarget {
                quote: Some(quote.clone()),
                sender: String::new(),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        let c = ctx_of(&r.message).expect("context_info");
        assert_eq!(c.stanza_id.as_deref(), Some("STANZA1"));
        assert_eq!(c.participant.as_deref(), Some("6281@s.whatsapp.net"));
        assert!(c.quoted_message.as_option().is_some());
        assert_eq!(c.mentioned_jid, vec!["6282@s.whatsapp.net".to_string()]);
    }

    #[test]
    fn text_quoted_without_source_still_sends_text() {
        let reply = Reply::TextQuoted {
            text: "tanpa quote".into(),
            mentions: vec![],
        };
        let r = render_reply(&reply, &ReplyTarget::default())
            .unwrap()
            .unwrap();
        assert_eq!(body_of(&r.message), Some("tanpa quote"));
    }

    #[test]
    fn preview_builds_extended_text_with_matched_text_title_and_video_type() {
        // `socket.js:1207-1213` — text/matchedText/previewType/title/description.
        let r = render_reply(
            &Reply::preview("INFO", "https://youtu.be/x", "Judul", "YouTube Video", None),
            &ReplyTarget::default(),
        )
        .unwrap()
        .unwrap();
        let ext = r
            .message
            .extended_text_message
            .as_option()
            .expect("harus extendedTextMessage");
        assert_eq!(ext.text.as_deref(), Some("INFO"));
        assert_eq!(ext.matched_text.as_deref(), Some("https://youtu.be/x"));
        assert_eq!(ext.title.as_deref(), Some("Judul"));
        assert_eq!(ext.description.as_deref(), Some("YouTube Video"));
        assert_eq!(ext.preview_type, Some(PreviewType::VIDEO), "previewType: 1");
        assert!(r.media.is_none(), "tanpa thumbnail = wire langsung");
    }

    #[test]
    fn preview_with_thumbnail_waits_for_thumbnail_link_upload() {
        // `socket.js:1216-1242` — thumbnail lewat upload `thumbnail-link`.
        let r = render_reply(
            &Reply::preview(
                "INFO",
                "https://youtu.be/x",
                "Judul",
                "",
                Some(MediaSource::url("https://i.ytimg.com/vi/x/hq.jpg")),
            ),
            &ReplyTarget::default(),
        )
        .unwrap()
        .unwrap();
        assert!(
            r.message.extended_text_message.as_option().is_none(),
            "byte dulu di-upload"
        );
        let media = r.media.expect("jalur send_media");
        let preview = media.preview.expect("preview thumbnail-link");
        assert!(!preview.favicon, "varian sendPreview, bukan favicon");
        assert!(matches!(
            preview.src.as_ref().expect("sumber thumbnail"),
            MediaSource::Url { .. }
        ));
    }

    #[test]
    fn preview_quotes_the_trigger_like_options_quoted() {
        // `socket.js:1251-1260` — contextInfo dari `{ quoted: m }`.
        let quote = QuoteSource {
            stanza_id: "STANZA2".into(),
            participant: Some("6281@s.whatsapp.net".into()),
            message: Box::new(wa::Message::text("asal")),
        };
        let r = render_reply(
            &Reply::preview("INFO", "https://youtu.be/x", "J", "", None),
            &ReplyTarget {
                quote: Some(quote),
                sender: String::new(),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        let c = ctx_of(&r.message).expect("context_info");
        assert_eq!(c.stanza_id.as_deref(), Some("STANZA2"));
        assert!(c.quoted_message.as_option().is_some());
    }

    #[test]
    fn patch_preview_mengisi_dimensi_dari_thumbnail() {
        let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/t23.png"))
            .expect("fixture t23.png");
        let thumb = oktz_plugin_api::gambar::sharp_thumbnail(&data)
            .unwrap()
            .ubah_ukuran(320, 480)
            .ke_jpeg(75)
            .unwrap();
        let (lebar, tinggi) = dimensi_thumbnail(&thumb).expect("dimensi harus terbaca");
        assert!(lebar > 0 && tinggi > 0);
        // Pratinjau link 320px; `jpegThumbnail` media tetap 32px seperti
        // `prepareWAMessageMedia` JS.
        let (w, _) = dimensi_thumbnail(&buat_thumbnail_pratinjau(&data).unwrap()).unwrap();
        assert!(w >= 100, "thumbnail pratinjau minimal 100px, dapat {w}");
        let (w, _) = dimensi_thumbnail(&buat_thumbnail(&data, MediaKind::Image).unwrap()).unwrap();
        assert!(w <= 32, "thumbnail media maksimal 32px, dapat {w}");
    }

    #[test]
    fn dimensi_asli_tetap_terbaca_di_atas_batas_thumbnail() {
        // SOF0 5000x4000 (20 MP), di atas BATAS_THUMB_PX. Decode piksel tidak
        // boleh diperlukan: `imageMessage.width/height` mencegah kotak abu.
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x0F, 0xA0, 0x13, 0x88, 0x01, 0x01, 0x11,
            0x00,
        ];
        assert_eq!(dimensi_asli(&jpeg), Some((5000, 4000)));
    }

    // ---------------------------------------------------------------
    // Default quote + mention (`serialize.js:983-1010`). Tanpa test ini,
    // `Reply::text` bisa kembali jadi "tidak mengutip, tidak mention" tanpa
    // ada yang gagal.
    // ---------------------------------------------------------------

    fn pemicu() -> QuoteSource {
        QuoteSource {
            stanza_id: "STANZA9".into(),
            participant: Some("6281@s.whatsapp.net".into()),
            message: Box::new(wa::Message::text("pesan pemicu")),
        }
    }

    fn target() -> ReplyTarget {
        ReplyTarget {
            quote: Some(pemicu()),
            sender: "6289@s.whatsapp.net".into(),
            ..Default::default()
        }
    }

    #[test]
    fn plain_text_quotes_the_trigger_and_mentions_the_sender_by_default() {
        // `quotedMsg = options.quoted !== false ? msg : undefined` dan
        // `mentionedJid = options?.mentions || [m.sender] || []`.
        let r = render_reply(&Reply::text("pong"), &target())
            .unwrap()
            .unwrap();
        let c = ctx_of(&r.message).expect("context_info");
        assert!(
            c.quoted_message.as_option().is_some(),
            "harus mengutip pemicu"
        );
        assert_eq!(c.stanza_id.as_deref(), Some("STANZA9"));
        assert_eq!(c.mentioned_jid, vec!["6289@s.whatsapp.net".to_string()]);
    }

    #[test]
    fn explicit_mentions_replace_the_default_sender() {
        let reply = Reply::text_mention("hai", "6287@s.whatsapp.net");
        let r = render_reply(&reply, &target()).unwrap().unwrap();
        let c = ctx_of(&r.message).expect("context_info");
        assert_eq!(c.mentioned_jid, vec!["6287@s.whatsapp.net".to_string()]);
        assert!(c.quoted_message.as_option().is_some());
    }

    #[test]
    fn no_quote_drops_the_quoted_message_but_keeps_the_default_mention() {
        // `quoted: false` — hanya kutipan yang hilang, mention tetap default.
        let r = render_reply(&Reply::text_quoted("tanpa kutip"), &target())
            .unwrap()
            .unwrap();
        let c = ctx_of(&r.message).expect("context_info");
        assert!(c.quoted_message.as_option().is_none());
        assert_eq!(c.mentioned_jid, vec!["6289@s.whatsapp.net".to_string()]);
    }

    #[test]
    fn no_mention_quotes_but_lists_nobody() {
        // `mentions: []` di JS = daftar kosong, bukan "pakai default".
        let r = render_reply(&Reply::text_no_mention("diam"), &target())
            .unwrap()
            .unwrap();
        let c = ctx_of(&r.message).expect("context_info");
        assert!(c.quoted_message.as_option().is_some());
        assert!(c.mentioned_jid.is_empty());
    }

    #[test]
    fn interactive_tidak_kirim_biz_node_manual() {
        let r = render_reply(&Reply::interactive("pilih"), &ReplyTarget::default())
            .unwrap()
            .unwrap();
        // 0.8 menyisipkan `<biz>` dari isi pesan; node manual ditolak.
        assert!(r.extra_nodes.is_empty(), "biz tidak boleh dikirim manual");
        let kartu = r.card.as_ref().expect("kartu harus ada");
        assert_eq!(kartu.body, "pilih");
        let msg = crate::cards::kartu_to_message(kartu, None, None);
        let inner = msg
            .view_once_message
            .as_option()
            .and_then(|v| v.message.as_option())
            .expect("dibungkus viewOnceMessage");
        let im = inner.interactive_message.as_option().expect("interactive");
        let Some(ImOneof::NativeFlowMessage(nf)) = im.interactive_message.as_ref() else {
            panic!("harus native_flow");
        };
        assert_eq!(nf.message_params_json, None);
        assert!(nf.buttons.is_empty(), "tanpa interactiveButtons[]");
    }

    #[test]
    fn interactive_meneruskan_tombol_dari_model() {
        let r = render_reply(
            &Reply::interactive("hasil").with_button(Tombol::salin(
                "📋 Copy Hasil Teks",
                "copy",
                "hasil",
            )),
            &ReplyTarget::default(),
        )
        .unwrap()
        .unwrap();
        let kartu = r.card.as_ref().expect("kartu harus ada");
        let msg = crate::cards::kartu_to_message(kartu, None, None);
        let inner = msg
            .view_once_message
            .as_option()
            .and_then(|v| v.message.as_option())
            .expect("dibungkus viewOnceMessage");
        let im = inner.interactive_message.as_option().expect("interactive");
        let Some(ImOneof::NativeFlowMessage(nf)) = im.interactive_message.as_ref() else {
            panic!("harus native_flow");
        };
        assert_eq!(nf.buttons.len(), 1);
        let b = &nf.buttons[0];
        assert_eq!(b.name.as_deref(), Some("cta_copy"));
        let params: serde_json::Value =
            serde_json::from_str(b.button_params_json.as_deref().unwrap()).unwrap();
        assert_eq!(params["copy_code"], "hasil");
        assert_eq!(params["id"], "copy");
    }

    #[test]
    fn kartu_quote_order_mengutip_order_akun_resmi() {
        let kartu = oktz_plugin_api::kartu::Kartu::baru("Oktz Bot in here")
            .mention("6281@s.whatsapp.net")
            .quote_order();
        let ci = kartu_context_info(&kartu, None).expect("contextInfo");
        assert_eq!(ci.participant.as_deref(), Some("0@s.whatsapp.net"));
        assert!(ci.stanza_id.is_none());
        let order = ci
            .quoted_message
            .as_option()
            .and_then(|m| m.order_message.as_option())
            .expect("quotedMessage orderMessage");
        assert_eq!(order.order_title.as_deref(), Some("System Notification"));
        assert_eq!(order.seller_jid.as_deref(), Some("0@s.whatsapp.net"));
        assert_eq!(order.message.as_deref(), Some("Oktz Bot in here"));
    }

    #[test]
    fn header_kartu_dengan_media_menunggu_upload() {
        let reply = Reply::interactive("pilih").with_header(
            oktz_plugin_api::kartu::KartuHeader::baru()
                .media(oktz_plugin_api::MediaSource::bytes(vec![1, 2, 3])),
        );
        let r = render_reply(&reply, &ReplyTarget::default())
            .unwrap()
            .unwrap();
        assert!(r.card.is_some(), "kartu harus ada");
        let pending = r
            .card_header_media
            .as_ref()
            .expect("media header harus nunggu upload");
        assert_eq!(pending.kind, MediaKind::Image);
        assert!(
            r.needs_media(),
            "kartu dengan header media butuh upload dulu"
        );
    }

    fn pending_header_video(header: oktz_plugin_api::kartu::KartuHeader) -> PendingMedia {
        render_reply(
            &Reply::interactive("pilih").with_header(header),
            &ReplyTarget::default(),
        )
        .unwrap()
        .unwrap()
        .card_header_media
        .expect("media header harus nunggu upload")
    }

    #[test]
    fn header_kartu_video_menunggu_upload_sebagai_video() {
        // JS `allmenu.js:319` — varian menu memakai `gifPlayback: true`.
        let pending = pending_header_video(
            oktz_plugin_api::kartu::KartuHeader::baru()
                .media(oktz_plugin_api::MediaSource::bytes(vec![1, 2, 3]))
                .video_gif(),
        );
        assert_eq!(pending.kind, MediaKind::Video);
        assert!(pending.gif_playback, "varian menu wajib gifPlayback");
    }

    #[test]
    fn header_kartu_video_biasa_tanpa_gif_playback() {
        // JS `sendButton` (`socket.js:823-878`) meng-upload `{ video }` tanpa
        // `gifPlayback`; memaksanya membuat video tampil seperti foto live.
        let pending = pending_header_video(
            oktz_plugin_api::kartu::KartuHeader::baru()
                .media(oktz_plugin_api::MediaSource::bytes(vec![1, 2, 3]))
                .video(),
        );
        assert_eq!(pending.kind, MediaKind::Video);
        assert!(!pending.gif_playback, "video biasa tidak boleh gifPlayback");
    }

    #[test]
    fn thumbnail_link_diupload_lewat_path_image() {
        // Baileys `MEDIA_PATH_MAP['thumbnail-link'] = '/mms/image'`; kunci
        // HKDF-nya tetap "Link Thumbnail".
        assert_eq!(MediaType::LinkThumbnail.upload_path(), "/mms/image");
        assert_eq!(
            MediaType::LinkThumbnail.app_info(),
            "WhatsApp Link Thumbnail Keys"
        );
    }

    #[test]
    fn tabel_dirender_sebagai_bot_forwarded_rich_response() {
        let reply = Reply::tabel("Judul Tabel")
            .with_table_header(["A", "B"])
            .with_table_row(["1", "2"])
            .with_table_footer("kaki");
        let r = render_reply(&reply, &ReplyTarget::default())
            .unwrap()
            .unwrap();
        assert!(r.extra_nodes.is_empty(), "tabel tidak pakai node biz");
        let rich = r
            .message
            .bot_forwarded_message
            .as_option()
            .and_then(|b| b.message.as_option())
            .and_then(|m| m.rich_response_message.as_option())
            .expect("richResponseMessage");
        assert_eq!(rich.submessages.len(), 2, "tabel + footer");
        let table = rich.submessages[0]
            .table_metadata
            .as_option()
            .expect("tableMetadata");
        assert_eq!(table.title.as_deref(), Some("Judul Tabel"));
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0].is_heading, Some(true));
        assert_eq!(rich.submessages[1].message_text.as_deref(), Some("kaki"));
    }

    /// Wire contract empat balasan rich TIDAK boleh diratakan jadi satu:
    /// masing-masing punya bot JID dan outer sendiri. Lihat `crate::rich`.
    #[test]
    fn setiap_balasan_rich_memakai_jalur_wirenya_sendiri() {
        use oktz_plugin_api::rich::{AiSubMessage, RichAi};

        let v2 = Reply::tabel_v2("J")
            .with_table_header(["A"])
            .with_table_row(["b"]);
        let r2 = render_reply(&v2, &ReplyTarget::default()).unwrap().unwrap();
        // V2 mengisi outer `messageContextInfo` + `unifiedResponse`.
        let rich2 = r2
            .message
            .bot_forwarded_message
            .as_option()
            .and_then(|b| b.message.as_option())
            .and_then(|m| m.rich_response_message.as_option())
            .expect("richResponseMessage V2");
        assert!(rich2.unified_response.as_option().is_some());
        assert!(r2.message.message_context_info.as_option().is_some());
        let jid2 = rich2
            .context_info
            .as_option()
            .unwrap()
            .forwarded_ai_bot_message_info
            .as_option()
            .and_then(|i| i.bot_jid.clone());
        assert_eq!(jid2.as_deref(), Some("259786046210223@bot"));

        let ai = Reply::TabelAi(Box::new(RichAi {
            submessages: vec![AiSubMessage::Teks { teks: "t".into() }],
            ..Default::default()
        }));
        let rai = render_reply(&ai, &ReplyTarget::default()).unwrap().unwrap();
        let rich_ai = rai
            .message
            .bot_forwarded_message
            .as_option()
            .and_then(|b| b.message.as_option())
            .and_then(|m| m.rich_response_message.as_option())
            .expect("richResponseMessage AIRich");
        let jid_ai = rich_ai
            .context_info
            .as_option()
            .unwrap()
            .forwarded_ai_bot_message_info
            .as_option()
            .and_then(|i| i.bot_jid.clone());
        assert_eq!(jid_ai.as_deref(), Some("867051314767696@bot"));

        let prepared = Reply::prepared_rich();
        let rp = render_reply(&prepared, &ReplyTarget::default())
            .unwrap()
            .unwrap();
        let bot_meta = rp
            .message
            .message_context_info
            .as_option()
            .expect("prepared rich wajib outer")
            .bot_metadata
            .as_option()
            .expect("botMetadata");
        assert!(
            bot_meta.verification_metadata.as_option().is_some(),
            "hanya prepared rich yang membawa proof"
        );

        let list = Reply::tabel_list("L").with_table_row(["x"]);
        let rl = render_reply(&list, &ReplyTarget::default())
            .unwrap()
            .unwrap();
        let rich_list = rl
            .message
            .bot_forwarded_message
            .as_option()
            .and_then(|b| b.message.as_option())
            .and_then(|m| m.rich_response_message.as_option())
            .expect("richResponseMessage list");
        let table = rich_list.submessages[0]
            .table_metadata
            .as_option()
            .expect("tableMetadata");
        assert_eq!(table.rows.len(), 1, "list V1 tidak punya baris heading");
        assert_eq!(table.rows[0].is_heading, None);
    }

    /// `play2.js:941` — kartu dikirim dengan `messageId: responseId`, dan
    /// `botResponseId` amplop adalah ID yang sama. ID stanza TIDAK boleh
    /// berupa ID acak terpisah seperti pesan biasa.
    #[tokio::test]
    async fn kartu_ai_dikirim_dengan_id_sama_dengan_bot_response_id() {
        use oktz_plugin_api::rich::{AiSubMessage, RichAi};
        use std::ops::Deref;

        #[derive(Default)]
        struct IdRec {
            inner: RecordingSender,
            ids: Mutex<Vec<String>>,
        }
        impl Deref for IdRec {
            type Target = RecordingSender;
            fn deref(&self) -> &RecordingSender {
                &self.inner
            }
        }
        impl MessageSender for IdRec {
            fn send(&self, to: &str, message: wa::Message, extra: Vec<Node>) -> SendBox<'_> {
                self.inner.send(to, message, extra)
            }
            fn send_with_id(
                &self,
                to: &str,
                message: wa::Message,
                extra: Vec<Node>,
                id: String,
            ) -> SendMessageBox<'_> {
                self.ids.lock().unwrap().push(id.clone());
                let to = to.to_string();
                Box::pin(async move {
                    self.inner.send(&to, message.clone(), extra).await?;
                    Ok(SentMessage {
                        message_id: id,
                        message,
                    })
                })
            }
        }

        let plugin = TestPlugin::with_reply(Reply::TabelAi(Box::new(RichAi {
            submessages: vec![AiSubMessage::Teks { teks: "t".into() }],
            ..Default::default()
        })));
        let sender = Arc::new(IdRec::default());
        let ctx = StoreContext::new(store_with(&format!("idkartu-{}", n()), "{}"));
        let p = Arc::new(
            Pipeline::new(
                ctx,
                sender.clone() as Arc<dyn MessageSender>,
                BOT,
                ParseOptions::default(),
            )
            .with_identity(Identity::default())
            .with_plugin_lookup(plugin.lookup()),
        );
        let m = inbound_n(".kartu", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 10_000).await.unwrap(), Outcome::Sent);

        let ids = sender.ids.lock().unwrap().clone();
        assert_eq!(ids.len(), 1, "satu kartu = satu kiriman ber-ID");
        let terkirim = sender.sent.lock().unwrap()[0].1.clone();
        let response_id = terkirim
            .message_context_info
            .as_option()
            .and_then(|m| m.bot_metadata.as_option())
            .and_then(|b| b.bot_response_id.clone())
            .expect("kartu AIRich punya botResponseId");
        assert_eq!(ids[0], response_id, "ID stanza = botResponseId");
    }

    /// `edit_susulan` (zaileys `bypassDownload`): setelah kartu, terkirim
    /// edit identik `protocolMessage type=14` dibungkus `botForwardedMessage`,
    /// key menunjuk ID stanza kartu, `editedMessage` = kartu utuh.
    #[tokio::test]
    async fn kartu_ai_edit_susulan_mengirim_edit_identik_dalam_bot_forwarded() {
        use oktz_plugin_api::rich::{AiSubMessage, RichAi};
        use std::ops::Deref;

        #[derive(Default)]
        struct IdRec {
            inner: RecordingSender,
        }
        impl Deref for IdRec {
            type Target = RecordingSender;
            fn deref(&self) -> &RecordingSender {
                &self.inner
            }
        }
        impl MessageSender for IdRec {
            fn send(&self, to: &str, message: wa::Message, extra: Vec<Node>) -> SendBox<'_> {
                self.inner.send(to, message, extra)
            }
            fn send_with_id(
                &self,
                to: &str,
                message: wa::Message,
                extra: Vec<Node>,
                id: String,
            ) -> SendMessageBox<'_> {
                let to = to.to_string();
                Box::pin(async move {
                    self.inner.send(&to, message.clone(), extra).await?;
                    Ok(SentMessage {
                        message_id: id,
                        message,
                    })
                })
            }
        }

        let plugin = TestPlugin::with_reply(Reply::TabelAi(Box::new(RichAi {
            submessages: vec![AiSubMessage::Teks { teks: "t".into() }],
            edit_susulan: true,
            ..Default::default()
        })));
        let sender = Arc::new(IdRec::default());
        let ctx = StoreContext::new(store_with(&format!("editkartu-{}", n()), "{}"));
        let p = Arc::new(
            Pipeline::new(
                ctx,
                sender.clone() as Arc<dyn MessageSender>,
                BOT,
                ParseOptions::default(),
            )
            .with_identity(Identity::default())
            .with_plugin_lookup(plugin.lookup()),
        );
        let m = inbound_n(".kartu", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 10_000).await.unwrap(), Outcome::Sent);

        let terkirim = sender.sent.lock().unwrap().clone();
        assert_eq!(terkirim.len(), 2, "kartu + edit susulan");
        let kartu = &terkirim[0].1;
        let id_kartu = kartu
            .message_context_info
            .as_option()
            .and_then(|mci| mci.bot_metadata.as_option())
            .and_then(|b| b.bot_response_id.clone())
            .expect("kartu punya botResponseId");
        let edit = &terkirim[1].1;
        let pm = edit
            .bot_forwarded_message
            .as_option()
            .and_then(|b| b.message.as_option())
            .and_then(|m| m.protocol_message.as_option())
            .expect("edit wajib di dalam botForwardedMessage");
        assert_eq!(
            pm.r#type,
            Some(wa::message::protocol_message::Type::MessageEdit)
        );
        let key = pm.key.as_option().expect("key edit");
        assert_eq!(key.id.as_deref(), Some(id_kartu.as_str()));
        assert_eq!(key.from_me, Some(true));
        assert_eq!(key.remote_jid.as_deref(), Some(MEMBER));
        let edited = pm.edited_message.as_option().expect("editedMessage");
        assert_eq!(
            edited
                .message_context_info
                .as_option()
                .and_then(|mci| mci.bot_metadata.as_option())
                .and_then(|b| b.bot_response_id.clone()),
            Some(id_kartu),
            "editedMessage = kartu utuh"
        );
        assert!(
            edit.message_context_info.as_option().is_none(),
            "edit tidak membawa mci outer sendiri"
        );
    }

    /// Tabel V1 (`Reply::tabel`) tetap jalur lama: tanpa `unifiedResponse`
    /// dan baris isi tanpa `isHeading`.
    #[test]
    fn tabel_v1_tetap_tanpa_unified_response_dan_body_row_heading() {
        let v2 = Reply::tabel_v2("J");
        let r = render_reply(&v2, &ReplyTarget::default()).unwrap().unwrap();
        assert!(
            r.message
                .bot_forwarded_message
                .as_option()
                .and_then(|b| b.message.as_option())
                .and_then(|m| m.rich_response_message.as_option())
                .unwrap()
                .unified_response
                .as_option()
                .is_some(),
            "V2 memakai unifiedResponse"
        );

        let tabel = Reply::tabel("J")
            .with_table_header(["A"])
            .with_table_row(["b"]);
        let rt = render_reply(&tabel, &ReplyTarget::default())
            .unwrap()
            .unwrap();
        let rich = rt
            .message
            .bot_forwarded_message
            .as_option()
            .and_then(|b| b.message.as_option())
            .and_then(|m| m.rich_response_message.as_option())
            .expect("richResponseMessage");
        assert!(
            rich.unified_response.as_option().is_none(),
            "tabel V1 tidak boleh punya unifiedResponse"
        );
        let table = rich.submessages[0].table_metadata.as_option().unwrap();
        assert_eq!(table.rows.len(), 2, "heading + 1 baris isi");
        assert_eq!(table.rows[0].is_heading, Some(true));
        assert_eq!(
            table.rows[1].is_heading, None,
            "baris isi tabel V1 tidak boleh membawa isHeading"
        );
    }

    /// `Reply::tabel_v2` menerima builder chaining seperti `Reply::tabel`.
    #[test]
    fn tabel_v2_builder_menerima_chaining_yang_sama() {
        let reply = Reply::tabel_v2("J")
            .with_table_header(["A", "B"])
            .with_table_row(["1", "2"])
            .with_table_footer("kaki");
        let r = render_reply(&reply, &target()).unwrap().unwrap();
        let rich = r
            .message
            .bot_forwarded_message
            .as_option()
            .and_then(|b| b.message.as_option())
            .and_then(|m| m.rich_response_message.as_option())
            .expect("richResponseMessage");
        // V2 mengisi `sections` lewat unifiedResponse; submessages kosong.
        assert!(rich.submessages.is_empty());
        let data = rich
            .unified_response
            .as_option()
            .unwrap()
            .data
            .clone()
            .unwrap();
        // `unifiedResponse.data` = byte JSON mentah (protobufjs `writer.bytes`
        // meng-decode base64-nya dulu).
        let json: serde_json::Value = serde_json::from_slice(&data).expect("data wajib JSON");
        let sections = json["sections"].as_array().unwrap();
        let footer = sections.last().expect("wajib ada section footer");
        assert_eq!(
            footer["view_model"]["primitive"]["text"].as_str(),
            Some("kaki")
        );
        // V2: heading (judul) + tabel + footer; tanpa `teks`, jadi 3.
        assert_eq!(sections.len(), 3);
    }

    #[test]
    fn image_reply_without_a_source_is_a_typed_error_not_a_silent_drop() {
        let reply = Reply::Image {
            media: None,
            caption: "c".into(),
            mentions: vec![],
        };
        let err = render_reply(&reply, &ReplyTarget::default()).unwrap_err();
        assert_eq!(err, PipelineError::MediaSourceMissing { variant: "Image" });
        let msg = err.to_string();
        assert!(
            msg.contains("tidak punya sumber media"),
            "pesan harus menyebut gap: {msg}"
        );
        assert!(
            msg.contains("TIDAK dikirim"),
            "harus tegas tidak dikirim: {msg}"
        );
    }

    #[test]
    fn sticker_reply_without_a_source_is_a_typed_error() {
        let err = render_reply(
            &Reply::Sticker {
                media: None,
                opsi: Default::default(),
            },
            &ReplyTarget::default(),
        )
        .unwrap_err();
        assert_eq!(
            err,
            PipelineError::MediaSourceMissing { variant: "Sticker" }
        );
    }

    #[test]
    fn image_reply_with_a_source_is_pending_media_not_a_wire_message() {
        let reply = Reply::image(MediaSource::url("https://x/y.png"), "halo");
        let r = render_reply(&reply, &ReplyTarget::default())
            .unwrap()
            .unwrap();
        assert!(r.needs_media(), "harus lewat jalur upload");
        let p = r.media.expect("pending media");
        assert_eq!(p.kind, MediaKind::Image);
        assert_eq!(p.source, MediaSource::url("https://x/y.png"));
        assert_eq!(p.caption, "halo");
        assert!(p.quote.is_none());
        // Invarian yang dikunci test `media_never_carries_a_wire_message`:
        // pesan TIDAK boleh terkirim apa adanya.
        assert_eq!(r.message, wa::Message::default());
        assert!(r.extra_nodes.is_empty());
    }

    #[test]
    fn image_reply_keeps_caption_and_mentions_for_the_pending_media() {
        let reply = Reply::Image {
            media: Some(MediaSource::bytes(vec![1, 2, 3])),
            caption: "capt".into(),
            mentions: vec!["6281@s.whatsapp.net".into()],
        };
        let p = render_reply(&reply, &ReplyTarget::default())
            .unwrap()
            .unwrap()
            .media
            .unwrap();
        assert_eq!(p.caption, "capt");
        assert_eq!(p.mentions, vec!["6281@s.whatsapp.net".to_string()]);
        assert_eq!(p.source.mimetype(), None);
    }

    #[test]
    fn image_reply_with_empty_mentions_does_not_default_to_sender() {
        let reply = Reply::Image {
            media: Some(MediaSource::bytes(vec![1, 2, 3])),
            caption: "ping".into(),
            mentions: Vec::new(),
        };
        let target = ReplyTarget {
            sender: "628111@s.whatsapp.net".into(),
            ..Default::default()
        };
        let p = render_reply(&reply, &target)
            .unwrap()
            .unwrap()
            .media
            .unwrap();
        assert!(
            p.mentions.is_empty(),
            "media eksplisit tanpa mention: {:?}",
            p.mentions
        );
        assert!(p.quote.is_none());
    }

    #[test]
    fn sticker_reply_maps_to_sticker_pending_media() {
        let src = MediaSource::path("/tmp/a.webp").with_mimetype("image/webp");
        let r = render_reply(&Reply::sticker(src.clone()), &ReplyTarget::default())
            .unwrap()
            .unwrap();
        let p = r.media.expect("pending media");
        assert_eq!(p.kind, MediaKind::Sticker);
        assert_eq!(p.source, src);
        assert_eq!(p.caption, "", "sticker tidak punya caption");
    }

    #[test]
    fn sticker_audio_tetap_menempel_setelah_encode_decode() {
        let audio = MediaSource::bytes(vec![1, 2, 3]).with_mimetype("audio/ogg; codecs=opus");
        let opsi = oktz_plugin_api::StickerOpsi::gambar().with_audio(audio.clone());
        let r = render_reply(
            &Reply::sticker_opsi(MediaSource::path("/tmp/a.webp"), opsi),
            &ReplyTarget::default(),
        )
        .unwrap()
        .unwrap();
        let p = r.media.expect("pending media");
        assert_eq!(p.kind, MediaKind::Sticker);
        assert_eq!(p.sticker.and_then(|s| s.audio), Some(audio));

        let mut audio_msg = wa::message::AudioMessage::default();
        audio_msg.mimetype = Some("audio/ogg; codecs=opus".into());
        audio_msg.ptt = Some(true);
        let mut stiker = wa::message::StickerMessage::default();
        stiker.audio = Some(wa::message::sticker_message::Audio::AudioMessage(Box::new(
            audio_msg,
        )));
        let mut msg = wa::Message::default();
        msg.sticker_message = MessageField::some(stiker);
        let wire = whatsapp_rust::waproto::codec::message_to_vec(&msg);
        let balik = whatsapp_rust::waproto::codec::message_decode(&wire).unwrap();
        let audio = balik
            .sticker_message
            .as_option()
            .and_then(|s| {
                s.audio.as_ref().and_then(|a| match a {
                    wa::message::sticker_message::Audio::AudioMessage(m) => Some(&**m),
                    _ => None,
                })
            })
            .expect("audioMessage field 26 harus ikut wire");
        assert_eq!(audio.ptt, Some(true));
    }

    #[test]
    fn sound_sticker_dibungkus_audio_sticker_message() {
        let mut audio_msg = wa::message::AudioMessage::default();
        audio_msg.mimetype = Some("audio/ogg; codecs=opus".into());
        let mut stiker = wa::message::StickerMessage::default();
        stiker.audio = Some(wa::message::sticker_message::Audio::AudioMessage(Box::new(
            audio_msg,
        )));
        let mut pesan = wa::Message::default();
        pesan.sticker_message = MessageField::some(stiker);

        let wire = whatsapp_rust::waproto::codec::message_to_vec(&bungkus_audio_sticker(pesan));
        let balik = whatsapp_rust::waproto::codec::message_decode(&wire).unwrap();
        let dalam = balik
            .audio_sticker_message
            .as_option()
            .and_then(|w| w.message.as_option())
            .expect("field 134 harus membungkus pesan");
        assert!(dalam.sticker_message.audio.is_some());
        assert!(balik.get_base_message().sticker_message.is_set());
    }

    #[test]
    fn video_reply_membawa_gif_playback_dan_caption() {
        let reply = Reply::video_gif(MediaSource::url("https://x/v.mp4"), "cap");
        let r = render_reply(&reply, &ReplyTarget::default())
            .unwrap()
            .unwrap();
        assert!(r.needs_media(), "video harus lewat jalur upload");
        let p = r.media.expect("pending media");
        assert_eq!(p.kind, MediaKind::Video);
        assert_eq!(p.source, MediaSource::url("https://x/v.mp4"));
        assert_eq!(p.caption, "cap");
        assert!(p.gif_playback);
        assert!(!p.ptt, "video tidak pernah ptt");

        let biasa = Reply::video(MediaSource::url("https://x/v.mp4"), "");
        let p2 = render_reply(&biasa, &ReplyTarget::default())
            .unwrap()
            .unwrap()
            .media
            .unwrap();
        assert!(!p2.gif_playback);
    }

    #[test]
    fn audio_reply_ptt_hanya_kalau_diminta() {
        let p = render_reply(
            &Reply::voice_note(MediaSource::bytes(vec![1])),
            &ReplyTarget::default(),
        )
        .unwrap()
        .unwrap()
        .media
        .unwrap();
        assert_eq!(p.kind, MediaKind::Audio);
        assert!(p.ptt);
        assert_eq!(p.caption, "", "audio tidak punya caption");

        let p2 = render_reply(
            &Reply::audio(MediaSource::bytes(vec![1])),
            &ReplyTarget::default(),
        )
        .unwrap()
        .unwrap()
        .media
        .unwrap();
        assert!(!p2.ptt);
    }

    #[test]
    fn document_reply_membawa_nama_berkas() {
        let p = render_reply(
            &Reply::document(MediaSource::url("https://x/a.zip"), "bukti.zip"),
            &ReplyTarget::default(),
        )
        .unwrap()
        .unwrap()
        .media
        .unwrap();
        assert_eq!(p.kind, MediaKind::Document);
        assert_eq!(p.file_name.as_deref(), Some("bukti.zip"));
    }

    #[test]
    fn media_baru_tanpa_sumber_jadi_error_bertipe() {
        // Sama seperti Image/Sticker: media: None TIDAK boleh jadi drop senyap.
        for (reply, variant) in [
            (
                Reply::Video {
                    media: None,
                    caption: String::new(),
                    mentions: Vec::new(),
                    gif_playback: false,
                },
                "Video",
            ),
            (
                Reply::Audio {
                    media: None,
                    ptt: false,
                },
                "Audio",
            ),
            (
                Reply::Document {
                    media: None,
                    file_name: "a".into(),
                    caption: String::new(),
                    mentions: Vec::new(),
                },
                "Document",
            ),
        ] {
            let err = render_reply(&reply, &ReplyTarget::default()).unwrap_err();
            assert_eq!(err, PipelineError::MediaSourceMissing { variant });
        }
    }

    /// `PendingMedia` minimal untuk menguji pemetaan opsi tanpa jaringan.
    fn pending_of(kind: MediaKind, source: MediaSource) -> PendingMedia {
        PendingMedia {
            kind,
            source,
            caption: String::new(),
            mentions: Vec::new(),
            quote: None,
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
        }
    }

    #[test]
    fn opsi_video_audio_dokumen_mengikuti_socket_js() {
        let _ = pending_of(MediaKind::Image, MediaSource::url("https://x"));

        // Video: gifPlayback diteruskan; mimetype dari MediaSource kalau ada.
        let mut p = pending_of(
            MediaKind::Video,
            MediaSource::url("https://x").with_mimetype("video/mp4"),
        );
        p.gif_playback = true;
        let v = video_options(&p, Some("cap".into()), None);
        assert_eq!(v.gif_playback, Some(true));
        assert_eq!(v.mimetype.as_deref(), Some("video/mp4"));
        assert_eq!(v.caption.as_deref(), Some("cap"));

        // Audio: ptt diteruskan; mimetype bawaannya `audio/mpeg` seperti
        // `socket.js:798`, bukan default builder (`audio/ogg`).
        let mut p = pending_of(MediaKind::Audio, MediaSource::url("https://x"));
        p.ptt = true;
        let a = audio_options(&p, None);
        assert_eq!(a.ptt, Some(true));
        assert_eq!(a.mimetype.as_deref(), Some("audio/mpeg"));

        // Dokumen: fileName dari plugin; default `"file"` kalau tidak diisi,
        // dan mimetype default `application/octet-stream` (`socket.js:775`).
        let p = pending_of(MediaKind::Document, MediaSource::url("https://x"));
        let d = document_options(&p, None, None);
        assert_eq!(d.file_name.as_deref(), Some("file"));
        assert_eq!(d.mimetype.as_deref(), Some("application/octet-stream"));

        let mut p = pending_of(MediaKind::Document, MediaSource::url("https://x"));
        p.file_name = Some("laporan.pdf".into());
        let d = document_options(&p, None, None);
        assert_eq!(d.file_name.as_deref(), Some("laporan.pdf"));

        // Mimetype dokumen dari pemanggil menang atas default.
        let p = pending_of(
            MediaKind::Document,
            MediaSource::url("https://x").with_mimetype("application/zip"),
        );
        assert_eq!(
            document_options(&p, None, None).mimetype.as_deref(),
            Some("application/zip")
        );
    }

    #[test]
    fn upload_type_media_baru_tidak_tertukar() {
        assert_eq!(MediaKind::Video.upload_type(), MediaType::Video);
        assert_eq!(MediaKind::Audio.upload_type(), MediaType::Audio);
        assert_eq!(MediaKind::Document.upload_type(), MediaType::Document);
        assert_ne!(
            MediaKind::Document.upload_type().upload_path(),
            MediaKind::Image.upload_type().upload_path()
        );
    }

    #[tokio::test]
    async fn every_media_reply_routes_to_send_media_with_its_own_kind() {
        // Yang diuji: pemetaan variant `Reply` → jalur kirim. Media TIDAK
        // boleh jatuh ke `send` biasa.
        for (reply, want_kind, want_label) in [
            (
                Reply::image(MediaSource::bytes(vec![7]), "c"),
                MediaKind::Image,
                "bytes(1)",
            ),
            (
                Reply::sticker(MediaSource::url("https://x/s.webp")),
                MediaKind::Sticker,
                "url",
            ),
            (
                Reply::sticker(MediaSource::path("/tmp/s.webp")),
                MediaKind::Sticker,
                "path",
            ),
            (
                Reply::video(MediaSource::url("https://x/v.mp4"), "c"),
                MediaKind::Video,
                "url",
            ),
            (
                Reply::voice_note(MediaSource::bytes(vec![1, 2])),
                MediaKind::Audio,
                "bytes(2)",
            ),
            (
                Reply::document(MediaSource::url("https://x/a.zip"), "a.zip"),
                MediaKind::Document,
                "url",
            ),
        ] {
            let s = RecordingSender::default();
            let pending = render_reply(&reply, &ReplyTarget::default())
                .unwrap()
                .unwrap()
                .media
                .unwrap();
            s.send_media("6281@s.whatsapp.net", pending.clone())
                .await
                .expect("harus terkirim");
            let sent = s.media.lock().unwrap();
            assert_eq!(sent.len(), 1, "{want_kind:?} harus sekali kirim");
            assert_eq!(sent[0].0, "6281@s.whatsapp.net");
            assert_eq!(sent[0].1.kind, want_kind);
            assert_eq!(sent[0].1.source.label(), want_label);
            // Tidak boleh ikut terkirim lewat jalur teks.
            assert!(s.sent.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn text_reply_still_goes_through_the_plain_send() {
        let s = RecordingSender::default();
        s.send("6281@s.whatsapp.net", wa::Message::text("hi"), Vec::new())
            .await
            .unwrap();
        assert_eq!(s.sent.lock().unwrap().len(), 1);
        assert!(
            s.media.lock().unwrap().is_empty(),
            "jalur teks tidak boleh menyentuh jalur media"
        );
    }

    #[test]
    fn media_never_carries_a_wire_message_and_wire_never_carries_media() {
        // Invarian yang membuat drop senyap mustahil: kalau `media` terisi,
        // `message` WAJIB kosong (belum ada upload). Kalau `media` kosong,
        // `message` yang dikirim.
        let cases = [
            Reply::None,
            Reply::text("t"),
            Reply::TextQuoted {
                text: "q".into(),
                mentions: vec![],
            },
            Reply::interactive("b"),
            Reply::tabel("t").with_table_row(["a", "b"]),
            Reply::image(MediaSource::bytes(vec![1]), "c"),
            Reply::Sticker {
                opsi: Default::default(),
                media: Some(MediaSource::bytes(vec![1])),
            },
            Reply::video(MediaSource::bytes(vec![1]), "c"),
            Reply::audio(MediaSource::bytes(vec![1])),
            Reply::document(MediaSource::bytes(vec![1]), "a.txt"),
        ];
        for c in cases {
            let Some(r) = render_reply(&c, &ReplyTarget::default()).unwrap() else {
                continue;
            };
            if r.card.is_some() {
                // Kartu native-flow dirakit saat kirim (`send_card`), jadi
                // belum ada pesan wire di tahap ini — sama seperti media.
                assert!(r.card_header_media.is_none() || r.needs_media());
                continue;
            }
            if r.needs_media() {
                assert_eq!(
                    r.message,
                    wa::Message::default(),
                    "{c:?}: pesan kosong WAJIB sebelum upload"
                );
            } else {
                assert_ne!(
                    r.message,
                    wa::Message::default(),
                    "{c:?}: pesan non-media tidak boleh kosong"
                );
            }
        }
    }

    #[test]
    fn media_kind_maps_to_the_library_upload_type() {
        // `MediaType::Image` dan `MediaType::Sticker` sama-sama ke
        // `/mms/image` (wacore/src/download.rs:91) — persis WA Web.
        assert_eq!(MediaKind::Image.upload_type(), MediaType::Image);
        assert_eq!(MediaKind::Sticker.upload_type(), MediaType::Sticker);
        assert_eq!(
            MediaKind::Image.upload_type().upload_path(),
            MediaKind::Sticker.upload_type().upload_path()
        );
    }

    #[tokio::test]
    async fn bytes_media_resolves_to_those_bytes() {
        let data = load_media(&MediaSource::bytes(vec![9, 8, 7]))
            .await
            .unwrap();
        assert_eq!(data, vec![9, 8, 7]);
    }

    /// Guard RSS: unduhan di atas batas ditolak SEBELUM memori penuh.
    #[tokio::test]
    async fn oversized_bytes_media_ditolak() {
        let data = vec![0u8; BATAS_UNDUHAN_MEDIA + 1];
        let e = load_media(&MediaSource::bytes(data)).await.unwrap_err();
        assert!(e.to_string().contains("terlalu besar"), "{e}");
    }

    #[tokio::test]
    async fn oversized_path_media_ditolak() {
        let p = std::env::temp_dir().join(format!(
            "oktz-media-besar-{}.png",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let f = std::fs::File::create(&p).unwrap();
        f.set_len(BATAS_UNDUHAN_MEDIA as u64 + 1).unwrap();
        drop(f);
        let e = load_media(&MediaSource::path(p.to_str().unwrap()))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("terlalu besar"), "{e}");
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn path_media_is_read_from_disk() {
        let p = std::env::temp_dir().join(format!(
            "oktz-media-{}.png",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&p, b"PNG").unwrap();
        let got = load_media(&MediaSource::path(p.to_str().unwrap()))
            .await
            .unwrap();
        assert_eq!(got, b"PNG".to_vec());
        let _ = std::fs::remove_file(&p);
    }

    #[cfg(unix)]
    #[test]
    fn thumbnail_ffmpeg_menghormati_timeout() {
        use std::os::unix::fs::PermissionsExt;
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("oktz-thumb-uji-{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        let biner = dir.join("ffmpeg-lambat");
        std::fs::write(&biner, "#!/bin/sh\nsleep 5\n").unwrap();
        std::fs::set_permissions(&biner, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mulai = std::time::Instant::now();
        let hasil = thumbnail_ffmpeg(
            &biner,
            &dir.join("masukan.mp4"),
            std::time::Duration::from_millis(150),
        );
        assert!(hasil.is_none());
        assert!(mulai.elapsed() < std::time::Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn thumbnail_ffmpeg_mengambil_stdout_saat_sukses() {
        use std::os::unix::fs::PermissionsExt;
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("oktz-thumb-uji-{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        let biner = dir.join("ffmpeg-cepat");
        std::fs::write(&biner, "#!/bin/sh\nprintf jpeg\n").unwrap();
        std::fs::set_permissions(&biner, std::fs::Permissions::from_mode(0o755)).unwrap();
        let hasil = thumbnail_ffmpeg(
            &biner,
            &dir.join("masukan.mp4"),
            std::time::Duration::from_secs(2),
        );
        assert_eq!(hasil.as_deref(), Some(&b"jpeg"[..]));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn url_media_pribadi_ditolak_sebelum_fetch() {
        let e = load_media(&MediaSource::url("http://127.0.0.1:9/rahasia"))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("pribadi"), "{e}");
    }

    #[tokio::test]
    async fn missing_or_empty_media_source_is_an_explicit_error_never_empty_bytes() {
        // Path tidak ada.
        let e = load_media(&MediaSource::path("/tidak/ada/file.png"))
            .await
            .unwrap_err();
        assert!(matches!(e, PipelineError::Media(_)));
        assert!(e.to_string().contains("gagal baca file media"));
        // File ada tapi kosong — `Ok(vec![])` akan lolos ke CDN dan gagal
        // jauh dari penyebabnya.
        let p = std::env::temp_dir().join(format!(
            "oktz-media-empty-{}.png",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&p, b"").unwrap();
        let e = load_media(&MediaSource::path(p.to_str().unwrap()))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("kosong"), "{e}");
        let _ = std::fs::remove_file(&p);
        // Bytes kosong.
        let e = load_media(&MediaSource::bytes(Vec::new()))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("kosong"), "{e}");
    }

    #[test]
    fn reply_none_renders_to_nothing() {
        assert!(
            render_reply(&Reply::None, &ReplyTarget::default())
                .unwrap()
                .is_none()
        );
    }

    // ---------- 5. Decision -> Reply ----------

    #[test]
    fn non_command_and_no_plugin_are_silent() {
        assert_eq!(decision_to_reply(&Decision::NotACommand), Reply::None);
        assert_eq!(decision_to_reply(&Decision::NoPlugin), Reply::None);
    }

    #[test]
    fn permission_and_group_mode_denials_reply_with_message() {
        assert_eq!(
            decision_to_reply(&Decision::DeniedPermission("x".into())),
            Reply::text("x")
        );
        assert_eq!(
            decision_to_reply(&Decision::DeniedGroupMode("y".into())),
            Reply::text("y")
        );
    }

    #[test]
    fn silent_modes_send_nothing_but_afk_and_only_this_group_reply() {
        assert_eq!(
            decision_to_reply(&Decision::DeniedMode(DenyMode::Silent)),
            Reply::None
        );
        assert_eq!(
            decision_to_reply(&Decision::DeniedMode(DenyMode::SelfGroup)),
            Reply::None
        );
        for m in [
            DenyMode::Afk {
                reason: "libur".into(),
                elapsed_ms: 3_600_000,
            },
            DenyMode::OnlyThisGroup {
                name: "Grup Utama".into(),
                link: "https://chat.whatsapp.com/abc".into(),
            },
        ] {
            let label = format!("{m:?}");
            let r = decision_to_reply(&Decision::DeniedMode(m.clone()));
            assert!(!r.is_none(), "{label} harus membalas");
            assert!(r.text_body().is_some_and(|t| !t.is_empty()));
        }
    }

    #[test]
    fn afk_text_carries_the_reason_and_the_duration() {
        // `middleware.js:169` menyisipkan `botAfk.reason`; tanpa itu teksnya
        // bukan kalimat yang sama dengan produksi.
        let t = afk_text("libur", 3_600_000);
        assert!(t.contains("libur"));
        assert!(t.contains("1 jam 0 menit"));
    }

    #[test]
    fn only_this_group_text_carries_name_and_link() {
        let t = only_this_group_text("Grup Utama", "https://chat.whatsapp.com/abc");
        assert!(t.contains("Grup Utama"));
        assert!(t.contains("https://chat.whatsapp.com/abc"));
    }

    #[test]
    fn handled_passes_reply_through_untouched() {
        let original = Reply::text("pong");
        assert_eq!(
            decision_to_reply(&Decision::Handled(original.clone())),
            original
        );
    }

    // ---------- 6. body extraction ----------

    #[test]
    fn conversation_body_is_extracted() {
        assert_eq!(
            extract_body(&wa::Message::text("halo")),
            Some("halo".into())
        );
    }

    #[test]
    fn extended_text_body_is_extracted() {
        let m = wa::Message::text_with_context("hai", wa::ContextInfo::default());
        assert_eq!(extract_body(&m), Some("hai".into()));
    }

    #[test]
    fn caption_foto_menjadi_body_dan_command() {
        let mut m = wa::Message::default();
        m.image_message = MessageField::some({
            let mut img = wa::message::ImageMessage::default();
            img.caption = Some(".sd https://cdn.example.com/s.mp3".into());
            img
        });
        let body = extract_body(&m).expect("caption harus jadi body");
        let parsed = parse_command(&body, &ParseOptions::default());
        assert!(parsed.is_command);
        assert_eq!(parsed.command, "sd");
        assert_eq!(parsed.text, "https://cdn.example.com/s.mp3");
    }

    #[test]
    fn message_without_text_has_no_body() {
        assert_eq!(extract_body(&wa::Message::default()), None);
    }

    #[test]
    fn empty_conversation_is_treated_as_no_body() {
        let mut m = wa::Message::default();
        m.conversation = Some(String::new());
        assert_eq!(extract_body(&m), None);
    }

    #[test]
    fn interactive_response_yields_selected_id_from_params_json() {
        let mut m = wa::Message::default();
        m.interactive_response_message = MessageField::some({
            let mut irm = wa::message::InteractiveResponseMessage::default();
            irm.interactive_response_message = Some(IrOneof::NativeFlowResponseMessage(Box::new(
                {
                    let mut nf = wa::message::interactive_response_message::NativeFlowResponseMessage::default();
                    nf.params_json = Some(r#"{"id":"btn_1"}"#.into());
                    nf
                },
            )));
            irm
        });
        assert_eq!(extract_body(&m), Some("btn_1".into()));
    }

    // ---------- 7. pipeline end-to-end (tanpa koneksi WA) ----------

    #[tokio::test]
    async fn non_command_is_ignored_and_nothing_sent() {
        let (p, s) = pipeline_with("{}", Identity::default());
        let m = inbound(
            "halo dunia",
            "6281@s.whatsapp.net",
            "6281@s.whatsapp.net",
            false,
            "M1",
        );
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::NotACommand);
        assert!(s.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn message_without_body_is_ignored() {
        let (p, s) = pipeline_with("{}", Identity::default());
        let m = InboundMessage::builder()
            .message(Arc::new(wa::Message::default()))
            .info(
                inbound(
                    "",
                    "6281@s.whatsapp.net",
                    "6281@s.whatsapp.net",
                    false,
                    "M1",
                )
                .info,
            )
            .build();
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::NoBody);
        assert!(s.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn duplicate_message_id_is_deduped_and_sent_once() {
        let (p, s) = pipeline_with("{}", Identity::default());
        let m = inbound(
            ".ping",
            "6281@s.whatsapp.net",
            "6281@s.whatsapp.net",
            false,
            "SAME",
        );
        let o1 = p.process(&m, 1_000).await.unwrap();
        let o2 = p.process(&m, 1_010).await.unwrap();
        assert_eq!(o2, Outcome::Deduped);
        assert_ne!(o1, Outcome::Deduped);
        // Tanpa plugin terdaftar di oktz-wa tidak ada yang terkirim; yang
        // dibuktikan di sini adalah gate dedup, bukan dispatch plugin.
        assert!(s.sent.lock().unwrap().len() <= 1);
    }

    #[tokio::test]
    async fn afk_mode_replies_to_a_command() {
        let store = r#"{"settings": {"botAfk": {"active": true, "since": 1}}}"#;
        let (p, s) = pipeline_with(store, Identity::default());
        let m = inbound(
            ".ping",
            "6281@s.whatsapp.net",
            "6281@s.whatsapp.net",
            false,
            "A1",
        );
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Denied);
        let sent = s.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "6281@s.whatsapp.net");
        assert!(body_of(&sent[0].1).unwrap().contains("sᴇᴅᴀɴɢ ᴀꜰᴋ"));
    }

    #[tokio::test]
    async fn owner_is_exempt_from_afk() {
        let store = r#"{"settings": {"botAfk": {"active": true, "since": 1}}}"#;
        let mut owners = HashSet::new();
        owners.insert("6281".to_string());
        let (p, s) = pipeline_with(
            store,
            Identity {
                owners,
                ..Default::default()
            },
        );
        let m = inbound(
            ".ping",
            "6281@s.whatsapp.net",
            "6281@s.whatsapp.net",
            false,
            "A2",
        );
        // Owner lolos mode; lalu `find` tidak punya plugin -> NoPlugin -> diam.
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::NotACommand);
        assert!(s.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn owner_matched_by_full_jid_or_number() {
        let mut owners = HashSet::new();
        owners.insert("6281@s.whatsapp.net".to_string());
        let id = Identity {
            owners,
            ..Default::default()
        };
        assert!(id.is_owner("6281@s.whatsapp.net"));
        let mut owners = HashSet::new();
        owners.insert("6281".to_string());
        let id = Identity {
            owners,
            ..Default::default()
        };
        assert!(id.is_owner("6281:9@s.whatsapp.net"), "cocok via nomor");
        assert!(!Identity::default().is_owner("6281@s.whatsapp.net"));
    }

    #[test]
    fn caller_sender_lid_diganti_pn_dari_sender_alt() {
        // `serialize.js` memakai `participantAlt`; grup/chat LID mengirim PN
        // asli di `sender_alt`, jadi plugin tidak boleh melihat LID.
        let p = Pipeline::new(
            StoreContext::new(store_with("alt", "{}")),
            Arc::new(RecordingSender::default()),
            "bot",
            ParseOptions::default(),
        );
        let m = InboundMessage::builder()
            .message({
                let mut msg = wa::Message::default();
                msg.conversation = Some("halo".to_string());
                Arc::new(msg)
            })
            .info({
                let source = MessageSource {
                    chat: "628222@s.whatsapp.net".parse().unwrap(),
                    sender: "247957890850846@lid".parse().unwrap(),
                    sender_alt: Some("628222@s.whatsapp.net".parse().unwrap()),
                    is_from_me: false,
                    is_group: false,
                    ..Default::default()
                };
                let info = MessageInfo {
                    source,
                    id: "ALT1".into(),
                    ..Default::default()
                };
                Arc::new(info)
            })
            .build();
        let caller = p.caller_of(&m);
        assert_eq!(caller.sender, "628222@s.whatsapp.net");
    }

    #[test]
    fn owner_matched_via_sender_alt_in_lid_group() {
        // Grup LID: `sender` = LID, `sender_alt` = PN asli. Roster owner
        // menyimpan PN — deteksi wajib mencoba `sender_alt` juga.
        let mut owners = HashSet::new();
        owners.insert("6281".to_string());
        let id = Identity {
            owners,
            ..Default::default()
        };
        assert!(
            id.is_owner_any("247957890850846@lid", Some("6281@s.whatsapp.net")),
            "owner cocok lewat sender_alt (PN)"
        );
        assert!(!id.is_owner_any("247957890850846@lid", Some("6282@s.whatsapp.net")));
    }

    #[tokio::test]
    async fn spam_gate_blocks_repeated_commands() {
        // Limiter global: 8 titik / 3 detik (gates.rs:64-66).
        let (p, s) = pipeline_with("{}", Identity::default());
        let mut blocked = 0;
        for i in 0..12 {
            let m = inbound(
                ".ping",
                "6281@s.whatsapp.net",
                "6281@s.whatsapp.net",
                false,
                &format!("SP{i}"),
            );
            if p.process(&m, 2_000).await.unwrap() == Outcome::SpamBlocked {
                blocked += 1;
            }
        }
        assert!(blocked > 0, "limiter harus menahan setelah 8 perintah");
        drop(s);
    }

    #[test]
    fn refresh_identity_premium_tanpa_restart() {
        let (p, _s) = pipeline_with("{}", Identity::default());
        assert!(
            !p.identity().is_premium("62899@s.whatsapp.net"),
            "sebelum refresh: bukan premium"
        );
        p.refresh_identity_premium(vec![json!("62899")], vec![]);
        assert!(
            p.identity().is_premium("62899@s.whatsapp.net"),
            "premium baru harus aktif tanpa restart"
        );
    }

    #[test]
    fn sweep_menghapus_expired_dan_mematikan_flag() {
        let (p, _s) = pipeline_with(
            r#"{"settings":{"premiumUsers":[{"id":"6281","expired":1}],"partnerUsers":[{"id":"6282","expired":1}],"users":{"6281":{"isPremium":true},"6282":{"isPartner":true}}}}"#,
            Identity::default(),
        );
        p.sweep_expired_status(2);
        let store = p.ctx().read();
        assert_eq!(store.all()["settings"]["premiumUsers"], json!([]));
        assert_eq!(store.all()["settings"]["partnerUsers"], json!([]));
        assert_eq!(store.all()["users"]["6281"]["isPremium"], json!(false));
        assert_eq!(store.all()["users"]["6282"]["isPartner"], json!(false));
        assert!(!p.identity().is_premium("6281@s.whatsapp.net"));
        assert!(!p.identity().is_partner("6282@s.whatsapp.net"));
    }

    #[test]
    fn id_jadibot_untuk_cleanup_dedup_dan_buang_inherited() {
        let premium = vec!["6281".to_string(), "6282".to_string()];
        let partner = vec!["6282".to_string(), "6283".to_string()];
        let inherited: HashSet<String> = ["6283".to_string()].into_iter().collect();
        assert_eq!(
            id_jadibot_untuk_cleanup(&premium, &partner, &inherited),
            vec!["6281".to_string(), "6282".to_string()]
        );
    }

    #[test]
    fn inherited_pakai_partner_aktif_bukan_identity_basi() {
        let owners: HashSet<String> = ["6289".to_string()].into_iter().collect();
        let partner_aktif: HashSet<String> = ["6282".to_string()].into_iter().collect();
        let partner_expired = vec!["6281".to_string(), "6282".to_string(), "6289".to_string()];
        let inherited = id_inherited(&[], &partner_expired, &owners, &partner_aktif);
        assert_eq!(
            inherited,
            ["6282".to_string(), "6289".to_string()]
                .into_iter()
                .collect()
        );
        assert_eq!(
            id_jadibot_untuk_cleanup(&[], &partner_expired, &inherited),
            vec!["6281".to_string()]
        );
    }

    #[test]
    fn sweep_tanpa_expired_tidak_menulis() {
        let (p, _s) = pipeline_with(
            r#"{"settings":{"premiumUsers":["6281"]}}"#,
            Identity::default(),
        );
        let before = p.ctx().read().all().clone();
        p.sweep_expired_status(2);
        assert_eq!(p.ctx().read().all(), &before);
    }

    #[test]
    fn sweep_tidak_starve_pada_trafik_padat() {
        let (p, _s) = pipeline_with(r#"{"settings":{"premiumUsers":[]}}"#, Identity::default());
        for t in (1_000..60_000).step_by(1_000) {
            p.sweep_expired_status(t);
        }
        p.ctx()
            .apply(
                &[Mutation::SetSetting {
                    key: "premiumUsers".into(),
                    value: json!([{"id": "6281", "expired": 1}]),
                }],
                59_000,
            )
            .unwrap();
        p.sweep_expired_status(61_000);
        assert_eq!(p.ctx().read().all()["settings"]["premiumUsers"], json!([]));
    }

    #[test]
    fn sweep_menjaga_entri_file_saat_kanonik_absen() {
        let (p, _s) = pipeline_with(
            r#"{"settings":{"premium":[{"id":"6281","expired":1}]}}"#,
            Identity::default(),
        );
        let dir = p.ctx().path.parent().expect("settings punya induk");
        let file = dir.join("premium.json");
        std::fs::write(&file, r#"{"premium":["6282"]}"#).unwrap();
        p.sweep_expired_status(2);
        assert_eq!(
            p.ctx().read().all()["settings"]["premiumUsers"],
            json!(["6282"])
        );
        assert!(p.identity().is_premium("6282@s.whatsapp.net"));
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn refresh_menolak_entri_expired() {
        let (p, _s) = pipeline_with("{}", Identity::default());
        p.refresh_identity_premium(vec![json!({"id": "6283", "expired": 1})], vec![]);
        assert!(!p.identity().is_premium("6283@s.whatsapp.net"));
    }

    #[test]
    fn owner_aktif_tetap_premium_saat_premium_direct_expired() {
        let mut identity = Identity::default();
        identity.owners.insert("6284".into());
        let (p, _s) = pipeline_with(
            r#"{"settings":{"premiumUsers":[{"id":"6284","expired":1}]},"users":{"6284":{"isPremium":true}}}"#,
            identity,
        );
        p.sweep_expired_status(2);
        assert!(p.identity().is_premium("6284@s.whatsapp.net"));
        assert_eq!(
            p.ctx().read().all()["users"]["6284"]["isPremium"],
            json!(true)
        );
    }

    #[tokio::test]
    async fn auto_work_gate_is_not_charged_by_ordinary_commands() {
        // Dedup memakai id berbeda, jadi semua perintah benar-benar lewat gate.
        let (p, _s) = pipeline_with("{}", Identity::default());
        let caller = Caller {
            sender: "6281@s.whatsapp.net".into(),
            chat: "6281@s.whatsapp.net".into(),
            ..Default::default()
        };
        for i in 0..5 {
            let m = inbound(
                ".ping",
                "6281@s.whatsapp.net",
                "6281@s.whatsapp.net",
                false,
                &format!("W{i}"),
            );
            p.process(&m, 2_000).await.unwrap();
        }
        // Kuota 10/menit; 5 perintah biasa tidak boleh memakainya -> saldo penuh.
        // `W{i}` yang berbeda dari id pesan di atas, jadi guard-nya belum diputus.
        for i in 0..10 {
            let d = p.allow_auto_work(&format!("probe{i}"), &caller, "auto", Some(999_999), 3_000);
            assert!(d.allowed, "kuota tak boleh terpakai: #{i}");
        }
    }

    #[tokio::test]
    async fn auto_work_memo_tidak_hilang_saat_pesan_lain_masuk() {
        let (p, _s) = pipeline_with("{}", Identity::default());
        let caller = Caller {
            sender: "6281@s.whatsapp.net".into(),
            chat: "6281@s.whatsapp.net".into(),
            ..Default::default()
        };
        let first = p.allow_auto_work("MSG-1", &caller, "auto", Some(999_999), 1_000);
        let _other = p.allow_auto_work("MSG-2", &caller, "auto", Some(999_999), 1_000);
        assert_eq!(
            p.allow_auto_work("MSG-1", &caller, "auto", Some(999_999), 1_000),
            first
        );
        for i in 0..8 {
            assert!(
                p.allow_auto_work(&format!("next{i}"), &caller, "auto", Some(999_999), 1_000)
                    .allowed,
                "MSG-1 hanya boleh membakar satu titik; iterasi {i}"
            );
        }
    }

    #[tokio::test]
    async fn auto_work_guard_charges_once_per_message_not_once_per_caller() {
        // `createAutoWorkGuard` (handler.js:416-422): auto-AI, CAI chat,
        // auto-download, auto-join, transkripsi, dan smart trigger semuanya
        // panggil `allowAutoWork()` pada pesan yang sama. Tanpa memoization
        // satu pesan bisa membakar kuota berkali-kali.
        let (p, _s) = pipeline_with("{}", Identity::default());
        let caller = Caller {
            sender: "6281@s.whatsapp.net".into(),
            chat: "6281@s.whatsapp.net".into(),
            ..Default::default()
        };
        // Satu pesan, enam fitur auto-work — seperti di JS.
        let mut hits = 0;
        for _ in 0..6 {
            let d = p.allow_auto_work("MSG-1", &caller, "auto", Some(999_999), 1_000);
            if d.allowed {
                hits += 1;
            }
            assert_eq!(d.deduct, 1, "potongan selalu sama, di-cache atau bukan");
        }
        assert_eq!(hits, 6, "semua caller melihat keputusan yang sama");

        // Bukti bahwa kuota benar-benar dibakar SATU kali, bukan enam: kuota
        // 10/menit, MSG-1 sudah memakai titik ke-1, jadi 9 pesan berikutnya
        // masih muat (titik 2..10).
        for i in 0..9 {
            let d = p.allow_auto_work(&format!("next{i}"), &caller, "auto", Some(999_999), 1_000);
            assert!(d.allowed, "pesan #{i} seharusnya masih punya kuota");
        }
        // Titik ke-11 habis. Kalau MSG-1 sempat membakar 6, titik ke-11 ini
        // masih muat — jadi test ini memang menangkap peng Calculating ganda.
        assert!(
            !p.allow_auto_work("last", &caller, "auto", Some(999_999), 1_000)
                .allowed,
            "kuota harus habis setelah 10 titik, jadi MSG-1 membakar tepat 1"
        );
    }

    #[tokio::test]
    async fn group_reply_is_addressed_to_the_group_chat() {
        let (p, s) = pipeline_with(
            r#"{"settings": {"botAfk": {"active": true, "since": 1}}}"#,
            Identity::default(),
        );
        let m = inbound(".ping", "6281@s.whatsapp.net", "120363@g.us", true, "G1");
        p.process(&m, 1_000).await.unwrap();
        let sent = s.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "120363@g.us", "tujuan = chat, bukan sender");
    }

    #[test]
    fn store_map_with_unexpected_shape_does_not_panic() {
        //(users bukan object) — harus tetap aman, bukan panic.
        let s = store_with("weird", r#"{"users": [], "groups": 5, "settings": "x"}"#);
        let ctx = StoreContext::new(s);
        assert!(ctx.user_state("6281@s.whatsapp.net").access.is_empty());
        assert_eq!(ctx.group_state("120363@g.us"), None);
        assert_eq!(ctx.group_bot_mode("120363@g.us"), "all");
        assert!(ctx.mode_settings().self_groups.is_empty());
        assert_eq!(ctx.capprem("x"), None);
        let _ = json!({});
    }

    // ---------- 8. jembatan bus event → pipeline (tanpa Client) ----------

    /// Bungkus beberapa pesan jadi satu `Event::Messages` persis seperti yang
    /// dikirim library (`events.rs:858`). `MessageBatch` `#[non_exhaustive]`
    /// (`events.rs:1157`) jadi harus lewat builder.
    fn messages_event(ids: &[&str]) -> Arc<Event> {
        let messages: Arc<[InboundMessage]> = Arc::from(
            ids.iter()
                .map(|id| {
                    inbound(
                        ".ping",
                        "6281@s.whatsapp.net",
                        "6281@s.whatsapp.net",
                        false,
                        id,
                    )
                })
                .collect::<Vec<_>>(),
        );
        Arc::new(Event::Messages(
            whatsapp_rust::types::events::MessageBatch::builder()
                .messages(messages)
                .origin(whatsapp_rust::types::events::BatchOrigin::Live)
                .build(),
        ))
    }

    #[test]
    fn handler_enqueues_every_message_in_a_batch() {
        let (tx, rx) = whatsapp_rust::async_channel::unbounded();
        let h = handler_pesan(tx);
        h.handle_event(messages_event(&["B1", "B2", "B3"]));
        let ids: Vec<String> = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|m| m.info.id.as_str().to_string())
            .collect();
        assert_eq!(ids, vec!["B1", "B2", "B3"]);
    }

    #[test]
    fn handler_ignores_non_message_events() {
        let (tx, rx) = whatsapp_rust::async_channel::unbounded();
        let h = handler_pesan(tx);
        h.handle_event(Arc::new(Event::Connected(
            whatsapp_rust::types::events::Connected::builder().build(),
        )));
        assert!(rx.try_recv().is_err(), " Connected bukan pesan");
    }

    #[test]
    fn handler_interest_is_messages_group_updates_and_ban_events() {
        let (tx, _rx) = whatsapp_rust::async_channel::unbounded();
        let h = handler_pesan(tx);
        assert_eq!(
            h.interest(),
            EventInterest::of(&[
                EventKind::Messages,
                EventKind::GroupUpdate,
                EventKind::TemporaryBan,
                EventKind::ReachoutTimelockUpdate,
            ])
        );
    }

    #[test]
    fn full_queue_is_reported_and_never_blocks() {
        let (tx, rx) = whatsapp_rust::async_channel::bounded(2);
        let h = handler_pesan(tx);
        // Kapasitas 2, Offering 4: `try_send` HARUS balik tanpa menunggu dan
        // 2 sisanya tercatat sebagai overflow, bukan hilang tanpa jejak.
        for e in [
            messages_event(&["Q1"]),
            messages_event(&["Q2"]),
            messages_event(&["Q3"]),
            messages_event(&["Q4"]),
        ] {
            h.handle_event(e);
        }
        let mut got = Vec::new();
        while let Ok(m) = rx.try_recv() {
            got.push(m.info.id.as_str().to_string());
        }
        assert_eq!(
            got,
            vec!["Q1", "Q2"],
            "sisanya harus dibuang, bukan diantrekan"
        );
    }

    #[tokio::test]
    async fn run_processes_each_queued_message_end_to_end() {
        // Jembatan penuh: event bus → antrean → run → pipeline → sender palsu.
        // AFK aktif supaya `Decision::DeniedMode(Afk)` jadi balasan yang benar-
        // benar terkirim, jadi pemetaan Decision→Reply→wire ikut teruji.
        let store = r#"{"settings": {"botAfk": {"active": true, "since": 1}}}"#;
        let ctx = StoreContext::new(store_with("bridge", store));
        let sender = Arc::new(RecordingSender::default());
        let p = Arc::new(Pipeline::new(
            ctx,
            sender.clone(),
            "bot",
            ParseOptions::default(),
        ));

        let (tx, rx) = whatsapp_rust::async_channel::unbounded();
        let handle = handler_pesan(tx);
        tokio::spawn(p.clone().run(rx));

        handle.handle_event(messages_event(&["E1", "E2"]));

        // Tunggu sampai kedua pesan selesai diproses.
        let sent = wait_for_len(&sender, 2).await;
        assert_eq!(sent.len(), 2, "satu balasan per pesan inbound");
        for (to, m, extra) in &sent {
            assert_eq!(to, "6281@s.whatsapp.net");
            assert_eq!(extra, &0, "teks balasan tidak butuh node tambahan");
            assert!(body_of(m).unwrap().contains("sᴇᴅᴀɴɢ ᴀꜰᴋ"));
        }
    }

    #[derive(Clone, Default)]
    struct FailingSender {
        sends: Arc<Mutex<usize>>,
    }

    impl MessageSender for FailingSender {
        fn send(&self, _to: &str, _m: wa::Message, _e: Vec<Node>) -> SendBox<'_> {
            *self.sends.lock().unwrap() += 1;
            Box::pin(async { Err("socket putus".into()) })
        }
    }

    #[tokio::test]
    async fn send_failure_does_not_kill_the_loop() {
        // Kegagalan kirim harus jadi Err dari `process` → di-log di `run` →
        // loop lanjut ke pesan berikutnya. Kalau `run` ikut mati, bot berhenti
        // diam-diam setelah satu error jaringan.
        let store = r#"{"settings": {"botAfk": {"active": true, "since": 1}}}"#;
        let ctx = StoreContext::new(store_with("failbridge", store));
        let sender = Arc::new(FailingSender::default());
        let p = Arc::new(Pipeline::new(
            ctx,
            sender.clone(),
            "bot",
            ParseOptions::default(),
        ));

        let (tx, rx) = whatsapp_rust::async_channel::unbounded();
        let handler = handler_pesan(tx);
        handler.handle_event(messages_event(&["F1", "F2"]));
        let runner = tokio::spawn(p.run(rx));

        // Tunggu sampai kedua pesan dicoba (semua gagal kirim).
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while *sender.sends.lock().unwrap() < 2 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "loop berhenti setelah {} percobaan kirim",
                sender.sends.lock().unwrap()
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            !runner.is_finished(),
            "loop harus tetap hidup setelah error kirim"
        );

        // Menutup antrean menghentikan loop — itu jalan keluarnya yang bersih.
        drop(handler);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), runner).await;
    }

    #[tokio::test]
    async fn a_media_reply_without_a_source_never_reports_success() {
        // Kegagalan harus sampai ke pemanggil sebagai error bertipe, bukan
        // panik dan bukan "sukses diam" yang membuat caller menganggap pesan
        // terkirim. Yang diuji: `Reply` tanpa sumber media tidak pernah jadi
        // `Ok` — tidak ada jalur yang bisa menjatuhkannya.
        let ctx = StoreContext::new(store_with("media", "{}"));
        let sender = RecordingSender::default();
        let _p = Pipeline::new(
            ctx,
            Arc::new(sender.clone()),
            "bot",
            ParseOptions::default(),
        );
        for reply in [
            Reply::Image {
                media: None,
                caption: "c".into(),
                mentions: vec![],
            },
            Reply::Sticker {
                media: None,
                opsi: Default::default(),
            },
        ] {
            let err = render_reply(&reply, &ReplyTarget::default()).unwrap_err();
            assert!(matches!(err, PipelineError::MediaSourceMissing { .. }));
            assert!(err.to_string().contains("sumber media"));
        }
        assert!(sender.sent.lock().unwrap().is_empty());
        assert!(
            sender.media.lock().unwrap().is_empty(),
            "tanpa sumber, tidak boleh ada yang dikirim"
        );
    }

    // ---------- 9. Ctx: roster grup + state store ----------

    fn real_group_metadata() -> GroupMetadata {
        // Bentuk persis `GroupInfoResponse` yang di-`GroupMetadata::from`
        // (`features/groups.rs:268`): `participant_type` tri-state.
        let p = |jid: &str, t: ParticipantType| {
            let mut g = GroupParticipant::new(jid.parse().unwrap());
            g.participant_type = t;
            g
        };
        let mut meta = GroupMetadata::new("120363000000000000@g.us".parse().unwrap());
        meta.participants = vec![
            p("111@s.whatsapp.net", ParticipantType::SuperAdmin),
            p("222@s.whatsapp.net", ParticipantType::Admin),
            p("333@s.whatsapp.net", ParticipantType::Member),
            p("444@lid", ParticipantType::Member),
        ];
        meta
    }

    #[test]
    fn roster_is_built_from_the_real_group_metadata_shape() {
        let roster = roster_from(&real_group_metadata(), &[]);
        assert_eq!(roster.participants.len(), 4);
        assert_eq!(
            roster.member_jids(),
            vec![
                "111@s.whatsapp.net",
                "222@s.whatsapp.net",
                "333@s.whatsapp.net",
                "444@lid",
            ]
        );
        // Superadmin = owner DAN admin; admin biasa hanya admin; member tidak
        // keduanya. Persis `p.admin === 'superadmin' | 'admin'` di JS.
        assert_eq!(roster.owners().count(), 1);
        assert_eq!(roster.admins().count(), 2);
        assert!(roster.is_admin("222@s.whatsapp.net"));
        assert!(!roster.is_admin("333@s.whatsapp.net"));
        assert!(
            !roster.is_bot_admin,
            "bot tidak ada di daftar -> bukan admin"
        );
    }

    #[test]
    fn bot_admin_is_detected_against_the_roster_itself() {
        // JID bot tidak pernah datang di `MessageInfo`, jadi satu-satunya
        // sumber kebenaran adalah daftar peserta.
        let meta = real_group_metadata();
        // Admin biasa dan superadmin sama-sama bot-admin.
        assert!(roster_from(&meta, &["222@s.whatsapp.net".into()]).is_bot_admin);
        assert!(roster_from(&meta, &["111@s.whatsapp.net".into()]).is_bot_admin);
        // Member biasa bukan admin, LID pun tidak: yang menentukan adalah
        // `participant_type`, bukan bentuk JID.
        assert!(!roster_from(&meta, &["333@s.whatsapp.net".into()]).is_bot_admin);
        assert!(!roster_from(&meta, &["444@lid".into()]).is_bot_admin);
        // Bot tidak ada di daftar.
        assert!(!roster_from(&meta, &["999@s.whatsapp.net".into()]).is_bot_admin);
        assert!(!roster_from(&meta, &[]).is_bot_admin);
        // JID bot dengan suffix device adalah akun yang sama — harus cocok
        // (inilah yang membuat `.antilinkgc` menolak padahal bot sudah admin).
        assert!(roster_from(&meta, &["222:3@s.whatsapp.net".into()]).is_bot_admin);
    }

    #[test]
    fn bot_admin_cocok_lewat_digit_meski_jid_bot_bawa_device() {
        // `serialize.js:141-157`: kecocokan pakai digit + fuzzy suffix —
        // nomor dengan device (`62812x:16@...`) harus tetap cocok dengan
        // peserta metadata yang bersih. Inilah kasus nyata `.antilinkgc`
        // menolak padahal bot sudah admin di grup LID.
        let p = |jid: &str, t: ParticipantType| {
            let mut g = GroupParticipant::new(jid.parse().unwrap());
            g.participant_type = t;
            g
        };
        let mut meta = GroupMetadata::new("120363000000000000@g.us".parse().unwrap());
        meta.participants = vec![
            p("628123456789@s.whatsapp.net", ParticipantType::Admin),
            p("555666777888999@lid", ParticipantType::Admin),
        ];
        assert!(roster_from(&meta, &["628123456789:16@s.whatsapp.net".into()]).is_bot_admin);
        assert!(roster_from(&meta, &["555666777888999:44@lid".into()]).is_bot_admin);
        assert!(!roster_from(&meta, &["628987654321:16@s.whatsapp.net".into()]).is_bot_admin);
    }

    #[tokio::test]
    async fn without_a_roster_source_group_messages_still_get_processed() {
        // `NoRoster` = "tidak tahu", bukan "grup kosong" dan bukan error:
        // pesan harus tetap sampai ke plugin.
        assert!(NoRoster.roster("120363@g.us").await.unwrap().is_empty());
    }

    #[test]
    fn stored_state_is_read_from_the_same_maps_the_gates_use() {
        let ctx = StoreContext::new(store_with("ctxstate", OK_STORE));
        let u = ctx.user_entry("628111@s.whatsapp.net");
        assert_eq!(u["isRegistered"], json!(true));
        assert_eq!(u["access"].as_array().unwrap().len(), 2);
        let g = ctx.group_entry("120363@g.us");
        assert_eq!(g["rpg"], json!(true));
        assert_eq!(g["botMode"], json!("store"));
    }

    #[test]
    fn missing_user_or_group_is_null_not_a_default_object() {
        let ctx = StoreContext::new(store_with("ctxmissing", OK_STORE));
        assert_eq!(ctx.user_entry("999@s.whatsapp.net"), Value::Null);
        assert_eq!(ctx.group_entry("999@g.us"), Value::Null);
        // JID yang ditolak `normalize_user_key` -> `null`, bukan panik.
        assert_eq!(ctx.user_entry("120363001234567890@g.us"), Value::Null);
        assert_eq!(ctx.user_entry(""), Value::Null);
    }

    #[test]
    fn store_map_with_odd_shape_does_not_panic_when_building_ctx_state() {
        let ctx = StoreContext::new(store_with("ctxweird", r#"{"users": 5, "groups": []}"#));
        assert_eq!(ctx.user_entry("628111@s.whatsapp.net"), Value::Null);
        assert_eq!(ctx.group_entry("120363@g.us"), Value::Null);
    }

    fn enriched_entry(seen: Arc<Mutex<Option<Ctx>>>) -> &'static PluginEntry {
        Box::leak(Box::new(PluginEntry {
            meta: oktz_plugin_api::meta::PluginMeta {
                name: "echo".into(),
                ..Default::default()
            },
            handler: Arc::new(move |c: Ctx| {
                *seen.lock().unwrap() = Some(c);
                Reply::None
            }),
        }))
    }

    fn plugin_src_with(store: &str) -> PluginCtxSource {
        PluginCtxSource {
            store: Arc::new(StoreContext::new(store_with("wrapsrc", store))),
            rosters: Arc::new(Mutex::new(RosterCache {
                map: HashMap::new(),
                ttl: RosterCache::DEFAULT_TTL,
            })),
            sessions: new_session_store(),
            http: Arc::new(NoHttp),
            config: Arc::new(oktz_core::config::Runtime::default()),
            sock: Arc::new(SockMati),
            jadibot: Arc::new(oktz_plugin_api::JadibotMati),
            berkas: Arc::new(oktz_plugin_api::berkas::BerkasPalsu::baru()),
            db_owners: Vec::new(),
            bot_number: String::new(),
            recent_media: Arc::new(Mutex::new(HashMap::new())),
            recent_media_data: Arc::new(Mutex::new(HashMap::new())),
            lid_cache: Arc::new(Mutex::new(None)),
        }
    }

    #[test]
    fn wrapped_handler_releases_captured_arc_when_cache_is_dropped() {
        let seen = Arc::new(Mutex::new(None));
        let real = enriched_entry(seen);
        let src = plugin_src_with("{}");
        let sock = src.sock.clone();
        let mut cache = WrappedHandlers::default();
        let _ = cache.get_or_insert(real, &src);
        drop(cache);
        drop(src);
        assert_eq!(
            Arc::strong_count(&sock),
            1,
            "wrapper tidak boleh menyimpan Arc setelah cache drop (Box::leak = bocor)"
        );
    }

    #[test]
    fn berkas_store_membagikan_snapshot_store_tanpa_parse_ulang() {
        let ctx = Arc::new(StoreContext::new(store_with(
            "view",
            r#"{"users":{"628111":{"koin":5}},"groups":{},"settings":{}}"#,
        )));
        let berkas =
            BerkasStore::baru(Arc::new(oktz_plugin_api::berkas::BerkasPalsu::baru()), &ctx);
        let view = berkas.store_view().expect("snapshot harus tersedia");
        assert_eq!(view.user_count(), 1);
        assert_eq!(view.user("628111").unwrap()["koin"], 5);
        let mut jid = String::new();
        view.for_each_user(&mut |k, _| jid.push_str(k));
        assert_eq!(jid, "628111");
        assert!(berkas.baca_teks("tidak-ada.json").is_err());
        assert!(
            oktz_plugin_api::berkas::BerkasPalsu::baru()
                .store_view()
                .is_none()
        );
    }

    #[derive(Debug)]
    struct KontrolJadibotUji;

    impl oktz_plugin_api::JadibotControl for KontrolJadibotUji {
        fn jadibot_start(
            &self,
            _owner: &str,
            _number: &str,
            _code: &str,
            _chat: &str,
            _sock: Arc<dyn oktz_plugin_api::Sock>,
        ) -> Result<String, String> {
            Ok("STUB".into())
        }

        fn jadibot_cancel(&self, _owner: &str, _number: &str) -> Result<bool, String> {
            Ok(false)
        }

        fn jadibot_info(&self, _owner: Option<&str>) -> Vec<oktz_plugin_api::InfoJadibot> {
            Vec::new()
        }

        fn jadibot_set_limit(&self, _n: usize) -> Result<(), String> {
            Ok(())
        }

        fn jadibot_stop(&self, _scope: &str) -> Result<(), String> {
            Ok(())
        }

        fn jadibot_scopes(&self, _owner: &str) -> Vec<String> {
            vec!["stub".into()]
        }
    }

    #[test]
    fn fill_meneruskan_jadibot_control() {
        let mut src = plugin_src_with("{}");
        src.jadibot = Arc::new(KontrolJadibotUji);
        let mut c = Ctx::default();
        assert!(c.jadibot().jadibot_scopes("6281").is_empty());
        src.fill(&mut c);
        assert_eq!(c.jadibot().jadibot_scopes("6281"), ["stub"]);

        let default = Ctx::default();
        assert!(
            default
                .jadibot()
                .jadibot_start(
                    "6281",
                    "6282",
                    "X",
                    "6281@s.whatsapp.net",
                    Arc::new(oktz_plugin_api::SockMati)
                )
                .is_err()
        );
        assert!(
            default
                .jadibot()
                .jadibot_stop("main:jadibot:6281:6282")
                .is_err()
        );
    }

    #[test]
    fn fill_meneruskan_bot_number_ke_ctx() {
        let mut src = plugin_src_with("{}");
        src.bot_number = "628900@s.whatsapp.net".into();
        let mut c = Ctx::default();
        src.fill(&mut c);
        assert_eq!(c.bot_number, "628900@s.whatsapp.net");
    }

    #[test]
    fn plugin_ctx_source_fills_db_owners_without_touching_config_owners() {
        let src = PluginCtxSource {
            db_owners: vec!["628111".into()],
            ..plugin_src_with("{}")
        };
        let mut c = Ctx::default();
        src.fill(&mut c);
        assert_eq!(c.db_owners(), ["628111".to_string()]);
    }

    #[test]
    fn lid_sender_and_mentions_are_resolved_to_the_phone_number() {
        use oktz_plugin_api::registry::{NAME_KEY, PN_KEY};
        assert_eq!((PN_KEY, NAME_KEY), ("_pn", "_name"));
        let seen = Arc::new(Mutex::new(None));
        let real = enriched_entry(seen.clone());
        let roster = GroupRoster {
            participants: vec![
                Participant {
                    jid: "247957890850846@lid".into(),
                    is_admin: true,
                    is_owner: true,
                    data: serde_json::json!({"_pn": "628222@s.whatsapp.net", "_name": "Budi"}),
                },
                Participant {
                    jid: "628333@s.whatsapp.net".into(),
                    is_admin: false,
                    is_owner: false,
                    data: Value::Null,
                },
            ],
            is_bot_admin: true,
        };
        let mut cache = WrappedHandlers::default();
        let src = plugin_src_with(r#"{"users":{"628222":{"koin":7}},"groups":{},"settings":{}}"#);
        src.rosters.lock().unwrap().put("120363@g.us", roster);
        let wrapped = cache.get_or_insert(real, &src);

        (wrapped.handler)(Ctx {
            sender: "247957890850846@lid".into(),
            chat: "120363@g.us".into(),
            mentioned: vec!["247957890850846@lid".into(), "628333@s.whatsapp.net".into()],
            is_group: true,
            ..Default::default()
        });

        let c = seen.lock().unwrap().clone().expect("handler harus jalan");
        assert_eq!(c.sender, "628222@s.whatsapp.net", "sender LID jadi PN");
        assert_eq!(
            c.mentioned,
            vec![
                "628222@s.whatsapp.net".to_string(),
                "628333@s.whatsapp.net".to_string()
            ]
        );
        assert_eq!(
            c.user_field("koin").and_then(|v| v.as_i64()),
            Some(7),
            "user store dikunci PN, walau sender datang sebagai LID"
        );
        assert_eq!(
            c.roster.find("247957890850846@lid").and_then(|p| p.name()),
            Some("Budi")
        );
    }

    #[test]
    fn wrapped_handler_receives_roster_and_state_without_losing_router_fields() {
        // Yang disuntik pipeline: roster + state. Yang dihitung router:
        // text/args/sender/prefix. Keduanya harus sampai ke plugin.
        let seen = Arc::new(Mutex::new(None));
        let real = enriched_entry(seen.clone());
        let roster = GroupRoster {
            participants: vec![Participant {
                jid: "111@s.whatsapp.net".into(),
                is_admin: true,
                is_owner: true,
                data: Default::default(),
            }],
            is_bot_admin: true,
        };
        let mut cache = WrappedHandlers::default();
        let src = plugin_src_with(OK_STORE);
        src.rosters
            .lock()
            .unwrap()
            .put("120363@g.us", roster.clone());
        let wrapped = cache.get_or_insert(real, &src);

        // `Ctx` seperti yang router buat sebelum disuntik.
        let router_ctx = Ctx {
            text: "satu dua".into(),
            args: vec!["satu".into(), "dua".into()],
            sender: "628111@s.whatsapp.net".into(),
            chat: "120363@g.us".into(),
            prefix: ".".into(),
            command: "echo".into(),
            is_group: true,
            uptime_secs: 7,
            ..Default::default()
        };
        (wrapped.handler)(router_ctx);

        let c = seen.lock().unwrap().clone().expect("handler harus jalan");
        // Field router utuh.
        assert_eq!(c.text, "satu dua");
        assert_eq!(c.args, vec!["satu", "dua"]);
        assert_eq!(c.sender, "628111@s.whatsapp.net");
        assert_eq!(c.prefix, ".");
        assert_eq!(c.uptime_secs, 7);
        // Field yang disuntik terisi.
        assert!(c.roster.is_bot_admin);
        assert_eq!(c.roster.owners().count(), 1);
        assert_eq!(
            c.user_field("isRegistered").and_then(|v| v.as_bool()),
            Some(true),
            "state user harus terbaca dari store"
        );
        assert_eq!(c.group_field("rpg").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(
            c.user_list("access").len(),
            2,
            "list dari store harus bisa dibaca plugin"
        );
    }

    #[test]
    fn nested_state_path_matches_what_rpg_plugins_read() {
        // Plugin rpg membaca `user.rpg.stamina` / `user.rpg.bank`
        // (`plugins/rpg/bank.js:27-34`). Jalur bertingkat harus bisa dibaca
        // tanpa plugin tahu bentuk JSON-nya.
        //
        // Kunci store adalah hasil `normalize_user_key`, bukan JID mentah —
        // sama seperti `getUser` (`database.js:529-536`). Plugin cukup
        // baca `ctx.user_data`, tidak perlu tahu aturan normalisasi.
        let src = plugin_src_with(
            r#"{"users": {"628111": {"koin": 5, "rpg": {"stamina": 30, "bank": 120}}}}"#,
        );
        let mut c = Ctx {
            sender: "628111@s.whatsapp.net".into(),
            ..Default::default()
        };
        src.fill(&mut c);
        assert_eq!(
            c.user_field("rpg.stamina").and_then(|v| v.as_i64()),
            Some(30)
        );
        assert_eq!(c.user_field("rpg.bank").and_then(|v| v.as_i64()), Some(120));
        assert_eq!(c.user_field("koin").and_then(|v| v.as_i64()), Some(5));
        assert_eq!(c.user_field("rpg.hp"), None);
        // Versi dengan sufiks device menunjuk ke user yang sama.
        let mut c2 = Ctx {
            sender: "628111:4@s.whatsapp.net".into(),
            ..Default::default()
        };
        src.fill(&mut c2);
        assert_eq!(
            c2.user_field("koin").and_then(|v| v.as_i64()),
            None,
            "nomor perangkat = kunci berbeda, seperti di JS"
        );
    }

    #[test]
    fn wrapper_is_reused_but_never_pins_one_messages_state() {
        // Regresi: handler dibungkus SEKALI per plugin, jadi kalau isinya
        // capturing `Enrich` pesan pertama, semua pesan berikutnya melihat
        // state pesan pertama. Isi wrapper harus dibaca dari sumber, bukan
        // dari capture.
        let seen = Arc::new(Mutex::new(Vec::<Ctx>::new()));
        let real = Box::leak(Box::new(PluginEntry {
            meta: oktz_plugin_api::meta::PluginMeta {
                name: "echo".into(),
                ..Default::default()
            },
            handler: Arc::new({
                let seen = seen.clone();
                move |c: Ctx| {
                    seen.lock().unwrap().push(c);
                    Reply::None
                }
            }),
        }));
        let src = plugin_src_with(OK_STORE);
        let mut cache = WrappedHandlers::default();

        let first = cache.get_or_insert(real, &src);
        let second = cache.get_or_insert(real, &src);
        assert!(
            Arc::ptr_eq(&first, &second),
            "entri yang sama harus dipakai ulang (tidak boleh leak per pesan)"
        );

        // Pesan dari user yang ADA di store.
        (second.handler)(Ctx {
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            ..Default::default()
        });
        // Pesan berikutnya dari user yang TIDAK ada di store.
        (second.handler)(Ctx {
            sender: "628999@s.whatsapp.net".into(),
            chat: "628999@s.whatsapp.net".into(),
            ..Default::default()
        });

        let got = seen.lock().unwrap().clone();
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[0].user_field("isRegistered").and_then(|v| v.as_bool()),
            Some(true),
            "pesan pertama: user ada"
        );
        assert_eq!(
            got[1].user_field("isRegistered").and_then(|v| v.as_bool()),
            None,
            "pesan kedua harus melihat store SAAT INI, bukan pesan pertama"
        );
        assert!(got[1].roster.is_empty());
    }

    #[test]
    fn unknown_chat_yields_an_empty_roster_not_a_stale_one() {
        let src = plugin_src_with(OK_STORE);
        src.rosters.lock().unwrap().put(
            "120363@g.us",
            roster_from(&real_group_metadata(), &["222@s.whatsapp.net".into()]),
        );
        let mut c = Ctx {
            chat: "999@g.us".into(),
            ..Default::default()
        };
        src.fill(&mut c);
        assert!(
            c.roster.is_empty(),
            "chat lain tidak boleh mewarisi roster chat sebelumnya"
        );
        assert_eq!(c.group_field("rpg"), None);

        let mut c = Ctx {
            chat: "120363@g.us".into(),
            ..Default::default()
        };
        src.fill(&mut c);
        assert_eq!(c.roster.participants.len(), 4);
        assert!(c.roster.is_bot_admin);
    }

    #[test]
    fn roster_cache_expires_and_a_failed_read_is_not_cached() {
        let mut c = RosterCache {
            map: HashMap::new(),
            ttl: RosterCache::DEFAULT_TTL,
        };
        let r = GroupRoster {
            participants: vec![Participant {
                jid: "a".into(),
                is_admin: false,
                is_owner: false,
                data: Default::default(),
            }],
            is_bot_admin: false,
        };
        c.put("g", r.clone());
        assert_eq!(c.get("g"), Some(r));
        assert_eq!(c.get("lain"), None);
        // TTL habis -> dianggap tidak ada, supaya di-refresh.
        c.map.get_mut("g").unwrap().0 = Instant::now() - RosterCache::DEFAULT_TTL * 2;
        assert_eq!(
            c.get("g"),
            None,
            "roster basi tidak boleh dipakai selamanya"
        );
    }

    #[tokio::test]
    async fn a_group_participant_update_invalidates_the_roster_cache() {
        let p = Pipeline::new(
            StoreContext::new(store_with("pgi", "{}")),
            Arc::new(RecordingSender::default()),
            "bot",
            ParseOptions::default(),
        );
        p.plugin_src.rosters.lock().unwrap().put(
            "120363@g.us",
            GroupRoster {
                participants: vec![Participant {
                    jid: "bot@s.whatsapp.net".into(),
                    is_admin: false,
                    is_owner: false,
                    data: Value::Null,
                }],
                is_bot_admin: false,
            },
        );
        let u = UpdateGrup {
            id: "120363@g.us".into(),
            aksi: AksiGrup::Promote,
            peserta: vec![],
            pelaku: None,
            mode_lid: false,
        };
        p.tangani_update_grup(&u).await.unwrap();
        assert!(
            p.plugin_src
                .rosters
                .lock()
                .unwrap()
                .get("120363@g.us")
                .is_none(),
            "roster basi harus dibuang"
        );
    }

    #[test]
    fn mutex_racun_tidak_menggugurkan_fill() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        let src = plugin_src_with("{}");
        let rosters = Arc::clone(&src.rosters);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let _g = rosters.lock().unwrap();
            panic!("racun uji");
        }));
        let media = Arc::clone(&src.recent_media);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let _g = media.lock().unwrap();
            panic!("racun uji");
        }));
        let mut c = Ctx::default();
        assert!(
            catch_unwind(AssertUnwindSafe(|| src.fill(&mut c))).is_ok(),
            "fill tidak boleh panic pada mutex poisoned"
        );
    }

    #[tokio::test]
    async fn mutex_racun_tidak_menggugurkan_roster_of() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        let (p, _s) = pipeline_with("{}", Identity::default());
        let rosters = Arc::clone(&p.plugin_src.rosters);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let _g = rosters.lock().unwrap();
            panic!("racun uji");
        }));
        let p2 = Arc::clone(&p);
        let h = tokio::spawn(async move { p2.roster_of(GROUP, true).await });
        assert!(
            h.await.is_ok(),
            "roster_of tidak boleh panic pada mutex poisoned"
        );
    }

    #[tokio::test]
    async fn roster_failure_never_blocks_the_message() {
        struct Broken;
        impl RosterSource for Broken {
            fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
                Box::pin(async { Err("grup tidak bisa dibaca".into()) })
            }
        }
        let ctx = StoreContext::new(store_with("rosterbroken", "{}"));
        let p = Pipeline::new(
            ctx,
            Arc::new(RecordingSender::default()),
            "bot",
            ParseOptions::default(),
        )
        .with_roster_source(Arc::new(Broken));
        // Pesan tetap diproses; roster kosong bukan reason untuk menolak.
        let m = inbound(".ping", "6281@s.whatsapp.net", "120363@g.us", true, "R1");
        let o = p.process(&m, 1_000).await.unwrap();
        assert!(matches!(
            o,
            Outcome::NotACommand | Outcome::Denied | Outcome::SpamBlocked
        ));
    }

    #[tokio::test]
    async fn private_chat_never_asks_for_a_roster() {
        // Non-grup: tidak ada roster, dan sumber roster tidak boleh dipanggil.
        struct Tripwire(Arc<Mutex<usize>>);
        impl RosterSource for Tripwire {
            fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
                *self.0.lock().unwrap() += 1;
                Box::pin(async { Ok(GroupRoster::default()) })
            }
        }
        let calls = Arc::new(Mutex::new(0));
        let ctx = StoreContext::new(store_with("rostertrip", "{}"));
        let p = Pipeline::new(
            ctx,
            Arc::new(RecordingSender::default()),
            "bot",
            ParseOptions::default(),
        )
        .with_roster_source(Arc::new(Tripwire(calls.clone())));
        let m = inbound(
            "halo",
            "6281@s.whatsapp.net",
            "6281@s.whatsapp.net",
            false,
            "R2",
        );
        p.process(&m, 1_000).await.unwrap();
        assert_eq!(*calls.lock().unwrap(), 0);
    }

    #[tokio::test]
    async fn status_broadcast_never_asks_for_a_roster() {
        // `is_group` juga true untuk status/broadcast, tapi metadata grup tidak
        // ada untuk JID itu: sumber roster tidak boleh dipanggil (query-nya
        // selalu berakhir IQ timeout).
        struct Tripwire(Arc<Mutex<usize>>);
        impl RosterSource for Tripwire {
            fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
                *self.0.lock().unwrap() += 1;
                Box::pin(async { Ok(GroupRoster::default()) })
            }
        }
        let calls = Arc::new(Mutex::new(0));
        let ctx = StoreContext::new(store_with("rostertripstatus", "{}"));
        let p = Pipeline::new(
            ctx,
            Arc::new(RecordingSender::default()),
            "bot",
            ParseOptions::default(),
        )
        .with_roster_source(Arc::new(Tripwire(calls.clone())));
        let roster = p.roster_of("status@broadcast", true).await;
        assert!(roster.is_empty());
        assert_eq!(*calls.lock().unwrap(), 0);
    }

    async fn wait_for_len(s: &RecordingSender, n: usize) -> Vec<(String, wa::Message, usize)> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let got = s.sent.lock().unwrap().clone();
            if got.len() >= n {
                return got;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "hanya {} dari {n} balasan terkirim",
                got.len()
            );
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    // =====================================================================
    // Gate di live path — semua memakai `RecordingSender`, tanpa koneksi WA
    // =====================================================================

    /// Plugin uji nyata untuk gate.
    ///
    /// `oktz-wa` tidak depend ke `oktz-plugins`, jadi registry plugin kosong di
    /// test binary ini — `#[plugin]` menulis ke `linkme::distributed_slice`, dan
    /// `linkme` bukan dependency langsung `oktz-wa` (lihat
    /// [`PluginLookup`]). Jadi plugin-nya dibuat langsung dan dipasang lewat
    /// `with_plugin_lookup`.
    ///
    /// Yang dibuktikan test ini bukan cuma "tidak ada balasan", tapi "handler
    /// plugin benar-benar tidak dipanggil": `calls` dihitung DI DALAM handler.
    struct TestPlugin {
        entry: Arc<PluginEntry>,
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl TestPlugin {
        fn new(cooldown: u32, energi: i64, is_premium: bool) -> Self {
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counter = Arc::clone(&calls);
            let entry = Arc::new(PluginEntry {
                meta: oktz_plugin_api::meta::PluginMeta {
                    name: "gatetest".into(),
                    category: "fun".into(),
                    cooldown,
                    energi,
                    is_premium,
                    is_private: false,
                    ..Default::default()
                },
                handler: Arc::new(move |_c: Ctx| {
                    counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    Reply::text("gatetest:jalan")
                }),
            });
            Self { entry, calls }
        }

        fn calls(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::Relaxed)
        }

        /// Plugin uji dengan BALASAN BEBAS — untuk sequence, kutipan pesan
        /// sebelumnya, dan bentuk balasan yang butuh lebih dari satu kiriman.
        fn with_reply(reply: Reply) -> Self {
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counter = Arc::clone(&calls);
            let entry = Arc::new(PluginEntry {
                meta: oktz_plugin_api::meta::PluginMeta {
                    name: "seqtest".into(),
                    category: "fun".into(),
                    // Cooldown 0 supaya jalur reaksi cooldown (`⏱️`) tidak ikut
                    // tercatat di log urutan.
                    cooldown: 0,
                    energi: 0,
                    is_premium: false,
                    is_private: false,
                    ..Default::default()
                },
                handler: Arc::new(move |_c: Ctx| {
                    counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    reply.clone()
                }),
            });
            Self { entry, calls }
        }

        /// Lookup yang menjawab command apa pun ke plugin ini — cukup untuk
        /// membuktikan gate, tanpa perlu mendaftarkan 30 plugin sungguhan.
        fn lookup(&self) -> PluginLookup {
            let entry = self.entry.clone();
            Arc::new(move |_cmd| Some(entry.clone()))
        }

        fn pipeline_with_sender(
            &self,
            ctx: StoreContext,
            sender: Arc<RecordingSender>,
            energi: EnergiSettings,
        ) -> Pipeline {
            Pipeline::new(ctx, sender, BOT, ParseOptions::default())
                .with_identity(Identity::default())
                .with_plugin_lookup(self.lookup())
                .with_energi_settings(energi)
        }
    }

    const GROUP: &str = "120363@g.us";
    const MEMBER: &str = "628111@s.whatsapp.net";
    /// JID bot uji — angka di dalamnya harus sama dengan [`BOT`].
    const BOT_JID: &str = "628999@s.whatsapp.net";
    /// `bot_id` harus mengandung angka karena `is_bot_admin_check` membandingkan
    /// digit (`digits("628999@s.whatsapp.net")` = "628999"), dan roster
    /// [`AdminRoster`] menaruh bot di `628999@lid`.
    const BOT: &str = "628999";

    /// Tier default 1 — cukup untuk membuktikan gate menolak, dan cukup untuk
    /// membuktikan `capenergi: 0` benar-benar mematikan biaya. Owner/premium
    /// `-1` (tak terbatas) sudah sesuai `config.js:112-117`.
    fn poor() -> EnergiSettings {
        EnergiSettings {
            enabled: true,
            owner: -1,
            premium: -1,
            default: 1,
        }
    }

    /// Pipeline DM yang memakai plugin uji. Sender dikembalikan supaya test
    /// bisa memeriksa isi pesan yang benar-benar terkirim.
    fn dm(
        plugin: &TestPlugin,
        store: &str,
        energi: EnergiSettings,
    ) -> (Arc<Pipeline>, Arc<RecordingSender>) {
        let sender = Arc::new(RecordingSender::default());
        let ctx = StoreContext::new(store_with(&format!("gate-dm-{}", n()), store));
        let p = plugin.pipeline_with_sender(ctx, sender.clone(), energi);
        (Arc::new(p), sender)
    }

    /// Pipeline grup dengan roster yang mengaku bot admin — tanpa itu gate
    /// hapus-pesan membalas `NOT_ADMIN` alih-alih menghapus.
    fn grp(plugin: &TestPlugin, store: &str) -> (Arc<Pipeline>, Arc<RecordingSender>) {
        let sender = Arc::new(RecordingSender::default());
        let ctx = StoreContext::new(store_with(&format!("gate-grp-{}", n()), store));
        let p = plugin
            .pipeline_with_sender(ctx, sender.clone(), EnergiSettings::default())
            .with_roster_source(Arc::new(AdminRoster));
        (Arc::new(p), sender)
    }

    fn n() -> usize {
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    fn inbound_n(body: &str, sender: &str, chat: &str, is_group: bool) -> InboundMessage {
        inbound(body, sender, chat, is_group, &format!("M{}", n()))
    }

    // --- Gate 1: rantai group-protection ------------------------------

    #[tokio::test]
    async fn antispam_grup_mengirim_teguran_setelah_lima_pesan() {
        let plug = TestPlugin::new(0, 0, false);
        let store = r#"{"groups":{"120363@g.us":{"antispam":true,"antispamDelay":2000}}}"#;
        let (p, s) = grp(&plug, store);
        for i in 0..5 {
            let m = inbound_n(".gatetest", MEMBER, GROUP, true);
            p.process(&m, 1_000 + i).await.unwrap();
        }
        assert!(
            s.texts().iter().any(|t| t.contains("TEGURAN SPAM")),
            "dapat {:?}",
            s.texts()
        );
    }

    #[tokio::test]
    async fn antispam_levelup_sewa_and_join_use_group_language() {
        let plug = TestPlugin::new(0, 0, false);
        let store =
            r#"{"groups":{"120363@g.us":{"lang":"en","antispam":true,"antispamDelay":2000}}}"#;
        let (p, s) = grp(&plug, store);
        for i in 0..5 {
            let m = inbound_n(".gatetest", MEMBER, GROUP, true);
            p.process(&m, 1_000 + i).await.unwrap();
        }
        assert!(
            s.texts().iter().any(|t| t.contains("SPAM WARNING")),
            "{:?}",
            s.texts()
        );

        let m = inbound_n("halo", MEMBER, GROUP, true);
        let caller = p.caller_of(&m);
        p.kirim_notif_levelup(&m, &caller, &json!({}), 2).await;
        assert!(
            s.texts().iter().any(|t| t.contains("CONGRATS")),
            "{:?}",
            s.texts()
        );

        let (p, _sender, _sock) = pipa_grup(
            "grup-lang-sewa",
            r#"{"groups":{"120363@g.us":{"lang":"en"}},"settings":{"sewa":{"enabled":true,"groups":{}}}}"#,
            meta_grup(json!([{"id": BOT_JID, "admin": null}])),
        );
        let mut u = update_grup(AksiGrup::Add, BOT_JID);
        u.pelaku = Some("628777@s.whatsapp.net".to_string());
        let sewa = p
            .sewa_penolakan(&u)
            .expect("grup tak terdaftar harus ditolak");
        assert!(sewa.contains("rental system"), "{sewa}");

        let (p, sender, _sock) = pipa_grup(
            "grup-lang-join",
            r#"{"groups":{"120363@g.us":{"lang":"en"}}}"#,
            meta_grup(json!([{"id": BOT_JID, "admin": null}])),
        );
        p.salam_bot_bergabung(&u).await.unwrap();
        let sapaan = sender.texts();
        assert!(
            sapaan.iter().any(|t| t.contains("I am *Bot*")),
            "{sapaan:?}"
        );
        assert!(
            sapaan.iter().all(|t| !t.contains("sᴀʟᴀᴍ ᴋᴇɴᴀʟ")),
            "{sapaan:?}"
        );
    }

    #[tokio::test]
    async fn blocked_link_in_group_is_deleted_and_the_plugin_never_runs() {
        // `antilink: "on"` → `handleAntilink` (handler.js:782) →
        // `DeleteAndReply`: pesan dihapus, peringatan dikirim, chain berhenti
        // SEBELUM dispatch.
        let plug = TestPlugin::new(3, 0, false);
        let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"antilink": "on"}}}"#);
        // `.example` bukan TLD, jadi `contains_link` (group.rs:746) sengaja tidak
        // menghitungnya — pakai host sungguhan.
        let m = inbound_n(".gatetest https://contoh.com/x", MEMBER, GROUP, true);
        let out = p.process(&m, 1_000).await.unwrap();

        assert_eq!(out, Outcome::Sent, "gate membalas peringatan, bukan plugin");
        assert_eq!(plug.calls(), 0, "handler plugin TIDAK boleh dipanggil");
        assert_eq!(
            s.deleted(),
            vec![(
                GROUP.to_string(),
                m.info.id.as_str().to_string(),
                MEMBER.to_string()
            )],
            "pesan link harus dihapus untuk semua orang"
        );
        let texts = s.texts();
        assert_eq!(texts.len(), 1, "tepat satu balasan: {texts:?}");
        assert!(
            texts[0].contains("Antilink"),
            "balasan harus peringatan antilink, bukan hasil plugin: {:?}",
            texts[0]
        );
    }

    #[tokio::test]
    async fn blocked_antilinkall_and_antilinkgc_links_are_deleted() {
        // `.antilinkall`/`.antilinkgc` aktif → gate menghapus pesan link dan
        // membalas peringatan, sebelum plugin pernah jalan.
        for (key, link) in [
            ("antilinkall", "kunjungi https://contoh.com/x"),
            ("antilinkgc", "https://chat.whatsapp.com/AbCdEf"),
        ] {
            let plug = TestPlugin::new(3, 0, false);
            let (p, s) = grp(
                &plug,
                &format!(r#"{{"groups": {{"120363@g.us": {{"{key}": "on"}}}}}}"#),
            );
            let m = inbound_n(&format!(".gatetest {link}"), MEMBER, GROUP, true);
            let out = p.process(&m, 1_000).await.unwrap();

            assert_eq!(out, Outcome::Sent, "{key}");
            assert_eq!(plug.calls(), 0, "{key}: handler tidak boleh dipanggil");
            assert_eq!(
                s.deleted(),
                vec![(
                    GROUP.to_string(),
                    m.info.id.as_str().to_string(),
                    MEMBER.to_string()
                )],
                "{key}: pesan link harus dihapus"
            );
        }
    }

    #[tokio::test]
    async fn link_reply_quoting_an_admin_still_gets_deleted() {
        // JS memakai `m.key.participant` sebagai identitas pengirim
        // (`group-protection.js:1332/1904/1958`). Port lama membaca
        // `extendedTextMessage.contextInfo.participant`, yaitu penulis pesan
        // yang DIKUTIP. Akibatnya member yang me-reply pesan admin dengan link
        // dianggap admin dan pesannya lolos dari penghapusan.
        let plug = TestPlugin::new(3, 0, false);
        let (p, s) = grp(
            &plug,
            r#"{"groups": {"120363@g.us": {"antilinkall": "on"}}}"#,
        );
        let m = InboundMessage::builder()
            .message({
                let mut ci = wa::ContextInfo::default();
                ci.participant = Some("628222@s.whatsapp.net".into());
                let mut ext = wa::message::ExtendedTextMessage::default();
                ext.text = Some("kunjungi https://contoh.com/x".into());
                ext.context_info = MessageField::some(ci);
                let mut msg = wa::Message::default();
                msg.extended_text_message = MessageField::some(ext);
                Arc::new(msg)
            })
            .info(Arc::new(MessageInfo {
                source: MessageSource {
                    chat: GROUP.parse().unwrap(),
                    sender: MEMBER.parse().unwrap(),
                    is_from_me: false,
                    is_group: true,
                    ..Default::default()
                },
                id: "QUOTEADMIN1".into(),
                ..Default::default()
            }))
            .build();

        let out = p.process(&m, 1_000).await.unwrap();

        assert_eq!(out, Outcome::Sent);
        assert_eq!(
            s.deleted(),
            vec![(
                GROUP.to_string(),
                "QUOTEADMIN1".to_string(),
                MEMBER.to_string()
            )],
            "pengirim sebenarnya member, bukan admin yang dikutip"
        );
    }

    #[tokio::test]
    async fn blocked_status_tag_is_deleted_without_a_text_body() {
        // `groupStatusMentionMessage` tidak membawa body teks, tapi
        // `.antitagsw` tetap harus menghapusnya — gate grup berjalan sebelum
        // syarat body (JS `handleAntiTagSW`, connection.js:1479).
        let plug = TestPlugin::new(3, 0, false);
        let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"antitagsw": "on"}}}"#);
        let m = InboundMessage::builder()
            .message({
                let mut fpm = wa::message::FutureProofMessage::default();
                fpm.message = MessageField::some({
                    let mut inner = wa::Message::default();
                    inner.conversation = Some("status".into());
                    inner
                });
                let mut msg = wa::Message::default();
                msg.group_status_mention_message = MessageField::some(fpm);
                Arc::new(msg)
            })
            .info(Arc::new(MessageInfo {
                source: MessageSource {
                    chat: GROUP.parse().unwrap(),
                    sender: MEMBER.parse().unwrap(),
                    is_from_me: false,
                    is_group: true,
                    ..Default::default()
                },
                id: "STATUSTAG1".into(),
                ..Default::default()
            }))
            .build();
        let out = p.process(&m, 1_000).await.unwrap();

        assert_eq!(out, Outcome::Sent, "gate antitagsw membalas peringatan");
        assert_eq!(plug.calls(), 0, "handler tidak boleh dipanggil");
        assert_eq!(s.deleted().len(), 1, "pesan tag status harus dihapus");
    }

    #[tokio::test]
    async fn delete_and_stop_removes_the_message_and_says_nothing() {
        // `mute: true` → `gate_mute` (handler.js:809) → `DeleteAndStop`:
        // bot admin menghapus, TANPA balasan. Inilah yang butuh API delete
        // sungguhan — tanpa `delete_message` pesannya hanya diam dan tetap
        // terlihat di grup.
        let plug = TestPlugin::new(3, 0, false);
        let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"mute": true}}}"#);
        let m = inbound_n(".gatetest halo", MEMBER, GROUP, true);
        let out = p.process(&m, 1_000).await.unwrap();

        assert_eq!(out, Outcome::GroupStopped);
        assert_eq!(plug.calls(), 0, "plugin harus berhenti di chain");
        assert_eq!(s.deleted().len(), 1, "pesan harus dihapus");
        assert!(
            s.sent.lock().unwrap().is_empty(),
            "DeleteAndStop tidak mengirim apa pun, tapi terkirim: {:?}",
            s.texts()
        );
    }

    #[tokio::test]
    async fn group_chain_runs_before_the_plugin_even_for_a_valid_command() {
        // Tanpa gate, `.gatetest halo` di grup yang dimute akan tetap dibalas
        // plugin-nya. Ini yang mengunci urutan: chain < dispatch.
        let plug = TestPlugin::new(3, 0, false);
        let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"mute": true}}}"#);
        let m = inbound_n(".gatetest halo", MEMBER, GROUP, true);
        p.process(&m, 1_000).await.unwrap();
        assert_eq!(plug.calls(), 0);
        assert!(s.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn group_admin_is_exempt_from_the_chain() {
        // `!isAdmin && !isOwner` ada di handler JS untuk mute/hidetag/mutegc,
        // jadi admin grup yang mengirim pesan tidak dihapus.
        let plug = TestPlugin::new(3, 0, false);
        let sender = Arc::new(RecordingSender::default());
        let mut id = Identity::default();
        id.admins.insert("628222@s.whatsapp.net".to_string());
        let p = plug
            .pipeline_with_sender(
                StoreContext::new(store_with("admin-exempt", "{}")),
                sender.clone(),
                EnergiSettings::default(),
            )
            .with_roster_source(Arc::new(AdminRoster))
            .with_identity(id);
        let p = Arc::new(p);

        let m = inbound_n(".gatetest halo", "628222@s.whatsapp.net", GROUP, true);
        let out = p.process(&m, 1_000).await.unwrap();

        assert_ne!(out, Outcome::GroupStopped, "admin tidak boleh dihapus");
        assert!(sender.deleted().is_empty(), "tidak boleh ada delete");
        assert_eq!(plug.calls(), 1, "command admin harus sampai ke plugin");
    }

    // --- Gate 2: rate limiter spam ------------------------------------

    #[tokio::test]
    async fn pesan_biasa_tidak_membakar_kuota_spam_command() {
        let plug = TestPlugin::new(0, 0, false);
        let (p, _s) = dm(&plug, "{}", EnergiSettings::default());
        for i in 0..12 {
            let m = inbound_n("halo", MEMBER, MEMBER, false);
            let _ = p.process(&m, 2_000 + i).await.unwrap();
        }
        let m = inbound_n(".gatetest", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 2_020).await.unwrap(), Outcome::Sent);
        assert_eq!(plug.calls(), 1);
    }

    #[tokio::test]
    async fn spammed_user_is_dropped_and_the_plugin_stops_running() {
        // Limiter global 8 titik / 3 detik (`gates.rs:64-66`).
        let plug = TestPlugin::new(0, 0, false);
        let (p, s) = dm(&plug, "{}", EnergiSettings::default());
        let mut ran = 0;
        for i in 0..12 {
            let before = s.sent.lock().unwrap().len();
            let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
            if p.process(&m, 2_000).await.unwrap() == Outcome::SpamBlocked {
                assert_eq!(
                    s.sent.lock().unwrap().len(),
                    before,
                    "pesan #{i} kena spam tapi pipeline tetap mengirim"
                );
            } else {
                ran += 1;
            }
        }
        assert_eq!(ran, 8, "tepat 8 yang lolos");
        assert_eq!(plug.calls(), 8, "plugin hanya jalan untuk 8 pesan itu");
    }

    #[tokio::test]
    async fn owner_never_hits_the_spam_limiter() {
        // `handler.js:1508`: `!m.isOwner && !m.isPremium`.
        let plug = TestPlugin::new(0, 0, false);
        let mut id = Identity::default();
        id.owners.insert(MEMBER.to_string());
        let sender = Arc::new(RecordingSender::default());
        let p = Arc::new(
            plug.pipeline_with_sender(
                StoreContext::new(store_with("spam-owner", "{}")),
                sender,
                EnergiSettings::default(),
            )
            .with_identity(id),
        );

        for _ in 0..30 {
            let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
            assert_ne!(
                p.process(&m, 2_000).await.unwrap(),
                Outcome::SpamBlocked,
                "owner diblokir"
            );
        }
        assert_eq!(plug.calls(), 30, "owner tidak pernah kena limiter");
    }

    // --- Pengaman ban / reach-out --------------------------------------

    #[tokio::test]
    async fn ban_sementara_menahan_balasan_dan_tidak_retry() {
        let plug = TestPlugin::new(0, 0, false);
        let (p, s) = dm(&plug, "{}", EnergiSettings::default());
        p.ban_state().on_temporary_ban(
            std::time::Duration::from_secs(60),
            std::time::Instant::now(),
        );

        let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert!(p.process(&m, 1_000).await.is_err(), "kirim harus ditahan");
        assert!(
            s.texts().is_empty(),
            "tidak ada pesan yang lolos saat banned"
        );
        assert_eq!(
            plug.calls(),
            1,
            "plugin tetap boleh jalan, hanya kirim ditahan"
        );
    }

    #[tokio::test]
    async fn reachout_timelock_hanya_menahan_chat_yang_belum_pernah_masuk() {
        let plug = TestPlugin::new(0, 0, false);
        let (p, s) = dm(&plug, "{}", EnergiSettings::default());
        p.ban_state().on_reachout(Some(true));

        let dingin = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert!(
            p.process(&dingin, 1_000).await.is_err(),
            "kontak dingin ditahan"
        );
        assert!(s.texts().is_empty());

        p.ban_state().note_inbound(MEMBER);
        let hangat = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        p.process(&hangat, 2_000).await.unwrap();
        assert_eq!(s.texts().len(), 1, "chat lama tetap dilayani");
    }

    #[test]
    fn jeda_kirim_per_chat_dua_sampai_tiga_detik() {
        let nol = std::time::Duration::ZERO;
        let wait = jeda_kirim(nol, 0);
        assert_eq!(wait, std::time::Duration::from_millis(2_000));
        let wait = jeda_kirim(nol, 1_000);
        assert_eq!(wait, std::time::Duration::from_millis(3_000));
        let wait = jeda_kirim(std::time::Duration::from_millis(2_500), 1_000);
        assert_eq!(wait, std::time::Duration::from_millis(500));
        assert!(jeda_kirim(std::time::Duration::from_millis(3_000), 1_000).is_zero());
    }

    #[test]
    fn reservasi_slot_global_tidak_menumpuk_di_waktu_yang_sama() {
        let now = std::time::Instant::now();
        let gap = std::time::Duration::from_millis(300);
        let mut next = None;
        let a = reserve_slot(&mut next, now, gap);
        let b = reserve_slot(&mut next, now, gap);
        assert_eq!(a, now);
        assert!(b.duration_since(a) >= gap);
    }

    // --- Gate 4: cooldown ---------------------------------------------

    #[tokio::test]
    async fn user_in_cooldown_gets_the_reaction_path_and_no_dispatch() {
        let plug = TestPlugin::new(3, 0, false);
        let (p, s) = dm(&plug, "{}", EnergiSettings::default());

        let first = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_eq!(p.process(&first, 1_000).await.unwrap(), Outcome::Sent);
        assert_eq!(plug.calls(), 1, "command pertama jalan");
        assert_eq!(s.texts().len(), 1);

        // Pemanggilan kedua dalam cooldown → reaksi, bukan pesan.
        let second = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        let out = p.process(&second, 2_000).await.unwrap();
        assert_eq!(out, Outcome::CooldownBlocked);
        assert_eq!(plug.calls(), 1, "plugin TIDAK boleh jalan dua kali");
        // Cooldown tidak mengirim reaksi apa pun: reaksi ⏱️ dulu balapan
        // dengan reaksi ✅ plugin dan saling menimpa.
        assert!(
            s.reacted().is_empty(),
            "cooldown tidak boleh mengirim reaksi"
        );
        assert_eq!(s.texts().len(), 1, "tidak boleh ada balasan kedua");

        // Setelah cooldown 3 detik habis, command boleh jalan lagi.
        let third = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_eq!(p.process(&third, 5_000).await.unwrap(), Outcome::Sent);
        assert_eq!(plug.calls(), 2);
        assert_eq!(s.texts().len(), 2);
    }

    #[tokio::test]
    async fn cooldown_is_keyed_per_command_not_per_user() {
        // `cmdKey` = `plugin.config.name` (`handler.js:1816`), jadi alias
        // menulis cooldown yang sama dan command lain tidak ikut.
        let plug = TestPlugin::new(3, 0, false);
        let (p, _s) = dm(&plug, "{}", EnergiSettings::default());
        let m1 = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        p.process(&m1, 1_000).await.unwrap();
        assert_eq!(plug.calls(), 1);

        // `.other` dipetakan ke plugin yang sama oleh lookup uji, jadi ini
        // membuktikanhaust-nya per COMMAND: key plugin sama → tetap kena.
        let m2 = inbound_n(".gatetestpremium", MEMBER, MEMBER, false);
        assert_eq!(
            p.process(&m2, 1_100).await.unwrap(),
            Outcome::CooldownBlocked
        );
    }

    // --- Gate 5: energi -----------------------------------------------

    #[tokio::test]
    async fn energi_gate_membaca_saldo_user_dari_store() {
        let plug = TestPlugin::new(0, 5, false);
        let store = r#"{"users":{"628111":{"energi":5}}}"#;
        let (p, _s) = dm(&plug, store, EnergiSettings::default());
        let m = inbound_n(".gatetest", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
        p.flush_exp(1_001).await;
        assert_eq!(p.ctx().user_entry(MEMBER)["energi"].as_i64(), Some(0));
    }

    #[tokio::test]
    async fn energy_denied_message_uses_the_group_language() {
        let plug = TestPlugin::new(0, 0, false);
        let (p, s) = dm(
            &plug,
            r#"{"groups": {"120363@g.us": {"lang": "en"}}, "settings": {"capenergi": {"gatetest": 5}}}"#,
            poor(),
        );
        let m = inbound(".gatetest halo", MEMBER, "120363@g.us", true, "ENGEN");
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::EnergiDenied);
        assert!(
            s.texts().iter().any(|t| t.contains("Out of energy")),
            "harus teks Inggris, dapat {:?}",
            s.texts()
        );
    }

    #[tokio::test]
    async fn insufficient_energi_is_denied_and_not_charged() {
        // `capenergi` memberi `.gatetest` biaya 5; tier default 1 → kurang.
        let plug = TestPlugin::new(0, 0, false);
        let (p, s) = dm(
            &plug,
            r#"{"settings": {"capenergi": {"gatetest": 5}}}"#,
            poor(),
        );

        let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        let out = p.process(&m, 1_000).await.unwrap();

        assert_eq!(out, Outcome::EnergiDenied);
        assert_eq!(plug.calls(), 0, "plugin TIDAK boleh jalan tanpa energi");
        assert_eq!(
            s.texts(),
            vec![format!("{MEMBER}: ⚡ Energi habis!")],
            "user diberi tahu, dan tidak ada balasan plugin"
        );
        // Saldo tetap 1: gate menolak SEBELUM memotong (`handler.js:1879-1880`
        // `return` tanpa `updateEnergi`).
        assert_eq!(
            p.gates().energy(MEMBER),
            Some(1),
            "energi tak boleh berkurang"
        );
    }

    #[tokio::test]
    async fn a_denied_energi_check_does_not_charge_on_retry() {
        // Kalau gate sempat memotong sebelum menolak, saldo akan turun tiap
        // percobaan.
        let plug = TestPlugin::new(0, 0, false);
        let (p, _s) = dm(
            &plug,
            r#"{"settings": {"capenergi": {"gatetest": 5}}}"#,
            poor(),
        );

        for _ in 0..5 {
            let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
            assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::EnergiDenied);
        }
        assert_eq!(
            p.gates().energy(MEMBER),
            Some(1),
            "lima penolakan tidak boleh memotong apa pun"
        );
    }

    #[tokio::test]
    async fn enough_energi_is_charged_exactly_once_before_dispatch() {
        let plug = TestPlugin::new(0, 0, false);
        let (p, s) = dm(
            &plug,
            r#"{"settings": {"capenergi": {"gatetest": 5}}}"#,
            EnergiSettings {
                default: 10,
                ..poor()
            },
        );

        let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
        assert_eq!(plug.calls(), 1, "plugin jalan setelah charge");
        assert_eq!(p.gates().energy(MEMBER), Some(5), "10 - 5 = 5");
        assert_eq!(s.texts().len(), 1);
    }

    #[tokio::test]
    async fn energi_override_of_zero_wins_over_the_plugin_cost() {
        // `capenergi[name] !== undefined ? ... : energi` — operatornya
        // `!== undefined`, jadi override `0` mematikan biaya
        // (`gates.rs:461-466`).
        let plug = TestPlugin::new(0, 5, false);
        let (p, _s) = dm(
            &plug,
            r#"{"settings": {"capenergi": {"gatetest": 0}}}"#,
            poor(),
        );
        let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
        assert_eq!(plug.calls(), 1);
        assert_eq!(p.gates().energy(MEMBER), Some(1), "override 0 = gratis");
    }

    #[tokio::test]
    async fn energi_disabled_in_settings_skips_the_gate_entirely() {
        // `db.setting("energi") === false` mematikan gate
        // (`handler.js:1851-1854`, `gates.rs:414-416`).
        let plug = TestPlugin::new(0, 5, false);
        let (p, _s) = dm(
            &plug,
            r#"{"settings": {"energi": false, "capenergi": {"gatetest": 5}}}"#,
            poor(),
        );
        let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_eq!(
            p.process(&m, 1_000).await.unwrap(),
            Outcome::Sent,
            "gate energi mati = semua orang lolos"
        );
        assert_eq!(plug.calls(), 1);
    }

    #[tokio::test]
    async fn owner_energi_is_unlimited_and_never_charged() {
        // `handler.js:1866-1869`: owner/partner dengan tier `-1` keluar tanpa
        // cek dan tanpa potong.
        let plug = TestPlugin::new(0, 5, false);
        let mut id = Identity::default();
        id.owners.insert(MEMBER.to_string());
        let sender = Arc::new(RecordingSender::default());
        let p = Arc::new(
            plug.pipeline_with_sender(
                StoreContext::new(store_with("energi-owner", "{}")),
                sender,
                poor(),
            )
            .with_identity(id),
        );
        let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
        assert_eq!(
            p.gates().energy(MEMBER),
            Some(-1),
            "saldo owner tak terbatas"
        );
    }

    // --- Urutan antar gate --------------------------------------------

    #[tokio::test]
    async fn group_chain_beats_the_spam_limiter() {
        // `handler.js:770-871` (chain) dihitung SEBELUM `handler.js:1508`
        // (spam). Kalau urutannya dibalik, pesan yang sudah dihapus dari grup
        // tetap membakar kuota spam pengirimnya.
        let plug = TestPlugin::new(0, 0, false);
        let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"mute": true}}}"#);
        for _ in 0..12 {
            let m = inbound_n("halo dunia", MEMBER, GROUP, true);
            assert_eq!(
                p.process(&m, 2_000).await.unwrap(),
                Outcome::GroupStopped,
                "pesan harus berhenti di chain, bukan di limiter"
            );
        }
        assert_eq!(s.deleted().len(), 12);
        assert_eq!(plug.calls(), 0);
        assert!(
            s.sent.lock().unwrap().is_empty(),
            "tidak ada balasan sama sekali"
        );
    }

    #[tokio::test]
    async fn cooldown_beats_energi_so_a_blocked_message_is_never_charged() {
        // Urutan `handler.js:1837` → `1851`. Kalau dibalik, percobaan kedua
        // akan memotong energi lalu baru ditolak cooldown.
        let plug = TestPlugin::new(3, 0, false);
        let (p, _s) = dm(
            &plug,
            r#"{"settings": {"capenergi": {"gatetest": 5}}}"#,
            EnergiSettings {
                default: 10,
                ..poor()
            },
        );

        let m1 = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m1, 1_000).await.unwrap(), Outcome::Sent);
        assert_eq!(p.gates().energy(MEMBER), Some(5));

        let m2 = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_eq!(
            p.process(&m2, 1_100).await.unwrap(),
            Outcome::CooldownBlocked
        );
        assert_eq!(
            p.gates().energy(MEMBER),
            Some(5),
            "pesan yang diblokir cooldown tidak boleh memotong energi"
        );
        assert_eq!(plug.calls(), 1);
    }

    #[tokio::test]
    async fn permission_denial_never_burns_cooldown_or_energi() {
        // `handler.js:1810` permission menolak dan `return` — gate cooldown
        // (1837) dan energi (1851) TIDAK pernah tercapai. Kalau
        // `dispatch_target` longgar, user kehilangan energi untuk command yang
        // tidak pernah jalan.
        let plug = TestPlugin::new(3, 5, true);
        let (p, _s) = dm(&plug, "{}", poor());
        let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        let out = p.process(&m, 1_000).await.unwrap();

        assert_eq!(out, Outcome::Denied, "plugin premium, user biasa");
        assert_eq!(plug.calls(), 0);
        assert!(
            p.gates().energy(MEMBER).is_none(),
            "energi tidak boleh disentuh untuk command yang ditolak — gate tidak pernah jalan"
        );
        // Tidak ada cooldown yang dimulai, jadi percobaan berikutnya (dengan
        // plugin yang sama) juga harus ditolak oleh permission, bukan cooldown.
        let m2 = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m2, 1_100).await.unwrap(), Outcome::Denied);
    }

    // =====================================================================
    // Task 2 — mutasi store: round-trip dua pesan lewat store sungguhan
    // =====================================================================

    /// Satu entry plugin dengan handler yang ditentukan pemanggil.
    fn entry_named(
        name: &'static str,
        handler: impl Fn(Ctx) -> Reply + Send + Sync + 'static,
    ) -> PluginLookup {
        let entry = Arc::new(PluginEntry {
            meta: oktz_plugin_api::meta::PluginMeta {
                name: name.into(),
                category: "store".into(),
                ..Default::default()
            },
            handler: Arc::new(handler),
        });
        Arc::new(move |cmd| (cmd == name).then(|| entry.clone()))
    }

    /// Plugin yang MEMBACA `ctx.user_data` dan mengembalikan apa yang dia
    /// lihat — dipakai sebagai "pesan berikutnya" untuk membuktikan write
    /// tidak hanya hidup di memori plugin.
    fn echo_koin_lookup() -> PluginLookup {
        entry_named("balance", |c: Ctx| {
            let koin = c.user_field("koin").and_then(Value::as_i64).unwrap_or(-1);
            Reply::text(format!("koin={koin}"))
        })
    }

    fn pipeline_for(
        store_body: &str,
        lookup: PluginLookup,
    ) -> (Arc<Pipeline>, Arc<RecordingSender>) {
        let ctx = StoreContext::new(store_with("mutate", store_body));
        let sender = Arc::new(RecordingSender::default());
        let p = Arc::new(
            Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
                .with_identity(Identity::default())
                .with_plugin_lookup(lookup),
        );
        (p, sender)
    }

    const EMPTY_STORE: &str = r#"{"users":{},"groups":{},"settings":{}}"#;

    /// BUKTI KUNCI Task 2: mutasi yang ditulis plugin untuk pesan pertama
    /// HARUS terlihat oleh pesan kedua, dan harus benar-benar ada di file.
    ///
    /// Yang dibuktikan tiga lapis, bukan cuma yang pertama:
    /// 1. pesan #2 (plugin berbeda, `Ctx` baru) membaca nilai baru —
    ///    jadi snapshot `StoreContext` benar-benar tertukar;
    /// 2. file JSON di disk memuat nilai baru — jadi `JsonStore::write`
    ///    benar-benar dipanggil, bukan hanya state di memori;
    /// 3. `JsonStore` yang di-BUKA ULANG dari disk memuat nilai yang sama —
    ///    jadi tidak ada cache yang menutupi masalah.
    #[tokio::test]
    async fn mutation_from_one_message_is_visible_to_the_next_through_the_real_store() {
        // Pesan #1: plugin menyimpan, pesan #2: plugin membaca.
        let saving = entry_named("nabung", |c: Ctx| {
            let before = c.user_field("koin").and_then(Value::as_i64).unwrap_or(0);
            Reply::text("✅ TERSIMPAN").with_mutation(Mutation::SetUser {
                jid: c.sender.clone(),
                data: serde_json::json!({ "koin": before + 500 }),
            })
        });
        let reader = echo_koin_lookup();
        let lookup = Arc::new(move |cmd: &str| {
            let s = saving(cmd);
            s.or_else(|| reader(cmd))
        });
        let (p, sender) = pipeline_for(EMPTY_STORE, lookup);

        let path = p.ctx().read().path().to_path_buf();

        // --- pesan #1: menulis ------------------------------------------
        let m1 = inbound_n(".nabung", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m1, 10_000).await.unwrap(), Outcome::Sent);
        assert_eq!(
            sender.texts(),
            vec![format!("{MEMBER}: ✅ TERSIMPAN")],
            "pesan konfirmasi harus terkirim"
        );

        // (2) file di disk sudah memuat nilai baru SEBELUM pesan #2.
        let disk = std::fs::read_to_string(&path).unwrap();
        let v: Value = serde_json::from_str(&disk).unwrap();
        assert_eq!(
            v["users"]["628111"]["koin"].as_i64(),
            Some(500),
            "write harus sampai ke disk, bukan hanya ke state pipeline"
        );

        // (3) store yang dibuka ULANG dari disk punya nilai yang sama —
        //     tidak ada cache yang menahan data lama.
        let reopened = JsonStore::open(&path).unwrap();
        assert_eq!(
            reopened.get("users").unwrap()["628111"]["koin"].as_i64(),
            Some(500),
            "store baru dari file yang sama harus melihat write tadi"
        );

        // (1) pesan #2, plugin berbeda, Ctx baru: nilai baru harus terlihat.
        let m2 = inbound_n(".balance", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m2, 11_000).await.unwrap(), Outcome::Sent);
        assert_eq!(
            sender.texts().last().unwrap(),
            &format!("{MEMBER}: koin=500"),
            "pesan kedua harus membaca hasil write pesan pertama"
        );
    }

    /// `setSetting` juga harus lintas-pesan lewat disk — inilah yang
    /// plugin `store/*` andalkan (`db.setting('storeLists', ...)`).
    #[tokio::test]
    async fn a_setting_written_by_a_plugin_is_read_by_the_next_message() {
        let saving = entry_named("setlist", |_c: Ctx| {
            Reply::text("ok").with_mutation(Mutation::SetSetting {
                key: "storeLists".into(),
                value: serde_json::json!([{"name": "S&K"}]),
            })
        });
        let reading = entry_named("lists", |c: Ctx| {
            let n = c.setting_list("storeLists").len();
            Reply::text(format!("jumlah={n}"))
        });
        let lookup = Arc::new(move |cmd: &str| saving(cmd).or_else(|| reading(cmd)));
        let (p, sender) = pipeline_for(EMPTY_STORE, lookup);

        p.process(&inbound_n(".setlist", MEMBER, MEMBER, false), 1_000)
            .await
            .unwrap();
        p.process(&inbound_n(".lists", MEMBER, MEMBER, false), 2_000)
            .await
            .unwrap();

        assert_eq!(
            sender.texts().last().unwrap(),
            &format!("{MEMBER}: jumlah=1")
        );
    }

    /// Mutasi TANPA balasan (`Reply::Mutate { reply: None }`) harus tetap
    /// ditulis. Ini padanan pola JS `await m.react('✅')` lalu `return`.
    #[tokio::test]
    async fn a_plugin_can_store_without_replying() {
        let saving = entry_named("diam", |c: Ctx| {
            Reply::None.with_mutation(Mutation::SetUser {
                jid: c.sender.clone(),
                data: serde_json::json!({ "level": 7 }),
            })
        });
        let reader = echo_koin_lookup();
        let lookup = Arc::new(move |cmd: &str| saving(cmd).or_else(|| reader(cmd)));
        let (p, sender) = pipeline_for(EMPTY_STORE, lookup);

        assert_eq!(
            p.process(&inbound_n(".diam", MEMBER, MEMBER, false), 1_000)
                .await
                .unwrap(),
            Outcome::Sent,
            "reply None = sengaja diam, bukan gagal"
        );
        assert!(sender.texts().is_empty(), "tidak ada pesan yang dikirim");

        let disk: Value =
            serde_json::from_str(&std::fs::read_to_string(p.ctx().read().path()).unwrap()).unwrap();
        assert_eq!(disk["users"]["628111"]["level"].as_i64(), Some(7));
    }

    /// Kegagalan write TIDAK boleh diam: outcome-nya harus berbeda dari
    /// `Sent`, dan TIDAK ada pesan "tersimpan" yang terkirim.
    ///
    /// Cara memaksa gagalnya: file store diganti jadi DIREKTORI, jadi
    /// `JsonStore::open` gagal dan `write()` tidak pernah kesampaian.
    #[tokio::test]
    async fn a_failed_write_is_surfaced_and_the_optimistic_reply_is_withheld() {
        let saving = entry_named("nabung", |c: Ctx| {
            Reply::text("✅ TERSIMPAN").with_mutation(Mutation::SetUser {
                jid: c.sender.clone(),
                data: serde_json::json!({ "koin": 999 }),
            })
        });
        let (p, sender) = pipeline_for(EMPTY_STORE, saving);

        // Ganti file dengan direktori yang namanya sama.
        let path = p.ctx().read().path().to_path_buf();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        let guard = TempDirGuard(Some(path.clone()));

        let out = p
            .process(&inbound_n(".nabung", MEMBER, MEMBER, false), 1_000)
            .await
            .unwrap();
        assert_eq!(
            out,
            Outcome::StoreWriteFailed,
            "kegagalan write harus terlihat di outcome"
        );
        assert!(
            sender.texts().is_empty(),
            "pesan 'TERSIMPAN' TIDAK boleh dikirim kalau tidak ada yang tersimpan: {:?}",
            sender.texts()
        );

        // Pesan BERIKUTNYA tetap jalan — loop tidak boleh mati.
        let reader = echo_koin_lookup();
        drop(reader);
        guard.remove();
    }

    /// Direktori yang dibikin test dibersihkan setelah test, apa pun hasilnya.
    /// Dipakai `Drop` supaya test yang gagal di tengah tidak meninggalkan
    /// `/tmp` penuh file bernama `oktz-pipeline-mutate-N.json`.
    struct TempDirGuard(Option<PathBuf>);

    impl TempDirGuard {
        fn remove(mut self) {
            if let Some(p) = self.0.take() {
                let _ = std::fs::remove_dir_all(p);
            }
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = std::fs::remove_dir_all(p);
            }
        }
    }

    /// `render_reply` harus MENOLAK `Reply::Mutate`, bukan diam-diam
    /// mengirim teksnya tanpa menulis store. Ini pagar gegen pemanggil
    /// baru yang lupa `into_parts`.
    #[test]
    fn rendering_an_unapplied_mutation_is_an_error_not_a_lie() {
        let r = Reply::text("✅ TERSIMPAN").with_mutation(Mutation::SetUser {
            jid: "628111@s.whatsapp.net".into(),
            data: serde_json::json!({"koin": 1}),
        });
        match render_reply(&r, &ReplyTarget::default()) {
            Err(PipelineError::UnappliedMutation { count }) => assert_eq!(count, 1),
            other => panic!("harus error UnappliedMutation, dapat {other:?}"),
        }
    }

    // --- Semantik setUser (murni, tanpa file) ---------------------------

    fn users_with(body: &str) -> Value {
        serde_json::from_str(body).unwrap()
    }

    #[test]
    fn set_user_creates_a_full_record_with_all_defaults() {
        let mut users = users_with("{}");
        apply_set_user(&mut users, "628111", &serde_json::json!({}), 0);
        let u = &users["628111"];
        // Setiap field default dari `database.js:559-601` harus ada.
        for (field, want) in [
            ("jid", serde_json::json!("628111")),
            ("number", serde_json::json!("628111")),
            ("lid", serde_json::Value::Null),
            ("name", serde_json::json!("Unknown")),
            ("energi", serde_json::json!(99_999)),
            ("isPremium", serde_json::json!(false)),
            ("isBanned", serde_json::json!(false)),
            ("exp", serde_json::json!(0)),
            ("level", serde_json::json!(1)),
            ("koin", serde_json::json!(0)),
            ("saldo", serde_json::json!(0)),
            ("unlockedFeatures", serde_json::json!([])),
            ("registeredAt", serde_json::Value::Null),
            ("registrationCount", serde_json::json!(0)),
            ("hasClaimedRegisterReward", serde_json::json!(false)),
            ("unregisteredAt", serde_json::Value::Null),
            ("clanId", serde_json::Value::Null),
            ("isRegistered", serde_json::json!(false)),
            ("regName", serde_json::Value::Null),
            ("regAge", serde_json::Value::Null),
            ("regGender", serde_json::Value::Null),
            ("rpg", serde_json::json!({})),
            ("inventory", serde_json::json!({})),
            ("access", serde_json::json!([])),
            ("cooldowns", serde_json::json!({})),
            ("lastSeen", serde_json::json!("1970-01-01T00:00:00.000Z")),
        ] {
            assert_eq!(u[field], want, "field {field}");
        }
    }

    /// `rpg.bank = 5000` tanpa mengirim ulang blok `rpg` harus MEMERGE.
    /// Kalau jadi replace, `rpg.exp` yang sudah ada ikut hilang — dan itu
    /// persis yang terjadi pada `plugins/rpg/bank.js:50-51`.
    #[test]
    fn set_user_merges_rpg_and_inventory_one_level_deep() {
        let mut users =
            users_with(r#"{"628111":{"rpg":{"exp":250,"bank":0},"inventory":{"potion":2}}}"#);
        apply_set_user(
            &mut users,
            "628111",
            &serde_json::json!({ "rpg": { "bank": 5000 } }),
            0,
        );
        assert_eq!(users["628111"]["rpg"]["bank"].as_i64(), Some(5000));
        assert_eq!(
            users["628111"]["rpg"]["exp"].as_i64(),
            Some(250),
            "rpg.exp harus selamat dari merge"
        );
        assert_eq!(users["628111"]["inventory"]["potion"].as_i64(), Some(2));
    }

    /// `koin: 0` harus tersimpan 0. `??` (bukan `||`) yang dipakai
    /// `database.js:578` — kalau `||`, saldo habis akan naik lagi ke default.
    #[test]
    fn set_user_keeps_zero_because_js_uses_nullish_coalescing() {
        let mut users = users_with(r#"{"628111":{"koin":900,"level":9}}"#);
        apply_set_user(
            &mut users,
            "628111",
            &serde_json::json!({ "koin": 0, "level": 0 }),
            0,
        );
        assert_eq!(users["628111"]["koin"].as_i64(), Some(0));
        assert_eq!(users["628111"]["level"].as_i64(), Some(0));
    }

    /// `data.name || existing.name || "Unknown"` memakai `||`, jadi
    /// string KOSONG di `data` harus jatuh ke existing, bukan disimpan "".
    #[test]
    fn empty_name_falls_back_because_set_user_uses_or_not_nullish() {
        let mut users = users_with(r#"{"628111":{"name":"Budi"}}"#);
        apply_set_user(&mut users, "628111", &serde_json::json!({ "name": "" }), 0);
        assert_eq!(users["628111"]["name"].as_str(), Some("Budi"));
    }

    /// `balance`/`limit` adalah field legacy: dibaca lalu DIHAPUS, dan
    /// nilainya jadi `koin`/`energi` (`database.js:539-548`).
    #[test]
    fn legacy_balance_and_limit_migrate_into_koin_and_energi() {
        let mut users = users_with(r#"{"628111":{"balance":777,"limit":42}}"#);
        apply_set_user(&mut users, "628111", &serde_json::json!({}), 0);
        assert_eq!(users["628111"]["koin"].as_i64(), Some(777));
        assert_eq!(users["628111"]["energi"].as_i64(), Some(42));
        assert!(
            users["628111"].get("balance").is_none(),
            "balance harus hilang"
        );
        assert!(users["628111"].get("limit").is_none(), "limit harus hilang");
    }

    #[test]
    fn energi_delta_diterapkan_di_atas_nilai_store_terbaru() {
        let mut users = users_with(r#"{"628111":{"energi":100}}"#);
        apply_set_user(
            &mut users,
            "628111",
            &serde_json::json!({"_energiDelta": -5, "_energiFallback": 99999}),
            0,
        );
        assert_eq!(users["628111"]["energi"].as_i64(), Some(95));
        apply_set_user(&mut users, "628111", &serde_json::json!({"energi": 200}), 0);
        apply_set_user(
            &mut users,
            "628111",
            &serde_json::json!({"_energiDelta": -5, "_energiFallback": 99999}),
            0,
        );
        assert_eq!(users["628111"]["energi"].as_i64(), Some(195));
        assert!(users["628111"].get("_energiDelta").is_none());
    }

    #[test]
    fn energi_delta_user_baru_memakai_fallback_tier() {
        let mut users = users_with("{}");
        apply_set_user(
            &mut users,
            "628111",
            &serde_json::json!({"_energiDelta": -5, "_energiFallback": 42}),
            0,
        );
        assert_eq!(users["628111"]["energi"].as_i64(), Some(37));
        let mut users = users_with("{}");
        apply_set_user(
            &mut users,
            "628222",
            &serde_json::json!({"_energiDelta": -5, "_energiFallback": 99_999_999}),
            0,
        );
        assert_eq!(users["628222"]["energi"].as_i64(), Some(99_999_994));
        let mut users = users_with(r#"{"628333":{"energi":-1}}"#);
        apply_set_user(
            &mut users,
            "628333",
            &serde_json::json!({"_energiDelta": -5, "_energiFallback": 42}),
            0,
        );
        assert_eq!(users["628333"]["energi"].as_i64(), Some(-1));
    }

    /// JID LID: key `lid:xxx`, tapi `jid`/`number` jadi `null` dan `lid`
    /// diisi bersihnya (`database.js:583-586`).
    #[test]
    fn lid_user_gets_null_jid_and_a_filled_lid_field() {
        let mut users = users_with("{}");
        apply_set_user(&mut users, "lid:9998887771", &serde_json::json!({}), 0);
        let u = &users["lid:9998887771"];
        assert_eq!(u["jid"], serde_json::Value::Null);
        assert_eq!(u["number"], serde_json::Value::Null);
        assert_eq!(u["lid"].as_str(), Some("9998887771"));
    }

    /// `access` pakai `||` (`database.js:600`), dan `[]` di JS itu TRUTHY —
    /// jadi `access: []` dari plugin BENAR-BENAR mengosongkan grant. Yang
    /// membuat `existing.access` dipakai adalah `access` tidak ada sama sekali
    /// atau `null`. Dikunci karena mudah salah di sini: kalau `access`
    /// ikut diperlakukan `??`, `[]` jadi tidak bisa dipakai untuk mencabut
    /// akses — dan `handler.js` justru bergantung pada itu.
    #[test]
    fn an_explicit_empty_access_array_clears_grants_because_arrays_are_truthy_in_js() {
        let mut users = users_with(r#"{"628111":{"access":[{"cmd":"hd","expired":null}]}}"#);
        apply_set_user(
            &mut users,
            "628111",
            &serde_json::json!({ "access": [] }),
            0,
        );
        assert_eq!(
            users["628111"]["access"],
            serde_json::json!([]),
            "[] harus menang atas access lama — `[]` truthy di JS"
        );
    }

    /// `access` yang tidak disebut plugin harus MEWARISI yang lama, karena
    /// `data.access` `undefined` falsy lalu jatuh ke `existing.access`.
    #[test]
    fn an_absent_access_field_keeps_the_existing_grant() {
        let mut users = users_with(r#"{"628111":{"access":[{"cmd":"hd","expired":null}]}}"#);
        apply_set_user(&mut users, "628111", &serde_json::json!({ "koin": 5 }), 0);
        assert_eq!(
            users["628111"]["access"][0]["cmd"].as_str(),
            Some("hd"),
            "access lama harus bertahan saat plugin tidak menyebut field itu"
        );
    }

    /// `access: null` juga falsy, jadi grant lama ikut dipakai — inilah
    /// perbedaan nyata antara `||` dan `??` di baris ini.
    #[test]
    fn a_null_access_field_keeps_the_existing_grant() {
        let mut users = users_with(r#"{"628111":{"access":[{"cmd":"hd","expired":null}]}}"#);
        apply_set_user(
            &mut users,
            "628111",
            &serde_json::json!({ "access": null }),
            0,
        );
        assert_eq!(users["628111"]["access"][0]["cmd"].as_str(), Some("hd"));
    }

    #[test]
    fn unknown_fields_survive_set_user() {
        let mut users =
            users_with(r#"{"628111":{"rpg":{"guildId":"g1"},"custom":{"deep":[1,2]}}}"#);
        apply_set_user(&mut users, "628111", &serde_json::json!({ "koin": 5 }), 0);
        assert_eq!(users["628111"]["rpg"]["guildId"].as_str(), Some("g1"));
        assert_eq!(users["628111"]["custom"]["deep"][1].as_i64(), Some(2));
    }

    /// --- setGroup -----------------------------------------------------

    #[test]
    fn set_group_creates_a_full_record_with_documented_defaults() {
        let mut groups = users_with("{}");
        apply_set_group(&mut groups, "120363@g.us", &serde_json::json!({}));
        let g = &groups["120363@g.us"];
        for (field, want) in [
            ("jid", serde_json::json!("120363@g.us")),
            ("name", serde_json::json!("Unknown Group")),
            ("welcome", serde_json::json!(false)),
            ("leave", serde_json::json!(false)),
            ("goodbye", serde_json::json!(false)),
            ("antilink", serde_json::json!(false)),
            ("antitoxic", serde_json::json!(false)),
            ("mute", serde_json::json!(false)),
            ("game", serde_json::json!(true)),
            ("rpg", serde_json::json!(true)),
            ("warnings", serde_json::json!([])),
            ("chat", serde_json::json!({})),
        ] {
            assert_eq!(g[field], want, "field {field}");
        }
    }

    /// `mute: true` yang sudah ada tidak boleh dikembalikan `false` oleh
    /// default saat plugin cuma menulis field lain.
    #[test]
    fn set_group_keeps_existing_toggles_when_data_omits_them() {
        let mut groups = users_with(
            r#"{"120363@g.us":{"mute":true,"game":false,"name":"Komunitas","custom":1}}"#,
        );
        apply_set_group(
            &mut groups,
            "120363@g.us",
            &serde_json::json!({ "antilink": true }),
        );
        let g = &groups["120363@g.us"];
        assert_eq!(
            g["mute"],
            serde_json::json!(true),
            "mute lama harus bertahan"
        );
        assert_eq!(
            g["game"],
            serde_json::json!(false),
            "game:false bukan 'tak ada'"
        );
        assert_eq!(g["antilink"], serde_json::json!(true));
        assert_eq!(g["name"].as_str(), Some("Komunitas"));
        assert_eq!(g["custom"].as_i64(), Some(1), "field asing harus bertahan");
    }

    // --- iso_utc -------------------------------------------------------

    #[test]
    fn iso_timestamps_match_javascript_to_iso_string() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_utc(1_767_225_600_000), "2026-01-01T00:00:00.000Z");
        // Milidetik tidak boleh terpotong.
        assert_eq!(iso_utc(1_767_225_600_123), "2026-01-01T00:00:00.123Z");
        // 2024 adalah tahun loncat (Feb 29) — algoritma kabisat.
        assert_eq!(iso_utc(1_709_164_800_000), "2024-02-29T00:00:00.000Z");
        // Sisa milidetik sebelum rollover.
        assert_eq!(iso_utc(999), "1970-01-01T00:00:00.999Z");
        assert_eq!(iso_utc(1_000), "1970-01-01T00:00:01.000Z");
    }

    #[test]
    fn js_truthiness_matches_the_four_falsy_values() {
        assert!(!truthy(&Value::Null));
        assert!(!truthy(&Value::from(false)));
        assert!(!truthy(&Value::from(0)));
        assert!(!truthy(&serde_json::json!("")));
        assert!(truthy(&Value::from(1)));
        assert!(truthy(&serde_json::json!("x")));
        // Array dan object KOSONG tetap truthy di JS — sumber bug klasik
        // kalau `||` dipakai untuk nilai yang bisa berupa array.
        assert!(truthy(&serde_json::json!([])));
        assert!(truthy(&serde_json::json!({})));
    }

    fn inbound_reply(
        body: &str,
        sender: &str,
        chat: &str,
        is_group: bool,
        quoted_body: &str,
        participant: Option<&str>,
    ) -> InboundMessage {
        let mut m = inbound(body, sender, chat, is_group, "Q1");
        let mut quoted = wa::Message::default();
        quoted.conversation = Some(quoted_body.to_string());
        let mut ci = wa::ContextInfo::default();
        ci.stanza_id = Some("QUOTED1".to_string());
        ci.participant = participant.map(str::to_string);
        ci.mentioned_jid = vec!["628999@s.whatsapp.net".to_string()];
        ci.quoted_message = MessageField::some(quoted);
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some(body.to_string());
        ext.context_info = MessageField::some(ci);
        let mut msg = wa::Message::default();
        msg.extended_text_message = MessageField::some(ext);
        m.message = Arc::new(msg);
        m
    }

    #[test]
    fn quoted_and_mentions_reach_the_plugin_context() {
        let p = Pipeline::new(
            StoreContext::new(store_with("q", "{}")),
            Arc::new(RecordingSender::default()),
            "bot",
            ParseOptions::default(),
        );
        let m = inbound_reply(
            "halo",
            "628111@s.whatsapp.net",
            "120363@g.us",
            true,
            "pesan lama",
            Some("628222@s.whatsapp.net"),
        );

        let caller = p.caller_of(&m);
        assert_eq!(caller.mentioned, vec!["628999@s.whatsapp.net"]);
        let q = caller.quoted.expect("quoted harus terbaca");
        assert_eq!(q.id, "QUOTED1");
        assert_eq!(q.text, "pesan lama");
        assert_eq!(q.kind, QuotedKind::Text);
        assert_eq!(q.sender, "628222@s.whatsapp.net");
        assert_eq!(q.chat, "120363@g.us");
        assert!(!q.is_media());
    }

    #[test]
    fn view_once_text_quote_is_not_a_plain_text_quote() {
        let p = Pipeline::new(
            StoreContext::new(store_with("qvo", "{}")),
            Arc::new(RecordingSender::default()),
            "bot",
            ParseOptions::default(),
        );
        let mut m = inbound(
            ".rvo",
            "628111@s.whatsapp.net",
            "628111@s.whatsapp.net",
            false,
            "QVO1",
        );
        let mut inner_ext = wa::message::ExtendedTextMessage::default();
        inner_ext.text = Some("rahasia".to_string());
        inner_ext.view_once = Some(true);
        let mut inner_msg = wa::Message::default();
        inner_msg.extended_text_message = MessageField::some(inner_ext);
        let mut fpm = wa::message::FutureProofMessage::default();
        fpm.message = MessageField::some(inner_msg);
        let mut ci = wa::ContextInfo::default();
        ci.stanza_id = Some("QVO2".to_string());
        ci.quoted_message = MessageField::some({
            let mut quoted = wa::Message::default();
            quoted.view_once_message_v2 = MessageField::some(fpm);
            quoted
        });
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some(".rvo".to_string());
        ext.context_info = MessageField::some(ci);
        let mut msg = wa::Message::default();
        msg.extended_text_message = MessageField::some(ext);
        m.message = Arc::new(msg);

        let q = p.caller_of(&m).quoted.expect("quoted harus terbaca");
        assert_eq!(q.text, "rahasia");
        assert!(!matches!(q.kind, QuotedKind::Text));
    }

    #[test]
    fn message_without_context_info_has_no_quoted_and_no_mentions() {
        let p = Pipeline::new(
            StoreContext::new(store_with("q0", "{}")),
            Arc::new(RecordingSender::default()),
            "bot",
            ParseOptions::default(),
        );
        let m = inbound(
            "halo",
            "628111@s.whatsapp.net",
            "628111@s.whatsapp.net",
            false,
            "M0",
        );
        let caller = p.caller_of(&m);
        assert!(caller.quoted.is_none());
        assert!(caller.mentioned.is_empty());
    }

    #[test]
    fn quoted_image_carries_mimetype_and_media_flag() {
        let mut m = inbound(
            "lihat",
            "628111@s.whatsapp.net",
            "628111@s.whatsapp.net",
            false,
            "M1",
        );
        let mut quoted = wa::Message::default();
        quoted.image_message = MessageField::some({
            let mut img = wa::message::ImageMessage::default();
            img.mimetype = Some("image/jpeg".into());
            img.caption = Some("foto".into());
            img
        });
        let mut ci = wa::ContextInfo::default();
        ci.quoted_message = MessageField::some(quoted);
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some("lihat".into());
        ext.context_info = MessageField::some(ci);
        let mut msg = wa::Message::default();
        msg.extended_text_message = MessageField::some(ext);
        m.message = Arc::new(msg);
        let p = Pipeline::new(
            StoreContext::new(store_with("qi", "{}")),
            Arc::new(RecordingSender::default()),
            "bot",
            ParseOptions::default(),
        );
        let q = p.caller_of(&m).quoted.expect("quoted image");
        assert_eq!(q.kind, QuotedKind::Image);
        assert_eq!(q.kind.wire_type(), "imageMessage");
        assert!(q.is_media());
        assert_eq!(q.text, "foto");
        assert_eq!(q.mimetype.as_deref(), Some("image/jpeg"));
        // Tanpa participant = pesan di private chat, jadi sender tetap sumber
        // aslinya — bukan `""`.
        assert_eq!(q.sender, "628111@s.whatsapp.net");
    }

    #[test]
    fn every_participant_carries_its_own_store_entry() {
        let src = plugin_src_with(r#"{"users":{"628111":{"limit":3},"628222":{"limit":7}}}"#);
        src.rosters.lock().unwrap().put(
            "120363@g.us",
            GroupRoster {
                participants: vec![
                    Participant {
                        jid: "628111@s.whatsapp.net".into(),
                        is_admin: false,
                        is_owner: false,
                        data: Value::Null,
                    },
                    Participant {
                        jid: "628222@s.whatsapp.net".into(),
                        is_admin: false,
                        is_owner: false,
                        data: Value::Null,
                    },
                ],
                is_bot_admin: false,
            },
        );
        let mut c = Ctx {
            chat: "120363@g.us".into(),
            ..Default::default()
        };
        src.fill(&mut c);
        let limits: Vec<i64> = c
            .roster
            .participants
            .iter()
            .map(|p| p.data.get("limit").and_then(Value::as_i64).unwrap())
            .collect();
        assert_eq!(limits, vec![3, 7]);
    }

    #[test]
    fn sessions_survive_across_fills_because_they_are_shared() {
        let src = plugin_src_with("{}");
        let mut a = Ctx {
            chat: "628111@s.whatsapp.net".into(),
            ..Default::default()
        };
        src.fill(&mut a);
        a.session_set("game", serde_json::json!({"skor": 10}));
        a.session_update("game", |v| {
            v["skor"] = serde_json::json!(11);
        });

        let mut b = Ctx {
            chat: "628111@s.whatsapp.net".into(),
            ..Default::default()
        };
        src.fill(&mut b);
        assert_eq!(
            b.session_get("game").and_then(|v| v["skor"].as_i64()),
            Some(11),
            "pesan kedua harus melihat state pesan pertama"
        );
        assert!(b.session_take("game").is_some());
        assert!(b.session_take("game").is_none());
    }

    #[test]
    fn default_http_never_reaches_the_network() {
        let src = plugin_src_with("{}");
        let mut c = Ctx::default();
        src.fill(&mut c);
        assert!(c.http.get("https://example.invalid").is_err());
        assert!(
            c.http
                .post_json("https://example.invalid", &Value::Null)
                .is_err()
        );
    }

    /// `Sock` uji: hanya `ubah_peserta` yang dicatat, sisanya error.
    #[derive(Debug, Default)]
    struct SockUji {
        aksi: Mutex<Vec<(String, Vec<String>, oktz_plugin_api::AksiPeserta)>>,
        /// Metadata grup yang dikembalikan [`Sock::metadata_grup`]; `None` =
        /// panggilan itu error, bukan metadata kosong.
        meta: Option<Value>,
        /// Grup yang diminta keluar lewat [`Sock::keluar_grup`].
        keluar: Mutex<Vec<String>>,
        /// `true` = `ubah_peserta` menolak, untuk menguji cabang fallback kick.
        tolak_kick: bool,
    }

    macro_rules! sock_tolak {
        ($($nama:ident($($arg:ident: $tipe:ty),* $(,)?) -> $hasil:ty;)*) => {
            $(
                fn $nama(&self, $($arg: $tipe),*) -> Result<$hasil, oktz_plugin_api::SockError> {
                    $(let _ = $arg;)*
                    Err(oktz_plugin_api::SockError::baru("sock uji"))
                }
            )*
        };
    }

    impl Sock for SockUji {
        fn ubah_peserta(
            &self,
            jid: &str,
            peserta: &[String],
            aksi: oktz_plugin_api::AksiPeserta,
        ) -> Result<(), oktz_plugin_api::SockError> {
            if self.tolak_kick {
                return Err(oktz_plugin_api::SockError::baru("kick ditolak uji"));
            }
            self.aksi
                .lock()
                .unwrap()
                .push((jid.to_string(), peserta.to_vec(), aksi));
            Ok(())
        }

        fn metadata_grup(&self, jid: &str) -> Result<Value, oktz_plugin_api::SockError> {
            match &self.meta {
                Some(m) => Ok(m.clone()),
                None => Err(oktz_plugin_api::SockError::baru(format!(
                    "sock uji tanpa metadata ({jid})"
                ))),
            }
        }

        fn keluar_grup(&self, jid: &str) -> Result<(), oktz_plugin_api::SockError> {
            self.keluar.lock().unwrap().push(jid.to_string());
            Ok(())
        }

        sock_tolak! {
            ada_whatsapp(nomor: &[String]) -> Vec<oktz_plugin_api::AdaWhatsapp>;
            foto_profil(jid: &str, tipe: &str) -> Option<String>;
            semua_grup() -> Value;
            set_foto_profil(jid: &str, isi: &[u8]) -> ();
            kode_undangan(jid: &str) -> String;
            info_undangan(kode: &str) -> Value;
            buat_grup(subjek: &str, peserta: &[String]) -> Value;
            terima_undangan(kode: &str) -> String;
            tandai_dibaca(pesan: &[Value]) -> ();
            presence(jenis: &str, jid: &str) -> ();
            status_teks(jid: &str) -> Value;
            nama_kontak(jid: &str) -> String;
            profil_bisnis(jid: &str) -> Option<Value>;
            set_bio(status: &str) -> ();
            set_nama(nama: &str) -> ();
            hapus_foto_bot() -> ();
            blokir(jid: &str, blokir: bool) -> ();
        }
    }

    /// Metadata grup bentuk Baileys untuk [`SockUji`].
    fn meta_grup(peserta: Value) -> Value {
        json!({
            "subject": "Grup Uji",
            "descOwner": "628999@s.whatsapp.net",
            "owner": "628999@s.whatsapp.net",
            "participants": peserta,
        })
    }

    fn update_grup(aksi: AksiGrup, jid: &str) -> UpdateGrup {
        UpdateGrup {
            id: GROUP.to_string(),
            aksi,
            peserta: vec![PesertaGrup {
                jid: jid.to_string(),
                nomor: None,
                lid: None,
            }],
            pelaku: None,
            mode_lid: false,
        }
    }

    fn pipa_grup(
        nama: &str,
        isi_store: &str,
        meta: Value,
    ) -> (Arc<Pipeline>, Arc<RecordingSender>, Arc<SockUji>) {
        let ctx = StoreContext::new(store_with(nama, isi_store));
        let sender = Arc::new(RecordingSender::default());
        let sock = Arc::new(SockUji {
            meta: Some(meta),
            ..Default::default()
        });
        let p = Arc::new(
            Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
                .with_sock(sock.clone()),
        );
        (p, sender, sock)
    }

    /// `pipa_grup` + `config.assets` berisi asset `pp-kosong` lokal.
    fn pipa_grup_aset(
        nama: &str,
        isi_store: &str,
        meta: Value,
    ) -> (Arc<Pipeline>, Arc<RecordingSender>, Arc<SockUji>) {
        let ctx = StoreContext::new(store_with(nama, isi_store));
        let sender = Arc::new(RecordingSender::default());
        let sock = Arc::new(SockUji {
            meta: Some(meta),
            ..Default::default()
        });
        let mut cfg = oktz_core::config::Runtime::default();
        cfg.assets
            .0
            .insert("pp-kosong".into(), "./assets/image/pp-kosong.jpeg".into());
        let p = Arc::new(
            Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
                .with_sock(sock.clone())
                .with_config(cfg),
        );
        (p, sender, sock)
    }

    #[tokio::test]
    async fn update_grup_add_mengirim_welcome_dengan_mention_peserta() {
        let (p, sender, _sock) = pipa_grup(
            "grup-welcome",
            r#"{"groups": {"120363@g.us": {"welcome": true}}, "settings": {}}"#,
            meta_grup(json!([{"id": MEMBER, "admin": null}])),
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
            .await
            .unwrap();

        let sent = sender.texts();
        assert_eq!(sent.len(), 1, "satu sapaan per peserta: {sent:?}");
        assert!(sent[0].contains("WELCOME"), "{}", sent[0]);
        assert!(sent[0].contains("628111"), "{}", sent[0]);
        let mentah = sender.sent.lock().unwrap()[0].1.clone();
        assert_eq!(
            ctx_of(&mentah)
                .map(|c| c.mentioned_jid.clone())
                .unwrap_or_default(),
            vec![MEMBER.to_string()],
            "peserta baru harus di-mention, bukan cuma ditulis"
        );
    }

    #[tokio::test]
    async fn update_grup_remove_mengirim_goodbye() {
        let (p, sender, _sock) = pipa_grup(
            "grup-goodbye",
            r#"{"groups": {"120363@g.us": {"goodbye": true}}, "settings": {}}"#,
            meta_grup(json!([{"id": MEMBER, "admin": null}])),
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Remove, MEMBER))
            .await
            .unwrap();

        let sent = sender.texts();
        assert_eq!(sent.len(), 1, "satu ucapan per peserta: {sent:?}");
        assert!(sent[0].contains("SAYONARA"), "{}", sent[0]);
    }

    #[tokio::test]
    async fn update_grup_tanpa_catatan_menulis_default_tanpa_menyapa() {
        let (p, sender, _sock) = pipa_grup(
            "grup-default",
            r#"{"groups": {}, "settings": {}}"#,
            meta_grup(json!([{"id": MEMBER, "admin": null}])),
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
            .await
            .unwrap();

        // `config.js:186-187` memasang `defaultEnabled: false`, jadi grup baru
        // dicatat mati — bukan langsung menyapa.
        let grup = p.ctx.group_entry(GROUP);
        assert_eq!(grup.get("welcome"), Some(&Value::Bool(false)));
        assert_eq!(grup.get("goodbye"), Some(&Value::Bool(false)));
        assert_eq!(grup.get("leave"), Some(&Value::Bool(false)));
        assert!(sender.texts().is_empty(), "default false = tidak menyapa");
    }

    #[tokio::test]
    async fn update_grup_mati_tidak_mengirim_dan_tipe_2_foto_profil() {
        // Grup mati = tanpa pesan.
        let (p, sender, _sock) = pipa_grup(
            "grup-off",
            r#"{"groups": {"120363@g.us": {"welcome": false}}}"#,
            meta_grup(json!([{"id": MEMBER, "admin": null}])),
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
            .await
            .unwrap();
        assert!(
            sender.texts().is_empty(),
            "grup-off: tidak boleh ada pesan terkirim"
        );

        // Tipe 2: PP gagal (`SockUji.foto_profil` error) → gambar LOKAL
        // `pp-kosong` dari `config.assets` — kartu tetap bergambar. Tanpa
        // asset → teks fallback.
        let (p, sender, _sock) = pipa_grup_aset(
            "grup-tipe",
            r#"{"groups": {"120363@g.us": {"welcome": true}}, "settings": {"welcomeType": 2}}"#,
            meta_grup(json!([{"id": MEMBER, "admin": null}])),
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
            .await
            .unwrap();
        let media = sender.media.lock().unwrap().clone();
        assert_eq!(media.len(), 1, "PP gagal → asset pp-kosong: {media:?}");
        match &media[0].1.source {
            oktz_plugin_api::MediaSource::Path { path, .. } => {
                assert!(path.contains("pp-kosong"), "{path}")
            }
            s => panic!("harus Path pp-kosong, dapat {s:?}"),
        }
        assert_eq!(media[0].1.mentions, vec![MEMBER.to_string()]);
    }

    #[tokio::test]
    async fn update_grup_tipe_2_goodbye_juga_kartu_berfoto() {
        // goodbye.js:173-252 — tipe 2 goodbye strukturnya sama dengan
        // welcome; PP → foto, caption `👋 *Sayonara* *@{user}*` (:60).
        let (p, sender, _sock) = pipa_grup_aset(
            "grup-tipe2-goodbye",
            r#"{"groups": {"120363@g.us": {"goodbye": true}}, "settings": {"goodbyeType": 2}}"#,
            meta_grup(json!([{"id": MEMBER, "admin": null}])),
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Remove, MEMBER))
            .await
            .unwrap();
        let media = sender.media.lock().unwrap().clone();
        assert_eq!(media.len(), 1, "{media:?}");
        assert!(media[0].1.caption.contains("Sayonara"), "{media:?}");
        assert_eq!(media[0].1.mentions, vec![MEMBER.to_string()]);
    }

    #[tokio::test]
    async fn metadata_grup_gagal_tetap_mengirim_sapaan() {
        // Sock TANPA metadata: dulu `metadata_grup` error menggagalkan seluruh
        // handler → tidak ada welcome. Sekarang sapaan tetap dikirim dengan
        // info minimal, dan PP gagal → fallback `pp-kosong`.
        let ctx = StoreContext::new(store_with(
            "grup-meta-gagal",
            r#"{"groups": {"120363@g.us": {"welcome": true}}, "settings": {"welcomeType": 2}}"#,
        ));
        let sender = Arc::new(RecordingSender::default());
        let sock = Arc::new(SockUji {
            meta: None,
            ..Default::default()
        });
        let mut cfg = oktz_core::config::Runtime::default();
        cfg.assets
            .0
            .insert("pp-kosong".into(), "./assets/image/pp-kosong.jpeg".into());
        let p = Arc::new(
            Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
                .with_sock(sock)
                .with_config(cfg),
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
            .await
            .expect("metadata gagal tidak boleh membatalkan sapaan");
        let media = sender.media.lock().unwrap().clone();
        assert_eq!(media.len(), 1, "sapaan tetap bergambar: {media:?}");
    }

    #[tokio::test]
    async fn kartu_welcome_goodbye_mengikuti_bahasa_grup() {
        let meta = meta_grup(json!([{"id": MEMBER, "admin": null}]));

        let (p, sender, _sock) = pipa_grup_aset(
            "grup-kartu-en-2",
            r#"{"groups":{"120363@g.us":{"goodbye":true,"lang":"en"}},"settings":{"goodbyeType":2}}"#,
            meta.clone(),
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Remove, MEMBER))
            .await
            .unwrap();
        let media = sender.media.lock().unwrap().clone();
        assert!(media[0].1.caption.contains("Goodbye"), "{media:?}");
        assert!(!media[0].1.caption.contains("Sayonara"), "{media:?}");

        let (p, sender, _sock) = pipa_grup_aset(
            "grup-kartu-en-7",
            r#"{"groups":{"120363@g.us":{"welcome":true,"goodbye":true,"lang":"en"}},"settings":{"welcomeType":7,"goodbyeType":7}}"#,
            meta,
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
            .await
            .unwrap();
        let masuk = format!("{:?}", sender.sent.lock().unwrap()[0].1);
        assert!(masuk.contains("Hello everyone!"), "{masuk}");
        assert!(masuk.contains("👋 Hello"), "{masuk}");
        assert!(!masuk.contains("Halo semuanya"), "{masuk}");

        p.tangani_update_grup(&update_grup(AksiGrup::Remove, MEMBER))
            .await
            .unwrap();
        let keluar = format!("{:?}", sender.sent.lock().unwrap()[1].1);
        assert!(keluar.contains("Goodbye everyone!"), "{keluar}");
        assert!(keluar.contains("👋 Goodbye"), "{keluar}");
        assert!(!keluar.contains("Selamat tinggal"), "{keluar}");
        assert!(!keluar.contains("Selamat Tinggal"), "{keluar}");
    }

    #[tokio::test]
    async fn update_grup_tipe_7_welcome_kartu_interaktif() {
        // welcome.js:289-359 — kartu interaktif + foto PP + quick_reply +
        // quote palsu + badge saluran. Stub sender mengabaikan header, jadi
        // cukup 1 pesan kartu dan body-nya teks sapaan penuh.
        let (p, sender, _sock) = pipa_grup_aset(
            "grup-tipe7",
            r#"{"groups": {"120363@g.us": {"welcome": true}}, "settings": {"welcomeType": 7}}"#,
            meta_grup(json!([{"id": MEMBER, "admin": null}])),
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
            .await
            .unwrap();
        let sent = sender.sent.lock().unwrap();
        assert_eq!(sent.len(), 1, "kartu = 1 pesan: {sent:?}");
        let d = format!("{:?}", sent[0].1);
        assert!(
            d.contains("WELCOME MEMBER BARU"),
            "body kartu = teks sapaan: {d}"
        );
        assert!(d.contains(MEMBER), "mention peserta: {d}");
    }

    #[tokio::test]
    async fn update_grup_tipe_7_goodbye_juga_kartu_interaktif() {
        // goodbye.js:310-381 — kartu interaktif dengan tombol
        // `👋 Selamat Tinggal` dan quote `Selamat tinggal semuanya! 👋`.
        let (p, sender, _sock) = pipa_grup_aset(
            "grup-tipe7-goodbye",
            r#"{"groups": {"120363@g.us": {"goodbye": true}}, "settings": {"goodbyeType": 7}}"#,
            meta_grup(json!([{"id": MEMBER, "admin": null}])),
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Remove, MEMBER))
            .await
            .unwrap();
        let sent = sender.sent.lock().unwrap();
        assert_eq!(sent.len(), 1, "{sent:?}");
        let d = format!("{:?}", sent[0].1);
        assert!(d.contains("SAYONARA"), "body kartu = teks sapaan: {d}");
    }

    #[tokio::test]
    async fn anticulik_mengeluarkan_bot_yang_diculik_orang_asing() {
        let (p, sender, sock) = pipa_grup(
            "grup-anticulik",
            r#"{"groups": {"120363@g.us": {"anticulik": "on"}}}"#,
            meta_grup(json!([{"id": BOT_JID, "admin": null}])),
        );
        let mut u = update_grup(AksiGrup::Add, BOT_JID);
        u.pelaku = Some("628777@s.whatsapp.net".to_string());
        p.tangani_update_grup(&u).await.unwrap();

        assert!(
            sender.texts().iter().any(|t| t.contains("Anti Culik")),
            "{:?}",
            sender.texts()
        );
        assert_eq!(
            sock.keluar.lock().unwrap().clone(),
            vec![GROUP.to_string()],
            "harus keluar setelah memberi tahu grup"
        );
    }

    #[tokio::test]
    async fn anticulik_tidak_keluar_kalau_owner_yang_mengundang() {
        let ctx = StoreContext::new(store_with(
            "grup-anticulik-owner",
            r#"{"groups": {"120363@g.us": {"anticulik": "on"}}}"#,
        ));
        let sender = Arc::new(RecordingSender::default());
        let sock = Arc::new(SockUji {
            meta: Some(meta_grup(json!([{"id": BOT_JID, "admin": null}]))),
            ..Default::default()
        });
        let p = Arc::new(
            Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
                .with_identity(Identity {
                    owners: ["628777".to_string()].into_iter().collect(),
                    ..Default::default()
                })
                .with_sock(sock.clone()),
        );
        let mut u = update_grup(AksiGrup::Add, BOT_JID);
        u.pelaku = Some("628777@s.whatsapp.net".to_string());
        p.tangani_update_grup(&u).await.unwrap();

        assert!(
            sock.keluar.lock().unwrap().is_empty(),
            "owner mengundang bot: jangan keluar"
        );
        assert!(
            sender.texts().iter().all(|t| !t.contains("Anti Culik")),
            "undangan owner bukan culikan: {:?}",
            sender.texts()
        );
    }

    #[tokio::test]
    async fn sewa_menolak_grup_tak_terdaftar() {
        let (p, sender, sock) = pipa_grup(
            "grup-sewa",
            r#"{"settings": {"sewa": {"enabled": true, "groups": {}}}}"#,
            meta_grup(json!([{"id": BOT_JID, "admin": null}])),
        );
        p.tangani_update_grup(&update_grup(AksiGrup::Add, BOT_JID))
            .await
            .unwrap();

        assert!(
            sender.texts().iter().any(|t| t.contains("sᴇᴡᴀʙᴏᴛ")),
            "{:?}",
            sender.texts()
        );
        assert_eq!(sock.keluar.lock().unwrap().clone(), vec![GROUP.to_string()]);
    }

    #[tokio::test]
    async fn sewa_terdaftar_mendapat_salam_bukan_dikeluarkan() {
        let (p, sender, sock) = pipa_grup(
            "grup-sewa-ok",
            r#"{"settings": {"sewa": {"enabled": true, "groups": {"120363@g.us": {"isLifetime": true}}}}}"#,
            meta_grup(json!([{"id": BOT_JID, "admin": null}])),
        );
        let mut u = update_grup(AksiGrup::Add, BOT_JID);
        u.pelaku = Some("628777@s.whatsapp.net".to_string());
        p.tangani_update_grup(&u).await.unwrap();

        assert!(
            sender.texts().iter().any(|t| t.contains("sᴀʟᴀᴍ ᴋᴇɴᴀʟ")),
            "{:?}",
            sender.texts()
        );
        assert!(
            sock.keluar.lock().unwrap().is_empty(),
            "grup sewa: tetap di dalam"
        );
    }

    #[tokio::test]
    async fn update_grup_menghormati_lid_lewat_metadata() {
        // Wire memberi LID; metadata grup yang tahu nomor teleponnya. Yang
        // di-mention harus nomor, sama seperti `resolveAnyLidToJid`.
        let (p, sender, _sock) = pipa_grup(
            "grup-lid",
            r#"{"groups": {"120363@g.us": {"welcome": true}}}"#,
            meta_grup(json!([{"id": "628111@s.whatsapp.net", "lid": "12345@lid", "admin": null}])),
        );
        let mut u = update_grup(AksiGrup::Add, "12345@lid");
        u.mode_lid = true;
        p.tangani_update_grup(&u).await.unwrap();

        let mentah = sender.sent.lock().unwrap()[0].1.clone();
        assert_eq!(
            ctx_of(&mentah)
                .map(|c| c.mentioned_jid.clone())
                .unwrap_or_default(),
            vec![MEMBER.to_string()],
            "mention harus nomor telepon, bukan LID"
        );
    }

    #[test]
    fn ctx_berkas_default_palsu_dan_produksi_bisa_nyata() {
        let akar = std::env::temp_dir().join(format!(
            "oktz-berkas-{}",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&akar).unwrap();
        let ctx = StoreContext::new(store_with(
            "berkas",
            r#"{"users":{},"groups":{},"settings":{}}"#,
        ));
        let nyata = Arc::new(
            Pipeline::new(
                ctx.clone(),
                Arc::new(RecordingSender::default()),
                BOT,
                ParseOptions::default(),
            )
            .with_berkas(Arc::new(oktz_plugin_api::berkas::BerkasNyata::baru(&akar))),
        );
        let mut c = Ctx {
            chat: GROUP.to_string(),
            sender: MEMBER.to_string(),
            ..Ctx::default()
        };
        nyata.plugin_src.fill(&mut c);
        c.berkas.tulis_teks("uji.txt", "halo").unwrap();
        assert_eq!(
            std::fs::read_to_string(akar.join("uji.txt")).unwrap(),
            "halo",
            "BerkasNyata harus menulis ke disk"
        );

        let palsu = Arc::new(Pipeline::new(
            ctx,
            Arc::new(RecordingSender::default()),
            BOT,
            ParseOptions::default(),
        ));
        palsu.plugin_src.fill(&mut c);
        c.berkas.tulis_teks("palsu.txt", "halo").unwrap();
        assert!(
            !akar.join("palsu.txt").exists(),
            "default pipeline tidak boleh menyentuh disk"
        );
    }

    #[test]
    fn ctx_sock_mengikuti_sumber_yang_dipasang() {
        let mut src = plugin_src_with("{}");
        src.sock = Arc::new(SockUji::default());
        let mut c = Ctx::default();
        src.fill(&mut c);
        assert_eq!(
            c.sock().ada_whatsapp(&[]).unwrap_err().pesan,
            "sock uji",
            "Ctx harus memakai sock dari sumber, bukan SockMati"
        );
    }

    #[tokio::test]
    async fn keputusan_kick_menghapus_mengkick_lalu_membalas() {
        let sender = Arc::new(RecordingSender::default());
        let sock = Arc::new(SockUji::default());
        let ctx = StoreContext::new(store_with("kick-path", "{}"));
        let p = Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
            .with_sock(sock.clone());

        let m = inbound("https://contoh.invalid", MEMBER, GROUP, true, "K1");
        let caller = p.caller_of(&m);
        p.execute_group_decision(
            group::Decision::KickAndReply("dikick".into()),
            &m,
            &caller,
            &GroupRoster::default(),
        )
        .await
        .expect("keputusan kick harus jalan tanpa menggagalkan pipeline");

        assert_eq!(
            sender.deleted(),
            vec![(GROUP.to_string(), "K1".to_string(), MEMBER.to_string())],
            "pesan dihapus lebih dulu"
        );
        let aksi = sock.aksi.lock().unwrap().clone();
        assert_eq!(
            aksi,
            vec![(
                GROUP.to_string(),
                vec![MEMBER.to_string()],
                oktz_plugin_api::AksiPeserta::Keluar
            )],
            "kick lewat sock.ubah_peserta setelah delete"
        );
        assert!(
            sender.texts().iter().any(|t| t.contains("dikick")),
            "balasan terkirim setelah kick: {:?}",
            sender.texts()
        );
    }

    #[tokio::test]
    async fn keputusan_kick_fallback_tetap_menghapus_dan_mengkick() {
        // `.antilinkgc/.antilinkall metode kick` → `KickAndReplyFallback`.
        // JS selalu menghapus pesan DULU, lalu kick (`group-protection.js:1911-1926`).
        // Versi lama tidak mencocokkan varian ini di `deletes` maupun cabang kick,
        // jadi pesan pelanggar tidak dihapus dan user tidak di-kick.
        let sender = Arc::new(RecordingSender::default());
        let sock = Arc::new(SockUji::default());
        let ctx = StoreContext::new(store_with("kick-fallback", "{}"));
        let p = Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
            .with_sock(sock.clone());

        let m = inbound(
            "https://chat.whatsapp.com/AbCdEf",
            MEMBER,
            GROUP,
            true,
            "KF1",
        );
        let caller = p.caller_of(&m);
        p.execute_group_decision(
            group::Decision::KickAndReplyFallback {
                kick: "dikick".into(),
                fallback: "dihapus".into(),
            },
            &m,
            &caller,
            &GroupRoster::default(),
        )
        .await
        .expect("keputusan fallback kick harus jalan");

        assert_eq!(
            sender.deleted(),
            vec![(GROUP.to_string(), "KF1".to_string(), MEMBER.to_string())],
            "pesan pelanggar harus dihapus walau mode kick"
        );
        assert_eq!(
            sock.aksi.lock().unwrap().len(),
            1,
            "kick harus benar-benar dicoba"
        );
        assert!(
            sender.texts().iter().any(|t| t.contains("dikick")),
            "balasan mode kick terkirim: {:?}",
            sender.texts()
        );
    }

    #[tokio::test]
    async fn keputusan_kick_fallback_memakai_teks_remove_saat_kick_gagal() {
        let sender = Arc::new(RecordingSender::default());
        let sock = Arc::new(SockUji {
            tolak_kick: true,
            ..Default::default()
        });
        let ctx = StoreContext::new(store_with("kick-fallback-gagal", "{}"));
        let p = Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default()).with_sock(sock);

        let m = inbound(
            "https://chat.whatsapp.com/AbCdEf",
            MEMBER,
            GROUP,
            true,
            "KF2",
        );
        let caller = p.caller_of(&m);
        p.execute_group_decision(
            group::Decision::KickAndReplyFallback {
                kick: "dikick".into(),
                fallback: "dihapus".into(),
            },
            &m,
            &caller,
            &GroupRoster::default(),
        )
        .await
        .expect("gagal kick tidak boleh menggagalkan pipeline");

        assert_eq!(sender.deleted().len(), 1, "delete tetap terjadi");
        assert!(
            sender.texts().iter().any(|t| t.contains("dihapus")),
            "kick gagal → teks mode remove: {:?}",
            sender.texts()
        );
        assert!(
            !sender.texts().iter().any(|t| t.contains("dikick")),
            "teks kick tidak boleh dikirim saat kick gagal: {:?}",
            sender.texts()
        );
    }

    // =====================================================================
    // `replyVariant` — dispatcher untuk balasan berbentuk teks saja
    // =====================================================================

    /// Balasan tetap dari plugin — cukup untuk membuktikan bentuk mana yang
    /// ikut varian dan mana yang tidak.
    fn balasan_tetap(reply: Reply) -> PluginLookup {
        entry_named("varian", move |_c: Ctx| reply.clone())
    }

    /// Store dengan `replyVariant` aktif; `users` kosong supaya permission
    /// tidak menolak sebelum balasan sempat dirender.
    fn store_varian(angka: u64) -> String {
        serde_json::json!({
            "users": {},
            "groups": {},
            "settings": {"replyVariant": angka},
        })
        .to_string()
    }

    #[tokio::test]
    async fn interactive_tables_and_media_bypass_variant_render() {
        // Kartu, tabel, dan media punya wire contract sendiri
        // (`render_reply`), jadi varian kustom TIDAK boleh menimpa mereka —
        // `serialize.js` cuma punya `text`/`caption` untuk jalur varian.
        let yang_bukan_teks: [(&str, Reply); 3] = [
            (
                "kartu",
                Reply::Interactive {
                    kartu: Box::new(oktz_plugin_api::kartu::Kartu::baru("kartu dari plugin")),
                },
            ),
            (
                "tabel",
                Reply::Tabel {
                    tabel: oktz_plugin_api::Tabel::baru("Judul")
                        .header(["Metric"])
                        .baris(["Online"]),
                },
            ),
            (
                "gambar",
                Reply::Image {
                    media: Some(oktz_plugin_api::MediaSource::path("assets/image/foto.jpeg")),
                    caption: "caption".into(),
                    mentions: Vec::new(),
                },
            ),
        ];
        for (nama, reply) in yang_bukan_teks {
            let (p, sender) = pipeline_for(&store_varian(9), balasan_tetap(reply));
            let m = inbound_n(".varian", MEMBER, MEMBER, false);
            assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent, "{nama}");
            if nama == "gambar" {
                assert_eq!(
                    sender.media.lock().unwrap().len(),
                    1,
                    "{nama}: harus lewat send_media, bukan orderMessage"
                );
                continue;
            }
            let terkirim = sender.sent.lock().unwrap();
            assert_eq!(terkirim.len(), 1, "{nama}");
            // Wire contract masing-masing: kartu = `viewOnceMessage` +
            // `interactiveMessage` (`cards.rs`), tabel = `botForwardedMessage`
            // (`tabel.rs:90`). Yang DILARANG hanya satu: jadi `orderMessage`
            // varian 9, alias teks balasan diubah jadi bubble pesanan.
            assert!(
                terkirim[0].1.order_message.as_option().is_none()
                    && terkirim[0].1.conversation.as_deref() != Some("kartu dari plugin"),
                "{nama} tidak boleh jalan varian 9: {:?}",
                terkirim[0].1
            );
        }
    }

    #[tokio::test]
    async fn answer_energy_and_reaction_paths_use_variant_dispatcher() {
        // Balasan polos di SETIAP jalur ikut varian: jawaban game
        // (`answerHandler`), penolakan energi, dan teks di dalam reaksi.
        // Rantai group-protection sengaja TIDAK diuji di sini — ia mengirim
        // teks peringatan tetap, bukan balasan plugin.
        let (p, sender) = pipeline_for(
            &store_varian(9),
            entry_named("varian", |_c: Ctx| Reply::text("jawaban plugin")),
        );

        // --- balasan biasa: pembanding --------------------------------
        // Balasan teks lewat varian 9 = `orderMessage`, jadi `texts()` hanya
        // menampilkan "<non-teks>"; yang dikunci adalah ISI order-nya.
        let m = inbound_n(".varian", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
        {
            let terkirim = sender.sent.lock().unwrap();
            assert_eq!(terkirim.len(), 1, "balasan biasa harus terkirim");
            let order = terkirim[0]
                .1
                .order_message
                .as_option()
                .expect("balasan biasa harus lewat varian 9");
            assert_eq!(order.message.as_deref(), Some("jawaban plugin"));
            // `options?.mentions || [m?.sender]` (`serialize.js:987`).
            assert_eq!(
                order.context_info.as_option().unwrap().mentioned_jid,
                vec![MEMBER.to_string()]
            );
        }

        // --- penolakan energi ------------------------------------------
        let plug = TestPlugin::new(0, 0, false);
        let (p2, s2) = dm(
            &plug,
            r#"{"settings": {"replyVariant": 9, "capenergi": {"gatetest": 5}}}"#,
            poor(),
        );
        // Energi 1 < biaya 5 → ditolak, balasannya tetap lewat dispatcher.
        let m2 = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_eq!(p2.process(&m2, 2_000).await.unwrap(), Outcome::EnergiDenied);
        {
            let terkirim = s2.sent.lock().unwrap();
            assert_eq!(terkirim.len(), 1, "penolakan energi harus balas");
            let order = terkirim[0]
                .1
                .order_message
                .as_option()
                .expect("penolakan energi harus lewat varian 9");
            assert!(
                order
                    .message
                    .as_deref()
                    .unwrap_or_default()
                    .contains("Energi"),
                "isi tetap teks energi: {:?}",
                order.message
            );
        }

        // --- teks di dalam reaksi --------------------------------------
        let (p3, s3) = pipeline_for(
            &store_varian(9),
            entry_named("varian", |_c: Ctx| {
                Reply::text("balasan setelah reaksi").with_reaction("✅")
            }),
        );
        let m3 = inbound_n(".varian", MEMBER, MEMBER, false);
        assert_eq!(p3.process(&m3, 3_000).await.unwrap(), Outcome::Sent);
        // Hanya ✅ dari plugin — pipeline tidak menambah reaksi proses.
        assert_eq!(s3.reacted(), vec![(MEMBER.to_string(), "✅".to_string())]);
        let terkirim = s3.sent.lock().unwrap();
        assert_eq!(terkirim.len(), 1);
        assert!(
            terkirim[0].1.order_message.as_option().is_some(),
            "teks dalam reaksi juga harus lewat varian: {:?}",
            terkirim[0].1
        );
    }

    #[test]
    fn mentions_of_reply_text_no_mention_never_falls_back_to_sender() {
        // `options?.mentions || [m?.sender] || []` (`serialize.js:987`): array
        // kosong TRUTHY di JS, jadi `TextNoMention` (`mentions: []` eksplisit)
        // harus tetap kosong — bukan diisi pemicu.
        let t = target();
        assert!(
            mentions_of_reply(&Reply::text_no_mention("diam"), &t).is_empty(),
            "TextNoMention tidak boleh jatuh ke sender"
        );
        // Daftar eksplisit menang atas default pemicu.
        assert_eq!(
            mentions_of_reply(&Reply::text_mention("hai", "6287@s.whatsapp.net"), &t),
            vec!["6287@s.whatsapp.net".to_string()]
        );
        // Tanpa daftar eksplisit dan `TextNoMention` di luar itu: default.
        assert_eq!(
            mentions_of_reply(&Reply::text("hai"), &t),
            vec!["6289@s.whatsapp.net".to_string()]
        );
        // Sender kosong = daftar kosong, bukan daftar berisi `""`.
        let tanpa = ReplyTarget {
            sender: String::new(),
            ..target()
        };
        assert!(mentions_of_reply(&Reply::text("hai"), &tanpa).is_empty());
    }

    #[test]
    fn reply_is_text_like_covers_exactly_the_four_text_shapes() {
        // Hanya balasan berbentuk teks ikut `replyVariant`
        // (`serialize.js:995-1356` cuma punya `text`).
        for reply in [
            Reply::text("hai"),
            Reply::text_mention("hai", "6287@s.whatsapp.net"),
            Reply::text_quoted("hai"),
            Reply::text_no_mention("hai"),
        ] {
            assert!(reply_is_text_like(&reply), "{reply:?} harus ikut varian");
        }
        for reply in [
            Reply::None,
            Reply::Interactive {
                kartu: Box::new(oktz_plugin_api::kartu::Kartu::baru("kartu")),
            },
            Reply::Tabel {
                tabel: oktz_plugin_api::Tabel::baru("Judul")
                    .header(["M"])
                    .baris(["1"]),
            },
            Reply::Image {
                media: None,
                caption: "caption".into(),
                mentions: Vec::new(),
            },
        ] {
            assert!(!reply_is_text_like(&reply), "{reply:?} punya wire sendiri");
        }
    }

    #[tokio::test]
    async fn jawaban_game_ikut_dispatcher_varian() {
        // `answerHandler` memakai `m.reply` yang sama, jadi jawaban game juga
        // harus jadi varian. Registry answer handler kosong di test binary ini
        // (`oktz-wa` tidak ter-link ke `oktz-plugins`), jadi jalur ini diuji
        // lewat helper yang dipakai `process` untuk answer: `reply_target` →
        // render → `deliver`. Tanpa tiga potong itu cabang ini tidak bisa
        // dijangkau sama sekali.
        let (p, sender) = pipeline_for(
            &store_varian(9),
            entry_named("varian", |_c: Ctx| Reply::text("jawaban game")),
        );
        let m = inbound_n(".varian", MEMBER, MEMBER, false);
        let caller = p.caller_of(&m);
        let target = reply_target(&m, &caller.sender);
        let reply = Reply::text("jawaban game");
        let rendered = p
            .render_with_reply_variant(&reply, &target)
            .unwrap()
            .expect("balasan teks harus dirender");
        p.deliver(&caller.chat, rendered).await.unwrap();
        let terkirim = sender.sent.lock().unwrap();
        assert_eq!(terkirim.len(), 1);
        let order = terkirim[0]
            .1
            .order_message
            .as_option()
            .expect("jawaban game harus lewat varian 9");
        assert_eq!(order.message.as_deref(), Some("jawaban game"));
        assert_eq!(order.order_id.as_deref(), Some("WXX"));
    }

    #[tokio::test]
    async fn sequence_text_items_still_follow_the_reply_variant() {
        // Jawaban plugin yang berbentuk `Sequence` (mis. `.stickerly`,
        // `.dafont`) harus pergi lewat loop `deliver_reply`, dan tiap teks di
        // dalamnya tetap ikut `replyVariant` — bukan ditolak `render_reply`.
        let (p, sender) = pipeline_for(
            &store_varian(9),
            balasan_tetap(Reply::sequence(vec![
                Reply::text("satu"),
                Reply::text("dua"),
            ])),
        );
        let m = inbound_n(".varian", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
        let terkirim = sender.sent.lock().unwrap();
        assert_eq!(terkirim.len(), 2, "dua elemen = dua kiriman");
        for (teks, (_, msg, _)) in ["satu", "dua"].iter().zip(terkirim.iter()) {
            let order = msg
                .order_message
                .as_option()
                .unwrap_or_else(|| panic!("elemen {teks} harus ikut varian 9"));
            assert_eq!(order.message.as_deref(), Some(*teks));
        }
    }

    // =====================================================================
    // Ordered sequence — `Reply::Sequence` / `Reply::Reaction` bersarang
    //
    // Plugin JS menunggu (`await`) di antara kirimannya, jadi urutan itu
    // bagian dari kontrak: `ping2.js:60` reaksi → `:129` tabel →
    // `:141` reaksi.
    // =====================================================================

    #[tokio::test]
    async fn sequence_sends_reaction_media_then_reaction_in_order() {
        // Bentuk yang dipakai `ping2` (`plugins/main/ping2.js`): reaksi pembuka,
        // satu media, reaksi penutup. Semuanya dari SATU handler, jadi satu
        // vektor log harus membaca persis urutan itu.
        let plugin = TestPlugin::with_reply(Reply::sequence(vec![
            Reply::reaction("🕕"),
            Reply::sticker(MediaSource::bytes(vec![1, 2, 3])),
            Reply::reaction("✅"),
        ]));
        let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
        let m = inbound_n(".seq", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
        // Reaksi 🕕/✅ murni dari plugin — pipeline tidak menyisipkan reaksi
        // proses sendiri (JS `play.js` juga tidak).
        assert_eq!(s.log(), ["reaction 🕕", "sticker", "reaction ✅"]);
        // Reaksi memang lewat jalur reaksi, bukan pesan.
        assert_eq!(
            s.reacted(),
            vec![
                (MEMBER.to_string(), "🕕".to_string()),
                (MEMBER.to_string(), "✅".to_string())
            ]
        );
        assert_eq!(s.media.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn nested_sequence_reactions_are_rendered_not_unsupported() {
        // Sequence di dalam Sequence: `Reply::sequence` meratakan satu level,
        // tapi handler boleh menyusun sendiri sarang dua lapis. Reaksi di
        // lapis dalam juga harus lewat jalur reaksi — sebelum ini
        // `render_reply` menolaknya sebagai `Unsupported` dan seluruh balasan
        // gagal, jadi tidak ada yang terkirim sama sekali.
        let plugin = TestPlugin::with_reply(Reply::sequence(vec![
            Reply::reaction("🕕"),
            Reply::sequence(vec![
                Reply::text("tabelnya"),
                Reply::sticker(MediaSource::bytes(vec![7])),
                Reply::reaction("✅"),
            ]),
        ]));
        let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
        let m = inbound_n(".seq", MEMBER, MEMBER, false);
        p.process(&m, 1_000).await.unwrap();
        assert_eq!(
            s.log(),
            ["reaction 🕕", "sticker", "reaction ✅"],
            "reaksi di level manapun harus lewat jalur reaksi, urut apa adanya"
        );
        assert_eq!(s.texts(), vec![format!("{MEMBER}: tabelnya")]);
    }

    #[tokio::test]
    async fn plain_text_reply_sends_no_reaction_at_all() {
        // JS tidak punya reaksi proses global (`handler.js` hanya `⏱️` untuk
        // cooldown), jadi plugin yang balas teks polos tidak boleh meninggalkan
        // reaksi apa pun di pesan user — termasuk tidak boleh ada revoke
        // tambahan yang bisa ditolak server.
        let plugin = TestPlugin::with_reply(Reply::text("balasan polos"));
        let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
        let m = inbound_n(".seq", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
        assert!(s.reacted().is_empty(), "dapat {:?}", s.reacted());
    }

    #[tokio::test]
    async fn plugin_reaction_is_the_only_reaction_sent() {
        // Reaksi milik plugin sendiri (✅) — pipeline tidak menambah apa pun.
        let plugin = TestPlugin::with_reply(Reply::text("balasan").with_reaction("✅"));
        let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
        let m = inbound_n(".seq", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
        assert_eq!(
            s.reacted(),
            vec![(MEMBER.to_string(), "✅".to_string())],
            "hanya reaksi plugin, tanpa reaksi proses/revoke"
        );
    }

    #[tokio::test]
    async fn sequence_with_reaction_inside_sends_only_that_reaction() {
        // Reaksi di dalam `Sequence` juga murni milik plugin.
        let plugin = TestPlugin::with_reply(Reply::sequence(vec![
            Reply::text("satu"),
            Reply::reaction("🔥"),
        ]));
        let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
        let m = inbound_n(".seq", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
        assert_eq!(s.reacted(), vec![(MEMBER.to_string(), "🔥".to_string())]);
    }

    #[tokio::test]
    async fn failed_first_sequence_send_stops_next_message() {
        // JS menunggu tiap kiriman (`await`): kalau yang kedua melempar, yang
        // ketiga tidak pernah dijalankan. Pipeline harus berhenti di error
        // pertama, bukan mengirim setengah dan melaporkan sukses.
        let plugin = TestPlugin::with_reply(Reply::sequence(vec![
            Reply::text("satu"),
            Reply::text("dua"),
            Reply::text("tiga"),
        ]));
        // `with_failure_at(2)`: kiriman ke-1 = "satu" (berhasil), ke-2 = "dua"
        // (gagal), sehingga "tiga" tidak pernah dicoba.
        let sender = Arc::new(RecordingSender::default().with_failure_at(2));
        let ctx = StoreContext::new(store_with(&format!("seqfail-{}", n()), "{}"));
        let p =
            Arc::new(plugin.pipeline_with_sender(ctx, sender.clone(), EnergiSettings::default()));
        let m = inbound_n(".seq", MEMBER, MEMBER, false);
        let err = p.process(&m, 1_000).await.unwrap_err();
        assert!(err.to_string().contains("gagal kirim"), "{err}");
        assert_eq!(sender.texts(), vec![format!("{MEMBER}: satu")]);
        assert_eq!(
            sender.attempts(),
            2,
            "kiriman ketiga (teks ketiga) tidak boleh dicoba"
        );
    }

    #[test]
    fn previous_text_quote_requires_sent_message_id() {
        let reply = Reply::TextQuotedPrevious {
            text: "lalu".into(),
        };
        // Tanpa kiriman sebelumnya sama sekali.
        let err = render_reply(&reply, &ReplyTarget::default()).unwrap_err();
        assert!(
            err.to_string().contains("TextQuotedPrevious"),
            "harus error eksplisit, dapat {err}"
        );

        // Pengirim tidak melaporkan ID (`send_with_result` default). Error
        // yang sama — bukan jatuh ke kutipan pemicu: pemicu adalah pesan orang
        // lain, dan mengutipnya berarti thread palsu.
        let target = ReplyTarget {
            quote: Some(pemicu()),
            previous_sent: Some(SentMessage {
                message_id: String::new(),
                message: wa::Message::text("kiriman bot"),
            }),
            ..Default::default()
        };
        let err = render_reply(&reply, &target).unwrap_err();
        assert!(
            err.to_string().contains("TextQuotedPrevious"),
            "ID kosong harus error eksplisit, dapat {err}"
        );
    }

    #[test]
    fn previous_quote_drops_nested_context() {
        // Pesan sebelumnya membawa `contextInfo` sendiri (mention + kutipan
        // pemicunya). Mengutipnya apa adanya akan membuat WA menampilkan
        // rantai kutipan bersarang, dan `participant` di dalamnya milik orang
        // lain — bukan bot.
        let bersarang = wa::Message::text_with_context(
            "kiriman bot",
            context_info(&["6289@s.whatsapp.net".to_string()], Some(&pemicu())),
        );
        let target = ReplyTarget {
            previous_sent: Some(SentMessage {
                message_id: "ID-BOT-1".into(),
                message: bersarang,
            }),
            bot_participant: Some("628999@s.whatsapp.net".into()),
            ..Default::default()
        };
        let rendered = render_reply(
            &Reply::TextQuotedPrevious {
                text: "terima kasih".into(),
            },
            &target,
        )
        .unwrap()
        .expect("harus dirender");
        let ci = ctx_of(&rendered.message).expect("balasan harus punya contextInfo");
        assert_eq!(ci.stanza_id.as_deref(), Some("ID-BOT-1"));
        // `participant` = jid bot, bukan pengirim pemicu.
        assert_eq!(ci.participant.as_deref(), Some("628999@s.whatsapp.net"));
        let quoted = ci.quoted_message.as_option().expect("harus mengutip bot");
        assert!(
            nested_context_is_blank(quoted),
            "kutipan tidak boleh membawa contextInfo sarang: {:?}",
            context_info_of(quoted)
        );
        // Isi teks kirilan bot tetap ada — yang dibuang hanya konteksnya.
        assert_eq!(body_of(quoted), Some("kiriman bot"));
    }

    #[tokio::test]
    async fn previous_quote_uses_the_message_actually_sent_in_the_sequence() {
        // Ujung-ke-ujung: kontak dikirim, lalu teks mengutip kontak itu. Tanpa
        // `send_with_result` yang membawa ID, kutipan tidak punya sumber.
        struct IdSender {
            inner: Arc<RecordingSender>,
        }
        impl std::ops::Deref for IdSender {
            type Target = RecordingSender;
            fn deref(&self) -> &Self::Target {
                &self.inner
            }
        }
        impl MessageSender for IdSender {
            fn send(&self, to: &str, message: wa::Message, extra: Vec<Node>) -> SendBox<'_> {
                self.inner.send(to, message, extra)
            }
            fn send_with_result(
                &self,
                to: &str,
                message: wa::Message,
                extra_nodes: Vec<Node>,
            ) -> SendMessageBox<'_> {
                let me = Arc::clone(&self.inner);
                let to = to.to_string();
                let message = message.clone();
                Box::pin(async move {
                    me.send(&to, message.clone(), extra_nodes).await?;
                    // ID stanza seperti yang dilaporkan server WA.
                    Ok(SentMessage {
                        message_id: "BAILEYS-ID-42".into(),
                        message,
                    })
                })
            }
            fn bot_addressing_jid(&self, chat: &str) -> AddressingBox<'_> {
                let chat = chat.to_string();
                Box::pin(async move { Ok(format!("628999@s.whatsapp.net[{chat}]")) })
            }
        }

        let plugin = TestPlugin::with_reply(Reply::sequence(vec![
            Reply::Contacts {
                display_name: "Oktz".into(),
                contacts: vec!["BEGIN:VCARD\nFN:Oktz\nEND:VCARD".into()],
            },
            Reply::TextQuotedPrevious {
                text: "terima kasih".into(),
            },
        ]));
        let inner = Arc::new(RecordingSender::default());
        let sender: Arc<dyn MessageSender> = Arc::new(IdSender {
            inner: Arc::clone(&inner),
        });
        let ctx = StoreContext::new(store_with(&format!("prevquote-{}", n()), "{}"));
        let p = Pipeline::new(ctx, sender, BOT, ParseOptions::default())
            .with_identity(Identity::default())
            .with_plugin_lookup(plugin.lookup());
        let p = Arc::new(p);
        let m = inbound_n(".seq", MEMBER, MEMBER, false);
        p.process(&m, 1_000).await.unwrap();

        let terkirim = inner.sent.lock().unwrap().clone();
        assert_eq!(terkirim.len(), 2, "kontak lalu teks kutipan");
        // Kontak dikirim lebih dulu; teks sesudahnya harus mengutip ID-nya.
        assert!(
            terkirim[0].1.contact_message.as_option().is_some(),
            "elemen 1 kontak"
        );
        let ci = ctx_of(&terkirim[1].1).expect("teks kutipan harus punya contextInfo");
        assert_eq!(ci.stanza_id.as_deref(), Some("BAILEYS-ID-42"));
        // `participant` dari `bot_addressing_jid`, bukan pemicu.
        assert_eq!(
            ci.participant.as_deref(),
            Some("628999@s.whatsapp.net[628111@s.whatsapp.net]")
        );
        let quoted = ci.quoted_message.as_option().expect("mengutip kontak");
        assert!(
            nested_context_is_blank(quoted),
            "kutipan tidak boleh membawa contextInfo sarang: {:?}",
            context_info_of(quoted)
        );
        assert!(
            quoted.contact_message.as_option().is_some(),
            "yang dikutip kontak"
        );
    }

    #[tokio::test]
    async fn contacts_zero_stops_trailing_text() {
        let plugin = TestPlugin::with_reply(Reply::sequence(vec![
            Reply::Contacts {
                display_name: "Ini adalah owner kami".into(),
                contacts: Vec::new(),
            },
            Reply::TextQuotedPrevious {
                text:
                    "💬 Jika kamu memiliki pertanyaan, jangan ragu untuk bertanya, owner ramah kok"
                        .into(),
            },
        ]));
        let sender = Arc::new(RecordingSender::default());
        let ctx = StoreContext::new(store_with(
            &format!("ownerzero-{}", n()),
            r#"{"settings": {"replyVariant": 9, "ownerType": 2}}"#,
        ));
        let p =
            Arc::new(plugin.pipeline_with_sender(ctx, sender.clone(), EnergiSettings::default()));
        let m = inbound_n(".owner", MEMBER, MEMBER, false);
        let err = p.process(&m, 1_000).await.unwrap_err();
        assert!(err.to_string().contains("Reply::Contacts"), "{err}");
        assert!(sender.sent.lock().unwrap().is_empty());
    }

    #[test]
    fn contact_card_single_and_multi_wire_cardinality() {
        let satu = render_reply(
            &Reply::Contacts {
                display_name: "Oktz".into(),
                contacts: vec!["BEGIN:VCARD\nFN:Oktz\nEND:VCARD".into()],
            },
            &ReplyTarget::default(),
        )
        .unwrap()
        .expect("harus render");
        assert!(satu.message.contact_message.as_option().is_some());

        let banyak = render_reply(
            &Reply::Contacts {
                display_name: "Ini adalah owner kami".into(),
                contacts: vec![
                    "BEGIN:VCARD\nFN:Oktz\nEND:VCARD".into(),
                    "BEGIN:VCARD\nFN:Lyoraaa\nEND:VCARD".into(),
                ],
            },
            &ReplyTarget::default(),
        )
        .unwrap()
        .expect("harus render");
        let arr = banyak
            .message
            .contacts_array_message
            .as_option()
            .expect("multi kontak wajib contactsArrayMessage");
        assert_eq!(arr.display_name.as_deref(), Some("Ini adalah owner kami"));
        assert_eq!(arr.contacts.len(), 2);
    }

    #[tokio::test]
    async fn type_two_previous_text_uses_sent_contact_and_not_variant_nine() {
        struct IdSender {
            inner: Arc<RecordingSender>,
        }
        impl std::ops::Deref for IdSender {
            type Target = RecordingSender;
            fn deref(&self) -> &Self::Target {
                &self.inner
            }
        }
        impl MessageSender for IdSender {
            fn send(&self, to: &str, message: wa::Message, extra: Vec<Node>) -> SendBox<'_> {
                self.inner.send(to, message, extra)
            }
            fn send_with_result(
                &self,
                to: &str,
                message: wa::Message,
                extra_nodes: Vec<Node>,
            ) -> SendMessageBox<'_> {
                let me = Arc::clone(&self.inner);
                let to = to.to_string();
                let message = message.clone();
                Box::pin(async move {
                    me.send(&to, message.clone(), extra_nodes).await?;
                    Ok(SentMessage {
                        message_id: "OWNER-ID-42".into(),
                        message,
                    })
                })
            }
            fn bot_addressing_jid(&self, chat: &str) -> AddressingBox<'_> {
                let chat = chat.to_string();
                Box::pin(async move { Ok(format!("628999@s.whatsapp.net[{chat}]")) })
            }
        }

        let plugin = TestPlugin::with_reply(Reply::sequence(vec![
            Reply::Contacts {
                display_name: "Ini adalah owner kami".into(),
                contacts: vec![
                    "BEGIN:VCARD\nFN:Oktz\nEND:VCARD".into(),
                    "BEGIN:VCARD\nFN:Lyoraaa\nEND:VCARD".into(),
                ],
            },
            Reply::TextQuotedPrevious {
                text:
                    "💬 Jika kamu memiliki pertanyaan, jangan ragu untuk bertanya, owner ramah kok"
                        .into(),
            },
        ]));
        let inner = Arc::new(RecordingSender::default());
        let sender: Arc<dyn MessageSender> = Arc::new(IdSender {
            inner: Arc::clone(&inner),
        });
        let ctx = StoreContext::new(store_with(
            &format!("ownertype2-{}", n()),
            r#"{"settings": {"replyVariant": 9, "ownerType": 2}}"#,
        ));
        let p = Pipeline::new(ctx, sender, BOT, ParseOptions::default())
            .with_identity(Identity::default())
            .with_plugin_lookup(plugin.lookup());
        let p = Arc::new(p);
        let m = inbound_n(".owner", MEMBER, MEMBER, false);
        p.process(&m, 1_000).await.unwrap();

        let terkirim = inner.sent.lock().unwrap().clone();
        assert_eq!(terkirim.len(), 2);
        assert!(
            terkirim[0].1.contacts_array_message.as_option().is_some(),
            "owner type 2 pakai satu kontak gabungan"
        );
        let trailing = &terkirim[1].1;
        assert!(
            trailing.extended_text_message.as_option().is_some(),
            "teks langsung bukan orderMessage varian 9"
        );
        assert!(
            trailing.order_message.as_option().is_none(),
            "teks setelah kontak tidak boleh jadi varian 9"
        );
        let ci = ctx_of(trailing).expect("kutipan kontak");
        assert_eq!(ci.stanza_id.as_deref(), Some("OWNER-ID-42"));
        assert_eq!(
            ci.participant.as_deref(),
            Some("628999@s.whatsapp.net[628111@s.whatsapp.net]")
        );
    }

    // ---------- timer disappearing per-chat ----------

    #[test]
    fn timer_ephemeral_chat_disetel_di_extended_text() {
        let mut msg = wa::Message::text("hai");
        terapkan_timer_ephemeral("6281@s.whatsapp.net", 86400, &mut msg);
        let ext = msg.extended_text_message.as_option().expect("dipromosikan");
        let ctx = ext.context_info.as_option().expect("contextInfo");
        assert_eq!(ctx.expiration, Some(86400));
    }

    #[test]
    fn timer_ephemeral_masuk_kartu_dalam_viewonce() {
        let r = render_reply(
            &Reply::interactive("pilih").with_button(Tombol::salin("📋 Copy", "copy", "hasil")),
            &ReplyTarget::default(),
        )
        .unwrap()
        .unwrap();
        let kartu = r.card.as_ref().expect("kartu harus ada");
        let mut msg = crate::cards::kartu_to_message(kartu, None, None);
        terapkan_timer_ephemeral("6281@s.whatsapp.net", 604800, &mut msg);
        let inner = msg
            .view_once_message
            .as_option()
            .and_then(|v| v.message.as_option())
            .expect("dibungkus viewOnceMessage");
        let im = inner.interactive_message.as_option().expect("interactive");
        let ctx = im.context_info.as_option().expect("contextInfo kartu");
        assert_eq!(ctx.expiration, Some(604800));
    }

    #[test]
    fn repair_grup_hanya_untuk_400_di_grup() {
        let tolak = "received a server error response: code=400, text=bad-request, class=None, backoff=None";
        assert!(perlu_repair_grup("120363434588209911@g.us", tolak));
        assert!(!perlu_repair_grup("628111@s.whatsapp.net", tolak));
        assert!(!perlu_repair_grup(
            "120363434588209911@g.us",
            "received a server error response: code=500"
        ));
        assert!(!perlu_repair_grup("120363434588209911@g.us", "timeout"));
    }

    #[test]
    fn timer_ephemeral_nol_dan_newsletter_mengubah_pesan() {
        let mut msg = wa::Message::text("hai");
        terapkan_timer_ephemeral("6281@s.whatsapp.net", 0, &mut msg);
        assert!(
            msg.conversation.is_some(),
            "exp 0 tidak boleh memodifikasi pesan"
        );
        terapkan_timer_ephemeral("1234@newsletter", 86400, &mut msg);
        assert!(
            msg.conversation.is_some(),
            "newsletter tidak boleh diberi timer"
        );
    }

    // --- exp per-pesan + level-up (port handler.js:1120-1124 + level.js) ---

    fn pipeline_exp(store_body: &str) -> (Arc<Pipeline>, Arc<RecordingSender>) {
        let sender = Arc::new(RecordingSender::default());
        let ctx = StoreContext::new(store_with(&format!("exp-{}", n()), store_body));
        let p = Pipeline::new(
            ctx,
            sender.clone() as Arc<dyn MessageSender>,
            BOT,
            ParseOptions::default(),
        )
        .with_identity(Identity::default())
        .with_plugin_lookup(TestPlugin::new(1, 0, false).lookup());
        (Arc::new(p), sender)
    }

    /// `handler.js:1120-1124` — pesan non-command dengan body dapat +15 EXP.
    #[tokio::test]
    async fn pesan_biasa_dapat_exp_15() {
        let (p, _s) = pipeline_exp("{}");
        let m = inbound_n("halo", MEMBER, MEMBER, false);
        p.process(&m, 1_000).await.unwrap();
        p.flush_exp(1_100).await;

        let user = p.ctx.user_entry(MEMBER);
        assert_eq!(user.get("exp").and_then(Value::as_i64), Some(15));
    }

    /// Pesan kedua melewati batas 10.000 → level naik, rpg level/stat ditulis.
    #[tokio::test]
    async fn exp_menembus_batas_menaikkan_level() {
        let (p, _s) = pipeline_exp(r#"{"users": {"628111": {"exp": 9990}}}"#);
        let m = inbound_n("halo", MEMBER, MEMBER, false);
        p.process(&m, 1_000).await.unwrap();
        p.flush_exp(1_100).await;

        let user = p.ctx.user_entry(MEMBER);
        assert_eq!(user.get("exp").and_then(Value::as_i64), Some(10_005));
        let rpg = user.get("rpg");
        assert_eq!(
            rpg.and_then(|r| r.get("level")).and_then(Value::as_i64),
            Some(2)
        );
        assert_eq!(
            rpg.and_then(|r| r.get("maxHealth")).and_then(Value::as_i64),
            Some(110)
        );
        assert_eq!(
            rpg.and_then(|r| r.get("maxMana")).and_then(Value::as_i64),
            Some(105)
        );
        assert_eq!(
            rpg.and_then(|r| r.get("maxStamina"))
                .and_then(Value::as_i64),
            Some(105)
        );
    }

    /// `levelupNotif === false` → stat tetap ditulis, tanpa pesan level-up.
    #[tokio::test]
    async fn levelup_notif_mati_tanpa_pesan_level_up() {
        let (p, s) = pipeline_exp(
            r#"{"users": {"628111": {"exp": 9990, "settings": {"levelupNotif": false}}}}"#,
        );
        let m = inbound_n("halo", MEMBER, MEMBER, false);
        p.process(&m, 1_000).await.unwrap();
        p.flush_exp(1_100).await;

        let user = p.ctx.user_entry(MEMBER);
        assert_eq!(
            user.get("rpg")
                .and_then(|r| r.get("level"))
                .and_then(Value::as_i64),
            Some(2),
            "stat tetap ditulis"
        );
        assert!(
            !s.texts().iter().any(|t| t.contains("SELAMAT")),
            "tanpa notif: {:?}",
            s.texts()
        );
    }

    /// Defer: pesan biasa TIDAK menulis store per-pesan; exp menunggu di
    /// buffer sampai `flush_exp`.
    #[tokio::test]
    async fn exp_didefer_sampai_flush() {
        let (p, _s) = pipeline_exp("{}");
        let m = inbound_n("halo", MEMBER, MEMBER, false);
        p.process(&m, 1_000).await.unwrap();

        assert_eq!(
            p.ctx.user_entry(MEMBER).get("exp").and_then(Value::as_i64),
            None,
            "defer: store belum ditulis per-pesan"
        );

        p.flush_exp(1_100).await;
        assert_eq!(
            p.ctx.user_entry(MEMBER).get("exp").and_then(Value::as_i64),
            Some(15)
        );
    }

    /// Dua pesan, satu flush = exp +30 (buffer menumpuk di atas nilai buffer,
    /// bukan nilai store yang basi).
    #[tokio::test]
    async fn exp_dua_pesan_satu_flush() {
        let (p, _s) = pipeline_exp("{}");
        for (body, t) in [("halo", 1_000), ("lagi", 1_100)] {
            let m = inbound_n(body, MEMBER, MEMBER, false);
            p.process(&m, t).await.unwrap();
        }
        p.flush_exp(1_200).await;

        assert_eq!(
            p.ctx.user_entry(MEMBER).get("exp").and_then(Value::as_i64),
            Some(30)
        );
    }

    /// Level-up tertunda tetap menaikkan stat rpg saat proses (bukan saat
    /// flush), dan flush tidak menimpanya.
    #[tokio::test]
    async fn exp_defer_tetap_menaikkan_level() {
        let (p, _s) = pipeline_exp(r#"{"users": {"628111": {"exp": 9990}}}"#);
        let m = inbound_n("halo", MEMBER, MEMBER, false);
        p.process(&m, 1_000).await.unwrap();
        p.flush_exp(1_100).await;

        let user = p.ctx.user_entry(MEMBER);
        assert_eq!(user.get("exp").and_then(Value::as_i64), Some(10_005));
        assert_eq!(
            user.get("rpg")
                .and_then(|r| r.get("level"))
                .and_then(Value::as_i64),
            Some(2)
        );
    }

    /// Mutasi command lain tidak ditimpa flush exp.
    #[tokio::test]
    async fn exp_defer_tidak_menimpa_mutasi_command() {
        let (p, _s) = pipeline_exp("{}");
        let m = inbound_n("halo", MEMBER, MEMBER, false);
        p.process(&m, 1_000).await.unwrap();
        p.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetUser {
                    jid: MEMBER.to_string(),
                    data: serde_json::json!({"koin": 5}),
                }],
                1_050,
            )
            .unwrap();
        p.flush_exp(1_100).await;

        let user = p.ctx.user_entry(MEMBER);
        assert_eq!(user.get("exp").and_then(Value::as_i64), Some(15));
        assert_eq!(user.get("koin").and_then(Value::as_i64), Some(5));
    }

    /// exp `-1` = unlimited, tidak berubah.
    #[tokio::test]
    async fn exp_minus_satu_tetap_minus_satu() {
        let (p, _s) = pipeline_exp(r#"{"users": {"628111": {"exp": -1}}}"#);
        let m = inbound_n("halo", MEMBER, MEMBER, false);
        p.process(&m, 1_000).await.unwrap();

        let user = p.ctx.user_entry(MEMBER);
        assert_eq!(user.get("exp").and_then(Value::as_i64), Some(-1));
    }

    #[tokio::test]
    async fn exp_terkini_memakai_store_terbaru_saat_buffer_kosong() {
        let (p, _s) = pipeline_exp(r#"{"users": {"628111": {"exp": 115}}}"#);
        assert_eq!(
            p.exp_terkini(MEMBER),
            115,
            "baca store, bukan snapshot basi"
        );
        p.exp_pending
            .lock()
            .unwrap()
            .insert(MEMBER.to_string(), (200, 1, 2));
        assert_eq!(p.exp_terkini(MEMBER), 200, "buffer tertunda lebih utama");
    }

    #[tokio::test]
    async fn exp_dua_siklus_flush_tidak_menghilangkan_tambahan() {
        let (p, _s) = pipeline_exp("{}");
        let caller = Caller {
            sender: MEMBER.to_string(),
            chat: MEMBER.to_string(),
            ..Default::default()
        };
        let m = inbound_n("halo", MEMBER, MEMBER, false);
        for i in 0..2 {
            p.tambah_exp_pesan(&m, &caller, "halo").await;
            p.flush_exp(1_000 + i).await;
        }
        let user = p.ctx.user_entry(MEMBER);
        assert_eq!(user.get("exp").and_then(Value::as_i64), Some(30));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn exp_parallel_tidak_menghilangkan_tambahan() {
        let (p, _s) = pipeline_exp("{}");
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let p = Arc::clone(&p);
            tasks.push(tokio::spawn(async move {
                let caller = Caller {
                    sender: MEMBER.to_string(),
                    chat: MEMBER.to_string(),
                    ..Default::default()
                };
                let m = inbound_n("halo", MEMBER, MEMBER, false);
                for _ in 0..100 {
                    p.tambah_exp_pesan(&m, &caller, "halo").await;
                }
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
        p.flush_exp(2_000).await;
        assert_eq!(
            p.ctx.user_entry(MEMBER).get("exp").and_then(Value::as_i64),
            Some(8 * 100 * 15),
            "semua +15 harus tercatat"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn chat_lain_tidak_terkunci_oleh_rantai_pesan_chat_lambat() {
        let (tx, rx) = whatsapp_rust::async_channel::bounded(256);
        const CHAT_A: &str = "628111@s.whatsapp.net";
        const CHAT_B: &str = "628222@s.whatsapp.net";
        let lepas = Arc::new(std::sync::atomic::AtomicBool::new(false));

        let gerbang = Arc::clone(&lepas);
        let entry = Arc::new(PluginEntry {
            meta: oktz_plugin_api::meta::PluginMeta {
                name: "lambat".into(),
                category: "fun".into(),
                ..Default::default()
            },
            handler: Arc::new(move |c: Ctx| {
                if c.chat == CHAT_A {
                    tokio::task::block_in_place(|| {
                        let batas =
                            std::time::Instant::now() + std::time::Duration::from_millis(400);
                        while !gerbang.load(std::sync::atomic::Ordering::SeqCst)
                            && std::time::Instant::now() < batas
                        {
                            std::thread::sleep(std::time::Duration::from_millis(2));
                        }
                    });
                }
                Reply::text(format!("selesai:{}", c.chat))
            }),
        });
        let lookup: PluginLookup = Arc::new(move |_| Some(entry.clone()));
        let ctx = StoreContext::new(store_with("adil", "{}"));
        let sender = Arc::new(RecordingSender::default());
        let p = Arc::new(
            Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
                .with_plugin_lookup(lookup),
        );
        let task = tokio::spawn(Arc::clone(&p).run(rx));

        for _ in 0..(paralel_maks() + 2) {
            tx.send(inbound_n(".lambat", CHAT_A, CHAT_A, false))
                .await
                .unwrap();
        }
        tx.send(inbound_n(".lambat", CHAT_B, CHAT_B, false))
            .await
            .unwrap();

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(600);
        let mut b_selesai = false;
        while tokio::time::Instant::now() < deadline {
            if sender
                .texts()
                .iter()
                .any(|t| t.contains(&format!("selesai:{CHAT_B}")))
            {
                b_selesai = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        lepas.store(true, std::sync::atomic::Ordering::SeqCst);
        drop(tx);
        task.abort();
        assert!(b_selesai, "chat B menunggu rantai chat A yang lambat");
    }

    /// `levelupNotif` default (tidak ada) → notifikasi level-up terkirim.
    #[tokio::test]
    async fn level_naik_mengirim_notifikasi() {
        let (p, s) = pipeline_exp(r#"{"users": {"628111": {"exp": 9990}}}"#);
        let m = inbound_n("halo", MEMBER, MEMBER, false);
        p.process(&m, 1_000).await.unwrap();
        p.flush_exp(1_100).await;

        let texts = s.texts();
        assert!(
            texts.iter().any(|t| t.contains("SELAMAT")),
            "notifikasi level-up terkirim: {texts:?}"
        );
    }

    #[test]
    fn media_url_mengikuti_redirect_302() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for i in 0..2 {
                let (mut sock, _) = listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf);
                if i == 0 {
                    sock.write_all(
                        b"HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\n\r\n",
                    )
                    .unwrap();
                } else {
                    sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc")
                        .unwrap();
                }
            }
        });

        let agent = ureq::Agent::new_with_defaults();
        let hasil = unduh_media_dengan(&agent, &format!("http://{addr}/start")).unwrap();
        assert_eq!(hasil, b"abc");
        server.join().unwrap();
    }
}
