use std::collections::HashMap;

use oktz_plugin_api::kartu::{Bagian, Baris, Daftar, Kartu, KartuHeader, Tombol};
use oktz_plugin_api::{Ctx, HttpCall, HttpGet, HttpResponse, MediaSource, Reply, plugin};
use serde::Deserialize;
use serde_json::Value;

use super::api;
use super::safety::{aman, host_diizinkan, url_media_diizinkan};

const WEB: &str = "https://nekopoi.care";
const BATAS_CARI: usize = 5;
const BATAS_BUTTON: usize = 10;
const UA_DOOD: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const BATAS_VIDEO: usize = 100 * 1024 * 1024;
const SOLVER_TURNSTILE: &str = "http://127.0.0.1:8191/solve";
const SOLVER_GENICPTA: &str = "https://gateway.gencipta.com/api/tools/bypass-cf";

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
    ) || host_diizinkan(url, &["ouo.io", "ouo.press", "sfl.gl"])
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

fn id_dood(url: &str) -> Option<String> {
    let sisa = url.strip_prefix("https://")?;
    let (host, path) = sisa.split_once('/')?;
    let host = host.split(':').next()?.to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let sisa = path
        .strip_prefix("e/")
        .or_else(|| path.strip_prefix("d/"))?;
    let id = sisa.split(['?', '#', '/']).next()?;
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(format!("https://{host}/e/{id}"))
}

fn origin_dood(url: &str) -> Option<String> {
    let embed = id_dood(url)?;
    let sisa = embed.strip_prefix("https://")?;
    let host = sisa.split('/').next()?;
    Some(format!("https://{host}"))
}

fn host_redirect_js(html: &str) -> Option<String> {
    for kunci in ["window.location", "location.href"] {
        let mut sisa = html;
        while let Some(idx) = sisa.find(kunci) {
            let after = sisa[idx + kunci.len()..].trim_start();
            if let Some(rest) = after.strip_prefix('=') {
                let rest = rest.trim_start();
                let rest = rest.strip_prefix('"').or_else(|| rest.strip_prefix('\''));
                if let Some(rest) = rest
                    && let Some(rest) = rest
                        .strip_prefix("https://")
                        .or_else(|| rest.strip_prefix("http://"))
                    && let Some(host) = rest.split(['/', '"', '\'']).next()
                {
                    let host = host.trim();
                    if !host.is_empty()
                        && host.len() <= 253
                        && host.chars().all(|c| {
                            c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_')
                        })
                    {
                        return Some(host.to_string());
                    }
                }
            }
            sisa = &sisa[idx + kunci.len()..];
        }
    }
    None
}

fn acak_dood(n: usize) -> String {
    use rand::Rng as _;
    const HURUF: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::rng();
    (0..n)
        .map(|_| HURUF[rng.random_range(0..HURUF.len())] as char)
        .collect()
}

fn direct_dood(base: &str, token: &str) -> String {
    if base.to_ascii_lowercase().contains("cloudflarestorage.") {
        base.to_string()
    } else {
        format!(
            "{base}{}?token={token}&expiry={}",
            acak_dood(10),
            crate::common::now_ms()
        )
    }
}

#[derive(Default)]
struct Kue {
    pasangan: Vec<(String, String)>,
}

impl Kue {
    fn serap(&mut self, res: &HttpResponse) {
        for (nama, nilai) in &res.headers {
            if !nama.eq_ignore_ascii_case("set-cookie") {
                continue;
            }
            let Some(pasangan) = nilai.split(';').next() else {
                continue;
            };
            let Some((kunci, isi)) = pasangan.split_once('=') else {
                continue;
            };
            let kunci = kunci.trim();
            if kunci.is_empty() {
                continue;
            }
            let isi = isi.trim();
            if let Some(slot) = self
                .pasangan
                .iter_mut()
                .find(|(k, _)| k.eq_ignore_ascii_case(kunci))
            {
                slot.1 = isi.to_string();
            } else {
                self.pasangan.push((kunci.to_string(), isi.to_string()));
            }
        }
    }

    fn header(&self) -> Option<String> {
        (!self.pasangan.is_empty()).then(|| {
            self.pasangan
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ")
        })
    }
}

fn path_pass_md5(html: &str) -> Option<&str> {
    let idx = html.find("/pass_md5/")?;
    let sisa = &html[idx..];
    let akhir = sisa
        .find(|c: char| matches!(c, '\'' | '"' | '<' | '>' | '\\') || c.is_whitespace())
        .unwrap_or(sisa.len());
    (akhir > "/pass_md5/".len()).then_some(&sisa[..akhir])
}

fn token_dood(html: &str, pass: &str) -> Option<String> {
    if let Some(idx) = html.find("token=") {
        let token: String = html[idx + "token=".len()..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .collect();
        if !token.is_empty() {
            return Some(token);
        }
    }
    let token = pass.rsplit('/').next()?.trim();
    (!token.is_empty()).then(|| token.to_string())
}

fn sitekey_turnstile(html: &str) -> Option<&str> {
    let idx = html.find("sitekey")?;
    let sisa = html[idx + "sitekey".len()..].trim_start();
    let sisa = sisa
        .strip_prefix(':')
        .or_else(|| sisa.strip_prefix('='))?
        .trim_start();
    let kutip = sisa.chars().next()?;
    if kutip != '"' && kutip != '\'' {
        return None;
    }
    let sisa = &sisa[kutip.len_utf8()..];
    let akhir =
        sisa.find(|c: char| c == kutip || c.is_whitespace() || matches!(c, '<' | '>' | ';' | ','));
    let key = &sisa[..akhir.unwrap_or(sisa.len())];
    (key.starts_with("0x")
        && key.len() <= 128
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')))
    .then_some(key)
}

fn token_turnstile_valid(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 2048
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

// Dijalankan di konteks halaman Dood supaya cookie cf_clearance dan Referer
// ikut terbawa; fetch dari Rust tetap kena challenge Cloudflare.
const JS_SELESAIKAN_DOOD: &str = r#"const h=await fetch(location.href,{credentials:'same-origin',cache:'no-store'}).then(r=>r.text());
const m=h.match(/\/pass_md5\/[A-Za-z0-9_\/.-]+/);
if(!m) throw new Error('pass_md5 tidak ditemukan');
const tm=h.match(/token=([A-Za-z0-9._-]+)/);
const tk=tm?tm[1]:m[0].split('/').pop();
const r=await fetch(m[0],{credentials:'same-origin',cache:'no-store',headers:{'X-Requested-With':'XMLHttpRequest'}});
if(!r.ok) throw new Error('pass_md5 HTTP '+r.status);
const b=await r.text();
return 'OK\t'+m[0]+'\t'+tk+'\t'+location.origin+'\n'+b;
"#;

fn js_selesaikan_dood(token_turnstile: Option<&str>) -> String {
    let mut js = String::from("(async()=>{try{");
    if let Some(token) = token_turnstile {
        let token = serde_json::to_string(token).unwrap_or_else(|_| "\"\"".to_string());
        js.push_str(&format!(
            "const tok={token};const v=await fetch('/dood?op=validate&gc_response='+encodeURIComponent(tok),{{credentials:'same-origin',headers:{{'X-Requested-With':'XMLHttpRequest'}}}});if(!v.ok)throw new Error('validate HTTP '+v.status);await v.text();"
        ));
    }
    js.push_str(JS_SELESAIKAN_DOOD);
    js.push_str("}catch(e){return 'ERR '+e;}})()");
    js
}

fn origin_valid(origin: &str) -> bool {
    origin.strip_prefix("https://").is_some_and(|host| {
        !host.is_empty()
            && host.len() <= 128
            && !host.contains(['/', '?', '#'])
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
    })
}

fn baca_hasil_obscura(teks: &str) -> Result<(String, String, String, String), String> {
    let Some(idx) = teks.find("OK\t") else {
        let err = teks
            .lines()
            .find(|l| l.trim_start().starts_with("ERR "))
            .map(str::trim)
            .unwrap_or("halaman Dood tidak menghasilkan pass_md5");
        return Err(format!("obscura: {err}"));
    };
    let sisa = &teks[idx + 3..];
    let (meta, base) = sisa.split_once('\n').unwrap_or((sisa, ""));
    let mut bagian = meta.trim().split('\t');
    let pass = bagian.next().unwrap_or_default().trim();
    let token = bagian.next().unwrap_or_default().trim();
    let origin = bagian.next().unwrap_or_default().trim();
    let base = base.trim();
    if !pass.starts_with("/pass_md5/")
        || pass.len() > 256
        || !pass
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))
        || !token_turnstile_valid(token)
        || (!origin.is_empty() && !origin_valid(origin))
        || base.len() > 2048
        || !base.starts_with("https://")
        || base.eq_ignore_ascii_case("RELOAD")
    {
        return Err("obscura: respons pass_md5 tidak valid".into());
    }
    Ok((
        pass.to_string(),
        token.to_string(),
        base.to_string(),
        origin.to_string(),
    ))
}

fn unduh_dood_obscura(http: &dyn HttpGet, api_key: &str, url: &str) -> Result<Vec<u8>, String> {
    let (direct, referer) = super::obscura::dengan_tab(|browser| {
        let origin_awal =
            origin_dood(url).ok_or_else(|| "bukan link stream DoodStream".to_string())?;
        // Navigasi bisa balapan dengan deadline 30 detik milik MCP; isi halaman
        // tetap bisa dievaluasi setelah itu, jadi kegagalan navigasi tidak
        // langsung menggagalkan task.
        let _ = browser.navigate(url);
        let mut html = String::new();
        let mut galat_eval = None;
        for coba in 0..8 {
            match browser.eval("document.documentElement.outerHTML", 5_000) {
                Ok(h) if !h.is_empty() => html = h,
                Ok(_) => {}
                Err(e) => galat_eval = Some(e),
            }
            let kecil = html.to_ascii_lowercase();
            if path_pass_md5(&html).is_some()
                || kecil.contains("turnstile")
                || kecil.contains("captcha")
            {
                break;
            }
            if coba < 7 {
                std::thread::sleep(std::time::Duration::from_millis(750));
            }
        }
        if html.is_empty() {
            return Err(galat_eval.unwrap_or_else(|| "obscura: halaman video kosong".to_string()));
        }
        let (_pass, token, base, origin_akhir) = if path_pass_md5(&html).is_some() {
            let out = browser.eval(&js_selesaikan_dood(None), 20_000)?;
            baca_hasil_obscura(&out)?
        } else {
            let kecil = html.to_ascii_lowercase();
            if !(kecil.contains("turnstile") || kecil.contains("captcha")) {
                return Err("obscura: link stream tidak ditemukan di halaman video".into());
            }
            let sitekey = sitekey_turnstile(&html)
                .ok_or_else(|| "obscura: sitekey Turnstile tidak ditemukan".to_string())?;
            let token_turnstile = selesaikan_turnstile(http, url, sitekey, api_key)?;
            let out = browser.eval(&js_selesaikan_dood(Some(&token_turnstile)), 20_000)?;
            baca_hasil_obscura(&out)?
        };
        let origin = if origin_akhir.is_empty() {
            origin_awal
        } else {
            origin_akhir
        };
        let referer = format!("{origin}/");
        Ok((direct_dood(&base, &token), referer))
    })?;
    // Tab dan mutex sudah dilepas sebelum unduhan video besar; jangan tahan
    // browser selama range CDN 100 MB.
    unduh_cdn(http, &direct, &referer)
}

fn solver_url() -> String {
    std::env::var("OTKZ_TURNSTILE_SOLVER_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| SOLVER_TURNSTILE.to_string())
}

fn solver_body(url_solver: &str, url: &str, sitekey: &str) -> Value {
    let mode = std::env::var("OTKZ_TURNSTILE_SOLVER_MODE")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let ezsolver = mode == "ezsolver"
        || (mode.is_empty() && (url_solver.ends_with("/solve") || url_solver.contains(":8191")));
    if ezsolver {
        serde_json::json!({
            "sitekey": sitekey,
            "siteurl": url,
            "timeout": 90,
        })
    } else {
        serde_json::json!({
            "url": url,
            "siteKey": sitekey,
            "mode": "turnstile-min",
        })
    }
}

fn baca_token_solver(res: &HttpResponse, nama: &str) -> Result<String, String> {
    let v: Value = serde_json::from_slice(res.body.bytes())
        .map_err(|_| format!("respons {nama} bukan JSON"))?;
    if res.status != 200 || v.get("status").and_then(Value::as_bool) == Some(false) {
        let pesan = v
            .get("error")
            .and_then(Value::as_str)
            .or_else(|| v.get("message").and_then(Value::as_str))
            .unwrap_or("gagal");
        return Err(format!("{nama} HTTP {}: {pesan}", res.status));
    }
    let token = v
        .get("token")
        .and_then(Value::as_str)
        .or_else(|| v.pointer("/result/token").and_then(Value::as_str))
        .unwrap_or_default()
        .trim();
    if !token_turnstile_valid(token) {
        return Err(format!("{nama} tidak mengembalikan token valid"));
    }
    Ok(token.to_string())
}

fn selesaikan_gencipta(
    http: &dyn HttpGet,
    api_key: &str,
    url: &str,
    sitekey: &str,
) -> Result<String, String> {
    let req = HttpCall::post(SOLVER_GENICPTA)
        .header("accept", "application/json")
        .header("authorization", format!("Bearer {api_key}"))
        .header("user-agent", UA_DOOD)
        .json(&serde_json::json!({
            "url": url,
            "sitekey": sitekey,
        }))
        .terima_semua_status()
        .with_timeout(120_000);
    let res = http
        .call(&req)
        .map_err(|e| format!("solver Turnstile GenCipta: {}", e.message))?;
    baca_token_solver(&res, "solver Turnstile GenCipta")
}

fn selesaikan_turnstile(
    http: &dyn HttpGet,
    url: &str,
    sitekey: &str,
    api_key: &str,
) -> Result<String, String> {
    let api_key = api_key.trim();
    if !api_key.is_empty() {
        return selesaikan_gencipta(http, api_key, url, sitekey);
    }
    let url_solver = solver_url();
    let body = solver_body(&url_solver, url, sitekey);
    let req = HttpCall::post(&url_solver)
        .header("accept", "application/json")
        .header("user-agent", UA_DOOD)
        .json(&body)
        .terima_semua_status()
        .with_timeout(120_000);
    let res = http
        .call_lokal(&req)
        .map_err(|e| format!("solver Turnstile: {}", e.message))?;
    baca_token_solver(&res, "solver Turnstile")
}

fn ambil_teks_dood(
    http: &dyn HttpGet,
    url: &str,
    referer: &str,
    timeout: u64,
    kue: &mut Kue,
    ajax: bool,
) -> Result<(u16, String), String> {
    let mut req = HttpCall::get(url)
        .header("user-agent", UA_DOOD)
        .header("referer", referer)
        .terima_semua_status()
        .with_timeout(timeout);
    req = if ajax {
        req.header("accept", "*/*")
            .header("x-requested-with", "XMLHttpRequest")
    } else {
        req.header(
            "accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
    };
    if let Some(cookie) = kue.header() {
        req = req.header("cookie", cookie);
    }
    let res = match http.call(&req) {
        Ok(r) if r.status != 403 => r,
        _ => http
            .post_h2(&req)
            .map_err(|e| format!("HTTP: {}", e.message))?,
    };
    kue.serap(&res);
    Ok((
        res.status,
        String::from_utf8_lossy(res.body.bytes()).into_owned(),
    ))
}

fn perlu_obscura(err: &str) -> bool {
    !(err.contains("solver Turnstile")
        || err.contains("CDN video")
        || err.contains("ukuran video")
        || err.contains("data kosong"))
}

fn unduh_dood(http: &dyn HttpGet, api_key: &str, url: &str) -> Result<Vec<u8>, String> {
    let galat = match unduh_dood_http(http, api_key, url) {
        Ok(bytes) => return Ok(bytes),
        Err(e) => e,
    };
    if !perlu_obscura(&galat) || super::obscura::jalur_obscura().is_none() {
        return Err(galat);
    }
    unduh_dood_obscura(http, api_key, url).map_err(|e| {
        let e = e.strip_prefix("obscura: ").unwrap_or(&e);
        format!("{galat}; obscura: {e}")
    })
}

fn ikuti_redirect_dood(
    http: &dyn HttpGet,
    html: &mut String,
    embed: &mut String,
    origin: &mut String,
    referer: &mut String,
    kue: &mut Kue,
) -> Result<(), String> {
    if path_pass_md5(html).is_some() {
        return Ok(());
    }
    let Some(host) = host_redirect_js(html) else {
        return Ok(());
    };
    let origin_baru = format!("https://{host}");
    let id = embed.rsplit('/').next().unwrap_or("");
    if origin_baru == *origin || id.is_empty() {
        return Ok(());
    }
    let baru = format!("{origin_baru}/e/{id}");
    let referer_baru = format!("{origin_baru}/");
    let (st, h) = ambil_teks_dood(http, &baru, &referer_baru, 25_000, kue, false)?;
    if st == 200 {
        *html = h;
        *embed = baru;
        *origin = origin_baru;
        *referer = referer_baru;
    }
    Ok(())
}

fn unduh_dood_http(http: &dyn HttpGet, api_key: &str, url: &str) -> Result<Vec<u8>, String> {
    let mut origin = origin_dood(url).ok_or_else(|| "bukan link stream DoodStream".to_string())?;
    let mut embed = id_dood(url).ok_or_else(|| "bukan link stream DoodStream".to_string())?;
    let mut referer = format!("{origin}/");
    let mut kue = Kue::default();
    let (status, mut html) = ambil_teks_dood(http, &embed, &referer, 25_000, &mut kue, false)?;
    if status != 200 {
        return Err(format!("halaman stream HTTP {status}"));
    }
    ikuti_redirect_dood(
        http,
        &mut html,
        &mut embed,
        &mut origin,
        &mut referer,
        &mut kue,
    )?;
    if path_pass_md5(&html).is_none() {
        let kecil = html.to_ascii_lowercase();
        if kecil.contains("turnstile") || kecil.contains("captcha") {
            let sitekey = sitekey_turnstile(&html)
                .ok_or_else(|| "sitekey Turnstile tidak ditemukan".to_string())?;
            let token = selesaikan_turnstile(http, &embed, sitekey, api_key)?;
            let validate = format!("{origin}/dood?op=validate&gc_response={token}");
            let (vstatus, _) = ambil_teks_dood(http, &validate, &embed, 25_000, &mut kue, true)?;
            if vstatus != 200 {
                return Err(format!("validasi stream HTTP {vstatus}"));
            }
            let (status_baru, html_baru) =
                ambil_teks_dood(http, &embed, &referer, 25_000, &mut kue, false)?;
            if status_baru != 200 {
                return Err(format!("halaman stream HTTP {status_baru}"));
            }
            html = html_baru;
            ikuti_redirect_dood(
                http,
                &mut html,
                &mut embed,
                &mut origin,
                &mut referer,
                &mut kue,
            )?;
        }
    }
    let Some(pass) = path_pass_md5(&html) else {
        let kecil = html.to_ascii_lowercase();
        if kecil.contains("turnstile") || kecil.contains("captcha") {
            return Err("verifikasi Cloudflare Turnstile gagal".to_string());
        }
        return Err("link stream tidak ditemukan di halaman video".to_string());
    };
    let token = token_dood(&html, pass).ok_or("token stream tidak ditemukan")?;
    let pass_url = format!("{origin}{pass}");
    let (status, base) = ambil_teks_dood(http, &pass_url, &embed, 25_000, &mut kue, true)?;
    if status != 200 {
        return Err(format!("pass_md5 HTTP {status}"));
    }
    let base = base.trim();
    if base.is_empty() || base.eq_ignore_ascii_case("RELOAD") || !base.starts_with("https://") {
        return Err("pass_md5 tidak mengembalikan URL video".to_string());
    }
    let direct = direct_dood(base, &token);
    unduh_cdn(http, &direct, &referer)
}

fn unduh_cdn(http: &dyn HttpGet, direct: &str, referer: &str) -> Result<Vec<u8>, String> {
    const POTONGAN: usize = 16 * 1024 * 1024;
    let mut data = Vec::new();
    loop {
        let mulai = data.len();
        let req = HttpCall::get(direct)
            .header("user-agent", UA_DOOD)
            .header("referer", referer)
            .header("range", format!("bytes={mulai}-{}", mulai + POTONGAN - 1))
            .terima_semua_status()
            .with_timeout(180_000);
        let res = match http.call(&req) {
            Ok(r) if r.status != 403 => r,
            _ => http
                .post_h2(&req)
                .map_err(|e| format!("unduh video: {}", e.message))?,
        };
        if res.status == 416 && !data.is_empty() {
            break;
        }
        if res.status != 200 && res.status != 206 {
            return Err(format!("CDN video HTTP {}", res.status));
        }
        let potongan = res.body.bytes();
        if potongan.is_empty() {
            if data.is_empty() {
                return Err("CDN video mengembalikan data kosong".to_string());
            }
            break;
        }
        if data.len() + potongan.len() > BATAS_VIDEO {
            return Err(format!(
                "ukuran video {} MB melebihi batas {} MB",
                (data.len() + potongan.len()) / (1024 * 1024),
                BATAS_VIDEO / (1024 * 1024)
            ));
        }
        data.extend_from_slice(potongan);
        if res.status == 200 || potongan.len() < POTONGAN {
            break;
        }
    }
    Ok(data)
}

fn balas_video(detail: &Detail, label: &str, bytes: Vec<u8>) -> Reply {
    let caption = format!("🔞 *{}*\n📥 {}", detail.title, label);
    Reply::video(
        MediaSource::bytes(bytes).with_mimetype("video/mp4"),
        caption,
    )
    .with_reaction("✅")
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
    let label = pilihan.label.trim_start_matches(|c: char| {
        c == '📥' || c == '▶' || c == '\u{fe0f}' || c.is_whitespace()
    });
    let link_url = if host_diizinkan(&pilihan.url, &["sfl.gl"]) {
        match oktz_scraper::sfl::resolve(ctx.http.as_ref(), &pilihan.url) {
            Ok(url) => url,
            Err(e) => return galat(ctx, &format!("gagal bypass sfl.gl: {}", e.message)),
        }
    } else {
        pilihan.url.clone()
    };
    let api_key = ctx.config().api_keys.obscura.clone();
    let mut galat_unduh = if origin_dood(&link_url).is_some() {
        match unduh_dood(ctx.http.as_ref(), &api_key, &link_url) {
            Ok(bytes) => return balas_video(&detail, label, bytes),
            Err(e) => e,
        }
    } else {
        match super::ytdlp::unduh_langsung(&link_url, 480, 95) {
            Ok(bytes) => return balas_video(&detail, label, bytes),
            Err(e) => e,
        }
    };
    for s in &streams {
        let url = s.url.trim();
        if url == pilihan.url || url == link_url || origin_dood(url).is_none() {
            continue;
        }
        match unduh_dood(ctx.http.as_ref(), &api_key, url) {
            Ok(bytes) => return balas_video(&detail, "Stream", bytes),
            Err(e) => {
                if galat_unduh.is_empty() {
                    galat_unduh = e;
                }
            }
        }
    }
    galat(ctx, &format!("gagal download video: {galat_unduh}"))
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
    use std::collections::VecDeque;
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

    fn run_rute(http: Arc<StubRute>, args: &[&str]) -> Reply {
        let c = Ctx {
            prefix: ".".into(),
            command: "nekopoi".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            http,
            args: args.iter().map(|s| s.to_string()).collect(),
            text: args.join(" "),
            ..Default::default()
        };
        (oktz_plugin_api::find("nekopoi").unwrap().handler)(c)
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
    fn dood_mengambil_pass_md5_dan_token() {
        let html = r#"<script>$.get("/pass_md5/abc/TOKEN123", function(data){})</script>"#;
        let pass = path_pass_md5(html).unwrap();
        assert_eq!(pass, "/pass_md5/abc/TOKEN123");
        assert_eq!(token_dood(html, pass).as_deref(), Some("TOKEN123"));
        assert_eq!(
            sitekey_turnstile(
                r##"turnstile.render("#x", { sitekey: "0x4AAAAAACFq32tMjwLTJaKk" })"##
            ),
            Some("0x4AAAAAACFq32tMjwLTJaKk")
        );
        assert_eq!(
            sitekey_turnstile(r#"<div data-sitekey="0x4AAAAAACFq32tMjwLTJaKk"></div>"#),
            Some("0x4AAAAAACFq32tMjwLTJaKk")
        );
        assert_eq!(sitekey_turnstile("tanpa sitekey"), None);
        assert!(token_turnstile_valid("1.ab_c-d"));
        assert!(!token_turnstile_valid("token/rusak"));
        assert_eq!(
            origin_dood("https://playmogo.com/e/abcdef123").as_deref(),
            Some("https://playmogo.com")
        );
        assert_eq!(
            origin_dood("https://evil.example/e/x"),
            Some("https://evil.example".into())
        );
        assert_eq!(origin_dood("https://playmogo.com/embed/abc"), None);
        assert_eq!(
            origin_dood("https://playmogo.com/d/abcdef123").as_deref(),
            Some("https://playmogo.com")
        );
        assert_eq!(
            host_redirect_js(r#"<script>window.location = 'https://baru.example/e/abc';</script>"#)
                .as_deref(),
            Some("baru.example")
        );
        assert_eq!(
            host_redirect_js(r#"<script>location.href="http://baru.example/x"</script>"#)
                .as_deref(),
            Some("baru.example")
        );
        assert_eq!(
            host_redirect_js(
                "self.location.replace(window.location.protocol + window.location.href.substring(1))"
            ),
            None
        );
    }

    #[test]
    fn direct_dood_memakai_salt_acak_sepuluh_karakter() {
        let direct = direct_dood("https://cdn.test/", "TOKEN123");
        let sisa = direct.strip_prefix("https://cdn.test/").unwrap();
        let (salt, query) = sisa.split_once('?').unwrap();
        assert_eq!(salt.len(), 10);
        assert!(salt.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_eq!(query.split('&').next(), Some("token=TOKEN123"));
        assert_eq!(
            direct_dood(
                "https://abc.r2.cloudflarestorage.com/video?X-Amz-Signature=1",
                "TOKEN"
            ),
            "https://abc.r2.cloudflarestorage.com/video?X-Amz-Signature=1"
        );
    }

    #[test]
    fn kue_menyimpan_dan_mengganti_cookie() {
        let mut kue = Kue::default();
        kue.serap(&HttpResponse {
            status: 200,
            body: HttpBody::Bytes {
                data: Arc::from(Vec::new()),
                mimetype: None,
            },
            headers: vec![
                (
                    "set-cookie".into(),
                    "lang=1; Domain=.playmogo.com; Path=/".into(),
                ),
                ("set-cookie".into(), "sesi=abc; HttpOnly; Path=/".into()),
            ],
        });
        assert_eq!(kue.header().as_deref(), Some("lang=1; sesi=abc"));
        kue.serap(&HttpResponse {
            status: 200,
            body: HttpBody::Bytes {
                data: Arc::from(Vec::new()),
                mimetype: None,
            },
            headers: vec![("set-cookie".into(), "sesi=def; Path=/".into())],
        });
        assert_eq!(kue.header().as_deref(), Some("lang=1; sesi=def"));
    }

    #[test]
    fn obscura_membaca_pass_md5_dan_menolak_html_sampah() {
        let (pass, token, base, origin) = baca_hasil_obscura(
            "OK\t/pass_md5/abc/TOKEN123\tTOKEN123\thttps://playmogo.com\nhttps://cdn.test/",
        )
        .unwrap();
        assert_eq!(pass, "/pass_md5/abc/TOKEN123");
        assert_eq!(token, "TOKEN123");
        assert_eq!(base, "https://cdn.test/");
        assert_eq!(origin, "https://playmogo.com");
        let (_, _, _, origin) =
            baca_hasil_obscura("OK\t/pass_md5/abc/TOKEN123\tTOKEN123\nhttps://cdn.test/").unwrap();
        assert!(origin.is_empty());
        assert!(baca_hasil_obscura("ERR pass_md5 tidak ditemukan").is_err());
        assert!(baca_hasil_obscura("OK\t/pass_md5/x/y\tx\nRELOAD").is_err());
        assert!(
            baca_hasil_obscura("OK\t/pass_md5/x/y\tx\thttps://evil/x\nhttps://cdn.test/").is_err()
        );
    }

    #[test]
    fn solver_body_mendukung_ezsolver_dan_nexray() {
        let ez = solver_body("http://127.0.0.1:8191/solve", "https://x/e/a", "0xabc");
        assert_eq!(ez["sitekey"], "0xabc");
        assert_eq!(ez["siteurl"], "https://x/e/a");
        let nex = solver_body(
            "https://api.example/tools/bypass/cf",
            "https://x/e/a",
            "0xabc",
        );
        assert_eq!(nex["url"], "https://x/e/a");
        assert_eq!(nex["siteKey"], "0xabc");
        assert_eq!(nex["mode"], "turnstile-min");
    }

    #[derive(Debug)]
    struct StubGencipta {
        diminta: Mutex<Option<(String, String, Value)>>,
    }

    impl HttpGet for StubGencipta {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma solver")
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!(" harus lewat call")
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
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            let auth = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            let body = match req.body.as_ref() {
                Some(HttpBody::Bytes { data, .. }) => {
                    serde_json::from_slice::<Value>(data).unwrap_or(Value::Null)
                }
                _ => Value::Null,
            };
            *self.diminta.lock().unwrap() = Some((req.url.clone(), auth, body));
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(
                        br#"{"status":true,"token":"TOKEN.123","mode_used":"turnstile-max"}"#
                            .as_slice(),
                    ),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
    }

    #[test]
    fn solver_gencipta_memakai_bearer_key_dan_mengembalikan_token() {
        let stub = StubGencipta {
            diminta: Mutex::new(None),
        };
        let token = selesaikan_turnstile(
            &stub,
            "https://playmogo.com/e/680h62udca82",
            "0x4AAAAAACFq32tMjwLTJaKk",
            " KUNCI-OK ",
        )
        .unwrap();
        assert_eq!(token, "TOKEN.123");
        let (url, auth, body) = stub.diminta.lock().unwrap().clone().unwrap();
        assert_eq!(url, SOLVER_GENICPTA);
        assert_eq!(auth, "Bearer KUNCI-OK");
        assert_eq!(body["url"], "https://playmogo.com/e/680h62udca82");
        assert_eq!(body["sitekey"], "0x4AAAAAACFq32tMjwLTJaKk");
    }

    #[test]
    fn js_obscura_memvalidasi_lalu_mengambil_pass_md5() {
        let js = js_selesaikan_dood(Some("TOKEN123"));
        assert!(js.contains("op=validate"));
        assert!(js.contains("TOKEN123"));
        assert!(js.contains("pass_md5"));
        assert!(!js_selesaikan_dood(None).contains("op=validate"));
    }

    #[derive(Debug)]
    struct StubSolverGagal;

    impl HttpGet for StubSolverGagal {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma solver")
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            Ok(HttpResponse {
                status: 500,
                body: HttpBody::Bytes {
                    data: Arc::from(br#"{"status":false,"error":"mati"}"#.as_slice()),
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

    #[test]
    #[ignore = "butuh bin/obscura + jaringan"]
    fn live_dood_obscura_sampai_solver() {
        let err = unduh_dood_obscura(&StubSolverGagal, "", "https://playmogo.com/e/680h62udca82")
            .unwrap_err();
        assert!(err.contains("solver Turnstile"), "{err}");
    }

    #[derive(Debug)]
    struct StubCf403;

    impl HttpGet for StubCf403 {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            Ok(HttpResponse {
                status: 403,
                body: HttpBody::Bytes {
                    data: Arc::from(b"Just a moment...".as_slice()),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            Ok(HttpResponse {
                status: 500,
                body: HttpBody::Bytes {
                    data: Arc::from(br#"{"status":false,"error":"mati"}"#.as_slice()),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma JSON/GET")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma JSON/GET")
        }
    }

    #[test]
    #[ignore = "butuh bin/obscura + jaringan"]
    fn live_dood_403_fallback_ke_obscura() {
        let err = unduh_dood(&StubCf403, "", "https://playmogo.com/e/680h62udca82").unwrap_err();
        assert!(err.contains("halaman stream HTTP 403"), "{err}");
        assert!(
            err.contains("obscura:") && err.contains("solver Turnstile"),
            "{err}"
        );
    }

    #[derive(Debug)]
    struct StubRute {
        routes: Vec<(String, u16, Vec<u8>)>,
        seen: Mutex<Vec<String>>,
    }

    impl StubRute {
        fn new(routes: Vec<(&str, u16, &[u8])>) -> Arc<Self> {
            Arc::new(Self {
                routes: routes
                    .into_iter()
                    .map(|(p, s, b)| (p.to_string(), s, b.to_vec()))
                    .collect(),
                seen: Mutex::new(Vec::new()),
            })
        }

        fn jawab(&self, url: &str) -> HttpResponse {
            self.seen.lock().unwrap().push(url.to_string());
            let Some((_, status, body)) = self
                .routes
                .iter()
                .find(|(pola, _, _)| url.contains(pola.as_str()))
            else {
                return HttpResponse {
                    status: 404,
                    body: HttpBody::Bytes {
                        data: Arc::from(Vec::new()),
                        mimetype: None,
                    },
                    headers: vec![],
                };
            };
            HttpResponse {
                status: *status,
                body: HttpBody::Bytes {
                    data: Arc::from(body.clone()),
                    mimetype: None,
                },
                headers: vec![],
            }
        }
    }

    impl HttpGet for StubRute {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            Ok(self.jawab(url))
        }
        fn post_json(&self, url: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            Ok(self.jawab(url))
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma JSON/GET")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma JSON/GET")
        }
    }

    #[test]
    fn dl_stream_dood_mengirim_video_ke_whatsapp() {
        let detail = r#"{"success":true,"data":{"post_url":"https://nekopoi.care/?p=65088","title":"Video Uji","links":[],"streams":[{"name":"Stream 1","url":"https://playmogo.com/e/abcdef"}]}}"#;
        let html = r#"<script>$.get("/pass_md5/abc/TOKEN123", function(data){})</script>"#;
        let http = StubRute::new(vec![
            ("/download/nekopoi", 200, detail.as_bytes()),
            ("playmogo.com/e/", 200, html.as_bytes()),
            ("/pass_md5/", 200, b"https://cdn.test/"),
            ("cdn.test/", 200, b"VIDEO"),
        ]);
        let r = inti(run_rute(http.clone(), &["dl", "65088", "0"]));
        let Reply::Video {
            media: Some(MediaSource::Bytes { data, mimetype }),
            caption,
            ..
        } = r
        else {
            panic!("harus video, dapat {r:?}");
        };
        assert_eq!(mimetype.as_deref(), Some("video/mp4"));
        assert_eq!(data.as_ref(), b"VIDEO");
        assert!(caption.contains("Video Uji"), "{caption}");
        let seen = http.seen.lock().unwrap();
        assert!(seen.iter().any(|u| u.contains("/pass_md5/")));
        assert!(seen.iter().any(|u| u.contains("cdn.test")));
    }

    #[derive(Debug)]
    struct StubGate {
        detail: Vec<u8>,
        kunjungan: Mutex<usize>,
        body_solver: Mutex<Option<Value>>,
        seen: Mutex<Vec<String>>,
    }

    impl StubGate {
        fn new(detail: &str) -> Arc<Self> {
            Arc::new(Self {
                detail: detail.as_bytes().to_vec(),
                kunjungan: Mutex::new(0),
                body_solver: Mutex::new(None),
                seen: Mutex::new(Vec::new()),
            })
        }

        fn jawab(status: u16, body: &[u8]) -> HttpResponse {
            HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(body.to_vec()),
                    mimetype: None,
                },
                headers: vec![],
            }
        }
    }

    impl HttpGet for StubGate {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            if url.contains("playmogo.com/e/") {
                let mut n = self.kunjungan.lock().unwrap();
                *n += 1;
                if *n == 1 {
                    return Ok(Self::jawab(
                        200,
                        br##"<script>turnstile.render("#turnstile-container", { sitekey: "0x4AAAAAACFq32tMjwLTJaKk" })</script>"##,
                    ));
                }
                return Ok(Self::jawab(
                    200,
                    br#"<script>$.get("/pass_md5/abc/TOKEN123", function(data){})</script>"#,
                ));
            }
            if url.contains("/dood?op=validate") {
                return Ok(Self::jawab(200, b""));
            }
            if url.contains("/pass_md5/") {
                return Ok(Self::jawab(200, b"https://cdn.test/"));
            }
            if url.contains("cdn.test/") {
                return Ok(Self::jawab(200, b"VIDEO"));
            }
            Ok(Self::jawab(404, b""))
        }

        fn post_json(&self, url: &str, body: &Value) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            if url.contains("/download/nekopoi") {
                return Ok(Self::jawab(200, &self.detail));
            }
            if url == SOLVER_TURNSTILE {
                *self.body_solver.lock().unwrap() = Some(body.clone());
                return Ok(Self::jawab(
                    200,
                    br#"{"status":true,"result":{"token":"TOKEN123"}}"#,
                ));
            }
            Ok(Self::jawab(404, b""))
        }

        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma JSON/GET")
        }

        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma JSON/GET")
        }
    }

    #[test]
    fn dl_stream_dood_melewati_gate_turnstile() {
        let detail = r#"{"success":true,"data":{"post_url":"https://nekopoi.care/?p=65088","title":"Video Uji","links":[],"streams":[{"name":"Stream 1","url":"https://playmogo.com/e/abcdef"}]}}"#;
        let http = StubGate::new(detail);
        let c = Ctx {
            prefix: ".".into(),
            command: "nekopoi".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            http: http.clone(),
            args: vec!["dl".into(), "65088".into(), "0".into()],
            text: "dl 65088 0".into(),
            ..Default::default()
        };
        let r = inti((oktz_plugin_api::find("nekopoi").unwrap().handler)(c));
        let Reply::Video {
            media: Some(MediaSource::Bytes { data, mimetype }),
            caption,
            ..
        } = r
        else {
            panic!("harus video, dapat {r:?}");
        };
        assert_eq!(mimetype.as_deref(), Some("video/mp4"));
        assert_eq!(data.as_ref(), b"VIDEO");
        assert!(caption.contains("Video Uji"), "{caption}");
        let body = http.body_solver.lock().unwrap().clone().unwrap();
        assert_eq!(body["sitekey"], "0x4AAAAAACFq32tMjwLTJaKk");
        assert_eq!(body["siteurl"], "https://playmogo.com/e/abcdef");
        assert_eq!(body["timeout"], 90);
        let seen = http.seen.lock().unwrap();
        assert!(
            seen.iter()
                .any(|u| u.contains("/dood?op=validate&gc_response=TOKEN123"))
        );
        assert!(seen.iter().any(|u| u.contains("/pass_md5/")));
        assert!(seen.iter().any(|u| u.contains("cdn.test")));
        assert_eq!(*http.kunjungan.lock().unwrap(), 2);
    }

    type BalasanAntre = (u16, Vec<u8>, Vec<(String, String)>);

    #[derive(Debug)]
    struct StubAntre {
        replies: Mutex<VecDeque<BalasanAntre>>,
        seen: Mutex<Vec<oktz_plugin_api::HttpCall>>,
    }

    impl StubAntre {
        fn new(replies: Vec<(u16, String, Vec<(String, String)>)>) -> Arc<Self> {
            Arc::new(Self {
                replies: Mutex::new(
                    replies
                        .into_iter()
                        .map(|(s, b, h)| (s, b.into_bytes(), h))
                        .collect(),
                ),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for StubAntre {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat HttpCall::call")
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat HttpCall::call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat HttpCall::call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("lewat HttpCall::call")
        }
        fn call(&self, req: &oktz_plugin_api::HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            let mut replies = self.replies.lock().unwrap();
            let (status, body, headers) = if replies.len() > 1 {
                replies.pop_front().unwrap()
            } else {
                replies.front().cloned().unwrap_or_default()
            };
            Ok(HttpResponse {
                status,
                body: HttpBody::Bytes {
                    data: Arc::from(body),
                    mimetype: None,
                },
                headers,
            })
        }
    }

    #[test]
    fn dl_shortlink_sfl_di_bypass_sebelum_unduh_dood() {
        let detail = r#"{"success":true,"data":{"post_url":"https://nekopoi.care/?p=65088","title":"Video Uji","links":[{"name":"Mp4Upload","quality":"720p","url":"https://sfl.gl/abc"}],"streams":[]}}"#;
        let gateway = r#"<form action="https://blog.example/go"><input name="ray_id" value="ray"><input name="alias" value="abc"></form>"#;
        let ready =
            r#"<script>window.location.href = "https:\/\/playmogo.com\/e\/abcdef";</script>"#;
        let http = StubAntre::new(vec![
            (200, detail.to_string(), vec![]),
            (200, gateway.to_string(), vec![]),
            (
                302,
                String::new(),
                vec![
                    ("location".into(), "https://blog.example/a".into()),
                    ("set-cookie".into(), "XSRF-TOKEN=abc; Path=/".into()),
                ],
            ),
            (200, "<html>a</html>".into(), vec![]),
            (200, r#"{"step":2}"#.into(), vec![]),
            (
                200,
                r#"{"url":"https://blog.example/ready"}"#.into(),
                vec![],
            ),
            (200, ready.into(), vec![]),
            (
                200,
                r#"<script>$.get("/pass_md5/abc/TOKEN123", function(data){})</script>"#.into(),
                vec![],
            ),
            (200, "https://cdn.test/".into(), vec![]),
            (200, "VIDEO".into(), vec![]),
        ]);
        let c = Ctx {
            prefix: ".".into(),
            command: "nekopoi".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            http: http.clone(),
            args: vec!["dl".into(), "65088".into(), "0".into()],
            text: "dl 65088 0".into(),
            ..Default::default()
        };
        let r = inti((oktz_plugin_api::find("nekopoi").unwrap().handler)(c));
        let Reply::Video {
            media: Some(MediaSource::Bytes { data, mimetype }),
            caption,
            ..
        } = r
        else {
            panic!("harus video, dapat {r:?}");
        };
        assert_eq!(mimetype.as_deref(), Some("video/mp4"));
        assert_eq!(data.as_ref(), b"VIDEO");
        assert!(caption.contains("Video Uji"), "{caption}");
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen[0].url, "https://oktzofc.cv/api/v1/download/nekopoi");
        assert_eq!(seen[1].url, "https://sfl.gl/abc");
        assert!(seen.iter().any(|r| r.url == "https://blog.example/api/go"));
        assert!(seen.iter().any(|r| r.url.contains("/pass_md5/")));
    }

    #[test]
    fn dl_shortlink_sfl_memakai_fallback_izen_saat_cloudflare() {
        let detail = r#"{"success":true,"data":{"post_url":"https://nekopoi.care/?p=65088","title":"Video Uji","links":[{"name":"Mp4Upload","quality":"720p","url":"https://sfl.gl/abc"}],"streams":[]}}"#;
        let http = StubAntre::new(vec![
            (200, detail.to_string(), vec![]),
            (
                403,
                "<html><title>Just a moment...</title></html>".into(),
                vec![("cf-mitigated".into(), "challenge".into())],
            ),
            (
                200,
                r#"{"success":true,"data":{"result":{"status":"success","result":"https://playmogo.com/e/abcdef"}}}"#.into(),
                vec![],
            ),
            (
                200,
                r#"<script>$.get("/pass_md5/abc/TOKEN123", function(data){})</script>"#.into(),
                vec![],
            ),
            (200, "https://cdn.test/".into(), vec![]),
            (200, "VIDEO".into(), vec![]),
        ]);
        let c = Ctx {
            prefix: ".".into(),
            command: "nekopoi".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            http: http.clone(),
            args: vec!["dl".into(), "65088".into(), "0".into()],
            text: "dl 65088 0".into(),
            ..Default::default()
        };
        let r = inti((oktz_plugin_api::find("nekopoi").unwrap().handler)(c));
        let Reply::Video {
            media: Some(MediaSource::Bytes { data, .. }),
            ..
        } = r
        else {
            panic!("harus video, dapat {r:?}");
        };
        assert_eq!(data.as_ref(), b"VIDEO");
        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 6);
        assert_eq!(seen[1].url, "https://sfl.gl/abc");
        assert!(
            seen[2]
                .url
                .contains("izenLOL?url=https%3A%2F%2Fsfl.gl%2Fabc")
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
        assert!(link_berguna(&Link {
            name: "Mp4Upload".into(),
            quality: "720p".into(),
            url: "https://sfl.gl/abc".into()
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
