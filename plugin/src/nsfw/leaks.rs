//! Cari kreator dan arsip post kemono.cr / pawchive.pw.
//!
//! Daftar kreator tidak bisa dicari di server: endpoint `/api/v1/creators`
//! selalu mengembalikan seluruh daftar (±12 MB kemono, ±16 MB pawchive).
//! Hasilnya disimpan sebagai TSV di disk (`database/cache/leaks.tsv`) dengan
//! TTL 6 jam; tiap command membaca file itu baris per baris dan tidak
//! menyimpan daftar di RAM.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use oktz_plugin_api::berkas::Berkas;
use oktz_plugin_api::registry::InteractiveButton;
use oktz_plugin_api::{Ctx, HttpCall, HttpGet, MediaSource, Reply, plugin};

use super::safety::{aman, url_media_diizinkan};

const CACHE: &str = "database/cache/leaks.tsv";
const TTL: u64 = 6 * 3600;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Situs {
    Kemono,
    Paw,
}

impl Situs {
    fn kode(self) -> &'static str {
        match self {
            Self::Kemono => "k",
            Self::Paw => "p",
        }
    }

    fn dari_kode(kode: &str) -> Result<Self, String> {
        match kode {
            "k" => Ok(Self::Kemono),
            "p" => Ok(Self::Paw),
            _ => Err(crate::common::i18n_tr_fill(
                "plugins.leaks.k74b846439e",
                &[("p0", &format!("{}", kode))],
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kreator {
    pub situs: Situs,
    pub fav: i64,
    pub updated: i64,
    pub service: String,
    pub id: String,
    pub nama: String,
}

fn gabung(kemono: Vec<Kreator>, paw: Vec<Kreator>) -> Vec<Kreator> {
    let mut peta: HashMap<(String, String), Kreator> = HashMap::with_capacity(kemono.len());
    for k in kemono.into_iter().chain(paw) {
        let kunci = (k.service.clone(), k.id.clone());
        match peta.get(&kunci) {
            Some(lama) if lama.updated >= k.updated => {}
            _ => {
                peta.insert(kunci, k);
            }
        }
    }
    let mut hasil: Vec<Kreator> = peta.into_values().collect();
    hasil.sort_unstable_by_key(|k| std::cmp::Reverse(k.fav));
    hasil
}

fn tsv(kreator: &[Kreator], epoch: u64) -> String {
    let mut out = format!("at\t{epoch}\n");
    for k in kreator {
        let nama = k.nama.replace(['\t', '\n', '\r'], " ");
        out.push_str(&crate::common::i18n_tr_fill(
            "plugins.leaks.kfc1415096a",
            &[
                ("p0", &format!("{}", k.situs.kode())),
                ("p1", &format!("{}", k.fav)),
                ("p2", &format!("{}", k.service)),
                ("p3", &format!("{}", k.id)),
                ("p4", &format!("{}", nama)),
            ],
        ));
    }
    out
}

fn basi(cache: &str, now: u64) -> bool {
    let Some(baris) = cache.lines().next() else {
        return true;
    };
    let Some(at) = baris.strip_prefix("at\t") else {
        return true;
    };
    let Ok(at) = at.trim().parse::<u64>() else {
        return true;
    };
    now.saturating_sub(at) > TTL
}

fn segarkan(http: &dyn HttpGet, berkas: &dyn Berkas) -> Result<(), String> {
    let (kemono, paw) = std::thread::scope(|s| {
        let a = s.spawn(|| daftar_situs(http, Situs::Kemono));
        let b = s.spawn(|| daftar_situs(http, Situs::Paw));
        (a.join(), b.join())
    });
    let kemono = kemono.map_err(|_| crate::common::i18n_tr("plugins.leaks.k2284c2b25f"))??;
    let paw = paw.map_err(|_| crate::common::i18n_tr("plugins.leaks.ka9ae25f727"))??;
    let semua = gabung(kemono, paw);
    if semua.is_empty() {
        return Err(crate::common::i18n_tr("plugins.leaks.k22b9c0098e"));
    }
    let isi = tsv(&semua, sekarang());
    berkas
        .buat_folder("database/cache")
        .map_err(|e| format!("folder cache: {e}"))?;
    berkas
        .tulis(CACHE, isi.as_bytes())
        .map_err(|e| format!("tulis cache: {e}"))
}

fn sekarang() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(serde::Deserialize)]
struct KreatorMentah {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    service: Option<String>,
    #[serde(default)]
    favorited: i64,
    #[serde(default)]
    updated: i64,
}

struct DaftarKreator {
    isi: Vec<Kreator>,
}

impl<'de> serde::Deserialize<'de> for DaftarKreator {
    fn deserialize<D>(d: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Urutan(Situs);
        impl<'de> serde::de::Visitor<'de> for Urutan {
            type Value = DaftarKreator;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("array kreator")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let mut isi = Vec::new();
                while let Some(raw) = seq.next_element::<KreatorMentah>()? {
                    let (Some(id), Some(service)) = (raw.id, raw.service) else {
                        continue;
                    };
                    let nama = raw.name.unwrap_or_else(|| id.clone());
                    isi.push(Kreator {
                        situs: self.0,
                        fav: raw.favorited,
                        updated: raw.updated,
                        service,
                        id,
                        nama,
                    });
                }
                Ok(DaftarKreator { isi })
            }
        }
        d.deserialize_seq(Urutan(Situs::Kemono))
    }
}

fn daftar_situs(http: &dyn HttpGet, situs: Situs) -> Result<Vec<Kreator>, String> {
    let url = format!("{}/api/v1/creators", dasar(situs));
    let res = http
        .call(
            &HttpCall::get(url)
                .header("accept", "text/css")
                .with_timeout(45_000),
        )
        .map_err(|e| format!("HTTP {situs:?}: {e:?}"))?;
    if res.status != 200 {
        return Err(crate::common::i18n_tr_fill(
            "plugins.leaks.k9a459b5f84",
            &[
                ("p0", &format!("{}", res.status)),
                ("p1", &format!("{:?}", situs)),
            ],
        ));
    }
    let mut daftar: DaftarKreator = serde_json::from_slice(res.body.bytes())
        .map_err(|e| format!("JSON kreator {situs:?}: {e}"))?;
    for k in &mut daftar.isi {
        k.situs = situs;
    }
    Ok(daftar.isi)
}

fn dasar(situs: Situs) -> &'static str {
    match situs {
        Situs::Kemono => "https://kemono.cr",
        Situs::Paw => "https://pawchive.pw",
    }
}

const POST_PER_HALAMAN: usize = 15;
const BATCH: usize = 50;

fn posisi_post(page: usize) -> (usize, usize) {
    let mulai = page.saturating_mul(POST_PER_HALAMAN);
    ((mulai / BATCH) * BATCH, mulai % BATCH)
}

fn iris_post(batch: &[serde_json::Value], page: usize) -> (Vec<serde_json::Value>, bool) {
    let (_, index) = posisi_post(page);
    let sisa = batch.len().saturating_sub(index);
    let n = sisa.min(POST_PER_HALAMAN);
    let hasil = if n == 0 {
        Vec::new()
    } else {
        batch[index..index + n].to_vec()
    };
    (hasil, sisa > POST_PER_HALAMAN)
}

fn ambil_post(
    http: &dyn HttpGet,
    situs: Situs,
    service: &str,
    id: &str,
    page: usize,
) -> Result<Vec<serde_json::Value>, String> {
    let (offset, index) = posisi_post(page);
    let mut batch: Vec<serde_json::Value> = Vec::with_capacity(BATCH * 2);
    let mut o = offset;
    loop {
        let url = crate::common::i18n_tr_fill(
            "plugins.leaks.k8b2f22a34c",
            &[
                ("p0", &format!("{}", dasar(situs))),
                ("p1", &format!("{}", service)),
                ("p2", &format!("{}", id)),
                ("p3", &format!("{}", o)),
            ],
        );
        let res = http
            .call(
                &HttpCall::get(url)
                    .header("accept", "text/css")
                    .with_timeout(45_000),
            )
            .map_err(|e| format!("HTTP post: {e:?}"))?;
        if res.status != 200 {
            return Err(crate::common::i18n_tr_fill(
                "plugins.leaks.ke12ccbd0be",
                &[("p0", &format!("{}", res.status))],
            ));
        }
        let data: serde_json::Value =
            serde_json::from_slice(res.body.bytes()).map_err(|e| format!("JSON post: {e}"))?;
        let Some(arr) = data.as_array() else {
            return Err(crate::common::i18n_tr("plugins.leaks.k1a87f0305e"));
        };
        if arr.is_empty() {
            break;
        }
        batch.extend(arr.iter().cloned());
        if batch.len() > index + POST_PER_HALAMAN {
            break;
        }
        o += BATCH;
    }
    Ok(batch)
}

fn tanggal(post: &serde_json::Value) -> String {
    post.get("published")
        .and_then(serde_json::Value::as_str)
        .map(|t| t.replace('T', " ").chars().take(16).collect())
        .unwrap_or_else(|| "-".to_string())
}

fn jumlah_file(post: &serde_json::Value) -> usize {
    let utama = usize::from(
        post.get("file")
            .is_some_and(|f| !f.is_null() && f.is_object()),
    );
    let lampiran = post
        .get("attachments")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
    utama + lampiran
}

fn kartu_post(
    prefix: &str,
    situs: Situs,
    service: &str,
    id: &str,
    page: usize,
    posts: &[serde_json::Value],
    ada_next: bool,
) -> Reply {
    let kode = situs.kode();
    let mulai = page.saturating_mul(POST_PER_HALAMAN);
    let tampil: Vec<&serde_json::Value> = posts
        .iter()
        .filter(|p| {
            let judul = p
                .get("title")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            aman(judul)
        })
        .collect();
    let mut rows: Vec<serde_json::Value> = tampil
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let post_id = p.get("id").and_then(serde_json::Value::as_str)?;
            let judul = p
                .get("title")
                .and_then(serde_json::Value::as_str)
                .filter(|t| !t.is_empty())
                .unwrap_or("(tanpa judul)");
            let judul: String = judul.chars().take(40).collect();
            Some(serde_json::json!({
                "header": crate::common::i18n_tr_fill("plugins.leaks.k74befd728a", &[("p0", &format!("{}", mulai + i + 1)), ("p1", &format!("{}", judul))]),
                "title": format!("{} • {} file", tanggal(p), jumlah_file(p)),
                "description": post_id,
                "id": crate::common::i18n_tr_fill("plugins.leaks.kfb050de689", &[("p0", &format!("{}", prefix)), ("p1", &format!("{}", kode)), ("p2", &format!("{}", service)), ("p3", &format!("{}", id)), ("p4", &format!("{}", post_id))]),
            }))
        })
        .collect();
    if ada_next {
        rows.push(serde_json::json!({
            "header": "➡️ Next post",
            "title": crate::common::i18n_tr_fill("plugins.leaks.k60b9c6ac4c", &[("p0", &format!("{}", mulai + tampil.len() + 1))]),
            "description": "Halaman berikutnya",
            "id": crate::common::i18n_tr_fill("plugins.leaks.k5907631ff4", &[("p0", &format!("{}", prefix)), ("p1", &format!("{}", kode)), ("p2", &format!("{}", service)), ("p3", &format!("{}", id)), ("p4", &format!("{}", page + 1))]),
        }));
    }
    let body = crate::common::i18n_tr_fill(
        "plugins.leaks.k54d5d2a180",
        &[
            ("p0", &format!("{}", service)),
            ("p1", &format!("{}", id)),
            ("p2", &format!("{}", page + 1)),
        ],
    );
    if rows.is_empty() {
        return Reply::text(crate::common::i18n_tr("plugins.leaks.k4d956b30b0"));
    }
    let params = serde_json::json!({
        "title": crate::common::i18n_tr_fill("plugins.leaks.k27b483d9ba", &[("p0", &format!("{}", mulai + 1)), ("p1", &format!("{}", mulai + tampil.len()))]),
        "sections": [{ "title": "Klik untuk lihat file", "rows": rows }],
    });
    Reply::interactive(body).with_button_card(InteractiveButton::new("single_select", params))
}

const HOST_MEDIA: &[&str] = &["kemono.cr", "pawchive.pw", "pawchive.st"];
const FILE_PER_HALAMAN: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Jenis {
    Gambar,
    Video,
    Dokumen,
}

impl Jenis {
    fn label(self) -> &'static str {
        match self {
            Self::Gambar => "🖼 Gambar",
            Self::Video => "🎬 Video",
            Self::Dokumen => "📄 Dokumen",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Media {
    pub nama: String,
    pub url: String,
    pub jenis: Jenis,
}

fn jenis_dari(nama: &str) -> Jenis {
    let ext = nama
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" => Jenis::Gambar,
        "mp4" | "webm" | "mkv" | "mov" => Jenis::Video,
        _ => Jenis::Dokumen,
    }
}

fn strip_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut dalam_tag = false;
    for c in raw.chars() {
        match c {
            '<' => dalam_tag = true,
            '>' => {
                dalam_tag = false;
                out.push(' ');
            }
            _ if !dalam_tag => out.push(c),
            _ => {}
        }
    }
    for (dari, ke) in [
        ("&nbsp;", " "),
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
    ] {
        out = out.replace(dari, ke);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn url_media(item: &serde_json::Value, bawaan: &str) -> Option<String> {
    let url = if let Some(t) = item.get("temp_url").and_then(serde_json::Value::as_str) {
        t.to_string()
    } else if let Some(u) = item.get("url").and_then(serde_json::Value::as_str) {
        u.to_string()
    } else {
        let path = item.get("path").and_then(serde_json::Value::as_str)?;
        let server = item
            .get("server")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(bawaan);
        format!("{server}/data{path}")
    };
    url_media_diizinkan(&url, HOST_MEDIA).then_some(url)
}

fn media_dari(detail: &serde_json::Value, situs: Situs) -> Vec<Media> {
    let akar = detail.get("post").unwrap_or(detail);
    let bawaan = match situs {
        Situs::Kemono => "https://n4.kemono.cr",
        Situs::Paw => "https://n4.pawchive.pw",
    };
    let server_bawaan = detail
        .get("previews")
        .and_then(serde_json::Value::as_array)
        .and_then(|a| a.first())
        .and_then(|p| p.get("server"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or(bawaan);
    let mut item: Vec<&serde_json::Value> = Vec::new();
    if let Some(f) = akar.get("file").filter(|f| f.is_object()) {
        item.push(f);
    }
    for kunci in ["attachments", "videos"] {
        if let Some(arr) = detail
            .get(kunci)
            .or_else(|| akar.get(kunci))
            .and_then(serde_json::Value::as_array)
        {
            item.extend(arr.iter());
        }
    }
    let mut sudah = HashSet::new();
    let mut hasil = Vec::new();
    for it in item {
        let nama = it
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("file");
        let kunci = it
            .get("path")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(nama)
            .to_string();
        if !sudah.insert(kunci) {
            continue;
        }
        let Some(url) = url_media(it, server_bawaan) else {
            continue;
        };
        hasil.push(Media {
            nama: nama.to_string(),
            jenis: jenis_dari(nama),
            url,
        });
    }
    hasil
}

fn ambil_detail(
    http: &dyn HttpGet,
    situs: Situs,
    service: &str,
    pemilik: &str,
    post: &str,
) -> Result<serde_json::Value, String> {
    let url = crate::common::i18n_tr_fill(
        "plugins.leaks.keff188ad7b",
        &[
            ("p0", &format!("{}", dasar(situs))),
            ("p1", &format!("{}", service)),
            ("p2", &format!("{}", pemilik)),
            ("p3", &format!("{}", post)),
        ],
    );
    let res = http
        .call(
            &HttpCall::get(url)
                .header("accept", "text/css")
                .with_timeout(45_000),
        )
        .map_err(|e| format!("HTTP detail: {e:?}"))?;
    if res.status != 200 {
        return Err(crate::common::i18n_tr_fill(
            "plugins.leaks.k8383bba397",
            &[("p0", &format!("{}", res.status))],
        ));
    }
    serde_json::from_slice(res.body.bytes()).map_err(|e| format!("JSON detail: {e}"))
}

fn inti(detail: &serde_json::Value) -> &serde_json::Value {
    detail.get("post").unwrap_or(detail)
}

fn konten_post(detail: &serde_json::Value) -> (String, String) {
    let akar = inti(detail);
    let judul = akar
        .get("title")
        .and_then(serde_json::Value::as_str)
        .filter(|t| !t.is_empty())
        .unwrap_or("(tanpa judul)")
        .to_string();
    let isi = akar
        .get("content")
        .and_then(serde_json::Value::as_str)
        .map(strip_html)
        .unwrap_or_default();
    (judul, isi)
}

#[allow(clippy::too_many_arguments)]
fn kartu_detail(
    prefix: &str,
    situs: Situs,
    service: &str,
    pemilik: &str,
    post: &str,
    mpage: usize,
    detail: &serde_json::Value,
    media: &[Media],
) -> Reply {
    let kode = situs.kode();
    let akar = inti(detail);
    let (judul, isi) = konten_post(detail);
    let isi: String = isi.chars().take(800).collect();
    let mut body = crate::common::i18n_tr_fill(
        "plugins.leaks.k6de5d066ef",
        &[
            ("p0", &format!("{}", judul)),
            ("p1", &format!("{}", tanggal(akar))),
        ],
    );
    if !isi.is_empty() {
        body.push_str(&isi);
        body.push('\n');
    }
    if media.is_empty() {
        body.push_str(&crate::common::i18n_tr("plugins.leaks.k3b1b48e550"));
    } else {
        body.push_str(&crate::common::i18n_tr_fill(
            "plugins.leaks.kbe4f603de1",
            &[("p0", &format!("{}", media.len()))],
        ));
    }
    let mulai = mpage.saturating_mul(FILE_PER_HALAMAN);
    let selesai = (mulai + FILE_PER_HALAMAN).min(media.len());
    let mut rows: Vec<serde_json::Value> = media[mulai..selesai]
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let nama: String = m.nama.chars().take(40).collect();
            serde_json::json!({
                "header": crate::common::i18n_tr_fill("plugins.leaks.k74befd728a", &[("p0", &format!("{}", mulai + i + 1)), ("p1", &format!("{}", nama))]),
                "title": m.jenis.label(),
                "description": "Klik untuk kirim",
                "id": crate::common::i18n_tr_fill("plugins.leaks.k2d0af224d9", &[("p0", &format!("{}", prefix)), ("p1", &format!("{}", kode)), ("p2", &format!("{}", service)), ("p3", &format!("{}", pemilik)), ("p4", &format!("{}", post)), ("p5", &format!("{}", mulai + i))]),
            })
        })
        .collect();
    if selesai < media.len() {
        rows.push(serde_json::json!({
            "header": "➡️ Media lain",
            "title": crate::common::i18n_tr_fill("plugins.leaks.k770c65adbb", &[("p0", &format!("{}", selesai + 1))]),
            "description": "Halaman berikutnya",
            "id": crate::common::i18n_tr_fill("plugins.leaks.k7e6101620b", &[("p0", &format!("{}", prefix)), ("p1", &format!("{}", kode)), ("p2", &format!("{}", service)), ("p3", &format!("{}", pemilik)), ("p4", &format!("{}", post)), ("p5", &format!("{}", mpage + 1))]),
        }));
    }
    if let Some(next) = akar.get("next").and_then(serde_json::Value::as_str) {
        rows.push(serde_json::json!({
            "header": "➡️ Next post",
            "title": "Post berikutnya",
            "description": "Lihat post lain",
            "id": crate::common::i18n_tr_fill("plugins.leaks.kfb050de689", &[("p0", &format!("{}", prefix)), ("p1", &format!("{}", kode)), ("p2", &format!("{}", service)), ("p3", &format!("{}", pemilik)), ("p4", &format!("{}", next))]),
        }));
    }
    if rows.is_empty() {
        return Reply::text(body);
    }
    let params = serde_json::json!({
        "title": crate::common::i18n_tr_fill("plugins.leaks.k431ff037d2", &[("p0", &format!("{}", mulai + 1)), ("p1", &format!("{}", selesai))]),
        "sections": [{ "title": "Klik untuk kirim / download", "rows": rows }],
    });
    Reply::interactive(body).with_button_card(InteractiveButton::new("single_select", params))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Perintah {
    Cari {
        page: usize,
        query: String,
    },
    Post {
        situs: Situs,
        service: String,
        id: String,
        page: usize,
    },
    Detail {
        situs: Situs,
        service: String,
        pemilik: String,
        post: String,
        mpage: usize,
    },
    Berkas {
        situs: Situs,
        service: String,
        pemilik: String,
        post: String,
        idx: usize,
    },
}

fn angka(nilai: &str) -> Result<usize, String> {
    nilai.trim().parse().map_err(|_| {
        crate::common::i18n_tr_fill(
            "plugins.leaks.k2fad1b5f07",
            &[("p0", &format!("{}", nilai))],
        )
    })
}

fn argumen(args: &[String], i: usize, nama: &str) -> Result<String, String> {
    args.get(i)
        .filter(|v| !v.trim().is_empty())
        .map(|v| v.trim().to_string())
        .ok_or_else(|| {
            crate::common::i18n_tr_fill(
                "plugins.leaks.kc23ec1f5c8",
                &[("p0", &format!("{}", nama))],
            )
        })
}

fn parse_args(args: &[String]) -> Result<Perintah, String> {
    match args.first().map(String::as_str) {
        None => Ok(Perintah::Cari {
            page: 0,
            query: String::new(),
        }),
        Some("s") => {
            let halaman = angka(&argumen(args, 1, "halaman")?)?;
            let query = args.get(2..).unwrap_or_default().join(" ");
            Ok(Perintah::Cari {
                page: halaman.saturating_sub(1),
                query,
            })
        }
        Some("c") => Ok(Perintah::Post {
            situs: Situs::dari_kode(&argumen(args, 1, "situs")?)?,
            service: argumen(args, 2, "service")?,
            id: argumen(args, 3, "id")?,
            page: angka(&argumen(args, 4, "halaman")?)?,
        }),
        Some("p") => Ok(Perintah::Detail {
            situs: Situs::dari_kode(&argumen(args, 1, "situs")?)?,
            service: argumen(args, 2, "service")?,
            pemilik: argumen(args, 3, "pemilik")?,
            post: argumen(args, 4, "post")?,
            mpage: angka(&argumen(args, 5, "halaman media")?)?,
        }),
        Some("m") => Ok(Perintah::Berkas {
            situs: Situs::dari_kode(&argumen(args, 1, "situs")?)?,
            service: argumen(args, 2, "service")?,
            pemilik: argumen(args, 3, "pemilik")?,
            post: argumen(args, 4, "post")?,
            idx: angka(&argumen(args, 5, "index")?)?,
        }),
        Some(_) => Ok(Perintah::Cari {
            page: 0,
            query: args.join(" "),
        }),
    }
}

fn cari(cache: &str, query: &str, page: usize) -> (Vec<Kreator>, bool) {
    let q = query.trim().to_lowercase();
    let mut lewat = page.saturating_mul(10);
    let mut hasil = Vec::with_capacity(10);
    let mut ada_next = false;
    for baris in cache.lines().skip(1) {
        let mut kolom = baris.split('\t');
        let (Some(kode), Some(fav), Some(service), Some(id), Some(nama)) = (
            kolom.next(),
            kolom.next().and_then(|v| v.parse::<i64>().ok()),
            kolom.next(),
            kolom.next(),
            kolom.next(),
        ) else {
            continue;
        };
        let Some(situs) = Situs::dari_kode(kode).ok() else {
            continue;
        };
        if !nama.to_lowercase().contains(&q) && !id.to_lowercase().contains(&q) {
            continue;
        }
        if lewat > 0 {
            lewat -= 1;
            continue;
        }
        if hasil.len() == 10 {
            ada_next = true;
            break;
        }
        hasil.push(Kreator {
            situs,
            fav,
            updated: 0,
            service: service.to_string(),
            id: id.to_string(),
            nama: nama.to_string(),
        });
    }
    (hasil, ada_next)
}

static REFRESH: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn muat_cache(ctx: &Ctx) -> Option<String> {
    let lama = ctx.berkas().baca_teks(CACHE).ok();
    if matches!(&lama, Some(teks) if !basi(teks, sekarang())) {
        return lama;
    }
    let _kunci = REFRESH.lock().ok()?;
    let ulang = ctx.berkas().baca_teks(CACHE).ok();
    if matches!(&ulang, Some(teks) if !basi(teks, sekarang())) {
        return ulang;
    }
    match segarkan(ctx.http.as_ref(), ctx.berkas()) {
        Ok(()) => ctx.berkas().baca_teks(CACHE).ok(),
        Err(_) => ulang.or(lama),
    }
}

fn bantuan(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.leaks.k758b876c1a",
        &[
            ("p0", &format!("{}", prefix)),
            ("p1", &format!("{}", prefix)),
        ],
    )
}

fn kartu_cari(prefix: &str, query: &str, page: usize, hasil: &[Kreator], ada_next: bool) -> Reply {
    let mulai = page.saturating_mul(10) + 1;
    let mut rows: Vec<serde_json::Value> = hasil
        .iter()
        .enumerate()
        .map(|(i, k)| {
            serde_json::json!({
                "header": format!("{}. [{}] {}", mulai + i, k.situs.kode().to_uppercase(), k.nama),
                "title": format!("{} • ⭐ {}", k.service, k.fav),
                "description": k.id,
                "id": format!("{prefix}leaks c {} {} {} 0", k.situs.kode(), k.service, k.id),
            })
        })
        .collect();
    if ada_next {
        rows.push(serde_json::json!({
            "header": "➡️ Halaman berikutnya",
            "title": format!("Kreator {}", mulai + hasil.len()),
            "description": "Lanjut cari",
            "id": format!("{prefix}leaks s {} {query}", page + 2),
        }));
    }
    let body = crate::common::i18n_tr_fill(
        "plugins.leaks.ke730d0f81d",
        &[
            ("p0", &format!("{}", query)),
            ("p1", &format!("{}", page + 1)),
        ],
    );
    let params = serde_json::json!({
        "title": crate::common::i18n_tr_fill("plugins.leaks.k912183326b", &[("p0", &format!("{}", mulai)), ("p1", &format!("{}", mulai + hasil.len().saturating_sub(1)))]),
        "sections": [{ "title": "Klik untuk lihat post", "rows": rows }],
    });
    Reply::interactive(body).with_button_card(InteractiveButton::new("single_select", params))
}

#[plugin(
    name = "leaks",
    category = "nsfw",
    description = "Arsip post kemono.cr dan pawchive.pw",
    usage = ".leaks <kreator>",
    example = ".leaks mika",
    cooldown = 10,
    energi = 3,
    is_enabled = true,
    is_owner = false,
    is_premium = true,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn leaks(ctx: Ctx) -> Reply {
    if ctx.args.is_empty() {
        return Reply::text(bantuan(&ctx.prefix));
    }
    let perintah = match parse_args(&ctx.args) {
        Ok(p) => p,
        Err(e) => {
            return Reply::text(format!("❌ *{e}*\n\n{}", bantuan(&ctx.prefix)))
                .with_reaction("❌");
        }
    };
    match perintah {
        Perintah::Cari { page, query } => {
            if query.trim().is_empty() {
                return Reply::text(bantuan(&ctx.prefix));
            }
            let Some(cache) = muat_cache(&ctx) else {
                return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
            };
            let (hasil, ada_next) = cari(&cache, &query, page);
            if hasil.is_empty() {
                return Reply::text(
                    ctx.tr_fill("plugins.leaks.kd3adaeae21", &[("p0", &query.to_string())]),
                )
                .with_reaction("❌");
            }
            kartu_cari(&ctx.prefix, &query, page, &hasil, ada_next).with_reaction("🔍")
        }
        Perintah::Post {
            situs,
            service,
            id,
            page,
        } => {
            let batch = match ambil_post(ctx.http.as_ref(), situs, &service, &id, page) {
                Ok(b) => b,
                Err(_) => {
                    return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
                }
            };
            let (posts, ada_next) = iris_post(&batch, page);
            if posts.is_empty() {
                return Reply::text(ctx.tr("plugins.leaks.kc02c4dd6fd").to_string())
                    .with_reaction("❌");
            }
            kartu_post(&ctx.prefix, situs, &service, &id, page, &posts, ada_next)
                .with_reaction("📦")
        }
        Perintah::Detail {
            situs,
            service,
            pemilik,
            post,
            mpage,
        } => {
            let detail = match ambil_detail(ctx.http.as_ref(), situs, &service, &pemilik, &post) {
                Ok(d) => d,
                Err(_) => {
                    return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
                }
            };
            let (judul, isi) = konten_post(&detail);
            if !aman(&ctx.tr_fill(
                "plugins.leaks.k99ecfde5ee",
                &[("p0", &judul.to_string()), ("p1", &isi.to_string())],
            )) {
                return Reply::text(ctx.tr("plugins.leaks.k0447f96c13").to_string())
                    .with_reaction("❌");
            }
            let media = media_dari(&detail, situs);
            let mpage = if media.is_empty() {
                0
            } else {
                mpage.min((media.len() - 1) / FILE_PER_HALAMAN)
            };
            kartu_detail(
                &ctx.prefix,
                situs,
                &service,
                &pemilik,
                &post,
                mpage,
                &detail,
                &media,
            )
            .with_reaction("📄")
        }
        Perintah::Berkas {
            situs,
            service,
            pemilik,
            post,
            idx,
        } => {
            let detail = match ambil_detail(ctx.http.as_ref(), situs, &service, &pemilik, &post) {
                Ok(d) => d,
                Err(_) => {
                    return Reply::text(crate::common::error_template(&ctx)).with_reaction("☢");
                }
            };
            let (judul, isi) = konten_post(&detail);
            if !aman(&ctx.tr_fill(
                "plugins.leaks.k99ecfde5ee",
                &[("p0", &judul.to_string()), ("p1", &isi.to_string())],
            )) {
                return Reply::text(ctx.tr("plugins.leaks.k0447f96c13").to_string())
                    .with_reaction("❌");
            }
            let media = media_dari(&detail, situs);
            let Some(m) = media.get(idx) else {
                return Reply::text(ctx.tr("plugins.leaks.k12014a2a63").to_string())
                    .with_reaction("❌");
            };
            let sumber = MediaSource::url(m.url.clone());
            match m.jenis {
                Jenis::Gambar => Reply::image(sumber, m.nama.clone()),
                Jenis::Video => Reply::video(sumber, m.nama.clone()),
                Jenis::Dokumen => {
                    Reply::document(sumber, m.nama.clone()).with_caption(m.nama.clone())
                }
            }
            .with_reaction("📥")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(situs: Situs, id: &str, updated: i64) -> Kreator {
        Kreator {
            situs,
            fav: 5,
            updated,
            service: "patreon".into(),
            id: id.into(),
            nama: "A".into(),
        }
    }

    #[test]
    fn parse_semua_bentuk() {
        assert!(matches!(
            parse_args(&[]),
            Ok(Perintah::Cari { page: 0, .. })
        ));
        assert!(
            matches!(parse_args(&["mika".into()]), Ok(Perintah::Cari { query, .. }) if query == "mika")
        );
        assert!(matches!(
            parse_args(&["s".into(), "2".into(), "mika".into(), "art".into()]),
            Ok(Perintah::Cari { page: 1, query }) if query == "mika art"
        ));
        assert!(matches!(
            parse_args(&[
                "c".into(),
                "p".into(),
                "patreon".into(),
                "7".into(),
                "3".into()
            ]),
            Ok(Perintah::Post { page: 3, .. })
        ));
        assert!(
            parse_args(&[
                "c".into(),
                "x".into(),
                "patreon".into(),
                "7".into(),
                "1".into()
            ])
            .is_err()
        );
        assert!(parse_args(&["c".into(), "k".into(), "patreon".into(), "7".into()]).is_err());
    }

    #[test]
    fn cari_paginasi_dan_halaman_terakhir() {
        let mut cache = String::from("at\t9999999999\n");
        for i in 0..25 {
            cache.push_str(&format!("k\t{}\tpatreon\t{i}\tmika {i}\n", 100 - i));
        }
        cache.push_str("k\t0\tpatreon\tx\tlain\n");
        let (hal1, next1) = cari(&cache, "mika", 0);
        assert_eq!((hal1.len(), next1), (10, true));
        let (hal3, next3) = cari(&cache, "mika", 2);
        assert_eq!((hal3.len(), next3), (5, false));
        assert!(cari(&cache, "mika", 9).0.is_empty());
        assert_eq!(hal1[0].id, "0");
    }

    #[test]
    fn cari_lewati_baris_rusak_dan_cocokkan_id() {
        let cache = String::from("at\t9999999999\nrusak\nk\t1\tpatreon\t77\tNama\n");
        let (hasil, next) = cari(&cache, "77", 0);
        assert_eq!((hasil.len(), next), (1, false));
    }

    #[test]
    fn posisi_15_per_50() {
        assert_eq!(posisi_post(0), (0, 0));
        assert_eq!(posisi_post(3), (0, 45));
        assert_eq!(posisi_post(4), (50, 10));
    }

    #[test]
    fn iris_post_halaman_batas() {
        let batch: Vec<serde_json::Value> = (0..50)
            .map(|i| serde_json::json!({ "id": i.to_string() }))
            .collect();
        let (hal1, next1) = iris_post(&batch, 0);
        assert_eq!((hal1.len(), next1), (15, true));
        let (hal4, next4) = iris_post(&batch, 3);
        assert_eq!((hal4.len(), next4), (5, false));
    }

    #[test]
    fn media_pakai_temp_url_dan_whitelist() {
        let detail = serde_json::json!({
            "file": { "name": "a.jpg", "path": "/x/a.jpg", "temp_url": "https://t2.pawchive.pw/f/a.jpg?e=1" },
            "attachments": [
                { "name": "b.mp4", "path": "/x/b.mp4", "server": "https://n4.pawchive.pw" },
                { "name": "evil.jpg", "path": "/x/e.jpg", "temp_url": "https://evil.example/e.jpg" }
            ],
            "videos": []
        });
        let m = media_dari(&detail, Situs::Paw);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].jenis, Jenis::Gambar);
        assert_eq!(m[1].jenis, Jenis::Video);
        assert_eq!(m[1].url, "https://n4.pawchive.pw/data/x/b.mp4");
    }

    #[test]
    fn strip_html_sederhana() {
        assert_eq!(
            strip_html("<p>Halo <strong>dunia</strong></p>\n\n&amp; x"),
            "Halo dunia & x"
        );
    }

    #[test]
    fn gabung_dedupe_pakai_updated_terbaru() {
        let hasil = gabung(
            vec![k(Situs::Kemono, "1", 10)],
            vec![k(Situs::Paw, "1", 20)],
        );
        assert_eq!(hasil.len(), 1);
        assert_eq!(hasil[0].situs, Situs::Paw);
    }

    #[test]
    fn gabung_urut_favorit_menurun() {
        let mut a = k(Situs::Kemono, "1", 1);
        a.fav = 2;
        let mut b = k(Situs::Kemono, "2", 1);
        b.fav = 9;
        let hasil = gabung(vec![a, b], vec![]);
        assert_eq!(hasil[0].id, "2");
    }

    #[test]
    fn tsv_bulat_dan_basi() {
        let data = tsv(
            &[Kreator {
                nama: "a\tb\nc".into(),
                ..k(Situs::Kemono, "42", 1)
            }],
            100,
        );
        assert!(data.starts_with("at\t100\n"));
        assert!(data.contains("k\t5\tpatreon\t42\ta b c\n"));
        assert!(!basi(&data, 100 + TTL));
        assert!(basi(&data, 101 + TTL));
        assert!(basi("rusak", 0));
        assert!(basi("", 0));
    }

    #[derive(Debug)]
    struct StubHttp(serde_json::Value);

    impl HttpGet for StubHttp {
        fn get(
            &self,
            _: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            Ok(oktz_plugin_api::HttpResponse {
                status: 200,
                body: oktz_plugin_api::HttpBody::Bytes {
                    data: std::sync::Arc::from(self.0.to_string().into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
        fn post_json(
            &self,
            _: &str,
            _: &serde_json::Value,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            unimplemented!("stub GET")
        }
        fn post_form(
            &self,
            _: &str,
            _: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            unimplemented!("stub GET")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            unimplemented!("stub GET")
        }
    }

    fn ctx_http(jawab: serde_json::Value, text: &str) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "leaks".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            http: std::sync::Arc::new(StubHttp(jawab)),
            ..Default::default()
        }
    }

    fn tanpa_reaction(mut r: Reply) -> Reply {
        loop {
            r = match r {
                Reply::Reaction { reply, .. } | Reply::Mutate { reply, .. } => *reply,
                lain => return lain,
            };
        }
    }

    #[test]
    fn detail_tanpa_file_tetap_kirim_next_post() {
        let jawab = serde_json::json!({
            "post": {
                "id": "9",
                "title": "T",
                "content": "<p>hi</p>",
                "published": "2026-01-02T03:04:05",
                "file": null,
                "next": "8"
            },
            "attachments": [],
            "videos": []
        });
        let Reply::Interactive { kartu } =
            tanpa_reaction(leaks(ctx_http(jawab, "p k patreon 7 9 0")))
        else {
            panic!("harus kartu");
        };
        assert!(kartu.body.contains("tidak punya file"), "{}", kartu.body);
        let rows = kartu.buttons[0].params["sections"][0]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], ".leaks p k patreon 7 8 0");
    }

    #[test]
    fn berkas_kirim_gambar_dari_temp_url() {
        let jawab = serde_json::json!({
            "file": {
                "name": "a.jpg",
                "path": "/x/a.jpg",
                "temp_url": "https://t2.pawchive.pw/f/a.jpg?e=1"
            },
            "attachments": [],
            "videos": []
        });
        let Reply::Image { media, caption, .. } =
            tanpa_reaction(leaks(ctx_http(jawab, "m p patreon 7 9 0")))
        else {
            panic!("harus gambar");
        };
        assert_eq!(caption, "a.jpg");
        assert!(matches!(
            media,
            Some(MediaSource::Url { url, .. }) if url == "https://t2.pawchive.pw/f/a.jpg?e=1"
        ));
    }

    #[test]
    fn berkas_index_lebih_dari_daftar_ditolak() {
        let jawab = serde_json::json!({ "file": { "name": "a.jpg", "temp_url": "https://t2.pawchive.pw/f/a.jpg" } });
        let r = tanpa_reaction(leaks(ctx_http(jawab, "m p patreon 7 9 5")));
        assert!(
            r.text_body()
                .unwrap_or_default()
                .contains("tidak ditemukan")
        );
    }

    #[derive(Debug)]
    struct StubRute(Vec<(String, serde_json::Value)>);

    impl HttpGet for StubRute {
        fn get(
            &self,
            url: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            let data = self
                .0
                .iter()
                .find(|(pola, _)| url.contains(pola))
                .map(|(_, v)| v.to_string())
                .unwrap_or_else(|| "[]".to_string());
            Ok(oktz_plugin_api::HttpResponse {
                status: 200,
                body: oktz_plugin_api::HttpBody::Bytes {
                    data: std::sync::Arc::from(data.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
        fn post_json(
            &self,
            _: &str,
            _: &serde_json::Value,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            unimplemented!("stub GET")
        }
        fn post_form(
            &self,
            _: &str,
            _: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            unimplemented!("stub GET")
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<oktz_plugin_api::HttpResponse, oktz_plugin_api::HttpError> {
            unimplemented!("stub GET")
        }
    }

    fn ctx_cache(cache: &str, text: &str) -> Ctx {
        let berkas = oktz_plugin_api::berkas::BerkasPalsu::baru();
        berkas.tulis_teks(CACHE, cache).unwrap();
        Ctx {
            prefix: ".".into(),
            command: "leaks".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            berkas: std::sync::Arc::new(berkas),
            ..Default::default()
        }
    }

    #[test]
    fn daftar_situs_membaca_array_kreator() {
        let http = StubHttp(serde_json::json!([
            {"id":"1","name":"A","service":"patreon","favorited":9,"updated":2},
            {"id":"2","name":"B","service":"gumroad","favorited":1,"updated":3}
        ]));
        let hasil = daftar_situs(&http, Situs::Kemono).unwrap();
        assert_eq!(hasil.len(), 2);
        assert_eq!(hasil[0].id, "1");
        assert_eq!(hasil[1].nama, "B");
    }

    #[test]
    fn daftar_situs_menolak_bukan_array() {
        let http = StubHttp(serde_json::json!({"error":"anti-bot"}));
        assert!(daftar_situs(&http, Situs::Kemono).is_err());
    }

    #[test]
    fn segarkan_tolak_kosong_dan_tidak_timpa_cache() {
        let berkas = oktz_plugin_api::berkas::BerkasPalsu::baru();
        berkas
            .tulis_teks(CACHE, "at\t1\nk\t5\tpatreon\t1\tlama\n")
            .unwrap();
        let http = StubHttp(serde_json::json!([]));
        assert!(segarkan(&http, &berkas).is_err());
        assert!(berkas.baca_teks(CACHE).unwrap().contains("lama"));
    }

    #[test]
    fn pencarian_halaman_pertama_mulai_dari_hasil_pertama() {
        let mut cache = String::from("at\t9999999999\n");
        for i in 0..12 {
            cache.push_str(&format!("k\t{}\tpatreon\t{i}\tmika {i}\n", 100 - i));
        }
        let Reply::Interactive { kartu } = tanpa_reaction(leaks(ctx_cache(&cache, "mika"))) else {
            panic!("harus kartu");
        };
        let rows = kartu.buttons[0].params["sections"][0]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 11);
        assert!(
            rows[0]["header"].as_str().unwrap().starts_with("1. "),
            "{}",
            rows[0]["header"]
        );
        assert_eq!(rows[0]["id"], ".leaks c k patreon 0 0");
        assert_eq!(rows[10]["id"], ".leaks s 2 mika");
        assert!(kartu.body.contains("Halaman:* 1"), "{}", kartu.body);
    }

    #[test]
    fn kartu_post_menyaring_judul_terlarang() {
        let posts = vec![
            serde_json::json!({"id":"1","title":"loli pack","published":"2026-01-01T00:00:00"}),
            serde_json::json!({"id":"2","title":"aman","published":"2026-01-02T00:00:00"}),
        ];
        let Reply::Interactive { kartu } =
            kartu_post(".", Situs::Kemono, "patreon", "7", 0, &posts, false)
        else {
            panic!("harus kartu");
        };
        let rows = kartu.buttons[0].params["sections"][0]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["header"], "#1 aman");
    }

    #[test]
    fn ambil_post_mengambil_batch_kedua_di_batas() {
        let batch0: Vec<serde_json::Value> = (0..50)
            .map(|i| serde_json::json!({ "id": i.to_string() }))
            .collect();
        let batch1: Vec<serde_json::Value> = (50..61)
            .map(|i| serde_json::json!({ "id": i.to_string() }))
            .collect();
        let http = StubRute(vec![
            ("o=0".into(), serde_json::json!(batch0)),
            ("o=50".into(), serde_json::json!(batch1)),
        ]);
        let batch = ambil_post(&http, Situs::Kemono, "patreon", "7", 3).unwrap();
        assert_eq!(batch.len(), 61);
        let (posts, next) = iris_post(&batch, 3);
        assert_eq!(posts.len(), 15);
        assert!(next);
    }

    #[test]
    fn terdaftar_sebagai_plugin_nsfw() {
        let p = oktz_plugin_api::find("leaks").unwrap();
        assert_eq!(p.meta.name, "leaks");
        assert_eq!(p.meta.category, "nsfw");
        assert_eq!(p.meta.cooldown, 10);
        assert_eq!(p.meta.energi, 3);
        assert!(p.meta.is_premium);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert_eq!(p.meta.usage, ".leaks <kreator>");
    }

    #[test]
    #[ignore = "jaringan: fetch daftar kreator asli"]
    fn live_daftar_kreator_terbaca() {
        let http = oktz_plugin_api::UreqHttp::new();
        let kemono = daftar_situs(&http, Situs::Kemono).unwrap();
        let paw = daftar_situs(&http, Situs::Paw).unwrap();
        assert!(kemono.len() > 1000, "kemono {}", kemono.len());
        assert!(paw.len() > 1000, "pawchive {}", paw.len());
        assert!(
            kemono
                .iter()
                .any(|k| !k.nama.is_empty() && !k.service.is_empty())
        );
    }
}
