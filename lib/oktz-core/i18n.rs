use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

pub mod keys {
    pub mod sys {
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
        pub const SYS_PLUGIN_ERROR: &str = "sys.plugin_error";
    }
    pub mod log {}
    pub mod router {}
    pub mod pipeline {}
    pub mod menu {}

    pub use sys::*;
}

pub const DEFAULT_LANG: &str = "id";

const EMBEDDED_ID: &[(&str, &str)] = &[
    ("sys", include_str!("../../locales/id/sys.json")),
    ("log", include_str!("../../locales/id/log.json")),
    ("router", include_str!("../../locales/id/router.json")),
    ("pipeline", include_str!("../../locales/id/pipeline.json")),
    ("menu", include_str!("../../locales/id/menu.json")),
    ("meta", include_str!("../../locales/id/meta.json")),
];

const EMBEDDED_EN: &[(&str, &str)] = &[
    ("sys", include_str!("../../locales/en/sys.json")),
    ("log", include_str!("../../locales/en/log.json")),
    ("router", include_str!("../../locales/en/router.json")),
    ("pipeline", include_str!("../../locales/en/pipeline.json")),
    ("menu", include_str!("../../locales/en/menu.json")),
    ("meta", include_str!("../../locales/en/meta.json")),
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

/// Kode yang tersedia: embedded + file `*.json` atau folder `<code>/` di [`lang_dir`].
pub fn available() -> Vec<String> {
    let mut codes = vec!["id".to_string(), "en".to_string()];
    if let Ok(rd) = std::fs::read_dir(lang_dir()) {
        for entry in rd.flatten() {
            let path = entry.path();
            let code = if path.is_dir() {
                path.file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
            } else if path.extension().and_then(|s| s.to_str()) == Some("json") {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
            } else {
                None
            };
            if let Some(code) = code
                && valid_code(&code)
            {
                codes.push(code);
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
    code == "id"
        || code == "en"
        || (valid_code(code) && {
            let dir = lang_dir().join(code);
            dir.is_dir() || lang_dir().join(format!("{code}.json")).is_file()
        })
}

/// `true` kalau kode bahasa punya katalog (embedded atau file/folder).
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
    if code == "id" || code == "en" {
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

fn parse_map(map: HashMap<String, String>, code: &str) -> Option<Catalog> {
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
        let mut map = HashMap::new();
        for (_, raw) in EMBEDDED_ID {
            if let Ok(m) = serde_json::from_str::<HashMap<String, String>>(raw) {
                map.extend(m);
            }
        }
        map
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
    let mut map = HashMap::new();

    if code == "id" || code == "en" {
        let embedded = if code == "id" {
            EMBEDDED_ID
        } else {
            EMBEDDED_EN
        };
        for (name, raw) in embedded {
            let m: HashMap<String, String> = match serde_json::from_str(raw) {
                Ok(m) => m,
                Err(e) => {
                    tracing::error!(lang = code, module = name, error = %e, "embedded catalog module corrupt");
                    continue;
                }
            };
            map.extend(m);
        }
        return parse_map(map, code).map(Arc::new);
    }

    // External
    let single_file = lang_dir().join(format!("{code}.json"));
    if single_file.is_file()
        && let Ok(raw) = std::fs::read_to_string(single_file)
        && let Ok(m) = serde_json::from_str::<HashMap<String, String>>(&raw)
    {
        map.extend(m);
    }

    let dir = lang_dir().join(code);
    if dir.is_dir() {
        load_dir(&mut map, &dir);
        let plugins = dir.join("plugins");
        if plugins.is_dir() {
            load_dir(&mut map, &plugins);
        }
    }

    if map.is_empty() {
        return None;
    }
    parse_map(map, code).map(Arc::new)
}

fn load_dir(map: &mut HashMap<String, String>, dir: &PathBuf) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json")
                && let Ok(raw) = std::fs::read_to_string(&path)
                && let Ok(m) = serde_json::from_str::<HashMap<String, String>>(&raw)
            {
                map.extend(m);
            }
        }
    }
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
    if let Some(v) = try_text(lang, key) {
        return v;
    }
    warn_missing_key(key);
    Arc::from(key)
}

/// Coba ambil teks tanpa log peringatan jika tidak ada.
pub fn try_text(lang: &str, key: &str) -> Option<Arc<str>> {
    let code = normalize_lang(lang);
    for candidate in [code.as_str(), "en", DEFAULT_LANG] {
        if let Some(cat) = get(candidate)
            && let Some(value) = cat.map.get(key)
        {
            return Some(value.clone());
        }
    }
    None
}

pub fn log_text(key: &'static str) -> Arc<str> {
    text("en", key)
}

pub fn log_fill(key: &'static str, vars: &[(&str, &str)]) -> String {
    fill(&log_text(key), vars)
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
    fn try_text_returns_none_for_missing_dynamic_key_without_warning() {
        let _g = serial();
        assert!(try_text("en", "meta.__tidak_ada__.description").is_none());
    }

    #[test]
    fn external_modular_locale_directory_loads_and_merges() {
        let _g = serial();
        let tmp = std::env::temp_dir().join(format!("oktz_i18n_test_{}", std::process::id()));
        let fr = tmp.join("fr");
        std::fs::create_dir_all(&fr).unwrap();
        std::fs::write(fr.join("sys.json"), r#"{"sys.success": "Succès"}"#).unwrap();
        std::fs::write(fr.join("extra.json"), r#"{"extra.val": "Oui"}"#).unwrap();

        let old = std::env::var("OKTZ_LOCALE_DIR");
        unsafe {
            std::env::set_var("OKTZ_LOCALE_DIR", tmp.to_str().unwrap());
        }

        assert!(is_available("fr"));
        assert!(is_loadable("fr"));
        assert_eq!(&*text("fr", keys::SYS_SUCCESS), "Succès");
        assert_eq!(&*text("fr", "extra.val"), "Oui");

        unsafe {
            match old {
                Ok(v) => std::env::set_var("OKTZ_LOCALE_DIR", v),
                Err(_) => std::env::remove_var("OKTZ_LOCALE_DIR"),
            }
        }
        std::fs::remove_dir_all(tmp).ok();
    }

    #[test]
    fn id_and_en_embedded_modules_have_no_duplicates_and_full_parity() {
        // Parse setiap modul id dan en: pastikan tidak ada key ganda antar modul
        // dalam satu bahasa, setiap key id (kecuali sys.test_id_only) ada di en,
        // setiap key en ada di id, dan placeholders(&id_val) == placeholders(&en_val).

        let mut id_keys = HashMap::new();
        for (name, raw) in EMBEDDED_ID {
            let m: HashMap<String, String> = serde_json::from_str(raw).expect(name);
            for (k, v) in m {
                if id_keys.insert(k.clone(), v).is_some() {
                    panic!("Duplicate key {} in id modules (found in {})", k, name);
                }
            }
        }

        let mut en_keys = HashMap::new();
        for (name, raw) in EMBEDDED_EN {
            let m: HashMap<String, String> = serde_json::from_str(raw).expect(name);
            for (k, v) in m {
                if en_keys.insert(k.clone(), v).is_some() {
                    panic!("Duplicate key {} in en modules (found in {})", k, name);
                }
            }
        }

        for (k, id_v) in &id_keys {
            if k == "sys.test_id_only" {
                continue;
            }
            let en_v = en_keys
                .get(k)
                .unwrap_or_else(|| panic!("Key {} missing in en", k));
            assert_eq!(
                placeholders(id_v),
                placeholders(en_v),
                "Placeholder mismatch in {}",
                k
            );
        }

        for k in en_keys.keys() {
            assert!(id_keys.contains_key(k), "Key {} missing in id", k);
        }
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
