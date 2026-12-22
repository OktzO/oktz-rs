use super::*;
use chrono::{DateTime, Utc};
use oktz_plugin_api::{HttpCall, HttpGet, MediaSource, Reply};
use oktz_store::json_store::JsonStore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const MIN_INTERVAL_MS: i64 = 60_000;
const MAX_INTERVAL_MS: i64 = 3_600_000;
const DEFAULT_INTERVAL_MS: i64 = 900_000;
const DEFAULT_MAX_NOTICES: usize = 10;
const MAX_SEEN: usize = 200;
const OG_BASE: &str = "https://opengraph.githubassets.com/0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct RepoWatch {
    pub interval_ms: i64,
    pub destinations: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct MonitorState {
    #[serde(default)]
    repos: BTreeMap<String, RepoState>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct RepoState {
    #[serde(default)]
    seen: Vec<String>,
    #[serde(default)]
    baseline: bool,
    #[serde(default)]
    last_poll_ms: i64,
    #[serde(default)]
    last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct EventNotice {
    pub event_id: String,
    pub created_ms: i64,
    pub text: String,
    pub url: String,
    pub title: String,
    pub description: String,
    pub image_url: String,
}

#[derive(Debug, PartialEq)]
enum FetchOutcome {
    Events(Vec<Value>),
    RateLimited { until_ms: i64 },
    Error(String),
}

pub(super) fn normalize_repo(raw: &str) -> Option<String> {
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

pub(super) fn collect_watches(monitor: &Value) -> BTreeMap<String, RepoWatch> {
    let mut acc: BTreeMap<String, (i64, BTreeSet<String>)> = BTreeMap::new();
    if let Some(chats) = monitor.get("chats").and_then(Value::as_object) {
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
                let interval = cfg
                    .get("intervalMs")
                    .and_then(Value::as_i64)
                    .unwrap_or(DEFAULT_INTERVAL_MS)
                    .clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
                let entry = acc
                    .entry(repo)
                    .or_insert_with(|| (interval, BTreeSet::new()));
                entry.0 = entry.0.min(interval);
                entry.1.insert(jid.clone());
                for ch in cfg
                    .get("channels")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    let ch = ch.trim();
                    if ch.ends_with("@newsletter") {
                        entry.1.insert(ch.to_string());
                    }
                }
            }
        }
    }
    acc.into_iter()
        .map(|(repo, (interval_ms, dests))| {
            (
                repo,
                RepoWatch {
                    interval_ms,
                    destinations: dests.into_iter().collect(),
                },
            )
        })
        .collect()
}

fn load_state(path: &Path) -> MonitorState {
    match std::fs::read_to_string(path) {
        Ok(teks) => serde_json::from_str(&teks).unwrap_or_default(),
        Err(_) => MonitorState::default(),
    }
}

fn save_state(path: &Path, state: &MonitorState) -> Result<(), String> {
    let mut store = JsonStore::open(path).map_err(|e| e.to_string())?;
    let value = serde_json::to_value(state).map_err(|e| e.to_string())?;
    store.replace(value).map_err(|e| e.to_string())?;
    store.write().map_err(|e| e.to_string())
}

fn prune_state(state: &mut MonitorState, watches: &BTreeMap<String, RepoWatch>) -> bool {
    let before = state.repos.len();
    state.repos.retain(|repo, _| watches.contains_key(repo));
    state.repos.len() != before
}

fn event_id(v: &Value) -> Option<String> {
    v.get("id").and_then(Value::as_str).map(str::to_string)
}

fn parse_notice_time(v: &Value) -> (i64, String) {
    let raw = v
        .get("created_at")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let parsed = DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|d| d.with_timezone(&Utc));
    match parsed {
        Some(dt) => (
            dt.timestamp_millis(),
            dt.format("%d %b %Y, %H:%M UTC").to_string(),
        ),
        None => (0, "-".to_string()),
    }
}

fn flat_excerpt(raw: &str, max: usize) -> Option<String> {
    let flat = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.is_empty() {
        return None;
    }
    let total = flat.chars().count();
    let mut out = flat.chars().take(max).collect::<String>();
    if total > max {
        out.push_str("...");
    }
    Some(out)
}

fn short_text(raw: &str, max: usize) -> String {
    let flat = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let total = flat.chars().count();
    let mut out = flat.chars().take(max).collect::<String>();
    if total > max {
        out.push_str("...");
    }
    out
}

fn tree_fields(fields: &[(&str, String)]) -> String {
    let last = fields.len().saturating_sub(1);
    fields
        .iter()
        .enumerate()
        .map(|(i, (label, value))| {
            let mark = if i == last {
                "└"
            } else if i == 0 {
                "┌"
            } else {
                "├"
            };
            format!("{mark} *{label}* : {value}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn compose(
    header: &str,
    repo: &str,
    title: Option<&str>,
    fields: &[(&str, String)],
    body: Option<&str>,
    url: &str,
) -> String {
    let mut out = format!("{header}\n> {repo}");
    if let Some(title) = title {
        out.push_str(&format!("\n\n*{title}*"));
    }
    if !fields.is_empty() {
        out.push_str("\n\n");
        out.push_str(&tree_fields(fields));
    }
    if let Some(body) = body {
        out.push_str(&format!("\n\n> {body}"));
    }
    out.push_str(&format!("\n\n{url}"));
    out
}

fn header(emoji: &str, label: &str, action: Option<&str>) -> String {
    match action {
        Some(action) => format!("『 {emoji} {label} · {action} 』"),
        None => format!("『 {emoji} {label} 』"),
    }
}

fn encode_path_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn og_url(path: &str) -> String {
    format!("{OG_BASE}/{path}")
}

fn login_prefix(login: &str) -> String {
    if login.is_empty() {
        "-".to_string()
    } else {
        format!("@{login}")
    }
}

fn author_commit(name: &str, login: &str) -> String {
    match (name.is_empty(), login.is_empty()) {
        (false, false) => format!("{name} (@{login})"),
        (false, true) => name.to_string(),
        (true, false) => format!("@{login}"),
        (true, true) => "-".to_string(),
    }
}

pub(super) fn notices_from_events(events: &[Value]) -> Vec<EventNotice> {
    let mut out = Vec::new();
    for ev in events {
        let Some(event_id) = event_id(ev) else {
            continue;
        };
        let Some(kind) = ev.get("type").and_then(Value::as_str) else {
            continue;
        };
        let repo = ev
            .pointer("/repo/name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(repo) = normalize_repo(repo) else {
            continue;
        };
        let actor = ev
            .pointer("/actor/login")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (created_ms, time) = parse_notice_time(ev);
        let payload = &ev["payload"];
        let action = payload
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or_default();

        match kind {
            "WatchEvent" if action == "started" => {
                let url = format!("https://github.com/{repo}");
                let text = format!(
                    "{}\n> {repo}\n\n*@{} starred the repository*\n\n• *Time* : {time}\n\n{url}",
                    header("⭐", "STAR", None),
                    if actor.is_empty() { "-" } else { actor },
                );
                out.push(EventNotice {
                    event_id: event_id.clone(),
                    created_ms,
                    text,
                    url,
                    title: repo.clone(),
                    description: format!(
                        "@{} starred the repository",
                        if actor.is_empty() { "-" } else { actor }
                    ),
                    image_url: og_url(&repo),
                });
            }
            "ForkEvent" => {
                let forkee = &payload["forkee"];
                let fork_name = forkee
                    .get("full_name")
                    .and_then(Value::as_str)
                    .and_then(normalize_repo);
                let Some(fork_name) = fork_name else {
                    continue;
                };
                let fork_display = forkee
                    .get("full_name")
                    .and_then(Value::as_str)
                    .unwrap_or(&fork_name)
                    .to_string();
                let branch = forkee
                    .get("default_branch")
                    .and_then(Value::as_str)
                    .unwrap_or("-");
                let fork_url = forkee
                    .get("html_url")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("https://github.com/{fork_display}"));
                let fields = [
                    ("Fork", fork_display.clone()),
                    ("Branch", branch.to_string()),
                    ("Time", time),
                ];
                let text = compose(
                    &header("🍴", "FORK", None),
                    &repo,
                    Some(&format!(
                        "@{} forked the repository",
                        if actor.is_empty() { "-" } else { actor }
                    )),
                    &fields,
                    None,
                    &fork_url,
                );
                out.push(EventNotice {
                    event_id: event_id.clone(),
                    created_ms,
                    text,
                    url: fork_url,
                    title: fork_display.clone(),
                    description: format!("Fork of {repo}"),
                    image_url: og_url(&fork_name),
                });
            }
            "PushEvent" => {
                let branch = payload
                    .get("ref")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .strip_prefix("refs/heads/")
                    .unwrap_or_else(|| payload.get("ref").and_then(Value::as_str).unwrap_or("-"));
                let commits = payload
                    .get("commits")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for commit in commits {
                    let full_sha = commit.get("id").and_then(Value::as_str).unwrap_or_default();
                    if full_sha.is_empty() {
                        continue;
                    }
                    let message = commit
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let title = message.lines().next().unwrap_or_default().trim();
                    let author_name = commit
                        .pointer("/author/name")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let url = format!("https://github.com/{repo}/commit/{full_sha}");
                    let sha_short: String = full_sha.chars().take(7).collect();
                    let fields = [
                        ("Author", author_commit(author_name, actor)),
                        ("Branch", branch.to_string()),
                        ("SHA", format!("`{sha_short}`")),
                        ("Time", time.clone()),
                    ];
                    let text = compose(
                        &header("📝", "COMMIT", None),
                        &repo,
                        Some(title),
                        &fields,
                        None,
                        &url,
                    );
                    let desc = format!("{repo} · {sha_short}");
                    out.push(EventNotice {
                        event_id: event_id.clone(),
                        created_ms,
                        text,
                        url: url.clone(),
                        title: short_text(title, 120),
                        description: desc,
                        image_url: og_url(&format!("{repo}/commit/{full_sha}")),
                    });
                }
            }
            "IssuesEvent" => {
                if !matches!(action, "opened" | "closed" | "reopened") {
                    continue;
                }
                let issue = &payload["issue"];
                let number = issue.get("number").and_then(Value::as_i64).unwrap_or(0);
                let title = issue
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let author = issue
                    .pointer("/user/login")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let labels = issue
                    .get("labels")
                    .and_then(Value::as_array)
                    .map(|items| {
                        let names: Vec<&str> = items
                            .iter()
                            .filter_map(|l| l.get("name").and_then(Value::as_str))
                            .collect();
                        if names.is_empty() {
                            "-".to_string()
                        } else {
                            names.join(", ")
                        }
                    })
                    .unwrap_or_else(|| "-".to_string());
                let comments = issue.get("comments").and_then(Value::as_i64).unwrap_or(0);
                let html_url = issue
                    .get("html_url")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("https://github.com/{repo}/issues/{number}"));
                let body_excerpt = issue
                    .get("body")
                    .and_then(Value::as_str)
                    .and_then(|b| flat_excerpt(b, 300));
                let (emoji, action_label, actor_label) = match action {
                    "opened" => ("🐛", "OPENED", None),
                    "closed" => ("✅", "CLOSED", Some("Closed by")),
                    _ => ("🔄", "REOPENED", Some("Reopened by")),
                };
                let mut fields = vec![("Author", login_prefix(author))];
                if let Some(label) = actor_label {
                    fields.push((label, login_prefix(actor)));
                }
                fields.push(("Labels", labels));
                if action == "opened" {
                    fields.push(("Comments", comments.to_string()));
                }
                fields.push(("Time", time));
                let title_line = if title.is_empty() {
                    format!("#{number}")
                } else {
                    format!("#{number} {title}")
                };
                let text = compose(
                    &header(emoji, "ISSUE", Some(action_label)),
                    &repo,
                    Some(&title_line),
                    &fields,
                    body_excerpt.as_deref(),
                    &html_url,
                );
                let desc = body_excerpt
                    .clone()
                    .unwrap_or_else(|| format!("{repo} issue #{number}"));
                out.push(EventNotice {
                    event_id: event_id.clone(),
                    created_ms,
                    text,
                    url: html_url.clone(),
                    title: short_text(&title_line, 120),
                    description: short_text(&desc, 200),
                    image_url: og_url(&format!("{repo}/issues/{number}")),
                });
            }
            "PullRequestEvent" => {
                if !matches!(action, "opened" | "closed" | "reopened") {
                    continue;
                }
                let pr = &payload["pull_request"];
                let merged = pr.get("merged").and_then(Value::as_bool).unwrap_or(false);
                let action_label = if action == "closed" && merged {
                    "MERGED"
                } else {
                    match action {
                        "opened" => "OPENED",
                        "closed" => "CLOSED",
                        _ => "REOPENED",
                    }
                };
                let number = pr.get("number").and_then(Value::as_i64).unwrap_or(0);
                let title = pr.get("title").and_then(Value::as_str).unwrap_or_default();
                let author = pr
                    .pointer("/user/login")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let head = pr
                    .pointer("/head/ref")
                    .and_then(Value::as_str)
                    .unwrap_or("-");
                let base = pr
                    .pointer("/base/ref")
                    .and_then(Value::as_str)
                    .unwrap_or("-");
                let files = pr.get("changed_files").and_then(Value::as_i64).unwrap_or(0);
                let additions = pr.get("additions").and_then(Value::as_i64).unwrap_or(0);
                let deletions = pr.get("deletions").and_then(Value::as_i64).unwrap_or(0);
                let commits = pr.get("commits").and_then(Value::as_i64).unwrap_or(0);
                let html_url = pr
                    .get("html_url")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("https://github.com/{repo}/pull/{number}"));
                let body_excerpt = pr
                    .get("body")
                    .and_then(Value::as_str)
                    .and_then(|b| flat_excerpt(b, 300));
                let fields = [
                    ("Author", login_prefix(author)),
                    ("Branch", format!("{head} → {base}")),
                    (
                        "Changes",
                        format!("{files} files  +{additions}  -{deletions}"),
                    ),
                    ("Commits", commits.to_string()),
                    ("Time", time),
                ];
                let title_line = if title.is_empty() {
                    format!("#{number}")
                } else {
                    format!("#{number} {title}")
                };
                let text = compose(
                    &header("🔀", "PULL REQUEST", Some(action_label)),
                    &repo,
                    Some(&title_line),
                    &fields,
                    body_excerpt.as_deref(),
                    &html_url,
                );
                let desc = body_excerpt
                    .clone()
                    .unwrap_or_else(|| format!("{repo} pull request #{number}"));
                out.push(EventNotice {
                    event_id: event_id.clone(),
                    created_ms,
                    text,
                    url: html_url.clone(),
                    title: short_text(&title_line, 120),
                    description: short_text(&desc, 200),
                    image_url: og_url(&format!("{repo}/pull/{number}")),
                });
            }
            "ReleaseEvent" if action == "published" => {
                let rel = &payload["release"];
                let tag = rel
                    .get("tag_name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let name = rel.get("name").and_then(Value::as_str).unwrap_or_default();
                let display_name = if name.trim().is_empty() { tag } else { name };
                let author = rel
                    .pointer("/author/login")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let assets = rel
                    .get("assets")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                let html_url = rel
                    .get("html_url")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("https://github.com/{repo}/releases/tag/{tag}"));
                let body_excerpt = rel
                    .get("body")
                    .and_then(Value::as_str)
                    .and_then(|b| flat_excerpt(b, 300));
                let fields = [
                    ("Author", login_prefix(author)),
                    ("Tag", format!("`{tag}`")),
                    ("Assets", assets.to_string()),
                    ("Time", time),
                ];
                let text = compose(
                    &header("🚀", "RELEASE", Some("PUBLISHED")),
                    &repo,
                    Some(display_name),
                    &fields,
                    body_excerpt.as_deref(),
                    &html_url,
                );
                let desc = body_excerpt
                    .clone()
                    .unwrap_or_else(|| format!("Release {tag} · {repo}"));
                out.push(EventNotice {
                    event_id: event_id.clone(),
                    created_ms,
                    text,
                    url: html_url,
                    title: short_text(display_name, 120),
                    description: short_text(&desc, 200),
                    image_url: og_url(&format!("{repo}/releases/tag/{}", encode_path_segment(tag))),
                });
            }
            _ => {}
        }
    }
    out.sort_by(|a, b| {
        a.created_ms
            .cmp(&b.created_ms)
            .then_with(|| a.event_id.cmp(&b.event_id))
            .then_with(|| a.text.cmp(&b.text))
    });
    out
}

fn process_events(state: &mut RepoState, events: Vec<Value>, now_ms: i64) -> Vec<EventNotice> {
    let mut seen: HashSet<String> = state.seen.iter().cloned().collect();
    let fetched_ids: Vec<String> = events.iter().filter_map(event_id).collect();
    let mut notices = if !state.baseline {
        Vec::new()
    } else {
        notices_from_events(&events)
            .into_iter()
            .filter(|n| !seen.contains(&n.event_id))
            .collect::<Vec<_>>()
    };
    notices.truncate(DEFAULT_MAX_NOTICES);
    for id in fetched_ids {
        if seen.insert(id.clone()) {
            state.seen.push(id);
        }
    }
    if state.seen.len() > MAX_SEEN {
        let buang = state.seen.len() - MAX_SEEN;
        state.seen.drain(0..buang);
    }
    state.baseline = true;
    state.last_poll_ms = now_ms;
    state.last_error = None;
    notices
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn next_link(headers: &[(String, String)]) -> Option<String> {
    let link = header_value(headers, "link")?;
    for part in link.split(',') {
        let mut segs = part.split(';');
        let first = segs.next()?.trim();
        if segs.any(|s| s.trim() == "rel=\"next\"") {
            return first
                .strip_prefix('<')
                .and_then(|s| s.strip_suffix('>'))
                .map(str::to_string);
        }
    }
    None
}

fn rate_reset_ms(headers: &[(String, String)], now_ms: i64) -> i64 {
    if let Some(secs) =
        header_value(headers, "retry-after").and_then(|s| s.trim().parse::<i64>().ok())
    {
        return (now_ms + secs.saturating_mul(1000)).clamp(now_ms + 1000, now_ms + 3_600_000);
    }
    if header_value(headers, "x-ratelimit-remaining").map(str::trim) == Some("0")
        && let Some(reset) =
            header_value(headers, "x-ratelimit-reset").and_then(|s| s.trim().parse::<i64>().ok())
    {
        return (reset.saturating_mul(1000)).clamp(now_ms + 1000, now_ms + 3_600_000);
    }
    (now_ms + 60_000).min(now_ms + 3_600_000)
}

fn fetch_events_with(
    http: &dyn HttpGet,
    repo: &str,
    token: Option<&str>,
    now_ms: i64,
) -> FetchOutcome {
    let mut url = format!("https://api.github.com/repos/{repo}/events?per_page=100");
    let mut events = Vec::new();
    for page in 0..2 {
        let mut req = HttpCall::get(url.clone())
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2026-03-10")
            .header("User-Agent", "oktz-github-monitor")
            .with_timeout(20_000)
            .terima_semua_status();
        if let Some(token) = token {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        let res = match http.call(&req) {
            Ok(res) => res,
            Err(e) => return FetchOutcome::Error(e.message),
        };
        if res.status == 403 || res.status == 429 {
            return FetchOutcome::RateLimited {
                until_ms: rate_reset_ms(&res.headers, now_ms),
            };
        }
        if res.status >= 400 {
            return FetchOutcome::Error(format!("HTTP {}", res.status));
        }
        let Some(Value::Array(batch)) = res.json() else {
            return FetchOutcome::Error("respons GitHub bukan array".to_string());
        };
        events.extend(batch);
        if page == 0
            && let Some(next) = next_link(&res.headers)
            && next.starts_with("https://api.github.com/")
        {
            url = next;
            continue;
        }
        break;
    }
    FetchOutcome::Events(events)
}

pub(super) fn env_token() -> Option<String> {
    std::env::var("GITHUB_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl Pipeline {
    pub(super) async fn kirim_notifikasi_github(
        &self,
        chat: &str,
        notice: &EventNotice,
    ) -> Result<(), PipelineError> {
        let reply = Reply::link_preview(
            notice.text.clone(),
            notice.url.clone(),
            notice.title.clone(),
            notice.description.clone(),
            Some(MediaSource::url(notice.image_url.clone())),
        );
        let rendered = render_reply(&reply, &ReplyTarget::default())?;
        if let Some(rendered) = rendered {
            self.deliver(chat, rendered).await?;
        }
        Ok(())
    }

    pub(super) async fn run_github_monitor(self: Arc<Self>) {
        if !self.plugin_src.jadibot_owner.is_empty() {
            return;
        }
        let state_path = Path::new(&db_dir()).join("github-monitor.json");
        let mut state = load_state(&state_path);
        let mut rate_until_ms = 0i64;
        let http = Arc::new(oktz_plugin_api::UreqHttp::new());
        let token = env_token();
        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let now = now_ms();
            let settings = self.ctx.settings_entry();
            let monitor = settings
                .get("githubMonitor")
                .cloned()
                .unwrap_or(Value::Null);
            let watches = collect_watches(&monitor);
            let pruned = prune_state(&mut state, &watches);
            let mut dirty = pruned;
            if watches.is_empty() {
                if dirty {
                    let _ = save_state(&state_path, &state);
                }
                continue;
            }
            if now < rate_until_ms {
                continue;
            }
            for (repo, target) in &watches {
                let due = match state.repos.get(repo) {
                    Some(entry) => now.saturating_sub(entry.last_poll_ms) >= target.interval_ms,
                    None => true,
                };
                if !due {
                    continue;
                }
                let http_req = Arc::clone(&http);
                let repo_req = repo.clone();
                let token_req = token.clone();
                let outcome = tokio::task::spawn_blocking(move || {
                    fetch_events_with(&*http_req, &repo_req, token_req.as_deref(), now)
                })
                .await
                .unwrap_or_else(|e| FetchOutcome::Error(format!("task gagal: {e}")));
                match outcome {
                    FetchOutcome::Events(events) => {
                        let entry = state.repos.entry(repo.clone()).or_default();
                        let notices = process_events(entry, events, now);
                        dirty = true;
                        let _ = save_state(&state_path, &state);
                        for notice in notices {
                            for dest in &target.destinations {
                                if let Err(e) = self.kirim_notifikasi_github(dest, &notice).await {
                                    tracing::warn!(
                                        repo = %repo,
                                        dest = %dest,
                                        error = %e,
                                        "gagal kirim notifikasi github"
                                    );
                                }
                            }
                        }
                    }
                    FetchOutcome::RateLimited { until_ms } => {
                        rate_until_ms = until_ms;
                        let entry = state.repos.entry(repo.clone()).or_default();
                        entry.last_error = Some("rate limited".to_string());
                        dirty = true;
                        break;
                    }
                    FetchOutcome::Error(e) => {
                        let entry = state.repos.entry(repo.clone()).or_default();
                        entry.last_poll_ms = now;
                        entry.last_error = Some(e.clone());
                        dirty = true;
                        tracing::warn!(repo = %repo, error = %e, "gagal poll event github");
                    }
                }
            }
            if dirty && save_state(&state_path, &state).is_err() {
                tracing::warn!("gagal simpan state github monitor");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpError, HttpResponse};
    use serde_json::json;

    fn ev_star() -> Value {
        json!({
            "id": "1",
            "type": "WatchEvent",
            "actor": {"login": "superlukastwitch-lang"},
            "repo": {"name": "tulir/whatsmeow"},
            "payload": {"action": "started"},
            "created_at": "2026-12-20T06:04:00Z"
        })
    }

    fn ev_pr() -> Value {
        json!({
            "id": "2",
            "type": "PullRequestEvent",
            "actor": {"login": "JuanMCanchala"},
            "repo": {"name": "tulir/whatsmeow"},
            "payload": {
                "action": "opened",
                "number": 1435,
                "pull_request": {
                    "number": 1435,
                    "title": "newsletter: compare platform enum value in convertQueryID",
                    "user": {"login": "JuanMCanchala"},
                    "head": {"ref": "fix/newsletter-convert-query-id-platform"},
                    "base": {"ref": "main"},
                    "changed_files": 2,
                    "additions": 88,
                    "deletions": 1,
                    "commits": 1,
                    "body": "In convertQueryID, body uji",
                    "html_url": "https://github.com/tulir/whatsmeow/pull/1435",
                    "merged": false
                }
            },
            "created_at": "2026-12-20T21:38:00Z"
        })
    }

    fn ev_commit() -> Value {
        json!({
            "id": "3",
            "type": "PushEvent",
            "actor": {"login": "JuanMCanchala"},
            "repo": {"name": "oxidezap/whatsapp-rust"},
            "payload": {
                "ref": "refs/heads/main",
                "head": "8ea869c416ffcf75b40c2a27e27817e72ccb3689",
                "commits": [{
                    "id": "8ea869c416ffcf75b40c2a27e27817e72ccb3689",
                    "message": "fix(voip): validate STUN framing in is_whatsapp_pong (#2454)\n\nbody commit",
                    "author": {"name": "Juan Manuel"}
                }]
            },
            "created_at": "2026-12-20T22:27:00Z"
        })
    }

    #[test]
    fn format_star_sama_dengan_contoh_user() {
        let n = notices_from_events(&[ev_star()]);
        assert_eq!(n.len(), 1);
        assert_eq!(
            n[0].text,
            "『 ⭐ STAR 』\n> tulir/whatsmeow\n\n*@superlukastwitch-lang starred the repository*\n\n• *Time* : 20 Dec 2026, 06:04 UTC\n\nhttps://github.com/tulir/whatsmeow"
        );
        assert_eq!(n[0].image_url, format!("{OG_BASE}/tulir/whatsmeow"));
    }

    #[test]
    fn format_pr_sama_dengan_gaya_contoh_user() {
        let n = notices_from_events(&[ev_pr()]);
        assert_eq!(n.len(), 1);
        assert!(n[0].text.starts_with(
            "『 🔀 PULL REQUEST · OPENED 』\n> tulir/whatsmeow\n\n*#1435 newsletter: compare platform enum value in convertQueryID*\n\n┌ *Author* : @JuanMCanchala\n├ *Branch* : fix/newsletter-convert-query-id-platform → main\n├ *Changes* : 2 files  +88  -1\n├ *Commits* : 1\n└ *Time* : 20 Dec 2026, 21:38 UTC\n\n> In convertQueryID, body uji\n\nhttps://github.com/tulir/whatsmeow/pull/1435"
        ));
        assert_eq!(
            n[0].image_url,
            format!("{OG_BASE}/tulir/whatsmeow/pull/1435")
        );
    }

    #[test]
    fn format_commit_sama_dengan_gaya_contoh_user_tanpa_excerpt() {
        let n = notices_from_events(&[ev_commit()]);
        assert_eq!(n.len(), 1);
        assert_eq!(
            n[0].text,
            "『 📝 COMMIT 』\n> oxidezap/whatsapp-rust\n\n*fix(voip): validate STUN framing in is_whatsapp_pong (#2454)*\n\n┌ *Author* : Juan Manuel (@JuanMCanchala)\n├ *Branch* : main\n├ *SHA* : `8ea869c`\n└ *Time* : 20 Dec 2026, 22:27 UTC\n\nhttps://github.com/oxidezap/whatsapp-rust/commit/8ea869c416ffcf75b40c2a27e27817e72ccb3689"
        );
        assert!(!n[0].text.contains("body commit"));
        assert!(
            n[0].image_url.ends_with(
                "/oxidezap/whatsapp-rust/commit/8ea869c416ffcf75b40c2a27e27817e72ccb3689"
            )
        );
    }

    #[test]
    fn format_fork_issue_release_dan_aksi_lain() {
        let fork = json!({
            "id": "4",
            "type": "ForkEvent",
            "actor": {"login": "budi"},
            "repo": {"name": "tulir/whatsmeow"},
            "payload": {
                "forkee": {
                    "full_name": "budi/whatsmeow",
                    "default_branch": "main",
                    "html_url": "https://github.com/budi/whatsmeow"
                }
            },
            "created_at": "2026-12-20T06:04:00Z"
        });
        let issue = json!({
            "id": "5",
            "type": "IssuesEvent",
            "actor": {"login": "closer"},
            "repo": {"name": "tulir/whatsmeow"},
            "payload": {
                "action": "closed",
                "issue": {
                    "number": 12,
                    "title": "Bug A",
                    "user": {"login": "reporter"},
                    "labels": [{"name": "bug"}],
                    "comments": 3,
                    "body": "isi",
                    "html_url": "https://github.com/tulir/whatsmeow/issues/12"
                }
            },
            "created_at": "2026-12-20T07:00:00Z"
        });
        let rel = json!({
            "id": "6",
            "type": "ReleaseEvent",
            "actor": {"login": "owner"},
            "repo": {"name": "tulir/whatsmeow"},
            "payload": {
                "action": "published",
                "release": {
                    "tag_name": "v1.2.0",
                    "name": "Rilis Baru",
                    "author": {"login": "owner"},
                    "assets": [{"name": "a"}, {"name": "b"}],
                    "body": "",
                    "html_url": "https://github.com/tulir/whatsmeow/releases/tag/v1.2.0"
                }
            },
            "created_at": "2026-12-20T08:00:00Z"
        });
        let n = notices_from_events(&[fork, issue, rel]);
        assert_eq!(n.len(), 3);
        assert!(n[0].text.starts_with(
            "『 🍴 FORK 』\n> tulir/whatsmeow\n\n*@budi forked the repository*\n\n┌ *Fork* : budi/whatsmeow\n├ *Branch* : main\n└ *Time* : 20 Dec 2026, 06:04 UTC\n\nhttps://github.com/budi/whatsmeow"
        ));
        assert!(n[1].text.starts_with(
            "『 ✅ ISSUE · CLOSED 』\n> tulir/whatsmeow\n\n*#12 Bug A*\n\n┌ *Author* : @reporter\n├ *Closed by* : @closer\n├ *Labels* : bug\n└ *Time* : 20 Dec 2026, 07:00 UTC\n\n> isi\n\nhttps://github.com/tulir/whatsmeow/issues/12"
        ));
        assert!(n[2].text.starts_with(
            "『 🚀 RELEASE · PUBLISHED 』\n> tulir/whatsmeow\n\n*Rilis Baru*\n\n┌ *Author* : @owner\n├ *Tag* : `v1.2.0`\n├ *Assets* : 2\n└ *Time* : 20 Dec 2026, 08:00 UTC\n\nhttps://github.com/tulir/whatsmeow/releases/tag/v1.2.0"
        ));
        assert!(n[2].text.contains("*Rilis Baru*"));
    }

    #[test]
    fn excerpt_dipotong_300_dan_whitespace_dirapikan() {
        let body = format!("baris satu\n\n  {} akhir", "x".repeat(400));
        let out = flat_excerpt(&body, 300).unwrap();
        assert_eq!(out.chars().count(), 303);
        assert!(out.ends_with("..."));
        assert!(!out.contains('\n'));
        assert!(flat_excerpt("   \n", 300).is_none());
    }

    #[test]
    fn pr_merged_dan_issue_reopened() {
        let mut pr = ev_pr();
        pr["payload"]["action"] = json!("closed");
        pr["payload"]["pull_request"]["merged"] = json!(true);
        let issue = json!({
            "id": "7",
            "type": "IssuesEvent",
            "actor": {"login": "actor"},
            "repo": {"name": "tulir/whatsmeow"},
            "payload": {
                "action": "reopened",
                "issue": {
                    "number": 3,
                    "title": "Reopen",
                    "user": {"login": "u"},
                    "labels": [],
                    "comments": 0,
                    "body": null,
                    "html_url": "https://github.com/tulir/whatsmeow/issues/3"
                }
            },
            "created_at": "2026-12-20T09:00:00Z"
        });
        let n = notices_from_events(&[pr, issue]);
        let merged = n
            .iter()
            .find(|x| x.event_id == "2")
            .expect("notif PR merged");
        assert!(merged.text.contains("『 🔀 PULL REQUEST · MERGED 』"));
        let reopened = n
            .iter()
            .find(|x| x.event_id == "7")
            .expect("notif issue reopened");
        assert!(reopened.text.contains("『 🔄 ISSUE · REOPENED 』"));
        assert!(reopened.text.contains("├ *Reopened by* : @actor"));
        assert!(reopened.text.contains("├ *Labels* : -"));
    }

    #[test]
    fn validasi_repo_dan_interval() {
        assert_eq!(
            normalize_repo("Tulir/WhatsMeow"),
            Some("tulir/whatsmeow".into())
        );
        assert_eq!(normalize_repo("a/b/c"), None);
        assert_eq!(normalize_repo("https://github.com/a/b"), None);
        assert_eq!(normalize_repo("../b"), None);
        assert_eq!(normalize_repo("a/.."), None);
        assert_eq!(normalize_repo("a b/c"), None);
    }

    #[test]
    fn collect_watches_menggabung_grup_interval_min_dan_saluran() {
        let monitor = json!({
            "chats": {
                "111@g.us": {"enabled": true, "repos": {"Tulir/WhatsMeow": {"intervalMs": 300000, "channels": ["120@newsletter"]}}},
                "222@g.us": {"enabled": true, "repos": {"tulir/whatsmeow": {"intervalMs": 60000}}},
                "333@g.us": {"enabled": false, "repos": {"tulir/whatsmeow": {"intervalMs": 60000}, "x/y": {"intervalMs": 60000}}},
                "444@s.whatsapp.net": {"enabled": true, "repos": {"z/z": {"intervalMs": 60000}}}
            }
        });
        let w = collect_watches(&monitor);
        assert_eq!(w.len(), 1);
        let tw = &w["tulir/whatsmeow"];
        assert_eq!(tw.interval_ms, 60_000);
        assert_eq!(
            tw.destinations,
            vec![
                "111@g.us".to_string(),
                "120@newsletter".to_string(),
                "222@g.us".to_string()
            ]
        );
        assert_eq!(w["tulir/whatsmeow"].destinations.len(), 3);
    }

    #[test]
    fn baseline_senyap_dedupe_dan_batas_sepuluh() {
        let mut st = RepoState::default();
        let first = process_events(&mut st, vec![ev_star()], 1000);
        assert!(first.is_empty());
        assert!(st.baseline);
        assert_eq!(st.seen, vec!["1"]);
        let repeat = process_events(&mut st, vec![ev_star()], 2000);
        assert!(repeat.is_empty());
        assert_eq!(st.seen.len(), 1);

        let mut commits = Vec::new();
        for i in 0..12 {
            commits.push(json!({
                "id": format!("{i:040}"),
                "message": format!("commit {i}"),
                "author": {"name": "A"}
            }));
        }
        let push = json!({
            "id": "9",
            "type": "PushEvent",
            "actor": {"login": "a"},
            "repo": {"name": "a/b"},
            "payload": {"ref": "refs/heads/main", "commits": commits},
            "created_at": "2026-12-20T10:00:00Z"
        });
        let notices = process_events(&mut st, vec![push], 3000);
        assert_eq!(notices.len(), 10);
        assert_eq!(st.last_poll_ms, 3000);
    }

    #[test]
    fn state_prune_dan_simpan_atomik() {
        let mut st = MonitorState::default();
        st.repos.insert("a/b".into(), RepoState::default());
        st.repos.insert("c/d".into(), RepoState::default());
        let mut watches = BTreeMap::new();
        watches.insert(
            "a/b".into(),
            RepoWatch {
                interval_ms: 60_000,
                destinations: vec![],
            },
        );
        assert!(prune_state(&mut st, &watches));
        assert!(st.repos.contains_key("a/b"));
        assert!(!st.repos.contains_key("c/d"));
        let path = std::env::temp_dir().join(format!("oktz-gh-state-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        save_state(&path, &st).unwrap();
        assert_eq!(load_state(&path), st);
        let _ = std::fs::remove_file(&path);
    }

    #[derive(Debug)]
    struct StubHttp {
        responses: Vec<HttpResponse>,
        seen: std::sync::Mutex<Vec<HttpCall>>,
    }

    impl HttpGet for StubHttp {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            let idx = self.seen.lock().unwrap().len() - 1;
            self.responses.get(idx).cloned().ok_or(HttpError {
                message: "habis".into(),
            })
        }
    }

    fn response(status: u16, body: Value, headers: Vec<(&str, &str)>) -> HttpResponse {
        HttpResponse {
            status,
            body: oktz_plugin_api::HttpBody::Bytes {
                data: std::sync::Arc::from(body.to_string().into_bytes()),
                mimetype: None,
            },
            headers: headers
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[test]
    fn fetch_header_token_pagination_dan_rate_limit() {
        let stub = StubHttp {
            responses: vec![
                response(
                    200,
                    json!([ev_star()]),
                    vec![(
                        "Link",
                        "<https://api.github.com/repos/a/b/events?per_page=100&page=2>; rel=\"next\"",
                    )],
                ),
                response(200, json!([ev_pr()]), vec![]),
            ],
            seen: std::sync::Mutex::new(vec![]),
        };
        let FetchOutcome::Events(events) = fetch_events_with(&stub, "a/b", Some("TOKEN"), 1_000)
        else {
            panic!("harus events");
        };
        assert_eq!(events.len(), 2);
        let seen = stub.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(
            seen[0]
                .headers
                .iter()
                .any(|(k, v)| k == "Authorization" && v == "Bearer TOKEN")
        );
        assert!(seen[0].url.ends_with("/repos/a/b/events?per_page=100"));

        let limited = StubHttp {
            responses: vec![response(
                403,
                json!({"message": "rate limit"}),
                vec![
                    ("x-ratelimit-remaining", "0"),
                    ("x-ratelimit-reset", "1100"),
                ],
            )],
            seen: std::sync::Mutex::new(vec![]),
        };
        match fetch_events_with(&limited, "a/b", None, 1_000_000) {
            FetchOutcome::RateLimited { until_ms } => assert!(until_ms > 1_000_000),
            other => panic!("harus rate limited, dapat {other:?}"),
        }
    }
}
