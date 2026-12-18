//! Video `rule34video.com` tanpa yt-dlp.
//!
//! Extractor `Rule34VideoIE` yt-dlp 2026.11.23 tidak berfungsi untuk situs
//! saat ini (hanya mencari link `download=true`, halaman kini hanya
//! menyediakan `var flashvars = {...}`). Karena itu halaman diambil lewat
//! `ctx.http` (UA Chrome 120 bawaan `ureq_http`), `video_url` 360p
//! diambil dari blok flashvars, dan URL-nya dikirim langsung — bot tidak
//! mengunduh video; pipeline yang mengambil saat kirim.

use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};

use super::safety::{aman, host_diizinkan};

const CAPTION: &str = "🔞 *Rule34 Video*";

pub(crate) struct Halaman {
    pub video_url: String,
    pub judul: String,
    pub tag: String,
}

pub(crate) fn parse_flashvars(html: &str) -> Option<Halaman> {
    let mulai = html.find("var flashvars = {")? + "var flashvars = {".len();
    let blok = html[mulai..]
        .split_once("kt_player(")
        .map_or(&html[mulai..], |(a, _)| a);
    let video_url = field(blok, "video_url")?;
    if !video_url.starts_with("https://") {
        return None;
    }
    let judul = field(blok, "video_title").unwrap_or_default();
    let mut tag = field(blok, "video_tags").unwrap_or_default();
    if let Some(kategori) = field(blok, "video_categories") {
        if !tag.is_empty() {
            tag.push_str(", ");
        }
        tag.push_str(&kategori);
    }
    Some(Halaman {
        video_url,
        judul,
        tag,
    })
}

fn field(blok: &str, kunci: &str) -> Option<String> {
    let pos = blok.find(kunci)?;
    let sisa = &blok[pos + kunci.len()..];
    let sisa = sisa.split_once(':')?.1;
    let kutip = sisa
        .find(['\'', '"'])
        .map(|i| (i, sisa.as_bytes()[i] as char))?;
    let isi = &sisa[kutip.0 + 1..];
    let selesai = isi.find(kutip.1)?;
    Some(isi[..selesai].replace("\\/", "/").replace("&amp;", "&"))
}

pub(crate) fn url_halaman_valid(url: &str) -> bool {
    if !host_diizinkan(url, &["rule34video.com"]) {
        return false;
    }
    let sisa = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or_default();
    let path = match sisa.find(['?', '#']) {
        Some(i) => &sisa[..i],
        None => sisa,
    };
    let mut segmen = path.split('/');
    segmen.next();
    match (segmen.next(), segmen.next()) {
        (Some("video"), Some(id)) | (Some("videos"), Some(id)) => {
            !id.is_empty() && id.chars().all(|c| c.is_ascii_digit())
        }
        _ => false,
    }
}

pub(crate) fn url_video_valid(url: &str) -> bool {
    url.len() <= 2048
        && url.starts_with("https://")
        && host_diizinkan(url, &["rule34video.com"])
        && url
            .strip_prefix("https://")
            .is_some_and(|s| s.contains("/get_file/"))
}

#[plugin(
    name = "r34vid",
    alias = ["r34vid"],
    category = "nsfw",
    description = "Video dari rule34video.com",
    usage = ".r34vid <url rule34video>",
    example = "",
    cooldown = 15,
    energi = 3,
    is_enabled = true,
    is_owner = false,
    is_premium = true,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn r34vid(ctx: Ctx) -> Reply {
    let Some(arg) = ctx.args.first().map(|s| s.trim()) else {
        return Reply::text(format!(
            "Kirim URL video. Contoh: {}r34vid https://rule34video.com/video/3065157/x/",
            ctx.prefix
        ));
    };
    if !url_halaman_valid(arg) {
        return Reply::text(ctx.tr("plugins.r34vid.k4af83495d5").to_string()).with_reaction("❌");
    }
    let res = match ctx.http.get(arg) {
        Ok(r) => r,
        Err(e) => {
            return galat(
                &ctx,
                &ctx.tr_fill("plugins.r34vid.k92b3b56847", &[("p0", &format!("{:?}", e))]),
            );
        }
    };
    if res.status != 200 {
        return galat(&ctx, &format!("HTTP {}", res.status));
    }
    let html = String::from_utf8_lossy(res.body.bytes()).into_owned();
    let Some(h) = parse_flashvars(&html) else {
        return galat(&ctx, "flashvars/video_url tidak ditemukan di halaman");
    };
    if !url_video_valid(&h.video_url) {
        return galat(&ctx, "URL video dari flashvars tidak lolos validasi host");
    }
    if !aman(&format!("{} {}", h.judul, h.tag)) {
        return Reply::text("Konten ditolak oleh filter keamanan.").with_reaction("❌");
    }
    Reply::video(MediaSource::url(h.video_url), CAPTION).with_reaction("✅")
}

fn galat(ctx: &Ctx, detail: &str) -> Reply {
    tracing::warn!(command = %ctx.command, err = %detail, "r34vid gagal");
    let s = detail.replace(['\n', '\r'], " ");
    let ringkas: String = s.chars().take(180).collect();
    Reply::text(format!(
        "{}\n\n> `{}`",
        crate::common::error_template(ctx),
        ringkas
    ))
    .with_reaction("❌")
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Stub {
        status: u16,
        isi: String,
        seen: Mutex<Vec<String>>,
    }

    impl Stub {
        fn teks(status: u16, isi: &str) -> Self {
            Self {
                status,
                isi: isi.to_string(),
                seen: Mutex::new(Vec::new()),
            }
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            Ok(HttpResponse {
                status: self.status,
                body: HttpBody::Bytes {
                    data: Arc::from(self.isi.as_bytes().to_vec()),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
        fn post_json(&self, _: &str, _: &serde_json::Value) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma GET")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma GET")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("cuma GET")
        }
    }

    fn ctx(http: Arc<Stub>, arg: &str) -> Ctx {
        let mut c = Ctx {
            prefix: ".".into(),
            command: "r34vid".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            http,
            ..Default::default()
        };
        if !arg.is_empty() {
            c.args = vec![arg.into()];
            c.text = arg.into();
        }
        c
    }

    const HTML: &str = r#"
<script>
var flashvars = {
    video_id: '3065157',
    video_title: 'Shot It-(mmd hmv)',
    video_tags: 'ahegao, animation, straight',
    video_categories: '3D, MMD',
    preview_url: 'https://rule34video.com/contents/preview.jpg',
    video_url: 'https://rule34video.com/get_file/58/aa/3065000/3065157/3065157_360.mp4/?v-acctoken=abc',
    video_url_text: '360p',
    video_alt_url: 'https://rule34video.com/get_file/58/bb/3065000/3065157/3065157_480p.mp4/?v-acctoken=def'
};
</script>
"#;

    #[test]
    fn parse_flashvars_ambil_field_yang_dipakai() {
        let h = parse_flashvars(HTML).expect("harus terparse");
        assert_eq!(
            h.video_url,
            "https://rule34video.com/get_file/58/aa/3065000/3065157/3065157_360.mp4/?v-acctoken=abc"
        );
        assert_eq!(h.judul, "Shot It-(mmd hmv)");
        assert!(h.tag.contains("ahegao"));
        assert!(h.tag.contains("MMD"));
    }

    #[test]
    fn parse_flashvars_none_kalau_tidak_ada() {
        assert!(parse_flashvars("<html>tidak ada</html>").is_none());
        assert!(
            parse_flashvars("var flashvars = { video_title: 'x' };").is_none(),
            "tanpa video_url harus ditolak"
        );
    }

    #[test]
    fn url_halaman_dan_video_divalidasi() {
        assert!(url_halaman_valid(
            "https://rule34video.com/video/3065157/shot-it/"
        ));
        assert!(url_halaman_valid(
            "http://www.rule34video.com/videos/3065157/x/"
        ));
        assert!(!url_halaman_valid("https://rule34video.com/tags/123/"));
        assert!(!url_halaman_valid("https://evil.com/video/1/"));
        assert!(url_video_valid(
            "https://rule34video.com/get_file/58/a/b/c.mp4/?v-acctoken=x"
        ));
        assert!(!url_video_valid("https://evil.com/get_file/1/x.mp4"));
    }

    #[test]
    fn tag_terlarang_ditolak_sebelum_kirim() {
        let html = HTML.replace("ahegao", "loli");
        let http = Arc::new(Stub::teks(200, &html));
        let r = (oktz_plugin_api::find("r34vid").unwrap().handler)(ctx(
            http,
            "https://rule34video.com/video/3065157/x/",
        ));
        assert!(
            r.without_mutations().media_source().is_none(),
            "tidak boleh kirim media"
        );
        assert!(
            !r.without_mutations()
                .text_body()
                .unwrap_or_default()
                .is_empty()
        );
    }

    #[test]
    fn sukses_kirim_media_url_tanpa_unduh() {
        let http = Arc::new(Stub::teks(200, HTML));
        let r = (oktz_plugin_api::find("r34vid").unwrap().handler)(ctx(
            http.clone(),
            "https://rule34video.com/video/3065157/shot-it/",
        ));
        let mut cur = r.without_mutations();
        while let Reply::Reaction { reply, .. } = cur {
            cur = reply;
        }
        match cur.media_source().unwrap() {
            MediaSource::Url { url, .. } => {
                assert!(url.starts_with("https://rule34video.com/get_file/"))
            }
            other => panic!("harus Url, dapat {other:?}"),
        }
        assert!(http.seen.lock().unwrap()[0].starts_with("https://rule34video.com/video/3065157/"));
    }

    #[test]
    fn metadata_premium_dan_aktif() {
        let p = oktz_plugin_api::find("r34vid").unwrap();
        assert!(p.meta.is_premium && p.meta.is_enabled);
    }
}
