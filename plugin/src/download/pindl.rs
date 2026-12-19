//! Unduh gambar/video dari Pinterest.

// Cabang unduh/HLS disiapkan untuk saat resolver tersedia; saat ini jalur
// tersebut tidak terjangkau lewat stub.
#![allow(dead_code)]

use oktz_plugin_api::{Ctx, HttpCall, MediaSource, Reply, plugin};

use crate::common::host_dari;

/// Batas body video (dan batas file yang boleh dikirim).
pub(crate) const BATAS_BODY_VIDEO: u64 = 64 * 1024 * 1024;

/// UA unduhan fallback video Pinterest.
pub(crate) const UA_PINTEREST: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36";

/// Kartu pakai, delimiter markdown-nya backtick.
pub(crate) fn help(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.pindl.kafae9c8d0a",
        &[
            ("p0", &format!("{}", prefix)),
            ("p1", &format!("{}", prefix)),
        ],
    )
}

/// URL bukan Pinterest.
pub(crate) const BAD_URL: &str = "❌ URL tidak valid. Gunakan link Pinterest.";

/// Tidak ada satu pun file yang terkirim.
///
/// `last_error` kosong atau `None` menghilangkan baris "Penyebab"; teks yang ada
/// dipotong 120 karakter.
pub(crate) fn gagal(last_error: Option<&str>) -> String {
    let sebab = match last_error {
        Some(err) if !err.is_empty() => format!("> Penyebab: `{}`\n", potong_120(err)),
        _ => String::new(),
    };
    crate::common::i18n_tr_fill(
        "plugins.pindl.k606153c733",
        &[("p0", &format!("{}", sebab))],
    )
}

/// Potong teks maksimal 120 karakter.
fn potong_120(s: &str) -> String {
    s.chars().take(120).collect()
}

/// `terlaluBesar` — batas inklusif: file tepat sebesar batas
/// masih boleh dikirim.
pub(crate) fn terlalu_besar(ukuran: u64) -> bool {
    ukuran > BATAS_BODY_VIDEO
}

/// Hasil `rencanaVideo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rencana {
    pub master_url: String,
    pub hls: bool,
}

/// Ubah URL video menjadi kandidat HLS master: kualitas diganti `hls` dan
/// ekstensi `.mp4` menjadi `.m3u8`.
pub(crate) fn rencana_video(url: Option<&str>) -> Rencana {
    let asal = url.unwrap_or("");
    let master_url = if asal.contains(".mp4") {
        asal.replace("720p", "hls")
            .replace("480p", "hls")
            .replace("360p", "hls")
            .replace("240p", "hls")
            .replace(".mp4", ".m3u8")
    } else {
        asal.to_string()
    };
    let hls = master_url.contains(".m3u8");
    Rencana { master_url, hls }
}

/// `hostPinterest` — guard per label: `pin.it` langsung
/// benar, host lain harus punya satu label bernama `pinterest` dan pathname-nya
/// diawali `/pin/`.
pub(crate) fn host_pinterest(url: &str) -> bool {
    let Some(host) = host_dari(url) else {
        return false;
    };
    if host == "pin.it" {
        return true;
    }
    if !host.split('.').any(|label| label == "pinterest") {
        return false;
    }
    pathname_dari(url)
        .is_some_and(|p| p.len() >= 5 && p.as_bytes()[..5].eq_ignore_ascii_case(b"/pin/"))
}

/// `parsed.pathname` — bagian URL setelah host dan sebelum `?`/`#`, **termasuk**
/// garis miring pembuka (`/pin/123`, bukan `pin/123`). `None` kalau URL tidak
/// punya pathname sama sekali (mis. `https://pinterest.com`).
fn pathname_dari(url: &str) -> Option<&str> {
    let rest = url.trim().split_once("://")?.1;
    let miring = rest.find('/')?;
    Some(rest[miring..].split(['?', '#']).next().unwrap_or(""))
}

/// Varian video dan audio hasil parsing master HLS.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Varian {
    pub video: Option<String>,
    pub audio: Option<String>,
}

/// Baca manifest master HLS dan pilih varian VIDEO
/// `BANDWIDTH` tertinggi, plus URI audio pertama yang ditandai `TYPE=AUDIO`.
///
/// `master_url` adalah URL hasil [`rencana_video`]; base relatif dihitung dari
/// direktori URL itu. Baris `#EXT-X-STREAM-INF` tanpa URI berikutnya dilewati.
pub(crate) fn pilih_varian(master_url: &str, manifest: &str) -> Varian {
    let lines: Vec<&str> = manifest
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let base = base_url_dari(master_url);
    let mut varian = Varian::default();
    let mut last_bandwidth: u64 = 0;

    for (i, line) in lines.iter().enumerate() {
        if line.starts_with("#EXT-X-STREAM-INF") {
            let bw = angka_setelah(line, "BANDWIDTH=").unwrap_or(0);
            if bw > last_bandwidth {
                last_bandwidth = bw;
                let Some(candidate) = lines.get(i + 1).copied() else {
                    continue;
                };
                varian.video = Some(jadi_absolut(candidate, &base));
            }
        }
        if line.starts_with("#EXT-X-MEDIA")
            && line.contains("TYPE=AUDIO")
            && let Some(uri) = teks_dalam_kutip(line, "URI=")
        {
            varian.audio = Some(jadi_absolut(&uri, &base));
        }
    }
    varian
}

/// Direktori URL master (termasuk slash penutup), atau kosong tanpa slash.
fn base_url_dari(master_url: &str) -> String {
    match master_url.rfind('/') {
        Some(i) => master_url[..i + 1].to_string(),
        None => String::new(),
    }
}

/// Ambil angka BANDWIDTH sesudah label.
fn angka_setelah(line: &str, label: &str) -> Option<u64> {
    let after = &line[line.find(label)? + label.len()..];
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// Ambil nilai URI berkutip ganda.
fn teks_dalam_kutip(line: &str, label: &str) -> Option<String> {
    let after = &line[line.find(label)? + label.len()..];
    let rest = after.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Gabungkan URI relatif dengan base; URI absolut dibiarkan.
fn jadi_absolut(u: &str, base: &str) -> String {
    if u.starts_with("http") {
        u.to_string()
    } else {
        format!("{base}{u}")
    }
}

/// Satu media hasil normalisasi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Media {
    pub jenis: String,
    pub url: String,
}

/// `dariLokal` — entri media PERTAMA dengan URL http;
/// tipe yang bukan video/image ditolak, bukan ditebak jadi gambar.
pub(crate) fn normalize_pinterest(hasil: &serde_json::Value) -> Result<Media, ()> {
    let Some(media) = hasil.get("media").and_then(serde_json::Value::as_array) else {
        return Err(());
    };
    let terbaik = media
        .iter()
        .find(|m| {
            m.get("url")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|u| {
                    let kecil = u.trim().to_lowercase();
                    kecil.starts_with("http://") || kecil.starts_with("https://")
                })
        })
        .ok_or(())?;
    let jenis = terbaik
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if jenis != "video" && jenis != "image" {
        return Err(());
    }
    Ok(Media {
        jenis: jenis.to_string(),
        url: terbaik
            .get("url")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
    })
}

/// Resolve media lewat scraper lokal; hasil kosong/rusak ditolak.
fn resolve_pinterest(http: &dyn oktz_plugin_api::HttpGet, url: &str) -> Result<Media, ()> {
    let hasil = oktz_scraper::pindl::scrape_pinterest(http, url).unwrap_or(serde_json::Value::Null);
    normalize_pinterest(&hasil)
}
#[plugin(
    name = "pindl",
    alias = ["pinterestdl", "pindownload", "pintdl"],
    category = "download",
    description = "Download gambar/video dari Pinterest",
    usage = ".pindl <url>",
    example = ".pindl https://pin.it/xxx",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn pindl(ctx: Ctx) -> Reply {
    let url = ctx.text.trim();

    if url.is_empty() {
        return Reply::text(help(&ctx.prefix));
    }

    // Syarat `includes` hanya menyaring teks tanpa struktur URL
    // lebih dulu; `host_pinterest` yang menentukan.
    let mention_pinterest = url.contains("pinterest") || url.contains("pin.it");
    if !mention_pinterest || !host_pinterest(url) {
        return Reply::text(crate::common::i18n_tr("plugins.pindl.k42b54a1958"));
    }

    match resolve_pinterest(ctx.http.as_ref(), url) {
        // Satu media per pin (`normalize` hanya meneruskan
        // satu). Video memakai jalur fallback: buffer diunduh
        // UA + Referer Pinterest. Gambar dan GIF (
        // lalu dikirim sebagai URL bila konversi tidak tersedia.
        Ok(media) => {
            if media.jenis == "video" {
                // Unduh `media.url` dengan header UA + Referer Pinterest
                // Pinterest memblokir UA generik.
                let res = ctx.http.call(
                    &HttpCall::get(&media.url)
                        .header("User-Agent", UA_PINTEREST)
                        .header("Referer", "https://www.pinterest.com/"),
                );
                match res {
                    Ok(res) if (200..300).contains(&res.status) => {
                        let data = res.body.bytes().to_vec();
                        if !data.is_empty() {
                            return Reply::video(MediaSource::bytes(data), "").with_reaction("✅");
                        }
                    }
                    _ => {}
                }
                // Fallback gagal → `lastError` terisi, `sentCount` tetap 0
                //
                return Reply::text(gagal(Some("Gagal mengunduh video Pinterest")))
                    .with_reaction("❌");
            }
            // Kirim gambar dari URL media.
            Reply::image(MediaSource::url(media.url), "").with_reaction("✅")
        }
        // `m.pushName` tidak ada di `Ctx`, jadi `User`.
        Err(()) => Reply::text(crate::common::error_template(&ctx)).with_reaction("☢"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::find;
    use oktz_plugin_api::{HttpBody, HttpCall, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    const SENDER: &str = "628111@s.whatsapp.net";

    fn run(text: &str) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "pindl".into(),
            sender: SENDER.into(),
            chat: SENDER.into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            ..Default::default()
        };
        (find("pindl").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn reaksi(r: &Reply) -> Option<&str> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji.as_str()),
            _ => None,
        }
    }

    fn isi(r: &Reply) -> &Reply {
        match r.without_mutations() {
            Reply::Reaction { reply, .. } => reply.as_ref(),
            lain => lain,
        }
    }

    /// Stub resolver Pinterest: cookie, proxy, lalu media video.
    #[derive(Debug, Default)]
    struct PinterestStub {
        seen: Mutex<Vec<HttpCall>>,
    }

    impl HttpGet for PinterestStub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.call(&HttpCall::get(url))
        }
        fn post_json(&self, _: &str, _: &serde_json::Value) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper Pinterest memakai form mentah")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper Pinterest memakai HttpCall::call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("scraper Pinterest tidak multipart")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            let (body, headers) = if req.url.contains("ilovepin.net/id") {
                (
                    "<html>".to_string(),
                    vec![("set-cookie".into(), "sess=1".into())],
                )
            } else if req.url.contains("ilovepin.net/proxy.php") {
                (
                    serde_json::json!({
                        "api": {
                            "status": "OK",
                            "mediaItems": [{
                                "type": "Video",
                                "mediaQuality": "HD",
                                "mediaRes": "720p",
                                "mediaFileSize": "2 MB",
                                "mediaUrl": "https://cdn.pin/video.mp4"
                            }]
                        }
                    })
                    .to_string(),
                    Vec::new(),
                )
            } else if req.url == "https://cdn.pin/video.mp4" {
                ("VIDEO".to_string(), Vec::new())
            } else {
                return Err(HttpError {
                    message: format!("URL tak dikenal stub: {}", req.url),
                });
            };
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers,
            })
        }
    }

    fn run_dengan_http(http: Arc<dyn HttpGet>, text: &str) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "pindl".into(),
            sender: SENDER.into(),
            chat: SENDER.into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            http,
            ..Default::default()
        };
        (find("pindl").unwrap().handler)(ctx)
    }

    #[test]
    fn plugin_registers_with_expected_metadata() {
        let p = find("pindl").unwrap();
        assert_eq!(p.meta.name, "pindl");
        assert_eq!(p.meta.alias, ["pinterestdl", "pindownload", "pintdl"]);
        assert_eq!(p.meta.category, "download");
        assert_eq!(p.meta.description, "Download gambar/video dari Pinterest");
        assert_eq!(p.meta.usage, ".pindl <url>");
        assert_eq!(p.meta.example, ".pindl https://pin.it/xxx");
        assert_eq!(p.meta.cooldown, 10);
        assert_eq!(p.meta.energi, 1);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
        assert!(!p.meta.is_admin && !p.meta.is_bot_admin);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["pinterestdl", "pindownload", "pintdl"] {
            assert_eq!(find(a).unwrap().meta.name, "pindl", "alias {a}");
        }
    }

    #[test]
    fn a_missing_link_shows_the_card_without_reacting() {
        for text in ["", "   ", "\t"] {
            let r = run(text);
            assert_eq!(text_of(&r), help("."), "input {text:?}");
            assert_eq!(reaksi(&r), None, "input {text:?}");
        }
    }

    #[test]
    fn the_card_follows_the_prefix() {
        let ctx = Ctx {
            prefix: "!".into(),
            command: "pindl".into(),
            sender: SENDER.into(),
            chat: SENDER.into(),
            ..Default::default()
        };
        let r = (find("pindl").unwrap().handler)(ctx);
        assert_eq!(text_of(&r), help("!"));
    }

    #[test]
    fn only_real_pinterest_hosts_pass_the_guard() {
        for good in [
            "https://pin.it/xxx",
            "https://PIN.IT/xxx",
            "https://www.pinterest.com/pin/123",
            "http://pinterest.com/pin/123",
            "https://m.pinterest.com/pin/123",
            "https://sub.pinterest.com/pin/1",
            // `host === "pin.it"` tidak memeriksa pathname sama sekali.
            "https://pin.it/PIN/123",
            "https://pinterest.com/pin/",
            "  https://pin.it/xxx  ",
        ] {
            assert!(host_pinterest(good), "harus lolos: {good}");
        }
        for bad in [
            "https://pinterest.com/other/123",
            "https://notpinterest.com/pin/1",
            "https://pin.it.evil.example/x",
            "https://evil.example/x?u=pin.it",
            "pinterest.com/pin/1",
            "ftp://pinterest.com/pin/1",
            "ftp://example.invalid/file",
            // Tanpa pathname ada: `/^\/pin\//` tidak bisa cocok.
            "https://pinterest.com",
            "",
        ] {
            assert!(!host_pinterest(bad), "harus ditolak: {bad}");
        }
    }

    #[test]
    fn the_string_guard_never_lets_anything_through_on_its_own() {
        // Pengecekan substring `pinterest`/`pin.it` terlalu longgar,
        // tapi `host_pinterest` menyiratkan keduanya — guard plugin tetap utuh.
        for text in [
            "https://example.com/x",
            "https://notpinterest.com/pin/1",
            "pinterest",
            "pin.it",
            "halo dunia",
        ] {
            let r = run(text);
            assert_eq!(text_of(&r), BAD_URL, "input {text}");
            assert_eq!(reaksi(&r), None, "input {text}");
        }
    }

    #[test]
    fn the_resolve_failure_lands_on_the_generic_catch_branch() {
        let r = run("https://pin.it/xxx");
        assert_eq!(
            text_of(&r),
            crate::common::error_template_bawaan(".", "pindl")
        );
        assert_eq!(reaksi(&r), Some("☢"));
    }

    #[test]
    fn video_pinterest_diunduh_dengan_header_yang_diminta() {
        // Fallback mengunduh byte dengan UA + Referer lalu mengirim buffer video.
        let http = Arc::new(PinterestStub::default());
        let r = run_dengan_http(http.clone(), "https://pin.it/abc");
        match isi(&r) {
            Reply::Video { media, .. } => {
                assert_eq!(media, &Some(MediaSource::bytes(b"VIDEO".to_vec())))
            }
            lain => panic!("harus video, dapat {lain:?}"),
        }
        assert_eq!(reaksi(&r), Some("✅"));

        let seen = http.seen.lock().unwrap();
        assert_eq!(seen.len(), 3, "cookie, proxy, lalu media");
        let media = seen.last().expect("request media");
        let cari = |nama: &str| {
            media
                .headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(nama))
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(cari("user-agent"), Some(UA_PINTEREST));
        assert_eq!(cari("referer"), Some("https://www.pinterest.com/"));
    }

    #[test]
    fn rencana_video_rewrites_quality_and_extension() {
        let r = |u: &str| rencana_video(Some(u));

        assert_eq!(
            r("https://cdn/v_720p.mp4").master_url,
            "https://cdn/v_hls.m3u8"
        );
        assert_eq!(
            r("https://cdn/v_480p.mp4").master_url,
            "https://cdn/v_hls.m3u8"
        );
        assert_eq!(
            r("https://cdn/v_360p.mp4").master_url,
            "https://cdn/v_hls.m3u8"
        );
        assert_eq!(
            r("https://cdn/v_240p.mp4").master_url,
            "https://cdn/v_hls.m3u8"
        );
        assert_eq!(
            r("https://cdn/v_1080p.mp4").master_url,
            "https://cdn/v_1080p.m3u8"
        );
        assert_eq!(
            r("https://cdn/a720p.mp4").master_url,
            "https://cdn/ahls.m3u8"
        );
        assert_eq!(
            r("https://cdn/a720p360p.mp4").master_url,
            "https://cdn/ahlshls.m3u8"
        );

        assert_eq!(
            r("https://cdn/v720p.mp4.mp4").master_url,
            "https://cdn/vhls.m3u8.m3u8"
        );
        assert_eq!(
            r("https://cdn/v.mp4.m3u8").master_url,
            "https://cdn/v.m3u8.m3u8"
        );
        assert_eq!(
            r("https://cdn/x/y720p.mp4").master_url,
            "https://cdn/x/yhls.m3u8"
        );
        assert_eq!(
            r("https://cdn/v.mp4?x=720p").master_url,
            "https://cdn/v.m3u8?x=hls"
        );
    }

    #[test]
    fn rencana_video_only_rewrites_urls_that_contain_mp4() {
        let r = |u: &str| rencana_video(Some(u));
        assert_eq!(r("https://cdn/720p").master_url, "https://cdn/720p");
        assert_eq!(
            r("https://cdn/a720p360p").master_url,
            "https://cdn/a720p360p"
        );
        assert_eq!(r("").master_url, "");
        assert_eq!(rencana_video(None).master_url, "");
    }

    #[test]
    fn the_hls_flag_is_read_from_the_rewritten_url() {
        assert!(rencana_video(Some("https://cdn/v_720p.mp4")).hls);
        assert!(rencana_video(Some("https://cdn/v.m3u8")).hls);
        assert!(rencana_video(Some("https://cdn/v.mp4?x=720p")).hls);
        // URL `.mp4` selalu ditulis ulang menjadi `.m3u8`.
        assert!(rencana_video(Some("https://cdn/v.mp4")).hls);
        assert!(!rencana_video(Some("https://cdn/720p")).hls);
        assert!(!rencana_video(Some("https://cdn/v.M3U8")).hls);
        assert!(rencana_video(Some("https://cdn/v.mp4.M3U8")).hls);
    }

    #[test]
    fn the_size_limit_is_inclusive() {
        assert_eq!(BATAS_BODY_VIDEO, 67_108_864);
        assert!(!terlalu_besar(0));
        assert!(!terlalu_besar(BATAS_BODY_VIDEO - 1));
        assert!(
            !terlalu_besar(BATAS_BODY_VIDEO),
            "tepat sebesar batas masih boleh"
        );
        assert!(terlalu_besar(BATAS_BODY_VIDEO + 1));
        assert!(terlalu_besar(100 * 1024 * 1024));
    }

    #[test]
    fn the_failure_message_drops_the_cause_line_when_it_is_empty() {
        assert_eq!(
            gagal(None),
            "❌ *ɢᴀɢᴀʟ*\n\n\
             > Videonya gagal diunduh.\n\
             > Pinterest biasanya memblokir unduhan dari luar — coba lagi nanti ya."
        );
        assert_eq!(
            gagal(Some("gagal sederhana")),
            "❌ *ɢᴀɢᴀʟ*\n\n\
             > Videonya gagal diunduh.\n\
             > Penyebab: `gagal sederhana`\n\
             > Pinterest biasanya memblokir unduhan dari luar — coba lagi nanti ya."
        );
    }

    #[test]
    fn the_cause_is_cut_to_120_characters() {
        let panjang = "E".repeat(200);
        let teks = gagal(Some(&panjang));
        let isi = teks
            .split("> Penyebab: `")
            .nth(1)
            .and_then(|s| s.split('`').next())
            .expect("baris Penyebab harus ada");
        assert_eq!(isi.chars().count(), 120);
        // String kosong menghilangkan baris penyebab.
        assert_eq!(gagal(Some("")), gagal(None));
    }

    #[test]
    fn the_highest_bandwidth_variant_wins() {
        let master = "https://cdn/pin/master.m3u8";
        let manifest = "#EXTM3U\n\
             #EXT-X-MEDIA:TYPE=AUDIO,URI=\"https://cdn/a.m3u8\"\n\
             #EXT-X-STREAM-INF:BANDWIDTH=800000\nlow/index.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=2400000\nhigh/index.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=1200000\nmid/index.m3u8\n";
        let v = pilih_varian(master, manifest);
        assert_eq!(v.video.as_deref(), Some("https://cdn/pin/high/index.m3u8"));
        assert_eq!(v.audio.as_deref(), Some("https://cdn/a.m3u8"));
    }

    #[test]
    fn a_relative_uri_is_joined_to_the_directory_of_the_master_url() {
        // `baseUrl` dihitung dari `masterUrl`, bukan dari teks manifest.
        let manifest = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nseg/v.m3u8\n";
        let v = pilih_varian("https://cdn/pin/master.m3u8", manifest);
        assert_eq!(v.video.as_deref(), Some("https://cdn/pin/seg/v.m3u8"));

        let tanpa = pilih_varian("master.m3u8", manifest);
        assert_eq!(tanpa.video.as_deref(), Some("seg/v.m3u8"));
    }

    #[test]
    fn an_absolute_uri_is_left_alone() {
        let v = pilih_varian(
            "https://cdn/pin/master.m3u8",
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nhttps://cdn/x.m3u8\n",
        );
        assert_eq!(v.video.as_deref(), Some("https://cdn/x.m3u8"));
        let absolut = pilih_varian(
            "https://cdn/pin/master.m3u8",
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nhttpX/v.m3u8\n",
        );
        assert_eq!(absolut.video.as_deref(), Some("httpX/v.m3u8"));
    }

    #[test]
    fn a_manifest_ending_on_the_variant_line_is_ignored() {
        let master = "https://cdn/pin/master.m3u8";
        assert_eq!(
            pilih_varian(master, "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=9999\n").video,
            None
        );
        assert_eq!(pilih_varian(master, ""), Varian::default());
        assert_eq!(pilih_varian(master, "   \n\n  \n"), Varian::default());
    }

    #[test]
    fn a_line_without_bandwidth_counts_as_zero() {
        // Varian tanpa BANDWIDTH dianggap 0; varian berikutnya yang punya
        // bandwidth menang.
        let v = pilih_varian(
            "https://cdn/pin/master.m3u8",
            "#EXTM3U\n#EXT-X-STREAM-INF\npertama.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=1\nkedua.m3u8\n",
        );
        assert_eq!(v.video.as_deref(), Some("https://cdn/pin/kedua.m3u8"));
    }

    #[test]
    fn the_plugin_only_reads_and_never_mutates() {
        assert!(run("https://pin.it/xxx").mutations().is_empty());
    }

    #[test]
    #[ignore = "uji jaringan Pinterest; set OKTZ_TEST_PINTEREST_URL"]
    fn live_pindl_mengambil_media() {
        use crate::download::live_test::{assert_media, env_required, live_ctx};

        let url = env_required("OKTZ_TEST_PINTEREST_URL");
        let (http, ctx) = live_ctx("pindl", &url, vec![url.clone()]);
        let reply = (oktz_plugin_api::find("pindl").unwrap().handler)(ctx);
        assert_media(&reply, &["video", "image"], &http);
    }
}
