use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::exec::run_cmd;
use crate::input::{LrcLine, parse_lrc};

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

pub fn resolve_song(
    agent: &ureq::Agent,
    yt_dlp: &Path,
    song: &str,
) -> Result<ResolvedSong, String> {
    if is_youtube(song) {
        let mut args = vec!["--no-warnings".into(), "--no-playlist".into()];
        args.extend(cookie_args());
        args.extend(["--dump-single-json".into(), song.into()]);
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
        let lyr = search_lyrics(agent, &clean, dur);
        return Ok(ResolvedSong {
            url: song.to_string(),
            title,
            lyr,
        });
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
    let out = run_cmd(yt_dlp, &args, Duration::from_secs(60), &[])?;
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
            Err(e) => last_err = e,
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
        std::thread::sleep(Duration::from_millis(1200 * (a as u64 + 1)));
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
    fn share_score_works() {
        assert_eq!(share("hello world", "hello world x"), 1.0);
        assert!(share("", "x") == 0.0);
    }
}
