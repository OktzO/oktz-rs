use oktz_plugin_api::kartu::{KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, HttpCall, MediaSource, Reply, plugin};
use regex::Regex;
use serde_json::Value;

use super::comic::{self, Hasil};
use super::safety::aman;
use super::web;

const API: &str = "https://nhentai.net/api/v2";
const UA: &str = "AresMD/3.3 (personal; https://nhentai.net/api/v2/docs)";
const BASE_WEB: &str = "https://nhentai.net/g/";
const BRAND: &str = "nhentai";

fn api_key() -> String {
    oktz_core::env::Env::get("NHENTAI_API_KEY").unwrap_or_default()
}

fn auth_call(method: oktz_plugin_api::HttpMethod, url: &str, key: &str) -> HttpCall {
    HttpCall::new(method, url)
        .header("Authorization", format!("Key {key}"))
        .header("User-Agent", UA)
        .header("Accept", "application/json")
        .terima_semua_status()
        .with_timeout(60_000)
}

fn cek_status(ctx: &Ctx, res: &oktz_plugin_api::HttpResponse) -> Result<(), Reply> {
    match res.status {
        200 => Ok(()),
        401 | 403 => {
            Err(Reply::text("❌ Auth gagal. Cek API key NHENTAI_API_KEY.").with_reaction("❌"))
        }
        404 => Err(Reply::text("❌ Kode gallery tidak ditemukan.").with_reaction("❌")),
        429 => Err(Reply::text("❌ Rate limit nhentai. Tunggu sebentar.").with_reaction("❌")),
        _ => Err(comic::cari_error(
            ctx,
            &format!("nhentai HTTP {}", res.status),
        )),
    }
}

fn get_json(ctx: &Ctx, key: &str, url: &str) -> Result<Value, Reply> {
    let res = web::minta_semua(
        ctx.http.as_ref(),
        &auth_call(oktz_plugin_api::HttpMethod::Get, url, key),
    )
    .map_err(|e| comic::cari_error(ctx, &e))?;
    cek_status(ctx, &res)?;
    res.json()
        .ok_or_else(|| Reply::text("❌ Respons API bukan JSON.").with_reaction("❌"))
}

fn extract_code(text: &str) -> Option<String> {
    let re = Regex::new(r"(\d{3,8})").ok()?;
    re.captures(text).map(|c| c[1].to_string())
}

fn title_of(g: &Value) -> String {
    if let Some(t) = g.get("title") {
        if let Some(s) = t.as_str() {
            return s.to_string();
        }
        for k in ["pretty", "english", "japanese"] {
            if let Some(s) = t.get(k).and_then(Value::as_str)
                && !s.trim().is_empty()
            {
                return s.to_string();
            }
        }
    }
    for k in ["english_title", "japanese_title"] {
        if let Some(s) = g.get(k).and_then(Value::as_str)
            && !s.trim().is_empty()
        {
            return s.to_string();
        }
    }
    "Unknown".to_string()
}

fn tags_by_type(g: &Value, tipe: &str) -> Vec<String> {
    g.get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|t| t.get("type").and_then(Value::as_str) == Some(tipe))
                .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string))
                .take(10)
                .collect()
        })
        .unwrap_or_default()
}

fn cdn_image() -> Vec<&'static str> {
    vec![
        "https://i1.nhentai.net",
        "https://i2.nhentai.net",
        "https://i3.nhentai.net",
        "https://i4.nhentai.net",
    ]
}

fn cdn_thumb() -> Vec<&'static str> {
    vec![
        "https://t1.nhentai.net",
        "https://t2.nhentai.net",
        "https://t3.nhentai.net",
        "https://t4.nhentai.net",
    ]
}

fn join_cdn(server: &str, path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        return path.to_string();
    }
    format!(
        "{}/{}",
        server.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

fn cover_urls(g: &Value) -> Vec<String> {
    let mut urls = Vec::new();
    if let Some(s) = g.get("thumbnail").and_then(Value::as_str) {
        urls.push(s.to_string());
    }
    let path = g
        .pointer("/cover/path")
        .or_else(|| g.pointer("/thumbnail/path"))
        .and_then(Value::as_str);
    if let Some(p) = path {
        for s in cdn_thumb() {
            urls.push(join_cdn(s, p));
        }
        for s in cdn_image() {
            urls.push(join_cdn(s, p));
        }
    }
    if let Some(mid) = g.get("media_id").and_then(Value::as_str) {
        for s in cdn_thumb() {
            urls.push(join_cdn(s, &format!("galleries/{mid}/cover.jpg")));
        }
    }
    urls.retain(|u| u.starts_with("https://"));
    urls.dedup();
    urls
}

fn page_urls(g: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(pages) = g.get("pages").and_then(Value::as_array) {
        for p in pages {
            if let Some(u) = p.get("url").and_then(Value::as_str) {
                out.push(u.to_string());
                continue;
            }
            let tipe = p
                .get("t")
                .or_else(|| p.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("j");
            let ext = match tipe {
                "p" => "png",
                "g" => "gif",
                "w" => "webp",
                _ => "jpg",
            };
            if let Some(mid) = g.get("media_id").and_then(Value::as_str) {
                out.push(format!(
                    "https://i.nhentai.net/galleries/{mid}/{}.{ext}",
                    p.get("number")
                        .and_then(Value::as_u64)
                        .unwrap_or((out.len() + 1) as u64)
                ));
            } else if let Some(path) = p.get("path").and_then(Value::as_str) {
                out.push(if path.starts_with("http") {
                    path.to_string()
                } else {
                    format!("https://i.nhentai.net/{path}")
                });
            }
        }
    }
    if out.is_empty()
        && let Some(mid) = g.get("media_id").and_then(Value::as_str)
    {
        let n = g.get("num_pages").and_then(Value::as_u64).unwrap_or(0);
        for i in 1..=n {
            out.push(format!("https://i.nhentai.net/galleries/{mid}/{i}.jpg"));
        }
    }
    out
}

fn format_gallery(g: &Value) -> String {
    let id = g.get("id").map(|v| v.to_string()).unwrap_or_default();
    let pages = g
        .get("num_pages")
        .and_then(Value::as_u64)
        .or_else(|| {
            g.get("pages")
                .and_then(Value::as_array)
                .map(|a| a.len() as u64)
        })
        .unwrap_or(0);
    let fav = g.get("num_favorites").and_then(Value::as_u64).unwrap_or(0);
    let mut teks = format!(
        "📖 *nhentai*\n━━━━━━━━━━━━━━━━\n🔢 `{id}`\n📌 *{}*\n📄 Pages: *{pages}*\n❤️ {fav}\n",
        title_of(g)
    );
    let lang = tags_by_type(g, "language");
    let artists = tags_by_type(g, "artist");
    let parodies = tags_by_type(g, "parody");
    let chars = tags_by_type(g, "character");
    let tags = tags_by_type(g, "tag");
    if !lang.is_empty() {
        teks.push_str(&format!("🌐 {}\n", lang.join(", ")));
    }
    if !artists.is_empty() {
        teks.push_str(&format!("🎨 {}\n", artists.join(", ")));
    }
    if !parodies.is_empty() {
        teks.push_str(&format!("🎬 {}\n", parodies.join(", ")));
    }
    if !chars.is_empty() {
        teks.push_str(&format!("👤 {}\n", chars.join(", ")));
    }
    if !tags.is_empty() {
        teks.push_str(&format!(
            "🏷️ {}\n",
            tags.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    teks.push_str(&format!("\n🔗 {BASE_WEB}{id}/\n\nPilih tombol di bawah:"));
    teks
}

fn aman_gallery(g: &Value) -> bool {
    let mut teks = title_of(g);
    for t in ["language", "artist", "parody", "character", "tag"] {
        teks.push(' ');
        teks.push_str(&tags_by_type(g, t).join(" "));
    }
    aman(&teks)
}

fn pratinjau(ctx: &Ctx, g: &Value) -> Reply {
    if !aman_gallery(g) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let id = g.get("id").map(|v| v.to_string()).unwrap_or_default();
    let cover = cover_urls(g)
        .into_iter()
        .next()
        .and_then(|u| comic::url_gambar(&u));
    let header = KartuHeader::baru()
        .judul("🔞 nhentai")
        .subjudul(format!("🔢 {id}"))
        .media(
            cover
                .map(MediaSource::url)
                .unwrap_or_else(super::api::gambar_placeholder),
        );
    Reply::interactive(format_gallery(g))
        .with_header(header)
        .with_footer("nhentai • pilih aksi")
        .with_button(Tombol::buka_url(
            "🌐 Buka di nhentai",
            format!("{BASE_WEB}{id}/"),
        ))
        .with_button(Tombol::balas_cepat(
            "📄 PDF",
            format!("{}nh pdf {id}", ctx.prefix),
        ))
        .with_button(Tombol::balas_cepat(
            "📦 ZIP",
            format!("{}nh dl {id} zip", ctx.prefix),
        ))
        .with_button(Tombol::balas_cepat(
            "🎲 Random",
            format!("{}nh random", ctx.prefix),
        ))
        .with_reaction("✅")
}

fn keyword_hasil(data: &Value) -> Vec<&Value> {
    for k in ["result", "results", "items"] {
        if let Some(arr) = data.get(k).and_then(Value::as_array) {
            return arr.iter().collect();
        }
    }
    if let Some(arr) = data.as_array() {
        return arr.iter().collect();
    }
    Vec::new()
}

fn ke_hasil(list: &[&Value]) -> Vec<Hasil> {
    list.iter()
        .filter_map(|g| {
            let id = g.get("id").map(|v| v.to_string())?;
            let title = title_of(g);
            let pages = g.get("num_pages").and_then(Value::as_u64).unwrap_or(0);
            let cover = cover_urls(g).into_iter().next();
            let mut desc = format!("📄 {pages} halaman");
            let tags = tags_by_type(g, "tag");
            if !tags.is_empty() {
                desc.push_str(&format!(
                    " · {}",
                    tags.iter().take(4).cloned().collect::<Vec<_>>().join(", ")
                ));
            }
            Some(Hasil {
                id,
                title,
                url: format!(
                    "{BASE_WEB}{}/",
                    g.get("id").map(|v| v.to_string()).unwrap_or_default()
                ),
                cover,
                desc,
            })
        })
        .collect()
}

fn ambil_gallery(ctx: &Ctx, key: &str, id: &str) -> Result<Value, Reply> {
    get_json(ctx, key, &format!("{API}/galleries/{id}"))
}

fn buat_pdf(ctx: &Ctx, g: &Value) -> Reply {
    if !aman_gallery(g) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let id = g.get("id").map(|v| v.to_string()).unwrap_or_default();
    let title = title_of(g);
    let pages = page_urls(g);
    if pages.is_empty() {
        return Reply::text("❌ Tidak ada URL halaman untuk PDF.").with_reaction("❌");
    }
    let judul = format!("{id} {title}");
    let _ = ctx;
    comic::balas_pdf(ctx, &judul, &pages, "https://nhentai.net/", BRAND, 150)
}

fn unduh_arsip(ctx: &Ctx, key: &str, g: &Value, fmt: &str) -> Reply {
    let id = g.get("id").map(|v| v.to_string()).unwrap_or_default();
    let title = title_of(g);
    let url = format!("{API}/galleries/{id}/download?format={fmt}");
    let res = match web::minta_semua(
        ctx.http.as_ref(),
        &auth_call(oktz_plugin_api::HttpMethod::Post, &url, key),
    ) {
        Ok(r) => r,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    if res.status != 200 {
        return buat_pdf(ctx, g);
    }
    let value = res.json().unwrap_or(Value::Null);
    let Some(dl) = value
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| web::url_publik(u))
    else {
        return buat_pdf(ctx, g);
    };
    let req = HttpCall::get(dl)
        .header("User-Agent", UA)
        .header("Referer", "https://nhentai.net/")
        .with_timeout(120_000);
    let data = match web::minta_semua(ctx.http.as_ref(), &req) {
        Ok(r) if r.status == 200 => r.body.bytes().to_vec(),
        _ => return buat_pdf(ctx, g),
    };
    if data.len() < 2000 {
        return buat_pdf(ctx, g);
    }
    let is_pdf = data.starts_with(b"%PDF");
    let (ext, mime) = if is_pdf {
        ("pdf", "application/pdf")
    } else if fmt == "cbz" {
        ("cbz", "application/vnd.comicbook+zip")
    } else {
        ("zip", "application/zip")
    };
    let nama = format!("{id}_{}.{ext}", comic::nama_file_aman(&title));
    Reply::document(MediaSource::bytes(data).with_mimetype(mime), nama)
        .with_caption(format!("📦 *nhentai {ext}*\n📌 {title}\n🔢 `{id}`"))
        .with_reaction("✅")
}

fn cari(ctx: &Ctx, key: &str, q: &str) -> Reply {
    if q.trim().is_empty() {
        return Reply::text(format!("❌ Query kosong.\n`{}nh search miko`", ctx.prefix));
    }
    if !aman(q) {
        return Reply::text("❌ Query ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let url = format!(
        "{API}/search?query={}&page=1&sort=date",
        oktz_scraper::common::encode_uri_component(q)
    );
    let data = match get_json(ctx, key, &url) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let list = keyword_hasil(&data);
    let hasil = ke_hasil(&list);
    comic::balas_cari(ctx, &hasil, q, BRAND, "nh")
}

fn popular(ctx: &Ctx, key: &str) -> Reply {
    let data = match get_json(ctx, key, &format!("{API}/galleries/popular")) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let list = keyword_hasil(&data);
    let hasil = ke_hasil(&list);
    comic::balas_cari(ctx, &hasil, "Popular", BRAND, "nh")
}

fn random(ctx: &Ctx, key: &str) -> Reply {
    let data = match get_json(ctx, key, &format!("{API}/galleries/random")) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let id = data
        .as_u64()
        .map(|n| n.to_string())
        .or_else(|| {
            data.get("id")
                .or_else(|| data.get("gallery_id"))
                .map(|v| v.to_string())
        })
        .or_else(|| {
            data.get("id")
                .and_then(Value::as_u64)
                .map(|n| n.to_string())
        });
    let Some(id) = id else {
        return Reply::text("❌ Random response tidak dikenali.").with_reaction("❌");
    };
    match ambil_gallery(ctx, key, &id) {
        Ok(g) => pratinjau(ctx, &g),
        Err(r) => r,
    }
}

fn tempat_pakai(prefix: &str) -> String {
    format!(
        "📖 *nhentai API v2*\n\n\
         `{prefix}nh <code>` — info + cover\n\
         `{prefix}nh search <q>` — cari\n\
         `{prefix}nh pdf <code>` — PDF\n\
         `{prefix}nh dl <code> zip|cbz` — arsip\n\
         `{prefix}nh random` — random\n\
         `{prefix}nh popular` — populer"
    )
}

#[plugin(
    name = "nhentai",
    alias = ["nh", "nhdoujin"],
    category = "nsfw",
    description = "Info, search, random, popular, PDF, dan arsip nhentai API v2",
    usage = ".nh <code> | .nh search <q> | .nh pdf <code> | .nh dl <code> zip|cbz | .nh random | .nh popular",
    example = ".nh 669881",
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
pub fn nhentai(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    let Some(first) = args.first() else {
        return Reply::text(tempat_pakai(&ctx.prefix));
    };
    let key = api_key();
    if key.is_empty() {
        return Reply::text("❌ `NHENTAI_API_KEY` belum diisi. Set env API key nhentai dulu.")
            .with_reaction("❌");
    }
    let sub = first.to_ascii_lowercase();
    let parts: Vec<&str> = args.iter().map(String::as_str).collect();
    match sub.as_str() {
        "search" | "cari" => cari(&ctx, &key, &parts[1..].join(" ")),
        "random" | "rand" => random(&ctx, &key),
        "popular" | "pop" | "hot" => popular(&ctx, &key),
        "dl" | "download" | "zip" | "cbz" | "pdf" => {
            let mut rest = parts[1..].to_vec();
            let mut fmt = if sub == "zip" || sub == "cbz" {
                sub.clone()
            } else {
                "pdf".to_string()
            };
            let mut archive = sub == "zip" || sub == "cbz";
            if let Some(last) = rest.last() {
                let l = last.to_ascii_lowercase();
                if l == "zip" || l == "cbz" {
                    archive = true;
                    fmt = l;
                    rest.pop();
                }
            }
            let Some(code) = extract_code(&rest.join(" ")) else {
                return Reply::text(format!(
                    "❌ Kode invalid.\n`{}nh pdf 669881` atau `{}nh dl 669881 zip`",
                    ctx.prefix, ctx.prefix
                ))
                .with_reaction("❌");
            };
            let g = match ambil_gallery(&ctx, &key, &code) {
                Ok(g) => g,
                Err(r) => return r,
            };
            if archive {
                unduh_arsip(&ctx, &key, &g, &fmt)
            } else {
                buat_pdf(&ctx, &g)
            }
        }
        _ => {
            let Some(code) = extract_code(&args.join(" ")) else {
                return Reply::text(format!(
                    "❌ Kode tidak ketemu.\n\n{}",
                    tempat_pakai(&ctx.prefix)
                ))
                .with_reaction("❌");
            };
            match ambil_gallery(&ctx, &key, &code) {
                Ok(g) => pratinjau(&ctx, &g),
                Err(r) => r,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_dan_title_pages() {
        assert_eq!(extract_code("liat [669881]").as_deref(), Some("669881"));
        assert_eq!(
            extract_code("https://nhentai.net/g/12345/").as_deref(),
            Some("12345")
        );
        let g = serde_json::json!({"title":{"pretty":"Judul"},"tags":[{"type":"tag","name":"a"}],"pages":[{"path":"1.jpg"}],"thumbnail":"https://t.test/1.jpg"});
        assert_eq!(title_of(&g), "Judul");
        assert_eq!(tags_by_type(&g, "tag"), vec!["a"]);
        assert_eq!(cover_urls(&g), vec!["https://t.test/1.jpg"]);
        assert_eq!(page_urls(&g), vec!["https://i.nhentai.net/1.jpg"]);
    }
}
