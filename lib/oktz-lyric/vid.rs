//! lirikvid render.js (NimzzAI/fitur) ditulis ulang: flags, link YouTube,
//! pencarian video + kandidat lrclib, pemilihan lirik, thumbnail, lalu
//! render scene::vid. Dipecah probe/render mengikuti pola job existing:
//! probe menyelesaikan lagu+audio+lirik+background dan mengembalikan info
//! (status JS onInfo), render menggambar dari state di work dir.
//!
//! Backend download audio memakai song::download_audio (yt-dlp + fallback
//! existing), bukan ytdlv2 JS; hasil audionya setara untuk render.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::exec::run_cmd;
use crate::glyph::GlyphCache;
use crate::job::{JobResult, JobSpec, write_result};
use crate::pipeline::PipelineConfig;
use crate::scene::vid::{VidLine, decode_image_capped, render_vid};
use crate::song::{download_audio, http_agent};

const MAX_SECONDS: f64 = 12.0 * 60.0;
const AGENT: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/137.0.0.0 Mobile Safari/537.36";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct VidFlags {
    pub hd: bool,
    pub no_lyrics: bool,
    pub offset: f64,
    pub query: String,
}

/// Hapus semua kemunculan pola flag nama JS: `\s(--|—|-)<name>(?=\s)`.
fn strip_named_flag(chars: &mut Vec<char>, names: &[&str]) -> bool {
    let mut found = false;
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        if j + 1 < chars.len() && chars[j] == '-' && chars[j + 1] == '-' {
            j += 2;
        } else if j < chars.len() && (chars[j] == '—' || chars[j] == '-') {
            j += 1;
        } else {
            i += 1;
            continue;
        }
        let mut matched = None;
        for name in names {
            let n: Vec<char> = name.chars().collect();
            if j + n.len() < chars.len()
                && chars[j..j + n.len()]
                    .iter()
                    .zip(&n)
                    .all(|(a, b)| a.eq_ignore_ascii_case(b))
                && chars[j + n.len()].is_whitespace()
            {
                matched = Some(j + n.len());
                break;
            }
        }
        match matched {
            Some(end) => {
                chars.drain(i..end);
                found = true;
            }
            None => i += 1,
        }
    }
    found
}

/// parseFlags render.js persis, termasuk urutan hd -> nolirik -> offset.
pub fn parse_flags(input: &str) -> VidFlags {
    let mut chars: Vec<char> = format!(" {input} ").chars().collect();
    let hd = strip_named_flag(&mut chars, &["1080p", "1080", "hd"]);
    let no_lyrics = strip_named_flag(&mut chars, &["nolirik", "nolyrics", "nolyric"]);
    let mut offset = 0.0f64;
    // /\s(?:--|—|-)?offset[= ]\s*([+-]?\d+(?:[.,]\d+)?)(?=\s)/gi
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        if j + 1 < chars.len() && chars[j] == '-' && chars[j + 1] == '-' {
            j += 2;
        } else if j < chars.len() && (chars[j] == '—' || chars[j] == '-') {
            j += 1;
        }
        let word: Vec<char> = "offset".chars().collect();
        if j + word.len() >= chars.len()
            || !chars[j..j + word.len()]
                .iter()
                .zip(&word)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            i += 1;
            continue;
        }
        let mut k = j + word.len();
        if k >= chars.len() || !(chars[k] == '=' || chars[k] == ' ') {
            i += 1;
            continue;
        }
        k += 1;
        while k < chars.len() && chars[k].is_whitespace() {
            k += 1;
        }
        let start = k;
        if k < chars.len() && (chars[k] == '+' || chars[k] == '-') {
            k += 1;
        }
        let digits_start = k;
        while k < chars.len() && chars[k].is_ascii_digit() {
            k += 1;
        }
        if k == digits_start {
            i += 1;
            continue;
        }
        if k + 1 < chars.len()
            && (chars[k] == '.' || chars[k] == ',')
            && chars[k + 1].is_ascii_digit()
        {
            k += 1;
            while k < chars.len() && chars[k].is_ascii_digit() {
                k += 1;
            }
        }
        if k >= chars.len() || !chars[k].is_whitespace() {
            i += 1;
            continue;
        }
        let num: String = chars[start..k].iter().collect();
        if let Ok(v) = num.replace(',', ".").parse::<f64>() {
            // JS tanpa cap; offset ratusan digit jadi inf dan job ditolak
            // validate. Cap +-120 detik: di luar itu lirik tidak berguna.
            if v.is_finite() {
                offset = v.clamp(-120.0, 120.0);
            }
        }
        chars.drain(i..k);
    }
    VidFlags {
        hd,
        no_lyrics,
        offset,
        query: chars.iter().collect::<String>().trim().to_string(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct YoutubeLink {
    pub id: String,
    pub raw: String,
    pub url: String,
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// parseYoutube render.js: youtu.be / watch / shorts / live / embed / v.
pub fn parse_youtube(text: &str) -> Option<YoutubeLink> {
    // ASCII saja: to_lowercase Unicode bisa mengubah panjang byte
    // (İ, K) dan menggeser indeks potong ke text asli.
    let lower: String = text.chars().map(|c| c.to_ascii_lowercase()).collect();
    // (host pattern, penanda sesudah host yang mendahului ID)
    for host in ["youtu.be/", "youtube.com/", "youtube-nocookie.com/"] {
        let mut search_from = 0;
        while let Some(rel) = lower[search_from..].find(host) {
            let host_at = search_from + rel;
            // host harus di awal atau sesudah skema/subdomain yang sah
            let before = &lower[..host_at];
            let prefix_ok = before.is_empty()
                || before.ends_with("://")
                || before.ends_with("www.")
                || before.ends_with("m.")
                || before.ends_with("music.")
                || before.ends_with(char::is_whitespace);
            let after_host = host_at + host.len();
            let rest = &text[after_host..];
            let id_at = if host == "youtu.be/" {
                Some(after_host)
            } else {
                let rest_lower = &lower[after_host..];
                let mut found = None;
                for pat in ["shorts/", "live/", "embed/", "v/"] {
                    if rest_lower.starts_with(pat) {
                        found = Some(after_host + pat.len());
                        break;
                    }
                }
                if found.is_none() && rest_lower.starts_with("watch?") {
                    // v= boleh sesudah parameter lain tanpa spasi/#
                    if let Some(vpos) = rest_lower.find("v=") {
                        let between = &rest_lower[6..vpos];
                        if !between.contains(char::is_whitespace)
                            && !between.contains('#')
                            && (between.is_empty() || between.ends_with('&'))
                        {
                            found = Some(after_host + vpos + 2);
                        }
                    }
                }
                found
            };
            if prefix_ok {
                if let Some(id_at) = id_at {
                    let id: String = text[id_at..].chars().take(11).collect();
                    let next = text[id_at..].chars().nth(11);
                    if id.chars().count() == 11
                        && id.chars().all(is_id_char)
                        && !next.is_some_and(is_id_char)
                    {
                        // raw: dari awal skema/host sampai suffix [?&#/]\S*
                        let mut raw_start = host_at;
                        for pre in [
                            "https://www.",
                            "http://www.",
                            "https://m.",
                            "http://m.",
                            "https://music.",
                            "http://music.",
                            "https://",
                            "http://",
                            "www.",
                            "m.",
                            "music.",
                        ] {
                            if lower[..host_at].ends_with(pre) {
                                raw_start = host_at - pre.len();
                                break;
                            }
                        }
                        let mut raw_end = id_at + id.len();
                        let tail = &text[raw_end..];
                        if tail.starts_with(['?', '&', '#', '/']) {
                            let extra: usize = tail
                                .chars()
                                .take_while(|c| !c.is_whitespace() && *c != '>')
                                .map(|c| c.len_utf8())
                                .sum();
                            raw_end += extra;
                        }
                        return Some(YoutubeLink {
                            url: format!("https://www.youtube.com/watch?v={id}"),
                            raw: text[raw_start..raw_end].to_string(),
                            id,
                        });
                    }
                }
            }
            let _ = rest;
            search_from = host_at + host.len();
        }
    }
    None
}

fn other_link(input: &str) -> bool {
    let lower = input.to_lowercase();
    lower.contains("http://")
        || lower.contains("https://")
        || lower.contains("youtube.com/")
        || lower.contains("youtu.be/")
}

/// plain() render.js: NFKD, lowercase, buang diakritik, non-alnum -> spasi.
pub fn plain(s: &str) -> String {
    let mut out = String::new();
    for ch in s.nfkd() {
        if ('\u{300}'..='\u{36f}').contains(&ch) {
            continue;
        }
        for c in ch.to_lowercase() {
            if c.is_alphanumeric() {
                out.push(c);
            } else if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
        }
    }
    out.trim().to_string()
}

pub fn similarity(query: &str, candidate: &str) -> f64 {
    let words: Vec<String> = plain(query)
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    if words.is_empty() {
        return 0.0;
    }
    let have = plain(candidate);
    words.iter().filter(|w| have.contains(w.as_str())).count() as f64 / words.len() as f64
}

#[derive(Debug, Clone)]
pub struct LrcCandidate {
    pub artist: String,
    pub title: String,
    pub duration: f64,
    pub synced: String,
    pub score: f64,
}

fn http_get(agent: &ureq::Agent, url: &str, referer: Option<&str>) -> Option<Vec<u8>> {
    let mut req = agent.get(url).header("user-agent", AGENT);
    if let Some(r) = referer {
        req = req.header("referer", r);
    }
    let mut res = req.call().ok()?;
    if res.status().as_u16() >= 400 {
        return None;
    }
    res.body_mut().read_to_vec().ok()
}

fn lrc_search(agent: &ureq::Agent, query: &str) -> Vec<LrcCandidate> {
    if query.is_empty() {
        return Vec::new();
    }
    let q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", query)
        .finish();
    let referer = format!(
        "https://lrclib.net/search/{}",
        url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>()
    );
    let Some(body) = http_get(
        agent,
        &format!("https://lrclib.net/api/search?{q}"),
        Some(&referer),
    ) else {
        return Vec::new();
    };
    let Ok(list) = serde_json::from_slice::<Vec<Value>>(&body) else {
        return Vec::new();
    };
    list.into_iter()
        .filter_map(|x| {
            let synced = x.get("syncedLyrics")?.as_str()?.to_string();
            if synced.is_empty() || x.get("instrumental").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            let artist = x
                .get("artistName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let title = x
                .get("trackName")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| x.get("name").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let score = similarity(query, &format!("{artist} {title}"));
            if score < 0.5 {
                return None;
            }
            Some(LrcCandidate {
                artist,
                title,
                duration: x.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
                synced,
                score,
            })
        })
        .collect()
}

/// parseLrc render.js: multi-mark, tag [] dan <> dibuang, offset ditambah.
pub fn parse_lrc_offset(text: &str, offset: f64) -> Vec<VidLine> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut marks = Vec::new();
        let bytes = raw.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'[' {
                if let Some(rel) = raw[i + 1..].find(']') {
                    let inner = &raw[i + 1..i + 1 + rel];
                    if let Some((m, s)) = inner.split_once(':') {
                        let s_norm = s.replace(':', ".");
                        if !m.is_empty()
                            && m.bytes().all(|b| b.is_ascii_digit())
                            && s_norm
                                .split_once('.')
                                .map(|(a, b)| {
                                    !a.is_empty()
                                        && a.bytes().all(|c| c.is_ascii_digit())
                                        && !b.is_empty()
                                        && b.bytes().all(|c| c.is_ascii_digit())
                                })
                                .unwrap_or_else(|| {
                                    !s_norm.is_empty() && s_norm.bytes().all(|c| c.is_ascii_digit())
                                })
                        {
                            if let (Ok(min), Ok(sec)) = (m.parse::<f64>(), s_norm.parse::<f64>()) {
                                marks.push(min * 60.0 + sec);
                            }
                        }
                    }
                    i += rel + 2;
                    continue;
                }
            }
            i += 1;
        }
        if marks.is_empty() {
            continue;
        }
        let mut words = String::new();
        let mut skip: Option<char> = None;
        for ch in raw.chars() {
            if let Some(end) = skip {
                if ch == end {
                    skip = None;
                }
                continue;
            }
            match ch {
                '[' => skip = Some(']'),
                '<' => skip = Some('>'),
                _ => words.push(ch),
            }
        }
        let words = words.trim().to_string();
        for t in marks {
            lines.push(VidLine {
                t: (t + offset).max(0.0),
                text: words.clone(),
            });
        }
    }
    lines.sort_by(|a, b| a.t.total_cmp(&b.t));
    lines
}

/// canDraw render.js: huruf langka (>0x2E7F) harus punya glyph nyata,
/// di font VidSans atau fallback CJK sistem.
fn can_draw(text: &str) -> bool {
    let mut rare: Vec<char> = Vec::new();
    for c in text.chars() {
        if c as u32 > 0x2e7f && c.is_alphabetic() && !rare.contains(&c) {
            rare.push(c);
            if rare.len() >= 6 {
                break;
            }
        }
    }
    if rare.is_empty() {
        return true;
    }
    let mut cache = GlyphCache::new(40.0);
    rare.iter().all(|c| {
        cache
            .mask(crate::fonts::VIDSANS, *c, 40.0, 2.0, None)
            .is_ok()
    })
}

/// pickLyrics render.js: pool judul sama, urut kedekatan durasi (bucket
/// 3 detik) lalu skor, ambil pertama yang bisa digambar.
pub fn pick_lyrics(
    list: &[LrcCandidate],
    chosen: Option<&LrcCandidate>,
    duration: f64,
) -> (Option<LrcCandidate>, bool) {
    if list.is_empty() {
        return (None, false);
    }
    let name = plain(&chosen.unwrap_or(&list[0]).title);
    let same: Vec<LrcCandidate> = list
        .iter()
        .filter(|x| plain(&x.title) == name)
        .cloned()
        .collect();
    let mut pool = if same.is_empty() { list.to_vec() } else { same };
    pool.sort_by(|a, b| {
        let ka = ((a.duration - duration).abs() / 3.0).round();
        let kb = ((b.duration - duration).abs() / 3.0).round();
        ka.total_cmp(&kb).then(b.score.total_cmp(&a.score))
    });
    match pool.into_iter().find(|x| can_draw(&x.synced)) {
        Some(entry) => (Some(entry), false),
        None => (None, true),
    }
}

#[derive(Debug, Clone)]
pub struct VidVideo {
    pub id: String,
    pub url: String,
    pub title: String,
    pub author: String,
    pub seconds: f64,
    pub thumbnail: Option<String>,
}

fn split_dash(text: &str) -> Vec<String> {
    // split /\s+[-–—]\s+/
    let chars: Vec<char> = text.chars().collect();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len()
                && matches!(chars[j], '-' | '–' | '—')
                && j + 1 < chars.len()
                && chars[j + 1].is_whitespace()
            {
                parts.push(chars[start..i].iter().collect());
                let mut k = j + 1;
                while k < chars.len() && chars[k].is_whitespace() {
                    k += 1;
                }
                start = k;
                i = k;
                continue;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    parts.push(chars[start..].iter().collect());
    parts
}

pub fn split_name(text: &str) -> (String, String) {
    let parts = split_dash(text);
    if parts.len() >= 2 {
        (parts[0].clone(), parts[1..].join(" - "))
    } else {
        (String::new(), text.to_string())
    }
}

pub fn parse_video_title(title: &str, author: &str) -> (String, String) {
    // buang segmen kurung yang memuat kata noise
    const NOISE: [&str; 12] = [
        "official",
        "video",
        "audio",
        "lyric",
        "lirik",
        "visualizer",
        "visualiser",
        "mv",
        "m/v",
        "hd",
        "4k",
        "color coded",
    ];
    let mut cleaned = String::new();
    let mut chars = title.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '(' | '[' | '{' | '【') {
            let close = match c {
                '(' => ')',
                '[' => ']',
                '{' => '}',
                _ => '】',
            };
            let mut seg = String::new();
            let mut closed = false;
            for n in chars.by_ref() {
                if n == close {
                    closed = true;
                    break;
                }
                seg.push(n);
            }
            let low = seg.to_lowercase();
            if NOISE.iter().any(|w| low.contains(w)) {
                continue;
            }
            cleaned.push(c);
            cleaned.push_str(&seg);
            if closed {
                cleaned.push(close);
            }
        } else {
            cleaned.push(c);
        }
    }
    if let Some(pos) = cleaned.find('|') {
        cleaned.truncate(pos);
    }
    // buang frasa noise tanpa mengubah kapitalisasi sisanya
    for phrase in [
        "official music video",
        "official video",
        "official audio",
        "lyric video",
        "lyrics",
    ] {
        loop {
            let low: String = cleaned.chars().map(|c| c.to_ascii_lowercase()).collect();
            let Some(pos) = low.find(phrase) else { break };
            cleaned.replace_range(pos..pos + phrase.len(), " ");
        }
    }
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let parts = split_dash(&cleaned);
    if parts.len() >= 2 {
        return (parts[0].clone(), parts[1..].join(" - "));
    }
    let channel = author
        .trim()
        .strip_suffix("- Topic")
        .or_else(|| author.trim().strip_suffix("VEVO"))
        .or_else(|| author.trim().strip_suffix("Official"))
        .unwrap_or(author.trim())
        .trim()
        .to_string();
    let title = if cleaned.is_empty() {
        title.to_string()
    } else {
        cleaned
    };
    (channel, title)
}

const UNWANTED: [&str; 11] = [
    "cover",
    "karaoke",
    "remix",
    "sped",
    "slowed",
    "reverb",
    "nightcore",
    "live",
    "reaction",
    "instrumental",
    "loop",
];

fn unwanted(title: &str) -> bool {
    let low = title.to_lowercase();
    if low.contains("1 hour") {
        return true;
    }
    UNWANTED.iter().any(|w| {
        low.split(|c: char| !c.is_alphanumeric())
            .any(|tok| tok == *w)
    })
}

fn relevant(list: Vec<LrcCandidate>, video: &VidVideo) -> Vec<LrcCandidate> {
    let where_ = format!("{} {}", video.title, video.author);
    let strong: Vec<LrcCandidate> = list
        .iter()
        .filter(|c| similarity(&c.title, &video.title) >= 0.75)
        .map(|c| LrcCandidate {
            score: c.score + similarity(&c.artist, &where_),
            ..c.clone()
        })
        .collect();
    if !strong.is_empty() {
        return strong;
    }
    list.into_iter()
        .filter(|c| c.score >= 0.99 && (c.duration - video.seconds).abs() <= 5.0)
        .collect()
}

fn closest_video(videos: &[VidVideo], candidates: &[LrcCandidate], query: &str) -> VidVideo {
    let first = videos[0].clone();
    if candidates.is_empty() {
        return first;
    }
    // seri: ambil yang pertama seperti sort stabil JS (max_by ambil terakhir)
    let best = candidates
        .iter()
        .reduce(|a, b| if b.score > a.score { b } else { a })
        .unwrap();
    let mut ranked: Vec<(VidVideo, f64, f64)> = videos
        .iter()
        .enumerate()
        .filter(|(_, v)| {
            similarity(&best.title, &v.title) >= 0.75 && (!unwanted(&v.title) || unwanted(query))
        })
        .map(|(i, v)| {
            let diff = candidates
                .iter()
                .filter(|c| c.score >= best.score - 0.2)
                .map(|c| (v.seconds - c.duration).abs())
                .fold(f64::INFINITY, f64::min);
            (v.clone(), diff, diff + i as f64 * 0.6)
        })
        .collect();
    ranked.sort_by(|a, b| a.2.total_cmp(&b.2));
    match ranked.into_iter().next() {
        Some((v, diff, _)) if diff <= 8.0 => v,
        _ => first,
    }
}

fn check_length(seconds: f64) -> Result<(), String> {
    if seconds > MAX_SECONDS + 5.0 {
        return Err(format!(
            "Videonya kepanjangan, maksimal {} menit",
            (MAX_SECONDS / 60.0) as i64
        ));
    }
    Ok(())
}

struct ProbeMedia {
    duration: f64,
    has_audio: bool,
    title: String,
    artist: String,
}

/// probe() render.js: parse stderr `ffmpeg -i`.
fn probe_media(ffmpeg: &Path, file: &Path) -> ProbeMedia {
    let out = std::process::Command::new(ffmpeg)
        .args([
            "-nostdin",
            "-hide_banner",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(file)
        .stdin(std::process::Stdio::null())
        .output();
    let info = out
        .map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
        .unwrap_or_default();
    let mut duration = 0.0;
    if let Some(pos) = info.find("Duration:") {
        let rest = info[pos + 9..].trim_start();
        let parts: Vec<&str> = rest.split(':').collect();
        if parts.len() >= 3 {
            let h: f64 = parts[0].trim().parse().unwrap_or(0.0);
            let m: f64 = parts[1].trim().parse().unwrap_or(0.0);
            let sec: f64 = parts[2]
                .split(|c: char| c == ',' || c.is_whitespace())
                .next()
                .unwrap_or("0")
                .parse()
                .unwrap_or(0.0);
            duration = h * 3600.0 + m * 60.0 + sec;
        }
    }
    let tag = |name: &str| -> String {
        for line in info.lines() {
            let t = line.trim_start();
            if t.len() > name.len()
                && t[..name.len()].eq_ignore_ascii_case(name)
                && t[name.len()..].trim_start().starts_with(':')
            {
                return t[name.len()..]
                    .trim_start()
                    .trim_start_matches(':')
                    .trim()
                    .to_string();
            }
        }
        String::new()
    };
    ProbeMedia {
        duration,
        has_audio: info
            .lines()
            .any(|l| l.contains("Stream #") && l.contains("Audio:")),
        title: tag("title"),
        artist: tag("artist"),
    }
}

fn yt_dlp_json(yt_dlp: &Path, args: &[String]) -> Result<Value, String> {
    let out = run_cmd(yt_dlp, args, Duration::from_secs(60), &[])?;
    serde_json::from_slice(&out).map_err(|e| format!("yt-dlp json: {e}"))
}

fn video_from_link(
    agent: &ureq::Agent,
    yt_dlp: &Path,
    link: &YoutubeLink,
) -> Result<VidVideo, String> {
    let mut args = vec!["--no-warnings".into(), "--no-playlist".into()];
    args.extend(crate::song::cookie_args());
    args.extend(["--dump-single-json".into(), link.url.clone()]);
    if let Ok(info) = yt_dlp_json(yt_dlp, &args) {
        let title = info
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !title.is_empty() {
            return Ok(VidVideo {
                id: link.id.clone(),
                url: link.url.clone(),
                title,
                author: info
                    .get("uploader")
                    .and_then(Value::as_str)
                    .or_else(|| info.get("channel").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_string(),
                seconds: info.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
                thumbnail: info
                    .get("thumbnail")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
    }
    // fallback oEmbed persis JS
    let q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("format", "json")
        .append_pair("url", &link.url)
        .finish();
    let body = http_get(
        agent,
        &format!("https://www.youtube.com/oembed?{q}"),
        None,
    )
    .ok_or("Video tidak bisa dibuka. Pastikan link-nya benar, videonya publik, dan tidak dibatasi umur")?;
    let info: Value = serde_json::from_slice(&body).map_err(|_| {
        "Video tidak bisa dibuka. Pastikan link-nya benar, videonya publik, dan tidak dibatasi umur"
            .to_string()
    })?;
    Ok(VidVideo {
        id: link.id.clone(),
        url: link.url.clone(),
        title: info
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        author: info
            .get("author_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        seconds: 0.0,
        thumbnail: None,
    })
}

fn parse_duration_str(s: &str) -> f64 {
    s.split(':').fold(0.0, |acc, p| {
        acc * 60.0 + p.trim().parse::<f64>().unwrap_or(0.0)
    })
}

fn search_videos(yt_dlp: &Path, query: &str) -> Result<Vec<VidVideo>, String> {
    let mut videos: Vec<VidVideo> = Vec::new();
    let mut args = vec!["--no-warnings".into(), "--flat-playlist".into()];
    args.extend(crate::song::cookie_args());
    args.extend(["--dump-single-json".into(), format!("ytsearch20:{query}")]);
    if let Ok(found) = yt_dlp_json(yt_dlp, &args) {
        if let Some(entries) = found.get("entries").and_then(Value::as_array) {
            for e in entries {
                let id = e.get("id").and_then(Value::as_str).unwrap_or("");
                if id.is_empty() {
                    continue;
                }
                videos.push(VidVideo {
                    id: id.to_string(),
                    url: format!("https://www.youtube.com/watch?v={id}"),
                    title: e
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    author: e
                        .get("uploader")
                        .and_then(Value::as_str)
                        .or_else(|| e.get("channel").and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string(),
                    seconds: e.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
                    thumbnail: None,
                });
            }
        }
    }
    if videos.is_empty() {
        // fallback scraper existing (pengganti yt-search JS)
        let http = oktz_plugin_api::UreqHttp::new();
        if let Ok(list) = oktz_scraper::playytmp3::youtube_search(&http, query) {
            videos = list
                .into_iter()
                .filter(|v| !v.id.is_empty())
                .map(|v| VidVideo {
                    url: format!("https://www.youtube.com/watch?v={}", v.id),
                    seconds: parse_duration_str(&v.duration),
                    thumbnail: if v.thumbnail.is_empty() {
                        None
                    } else {
                        Some(v.thumbnail)
                    },
                    id: v.id,
                    title: v.title,
                    author: v.author,
                })
                .collect();
        }
    }
    if videos.is_empty() {
        return Err("Lagu tidak ditemukan di YouTube".into());
    }
    let normal: Vec<VidVideo> = videos
        .iter()
        .filter(|v| v.seconds >= 30.0 && v.seconds <= 720.0)
        .cloned()
        .collect();
    let mut out = if normal.is_empty() { videos } else { normal };
    out.truncate(8);
    Ok(out)
}

fn thumbnail(agent: &ureq::Agent, video: &VidVideo) -> Option<Vec<u8>> {
    let urls = [
        Some(format!(
            "https://i.ytimg.com/vi/{}/maxresdefault.jpg",
            video.id
        )),
        Some(format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", video.id)),
        video.thumbnail.clone(),
    ];
    for url in urls.into_iter().flatten() {
        // thumbnail dari metadata yt-dlp/scraper: hanya host ytimg https,
        // jangan fetch URL arbitrer dari panel (SSRF).
        if !url.starts_with("https://i.ytimg.com/") {
            continue;
        }
        if let Some(data) = http_get(agent, &url, None) {
            if data.len() > 3000 && decode_image_capped(&data).is_ok() {
                return Some(data);
            }
        }
    }
    None
}

#[derive(Debug, Serialize, Deserialize)]
struct VidState {
    audio: PathBuf,
    bg: Option<PathBuf>,
    title: String,
    artist: String,
    lyrics: Vec<VidLine>,
    duration: f64,
    height: u32,
    has_lyrics: bool,
    lyrics_blocked: bool,
    lyrics_drift: f64,
}

fn state_path(dir: &Path) -> PathBuf {
    dir.join("vid-state.json")
}

/// Fase probe: render() JS sampai sebelum runWorker.
pub fn run_vid_probe(spec: &JobSpec, cfg: &PipelineConfig) -> Result<JobResult, String> {
    let dir = &spec.work_dir;
    std::fs::create_dir_all(dir).map_err(|e| format!("create work dir: {e}"))?;
    let vid = spec.vid.clone().unwrap_or_default();
    let flags = parse_flags(&spec.song);
    let input = spec.song.trim().to_string();
    let link = parse_youtube(&input);
    let query = match &link {
        Some(l) => {
            let replaced = input.replacen(&l.raw, " ", 1);
            let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
            collapsed
                .trim_matches(|c: char| {
                    c.is_whitespace() || matches!(c, '-' | '–' | '—' | '|' | ':' | '<' | '>')
                })
                .to_string()
        }
        None => flags.query.clone(),
    };
    // query sesudah flag dibuang untuk jalur link juga
    let query = parse_flags(&query).query;
    if vid.audio.is_none() && link.is_none() && other_link(&input) {
        return Err("Link itu belum didukung. Kirim link video YouTube (bukan playlist atau channel), atau ketik judul lagunya".into());
    }
    let agent = http_agent(Duration::from_secs(20));

    let candidates: Vec<LrcCandidate>;
    let chosen: Option<LrcCandidate>;
    let mut meta: (String, String); // (artist, title)
    let mut video: Option<VidVideo> = None;
    let duration: f64;
    let mut typed = false;
    let audio_path: PathBuf;

    if let Some(audio) = &vid.audio {
        let info = probe_media(&cfg.ffmpeg, audio);
        if !info.has_audio {
            return Err("File itu tidak punya audio".into());
        }
        duration = info.duration;
        // JS tidak membatasi audio user; cap 12 menit di sini demi panel.
        check_length(duration)?;
        meta = if !query.is_empty() {
            split_name(&query)
        } else {
            (info.artist.clone(), info.title.clone())
        };
        let search_q = if !query.is_empty() {
            query.clone()
        } else {
            [info.artist.as_str(), info.title.as_str()]
                .iter()
                .filter(|s| !s.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
        };
        candidates = lrc_search(&agent, &search_q)
            .into_iter()
            .filter(|c| c.score >= 0.75)
            .collect();
        chosen = candidates
            .iter()
            .reduce(|a, b| if b.score > a.score { b } else { a })
            .cloned();
        audio_path = audio.clone();
    } else {
        let videos = match &link {
            Some(l) => vec![video_from_link(&agent, &cfg.yt_dlp, l)?],
            None => search_videos(&cfg.yt_dlp, &query)?,
        };
        if link.is_some() {
            check_length(videos[0].seconds)?;
        }
        let guess = parse_video_title(&videos[0].title, &videos[0].author);
        let found = if query.is_empty() {
            Vec::new()
        } else {
            lrc_search(&agent, &query)
        };
        let mut matches = if link.is_some() {
            found.into_iter().filter(|c| c.score >= 0.75).collect()
        } else {
            relevant(found, &videos[0])
        };
        typed = link.is_some() && !query.is_empty() && (flags.no_lyrics || matches.is_empty());
        if matches.is_empty() {
            matches = relevant(
                lrc_search(
                    &agent,
                    &format!("{} {}", guess.0, guess.1).trim().to_string(),
                ),
                &videos[0],
            );
        }
        if matches.is_empty() {
            matches = relevant(lrc_search(&agent, &guess.1), &videos[0]);
        }
        let chosen_video = if link.is_some() {
            videos[0].clone()
        } else {
            closest_video(&videos, &matches, &query)
        };
        audio_path = download_audio(&cfg.yt_dlp, &chosen_video.url, dir)?;
        let probed = probe_media(&cfg.ffmpeg, &audio_path).duration;
        duration = if probed > 0.0 {
            probed
        } else {
            chosen_video.seconds
        };
        check_length(duration)?;
        meta = if link.is_some() && !query.is_empty() {
            split_name(&query)
        } else {
            parse_video_title(&chosen_video.title, &chosen_video.author)
        };
        candidates = matches;
        chosen = candidates
            .iter()
            .reduce(|a, b| if b.score > a.score { b } else { a })
            .cloned();
        video = Some(chosen_video);
    }

    let (entry, blocked) = pick_lyrics(&candidates, chosen.as_ref(), duration);
    if let Some(e) = &entry {
        if !typed && (vid.audio.is_none() || query.is_empty()) {
            meta = (e.artist.clone(), e.title.clone());
        } else if vid.audio.is_some() && meta.0.is_empty() {
            meta = (e.artist.clone(), e.title.clone());
        }
    }
    let lyrics = match &entry {
        Some(e) if !flags.no_lyrics => parse_lrc_offset(&e.synced, flags.offset),
        _ => Vec::new(),
    };
    // Cap panjang: judul/artis/baris dari lrclib atau ketikan user tidak
    // boleh membuat measure/wrap teks kuadratik per frame.
    let cap = |t: &str, n: usize| t.chars().take(n).collect::<String>();
    let title = if meta.1.is_empty() {
        "Now Playing".to_string()
    } else {
        cap(&meta.1, 200)
    };
    let artist = if !meta.0.is_empty() {
        cap(&meta.0, 200)
    } else if meta.1.is_empty() {
        cap(&vid.sender, 200)
    } else {
        String::new()
    };
    let lyrics: Vec<VidLine> = lyrics
        .into_iter()
        .map(|l| VidLine {
            t: l.t,
            text: cap(&l.text, 500),
        })
        .collect();

    let bg_path = if let Some(bg) = &vid.background {
        // validasi awal: bg bukan gambar gagal di probe, bukan sesudah render
        let bytes = std::fs::read(bg).map_err(|e| format!("Background gagal diunduh: {e}"))?;
        decode_image_capped(&bytes)
            .map_err(|e| format!("Background bukan gambar yang valid: {e}"))?;
        Some(bg.clone())
    } else if let Some(v) = &video {
        match thumbnail(&agent, v) {
            Some(data) => {
                let p = dir.join("bg.img");
                std::fs::write(&p, data).map_err(|e| format!("tulis background: {e}"))?;
                Some(p)
            }
            None => None,
        }
    } else {
        None
    };

    let height = spec.height;
    let state = VidState {
        audio: audio_path,
        bg: bg_path,
        title: title.clone(),
        artist: artist.clone(),
        has_lyrics: !lyrics.is_empty(),
        lyrics,
        duration,
        height,
        lyrics_blocked: blocked,
        lyrics_drift: match &entry {
            Some(e) if !flags.no_lyrics => (e.duration - duration).abs(),
            _ => 0.0,
        },
    };
    std::fs::write(
        state_path(dir),
        serde_json::to_vec(&state).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("tulis state: {e}"))?;
    let res = JobResult {
        output: None,
        title,
        artist,
        duration,
        height,
        has_lyrics: state.has_lyrics,
        lyrics_blocked: blocked,
        lyrics_drift: state.lyrics_drift,
        ..Default::default()
    };
    write_result(dir, &res)?;
    Ok(res)
}

/// Fase render: runWorker JS dari state probe.
pub fn run_vid_render(spec: &JobSpec, cfg: &PipelineConfig) -> Result<JobResult, String> {
    let dir = &spec.work_dir;
    let raw = std::fs::read(state_path(dir))
        .map_err(|e| format!("state lirikvid hilang, ulangi perintahnya: {e}"))?;
    let state: VidState =
        serde_json::from_slice(&raw).map_err(|e| format!("state lirikvid rusak: {e}"))?;
    let out = dir.join("video.mp4");
    let progress_path = dir.join("progress.txt");
    let mut last_pct = -1i64;
    let info = render_vid(
        &cfg.ffmpeg,
        &state.audio,
        state.bg.as_deref(),
        &out,
        spec.width,
        spec.height,
        &state.title,
        &state.artist,
        &state.lyrics,
        &mut |p| {
            let pct = (p * 100.0).floor() as i64;
            if pct != last_pct {
                last_pct = pct;
                let _ = std::fs::write(&progress_path, pct.to_string());
            }
        },
    )?;
    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        return Err("output kosong".into());
    }
    let res = JobResult {
        output: Some(out),
        title: state.title,
        artist: state.artist,
        duration: info.duration,
        height: state.height,
        has_lyrics: state.has_lyrics,
        lyrics_blocked: state.lyrics_blocked,
        lyrics_drift: state.lyrics_drift,
        size,
        ..Default::default()
    };
    write_result(dir, &res)?;
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_like_js() {
        let f = parse_flags("Nadin Amizah - Bertaut --1080");
        assert!(f.hd && f.query == "Nadin Amizah - Bertaut", "{f:?}");
        let f = parse_flags("lagu -hd --nolirik --offset=2");
        assert!(
            f.hd && f.no_lyrics && f.offset == 2.0 && f.query == "lagu",
            "{f:?}"
        );
        let f = parse_flags("lagu offset=-1,5");
        assert_eq!(f.offset, -1.5);
        assert_eq!(f.query, "lagu");
        assert_eq!(parse_flags("lagu --offset=99999").offset, 120.0);
        assert_eq!(
            parse_flags("lagu --offset=999999999999999999999999999").offset,
            120.0
        );
        let f = parse_flags("lagu —1080p -nolyrics");
        assert!(f.hd && f.no_lyrics && f.query == "lagu", "{f:?}");
        // bukan flag: menempel kata / di tengah judul tanpa spasi sesudah
        let f = parse_flags("band --1080x lagu");
        assert!(!f.hd, "{f:?}");
        let f = parse_flags("offset lagu");
        assert_eq!(f.offset, 0.0);
        assert_eq!(f.query, "offset lagu");
    }

    #[test]
    fn youtube_link_variants() {
        let l = parse_youtube("cek https://youtu.be/KODEVIDEO12?si=x ya").unwrap();
        assert_eq!(l.id, "KODEVIDEO12");
        assert_eq!(l.url, "https://www.youtube.com/watch?v=KODEVIDEO12");
        assert!(l.raw.starts_with("https://youtu.be/"));
        let l = parse_youtube("youtube.com/watch?v=KODEVIDEO12&t=3").unwrap();
        assert_eq!(l.id, "KODEVIDEO12");
        let l = parse_youtube("https://www.youtube.com/shorts/KODEVIDEO12").unwrap();
        assert_eq!(l.id, "KODEVIDEO12");
        let l = parse_youtube("https://music.youtube.com/watch?list=x&v=KODEVIDEO12").unwrap();
        assert_eq!(l.id, "KODEVIDEO12");
        assert!(parse_youtube("https://example.com/watch?v=KODEVIDEO12").is_none());
        assert!(parse_youtube("judul lagu biasa").is_none());
        // Unicode yang berubah panjang saat lowercase tidak boleh
        // menggeser indeks ID / panic char-boundary.
        let l = parse_youtube("İK https://youtu.be/KODEVIDEO12").unwrap();
        assert_eq!(l.id, "KODEVIDEO12");
        assert!(parse_youtube("https://youtu.be/pendek").is_none());
    }

    #[test]
    fn lrc_offset_and_multi_mark() {
        let lines = parse_lrc_offset(
            "[00:02.50][00:01.00]Hello <b>x</b>\n[ar:Artist]\n[00:03:00]World\n[00:04.00]",
            1.5,
        );
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert_eq!(lines[0].text, "Hello x");
        assert!((lines[0].t - 2.5).abs() < 1e-9);
        assert!((lines[2].t - 4.5).abs() < 1e-9);
        assert_eq!(lines[3].text, "");
        let neg = parse_lrc_offset("[00:01.00]a", -5.0);
        assert_eq!(neg[0].t, 0.0);
    }

    #[test]
    fn similarity_and_pick() {
        assert_eq!(similarity("Nadin Bertaut", "nadin amizah bertaut"), 1.0);
        assert!(similarity("xyz", "abc") == 0.0);
        assert_eq!(plain("Beyoncé — Déjà Vu!"), "beyonce deja vu");
        let cand = |title: &str, dur: f64, score: f64| LrcCandidate {
            artist: "A".into(),
            title: title.into(),
            duration: dur,
            synced: "[00:01.00]halo".into(),
            score,
        };
        let list = vec![cand("Lagu", 300.0, 0.9), cand("Lagu", 201.0, 0.6)];
        let (entry, blocked) = pick_lyrics(&list, Some(&list[0]), 200.0);
        assert!(!blocked);
        assert_eq!(entry.unwrap().duration, 201.0);
        let (none, blocked) = pick_lyrics(&[], None, 200.0);
        assert!(none.is_none() && !blocked);
    }

    #[test]
    fn title_and_name_split() {
        assert_eq!(
            split_name("Nadin Amizah - Bertaut"),
            ("Nadin Amizah".into(), "Bertaut".into())
        );
        assert_eq!(split_name("Bertaut"), ("".into(), "Bertaut".into()));
        let (artist, title) =
            parse_video_title("Nadin Amizah - Bertaut (Official Music Video)", "Nadin");
        assert_eq!(
            (artist.as_str(), title.as_str()),
            ("Nadin Amizah", "Bertaut")
        );
        assert!(unwanted("Lagu (Karaoke Version)"));
        assert!(!unwanted("Lagu Biasa"));
    }
}
