use oktz_plugin_api::kartu::{KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use regex::Regex;

use super::comic;
use super::safety::aman;
use super::web;

const BASE: &str = "https://sfmcompile.club";
const REF: &str = "https://sfmcompile.club/";

#[derive(Clone, Default)]
struct Item {
    title: String,
    link: String,
    category: String,
    views: String,
    shares: String,
    video: Option<String>,
    poster: Option<String>,
}

fn parse_html(html: &str) -> Vec<Item> {
    let Ok(article) = Regex::new(
        r#"(?is)<article[^>]*class=["'][^"']*(?:entry-tpl-stream|entry-tpl-grid)[^"']*["'][^>]*>(.*?)</article>"#,
    ) else {
        return Vec::new();
    };
    let link_re = Regex::new(r#"(?is)class=["'][^"']*entry-title[^"']*["'][^>]*>\s*<a[^>]*href=["']([^"']+)["'][^>]*>(.*?)</a>"#).ok();
    let cat_re = Regex::new(r#"(?is)class=["'][^"']*entry-category[^"']*["'][^>]*>([^<]+)"#).ok();
    let views_re = Regex::new(
        r#"(?is)class=["'][^"']*entry-views[^"']*["'][^>]*>\s*<strong>([^<]*)</strong>"#,
    )
    .ok();
    let shares_re = Regex::new(
        r#"(?is)class=["'][^"']*entry-shares[^"']*["'][^>]*>\s*<strong>([^<]*)</strong>"#,
    )
    .ok();
    let video_re = Regex::new(r#"(?is)<source[^>]*(?:type=["']video/mp4["']|src=["'][^"']+\.mp4[^"']*)["'][^>]*src=["']([^"']+)["']|<source[^>]*src=["']([^"']+\.mp4[^"']*)["']"#).ok();
    let poster_re = Regex::new(r#"(?is)(?:data-poster(?:-image|-webp)?|data-src)=["']([^"']+)["']|src=["']([^"']+\.(?:jpe?g|png|webp)[^"']*)["']"#).ok();

    let mut out: Vec<Item> = Vec::new();
    for c in article.captures_iter(html) {
        let blok = c.get(1).map(|m| m.as_str()).unwrap_or_default();
        let (link, title) = link_re
            .as_ref()
            .and_then(|re| re.captures(blok))
            .map(|c| (c[1].trim().to_string(), web::decode_teks(&c[2])))
            .unwrap_or_else(|| (String::new(), "SFM Video".to_string()));
        if !link.is_empty() && out.iter().any(|i| i.link == link) {
            continue;
        }
        let cats: Vec<String> = cat_re
            .as_ref()
            .map(|re| {
                re.captures_iter(blok)
                    .map(|c| web::decode_teks(&c[1]))
                    .collect()
            })
            .unwrap_or_default();
        let category = if cats.is_empty() {
            "Unknown".to_string()
        } else {
            cats.join(" · ")
        };
        let views = views_re
            .as_ref()
            .and_then(|re| re.captures(blok))
            .map(|c| c[1].trim().to_string())
            .unwrap_or_else(|| "0".into());
        let shares = shares_re
            .as_ref()
            .and_then(|re| re.captures(blok))
            .map(|c| c[1].trim().to_string())
            .unwrap_or_else(|| "0".into());
        let video = video_re
            .as_ref()
            .and_then(|re| re.captures(blok))
            .map(|c| {
                c.get(1)
                    .or_else(|| c.get(2))
                    .map(|m| m.as_str().replace("&amp;", "&"))
                    .unwrap_or_default()
            })
            .filter(|u| u.starts_with("http"));
        let poster = poster_re
            .as_ref()
            .and_then(|re| re.captures(blok))
            .map(|c| {
                c.get(1)
                    .or_else(|| c.get(2))
                    .map(|m| m.as_str().replace("&amp;", "&"))
                    .unwrap_or_default()
            })
            .filter(|u| u.starts_with("http"));
        if video.is_none() && poster.is_none() {
            continue;
        }
        out.push(Item {
            title: if title.is_empty() {
                "SFM Video".into()
            } else {
                title
            },
            link,
            category,
            views,
            shares,
            video,
            poster,
        });
    }
    out
}

fn ambil_halaman(ctx: &Ctx, url: &str) -> Result<Vec<Item>, String> {
    let html = web::teks_url(ctx.http.as_ref(), url, Some(REF))?;
    Ok(parse_html(&html))
}

fn detail_video(ctx: &Ctx, link: &str) -> Option<String> {
    let html = web::teks_url(ctx.http.as_ref(), link, Some(REF)).ok()?;
    let re = Regex::new(
        r#"(?is)<source[^>]+src=["']([^"']+\.mp4[^"']*)["']|(https?://[^\s"'<>]+?\.mp4[^\s"'<>]*)"#,
    )
    .ok()?;
    re.captures(&html).and_then(|c| {
        c.get(1)
            .or_else(|| c.get(2))
            .map(|m| m.as_str().replace("&amp;", "&"))
    })
}

fn pilih_konten(ctx: &Ctx, query: &str) -> Result<Item, String> {
    let q = query.trim();
    let mut items = Vec::new();
    if !q.is_empty() {
        let url = format!(
            "{BASE}/?s={}",
            oktz_scraper::common::encode_uri_component(q)
        );
        items = ambil_halaman(ctx, &url).unwrap_or_default();
    }
    if items.is_empty() {
        for page in [1u32, rand_page(), rand_page(), rand_page(), rand_page()] {
            let url = if page == 1 {
                format!("{BASE}/")
            } else {
                format!("{BASE}/page/{page}")
            };
            if let Ok(list) = ambil_halaman(ctx, &url)
                && !list.is_empty()
            {
                items = list;
                break;
            }
        }
    }
    if items.is_empty() {
        return Err("Tidak menemukan konten.".to_string());
    }
    let ada_video: Vec<Item> = items
        .iter()
        .filter(|i| i.video.is_some())
        .cloned()
        .collect();
    let pool = if ada_video.is_empty() {
        items
    } else {
        ada_video
    };
    let idx = if pool.len() <= 1 {
        0
    } else {
        use rand::RngExt;
        rand::rng().random_range(0..pool.len())
    };
    let mut item = pool[idx].clone();
    if item.video.is_none()
        && !item.link.is_empty()
        && let Some(v) = detail_video(ctx, &item.link)
    {
        item.video = Some(v);
    }
    let media = item
        .video
        .clone()
        .or_else(|| item.poster.clone())
        .ok_or("URL media tidak ditemukan.")?;
    if !web::url_publik(&media) {
        return Err("URL media tidak valid.".to_string());
    }
    item.video = Some(media);
    Ok(item)
}

fn rand_page() -> u32 {
    use rand::RngExt;
    rand::rng().random_range(2..=90u32)
}

fn kirim(ctx: &Ctx, query: &str) -> Reply {
    let item = match pilih_konten(ctx, query) {
        Ok(v) => v,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    if !aman(&format!("{} {}", item.title, item.category)) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let Some(media_url) = item.video.clone() else {
        return Reply::text("❌ URL media tidak ditemukan.").with_reaction("❌");
    };
    let is_video = Regex::new(r"(?i)\.(mp4|webm)(\?|$)")
        .ok()
        .is_some_and(|r| r.is_match(&media_url));
    let mut caption = format!(
        "🎬 *{}*\n\n📂 *Kategori:* {}\n👁️ *Views:* {}\n🔗 *Share:* {}\n",
        item.title, item.category, item.views, item.shares
    );
    if !item.link.is_empty() {
        caption.push_str(&format!("🌐 {}\n", item.link));
    }
    if !query.trim().is_empty() {
        caption.push_str(&format!("\n🔎 *Pencarian:* \"{}\"", query.trim()));
    } else {
        caption.push_str("\n🎲 *Random hentai*");
    }
    let media = MediaSource::url(media_url).with_mimetype(if is_video {
        "video/mp4"
    } else {
        "image/jpeg"
    });
    let mut header = KartuHeader::baru().judul("🔞 SFM Compile").media(media);
    if is_video {
        header = header.video();
    }
    let lanjut = if query.trim().is_empty() {
        format!("{}hentaivid", ctx.prefix)
    } else {
        format!("{}hentaivid {}", ctx.prefix, query.trim())
    };
    Reply::interactive(caption)
        .with_header(header)
        .with_footer("SFM Compile • pilih Lanjut / Random")
        .with_button(Tombol::balas_cepat("▶️ Lanjut", lanjut))
        .with_button(Tombol::balas_cepat(
            "🎲 Random",
            format!("{}hentaivid", ctx.prefix),
        ))
        .with_reaction("✅")
}

#[plugin(
    name = "hentaivid",
    alias = ["nsfwvid", "hentaivideo", "sfm"],
    category = "nsfw",
    description = "Random video/gambar atau search dari sfmcompile.club",
    usage = ".hentaivid [query]",
    example = ".hentaivid naruto",
    cooldown = 10,
    energi = 2,
    is_enabled = true,
    is_owner = false,
    is_premium = true,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn hentaivid(ctx: Ctx) -> Reply {
    let mut query = ctx.args.join(" ");
    let q = query.trim().to_ascii_lowercase();
    if matches!(q.as_str(), "lanjut" | "next" | "lagi") {
        query.clear();
    }
    if !query.trim().is_empty() && !aman(&query) {
        return Reply::text("❌ Query ditolak oleh filter keamanan.").with_reaction("❌");
    }
    kirim(&ctx, &query)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_article_video_dan_poster() {
        let html = r#"<article class="entry-tpl-stream"><h3 class="entry-title"><a href="https://sfmcompile.club/x">Judul Satu</a></h3><span class="entry-category">3D</span><div class="entry-views"><strong>12</strong></div><source type="video/mp4" src="https://cdn.test/a.mp4"></article>"#;
        let list = parse_html(html);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Judul Satu");
        assert_eq!(list[0].video.as_deref(), Some("https://cdn.test/a.mp4"));
        assert_eq!(list[0].category, "3D");
    }
}
