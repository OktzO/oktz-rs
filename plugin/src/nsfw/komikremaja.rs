use oktz_plugin_api::{Ctx, Reply, plugin};
use regex::Regex;

use super::comic::{self, ChapterData, ChapterItem, Detail, Hasil};
use super::safety::{aman, host_diizinkan};
use super::web;

const BASE: &str = "https://komikremaja.art";
const BRAND: &str = "KomikRemaja";
const REF: &str = "https://komikremaja.art/";

fn parse_list(html: &str) -> Vec<Hasil> {
    let Ok(re) =
        Regex::new(r#"(?is)<a[^>]+href=["']([^"']*(?:/komik/|/series/)[^"']+)["'][^>]*>(.*?)</a>"#)
    else {
        return Vec::new();
    };
    let mut out: Vec<Hasil> = Vec::new();
    for c in re.captures_iter(html) {
        let href = c.get(1).map(|m| m.as_str()).unwrap_or_default();
        let l = href.to_ascii_lowercase();
        if l.contains("chapter") || l.contains("genre") || l.contains("tag") || l.contains("page") {
            continue;
        }
        let Some(url) = web::absolut(BASE, href) else {
            continue;
        };
        if !host_diizinkan(&url, &["komikremaja.art"]) || out.iter().any(|h| h.url == url) {
            continue;
        }
        let mut title = web::decode_teks(&c[2]);
        if title.len() < 3 {
            title = href
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("Komik")
                .replace('-', " ");
        }
        if title.len() < 3 {
            continue;
        }
        let id = url
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_string();
        out.push(Hasil {
            id,
            title,
            url,
            cover: None,
            desc: String::new(),
        });
        if out.len() == 12 {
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
        .unwrap_or_else(|| "Komik".to_string());
    let cover = web::ekstrak_gambar_src(html).into_iter().find_map(|u| {
        let abs = web::absolut(BASE, &u)?;
        host_diizinkan(&abs, &["komikremaja.art"]).then_some(abs)
    });
    let synopsis = Regex::new(r#"(?is)<(?:div|p)[^>]+class=["'][^"']*(?:entry-content|desc|description|sinopsis)[^"']*["'][^>]*>(.*?)</(?:div|p)>"#)
        .ok()
        .and_then(|re| re.captures(html))
        .map(|c| web::decode_teks(&c[1]).chars().take(400).collect())
        .unwrap_or_default();
    let mut chapters = Vec::new();
    if let Ok(re) = Regex::new(r#"(?is)<a[^>]+href=["']([^"']*chapter[^"']*)["'][^>]*>(.*?)</a>"#) {
        for c in re.captures_iter(html) {
            let Some(full) = web::absolut(BASE, c.get(1).map(|m| m.as_str()).unwrap_or_default())
            else {
                continue;
            };
            if !host_diizinkan(&full, &["komikremaja.art"])
                || chapters.iter().any(|x: &ChapterItem| x.url == full)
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
    let mut images = ts.as_ref().map(|t| t.images.clone()).unwrap_or_default();
    if images.is_empty() {
        for u in web::ekstrak_gambar_src(html) {
            let Some(abs) = web::absolut(BASE, &u) else {
                continue;
            };
            let l = abs.to_ascii_lowercase();
            if l.contains("logo")
                || l.contains("icon")
                || l.contains("banner")
                || l.contains("avatar")
                || l.contains("ads")
                || l.contains("area-iklan")
                || l.ends_with(".gif")
            {
                continue;
            }
            if !images.contains(&abs) {
                images.push(abs);
            }
        }
    }
    let mut next = ts.as_ref().and_then(|t| t.next.clone());
    let mut prev = ts.as_ref().and_then(|t| t.prev.clone());
    if (next.is_none() || prev.is_none())
        && let Ok(re) =
            Regex::new(r#"(?is)<a[^>]+href=["']([^"']*chapter[^"']*)["'][^>]*>(.*?)</a>"#)
    {
        for c in re.captures_iter(html) {
            let Some(full) = web::absolut(BASE, c.get(1).map(|m| m.as_str()).unwrap_or_default())
            else {
                continue;
            };
            let t = web::decode_teks(&c[2]).to_ascii_lowercase();
            if next.is_none()
                && (t.contains("next") || t.contains("lanjut") || t.contains("berikut"))
            {
                next = Some(full.clone());
            }
            if prev.is_none() && (t.contains("prev") || t.contains("sebelum")) {
                prev = Some(full);
            }
        }
    }
    ChapterData {
        title,
        images,
        next,
        prev,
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

fn is_chapter(url: &str) -> bool {
    url.to_ascii_lowercase().contains("chapter")
}

fn ambil_chapter(ctx: &Ctx, input: &str) -> Result<ChapterData, Reply> {
    let raw = input.trim();
    let Some(mut url) =
        web::ambil_url(raw).or_else(|| raw.starts_with('/').then(|| format!("{BASE}{raw}")))
    else {
        return Err(Reply::text("❌ URL chapter tidak valid.").with_reaction("❌"));
    };
    if !host_diizinkan(&url, &["komikremaja.art"]) || !web::url_publik(&url) {
        return Err(Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌"));
    }
    if !is_chapter(&url) {
        let d = ambil_detail(ctx, &url)?;
        let Some(first) = d.chapters.first().map(|c| c.url.clone()) else {
            return Err(Reply::text("❌ Komik belum punya chapter.").with_reaction("❌"));
        };
        url = first;
    }
    let html = web::teks_url(ctx.http.as_ref(), &url, Some(REF))
        .map_err(|e| comic::cari_error(ctx, &e))?;
    let mut data = parse_chapter(&html, &url);
    if data.images.is_empty() {
        return Err(Reply::text("❌ Chapter tanpa gambar.").with_reaction("❌"));
    }
    if let Ok(re) = Regex::new(r#"(?i)href=["'](https?://komikremaja\.art/komik/[^/"']+)"#)
        && let Some(c) = re.captures(&html)
    {
        data.manga_url = Some(c[1].to_string());
    }
    Ok(data)
}

fn cari(ctx: &Ctx, query: &str) -> Reply {
    let q = query.trim();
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
    comic::balas_cari(ctx, &parse_list(&html), q, BRAND, "kr")
}

fn terbaru(ctx: &Ctx) -> Reply {
    let html = match web::teks_url(ctx.http.as_ref(), &format!("{BASE}/"), Some(REF)) {
        Ok(h) => h,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    comic::balas_cari(ctx, &parse_list(&html), "Latest", BRAND, "kr")
}

fn tempat_pakai(prefix: &str) -> String {
    format!(
        "📚 *KomikRemaja*\n\n\
         🔍 `{prefix}kr <query>` — cari\n\
         🆕 `{prefix}kr latest` — update terbaru\n\
         📖 `{prefix}kr chapter <url>` — baca\n\
         📦 `{prefix}kr pdf <url>` — PDF\n\n\
         Contoh: `{prefix}kr latest`"
    )
}

#[plugin(
    name = "komikremaja",
    alias = ["kr", "remaja"],
    category = "nsfw",
    description = "Cari, baca, dan download PDF komik KomikRemaja",
    usage = ".kr <query> | .kr latest | .kr chapter <url> | .kr pdf <url>",
    example = ".kr latest",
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
pub fn komikremaja(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    let Some(first) = args.first() else {
        return Reply::text(tempat_pakai(&ctx.prefix));
    };
    match first.to_ascii_lowercase().as_str() {
        "latest" | "update" | "new" => terbaru(&ctx),
        "chapter" | "ch" | "baca" | "read" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📖 Pakai: {}kr chapter <url>", ctx.prefix))
            } else {
                match ambil_chapter(&ctx, &sisa) {
                    Ok(d) => comic::balas_baca(&ctx, &d, BRAND, "kr", REF),
                    Err(r) => r,
                }
            }
        }
        "pdf" | "dl" | "download" | "zip" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📦 Pakai: {}kr pdf <url>", ctx.prefix))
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
                if !host_diizinkan(&url, &["komikremaja.art"]) || !web::url_publik(&url) {
                    return Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌");
                }
                if is_chapter(&url) {
                    match ambil_chapter(&ctx, &url) {
                        Ok(d) => comic::balas_baca(&ctx, &d, BRAND, "kr", REF),
                        Err(r) => r,
                    }
                } else {
                    match ambil_detail(&ctx, &url) {
                        Ok(d) => comic::balas_detail(&ctx, &d, BRAND, "kr", REF),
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
    fn parse_ts_reader_chapter() {
        let html = r#"<h1>Ch 1</h1><script>ts_reader.run({"sources":[{"source":"Server 1","images":["https://cdn.test/1.jpg","https://cdn.test/2.jpg"]}],"nextUrl":"https://komikremaja.art/chapter-2"});</script>"#;
        let d = parse_chapter(html, "https://komikremaja.art/chapter-1");
        assert_eq!(d.images.len(), 2);
        assert_eq!(d.next.as_deref(), Some("https://komikremaja.art/chapter-2"));
    }
}
