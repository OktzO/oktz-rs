//! Stalk akun NPM lewat Firefly atau Nexray.
//!
//! terakhir yang ikut adalah `☢`. `Reply::Reaction` hanya bisa membawa satu emoji.

use oktz_plugin_api::{Ctx, MediaSource, Reply, plugin};
use serde_json::Value;

use crate::tools::phisingataubukan::encode_uri_component;

/// `NEXRAY_BASES[0]` — hanya basis pertama yang dipakai `fetchNpmProfile`.
pub(crate) const NEXRAY: &str = "https://api.nexray.eu.cc";
pub(crate) const FIREFLY: &str = "https://firefly.maiku.my.id";

pub(crate) fn help(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.npmstalk.k2446ed8453",
        &[("p0", &format!("{}", prefix))],
    )
}

/// Ringkas angka dengan akhiran K/M/B dan satu angka desimal.
pub(crate) fn short_num(value: &Value) -> String {
    let n = parse_angka(value);
    if !n.is_finite() {
        return "0".to_string();
    }
    if n < 1_000.0 {
        return n.to_string();
    }
    const UNITS: [(&str, f64); 4] = [("T", 1e12), ("B", 1e9), ("M", 1e6), ("K", 1e3)];
    let mut idx = if n >= 1e12 {
        0
    } else if n >= 1e9 {
        1
    } else if n >= 1e6 {
        2
    } else {
        3
    };
    if format!("{:.1}", n / UNITS[idx].1) == "1000.0" && idx > 0 {
        idx -= 1;
    }
    trim_b(n / UNITS[idx].1) + UNITS[idx].0
}

/// Format satu angka desimal lalu buang `.0` bila bilangan bulat.
fn trim_b(n: f64) -> String {
    let s = format!("{n:.1}");
    s.trim_end_matches(".0").to_string()
}

fn parse_angka(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => s.trim().parse::<f64>().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

pub(crate) fn or_dash(v: &Value) -> String {
    let s = teks_json(v);
    if s.is_empty() { "-".to_string() } else { s }
}

pub(crate) fn teks_json(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(_) => v.to_string(),
        other => other.to_string(),
    }
}

/// Bentuk ternormalisasi dari `fetchNpmProfile`.
#[derive(Debug, Clone)]
pub(crate) struct Profil {
    pub username: String,
    pub name: String,
    pub email: String,
    pub description: String,
    pub profile: String,
    pub avatar: Value,
    pub packages: Vec<Value>,
}

/// Firefly. Field `description` berisi nama paket (`d.name`).
pub(crate) fn dari_firefly(d: &Value) -> Profil {
    Profil {
        username: teks_json(&d["username"]),
        name: teks_json(&d["name"]),
        email: teks_json(&d["email"]),
        description: teks_json(&d["name"]),
        profile: teks_json(&d["profile"]),
        avatar: d["avatar"].clone(),
        packages: d
            .get("packages")
            .filter(|v| crate::stalker::bernilai_ref(v))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
    }
}

/// Nexray. `avatar` selalu kosong di sini,
/// jadi caption dikirim tanpa gambar.
pub(crate) fn dari_nexray(r: &Value) -> Profil {
    let nama = teks_json(&r["name"]);
    Profil {
        username: nama.clone(),
        name: or_dash(&r["author"]["name"]).replace("-", &nama),
        email: teks_json(&r["author"]["email"]),
        description: teks_json(&r["description"]),
        profile: if crate::stalker::bernilai_ref(&r["homepage"]) {
            teks_json(&r["homepage"])
        } else {
            format!("https://www.npmjs.com/~{nama}")
        },
        avatar: Value::Null,
        packages: Vec::new(),
    }
}

/// Caption. Maksimal lima package, masing-masing tiga
/// baris dan satu baris kosong.
pub(crate) fn caption(p: &Profil) -> String {
    let mut txt = crate::common::i18n_tr_fill(
        "plugins.npmstalk.kedc5ee234f",
        &[
            ("p0", &format!("{}", p.username)),
            (
                "p1",
                &format!("{}", or_dash(&Value::String(p.name.clone()))),
            ),
            (
                "p2",
                &format!("{}", or_dash(&Value::String(p.email.clone()))),
            ),
            (
                "p3",
                &format!("{}", or_dash(&Value::String(p.description.clone()))),
            ),
            ("p4", &format!("{}", p.profile)),
        ],
    );
    if !p.packages.is_empty() {
        txt.push_str(&crate::common::i18n_tr("plugins.npmstalk.k8f28cfe505"));
        for pkg in p.packages.iter().take(5) {
            txt.push_str(&format!(
                "> 📦 *{}* (v{})\n",
                teks_json(&pkg["name"]),
                teks_json(&pkg["version"])
            ));
            txt.push_str(&crate::common::i18n_tr_fill(
                "plugins.npmstalk.k47e5394b75",
                &[("p0", &format!("{}", short_num(&pkg["downloads_monthly"])))],
            ));
            txt.push_str(&format!("> 📝 {}\n\n", teks_json(&pkg["description"])));
        }
    }
    txt
}

#[plugin(
    name = "npmstalk",
    alias = ["stalknpm", "npms"],
    category = "stalker",
    description = "Stalk akun NPM (Node Package Manager)",
    usage = ".npmstalk <username>",
    example = ".npmstalk hanya_zann",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn npmstalk(ctx: Ctx) -> Reply {
    let username = ctx.args.first().cloned().unwrap_or_default();
    if username.is_empty() {
        return Reply::text(help(&ctx.prefix));
    }

    let firefly_key = ctx.config().api_keys.firefly.clone();
    let mut errors: Vec<String> = Vec::new();
    let mut profil: Option<Profil> = None;

    // Firefly dulu, hanya kalau kuncinya ada.
    if !firefly_key.is_empty() {
        match ctx.http.get(&format!(
            "{FIREFLY}/api/stalk-npm?apikey={firefly_key}&username={}",
            encode_uri_component(&username)
        )) {
            Ok(res) => {
                let body = res.json().unwrap_or(Value::Null);
                let ok = body.get("status").is_some_and(crate::stalker::bernilai_ref)
                    && body.get("data").is_some_and(|v| !v.is_null());
                if ok {
                    profil = Some(dari_firefly(&body["data"]));
                } else {
                    let pesan = match body.get("message") {
                        Some(m) if crate::stalker::bernilai_ref(m) => teks_json(m),
                        _ => crate::common::i18n_tr("plugins.npmstalk.k879feb7338"),
                    };
                    errors.push(pesan);
                }
            }
            Err(e) => errors.push(e.message),
        }
    }

    // Nexray cadangan, tanpa key.
    if profil.is_none() {
        match ctx.http.get(&format!(
            "{NEXRAY}/stalker/npmjs?name={}",
            encode_uri_component(&username)
        )) {
            Ok(res) => {
                let body = res.json().unwrap_or(Value::Null);
                let ok = body.get("status").is_some_and(crate::stalker::bernilai_ref)
                    && body.get("result").is_some_and(|v| !v.is_null());
                if ok {
                    profil = Some(dari_nexray(&body["result"]));
                } else {
                    let pesan = match body.get("error") {
                        Some(e) if crate::stalker::bernilai_ref(e) => teks_json(e),
                        _ => crate::common::i18n_tr("plugins.npmstalk.k879feb7338"),
                    };
                    errors.push(pesan);
                }
            }
            Err(e) => errors.push(e.message),
        }
    }

    let Some(profil) = profil else {
        return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
    };

    let teks = caption(&profil);
    // `if (d.avatar)`: `undefined` kosong, jadi yang dicek truthiness-nya.
    if !crate::stalker::bernilai_ref(&profil.avatar) {
        Reply::text(teks).with_reaction("✅")
    } else {
        Reply::image(MediaSource::url(teks_json(&profil.avatar)), teks).with_reaction("✅")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::{HttpBody, HttpError, HttpGet, HttpResponse};
    use std::sync::{Arc, Mutex};

    const ME: &str = "628111@s.whatsapp.net";

    /// Stub berbasis URL: balasan berurutan untuk setiap pemanggilan.
    #[derive(Debug, Default)]
    struct Stub {
        balasan: Mutex<Vec<String>>,
        seen: Mutex<Vec<String>>,
    }

    impl Stub {
        fn baru(balasan: &[&str]) -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Mutex::new(balasan.iter().map(|s| s.to_string()).collect()),
                seen: Mutex::new(Vec::new()),
            })
        }
        fn gagal() -> Arc<Stub> {
            Arc::new(Stub {
                balasan: Mutex::new(Vec::new()),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(url.to_string());
            let mut b = self.balasan.lock().unwrap();
            if b.is_empty() {
                return Err(oktz_plugin_api::HttpError {
                    message: "offline".into(),
                });
            }
            let body = if b.len() == 1 {
                b[0].clone()
            } else {
                b.remove(0)
            };
            Ok(HttpResponse {
                status: 200,
                body: HttpBody::Bytes {
                    data: Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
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

    fn ctx(http: Arc<Stub>, text: &str) -> Ctx {
        let mut args = text.split_whitespace();
        Ctx {
            text: text.to_string(),
            args: args.by_ref().map(str::to_string).collect(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "npmstalk".into(),
            http,
            config: Arc::new(oktz_plugin_api::config::Runtime {
                api_keys: oktz_plugin_api::config::ApiKeys {
                    firefly: "KUNCI".into(),
                    ..oktz_plugin_api::config::ApiKeys::default()
                },
                ..oktz_plugin_api::config::Runtime::default()
            }),
            ..Ctx::default()
        }
    }

    fn tanpa_kunci(http: Arc<Stub>, text: &str) -> Ctx {
        Ctx {
            config: Arc::new(oktz_plugin_api::config::Runtime::default()),
            ..ctx(http, text)
        }
    }

    fn reaction_of(r: &Reply) -> Option<&str> {
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => Some(emoji.as_str()),
            _ => None,
        }
    }

    #[test]
    fn tanpa_username_menghasilkan_kartu_pakai_tanpa_reaksi() {
        let r = npmstalk(tanpa_kunci(Stub::gagal(), ""));
        assert_eq!(
            r.without_mutations().text_body(),
            Some("📦 *ɴᴘᴍ sᴛᴀʟᴋ*\n\n> Masukkan username NPM\n\n`Contoh: .npmstalk hanya_zann`")
        );
        assert_eq!(reaction_of(&r), None);
    }

    #[test]
    fn kunci_kosong_langsung_lompat_ke_nexray() {
        let http = Stub::baru(&[r#"{"status":true,"result":{"name":"zann"}}"#]);
        npmstalk(tanpa_kunci(http.clone(), "zann"));
        let seen = http.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1, "firefly tidak dipanggil: {seen:?}");
        assert!(seen[0].starts_with("https://api.nexray.eu.cc/stalker/npmjs?name=zann"));
    }

    #[test]
    fn firefly_dipakai_dulu_saat_kunci_ada_dan_tidak_perlu_nexray() {
        let http = Stub::baru(&[
            r#"{"status":true,"data":{"username":"zann","name":"Zann","email":"z@x.io","description":"bio","profile":"https://npmjs.com/~zann","avatar":"https://cdn/a.png","packages":[{"name":"pkg","version":"1.2.3","downloads_monthly":2500,"description":"desc"}]}}"#,
        ]);
        let r = npmstalk(ctx(http.clone(), "zann"));
        assert_eq!(reaction_of(&r), Some("✅"));
        let seen = http.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].contains("apikey=KUNCI"));
        match r.without_mutations() {
            Reply::Reaction { reply, .. } => match reply.as_ref() {
                Reply::Image { media, caption, .. } => {
                    assert_eq!(
                        media.as_ref().unwrap(),
                        &MediaSource::Url {
                            url: "https://cdn/a.png".to_string(),
                            mimetype: None,
                        }
                    );
                    assert!(caption.contains("👤 *Username:* zann"));
                    assert!(caption.contains("> 📦 *pkg* (v1.2.3)"));
                    assert!(caption.contains("> 📉 2.5K dl/month"));
                }
                lain => panic!("harus image, dapat {lain:?}"),
            },
            lain => panic!("harus dibungkus reaksi, dapat {lain:?}"),
        }
    }

    #[test]
    fn firefly_gagal_lalu_nexray_menyelamkan() {
        let http = Stub::baru(&[
            r#"{"status":false,"message":"kunci firefly"}"#,
            r#"{"status":true,"result":{"name":"zann","author":{"name":"Zann","email":"z@x.io"},"description":"bio"}}"#,
        ]);
        let r = npmstalk(ctx(http.clone(), "zann"));
        assert_eq!(reaction_of(&r), Some("✅"));
        let seen = http.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2, "dua provider dicoba");
        assert!(seen[0].contains("firefly"));
        assert!(seen[1].contains("nexray"));
        // Nexray selalu tanpa avatar, jadi jawabannya teks biasa.
        assert!(r.without_mutations().text_body().is_some());
    }

    #[test]
    fn semua_provider_gagal_membungkus_pesan_error_dan_reaksi_sil() {
        let http = Stub::gagal();
        let r = npmstalk(ctx(http.clone(), "zann"));
        assert_eq!(
            r.without_mutations().text_body(),
            Some(
                "☢ Ehhh~ command `.npmstalk` lagi ada kendala, User\n\
             B-bukan karena kamu salah kok... coba lagi nanti ya (˃̣̣̥ᯅ˂̣̣̥)\n\n\
             _Jika masalah berlanjut, hubungi owner bot_"
            )
        );
        assert_eq!(reaction_of(&r), Some("☢"));
    }

    #[test]
    fn short_num_memakai_akhiran_dan_satu_desimal() {
        assert_eq!(short_num(&serde_json::json!(0)), "0");
        assert_eq!(short_num(&serde_json::json!(999)), "999");
        assert_eq!(short_num(&serde_json::json!(1000)), "1K");
        assert_eq!(short_num(&serde_json::json!(1500)), "1.5K");
        assert_eq!(short_num(&serde_json::json!(1_000_000)), "1M");
        assert_eq!(short_num(&serde_json::json!(1_500_000_000)), "1.5B");
        assert_eq!(short_num(&serde_json::json!("12.9")), "12.9");
        assert_eq!(short_num(&serde_json::json!("bukan angka")), "0");
        assert_eq!(short_num(&serde_json::json!(999_999)), "1M");
        assert_eq!(short_num(&serde_json::json!(999_999_999)), "1B");
    }

    #[test]
    fn caption_maksimal_lima_package_dan_kosong_jadi_tanda_hubung() {
        let paket: Vec<Value> = (0..8)
            .map(|i| serde_json::json!({"name": format!("p{i}"), "version": "1.0.0", "downloads_monthly": 10, "description": "d"}))
            .collect();
        let p = Profil {
            username: "u".into(),
            name: String::new(),
            email: String::new(),
            description: String::new(),
            profile: "https://npmjs.com/~u".into(),
            avatar: Value::Null,
            packages: paket,
        };
        let txt = caption(&p);
        assert!(txt.contains("📛 *Nama:* -"));
        assert!(txt.contains("📧 *Email:* -"));
        assert!(txt.contains("📝 *Deskripsi:*\n-"));
        assert!(txt.contains("*Daftar Package:*"));
        assert!(txt.contains("p4"));
        assert!(!txt.contains("p5"), "maksimal lima");
    }

    #[test]
    fn profil_nexray_menormalkan_bentuk_berbeda() {
        let r = serde_json::json!({"name":"zann","author":{"name":"Zann","email":"z@x.io"},"description":"bio"});
        let p = dari_nexray(&r);
        assert_eq!(p.username, "zann");
        assert_eq!(p.name, "Zann");
        assert_eq!(p.email, "z@x.io");
        assert_eq!(p.description, "bio");
        assert_eq!(p.profile, "https://www.npmjs.com/~zann", "homepage kosong");
        assert!(p.avatar.is_null(), "avatar nexray selalu kosong");
        assert!(p.packages.is_empty());
    }

    #[test]
    fn profil_firefly_menyalin_description_dari_name() {
        // menulis `description: d.name`. Itu
        // di-copy, bukan `d.description`.
        let d = serde_json::json!({"username":"u","name":"Nama","email":"e","description":"BIO","profile":"p"});
        let p = dari_firefly(&d);
        assert_eq!(p.description, "Nama");
    }
}
