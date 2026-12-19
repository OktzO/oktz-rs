//! Katalog HP GSMArena: pencarian, detail, daftar brand, dan daftar perangkat
//! per brand. Permintaan berupa GET polos dan HTML diurai dengan parser ringan.
//!
//! `search` dan `brand_devices` mengambil id perangkat dari atribut `href`
//! anchor tanpa suffix `.php`. `brands` membuang kemunculan pertama
//! `" devices"` dan semua angka dari nama, serta mengubah jumlah perangkat
//! menjadi angka atau `null` bila tidak bisa diparse. `brand_devices` mengikuti
//! tautan `a.prevnextbutton[title="Next page"]` dan berhenti bila halaman
//! berikutnya sudah pernah diambil.
#![allow(clippy::too_many_lines)]

use std::sync::{LazyLock, Mutex};

use oktz_plugin_api::{HttpCall, HttpError, HttpGet};
use serde_json::{Map, Value, json};

/// Prefix semua permintaan.
const BASE: &str = "https://www.gsmarena.com";

/// Cari perangkat berdasarkan query.
pub fn search(http: &dyn HttpGet, query: &str) -> Result<Value, HttpError> {
    let html = ambil(
        http,
        &format!("/results.php3?sQuickSearch=yes&sName={query}"),
    )?;
    let li = di_dalam(
        &html,
        &semua_elemen(&html, 0, html.len(), &|_, isi| punya_kelas(isi, "makers")),
        &|nama, _| nama.eq_ignore_ascii_case("li"),
    );

    let mut hasil: Vec<Value> = Vec::new();
    for e in li {
        let img = pertama_elemen(&html, e.isi_awal, e.isi_akhir, &|nama, _| {
            nama.eq_ignore_ascii_case("img")
        });
        let id = id_dari_a(&html, &e)?;
        let src = img.as_ref().and_then(|i| atribut(&i.isi_tag, "src"));
        let title = img.as_ref().and_then(|i| atribut(&i.isi_tag, "title"));
        let Some(span) = span_pertama(&html, &e) else {
            return Err(HttpError {
                message: "hasil pencarian tanpa elemen span".to_string(),
            });
        };
        // Pada hasil pencarian, <br> diganti spasi.
        let name = html_dalam(&html, &span)
            .split("<br>")
            .collect::<Vec<_>>()
            .join(" ");
        let mut o = Map::new();
        o.insert("id".to_string(), json!(id));
        o.insert("name".to_string(), json!(name));
        sisipkan_atribut(&mut o, "img", src);
        sisipkan_atribut(&mut o, "description", title);
        hasil.push(Value::Object(o));
    }
    Ok(Value::Array(hasil))
}

/// Ambil detail perangkat.
pub fn detail(http: &dyn HttpGet, device_id: &str) -> Result<Value, HttpError> {
    let html = ambil(http, &format!("/{device_id}.php"))?;

    // Delapan baris quickSpec selalu ada, termasuk yang nilainya kosong.
    let quick: Vec<Value> = [
        (
            "Display size",
            teks_selector(&html, &|nama, isi| {
                nama.eq_ignore_ascii_case("span")
                    && atribut_bernilai(isi, "data-spec", "displaysize-hl")
            }),
        ),
        (
            "Display resolution",
            teks_selector(&html, &|nama, isi| {
                nama.eq_ignore_ascii_case("div")
                    && atribut_bernilai(isi, "data-spec", "displayres-hl")
            }),
        ),
        (
            "Camera pixels",
            teks_selector(&html, &|_, isi| punya_kelas(isi, "accent-camera")),
        ),
        (
            "Video pixels",
            teks_selector(&html, &|nama, isi| {
                nama.eq_ignore_ascii_case("div")
                    && atribut_bernilai(isi, "data-spec", "videopixels-hl")
            }),
        ),
        (
            "RAM size",
            teks_selector(&html, &|_, isi| punya_kelas(isi, "accent-expansion")),
        ),
        (
            "Chipset",
            teks_selector(&html, &|nama, isi| {
                nama.eq_ignore_ascii_case("div") && atribut_bernilai(isi, "data-spec", "chipset-hl")
            }),
        ),
        (
            "Battery size",
            teks_selector(&html, &|_, isi| punya_kelas(isi, "accent-battery")),
        ),
        (
            "Battery type",
            teks_selector(&html, &|nama, isi| {
                nama.eq_ignore_ascii_case("div") && atribut_bernilai(isi, "data-spec", "battype-hl")
            }),
        ),
    ]
    .into_iter()
    .map(|(name, value)| json!({ "name": name, "value": value }))
    .collect();

    let mut detail_spec: Vec<Value> = Vec::new();
    for tabel in semua_di(&html, &|nama, _| nama.eq_ignore_ascii_case("table")) {
        let category = teks_semua(
            &html,
            &semua_elemen(&html, tabel.isi_awal, tabel.isi_akhir, &|nama, _| {
                nama.eq_ignore_ascii_case("th")
            }),
        );
        // Tabel tanpa `th` dilewati.
        if category.is_empty() {
            continue;
        }
        let mut spesifikasi: Vec<Value> = Vec::new();
        for tr in semua_elemen(&html, tabel.isi_awal, tabel.isi_akhir, &|nama, _| {
            nama.eq_ignore_ascii_case("tr")
        }) {
            // Gabungan teks td bertipe ttl dan nfo di dalam baris ini.
            spesifikasi.push(json!({
                "name": teks_td(&html, tr.isi_awal, tr.isi_akhir, "ttl"),
                "value": teks_td(&html, tr.isi_awal, tr.isi_akhir, "nfo"),
            }));
        }
        detail_spec.push(json!({ "category": category, "specifications": spesifikasi }));
    }

    // Ambil gambar di dalam anchor pada blok foto.
    let foto = semua_di(&html, &|_, isi| punya_kelas(isi, "specs-photo-main"))
        .iter()
        .flat_map(|d| {
            semua_elemen(&html, d.isi_awal, d.isi_akhir, &|nama, _| {
                nama.eq_ignore_ascii_case("a")
            })
        })
        .flat_map(|a| {
            semua_elemen(&html, a.isi_awal, a.isi_akhir, &|nama, _| {
                nama.eq_ignore_ascii_case("img")
            })
        })
        .next()
        .and_then(|i| atribut(&i.isi_tag, "src"));

    let mut o = Map::new();
    o.insert(
        "name".to_string(),
        json!(teks_selector(&html, &|_, isi| punya_kelas(
            isi,
            "specs-phone-name-title"
        ))),
    );
    sisipkan_atribut(&mut o, "img", foto);
    o.insert("detailSpec".to_string(), Value::Array(detail_spec));
    o.insert("quickSpec".to_string(), Value::Array(quick));
    Ok(Value::Object(o))
}

/// Ambil daftar brand dari halaman makers.
pub fn brands(http: &dyn HttpGet) -> Result<Value, HttpError> {
    let html = ambil(http, "/makers.php3")?;
    // Semua td di dalam tabel.
    let td = di_dalam(
        &html,
        &semua_elemen(&html, 0, html.len(), &|nama, _| {
            nama.eq_ignore_ascii_case("table")
        }),
        &|nama, _| nama.eq_ignore_ascii_case("td"),
    );

    let mut hasil: Vec<Value> = Vec::new();
    for e in td {
        let anchors = semua_elemen(&html, e.isi_awal, e.isi_akhir, &|nama, _| {
            nama.eq_ignore_ascii_case("a")
        });
        let Some(href) = anchors.first().and_then(|a| atribut(&a.isi_tag, "href")) else {
            return Err(HttpError {
                message: "brand tanpa anchor href".to_string(),
            });
        };
        let mut nama_brand: String = anchors
            .iter()
            .map(|a| teks_elemen(&html, a))
            .collect::<Vec<_>>()
            .concat();
        nama_brand = nama_brand.replacen(" devices", "", 1);
        let jumlah = span_pertama(&html, &e).and_then(|s| {
            let t = teks_elemen(&html, &s).replacen(" devices", "", 1);
            parse_jumlah(&t)
        });
        hasil.push(json!({
            "id": href.replacen(".php", "", 1),
            "name": nama_brand.chars().filter(|c| !c.is_ascii_digit()).collect::<String>(),
            "devices": jumlah.map_or(Value::Null, Value::from),
        }));
    }
    Ok(Value::Array(hasil))
}

/// Ambil semua perangkat untuk satu brand, mengikuti halaman berikutnya.
pub fn brand_devices(http: &dyn HttpGet, brand_id: &str) -> Result<Value, HttpError> {
    let mut halaman = brand_id.to_string();
    let mut sudah: Vec<String> = Vec::new();
    let mut hasil: Vec<Value> = Vec::new();
    loop {
        // Cegah loop bila tautan halaman berikutnya menunjuk halaman yang sama.
        if sudah.contains(&halaman) {
            break;
        }
        sudah.push(halaman.clone());
        let html = ambil(http, &format!("/{halaman}.php"))?;
        hasil.extend(perangkat(&html)?);
        match berikutnya(&html) {
            Some(next) => halaman = next,
            None => break,
        }
    }
    Ok(Value::Array(hasil))
}

/// Parse daftar perangkat dari HTML halaman brand.
fn perangkat(html: &str) -> Result<Vec<Value>, HttpError> {
    let li = di_dalam(
        html,
        &semua_elemen(html, 0, html.len(), &|_, isi| punya_kelas(isi, "makers")),
        &|nama, _| nama.eq_ignore_ascii_case("li"),
    );
    let mut hasil: Vec<Value> = Vec::new();
    for e in li {
        let img = pertama_elemen(html, e.isi_awal, e.isi_akhir, &|nama, _| {
            nama.eq_ignore_ascii_case("img")
        });
        let id = id_dari_a(html, &e)?;
        let src = img.as_ref().and_then(|i| atribut(&i.isi_tag, "src"));
        let title = img.as_ref().and_then(|i| atribut(&i.isi_tag, "title"));
        let mut o = Map::new();
        o.insert("id".to_string(), json!(id));
        o.insert(
            "name".to_string(),
            json!(
                span_pertama(html, &e)
                    .map(|s| teks_elemen(html, &s))
                    .unwrap_or_default()
            ),
        );
        sisipkan_atribut(&mut o, "img", src);
        sisipkan_atribut(&mut o, "description", title);
        hasil.push(Value::Object(o));
    }
    Ok(hasil)
}

/// Ambil nama halaman berikutnya tanpa `.php`; `None` bila tidak ada.
fn berikutnya(html: &str) -> Option<String> {
    let e = pertama_elemen(html, 0, html.len(), &|nama, isi| {
        nama.eq_ignore_ascii_case("a")
            && punya_kelas(isi, "prevnextbutton")
            && atribut(isi, "title").as_deref() == Some("Next page")
    })?;
    let href = atribut(&e.isi_tag, "href")?;
    if href.is_empty() {
        return None;
    }
    Some(href.replacen(".php", "", 1))
}

/// Ambil id perangkat dari anchor pertama tanpa suffix `.php`.
fn id_dari_a(html: &str, e: &Elemen) -> Result<String, HttpError> {
    let href = pertama_elemen(html, e.isi_awal, e.isi_akhir, &|nama, _| {
        nama.eq_ignore_ascii_case("a")
    })
    .and_then(|a| atribut(&a.isi_tag, "href"))
    .ok_or_else(|| HttpError {
        message: "perangkat tanpa anchor href".to_string(),
    })?;
    Ok(href.replacen(".php", "", 1))
}

/// Parse awalan angka dari teks jumlah perangkat.
fn parse_jumlah(teks: &str) -> Option<i64> {
    let s = teks.trim_start();
    let akhir = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    if akhir == 0 {
        return None;
    }
    s[..akhir].parse().ok()
}

/// Semua elemen yang cocok di seluruh dokumen.
fn semua_di(html: &str, cocok: &dyn Fn(&str, &str) -> bool) -> Vec<Elemen> {
    semua_elemen(html, 0, html.len(), cocok)
}

/// Gabungan teks semua elemen yang cocok di seluruh dokumen.
fn teks_selector(html: &str, cocok: &dyn Fn(&str, &str) -> bool) -> String {
    teks_semua(html, &semua_di(html, cocok))
}

/// Gabungan teks td dengan kelas tertentu di dalam rentang elemen.
fn teks_td(html: &str, dari: usize, sampai: usize, kelas: &str) -> String {
    teks_semua(
        html,
        &semua_elemen(html, dari, sampai, &|nama, isi| {
            nama.eq_ignore_ascii_case("td") && punya_kelas(isi, kelas)
        }),
    )
}

/// GET halaman pada path tertentu dan kembalikan teksnya.
fn ambil(http: &dyn HttpGet, jalur: &str) -> Result<String, HttpError> {
    Ok(http.call(&HttpCall::get(format!("{BASE}{jalur}")))?.text())
}

/// Sisipkan atribut hanya bila nilainya ada.
fn sisipkan_atribut(o: &mut Map<String, Value>, kunci: &str, nilai: Option<String>) {
    if let Some(v) = nilai {
        o.insert(kunci.to_string(), json!(v));
    }
}

// ── bedah HTML kecil ─────────────────────────────────────────────────────────

struct Elemen {
    /// Indeks setelah `>` pembuka.
    isi_awal: usize,
    /// Awal tag penutup (untuk tag kosong: sama dengan `isi_awal`).
    isi_akhir: usize,
    /// Teks di dalam `<` dan `>` pembuka.
    isi_tag: String,
}

/// Tag HTML yang tidak punya tag penutup.
const TAG_KOSONG: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

fn tag_berikut(html: &str, dari: usize) -> Option<(usize, usize, String, String)> {
    if dari >= html.len() {
        return None;
    }
    let lt = html[dari..].find('<')?;
    let awal = dari + lt;
    let gt = html[awal..].find('>')?;
    let isi_awal = awal + gt + 1;
    let isi_tag = html[awal + 1..isi_awal - 1].to_string();
    let nama = isi_tag
        .trim_start_matches('/')
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect::<String>();
    Some((awal, isi_awal, nama, isi_tag))
}

/// Indeks setelah tag penutup yang berpasangan dengan pembuka di `awal`.
fn akhir_elemen(html: &str, awal: usize, nama: &str) -> usize {
    let mut depth = 0usize;
    let mut i = awal;
    while let Some((_, isi_awal, n, isi)) = tag_berikut(html, i) {
        if n.eq_ignore_ascii_case(nama) {
            if isi.starts_with('/') {
                if depth <= 1 {
                    return isi_awal;
                }
                depth -= 1;
            } else if !isi.ends_with('/') {
                depth += 1;
            }
        }
        i = isi_awal;
    }
    html.len()
}

fn buat_elemen(html: &str, awal: usize, isi_awal: usize, nama: &str, isi_tag: String) -> Elemen {
    let kosong = isi_tag.ends_with('/') || TAG_KOSONG.iter().any(|t| nama.eq_ignore_ascii_case(t));
    let isi_akhir = if kosong {
        isi_awal
    } else {
        let a = akhir_elemen(html, awal, nama);
        html[isi_awal..a]
            .rfind('<')
            .map(|p| isi_awal + p)
            .unwrap_or(a)
    };
    Elemen {
        isi_awal,
        isi_akhir,
        isi_tag,
    }
}

/// Nilai atribut dari teks tag; entitas HTML didekode.
fn atribut(tag: &str, nama: &str) -> Option<String> {
    static CACHE: LazyLock<Mutex<std::collections::HashMap<String, regex::Regex>>> =
        LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));
    let pola = format!(
        r#"(?i)(?:^|[\s"']){}\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s/>]+))"#,
        regex::escape(nama)
    );
    let re = {
        let mut cache = CACHE.lock().unwrap();
        cache
            .entry(pola.clone())
            .or_insert_with(|| regex::Regex::new(&pola).unwrap())
            .clone()
    };
    let c = re.captures(tag)?;
    let nilai = c.get(1).or_else(|| c.get(2)).or_else(|| c.get(3))?;
    Some(crate::common::decode_entitas(nilai.as_str()))
}

fn punya_kelas(tag: &str, kelas: &str) -> bool {
    atribut(tag, "class")
        .map(|c| c.split_whitespace().any(|k| k == kelas))
        .unwrap_or(false)
}

/// Cocokkan nilai atribut tertentu tanpa operator selector.
fn atribut_bernilai(tag: &str, nama: &str, nilai: &str) -> bool {
    atribut(tag, nama).as_deref() == Some(nilai)
}

/// Semua elemen yang cocok di `[dari, sampai)`, termasuk yang bersarang.
fn semua_elemen(
    html: &str,
    dari: usize,
    sampai: usize,
    cocok: &dyn Fn(&str, &str) -> bool,
) -> Vec<Elemen> {
    let mut out = Vec::new();
    let mut i = dari;
    while let Some((awal, isi_awal, nama, isi_tag)) = tag_berikut(html, i) {
        if awal >= sampai {
            break;
        }
        if !nama.is_empty()
            && !isi_tag.starts_with('/')
            && !isi_tag.starts_with('!')
            && cocok(&nama, &isi_tag)
        {
            out.push(buat_elemen(html, awal, isi_awal, &nama, isi_tag));
        }
        i = isi_awal;
    }
    out
}

fn pertama_elemen(
    html: &str,
    dari: usize,
    sampai: usize,
    cocok: &dyn Fn(&str, &str) -> bool,
) -> Option<Elemen> {
    semua_elemen(html, dari, sampai, cocok).into_iter().next()
}

/// Gabungan hasil pencarian di dalam tiap elemen induk.
fn di_dalam(html: &str, induk: &[Elemen], cocok: &dyn Fn(&str, &str) -> bool) -> Vec<Elemen> {
    induk
        .iter()
        .flat_map(|p| semua_elemen(html, p.isi_awal, p.isi_akhir, cocok))
        .collect()
}

fn span_pertama(html: &str, e: &Elemen) -> Option<Elemen> {
    pertama_elemen(html, e.isi_awal, e.isi_akhir, &|nama, _| {
        nama.eq_ignore_ascii_case("span")
    })
}

/// HTML di dalam elemen apa adanya.
fn html_dalam(html: &str, e: &Elemen) -> String {
    html.get(e.isi_awal..e.isi_akhir)
        .unwrap_or_default()
        .to_string()
}

/// Buang tag, dekode entitas, lalu gabungkan semua teks yang cocok.
fn teks_semua(html: &str, daftar: &[Elemen]) -> String {
    daftar.iter().map(|e| teks_elemen(html, e)).collect()
}

fn teks_elemen(html: &str, e: &Elemen) -> String {
    let dalam = html.get(e.isi_awal..e.isi_akhir).unwrap_or("");
    crate::common::decode_entitas(&buang_tag(dalam))
}

fn buang_tag(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut dalam = false;
    for c in s.chars() {
        match c {
            '<' => dalam = true,
            '>' => dalam = false,
            _ if !dalam => out.push(c),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Arc;

    /// Stub `HttpGet` berantrean: balasan diberikan berurutan, satu per
    /// permintaan; habisnya antrean dibalas dengan body kosong.
    #[derive(Debug)]
    struct StubHttp {
        permintaan: Mutex<Vec<HttpCall>>,
        balasan: Mutex<VecDeque<String>>,
        gagal: Option<String>,
    }

    impl HttpGet for StubHttp {
        fn get(&self, _url: &str) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("semua lewat HttpCall::call")
        }
        fn post_json(
            &self,
            _url: &str,
            _body: &Value,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini hanya GET")
        }
        fn post_form(
            &self,
            _url: &str,
            _form: &str,
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini hanya GET")
        }
        fn post_multipart(
            &self,
            _url: &str,
            _parts: &[(&str, oktz_plugin_api::HttpBody)],
        ) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            unreachable!("scraper ini hanya GET")
        }
        fn call(&self, req: &HttpCall) -> Result<oktz_plugin_api::HttpResponse, HttpError> {
            self.permintaan.lock().unwrap().push(req.clone());
            if let Some(pesan) = &self.gagal {
                return Err(HttpError {
                    message: pesan.clone(),
                });
            }
            let body = self.balasan.lock().unwrap().pop_front().unwrap_or_default();
            Ok(oktz_plugin_api::HttpResponse {
                status: 200,
                body: oktz_plugin_api::HttpBody::Bytes {
                    data: Arc::from(body.into_bytes()),
                    mimetype: None,
                },
                headers: Vec::new(),
            })
        }
    }

    fn stub(daftar: &[&str]) -> StubHttp {
        StubHttp {
            permintaan: Mutex::new(Vec::new()),
            // Urutan respons harus sama dengan urutan permintaan: `pop_front`
            // mengambil yang paling depan, jadi JANGAN dibalik.
            balasan: Mutex::new(daftar.iter().map(|s| s.to_string()).collect()),
            gagal: None,
        }
    }

    fn gagal(pesan: &str) -> StubHttp {
        StubHttp {
            permintaan: Mutex::new(Vec::new()),
            balasan: Mutex::new(VecDeque::new()),
            gagal: Some(pesan.to_string()),
        }
    }

    const HALAMAN_CARI: &str = r#"<div class="makers"><ul>
  <li>
    <a href="samsung_galaxy_s24-12345.php"><img src="//f/1.jpg" title="Flagship 2024"></a>
    <span>Samsung Galaxy S24<br>Ultra 2024</span>
  </li>
  <li>
    <a href="samsung_galaxy_a55-12399.php"><img src="//f/2.jpg" title="Mid range"></a>
    <span>Samsung Galaxy A55<br>5G</span>
  </li>
</ul></div>"#;

    #[test]
    fn search_membaca_id_nama_gambar_dan_deskripsi() {
        let http = stub(&[HALAMAN_CARI]);
        let hasil = search(&http, "galaxy s24").unwrap();
        let arr = hasil.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["id"], "samsung_galaxy_s24-12345");
        // `<br>` menjadi spasi.
        assert_eq!(arr[0]["name"], "Samsung Galaxy S24 Ultra 2024");
        assert_eq!(arr[0]["img"], "//f/1.jpg");
        assert_eq!(arr[0]["description"], "Flagship 2024");
        assert_eq!(arr[1]["name"], "Samsung Galaxy A55 5G");
        assert_eq!(arr[1]["id"], "samsung_galaxy_a55-12399");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].method, oktz_plugin_api::HttpMethod::Get);
        assert_eq!(
            p[0].url,
            "https://www.gsmarena.com/results.php3?sQuickSearch=yes&sName=galaxy s24"
        );
        assert!(p[0].headers.is_empty(), "tanpa header khusus");
        assert!(p[0].body.is_none());
    }

    #[test]
    fn search_halaman_kosong_memberi_array_kosong() {
        let http = stub(&["<html><body>Tidak ada</body></html>"]);
        assert_eq!(search(&http, "zzz").unwrap(), json!([]));
    }

    #[test]
    fn search_tanpa_anchor_melempar_error() {
        let http = stub(&[r#"<div class="makers"><ul><li><span>x</span></li></ul></div>"#]);
        let err = search(&http, "x").unwrap_err();
        assert_eq!(err.message, "perangkat tanpa anchor href");
    }

    #[test]
    fn search_tanpa_span_melempar_error() {
        let http = stub(&[r#"<div class="makers"><ul><li><a href="x.php">x</a></li></ul></div>"#]);
        let err = search(&http, "x").unwrap_err();
        assert_eq!(err.message, "hasil pencarian tanpa elemen span");
    }

    #[test]
    fn brands_membaca_tabel_dan_membuang_angka_dari_nama() {
        let http = stub(&[r#"<table><tr>
  <td><a href="samsung.php">Samsung devices</a><span>1234 devices</span></td>
  <td><a href="xiaomi.php">Xiaomi  devices</a><span>abc devices</span></td>
</tr></table>"#]);
        let hasil = brands(&http).unwrap();
        let arr = hasil.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["id"], "samsung");
        // Kemunculan pertama " devices" dibuang dan semua angka dibuang dari nama.
        assert_eq!(arr[0]["name"], "Samsung");
        assert_eq!(arr[0]["devices"], 1234);
        assert_eq!(arr[1]["name"], "Xiaomi ");
        // Jumlah yang tidak bisa diparse menjadi `null`.
        assert_eq!(arr[1]["devices"], Value::Null);

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p[0].url, "https://www.gsmarena.com/makers.php3");
    }

    #[test]
    fn brand_devices_mengikuti_halaman_berikutnya() {
        let halaman1 = r#"<div class="makers"><ul>
  <li><a href="samsung_galaxy_s24-1.php"><img src="//f/1.jpg" title="S24"></a><span>S24</span></li>
</ul></div>
<a class="prevnextbutton" title="Next page" href="samsung-phones-2.php">Next</a>"#;
        let halaman2 = r#"<div class="makers"><ul>
  <li><a href="samsung_galaxy_a55-2.php"><img src="//f/2.jpg" title="A55"></a><span>A55</span></li>
</ul></div>"#;
        let http = stub(&[halaman1, halaman2]);
        let hasil = brand_devices(&http, "samsung").unwrap();
        let arr = hasil.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["id"], "samsung_galaxy_s24-1");
        assert_eq!(arr[1]["id"], "samsung_galaxy_a55-2");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].url, "https://www.gsmarena.com/samsung.php");
        assert_eq!(p[1].url, "https://www.gsmarena.com/samsung-phones-2.php");
    }

    #[test]
    fn brand_devices_berhenti_kalau_tautan_halaman_berputar() {
        // Tautan yang menunjuk halaman sama tidak diikuti lagi.
        let halaman = r#"<div class="makers"><ul></ul></div>
<a class="prevnextbutton" title="Next page" href="samsung.php">Next</a>"#;
        let http = stub(&[halaman, halaman]);
        assert_eq!(brand_devices(&http, "samsung").unwrap(), json!([]));
        assert_eq!(http.permintaan.lock().unwrap().len(), 1);
    }

    const HALAMAN_DETAIL: &str = r#"<div class="specs-phone-name-title">Samsung Galaxy S24</div>
<div class="specs-photo-main"><a href="samsung_galaxy_s24-1.php"><img src="//f/d.jpg"></a></div>
<span data-spec="displaysize-hl">6.2 inches</span>
<div data-spec="displayres-hl">1080 x 2340</div>
<div class="accent-camera">200 MP</div>
<div data-spec="videopixels-hl">8K</div>
<div class="accent-expansion">8GB/12GB</div>
<div data-spec="chipset-hl">Exynos 2400</div>
<div class="accent-battery">4000 mAh</div>
<div data-spec="battype-hl">Li-Ion</div>
<table>
  <tr><th>Body</th></tr>
  <tr><td class="ttl">Dimensions</td><td class="nfo">147 x 70 x 7.9 mm</td></tr>
</table>
<table>
  <tr><td class="ttl">Tampa kamera</td><td class="nfo">Tidak ada</td></tr>
</table>"#;

    #[test]
    fn detail_membaca_nama_foto_ringkas_dan_spesifikasi() {
        let http = stub(&[HALAMAN_DETAIL]);
        let hasil = detail(&http, "samsung_galaxy_s24-1").unwrap();
        assert_eq!(hasil["name"], "Samsung Galaxy S24");
        assert_eq!(hasil["img"], "//f/d.jpg");

        let quick = hasil["quickSpec"].as_array().unwrap();
        assert_eq!(quick.len(), 8);
        assert_eq!(quick[0]["name"], "Display size");
        assert_eq!(quick[0]["value"], "6.2 inches");
        assert_eq!(quick[1]["value"], "1080 x 2340");
        assert_eq!(quick[2]["value"], "200 MP");
        assert_eq!(quick[3]["value"], "8K");
        assert_eq!(quick[4]["value"], "8GB/12GB");
        assert_eq!(quick[5]["value"], "Exynos 2400");
        assert_eq!(quick[6]["value"], "4000 mAh");
        assert_eq!(quick[7]["value"], "Li-Ion");

        // Tabel tanpa `th` dilewati.
        let spec = hasil["detailSpec"].as_array().unwrap();
        assert_eq!(spec.len(), 1);
        assert_eq!(spec[0]["category"], "Body");
        // Setiap `tr` dihitung, termasuk baris `th` yang tidak punya td.
        let rows = spec[0]["specifications"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["name"], "");
        assert_eq!(rows[1]["name"], "Dimensions");
        assert_eq!(rows[1]["value"], "147 x 70 x 7.9 mm");

        let p = http.permintaan.lock().unwrap();
        assert_eq!(
            p[0].url,
            "https://www.gsmarena.com/samsung_galaxy_s24-1.php"
        );
    }

    #[test]
    fn detail_tanpa_foto_tidak_menghasilkan_kunci_img() {
        let http = stub(&[r#"<div class="specs-phone-name-title">X</div>"#]);
        let hasil = detail(&http, "x").unwrap();
        assert!(
            hasil.get("img").is_none(),
            "atribut tidak ada tidak ikut JSON"
        );
        assert_eq!(hasil["quickSpec"].as_array().unwrap().len(), 8);
        assert_eq!(hasil["detailSpec"], json!([]));
    }

    #[test]
    fn kegagalan_transport_diteruskan_persis() {
        let err = search(&gagal("HTTP 503"), "x").unwrap_err();
        assert_eq!(err.message, "HTTP 503");
    }
}
