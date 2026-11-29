//! Redaksi nilai yang boleh masuk log/panel: kode pairing, nomor, token, dan
//! isi pesan penuh tidak pernah dicetak apa adanya.

const PANJANG_MAKS: usize = 160;
const TOPENG: &str = "[redacted]";

pub fn redaksi_kode(_kode: &str) -> String {
    TOPENG.to_string()
}

pub fn redaksi_log(isi: &str) -> String {
    let mut hasil = String::with_capacity(isi.len().min(PANJANG_MAKS * 2));
    let mut it = isi.chars().peekable();
    while let Some(c) = it.next() {
        if c.is_ascii_digit() {
            let mut run = String::from(c);
            let mut jumlah_angka = 1;
            while let Some(&n) = it.peek() {
                if n.is_ascii_digit() || n == '-' || n == ' ' {
                    run.push(n);
                    if n.is_ascii_digit() {
                        jumlah_angka += 1;
                    }
                    it.next();
                } else {
                    break;
                }
            }
            if jumlah_angka >= 6 {
                hasil.push_str(TOPENG);
            } else {
                hasil.push_str(&run);
            }
        } else if c.is_ascii_alphabetic() {
            let mut kata = String::from(c);
            while let Some(&n) = it.peek() {
                if n.is_ascii_alphanumeric() {
                    kata.push(n);
                    it.next();
                } else {
                    break;
                }
            }
            if kata.len() >= 8 && kata.bytes().any(|b| b.is_ascii_digit()) {
                hasil.push_str(TOPENG);
            } else {
                hasil.push_str(&kata);
            }
        } else {
            hasil.push(c);
        }
    }
    if hasil.chars().count() > PANJANG_MAKS {
        let pendek: String = hasil.chars().take(PANJANG_MAKS - 1).collect();
        format!("{pendek}…")
    } else {
        hasil
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kode_pairing_tidak_bocor_ke_log() {
        for kode in ["1234 5678", "ABCD12EF", "token=sk-abc123xyz"] {
            let out = redaksi_log(&format!("pairing {kode} berhasil"));
            assert!(!out.contains("1234 5678"), "{out}");
            assert!(!out.contains("ABCD12EF"), "{out}");
            assert!(!out.contains("sk-abc123xyz"), "{out}");
        }
    }

    #[test]
    fn kode_pairing_tanpa_digit_tetap_disensor() {
        for kode in ["ABCDEFGH", "1234 5678", "HJKLMNPQ"] {
            let out = redaksi_kode(kode);
            assert!(!out.contains(kode), "{kode} → {out}");
            assert_eq!(out, TOPENG);
        }
    }

    #[test]
    fn isi_pesan_panjang_dipotong() {
        let isi = format!("halo {}", "x".repeat(400));
        let out = redaksi_log(&isi);
        assert!(out.chars().count() <= 160, "{}", out.chars().count());
        assert!(
            !out.contains(&"x".repeat(200)),
            "body penuh tidak boleh masuk log"
        );
    }

    #[test]
    fn pesan_biasa_tidak_diubah() {
        assert_eq!(redaksi_log("halo dunia"), "halo dunia");
    }
}
