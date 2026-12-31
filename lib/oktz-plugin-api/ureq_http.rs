//! Implementasi sinkron [`HttpGet`] di atas `ureq`.
//!
//! Host sync, bukan async, karena handler plugin bertipe `Fn(Ctx) -> Reply`
//! dan tidak async — mengubahnya jadi async berarti membongkar seluruh
//! registry. `ponytail:` konsekuensinya, request memblokir worker thread
//! tokio selama timeout; kalau handler jadi terlalu berat, naikkan ke reqwest
//! async + ubah `HandlerFn` jadi future.

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::mpsc;
use std::sync::{Arc, Once};
use std::thread;

use bytes::Bytes;
use serde_json::Value;
use tokio_rustls::TlsConnector;
use ureq::config::Config;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::registry::{HttpBody, HttpCall, HttpError, HttpGet, HttpResponse};

/// Isi satu part multipart yang ditampung selama request dikirim — `Part`
/// meminjam byte-nya, jadi tidak bisa dibuat langsung dari `HttpCall`.
/// Urutannya: nama field, nama berkas, mimetype, byte.
type PartMultipart = (String, Option<String>, Option<String>, Vec<u8>);

/// User agent browser; sebagian API menolak UA bawaan klien dengan `403`.
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

const TIMEOUT_SECS: u64 = 20;
const MAX_REDIRECT: u32 = 5;
const MAX_RESOLVED_ADDRS: usize = 16;
pub const MAX_BODY: usize = 25 * 1024 * 1024;

fn config_aman() -> Config {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(TIMEOUT_SECS)))
        .http_status_as_error(false)
        .max_redirects(MAX_REDIRECT)
        .max_redirects_will_error(true)
        .proxy(None)
        .build()
}

// `ureq` dengan `rustls-no-provider` tidak memilih provider dari feature flag
// rustls; tanpa default process-level ia panic saat handshake HTTPS pertama.
fn pasang_provider_tls() {
    static SEKALI: Once = Once::new();
    SEKALI.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn agent_aman(timeout_ms: Option<u64>) -> ureq::Agent {
    pasang_provider_tls();
    let cfg = match timeout_ms {
        Some(ms) => ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_millis(ms)))
            .http_status_as_error(false)
            .max_redirects(MAX_REDIRECT)
            .max_redirects_will_error(true)
            .proxy(None)
            .build(),
        None => config_aman(),
    };
    ureq::Agent::with_parts(cfg, DefaultConnector::default(), ResolverPublik)
}

/// Agent ureq untuk fetch media di luar handler plugin (mis. `oktz-wa`):
/// resolver publik yang sama, tanpa timeout global karena unduhan media
/// besar punya batas sendiri.
pub fn agent_publik() -> ureq::Agent {
    pasang_provider_tls();
    let cfg = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(MAX_REDIRECT)
        .max_redirects_will_error(true)
        .proxy(None)
        .build();
    ureq::Agent::with_parts(cfg, DefaultConnector::default(), ResolverPublik)
}

fn alamat_publik(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_unspecified()
                || v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_multicast()
                || v.is_broadcast()
                || v.is_documentation()
                || o[0] >= 240
                || (o[0] == 100 && (o[1] & 0xc0) == 64))
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return alamat_publik(IpAddr::V4(v4));
            }
            !(v.is_unspecified()
                || v.is_loopback()
                || v.is_unicast_link_local()
                || v.is_multicast()
                || v.is_unique_local()
                || (0xfec0..=0xfeff).contains(&v.segments()[0])
                || (v.segments()[0] == 0x2001 && v.segments()[1] == 0x0db8)
                || (v.segments()[0] == 0x0064 && v.segments()[1] == 0xff9b))
        }
    }
}

fn alamat_publik_terbatas(alamat: impl Iterator<Item = SocketAddr>) -> Vec<SocketAddr> {
    alamat
        .filter(|a| alamat_publik(a.ip()))
        .take(MAX_RESOLVED_ADDRS)
        .collect()
}

fn skema_diizinkan(url: &str) -> Result<(), HttpError> {
    let skema_awal = url.split_once("://").map_or("", |(s, _)| s);
    if !skema_awal.eq_ignore_ascii_case("http") && !skema_awal.eq_ignore_ascii_case("https") {
        return Err(HttpError {
            message: format!("skema {skema_awal} tidak diizinkan"),
        });
    }
    let uri: ureq::http::Uri = url.parse().map_err(|_| HttpError {
        message: "URL tidak valid".into(),
    })?;
    let Some(skema) = uri.scheme() else {
        return Err(HttpError {
            message: "URL tanpa skema".into(),
        });
    };
    if skema != &ureq::http::uri::Scheme::HTTP && skema != &ureq::http::uri::Scheme::HTTPS {
        return Err(HttpError {
            message: format!("skema {skema} tidak diizinkan"),
        });
    }
    if uri.authority().is_none() {
        return Err(HttpError {
            message: "URL tanpa host".into(),
        });
    }
    Ok(())
}

const DNS_MAKS: usize = 8;

static DNS_AKTIF: std::sync::OnceLock<std::sync::Mutex<usize>> = std::sync::OnceLock::new();

struct SlotDns;

impl Drop for SlotDns {
    fn drop(&mut self) {
        *DNS_AKTIF
            .get_or_init(|| std::sync::Mutex::new(DNS_MAKS))
            .lock()
            .unwrap_or_else(|e| e.into_inner()) += 1;
    }
}

fn slot_dns() -> Option<SlotDns> {
    let mut g = DNS_AKTIF
        .get_or_init(|| std::sync::Mutex::new(DNS_MAKS))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if *g == 0 {
        return None;
    }
    *g -= 1;
    Some(SlotDns)
}

#[derive(Debug, Default)]
struct ResolverPublik;

impl Resolver for ResolverPublik {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let scheme = uri
            .scheme()
            .ok_or_else(|| ureq::Error::BadUri("URL tanpa skema".into()))?;
        if scheme != &ureq::http::uri::Scheme::HTTP && scheme != &ureq::http::uri::Scheme::HTTPS {
            return Err(ureq::Error::BadUri(format!(
                "skema {scheme} tidak diizinkan"
            )));
        }
        let authority = uri
            .authority()
            .ok_or_else(|| ureq::Error::BadUri("URL tanpa host".into()))?;
        let addr = DefaultResolver::host_and_port(scheme, authority)
            .ok_or_else(|| ureq::Error::BadUri("URL tanpa port".into()))?;
        let iter = if timeout.after.is_not_happening() {
            addr.to_socket_addrs()
                .map_err(|_| ureq::Error::HostNotFound)?
        } else {
            let slot = slot_dns().ok_or_else(|| ureq::Error::Timeout(timeout.reason))?;
            let (tx, rx) = mpsc::sync_channel(1);
            thread::spawn(move || {
                let _slot = slot;
                tx.send(addr.to_socket_addrs()).ok();
            });
            match rx.recv_timeout(*timeout.after) {
                Ok(Ok(v)) => v,
                Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(ureq::Error::HostNotFound);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(ureq::Error::Timeout(timeout.reason));
                }
            }
        };
        let mut hasil = self.empty();
        for alamat in alamat_publik_terbatas(config.ip_family().keep_wanted(iter)) {
            hasil.push(alamat);
        }
        if hasil.is_empty() {
            Err(ureq::Error::BadUri(
                "alamat pribadi atau bukan publik dilarang".into(),
            ))
        } else {
            Ok(hasil)
        }
    }
}

#[derive(Debug)]
pub struct UreqHttp {
    agent: ureq::Agent,
}

impl Default for UreqHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqHttp {
    pub fn new() -> Self {
        Self {
            agent: agent_aman(None),
        }
    }

    /// Server loopback dipakai test HTTP di crate ini; produksi selalu lewat
    /// [`Self::new`] yang memblokir alamat pribadi.
    #[cfg(test)]
    pub(crate) fn baru_uji() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(TIMEOUT_SECS)))
            .http_status_as_error(false)
            .proxy(None)
            .build();
        Self {
            agent: config.into(),
        }
    }

    fn collect(res: ureq::http::Response<ureq::Body>) -> Result<HttpResponse, HttpError> {
        let status = res.status().as_u16();
        let headers = res
            .headers()
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_string(),
                    v.to_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        let mut body = res.into_body();
        let data = body
            .with_config()
            .limit((MAX_BODY + 1) as u64)
            .read_to_vec()
            .map_err(to_err)?;
        if data.len() > MAX_BODY {
            return Err(HttpError {
                message: "response terlalu besar".into(),
            });
        }
        Ok(HttpResponse {
            status,
            body: HttpBody::Bytes {
                data: Arc::from(data),
                mimetype: None,
            },
            headers,
        })
    }

    /// Status >= 400 menjadi error kecuali pemanggil meminta status diterima.
    fn guard(res: HttpResponse) -> Result<HttpResponse, HttpError> {
        if res.status >= 400 {
            return Err(HttpError {
                message: format!("HTTP {}", res.status),
            });
        }
        Ok(res)
    }

    /// Satu jalur kirim untuk [`HttpGet::call`], generik atas jenis body
    /// supaya permintaan tanpa body (GET/HEAD) tidak mengirim `Content-Length: 0`.
    fn send(&self, req: &HttpCall, body: impl ureq::AsSendBody) -> Result<HttpResponse, HttpError> {
        skema_diizinkan(&req.url)?;
        let mut permintaan = ureq::http::Request::builder()
            .method(req.method.as_str())
            .uri(req.url.as_str());
        let mut ada_ua = false;
        let mut ada_tipe = false;
        for (nama, nilai) in &req.headers {
            if nama.eq_ignore_ascii_case("user-agent") {
                ada_ua = true;
            }
            if nama.eq_ignore_ascii_case("content-type") {
                ada_tipe = true;
            }
            permintaan = permintaan.header(nama.as_str(), nilai.as_str());
        }
        // UA browser hanya dipasang kalau pemanggil tidak menyebutnya sendiri.
        if !ada_ua {
            permintaan = permintaan.header("user-agent", UA);
        }
        // Content-type mengikuti bentuk body kecuali pemanggil sudah menulisnya.
        if !ada_tipe {
            match &req.body {
                Some(HttpBody::Form(_)) => {
                    permintaan =
                        permintaan.header("content-type", "application/x-www-form-urlencoded");
                }
                Some(HttpBody::Bytes {
                    mimetype: Some(m), ..
                }) => {
                    permintaan = permintaan.header("content-type", m.as_str());
                }
                _ => {}
            }
        }
        let mut permintaan = permintaan.body(body).map_err(|e| HttpError {
            message: format!("permintaan HTTP tidak valid: {e}"),
        })?;
        // Gunakan kembali `self.agent` beserta connection pool & TLS root store
        // daripada membangun `Agent` baru setiap kali `timeout_ms` disetel.
        let agent_proxy;
        let agent = if let Some(proxy_url) = req.proxy.as_deref() {
            let proxy = ureq::Proxy::new(proxy_url).map_err(|e| HttpError {
                message: format!("proxy tidak valid: {e}"),
            })?;
            let cfg = ureq::Agent::config_builder()
                .timeout_global(Some(std::time::Duration::from_millis(
                    req.timeout_ms.unwrap_or(TIMEOUT_SECS * 1000),
                )))
                .http_status_as_error(false)
                .max_redirects(req.max_redirects.unwrap_or(MAX_REDIRECT))
                .max_redirects_will_error(true)
                .proxy(Some(proxy));
            agent_proxy =
                ureq::Agent::with_parts(cfg.build(), DefaultConnector::default(), ResolverPublik);
            &agent_proxy
        } else {
            &self.agent
        };
        if req.timeout_ms.is_some() || req.max_redirects.is_some() {
            let mut cfg = agent.configure_request(permintaan);
            if let Some(ms) = req.timeout_ms {
                cfg = cfg.timeout_global(Some(std::time::Duration::from_millis(ms)));
            }
            if let Some(max) = req.max_redirects {
                cfg = cfg.max_redirects(max);
            }
            permintaan = cfg.build();
        }
        let res = agent.run(permintaan).map_err(to_err)?;
        Self::collect(res)
    }
}

fn to_err(e: ureq::Error) -> HttpError {
    HttpError {
        message: e.to_string(),
    }
}

impl HttpGet for UreqHttp {
    fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
        Self::guard(self.call(&HttpCall::get(url))?)
    }

    fn post_json(&self, url: &str, body: &Value) -> Result<HttpResponse, HttpError> {
        let payload = serde_json::to_string(body).map_err(|e| HttpError {
            message: format!("serialisasi JSON gagal: {e}"),
        })?;
        let res = self
            .agent
            .post(url)
            .header("user-agent", UA)
            .header("content-type", "application/json")
            .send(payload.as_bytes())
            .map_err(to_err)?;
        Self::guard(Self::collect(res)?)
    }

    fn post_form(&self, url: &str, form: &str) -> Result<HttpResponse, HttpError> {
        let res = self
            .agent
            .post(url)
            .header("user-agent", UA)
            .header("content-type", "application/x-www-form-urlencoded")
            .send(form.as_bytes())
            .map_err(to_err)?;
        Self::guard(Self::collect(res)?)
    }

    fn post_multipart(
        &self,
        url: &str,
        parts: &[(&str, HttpBody)],
    ) -> Result<HttpResponse, HttpError> {
        // `Form` menyimpan `&str`, jadi isi part harus hidup selama request.
        let owned: Vec<(String, Result<String, Vec<u8>>)> = parts
            .iter()
            .map(|(name, body)| {
                let bytes = body.bytes();
                (
                    name.to_string(),
                    String::from_utf8(bytes.to_vec()).map_err(|e| e.into_bytes()),
                )
            })
            .collect();
        let mut form = ureq::unversioned::multipart::Form::new();
        for (name, body) in &owned {
            form = match body {
                Ok(text) => form.text(name, text),
                Err(raw) => form.part(
                    name,
                    ureq::unversioned::multipart::Part::bytes(raw.as_slice()).file_name(name),
                ),
            };
        }
        let res = self
            .agent
            .post(url)
            .header("user-agent", UA)
            .send(form)
            .map_err(to_err)?;
        Self::guard(Self::collect(res)?)
    }

    fn call(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
        let res = match &req.body {
            None => self.send(req, ())?,
            Some(HttpBody::Form(f)) => self.send(req, f.clone())?,
            Some(HttpBody::Bytes { data, .. }) => self.send(req, data.to_vec())?,
            Some(HttpBody::Multipart(parts)) => {
                // `Part` meminjam isi part, jadi semua byte ditampung dulu di
                // sini sampai request selesai dikirim.
                let owned: Vec<PartMultipart> = parts
                    .iter()
                    .map(|p| {
                        (
                            p.name.clone(),
                            p.file_name.clone(),
                            p.mimetype.clone(),
                            p.body.bytes().to_vec(),
                        )
                    })
                    .collect();
                let mut form = ureq::unversioned::multipart::Form::new();
                for (name, file_name, mimetype, data) in &owned {
                    let part = match file_name {
                        // Field teks tanpa nama berkas: `form.append("type", 13)`
                        // dikirim sebagai field biasa, bukan lampiran.
                        None => match std::str::from_utf8(data) {
                            Ok(text) => ureq::unversioned::multipart::Part::text(text),
                            Err(_) => ureq::unversioned::multipart::Part::bytes(data),
                        },
                        Some(nama_berkas) => {
                            ureq::unversioned::multipart::Part::bytes(data).file_name(nama_berkas)
                        }
                    };
                    let part = match mimetype {
                        Some(m) => part.mime_str(m).map_err(to_err)?,
                        None => part,
                    };
                    form = form.part(name.as_str(), part);
                }
                // `Agent::run` tidak memindahkan content-type milik body ke
                // header, padahal multipart tanpa boundary ditolak server.
                // Content-type pemanggil dibuang karena boundary dibuat `Form`.
                let mut lokal = req.clone();
                lokal
                    .headers
                    .retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
                lokal.headers.push((
                    "content-type".to_string(),
                    format!("multipart/form-data; boundary={}", form.boundary()),
                ));
                self.send(&lokal, form)?
            }
        };
        // Pemanggil dapat meminta body 4xx/5xx tetap dibaca.
        if req.terima_semua_status {
            Ok(res)
        } else {
            Self::guard(res)
        }
    }

    fn post_h2(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
        let url = url::Url::parse(&req.url).map_err(|e| HttpError {
            message: format!("url h2 tidak valid: {e}"),
        })?;
        if url.scheme() != "https" {
            return Err(HttpError {
                message: "h2 hanya mendukung https".to_string(),
            });
        }
        let host = url.host_str().ok_or_else(|| HttpError {
            message: "url h2 tanpa host".to_string(),
        })?;
        let port = url.port_or_known_default().unwrap_or(443);
        let limit = std::time::Duration::from_millis(req.timeout_ms.unwrap_or(TIMEOUT_SECS * 1000));

        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| HttpError {
                message: format!("tls h2 tidak valid: {e}"),
            })?
            .with_root_certificates(rustls::RootCertStore::from_iter(
                webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
            ))
            .with_no_client_auth();
        config.alpn_protocols = vec![b"h2".to_vec()];
        let config = Arc::new(config);
        let server_name =
            rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| HttpError {
                message: format!("server name h2 tidak valid: {e}"),
            })?;

        let method = req.method.as_str();
        let body = match &req.body {
            None => Bytes::new(),
            Some(HttpBody::Bytes { data, .. }) => Bytes::copy_from_slice(data),
            Some(HttpBody::Form(f)) => Bytes::copy_from_slice(f.as_bytes()),
            Some(HttpBody::Multipart(_)) => {
                return Err(HttpError {
                    message: "multipart belum didukung di h2".to_string(),
                });
            }
        };
        let mut builder = http::Request::builder()
            .method(method)
            .uri(&req.url)
            .header("content-length", body.len());
        let mut ada_ua = false;
        let mut ada_tipe = false;
        for (k, v) in &req.headers {
            ada_ua |= k.eq_ignore_ascii_case("user-agent");
            ada_tipe |= k.eq_ignore_ascii_case("content-type");
            builder = builder.header(k, v);
        }
        if !ada_ua {
            builder = builder.header("user-agent", UA);
        }
        if !ada_tipe
            && let Some(HttpBody::Bytes {
                mimetype: Some(m), ..
            }) = req.body.as_ref()
        {
            builder = builder.header("content-type", m.as_str());
        }
        let request = builder.body(()).map_err(|e| HttpError {
            message: format!("request h2 tidak valid: {e}"),
        })?;

        let alamat =
            alamat_publik_terbatas((host, port).to_socket_addrs().map_err(|e| HttpError {
                message: format!("dns h2 gagal: {e}"),
            })?)
            .into_iter()
            .next()
            .ok_or_else(|| HttpError {
                message: "host h2 tidak publik".to_string(),
            })?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .map_err(|e| HttpError {
                message: format!("runtime h2 gagal: {e}"),
            })?;

        let hasil = rt.block_on(async move {
            tokio::time::timeout(limit, async move {
                let tcp = tokio::net::TcpStream::connect(alamat)
                    .await
                    .map_err(|e| HttpError {
                        message: format!("koneksi h2 gagal: {e}"),
                    })?;
                let tls = TlsConnector::from(config)
                    .connect(server_name, tcp)
                    .await
                    .map_err(|e| HttpError {
                        message: format!("tls h2 gagal: {e}"),
                    })?;
                let (mut send_req, conn) =
                    h2::client::handshake(tls).await.map_err(|e| HttpError {
                        message: format!("handshake h2 gagal: {e}"),
                    })?;
                tokio::spawn(async move {
                    let _ = conn.await;
                });

                let (response, mut send_body) =
                    send_req
                        .send_request(request, false)
                        .map_err(|e| HttpError {
                            message: format!("kirim h2 gagal: {e}"),
                        })?;
                send_body.send_data(body, true).map_err(|e| HttpError {
                    message: format!("body h2 gagal: {e}"),
                })?;
                let response = response.await.map_err(|e| HttpError {
                    message: format!("balasan h2 gagal: {e}"),
                })?;
                let status = response.status().as_u16();
                let headers = response
                    .headers()
                    .iter()
                    .map(|(k, v)| {
                        (
                            k.as_str().to_string(),
                            String::from_utf8_lossy(v.as_bytes()).to_string(),
                        )
                    })
                    .collect();
                let mut stream = response.into_body();
                let mut data = Vec::new();
                while let Some(chunk) = stream.data().await {
                    let chunk = chunk.map_err(|e| HttpError {
                        message: format!("baca body h2 gagal: {e}"),
                    })?;
                    if data.len() + chunk.len() > MAX_BODY {
                        return Err(HttpError {
                            message: "body h2 melebihi batas".to_string(),
                        });
                    }
                    data.extend_from_slice(&chunk);
                }
                Ok::<HttpResponse, HttpError>(HttpResponse {
                    status,
                    body: HttpBody::Bytes {
                        data: Arc::from(data),
                        mimetype: None,
                    },
                    headers,
                })
            })
            .await
        });

        let res = match hasil {
            Err(_) => {
                return Err(HttpError {
                    message: "h2 timeout".to_string(),
                });
            }
            Ok(Ok(r)) => r,
            Ok(Err(e)) => return Err(e),
        };
        if req.terima_semua_status {
            Ok(res)
        } else {
            Self::guard(res)
        }
    }

    fn call_lokal(&self, req: &HttpCall) -> Result<HttpResponse, HttpError> {
        let cfg = match req.timeout_ms {
            Some(ms) => ureq::Agent::config_builder()
                .timeout_global(Some(std::time::Duration::from_millis(ms)))
                .http_status_as_error(false)
                .max_redirects(MAX_REDIRECT)
                .max_redirects_will_error(true)
                .proxy(None)
                .build(),
            None => config_aman(),
        };
        let agent: ureq::Agent = cfg.into();
        UreqHttp { agent }.call(req)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::MultipartPart;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn proxy_tidak_valid_ditolak() {
        let http = UreqHttp::new();
        let req = HttpCall::get("https://example.com").proxy("ftp://127.0.0.1:21");
        let e = http.call(&req).unwrap_err();
        assert!(e.message.contains("proxy"), "{}", e.message);
    }

    #[test]
    fn post_h2_tolak_http_dan_host_privat() {
        let http = UreqHttp::new();
        let e = http
            .post_h2(&HttpCall::post("http://example.com/x"))
            .unwrap_err();
        assert!(e.message.contains("https"));
        let e = http
            .post_h2(&HttpCall::post("https://127.0.0.1/x"))
            .unwrap_err();
        assert!(e.message.contains("publik"));
    }

    #[test]
    #[ignore]
    fn post_h2_live_nghttp2() {
        let http = UreqHttp::new();
        let res = http
            .post_h2(
                &HttpCall::post("https://nghttp2.org/httpbin/post")
                    .header("content-type", "application/json")
                    .raw(b"{\"a\":1}".to_vec(), "application/json")
                    .with_timeout(30_000),
            )
            .unwrap();
        assert_eq!(res.status, 200);
    }

    /// Baca satu permintaan HTTP utuh dari soket: header sampai `\r\n\r\n`,
    /// lalu body sebanyak `content-length`. Satu `read` saja tidak cukup —
    /// body sering datang di paket kedua.
    fn baca_permintaan(sock: &mut TcpStream) -> String {
        let mut data = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            let n = sock.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
            let teks = String::from_utf8_lossy(&data).to_string();
            if let Some(pos) = teks.find("\r\n\r\n") {
                let panjang = teks[..pos]
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                if data.len() >= pos + 4 + panjang {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&data).to_string()
    }

    /// Server loopback sekali-pakai: membalas `payload` JSON, dan mengembalikan
    /// permintaan mentah yang diterimanya untuk diperiksa test.
    fn server_sekali(payload: &'static str) -> (String, std::thread::JoinHandle<String>) {
        server_kode(payload, 200)
    }

    /// Sama seperti [`server_sekali`], tapi dengan kode status pilihan —
    /// dipakai untuk menguji perilaku 4xx/5xx.
    fn server_kode(payload: &'static str, kode: u16) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let alamat = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let req = baca_permintaan(&mut sock);
            let resp = format!(
                "HTTP/1.1 {kode} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                payload.len(),
                payload
            );
            sock.write_all(resp.as_bytes()).unwrap();
            sock.flush().unwrap();
            req
        });
        (alamat, handle)
    }

    #[test]
    fn call_mengirim_header_kustom_dan_body_json() {
        let (alamat, handle) = server_sekali("{\"ok\":true}");
        let http = UreqHttp::baru_uji();
        let res = http
            .call(
                &HttpCall::post(format!("{alamat}/api"))
                    .header("X-CSRF-TOKEN", "abc")
                    .header("Cookie", "a=1")
                    .json(&serde_json::json!({"url": "https://x"})),
            )
            .unwrap();
        assert_eq!(res.status, 200);
        assert_eq!(res.json().unwrap()["ok"], true);
        let req = handle.join().unwrap();
        // Terminal bisa merusak tampilan string; periksa lewat teks mentah.
        let lower = req.to_lowercase();
        assert!(lower.starts_with("post /api "), "{req}");
        assert!(lower.contains("x-csrf-token: abc"), "{req}");
        assert!(lower.contains("cookie: a=1"), "{req}");
        assert!(lower.contains("content-type: application/json"), "{req}");
        assert!(req.contains("{\"url\":\"https://x\"}"), "{req}");
    }

    #[test]
    fn call_menghormati_ua_pemanggil_dan_metode_put() {
        let (alamat, handle) = server_sekali("{}");
        let http = UreqHttp::baru_uji();
        http.call(
            &HttpCall::put(format!("{alamat}/x"))
                .header("User-Agent", "klien-lain/1.0")
                .raw("a=1", "text/plain"),
        )
        .unwrap();
        let req = handle.join().unwrap();
        let lower = req.to_lowercase();
        assert!(lower.starts_with("put /x "), "{req}");
        assert!(lower.contains("user-agent: klien-lain/1.0"), "{req}");
        assert!(
            !lower.contains("chrome/120"),
            "UA bawaan tidak boleh ikut: {req}"
        );
        assert!(lower.contains("content-type: text/plain"), "{req}");
    }

    #[test]
    fn call_tanpa_body_tidak_mengirim_content_length() {
        let (alamat, handle) = server_sekali("{}");
        let http = UreqHttp::baru_uji();
        http.call(&HttpCall::get(format!("{alamat}/y"))).unwrap();
        let req = handle.join().unwrap();
        let lower = req.to_lowercase();
        assert!(lower.starts_with("get /y "), "{req}");
        assert!(!lower.contains("content-length"), "{req}");
    }

    #[test]
    fn call_multipart_mengirim_nama_berkas_dan_field_biasa() {
        let (alamat, handle) = server_sekali("{\"ok\":1}");
        let http = UreqHttp::baru_uji();
        http.call(&HttpCall::post(format!("{alamat}/upload")).multipart(vec![
            MultipartPart::file("file", "foto.jpg", vec![1u8, 2, 3, 4]).with_mimetype("image/jpeg"),
            MultipartPart::field("type", "13"),
        ]))
        .unwrap();
        let req = handle.join().unwrap();
        let lower = req.to_lowercase();
        assert!(
            lower.contains("content-type: multipart/form-data; boundary="),
            "{req}"
        );
        assert!(lower.contains("filename=\"foto.jpg\""), "{req}");
        assert!(lower.contains("name=\"file\""), "{req}");
        assert!(lower.contains("name=\"type\""), "{req}");
        assert!(lower.contains("13"), "{req}");
    }

    #[test]
    fn alamat_pribadi_dan_khusus_ditolak() {
        for s in [
            "127.0.0.1",
            "0.0.0.0",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "fc00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "fec0::1",
            "2001:db8::1",
            "64:ff9b::a00:1",
        ] {
            assert!(!alamat_publik(s.parse().unwrap()), "{s} harus ditolak");
        }
        for s in ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"] {
            assert!(alamat_publik(s.parse().unwrap()), "{s} harus diizinkan");
        }
    }

    #[test]
    fn agent_publik_menolak_alamat_pribadi() {
        let e = agent_publik()
            .get("http://127.0.0.1:9/rahasia")
            .call()
            .unwrap_err();
        assert!(e.to_string().contains("pribadi"), "{e}");
    }

    #[test]
    fn filter_alamat_publik_sebelum_batasi_jumlah() {
        let mut alamat: Vec<std::net::SocketAddr> = (0..20)
            .map(|i| format!("10.0.0.{i}:80").parse().unwrap())
            .collect();
        alamat.push("1.1.1.1:443".parse().unwrap());
        let hasil = alamat_publik_terbatas(alamat.into_iter());
        assert_eq!(
            hasil,
            vec!["1.1.1.1:443".parse::<std::net::SocketAddr>().unwrap()]
        );
    }

    #[test]
    fn skema_asing_ditolak_sebelum_request_dibuat() {
        let http = UreqHttp::new();
        for url in ["file:///etc/passwd", "ftp://example.com/a", "gopher://x/1"] {
            let e = http.get(url).unwrap_err();
            assert!(e.message.contains("skema"), "{url}: {}", e.message);
        }
    }

    #[test]
    fn host_loopback_ditolak_oleh_resolver() {
        let http = UreqHttp::new();
        let e = http.get("http://127.0.0.1:1/rahasia").unwrap_err();
        assert!(e.message.contains("pribadi"), "{}", e.message);
    }

    #[test]
    fn call_lokal_bisa_ke_loopback_sedangkan_call_menolak() {
        let (alamat, handle) = server_sekali("{\"token\":\"abc\"}");
        let http = UreqHttp::new();
        let req = HttpCall::post(format!("{alamat}/solve"))
            .header("content-type", "application/json")
            .raw(b"{}".to_vec(), "application/json");
        let e = http.call(&req).unwrap_err();
        assert!(e.message.contains("pribadi"), "{}", e.message);
        let res = http.call_lokal(&req).unwrap();
        assert_eq!(res.status, 200);
        assert_eq!(res.json().unwrap()["token"], "abc");
        handle.join().unwrap();
    }

    #[test]
    fn call_tanpa_redirect_mengembalikan_302_dan_location() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let alamat = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let req = baca_permintaan(&mut sock);
            let resp = "HTTP/1.1 302 Found\r\nlocation: /next\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            sock.write_all(resp.as_bytes()).unwrap();
            sock.flush().unwrap();
            req
        });
        let http = UreqHttp::baru_uji();
        let res = http
            .call(
                &HttpCall::get(format!("{alamat}/awal"))
                    .tanpa_redirect()
                    .terima_semua_status(),
            )
            .unwrap();
        assert_eq!(res.status, 302);
        let location = res
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("location"))
            .map(|(_, v)| v.as_str());
        assert_eq!(location, Some("/next"));
        let req = handle.join().unwrap();
        assert!(req.starts_with("GET /awal "), "{req}");
    }

    #[test]
    fn redirect_dibatasi_dan_wajib_error() {
        let cfg = config_aman();
        assert_eq!(cfg.max_redirects(), 5);
        assert!(cfg.max_redirects_will_error());
    }

    #[test]
    fn proxy_dari_env_tidak_dipakai() {
        for kunci in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            unsafe { std::env::set_var(kunci, "http://127.0.0.1:9") };
        }
        let cfg = config_aman();
        for kunci in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            unsafe { std::env::remove_var(kunci) };
        }
        assert!(
            cfg.proxy().is_none(),
            "proxy env harus dimatikan supaya resolver SSRF tetap dipanggil"
        );
        let http = UreqHttp::new();
        let e = http
            .get("http://169.254.169.254/latest/meta-data/")
            .unwrap_err();
        assert!(e.message.contains("pribadi"), "{}", e.message);
    }

    #[test]
    fn status_5xx_jadi_error_kecuali_diminta_terima_semua() {
        let (alamat, handle) = server_kode("{\"pesan\":\"rusak\"}", 500);
        let http = UreqHttp::baru_uji();
        let salah = http.call(&HttpCall::post(format!("{alamat}/a")));
        assert_eq!(salah.unwrap_err().message, "HTTP 500");
        handle.join().unwrap();

        // Status 5xx tetap bisa dibaca bila pemanggil memintanya.
        let (alamat, handle) = server_kode("{\"pesan\":\"rusak\"}", 500);
        let http = UreqHttp::baru_uji();
        let res = http
            .call(&HttpCall::post(format!("{alamat}/b")).terima_semua_status())
            .unwrap();
        assert_eq!(res.status, 500);
        assert_eq!(res.json().unwrap()["pesan"], "rusak");
        handle.join().unwrap();
    }
}
