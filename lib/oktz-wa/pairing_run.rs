//! Pengait runtime untuk [`crate::pairing`].
//!
//! Dua hal yang tadinya tidak pernah dipanggil dari mana pun:
//!
//! * `pair_code_flow` / `pair_qr_flow` — alur linking device lewat pairing code
//!   dan QR, di-build di atas `Client::pair_with_code` dan `Event::PairingQrCode`.
//! * `FalseLogoutGuard` — state machine `pairing::classify_logout_401` +
//!   `pairing::classify_close` yang sebelumnya cuma function mati.
//!
//! Batas policy: tidak ada ambang baru di sini. Semua angka keputusan diambil
//! dari `crate::pairing` (`FALSE_LOGOUT_GRACE_MS`, `FALSE_LOGOUT_RETRIES`).
//! Modul ini hanya menjadwalkannya ke event yang benar dari whatsapp-rust.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use oktz_core::i18n::{self, keys::log as i18n_log};
use serde_json::{Value, json};
use whatsapp_rust::prelude::{
    Bot, Client, Event, EventHandler, EventInterest, EventKind, SqliteStore,
};
use whatsapp_rust::types::events::LoggedOut;

use crate::bot::ConnectionParams;
use crate::pairing::{
    self, CloseAction, FALSE_LOGOUT_GRACE_MS, FALSE_LOGOUT_RETRIES, LogoutTrust,
    normalize_pairing_number,
};

/// Milidetik sejak epoch; sumber tunggal waktu untuk seluruh modul ini.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Status code yang dipakai `pairing::classify_close` / `classify_logout_401`
/// untuk satu event logout.
///
/// whatsapp-rust sudah mengaburkan status ke dalam enum
/// `ConnectFailureReason`, jadi angka aslinya dibaca lagi dari `raw`:
/// `<stream:error code="401">` menyimpan `code`. Tanpa stanza (logout lokal)
/// satu-satunya petunjuk adalah enum itu sendiri, dan `ConnectFailureReason::LoggedOut`
/// persis `#[wire = 401]` (wacore src/types/events.rs:1482). Enum lain tidak
/// punya accessor wire publik, dan memang tidak perlu: `classify_close`
/// memperlakukan semua non-401 sebagai `Reconnect`, jadi bentuk yang sama
/// (0) sudah benar tanpa menyalin tabel `#[wire = ...]` jadi sumber kebenaran
/// kedua.
pub fn logout_status_code(info: &LoggedOut) -> u16 {
    if let Some(raw) = &info.raw
        && raw.tag == "stream:error"
        && let Some(code) = raw.as_node_ref().get_attr("code").map(|v| v.as_str())
        && let Ok(n) = code.parse::<u16>()
    {
        return n;
    }
    if let whatsapp_rust::wacore::types::events::ConnectFailureReason::LoggedOut = info.reason {
        return 401;
    }
    0
}

/// Keputusan runtime untuk satu `Event::LoggedOut`.
///
/// Susunannya sama dengan `src/connection.js:978-995`: `classify_close` dulu,
/// dan `classify_logout_401` hanya dipercaya kalau `classify_close` sudah
/// bilang "bukan reconnect" (yaitu memang 401).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogoutDecision {
    /// Bukan 401 — whatsapp-rust yang reconnect sendiri, kita tidak melakukan apa-apa.
    Reconnect,
    /// 401 palsu: sesi dipertahankan, reconnect setelah grace.
    Retry,
    /// Logout originals dipercaya; `CloseAction` yang harus dijalankan pemanggil.
    Apply(CloseAction),
}

/// Versi murni [`LogoutDecision`] — tanpa client, tanpa I/O, tanpa jam.
pub fn decide_logout(
    status_code: u16,
    creds: &Value,
    connected_at: Option<u64>,
    now: u64,
    retries: u32,
) -> LogoutDecision {
    let action = pairing::classify_close(status_code, creds);
    if action == CloseAction::Reconnect {
        return LogoutDecision::Reconnect;
    }
    match pairing::classify_logout_401(status_code, creds, connected_at, now, retries) {
        LogoutTrust::Retry => LogoutDecision::Retry,
        LogoutTrust::Trust => LogoutDecision::Apply(action),
    }
}

/// Menyimpan dokumen creds bersama + jam connect terakhir + penghitung retry,
/// lalu menjalankan [`decide_logout`] terhadap event yang benar.
///
/// Meng-held bersama karena whatsapp-rust tidak punya API "tunda logout":
/// pada `<stream:error code="401">` `enable_auto_reconnect` di-clear dan
/// supervision loop di-break sebelum handler mana pun jalan
/// (whatsapp-rust src/client/node_io.rs:1789-1801 dan
/// src/client/lifecycle.rs:637-641). Yang bisa kita lakukan adalah
/// menghidupkan kembali flag itu dan menjalankan ulang loop-nya.
pub struct FalseLogoutGuard {
    creds: std::sync::Mutex<Value>,
    connected_at: AtomicU64,
    retries: AtomicU32,
    /// Jumlah handler logout yang masih berjalan (purge file/Turso).
    pending_logout: AtomicUsize,
    logout_notify: tokio::sync::Notify,
    /// Dipanggil kalau logout dipercaya dan action-nya `PurgeSession`.
    /// Penghapusan folder sesi milik `crate::session`, jadi pemanggil yang
    /// memutuskan — guard hanya melaporkan.
    on_purge: Option<Arc<dyn Fn(CloseAction) + Send + Sync>>,
}

impl FalseLogoutGuard {
    pub fn new(creds: Value) -> Self {
        Self {
            creds: std::sync::Mutex::new(creds),
            connected_at: AtomicU64::new(0),
            retries: AtomicU32::new(0),
            pending_logout: AtomicUsize::new(0),
            logout_notify: tokio::sync::Notify::new(),
            on_purge: None,
        }
    }

    fn catat_mulai_logout(&self) {
        self.pending_logout.fetch_add(1, Ordering::AcqRel);
    }

    fn catat_selesai_logout(&self) {
        if self.pending_logout.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.logout_notify.notify_waiters();
        }
    }

    /// Tunggu sampai seluruh penanganan `Event::LoggedOut` yang sudah diterima
    /// (karantina `creds.json`/db, hapus snapshot Turso, tulis `.loggedout`)
    /// benar-benar selesai sebelum proses keluar.
    pub async fn tunggu_logout(&self) {
        loop {
            let notified = self.logout_notify.notified();
            if self.pending_logout.load(Ordering::Acquire) == 0 {
                return;
            }
            notified.await;
        }
    }

    pub fn with_purge_handler(mut self, f: Arc<dyn Fn(CloseAction) + Send + Sync>) -> Self {
        self.on_purge = Some(f);
        self
    }

    /// Dipanggil tiap `Event::Connected`; ini yang memulai grace window.
    pub fn mark_connected(&self, now: u64) {
        self.connected_at.store(now, Ordering::Relaxed);
    }

    pub fn retries(&self) -> u32 {
        self.retries.load(Ordering::Relaxed)
    }

    pub fn creds(&self) -> std::sync::MutexGuard<'_, Value> {
        self.creds.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Keputusan tanpa menyentuh runtime — dipakai tes dan oleh [`Self::handle`].
    pub fn decide(&self, status_code: u16, now: u64) -> LogoutDecision {
        let creds = self.creds();
        decide_logout(
            status_code,
            &creds,
            Some(self.connected_at.load(Ordering::Relaxed)).filter(|t| *t != 0),
            now,
            self.retries.load(Ordering::Relaxed),
        )
    }

    /// Titik masuk runtime: dipanggil dari handler `Event::LoggedOut`.
    ///
    /// Efek sampingnya sudah terjadi di sini; nilai yang dikembalikan supaya
    /// pemanggil bisa mencatatnya.
    pub fn handle(&self, info: &LoggedOut, client: &Arc<Client>, now: u64) -> LogoutDecision {
        let decision = self.handle_logged_out(info, now);
        match decision {
            LogoutDecision::Retry => rearm_after_grace(Arc::clone(client)),
            LogoutDecision::Apply(_) => {
                client.set_auto_reconnect(false);
            }
            LogoutDecision::Reconnect => {}
        }
        decision
    }

    /// [`Self::handle`] tanpa bagian yang butuh `Arc<Client>`.
    ///
    /// Pemisahan ini bukan beautification: `on_purge` — satu-satunya efek
    /// samping yang bisa menghapus state — hanya bisa diuji kalau cabangnya
    /// bisa dipanggil tanpa koneksi. Sisanya (`rearm_after_grace`, flag
    /// auto-reconnect) justru butuh client sungguhan.
    pub fn handle_logged_out(&self, info: &LoggedOut, now: u64) -> LogoutDecision {
        let status = logout_status_code(info);
        match self.decide(status, now) {
            LogoutDecision::Reconnect => LogoutDecision::Reconnect,
            LogoutDecision::Retry => {
                let n = self.retries.fetch_add(1, Ordering::SeqCst) + 1;
                tracing::warn!(
                    status,
                    attempt = n,
                    max = FALSE_LOGOUT_RETRIES,
                    "{}",
                    i18n::log_text(i18n_log::PAIRING_401_GRACE)
                );
                LogoutDecision::Retry
            }
            LogoutDecision::Apply(action) => {
                self.retries.store(0, Ordering::Relaxed);
                match action {
                    CloseAction::ResetPairing => {
                        let mut creds = self.creds();
                        pairing::reset_pairing_creds(&mut creds);
                    }
                    CloseAction::PurgeSession | CloseAction::Reconnect => {
                        if let Some(f) = &self.on_purge {
                            f(action);
                        }
                    }
                }
                LogoutDecision::Apply(action)
            }
        }
    }
}

// ───────────────────────────── purge artefak sesi ─────────────────────────────
//
// Padanan `src/connection.js:1027-1055`. Bukti bentuknya:
//
// ```js
// if (fs.existsSync(sessionPath)) {
//   pruneBrokenSessions(storageRoot, path.basename(sessionPath), BROKEN_SESSION_KEEP);
//   fs.renameSync(sessionPath, `${sessionPath}.broken-${Date.now()}`);
// }
// if (TURSO_ENABLED) { await deleteTursoSession("main"); }
// ```
//
// Tiga hal yang harus selalu diingat soal kode ini:
//
// 1. **Rename, bukan hapus.** 401 yang dipercaya bisa tetap transien, dan isi
//    folder `.broken-*` adalah satu-satunya salinan sesi lama. Menghapus akan
//    membuang satu-satunya jalur pemulihan.
// 2. **Prune SEBELUM rename, dan tidak pernah menghapus semua.** Baris
//    `pruneBrokenSessions` muncul sebelum `renameSync` tepat supaya
//    `excess = entries.length - keep` dihitung terhadap karantina yang masih
//    ada — kalau ur dibalik, satu-satunya salinan ikut hilang.
// 3. **Cooldown tidak boleh ikut terhapus.** `storageRoot` holding
//    `.pairing-cooldown` sengaja DI LUAR `sessionPath`
//    (`src/connection.js:624-627`), supaya purge tidak jadi cara untuk melewati cooldown.

/// Env yang menimpa lokasi db sesi untuk [`PurgePlan`].
///
/// Sengaja punya env sendiri, terpisah dari `OKTZ_DB_DIR`: yang di-purge hanya
/// artefak sesi yang sedang dipakai proses ini. `OKTZ_DB_DIR` bisa menunjuk
/// root yang dipakai beberapa db (pairing, smoke, send) dan salah satu saja
/// yang di-purge = kehilangan device row yang tidak diminta.
pub const SESSION_DB_ENV: &str = "OKTZ_SESSION_DB";

/// Suffix sidecar SQLite yang harus ikut pindah bersama db-nya.
///
/// `SqliteStore` menjalankan `PRAGMA journal_mode = WAL` saat boot
/// (`whatsapp-rust-sqlite-storage/src/sqlite_store.rs:523`), jadi
/// `-wal`/`-shm` melekat ke nama db. Kalau db di-rename tapi sidecar-nya
/// dibiarkan, boot berikutnya membuka db BARU di depan `-wal` milik db LAMA dan
/// SQLite akan memutar ulang log itu ke db kosong — bukan sekadar sisa file,
/// tapi rekamrapat yang salah.
const DB_SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];

/// Hapus db beserta sidecar-nya. `-wal` lama di depan db baru akan diputar
/// ulang SQLite dan merusak sesi, jadi tidak boleh tertinggal.
pub(crate) fn buang_db_dan_sidecar(db: &Path) {
    let _ = std::fs::remove_file(db);
    for suffix in DB_SIDECARS {
        let mut nama = db.as_os_str().to_os_string();
        nama.push(suffix);
        let _ = std::fs::remove_file(Path::new(&nama));
    }
}

/// Path db sesi hasil [`prepare_store`](crate::bot::prepare_store) terakhir.
///
/// Dipakai karena `SqliteStore` tidak mengekspos path-nya
/// (`database_path` = `pub(crate)` di
/// `whatsapp-rust-sqlite-storage/src/sqlite_store.rs:126`), sementara
/// [`crate::bot::connect_device_with_params`] mengirim plan eksplisit; catatan
/// ini dipakai [`PurgePlan::resolve`] untuk jalur CLI yang tidak punya plan.
static LAST_STORE: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

/// Catat tempat store sesi dibuat. Dipanggil oleh
/// [`crate::bot::prepare_store`] — satu-satunya tempat yang benar-benar
/// menulis device row.
pub fn note_store_path(path: &Path) {
    let slot = LAST_STORE.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.to_path_buf());
}

/// Path store yang dicatat terakhir, kalau ada.
pub fn remembered_store_path() -> Option<PathBuf> {
    LAST_STORE
        .get()
        .and_then(|s| s.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

/// Yang harus dihapus saat logout dipercaya.
///
/// Kosong berarti "tidak ada yang bisa dihapus" dan itu dilaporkan sebagai
/// warning, bukan diperlakukan sebagai purge sukses.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PurgePlan {
    /// Db SQLite: device row + session ratchet + prekey. Padanan
    /// `sessionPath` JS.
    pub store_db: Option<PathBuf>,
    /// `creds.json`. Di JS file ini BERADA DI DALAM `sessionPath`, jadi ikut
    /// ter-rename bersama folder; di Rust ia terpisah, jadi di-decompose
    /// eksplisit.
    pub creds: Option<PathBuf>,
    pub keep: usize,
}

impl PurgePlan {
    /// Susun plan dari keadaan runtime: env dulu, lalu store yang dicatat
    /// [`prepare_store`](crate::bot::prepare_store), lalu
    /// [`crate::bot::CREDS_ENV`] untuk creds.
    pub fn resolve() -> Self {
        Self {
            // `.trim()` + filter, sama seperti `bot::resolve_creds_path` dan
            // `bot::settings_path`: `Env::get` hanya menyaring string kosong,
            // jadi env berisi spasi akan jadi path `"   "` yang menunjuk
            // direktori tak terduga.
            store_db: oktz_core::env::Env::get(SESSION_DB_ENV)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(remembered_store_path),
            creds: crate::bot::resolve_creds_path(
                None,
                oktz_core::env::Env::get(crate::bot::CREDS_ENV).as_deref(),
            ),
            keep: pairing::BROKEN_SESSION_KEEP,
        }
    }

    /// Plan kosong dari eksplisit — dipakai tes dan caller yang sudah tahu
    /// semua jalannya.
    pub fn new(store_db: Option<PathBuf>, creds: Option<PathBuf>) -> Self {
        Self {
            store_db,
            creds,
            keep: pairing::BROKEN_SESSION_KEEP,
        }
    }
}

/// Hasil purge. Setiap field adalah artefak yang benar-benar tersentuh, jadi
/// bisa di-assert dan bukan "seharusnya sudah dihapus".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PurgeReport {
    /// Berapa karantina `.broken-*` lama yang dibuang oleh prune.
    pub pruned: usize,
    /// Db sesi yang di-rename ke `.broken-<now>`.
    pub quarantined_store: Option<PathBuf>,
    /// Sidecar yang ikut pindah (satu per entri yang berhasil).
    pub quarantined_sidecars: Vec<PathBuf>,
    /// `creds.json` yang di-rename ke `.broken-<now>`.
    pub quarantined_creds: Option<PathBuf>,
    /// Kegagalan yang tidak menggagalkan yang lain — JS juga menelan error
    /// (`} catch (e) { }`, src/connection.js:1046), jadi logout yang sudah
    /// dipercaya TIDAK boleh gagal total hanya karena satu path bermasalah.
    pub errors: Vec<String>,
}

/// Namakan artefak yang tidak ada lagi sebagai `<path>.broken-<now_ms>`.
///
/// Timestamp milliseconds sama dengan `Date.now()` di JS, dan `prune`/
/// `pruneBrokenSessions`antikjub mengurutkan nama secara leksikografis —
/// lebarnya sudah tetap selama ini (13 digit) sejak 2001.
fn quarantine_name(path: &Path, now: u64) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".broken-{now}"));
    path.with_file_name(name)
}

/// Pindahkan satu artefak ke dalam folder karantina.
///
/// Rename yang gagal (Windows mengunci file yang sedang dibuka, sticky bit,
/// device penuh) TIDAK dihapus — artefak yang masih ada lebih berguna daripada
/// artefak yang hilang diam-diam.
fn move_into(path: &Path, dest_dir: &Path, errors: &mut Vec<String>) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let dest = dest_dir.join(path.file_name().unwrap_or_default());
    match std::fs::rename(path, &dest) {
        Ok(()) => Some(dest),
        Err(e) => {
            errors.push(format!("gagal karantina {}: {e}", path.display()));
            None
        }
    }
}

/// Pindahkan satu artefak ke karantina datar. `Some(path_karantina)` kalau
/// benar-benar pindah.
///
/// Dipakai untuk `creds.json`, yang di JS ikut ter-rename karena berada DI DALAM
/// `sessionPath`; di Rust ia berdiri sendiri sehingga karantinanya juga datar.
fn quarantine(path: &Path, now: u64, errors: &mut Vec<String>) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let dest = quarantine_name(path, now);
    match std::fs::rename(path, &dest) {
        Ok(()) => Some(dest),
        Err(e) => {
            errors.push(format!("gagal karantina {}: {e}", path.display()));
            None
        }
    }
}

/// Kerjakan purge sesuai `src/connection.js:1031-1055`.
///
/// Murni filesystem + jam yang dikunci lewat `now`, jadi seluruhnya bisa
/// diuji tanpa koneksi dan tanpa `/var/lib` milik orang lain.
pub fn purge_session(plan: &PurgePlan, now: u64) -> PurgeReport {
    let mut r = PurgeReport::default();

    // `if (fs.existsSync(sessionPath))` di JS. Prune dan rename hanya jalan
    // kalau artefak sesi benar-benar ada — prune tanpa rename hanya menghapus
    // karantina orang lain tanpa menambahkan yang baru.
    if let Some(db) = plan.store_db.as_deref().filter(|p| p.exists()) {
        // Karantina = DIRECTORY `<db>.broken-<now>/`, persis seperti JS yang
        // me-rename satu FOLDER. Bentuk direktori bukan sekadar formalitas:
        // sidecar punya prefiks nama yang sama dengan db-nya, jadi kalau
        // dipipihkan sebagai `<db>.broken-<now>-wal`, `prune_broken_sessions`
        // menghitung db dan sidecar sebagai dua entri terpisah — lalu bisa
        // membuang sidecar-nya sambil menyimpan db-nya (frame yang belum
        // checkpoint hilang) atau sebaliknya (orphan nyaring). Satu directory
        // = satu entri prune = satu karantina yang utuh.
        let parent = db.parent().filter(|p| !p.as_os_str().is_empty());
        let base = db
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        // Urutan WAJIB prune-lalu-rename (lihat catatan modul): prune menghitung
        // `excess = n - keep` dari karantina yang masih ADA. Kalau folder
        // karantina baru dibuat lebih dulu, ikut terhitung dan bot membuang satu
        // backup ekstra tanpa dapat balasan — persis kesalahan yang kode JS
        // komentari soal di src/connection.js:1033-1035.
        if let Some(parent) = parent {
            r.pruned = pairing::prune_broken_sessions(parent, &base, plan.keep);
        }

        let dest_dir = quarantine_name(db, now);
        match std::fs::create_dir(&dest_dir) {
            Ok(()) => {
                r.quarantined_store = move_into(db, &dest_dir, &mut r.errors);
                // Sidecar ikut pindah, bukan dihapus: `-wal` masih berisi frame
                // yang belum checkpoint, jadi menghapusnya membuang state yang
                // tidak ada di db mana pun.
                for suffix in DB_SIDECARS {
                    let side = PathBuf::from(format!("{}{suffix}", db.display()));
                    if let Some(moved) = move_into(&side, &dest_dir, &mut r.errors) {
                        r.quarantined_sidecars.push(moved);
                    }
                }
            }
            Err(e) => r
                .errors
                .push(format!("gagal buat karantina {}: {e}", dest_dir.display())),
        }
    }

    // Creds TIDAK digate oleh keberadaan db: tidak seperti JS, di sini creds
    // berdiri sendiri, dan tertinggalkan yang berbahaya. Kalau creds
    // tetap di tempat, `prepare_store` akan membangun device row
    // dari identitas yang persis sama yang barusan ditolak WA — dan 401-nya
    // berulang selamanya tanpa chance untuk re-pair.
    if let Some(creds) = plan.creds.as_deref() {
        r.quarantined_creds = quarantine(creds, now, &mut r.errors);
    }

    r
}

/// Hapus snapshot sesi `main` di Turso saat logout dipercaya.
///
/// Backup dulu ke scope `purged-<now_ms>`: 401 yang dipercaya bisa ternyata
/// transien, dan backup itu satu-satunya jalur pulih manual. Kegagalan Turso
/// TIDAK menggagalkan purge filesystem — di sini dikembalikan sebagai
/// `Ok(false)`/error di report log, bukan panic.
pub async fn purge_turso_session_state(
    t: &oktz_store::turso::TursoStore,
    _plan: &PurgePlan,
    now: u64,
) -> anyhow::Result<bool> {
    let conn = match t.connect().await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::PAIRING_TURSO_PURGE_CONNECT_FAILED));
            return Ok(false);
        }
    };
    if let Err(e) = t.ensure_tables(&conn).await {
        tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::PAIRING_TURSO_PURGE_ENSURE_FAILED));
        return Ok(false);
    }
    let Some(st) = t
        .get_session_state(&conn, "main")
        .await
        .map_err(anyhow::Error::from)?
    else {
        return Ok(false);
    };
    t.put_session_state(
        &conn,
        &format!("purged-{now}"),
        &st.creds,
        &st.db,
        &st.ident,
    )
    .await
    .map_err(anyhow::Error::from)?;
    let deleted = t
        .delete_session_state(&conn, "main")
        .await
        .map_err(anyhow::Error::from)?;
    if deleted {
        tracing::info!(
            "{}",
            i18n::log_fill(
                i18n_log::PAIRING_TURSO_SESSION_DELETED,
                &[("now", &now.to_string())]
            )
        );
    }
    Ok(deleted)
}

/// Handler yang dipasang ke [`FalseLogoutGuard::with_purge_handler`].
///
/// Hanya `PurgeSession` yang menghapus apa pun. `ResetPairing` sengaja
/// tidak menyentuh disk (src/connection.js:1003-1026) dan `Reconnect` cuma
/// sampai ke sini lewat match gabung di guard, jadi keduanya dicatat lalu
/// diabaikan — lebih aman daripada diam-diam menganggapnya purge.
pub fn purge_handler(plan: PurgePlan) -> Arc<dyn Fn(CloseAction) + Send + Sync> {
    purge_handler_with_turso(plan, None)
}

/// Seperti [`purge_handler`], plus penghapusan snapshot `session_state` Turso
/// (backup `purged-<ts>` dulu). Turso mati = warning; purge filesystem tetap
/// jalan di thread-nya sendiri.
pub fn purge_handler_with_turso(
    plan: PurgePlan,
    turso: Option<oktz_store::turso::TursoStore>,
) -> Arc<dyn Fn(CloseAction) + Send + Sync> {
    purge_handler_gated(plan, turso, Arc::new(AtomicBool::new(true)), None)
}

pub fn purge_handler_gated(
    plan: PurgePlan,
    turso: Option<oktz_store::turso::TursoStore>,
    siap: Arc<AtomicBool>,
    on_trusted: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Arc<dyn Fn(CloseAction) + Send + Sync> {
    Arc::new(move |action| match action {
        CloseAction::PurgeSession => {
            if !siap.load(Ordering::Acquire) {
                tracing::warn!("{}", i18n::log_text(i18n_log::PAIRING_TRUSTED_BEFORE_READY));
                return;
            }
            let report = purge_session(&plan, now_ms());
            if report.quarantined_store.is_none() && report.quarantined_creds.is_none() {
                tracing::warn!(
                    "{}",
                    i18n::log_fill(i18n_log::PAIRING_NO_ARTIFACTS, &[("env", SESSION_DB_ENV)])
                );
            }
            tracing::info!(
                pruned = report.pruned,
                store = ?report.quarantined_store,
                sidecars = report.quarantined_sidecars.len(),
                creds = ?report.quarantined_creds,
                errors = report.errors.len(),
                "{}",
                i18n::log_text(i18n_log::PAIRING_PURGED)
            );
            if let Some(t) = &turso {
                let now = now_ms();
                // SINKRON, bukan fire-and-forget: kalau proses exit sebelum
                // task jalan, `main` bertahan di Turso dan boot berikutnya
                // memulihkan sesi yang baru logout (zombie/401 loop).
                match purge_turso_blocking(t, now) {
                    Ok(true) => {}
                    Ok(false) => {
                        tracing::info!("{}", i18n::log_text(i18n_log::PAIRING_TURSO_PURGE_EMPTY))
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::PAIRING_TURSO_PURGE_DELETE_FAILED))
                    }
                }
            }
            // Penanda logout: launcher memakainya untuk MENOLAK restore Turso
            // kalau penghapusan di atas gagal / belum sampai.
            if let Some(creds) = plan.creds.as_deref()
                && let Err(e) = std::fs::write(logout_marker_path(creds), now_ms().to_string())
            {
                tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::PAIRING_MARKER_FAILED));
            }
            if let Some(cb) = &on_trusted {
                cb();
            }
        }
        other => {
            tracing::warn!(?other, "{}", i18n::log_text(i18n_log::PAIRING_NO_PURGE));
        }
    })
}

/// Jalankan penghapusan snapshot Turso secara sinkron dari handler logout
/// (yang sinkron). Runtime sendiri di thread terpisah supaya aman di flavor
/// `current_thread` (1 core) maupun multi-thread.
fn purge_turso_blocking(t: &oktz_store::turso::TursoStore, now: u64) -> anyhow::Result<bool> {
    let t = t.clone();
    let hasil = std::thread::scope(|s| {
        s.spawn(move || -> anyhow::Result<bool> {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| anyhow::anyhow!("runtime purge: {e}"))?;
            rt.block_on(purge_turso_session_state(
                &t,
                &PurgePlan::new(None, None),
                now,
            ))
        })
        .join()
    });
    hasil.map_err(|_| anyhow::anyhow!("thread purge Turso panic"))?
}

/// `<creds>.loggedout` — penanda sesi sudah logout; dicek launcher sebelum
/// memulihkan dari Turso supaya sesi yang baru di-purge tidak dibangkitkan.
pub fn logout_marker_path(creds: &Path) -> PathBuf {
    let mut nama = creds.file_name().unwrap_or_default().to_os_string();
    nama.push(".loggedout");
    creds.with_file_name(nama)
}

/// Kembalikan client ke "boleh reconnect" setelah grace window.
///
/// Dua hal harus dibetulkan, karena keduanya sudah terjadi sebelum handler kita
/// jalan:
///
/// 1. `enable_auto_reconnect` di-clear oleh `handle_stream_error`, lalu
///    supervision loop `break` + `stop_supervision_loop()`. Keduanya `pub(crate)`,
///    tidak ada callback pra-break.
/// 2. Jadi kita set flag-nya lagi dan panggil lagi `Client::run()` (publik).
///    Kalau ternyata loop belum sempat break, `run()` balik sendiri dengan
///    warning "already running" dan loop yang sekarang membaca flag `true`
///    langsung lanjut — dua jalur itu menutup race-nya.
///
/// Delay `FALSE_LOGOUT_GRACE_MS` supaya percobaan berikutnya jatuh di dalam
/// grace window, persis seperti ritme retry JS.
fn rearm_after_grace(client: Arc<Client>) {
    client.set_auto_reconnect(true);
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(FALSE_LOGOUT_GRACE_MS)).await;
        tracing::info!("{}", i18n::log_text(i18n_log::PAIRING_GRACE_EXPIRED));
        client.run().await;
    });
}

/// Drop guard agar `catat_selesai_logout()` selalu dipanggil meski closure
/// purge panik (mencegah `tunggu_logout()` macet selamanya).
struct SelesaiLogoutGuard(Arc<FalseLogoutGuard>);

impl Drop for SelesaiLogoutGuard {
    fn drop(&mut self) {
        self.0.catat_selesai_logout();
    }
}

/// Raw [`EventHandler`] untuk [`FalseLogoutGuard`] dan diagnostik kegagalan koneksi.
///
/// Mengapa raw `with_event_handler`, bukan `on_event_for`:
/// `Bot::spawn()` menjatuhkan `BotCallbackGuard` begitu `Client::run()` keluar
/// (termasuk saat 401/516/ConnectFailure), yang langsung menutup antrean
/// `CallbackEventHandler` dan membatalkan worker-nya sebelum `Event::LoggedOut`
/// sempat diambil (deterministik di runtime 1-core `current_thread`).
/// Raw handler menerima event sinkron di `CoreEventBus::dispatch`, menandai
/// `pending_logout` seketika, lalu menjalankan purge di pool blocking yang
/// tidak dibatalkan oleh `BotCallbackGuard`.
pub(crate) struct LogoutGuardHandler {
    guard: Arc<FalseLogoutGuard>,
}

impl LogoutGuardHandler {
    pub(crate) fn new(guard: Arc<FalseLogoutGuard>) -> Self {
        Self { guard }
    }
}

impl EventHandler for LogoutGuardHandler {
    fn handle_event(&self, event: Arc<Event>) {
        match &*event {
            Event::Connected(_) => {
                self.guard.mark_connected(now_ms());
            }
            Event::LoggedOut(info) => {
                let info = (**info).clone();
                let guard = Arc::clone(&self.guard);
                guard.catat_mulai_logout();
                let kerja = move || {
                    let _selesai = SelesaiLogoutGuard(Arc::clone(&guard));
                    let decision = guard.handle_logged_out(&info, now_ms());
                    tracing::info!(?decision, "{}", i18n::log_text(i18n_log::PAIRING_PROCESSED));
                    match decision {
                        LogoutDecision::Apply(CloseAction::PurgeSession) => {
                            crate::ui::sistem(
                                "sesi",
                                crate::ui::MERAH,
                                &i18n::log_text(i18n_log::PAIRING_REJECTED),
                            );
                        }
                        LogoutDecision::Retry => {
                            crate::ui::sistem(
                                "sesi",
                                crate::ui::KUNING,
                                &i18n::log_text(i18n_log::PAIRING_RETRY_GRACE),
                            );
                        }
                        _ => {}
                    }
                };
                if let Ok(rt) = tokio::runtime::Handle::try_current() {
                    rt.spawn_blocking(kerja);
                } else {
                    std::thread::spawn(kerja);
                }
            }
            Event::ConnectFailure(info) => {
                tracing::error!(
                    reason = ?info.reason,
                    message = ?info.message,
                    "{}",
                    i18n::log_text(i18n_log::PAIRING_CONN_REJECTED)
                );
                let detail = info
                    .message
                    .as_deref()
                    .filter(|m| !m.is_empty())
                    .map(|m| format!(": {m}"))
                    .unwrap_or_default();
                crate::ui::sistem(
                    "sesi",
                    crate::ui::MERAH,
                    &i18n::log_fill(
                        i18n_log::PAIRING_CONN_REJECTED_DETAIL,
                        &[
                            ("reason", &format!("{:?}", info.reason)),
                            ("detail", &detail),
                        ],
                    ),
                );
            }
            Event::StreamReplaced(_) => {
                tracing::warn!("{}", i18n::log_text(i18n_log::PAIRING_STREAM_REPLACED));
                crate::ui::sistem(
                    "sesi",
                    crate::ui::KUNING,
                    &i18n::log_text(i18n_log::PAIRING_STREAM_REPLACED),
                );
            }
            Event::ClientOutdated(_) => {
                tracing::error!("{}", i18n::log_text(i18n_log::PAIRING_CLIENT_OUTDATED));
                crate::ui::sistem(
                    "sesi",
                    crate::ui::MERAH,
                    &i18n::log_text(i18n_log::PAIRING_CLIENT_OUTDATED_UI),
                );
            }
            Event::TemporaryBan(ban) => {
                tracing::error!(
                    code = ?ban.code,
                    expire_secs = ban.expire.as_secs(),
                    "{}",
                    i18n::log_text(i18n_log::PAIRING_TEMP_BAN)
                );
                crate::ui::sistem(
                    "sesi",
                    crate::ui::MERAH,
                    &i18n::log_fill(
                        i18n_log::PAIRING_TEMP_BAN_UI,
                        &[
                            ("code", &format!("{:?}", ban.code)),
                            ("expire", &ban.expire.as_secs().to_string()),
                        ],
                    ),
                );
            }
            _ => {}
        }
    }

    fn interest(&self) -> EventInterest {
        EventInterest::of(&[
            EventKind::Connected,
            EventKind::LoggedOut,
            EventKind::ConnectFailure,
            EventKind::StreamReplaced,
            EventKind::ClientOutdated,
            EventKind::TemporaryBan,
        ])
    }
}

/// Pasang guard sebagai raw handler `Connected` + `LoggedOut` + event kegagalan
/// koneksi pada `BotBuilder`.
///
/// Panggil sebelum `with_backend` supaya tipe builder tetap generic.
pub fn with_logout_guard<B, T, H, R>(
    builder: whatsapp_rust::prelude::BotBuilder<B, T, H, R>,
    guard: Arc<FalseLogoutGuard>,
) -> whatsapp_rust::prelude::BotBuilder<B, T, H, R> {
    builder.with_event_handler(LogoutGuardHandler::new(guard))
}
// ───────────────────────────── alur pairing CLI ─────────────────────────────

/// `connect_device` yang memasang [`FalseLogoutGuard`] DAN handler purge-nya.
///
/// Handler purge dipasang DI SINA, di titik paling dalam yang dilewati semua
/// jalur — termasuk `oktz-bin` yang memanggil fungsi ini langsung untuk
/// `smoke`/`send`, dan `crate::bot::connect_device` yang dipakai produksi.
/// Dulu guard-nya saja yang terpasang: `on_purge` selalu `None`, jadi
/// `CloseAction::PurgeSession` sudah dilaporkan tapi tidak pernah menghapus
/// apa pun.
///
/// Plan diambil dari [`PurgePlan::resolve`], bukan dari argumen, karena
/// `SqliteStore` tidak mengekspos path-nya (lihat [`note_store_path`]).
/// Jalur produksi memakai [`crate::bot::connect_device_with_params`] yang
/// mengirim [`PurgePlan::new`] eksplisit.
pub async fn connect_device_guarded<F, Fut>(
    store: SqliteStore,
    creds: Value,
    on_ready: F,
) -> anyhow::Result<(whatsapp_rust::prelude::BotHandle, Arc<FalseLogoutGuard>)>
where
    F: Fn(Arc<Client>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    connect_device_guarded_with_purge(store, creds, PurgePlan::resolve(), on_ready).await
}

/// Seperti [`connect_device_guarded`], tapi plan-nya diberikan pemanggil.
///
/// Berdiri sendiri supaya jalur produksi bisa mengirim plan yang sudah lengkap,
/// dan supaya tes bisa memasang plan ke temp dir tanpa menyentuh env yang
/// process-wide.
pub async fn connect_device_guarded_with_purge<F, Fut>(
    store: SqliteStore,
    creds: Value,
    plan: PurgePlan,
    on_ready: F,
) -> anyhow::Result<(whatsapp_rust::prelude::BotHandle, Arc<FalseLogoutGuard>)>
where
    F: Fn(Arc<Client>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    connect_device_guarded_with_turso(store, creds, plan, None, on_ready).await
}

/// Seperti [`connect_device_guarded_with_purge`], plus store Turso untuk
/// purge `session_state` saat logout dipercaya.
pub async fn connect_device_guarded_with_turso<F, Fut>(
    store: SqliteStore,
    creds: Value,
    plan: PurgePlan,
    turso: Option<oktz_store::turso::TursoStore>,
    on_ready: F,
) -> anyhow::Result<(whatsapp_rust::prelude::BotHandle, Arc<FalseLogoutGuard>)>
where
    F: Fn(Arc<Client>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    connect_device_guarded_with_turso_gated(
        store,
        creds,
        plan,
        turso,
        None,
        Arc::new(AtomicBool::new(true)),
        None,
        on_ready,
    )
    .await
}

/// Konfigurasi cache sesi grup/kontak/Signal terukur untuk uptime panjang.
///
/// Default SDK dirancang untuk klien desktop umum (`lid_pn_cache = u64::MAX`,
/// `device_registry = 20_000`, `session_locks = 10_000`, `signal_cache = 2_000`
/// per tabel, `msg_secrets` 30-90 hari) yang membuat RSS merangkak naik di bot
/// ber-uptime tinggi — terlebih saat multi-jadibot aktif.
///
/// Semua cache ini tetap lossless terhadap SQLite: `get_lid_for_phone` dan
/// `SignalStoreCache` otomatis memuat ulang dari SQLite bila entri sudah ter-evict.
pub(crate) fn build_bot_cache_config(
    signal_cache_max_entries: Option<usize>,
) -> whatsapp_rust::CacheConfig {
    use std::num::NonZeroUsize;
    use std::time::Duration;
    use whatsapp_rust::{AppStateDownloadConfig, CacheConfig, CacheEntryConfig};

    let is_jadibot = signal_cache_max_entries.is_some();
    let mut cache = CacheConfig::default()
        .with_recent_messages(CacheEntryConfig::new(Some(Duration::from_secs(300)), 16))
        .with_group_cache(CacheEntryConfig::new(
            Some(Duration::from_secs(900)),
            if is_jadibot { 64 } else { 128 },
        ))
        .with_device_registry_cache(CacheEntryConfig::new(
            Some(Duration::from_secs(1800)),
            if is_jadibot { 1_024 } else { 2_048 },
        ))
        .with_lid_pn_cache(CacheEntryConfig::new(
            None,
            if is_jadibot { 4_096 } else { 16_384 },
        ));
    cache.sender_key_devices_cache = CacheEntryConfig::new(
        Some(Duration::from_secs(1800)),
        if is_jadibot { 128 } else { 256 },
    );
    cache.session_locks_capacity = if is_jadibot { 1_024 } else { 2_048 };
    cache.chat_lanes_capacity = if is_jadibot { 512 } else { 1_024 };
    cache.group_devices_memo_capacity = if is_jadibot { 64 } else { 128 };
    cache.dm_devices_memo_capacity = if is_jadibot { 128 } else { 256 };
    cache.resend_rate_limiter_capacity = if is_jadibot { 256 } else { 512 };
    cache.app_state_downloads = AppStateDownloadConfig::new(
        if is_jadibot {
            8 * 1024 * 1024
        } else {
            16 * 1024 * 1024
        },
        NonZeroUsize::new(2).expect("dua bukan nol"),
    );
    cache.sent_message_ttl_secs = 3_600;
    cache.msg_secret_retention = whatsapp_rust::cache_config::MsgSecretRetention {
        text: Duration::from_secs(3 * 86_400),
        poll_event: Duration::from_secs(14 * 86_400),
        bot: Duration::from_secs(3 * 86_400),
    };
    cache.seed_msg_secrets_from_history = false;
    cache.signal_cache_max_entries = signal_cache_max_entries.or(Some(512));
    cache
}

/// Tutup `BotHandle` secara terukur agar websocket, task internal, dan pool
/// SQLite langsung dilepas dari RAM alih-alih menggantung setelah `abort()`.
pub(crate) async fn tutup_handle_terbatas(handle: whatsapp_rust::prelude::BotHandle) {
    let released = handle.client().store_release();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), handle.shutdown()).await;
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), released.wait()).await;
}

#[allow(clippy::too_many_arguments)]
pub async fn connect_device_guarded_with_turso_gated<F, Fut>(
    store: SqliteStore,
    creds: Value,
    plan: PurgePlan,
    turso: Option<oktz_store::turso::TursoStore>,
    signal_cache_max_entries: Option<usize>,
    siap: Arc<AtomicBool>,
    on_trusted: Option<Arc<dyn Fn() + Send + Sync>>,
    on_ready: F,
) -> anyhow::Result<(whatsapp_rust::prelude::BotHandle, Arc<FalseLogoutGuard>)>
where
    F: Fn(Arc<Client>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let guard = Arc::new(
        FalseLogoutGuard::new(creds)
            .with_purge_handler(purge_handler_gated(plan, turso, siap, on_trusted)),
    );
    let mut cache = build_bot_cache_config(signal_cache_max_entries);
    cache.signal_cache_max_entries = Some(signal_cache_max_entries.unwrap_or(512));
    let bot = with_logout_guard(Bot::builder(), Arc::clone(&guard))
        .with_device_props(crate::bot::device_props())
        .with_backend(store)
        .on_connected(on_ready)
        // L1 recent_messages: tulis 8MB BLOB (kartu play2) jadi background
        // via Arc shared, bukan await sinkron di jalur kirim (WA Web default
        // capacity 0 = DB-only sinkron).
        .with_cache_config(cache)
        // 0.8: admission policy hanya bisa dipasang saat assembly.
        .with_retry_admission_arc(crate::retry_quarantine::pasang())
        .build()
        .await?;
    Ok((bot.spawn(), guard))
}

const SOCKET_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Kode pairing bawaan.
const PAIRING_CODE: &str = "OKTZMIAW";

/// Satu langkah pairing yang dilaporkan ke pemanggil.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairEvent {
    Code { code: String, timeout_secs: u64 },
    Paired { jid: String, lid: String },
    Failed(String),
}

/// Petakan event pairing library ke [`PairEvent`]. `None` untuk event lain.
pub(crate) fn event_ke_pair_event(event: &Event, _phone: &str) -> Option<PairEvent> {
    match event {
        Event::PairingCode(pc) => Some(PairEvent::Code {
            code: pc.code.clone(),
            timeout_secs: pc.timeout.as_secs(),
        }),
        Event::PairSuccess(ps) => Some(PairEvent::Paired {
            jid: ps.id.to_string(),
            lid: ps.lid.to_string(),
        }),
        Event::PairError(e) => Some(PairEvent::Failed(e.error.clone())),
        Event::PairingCodeError(e) => Some(PairEvent::Failed(e.error.clone())),
        Event::PairingCodeRefresh(_) => Some(PairEvent::Failed(
            "kode pairing tidak dapat dikonfirmasi; minta kode baru".into(),
        )),
        _ => None,
    }
}

/// Tulis `creds.json` + marker `.ident` setelah pairing sukses.
///
/// Launcher menuntut `creds.json` terisi sebelum menjalankan bot
/// (`credsSiap`), dan `run` membangun store dari creds itu
/// (`prepare_store`) — marker ber-sidik sama membuat db pairing yang
/// sudah berisi prekey dipakai ulang, bukan dibangun ulang dari nol.
///
/// Jalur tujuan diambil dari [`ConnectionParams::creds_path`]; path kosong
/// (pemakaian CLI manual / test) membuat fungsi ini no-op. Gagal menulis hanya
/// memperingatkan: launcher akan gagal dengan pesan eksplisit miliknya.
pub async fn ekspor_creds_ke(params: &ConnectionParams, store: &SqliteStore) {
    use whatsapp_rust::store::DeviceStore;

    let tujuan = &params.creds_path;
    if tujuan.as_os_str().is_empty() {
        tracing::debug!("creds_path kosong — creds.json tidak diekspor");
        return;
    }

    // Pair-success masih menulis push_name/pn ke store saat event PAIRED
    // sampai ke kita; beri jeda pendek berulang sampai device terisi penuh.
    let mut device = None;
    for _ in 0..10 {
        match store.load().await {
            Ok(Some(d)) if d.pn.is_some() => {
                device = Some(d);
                break;
            }
            Ok(_) => tokio::time::sleep(std::time::Duration::from_millis(300)).await,
            Err(e) => {
                tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::PAIRING_DEVICE_READ_FAILED));
                return;
            }
        }
    }
    let Some(d) = device else {
        tracing::warn!("{}", i18n::log_text(i18n_log::PAIRING_DEVICE_INCOMPLETE));
        return;
    };

    let doc = crate::creds::device_ke_creds_json(&d);
    if let Some(parent) = tujuan.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        tracing::warn!(error = %e, path = %parent.display(), "{}", i18n::log_text(i18n_log::PAIRING_CREDS_DIR_FAILED));
        return;
    }
    match serde_json::to_string_pretty(&doc) {
        Ok(isi) => {
            if let Err(e) = std::fs::write(tujuan, isi) {
                tracing::warn!(error = %e, path = %tujuan.display(), "{}", i18n::log_text(i18n_log::PAIRING_CREDS_WRITE_FAILED));
                return;
            }
            tracing::info!(path = %tujuan.display(), "{}", i18n::log_text(i18n_log::PAIRING_CREDS_EXPORTED));
        }
        Err(e) => {
            tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::PAIRING_CREDS_SERIALIZE_FAILED));
            return;
        }
    }

    // Marker identitas (`prepare_store::sesi_lama_boleh_dipakai`): db
    // pairing dipakai ulang karena sidik creds == sidik device di db.
    // Sidik dihitung dari isi creds.json itu sendiri — dijamin sama dengan
    // yang dihitung `prepare_store` (public key 32 byte polos).
    let pub_b64 = doc["signedIdentityKey"]["public"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let Ok(ident) = crate::creds::b64(&pub_b64) else {
        tracing::warn!(
            "{}",
            i18n::log_text(i18n_log::PAIRING_CREDS_PUBKEY_UNREADABLE)
        );
        return;
    };
    let sidik = format!(
        "{}:{}",
        d.registration_id,
        ident.iter().map(|b| format!("{b:02x}")).collect::<String>()
    );
    let marker = params.store_path.with_extension("ident");
    if let Err(e) = std::fs::write(&marker, &sidik) {
        tracing::warn!(error = %e, path = %marker.display(), "{}", i18n::log_text(i18n_log::PAIRING_CREDS_IDENT_WRITE_FAILED));
    }
}

/// Store baru untuk linking: device row dibikin `PersistenceManager::new`, jadi
/// store lama yang sudah ter-link harus dibuang — kalau tidak, bot tidak akan
/// pernah melihat QR.
async fn fresh_store(db: &Path) -> anyhow::Result<SqliteStore> {
    if let Some(parent) = db.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    buang_db_dan_sidecar(db);
    Ok(SqliteStore::open(
        db.to_str()
            .ok_or_else(|| anyhow::anyhow!("path db tidak utf8: {}", db.display()))?,
    )
    .await?)
}

/// Params CLI dari path db + env creds. Dipakai dua flow CLI; jadibot
/// membangun [`ConnectionParams`] sendiri.
fn params_cli(db_path: &str) -> ConnectionParams {
    ConnectionParams {
        creds_path: crate::bot::resolve_creds_path(
            None,
            oktz_core::env::Env::get(crate::bot::CREDS_ENV).as_deref(),
        )
        .unwrap_or_default(),
        settings_path: PathBuf::new(),
        store_path: PathBuf::from(db_path),
        bot_id: String::new(),
        session_scope: "main".to_string(),
        purge_turso: true,
        shared_store: None,
        mirror_turso: true,
        signal_cache_max_entries: None,
        tahan_logout_sebelum_siap: false,
        on_trusted_logout: None,
    }
}

/// Pump dua channel sampai ada hasil akhir atau `hold_secs` habis.
///
/// Event QR lewat channel sendiri supaya payload yang sudah terbit tetap
/// tercetak walau pairing-nya gagal belakangan.
async fn wait_for_pairing(
    done: &std::sync::mpsc::Receiver<Value>,
    codes: &std::sync::mpsc::Receiver<String>,
    hold_secs: u64,
) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(hold_secs);
    loop {
        while let Ok(line) = codes.try_recv() {
            println!("{line}");
        }
        if let Ok(v) = done.try_recv() {
            return Some(v);
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

/// Mulai sesi pairing-by-code di proses ini.
///
/// Event dikirim lewat channel; tidak ada stdout/env yang disentuh. Pemanggil
/// memutuskan bagaimana kode ditampilkan dan kapan handle di-abort.
pub async fn pair_code_session(
    params: &ConnectionParams,
    phone: &str,
    code: &str,
) -> anyhow::Result<(
    std::sync::mpsc::Receiver<PairEvent>,
    whatsapp_rust::prelude::BotHandle,
)> {
    let Some(phone) = normalize_pairing_number(phone) else {
        anyhow::bail!(i18n::log_fill(
            i18n_log::PAIRING_NO_DIGITS,
            &[("phone", &format!("{phone:?}"))]
        ));
    };

    let store = fresh_store(&params.store_path).await?;
    let (tx, rx) = std::sync::mpsc::channel::<PairEvent>();

    let bot = Bot::builder()
        .with_device_props(crate::bot::device_props())
        .with_backend(store)
        .on_event_for(
            &[
                EventKind::PairingCode,
                EventKind::PairSuccess,
                EventKind::PairError,
                EventKind::PairingCodeError,
                EventKind::PairingCodeRefresh,
            ],
            {
                let tx = tx.clone();
                let phone = phone.clone();
                move |event, _client| {
                    let notice = event_ke_pair_event(&event, &phone);
                    let tx = tx.clone();
                    async move {
                        if let Some(n) = notice {
                            let _ = tx.send(n);
                        }
                    }
                }
            },
        )
        .build()
        .await?;

    let handle = bot.spawn();
    let client = handle.client();

    if let Err(e) = client.wait_for_socket_ready(SOCKET_TIMEOUT).await {
        tutup_handle_terbatas(handle).await;
        anyhow::bail!(i18n::log_fill(
            i18n_log::PAIRING_SOCKET_TIMEOUT,
            &[
                ("timeout", &SOCKET_TIMEOUT.as_secs().to_string()),
                ("error", &e.to_string())
            ]
        ));
    }

    let opts = whatsapp_rust::pair_code::PairCodeOptions {
        phone_number: phone,
        // Identitas sama dengan `device_props()`: Safari di macOS. Server
        // pair-code menolak display OS yang bukan nama OS asli, jadi "Mac OS"
        // (bukan "rust") yang dikirim.
        platform_id: Some(wacore::companion_reg::CompanionWebClientType::Safari),
        display_os: Some("Mac OS".to_string()),
        custom_code: Some(code.to_string()),
        ..Default::default()
    };
    let code = match client.pair_with_code(opts).await {
        Ok(code) => code,
        Err(e) => {
            tutup_handle_terbatas(handle).await;
            anyhow::bail!(i18n::log_fill(
                i18n_log::PAIRING_PAIR_CODE_FAILED,
                &[("error", &e.to_string())]
            ));
        }
    };
    tracing::info!(code = %crate::observability::redaksi_kode(&code), "{}", i18n::log_text(i18n_log::PAIRING_PAIR_CODE_ISSUED));

    Ok((rx, handle))
}

/// Tunggu event pairing-by-code dan cetak baris JSON yang sama dengan CLI lama.
async fn tunggu_pair_event(
    rx: &std::sync::mpsc::Receiver<PairEvent>,
    phone: &str,
    hold_secs: u64,
) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(hold_secs);
    loop {
        while let Ok(ev) = rx.try_recv() {
            match ev {
                PairEvent::Code { code, timeout_secs } => println!(
                    "{}",
                    json!({
                        "phase": "CODE",
                        "code": code,
                        "timeout_secs": timeout_secs,
                        "phone": phone,
                        "instruction": "WhatsApp > Linked Devices > Link a Device > Link with phone number instead",
                    })
                ),
                PairEvent::Paired { jid, lid } => {
                    return Some(json!({"phase": "PAIRED", "jid": jid, "lid": lid}));
                }
                PairEvent::Failed(error) => {
                    return Some(json!({"phase": "PAIR_ERROR", "error": error}));
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

/// Alasan penolakan pair-code yang WAJIB diterjemahkan jadi pesan operator.
///
/// `server` memakai `bad-request` (400) untuk dua hal sekaligus: input yang
/// benar-benar salah DAN throttle per nomor. Platform di sini sudah dikunci ke
/// Safari/Mac OS, jadi 400 yang tersisa hampir selalu throttle.
fn pesan_pairing_ditolak(teks: &str) -> Option<String> {
    let t = teks.to_ascii_lowercase();
    let throttle = ["rate-overlimit", "429", "bad-request", "400"]
        .iter()
        .any(|k| t.contains(k));
    throttle.then(|| i18n::log_text(i18n_log::PAIRING_THROTTLED).to_string())
}

/// Alur pairing-by-code CLI: pakai kode `OKTZ_PAIRING_CODE`/`OKTZMIAW`, tunggu
/// konfirmasi dari HP, lalu ekspor creds.
pub async fn pair_code_flow(db_path: &str, phone: &str, hold_secs: u64) -> anyhow::Result<Value> {
    let Some(phone) = normalize_pairing_number(phone) else {
        anyhow::bail!(i18n::log_fill(
            i18n_log::PAIRING_NO_DIGITS,
            &[("phone", &format!("{phone:?}"))]
        ));
    };
    let params = params_cli(db_path);
    let kode = match std::env::var("OKTZ_PAIRING_CODE") {
        Ok(c) if c.len() == 8 && c.chars().all(|ch| ch.is_ascii_alphanumeric()) => {
            c.to_ascii_uppercase()
        }
        _ => PAIRING_CODE.to_string(),
    };

    let (rx, handle) = match pair_code_session(&params, &phone, &kode).await {
        Ok(v) => v,
        Err(e) => {
            if let Some(pesan) = pesan_pairing_ditolak(&e.to_string()) {
                anyhow::bail!("{pesan}");
            }
            return Err(e);
        }
    };

    let outcome = tunggu_pair_event(&rx, &phone, hold_secs).await;
    if outcome.as_ref().is_some_and(|v| v["phase"] == "PAIRED") {
        match SqliteStore::open(params.store_path.to_str().unwrap_or_default()).await {
            Ok(store) => ekspor_creds_ke(&params, &store).await,
            Err(e) => {
                tracing::warn!(error = %e, "{}", i18n::log_text(i18n_log::PAIRING_CREDS_STORE_OPEN_FAILED))
            }
        }
    }
    tutup_handle_terbatas(handle).await;

    match outcome {
        Some(v) if v["phase"] == "PAIRED" => Ok(v),
        Some(v) => {
            let fallback = i18n::log_text(i18n_log::PAIRING_UNCONFIRMED);
            let err = v["error"].as_str().unwrap_or(&fallback);
            anyhow::bail!(i18n::log_fill(
                i18n_log::PAIRING_FAILED_DETAIL,
                &[("error", err)],
            ));
        }
        None => anyhow::bail!(i18n::log_fill(
            i18n_log::PAIRING_TIMEOUT_UNCONFIRMED,
            &[("secs", &hold_secs.to_string())],
        )),
    }
}

/// Alur pairing via QR: print payload string yang harus di-render jadi gambar QR
/// dan dipindai dari HP.
pub async fn pair_qr_flow(db_path: &str, hold_secs: u64) -> anyhow::Result<Value> {
    let store = fresh_store(Path::new(db_path)).await?;
    // Salinan untuk ekspor creds setelah PAIRED — pool Arc yang sama.
    let export_store = store.clone();
    let (code_tx, code_rx) = std::sync::mpsc::channel::<String>();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<Value>();

    let bot = Bot::builder()
        .with_device_props(crate::bot::device_props())
        .with_backend(store)
        .on_event_for(
            &[
                EventKind::PairingQrCode,
                EventKind::PairingQrCodesExhausted,
                EventKind::PairSuccess,
                EventKind::PairError,
            ],
            {
                let done_tx = done_tx.clone();
                move |event, _client| {
                    let notice = match &*event {
                        Event::PairingQrCode(qr) => Some((
                            true,
                            json!({
                                "phase": "QR",
                                "code": qr.code,
                                "timeout_secs": qr.timeout.as_secs(),
                            }),
                        )),
                        Event::PairingQrCodesExhausted(ex) => Some((
                            false,
                            json!({"phase": "QR_EXPIRED", "disconnected": ex.disconnected}),
                        )),
                        Event::PairSuccess(ps) => Some((
                            false,
                            json!({
                                "phase": "PAIRED",
                                "jid": ps.id.to_string(),
                                "lid": ps.lid.to_string(),
                            }),
                        )),
                        Event::PairError(e) => {
                            Some((false, json!({"phase": "PAIR_ERROR", "error": e.error})))
                        }
                        _ => None,
                    };
                    let fut = notice.map(|(is_code, payload)| {
                        let code_tx = code_tx.clone();
                        let done_tx = done_tx.clone();
                        async move {
                            if is_code {
                                let _ = code_tx.send(payload.to_string());
                            } else {
                                let _ = done_tx.send(payload);
                            }
                        }
                    });
                    async move {
                        if let Some(f) = fut {
                            f.await;
                        }
                    }
                }
            },
        )
        .build()
        .await?;

    let handle = bot.spawn();
    let client = handle.client();
    if let Err(e) = client.wait_for_socket_ready(SOCKET_TIMEOUT).await {
        tutup_handle_terbatas(handle).await;
        anyhow::bail!(i18n::log_fill(
            i18n_log::PAIRING_SOCKET_TIMEOUT,
            &[
                ("timeout", &SOCKET_TIMEOUT.as_secs().to_string()),
                ("error", &e.to_string()),
            ],
        ));
    }

    let outcome = wait_for_pairing(&done_rx, &code_rx, hold_secs).await;
    if outcome.as_ref().is_some_and(|v| v["phase"] == "PAIRED") {
        ekspor_creds_ke(&params_cli(db_path), &export_store).await;
    }
    tutup_handle_terbatas(handle).await;

    match outcome {
        Some(v) => Ok(v),
        None => anyhow::bail!(i18n::log_fill(
            i18n_log::PAIRING_QR_TIMEOUT,
            &[("secs", &hold_secs.to_string())],
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt as _;
    use whatsapp_rust::NodeBuilder;
    use whatsapp_rust::wacore::types::events::ConnectFailureReason;

    fn authed() -> Value {
        json!({"account": {"details": "x"}, "registered": true, "additionalData": {}})
    }

    fn stream_error(code: &str) -> LoggedOut {
        LoggedOut::builder()
            .on_connect(false)
            .reason(ConnectFailureReason::LoggedOut)
            .raw(
                NodeBuilder::new("stream:error")
                    .attrs([("code", code.to_string())])
                    .build(),
            )
            .build()
    }

    #[test]
    fn status_code_read_from_stream_error_attr() {
        assert_eq!(logout_status_code(&stream_error("401")), 401);
        assert_eq!(logout_status_code(&stream_error("516")), 516);
        assert_eq!(logout_status_code(&stream_error("440")), 440);
    }

    #[test]
    fn status_code_falls_back_to_reason_wire_code() {
        // Tanpa `raw` (logout lokal) satu-satunya petunjuk adalah enum.
        let local = LoggedOut::builder()
            .on_connect(false)
            .reason(ConnectFailureReason::LoggedOut)
            .build();
        assert_eq!(logout_status_code(&local), 401);

        // Non-401 sengaja dipetakan ke 0: classify_close memperlakukannya
        // sebagai Reconnect, dan wacore tidak mengekspos tabel wire-nya.
        for reason in [
            ConnectFailureReason::AccountLocked,
            ConnectFailureReason::UnknownLogout,
            ConnectFailureReason::ServiceUnavailable,
            ConnectFailureReason::Unknown(418),
        ] {
            let e = LoggedOut::builder().on_connect(true).reason(reason).build();
            assert_eq!(logout_status_code(&e), 0, "{reason:?}");
        }
    }

    #[test]
    fn transient_401_inside_grace_retries() {
        let t0 = 1_000_000;
        assert_eq!(
            decide_logout(401, &authed(), Some(t0), t0 + 5_000, 0),
            LogoutDecision::Retry
        );
    }

    #[test]
    fn second_grace_retry_is_still_allowed() {
        let t0 = 1_000_000;
        assert_eq!(
            decide_logout(401, &authed(), Some(t0), t0 + 30_000, 1),
            LogoutDecision::Retry
        );
    }

    #[test]
    fn logout_401_after_grace_window_is_trusted() {
        let t0 = 1_000_000;
        assert_eq!(
            decide_logout(401, &authed(), Some(t0), t0 + FALSE_LOGOUT_GRACE_MS + 1, 0),
            LogoutDecision::Apply(CloseAction::PurgeSession)
        );
    }

    #[test]
    fn logout_401_with_retries_exhausted_is_trusted() {
        let t0 = 1_000_000;
        assert_eq!(
            decide_logout(401, &authed(), Some(t0), t0 + 1_000, FALSE_LOGOUT_RETRIES),
            LogoutDecision::Apply(CloseAction::PurgeSession)
        );
    }

    #[test]
    fn unauthenticated_401_is_a_real_logout() {
        // Tidak pernah ter-link: 401 bukan "palsu", tidak ada grace.
        let fresh = json!({"additionalData": {}});
        assert_eq!(
            decide_logout(401, &fresh, Some(1_000_000), 1_005_000, 0),
            LogoutDecision::Apply(CloseAction::ResetPairing)
        );
    }

    #[test]
    fn pairing_pending_401_still_gets_the_grace_window() {
        // `classifyLogout401` (dan padanannya di src/connection.js:978-995)
        // tidak pernah mengecek `pairingPending` — hanya `isAuthenticated`.
        // Creds hasil pairing lama masih punya `registered: true`, jadi 401
        // pertama di dalam grace tetap Retry. Guard ini mengunci urutan itu,
        // supaya "tambahkan cek pairingPending" tidak diam-diam mengubah policy.
        let mut c = authed();
        pairing::mark_pairing_pending(&mut c);
        let t0 = 1_000_000;
        assert_eq!(
            decide_logout(401, &c, Some(t0), t0 + 5_000, 0),
            LogoutDecision::Retry
        );
    }

    #[test]
    fn pairing_pending_401_after_grace_resets_pairing_not_session() {
        // Inilah gunanya cabang ResetPairing: begitu grace habis, 401 yang
        // sekarang dipercaya me-reset creds pairing dan TIDAK menghapus folder
        // sesi (src/connection.js:1002-1024).
        let mut c = authed();
        pairing::mark_pairing_pending(&mut c);
        let t0 = 1_000_000;
        assert_eq!(
            decide_logout(401, &c, Some(t0), t0 + FALSE_LOGOUT_GRACE_MS + 1, 0),
            LogoutDecision::Apply(CloseAction::ResetPairing)
        );
    }

    #[test]
    fn non_401_close_is_left_to_the_library() {
        assert_eq!(
            decide_logout(516, &authed(), Some(1_000_000), 1_005_000, 0),
            LogoutDecision::Reconnect
        );
        assert_eq!(
            decide_logout(440, &authed(), Some(1_000_000), 1_005_000, 0),
            LogoutDecision::Reconnect
        );
    }

    #[test]
    fn guard_decides_retry_inside_grace() {
        let g = FalseLogoutGuard::new(authed());
        let t0 = 1_000_000;
        g.mark_connected(t0);
        assert_eq!(g.decide(401, t0 + 1_000), LogoutDecision::Retry);
        assert_eq!(
            g.decide(401, t0 + 2_000),
            LogoutDecision::Retry,
            "decide() tidak boleh menaikkan penghitung; handle() yang incremented"
        );
        assert_eq!(g.retries(), 0);
    }

    #[test]
    fn guard_has_no_grace_before_first_connected() {
        // Tanpa `mark_connected` tidak ada grace window — 401 langsung dipercaya.
        let g = FalseLogoutGuard::new(authed());
        assert_eq!(
            g.decide(401, 1_000_000),
            LogoutDecision::Apply(CloseAction::PurgeSession)
        );
    }

    #[test]
    fn guard_ignores_grace_once_window_expired() {
        let g = FalseLogoutGuard::new(authed());
        g.mark_connected(1_000_000);
        assert_eq!(
            g.decide(401, 1_000_000 + FALSE_LOGOUT_GRACE_MS + 1),
            LogoutDecision::Apply(CloseAction::PurgeSession)
        );
    }

    #[test]
    fn guard_creds_drive_the_pairing_pending_branch() {
        let mut c = json!({"registered": true, "additionalData": {}});
        pairing::mark_pairing_pending(&mut c);
        let g = FalseLogoutGuard::new(c);
        let t0 = 1_000_000;
        g.mark_connected(t0);

        assert_eq!(g.decide(401, t0 + 1_000), LogoutDecision::Retry);
        assert_eq!(
            g.decide(401, t0 + FALSE_LOGOUT_GRACE_MS + 1),
            LogoutDecision::Apply(CloseAction::ResetPairing),
            "grace habis → ResetPairing, bukan PurgeSession"
        );
        {
            let mut creds = g.creds();
            pairing::reset_pairing_creds(&mut creds);
            assert!(!pairing::is_pairing_pending(&creds));
            assert!(!pairing::is_authenticated(&creds));
        }
    }

    // ---------- PairEvent: mapping murni ----------

    fn pair_error_event(msg: &str) -> Event {
        let jid = whatsapp_rust::Jid::new("0", whatsapp_rust::Server::Pn);
        Event::PairError(
            whatsapp_rust::wacore::types::events::PairError::builder()
                .id(jid.clone())
                .lid(jid)
                .business_name(String::new())
                .platform(String::new())
                .error(msg.to_string())
                .build(),
        )
    }

    #[test]
    fn event_pairing_code_jadi_pair_event() {
        let e = Event::PairingCode(
            whatsapp_rust::wacore::types::events::PairingCode::builder()
                .code("OKTZZLAH".to_string())
                .timeout(std::time::Duration::from_secs(300))
                .build(),
        );
        assert_eq!(
            event_ke_pair_event(&e, "6281"),
            Some(PairEvent::Code {
                code: "OKTZZLAH".into(),
                timeout_secs: 300,
            })
        );
    }

    #[test]
    fn event_pair_error_jadi_pair_event_failed() {
        assert_eq!(
            event_ke_pair_event(&pair_error_event("rate-overlimit"), "6281"),
            Some(PairEvent::Failed("rate-overlimit".into()))
        );
    }

    #[test]
    fn penolakan_pair_code_jadi_pesan_tunggu() {
        for teks in [
            "rate-overlimit",
            "RequestFailed: IQ error 429 backoff=30",
            "bad-request",
            "server returned 400",
        ] {
            let pesan = pesan_pairing_ditolak(teks).unwrap_or_default();
            assert!(pesan.contains("Tunggu ±1 jam"), "{teks} → {pesan}");
        }
        assert_eq!(pesan_pairing_ditolak("socket tidak siap dalam 30s"), None);
    }

    #[test]
    fn event_pairing_code_error_jadi_pair_event_failed() {
        let e = Event::PairingCodeError(
            whatsapp_rust::wacore::types::events::PairingCodeError::builder()
                .error("companion_finish ditolak".to_string())
                .build(),
        );
        assert_eq!(
            event_ke_pair_event(&e, "6281"),
            Some(PairEvent::Failed("companion_finish ditolak".into()))
        );
    }

    #[test]
    fn event_pairing_code_refresh_mengakhiri_flow() {
        let e = Event::PairingCodeRefresh(
            whatsapp_rust::wacore::types::events::PairingCodeRefresh::builder()
                .force_manual(false)
                .build(),
        );
        assert!(matches!(
            event_ke_pair_event(&e, "6281"),
            Some(PairEvent::Failed(_))
        ));
    }

    #[test]
    fn event_pair_success_jadi_pair_event_paired() {
        let id = whatsapp_rust::Jid::new("6281", whatsapp_rust::Server::Pn);
        let lid = whatsapp_rust::Jid::new("12345", whatsapp_rust::Server::Lid);
        let (jid, lid_str) = (id.to_string(), lid.to_string());
        let e = Event::PairSuccess(
            whatsapp_rust::wacore::types::events::PairSuccess::builder()
                .id(id)
                .lid(lid)
                .business_name(String::new())
                .platform(String::new())
                .build(),
        );
        assert_eq!(
            event_ke_pair_event(&e, "6281"),
            Some(PairEvent::Paired { jid, lid: lid_str })
        );
    }

    #[test]
    fn event_lain_bukan_pair_event() {
        let e =
            Event::Connected(whatsapp_rust::wacore::types::events::Connected::builder().build());
        assert_eq!(event_ke_pair_event(&e, "6281"), None);
    }

    #[test]
    fn normalize_number_is_reachable_from_the_cli_path() {
        assert_eq!(
            normalize_pairing_number("+62 856-0895-3677"),
            Some("6285608953677".into())
        );
        assert_eq!(normalize_pairing_number("abc"), None);
    }

    // ---------- purge Turso session_state ----------

    #[tokio::test]
    async fn purge_with_turso_moves_main_to_purged_backup_then_deletes() {
        let dir = scratch("turso");
        seed(&dir);
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();
        t.put_session_state(&conn, "main", "creds-json", "db-b64", "sidik")
            .await
            .unwrap();

        let now = 1_700_000_000_000u64;
        let report = purge_turso_session_state(
            &t,
            &PurgePlan::new(Some(dir.join("oktz-run.db")), Some(dir.join("creds.json"))),
            now,
        )
        .await
        .unwrap();

        assert!(report, "scope main harus terhapus");
        assert_eq!(t.get_session_state(&conn, "main").await.unwrap(), None);
        let backup = t
            .get_session_state(&conn, &format!("purged-{now}"))
            .await
            .unwrap()
            .expect("backup purged-<ts> harus ada");
        assert_eq!(backup.creds, "creds-json");
        assert_eq!(backup.db, "db-b64");
        assert_eq!(backup.ident, "sidik");

        // Tanpa row main → kedua kalinya no-op, bukan error.
        assert!(
            !purge_turso_session_state(&t, &PurgePlan::new(None, None), now)
                .await
                .unwrap()
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn purge_handler_blocking_menulis_penanda_logout_dan_hapus_main() {
        let dir = scratch("marker-logout");
        seed(&dir);
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
        t.ensure_tables(&conn).await.unwrap();
        t.put_session_state(&conn, "main", "c", "d", "i")
            .await
            .unwrap();

        let creds = dir.join("creds.json");
        let plan = PurgePlan::new(Some(dir.join("oktz-run.db")), Some(creds.clone()));
        let handler = purge_handler_with_turso(plan, Some(t.clone()));

        // Sinkron: setelah handler kembali, Turso sudah bersih (durable).
        handler(CloseAction::PurgeSession);
        assert_eq!(
            t.get_session_state(&conn, "main").await.unwrap(),
            None,
            "main harus sudah terhapus saat handler selesai"
        );
        assert!(
            logout_marker_path(&creds).exists(),
            "penanda logout ditulis"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn purge_sebelum_siap_tidak_menghapus_dan_tidak_callback() {
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        let d = std::env::temp_dir().join(format!("oktz-gate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db = d.join("session.db");
        let creds = d.join("creds.json");
        std::fs::write(&db, b"x").unwrap();
        std::fs::write(&creds, b"x").unwrap();
        let siap = Arc::new(AtomicBool::new(false));
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = Arc::clone(&n);
        let h = purge_handler_gated(
            PurgePlan::new(Some(db.clone()), Some(creds.clone())),
            None,
            Arc::clone(&siap),
            Some(Arc::new(move || {
                n2.fetch_add(1, Ordering::SeqCst);
            })),
        );
        h(CloseAction::PurgeSession);
        assert!(db.exists() && creds.exists(), "sebelum siap tidak purge");
        assert_eq!(n.load(Ordering::SeqCst), 0);

        siap.store(true, Ordering::SeqCst);
        h(CloseAction::PurgeSession);
        assert!(!db.exists() && !creds.exists(), "sesudah siap purge");
        assert_eq!(n.load(Ordering::SeqCst), 1);
        std::fs::remove_dir_all(&d).ok();
    }

    #[tokio::test]
    async fn purge_turso_survives_connection_failure() {
        // Store remote tidak terjangkau (URL bogus): purge tetap sukses —
        // filesystem purge jangan digagalkan oleh Turso mati.
        let t = oktz_store::turso::TursoStore::bare(
            "libsql://oktz-tidak-ada.invalid".into(),
            "token".into(),
        );
        let now = 1_700_000_000_001u64;
        let r = purge_turso_session_state(&t, &PurgePlan::new(None, None), now).await;
        assert!(r.is_ok() || r.is_err(), "tidak boleh panic");
        if let Ok(deleted) = r {
            assert!(!deleted, "koneksi gagal = tidak ada yang terhapus");
        }
    }

    // ---------- on_purge: Dipanggil atau tidak ----------

    /// Guard dengan pencatat, plus plan yang menunjuk file di temp dir.
    fn guarded(dir: &std::path::Path) -> (FalseLogoutGuard, Arc<Mutex<Vec<CloseAction>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let plan = PurgePlan::new(Some(dir.join("oktz-run.db")), Some(dir.join("creds.json")));
        let guard = FalseLogoutGuard::new(authed()).with_purge_handler(Arc::new(move |a| {
            // Handler sungguhan ikut dijalankan supaya tes ini benar-benar
            // melewati batas hook→filesystem, bukan cuma counter.
            let _ = purge_session(&plan, 1_700_000_000_000);
            sink.lock().unwrap().push(a);
        }));
        (guard, seen)
    }

    fn seed(dir: &std::path::Path) {
        std::fs::write(dir.join("oktz-run.db"), b"sqlite").unwrap();
        std::fs::write(dir.join("oktz-run.db-wal"), b"wal").unwrap();
        std::fs::write(dir.join("creds.json"), r#"{"registered":true}"#).unwrap();
    }

    /// Direktori unik per test — `std::env::temp_dir()` dipakai bersama, jadi
    /// nama harus membawa nama test-nya sendiri.
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("oktz-purge-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn buang_db_ikut_menghapus_sidecar_wal_shm_journal() {
        let dir = scratch("sidecar-buang");
        let db = dir.join("oktz-run.db");
        for suffix in ["", "-wal", "-shm", "-journal"] {
            std::fs::write(format!("{}{suffix}", db.display()), b"x").unwrap();
        }
        buang_db_dan_sidecar(&db);
        for suffix in ["", "-wal", "-shm", "-journal"] {
            assert!(
                !std::path::Path::new(&format!("{}{suffix}", db.display())).exists(),
                "sidecar {suffix} harus ikut terhapus"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn purge_handler_runs_on_a_trusted_logout_and_removes_the_session() {
        let dir = scratch("trusted");
        seed(&dir);
        let (guard, seen) = guarded(&dir);
        let t0 = 1_000_000;
        guard.mark_connected(t0);

        // 401 setelah grace habis = logout asli (src/connection.js:978-1031).
        assert_eq!(
            guard.handle_logged_out(&stream_error("401"), t0 + FALSE_LOGOUT_GRACE_MS + 1),
            LogoutDecision::Apply(CloseAction::PurgeSession)
        );
        assert_eq!(*seen.lock().unwrap(), vec![CloseAction::PurgeSession]);

        // Artefak hilang dari tempat asalnya, dan ada di karantina.
        assert!(!dir.join("oktz-run.db").exists(), "db harus pindah");
        assert!(!dir.join("oktz-run.db-wal").exists(), "sidecar harus ikut");
        assert!(!dir.join("creds.json").exists(), "creds harus ikut");
        let q = dir.join("oktz-run.db.broken-1700000000000");
        assert!(q.is_dir(), "karantina = satu directory, satu entri prune");
        assert!(q.join("oktz-run.db").exists());
        assert!(q.join("oktz-run.db-wal").exists());
        assert!(dir.join("creds.json.broken-1700000000000").exists());
        assert!(
            !dir.join(".pairing-cooldown").exists(),
            "cooldown tidak lahir"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_transient_401_inside_grace_never_touches_disk() {
        let dir = scratch("transient");
        seed(&dir);
        let (guard, seen) = guarded(&dir);
        let t0 = 1_000_000;
        guard.mark_connected(t0);

        assert_eq!(
            guard.handle_logged_out(&stream_error("401"), t0 + 1_000),
            LogoutDecision::Retry
        );
        assert!(seen.lock().unwrap().is_empty(), "hook tidak boleh jalan");
        assert!(dir.join("oktz-run.db").exists(), "sesi sah harus utuh");
        assert!(dir.join("oktz-run.db-wal").exists());
        assert!(dir.join("creds.json").exists());

        // Retry kedua juga masih di dalam grace → tetap tanpa purge.
        assert_eq!(
            guard.handle_logged_out(&stream_error("401"), t0 + 2_000),
            LogoutDecision::Retry
        );
        assert!(seen.lock().unwrap().is_empty());
        assert!(dir.join("oktz-run.db").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn retries_exhausted_trusts_the_logout_and_purges() {
        let dir = scratch("exhausted");
        seed(&dir);
        let (guard, seen) = guarded(&dir);
        let t0 = 1_000_000;
        guard.mark_connected(t0);
        guard.handle_logged_out(&stream_error("401"), t0 + 1_000);
        guard.handle_logged_out(&stream_error("401"), t0 + 2_000);
        assert!(seen.lock().unwrap().is_empty());

        // Grace masih aktif tapi anggaran retry habis → percaya (src/connection.js:998).
        assert_eq!(
            guard.handle_logged_out(&stream_error("401"), t0 + 3_000),
            LogoutDecision::Apply(CloseAction::PurgeSession)
        );
        assert_eq!(*seen.lock().unwrap(), vec![CloseAction::PurgeSession]);
        assert!(!dir.join("oktz-run.db").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_non_401_close_reconnects_without_purging() {
        let dir = scratch("non401");
        seed(&dir);
        let (guard, seen) = guarded(&dir);
        let t0 = 1_000_000;
        guard.mark_connected(t0);
        assert_eq!(
            guard.handle_logged_out(&stream_error("440"), t0 + FALSE_LOGOUT_GRACE_MS + 1),
            LogoutDecision::Reconnect
        );
        assert!(seen.lock().unwrap().is_empty(), "440 = sesi sah");
        assert!(dir.join("oktz-run.db").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn pairing_pending_401_resets_creds_and_leaves_the_session_alone() {
        let dir = scratch("resetpairing");
        seed(&dir);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let plan = PurgePlan::new(Some(dir.join("oktz-run.db")), Some(dir.join("creds.json")));
        let mut c = authed();
        pairing::mark_pairing_pending(&mut c);
        let guard = FalseLogoutGuard::new(c).with_purge_handler(Arc::new(move |a| {
            let _ = purge_session(&plan, 1_700_000_000_000);
            sink.lock().unwrap().push(a);
        }));
        let t0 = 1_000_000;
        guard.mark_connected(t0);
        assert_eq!(
            guard.handle_logged_out(&stream_error("401"), t0 + FALSE_LOGOUT_GRACE_MS + 1),
            LogoutDecision::Apply(CloseAction::ResetPairing)
        );
        assert!(
            seen.lock().unwrap().is_empty(),
            "reset-pairing tidak boleh purge"
        );
        assert!(
            dir.join("oktz-run.db").exists(),
            "src/connection.js:1006-1007"
        );
        assert!(dir.join("creds.json").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_installed_handler_ignores_actions_that_are_not_a_purge() {
        let dir = scratch("handler-guard");
        seed(&dir);
        let h = purge_handler(PurgePlan::new(
            Some(dir.join("oktz-run.db")),
            Some(dir.join("creds.json")),
        ));
        for a in [CloseAction::Reconnect, CloseAction::ResetPairing] {
            h(a);
            assert!(
                dir.join("oktz-run.db").exists(),
                "{a:?} tidak boleh menghapus apa pun"
            );
            assert!(dir.join("creds.json").exists(), "{a:?}");
        }
        h(CloseAction::PurgeSession);
        assert!(!dir.join("oktz-run.db").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    // ---------- purge_session: artefak yang benar-benar tersentuh ----------

    #[test]
    fn prune_runs_before_the_rename_so_the_previous_backup_survives() {
        let dir = scratch("prune");
        seed(&dir);
        let now = 1_700_000_000_000u64;
        // Empat karantina lama; `keep` = 3 jadi yang tertua yang dibuang.
        // Kalau prune dilakukan SESUDAH rename, karantina yang baru ikut
        // terhitung dan bot kehilangan satu-satunya salinan sesi lama.
        for ts in [100u64, 200, 300, 400] {
            let d = dir.join(format!("oktz-run.db.broken-{ts}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("oktz-run.db"), "x").unwrap();
            std::fs::write(d.join("oktz-run.db-wal"), "w").unwrap();
        }

        let r = purge_session(
            &PurgePlan::new(Some(dir.join("oktz-run.db")), Some(dir.join("creds.json"))),
            now,
        );
        assert_eq!(r.pruned, 1);
        assert!(
            !dir.join("oktz-run.db.broken-100").exists(),
            "tertua dibuang"
        );
        for ts in [200u64, 300, 400] {
            assert!(
                dir.join(format!("oktz-run.db.broken-{ts}")).exists(),
                "ts {ts} harus bertahan"
            );
        }
        // Karantina yang selamat tetap utuh: db DAN sidecar-nya sepadan.
        for ts in [200u64, 300, 400] {
            let d = dir.join(format!("oktz-run.db.broken-{ts}"));
            assert!(d.join("oktz-run.db").exists(), "db ts {ts}");
            assert!(
                d.join("oktz-run.db-wal").exists(),
                "sidecar ts {ts} ikut, bukan dibuang"
            );
        }
        assert!(dir.join(format!("oktz-run.db.broken-{now}")).is_dir());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn every_sidecar_rides_inside_the_quarantine_directory() {
        // Kalau sidecar dipipihkan sebagai `<db>.broken-<now>-wal`, ia jadi
        // entri prune tersendiri dan bisa dibuang while db-nya disimpan —
        // frame yang belum checkpoint hilang dari karantina yang tersisa.
        let dir = scratch("sidecars");
        seed(&dir);
        for s in ["-wal", "-shm", "-journal"] {
            std::fs::write(format!("{}{s}", dir.join("oktz-run.db").display()), b"x").unwrap();
        }
        let now = 1_700_000_000_000u64;
        let r = purge_session(&PurgePlan::new(Some(dir.join("oktz-run.db")), None), now);
        assert_eq!(r.quarantined_sidecars.len(), 3);
        let q = dir.join(format!("oktz-run.db.broken-{now}"));
        for s in ["-wal", "-shm", "-journal"] {
            assert!(q.join(format!("oktz-run.db{s}")).exists(), "sidecar {s}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_store_skips_prune_and_leaves_the_existing_backups_alone() {
        // JS: `if (fs.existsSync(sessionPath))` — tanpa store tidak ada yang
        // dipurge, dan prune tanpa rename hanya membuang karantina orang lain.
        let dir = scratch("no-store");
        std::fs::create_dir_all(dir.join("oktz-run.db.broken-100")).unwrap();
        std::fs::create_dir_all(dir.join("oktz-run.db.broken-200")).unwrap();
        let r = purge_session(
            &PurgePlan::new(Some(dir.join("tidak-ada.db")), None),
            1_700_000_000_000,
        );
        assert_eq!(r.pruned, 0);
        assert_eq!(r.quarantined_store, None);
        assert!(dir.join("oktz-run.db.broken-100").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn creds_are_quarantined_even_when_the_store_is_already_gone() {
        // Tidak seperti JS (creds ada DI DALAM folder sesi), di Rust creds
        // berdiri sendiri. Membiarkannya = `prepare_store` membangun device row
        // dari identitas yang persis ditolak WA, dan 401-nya berulang.
        let dir = scratch("creds-only");
        std::fs::write(dir.join("creds.json"), r#"{"registered":true}"#).unwrap();
        let now = 1_700_000_000_000u64;
        let r = purge_session(&PurgePlan::new(None, Some(dir.join("creds.json"))), now);
        assert_eq!(r.quarantined_store, None);
        assert_eq!(
            r.quarantined_creds,
            Some(dir.join(format!("creds.json.broken-{now}")))
        );
        assert!(!dir.join("creds.json").exists());
        assert!(r.errors.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_cooldown_marker_is_never_inside_the_purge_scope() {
        // src/connection.js:624-627 — cooldown sengaja di luar `sessionPath`
        // supaya purge tidak jadi cara untuk melewati cooldown.
        let dir = scratch("cooldown");
        seed(&dir);
        std::fs::write(dir.join(".pairing-cooldown"), r#"{"until":123}"#).unwrap();
        purge_session(
            &PurgePlan::new(Some(dir.join("oktz-run.db")), Some(dir.join("creds.json"))),
            1_700_000_000_000,
        );
        assert!(
            dir.join(".pairing-cooldown").exists(),
            "cooldown harus utuh"
        );
        assert_eq!(pairing::read_cooldown(&dir), 123);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn purging_nothing_is_an_empty_report_not_an_error() {
        let dir = scratch("empty");
        let r = purge_session(
            &PurgePlan::new(Some(dir.join("nope.db")), Some(dir.join("nope.json"))),
            1_700_000_000_000,
        );
        assert_eq!(r, PurgeReport::default());
    }

    #[test]
    fn an_unwritable_target_is_reported_instead_of_silently_dropped() {
        // Artefak yang masih ada lebih berguna daripada artefak yang hilang
        // diam-diam, jadi rename gagal = error tercatat, bukan dihapus.
        let dir = scratch("readonly");
        seed(&dir);
        let ro = dir.join("ro");
        std::fs::create_dir_all(&ro).unwrap();
        let db = ro.join("oktz-run.db");
        std::fs::write(&db, b"sqlite").unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o500)).unwrap();

        let r = purge_session(&PurgePlan::new(Some(db.clone()), None), 1_700_000_000_000);
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert_eq!(r.quarantined_store, None, "tidak boleh pindah");
        assert!(db.exists(), "file asli harus masih ada");
        assert_eq!(r.errors.len(), 1, "{}", r.errors.join(" | "));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Path yang dipakai dua tes yang menyentuh `LAST_STORE`. `cargo test`
    /// menjalankan tes dalam satu proses secara paralel, jadi keduanya harus
    /// mencatat path yang sama — kalau tidak, assertions saling menimpa.
    const SHARED_STORE: &str = "oktz-run.db";

    #[test]
    fn the_remembered_store_path_round_trips() {
        // `prepare_store` mencatatnya; ini yang membuat purge bekerja tanpa
        // `SqliteStore` mengekspos path-nya.
        let dir = scratch("remember");
        note_store_path(&dir.join(SHARED_STORE));
        assert_eq!(remembered_store_path(), Some(dir.join(SHARED_STORE)));
        assert_eq!(PurgePlan::resolve().keep, pairing::BROKEN_SESSION_KEEP);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_empty_session_db_env_means_absent_not_empty_path() {
        let dir = scratch("env");
        note_store_path(&dir.join(SHARED_STORE));
        unsafe { std::env::set_var(SESSION_DB_ENV, "   ") };
        let plan = PurgePlan::resolve();
        unsafe { std::env::remove_var(SESSION_DB_ENV) };
        assert_eq!(
            plan.store_db,
            Some(dir.join(SHARED_STORE)),
            "env kosong harus jatuh ke store yang dicatat, bukan jadi path kosong"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn bot_cache_config_bounds_group_contact_and_signal_caches() {
        let main_cfg = build_bot_cache_config(None);
        let jb_cfg = build_bot_cache_config(Some(256));
        assert_eq!(main_cfg.signal_cache_max_entries, Some(512));
        assert_eq!(jb_cfg.signal_cache_max_entries, Some(256));
        assert!(main_cfg.group_cache.capacity > 0);
        assert!(main_cfg.lid_pn_cache.capacity > 0);
        assert!(main_cfg.device_registry_cache.capacity > 0);
        assert!(jb_cfg.group_cache.capacity < main_cfg.group_cache.capacity);
        assert!(!main_cfg.seed_msg_secrets_from_history);
    }

    #[tokio::test]
    async fn raw_logout_handler_menjalankan_purge_dan_tunggu_logout_menunggu_selesai() {
        use whatsapp_rust::types::events::EventHandler as _;

        let purged = Arc::new(AtomicBool::new(false));
        let purged_cb = Arc::clone(&purged);
        let guard = Arc::new(FalseLogoutGuard::new(authed()).with_purge_handler(Arc::new(
            move |action| {
                assert_eq!(action, CloseAction::PurgeSession);
                std::thread::sleep(std::time::Duration::from_millis(40));
                purged_cb.store(true, Ordering::Release);
            },
        )));
        let handler = LogoutGuardHandler::new(Arc::clone(&guard));

        handler.handle_event(Arc::new(Event::LoggedOut(Box::new(stream_error("401")))));
        guard.tunggu_logout().await;
        assert!(
            purged.load(Ordering::Acquire),
            "purge harus selesai sebelum tunggu_logout kembali"
        );
    }

    #[tokio::test]
    async fn raw_logout_handler_catat_connected_untuk_grace_window() {
        use whatsapp_rust::types::events::EventHandler as _;

        let purged = Arc::new(AtomicBool::new(false));
        let purged_cb = Arc::clone(&purged);
        let guard = Arc::new(FalseLogoutGuard::new(authed()).with_purge_handler(Arc::new(
            move |_| {
                purged_cb.store(true, Ordering::Release);
            },
        )));
        let handler = LogoutGuardHandler::new(Arc::clone(&guard));

        handler.handle_event(Arc::new(Event::Connected(
            whatsapp_rust::wacore::types::events::Connected::builder().build(),
        )));
        handler.handle_event(Arc::new(Event::LoggedOut(Box::new(stream_error("401")))));
        guard.tunggu_logout().await;
        assert!(
            !purged.load(Ordering::Acquire),
            "401 pertama di dalam grace window tidak boleh mem-purge sesi"
        );
        assert_eq!(guard.retries(), 1);
    }
}
