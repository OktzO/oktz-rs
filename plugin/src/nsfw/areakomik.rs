use oktz_plugin_api::{Ctx, Reply, plugin};
use regex::Regex;

use super::comic::{self, ChapterData, ChapterItem, Detail, Hasil};
use super::safety::{aman, host_diizinkan};
use super::web;

const BASE: &str = "https://areakomik.com";
const BRAND: &str = "AreaKomik";
const REF: &str = "https://areakomik.com/";

fn bersih_gambar(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    if l.contains("logo")
        || l.contains("icon")
        || l.contains("banner")
        || l.contains("avatar")
        || l.contains("ads")
        || l.contains("gravatar")
        || l.contains("themes")
        || l.contains(".svg")
        || l.contains("areakomik-chp")
    {
        return false;
    }
    l.contains(".jpg")
        || l.contains(".jpeg")
        || l.contains(".png")
        || l.contains(".webp")
        || l.contains("gudangkomik")
        || l.contains("cdn")
}

fn parse_list(html: &str) -> Vec<Hasil> {
    let Ok(re) = Regex::new(r#"(?is)<a[^>]+href=["']([^"']*/series/[^"']+)["'][^>]*>(.*?)</a>"#)
    else {
        return Vec::new();
    };
    let mut out: Vec<Hasil> = Vec::new();
    for c in re.captures_iter(html) {
        let href = c.get(1).map(|m| m.as_str()).unwrap_or_default();
        if href.trim_end_matches('/').ends_with("/series") {
            continue;
        }
        let Some(url) = web::absolut(BASE, href) else {
            continue;
        };
        if !host_diizinkan(&url, &["areakomik.com"]) || out.iter().any(|h| h.url == url) {
            continue;
        }
        let mut title = web::decode_teks(&c[2]);
        if title.len() < 3 {
            title = href
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("Series")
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
        .unwrap_or_else(|| "Series".to_string());
    let cover = web::ekstrak_gambar_src(html).into_iter().find_map(|u| {
        let abs = web::absolut(BASE, &u)?;
        host_diizinkan(&abs, &["areakomik.com"]).then_some(abs)
    });
    let synopsis = Regex::new(r#"(?is)<(?:div|p)[^>]+class=["'][^"']*(?:description|synopsis|series-desc|entry-content)[^"']*["'][^>]*>(.*?)</(?:div|p)>"#)
        .ok()
        .and_then(|re| re.captures(html))
        .map(|c| {
            let s = web::decode_teks(&c[1]);
            s.chars().take(400).collect()
        })
        .unwrap_or_default();
    let mut chapters = Vec::new();
    if let Ok(re) = Regex::new(r#"(?is)<a[^>]+href=["']([^"']*/chapter/[^"']+)["'][^>]*>(.*?)</a>"#)
    {
        for c in re.captures_iter(html) {
            let Some(full) = web::absolut(BASE, c.get(1).map(|m| m.as_str()).unwrap_or_default())
            else {
                continue;
            };
            if !host_diizinkan(&full, &["areakomik.com"])
                || chapters.iter().any(|x: &ChapterItem| x.url == full)
            {
                continue;
            }
            let mut nama = web::decode_teks(&c[2]);
            if nama.len() < 2 {
                nama = full
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or("Chapter")
                    .replace('-', " ");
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
        .unwrap_or_else(|| "Chapter".to_string());
    let mut images = Vec::new();
    for u in web::ekstrak_gambar_src(html) {
        let Some(abs) = web::absolut(BASE, &u) else {
            continue;
        };
        if !bersih_gambar(&abs) || images.contains(&abs) {
            continue;
        }
        images.push(abs);
    }
    let mut next = None;
    let mut prev = None;
    if let Ok(re) = Regex::new(r#"(?is)<a[^>]+href=["']([^"']*/chapter/[^"']+)["'][^>]*>(.*?)</a>"#)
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

fn is_series(url: &str) -> bool {
    url.contains("/series/")
}

fn is_chapter(url: &str) -> bool {
    url.contains("/chapter/")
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

fn ambil_chapter(ctx: &Ctx, input: &str) -> Result<ChapterData, Reply> {
    let raw = input.trim();
    let Some(mut url) =
        web::ambil_url(raw).or_else(|| (raw.starts_with('/')).then(|| format!("{BASE}{raw}")))
    else {
        return Err(Reply::text("❌ URL chapter tidak valid.").with_reaction("❌"));
    };
    if !host_diizinkan(&url, &["areakomik.com"]) || !web::url_publik(&url) {
        return Err(Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌"));
    }
    if is_series(&url) {
        let d = ambil_detail(ctx, &url)?;
        let Some(first) = d.chapters.first().map(|c| c.url.clone()) else {
            return Err(Reply::text("❌ Series belum punya chapter.").with_reaction("❌"));
        };
        url = first;
    }
    if !is_chapter(&url) {
        return Err(Reply::text("❌ URL chapter tidak valid.").with_reaction("❌"));
    }
    let html = web::teks_url(ctx.http.as_ref(), &url, Some(REF))
        .map_err(|e| comic::cari_error(ctx, &e))?;
    let mut data = parse_chapter(&html, &url);
    if let Some(manga) = Regex::new(r#"(?i)(https?://areakomik\.com/series/[^/"']+)"#)
        .ok()
        .and_then(|re| re.find(&html).map(|m| m.as_str().to_string()))
    {
        data.manga_url = Some(manga);
    }
    if data.images.is_empty() {
        return Err(Reply::text("❌ Chapter tanpa gambar.").with_reaction("❌"));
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
    comic::balas_cari(ctx, &parse_list(&html), q, BRAND, "ak")
}

fn terbaru(ctx: &Ctx) -> Reply {
    let html = match web::teks_url(ctx.http.as_ref(), &format!("{BASE}/"), Some(REF)) {
        Ok(h) => h,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    comic::balas_cari(ctx, &parse_list(&html), "Latest", BRAND, "ak")
}

fn tempat_pakai(prefix: &str) -> String {
    format!(
        "📚 *AreaKomik*\n\n\
         🔍 `{prefix}ak <query>` — cari\n\
         🆕 `{prefix}ak latest` — update terbaru\n\
         📖 `{prefix}ak chapter <url>` — baca\n\
         📦 `{prefix}ak pdf <url>` — PDF\n\n\
         Contoh: `{prefix}ak one piece`"
    )
}

#[plugin(
    name = "areakomik",
    alias = ["ak", "areak"],
    category = "nsfw",
    description = "Cari, baca, dan download PDF komik AreaKomik",
    usage = ".ak <query> | .ak latest | .ak chapter <url> | .ak pdf <url>",
    example = ".ak latest",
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
pub fn areakomik(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    let Some(first) = args.first() else {
        return Reply::text(tempat_pakai(&ctx.prefix));
    };
    let sub = first.to_ascii_lowercase();
    match sub.as_str() {
        "latest" | "update" | "new" => terbaru(&ctx),
        "chapter" | "ch" | "baca" | "read" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📖 Pakai: {}ak chapter <url>", ctx.prefix))
            } else {
                match ambil_chapter(&ctx, &sisa) {
                    Ok(d) => comic::balas_baca(&ctx, &d, BRAND, "ak", REF),
                    Err(r) => r,
                }
            }
        }
        "pdf" | "dl" | "download" | "zip" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📦 Pakai: {}ak pdf <url>", ctx.prefix))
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
                if !host_diizinkan(&url, &["areakomik.com"]) || !web::url_publik(&url) {
                    return Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌");
                }
                if is_chapter(&url) {
                    match ambil_chapter(&ctx, &url) {
                        Ok(d) => comic::balas_baca(&ctx, &d, BRAND, "ak", REF),
                        Err(r) => r,
                    }
                } else {
                    match ambil_detail(&ctx, &url) {
                        Ok(d) => comic::balas_detail(&ctx, &d, BRAND, "ak", REF),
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
    fn parse_series_dan_chapter() {
        let html = r#"<h1>Judul Satu</h1><div class="description">Sinopsis <b>tes</b></div><a href="/chapter/1">Chapter 1</a>"#;
        let d = parse_detail(html, "https://areakomik.com/series/satu");
        assert_eq!(d.title, "Judul Satu");
        assert_eq!(d.synopsis, "Sinopsis tes");
        assert_eq!(d.chapters.len(), 1);
        let ch = parse_chapter(
            r#"<img data-src="/img/1.jpg"><img src="/logo.png"><a href="/chapter/2">Next</a>"#,
            "https://areakomik.com/chapter/1",
        );
        assert_eq!(ch.images, vec!["https://areakomik.com/img/1.jpg"]);
        assert_eq!(ch.next.as_deref(), Some("https://areakomik.com/chapter/2"));
    }
}
