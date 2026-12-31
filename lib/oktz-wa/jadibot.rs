//! Manajer koneksi WhatsApp tambahan (jadibot) di dalam satu proses.

use crate::pipeline::StoreContext;
use oktz_store::turso::TursoStore;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use oktz_core::i18n::{self, keys::log as i18n_log};
use whatsapp_rust::prelude::{BotHandle, Client};

pub const KODE_TTL: Duration = Duration::from_secs(180);
pub const RESERVATION_TTL: Duration = Duration::from_secs(210);
pub const KONEKSI_TTL: Duration = Duration::from_secs(60);

pub trait Notifier: Send + Sync + std::fmt::Debug {
    fn kirim(&self, chat: &str, teks: &str) -> Result<(), String>;
}

#[derive(Clone)]
pub struct Notif {
    pub chat: String,
    pub pengirim: Arc<dyn Notifier>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Penolakan {
    LimitGlobal,
    LimitPerUser,
    NomorBentrok,
    BukanPremium,
    BelumSiap,
    GagalPairing(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoJadibot {
    pub owner: String,
    pub number: String,
    pub scope: String,
    pub online: bool,
    pub uptime_secs: u64,
}

struct Sesi {
    owner: String,
    number: String,
    started: Instant,
    last_activity: Instant,
    generation: u64,
    handle: Option<BotHandle>,
    client: Option<Arc<Client>>,
    ops: Option<crate::bot::OpsPenutup>,
}

struct Pairing {
    generation: u64,
    cancelled: Arc<AtomicBool>,
    handle: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
struct State {
    reservasi: HashMap<String, (Instant, u64)>,
    kunci_nomor: HashMap<String, (Instant, u64)>,
    aktif: HashMap<String, Sesi>,
    pairing: HashMap<String, Pairing>,
    generation: u64,
}

struct Inti {
    ctx: Arc<StoreContext>,
    state: Arc<Mutex<State>>,
    tulis: Arc<Mutex<()>>,
    turso: Option<TursoStore>,
}

/// Stop one jadibot and wait until its SQLite pool is released, so removing
/// the session directory cannot leave r2d2 re-opening a vanished database.
async fn tutup_sesi(
    owner: &str,
    number: &str,
    client: Option<Arc<Client>>,
    handle: Option<BotHandle>,
    ops: Option<crate::bot::OpsPenutup>,
    logout: bool,
) {
    let released = match client.as_ref() {
        Some(client) => Some(client.store_release()),
        None => handle.as_ref().map(|h| h.client().store_release()),
    };
    if logout {
        if let Some(client) = client.as_ref() {
            match tokio::time::timeout(Duration::from_secs(10), client.logout()).await {
                Ok(report) => catat_logout(owner, number, report),
                Err(_) => {
                    tracing::warn!(
                        owner,
                        number,
                        "{}",
                        i18n::log_text(i18n_log::JADIBOT_LOGOUT_TIMEOUT)
                    )
                }
            }
        } else if let Some(handle) = handle.as_ref() {
            match tokio::time::timeout(Duration::from_secs(10), handle.client().logout()).await {
                Ok(report) => catat_logout(owner, number, report),
                Err(_) => {
                    tracing::warn!(
                        owner,
                        number,
                        "{}",
                        i18n::log_text(i18n_log::JADIBOT_LOGOUT_TIMEOUT)
                    )
                }
            }
        }
    }
    if let Some(ops) = ops {
        ops.hentikan().await;
    }
    if let Some(handle) = handle
        && tokio::time::timeout(Duration::from_secs(10), handle.shutdown())
            .await
            .is_err()
    {
        tracing::warn!(
            owner,
            number,
            "{}",
            i18n::log_text(i18n_log::JADIBOT_SHUTDOWN_TIMEOUT)
        );
    }
    drop(client);
    if let Some(released) = released
        && tokio::time::timeout(Duration::from_secs(10), released.wait())
            .await
            .is_err()
    {
        tracing::warn!(
            owner,
            number,
            "{}",
            i18n::log_text(i18n_log::JADIBOT_STORE_RELEASE_TIMEOUT)
        );
    }
}

impl Inti {
    #[allow(clippy::too_many_arguments)]
    async fn teardown_koneksi(
        &self,
        owner: &str,
        number: &str,
        generation: u64,
        client: Option<Arc<Client>>,
        handle: Option<BotHandle>,
        ops: Option<crate::bot::OpsPenutup>,
    ) {
        tutup_sesi(owner, number, client, handle, ops, true).await;
        let milik = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let milik = generation_milik(&st, owner, number, generation);
            lepas_generation(&mut st, owner, number, generation);
            milik
        };
        if !milik {
            return;
        }
        let dir = path_jadibot(owner, number);
        if let Err(e) = std::fs::remove_dir_all(&dir)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                error = %e,
                path = %dir.display(),
                "{}",
                i18n::log_text(i18n_log::JADIBOT_RMDIR_FAILED)
            );
        }
        let scope = scope_jadibot(owner, number);
        if let Some(turso) = &self.turso {
            match turso.connect().await {
                Ok(conn) => {
                    if let Err(e) = turso.delete_session_state(&conn, &scope).await {
                        tracing::warn!(
                            error = %e,
                            scope,
                            "{}",
                            i18n::log_text(i18n_log::JADIBOT_TURSO_DELETE_FAILED)
                        );
                    }
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        scope,
                        "{}",
                        i18n::log_text(i18n_log::JADIBOT_TURSO_CONN_FAILED)
                    )
                }
            }
        }
        hapus_entri(&self.ctx, &self.tulis, &scope);
    }

    #[allow(clippy::too_many_arguments)]
    async fn gagal_koneksi(
        &self,
        owner: &str,
        number: &str,
        generation: u64,
        client: Option<Arc<Client>>,
        handle: Option<BotHandle>,
        ops: Option<crate::bot::OpsPenutup>,
        notif: &Notif,
    ) {
        self.teardown_koneksi(owner, number, generation, client, handle, ops)
            .await;
        kirim_notif(
            notif,
            i18n::log_fill(i18n_log::JADIBOT_CONN_FAILED_UI, &[("number", number)]),
        )
        .await;
    }
}

pub struct JadibotManager {
    ctx: Arc<StoreContext>,
    turso: Option<TursoStore>,
    limit_total: AtomicUsize,
    limit_per_user: usize,
    state: Arc<Mutex<State>>,
    /// Serialisasi baca+ubah+apply `jadibotSessions` (pairing vs stop).
    tulis: Arc<Mutex<()>>,
}

pub fn scope_jadibot(owner: &str, number: &str) -> String {
    format!("main:jadibot:{owner}:{number}")
}

pub fn path_jadibot(owner: &str, number: &str) -> PathBuf {
    PathBuf::from("storage/jadibot").join(owner).join(number)
}

fn path_jadibot_lama(owner: &str, number: &str) -> PathBuf {
    PathBuf::from("database/wa/jadibot")
        .join(owner)
        .join(number)
}

fn pindahkan_dir(lama: &std::path::Path, baru: &std::path::Path) -> std::io::Result<bool> {
    if !lama.exists() || baru.join("creds.json").is_file() {
        return Ok(false);
    }
    if baru.exists() {
        std::fs::remove_dir_all(baru)?;
    }
    if let Some(parent) = baru.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(lama, baru).is_ok() {
        return Ok(true);
    }
    let tmp = baru.with_file_name(format!(
        "{}.tmp-{}",
        baru.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    if let Err(e) = salin_dir(lama, &tmp) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, baru) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    std::fs::remove_dir_all(lama)?;
    Ok(true)
}

fn salin_dir(lama: &std::path::Path, baru: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(baru)?;
    for entri in std::fs::read_dir(lama)? {
        let entri = entri?;
        let tujuan = baru.join(entri.file_name());
        if entri.file_type()?.is_dir() {
            salin_dir(&entri.path(), &tujuan)?;
        } else {
            std::fs::copy(entri.path(), tujuan)?;
        }
    }
    Ok(())
}

static RUNTIME: OnceLock<tokio::runtime::Handle> = OnceLock::new();

fn spawn_latar<F>(fut: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    if let Some(h) = RUNTIME.get() {
        h.spawn(fut);
    }
}

fn siapkan_path_jadibot(owner: &str, number: &str) {
    if let Err(e) = pindahkan_dir(
        &path_jadibot_lama(owner, number),
        &path_jadibot(owner, number),
    ) {
        tracing::warn!(
            error = %e,
            owner,
            number,
            "{}",
            i18n::log_text(i18n_log::JADIBOT_MIGRATION_FAILED)
        );
    }
}

fn creds_ada(owner: &str, number: &str) -> bool {
    path_jadibot(owner, number).join("creds.json").is_file()
}

fn pecah_scope(scope: &str) -> Option<(&str, &str)> {
    let sisa = scope.strip_prefix("main:jadibot:")?;
    let (owner, number) = sisa.split_once(':')?;
    (!owner.is_empty() && !number.is_empty() && !number.contains(':')).then_some((owner, number))
}

fn params_jadibot(
    settings_path: PathBuf,
    owner: &str,
    number: &str,
    shared_store: Arc<StoreContext>,
) -> crate::bot::ConnectionParams {
    siapkan_path_jadibot(owner, number);
    let dir = path_jadibot(owner, number);
    let scope = scope_jadibot(owner, number);
    let scope_logout = scope.clone();
    crate::bot::ConnectionParams {
        creds_path: dir.join("creds.json"),
        settings_path,
        store_path: dir.join("session.db"),
        bot_id: number.to_string(),
        session_scope: scope,
        purge_turso: false,
        shared_store: Some(shared_store),
        mirror_turso: false,
        signal_cache_max_entries: Some(env_usize("JADIBOT_SIGNAL_CACHE_MAX").unwrap_or(256)),
        tahan_logout_sebelum_siap: true,
        on_trusted_logout: Some(Arc::new(move || {
            let Some(m) = manager().map(Arc::clone) else {
                return;
            };
            let scope = scope_logout.clone();
            spawn_latar(async move {
                if let Err(e) = m.cleanup_session_setelah_logout(&scope).await {
                    tracing::warn!(
                        error = %e,
                        scope,
                        "{}",
                        i18n::log_text(i18n_log::JADIBOT_CLEANUP_FAILED)
                    );
                }
            });
        })),
    }
}

fn env_usize(key: &str) -> Option<usize> {
    oktz_core::env::Env::get(key)?.trim().parse().ok()
}

impl JadibotManager {
    pub fn baru(ctx: Arc<StoreContext>, turso: Option<TursoStore>) -> Self {
        let settings = ctx.settings_entry();
        let limit_total = settings
            .get("jadibotLimits")
            .and_then(|l| l.get("total"))
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .or_else(|| env_usize("JADIBOT_MAX_TOTAL"))
            .unwrap_or(8);
        let limit_per_user = env_usize("JADIBOT_MAX_PER_USER").unwrap_or(2);
        Self {
            ctx,
            turso,
            limit_total: AtomicUsize::new(limit_total),
            limit_per_user,
            state: Arc::new(Mutex::new(State::default())),
            tulis: Arc::new(Mutex::new(())),
        }
    }

    #[cfg(test)]
    fn simpan_entri(&self, owner: &str, number: &str, scope: &str) {
        simpan_entri(&self.ctx, &self.tulis, owner, number, scope);
    }

    fn hapus_entri(&self, scope: &str) -> bool {
        hapus_entri(&self.ctx, &self.tulis, scope)
    }
}

/// Entri `jadibotSessions` milik `scope`? Cocok lewat field `scope`, atau
/// owner+number turunan scope untuk entri lama/tanpa scope (read relasional
/// lama membuang scope; tanpa ini entri tidak pernah terhapus saat stop).
fn entri_sesi_sama(e: &Value, scope: &str) -> bool {
    if e.get("scope").and_then(Value::as_str) == Some(scope) {
        return true;
    }
    let Some((owner, number)) = pecah_scope(scope) else {
        return false;
    };
    let sama = |kunci: &str, target: &str| {
        let ada = e
            .get(kunci)
            .and_then(Value::as_str)
            .map(crate::pipeline::normalisasi_nomor)
            .unwrap_or_default();
        !ada.is_empty() && ada == crate::pipeline::normalisasi_nomor(target)
    };
    sama("owner", owner) && sama("number", number)
}

fn simpan_entri(ctx: &StoreContext, tulis: &Mutex<()>, owner: &str, number: &str, scope: &str) {
    let _g = tulis.lock().unwrap_or_else(|e| e.into_inner());
    let sekarang = crate::bot::now_ms();
    let mut arr = ctx
        .settings_entry()
        .get("jadibotSessions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    arr.retain(|e| !entri_sesi_sama(e, scope));
    arr.push(json!({
        "owner": owner,
        "number": number,
        "scope": scope,
        "startedAt": sekarang,
    }));
    if let Err(e) = ctx.apply(
        &[oktz_plugin_api::Mutation::SetSetting {
            key: "jadibotSessions".into(),
            value: Value::Array(arr),
        }],
        sekarang,
    ) {
        tracing::warn!(
            error = %e,
            scope,
            "{}",
            i18n::log_text(i18n_log::JADIBOT_SAVE_SESSION_FAILED)
        );
    }
}

fn hapus_entri(ctx: &StoreContext, tulis: &Mutex<()>, scope: &str) -> bool {
    let _g = tulis.lock().unwrap_or_else(|e| e.into_inner());
    let settings = ctx.settings_entry();
    let Some(arr) = settings.get("jadibotSessions").and_then(Value::as_array) else {
        return false;
    };
    let baru: Vec<Value> = arr
        .iter()
        .filter(|e| !entri_sesi_sama(e, scope))
        .cloned()
        .collect();
    if baru.len() == arr.len() {
        return false;
    }
    if let Err(e) = ctx.apply(
        &[oktz_plugin_api::Mutation::SetSetting {
            key: "jadibotSessions".into(),
            value: Value::Array(baru),
        }],
        crate::bot::now_ms(),
    ) {
        tracing::warn!(
            error = %e,
            scope,
            "{}",
            i18n::log_text(i18n_log::JADIBOT_DELETE_SESSION_FAILED)
        );
        return false;
    }
    true
}

impl JadibotManager {
    pub fn set_limit_total(&self, n: usize) {
        self.limit_total.store(n, Ordering::Relaxed);
    }

    pub fn limit_total(&self) -> usize {
        self.limit_total.load(Ordering::Relaxed)
    }

    pub fn reserve(&self, owner: &str, number: &str) -> Result<(), Penolakan> {
        self.reserve_generation(owner, number).map(|_| ())
    }

    fn reserve_restore(&self, owner: &str, number: &str) -> Option<u64> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let scope = scope_jadibot(owner, number);
        let key = format!("{owner}:{number}");
        if st.aktif.contains_key(&scope)
            || st.pairing.contains_key(&key)
            || st.reservasi.contains_key(&key)
            || st.kunci_nomor.contains_key(number)
            || st.aktif.values().any(|s| s.number == number)
        {
            return None;
        }
        let generation = st.generation + 1;
        st.generation = generation;
        st.reservasi.insert(key, (Instant::now(), generation));
        st.kunci_nomor
            .insert(number.to_string(), (Instant::now(), generation));
        Some(generation)
    }

    pub async fn pulihkan_semua(self: &Arc<Self>) {
        let entries: Vec<(String, String, String)> = self
            .ctx
            .settings_entry()
            .get("jadibotSessions")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| {
                        Some((
                            e.get("owner")?.as_str()?.to_string(),
                            e.get("number")?.as_str()?.to_string(),
                            e.get("scope")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .unwrap_or_default(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();

        for (owner, number, scope) in entries {
            let scope = if scope.is_empty() {
                scope_jadibot(&owner, &number)
            } else {
                scope
            };
            {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if st.aktif.contains_key(&scope)
                    || st.pairing.contains_key(&format!("{owner}:{number}"))
                    || st.reservasi.contains_key(&format!("{owner}:{number}"))
                {
                    continue;
                }
            }
            siapkan_path_jadibot(&owner, &number);
            if !creds_ada(&owner, &number) {
                if path_jadibot_lama(&owner, &number)
                    .join("creds.json")
                    .is_file()
                {
                    tracing::warn!(
                        owner,
                        number,
                        "{}",
                        i18n::log_text(i18n_log::JADIBOT_MIGRATION_FAILED_ENTRY)
                    );
                    continue;
                }
                tracing::warn!(
                    owner,
                    number,
                    "{}",
                    i18n::log_text(i18n_log::JADIBOT_NO_CREDS)
                );
                let dir = path_jadibot(&owner, &number);
                let _ = std::fs::remove_dir_all(&dir);
                self.hapus_entri(&scope);
                continue;
            }
            if let Err(e) = self.pulihkan_satu(&owner, &number).await {
                tracing::warn!(
                    error = %e,
                    owner,
                    number,
                    "{}",
                    i18n::log_text(i18n_log::JADIBOT_RESTORE_FAILED)
                );
            }
        }
    }

    async fn pulihkan_satu(&self, owner: &str, number: &str) -> anyhow::Result<()> {
        let Some(generation) = self.reserve_restore(owner, number) else {
            anyhow::bail!("scope jadibot sedang aktif atau pairing");
        };
        let hasil = self
            .pulihkan_dengan_generation(owner, number, generation)
            .await;
        if hasil.is_err() {
            self.lepas_reservation(owner, number, generation);
        }
        hasil
    }

    async fn pulihkan_dengan_generation(
        &self,
        owner: &str,
        number: &str,
        generation: u64,
    ) -> anyhow::Result<()> {
        use anyhow::Context as _;
        let params = params_jadibot(self.ctx.path.clone(), owner, number, Arc::clone(&self.ctx));
        let creds_path = params
            .creds_path
            .to_str()
            .context("path creds jadibot tidak utf8")?
            .to_string();
        let store_path = params
            .store_path
            .to_str()
            .context("path db jadibot tidak utf8")?
            .to_string();
        let store = crate::bot::prepare_store(&creds_path, &store_path).await?;
        let (siap_tx, siap_rx) = tokio::sync::oneshot::channel();
        let siap_tx = Arc::new(Mutex::new(Some(siap_tx)));
        let (handle, ops) = crate::bot::connect_device_with_params(&params, store, move |_| {
            let siap_tx = Arc::clone(&siap_tx);
            async move {
                if let Some(tx) = siap_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let _ = tx.send(());
                }
            }
        })
        .await
        .context("buka koneksi jadibot")?;

        let mut siap_rx = siap_rx;
        let siap = matches!(
            tokio::time::timeout(Duration::from_secs(60), &mut siap_rx).await,
            Ok(Ok(()))
        );
        if !siap {
            tutup_sesi(
                owner,
                number,
                Some(handle.client()),
                Some(handle),
                Some(ops),
                false,
            )
            .await;
            anyhow::bail!(i18n::log_text(i18n_log::JADIBOT_NOT_READY));
        }

        let scope = params.session_scope.clone();
        let mut handle = Some(handle);
        let mut ops = Some(ops);
        let now = Instant::now();
        let inserted = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let key = format!("{owner}:{number}");
            let milik = st
                .reservasi
                .get(&key)
                .is_some_and(|(_, g)| *g == generation);
            if milik {
                st.reservasi.remove(&key);
                st.kunci_nomor.remove(number);
                st.aktif.insert(
                    scope.clone(),
                    Sesi {
                        owner: owner.to_string(),
                        number: number.to_string(),
                        started: now,
                        last_activity: now,
                        generation,
                        handle: handle.take(),
                        client: None,
                        ops: ops.take(),
                    },
                );
            }
            milik
        };
        if !inserted {
            tutup_sesi(owner, number, None, handle, ops, false).await;
            anyhow::bail!(i18n::log_text(i18n_log::JADIBOT_RESTORE_GONE));
        }
        simpan_entri(&self.ctx, &self.tulis, owner, number, &scope);
        Ok(())
    }

    fn reserve_generation(&self, owner: &str, number: &str) -> Result<u64, Penolakan> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        st.reservasi
            .retain(|_, (mulai, _)| now.duration_since(*mulai) < RESERVATION_TTL);
        st.kunci_nomor
            .retain(|_, (mulai, _)| now.duration_since(*mulai) < RESERVATION_TTL);
        if st.kunci_nomor.contains_key(number) || st.aktif.values().any(|s| s.number == number) {
            return Err(Penolakan::NomorBentrok);
        }
        if st.pairing.contains_key(&format!("{owner}:{number}")) {
            return Err(Penolakan::NomorBentrok);
        }

        let mut runtime: HashSet<String> = st.aktif.keys().cloned().collect();
        for k in st.reservasi.keys() {
            if let Some((o, n)) = k.split_once(':') {
                runtime.insert(scope_jadibot(o, n));
            }
        }
        let mut milik: HashSet<String> = st
            .aktif
            .iter()
            .filter(|(_, s)| s.owner == owner)
            .map(|(scope, _)| scope.clone())
            .collect();
        for k in st.reservasi.keys() {
            if let Some((o, n)) = k.split_once(':')
                && o == owner
            {
                milik.insert(scope_jadibot(o, n));
            }
        }

        let mut total = runtime.len();
        if let Some(arr) = self
            .ctx
            .settings_entry()
            .get("jadibotSessions")
            .and_then(Value::as_array)
        {
            for e in arr {
                let Some(o) = e.get("owner").and_then(Value::as_str) else {
                    continue;
                };
                let Some(n) = e.get("number").and_then(Value::as_str) else {
                    continue;
                };
                let scope = e
                    .get("scope")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| scope_jadibot(o, n));
                if !runtime.insert(scope.clone()) {
                    continue;
                }
                total += 1;
                if o == owner {
                    milik.insert(scope);
                }
            }
        }

        if milik.len() >= self.limit_per_user {
            return Err(Penolakan::LimitPerUser);
        }
        if milik.is_empty() && total >= self.limit_total() {
            return Err(Penolakan::LimitGlobal);
        }
        let generation = st.generation + 1;
        st.generation = generation;
        st.reservasi
            .insert(format!("{owner}:{number}"), (now, generation));
        st.kunci_nomor.insert(number.to_string(), (now, generation));
        Ok(generation)
    }

    fn lepas_reservation(&self, owner: &str, number: &str, generation: u64) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        lepas_generation(&mut st, owner, number, generation);
    }

    pub fn start(
        &self,
        owner: &str,
        number: &str,
        code: &str,
        notif: Notif,
    ) -> Result<String, Penolakan> {
        if !crate::bot::konfig_siap() {
            return Err(Penolakan::BelumSiap);
        }
        let generation = self.reserve_generation(owner, number)?;
        let params = params_jadibot(self.ctx.path.clone(), owner, number, Arc::clone(&self.ctx));
        let (rx, handle) = match crate::bridge::blokir(crate::pairing_run::pair_code_session(
            &params, number, code,
        )) {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                self.lepas_reservation(owner, number, generation);
                let detail = e.to_string();
                tracing::warn!(
                    error = %detail,
                    number,
                    "{}",
                    i18n::log_text(i18n_log::JADIBOT_START_FAILED)
                );
                return Err(Penolakan::GagalPairing(detail));
            }
            Err(e) => {
                self.lepas_reservation(owner, number, generation);
                let detail = e.to_string();
                tracing::warn!(
                    error = %detail,
                    "{}",
                    i18n::log_text(i18n_log::JADIBOT_NO_TOKIO)
                );
                return Err(Penolakan::GagalPairing(detail));
            }
        };

        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(crate::pairing_run::PairEvent::Code { code, .. }) => {
                let inti = Inti {
                    ctx: Arc::clone(&self.ctx),
                    state: Arc::clone(&self.state),
                    tulis: Arc::clone(&self.tulis),
                    turso: self.turso.clone(),
                };
                let owner = owner.to_string();
                let number = number.to_string();
                let cancel = Arc::new(AtomicBool::new(false));
                let key = format!("{owner}:{number}");
                let h = tokio::spawn(proses_pairing(
                    inti,
                    owner,
                    number,
                    rx,
                    Some(handle),
                    KODE_TTL,
                    generation,
                    Arc::clone(&cancel),
                    notif.clone(),
                ));
                if !h.is_finished() {
                    self.state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .pairing
                        .insert(
                            key,
                            Pairing {
                                generation,
                                cancelled: cancel,
                                handle: h,
                            },
                        );
                }
                Ok(code)
            }
            Ok(crate::pairing_run::PairEvent::Failed(detail)) => {
                let _ = crate::bridge::blokir(crate::pairing_run::tutup_handle_terbatas(handle));
                self.lepas_reservation(owner, number, generation);
                let _ = std::fs::remove_dir_all(path_jadibot(owner, number));
                tracing::warn!(
                    detail,
                    number,
                    "{}",
                    i18n::log_text(i18n_log::JADIBOT_WA_REJECTED)
                );
                Err(Penolakan::GagalPairing(detail))
            }
            Ok(crate::pairing_run::PairEvent::Paired { .. }) => {
                let _ = crate::bridge::blokir(crate::pairing_run::tutup_handle_terbatas(handle));
                self.lepas_reservation(owner, number, generation);
                let _ = std::fs::remove_dir_all(path_jadibot(owner, number));
                Err(Penolakan::GagalPairing(
                    i18n::log_text(i18n_log::JADIBOT_ALREADY_CONNECTED).to_string(),
                ))
            }
            Err(e) => {
                let _ = crate::bridge::blokir(crate::pairing_run::tutup_handle_terbatas(handle));
                self.lepas_reservation(owner, number, generation);
                let _ = std::fs::remove_dir_all(path_jadibot(owner, number));
                tracing::warn!(
                    error = %e,
                    number,
                    "{}",
                    i18n::log_text(i18n_log::JADIBOT_CODE_NOT_ISSUED)
                );
                Err(Penolakan::GagalPairing(e.to_string()))
            }
        }
    }

    pub async fn cancel(&self, owner: &str, number: &str) -> anyhow::Result<bool> {
        self.cleanup_session(&scope_jadibot(owner, number)).await
    }

    pub async fn cleanup_session(&self, scope: &str) -> anyhow::Result<bool> {
        self.cleanup_session_inner(scope, true).await
    }

    pub async fn cleanup_session_setelah_logout(&self, scope: &str) -> anyhow::Result<bool> {
        self.cleanup_session_inner(scope, false).await
    }

    async fn cleanup_session_inner(&self, scope: &str, logout: bool) -> anyhow::Result<bool> {
        let (owner, number) = pecah_scope(scope)
            .ok_or_else(|| anyhow::anyhow!("scope jadibot tidak valid: {scope}"))?;
        let key = format!("{owner}:{number}");
        let mut ada = false;

        let (sesi, pairing, ada_reservasi) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let sesi = st.aktif.remove(scope);
            let pairing = st.pairing.remove(&key);
            let mut generations: Vec<u64> = Vec::new();
            if let Some(s) = &sesi {
                generations.push(s.generation);
            }
            if let Some(p) = &pairing {
                p.cancelled.store(true, Ordering::Release);
                generations.push(p.generation);
            }
            if generations.is_empty()
                && let Some((_, g)) = st.reservasi.get(&key)
            {
                generations.push(*g);
            }
            let ada_reservasi = if let Some((_, g)) = st.reservasi.get(&key).copied()
                && generations.contains(&g)
            {
                st.reservasi.remove(&key);
                true
            } else {
                false
            };
            if let Some((_, g)) = st.kunci_nomor.get(number).copied()
                && generations.contains(&g)
            {
                st.kunci_nomor.remove(number);
            }
            (sesi, pairing, ada_reservasi)
        };
        if let Some(pairing) = pairing {
            let _ = tokio::time::timeout(Duration::from_secs(2), pairing.handle).await;
        }
        ada |= ada_reservasi || sesi.is_some();
        if let Some(sesi) = sesi {
            tutup_sesi(owner, number, sesi.client, sesi.handle, sesi.ops, logout).await;
        }
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.aktif.capacity() > 16 && st.aktif.len() * 4 < st.aktif.capacity() {
                st.aktif.shrink_to_fit();
            }
            if st.reservasi.capacity() > 16 && st.reservasi.len() * 4 < st.reservasi.capacity() {
                st.reservasi.shrink_to_fit();
            }
            if st.kunci_nomor.capacity() > 16
                && st.kunci_nomor.len() * 4 < st.kunci_nomor.capacity()
            {
                st.kunci_nomor.shrink_to_fit();
            }
            if st.pairing.capacity() > 16 && st.pairing.len() * 4 < st.pairing.capacity() {
                st.pairing.shrink_to_fit();
            }
        }

        let dir = path_jadibot(owner, number);
        ada |= dir.exists();
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    path = %dir.display(),
                    "{}",
                    i18n::log_text(i18n_log::JADIBOT_RMDIR_FAILED)
                )
            }
        }

        if let Some(turso) = &self.turso {
            match turso.connect().await {
                Ok(conn) => match turso.delete_session_state(&conn, scope).await {
                    Ok(dihapus) => ada |= dihapus,
                    Err(e) => tracing::warn!(
                        error = %e,
                        scope,
                        "{}",
                        i18n::log_text(i18n_log::JADIBOT_TURSO_DELETE_FAILED)
                    ),
                },
                Err(e) => tracing::warn!(
                    error = %e,
                    scope,
                    "{}",
                    i18n::log_text(i18n_log::JADIBOT_TURSO_CONN_FAILED)
                ),
            }
        }

        ada |= self.hapus_entri(scope);
        Ok(ada)
    }

    pub async fn cleanup_expired(&self, ids: &[String]) -> anyhow::Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut scopes: Vec<String> = Vec::new();
        {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            for id in ids {
                let prefiks = format!("{id}:");
                for (scope, sesi) in &st.aktif {
                    if sesi.owner == *id && !scopes.contains(scope) {
                        scopes.push(scope.clone());
                    }
                }
                for k in st.reservasi.keys() {
                    let Some(number) = k.strip_prefix(&prefiks) else {
                        continue;
                    };
                    let scope = scope_jadibot(id, number);
                    if !scopes.contains(&scope) {
                        scopes.push(scope);
                    }
                }
            }
        }
        if let Some(arr) = self
            .ctx
            .settings_entry()
            .get("jadibotSessions")
            .and_then(Value::as_array)
        {
            for e in arr {
                let Some(owner) = e.get("owner").and_then(Value::as_str) else {
                    continue;
                };
                if !ids.iter().any(|id| id == owner) {
                    continue;
                }
                let Some(number) = e.get("number").and_then(Value::as_str) else {
                    continue;
                };
                let scope = e
                    .get("scope")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| scope_jadibot(owner, number));
                if !scopes.contains(&scope) {
                    scopes.push(scope);
                }
            }
        }
        let mut n = 0;
        for scope in scopes {
            match self.cleanup_session(&scope).await {
                Ok(true) => n += 1,
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        scope,
                        "{}",
                        i18n::log_text(i18n_log::JADIBOT_CLEANUP_EXPIRED_FAILED)
                    )
                }
            }
        }
        Ok(n)
    }

    pub fn sentuh(&self, bot_jid: &str) {
        let number = bot_jid.split('@').next().unwrap_or(bot_jid);
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        for sesi in st.aktif.values_mut() {
            if sesi.number == number {
                sesi.last_activity = now;
            }
        }
    }

    fn korban_tertua(&self) -> Option<String> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.aktif
            .iter()
            .min_by_key(|(_, s)| s.last_activity)
            .map(|(scope, _)| scope.clone())
    }

    pub async fn jaga_memori(&self) {
        self.jaga_memori_dengan_batas(env_usize("JADIBOT_MEM_GUARD_MB").unwrap_or(350))
            .await;
    }

    async fn jaga_memori_dengan_batas(&self, batas_mb: usize) {
        if batas_mb == 0 {
            return;
        }
        let batas_kb = batas_mb as u64 * 1024;
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                st.reservasi
                    .retain(|_, (mulai, _)| now.duration_since(*mulai) < RESERVATION_TTL);
                st.kunci_nomor
                    .retain(|_, (mulai, _)| now.duration_since(*mulai) < RESERVATION_TTL);
            }
            if crate::rss::current_kb() <= batas_kb {
                continue;
            }
            let Some(scope) = self.korban_tertua() else {
                continue;
            };
            tracing::warn!(
                scope,
                batas_mb,
                "{}",
                i18n::log_text(i18n_log::JADIBOT_MEM_GUARD)
            );
            if let Err(e) = self.cleanup_session(&scope).await {
                tracing::warn!(
                    error = %e,
                    scope,
                    "{}",
                    i18n::log_text(i18n_log::JADIBOT_CLEANUP_FAILED_SCOPE)
                );
            }
        }
    }

    pub fn info(&self, owner: Option<&str>) -> Vec<InfoJadibot> {
        let cocok = |o: &str| owner.is_none_or(|cari| cari == o);
        let mut out: Vec<InfoJadibot> = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.aktif
                .iter()
                .filter(|(_, s)| cocok(&s.owner))
                .map(|(scope, s)| InfoJadibot {
                    owner: s.owner.clone(),
                    number: s.number.clone(),
                    scope: scope.clone(),
                    online: s.handle.is_some(),
                    uptime_secs: s.started.elapsed().as_secs(),
                })
                .collect()
        };
        if let Some(arr) = self
            .ctx
            .settings_entry()
            .get("jadibotSessions")
            .and_then(Value::as_array)
        {
            for e in arr {
                let Some(owner_e) = e.get("owner").and_then(Value::as_str) else {
                    continue;
                };
                let Some(number) = e.get("number").and_then(Value::as_str) else {
                    continue;
                };
                let scope = e
                    .get("scope")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| scope_jadibot(owner_e, number));
                if !cocok(owner_e) || out.iter().any(|i| i.scope == scope) {
                    continue;
                }
                out.push(InfoJadibot {
                    owner: owner_e.to_string(),
                    number: number.to_string(),
                    scope,
                    online: false,
                    uptime_secs: 0,
                });
            }
        }
        out.sort_by(|a, b| a.number.cmp(&b.number));
        out
    }
}

fn pairing_aktif(inti: &Inti, owner: &str, number: &str, generation: u64) -> bool {
    let st = inti.state.lock().unwrap_or_else(|e| e.into_inner());
    st.pairing
        .get(&format!("{owner}:{number}"))
        .is_some_and(|p| p.generation == generation && !p.cancelled.load(Ordering::Acquire))
}

fn generation_milik(st: &State, owner: &str, number: &str, generation: u64) -> bool {
    let key = format!("{owner}:{number}");
    st.reservasi
        .get(&key)
        .is_some_and(|(_, g)| *g == generation)
        || st
            .kunci_nomor
            .get(number)
            .is_some_and(|(_, g)| *g == generation)
        || st
            .pairing
            .get(&key)
            .is_some_and(|p| p.generation == generation)
}

fn lepas_generation(st: &mut State, owner: &str, number: &str, generation: u64) {
    let key = format!("{owner}:{number}");
    if st
        .reservasi
        .get(&key)
        .is_some_and(|(_, g)| *g == generation)
    {
        st.reservasi.remove(&key);
    }
    if st
        .kunci_nomor
        .get(number)
        .is_some_and(|(_, g)| *g == generation)
    {
        st.kunci_nomor.remove(number);
    }
    if st
        .pairing
        .get(&key)
        .is_some_and(|p| p.generation == generation)
    {
        st.pairing.remove(&key);
    }
}

#[allow(clippy::too_many_arguments)]
async fn proses_pairing(
    inti: Inti,
    owner: String,
    number: String,
    rx: std::sync::mpsc::Receiver<crate::pairing_run::PairEvent>,
    mut handle: Option<BotHandle>,
    batas: Duration,
    generation: u64,
    cancel: Arc<AtomicBool>,
    notif: Notif,
) {
    use std::sync::mpsc::TryRecvError;
    let deadline = tokio::time::Instant::now() + batas;
    loop {
        if cancel.load(Ordering::Acquire) {
            gagal_pairing(
                &inti,
                &owner,
                &number,
                handle.take(),
                generation,
                &i18n::log_text(i18n_log::JADIBOT_CANCELLED),
                &notif,
            )
            .await;
            return;
        }
        match rx.try_recv() {
            Ok(crate::pairing_run::PairEvent::Code { .. }) => {}
            Ok(crate::pairing_run::PairEvent::Paired { .. }) => {
                if let Err(e) = selesaikan_pairing(
                    &inti,
                    &owner,
                    &number,
                    handle.take(),
                    generation,
                    &cancel,
                    &notif,
                )
                .await
                {
                    tracing::warn!(error = %e, owner, number, "{}", i18n::log_text(i18n_log::JADIBOT_CONN_OPEN_FAILED));
                    gagal_pairing(
                        &inti,
                        &owner,
                        &number,
                        handle.take(),
                        generation,
                        &i18n::log_text(i18n_log::JADIBOT_FAILED),
                        &notif,
                    )
                    .await;
                }
                return;
            }
            Ok(crate::pairing_run::PairEvent::Failed(e)) => {
                tracing::warn!(error = %e, owner, number, "{}", i18n::log_text(i18n_log::JADIBOT_WA_REJECTED));
                let alasan = i18n::log_fill(i18n_log::JADIBOT_FAILED_DETAIL, &[("error", &e)]);
                gagal_pairing(
                    &inti,
                    &owner,
                    &number,
                    handle.take(),
                    generation,
                    &alasan,
                    &notif,
                )
                .await;
                return;
            }
            Err(TryRecvError::Disconnected) => {
                gagal_pairing(
                    &inti,
                    &owner,
                    &number,
                    handle.take(),
                    generation,
                    &i18n::log_text(i18n_log::JADIBOT_FAILED),
                    &notif,
                )
                .await;
                return;
            }
            Err(TryRecvError::Empty) => {}
        }
        if tokio::time::Instant::now() >= deadline {
            tracing::info!(
                owner,
                number,
                "{}",
                i18n::log_text(i18n_log::JADIBOT_PAIRING_EXPIRED)
            );
            gagal_pairing(
                &inti,
                &owner,
                &number,
                handle.take(),
                generation,
                &i18n::log_text(i18n_log::JADIBOT_CODE_EXPIRED),
                &notif,
            )
            .await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn selesaikan_pairing(
    inti: &Inti,
    owner: &str,
    number: &str,
    handle: Option<BotHandle>,
    generation: u64,
    cancel: &AtomicBool,
    notif: &Notif,
) -> anyhow::Result<()> {
    use anyhow::Context;

    if let Some(h) = handle {
        crate::pairing_run::tutup_handle_terbatas(h).await;
    }
    if !pairing_aktif(inti, owner, number, generation) {
        return Ok(());
    }
    let params = params_jadibot(inti.ctx.path.clone(), owner, number, Arc::clone(&inti.ctx));

    let siap = async {
        let store_path = params
            .store_path
            .to_str()
            .with_context(|| {
                format!(
                    "path db jadibot tidak utf8: {}",
                    params.store_path.display()
                )
            })?
            .to_string();
        let creds_path = params
            .creds_path
            .to_str()
            .with_context(|| {
                format!(
                    "path creds jadibot tidak utf8: {}",
                    params.creds_path.display()
                )
            })?
            .to_string();

        let export_store = whatsapp_rust::store::SqliteStore::open(&store_path).await?;
        crate::pairing_run::ekspor_creds_ke(&params, &export_store).await;
        drop(export_store);

        let store = crate::bot::prepare_store(&creds_path, &store_path).await?;
        let (siap_tx, siap_rx) = tokio::sync::oneshot::channel();
        let siap_tx = Arc::new(Mutex::new(Some(siap_tx)));
        let (handle, ops) =
            crate::bot::connect_device_with_params(&params, store, move |_client| {
                let siap_tx = Arc::clone(&siap_tx);
                async move {
                    let tx = siap_tx.lock().unwrap_or_else(|e| e.into_inner()).take();
                    if let Some(tx) = tx {
                        let _ = tx.send(());
                    }
                }
            })
            .await
            .context("buka koneksi jadibot")?;
        Ok::<_, anyhow::Error>((handle, ops, siap_rx))
    }
    .await;

    let (handle, ops, siap_rx) = match siap {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, owner, number, "{}", i18n::log_text(i18n_log::JADIBOT_PREP_FAILED));
            inti.gagal_koneksi(owner, number, generation, None, None, None, notif)
                .await;
            return Ok(());
        }
    };
    if cancel.load(Ordering::Acquire) {
        inti.teardown_koneksi(
            owner,
            number,
            generation,
            Some(handle.client()),
            Some(handle),
            Some(ops),
        )
        .await;
        return Ok(());
    }
    let deadline = tokio::time::Instant::now() + KONEKSI_TTL;
    let mut siap = false;
    let mut dibatalkan = false;
    let mut siap_rx = siap_rx;
    loop {
        if cancel.load(Ordering::Acquire) {
            dibatalkan = true;
            break;
        }
        match tokio::time::timeout(Duration::from_millis(200), &mut siap_rx).await {
            Ok(Ok(())) => {
                siap = true;
                break;
            }
            Ok(Err(_)) => break,
            Err(_) => {}
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
    }
    if dibatalkan {
        inti.teardown_koneksi(
            owner,
            number,
            generation,
            Some(handle.client()),
            Some(handle),
            Some(ops),
        )
        .await;
        return Ok(());
    }
    if !siap {
        tracing::warn!(
            owner,
            number,
            "{}",
            i18n::log_text(i18n_log::JADIBOT_TIMEOUT)
        );
        inti.gagal_koneksi(
            owner,
            number,
            generation,
            Some(handle.client()),
            Some(handle),
            Some(ops),
            notif,
        )
        .await;
        return Ok(());
    }
    let client = handle.client();
    let scope = params.session_scope;
    let mut handle = Some(handle);
    let mut client = Some(client);
    let mut ops = Some(ops);
    let now = Instant::now();
    let mut lanjut = false;
    {
        let mut st = inti.state.lock().unwrap_or_else(|e| e.into_inner());
        let key = format!("{owner}:{number}");
        if st
            .pairing
            .get(&key)
            .is_some_and(|p| p.generation == generation && !p.cancelled.load(Ordering::Acquire))
        {
            lepas_generation(&mut st, owner, number, generation);
            st.aktif.insert(
                scope.clone(),
                Sesi {
                    owner: owner.to_string(),
                    number: number.to_string(),
                    started: now,
                    last_activity: now,
                    generation,
                    handle: handle.take(),
                    client: client.take(),
                    ops: ops.take(),
                },
            );
            lanjut = true;
        }
    }
    if !lanjut {
        inti.teardown_koneksi(owner, number, generation, client, handle, ops)
            .await;
        return Ok(());
    }
    simpan_entri(&inti.ctx, &inti.tulis, owner, number, &scope);
    let masih_aktif = {
        let st = inti.state.lock().unwrap_or_else(|e| e.into_inner());
        st.aktif
            .get(&scope)
            .is_some_and(|s| s.generation == generation)
    };
    if !masih_aktif {
        hapus_entri(&inti.ctx, &inti.tulis, &scope);
    }
    Ok(())
}

fn catat_logout(owner: &str, number: &str, report: whatsapp_rust::prelude::LogoutReport) {
    match report.deregistration {
        whatsapp_rust::prelude::DeregistrationOutcome::Confirmed => {}
        whatsapp_rust::prelude::DeregistrationOutcome::Failed { source } => {
            tracing::warn!(owner, number, error = %source, "{}", i18n::log_text(i18n_log::JADIBOT_DEREG_FAILED))
        }
        lain => {
            tracing::warn!(owner, number, outcome = ?lain, "{}", i18n::log_text(i18n_log::JADIBOT_LOGOUT_UNCONFIRMED))
        }
    }
}

async fn kirim_notif(notif: &Notif, teks: String) {
    let pengirim = Arc::clone(&notif.pengirim);
    let chat = notif.chat.clone();
    let hasil = tokio::task::spawn_blocking(move || pengirim.kirim(&chat, &teks))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    if let Err(e) = hasil {
        tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::JADIBOT_NOTIF_FAILED));
    }
}

async fn gagal_pairing(
    inti: &Inti,
    owner: &str,
    number: &str,
    handle: Option<BotHandle>,
    generation: u64,
    alasan: &str,
    notif: &Notif,
) {
    if let Some(h) = handle {
        crate::pairing_run::tutup_handle_terbatas(h).await;
    }
    let dibatalkan = {
        let mut st = inti.state.lock().unwrap_or_else(|e| e.into_inner());
        let key = format!("{owner}:{number}");
        let aktif = st
            .pairing
            .get(&key)
            .is_some_and(|p| p.generation == generation && !p.cancelled.load(Ordering::Acquire));
        lepas_generation(&mut st, owner, number, generation);
        !aktif
    };
    if dibatalkan {
        return;
    }
    let dir = path_jadibot(owner, number);
    if let Err(e) = std::fs::remove_dir_all(&dir)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(error = %e, path = %dir.display(), "{}", i18n::log_text(i18n_log::JADIBOT_CLEANUP_PAIRING_FAILED));
    }
    kirim_notif(
        notif,
        i18n::log_fill(
            i18n_log::JADIBOT_NOTIF_UI,
            &[("owner", owner), ("number", number), ("alasan", alasan)],
        ),
    )
    .await;
}

#[derive(Debug)]
struct SockNotifier(Arc<dyn oktz_plugin_api::Sock>);

impl Notifier for SockNotifier {
    fn kirim(&self, chat: &str, teks: &str) -> Result<(), String> {
        self.0.kirim_ke(chat, teks).map_err(|e| e.to_string())
    }
}

pub struct JadibotApi {
    manager: Arc<JadibotManager>,
}

impl std::fmt::Debug for JadibotApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JadibotApi")
    }
}

impl JadibotApi {
    pub fn baru(manager: Arc<JadibotManager>) -> Arc<dyn oktz_plugin_api::JadibotControl> {
        Arc::new(Self { manager })
    }
}

pub(crate) fn pesan_penolakan(p: Penolakan) -> String {
    match p {
        Penolakan::LimitGlobal => i18n::log_text(i18n_log::JADIBOT_LIMIT_GLOBAL).to_string(),
        Penolakan::LimitPerUser => i18n::log_text(i18n_log::JADIBOT_LIMIT_USER).to_string(),
        Penolakan::NomorBentrok => i18n::log_text(i18n_log::JADIBOT_NOMOR_BENTROK).to_string(),
        Penolakan::BukanPremium => i18n::log_text(i18n_log::JADIBOT_PREMIUM_ONLY).to_string(),
        Penolakan::BelumSiap => i18n::log_text(i18n_log::JADIBOT_NOT_READY_PAIR).to_string(),
        Penolakan::GagalPairing(detail) => {
            let lower = detail.to_lowercase();
            if lower.contains("rate-overlimit") || lower.contains("429") {
                i18n::log_text(i18n_log::JADIBOT_RATE_LIMIT).to_string()
            } else {
                i18n::log_fill(
                    i18n_log::JADIBOT_START_FAILED_DETAIL,
                    &[("detail", &detail)],
                )
            }
        }
    }
}

impl oktz_plugin_api::JadibotControl for JadibotApi {
    fn jadibot_start(
        &self,
        owner: &str,
        number: &str,
        code: &str,
        chat: &str,
        sock: Arc<dyn oktz_plugin_api::Sock>,
    ) -> Result<String, String> {
        let notif = Notif {
            chat: chat.to_string(),
            pengirim: Arc::new(SockNotifier(sock)),
        };
        self.manager
            .start(owner, number, code, notif)
            .map_err(pesan_penolakan)
    }

    fn jadibot_cancel(&self, owner: &str, number: &str) -> Result<bool, String> {
        crate::bridge::blokir(self.manager.cancel(owner, number))
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }

    fn jadibot_info(&self, owner: Option<&str>) -> Vec<oktz_plugin_api::InfoJadibot> {
        self.manager
            .info(owner)
            .into_iter()
            .map(|i| oktz_plugin_api::InfoJadibot {
                owner: i.owner,
                number: i.number,
                scope: i.scope,
                online: i.online,
                uptime_secs: i.uptime_secs,
            })
            .collect()
    }

    fn jadibot_set_limit(&self, n: usize) -> Result<(), String> {
        self.manager.set_limit_total(n);
        Ok(())
    }

    fn jadibot_stop(&self, scope: &str) -> Result<(), String> {
        match crate::bridge::blokir(self.manager.cleanup_session(scope)) {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(e.to_string()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn jadibot_scopes(&self, owner: &str) -> Vec<String> {
        self.manager
            .info(Some(owner))
            .into_iter()
            .map(|i| i.scope)
            .collect()
    }

    fn jadibot_limit(&self) -> usize {
        self.manager.limit_total()
    }
}

static MANAGER: OnceLock<Arc<JadibotManager>> = OnceLock::new();

pub fn pasang_manager(m: Arc<JadibotManager>) {
    if let Ok(h) = tokio::runtime::Handle::try_current() {
        let _ = RUNTIME.set(h);
    }
    let _ = MANAGER.set(m);
}

pub fn manager() -> Option<&'static Arc<JadibotManager>> {
    MANAGER.get()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_store::json_store::JsonStore;

    fn nomor_unik() -> (String, String) {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed) + std::process::id() as usize * 10;
        (format!("62{n}"), format!("63{n}"))
    }

    #[derive(Debug, Default)]
    struct NotifUji(Mutex<Vec<(String, String)>>);

    impl Notifier for NotifUji {
        fn kirim(&self, chat: &str, teks: &str) -> Result<(), String> {
            self.0.lock().unwrap().push((chat.into(), teks.into()));
            Ok(())
        }
    }

    fn notif_uji() -> (Notif, Arc<NotifUji>) {
        let u = Arc::new(NotifUji::default());
        (
            Notif {
                chat: "6281@s.whatsapp.net".into(),
                pengirim: u.clone(),
            },
            u,
        )
    }

    #[test]
    fn kode_berlaku_tiga_menit() {
        assert_eq!(KODE_TTL, Duration::from_secs(180));
        assert!(RESERVATION_TTL > KODE_TTL);
    }

    #[tokio::test]
    async fn kedaluwarsa_mengirim_notif_dan_bersih() {
        let m = Arc::new(manager_dengan_limit(8));
        let (owner, number) = nomor_unik();
        let dir = path_jadibot(&owner, &number);
        std::fs::create_dir_all(&dir).unwrap();
        let (notif, uji) = notif_uji();
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            st.reservasi
                .insert(format!("{owner}:{number}"), (Instant::now(), 5));
            st.kunci_nomor.insert(number.clone(), (Instant::now(), 5));
            st.pairing.insert(
                format!("{owner}:{number}"),
                Pairing {
                    generation: 5,
                    cancelled: Arc::new(AtomicBool::new(false)),
                    handle: tokio::spawn(async {}),
                },
            );
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let inti = Inti {
            ctx: m.ctx.clone(),
            state: m.state.clone(),
            tulis: m.tulis.clone(),
            turso: None,
        };
        tokio::time::timeout(
            Duration::from_secs(2),
            proses_pairing(
                inti,
                owner.clone(),
                number.clone(),
                rx,
                None,
                Duration::from_millis(20),
                5,
                Arc::new(AtomicBool::new(false)),
                notif,
            ),
        )
        .await
        .expect("pairing harus selesai");
        drop(tx);
        let terkirim = uji.0.lock().unwrap();
        assert_eq!(terkirim[0].0, "6281@s.whatsapp.net");
        assert!(terkirim[0].1.contains("kedaluwarsa"));
        assert!(!dir.exists());
    }

    #[tokio::test]
    async fn cleanup_pairing_tanpa_notif() {
        let m = manager_dengan_limit(8);
        let (_notif, uji) = notif_uji();
        let cancel = Arc::new(AtomicBool::new(false));
        let handle = {
            let cancel = Arc::clone(&cancel);
            tokio::spawn(async move {
                while !cancel.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
        };
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            st.reservasi.insert("6281:6282".into(), (Instant::now(), 7));
            st.kunci_nomor.insert("6282".into(), (Instant::now(), 7));
            st.pairing.insert(
                "6281:6282".into(),
                Pairing {
                    generation: 7,
                    cancelled: cancel,
                    handle,
                },
            );
        }
        assert!(m.cleanup_session("main:jadibot:6281:6282").await.unwrap());
        assert!(uji.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn failed_pairing_mengirim_notif() {
        let m = Arc::new(manager_dengan_limit(8));
        let (owner, number) = nomor_unik();
        let (notif, uji) = notif_uji();
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            st.reservasi
                .insert(format!("{owner}:{number}"), (Instant::now(), 5));
            st.kunci_nomor.insert(number.clone(), (Instant::now(), 5));
            st.pairing.insert(
                format!("{owner}:{number}"),
                Pairing {
                    generation: 5,
                    cancelled: Arc::new(AtomicBool::new(false)),
                    handle: tokio::spawn(async {}),
                },
            );
        }
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(crate::pairing_run::PairEvent::Code {
            code: "ABC".into(),
            timeout_secs: 300,
        })
        .unwrap();
        tx.send(crate::pairing_run::PairEvent::Failed("ditolak".into()))
            .unwrap();
        let inti = Inti {
            ctx: m.ctx.clone(),
            state: m.state.clone(),
            tulis: m.tulis.clone(),
            turso: None,
        };
        tokio::time::timeout(
            Duration::from_secs(2),
            proses_pairing(
                inti,
                owner.clone(),
                number.clone(),
                rx,
                None,
                KODE_TTL,
                5,
                Arc::new(AtomicBool::new(false)),
                notif,
            ),
        )
        .await
        .expect("pairing harus selesai");
        drop(tx);
        let terkirim = uji.0.lock().unwrap();
        assert_eq!(terkirim[0].0, "6281@s.whatsapp.net");
        assert!(terkirim[0].1.contains("pairing gagal"));
    }

    #[tokio::test]
    async fn gagal_koneksi_tidak_menghapus_state_generasi_lain() {
        let m = manager_dengan_limit(8);
        let (owner, number) = nomor_unik();
        let scope = scope_jadibot(&owner, &number);
        let dir = path_jadibot(&owner, &number);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("creds.json"), b"x").unwrap();
        m.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetSetting {
                    key: "jadibotSessions".into(),
                    value: json!([{"owner": owner, "number": number, "scope": scope}]),
                }],
                1,
            )
            .unwrap();
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            st.reservasi
                .insert(format!("{owner}:{number}"), (Instant::now(), 9));
            st.kunci_nomor.insert(number.clone(), (Instant::now(), 9));
        }
        let inti = Inti {
            ctx: m.ctx.clone(),
            state: m.state.clone(),
            tulis: m.tulis.clone(),
            turso: None,
        };
        let (notif, _uji) = notif_uji();
        inti.gagal_koneksi(&owner, &number, 3, None, None, None, &notif)
            .await;

        assert!(
            dir.exists(),
            "folder milik generasi lain tidak boleh dihapus"
        );
        let st = m.state.lock().unwrap_or_else(|e| e.into_inner());
        assert!(st.reservasi.contains_key(&format!("{owner}:{number}")));
        assert!(st.kunci_nomor.contains_key(&number));
        drop(st);
        assert_eq!(
            m.ctx.settings_entry()["jadibotSessions"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn gagal_koneksi_bersih_dan_notif() {
        let (m, conn) = manager_dengan_turso().await;
        let turso = m.turso.clone().unwrap();
        let (owner, number) = nomor_unik();
        let scope = scope_jadibot(&owner, &number);
        let dir = path_jadibot(&owner, &number);
        std::fs::create_dir_all(&dir).unwrap();
        turso
            .put_session_state(&conn, &scope, "c", "d", "s")
            .await
            .unwrap();
        m.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetSetting {
                    key: "jadibotSessions".into(),
                    value: json!([{"owner": owner, "number": number, "scope": scope}]),
                }],
                1,
            )
            .unwrap();

        let inti = Inti {
            ctx: m.ctx.clone(),
            state: m.state.clone(),
            tulis: m.tulis.clone(),
            turso: m.turso.clone(),
        };
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            st.reservasi
                .insert(format!("{owner}:{number}"), (Instant::now(), 3));
            st.kunci_nomor.insert(number.clone(), (Instant::now(), 3));
        }
        let (notif, uji) = notif_uji();
        inti.gagal_koneksi(&owner, &number, 3, None, None, None, &notif)
            .await;

        assert!(uji.0.lock().unwrap()[0].1.contains("koneksi awal gagal"));
        assert!(!dir.exists());
        assert!(
            turso
                .get_session_state(&conn, &scope)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(m.ctx.settings_entry()["jadibotSessions"], json!([]));
    }

    #[tokio::test]
    async fn gagal_koneksi_tetap_bersih_saat_notif_gagal() {
        #[derive(Debug)]
        struct NotifGagal;
        impl Notifier for NotifGagal {
            fn kirim(&self, _chat: &str, _teks: &str) -> Result<(), String> {
                Err("mati".into())
            }
        }
        let m = manager_dengan_limit(8);
        let (owner, number) = nomor_unik();
        let dir = path_jadibot(&owner, &number);
        std::fs::create_dir_all(&dir).unwrap();
        let inti = Inti {
            ctx: m.ctx.clone(),
            state: m.state.clone(),
            tulis: m.tulis.clone(),
            turso: None,
        };
        let notif = Notif {
            chat: "6281@s.whatsapp.net".into(),
            pengirim: Arc::new(NotifGagal),
        };
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            st.reservasi
                .insert(format!("{owner}:{number}"), (Instant::now(), 3));
            st.kunci_nomor.insert(number.clone(), (Instant::now(), 3));
        }
        inti.gagal_koneksi(&owner, &number, 3, None, None, None, &notif)
            .await;
        assert!(!dir.exists());
    }

    #[tokio::test]
    async fn paired_setelah_kedaluwarsa_diabaikan() {
        let m = manager_dengan_limit(8);
        let inti = Inti {
            ctx: m.ctx.clone(),
            state: m.state.clone(),
            tulis: m.tulis.clone(),
            turso: None,
        };
        let (notif, _uji) = notif_uji();
        let (tx, _rx) = std::sync::mpsc::channel();
        tx.send(crate::pairing_run::PairEvent::Paired {
            jid: "6282@s.whatsapp.net".into(),
            lid: "x".into(),
        })
        .unwrap();
        let cancel = AtomicBool::new(false);
        let _ = selesaikan_pairing(&inti, "6281", "6282", None, 9, &cancel, &notif).await;
        assert!(
            m.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .aktif
                .is_empty()
        );
        drop(notif);
    }

    fn sesi_uji(owner: &str, number: &str) -> Sesi {
        Sesi {
            owner: owner.to_string(),
            number: number.to_string(),
            started: Instant::now(),
            last_activity: Instant::now(),
            generation: 1,
            handle: None,
            client: None,
            ops: None,
        }
    }

    async fn manager_dengan_turso() -> (JadibotManager, libsql::Connection) {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "oktz-jadibot-turso-{}-{n}.json",
            std::process::id()
        ));
        let store = Arc::new(JsonStore::open(&path).unwrap());
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let turso = TursoStore::with_conn(conn.clone());
        turso.ensure_tables(&conn).await.unwrap();
        (
            JadibotManager::baru(Arc::new(StoreContext::new(store)), Some(turso)),
            conn,
        )
    }

    fn manager_dengan_limit(limit: usize) -> JadibotManager {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("oktz-jadibot-{}-{n}.json", std::process::id()));
        let store = Arc::new(JsonStore::open(&path).unwrap());
        let m = JadibotManager::baru(Arc::new(StoreContext::new(store)), None);
        m.set_limit_total(limit);
        m
    }

    #[test]
    fn restore_menolak_nomor_yang_sudah_aktif_di_owner_lain() {
        let m = manager_dengan_limit(8);
        let (owner, number) = nomor_unik();
        let now = Instant::now();
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            st.aktif.insert(
                scope_jadibot("629000", &number),
                Sesi {
                    owner: "629000".into(),
                    number: number.clone(),
                    started: now,
                    last_activity: now,
                    generation: 1,
                    handle: None,
                    client: None,
                    ops: None,
                },
            );
        }
        assert!(
            m.reserve_restore(&owner, &number).is_none(),
            "nomor yang sudah aktif tidak boleh direstore dua kali"
        );
    }

    #[test]
    fn user_pertama_ditolak_saat_global_penuh() {
        let m = manager_dengan_limit(1);
        assert_eq!(m.reserve("6281", "6282"), Ok(()));
        assert_eq!(m.reserve("6282", "6283"), Err(Penolakan::LimitGlobal));
    }

    #[test]
    fn user_satu_sesi_boleh_nomor_kedua_saat_global_penuh() {
        let m = manager_dengan_limit(1);
        assert_eq!(m.reserve("6281", "6282"), Ok(()));
        assert_eq!(m.reserve("6281", "6283"), Ok(()));
    }

    #[test]
    fn user_tiga_sesi_ditolak() {
        let m = manager_dengan_limit(8);
        assert_eq!(m.reserve("6281", "6282"), Ok(()));
        assert_eq!(m.reserve("6281", "6283"), Ok(()));
        assert_eq!(m.reserve("6281", "6284"), Err(Penolakan::LimitPerUser));
    }

    #[test]
    fn nomor_sama_ditolak() {
        let m = manager_dengan_limit(8);
        assert_eq!(m.reserve("6281", "6282"), Ok(()));
        assert_eq!(m.reserve("6282", "6282"), Err(Penolakan::NomorBentrok));
    }

    #[tokio::test]
    async fn reserve_ditolak_saat_pairing_masih_hidup() {
        let m = manager_dengan_limit(8);
        let handle = tokio::spawn(async {});
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            st.pairing.insert(
                "6281:6282".into(),
                Pairing {
                    generation: 1,
                    cancelled: Arc::new(AtomicBool::new(false)),
                    handle,
                },
            );
        }
        assert_eq!(m.reserve("6281", "6282"), Err(Penolakan::NomorBentrok));
    }

    #[test]
    fn reservation_kedaluwarsa_melepas_kunci_nomor() {
        let m = manager_dengan_limit(8);
        assert_eq!(m.reserve("6281", "6282"), Ok(()));

        let basi = Instant::now() - RESERVATION_TTL - Duration::from_secs(1);
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            for (mulai, _) in st.reservasi.values_mut() {
                *mulai = basi;
            }
            for (mulai, _) in st.kunci_nomor.values_mut() {
                *mulai = basi;
            }
        }

        assert_eq!(m.reserve("6282", "6282"), Ok(()));
    }

    #[test]
    fn scope_dan_path_jadibot_deterministik() {
        assert_eq!(scope_jadibot("6281", "6282"), "main:jadibot:6281:6282");
        assert_eq!(
            path_jadibot("6281", "6282"),
            PathBuf::from("storage/jadibot/6281/6282")
        );
        assert_eq!(
            path_jadibot_lama("6281", "6282"),
            PathBuf::from("database/wa/jadibot/6281/6282")
        );
    }

    #[test]
    fn params_jadibot_membatasi_cache_dan_gate_logout() {
        let m = manager_dengan_limit(8);
        unsafe { std::env::remove_var("JADIBOT_SIGNAL_CACHE_MAX") };
        let p = params_jadibot(m.ctx.path.clone(), "6281", "6282", m.ctx.clone());
        assert_eq!(p.signal_cache_max_entries, Some(256));
        assert!(p.tahan_logout_sebelum_siap);
        assert!(p.on_trusted_logout.is_some());
    }

    #[test]
    fn pindahkan_dir_rename_dan_target_ada_tidak_menimpa() {
        let root = std::env::temp_dir().join(format!("oktz-migrasi-{}", std::process::id()));
        let lama = root.join("lama/x/y");
        let baru = root.join("baru/x/y");
        std::fs::create_dir_all(&lama).unwrap();
        std::fs::write(lama.join("creds.json"), b"s").unwrap();
        assert!(pindahkan_dir(&lama, &baru).unwrap());
        assert!(baru.join("creds.json").exists());
        assert!(!lama.exists());

        std::fs::create_dir_all(&lama).unwrap();
        std::fs::write(lama.join("creds.json"), b"lama").unwrap();
        assert!(!pindahkan_dir(&lama, &baru).unwrap());
        assert_eq!(std::fs::read(baru.join("creds.json")).unwrap(), b"s");

        let parsial = root.join("baru/x/parsial");
        std::fs::create_dir_all(parsial.join("setengah")).unwrap();
        let sumber = root.join("lama/x/parsial");
        std::fs::create_dir_all(&sumber).unwrap();
        std::fs::write(sumber.join("creds.json"), b"baru").unwrap();
        assert!(pindahkan_dir(&sumber, &parsial).unwrap());
        assert_eq!(std::fs::read(parsial.join("creds.json")).unwrap(), b"baru");
        assert!(!parsial.join("setengah").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn pulihkan_migrasi_path_lama_tidak_menghapus_entry() {
        let m = Arc::new(manager_dengan_limit(8));
        let (owner, number) = nomor_unik();
        let scope = scope_jadibot(&owner, &number);
        let lama = path_jadibot_lama(&owner, &number);
        let baru = path_jadibot(&owner, &number);
        std::fs::create_dir_all(&lama).unwrap();
        std::fs::write(lama.join("creds.json"), b"bukan json").unwrap();
        m.simpan_entri(&owner, &number, &scope);

        m.pulihkan_semua().await;

        assert!(!lama.exists(), "folder lama sudah dimigrasikan");
        assert!(
            baru.join("creds.json").exists(),
            "creds pindah ke path baru"
        );
        assert!(
            !m.ctx.settings_entry()["jadibotSessions"]
                .as_array()
                .unwrap()
                .is_empty(),
            "entry tidak dihapus sebelum migrasi"
        );
        std::fs::remove_dir_all(&baru).ok();
    }

    #[test]
    fn reserve_restore_tidak_menghitung_entry_yang_dipulihkan() {
        let m = manager_dengan_limit(1);
        m.simpan_entri("6281", "6282", &scope_jadibot("6281", "6282"));
        let g = m.reserve_restore("6281", "6282").expect("restore boleh");
        m.lepas_reservation("6281", "6282", g);
    }

    #[test]
    fn entri_dengan_creds_hilang_ditandai_yatim() {
        let (owner, number) = nomor_unik();
        let dir = path_jadibot(&owner, &number);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!creds_ada(&owner, &number));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn restore_gagal_tidak_menghapus_creds_atau_entry() {
        let m = manager_dengan_limit(8);
        let (owner, number) = nomor_unik();
        let dir = path_jadibot(&owner, &number);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("creds.json"), b"bukan json").unwrap();
        m.simpan_entri(&owner, &number, &scope_jadibot(&owner, &number));
        assert!(m.pulihkan_satu(&owner, &number).await.is_err());
        assert!(
            dir.join("creds.json").exists(),
            "creds gagal restore tetap ada"
        );
        assert!(
            !m.ctx.settings_entry()["jadibotSessions"]
                .as_array()
                .unwrap()
                .is_empty(),
            "entry tidak dihapus saat restore gagal"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn cancel_tanpa_sesi_mengembalikan_false() {
        let m = manager_dengan_limit(8);
        assert!(!m.cancel("6281", "6282").await.unwrap());
    }

    #[tokio::test]
    async fn cleanup_setelah_logout_menghapus_entry_tanpa_logout_ulang() {
        let m = manager_dengan_limit(8);
        let (owner, number) = nomor_unik();
        let scope = scope_jadibot(&owner, &number);
        m.simpan_entri(&owner, &number, &scope);
        assert!(m.cleanup_session_setelah_logout(&scope).await.unwrap());
        assert!(
            m.ctx.settings_entry()["jadibotSessions"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn scope_main_utuh() {
        let (m, conn) = manager_dengan_turso().await;
        let turso = m.turso.clone().unwrap();
        let (owner, number) = nomor_unik();
        let scope = scope_jadibot(&owner, &number);

        turso
            .put_session_state(&conn, "main", "creds", "db", "sidik")
            .await
            .unwrap();
        turso
            .put_session_state(&conn, &scope, "creds-j", "db-j", "sidik-j")
            .await
            .unwrap();
        let dir = path_jadibot(&owner, &number);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("creds.json"), b"x").unwrap();
        let prune = tokio::spawn(std::future::pending::<()>());
        let prune_abort = prune.abort_handle();
        let mut sesi = sesi_uji(&owner, &number);
        sesi.ops = Some(crate::bot::OpsPenutup {
            wiring: None,
            prune: Some(prune),
            guard: None,
        });
        m.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .aktif
            .insert(scope.clone(), sesi);

        assert!(m.cleanup_session(&scope).await.unwrap());
        assert!(prune_abort.is_finished());
        assert!(
            turso
                .get_session_state(&conn, "main")
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            turso
                .get_session_state(&conn, &scope)
                .await
                .unwrap()
                .is_none()
        );
        assert!(!dir.exists());
    }

    #[tokio::test]
    async fn logout_gagal_tetap_hapus() {
        let (m, conn) = manager_dengan_turso().await;
        let turso = m.turso.clone().unwrap();
        let (owner, number) = nomor_unik();
        let scope = scope_jadibot(&owner, &number);
        let dir = path_jadibot(&owner, &number);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("session.db"), b"x").unwrap();
        turso
            .put_session_state(&conn, &scope, "creds-j", "db-j", "sidik-j")
            .await
            .unwrap();
        m.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetSetting {
                    key: "jadibotSessions".into(),
                    value: serde_json::json!([
                        {"owner": owner, "number": number, "scope": scope, "startedAt": 1}
                    ]),
                }],
                1,
            )
            .unwrap();
        m.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .aktif
            .insert(scope.clone(), sesi_uji(&owner, &number));

        assert!(m.cleanup_session(&scope).await.unwrap());
        assert!(!dir.exists());
        assert!(
            turso
                .get_session_state(&conn, &scope)
                .await
                .unwrap()
                .is_none()
        );
        let sessions = m.ctx.settings_entry()["jadibotSessions"].clone();
        assert_eq!(sessions, serde_json::json!([]));
    }

    #[tokio::test]
    async fn info_entri_tanpa_runtime_offline() {
        let m = manager_dengan_limit(8);
        m.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetSetting {
                    key: "jadibotSessions".into(),
                    value: serde_json::json!([
                        {"owner": "6281", "number": "6282", "scope": "main:jadibot:6281:6282", "startedAt": 1},
                        {"owner": "6282", "number": "6283", "scope": "main:jadibot:6282:6283", "startedAt": 2}
                    ]),
                }],
                1,
            )
            .unwrap();

        let info = m.info(Some("6281"));
        assert_eq!(info.len(), 1);
        assert_eq!(info[0].number, "6282");
        assert!(!info[0].online);
        assert_eq!(info[0].uptime_secs, 0);

        let semua = m.info(None);
        assert_eq!(semua.len(), 2);
    }

    #[test]
    fn jadibot_api_info_menerjemahkan_tipe() {
        let m = manager_dengan_limit(8);
        m.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetSetting {
                    key: "jadibotSessions".into(),
                    value: json!([
                        {"owner": "6281", "number": "6282", "scope": "main:jadibot:6281:6282", "startedAt": 1}
                    ]),
                }],
                1,
            )
            .unwrap();

        let api = JadibotApi::baru(Arc::new(m));
        let info = api.jadibot_info(Some("6281"));
        assert_eq!(
            info,
            vec![oktz_plugin_api::InfoJadibot {
                owner: "6281".into(),
                number: "6282".into(),
                scope: "main:jadibot:6281:6282".into(),
                online: false,
                uptime_secs: 0,
            }]
        );
        assert_eq!(
            api.jadibot_scopes("6281"),
            vec!["main:jadibot:6281:6282".to_string()]
        );
        assert!(api.jadibot_info(Some("9999")).is_empty());
    }

    #[test]
    fn sesi_aktif_ikut_hitung_limit_global() {
        let m = manager_dengan_limit(1);
        m.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .aktif
            .insert(scope_jadibot("6281", "6282"), sesi_uji("6281", "6282"));

        assert_eq!(m.reserve("6282", "6283"), Err(Penolakan::LimitGlobal));
        assert_eq!(m.reserve("6281", "6283"), Ok(()));
        assert_eq!(m.reserve("6281", "6284"), Err(Penolakan::LimitPerUser));
    }

    #[tokio::test]
    async fn expired_saat_reservation_dilepas() {
        let m = manager_dengan_limit(1);
        assert_eq!(m.reserve("6281", "6282"), Ok(()));
        assert_eq!(m.cleanup_expired(&["6281".to_string()]).await.unwrap(), 1);
        assert_eq!(m.info(Some("6281")).len(), 0);
        assert_eq!(m.reserve("6281", "6283"), Ok(()));
    }

    #[tokio::test]
    async fn cleanup_expired_entri_persisten_tanpa_sesi_runtime() {
        let (m, conn) = manager_dengan_turso().await;
        let turso = m.turso.clone().unwrap();
        let (owner, number) = nomor_unik();
        let scope = scope_jadibot(&owner, &number);
        let dir = path_jadibot(&owner, &number);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("creds.json"), b"x").unwrap();
        turso
            .put_session_state(&conn, &scope, "creds-j", "db-j", "sidik-j")
            .await
            .unwrap();
        m.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetSetting {
                    key: "jadibotSessions".into(),
                    value: serde_json::json!([
                        {"owner": owner.clone(), "number": number.clone(), "scope": scope.clone(), "startedAt": 1}
                    ]),
                }],
                1,
            )
            .unwrap();

        assert_eq!(
            m.cleanup_expired(std::slice::from_ref(&owner))
                .await
                .unwrap(),
            1
        );
        assert!(m.info(Some(&owner)).is_empty());
        assert!(!dir.exists());
        assert!(
            turso
                .get_session_state(&conn, &scope)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn korban_memilih_yang_paling_lama_tidak_aktif() {
        let m = manager_dengan_limit(8);
        assert_eq!(m.korban_tertua(), None);
        let lama = Instant::now() - Duration::from_secs(60);
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            st.aktif.insert(
                scope_jadibot("6281", "6282"),
                Sesi {
                    started: Instant::now(),
                    last_activity: lama,
                    ..sesi_uji("6281", "6282")
                },
            );
            st.aktif.insert(
                scope_jadibot("6281", "6283"),
                Sesi {
                    started: lama,
                    last_activity: Instant::now(),
                    ..sesi_uji("6281", "6283")
                },
            );
        }
        assert_eq!(m.korban_tertua().as_deref(), Some("main:jadibot:6281:6282"));
    }

    #[tokio::test]
    async fn jaga_memori_nol_langsung_kembali() {
        let m = manager_dengan_limit(8);
        tokio::time::timeout(Duration::from_millis(100), m.jaga_memori_dengan_batas(0))
            .await
            .expect("batas 0 berarti penjaga mati");
    }

    #[test]
    fn sentuh_memperbarui_aktivitas_nomor() {
        let m = manager_dengan_limit(8);
        let lama = Instant::now() - Duration::from_secs(60);
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut s = sesi_uji("6281", "6282");
            s.last_activity = lama;
            st.aktif.insert(scope_jadibot("6281", "6282"), s);
        }
        m.sentuh("6282@s.whatsapp.net");
        let st = m.state.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            st.aktif
                .get("main:jadibot:6281:6282")
                .is_some_and(|s| s.last_activity > lama)
        );
    }

    #[test]
    fn nomor_sesi_aktif_tidak_bisa_dipakai_lagi() {
        let m = manager_dengan_limit(8);
        m.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .aktif
            .insert(scope_jadibot("6281", "6282"), sesi_uji("6281", "6282"));

        assert_eq!(m.reserve("6282", "6282"), Err(Penolakan::NomorBentrok));
    }

    #[test]
    fn pesan_penolakan_rate_limit() {
        let teks = pesan_penolakan(Penolakan::GagalPairing("rate-overlimit (429)".into()));
        assert!(teks.contains("Tunggu"), "teks: {teks}");
        assert!(teks.contains("rate-overlimit"));
    }

    #[test]
    fn pesan_penolakan_detail_lain_dipertahankan() {
        let teks = pesan_penolakan(Penolakan::GagalPairing("koneksi ditutup".into()));
        assert!(teks.contains("koneksi ditutup"), "teks: {teks}");
    }

    #[test]
    fn restart_dengan_satu_entri_persisten_dapat_slot_kedua() {
        let m = manager_dengan_limit(1);
        m.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetSetting {
                    key: "jadibotSessions".into(),
                    value: json!([
                        {"owner": "6281", "number": "6282", "scope": "main:jadibot:6281:6282", "startedAt": 1}
                    ]),
                }],
                1,
            )
            .unwrap();

        assert_eq!(m.reserve("6282", "6283"), Err(Penolakan::LimitGlobal));
        assert_eq!(m.reserve("6281", "6283"), Ok(()));
        assert_eq!(m.reserve("6281", "6284"), Err(Penolakan::LimitPerUser));
    }

    #[test]
    fn simpan_dan_hapus_entri_tidak_saling_menimpa() {
        let m = Arc::new(manager_dengan_limit(8));
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let a = {
            let m = Arc::clone(&m);
            let b = Arc::clone(&barrier);
            std::thread::spawn(move || {
                b.wait();
                m.simpan_entri("6281", "6282", "main:jadibot:6281:6282");
            })
        };
        let b = {
            let m = Arc::clone(&m);
            let b = Arc::clone(&barrier);
            std::thread::spawn(move || {
                b.wait();
                m.simpan_entri("6281", "6283", "main:jadibot:6281:6283");
            })
        };
        a.join().unwrap();
        b.join().unwrap();
        assert!(m.hapus_entri("main:jadibot:6281:6282"));

        let scopes: Vec<String> = m
            .ctx
            .settings_entry()
            .get("jadibotSessions")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| e.get("scope").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(scopes, vec!["main:jadibot:6281:6283".to_string()]);
    }

    #[test]
    fn simpan_dan_hapus_entri_relational_scope_keluar_dan_terhapus() {
        // Mode produksi relasional: read lama membuang `scope`, jadi
        // hapus_entri tidak pernah cocok dan entri sesi menumpuk selamanya.
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("oktz-jadibot-rel-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = Arc::new(StoreContext::open_relational(&dir.join("settings.json")).unwrap());
        let m = JadibotManager::baru(ctx, None);
        m.simpan_entri("6281", "6282", "main:jadibot:6281:6282");
        m.simpan_entri("6281", "6283", "main:jadibot:6281:6283");

        let arr = m.ctx.settings_entry()["jadibotSessions"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert_eq!(arr.len(), 2, "dua entri tersimpan: {arr:?}");
        assert!(
            arr.iter()
                .any(|e| e["scope"] == json!("main:jadibot:6281:6282")),
            "scope keluar dari read relasional: {arr:?}"
        );

        assert!(m.hapus_entri("main:jadibot:6281:6282"));
        let arr = m.ctx.settings_entry()["jadibotSessions"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert_eq!(arr.len(), 1, "entri lain utuh: {arr:?}");
        assert_eq!(arr[0]["number"], json!("6283"));
        assert_eq!(arr[0]["scope"], json!("main:jadibot:6281:6283"));
        assert!(!m.hapus_entri("main:jadibot:6281:6282"), "sudah hilang");

        // Entri lama tanpa scope (import default "main:jadibot") tetap
        // terhapus lewat owner+number turunan scope.
        m.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetSetting {
                    key: "jadibotSessions".into(),
                    value: json!([
                        {"owner": "6281", "number": "6283", "scope": "main:jadibot:6281:6283"},
                        {"owner": "6281", "number": "6284"}
                    ]),
                }],
                2,
            )
            .unwrap();
        assert!(m.hapus_entri("main:jadibot:6281:6284"));
        let arr = m.ctx.settings_entry()["jadibotSessions"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert_eq!(arr.len(), 1, "hanya entri tanpa scope yang hilang: {arr:?}");
        assert_eq!(arr[0]["number"], json!("6283"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn cleanup_membatalkan_pairing_yang_sedang_berjalan() {
        let m = manager_dengan_limit(8);
        let scope = "main:jadibot:6281:6282";
        let cancel = Arc::new(AtomicBool::new(false));
        let selesai = Arc::new(AtomicBool::new(false));
        let handle = {
            let cancel = Arc::clone(&cancel);
            let selesai = Arc::clone(&selesai);
            tokio::spawn(async move {
                while !cancel.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                selesai.store(true, Ordering::Release);
            })
        };
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            st.reservasi.insert("6281:6282".into(), (Instant::now(), 7));
            st.kunci_nomor.insert("6282".into(), (Instant::now(), 7));
            st.pairing.insert(
                "6281:6282".into(),
                Pairing {
                    generation: 7,
                    cancelled: Arc::clone(&cancel),
                    handle,
                },
            );
        }

        assert!(m.cleanup_session(scope).await.unwrap());
        assert!(cancel.load(Ordering::Acquire));
        assert!(
            selesai.load(Ordering::Acquire),
            "task pairing harus self-exit kooperatif, bukan di-abort paksa"
        );
        let st = m.state.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!st.reservasi.contains_key("6281:6282"));
        assert!(!st.kunci_nomor.contains_key("6282"));
        assert!(!st.pairing.contains_key("6281:6282"));
    }

    #[tokio::test]
    async fn cleanup_tidak_menghapus_kunci_generasi_baru() {
        let m = manager_dengan_limit(8);
        let scope = "main:jadibot:6281:6282";
        let cancel = Arc::new(AtomicBool::new(false));
        let handle = {
            let cancel = Arc::clone(&cancel);
            tokio::spawn(async move {
                while !cancel.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
        };
        {
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            st.reservasi.insert("6281:6282".into(), (Instant::now(), 2));
            st.kunci_nomor.insert("6282".into(), (Instant::now(), 2));
            st.pairing.insert(
                "6281:6282".into(),
                Pairing {
                    generation: 1,
                    cancelled: cancel,
                    handle,
                },
            );
        }

        let _ = m.cleanup_session(scope).await.unwrap();
        let st = m.state.lock().unwrap_or_else(|e| e.into_inner());
        assert!(st.reservasi.contains_key("6281:6282"));
        assert!(st.kunci_nomor.contains_key("6282"));
    }

    #[tokio::test]
    async fn turso_delete_gagal_tetap_hapus_entri_jadibot() {
        let n = {
            static SEQ: AtomicUsize = AtomicUsize::new(0);
            SEQ.fetch_add(1, Ordering::Relaxed)
        };
        let path = std::env::temp_dir().join(format!(
            "oktz-jadibot-gagal-turso-{}-{n}.json",
            std::process::id()
        ));
        let store = Arc::new(JsonStore::open(&path).unwrap());
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let turso = TursoStore::with_conn(conn);
        let m = JadibotManager::baru(Arc::new(StoreContext::new(store)), Some(turso));
        let (owner, number) = nomor_unik();
        let scope = scope_jadibot(&owner, &number);
        let dir = path_jadibot(&owner, &number);
        std::fs::create_dir_all(&dir).unwrap();
        m.ctx
            .apply(
                &[oktz_plugin_api::Mutation::SetSetting {
                    key: "jadibotSessions".into(),
                    value: json!([
                        {"owner": owner, "number": number, "scope": scope, "startedAt": 1}
                    ]),
                }],
                1,
            )
            .unwrap();

        assert!(m.cleanup_session(&scope).await.unwrap());
        let sessions = m.ctx.settings_entry()["jadibotSessions"].clone();
        assert_eq!(sessions.as_array().map(Vec::len), Some(0));
        assert!(!dir.exists());
        std::fs::remove_file(path).ok();
    }
}
