//! Teks welcome/goodbye grup dan substitusi placeholder untuk template kustom.
//!
//! `salam` memilih sapaan berdasarkan jam lokal. Daftar greeting, quote, emoji,
//! dan header dipilih acak oleh pemanggil lewat seed `acak`. Tanggal, jam, dan
//! nama hari sudah diformat pemanggil supaya modul ini tidak membaca jam sistem.
//! Media, kartu, dan upload ditangani lapisan pipeline di luar modul ini.

use oktz_core::i18n::{self, DEFAULT_LANG, keys::pipeline as kp};

/// Konteks teks untuk satu peserta yang baru masuk/keluar.
#[derive(Debug, Clone, Copy)]
pub struct KonteksPesan<'a> {
    /// Nomor peserta tanpa akhiran JID.
    pub nomor: &'a str,
    pub nama_grup: &'a str,
    /// Deskripsi grup; `None` kalau tidak ada.
    pub deskripsi: Option<&'a str>,
    pub jumlah_member: usize,
    /// Nomor owner grup; string kosong membuat `{owner}` menjadi "Admin".
    pub owner_grup: &'a str,
    pub prefix: &'a str,
    pub bot_nama: &'a str,
    /// Sudah diformat pemanggil, mis. `DD/MM/YYYY`.
    pub tanggal: &'a str,
    /// Sudah diformat pemanggil, mis. `HH:mm`.
    pub jam: &'a str,
    /// Sudah diformat pemanggil, mis. nama hari Indonesia.
    pub hari: &'a str,
}

/// Sapaan welcome yang dipilih acak.
const GREETING: [&str; 7] = kp::WELCOME_GREETING;

/// Kutipan/tips welcome yang dipilih acak.
const QUOTE_WELCOME: [&str; 6] = kp::WELCOME_QUOTE;

/// Emoji welcome yang dipilih acak.
const EMOJI_WELCOME: [&str; 7] = ["🎐", "🌸", "✨", "💫", "🪸", "🔥", "💖"];

/// Header welcome yang dipilih acak.
const HEADER_WELCOME: [&str; 4] = kp::WELCOME_HEADER;

/// Sapaan perpisahan yang dipilih acak.
const FAREWELL: [&str; 7] = kp::GOODBYE_FAREWELL;

/// Kutipan perpisahan yang dipilih acak.
const QUOTE_GOODBYE: [&str; 6] = kp::GOODBYE_QUOTE;

/// Emoji perpisahan yang dipilih acak.
const EMOJI_GOODBYE: [&str; 6] = ["🌙", "👋", "🥀", "💫", "😢", "🤍"];

/// Header perpisahan yang dipilih acak.
const HEADER_GOODBYE: [&str; 4] = kp::GOODBYE_HEADER;

/// Sapaan sesuai jam lokal; jam di luar 0..23 dianggap malam.
pub fn salam(jam: u32) -> String {
    salam_lang(DEFAULT_LANG, jam)
}

pub fn salam_lang(lang: &str, jam: u32) -> String {
    let kunci = if (4..10).contains(&jam) {
        kp::SALAM_PAGI
    } else if (10..15).contains(&jam) {
        kp::SALAM_SIANG
    } else if (15..18).contains(&jam) {
        kp::SALAM_SORE
    } else {
        kp::SALAM_MALAM
    };
    i18n::text(lang, kunci).to_string()
}

/// Pesan welcome lengkap (bentuk teks/type 1), `custom` = groupData.welcomeMsg.
pub fn welcome(custom: Option<&str>, k: &KonteksPesan<'_>, acak: u64) -> String {
    welcome_lang(DEFAULT_LANG, custom, k, acak)
}

pub fn welcome_lang(lang: &str, custom: Option<&str>, k: &KonteksPesan<'_>, acak: u64) -> String {
    if let Some(c) = custom
        && !c.is_empty()
    {
        return ganti_placeholder_lang(c, k, lang);
    }

    let greeting = pilih(&GREETING, acak, 0);
    let quote = pilih(&QUOTE_WELCOME, acak, 1);
    let emoji = pilih(&EMOJI_WELCOME, acak, 2);
    let header = pilih(&HEADER_WELCOME, acak, 3);
    susun_welcome(lang, greeting, quote, emoji, header, k)
}

/// Susun teks welcome default dari pilihan yang sudah ditentukan.
fn susun_welcome(
    lang: &str,
    greeting: &'static str,
    quote: &'static str,
    emoji: &str,
    header: &'static str,
    k: &KonteksPesan<'_>,
) -> String {
    let nama = nama_tampilan(k.nomor);
    let member = k.jumlah_member.to_string();
    let mut msg = i18n::fill(
        &i18n::text(lang, kp::WELCOME_BODY),
        &[
            ("header", &i18n::text(lang, header)),
            ("emoji", emoji),
            ("greeting", &i18n::text(lang, greeting)),
            ("user", nama),
            ("group", k.nama_grup),
            ("member", &member),
            ("date", k.tanggal),
        ],
    );

    if let Some(d) = k.deskripsi.filter(|d| !d.is_empty()) {
        msg.push_str(&i18n::fill(
            &i18n::text(lang, kp::WELCOME_DESC),
            &[("desc", &potong_120(d))],
        ));
    }

    msg.push_str(&i18n::fill(
        &i18n::text(lang, kp::WELCOME_TIPS),
        &[("quote", &i18n::text(lang, quote))],
    ));
    msg
}

/// Pesan goodbye lengkap (bentuk teks), `custom` = groupData.goodbyeMsg.
pub fn goodbye(custom: Option<&str>, k: &KonteksPesan<'_>, acak: u64) -> String {
    goodbye_lang(DEFAULT_LANG, custom, k, acak)
}

pub fn goodbye_lang(lang: &str, custom: Option<&str>, k: &KonteksPesan<'_>, acak: u64) -> String {
    if let Some(c) = custom
        && !c.is_empty()
    {
        return ganti_placeholder_lang(c, k, lang);
    }

    let farewell = pilih(&FAREWELL, acak, 0);
    let quote = pilih(&QUOTE_GOODBYE, acak, 1);
    let emoji = pilih(&EMOJI_GOODBYE, acak, 2);
    let header = pilih(&HEADER_GOODBYE, acak, 3);
    susun_goodbye(lang, farewell, quote, emoji, header, k)
}

/// Susun teks goodbye default dari pilihan yang sudah ditentukan.
fn susun_goodbye(
    lang: &str,
    farewell: &'static str,
    quote: &'static str,
    emoji: &str,
    header: &'static str,
    k: &KonteksPesan<'_>,
) -> String {
    let nama = nama_tampilan(k.nomor);
    let member = k.jumlah_member.to_string();
    i18n::fill(
        &i18n::text(lang, kp::GOODBYE_BODY),
        &[
            ("header", &i18n::text(lang, header)),
            ("emoji", emoji),
            ("farewell", &i18n::text(lang, farewell)),
            ("user", nama),
            ("group", k.nama_grup),
            ("member", &member),
            ("date", k.tanggal),
            ("quote", &i18n::text(lang, quote)),
        ],
    )
}

/// Ganti placeholder `{nama}` secara case-insensitive pada template kustom.
/// Placeholder yang tidak dikenal dibiarkan apa adanya; nilai pengganti selalu
/// literal dan tidak diproses ulang.
pub fn ganti_placeholder(template: &str, k: &KonteksPesan<'_>) -> String {
    ganti_placeholder_lang(template, k, DEFAULT_LANG)
}

fn ganti_placeholder_lang(template: &str, k: &KonteksPesan<'_>, lang: &str) -> String {
    const NAMA: [&str; 11] = [
        "user", "number", "group", "desc", "count", "owner", "date", "time", "day", "bot", "prefix",
    ];
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let kandidat = &after[..end];
        if let Some(nama) = NAMA
            .into_iter()
            .find(|nama| kandidat.eq_ignore_ascii_case(nama))
            && let Some(v) = nilai_placeholder(nama, k, lang)
        {
            out.push_str(&v);
        } else {
            out.push('{');
            out.push_str(kandidat);
            out.push('}');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Satu placeholder -> nilai pengganti; `None` kalau tidak dikenal.
fn nilai_placeholder<'a>(
    nama: &str,
    k: &'a KonteksPesan<'a>,
    lang: &str,
) -> Option<std::borrow::Cow<'a, str>> {
    use std::borrow::Cow;
    let v = match nama {
        "user" => Cow::Owned(format!("@{}", nama_tampilan(k.nomor))),
        "number" => Cow::Borrowed(nama_tampilan(k.nomor)),
        "group" => Cow::Borrowed(if k.nama_grup.is_empty() {
            "Grup"
        } else {
            k.nama_grup
        }),
        "desc" => Cow::Borrowed(k.deskripsi.unwrap_or("")),
        "count" => Cow::Owned(k.jumlah_member.to_string()),
        "owner" => Cow::Borrowed(if k.owner_grup.is_empty() {
            "Admin"
        } else {
            k.owner_grup
        }),
        "date" => Cow::Borrowed(k.tanggal),
        "time" => Cow::Borrowed(k.jam),
        "day" => hari_lang(lang, k.hari),
        "bot" => Cow::Borrowed(if k.bot_nama.is_empty() {
            "Bot"
        } else {
            k.bot_nama
        }),
        "prefix" => Cow::Borrowed(k.prefix),
        _ => return None,
    };
    Some(v)
}

/// Terjemahkan nama hari Indonesia dari [`KonteksPesan::hari`]; nama tak dikenal
/// dikembalikan apa adanya.
fn hari_lang<'a>(lang: &str, hari: &'a str) -> std::borrow::Cow<'a, str> {
    if lang == DEFAULT_LANG {
        return std::borrow::Cow::Borrowed(hari);
    }
    let kunci = match hari {
        "Minggu" => kp::DAY_MINGGU,
        "Senin" => kp::DAY_SENIN,
        "Selasa" => kp::DAY_SELASA,
        "Rabu" => kp::DAY_RABU,
        "Kamis" => kp::DAY_KAMIS,
        "Jumat" => kp::DAY_JUMAT,
        "Sabtu" => kp::DAY_SABTU,
        _ => return std::borrow::Cow::Borrowed(hari),
    };
    std::borrow::Cow::Owned(i18n::text(lang, kunci).to_string())
}

/// Nomor tampilan tanpa akhiran JID; kosong menjadi "User".
fn nama_tampilan(nomor: &str) -> &str {
    let n = nomor.split('@').next().unwrap_or("");
    if n.is_empty() { "User" } else { n }
}

/// Pilih satu elemen daftar secara deterministik dari seed `acak` dan nomor
/// langkah, memakai SplitMix64 agar pilihan berurutan tidak berkorelasi.
fn pilih(daftar: &[&'static str], acak: u64, langkah: u64) -> &'static str {
    let mut x = acak.wrapping_add(langkah.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    daftar[(x % daftar.len() as u64) as usize]
}

/// Batasi deskripsi ke 120 karakter Unicode; jika terpotong tambahkan `...`.
/// Pemotongan selalu di batas karakter sehingga emoji tidak terbelah.
fn potong_120(desc: &str) -> String {
    const MAX: usize = 120;
    let mut chars = desc.chars();
    let mut out = String::with_capacity(desc.len().min(MAX * 4 + 3));
    for _ in 0..MAX {
        let Some(c) = chars.next() else {
            return out;
        };
        out.push(c);
    }
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod uji {
    use super::*;

    const K: KonteksPesan<'_> = KonteksPesan {
        nomor: "6281234567890",
        nama_grup: "Grup Uji",
        deskripsi: Some("Deskripsi grup"),
        jumlah_member: 42,
        owner_grup: "6289999999999",
        prefix: ".",
        bot_nama: "BotUji",
        tanggal: "19/10/2026",
        jam: "07:05",
        hari: "Senin",
    };

    #[test]
    fn salam_batas_jam() {
        assert_eq!(salam(3), "Selamat Malam 🌙");
        assert_eq!(salam(4), "Selamat Pagi 🌅");
        assert_eq!(salam(9), "Selamat Pagi 🌅");
        assert_eq!(salam(10), "Selamat Siang ☀️");
        assert_eq!(salam(14), "Selamat Siang ☀️");
        assert_eq!(salam(15), "Selamat Sore 🌇");
        assert_eq!(salam(17), "Selamat Sore 🌇");
        assert_eq!(salam(18), "Selamat Malam 🌙");
        assert_eq!(salam(23), "Selamat Malam 🌙");
    }

    #[test]
    fn welcome_and_goodbye_en_translate_greeting_header_quote_and_labels() {
        let w = welcome_lang("en", None, &K, 0);
        let g = goodbye_lang("en", None, &K, 0);
        for teks in [&w, &g] {
            for kata in ["Selamat", "Tanggal", "Anggota"] {
                assert!(!teks.contains(kata), "{kata} masih ada: {teks}");
            }
            assert!(teks.contains("GROUP INFO"), "label grup: {teks}");
            assert!(teks.contains("Date"), "label tanggal: {teks}");
        }
        assert!(w.contains("NEW MEMBER WELCOME"), "{w}");
        assert!(w.contains("Tip"), "{w}");
        assert!(g.contains("MEMBER SAYONARA"), "{g}");
        assert!(g.contains("Message"), "{g}");
    }

    #[test]
    fn salam_lang_en() {
        assert_eq!(salam_lang("en", 7), "Good Morning 🌅");
        assert_eq!(salam_lang("en", 12), "Good Afternoon ☀️");
        assert_eq!(salam_lang("en", 16), "Good Evening 🌇");
        assert_eq!(salam_lang("en", 22), "Good Night 🌙");
    }

    #[test]
    fn hari_lang_translates_en_and_short_circuits_id() {
        assert!(matches!(
            hari_lang("id", "Senin"),
            std::borrow::Cow::Borrowed("Senin")
        ));
        assert_eq!(welcome_lang("en", Some("{day}"), &K, 0), "Monday");
        assert_eq!(
            goodbye_lang(
                "en",
                Some("{day}"),
                &KonteksPesan {
                    hari: "Minggu",
                    ..K
                },
                0
            ),
            "Sunday"
        );
    }

    #[test]
    fn placeholder_gi_dan_fallback() {
        let t = "{USER} {User} {number} {group} {desc} {count} {owner} {date} {time} {day} {bot} {prefix} {lain}";
        assert_eq!(
            ganti_placeholder(t, &K),
            "@6281234567890 @6281234567890 6281234567890 Grup Uji Deskripsi grup 42 6289999999999 19/10/2026 07:05 Senin BotUji . {lain}"
        );
        let kosong = KonteksPesan {
            nomor: "",
            nama_grup: "",
            deskripsi: None,
            owner_grup: "",
            bot_nama: "",
            ..K
        };
        assert_eq!(
            ganti_placeholder("{user}|{group}|{desc}|{owner}|{bot}", &kosong),
            "@User|Grup||Admin|Bot"
        );
        let literal = KonteksPesan {
            nama_grup: "{desc}",
            deskripsi: Some("D"),
            ..K
        };
        assert_eq!(ganti_placeholder("{group}", &literal), "{desc}");
        assert_eq!(ganti_placeholder("{group}-{desc}", &literal), "{desc}-D");
        let literal2 = KonteksPesan {
            nama_grup: "{user}",
            ..K
        };
        assert_eq!(ganti_placeholder("{group}", &literal2), "{user}");
        assert_eq!(ganti_placeholder("{{user}}", &K), "{{user}}");
        assert_eq!(ganti_placeholder("{ missing", &K), "{ missing");
    }

    #[test]
    fn susunan_default_lengkap() {
        // Pilihan contoh: HEADER[1], EMOJI[0], GREETING[3], QUOTE[2].
        let pilih_h = HEADER_WELCOME[1];
        assert_eq!(
            susun_welcome(
                "id",
                GREETING[3],
                QUOTE_WELCOME[2],
                EMOJI_WELCOME[0],
                pilih_h,
                &K
            ),
            "👋🏻 *WELCOME MEMBER BARU* 👋🏻\n\n🌸 Ohayou minna-san!\nSatu teman baru akhirnya join ✨\nSemoga betah dan langsung nimbrung ya~\n🎐 Halo, *@6281234567890* 💫\n\n📌 *INFO GROUP*\n> 🏠 *Nama* : Grup Uji\n> 👥 *Member* : 42\n> 📅 *Tanggal* : 19/10/2026\n\n📝 *Deskripsi*\n> ❝ Deskripsi grup ❞\n\n✨ *Tips Hari Ini*\n> 「 Yuk langsung gas ngobrol! 」\n\n🌸 _Yoroshiku ne~ semoga betah ya!_ 🤍"
        );
        let tanpa_desc = KonteksPesan {
            deskripsi: None,
            ..K
        };
        assert_eq!(
            susun_welcome(
                "id",
                GREETING[3],
                QUOTE_WELCOME[2],
                EMOJI_WELCOME[0],
                pilih_h,
                &tanpa_desc
            ),
            "👋🏻 *WELCOME MEMBER BARU* 👋🏻\n\n🌸 Ohayou minna-san!\nSatu teman baru akhirnya join ✨\nSemoga betah dan langsung nimbrung ya~\n🎐 Halo, *@6281234567890* 💫\n\n📌 *INFO GROUP*\n> 🏠 *Nama* : Grup Uji\n> 👥 *Member* : 42\n> 📅 *Tanggal* : 19/10/2026\n\n✨ *Tips Hari Ini*\n> 「 Yuk langsung gas ngobrol! 」\n\n🌸 _Yoroshiku ne~ semoga betah ya!_ 🤍"
        );
        assert_eq!(
            susun_goodbye(
                "id",
                FAREWELL[3],
                QUOTE_GOODBYE[4],
                EMOJI_GOODBYE[4],
                HEADER_GOODBYE[2],
                &K
            ),
            "👋🏻 *SAYONARA MEMBER* 👋🏻\n\n💫 Sayonara~\nBukan akhir, hanya sampai jumpa.\nSemoga hari-harimu selalu hangat.\n😢 Dadah, *@6281234567890* 🤍\n\n📌 *INFO GROUP*\n> 🏠 *Nama* : Grup Uji\n> 👥 *Sisa Member* : 42\n> 📅 *Tanggal* : 19/10/2026\n\n💌 *Pesan*\n> 「 Jaga diri baik-baik ya, tomodachi. 」\n\n🌸 _Sampai jumpa lagi, tomodachi._ 🤍"
        );
    }

    #[test]
    fn custom_dipakai_apa_adanya() {
        assert_eq!(
            welcome(Some("Hai {user} di {group}"), &K, 0),
            "Hai @6281234567890 di Grup Uji"
        );
        assert_eq!(
            goodbye(Some("{BOT} pamit dari {GROUP}"), &K, 0),
            "BotUji pamit dari Grup Uji"
        );
        // String kosong memakai template default.
        assert!(welcome(Some(""), &K, 7).starts_with("👋🏻 *WELCOME MEMBER BARU* 👋🏻\n\n"));
        assert!(goodbye(Some(""), &K, 7).starts_with("👋🏻 *SAYONARA MEMBER* 👋🏻\n\n"));
    }

    #[test]
    fn potong_deskripsi_120() {
        let d = "a".repeat(130);
        let p = potong_120(&d);
        assert_eq!(p, format!("{}...", "a".repeat(120)));
        // Emoji tidak boleh terbelah dan truncation dihitung per karakter.
        let pas = format!("{}👋", "b".repeat(119));
        assert_eq!(potong_120(&pas), pas);
        let lewat = format!("{}👋", "b".repeat(120));
        assert_eq!(potong_120(&lewat), format!("{}...", "b".repeat(120)));
        assert_eq!(potong_120(&"b".repeat(120)), "b".repeat(120));
        assert!(!potong_120(&lewat).contains('\u{FFFD}'));
    }
}
