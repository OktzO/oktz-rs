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
use oktz_plugin_api::{HttpGet, HttpCall};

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
