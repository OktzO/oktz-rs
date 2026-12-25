use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result};
use oktz_core::i18n::{self, keys::log as i18n_log};
use oktz_plugin_api::UreqHttp;
use oktz_plugin_api::berkas::BerkasNyata;
use oktz_router::ParseOptions;
use oktz_router::gates::{AutoWorkSettings, EnergiSettings};
use oktz_store::json_store::JsonStore;
use serde_json::Value;
use whatsapp_rust::prelude::*;

use crate::creds;
use crate::pairing_run::{self, FalseLogoutGuard, PurgePlan};
use crate::pipeline::{ClientSender, Identity, Pipeline, StoreContext};
use crate::turso_backup::{backup_paths, collect_database_files, restore_missing_files};
use crate::ui;

/// Env yang memberi tahu jalur produksi di mana `creds.json` berada.
///
/// [`connect_device`] tidak menerima creds (signedannya dijaga supaya tidak
/// pecah), dan tanpa snapshot guard tidak bisa membedakan "sesi sah yang
/// dapat 401 palsu" dari "belum pernah ter-link". Tanpa env ini guard
/// menerima `Value::Null` → `pairing::is_authenticated` false → arahnya
/// selalu "percaya logout". Itu konservatif (tidak pernah menahan logout
/// asli) tapi berarti grace window tidak aktif; caller yang punya file creds
/// sebaiknya memakai [`connect_device_guarded`] langsung.
pub const CREDS_ENV: &str = "OKTZ_CREDS";

/// Env yang menimpa lokasi settings store. Kosong = bukan override.
pub const SETTINGS_ENV: &str = "OKTZ_SETTINGS";

/// `bot_id` dipakai kalau creds tidak menyebut JID sendiri; nilainya menjadi
/// namespace prefiks pada kunci dedup/spam.
pub const DEFAULT_BOT_ID: &str = "oktz";

/// Semua jalur dan identitas yang dipakai satu koneksi.
///
/// Bot utama membangunnya dari env sekali di startup; jadibot membangunnya
/// eksplisit dari `path_jadibot` masing-masing.
#[derive(Clone)]
pub struct ConnectionParams {
    pub creds_path: PathBuf,
    pub settings_path: PathBuf,
    pub store_path: PathBuf,
    pub bot_id: String,
    pub session_scope: String,
    pub purge_turso: bool,
    /// Store settings proses yang sudah terbuka. Jadibot memakai `Arc` yang
    /// sama dengan bot utama supaya tulisnya tidak menimpa setting baru.
    pub shared_store: Option<Arc<StoreContext>>,
    /// Hanya bot utama yang memiliki/menulis mirror Turso.
    pub mirror_turso: bool,
    /// Batas LRU cache Signal per koneksi. `None` = default SDK.
    pub signal_cache_max_entries: Option<usize>,
    /// Jangan purge saat logout dipercaya sebelum `Connected` tiba.
    pub tahan_logout_sebelum_siap: bool,
    /// Dipanggil sekali setelah logout dipercaya dan purge selesai.
    pub on_trusted_logout: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Config dibaca sekali di jalur startup (`ConnectionParams::from_env`) supaya
/// koneksi jadibot yang di-spawn tidak memanggil `Config::load()` lagi.
static KONFIG: OnceLock<oktz_core::config::Config> = OnceLock::new();

impl ConnectionParams {
    pub fn from_env() -> Result<Self> {
        let cfg = oktz_core::config::Config::load()
            .context(i18n::log_text(i18n_log::BOT_CONFIG_READ_FAILED))?;
        let cfg = KONFIG.get_or_init(|| cfg);

        let creds_path = resolve_creds_path(None, oktz_core::env::Env::get(CREDS_ENV).as_deref())
            .unwrap_or_default();
        let creds = load_guard_creds(Some(creds_path.to_str().unwrap_or_default()));
        let store_path = oktz_core::env::Env::get(pairing_run::SESSION_DB_ENV)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(pairing_run::remembered_store_path)
            .unwrap_or_else(|| PathBuf::from("database/wa/oktz-run.db"));

        Ok(Self {
            creds_path,
            settings_path: settings_path(
                &cfg.database.path,
                oktz_core::env::Env::get(SETTINGS_ENV).as_deref(),
            ),
            store_path,
            bot_id: bot_id_from(&creds),
            session_scope: "main".to_string(),
            purge_turso: true,
            shared_store: None,
            mirror_turso: true,
            signal_cache_max_entries: None,
            tahan_logout_sebelum_siap: false,
            on_trusted_logout: None,
        })
    }
}

pub(crate) fn konfig_siap() -> bool {
    KONFIG.get().is_some()
}

pub fn init_config(cfg: oktz_core::config::Config) {
    let _ = KONFIG.get_or_init(|| cfg);
}

pub fn connection_params_for(
    creds_path: PathBuf,
    settings_path: PathBuf,
    store_path: PathBuf,
) -> ConnectionParams {
    let creds = load_guard_creds(Some(creds_path.to_str().unwrap_or_default()));
    ConnectionParams {
        creds_path,
        settings_path,
        store_path,
        bot_id: bot_id_from(&creds),
        session_scope: "main".to_string(),
        purge_turso: true,
        shared_store: None,
        mirror_turso: true,
        signal_cache_max_entries: None,
        tahan_logout_sebelum_siap: false,
        on_trusted_logout: None,
    }
}

/// Lokasi settings store yang dibaca router: `users` / `groups` / `settings`.
///
/// Default-nya mengikuti `oktz-bin` (`main.rs:166`), yaitu
/// `<database.path>/settings.json`. Argumen eksplisit selalu menang atas env
/// supaya bisa diuji tanpa menyentuh `std::env` yang process-wide.
pub fn settings_path(db_dir: &str, env: Option<&str>) -> PathBuf {
    match env.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => PathBuf::from(v),
        None => PathBuf::from(db_dir).join("settings.json"),
    }
}

/// Lokasi store `owner` yang dibaca `.owner`: `<database.path>/owner.json`.
///
/// Sengaja terpisah dari [`settings_path`] agar plugin `owner/*` dan `.owner`
/// membaca sumber yang sama.
pub fn owner_path(db_dir: &str) -> PathBuf {
    PathBuf::from(db_dir).join("owner.json")
}

/// Baca `db.data.owner` (`owner.json`) untuk `.owner`.
///
/// Berkas hilang atau rusak berarti daftar kosong, bukan bot gagal boot: daftar
/// owner hanyalah salah satu sumber `.owner`, sumber utamanya tetap `config`.
/// Bentuknya array string.
pub fn owner_entries(path: &std::path::Path) -> Vec<String> {
    match JsonStore::open(path) {
        Ok(store) => store
            .all()
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        Err(e) => {
            tracing::warn!(
                path = %path.display(),
                error = %e,
                "{}",
                i18n::log_text(i18n_log::BOT_OWNER_READ_FAILED)
            );
            Vec::new()
        }
    }
}

/// `OWNER_NUMBERS` → [`Identity`].
///
/// `oktz_core::Config` hanya punya `owner_numbers`; premium/partner/admin tidak
/// punya accessor sama sekali, jadi kumpulan itu sengaja dibiarkan kosong
/// (lihat catatan modul di `pipeline.rs`).
pub fn identity_from_owners<I: IntoIterator<Item = String>>(owners: I) -> Identity {
    Identity {
        owners: owners.into_iter().collect(),
        ..Default::default()
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn status_id(v: &Value) -> Option<String> {
    let s = match v {
        Value::String(s) => s.as_str(),
        Value::Object(o) => o
            .get("id")
            .or_else(|| o.get("jid"))
            .or_else(|| o.get("number"))
            .and_then(Value::as_str)?,
        _ => return None,
    };
    let s = s.split('@').next().unwrap_or(s);
    let s = s.split(':').next().unwrap_or(s);
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    Some(if digits.starts_with('0') && digits.len() > 1 {
        format!("62{}", &digits[1..])
    } else {
        digits
    })
}

pub fn status_expired(v: &Value) -> Option<i64> {
    v.as_object()?.get("expired").and_then(Value::as_i64)
}

pub fn status_is_active(v: &Value, now: i64) -> bool {
    status_expired(v).is_none_or(|e| e > now)
}

pub fn status_active_ids(entries: &[Value], now: i64) -> Vec<String> {
    let mut out = Vec::new();
    for v in entries {
        if status_is_active(v, now)
            && let Some(id) = status_id(v)
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    out
}

pub fn status_entries(settings: &Value, canonical: &str, legacy: &[&str]) -> Vec<Value> {
    if let Some(arr) = settings.get(canonical).and_then(Value::as_array) {
        return arr.clone();
    }
    let mut out = Vec::new();
    for key in legacy {
        if let Some(arr) = settings.get(*key).and_then(Value::as_array) {
            out.extend(arr.iter().cloned());
        }
    }
    out
}

pub fn status_file_entries(dir: &std::path::Path, file: &str) -> Vec<Value> {
    let Ok(store) = oktz_store::json_store::JsonStore::open(dir.join(file)) else {
        return Vec::new();
    };
    let root = store.all();
    let nama = file.trim_end_matches(".json");
    let arr = root
        .as_array()
        .or_else(|| root.get(nama).and_then(Value::as_array))
        .or_else(|| root.get("premium").and_then(Value::as_array))
        .or_else(|| root.get("partner").and_then(Value::as_array))
        .or_else(|| root.get("partners").and_then(Value::as_array));
    arr.cloned().unwrap_or_default()
}

/// Muat identitas owner/premium/partner dari config dan berkas store.
///
/// Sumber:
/// - owner: `config.owner_numbers` + `<db>/owner.json` + `settings.ownerNumbers`
/// - premium: `<db>/premium.json` (bentuk `{premium:[...]}` atau array) + `settings.premiumUsers`
/// - partner: `<db>/partner.json` + `settings.partnerUsers` (jika ada)
///
/// Premium otomatis mencakup owner & partner.
pub fn load_identity<I: IntoIterator<Item = String>>(
    settings: &std::path::Path,
    owners: I,
) -> Identity {
    use oktz_store::json_store::JsonStore;
    use std::collections::HashSet;

    let mut owners_set: HashSet<String> = owners.into_iter().collect();
    let mut premium_set: HashSet<String> = HashSet::new();
    let mut partner_set: HashSet<String> = HashSet::new();
    let dir = settings
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));

    // owner.json
    if let Ok(store) = JsonStore::open(dir.join("owner.json"))
        && let Some(arr) = store.all().as_array()
    {
        for v in arr {
            if let Some(s) = v.as_str() {
                owners_set.insert(s.to_string());
            }
        }
    }

    let file_premium = status_file_entries(dir, "premium.json");
    let file_partner = status_file_entries(dir, "partner.json");

    let (premium_entries, partner_entries) = if let Ok(store) = JsonStore::open(settings) {
        let root = store.all();
        let settings_root = root.get("settings").unwrap_or(root);
        if let Some(arr) = settings_root.get("ownerNumbers").and_then(Value::as_array) {
            for v in arr {
                if let Some(s) = v.as_str() {
                    owners_set.insert(s.to_string());
                }
            }
        }
        let canonical_premium = settings_root
            .get("premiumUsers")
            .and_then(Value::as_array)
            .is_some();
        let canonical_partner = settings_root
            .get("partnerUsers")
            .and_then(Value::as_array)
            .is_some();
        let mut premium = status_entries(settings_root, "premiumUsers", &["premium"]);
        let mut partner =
            status_entries(settings_root, "partnerUsers", &["partner", "partnerList"]);
        if !canonical_premium {
            premium.extend(file_premium);
        }
        if !canonical_partner {
            partner.extend(file_partner);
        }
        (premium, partner)
    } else {
        (file_premium, file_partner)
    };

    let now = now_ms();
    for id in status_active_ids(&premium_entries, now) {
        premium_set.insert(id);
    }
    for id in status_active_ids(&partner_entries, now) {
        partner_set.insert(id);
    }

    // Owner dan partner termasuk premium.
    for o in owners_set.clone() {
        premium_set.insert(o);
    }
    for p in partner_set.clone() {
        premium_set.insert(p);
    }

    Identity {
        owners: owners_set,
        premium: premium_set,
        partners: partner_set,
        admins: HashSet::new(),
    }
}

/// `creds.me.id` → `bot_id`, dengan [`DEFAULT_BOT_ID`] sebagai fallback.
///
/// Creds tak terbaca menghasilkan `Value::Null` (`load_guard_creds`), jadi
/// jalur ini harus tidak pernah gagal — `bot_id` tidak pernah boleh memblokir
/// boot hanya karena creds belum ada.
pub fn bot_id_from(creds: &serde_json::Value) -> String {
    creds
        .get("me")
        .and_then(|me| me.get("id"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_BOT_ID)
        .to_string()
}

/// Setelan gate yang datang dari `config.json`, bukan dari plugin runtime.
#[derive(Clone, Copy)]
pub(crate) struct LimitSettings {
    pub energi: EnergiSettings,
    pub anti_spam: bool,
    pub auto_work: AutoWorkSettings,
}

impl Default for LimitSettings {
    fn default() -> Self {
        Self {
            energi: EnergiSettings::default(),
            anti_spam: true,
            auto_work: AutoWorkSettings::default(),
        }
    }
}

pub(crate) fn limit_settings_from(cfg: &oktz_core::config::Config) -> LimitSettings {
    LimitSettings {
        energi: EnergiSettings {
            enabled: cfg.energi.enabled,
            owner: cfg.energi.owner,
            premium: cfg.energi.premium,
            default: cfg.energi.default,
        },
        anti_spam: cfg.features.anti_spam,
        auto_work: AutoWorkSettings {
            enabled: cfg.auto_work.enabled,
            cost: cfg.auto_work.energi,
            energi_enabled: cfg.energi.enabled,
            default_energi: cfg.energi.default,
            points: cfg.auto_work.points,
            duration_secs: cfg.auto_work.duration_secs,
        },
    }
}

/// Segala yang dibutuhkan pipeline yang TIDAK butuh `Arc<Client>`.
///
/// Dipisah supaya semua yang mahal (baca file settings) selesai SEBELUM
/// connect. Yang tersisa saat `Event::Connected` tiba hanyalah `subscribe`,
/// sehingga jendela pesan yang bisa terlewat antara dispatch dan subscribe
/// jadi kecil. Konstruksi yang boros di dalam `on_ready` justru
/// memperlebar jendela itu — lihat catatan pada [`connect_device`].
pub struct PipelineWiring {
    ctx: StoreContext,
    identity: Identity,
    bot_id: String,
    /// Runtime config untuk `ctx.config()`.
    config: oktz_core::config::Runtime,
    limits: LimitSettings,
    /// `db.data.owner` untuk `.owner`.
    db_owners: Vec<String>,
    proses: Arc<crate::pipeline::PermintaanProses>,
    /// Pipeline yang sudah menempel ke bus. Disimpan supaya reconnect
    /// memakai instance yang sama — membangun yang baru akan meninggalkan
    /// loop lama hidup dan membalas dua kali.
    live: Mutex<Option<Arc<Pipeline>>>,
    turso: Mutex<Option<(oktz_store::turso::TursoStore, std::time::Duration)>>,
    turso_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    turso_boot_selesai: AtomicBool,
    turso_siap: AtomicBool,
    backup_root: PathBuf,
    backup_settings_rel: String,
    jadibot: Mutex<Option<Arc<crate::jadibot::JadibotManager>>>,
    jadibot_guard: Mutex<Option<tokio::task::JoinHandle<()>>>,
    jadibot_restore: Mutex<Option<tokio::task::JoinHandle<()>>>,
    dihentikan: AtomicBool,
    session_scope: String,
}

pub struct OpsPenutup {
    pub(crate) wiring: Option<Arc<PipelineWiring>>,
    pub(crate) prune: Option<tokio::task::JoinHandle<()>>,
    pub(crate) guard: Option<Arc<FalseLogoutGuard>>,
}

impl Drop for OpsPenutup {
    fn drop(&mut self) {
        if let Some(h) = self.prune.take() {
            h.abort();
        }
    }
}

impl OpsPenutup {
    pub fn permintaan_proses(&self) -> Option<Arc<crate::pipeline::PermintaanProses>> {
        self.wiring.as_ref().map(|w| Arc::clone(&w.proses))
    }

    /// Tunggu penyelesaian handler `Event::LoggedOut` (karantina `creds.json`/db,
    /// hapus snapshot Turso, tulis `.loggedout`) sebelum proses berhenti.
    pub async fn tunggu_logout(&self) {
        if let Some(guard) = &self.guard {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(15), guard.tunggu_logout())
                .await;
        }
    }

    pub async fn hentikan(mut self) {
        if let Some(wiring) = self.wiring.take() {
            wiring.hentikan().await;
        }
        if let Some(prune) = self.prune.take() {
            prune.abort();
            let _ = prune.await;
        }
    }
}

/// Bangun [`PipelineWiring`] dari lokasi store, owner, dan bot id.
///
/// Semua argumen eksplisit: `Config::from_env()` memanggil `Env::load_dotenv()`
/// yang mengubah environment process-wide, jadi dipanggil di satu tempat saja
/// (`connect_device`), bukan di dalam helper yang juga dipakai tes.
pub fn wiring_from(
    settings: &std::path::Path,
    owners: impl IntoIterator<Item = String>,
    bot_id: impl Into<String>,
) -> Result<PipelineWiring> {
    wiring_from_with_config(
        settings,
        owners,
        bot_id,
        oktz_core::config::Runtime::default(),
    )
}

/// Seperti [`wiring_from`], tapi runtime config bisa diganti untuk test.
pub fn wiring_from_with_config(
    settings: &std::path::Path,
    owners: impl IntoIterator<Item = String>,
    bot_id: impl Into<String>,
    config: oktz_core::config::Runtime,
) -> Result<PipelineWiring> {
    wiring_from_shared(settings, owners, bot_id, config, None)
}

/// Seperti [`wiring_from_with_config`], tapi memakai `StoreContext` milik
/// proses bila ada. Jadibot wajib lewat sini: store kedua yang dibuka sendiri
/// akan menulis snapshot basi di atas setting bot utama.
pub fn wiring_from_shared(
    settings: &std::path::Path,
    owners: impl IntoIterator<Item = String>,
    bot_id: impl Into<String>,
    config: oktz_core::config::Runtime,
    shared: Option<&Arc<StoreContext>>,
) -> Result<PipelineWiring> {
    let ctx = match shared {
        Some(ctx) => (**ctx).clone(),
        None => StoreContext::open_relational(settings).with_context(|| {
            i18n::log_fill(
                i18n_log::BOT_SETTINGS_OPEN_FAILED,
                &[("path", &settings.display().to_string())],
            )
        })?,
    };
    let (backup_root, backup_settings_rel) = backup_paths(settings);
    Ok(PipelineWiring {
        ctx,
        identity: load_identity(settings, owners),
        bot_id: bot_id.into(),
        config,
        limits: LimitSettings::default(),
        db_owners: owner_entries(
            settings
                .parent()
                .map(|p| p.join("owner.json"))
                .as_deref()
                .unwrap_or(Path::new("owner.json")),
        ),
        proses: Arc::new(crate::pipeline::PermintaanProses::default()),
        live: Mutex::new(None),
        turso: Mutex::new(None),
        turso_task: Mutex::new(None),
        turso_boot_selesai: AtomicBool::new(false),
        turso_siap: AtomicBool::new(false),
        backup_root,
        backup_settings_rel,
        jadibot: Mutex::new(None),
        jadibot_guard: Mutex::new(None),
        jadibot_restore: Mutex::new(None),
        dihentikan: AtomicBool::new(false),
        session_scope: "main".to_string(),
    })
}

fn entity_timestamp(v: &Value) -> &str {
    v.get("lastSeen").and_then(Value::as_str).unwrap_or("")
}

fn merge_entity_store(local: Option<&Value>, remote: &Value) -> Value {
    let Some(remote_obj) = remote.as_object() else {
        return local.cloned().unwrap_or_else(|| remote.clone());
    };
    let mut out = remote_obj.clone();
    if let Some(local_obj) = local.and_then(Value::as_object) {
        for (key, lv) in local_obj {
            match out.get(key) {
                Some(rv) if entity_timestamp(lv) < entity_timestamp(rv) => {}
                _ => {
                    out.insert(key.clone(), lv.clone());
                }
            }
        }
    }
    Value::Object(out)
}

fn merge_settings_store(local: Option<&Value>, remote: &Value) -> Value {
    let Some(remote_obj) = remote.as_object() else {
        return local.cloned().unwrap_or_else(|| remote.clone());
    };
    let mut out = remote_obj.clone();
    if let Some(local_obj) = local.and_then(Value::as_object) {
        for (key, lv) in local_obj {
            out.insert(key.clone(), lv.clone());
        }
    }
    Value::Object(out)
}

impl PipelineWiring {
    /// Pasang Turso: boot sync sekali lalu spawn task flush write-behind.
    /// Dipanggil dari `connect_device` sebelum connect; Turso mati TIDAK
    /// menggagalkan boot.
    pub fn boot_and_spawn_turso(
        self: &Arc<Self>,
        store: oktz_store::turso::TursoStore,
        interval: std::time::Duration,
    ) {
        *self.turso.lock().unwrap_or_else(|e| e.into_inner()) = Some((store, interval));
        self.turso_boot_selesai.store(false, Ordering::Release);
        self.turso_siap.store(false, Ordering::Release);
        self.spawn_flush_task();
    }

    pub fn pasang_jadibot_manager(
        self: &Arc<Self>,
        turso: Option<oktz_store::turso::TursoStore>,
    ) -> Arc<crate::jadibot::JadibotManager> {
        let mut slot = self.jadibot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = slot.as_ref() {
            return Arc::clone(m);
        }
        let manager = Arc::new(crate::jadibot::JadibotManager::baru(
            Arc::new(self.ctx.clone()),
            turso,
        ));
        *slot = Some(Arc::clone(&manager));
        drop(slot);
        crate::jadibot::pasang_manager(Arc::clone(&manager));
        let penjaga = Arc::clone(&manager);
        let h = tokio::spawn(async move { penjaga.jaga_memori().await });
        *self.jadibot_guard.lock().unwrap_or_else(|e| e.into_inner()) = Some(h);
        let pemulih = Arc::clone(&manager);
        let h_restore = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            pemulih.pulihkan_semua().await;
        });
        *self
            .jadibot_restore
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(h_restore);
        manager
    }

    pub async fn hentikan(&self) {
        self.dihentikan.store(true, Ordering::Release);
        let pemulih = self
            .jadibot_restore
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(h) = pemulih {
            h.abort();
            let _ = h.await;
        }
        let penjaga = self
            .jadibot_guard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(h) = penjaga {
            h.abort();
            let _ = h.await;
        }
        let live = self.live.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(p) = live {
            p.shutdown().await;
        }
        let flush = self
            .turso_task
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(h) = flush {
            h.abort();
            let _ = h.await;
        }
        let ada_turso = self
            .turso
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        if ada_turso {
            match tokio::time::timeout(
                std::time::Duration::from_secs(20),
                self.sync_turso_once(true, true),
            )
            .await
            {
                Ok(true) => {
                    tracing::info!("{}", i18n::log_text(i18n_log::BOT_TURSO_FINAL_DONE))
                }
                Ok(false) => {
                    tracing::warn!("{}", i18n::log_text(i18n_log::BOT_TURSO_FINAL_FAILED))
                }
                Err(_) => {
                    tracing::warn!("{}", i18n::log_text(i18n_log::BOT_TURSO_FINAL_FAILED))
                }
            }
        }
        *self.live.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.turso.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Boot sync: seed/restore `stores` + restore file `database_files` yang
    /// belum ada lokal. Turso mati = warning.
    /// Boot sync store JSON — tiga cabang (plan Review Focus #2/#3):
    /// Turso kosong + lokal terisi → seed Turso; Turso terisi + lokal kosong →
    /// restore ke lokal; keduanya terisi → lokal menang.
    pub async fn boot_sync_turso(
        &self,
        t: &oktz_store::turso::TursoStore,
        conn: &libsql::Connection,
    ) -> anyhow::Result<()> {
        let turso_ada = t.has_any_store(conn).await?;
        let lokal_terisi = self
            .ctx
            .snapshot()
            .all()
            .as_object()
            .is_some_and(|o| !o.is_empty());
        match (turso_ada, lokal_terisi) {
            (false, true) => {
                // Seed: salin seluruh store lokal ke Turso.
                let root = self.ctx.snapshot().all().clone();
                if let Some(obj) = root.as_object() {
                    for (k, v) in obj {
                        t.put_store(conn, k, v).await?;
                    }
                }
                ui::sistem("turso", ui::CYAN, &i18n::log_text(i18n_log::BOT_TURSO_SEED));
            }
            (true, false) => {
                // Restore: taruh tiap store dari Turso ke JsonStore + disk.
                // Kunci diambil dari TURSO (lokal kosong tidak tahu apa yang
                // harus direstore).
                let mut loads = Vec::new();
                for k in t.list_store_keys(conn).await? {
                    if let Some(v) = t.load_store(conn, &k).await? {
                        loads.push((k, v));
                    }
                }
                // Seluruh restore di bawah lock snapshot-write, satu buka+tulis
                // file — sama seperti `StoreContext::apply`. Tanpa itu `apply`
                // bisa menyisipkan mutasi baru di antara baca dan tulis restore
                // dan mutasi itu hilang dari disk + snapshot (review I1).
                let n = self.ctx.restore_all(loads)?;
                if n > 0 {
                    ui::sistem(
                        "turso",
                        ui::CYAN,
                        &i18n::log_fill(
                            i18n_log::BOT_TURSO_RESTORE,
                            &[("n", &ui::f("", &n.to_string()))],
                        ),
                    );
                }
            }
            (true, true) => {
                let local = self.ctx.snapshot().all().clone();
                let mut merged = local.as_object().cloned().unwrap_or_default();
                for k in t.list_store_keys(conn).await? {
                    let Some(remote) = t.load_store(conn, &k).await? else {
                        continue;
                    };
                    let value = match k.as_str() {
                        "users" | "groups" => merge_entity_store(merged.get(&k), &remote),
                        "settings" => merge_settings_store(merged.get(&k), &remote),
                        _ => merged.get(&k).cloned().unwrap_or(remote),
                    };
                    merged.insert(k, value);
                }
                let loads: Vec<(String, Value)> = merged.into_iter().collect();
                self.ctx.restore_all(loads)?;
                let snapshot = self.ctx.snapshot();
                if let Some(obj) = snapshot.all().as_object() {
                    for (k, v) in obj {
                        t.put_store(conn, k, v).await?;
                    }
                }
                ui::sistem(
                    "turso",
                    ui::CYAN,
                    &i18n::log_text(i18n_log::BOT_TURSO_MANUAL),
                );
            }
            (false, false) => {}
        }
        let metas = t.list_database_files(conn).await?;
        if !metas.is_empty() {
            let mut files = Vec::with_capacity(metas.len());
            for meta in metas {
                if let Some(file) = t.get_database_file(conn, &meta.path).await? {
                    files.push(file);
                }
            }
            let n = restore_missing_files(&self.backup_root, &files)?;
            if n > 0 {
                ui::sistem(
                    "turso",
                    ui::CYAN,
                    &i18n::log_fill(
                        i18n_log::BOT_TURSO_FILES_RESTORED,
                        &[("n", &ui::f("", &n.to_string()))],
                    ),
                );
            }
        }
        Ok(())
    }

    /// Task sinkronisasi Turso: boot sync sekali, lalu flush berkala.
    /// Gagal = warning; data tetap dibandingkan ulang siklus berikutnya.
    pub fn spawn_flush_task(self: &Arc<Self>) {
        if self.dihentikan.load(Ordering::Acquire) {
            return;
        }
        {
            let mut slot = self.turso_task.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(h) = slot.take() {
                h.abort();
            }
        }
        let this = Arc::clone(self);
        let h = tokio::spawn(async move {
            loop {
                if this.dihentikan.load(Ordering::Acquire) {
                    break;
                }
                this.sync_turso_once(true, false).await;
                let interval = this
                    .turso
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .map(|(_, iv)| *iv)
                    .unwrap_or(std::time::Duration::from_secs(15));
                tokio::time::sleep(interval).await;
            }
        });
        *self.turso_task.lock().unwrap_or_else(|e| e.into_inner()) = Some(h);
    }

    /// Satu siklus flush tanpa boot sync (dipakai test / kompatibilitas).
    pub async fn flush_once_turso(&self) {
        let _ = self.sync_turso_once(false, false).await;
    }

    async fn sync_turso_once(&self, allow_boot: bool, force: bool) -> bool {
        let Some((store, _)) = self.turso.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
            return false;
        };
        let conn = match oktz_store::turso::with_retry(
            4,
            std::time::Duration::from_millis(300),
            || async {
                let conn = store.connect().await?;
                if !self.turso_siap.load(Ordering::Acquire) {
                    store.ensure_tables(&conn).await?;
                    self.turso_siap.store(true, Ordering::Release);
                }
                Ok(conn)
            },
        )
        .await
        {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "{}",
                    i18n::log_text(i18n_log::BOT_TURSO_CONNECT_FLUSH_FAILED)
                );
                return false;
            }
        };
        if allow_boot && !self.turso_boot_selesai.load(Ordering::Acquire) {
            match oktz_store::turso::with_retry(
                3,
                std::time::Duration::from_millis(300),
                || async {
                    self.boot_sync_turso(&store, &conn)
                        .await
                        .map_err(|e| oktz_core::error::Error::Config(e.to_string()))
                },
            )
            .await
            {
                Ok(()) => self.turso_boot_selesai.store(true, Ordering::Release),
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        "{}",
                        i18n::log_text(i18n_log::BOT_TURSO_BOOT_SYNC_FAILED)
                    );
                    return false;
                }
            }
        }
        let stores_ok = self.flush_stores_turso(&store, &conn, force).await;
        let files_ok = self.flush_files_turso(&store, &conn).await;
        stores_ok && files_ok
    }

    async fn flush_stores_turso(
        &self,
        store: &oktz_store::turso::TursoStore,
        conn: &libsql::Connection,
        force: bool,
    ) -> bool {
        let kotor = self.ctx.take_dirty_turso();
        if !kotor && !force {
            return true;
        }
        let keys: Vec<String> = self
            .ctx
            .snapshot()
            .all()
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        let remote = match oktz_store::turso::with_retry(
            3,
            std::time::Duration::from_millis(300),
            || async { store.list_store_hashes(conn).await },
        )
        .await
        {
            Ok(v) => v,
            Err(e) => {
                self.ctx.mark_dirty_turso();
                tracing::warn!(
                    error = %e,
                    "{}",
                    i18n::log_text(i18n_log::BOT_TURSO_FLUSH_FAILED)
                );
                return false;
            }
        };
        let mut ok = true;
        let mut last_err = None;
        for key in keys {
            let (data, hash) = {
                let snapshot = self.ctx.snapshot();
                let Some(value) = snapshot.get(&key) else {
                    continue;
                };
                let Ok(data) = serde_json::to_string(value) else {
                    ok = false;
                    continue;
                };
                let hash = oktz_store::turso::content_hash(data.as_bytes());
                (data, hash)
            };
            if remote.get(&key).is_some_and(|h| h == &hash) {
                continue;
            }
            let res =
                oktz_store::turso::with_retry(3, std::time::Duration::from_millis(300), || async {
                    store
                        .put_store_data_if_changed(conn, &key, &data, &hash)
                        .await
                })
                .await;
            if let Err(e) = res {
                last_err = Some(e.to_string());
                ok = false;
            }
        }
        if !ok {
            self.ctx.mark_dirty_turso();
            if let Some(e) = last_err {
                tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::BOT_TURSO_FLUSH_FAILED));
            }
        }
        ok
    }

    async fn flush_files_turso(
        &self,
        store: &oktz_store::turso::TursoStore,
        conn: &libsql::Connection,
    ) -> bool {
        let root = self.backup_root.clone();
        let settings_rel = self.backup_settings_rel.clone();
        let entries = match tokio::task::spawn_blocking(move || {
            collect_database_files(&root, Some(&settings_rel))
        })
        .await
        {
            Ok(entries) => entries,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "{}",
                    i18n::log_text(i18n_log::BOT_TURSO_FILES_FAILED)
                );
                return false;
            }
        };
        if entries.is_empty() {
            return true;
        }
        let remote: std::collections::HashMap<String, String> = match oktz_store::turso::with_retry(
            3,
            std::time::Duration::from_millis(300),
            || async { store.list_database_files(conn).await },
        )
        .await
        {
            Ok(list) => list.into_iter().map(|m| (m.path, m.sha256)).collect(),
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "{}",
                    i18n::log_text(i18n_log::BOT_TURSO_FILES_FAILED)
                );
                return false;
            }
        };
        let mut ok = true;
        let mut last_err = None;
        for entry in entries {
            if remote.get(&entry.path).is_some_and(|h| h == &entry.sha256) {
                continue;
            }
            let res =
                oktz_store::turso::with_retry(3, std::time::Duration::from_millis(300), || async {
                    store
                        .put_database_file(
                            conn,
                            &entry.path,
                            entry.kind,
                            &entry.data,
                            &entry.sha256,
                        )
                        .await
                })
                .await;
            if let Err(e) = res {
                last_err = Some(e.to_string());
                ok = false;
            }
        }
        if let Some(e) = last_err {
            tracing::warn!(
                error = %e,
                "{}",
                i18n::log_text(i18n_log::BOT_TURSO_FILES_FAILED)
            );
        }
        ok
    }

    /// Pasang pipeline ke bus event. Aman dipanggil berulang.
    fn attach(&self, client: &Arc<Client>) {
        let mut slot = self.live.lock().unwrap_or_else(|e| e.into_inner());
        let pipeline = match slot.as_ref() {
            Some(p) => p.clone(),
            None => {
                let sender = Arc::new(ClientSender::new(client.clone()));
                let jadibot_owner = self
                    .session_scope
                    .strip_prefix("main:jadibot:")
                    .and_then(|s| s.split_once(':'))
                    .map(|(owner, _)| owner.to_string())
                    .unwrap_or_default();
                let p = Arc::new(
                    Pipeline::new(
                        self.ctx.clone(),
                        sender.clone(),
                        self.bot_id.clone(),
                        ParseOptions::default(),
                    )
                    .with_process_control(self.proses.clone())
                    .with_jadibot_owner(jadibot_owner)
                    .with_identity(self.identity.clone())
                    .with_http(Arc::new(UreqHttp::new()))
                    .with_owner_store(self.db_owners.clone())
                    .with_config(self.config.clone())
                    .with_energi_settings(self.limits.energi)
                    .with_anti_spam(self.limits.anti_spam)
                    .with_auto_work_settings(self.limits.auto_work)
                    // `Ctx.sock` + roster nyata dari klien yang sama.
                    .with_sock(crate::sock_client::SockKlien::baru(client.clone()))
                    // `fs` nyata berakar ke cwd (akar repo), sehingga jalur
                    // relatif `./database/...` stabil.
                    .with_berkas(Arc::new(BerkasNyata::baru(
                        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                    )))
                    .with_roster_source(sender)
                    .with_jadibot_manager(
                        self.jadibot
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone()
                            .or_else(|| crate::jadibot::manager().map(Arc::clone)),
                    ),
                );
                *slot = Some(p.clone());
                p
            }
        };
        drop(slot);
        pipeline.attach(client);
    }
}

fn jid(s: &str) -> Result<Jid> {
    s.parse::<Jid>().map_err(|e| {
        anyhow::anyhow!(i18n::log_fill(
            i18n_log::BOT_JID_ERROR,
            &[("jid", s), ("error", &e.to_string())]
        ))
    })
}

/// Identitas client yang dikirim ke server: WA Web Safari di macOS, dengan
/// versi build yang sama seperti `WA_WEB_VERSION`. Default library menulis
/// `os="rust"` + platform `UNKNOWN`, yang tidak cocok dengan client mana pun.
///
/// Konsisten, bukan dirotasi: fingerprint acak justru memicu `409 BadUserAgent`.
pub fn device_props() -> whatsapp_rust::wacore::store::DevicePropsOverride {
    use whatsapp_rust::wacore::store::DevicePropsOverride;
    use whatsapp_rust::wacore::version::WA_WEB_VERSION;
    use whatsapp_rust::waproto::whatsapp::device_props::{AppVersion, PlatformType};

    let mut version = AppVersion::default();
    version.primary = Some(WA_WEB_VERSION.0);
    version.secondary = Some(WA_WEB_VERSION.1);
    version.tertiary = Some(WA_WEB_VERSION.2);

    DevicePropsOverride::new()
        .with_os("Mac OS")
        .with_platform_type(PlatformType::SAFARI)
        .with_version(version)
}

pub async fn build_device(c: &creds::Creds) -> Result<whatsapp_rust::wacore::store::Device> {
    use wacore_libsignal::core::{KeyPair, PrivateKey, PublicKey};
    // Public key Curve25519 disimpan 32 byte polos; libsignal memakai bentuk
    // kanonik 33 byte (0x05 + 32). Kalau sudah 33 byte, biarkan apa adanya.
    const DJB_PREFIX: u8 = 0x05;

    fn kp(j: &creds::KeyPairJson, label: &str) -> Result<KeyPair> {
        let pb = creds::b64(&j.public)?;
        let vb = creds::b64(&j.private)?;
        // 0.8: `from_djb_public_key_bytes` menerima 32 byte POLOS; bentuk
        // kanonik 33 byte 0x05+32 dilepas prefix-nya dulu.
        let pub_raw: &[u8] = if pb.len() == 33 && pb[0] == DJB_PREFIX {
            &pb[1..]
        } else {
            &pb
        };
        Ok(KeyPair {
            public_key: PublicKey::from_djb_public_key_bytes(pub_raw).map_err(|e| {
                anyhow::anyhow!(
                    "{label}.public (len={} first={:#x}): {e}",
                    pub_raw.len(),
                    pub_raw.first().unwrap_or(&0)
                )
            })?,
            private_key: PrivateKey::deserialize(&vb).map_err(|e| {
                anyhow::anyhow!(
                    "{label}.private (len={} first={:#x}): {e}",
                    vb.len(),
                    vb.first().unwrap_or(&0)
                )
            })?,
        })
    }
    fn arr<const N: usize>(b: Vec<u8>, what: &str) -> Result<[u8; N]> {
        b.try_into()
            .map_err(|v: Vec<u8>| anyhow::anyhow!("{what} harus {N} byte, dapat {}", v.len()))
    }

    let me = c.me.as_ref().context("creds tanpa `me`")?;
    let mut d = whatsapp_rust::wacore::store::Device {
        pn: Some(jid(&me.id)?),
        lid: me.lid.as_deref().map(jid).transpose()?,
        registration_id: c.registration_id,
        noise_key: kp(&c.noise_key, "noiseKey")?,
        identity_key: kp(&c.signed_identity_key, "signedIdentityKey")?,
        signed_pre_key: kp(&c.signed_pre_key.key_pair, "signedPreKey.keyPair")?,
        signed_pre_key_id: c.signed_pre_key.key_id,
        signed_pre_key_signature: arr(creds::b64(&c.signed_pre_key.signature)?, "signature")?,
        adv_secret_key: arr(creds::b64(&c.adv_secret_key)?, "advSecretKey")?,
        push_name: me.name.clone(),
        next_pre_key_id: c.next_pre_key_id.unwrap_or(0),
        first_unupload_pre_key_id: c.first_unuploaded_pre_key_id.unwrap_or(0),
        props_hash: c.last_prop_hash.clone(),
        ..Default::default()
    };
    d.set_device_props(device_props());
    if let Some(ri) = c.routing_info.as_ref().and_then(|r| r.data.as_ref()) {
        d.edge_routing_info = Some(creds::b64(ri)?);
    }

    // ADVSignedDeviceIdentity — tanpa ini PDO/retry receipt dan decrypt pesan
    // grup yang gagal decrypt akan bermasalah. Field wajib: `details` +
    // `accountSignatureKey`; objek setengah jadi lebih berbahaya daripada None
    // karena node `<device-identity>` tetap dikirim tapi tak bisa divalidasi peer.
    let account_utuh = |a: &crate::creds::AccountJson| {
        a.details.as_deref().is_some_and(|s| !s.is_empty())
            && a.account_signature_key
                .as_deref()
                .is_some_and(|s| !s.is_empty())
    };
    match c.account.as_ref() {
        Some(a) if account_utuh(a) => {
            let nb = |s: &str| -> Result<Option<Vec<u8>>> {
                if s.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(creds::b64(s)?))
                }
            };
            let mut acc = whatsapp_rust::waproto::whatsapp::ADVSignedDeviceIdentity::default();
            acc.details = nb(a.details.as_deref().unwrap_or(""))?;
            acc.account_signature_key = nb(a.account_signature_key.as_deref().unwrap_or(""))?;
            acc.account_signature = match &a.account_signature {
                Some(s) => nb(s)?,
                None => None,
            };
            acc.device_signature = match &a.device_signature {
                Some(s) => nb(s)?,
                None => None,
            };
            d.account = Some(std::sync::Arc::new(acc));
        }
        Some(_) => {
            tracing::warn!("{}", i18n::log_text(i18n_log::BOT_CREDS_ACCOUNT_INCOMPLETE));
        }
        None => {
            tracing::warn!("{}", i18n::log_text(i18n_log::BOT_CREDS_NO_ACCOUNT));
        }
    }
    Ok(d)
}
/// Db sesi lama boleh dipakai ulang hanya kalau sidik creds-nya cocok.
///
/// Db tanpa marker sidik dianggap tidak sah: device row di dalamnya bisa
/// berasal dari creds lain, dan memakainya bersama creds baru membuat sinyal
/// tidak nyambung.
fn sesi_lama_boleh_dipakai(db_ada: bool, marker: Option<&str>, sidik: &str) -> bool {
    db_ada
        && marker
            .is_some_and(|m| m.trim() == sidik || normalisasi_sidik(m) == normalisasi_sidik(sidik))
}

/// Buka store sqlite, simpan device, lalu siap connect.
///
/// Db sesi yang sudah ada dan ber-sidik sama DIPAKAI ULANG: di situ device
/// yang sudah dirotasi library + sesi ratchet bertahan, jadi restart tidak
/// memaksa dekripsi ulang dari nol. Db yang hilang atau ber-sidik beda
/// dibangun ulang dari creds. Restore ratchet Turso dilakukan oleh `oktz boot`
/// sebelum `prepare_store`, sehingga DB hasil restore langsung dipakai ulang.
pub async fn prepare_store(creds_path: &str, db_path: &str) -> Result<SqliteStore> {
    let raw = std::fs::read_to_string(creds_path).with_context(|| format!("baca {creds_path}"))?;
    let (_m, c) = crate::creds::inspect_creds(&raw)?;

    let db = std::path::PathBuf::from(db_path);
    if let Some(parent) = db.parent() {
        std::fs::create_dir_all(parent)?;
    }

    // Satu-satunya tempat di crate ini yang benar-benar menulis device row,
    // jadi ini juga tempat yang tahu di mana artefak sesi durable hidup.
    // Dipakai [`pairing_run::purge_handler`] saat logout dipercaya.
    pairing_run::note_store_path(&db);

    let ident = crate::creds::b64(&c.signed_identity_key.public)?;
    let sidik = format!(
        "{}:{}",
        c.registration_id,
        ident.iter().map(|b| format!("{b:02x}")).collect::<String>()
    );
    let marker = db.with_extension("ident");
    let marker_isi = std::fs::read_to_string(&marker).ok();
    let db_ada = db.exists();

    if sesi_lama_boleh_dipakai(db_ada, marker_isi.as_deref(), &sidik) {
        tracing::info!(
            db = %db.display(),
            "{}",
            i18n::log_text(i18n_log::BOT_DB_REUSED)
        );
        return Ok(SqliteStore::open(db.to_str().context("path tidak utf8")?).await?);
    }

    pairing_run::buang_db_dan_sidecar(&db);
    let store = SqliteStore::open(db.to_str().context("path tidak utf8")?).await?;

    let device = build_device(&c).await?;
    use whatsapp_rust::store::DeviceStore;
    // 0.8: `save_device_data_for_device` jadi privat; PersistenceManager
    // membuat device row lewat `DeviceStore::create` + `save`.
    if store.exists().await? {
        store.save(&device).await?;
    } else {
        store.create().await?;
        store.save(&device).await?;
    }

    if let Err(e) = std::fs::write(&marker, &sidik) {
        tracing::warn!(
            error = %e,
            path = %marker.display(),
            "{}",
            i18n::log_text(i18n_log::BOT_IDENT_WRITE_FAILED)
        );
    }
    Ok(store)
}

/// Path creds untuk guard: argumen eksplisit menang atas env.
///
/// Murni supaya bisa diuji tanpa menyentuh filesystem maupun `std::env`
/// (yang process-wide, jadi bisa saling menimpa antar-test).
pub fn resolve_creds_path(explicit: Option<&str>, env: Option<&str>) -> Option<PathBuf> {
    [explicit, env]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(PathBuf::from)
}

/// Snapshot creds untuk [`FalseLogoutGuard`].
///
/// Kegagalan baca TIDAK boleh menggagalkan sesi: guard hanya melindungi
/// keputusan logout, dan creds yang tak terbaca membuat
/// `pairing::is_authenticated` false, yang arahnya selalu "percaya logout" —
/// lebih konservatif daripada diam-diam menganggap sesi sah.
///
/// # Kenapa tidak ada write-back (sudah diperiksa, bukan asumsi)
///
/// Creds di sini read-only untuk runtime. Tidak ada helper yang bisa menulis
/// balik, dan mengarang satu akan lebih buruk daripada tidak menulis:
///
/// * Device state yang dirotasi library disimpan lewat `PersistenceManager`
///   dan `DeviceStore::save` ke SQLite.
/// * Menulis ulang `creds.json` dari snapshot in-memory akan menimpa
///   prekey/advSecretKey yang sudah dirotasi ke SQLite dengan nilai basi.
///
/// Yang hilang akibat ini, dan hanya ini: `pairing::reset_pairing_creds` pada
/// cabang `Apply(ResetPairing)` tidak bertahan lintas restart. Dampaknya
/// kecil — pemanggil wajib pairing ulang, dan `pair_code_flow` sudah
/// membangun store dari nol.
pub fn load_guard_creds(path: Option<&str>) -> serde_json::Value {
    let env = oktz_core::env::Env::get(CREDS_ENV);
    resolve_creds_path(path, env.as_deref())
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// Jalur produksi: `connect_device` + [`FalseLogoutGuard`] terpasang.
///
/// Pemasangan guard-nya milik [`crate::pairing_run`]; ini titik masuk
/// bernama supaya semua caller punya satu jalan yang jelas.
///
/// Handler purge ikut terpasang, karena [`pairing_run::connect_device_guarded`]
/// yang memasangkannya dan fungsi ini mendelegasikannya tanpa syarat apa pun —
/// jalur produksi `oktz-bin` yang memanggil [`connect_device`] ikut dapat
/// purge, bukan cuma caller langsung.
pub async fn connect_device_guarded<F, Fut>(
    store: SqliteStore,
    creds: serde_json::Value,
    on_ready: F,
) -> Result<(BotHandle, Arc<FalseLogoutGuard>)>
where
    F: Fn(Arc<Client>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    pairing_run::connect_device_guarded(store, creds, on_ready).await
}

/// [`connect_device_guarded`] dengan plan purge eksplisit.
///
/// Dipakai kalau lokasi store sesi sudah diketahui pemanggil dan tidak boleh
/// diambil dari env / pencatatan [`pairing_run::note_store_path`].
pub async fn connect_device_guarded_with_purge<F, Fut>(
    store: SqliteStore,
    creds: serde_json::Value,
    plan: pairing_run::PurgePlan,
    on_ready: F,
) -> Result<(BotHandle, Arc<FalseLogoutGuard>)>
where
    F: Fn(Arc<Client>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    pairing_run::connect_device_guarded_with_purge(store, creds, plan, on_ready).await
}

/// [`connect_device_guarded_with_purge`] + store Turso: purge `session_state`
/// di Turso saat logout dipercaya (backup `purged-<ts>` dulu).
pub async fn connect_device_guarded_with_turso<F, Fut>(
    store: SqliteStore,
    creds: serde_json::Value,
    plan: pairing_run::PurgePlan,
    turso: Option<oktz_store::turso::TursoStore>,
    on_ready: F,
) -> Result<(BotHandle, Arc<FalseLogoutGuard>)>
where
    F: Fn(Arc<Client>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    pairing_run::connect_device_guarded_with_turso(store, creds, plan, turso, on_ready).await
}

/// Boot bot dan pump handle; `on_ready` dipanggil setelah connect.
///
/// Guard 401 sudah terpasang di setiap jalur ini — termasuk jalur produksi.
/// Creds diambil dari [`CREDS_ENV`] karena signature lama tidak punya
/// tempat menerima creds dan tidak boleh pecah.
///
/// # Pipeline pesan
///
/// `on_ready` dibungkus supaya [`crate::pipeline::Pipeline`] terpasang ke bus
/// event SEBELUM closure milik pemanggil dijalankan: setiap pesan inbound
/// `Event::Messages` lalu antre dan diproses (lihat [`PipelineWiring::attach`]).
///
/// Bentuk ini dipakai karena `on_ready` adalah satu-satunya titik di jalur ini
/// yang memegang `Arc<Client>`, dan `pairing_run` berada di luar file yang boleh
/// diubah. Builder (`Bot::on_event_for`) sebenarnya bisa mendaftarkan handler
/// lebih awal, tapi itu menuntut membangun `Bot` sendiri — artinya
/// menggandakan pemasangan `FalseLogoutGuard`, yang lebih berbahaya daripada
/// jendela kecil di bawah.
///
/// ## Batas yang jujur: jendela di `Connected`
///
/// `Event::Connected` dikirim per generasi koneksi
/// (`whatsapp-rust/src/client/lifecycle.rs:230`) dan handler-nya
/// dijalankan pada task terpisah (`src/bot.rs:344-356`), bukan inline. Jadi
/// ada secara teoretis `Event::Messages` yang bisa ter-dispatch sebelum
/// `subscribe` selesai. Jendelanya dibuat sekecil mungkin dengan mengerjakan
/// bagian mahal (baca settings) sebelum connect, sehingga di `on_ready` hanya
/// tersisa `subscribe`. Menutupnya sepenuhnya berarti mendaftarkan handler lewat
/// `Bot::on_event_for` sebelum build — menuntut perubahan di `pairing_run.rs`.
///
/// Kegagalan membangun pipeline (settings.json rusak/tidak terbaca) TIDAK
/// menggagalkan boot: yang dicatat, command tidak dibalas, koneksi tetap jalan.
///
/// # Batas urutan 401 (bukan jaminan)
///
/// whatsapp-rust 0.8 memperlakukan `<stream:error code="401">` sebagai
/// `Forbidden` = terminal: `stop_auto_reconnect_permanently()` dipanggil
/// **sebelum** `Event::LoggedOut` keluar ke handler mana pun. Guard ini hanya
/// mitigasi untuk logout PALSU (server belum mengirim 401): grace memanggil
/// ulang `set_auto_reconnect(true)` + `Client::run()`. Untuk 401 sungguhan,
/// `run()` balik `AutoReconnectDisabled` — pemulihan butuh Client baru dari
/// store (lihat `pairing_run.rs`). Ada jendela mati selama grace di mana
/// socket sudah turun.
///
/// Yang sudah diperiksa dan sengaja TIDAK dipakai untuk "memperbaiki" urutan:
/// [`Bot::with_event_handler`] (raw handler) disubscribe langsung ke bus
/// (`src/bot.rs:596-598`) dan `CoreEventBus::dispatch` memanggil
/// `handle_event` secara sinkron (`wacore src/types/events.rs:609-621`), jadi
/// handler-nya jalan inline tepat setelah flag ter-clear — tidak sebelum.
/// `EventDelivery::Ordered` juga tidak menolong: mailbox-nya digerakkan task
/// terpisah (`src/bot.rs:290-332`), jadi tetap bisa telat. Inline membuat
/// keputusan guard terurut terhadap event-nya, tetapi sekaligus membuat
/// `enable_auto_reconnect=true` pra-grace di [`crate::pairing_run`] langsung
/// terbaca oleh loop, jadi reconnect-nya seketika dan anggaran 2 retry
/// terkuras dalam hitungan detik. Reconnect yang tertunda grace adalah
/// perilaku yang benar, jadi wiring yang sudah direview itu dibiarkan apa
/// Snapshot sesi utuh → Turso `session_state` scope `main`.
pub async fn snapshot_session_to_turso(
    store: &oktz_store::turso::TursoStore,
    conn: &libsql::Connection,
    db_path: &Path,
) -> anyhow::Result<bool> {
    let Some(creds_path) = resolve_creds_path(None, oktz_core::env::Env::get(CREDS_ENV).as_deref())
    else {
        return Ok(false);
    };
    snapshot_session_to_turso_with(store, conn, db_path, &creds_path, "main").await
}

/// Snapshot sesi utuh → `session_state` pada `scope` dan creds eksplisit.
///
/// Pengganti mirror per-baris: db SQLite utuh (VACUUM INTO → gzip → base64)
/// + creds.json + sidik identitas, satu row. Restore tinggal tulis balik file.
///
/// Guard anti-zombie: sidik creds HARUS == isi marker `<db>.ident`. Tidak
/// cocok / marker hilang = `Ok(false)` tanpa menulis — sesi yang baru di-purge
/// tidak boleh ditulis balik ke Turso.
///
/// Diesel dipakai untuk VACUUM INTO (bukan libsql `core`) supaya `libsql`
/// tetap remote-only — lihat komentar `Cargo.toml` soal duplicate symbol.
pub async fn snapshot_session_to_turso_with(
    store: &oktz_store::turso::TursoStore,
    conn: &libsql::Connection,
    db_path: &Path,
    creds_path: &Path,
    scope: &str,
) -> anyhow::Result<bool> {
    let Some(sidik) = sidik_aktif_dengan_marker(creds_path, db_path)? else {
        return Ok(false);
    };
    // Db harus sudah ada: `establish` di bawah MEMBUAT db kosong kalau purge
    // sudah memindahkannya — snapshot db kosong menimpa sesi Turso yang sah.
    if !db_path.exists() {
        return Ok(false);
    }
    let creds = std::fs::read_to_string(creds_path).context("baca creds.json")?;

    // VACUUM INTO = snapshot konsisten tanpa membaca file yang sedang ditulis.
    // VACUUM + baca + gzip bisa beberapa detik dan DB bisa ratusan MB; jalankan
    // di blocking pool supaya worker tokio (current-thread di 1 core) tidak
    // macet dan lonjakan RAM tidak menumpuk antrean.
    let db_path_blocking = db_path.to_path_buf();
    let tmp_blocking = db_path.with_extension("vacuum");
    let db_b64 = tokio::task::spawn_blocking(move || -> anyhow::Result<String> {
        let db_str = db_path_blocking.to_str().context("path db tidak utf8")?;
        let tmp_str = tmp_blocking.to_str().context("path tmp tidak utf8")?;
        {
            use diesel::connection::Connection;
            use diesel::prelude::*;
            let mut c =
                diesel::sqlite::SqliteConnection::establish(db_str).context("buka db session")?;
            let _ = std::fs::remove_file(&tmp_blocking);
            let escaped = tmp_str.replace('\'', "''");
            if let Err(e) = diesel::sql_query(format!("VACUUM INTO '{escaped}'")).execute(&mut c) {
                let _ = std::fs::remove_file(&tmp_blocking);
                return Err(e).context("VACUUM INTO");
            }
        }
        let raw = std::fs::read(&tmp_blocking);
        let _ = std::fs::remove_file(&tmp_blocking);
        let raw = raw?;
        Ok(oktz_store::gzip_b64(&raw)?)
    })
    .await
    .context("snapshot blocking gagal")??;

    // Guard kedua, tepat SEBELUM tulis: VACUUM+gzip memakan waktu, dan purge
    // logout bisa selesai di antaranya. Tanpa cek ulang, snapshot ini menulis
    // balik sesi yang baru di-purge (zombie). Sidik wajib masih sama.
    if sidik_aktif_dengan_marker(creds_path, db_path)?.as_deref() != Some(sidik.as_str()) {
        tracing::info!("{}", i18n::log_text(i18n_log::BOT_TURSO_SESSION_CHANGED));
        return Ok(false);
    }

    store
        .put_session_state(conn, scope, &creds, &db_b64, &sidik)
        .await?;
    Ok(true)
}

/// Normalisasi sidik identitas (`reg_id:hex_pub`) agar perbandingan marker
/// `.ident` cocok untuk key 32-byte polos (format `prepare_store`/`ekspor_creds_ke`)
/// maupun key 33-byte ber-prefix `0x05` (format legacy/libsignal).
fn normalisasi_sidik(s: &str) -> String {
    let trimmed = s.trim();
    let Some((reg, hex)) = trimmed.split_once(':') else {
        return trimmed.to_string();
    };
    let hex_norm = if hex.len() == 66 && hex.starts_with("05") {
        &hex[2..]
    } else {
        hex
    };
    format!("{reg}:{hex_norm}")
}

/// Sidik creds aktif HANYA kalau cocok dengan isi marker `<db>.ident`.
/// `None` = creds tak terbaca / marker hilang/beda (sesi sudah di-purge atau
/// creds sudah dirotasi) → jangan sentuh Turso.
fn sidik_aktif_dengan_marker(creds_path: &Path, db_path: &Path) -> anyhow::Result<Option<String>> {
    let Some(sidik) = sidik_creds_aktif(creds_path)? else {
        return Ok(None);
    };
    let marker = db_path.with_extension("ident");
    let Ok(marker_isi) = std::fs::read_to_string(&marker) else {
        return Ok(None);
    };
    let cocok =
        marker_isi.trim() == sidik || normalisasi_sidik(&marker_isi) == normalisasi_sidik(&sidik);
    Ok(cocok.then_some(sidik))
}

/// Sidik identitas dari creds.json aktif — sama dengan yang dihitung
/// `prepare_store`: `registration_id:hex(signedIdentityKey.public)`.
/// `None` = creds tidak bisa dibaca / tanpa identity key → snapshot skip.
fn sidik_creds_aktif(creds_path: &Path) -> anyhow::Result<Option<String>> {
    let raw = std::fs::read_to_string(creds_path).context("baca creds.json")?;
    let (_m, c) = match crate::creds::inspect_creds(&raw) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::BOT_TURSO_CREDS_UNREADABLE));
            return Ok(None);
        }
    };
    let mut ident = crate::creds::b64(&c.signed_identity_key.public)?;
    if ident.len() == 32 {
        ident.insert(0, 0x05);
    }
    Ok(Some(format!(
        "{}:{}",
        c.registration_id,
        ident.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )))
}

fn jendela_prune_tc() -> (i64, i64) {
    use wacore::iq::tctoken::{
        TcTokenConfig, sender_tc_token_expiration_cutoff_with, tc_token_expiration_cutoff,
    };
    (
        tc_token_expiration_cutoff(),
        sender_tc_token_expiration_cutoff_with(&TcTokenConfig::default()),
    )
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn format_log_prune(db: &str, r: &crate::session_cleanup::CleanupReport) -> String {
    let mut bagian = vec![format!("db={db}")];
    for (nama, nilai) in [
        ("msg_secrets", r.msg_secrets),
        ("sent", r.sent_messages),
        ("pending", r.pending_inbound),
        ("prekey_rusak", r.prekey_rusak),
        ("identity_rusak", r.identity_rusak),
        ("sesi_kosong", r.sesi_kosong),
        ("sesi_yatim", r.sesi_yatim),
        ("child_basi", r.child_basi),
        ("registry_basi", r.registry_basi),
        ("base_basi", r.base_basi),
    ] {
        if nilai > 0 {
            bagian.push(format!("{nama}={nilai}"));
        }
    }
    format!("[sesi] prune {}", bagian.join(" "))
}

/// Prune tc_tokens + session berkala: jalur connect hanya prune sekali,
/// sehingga baris dari perangkat lama menumpuk kalau bot hidup berhari-hari.
pub fn spawn_prune_task(
    store: SqliteStore,
    db_path: Option<PathBuf>,
) -> tokio::task::JoinHandle<()> {
    use wacore::store::traits::{DeviceStore, ProtocolStore};
    tokio::spawn(async move {
        // Tunda tick pertama 10 menit supaya prune/WAL-truncate tidak berebut
        // kunci SQLite dengan `Bot::builder().build()` dan handshake awal boot.
        let periode = std::time::Duration::from_secs(600);
        let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + periode, periode);
        loop {
            ticker.tick().await;
            let (token_cutoff, sender_cutoff) = jendela_prune_tc();
            match store
                .delete_expired_tc_tokens(token_cutoff, sender_cutoff)
                .await
            {
                Ok(n) if n > 0 => tracing::info!(
                    jumlah = n,
                    "{}",
                    i18n::log_text(i18n_log::BOT_STORE_TC_PRUNED)
                ),
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::BOT_STORE_TC_PRUNE_FAILED))
                }
            }
            if let Some(path) = &db_path {
                let path = path.display().to_string();
                match crate::session_cleanup::bersihkan(&path, now_secs()).await {
                    Ok(r) if r.total() > 0 => tracing::info!("{}", format_log_prune(&path, &r)),
                    Ok(_) => {}
                    Err(e) => {
                        tracing::warn!(error = %e, db = %path, "{}", i18n::log_text(i18n_log::BOT_SESSION_PRUNE_FAILED))
                    }
                }
            }
            // Jalankan maintenance SQLite pada pool aktif (`PRAGMA optimize`,
            // `wal_checkpoint(TRUNCATE)`, `PRAGMA shrink_memory`) agar halaman
            // cache SQLite koneksi hidup ikut dilepas kembali ke jemalloc.
            if let Err(e) = store.maintenance().await {
                tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::BOT_STORE_MAINTENANCE_FAILED));
            }
        }
    })
}

/// Jalur produksi dengan kepemilikan [`OpsPenutup`] agar task prune berkala
/// tetap hidup selama uptime bot dan dihentikan rapi saat shutdown.
pub async fn connect_device_managed<F, Fut>(
    store: SqliteStore,
    on_ready: F,
) -> Result<(BotHandle, OpsPenutup)>
where
    F: Fn(Arc<Client>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let params = ConnectionParams::from_env().context("rakit param koneksi utama")?;
    connect_device_with_params(&params, store, on_ready).await
}

pub async fn connect_device<F, Fut>(store: SqliteStore, on_ready: F) -> Result<BotHandle>
where
    F: Fn(Arc<Client>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let (handle, mut ops) = connect_device_managed(store, on_ready).await?;
    // Caller lama tidak menahan `OpsPenutup`; lepaskan JoinHandle prune agar
    // tidak langsung ter-abort saat `ops` di-drop di akhir fungsi ini.
    let _ = ops.prune.take();
    Ok(handle)
}

/// Seperti [`connect_device`], tapi jalur creds/settings/store, `bot_id`, dan
/// scope Turso diambil dari [`ConnectionParams`], bukan dari env.
pub async fn connect_device_with_params<F, Fut>(
    params: &ConnectionParams,
    store: SqliteStore,
    on_ready: F,
) -> Result<(BotHandle, OpsPenutup)>
where
    F: Fn(Arc<Client>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let creds = load_guard_creds(Some(params.creds_path.to_str().unwrap_or_default()));
    let cfg = KONFIG
        .get()
        .cloned()
        .unwrap_or_else(oktz_core::config::Config::default);
    let prune = spawn_prune_task(store.clone(), Some(params.store_path.clone()));

    let (turso_conn, interval) =
        if params.mirror_turso && cfg.turso.enabled && !cfg.turso.url.is_empty() {
            (
                Some(oktz_store::turso::TursoStore::bare(
                    cfg.turso.url.clone(),
                    cfg.turso.auth_token.clone(),
                )),
                std::time::Duration::from_millis(cfg.turso.sync_interval.max(15_000)),
            )
        } else {
            (None, std::time::Duration::from_secs(15))
        };
    let wiring = match wiring_from_shared(
        &params.settings_path,
        cfg.owner_numbers.clone(),
        bot_id_from(&creds),
        cfg.runtime(),
        params.shared_store.as_ref(),
    ) {
        Ok(mut w) => {
            w.limits = limit_settings_from(&cfg);
            w.session_scope = params.session_scope.clone();
            let bot_id = w.bot_id.clone();
            w.ctx
                .set_bot_context(&bot_id, params.session_scope.starts_with("main:jadibot:"));
            // Mirror Turso: backup database JSON + SQLite non-sesi, retry,
            // flush final saat shutdown. Turso mati = warning, bukan gagal boot.
            if let Some(t) = turso_conn.as_ref() {
                let wiring = Arc::new(w);
                wiring.boot_and_spawn_turso(t.clone(), interval);
                Some(wiring)
            } else {
                Some(Arc::new(w))
            }
        }
        Err(e) => {
            tracing::error!(
                error = %e,
                settings = %params.settings_path.display(),
                "{}",
                i18n::log_text(i18n_log::BOT_PIPELINE_INACTIVE)
            );
            None
        }
    };
    if wiring.is_some() {
        tracing::info!(settings = %params.settings_path.display(), "{}", i18n::log_text(i18n_log::BOT_PIPELINE_READY));
    }

    let purge_turso = if params.purge_turso {
        turso_conn.clone()
    } else {
        None
    };
    if params.purge_turso
        && let Some(w) = &wiring
    {
        w.pasang_jadibot_manager(turso_conn.clone());
    }
    let mut ops = OpsPenutup {
        wiring: wiring.clone(),
        prune: Some(prune),
        guard: None,
    };
    let siap = Arc::new(AtomicBool::new(!params.tahan_logout_sebelum_siap));
    let siap_ready = Arc::clone(&siap);
    let (handle, guard) = pairing_run::connect_device_guarded_with_turso_gated(
        store,
        creds,
        PurgePlan::new(
            Some(params.store_path.clone()),
            Some(params.creds_path.clone()),
        ),
        purge_turso,
        params.signal_cache_max_entries,
        siap,
        params.on_trusted_logout.clone(),
        move |client: Arc<Client>| {
            if let Some(w) = &wiring {
                w.attach(&client);
            }
            siap_ready.store(true, Ordering::Release);
            on_ready(client)
        },
    )
    .await?;
    ops.guard = Some(guard);
    Ok((handle, ops))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pairing;
    use oktz_router::RouterContext;

    static SEQ_TEST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static ENV_CREDS_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[test]
    fn limit_settings_memakai_nilai_config() {
        let mut cfg = oktz_core::config::Config::default();
        cfg.energi.default = 42;
        cfg.energi.owner = -1;
        cfg.features.anti_spam = false;
        cfg.auto_work.points = 7;
        cfg.auto_work.duration_secs = 30;
        let l = limit_settings_from(&cfg);
        assert_eq!(l.energi.default, 42);
        assert_eq!(l.energi.owner, -1);
        assert!(!l.anti_spam);
        assert_eq!(l.auto_work.points, 7);
        assert_eq!(l.auto_work.duration_secs, 30);
    }

    #[test]
    fn device_props_menyerupai_wa_web_safari_macos() {
        use whatsapp_rust::wacore::version::WA_WEB_VERSION;
        use whatsapp_rust::waproto::whatsapp::device_props::PlatformType;

        let p = device_props();
        assert_eq!(p.os.as_deref(), Some("Mac OS"));
        assert_eq!(p.platform_type, Some(PlatformType::SAFARI));
        let v = p.version.expect("versi harus diisi");
        assert_eq!(
            (v.primary, v.secondary, v.tertiary),
            (
                Some(WA_WEB_VERSION.0),
                Some(WA_WEB_VERSION.1),
                Some(WA_WEB_VERSION.2)
            )
        );
    }

    fn tmpfile(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("oktz-bot-test-{name}.json"));
        let _ = std::fs::remove_file(&p);
        p
    }

    #[tokio::test]
    async fn prune_tc_tokens_scoping_per_device() {
        use wacore::store::traits::{ProtocolStore, TcTokenEntry};
        let db = format!(
            "file:memdb_tc_device_{}?mode=memory&cache=shared",
            std::process::id()
        );
        let a = whatsapp_rust::store::SqliteDatabase::open(
            &db,
            whatsapp_rust::store::SqliteDatabaseConfig::default(),
        )
        .await
        .unwrap()
        .store(1);
        let b = whatsapp_rust::store::SqliteDatabase::open(
            &db,
            whatsapp_rust::store::SqliteDatabaseConfig::default(),
        )
        .await
        .unwrap()
        .store(2);
        for (store, jid) in [(&a, "satu@lid"), (&b, "dua@lid")] {
            store
                .put_tc_token(
                    jid,
                    &TcTokenEntry {
                        token: vec![1, 2, 3],
                        token_timestamp: 100,
                        sender_timestamp: Some(100),
                    },
                )
                .await
                .unwrap();
        }

        // 0.8: `delete_expired_tc_tokens` scoping per device_id — prune dari
        // device 2 hanya menyentuh baris device 2.
        assert_eq!(b.delete_expired_tc_tokens(1000, 1000).await.unwrap(), 1);
        assert!(a.get_tc_token("satu@lid").await.unwrap().is_some());
        assert!(b.get_tc_token("dua@lid").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn ops_penutup_drop_mengabort_prune() {
        let h = tokio::spawn(std::future::pending::<()>());
        let abort = h.abort_handle();
        let ops = OpsPenutup {
            wiring: None,
            prune: Some(h),
            guard: None,
        };
        drop(ops);
        tokio::task::yield_now().await;
        assert!(
            abort.is_finished(),
            "task prune harus abort saat OpsPenutup drop"
        );
    }

    #[test]
    fn format_log_prune_hanya_berisi_kategori_non_nol() {
        let r = crate::session_cleanup::CleanupReport {
            msg_secrets: 2,
            sesi_yatim: 1,
            ..Default::default()
        };
        let s = format_log_prune("db.sqlite", &r);
        assert!(s.contains("msg_secrets=2"));
        assert!(s.contains("sesi_yatim=1"));
        assert!(!s.contains("prekey_rusak=0"));
    }

    #[test]
    fn explicit_creds_path_beats_env() {
        assert_eq!(
            resolve_creds_path(Some("/a/creds.json"), Some("/b/creds.json")),
            Some(PathBuf::from("/a/creds.json"))
        );
    }

    // ---------- snapshot session → Turso (ganti mirror per-baris) ----------

    #[tokio::test]
    async fn snapshot_session_copies_db_creds_ident_when_marker_matches() {
        let _env = ENV_CREDS_LOCK.lock().await;
        use diesel::RunQueryDsl;

        let dir = std::env::temp_dir().join(format!(
            "oktz-snapshot-match-{}",
            SEQ_TEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("oktz-run.db");

        // Buat db sqlite sungguhan + marker ident + creds.json.
        {
            use diesel::connection::Connection;
            let mut c =
                diesel::sqlite::SqliteConnection::establish(&db_path.to_string_lossy()).unwrap();
            diesel::sql_query("CREATE TABLE t (a TEXT)")
                .execute(&mut c)
                .unwrap();
            diesel::sql_query("INSERT INTO t (a) VALUES ('satu')")
                .execute(&mut c)
                .unwrap();
        }
        // Creds sah (roundtrip device_ke_creds_json) supaya sidik bisa dihitung.
        let d = wacore::store::Device {
            pn: "6285143885645:59@s.whatsapp.net".parse().ok(),
            registration_id: 123,
            ..Default::default()
        };
        let creds_json = serde_json::to_string(&crate::creds::device_ke_creds_json(&d)).unwrap();
        let sidik = {
            let (_m, c) = crate::creds::inspect_creds(&creds_json).unwrap();
            let mut ident = crate::creds::b64(&c.signed_identity_key.public).unwrap();
            if ident.len() == 32 {
                ident.insert(0, 0x05);
            }
            format!(
                "{}:{}",
                c.registration_id,
                ident.iter().map(|b| format!("{b:02x}")).collect::<String>()
            )
        };
        std::fs::write(db_path.with_extension("ident"), &sidik).unwrap();
        let creds_path = dir.join("creds.json");
        std::fs::write(&creds_path, &creds_json).unwrap();
        unsafe { std::env::set_var(CREDS_ENV, &creds_path) };

        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();

        let ok = snapshot_session_to_turso(&t, &conn, &db_path)
            .await
            .unwrap();
        assert!(ok, "marker cocok → snapshot jalan");

        let st = t.get_session_state(&conn, "main").await.unwrap().unwrap();
        assert_eq!(st.ident, sidik);
        assert!(
            st.creds.contains("\"registered\":true"),
            "creds = isi creds.json"
        );
        assert!(!st.db.is_empty(), "db tidak kosong");

        // Isi kolom db = base64(gzip(sqlite file)) — decode balik harus file
        // sqlite valid berisi tabel t.
        let raw = oktz_store::gunzip_b64(&st.db).unwrap();
        let tmp = dir.join("balik.db");
        std::fs::write(&tmp, &raw).unwrap();
        {
            use diesel::connection::Connection;
            use diesel::sql_query;
            use diesel::sql_types::Text;
            #[derive(diesel::QueryableByName)]
            struct Baris {
                #[diesel(sql_type = Text)]
                a: String,
            }
            let mut c =
                diesel::sqlite::SqliteConnection::establish(&tmp.to_string_lossy()).unwrap();
            let rows: Vec<Baris> = sql_query("SELECT a FROM t").load(&mut c).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].a, "satu");
        }

        unsafe { std::env::remove_var(CREDS_ENV) };
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn snapshot_memakai_scope_dari_param() {
        let dir = std::env::temp_dir().join(format!(
            "oktz-snapshot-scope-{}",
            SEQ_TEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("jadibot.db");
        {
            use diesel::RunQueryDsl;
            use diesel::connection::Connection;
            let mut c = diesel::sqlite::SqliteConnection::establish(&db.to_string_lossy()).unwrap();
            diesel::sql_query("CREATE TABLE t (a TEXT)")
                .execute(&mut c)
                .unwrap();
            diesel::sql_query("INSERT INTO t (a) VALUES ('satu')")
                .execute(&mut c)
                .unwrap();
        }
        let d = wacore::store::Device {
            pn: "6285143885645:59@s.whatsapp.net".parse().ok(),
            registration_id: 6281,
            ..Default::default()
        };
        let creds_json = serde_json::to_string(&crate::creds::device_ke_creds_json(&d)).unwrap();
        let sidik = {
            let (_m, c) = crate::creds::inspect_creds(&creds_json).unwrap();
            let mut ident = crate::creds::b64(&c.signed_identity_key.public).unwrap();
            if ident.len() == 32 {
                ident.insert(0, 0x05);
            }
            format!(
                "{}:{}",
                c.registration_id,
                ident.iter().map(|b| format!("{b:02x}")).collect::<String>()
            )
        };
        std::fs::write(db.with_extension("ident"), &sidik).unwrap();
        let creds = dir.join("creds.json");
        std::fs::write(&creds, &creds_json).unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let lib = libsql::Builder::new_local(":memory:")
                .build()
                .await
                .unwrap();
            let conn = lib.connect().unwrap();
            let store = oktz_store::turso::TursoStore::with_conn(conn.clone());
            store.ensure_tables(&conn).await.unwrap();

            assert!(
                snapshot_session_to_turso_with(
                    &store,
                    &conn,
                    &db,
                    &creds,
                    "main:jadibot:6281:6282"
                )
                .await
                .unwrap()
            );
            let row = store
                .get_session_state(&conn, "main:jadibot:6281:6282")
                .await
                .unwrap()
                .unwrap();
            assert!(!row.db.is_empty());
            assert_eq!(row.ident, sidik);
            assert!(
                store
                    .get_session_state(&conn, "main")
                    .await
                    .unwrap()
                    .is_none()
            );
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn snapshot_skip_kalau_db_hilang_dan_tidak_membuat_db_kosong() {
        let _env = ENV_CREDS_LOCK.lock().await;
        // Sesi sudah di-purge: creds+marker masih, db sudah dipindah. Snapshot
        // tidak boleh membuat db kosong lalu menimpanya ke Turso.
        let dir = std::env::temp_dir().join(format!(
            "oktz-snapshot-nodb-{}",
            SEQ_TEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("oktz-run.db");
        let d = wacore::store::Device {
            pn: "6285143885645:59@s.whatsapp.net".parse().ok(),
            registration_id: 321,
            ..Default::default()
        };
        let creds_json = serde_json::to_string(&crate::creds::device_ke_creds_json(&d)).unwrap();
        let sidik = {
            let (_m, c) = crate::creds::inspect_creds(&creds_json).unwrap();
            let mut ident = crate::creds::b64(&c.signed_identity_key.public).unwrap();
            if ident.len() == 32 {
                ident.insert(0, 0x05);
            }
            format!(
                "{}:{}",
                c.registration_id,
                ident.iter().map(|b| format!("{b:02x}")).collect::<String>()
            )
        };
        std::fs::write(db_path.with_extension("ident"), &sidik).unwrap();
        let creds_path = dir.join("creds.json");
        std::fs::write(&creds_path, &creds_json).unwrap();
        unsafe { std::env::set_var(CREDS_ENV, &creds_path) };

        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();

        let ok = snapshot_session_to_turso(&t, &conn, &db_path)
            .await
            .unwrap();
        assert!(!ok, "db hilang → jangan snapshot");
        assert!(!db_path.exists(), "db kosong tidak boleh dibuat");
        assert_eq!(t.get_session_state(&conn, "main").await.unwrap(), None);

        unsafe { std::env::remove_var(CREDS_ENV) };
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn snapshot_session_skips_when_marker_mismatch_or_missing() {
        let _env = ENV_CREDS_LOCK.lock().await;
        let dir = std::env::temp_dir().join(format!(
            "oktz-snapshot-skip-{}",
            SEQ_TEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("oktz-run.db");
        std::fs::write(&db_path, b"sqlite").unwrap();
        std::fs::write(db_path.with_extension("ident"), "123:lama").unwrap();
        let creds_path = dir.join("creds.json");
        std::fs::write(&creds_path, r#"{"registered":true}"#).unwrap();
        unsafe { std::env::set_var(CREDS_ENV, &creds_path) };

        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();

        // Marker ada di disk, tapi creds.json TIDAK punya signedIdentityKey →
        // sidik tidak bisa dihitung → skip (bukan tulis dengan sidik ngawur).
        let ok = snapshot_session_to_turso(&t, &conn, &db_path).await;
        assert!(
            ok.is_err() || !ok.unwrap(),
            "sidik tak bisa dihitung = skip"
        );

        // Tanpa marker `.ident` sama sekali → skip.
        std::fs::remove_file(db_path.with_extension("ident")).unwrap();
        let ok2 = snapshot_session_to_turso(&t, &conn, &db_path).await;
        assert!(ok2.is_err() || !ok2.unwrap(), "marker hilang = skip");

        // Turso tidak berubah.
        assert_eq!(t.get_session_state(&conn, "main").await.unwrap(), None);

        unsafe { std::env::remove_var(CREDS_ENV) };
        std::fs::remove_dir_all(&dir).ok();
    }
    #[tokio::test]
    async fn flush_once_turso_writes_only_when_dirty() {
        use oktz_store::turso::TursoStore;
        let dir = std::env::temp_dir().join(format!(
            "oktz-flushonce-{}",
            SEQ_TEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"users":{"628111":{"koin":3}}}"#).unwrap();
        let wiring = Arc::new(wiring_from(&path, Vec::<String>::new(), "bot").unwrap());
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();

        *wiring.turso.lock().unwrap() = Some((t.clone(), std::time::Duration::from_secs(15)));
        // Belum kotor → flush tidak menulis apa pun.
        wiring.flush_once_turso().await;
        assert!(!t.has_any_store(&conn).await.unwrap());

        // Tulis mutasi → kotor → flush mengisi Turso.
        wiring
            .ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetUser {
                    jid: "628222@s.whatsapp.net".into(),
                    data: serde_json::json!({ "koin": 7 }),
                }],
                1_000,
            )
            .unwrap();
        wiring.flush_once_turso().await;
        let users = t.load_store(&conn, "users").await.unwrap().unwrap();
        assert_eq!(users["628222"]["koin"], 7);
        assert_eq!(users["628111"]["koin"], 3, "store lama tidak boleh hilang");
    }

    #[test]
    fn wiring_shared_store_tidak_menimpa_tulisan_lain() {
        let dir = std::env::temp_dir().join(format!(
            "oktz-shared-store-{}",
            SEQ_TEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        let shared = Arc::new(StoreContext::new(Arc::new(JsonStore::open(&path).unwrap())));
        let a = wiring_from_shared(
            &path,
            Vec::<String>::new(),
            "a",
            oktz_core::config::Runtime::default(),
            Some(&shared),
        )
        .unwrap();
        let b = wiring_from_shared(
            &path,
            Vec::<String>::new(),
            "b",
            oktz_core::config::Runtime::default(),
            Some(&shared),
        )
        .unwrap();

        a.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetSetting {
                    key: "dariA".into(),
                    value: serde_json::json!({"n": 1}),
                }],
                1,
            )
            .unwrap();
        assert_eq!(b.ctx.settings_entry()["dariA"]["n"], 1);

        b.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetSetting {
                    key: "dariB".into(),
                    value: serde_json::json!({"n": 2}),
                }],
                2,
            )
            .unwrap();
        assert_eq!(a.ctx.settings_entry()["dariB"]["n"], 2);
        let disk = JsonStore::open(&path).unwrap();
        assert_eq!(disk.all()["settings"]["dariA"]["n"], 1);
        assert_eq!(disk.all()["settings"]["dariB"]["n"], 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn backup_paths_derives_database_root_and_settings_rel() {
        assert_eq!(
            backup_paths(Path::new("./database/main/settings.json")),
            (
                PathBuf::from("./database"),
                "main/settings.json".to_string()
            )
        );
        let tmp = std::env::temp_dir()
            .join("oktz-root-test")
            .join("settings.json");
        assert_eq!(
            backup_paths(&tmp),
            (
                std::env::temp_dir().join("oktz-root-test"),
                "settings.json".to_string()
            )
        );
    }

    #[tokio::test]
    async fn flush_backup_uploads_json_database_and_skips_session() {
        use oktz_store::turso::TursoStore;
        let root = std::env::temp_dir().join(format!(
            "oktz-backup-flush-{}",
            SEQ_TEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let db_dir = root.join("database");
        std::fs::create_dir_all(db_dir.join("main")).unwrap();
        std::fs::create_dir_all(db_dir.join("wa")).unwrap();
        let settings = db_dir.join("main/settings.json");
        std::fs::write(&settings, r#"{"users":{"628111":{"koin":3}}}"#).unwrap();
        std::fs::write(db_dir.join("main/prefix.json"), r#"{"prefix":"!"}"#).unwrap();
        std::fs::write(db_dir.join("wa/oktz-run.db"), "session").unwrap();
        std::fs::write(db_dir.join("main/creds.json"), "{}").unwrap();
        let wiring = Arc::new(wiring_from(&settings, Vec::<String>::new(), "bot").unwrap());
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();
        *wiring.turso.lock().unwrap() = Some((t.clone(), std::time::Duration::from_secs(15)));

        wiring
            .ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetUser {
                    jid: "628222@s.whatsapp.net".into(),
                    data: serde_json::json!({ "koin": 7 }),
                }],
                1_000,
            )
            .unwrap();
        wiring.flush_once_turso().await;

        let users = t.load_store(&conn, "users").await.unwrap().unwrap();
        assert_eq!(users["628222"]["koin"], 7);
        let metas: Vec<String> = t
            .list_database_files(&conn)
            .await
            .unwrap()
            .into_iter()
            .map(|m| m.path)
            .collect();
        assert_eq!(metas, vec!["main/prefix.json", "main/settings.sqlite3"]);
        let prefix = t
            .get_database_file(&conn, "main/prefix.json")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(prefix.kind, "json");
        assert_eq!(prefix.data, r#"{"prefix":"!"}"#);
        assert!(
            t.list_session_scopes(&conn).await.unwrap().is_empty(),
            "session tidak boleh ditulis ke Turso"
        );

        // Putaran kedua dengan isi sama: tidak ada tulis ulang.
        wiring.ctx.mark_dirty_turso();
        let before = t.list_store_hashes(&conn).await.unwrap();
        wiring.flush_once_turso().await;
        assert_eq!(before, t.list_store_hashes(&conn).await.unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn boot_sync_restores_missing_database_files_only() {
        use oktz_store::turso::{TursoStore, content_hash};
        let root = std::env::temp_dir().join(format!(
            "oktz-backup-restore-{}",
            SEQ_TEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let db_dir = root.join("database");
        std::fs::create_dir_all(db_dir.join("main")).unwrap();
        let settings = db_dir.join("main/settings.json");
        std::fs::write(&settings, r#"{"settings":{"selfMode":false}}"#).unwrap();
        std::fs::write(db_dir.join("main/ada.json"), r#"{"lokal":true}"#).unwrap();
        let wiring = wiring_from(&settings, Vec::<String>::new(), "bot").unwrap();

        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();
        t.put_database_file(
            &conn,
            "main/prefix.json",
            "json",
            r#"{"prefix":"!"}"#,
            &content_hash(br#"{"prefix":"!"}"#),
        )
        .await
        .unwrap();
        t.put_database_file(
            &conn,
            "main/ada.json",
            "json",
            r#"{"remote":true}"#,
            &content_hash(br#"{"remote":true}"#),
        )
        .await
        .unwrap();

        wiring.boot_sync_turso(&t, &conn).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(db_dir.join("main/prefix.json")).unwrap(),
            r#"{"prefix":"!"}"#
        );
        assert_eq!(
            std::fs::read_to_string(db_dir.join("main/ada.json")).unwrap(),
            r#"{"lokal":true}"#,
            "file lokal yang ada tidak ditimpa"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn flush_connect_gagal_menandai_kotor_lagi() {
        let dir = std::env::temp_dir().join(format!(
            "oktz-retry-connect-{}",
            SEQ_TEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), "{}").unwrap();
        let wiring = wiring_from(&dir.join("settings.json"), Vec::<String>::new(), "bot").unwrap();
        let store = oktz_store::turso::TursoStore::bare(":::".into(), "token".into());
        *wiring.turso.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((store, std::time::Duration::from_secs(1)));

        wiring.ctx.mark_dirty_turso();
        wiring.flush_once_turso().await;
        assert!(
            wiring.ctx.is_dirty_turso(),
            "koneksi gagal harus mempertahankan flag kotor untuk retry"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn flush_ensure_gagal_menandai_kotor_lagi() {
        let dir = std::env::temp_dir().join(format!(
            "oktz-retry-ensure-{}",
            SEQ_TEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), "{}").unwrap();
        let wiring = wiring_from(&dir.join("settings.json"), Vec::<String>::new(), "bot").unwrap();
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        conn.authorizer(Some(std::sync::Arc::new(
            |ctx: &libsql::AuthContext<'_>| {
                if matches!(ctx.action, libsql::AuthAction::CreateTable { .. }) {
                    libsql::Authorization::Deny
                } else {
                    libsql::Authorization::Allow
                }
            },
        )))
        .unwrap();
        let store = oktz_store::turso::TursoStore::with_conn(conn);
        *wiring.turso.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((store, std::time::Duration::from_secs(1)));

        wiring.ctx.mark_dirty_turso();
        wiring.flush_once_turso().await;
        assert!(
            wiring.ctx.is_dirty_turso(),
            "ensure_tables gagal harus mempertahankan flag kotor"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn explicit_creds_path_beats_env_dup_guard() {
        // Penanda urutan test: test di atas menambah test tokio; tidak ada
        // yang perlu diuji di sini selain memastikan mod test tetap compile.
    }

    #[test]
    fn sesi_lama_dipakai_hanya_kalau_sidik_creds_cocok() {
        assert!(sesi_lama_boleh_dipakai(true, Some("7:abc\n"), "7:abc"));
        assert!(!sesi_lama_boleh_dipakai(true, Some("8:abc"), "7:abc"));
        assert!(
            !sesi_lama_boleh_dipakai(true, None, "7:abc"),
            "db tanpa marker sidik tidak boleh dipercaya"
        );
        assert!(!sesi_lama_boleh_dipakai(false, Some("7:abc"), "7:abc"));
    }

    #[test]
    fn env_is_the_fallback_and_blank_means_absent() {
        assert_eq!(
            resolve_creds_path(None, Some("/b/creds.json")),
            Some(PathBuf::from("/b/creds.json"))
        );
        assert_eq!(resolve_creds_path(None, None), None);
        assert_eq!(resolve_creds_path(None, Some("   ")), None);
        assert_eq!(
            resolve_creds_path(Some(""), Some("/b/creds.json")),
            Some(PathBuf::from("/b/creds.json")),
            "argumen kosong harus jatuh ke env, bukan jadi path invalid"
        );
    }

    #[test]
    fn load_guard_creds_reads_the_authenticated_markers() {
        let p = tmpfile("creds-ok");
        std::fs::write(
            &p,
            r#"{"registered": true, "account": {"details": "x"}, "additionalData": {}}"#,
        )
        .unwrap();
        let c = load_guard_creds(Some(p.to_str().unwrap()));
        assert!(pairing::is_authenticated(&c));
        std::fs::remove_file(&p).ok();
    }

    #[test]
    fn unreadable_creds_yield_null_so_logout_is_trusted() {
        // Arah konservatif: creds tak terbaca = "belum pernah ter-link",
        // jadi 401 langsung dipercaya. Guard TIDAK boleh gagal start.
        let c = load_guard_creds(Some("/definitely/not/here/creds.json"));
        assert!(c.is_null());
        assert!(!pairing::is_authenticated(&c));
    }

    #[tokio::test]
    async fn production_path_reads_creds_from_env() {
        let _env = ENV_CREDS_LOCK.lock().await;
        // `connect_device` memanggil `load_guard_creds(None)`, jadi cabang env
        // adalah satu-satunya yang dipakai jalur produksi. Diuji lewat env
        // sungguhan (bukan helper murni) supaya nama env-nya ikut terkunci —
        // kalau `CREDS_ENV` salah ketik, tes ini yang menangkapnya.
        let p = tmpfile("creds-env");
        std::fs::write(
            &p,
            r#"{"registered": true, "account": {"details": "x"}, "additionalData": {}}"#,
        )
        .unwrap();
        let path = p.to_str().unwrap();

        unsafe { std::env::set_var(CREDS_ENV, path) };
        let from_env = load_guard_creds(None);
        unsafe { std::env::remove_var(CREDS_ENV) };

        assert!(
            pairing::is_authenticated(&from_env),
            "{} tidak dibaca sebagai creds ter-autentikasi",
            CREDS_ENV
        );
        std::fs::remove_file(&p).ok();
    }

    // ---------- pipeline wiring (tanpa koneksi WA) ----------

    #[test]
    fn settings_path_defaults_under_the_database_dir() {
        // Default harus sama dengan yang dipakai oktz-bin (main.rs:166),
        // kalau tidak pipeline akan membaca store yang salah diam-diam.
        assert_eq!(
            settings_path("./database/main", None),
            PathBuf::from("./database/main/settings.json")
        );
    }

    #[test]
    fn settings_env_overrides_but_blank_does_not() {
        assert_eq!(
            settings_path("./database/main", Some("/var/lib/oktz/s.json")),
            PathBuf::from("/var/lib/oktz/s.json")
        );
        for blank in ["", "   "] {
            assert_eq!(
                settings_path("./database/main", Some(blank)),
                PathBuf::from("./database/main/settings.json"),
                "{blank:?} harus berarti tidak di-override, bukan path path-butuh-dibuat"
            );
        }
    }

    #[test]
    fn owner_path_defaults_under_database_dir_and_owner_entries_read_array() {
        assert_eq!(
            owner_path("./database/main"),
            PathBuf::from("./database/main/owner.json")
        );

        let p = tmpfile("owner-entries");
        std::fs::write(&p, r#"["6281","6282"]"#).unwrap();
        assert_eq!(
            owner_entries(&p),
            vec!["6281".to_string(), "6282".to_string()]
        );

        let missing =
            std::env::temp_dir().join(format!("oktz-bot-missing-owner-{}", std::process::id()));
        assert!(owner_entries(&missing).is_empty());
    }

    #[test]
    fn owner_numbers_become_identity_owners() {
        let id = identity_from_owners(vec!["6281".to_string(), "6282".to_string()]);
        assert!(id.is_owner("6281@s.whatsapp.net"));
        assert!(id.is_owner("6282:9@s.whatsapp.net"), "cocok lewat nomor");
        assert!(!id.is_owner("6283@s.whatsapp.net"));
        assert!(
            !id.is_premium("6281@s.whatsapp.net") && !id.is_admin("6281@s.whatsapp.net"),
            "premium/admin tidak punya sumber di Config — harus kosong, bukan menebak"
        );
    }

    #[test]
    fn load_identity_memfilter_expired_dari_settings_bersarang() {
        use serde_json::json;
        let p = tmpfile("premium-expired");
        std::fs::write(
            &p,
            json!({"settings":{"premiumUsers":["6281",{"id":"6282","expired":1}]}}).to_string(),
        )
        .unwrap();
        let id = load_identity(&p, std::iter::empty::<String>());
        assert!(id.is_premium("6281@s.whatsapp.net"));
        assert!(!id.is_premium("6282@s.whatsapp.net"));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn canonical_kosong_menekan_legacy() {
        use serde_json::json;
        let p = tmpfile("canonical-kosong");
        std::fs::write(
            &p,
            json!({"settings":{"premiumUsers":[],"premium":["6283"]}}).to_string(),
        )
        .unwrap();
        let id = load_identity(&p, std::iter::empty::<String>());
        assert!(!id.is_premium("6283@s.whatsapp.net"));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn legacy_dipakai_bila_kanonik_absen() {
        use serde_json::json;
        let p = tmpfile("legacy-partner");
        std::fs::write(
            &p,
            json!({"settings":{"partnerList":[{"id":"6284","expired":null}]}}).to_string(),
        )
        .unwrap();
        let id = load_identity(&p, std::iter::empty::<String>());
        assert!(id.is_partner("6284@s.whatsapp.net"));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn status_id_menormalkan_jid_device() {
        use serde_json::json;
        assert_eq!(
            status_id(&json!("628999:3@s.whatsapp.net")),
            Some("628999".to_string())
        );
        assert_eq!(
            status_id(&json!("0812@s.whatsapp.net")),
            Some("62812".to_string())
        );
    }

    #[test]
    fn bot_id_falls_back_when_creds_carry_no_me() {
        // `load_guard_creds` mengembalikan Null saat creds tak terbaca; jalur
        // ini tidak boleh menggagalkan boot hanya karena itu.
        assert_eq!(bot_id_from(&serde_json::Value::Null), DEFAULT_BOT_ID);
        assert_eq!(bot_id_from(&serde_json::json!({})), DEFAULT_BOT_ID);
        assert_eq!(
            bot_id_from(&serde_json::json!({"me": {"id": "  "}})),
            DEFAULT_BOT_ID
        );
        assert_eq!(
            bot_id_from(&serde_json::json!({"me": {"id": "6281@s.whatsapp.net"}})),
            "6281@s.whatsapp.net"
        );
    }

    #[test]
    fn wiring_builds_from_a_store_and_survives_a_missing_file() {
        let p = tmpfile("wiring");
        std::fs::write(&p, r#"{"settings": {"botMode": "public"}}"#).unwrap();
        let w = wiring_from(&p, vec!["6281".to_string()], "botid").unwrap();
        assert_eq!(w.bot_id, "botid");
        assert!(w.ctx.mode_settings().mode == "public");
        assert!(w.live.lock().unwrap().is_none(), "belum ada pipeline");
        std::fs::remove_file(&p).ok();
    }

    #[test]
    fn unreadable_settings_fail_wiring_without_panicking() {
        // File rusak = error yang harus jadi log + boot tanpa pipeline
        // (lihat connect_device), bukan panik di thread boot.
        let p = tmpfile("wiring-bad");
        std::fs::write(&p, "{ this is not json").unwrap();
        assert!(wiring_from(&p, Vec::new(), "botid").is_err());
        std::fs::remove_file(&p).ok();
    }

    #[test]
    fn wiring_context_is_cloned_so_attach_can_run_more_than_once() {
        // `attach` dipanggil ulang tiap reconnect; kalau ctx tidak bisa di-clone
        // atau state-nya berubah, pipeline kedua akan membaca store berbeda.
        let p = tmpfile("wiring-clone");
        std::fs::write(&p, r#"{"settings": {"onlyGc": true}}"#).unwrap();
        let w = wiring_from(&p, Vec::new(), "botid").unwrap();
        let a = w.ctx.clone();
        let b = w.ctx.clone();
        assert!(a.mode_settings().only_gc && b.mode_settings().only_gc);
        std::fs::remove_file(&p).ok();
    }

    #[tokio::test]
    async fn ops_penutup_hentikan_flush_final_turso_dan_membunuh_task() {
        let root = std::env::temp_dir().join(format!(
            "oktz-ops-stop-{}",
            SEQ_TEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let db_dir = root.join("database");
        std::fs::create_dir_all(db_dir.join("main")).unwrap();
        let settings = db_dir.join("main/settings.json");
        std::fs::write(
            &settings,
            r#"{"users":{"628111":{"koin":3}},"settings":{"selfMode":false}}"#,
        )
        .unwrap();
        std::fs::write(db_dir.join("main/prefix.json"), r#"{"prefix":"!"}"#).unwrap();
        let w = Arc::new(wiring_from(&settings, Vec::new(), "botid").unwrap());
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();
        let flush = tokio::spawn(std::future::pending::<()>());
        let flush_abort = flush.abort_handle();
        *w.turso_task.lock().unwrap() = Some(flush);
        *w.turso.lock().unwrap() = Some((t.clone(), std::time::Duration::from_secs(15)));
        w.ctx.mark_dirty_turso();

        OpsPenutup {
            wiring: Some(w.clone()),
            prune: None,
            guard: None,
        }
        .hentikan()
        .await;

        assert!(flush_abort.is_finished());
        assert!(w.turso_task.lock().unwrap().is_none());
        assert!(w.turso.lock().unwrap().is_none());
        assert_eq!(
            t.load_store(&conn, "users").await.unwrap().unwrap()["628111"]["koin"],
            3,
            "flush final harus menyimpan stores"
        );
        assert!(
            t.get_database_file(&conn, "main/prefix.json")
                .await
                .unwrap()
                .is_some(),
            "flush final harus menyimpan file database"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sesi_lama_tetap_cocok_antara_kunci_32_byte_dan_33_byte_prefiks_05() {
        let hex32 = "aa".repeat(32);
        let sidik32 = format!("42:{hex32}");
        let sidik33 = format!("42:05{hex32}");
        assert!(sesi_lama_boleh_dipakai(true, Some(&sidik32), &sidik33));
        assert!(sesi_lama_boleh_dipakai(true, Some(&sidik33), &sidik32));
        assert!(!sesi_lama_boleh_dipakai(true, Some("42:bb"), &sidik32));
    }
}
