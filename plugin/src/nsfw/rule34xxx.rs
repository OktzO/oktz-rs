//! Pencarian gambar rule34.xxx (image board) via DAPI JSON.
//!
//! Butuh kredensial dari https://rule34.xxx/index.php?page=account&s=options:
//! env `RULE34_USER_ID` + `RULE34_API_KEY`, atau config `apiKeys.rule34UserId/rule34ApiKey`.

use oktz_plugin_api::registry::{CardList, CardRow, CardSection, InteractiveButton};
use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};

use super::safety::{aman, terlarang, url_media_diizinkan};

const API: &str = "https://api.rule34.xxx/index.php";
const BATAS_HASIL: usize = 10;
const BATAS_PARSE: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Post {
    pub id: i64,
    pub file_url: String,
    pub tags: String,
    pub owner: String,
    pub score: i64,
}

pub(crate) fn normalisasi_query(input: &str) -> Result<String, String> {
    let mentah = input.trim();
    if mentah.is_empty() {
        return Err("kosong".into());
    }
    let mut tag: Vec<String> = Vec::new();
    let tokens: Vec<&str> = mentah.split_whitespace().collect();
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i].trim().trim_matches(',');
        i += 1;
        if t.is_empty() {
            continue;
        }
        let (kunci, mut nilai) = t
            .split_once('=')
            .or_else(|| t.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
            .unwrap_or_else(|| (String::new(), t.to_string()));

        let kunci_norm = match kunci.as_str() {
            "" | "tag" | "tags" | "q" | "query" => "",
            "artis" | "artist" => "artist",
            "karakter" | "character" | "char" => "character",
            "id" => "id",
            _ if !kunci.is_empty()
                && kunci.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') =>
            {
                // unknown key-like prefix: treat as key if it looks intentional, else as value
                &kunci
            }
            _ => {
                nilai = t.to_string();
                ""
            }
        };

        // For known key prefixes, absorb following tokens that don't look like a new key prefix.
        if !kunci_norm.is_empty()
            || kunci.as_str() == "tag"
            || kunci.as_str() == "tags"
            || kunci.as_str() == "q"
            || kunci.as_str() == "query"
        {
            while i < tokens.len() {
                let next = tokens[i].trim().trim_matches(',');
                let is_key = next
                    .split_once('=')
                    .or_else(|| next.split_once(':'))
                    .map(|(k, _)| {
                        let k = k.trim().to_ascii_lowercase();
                        matches!(
                            k.as_str(),
                            "tag"
                                | "tags"
                                | "q"
                                | "query"
                                | "artis"
                                | "artist"
                                | "karakter"
                                | "character"
                                | "char"
                                | "id"
                        )
                    })
                    .unwrap_or(false);
                if is_key {
                    break;
                }
                if !nilai.is_empty() {
                    nilai.push(' ');
                }
                nilai.push_str(next);
                i += 1;
            }
        }

        let nilai = nilai.replace([' ', '/', '\\', '|'], "_");
        let nilai = nilai.trim_matches('_').to_ascii_lowercase();
        if nilai.is_empty() {
            continue;
        }

        if kunci_norm == "id" {
            return Err(format!("id:{nilai}"));
        }

        let hasil = match kunci_norm {
            "" => nilai.to_string(),
            "artist" => format!("artist:{nilai}"),
            "character" => format!("character:{nilai}"),
            other => format!("{other}:{nilai}"),
        };
        if !hasil.is_empty() {
            tag.push(hasil);
        }
    }
    tag.sort();
    tag.dedup();
    if tag.is_empty() {
        return Err("kosong".into());
    }
    if let Some(k) = terlarang(&tag.join(" ")) {
        return Err(format!("query ditolak oleh filter keamanan (`{k}`)"));
    }
    Ok(tag.join(" "))
}

pub(crate) fn url_cari(user_id: &str, api_key: &str, tags: &str, limit: usize) -> String {
    let mut q = crate::common::i18n_tr_fill(
        "plugins.r34search.k2e84f45cce",
        &[
            ("p0", &format!("{}", API)),
            ("p1", &format!("{}", limit)),
            ("p2", &format!("{}", encode_query(tags))),
        ],
    );
    q.push_str("&user_id=");
    q.push_str(&encode_query(user_id));
    q.push_str("&api_key=");
    q.push_str(&encode_query(api_key));
    q
}

pub(crate) fn url_id(user_id: &str, api_key: &str, id: i64) -> String {
    let mut q = format!("{API}?page=dapi&s=post&q=index&json=1&id={id}");
    q.push_str("&user_id=");
    q.push_str(&encode_query(user_id));
    q.push_str("&api_key=");
    q.push_str(&encode_query(api_key));
    q
}

fn encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b':' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub(crate) fn parse_posts(body: &str) -> Result<Vec<Post>, String> {
    let body = body.trim();
    if body.is_empty() {
        return Ok(Vec::new());
    }
    if body.starts_with("Missing authentication") || body.contains("Missing authentication") {
        return Err("RULE34_USER_ID/RULE34_API_KEY tidak valid atau belum diisi".into());
    }
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| crate::common::i18n_tr("plugins.r34search.k9a5e783200"))?;
    let arr = match v {
        serde_json::Value::Array(a) => a,
        serde_json::Value::Object(mut o) => match o.remove("post") {
            Some(serde_json::Value::Array(a)) => a,
            _ => return Ok(Vec::new()),
        },
        _ => return Ok(Vec::new()),
    };
    let mut out = Vec::new();
    for it in arr.into_iter().take(BATAS_PARSE) {
        let Some(obj) = it.as_object() else {
            continue;
        };
        let id = obj.get("id").and_then(json_i64).unwrap_or(0);
        let file_url = obj
            .get("file_url")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .trim()
            .to_string();
        if id <= 0 || !url_media_diizinkan(&file_url, &["rule34.xxx", "rule34.paheal.net"]) {
            continue;
        }
        let tags = obj
            .get("tags")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if !aman(&tags) {
            continue;
        }
        out.push(Post {
            id,
            file_url,
            tags,
            owner: obj
                .get("owner")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            score: obj.get("score").and_then(json_i64).unwrap_or(0),
        });
    }
    Ok(out)
}

fn json_i64(v: &serde_json::Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_u64().and_then(|n| i64::try_from(n).ok()))
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

pub(crate) fn pilih_caption(p: &Post) -> String {
    let mut info = crate::common::i18n_tr_fill(
        "plugins.r34search.kfda909419a",
        &[("p0", &format!("{}", p.id))],
    );
    if !p.owner.is_empty() {
        info.push_str(&format!("\n👤 {}", p.owner));
    }
    info.push_str(&format!("\n⭐ {}", p.score));
    let tag_ringkas = ringkas(&p.tags, 120).replace('_', " ");
    if !tag_ringkas.is_empty() {
        info.push_str(&format!("\n🏷 {}", tag_ringkas));
    }
    info
}

fn ringkas(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push_str("...");
        out
    }
}

fn kredensial(ctx: &Ctx) -> Result<(String, String), String> {
    let cfg = ctx.config();
    let user_id = cfg.api_keys.rule34_user_id.trim().to_string();
    let api_key = cfg.api_keys.rule34_api_key.trim().to_string();
    if user_id.is_empty() || api_key.is_empty() {
        return Err(
            "RULE34_USER_ID/RULE34_API_KEY belum diisi. Ambil dari https://rule34.xxx/index.php?page=account&s=options lalu isi env/config apiKeys.rule34UserId/rule34ApiKey."
                .into(),
        );
    }
    Ok((user_id, api_key))
}

fn redaksi(teks: &str) -> String {
    teks.split('&')
        .map(|bagian| match bagian.split_once('=') {
            Some((k, _)) if k.ends_with("api_key") || k.ends_with("user_id") => {
                format!("{k}=***")
            }
            _ => bagian.to_string(),
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn galat(ctx: &Ctx, detail: &str) -> Reply {
    let detail = redaksi(detail);
    tracing::warn!(command = %ctx.command, err = %detail, "rule34.xxx gagal");
    let ringkas_err: String = detail
        .replace(['\n', '\r'], " ")
        .chars()
        .take(200)
        .collect();
    Reply::text(format!(
        "{}\n\n> `{}`",
        crate::common::error_template(ctx),
        ringkas_err
    ))
    .with_reaction("❌")
}

fn ambil(ctx: &Ctx, url: &str) -> Result<String, String> {
    let res = ctx.http.get(url).map_err(|e| {
        ctx.tr_fill(
            "plugins.r34search.k92b3b56847",
            &[("p0", &format!("{:?}", e))],
        )
    })?;
    if res.status != 200 {
        return Err(format!("HTTP {}", res.status));
    }
    std::str::from_utf8(res.body.bytes())
        .map(str::to_owned)
        .map_err(|_| "body bukan UTF-8".into())
}

fn kirim_post(ctx: &Ctx, id: i64) -> Reply {
    let (user_id, api_key) = match kredensial(ctx) {
        Ok(v) => v,
        Err(e) => return galat(ctx, &e),
    };
    let body = match ambil(ctx, &url_id(&user_id, &api_key, id)) {
        Ok(b) => b,
        Err(e) => return galat(ctx, &e),
    };
    let posts = match parse_posts(&body) {
        Ok(p) => p,
        Err(e) => return galat(ctx, &e),
    };
    let Some(p) = posts.into_iter().find(|p| p.id == id) else {
        return Reply::text(ctx.tr_fill(
            "plugins.r34search.k9eab56c04d",
            &[("p0", &format!("{}", id))],
        ))
        .with_reaction("❌");
    };
    let url = p.file_url.clone();
    let caption = pilih_caption(&p);
    let lower = url.to_ascii_lowercase();
    if lower.ends_with(".gif") {
        Reply::video_gif(MediaSource::url(url), caption).with_reaction("✅")
    } else if lower.ends_with(".mp4") || lower.ends_with(".webm") {
        Reply::video(MediaSource::url(url), caption).with_reaction("✅")
    } else {
        Reply::image(MediaSource::url(url), caption).with_reaction("✅")
    }
}

fn cari(ctx: &Ctx, query: &str) -> Reply {
    let (user_id, api_key) = match kredensial(ctx) {
        Ok(v) => v,
        Err(e) => return galat(ctx, &e),
    };
    let tags = match normalisasi_query(query) {
        Ok(t) => t,
        Err(e) if e.starts_with("id:") => {
            let id = e.trim_start_matches("id:").parse::<i64>().unwrap_or(0);
            return if id > 0 {
                kirim_post(ctx, id)
            } else {
                galat(ctx, "ID tidak valid")
            };
        }
        Err(e) => {
            return Reply::text(
                ctx.tr_fill("plugins.r34search.k1a8938dfab", &[("p0", &e.to_string())]),
            )
            .with_reaction("❌");
        }
    };
    let body = match ambil(ctx, &url_cari(&user_id, &api_key, &tags, BATAS_HASIL)) {
        Ok(b) => b,
        Err(e) => return galat(ctx, &e),
    };
    let posts = match parse_posts(&body) {
        Ok(p) => p,
        Err(e) => return galat(ctx, &e),
    };
    if posts.is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.r34search.kb6e8ebe879",
            &[("p0", &tags.to_string())],
        ))
        .with_reaction("❌");
    }
    let mut rows = Vec::new();
    for p in posts.iter().take(BATAS_HASIL) {
        let judul = format!("#{}  ⭐{}", p.id, p.score);
        let desk = ringkas(&p.tags, 72).replace('_', " ");
        let desk = if desk.is_empty() {
            crate::common::i18n_tr("plugins.r34search.kb0d80991fb")
        } else {
            desk
        };
        rows.push(CardRow::new(judul, format!(".r34show {}", p.id)).description(desk));
    }
    let section = CardSection::new(ctx.tr_fill(
        "plugins.r34search.k73dcf9451f",
        &[("p0", &tags.to_string())],
    ))
    .rows(rows);
    let list = CardList::new("🔞 Rule34 Search", [section]).icon("DEFAULT");
    Reply::interactive(ctx.tr_fill(
        "plugins.r34search.k79d4e9ae06",
        &[
            ("p0", &format!("{}", posts.len().min(BATAS_HASIL))),
            ("p1", &tags.to_string()),
        ],
    ))
    .with_footer("rule34.xxx • pilih untuk kirim gambar")
    .with_button_card(InteractiveButton::select(&list))
    .with_reaction("✅")
}

#[plugin(
    name = "r34search",
    alias = ["rule34search", "r34"],
    commands = ["r34search", "r34show"],
    category = "nsfw",
    description = "Cari gambar rule34.xxx (tag/artist/character/id)",
    usage = ".r34search <tag|artist:nama|character:nama|id:123>",
    example = ".r34search artist:sakimichan",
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
pub fn r34search(ctx: Ctx) -> Reply {
    let arg = ctx.args.join(" ").trim().to_string();
    if ctx.command.as_str() == "r34show" {
        let id = arg
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        if id <= 0 {
            return Reply::text(ctx.tr_fill(
                "plugins.r34search.ka6d34430f7",
                &[("p0", &ctx.prefix.to_string())],
            ))
            .with_reaction("❌");
        }
        return kirim_post(&ctx, id);
    }
    if arg.is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.r34search.kd44e5e112c",
            &[
                ("p0", &ctx.prefix.to_string()),
                ("p1", &ctx.prefix.to_string()),
                ("p2", &ctx.prefix.to_string()),
                ("p3", &ctx.prefix.to_string()),
                ("p4", &ctx.prefix.to_string()),
            ],
        ));
    }
    if let Some(id) = arg.strip_prefix("id:").or_else(|| arg.strip_prefix("id=")) {
        let id = id.trim().parse::<i64>().unwrap_or(0);
        if id > 0 {
            return kirim_post(&ctx, id);
        }
    }
    cari(&ctx, &arg)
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
            unreachable!()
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

    fn ctx(http: Arc<Stub>, cmd: &str, arg: &str) -> Ctx {
        let mut c = Ctx {
            prefix: ".".into(),
            command: cmd.into(),
            sender: "6281@s.whatsapp.net".into(),
            chat: "6281@s.whatsapp.net".into(),
            http,
            config: Arc::new(oktz_plugin_api::config::Runtime {
                api_keys: oktz_plugin_api::config::ApiKeys {
                    rule34_user_id: "123".into(),
                    rule34_api_key: "abc".into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..Default::default()
        };
        if !arg.is_empty() {
            c.args = arg.split_whitespace().map(|s| s.to_string()).collect();
            c.text = arg.into();
        }
        c
    }

    #[test]
    fn normalisasi_query_mendukung_prefix() {
        assert_eq!(normalisasi_query("tag=Azur Lane").unwrap(), "azur_lane");
        assert_eq!(
            normalisasi_query("artist:Sakimichan").unwrap(),
            "artist:sakimichan"
        );
        assert_eq!(
            normalisasi_query("karakter:Asuka Langley").unwrap(),
            "character:asuka_langley"
        );
    }

    #[test]
    fn normalisasi_query_tolak_terlarang() {
        assert!(normalisasi_query("tag=loli").is_err());
    }

    #[test]
    fn parse_posts_aman_dan_filter_terlarang() {
        let body = r#"[
          {"id":1,"file_url":"https://img.rule34.xxx/a.jpg","tags":"azur_lane safe","owner":"u","score":10},
          {"id":2,"file_url":"https://img.rule34.xxx/b.jpg","tags":"loli bad","owner":"u","score":1}
        ]"#;
        let posts = parse_posts(body).unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].id, 1);
    }

    #[test]
    fn parse_posts_hanya_https_dari_host_resmi() {
        let body = r#"{"post":[
          {"id":1,"file_url":"https://img.rule34.xxx/a.jpg","tags":"azur_lane","owner":"u","score":1},
          {"id":2,"file_url":"http://img.rule34.xxx/b.jpg","tags":"azur_lane","owner":"u","score":1},
          {"id":3,"file_url":"https://evil.com/c.jpg","tags":"azur_lane","owner":"u","score":1}
        ]}"#;
        let posts = parse_posts(body).unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].id, 1);
    }

    #[test]
    fn redaksi_menyembunyikan_kredensial_di_error() {
        let teks = "gagal https://api.rule34.xxx/?tags=x&user_id=123&api_key=rahasia";
        let hasil = redaksi(teks);
        assert!(!hasil.contains("rahasia"), "{hasil}");
        assert!(!hasil.contains("123"), "{hasil}");
        assert!(hasil.contains("user_id=***"), "{hasil}");
    }

    #[test]
    fn tag_panjang_dipotong_sebelum_diganti() {
        let p = Post {
            id: 1,
            file_url: "https://img.rule34.xxx/a.jpg".into(),
            tags: format!("{}_ekor", "a".repeat(10_000)),
            owner: String::new(),
            score: 0,
        };
        let caption = pilih_caption(&p);
        assert!(
            caption.len() < 500,
            "caption tidak dipotong: {}",
            caption.len()
        );
    }

    #[test]
    fn cari_menghasilkan_list_interaktif() {
        let body = r#"[
          {"id":11,"file_url":"https://img.rule34.xxx/a.jpg","tags":"azur_lane","owner":"u","score":5},
          {"id":12,"file_url":"https://img.rule34.xxx/b.png","tags":"azur_lane enterprise","owner":"u2","score":7}
        ]"#;
        let http = Arc::new(Stub::new(200, body));
        let r = (oktz_plugin_api::find("r34search").unwrap().handler)(ctx(
            http.clone(),
            "r34search",
            "tag:azur_lane",
        ));
        let mut cur = r.without_mutations();
        while let Reply::Reaction { reply, .. } = cur {
            cur = reply;
        }
        match cur {
            Reply::Interactive { kartu } => {
                assert_eq!(kartu.buttons.len(), 1);
                assert_eq!(kartu.buttons[0].name, "single_select");
            }
            other => panic!("harus interactive, dapat {other:?}"),
        }
        let url = &http.seen.lock().unwrap()[0];
        assert!(url.contains("api.rule34.xxx"));
        assert!(url.contains("user_id=123"));
        assert!(url.contains("api_key=abc"));
        assert!(url.contains("tags=azur_lane"));
    }

    #[test]
    fn r34show_kirim_gambar() {
        let body = r#"[{"id":99,"file_url":"https://img.rule34.xxx/x.jpg","tags":"azur_lane","owner":"u","score":1}]"#;
        let http = Arc::new(Stub::new(200, body));
        let r = (oktz_plugin_api::find("r34search").unwrap().handler)(ctx(http, "r34show", "99"));
        let mut cur = r.without_mutations();
        while let Reply::Reaction { reply, .. } = cur {
            cur = reply;
        }
        match cur.media_source().unwrap() {
            MediaSource::Url { url, .. } => assert!(url.contains("x.jpg")),
            other => panic!("harus Url, dapat {other:?}"),
        }
    }

    #[test]
    fn auth_kosong_memberi_petunjuk() {
        let http = Arc::new(Stub::new(200, "[]"));
        let mut c = ctx(http, "r34search", "azur_lane");
        c.config = Arc::new(oktz_plugin_api::config::Runtime::default());
        let r = (oktz_plugin_api::find("r34search").unwrap().handler)(c);
        let t = r
            .without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string();
        assert!(t.contains("RULE34_USER_ID"));
    }
}
