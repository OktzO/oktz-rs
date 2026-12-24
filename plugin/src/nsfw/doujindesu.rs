use oktz_plugin_api::kartu::{Bagian, Baris, Daftar, Kartu, KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use serde::Deserialize;
use serde_json::Value;

use super::api;
use super::comic;
use super::desu_direct;
use super::safety::{aman, host_diizinkan, url_media_diizinkan};
use super::web;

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

fn pisah_halaman(input: &str) -> (String, usize) {
    let tokens: Vec<&str> = input.split_whitespace().collect();
    if tokens.len() > 1
        && let Ok(page) = tokens[tokens.len() - 1].parse::<usize>()
    {
        return (tokens[..tokens.len() - 1].join(" "), page);
    }
    (input.trim().to_string(), 0)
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

fn bersihkan_sinopsis(raw: &str) -> String {
    let mut teks = web::decode_teks(raw);
    for _ in 0..2 {
        let lagi = web::decode_teks(&teks);
        if lagi == teks {
            break;
        }
        teks = lagi;
    }
    if let Some(sisa) = teks.strip_prefix("Sinopsis:") {
        teks = sisa.trim().to_string();
    }
    let lower = teks.to_ascii_lowercase();
    if let Some(pos) = lower.find("download batch") {
        teks.truncate(pos);
        teks = teks.trim().to_string();
    }
    teks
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

fn kartu_cari(h: &Hasil, idx: usize, total: usize, prefix: &str, cmd: &str) -> Kartu {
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
            format!("{prefix}{cmd} detail {}", h.id),
        ))
}

fn teks_cadangan_cari(hasil: &[Hasil], query: &str, prefix: &str, cmd: &str) -> String {
    let mut out = format!("🔞 *Doujindesu Search* 🔎\n🔍 Query: *{query}*\n");
    for (i, h) in hasil.iter().enumerate() {
        out.push_str(&format!(
            "\n{}. 📚 *{}*\n   🔗 {}\n   🆔 `{}`\n   📖 `{prefix}{cmd} detail {}`",
            i + 1,
            h.title,
            h.url,
            h.id,
            h.id,
        ));
    }
    out
}

fn cmd_doujin(ctx: &Ctx) -> &'static str {
    match ctx.command.as_str() {
        "desuxxx" | "desu" | "doujinx" => "desu",
        _ => "dd",
    }
}

fn render_cari(ctx: &Ctx, mut hasil: Vec<Hasil>, label: &str, cmd: &str) -> Reply {
    lengkapi_media(ctx.http.as_ref(), &mut hasil);
    let fallback = teks_cadangan_cari(&hasil, label, &ctx.prefix, cmd);
    let mut reply = Reply::interactive(format!(
        "🔞 *Doujindesu Search* 🔎\n🔍 Query: *{label}*\n\n👉 Geser kartu untuk melihat {} hasil teratas.",
        hasil.len()
    ))
    .with_footer("Doujindesu • 🌐 doujin.desu.xxx")
    .with_fallback_teks(fallback);
    for (i, h) in hasil.iter().enumerate() {
        reply = reply.with_card(kartu_cari(h, i, hasil.len(), &ctx.prefix, cmd));
    }
    reply.with_reaction("✅")
}

fn cari_direct(ctx: &Ctx, query: &str) -> Reply {
    match desu_direct::cari(ctx, query, BATAS_CARI) {
        Ok(list) => {
            let hasil: Vec<Hasil> = list
                .into_iter()
                .filter_map(|h| {
                    let cover = h.cover.filter(|u| url_media_diizinkan(u, HOSTS_GAMBAR));
                    (!h.id.is_empty()
                        && valid_id(&h.id)
                        && !h.title.is_empty()
                        && aman(&format!("{} {}", h.title, h.desc))
                        && host_diizinkan(&h.url, HOSTS_WEB))
                    .then_some(Hasil {
                        id: h.id,
                        title: h.title,
                        url: h.url,
                        description: h.desc,
                        thumbnail: cover,
                        media: None,
                    })
                })
                .collect();
            if hasil.is_empty() {
                Reply::text(format!("⚠️ Tidak ada hasil untuk *{query}*.")).with_reaction("❌")
            } else {
                render_cari(ctx, hasil, query, cmd_doujin(ctx))
            }
        }
        Err(e) => galat(ctx, &e),
    }
}

fn cari(ctx: &Ctx, query: &str) -> Reply {
    let query = query.trim();
    if query.is_empty() {
        return Reply::text(tempat_pakai(&ctx.prefix, cmd_doujin(ctx)));
    }
    if !aman(query) {
        return Reply::text("❌ Query ditolak oleh filter keamanan.").with_reaction("❌");
    }
    let results = match api::cari(ctx.http.as_ref(), "doujindesu", query, BATAS_CARI) {
        Ok(v) => v,
        Err(e) if e.kosong() => {
            return Reply::text(format!("⚠️ Tidak ada hasil untuk *{query}*.")).with_reaction("❌");
        }
        Err(_) => return cari_direct(ctx, query),
    };
    let hasil = parse_hasil(&results);
    if hasil.is_empty() {
        return Reply::text(format!("⚠️ Tidak ada hasil untuk *{query}*.")).with_reaction("❌");
    }
    render_cari(ctx, hasil, query, cmd_doujin(ctx))
}

fn latest(ctx: &Ctx) -> Reply {
    match desu_direct::latest(ctx, 12) {
        Ok(list) => {
            let hasil: Vec<Hasil> = list
                .into_iter()
                .filter_map(|h| {
                    let cover = h.cover.filter(|u| url_media_diizinkan(u, HOSTS_GAMBAR));
                    (!h.id.is_empty()
                        && valid_id(&h.id)
                        && !h.title.is_empty()
                        && aman(&format!("{} {}", h.title, h.desc))
                        && host_diizinkan(&h.url, HOSTS_WEB))
                    .then_some(Hasil {
                        id: h.id,
                        title: h.title,
                        url: h.url,
                        description: h.desc,
                        thumbnail: cover,
                        media: None,
                    })
                })
                .collect();
            if hasil.is_empty() {
                Reply::text("⚠️ Latest kosong.").with_reaction("❌")
            } else {
                render_cari(ctx, hasil, "Latest", cmd_doujin(ctx))
            }
        }
        Err(e) => galat(ctx, &e),
    }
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
        .with_footer("Doujindesu • pilih chapter lewat menu PDF 📄")
        .with_button(Tombol::buka_url("🌐 Buka di Doujindesu", url))
        .with_fallback_teks(format!(
            "🔞 *{judul}*\n{}\n📖 {}",
            label_tipe(&m.kind),
            ringkas(m.description.as_deref().unwrap_or("-"), 700)
        ))
}

#[cfg(test)]
fn kartu_chapter(chapters: &[Chapter], prefix: &str, slug: &str, page: usize) -> Option<Reply> {
    kartu_chapter_cmd(chapters, prefix, slug, page, "dd")
}

fn kartu_chapter_cmd(
    chapters: &[Chapter],
    prefix: &str,
    slug: &str,
    page: usize,
    cmd: &str,
) -> Option<Reply> {
    let semua: Vec<&Chapter> = chapters.iter().filter(|c| valid_id(c.id.trim())).collect();
    if semua.is_empty() {
        return None;
    }
    let total = semua.len();
    let halaman_maks = total.saturating_sub(1) / BATAS_CHAPTER;
    let page = page.min(halaman_maks);
    let mulai = page * BATAS_CHAPTER;
    let selesai = (mulai + BATAS_CHAPTER).min(total);
    let daftar = &semua[mulai..selesai];
    let body = format!(
        "📖 *Daftar Chapter* ({}-{} dari {})\n> Pilih chapter dari menu untuk download PDF 📄",
        mulai + 1,
        selesai,
        total
    );
    let mut bagian = Bagian::baru("Pilih chapter untuk download PDF");
    for (i, c) in daftar.iter().enumerate() {
        let nomor = angka_chapter(c.number, mulai + i + 1);
        let judul = c
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Chapter {nomor}"));
        let judul = ringkas(&judul, 60);
        let mut deskripsi = String::from("📥 Download PDF");
        if let Some(views) = c.views {
            deskripsi.push_str(&format!(" • 👁️ {}", ribuan(views)));
        }
        bagian = bagian.baris(
            Baris::baru(
                format!("📄 Ch. {nomor} — {judul}"),
                format!("{prefix}{cmd} chapter {}", c.id.trim()),
            )
            .description(deskripsi),
        );
    }
    if page > 0 {
        let baru_mulai = (page - 1) * BATAS_CHAPTER;
        let baru_selesai = (baru_mulai + BATAS_CHAPTER).min(total);
        bagian = bagian.baris(
            Baris::baru(
                "➡️ Chapter Lebih Baru",
                format!("{prefix}{cmd} chapters {slug} {}", page - 1),
            )
            .description(format!(
                "Chapter {}-{} (lebih baru)",
                baru_mulai + 1,
                baru_selesai
            )),
        );
    }
    if selesai < total {
        let lanjut_selesai = (selesai + BATAS_CHAPTER).min(total);
        bagian = bagian.baris(
            Baris::baru(
                "⬅️ Chapter Sebelumnya",
                format!("{prefix}{cmd} chapters {slug} {}", page + 1),
            )
            .description(format!(
                "Chapter {}-{} (lebih lama)",
                selesai + 1,
                lanjut_selesai
            )),
        );
    }
    let menu = Daftar::baru("📖 Chapter").bagian(bagian).icon("DEFAULT");
    let mut kartu = Kartu::baru(body.clone())
        .footer("Doujindesu • pilih chapter di menu untuk download PDF 📄")
        .tombol(Tombol::pilih(&menu));
    kartu.fallback_teks = Some(format!("{body}\n🆔 `{slug}`"));
    Some(Reply::Interactive {
        kartu: Box::new(kartu),
    })
}

fn ambil_detail_direct(ctx: &Ctx, slug: &str) -> Result<Detail, Box<Reply>> {
    let d = desu_direct::detail(ctx, slug).map_err(|e| {
        if e.to_ascii_lowercase().contains("tidak ditemukan") {
            Box::new(Reply::text("⚠️ Manga tidak ditemukan.").with_reaction("❌"))
        } else {
            Box::new(galat(ctx, &e))
        }
    })?;
    let synopsis = bersihkan_sinopsis(&d.synopsis);
    if !aman(&format!("{} {}", d.title, synopsis)) {
        return Err(Box::new(
            Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌"),
        ));
    }
    let chapters: Vec<Chapter> = d
        .chapters
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let num = (d.chapters.len() - i) as f64;
            Chapter {
                id: c.url.clone(),
                number: Some(num),
                title: Some(c.title.clone()),
                views: None,
            }
        })
        .collect();
    Ok(Detail {
        manga: Manga {
            title: d.title,
            slug: slug.to_string(),
            url: d.url,
            cover: d.cover,
            description: Some(synopsis),
            chapter_count: Some(chapters.len()),
            ..Default::default()
        },
        chapters,
    })
}

fn ambil_detail(ctx: &Ctx, slug: &str) -> Result<Detail, Box<Reply>> {
    let body = serde_json::json!({ "url": format!("{WEB}/manga/{slug}") });
    let v = match api::post_json(ctx.http.as_ref(), "/download/doujindesu", &body) {
        Ok(v) => v,
        Err(e) if matches!(e.kode.as_str(), "MEDIA_EMPTY" | "NOT_FOUND") => {
            return ambil_detail_direct(ctx, slug);
        }
        Err(_) => return ambil_detail_direct(ctx, slug),
    };
    let data = match v.get("data") {
        Some(d) => d,
        None => return Err(Box::new(galat(ctx, "respons detail tanpa data"))),
    };
    let mut detail: Detail = match serde_json::from_value(data.clone()) {
        Ok(d) => d,
        Err(e) => {
            return Err(Box::new(galat(
                ctx,
                &format!("format detail tidak dikenal: {e}"),
            )));
        }
    };
    if detail.manga.chapter_count.is_none() {
        detail.manga.chapter_count = Some(detail.chapters.len());
    }
    detail.manga.description = detail
        .manga
        .description
        .take()
        .map(|d| bersihkan_sinopsis(&d))
        .filter(|d| !d.is_empty());
    if detail.manga.title.trim().is_empty() {
        return Err(Box::new(
            Reply::text("⚠️ Manga tidak ditemukan.").with_reaction("❌"),
        ));
    }
    let teks_cek = format!(
        "{} {} {} {}",
        detail.manga.title,
        detail.manga.alt_titles.as_deref().unwrap_or(""),
        detail.manga.description.as_deref().unwrap_or(""),
        detail.manga.genres.join(" ")
    );
    if !aman(&teks_cek) {
        return Err(Box::new(
            Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌"),
        ));
    }
    Ok(detail)
}

fn detail(ctx: &Ctx, input: &str) -> Reply {
    let (slug_input, page) = pisah_halaman(input);
    let Some(slug) = slug_detail(&slug_input) else {
        return Reply::text(format!(
            "❌ Slug/URL Doujindesu tidak valid.\n\n{}",
            tempat_pakai(&ctx.prefix, cmd_doujin(ctx))
        ))
        .with_reaction("❌");
    };
    let detail = match ambil_detail(ctx, &slug) {
        Ok(d) => d,
        Err(r) => return *r,
    };
    let mut daftar = vec![kartu_detail(&detail.manga, ctx.http.as_ref())];
    if let Some(card) =
        kartu_chapter_cmd(&detail.chapters, &ctx.prefix, &slug, page, cmd_doujin(ctx))
    {
        daftar.push(card);
    }
    Reply::sequence(daftar).with_reaction("✅")
}

fn chapters(ctx: &Ctx, input: &str) -> Reply {
    let (slug_input, page) = pisah_halaman(input);
    let Some(slug) = slug_detail(&slug_input) else {
        return Reply::text(format!(
            "❌ Slug/URL Doujindesu tidak valid.\n\n{}",
            tempat_pakai(&ctx.prefix, cmd_doujin(ctx))
        ))
        .with_reaction("❌");
    };
    let detail = match ambil_detail(ctx, &slug) {
        Ok(d) => d,
        Err(r) => return *r,
    };
    match kartu_chapter_cmd(&detail.chapters, &ctx.prefix, &slug, page, cmd_doujin(ctx)) {
        Some(r) => r.with_reaction("✅"),
        None => Reply::text("⚠️ Chapter tidak ditemukan.").with_reaction("❌"),
    }
}

fn ambil_chapter_primary(ctx: &Ctx, id: &str) -> Result<comic::ChapterData, String> {
    let body = serde_json::json!({ "url": format!("{WEB}/reader/{id}") });
    let v = api::post_json(ctx.http.as_ref(), "/download/doujindesu/chapter", &body)
        .map_err(|e| e.to_string())?;
    let data = v
        .get("data")
        .ok_or_else(|| "respons chapter tanpa data".to_string())?;
    let images: Vec<String> = data
        .get("pages")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    p.get("download_url")
                        .or_else(|| p.get("url"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|u| !u.is_empty())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    if images.is_empty() {
        return Err("Chapter tanpa gambar.".to_string());
    }
    let chapter = data.get("chapter").unwrap_or(&Value::Null);
    let manga = data.get("manga").unwrap_or(&Value::Null);
    let manga_title = manga
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Doujindesu")
        .to_string();
    let title = chapter
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let num = chapter.get("number").and_then(Value::as_f64);
            match num {
                Some(n) if n.fract() == 0.0 => format!("{manga_title} — Ch.{}", n as i64),
                Some(n) => format!("{manga_title} — Ch.{n}"),
                None => manga_title.clone(),
            }
        });
    let tautan = |kunci: &str| {
        chapter
            .get(kunci)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("{WEB}/reader/{s}"))
    };
    let manga_url = manga
        .get("slug")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("{WEB}/manga/{s}"));
    Ok(comic::ChapterData {
        title,
        images,
        next: tautan("next_id"),
        prev: tautan("prev_id"),
        manga_url,
        manga_title: Some(manga_title),
    })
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
        Err(_) => {
            let data = match desu_direct::chapter(ctx, &id) {
                Ok(d) => d,
                Err(e) => return galat(ctx, &e),
            };
            return comic::balas_pdf(ctx, &data.title, &data.images, WEB, "Doujindesu", 150);
        }
    };
    let nama = format!("doujindesu-{id}.pdf");
    Reply::document(
        MediaSource::bytes(pdf).with_mimetype("application/pdf"),
        nama,
    )
    .with_caption(format!("📄 *Doujindesu PDF*\n🆔 `{id}`"))
    .with_reaction("✅")
}

fn baca(ctx: &Ctx, input: &str) -> Reply {
    let Some(id) = id_chapter(input) else {
        return Reply::text(format!(
            "❌ ID chapter tidak valid.\n\nContoh: {}dd read 674cdd02-6537-494a-a442-78de71d6e8a9",
            ctx.prefix
        ))
        .with_reaction("❌");
    };
    let data = match ambil_chapter_primary(ctx, &id) {
        Ok(d) => d,
        Err(_) => match desu_direct::chapter(ctx, &id) {
            Ok(d) => d,
            Err(e) => return galat(ctx, &e),
        },
    };
    comic::balas_baca(ctx, &data, "Doujindesu", cmd_doujin(ctx), WEB)
}

fn tempat_pakai(prefix: &str, cmd: &str) -> String {
    format!(
        "🔞 *Doujindesu*\n\n\
         🔍 `{prefix}{cmd} <query>` — cari judul\n\
         📖 `{prefix}{cmd} detail <slug|url>` — detail manga\n\
         🆕 `{prefix}{cmd} latest` — update terbaru\n\
         📄 `{prefix}{cmd} chapter <id>` / `{prefix}{cmd} pdf <id>` — download PDF\n\
         📖 `{prefix}{cmd} read <id>` — baca gambar\n\n\
         Contoh: `{prefix}{cmd} big shot`"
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
    alias = ["dd", "doudesu"],
    category = "nsfw",
    description = "Cari, detail, latest, baca, dan PDF Doujindesu (OKTZ API + fallback direct)",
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
pub(crate) fn jalankan(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    let cmd = cmd_doujin(&ctx);
    let Some(first) = args.first() else {
        return Reply::text(tempat_pakai(&ctx.prefix, cmd));
    };
    match first.to_ascii_lowercase().as_str() {
        "chapter" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📖 Pakai: {}{} chapter <id>", ctx.prefix, cmd))
            } else if cmd == "desu" {
                baca(&ctx, &sisa)
            } else {
                chapter(&ctx, &sisa)
            }
        }
        "pdf" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📄 Pakai: {}{} pdf <id>", ctx.prefix, cmd))
            } else {
                chapter(&ctx, &sisa)
            }
        }
        "read" | "baca" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📖 Pakai: {}{} read <id>", ctx.prefix, cmd))
            } else {
                baca(&ctx, &sisa)
            }
        }
        "detail" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!("📖 Pakai: {}{} detail <slug|url>", ctx.prefix, cmd))
            } else {
                detail(&ctx, &sisa)
            }
        }
        "chapters" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                Reply::text(format!(
                    "📖 Pakai: {}{} chapters <slug> <halaman>",
                    ctx.prefix, cmd
                ))
            } else {
                chapters(&ctx, &sisa)
            }
        }
        "latest" | "update" | "new" => latest(&ctx),
        _ => cari(&ctx, &args.join(" ")),
    }
}

pub fn doujindesu(ctx: Ctx) -> Reply {
    jalankan(ctx)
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
        assert_eq!(chapter.buttons.len(), 1);
        assert_eq!(chapter.buttons[0].name, "single_select");
        assert_eq!(chapter.buttons[0].params["title"], "📖 Chapter");
        let rows = chapter.buttons[0].params["sections"][0]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 11);
        assert!(
            rows[0]["title"].as_str().unwrap().contains("Ch. 12"),
            "{}",
            rows[0]["title"]
        );
        assert_eq!(rows[0]["id"], ".dd chapter ch-12");
        assert!(
            rows[0]["description"]
                .as_str()
                .unwrap()
                .contains("Download PDF")
        );
        assert_eq!(rows[9]["id"], ".dd chapter ch-3");
        assert!(
            rows[10]["title"]
                .as_str()
                .unwrap()
                .contains("Chapter Sebelumnya")
        );
        assert_eq!(rows[10]["id"], ".dd chapters big-shot 1");
        assert!(chapter.body.contains("1-10 dari 12"), "{}", chapter.body);
        assert_eq!(
            http.seen.lock().unwrap()[0],
            "https://oktzofc.cv/api/v1/download/doujindesu"
        );
    }

    #[test]
    fn chapter_halaman_sebelumnya_dan_lebih_baru() {
        let chapters: Vec<Chapter> = (1..=12)
            .rev()
            .map(|n| Chapter {
                id: format!("ch-{n}"),
                number: Some(n as f64),
                title: Some(format!("Big Shot! Chapter {n}")),
                views: Some(15000 + n),
            })
            .collect();
        let Reply::Interactive { kartu } = kartu_chapter(&chapters, ".", "big-shot", 1).unwrap()
        else {
            panic!("harus kartu chapter");
        };
        let rows = kartu.buttons[0].params["sections"][0]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["id"], ".dd chapter ch-2");
        assert_eq!(rows[1]["id"], ".dd chapter ch-1");
        assert!(rows[2]["title"].as_str().unwrap().contains("Lebih Baru"));
        assert_eq!(rows[2]["id"], ".dd chapters big-shot 0");
        assert!(kartu.body.contains("11-12 dari 12"), "{}", kartu.body);
    }

    #[test]
    fn pisah_halaman_memisahkan_slug_dan_halaman() {
        assert_eq!(pisah_halaman("big-shot"), ("big-shot".into(), 0));
        assert_eq!(pisah_halaman("big-shot 2"), ("big-shot".into(), 2));
        assert_eq!(
            pisah_halaman("https://doujin.desu.xxx/manga/big-shot 1"),
            ("https://doujin.desu.xxx/manga/big-shot".into(), 1)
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
    fn sinopsis_html_dibersihkan() {
        let raw = "&lt;p&gt;&lt;strong&gt;Sinopsis:&lt;/strong&gt;&lt;br /&gt;\r\nLaki-laki menimpa&amp;nbsp;padaku... &amp;quot;Sekarang kau harus memuaskan laki-laki.&amp;quot;&lt;/p&gt;\r\n\r\n&lt;p&gt;&lt;strong&gt;Download Batch&lt;/strong&gt; &lt;img src=&quot;https://images2.imgbox.com/x.png&quot; /&gt;&lt;br /&gt;\r\n&lt;a href=&quot;https://www.mirrored.to/x&quot;&gt;Chapter 01-10&lt;/a&gt;&lt;/p&gt;";
        let bersih = bersihkan_sinopsis(raw);
        assert_eq!(
            bersih,
            "Laki-laki menimpa padaku... \"Sekarang kau harus memuaskan laki-laki.\""
        );
        assert!(!bersih.contains('<'));
        assert!(!bersih.contains("&lt;"));
        assert!(!bersih.contains("Download Batch"));
    }

    #[test]
    fn baca_chapter_utama_lewat_oktz_api() {
        let id = "81a1764c-3350-4584-96ea-97f061c0e855";
        let body = serde_json::json!({
            "success": true,
            "data": {
                "chapter": {
                    "id": id,
                    "number": 68,
                    "title": "Big Shot Chapter 68",
                    "prev_id": "b0046af4-fbd8-4939-ae95-f01681b8b992"
                },
                "manga": {"slug": "big-shot", "title": "Big Shot"},
                "pages": [
                    {"download_url": "https://oktzofc.cv/api/v1/download/a"},
                    {"download_url": "https://oktzofc.cv/api/v1/download/b"}
                ]
            }
        })
        .to_string();
        let http = Stub::json(&body);
        let r = inti(run(http.clone(), &["read", id]));
        let Reply::Sequence(pesan) = r else {
            panic!("baca harus Reply::Sequence, dapat {r:?}");
        };
        assert_eq!(pesan.len(), 3);
        assert_eq!(
            http.seen.lock().unwrap()[0],
            "https://oktzofc.cv/api/v1/download/doujindesu/chapter"
        );
        assert!(
            http.seen
                .lock()
                .unwrap()
                .iter()
                .all(|u| !u.contains("doujin.desu.xxx/api"))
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
    #[derive(Debug)]
    struct StubFallback {
        seen: Mutex<Vec<String>>,
    }

    impl HttpGet for StubFallback {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            let body = if url.contains("doujin.desu.xxx/api/manga?search=") {
                r#"{"data":[{"slug":"big-shot","title":"Big Shot","type":"manhwa","cover_url":"https://pic.desu.xxx/c.jpg"}]}"#.to_string()
            } else {
                String::new()
            };
            Ok(HttpResponse {
                status: if body.is_empty() { 404 } else { 200 },
                body: HttpBody::Bytes {
                    data: Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
        fn post_json(&self, url: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            Ok(HttpResponse {
                status: 500,
                body: HttpBody::Bytes {
                    data: Arc::from(
                        br#"{"success":false,"error":{"code":"UPSTREAM","message":"fail"}}"#
                            .to_vec(),
                    ),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!()
        }
    }

    #[test]
    fn cari_fallback_ke_direct_saat_oktz_error() {
        let lama = std::env::var("DESU_APP_SECRET").ok();
        unsafe {
            std::env::set_var("DESU_APP_SECRET", "test-secret");
        }
        let stub = Arc::new(StubFallback {
            seen: Mutex::new(Vec::new()),
        });
        let http: Arc<dyn HttpGet> = stub.clone();
        let run_ctx = Ctx {
            prefix: ".".into(),
            command: "doujindesu".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            http: http.clone(),
            args: vec!["big".into(), "shot".into()],
            text: "big shot".into(),
            ..Default::default()
        };
        let r = inti((oktz_plugin_api::find("doujindesu").unwrap().handler)(
            run_ctx,
        ));
        let Reply::Interactive { kartu } = r else {
            panic!("harus carousel");
        };
        assert_eq!(kartu.cards.len(), 1);
        assert!(kartu.cards[0].body.contains("Big Shot"));
        let seen = stub.seen.lock().unwrap();
        assert!(
            seen.iter()
                .any(|u| u.contains("doujin.desu.xxx/api/manga?search=")),
            "{seen:?}"
        );
        drop(seen);
        unsafe {
            match lama {
                Some(v) => std::env::set_var("DESU_APP_SECRET", v),
                None => std::env::remove_var("DESU_APP_SECRET"),
            }
        }
    }
}
