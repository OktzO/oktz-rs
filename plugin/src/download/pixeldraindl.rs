//! Unduh file dari Pixeldrain.

use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use serde_json::Value;

use crate::common::host_dari;

/// Endpoint aggregator neoxr.
pub(crate) const ENDPOINT: &str = "https://api.neoxr.eu/api/pixeldrain";

/// Kartu pakai, delimiter markdown-nya backtick.
pub(crate) fn help(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.pixeldraindl.k56e24f3321",
        &[
            ("p0", &format!("{}", prefix)),
            ("p1", &format!("{}", prefix)),
        ],
    )
}

/// `!data?.status || !data?.data`.
pub(crate) const TIDAK_ADA: &str = "❌ *ɢᴀɢᴀʟ*\n\n> File tidak ditemukan atau link tidak valid";

/// `file.size` ditulis ulang mentah dari backend, bukan
/// angka hasil konversi ke MB.
pub(crate) fn terlalu_besar(size: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.pixeldraindl.kfc0e25ae43",
        &[("p0", &format!("{}", size))],
    )
}

/// URL http/https dengan host `pixeldrain.com` atau subdomainnya.
pub(crate) fn is_pixeldrain_url(url: &str) -> bool {
    if url.trim() != url {
        return false;
    }
    let Some(host) = host_dari(url) else {
        return false;
    };
    if host != "pixeldrain.com" && !host.ends_with(".pixeldrain.com") {
        return false;
    }
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    rest[authority_len..].starts_with('/')
}

/// Encode komponen query URL (spasi menjadi `%20`, bukan `+`).
pub(crate) fn encode_uri_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// URL aggregator lengkap.
pub(crate) fn api_url(url: &str, apikey: &str) -> String {
    format!(
        "{ENDPOINT}?url={}&apikey={}",
        encode_uri_component(url),
        apikey
    )
}

/// Nilai JSON untuk field URL/nama berkas; null/objek menjadi string kosong.
fn teks_nilai(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// Nilai `file.size` bila berupa teks.
pub(crate) fn size_text<'a>(file: Option<&'a Value>) -> Option<&'a str> {
    file.and_then(|f| f.get("size")).and_then(Value::as_str)
}

/// Konversi teks ukuran berisi angka + satuan KB/MB/GB ke MB.
pub(crate) fn size_in_mb(raw: &str) -> Option<f64> {
    let Some((value, unit)) = ukuran_dalam(raw) else {
        return raw.trim().trim_end_matches('.').parse::<f64>().ok();
    };
    Some(match unit {
        Unit::Gb => value * 1024.0,
        Unit::Mb => value,
        Unit::Kb => value / 1024.0,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Gb,
    Mb,
    Kb,
}

/// Kemunculan pertama `([\d.]+)\s*(MB|GB|KB)` — `None` kalau tidak cocok.
fn ukuran_dalam(raw: &str) -> Option<(f64, Unit)> {
    let b = raw.as_bytes();
    for i in 0..b.len() {
        if !raw.is_char_boundary(i) || !(b[i].is_ascii_digit() || b[i] == b'.') {
            continue;
        }
        // `\s*` — nol spasi pun boleh.
        let mut j = i;
        while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
            j += 1;
        }
        let mut k = j;
        while let Some(c) = raw[k..].chars().next() {
            if !c.is_whitespace() {
                break;
            }
            k += c.len_utf8();
        }
        let Some(unit) = unit_dari(&raw[k..]) else {
            continue;
        };
        let value = raw[i..j].trim_end_matches('.').parse::<f64>().ok()?;
        return Some((value, unit));
    }
    None
}

/// `MB|GB|KB` dengan flag `i`, lalu `.toUpperCase()` jadi kunci pencabutan.
fn unit_dari(raw: &str) -> Option<Unit> {
    let head = raw.get(..2)?;
    if head.eq_ignore_ascii_case("GB") {
        Some(Unit::Gb)
    } else if head.eq_ignore_ascii_case("MB") {
        Some(Unit::Mb)
    } else if head.eq_ignore_ascii_case("KB") {
        Some(Unit::Kb)
    } else {
        None
    }
}

/// Ambil JSON dari GET; error transport/status menjadi `null`.
fn ambil_json(ctx: &Ctx, url: &str) -> Value {
    match ctx.http.get(url) {
        Ok(res) => res.json().unwrap_or(Value::Null),
        Err(_) => Value::Null,
    }
}

fn respons_valid(data: &Value) -> bool {
    let status_ok = match data.get("status") {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        _ => false,
    };
    let data_ok = data.get("data").is_some_and(|v| !v.is_null());
    status_ok && data_ok
}

#[plugin(
    name = "pixeldraindl",
    alias = ["pddl", "pixeldrain", "pddownload"],
    category = "download",
    description = "Download file dari Pixeldrain",
    usage = ".pixeldraindl <url>",
    example = ".pixeldraindl https://pixeldrain.com/u/xxxxx",
    cooldown = 15,
    energi = 2,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn pixeldraindl(ctx: Ctx) -> Reply {
    // `m.args[0]`, bukan `m.text`.
    let url = ctx.args.first().map(|a| a.trim()).unwrap_or_default();

    if url.is_empty() || !is_pixeldrain_url(url) {
        return Reply::text(help(&ctx.prefix));
    }

    let data = ambil_json(&ctx, &api_url(url, &ctx.config().api_keys.neoxr));

    if !respons_valid(&data) {
        return Reply::text(TIDAK_ADA).with_reaction("❌");
    }

    let file = data.get("data");
    let size_teks = size_text(file).unwrap_or_default();
    let mb = size_in_mb(size_teks).unwrap_or(0.0);

    if mb > 0.0 && mb <= 100.0 {
        let url_file = file
            .and_then(|f| f.get("url"))
            .map(teks_nilai)
            .unwrap_or_default();
        let nama = file
            .and_then(|f| f.get("filename"))
            .map(teks_nilai)
            .unwrap_or_default();
        return Reply::document(MediaSource::url(url_file), nama).with_reaction("✅");
    }
    if mb > 100.0 {
        return Reply::text(terlalu_besar(size_teks)).with_reaction("✅");
    }

    Reply::None.with_reaction("✅")
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse, find};
    use std::sync::{Arc, Mutex};

    const SENDER: &str = "628111@s.whatsapp.net";

    #[derive(Debug)]
    struct Stub {
        body: Option<Value>,
        seen: Mutex<Vec<String>>,
    }

    impl Stub {
        fn json(v: Value) -> Arc<Stub> {
            Arc::new(Stub {
                body: Some(v),
                seen: Mutex::new(Vec::new()),
            })
        }
        /// `f()` mengembalikan `null` untuk status >= 400 dan error transport.
        fn null() -> Arc<Stub> {
            Arc::new(Stub {
                body: None,
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            let Some(v) = &self.body else {
                return Err(oktz_plugin_api::HttpError {
                    message: "transport".into(),
                });
            };
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(v.to_string().into_bytes()),
                    mimetype: Some("application/json".into()),
                },
                headers: vec![],
            })
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unimplemented!("cuma GET")
        }
    }

    fn run(http: Arc<Stub>, args: &[&str]) -> Reply {
        run_with_key(http, args, "")
    }

    fn run_with_key(http: Arc<Stub>, args: &[&str], key: &str) -> Reply {
        let mut ctx = Ctx {
            prefix: ".".into(),
            command: "pixeldraindl".into(),
            sender: SENDER.into(),
            chat: SENDER.into(),
            text: args.join(" "),
            args: args.iter().map(|a| (*a).to_string()).collect(),
            http,
            ..Default::default()
        };
        let mut config = ctx.config.as_ref().clone();
        config.api_keys.neoxr = key.to_string();
        ctx.config = Arc::new(config);
        (find("pixeldraindl").unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> Option<String> {
        r.without_mutations().text_body().map(str::to_string)
    }

    fn reaksi(r: &Reply) -> Option<&str> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji.as_str()),
            _ => None,
        }
    }

    fn ok_file(size: Value) -> Value {
        serde_json::json!({
            "status": true,
            "data": { "url": "https://cdn.example/f.zip", "filename": "berkas-contoh.zip", "size": size }
        })
    }

    #[test]
    fn plugin_registers_with_expected_metadata() {
        let p = find("pixeldraindl").unwrap();
        assert_eq!(p.meta.name, "pixeldraindl");
        assert_eq!(p.meta.alias, ["pddl", "pixeldrain", "pddownload"]);
        assert_eq!(p.meta.category, "download");
        assert_eq!(p.meta.description, "Download file dari Pixeldrain");
        assert_eq!(p.meta.usage, ".pixeldraindl <url>");
        assert_eq!(
            p.meta.example,
            ".pixeldraindl https://pixeldrain.com/u/xxxxx"
        );
        assert_eq!(p.meta.cooldown, 15);
        assert_eq!(p.meta.energi, 2);
        // tidak menyebut satu pun flag permission.
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_owner && !p.meta.is_premium);
        assert!(!p.meta.is_admin && !p.meta.is_bot_admin);
    }

    #[test]
    fn every_alias_resolves_to_this_plugin() {
        for a in ["pddl", "pixeldrain", "pddownload"] {
            assert_eq!(find(a).unwrap().meta.name, "pixeldraindl", "alias {a}");
        }
    }

    #[test]
    fn a_missing_or_foreign_url_shows_the_card_without_reacting() {
        for args in [
            vec![],
            vec!["halo"],
            vec!["https://pixeldrain.com"],
            vec!["https://pixeldrain.com.evil.example/u/x"],
            vec!["pixeldrain.com/u/x"],
        ] {
            let http = Stub::json(ok_file(serde_json::json!("5 MB")));
            let r = run(http.clone(), &args);
            assert_eq!(text_of(&r).as_deref(), Some(help(".").as_str()), "{args:?}");
            assert_eq!(reaksi(&r), None, "{args:?}");
            assert!(http.seen.lock().unwrap().is_empty(), "{args:?}");
        }
    }

    #[test]
    fn the_card_follows_the_prefix() {
        let ctx = Ctx {
            prefix: "!".into(),
            command: "pixeldraindl".into(),
            sender: SENDER.into(),
            chat: SENDER.into(),
            ..Default::default()
        };
        let r = (find("pixeldraindl").unwrap().handler)(ctx);
        assert_eq!(text_of(&r).as_deref(), Some(help("!").as_str()));
    }

    #[test]
    fn pixeldrain_url_uses_exact_host_validation() {
        for good in [
            "https://pixeldrain.com/u/x",
            "http://pixeldrain.com/u/x",
            "HTTPS://PIXELDRAIN.COM/u/x",
            "https://sub.pixeldrain.com/u/x",
            "https://a-b.pixeldrain.com/u/x",
        ] {
            assert!(is_pixeldrain_url(good), "harus lolos: {good}");
        }
        for bad in [
            "https://evilpixeldrain.com/u/x",
            "https://pixeldrain.com.evil.example/u/x",
            "https://pixeldrain.com",
            "pixeldrain.com/u/x",
            "ftp://pixeldrain.com/u/x",
            "",
        ] {
            assert!(!is_pixeldrain_url(bad), "harus ditolak: {bad}");
        }
    }

    #[test]
    fn the_first_argument_is_trimmed_before_the_guard() {
        // Spasi di tepi dibuang sebelum validasi URL.
        assert!(!is_pixeldrain_url("  https://pixeldrain.com/u/x  "));
        let r = run(
            Stub::json(ok_file(serde_json::json!("5 MB"))),
            &["  https://pixeldrain.com/u/x  "],
        );
        assert_eq!(reaksi(&r), Some("✅"));
        let isi = match r.without_mutations() {
            Reply::Reaction { reply, .. } => reply.as_ref(),
            lain => lain,
        };
        assert!(matches!(isi, Reply::Document { .. }), "{r:?}");
    }

    #[test]
    fn api_key_neoxr_dibaca_dari_runtime() {
        // Kunci API dibaca dari runtime.
        let http = Stub::json(ok_file(serde_json::json!("5 MB")));
        run_with_key(
            http.clone(),
            &["https://pixeldrain.com/u/x"],
            "KUNCI-RUNTIME",
        );
        assert_eq!(
            http.seen.lock().unwrap()[0],
            "https://api.neoxr.eu/api/pixeldrain\
             ?url=https%3A%2F%2Fpixeldrain.com%2Fu%2Fx&apikey=KUNCI-RUNTIME"
        );
    }

    #[test]
    fn the_query_uses_encode_uri_component_not_form_encoding() {
        assert_eq!(
            api_url("https://pixeldrain.com/u/a b?x=1", ""),
            "https://api.neoxr.eu/api/pixeldrain\
             ?url=https%3A%2F%2Fpixeldrain.com%2Fu%2Fa%20b%3Fx%3D1&apikey="
        );
        // `+` ikut ter-encode; spasi `%20`, bukan `+`.
        assert_eq!(encode_uri_component("a+b c"), "a%2Bb%20c");
        assert_eq!(encode_uri_component("a-b_c.d!~*'()"), "a-b_c.d!~*'()");
        assert_eq!(encode_uri_component("/:@"), "%2F%3A%40");
        assert_eq!(encode_uri_component("\u{1F600}"), "%F0%9F%98%80");
    }

    #[test]
    fn size_parser_reads_known_units() {
        let mb = |s: &str| size_in_mb(s).unwrap_or(0.0);
        assert_eq!(mb("5 MB"), 5.0);
        assert_eq!(mb("5MB"), 5.0);
        assert_eq!(mb("12 mb"), 12.0);
        assert_eq!(mb("abc 7 GB"), 7168.0);
        assert_eq!(mb("2048 KB"), 2.0);
        assert_eq!(mb("1024 KB"), 1.0);
        assert_eq!(mb("5  MB"), 5.0);
        assert_eq!(mb("5."), 5.0);
        assert_eq!(mb("5 MB extra GB"), 5.0);
        for tanpa in ["12345 bytes", "5 XB", "MB", "", "abc", "1.2.3 MB", ". MB"] {
            assert_eq!(size_in_mb(tanpa), None, "{tanpa:?}");
        }
    }

    #[test]
    fn a_non_text_size_is_ignored_as_unknown_size() {
        for nilai in [
            serde_json::json!(5),
            serde_json::json!(true),
            serde_json::json!([]),
            serde_json::json!({}),
            serde_json::json!("5 MB"),
            serde_json::json!(null),
        ] {
            let r = run(
                Stub::json(ok_file(nilai.clone())),
                &["https://pixeldrain.com/u/x"],
            );
            assert_ne!(
                text_of(&r).as_deref(),
                Some(crate::common::error_template_bawaan(".", "pixeldraindl").as_str()),
                "{nilai}"
            );
        }
    }

    #[test]
    fn a_file_of_at_most_100_mb_is_sent() {
        for size in ["5 MB", "100 MB", "0.09 GB", "1024 KB", "12 mb"] {
            let http = Stub::json(ok_file(serde_json::json!(size)));
            let r = run(http.clone(), &["https://pixeldrain.com/u/x"]);
            // Dokumen dari URL, nama
            // `file.filename`. `with_reaction` membungkusnya dalam `Reaction`.
            let isi = match r.without_mutations() {
                Reply::Reaction { reply, .. } => reply.as_ref(),
                lain => lain,
            };
            match isi {
                Reply::Document {
                    media, file_name, ..
                } => {
                    assert!(
                        matches!(media.as_ref(), Some(MediaSource::Url { .. })),
                        "size {size}"
                    );
                    assert_eq!(file_name, "berkas-contoh.zip", "size {size}");
                }
                lain => panic!("harus dokumen, dapat {lain:?} (size {size})"),
            }
            assert_eq!(reaksi(&r), Some("✅"), "size {size}");
            assert_eq!(http.seen.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn a_file_over_100_mb_answers_with_the_raw_size_string() {
        for size in ["100.4 MB", "101 MB", "2 GB", "200000 KB"] {
            let http = Stub::json(ok_file(serde_json::json!(size)));
            let r = run(http, &["https://pixeldrain.com/u/x"]);
            assert_eq!(
                text_of(&r).as_deref(),
                Some(terlalu_besar(size).as_str()),
                "size {size}"
            );
            assert!(
                text_of(&r).unwrap().contains(size),
                "ukuran mentah harus ikut tampil: {size}"
            );
            assert_eq!(reaksi(&r), Some("✅"), "size {size}");
        }
    }

    #[test]
    fn an_unparsable_size_sends_nothing_but_still_reacts() {
        // `sizeInMB == 0` tidak masuk cabang mana pun; `m.react("✅")` tetap
        // dipanggil dan `Reply` tidak boleh mengarang teks.
        for size in ["12345 bytes", "MB", "0 MB", ""] {
            let http = Stub::json(ok_file(serde_json::json!(size)));
            let r = run(http, &["https://pixeldrain.com/u/x"]);
            assert_eq!(text_of(&r), None, "size {size:?}");
            assert_eq!(reaksi(&r), Some("✅"), "size {size:?}");
        }
    }

    #[test]
    fn a_null_or_missing_envelope_answers_with_the_not_found_message() {
        // `f()` mengembalikan `null` untuk status >= 400 dan error transport,
        // jadi keduanya tidak boleh jatuh ke template error operator.
        for body in [
            Stub::null(),
            Stub::json(Value::Null),
            Stub::json(serde_json::json!({})),
            Stub::json(serde_json::json!({ "status": false, "data": { "url": "u" } })),
            Stub::json(serde_json::json!({ "status": true })),
            Stub::json(serde_json::json!({ "status": 0, "data": { "url": "u" } })),
            Stub::json(serde_json::json!({ "status": "" })),
        ] {
            let r = run(body, &["https://pixeldrain.com/u/x"]);
            assert_eq!(text_of(&r).as_deref(), Some(TIDAK_ADA));
            assert_eq!(reaksi(&r), Some("❌"));
        }
    }

    #[test]
    fn non_boolean_status_values_are_accepted() {
        for status in [
            serde_json::json!(true),
            serde_json::json!(1),
            serde_json::json!("true"),
        ] {
            let body = serde_json::json!({ "status": status, "data": { "url": "https://cdn/f", "size": "1 MB" } });
            let r = run(Stub::json(body.clone()), &["https://pixeldrain.com/u/x"]);
            let isi = match r.without_mutations() {
                Reply::Reaction { reply, .. } => reply.as_ref(),
                lain => lain,
            };
            match isi {
                Reply::Document { media, .. } => {
                    assert!(
                        matches!(media.as_ref(), Some(MediaSource::Url { .. })),
                        "{status}"
                    );
                }
                lain => panic!("harus dokumen, dapat {lain:?} ({status})"),
            }
            assert_eq!(reaksi(&r), Some("✅"), "{status}");
        }
    }

    #[test]
    fn the_plugin_only_reads_and_never_mutates() {
        let r = run(
            Stub::json(ok_file(serde_json::json!("5 MB"))),
            &["https://pixeldrain.com/u/x"],
        );
        assert!(r.mutations().is_empty());
    }

    #[test]
    #[ignore = "uji jaringan Pixeldrain; set OKTZ_TEST_PIXELDRAIN_URL dan APIKEY_NEOXR bila perlu"]
    fn live_pixeldraindl_mengambil_dokumen() {
        use crate::download::live_test::{assert_media, env_required, live_ctx};

        let url = env_required("OKTZ_TEST_PIXELDRAIN_URL");
        let (http, ctx) = live_ctx("pixeldraindl", &url, vec![url.clone()]);
        let reply = (oktz_plugin_api::find("pixeldraindl").unwrap().handler)(ctx);
        assert_media(&reply, &["document"], &http);
    }
}
