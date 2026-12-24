use oktz_plugin_api::{Ctx, Reply, plugin};
use regex::Regex;

use super::comic::{self, ChapterData, ChapterItem, Detail, Hasil};
use super::safety::{aman, host_diizinkan};
use super::web;

const BASE: &str = "https://leermanhwa18.com";
const BRAND: &str = "LeerManhwa18";
const REF: &str = "https://leermanhwa18.com/";

fn parse_list(html: &str) -> Vec<Hasil> {
    let Ok(re) = Regex::new(r#"(?is)<a[^>]+href=["']([^"']*/manhwa/[^"']+)["'][^>]*>(.*?)</a>"#)
    else {
        return Vec::new();
    };
    let mut out: Vec<Hasil> = Vec::new();
    for c in re.captures_iter(html) {
        let href = c.get(1).map(|m| m.as_str()).unwrap_or_default();
        let Some(url) = web::absolut(BASE, href) else {
            continue;
        };
        if !host_diizinkan(&url, &["leermanhwa18.com"])
            || url.to_ascii_lowercase().contains("capitulo")
        {
            continue;
        }
        let path = url.split(['?', '#']).next().unwrap_or(&url);
        if !Regex::new(r"(?i)/manhwa/[^/]+/?$")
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
        if title.len() < 2 {
            title = Regex::new(r#"(?is)alt=["']([^"']+)["']"#)
                .ok()
                .and_then(|re| re.captures(inner))
                .map(|c| web::decode_teks(&c[1]))
                .unwrap_or_default();
        }
        if title.len() < 2 {
            title = path
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("Manhwa")
                .replace('-', " ");
        }
        if title.len() < 2 {
            continue;
        }
        let cover = web::ekstrak_gambar_src(inner)
            .into_iter()
            .next()
            .and_then(|u| {
                let abs = web::absolut(BASE, &u)?;
                host_diizinkan(&abs, &["leermanhwa18.com"]).then_some(abs)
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
        .unwrap_or_else(|| "Manhwa".to_string());
    let cover = web::ekstrak_gambar_src(html).into_iter().find_map(|u| {
        let abs = web::absolut(BASE, &u)?;
        host_diizinkan(&abs, &["leermanhwa18.com"]).then_some(abs)
    });
    let synopsis = Regex::new(r#"(?is)<(?:div|p)[^>]+class=["'][^"']*(?:description|sinopsis|summary|desc)[^"']*["'][^>]*>(.*?)</(?:div|p)>"#)
        .ok()
        .and_then(|re| re.captures(html))
        .map(|c| web::decode_teks(&c[1]))
        .unwrap_or_else(|| "Sin sinopsis.".to_string());
    let mut chapters = Vec::new();
    if let Ok(re) = Regex::new(r#"(?is)<a[^>]+href=["']([^"']*capitulo[^"']*)["'][^>]*>(.*?)</a>"#)
    {
        for c in re.captures_iter(html) {
            let Some(full) = web::absolut(BASE, c.get(1).map(|m| m.as_str()).unwrap_or_default())
            else {
                continue;
            };
            if !host_diizinkan(&full, &["leermanhwa18.com"])
                || chapters.iter().any(|x: &ChapterItem| x.url == full)
            {
                continue;
            }
            let nama = web::decode_teks(&c[2]);
            chapters.push(ChapterItem {
                title: if nama.is_empty() {
                    "Capítulo".into()
                } else {
                    nama
                },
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
    let title = Regex::new(r"(?is)<h[12][^>]*>(.*?)</h[12]>")
        .ok()
        .and_then(|re| re.captures(html))
        .map(|c| web::decode_teks(&c[1]))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Capítulo".to_string());
    let mut images = Vec::new();
    for u in web::ekstrak_gambar_src(html) {
        let Some(abs) = web::absolut(BASE, &u) else {
            continue;
        };
        let l = abs.to_ascii_lowercase();
        if l.contains("logo")
            || l.contains("banner")
            || l.contains("avatar")
            || l.contains("icon")
            || l.ends_with(".gif")
        {
            continue;
        }
        let ok_host = l.contains("leermanhwa18.com/online/")
            || l.contains("img") && l.contains("leermanhwa18.com")
            || l.contains("/online/");
        let ext =
            l.contains(".jpg") || l.contains(".jpeg") || l.contains(".png") || l.contains(".webp");
        if !(ok_host || ext) {
            continue;
        }
        if !images.contains(&abs) {
            images.push(abs);
        }
    }
    if images.len() < 2
        && let Ok(re) = Regex::new(
            r#"(?i)https?://img\d*\.leermanhwa18\.com/online/[^"'\s>]+\.(?:jpe?g|png|webp)"#,
        )
    {
        for m in re.find_iter(html) {
            if !images.contains(&m.as_str().to_string()) {
                images.push(m.as_str().to_string());
            }
        }
    }
    let series_url = Regex::new(r#"(?i)href=["'](https?://leermanhwa18\.com/manhwa/[^"']+)["']"#)
        .ok()
        .and_then(|re| re.captures(html).map(|c| c[1].to_string()));
    let mut next = None;
    let mut prev = None;
    if let Ok(re) = Regex::new(r#"(?is)<a[^>]+href=["']([^"']*capitulo[^"']*)["'][^>]*>(.*?)</a>"#)
    {
        for c in re.captures_iter(html) {
            let Some(full) = web::absolut(BASE, c.get(1).map(|m| m.as_str()).unwrap_or_default())
            else {
                continue;
            };
            let t = web::decode_teks(&c[2]).to_ascii_lowercase();
            if next.is_none()
                && (t.contains("siguiente") || t.contains("next") || t.starts_with("sig"))
            {
                next = Some(full.clone());
            }
            if prev.is_none()
                && (t.contains("anterior") || t.contains("prev") || t.starts_with("ant"))
            {
                prev = Some(full);
            }
        }
    }
    if (next.is_none() || prev.is_none() || series_url.is_some()) && series_url.is_none() {
        let _ = &mut next;
    }
    ChapterData {
        title,
        images,
        next,
        prev,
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
    Regex::new(r"(?i)/manhwa/[^/]+/?$")
        .ok()
        .is_some_and(|r| r.is_match(path))
}

fn ambil_chapter(ctx: &Ctx, input: &str) -> Result<ChapterData, Reply> {
    let raw = input.trim();
    let Some(mut url) = web::ambil_url(raw) else {
        return Err(Reply::text("❌ URL no válida.").with_reaction("❌"));
    };
    if !host_diizinkan(&url, &["leermanhwa18.com"]) || !web::url_publik(&url) {
        return Err(Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌"));
    }
    let mut series_detail: Option<Detail> = None;
    if is_series(&url) {
        let d = ambil_detail(ctx, &url)?;
        let Some(first) = d.chapters.first().map(|c| c.url.clone()) else {
            return Err(Reply::text("❌ Manhwa belum punya chapter.").with_reaction("❌"));
        };
        series_detail = Some(d);
        url = first;
    }
    let html = web::teks_url(ctx.http.as_ref(), &url, Some(REF))
        .map_err(|e| comic::cari_error(ctx, &e))?;
    let mut data = parse_chapter(&html, &url);
    if data.images.is_empty() {
        return Err(Reply::text("❌ Chapter tanpa gambar.").with_reaction("❌"));
    }
    if let Some(series) = data.manga_url.as_deref() {
        if let Ok(d) = ambil_detail(ctx, series) {
            let chapters = &d.chapters;
            if let Some(idx) = chapters.iter().position(|c| c.url == url) {
                let newest_first = chapters.len() > 1
                    && chapter_no(&chapters[0].url)
                        .zip(chapter_no(&chapters[chapters.len() - 1].url))
                        .is_some_and(|(a, b)| a > b);
                if newest_first {
                    if idx > 0 {
                        data.next = Some(chapters[idx - 1].url.clone());
                    }
                    if idx + 1 < chapters.len() {
                        data.prev = Some(chapters[idx + 1].url.clone());
                    }
                } else {
                    if idx + 1 < chapters.len() {
                        data.next = Some(chapters[idx + 1].url.clone());
                    }
                    if idx > 0 {
                        data.prev = Some(chapters[idx - 1].url.clone());
                    }
                }
            }
            data.manga_title = Some(d.title);
        }
    } else if let Some(d) = series_detail {
        data.manga_url = Some(d.url);
        data.manga_title = Some(d.title);
    }
    Ok(data)
}

fn chapter_no(url: &str) -> Option<f64> {
    let re = Regex::new(r"(?i)capitulo-([\d.]+)").ok()?;
    let c = re.captures(url)?;
    c[1].parse().ok()
}

fn cari(ctx: &Ctx, q: &str) -> Reply {
    let q = q.trim();
    if q.is_empty() {
        return Reply::text(tempat_pakai(&ctx.prefix));
    }
    if !aman(q) {
        return Reply::text("❌ Query ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let enc = oktz_scraper::common::encode_uri_component(q);
    for url in [
        format!("{BASE}/biblioteca/?s={enc}"),
        format!("{BASE}/?s={enc}"),
    ] {
        if let Ok(html) = web::teks_url(ctx.http.as_ref(), &url, Some(REF)) {
            let hasil = parse_list(&html);
            if !hasil.is_empty() {
                return comic::balas_cari(ctx, &hasil, q, BRAND, "lm18");
            }
        }
    }
    Reply::text(format!("⚠️ Tidak ada hasil untuk *{q}*.")).with_reaction("❌")
}

fn terbaru(ctx: &Ctx) -> Reply {
    let html = match web::teks_url(
        ctx.http.as_ref(),
        &format!("{BASE}/biblioteca/?order=latest"),
        Some(REF),
    ) {
        Ok(h) => h,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    let hasil = parse_list(&html);
    comic::balas_cari(ctx, &hasil, "Latest", BRAND, "lm18")
}

fn tempat_pakai(prefix: &str) -> String {
    format!(
        "📚 *LeerManhwa18*\n\n\
         🔍 `{prefix}lm18 <query>` — cari\n\
         🆕 `{prefix}lm18 latest` — terbaru\n\
         ℹ️ `{prefix}lm18 detail <url>` — detail\n\
         📖 `{prefix}lm18 read <url>` — baca\n\
         📦 `{prefix}lm18 pdf <url>` — PDF\n\n\
         Contoh: `{prefix}lm18 latest`"
    )
}

#[plugin(
    name = "leermanhwa18",
    alias = ["lm18", "leermanhwa"],
    category = "nsfw",
    description = "Cari, baca, dan download PDF manhwa LeerManhwa18",
    usage = ".lm18 <query> | .lm18 latest | .lm18 detail <url> | .lm18 read <url> | .lm18 pdf <url>",
    example = ".lm18 latest",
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
pub fn leermanhwa18(ctx: Ctx) -> Reply {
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
                return Reply::text("❌ URL no válida.").with_reaction("❌");
            };
            if !host_diizinkan(&url, &["leermanhwa18.com"]) || !web::url_publik(&url) {
                return Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌");
            }
            match ambil_detail(&ctx, &url) {
                Ok(d) => comic::balas_detail(&ctx, &d, BRAND, "lm18", REF),
                Err(r) => r,
            }
        }
        "read" | "preview" | "baca" | "full" | "readfull" => {
            let sisa = args[1..].join(" ");
            match ambil_chapter(&ctx, &sisa) {
                Ok(d) => comic::balas_baca(&ctx, &d, BRAND, "lm18", REF),
                Err(r) => r,
            }
        }
        "pdf" | "unduhpdf" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📦 Pakai: {}lm18 pdf <url>", ctx.prefix))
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
                if !host_diizinkan(&url, &["leermanhwa18.com"]) || !web::url_publik(&url) {
                    return Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌");
                }
                if is_series(&url) {
                    match ambil_detail(&ctx, &url) {
                        Ok(d) => comic::balas_detail(&ctx, &d, BRAND, "lm18", REF),
                        Err(r) => r,
                    }
                } else {
                    match ambil_chapter(&ctx, &url) {
                        Ok(d) => comic::balas_baca(&ctx, &d, BRAND, "lm18", REF),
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
    fn parse_list_dan_detail() {
        let html = r#"<a href="/manhwa/abc"><img src="/img/c.jpg" alt="Judul"></a>"#;
        let l = parse_list(html);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].title, "Judul");
        let d = parse_detail(
            r#"<h1>Serie</h1><div class="description">Sinopsis</div><a href="/manhwa/abc/capitulo-2/">Capítulo 2</a>"#,
            "https://leermanhwa18.com/manhwa/abc",
        );
        assert_eq!(d.title, "Serie");
        assert_eq!(d.chapters.len(), 1);
    }
}
