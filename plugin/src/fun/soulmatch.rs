use oktz_plugin_api::{Ctx, Reply, plugin};
use rand::Rng as _;

pub(crate) const ELEMENTS: [&str; 8] = [
    "Api 🔥",
    "Air 💧",
    "Tanah 🌍",
    "Angin 🌪️",
    "Petir ⚡",
    "Es ❄️",
    "Cahaya ✨",
    "Bayangan 🌑",
];

pub(crate) const ZODIAC: [&str; 12] = [
    "♈ Aries",
    "♉ Taurus",
    "♊ Gemini",
    "♋ Cancer",
    "♌ Leo",
    "♍ Virgo",
    "♎ Libra",
    "♏ Scorpio",
    "♐ Sagittarius",
    "♑ Capricorn",
    "♒ Aquarius",
    "♓ Pisces",
];

pub(crate) const SOUL_TYPES: [&str; 9] = [
    "Pemimpin Yang Berani",
    "Penyeimbang Bijaksana",
    "Kreator Ekspresif",
    "Pembangun Solid",
    "Petualang Bebas",
    "Pelindung Setia",
    "Pemikir Mistis",
    "Penakluk Kuat",
    "Humanitarian Murni",
];

pub(crate) const HELP_SOULMATCH: &str = "💫 *sᴏᴜʟ ᴍᴀᴛᴄʜ*\n\n> Cek kecocokan jiwa 2 orang!\n\n*Format:*\n> `.soulmatch nama1|nama2`\n\n*Contoh:*\n> `.soulmatch Raiden|Mei`";

/// Jumlah sum of char codes — `Array.from(s.toLowerCase()).reduce((a,c)=>a+c.charCodeAt(0),0)`.
pub(crate) fn name_value(name: &str) -> u32 {
    name.to_lowercase().chars().map(|c| c as u32).sum()
}

/// `(element, zodiac, soulType)` untuk satu nama + seed.
pub(crate) fn soul_data(name: &str, seed: u32) -> (&'static str, &'static str, &'static str) {
    let n = name_value(name);
    let idx =
        |len: usize, mul: u32| ((n.wrapping_add(seed.wrapping_mul(mul))) % len as u32) as usize;
    (
        ELEMENTS[idx(ELEMENTS.len(), 1)],
        ZODIAC[idx(ZODIAC.len(), 2)],
        SOUL_TYPES[idx(SOUL_TYPES.len(), 3)],
    )
}

/// `(baseScore % 51) + 50` → selalu di `[50, 100]`.
pub(crate) fn compatibility(nama1: &str, nama2: &str) -> u32 {
    (name_value(&format!("{nama1}{nama2}")) % 51) + 50
}

pub(crate) fn match_description(score: u32) -> &'static str {
    if score >= 90 {
        "💫 Takdir Sejati"
    } else if score >= 80 {
        "✨ Harmoni Sempurna"
    } else if score >= 70 {
        "🌟 Koneksi Kuat"
    } else if score >= 60 {
        "⭐ Potensi Bagus"
    } else if score >= 50 {
        "🌙 Perlu Perjuangan"
    } else {
        "🌑 Tantangan Berat"
    }
}

pub(crate) fn reading(score: u32) -> &'static str {
    if score >= 80 {
        "Jiwa kalian memiliki koneksi yang sangat istimewa dan langka. Takdir telah merencanakan pertemuan ini."
    } else if score >= 60 {
        "Ada chemistry yang kuat di antara kalian. Perbedaan kalian justru menciptakan harmoni."
    } else if score >= 40 {
        "Butuh waktu untuk saling memahami. Setiap tantangan akan memperkuat ikatan kalian."
    } else {
        "Perbedaan signifikan dalam energi jiwa. Butuh banyak adaptasi dan pengertian."
    }
}

/// Seed acak 0..100 — versi awal memakai `Date.now() % 100`; `Date.now()` tidak ada
/// `Ctx`, jadi disamakan dengan undian seragam.
pub(crate) fn soul_seed() -> u32 {
    rand::rng().random_range(0..100)
}

pub(crate) fn render_soulmatch(
    nama1: &str,
    nama2: &str,
    s1: (&str, &str, &str),
    s2: (&str, &str, &str),
    score: u32,
) -> String {
    let mut t = String::new();
    t.push_str(&crate::common::i18n_tr("plugins.soulmatch.kb1b1b60b70"));
    t.push_str("│\n");
    t.push_str(&crate::common::i18n_tr_fill(
        "plugins.soulmatch.k53ccd72677",
        &[("p0", &format!("{}", nama1))],
    ));
    t.push_str(&crate::common::i18n_tr_fill(
        "plugins.soulmatch.kb2cde12da3",
        &[("p0", &format!("{}", s1.2))],
    ));
    t.push_str(&crate::common::i18n_tr_fill(
        "plugins.soulmatch.k952606b710",
        &[("p0", &format!("{}", s1.0))],
    ));
    t.push_str(&crate::common::i18n_tr_fill(
        "plugins.soulmatch.k5cbc686899",
        &[("p0", &format!("{}", s1.1))],
    ));
    t.push_str("│\n");
    t.push_str(&crate::common::i18n_tr_fill(
        "plugins.soulmatch.k53ccd72677",
        &[("p0", &format!("{}", nama2))],
    ));
    t.push_str(&crate::common::i18n_tr_fill(
        "plugins.soulmatch.kb2cde12da3",
        &[("p0", &format!("{}", s2.2))],
    ));
    t.push_str(&crate::common::i18n_tr_fill(
        "plugins.soulmatch.k952606b710",
        &[("p0", &format!("{}", s2.0))],
    ));
    t.push_str(&crate::common::i18n_tr_fill(
        "plugins.soulmatch.k5cbc686899",
        &[("p0", &format!("{}", s2.1))],
    ));
    t.push_str("│\n");
    t.push_str(&crate::common::i18n_tr("plugins.soulmatch.kce90694b17"));
    t.push_str(&crate::common::i18n_tr_fill(
        "plugins.soulmatch.k7937e71a1e",
        &[("p0", &format!("{}", score))],
    ));
    t.push_str(&crate::common::i18n_tr_fill(
        "plugins.soulmatch.k7ffa0b6758",
        &[("p0", &format!("{}", match_description(score)))],
    ));
    t.push_str("│\n");
    t.push_str(&crate::common::i18n_tr("plugins.soulmatch.k68294c102f"));
    t.push_str(&format!("│ {}\n", reading(score)));
    t.push_str("│\n");
    t.push_str("╰════════════════════");
    t
}

#[plugin(
    name = "soulmatch",
    alias = [],
    category = "fun",
    description = "Cek kecocokan jiwa dengan seseorang",
    usage = ".soulmatch nama1|nama2",
    example = ".soulmatch Raiden|Mei",
    cooldown = 15,
    energi = 1,
    is_private = false
)]
pub fn soulmatch(ctx: Ctx) -> Reply {
    let text = ctx.args.join(" ");
    if text.is_empty() || !text.contains('|') {
        return Reply::text(crate::common::i18n_tr("plugins.soulmatch.k7e18b596d6"));
    }

    let mut names = text.split('|').map(str::trim);
    let nama1 = names.next().unwrap_or("");
    let nama2 = names.next().unwrap_or("");
    if nama1.is_empty() || nama2.is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.soulmatch.k92480aefc5",
            &[("p0", &ctx.prefix.to_string())],
        ));
    }

    let s1 = soul_data(nama1, soul_seed());
    let s2 = soul_data(nama2, soul_seed());
    Reply::text(render_soulmatch(
        nama1,
        nama2,
        s1,
        s2,
        compatibility(nama1, nama2),
    ))
}
