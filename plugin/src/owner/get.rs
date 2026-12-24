//! Advanced HTTP request tool (Owner Only).

use oktz_plugin_api::{Ctx, HttpCall, HttpMethod, MediaSource, Reply, plugin};
use serde_json::Value;

/// Bantuan saat URL kosong.
pub(crate) fn bantuan(prefix: &str) -> String {
    crate::common::i18n_tr_fill("plugins.get.bantuan", &[("p0", &format!("{}", prefix))])
}

/// Deteksi ekstensi dari `content-type`.
pub(crate) fn detect_extension(content_type: &str) -> &str {
    let ct = content_type.to_ascii_lowercase();
    if ct.contains("json") {
        "json"
    } else if ct.contains("html") {
        "html"
    } else if ct.contains("xml") {
        "xml"
    } else if ct.contains("javascript") {
        "js"
    } else if ct.contains("css") {
        "css"
    } else if ct.contains("yaml") {
        "yml"
    } else if ct.contains("text") {
        "txt"
    } else if ct.contains("csv") {
        "csv"
    } else if ct.contains("pdf") {
        "pdf"
    } else if ct.contains("zip") {
        "zip"
    } else if ct.contains("gzip") || ct.contains("tar") {
        "gz"
    } else if ct.contains("png") {
        "png"
    } else if ct.contains("jpeg") {
        "jpg"
    } else if ct.contains("webp") {
        "webp"
    } else if ct.contains("svg") {
        "svg"
    } else if ct.contains("mp4") {
        "mp4"
    } else if ct.contains("webm") {
        "webm"
    } else if ct.contains("mpeg") || ct.contains("mp3") {
        "mp3"
    } else if ct.contains("ogg") {
        "ogg"
    } else if ct.contains("wav") {
        "wav"
    } else {
        "bin"
    }
}

/// Format ukuran byte.
pub(crate) fn format_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0 B".into();
    }
    let units = ["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut i = 0usize;
    while i < units.len() - 1 && size >= 1024.0 {
        size /= 1024.0;
        i += 1;
    }
    let decimals = if i > 0 { 2 } else { 0 };
    format!("{size:.decimals$} {}", units[i])
}

/// Kategori MIME.
pub(crate) fn get_mime_category(mime_type: &str) -> &str {
    let mt = mime_type.to_ascii_lowercase();
    if mt == "image/gif" {
        "gif"
    } else if mt.starts_with("audio/") {
        "audio"
    } else if mt.starts_with("video/") {
        "video"
    } else if mt.starts_with("image/") {
        "image"
    } else if mt.starts_with("text/") || mt.contains("json") {
        "text"
    } else {
        "document"
    }
}

/// URL blokir (localhost/internal/metadata).
pub(crate) fn is_blocked_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let blocked = [
        "localhost",
        "127.0.0.1",
        "0.0.0.0",
        "::1",
        "169.254.",
        "metadata.google",
        "metadata.azure",
        "100.100.100.200",
    ];
    blocked.iter().any(|b| lower.contains(b))
}

/// Opsi hasil parsing argumen.
#[derive(Debug)]
pub(crate) struct Opsi {
    pub url: String,
    pub method: HttpMethod,
    pub headers: Vec<(String, String)>,
    pub body: Option<(Vec<u8>, String)>,
    pub timeout_ms: Option<u64>,
}

fn parse_method(m: &str) -> Result<HttpMethod, String> {
    match m.to_ascii_uppercase().as_str() {
        "GET" => Ok(HttpMethod::Get),
        "POST" => Ok(HttpMethod::Post),
        "PUT" => Ok(HttpMethod::Put),
        "PATCH" => Ok(HttpMethod::Patch),
        "DELETE" => Ok(HttpMethod::Delete),
        "HEAD" => Ok(HttpMethod::Head),
        _ => Err(format!("method {m} tidak dikenal")),
    }
}

/// Ambil nilai satu flag atau gabungkan token sampai flag berikutnya.
fn ambil_nilai(args: &[String], i: &mut usize, gabung: bool) -> Result<String, String> {
    if *i + 1 >= args.len() {
        return Err(format!("{} butuh nilai", args[*i]));
    }
    *i += 1;
    let mut nilai = args[*i].clone();
    if gabung {
        while *i + 1 < args.len() && !args[*i + 1].starts_with('-') {
            *i += 1;
            nilai.push(' ');
            nilai.push_str(&args[*i]);
        }
    }
    Ok(nilai)
}

/// Parse `.get <url> [opsi]`.
pub(crate) fn parse_args(args: &[String]) -> Result<Opsi, String> {
    if args.is_empty() {
        return Err("url kosong".into());
    }
    let url = args[0].trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("URL harus http:// atau https://".into());
    }
    if is_blocked_url(&url) {
        return Err("__diblokir__".into());
    }

    let mut method = HttpMethod::Get;
    let mut headers = Vec::new();
    let mut body: Option<(Vec<u8>, String)> = None;
    let mut content_type = "text/plain; charset=utf-8".to_string();
    let mut timeout_ms = None;

    let mut i = 1usize;
    while i < args.len() {
        let tok = args[i].as_str();
        if tok == "--method" || tok == "-X" {
            method = parse_method(&ambil_nilai(args, &mut i, false)?)?;
        } else if tok == "--header" || tok == "-H" {
            let val = ambil_nilai(args, &mut i, true)?;
            let Some((k, v)) = val.split_once(':') else {
                return Err(format!("header tidak valid: {val}"));
            };
            let (k, v) = (k.trim(), v.trim());
            if k.is_empty() {
                return Err(format!("header tidak valid: {val}"));
            }
            headers.retain(|(n, _): &(String, String)| !n.eq_ignore_ascii_case(k));
            headers.push((k.to_string(), v.to_string()));
        } else if tok == "--json" {
            let val = ambil_nilai(args, &mut i, true)?;
            let value: Value =
                serde_json::from_str(&val).map_err(|e| format!("JSON salah: {e}"))?;
            body = Some((
                serde_json::to_vec(&value).unwrap_or_default(),
                "application/json".into(),
            ));
        } else if tok == "--data" || tok == "--body" {
            let val = ambil_nilai(args, &mut i, true)?;
            body = Some((val.into_bytes(), content_type.clone()));
        } else if tok == "--content-type" {
            content_type = ambil_nilai(args, &mut i, false)?;
        } else if tok == "--timeout" {
            let val = ambil_nilai(args, &mut i, false)?;
            timeout_ms = Some(
                val.parse::<u64>()
                    .map_err(|_| format!("timeout salah: {val}"))?,
            );
        } else {
            return Err(format!("opsi tidak dikenal: {tok}"));
        }
        i += 1;
    }
    if let Some((_, ct)) = body.as_mut() {
        if ct == "text/plain; charset=utf-8" && content_type != "text/plain; charset=utf-8" {
            *ct = content_type.clone();
        }
    }

    Ok(Opsi {
        url,
        method,
        headers,
        body,
        timeout_ms,
    })
}

fn header_dari<'a>(headers: &'a [(String, String)], nama: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(nama))
        .map(|(_, v)| v.as_str())
}

fn nama_berkas(url: &str, ext: &str) -> String {
    let tanpa_query = url.split(['?', '#']).next().unwrap_or(url);
    let base = tanpa_query
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("response");
    if base.contains('.') {
        base.to_string()
    } else {
        format!("{base}.{ext}")
    }
}

#[plugin(
    name = "get",
    alias = ["fetch", "http", "request", "curl"],
    category = "owner",
    description = "Advanced HTTP request tool (Owner Only)",
    usage = ".get <url> [options]",
    example = ".get https://api.example.com --method POST --json {\"key\":\"value\"}",
    cooldown = 0,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn get(ctx: Ctx) -> Reply {
    if !ctx.is_owner {
        return Reply::text(ctx.tr("plugins.getplugin.k813f6db72b").to_string());
    }
    if ctx.args.is_empty() {
        return Reply::text(bantuan(&ctx.prefix));
    }

    let opsi = match parse_args(&ctx.args) {
        Ok(o) => o,
        Err(e) if e == "__diblokir__" => {
            return Reply::text(ctx.tr("plugins.get.url_diblokir").to_string());
        }
        Err(e) => {
            return Reply::text(ctx.tr_fill("plugins.get.opsi_invalid", &[("p0", &e)]));
        }
    };

    let mut call = HttpCall::new(opsi.method, &opsi.url).terima_semua_status();
    for (k, v) in &opsi.headers {
        call = call.header(k, v);
    }
    if let Some((bytes, ct)) = opsi.body {
        call = call.raw(bytes, &ct);
    }
    if let Some(ms) = opsi.timeout_ms {
        call = call.with_timeout(ms);
    }

    let res = match ctx.http.call(&call) {
        Ok(r) => r,
        Err(e) => {
            return Reply::text(ctx.tr_fill("plugins.get.gagal", &[("p0", &e.message)]))
                .with_reaction("☢");
        }
    };

    let status = res.status;
    let mime = header_dari(&res.headers, "content-type")
        .unwrap_or("application/octet-stream")
        .split(';')
        .next()
        .unwrap_or("application/octet-stream")
        .trim()
        .to_string();
    let bytes = res.body.bytes().to_vec();
    let ukuran = format_size(bytes.len() as u64);
    let info = format!("HTTP {status} • {mime} • {ukuran}");

    match get_mime_category(&mime) {
        "image" | "gif" => {
            Reply::image(MediaSource::bytes(bytes).with_mimetype(&mime), info).with_reaction("✅")
        }
        "video" => {
            Reply::video(MediaSource::bytes(bytes).with_mimetype(&mime), info).with_reaction("✅")
        }
        "audio" => Reply::audio(MediaSource::bytes(bytes).with_mimetype(&mime)).with_reaction("✅"),
        "text" => {
            let teks = String::from_utf8_lossy(&bytes).to_string();
            if teks.chars().count() <= 3500 {
                Reply::text(format!("{info}\n\n{teks}"))
            } else {
                let ext = detect_extension(&mime);
                let nama = nama_berkas(&opsi.url, ext);
                Reply::document(MediaSource::bytes(bytes).with_mimetype(&mime), nama)
                    .with_caption(info)
                    .with_reaction("✅")
            }
        }
        _ => {
            let ext = detect_extension(&mime);
            let nama = nama_berkas(&opsi.url, ext);
            Reply::document(MediaSource::bytes(bytes).with_mimetype(&mime), nama)
                .with_caption(info)
                .with_reaction("✅")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct Stub {
        panggilan: Mutex<Vec<HttpCall>>,
        respons: Option<(u16, String, Vec<u8>)>,
        gagal: bool,
    }

    impl Stub {
        fn ok(status: u16, mime: &str, body: impl Into<Vec<u8>>) -> Arc<Stub> {
            Arc::new(Stub {
                respons: Some((status, mime.into(), body.into())),
                ..Default::default()
            })
        }
        fn offline() -> Arc<Stub> {
            Arc::new(Stub {
                gagal: true,
                ..Default::default()
            })
        }
    }

    impl oktz_plugin_api::HttpGet for Stub {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat call")
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat call")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.panggilan.lock().unwrap().push(req.clone());
            if self.gagal {
                return Err(HttpError {
                    message: "offline".into(),
                });
            }
            let (status, mime, body) =
                self.respons
                    .clone()
                    .unwrap_or((200, "text/plain".into(), Vec::new()));
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(body),
                    mimetype: Some(mime.clone()),
                },
                headers: vec![("Content-Type".into(), mime)],
            })
        }
    }

    fn run(http: Arc<Stub>, args: &[&str]) -> Reply {
        let ctx = Ctx {
            args: args.iter().map(|s| s.to_string()).collect(),
            text: args.join(" "),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            prefix: ".".into(),
            command: "get".into(),
            is_owner: true,
            http,
            ..Ctx::default()
        };
        get(ctx)
    }

    fn text_of(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    #[test]
    fn registers_with_expected_plugin_config() {
        let p = oktz_plugin_api::find("get").unwrap();
        assert_eq!(p.meta.name, "get");
        assert_eq!(p.meta.alias, ["fetch", "http", "request", "curl"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.cooldown, 0);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn detect_extension_sesuai_format() {
        assert_eq!(detect_extension("application/json"), "json");
        assert_eq!(detect_extension("text/html"), "html");
        assert_eq!(detect_extension("image/png"), "png");
        assert_eq!(detect_extension("image/jpeg"), "jpg");
        assert_eq!(detect_extension("audio/mpeg"), "mp3");
        assert_eq!(detect_extension("video/mp4"), "mp4");
        assert_eq!(detect_extension("application/pdf"), "pdf");
        assert_eq!(detect_extension("unknown/type"), "bin");
    }

    #[test]
    fn format_size_sesuai_format() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(500), "500 B");
        assert_eq!(format_size(1500), "1.46 KB");
        assert_eq!(format_size(1_048_576), "1.00 MB");
    }

    #[test]
    fn get_mime_category_sesuai_format() {
        assert_eq!(get_mime_category("image/gif"), "gif");
        assert_eq!(get_mime_category("audio/mpeg"), "audio");
        assert_eq!(get_mime_category("video/mp4"), "video");
        assert_eq!(get_mime_category("image/png"), "image");
        assert_eq!(get_mime_category("application/json"), "text");
        assert_eq!(get_mime_category("application/zip"), "document");
    }

    #[test]
    fn is_blocked_url_sesuai_format() {
        assert!(is_blocked_url("http://localhost/x"));
        assert!(is_blocked_url("http://127.0.0.1/"));
        assert!(is_blocked_url("http://169.254.169.254/"));
        assert!(!is_blocked_url("https://example.com/"));
        assert!(!is_blocked_url(""));
    }

    #[test]
    fn parse_args_json_dan_header() {
        let args: Vec<String> = [
            "https://api.example.com/x",
            "--method",
            "POST",
            "--header",
            "X-Test: 1",
            "--json",
            "{\"a\":",
            "1}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let o = parse_args(&args).unwrap();
        assert_eq!(o.method, HttpMethod::Post);
        assert_eq!(o.headers, [("X-Test".to_string(), "1".to_string())]);
        let (body, ct) = o.body.unwrap();
        assert_eq!(ct, "application/json");
        assert_eq!(String::from_utf8(body).unwrap(), "{\"a\":1}");
    }

    #[test]
    fn parse_args_menolak_url_diblokir_dan_skema_aneh() {
        let args = vec!["http://127.0.0.1/".to_string()];
        assert!(parse_args(&args).is_err());
        let args = vec!["file:///etc/passwd".to_string()];
        assert!(parse_args(&args).is_err());
    }

    #[test]
    fn get_teks_kirim_body_dan_method() {
        let http = Stub::ok(200, "application/json", b"{\"ok\":true}".to_vec());
        let r = run(
            http.clone(),
            &[
                "https://api.example.com/x",
                "--method",
                "POST",
                "--json",
                "{\"a\":1}",
            ],
        );
        let t = text_of(&r);
        assert!(t.starts_with("HTTP 200 • application/json"), "{t}");
        assert!(t.contains("{\"ok\":true}"), "{t}");
        let p = http.panggilan.lock().unwrap();
        assert_eq!(p[0].method, HttpMethod::Post);
        assert_eq!(p[0].url, "https://api.example.com/x");
        assert!(p[0].body.is_some());
    }

    #[test]
    fn get_gambar_kirim_image() {
        let http = Stub::ok(200, "image/png", b"PNGDATA".to_vec());
        let r = run(http, &["https://example.com/a"]);
        let tanpa = r.without_mutations();
        let r = match tanpa {
            Reply::Reaction { reply, .. } => reply.as_ref(),
            other => other,
        };
        match r {
            Reply::Image {
                media: Some(MediaSource::Bytes { data, .. }),
                caption,
                ..
            } => {
                assert_eq!(data.as_ref(), b"PNGDATA");
                assert!(caption.contains("HTTP 200"));
            }
            other => panic!("harus Image, dapat {other:?}"),
        }
    }

    #[test]
    fn get_offline_error() {
        let r = run(Stub::offline(), &["https://example.com/"]);
        assert!(text_of(&r).contains("offline"));
    }

    #[test]
    fn tanpa_url_bantuan() {
        let r = run(Stub::offline(), &[]);
        assert!(text_of(&r).contains("HTTP Request"));
    }
}
