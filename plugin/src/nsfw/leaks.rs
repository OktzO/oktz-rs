//! Cari kreator dan arsip post kemono.cr / pawchive.pw.
//!
//! Daftar kreator tidak bisa dicari di server: endpoint `/api/v1/creators`
//! selalu mengembalikan seluruh daftar (±12 MB kemono, ±16 MB pawchive).
//! Hasilnya disimpan sebagai TSV di disk (`database/cache/leaks.tsv`) dengan
//! TTL 6 jam; tiap command membaca file itu baris per baris dan tidak
//! menyimpan daftar di RAM.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use oktz_plugin_api::berkas::Berkas;
use oktz_plugin_api::registry::InteractiveButton;
use oktz_plugin_api::{Ctx, HttpCall, HttpGet, Reply, plugin};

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
            _ => Err(format!("situs tidak dikenal: {kode}")),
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
    hasil.sort_unstable_by(|a, b| b.fav.cmp(&a.fav));
    hasil
}

fn tsv(kreator: &[Kreator], epoch: u64) -> String {
    let mut out = format!("at\t{epoch}\n");
    for k in kreator {
        let nama = k.nama.replace(['\t', '\n', '\r'], " ");
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{nama}\n",
            k.situs.kode(),
            k.fav,
            k.service,
            k.id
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
    let kemono = kemono.map_err(|_| "thread kemono gagal".to_string())??;
    let paw = paw.map_err(|_| "thread pawchive gagal".to_string())??;
    let isi = tsv(&gabung(kemono, paw), sekarang());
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
        return Err(format!("HTTP {} dari {situs:?}", res.status));
    }
    let mut hasil = Vec::new();
    let iter = serde_json::Deserializer::from_slice(res.body.bytes()).into_iter::<serde_json::Value>();
    for nilai in iter.flatten() {
        let Some(id) = nilai.get("id").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(service) = nilai.get("service").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let nama = nilai
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(id)
            .to_string();
        hasil.push(Kreator {
            situs,
            fav: nilai
                .get("favorited")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0),
            updated: nilai
                .get("updated")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0),
            service: service.to_string(),
            id: id.to_string(),
            nama,
        });
    }
    Ok(hasil)
}

fn dasar(situs: Situs) -> &'static str {
    match situs {
        Situs::Kemono => "https://kemono.cr",
        Situs::Paw => "https://pawchive.pw",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Perintah {
    Cari { page: usize, query: String },
    Post { situs: Situs, service: String, id: String, page: usize },
    Detail { situs: Situs, service: String, pemilik: String, post: String, mpage: usize },
    Berkas { situs: Situs, service: String, pemilik: String, post: String, idx: usize },
}

fn angka(nilai: &str) -> Result<usize, String> {
    nilai
        .trim()
        .parse()
        .map_err(|_| format!("angka tidak valid: {nilai}"))
}

fn argumen(args: &[String], i: usize, nama: &str) -> Result<String, String> {
    args.get(i)
        .filter(|v| !v.trim().is_empty())
        .map(|v| v.trim().to_string())
        .ok_or_else(|| format!("argumen `{nama}` kurang"))
}

fn parse_args(args: &[String]) -> Result<Perintah, String> {
    match args.first().map(String::as_str) {
        None => Ok(Perintah::Cari {
            page: 1,
            query: String::new(),
        }),
        Some("s") => {
            let page = angka(&argumen(args, 1, "halaman")?)?;
            let query = args.get(2..).unwrap_or_default().join(" ");
            Ok(Perintah::Cari { page, query })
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
            page: 1,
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

fn muat_cache(ctx: &Ctx) -> Option<String> {
    let lama = ctx.berkas().baca_teks(CACHE).ok();
    if matches!(&lama, Some(teks) if !basi(teks, sekarang())) {
        return lama;
    }
    match segarkan(ctx.http.as_ref(), ctx.berkas()) {
        Ok(()) => ctx.berkas().baca_teks(CACHE).ok(),
        Err(_) => lama,
    }
}

fn bantuan(prefix: &str) -> String {
    format!(
        "🔞 *ʟᴇᴀᴋs*\n\n\
         > Arsip post kemono.cr + pawchive.pw\n\n\
         *Format:*\n\
         > `{prefix}leaks <kreator>`\n\
         > `{prefix}leaks s <halaman> <kreator>`\n\n\
         *Sumber:* kemono.cr, pawchive.pw"
    )
}

fn kartu_cari(
    prefix: &str,
    query: &str,
    page: usize,
    hasil: &[Kreator],
    ada_next: bool,
) -> Reply {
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
            "id": format!("{prefix}leaks s {} {query}", page + 1),
        }));
    }
    let body = format!(
        "🔎 *ʟᴇᴀᴋs sᴇᴀʀᴄʜ*\n\
         📝 *Kueri:* {query}\n\
         📄 *Halaman:* {}\n\n\
         Pilih kreator di daftar bawah.",
        page + 1
    );
    let params = serde_json::json!({
        "title": format!("Pilih Kreator ({mulai}-{})", mulai + hasil.len().saturating_sub(1)),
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
            return Reply::text(format!("❌ *{e}*\n\n{}", bantuan(&ctx.prefix))).with_reaction("❌");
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
                return Reply::text(format!("❌ *Kreator tidak ditemukan:* {query}"))
                    .with_reaction("❌");
            }
            kartu_cari(&ctx.prefix, &query, page, &hasil, ada_next).with_reaction("🔍")
        }
        _ => Reply::text("❌ *Perintah belum didukung*"),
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
        assert!(matches!(parse_args(&[]), Ok(Perintah::Cari { page: 1, .. })));
        assert!(
            matches!(parse_args(&["mika".into()]), Ok(Perintah::Cari { query, .. }) if query == "mika")
        );
        assert!(matches!(
            parse_args(&["s".into(), "2".into(), "mika".into(), "art".into()]),
            Ok(Perintah::Cari { page: 2, query }) if query == "mika art"
        ));
        assert!(matches!(
            parse_args(&["c".into(), "p".into(), "patreon".into(), "7".into(), "3".into()]),
            Ok(Perintah::Post { page: 3, .. })
        ));
        assert!(parse_args(&["c".into(), "x".into(), "patreon".into(), "7".into(), "1".into()]).is_err());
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
    fn gabung_dedupe_pakai_updated_terbaru() {
        let hasil = gabung(vec![k(Situs::Kemono, "1", 10)], vec![k(Situs::Paw, "1", 20)]);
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
}
