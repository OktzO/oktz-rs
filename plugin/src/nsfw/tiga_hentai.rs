use oktz_plugin_api::kartu::{KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use regex::Regex;

use super::comic::{self, ChapterData, Hasil};
use super::safety::aman;
use super::web;

const BASE: &str = "https://3hentai.net";
const BRAND: &str = "3Hentai";
const REF: &str = "https://3hentai.net/";

#[derive(Default)]
struct Galeri {
    title: String,
    cover: Option<String>,
    images: Vec<String>,
    tags: Vec<String>,
}

fn id_dari_input(input: &str) -> Option<String> {
    let raw = input.trim();
    if !raw.is_empty() && raw.chars().all(|c| c.is_ascii_digit()) {
        return Some(raw.to_string());
    }
    let re = Regex::new(r"(?i)/d/(\d+)").ok()?;
    re.captures(raw).map(|c| c[1].to_string())
}

fn url_galeri(input: &str) -> Option<String> {
    id_dari_input(input).map(|id| format!("{BASE}/d/{id}"))
}

fn parse_cari(html: &str) -> Vec<Hasil> {
    let re = match Regex::new(r#"(?is)<a[^>]+href=["']([^"']*/d/(\d+))[^"']*["'][^>]*>(.*?)</a>"#) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let mut out: Vec<Hasil> = Vec::new();
    for c in re.captures_iter(html) {
        let id = c[2].to_string();
        let url = format!("{BASE}/d/{id}");
        if out.iter().any(|h| h.url == url) {
            continue;
        }
        let title = web::decode_teks(&c[3]);
        if title.len() < 4
            || matches!(
                title.to_ascii_lowercase().as_str(),
                "next" | "prev" | "random" | "login" | "register"
            )
        {
            continue;
        }
        out.push(Hasil {
            id,
            title,
            url,
            cover: None,
            desc: String::new(),
        });
        if out.len() == 8 {
            break;
        }
    }
    out
}

fn parse_galeri(html: &str, _url: &str) -> Option<Galeri> {
    let title_re = Regex::new(r"(?is)<h1[^>]*>(.*?)</h1>").ok()?;
    let raw_title = title_re
        .captures(html)
        .map(|c| web::decode_teks(&c[1]))
        .filter(|s| !s.is_empty())?;
    let sources = web::ekstrak_gambar_src(html);
    let cover = sources
        .iter()
        .find(|u| u.to_ascii_lowercase().contains("cover"))
        .or_else(|| sources.first())
        .and_then(|u| web::absolut(BASE, u));
    let img_re = Regex::new(r"(?i)https?://s\d+\.3hentai\.[a-z]+/d\d+/\d+t?\.[a-z0-9]+").ok()?;
    let thumb_re = Regex::new(r"(?i)(\d+)t(\.[a-z0-9]+)$").ok()?;
    let mut images: Vec<String> = Vec::new();
    for m in img_re.find_iter(html) {
        let mut u = m.as_str().to_string();
        if let Some(c) = thumb_re.captures(&u) {
            u = format!("{}{}{}", &u[..u.len() - c[0].len()], &c[1], &c[2]);
        }
        if !images.contains(&u) {
            images.push(u);
        }
    }
    let meta_re = Regex::new(r"(?i)(\d+)\s*pages?").ok()?;
    let pages = meta_re
        .captures(html)
        .and_then(|c| c[1].parse::<usize>().ok())
        .unwrap_or(0);
    if images.len() < pages
        && let Some(first) = images.first().cloned()
    {
        let pat =
            Regex::new(r"(?i)^(https?://s\d+\.3hentai\.[a-z]+/d\d+)/\d+(\.[a-z0-9]+)$").ok()?;
        if let Some(c) = pat.captures(&first) {
            images.clear();
            for i in 1..=pages {
                images.push(format!("{}/{i}{}", &c[1], &c[2]));
            }
        }
    }
    let tag_re = Regex::new(r#"(?is)<a[^>]+href=["'][^"']*/(?:tags|characters|artists|groups|language|category)/[^"']*["'][^>]*>(.*?)</a>"#).ok()?;
    let mut tags = Vec::new();
    for c in tag_re.captures_iter(html) {
        let t = web::decode_teks(&c[1]);
        if t.len() > 1 && !tags.contains(&t) {
            tags.push(t);
        }
        if tags.len() == 15 {
            break;
        }
    }
    Some(Galeri {
        title: raw_title,
        cover,
        images,
        tags,
    })
}

fn ambil_galeri(ctx: &Ctx, input: &str) -> Result<Galeri, Reply> {
    let Some(url) = url_galeri(input) else {
        return Err(Reply::text("❌ URL / ID gallery tidak valid.\nContoh: `https://3hentai.net/d/716860` atau `716860`").with_reaction("❌"));
    };
    let html = web::teks_url(ctx.http.as_ref(), &url, Some(REF))
        .map_err(|e| comic::cari_error(ctx, &e))?;
    let g = parse_galeri(&html, &url)
        .ok_or_else(|| Reply::text("❌ Gallery tidak ditemukan.").with_reaction("❌"))?;
    if g.images.is_empty() || !aman(&format!("{} {}", g.title, g.tags.join(" "))) {
        return Err(Reply::text("❌ Gallery kosong / konten ditolak filter.").with_reaction("❌"));
    }
    Ok(g)
}

fn pratinjau(ctx: &Ctx, g: &Galeri, url: &str) -> Reply {
    let mut body = format!("📖 *{}*\n📄 {} halaman\n", g.title, g.images.len());
    if !g.tags.is_empty() {
        body.push_str(&format!(
            "🏷️ {}\n",
            g.tags
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    body.push_str(&format!("\n🔗 {url}"));
    let header = KartuHeader::baru()
        .judul("🔞 3Hentai")
        .subjudul(format!("📄 {} halaman", g.images.len()))
        .media(
            g.cover
                .as_deref()
                .and_then(comic::url_gambar)
                .map(MediaSource::url)
                .unwrap_or_else(super::api::gambar_placeholder),
        );
    Reply::interactive(body)
        .with_header(header)
        .with_footer("3Hentai • pilih aksi")
        .with_button(Tombol::balas_cepat(
            "📖 Baca",
            format!("{prefix}3h read {url}", prefix = ctx.prefix),
        ))
        .with_button(Tombol::balas_cepat(
            "📄 PDF",
            format!("{prefix}3h pdf {url}", prefix = ctx.prefix),
        ))
        .with_button(Tombol::balas_cepat(
            "🎲 Random",
            format!("{prefix}3h random", prefix = ctx.prefix),
        ))
        .with_reaction("✅")
}

fn rand_gallery(ctx: &Ctx) -> Result<String, Reply> {
    let html = web::teks_url(ctx.http.as_ref(), &format!("{BASE}/random"), Some(REF))
        .map_err(|e| comic::cari_error(ctx, &e))?;
    let can =
        Regex::new(r#"(?i)<link[^>]+rel=["']canonical["'][^>]+href=["']([^"']*/d/(\d+))"#).ok();
    let href = can
        .and_then(|re| re.captures(&html).map(|c| c[2].to_string()))
        .or_else(|| {
            let re = Regex::new(r"/d/(\d+)").ok()?;
            re.captures(&html).map(|c| c[1].to_string())
        });
    let id = href
        .ok_or_else(|| Reply::text("❌ Gagal mendapatkan random gallery.").with_reaction("❌"))?;
    Ok(format!("{BASE}/d/{id}"))
}

fn baca(ctx: &Ctx, input: &str, pdf: bool) -> Reply {
    let g = match ambil_galeri(ctx, input) {
        Ok(g) => g,
        Err(r) => return r,
    };
    if pdf {
        let url = url_galeri(input).unwrap_or_default();
        let _ = url;
        comic::balas_pdf(ctx, &g.title, &g.images, REF, BRAND, 150)
    } else {
        comic::balas_baca(
            ctx,
            &ChapterData {
                title: g.title.clone(),
                images: g.images.clone(),
                manga_url: url_galeri(input),
                ..Default::default()
            },
            BRAND,
            "3h",
            REF,
        )
    }
}

fn cari(ctx: &Ctx, query: &str) -> Reply {
    let query = query.trim();
    if query.is_empty() {
        return Reply::text(tempat_pakai(&ctx.prefix));
    }
    if !aman(query) {
        return Reply::text("❌ Query ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let url = format!(
        "{BASE}/search?q={}",
        oktz_scraper::common::encode_uri_component(query)
    );
    let html = match web::teks_url(ctx.http.as_ref(), &url, Some(REF)) {
        Ok(h) => h,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    let hasil = parse_cari(&html);
    comic::balas_cari(ctx, &hasil, query, BRAND, "3h")
}

fn tempat_pakai(prefix: &str) -> String {
    format!(
        "📚 *3Hentai*\n\n\
         🔍 `{prefix}3h <query>` — cari\n\
         📖 `{prefix}3h <url|id>` — detail gallery\n\
         📄 `{prefix}3h read <url|id>` — baca halaman\n\
         📦 `{prefix}3h pdf <url|id>` — download PDF\n\
         🎲 `{prefix}3h random` — random gallery\n\n\
         Contoh: `{prefix}3h yuri`"
    )
}

#[plugin(
    name = "3h",
    alias = ["3hentai", "hentai3", "thentai"],
    category = "nsfw",
    description = "Cari, baca, dan download PDF gallery 3Hentai",
    usage = ".3h <query> | .3h <url|id> | .3h read <url|id> | .3h pdf <url|id> | .3h random",
    example = ".3h yuri",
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
pub fn tiga_hentai(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    let Some(first) = args.first() else {
        return Reply::text(tempat_pakai(&ctx.prefix));
    };
    let sub = first.to_ascii_lowercase();
    match sub.as_str() {
        "random" | "rand" => {
            let url = match rand_gallery(&ctx) {
                Ok(u) => u,
                Err(r) => return r,
            };
            let html = match web::teks_url(ctx.http.as_ref(), &url, Some(REF)) {
                Ok(h) => h,
                Err(e) => return comic::cari_error(&ctx, &e),
            };
            match parse_galeri(&html, &url) {
                Some(g)
                    if !g.images.is_empty()
                        && aman(&format!("{} {}", g.title, g.tags.join(" "))) =>
                {
                    pratinjau(&ctx, &g, &url)
                }
                _ => Reply::text("❌ Gagal mengambil random gallery.").with_reaction("❌"),
            }
        }
        "read" | "baca" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📖 Pakai: {}3h read <url|id>", ctx.prefix))
            } else {
                baca(&ctx, &sisa, false)
            }
        }
        "pdf" | "dl" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📦 Pakai: {}3h pdf <url|id>", ctx.prefix))
            } else {
                baca(&ctx, &sisa, true)
            }
        }
        _ => {
            let input = args.join(" ");
            if let Some(url) = url_galeri(&input) {
                let html = match web::teks_url(ctx.http.as_ref(), &url, Some(REF)) {
                    Ok(h) => h,
                    Err(e) => return comic::cari_error(&ctx, &e),
                };
                match parse_galeri(&html, &url) {
                    Some(g)
                        if !g.images.is_empty()
                            && aman(&format!("{} {}", g.title, g.tags.join(" "))) =>
                    {
                        pratinjau(&ctx, &g, &url)
                    }
                    _ => Reply::text("❌ Gallery tidak ditemukan.").with_reaction("❌"),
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
    fn parse_cari_dan_id() {
        let html = r#"<a href="/d/123">Yuri Gallery</a><a href="/d/124">Next</a>"#;
        let hasil = parse_cari(html);
        assert_eq!(hasil.len(), 1);
        assert_eq!(hasil[0].id, "123");
        assert_eq!(
            url_galeri("123").as_deref(),
            Some("https://3hentai.net/d/123")
        );
        assert_eq!(
            url_galeri("https://3hentai.net/d/99/x").as_deref(),
            Some("https://3hentai.net/d/99")
        );
    }
}
