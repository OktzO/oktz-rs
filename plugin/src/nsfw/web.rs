use oktz_plugin_api::{HttpCall, HttpGet, HttpResponse};
use regex::Regex;

pub(crate) const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub(crate) struct TsReader {
    pub images: Vec<String>,
    pub next: Option<String>,
    pub prev: Option<String>,
}

pub(crate) fn rapikan(teks: &str) -> String {
    let re = Regex::new(r"\s+").expect("regex spasi valid");
    re.replace_all(teks, " ").trim().to_string()
}

pub(crate) fn decode_teks(html: &str) -> String {
    let re = Regex::new(r"<[^>]+>").expect("regex tag valid");
    let polos = re.replace_all(html, " ");
    rapikan(&oktz_scraper::common::decode_entitas(&polos))
}

/// Semua URL http/https di teks bebas, skema dinormalkan huruf kecil
/// supaya caller yang `strip_prefix("https://")` tetap jalan untuk input
/// `HTTPS://...`. Karakter penutup markdown/kalimat di ujung dibuang.
pub(crate) fn ambil_semua_url(teks: &str) -> Vec<String> {
    let re = Regex::new(r#"(?i)https?://[^\s<>"'`]+"#).expect("regex url valid");
    re.find_iter(teks)
        .filter_map(|m| {
            let url = m
                .as_str()
                .trim_end_matches([')', ']', '}', '>', '.', ',', ';', '!', '?', '*']);
            let (skema, sisa) = url.split_once("://")?;
            (!sisa.is_empty()).then(|| format!("{}://{sisa}", skema.to_ascii_lowercase()))
        })
        .collect()
}

pub(crate) fn ambil_url(teks: &str) -> Option<String> {
    ambil_semua_url(teks).into_iter().next()
}

fn origin_dari(base: &str) -> Option<String> {
    let sisa = base
        .strip_prefix("https://")
        .or_else(|| base.strip_prefix("http://"))?;
    let scheme = if base.starts_with("https://") {
        "https://"
    } else {
        "http://"
    };
    let host = sisa.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| format!("{scheme}{host}"))
}

pub(crate) fn absolut(base: &str, src: &str) -> Option<String> {
    let s = src.trim().replace('\\', "").replace("&amp;", "&");
    if s.is_empty() || s.starts_with("data:") {
        return None;
    }
    if s.starts_with("https://") || s.starts_with("http://") {
        return Some(s);
    }
    if s.starts_with("//") {
        return Some(format!("https:{s}"));
    }
    let origin = origin_dari(base)?;
    if s.starts_with('/') {
        return Some(format!("{origin}{s}"));
    }
    let dir = base.split(['?', '#']).next().unwrap_or(base);
    let dir = if dir.ends_with('/') {
        dir.to_string()
    } else {
        match dir.rfind('/') {
            Some(i) if i > origin.len() => dir[..=i].to_string(),
            _ => format!("{origin}/"),
        }
    };
    Some(format!("{dir}{s}"))
}

pub(crate) fn persen_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(a), Some(c)) = (hex_nilai(b[i + 1]), hex_nilai(b[i + 2]))
        {
            out.push(a * 16 + c);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nilai(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn ambil_balanced(s: &str, start: usize, buka: u8, tutup: u8) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0i32;
    let mut dalam_string = false;
    let mut escape = false;
    for (i, &c) in b.iter().enumerate().skip(start) {
        if dalam_string {
            if escape {
                escape = false;
            } else if c == b'\\' {
                escape = true;
            } else if c == b'"' {
                dalam_string = false;
            }
            continue;
        }
        if c == b'"' {
            dalam_string = true;
        } else if c == buka {
            depth += 1;
        } else if c == tutup {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

pub(crate) fn ekstrak_ts_reader(html: &str) -> Option<TsReader> {
    let pos = html.find("ts_reader.run")?;
    let buka = html[pos..].find('{')? + pos;
    let tutup = ambil_balanced(html, buka, b'{', b'}')?;
    let raw = html[buka..=tutup].replace("\\/", "/");
    let re_trailing = Regex::new(r",\s*([}\]])").expect("regex trailing comma valid");
    let bersih = re_trailing.replace_all(&raw, "$1");
    let value: serde_json::Value = serde_json::from_str(&bersih).ok()?;

    let sources = value.get("sources")?.as_array()?;
    let default_source = value.get("defaultSource").and_then(|v| v.as_str());
    let pilih = default_source
        .and_then(|d| {
            sources
                .iter()
                .find(|s| s.get("source").and_then(|v| v.as_str()) == Some(d))
        })
        .or_else(|| {
            sources.iter().find(|s| {
                s.get("source")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.to_ascii_lowercase().contains("server 1"))
            })
        })
        .or_else(|| sources.first())?;
    let images = pilih
        .get("images")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.replace('\\', "").trim().to_string())
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let ambil = |k: &str| {
        value
            .get(k)
            .and_then(|v| v.as_str())
            .map(|s| s.replace("\\/", "/").trim().to_string())
            .filter(|s| !s.is_empty() && s != "#" && s != "null")
    };
    Some(TsReader {
        images,
        next: ambil("nextUrl"),
        prev: ambil("prevUrl"),
    })
}

pub(crate) fn minta(http: &dyn HttpGet, req: &HttpCall) -> Result<HttpResponse, String> {
    let res = http.call(req).map_err(|e| e.message)?;
    if (200..400).contains(&res.status) {
        Ok(res)
    } else {
        Err(format!("HTTP {}", res.status))
    }
}

pub(crate) fn minta_semua(http: &dyn HttpGet, req: &HttpCall) -> Result<HttpResponse, String> {
    http.call(req).map_err(|e| e.message)
}

pub(crate) fn teks_url(
    http: &dyn HttpGet,
    url: &str,
    referer: Option<&str>,
) -> Result<String, String> {
    let mut req = HttpCall::get(url)
        .header("User-Agent", UA)
        .header(
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .header("Accept-Language", "id-ID,id;q=0.9,en-US;q=0.8,en;q=0.7")
        .with_timeout(35_000);
    if let Some(r) = referer {
        req = req.header("Referer", r);
    }
    let res = minta(http, &req)?;
    Ok(res.text())
}

pub(crate) fn bytes_url(
    http: &dyn HttpGet,
    url: &str,
    referer: Option<&str>,
) -> Result<Vec<u8>, String> {
    let mut req = HttpCall::get(url)
        .header("User-Agent", UA)
        .header(
            "Accept",
            "image/avif,image/webp,image/apng,image/*,*/*;q=0.8",
        )
        .with_timeout(60_000);
    if let Some(r) = referer {
        req = req.header("Referer", r);
    }
    let res = minta(http, &req)?;
    let data = res.body.bytes().to_vec();
    if data.is_empty() {
        return Err("respons kosong".to_string());
    }
    Ok(data)
}

pub(crate) fn ekstrak_gambar_src(html: &str) -> Vec<String> {
    let tag_re = Regex::new(r"(?is)<img\b[^>]*>").expect("regex img valid");
    let attr_re = Regex::new(
        r#"(?is)(?:data-src|data-lazy-src|data-original|data-url|src)\s*=\s*["']([^"']+)["']"#,
    )
    .expect("regex attr valid");
    let mut out = Vec::new();
    for tag in tag_re.find_iter(html) {
        if let Some(c) = attr_re.captures(tag.as_str())
            && let Some(s) = c.get(1)
        {
            let u = s.as_str().replace("&amp;", "&");
            if !out.contains(&u) {
                out.push(u);
            }
        }
    }
    out
}

pub(crate) struct TempFile {
    pub path: std::path::PathBuf,
}

impl TempFile {
    pub(crate) fn baru(prefix: &str, ext: &str) -> Result<Self, String> {
        use rand::RngExt;
        let acak: u64 = rand::rng().random();
        let path = std::env::temp_dir().join(format!(
            "oktz-{prefix}-{}-{acak:x}.{ext}",
            std::process::id()
        ));
        Ok(Self { path })
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub(crate) fn url_publik(url: &str) -> bool {
    let Some(sisa) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let host = sisa.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host).to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".local")
        || host == "0.0.0.0"
        || host == "::1"
        || host == "[::1]"
    {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                !(v4.is_private()
                    || v4.is_loopback()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_broadcast())
            }
            std::net::IpAddr::V6(v6) => {
                !(v6.is_loopback() || v6.is_unspecified() || v6.is_unique_local())
            }
        };
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_dan_url() {
        assert_eq!(decode_teks("<b>A &amp; B</b>"), "A & B");
        assert_eq!(
            ambil_url("lihat https://a.test/x)."),
            Some("https://a.test/x".into())
        );
        // Skema huruf besar dinormalkan; backtick markdown tidak ikut.
        assert_eq!(
            ambil_url("`HTTPS://A.test/X`"),
            Some("https://A.test/X".into())
        );
        assert_eq!(
            ambil_semua_url("https://a.test/1 lalu https://b.test/2!"),
            vec![
                "https://a.test/1".to_string(),
                "https://b.test/2".to_string()
            ]
        );
        assert_eq!(
            absolut("https://situs.test/a/", "/b.jpg"),
            Some("https://situs.test/b.jpg".into())
        );
        assert_eq!(
            absolut("https://situs.test/a/", "//cdn.test/c.jpg"),
            Some("https://cdn.test/c.jpg".into())
        );
    }

    #[test]
    fn percent_decode_utf8() {
        assert_eq!(persen_decode("a%20b%2Fc"), "a b/c");
        assert_eq!(persen_decode("%E2%9C%93"), "✓");
    }

    #[test]
    fn ts_reader_parse_images_next_prev() {
        let html = r#"<script>ts_reader.run({"sources":[{"source":"Server 1","images":["https:\/\/a.test\/1.jpg","https:\/\/a.test\/2.jpg"]}],"prevUrl":"https:\/\/a.test\/1","nextUrl":"https:\/\/a.test\/3"});</script>"#;
        let ts = ekstrak_ts_reader(html).unwrap();
        assert_eq!(
            ts.images,
            vec!["https://a.test/1.jpg", "https://a.test/2.jpg"]
        );
        assert_eq!(ts.next.as_deref(), Some("https://a.test/3"));
        assert_eq!(ts.prev.as_deref(), Some("https://a.test/1"));
    }

    #[test]
    fn temp_file_dihapus_saat_drop() {
        let t = TempFile::baru("test", "tmp").unwrap();
        std::fs::write(&t.path, b"x").unwrap();
        let p = t.path.clone();
        assert!(p.exists());
        drop(t);
        assert!(!p.exists());
    }

    #[test]
    fn gambar_src_dari_data_src_dan_src() {
        let html = r#"<img src="/a.jpg"><img data-src="//cdn.test/b.webp"><img data-lazy-src="https://x.test/c.png">"#;
        assert_eq!(
            ekstrak_gambar_src(html),
            vec!["/a.jpg", "//cdn.test/b.webp", "https://x.test/c.png"]
        );
    }
}
