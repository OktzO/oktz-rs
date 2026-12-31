//! Klien web React Channel WhatsApp (`apiii-xrina.my.id/rch`).
//!
//! Alur gratis: `GET /rch/v/init` → solve Turnstile lokal → `POST /rch/v/check`
//! → `POST /rch/send`.

use std::sync::atomic::{AtomicUsize, Ordering};

use oktz_plugin_api::{HttpCall, HttpError, HttpGet, HttpResponse};
use serde_json::{Value, json};

const BASE: &str = "https://apiii-xrina.my.id";
const HALAMAN: &str = "https://apiii-xrina.my.id/rch";
const SITEKEY_BAWAAN: &str = "0x4AAAAAAFSt8uci-DnRwonJ";
const MAX_EMOJI: usize = 4;
const MAX_PERCOBAAN: usize = 3;
const TIMEOUT_MS: u64 = 20_000;

static INDEKS_PROXY: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Aksi {
    React { reaksi: String },
    Vote { pilihan: u8 },
}

fn galat(pesan: impl Into<String>) -> HttpError {
    let mut pesan: String = pesan.into();
    if pesan.trim().is_empty() {
        pesan = "RCH gagal".to_string();
    }
    HttpError {
        message: pesan.chars().take(300).collect(),
    }
}

pub fn rapikan_link(raw: &str) -> Option<String> {
    let link = raw
        .trim()
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string();
    if link.is_empty() || link.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = link.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let rest = rest.strip_prefix("whatsapp.com/channel/")?;
    let (id, nomor) = rest.split_once('/')?;
    if id.is_empty()
        || nomor.is_empty()
        || nomor.contains('/')
        || !nomor.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(link)
}

pub fn pisah_emoji(raw: &str) -> Result<String, String> {
    let mut daftar = Vec::new();
    for bagian in raw.split(',') {
        let emoji = bagian.trim();
        if emoji.is_empty() {
            continue;
        }
        if emoji.chars().any(char::is_whitespace) {
            return Err("format emoji tidak valid".to_string());
        }
        daftar.push(emoji);
    }
    if daftar.is_empty() {
        return Err("emoji wajib diisi".to_string());
    }
    if daftar.len() > MAX_EMOJI {
        return Err("maksimal 4 emoji".to_string());
    }
    Ok(daftar.join(","))
}

fn proxy_valid(proxy: &str) -> bool {
    let lower = proxy.to_ascii_lowercase();
    let skema = [
        "http://",
        "https://",
        "socks5://",
        "socks5h://",
        "socks4://",
        "socks4a://",
    ]
    .iter()
    .any(|s| lower.starts_with(s));
    skema && !proxy.chars().any(char::is_whitespace)
}

pub fn parse_proxies(raw: &str) -> Vec<String> {
    raw.split([',', ';', ' ', '\n', '\r', '\t'])
        .map(str::trim)
        .filter(|p| !p.is_empty() && proxy_valid(p))
        .map(str::to_string)
        .collect()
}

pub fn proxies_env() -> Vec<String> {
    let mut hasil = Vec::new();
    for kunci in ["RCH_PROXIES", "RCH_PROXY"] {
        if let Ok(raw) = std::env::var(kunci) {
            for proxy in parse_proxies(&raw) {
                if !hasil.contains(&proxy) {
                    hasil.push(proxy);
                }
            }
        }
    }
    hasil
}

fn kirim_http(
    http: &dyn HttpGet,
    proxy: Option<&str>,
    mut call: HttpCall,
) -> Result<HttpResponse, HttpError> {
    if let Some(proxy) = proxy {
        call = call.proxy(proxy);
    }
    http.call(&call)
        .map_err(|_| galat("gagal terhubung ke server RCH"))
}

fn ambil_json(res: &HttpResponse) -> Result<Value, HttpError> {
    serde_json::from_slice(res.body.bytes()).map_err(|_| galat("respons RCH tidak valid"))
}

fn respons_api(res: &HttpResponse) -> Result<Value, HttpError> {
    let v = ambil_json(res)?;
    let ok = res.status < 400 && v.get("status").and_then(Value::as_bool).unwrap_or(false);
    if ok {
        return Ok(v);
    }
    let pesan = v
        .get("message")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("server RCH HTTP {}", res.status));
    Err(galat(pesan))
}

pub fn kirim<F>(
    http: &dyn HttpGet,
    proxies: &[String],
    url: &str,
    aksi: &Aksi,
    solver: F,
) -> Result<Value, HttpError>
where
    F: Fn(&str, &str, Option<&str>) -> Result<String, String>,
{
    let url = rapikan_link(url)
        .ok_or_else(|| galat("Link tidak valid; pakai link pesan channel /channel/<id>/<nomor>"))?;
    let aksi = match aksi {
        Aksi::React { reaksi } => Aksi::React {
            reaksi: pisah_emoji(reaksi).map_err(galat)?,
        },
        Aksi::Vote { pilihan } => {
            if !(1..=3).contains(pilihan) {
                return Err(galat("pilihan vote harus 1, 2, atau 3"));
            }
            Aksi::Vote { pilihan: *pilihan }
        }
    };
    let maks = if proxies.is_empty() { 1 } else { MAX_PERCOBAAN };
    let mut terakhir = galat("gagal mengirim RCH");
    for percobaan in 0..maks {
        let proxy = if proxies.is_empty() {
            None
        } else {
            let idx = INDEKS_PROXY.fetch_add(1, Ordering::Relaxed) % proxies.len();
            Some(proxies[idx].clone())
        };
        match satu_percobaan(http, proxy.as_deref(), &url, &aksi, &solver) {
            Ok(hasil) => return Ok(hasil),
            Err(e) => {
                terakhir = e;
                if proxies.is_empty() || percobaan + 1 >= maks {
                    break;
                }
            }
        }
    }
    Err(terakhir)
}

fn satu_percobaan<F>(
    http: &dyn HttpGet,
    proxy: Option<&str>,
    url: &str,
    aksi: &Aksi,
    solver: &F,
) -> Result<Value, HttpError>
where
    F: Fn(&str, &str, Option<&str>) -> Result<String, String>,
{
    let res = kirim_http(
        http,
        proxy,
        HttpCall::get(format!("{BASE}/rch/v/init"))
            .terima_semua_status()
            .with_timeout(TIMEOUT_MS),
    )?;
    let init = respons_api(&res)?;
    let cid = init
        .get("cid")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| galat("init RCH tanpa cid"))?
        .to_string();
    let sitekey = init
        .pointer("/turnstile/siteKey")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(SITEKEY_BAWAAN)
        .to_string();
    let turnstile_aktif = init
        .pointer("/turnstile/enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let ts = if turnstile_aktif {
        solver(HALAMAN, &sitekey, proxy).map_err(|_| galat("verifikasi Turnstile gagal"))?
    } else {
        String::new()
    };

    let res = kirim_http(
        http,
        proxy,
        HttpCall::post(format!("{BASE}/rch/v/check"))
            .terima_semua_status()
            .with_timeout(30_000)
            .json(&json!({"cid": cid, "ts": ts})),
    )?;
    let check = respons_api(&res)?;
    let token = check
        .get("token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| galat("verifikasi RCH tidak memberi token"))?
        .to_string();

    let body = match aksi {
        Aksi::React { reaksi } => {
            json!({"url": url, "reaction": reaksi, "cid": cid, "token": token})
        }
        Aksi::Vote { pilihan } => {
            json!({"type": "vote", "url": url, "choice": pilihan, "cid": cid, "token": token})
        }
    };
    let res = kirim_http(
        http,
        proxy,
        HttpCall::post(format!("{BASE}/rch/send"))
            .terima_semua_status()
            .with_timeout(45_000)
            .json(&body),
    )?;
    respons_api(&res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct Stub {
        seen: Mutex<Vec<HttpCall>>,
        balasan: Mutex<VecDeque<(u16, String)>>,
    }

    impl Stub {
        fn urutan(daftar: Vec<(u16, &str)>) -> Arc<Self> {
            Arc::new(Self {
                seen: Mutex::new(Vec::new()),
                balasan: Mutex::new(
                    daftar
                        .into_iter()
                        .map(|(s, b)| (s, b.to_string()))
                        .collect(),
                ),
            })
        }
    }

    impl HttpGet for Stub {
        fn get(&self, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_json(&self, _: &str, _: &Value) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<HttpResponse, HttpError> {
            unreachable!("pakai call")
        }
        fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            let (status, body) = self.balasan.lock().unwrap().pop_front().unwrap();
            Ok(HttpResponse {
                status,
                body: oktz_plugin_api::HttpBody::Bytes {
                    data: Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers: vec![],
            })
        }
    }

    fn body_json(req: &HttpCall) -> Value {
        serde_json::from_slice(req.body.as_ref().unwrap().bytes()).unwrap()
    }

    #[test]
    fn rapikan_link_menerima_link_pesan_dan_menolak_profil() {
        assert_eq!(
            rapikan_link("https://whatsapp.com/channel/ABC/12?x=1#y").unwrap(),
            "https://whatsapp.com/channel/ABC/12"
        );
        assert_eq!(
            rapikan_link("http://www.whatsapp.com/channel/ABC/12/").unwrap(),
            "http://www.whatsapp.com/channel/ABC/12"
        );
        assert!(rapikan_link("https://whatsapp.com/channel/ABC").is_none());
        assert!(rapikan_link("https://whatsapp.com/channel/ABC/12/x").is_none());
        assert!(rapikan_link("https://example.com/channel/ABC/12").is_none());
    }

    #[test]
    fn pisah_emoji_maksimal_empat() {
        assert_eq!(pisah_emoji("🔥, ❤️").unwrap(), "🔥,❤️");
        assert!(pisah_emoji("").is_err());
        assert!(pisah_emoji("1,2,3,4,5").is_err());
        assert!(pisah_emoji("🔥 ❤️").is_err());
    }

    #[test]
    fn parse_proxies_menyaring_skema() {
        assert_eq!(
            parse_proxies("http://1.2.3.4:80, socks5://u:p@h:1, ftp://x:1, bad"),
            vec!["http://1.2.3.4:80", "socks5://u:p@h:1"]
        );
        assert!(proxy_valid("socks5h://h:1"));
    }

    #[test]
    fn react_sukses_dan_payload_sesuai() {
        let stub = Stub::urutan(vec![
            (
                200,
                r#"{"status":true,"cid":"cid-1","turnstile":{"enabled":true,"siteKey":"0xKEY"}}"#,
            ),
            (200, r#"{"status":true,"done":true,"token":"tok-1"}"#),
            (
                200,
                r#"{"status":true,"message":"Berhasil mengirim react","limit":{"remaining":0}}"#,
            ),
        ]);
        let hasil = kirim(
            stub.as_ref(),
            &[],
            "https://whatsapp.com/channel/ABC/12",
            &Aksi::React {
                reaksi: "❤️,👍".into(),
            },
            |url, sitekey, proxy| {
                assert_eq!(url, HALAMAN);
                assert_eq!(sitekey, "0xKEY");
                assert_eq!(proxy, None);
                Ok("ts-1".into())
            },
        )
        .unwrap();
        assert_eq!(hasil["status"], true);
        let seen = stub.seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[0].method, oktz_plugin_api::HttpMethod::Get);
        assert_eq!(seen[0].url, format!("{BASE}/rch/v/init"));
        assert_eq!(seen[1].url, format!("{BASE}/rch/v/check"));
        assert_eq!(body_json(&seen[1]), json!({"cid":"cid-1","ts":"ts-1"}));
        assert_eq!(seen[2].url, format!("{BASE}/rch/send"));
        assert_eq!(
            body_json(&seen[2]),
            json!({"url":"https://whatsapp.com/channel/ABC/12","reaction":"❤️,👍","cid":"cid-1","token":"tok-1"})
        );
    }

    #[test]
    fn vote_mengirim_type_choice() {
        let stub = Stub::urutan(vec![
            (
                200,
                r#"{"status":true,"cid":"c","turnstile":{"enabled":false}}"#,
            ),
            (200, r#"{"status":true,"done":true,"token":"t"}"#),
            (200, r#"{"status":true,"message":"ok"}"#),
        ]);
        kirim(
            stub.as_ref(),
            &[],
            "https://whatsapp.com/channel/ABC/12",
            &Aksi::Vote { pilihan: 2 },
            |_, _, _| Ok("ts".into()),
        )
        .unwrap();
        let seen = stub.seen.lock().unwrap();
        assert_eq!(
            body_json(&seen[2]),
            json!({"type":"vote","url":"https://whatsapp.com/channel/ABC/12","choice":2,"cid":"c","token":"t"})
        );
    }

    #[test]
    fn error_situs_dikembalikan() {
        let stub = Stub::urutan(vec![
            (
                200,
                r#"{"status":true,"cid":"c","turnstile":{"enabled":false}}"#,
            ),
            (200, r#"{"status":true,"done":true,"token":"t"}"#),
            (200, r#"{"status":false,"message":"Limit habis"}"#),
        ]);
        let err = kirim(
            stub.as_ref(),
            &[],
            "https://whatsapp.com/channel/ABC/12",
            &Aksi::React {
                reaksi: "🔥".into(),
            },
            |_, _, _| Ok("ts".into()),
        )
        .unwrap_err();
        assert_eq!(err.message, "Limit habis");
    }
}
