//! Gate yang butuh state & I/O, di atas primitif bebas-I/O di
//! `oktz_router::gates` / `oktz_router::group`.
//!
//! Dipisah dari [`crate::pipeline`] supaya `pipeline.rs` tetap soal routing dan
//! pengiriman, sementara file ini soal "data mana yang hidup di mana".
//!
//! ## Kenapa state-nya in-memory, bukan ke disk
//!
//! `StoreContext` memegang `Arc<JsonStore>` yang dibaca lewat `&self`, dan
//! `JsonStore::write(&self)` menulis seluruh dokumen. Dipanggil per command,
//! itu berarti tiap pesan men-write seluruh `database.json` — hammering disk
//! di hot path, dan lebih buruk lagi, menimpa perubahan yang ditulis jalur
//! lain (pairing/registrasi) karena salinan di memori bisa basi.
//!
//! Yang benar untuk satu proses: **state gate hidup di dalam `Pipeline`**,
//! di bawah `Mutex`, seperti `RateLimiter` yang sudah ada di sana.
//! Konsekuensinya: restart bot menghapus cooldown yang belum kedaluwarsa dan
//! mengembalikan saldo energi ke default tier. Tidak ada user yang kehilangan
//! kredit, dan charge tetap terjadi sebelum dispatch — jadi tidak ada command
//! gratis akibat restart.
//!
//! Trade-off itu dibalik begitu ada jalur tulis store yang bisa dipakai dari
//! sini: ganti dua store di bawah dengan implementasi `CooldownStore` /
//! `EnergiBalance` yang menulis `user.cooldowns` / `user.energi`. Titik
//! sambungnya sempit karena keduanya cuma bicara lewat trait.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use oktz_plugin_api::PluginMeta;
use oktz_router::gates::{
    CooldownStore, EnergiBalance, EnergiDecision, EnergiSettings, InMemoryCooldowns,
    InMemoryEnergi, charge_energi, check_cooldown, set_cooldown,
};
use serde_json::Value;

use oktz_router::Caller;

// =============================================================================
// State gate lintas-pesan
// =============================================================================

/// State yang harus bertahan antar-pesan dalam satu proses.
///
/// Dua store sudah tersedia di `oktz_router::gates` — [`InMemoryCooldowns`] dan
/// [`InMemoryEnergi`] — dengan trait yang persis dibutuhkan, jadi tidak ada
/// tipe baru di sini. Yang ditambahkan cuma pembungkus yang menjaga keduanya
/// di bawah satu `Mutex` supaya tidak bisa ter-update separuh jalan.
#[derive(Default)]
pub struct GateState {
    data: Mutex<GateData>,
}

#[derive(Default)]
struct GateData {
    cooldowns: InMemoryCooldowns,
    energi: InMemoryEnergi,
    /// Waktu pesan terakhir per `chat_sender` (ms).
    last_message_ms: HashMap<String, i64>,
    /// State antispam per `chat_sender`.
    spam: HashMap<String, SpamEntry>,
    /// Command yang sedang dieksekusi. Mencegah dua chat menjalankan
    /// `(sender, plugin)` yang sama sebelum cooldown ditulis.
    in_flight: HashSet<(String, String)>,
}

pub struct CommandPermit<'a> {
    gates: &'a GateState,
    sender: String,
    key: String,
    active: bool,
}

impl CommandPermit<'_> {
    /// Selesai sukses: tulis cooldown lalu lepaskan in-flight.
    pub fn finish(mut self, cooldown_secs: u32, now_ms: i64) {
        self.gates
            .finish_command(&self.sender, &self.key, cooldown_secs, now_ms);
        self.active = false;
    }
}

impl Drop for CommandPermit<'_> {
    fn drop(&mut self) {
        if self.active {
            self.gates.finish_command(&self.sender, &self.key, 0, 0);
        }
    }
}

impl GateState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lock state gate; pulihkan guard dari panic poison supaya bot tetap
    /// hidup.
    fn lock(&self) -> MutexGuard<'_, GateData> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn clear(&self) {
        let mut data = self.lock();
        data.cooldowns = InMemoryCooldowns::default();
        data.energi = InMemoryEnergi::default();
        data.last_message_ms.clear();
        data.last_message_ms.shrink_to_fit();
        data.spam.clear();
        data.spam.shrink_to_fit();
        data.in_flight.clear();
        data.in_flight.shrink_to_fit();
    }

    /// Sisa cooldown dalam detik. `Some(sisa_detik)` = masih aktif → caller
    /// harus bereaksi dan membatalkan dispatch.
    pub fn cooldown_remaining(
        &self,
        caller: &Caller,
        cmd_key: &str,
        cooldown_secs: u32,
        now_ms: i64,
    ) -> Option<u64> {
        let mut data = self.lock();
        data.cooldowns.prune_expired(now_ms);
        check_cooldown(&data.cooldowns, caller, cmd_key, cooldown_secs, now_ms)
    }

    /// Mulai cooldown — dipanggil setelah handler selesai, jadi command yang
    /// gagal di tengah tidak membekukan cooldown.
    pub fn start_cooldown(&self, caller: &Caller, cmd_key: &str, cooldown_secs: u32, now_ms: i64) {
        let mut data = self.lock();
        data.cooldowns.prune_expired(now_ms);
        set_cooldown(&mut data.cooldowns, caller, cmd_key, cooldown_secs, now_ms);
    }

    /// Cek cooldown dan kunci `(sender, plugin)` secara atomik. `None` berarti
    /// masih cooldown atau command yang sama sedang berjalan.
    pub fn begin_command(
        &self,
        caller: &Caller,
        cmd_key: &str,
        cooldown_secs: u32,
        now_ms: i64,
    ) -> Option<CommandPermit<'_>> {
        let mut data = self.lock();
        data.cooldowns.prune_expired(now_ms);
        if check_cooldown(&data.cooldowns, caller, cmd_key, cooldown_secs, now_ms).is_some() {
            return None;
        }
        let key = (caller.sender.clone(), cmd_key.to_string());
        if data.in_flight.contains(&key) {
            return None;
        }
        if data.in_flight.len() >= 1_024 {
            data.in_flight.clear();
        }
        data.in_flight.insert(key.clone());
        Some(CommandPermit {
            gates: self,
            sender: key.0,
            key: key.1,
            active: true,
        })
    }

    fn finish_command(&self, sender: &str, key: &str, secs: u32, now_ms: i64) {
        let mut data = self.lock();
        data.in_flight
            .remove(&(sender.to_string(), key.to_string()));
        if secs > 0 {
            data.cooldowns.prune_expired(now_ms);
            let end = now_ms.saturating_add(i64::from(secs) * 1000);
            data.cooldowns.set_cooldown_end(sender, key, end);
        }
    }

    /// Gate energi termasuk potongannya.
    ///
    /// Saldo yang belum pernah tercatat diisi tier caller — kalau tidak, charge
    /// kedua akan membaca `None` lagi dan membebankan biaya dua kali ke saldo
    /// default.
    pub fn charge_energi(
        &self,
        caller: &Caller,
        meta: &PluginMeta,
        settings: &EnergiSettings,
        overrides: &HashMap<String, i64>,
    ) -> EnergiDecision {
        let mut data = self.lock();
        seed_energi(&mut data.energi, caller, settings);
        charge_energi(&mut data.energi, caller, meta, settings, overrides)
    }

    /// Saldo energi user seperti yang ada di gate state — untuk assert test
    /// bahwa charge terjadi tepat sekali.
    pub fn energy(&self, user: &str) -> Option<i64> {
        self.lock().energi.energy(user)
    }

    /// Cermin saldo untuk test/observability. Sumber produksi tetap store.
    pub fn set_energy(&self, user: &str, value: i64) {
        self.lock().energi.set_energy(user, value);
    }

    /// `0` berarti "tidak pernah", yang membuat gate slowmode selalu lolos
    /// untuk pesan pertama.
    pub fn last_message_ms(&self, key: &str) -> i64 {
        self.lock().last_message_ms.get(key).copied().unwrap_or(0)
    }

    /// Dipanggil hanya saat rantai grup lolos, supaya pesan yang dibuang tidak
    /// memperlambat pesan berikutnya.
    pub fn record_message(&self, key: &str, now_ms: i64) {
        const SLOWMODE_RETAIN_MS: i64 = 3_600_000;
        const SLOWMODE_MAX_KEYS: usize = 4_096;
        let mut data = self.lock();
        // Delay slowmode hitungan detik/menit; entri >1 jam tidak relevan lagi.
        if data.last_message_ms.len() >= 256 {
            data.last_message_ms
                .retain(|_, v| now_ms - *v < SLOWMODE_RETAIN_MS);
        }
        if !data.last_message_ms.contains_key(key)
            && data.last_message_ms.len() >= SLOWMODE_MAX_KEYS
        {
            let mut urut: Vec<(String, i64)> = data
                .last_message_ms
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            urut.sort_unstable_by_key(|(_, v)| *v);
            for (k, _) in urut.into_iter().take(512) {
                data.last_message_ms.remove(&k);
            }
        }
        data.last_message_ms.insert(key.to_string(), now_ms);
        if data.last_message_ms.capacity() > 4 * data.last_message_ms.len().max(64) {
            data.last_message_ms.shrink_to_fit();
        }
    }

    pub fn group_spam_action(
        &self,
        key: &str,
        settings: &GroupSpamSettings,
        now_ms: i64,
    ) -> Option<GroupSpamAction> {
        if !settings.enabled {
            return None;
        }
        const SPAM_MAX_KEYS: usize = 1_024;
        const SPAM_RETAIN_MS: i64 = 600_000;
        let mut data = self.lock();
        if data.spam.len() >= SPAM_MAX_KEYS {
            data.spam
                .retain(|_, e| now_ms.saturating_sub(e.last_ms) < SPAM_RETAIN_MS);
            if data.spam.len() >= SPAM_MAX_KEYS {
                let mut urut: Vec<(String, i64)> = data
                    .spam
                    .iter()
                    .map(|(k, e)| (k.clone(), e.last_ms))
                    .collect();
                urut.sort_unstable_by_key(|(_, t)| *t);
                for (k, _) in urut.into_iter().take(128) {
                    data.spam.remove(&k);
                }
            }
        }
        let entry = data.spam.entry(key.to_string()).or_default();
        let elapsed = now_ms.saturating_sub(entry.last_ms);
        if entry.last_ms == 0 {
            entry.count = 1;
        } else if elapsed < settings.delay_ms {
            entry.count = entry.count.saturating_add(1);
        } else if elapsed > settings.delay_ms.saturating_add(1_000) {
            entry.count = 1;
        } else {
            entry.count = entry.count.saturating_sub(1).max(1);
        }
        entry.last_ms = now_ms;
        if entry.count < 5 {
            return None;
        }
        match settings.action.as_str() {
            "warning" => {
                entry.warnings = entry.warnings.saturating_add(1);
                entry.count = 0;
                if entry.warnings >= 3 {
                    entry.warnings = 0;
                    Some(GroupSpamAction::MaxWarn)
                } else {
                    Some(GroupSpamAction::Warn(entry.warnings))
                }
            }
            "kick" => Some(GroupSpamAction::Kick),
            "delete" => Some(GroupSpamAction::Delete),
            _ => None,
        }
    }

    pub fn clear_spam(&self, key: &str) {
        self.lock().spam.remove(key);
    }

    pub fn reset_spam_count(&self, key: &str) {
        if let Some(e) = self.lock().spam.get_mut(key) {
            e.count = 0;
        }
    }
}

/// Tulis saldo tier ke store kalau user belum punya — see
/// [`GateState::charge_energi`] untuk alasan.
fn seed_energi(store: &mut InMemoryEnergi, caller: &Caller, settings: &EnergiSettings) {
    if store.energy(&caller.sender).is_some() {
        return;
    }
    let tier = if caller.is_owner || caller.is_partner {
        settings.owner
    } else if caller.is_premium {
        settings.premium
    } else {
        settings.default
    };
    // Tier `-1` (tak terbatas) juga ditulis apa adanya: `charge_energi`
    // hubung pendek di `-1` dan tidak akan pernah mengarang angka.
    store.set_energy(&caller.sender, tier);
}

// =============================================================================
// Group settings — `groups[chat]` → `GroupSettings`
// =============================================================================

fn custom_rules_from(entry: &Value) -> Vec<oktz_router::group::CustomRule> {
    entry
        .get("anticustomRules")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    let pattern = r.get("pattern").and_then(Value::as_str)?;
                    Some(oktz_router::group::CustomRule {
                        name: r
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        pattern: pattern.to_string(),
                        rule_type: r
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        action: r.get("action").and_then(Value::as_str).map(str::to_string),
                        flags: r.get("flags").and_then(Value::as_str).map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Apakah ada proteksi, spam, mute, atau slowmode grup yang aktif di entry ini.
///
/// Kalau tidak ada, seluruh rantai gate pasti `Allow` dengan `record = false`,
/// jadi pemanggil tidak perlu membangun `GateEnv`, roster peserta, atau caller.
pub fn group_has_active_gates(entry: &Value) -> bool {
    let on = |key: &str| entry.get(key).and_then(Value::as_str) == Some("on");
    [
        "antilink",
        "antilinkgc",
        "antilinkall",
        "antihidetag",
        "antijudol",
        "antiphising",
        "antiswgc",
        "antitagsw",
        "antispr",
        "anticustom",
    ]
    .iter()
    .any(|key| on(key))
        || [
            "antidocument",
            "antimedia",
            "antisticker",
            "antibot",
            "mute",
            "mutegc",
        ]
        .iter()
        .any(|key| entry.get(*key).and_then(Value::as_bool).unwrap_or(false))
        || entry
            .get("antispam")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        || entry
            .get("mutedMembers")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(Value::is_string))
        || entry
            .get("slowmode")
            .and_then(|sm| sm.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

/// `groups[chat]` → [`oktz_router::group::GroupSettings`] untuk rantai
/// proteksi grup.
///
/// - field `"on"` → `Some("on")`, `null`/hilang → `None`. Gate membandingkan
///   dengan `"on"`, jadi `None` = mati dan `Some("true")` juga mati — boolean
///   `true` tidak menyalakan apa pun.
/// - `*Mode` string mentah; `None` = default `"remove"` di sisi gate.
///
/// `Value::Null` (grup tidak ada di store) menghasilkan semua `None`.
pub fn group_settings_from(entry: &Value) -> oktz_router::group::GroupSettings {
    use oktz_router::group::{GroupSettings, Slowmode};
    let g = |k: &str| entry.get(k).and_then(Value::as_str).map(str::to_string);
    GroupSettings {
        antilink: g("antilink"),
        antilink_mode: g("antilinkMode"),
        antilinkgc: g("antilinkgc"),
        antilinkgc_mode: g("antilinkgcMode"),
        antilinkall: g("antilinkall"),
        antilinkall_mode: g("antilinkallMode"),
        antihidetag: g("antihidetag"),
        antijudol: g("antijudol"),
        antijudol_mode: g("antijudolMode"),
        antiphising: g("antiphising"),
        antiphising_mode: g("antiphisingMode"),
        antiswgc: g("antiswgc"),
        antitagsw: g("antitagsw"),
        antispr: g("antispr"),
        antidocument: entry
            .get("antidocument")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        antimedia: entry
            .get("antimedia")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        antisticker: entry
            .get("antisticker")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        antibot: entry
            .get("antibot")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        mute: entry.get("mute").and_then(Value::as_bool).unwrap_or(false),
        muted_members: entry
            .get("mutedMembers")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        mutegc: entry
            .get("mutegc")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        anticustom: g("anticustom"),
        anticustom_mode: g("anticustomMode"),
        anticustom_rules: custom_rules_from(entry),
        slowmode: entry.get("slowmode").map(|sm| Slowmode {
            enabled: sm.get("enabled").and_then(Value::as_bool).unwrap_or(false),
            delay_secs: sm.get("delay").and_then(Value::as_u64),
            mode: sm.get("mode").and_then(Value::as_str).map(str::to_string),
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSpamSettings {
    pub enabled: bool,
    pub delay_ms: i64,
    pub action: String,
}

impl Default for GroupSpamSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            delay_ms: 2_000,
            action: "warning".into(),
        }
    }
}

pub fn group_spam_settings_from(entry: &Value) -> GroupSpamSettings {
    GroupSpamSettings {
        enabled: entry
            .get("antispam")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        delay_ms: entry
            .get("antispamDelay")
            .and_then(Value::as_i64)
            .unwrap_or(2_000)
            .clamp(500, 10_000),
        action: entry
            .get("antispamAction")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("warning")
            .to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupSpamAction {
    Warn(u32),
    MaxWarn,
    Kick,
    Delete,
}

pub fn group_spam_eligible(caller: &Caller, settings: &oktz_router::group::GroupSettings) -> bool {
    if caller.is_admin || caller.is_owner {
        return false;
    }
    if settings.mute {
        return false;
    }
    if settings.mutegc && !caller.is_partner {
        return false;
    }
    if settings.muted_members.is_empty() {
        return true;
    }
    let strip = |v: &str| v.split('@').next().unwrap_or(v).to_string();
    let sender = strip(&caller.sender);
    !settings.muted_members.iter().any(|jid| {
        let muted = strip(jid);
        muted == sender || muted.ends_with(&sender) || sender.ends_with(&muted)
    })
}

#[derive(Debug, Clone, Copy, Default)]
struct SpamEntry {
    count: u32,
    last_ms: i64,
    warnings: u32,
}

// =============================================================================
// Roster grup → `GroupEnv.participants`
// =============================================================================

/// `GroupRoster` → `Vec<oktz_router::group::Participant>`.
///
/// Alias PN/LID ikut dibawa: `adminFlagsFor` mencocokkan nomor ke ketiga bentuk
/// identitas, dan di grup ber-addressing LID `sender` bisa LID sementara roster
/// menyimpan PN (atau sebaliknya).
///
/// `is_admin` sudah digabung oleh upstream: `roster_from` memakai
/// `is_admin()`, yang true untuk admin maupun superadmin
/// (`features/groups.rs:246`).
pub fn participants_from(
    roster: &oktz_plugin_api::registry::GroupRoster,
) -> Vec<oktz_router::group::Participant> {
    roster
        .participants
        .iter()
        .map(|p| oktz_router::group::Participant {
            id: p.jid.clone(),
            lid: if p.jid.ends_with("@lid") {
                p.jid.clone()
            } else {
                p.phone_number().map(String::from).unwrap_or_default()
            },
            phone_number: p
                .phone_number()
                .map(String::from)
                .unwrap_or_else(|| p.jid.clone()),
            admin: p.is_admin,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user() -> Caller {
        Caller {
            sender: "628123@s.whatsapp.net".into(),
            chat: "628123@s.whatsapp.net".into(),
            ..Default::default()
        }
    }

    #[test]
    fn absent_group_leaves_every_gate_disabled() {
        let s = group_settings_from(&Value::Null);
        assert!(s.antilink.is_none());
        assert!(!s.mutegc);
        assert!(s.slowmode.is_none());
    }

    #[test]
    fn on_literal_is_required_not_truthiness() {
        // Boolean `true` tidak menyalakan antilink; nilainya harus string "on".
        let s = group_settings_from(&json!({"antilink": true, "antilinkMode": "kick"}));
        assert!(s.antilink.is_none(), "boolean true bukan \"on\"");
        assert_eq!(s.antilink_mode.as_deref(), Some("kick"));
        assert_eq!(
            group_settings_from(&json!({"antilink": "on"}))
                .antilink
                .as_deref(),
            Some("on")
        );
    }

    #[test]
    fn slowmode_maps_delay_and_mode() {
        let s = group_settings_from(&json!({
            "slowmode": {"enabled": true, "delay": 45, "mode": "onlycommand"}
        }));
        let sm = s.slowmode.expect("slowmode ada");
        assert!(sm.enabled);
        assert_eq!(sm.delay_secs, Some(45));
        assert_eq!(sm.mode.as_deref(), Some("onlycommand"));
    }

    #[test]
    fn antispr_maps_on_literal_only() {
        assert_eq!(
            group_settings_from(&json!({"antispr": "on"}))
                .antispr
                .as_deref(),
            Some("on")
        );
        assert!(
            group_settings_from(&json!({"antispr": true}))
                .antispr
                .is_none()
        );
        assert!(
            group_settings_from(&json!({"antispr": "off"}))
                .antispr
                .is_some()
        );
    }

    #[test]
    fn cooldown_is_reported_then_can_be_started_and_is_seen_again() {
        let g = GateState::new();
        let c = user();
        assert_eq!(g.cooldown_remaining(&c, "ping", 5, 1_000), None);
        g.start_cooldown(&c, "ping", 5, 1_000);
        // Sisa 5 detik dari now=1000 -> ceil(5000/1000) = 5.
        assert_eq!(g.cooldown_remaining(&c, "ping", 5, 1_000), Some(5));
        // Lewat batas -> None, command boleh jalan lagi.
        assert_eq!(g.cooldown_remaining(&c, "ping", 5, 6_000), None);
        // Command lain punya cooldown sendiri.
        assert_eq!(g.cooldown_remaining(&c, "tebak", 5, 1_000), None);
    }

    #[test]
    fn command_permit_memblokir_pemanggilan_kedua_sampai_selesai() {
        let g = GateState::new();
        let c = user();
        let permit = g
            .begin_command(&c, "ping", 5, 1_000)
            .expect("pertama lolos");
        assert!(g.begin_command(&c, "ping", 5, 1_001).is_none());
        permit.finish(5, 1_002);
        assert!(g.begin_command(&c, "ping", 5, 1_003).is_none());
        assert!(g.begin_command(&c, "ping", 5, 6_003).is_some());
    }

    #[test]
    fn command_permit_drop_tidak_meninggalkan_lock() {
        let g = GateState::new();
        let c = user();
        drop(g.begin_command(&c, "ping", 0, 1_000));
        assert!(g.begin_command(&c, "ping", 0, 1_001).is_some());
    }

    #[test]
    fn lima_pesan_cepat_memicu_warning_dan_reset() {
        let g = GateState::new();
        let s = GroupSpamSettings {
            enabled: true,
            delay_ms: 2_000,
            action: "warning".into(),
        };
        for i in 0..4 {
            assert!(g.group_spam_action("c_u", &s, 1_000 + i).is_none());
        }
        assert_eq!(
            g.group_spam_action("c_u", &s, 1_004),
            Some(GroupSpamAction::Warn(1))
        );
        assert!(g.group_spam_action("c_u", &s, 1_005).is_none());
    }

    #[test]
    fn antispam_disabled_dan_admin_tidak_masuk_gate() {
        let g = GateState::new();
        let off = GroupSpamSettings::default();
        for i in 0..10 {
            assert!(g.group_spam_action("c_u", &off, 1_000 + i).is_none());
        }
        let mut c = user();
        c.is_admin = true;
        assert!(!group_spam_eligible(
            &c,
            &oktz_router::group::GroupSettings::default()
        ));
    }

    #[test]
    fn last_message_defaults_to_zero_so_first_message_never_slowed() {
        let g = GateState::new();
        assert_eq!(g.last_message_ms("chat@sender"), 0);
        g.record_message("chat@sender", 1_234);
        assert_eq!(g.last_message_ms("chat@sender"), 1_234);
    }

    #[test]
    fn clear_mengosongkan_state_gate_dan_menyusutkan_map() {
        let g = GateState::new();
        let c = user();
        g.start_cooldown(&c, "ping", 5, 1_000);
        g.record_message("chat_sender", 1_000);
        {
            let mut data = g.data.lock().unwrap();
            data.spam.insert("chat_sender".into(), SpamEntry::default());
            data.in_flight.insert((c.sender.clone(), "ping".into()));
            data.energi.set_energy(&c.sender, 5);
        }
        assert!(g.cooldown_remaining(&c, "ping", 5, 1_000).is_some());
        g.clear();
        assert_eq!(g.cooldown_remaining(&c, "ping", 5, 1_000), None);
        assert_eq!(g.last_message_ms("chat_sender"), 0);
        assert!(g.energy(&c.sender).is_none());
        let data = g.data.lock().unwrap();
        assert!(data.spam.is_empty());
        assert_eq!(data.spam.capacity(), 0);
        assert!(data.in_flight.is_empty());
        assert_eq!(data.in_flight.capacity(), 0);
        assert_eq!(data.last_message_ms.capacity(), 0);
    }

    #[test]
    fn owner_and_partner_are_cooldown_exempt_but_premium_is_not() {
        let g = GateState::new();
        g.start_cooldown(&user(), "ping", 5, 0);

        let mut owner = user();
        owner.is_owner = true;
        let mut partner = user();
        partner.is_partner = true;
        let mut premium = user();
        premium.is_premium = true;

        assert_eq!(g.cooldown_remaining(&owner, "ping", 5, 10), None);
        assert_eq!(g.cooldown_remaining(&partner, "ping", 5, 10), None);
        assert_eq!(g.cooldown_remaining(&premium, "ping", 5, 10), Some(5));
    }
}
