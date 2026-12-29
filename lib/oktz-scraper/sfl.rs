//! Bypass shortlink sfl.gl (SafelinkU) lewat replay HTTP API gateway.
//!
//! Alur: halaman shortlink berisi form gateway (`ray_id`, `alias`), redirect
//! ke halaman artikel memunculkan cookie `XSRF-TOKEN`, lalu
//! `/api/session` -> `/api/verify` -> `/api/session` -> `/api/go` menghasilkan
//! URL halaman siap yang berisi tujuan akhir.

use std::sync::LazyLock;
use std::time::Duration;

use base64::Engine;
use oktz_plugin_api::{HttpCall, HttpError, HttpGet, HttpMethod};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::common::{decode_entitas, encode_uri_component};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const ACCEPT_HTML: &str =
    "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8";
const ACCEPT_API: &str = "application/json, text/plain, */*";
const TIMEOUT_MS: u64 = 30_000;
const FALLBACK_TIMEOUT_MS: u64 = 20_000;
const FALLBACK_ATTEMPTS: usize = 3;
const MAX_REDIRECTS: usize = 10;
const IZEN_API: &str = "https://anabot.my.id/api/tools/izenLOL";

static CHALLENGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)just a moment|performing security verification|verify you are human|checking your browser|enable javascript and cookies|attention required|memeriksa browser|verifikasi keamanan|tunggu sebentar",
    )
    .expect("pola challenge valid")
});

static NOT_FOUND_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)file not found|not available or has been removed|file (?:has been|was) (?:removed|deleted)|file (?:tidak|sudah tidak) (?:ada|tersedia)",
    )
    .expect("pola not found valid")
});

static BAD_LINK_TEXT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)contact|privacy|dmca|abuse|report|home|about").expect("pola teks link")
});

static DOWNLOAD_TEXT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(download( file| now)?|unduh( file)?|get file|get link)$")
        .expect("pola teks download")
});

static DOWNLOAD_HREF_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)download=1|[?&]download(?:=|&)|\.(zip|rar|7z|apk|apks|xapk|pdf|docx?|xlsx?|mp4|mkv|exe|iso)(\?|$)|\/uploads?\/",
    )
    .expect("pola href download")
});

static ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)([a-z_:][a-z0-9_:.-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))"#)
        .expect("pola atribut valid")
});

static FORM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<form\b[^>]*>").expect("pola form valid"));
static INPUT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<input\b[^>]*>").expect("pola input valid"));
static META_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<meta\b[^>]*>").expect("pola meta valid"));
static ANCHOR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<a\b([^>]*)>(.*?)</a>").expect("pola anchor valid"));
static TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<[^>]*>").expect("pola tag valid"));
static REFRESH_URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)url\s*=\s*['"]?([^'";]+)"#).expect("pola meta refresh valid")
});
static JS_REDIRECT_ASSIGN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)(?:window\.)?location(?:\.href)?\s*=\s*["']([^"']+)["']"#)
        .expect("pola redirect js valid")
});
static JS_REDIRECT_CALL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)(?:window\.)?location\.(?:replace|assign)\(\s*["']([^"']+)["']\s*\)"#)
        .expect("pola redirect call valid")
});

fn err(message: impl Into<String>) -> HttpError {
    HttpError {
        message: message.into(),
    }
}

fn valid_http(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
        && origin_dari(url).is_some()
}

fn hex_nilai(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_persen(raw: &str) -> String {
    let b = raw.as_bytes();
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

fn decode_escaped(raw: &str) -> String {
    let wib = format!("\"{raw}\"");
    if let Ok(s) = serde_json::from_str::<String>(&wib) {
        return s;
    }
    raw.replace("\\/", "/")
        .replace("\\u0026", "&")
        .replace("\\x26", "&")
}

fn token_sesi(xsrf_cookie: &str) -> String {
    let xsrf = decode_persen(xsrf_cookie);
    let fp = "webgl:ANGLE (Intel, Intel(R) UHD Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)||audio:12.345678901234||canvas:abcdef123||fonts:20/25||system:8CPU,8GB,Win32,0,1,0||env:Asia/Jakarta,1920,1080,24,en-US||network:4g,10,50";
    let digest = Sha256::digest(fp.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let tail = format!(
        "#{}",
        base64::engine::general_purpose::STANDARD.encode(hex.as_bytes())
    );
    let prefix_len = 128usize.saturating_sub(tail.chars().count());
    let prefix: String = xsrf.chars().take(prefix_len).collect();
    format!("{prefix}{tail}")
}

pub fn normalize_url(input: &str) -> Result<String, HttpError> {
    let mut raw = input.trim().to_string();
    if raw.is_empty() {
        return Err(err("URL wajib diisi"));
    }
    let punya_skema = raw.find("://").is_some_and(|i| {
        i > 0
            && raw[..i]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    if !punya_skema {
        raw = format!("https://{raw}");
    }
    let (scheme, rest) = raw
        .split_once("://")
        .ok_or_else(|| err("URL tidak valid"))?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(err("URL harus http atau https"));
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return Err(err("host URL tidak valid"));
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if host.is_empty() || !(host == "sfl.gl" || host.ends_with(".sfl.gl")) {
        return Err(err("URL harus link sfl.gl"));
    }
    if let Some((_, port)) = authority.split_once(':')
        && (port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(err("port URL tidak valid"));
    }
    let rest_setelah_host = &rest[authority_end..];
    let path_end = rest_setelah_host
        .find(['?', '#'])
        .unwrap_or(rest_setelah_host.len());
    let path = &rest_setelah_host[..path_end];
    if !path.split('/').any(|s| !s.is_empty()) {
        return Err(err("alias shortlink tidak ada di URL"));
    }
    let suffix = &rest_setelah_host[path_end..];
    Ok(format!("{scheme}://{authority}{path}{suffix}"))
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim())
}

#[derive(Default)]
struct CookieJar {
    pasangan: Vec<(String, String)>,
}

impl CookieJar {
    fn serap(&mut self, headers: &[(String, String)]) {
        for (nama, nilai) in headers {
            if !nama.eq_ignore_ascii_case("set-cookie") {
                continue;
            }
            let Some(pasangan) = nilai.split(';').next() else {
                continue;
            };
            let Some((kunci, isi)) = pasangan.split_once('=') else {
                continue;
            };
            let kunci = kunci.trim();
            if kunci.is_empty() {
                continue;
            }
            let isi = isi.trim().to_string();
            if let Some(slot) = self
                .pasangan
                .iter_mut()
                .find(|(k, _)| k.eq_ignore_ascii_case(kunci))
            {
                slot.1 = isi;
            } else {
                self.pasangan.push((kunci.to_string(), isi));
            }
        }
    }

    fn header(&self) -> Option<String> {
        (!self.pasangan.is_empty()).then(|| {
            self.pasangan
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ")
        })
    }

    fn get(&self, nama: &str) -> Option<&str> {
        self.pasangan
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nama))
            .map(|(_, v)| v.as_str())
    }
}

fn origin_dari(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() || authority.contains(['@', '\r', '\n']) {
        return None;
    }
    Some(format!("{scheme}://{authority}"))
}

fn join_url(base: &str, target: &str) -> String {
    let target = target.trim();
    if valid_http(target) {
        return target.to_string();
    }
    let Some(origin) = origin_dari(base) else {
        return target.to_string();
    };
    if let Some(sisa) = target.strip_prefix("//") {
        let scheme = origin.split_once("://").map(|(s, _)| s).unwrap_or("https");
        return format!("{scheme}://{sisa}");
    }
    if target.starts_with('/') {
        return format!("{origin}{target}");
    }
    if let Some(q) = target.strip_prefix('?') {
        let tanpa = base.split(['?', '#']).next().unwrap_or(base);
        return format!("{tanpa}?{q}");
    }
    if target.starts_with('#') || target.is_empty() {
        return base.to_string();
    }
    let tanpa = base.split(['?', '#']).next().unwrap_or(base);
    match tanpa.rfind('/') {
        Some(i) if i >= origin.len() => format!("{}{}", &tanpa[..=i], target),
        _ => format!("{origin}/{target}"),
    }
}

fn atribut_tag(tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for cap in ATTR_RE.captures_iter(tag) {
        let Some(nama) = cap.get(1) else {
            continue;
        };
        let nilai = cap
            .get(2)
            .or_else(|| cap.get(3))
            .or_else(|| cap.get(4))
            .map(|m| m.as_str())
            .unwrap_or("");
        out.push((nama.as_str().to_ascii_lowercase(), decode_entitas(nilai)));
    }
    out
}

fn cari_attr<'a>(attrs: &'a [(String, String)], nama: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(nama))
        .map(|(_, v)| v.as_str())
}

struct Gateway {
    action: String,
    ray_id: String,
    alias: String,
}

fn parse_gateway(html: &str) -> Option<Gateway> {
    let action = FORM_RE.find_iter(html).find_map(|m| {
        let attrs = atribut_tag(m.as_str());
        cari_attr(&attrs, "action")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    })?;
    let mut ray_id = None;
    let mut alias = None;
    for m in INPUT_RE.find_iter(html) {
        let attrs = atribut_tag(m.as_str());
        let Some(nama) = cari_attr(&attrs, "name") else {
            continue;
        };
        let nilai = cari_attr(&attrs, "value").unwrap_or("").trim();
        if nama.eq_ignore_ascii_case("ray_id") && !nilai.is_empty() {
            ray_id = Some(nilai.to_string());
        } else if nama.eq_ignore_ascii_case("alias") && !nilai.is_empty() {
            alias = Some(nilai.to_string());
        }
    }
    Some(Gateway {
        action,
        ray_id: ray_id?,
        alias: alias?,
    })
}

struct Respon {
    final_url: String,
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

struct Client<'a> {
    http: &'a dyn HttpGet,
    jar: CookieJar,
}

impl<'a> Client<'a> {
    fn baru(http: &'a dyn HttpGet) -> Self {
        Self {
            http,
            jar: CookieJar::default(),
        }
    }

    fn minta(
        &mut self,
        mut method: HttpMethod,
        url: &str,
        referer: Option<&str>,
        accept: &str,
        extra: &[(&str, &str)],
        mut body: Option<&Value>,
    ) -> Result<Respon, HttpError> {
        let mut current = url.to_string();
        let mut ref_now = referer.map(str::to_string);
        for _ in 0..=MAX_REDIRECTS {
            let mut call = HttpCall::new(method, current.clone())
                .header("user-agent", UA)
                .header("accept", accept)
                .header("accept-language", "id-ID,id;q=0.9,en-US;q=0.8,en;q=0.7")
                .terima_semua_status()
                .tanpa_redirect()
                .with_timeout(TIMEOUT_MS);
            if let Some(r) = &ref_now {
                call = call.header("referer", r);
            }
            if let Some(cookie) = self.jar.header() {
                call = call.header("cookie", cookie);
            }
            for (k, v) in extra {
                call = call.header(*k, *v);
            }
            if let Some(v) = body {
                call = call.header("content-type", "application/json").json(v);
            }
            let res = self
                .http
                .call(&call)
                .map_err(|e| err(format!("sfl.gl: {}", e.message)))?;
            let status = res.status;
            let headers = res.headers;
            self.jar.serap(&headers);
            let body_teks = String::from_utf8_lossy(res.body.bytes()).into_owned();
            if (300..400).contains(&status)
                && let Some(loc) = header_value(&headers, "location")
                && !loc.is_empty()
            {
                let next = join_url(&current, loc);
                ref_now = Some(current);
                current = next;
                if matches!(status, 301..=303) {
                    method = HttpMethod::Get;
                    body = None;
                }
                continue;
            }
            return Ok(Respon {
                final_url: current,
                status,
                headers,
                body: body_teks,
            });
        }
        Err(err("sfl.gl: terlalu banyak redirect"))
    }
}

fn is_challenge(res: &Respon) -> bool {
    header_value(&res.headers, "cf-mitigated").is_some_and(|v| v.eq_ignore_ascii_case("challenge"))
        || res.final_url.contains("__cf_chl_")
        || CHALLENGE_RE.is_match(&res.body)
}

fn cek_error(res: &Respon) -> Result<(), HttpError> {
    if is_challenge(res) {
        return Err(err("sfl.gl: Cloudflare challenge"));
    }
    if NOT_FOUND_RE.is_match(&res.body) {
        return Err(err("sfl.gl: file not found"));
    }
    if !(200..300).contains(&res.status) {
        return Err(err(format!("sfl.gl: HTTP {}", res.status)));
    }
    Ok(())
}

fn post_json_api(
    client: &mut Client<'_>,
    origin: &str,
    referer: &str,
    path: &str,
    body: &Value,
) -> Result<Value, HttpError> {
    let xsrf = client
        .jar
        .get("XSRF-TOKEN")
        .map(decode_persen)
        .unwrap_or_default();
    let mut extra: Vec<(&str, &str)> =
        vec![("origin", origin), ("x-requested-with", "XMLHttpRequest")];
    if !xsrf.is_empty() {
        extra.push(("x-xsrf-token", xsrf.as_str()));
    }
    let url = format!("{origin}{path}");
    let res = client.minta(
        HttpMethod::Post,
        &url,
        Some(referer),
        ACCEPT_API,
        &extra,
        Some(body),
    )?;
    cek_error(&res)?;
    if res.status != 200 {
        return Err(err(format!("sfl.gl: {path} HTTP {}", res.status)));
    }
    serde_json::from_str(&res.body).map_err(|_| err(format!("sfl.gl: respons {path} bukan JSON")))
}

fn resolve_gateway(
    client: &mut Client<'_>,
    gateway: &Gateway,
    current: &str,
    delay: bool,
) -> Result<String, HttpError> {
    let action = join_url(current, &gateway.action);
    let origin = origin_dari(&action).ok_or_else(|| err("sfl.gl: gateway tidak valid"))?;
    let redirect_url = format!(
        "{origin}/redirect.php?ray_id={}&alias={}",
        encode_uri_component(&gateway.ray_id),
        encode_uri_component(&gateway.alias)
    );
    let r2 = client.minta(
        HttpMethod::Get,
        &redirect_url,
        Some(current),
        ACCEPT_HTML,
        &[],
        None,
    )?;
    cek_error(&r2)?;
    let step1 = r2.final_url;
    let xsrf1 = client
        .jar
        .get("XSRF-TOKEN")
        .ok_or_else(|| err("sfl.gl: XSRF-TOKEN tidak ditemukan di gateway"))?
        .to_string();

    let sesi1 = post_json_api(
        client,
        &origin,
        &step1,
        "/api/session",
        &json!({ "_token": token_sesi(&xsrf1) }),
    )?;
    let step = sesi1
        .get("step")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .unwrap_or(1);
    let mut step2 = step1.clone();

    if step == 1 {
        if delay {
            std::thread::sleep(Duration::from_millis(800));
        }
        let verif = post_json_api(
            client,
            &origin,
            &step1,
            "/api/verify",
            &json!({ "_a": 0, "captcha": null, "passcode": null }),
        )?;
        let target = verif
            .get("target")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("/redirect.php");
        let target_url = join_url(&origin, target);
        let r3 = client.minta(
            HttpMethod::Get,
            &target_url,
            Some(&step1),
            ACCEPT_HTML,
            &[],
            None,
        )?;
        cek_error(&r3)?;
        step2 = r3.final_url;
        let xsrf2 = client.jar.get("XSRF-TOKEN").unwrap_or(&xsrf1).to_string();
        let _ = post_json_api(
            client,
            &origin,
            &step2,
            "/api/session",
            &json!({ "_token": token_sesi(&xsrf2) }),
        )?;
    }

    if delay {
        std::thread::sleep(Duration::from_millis(1500));
    }
    let go = post_json_api(
        client,
        &origin,
        &step2,
        "/api/go",
        &json!({ "key": 500, "size": "4840.3160" }),
    )?;
    let ready_raw = go
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| err("sfl.gl: gagal mendapatkan URL siap"))?;
    let ready_url = join_url(&origin, ready_raw);
    let ready = client.minta(
        HttpMethod::Get,
        &ready_url,
        Some(&step2),
        ACCEPT_HTML,
        &[],
        None,
    )?;
    cek_error(&ready)?;
    extract_destination(&ready.body, &ready.final_url)
        .ok_or_else(|| err("sfl.gl: tujuan tidak ditemukan di halaman siap"))
}

fn anchor_text(raw: &str) -> String {
    let polos = TAG_RE.replace_all(raw, " ");
    decode_entitas(&polos)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_anchors(html: &str, base: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for cap in ANCHOR_RE.captures_iter(html) {
        let attrs = atribut_tag(cap.get(1).map(|m| m.as_str()).unwrap_or(""));
        let Some(href) = cari_attr(&attrs, "href") else {
            continue;
        };
        let href = decode_escaped(href.trim());
        if href.is_empty()
            || href.starts_with('#')
            || href.to_ascii_lowercase().starts_with("javascript:")
        {
            continue;
        }
        let href = join_url(base, &href);
        if !valid_http(&href) {
            continue;
        }
        let text = anchor_text(cap.get(2).map(|m| m.as_str()).unwrap_or(""));
        out.push((text, href));
    }
    out
}

fn extract_js_redirect(html: &str, base: &str) -> Option<String> {
    for re in [&*JS_REDIRECT_ASSIGN_RE, &*JS_REDIRECT_CALL_RE] {
        for cap in re.captures_iter(html).take(10) {
            let raw = cap.get(1)?;
            let decoded = decode_escaped(raw.as_str().trim());
            let dest = join_url(base, &decoded);
            if valid_http(&dest) && dest != base {
                return Some(dest);
            }
        }
    }
    None
}

fn extract_meta_refresh(html: &str, base: &str) -> Option<String> {
    for m in META_RE.find_iter(html) {
        let attrs = atribut_tag(m.as_str());
        let Some(equiv) = cari_attr(&attrs, "http-equiv") else {
            continue;
        };
        if !equiv.eq_ignore_ascii_case("refresh") {
            continue;
        }
        let Some(content) = cari_attr(&attrs, "content") else {
            continue;
        };
        let Some(cap) = REFRESH_URL_RE.captures(content) else {
            continue;
        };
        let raw = cap.get(1)?.as_str().trim();
        let decoded = decode_escaped(raw);
        let dest = join_url(base, &decoded);
        if valid_http(&dest) && dest != base {
            return Some(dest);
        }
    }
    None
}

fn extract_destination(html: &str, base: &str) -> Option<String> {
    if let Some(dest) = extract_js_redirect(html, base) {
        return Some(dest);
    }
    if let Some(dest) = extract_meta_refresh(html, base) {
        return Some(dest);
    }
    let links = parse_anchors(html, base);
    if let Some((_, href)) = links
        .iter()
        .find(|(text, _)| text.to_ascii_lowercase().contains("open link"))
    {
        return Some(href.clone());
    }
    if let Some((_, href)) = links
        .iter()
        .find(|(text, _)| !BAD_LINK_TEXT_RE.is_match(text) && DOWNLOAD_TEXT_RE.is_match(text))
    {
        return Some(href.clone());
    }
    links
        .iter()
        .find(|(text, href)| !BAD_LINK_TEXT_RE.is_match(text) && DOWNLOAD_HREF_RE.is_match(href))
        .map(|(_, href)| href.clone())
}

fn resolve_inner(
    http: &dyn HttpGet,
    raw: &str,
    delay: bool,
) -> Result<(String, String), HttpError> {
    let input = normalize_url(raw)?;
    let mut client = Client::baru(http);
    let res = client.minta(HttpMethod::Get, &input, None, ACCEPT_HTML, &[], None)?;
    cek_error(&res)?;
    let current = res.final_url.clone();
    if let Some(gateway) = parse_gateway(&res.body) {
        let dest = resolve_gateway(&mut client, &gateway, &current, delay)?;
        return Ok((input, dest));
    }
    if let Some(dest) = extract_destination(&res.body, &current) {
        return Ok((input, dest));
    }
    Err(err("sfl.gl: tujuan tidak ditemukan"))
}

fn resolve_izen(http: &dyn HttpGet, url: &str) -> Result<String, HttpError> {
    let api = format!(
        "{IZEN_API}?url={}&apikey=freeApikey",
        encode_uri_component(url)
    );
    let req = HttpCall::get(&api)
        .header("accept", "application/json")
        .terima_semua_status()
        .with_timeout(FALLBACK_TIMEOUT_MS);
    let mut terakhir = err("fallback izen gagal");
    for percobaan in 1..=FALLBACK_ATTEMPTS {
        let hasil = (|| -> Result<String, HttpError> {
            let res = http
                .call(&req)
                .map_err(|e| err(format!("fallback izen: {}", e.message)))?;
            if res.status != 200 {
                return Err(err(format!("fallback izen HTTP {}", res.status)));
            }
            let v: Value = serde_json::from_slice(res.body.bytes())
                .map_err(|_| err("fallback izen: respons bukan JSON"))?;
            if v.get("success").and_then(Value::as_bool) == Some(false) {
                return Err(err("fallback izen: success false"));
            }
            let dest = v
                .pointer("/data/result/result")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| valid_http(s))
                .ok_or_else(|| err("fallback izen tidak mengembalikan URL"))?;
            Ok(dest.to_string())
        })();
        match hasil {
            Ok(dest) => return Ok(dest),
            Err(e) => terakhir = e,
        }
        if percobaan < FALLBACK_ATTEMPTS {
            std::thread::sleep(Duration::from_millis(1_000));
        }
    }
    Err(terakhir)
}

pub fn sfl_inner(http: &dyn HttpGet, input: &str, delay: bool) -> Result<Value, HttpError> {
    let (input, destination) = resolve_inner(http, input, delay)?;
    Ok(json!({ "input": input, "destination": destination }))
}

fn siapkan_resolve(http: &dyn HttpGet, input: &str) -> Result<String, HttpError> {
    match resolve_inner(http, input, true) {
        Ok((_, dest)) => Ok(dest),
        Err(e) => {
            resolve_izen(http, input).map_err(|fb| err(format!("{}; {}", e.message, fb.message)))
        }
    }
}

pub fn resolve(http: &dyn HttpGet, input: &str) -> Result<String, HttpError> {
    let input = normalize_url(input)?;
    siapkan_resolve(http, &input)
}

pub fn sfl(http: &dyn HttpGet, input: &str) -> Result<Value, HttpError> {
    let raw = input.trim();
    let Ok(input) = normalize_url(input) else {
        return Ok(json!({
            "input": (!raw.is_empty()).then_some(raw),
            "destination": Value::Null,
        }));
    };
    let destination = siapkan_resolve(http, &input).ok();
    Ok(json!({ "input": input, "destination": destination }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpCall, HttpError, HttpGet, HttpMethod, HttpResponse};
    use serde_json::{Value, json};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    type Balasan = (u16, String, Vec<(String, String)>);

    #[derive(Debug, Default)]
    struct StubHttp {
        seen: Mutex<Vec<HttpCall>>,
        replies: Mutex<VecDeque<Balasan>>,
    }

    impl StubHttp {
        fn new(replies: Vec<Balasan>) -> Arc<Self> {
            Arc::new(Self {
                seen: Mutex::new(Vec::new()),
                replies: Mutex::new(replies.into()),
            })
        }
    }

    impl HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("sfl scraper uses HttpCall::call")
        }
        fn post_json(&self, _url: &str, _body: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("sfl scraper uses HttpCall::call")
        }
        fn post_form(&self, _url: &str, _form: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("sfl scraper uses HttpCall::call")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("sfl scraper uses HttpCall::call")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            let mut replies = self.replies.lock().unwrap();
            let (status, body, headers) = if replies.len() > 1 {
                replies.pop_front().unwrap()
            } else {
                replies.front().cloned().unwrap()
            };
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers,
            })
        }
    }

    fn hdr(k: &str, v: &str) -> (String, String) {
        (k.to_string(), v.to_string())
    }

    fn header(req: &HttpCall, name: &str) -> Option<String> {
        req.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }

    fn body_json(req: &HttpCall) -> Value {
        serde_json::from_slice(req.body.as_ref().unwrap().bytes()).unwrap()
    }

    const GATEWAY: &str = r#"<html><body>
<form action="https://blog.example/go" method="post">
<input type="hidden" name="ray_id" value="ray-123">
<input type="hidden" name="alias" value="D0Ze5">
</form></body></html>"#;

    const READY: &str =
        r#"<script>window.location.href = "https:\/\/files.example\/video.mp4";</script>"#;

    #[test]
    fn resolve_flow_safelink_lengkap_mengikuti_api_dan_mengembalikan_destinasi() {
        let http = StubHttp::new(vec![
            (200, GATEWAY.to_string(), vec![]),
            (
                302,
                String::new(),
                vec![
                    hdr("location", "https://blog.example/article"),
                    hdr("set-cookie", "XSRF-TOKEN=xsrf%2D1; Path=/; HttpOnly"),
                ],
            ),
            (200, "<html>article</html>".to_string(), vec![]),
            (200, r#"{"step":1}"#.to_string(), vec![]),
            (
                200,
                r#"{"target":"/redirect.php?step=2"}"#.to_string(),
                vec![],
            ),
            (
                302,
                String::new(),
                vec![hdr("location", "https://blog.example/article-2")],
            ),
            (200, "<html>article 2</html>".to_string(), vec![]),
            (200, r#"{"step":2}"#.to_string(), vec![]),
            (200, r#"{"url":"/ready/abc"}"#.to_string(), vec![]),
            (200, READY.to_string(), vec![]),
        ]);

        let value = sfl_inner(http.as_ref(), "https://sfl.gl/D0Ze5", false).unwrap();
        assert_eq!(value["input"], "https://sfl.gl/D0Ze5");
        assert_eq!(value["destination"], "https://files.example/video.mp4");

        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 10, "{seen:#?}");
        assert_eq!(seen[0].url, "https://sfl.gl/D0Ze5");
        assert_eq!(seen[0].method, HttpMethod::Get);
        assert!(seen[0].headers.iter().any(|(k, _)| k == "user-agent"));
        assert_eq!(
            seen[1].url,
            "https://blog.example/redirect.php?ray_id=ray-123&alias=D0Ze5"
        );
        assert_eq!(
            header(&seen[1], "referer").as_deref(),
            Some("https://sfl.gl/D0Ze5")
        );
        assert_eq!(seen[2].url, "https://blog.example/article");
        assert_eq!(
            header(&seen[2], "cookie").as_deref(),
            Some("XSRF-TOKEN=xsrf%2D1")
        );
        assert_eq!(seen[3].url, "https://blog.example/api/session");
        assert_eq!(
            header(&seen[3], "origin").as_deref(),
            Some("https://blog.example")
        );
        assert_eq!(
            header(&seen[3], "referer").as_deref(),
            Some("https://blog.example/article")
        );
        assert_eq!(
            header(&seen[3], "cookie").as_deref(),
            Some("XSRF-TOKEN=xsrf%2D1")
        );
        assert_eq!(header(&seen[3], "x-xsrf-token").as_deref(), Some("xsrf-1"));
        let tok1 = body_json(&seen[3])["_token"].as_str().unwrap().to_string();
        assert!(tok1.starts_with("xsrf-1"));
        assert!(tok1.contains('#'));
        assert!(tok1.len() > 89);
        assert_eq!(seen[4].url, "https://blog.example/api/verify");
        assert_eq!(body_json(&seen[4])["_a"], 0);
        assert_eq!(seen[5].url, "https://blog.example/redirect.php?step=2");
        assert_eq!(seen[6].url, "https://blog.example/article-2");
        assert_eq!(
            header(&seen[6], "cookie").as_deref(),
            Some("XSRF-TOKEN=xsrf%2D1")
        );
        assert_eq!(seen[7].url, "https://blog.example/api/session");
        let sesi2 = body_json(&seen[7]);
        let tok2 = sesi2["_token"].as_str().unwrap();
        assert!(tok2.starts_with("xsrf-1"));
        assert_eq!(seen[8].url, "https://blog.example/api/go");
        assert_eq!(body_json(&seen[8])["key"], 500);
        assert_eq!(body_json(&seen[8])["size"], "4840.3160");
        assert_eq!(seen[9].url, "https://blog.example/ready/abc");
        assert_eq!(
            header(&seen[9], "referer").as_deref(),
            Some("https://blog.example/article-2")
        );
    }

    #[test]
    fn resolve_mengikuti_step_session_bukan_satu_tanpa_verify() {
        let http = StubHttp::new(vec![
            (200, GATEWAY.to_string(), vec![]),
            (
                302,
                String::new(),
                vec![hdr("location", "https://blog.example/a")],
            ),
            (
                200,
                "<html>a</html>".to_string(),
                vec![hdr("set-cookie", "XSRF-TOKEN=abc; Path=/")],
            ),
            (200, r#"{"step":2}"#.to_string(), vec![]),
            (
                200,
                r#"{"url":"https://blog.example/ready"}"#.to_string(),
                vec![],
            ),
            (
                200,
                r#"<meta http-equiv="refresh" content="0; url=https://cdn.example/a.mp4">"#
                    .to_string(),
                vec![],
            ),
        ]);
        let value = sfl_inner(http.as_ref(), "sfl.gl/D0Ze5", false).unwrap();
        assert_eq!(value["destination"], "https://cdn.example/a.mp4");
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 6);
        assert!(seen.iter().all(|r| !r.url.ends_with("/api/verify")));
        assert_eq!(
            header(&seen[3], "cookie").as_deref(),
            Some("XSRF-TOKEN=abc")
        );
    }

    #[test]
    fn resolve_mengembalikan_download_link_dari_halaman_siap() {
        let http = StubHttp::new(vec![
            (200, GATEWAY.to_string(), vec![]),
            (
                302,
                String::new(),
                vec![hdr("location", "https://blog.example/a")],
            ),
            (
                200,
                "<html>a</html>".to_string(),
                vec![hdr("set-cookie", "XSRF-TOKEN=abc; Path=/")],
            ),
            (200, r#"{"step":1}"#.to_string(), vec![]),
            (200, r#"{"target":"/x"}"#.to_string(), vec![]),
            (
                302,
                String::new(),
                vec![hdr("location", "https://blog.example/b")],
            ),
            (
                200,
                "<html>b</html>".to_string(),
                vec![hdr("set-cookie", "XSRF-TOKEN=def; Path=/")],
            ),
            (200, r#"{"step":2}"#.to_string(), vec![]),
            (
                200,
                r#"{"url":"https://blog.example/ready"}"#.to_string(),
                vec![],
            ),
            (
                200,
                r#"<html><a href="https://files.example/get?id=1&amp;download=1">Download File</a></html>"#
                    .to_string(),
                vec![],
            ),
        ]);
        let value = sfl_inner(http.as_ref(), "https://sfl.gl/x", false).unwrap();
        assert_eq!(
            value["destination"],
            "https://files.example/get?id=1&download=1"
        );
    }

    #[test]
    fn resolve_mengembalikan_open_link_anchor_dan_js_escape() {
        let http = StubHttp::new(vec![
            (200, GATEWAY.to_string(), vec![]),
            (
                302,
                String::new(),
                vec![hdr("location", "https://blog.example/a")],
            ),
            (
                200,
                "<html>a</html>".to_string(),
                vec![hdr("set-cookie", "XSRF-TOKEN=abc; Path=/")],
            ),
            (200, r#"{"step":1}"#.to_string(), vec![]),
            (200, r#"{"target":"/x"}"#.to_string(), vec![]),
            (
                302,
                String::new(),
                vec![hdr("location", "https://blog.example/b")],
            ),
            (
                200,
                "<html>b</html>".to_string(),
                vec![hdr("set-cookie", "XSRF-TOKEN=def; Path=/")],
            ),
            (200, r#"{"step":2}"#.to_string(), vec![]),
            (
                200,
                r#"{"url":"https://blog.example/ready"}"#.to_string(),
                vec![],
            ),
            (
                200,
                r#"<html><a href="https:\/\/files.example\/open?a=1\u0026b=2">OPEN LINK</a></html>"#
                    .to_string(),
                vec![],
            ),
        ]);
        let value = sfl_inner(http.as_ref(), "https://sfl.gl/x", false).unwrap();
        assert_eq!(value["destination"], "https://files.example/open?a=1&b=2");
    }

    #[test]
    fn normalize_url_menolak_domain_lain_dan_alias_kosong() {
        assert_eq!(normalize_url("sfl.gl/abc").unwrap(), "https://sfl.gl/abc");
        assert_eq!(
            normalize_url("https://www.sfl.gl/abc").unwrap(),
            "https://www.sfl.gl/abc"
        );
        for bad in [
            "https://evil.com/abc",
            "https://sfl.gl/",
            "https://sfl.gl",
            "ftp://sfl.gl/a",
            "https://sfl.gl@evil.com/a",
            "https://sfl.gl:abc/a",
            "",
        ] {
            assert!(normalize_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn token_sesi_stabil_dan_berakhir_hash_base64() {
        let token = token_sesi("abc%2Ddef");
        assert!(token.starts_with("abc-def"));
        assert_eq!(token.chars().count(), "abc-def".len() + 1 + 88);
        assert_eq!(token, token_sesi("abc%2Ddef"));
    }

    #[test]
    fn redirect_berulang_ditolak_dengan_batas_jelas() {
        let mut replies = Vec::new();
        for _ in 0..=MAX_REDIRECTS {
            replies.push((302, String::new(), vec![hdr("location", "/loop")]));
        }
        let http = StubHttp::new(replies);
        let e = sfl_inner(http.as_ref(), "https://sfl.gl/x", false).unwrap_err();
        assert!(e.message.contains("redirect"), "{}", e.message);
        assert_eq!(http.seen.lock().unwrap().len(), MAX_REDIRECTS + 1);
    }

    #[test]
    fn challenge_cloudflare_dilaporkan_sebagai_error_jelas() {
        let http = StubHttp::new(vec![(
            403,
            "<html><title>Just a moment...</title></html>".to_string(),
            vec![hdr("cf-mitigated", "challenge")],
        )]);
        let e = sfl_inner(http.as_ref(), "https://sfl.gl/x", false).unwrap_err();
        assert!(e.message.contains("Cloudflare"), "{}", e.message);
    }

    #[test]
    fn halaman_not_found_dan_gateway_tanpa_form_jadi_error() {
        let http = StubHttp::new(vec![(
            200,
            "<html><body>File not found</body></html>".to_string(),
            vec![],
        )]);
        let e = sfl_inner(http.as_ref(), "https://sfl.gl/x", false).unwrap_err();
        assert!(
            e.message.to_lowercase().contains("not found"),
            "{}",
            e.message
        );

        let http = StubHttp::new(vec![(
            200,
            "<html><body>halaman biasa tanpa tujuan</body></html>".to_string(),
            vec![],
        )]);
        let e = sfl_inner(http.as_ref(), "https://sfl.gl/x", false).unwrap_err();
        assert!(e.message.contains("tujuan"), "{}", e.message);
    }

    #[test]
    fn resolve_memakai_fallback_izen_saat_native_kena_cloudflare() {
        let http = StubHttp::new(vec![
            (
                403,
                "<html><title>Just a moment...</title></html>".to_string(),
                vec![hdr("cf-mitigated", "challenge")],
            ),
            (
                200,
                r#"{"success":true,"data":{"result":{"status":"success","result":"https://files.example/final.mp4"}}}"#
                    .to_string(),
                vec![],
            ),
        ]);
        let dest = resolve(http.as_ref(), "https://sfl.gl/D0Ze5").unwrap();
        assert_eq!(dest, "https://files.example/final.mp4");
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[1].url.starts_with(
            "https://anabot.my.id/api/tools/izenLOL?url=https%3A%2F%2Fsfl.gl%2FD0Ze5"
        ));
    }

    #[test]
    fn resolve_mengembalikan_error_gabungan_saat_fallback_gagal() {
        let http = StubHttp::new(vec![
            (
                403,
                "<html><title>Just a moment...</title></html>".to_string(),
                vec![],
            ),
            (
                200,
                r#"{"success":true,"data":{"result":{"status":"failed","result":"nope"}}}"#
                    .to_string(),
                vec![],
            ),
        ]);
        let e = resolve(http.as_ref(), "https://sfl.gl/D0Ze5").unwrap_err();
        assert!(e.message.contains("Cloudflare"), "{}", e.message);
        assert!(e.message.contains("fallback izen"), "{}", e.message);
    }

    #[test]
    fn resolve_fallback_izen_mencoba_ulang_saat_invalid_session() {
        let http = StubHttp::new(vec![
            (
                403,
                "<html><title>Just a moment...</title></html>".to_string(),
                vec![],
            ),
            (
                200,
                r#"{"success":true,"data":{"result":{"status":"failed","result":"Failed to get result. Try again later. (Invalid Session)"}}}"#
                    .to_string(),
                vec![],
            ),
            (
                200,
                r#"{"success":true,"data":{"result":{"status":"success","result":"https://files.example/ok.mp4"}}}"#
                    .to_string(),
                vec![],
            ),
        ]);
        let dest = resolve(http.as_ref(), "https://sfl.gl/D0Ze5").unwrap();
        assert_eq!(dest, "https://files.example/ok.mp4");
        assert_eq!(http.seen.lock().unwrap().len(), 3);
    }

    #[test]
    fn sfl_public_mengembalikan_null_untuk_input_tidak_valid() {
        let http = StubHttp::new(vec![(200, String::new(), vec![])]);
        let value = sfl(http.as_ref(), "https://evil.com/x").unwrap();
        assert_eq!(
            value,
            json!({"input": "https://evil.com/x", "destination": null})
        );
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    #[ignore = "butuh jaringan"]
    fn live_sfl_ke_destinasi() {
        let http = oktz_plugin_api::UreqHttp::new();
        let dest = resolve(&http, "https://sfl.gl/D0Ze5").unwrap();
        assert!(dest.starts_with("https://"), "{dest}");
    }
}
