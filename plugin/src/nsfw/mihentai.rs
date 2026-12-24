use oktz_plugin_api::{Ctx, Reply, plugin};
use regex::Regex;

use super::comic::{self, ChapterData, ChapterItem, Detail, Hasil};
use super::safety::{aman, host_diizinkan};
use super::web;

const BASE: &str = "https://mihentai.net";
const BRAND: &str = "Mihentai";
const REF: &str = "https://mihentai.net/";

fn host_gambar_diizinkan(url: &str) -> bool {
    let Some(sisa) = url.strip_prefix("https://") else {
        return false;
    };
    let host = sisa
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if host.is_empty() || host == "localhost" || host.ends_with(".local") {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                !(v4.is_loopback() || v4.is_private() || v4.is_unspecified() || v4.is_link_local())
            }
            std::net::IpAddr::V6(v6) => {
                !(v6.is_loopback() || v6.is_unspecified() || v6.is_unique_local())
            }
        };
    }
    host == "mihentai.net"
        || host.ends_with(".mihentai.net")
        || host.ends_with(".wp.com")
        || host.ends_with(".googleusercontent.com")
        || host.ends_with("ibb.co")
        || host.ends_with("imgbox.com")
        || host.ends_with("hozt.top")
        || host.ends_with("hozt.com")
}

fn gambar_aman(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    if l.contains("situshentai")
        || l.contains("komik-hentai.png")
        || l.contains("readerarea.svg")
        || l.contains("wp-content/themes")
        || l.contains("/avatar")
        || l.contains("favicon")
    {
        return false;
    }
    if let Ok(re) = Regex::new(r"(?i)[-_](\d{2,3})x(\d{2,3})\.") {
        if let Some(c) = re.captures(u) {
            let w = c[1].parse::<u32>().unwrap_or(999);
            let h = c[2].parse::<u32>().unwrap_or(999);
            if w < 400 || h < 400 {
                return false;
            }
        }
    }
    true
}

fn parse_list(html: &str) -> Vec<Hasil> {
    let Ok(re) = Regex::new(r#"(?is)<a[^>]+href=["']([^"']*/manga/[^"']+)["'][^>]*>(.*?)</a>"#)
    else {
        return Vec::new();
    };
    let mut out: Vec<Hasil> = Vec::new();
    for c in re.captures_iter(html) {
        let href = c.get(1).map(|m| m.as_str()).unwrap_or_default();
        if href.to_ascii_lowercase().contains("chapter") {
            continue;
        }
        let Some(url) = web::absolut(BASE, href) else {
            continue;
        };
        if !host_diizinkan(&url, &["mihentai.net"]) {
            continue;
        }
        let path = url.split(['?', '#']).next().unwrap_or(&url);
        if !Regex::new(r"(?i)/manga/[^/]+/?$")
            .ok()
            .is_some_and(|r| r.is_match(path))
        {
            continue;
        }
        if out.iter().any(|h| h.url == url) {
            continue;
        }
        let inner = c.get(2).map(|m| m.as_str()).unwrap_or_default();
        let mut title = web::decode_teks(inner);
        if title.len() < 3 {
            title = path
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("Manga")
                .replace('-', " ");
        }
        if title.len() < 3 {
            continue;
        }
        let cover = web::ekstrak_gambar_src(inner).into_iter().find_map(|u| {
            let abs = web::absolut(BASE, &u)?;
            (abs.starts_with("https://") && host_gambar_diizinkan(&abs)).then_some(abs)
        });
        let id = path
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_string();
        out.push(Hasil {
            id,
            title,
            url,
            cover,
            desc: String::new(),
        });
        if out.len() == 10 {
            break;
        }
    }
    out
}

fn parse_detail(html: &str, url: &str) -> Detail {
    let title = Regex::new(r"(?is)<h1[^>]*>(.*?)</h1>")
        .ok()
        .and_then(|re| re.captures(html))
        .map(|c| web::decode_teks(&c[1]))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Manga".to_string());
    let cover = web::ekstrak_gambar_src(html).into_iter().find_map(|u| {
        let abs = web::absolut(BASE, &u)?;
        host_diizinkan(&abs, &["mihentai.net"]).then_some(abs)
    });
    let synopsis = Regex::new(r#"(?is)<(?:div|p)[^>]+class=["'][^"']*(?:entry-content|description|sinopsis|summary__content)[^"']*["'][^>]*>(.*?)</(?:div|p)>"#)
        .ok()
        .and_then(|re| re.captures(html))
        .map(|c| web::decode_teks(&c[1]))
        .unwrap_or_else(|| "Tidak ada sinopsis.".to_string());
    let mut chapters = Vec::new();
    if let Ok(re) =
        Regex::new(r#"(?is)<a[^>]+href=["']([^"']*(?:chapter|ch-\d)[^"']*)["'][^>]*>(.*?)</a>"#)
    {
        for c in re.captures_iter(html) {
            let href = c.get(1).map(|m| m.as_str()).unwrap_or_default();
            if Regex::new(r"(?i)/manga/?$|/genres?/").is_ok_and(|r| r.is_match(href)) {
                continue;
            }
            if href.to_ascii_lowercase().contains("/manga/")
                && !href.to_ascii_lowercase().contains("chapter")
            {
                continue;
            }
            let Some(full) = web::absolut(BASE, href) else {
                continue;
            };
            if !host_diizinkan(&full, &["mihentai.net"])
                || chapters
                    .iter()
                    .any(|x: &ChapterItem| x.url == full || x.title == web::decode_teks(&c[2]))
            {
                continue;
            }
            let nama = web::decode_teks(&c[2]);
            if nama.is_empty() {
                continue;
            }
            chapters.push(ChapterItem {
                title: nama,
                url: full,
            });
        }
    }
    if chapters.is_empty()
        && let Ok(re) = Regex::new(
            r#"(?is)<a[^>]+href=["'](https?://mihentai\.net/[^"']+)["'][^>]*>([^<]{3,40})</a>"#,
        )
    {
        for c in re.captures_iter(html) {
            let full = c[1].to_string();
            if chapters.iter().any(|x| x.url == full) {
                continue;
            }
            let nama = web::decode_teks(&c[2]);
            if !nama.is_empty() {
                chapters.push(ChapterItem {
                    title: nama,
                    url: full,
                });
            }
        }
    }
    Detail {
        title,
        synopsis,
        cover,
        url: url.to_string(),
        chapters,
    }
}

fn parse_chapter(html: &str, _url: &str) -> ChapterData {
    let title = Regex::new(r"(?is)<h1[^>]*>(.*?)</h1>")
        .ok()
        .and_then(|re| re.captures(html))
        .map(|c| web::decode_teks(&c[1]))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Chapter".to_string());
    let ts = web::ekstrak_ts_reader(html);
    let mut images = Vec::new();
    if let Some(t) = ts.as_ref() {
        for u in &t.images {
            if let Some(abs) = web::absolut(BASE, u)
                && host_gambar_diizinkan(&abs)
                && gambar_aman(&abs)
                && !images.contains(&abs)
            {
                images.push(abs);
            }
        }
    }
    if images.len() < 3 {
        for u in web::ekstrak_gambar_src(html) {
            let Some(abs) = web::absolut(BASE, &u) else {
                continue;
            };
            if host_gambar_diizinkan(&abs) && gambar_aman(&abs) && !images.contains(&abs) {
                images.push(abs);
            }
        }
    }
    let series_url = Regex::new(r#"(?i)href=["'](https?://mihentai\.net/manga/[^"']+)["']"#)
        .ok()
        .and_then(|re| re.captures(html).map(|c| c[1].to_string()));
    let mut next = ts
        .as_ref()
        .and_then(|t| t.next.clone())
        .filter(|u| web::url_publik(u));
    let mut prev = ts
        .as_ref()
        .and_then(|t| t.prev.clone())
        .filter(|u| web::url_publik(u));
    ChapterData {
        title,
        images,
        next: next.take(),
        prev: prev.take(),
        manga_url: series_url,
        ..Default::default()
    }
}

fn ambil_detail(ctx: &Ctx, url: &str) -> Result<Detail, Reply> {
    let html =
        web::teks_url(ctx.http.as_ref(), url, Some(REF)).map_err(|e| comic::cari_error(ctx, &e))?;
    let d = parse_detail(&html, url);
    if d.title.trim().is_empty() || !aman(&format!("{} {}", d.title, d.synopsis)) {
        return Err(Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌"));
    }
    Ok(d)
}

fn is_series(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    Regex::new(r"(?i)/manga/[^/]+/?$")
        .ok()
        .is_some_and(|r| r.is_match(path))
}

fn ambil_chapter(ctx: &Ctx, input: &str) -> Result<ChapterData, Reply> {
    let raw = input.trim();
    let Some(mut url) = web::ambil_url(raw) else {
        return Err(Reply::text("❌ URL tidak valid.").with_reaction("❌"));
    };
    if !host_diizinkan(&url, &["mihentai.net"]) || !web::url_publik(&url) {
        return Err(Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌"));
    }
    if is_series(&url) {
        let d = ambil_detail(ctx, &url)?;
        let pilih = d
            .chapters
            .iter()
            .find(|c| c.title.to_ascii_lowercase().contains("chapter 1"))
            .or_else(|| d.chapters.last())
            .or_else(|| d.chapters.first())
            .map(|c| c.url.clone());
        let Some(ch) = pilih else {
            return Err(Reply::text("❌ Series belum punya chapter.").with_reaction("❌"));
        };
        url = ch;
    }
    let html = web::teks_url(ctx.http.as_ref(), &url, Some(REF))
        .map_err(|e| comic::cari_error(ctx, &e))?;
    let mut data = parse_chapter(&html, &url);
    if data.images.is_empty() {
        return Err(Reply::text("❌ Chapter tanpa gambar.").with_reaction("❌"));
    }
    if let Some(series) = data.manga_url.clone() {
        if let Ok(d) = ambil_detail(ctx, &series) {
            if let Some(idx) = d.chapters.iter().position(|c| c.url == url) {
                if idx + 1 < d.chapters.len() {
                    data.next = Some(d.chapters[idx + 1].url.clone());
                }
                if idx > 0 {
                    data.prev = Some(d.chapters[idx - 1].url.clone());
                }
            }
            data.manga_title = Some(d.title);
        }
    }
    Ok(data)
}

fn cari(ctx: &Ctx, q: &str) -> Reply {
    let q = q.trim();
    if q.is_empty() {
        return Reply::text(tempat_pakai(&ctx.prefix));
    }
    if !aman(q) {
        return Reply::text("❌ Query ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let url = format!(
        "{BASE}/?s={}",
        oktz_scraper::common::encode_uri_component(q)
    );
    let html = match web::teks_url(ctx.http.as_ref(), &url, Some(REF)) {
        Ok(h) => h,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    comic::balas_cari(ctx, &parse_list(&html), q, BRAND, "mh")
}

fn terbaru(ctx: &Ctx) -> Reply {
    let html = match web::teks_url(
        ctx.http.as_ref(),
        &format!("{BASE}/manga/?order=update"),
        Some(REF),
    ) {
        Ok(h) => h,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    comic::balas_cari(ctx, &parse_list(&html), "Latest", BRAND, "mh")
}

fn tempat_pakai(prefix: &str) -> String {
    format!(
        "📚 *Mihentai*\n\n\
         🔍 `{prefix}mh <query>` — cari\n\
         🆕 `{prefix}mh latest` — terbaru\n\
         ℹ️ `{prefix}mh detail <url>` — detail\n\
         📖 `{prefix}mh read <url>` — baca\n\
         📦 `{prefix}mh pdf <url>` — PDF\n\n\
         Contoh: `{prefix}mh latest`"
    )
}

#[plugin(
    name = "mihentai",
    alias = ["mh", "komikhentai"],
    category = "nsfw",
    description = "Cari, baca, dan download PDF manga Mihentai",
    usage = ".mh <query> | .mh latest | .mh detail <url> | .mh read <url> | .mh pdf <url>",
    example = ".mh latest",
    cooldown = 8,
    energi = 2,
    is_enabled = true,
    is_owner = false,
    is_premium = true,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn mihentai(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    let Some(first) = args.first() else {
        return Reply::text(tempat_pakai(&ctx.prefix));
    };
    let sub = first.to_ascii_lowercase();
    match sub.as_str() {
        "latest" | "terbaru" | "update" => terbaru(&ctx),
        "detail" | "info" => {
            let sisa = args[1..].join(" ");
            let Some(url) = web::ambil_url(&sisa) else {
                return Reply::text("❌ URL tidak valid.").with_reaction("❌");
            };
            if !host_diizinkan(&url, &["mihentai.net"]) || !web::url_publik(&url) {
                return Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌");
            }
            match ambil_detail(&ctx, &url) {
                Ok(d) => comic::balas_detail(&ctx, &d, BRAND, "mh", REF),
                Err(r) => r,
            }
        }
        "read" | "preview" | "baca" | "full" | "readfull" => {
            let sisa = args[1..].join(" ");
            match ambil_chapter(&ctx, &sisa) {
                Ok(d) => comic::balas_baca(&ctx, &d, BRAND, "mh", REF),
                Err(r) => r,
            }
        }
        "pdf" | "unduhpdf" | "downloadpdf" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📦 Pakai: {}mh pdf <url>", ctx.prefix))
            } else {
                match ambil_chapter(&ctx, &sisa) {
                    Ok(d) => comic::balas_pdf(&ctx, &d.title, &d.images, REF, BRAND, 150),
                    Err(r) => r,
                }
            }
        }
        _ => {
            let input = args.join(" ");
            if let Some(url) = web::ambil_url(&input) {
                if !host_diizinkan(&url, &["mihentai.net"]) || !web::url_publik(&url) {
                    return Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌");
                }
                if is_series(&url) {
                    match ambil_detail(&ctx, &url) {
                        Ok(d) => comic::balas_detail(&ctx, &d, BRAND, "mh", REF),
                        Err(r) => r,
                    }
                } else {
                    match ambil_chapter(&ctx, &url) {
                        Ok(d) => comic::balas_baca(&ctx, &d, BRAND, "mh", REF),
                        Err(r) => r,
                    }
                }
            } else {
                cari(&ctx, &input)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_chapter_ts_reader() {
        let html = r#"<h1>Chapter 1</h1><script>ts_reader.run({"sources":[{"source":"Server 1","images":["https://i0.wp.com/a.test/1.jpg","https://i0.wp.com/a.test/2.jpg"]}],"nextUrl":"https://mihentai.net/chapter-2"});</script>"#;
        let d = parse_chapter(html, "https://mihentai.net/chapter-1");
        assert_eq!(d.images.len(), 2);
        assert_eq!(d.next.as_deref(), Some("https://mihentai.net/chapter-2"));
    }
}
