#[derive(Debug, Clone, PartialEq)]
pub struct ParsedInput {
    pub song: String,
    pub theme: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LrcLine {
    pub time: f64,
    pub text: String,
}

pub const MAX_PART: f64 = 60.0;

pub fn parse_time(s: &str) -> f64 {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return f64::NAN;
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.is_empty() || parts.len() > 3 || parts.iter().any(|p| p.is_empty()) {
        return f64::NAN;
    }
    for (idx, part) in parts.iter().enumerate() {
        let Ok(n) = part.parse::<f64>() else {
            return f64::NAN;
        };
        if !n.is_finite() || n < 0.0 {
            return f64::NAN;
        }
        if idx + 1 < parts.len() && part.contains('.') {
            return f64::NAN;
        }
    }
    let mut total = 0.0;
    for part in parts {
        let n = part.parse::<f64>().unwrap_or(f64::NAN);
        total = total * 60.0 + n;
    }
    total
}

fn parse_range(range: &str, example: &str, max_msg: &str) -> Result<(f64, f64), String> {
    let lower = range.to_ascii_lowercase();
    let mut split_at: Option<(usize, usize)> = None;
    for (pat, len) in [
        ("sampai", 6usize),
        ("s/d", 3),
        ("-", 1),
        ("–", "–".len()),
        ("—", "—".len()),
    ] {
        if let Some(idx) = lower.find(pat) {
            if split_at.map(|(i, _)| idx < i).unwrap_or(true) {
                split_at = Some((idx, len));
            }
        }
    }
    let (a, b) = match split_at {
        Some((i, len)) => (&range[..i], Some(&range[i + len..])),
        None => (range, None),
    };
    let start = parse_time(a);
    let end = match b.map(str::trim).filter(|s| !s.is_empty()) {
        Some(b) => parse_time(b),
        None => start + MAX_PART,
    };
    if !(end > start) || !start.is_finite() || !end.is_finite() || start < 0.0 || end < 0.0 {
        return Err(format!("Format waktu salah, contoh: {example}"));
    }
    if end - start > MAX_PART {
        return Err(max_msg.to_string());
    }
    Ok((start, end))
}

pub fn parse_input(text: &str) -> Result<Option<ParsedInput>, String> {
    let parts: Vec<&str> = text.split('|').map(str::trim).collect();
    let song = parts.first().copied().unwrap_or("").to_string();
    let theme = parts.get(1).copied().unwrap_or("").to_string();
    if song.is_empty() || theme.is_empty() {
        return Ok(None);
    }
    let range = parts.get(2).copied().unwrap_or("00:00-01:00");
    let (start, end) = parse_range(range, "00:40-01:20", "Maksimal 60 detik")?;
    Ok(Some(ParsedInput {
        song,
        theme,
        start,
        end,
    }))
}

/// Input lyrictk JS: `<judul / link YouTube> | <00:05-01:05>` tanpa tema,
/// rentang bawaan 00:00-01:00, pesan error persis plugin JS-nya.
pub fn parse_input_tk(text: &str) -> Result<Option<ParsedInput>, String> {
    let parts: Vec<&str> = text.split('|').map(str::trim).collect();
    let song = parts.first().copied().unwrap_or("").to_string();
    if song.is_empty() {
        return Ok(None);
    }
    let range = parts
        .get(1)
        .copied()
        .filter(|r| !r.is_empty())
        .unwrap_or("00:00-01:00");
    let (start, end) = parse_range(range, "00:05-01:05", "Maksimal 1 menit")?;
    Ok(Some(ParsedInput {
        song,
        theme: String::new(),
        start,
        end,
    }))
}

pub fn parse_lrc(text: &str) -> Vec<LrcLine> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let mut stamps = Vec::new();
        let mut i = 0;
        let bytes = raw.as_bytes();
        while i < bytes.len() {
            if bytes[i] == b'[' {
                if let Some(rel) = raw[i + 1..].find(']') {
                    let end_idx = i + 1 + rel;
                    let inner = &raw[i + 1..end_idx];
                    if let Some((m, s)) = inner.split_once(':') {
                        if !m.is_empty() && m.chars().all(|c| c.is_ascii_digit()) {
                            if let Ok(sec) = s.parse::<f64>() {
                                if let Ok(min) = m.parse::<f64>() {
                                    stamps.push(min * 60.0 + sec);
                                }
                            }
                        }
                    }
                    i = end_idx + 1;
                    continue;
                }
            }
            i += 1;
        }
        let mut lyric = String::new();
        let mut skip_until: Option<char> = None;
        for ch in raw.chars() {
            if let Some(end) = skip_until {
                if ch == end {
                    skip_until = None;
                }
                continue;
            }
            match ch {
                '[' => skip_until = Some(']'),
                '<' => skip_until = Some('>'),
                _ => lyric.push(ch),
            }
        }
        let lyric = lyric.split_whitespace().collect::<Vec<_>>().join(" ");
        if lyric.is_empty() {
            continue;
        }
        for time in stamps {
            out.push(LrcLine {
                time,
                text: lyric.clone(),
            });
        }
    }
    out.sort_by(|a, b| a.time.total_cmp(&b.time));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_range() {
        let p = parse_input("song | theme | 00:40-01:20").unwrap().unwrap();
        assert_eq!(p.song, "song");
        assert_eq!(p.theme, "theme");
        assert!((p.start - 40.0).abs() < 1e-9);
        assert!((p.end - 80.0).abs() < 1e-9);
    }

    #[test]
    fn missing_theme_is_none() {
        assert!(parse_input("song").unwrap().is_none());
        assert!(parse_input(" | ").unwrap().is_none());
    }

    #[test]
    fn rejects_bad_range_and_over_60s() {
        assert!(
            parse_input("a | b | 00:10-00:05")
                .unwrap_err()
                .contains("Format waktu salah")
        );
        assert!(
            parse_input("a | b | 00:00-01:01")
                .unwrap_err()
                .contains("Maksimal 60 detik")
        );
    }

    #[test]
    fn parses_time_variants() {
        assert!((parse_time("1:02.5") - 62.5).abs() < 1e-9);
        assert!((parse_time("1:02:03") - 3723.0).abs() < 1e-9);
        assert!(parse_time("x").is_nan());
        assert!(parse_time("-1:00").is_nan());
        assert!(parse_time("1:2:3:4").is_nan());
        assert!(parse_time("").is_nan());
        assert!(parse_input("a | b | -00:01-00:05").is_err());
    }

    #[test]
    fn parses_tk_input_like_js() {
        let p = parse_input_tk("judul - artis | 00:05-01:05")
            .unwrap()
            .unwrap();
        assert_eq!(p.song, "judul - artis");
        assert_eq!(p.theme, "");
        assert!((p.start - 5.0).abs() < 1e-9 && (p.end - 65.0).abs() < 1e-9);
        let d = parse_input_tk("judul").unwrap().unwrap();
        assert!((d.start - 0.0).abs() < 1e-9 && (d.end - 60.0).abs() < 1e-9);
        assert!(parse_input_tk("").unwrap().is_none());
        assert!(parse_input_tk(" | 00:05-01:05").unwrap().is_none());
        assert_eq!(
            parse_input_tk("a | 01:05-00:05").unwrap_err(),
            "Format waktu salah, contoh: 00:05-01:05"
        );
        assert_eq!(
            parse_input_tk("a | 00:00-01:01").unwrap_err(),
            "Maksimal 1 menit"
        );
        let s = parse_input_tk("a | 00:05 sampai 00:35").unwrap().unwrap();
        assert!((s.end - 35.0).abs() < 1e-9);
    }

    #[test]
    fn parses_multi_stamp_lrc_sorted() {
        let lrc = parse_lrc("[00:02.50][00:01.00]Hello <b>x</b>\n[ar:Artist]\n\n[00:03.00]World");
        assert_eq!(lrc.len(), 3);
        assert_eq!(lrc[0].text, "Hello x");
        assert!((lrc[0].time - 1.0).abs() < 1e-9);
        assert!((lrc[1].time - 2.5).abs() < 1e-9);
        assert_eq!(lrc[2].text, "World");
    }

    #[test]
    fn malformed_lrc_ignored() {
        let lrc = parse_lrc("[ar:Artist]\n[xx:yy]bad\n[]\n[00:01.00]");
        assert!(lrc.is_empty());
    }
}
