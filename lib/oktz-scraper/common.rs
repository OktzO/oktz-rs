//! Helper yang dipakai lebih dari satu scraper.
//!
//! Isi sengaja kecil: semua yang cuma dipakai satu modul tinggal privat di
//! modul itu. Fungsi di sini hanya yang benar-benar berulang.

use serde_json::Value;

/// Ambil nilai bertingkat dengan jalur bertitik, `None` kalau tidak ada.
pub fn field<'a>(data: &'a Value, jalur: &str) -> Option<&'a Value> {
    let mut cur = data;
    for bagian in jalur.split('.') {
        cur = cur.get(bagian)?;
    }
    Some(cur)
}

/// `data.<jalur>` sebagai `String`; `None` kalau bukan string.
pub fn teks<'a>(data: &'a Value, jalur: &str) -> Option<&'a str> {
    field(data, jalur).and_then(Value::as_str)
}

/// Ambil string pada jalur bertitik, atau `bawaan` kalau tidak ada.
pub fn teks_atau(data: &Value, jalur: &str, bawaan: &str) -> String {
    teks(data, jalur).unwrap_or(bawaan).to_string()
}

/// Nilai JSON dianggap benar bila bukan `null`, `false`, nol, atau string
/// kosong; array dan objek selalu dianggap benar.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Parse angka dari nilai JSON. String dibaca sampai karakter non-digit
/// pertama setelah spasi di depan; `None` bila tidak ada angka.
pub fn parse_int_js(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(_) | Value::Null => None,
        Value::String(s) => {
            let s = s.trim_start();
            let mut akhir = 0;
            let bytes = s.as_bytes();
            let mulai = match bytes.first() {
                Some(b'+') | Some(b'-') => {
                    akhir = 1;
                    0
                }
                _ => 0,
            };
            while akhir < s.len() && bytes[akhir].is_ascii_digit() {
                akhir += 1;
            }
            if akhir == mulai {
                return None;
            }
            s[..akhir].parse::<f64>().ok()
        }
        Value::Array(_) | Value::Object(_) => None,
    }
}

/// Encode komponen URL: spasi menjadi `%20` dan `!'()*-._~` dibiarkan apa
/// adanya. Berbeda dari form-urlencoded yang memakai `+` untuk spasi.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric()
            || matches!(c, '-' | '_' | '.' | '!' | '~' | '*' | '\'' | '(' | ')')
        {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Ambil hostname dari URL http/https; `None` bila skema/host tidak valid.
///
/// Logika yang sama dengan `host_dari` di plugin `common` — scraper tidak
/// bisa memakai helper plugin, jadi salinannya tinggal di sini. Pencocokan
/// platform harus lewat host ini, bukan `contains` pada seluruh URL:
/// `notinstagram.com` dan `evil.com/?u=instagram.com` bukan Instagram.
pub fn host_dari(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    let host = match authority.split_once(':') {
        Some((h, _port)) => h,
        None => authority,
    };
    // FQDN sah boleh berujung titik (`instagram.com.`); label kosong
    // (`.instagram.com`, `a..b`) bukan host yang sah.
    let host = host.trim_end_matches('.');
    if host.is_empty() || host.split('.').any(|label| label.is_empty()) {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

/// Apakah `host` adalah `domain` atau subdomainnya.
pub fn host_cocok(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|sisa| sisa.ends_with('.'))
}

/// Decode entitas HTML yang lazim muncul di halaman situs target. Entitas di
/// luar daftar dikenal dibiarkan apa adanya.
pub fn decode_entitas(teks: &str) -> String {
    let mut out = String::with_capacity(teks.len());
    let mut sisa = teks;
    while let Some(pos) = sisa.find('&') {
        out.push_str(&sisa[..pos]);
        let ekor = &sisa[pos..];
        let Some(akhir) = ekor.find(';') else {
            out.push_str(ekor);
            return out;
        };
        // Entitas yang sah selalu pendek. `&` liar di teks (mis. query string
        // tanpa titik koma) tidak boleh menelan paruh halaman.
        if akhir > 12 {
            out.push('&');
            sisa = &ekor[1..];
            continue;
        }
        let kandidat = &ekor[..=akhir];
        match entitas(kandidat) {
            Some(ganti) => out.push_str(&ganti),
            None => out.push_str(kandidat),
        }
        sisa = &ekor[akhir + 1..];
    }
    out.push_str(sisa);
    out
}

/// Ubah nama entitas menjadi teksnya. Entitas numerik desimal dan heksadesimal
/// didukung; code point di luar Unicode dibiarkan apa adanya.
fn entitas(kode: &str) -> Option<String> {
    let ganti = match kode {
        "&amp;" => "&",
        "&lt;" => "<",
        "&gt;" => ">",
        "&quot;" => "\"",
        "&#39;" | "&apos;" | "&#x27;" => "'",
        "&nbsp;" => " ",
        "&#x2F;" | "&#47;" => "/",
        "&hellip;" => "\u{2026}",
        "&mdash;" => "\u{2014}",
        "&ndash;" => "\u{2013}",
        _ => {
            if let Some(sisa) = kode.strip_prefix("&#x").and_then(|s| s.strip_suffix(';')) {
                return u32::from_str_radix(sisa, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string());
            }
            if let Some(sisa) = kode.strip_prefix("&#").and_then(|s| s.strip_suffix(';')) {
                return sisa
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string());
            }
            return None;
        }
    };
    Some(ganti.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn field_dan_teks_mengikuti_jalur_titik() {
        let v = json!({"a": {"b": {"c": "x"}}, "angka": 3});
        assert_eq!(teks(&v, "a.b.c"), Some("x"));
        assert_eq!(teks(&v, "a.b"), None, "bukan string");
        assert_eq!(field(&v, "angka").and_then(Value::as_i64), Some(3));
        assert_eq!(teks(&v, "a.tidak.ada"), None);
        assert_eq!(teks_atau(&v, "hilang", "kosong"), "kosong");
    }

    #[test]
    fn decode_entitas_mengurai_bentuk_yang_dipakai_situs() {
        assert_eq!(decode_entitas("a &amp; b"), "a & b");
        assert_eq!(decode_entitas("&lt;b&gt;tebal&lt;/b&gt;"), "<b>tebal</b>");
        assert_eq!(decode_entitas("rahasia &#39;x&#39;"), "rahasia 'x'");
        assert_eq!(decode_entitas("&#x2F;path"), "/path");
        // Titik koma hilang: entitas liar dibiarkan utuh, bukan ditelan.
        assert_eq!(
            decode_entitas("nilai &amp walau aneh"),
            "nilai &amp walau aneh"
        );
        assert_eq!(
            decode_entitas("url?a=1&b=2 panjang sekali"),
            "url?a=1&b=2 panjang sekali"
        );
    }

    #[test]
    fn truthy_mengikuti_kebenaran_nilai_json() {
        assert!(truthy(&json!(1)));
        assert!(truthy(&json!("x")));
        assert!(truthy(&json!([])));
        assert!(!truthy(&json!(0)));
        assert!(!truthy(&json!("")));
        assert!(!truthy(&json!(null)));
        assert!(!truthy(&json!(false)));
    }

    #[test]
    fn parse_int_js_membaca_awalan_angka() {
        assert_eq!(parse_int_js(&json!("720p")), Some(720.0));
        assert_eq!(parse_int_js(&json!(" 1080")), Some(1080.0));
        assert_eq!(parse_int_js(&json!(3.9)), Some(3.9), "angka tidak dipotong");
        assert_eq!(parse_int_js(&json!("abc")), None);
        assert_eq!(parse_int_js(&json!(null)), None);
        assert_eq!(parse_int_js(&json!("-12px")), Some(-12.0));
    }

    #[test]
    fn host_dari_dan_host_cocok_per_label() {
        assert_eq!(
            host_dari("HTTPS://WWW.Instagram.com:443/p/x?y=1").as_deref(),
            Some("www.instagram.com")
        );
        assert_eq!(host_dari("ftp://instagram.com/x"), None);
        assert_eq!(host_dari("instagram.com/x"), None);
        assert!(host_cocok("www.instagram.com", "instagram.com"));
        assert!(host_cocok("instagram.com", "instagram.com"));
        assert!(!host_cocok("notinstagram.com", "instagram.com"));
        assert!(!host_cocok("instagram.com.evil.com", "instagram.com"));
        assert!(!host_cocok("max.com", "x.com"));
        assert_eq!(
            host_dari("https://instagram.com./p/x").as_deref(),
            Some("instagram.com")
        );
        assert_eq!(host_dari("https://.instagram.com/p/x"), None);
    }

    #[test]
    fn encode_uri_component_spasi_jadi_persen20() {
        assert_eq!(encode_uri_component("a b"), "a%20b");
        assert_eq!(
            encode_uri_component("https://x/y?a=1&b=2"),
            "https%3A%2F%2Fx%2Fy%3Fa%3D1%26b%3D2"
        );
        // Karakter yang dipertahankan encoder komponen URL.
        assert_eq!(encode_uri_component("!'()*-._~"), "!'()*-._~");
    }
}
