use std::collections::BTreeMap;
use std::time::Duration;

use oktz_plugin_api::kartu::{KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, HttpCall, MediaSource, Reply, ffmpeg, plugin};
use regex::Regex;

use super::comic::{self, Hasil};
use super::safety::aman;
use super::web;

const BASE: &str = "https://porcore.com";
const REF: &str = "https://porcore.com/";
const UA_MOBILE: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
const BATAS_BYTE: usize = 50 * 1024 * 1024;

#[derive(Default)]
struct Meta {
    id: String,
    title: String,
    page_url: String,
    thumb: Option<String>,
    qualities: BTreeMap<String, String>,
    available: Vec<String>,
    duration: Option<u32>,
}

fn parse_list(html: &str) -> Vec<Hasil> {
    let mut out: Vec<Hasil> = Vec::new();
    if let Ok(re) = Regex::new(
        r#"(?is)data-id=["'](\d+)["'][\s\S]{0,800}?href=["'](/video/\d+/[^"']+)["'][\s\S]{0,500}?alt=["']([^"']+)["']"#,
    ) {
        for c in re.captures_iter(html) {
            let id = c[1].to_string();
            if out.iter().any(|h| h.id == id) {
                continue;
            }
            let slug = c[2].to_string();
            let title = web::decode_teks(&c[3]);
            out.push(Hasil {
                id: id.clone(),
                title,
                url: format!("{BASE}{slug}"),
                cover: Some(format!("{BASE}/media/thumbs/{id}/i101.jpg")),
                desc: String::new(),
            });
        }
    }
    if out.len() < 2
        && let Ok(re) = Regex::new(r#"(?is)href=["'](/video/(\d+)/([^"']+))["']"#)
    {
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
                url: format!("{BASE}{slug}"),
                cover: Some(format!("{BASE}/media/thumbs/{id}/i101.jpg")),
                desc: String::new(),
            });
        }
    }
    out
}

fn ambil_html(ctx: &Ctx, url: &str) -> Result<String, String> {
    let req = HttpCall::get(url)
        .header("User-Agent", UA_MOBILE)
        .header(
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .header("Accept-Language", "en-US,en;q=0.9,id;q=0.8")
        .header("Referer", REF)
        .with_timeout(25_000);
    let res = web::minta(ctx.http.as_ref(), &req)?;
    Ok(res.text())
}

fn daftar(ctx: &Ctx, query: &str) -> Result<Vec<Hasil>, String> {
    let q = query
        .trim()
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-");
    let url = if q.is_empty() {
        format!("{BASE}/")
    } else {
        format!(
            "{BASE}/show/{}",
            oktz_scraper::common::encode_uri_component(&q)
        )
    };
    let html = ambil_html(ctx, &url)?;
    let list = parse_list(&html);
    if list.is_empty() {
        Err("Nggak nemu video di halaman ini.".into())
    } else {
        Ok(list)
    }
}

fn meta_of(ctx: &Ctx, id: &str, slug_hint: Option<&str>) -> Result<Meta, String> {
    let p = match slug_hint {
        Some(s) if s.starts_with("/video/") => {
            let mut s = s.to_string();
            if !s.ends_with('/') {
                s.push('/');
            }
            s
        }
        _ => format!("/video/{id}/"),
    };
    let page_url = format!("{BASE}{p}");
    let html = ambil_html(ctx, &page_url)?;
    let title = Regex::new(r#"(?is)<title>(.*?)</title>"#)
        .ok()
        .and_then(|re| re.captures(&html))
        .map(|c| web::decode_teks(&c[1]))
        .map(|s| {
            Regex::new(r"(?i)\s*[-|–]\s*Porcore.*$")
                .ok()
                .map(|re| re.replace(&s, "").to_string())
                .unwrap_or(s)
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Video {id}"));
    let m3u8 = Regex::new(r#"(?i)(https?://[^\s"']+?\.mp4\.urlset/master\.m3u8)"#)
        .ok()
        .and_then(|re| re.captures(&html).map(|c| c[1].to_string()))
        .or_else(|| {
            Regex::new(r#"(?i)(https?://fgnvideo\.cdn\.serverable\.com/[^\s"']+master\.m3u8)"#)
                .ok()
                .and_then(|re| re.captures(&html).map(|c| c[1].to_string()))
        })
        .ok_or("Gagal nemu source HLS di halaman video.")?;
    let mut qualities = BTreeMap::new();
    let mut available = Vec::new();
    if let Some(c) = Regex::new(r#"(?i)(https?://fgnvideo\.cdn\.serverable\.com/[a-f0-9]+-)"#)
        .ok()
        .and_then(|re| re.captures(&m3u8))
    {
        let base = c[1].to_string();
        for q in ["720", "480", "360"] {
            qualities.insert(q.to_string(), format!("{base}{q}.mp4/index-v1-a1.m3u8"));
            available.push(q.to_string());
        }
    }
    qualities.insert("master".to_string(), m3u8);
    if available.is_empty() {
        available.push("480".to_string());
    }
    let thumb = Regex::new(r#"(?is)og:image["']\s+content=["']([^"']+)"#)
        .ok()
        .and_then(|re| re.captures(&html).map(|c| c[1].to_string()))
        .or_else(|| Some(format!("{BASE}/media/thumbs/{id}/i101.jpg")))
        .filter(|u| web::url_publik(u));
    let duration = Regex::new(r"(\d+)\s*:\s*(\d{2})")
        .ok()
        .and_then(|re| re.captures(&html))
        .and_then(|c| Some(c[1].parse::<u32>().ok()? * 60 + c[2].parse::<u32>().ok()?));
    Ok(Meta {
        id: id.to_string(),
        title,
        page_url,
        thumb,
        qualities,
        available,
        duration,
    })
}

fn pratinjau(ctx: &Ctx, meta: &Meta, next: Option<&str>, query: &str, note: &str) -> Reply {
    if !aman(&meta.title) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let mut body = format!(
        "🔞 *PorCore*\n{note}\n\n*{}*\n🆔 `{}`\n",
        meta.title, meta.id
    );
    if let Some(d) = meta.duration {
        body.push_str(&format!("⏱️ {}:{:02}\n", d / 60, d % 60));
    }
    body.push_str(&format!(
        "🔗 {}\n\n_Pilih kualitas di tombol_",
        meta.page_url
    ));
    let header = KartuHeader::baru()
        .judul("🔞 PorCore")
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
        .with_footer("PorCore • pilih kualitas / Lanjut");
    let suffix = if query.trim().is_empty() {
        String::new()
    } else {
        format!(" {}", query.trim())
    };
    if let Some(next) = next {
        kartu = kartu.with_button(Tombol::balas_cepat(
            "▶️ Lanjut",
            format!("{prefix}porcore {next}{suffix}", prefix = ctx.prefix),
        ));
    }
    for q in meta.available.iter().take(3) {
        kartu = kartu.with_button(Tombol::balas_cepat(
            format!("📥 {q}p"),
            format!("{prefix}porcore get {} {q}", meta.id, prefix = ctx.prefix),
        ));
    }
    kartu = kartu.with_button(Tombol::balas_cepat(
        "🎲 Random",
        format!("{prefix}porcore random", prefix = ctx.prefix),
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
    if ffmpeg::jalur_ffmpeg().is_none() {
        return Reply::text("❌ ffmpeg tidak ditemukan.").with_reaction("❌");
    }
    let q = quality.trim().trim_end_matches('p');
    let m3u8 = meta
        .qualities
        .get(q)
        .or_else(|| meta.qualities.get("480"))
        .or_else(|| meta.qualities.get("master"))
        .cloned();
    let Some(m3u8) = m3u8 else {
        return Reply::text("❌ Quality nggak tersedia.").with_reaction("❌");
    };
    if !web::url_publik(&m3u8) {
        return Reply::text("❌ URL HLS tidak valid.").with_reaction("❌");
    }
    let temp = match web::TempFile::baru("porcore", "mp4") {
        Ok(t) => t,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    let out = temp.path.to_string_lossy().into_owned();
    let header = "Referer: https://porcore.com/\r\n".to_string();
    let args = vec![
        "-y".to_string(),
        "-user_agent".to_string(),
        UA_MOBILE.to_string(),
        "-headers".to_string(),
        header,
        "-i".to_string(),
        m3u8.clone(),
        "-c".to_string(),
        "copy".to_string(),
        "-bsf:a".to_string(),
        "aac_adtstoasc".to_string(),
        "-movflags".to_string(),
        "+faststart".to_string(),
        out.clone(),
    ];
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Err(e) = ffmpeg::jalankan_ke_berkas_dengan_batas(&refs, Duration::from_secs(120)) {
        return comic::cari_error(
            ctx,
            &format!("ffmpeg: {}", e.chars().take(180).collect::<String>()),
        );
    }
    let data = match std::fs::read(&temp.path) {
        Ok(d) => d,
        Err(e) => return comic::cari_error(ctx, &format!("baca file gagal: {e}")),
    };
    if data.len() > BATAS_BYTE {
        return Reply::text(format!(
            "❌ File terlalu besar ({:.1} MB). Coba 360p.",
            data.len() as f64 / 1048576.0
        ))
        .with_reaction("❌");
    }
    let caption = format!(
        "🎬 *{}*\n\n🆔 `{}`\n📺 *{q}p*\n🔗 {}",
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
    name = "porcore",
    alias = ["pcore", "3dporn"],
    category = "nsfw",
    description = "Preview dan download video 3D PorCore",
    usage = ".porcore | .porcore <query> | .porcore random | .porcore <id> | .porcore get <id> <360|480|720>",
    example = ".porcore tifa",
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
pub fn porcore(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    if let Some(first) = args.first() {
        let l = first.to_ascii_lowercase();
        if matches!(l.as_str(), "get" | "dl" | "play" | "download") {
            let Some(id) = args
                .get(1)
                .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
            else {
                return Reply::text(format!(
                    "❌ Pakai: {}porcore get <id> <360|480|720>",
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
        "🎲 Homepage".to_string()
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
    fn parse_daftar_porcore() {
        let html = r#"<a data-id="123" href="/video/123/tifa"><img alt="Tifa Test"></a>"#;
        let list = parse_list(html);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "123");
        assert_eq!(list[0].title, "Tifa Test");
        assert_eq!(list[0].url, "https://porcore.com/video/123/tifa");
    }
}
