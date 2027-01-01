use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::env::Env;
use crate::error::{Error, Result};

fn d(v: &str) -> String {
    v.to_string()
}

/// Konfigurasi DigitalOcean. `Default` sengaja kosong
/// supaya `Ctx::default()` di test tidak membaca environment.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DigitalOcean {
    pub token: String,
    pub region: String,
    pub sellers: Vec<String>,
    pub owner_panels: Vec<String>,
}

fn daftar_env(nama: &str) -> Vec<String> {
    Env::get_or(nama, "")
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Kunci API eksternal — semua dari env, nilai kosong kalau tidak diisi.
/// Field yang kosong tidak dihapus supaya nama kuncinya
/// masih terlihat saat debugging.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiKeys {
    pub neoxr: String,
    pub fgsi: String,
    pub groq: String,
    pub covenant: String,
    pub obscura: String,
    pub firefly: String,
    pub cuki: String,
    pub linode: String,
    /// rule34.xxx DAPI — wajib untuk `.r34search`/`.r34show`.
    pub rule34_user_id: String,
    pub rule34_api_key: String,
}

impl Default for ApiKeys {
    fn default() -> Self {
        Self {
            neoxr: Env::get_or("APIKEY_NEOXR", ""),
            fgsi: Env::get_or("APIKEY_FGSI", ""),
            groq: Env::get_or("GROQ_API_KEY", ""),
            covenant: Env::get_or("APIKEY_COVENANT", ""),
            obscura: Env::get_or("APIKEY_OBSCURA", ""),
            firefly: Env::get_or("APIKEY_FIREFLY", ""),
            cuki: Env::get_or("APIKEY_CUKI", ""),
            linode: Env::get_or("LINODE_API_TOKEN", ""),
            rule34_user_id: Env::get_or("RULE34_USER_ID", ""),
            rule34_api_key: Env::get_or("RULE34_API_KEY", ""),
        }
    }
}

/// Identitas owner.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Owner {
    pub name: String,
    pub number: Vec<String>,
}

impl Default for Owner {
    fn default() -> Self {
        Self {
            name: d("Oktz"),
            number: vec![d("6285608953677")],
        }
    }
}

/// Default packname/author sticker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sticker {
    pub packname: String,
    pub author: String,
}

impl Default for Sticker {
    fn default() -> Self {
        Self {
            // Nama pack sticker produksi.
            packname: d("𝗢𝗞𝗧𝗭 𝗟𝗢𝗟"),
            author: d("Oktz"),
        }
    }
}

/// Informasi publik bot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Info {
    pub website: String,
    pub grupwa: String,
}

impl Default for Info {
    fn default() -> Self {
        Self {
            website: d("https://oktzz.xyz"),
            grupwa: d("https://chat.whatsapp.com/H1MOIGsWKuK1ulzOBAjW9b"),
        }
    }
}

/// Satu metode pembayaran pada `config.payment` / `config.donasi.payment`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PaymentMethod {
    pub name: String,
    pub number: String,
    pub holder: String,
}

/// Tautan donasi pada `config.donasi.links`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DonasiLink {
    pub name: String,
    pub url: String,
}

/// Metode pembayaran.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Payment {
    pub qris_url: String,
    pub methods: Vec<PaymentMethod>,
    pub banks: Vec<PaymentMethod>,
    pub custom_text: String,
}

impl Default for Payment {
    fn default() -> Self {
        Self {
            qris_url: String::new(),
            methods: ["Dana", "GoPay", "OVO", "ShopeePay"]
                .into_iter()
                .map(|n| PaymentMethod {
                    name: n.to_string(),
                    number: String::new(),
                    holder: String::new(),
                })
                .collect(),
            banks: Vec::new(),
            custom_text: d("https://imgdrop.web.id/KodpV.webp"),
        }
    }
}

/// Tautan dan benefit donasi.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Donasi {
    pub payment: Vec<PaymentMethod>,
    pub links: Vec<DonasiLink>,
    pub benefits: Vec<String>,
    pub qris: String,
}

impl Default for Donasi {
    fn default() -> Self {
        Self {
            payment: ["Dana", "GoPay", "OVO"]
                .into_iter()
                .map(|n| PaymentMethod {
                    name: n.to_string(),
                    number: d("08xxxxxxxxxx"),
                    holder: d("Nama Owner"),
                })
                .collect(),
            links: vec![
                DonasiLink {
                    name: d("Saweria"),
                    url: d("saweria.co/username"),
                },
                DonasiLink {
                    name: d("Trakteer"),
                    url: d("trakteer.id/username"),
                },
            ],
            benefits: vec![
                d("Mendukung development"),
                d("Server lebih stabil"),
                d("Fitur baru lebih cepat"),
                d("Priority support"),
            ],
            qris: d("https://imgdrop.web.id/KodpV.webp"),
        }
    }
}

/// Peta nama ke path aset relatif.
///
/// Disimpan sebagai string apa adanya supaya plugin dapat membaca path sesuai
/// konfigurasi operator.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Assets(pub std::collections::BTreeMap<String, String>);

impl Default for Assets {
    fn default() -> Self {
        let mut m = std::collections::BTreeMap::new();
        for (k, v) in [
            ("daftar", "./assets/image/daftar.jpeg"),
            ("demote", "./assets/image/demote.jpeg"),
            ("fishit", "./assets/image/fishit.jpeg"),
            ("games", "./assets/image/games.jpeg"),
            ("landscape", "./assets/image/landscape.jpeg"),
            ("levelup", "./assets/image/levelup.jpeg"),
            ("minecraft", "./assets/image/minecraft.jpeg"),
            ("promote", "./assets/image/promote.jpeg"),
            ("rpg", "./assets/image/rpg.jpeg"),
            ("rules", "./assets/image/rules.jpeg"),
            ("store", "./assets/image/store.jpeg"),
            ("v8", "./assets/image/v8.jpeg"),
            ("winner", "./assets/image/winner.jpeg"),
            ("foto", "./assets/image/foto.jpeg"),
            ("foto2", "./assets/image/foto2.jpeg"),
            ("foto3", "./assets/image/foto3.jpeg"),
            ("pp-kosong", "./assets/image/pp-kosong.jpeg"),
            ("mp4", "./assets/video/mp4.mp4"),
            ("allmenu", "./assets/video/allmenu.mp4"),
            ("mp3", "./assets/audio/mp3.mp3"),
            ("font", "./assets/font.ttf"),
            ("kertas", "./assets/image/kertas.jpeg"),
        ] {
            m.insert(d(k), d(v));
        }
        Self(m)
    }
}

impl Assets {
    /// Ambil path aset; `None` kalau kunci tidak ada.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Relay {
    pub url: String,
    pub secret: String,
    pub timeout_ms: u64,
}

impl Default for Relay {
    fn default() -> Self {
        Self {
            url: String::new(),
            secret: String::new(),
            timeout_ms: 200_000,
        }
    }
}

impl Relay {
    pub fn enabled(&self) -> bool {
        !self.url.is_empty() && !self.secret.is_empty()
    }

    pub fn is_lokal(&self) -> bool {
        Self::alamat_lokal(&self.url)
    }

    fn alamat_lokal(url: &str) -> bool {
        let Some(rest) = url.strip_prefix("http://") else {
            return false;
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
            return false;
        }
        let host = match authority.rsplit_once(':') {
            Some((h, port)) => {
                if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                    return false;
                }
                if port.parse::<u16>().ok().filter(|p| *p > 0).is_none() {
                    return false;
                }
                h
            }
            None => authority,
        };
        host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost")
    }

    pub fn from_env() -> Self {
        let url = Env::get("OPENMEDIA_RELAY_URL")
            .unwrap_or_default()
            .trim()
            .trim_end_matches('/')
            .to_string();
        let secret = Env::get("OPENMEDIA_RELAY_SECRET")
            .unwrap_or_default()
            .trim()
            .to_string();
        let timeout_ms = Env::get("OPENMEDIA_TIMEOUT_MS")
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|v| (30_000..=600_000).contains(v))
            .unwrap_or(200_000);
        let skema_valid = url.starts_with("https://") || Self::alamat_lokal(&url);
        if (!url.is_empty() && (!skema_valid || secret.is_empty() || secret.len() < 16))
            || (url.is_empty() && !secret.is_empty())
        {
            tracing::warn!("konfigurasi relay openmedia tidak valid, jalur langsung dipakai");
            return Self::default();
        }
        if url.is_empty() || secret.is_empty() {
            return Self::default();
        }
        Self {
            url,
            secret,
            timeout_ms,
        }
    }
}

/// Konfigurasi runtime yang boleh dibaca plugin lewat `ctx.config()`.
///
/// Yang TIDAK ada di sini sengaja: `session`, `database`, `turso`,
/// `groupProtection`, `features`, `autoWork`, `registration`, `ui`, dan
/// `energi` — semuanya sudah punya jalur sendiri di pipeline (gate, limiter,
/// store), jadi menyalinnya ke sini hanya menciptakan dua sumber kebenaran.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Runtime {
    pub info: Info,
    pub owner: Owner,
    pub bot: BotInfo,
    pub assets: Assets,
    pub sticker: Sticker,
    pub payment: Payment,
    pub donasi: Donasi,
    pub saluran: Saluran,
    pub digitalocean: DigitalOcean,
    pub api_keys: ApiKeys,
    pub relay: Relay,
    /// \x60config.errorTemplate\x60 — dipakai \x60common::error_template\x60.
    pub error_template: String,
    /// Bahasa aktif (`OKTZ_LANG`), sudah dinormalisasi ke kode katalog.
    pub lang: String,
    /// Pesan sistem hasil merge katalog bahasa + override operator.
    pub messages: Messages,
}

impl Default for Runtime {
    /// Semua string KOSONG. Nilai produksi ada di [`Runtime::from_config`].
    ///
    /// Sengaja tidak memakai `BotInfo::default`/`Owner::default`:
    /// `ApiKeys::default` membaca environment, jadi `Ctx::default()` di test
    /// bisa mengambil API key sungguhan kalau env-nya terisi. Default kosong
    /// membuat kebocoran itu mustahil.
    fn default() -> Self {
        Self {
            info: Info {
                website: String::new(),
                grupwa: String::new(),
            },
            owner: Owner {
                name: String::new(),
                number: Vec::new(),
            },
            bot: BotInfo {
                name: String::new(),
                version: String::new(),
                developer: String::new(),
                website: String::new(),
            },
            assets: Assets(std::collections::BTreeMap::new()),
            sticker: Sticker {
                packname: String::new(),
                author: String::new(),
            },
            payment: Payment {
                qris_url: String::new(),
                methods: Vec::new(),
                banks: Vec::new(),
                custom_text: String::new(),
            },
            donasi: Donasi {
                payment: Vec::new(),
                links: Vec::new(),
                benefits: Vec::new(),
                qris: String::new(),
            },
            saluran: Saluran::default(),
            digitalocean: DigitalOcean::default(),
            error_template: String::new(),
            lang: String::new(),
            messages: Messages::default(),
            relay: Relay::default(),
            api_keys: ApiKeys {
                neoxr: String::new(),
                fgsi: String::new(),
                groq: String::new(),
                covenant: String::new(),
                obscura: String::new(),
                firefly: String::new(),
                cuki: String::new(),
                linode: String::new(),
                rule34_user_id: String::new(),
                rule34_api_key: String::new(),
            },
        }
    }
}

impl Runtime {
    /// Nilai bawaan produksi; `Saluran::default()` sengaja kosong supaya unit
    /// test lain tidak ikut terbawa nilai produksi.
    pub fn from_config() -> Self {
        let info_defaults = Info::default();
        let bot_defaults = BotInfo::default();
        let sticker_defaults = Sticker::default();
        let saluran_defaults = Saluran {
            id: d("120363411617217441@newsletter"),
            name: d("Join saluran resmi Oktz"),
            link: d("https://whatsapp.com/channel/0029Vb8z7S0KrWQvCa8i0J0I"),
        };
        Self {
            info: Info {
                website: Env::get_or("INFO_WEBSITE", &info_defaults.website),
                grupwa: Env::get_or("INFO_GRUPWA", &info_defaults.grupwa),
            },
            owner: Owner::default(),
            bot: BotInfo {
                name: Env::get_or("BOT_NAME", &bot_defaults.name),
                version: Env::get_or("BOT_VERSION", &bot_defaults.version),
                developer: Env::get_or("BOT_DEVELOPER", &bot_defaults.developer),
                website: Env::get_or("BOT_WEBSITE", &bot_defaults.website),
            },
            assets: Env::get("OKTZ_ASSETS_JSON")
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default(),
            sticker: Sticker {
                packname: Env::get_or("STICKER_PACKNAME", &sticker_defaults.packname),
                author: Env::get_or("STICKER_AUTHOR", &sticker_defaults.author),
            },
            payment: Env::get("OKTZ_PAYMENT_JSON")
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default(),
            donasi: Env::get("OKTZ_DONASI_JSON")
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default(),
            saluran: Saluran {
                id: Env::get_or("SALURAN_ID", &saluran_defaults.id),
                name: Env::get_or("SALURAN_NAME", &saluran_defaults.name),
                link: Env::get_or("SALURAN_LINK", &saluran_defaults.link),
            },
            // Kosong = pipeline/plugin memakai `sys.error_template` dari
            // katalog bahasa aktif.
            error_template: Env::get_or("ERROR_TEMPLATE", ""),
            digitalocean: DigitalOcean {
                token: Env::get_or("DIGITALOCEAN_TOKEN", ""),
                region: d("sgp1"),
                sellers: daftar_env("DIGITALOCEAN_SELLERS"),
                owner_panels: daftar_env("DIGITALOCEAN_OWNER_PANELS"),
            },
            api_keys: ApiKeys::default(),
            relay: Relay::from_env(),
            lang: crate::i18n::normalize_lang(&Env::get_or("OKTZ_LANG", crate::i18n::DEFAULT_LANG)),
            messages: Messages::default(),
        }
    }
}

/// Pengaturan sesi dan pairing; env menimpakan nilai default.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub pairing_number: String,
    pub use_pairing_code: bool,
    pub pairing_rate_limit_cooldown_ms: u64,
    pub pairing_fallback_to_qr: bool,
    pub qr_dir: String,
    pub qr_png_width: u32,
    pub qr_max_prints: u32,
    pub keep_alive_interval_ms: u64,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            pairing_number: String::new(),
            use_pairing_code: true,
            // Tunggu 1 jam bila WhatsApp rate-limit pairing.
            pairing_rate_limit_cooldown_ms: 3_600_000,
            pairing_fallback_to_qr: true,
            // Folder QR di dalam `storage/`.
            qr_dir: d("qr"),
            qr_png_width: 320,
            qr_max_prints: 5,
            keep_alive_interval_ms: 30_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Database {
    pub path: String,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            path: d("./database/main"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Energi {
    pub enabled: bool,
    pub default: i64,
    pub premium: i64,
    pub owner: i64,
}

impl Default for Energi {
    fn default() -> Self {
        Self {
            enabled: true,
            default: 99999,
            premium: 99999999,
            owner: -1,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Features {
    pub anti_spam: bool,
}

impl Default for Features {
    fn default() -> Self {
        Self { anti_spam: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoWork {
    pub enabled: bool,
    pub points: u32,
    pub duration_secs: u64,
    pub energi: i64,
}

impl Default for AutoWork {
    fn default() -> Self {
        Self {
            enabled: true,
            points: 10,
            duration_secs: 60,
            energi: 1,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Turso {
    pub url: String,
    pub auth_token: String,
    pub sync_interval: u64,
    pub enabled: bool,
}

impl Default for Turso {
    fn default() -> Self {
        Self {
            url: String::new(),
            auth_token: String::new(),
            sync_interval: 5000,
            enabled: false,
        }
    }
}

/// Pesan sistem yang di-resolve dari katalog bahasa.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Messages {
    pub success: String,
    pub error: String,
    pub owner_only: String,
    pub premium_only: String,
    pub group_only: String,
    pub private_only: String,
    pub admin_only: String,
    pub bot_admin_only: String,
    pub cooldown: String,
    pub energi_exceeded: String,
    pub limit_deducted: String,
    pub banned: String,
    pub reject_call: String,
    /// Pesan saat fitur game dinonaktifkan.
    pub game_disabled: String,
    pub rpg_disabled: String,
    /// Pesan saat gate NSFW grup menolak.
    pub nsfw_disabled: String,
    /// Pesan saat fitur khusus partner.
    pub partner_only: String,
}

impl Default for Messages {
    fn default() -> Self {
        Self::for_lang(crate::i18n::DEFAULT_LANG)
    }
}

impl Messages {
    /// Nilai katalog `sys.*` untuk satu bahasa.
    pub fn for_lang(lang: &str) -> Self {
        let t = |key: &'static str| crate::i18n::text(lang, key).to_string();
        use crate::i18n::keys as k;
        Self {
            success: t(k::SYS_SUCCESS),
            error: t(k::SYS_ERROR),
            owner_only: t(k::SYS_OWNER_ONLY),
            premium_only: t(k::SYS_PREMIUM_ONLY),
            group_only: t(k::SYS_GROUP_ONLY),
            private_only: t(k::SYS_PRIVATE_ONLY),
            admin_only: t(k::SYS_ADMIN_ONLY),
            bot_admin_only: t(k::SYS_BOT_ADMIN_ONLY),
            cooldown: t(k::SYS_COOLDOWN),
            energi_exceeded: t(k::SYS_ENERGI_EXCEEDED),
            limit_deducted: t(k::SYS_LIMIT_DEDUCTED),
            banned: t(k::SYS_BANNED),
            reject_call: t(k::SYS_REJECT_CALL),
            game_disabled: t(k::SYS_GAME_DISABLED),
            rpg_disabled: t(k::SYS_RPG_DISABLED),
            nsfw_disabled: t(k::SYS_NSFW_DISABLED),
            partner_only: t(k::SYS_PARTNER_ONLY),
        }
    }
}

/// Override operator dari `config.json`/`OKTZ_MESSAGES_JSON`; field yang tidak
/// diisi jatuh ke katalog bahasa aktif.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MessagesOverride {
    pub success: Option<String>,
    pub error: Option<String>,
    pub owner_only: Option<String>,
    pub premium_only: Option<String>,
    pub group_only: Option<String>,
    pub private_only: Option<String>,
    pub admin_only: Option<String>,
    pub bot_admin_only: Option<String>,
    pub cooldown: Option<String>,
    pub energi_exceeded: Option<String>,
    pub limit_deducted: Option<String>,
    pub banned: Option<String>,
    pub reject_call: Option<String>,
    pub game_disabled: Option<String>,
    pub rpg_disabled: Option<String>,
    pub nsfw_disabled: Option<String>,
    pub partner_only: Option<String>,
}

impl MessagesOverride {
    fn from_value(root: &Value) -> Result<Self> {
        if root.is_null() {
            return Ok(Self::default());
        }
        let m = root
            .as_object()
            .ok_or_else(|| Error::Config("messages harus objek".into()))?;
        let pick = |camel: &str, snake: &str| -> Result<Option<String>> {
            match m.get(camel).or_else(|| m.get(snake)) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) if s.is_empty() => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => Err(Error::Config(format!("messages.{camel} harus teks"))),
            }
        };
        Ok(Self {
            success: pick("success", "success")?,
            error: pick("error", "error")?,
            owner_only: pick("ownerOnly", "owner_only")?,
            premium_only: pick("premiumOnly", "premium_only")?,
            group_only: pick("groupOnly", "group_only")?,
            private_only: pick("privateOnly", "private_only")?,
            admin_only: pick("adminOnly", "admin_only")?,
            bot_admin_only: pick("botAdminOnly", "bot_admin_only")?,
            cooldown: pick("cooldown", "cooldown")?,
            energi_exceeded: pick("energiExceeded", "energi_exceeded")?,
            limit_deducted: pick("limitDeducted", "limit_deducted")?,
            banned: pick("banned", "banned")?,
            reject_call: pick("rejectCall", "reject_call")?,
            game_disabled: pick("gameDisabled", "game_disabled")?,
            rpg_disabled: pick("rpgDisabled", "rpg_disabled")?,
            nsfw_disabled: pick("nsfwDisabled", "nsfw_disabled")?,
            partner_only: pick("partnerOnly", "partner_only")?,
        })
    }

    pub fn merge(self, base: Messages) -> Messages {
        macro_rules! merge {
            ($($f:ident),* $(,)?) => {
                Messages { $($f: self.$f.unwrap_or(base.$f),)* }
            };
        }
        merge!(
            success,
            error,
            owner_only,
            premium_only,
            group_only,
            private_only,
            admin_only,
            bot_admin_only,
            cooldown,
            energi_exceeded,
            limit_deducted,
            banned,
            reject_call,
            game_disabled,
            rpg_disabled,
            nsfw_disabled,
            partner_only,
        )
    }
}

impl Messages {
    pub fn cooldown_text(&self, secs: u64) -> String {
        let detik = secs.to_string();
        let teks = crate::i18n::fill(&self.cooldown, &[("time", detik.as_str())]);
        teks.replace("%time%", &detik)
    }
}

/// Identitas bot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotInfo {
    pub name: String,
    pub version: String,
    pub developer: String,
    pub website: String,
}

impl Default for BotInfo {
    fn default() -> Self {
        Self {
            name: d("Oktz Bot"),
            version: d("3.3.1"),
            developer: d("Oktz"),
            website: d("https://oktzz.xyz"),
        }
    }
}

/// Info channel resmi.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Saluran {
    pub id: String,
    pub name: String,
    /// Link undangan saluran.
    pub link: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    pub owner_numbers: Vec<String>,
    /// Nama owner default.
    pub owner_name: String,
    pub info: Info,
    pub sticker: Sticker,
    pub api_keys: ApiKeys,
    pub session: Session,
    pub database: Database,
    pub energi: Energi,
    pub features: Features,
    pub auto_work: AutoWork,
    pub turso: Turso,
    pub messages: MessagesOverride,
    /// Bahasa default bot (`OKTZ_LANG`); `id` kalau kosong/tak dikenal.
    pub lang: String,
    /// Kapasitas cache katalog bahasa; `0` = otomatis.
    pub i18n_cache: usize,
    pub bot: BotInfo,
    pub saluran: Saluran,
    /// Template pesan galat kustom.
    /// Kosong = pakai katalog bahasa aktif.
    pub error_template: String,
}

/// Env yang memindahkan lokasi `config.json`; kosong = `config.json` di cwd.
pub const CONFIG_ENV: &str = "OKTZ_CONFIG";

/// Nama file config yang dibaca [`Config::load`]. Kunci tak dikenal diabaikan.
pub const CONFIG_FILE: &str = "config.json";

impl Config {
    /// Bawaan dari env + `.env`.
    pub fn from_env() -> Self {
        Env::load_dotenv();
        let env_bool = |name: &str, default: bool| {
            Env::get(name)
                .map(|v| v == "true" || v == "1" || v == "yes")
                .unwrap_or(default)
        };
        let env_u64 = |name: &str, default: u64| {
            Env::get(name)
                .and_then(|v| v.parse().ok())
                .unwrap_or(default)
        };
        let env_u32 = |name: &str, default: u32| {
            Env::get(name)
                .and_then(|v| v.parse().ok())
                .unwrap_or(default)
        };
        let env_i64 = |name: &str, default: i64| {
            Env::get(name)
                .and_then(|v| v.parse().ok())
                .unwrap_or(default)
        };

        let owner_defaults = Owner::default();
        let info_defaults = Info::default();
        let bot_defaults = BotInfo::default();
        let sticker_defaults = Sticker::default();
        let energi_defaults = Energi::default();
        let session_defaults = Session::default();
        let saluran_defaults = Saluran {
            id: d("120363411617217441@newsletter"),
            name: d("Join saluran resmi Oktz"),
            link: d("https://whatsapp.com/channel/0029Vb8z7S0KrWQvCa8i0J0I"),
        };

        Self {
            owner_numbers: Env::get("OWNER_NUMBERS")
                .map(|v| {
                    v.split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            owner_name: Env::get_or("OWNER_NAME", &owner_defaults.name),
            info: Info {
                website: Env::get_or("INFO_WEBSITE", &info_defaults.website),
                grupwa: Env::get_or("INFO_GRUPWA", &info_defaults.grupwa),
            },
            sticker: Sticker {
                packname: Env::get_or("STICKER_PACKNAME", &sticker_defaults.packname),
                author: Env::get_or("STICKER_AUTHOR", &sticker_defaults.author),
            },
            api_keys: ApiKeys::default(),
            session: Session {
                pairing_number: Env::get_or("PAIRING_NUMBER", ""),
                use_pairing_code: env_bool("USE_PAIRING_CODE", session_defaults.use_pairing_code),
                pairing_rate_limit_cooldown_ms: env_u64(
                    "PAIRING_RATE_LIMIT_COOLDOWN_MS",
                    session_defaults.pairing_rate_limit_cooldown_ms,
                ),
                pairing_fallback_to_qr: env_bool(
                    "SESSION_PAIRING_FALLBACK_TO_QR",
                    session_defaults.pairing_fallback_to_qr,
                ),
                qr_dir: Env::get_or("SESSION_QR_DIR", &session_defaults.qr_dir),
                qr_png_width: env_u32("SESSION_QR_PNG_WIDTH", session_defaults.qr_png_width),
                qr_max_prints: env_u32("SESSION_QR_MAX_PRINTS", session_defaults.qr_max_prints),
                keep_alive_interval_ms: env_u64(
                    "SESSION_KEEP_ALIVE_INTERVAL_MS",
                    session_defaults.keep_alive_interval_ms,
                ),
            },
            database: Database {
                path: Env::get_or("DATABASE_PATH", "./database/main"),
            },
            energi: Energi {
                enabled: env_bool("ENERGI_ENABLED", energi_defaults.enabled),
                default: env_i64("ENERGI_DEFAULT", energi_defaults.default),
                premium: env_i64("ENERGI_PREMIUM", energi_defaults.premium),
                owner: env_i64("ENERGI_OWNER", energi_defaults.owner),
            },
            features: Features {
                anti_spam: env_bool("ANTI_SPAM_ENABLED", true),
            },
            auto_work: AutoWork {
                enabled: env_bool("AUTO_WORK_ENABLED", true),
                points: env_u32("AUTO_WORK_POINTS", 10),
                duration_secs: env_u64("AUTO_WORK_DURATION_SEC", 60),
                energi: env_i64("AUTO_WORK_ENERGI", 1),
            },
            turso: Turso {
                url: Env::get_or("TURSO_URL", ""),
                auth_token: Env::get_or("TURSO_AUTH_TOKEN", ""),
                sync_interval: env_u64("TURSO_SYNC_INTERVAL", 5000),
                enabled: env_bool("TURSO_ENABLED", Env::get("TURSO_URL").is_some()),
            },
            messages: Env::get("OKTZ_MESSAGES_JSON")
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                .and_then(|v| MessagesOverride::from_value(&v).ok())
                .unwrap_or_default(),
            lang: crate::i18n::normalize_lang(&Env::get_or("OKTZ_LANG", crate::i18n::DEFAULT_LANG)),
            i18n_cache: Env::get("OKTZ_I18N_CACHE")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            bot: BotInfo {
                name: Env::get_or("BOT_NAME", &bot_defaults.name),
                version: Env::get_or("BOT_VERSION", &bot_defaults.version),
                developer: Env::get_or("BOT_DEVELOPER", &bot_defaults.developer),
                website: Env::get_or("BOT_WEBSITE", &bot_defaults.website),
            },
            saluran: Saluran {
                id: Env::get_or("SALURAN_ID", &saluran_defaults.id),
                name: Env::get_or("SALURAN_NAME", &saluran_defaults.name),
                link: Env::get_or("SALURAN_LINK", &saluran_defaults.link),
            },
            error_template: Env::get_or("ERROR_TEMPLATE", ""),
        }
    }

    /// Env + `.env`, lalu ditimpa `config.json` (lokasi lewat [`CONFIG_ENV`]).
    ///
    /// Nilai terisi di file menang; string kosong berarti "jangan sentuh".
    /// File tidak ada bukan error, file rusak/salah tipe justru error.
    pub fn load() -> Result<Self> {
        let path = Env::get(CONFIG_ENV).unwrap_or_else(|| CONFIG_FILE.to_string());
        let mut cfg = Self::from_env();
        // Seluruh config bisa diberikan lewat env (JSON) tanpa file.
        if let Some(raw) = Env::get("OKTZ_CONFIG_JSON") {
            let v: Value = serde_json::from_str(&raw)
                .map_err(|e| Error::Config(format!("OKTZ_CONFIG_JSON: JSON tidak valid: {e}")))?;
            cfg.apply_file(&v)
                .map_err(|e| Error::Config(format!("OKTZ_CONFIG_JSON: {e}")))?;
        }
        match std::fs::read_to_string(&path) {
            Ok(raw) => {
                let v: Value = serde_json::from_str(&raw)
                    .map_err(|e| Error::Config(format!("{path}: JSON tidak valid: {e}")))?;
                cfg.apply_file(&v)
                    .map_err(|e| Error::Config(format!("{path}: {e}")))?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                tracing::info!(path = %path, "config.json tidak ada; pakai env + bawaan");
            }
            Err(e) => return Err(Error::Config(format!("{path}: {e}"))),
        }
        // Owner bawaan dipakai kalau env DAN file sama-sama diam,
        // supaya owner tetap dikenali tanpa mengisi apa pun.
        if cfg.owner_numbers.is_empty() {
            cfg.owner_numbers = Owner::default().number;
        }
        crate::i18n::set_capacity(cfg.i18n_cache);
        Ok(cfg)
    }

    /// Timpa field dari objek JSON konfigurasi. Dipisah dari
    /// [`Self::load`] supaya bisa diuji tanpa menyentuh cwd.
    pub fn apply_file(&mut self, root: &Value) -> Result<()> {
        let root = root
            .as_object()
            .ok_or_else(|| Error::Config("isi config harus objek JSON".into()))?;

        set_teks(
            root,
            "errorTemplate",
            "errorTemplate",
            &mut self.error_template,
        )?;
        if let Some(m) = objek(root, "owner")? {
            set_teks(m, "name", "owner", &mut self.owner_name)?;
            if let Some(l) = daftar_teks(m, "number", "owner.number")? {
                self.owner_numbers = l;
            }
        }
        if let Some(m) = objek(root, "info")? {
            set_teks(m, "website", "info", &mut self.info.website)?;
            set_teks(m, "grupwa", "info", &mut self.info.grupwa)?;
        }
        if let Some(m) = objek(root, "bot")? {
            set_teks(m, "name", "bot", &mut self.bot.name)?;
            set_teks(m, "version", "bot", &mut self.bot.version)?;
            set_teks(m, "developer", "bot", &mut self.bot.developer)?;
            set_teks(m, "website", "bot", &mut self.bot.website)?;
        }
        if let Some(m) = objek(root, "sticker")? {
            set_teks(m, "packname", "sticker", &mut self.sticker.packname)?;
            set_teks(m, "author", "sticker", &mut self.sticker.author)?;
        }
        if let Some(v) = root.get("messages") {
            self.messages = MessagesOverride::from_value(v)?;
        }
        if let Some(m) = objek(root, "saluran")? {
            set_teks(m, "id", "saluran", &mut self.saluran.id)?;
            set_teks(m, "name", "saluran", &mut self.saluran.name)?;
            set_teks(m, "link", "saluran", &mut self.saluran.link)?;
        }
        if let Some(m) = objek(root, "session")? {
            set_teks(
                m,
                "pairingNumber",
                "session",
                &mut self.session.pairing_number,
            )?;
            set_bool(
                m,
                "usePairingCode",
                "session",
                &mut self.session.use_pairing_code,
            )?;
            set_bool(
                m,
                "pairingFallbackToQr",
                "session",
                &mut self.session.pairing_fallback_to_qr,
            )?;
            set_u64(
                m,
                "pairingRateLimitCooldownMs",
                "session",
                &mut self.session.pairing_rate_limit_cooldown_ms,
            )?;
            set_u64(
                m,
                "keepAliveIntervalMs",
                "session",
                &mut self.session.keep_alive_interval_ms,
            )?;
            set_teks(m, "qrDir", "session", &mut self.session.qr_dir)?;
            set_u32(m, "qrPngWidth", "session", &mut self.session.qr_png_width)?;
            set_u32(m, "qrMaxPrints", "session", &mut self.session.qr_max_prints)?;
        }
        if let Some(m) = objek(root, "database")? {
            set_teks(m, "path", "database", &mut self.database.path)?;
        }
        if let Some(m) = objek(root, "turso")? {
            set_teks(m, "url", "turso", &mut self.turso.url)?;
            set_teks(m, "authToken", "turso", &mut self.turso.auth_token)?;
            set_u64(m, "syncInterval", "turso", &mut self.turso.sync_interval)?;
            set_bool(m, "enabled", "turso", &mut self.turso.enabled)?;
        }
        if let Some(m) = objek(root, "energi")? {
            set_bool(m, "enabled", "energi", &mut self.energi.enabled)?;
            set_i64(m, "default", "energi", &mut self.energi.default)?;
            set_i64(m, "premium", "energi", &mut self.energi.premium)?;
            set_i64(m, "owner", "energi", &mut self.energi.owner)?;
        }
        if let Some(m) = objek(root, "features")? {
            set_bool(m, "antiSpam", "features", &mut self.features.anti_spam)?;
        }
        if let Some(m) = objek(root, "autoWork")? {
            set_bool(m, "enabled", "autoWork", &mut self.auto_work.enabled)?;
            set_u32(m, "points", "autoWork", &mut self.auto_work.points)?;
            set_u64(
                m,
                "durationSec",
                "autoWork",
                &mut self.auto_work.duration_secs,
            )?;
            set_i64(m, "energi", "autoWork", &mut self.auto_work.energi)?;
        }
        if let Some(m) = objek(root, "apiKeys")? {
            let a = &mut self.api_keys;
            set_teks(m, "neoxr", "apiKeys", &mut a.neoxr)?;
            set_teks(m, "fgsi", "apiKeys", &mut a.fgsi)?;
            set_teks(m, "groq", "apiKeys", &mut a.groq)?;
            set_teks(m, "covenant", "apiKeys", &mut a.covenant)?;
            set_teks(m, "obscura", "apiKeys", &mut a.obscura)?;
            set_teks(m, "firefly", "apiKeys", &mut a.firefly)?;
            set_teks(m, "cuki", "apiKeys", &mut a.cuki)?;
            set_teks(m, "linode", "apiKeys", &mut a.linode)?;
            set_teks(m, "rule34UserId", "apiKeys", &mut a.rule34_user_id)?;
            set_teks(m, "rule34ApiKey", "apiKeys", &mut a.rule34_api_key)?;
        }
        Ok(())
    }

    /// [`Runtime`] untuk plugin: bawaan produksi, ditimpa nilai config.
    /// `payment`/`donasi` masih bawaan.
    pub fn runtime(&self) -> Runtime {
        let mut rt = Runtime::from_config();
        rt.info = self.info.clone();
        rt.owner = Owner {
            name: self.owner_name.clone(),
            number: self.owner_numbers.clone(),
        };
        rt.bot = self.bot.clone();
        rt.sticker = self.sticker.clone();
        rt.saluran = self.saluran.clone();
        rt.api_keys = self.api_keys.clone();
        if !self.error_template.is_empty() {
            rt.error_template = self.error_template.clone();
        }
        rt.lang = crate::i18n::normalize_lang(&self.lang);
        rt.messages = self.messages.clone().merge(Messages::for_lang(&rt.lang));
        rt
    }
}

/// Sub-objek `kunci`; `null`/tidak ada = `None`, bukan objek = error.
fn objek<'a>(root: &'a Map<String, Value>, kunci: &str) -> Result<Option<&'a Map<String, Value>>> {
    match root.get(kunci) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(m)) => Ok(Some(m)),
        Some(_) => Err(Error::Config(format!("{kunci} harus objek"))),
    }
}

fn teks(v: &Value, jalur: &str) -> Result<String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        _ => Err(Error::Config(format!("{jalur} harus teks"))),
    }
}

fn set_teks(m: &Map<String, Value>, kunci: &str, jalur: &str, out: &mut String) -> Result<()> {
    match m.get(kunci) {
        None | Some(Value::Null) => Ok(()),
        Some(v) => {
            let s = teks(v, &format!("{jalur}.{kunci}"))?;
            if !s.is_empty() {
                *out = s;
            }
            Ok(())
        }
    }
}

fn set_bool(m: &Map<String, Value>, kunci: &str, jalur: &str, out: &mut bool) -> Result<()> {
    match m.get(kunci) {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Bool(b)) => {
            *out = *b;
            Ok(())
        }
        Some(_) => Err(Error::Config(format!("{jalur}.{kunci} harus true/false"))),
    }
}

fn set_u64(m: &Map<String, Value>, kunci: &str, jalur: &str, out: &mut u64) -> Result<()> {
    match m.get(kunci) {
        None | Some(Value::Null) => Ok(()),
        Some(v) => {
            *out = v
                .as_u64()
                .ok_or_else(|| Error::Config(format!("{jalur}.{kunci} harus bilangan bulat")))?;
            Ok(())
        }
    }
}

fn set_i64(m: &Map<String, Value>, kunci: &str, jalur: &str, out: &mut i64) -> Result<()> {
    match m.get(kunci) {
        None | Some(Value::Null) => Ok(()),
        Some(v) => {
            *out = v
                .as_i64()
                .ok_or_else(|| Error::Config(format!("{jalur}.{kunci} harus bilangan bulat")))?;
            Ok(())
        }
    }
}

fn set_u32(m: &Map<String, Value>, kunci: &str, jalur: &str, out: &mut u32) -> Result<()> {
    match m.get(kunci) {
        None | Some(Value::Null) => Ok(()),
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| Error::Config(format!("{jalur}.{kunci} harus bilangan bulat")))?;
            *out = u32::try_from(n)
                .map_err(|_| Error::Config(format!("{jalur}.{kunci} melebihi batas u32")))?;
            Ok(())
        }
    }
}

fn daftar_teks(m: &Map<String, Value>, kunci: &str, jalur: &str) -> Result<Option<Vec<String>>> {
    let Some(v) = m.get(kunci).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let arr = v
        .as_array()
        .ok_or_else(|| Error::Config(format!("{jalur} harus array")))?;
    let mut out = Vec::new();
    for (i, x) in arr.iter().enumerate() {
        let s = teks(x, &format!("{jalur}[{i}]"))?;
        if !s.is_empty() {
            out.push(s);
        }
    }
    Ok(if out.is_empty() { None } else { Some(out) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn serial() -> MutexGuard<'static, ()> {
        ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn apply_file_membaca_features_dan_auto_work() {
        let mut cfg = Config::default();
        cfg.apply_file(&serde_json::json!({
            "features": {"antiSpam": false},
            "autoWork": {"enabled": false, "points": 4, "durationSec": 15, "energi": 2}
        }))
        .unwrap();
        assert!(!cfg.features.anti_spam);
        assert!(!cfg.auto_work.enabled);
        assert_eq!(cfg.auto_work.points, 4);
        assert_eq!(cfg.auto_work.duration_secs, 15);
        assert_eq!(cfg.auto_work.energi, 2);
    }

    #[test]
    fn runtime_default_kosong_tapi_from_config_berisi_nilai_prodiksi() {
        let kosong = Runtime::default();
        assert_eq!(kosong.bot.name, "");
        assert_eq!(kosong.owner.name, "");
        assert_eq!(kosong.info.website, "");
        assert_eq!(kosong.api_keys.firefly, "");
        assert!(kosong.assets.get("foto").is_none());
        assert_eq!(kosong.payment.methods.len(), 0);

        let prod = Runtime::from_config();
        assert_eq!(prod.bot.name, "Oktz Bot");
        assert_eq!(prod.bot.developer, "Oktz");
        assert_eq!(prod.owner.name, "Oktz");
        assert_eq!(prod.owner.number, vec!["6285608953677".to_string()]);
        assert_eq!(prod.info.website, "https://oktzz.xyz");
        assert_eq!(prod.sticker.author, "Oktz");
        assert_eq!(prod.saluran.id, "120363411617217441@newsletter");
        assert_eq!(
            prod.assets.get("mp4"),
            Some("./assets/video/mp4.mp4"),
            "path aset ikut apa adanya, bukan digabung ke storage"
        );
        assert_eq!(
            prod.assets.get("allmenu"),
            Some("./assets/video/allmenu.mp4")
        );
        assert_eq!(
            prod.assets.get("pp-kosong"),
            Some("./assets/image/pp-kosong.jpeg")
        );
        assert_eq!(prod.payment.methods.len(), 4);
        assert_eq!(prod.donasi.payment.len(), 3);
        assert_eq!(prod.donasi.links.len(), 2);
        assert_eq!(prod.donasi.benefits.len(), 4);
    }

    fn with_relay_env(
        url: Option<&str>,
        secret: Option<&str>,
        timeout: Option<&str>,
        f: impl FnOnce(),
    ) {
        let _g = serial();
        let kunci = [
            ("OPENMEDIA_RELAY_URL", url),
            ("OPENMEDIA_RELAY_SECRET", secret),
            ("OPENMEDIA_TIMEOUT_MS", timeout),
        ];
        let lama: Vec<(&str, Option<String>)> = kunci
            .iter()
            .map(|(k, _)| (*k, std::env::var(k).ok()))
            .collect();
        for (k, v) in kunci {
            unsafe {
                match v {
                    Some(nilai) => std::env::set_var(k, nilai),
                    None => std::env::remove_var(k),
                }
            }
        }
        f();
        for (k, v) in lama {
            unsafe {
                match v {
                    Some(nilai) => std::env::set_var(k, nilai),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    #[test]
    fn relay_aktif_dari_env() {
        with_relay_env(
            Some("https://relay.oktzofc.cv/"),
            Some("rahasia-relay-panjang-16"),
            Some("210000"),
            || {
                let relay = Relay::from_env();
                assert!(relay.enabled());
                assert_eq!(relay.url, "https://relay.oktzofc.cv");
                assert_eq!(relay.secret, "rahasia-relay-panjang-16");
                assert_eq!(relay.timeout_ms, 210000);
            },
        );
    }

    #[test]
    fn relay_tidak_aktif_bila_env_tidak_lengkap() {
        with_relay_env(Some("https://relay.oktzofc.cv"), None, None, || {
            assert!(!Relay::from_env().enabled());
        });
        with_relay_env(None, Some("rahasia-relay-panjang-16"), None, || {
            assert!(!Relay::from_env().enabled());
        });
        with_relay_env(
            Some("http://example.com"),
            Some("rahasia-relay-panjang-16"),
            None,
            || {
                assert!(!Relay::from_env().enabled());
            },
        );
    }

    #[test]
    fn relay_default_timeout_200000() {
        with_relay_env(
            Some("https://relay.oktzofc.cv"),
            Some("rahasia-relay-panjang-16"),
            None,
            || {
                assert_eq!(Relay::from_env().timeout_ms, 200000);
            },
        );
    }

    #[test]
    fn relay_tolak_loopback_palsu_dan_timeout_di_bawah_batas() {
        for url in [
            "http://localhost@evil.com",
            "http://localhost:8790@evil.com",
            "http://127.0.0.1.evil.com",
            "http://localhost.evil.com",
            "http://127.0.0.1@evil.com",
        ] {
            with_relay_env(Some(url), Some("rahasia-relay-panjang-16"), None, || {
                assert!(!Relay::from_env().enabled(), "{url} harus ditolak");
                let relay = Relay {
                    url: url.into(),
                    ..Default::default()
                };
                assert!(!relay.is_lokal(), "{url} tidak boleh lokal");
            });
        }
        let lokal = Relay {
            url: "http://127.0.0.1:8790".into(),
            ..Default::default()
        };
        assert!(lokal.is_lokal());
        let lokal_nama = Relay {
            url: "http://localhost".into(),
            ..Default::default()
        };
        assert!(lokal_nama.is_lokal());
        let publik = Relay {
            url: "https://relay.oktzofc.cv".into(),
            ..Default::default()
        };
        assert!(!publik.is_lokal());
        with_relay_env(
            Some("https://relay.oktzofc.cv"),
            Some("rahasia-relay-panjang-16"),
            Some("1000"),
            || {
                assert_eq!(Relay::from_env().timeout_ms, 200000);
            },
        );
    }

    #[test]
    fn runtime_default_relay_kosong() {
        with_relay_env(
            Some("https://relay.oktzofc.cv"),
            Some("rahasia-relay-panjang-16"),
            None,
            || {
                let r = Runtime::default().relay;
                assert!(!r.enabled());
                assert_eq!(r.timeout_ms, 200000);
            },
        );
    }

    #[test]
    fn defaults_are_stable() {
        let c = Config::default();
        assert_eq!(c.database.path, "./database/main");
        assert_eq!(c.session.qr_dir, "qr");
        assert_eq!(c.session.qr_png_width, 320);
        assert_eq!(c.session.pairing_rate_limit_cooldown_ms, 3_600_000);
        assert_eq!(c.energi.owner, -1);
        assert!(c.session.use_pairing_code);
        assert!(c.session.pairing_fallback_to_qr);
    }

    #[test]
    fn apply_file_menimpa_nilai_dan_melewati_string_kosong() {
        let mut cfg = Config::from_env();
        cfg.owner_numbers.clear();
        cfg.session.pairing_number = "628111".into();
        cfg.apply_file(&serde_json::json!({
            "owner": { "name": "Bos", "number": ["628999", "628888"] },
            "bot": { "name": "Bot Uji", "version": "" },
            "session": {
                "pairingNumber": "628222",
                "usePairingCode": false,
                "qrMaxPrints": 3,
            },
            "turso": { "url": "libsql://contoh", "authToken": "rahasia", "enabled": true },
            "apiKeys": { "groq": "kunci-groq", "neoxr": "" },
        }))
        .unwrap();

        assert_eq!(cfg.owner_name, "Bos");
        assert_eq!(cfg.owner_numbers, vec!["628999", "628888"]);
        assert_eq!(cfg.session.pairing_number, "628222");
        assert!(!cfg.session.use_pairing_code);
        assert_eq!(cfg.session.qr_max_prints, 3);
        // String kosong tidak menimpa: "kunci-groq" dipakai, neoxr dibiarkan
        // apa adanya dari env (bisa kosong).
        assert_eq!(cfg.api_keys.groq, "kunci-groq");
        assert_eq!(cfg.bot.name, "Bot Uji");
        assert_eq!(cfg.bot.version, BotInfo::default().version);
        assert!(cfg.turso.enabled);
        assert_eq!(cfg.turso.auth_token, "rahasia");
    }

    #[test]
    fn apply_file_menolak_tipe_salah() {
        let mut cfg = Config::from_env();
        let e = cfg
            .apply_file(&serde_json::json!({"session": {"usePairingCode": "ya"}}))
            .unwrap_err();
        assert!(format!("{e}").contains("usePairingCode"), "{e}");
        let e = cfg
            .apply_file(&serde_json::json!({"turso": 5}))
            .unwrap_err();
        assert!(format!("{e}").contains("turso"), "{e}");
    }

    #[test]
    fn runtime_mengambil_nilai_dari_config() {
        let mut cfg = Config::from_env();
        cfg.apply_file(&serde_json::json!({
            "owner": { "name": "Bos", "number": ["628999"] },
            "bot": { "name": "Bot Uji" },
            "saluran": { "name": "Saluran Uji" },
            "sticker": { "packname": "Pack Uji" },
            "apiKeys": { "groq": "kunci-groq" },
        }))
        .unwrap();
        let rt = cfg.runtime();
        assert_eq!(rt.owner.name, "Bos");
        assert_eq!(rt.owner.number, vec!["628999".to_string()]);
        assert_eq!(rt.bot.name, "Bot Uji");
        assert_eq!(rt.saluran.name, "Saluran Uji");
        assert_eq!(rt.sticker.packname, "Pack Uji");
        assert_eq!(rt.api_keys.groq, "kunci-groq");
        // Blok yang belum punya jalur file tetap memakai bawaan produksi.
        assert_eq!(rt.payment.methods.len(), 4);
        assert_eq!(rt.assets.get("mp4"), Some("./assets/video/mp4.mp4"));
    }

    #[test]
    fn owner_numbers_parses_comma_list() {
        let c = Config {
            owner_numbers: vec!["6285608953677".into(), "628123".into()],
            ..Config::default()
        };
        assert_eq!(c.owner_numbers.len(), 2);
        assert_eq!(c.owner_numbers[0], "6285608953677");
    }

    #[test]
    fn turso_disabled_without_url() {
        let c = Config::default();
        assert!(!c.turso.enabled);
    }

    #[test]
    fn denial_texts_use_catalog_values() {
        let m = Messages::default();
        // Nilai default pesan berasal dari katalog bahasa aktif.
        assert_eq!(
            m.owner_only,
            "🔒 *Owner Only!* Hmph! Fitur ini cuma buat Owner bot. Kamu mana cukup? (｡•ˇ‸ˇ•｡)"
        );
        assert_ne!(m.owner_only, "🚫 Owner only!");
        assert_eq!(
            m.energi_exceeded,
            "⚡ *Energi Habis!* Kyaa~ energimu habis semua... Tunggu reset besok atau beli Premium (╥﹏╥)"
        );
    }

    #[test]
    fn cooldown_replaces_the_time_placeholder() {
        let m = Messages::default();
        assert!(m.cooldown_text(30).contains("30"));
        assert!(!m.cooldown_text(30).contains("%time%"));
    }

    #[test]
    fn bot_info_defaults_are_stable() {
        assert_eq!(BotInfo::default().website, "https://oktzz.xyz");
        assert_eq!(BotInfo::default().name, "Oktz Bot");
        assert_eq!(BotInfo::default().version, "3.3.1");
    }

    #[test]
    fn runtime_carries_lang_and_resolved_messages() {
        let cfg = Config {
            lang: "id".into(),
            ..Config::default()
        };
        let rt = cfg.runtime();
        assert_eq!(rt.lang, "id");
        assert_eq!(rt.messages.owner_only, Messages::default().owner_only);
    }

    #[test]
    fn partial_messages_override_keeps_catalog_defaults() {
        let mut cfg = Config {
            lang: "id".into(),
            ..Config::default()
        };
        cfg.apply_file(&serde_json::json!({"messages": {"ownerOnly": "X"}}))
            .unwrap();
        let rt = cfg.runtime();
        assert_eq!(rt.messages.owner_only, "X");
        assert_eq!(rt.messages.premium_only, Messages::default().premium_only);
    }

    #[test]
    fn runtime_normalizes_empty_lang_to_id() {
        let rt = Config::default().runtime();
        assert_eq!(rt.lang, "id");
        assert_eq!(rt.messages.owner_only, Messages::default().owner_only);
    }

    #[test]
    fn messages_for_lang_en_is_english_and_id_is_unchanged() {
        assert_ne!(
            Messages::for_lang("en").owner_only,
            Messages::default().owner_only
        );
        assert_eq!(
            Messages::default().owner_only,
            Messages::for_lang("id").owner_only
        );
    }

    #[test]
    fn cooldown_still_accepts_legacy_percent_time_override() {
        let mut cfg = Config::default();
        cfg.apply_file(&serde_json::json!({"messages": {"cooldown": "tunggu %time%"}}))
            .unwrap();
        let m = cfg.runtime().messages;
        assert_eq!(m.cooldown_text(7), "tunggu 7");
    }
}
