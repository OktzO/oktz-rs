use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::exec::run_cmd;
use crate::input::{LrcLine, parse_lrc};
use oktz_plugin_api::{HttpCall, HttpGet, UreqHttp};
use oktz_scraper::playytmp3::{savetube_download, youtube_search};

const UA_AUDIO: &str =
    "Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36 Chrome/130 Mobile Safari/537.36";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Lyrics {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub lines: Vec<LrcLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedSong {
    pub url: String,
    pub title: String,
    pub lyr: Option<Lyrics>,
}

static TLS: Once = Once::new();

pub fn http_agent(timeout: Duration) -> ureq::Agent {
    TLS.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    let cfg = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .max_redirects(5)
        .max_redirects_will_error(true)
        .proxy(None)
        .build();
    ureq::Agent::new_with_config(cfg)
}

fn http_get_text(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let mut res = agent
        .get(url)
        .call()
        .map_err(|e| format!("http {url}: {e}"))?;
    let status = res.status().as_u16();
    let body = res.body_mut();
    let text = body
        .read_to_string()
        .map_err(|e| format!("baca respon: {e}"))?;
    if status >= 400 {
        return Err(format!("http {url}: status {status}"));
    }
    Ok(text)
}

pub fn norm(s: &str) -> String {
    let s = s.to_lowercase();
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_alphabetic() || ch.is_numeric() || ch == ' ' {
            out.push(ch);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn share(a: &str, b: &str) -> f64 {
    let na = norm(a);
    let words: Vec<&str> = na.split_whitespace().filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return 0.0;
    }
    let hay = norm(b);
    words.iter().filter(|w| hay.contains(**w)).count() as f64 / words.len() as f64
}

#[derive(Debug, Deserialize)]
struct LrclibItem {
    #[serde(rename = "trackName", default)]
    track_name: String,
    #[serde(rename = "artistName", default)]
    artist_name: String,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(rename = "syncedLyrics", default)]
    synced_lyrics: Option<String>,
    #[serde(default)]
    instrumental: bool,
}

pub fn search_lyrics(agent: &ureq::Agent, query: &str, duration: Option<f64>) -> Option<Lyrics> {
    let q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", query)
        .finish();
    let url = format!("https://lrclib.net/api/search?{q}");
    let text = http_get_text(agent, &url).ok()?;
    let arr: Vec<LrclibItem> = serde_json::from_str(&text).ok()?;
    let mut scored: Vec<(f64, LrclibItem)> = arr
        .into_iter()
        .filter(|x| x.synced_lyrics.is_some() && !x.instrumental)
        .map(|x| {
            let hay = format!("{} {}", x.track_name, x.artist_name);
            let m = share(query, &hay).max(share(&x.track_name, query));
            let diff = duration
                .zip(x.duration)
                .map(|(a, b)| (a - b).abs())
                .unwrap_or(0.0);
            (m * 10.0 - diff.min(60.0) / 10.0, x)
        })
        .filter(|(score, x)| {
            share(query, &format!("{} {}", x.track_name, x.artist_name))
                .max(share(&x.track_name, query))
                >= 0.5
                && score.is_finite()
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let x = scored.into_iter().next()?.1;
    let lines = parse_lrc(x.synced_lyrics.as_deref().unwrap_or(""));
    Some(Lyrics {
        title: x.track_name,
        artist: x.artist_name,
        duration: x.duration,
        lines,
    })
}

pub fn clean_title(title: &str) -> String {
    let mut out = String::new();
    let mut skip_bracket = false;
    for ch in title.chars() {
        match ch {
            '(' | '[' | '【' | '「' => skip_bracket = true,
            ')' | ']' | '】' | '」' => {
                skip_bracket = false;
                out.push(' ');
            }
            _ if skip_bracket => {}
            '|' | '-' | '–' | '—' | '_' => out.push(' '),
            _ => out.push(ch),
        }
    }
    let low = out.to_lowercase();
    let mut res = String::new();
    for w in low.split_whitespace() {
        if matches!(
            w,
            "official" | "music" | "video" | "lyric" | "lyrics" | "audio" | "mv" | "m/v"
        ) {
            continue;
        }
        if !res.is_empty() {
            res.push(' ');
        }
        res.push_str(w);
    }
    res.trim().to_string()
}

pub fn is_youtube(s: &str) -> bool {
    let s = s.to_lowercase();
    s.starts_with("https://www.youtube.com/")
        || s.starts_with("https://youtube.com/")
        || s.starts_with("https://youtu.be/")
        || s.starts_with("https://m.youtube.com/")
        || s.starts_with("https://music.youtube.com/")
        || s.starts_with("http://www.youtube.com/")
        || s.starts_with("http://youtu.be/")
}

fn cookie_args() -> Vec<String> {
    if let Ok(c) = std::env::var("YTDLP_COOKIES") {
        if Path::new(&c).is_file() {
            return vec!["--cookies".into(), c];
        }
    }
    Vec::new()
}

fn is_video_id(s: &str) -> bool {
    s.len() == 11
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn youtube_id(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host == "youtu.be" {
        let id = parsed.path_segments()?.find(|s| !s.is_empty())?;
        return is_video_id(id).then(|| id.to_string());
    }
    if host == "youtube.com" || host.ends_with(".youtube.com") {
        if let Some(v) = parsed
            .query_pairs()
            .find(|(k, _)| k == "v")
            .map(|(_, v)| v.to_string())
            .filter(|v| is_video_id(v))
        {
            return Some(v);
        }
        let segs: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
        for pair in segs.windows(2) {
            if matches!(pair[0], "shorts" | "live" | "embed" | "v") && is_video_id(pair[1]) {
                return Some(pair[1].to_string());
            }
        }
    }
    None
}

fn canonical_youtube(url: &str) -> String {
    youtube_id(url)
        .map(|id| format!("https://www.youtube.com/watch?v={id}"))
        .unwrap_or_else(|| url.trim().to_string())
}

fn youtube_oembed(agent: &ureq::Agent, canonical: &str) -> Result<(String, String), String> {
    let q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("url", canonical)
        .append_pair("format", "json")
        .finish();
    let text = http_get_text(agent, &format!("https://www.youtube.com/oembed?{q}"))?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("oembed json: {e}"))?;
    let title = v
        .get("title")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if title.is_empty() {
        return Err("oembed tanpa judul".into());
    }
    let author = v
        .get("author_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Ok((title, author))
}

fn audio_magic(data: &[u8]) -> bool {
    data.starts_with(b"ID3")
        || data.starts_with(b"OggS")
        || data.get(4..8) == Some(b"ftyp")
        || (data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE"))
        || data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
        || (data.len() >= 2 && data[0] == 0xff && data[1] & 0xe0 == 0xe0)
}

fn is_bot_check(err: &str) -> bool {
    let low = err.to_lowercase();
    low.contains("confirm you") && low.contains("bot")
}

fn download_audio_savetube(url: &str, dir: &Path) -> Result<PathBuf, String> {
    let http = UreqHttp::new();
    let info = savetube_download(&http, url, "128").map_err(|e| e.message)?;
    let dl = info
        .get("downloadUrl")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|u| u.starts_with("http"))
        .ok_or("URL audio SaveTube kosong")?
        .to_string();
    let res = http
        .call(
            &HttpCall::get(&dl)
                .header("user-agent", UA_AUDIO)
                .header("range", "bytes=0-")
                .with_timeout(180_000),
        )
        .map_err(|e| e.message)?;
    let data = res.body.bytes();
    if !audio_magic(data) {
        return Err("respons SaveTube bukan audio".into());
    }
    let path = dir.join("audio-fallback.mp3");
    std::fs::write(&path, data).map_err(|e| format!("tulis audio fallback: {e}"))?;
    Ok(path)
}

fn resolve_youtube_meta(
    yt_dlp: &Path,
    canonical: &str,
) -> Result<(String, String, Option<f64>), String> {
    let mut args = vec!["--no-warnings".into(), "--no-playlist".into()];
    args.extend(cookie_args());
    args.extend(["--dump-single-json".into(), canonical.into()]);
    let out = run_cmd(yt_dlp, &args, Duration::from_secs(60), &[])?;
    let info: serde_json::Value =
        serde_json::from_slice(&out).map_err(|e| format!("yt-dlp json: {e}"))?;
    let title = info
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let clean = if let (Some(t), Some(a)) = (
        info.get("track").and_then(|v| v.as_str()),
        info.get("artist").and_then(|v| v.as_str()),
    ) {
        clean_title(&format!("{t} {a}"))
    } else {
        clean_title(&title)
    };
    let dur = info.get("duration").and_then(|v| v.as_f64());
    Ok((title, clean, dur))
}

pub fn resolve_song(
    agent: &ureq::Agent,
    yt_dlp: &Path,
    song: &str,
) -> Result<ResolvedSong, String> {
    if is_youtube(song) {
        let canonical = canonical_youtube(song);
        match resolve_youtube_meta(yt_dlp, &canonical) {
            Ok((title, clean, dur)) => {
                let lyr = search_lyrics(agent, &clean, dur);
                return Ok(ResolvedSong {
                    url: canonical,
                    title,
                    lyr,
                });
            }
            Err(yt_err) => {
                let Ok((title, author)) = youtube_oembed(agent, &canonical) else {
                    return Err(yt_err);
                };
                let clean = clean_title(&format!("{title} {author}"));
                let lyr = search_lyrics(agent, &clean, None);
                return Ok(ResolvedSong {
                    url: canonical,
                    title,
                    lyr,
                });
            }
        }
    }
    let lyr = search_lyrics(agent, song, None);
    let q = if let Some(l) = &lyr {
        format!("{} {} audio", l.artist, l.title)
    } else {
        format!("{song} audio")
    };
    let mut args = vec!["--no-warnings".into()];
    args.extend(cookie_args());
    args.extend([
        "--flat-playlist".into(),
        "--dump-single-json".into(),
        format!("ytsearch6:{q}"),
    ]);
    let out = match run_cmd(yt_dlp, &args, Duration::from_secs(60), &[]) {
        Ok(out) => out,
        Err(_) => {
            let http = UreqHttp::new();
            if let Ok(list) = youtube_search(&http, &q)
                && let Some(v) = list.first()
            {
                let clean = clean_title(&format!("{} {}", v.title, v.author));
                let lyr = lyr.or_else(|| search_lyrics(agent, &clean, None));
                return Ok(ResolvedSong {
                    url: canonical_youtube(&v.url),
                    title: if v.title.is_empty() {
                        song.to_string()
                    } else {
                        v.title.clone()
                    },
                    lyr,
                });
            }
            return Err("yt-dlp gagal mencari lagu di YouTube".into());
        }
    };
    let found: serde_json::Value =
        serde_json::from_slice(&out).map_err(|e| format!("yt-dlp json: {e}"))?;
    let bad = [
        "live",
        "cover",
        "remix",
        "karaoke",
        "sped up",
        "slowed",
        "reverb",
        "nightcore",
        "instrumental",
    ];
    let entries = found
        .get("entries")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let best = entries
        .into_iter()
        .filter(|e| {
            e.get("id")
                .and_then(|v| v.as_str())
                .map(|s| !s.is_empty())
                .unwrap_or(false)
                && e.get("duration")
                    .and_then(|v| v.as_f64())
                    .map(|d| d > 0.0 && d < 900.0)
                    .unwrap_or(false)
        })
        .min_by(|a, b| {
            let cost = |e: &serde_json::Value| {
                let title = e
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_lowercase();
                let mut c = if let (Some(l), Some(d)) =
                    (&lyr, e.get("duration").and_then(|v| v.as_f64()))
                {
                    l.duration.map(|ld| (ld - d).abs()).unwrap_or(0.0)
                } else {
                    0.0
                };
                if !bad.iter().any(|b| song.to_lowercase().contains(b))
                    && bad.iter().any(|b| title.contains(b))
                {
                    c += 30.0;
                }
                c
            };
            cost(a).total_cmp(&cost(b))
        });
    let Some(best) = best else {
        return Err("Lagu tidak ditemukan di YouTube".into());
    };
    let id = best.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let title = lyr
        .as_ref()
        .map(|l| format!("{} - {}", l.title, l.artist))
        .unwrap_or_else(|| {
            best.get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        });
    Ok(ResolvedSong {
        url: format!("https://www.youtube.com/watch?v={id}"),
        title,
        lyr,
    })
}

pub fn download_audio(yt_dlp: &Path, url: &str, dir: &Path) -> Result<PathBuf, String> {
    let clients = [
        None,
        None,
        Some("web_safari"),
        Some("mweb"),
        Some("tv_simply"),
    ];
    let mut last_err = String::new();
    for (a, client) in clients.iter().enumerate() {
        let mut args: Vec<String> = vec![
            "-f".into(),
            "bestaudio[ext=m4a]/bestaudio/best".into(),
            "--no-playlist".into(),
            "--no-warnings".into(),
            "--max-filesize".into(),
            "60M".into(),
        ];
        args.extend(cookie_args());
        if let Some(cl) = client {
            args.push("--extractor-args".into());
            args.push(format!("youtube:player_client={cl}"));
        }
        args.push("-o".into());
        args.push(
            dir.join(format!("audio{a}.%(ext)s"))
                .to_string_lossy()
                .into_owned(),
        );
        args.push(url.into());
        let mut detected_bot = false;
        match run_cmd(yt_dlp, &args, Duration::from_secs(180), &[]) {
            Ok(_) => {
                if let Ok(rd) = std::fs::read_dir(dir) {
                    for e in rd.flatten() {
                        let n = e.file_name().to_string_lossy().to_string();
                        if n.starts_with(&format!("audio{a}.")) && !n.ends_with(".part") {
                            return Ok(e.path());
                        }
                    }
                }
                last_err = "Audio gagal diunduh".into();
            }
            Err(e) => {
                detected_bot = is_bot_check(&e);
                last_err = e;
            }
        }
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                if e.file_name()
                    .to_string_lossy()
                    .starts_with(&format!("audio{a}."))
                {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        if detected_bot {
            break;
        }
        std::thread::sleep(Duration::from_millis(1200 * (a as u64 + 1)));
    }
    if let Ok(path) = download_audio_savetube(url, dir) {
        return Ok(path);
    }
    Err(if last_err.is_empty() {
        "Audio gagal diunduh".into()
    } else {
        last_err
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clean_title_strips_noise() {
        assert_eq!(
            clean_title("Song (Official Music Video) | Artist"),
            "song artist"
        );
        assert!(is_youtube("https://youtu.be/abc"));
        assert!(!is_youtube("https://example.com"));
    }
    #[test]
    fn youtube_urls_canonicalize() {
        assert_eq!(
            canonical_youtube("https://youtu.be/pjhOjHDX0A8?si=x"),
            "https://www.youtube.com/watch?v=pjhOjHDX0A8"
        );
        assert_eq!(
            canonical_youtube("https://www.youtube.com/shorts/pjhOjHDX0A8"),
            "https://www.youtube.com/watch?v=pjhOjHDX0A8"
        );
        assert_eq!(
            canonical_youtube("https://music.youtube.com/watch?v=pjhOjHDX0A8"),
            "https://www.youtube.com/watch?v=pjhOjHDX0A8"
        );
    }

    #[test]
    fn bot_check_and_audio_magic_detected() {
        assert!(is_bot_check(
            "ERROR: [youtube] x: Sign in to confirm you’re not a bot."
        ));
        assert!(!is_bot_check("ERROR: video unavailable"));
        assert!(audio_magic(b"ID3\x04\0\0"));
        assert!(audio_magic(b"\0\0\0\x18ftypM4A "));
        assert!(!audio_magic(b"<html>not audio</html>"));
    }

    #[test]
    fn share_score_works() {
        assert_eq!(share("hello world", "hello world x"), 1.0);
        assert!(share("", "x") == 0.0);
    }
}
