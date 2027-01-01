//! Gambar NSFW tanpa API key dari NekoBot dan waifu.best.
//!
//! Dua plugin bergrup: `nsfwnekobot` dan `nsfwbest`.
//! Tipe command dipetakan ke parameter API di tabel; handler memilih URL
//! acak dari respons, lalu mengirim `MediaSource::url` — byte gambar tidak
//! pernah masuk RAM bot.

use oktz_plugin_api::{Ctx, HttpGet, MediaSource, Reply, plugin};

use super::safety::url_media_diizinkan;

const CAPTION: &str = "huuuu cabulllll";

/// `(command, tipe API NekoBot)`.
const NEKO: &[(&str, &str)] = &[
    ("ass", "ass"),
    ("hentai", "hentai"),
    ("pussy", "pussy"),
    ("tentacles", "tentacle"),
    ("thighs", "thigh"),
    ("hneko", "hneko"),
    ("gifs", "pgif"),
    ("anal", "hanal"),
    ("boobs", "hboobs"),
    ("gonewild", "gonewild"),
    ("hanal", "hanal"),
    ("hass", "hass"),
    ("hboobs", "hboobs"),
    ("hthigh", "hthigh"),
    ("hkitsune", "hkitsune"),
    ("hmidriff", "hmidriff"),
    ("yaoi", "yaoi"),
];

/// `(command, tag waifu.best)`.
const WAIFU: &[(&str, &str)] = &[("ero", "ero"), ("milf", "milf"), ("blowjob", "oral")];

pub(crate) fn ambil_neko(http: &dyn HttpGet, tipe: &str) -> Result<(String, bool), String> {
    let url = format!("https://nekobot.xyz/api/image?type={tipe}");
    let res = http.get(&url).map_err(|e| format!("{e:?}"))?;
    if res.status != 200 {
        return Err(format!("NekoBot HTTP {}", res.status));
    }
    let json = res.json().ok_or("NekoBot JSON tidak terbaca")?;
    let success = json
        .get("success")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let message = json
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if !success || !url_media_diizinkan(message, &["nekobot.xyz"]) {
        return Err(format!("NekoBot balasan aneh: {message}"));
    }
    Ok((
        message.to_string(),
        message.to_ascii_lowercase().ends_with(".gif"),
    ))
}

pub(crate) fn ambil_waifu(http: &dyn HttpGet, tag: &str) -> Result<(String, bool), String> {
    let url = format!("https://api.waifu.best/images?IsNsfw=True&IncludedTags={tag}&PageSize=50");
    let res = http.get(&url).map_err(|e| format!("{e:?}"))?;
    if res.status != 200 {
        return Err(format!("waifu.best HTTP {}", res.status));
    }
    let json = res.json().ok_or("waifu.best JSON tidak terbaca")?;
    let items = json
        .get("items")
        .and_then(|v| v.as_array())
        .ok_or("waifu.best tanpa items")?;
    let urls: Vec<&str> = items
        .iter()
        .filter(|it| it.get("isNsfw").and_then(|v| v.as_bool()).unwrap_or(false))
        .filter_map(|it| it.get("url").and_then(|v| v.as_str()))
        .filter(|u| url_media_diizinkan(u, &["waifu.best"]))
        .collect();
    if urls.is_empty() {
        return Err("waifu.best tanpa gambar NSFW".to_string());
    }
    let i = rand::RngExt::random_range(&mut rand::rng(), 0..urls.len());
    let url = urls[i];
    let anim = items
        .iter()
        .find(|it| it.get("url").and_then(|v| v.as_str()) == Some(url))
        .and_then(|it| it.get("isAnimated").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    Ok((
        url.to_string(),
        anim || url.to_ascii_lowercase().ends_with(".gif"),
    ))
}

fn balas(ctx: &Ctx, hasil: Result<(String, bool), String>) -> Reply {
    match hasil {
        Ok((url, gif)) if gif => {
            Reply::video_gif(MediaSource::url(url), CAPTION).with_reaction("✅")
        }
        Ok((url, _)) => Reply::image(MediaSource::url(url), CAPTION).with_reaction("✅"),
        Err(e) => {
            tracing::warn!(command = %ctx.command, err = %e, "nsfw online gagal");
            Reply::text(format!(
                "{}\n\n> `{}`",
                crate::common::error_template(ctx),
                ringkas_err(&e)
            ))
            .with_reaction("❌")
        }
    }
}

fn ringkas_err(e: &str) -> String {
    let s = e.replace(['\n', '\r'], " ");
    let s = s.trim();
    const MAX: usize = 180;
    if s.chars().count() <= MAX {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(MAX).collect();
        out.push_str("...");
        out
    }
}

macro_rules! plugin_gambar {
    ($fungsi:ident, $nama:literal, $desc:literal, $usage:literal, $commands:expr, $ambil:expr) => {
        #[plugin(
                                                                            name = $nama,
                                                                            commands = $commands,
                                                                            alias = [],
                                                                            category = "nsfw",
                                                                            description = $desc,
                                                                            usage = $usage,
                                                                            example = "",
                                                                            cooldown = 5,
                                                                            energi = 2,
                                                                            is_enabled = true,
                                                                            is_owner = false,
                                                                            is_premium = true,
                                                                            is_group = false,
                                                                            is_private = false,
                                                                            is_admin = false,
                                                                            is_bot_admin = false
                                                                        )]
        pub fn $fungsi(ctx: Ctx) -> Reply {
            balas(&ctx, ($ambil)(&*ctx.http, &ctx.command))
        }
    };
}

plugin_gambar!(
    nsfwnekobot,
    "nsfwnekobot",
    "Gambar NSFW acak (NekoBot)",
    ".ass|.hentai|.pussy|.tentacles|.thighs|.hneko|.gifs|.anal|.boobs|.gonewild|.hanal|.hass|.hboobs|.hthigh|.hkitsune|.hmidriff|.yaoi",
    [
        "ass",
        "hentai",
        "pussy",
        "tentacles",
        "thighs",
        "hneko",
        "gifs",
        "anal",
        "boobs",
        "gonewild",
        "hanal",
        "hass",
        "hboobs",
        "hthigh",
        "hkitsune",
        "hmidriff",
        "yaoi"
    ],
    |http, command| {
        let tipe = NEKO
            .iter()
            .find(|(c, _)| *c == command)
            .map(|(_, t)| *t)
            .unwrap_or(command);
        ambil_neko(http, tipe)
    }
);

plugin_gambar!(
    nsfwbest,
    "nsfwbest",
    "Gambar NSFW anime (waifu.best)",
    ".ero|.milf|.blowjob",
    ["ero", "milf", "blowjob"],
    |http, command| {
        let tag = WAIFU
            .iter()
            .find(|(c, _)| *c == command)
            .map(|(_, t)| *t)
            .unwrap_or(command);
        ambil_waifu(http, tag)
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpResponse};
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Stub {
        status: u16,
        isi: String,
        seen: Mutex<Vec<String>>,
    }

    impl Stub {
        fn new(status: u16, isi: &str) -> Self {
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

    fn ctx(http: Arc<Stub>, command: &str) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: command.into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            http,
            ..Default::default()
        }
    }

    fn media_url(r: &Reply) -> String {
        let mut cur = r.without_mutations();
        while let Reply::Reaction { reply, .. } = cur {
            cur = reply;
        }
        match cur.media_source().unwrap() {
            MediaSource::Url { url, .. } => url.clone(),
            other => panic!("harus Url, dapat {other:?}"),
        }
    }

    #[test]
    fn command_memilih_tipe_yang_benar() {
        for (command, tipe) in [
            ("ass", "ass"),
            ("tentacles", "tentacle"),
            ("thighs", "thigh"),
            ("hneko", "hneko"),
            ("gifs", "pgif"),
            ("hentai", "hentai"),
            ("pussy", "pussy"),
        ] {
            let http = Arc::new(Stub::new(
                200,
                r#"{"success":true,"message":"https://cdn.nekobot.xyz/a.jpg"}"#,
            ));
            let r = (oktz_plugin_api::find(command).unwrap().handler)(ctx(http.clone(), command));
            assert_eq!(media_url(&r), "https://cdn.nekobot.xyz/a.jpg");
            assert_eq!(
                http.seen.lock().unwrap()[0],
                format!("https://nekobot.xyz/api/image?type={tipe}")
            );
        }
    }

    #[test]
    fn url_media_dari_api_harus_host_resmi() {
        let http = Arc::new(Stub::new(
            200,
            r#"{"success":true,"message":"https://evil.com/a.jpg"}"#,
        ));
        assert!(ambil_neko(&*http, "hentai").is_err());

        let body = r#"{"items":[
            {"url":"http://evil.com/a.jpg","isNsfw":true,"isAnimated":false},
            {"url":"https://cdn.waifu.best/ok.jpg","isNsfw":true,"isAnimated":false}]}"#;
        let http = Arc::new(Stub::new(200, body));
        assert_eq!(
            ambil_waifu(&*http, "ero").unwrap().0,
            "https://cdn.waifu.best/ok.jpg"
        );
    }

    #[test]
    fn gif_dikenali_dari_ekstensi() {
        let http = Arc::new(Stub::new(
            200,
            r#"{"success":true,"message":"https://cdn.nekobot.xyz/a.gif"}"#,
        ));
        let r = (oktz_plugin_api::find("pussy").unwrap().handler)(ctx(http, "pussy"));
        assert!(matches!(
            r.without_mutations().tanpa_reaksi(),
            Reply::Video {
                gif_playback: true,
                ..
            }
        ));
    }

    #[test]
    fn gagal_balas_error_template() {
        let http = Arc::new(Stub::new(500, "{}"));
        let r = (oktz_plugin_api::find("ass").unwrap().handler)(ctx(http, "ass"));
        assert!(
            !r.without_mutations()
                .text_body()
                .unwrap_or_default()
                .is_empty()
        );
    }

    #[test]
    fn waifu_pilih_anggota_acak_dari_items() {
        let body = r#"{"items":[
            {"url":"https://cdn.waifu.best/1.jpeg","isNsfw":true,"isAnimated":false},
            {"url":"https://cdn.waifu.best/2.gif","isNsfw":true,"isAnimated":true},
            {"url":"https://cdn.waifu.best/3.jpeg","isNsfw":false,"isAnimated":false}]}"#;
        let mut terlihat = std::collections::BTreeSet::new();
        for _ in 0..40 {
            let http = Arc::new(Stub::new(200, body));
            let r = (oktz_plugin_api::find("ero").unwrap().handler)(ctx(http, "ero"));
            terlihat.insert(media_url(&r));
        }
        assert!(
            terlihat
                .iter()
                .all(|u| u != "https://cdn.waifu.best/3.jpeg"),
            "item non-NSFW harus dibuang"
        );
        assert!(
            terlihat.len() >= 2,
            "harus lebih dari satu item setelah 40 kali"
        );
    }

    #[test]
    fn waifu_animated_dikirim_sebagai_gif() {
        let body =
            r#"{"items":[{"url":"https://cdn.waifu.best/2.png","isNsfw":true,"isAnimated":true}]}"#;
        let http = Arc::new(Stub::new(200, body));
        let r = (oktz_plugin_api::find("blowjob").unwrap().handler)(ctx(http, "blowjob"));
        assert!(matches!(
            r.without_mutations().tanpa_reaksi(),
            Reply::Video {
                gif_playback: true,
                ..
            }
        ));
    }

    #[test]
    fn semua_command_gambar_premium_dan_aktif() {
        for c in [
            "ass",
            "hentai",
            "pussy",
            "tentacles",
            "thighs",
            "hneko",
            "gifs",
            "ero",
            "milf",
            "blowjob",
        ] {
            let p = oktz_plugin_api::find(c).unwrap();
            assert!(p.meta.is_premium, "{c} harus premium");
            assert!(p.meta.is_enabled, "{c} harus aktif");
        }
    }
}
