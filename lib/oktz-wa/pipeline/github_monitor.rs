use super::*;
use chrono::{DateTime, Utc};
use oktz_plugin_api::{HttpCall, HttpGet, MediaSource, Reply};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const MIN_INTERVAL_MS: i64 = 60_000;
const MAX_INTERVAL_MS: i64 = 3_600_000;
const DEFAULT_INTERVAL_MS: i64 = 900_000;
const DEFAULT_MAX_NOTICES: usize = 10;
const MAX_SEEN: usize = 300;
const MAX_SEEN_COMMITS: usize = 60;
const MAX_COMMITS_PER_POLL: usize = 10;
const MAX_PR_ENRICH_PER_POLL: usize = 8;
const OG_BASE: &str = "https://opengraph.githubassets.com/0000000000000000000000000000000000000000000000000000000000000000";
const MEMBERSHIP_TTL: Duration = Duration::from_secs(300);
const SWEEP_INTERVAL_MS: i64 = 300_000;
const MISSING_DELETE_AFTER_MS: i64 = 1_800_000;

/// Satu poller logis per proses: monitor spawn di semua pipeline (bot utama
/// + jadibot), yang dapat lock yang poll+dispatch, sisanya skip siklus ini.
static MONITOR_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Registry pengirim hidup: `session_scope -> Weak<Pipeline>`. Scope unik
/// per sesi (`main` / `main:jadibot:<owner>:<number>`), tidak seperti
/// nomor bot yang bisa fallback tanpa digit. Weak supaya sesi jadibot yang
/// berhenti tidak ditahan hidup oleh registry.
static PENGIRIM: std::sync::Mutex<BTreeMap<String, Weak<Pipeline>>> =
    std::sync::Mutex::new(BTreeMap::new());

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct RepoWatch {
    pub interval_ms: i64,
    pub destinations: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct MonitorState {
    #[serde(default)]
    repos: BTreeMap<String, RepoState>,
    /// Batas rate-limit GitHub; persisten supaya poller yang pindah
    /// pipeline tidak langsung menembak API lagi.
    #[serde(default)]
    rate_until_ms: i64,
    /// Log watch terakhir; persisten supaya tidak dobel log saat poller
    /// pindah pipeline.
    #[serde(default)]
    last_watch_log: Option<String>,
    /// Grup config yang tidak ditemukan di bot mana pun: jid -> first-miss ms.
    #[serde(default)]
    missing_groups: BTreeMap<String, i64>,
    #[serde(default)]
    last_sweep_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct RepoState {
    #[serde(default)]
    seen: Vec<String>,
    #[serde(default)]
    seen_commits: Vec<String>,
    #[serde(default)]
    baseline: bool,
    #[serde(default)]
    commits_baseline: bool,
    #[serde(default)]
    last_poll_ms: i64,
    #[serde(default)]
    last_error: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    branch_checked: bool,
    #[serde(default)]
    events_etag: Option<String>,
    #[serde(default)]
    commits_etag: Option<String>,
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
    Data {
        value: Value,
        etag: Option<String>,
        next: Option<String>,
    },
    NotModified,
    RateLimited {
        until_ms: i64,
    },
    Error(String),
}

struct PollResult {
    branch: Option<String>,
    branch_checked: bool,
    rate_until: Option<i64>,
    events: FetchOutcome,
    commits: FetchOutcome,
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

fn jid_newsletter_valid(raw: &str) -> bool {
    raw.strip_suffix("@newsletter")
        .is_some_and(|user| !user.is_empty() && user.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn collect_watches(monitor: &Value) -> BTreeMap<String, RepoWatch> {
    let mut acc: BTreeMap<String, (i64, BTreeSet<String>)> = BTreeMap::new();
    // Format baru: groups.<jid>.enabled + repos.<repo>.groups.<jid>.{intervalMs,channels}.
    // Format lama chats.<jid>.repos masih dibaca sampai plugin menulis ulang.
    let groups_map = monitor.get("groups").and_then(Value::as_object);
    let enabled: BTreeSet<&str> = groups_map
        .into_iter()
        .flat_map(|m| m.iter())
        .filter(|(jid, g)| {
            jid.ends_with("@g.us") && g.get("enabled").and_then(Value::as_bool).unwrap_or(false)
        })
        .map(|(jid, _)| jid.as_str())
        .collect();
    if let Some(repos) = monitor.get("repos").and_then(Value::as_object) {
        for (repo, cfg) in repos {
            let Some(repo) = normalize_repo(repo) else {
                continue;
            };
            let Some(groups) = cfg.get("groups").and_then(Value::as_object) else {
                continue;
            };
            // Channel per grup: kalau grup di-off, channel-nya ikut berhenti.
            for (jid, g) in groups {
                if !enabled.contains(jid.as_str()) {
                    continue;
                }
                let interval = g
                    .get("intervalMs")
                    .and_then(Value::as_i64)
                    .unwrap_or(DEFAULT_INTERVAL_MS)
                    .clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
                let entry = acc
                    .entry(repo.clone())
                    .or_insert_with(|| (interval, BTreeSet::new()));
                entry.0 = entry.0.min(interval);
                entry.1.insert(jid.clone());
                for ch in g
                    .get("channels")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    let ch = ch.trim();
                    if jid_newsletter_valid(ch) {
                        entry.1.insert(ch.to_string());
                    }
                }
            }
        }
    }
    if let Some(chats) = monitor.get("chats").and_then(Value::as_object) {
        for (jid, chat) in chats {
            if !jid.ends_with("@g.us") {
                continue;
            }
            // Jid yang sudah ada di format baru memakai status `groups` saja.
            if groups_map.is_some_and(|g| g.contains_key(jid)) {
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
                    if jid_newsletter_valid(ch) {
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

fn load_state(ctx: &StoreContext) -> MonitorState {
    ctx.sidecar_value("github-monitor")
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn save_state(ctx: &StoreContext, state: &MonitorState) -> Result<(), String> {
    let value = serde_json::to_value(state).map_err(|e| e.to_string())?;
    ctx.save_sidecar_value("github-monitor", &value)
        .map_err(|e| e.detail)
}

fn prune_state(state: &mut MonitorState, watches: &BTreeMap<String, RepoWatch>) -> bool {
    let before = state.repos.len();
    state.repos.retain(|repo, _| watches.contains_key(repo));
    state.repos.len() != before
}

/// Snapshot membership satu bot. `None` = UNKNOWN (query gagal / tidak ada
/// client), beda dari `Some(kosong)` = terbukti tidak join apa pun.
#[derive(Debug, Clone, Default)]
pub(super) struct Membership {
    groups: Option<HashSet<String>>,
    channels_admin: Option<HashSet<String>>,
    /// Saluran ter-subscribe yang role-nya tidak dilaporkan server (`None`):
    /// bukan bukti bukan-admin, statusnya UNKNOWN.
    channels_unknown: Option<HashSet<String>>,
}

pub(super) struct MembershipCache {
    at: Instant,
    data: Membership,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keanggotaan {
    Member,
    Bukan,
    Unknown,
}

fn status_keanggotaan(m: &Membership, dest: &str) -> Keanggotaan {
    if dest.ends_with("@newsletter") {
        return match (&m.channels_admin, &m.channels_unknown) {
            (Some(admin), _) if admin.contains(dest) => Keanggotaan::Member,
            (_, Some(unknown)) if unknown.contains(dest) => Keanggotaan::Unknown,
            (Some(_), Some(_)) => Keanggotaan::Bukan,
            _ => Keanggotaan::Unknown,
        };
    }
    match &m.groups {
        None => Keanggotaan::Unknown,
        Some(s) if s.contains(dest) => Keanggotaan::Member,
        Some(_) => Keanggotaan::Bukan,
    }
}

/// Pisah saluran ter-subscribe: (admin Owner/Admin, unknown role `None`).
/// Subscriber/Guest terbukti bukan pengirim, masuk neither.
fn saluran_status<'a>(
    items: impl Iterator<Item = (&'a str, Option<&'a whatsapp_rust::NewsletterRole>)>,
) -> (HashSet<String>, HashSet<String>) {
    let mut admin = HashSet::new();
    let mut unknown = HashSet::new();
    for (jid, role) in items {
        match role {
            Some(whatsapp_rust::NewsletterRole::Owner | whatsapp_rust::NewsletterRole::Admin) => {
                admin.insert(jid.to_string());
            }
            None => {
                unknown.insert(jid.to_string());
            }
            Some(_) => {}
        }
    }
    (admin, unknown)
}

/// Nomor jadibot dari scope `main:jadibot:<owner>:<number>`.
fn nomor_dari_scope(scope: &str) -> Option<&str> {
    scope
        .strip_prefix("main:jadibot:")
        .and_then(|s| s.split_once(':'))
        .map(|(_, number)| number)
        .filter(|n| !n.is_empty())
}

/// Label pengirim untuk log: nomor jadibot / `main`, bukan scope penuh.
fn label_scope(scope: &str) -> &str {
    if scope == "main" {
        "main"
    } else {
        nomor_dari_scope(scope).unwrap_or(scope)
    }
}

/// Urutan prioritas pengirim: jadibot dulu (nomor menaik), `main` terakhir.
fn urut_kunci(mut keys: Vec<String>) -> Vec<String> {
    fn prioritas(scope: &str) -> (bool, usize, &str, &str) {
        let nomor = nomor_dari_scope(scope).unwrap_or("");
        (scope == "main", nomor.len(), nomor, scope)
    }
    keys.sort_by(|a, b| prioritas(a).cmp(&prioritas(b)));
    keys
}

/// Kandidat kirim terurut: known-member dulu (urutan prioritas masuk),
/// lalu unknown. Bukan-member tidak pernah dicoba.
fn urut_kandidat<T>(kandidat: &[(T, Keanggotaan)]) -> Vec<&T> {
    let mut out: Vec<&T> = kandidat
        .iter()
        .filter(|(_, s)| *s == Keanggotaan::Member)
        .map(|(t, _)| t)
        .collect();
    out.extend(
        kandidat
            .iter()
            .filter(|(_, s)| *s == Keanggotaan::Unknown)
            .map(|(t, _)| t),
    );
    out
}

fn buang_pengirim_mati(map: &mut BTreeMap<String, Weak<Pipeline>>) {
    map.retain(|_, w| w.strong_count() > 0);
}

/// Pipeline pengirim hidup `(scope, label log, pipeline)`, terurut
/// prioritas. Entri mati dibuang.
fn snapshot_pengirim() -> Vec<(String, String, Arc<Pipeline>)> {
    let mut map = PENGIRIM.lock().unwrap_or_else(|e| e.into_inner());
    buang_pengirim_mati(&mut map);
    urut_kunci(map.keys().cloned().collect())
        .into_iter()
        .filter_map(|k| {
            map.get(&k)
                .and_then(Weak::upgrade)
                .map(|p| (k.clone(), label_scope(&k).to_string(), p))
        })
        .collect()
}

/// Sweep hanya sah bila registry memuat bot utama + semua sesi jadibot di
/// settings. Registry sebagian (bot utama belum attach, jadibot belum
/// restore) tidak boleh jadi bukti grup hilang. `Err(alasan)` = batal.
fn registry_lengkap(terdaftar: &BTreeSet<String>, sessions: &Value) -> Result<(), String> {
    if !terdaftar.contains("main") {
        return Err("bot utama belum terdaftar di registry pengirim".to_string());
    }
    let arr = match sessions {
        Value::Null => return Ok(()),
        Value::Array(arr) => arr,
        _ => return Err("setting jadibotSessions bukan array".to_string()),
    };
    for e in arr {
        // Read relasional membuang `scope`; turunkan dari owner+number
        // seperti jalur jadibot lain.
        let scope = e
            .get("scope")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                let owner = e.get("owner").and_then(Value::as_str)?;
                let number = e.get("number").and_then(Value::as_str)?;
                (!owner.is_empty() && !number.is_empty())
                    .then(|| format!("main:jadibot:{owner}:{number}"))
            });
        match scope {
            Some(scope) if terdaftar.contains(&scope) => {}
            Some(scope) => {
                return Err(format!("sesi jadibot {scope} belum terdaftar di registry"));
            }
            None => return Err("entri jadibotSessions tanpa scope/owner/number".to_string()),
        }
    }
    Ok(())
}

/// Grup yang layak di-sweep: enabled DAN punya minimal satu watch efektif
/// (cermin `collect_watches`). Grup OFF / tanpa repo tidak pernah gagal
/// kirim, jadi tidak boleh ikut terhapus. Format legacy `chats`: enabled
/// default true, dan jid yang sudah ada di `groups` memakai status baru.
fn grup_sweep_di_config(monitor: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let groups_map = monitor.get("groups").and_then(Value::as_object);
    if let Some(repos) = monitor.get("repos").and_then(Value::as_object) {
        for (repo, cfg) in repos {
            if normalize_repo(repo).is_none() {
                continue;
            }
            let Some(groups) = cfg.get("groups").and_then(Value::as_object) else {
                continue;
            };
            for jid in groups.keys() {
                let enabled = groups_map
                    .and_then(|m| m.get(jid))
                    .and_then(|g| g.get("enabled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if jid.ends_with("@g.us") && enabled {
                    out.insert(jid.clone());
                }
            }
        }
    }
    if let Some(chats) = monitor.get("chats").and_then(Value::as_object) {
        for (jid, chat) in chats {
            if !jid.ends_with("@g.us") || groups_map.is_some_and(|g| g.contains_key(jid)) {
                continue;
            }
            if !chat.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
                continue;
            }
            let punya_watch = chat
                .get("repos")
                .and_then(Value::as_object)
                .is_some_and(|repos| repos.keys().any(|r| normalize_repo(r).is_some()));
            if punya_watch {
                out.insert(jid.clone());
            }
        }
    }
    out
}

struct HasilSweep {
    first_miss: Vec<String>,
    hapus: Vec<String>,
}

/// Evaluasi sweep grup hilang. `member_union: None` = ada snapshot unknown
/// atau registry kosong: sweep batal, miss tidak dihitung, tidak ada hapus.
/// Grup muncul lagi -> catatan miss dibersihkan. Absent terus >=30 menit
/// antar-sweep sah -> masuk daftar hapus (catatan dipertahankan sampai
/// penghapusan config benar-benar berhasil).
fn evaluasi_sweep(
    state: &mut MonitorState,
    config_groups: &BTreeSet<String>,
    member_union: Option<&HashSet<String>>,
    now: i64,
) -> HasilSweep {
    state
        .missing_groups
        .retain(|jid, _| config_groups.contains(jid));
    let mut hasil = HasilSweep {
        first_miss: Vec::new(),
        hapus: Vec::new(),
    };
    let Some(union) = member_union else {
        return hasil;
    };
    for jid in config_groups {
        if union.contains(jid) {
            state.missing_groups.remove(jid);
            continue;
        }
        match state.missing_groups.get(jid) {
            None => {
                state.missing_groups.insert(jid.clone(), now);
                hasil.first_miss.push(jid.clone());
            }
            Some(&first) if now.saturating_sub(first) >= MISSING_DELETE_AFTER_MS => {
                hasil.hapus.push(jid.clone());
            }
            Some(_) => {}
        }
    }
    hasil
}

fn event_id(v: &Value) -> Option<String> {
    v.get("id").and_then(Value::as_str).map(str::to_string)
}

fn parse_time_raw(raw: &str) -> (i64, String) {
    match DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|d| d.with_timezone(&Utc))
    {
        Some(dt) => (
            dt.timestamp_millis(),
            dt.format("%d %b %Y, %H:%M UTC").to_string(),
        ),
        None => (0, "-".to_string()),
    }
}

fn parse_notice_time(v: &Value) -> (i64, String) {
    parse_time_raw(
        v.get("created_at")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    )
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
    notices_from_events_filtered(events, |_| false)
}

fn notices_from_events_filtered(events: &[Value], skip: impl Fn(&str) -> bool) -> Vec<EventNotice> {
    let mut out = Vec::new();
    for ev in events {
        let Some(event_id) = event_id(ev) else {
            continue;
        };
        if skip(&event_id) {
            continue;
        }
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
                if pr.get("title").and_then(Value::as_str).is_none() {
                    // Events API memangkas payload PR (tanpa title/user/stat);
                    // kalau enrichment gagal, lewati daripada kirim notif rusak.
                    continue;
                }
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

/// Notifikasi commit dari `GET /repos/{repo}/commits` (Events API sudah tidak
/// membawa `payload.commits`, dan kadang PushEvent tidak muncul sama sekali).
pub(super) fn notices_from_commits(
    repo: &str,
    branch: &str,
    commits: &[Value],
) -> Vec<EventNotice> {
    let branch = if branch.is_empty() { "-" } else { branch };
    let mut out = Vec::new();
    for commit in commits {
        let sha = commit
            .get("sha")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if sha.is_empty() {
            continue;
        }
        let message = commit
            .pointer("/commit/message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let title = message.lines().next().unwrap_or_default().trim();
        let author_name = commit
            .pointer("/commit/author/name")
            .and_then(Value::as_str)
            .or_else(|| {
                commit
                    .pointer("/commit/committer/name")
                    .and_then(Value::as_str)
            })
            .unwrap_or_default();
        let login = commit
            .pointer("/author/login")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let date = commit
            .pointer("/commit/committer/date")
            .and_then(Value::as_str)
            .or_else(|| {
                commit
                    .pointer("/commit/author/date")
                    .and_then(Value::as_str)
            })
            .unwrap_or_default();
        let (created_ms, time) = parse_time_raw(date);
        let url = format!("https://github.com/{repo}/commit/{sha}");
        let sha_short: String = sha.chars().take(7).collect();
        let fields = [
            ("Author", author_commit(author_name, login)),
            ("Branch", branch.to_string()),
            ("SHA", format!("`{sha_short}`")),
            ("Time", time),
        ];
        let text = compose(
            &header("📝", "COMMIT", None),
            repo,
            Some(title),
            &fields,
            None,
            &url,
        );
        out.push(EventNotice {
            event_id: format!("commit:{sha}"),
            created_ms,
            text,
            url,
            title: short_text(title, 120),
            description: format!("{repo} · {sha_short}"),
            image_url: og_url(&format!("{repo}/commit/{sha}")),
        });
    }
    out
}

/// PR event terpangkas yang gagal di-enrich (title belum ada).
fn is_unenriched_pr(ev: &Value) -> bool {
    ev.get("type").and_then(Value::as_str) == Some("PullRequestEvent")
        && matches!(
            ev["payload"]["action"].as_str(),
            Some("opened" | "closed" | "reopened")
        )
        && ev["payload"]["pull_request"]
            .get("title")
            .and_then(Value::as_str)
            .is_none()
}

/// Gabungkan notice event + commit, dedupe lewat `state.seen`, dan pasang
/// baseline terpisah supaya poll pertama (atau setelah fetch gagal) tidak
/// membanjiri grup dengan notifikasi lama.
fn collect_notices(
    repo: &str,
    state: &mut RepoState,
    events: Option<&[Value]>,
    commits: Option<&[Value]>,
    now_ms: i64,
) -> Vec<EventNotice> {
    let mut seen: HashSet<String> = state
        .seen
        .iter()
        .chain(state.seen_commits.iter())
        .cloned()
        .collect();
    let mut notices = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    let mut commit_ids: Vec<String> = Vec::new();
    let was_baseline = state.baseline;

    if let Some(events) = events {
        // Urut lama→baru supaya drain(0..) membuang id tertua.
        for ev in events.iter().rev() {
            let Some(id) = event_id(ev) else {
                continue;
            };
            // PR belum ter-enrich tidak ditandai seen supaya dicoba lagi poll
            // berikutnya. Poll baseline tetap menandai semua (tanpa notif).
            if was_baseline && is_unenriched_pr(ev) {
                continue;
            }
            ids.push(id);
        }
        if was_baseline {
            notices.extend(
                notices_from_events_filtered(events, |id| seen.contains(id))
                    .into_iter()
                    .filter(|n| !seen.contains(n.event_id.as_str())),
            );
        }
        state.baseline = true;
    }
    if let Some(commits) = commits {
        for c in commits.iter().rev() {
            if let Some(sha) = c.get("sha").and_then(Value::as_str) {
                commit_ids.push(format!("commit:{sha}"));
            }
        }
        if state.commits_baseline {
            let branch = state.branch.as_deref().unwrap_or("-");
            notices.extend(
                notices_from_commits(repo, branch, commits)
                    .into_iter()
                    .filter(|n| !seen.contains(n.event_id.as_str())),
            );
        }
        state.commits_baseline = true;
    }
    notices.sort_by(|a, b| {
        a.created_ms
            .cmp(&b.created_ms)
            .then_with(|| a.event_id.cmp(&b.event_id))
            .then_with(|| a.text.cmp(&b.text))
    });
    // >10 notice dalam satu siklus: buang yang paling lama, kirim yang terbaru.
    if notices.len() > DEFAULT_MAX_NOTICES {
        let buang = notices.len() - DEFAULT_MAX_NOTICES;
        notices.drain(0..buang);
    }
    for id in ids {
        if seen.insert(id.clone()) {
            state.seen.push(id);
        }
    }
    for id in commit_ids {
        if seen.insert(id.clone()) {
            state.seen_commits.push(id);
        }
    }
    if state.seen.len() > MAX_SEEN {
        let buang = state.seen.len() - MAX_SEEN;
        state.seen.drain(0..buang);
    }
    if state.seen_commits.len() > MAX_SEEN_COMMITS {
        let buang = state.seen_commits.len() - MAX_SEEN_COMMITS;
        state.seen_commits.drain(0..buang);
    }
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

fn http_json(
    http: &dyn HttpGet,
    url: &str,
    token: Option<&str>,
    now_ms: i64,
    etag: Option<&str>,
) -> FetchOutcome {
    let mut req = HttpCall::get(url.to_string())
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2026-03-10")
        .header("User-Agent", "oktz-github-monitor")
        .with_timeout(20_000)
        .terima_semua_status();
    if let Some(token) = token {
        req = req.header("Authorization", format!("Bearer {token}"));
    }
    if let Some(etag) = etag {
        req = req.header("If-None-Match", etag);
    }
    let res = match http.call(&req) {
        Ok(res) => res,
        Err(e) => return FetchOutcome::Error(e.message),
    };
    match res.status {
        304 => FetchOutcome::NotModified,
        403 | 429 => {
            let limited = res.status == 429
                || header_value(&res.headers, "retry-after").is_some()
                || header_value(&res.headers, "x-ratelimit-remaining").map(str::trim) == Some("0");
            if limited {
                FetchOutcome::RateLimited {
                    until_ms: rate_reset_ms(&res.headers, now_ms),
                }
            } else {
                FetchOutcome::Error("HTTP 403".to_string())
            }
        }
        s if s >= 400 => FetchOutcome::Error(format!("HTTP {s}")),
        _ => {
            let etag = header_value(&res.headers, "etag").map(str::to_string);
            let next = next_link(&res.headers);
            match res.json() {
                Some(value) => FetchOutcome::Data { value, etag, next },
                None => FetchOutcome::Error("respons GitHub bukan JSON".to_string()),
            }
        }
    }
}

fn fetch_events_with(
    http: &dyn HttpGet,
    repo: &str,
    token: Option<&str>,
    now_ms: i64,
    etag: Option<&str>,
) -> FetchOutcome {
    let mut url = format!("https://api.github.com/repos/{repo}/events?per_page=100");
    let mut events = Vec::new();
    let mut first_etag = None;
    for page in 0..2 {
        match http_json(
            http,
            &url,
            token,
            now_ms,
            if page == 0 { etag } else { None },
        ) {
            FetchOutcome::Data { value, etag, next } => {
                let Value::Array(batch) = value else {
                    return FetchOutcome::Error("respons GitHub bukan array".to_string());
                };
                if page == 0 {
                    first_etag = etag;
                }
                events.extend(batch);
                match next {
                    Some(next) if page == 0 && next.starts_with("https://api.github.com/") => {
                        url = next;
                    }
                    _ => break,
                }
            }
            other => return other,
        }
    }
    FetchOutcome::Data {
        value: Value::Array(events),
        etag: first_etag,
        next: None,
    }
}

fn fetch_commits_with(
    http: &dyn HttpGet,
    repo: &str,
    branch: Option<&str>,
    token: Option<&str>,
    now_ms: i64,
    etag: Option<&str>,
) -> FetchOutcome {
    let mut url =
        format!("https://api.github.com/repos/{repo}/commits?per_page={MAX_COMMITS_PER_POLL}");
    if let Some(branch) = branch {
        url.push_str(&format!("&sha={}", encode_path_segment(branch)));
    }
    http_json(http, &url, token, now_ms, etag)
}

fn fetch_branch(http: &dyn HttpGet, repo: &str, token: Option<&str>, now_ms: i64) -> FetchOutcome {
    let url = format!("https://api.github.com/repos/{repo}");
    http_json(http, &url, token, now_ms, None)
}

/// Events API (sejak perubahan Okt 2025) memangkas `payload.pull_request`
/// jadi tanpa title/user/stat. Ambil detail lewat REST supaya format notif
/// tetap lengkap; gagal fetch → event dilewati di `notices_from_events`.
fn enrich_pr_events(
    http: &dyn HttpGet,
    repo: &str,
    events: &mut [Value],
    token: Option<&str>,
    now_ms: i64,
    seen: &HashSet<&str>,
) -> Option<i64> {
    let mut cache: std::collections::HashMap<i64, Option<Value>> = std::collections::HashMap::new();
    let mut budget = MAX_PR_ENRICH_PER_POLL;
    let mut rate_until = None;
    for ev in events {
        if ev.get("type").and_then(Value::as_str) != Some("PullRequestEvent") {
            continue;
        }
        if ev
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| seen.contains(id))
        {
            continue;
        }
        let action = ev["payload"]["action"].as_str().unwrap_or_default();
        if !matches!(action, "opened" | "closed" | "reopened") {
            continue;
        }
        let pr = &ev["payload"]["pull_request"];
        if pr.get("title").and_then(Value::as_str).is_some() {
            continue;
        }
        let Some(number) = pr.get("number").and_then(Value::as_i64) else {
            continue;
        };
        if let std::collections::hash_map::Entry::Vacant(slot) = cache.entry(number) {
            if budget == 0 {
                continue;
            }
            budget -= 1;
            let url = format!("https://api.github.com/repos/{repo}/pulls/{number}");
            let fetched = match http_json(http, &url, token, now_ms, None) {
                FetchOutcome::Data { value, .. } => Some(value),
                FetchOutcome::RateLimited { until_ms } => {
                    budget = 0;
                    rate_until = Some(until_ms);
                    None
                }
                _ => None,
            };
            slot.insert(fetched);
        }
        if let Some(Some(detail)) = cache.get(&number) {
            ev["payload"]["pull_request"] = detail.clone();
        }
    }
    rate_until
}

fn poll_repo(
    http: &dyn HttpGet,
    repo: &str,
    token: Option<&str>,
    now_ms: i64,
    state: &RepoState,
) -> PollResult {
    let mut branch = state.branch.clone();
    let mut branch_checked = state.branch_checked || branch.is_some();
    if branch.is_none() && !state.branch_checked {
        branch_checked = true;
        match fetch_branch(http, repo, token, now_ms) {
            FetchOutcome::Data { value, .. } => {
                branch = value
                    .get("default_branch")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .filter(|b| !b.is_empty());
            }
            FetchOutcome::RateLimited { until_ms } => {
                return PollResult {
                    branch,
                    branch_checked,
                    rate_until: Some(until_ms),
                    events: FetchOutcome::RateLimited { until_ms },
                    commits: FetchOutcome::RateLimited { until_ms },
                };
            }
            _ => {}
        }
    }
    let mut events = fetch_events_with(http, repo, token, now_ms, state.events_etag.as_deref());
    let mut rate_until = None;
    if let FetchOutcome::Data { value, etag, next } = events {
        let mut value = value;
        if state.baseline
            && let Some(arr) = value.as_array_mut()
        {
            let seen: HashSet<&str> = state.seen.iter().map(String::as_str).collect();
            rate_until = enrich_pr_events(http, repo, arr, token, now_ms, &seen);
        }
        events = FetchOutcome::Data { value, etag, next };
    }
    // Rate limit dari events/enrichment: jangan tambah request commits.
    let commits = match &events {
        FetchOutcome::RateLimited { until_ms } => FetchOutcome::RateLimited {
            until_ms: *until_ms,
        },
        _ => fetch_commits_with(
            http,
            repo,
            branch.as_deref(),
            token,
            now_ms,
            state.commits_etag.as_deref(),
        ),
    };
    PollResult {
        branch,
        branch_checked,
        rate_until,
        events,
        commits,
    }
}

pub(super) fn env_token() -> Option<String> {
    std::env::var("GITHUB_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl Pipeline {
    pub(super) fn daftar_pengirim_ghwatch(self: &Arc<Self>) {
        PENGIRIM
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(self.session_scope.clone(), Arc::downgrade(self));
    }

    /// Nomor AKUN bot pipeline LAIN yang hidup di proses ini.
    ///
    /// Hanya akun bot, BUKAN pemilik jadibot: pemilik jadibot adalah
    /// manusia, reaksinya perintah user yang sah di pipeline mana pun
    /// yang bisa eksekusi. Memasukkannya membuat reaksi owner/admin
    /// yang kebetulan punya jadibot hidup dibuang bot utama diam-diam,
    /// mati total bila jadibotnya tidak di grup itu.
    pub(super) fn nomor_bot_lain(&self) -> Vec<String> {
        self.nomor_lain(false)
    }

    /// Nomor yang tidak boleh jadi target 👙 di pipeline ini: akun bot
    /// sebelah plus pemilik jadibot sebelah (plugin hanya tahu bot dan
    /// pemiliknya sendiri; pipeline pemiliknya yang menolak dengan teks).
    pub(super) fn nomor_target_terlindungi_lain(&self) -> Vec<String> {
        self.nomor_lain(true)
    }

    fn nomor_lain(&self, sertakan_pemilik_jadibot: bool) -> Vec<String> {
        let mut map = PENGIRIM.lock().unwrap_or_else(|e| e.into_inner());
        // Entri pipeline yang sudah drop tidak boleh memfilter selamanya.
        map.retain(|scope, weak| scope == &self.session_scope || weak.upgrade().is_some());
        let mut out = Vec::new();
        for (scope, weak) in map.iter() {
            if scope == &self.session_scope {
                continue;
            }
            if let Some(p) = weak.upgrade() {
                out.push(p.bot_id.clone());
                out.extend(p.bot_jids());
                if sertakan_pemilik_jadibot && !p.plugin_src.jadibot_owner.is_empty() {
                    out.push(p.plugin_src.jadibot_owner.clone());
                }
            }
        }
        out
    }

    /// Segarkan cache membership bila basi/`force`. Query gagal atau client
    /// tidak ada = UNKNOWN per sisi, bukan kosong.
    async fn segarkan_membership(&self, force: bool) {
        if !force {
            let cache = self.gh_membership.lock().unwrap_or_else(|e| e.into_inner());
            if cache
                .as_ref()
                .is_some_and(|c| c.at.elapsed() < MEMBERSHIP_TTL)
            {
                return;
            }
        }
        let data = match self.sender.client() {
            None => Membership::default(),
            Some(client) => {
                // ID grup saja, BUKAN semua_grup() yang fetch metadata per grup.
                let groups = client
                    .groups()
                    .list_participating()
                    .await
                    .ok()
                    .map(|daftar| daftar.iter().map(|g| g.id.to_string()).collect());
                let saluran = client
                    .newsletter()
                    .list_subscribed()
                    .await
                    .ok()
                    .map(|daftar| {
                        let jids: Vec<String> = daftar.iter().map(|m| m.jid.to_string()).collect();
                        saluran_status(
                            jids.iter()
                                .map(String::as_str)
                                .zip(daftar.iter().map(|m| m.role.as_ref())),
                        )
                    });
                let (channels_admin, channels_unknown) = match saluran {
                    Some((admin, unknown)) => (Some(admin), Some(unknown)),
                    None => (None, None),
                };
                Membership {
                    groups,
                    channels_admin,
                    channels_unknown,
                }
            }
        };
        *self.gh_membership.lock().unwrap_or_else(|e| e.into_inner()) = Some(MembershipCache {
            at: Instant::now(),
            data,
        });
    }

    async fn status_tujuan(&self, dest: &str) -> Keanggotaan {
        self.segarkan_membership(false).await;
        let cache = self.gh_membership.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .as_ref()
            .map_or(Keanggotaan::Unknown, |c| status_keanggotaan(&c.data, dest))
    }

    /// Snapshot grup segar paksa untuk sweep. `None` = unknown, sweep batal.
    async fn snapshot_grup(&self) -> Option<HashSet<String>> {
        self.segarkan_membership(true).await;
        let cache = self.gh_membership.lock().unwrap_or_else(|e| e.into_inner());
        cache.as_ref().and_then(|c| c.data.groups.clone())
    }

    fn invalidasi_membership(&self) {
        *self.gh_membership.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Kirim satu notice ke satu tujuan lewat tepat satu bot: kandidat
    /// member berprioritas jadibot dulu, unknown sesudahnya, gagal pindah
    /// kandidat berikutnya.
    async fn kirim_ke_tujuan(self: &Arc<Self>, repo: &str, dest: &str, notice: &EventNotice) {
        let mut kandidat = snapshot_pengirim();
        if kandidat.is_empty() {
            // Belum ada pipeline terdaftar (mis. jalur test): coba diri
            // sendiri sebagai unknown, perilaku lama.
            kandidat.push((
                self.session_scope.clone(),
                label_scope(&self.session_scope).to_string(),
                Arc::clone(self),
            ));
        }
        let mut berstatus: Vec<((String, Arc<Pipeline>), Keanggotaan)> =
            Vec::with_capacity(kandidat.len());
        for (_, label, pipeline) in kandidat {
            let status = pipeline.status_tujuan(dest).await;
            berstatus.push(((label, pipeline), status));
        }
        let urutan = urut_kandidat(&berstatus);
        if urutan.is_empty() {
            tracing::warn!(
                repo = %repo,
                dest = %dest,
                "[ghwatch] tidak ada bot member tujuan, notifikasi dilewati"
            );
            return;
        }
        for (key, pipeline) in urutan {
            match pipeline.kirim_notifikasi_github(dest, notice).await {
                Ok(()) => {
                    tracing::info!("[ghwatch] {repo} -> {dest} via bot {key}");
                    return;
                }
                Err(e) => {
                    tracing::warn!(
                        repo = %repo,
                        dest = %dest,
                        bot = %key,
                        error = %e,
                        "gagal kirim notifikasi github, coba bot berikutnya"
                    );
                    pipeline.invalidasi_membership();
                }
            }
        }
        tracing::warn!(
            repo = %repo,
            dest = %dest,
            "[ghwatch] semua kandidat bot gagal kirim notifikasi"
        );
    }

    /// Sweep grup enabled+ber-watch yang tidak ditemukan di bot mana pun.
    /// Hanya sah bila registry lengkap (bot utama + semua sesi jadibot
    /// settings) dan snapshot grup semua pipeline segar berhasil; selain
    /// itu miss tidak dihitung. Penghapusan config atomik di store.
    async fn sweep_grup_hilang(&self, state: &mut MonitorState, now: i64) {
        state.last_sweep_ms = now;
        let monitor = self.ctx.setting("githubMonitor");
        let config_groups = grup_sweep_di_config(&monitor);
        let pengirim = snapshot_pengirim();
        let terdaftar: BTreeSet<String> =
            pengirim.iter().map(|(scope, _, _)| scope.clone()).collect();
        if let Err(alasan) = registry_lengkap(&terdaftar, &self.ctx.setting("jadibotSessions")) {
            tracing::warn!(alasan = %alasan, "[ghwatch] sweep grup hilang dibatalkan");
            evaluasi_sweep(state, &config_groups, None, now);
            return;
        }
        let mut union: Option<HashSet<String>> = Some(HashSet::new());
        for (_, label, pipeline) in &pengirim {
            match pipeline.snapshot_grup().await {
                Some(grup) => {
                    if let Some(u) = &mut union {
                        u.extend(grup);
                    }
                }
                None => {
                    tracing::warn!(
                        bot = %label,
                        "[ghwatch] snapshot grup unknown, sweep grup hilang dibatalkan"
                    );
                    union = None;
                }
            }
        }
        let hasil = evaluasi_sweep(state, &config_groups, union.as_ref(), now);
        for jid in &hasil.first_miss {
            tracing::warn!(
                grup = %jid,
                "[ghwatch] grup tidak ditemukan di bot utama/jadibot mana pun, mulai hitung masa tenggang hapus"
            );
        }
        if hasil.hapus.is_empty() {
            return;
        }
        match self.ctx.hapus_grup_github_monitor(&hasil.hapus, now) {
            Ok(HasilHapusGrupGithub::Dihapus(dihapus)) => {
                for jid in &hasil.hapus {
                    state.missing_groups.remove(jid);
                }
                for jid in &dihapus {
                    tracing::info!(
                        grup = %jid,
                        "[ghwatch] grup tidak ditemukan di bot mana pun selama >=30m, dihapus dari config"
                    );
                }
            }
            Ok(HasilHapusGrupGithub::TidakBerubah) => {
                // Sudah hilang dari config (edit user): bersihkan catatan
                // supaya grup yang ditambah lagi tidak langsung terhapus.
                for jid in &hasil.hapus {
                    state.missing_groups.remove(jid);
                }
            }
            Ok(HasilHapusGrupGithub::LegacyChats) => {
                tracing::warn!(
                    "[ghwatch] config githubMonitor masih format legacy chats, penghapusan grup hilang dibatalkan"
                );
            }
            Err(e) => {
                tracing::warn!(
                    error = %e.detail,
                    "[ghwatch] gagal hapus grup hilang dari config, dicoba sweep berikut"
                );
            }
        }
    }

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
        let http = Arc::new(oktz_plugin_api::UreqHttp::new());
        let token = env_token();
        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            // Tepat satu poller logis: pipeline lain (bot utama/jadibot)
            // skip siklus ini. Poller pindah sendiri kalau pemegang lock mati.
            let Ok(_guard) = MONITOR_LOCK.try_lock() else {
                continue;
            };
            let now = now_ms();
            // State segar tiap siklus di dalam lock: salinan lama pipeline
            // lain tidak boleh menimpa seen/rate/miss terbaru.
            let mut state = load_state(&self.ctx);
            let mut dirty = false;
            if now.saturating_sub(state.last_sweep_ms) >= SWEEP_INTERVAL_MS {
                // Sweep sebelum baca watch: config hasil hapus langsung
                // tercermin siklus ini, dan sweep jalan walau tidak ada
                // notice / semua grup OFF / sedang rate-limited.
                self.sweep_grup_hilang(&mut state, now).await;
                dirty = true;
            }
            let monitor = self.ctx.setting("githubMonitor");
            let watches = collect_watches(&monitor);
            let watch_log = if watches.is_empty() {
                "tidak ada repo dipantau (grup OFF / belum ada .ghwatch)".to_string()
            } else {
                watches
                    .iter()
                    .map(|(repo, w)| {
                        format!(
                            "{repo} tiap {}m ke {} tujuan",
                            w.interval_ms / 60_000,
                            w.destinations.len()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            // Log sekali tiap daftar watch berubah, termasuk kosong, supaya
            // monitor yang diam bisa dibedakan dari monitor yang mati.
            if state.last_watch_log.as_deref() != Some(watch_log.as_str()) {
                tracing::info!("[ghwatch] {watch_log}");
                state.last_watch_log = Some(watch_log);
                dirty = true;
            }
            dirty |= prune_state(&mut state, &watches);
            if watches.is_empty() || now < state.rate_until_ms {
                if dirty {
                    let _ = save_state(&self.ctx, &state);
                }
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
                let prev = state.repos.get(repo).cloned().unwrap_or_default();
                let http_req = Arc::clone(&http);
                let repo_req = repo.clone();
                let token_req = token.clone();
                let poll = tokio::task::spawn_blocking(move || {
                    poll_repo(&*http_req, &repo_req, token_req.as_deref(), now, &prev)
                })
                .await
                .unwrap_or_else(|e| PollResult {
                    branch: None,
                    branch_checked: false,
                    rate_until: None,
                    events: FetchOutcome::Error(format!("task gagal: {e}")),
                    commits: FetchOutcome::Error(format!("task gagal: {e}")),
                });

                let mut events_data: Option<(Vec<Value>, Option<String>)> = None;
                let mut commits_data: Option<(Vec<Value>, Option<String>)> = None;
                let mut error: Option<String> = None;
                let mut rate: Option<i64> = None;
                let mut unchanged = 0u8;

                match poll.events {
                    FetchOutcome::Data {
                        value: Value::Array(v),
                        etag,
                        ..
                    } => events_data = Some((v, etag)),
                    FetchOutcome::Data { .. } => {
                        error = Some("respons events bukan array".to_string());
                    }
                    FetchOutcome::NotModified => unchanged += 1,
                    FetchOutcome::RateLimited { until_ms } => rate = Some(until_ms),
                    FetchOutcome::Error(e) => error = Some(e),
                }
                match poll.commits {
                    FetchOutcome::Data {
                        value: Value::Array(v),
                        etag,
                        ..
                    } => commits_data = Some((v, etag)),
                    FetchOutcome::Data { .. } => {
                        error.get_or_insert_with(|| "respons commits bukan array".to_string());
                    }
                    FetchOutcome::NotModified => unchanged += 1,
                    FetchOutcome::RateLimited { until_ms } => {
                        rate.get_or_insert(until_ms);
                    }
                    FetchOutcome::Error(e) => {
                        if rate.is_none() {
                            error.get_or_insert(e);
                        }
                    }
                }
                if let Some(branch) = poll.branch {
                    let entry = state.repos.entry(repo.clone()).or_default();
                    if entry.branch.as_deref() != Some(branch.as_str()) {
                        entry.branch = Some(branch);
                        dirty = true;
                    }
                }
                if poll.branch_checked {
                    let entry = state.repos.entry(repo.clone()).or_default();
                    if !entry.branch_checked {
                        entry.branch_checked = true;
                        dirty = true;
                    }
                }
                if poll.rate_until.is_some() {
                    rate = rate.or(poll.rate_until);
                }
                if events_data.is_some() || commits_data.is_some() {
                    let entry = state.repos.entry(repo.clone()).or_default();
                    if let Some((_, etag)) = &events_data {
                        entry.events_etag = etag.clone();
                    }
                    if let Some((_, etag)) = &commits_data {
                        entry.commits_etag = etag.clone();
                    }
                    let notices = collect_notices(
                        repo,
                        entry,
                        events_data.as_ref().map(|(v, _)| v.as_slice()),
                        commits_data.as_ref().map(|(v, _)| v.as_slice()),
                        now,
                    );
                    dirty = true;
                    if let Err(e) = save_state(&self.ctx, &state) {
                        tracing::warn!(error = %e, "gagal simpan state github monitor");
                    } else {
                        dirty = false;
                    }
                    for notice in &notices {
                        for dest in &target.destinations {
                            self.kirim_ke_tujuan(repo, dest, notice).await;
                        }
                    }
                }
                if let Some(until_ms) = rate {
                    state.rate_until_ms = until_ms;
                    let entry = state.repos.entry(repo.clone()).or_default();
                    entry.last_error = Some("rate limited".to_string());
                    dirty = true;
                    break;
                }
                if let Some(e) = error {
                    let entry = state.repos.entry(repo.clone()).or_default();
                    entry.last_poll_ms = now;
                    entry.last_error = Some(e.clone());
                    dirty = true;
                    tracing::warn!(repo = %repo, error = %e, "gagal poll event github");
                } else if unchanged == 2 {
                    // 304 dua-duanya: tidak ada data baru, tapi interval poll
                    // tetap harus maju supaya tidak poll tiap tick. Harus
                    // persisten: state dimuat segar tiap siklus.
                    let entry = state.repos.entry(repo.clone()).or_default();
                    entry.last_poll_ms = now;
                    entry.last_error = None;
                    dirty = true;
                }
            }
            if dirty && save_state(&self.ctx, &state).is_err() {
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
            "sha": "8ea869c416ffcf75b40c2a27e27817e72ccb3689",
            "commit": {
                "author": {"name": "Juan Manuel", "date": "2026-12-20T22:27:00Z"},
                "committer": {"name": "Juan Manuel", "date": "2026-12-20T22:27:00Z"},
                "message": "fix(voip): validate STUN framing in is_whatsapp_pong (#2454)\n\nbody commit"
            },
            "author": {"login": "JuanMCanchala"}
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
        let n = notices_from_commits("oxidezap/whatsapp-rust", "main", &[ev_commit()]);
        assert_eq!(n.len(), 1);
        assert_eq!(
            n[0].text,
            "『 📝 COMMIT 』\n> oxidezap/whatsapp-rust\n\n*fix(voip): validate STUN framing in is_whatsapp_pong (#2454)*\n\n┌ *Author* : Juan Manuel (@JuanMCanchala)\n├ *Branch* : main\n├ *SHA* : `8ea869c`\n└ *Time* : 20 Dec 2026, 22:27 UTC\n\nhttps://github.com/oxidezap/whatsapp-rust/commit/8ea869c416ffcf75b40c2a27e27817e72ccb3689"
        );
        assert_eq!(
            n[0].event_id,
            "commit:8ea869c416ffcf75b40c2a27e27817e72ccb3689"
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
            "groups": {
                "111@g.us": {"enabled": true},
                "222@g.us": {"enabled": true},
                "333@g.us": {"enabled": false},
                "444@s.whatsapp.net": {"enabled": true}
            },
            "repos": {
                "Tulir/WhatsMeow": {
                    "groups": {
                        "111@g.us": {"intervalMs": 300000, "channels": ["120@newsletter", "bad"]},
                        "222@g.us": {"intervalMs": 60000},
                        "333@g.us": {"intervalMs": 60000, "channels": ["130@newsletter"]}
                    }
                },
                "x/y": {"groups": {"333@g.us": {"intervalMs": 60000}}},
                "z/z": {"groups": {"444@s.whatsapp.net": {"intervalMs": 60000}}}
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
            ],
            "channel grup OFF (130) tidak ikut; channel non-digit ditolak"
        );

        // Format lama chats.* masih dibaca sampai plugin menulis ulang.
        let legacy = json!({
            "groups": {"222@g.us": {"enabled": false}},
            "chats": {
                "111@g.us": {"enabled": true, "repos": {"Tulir/WhatsMeow": {"intervalMs": 300000, "channels": ["120@newsletter"]}}},
                "222@g.us": {"enabled": true, "repos": {"tulir/whatsmeow": {"intervalMs": 60000}}},
                "333@g.us": {"enabled": false, "repos": {"tulir/whatsmeow": {"intervalMs": 60000}, "x/y": {"intervalMs": 60000}}},
                "444@s.whatsapp.net": {"enabled": true, "repos": {"z/z": {"intervalMs": 60000}}}
            }
        });
        let lw = collect_watches(&legacy);
        assert_eq!(lw.len(), 1);
        assert_eq!(lw["tulir/whatsmeow"].interval_ms, 300_000);
        assert_eq!(
            lw["tulir/whatsmeow"].destinations,
            vec!["111@g.us".to_string(), "120@newsletter".to_string()],
            "222 ada di groups (OFF) → entri chats lama diabaikan"
        );
    }

    #[test]
    fn baseline_senyap_dedupe_dan_batas_sepuluh() {
        let mut st = RepoState::default();
        let first = collect_notices("a/b", &mut st, Some(&[ev_star()]), None, 1000);
        assert!(first.is_empty());
        assert!(st.baseline);
        assert_eq!(st.seen, vec!["1"]);
        let repeat = collect_notices("a/b", &mut st, Some(&[ev_star()]), None, 2000);
        assert!(repeat.is_empty());
        assert_eq!(st.seen.len(), 1);

        let mk = |i: usize| {
            json!({
                "sha": format!("{i:040}"),
                "commit": {
                    "author": {"name": "A", "date": "2026-12-20T10:00:00Z"},
                    "committer": {"name": "A", "date": "2026-12-20T10:00:00Z"},
                    "message": format!("commit {i}")
                }
            })
        };
        let old: Vec<Value> = (0..12).map(mk).collect();
        let baseline = collect_notices("a/b", &mut st, None, Some(&old), 2500);
        assert!(baseline.is_empty(), "baseline commit tidak boleh notif");
        assert!(st.commits_baseline);
        let dedupe = collect_notices("a/b", &mut st, None, Some(&old), 2600);
        assert!(dedupe.is_empty());

        let mut fresh: Vec<Value> = (100..112).map(mk).collect();
        let before = collect_notices("a/b", &mut st, None, Some(&fresh), 3000);
        assert_eq!(before.len(), 10, "maksimal 10 notif per siklus");
        assert_eq!(st.last_poll_ms, 3000);

        fresh.truncate(1);
        fresh[0]["sha"] = json!("ffffffffffffffffffffffffffffffffffffffff");
        let one = collect_notices("a/b", &mut st, None, Some(&fresh), 4000);
        assert_eq!(one.len(), 1);
        assert!(one[0].text.contains("『 📝 COMMIT 』"));
    }

    #[test]
    fn multi_event_terpisah_per_notice() {
        let mut st = RepoState {
            baseline: true,
            commits_baseline: true,
            ..RepoState::default()
        };
        let release = json!({
            "id": "20",
            "type": "ReleaseEvent",
            "actor": {"login": "OktzO"},
            "repo": {"name": "tulir/whatsmeow"},
            "payload": {
                "action": "published",
                "release": {
                    "tag_name": "v9.9.9",
                    "name": "Rilis",
                    "author": {"login": "OktzO"},
                    "assets": [],
                    "html_url": "https://github.com/tulir/whatsmeow/releases/tag/v9.9.9"
                }
            },
            "created_at": "2026-12-20T08:00:00Z"
        });
        let notices = collect_notices(
            "tulir/whatsmeow",
            &mut st,
            Some(&[ev_star(), release]),
            Some(&[ev_commit()]),
            1_000,
        );
        assert_eq!(notices.len(), 3, "1 event/commit = 1 notice terpisah");
        assert!(notices.iter().any(|n| n.text.contains("『 ⭐ STAR 』")));
        assert!(notices.iter().any(|n| n.text.contains("『 🚀 RELEASE")));
        assert!(notices.iter().any(|n| n.text.contains("『 📝 COMMIT 』")));
        for n in &notices {
            assert!(!n.text.contains("『 ⭐ STAR 』") || !n.text.contains("『 📝 COMMIT 』"));
            assert_eq!(n.text.matches('』').count(), 1, "satu header per pesan");
        }
    }

    #[test]
    fn pr_belum_enrich_tidak_ditandai_seen_dan_dicoba_lagi() {
        let trimmed = json!({
            "id": "30",
            "type": "PullRequestEvent",
            "actor": {"login": "u"},
            "repo": {"name": "tulir/whatsmeow"},
            "payload": {
                "action": "opened",
                "number": 1448,
                "pull_request": {
                    "number": 1448,
                    "url": "https://api.github.com/repos/tulir/whatsmeow/pulls/1448",
                    "head": {"ref": "fix/x"},
                    "base": {"ref": "main"}
                }
            },
            "created_at": "2026-12-21T22:06:31Z"
        });
        let mut st = RepoState {
            baseline: true,
            commits_baseline: true,
            ..RepoState::default()
        };
        let first = collect_notices(
            "tulir/whatsmeow",
            &mut st,
            Some(std::slice::from_ref(&trimmed)),
            None,
            1_000,
        );
        assert!(first.is_empty());
        assert!(
            !st.seen.contains(&"30".to_string()),
            "PR belum ter-enrich tidak boleh ditandai seen"
        );

        let mut enriched = trimmed.clone();
        enriched["payload"]["pull_request"]["title"] = json!("judul");
        enriched["payload"]["pull_request"]["user"] = json!({"login": "u"});
        let second = collect_notices("tulir/whatsmeow", &mut st, Some(&[enriched]), None, 2_000);
        assert_eq!(second.len(), 1);
        assert!(second[0].text.contains("*#1448 judul*"));
        assert!(st.seen.contains(&"30".to_string()));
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
        st.rate_until_ms = 123_456;
        st.last_watch_log = Some("a/b tiap 5m ke 2 tujuan, c/d tiap 10m".into());
        st.missing_groups.insert("120363@g.us".into(), 999);
        st.last_sweep_ms = 777;
        let dir =
            std::env::temp_dir().join(format!("oktz-gh-state-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let ctx = StoreContext::open_relational(&path).unwrap();
        save_state(&ctx, &st).unwrap();
        let ctx2 = StoreContext::open_relational(&path).unwrap();
        assert_eq!(load_state(&ctx2), st);
        assert!(!dir.join("github-monitor.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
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
                    vec![
                        ("ETag", "\"e1\""),
                        (
                            "Link",
                            "<https://api.github.com/repos/a/b/events?per_page=100&page=2>; rel=\"next\"",
                        ),
                    ],
                ),
                response(200, json!([ev_pr()]), vec![]),
            ],
            seen: std::sync::Mutex::new(vec![]),
        };
        let FetchOutcome::Data {
            value: Value::Array(events),
            etag,
            ..
        } = fetch_events_with(&stub, "a/b", Some("TOKEN"), 1_000, Some("\"lama\""))
        else {
            panic!("harus data");
        };
        assert_eq!(events.len(), 2);
        assert_eq!(etag.as_deref(), Some("\"e1\""));
        let seen = stub.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(
            seen[0]
                .headers
                .iter()
                .any(|(k, v)| k == "Authorization" && v == "Bearer TOKEN")
        );
        assert!(
            seen[0]
                .headers
                .iter()
                .any(|(k, v)| k == "If-None-Match" && v == "\"lama\"")
        );
        assert!(seen[0].url.ends_with("/repos/a/b/events?per_page=100"));
        assert!(
            !seen[1].headers.iter().any(|(k, _)| k == "If-None-Match"),
            "halaman 2 tidak membawa etag"
        );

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
        match fetch_events_with(&limited, "a/b", None, 1_000_000, None) {
            FetchOutcome::RateLimited { until_ms } => assert!(until_ms > 1_000_000),
            other => panic!("harus rate limited, dapat {other:?}"),
        }
    }

    #[test]
    fn commits_dan_branch_difetch_dengan_etag_dan_sha() {
        let stub = StubHttp {
            responses: vec![
                response(200, json!([ev_commit()]), vec![("ETag", "\"c1\"")]),
                response(200, json!({"default_branch": "main"}), vec![]),
            ],
            seen: std::sync::Mutex::new(vec![]),
        };
        let outcome = fetch_commits_with(&stub, "a/b", Some("main"), None, 1_000, None);
        let FetchOutcome::Data { value, etag, .. } = &outcome else {
            panic!("harus data");
        };
        assert_eq!(value.as_array().map(Vec::len), Some(1));
        assert_eq!(etag.as_deref(), Some("\"c1\""));
        {
            let seen = stub.seen.lock().unwrap();
            assert!(
                seen[0]
                    .url
                    .ends_with("/repos/a/b/commits?per_page=10&sha=main"),
                "url: {}",
                seen[0].url
            );
        }
        assert_eq!(
            fetch_branch(&stub, "a/b", None, 1_000),
            FetchOutcome::Data {
                value: json!({"default_branch": "main"}),
                etag: None,
                next: None,
            }
        );

        let not_modified = StubHttp {
            responses: vec![response(304, json!(null), vec![])],
            seen: std::sync::Mutex::new(vec![]),
        };
        assert_eq!(
            fetch_commits_with(&not_modified, "a/b", None, None, 1_000, Some("\"c1\"")),
            FetchOutcome::NotModified
        );
    }

    #[test]
    fn pr_trimmed_dienrich_lewat_rest_dan_notif_lengkap() {
        let mut ev = json!({
            "id": "10",
            "type": "PullRequestEvent",
            "actor": {"login": "ThiagoBauken"},
            "repo": {"name": "tulir/whatsmeow"},
            "payload": {
                "action": "closed",
                "number": 1448,
                "pull_request": {
                    "url": "https://api.github.com/repos/tulir/whatsmeow/pulls/1448",
                    "number": 1448,
                    "head": {"ref": "fix/msmsg"},
                    "base": {"ref": "main"}
                }
            },
            "created_at": "2026-12-21T22:06:31Z"
        });
        // Tanpa enrich, payload terpangkas → tidak menghasilkan notif rusak.
        assert!(notices_from_events(std::slice::from_ref(&ev)).is_empty());

        let detail = json!({
            "number": 1448,
            "title": "title dari rest",
            "user": {"login": "ThiagoBauken"},
            "head": {"ref": "fix/msmsg"},
            "base": {"ref": "main"},
            "changed_files": 4,
            "additions": 175,
            "deletions": 6,
            "commits": 1,
            "body": "isi pr",
            "html_url": "https://github.com/tulir/whatsmeow/pull/1448",
            "merged": true
        });
        let stub = StubHttp {
            responses: vec![response(200, detail, vec![])],
            seen: std::sync::Mutex::new(vec![]),
        };
        let mut events = vec![ev.clone()];
        let empty = HashSet::new();
        let _ = enrich_pr_events(&stub, "tulir/whatsmeow", &mut events, None, 1_000, &empty);
        assert_eq!(
            events[0]["payload"]["pull_request"]["title"],
            "title dari rest"
        );
        {
            let seen = stub.seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(
                seen[0].url,
                "https://api.github.com/repos/tulir/whatsmeow/pulls/1448"
            );
        }
        let n = notices_from_events(&events);
        assert_eq!(n.len(), 1);
        assert!(n[0].text.contains("『 🔀 PULL REQUEST · MERGED 』"));
        assert!(n[0].text.contains("*#1448 title dari rest*"));
        assert!(n[0].text.contains("├ *Changes* : 4 files  +175  -6"));
        assert!(n[0].text.contains("└ *Time* : 21 Dec 2026, 22:06 UTC"));

        // Event lama yang sudah lengkap tidak memicu fetch tambahan.
        let complete = StubHttp {
            responses: vec![],
            seen: std::sync::Mutex::new(vec![]),
        };
        let mut full = vec![ev_pr()];
        let _ = enrich_pr_events(&complete, "tulir/whatsmeow", &mut full, None, 1_000, &empty);
        assert!(complete.seen.lock().unwrap().is_empty());

        // Event yang sudah pernah diproses (ada di seen) tidak di-fetch ulang.
        let mut skip_events = vec![ev.clone()];
        let _ = enrich_pr_events(&stub, "tulir/whatsmeow", &mut skip_events, None, 1_000, &{
            let mut s = HashSet::new();
            s.insert("10");
            s
        });
        assert_eq!(stub.seen.lock().unwrap().len(), 1, "tidak ada fetch kedua");
        ev["payload"]["pull_request"]["title"] = json!("x");
        assert_eq!(notices_from_events(&[ev]).len(), 1);
    }

    fn membership_grup(grup: &[&str]) -> Membership {
        Membership {
            groups: Some(grup.iter().map(|s| s.to_string()).collect()),
            channels_admin: Some(HashSet::new()),
            channels_unknown: Some(HashSet::new()),
        }
    }

    #[test]
    fn pengirim_jadibot_dulu_main_fallback() {
        // Campuran: jadibot + main sama-sama member -> jadibot.
        let kandidat = vec![
            (
                "628111".to_string(),
                status_keanggotaan(&membership_grup(&["1@g.us"]), "1@g.us"),
            ),
            (
                "main".to_string(),
                status_keanggotaan(&membership_grup(&["1@g.us"]), "1@g.us"),
            ),
        ];
        assert_eq!(urut_kandidat(&kandidat), vec!["628111", "main"]);

        // Jadibot saja member.
        let kandidat = vec![
            (
                "628111".to_string(),
                status_keanggotaan(&membership_grup(&["1@g.us"]), "1@g.us"),
            ),
            (
                "main".to_string(),
                status_keanggotaan(&membership_grup(&[]), "1@g.us"),
            ),
        ];
        assert_eq!(urut_kandidat(&kandidat), vec!["628111"]);

        // Main saja member.
        let kandidat = vec![
            (
                "628111".to_string(),
                status_keanggotaan(&membership_grup(&[]), "1@g.us"),
            ),
            (
                "main".to_string(),
                status_keanggotaan(&membership_grup(&["1@g.us"]), "1@g.us"),
            ),
        ];
        assert_eq!(urut_kandidat(&kandidat), vec!["main"]);

        // Tidak ada member: tidak ada kandidat.
        let kandidat = vec![
            (
                "628111".to_string(),
                status_keanggotaan(&membership_grup(&[]), "1@g.us"),
            ),
            (
                "main".to_string(),
                status_keanggotaan(&membership_grup(&["2@g.us"]), "1@g.us"),
            ),
        ];
        assert!(urut_kandidat(&kandidat).is_empty());
    }

    #[test]
    fn pengirim_unknown_setelah_known_member() {
        let unknown = Membership::default();
        assert_eq!(status_keanggotaan(&unknown, "1@g.us"), Keanggotaan::Unknown);
        let kandidat = vec![
            ("628111".to_string(), status_keanggotaan(&unknown, "1@g.us")),
            (
                "main".to_string(),
                status_keanggotaan(&membership_grup(&["1@g.us"]), "1@g.us"),
            ),
        ];
        // Known-member main menang atas unknown jadibot; unknown tetap
        // dicoba sebagai cadangan.
        assert_eq!(urut_kandidat(&kandidat), vec!["main", "628111"]);
    }

    #[test]
    fn saluran_owner_admin_member_none_unknown_subscriber_bukan() {
        use whatsapp_rust::NewsletterRole;
        let (admin, unknown) = saluran_status(
            [
                ("1@newsletter", Some(&NewsletterRole::Owner)),
                ("2@newsletter", Some(&NewsletterRole::Admin)),
                ("3@newsletter", Some(&NewsletterRole::Subscriber)),
                ("4@newsletter", Some(&NewsletterRole::Guest)),
                ("5@newsletter", None),
            ]
            .into_iter(),
        );
        assert_eq!(admin.len(), 2);
        assert_eq!(unknown, HashSet::from(["5@newsletter".to_string()]));
        let m = Membership {
            groups: Some(HashSet::new()),
            channels_admin: Some(admin),
            channels_unknown: Some(unknown),
        };
        assert_eq!(status_keanggotaan(&m, "2@newsletter"), Keanggotaan::Member);
        assert_eq!(
            status_keanggotaan(&m, "5@newsletter"),
            Keanggotaan::Unknown,
            "role None bukan bukti bukan-admin"
        );
        assert_eq!(
            status_keanggotaan(&m, "3@newsletter"),
            Keanggotaan::Bukan,
            "Subscriber tidak boleh jadi pengirim saluran"
        );
        assert_eq!(status_keanggotaan(&m, "4@newsletter"), Keanggotaan::Bukan);
        // Unknown dicoba setelah known-admin, sebelum tidak sama sekali.
        let kandidat = vec![
            ("628111".to_string(), status_keanggotaan(&m, "5@newsletter")),
            ("main".to_string(), status_keanggotaan(&m, "2@newsletter")),
        ];
        assert_eq!(urut_kandidat(&kandidat), vec!["main", "628111"]);
    }

    #[test]
    fn urut_kunci_scope_jadibot_nomor_menaik_main_terakhir() {
        assert_eq!(
            urut_kunci(vec![
                "main".into(),
                "main:jadibot:628900:628222222".into(),
                "main:jadibot:628900:628111".into(),
                "main:jadibot:628800:628111111".into(),
            ]),
            vec![
                "main:jadibot:628900:628111",
                "main:jadibot:628800:628111111",
                "main:jadibot:628900:628222222",
                "main"
            ]
        );
        assert_eq!(label_scope("main"), "main");
        assert_eq!(label_scope("main:jadibot:628900:628111"), "628111");
    }

    #[test]
    fn registry_lengkap_butuh_main_dan_semua_sesi() {
        let sessions = json!([
            {"owner": "628900", "number": "628111"},
            {"owner": "628900", "number": "628222", "scope": "main:jadibot:628900:628222"}
        ]);
        let lengkap: BTreeSet<String> = [
            "main".into(),
            "main:jadibot:628900:628111".into(),
            "main:jadibot:628900:628222".into(),
        ]
        .into();
        assert!(registry_lengkap(&lengkap, &sessions).is_ok());
        assert!(registry_lengkap(&lengkap, &Value::Null).is_ok());

        // Bot utama belum terdaftar: batal walau jadibot lengkap.
        let tanpa_main: BTreeSet<String> =
            lengkap.iter().filter(|s| *s != "main").cloned().collect();
        assert!(registry_lengkap(&tanpa_main, &sessions).is_err());

        // Satu sesi settings belum terdaftar (belum restore): batal.
        let sebagian: BTreeSet<String> =
            ["main".into(), "main:jadibot:628900:628111".into()].into();
        let err = registry_lengkap(&sebagian, &sessions).unwrap_err();
        assert!(err.contains("628222"), "{err}");

        // Entri rusak / sessions bukan array: batal, bukan dianggap kosong.
        assert!(registry_lengkap(&lengkap, &json!([{"owner": "628900"}])).is_err());
        assert!(registry_lengkap(&lengkap, &json!({"x": 1})).is_err());
    }

    #[derive(Debug)]
    struct StubSender;

    impl MessageSender for StubSender {
        fn send(&self, _to: &str, _message: wa::Message, _extra: Vec<Node>) -> SendBox<'_> {
            Box::pin(async { Ok(()) })
        }
    }

    #[test]
    fn registry_kunci_scope_tidak_tabrakan_bot_id_fallback() {
        let dir =
            std::env::temp_dir().join(format!("oktz-ghwatch-registry-{}.json", std::process::id()));
        std::fs::write(&dir, "{}").unwrap();
        let buat = |bot_id: &str, scope: &str| {
            Arc::new(
                Pipeline::new(
                    StoreContext::new(Arc::new(JsonStore::open(&dir).unwrap())),
                    Arc::new(StubSender),
                    bot_id,
                    ParseOptions::default(),
                )
                .with_session_scope(scope),
            )
        };
        // bot_id jadibot fallback tanpa digit ("oktz"): kunci lama
        // kunci_bot() mengembalikan "main" dan menimpa entri bot utama.
        let main = buat("628900", "main");
        let jadibot = buat("oktz", "main:jadibot:628900:628111");
        let mut map: BTreeMap<String, Weak<Pipeline>> = BTreeMap::new();
        map.insert(main.session_scope.clone(), Arc::downgrade(&main));
        map.insert(jadibot.session_scope.clone(), Arc::downgrade(&jadibot));
        map.insert("main:jadibot:628900:628222".into(), Weak::new());
        buang_pengirim_mati(&mut map);
        assert_eq!(map.len(), 2, "jadibot fallback tidak menimpa main");
        assert!(map.contains_key("main"));
        assert!(map.contains_key("main:jadibot:628900:628111"));
        drop(jadibot);
        buang_pengirim_mati(&mut map);
        assert_eq!(map.keys().collect::<Vec<_>>(), vec!["main"]);
        let _ = std::fs::remove_file(&dir);
    }

    #[test]
    fn sweep_first_miss_dan_masa_tenggang() {
        let config: BTreeSet<String> = ["1@g.us".into(), "2@g.us".into()].into();
        let union: HashSet<String> = ["2@g.us".into()].into();
        let mut state = MonitorState::default();

        // First miss: dicatat, belum dihapus.
        let h = evaluasi_sweep(&mut state, &config, Some(&union), 1_000_000);
        assert_eq!(h.first_miss, vec!["1@g.us"]);
        assert!(h.hapus.is_empty());
        assert_eq!(state.missing_groups["1@g.us"], 1_000_000);

        // Absent <30 menit: belum hapus, first-miss tidak bergeser.
        let h = evaluasi_sweep(
            &mut state,
            &config,
            Some(&union),
            1_000_000 + MISSING_DELETE_AFTER_MS - 1,
        );
        assert!(h.first_miss.is_empty());
        assert!(h.hapus.is_empty());
        assert_eq!(state.missing_groups["1@g.us"], 1_000_000);

        // Absent >=30 menit: hapus.
        let h = evaluasi_sweep(
            &mut state,
            &config,
            Some(&union),
            1_000_000 + MISSING_DELETE_AFTER_MS,
        );
        assert_eq!(h.hapus, vec!["1@g.us"]);
    }

    #[test]
    fn sweep_muncul_lagi_reset_dan_unknown_memblokir() {
        let config: BTreeSet<String> = ["1@g.us".into()].into();
        let kosong: HashSet<String> = HashSet::new();
        let ada: HashSet<String> = ["1@g.us".into()].into();
        let mut state = MonitorState::default();
        evaluasi_sweep(&mut state, &config, Some(&kosong), 0);
        assert!(state.missing_groups.contains_key("1@g.us"));

        // Unknown: batal total, miss tidak dihitung dan tidak dihapus
        // walau sudah lewat masa tenggang.
        let h = evaluasi_sweep(&mut state, &config, None, MISSING_DELETE_AFTER_MS * 2);
        assert!(h.first_miss.is_empty());
        assert!(h.hapus.is_empty());
        assert_eq!(state.missing_groups["1@g.us"], 0);

        // Muncul lagi: catatan dibersihkan.
        let h = evaluasi_sweep(&mut state, &config, Some(&ada), MISSING_DELETE_AFTER_MS * 2);
        assert!(h.hapus.is_empty());
        assert!(state.missing_groups.is_empty());

        // Grup sudah tidak di config: catatan di-prune.
        evaluasi_sweep(&mut state, &config, Some(&kosong), 0);
        evaluasi_sweep(&mut state, &BTreeSet::new(), Some(&kosong), 1);
        assert!(state.missing_groups.is_empty());
    }

    #[test]
    fn grup_sweep_hanya_enabled_dan_ber_watch() {
        let monitor = json!({
            "groups": {
                "1@g.us": {"enabled": true},
                "2@g.us": {"enabled": false},
                "3@g.us": {"enabled": true},
                "4@g.us": {"enabled": true}
            },
            "repos": {
                "a/b": {"groups": {
                    "1@g.us": {"intervalMs": 300000, "channels": []},
                    "2@g.us": {"intervalMs": 300000, "channels": []}
                }},
                "bukan-repo": {"groups": {
                    "4@g.us": {"intervalMs": 300000, "channels": []}
                }}
            },
            "chats": {
                "5@g.us": {"repos": {"e/f": {"intervalMs": 300000}}},
                "6@g.us": {"enabled": false, "repos": {"e/f": {"intervalMs": 300000}}},
                "7@g.us": {"enabled": true, "repos": {}},
                "1@g.us": {"enabled": true, "repos": {"e/f": {"intervalMs": 300000}}}
            }
        });
        // 1: enabled+watch. 2: OFF. 3: enabled tanpa watch. 4: repo tidak
        // valid. 5: legacy enabled default true + watch. 6: legacy OFF.
        // 7: legacy tanpa watch.
        assert_eq!(
            grup_sweep_di_config(&monitor),
            BTreeSet::from(["1@g.us".into(), "5@g.us".into()])
        );
    }

    #[test]
    fn state_lama_tanpa_field_baru_terbaca() {
        let lama = json!({"repos": {"a/b": {"seen": ["1"], "baseline": true}}});
        let state: MonitorState = serde_json::from_value(lama).unwrap();
        assert_eq!(state.rate_until_ms, 0);
        assert!(state.last_watch_log.is_none());
        assert!(state.missing_groups.is_empty());
        assert_eq!(state.last_sweep_ms, 0);
    }
}
