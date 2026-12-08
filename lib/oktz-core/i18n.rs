use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

pub mod keys {
    pub const SYS_SUCCESS: &str = "sys.success";
    pub const SYS_ERROR: &str = "sys.error";
    pub const SYS_OWNER_ONLY: &str = "sys.owner_only";
    pub const SYS_PREMIUM_ONLY: &str = "sys.premium_only";
    pub const SYS_GROUP_ONLY: &str = "sys.group_only";
    pub const SYS_PRIVATE_ONLY: &str = "sys.private_only";
    pub const SYS_ADMIN_ONLY: &str = "sys.admin_only";
    pub const SYS_BOT_ADMIN_ONLY: &str = "sys.bot_admin_only";
    pub const SYS_COOLDOWN: &str = "sys.cooldown";
    pub const SYS_ENERGI_EXCEEDED: &str = "sys.energi_exceeded";
    pub const SYS_ENERGI_DENIED: &str = "sys.energi_denied";
    pub const SYS_LIMIT_DEDUCTED: &str = "sys.limit_deducted";
    pub const SYS_BANNED: &str = "sys.banned";
    pub const SYS_REJECT_CALL: &str = "sys.reject_call";
    pub const SYS_GAME_DISABLED: &str = "sys.game_disabled";
    pub const SYS_RPG_DISABLED: &str = "sys.rpg_disabled";
    pub const SYS_NSFW_DISABLED: &str = "sys.nsfw_disabled";
    pub const SYS_PARTNER_ONLY: &str = "sys.partner_only";
    pub const SYS_ERROR_TEMPLATE: &str = "sys.error_template";
    pub const SYS_AFK: &str = "sys.afk";
    pub const SYS_ONLY_GROUP: &str = "sys.only_group";
    pub const SYS_LANG_STATUS: &str = "sys.lang_status";
    pub const SYS_LANG_SET: &str = "sys.lang_set";
    pub const SYS_LANG_INVALID: &str = "sys.lang_invalid";
    pub const SYS_LANG_RESET: &str = "sys.lang_reset";
}

pub const DEFAULT_LANG: &str = "id";

/// Hanya `id` dan `en` yang ikut binary. Bahasa lain dibaca dari
/// [`lang_dir`] saat pertama dipakai, jadi menambah bahasa tidak perlu rilis.
const EMBEDDED: &[(&str, &str)] = &[
    ("id", include_str!("../../locales/id.json")),
    ("en", include_str!("../../locales/en.json")),
];

struct Catalog {
    map: HashMap<Box<str>, Arc<str>>,
}

struct Entry {
    cat: Arc<Catalog>,
    used: AtomicU64,
}

struct Cache {
    cap: usize,
    seq: AtomicU64,
    entries: HashMap<String, Entry>,
    failed: HashSet<String>,
}

fn cache() -> &'static RwLock<Cache> {
    static CACHE: OnceLock<RwLock<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        RwLock::new(Cache {
            cap: 0,
            seq: AtomicU64::new(0),
            entries: HashMap::new(),
            failed: HashSet::new(),
        })
    })
}

/// Folder bahasa non-embed. `OKTZ_LOCALE_DIR` kosong = `./locales`.
pub fn lang_dir() -> PathBuf {
    crate::env::Env::get("OKTZ_LOCALE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./locales"))
}

/// Kode yang tersedia: embedded + file `*.json` di [`lang_dir`].
pub fn available() -> Vec<String> {
    let mut codes: Vec<String> = EMBEDDED.iter().map(|(c, _)| (*c).to_string()).collect();
    if let Ok(rd) = std::fs::read_dir(lang_dir()) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                let code = stem.to_ascii_lowercase();
                if valid_code(&code) {
                    codes.push(code);
                }
            }
        }
    }
    codes.sort();
    codes.dedup();
    codes
}

/// Kode bahasa hanya huruf/angka/`-`/`_`; mencegah `../` ikut jadi path.
fn valid_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 16
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn is_known(code: &str) -> bool {
    EMBEDDED.iter().any(|(c, _)| *c == code)
        || valid_code(code) && lang_dir().join(format!("{code}.json")).is_file()
}

/// `true` kalau kode bahasa punya katalog (embedded atau file).
pub fn is_available(code: &str) -> bool {
    let c = code.trim().to_ascii_lowercase();
    valid_code(&c) && is_known(&c)
}

/// Kode yang file/nilai katalognya benar-benar bisa diparse. Dipakai `.lang`
/// supaya file rusak tidak bisa dipilih.
pub fn is_loadable(code: &str) -> bool {
    let code = code.trim().to_ascii_lowercase();
    if !valid_code(&code) {
        return false;
    }
    if EMBEDDED.iter().any(|(c, _)| *c == code) {
        return true;
    }
    load(&code).is_some()
}

/// `""`/kode tak dikenal/bahasa tanpa katalog → `id`.
pub fn normalize_lang(raw: &str) -> String {
    let code = raw.trim().to_ascii_lowercase();
    if valid_code(&code) && is_known(&code) {
        code
    } else {
        DEFAULT_LANG.to_string()
    }
}

pub fn default_lang() -> String {
    normalize_lang(&crate::env::Env::get_or("OKTZ_LANG", DEFAULT_LANG))
}

/// `0` = otomatis `min(4, jumlah bahasa tersedia)`.
pub fn set_capacity(n: usize) {
    let mut w = cache().write().unwrap_or_else(|e| e.into_inner());
    w.cap = n;
    enforce_cap(&mut w);
}

fn parse(raw: &str, code: &str) -> Option<Catalog> {
    let map: HashMap<String, String> = match serde_json::from_str(raw) {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(lang = code, error = %e, "katalog bahasa rusak; dilewati");
            return None;
        }
    };
    let reference = (code != DEFAULT_LANG).then(id_reference);
    let mut cat = HashMap::with_capacity(map.len());
    for (key, value) in map {
        if let Some(base) = reference.as_ref().and_then(|r| r.get(key.as_str()))
            && placeholders(base) != placeholders(&value)
        {
            tracing::warn!(lang = code, key = %key, "placeholder terjemahan beda; pakai teks id");
            cat.insert(key.into_boxed_str(), Arc::from(base.as_str()));
            continue;
        }
        cat.insert(key.into_boxed_str(), Arc::from(value.as_str()));
    }
    Some(Catalog { map: cat })
}

fn id_reference() -> &'static HashMap<String, String> {
    static ID: OnceLock<HashMap<String, String>> = OnceLock::new();
    ID.get_or_init(|| {
        let raw = EMBEDDED
            .iter()
            .find(|(c, _)| *c == DEFAULT_LANG)
            .map(|(_, r)| *r)
            .unwrap_or("{}");
        serde_json::from_str(raw).unwrap_or_default()
    })
}

/// Hanya `{identifier}` yang dianggap placeholder; `{` lain teks biasa.
fn placeholders(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        let name = &after[..close];
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            found.push(name);
        }
        rest = &after[close + 1..];
    }
    found.sort_unstable();
    found.dedup();
    found
}

fn load(code: &str) -> Option<Arc<Catalog>> {
    if let Some((_, raw)) = EMBEDDED.iter().find(|(c, _)| *c == code) {
        return parse(raw, code).map(Arc::new);
    }
    let raw = std::fs::read_to_string(lang_dir().join(format!("{code}.json"))).ok()?;
    parse(&raw, code).map(Arc::new)
}

fn effective_cap(cache: &Cache) -> usize {
    if cache.cap > 0 {
        cache.cap
    } else {
        available().len().clamp(1, 4)
    }
}

fn get(code: &str) -> Option<Arc<Catalog>> {
    {
        let r = cache().read().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = r.entries.get(code) {
            let tick = r.seq.fetch_add(1, Ordering::Relaxed);
            entry.used.store(tick, Ordering::Relaxed);
            return Some(entry.cat.clone());
        }
    }

    let mut w = cache().write().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = w.entries.get(code) {
        let tick = w.seq.fetch_add(1, Ordering::Relaxed);
        entry.used.store(tick, Ordering::Relaxed);
        return Some(entry.cat.clone());
    }
    if w.failed.contains(code) {
        return None;
    }
    let Some(cat) = load(code) else {
        w.failed.insert(code.to_string());
        return None;
    };
    let tick = w.seq.fetch_add(1, Ordering::Relaxed);
    w.entries.insert(
        code.to_string(),
        Entry {
            cat: cat.clone(),
            used: AtomicU64::new(tick),
        },
    );

    enforce_cap(&mut w);
    Some(cat)
}

fn enforce_cap(w: &mut Cache) {
    let cap = effective_cap(w);
    let pinned = default_lang();
    while w.entries.len() > cap {
        let victim = w
            .entries
            .iter()
            .filter(|(c, _)| c.as_str() != pinned)
            .min_by_key(|(_, e)| e.used.load(Ordering::Relaxed))
            .map(|(c, _)| c.clone());
        match victim {
            Some(code) => {
                w.entries.remove(&code);
            }
            None => break,
        }
    }
}

/// Teks untuk `key` dalam bahasa `lang`. Urutan: `lang` → `en` → `id` → key.
pub fn text(lang: &str, key: &'static str) -> Arc<str> {
    let code = normalize_lang(lang);
    for candidate in [code.as_str(), "en", DEFAULT_LANG] {
        if let Some(cat) = get(candidate)
            && let Some(value) = cat.map.get(key)
        {
            return value.clone();
        }
    }
    warn_missing_key(key);
    Arc::from(key)
}

fn warn_missing_key(key: &'static str) {
    static SEEN: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
    if seen.insert(key) {
        tracing::warn!(key, "kunci i18n tidak ada di katalog mana pun");
    }
}

/// Ganti `{nama}` yang ada di `vars`; placeholder tak dikenal dibiarkan.
pub fn fill(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push('{');
            rest = after;
            break;
        };
        let name = &after[..close];
        match vars.iter().find(|(k, _)| *k == name) {
            Some((_, value)) => {
                out.push_str(value);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
pub fn cached_langs() -> Vec<String> {
    cache()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .entries
        .keys()
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    static LOCK: Mutex<()> = Mutex::new(());

    fn serial() -> MutexGuard<'static, ()> {
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn id_text_comes_from_embedded_catalog() {
        let _g = serial();
        let t = text("id", keys::SYS_OWNER_ONLY);
        assert!(t.contains("Owner Only"));
        assert_eq!(
            &*t,
            "🔒 *Owner Only!* Hmph! Fitur ini cuma buat Owner bot. Kamu mana cukup? (｡•ˇ‸ˇ•｡)"
        );
    }

    #[test]
    fn unknown_key_returns_key_not_empty() {
        let _g = serial();
        assert_eq!(&*text("id", "sys.__tidak_ada__"), "sys.__tidak_ada__");
    }

    #[test]
    fn english_falls_back_to_id_for_untranslated_key() {
        let _g = serial();
        assert_eq!(&*text("en", "sys.test_id_only"), "hanya indonesia");
    }

    #[test]
    fn unknown_lang_falls_back_to_default_chain() {
        let _g = serial();
        assert_eq!(
            &*text("zz", keys::SYS_OWNER_ONLY),
            &*text("id", keys::SYS_OWNER_ONLY)
        );
    }

    #[test]
    fn normalize_lang_rejects_unknown_and_empty_codes() {
        let _g = serial();
        assert_eq!(normalize_lang(""), "id");
        assert_eq!(normalize_lang("zz"), "id");
        assert_eq!(normalize_lang("EN"), "en");
    }

    #[test]
    fn eviction_drops_least_recently_used_but_never_the_default() {
        let _g = serial();
        set_capacity(1);
        let _ = text("en", keys::SYS_OWNER_ONLY);
        let _ = text("id", keys::SYS_OWNER_ONLY);
        let cached = cached_langs();
        assert!(cached.contains(&"id".to_string()));
        assert!(!cached.contains(&"en".to_string()));
        set_capacity(0);
    }

    #[test]
    fn loadable_rejects_missing_file_and_unknown_code() {
        let _g = serial();
        assert!(is_loadable("id"));
        assert!(is_loadable("en"));
        assert!(!is_loadable("zz"));
        assert!(!is_loadable("../etc/passwd"));
    }

    #[test]
    fn fill_leaves_literal_braces_and_unknown_placeholders_alone() {
        let _g = serial();
        assert_eq!(fill("Sisa: {sisa}", &[("sisa", "50")]), "Sisa: 50");
        assert_eq!(fill("contoh {\"a\":1}", &[]), "contoh {\"a\":1}");
        assert_eq!(fill("{tidak_dikenal}", &[]), "{tidak_dikenal}");
    }

    #[test]
    fn concurrent_read_and_write_does_not_deadlock() {
        let _g = serial();
        let _ = text("id", keys::SYS_OWNER_ONLY);
        let handles: Vec<_> = (0..4)
            .map(|i| {
                std::thread::spawn(move || {
                    for _ in 0..200 {
                        if i == 0 {
                            set_capacity(2);
                        } else {
                            let _ = text("id", keys::SYS_OWNER_ONLY);
                        }
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().expect("thread tidak boleh panik atau deadlock");
        }
        set_capacity(0);
    }
}
