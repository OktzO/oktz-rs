use std::collections::BTreeMap;

use oktz_plugin_api::kartu::{KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use regex::Regex;

use super::comic;
use super::safety::aman;
use super::web;

const BASE: &str = "https://hanimeone.me";
const REF: &str = "https://hanimeone.me/";
const URUTAN: [&str; 3] = ["1080", "720", "480"];

#[derive(Default)]
struct Meta {
    id: String,
    title: String,
    thumb: Option<String>,
    download: BTreeMap<String, String>,
    channel: Vec<String>,
    available: Vec<String>,
    brand: Option<String>,
    ep: Option<u32>,
}

fn extract_ids(html: &str) -> Vec<String> {
    let Ok(re) = Regex::new(r"(?i)/(?:watch|download)\?v=(\d+)") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for c in re.captures_iter(html) {
        let id = c[1].to_string();
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

fn channel_ids(html: &str) -> Vec<String> {
    let Ok(re) = Regex::new(
        r#"(?is)class=["'][^"']*playlist-video-card[^"']*["'][\s\S]{0,900}?href=["'][^"']*/watch\?v=(\d+)"#,
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for c in re.captures_iter(html) {
        let id = c[1].to_string();
        if !out.contains(&id) {
            out.push(id);
        }
    }
    if out.len() < 2 {
        return extract_ids(html);
    }
    out
}

fn parse_qualities(html: &str) -> BTreeMap<String, String> {
    let mut all: Vec<String> = Vec::new();
    if let Ok(re) = Regex::new(r#"(?is)<source[^>]+src=["']([^"']+\.mp4[^"']*)["']"#) {
        for c in re.captures_iter(html) {
            all.push(c[1].replace("&amp;", "&"));
        }
    }
    if let Ok(re) = Regex::new(r#"(?i)href=["'](https?://[^"']+\.mp4[^"']*)["']"#) {
        for c in re.captures_iter(html) {
            all.push(c[1].replace("&amp;", "&"));
        }
    }
    if let Ok(re) = Regex::new(r#"(?i)https?://[^\s"'<>]+?\.mp4[^\s"'<>]*"#) {
        for m in re.find_iter(html) {
            all.push(m.as_str().replace("&amp;", "&"));
        }
    }
    let mut map = BTreeMap::new();
    for u in &all {
        let l = u.to_ascii_lowercase();
        for q in URUTAN {
            if l.contains(q) && !map.contains_key(q) {
                map.insert(q.to_string(), u.clone());
            }
        }
    }
    for q in URUTAN {
        if !map.contains_key(q) {
            let terpakai: Vec<&String> = map.values().collect();
            if let Some(cand) = all.iter().find(|u| !terpakai.contains(u)) {
                map.insert(q.to_string(), cand.clone());
            }
        }
    }
    map
}

fn parse_title(html: &str, id: &str) -> String {
    let raw = Regex::new(r"(?is)<title>(.*?)</title>")
        .ok()
        .and_then(|re| re.captures(html))
        .map(|c| web::decode_teks(&c[1]))
        .unwrap_or_default();
    let bersih = Regex::new(r"(?i)\s*[-|–]\s*(?:H動漫|Hanime1\.me|hanimeone\.me|Javchu\.com).*$")
        .ok()
        .map(|re| re.replace(&raw, "").to_string())
        .unwrap_or(raw);
    let t = bersih.trim().trim_start_matches("下載 ").trim().to_string();
    if t.is_empty() {
        format!("Video {id}")
    } else {
        t
    }
}

fn episode(title: &str) -> Option<u32> {
    let re = Regex::new(r"(?i)(?:episode|ep|e|第)\s*(\d+)").ok()?;
    re.captures(title)
        .and_then(|c| c[1].parse::<u32>().ok())
        .filter(|n| *n > 0 && *n < 500)
}

fn meta_of(ctx: &Ctx, id: &str) -> Result<Meta, String> {
    let watch = web::teks_url(
        ctx.http.as_ref(),
        &format!("{BASE}/watch?v={id}"),
        Some(REF),
    )
    .unwrap_or_default();
    let dl = web::teks_url(
        ctx.http.as_ref(),
        &format!("{BASE}/download?v={id}"),
        Some(REF),
    )
    .unwrap_or_default();
    if watch.is_empty() && dl.is_empty() {
        return Err("Gagal buka halaman video.".to_string());
    }
    let from_dl = parse_qualities(&dl);
    let from_watch = parse_qualities(&watch);
    let mut download = BTreeMap::new();
    for q in URUTAN {
        if let Some(u) = from_dl.get(q).or_else(|| from_watch.get(q)) {
            download.insert(q.to_string(), u.clone());
        }
    }
    let available: Vec<String> = URUTAN
        .iter()
        .filter(|q| download.contains_key(**q))
        .map(|q| q.to_string())
        .collect();
    if available.is_empty() {
        return Err("Tidak ada link MP4 yang valid.".to_string());
    }
    let utama = if watch.is_empty() { &dl } else { &watch };
    let title = parse_title(utama, id);
    let thumb = Regex::new(r#"(?is)<meta[^>]+(?:property|name)=["'](?:og:image|twitter:image)["'][^>]+content=["']([^"']+)["']"#)
        .ok()
        .and_then(|re| re.captures(utama).map(|c| c[1].to_string()))
        .or_else(|| Regex::new(r#"(?is)<img[^>]+src=["']([^"']+)["']"#).ok().and_then(|re| re.captures(utama).map(|c| c[1].to_string())))
        .map(|u| if u.starts_with("//") { format!("https:{u}") } else { u })
        .filter(|u| web::url_publik(u));
    let brand = Regex::new(r#"(?i)Brand\s*[/：:]\s*([^\n<]+)"#)
        .ok()
        .and_then(|re| re.captures(utama))
        .map(|c| web::decode_teks(&c[1]));
    let channel = channel_ids(utama);
    Ok(Meta {
        id: id.to_string(),
        title: title.clone(),
        thumb,
        download,
        channel,
        available,
        brand,
        ep: episode(&title),
    })
}

fn resolve_id(ctx: &Ctx, query: &str) -> Result<String, String> {
    let q = query.trim();
    if !q.is_empty() && q.chars().all(|c| c.is_ascii_digit()) {
        return Ok(q.to_string());
    }
    let url = if !q.is_empty() {
        format!(
            "{BASE}/search?query={}",
            oktz_scraper::common::encode_uri_component(q)
        )
    } else {
        let page =
            (oktz_scraper::common::encode_uri_component(&rand_num().to_string())).to_string();
        format!("{BASE}/search?page={page}")
    };
    let html = web::teks_url(ctx.http.as_ref(), &url, Some(REF))?;
    let ids = extract_ids(&html);
    if let Some(id) = ids.get(rand_index(ids.len())) {
        Ok(id.clone())
    } else {
        Err("Tidak menemukan video. Coba query lain.".to_string())
    }
}

fn rand_num() -> u32 {
    use rand::Rng;
    rand::rng().random_range(1..=40u32)
}

fn rand_index(len: usize) -> usize {
    use rand::Rng;
    if len == 0 {
        0
    } else {
        rand::rng().random_range(0..len)
    }
}

fn next_id(meta: &Meta) -> Option<String> {
    if let Some(pos) = meta.channel.iter().position(|x| x == &meta.id) {
        return meta
            .channel
            .get(pos + 1)
            .filter(|x| *x != &meta.id)
            .cloned();
    }
    meta.channel.iter().find(|x| *x != &meta.id).cloned()
}

fn pratinjau(ctx: &Ctx, meta: &Meta, note: &str) -> Reply {
    if !aman(&format!(
        "{} {}",
        meta.title,
        meta.brand.clone().unwrap_or_default()
    )) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let mut body = format!("🎬 *{}*\n\n🆔 `{}`\n", meta.title, meta.id);
    if let Some(ep) = meta.ep {
        body.push_str(&format!("📺 Episode: *{ep}*\n"));
    }
    if !meta.available.is_empty() {
        body.push_str(&format!(
            "🎞️ Tersedia: *{}*\n",
            meta.available
                .iter()
                .map(|q| format!("{q}p"))
                .collect::<Vec<_>>()
                .join(" · ")
        ));
    }
    if let Some(b) = meta.brand.as_deref() {
        body.push_str(&format!("🏷️ {b}\n"));
    }
    if !meta.channel.is_empty() {
        body.push_str(&format!("📺 Channel: {} video\n", meta.channel.len()));
    }
    if !note.is_empty() {
        body.push_str(&format!("\n{note}"));
    }
    body.push_str("\n\n⬇️ *Pilih kualitas di tombol* untuk kirim video.");
    let header = KartuHeader::baru()
        .judul("🔞 Hanime")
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
        .with_footer("Hanime • pilih kualitas / Lanjut");
    if let Some(next) = next_id(meta) {
        kartu = kartu.with_button(Tombol::balas_cepat(
            "▶️ Lanjut",
            format!("{prefix}hanime {next}", prefix = ctx.prefix),
        ));
    }
    kartu = kartu.with_button(Tombol::balas_cepat(
        "🎲 Random",
        format!("{prefix}hanime", prefix = ctx.prefix),
    ));
    for q in meta.available.iter().take(3) {
        kartu = kartu.with_button(Tombol::balas_cepat(
            format!("📥 {q}p"),
            format!("{prefix}hanime get {} {q}", meta.id, prefix = ctx.prefix),
        ));
    }
    kartu.with_reaction("✅")
}

fn kirim(ctx: &Ctx, id: &str, quality: &str) -> Reply {
    let meta = match meta_of(ctx, id) {
        Ok(m) => m,
        Err(e) => return comic::cari_error(ctx, &e),
    };
    if !aman(&format!(
        "{} {}",
        meta.title,
        meta.brand.clone().unwrap_or_default()
    )) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let q = quality.trim().trim_end_matches('p');
    let pilih = if !q.is_empty() && meta.download.contains_key(q) {
        q.to_string()
    } else if meta.download.contains_key("480") {
        "480".to_string()
    } else {
        meta.available.first().cloned().unwrap_or_default()
    };
    let Some(url) = meta.download.get(&pilih) else {
        return Reply::text(format!("❌ Kualitas {quality} tidak tersedia.")).with_reaction("❌");
    };
    if !web::url_publik(url) {
        return Reply::text("❌ URL video tidak valid.").with_reaction("❌");
    }
    let mut caption = format!("🎬 *{}*\n\n🆔 `{}`\n📺 *{pilih}p*", meta.title, id);
    if let Some(b) = meta.brand.as_deref() {
        caption.push_str(&format!("\n🏷️ {b}"));
    }
    Reply::video(
        MediaSource::url(url.clone()).with_mimetype("video/mp4"),
        caption,
    )
    .with_reaction("✅")
}

#[plugin(
    name = "hanime",
    alias = ["hanimerandom"],
    category = "nsfw",
    description = "Preview dan kirim video Hanime dengan pilihan kualitas",
    usage = ".hanime [query|id] | .hanime get <id> <1080|720|480>",
    example = ".hanime marine",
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
pub fn hanime(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    if let Some(first) = args.first()
        && (first.eq_ignore_ascii_case("get")
            || first.eq_ignore_ascii_case("dl")
            || first.eq_ignore_ascii_case("play")
            || first.eq_ignore_ascii_case("download"))
    {
        let Some(id) = args
            .get(1)
            .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
        else {
            return Reply::text(format!("❌ Pakai: {}hanime get <id> <quality>", ctx.prefix))
                .with_reaction("❌");
        };
        let q = args.get(2).map(String::as_str).unwrap_or("480");
        return kirim(&ctx, id, q);
    }
    let query = args.join(" ");
    if query.trim().is_empty() {
        let id = match resolve_id(&ctx, "") {
            Ok(id) => id,
            Err(e) => return comic::cari_error(&ctx, &e),
        };
        return match meta_of(&ctx, &id) {
            Ok(m) => pratinjau(&ctx, &m, "🎲 Random"),
            Err(e) => comic::cari_error(&ctx, &e),
        };
    }
    if query.chars().all(|c| c.is_ascii_digit()) {
        return match meta_of(&ctx, query.trim()) {
            Ok(m) => pratinjau(&ctx, &m, "▶️ Preview ID"),
            Err(e) => comic::cari_error(&ctx, &e),
        };
    }
    if !aman(&query) {
        return Reply::text("❌ Query ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let id = match resolve_id(&ctx, &query) {
        Ok(id) => id,
        Err(e) => return comic::cari_error(&ctx, &e),
    };
    match meta_of(&ctx, &id) {
        Ok(m) => pratinjau(&ctx, &m, &format!("🔎 Search: {query}")),
        Err(e) => comic::cari_error(&ctx, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_kualitas_dan_id() {
        let html = r#"<source src="https://cdn.test/v_1080.mp4"><source src="https://cdn.test/v_720.mp4"><a href="/watch?v=123"></a><a href="/watch?v=456"></a>"#;
        let q = parse_qualities(html);
        assert_eq!(
            q.get("1080").map(String::as_str),
            Some("https://cdn.test/v_1080.mp4")
        );
        assert_eq!(
            q.get("720").map(String::as_str),
            Some("https://cdn.test/v_720.mp4")
        );
        assert_eq!(extract_ids(html), vec!["123", "456"]);
    }
}
