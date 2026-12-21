//! Monitor repository GitHub per grup (notifikasi event + preview website).

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

const SETTING_KEY: &str = "githubMonitor";
const MIN_INTERVAL_MS: i64 = 60_000;
const MAX_INTERVAL_MS: i64 = 3_600_000;
const MAX_REPOS_PER_GROUP: usize = 20;
const MAX_REPOS_TOTAL: usize = 100;
const NO_TOKEN_LIMIT: i64 = 60;
const TOKEN_LIMIT: i64 = 4500;

const HELP: &str = "*ɢɪᴛʜᴜʙ ᴡᴀᴛᴄʜ*\n\n> `.ghwatch <interval> <user/repo>`\n> Contoh: `.ghwatch 5m tulir/whatsmeow`\n\n• Interval: *1m* sampai *1h*\n• Notifikasi dikirim ke grup ini + saluran bot\n• `.ghwatch` — daftar watch\n• `.ghwatch del <user/repo>`\n• `.ghwatch off` / `.ghwatch on`";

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

fn unique_repos(chats: &Map<String, Value>) -> (HashMap<String, i64>, usize) {
    let mut min_iv: HashMap<String, i64> = HashMap::new();
    for (jid, chat) in chats {
        if !jid.ends_with("@g.us") {
            continue;
        }
        if !chat.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
            continue;
        }
        let Some(repos) = chat.get("repos").and_then(Value::as_object) else {
            continue;
        };
        for (repo, cfg) in repos {
            let Some(repo) = normalize_repo(repo) else {
                continue;
            };
            let iv = cfg
                .get("intervalMs")
                .and_then(Value::as_i64)
                .unwrap_or(MAX_INTERVAL_MS)
                .clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
            min_iv
                .entry(repo)
                .and_modify(|v| *v = (*v).min(iv))
                .or_insert(iv);
        }
    }
    let count = min_iv.len();
    (min_iv, count)
}

fn quota_error(chats: &Map<String, Value>, with_token: bool) -> Option<String> {
    let (min_iv, count) = unique_repos(chats);
    if count > MAX_REPOS_TOTAL {
        return Some(format!(
            "❌ *BATAS REPO*\n\nMaksimal {MAX_REPOS_TOTAL} repo unik aktif."
        ));
    }
    let per_hour: i64 = min_iv.values().map(|ms| (3_600_000 + ms - 1) / ms).sum();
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

fn ensure_root(settings: Option<&Value>) -> Value {
    let mut root = settings.cloned().unwrap_or(Value::Null);
    if !root.is_object() {
        root = json!({});
    }
    if !root.get("chats").is_some_and(Value::is_object) {
        root["chats"] = json!({});
    }
    root
}

fn group_entry<'a>(root: &'a mut Value, chat: &str) -> &'a mut Map<String, Value> {
    let chats = root["chats"].as_object_mut().expect("chats object");
    let entry = chats
        .entry(chat.to_string())
        .or_insert_with(|| json!({"enabled": true, "repos": {}}));
    if !entry.is_object() {
        *entry = json!({"enabled": true, "repos": {}});
    }
    let obj = entry.as_object_mut().expect("chat object");
    if !obj.get("repos").is_some_and(Value::is_object) {
        obj.insert("repos".into(), json!({}));
    }
    obj
}

fn info_text(ctx: &Ctx) -> String {
    let root = ensure_root(ctx.setting(SETTING_KEY));
    let chat = root["chats"].get(&ctx.chat);
    let enabled = chat
        .and_then(|c| c.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut text = format!(
        "📡 *ɢɪᴛʜᴜʙ ᴡᴀᴛᴄʜ*\n\nStatus grup: *{}*\n",
        if enabled { "ON ✅" } else { "OFF ❌" }
    );
    let repos = chat
        .and_then(|c| c.get("repos"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if repos.is_empty() {
        text.push_str("\nBelum ada repo dipantau.\n");
    } else {
        text.push('\n');
        for (repo, cfg) in repos {
            let iv = cfg
                .get("intervalMs")
                .and_then(Value::as_i64)
                .unwrap_or(MAX_INTERVAL_MS);
            text.push_str(&format!("• `{repo}` — tiap *{}*\n", format_interval(iv)));
        }
    }
    let saluran = ctx.config().saluran.id.trim();
    let saluran_text = if saluran.is_empty() {
        "belum diatur"
    } else {
        saluran
    };
    text.push_str(&format!("\nSaluran tujuan: `{saluran_text}`\n"));
    text.push_str(&format!(
        "Token GitHub: *{}* (`GITHUB_TOKEN` di `.env`)\n\n",
        if has_token() { "ada" } else { "tidak ada" }
    ));
    text.push_str("> `.ghwatch <interval> <user/repo>`\n> Interval *1m*–*1h*");
    text
}

#[plugin(
    name = "ghwatch",
    alias = ["ghmonitor", "githubmonitor", "monitorgh"],
    category = "tools",
    description = "Pantau repository GitHub dan kirim notifikasi event ke grup + saluran",
    usage = ".ghwatch <interval> <user/repo>",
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
            {
                let entry = group_entry(&mut root, &ctx.chat);
                entry.insert("enabled".into(), json!(on));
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
        "del" | "hapus" | "remove" => {
            let Some(repo) = ctx.args.get(1).and_then(|r| normalize_repo(r)) else {
                return Reply::text(HELP);
            };
            let mut root = ensure_root(ctx.setting(SETTING_KEY));
            let removed = {
                let entry = group_entry(&mut root, &ctx.chat);
                let repos = entry["repos"].as_object_mut().expect("repos object");
                repos.remove(&repo).is_some()
            };
            if !removed {
                return Reply::text(format!("❌ `{repo}` tidak ada di daftar grup ini."));
            }
            let empty = root["chats"][&ctx.chat]["repos"]
                .as_object()
                .is_some_and(Map::is_empty);
            if empty && let Some(chats) = root["chats"].as_object_mut() {
                chats.remove(&ctx.chat);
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
    let mut root = ensure_root(ctx.setting(SETTING_KEY));
    {
        let entry = group_entry(&mut root, &ctx.chat);
        let repos = entry["repos"].as_object_mut().expect("repos object");
        let is_new = !repos.contains_key(&repo);
        if is_new && repos.len() >= MAX_REPOS_PER_GROUP {
            return Reply::text(format!(
                "❌ *BATAS GRUP*\n\nMaksimal {MAX_REPOS_PER_GROUP} repo per grup."
            ));
        }
        repos.insert(repo.clone(), json!({"intervalMs": interval_ms}));
        entry.insert("enabled".into(), json!(true));
    }
    if let Some(err) = quota_error(root["chats"].as_object().expect("chats"), has_token()) {
        return Reply::text(err);
    }
    let saluran = ctx.config().saluran.id.trim().to_string();
    let saluran_line = if saluran.is_empty() {
        "tidak diatur".to_string()
    } else {
        format!("`{saluran}`")
    };
    Reply::text(format!(
        "✅ *ɢɪᴛʜᴜʙ ᴡᴀᴛᴄʜ*\n\n> {repo}\n\n┌ *Interval* : {}\n├ *Grup* : aktif\n└ *Saluran* : {saluran_line}",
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

    fn ctx(settings: Value, args: &[&str]) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "ghwatch".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "120363@g.us".into(),
            is_group: true,
            text: args.join(" "),
            args: args.iter().map(|s| s.to_string()).collect(),
            settings,
            ..Default::default()
        }
    }

    fn run(settings: Value, args: &[&str]) -> Reply {
        (oktz_plugin_api::find("ghwatch").unwrap().handler)(ctx(settings, args))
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
        assert_eq!(p.meta.usage, ".ghwatch <interval> <user/repo>");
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
        assert_eq!(value["chats"]["120363@g.us"]["enabled"], true);
        assert_eq!(
            value["chats"]["120363@g.us"]["repos"]["tulir/whatsmeow"]["intervalMs"],
            300_000
        );
        assert!(r.text_body().unwrap().contains("*Interval* : 5m"));
    }

    #[test]
    fn update_interval_dan_del_off_on() {
        let added = run(json!({}), &["5m", "a/b"]);
        let s1 = setting_mutation(&added).clone();
        let updated = run(json!({"githubMonitor": s1}), &["1h", "a/b"]);
        let s2 = setting_mutation(&updated).clone();
        assert_eq!(
            s2["chats"]["120363@g.us"]["repos"]["a/b"]["intervalMs"],
            3_600_000
        );

        let off = run(json!({"githubMonitor": s2}), &["off"]);
        let s3 = setting_mutation(&off).clone();
        assert_eq!(s3["chats"]["120363@g.us"]["enabled"], false);
        let on = run(json!({"githubMonitor": s3}), &["on"]);
        assert_eq!(
            setting_mutation(&on)["chats"]["120363@g.us"]["enabled"],
            true
        );

        let del = run(json!({"githubMonitor": s2}), &["del", "a/b"]);
        let s4 = setting_mutation(&del);
        assert!(s4["chats"].get("120363@g.us").is_none());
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
        let mut chats = Map::new();
        let mut repos = Map::new();
        repos.insert("a/b".into(), json!({"intervalMs": 60_000}));
        chats.insert("1@g.us".into(), json!({"enabled": true, "repos": repos}));
        assert!(quota_error(&chats, false).is_none());
        assert!(quota_error(&chats, true).is_none());

        let mut many = Map::new();
        for i in 0..2 {
            many.insert(format!("a/r{i}"), json!({"intervalMs": 60_000}));
        }
        chats.insert("2@g.us".into(), json!({"enabled": true, "repos": many}));
        assert!(quota_error(&chats, false).is_some());
        assert!(quota_error(&chats, true).is_none());
    }
}
