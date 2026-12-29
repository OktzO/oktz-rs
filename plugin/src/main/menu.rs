//! Menu utama.
//!
//! - "Riwayat command teratas" dibaca
//! `database/main/stats.json`, yang tidak ada di Rust — blok "History"
//! varian 6 tidak ditulis.
//! `PUBLIC` seperti config produksi.
//! - Varian 7: kartu bot/user info (semua nilai dari config/store/user
//! data, bukan hardcode) + header gambar foto + badge
//! `limited_time_offer` seperti varian 16, dengan tombol NativeFlow
//! daftar menu (list kategori ber-section + highlight), all menu, owner.

use std::collections::BTreeMap;

use oktz_core::i18n::{fill, keys::menu as mk};
use oktz_plugin_api::registry::{
    CardContext, CardHeader, CardList, CardLocation, CardQuote, CardRow, CardSection,
    InteractiveButton, MediaSource,
};
use oktz_plugin_api::{Ctx, Reply, all_plugins, plugin};
use serde_json::json;

use crate::common::{jakarta_parts, now_ms, pad2};
use crate::tools::kalkulatormbg::thousands_id;
use crate::user::energi::{ENERGI_DEFAULT, UNLIMITED};
use crate::user::exp::{EXP_PER_LEVEL, calculate_level};

const SETTING_VARIANT: &str = "menuVariant";

const DEFAULT_VARIANT: i64 = 3;

const LIBRARY: &str = "oktz-wa";

/// Urutan kategori (sama dengan `buildMenuText`).
const URUTAN: &[&str] = &[
    "owner",
    "main",
    "utility",
    "tools",
    "fun",
    "game",
    "download",
    "search",
    "sticker",
    "media",
    "ai",
    "group",
    "religi",
    "info",
    "cek",
    "economy",
    "user",
    "canvas",
    "random",
    "premium",
    "nsfw",
    "ephoto",
    "jpm",
    "pushkontak",
    "panel",
    "store",
];

/// Kategori yang disembunyikan mode `md`.
const DISEMBUNYI_MD: &[&str] = &["panel", "pushkontak", "store"];

/// `CATEGORY_EMOJIS`.
fn emoji(kategori: &str) -> &'static str {
    match kategori {
        "owner" => "👑",
        "main" => "🏠",
        "utility" => "🔧",
        "tools" => "🛠️",
        "fun" => "🎮",
        "game" => "🎯",
        "download" => "📥",
        "downloader" => "📥",
        "search" => "🔍",
        "sticker" => "🖼️",
        "media" => "🎬",
        "ai" => "🤖",
        "group" => "👥",
        "religi" => "☪️",
        "islamic" => "🕌",
        "info" => "ℹ️",
        "cek" => "📁",
        "user" => "📊",
        "canvas" => "🎨",
        "random" => "🎲",
        "ephoto" => "🖌️",
        "jpm" => "📨",
        "anime" => "🍥",
        "asupan" => "🎞️",
        "clan" => "⚔️",
        "convert" => "🔄",
        "berita" => "📰",
        "rpg" => "🗡️",
        "nsfw" => "🔞",
        "linode" => "☁️",
        "primbon" => "🔮",
        "cecan" => "💃",
        "stalker" => "🕵️",
        "tts" => "🗣️",
        "vps" => "🌊",
        "maker" => "🎨",
        "panel" => "🖥️",
        _ => "📁",
    }
}

/// `toMonoUpperBold` — A-Z → 𝗔-𝗭.
fn mono_upper_bold(text: &str) -> String {
    const PETA: [char; 26] = [
        '𝗔', '𝗕', '𝗖', '𝗗', '𝗘', '𝗙', '𝗚', '𝗛', '𝗜', '𝗝', '𝗞', '𝗟', '𝗠', '𝗡', '𝗢', '𝗣', '𝗤', '𝗥',
        '𝗦', '𝗧', '𝗨', '𝗩', '𝗪', '𝗫', '𝗬', '𝗭',
    ];
    text.to_uppercase()
        .chars()
        .map(|c| {
            if c.is_ascii_uppercase() {
                PETA[(c as u8 - b'A') as usize]
            } else {
                c
            }
        })
        .collect()
}

/// Nama bot → mathematical bold italic (𝑳𝒚𝒏𝒆𝒗𝒂) untuk varian 7.
/// Karakter di luar A-Z/a-z dibiarkan apa adanya.
fn math_bold_italic(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'A'..='Z' => char::from_u32(0x1D468 + (c as u32 - 'A' as u32)).unwrap_or(c),
            'a'..='z' => char::from_u32(0x1D482 + (c as u32 - 'a' as u32)).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// Smallcaps gaya varian 16 (`categoryEmojis` pasangannya di bawah).
fn smallcaps(teks: &str) -> String {
    const PETA: &str = "\u{1D00}\u{0299}\u{1D04}\u{1D05}\u{1D07}\u{A730}\u{0262}\u{029C}\u{026A}\u{1D0A}\u{1D0B}\u{029F}\u{1D0D}\u{0274}\u{1D0F}\u{1D18}\u{A7AF}\u{0280}\u{A731}\u{1D1B}\u{1D1C}\u{1D20}\u{1D21}x\u{028F}\u{1D22}";
    teks.chars()
        .map(|c| {
            if c.is_ascii_alphabetic() {
                let u = c.to_ascii_uppercase();
                PETA.chars().nth((u as u8 - b'A') as usize).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

/// Emoji kategori pada list menu gaya varian 16 (`categoryEmojis`).
fn emoji_kategori_list(kategori: &str) -> &'static str {
    match kategori.to_lowercase().as_str() {
        "ai" => "🤖",
        "ai-image" => "🪄",
        "asupan" => "💃",
        "audio" => "🎧",
        "cewerandom" => "👧",
        "convert" => "🔄",
        "downloader" => "📥",
        "download" => "📥",
        "ephoto" => "📸",
        "example" => "💡",
        "fun" => "🎲",
        "github" => "🐙",
        "group" | "grup" => "👥",
        "info" => "ℹ️",
        "islamic" => "🌙",
        "main" => "🎀",
        "maker" => "🎨",
        "manga" => "📚",
        "news" => "📰",
        "novel" => "📖",
        "nsfw" => "🔞",
        "other" => "✨",
        "owner" => "👑",
        "panel" => "⚡",
        "premium" => "💎",
        "primbon" => "🔮",
        "rpg" => "⚔️",
        "search" => "🔍",
        "stalk" | "stalker" => "🕵️",
        "streaming" => "🎬",
        "tools" => "🔧",
        "webapi" => "🌐",
        _ => "🌸",
    }
}

/// List "daftar menu" gaya varian 16, dipakai varian 7 dan 16.
/// Baris kategori mengarah ke `{pref}{perintah} {cat}`; baris semua-menu
/// (`{pref}menu all`) hanya disertakan bila `semua_menu`.
fn daftar_menu_list(
    ctx: &Ctx,
    pref: &str,
    kategori: &[String],
    perintah: &str,
    semua_menu: bool,
) -> CardList {
    let mut rows: Vec<CardRow> = Vec::new();
    if semua_menu {
        rows.push(
            CardRow::new(
                format!("📑 {}", smallcaps(&ctx.tr(mk::RUBBY_ALL_MENU))),
                format!("{pref}menu all"),
            )
            .description(smallcaps(&ctx.tr(mk::RUBBY_ALL_MENU_DESC))),
        );
    }
    for cat in kategori {
        let cat = cat.to_lowercase();
        rows.push(
            CardRow::new(
                format!(
                    "{} {}",
                    emoji_kategori_list(&cat),
                    smallcaps(&fill(&ctx.tr(mk::RUBBY_MENU_ITEM), &[("cat", &cat)]))
                ),
                format!("{pref}{perintah} {cat}"),
            )
            .description(smallcaps(&fill(
                &ctx.tr(mk::RUBBY_MENU_ITEM_DESC),
                &[("cat", &cat)],
            ))),
        );
    }
    CardList::new(
        smallcaps(&ctx.tr(mk::RUBBY_LIST_TITLE)),
        vec![CardSection::new(smallcaps(&ctx.tr(mk::RUBBY_LIST_SECTION))).rows(rows)],
    )
    .icon("DEFAULT")
}

/// Nama kategori untuk judul baris list varian 7 ("🎮 Game Menu").
fn nama_kategori(cat: &str) -> String {
    match cat {
        "ai" => "AI".to_string(),
        "rpg" => "RPG".to_string(),
        "nsfw" => "NSFW".to_string(),
        "tts" => "TTS".to_string(),
        "vps" => "VPS".to_string(),
        _ => {
            let mut chars = cat.chars();
            match chars.next() {
                Some(awal) => awal.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        }
    }
}

/// Kunci locale deskripsi singkat kategori list varian 7; `None` memakai
/// fallback generik jumlah fitur.
fn kunci_deskripsi_kategori(cat: &str) -> Option<&'static str> {
    Some(match cat {
        "main" => "menu.v7.list.desc.main",
        "owner" => "menu.v7.list.desc.owner",
        "group" => "menu.v7.list.desc.group",
        "game" => "menu.v7.list.desc.game",
        "rpg" => "menu.v7.list.desc.rpg",
        "fun" => "menu.v7.list.desc.fun",
        "random" => "menu.v7.list.desc.random",
        "sticker" => "menu.v7.list.desc.sticker",
        "media" => "menu.v7.list.desc.media",
        "canvas" => "menu.v7.list.desc.canvas",
        "ephoto" => "menu.v7.list.desc.ephoto",
        "tools" => "menu.v7.list.desc.tools",
        "utility" => "menu.v7.list.desc.utility",
        "search" => "menu.v7.list.desc.search",
        "download" => "menu.v7.list.desc.download",
        "cek" => "menu.v7.list.desc.cek",
        "religi" => "menu.v7.list.desc.religi",
        "user" => "menu.v7.list.desc.user",
        "ai" => "menu.v7.list.desc.ai",
        "info" => "menu.v7.list.desc.info",
        "nsfw" => "menu.v7.list.desc.nsfw",
        "anime" => "menu.v7.list.desc.anime",
        "asupan" => "menu.v7.list.desc.asupan",
        "cecan" => "menu.v7.list.desc.cecan",
        "maker" => "menu.v7.list.desc.maker",
        "clan" => "menu.v7.list.desc.clan",
        "primbon" => "menu.v7.list.desc.primbon",
        "downloader" => "menu.v7.list.desc.downloader",
        "islamic" => "menu.v7.list.desc.islamic",
        "berita" => "menu.v7.list.desc.berita",
        "stalker" => "menu.v7.list.desc.stalker",
        "tts" => "menu.v7.list.desc.tts",
        "vps" => "menu.v7.list.desc.vps",
        "linode" => "menu.v7.list.desc.linode",
        _ => return None,
    })
}

/// List daftar menu varian 7: kategori dikelompokkan ke section bertitle +
/// `highlight_label` (badge WhatsApp menempel di baris pertama section),
/// barisnya ke `{pref}menucat {cat}`. Kategori di luar peta masuk section
/// Lainnya; section kosong tidak ditampilkan. Judul list tetap smallcaps
/// daftar menu gaya varian 16 agar konsisten.
fn daftar_menu_v7_list(ctx: &Ctx, pref: &str, kategori: &[(&str, Vec<String>)]) -> CardList {
    // (suffix kunci locale section, kategori berurutan di dalamnya)
    const SECTION: &[(&str, &[&str])] = &[
        ("utama", &["main", "owner", "group"]),
        (
            "hiburan",
            &[
                "game", "rpg", "fun", "anime", "asupan", "cecan", "random", "sticker", "media",
                "canvas", "ephoto", "maker", "clan", "primbon", "nsfw",
            ],
        ),
        (
            "tools",
            &[
                "tools",
                "utility",
                "search",
                "download",
                "downloader",
                "cek",
                "religi",
                "islamic",
                "berita",
                "stalker",
                "tts",
                "user",
                "vps",
                "linode",
            ],
        ),
        ("ai", &["ai"]),
        ("info", &["info"]),
    ];

    let baris = |cat: &str, jumlah: usize| {
        let jumlah = jumlah.to_string();
        let deskripsi = match kunci_deskripsi_kategori(cat) {
            Some(kunci) => fill(
                &ctx.tr("menu.v7.list.desc"),
                &[("desc", &ctx.tr(kunci)), ("count", &jumlah)],
            ),
            None => fill(&ctx.tr("menu.v7.list.desc_fallback"), &[("count", &jumlah)]),
        };
        CardRow::new(
            format!("{} {} Menu", emoji(cat), nama_kategori(cat)),
            format!("{pref}menucat {cat}"),
        )
        .description(deskripsi)
    };
    let section = |suffix: &str, rows: Vec<CardRow>| {
        CardSection::new(
            ctx.tr(&format!("menu.v7.list.section.{suffix}.title"))
                .to_string(),
        )
        .highlight_label(
            ctx.tr(&format!("menu.v7.list.section.{suffix}.highlight"))
                .to_string(),
        )
        .rows(rows)
    };

    let mut sections = Vec::new();
    let mut terpetakan: Vec<&str> = Vec::new();
    for (suffix, cats) in SECTION {
        let rows: Vec<CardRow> = cats
            .iter()
            .filter_map(|cat| {
                kategori
                    .iter()
                    .find(|(c, _)| c == cat)
                    .map(|(_, cmds)| baris(cat, cmds.len()))
            })
            .collect();
        terpetakan.extend(*cats);
        if !rows.is_empty() {
            sections.push(section(suffix, rows));
        }
    }
    let sisa: Vec<CardRow> = kategori
        .iter()
        .filter(|(cat, _)| !terpetakan.contains(cat))
        .map(|(cat, cmds)| baris(cat, cmds.len()))
        .collect();
    if !sisa.is_empty() {
        sections.push(section("lainnya", sisa));
    }

    CardList::new(smallcaps(&ctx.tr(mk::RUBBY_LIST_TITLE)), sections).icon("DEFAULT")
}

/// Stiker palsu pada kutipan kartu varian 7.
fn stiker_fake(ctx: &Ctx) -> Option<MediaSource> {
    let aset = ctx.config().assets.get("foto2")?;
    let byte = ctx.berkas().baca(aset).ok()?;
    let webp = oktz_plugin_api::gambar::sharp(&byte)
        .ok()?
        .ubah_ukuran(512, 512)
        .ke_webp(80)
        .ok()?;
    Some(MediaSource::bytes(webp).with_mimetype("image/webp"))
}

fn sapa(ctx: &Ctx) -> String {
    let (kunci, emoji) = match jakarta_parts(now_ms()).3 {
        4..=9 => (mk::GREET_MORNING, "🌅"),
        10..=14 => (mk::GREET_AFTERNOON, "☀️"),
        15..=17 => (mk::GREET_EVENING, "🌇"),
        _ => (mk::GREET_NIGHT, "🌙"),
    };
    format!("{} {emoji}", ctx.tr(kunci))
}

/// `formatUptime`.
fn uptime(detik: u64) -> String {
    let hari = detik / 86_400;
    let jam = (detik % 86_400) / 3600;
    let menit = (detik % 3600) / 60;
    let sisa = detik % 60;

    let mut bagian = Vec::new();
    if hari > 0 {
        bagian.push(format!("{hari}d"));
    }
    if jam > 0 {
        bagian.push(format!("{jam}h"));
    }
    if menit > 0 {
        bagian.push(format!("{menit}m"));
    }
    if sisa > 0 || bagian.is_empty() {
        bagian.push(format!("{sisa}s"));
    }
    bagian.join(" ")
}

fn runtime(ctx: &Ctx, detik: u64) -> String {
    fill(
        &ctx.tr(mk::RUNTIME),
        &[
            ("hours", &(detik / 86_400).to_string()),
            ("minutes", &((detik % 3600) / 60).to_string()),
            ("seconds", &(detik % 60).to_string()),
        ],
    )
}

pub(crate) fn kategori(ctx: &Ctx) -> Vec<(&'static str, usize)> {
    let mut hitung: BTreeMap<&'static str, usize> = BTreeMap::new();
    for p in all_plugins() {
        let cat = p.meta.category.as_str();
        if cat == "owner" && !ctx.is_owner {
            continue;
        }
        if DISEMBUNYI_MD.contains(&cat) {
            continue;
        }
        *hitung.entry(cat).or_default() += 1;
    }
    let mut hasil: Vec<(&'static str, usize)> = hitung.into_iter().collect();
    hasil.sort_by_key(|(cat, _)| {
        URUTAN
            .iter()
            .position(|u| u == cat)
            .map_or(999, |i| i as i32)
    });
    hasil
}

///
/// yang `isEnabled`, jadi plugin nonaktif tidak pernah masuk daftar.
/// Menggunakan `meta.commands` bila ada (plugin bergrup), jika tidak pakai `meta.name`.
fn kategori_perintah(ctx: &Ctx) -> Vec<(&'static str, Vec<String>)> {
    let mut hitung: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    for p in all_plugins() {
        if !p.meta.is_enabled {
            continue;
        }
        let cat = p.meta.category.as_str();
        if cat == "owner" && !ctx.is_owner {
            continue;
        }
        if DISEMBUNYI_MD.contains(&cat) {
            continue;
        }
        let daftar = crate::common::nama_perintah(&p.meta);
        for nama in daftar {
            hitung.entry(cat).or_default().push(nama.to_string());
        }
    }
    let mut hasil: Vec<(&'static str, Vec<String>)> = hitung.into_iter().collect();
    for (_, cmds) in &mut hasil {
        cmds.sort();
        cmds.dedup();
    }
    hasil.sort_by_key(|(cat, _)| {
        URUTAN
            .iter()
            .position(|u| u == cat)
            .map_or(999, |i| i as i32)
    });
    hasil
}

fn prefix(ctx: &Ctx) -> &str {
    if ctx.prefix.is_empty() {
        "."
    } else {
        ctx.prefix.as_str()
    }
}

fn versi_bot(ctx: &Ctx) -> String {
    let bot = ctx.config();
    if bot.bot.version.is_empty() {
        oktz_core::config::BotInfo::default().version
    } else {
        bot.bot.version.clone()
    }
}

/// `buildMenuText` — teks menu polos.
fn build_menu_text(ctx: &Ctx) -> String {
    let pref = prefix(ctx);
    let (_, _, _, jam, menit, _) = jakarta_parts(now_ms());
    let push = if ctx.push_name.is_empty() {
        "User"
    } else {
        ctx.push_name.as_str()
    };
    let nomor = ctx.sender.split('@').next().unwrap_or(&ctx.sender);
    let bot = ctx.config();
    let nama_bot = if bot.bot.name.is_empty() {
        "Bot"
    } else {
        bot.bot.name.as_str()
    };
    let pengembang = if bot.bot.developer.is_empty() {
        "Owner"
    } else {
        bot.bot.developer.as_str()
    };
    let versi = versi_bot(ctx);
    let peran = if ctx.is_owner {
        ctx.tr(mk::ROLE_OWNER).to_string()
    } else if ctx.is_premium {
        ctx.tr(mk::ROLE_PREMIUM).to_string()
    } else {
        ctx.tr(mk::ROLE_USER).to_string()
    };

    let mut t = format!("{}\n\n", sapa(ctx));
    t.push_str(&fill(
        &ctx.tr(mk::PLAIN_BODY),
        &[
            ("push", push),
            ("bot", nama_bot),
            ("dev", pengembang),
            ("role", &peran),
            ("number", nomor),
            ("time", &format!("{}:{}", pad2(jam), pad2(menit))),
            ("version", &versi),
            ("uptime", &uptime(ctx.uptime_secs)),
        ],
    ));

    let daftar = kategori(ctx);
    if !daftar.is_empty() {
        t.push_str(&ctx.tr(mk::PLAIN_MENU_HEADER));
        for (i, (cat, _)) in daftar.iter().enumerate() {
            let awalan = if i == 0 { "╭   •" } else { "┆   •" };
            t.push_str(&format!("{awalan} {pref}menucat {cat} {}\n", emoji(cat)));
        }
        t.push_str("╰➤------------------------------\n");
    }
    t
}

fn kutipan_kontak(ctx: &Ctx) -> CardQuote {
    let nomor = ctx.sender.split('@').next().unwrap_or(&ctx.sender);
    CardQuote::Contact {
        display_name: fill(&ctx.tr(mk::CONTACT_DISPLAY), &[("name", &ctx.push_name)]),
        vcard: format!(
            "BEGIN:VCARD\nVERSION:3.0\nN:XL;ttname,;;;\nFN:ttname\nitem1.TEL;waid={nomor}:{nomor}\nitem1.X-ABLabel:Ponsel\nEND:VCARD"
        ),
    }
}

fn thumbnail(ctx: &Ctx, nama: &str) -> Option<Vec<u8>> {
    let aset = ctx.config().assets.get(nama)?;
    let byte = ctx.berkas().baca(aset).ok()?;
    oktz_plugin_api::gambar::sharp(&byte)
        .ok()?
        .ubah_ukuran(300, 300)
        .ke_jpeg(80)
        .ok()
}

///
/// Gagal jaringan tidak boleh menggagalkan command: hasilnya teks
pub(crate) fn cuaca(ctx: &Ctx, kota: &str) -> String {
    let kode = |c: i64| -> &'static str {
        match c {
            0 => mk::WEATHER_CLEAR,
            1 => mk::WEATHER_PARTLY_CLOUDY,
            2 => mk::WEATHER_CLOUDY,
            3 => mk::WEATHER_OVERCAST,
            45 => mk::WEATHER_FOG,
            48 => mk::WEATHER_THICK_FOG,
            51 => mk::WEATHER_DRIZZLE,
            61 => mk::WEATHER_LIGHT_RAIN,
            63 => mk::WEATHER_RAIN,
            65 => mk::WEATHER_HEAVY_RAIN,
            80 => mk::WEATHER_LOCAL_RAIN,
            95 => mk::WEATHER_THUNDER,
            _ => mk::WEATHER_UNKNOWN,
        }
    };
    let gagal = || ctx.tr(mk::WEATHER_UNAVAILABLE).to_string();
    let geo = ctx
        .http
        .get(&format!(
            "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1",
            kota.replace(' ', "%20")
        ))
        .ok();
    let Some(geo) = geo else {
        return gagal();
    };
    let Some(geo) = geo.json() else {
        return gagal();
    };
    let Some(loc) = geo
        .get("results")
        .and_then(|r| r.get(0))
        .filter(|l| !l.is_null())
    else {
        return gagal();
    };
    let (lat, lon) = match (
        loc.get("latitude").and_then(|v| v.as_f64()),
        loc.get("longitude").and_then(|v| v.as_f64()),
    ) {
        (Some(a), Some(b)) => (a, b),
        _ => return gagal(),
    };
    let forecast = ctx
        .http
        .get(&format!(
            "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,weather_code"
        ))
        .ok();
    let Some(forecast) = forecast else {
        return gagal();
    };
    let Some(forecast) = forecast.json() else {
        return gagal();
    };
    let Some(current) = forecast.get("current") else {
        return gagal();
    };
    let suhu = current
        .get("temperature_2m")
        .and_then(|v| v.as_f64())
        .unwrap_or_default()
        .round() as i64;
    let code = current
        .get("weather_code")
        .and_then(|v| v.as_i64())
        .unwrap_or_default();
    let nama_lokasi = loc.get("name").and_then(|v| v.as_str()).unwrap_or(kota);
    format!("{} | 🌡️ {suhu}°C\n📍 {nama_lokasi}", ctx.tr(kode(code)))
}

/// `messageParamsJson` varian 4/5/6.
fn params_bottom_sheet() -> serde_json::Value {
    json!({
        "bottom_sheet": {
            "in_thread_buttons_limit": 2,
            "divider_indices": [1, 2, 3, 4, 5, 999],
            "list_title": "Please select the menu",
            "button_title": "🍙 See Category",
        },
        "tap_target_configuration": {
            "title": " X ",
            "description": "bomboclard",
            "canonical_url": "https://example.com",
            "domain": "shop.example.com",
            "button_index": 0,
        },
    })
}

/// `limited_time_offer` + `bottom_sheet` + `tap_target_configuration`
///
fn params_offer(sapaan: &str) -> serde_json::Value {
    json!({
        "limited_time_offer": {
            "text": sapaan,
            "url": "Hai",
            "expiration_time": now_ms() + 10_000,
        },
        "bottom_sheet": {
            "in_thread_buttons_limit": 2,
            "divider_indices": [1, 2, 3, 4, 5, 999],
            "list_title": "Please select the menu",
            "button_title": "🍙 See Category",
        },
        "tap_target_configuration": {
            "title": " X ",
            "description": "bomboclard",
            "canonical_url": "https://example.com",
            "domain": "shop.example.com",
            "button_index": 0,
        },
    })
}

/// Params varian 7: `limited_time_offer` + `bottom_sheet` limit 1, supaya
/// di thread hanya tampil satu tombol pembuka sheet dan tiga tombol menu
/// (Daftar Menu/All Menu/Owner) terlipat di dalamnya — tanpa `bottom_sheet`
/// ketiganya tampil bertumpuk. `tap_target_configuration` placeholder
/// varian lain sengaja tidak disalin: belum terbukti perlu untuk sheet.
fn params_v7(ctx: &Ctx, nama_bot: &str) -> serde_json::Value {
    let mut params = params_lto(ctx, nama_bot);
    params["bottom_sheet"] = json!({
        "in_thread_buttons_limit": 1,
        "divider_indices": [1, 2, 999],
        "list_title": "Please select the menu",
        "button_title": format!("📋 {}", smallcaps(&ctx.tr(mk::RUBBY_LIST_TITLE))),
    });
    params
}

/// `limited_time_offer` varian 7/16 — teks/url/kode dari env `OKTZ_LTO_*`.
fn params_lto(ctx: &Ctx, nama_bot: &str) -> serde_json::Value {
    json!({
        "limited_time_offer": {
            "text": oktz_core::env::Env::get_or("OKTZ_LTO_TEXT", "Oktz Bots"),
            "url": oktz_core::env::Env::get_or(
                "OKTZ_LTO_URL",
                "https://oktz.qzz.io",
            ),
            "copy_code": fill(
                &ctx.tr(mk::RUBBY_COPY_CODE),
                &[
                    ("code", &oktz_core::env::Env::get_or("OKTZ_LTO_CODE", "Oktz")),
                    ("bot", nama_bot),
                ],
            ),
            "expiration_time": now_ms() + 1_000_000,
        }
    })
}

fn readmore() -> String {
    "\u{200e}".repeat(4001)
}

// --------------------------------------------------------------------------
// Varian tampilan
// --------------------------------------------------------------------------

fn varian_1(ctx: &Ctx) -> Reply {
    let bot = ctx.config();
    let version = versi_bot(ctx);
    let push = if ctx.push_name.is_empty() {
        "User"
    } else {
        ctx.push_name.as_str()
    };
    let energy = ctx
        .user_field("energi")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let koin = ctx.user_field("koin").and_then(|v| v.as_i64()).unwrap_or(0);
    let level = ctx
        .user_field("level")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let exp = ctx.user_field("exp").and_then(|v| v.as_i64()).unwrap_or(0);
    let terdaftar = ctx
        .user_field("isRegistered")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let member = if ctx.is_owner {
        ctx.tr(mk::MEMBER_OWNER).to_string()
    } else if ctx.is_premium {
        ctx.tr(mk::MEMBER_PREMIUM).to_string()
    } else {
        ctx.tr(mk::MEMBER_USER).to_string()
    };
    let terdaftar = if terdaftar {
        ctx.tr(mk::REGISTERED_YES).to_string()
    } else {
        ctx.tr(mk::REGISTERED_NO).to_string()
    };

    let footer = fill(
        &ctx.tr(mk::V1_FOOTER),
        &[
            ("push", push),
            ("bot", &bot.bot.name),
            ("version", &version),
            ("dev", &bot.bot.developer),
            ("library", LIBRARY),
            ("member", &member),
            ("level", &level.to_string()),
            ("exp", &exp.to_string()),
            ("energy", &energy.to_string()),
            ("coin", &koin.to_string()),
            ("registered", &terdaftar),
        ],
    );

    let pref = prefix(ctx);
    let daftar = kategori_perintah(ctx);
    let baris = CardSection::new(ctx.tr(mk::V1_SECTION).to_string()).rows(
        daftar
            .iter()
            .map(|(cat, cmds)| {
                CardRow::new(
                    format!("{} {}", emoji(cat), mono_upper_bold(cat)),
                    format!("{pref}menucat {cat}"),
                )
                .description(fill(
                    &ctx.tr(mk::V1_ROW_DESC),
                    &[("count", &cmds.len().to_string())],
                ))
            })
            .collect::<Vec<_>>(),
    );
    let lainnya = CardSection::new(ctx.tr(mk::V1_SECTION).to_string())
        .row(
            CardRow::new(ctx.tr(mk::V1_ALL_TITLE).to_string(), format!("{pref}sc"))
                .description(ctx.tr(mk::V1_ALL_DESC).to_string()),
        )
        .row(
            CardRow::new(ctx.tr(mk::V1_COPY_TITLE).to_string(), format!("{pref}sc"))
                .description(ctx.tr(mk::V1_COPY_DESC).to_string()),
        )
        .row(
            CardRow::new(
                ctx.tr(mk::V1_OWNER_TITLE).to_string(),
                format!("{pref}owner"),
            )
            .description(ctx.tr(mk::V1_OWNER_DESC).to_string()),
        );

    Reply::interactive("")
        .with_footer(footer)
        .with_header(header_foto(ctx))
        .with_button_card(InteractiveButton::select(
            &CardList::new(ctx.tr(mk::V1_LIST_MAIN).to_string(), [baris]).icon("DEFAULT"),
        ))
        .with_button_card(InteractiveButton::select(
            &CardList::new(ctx.tr(mk::V1_LIST_MORE).to_string(), [lainnya]).icon("REVIEW"),
        ))
        .with_context(
            CardContext::new()
                .mention(ctx.sender.clone())
                .quote(kutipan_kontak(ctx)),
        )
}

/// Kartu premium: daftar command per kategori.
fn varian_2(ctx: &Ctx) -> Reply {
    let bot = ctx.config();
    let version = versi_bot(ctx);
    let pref = prefix(ctx);
    let energy = ctx
        .user_field("energi")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let koin = ctx.user_field("koin").and_then(|v| v.as_i64()).unwrap_or(0);
    let level = ctx
        .user_field("level")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let exp = ctx.user_field("exp").and_then(|v| v.as_i64()).unwrap_or(0);
    let terdaftar = ctx
        .user_field("isRegistered")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let peran = if ctx.is_owner {
        ctx.tr(mk::ROLE_OWNER_BADGE).to_string()
    } else if ctx.is_premium {
        ctx.tr(mk::ROLE_PREMIUM_BADGE).to_string()
    } else {
        ctx.tr(mk::ROLE_USER_BADGE).to_string()
    };

    let mut daftar = String::new();
    for (cat, cmds) in kategori_perintah(ctx) {
        daftar.push_str(&format!("╭─☰ {}\n", mono_upper_bold(cat)));
        for cmd in cmds {
            daftar.push_str(&format!("> {pref}{cmd}\n"));
        }
        daftar.push_str("╰─⬣\n\n");
    }

    let terdaftar = if terdaftar {
        ctx.tr(mk::REGISTERED_YES).to_string()
    } else {
        ctx.tr(mk::REGISTERED_NO).to_string()
    };
    let body = format!(
        "{}{}{daftar}",
        fill(
            &ctx.tr(mk::V2_BODY),
            &[
                ("bot", &bot.bot.name),
                ("version", &version),
                ("dev", &bot.bot.developer),
                ("library", LIBRARY),
                ("name", &ctx.push_name),
                ("role", &peran),
                ("level", &level.to_string()),
                ("exp", &exp.to_string()),
                ("energy", &energy.to_string()),
                ("coin", &koin.to_string()),
                ("registered", &terdaftar),
            ],
        ),
        readmore(),
    );

    let owner = bot.owner.number.first().cloned().unwrap_or_default();
    Reply::interactive(body)
        .with_footer(ctx.tr(mk::V2_FOOTER).to_string())
        .with_header(header_foto(ctx))
        .with_button_card(InteractiveButton::url_merchant(
            ctx.tr(mk::V2_OWNER_BUTTON).to_string(),
            format!("https://wa.me/{owner}"),
            format!("https://wa.me/{owner}"),
        ))
        .with_button_card(InteractiveButton::quick_reply(
            ctx.tr(mk::V2_SCRIPT_BUTTON).to_string(),
            format!("{pref}sc"),
        ))
        .with_context(CardContext::new().mention(ctx.sender.clone()))
}

/// Kartu list menu + cuaca (varian bawaan produksi).
fn varian_3(ctx: &Ctx) -> Reply {
    let bot = ctx.config();
    let version = versi_bot(ctx);
    let pref = prefix(ctx);
    let energy = ctx
        .user_field("energi")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let koin = ctx.user_field("koin").and_then(|v| v.as_i64()).unwrap_or(0);
    let level = ctx
        .user_field("level")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let exp = ctx.user_field("exp").and_then(|v| v.as_i64()).unwrap_or(0);
    let terdaftar = ctx
        .user_field("isRegistered")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let peran = if ctx.is_owner {
        ctx.tr(mk::ROLE_OWNER_BADGE).to_string()
    } else if ctx.is_premium {
        ctx.tr(mk::ROLE_PREMIUM_BADGE).to_string()
    } else {
        ctx.tr(mk::ROLE_USER_BADGE).to_string()
    };
    let terdaftar = if terdaftar {
        ctx.tr(mk::REGISTERED_YES).to_string()
    } else {
        ctx.tr(mk::REGISTERED_NO).to_string()
    };

    let body = fill(
        &ctx.tr(mk::V3_BODY),
        &[
            ("greet", &sapa(ctx)),
            ("bot", &bot.bot.name),
            ("version", &version),
            ("dev", &bot.bot.developer),
            ("library", LIBRARY),
            ("name", &ctx.push_name),
            ("role", &peran),
            ("level", &level.to_string()),
            ("exp", &exp.to_string()),
            ("energy", &energy.to_string()),
            ("coin", &koin.to_string()),
            ("registered", &terdaftar),
        ],
    );

    let daftar = kategori_perintah(ctx);
    let baris = CardSection::new(fill(
        &ctx.tr(mk::V3_SECTION),
        &[("count", &daftar.len().to_string())],
    ))
    .rows(
        daftar
            .iter()
            .map(|(cat, cmds)| {
                CardRow::new(
                    format!("{} {cat}", emoji(cat)),
                    format!("{pref}menucat {cat}"),
                )
                .description(fill(
                    &ctx.tr(mk::V3_ROW_DESC),
                    &[("count", &cmds.len().to_string())],
                ))
            })
            .collect::<Vec<_>>(),
    );

    let cuaca = cuaca(ctx, "Merangin");
    Reply::interactive(body)
        .with_footer(ctx.tr(mk::V3_FOOTER).to_string())
        .with_header(header_foto_subtitle(ctx, &bot.bot.name))
        .with_button_card(InteractiveButton::select(
            &CardList::new(ctx.tr(mk::V3_LIST_TITLE).to_string(), [baris]).icon("DEFAULT"),
        ))
        .with_button_card(InteractiveButton::quick_reply(
            ctx.tr(mk::BTN_OWNER).to_string(),
            format!("{pref}owner"),
        ))
        .with_button_card(InteractiveButton::quick_reply(
            ctx.tr(mk::BTN_ALLMENU).to_string(),
            format!("{pref}allmenu"),
        ))
        .with_context(
            CardContext::new()
                .mention(ctx.sender.clone())
                .quote(CardQuote::Location {
                    latitude: 0.0,
                    longitude: 0.0,
                    name: cuaca,
                    thumbnail: thumbnail(ctx, "foto"),
                }),
        )
}

fn varian_4(ctx: &Ctx) -> Reply {
    let bot = ctx.config();
    let version = versi_bot(ctx);
    let pref = prefix(ctx);
    let body = fill(
        &ctx.tr(mk::V4_BODY),
        &[
            ("greet", &sapa(ctx)),
            ("name", &ctx.push_name),
            ("bot", &bot.bot.name),
            ("dev", &bot.bot.developer),
            ("version", &version),
        ],
    );

    let daftar = kategori_perintah(ctx);
    let mut tombol = vec![InteractiveButton::url_merchant(
        ctx.tr(mk::V4_CREATOR_BUTTON).to_string(),
        format!(
            "https://wa.me/{}",
            bot.owner.number.first().cloned().unwrap_or_default()
        ),
        format!(
            "https://wa.me/{}",
            bot.owner.number.first().cloned().unwrap_or_default()
        ),
    )];
    for (cat, cmds) in &daftar {
        let baris = CardSection::new(ctx.tr(mk::V4_SECTION).to_string())
            .highlight_label(bot.bot.name.clone())
            .rows(
                cmds.iter()
                    .enumerate()
                    .map(|(i, cmd)| {
                        CardRow::new(format!("{} {cmd}", i + 1), format!("{pref}{cmd}"))
                            .description(ctx.tr(mk::V4_ROW_DESC).to_string())
                    })
                    .collect::<Vec<_>>(),
            );
        tombol.push(InteractiveButton::select(
            &CardList::new(
                format!(
                    "{} {}",
                    emoji(cat),
                    fill(&ctx.tr(mk::V4_LIST_TITLE), &[("cat", cat)])
                ),
                [baris],
            )
            .icon("REVIEW"),
        ));
    }

    Reply::interactive(body)
        .with_footer(ctx.tr(mk::FOOTER_SELECT).to_string())
        .with_header(header_video(ctx))
        .with_message_params(params_bottom_sheet())
        .with_buttons(tombol)
        .with_context(
            CardContext::new()
                .mention(ctx.sender.clone())
                .forwarded(9)
                .newsletter(bot.saluran.id.clone(), bot.saluran.name.clone())
                .quote(CardQuote::Video {
                    caption: bot.bot.name.clone(),
                    seconds: 999_999_999,
                    mimetype: "video/mp4".to_string(),
                    thumbnail: thumbnail(ctx, "foto"),
                    file_length: 9_999_999,
                }),
        )
}

/// Kartu video dengan badge `limited_time_offer`.
fn varian_5(ctx: &Ctx) -> Reply {
    let bot = ctx.config();
    let version = versi_bot(ctx);
    let pref = prefix(ctx);
    let status = if ctx.is_premium {
        ctx.tr(mk::STATUS_PREMIUM_BADGE).to_string()
    } else if ctx.is_owner {
        ctx.tr(mk::STATUS_OWNER_BADGE).to_string()
    } else {
        ctx.tr(mk::STATUS_FREE_BADGE).to_string()
    };
    let greet = sapa(ctx);
    let body = fill(
        &ctx.tr(mk::V5_BODY),
        &[
            ("name", &ctx.push_name),
            ("bot", &bot.bot.name),
            ("dev", &bot.bot.developer),
            ("runtime", &runtime(ctx, ctx.uptime_secs)),
            ("version", &version),
            ("status", &status),
            (
                "number",
                ctx.sender.split('@').next().unwrap_or(&ctx.sender),
            ),
            ("greet", &greet),
        ],
    );

    let cuaca = cuaca(ctx, "Jakarta");
    Reply::interactive(body)
        .with_footer(ctx.tr(mk::FOOTER_SELECT).to_string())
        .with_header(header_video(ctx))
        .with_message_params(params_offer(&greet))
        .with_button_card(InteractiveButton::empty(""))
        .with_button_card(InteractiveButton::quick_reply(
            ctx.tr(mk::BTN_ALLMENU_DECO).to_string(),
            format!("{pref}allmenu"),
        ))
        .with_button_card(InteractiveButton::quick_reply(
            ctx.tr(mk::BTN_RULES_DECO).to_string(),
            format!("{pref}rules"),
        ))
        .with_context(
            CardContext::new()
                .mention(ctx.sender.clone())
                .forwarded(9)
                .newsletter(bot.saluran.id.clone(), bot.saluran.name.clone())
                .quote(CardQuote::Location {
                    latitude: 0.0,
                    longitude: 0.0,
                    name: cuaca,
                    thumbnail: thumbnail(ctx, "foto"),
                }),
        )
}

/// Kartu dengan header lokasi.
fn varian_6(ctx: &Ctx) -> Reply {
    let bot = ctx.config();
    let pref = prefix(ctx);
    let cuaca = cuaca(ctx, "Jakarta");
    Reply::interactive(build_menu_text(ctx))
        .with_header(CardHeader::new().location(CardLocation {
            latitude: 0.0,
            longitude: 0.0,
            name: bot.bot.name.clone(),
            address: Some(cuaca),
            thumbnail: thumbnail(ctx, "foto"),
        }))
        .with_message_params(params_offer(&sapa(ctx)))
        .with_button_card(InteractiveButton::empty(""))
        .with_button_card(InteractiveButton::quick_reply(
            ctx.tr(mk::BTN_ALLMENU_DECO).to_string(),
            format!("{pref}allmenu"),
        ))
        .with_button_card(InteractiveButton::quick_reply(
            ctx.tr(mk::BTN_RULES_DECO).to_string(),
            format!("{pref}rules"),
        ))
        .with_context(
            CardContext::new()
                .mention(ctx.sender.clone())
                .forwarded(9)
                .quote_trigger(),
        )
}

/// Kartu bot/user info + header gambar + badge `limited_time_offer`,
/// tombol NativeFlow: daftar menu (list kategori ber-section +
/// highlight_label, barisnya ke `menucat` karena `.menu <cat>` hanya
/// ditangani varian 16), all menu,
/// owner. Semua nilai template dari config/store/user data, bukan hardcode.
fn varian_7(ctx: &Ctx) -> Reply {
    let bot = ctx.config();
    let pref = prefix(ctx);
    let nama_bot = if bot.bot.name.is_empty() {
        "Bot"
    } else {
        bot.bot.name.as_str()
    };
    let pengembang = if bot.bot.developer.is_empty() {
        "Owner"
    } else {
        bot.bot.developer.as_str()
    };
    let terdaftar = ctx
        .user_field("isRegistered")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let koin = ctx.user_field("koin").and_then(|v| v.as_i64()).unwrap_or(0);
    let exp = ctx
        .user_field("exp")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .max(0);
    let level = calculate_level(exp);
    let exp_dalam_level = exp - (level - 1) * EXP_PER_LEVEL;
    // Limit = field kanonis `energi`: field legacy `limit` dimigrasikan
    // store ke `energi` lalu dihapus, jadi tidak pernah ada di data user.
    // Premium/owner dan sentinel `UNLIMITED` tak terbatas; field absen
    // memakai tier default yang sama dengan plugin energi.
    let energi = ctx.user_field("energi").and_then(|v| v.as_i64());
    let limit = if ctx.is_premium || ctx.is_owner || energi == Some(UNLIMITED) {
        "∞".to_string()
    } else {
        thousands_id(energi.unwrap_or(ENERGI_DEFAULT).max(0) as f64)
    };
    // Sentinel koin tak terbatas sama seperti energi.
    let saldo = if koin == UNLIMITED {
        "∞".to_string()
    } else {
        thousands_id(koin.max(0) as f64)
    };

    let body = fill(
        &ctx.tr(mk::V7_BODY),
        &[
            ("bot", &math_bold_italic(nama_bot)),
            ("dev", pengembang),
            ("version", &versi_bot(ctx)),
            ("users", &thousands_id(ctx.store_users as f64)),
            (
                "registered",
                &ctx.tr(if terdaftar {
                    mk::V7_REGISTERED_YES
                } else {
                    mk::V7_REGISTERED_NO
                }),
            ),
            ("saldo", &saldo),
            ("exp", &thousands_id(exp_dalam_level as f64)),
            ("exp_max", &thousands_id(EXP_PER_LEVEL as f64)),
            ("level", &level.to_string()),
            ("limit", &limit),
        ],
    );

    let kategori = kategori_perintah(ctx);
    let mut konteks = CardContext::new().mention(ctx.sender.clone()).forwarded(99);
    if let Some(stiker) = stiker_fake(ctx) {
        konteks = konteks.quote(CardQuote::Sticker { source: stiker });
    }
    Reply::interactive(body)
        .with_footer(fill(&ctx.tr(mk::V7_FOOTER), &[("prefix", pref)]))
        .with_header(header_v7(ctx, nama_bot))
        .with_params(params_v7(ctx, nama_bot))
        .with_button_card(InteractiveButton::select(&daftar_menu_v7_list(
            ctx, pref, &kategori,
        )))
        .with_button_card(InteractiveButton::quick_reply(
            format!("📑 {}", smallcaps(&ctx.tr(mk::RUBBY_ALL_MENU))),
            format!("{pref}allmenu"),
        ))
        .with_button_card(InteractiveButton::quick_reply(
            format!("👑 {}", smallcaps(&ctx.tr(mk::RUBBY_OWNER))),
            format!("{pref}owner"),
        ))
        .with_context(konteks)
}

/// Pratinjau tautan (bukan kartu).
fn varian_8(ctx: &Ctx) -> Reply {
    let bot = ctx.config();
    let pref = prefix(ctx);
    let level = ctx
        .user_field("level")
        .and_then(|v| v.as_i64())
        .unwrap_or(1);
    let rank = match level {
        10..=19 => ctx.tr(mk::RANK_ELITE),
        20..=39 => ctx.tr(mk::RANK_MASTER),
        40..=59 => ctx.tr(mk::RANK_GRANDMASTER),
        60..=79 => ctx.tr(mk::RANK_EPIC),
        80..=99 => ctx.tr(mk::RANK_LEGEND),
        _ => ctx.tr(mk::RANK_WARRIOR),
    };
    let jabatan = if ctx.is_owner {
        ctx.tr(mk::V8_ROLE_OWNER)
    } else if ctx.is_premium {
        ctx.tr(mk::V8_ROLE_PREMIUM)
    } else {
        ctx.tr(mk::V8_ROLE_USER)
    };
    let koin = ctx.user_field("koin").and_then(|v| v.as_i64()).unwrap_or(0);
    let exp = ctx.user_field("exp").and_then(|v| v.as_i64()).unwrap_or(0);
    let hari = ctx
        .user_field("activeDays")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);

    let mut body = fill(
        &ctx.tr(mk::V8_BODY),
        &[
            ("role", &jabatan),
            ("rank", &rank),
            ("level", &level.to_string()),
            ("coin", &koin.to_string()),
            ("exp", &exp.to_string()),
            ("name", &ctx.push_name),
            ("days", &hari.to_string()),
        ],
    );
    body.push_str(&readmore());
    let peta = [
        ("info", mk::V8_CAT_INFO),
        ("jadibot", mk::V8_CAT_JADIBOT),
        ("economy", mk::V8_CAT_ECONOMY),
        ("main", mk::V8_CAT_MAIN),
        ("owner", mk::V8_CAT_OWNER),
    ];
    for (cat, cmds) in kategori_perintah(ctx) {
        let nama = peta
            .iter()
            .find(|(k, _)| *k == cat.to_lowercase())
            .map_or_else(|| cat.to_uppercase(), |(_, key)| ctx.tr(key).to_string());
        body.push_str(&format!("*{nama}*\n"));
        for cmd in cmds {
            body.push_str(&format!("⇨ {pref}{cmd}\n"));
        }
        body.push('\n');
    }
    let body = body.trim_end().to_string();

    Reply::text(format!("{} {body}", bot.info.website))
}

/// di Rust `MediaSource::path` yang hilang menggagalkan SELURUH kiriman, jadi
/// header media hanya dipasang kalau berkasnya ada.
fn aset_ada(ctx: &Ctx, nama: &str, bawaan: &str) -> Option<MediaSource> {
    let jalur = ctx.config().assets.get(nama).unwrap_or(bawaan);
    match ctx.berkas().ada(jalur) {
        true => Some(MediaSource::path(jalur)),
        // tanpa log hilangnya header tak bisa dibedakan dari bug kirim.
        false => {
            tracing::warn!(aset = %jalur, "aset header kartu tidak ada, kartu dikirim tanpa gambar");
            None
        }
    }
}

/// Header gambar `foto` (atau header kosong bila aset hilang).
fn header_foto(ctx: &Ctx) -> CardHeader {
    match aset_ada(ctx, "foto", "./assets/image/foto.jpeg") {
        Some(foto) => CardHeader::new().image(foto),
        None => CardHeader::new(),
    }
}

/// Header kanonis nativeFlow varian 7: title nama bot, subtitle website bot
/// (bila terisi), media gambar `foto`. Aset foto hilang = title/subtitle
/// tetap tampil, `has_media_attachment` mengikuti ada/tidaknya media.
fn header_v7(ctx: &Ctx, nama_bot: &str) -> CardHeader {
    let mut header = CardHeader::new().title(nama_bot);
    let website = &ctx.config().bot.website;
    if !website.is_empty() {
        header = header.subtitle(website.clone());
    }
    if let Some(foto) = aset_ada(ctx, "foto", "./assets/image/foto.jpeg") {
        header = header.image(foto);
    }
    header
}

/// Header gambar `foto` + subtitle nama bot (varian 3).
fn header_foto_subtitle(ctx: &Ctx, subtitle: &str) -> CardHeader {
    match aset_ada(ctx, "foto", "./assets/image/foto.jpeg") {
        Some(foto) => CardHeader::new().subtitle(subtitle).image(foto),
        None => CardHeader::new().subtitle(subtitle),
    }
}

/// Header video `mp4` (varian 5).
fn header_video(ctx: &Ctx) -> CardHeader {
    match aset_ada(ctx, "mp4", "./assets/video/mp4.mp4") {
        Some(mp4) => CardHeader::new().video_gif(mp4),
        None => CardHeader::new(),
    }
}

fn varian_aktif(ctx: &Ctx) -> i64 {
    ctx.setting_i64(SETTING_VARIANT)
        .filter(|v| *v > 0)
        .unwrap_or(DEFAULT_VARIANT)
}

/// Varian 16 — menu utama persis (pilih
///
/// registry tampil (termasuk `owner`). Command per kategori diurut
fn varian_interaktif(ctx: &Ctx) -> Reply {
    let bot = ctx.config();
    let pref = prefix(ctx);
    let sub = ctx
        .args
        .first()
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    // (kategori, daftar perintah aktif serupanya) — alfabetis, tanpa filter
    let registry = |c: &Ctx| -> Vec<(String, Vec<String>)> {
        let mut hitung: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for p in oktz_plugin_api::all_plugins() {
            if !p.meta.is_enabled {
                continue;
            }
            let cat = p.meta.category.clone();
            if cat.is_empty() {
                continue;
            }
            for nama in crate::common::nama_perintah(&p.meta) {
                hitung
                    .entry(cat.clone())
                    .or_default()
                    .push(nama.to_string());
            }
        }
        let mut hasil: Vec<(String, Vec<String>)> = hitung
            .into_iter()
            .map(|(cat, mut cmds)| {
                cmds.sort();
                cmds.dedup();
                (cat, cmds)
            })
            .collect();
        let _ = c; // konteks argumen dipakai pemanggil; registry murni.
        hasil.sort_by_key(|a| a.0.to_lowercase());
        hasil
    };

    let cats = registry(ctx);
    let total: usize = cats.iter().map(|(_, c)| c.len()).sum();

    let tr = |key: &'static str| smallcaps(&ctx.tr(key));

    let greeting: String = match jakarta_parts(now_ms()).3 {
        4..=10 => format!("{} 🌄", tr(mk::GREET_MORNING)),
        11..=14 => format!("{} ☀️", tr(mk::GREET_AFTERNOON)),
        15..=17 => format!("{} 🌇", tr(mk::GREET_EVENING)),
        _ => format!("{} 🌙", tr(mk::GREET_NIGHT)),
    };

    let display: String = if ctx.sender.ends_with("@lid") {
        if ctx.push_name.is_empty() {
            "User".to_string()
        } else {
            ctx.push_name.clone()
        }
    } else {
        let num: String = ctx.sender.chars().filter(char::is_ascii_digit).collect();
        if num.is_empty() {
            if ctx.push_name.is_empty() {
                "User".to_string()
            } else {
                ctx.push_name.clone()
            }
        } else {
            format!("@{num}")
        }
    };

    let status = if ctx.is_owner {
        tr(mk::RUBBY_OWNER)
    } else if ctx.is_premium {
        tr(mk::RUBBY_PREMIUM)
    } else {
        tr(mk::RUBBY_FREE_USER)
    };
    let nama_bot = bot.bot.name.clone();
    let galat_uptime = format!(
        "• {} : *{}*\n• {} : {}\n• {} : {}\n• {} : {}\n• {} : {}",
        tr(mk::RUBBY_STATUS),
        status,
        tr(mk::RUBBY_UPTIME),
        uptime(ctx.uptime_secs),
        tr(mk::RUBBY_SERVER_UPTIME),
        server_uptime(ctx.uptime_secs),
        tr(mk::RUBBY_MODE),
        tr(mk::RUBBY_PUBLIC),
        tr(mk::RUBBY_PREFIX),
        pref
    );

    let section = |cat: &str, cmds: &[String]| {
        let mut s = format!(
            "{} *{}*\n",
            emoji_kategori_list(cat),
            smallcaps(&cat.to_uppercase())
        );
        for cmd in cmds {
            s.push_str(&format!("• {pref}{}\n", smallcaps(cmd)));
        }
        s.trim_end().to_string()
    };

    let menu_kategori: Vec<(String, Vec<String>)> = if sub == "all" {
        cats.clone()
    } else if let Some((c, cmds)) = cats.iter().find(|(c, _)| c.eq_ignore_ascii_case(&sub)) {
        vec![(c.clone(), cmds.clone())]
    } else {
        Vec::new()
    };

    let footer = if sub == "all" {
        let mut teks = format!(
            "{greeting}, {display} 👋\n{}\n\n{galat_uptime}\n\n",
            tr(mk::RUBBY_ALL_FEATURES)
        );
        for (cat, cmds) in &menu_kategori {
            teks.push_str(&section(cat, cmds));
            teks.push_str("\n\n");
        }
        teks.push_str(&format!(
            "{}: {total} {}",
            tr(mk::RUBBY_TOTAL),
            tr(mk::RUBBY_COMMANDS)
        ));
        teks
    } else if let Some((cat, cmds)) = menu_kategori.first() {
        format!(
            "{greeting}, {display} 👋\n\n{galat_uptime}\n\n{}",
            section(cat, cmds)
        )
    } else {
        format!(
            "{greeting}, {display} 👋\n{} *{}*!\n\n{galat_uptime}\n\n{}:\n{pref}menu <{}>\n{pref}menu all",
            tr(mk::RUBBY_WELCOME),
            smallcaps(&nama_bot),
            tr(mk::RUBBY_CHOOSE),
            tr(mk::RUBBY_CATEGORY)
        )
    };

    let kategori: Vec<String> = cats.iter().map(|(cat, _)| cat.clone()).collect();
    let list = daftar_menu_list(ctx, pref, &kategori, "menu", true);

    let header = CardHeader::new().subtitle(bot.info.website.clone());
    let mut reply = Reply::interactive(fill(&ctx.tr(mk::RUBBY_BODY), &[("bot", &nama_bot)]))
        .with_footer(footer)
        .with_button_card(InteractiveButton::select(&list))
        .with_button_card(InteractiveButton::quick_reply(
            format!("👑 {}", tr(mk::RUBBY_OWNER)),
            format!("{pref}owner"),
        ))
        .with_params(params_lto(ctx, &nama_bot))
        .with_context(CardContext::new().mention(ctx.sender.clone()).quote_order());
    if let Some(aset) = ctx.config().assets.get("foto")
        && ctx.berkas().ada(aset)
    {
        reply = reply.with_header_card(header.image(MediaSource::path(aset)));
    } else {
        reply = reply.with_header(header);
    }
    reply
}

/// Server uptime dari `/proc/uptime` (Linux); jatuh ke uptime bot.
fn server_uptime(bot_uptime: u64) -> String {
    if let Ok(isi) = std::fs::read_to_string("/proc/uptime")
        && let Some(pertama) = isi.split_whitespace().next()
        && let Ok(v) = pertama.parse::<f64>()
    {
        return uptime(v as u64);
    }
    uptime(bot_uptime)
}

#[plugin(
    name = "menu",
    alias = ["help", "bantuan", "commands", "m"],
    category = "main",
    description = "Menampilkan menu utama bot",
    usage = ".menu",
    example = ".menu",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false
)]
pub fn menu(ctx: Ctx) -> Reply {
    match varian_aktif(&ctx) {
        1 => varian_1(&ctx),
        2 => varian_2(&ctx),
        3 => varian_3(&ctx),
        4 => varian_4(&ctx),
        5 => varian_5(&ctx),
        6 => varian_6(&ctx),
        7 => varian_7(&ctx),
        8 => varian_8(&ctx),
        16 => varian_interaktif(&ctx),
        _ => Reply::text(build_menu_text(&ctx)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::config::Runtime;

    fn ctx() -> Ctx {
        Ctx {
            prefix: ".".into(),
            push_name: "Oktz".into(),
            sender: "628111@s.whatsapp.net".into(),
            uptime_secs: 90_061,
            config: std::sync::Arc::new(Runtime {
                bot: oktz_plugin_api::config::BotInfo {
                    name: "Oktz Bot".into(),
                    version: "3.3.1".into(),
                    developer: "Zann".into(),
                    website: String::new(),
                },
                info: oktz_plugin_api::config::Info {
                    website: "https://oktzz.xyz".into(),
                    grupwa: String::new(),
                },
                ..Runtime::default()
            }),
            ..Ctx::default()
        }
    }

    fn teks(r: Reply) -> String {
        r.text_body().unwrap_or_default().to_string()
    }

    fn kartu_pertama(r: &Reply) -> oktz_plugin_api::kartu::Kartu {
        match r {
            Reply::Interactive { kartu } => (**kartu).clone(),
            Reply::Sequence(list) => match list.first() {
                Some(Reply::Interactive { kartu }) => (**kartu).clone(),
                lain => panic!("elemen pertama Sequence bukan kartu: {lain:?}"),
            },
            lain => panic!("bukan kartu: {lain:?}"),
        }
    }

    #[test]
    fn memuat_info_user_bot_dan_daftar_kategori() {
        let t = build_menu_text(&ctx());
        assert!(t.contains("Oktz Bot"), "{t}");
        assert!(t.contains("Zann"), "{t}");
        assert!(t.contains("Nama : Oktz"), "{t}");
        assert!(t.contains("Nomor : 628111"), "{t}");
        assert!(t.contains("Uptime : 1d 1h 1m 1s"), "{t}");
        assert!(t.contains(".menucat main 🏠"), "{t}");
        assert!(!t.contains(".menucat owner"), "owner bukan owner: {t}");
    }

    #[test]
    fn owner_melihat_kategori_owner() {
        let mut c = ctx();
        c.is_owner = true;
        let t = build_menu_text(&c);
        assert!(t.contains(".menucat owner 👑"), "{t}");
        assert!(t.contains("Status : Owner"), "{t}");
    }

    #[test]
    fn kategori_md_menyembunyikan_panel_pushkontak_store() {
        let semua: Vec<_> = kategori(&ctx()).into_iter().map(|(c, _)| c).collect();
        for cat in ["panel", "pushkontak", "store"] {
            assert!(
                !semua.contains(&cat),
                "{cat} harus disembunyikan: {semua:?}"
            );
        }
    }

    #[test]
    fn semua_kategori_terdaftar_punya_emoji() {
        let semua = kategori(&ctx());
        assert!(semua.iter().all(|(_, n)| *n > 0));
    }

    #[test]
    fn mono_upper_bold_memetakan_huruf_kapital() {
        assert_eq!(mono_upper_bold("main"), "𝗠𝗔𝗜𝗡");
        assert_eq!(mono_upper_bold("tools"), "𝗧𝗢𝗢𝗟𝗦");
    }

    #[test]
    fn math_bold_italic_memetakan_huruf_dan_membiarkan_sisanya() {
        assert_eq!(math_bold_italic("Lyneva Ultra"), "𝑳𝒚𝒏𝒆𝒗𝒂 𝑼𝒍𝒕𝒓𝒂");
        assert_eq!(math_bold_italic("Bot-2!"), "𝑩𝒐𝒕-2!");
    }

    fn ctx_v7() -> Ctx {
        Ctx {
            settings: json!({ "menuVariant": 7 }),
            store_users: 420,
            user_data: json!({
                "isRegistered": false,
                "koin": 50000,
                "exp": 260,
                "energi": 65,
            }),
            config: std::sync::Arc::new(Runtime {
                bot: oktz_plugin_api::config::BotInfo {
                    name: "Lyneva Ultra".into(),
                    version: "1.2.0".into(),
                    developer: "Nimzz".into(),
                    website: String::new(),
                },
                owner: oktz_plugin_api::config::Owner {
                    name: "Nimzz".into(),
                    number: vec!["6281234567890".into()],
                },
                ..Runtime::default()
            }),
            ..ctx()
        }
    }

    #[test]
    fn varian_tujuh_template_bot_user_info_dinamis() {
        let r = menu(ctx_v7());
        assert!(
            matches!(r.without_mutations(), Reply::Interactive { .. }),
            "kartu tunggal, bukan Sequence"
        );
        let kartu = kartu_pertama(r.without_mutations());
        let body = &kartu.body;
        for baris in [
            "    ⟢━━❪ *`ʙᴏᴛ ɪɴғᴏ`* ❫━━⟣",
            "  • 🤖 ɴᴀᴍᴀ : ⋆.˚ 𝑳𝒚𝒏𝒆𝒗𝒂 𝑼𝒍𝒕𝒓𝒂 🪵✨",
            "  • 👑 ᴏᴡɴᴇʀ : Nimzz",
            "  • ⚡ ᴘʀᴇғɪx : ᴍᴜʟᴛɪ ᴘʀᴇғɪx",
            "  • 📦 ᴠᴇʀsɪ : 1.2.0",
            "  • 👥 ᴜsᴇʀ : 420 ᴜsᴇʀs",
            "    ⟢━━❪ *`ᴜsᴇʀ ɪɴғᴏ`* ❫━━⟣",
            "  • 🪪 ʀᴇɢɪsᴛᴇʀ : ɴᴏ ❌",
            "  • 💰 sᴀʟᴅᴏ : ʀᴘ 50.000",
            "  • 📈 ᴇxᴘ : 260 / 10.000",
            "  • 🎯 ʟᴇᴠᴇʟ : 1",
            "  • 📌 ʟɪᴍɪᴛ : 65 ʟɪᴍɪᴛ",
            "𝑳𝒚𝒏𝒆𝒗𝒂 𝑼𝒍𝒕𝒓𝒂 • 𝑴𝑫 🗻",
        ] {
            assert!(body.contains(baris), "hilang {baris:?}: {body}");
        }
        // Blok kategori teks lama sudah dibuang: body hanya template,
        // tanpa readmore dan tanpa daftar kategori.
        assert!(!body.contains('\u{200e}'), "tanpa readmore: {body}");
        assert!(!body.contains("MENU CATEGORY"), "{body}");
        assert!(!body.contains("▸"), "{body}");
        assert!(!body.contains("fitur"), "{body}");
        assert_eq!(
            kartu.footer.as_deref(),
            Some("Pilih dari tombol di bawah 👇 atau ketik .menucat <kategori>")
        );
    }

    #[test]
    fn varian_tujuh_nilai_mengikuti_data_bukan_contoh() {
        let mut c = ctx_v7();
        c.is_premium = true;
        c.store_users = 1_234;
        c.user_data = json!({
            "isRegistered": true,
            "koin": 750,
            "exp": 12_500,
            "energi": 3,
        });
        c.config = std::sync::Arc::new(Runtime {
            bot: oktz_plugin_api::config::BotInfo {
                name: "Zeta Bot".into(),
                version: "9.9".into(),
                developer: "Sari".into(),
                website: String::new(),
            },
            ..Runtime::default()
        });
        let kartu = kartu_pertama(menu(c).without_mutations());
        let body = &kartu.body;
        for baris in [
            "  • 🤖 ɴᴀᴍᴀ : ⋆.˚ 𝒁𝒆𝒕𝒂 𝑩𝒐𝒕 🪵✨",
            "  • 👑 ᴏᴡɴᴇʀ : Sari",
            "  • 📦 ᴠᴇʀsɪ : 9.9",
            "  • 👥 ᴜsᴇʀ : 1.234 ᴜsᴇʀs",
            "  • 🪪 ʀᴇɢɪsᴛᴇʀ : ʏᴇs ✅",
            "  • 💰 sᴀʟᴅᴏ : ʀᴘ 750",
            "  • 📈 ᴇxᴘ : 2.500 / 10.000",
            "  • 🎯 ʟᴇᴠᴇʟ : 2",
            "  • 📌 ʟɪᴍɪᴛ : ∞ ʟɪᴍɪᴛ",
            "𝒁𝒆𝒕𝒂 𝑩𝒐𝒕 • 𝑴𝑫 🗻",
        ] {
            assert!(body.contains(baris), "hilang {baris:?}: {body}");
        }
        for sisa in ["𝑳𝒚𝒏𝒆𝒗𝒂", "Nimzz", "1.2.0", "420", "50.000", "65 ʟɪᴍɪᴛ"]
        {
            assert!(
                !body.contains(sisa),
                "sisa contoh hardcode {sisa:?}: {body}"
            );
        }
    }

    #[test]
    fn varian_tujuh_sentinel_tak_terbatas_dan_batas_level() {
        // Bentuk data produksi: limit hidup di field `energi` (field legacy
        // `limit` dihapus store), sentinel -1 = tak terbatas untuk energi
        // maupun koin.
        let mut c = ctx_v7();
        c.user_data = json!({
            "isRegistered": true,
            "koin": -1,
            "exp": 10_000,
            "energi": -1,
            "limit": 65,
        });
        let body = kartu_pertama(menu(c).without_mutations()).body;
        for baris in [
            "  • 💰 sᴀʟᴅᴏ : ʀᴘ ∞",
            "  • 📈 ᴇxᴘ : 0 / 10.000",
            "  • 🎯 ʟᴇᴠᴇʟ : 2",
            "  • 📌 ʟɪᴍɪᴛ : ∞ ʟɪᴍɪᴛ",
        ] {
            assert!(body.contains(baris), "hilang {baris:?}: {body}");
        }
        assert!(
            !body.contains("65 ʟɪᴍɪᴛ"),
            "field legacy limit tidak boleh dibaca: {body}"
        );

        // Energi absen memakai tier default plugin energi.
        let mut c = ctx_v7();
        c.user_data = json!({ "isRegistered": false, "koin": 0, "exp": 0 });
        let body = kartu_pertama(menu(c).without_mutations()).body;
        assert!(body.contains("  • 📌 ʟɪᴍɪᴛ : 99.999 ʟɪᴍɪᴛ"), "{body}");
    }

    #[test]
    fn varian_tujuh_header_title_subtitle_website_tanpa_foto() {
        // Website terisi jadi subtitle; aset foto tidak ada di ctx_v7,
        // title/subtitle tetap tampil tanpa media.
        let mut c = ctx_v7();
        let mut runtime = (*c.config).clone();
        runtime.bot.website = "https://oktzz.xyz".into();
        c.config = std::sync::Arc::new(runtime);
        let kartu = kartu_pertama(menu(c).without_mutations());
        let header = kartu.header.as_ref().expect("header");
        assert_eq!(header.title.as_deref(), Some("Lyneva Ultra"));
        assert_eq!(header.subtitle.as_deref(), Some("https://oktzz.xyz"));
        assert!(header.media.is_none(), "foto hilang = tanpa media");
    }

    #[test]
    fn varian_tujuh_params_lto_header_gambar_dan_tiga_tombol() {
        use oktz_plugin_api::berkas::{Berkas, BerkasPalsu};

        let berkas = BerkasPalsu::baru();
        berkas
            .tulis("./assets/image/foto.jpeg", &[1, 2, 3])
            .unwrap();
        let mut c = ctx_v7();
        c.berkas = std::sync::Arc::new(berkas);
        let r = menu(c);
        assert!(
            matches!(r.without_mutations(), Reply::Interactive { .. }),
            "kartu tunggal, bukan Sequence"
        );
        let kartu = kartu_pertama(r.without_mutations());
        let params = kartu.params.as_ref().expect("params").nilai();
        assert_eq!(params["limited_time_offer"]["text"], "Oktz Bots");
        assert_eq!(params["limited_time_offer"]["url"], "https://oktz.qzz.io");
        assert_eq!(
            params["limited_time_offer"]["copy_code"],
            "Kode Oktz | Lyneva Ultra"
        );
        assert!(
            params["limited_time_offer"]["expiration_time"]
                .as_i64()
                .is_some(),
            "expiration_time harus angka"
        );
        // Bottom sheet limit 1: satu tombol pembuka di thread, tiga tombol
        // menu terlipat di sheet (tanpa ini ketiganya tampil bertumpuk).
        assert_eq!(params["bottom_sheet"]["in_thread_buttons_limit"], 1);
        assert_eq!(
            params["bottom_sheet"]["list_title"],
            "Please select the menu"
        );
        assert_eq!(params["bottom_sheet"]["button_title"], "📋 ᴅᴀꜰᴛᴀʀ ᴍᴇɴᴜ");
        assert_eq!(
            params["bottom_sheet"]["divider_indices"],
            json!([1, 2, 999])
        );
        assert!(
            params.get("tap_target_configuration").is_none(),
            "tanpa placeholder tap_target: {params:?}"
        );
        let header = kartu.header.as_ref().expect("header");
        assert!(header.media.is_some(), "header gambar foto");
        assert!(!header.video, "bukan header video");
        // Header kanonis nativeFlow: title nama bot; website kosong di
        // ctx_v7 = tanpa subtitle.
        assert_eq!(header.title.as_deref(), Some("Lyneva Ultra"));
        assert_eq!(header.subtitle, None);
        // Tiga tombol NativeFlow berurutan: daftar menu (list), all menu,
        // owner — dua terakhir single button quick_reply.
        assert_eq!(kartu.buttons.len(), 3);
        assert_eq!(kartu.buttons[0].name, "single_select");
        assert_eq!(kartu.buttons[1].name, "quick_reply");
        assert_eq!(kartu.buttons[1].params["display_text"], "📑 ꜱᴇᴍᴜᴀ ᴍᴇɴᴜ");
        assert_eq!(kartu.buttons[1].params["id"], ".allmenu");
        assert_eq!(kartu.buttons[2].name, "quick_reply");
        assert_eq!(kartu.buttons[2].params["display_text"], "👑 ᴏᴡɴᴇʀ");
        assert_eq!(kartu.buttons[2].params["id"], ".owner");

        // List daftar menu ber-section + highlight_label; baris kategori ke
        // menucat (bukan .menu <cat> yang hanya ditangani varian 16), tanpa
        // baris semua-menu, kategori owner tersembunyi untuk non-owner.
        let list = kartu.buttons[0].params.nilai();
        assert_eq!(list["title"], "ᴅᴀꜰᴛᴀʀ ᴍᴇɴᴜ");
        let sections = list["sections"].as_array().unwrap();
        assert!(sections.len() > 1, "multi-section: {sections:?}");
        for section in sections {
            assert!(
                section["title"].as_str().is_some_and(|t| !t.is_empty()),
                "section bertitle: {section:?}"
            );
            assert!(
                section["highlight_label"]
                    .as_str()
                    .is_some_and(|h| !h.is_empty()),
                "section ber-highlight: {section:?}"
            );
            assert!(
                !section["rows"].as_array().unwrap().is_empty(),
                "tidak ada section kosong: {section:?}"
            );
        }
        // Section pertama Menu Utama, baris pertamanya kategori main (yang
        // kena badge highlight di WhatsApp).
        assert_eq!(sections[0]["title"], "⚙️ Menu Utama");
        assert_eq!(sections[0]["highlight_label"], "Sering Dipakai");
        let baris_main = &sections[0]["rows"][0];
        assert_eq!(baris_main["id"], ".menucat main");
        assert_eq!(baris_main["title"], "🏠 Main Menu");
        let deskripsi_main = baris_main["description"].as_str().unwrap();
        assert!(
            deskripsi_main.starts_with("Menu utama bot • ")
                && deskripsi_main.ends_with(" fitur")
                && deskripsi_main.chars().any(|c| c.is_ascii_digit()),
            "deskripsi + jumlah fitur dinamis: {deskripsi_main}"
        );
        let rows: Vec<_> = sections
            .iter()
            .flat_map(|s| s["rows"].as_array().unwrap().iter())
            .collect();
        assert!(
            rows.iter().all(|r| r["id"]
                .as_str()
                .unwrap_or_default()
                .starts_with(".menucat ")),
            "semua baris ke menucat: {rows:?}"
        );
        assert!(
            !rows.iter().any(|r| r["id"] == ".menu all"),
            "tanpa baris semua-menu di list: {rows:?}"
        );
        assert!(
            !rows.iter().any(|r| r["id"] == ".menucat owner"),
            "kategori owner tersembunyi untuk non-owner: {rows:?}"
        );
        // Section/kategori hantu tidak dipaksa ada: premium/economy/jpm
        // tidak ada di registry, panel/store/pushkontak selalu tersembunyi
        // mode md — tidak ada section Premium/Digital & Server.
        for section in sections {
            let judul = section["title"].as_str().unwrap_or_default();
            assert!(
                !judul.contains("Premium") && !judul.contains("Digital"),
                "section hantu tampil: {section:?}"
            );
        }
        for hantu in ["premium", "economy", "jpm", "panel", "store", "pushkontak"] {
            assert!(
                !rows.iter().any(|r| r["id"] == format!(".menucat {hantu}")),
                "kategori hantu {hantu} tampil: {rows:?}"
            );
        }
        // Semua kategori nyata terpetakan: urutan section persis, tanpa
        // Lainnya, id baris unik, NSFW bukan baris pertama section mana pun
        // (badge highlight tidak menempel ke NSFW).
        let judul_section: Vec<_> = sections
            .iter()
            .map(|s| s["title"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(
            judul_section,
            [
                "⚙️ Menu Utama",
                "🎮 Hiburan & Game",
                "🛠️ Sosial & Tools",
                "🤖 AI & Teknologi",
                "ℹ️ Informasi Bot"
            ]
        );
        let mut id_baris: Vec<_> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
        let total_baris = id_baris.len();
        id_baris.sort_unstable();
        id_baris.dedup();
        assert_eq!(id_baris.len(), total_baris, "id baris dobel: {rows:?}");
        for section in sections {
            assert_ne!(
                section["rows"][0]["id"], ".menucat nsfw",
                "NSFW kena badge highlight: {section:?}"
            );
        }
    }

    #[test]
    fn daftar_menu_v7_kategori_tak_dikenal_masuk_lainnya() {
        let c = ctx_v7();
        let kategori: Vec<(&str, Vec<String>)> = vec![
            ("main", vec!["menu".to_string()]),
            (
                "zzzunknown",
                vec!["a".to_string(), "b".to_string(), "c".to_string()],
            ),
        ];
        let list = daftar_menu_v7_list(&c, ".", &kategori);
        assert_eq!(list.sections.len(), 2);
        assert_eq!(list.sections[0].title.as_deref(), Some("⚙️ Menu Utama"));
        assert_eq!(list.sections[1].title.as_deref(), Some("📦 Lainnya"));
        assert_eq!(
            list.sections[1].highlight_label.as_deref(),
            Some("Tambahan")
        );
        let baris = &list.sections[1].rows[0];
        assert_eq!(baris.id, ".menucat zzzunknown");
        assert_eq!(baris.title, "📁 Zzzunknown Menu");
        assert_eq!(baris.description.as_deref(), Some("3 fitur"));
    }

    #[test]
    fn varian_bawaan_adalah_tiga() {
        assert_eq!(varian_aktif(&ctx()), 3);
        let mut c = ctx();
        c.settings = json!({ "menuVariant": 5 });
        assert_eq!(varian_aktif(&c), 5);
    }

    #[test]
    fn library_dan_versi_mengikuti_config() {
        for varian in [1, 2, 3] {
            let mut c = ctx();
            c.settings = json!({ "menuVariant": varian });
            let r = menu(c);
            let kartu = kartu_pertama(r.without_mutations());
            let teks = format!("{}\n{}", kartu.body, kartu.footer.unwrap_or_default());
            assert!(teks.contains("oktz-wa"), "varian {varian}: {teks}");
            assert!(teks.contains("3.3.1"), "varian {varian}: {teks}");
            assert!(!teks.contains("foto-baileys"), "varian {varian}: {teks}");
            assert!(!teks.contains("OnigiS"), "varian {varian}: {teks}");
        }
    }

    #[test]
    fn versi_kosong_memakai_default_config() {
        let c = Ctx::default();
        assert_eq!(versi_bot(&c), oktz_core::config::BotInfo::default().version);
        assert_eq!(versi_bot(&c), "3.3.1");
    }

    #[test]
    fn varian_tiga_menghasilkan_kartu_dengan_tombol() {
        let r = menu(ctx());
        let kartu = kartu_pertama(r.without_mutations());
        let body = &kartu.body;
        let footer = &kartu.footer;
        let buttons = &kartu.buttons;
        assert!(body.contains("Hello Brother"), "{body}");
        assert_eq!(
            footer.as_deref(),
            Some("🍔 Silahkan pilih dari salah satu tombol di bawah")
        );
        assert_eq!(buttons.len(), 3, "list + owner + allmenu");
        assert_eq!(buttons[0].name, "single_select");
        assert_eq!(buttons[1].name, "quick_reply");
        assert_eq!(buttons[2].name, "quick_reply");
        assert_eq!(buttons[1].params["id"], ".owner");
        assert_eq!(buttons[2].params["id"], ".allmenu");
    }

    #[test]
    fn varian_satu_menghasilkan_kartu_dengan_dua_daftar() {
        let mut c = ctx();
        c.settings = json!({ "menuVariant": 1 });
        let r = menu(c);
        let kartu = kartu_pertama(r.without_mutations());
        let body = &kartu.body;
        let footer = &kartu.footer;
        let buttons = &kartu.buttons;
        assert!(body.is_empty());
        assert!(
            footer
                .as_deref()
                .unwrap_or_default()
                .contains("INFORMASI BOT")
        );
        assert_eq!(buttons.len(), 2);
        assert_eq!(buttons[0].name, "single_select");
        assert_eq!(buttons[1].name, "single_select");
    }

    #[test]
    fn varian_delapan_menghasilkan_teks_dengan_alamat_web() {
        let mut c = ctx();
        c.settings = json!({ "menuVariant": 8 });
        let t = teks(menu(c));
        assert!(t.contains("YOUR STATUS"), "{t}");
        assert!(t.contains("https://oktzz.xyz"), "{t}");
    }

    #[test]
    fn varian_interaktif_memakai_footer_dan_tombol_kategori() {
        let mut c = ctx();
        c.settings = json!({ "menuVariant": 16 });
        c.args = vec![];
        let r = menu(c);
        let kartu = kartu_pertama(r.without_mutations());
        assert_eq!(kartu.body, "Oktz Bot in here");
        let footer = kartu.footer.as_deref().unwrap_or_default();
        assert!(footer.contains("ꜱᴇʟᴀᴍᴀᴛ"), "{footer}"); // smallcaps greeting
        assert!(footer.contains("ᴏᴋᴛᴢ"), "{footer}"); // smallcaps "Oktz"
        assert!(footer.contains(".menu"), "{footer}");
        assert_eq!(kartu.buttons.len(), 2);
        assert_eq!(kartu.buttons[0].name, "single_select");
        assert_eq!(kartu.buttons[1].name, "quick_reply");
        assert_eq!(kartu.buttons[1].params["id"], ".owner");
        assert!(
            kartu.quote_order,
            "menu varian interaktif mengutip orderMessage akun resmi"
        );
        assert!(!kartu.quote, "tidak mengutip pesan pemicu");
        let params = kartu.params.as_ref().expect("params").nilai();
        assert_eq!(params["limited_time_offer"]["text"], "Oktz Bots");
        assert_eq!(params["limited_time_offer"]["url"], "https://oktz.qzz.io");
        assert_eq!(
            params["limited_time_offer"]["copy_code"],
            "Kode Oktz | Oktz Bot"
        );
        assert!(
            params["limited_time_offer"]["expiration_time"]
                .as_i64()
                .is_some(),
            "expiration_time harus angka"
        );
        // V16 tidak ikut bottom_sheet varian 7: params tetap LTO saja.
        assert!(params.get("bottom_sheet").is_none(), "{params:?}");
        // Baris pertama = semua menu (`.menu all`), berikutnya per kategori.
        let rows = kartu.buttons[0].params.nilai()["sections"][0]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows[0]["id"], ".menu all");
        assert!(rows.iter().any(|r| r["id"] == ".menu main"));
        // Header memuat subtitle website, tanpa judul "Oktz Bot" berdiri sendiri.
        let header = kartu
            .header
            .as_ref()
            .expect("varian interaktif harus punya header");
        assert!(header.title.is_none());
        assert_eq!(header.subtitle.as_deref(), Some("https://oktzz.xyz"));
    }

    #[test]
    fn varian_interaktif_sub_kategori_memuat_seksi_itu() {
        let mut c = ctx();
        c.settings = json!({ "menuVariant": 16 });
        c.args = vec!["tools".to_string()];
        let r = menu(c);
        let kartu = kartu_pertama(r.without_mutations());
        let footer = kartu.footer.as_deref().unwrap_or_default();
        assert!(footer.contains("ꜱᴇʟᴀᴍᴀᴛ"), "{footer}");
        assert!(footer.contains("🔧"), "{footer}");
    }

    #[test]
    fn semua_varian_memakai_bahasa_inggris() {
        const TEKS_ID: [&str; 10] = [
            "Selamat Pagi",
            "Selamat Siang",
            "Selamat Sore",
            "Selamat Malam",
            "Sudah",
            "Belum",
            "Peraturan",
            "Kembali Ke",
            "Berikut adalah",
            "Hai @",
        ];
        for varian in [99, 1, 2, 3, 4, 5, 6, 7, 8, 16] {
            let mut c = ctx();
            c.group_data = json!({ "lang": "en" });
            c.settings = json!({ "menuVariant": varian });
            c.args = vec![];
            let t = format!("{:?}", menu(c).without_mutations());
            for kata in TEKS_ID {
                assert!(
                    !t.contains(kata),
                    "varian {varian} masih memakai {kata}: {t}"
                );
            }
        }
    }

    #[test]
    fn runtime_memformat_jam_menit_detik_id_dan_en() {
        let mut c = ctx();
        assert_eq!(runtime(&c, 90_061), "1 Jam 1 Menit 1 Detik");
        c.group_data = json!({ "lang": "en" });
        assert_eq!(runtime(&c, 90_061), "1 Hours 1 Minutes 1 Seconds");
    }

    #[test]
    fn varian_interaktif_sub_all_memuat_total() {
        let mut c = ctx();
        c.settings = json!({ "menuVariant": 16 });
        c.args = vec!["all".to_string()];
        let r = menu(c);
        let kartu = kartu_pertama(r.without_mutations());
        let footer = kartu.footer.as_deref().unwrap_or_default();
        assert!(footer.contains("ᴛᴏᴛᴀʟ"), "{footer}");
        assert!(footer.contains("ᴄᴏᴍᴍᴀɴᴅꜱ"), "{footer}");
    }
}
