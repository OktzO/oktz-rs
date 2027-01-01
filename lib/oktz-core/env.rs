use crate::error::{Error, Result};

/// Pembaca env + .env. Semua secret lewat sini, tidak ada hardcoded.
pub struct Env;

impl Env {
    pub fn load_dotenv() {
        // Cari `.env` dari cwd naik ke parent, seperti dotenvy dulu.
        // Variabel yang sudah ada di environment tidak ditimpa. `.env`
        // terdekat yang ada tapi gagal dibaca menghentikan pencarian,
        // supaya config parent tidak termuat diam-diam.
        let Ok(mut dir) = std::env::current_dir() else {
            return;
        };
        loop {
            let path = dir.join(".env");
            if path.is_file() {
                if let Ok(isi) = std::fs::read_to_string(&path) {
                    for (k, v) in parse_dotenv(&isi) {
                        if std::env::var_os(&k).is_none() {
                            // Sama seperti dotenvy: set_var unsafe di
                            // edition 2024. Umumnya no-op setelah panggilan
                            // pertama karena var sudah terisi.
                            unsafe { std::env::set_var(&k, &v) };
                        }
                    }
                }
                return;
            }
            if !dir.pop() {
                return;
            }
        }
    }

    pub fn get(key: &str) -> Option<String> {
        std::env::var(key).ok().filter(|v| !v.is_empty())
    }

    pub fn require(key: &str) -> Result<String> {
        Self::get(key).ok_or_else(|| Error::Env(format!("{key} wajib diisi")))
    }

    pub fn get_or(key: &str, default: &str) -> String {
        Self::get(key).unwrap_or_else(|| default.to_string())
    }

    pub fn require_u64(key: &str) -> Result<u64> {
        let raw = Self::require(key)?;
        raw.parse()
            .map_err(|_| Error::Config(format!("{key} bukan angka: {raw}")))
    }
}

/// Parser `.env` tangan pengganti dotenvy: `KEY=VALUE`, `export KEY=VALUE`,
/// kutip tunggal (literal) dan ganda (escape `\n \r \t \\ \" \$`, multi-baris
/// didukung), komentar `#`, komentar sebaris pada nilai tanpa kutip,
/// ekspansi `${VAR}`/`$VAR` dari environment dulu lalu definisi pertama
/// di berkas (yang menang saat dipasang). Escape tak dikenal mempertahankan
/// backslash-nya, jadi path Windows tidak rusak senyap.
fn parse_dotenv(isi: &str) -> Vec<(String, String)> {
    let isi = isi.strip_prefix('\u{feff}').unwrap_or(isi);
    let mut out: Vec<(String, String)> = Vec::new();
    let mut lines = isi.lines();
    while let Some(baris) = lines.next() {
        let mut baris = baris.trim().to_string();
        if baris.is_empty() || baris.starts_with('#') {
            continue;
        }
        if let Some(rest) = baris.strip_prefix("export") {
            if rest.starts_with(char::is_whitespace) {
                baris = rest.trim_start().to_string();
            }
        }
        let Some((key, raw)) = baris.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let mut key_chars = key.chars();
        let key_valid = key_chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && key_chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'));
        if !key_valid {
            continue;
        }
        let mut raw = raw.trim().to_string();
        // Nilai kutip ganda multi-baris: gabung sampai kutip penutup.
        if raw.starts_with('"') && !raw[1..].contains('"') {
            for lanjut in lines.by_ref() {
                raw.push('\n');
                raw.push_str(lanjut);
                if lanjut.contains('"') {
                    break;
                }
            }
        }
        let lookup = |name: &str, out: &Vec<(String, String)>| {
            std::env::var(name).ok().unwrap_or_else(|| {
                out.iter()
                    .find(|(k, _)| k == name)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default()
            })
        };
        let value = if let Some(rest) = raw.strip_prefix('\'') {
            rest.split('\'').next().unwrap_or_default().to_string()
        } else if let Some(rest) = raw.strip_prefix('"') {
            // Satu pass: `\$` literal, `$VAR` diekspansi, escape lain dikenal
            // diterjemahkan, escape tak dikenal mempertahankan backslash.
            let mut v = String::new();
            let mut chars = rest.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => match chars.next() {
                        Some('n') => v.push('\n'),
                        Some('r') => v.push('\r'),
                        Some('t') => v.push('\t'),
                        Some('\\') => v.push('\\'),
                        Some('"') => v.push('"'),
                        Some('$') => v.push('$'),
                        Some(other) => {
                            v.push('\\');
                            v.push(other);
                        }
                        None => v.push('\\'),
                    },
                    '$' => v.push_str(&expand_satu(&mut chars, &out, &lookup)),
                    _ => v.push(c),
                }
            }
            v
        } else if raw.starts_with('#') {
            String::new()
        } else {
            let tanpa_komentar = [" #", "\t#"]
                .iter()
                .filter_map(|p| raw.find(p))
                .min()
                .map_or(raw.as_str(), |i| raw[..i].trim_end());
            expand(tanpa_komentar, &out, &lookup)
        };
        out.push((key.to_string(), value));
    }
    out
}

fn expand_satu(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    out: &Vec<(String, String)>,
    lookup: &dyn Fn(&str, &Vec<(String, String)>) -> String,
) -> String {
    if chars.peek() == Some(&'{') {
        chars.next();
        let name: String = chars.by_ref().take_while(|&c| c != '}').collect();
        lookup(&name, out)
    } else {
        let mut name = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_ascii_alphanumeric() || c == '_' {
                name.push(c);
                chars.next();
            } else {
                break;
            }
        }
        if name.is_empty() {
            "$".to_string()
        } else {
            lookup(&name, out)
        }
    }
}

fn expand(
    s: &str,
    out: &Vec<(String, String)>,
    lookup: &dyn Fn(&str, &Vec<(String, String)>) -> String,
) -> String {
    let mut hasil = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '$' {
            hasil.push_str(&expand_satu(&mut chars, out, lookup));
        } else {
            hasil.push(c);
        }
    }
    hasil
}

#[cfg(test)]
mod tests {
    use super::*;

    // Env dibaca process-wide, jadi test serial (tanpa --test-threads) demi
    // tidak saling menimpa variabel yang sama.
    fn with_var(key: &str, val: Option<&str>, f: impl FnOnce()) {
        let prev = std::env::var(key).ok();
        // set_var/remove_var butuh unsafe di edition 2024.
        unsafe {
            match val {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        f();
        unsafe {
            match prev {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
    }

    #[test]
    fn get_returns_none_when_missing_or_empty() {
        with_var("OKTZ_TEST_VAR", None, || {
            assert_eq!(Env::get("OKTZ_TEST_VAR"), None);
        });
        with_var("OKTZ_TEST_VAR", Some(""), || {
            assert_eq!(Env::get("OKTZ_TEST_VAR"), None);
        });
    }

    #[test]
    fn require_errors_when_missing() {
        with_var("OKTZ_TEST_VAR", None, || {
            let e = Env::require("OKTZ_TEST_VAR").unwrap_err();
            assert!(matches!(e, Error::Env(_)));
        });
    }

    #[test]
    fn require_u64_parses() {
        with_var("OKTZ_TEST_NUM", Some("42"), || {
            assert_eq!(Env::require_u64("OKTZ_TEST_NUM").unwrap(), 42);
        });
    }

    #[test]
    fn get_or_falls_back() {
        with_var("OKTZ_TEST_VAR", None, || {
            assert_eq!(Env::get_or("OKTZ_TEST_VAR", "dflt"), "dflt");
        });
    }

    #[test]
    fn parse_dotenv_dasar_dan_komentar() {
        let v = parse_dotenv("# c\nA=1\nexport B=dua kata # komentar\nC=\nrusak\n=tanpa-key\n");
        assert_eq!(
            v,
            vec![
                ("A".into(), "1".into()),
                ("B".into(), "dua kata".into()),
                ("C".into(), "".into()),
            ]
        );
    }

    #[test]
    fn parse_dotenv_kutip_dan_ekspansi() {
        let v = parse_dotenv(
            "OKTZ_P_A=halo\nB='$OKTZ_P_A literal'\nC=\"$OKTZ_P_A dunia\\nbaru\"\nD=${OKTZ_P_A}-$OKTZ_P_A\nE=\"$TIDAK_ADA_XYZ\"\n",
        );
        assert_eq!(v[1].1, "$OKTZ_P_A literal");
        assert_eq!(v[2].1, "halo dunia\nbaru");
        assert_eq!(v[3].1, "halo-halo");
        assert_eq!(v[4].1, "");
    }

    #[test]
    fn parse_dotenv_bom_escape_dan_komentar_kosong() {
        let v = parse_dotenv(
            "\u{feff}A=1\nB=\"\\$A literal\"\nC=\"C:\\path\"\nD= #komentar\nE=#komentar\nF=2\t# c\n",
        );
        assert_eq!(v[0], ("A".into(), "1".into()));
        assert_eq!(v[1].1, "$A literal");
        assert_eq!(v[2].1, "C:\\path");
        assert_eq!(v[3].1, "");
        assert_eq!(v[4].1, "");
        assert_eq!(v[5].1, "2");
    }

    #[test]
    fn parse_dotenv_duplikat_dan_multibaris() {
        let v = parse_dotenv(
            "OKTZ_P_DUP=1\nOKTZ_P_DUP=2\nB=$OKTZ_P_DUP\nC=\"baris1\nbaris2\"\nD=sesudah\n",
        );
        assert_eq!(v[2].1, "1");
        assert_eq!(v[3].1, "baris1\nbaris2");
        assert_eq!(v[4], ("D".into(), "sesudah".into()));
    }
}
