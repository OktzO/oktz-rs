use std::collections::BTreeMap;

use oktz_plugin_api::kartu::{KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, HttpCall, MediaSource, Reply, plugin};
use regex::Regex;

use super::comic::{self, Hasil};
use super::safety::aman;
use super::web;

const BASE: &str = "https://rule34video.com";
const REF: &str = "https://rule34video.com/";
const UA: &str = "Mozilla/5.0 (Android 14; Mobile; rv:125.0) Gecko/125.0 Firefox/125.0";
const BATAS_BYTE: usize = 25 * 1024 * 1024;

#[derive(Default)]
struct Meta {
    id: String,
    title: String,
    page_url: String,
    thumb: Option<String>,
    qualities: BTreeMap<String, String>,
    available: Vec<String>,
}

fn thumb_url(id: &str) -> String {
    let n = id.parse::<u64>().unwrap_or(0);
    let folder = (n / 1000) * 1000;
    format!("{BASE}/contents/videos_screenshots/{folder}/{id}/preview.jpg")
}

fn sanitize_query(raw: &str) -> String {
    let re = Regex::new(r#"[\"'`´“”‘’!?.,;:()\[\]{}<>@#$%^&*+=|\\/]"#).ok();
    let s = re
        .map(|r| {
            r.replace_all(raw.trim().to_lowercase().as_str(), " ")
                .to_string()
        })
        .unwrap_or_else(|| raw.trim().to_lowercase());
    let s = s.split_whitespace().collect::<Vec<_>>().join("-");
    let re2 = Regex::new(r"-+").ok();
    re2.map(|r| r.replace_all(&s, "-").trim_matches('-').to_string())
        .unwrap_or(s)
}

fn parse_list(html: &str) -> Vec<Hasil> {
    let Ok(re) =
        Regex::new(r#"(?is)href=["'](?:https?://rule34video\.com)?(/video/(\d+)/([^"'/]+))/?["']"#)
    else {
        return Vec::new();
    };
    let mut out: Vec<Hasil> = Vec::new();
    for c in re.captures_iter(html) {
        let id = c[2].to_string();
        if out.iter().any(|h| h.id == id) {
            continue;
        }
        let slug = c[1].to_string();
        let title = web::decode_teks(&c[3].replace('-', " "));
        out.push(Hasil {
            id: id.clone(),
            title,
            url: format!("{BASE}{slug}/"),
            cover: Some(thumb_url(&id)),
            desc: String::new(),
        });
    }
    out
}

fn cookie_dari(res: &oktz_plugin_api::HttpResponse) -> String {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in &res.headers {
        if k.eq_ignore_ascii_case("set-cookie")
            && let Some(pair) = v.split(';').next()
            && let Some((name, val)) = pair.split_once('=')
        {
            map.insert(name.trim().to_string(), val.trim().to_string());
        }
    }
    map.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn fetch_html(ctx: &Ctx, url: &str, cookie: &mut String) -> Result<String, String> {
    let mut req = HttpCall::get(url)
        .header("User-Agent", UA)
        .header(
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .header("Accept-Language", "en-US,en;q=0.9,id;q=0.8")
        .header("Referer", REF)
        .with_timeout(30_000);
    if !cookie.is_empty() {
        req = req.header("Cookie", cookie.clone());
    }
    let res = web::minta_semua(ctx.http.as_ref(), &req)?;
    let c = cookie_dari(&res);
    if !c.is_empty() {
        *cookie = c;
    }
    if res.status == 403 {
        let home_req = HttpCall::get(format!("{BASE}/"))
            .header("User-Agent", UA)
            .header("Referer", "https://www.google.com/")
            .with_timeout(25_000);
        if let Ok(home) = web::minta_semua(ctx.http.as_ref(), &home_req) {
            let c = cookie_dari(&home);
            if !c.is_empty() {
                *cookie = c;
            }
        }
        let mut retry = HttpCall::get(url)
            .header("User-Agent", UA)
            .header("Referer", REF)
            .with_timeout(30_000);
        if !cookie.is_empty() {
            retry = retry.header("Cookie", cookie.clone());
        }
        return web::minta(ctx.http.as_ref(), &retry).map(|r| r.text());
    }
    if res.status >= 400 {
        return Err(format!("HTTP {}", res.status));
    }
    Ok(res.text())
}

fn daftar(ctx: &Ctx, query: &str) -> Result<Vec<Hasil>, String> {
    let q = sanitize_query(query);
    let mut cookie = String::new();
    if q.is_empty() {
        let html = fetch_html(ctx, &format!("{BASE}/"), &mut cookie)?;
        let list = parse_list(&html);
        return if list.is_empty() {
            Err("Nggak nemu video di homepage.".into())
        } else {
            Ok(list)
        };
    }
    let mut last = String::new();
    for kandidat in [q.clone(), q.split('-').next().unwrap_or("").to_string()] {
        if kandidat.is_empty() || kandidat == last {
            continue;
        }
        last = kandidat.clone();
        let url = format!("{BASE}/search/{kandidat}/");
        match fetch_html(ctx, &url, &mut cookie) {
            Ok(html) => {
                let list = parse_list(&html);
                if !list.is_empty() {
                    return Ok(list);
                }
            }
            Err(e) => last = e,
        }
    }
    Err(format!(
        "Nggak nemu video untuk \"{query}\". Coba kata lebih pendek."
    ))
}

fn meta_of(ctx: &Ctx, id: &str, slug_hint: Option<&str>) -> Result<Meta, String> {
    let mut p = slug_hint
        .map(str::to_string)
        .unwrap_or_else(|| format!("/video/{id}/"));
    if !p.starts_with('/') {
        p.insert(0, '/');
    }
    if !p.ends_with('/') {
        p.push('/');
    }
    let page_url = format!("{BASE}{p}");
    let mut cookie = String::new();
    let html = fetch_html(ctx, &page_url, &mut cookie)?;
    let title = Regex::new(r#"(?is)og:title["']\s+content=["']([^"']+)"#)
        .ok()
        .and_then(|re| re.captures(&html).map(|c| web::decode_teks(&c[1])))
        .or_else(|| {
            Regex::new(r#"(?is)<title>(.*?)</title>"#)
                .ok()
                .and_then(|re| re.captures(&html).map(|c| web::decode_teks(&c[1])))
        })
        .map(|s| {
            Regex::new(r"(?i)\s*[-|–]\s*Rule34.*$")
                .ok()
                .map(|re| re.replace(&s, "").to_string())
                .unwrap_or(s)
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Video {id}"));
    let thumb = Regex::new(r#"(?is)og:image["']\s+content=["']([^"']+)"#)
        .ok()
        .and_then(|re| re.captures(&html).map(|c| c[1].to_string()))
        .or_else(|| Some(thumb_url(id)))
        .filter(|u| web::url_publik(u));
    let mut qualities = BTreeMap::new();
    let mut available = Vec::new();
    if let Ok(re) = Regex::new(
        r#"(?i)https://rule34video\.com/get_file/[^"'\s\\]+?(\d+)_(360|480p?|720p?)\.mp4/?\?[^"'\s\\]*v-acctoken=[^"'\s\\]+"#,
    ) {
        for c in re.captures_iter(&html) {
            let mut full = c[0].replace("\\'", "").replace("\\\"", "");
            if full.ends_with(',') || full.ends_with(')') {
                full.pop();
            }
            let q = c[2].trim_end_matches('p').to_string();
            if !qualities.contains_key(&q) {
                qualities.insert(q.clone(), full);
                available.push(q);
            }
        }
    }
    if available.is_empty() {
        for q in ["720", "480", "360"] {
            if let Ok(re) = Regex::new(&format!(
                r#"(?i)https://rule34video\.com/get_file/[^"'\s]+?_{q}p?\.mp4[^"'\s]*"#
            )) {
                if let Some(m) = re.find(&html) {
                    qualities.insert(q.to_string(), m.as_str().to_string());
                    available.push(q.to_string());
                }
            }
        }
    }
    let urutan = ["720", "480", "360"];
    available.sort_by_key(|q| urutan.iter().position(|x| x == q).unwrap_or(99));
    if available.is_empty() {
        return Err("Gagal nemu link MP4 di halaman video.".into());
    }
    Ok(Meta {
        id: id.to_string(),
        title,
        page_url,
        thumb,
        qualities,
        available,
    })
}

fn pratinjau(ctx: &Ctx, meta: &Meta, next: Option<&str>, query: &str, note: &str) -> Reply {
    if !aman(&meta.title) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let body = format!(
        "🔞 *Rule34Video*\n{note}\n\n*{}*\n🆔 `{}`\n🔗 {}\n\n_Pilih kualitas di tombol_",
        meta.title, meta.id, meta.page_url
    );
    let header = KartuHeader::baru()
        .judul("🔞 Rule34Video")
        .subjudul(meta.title.clone())
        .media(
            meta.thumb
                .as_deref()
                .and_then(comic::url_gambar)
                .map(MediaSource::url)
                .unwrap_or_else(super::api::gambar_placeholder),
        );
    let mut kartu = Reply::interactive(body)
        .with_header(header)
        .with_footer("R34Video • pilih kualitas / Lanjut");
    let suffix = if query.trim().is_empty() {
        String::new()
    } else {
        format!(" {}", query.trim())
    };
    if let Some(next) = next {
        kartu = kartu.with_button(Tombol::balas_cepat(
            "▶️ Lanjut",
            format!("{prefix}r34v {next}{suffix}", prefix = ctx.prefix),
        ));
    }
    for q in meta.available.iter().take(3) {
        kartu = kartu.with_button(Tombol::balas_cepat(
            format!("📥 {q}p"),
            format!("{prefix}r34v get {} {q}", meta.id, prefix = ctx.prefix),
        ));
    }
    kartu = kartu.with_button(Tombol::balas_cepat(
        "🎲 Random",
        format!("{prefix}r34v random", prefix = ctx.prefix),
    ));
    kartu.with_reaction("✅")
}

fn kirim(ctx: &Ctx, id: &str, quality: &str, slug: Option<&str>) -> Reply {
    let meta = match meta_of(ctx, id, slug) {
        Ok(m) => m,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    if !aman(&meta.title) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let q = quality.trim().trim_end_matches('p');
    let url = meta
        .qualities
        .get(q)
        .or_else(|| meta.qualities.get("480"))
        .or_else(|| meta.qualities.get("360"))
        .or_else(|| meta.qualities.get("720"))
        .cloned();
    let Some(url) = url else {
        return Reply::text("❌ Quality nggak tersedia.").with_reaction("❌");
    };
    if !web::url_publik(&url) {
        return Reply::text("❌ URL video tidak valid.").with_reaction("❌");
    }
    let req = HttpCall::get(&url)
        .header("User-Agent", UA)
        .header("Accept", "*/*")
        .header("Referer", meta.page_url.clone())
        .with_timeout(90_000);
    let res = match web::minta_semua(ctx.http.as_ref(), &req) {
        Ok(r) => r,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    if res.status >= 400 {
        return comic::cari_error(ctx, &format!("HTTP {}", res.status));
    }
    let data = res.body.bytes().to_vec();
    if data.len() > BATAS_BYTE {
        return Reply::text(format!(
            "❌ File terlalu besar (>{} MB). Coba 360p.",
            BATAS_BYTE / 1048576
        ))
        .with_reaction("❌");
    }
    let caption = format!(
        "🎬 *{}*\n\n🆔 `{}`\n📺 *{q}p*\n🔗 {}\n\n_r34video_",
        meta.title, meta.id, meta.page_url
    );
    let nama = format!("{}_{}p.mp4", comic::nama_file_aman(&meta.title), q);
    Reply::document(MediaSource::bytes(data).with_mimetype("video/mp4"), nama)
        .with_caption(caption)
        .with_reaction("✅")
}

fn random(ctx: &Ctx, query: &str) -> Reply {
    let list = match daftar(ctx, query) {
        Ok(l) => l,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    use rand::RngExt;
    let idx = rand::rng().random_range(0..list.len());
    let item = &list[idx];
    match meta_of(ctx, &item.id, Some(item.url.trim_start_matches(BASE))) {
        Ok(meta) => pratinjau(
            ctx,
            &meta,
            None,
            query,
            if query.trim().is_empty() {
                "🎲 Random"
            } else {
                "🎲 Random dari query"
            },
        ),
        Err(e) => comic::cari_error(ctx, &e),
    }
}

#[plugin(
    name = "r34v",
    alias = ["r34videosite", "r34vd"],
    category = "nsfw",
    description = "Preview dan download video Rule34Video",
    usage = ".r34v | .r34v <query> | .r34v random | .r34v <id> | .r34v get <id> <360|480|720>",
    example = ".r34v tifa",
    cooldown = 10,
    energi = 3,
    is_enabled = true,
    is_owner = false,
    is_premium = true,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn r34v(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    if let Some(first) = args.first() {
        let l = first.to_ascii_lowercase();
        if matches!(l.as_str(), "get" | "dl" | "play" | "download") {
            let Some(id) = args
                .get(1)
                .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
            else {
                return Reply::text(format!(
                    "❌ Pakai: {}r34v get <id> <360|480|720>",
                    ctx.prefix
                ))
                .with_reaction("❌");
            };
            let q = args.get(2).map(String::as_str).unwrap_or("480");
            return kirim(&ctx, id, q, None);
        }
        if l == "random" {
            let query = args[1..].join(" ");
            return random(&ctx, &query);
        }
        if first.chars().all(|c| c.is_ascii_digit()) {
            let id = first.clone();
            let query = args[1..].join(" ");
            if let Ok(list) = daftar(&ctx, &query) {
                let idx = list.iter().position(|h| h.id == id);
                let next = idx.and_then(|i| list.get(i + 1)).map(|h| h.id.clone());
                let slug = idx.map(|i| list[i].url.trim_start_matches(BASE).to_string());
                return match meta_of(&ctx, &id, slug.as_deref()) {
                    Ok(meta) => pratinjau(&ctx, &meta, next.as_deref(), &query, "▶️ Preview"),
                    Err(e) => comic::cari_error(&ctx, &e),
                };
            }
            return match meta_of(&ctx, &id, None) {
                Ok(meta) => pratinjau(&ctx, &meta, None, "", "▶️ Preview"),
                Err(e) => comic::cari_error(&ctx, &e),
            };
        }
    }
    let query = args.join(" ");
    if !query.trim().is_empty() && !aman(&query) {
        return Reply::text("❌ Query ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let list = match daftar(&ctx, &query) {
        Ok(l) => l,
        Err(e) => return comic::cari_error(&ctx, &e),
    };
    let first = &list[0];
    let next = list.get(1).map(|h| h.id.clone());
    let note = if query.trim().is_empty() {
        "🎲 Latest".to_string()
    } else {
        format!("🔎 Search: {query}")
    };
    match meta_of(&ctx, &first.id, Some(first.url.trim_start_matches(BASE))) {
        Ok(meta) => pratinjau(&ctx, &meta, next.as_deref(), &query, &note),
        Err(e) => comic::cari_error(&ctx, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_list_dan_sanitize() {
        let html = r#"<a href="https://rule34video.com/video/4785938/tifa-lockhart/">Tifa</a>"#;
        let list = parse_list(html);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "4785938");
        assert_eq!(list[0].title, "tifa lockhart");
        assert_eq!(sanitize_query("  Tifa!! Lockhart "), "tifa-lockhart");
    }
}
