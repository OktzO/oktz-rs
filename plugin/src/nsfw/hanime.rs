use std::collections::BTreeMap;

use oktz_plugin_api::kartu::{KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, HttpCall, HttpMethod, MediaSource, Reply, plugin};
use regex::Regex;

use super::comic;
use super::safety::aman;
use super::web;

const BASE: &str = "https://hanimeone.me";
const REF: &str = "https://hanimeone.me/";
const URUTAN: [&str; 3] = ["1080", "720", "480"];
const BATAS_MB: u64 = 100;
const BATAS_UNDUH: u64 = BATAS_MB * 1024 * 1024;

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

fn kualitas_url(url: &str) -> Option<&'static str> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let nama = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    URUTAN.into_iter().find(|q| {
        nama.contains(&format!("{q}p."))
            || nama.contains(&format!("-{q}."))
            || nama.contains(&format!("_{q}."))
    })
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
        if let Some(q) = kualitas_url(u) {
            map.entry(q.to_string()).or_insert_with(|| u.clone());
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
    use rand::RngExt;
    rand::rng().random_range(1..=40u32)
}

fn rand_index(len: usize) -> usize {
    use rand::RngExt;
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

fn ukuran_video(ctx: &Ctx, url: &str) -> Option<u64> {
    let req = HttpCall::new(HttpMethod::Head, url)
        .header("User-Agent", web::UA)
        .header("Referer", REF)
        .terima_semua_status()
        .with_timeout(20_000);
    let res = ctx.http.call(&req).ok()?;
    if res.status >= 400 {
        return None;
    }
    res.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<u64>().ok())
}

fn kandidat_kualitas(meta: &Meta, quality: &str) -> Vec<String> {
    let q = quality.trim().trim_end_matches('p');
    let awal = if !q.is_empty() && meta.download.contains_key(q) {
        q.to_string()
    } else if meta.download.contains_key("480") {
        "480".to_string()
    } else {
        meta.available.first().cloned().unwrap_or_default()
    };
    let batas = awal.parse::<u32>().unwrap_or(0);
    let mut kandidat: Vec<String> = meta
        .available
        .iter()
        .filter(|x| x.parse::<u32>().is_ok_and(|n| n <= batas))
        .cloned()
        .collect();
    kandidat.sort_by(|a, b| {
        b.parse::<u32>()
            .unwrap_or(0)
            .cmp(&a.parse::<u32>().unwrap_or(0))
    });
    if kandidat.is_empty() {
        meta.available.clone()
    } else {
        kandidat
    }
}

struct Pilihan {
    q: String,
    url: String,
    dokumen: bool,
}

fn pilih_video(ctx: &Ctx, meta: &Meta, quality: &str) -> Result<Pilihan, String> {
    let kandidat = kandidat_kualitas(meta, quality);
    if kandidat.is_empty() {
        return Err(format!("Kualitas {quality} tidak tersedia."));
    }
    for q in kandidat {
        let Some(url) = meta.download.get(&q) else {
            continue;
        };
        if !web::url_publik(url) {
            continue;
        }
        let dokumen = ukuran_video(ctx, url).is_some_and(|ukuran| ukuran > BATAS_UNDUH);
        return Ok(Pilihan {
            q,
            url: url.clone(),
            dokumen,
        });
    }
    Err("URL video tidak valid.".to_string())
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
    let pilih = match pilih_video(ctx, &meta, quality) {
        Ok(v) => v,
        Err(e) => return Reply::text(format!("❌ {e}")).with_reaction("❌"),
    };
    let mut caption = format!("🎬 *{}*\n\n🆔 `{}`\n📺 *{}p*", meta.title, id, pilih.q);
    if pilih.dokumen {
        caption.push_str("\n📄 Dikirim sebagai dokumen.");
    }
    if let Some(b) = meta.brand.as_deref() {
        caption.push_str(&format!("\n🏷️ {b}"));
    }
    let media = MediaSource::url(pilih.url).with_mimetype("video/mp4");
    if pilih.dokumen {
        let nama = format!("{}_{}p.mp4", comic::nama_file_aman(&meta.title), pilih.q);
        Reply::document(media, nama)
            .with_caption(caption)
            .with_reaction("✅")
    } else {
        Reply::video(media, caption).with_reaction("✅")
    }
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
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use serde_json::Value;
    use std::sync::Arc;

    #[derive(Debug)]
    struct StubHead {
        ukuran: u64,
    }

    impl StubHead {
        fn jawab(status: u16, body: &[u8], headers: Vec<(String, String)>) -> HttpResponse {
            HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(body.to_vec()),
                    mimetype: None,
                },
                headers,
            }
        }
    }

    impl HttpGet for StubHead {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            if url.contains(".mp4") {
                return Ok(Self::jawab(
                    200,
                    b"",
                    vec![("content-length".into(), self.ukuran.to_string())],
                ));
            }
            Ok(Self::jawab(
                200,
                br#"<title>Video Uji</title><source src="https://cdn.test/v_1080.mp4">"#,
                vec![],
            ))
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma GET/HEAD")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma GET/HEAD")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma GET/HEAD")
        }
    }

    fn inti(mut r: Reply) -> Reply {
        loop {
            match r {
                Reply::Mutate { reply, .. } | Reply::Reaction { reply, .. } => r = *reply,
                other => return other,
            }
        }
    }

    #[test]
    fn video_lebih_dari_100mb_dikirim_sebagai_dokumen() {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "hanime".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            http: Arc::new(StubHead {
                ukuran: BATAS_UNDUH + 1,
            }),
            ..Default::default()
        };
        let r = inti(kirim(&ctx, "123", "1080"));
        let Reply::Document {
            media: Some(MediaSource::Url { url, mimetype }),
            file_name,
            caption,
            ..
        } = r
        else {
            panic!("harus dokumen, dapat {r:?}");
        };
        assert_eq!(url, "https://cdn.test/v_1080.mp4");
        assert_eq!(mimetype.as_deref(), Some("video/mp4"));
        assert_eq!(file_name, "Video_Uji_1080p.mp4");
        assert!(caption.contains("Video Uji"), "{caption}");
    }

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

    #[test]
    fn parse_kualitas_abaikan_id_di_nama_berkas() {
        let html = r#"<source src="https://cdn.test/480123-720p.mp4?token=abc"><source src="https://cdn.test/480123-480p.mp4?token=def">"#;
        let q = parse_qualities(html);
        assert_eq!(
            q.get("720").map(String::as_str),
            Some("https://cdn.test/480123-720p.mp4?token=abc")
        );
        assert_eq!(
            q.get("480").map(String::as_str),
            Some("https://cdn.test/480123-480p.mp4?token=def")
        );
        assert!(!q.contains_key("1080"));
    }

    #[test]
    fn kandidat_turun_kualitas_saat_diminta_terlalu_besar() {
        let mut download = BTreeMap::new();
        download.insert("1080".to_string(), "u1080".to_string());
        download.insert("720".to_string(), "u720".to_string());
        download.insert("480".to_string(), "u480".to_string());
        let meta = Meta {
            download,
            available: vec!["1080".into(), "720".into(), "480".into()],
            ..Default::default()
        };
        assert_eq!(kandidat_kualitas(&meta, "1080"), vec!["1080", "720", "480"]);
        assert_eq!(kandidat_kualitas(&meta, "720"), vec!["720", "480"]);
        assert_eq!(kandidat_kualitas(&meta, "480"), vec!["480"]);
        assert_eq!(kandidat_kualitas(&meta, ""), vec!["480"]);
    }
}
