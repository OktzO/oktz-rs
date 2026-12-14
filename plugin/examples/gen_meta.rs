//! Menulis katalog `locales/id/meta.json` dari metadata compile-time plugin.
use std::collections::BTreeMap;

extern crate oktz_plugins;

fn main() {
    let mut map = BTreeMap::new();
    for p in oktz_plugin_api::all_plugins() {
        let meta = &p.meta;
        for (field, value) in [
            ("description", meta.description.as_str()),
            ("usage", meta.usage.as_str()),
            ("example", meta.example.as_str()),
        ] {
            if !value.is_empty() {
                map.insert(format!("meta.{}.{field}", meta.name), value.to_string());
            }
        }
    }
    println!("{}", serde_json::to_string_pretty(&map).unwrap_or_default());
}
