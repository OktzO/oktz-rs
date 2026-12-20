use std::collections::HashMap;

use oktz_plugin_api::kartu::{Bagian, Baris, Daftar, Kartu, KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, HttpGet, MediaSource, Reply, plugin};
use serde::Deserialize;
use serde_json::Value;

use super::api;
use super::safety::{aman, host_diizinkan, url_media_diizinkan};

const WEB: &str = "https://nekopoi.care";
const BATAS_CARI: usize = 5;
const BATAS_BUTTON: usize = 10;

#[derive(Clone, Debug, PartialEq)]
struct Hasil {
    id: String,
    title: String,
    url: String,
    thumbnail: Option<String>,
    media: Option<MediaSource>,
}

#[derive(Clone, Debug, PartialEq)]
struct Opsi {
    label: String,
    url: String,
    stream: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Link {
    #[serde(default)]
    name: String,
    #[serde(default)]
    quality: String,
    #[serde(default)]
    url: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Stream {
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Detail {
    #[serde(default)]
    title: String,
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(default)]
    post_url: Option<String>,
    #[serde(default)]
    links: Vec<Link>,
    #[serde(default)]
    streams: Vec<Stream>,
}

fn parse_hasil(arr: &[Value]) -> Vec<Hasil> {
    let mut out = Vec::new();
    for it in arr {
        let id = it
            .get("id")
            .map(|v| match v {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .unwrap_or_default();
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
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if title.is_empty() || !aman(&title) || !host_diizinkan(&url, &["nekopoi.care"]) {
            continue;
        }
        let thumbnail = it
            .get("thumbnail")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|u| url_media_diizinkan(u, &["nekopoi.care"]))
            .map(str::to_string);
        out.push(Hasil {
            id,
            title,
            url,
            thumbnail,
            media: None,
        });
        if out.len() == BATAS_CARI {
            break;
        }
    }
    out
}

fn lengkapi_thumbnail(http: &dyn HttpGet, hasil: &mut [Hasil]) {
    if hasil.iter().all(|h| h.thumbnail.is_some()) {
        return;
    }
    let ids: Vec<String> = hasil
        .iter()
        .filter(|h| h.thumbnail.is_none() && h.id.chars().all(|c| c.is_ascii_digit()))
        .map(|h| h.id.clone())
        .collect();
    if ids.is_empty() {
        return;
    }
    let Ok(v) = api::get_json(http, &api::url_wp_posts(&ids)) else {
        return;
    };
    let Some(arr) = v.as_array() else {
        return;
    };
    let mut peta: HashMap<String, String> = HashMap::new();
    for post in arr {
        let id = match post.get("id") {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Number(n)) => n.to_string(),
            _ => continue,
        };
        let thumb = post
            .pointer("/_embedded/wp:featuredmedia/0/source_url")
            .and_then(Value::as_str)
            .filter(|u| url_media_diizinkan(u, &["nekopoi.care"]));
        if let Some(thumb) = thumb {
            peta.insert(id, thumb.to_string());
        }
    }
    for h in hasil.iter_mut() {
        if h.thumbnail.is_none()
            && let Some(thumb) = peta.get(&h.id)
        {
            h.thumbnail = Some(thumb.clone());
        }
    }
}

fn url_post(input: &str) -> Option<String> {
    let raw = input.trim();
    if raw.chars().all(|c| c.is_ascii_digit()) && !raw.is_empty() {
        return Some(format!("{WEB}/?p={raw}"));
    }
    if (raw.starts_with("http://") || raw.starts_with("https://"))
        && host_diizinkan(raw, &["nekopoi.care"])
    {
        return Some(raw.to_string());
    }
    None
}

fn id_post(post_url: &str, input: &str) -> String {
    if let Some(id) = post_url
        .split("?p=")
        .nth(1)
        .and_then(|s| s.split(['&', '#']).next())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
    {
        return id.to_string();
    }
    let input = input.trim();
    if !input.is_empty() && input.chars().all(|c| c.is_ascii_digit()) {
        return input.to_string();
    }
    post_url.to_string()
}

fn link_berguna(l: &Link) -> bool {
    let url = l.url.trim();
    let nama = l.name.trim().to_ascii_lowercase();
    if !url.starts_with("https://") {
        return false;
    }
    let host = url
        .strip_prefix("https://")
        .and_then(|s| s.split(['/', '?', '#']).next())
        .and_then(|s| s.split('@').next_back())
        .and_then(|s| s.split(':').next())
        .unwrap_or("")
        .to_ascii_lowercase();
    if host.is_empty()
        || host == "nekopoi.care"
        || host.ends_with(".nekopoi.care")
        || host == "bit.ly"
        || host == "cutt.ly"
        || host == "slotgue.shop"
    {
        return false;
    }
    matches!(
        nama.as_str(),
        "mp4upload" | "pixeldrain" | "mirror" | "zippy" | "mega" | "mediafire" | "googledrive"
    ) || host_diizinkan(url, &["ouo.io", "ouo.press"])
}

fn download_berguna(links: &[Link]) -> Vec<&Link> {
    let mut out: Vec<&Link> = Vec::new();
    for l in links {
        if !link_berguna(l) {
            continue;
        }
        if out.iter().any(|x| x.url.trim() == l.url.trim()) {
            continue;
        }
        out.push(l);
    }
    out
}

fn stream_berguna(streams: &[Stream]) -> Vec<&Stream> {
    let mut out: Vec<&Stream> = Vec::new();
    for s in streams {
        let url = s.url.trim();
        if !url.starts_with("https://") {
            continue;
        }
        if out.iter().any(|x| x.url.trim() == url) {
            continue;
        }
        out.push(s);
    }
    out
}

fn label_stream(s: &Stream, idx: usize) -> String {
    let nama = s.name.trim();
    if nama.is_empty() {
        format!("Stream {}", idx + 1)
    } else {
        nama.to_string()
    }
}

fn label_download(l: &Link) -> String {
    let quality = l.quality.trim();
    let name = l.name.trim();
    match (quality.is_empty(), name.is_empty()) {
        (false, false) => format!("{quality} {name}"),
        (false, true) => quality.to_string(),
        (true, false) => name.to_string(),
        (true, true) => "Download".to_string(),
    }
}

fn opsi_link(downloads: &[&Link], streams: &[&Stream]) -> Vec<Opsi> {
    let mut out = Vec::new();
    for (i, s) in streams.iter().take(3).enumerate() {
        out.push(Opsi {
            label: format!("▶️ {}", label_stream(s, i)),
            url: s.url.trim().to_string(),
            stream: true,
        });
    }
    for l in downloads {
        if out.len() == BATAS_BUTTON {
            break;
        }
        out.push(Opsi {
            label: format!("📥 {}", label_download(l)),
            url: l.url.trim().to_string(),
            stream: false,
        });
    }
    out
}

fn lengkapi_media(http: &dyn HttpGet, hasil: &mut [Hasil]) {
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
    Kartu::baru(format!(
        "🎬 *{}*\n🆔 Post #{}\n🔗 {}\n\n👆 Geser untuk lihat hasil lainnya",
        h.title, h.id, h.url
    ))
    .header(
        KartuHeader::baru()
            .judul(format!("🔞 Hasil {} dari {total}", idx + 1))
            .subjudul("Nekopoi")
            .media(media),
    )
    .footer("Nekopoi • link bisa diklik / tombol detail 📖")
    .tombol(Tombol::balas_cepat(
        "📖 Lihat Detail",
        format!("{prefix}nekopoi detail {}", h.id),
    ))
}

fn teks_cadangan_cari(hasil: &[Hasil], query: &str, prefix: &str) -> String {
    let mut out = format!("🔞 *Nekopoi Search* 🔎\n🔍 Query: *{query}*\n");
    for (i, h) in hasil.iter().enumerate() {
        out.push_str(&format!(
            "\n{}. 🎬 *{}*\n   🔗 {}\n   📖 `{prefix}nekopoi detail {}`",
            i + 1,
            h.title,
            h.url,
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
    let results = match api::cari(ctx.http.as_ref(), "nekopoi", query, BATAS_CARI) {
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
    lengkapi_thumbnail(ctx.http.as_ref(), &mut hasil);
    lengkapi_media(ctx.http.as_ref(), &mut hasil);
    let fallback = teks_cadangan_cari(&hasil, query, &ctx.prefix);
    let mut reply = Reply::interactive(format!(
        "🔞 *Nekopoi Search* 🔎\n🔍 Query: *{query}*\n\n👉 Geser kartu untuk melihat {} hasil teratas.",
        hasil.len()
    ))
    .with_footer("Nekopoi • 🌐 nekopoi.care")
    .with_fallback_teks(fallback);
    for (i, h) in hasil.iter().enumerate() {
        reply = reply.with_card(kartu_cari(h, i, hasil.len(), &ctx.prefix));
    }
    reply.with_reaction("✅")
}

fn daftar_opsi(opsi: &[Opsi], post_ref: &str, prefix: &str) -> Daftar {
    let mut bagian = Bagian::baru("Pilih video untuk dikirim ke WhatsApp");
    for (i, o) in opsi.iter().enumerate() {
        let deskripsi = if o.stream {
            "Stream • kirim video ke WhatsApp"
        } else {
            "Download • kirim video ke WhatsApp"
        };
        bagian = bagian.baris(
            Baris::baru(
                o.label.clone(),
                format!("{prefix}nekopoi dl {post_ref} {i}"),
            )
            .description(deskripsi),
        );
    }
    Daftar::baru("📥 Download").bagian(bagian).icon("DEFAULT")
}

fn kartu_detail(
    detail: &Detail,
    post_url: &str,
    post_ref: &str,
    opsi: &[Opsi],
    http: &dyn HttpGet,
    prefix: &str,
) -> Reply {
    let total_download = download_berguna(&detail.links).len();
    let total_stream = stream_berguna(&detail.streams).len();
    let mut body = format!("🔞 *{}*\n━━━━━━━━━━━━━━\n", detail.title);
    body.push_str(&format!(
        "🎬 *Tipe:* Video\n📥 *Download:* {} link\n📺 *Stream:* {} embed\n",
        total_download, total_stream
    ));
    if opsi.is_empty() {
        body.push_str("\n⚠️ Tidak ada link yang bisa dipakai.");
    } else {
        body.push_str("\n👇 Pilih *Download* di menu bawah untuk mengirim video ke WhatsApp.");
    }
    let thumb = detail
        .thumbnail
        .as_deref()
        .filter(|u| url_media_diizinkan(u, &["nekopoi.care"]));
    let header = KartuHeader::baru()
        .judul("🔞 Nekopoi")
        .subjudul("🎬 Video")
        .media(api::gambar_card(http, thumb));
    let mut reply = Reply::interactive(body)
        .with_header(header)
        .with_footer("Nekopoi • pilih menu Download untuk kirim video 🎬")
        .with_button(Tombol::buka_url("🌐 Buka di Nekopoi", post_url.to_string()));
    if !opsi.is_empty() {
        reply = reply.with_button(Tombol::pilih(&daftar_opsi(opsi, post_ref, prefix)));
    }
    reply.with_fallback_teks(format!(
        "🔞 *{}*\n📥 {} download, {} stream\n🔗 {post_url}",
        detail.title, total_download, total_stream
    ))
}

fn ambil_detail(ctx: &Ctx, post_url: &str) -> Result<Detail, Box<Reply>> {
    let body = serde_json::json!({ "url": post_url });
    let v = match api::post_json(ctx.http.as_ref(), "/download/nekopoi", &body) {
        Ok(v) => v,
        Err(e) if matches!(e.kode.as_str(), "MEDIA_EMPTY" | "NOT_FOUND") => {
            return Err(Box::new(
                Reply::text("⚠️ Post Nekopoi tidak ditemukan.").with_reaction("❌"),
            ));
        }
        Err(e) => return Err(Box::new(galat(ctx, &e.to_string()))),
    };
    let data = match v.get("data") {
        Some(d) => d,
        None => return Err(Box::new(galat(ctx, "respons detail tanpa data"))),
    };
    let detail: Detail = match serde_json::from_value(data.clone()) {
        Ok(d) => d,
        Err(e) => {
            return Err(Box::new(galat(
                ctx,
                &format!("format detail tidak dikenal: {e}"),
            )));
        }
    };
    if detail.title.trim().is_empty() {
        return Err(Box::new(
            Reply::text("⚠️ Post Nekopoi tidak ditemukan.").with_reaction("❌"),
        ));
    }
    let teks_cek = format!(
        "{} {}",
        detail.title,
        detail
            .links
            .iter()
            .map(|l| l.name.as_str())
            .chain(detail.streams.iter().map(|s| s.name.as_str()))
            .collect::<Vec<_>>()
            .join(" ")
    );
    if !aman(&teks_cek) {
        return Err(Box::new(
            Reply::text("❌ Konten ditolak oleh filter keamanan.").with_reaction("❌"),
        ));
    }
    Ok(detail)
}

fn detail(ctx: &Ctx, input: &str) -> Reply {
    let Some(post_url) = url_post(input) else {
        return Reply::text(format!(
            "❌ ID/URL Nekopoi tidak valid.\n\n{}",
            tempat_pakai(&ctx.prefix)
        ))
        .with_reaction("❌");
    };
    let detail = match ambil_detail(ctx, &post_url) {
        Ok(d) => d,
        Err(r) => return *r,
    };
    let post_url = detail
        .post_url
        .as_deref()
        .filter(|u| host_diizinkan(u, &["nekopoi.care"]))
        .unwrap_or(&post_url)
        .to_string();
    let post_ref = id_post(&post_url, input);
    let downloads = download_berguna(&detail.links);
    let streams = stream_berguna(&detail.streams);
    let opsi = opsi_link(&downloads, &streams);
    kartu_detail(
        &detail,
        &post_url,
        &post_ref,
        &opsi,
        ctx.http.as_ref(),
        &ctx.prefix,
    )
    .with_reaction("✅")
}

fn unduh_pilihan(ctx: &Ctx, post_ref: &str, idx: usize) -> Reply {
    let Some(post_url) = url_post(post_ref) else {
        return Reply::text(format!(
            "❌ ID/URL Nekopoi tidak valid.\n\n{}",
            tempat_pakai(&ctx.prefix)
        ))
        .with_reaction("❌");
    };
    let detail = match ambil_detail(ctx, &post_url) {
        Ok(d) => d,
        Err(r) => return *r,
    };
    let downloads = download_berguna(&detail.links);
    let streams = stream_berguna(&detail.streams);
    let opsi = opsi_link(&downloads, &streams);
    let Some(pilihan) = opsi.get(idx) else {
        return Reply::text("❌ Pilihan download tidak ditemukan.").with_reaction("❌");
    };
    let bytes = match super::ytdlp::unduh_langsung(&pilihan.url, 480, 95) {
        Ok(b) => b,
        Err(e) => return galat(ctx, &format!("gagal download video: {e}")),
    };
    let label = pilihan.label.trim_start_matches(|c: char| {
        c == '📥' || c == '▶' || c == '\u{fe0f}' || c.is_whitespace()
    });
    let caption = format!("🔞 *{}*\n📥 {}", detail.title, label);
    Reply::video(
        MediaSource::bytes(bytes).with_mimetype("video/mp4"),
        caption,
    )
    .with_reaction("✅")
}

fn tempat_pakai(prefix: &str) -> String {
    format!(
        "🔞 *Nekopoi*\n\n\
         🔍 `{prefix}nekopoi <query>` — cari video\n\
         🎬 `{prefix}nekopoi detail <id|url>` — detail + link video\n\n\
         Contoh: `{prefix}nekopoi cat`"
    )
}

fn galat(ctx: &Ctx, detail: &str) -> Reply {
    tracing::warn!(command = %ctx.command, err = %detail, "nekopoi gagal");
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
    name = "nekopoi",
    alias = ["np"],
    category = "nsfw",
    description = "Cari dan lihat detail video Nekopoi",
    usage = ".nekopoi <query> | .nekopoi detail <id|url>",
    example = ".nekopoi cat",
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
pub fn nekopoi(ctx: Ctx) -> Reply {
    let args = &ctx.args;
    let Some(first) = args.first() else {
        return Reply::text(tempat_pakai(&ctx.prefix));
    };
    match first.to_ascii_lowercase().as_str() {
        "detail" => {
            let sisa = args[1..].join(" ");
            if sisa.trim().is_empty() {
                return Reply::text(format!("🎬 Pakai: {}nekopoi detail <id|url>", ctx.prefix));
            }
            detail(&ctx, &sisa)
        }
        "dl" | "download" => {
            let sisa = &args[1..];
            if sisa.len() < 2 {
                return Reply::text(format!(
                    "📥 Pakai: {}nekopoi dl <id|url> <nomor>",
                    ctx.prefix
                ));
            }
            let Some(idx) = sisa.last().and_then(|s| s.parse::<usize>().ok()) else {
                return Reply::text("❌ Nomor download tidak valid.").with_reaction("❌");
            };
            let post_ref = sisa[..sisa.len() - 1].join(" ");
            if post_ref.trim().is_empty() {
                return Reply::text(format!(
                    "📥 Pakai: {}nekopoi dl <id|url> <nomor>",
                    ctx.prefix
                ));
            }
            unduh_pilihan(&ctx, post_ref.trim(), idx)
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
            command: "nekopoi".into(),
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
        (oktz_plugin_api::find("nekopoi").unwrap().handler)(ctx(http, args))
    }

    #[test]
    fn cari_mengirim_carousel_lima_kartu_video() {
        let mut items = Vec::new();
        for i in 0..6 {
            items.push(serde_json::json!({
                "id": (65000 + i).to_string(),
                "title": format!("Video {i}"),
                "url": format!("https://nekopoi.care/video-{i}/")
            }));
        }
        let body = serde_json::json!({
            "success": true,
            "data": { "results": items }
        })
        .to_string();
        let http = Stub::json(&body);
        let r = inti(run(http.clone(), &["cat"]));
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
        assert_eq!(kartu0.buttons[0].params["id"], ".nekopoi detail 65000");
        assert!(kartu0.body.contains("https://nekopoi.care/video-0/"));
        assert_eq!(
            http.seen.lock().unwrap()[0],
            "https://oktzofc.cv/api/v1/search/nekopoi"
        );
    }

    #[test]
    fn detail_menampilkan_thumbnail_dan_list_menu_download() {
        let mut links = Vec::new();
        for quality in ["1080p", "720p", "480p", "360p"] {
            for name in ["Mp4Upload", "Pixeldrain", "Mirror"] {
                links.push(serde_json::json!({
                    "name": name,
                    "quality": quality,
                    "url": format!("https://ouo.io/{quality}-{name}")
                }));
            }
        }
        links.push(serde_json::json!({
            "name": "Download",
            "quality": "360p",
            "url": "https://bit.ly/junk"
        }));
        links.push(serde_json::json!({
            "name": "Other",
            "quality": "360p",
            "url": "https://nekopoi.care/other/"
        }));
        let body = serde_json::json!({
            "success": true,
            "data": {
                "platform": "nekopoi",
                "post_url": "https://nekopoi.care/l2d-video/",
                "title": "Video Uji",
                "thumbnail": "https://nekopoi.care/wp-content/uploads/thumb.jpg",
                "links": links,
                "streams": [
                    {"name": "Stream 1", "url": "https://playmogo.com/e/a"},
                    {"name": "Stream 2", "url": "https://playmogo.com/e/b"},
                    {"name": "Stream 3", "url": "https://stmpoi.com/embed-c.html"}
                ]
            }
        })
        .to_string();
        let http = Stub::json(&body);
        let r = inti(run(http.clone(), &["detail", "65088"]));
        let Reply::Interactive { kartu: detail } = r else {
            panic!("detail harus satu kartu interaktif, dapat {r:?}");
        };
        assert!(detail.header.as_ref().unwrap().media.is_some());
        assert!(detail.body.contains("Video Uji"));
        assert!(detail.body.contains("Download:* 12 link"));
        assert!(detail.body.contains("Stream:* 3 embed"));
        assert!(!detail.body.contains("bit.ly"));
        assert_eq!(detail.buttons.len(), 2);
        assert_eq!(detail.buttons[0].name, "cta_url");
        assert_eq!(
            detail.buttons[0].params["url"],
            "https://nekopoi.care/l2d-video/"
        );
        assert_eq!(detail.buttons[1].name, "single_select");
        assert_eq!(detail.buttons[1].params["title"], "📥 Download");
        let rows = detail.buttons[1].params["sections"][0]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 10);
        assert_eq!(rows[0]["title"], "▶️ Stream 1");
        assert_eq!(rows[0]["id"], ".nekopoi dl 65088 0");
        assert!(
            rows.iter()
                .all(|r| !r["id"].as_str().unwrap().contains("https://"))
        );
        assert_eq!(rows[9]["id"], ".nekopoi dl 65088 9");
        assert!(
            rows.iter()
                .any(|r| r["title"].as_str().unwrap().contains("1080p Mp4Upload"))
        );
        assert_eq!(
            http.seen.lock().unwrap()[0],
            "https://oktzofc.cv/api/v1/download/nekopoi"
        );
    }

    #[test]
    fn dl_menolak_pilihan_di_luar_daftar() {
        let body = serde_json::json!({
            "success": true,
            "data": {
                "post_url": "https://nekopoi.care/?p=65088",
                "title": "Video Uji",
                "links": [],
                "streams": [{"name": "Stream 1", "url": "https://playmogo.com/e/a"}]
            }
        })
        .to_string();
        let http = Stub::json(&body);
        let r = inti(run(http.clone(), &["dl", "65088", "99"]));
        let teks = r.without_mutations().text_body().unwrap().to_string();
        assert!(teks.contains("tidak ditemukan"), "{teks}");
        assert_eq!(
            http.seen.lock().unwrap()[0],
            "https://oktzofc.cv/api/v1/download/nekopoi"
        );
    }

    #[test]
    fn id_post_mengutamakan_id_numerik() {
        assert_eq!(
            id_post(
                "https://nekopoi.care/?p=8724",
                "https://nekopoi.care/video/"
            ),
            "8724"
        );
        assert_eq!(id_post("https://nekopoi.care/l2d-video/", "65088"), "65088");
        assert_eq!(
            id_post(
                "https://nekopoi.care/l2d-video/",
                "https://nekopoi.care/l2d-video/"
            ),
            "https://nekopoi.care/l2d-video/"
        );
    }

    #[test]
    fn url_post_menerima_id_atau_url_nekopoi() {
        assert_eq!(
            url_post("65088").as_deref(),
            Some("https://nekopoi.care/?p=65088")
        );
        assert_eq!(
            url_post("https://nekopoi.care/video/").as_deref(),
            Some("https://nekopoi.care/video/")
        );
        assert_eq!(url_post("https://evil.com/x"), None);
        assert_eq!(url_post("abc"), None);
    }

    #[test]
    fn link_berguna_menolak_shortener_sampah_dan_http() {
        assert!(link_berguna(&Link {
            name: "Mp4Upload".into(),
            quality: "720p".into(),
            url: "https://ouo.io/abc".into()
        }));
        assert!(!link_berguna(&Link {
            name: "Download".into(),
            quality: "360p".into(),
            url: "https://bit.ly/abc".into()
        }));
        assert!(!link_berguna(&Link {
            name: "Mp4Upload".into(),
            quality: "720p".into(),
            url: "http://ouo.io/abc".into()
        }));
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
