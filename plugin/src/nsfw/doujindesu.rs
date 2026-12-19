use oktz_plugin_api::kartu::{Kartu, KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use serde::Deserialize;
use serde_json::Value;

use super::api;
use super::safety::{aman, host_diizinkan, url_media_diizinkan};

const WEB: &str = "https://doujin.desu.xxx";
const HOSTS_WEB: &[&str] = &["doujin.desu.xxx", "doujindesu.tv"];
const HOSTS_GAMBAR: &[&str] = &["desu.pics", "desu.xxx"];
const BATAS_CARI: usize = 5;
const BATAS_CHAPTER: usize = 10;

#[derive(Clone, Debug, PartialEq)]
struct Hasil {
    id: String,
    title: String,
    url: String,
    description: String,
    thumbnail: Option<String>,
    media: Option<MediaSource>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Manga {
    #[serde(default)]
    title: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    url: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    rating: Option<f64>,
    #[serde(default)]
    stars: Option<f64>,
    #[serde(default)]
    views: Option<u64>,
    #[serde(default)]
    cover: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    alt_titles: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    chapter_count: Option<usize>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Chapter {
    #[serde(default)]
    id: String,
    #[serde(default)]
    number: Option<f64>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    views: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Detail {
    #[serde(default)]
    manga: Manga,
    #[serde(default)]
    chapters: Vec<Chapter>,
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn parse_hasil(arr: &[Value]) -> Vec<Hasil> {
    let mut out = Vec::new();
    for it in arr {
        let id = it
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let title = it
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let url = it
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let description = it
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let thumbnail = it
            .get("thumbnail")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|u| url_media_diizinkan(u, HOSTS_GAMBAR))
            .map(str::to_string);
        if !valid_id(&id) || title.is_empty() || !aman(&title) || !aman(&description) {
            continue;
        }
        if !host_diizinkan(&url, HOSTS_WEB) {
            continue;
        }
        out.push(Hasil {
            id,
            title,
            url,
            description,
            thumbnail,
            media: None,
        });
        if out.len() == BATAS_CARI {
            break;
        }
    }
    out
}

fn slug_detail(input: &str) -> Option<String> {
    let raw = input.trim();
    if raw.starts_with("https://") || raw.starts_with("http://") {
        let sisa = raw
            .strip_prefix("https://")
            .or_else(|| raw.strip_prefix("http://"))?;
        let (host, path) = sisa.split_once('/')?;
        let host = host.split(':').next()?.to_ascii_lowercase();
        let url_host = format!("https://{host}");
        if !host_diizinkan(&url_host, HOSTS_WEB) {
            return None;
        }
        let path = path.split(['?', '#']).next().unwrap_or(path);
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if segs.len() == 2 && segs[0] == "manga" && valid_id(segs[1]) {
            return Some(segs[1].to_string());
        }
        return None;
    }
    valid_id(raw).then(|| raw.to_string())
}

fn id_chapter(input: &str) -> Option<String> {
    let raw = input.trim();
    if raw.starts_with("https://") || raw.starts_with("http://") {
        let sisa = raw
            .strip_prefix("https://")
            .or_else(|| raw.strip_prefix("http://"))?;
        let (host, path) = sisa.split_once('/')?;
        let host = host.split(':').next()?.to_ascii_lowercase();
        let url_host = format!("https://{host}");
        if !host_diizinkan(&url_host, HOSTS_WEB) {
            return None;
        }
        let path = path.split(['?', '#']).next().unwrap_or(path);
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if segs.len() == 2 && matches!(segs[0], "reader" | "chapter") && valid_id(segs[1]) {
            return Some(segs[1].to_string());
        }
        return None;
    }
    valid_id(raw).then(|| raw.to_string())
}

fn ribuan(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

fn label_tipe(kind: &str) -> String {
    let kind = kind.trim();
    if kind.is_empty() {
        return "Doujindesu".to_string();
    }
    let mut c = kind.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => "Doujindesu".to_string(),
    }
}

fn ringkas(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push_str("...");
    out
}

fn persen_bintang(m: &Manga) -> String {
    match (m.stars, m.rating) {
        (Some(stars), Some(rating)) => format!("⭐ {stars:.2}/5 · {rating:.1}/10"),
        (Some(stars), None) => format!("⭐ {stars:.2}/5"),
        (None, Some(rating)) => format!("⭐ {rating:.1}/10"),
        (None, None) => "⭐ -".to_string(),
    }
}

fn angka_chapter(n: Option<f64>, cadangan: usize) -> String {
    match n.filter(|v| v.is_finite()) {
        Some(v) if v.fract() == 0.0 => format!("{}", v as i64),
        Some(v) => v.to_string(),
        None => cadangan.to_string(),
    }
}

fn lengkapi_media(http: &dyn oktz_plugin_api::HttpGet, hasil: &mut [Hasil]) {
    std::thread::scope(|scope| {
        for h in hasil.iter_mut() {
            let thumb = h.thumbnail.clone();
            scope.spawn(move || {
                h.media = Some(api::gambar_card(http, thumb.as_deref()));
            });
        }
    });
}

fn kartu_cari(h: &Hasil, idx: usize, total: usize, prefix: &str) -> Kartu {
    let media = h.media.clone().unwrap_or_else(api::gambar_placeholder);
    let header = KartuHeader::baru()
        .judul(format!("🔞 Hasil {} dari {total}", idx + 1))
        .subjudul("Doujindesu")
        .media(media);
    let mut body = format!("📚 *{}*", h.title);
    if !h.description.is_empty() {
        body.push_str(&format!("\n🏷️ {}", h.description));
    }
    body.push_str(&format!(
        "\n🔗 {}\n\n👆 Geser untuk lihat hasil lainnya",
        h.url
    ));
    Kartu::baru(body)
        .header(header)
        .footer("Doujindesu • link bisa diklik / tombol detail 📖")
        .tombol(Tombol::balas_cepat(
            "📖 Lihat Detail",
            format!("{prefix}dd detail {}", h.id),
        ))
}

fn teks_cadangan_cari(hasil: &[Hasil], query: &str, prefix: &str) -> String {
    let mut out = format!("🔞 *Doujindesu Search* 🔎\n🔍 Query: *{query}*\n");
    for (i, h) in hasil.iter().enumerate() {
        out.push_str(&format!(
            "\n{}. 📚 *{}*\n   🔗 {}\n   🆔 `{}`\n   📖 `{prefix}dd detail {}`",
            i + 1,
            h.title,
            h.url,
            h.id,
            h.id,
        ));
    }
    out
}

fn cari(ctx: &Ctx, query: &str) -> Reply {
    let query = query.trim();
    if query.is_empty() {
        return Reply::text(tempat_pakai(&ctx.prefix));
    }
    if !aman(query) {
        return Reply::text("❌ Query ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let results = match api::cari(ctx.http.as_ref(), "doujindesu", query, BATAS_CARI) {
        Ok(v) => v,
        Err(e) if e.kosong() => {
            return Reply::text(format!("⚠️ Tidak ada hasil untuk *{query}*.")).with_reaction("❌");
        }
        Err(e) => return galat(ctx, &e.to_string()),
    };
    let mut hasil = parse_hasil(&results);
    if hasil.is_empty() {
        return Reply::text(format!("⚠️ Tidak ada hasil untuk *{query}*.")).with_reaction("❌");
    }
    lengkapi_media(ctx.http.as_ref(), &mut hasil);
    let fallback = teks_cadangan_cari(&hasil, query, &ctx.prefix);
    let mut reply = Reply::interactive(format!(
        "🔞 *Doujindesu Search* 🔎\n🔍 Query: *{query}*\n\n👉 Geser kartu untuk melihat {} hasil teratas.",
        hasil.len()
    ))
    .with_footer("Doujindesu • 🌐 doujin.desu.xxx")
    .with_fallback_teks(fallback);
    for (i, h) in hasil.iter().enumerate() {
        reply = reply.with_card(kartu_cari(h, i, hasil.len(), &ctx.prefix));
    }
    reply.with_reaction("✅")
}

fn kartu_detail(m: &Manga, http: &dyn oktz_plugin_api::HttpGet) -> Reply {
    let judul = m.title.trim();
    let mut body = format!("🔞 *{judul}*");
    if let Some(alt) = m
        .alt_titles
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        body.push_str(&format!("\n📝 _{alt}_"));
    }
    body.push_str("\n━━━━━━━━━━━━━━\n");
    body.push_str(&format!("{}\n", persen_bintang(m)));
    if let Some(views) = m.views {
        body.push_str(&format!("👁️ *Views:* {}\n", ribuan(views)));
    }
    body.push_str(&format!("📚 *Tipe:* {}\n", label_tipe(&m.kind)));
    body.push_str(&format!("📖 *Chapter:* {}\n", m.chapter_count.unwrap_or(0)));
    if let Some(status) = m.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        body.push_str(&format!("📌 *Status:* {status}\n"));
    }
    if let Some(author) = m.author.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        body.push_str(&format!("✍️ *Author:* {author}\n"));
    }
    if !m.genres.is_empty() {
        body.push_str(&format!("🏷️ *Genre:* {}\n", m.genres.join(", ")));
    }
    body.push_str("━━━━━━━━━━━━━━\n");
    if let Some(desc) = m
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        body.push_str(&format!("📖 *Sinopsis:*\n{}", ringkas(desc, 700)));
    }
    let cover = m
        .cover
        .as_deref()
        .filter(|u| url_media_diizinkan(u, HOSTS_GAMBAR));
    let header = KartuHeader::baru()
        .judul("🔞 Doujindesu")
        .subjudul(format!("📚 {}", label_tipe(&m.kind)))
        .media(api::gambar_card(http, cover));
    let url = if host_diizinkan(m.url.trim(), HOSTS_WEB) {
        m.url.trim().to_string()
    } else if valid_id(&m.slug) {
        format!("{WEB}/manga/{}", m.slug)
    } else {
        WEB.to_string()
    };
    Reply::interactive(body)
        .with_header(header)
        .with_footer("Doujindesu • pilih chapter lewat tombol PDF 📄")
        .with_button(Tombol::buka_url("🌐 Buka di Doujindesu", url))
        .with_fallback_teks(format!(
            "🔞 *{judul}*\n{}\n📖 {}",
            label_tipe(&m.kind),
            ringkas(m.description.as_deref().unwrap_or("-"), 700)
        ))
}

fn kartu_chapter(chapters: &[Chapter], prefix: &str) -> Option<Reply> {
    let daftar: Vec<&Chapter> = chapters
        .iter()
        .filter(|c| valid_id(c.id.trim()))
        .take(BATAS_CHAPTER)
        .collect();
    if daftar.is_empty() {
        return None;
    }
    let mut body = format!(
        "📖 *Chapter Terbaru* ({}/{})\n",
        daftar.len(),
        chapters.len()
    );
    let mut kartu = Kartu::baru(String::new()).footer("Klik tombol PDF untuk download chapter 📄");
    for (i, c) in daftar.iter().enumerate() {
        let nomor = angka_chapter(c.number, i + 1);
        let judul = c
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Chapter {nomor}"));
        body.push_str(&format!(
            "\n{}. 📄 *Ch. {nomor}* — {judul}\n   🆔 `{}`",
            i + 1,
            c.id.trim()
        ));
        if let Some(views) = c.views {
            body.push_str(&format!(" • 👁️ {}", ribuan(views)));
        }
        kartu = kartu.tombol(Tombol::balas_cepat(
            format!("📄 PDF Ch.{nomor}"),
            format!("{prefix}dd chapter {}", c.id.trim()),
        ));
    }
    kartu.fallback_teks = Some(body.clone());
    kartu.body = body;
    Some(Reply::Interactive {
        kartu: Box::new(kartu),
    })
}

fn detail(ctx: &Ctx, input: &str) -> Reply {
    let Some(slug) = slug_detail(input) else {
        return Reply::text(format!(
            "❌ Slug/URL Doujindesu tidak valid.\n\n{}",
            tempat_pakai(&ctx.prefix)
        ))
        .with_reaction("❌");
    };
    let body = serde_json::json!({ "url": format!("{WEB}/manga/{slug}") });
    let v = match api::post_json(ctx.http.as_ref(), "/download/doujindesu", &body) {
        Ok(v) => v,
        Err(e) if matches!(e.kode.as_str(), "MEDIA_EMPTY" | "NOT_FOUND") => {
            return Reply::text("⚠️ Manga tidak ditemukan.").with_reaction("❌");
        }
        Err(e) => return galat(ctx, &e.to_string()),
    };
    let data = match v.get("data") {
        Some(d) => d,
        None => return galat(ctx, "respons detail tanpa data"),
    };
    let mut detail: Detail = match serde_json::from_value(data.clone()) {
        Ok(d) => d,
        Err(e) => return galat(ctx, &format!("format detail tidak dikenal: {e}")),
    };
    if detail.manga.chapter_count.is_none() {
        detail.manga.chapter_count = Some(detail.chapters.len());
    }
    if detail.manga.title.trim().is_empty() {
        return Reply::text("⚠️ Manga tidak ditemukan.").with_reaction("❌");
    }
    let teks_cek = format!(
        "{} {} {} {}",
        detail.manga.title,
        detail.manga.alt_titles.as_deref().unwrap_or(""),
        detail.manga.description.as_deref().unwrap_or(""),
        detail.manga.genres.join(" ")
    );
    if !aman(&teks_cek) {
        return Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let mut daftar = vec![kartu_detail(&detail.manga, ctx.http.as_ref())];
    if let Some(card) = kartu_chapter(&detail.chapters, &ctx.prefix) {
        daftar.push(card);
    }
    Reply::sequence(daftar).with_reaction("✅")
}

fn chapter(ctx: &Ctx, input: &str) -> Reply {
    let Some(id) = id_chapter(input) else {
        return Reply::text(format!(
            "❌ ID chapter tidak valid.\n\nContoh: {}dd chapter 674cdd02-6537-494a-a442-78de71d6e8a9",
            ctx.prefix
        ))
        .with_reaction("❌");
    };
    let body = serde_json::json!({ "url": format!("{WEB}/reader/{id}") });
    let pdf = match api::post_pdf(ctx.http.as_ref(), "/download/doujindesu/pdf", &body) {
        Ok(p) => p,
        Err(e) => return galat(ctx, &e.to_string()),
    };
    let nama = format!("doujindesu-{id}.pdf");
    Reply::document(
        MediaSource::bytes(pdf).with_mimetype("application/pdf"),
        nama,
    )
    .with_caption(format!("📄 *Doujindesu PDF*\n🆔 `{id}`"))
    .with_reaction("✅")
}

fn tempat_pakai(prefix: &str) -> String {
    format!(
        "🔞 *Doujindesu*\n\n\
         🔍 `{prefix}dd <query>` — cari judul\n\
         📖 `{prefix}dd detail <slug|url>` — detail manga\n\
         📄 `{prefix}dd chapter <id>` — download chapter PDF\n\n\
         Contoh: `{prefix}dd big shot`"
    )
}

fn galat(ctx: &Ctx, detail: &str) -> Reply {
    tracing::warn!(command = %ctx.command, err = %detail, "doujindesu gagal");
    let s = detail.replace(['\n', '\r'], " ");
    let ringkas: String = s.chars().take(200).collect();
    Reply::text(format!(
        "{}\n\n> `{}`",
        crate::common::error_template(ctx),
        ringkas
    ))
    .with_reaction("❌")
}

#[plugin(
    name = "doujindesu",
    alias = ["dd"],
    category = "nsfw",
    description = "Cari, lihat detail, dan download chapter Doujindesu (PDF)",
    usage = ".dd <query> | .dd detail <slug> | .dd chapter <id>",
    example = ".dd big shot",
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
pub fn doujindesu(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    let Some(first) = args.first() else {
        return Reply::text(tempat_pakai(&ctx.prefix));
    };
    match first.to_ascii_lowercase().as_str() {
        "chapter" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📄 Pakai: {}dd chapter <id>", ctx.prefix))
            } else {
                chapter(&ctx, &sisa)
            }
        }
        "detail" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📖 Pakai: {}dd detail <slug|url>", ctx.prefix))
            } else {
                detail(&ctx, &sisa)
            }
        }
        _ => cari(&ctx, &args.join(" ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Stub {
        status: u16,
        body: Vec<u8>,
        seen: Mutex<Vec<String>>,
    }

    impl Stub {
        fn json(body: &str) -> Arc<Self> {
            Self::status_json(200, body)
        }

        fn status_json(status: u16, body: &str) -> Arc<Self> {
            Arc::new(Self {
                status,
                body: body.as_bytes().to_vec(),
                seen: Mutex::new(Vec::new()),
            })
        }
        fn pdf() -> Arc<Self> {
            Arc::new(Self {
                status: 200,
                body: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            Ok(HttpResponse {
                status: 404,
                body: HttpBody::Bytes {
                    data: Arc::from(Vec::new()),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
        fn post_json(&self, url: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            Ok(HttpResponse {
                status: self.status,
                body: HttpBody::Bytes {
                    data: Arc::from(self.body.clone()),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma JSON")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma JSON")
        }
    }

    fn ctx(http: Arc<Stub>, args: &[&str]) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "doujindesu".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            http,
            args: args.iter().map(|s| s.to_string()).collect(),
            text: args.join(" "),
            ..Default::default()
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

    fn run(http: Arc<Stub>, args: &[&str]) -> Reply {
        (oktz_plugin_api::find("doujindesu").unwrap().handler)(ctx(http, args))
    }

    #[test]
    fn cari_mengirim_carousel_lima_kartu_dengan_detail_dan_link() {
        let mut items = Vec::new();
        for i in 0..6 {
            items.push(serde_json::json!({
                "id": format!("judul-{i}"),
                "title": format!("Judul {i}"),
                "url": format!("https://doujin.desu.xxx/manga/judul-{i}"),
                "description": "Manhwa · ★ 8.9",
                "thumbnail": format!("https://pic.desu.xxx/{i}.webp")
            }));
        }
        let body = serde_json::json!({
            "success": true,
            "data": { "results": items }
        })
        .to_string();
        let http = Stub::json(&body);
        let r = inti(run(http.clone(), &["big", "shot"]));
        let Reply::Interactive { kartu } = r else {
            panic!("harus carousel interactive, dapat {r:?}");
        };
        assert!(kartu.is_carousel());
        assert_eq!(kartu.cards.len(), 5);
        let kartu0 = &kartu.cards[0];
        assert!(kartu0.header.as_ref().unwrap().media.is_some());
        assert_eq!(kartu0.buttons.len(), 1);
        assert_eq!(kartu0.buttons[0].name, "quick_reply");
        assert_eq!(kartu0.buttons[0].params["display_text"], "📖 Lihat Detail");
        assert_eq!(kartu0.buttons[0].params["id"], ".dd detail judul-0");
        assert!(
            kartu0
                .body
                .contains("https://doujin.desu.xxx/manga/judul-0")
        );
        assert_eq!(
            http.seen.lock().unwrap()[0],
            "https://oktzofc.cv/api/v1/search/doujindesu"
        );
    }

    #[test]
    fn detail_menampilkan_cover_metadata_sinopsis_dan_sepuluh_chapter() {
        let chapters: Vec<Value> = (1..=12)
            .rev()
            .map(|n| {
                serde_json::json!({
                    "id": format!("ch-{n}"),
                    "number": n,
                    "title": format!("Big Shot! Chapter {n}"),
                    "url": format!("https://doujin.desu.xxx/reader/ch-{n}"),
                    "views": 15000 + n,
                    "type": "manhwa",
                    "rating": 8.9,
                    "stars": 4.45
                })
            })
            .collect();
        let body = serde_json::json!({
            "success": true,
            "data": {
                "manga": {
                    "title": "Big Shot!",
                    "slug": "big-shot",
                    "url": "https://doujin.desu.xxx/manga/big-shot",
                    "type": "manhwa",
                    "status": "publishing",
                    "rating": 8.9,
                    "stars": 4.45,
                    "views": 438006,
                    "cover": "https://pic.desu.xxx/cover.webp",
                    "author": "Author",
                    "genres": ["Story Arc", "Full Color"],
                    "description": "Sinopsis panjang Big Shot.",
                    "chapter_count": 12
                },
                "chapters": chapters
            }
        })
        .to_string();
        let http = Stub::json(&body);
        let r = inti(run(http.clone(), &["detail", "big-shot"]));
        let Reply::Sequence(daftar) = r else {
            panic!("detail harus sequence 2 kartu, dapat {r:?}");
        };
        assert_eq!(daftar.len(), 2);
        let Reply::Interactive { kartu: detail } = &daftar[0] else {
            panic!("elemen pertama harus kartu detail");
        };
        assert!(detail.header.as_ref().unwrap().media.is_some());
        assert!(detail.body.contains("Big Shot!"));
        assert!(detail.body.contains("⭐ 4.45/5 · 8.9/10"));
        assert!(detail.body.contains("Views:* 438.006"));
        assert!(detail.body.contains("Tipe:* Manhwa"));
        assert!(detail.body.contains("Chapter:* 12"));
        assert!(detail.body.contains("Sinopsis"));
        assert_eq!(detail.buttons.len(), 1);
        assert_eq!(detail.buttons[0].name, "cta_url");
        assert_eq!(
            detail.buttons[0].params["url"],
            "https://doujin.desu.xxx/manga/big-shot"
        );

        let Reply::Interactive { kartu: chapter } = &daftar[1] else {
            panic!("elemen kedua harus kartu chapter");
        };
        assert_eq!(chapter.buttons.len(), 10);
        assert_eq!(chapter.buttons[0].name, "quick_reply");
        assert_eq!(chapter.buttons[0].params["display_text"], "📄 PDF Ch.12");
        assert_eq!(chapter.buttons[0].params["id"], ".dd chapter ch-12");
        assert!(chapter.body.contains("ch-12"));
        assert!(chapter.body.contains("Ch. 12"));
        assert_eq!(
            http.seen.lock().unwrap()[0],
            "https://oktzofc.cv/api/v1/download/doujindesu"
        );
    }

    #[test]
    fn chapter_mengirim_dokumen_pdf() {
        let http = Stub::pdf();
        let id = "88a35403-ba44-4a1a-98fe-576ec9a5b803";
        let r = inti(run(http.clone(), &["chapter", id]));
        let Reply::Document {
            media: Some(MediaSource::Bytes { data, mimetype }),
            file_name,
            ..
        } = r
        else {
            panic!("chapter harus Reply::Document, dapat {r:?}");
        };
        assert_eq!(mimetype.as_deref(), Some("application/pdf"));
        assert_eq!(file_name, format!("doujindesu-{id}.pdf"));
        assert!(data.starts_with(b"%PDF"));
        assert_eq!(
            http.seen.lock().unwrap()[0],
            "https://oktzofc.cv/api/v1/download/doujindesu/pdf"
        );
    }

    #[test]
    fn validasi_slug_id_dan_chapter_url() {
        assert_eq!(slug_detail("big-shot").as_deref(), Some("big-shot"));
        assert_eq!(
            slug_detail("https://doujin.desu.xxx/manga/big-shot").as_deref(),
            Some("big-shot")
        );
        assert_eq!(slug_detail("https://evil.com/manga/x"), None);
        assert_eq!(id_chapter("abc-123").as_deref(), Some("abc-123"));
        assert_eq!(
            id_chapter("https://doujin.desu.xxx/reader/abc-123").as_deref(),
            Some("abc-123")
        );
        assert_eq!(id_chapter("https://evil.com/reader/abc"), None);
        let http = Stub::json("{}");
        let r = inti(run(http.clone(), &["chapter", "../etc"]));
        assert!(
            r.without_mutations()
                .text_body()
                .unwrap()
                .contains("tidak valid")
        );
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn query_terlarang_ditolak_sebelum_http() {
        let http = Stub::json("{}");
        let r = inti(run(http.clone(), &["loli"]));
        assert!(
            r.without_mutations()
                .text_body()
                .unwrap()
                .contains("filter keamanan")
        );
        assert!(http.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn cari_tanpa_hasil_tidak_menampilkan_error_template() {
        let body = r#"{"success":false,"error":{"code":"ALL_PROVIDERS_FAILED","message":"All available providers failed."}}"#;
        let http = Stub::status_json(502, body);
        let r = inti(run(http, &["trstkek"]));
        let teks = r.without_mutations().text_body().unwrap().to_string();
        assert!(teks.contains("Tidak ada hasil"), "{teks}");
        assert!(!teks.contains("kendala"), "{teks}");
    }
}
