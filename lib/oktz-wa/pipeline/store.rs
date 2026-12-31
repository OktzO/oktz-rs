//! Adapter store untuk pipeline.

use super::*;

use diesel::RunQueryDsl;
use diesel::connection::Connection;

mod schema;
pub use schema::{SCHEMA_VERSION, assert_relational_schema, create_schema};
mod legacy_json;
mod merge;
mod migrate;
mod mutations;
mod read;
pub mod sync;
pub use migrate::{
    LegacyRemote, MigrationReport, RemoteStoreRow, cleanup_legacy_files, load_remote_legacy,
    migrate_legacy_db,
};
pub use mutations::apply_mutations;

pub(super) fn top<'a>(store: &'a JsonStore, key: &str) -> Option<&'a Value> {
    store.get(key)
}

/// Grant akses dari `user.access[]`.
///
/// `expired` punya tiga kasus: `null` berarti tidak pernah kedaluwarsa, field
/// yang hilang dianggap sudah kedaluwarsa (epoch 0), dan angka adalah waktu
/// kedaluwarsa dalam milidetik.
pub(super) fn access_grants(user: &Value) -> Vec<AccessGrant> {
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
/// Kunci dicocokkan apa adanya dengan JID mentah. `None` berarti grup tidak
/// ada, dan `permission.rs` memperlakukannya sebagai aturan 8/9 dilewati,
/// bukan ditolak.
pub fn group_state_from(groups: Option<&Value>, chat: &str) -> Option<GroupState> {
    let g = groups?.get(chat)?;
    Some(GroupState {
        game: g.get("game").and_then(Value::as_bool),
        rpg: g.get("rpg").and_then(Value::as_bool),
        nsfw: g.get("nsfw").and_then(Value::as_bool),
    })
}

/// `groups[chat].botMode`, default `"all"`.
pub fn group_bot_mode_from(groups: Option<&Value>, chat: &str) -> String {
    groups
        .and_then(|g| g.get(chat))
        .and_then(|g| g.get("botMode"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("all")
        .to_string()
}

/// `settings.onlyThisGroup` — string JID atau objek `{ jid, name, link }`.
pub(super) fn only_this_group_jid(settings: Option<&Value>) -> Option<String> {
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

/// `onlyThisGroup.name` / `.link`; string biasa tidak punya keduanya.
pub(super) fn only_this_group_field(settings: Option<&Value>, key: &str) -> String {
    settings
        .and_then(|s| s.get("onlyThisGroup"))
        .and_then(|v| v.get(key))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

pub(super) fn str_list(settings: Option<&Value>, key: &str) -> Vec<String> {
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

pub(super) fn flag(settings: Option<&Value>, key: &str) -> bool {
    settings
        .and_then(|s| s.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn daftar_string(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn peta_daftar(settings: Option<&Value>, key: &str, bot: &str) -> Option<Vec<String>> {
    let map = settings?.get(key)?;
    let value = map.get(bot)?;
    Some(daftar_string(Some(value)))
}

/// Nomor telepon dari JID/nomor mentah dengan normalisasi `0…` → `62…`.
pub fn normalisasi_nomor(id: &str) -> String {
    let s = id.split('@').next().unwrap_or(id);
    let s = s.split(':').next().unwrap_or(s);
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return digits;
    }
    if digits.starts_with('0') && digits.len() > 1 {
        format!("62{}", &digits[1..])
    } else {
        digits
    }
}

/// Kunci per-bot untuk peta setting; bot tanpa nomor memakai `"main"`.
pub fn kunci_bot(bot_id: &str) -> String {
    let nomor = normalisasi_nomor(bot_id);
    if nomor.is_empty() {
        "main".to_string()
    } else {
        nomor
    }
}

/// Mode akses efektif satu bot. Bot utama memakai setting global lama; jadibot
/// hanya memakai peta per-nomor supaya tidak saling memengaruhi.
pub fn mode_for_bot(settings: Option<&Value>, bot_id: &str, is_jadibot: bool) -> String {
    if !is_jadibot {
        return settings
            .and_then(|s| s.get("botMode"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("public")
            .to_string();
    }
    let key = kunci_bot(bot_id);
    settings
        .and_then(|s| s.get("botModes"))
        .and_then(|m| m.get(&key))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("public")
        .to_string()
}

/// Kunci scalar flag `onlyPc` milik satu jadibot.
pub fn only_pc_key(bot_id: &str) -> String {
    format!("botOnlyPc:{}", kunci_bot(bot_id))
}

/// Kunci scalar flag `onlyGc` milik satu jadibot.
pub fn only_gc_key(bot_id: &str) -> String {
    format!("botOnlyGc:{}", kunci_bot(bot_id))
}

pub fn only_pc_for(settings: Option<&Value>, bot_id: &str, is_jadibot: bool) -> bool {
    if !is_jadibot {
        return flag(settings, "onlyPc");
    }
    flag(settings, &only_pc_key(bot_id))
}

pub fn only_gc_for(settings: Option<&Value>, bot_id: &str, is_jadibot: bool) -> bool {
    if !is_jadibot {
        return flag(settings, "onlyGc");
    }
    flag(settings, &only_gc_key(bot_id))
}

pub fn self_groups_for(settings: Option<&Value>, bot_id: &str, is_jadibot: bool) -> Vec<String> {
    if !is_jadibot {
        return str_list(settings, "selfGroups");
    }
    let key = kunci_bot(bot_id);
    peta_daftar(settings, "botSelfGroups", &key).unwrap_or_default()
}

pub fn public_groups_for(settings: Option<&Value>, bot_id: &str, is_jadibot: bool) -> Vec<String> {
    if !is_jadibot {
        return str_list(settings, "publicGroups");
    }
    let key = kunci_bot(bot_id);
    peta_daftar(settings, "botPublicGroups", &key).unwrap_or_default()
}

/// `settings` → [`ModeSettings`] untuk bot utama (perilaku lama).
pub fn mode_settings_from(settings: Option<&Value>) -> ModeSettings {
    ModeSettings {
        // String kosong dibiarkan kosong; `mode::check_mode` fallback ke
        // "public".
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

/// [`ModeSettings`] efektif untuk satu koneksi bot.
pub fn mode_settings_for_bot(
    settings: Option<&Value>,
    bot_id: &str,
    is_jadibot: bool,
) -> ModeSettings {
    let mut m = mode_settings_from(settings);
    if !is_jadibot {
        return m;
    }
    m.mode = mode_for_bot(settings, bot_id, true);
    m.self_groups = self_groups_for(settings, bot_id, true);
    m.public_groups = public_groups_for(settings, bot_id, true);
    m.only_pc = only_pc_for(settings, bot_id, true);
    m.only_gc = only_gc_for(settings, bot_id, true);
    m
}

/// `groups[chat].{selfAdmin,publicAdmin,onlyAdmin}` — `None` per field berarti
/// tidak ada override, jadi `settings` global yang dipakai.
pub fn group_overrides_from(groups: Option<&Value>, chat: &str) -> Option<GroupOverrides> {
    let g = groups?.get(chat)?;
    let f = |k: &str| g.get(k).and_then(Value::as_bool);
    Some(GroupOverrides {
        self_admin: f("selfAdmin"),
        public_admin: f("publicAdmin"),
        only_admin: f("onlyAdmin"),
    })
}

/// `settings.capprem[name]`. `Some(false)` berarti override implisit dan
/// harus menang atas `meta.is_premium`.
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
struct RowCache<V> {
    map: HashMap<String, V>,
    order: VecDeque<String>,
    cap: usize,
}

impl<V: Clone> RowCache<V> {
    fn new(cap: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            cap,
        }
    }

    fn get(&self, key: &str) -> Option<V> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: String, value: V) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = value;
            return;
        }
        if self.map.len() >= self.cap
            && let Some(old) = self.order.pop_front()
        {
            self.map.remove(&old);
        }
        self.order.push_back(key.clone());
        self.map.insert(key, value);
    }

    fn remove(&mut self, key: &str) {
        if self.map.remove(key).is_some()
            && let Some(pos) = self.order.iter().position(|k| k == key)
        {
            self.order.remove(pos);
        }
    }

    fn clear(&mut self) {
        self.map.clear();
        self.map.shrink_to_fit();
        self.order.clear();
        self.order.shrink_to_fit();
    }

    #[cfg(test)]
    fn capacity(&self) -> usize {
        self.map.capacity()
    }
}

const USER_CACHE_CAP: usize = 128;
const GROUP_CACHE_CAP: usize = 32;

#[derive(Clone)]
pub struct StoreContext {
    /// Snapshot in-memory untuk mode non-relasional (test/legacy sqlite).
    snapshot: Arc<RwLock<Arc<JsonStore>>>,
    /// Backend SQLite lokal; `None` hanya untuk test/konstruksi JsonStore.
    sqlite: Option<Arc<Mutex<SqliteBackend>>>,
    /// Backend relasional total `<database.path>/oktz.db`.
    relational: Option<Arc<Mutex<diesel::sqlite::SqliteConnection>>>,
    /// Serializes write transactions + snapshot installs so an older snapshot
    /// can never overwrite a newer one.
    write_lock: Arc<Mutex<()>>,
    /// Lokasi dokumen. Tulis selalu lewat buka-ulang file ini, jadi proses
    /// lain yang menulis file yang sama tidak diam-diam ditimpa.
    pub path: PathBuf,
    started: Instant,
    /// Ada tulisan disk sejak flush Turso terakhir.
    dirty: Arc<std::sync::atomic::AtomicBool>,
    /// Cache `(users, premium, groups)` untuk snapshot aktif; invalid saat
    /// snapshot berubah.
    totals: Arc<Mutex<Option<(usize, usize, usize)>>>,
    /// Cache row relasional bounded; tidak dipakai mode JsonStore/test.
    user_cache: Arc<Mutex<RowCache<Arc<Value>>>>,
    group_cache: Arc<Mutex<RowCache<Arc<Value>>>>,
    settings_cache: Arc<Mutex<Option<Arc<Value>>>>,
    cache_epoch: Arc<std::sync::atomic::AtomicU64>,
    /// Bahasa + `config.messages` global (katalog + override operator).
    /// `OnceLock` karena config dipasang sekali saat boot lewat
    /// [`StoreContext::set_global_messages`].
    global_messages: Arc<std::sync::OnceLock<(String, oktz_core::config::Messages)>>,
    /// Nomor bot untuk koneksi ini (bukan state bersama).
    bot_id: String,
    /// Prefix scope `main:jadibot:` — menentukan setting mode per-bot.
    is_jadibot: bool,
}

#[derive(diesel::QueryableByName)]
struct SidecarRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    path: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    kind: String,
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    value_text: Option<String>,
}

fn insert_sidecar_path(root: &mut serde_json::Map<String, Value>, segs: &[String], val: Value) {
    let Some((first, rest)) = segs.split_first() else {
        return;
    };
    if rest.is_empty() {
        root.insert(first.clone(), val);
        return;
    }
    let child = root
        .entry(first.clone())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if !child.is_object() {
        *child = Value::Object(serde_json::Map::new());
    }
    if let Some(map) = child.as_object_mut() {
        insert_sidecar_path(map, rest, val);
    }
}

fn normalize_sidecar(v: Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, val) in map {
                out.insert(k, normalize_sidecar(val));
            }
            let all_idx = !out.is_empty() && out.keys().all(|k| k.parse::<usize>().is_ok());
            if all_idx {
                let mut idxs: Vec<usize> = out.keys().filter_map(|k| k.parse().ok()).collect();
                idxs.sort_unstable();
                if idxs.first() == Some(&0) && idxs.iter().enumerate().all(|(i, n)| i == *n) {
                    return Value::Array(
                        out.into_iter()
                            .filter_map(|(k, v)| k.parse::<usize>().ok().map(|i| (i, v)))
                            .collect::<std::collections::BTreeMap<_, _>>()
                            .into_values()
                            .collect(),
                    );
                }
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.into_iter().map(normalize_sidecar).collect()),
        other => other,
    }
}

/// Hasil [`StoreContext::hapus_grup_github_monitor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HasilHapusGrupGithub {
    /// Grup yang benar-benar terhapus dari config.
    Dihapus(Vec<String>),
    /// Tidak ada grup sasaran di config segar; tidak ada tulisan.
    TidakBerubah,
    /// Config masih format legacy `chats`: penghapusan dibatalkan karena
    /// jalur replace/import hanya membaca `groups`/`repos` dan bisa
    /// menghapus grup legacy lain.
    LegacyChats,
}

/// Hapus satu grup dari `groups` + semua `repos.*.groups`, prune repo
/// kosong. Grup/repo/saluran lain tidak disentuh.
fn hapus_grup_dari_config(monitor: &mut Value, grup: &str) -> bool {
    let mut berubah = false;
    if let Some(obj) = monitor.get_mut("groups").and_then(Value::as_object_mut) {
        berubah |= obj.remove(grup).is_some();
    }
    if let Some(repos) = monitor.get_mut("repos").and_then(Value::as_object_mut) {
        let mut repo_kosong = Vec::new();
        for (repo, cfg) in repos.iter_mut() {
            if let Some(groups) = cfg.get_mut("groups").and_then(Value::as_object_mut) {
                berubah |= groups.remove(grup).is_some();
                if groups.is_empty() {
                    repo_kosong.push(repo.clone());
                }
            }
        }
        // Prune repo kosong ikut tulisan bila grup memang terhapus, tapi
        // repo yang sudah kosong sebelumnya bukan bukti grup terhapus.
        for repo in repo_kosong {
            repos.remove(&repo);
        }
    }
    berubah
}

impl StoreContext {
    pub fn new(store: Arc<JsonStore>) -> Self {
        let path = store.path().to_path_buf();
        Self {
            snapshot: Arc::new(RwLock::new(store)),
            sqlite: None,
            relational: None,
            write_lock: Arc::new(Mutex::new(())),
            path,
            started: Instant::now(),
            dirty: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            totals: Arc::new(Mutex::new(None)),
            user_cache: Arc::new(Mutex::new(RowCache::new(USER_CACHE_CAP))),
            group_cache: Arc::new(Mutex::new(RowCache::new(GROUP_CACHE_CAP))),
            settings_cache: Arc::new(Mutex::new(None)),
            cache_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            global_messages: Arc::new(std::sync::OnceLock::new()),
            bot_id: String::new(),
            is_jadibot: false,
        }
    }

    /// Buka store dengan SQLite lokal sebagai sumber kebenaran. JSON di path
    /// tetap ditulis sebagai mirror untuk kompatibilitas backup/plugin lama dan
    /// menjadi sumber migrasi pertama kali.
    pub fn open_sqlite(settings_path: &std::path::Path) -> anyhow::Result<Self> {
        let db_path = settings_path.with_extension("sqlite3");
        let mut backend = SqliteBackend::open(&db_path)?;
        let json_newer = settings_path.exists()
            && std::fs::metadata(settings_path)
                .and_then(|m| m.modified())
                .ok()
                .is_some_and(|jm| {
                    let wal = db_path.with_extension("sqlite3-wal");
                    let dm = std::fs::metadata(&db_path)
                        .and_then(|m| m.modified())
                        .ok()
                        .into_iter()
                        .chain(std::fs::metadata(&wal).and_then(|m| m.modified()).ok())
                        .max();
                    dm.is_none_or(|d| jm > d)
                });
        if (backend
            .is_empty()
            .map_err(|e| anyhow::anyhow!("sqlite empty check: {e}"))?
            || json_newer)
            && settings_path.exists()
        {
            let raw = std::fs::read_to_string(settings_path)?;
            let root: Value = serde_json::from_str(&raw)?;
            backend
                .import_root(&root, 1)
                .map_err(|e| anyhow::anyhow!("sqlite migrasi: {e}"))?;
        }
        let data = backend.load_all()?;
        let mut store = JsonStore::empty(settings_path);
        store.replace(data)?;
        store.write()?;
        let mut ctx = Self::new(Arc::new(store));
        ctx.sqlite = Some(Arc::new(Mutex::new(backend)));
        Ok(ctx)
    }

    pub fn open_relational(settings_path: &std::path::Path) -> anyhow::Result<Self> {
        let target = if settings_path.file_name().and_then(|s| s.to_str()) == Some("settings.json")
        {
            settings_path.with_file_name("oktz.db")
        } else {
            settings_path.with_extension("oktz.db")
        };
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        if !target.exists() {
            let legacy_json = settings_path.exists();
            let legacy_db = settings_path.with_file_name("settings.sqlite3").exists();
            if legacy_json || legacy_db {
                let settings_dir = settings_path
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new("."));
                let database_root = settings_dir
                    .ancestors()
                    .find(|p| p.file_name().and_then(|s| s.to_str()) == Some("database"))
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| settings_dir.to_path_buf());
                migrate::migrate_with_settings(
                    &database_root,
                    settings_dir,
                    settings_path,
                    &target,
                    None,
                )
                .map_err(|e| anyhow::anyhow!("migrasi legacy gagal: {e}"))?;
            } else {
                let mut conn = diesel::sqlite::SqliteConnection::establish(
                    target
                        .to_str()
                        .ok_or_else(|| anyhow::anyhow!("path db bukan utf8"))?,
                )?;
                create_schema(&mut conn).map_err(|e| anyhow::anyhow!("schema: {e}"))?;
            }
        }
        let mut conn = diesel::sqlite::SqliteConnection::establish(
            target
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("path db bukan utf8"))?,
        )?;
        for pragma in [
            "PRAGMA busy_timeout = 5000",
            "PRAGMA journal_mode = WAL",
            "PRAGMA synchronous = NORMAL",
            "PRAGMA foreign_keys = ON",
            "PRAGMA cache_size = -1024",
            "PRAGMA temp_store = FILE",
            "PRAGMA mmap_size = 0",
            "PRAGMA journal_size_limit = 67108864",
        ] {
            diesel::sql_query(pragma)
                .execute(&mut conn)
                .map_err(|e| anyhow::anyhow!("sqlite pragma gagal: {e}"))?;
        }
        create_schema(&mut conn).map_err(|e| anyhow::anyhow!("schema: {e}"))?;
        super::store::schema::assert_relational_schema(&mut conn)
            .map_err(|e| anyhow::anyhow!("schema relasional tidak valid: {e}"))?;
        let merged = merge::merge_all_lid_duplicates(&mut conn, crate::pipeline::now_ms())
            .map_err(|e| anyhow::anyhow!("merge PN/LID gagal: {e}"))?;
        if merged > 0 {
            let _ = diesel::sql_query("PRAGMA shrink_memory").execute(&mut conn);
        }
        let store = JsonStore::empty(settings_path);
        let mut ctx = Self::new(Arc::new(store));
        if merged > 0 {
            ctx.dirty.store(true, std::sync::atomic::Ordering::Release);
        }
        ctx.relational = Some(Arc::new(Mutex::new(conn)));
        Ok(ctx)
    }

    pub fn lid_cache(&self) -> std::collections::HashMap<String, String> {
        let Some(rel) = &self.relational else {
            return std::collections::HashMap::new();
        };
        let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
        read::lid_cache_pairs(&mut c).unwrap_or_default()
    }

    /// Lepas page cache SQLite relasional ke allocator/OS saat idle; dipanggil
    /// task housekeeping periodik.
    pub fn shrink_memory(&self) {
        let Some(rel) = &self.relational else {
            return;
        };
        let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
        let _ = diesel::sql_query("PRAGMA shrink_memory").execute(&mut *c);
    }

    pub fn lid_for_number(&self, lid: &str) -> Option<String> {
        let rel = self.relational.as_ref()?;
        let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
        read::lid_for_number(&mut c, lid).ok().flatten()
    }

    pub fn save_lid_pairs(&self, pairs: &[(String, String)], now_ms: i64) {
        if pairs.is_empty() || self.relational.is_none() {
            return;
        }
        let m: Vec<Mutation> = pairs
            .iter()
            .filter(|(lid, pn)| !lid.is_empty() && !pn.is_empty() && lid != pn)
            .map(|(lid, pn)| Mutation::UpsertLidCache {
                lid: lid.clone(),
                pn: pn.clone(),
            })
            .collect();
        let _ = self.apply(&m, now_ms);
    }

    pub fn owner_entries(&self) -> Vec<String> {
        if let Some(rel) = &self.relational {
            let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
            return read::owner_entries(&mut c).unwrap_or_default();
        }
        self.setting("ownerNumbers")
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn premium_entries(&self) -> Vec<Value> {
        if let Some(rel) = &self.relational {
            let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
            return read::premium_entries(&mut c, "premium_users").unwrap_or_default();
        }
        crate::bot::status_entries(&self.settings_entry(), "premiumUsers", &["premium"])
    }

    pub fn partner_entries(&self) -> Vec<Value> {
        if let Some(rel) = &self.relational {
            let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
            return read::premium_entries(&mut c, "partner_users").unwrap_or_default();
        }
        crate::bot::status_entries(
            &self.settings_entry(),
            "partnerUsers",
            &["partner", "partnerList"],
        )
    }

    pub fn load_identity<I: IntoIterator<Item = String>>(&self, owners: I) -> Identity {
        use std::collections::HashSet;
        let now = crate::bot::now_ms();
        let mut owners_set: HashSet<String> = owners.into_iter().collect();
        for o in self.owner_entries() {
            owners_set.insert(o);
        }
        let mut premium_set: HashSet<String> =
            crate::bot::status_active_ids(&self.premium_entries(), now)
                .into_iter()
                .collect();
        let partner_set: HashSet<String> =
            crate::bot::status_active_ids(&self.partner_entries(), now)
                .into_iter()
                .collect();
        for o in &owners_set {
            premium_set.insert(o.clone());
        }
        for p in &partner_set {
            premium_set.insert(p.clone());
        }
        Identity {
            owners: owners_set,
            premium: premium_set,
            partners: partner_set,
            admins: HashSet::new(),
        }
    }

    pub fn sidecar_value(&self, owner: &str) -> Option<Value> {
        let rel = self.relational.as_ref()?;
        let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
        let rows: Vec<SidecarRow> = diesel::sql_query(
            "SELECT path, kind, value_text FROM legacy_values WHERE scope='sidecar' AND owner_key=?1 ORDER BY path",
        )
        .bind::<diesel::sql_types::Text, _>(owner)
        .load(&mut *c)
        .ok()?;
        if rows.is_empty() {
            return None;
        }
        let mut obj = serde_json::Map::new();
        for r in rows {
            let segs: Vec<String> = r
                .path
                .split('/')
                .filter(|s| !s.is_empty() && *s != "$")
                .map(|s| s.replace("~1", "/").replace("~0", "~"))
                .collect();
            let val = match r.kind.as_str() {
                "null" => Value::Null,
                "bool" => Value::Bool(r.value_text.as_deref() == Some("true")),
                "int" => Value::from(
                    r.value_text
                        .and_then(|s| s.parse::<i64>().ok())
                        .unwrap_or(0),
                ),
                "real" => Value::from(
                    r.value_text
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(0.0),
                ),
                "empty_array" => Value::Array(Vec::new()),
                "empty_object" => Value::Object(serde_json::Map::new()),
                _ => Value::String(r.value_text.unwrap_or_default()),
            };
            insert_sidecar_path(&mut obj, &segs, val);
        }
        normalize_sidecar(Value::Object(obj)).into()
    }

    pub fn save_sidecar_value(&self, owner: &str, value: &Value) -> Result<(), StoreWriteError> {
        let Some(rel) = &self.relational else {
            return Ok(());
        };
        let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
        migrate::flatten_replace(&mut c, "sidecar", owner, value, crate::pipeline::now_ms())
            .map_err(|e| StoreWriteError {
                path: self.path.clone(),
                detail: e,
            })
    }

    pub fn set_bot_context(&mut self, bot_id: &str, is_jadibot: bool) {
        self.bot_id = bot_id.to_string();
        self.is_jadibot = is_jadibot;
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

    pub(super) fn read(&self) -> Arc<JsonStore> {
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
        let _write = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.apply_locked(mutations, now_ms)
    }

    /// `apply` dengan `write_lock` sudah dipegang pemanggil (operasi
    /// baca-ubah-tulis atomik). Jangan panggil tanpa lock itu.
    fn apply_locked(&self, mutations: &[Mutation], now_ms: i64) -> Result<usize, StoreWriteError> {
        if let Some(rel) = &self.relational {
            return self.apply_relational(rel, mutations, now_ms);
        }
        if let Some(backend) = &self.sqlite {
            return self.apply_sqlite(backend, mutations, now_ms);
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
                *self.totals.lock().unwrap_or_else(|e| e.into_inner()) = None;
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
        *self.totals.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(mutations.len())
    }

    /// Hapus grup dari config `githubMonitor` secara atomik: baca segar,
    /// ubah, tulis lewat jalur `SetSetting` existing, semua di bawah
    /// `write_lock` yang sama dengan `apply` — edit `.ghwatch` yang masuk
    /// di antaranya tidak tertimpa snapshot lama.
    pub fn hapus_grup_github_monitor(
        &self,
        grup: &[String],
        now_ms: i64,
    ) -> Result<HasilHapusGrupGithub, StoreWriteError> {
        let _write = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut monitor = self.setting("githubMonitor");
        // `chats: {}` kosong tidak memuat grup legacy apa pun; hanya chats
        // non-kosong (atau bentuk tak dikenal) yang membatalkan.
        let legacy_chats = match monitor.get("chats") {
            None => false,
            Some(Value::Object(m)) => !m.is_empty(),
            Some(_) => true,
        };
        if legacy_chats {
            return Ok(HasilHapusGrupGithub::LegacyChats);
        }
        let dihapus: Vec<String> = grup
            .iter()
            .filter(|jid| hapus_grup_dari_config(&mut monitor, jid))
            .cloned()
            .collect();
        if dihapus.is_empty() {
            return Ok(HasilHapusGrupGithub::TidakBerubah);
        }
        self.apply_locked(
            &[Mutation::SetSetting {
                key: "githubMonitor".into(),
                value: monitor,
            }],
            now_ms,
        )?;
        Ok(HasilHapusGrupGithub::Dihapus(dihapus))
    }

    pub async fn apply_async(
        &self,
        mutations: &[Mutation],
        now_ms: i64,
    ) -> Result<usize, StoreWriteError> {
        if mutations.is_empty() {
            return Ok(0);
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return self.apply(mutations, now_ms);
        };
        let this = self.clone();
        let mutations = mutations.to_vec();
        match handle
            .spawn_blocking(move || this.apply(&mutations, now_ms))
            .await
        {
            Ok(result) => result,
            Err(join_error) => Err(StoreWriteError {
                path: self.path.clone(),
                detail: format!("apply task gagal: {join_error}"),
            }),
        }
    }

    fn apply_relational(
        &self,
        conn: &Arc<Mutex<diesel::sqlite::SqliteConnection>>,
        mutations: &[Mutation],
        now_ms: i64,
    ) -> Result<usize, StoreWriteError> {
        let clear_users = mutations
            .iter()
            .any(|m| matches!(m, Mutation::ClearUsers | Mutation::ClearAllBotData));
        let clear_groups = mutations
            .iter()
            .any(|m| matches!(m, Mutation::ClearGroups | Mutation::ClearAllBotData));
        let alias_touched = mutations
            .iter()
            .any(|m| matches!(m, Mutation::UpsertLidCache { .. }));
        let mut settings_changed = mutations.iter().any(|m| {
            matches!(
                m,
                Mutation::ClearGuilds | Mutation::ClearClans | Mutation::ClearAllBotData
            )
        });
        let mut users_changed: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut groups_changed: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        {
            let mut c = conn.lock().unwrap_or_else(|e| e.into_inner());
            let before = current_revision(&mut c).map_err(|e| StoreWriteError {
                path: self.path.clone(),
                detail: e,
            })?;
            apply_mutations(&mut c, mutations, now_ms)?;
            let changed = outbox_changes_since(&mut c, before).map_err(|e| StoreWriteError {
                path: self.path.clone(),
                detail: e,
            })?;
            for (table, row_key) in changed {
                if table == "users" || table.starts_with("user_") {
                    if let Some((_, key)) = sync::parse_row_key(&row_key)
                        .into_iter()
                        .find(|(k, _)| k == "user_key")
                    {
                        users_changed.insert(key);
                    }
                } else if table == "groups" || table.starts_with("group_") {
                    if let Some((_, key)) = sync::parse_row_key(&row_key)
                        .into_iter()
                        .find(|(k, _)| k == "chat_jid")
                    {
                        groups_changed.insert(key);
                    }
                } else if table != "lid_cache" {
                    settings_changed = true;
                }
            }
        }

        if clear_users {
            self.user_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
        } else {
            let mut cache = self.user_cache.lock().unwrap_or_else(|e| e.into_inner());
            for key in &users_changed {
                cache.remove(key);
            }
        }
        if clear_groups {
            self.group_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
        } else {
            let mut cache = self.group_cache.lock().unwrap_or_else(|e| e.into_inner());
            for key in &groups_changed {
                cache.remove(key);
            }
        }
        if settings_changed || clear_users || clear_groups {
            *self
                .settings_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
        }
        self.cache_epoch
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        if alias_touched && users_changed.iter().any(|k| k.starts_with("lid:")) {
            self.clear_caches();
        }
        self.dirty.store(true, std::sync::atomic::Ordering::Release);
        *self.totals.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(mutations.len())
    }

    fn apply_sqlite(
        &self,
        backend: &Arc<Mutex<SqliteBackend>>,
        mutations: &[Mutation],
        now_ms: i64,
    ) -> Result<usize, StoreWriteError> {
        let changes = {
            let mut b = backend.lock().unwrap_or_else(|e| e.into_inner());
            b.apply(mutations, now_ms)?
        };
        let mut guard = self.snapshot.write().unwrap_or_else(|e| e.into_inner());
        let mut fresh = if Arc::get_mut(&mut *guard).is_none() {
            Some((**guard).clone())
        } else {
            None
        };
        let target: &mut JsonStore = match fresh.as_mut() {
            Some(s) => s,
            None => Arc::get_mut(&mut *guard).expect("arc unik"),
        };
        apply_changes(target, &changes);
        if let Err(e) = target.write() {
            return Err(StoreWriteError {
                path: self.path.clone(),
                detail: i18n::log_fill(
                    i18n_log::PIPELINE_WRITE_FAILED,
                    &[("error", &e.to_string())],
                ),
            });
        }
        if let Some(s) = fresh {
            *guard = Arc::new(s);
        }
        self.dirty.store(true, std::sync::atomic::Ordering::Release);
        *self.totals.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(mutations.len())
    }

    /// Ambil dan kosongkan flag kotor sinkronisasi Turso. `true` = ada tulisan
    /// disk sejak take terakhir yang belum tentu sampai Turso.
    pub fn take_dirty_turso(&self) -> bool {
        self.dirty.swap(false, std::sync::atomic::Ordering::AcqRel)
    }

    /// Pasang lagi flag kotor — flush gagal, coba siklus berikutnya.
    pub fn mark_dirty_turso(&self) {
        self.dirty.store(true, std::sync::atomic::Ordering::Release);
    }

    pub fn is_dirty_turso(&self) -> bool {
        self.dirty.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Ganti snapshot pipeline (dipakai restore boot Turso).
    pub fn swap_snapshot(&self, store: JsonStore) {
        let _write = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(store);
        *self.totals.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Restore boot Turso: pasang semua `(store_key, value)` ke disk + snapshot
    /// di bawah lock snapshot-write, satu buka+tulis file. `apply` yang bersamaan
    /// menunggu lock ini, jadi tidak ada mutasi yang hilang.
    ///
    /// Mengembalikan jumlah store yang benar-benar dipasang.
    pub fn restore_all(&self, loads: Vec<(String, serde_json::Value)>) -> anyhow::Result<usize> {
        if loads.is_empty() {
            return Ok(0);
        }
        let n = loads.len();
        let _write = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rel) = &self.relational {
            let mut root = serde_json::Map::new();
            for (k, v) in &loads {
                root.insert(k.clone(), v.clone());
            }
            {
                let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
                migrate::restore_relational_root(&mut c, &Value::Object(root), 1)
                    .map_err(|e| anyhow::anyhow!("relational restore: {e}"))?;
            }
            self.invalidate_all_caches();
            return Ok(n);
        }
        if let Some(backend) = &self.sqlite {
            let mut root = serde_json::Map::new();
            for (k, v) in &loads {
                root.insert(k.clone(), v.clone());
            }
            let mut b = backend.lock().unwrap_or_else(|e| e.into_inner());
            b.import_root(&Value::Object(root), 1)
                .map_err(|e| anyhow::anyhow!("sqlite restore: {e}"))?;
        }
        let mut guard = self.snapshot.write().unwrap_or_else(|e| e.into_inner());
        let mut fresh = JsonStore::open(&self.path)?;
        for (k, v) in loads {
            fresh.set(&k, v)?;
        }
        fresh.write()?;
        *guard = Arc::new(fresh);
        *self.totals.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(n)
    }

    fn invalidate_all_caches(&self) {
        self.user_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.group_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        *self
            .settings_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        *self.totals.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.cache_epoch
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }

    pub fn clear_caches(&self) {
        self.invalidate_all_caches();
        if let Some(rel) = &self.relational {
            let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
            let _ = diesel::sql_query("PRAGMA shrink_memory").execute(&mut *c);
        }
    }

    #[cfg(test)]
    pub fn cache_capacities(&self) -> (usize, usize, bool) {
        (
            self.user_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .capacity(),
            self.group_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .capacity(),
            self.settings_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some(),
        )
    }

    pub(crate) async fn boot_merge_relational_turso(
        &self,
        turso: &oktz_store::turso::TursoStore,
        conn: &libsql::Connection,
    ) -> oktz_core::error::Result<()> {
        let Some(rel) = &self.relational else {
            return Ok(());
        };
        sync::boot_merge_relational_shared(rel, turso, conn).await?;
        let merged = {
            let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
            merge::merge_all_lid_duplicates(&mut c, crate::pipeline::now_ms())
                .map_err(|e| oktz_core::error::Error::Config(e.to_string()))?
        };
        if merged > 0 {
            self.mark_dirty_turso();
        }
        self.clear_caches();
        Ok(())
    }

    pub(crate) async fn sync_outbox_relational_turso(
        &self,
        turso: &oktz_store::turso::TursoStore,
        conn: &libsql::Connection,
    ) -> oktz_core::error::Result<sync::SyncReport> {
        let Some(rel) = &self.relational else {
            return Ok(sync::SyncReport::default());
        };
        sync::drain_outbox_relational(rel, turso, conn).await
    }

    pub(crate) async fn purge_turso_legacy_relational(
        &self,
        turso: &oktz_store::turso::TursoStore,
        conn: &libsql::Connection,
    ) -> oktz_core::error::Result<usize> {
        let Some(rel) = &self.relational else {
            return Ok(0);
        };
        sync::purge_turso_legacy_shared(rel, turso, conn).await
    }
}

#[derive(diesel::QueryableByName)]
struct RevisionRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    n: i64,
}

#[derive(diesel::QueryableByName)]
struct OutboxChangeRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    table_name: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    row_key: String,
}

fn current_revision(conn: &mut diesel::sqlite::SqliteConnection) -> Result<i64, String> {
    let rows: Vec<RevisionRow> =
        diesel::sql_query("SELECT value_int AS n FROM sync_meta WHERE \"key\" = 'next_revision'")
            .load(conn)
            .map_err(|e| e.to_string())?;
    Ok(rows.first().map(|r| r.n).unwrap_or(0))
}

fn outbox_changes_since(
    conn: &mut diesel::sqlite::SqliteConnection,
    revision: i64,
) -> Result<Vec<(String, String)>, String> {
    let rows: Vec<OutboxChangeRow> =
        diesel::sql_query("SELECT table_name, row_key FROM sync_outbox WHERE revision > ?1")
            .bind::<diesel::sql_types::BigInt, _>(revision)
            .load(conn)
            .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|r| (r.table_name, r.row_key))
        .collect())
}

fn apply_changes(store: &mut JsonStore, changes: &Changes) {
    let patch = |store: &mut JsonStore, section: &str, map: &HashMap<String, Option<Value>>| {
        if let Ok(value) = store.get_or_insert_object(section)
            && let Some(obj) = value.as_object_mut()
        {
            for (key, value) in map {
                match value {
                    Some(v) => {
                        obj.insert(key.clone(), v.clone());
                    }
                    None => {
                        obj.remove(key);
                    }
                }
            }
        }
    };
    patch(store, "settings", &changes.settings);
    patch(store, "groups", &changes.groups);
    patch(store, "users", &changes.users);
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
pub(super) fn apply_mutation(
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
        Mutation::AddKoin { jid, amount } => {
            apply_user_op(store, jid, now_ms, path.clone(), None, |u| {
                mutate_koin(u, *amount)
            })?;
        }
        Mutation::AddExp { jid, amount } => {
            apply_user_op(store, jid, now_ms, path.clone(), None, |u| {
                mutate_exp(u, *amount)
            })?;
        }
        Mutation::AddEnergi {
            jid,
            amount,
            fallback,
        } => {
            apply_user_op(store, jid, now_ms, path.clone(), Some(*fallback), |u| {
                mutate_energi(u, *amount, *fallback)
            })?;
        }
        Mutation::AddRpg { jid, key, amount } => {
            apply_user_op(store, jid, now_ms, path.clone(), None, |u| {
                mutate_rpg(u, key, *amount)
            })?;
        }
        Mutation::AddInventory { jid, item, amount } => {
            apply_user_op(store, jid, now_ms, path.clone(), None, |u| {
                mutate_inventory(u, item, *amount)
            })?;
        }
        other => {
            return Err(StoreWriteError {
                path: path.clone(),
                detail: format!("mutation belum didukung backend JSON: {other:?}"),
            });
        }
    }
    Ok(())
}

const MAX_KOIN_STORE: i64 = 9_000_000_000_000;
const MAX_EXP_STORE: i64 = 9_000_000_000;

fn apply_user_op(
    store: &mut JsonStore,
    jid: &str,
    now_ms: i64,
    path: PathBuf,
    energi_fallback: Option<i64>,
    op: impl FnOnce(&mut Value),
) -> Result<(), StoreWriteError> {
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
    let existing = users.get(&key).cloned().unwrap_or(Value::Null);
    let existing_energi = existing
        .as_object()
        .and_then(|o| o.get("energi"))
        .and_then(Value::as_i64);
    let mut temp = Value::Object(serde_json::Map::new());
    if !existing.is_null() {
        temp.as_object_mut().unwrap().insert(key.clone(), existing);
    }
    apply_set_user(&mut temp, &key, &Value::Object(Default::default()), now_ms);
    if let Some(user) = temp.get_mut(&key) {
        if let Some(fb) = energi_fallback {
            let base = existing_energi.unwrap_or(fb);
            if let Some(u) = user.as_object_mut() {
                u.insert("energi".into(), Value::from(base));
            }
        }
        op(user);
    }
    let user = temp
        .as_object_mut()
        .and_then(|m| m.remove(&key))
        .unwrap_or_else(|| Value::Object(Default::default()));
    if let Some(root) = users.as_object_mut() {
        root.insert(key, user);
    }
    Ok(())
}

pub(super) fn mutate_koin(user: &mut Value, amount: i64) {
    let Some(u) = user.as_object_mut() else {
        return;
    };
    let cur = u.get("koin").and_then(Value::as_i64).unwrap_or(0);
    let next = if cur == -1 {
        -1
    } else {
        cur.saturating_add(amount).clamp(0, MAX_KOIN_STORE)
    };
    u.insert("koin".into(), Value::from(next));
}

fn mutate_exp_map(u: &mut serde_json::Map<String, Value>, amount: i64) {
    let old = u.get("exp").and_then(Value::as_i64).unwrap_or(0);
    if old == -1 {
        u.insert("exp".into(), Value::from(-1));
        return;
    }
    let next = old.saturating_add(amount).clamp(0, MAX_EXP_STORE);
    u.insert("exp".into(), Value::from(next));
    let old_level = old.div_euclid(10_000) + 1;
    let new_level = next.div_euclid(10_000) + 1;
    if new_level > old_level {
        if !u.get("rpg").is_some_and(Value::is_object) {
            u.insert("rpg".into(), Value::Object(Default::default()));
        }
        if let Some(rpg) = u.get_mut("rpg").and_then(Value::as_object_mut) {
            let max_health = 100 + (new_level - 1) * 10;
            let max_mana = 100 + (new_level - 1) * 5;
            let max_stamina = 100 + (new_level - 1) * 5;
            rpg.insert("level".into(), Value::from(new_level));
            rpg.insert("maxHealth".into(), Value::from(max_health));
            rpg.insert("maxMana".into(), Value::from(max_mana));
            rpg.insert("maxStamina".into(), Value::from(max_stamina));
            rpg.insert("health".into(), Value::from(max_health));
            rpg.insert("mana".into(), Value::from(max_mana));
            rpg.insert("stamina".into(), Value::from(max_stamina));
        }
    }
}

pub(super) fn mutate_exp(user: &mut Value, amount: i64) {
    let Some(u) = user.as_object_mut() else {
        return;
    };
    mutate_exp_map(u, amount);
}

pub(super) fn mutate_energi(user: &mut Value, amount: i64, fallback: i64) {
    let Some(u) = user.as_object_mut() else {
        return;
    };
    let cur = u.get("energi").and_then(Value::as_i64).unwrap_or(fallback);
    let next = if cur == -1 {
        if amount < 0 {
            (25i64.saturating_add(amount)).max(0)
        } else {
            -1
        }
    } else {
        cur.saturating_add(amount).max(0)
    };
    u.insert("energi".into(), Value::from(next));
}

pub(super) fn mutate_rpg(user: &mut Value, key: &str, amount: i64) {
    let Some(u) = user.as_object_mut() else {
        return;
    };
    if !u.get("rpg").is_some_and(Value::is_object) {
        u.insert("rpg".into(), Value::Object(Default::default()));
    }
    if let Some(rpg) = u.get_mut("rpg").and_then(Value::as_object_mut) {
        let cur = rpg.get(key).and_then(Value::as_i64).unwrap_or(0);
        rpg.insert(
            key.to_string(),
            Value::from(cur.saturating_add(amount).max(0)),
        );
    }
}

pub(super) fn mutate_inventory(user: &mut Value, item: &str, amount: i64) {
    let Some(u) = user.as_object_mut() else {
        return;
    };
    if !u.get("inventory").is_some_and(Value::is_object) {
        u.insert("inventory".into(), Value::Object(Default::default()));
    }
    if let Some(inv) = u.get_mut("inventory").and_then(Value::as_object_mut) {
        let cur = inv.get(item).and_then(Value::as_i64).unwrap_or(0);
        inv.insert(
            item.to_string(),
            Value::from(cur.saturating_add(amount).max(0)),
        );
    }
}

/// Terapkan data user ke `users[key]`.
///
/// Map user yang ada dikloning, field default/legacy dihitung, lalu ditulis
/// balik sekali di akhir. Dua invariant:
///
/// 1. Key di `USER_SET_OVERRIDDEN` tidak disalin mentah; nilainya dihitung
///    ulang dari `data`/`existing`/default. `name` kosong jatuh ke existing
///    atau `"Unknown"`.
/// 2. `rpg`/`inventory` digabung satu level, bukan diganti, supaya plugin yang
///    hanya menulis satu key tidak menghapus key lain.
pub fn apply_set_user(users: &mut Value, key: &str, data: &Value, now_ms: i64) {
    let mut u = users
        .get(key)
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default()));
    let u = u.as_object_mut().expect("dijamin object di atas");

    // Field legacy `balance`/`limit` dimigrasikan ke `koin`/`energi` lalu
    // dihapus supaya tidak ikut tersimpan.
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
                && k != KOIN_DELTA_KEY
                && k != EXP_DELTA_KEY
                && k != INVENTORY_DELTA_KEY
                && !USER_SET_OVERRIDDEN.contains(&k.as_str())
            {
                u.insert(k.clone(), v.clone());
            }
        }
    }

    // Saldo sebelum default `energi` disuntikkan. Delta energi harus memakai
    // fallback tier kalau user belum punya record.
    let base_energi = u.get("energi").and_then(Value::as_i64);

    // Null dianggap tidak ada; `0` dan string kosong tetap tersimpan.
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

    // Gabung satu level bila kedua sisi objek; selain itu nilai baru menang.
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
                    _ => m = dv.clone(),
                }
                m
            }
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

    let name = data
        .get("name")
        .filter(|v| is_filled(v))
        .or_else(|| u.get("name").filter(|v| is_filled(v)))
        .cloned()
        .unwrap_or_else(|| Value::from("Unknown"));
    let access = data
        .get("access")
        .filter(|v| is_filled(v))
        .or_else(|| u.get("access").filter(|v| is_filled(v)))
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let lid = if is_lid {
        Value::from(clean)
    } else {
        u.get("lid").cloned().unwrap_or(Value::Null)
    };
    let has_koin_delta = data.get(KOIN_DELTA_KEY).and_then(Value::as_i64).is_some();
    let has_exp_delta = data.get(EXP_DELTA_KEY).and_then(Value::as_i64).is_some();
    let has_inventory_delta = data.get(INVENTORY_DELTA_KEY).is_some_and(Value::is_object);
    let rpg = merged("rpg");
    let inventory = if has_inventory_delta {
        u.get("inventory")
            .cloned()
            .filter(Value::is_object)
            .unwrap_or_else(|| Value::Object(Default::default()))
    } else {
        merged("inventory")
    };
    let koin_value = if has_koin_delta {
        u.get("koin")
            .cloned()
            .filter(|v| !v.is_null())
            .unwrap_or_else(|| Value::from(existing_balance))
    } else {
        num_or("koin", Value::from(existing_balance))
    };
    let exp_value = if has_exp_delta {
        u.get("exp")
            .cloned()
            .filter(|v| !v.is_null())
            .unwrap_or_else(|| Value::from(0))
    } else {
        num_or("exp", Value::from(0))
    };

    // Semua nilai dihitung dulu, lalu ditulis sekali; `num_or`/`merged` membaca
    // `u`, jadi `u.insert` tidak boleh diselang di antara perhitungan.
    let rpg_level = rpg.get("level").and_then(Value::as_i64);
    let level_value = if data.get("level").is_some() {
        num_or("level", Value::from(1))
    } else if let Some(level) = rpg_level {
        Value::from(level)
    } else {
        num_or("level", Value::from(1))
    };
    let fields: Vec<(&str, Value)> = vec![
        ("jid", num()),
        ("lid", lid),
        ("name", name),
        ("number", num()),
        ("energi", num_or("energi", Value::from(existing_limit))),
        ("isPremium", num_or("isPremium", Value::from(false))),
        ("isBanned", num_or("isBanned", Value::from(false))),
        ("exp", exp_value),
        ("level", level_value),
        ("koin", koin_value),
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
    // Urutan penulisan field mengikuti skema user yang tersimpan.
    for (k, v) in fields {
        u.insert(k.to_string(), v);
    }

    if let Some(delta) = data.get(KOIN_DELTA_KEY).and_then(Value::as_i64) {
        let current = u.get("koin").and_then(Value::as_i64).unwrap_or(0);
        let next = if current == -1 {
            -1
        } else {
            current.saturating_add(delta).clamp(0, 9_000_000_000_000)
        };
        u.insert("koin".to_string(), Value::from(next));
    }

    if let Some(delta) = data.get(EXP_DELTA_KEY).and_then(Value::as_i64) {
        mutate_exp_map(u, delta);
    }

    if let Some(delta) = data.get(INVENTORY_DELTA_KEY).and_then(Value::as_object) {
        if !u.get("inventory").is_some_and(Value::is_object) {
            u.insert("inventory".to_string(), Value::Object(Default::default()));
        }
        if let Some(inv) = u.get_mut("inventory").and_then(Value::as_object_mut) {
            for (item, amount) in delta {
                let Some(amount) = amount.as_i64() else {
                    continue;
                };
                let cur = inv.get(item).and_then(Value::as_i64).unwrap_or(0);
                inv.insert(item.clone(), Value::from(cur.saturating_add(amount).max(0)));
            }
        }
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

/// Terapkan data grup ke `groups[jid]`.
pub fn apply_set_group(groups: &mut Value, jid: &str, data: &Value) {
    let mut g_value = groups
        .get(jid)
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default()));
    let g = g_value.as_object_mut().expect("dijamin object di atas");

    // Field yang dikirim digabung lebih dulu; field lain ikut diwarisi.
    if let Some(d) = data.as_object() {
        for (k, v) in d {
            g.insert(k.clone(), v.clone());
        }
    }

    // Nilai null dianggap tidak ada; field yang punya default diisi bila
    // kosong. Dihitung semua dulu supaya tidak ada `&g` hidup sementara
    // `g` di-`insert`.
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
    let toggles: Vec<(&str, Value)> = vec![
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
        ("nsfw", pick("nsfw", Value::from(false))),
        ("warnings", pick("warnings", Value::Array(Vec::new()))),
    ];
    for (field, v) in toggles {
        g.insert(field.to_string(), v);
    }
    // `welcomeMsg`/`goodbyeMsg`/`intro` tidak punya default; key yang tidak
    // ada tetap `null` di JSON supaya bentuk skema stabil saat serialisasi.
    for field in ["welcomeMsg", "goodbyeMsg", "intro"] {
        g.entry(field.to_string()).or_insert(Value::Null);
        if let Some(v) = data.get(field) {
            g.insert(field.to_string(), v.clone());
        }
    }
    g.entry("chat".to_string())
        .or_insert_with(|| Value::Object(Default::default()));
    // `name` dihitung dari objek yang sudah ter-merge, jadi `name` existing
    // tidak hilang oleh default.
    let name = data
        .get("name")
        .filter(|v| is_filled(v))
        .or_else(|| g.get("name").filter(|v| is_filled(v)))
        .cloned()
        .unwrap_or_else(|| Value::from("Unknown Group"));
    g.insert("jid".into(), Value::from(jid));
    g.insert("name".into(), name);

    if let Some(root) = groups.as_object_mut() {
        root.insert(jid.to_string(), g_value);
    }
}

/// Key internal untuk menerapkan potongan energi secara atomik saat
/// `apply_set_user` berjalan. Tidak pernah ikut tersimpan ke user.
pub(super) const ENERGI_DELTA_KEY: &str = "_energiDelta";
pub(super) const ENERGI_FALLBACK_KEY: &str = "_energiFallback";
pub(super) const KOIN_DELTA_KEY: &str = "_koinDelta";
pub(super) const EXP_DELTA_KEY: &str = "_expDelta";
pub(super) const INVENTORY_DELTA_KEY: &str = "_inventoryDelta";

/// Key yang ditulis ulang oleh `apply_set_user`; nilai yang dikirim plugin
/// untuk key ini dihitung ulang dari `data`/existing/default, bukan disalin
/// mentah lebih dulu.
pub(super) const USER_SET_OVERRIDDEN: &[&str] = &[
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
pub(super) const USER_KEY_LID_PREFIX: &str = "lid:";

/// Default `energi` untuk user baru tanpa field `limit` legacy.
pub(super) const DEFAULT_USER_LIMIT: i64 = 99_999;

/// Default toggle welcome/goodbye/leave untuk grup baru.
pub(super) const GROUP_TOGGLE_DEFAULT: bool = false;

/// Nilai JSON dianggap terisi bila bukan null, false, angka nol, atau string
/// kosong. Array dan object dianggap terisi walau kosong.
pub(super) fn is_filled(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// Format timestamp ISO-8601 UTC dengan milidetik, kompatibel dengan nilai
/// `lastSeen` yang tersimpan dan dibandingkan sebagai string ISO.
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
pub(super) fn civil_from_days(z: i64) -> (i64, u32, u32) {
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
        let Some(key) = normalize_user_key(sender) else {
            return UserState::default();
        };
        let user = self.user_arc_by_key(&key);
        if user.is_null() {
            return UserState::default();
        }
        UserState {
            access: access_grants(&user),
            is_registered: user
                .get("isRegistered")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }

    fn group_state(&self, chat: &str) -> Option<GroupState> {
        let g = self.group_arc(chat);
        if !g.is_object() {
            return None;
        }
        Some(GroupState {
            game: g.get("game").and_then(Value::as_bool),
            rpg: g.get("rpg").and_then(Value::as_bool),
            nsfw: g.get("nsfw").and_then(Value::as_bool),
        })
    }

    fn group_bot_mode(&self, chat: &str) -> String {
        let g = self.group_arc(chat);
        g.get("botMode")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("all")
            .to_string()
    }

    fn mode_settings(&self) -> ModeSettings {
        self.settings_with(|s| mode_settings_for_bot(s, &self.bot_id, self.is_jadibot))
    }

    fn group_overrides(&self, chat: &str) -> Option<GroupOverrides> {
        let g = self.group_arc(chat);
        if !g.is_object() {
            return None;
        }
        let f = |k: &str| g.get(k).and_then(Value::as_bool);
        Some(GroupOverrides {
            self_admin: f("selfAdmin"),
            public_admin: f("publicAdmin"),
            only_admin: f("onlyAdmin"),
        })
    }

    fn capprem(&self, name: &str) -> Option<bool> {
        self.settings_with(|s| capprem_from(s, name))
    }

    /// Uptime proses sejak `StoreContext` dibuat.
    fn uptime_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    /// `groups[chat].lang`, fallback bahasa default proses.
    fn lang_for(&self, chat: &str) -> String {
        self.group_arc(chat)
            .get("lang")
            .and_then(Value::as_str)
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
    fn canonical_key(&self, key: &str) -> String {
        if !key.starts_with("lid:") {
            return key.to_string();
        }
        let Some(rel) = &self.relational else {
            return key.to_string();
        };
        let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
        merge::resolve_key(&mut c, key).unwrap_or_else(|_| key.to_string())
    }

    fn user_by_key(&self, key: &str) -> Value {
        (*self.user_arc_by_key(key)).clone()
    }

    fn user_arc_by_key(&self, key: &str) -> Arc<Value> {
        let canonical = self.canonical_key(key);
        let key = canonical.as_str();
        if let Some(rel) = &self.relational {
            if let Some(v) = self
                .user_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(key)
            {
                return v;
            }
            let epoch = self.cache_epoch.load(std::sync::atomic::Ordering::Acquire);
            let value = {
                let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
                read::user_snapshot(&mut c, key)
                    .ok()
                    .flatten()
                    .unwrap_or(Value::Null)
            };
            let arc = Arc::new(value);
            if self.cache_epoch.load(std::sync::atomic::Ordering::Acquire) == epoch {
                self.user_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(key.to_string(), Arc::clone(&arc));
            }
            return arc;
        }
        Arc::new(
            self.read()
                .get("users")
                .and_then(|u| u.get(key))
                .cloned()
                .unwrap_or(Value::Null),
        )
    }

    fn settings_arc(&self) -> Option<Arc<Value>> {
        let rel = self.relational.as_ref()?;
        if let Some(v) = self
            .settings_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return Some(v);
        }
        let epoch = self.cache_epoch.load(std::sync::atomic::Ordering::Acquire);
        let value = {
            let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
            read::settings_snapshot(&mut c).ok()?
        };
        let arc = Arc::new(value);
        if self.cache_epoch.load(std::sync::atomic::Ordering::Acquire) == epoch {
            *self
                .settings_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&arc));
        }
        Some(arc)
    }

    fn settings_with<R>(&self, f: impl FnOnce(Option<&Value>) -> R) -> R {
        if let Some(arc) = self.settings_arc() {
            f(Some(arc.as_ref()))
        } else {
            let store = self.read();
            f(top(&store, "settings"))
        }
    }

    /// `users[key]` mentah untuk `sender` — objek yang di-Ctx jadi
    /// `user_data`. `Value::Null` kalau tidak ada.
    pub fn user_entry(&self, sender: &str) -> Value {
        let Some(key) = normalize_user_key(sender) else {
            return Value::Null;
        };
        self.user_by_key(&key)
    }

    pub fn user_exp(&self, sender: &str) -> Option<i64> {
        let key = self.canonical_key(&normalize_user_key(sender)?);
        if let Some(rel) = &self.relational {
            if let Some(v) = self
                .user_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key)
            {
                return v.get("exp").and_then(Value::as_i64);
            }
            let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
            return read::user_i64(&mut c, &key, "exp").ok().flatten();
        }
        self.read()
            .get("users")
            .and_then(|u| u.get(&key))
            .and_then(|u| u.get("exp"))
            .and_then(Value::as_i64)
    }

    pub fn user_energi(&self, sender: &str) -> Option<i64> {
        let key = self.canonical_key(&normalize_user_key(sender)?);
        if let Some(rel) = &self.relational {
            if let Some(v) = self
                .user_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key)
            {
                return v.get("energi").and_then(Value::as_i64);
            }
            let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
            return read::user_i64(&mut c, &key, "energi").ok().flatten();
        }
        self.read()
            .get("users")
            .and_then(|u| u.get(&key))
            .and_then(|u| u.get("energi"))
            .and_then(Value::as_i64)
    }

    /// Baca `groups[chat]` tanpa mengkloning seluruh JSON.
    pub fn group_with<R>(&self, chat: &str, f: impl FnOnce(&Value) -> R) -> R {
        f(self.group_arc(chat).as_ref())
    }

    /// `groups[chat]` mentah untuk `chat`, tanpa normalisasi JID.
    pub fn group_entry(&self, chat: &str) -> Value {
        (*self.group_arc(chat)).clone()
    }

    fn group_arc(&self, chat: &str) -> Arc<Value> {
        if let Some(rel) = &self.relational {
            if let Some(v) = self
                .group_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(chat)
            {
                return v;
            }
            let epoch = self.cache_epoch.load(std::sync::atomic::Ordering::Acquire);
            let value = {
                let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
                read::group_snapshot(&mut c, chat)
                    .ok()
                    .flatten()
                    .unwrap_or(Value::Null)
            };
            let arc = Arc::new(value);
            if self.cache_epoch.load(std::sync::atomic::Ordering::Acquire) == epoch {
                self.group_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(chat.to_string(), Arc::clone(&arc));
            }
            return arc;
        }
        Arc::new(
            self.read()
                .get("groups")
                .and_then(|g| g.get(chat))
                .cloned()
                .unwrap_or(Value::Null),
        )
    }

    /// `settings` mentah — objek yang jadi `Ctx::settings`.
    pub fn settings_entry(&self) -> Value {
        if self.relational.is_some() {
            return self
                .settings_arc()
                .map(|v| (*v).clone())
                .unwrap_or(Value::Null);
        }
        self.read().get("settings").cloned().unwrap_or(Value::Null)
    }

    /// Satu key `settings.<key>` saja — dipakai loop berkala supaya tidak
    /// mengkloning seluruh settings tiap tick.
    pub fn setting(&self, key: &str) -> Value {
        if self.relational.is_some() {
            return self
                .settings_arc()
                .and_then(|s| s.get(key).cloned())
                .unwrap_or(Value::Null);
        }
        self.read()
            .get("settings")
            .and_then(|s| s.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `settings.capenergi` — override biaya energi per plugin. Nilai `0`
    /// berarti command gratis dan harus tetap menang atas
    /// `plugin.config.energi`, jadi setiap key ikut dibaca. Key non-numerik
    /// diabaikan, bukan diperlakukan `0`.
    pub fn energy_overrides(&self) -> HashMap<String, i64> {
        self.settings_with(|s| {
            s.and_then(|s| s.get("capenergi"))
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_i64()?)))
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    /// `settings.energi`. `None` berarti setting tidak ada, jadi ikut
    /// [`resolve_energi_enabled`] dengan nilai config.
    pub fn energi_enabled_setting(&self) -> Option<bool> {
        self.settings_with(|s| s.and_then(|s| s.get("energi")).and_then(Value::as_bool))
    }

    /// Jumlah (users, premium, groups) dari seluruh store.
    ///
    /// Dipisah dari [`StoreContext::user_entry`] yang hanya membaca satu entri:
    /// kalau plugin menghitung sendiri dari `user_data`, ia akan melaporkan
    /// "1 user" untuk database berisi ribuan.
    ///
    /// Premium dihitung dari field `isPremium` yang tersimpan.
    pub fn store_totals(&self) -> (usize, usize, usize) {
        if let Some(v) = *self.totals.lock().unwrap_or_else(|e| e.into_inner()) {
            return v;
        }
        if let Some(rel) = &self.relational {
            let v = {
                let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
                read::store_totals(&mut c).unwrap_or((0, 0, 0))
            };
            *self.totals.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
            return v;
        }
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
        let v = (total_users, premium, total_groups);
        *self.totals.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
        v
    }

    pub fn leaderboard(
        &self,
        field: &str,
        me: &str,
        limit: usize,
    ) -> Option<oktz_plugin_api::LeaderboardSnapshot> {
        let rel = self.relational.as_ref()?;
        let me_key = normalize_user_key(me).map(|k| self.canonical_key(&k));
        let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
        read::leaderboard(&mut c, field, me_key.as_deref(), limit).ok()
    }
}

/// Snapshot store untuk plugin, dibaca dari `Arc` yang sama dengan pipeline.
pub(super) struct StoreSnapshot {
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
        let v = self.store.user_by_key(key);
        (!v.is_null()).then_some(v)
    }

    fn user_by_jid(&self, jid: &str) -> Option<Value> {
        let key = normalize_user_key(jid)?;
        let v = self.store.user_by_key(&key);
        (!v.is_null()).then_some(v)
    }

    fn user_by_phone(&self, phone: &str) -> Option<Value> {
        let v = self.store.user_by_key(phone);
        (!v.is_null()).then_some(v)
    }

    fn lid_for_number(&self, lid: &str) -> Option<String> {
        self.store.lid_for_number(lid)
    }

    fn user_count(&self) -> usize {
        self.store.store_totals().0
    }

    fn for_each_user(&self, f: &mut dyn FnMut(&str, &Value)) {
        if let Some(rel) = &self.store.relational {
            let mut after: Option<String> = None;
            loop {
                let keys = {
                    let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
                    read::user_keys_after(&mut c, after.as_deref(), 256).unwrap_or_default()
                };
                if keys.is_empty() {
                    break;
                }
                for key in keys {
                    after = Some(key.clone());
                    let value = self.store.user_by_key(&key);
                    if !value.is_null() {
                        f(&key, &value);
                    }
                }
            }
            return;
        }
        let store = self.store.read();
        if let Some(users) = store.get("users").and_then(Value::as_object) {
            for (key, value) in users {
                f(key, value);
            }
        }
    }

    fn group_count(&self) -> usize {
        self.store.store_totals().2
    }

    fn leaderboard(
        &self,
        field: &str,
        me: &str,
        limit: usize,
    ) -> Option<oktz_plugin_api::LeaderboardSnapshot> {
        self.store.leaderboard(field, me, limit)
    }

    fn for_each_group(&self, f: &mut dyn FnMut(&str, &Value)) {
        if let Some(rel) = &self.store.relational {
            let mut after: Option<String> = None;
            loop {
                let keys = {
                    let mut c = rel.lock().unwrap_or_else(|e| e.into_inner());
                    read::group_keys_after(&mut c, after.as_deref(), 256).unwrap_or_default()
                };
                if keys.is_empty() {
                    break;
                }
                for key in keys {
                    after = Some(key.clone());
                    let value = self.store.group_entry(&key);
                    if !value.is_null() {
                        f(&key, &value);
                    }
                }
            }
            return;
        }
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
pub(super) struct BerkasStore {
    inner: Arc<dyn Berkas>,
    view: StoreSnapshot,
}

impl BerkasStore {
    pub(super) fn baru(inner: Arc<dyn Berkas>, store: &Arc<StoreContext>) -> Self {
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

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::QueryableByName;
    use diesel::sql_types::{BigInt, Text};

    #[derive(QueryableByName)]
    struct JournalRow {
        #[diesel(sql_type = Text)]
        journal_mode: String,
    }

    #[derive(QueryableByName)]
    struct TimeoutRow {
        #[diesel(sql_type = BigInt)]
        timeout: i64,
    }

    #[derive(QueryableByName)]
    struct TempStoreRow {
        #[diesel(sql_type = BigInt)]
        temp_store: i64,
    }

    #[derive(QueryableByName)]
    struct SyncRow {
        #[diesel(sql_type = BigInt)]
        synchronous: i64,
    }

    #[derive(QueryableByName)]
    struct ForeignKeyRow {
        #[diesel(sql_type = BigInt)]
        foreign_keys: i64,
    }

    #[derive(QueryableByName)]
    struct CacheSizeRow {
        #[diesel(sql_type = BigInt)]
        cache_size: i64,
    }

    #[derive(QueryableByName)]
    struct MmapRow {
        #[diesel(sql_type = BigInt)]
        mmap_size: i64,
    }

    #[derive(QueryableByName)]
    struct JournalLimitRow {
        #[diesel(sql_type = BigInt)]
        journal_size_limit: i64,
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oktz-store-{name}-{}-{}",
            std::process::id(),
            crate::pipeline::now_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn for_each_user_paginates_all_rows() {
        let dir = temp_dir("paging");
        let ctx = Arc::new(StoreContext::open_relational(&dir.join("settings.json")).unwrap());
        {
            let rel = ctx.relational.as_ref().unwrap();
            let mut c = rel.lock().unwrap();
            for i in 0..300 {
                diesel::sql_query(
                    "INSERT INTO users (user_key, name, updated_at, revision, deleted, origin) VALUES (?1, 'U', 1, 1, 0, 'test')",
                )
                .bind::<diesel::sql_types::Text, _>(format!("6288{i:06}"))
                .execute(&mut *c)
                .unwrap();
            }
        }
        let view = StoreSnapshot {
            store: Arc::clone(&ctx),
        };
        let mut keys = Vec::new();
        oktz_plugin_api::StoreView::for_each_user(&view, &mut |k, _| keys.push(k.to_string()));
        assert_eq!(keys.len(), 300);
        assert_eq!(keys.first().map(String::as_str), Some("6288000000"));
        assert_eq!(keys.last().map(String::as_str), Some("6288000299"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_relational_live_connection_sets_wal_timeout_and_normal_sync() {
        let dir = temp_dir("pragmas");
        let ctx = StoreContext::open_relational(&dir.join("settings.json")).unwrap();
        let rel = ctx.relational.as_ref().unwrap();
        let mut c = rel.lock().unwrap();
        let mode: Vec<JournalRow> = diesel::sql_query("PRAGMA journal_mode")
            .load(&mut *c)
            .unwrap();
        assert_eq!(mode[0].journal_mode.to_ascii_lowercase(), "wal");
        let timeout: Vec<TimeoutRow> = diesel::sql_query("PRAGMA busy_timeout")
            .load(&mut *c)
            .unwrap();
        assert_eq!(timeout[0].timeout, 5_000);
        let temp: Vec<TempStoreRow> = diesel::sql_query("PRAGMA temp_store")
            .load(&mut *c)
            .unwrap();
        assert_eq!(temp[0].temp_store, 1);
        let sync: Vec<SyncRow> = diesel::sql_query("PRAGMA synchronous")
            .load(&mut *c)
            .unwrap();
        assert_eq!(sync[0].synchronous, 1);
        let fk: Vec<ForeignKeyRow> = diesel::sql_query("PRAGMA foreign_keys")
            .load(&mut *c)
            .unwrap();
        assert_eq!(fk[0].foreign_keys, 1);
        let cache: Vec<CacheSizeRow> = diesel::sql_query("PRAGMA cache_size")
            .load(&mut *c)
            .unwrap();
        assert_eq!(cache[0].cache_size, -1024);
        let mmap: Vec<MmapRow> = diesel::sql_query("PRAGMA mmap_size").load(&mut *c).unwrap();
        assert_eq!(mmap[0].mmap_size, 0);
        let journal: Vec<JournalLimitRow> = diesel::sql_query("PRAGMA journal_size_limit")
            .load(&mut *c)
            .unwrap();
        assert_eq!(journal[0].journal_size_limit, 67_108_864);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn row_cache_is_bounded_and_clear_releases_capacity() {
        let mut cache = RowCache::new(2);
        cache.insert("a".into(), Value::from(1));
        cache.insert("b".into(), Value::from(2));
        cache.insert("c".into(), Value::from(3));
        assert_eq!(cache.get("a"), None);
        assert_eq!(cache.get("b"), Some(Value::from(2)));
        assert_eq!(cache.get("c"), Some(Value::from(3)));
        cache.clear();
        assert_eq!(cache.get("b"), None);
        assert_eq!(cache.capacity(), 0);
    }

    #[test]
    fn apply_commit_failure_rolls_back_without_wedging_store() {
        let dir = temp_dir("commit-fail");
        let ctx = StoreContext::open_relational(&dir.join("settings.json")).unwrap();
        {
            let rel = ctx.relational.as_ref().unwrap();
            let mut c = rel.lock().unwrap();
            diesel::sql_query("PRAGMA defer_foreign_keys = ON")
                .execute(&mut *c)
                .unwrap();
        }
        let failed = ctx.apply(
            &[
                Mutation::AdjustKoin {
                    jid: "628111@s.whatsapp.net".into(),
                    delta: 25,
                },
                Mutation::AddGroupWarning {
                    jid: "120363@g.us".into(),
                    user_key: "628111".into(),
                    reason: "x".into(),
                    created_by: None,
                    created_at: 1,
                },
            ],
            10,
        );
        assert!(failed.is_err());
        ctx.apply(
            &[Mutation::AdjustKoin {
                jid: "628111@s.whatsapp.net".into(),
                delta: 7,
            }],
            20,
        )
        .expect("apply berikutnya harus tetap bisa membuka transaksi");
        assert_eq!(
            ctx.user_entry("628111@s.whatsapp.net")["koin"],
            Value::from(7)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn apply_async_matches_sync_apply_and_refreshes_caches() {
        let dir = temp_dir("async-apply");
        let ctx = StoreContext::open_relational(&dir.join("settings.json")).unwrap();
        assert_eq!(ctx.apply_async(&[], 5).await.unwrap(), 0);
        assert_eq!(
            ctx.apply_async(
                &[Mutation::AdjustKoin {
                    jid: "628222@s.whatsapp.net".into(),
                    delta: 11,
                }],
                10,
            )
            .await
            .unwrap(),
            1
        );
        assert_eq!(
            ctx.user_entry("628222@s.whatsapp.net")["koin"],
            Value::from(11)
        );
        ctx.apply_async(
            &[Mutation::AdjustKoin {
                jid: "628222@s.whatsapp.net".into(),
                delta: 9,
            }],
            20,
        )
        .await
        .unwrap();
        assert_eq!(
            ctx.user_entry("628222@s.whatsapp.net")["koin"],
            Value::from(20)
        );
        ctx.apply_async(
            &[Mutation::SetGroup {
                jid: "120363@g.us".into(),
                data: serde_json::json!({"botMode": "self", "lang": "id"}),
            }],
            20,
        )
        .await
        .unwrap();
        assert_eq!(
            ctx.group_entry("120363@g.us")["botMode"],
            Value::from("self")
        );
        assert_eq!(RouterContext::group_bot_mode(&ctx, "120363@g.us"), "self");
        assert_eq!(RouterContext::lang_for(&ctx, "120363@g.us"), "id");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
