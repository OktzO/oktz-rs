use oktz_plugin_api::{Ctx, Reply, plugin};
use regex::Regex;

use super::comic::{self, ChapterData, ChapterItem, Detail, Hasil};
use super::safety::{aman, host_diizinkan};
use super::web;

const BASE: &str = "https://sektedoujin.cc";
const BRAND: &str = "Sektedoujin";
const REF: &str = "https://sektedoujin.cc/";

fn normal_gambar(src: &str, base: &str) -> Option<String> {
    let s = src.trim().replace('\\', "").replace("&amp;", "&");
    let l = s.to_ascii_lowercase();
    if s.is_empty()
        || s.starts_with("data:")
        || l.contains("readerarea.svg")
        || l.contains("logo")
        || l.contains("favicon")
        || l.contains("avatar")
        || l.contains("banner")
        || l.contains("spinner")
        || l.contains("loading.gif")
        || l.contains("placeholder")
        || l.contains("wp-content/themes")
    {
        return None;
    }
    let abs = web::absolut(base, &s)?;
    if !web::url_publik(&abs) {
        return None;
    }
    Some(abs)
}

fn nomor_halaman(url: &str) -> usize {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let nama = path.rsplit('/').next().unwrap_or(path);
    let re = Regex::new(r"(\d{1,4})").ok();
    re.and_then(|r| {
        r.find_iter(nama)
            .filter_map(|m| m.as_str().parse::<usize>().ok())
            .next()
    })
    .unwrap_or(usize::MAX)
}

fn urutkan_gambar(mut list: Vec<String>) -> Vec<String> {
    list.sort_by(|a, b| {
        nomor_halaman(a)
            .cmp(&nomor_halaman(b))
            .then_with(|| a.cmp(b))
    });
    list
}

fn parse_list(html: &str) -> Vec<Hasil> {
    let Ok(re) = Regex::new(r#"(?is)<a[^>]+href=["']([^"']*/manga/[^"']+)["'][^>]*>(.*?)</a>"#)
    else {
        return Vec::new();
    };
    let mut out: Vec<Hasil> = Vec::new();
    for c in re.captures_iter(html) {
        let Some(url) = web::absolut(BASE, c.get(1).map(|m| m.as_str()).unwrap_or_default()) else {
            continue;
        };
        if !host_diizinkan(&url, &["sektedoujin.cc"]) || out.iter().any(|h| h.url == url) {
            continue;
        }
        let mut title = web::decode_teks(&c[2]);
        if title.len() < 3 {
            title = url
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("Manga")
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
        .unwrap_or_else(|| "Manga".to_string());
    let cover = web::ekstrak_gambar_src(html)
        .into_iter()
        .find_map(|u| normal_gambar(&u, BASE));
    let synopsis = Regex::new(r#"(?is)<(?:div|p)[^>]+class=["'][^"']*(?:entry-content|synopsis|desc)[^"']*["'][^>]*>(.*?)</(?:div|p)>"#)
        .ok()
        .and_then(|re| re.captures(html))
        .map(|c| web::decode_teks(&c[1]))
        .unwrap_or_default();
    let mut chapters = Vec::new();
    if let Ok(re) = Regex::new(
        r#"(?is)<a[^>]+href=["']([^"']*(?:-chapter-|/chapter/)[^"']*)["'][^>]*>(.*?)</a>"#,
    ) {
        for c in re.captures_iter(html) {
            let Some(full) = web::absolut(BASE, c.get(1).map(|m| m.as_str()).unwrap_or_default())
            else {
                continue;
            };
            if !host_diizinkan(&full, &["sektedoujin.cc"])
                || chapters.iter().any(|x: &ChapterItem| x.url == full)
            {
                continue;
            }
            let nama = web::decode_teks(&c[2]);
            chapters.push(ChapterItem {
                title: if nama.is_empty() {
                    "Chapter".into()
                } else {
                    nama
                },
                url: full,
            });
        }
    }
    if chapters.is_empty()
        && let Ok(re) =
            Regex::new(r#"(?is)<a[^>]+href=["']([^"']*-chapter-[^"']*)["'][^>]*>(.*?)</a>"#)
    {
        for c in re.captures_iter(html) {
            let Some(full) = web::absolut(BASE, c.get(1).map(|m| m.as_str()).unwrap_or_default())
            else {
                continue;
            };
            if !host_diizinkan(&full, &["sektedoujin.cc"])
                || chapters.iter().any(|x: &ChapterItem| x.url == full)
            {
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

fn parse_chapter(html: &str, url: &str) -> ChapterData {
    let title = Regex::new(r"(?is)<h1[^>]*>(.*?)</h1>")
        .ok()
        .and_then(|re| re.captures(html))
        .map(|c| web::decode_teks(&c[1]))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Chapter".to_string());
    let ts = web::ekstrak_ts_reader(html);
    let mut images: Vec<String> = ts
        .as_ref()
        .map(|t| {
            t.images
                .iter()
                .filter_map(|u| normal_gambar(u, url))
                .collect()
        })
        .unwrap_or_default();
    if images.len() < 2 {
        for u in web::ekstrak_gambar_src(html) {
            if let Some(abs) = normal_gambar(&u, url)
                && !images.contains(&abs)
            {
                images.push(abs);
            }
        }
    }
    images.retain(|u| {
        let l = u.to_ascii_lowercase();
        !(l.contains("credit")
            || l.contains("projek")
            || l.contains("mangasusu")
            || l.contains("thumbnail"))
    });
    let images = urutkan_gambar(images);
    let mut next = ts
        .as_ref()
        .and_then(|t| t.next.clone())
        .filter(|u| web::url_publik(u));
    let mut prev = ts
        .as_ref()
        .and_then(|t| t.prev.clone())
        .filter(|u| web::url_publik(u));
    let mut manga_url = None;
    if let Ok(re) = Regex::new(r#"(?is)<a[^>]+href=["']([^"']*/manga/[^"']+)["'][^>]*>(.*?)</a>"#) {
        for c in re.captures_iter(html) {
            let Some(full) = web::absolut(BASE, c.get(1).map(|m| m.as_str()).unwrap_or_default())
            else {
                continue;
            };
            if manga_url.is_none() {
                manga_url = Some(full.clone());
            }
            let cls = c
                .get(0)
                .map(|m| m.as_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let t = web::decode_teks(&c[2]).to_ascii_lowercase();
            if next.is_none()
                && (cls.contains("ch-next")
                    || cls.contains("rel=\"next\"")
                    || t.starts_with("next")
                    || t.contains("berikut"))
            {
                next = Some(full.clone());
            }
            if prev.is_none()
                && (cls.contains("ch-prev")
                    || cls.contains("rel=\"prev\"")
                    || t.starts_with("prev")
                    || t.contains("sebelum"))
            {
                prev = Some(full);
            }
        }
    }
    ChapterData {
        title,
        images,
        next,
        prev,
        manga_url,
        ..Default::default()
    }
}

fn is_manga(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.contains("/manga/")
        || Regex::new(r"(?i)/manga/[^/]+/?$")
            .ok()
            .is_some_and(|r| r.is_match(path))
}

fn is_chapter(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    !is_manga(url)
        && (path.contains("chapter")
            || Regex::new(r"(?i)ch-\d|/\d+/?$").is_ok_and(|r| r.is_match(path)))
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
    let Some(mut url) = web::ambil_url(raw) else {
        return Err(
            Reply::text("❌ URL chapter/manga sektedoujin.cc yang valid.").with_reaction("❌"),
        );
    };
    if !host_diizinkan(&url, &["sektedoujin.cc"]) || !web::url_publik(&url) {
        return Err(Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌"));
    }
    if is_manga(&url) {
        let d = ambil_detail(ctx, &url)?;
        let Some(first) = d.chapters.first().map(|c| c.url.clone()) else {
            return Err(Reply::text("❌ Manga ini belum punya chapter.").with_reaction("❌"));
        };
        url = first;
    } else if !is_chapter(&url) {
        return Err(Reply::text("❌ URL chapter tidak valid.").with_reaction("❌"));
    }
    let html = web::teks_url(ctx.http.as_ref(), &url, Some(REF))
        .map_err(|e| comic::cari_error(ctx, &e))?;
    let data = parse_chapter(&html, &url);
    if data.images.is_empty() {
        return Err(Reply::text("❌ Gagal ambil gambar chapter.").with_reaction("❌"));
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
    comic::balas_cari(ctx, &parse_list(&html), q, BRAND, "sekte")
}

fn daftar(ctx: &Ctx, label: &str, url: &str) -> Reply {
    let html = match web::teks_url(ctx.http.as_ref(), url, Some(REF)) {
        Ok(h) => h,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    comic::balas_cari(ctx, &parse_list(&html), label, BRAND, "sekte")
}

fn tempat_pakai(prefix: &str) -> String {
    format!(
        "📚 *Sektedoujin*\n\n\
         🔍 `{prefix}sekte <query>` — cari\n\
         🆕 `{prefix}sekte latest` — rilisan terbaru\n\
         🔥 `{prefix}sekte populer` — terpopuler\n\
         📖 `{prefix}sekte <url manga>` — detail\n\
         📄 `{prefix}sekte chapter <url>` — baca\n\
         📦 `{prefix}sekte pdf <url>` — PDF\n\n\
         Contoh: `{prefix}sekte latest`"
    )
}

#[plugin(
    name = "sektedoujin",
    alias = ["sekte", "sdj", "sektekomik"],
    category = "nsfw",
    description = "Cari, baca, dan download PDF manga Sektedoujin",
    usage = ".sekte <query> | .sekte latest | .sekte populer | .sekte <url manga> | .sekte chapter <url> | .sekte pdf <url>",
    example = ".sekte latest",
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
pub fn sektedoujin(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    let Some(first) = args.first() else {
        return Reply::text(tempat_pakai(&ctx.prefix));
    };
    let sub = first.to_ascii_lowercase();
    match sub.as_str() {
        "latest" | "terbaru" | "update" | "new" => {
            daftar(&ctx, "Rilisan Terbaru", &format!("{BASE}/"))
        }
        "populer" | "popular" | "hot" | "top" => {
            daftar(&ctx, "Terpopuler", &format!("{BASE}/manga/?order=popular"))
        }
        "chapter" | "baca" | "read" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📄 Pakai: {}sekte chapter <url>", ctx.prefix))
            } else {
                match ambil_chapter(&ctx, &sisa) {
                    Ok(d) => comic::balas_baca(&ctx, &d, BRAND, "sekte", REF),
                    Err(r) => r,
                }
            }
        }
        "pdf" | "dl" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📦 Pakai: {}sekte pdf <url>", ctx.prefix))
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
                if !host_diizinkan(&url, &["sektedoujin.cc"]) || !web::url_publik(&url) {
                    return Reply::text("❌ Host URL tidak diizinkan.").with_reaction("❌");
                }
                if is_manga(&url) {
                    match ambil_detail(&ctx, &url) {
                        Ok(d) => comic::balas_detail(&ctx, &d, BRAND, "sekte", REF),
                        Err(r) => r,
                    }
                } else if is_chapter(&url) {
                    match ambil_chapter(&ctx, &url) {
                        Ok(d) => comic::balas_baca(&ctx, &d, BRAND, "sekte", REF),
                        Err(r) => r,
                    }
                } else {
                    Reply::text("❌ URL tidak dikenali sebagai manga/chapter sektedoujin.")
                        .with_reaction("❌")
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
    fn parse_ts_reader_urut_natural() {
        let html = r#"<h1>Ch 1</h1><script>ts_reader.run({"sources":[{"source":"Server 1","images":["https://cdn.test/10.jpg","https://cdn.test/2.jpg"]}],"nextUrl":"https://sektedoujin.cc/x-chapter-2/"});</script>"#;
        let d = parse_chapter(html, "https://sektedoujin.cc/x-chapter-1/");
        assert_eq!(
            d.images,
            vec!["https://cdn.test/2.jpg", "https://cdn.test/10.jpg"]
        );
        assert_eq!(
            d.next.as_deref(),
            Some("https://sektedoujin.cc/x-chapter-2/")
        );
    }
}
