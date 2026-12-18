use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

fn extract_plugin_keys(source: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '/' {
            match chars.peek() {
                Some('/') => {
                    for n in chars.by_ref() {
                        if n == '\n' {
                            break;
                        }
                    }
                    continue;
                }
                Some('*') => {
                    chars.next();
                    let mut prev = '\0';
                    for n in chars.by_ref() {
                        if prev == '*' && n == '/' {
                            break;
                        }
                        prev = n;
                    }
                    continue;
                }
                _ => {}
            }
        }
        if c != '"' {
            continue;
        }
        let mut lit = String::new();
        while let Some(n) = chars.next() {
            match n {
                '\\' => {
                    if let Some(escaped) = chars.next() {
                        lit.push(escaped);
                    }
                }
                '"' => break,
                other => lit.push(other),
            }
        }
        if lit.starts_with("plugins.") && lit.len() > "plugins.".len() {
            keys.push(lit);
        }
    }
    keys
}

fn collect_rs(dir: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).expect("baca dir plugin/src") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs")
            && let Ok(source) = fs::read_to_string(&path)
        {
            out.extend(extract_plugin_keys(&source));
        }
    }
}

fn collect_locale_keys(dir: &Path, out: &mut BTreeSet<String>) {
    for entry in fs::read_dir(dir).expect("baca dir locales") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            collect_locale_keys(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("json")
            && let Ok(raw) = fs::read_to_string(&path)
            && let Ok(serde_json::Value::Object(map)) = serde_json::from_str(&raw)
        {
            out.extend(map.keys().cloned().filter(|k| k.starts_with("plugins.")));
        }
    }
}

fn catalog(lang: &str) -> BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("locales")
        .join(lang);
    let mut keys = BTreeSet::new();
    collect_locale_keys(&root, &mut keys);
    keys
}

#[test]
fn extracts_plugin_keys_from_source() {
    let keys = extract_plugin_keys(
        r#"let a = ctx.tr("plugins.foo.bar"); // "plugins.comment.ignore"
let b = "plugins.foo.baz-x"; let c = "bukan.plugins.x"; let d = "plugins.Bad Key";"#,
    );
    assert_eq!(
        keys,
        ["plugins.foo.bar", "plugins.foo.baz-x", "plugins.Bad Key"]
    );
}

#[test]
fn every_plugin_key_used_in_source_exists_in_both_catalogs() {
    let mut source_keys = Vec::new();
    let plugin_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin/src");
    collect_rs(&plugin_src, &mut source_keys);

    let id = catalog("id");
    let en = catalog("en");
    for key in source_keys {
        assert!(
            key.chars().all(|ch| ch.is_ascii_lowercase()
                || ch.is_ascii_digit()
                || matches!(ch, '.' | '_' | '-')),
            "key {key} punya karakter tidak valid"
        );
        assert!(
            id.contains(&key),
            "key {key} dipakai di source tapi hilang dari locales/id"
        );
        assert!(
            en.contains(&key),
            "key {key} dipakai di source tapi hilang dari locales/en"
        );
    }
    for key in &id {
        assert!(
            en.contains(key),
            "key {key} ada di locales/id tapi hilang dari locales/en"
        );
    }
    for key in &en {
        assert!(
            id.contains(key),
            "key {key} ada di locales/en tapi hilang dari locales/id"
        );
    }
}
