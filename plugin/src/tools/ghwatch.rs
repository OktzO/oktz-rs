//! Monitor repository GitHub per grup (notifikasi event + preview website).

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

const SETTING_KEY: &str = "githubMonitor";
const MIN_INTERVAL_MS: i64 = 60_000;
const MAX_INTERVAL_MS: i64 = 3_600_000;
const MAX_REPOS_PER_GROUP: usize = 20;
const MAX_REPOS_TOTAL: usize = 100;
const DEFAULT_INTERVAL_MS: i64 = 900_000;
// Tiap siklus poll = 1 request events + 1 request commits.
const REQUESTS_PER_POLL: i64 = 2;
const NO_TOKEN_LIMIT: i64 = 60;
const TOKEN_LIMIT: i64 = 4500;

const HELP: &str = "*ɢɪᴛʜᴜʙ ᴡᴀᴛᴄʜ*\n\n> `.ghwatch <interval> <user/repo>`\n> Contoh: `.ghwatch 5m tulir/whatsmeow`\n> `.ghwatch 5m tulir/whatsmeow <link saluran>`\n\n• Interval: *1m* sampai *1h*\n• Tanpa arg ke-3: notifikasi hanya ke grup ini\n• Dengan link/ID saluran (`@newsletter`): grup ini + saluran itu\n• `.ghwatch` — daftar watch\n• `.ghwatch delete <user/repo>`\n• `.ghwatch off` / `.ghwatch on`";

pub(crate) fn parse_interval(raw: &str) -> Option<i64> {
    let raw = raw.trim().to_ascii_lowercase();
    let split = raw.find(|c: char| !c.is_ascii_digit()).unwrap_or(raw.len());
    if split == 0 {
        return None;
    }
    let value: i64 = raw[..split].parse().ok()?;
    let unit = match &raw[split..] {
        "m" | "menit" => 60_000,
        "h" | "jam" | "j" => 3_600_000,
        _ => return None,
    };
    let ms = value.checked_mul(unit)?;
    (MIN_INTERVAL_MS..=MAX_INTERVAL_MS)
        .contains(&ms)
        .then_some(ms)
}

pub(crate) fn format_interval(ms: i64) -> String {
    if ms % 3_600_000 == 0 {
        format!("{}h", ms / 3_600_000)
    } else {
        format!("{}m", ms / 60_000)
    }
}

pub(crate) fn normalize_repo(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.contains("://") {
        return None;
    }
    let (owner, repo) = raw.split_once('/')?;
    if owner.is_empty() || repo.is_empty() || repo.contains('/') {
        return None;
    }
    let valid = |s: &str| {
        s != "."
            && s != ".."
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    if !valid(owner) || !valid(repo) {
        return None;
    }
    Some(format!(
        "{}/{}",
        owner.to_ascii_lowercase(),
        repo.to_ascii_lowercase()
    ))
}

fn has_token() -> bool {
    std::env::var("GITHUB_TOKEN")
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
}

fn group_enabled(root: &Value, chat: &str) -> bool {
    root["groups"][chat]["enabled"].as_bool().unwrap_or(false)
}

/// Daftar repo unik beserta interval efektif minimum dari grup enabled.
fn unique_repos(root: &Value) -> HashMap<String, i64> {
    let mut min_iv: HashMap<String, i64> = HashMap::new();
    let Some(repos) = root.get("repos").and_then(Value::as_object) else {
        return min_iv;
    };
    for (repo, cfg) in repos {
        let Some(repo) = normalize_repo(repo) else {
            continue;
        };
        let iv = effective_interval(root, cfg);
        if iv > 0 {
            min_iv
                .entry(repo)
                .and_modify(|v| *v = (*v).min(iv))
                .or_insert(iv);
        }
    }
    min_iv
}

/// Interval efektif repo: minimum dari grup enabled yang menontonnya.
/// `0` = tidak ada grup enabled.
fn effective_interval(root: &Value, cfg: &Value) -> i64 {
    let Some(groups) = cfg.get("groups").and_then(Value::as_object) else {
        return 0;
    };
    let mut best = 0i64;
    for (jid, g) in groups {
        if !jid.ends_with("@g.us") || !group_enabled(root, jid) {
            continue;
        }
        let iv = g
            .get("intervalMs")
            .and_then(Value::as_i64)
            .unwrap_or(DEFAULT_INTERVAL_MS)
            .clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
        if best == 0 || iv < best {
            best = iv;
        }
    }
    best
}

fn quota_error(root: &Value, with_token: bool) -> Option<String> {
    let min_iv = unique_repos(root);
    let count = min_iv.len();
    if count > MAX_REPOS_TOTAL {
        return Some(format!(
            "❌ *BATAS REPO*\n\nMaksimal {MAX_REPOS_TOTAL} repo unik aktif."
        ));
    }
    let per_hour: i64 = min_iv
        .values()
        .map(|ms| ((3_600_000 + ms - 1) / ms) * REQUESTS_PER_POLL)
        .sum();
    let limit = if with_token {
        TOKEN_LIMIT
    } else {
        NO_TOKEN_LIMIT
    };
    if per_hour > limit {
        return Some(format!(
            "❌ *BATAS QUOTA GITHUB*\n\nEstimasi request: *{per_hour}/jam* (maks {limit}/jam{}).\nPerbesar interval atau pasang `GITHUB_TOKEN` di `.env`.",
            if with_token { "" } else { " tanpa token" }
        ));
    }
    None
}

fn push_unique(list: &mut Vec<Value>, item: &str) {
    if !list.iter().any(|v| v.as_str() == Some(item)) {
        list.push(json!(item));
    }
}

fn jid_newsletter_valid(raw: &str) -> bool {
    raw.strip_suffix("@newsletter")
        .is_some_and(|u| !u.is_empty() && u.bytes().all(|b| b.is_ascii_digit()))
}

/// Migrasi format lama `chats.<jid>.repos.<repo>` →
/// `repos.<repo>.groups.<jid>.{intervalMs,channels}`; entri baru yang sudah ada
/// dipertahankan (merge, bukan timpa).
fn migrate_legacy(root: &mut Value) {
    let Some(chats) = root.get("chats").and_then(Value::as_object).cloned() else {
        return;
    };
    if let Some(obj) = root.as_object_mut() {
        obj.remove("chats");
    }
    if !root.get("repos").is_some_and(Value::is_object) {
        root["repos"] = json!({});
    }
    if !root.get("groups").is_some_and(Value::is_object) {
        root["groups"] = json!({});
    }
    for (jid, chat) in chats {
        if !jid.ends_with("@g.us") {
            continue;
        }
        let enabled = chat.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let groups = root["groups"].as_object_mut().expect("groups object");
        groups
            .entry(jid.clone())
            .or_insert_with(|| json!({"enabled": enabled}));
        let Some(rs) = chat.get("repos").and_then(Value::as_object) else {
            continue;
        };
        for (repo, cfg) in rs {
            let Some(repo) = normalize_repo(repo) else {
                continue;
            };
            let iv = cfg
                .get("intervalMs")
                .and_then(Value::as_i64)
                .unwrap_or(DEFAULT_INTERVAL_MS)
                .clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
            let obj = repo_entry(root, &repo);
            let g = group_entry_mut(obj, &jid);
            if !g.contains_key("intervalMs") {
                g.insert("intervalMs".into(), json!(iv));
            }
            let channels = g["channels"].as_array_mut().expect("channels");
            for ch in cfg
                .get("channels")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let ch = ch.trim();
                if jid_newsletter_valid(ch) {
                    push_unique(channels, ch);
                }
            }
        }
    }
}

fn ensure_root(settings: Option<&Value>) -> Value {
    let mut root = settings.cloned().unwrap_or(Value::Null);
    if !root.is_object() {
        root = json!({});
    }
    migrate_legacy(&mut root);
    if !root.get("repos").is_some_and(Value::is_object) {
        root["repos"] = json!({});
    }
    if !root.get("groups").is_some_and(Value::is_object) {
        root["groups"] = json!({});
    }
    root
}

fn repo_entry<'a>(root: &'a mut Value, repo: &str) -> &'a mut Map<String, Value> {
    let repos = root["repos"].as_object_mut().expect("repos object");
    let entry = repos
        .entry(repo.to_string())
        .or_insert_with(|| json!({"groups": {}}));
    if !entry.is_object() {
        *entry = json!({"groups": {}});
    }
    let obj = entry.as_object_mut().expect("repo object");
    if !obj.get("groups").is_some_and(Value::is_object) {
        obj.insert("groups".into(), json!({}));
    }
    obj
}

fn group_entry_mut<'a>(
    repo_obj: &'a mut Map<String, Value>,
    chat: &str,
) -> &'a mut Map<String, Value> {
    if !repo_obj.get("groups").is_some_and(Value::is_object) {
        repo_obj.insert("groups".into(), json!({}));
    }
    let groups = repo_obj["groups"].as_object_mut().expect("groups object");
    let g = groups.entry(chat.to_string()).or_insert_with(|| json!({}));
    if !g.is_object() {
        *g = json!({});
    }
    let gobj = g.as_object_mut().expect("group object");
    if !gobj.get("channels").is_some_and(Value::is_array) {
        gobj.insert("channels".into(), json!([]));
    }
    gobj
}

fn group_has_repo(root: &Value, chat: &str) -> bool {
    root["repos"]
        .as_object()
        .is_some_and(|repos| repos.values().any(|cfg| cfg["groups"].get(chat).is_some()))
}

/// Ambil kode/id saluran dari link `whatsapp.com/channel/<kode>` atau
/// teks JID/kode apa adanya.
fn kode_saluran(raw: &str) -> String {
    let raw = raw.trim();
    for marker in ["whatsapp.com/channel/", "wa.me/channel/"] {
        if let Some(pos) = raw.find(marker) {
            let rest = &raw[pos + marker.len()..];
            return rest
                .split(['/', '?', '#'])
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
        }
    }
    raw.to_string()
}

/// Resolve argumen saluran jadi JID `@newsletter`. JID langsung dilewatkan
/// tanpa jaringan; link/kode lewat `sock.jid_saluran`.
fn resolve_saluran(ctx: &Ctx, raw: &str) -> Option<String> {
    let kode = kode_saluran(raw);
    if kode.is_empty() {
        return None;
    }
    if jid_newsletter_valid(&kode) {
        return Some(kode);
    }
    if kode.ends_with("@newsletter") {
        return None;
    }
    let kode = if kode.bytes().all(|b| b.is_ascii_digit()) {
        format!("{kode}@newsletter")
    } else {
        kode
    };
    let jid = ctx.sock().jid_saluran(&kode).ok()?;
    let jid = jid.trim().to_string();
    jid_newsletter_valid(&jid).then_some(jid)
}

fn info_text(ctx: &Ctx) -> String {
    let root = ensure_root(ctx.setting(SETTING_KEY));
    let enabled = group_enabled(&root, &ctx.chat);
    let mut text = format!(
        "📡 *ɢɪᴛʜᴜʙ ᴡᴀᴛᴄʜ*\n\nStatus grup: *{}*\n",
        if enabled { "ON ✅" } else { "OFF ❌" }
    );
    let mine: Vec<(&String, &Value, &Value)> = root["repos"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.iter())
        .filter_map(|(repo, cfg)| cfg["groups"].get(&ctx.chat).map(|g| (repo, cfg, g)))
        .collect();
    if mine.is_empty() {
        text.push_str("\nBelum ada repo dipantau.\n");
    } else {
        text.push('\n');
        for (repo, cfg, g) in mine {
            let iv = g["intervalMs"].as_i64().unwrap_or(DEFAULT_INTERVAL_MS);
            text.push_str(&format!("• `{repo}` — tiap *{}*", format_interval(iv)));
            let groups = cfg["groups"].as_object().map_or(0, Map::len);
            let channels: Vec<&str> = g["channels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if channels.is_empty() {
                text.push_str(&format!(" · {} grup", groups));
            } else {
                text.push_str(&format!(" · {} grup · {}", groups, channels.join(", ")));
            }
            text.push('\n');
        }
    }
    text.push_str(&format!(
        "\nToken GitHub: *{}* (`GITHUB_TOKEN` di `.env`)\n\n",
        if has_token() { "ada" } else { "tidak ada" }
    ));
    text.push_str("> `.ghwatch <interval> <user/repo> [saluran]`\n> Interval *1m*–*1h*");
    text
}

#[plugin(
    name = "ghwatch",
    alias = ["ghmonitor", "githubmonitor", "monitorgh"],
    category = "tools",
    description = "Pantau repository GitHub dan kirim notifikasi event ke grup (+ saluran opsional)",
    usage = ".ghwatch <interval> <user/repo> [saluran]",
    example = ".ghwatch 5m tulir/whatsmeow",
    cooldown = 5,
    energi = 0,
    is_group = true,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = true,
    is_bot_admin = false
)]
pub fn ghwatch(ctx: Ctx) -> Reply {
    if !ctx.is_group {
        return Reply::text("❌ Command ini hanya untuk grup.");
    }
    if ctx.args.is_empty() {
        return Reply::text(info_text(&ctx));
    }
    let first = ctx.args[0].to_ascii_lowercase();
    match first.as_str() {
        "on" | "off" => {
            let on = first == "on";
            let mut root = ensure_root(ctx.setting(SETTING_KEY));
            root["groups"][&ctx.chat] = json!({"enabled": on});
            if on && let Some(err) = quota_error(&root, has_token()) {
                return Reply::text(err);
            }
            return Reply::text(format!(
                "📡 *ɢɪᴛʜᴜʙ ᴡᴀᴛᴄʜ*\n\nNotifikasi grup ini: *{}*",
                if on { "ON ✅" } else { "OFF ❌" }
            ))
            .with_reaction(if on { "✅" } else { "❌" })
            .with_mutation(Mutation::SetSetting {
                key: SETTING_KEY.into(),
                value: root,
            });
        }
        "del" | "hapus" | "remove" | "delete" => {
            let Some(repo) = ctx.args.get(1).and_then(|r| normalize_repo(r)) else {
                return Reply::text(HELP);
            };
            let mut root = ensure_root(ctx.setting(SETTING_KEY));
            let removed = {
                let repos = root["repos"].as_object_mut().expect("repos object");
                match repos.get_mut(&repo) {
                    Some(cfg) => cfg["groups"]
                        .as_object_mut()
                        .is_some_and(|g| g.remove(&ctx.chat).is_some()),
                    None => false,
                }
            };
            if !removed {
                return Reply::text(format!("❌ `{repo}` tidak ada di daftar grup ini."));
            }
            // Bersihkan repo tanpa grup tersisa.
            let empty = root["repos"]
                .get(&repo)
                .and_then(|cfg| cfg["groups"].as_object())
                .is_some_and(Map::is_empty);
            if empty && let Some(repos) = root["repos"].as_object_mut() {
                repos.remove(&repo);
            }
            if !group_has_repo(&root, &ctx.chat)
                && let Some(groups) = root["groups"].as_object_mut()
            {
                groups.remove(&ctx.chat);
            }
            return Reply::text(format!("✅ `{repo}` dihapus dari watch grup ini."))
                .with_reaction("✅")
                .with_mutation(Mutation::SetSetting {
                    key: SETTING_KEY.into(),
                    value: root,
                });
        }
        _ => {}
    }
    if ctx.args.len() < 2 {
        return Reply::text(HELP);
    }
    let Some(interval_ms) = parse_interval(&ctx.args[0]) else {
        return Reply::text(
            "❌ Format interval salah. Gunakan *1m*–*1h*, contoh `.ghwatch 5m tulir/whatsmeow`.",
        );
    };
    let Some(repo) = normalize_repo(&ctx.args[1]) else {
        return Reply::text(
            "❌ Format repo salah. Gunakan `<user>/<repo>`, contoh `tulir/whatsmeow`.",
        );
    };
    let saluran_arg = ctx.args.get(2).cloned();
    let channel_jid = match &saluran_arg {
        Some(raw) => match resolve_saluran(&ctx, raw) {
            Some(jid) => Some(jid),
            None => {
                return Reply::text(
                    "❌ Link/ID saluran tidak valid. Contoh `.ghwatch 5m tulir/whatsmeow https://whatsapp.com/channel/xxxxx`.",
                );
            }
        },
        None => None,
    };
    let mut root = ensure_root(ctx.setting(SETTING_KEY));
    let is_new = root["repos"]
        .get(&repo)
        .is_none_or(|cfg| cfg["groups"].get(&ctx.chat).is_none());
    if is_new {
        let per_group = root["repos"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
            .filter(|cfg| cfg["groups"].get(&ctx.chat).is_some())
            .count();
        if per_group >= MAX_REPOS_PER_GROUP {
            return Reply::text(format!(
                "❌ *BATAS GRUP*\n\nMaksimal {MAX_REPOS_PER_GROUP} repo per grup."
            ));
        }
    }
    {
        let entry = repo_entry(&mut root, &repo);
        let g = group_entry_mut(entry, &ctx.chat);
        g.insert("intervalMs".into(), json!(interval_ms));
        if let Some(ch) = &channel_jid {
            let channels = g["channels"].as_array_mut().expect("channels");
            push_unique(channels, ch);
        }
    }
    root["groups"][&ctx.chat] = json!({"enabled": true});
    if let Some(err) = quota_error(&root, has_token()) {
        return Reply::text(err);
    }
    let saluran_line = match &channel_jid {
        Some(ch) => format!("`{ch}`"),
        None => "tidak (grup ini saja)".to_string(),
    };
    let action = if channel_jid.is_some() {
        "ditambah/diperbarui"
    } else {
        "diperbarui"
    };
    Reply::text(format!(
        "✅ *ɢɪᴛʜᴜʙ ᴡᴀᴛᴄʜ*\n\n> {repo} {action}\n\n┌ *Interval* : {}\n├ *Grup* : aktif\n└ *Saluran* : {saluran_line}",
        format_interval(interval_ms)
    ))
    .with_reaction("✅")
    .with_mutation(Mutation::SetSetting {
        key: SETTING_KEY.into(),
        value: root,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn ctx_chat(chat: &str, settings: Value, args: &[&str]) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "ghwatch".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: chat.into(),
            is_group: true,
            text: args.join(" "),
            args: args.iter().map(|s| s.to_string()).collect(),
            settings,
            ..Default::default()
        }
    }

    fn ctx(settings: Value, args: &[&str]) -> Ctx {
        ctx_chat("120363@g.us", settings, args)
    }

    fn run(settings: Value, args: &[&str]) -> Reply {
        (oktz_plugin_api::find("ghwatch").unwrap().handler)(ctx(settings, args))
    }

    fn run_in(chat: &str, settings: Value, args: &[&str]) -> Reply {
        (oktz_plugin_api::find("ghwatch").unwrap().handler)(ctx_chat(chat, settings, args))
    }

    fn setting_mutation(r: &Reply) -> &Value {
        assert_eq!(r.mutations().len(), 1, "harus satu mutation");
        match &r.mutations()[0] {
            Mutation::SetSetting { key, value } => {
                assert_eq!(key, SETTING_KEY);
                value
            }
            other => panic!("harus SetSetting, dapat {other:?}"),
        }
    }

    #[test]
    fn metadata_plugin() {
        let p = oktz_plugin_api::find("ghwatch").unwrap();
        assert_eq!(p.meta.name, "ghwatch");
        assert_eq!(p.meta.alias, ["ghmonitor", "githubmonitor", "monitorgh"]);
        assert!(p.meta.is_group);
        assert!(!p.meta.is_private);
        assert!(p.meta.is_admin);
        assert_eq!(p.meta.usage, ".ghwatch <interval> <user/repo> [saluran]");
    }

    #[test]
    fn interval_1m_sampai_1h() {
        assert_eq!(parse_interval("1m"), Some(60_000));
        assert_eq!(parse_interval("5m"), Some(300_000));
        assert_eq!(parse_interval("1h"), Some(3_600_000));
        assert_eq!(parse_interval("60m"), Some(3_600_000));
        assert_eq!(parse_interval("30menit"), Some(1_800_000));
        assert_eq!(parse_interval("1jam"), Some(3_600_000));
        assert_eq!(parse_interval("59s"), None);
        assert_eq!(parse_interval("61m"), None);
        assert_eq!(parse_interval("0m"), None);
        assert_eq!(parse_interval("abc"), None);
    }

    #[test]
    fn add_repo_menyimpan_interval_dan_mengaktifkan_grup() {
        let r = run(json!({}), &["5m", "Tulir/WhatsMeow"]);
        let value = setting_mutation(&r);
        assert_eq!(value["groups"]["120363@g.us"]["enabled"], true);
        assert_eq!(
            value["repos"]["tulir/whatsmeow"]["groups"]["120363@g.us"]["intervalMs"],
            300_000
        );
        assert_eq!(
            value["repos"]["tulir/whatsmeow"]["groups"]["120363@g.us"]["channels"],
            json!([])
        );
        assert!(value.get("chats").is_none(), "format baru tanpa chats");
        assert!(r.text_body().unwrap().contains("*Interval* : 5m"));
    }

    #[test]
    fn add_repo_dengan_jid_saluran_menyimpan_channels() {
        let r = run(json!({}), &["5m", "a/b", "120@newsletter"]);
        let value = setting_mutation(&r);
        assert_eq!(
            value["repos"]["a/b"]["groups"]["120363@g.us"]["channels"],
            json!(["120@newsletter"])
        );
        assert!(r.text_body().unwrap().contains("120@newsletter"));
    }

    #[test]
    fn add_repo_tanpa_saluran_mempertahankan_channels_repo() {
        let s1 = json!({
            "groups": {"120363@g.us": {"enabled": true}},
            "repos": {
                "a/b": {
                    "groups": {
                        "120363@g.us": {"intervalMs": 300000, "channels": ["120@newsletter"]}
                    }
                }
            }
        });
        let r = run(json!({"githubMonitor": s1}), &["5m", "a/b"]);
        let value = setting_mutation(&r);
        assert_eq!(
            value["repos"]["a/b"]["groups"]["120363@g.us"]["channels"],
            json!(["120@newsletter"]),
            "arg ke-3 absen tidak menghapus channel grup"
        );
    }

    #[test]
    fn multi_group_share_satu_repo_tanpa_duplikat() {
        let a = setting_mutation(&run(json!({}), &["5m", "OktzO/oktz-rs"])).clone();
        let r = run_in(
            "222@g.us",
            json!({"githubMonitor": a}),
            &["10m", "oktzo/oktz-rs", "120@newsletter"],
        );
        let value = setting_mutation(&r);
        assert_eq!(value["repos"].as_object().unwrap().len(), 1);
        let repo = &value["repos"]["oktzo/oktz-rs"];
        assert_eq!(repo["groups"]["120363@g.us"]["intervalMs"], 300_000);
        assert_eq!(repo["groups"]["222@g.us"]["intervalMs"], 600_000);
        assert_eq!(
            repo["groups"]["222@g.us"]["channels"],
            json!(["120@newsletter"])
        );
        assert_eq!(repo["groups"]["120363@g.us"]["channels"], json!([]));
        assert_eq!(value["groups"]["120363@g.us"]["enabled"], true);
        assert_eq!(value["groups"]["222@g.us"]["enabled"], true);

        // Grup kedua tambah channel lain → channel per grup, bukan global.
        let c = setting_mutation(&run_in(
            "222@g.us",
            json!({"githubMonitor": value}),
            &["10m", "oktzo/oktz-rs", "999@newsletter"],
        ))
        .clone();
        assert_eq!(
            c["repos"]["oktzo/oktz-rs"]["groups"]["222@g.us"]["channels"],
            json!(["120@newsletter", "999@newsletter"])
        );
        assert_eq!(
            c["repos"]["oktzo/oktz-rs"]["groups"]["120363@g.us"]["channels"],
            json!([])
        );
    }

    #[test]
    fn delete_hanya_grup_ini_dan_bersihkan_saat_kosong() {
        let a = setting_mutation(&run(json!({}), &["5m", "oktzo/oktz-rs"])).clone();
        let ab = setting_mutation(&run_in(
            "222@g.us",
            json!({"githubMonitor": a}),
            &["10m", "oktzo/oktz-rs"],
        ))
        .clone();

        // Grup A delete: repo tetap untuk grup B, entri grup A dibuang.
        let del_a = run(json!({"githubMonitor": ab}), &["delete", "OktzO/oktz-rs"]);
        let after_a = setting_mutation(&del_a).clone();
        assert!(
            after_a["repos"]["oktzo/oktz-rs"]["groups"]
                .get("120363@g.us")
                .is_none()
        );
        assert!(
            !after_a["repos"]["oktzo/oktz-rs"]["groups"]["222@g.us"].is_null(),
            "grup B masih pakai repo"
        );
        assert!(after_a["groups"].get("120363@g.us").is_none());
        assert_eq!(after_a["groups"]["222@g.us"]["enabled"], true);

        // Grup B delete terakhir: repo + grup dibersihkan.
        let del_b = run_in(
            "222@g.us",
            json!({"githubMonitor": after_a}),
            &["delete", "oktzo/oktz-rs"],
        );
        let after_b = setting_mutation(&del_b);
        assert!(after_b["repos"].get("oktzo/oktz-rs").is_none());
        assert!(after_b["groups"].get("222@g.us").is_none());
    }

    #[test]
    fn delete_repo_tidak_terdaftar_ditolak_tanpa_mutation() {
        let r = run(json!({}), &["delete", "a/b"]);
        assert!(r.mutations().is_empty());
        assert!(r.text_body().unwrap().contains("tidak ada"));
    }

    #[test]
    fn migrasi_format_lama_chats_ke_repos_dan_groups() {
        let legacy = json!({
            "groups": {"333@g.us": {"enabled": true}},
            "repos": {"keep/me": {"groups": {"333@g.us": {"intervalMs": 1200000}}}},
            "chats": {
                "111@g.us": {
                    "enabled": true,
                    "repos": {"a/b": {"intervalMs": 300000, "channels": ["120@newsletter"]}}
                },
                "222@g.us": {
                    "enabled": false,
                    "repos": {"a/b": {"intervalMs": 60000}, "c/d": {"intervalMs": 60000}}
                }
            }
        });
        let r = run(json!({"githubMonitor": legacy}), &["on"]);
        let value = setting_mutation(&r);
        assert!(value.get("chats").is_none());
        assert_eq!(value["groups"]["111@g.us"]["enabled"], true);
        assert_eq!(value["groups"]["222@g.us"]["enabled"], false);
        assert_eq!(
            value["repos"]["a/b"]["groups"]["111@g.us"]["intervalMs"],
            300_000
        );
        assert_eq!(
            value["repos"]["a/b"]["groups"]["222@g.us"]["intervalMs"],
            60_000
        );
        assert_eq!(
            value["repos"]["a/b"]["groups"]["111@g.us"]["channels"],
            json!(["120@newsletter"])
        );
        assert!(value["repos"]["c/d"]["groups"]["222@g.us"].is_object());
        assert!(
            value["repos"].get("keep/me").is_some(),
            "entri format baru yang sudah ada tidak boleh tertimpa migrasi"
        );
        assert_eq!(value["groups"]["333@g.us"]["enabled"], true);
    }

    #[derive(Debug)]
    struct SockSaluran;

    impl oktz_plugin_api::Sock for SockSaluran {
        fn ada_whatsapp(
            &self,
            _: &[String],
        ) -> Result<Vec<oktz_plugin_api::AdaWhatsapp>, oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn foto_profil(
            &self,
            _: &str,
            _: &str,
        ) -> Result<Option<String>, oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn metadata_grup(&self, _: &str) -> Result<Value, oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn semua_grup(&self) -> Result<Value, oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn ubah_peserta(
            &self,
            _: &str,
            _: &[String],
            _: oktz_plugin_api::AksiPeserta,
        ) -> Result<(), oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn set_foto_profil(&self, _: &str, _: &[u8]) -> Result<(), oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn keluar_grup(&self, _: &str) -> Result<(), oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn kode_undangan(&self, _: &str) -> Result<String, oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn info_undangan(&self, _: &str) -> Result<Value, oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn buat_grup(&self, _: &str, _: &[String]) -> Result<Value, oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn terima_undangan(&self, _: &str) -> Result<String, oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn tandai_dibaca(&self, _: &[Value]) -> Result<(), oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn presence(&self, _: &str, _: &str) -> Result<(), oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn status_teks(&self, _: &str) -> Result<Value, oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn nama_kontak(&self, _: &str) -> Result<String, oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn profil_bisnis(&self, _: &str) -> Result<Option<Value>, oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn set_bio(&self, _: &str) -> Result<(), oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn set_nama(&self, _: &str) -> Result<(), oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn hapus_foto_bot(&self) -> Result<(), oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn blokir(&self, _: &str, _: bool) -> Result<(), oktz_plugin_api::SockError> {
            Err(oktz_plugin_api::SockError::baru("x"))
        }
        fn jid_saluran(&self, kode: &str) -> Result<String, oktz_plugin_api::SockError> {
            if kode == "0029ABC" {
                Ok("120363999@newsletter".to_string())
            } else {
                Err(oktz_plugin_api::SockError::baru("tidak ada"))
            }
        }
    }

    #[test]
    fn link_saluran_diresolve_lewat_sock_dan_gagal_ditolak() {
        let mut c = ctx(
            json!({}),
            &["5m", "a/b", "https://whatsapp.com/channel/0029ABC?x=1"],
        );
        c.sock = std::sync::Arc::new(SockSaluran);
        let r = (oktz_plugin_api::find("ghwatch").unwrap().handler)(c);
        let value = setting_mutation(&r);
        assert_eq!(
            value["repos"]["a/b"]["groups"]["120363@g.us"]["channels"],
            json!(["120363999@newsletter"])
        );

        let mut c = ctx(
            json!({}),
            &["5m", "a/b", "https://whatsapp.com/channel/UNKNOWN"],
        );
        c.sock = std::sync::Arc::new(SockSaluran);
        let r = (oktz_plugin_api::find("ghwatch").unwrap().handler)(c);
        assert!(r.mutations().is_empty());
        assert!(r.text_body().unwrap().contains("saluran tidak valid"));
    }

    #[test]
    fn update_interval_dan_del_off_on() {
        let added = run(json!({}), &["5m", "a/b"]);
        let s1 = setting_mutation(&added).clone();
        let updated = run(json!({"githubMonitor": s1}), &["1h", "a/b"]);
        let s2 = setting_mutation(&updated).clone();
        assert_eq!(
            s2["repos"]["a/b"]["groups"]["120363@g.us"]["intervalMs"],
            3_600_000
        );

        let off = run(json!({"githubMonitor": s2}), &["off"]);
        let s3 = setting_mutation(&off).clone();
        assert_eq!(s3["groups"]["120363@g.us"]["enabled"], false);
        let on = run(json!({"githubMonitor": s3}), &["on"]);
        assert_eq!(
            setting_mutation(&on)["groups"]["120363@g.us"]["enabled"],
            true
        );

        let del = run(json!({"githubMonitor": s2}), &["del", "a/b"]);
        let s4 = setting_mutation(&del);
        assert!(s4["repos"].get("a/b").is_none());
        assert!(s4["groups"].get("120363@g.us").is_none());
    }

    #[test]
    fn invalid_repo_dan_private_ditolak_tanpa_mutation() {
        let r = run(json!({}), &["5m", "https://github.com/a/b"]);
        assert!(r.mutations().is_empty());
        assert!(r.text_body().unwrap().contains("Format repo salah"));

        let r = run(json!({}), &["59s", "a/b"]);
        assert!(r.mutations().is_empty());
        assert!(r.text_body().unwrap().contains("Format interval salah"));

        let mut c = ctx(json!({}), &["5m", "a/b"]);
        c.is_group = false;
        let r = (oktz_plugin_api::find("ghwatch").unwrap().handler)(c);
        assert!(r.mutations().is_empty());
        assert!(r.text_body().unwrap().contains("hanya untuk grup"));
    }

    #[test]
    fn status_readonly_dan_menampilkan_repo() {
        let s = json!({
            "githubMonitor": {
                "chats": {
                    "120363@g.us": {
                        "enabled": true,
                        "repos": {"tulir/whatsmeow": {"intervalMs": 300000}}
                    }
                }
            }
        });
        let r = run(s, &[]);
        assert!(r.mutations().is_empty());
        let t = r.text_body().unwrap();
        assert!(t.contains("tulir/whatsmeow"));
        assert!(t.contains("5m"));
    }

    #[test]
    fn quota_tanpa_token_dan_dengan_token() {
        let mut root = json!({"repos": {}, "groups": {}});
        assert!(quota_error(&root, false).is_none());
        assert!(quota_error(&root, true).is_none());

        root["groups"]["1@g.us"] = json!({"enabled": true});
        root["repos"]["a/b"] = json!({
            "groups": {"1@g.us": {"intervalMs": 300_000, "channels": []}}
        });
        assert!(
            quota_error(&root, false).is_none(),
            "1 repo 5m = 24 req/jam"
        );

        for i in 0..2 {
            root["repos"][format!("a/r{i}")] = json!({
                "groups": {"1@g.us": {"intervalMs": 300_000, "channels": []}}
            });
        }
        assert!(
            quota_error(&root, false).is_some(),
            "3 repo 5m = 72 req/jam"
        );
        assert!(quota_error(&root, true).is_none());

        // Grup OFF → repo tidak dihitung.
        root["groups"]["1@g.us"]["enabled"] = json!(false);
        assert!(quota_error(&root, false).is_none());
    }
}
