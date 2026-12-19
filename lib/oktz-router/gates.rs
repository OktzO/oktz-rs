//! Stateful and time-based gates: rate limiter, auto-work quota, cooldown, and
//! energy.
//!
//! Time enters as `now_ms`; balances are read/written through caller-provided
//! traits, so this module performs no I/O and its tests are synchronous.

use std::cell::OnceCell;
use std::collections::HashMap;

use oktz_plugin_api::PluginMeta;

use crate::permission::Caller;

/// Sentinel for unlimited energy.
pub const UNLIMITED: i64 = -1;

#[derive(Debug, Clone, Copy)]
struct Entry {
    value: i64,
    expires_at_ms: i64,
}

/// Result of a successful limiter `consume` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConsumeOk {
    pub remaining_points: u32,
}

/// Result of a rejected limiter `consume` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConsumeErr {
    /// Points consumed in the current window (may exceed the limit).
    pub consumed_points: u32,
    pub ms_before_next: i64,
}

/// Fixed-window counter per key.
///
/// `consume` increments before checking the limit, so rejected calls still
/// consume a point. Expired entries restart from 1 instead of incrementing.
#[derive(Debug, Clone)]
pub struct RateLimiter {
    points: u32,
    duration_ms: i64,
    block_ms: i64,
    entries: HashMap<String, Entry>,
    last_prune_ms: i64,
}

impl RateLimiter {
    /// `block_ms == 0` = tanpa blokir.
    pub fn new(points: u32, duration_ms: i64, block_ms: i64) -> Self {
        Self {
            points,
            duration_ms,
            block_ms,
            entries: HashMap::new(),
            last_prune_ms: 0,
        }
    }

    /// Global command limiter: 8 points per 3 seconds, 2-second block.
    pub fn command_global() -> Self {
        Self::new(8, 3_000, 2_000)
    }

    /// Auto-work quota: 10 points per 60 seconds, no block duration.
    pub fn auto_work() -> Self {
        Self::new(10, 60_000, 0)
    }

    fn set(&mut self, key: &str, value: i64, duration_ms: i64, now_ms: i64) -> i64 {
        self.entries.insert(
            key.to_string(),
            Entry {
                value,
                expires_at_ms: now_ms.saturating_add(duration_ms),
            },
        );
        duration_ms
    }

    /// Increment `key` and return `(value, ms_before_next)`.
    fn incr(&mut self, key: &str, now_ms: i64) -> (i64, i64) {
        if let Some(entry) = self.entries.get_mut(key)
            && entry.expires_at_ms.saturating_sub(now_ms) > 0
        {
            entry.value += 1;
            return (entry.value, entry.expires_at_ms.saturating_sub(now_ms));
        }
        // Entri hilang atau basi → jendela baru mulai dari 1.
        let ms = self.set(key, 1, self.duration_ms, now_ms);
        (1, ms)
    }

    fn ms_before_next(&self, key: &str, now_ms: i64) -> i64 {
        self.entries
            .get(key)
            .map_or(0, |e| e.expires_at_ms.saturating_sub(now_ms))
    }

    /// Satu operasi = satu titik. `now_ms` masuk sebagai parameter supaya test deterministik.
    pub fn consume(&mut self, key: &str, now_ms: i64) -> Result<ConsumeOk, ConsumeErr> {
        const MAX_ENTRIES: usize = 16_384;
        // Prune maksimal sekali per detik. `incr` sudah memperlakukan entri
        // basi seperti tidak ada, jadi prune tidak mengubah perilaku.
        if self.entries.len() >= 64 && now_ms.saturating_sub(self.last_prune_ms) >= 1_000 {
            self.entries.retain(|_, e| e.expires_at_ms > now_ms);
            self.last_prune_ms = now_ms;
            if self.entries.capacity() > 4 * self.entries.len().max(64) {
                self.entries.shrink_to_fit();
            }
        }
        if !self.entries.contains_key(key) && self.entries.len() >= MAX_ENTRIES {
            let buang: Vec<String> = self.entries.keys().take(1_024).cloned().collect();
            for k in buang {
                self.entries.remove(&k);
            }
        }
        let (consumed, _ms_before_next) = self.incr(key, now_ms);
        if consumed > i64::from(self.points) {
            // Apply the block only on the first rejected call beyond the limit.
            if self.block_ms > 0 && consumed <= i64::from(self.points) + 1 {
                self.set(key, consumed, self.block_ms, now_ms);
            }
            Err(ConsumeErr {
                consumed_points: consumed as u32,
                ms_before_next: self.ms_before_next(key, now_ms),
            })
        } else {
            Ok(ConsumeOk {
                remaining_points: (i64::from(self.points) - consumed).max(0) as u32,
            })
        }
    }

    pub fn peek(&self, key: &str, now_ms: i64) -> Option<u32> {
        self.entries
            .get(key)
            .filter(|e| e.expires_at_ms.saturating_sub(now_ms) > 0)
            .map(|e| e.value as u32)
    }

    pub fn forget(&mut self, key: &str) {
        self.entries.remove(key);
    }

    pub fn live_keys(&self, now_ms: i64) -> usize {
        self.entries
            .values()
            .filter(|e| e.expires_at_ms.saturating_sub(now_ms) > 0)
            .count()
    }
}

/// Returns `true` when the message should be dropped as spam.
///
/// Owners and premium callers are exempt. When `anti_spam_enabled` is false
/// the limiter is not touched at all.
pub fn is_spamming(
    limiter: &mut RateLimiter,
    caller: &Caller,
    jid: &str,
    now_ms: i64,
    anti_spam_enabled: bool,
) -> bool {
    if !anti_spam_enabled || is_spam_exempt(caller) {
        return false;
    }
    limiter.consume(jid, now_ms).is_err()
}

/// Owners and premium callers are exempt from the command rate limiter.
///
/// Cooldown exemptions differ: owners and partners are exempt, premium is not.
pub fn is_spam_exempt(caller: &Caller) -> bool {
    caller.is_owner || caller.is_premium
}

/// Settings for the auto-work quota gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoWorkSettings {
    pub enabled: bool,
    pub cost: i64,
    pub energi_enabled: bool,
    pub default_energi: i64,
    pub points: u32,
    pub duration_secs: u64,
}

impl Default for AutoWorkSettings {
    /// Production defaults for auto-work quota and energy.
    fn default() -> Self {
        Self {
            enabled: true,
            cost: 1,
            energi_enabled: true,
            default_energi: 99_999,
            points: 10,
            duration_secs: 60,
        }
    }
}

/// Hasil satu percobaan auto-work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoWorkDecision {
    /// `true` = boleh jalan.
    pub allowed: bool,
    /// Energy the caller must deduct via `update_energi`; `0` means no charge.
    ///
    /// With an unlimited balance (`-1`) this still reports `cost`;
    /// `update_energi` is responsible for skipping the write.
    pub deduct: i64,
}

impl AutoWorkDecision {
    const ALLOWED: Self = Self {
        allowed: true,
        deduct: 0,
    };
    const DENIED: Self = Self {
        allowed: false,
        deduct: 0,
    };
}

/// Evaluate one auto-work quota attempt.
///
/// Order matters:
/// 1. Disabled → allowed with no side effects.
/// 2. Owner or premium → allowed with no side effects (no limiter or energy
///    check). Partners are not exempt here.
/// 3. Check balance unless it is unlimited (`-1`).
/// 4. Consume a limiter point; rejection denies the request.
/// 5. Return the energy cost to deduct.
pub fn consume_auto_work(
    limiter: &mut RateLimiter,
    caller: &Caller,
    key: &str,
    settings: &AutoWorkSettings,
    user_energi: Option<i64>,
    now_ms: i64,
) -> AutoWorkDecision {
    if !settings.enabled || caller.is_owner || caller.is_premium {
        return AutoWorkDecision::ALLOWED;
    }

    let charge_energi = settings.cost > 0 && settings.energi_enabled;
    if charge_energi {
        let current = user_energi.unwrap_or(settings.default_energi);
        // `-1` = tak terbatas: hanya melompati cek SALDO, bukan limiter.
        if current != UNLIMITED && current < settings.cost {
            return AutoWorkDecision::DENIED;
        }
    }

    if limiter.consume(key, now_ms).is_err() {
        return AutoWorkDecision::DENIED;
    }

    AutoWorkDecision {
        allowed: true,
        deduct: if charge_energi { settings.cost } else { 0 },
    }
}

/// Memoizes one `AutoWorkDecision` per message.
///
/// Several expensive work paths can ask for auto-work on the same message;
/// without memoization a single message could spend several quota points.
/// The first decision, including denial, is returned for every later call.
#[derive(Debug)]
pub struct AutoWorkGuard {
    decided: OnceCell<AutoWorkDecision>,
}

impl Default for AutoWorkGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoWorkGuard {
    pub fn new() -> Self {
        Self {
            decided: OnceCell::new(),
        }
    }

    /// Evaluate `charge` once; later calls return the stored decision.
    pub fn allow(&mut self, charge: impl FnOnce() -> AutoWorkDecision) -> AutoWorkDecision {
        *self.decided.get_or_init(charge)
    }

    /// Sudah pernah diputuskan? (untuk assert di test)
    pub fn is_decided(&self) -> bool {
        self.decided.get().is_some()
    }
}

/// Storage for cooldown deadlines keyed by `(user, command)`.
pub trait CooldownStore {
    /// `user.cooldowns[command]` sebagai epoch ms; `None` = belum pernah.
    fn cooldown_end(&self, user: &str, cmd_key: &str) -> Option<i64>;
    fn set_cooldown_end(&mut self, user: &str, cmd_key: &str, end_ms: i64);
}

/// Implementasi in-memory untuk test dan mode single-process.
#[derive(Debug, Default)]
pub struct InMemoryCooldowns {
    map: HashMap<(String, String), i64>,
}

impl CooldownStore for InMemoryCooldowns {
    fn cooldown_end(&self, user: &str, cmd_key: &str) -> Option<i64> {
        self.map
            .get(&(user.to_string(), cmd_key.to_string()))
            .copied()
    }

    fn set_cooldown_end(&mut self, user: &str, cmd_key: &str, end_ms: i64) {
        self.map
            .insert((user.to_string(), cmd_key.to_string()), end_ms);
    }
}

impl InMemoryCooldowns {
    pub fn prune_expired(&mut self, now_ms: i64) {
        const MAX_COOLDOWNS: usize = 16_384;
        self.map.retain(|_, end| *end > now_ms);
        if self.map.len() > MAX_COOLDOWNS {
            let buang: Vec<(String, String)> = self
                .map
                .keys()
                .take(self.map.len() - MAX_COOLDOWNS / 2)
                .cloned()
                .collect();
            for k in buang {
                self.map.remove(&k);
            }
        }
        if self.map.capacity() > 4 * self.map.len().max(64) {
            self.map.shrink_to_fit();
        }
    }
}

/// Owners and partners are exempt from cooldowns.
///
/// Premium callers are not exempt here even though they are exempt from the
/// rate limiter and auto-work gate.
pub fn is_cooldown_exempt(caller: &Caller) -> bool {
    caller.is_owner || caller.is_partner
}

/// Check an active cooldown and return the whole remaining seconds.
///
/// A positive result means the call is denied and the caller reacts instead of
/// replying. Remaining time rounds up, so 1 ms still yields one second.
pub fn check_cooldown<S: CooldownStore + ?Sized>(
    store: &S,
    caller: &Caller,
    cmd_key: &str,
    cooldown_secs: u32,
    now_ms: i64,
) -> Option<u64> {
    if cooldown_secs == 0 || is_cooldown_exempt(caller) {
        return None;
    }
    let remaining_ms = store.cooldown_end(&caller.sender, cmd_key)? - now_ms;
    if remaining_ms <= 0 {
        return None;
    }
    // `remaining_ms > 0` sudah dipastikan di atas; `u64::div_ceil` stabil
    // sedangkan padanannya untuk `i64` masih unstable (`int_roundings`).
    Some((remaining_ms as u64).div_ceil(1000))
}

/// Record a cooldown after a handler finishes successfully.
///
/// Failed handlers should not leave a cooldown behind.
pub fn set_cooldown<S: CooldownStore + ?Sized>(
    store: &mut S,
    caller: &Caller,
    cmd_key: &str,
    cooldown_secs: u32,
    now_ms: i64,
) {
    if cooldown_secs == 0 || is_cooldown_exempt(caller) {
        return;
    }
    let end = now_ms.saturating_add(i64::from(cooldown_secs) * 1000);
    store.set_cooldown_end(&caller.sender, cmd_key, end);
}

/// Sumber/penerima saldo energi. `None` = user tidak ada di DB.
pub trait EnergiBalance {
    /// Stored energy balance, or `None` when the user has no record.
    fn energy(&self, user: &str) -> Option<i64>;
    /// Tulis saldo baru.
    fn set_energy(&mut self, user: &str, value: i64);
}

/// Saldo transient untuk satu charge: caller mengisi `current`, gate menulis
/// `next` kalau ada potongan.
#[derive(Debug, Clone, Copy)]
pub struct EnergyTxn {
    pub current: Option<i64>,
    pub next: Option<i64>,
}

impl EnergiBalance for EnergyTxn {
    fn energy(&self, _user: &str) -> Option<i64> {
        self.current
    }

    fn set_energy(&mut self, _user: &str, value: i64) {
        self.next = Some(value);
    }
}

/// Implementasi in-memory untuk test dan mode single-process.
#[derive(Debug, Default)]
pub struct InMemoryEnergi {
    map: HashMap<String, i64>,
}

impl EnergiBalance for InMemoryEnergi {
    fn energy(&self, user: &str) -> Option<i64> {
        self.map.get(user).copied()
    }

    fn set_energy(&mut self, user: &str, value: i64) {
        const MAX_USERS: usize = 8_192;
        if !self.map.contains_key(user) && self.map.len() >= MAX_USERS {
            // Buang sebagian entri lama daripada mengosongkan seluruh saldo
            // 50.000 user sekaligus dan menyusutkan alokasi bucket map.
            let buang: Vec<String> = self.map.keys().take(1_024).cloned().collect();
            for k in buang {
                self.map.remove(&k);
            }
            self.map.shrink_to_fit();
        }
        self.map.insert(user.to_string(), value);
    }
}

/// Resolve the energy-enabled flag: an explicit database setting overrides
/// the configured default.
pub fn resolve_energi_enabled(db_setting: Option<bool>, config_enabled: bool) -> bool {
    db_setting.unwrap_or(config_enabled)
}

/// Global energy settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnergiSettings {
    pub enabled: bool,
    /// Used by owners and partners alike.
    pub owner: i64,
    pub premium: i64,
    pub default: i64,
}

impl Default for EnergiSettings {
    /// Owner is unlimited (`-1`), premium starts at `99_999_999`, default at
    /// `99_999`.
    fn default() -> Self {
        Self {
            enabled: true,
            owner: UNLIMITED,
            premium: 99_999_999,
            default: 99_999,
        }
    }
}

impl EnergiSettings {
    /// Effective starting balance for a caller tier.
    pub fn tier_for(&self, caller: &Caller) -> i64 {
        if caller.is_owner || caller.is_partner {
            self.owner
        } else if caller.is_premium {
            self.premium
        } else {
            self.default
        }
    }
}

/// Effective energy cost for a command.
///
/// A per-plugin override wins over `meta.energi`, including an explicit `0`
/// that makes the command free. Negative costs clamp to zero.
pub fn energi_cost(meta: &PluginMeta, overrides: &HashMap<String, i64>) -> i64 {
    match overrides.get(&meta.name) {
        Some(v) => *v,
        None => meta.energi.max(0),
    }
}

/// Hasil gate energi untuk satu dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnergiDecision {
    /// `false` = saldo kurang, caller membalas pesan "energi habis".
    pub allowed: bool,
    /// Saldo tak terbatas (`-1` di tier atau di user) — cek dan potongan
    /// dilewati seluruhnya.
    pub unlimited: bool,
    /// Potongan yang sudah diterapakan oleh `charge_energi` ke `balance`.
    pub deducted: i64,
    /// Saldo SETELAH potongan — caller yang memutuskan boleh tidak mengirim
    /// notification setting.
    pub remaining: Option<i64>,
}

impl EnergiDecision {
    const NOOP: Self = Self {
        allowed: true,
        unlimited: false,
        deducted: 0,
        remaining: None,
    };
    const UNLIMITED: Self = Self {
        allowed: true,
        unlimited: true,
        deducted: 0,
        remaining: None,
    };
    const INSUFFICIENT: Self = Self {
        allowed: false,
        unlimited: false,
        deducted: 0,
        remaining: None,
    };
}

/// Apply a positive or negative energy delta and return the new balance.
///
/// Unlimited balances (`-1`), whether stored or from the caller tier, are
/// never rewritten. Results clamp at zero.
pub fn update_energi<B: EnergiBalance + ?Sized>(
    balance: &mut B,
    caller: &Caller,
    settings: &EnergiSettings,
    delta: i64,
) -> i64 {
    let stored = balance.energy(&caller.sender);
    if stored == Some(UNLIMITED)
        || ((caller.is_owner || caller.is_partner) && settings.owner == UNLIMITED)
        || (caller.is_premium && settings.premium == UNLIMITED)
    {
        return UNLIMITED;
    }
    let current = stored.unwrap_or(settings.tier_for(caller));
    let next = current.saturating_add(delta).max(0);
    balance.set_energy(&caller.sender, next);
    next
}

/// Charge energy for one dispatch, deducting immediately before the handler
/// runs. Failed handlers are not refunded.
///
/// The deduction is tied to the single `&mut balance` call so a dispatch can
/// never be charged twice.
pub fn charge_energi<B: EnergiBalance + ?Sized>(
    balance: &mut B,
    caller: &Caller,
    meta: &PluginMeta,
    settings: &EnergiSettings,
    overrides: &HashMap<String, i64>,
) -> EnergiDecision {
    let cost = energi_cost(meta, overrides);
    if !settings.enabled || cost <= 0 {
        return EnergiDecision::NOOP;
    }

    let stored = balance.energy(&caller.sender);
    let tier = settings.tier_for(caller);

    // Unlimited tier or stored balance bypasses both the check and the write.
    if tier == UNLIMITED || stored == Some(UNLIMITED) {
        return EnergiDecision::UNLIMITED;
    }

    let current = stored.unwrap_or(tier);
    if current < cost {
        return EnergiDecision::INSUFFICIENT;
    }

    let next = update_energi(balance, caller, settings, -cost);
    EnergiDecision {
        allowed: true,
        unlimited: false,
        deducted: cost,
        remaining: Some(next),
    }
}

/// Fill `{amount}` and `{sisa}` placeholders in the limit message.
pub fn render_limit_deducted(template: &str, amount: i64, remaining: i64) -> String {
    template
        .replace("{amount}", &amount.to_string())
        .replace("{sisa}", &remaining.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "628123@s.whatsapp.net";
    const T0: i64 = 1_000_000;

    fn user() -> Caller {
        Caller {
            sender: USER.into(),
            chat: USER.into(),
            ..Default::default()
        }
    }

    fn owner() -> Caller {
        Caller {
            is_owner: true,
            ..user()
        }
    }

    fn premium() -> Caller {
        Caller {
            is_premium: true,
            ..user()
        }
    }

    fn partner() -> Caller {
        Caller {
            is_partner: true,
            ..user()
        }
    }

    fn meta(name: &str, energi: i64) -> PluginMeta {
        PluginMeta {
            name: name.into(),
            energi,
            ..Default::default()
        }
    }

    // ---------- Rate limiter ----------

    #[test]
    fn rate_limiter_allows_eight_then_blocks_the_ninth() {
        let mut rl = RateLimiter::command_global();
        for i in 0..8 {
            assert!(
                rl.consume(USER, T0).is_ok(),
                "command ke-{} harus lolos",
                i + 1
            );
        }
        let blocked = rl.consume(USER, T0).unwrap_err();
        assert_eq!(blocked.consumed_points, 9);
    }

    #[test]
    fn rate_limiter_block_expires_after_block_duration() {
        let mut rl = RateLimiter::command_global();
        for _ in 0..9 {
            let _ = rl.consume(USER, T0);
        }
        assert!(rl.consume(USER, T0 + 1999).is_err(), "masih diblokir");
        // The block overwrites the entry with a 2-second TTL, so a fresh
        // window starts exactly at 2000 ms.
        assert!(
            rl.consume(USER, T0 + 2000).is_ok(),
            "setelah blockDuration harus boleh lagi"
        );
    }

    #[test]
    fn rate_limiter_rejected_calls_still_consume_points() {
        // Rejected calls still consume points, keeping sustained spam under
        // pressure until the window expires.
        let mut rl = RateLimiter::command_global();
        for _ in 0..9 {
            let _ = rl.consume(USER, T0);
        }
        let err = rl.consume(USER, T0).unwrap_err();
        assert_eq!(err.consumed_points, 10);
        assert_eq!(rl.peek(USER, T0), Some(10));
    }

    #[test]
    fn rate_limiter_does_not_extend_block_on_extra_calls() {
        // Extra calls while blocked do not install a new block period.
        let mut rl = RateLimiter::command_global();
        for _ in 0..9 {
            let _ = rl.consume(USER, T0);
        }
        let _ = rl.consume(USER, T0 + 1000); // masih dalam blokir
        assert!(
            rl.consume(USER, T0 + 1999).is_err(),
            "blokir tidak boleh diperpanjang oleh panggilan tambahan"
        );
        assert!(rl.consume(USER, T0 + 2000).is_ok());
    }

    #[test]
    fn rate_limiter_owner_is_exempt() {
        let mut rl = RateLimiter::command_global();
        for _ in 0..20 {
            assert!(!is_spamming(&mut rl, &owner(), USER, T0, true));
        }
        assert_eq!(
            rl.peek(USER, T0),
            None,
            "exempt tak boleh menyentuh limiter"
        );
    }

    #[test]
    fn rate_limiter_premium_is_exempt() {
        let mut rl = RateLimiter::command_global();
        for _ in 0..20 {
            assert!(!is_spamming(&mut rl, &premium(), USER, T0, true));
        }
        assert_eq!(rl.peek(USER, T0), None);
    }

    #[test]
    fn rate_limiter_partner_with_premium_flag_is_exempt() {
        // Identity loading marks partners as premium, so real partner callers
        // see `is_premium = true` and are exempt like owners.
        let mut p = partner();
        p.is_premium = true;
        let mut rl = RateLimiter::command_global();
        for _ in 0..20 {
            assert!(!is_spamming(&mut rl, &p, USER, T0, true));
        }
        assert_eq!(rl.peek(USER, T0), None);
    }

    #[test]
    fn rate_limiter_disabled_never_blocks() {
        let mut rl = RateLimiter::command_global();
        for _ in 0..50 {
            assert!(!is_spamming(&mut rl, &user(), USER, T0, false));
        }
        assert_eq!(rl.peek(USER, T0), None);
    }

    #[test]
    fn rate_limiter_is_keyed_per_sender() {
        let mut rl = RateLimiter::command_global();
        for _ in 0..8 {
            assert!(rl.consume(USER, T0).is_ok());
        }
        assert!(rl.consume(USER, T0).is_err());
        assert!(
            rl.consume("628999@s.whatsapp.net", T0).is_ok(),
            "sender lain punya ember sendiri"
        );
    }

    // ---------- Kuota auto-work ----------

    #[test]
    fn auto_work_limit_rejects_eleventh_message() {
        let mut rl = RateLimiter::auto_work();
        let s = AutoWorkSettings {
            cost: 0, // fokus ke limiter
            ..Default::default()
        };
        for i in 0..10 {
            assert!(
                consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0).allowed,
                "pesan ke-{} harus lolos",
                i + 1
            );
        }
        assert!(
            !consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0).allowed,
            "pesan ke-11 harus kena limit"
        );
    }

    #[test]
    fn auto_work_limiter_still_blocks_while_energy_is_charged() {
        // Urutan itu load-bearing: cek saldo harus TIDAK menggantikan limiter.
        // Kalau `cost > 0` dan saldo masih cukup, kuota habis harus tetap menolak
        // (dan tidak boleh memotong energi).
        let mut rl = RateLimiter::auto_work();
        let s = AutoWorkSettings {
            cost: 2,
            ..Default::default()
        };
        for i in 0..10 {
            assert!(consume_auto_work(&mut rl, &user(), "k", &s, Some(10_000), T0).allowed);
            assert_eq!(rl.peek("k", T0), Some(i as u32 + 1));
        }
        let d = consume_auto_work(&mut rl, &user(), "k", &s, Some(10_000), T0);
        assert!(
            !d.allowed,
            "limit auto-work tetap berlaku saat energi dipotong"
        );
        assert_eq!(d.deduct, 0, "pesan yang ditolak limiter tak boleh dipotong");
    }

    #[test]
    fn auto_work_resets_after_window() {
        let mut rl = RateLimiter::auto_work();
        let s = AutoWorkSettings {
            cost: 0,
            ..Default::default()
        };
        for _ in 0..11 {
            let _ = consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0);
        }
        assert!(consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0 + 60_000).allowed);
    }

    #[test]
    fn auto_work_owner_skips_limiter_entirely() {
        let mut rl = RateLimiter::auto_work();
        for _ in 0..50 {
            let d = consume_auto_work(
                &mut rl,
                &owner(),
                "k",
                &AutoWorkSettings::default(),
                Some(0),
                T0,
            );
            assert!(d.allowed, "owner selalu boleh");
            assert_eq!(d.deduct, 0, "owner tidak dipotong energi");
        }
        assert_eq!(rl.peek("k", T0), None, "limiter tak boleh tersentuh");
    }

    #[test]
    fn auto_work_premium_skips_limiter_entirely() {
        let mut rl = RateLimiter::auto_work();
        for _ in 0..50 {
            let d = consume_auto_work(
                &mut rl,
                &premium(),
                "k",
                &AutoWorkSettings::default(),
                Some(0),
                T0,
            );
            assert!(d.allowed);
            assert_eq!(d.deduct, 0);
        }
        assert_eq!(rl.peek("k", T0), None);
    }

    #[test]
    fn auto_work_unlimited_energy_skips_balance_check_but_consumes_limiter_point() {
        let mut rl = RateLimiter::auto_work();
        let s = AutoWorkSettings::default(); // cost 1
        // Saldo -1: cek SALDO dilewati...
        let d = consume_auto_work(&mut rl, &user(), "k", &s, Some(UNLIMITED), T0);
        assert!(d.allowed);
        // ...tapi titik limiter tetap terpakai.
        assert_eq!(rl.peek("k", T0), Some(1));
        // `update_energi` itself skips rewriting an unlimited balance.
        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, UNLIMITED);
        assert_eq!(
            update_energi(&mut bal, &user(), &EnergiSettings::default(), -1),
            UNLIMITED
        );
        assert_eq!(
            bal.energy(USER),
            Some(UNLIMITED),
            "saldo -1 tak boleh berubah"
        );
    }

    #[test]
    fn auto_work_insufficient_energy_denies_without_touching_limiter() {
        let mut rl = RateLimiter::auto_work();
        let s = AutoWorkSettings {
            cost: 5,
            ..Default::default()
        };
        let d = consume_auto_work(&mut rl, &user(), "k", &s, Some(3), T0);
        assert!(!d.allowed);
        assert_eq!(rl.peek("k", T0), None, "cek saldo gagal BEFORE limiter");
    }

    #[test]
    fn auto_work_charges_energy_when_sufficient() {
        let mut rl = RateLimiter::auto_work();
        let s = AutoWorkSettings {
            cost: 3,
            ..Default::default()
        };
        let d = consume_auto_work(&mut rl, &user(), "k", &s, Some(10), T0);
        assert!(d.allowed);
        assert_eq!(d.deduct, 3);
    }

    #[test]
    fn auto_work_disabled_skips_everything() {
        let mut rl = RateLimiter::auto_work();
        let s = AutoWorkSettings {
            enabled: false,
            cost: 10,
            ..Default::default()
        };
        for _ in 0..50 {
            let d = consume_auto_work(&mut rl, &user(), "k", &s, Some(0), T0);
            assert!(d.allowed);
            assert_eq!(d.deduct, 0);
        }
        assert_eq!(rl.peek("k", T0), None);
    }

    #[test]
    fn auto_work_guard_charges_once_per_message() {
        let mut rl = RateLimiter::auto_work();
        let s = AutoWorkSettings::default();
        let mut guard = AutoWorkGuard::new();
        let mut charges = 0;

        // Six work paths on the same message must share one quota point.
        for _ in 0..6 {
            let d = guard.allow(|| {
                charges += 1;
                consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0)
            });
            assert!(d.allowed);
            assert_eq!(d.deduct, 1);
        }
        assert_eq!(charges, 1, "guard hanya boleh charge sekali");
        assert!(guard.is_decided());
        assert_eq!(rl.peek("k", T0), Some(1), "satu titik limiter terpakai");
    }

    #[test]
    fn auto_work_guard_memoizes_denial_too() {
        // Denials are memoized as well, so repeated calls spend no more quota.
        let mut rl = RateLimiter::auto_work();
        let s = AutoWorkSettings {
            cost: 0,
            ..Default::default()
        };
        for _ in 0..10 {
            let _ = rl.consume("k", T0);
        }
        let mut guard = AutoWorkGuard::new();
        let mut charges = 0;
        for _ in 0..5 {
            assert!(
                !guard
                    .allow(|| {
                        charges += 1;
                        consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0)
                    })
                    .allowed
            );
        }
        assert_eq!(charges, 1);
    }

    #[test]
    fn auto_work_guard_memoizes_per_instance() {
        let mut rl = RateLimiter::auto_work();
        let s = AutoWorkSettings {
            cost: 0,
            ..Default::default()
        };
        let mut charges = 0;
        for _ in 0..3 {
            let mut guard = AutoWorkGuard::new();
            guard.allow(|| {
                charges += 1;
                consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0)
            });
        }
        assert_eq!(charges, 3, "guard baru = pesan baru = kuota baru");
    }

    // ---------- Cooldown ----------

    #[test]
    fn cooldown_first_call_allowed() {
        let mut store = InMemoryCooldowns::default();
        assert_eq!(check_cooldown(&store, &user(), "ping", 5, T0), None);
        set_cooldown(&mut store, &user(), "ping", 5, T0);
    }

    #[test]
    fn cooldown_second_call_returns_remaining_seconds() {
        let mut store = InMemoryCooldowns::default();
        set_cooldown(&mut store, &user(), "ping", 5, T0);
        let remaining =
            check_cooldown(&store, &user(), "ping", 5, T0 + 1000).expect("harus ditolak");
        assert_eq!(remaining, 4, "ceil((5000-1000)/1000)");
    }

    #[test]
    fn cooldown_rounds_up_partial_seconds() {
        let mut store = InMemoryCooldowns::default();
        set_cooldown(&mut store, &user(), "ping", 5, T0);
        // Remaining milliseconds round up: 1 ms becomes 1 second.
        assert_eq!(
            check_cooldown(&store, &user(), "ping", 5, T0 + 4999),
            Some(1)
        );
        assert_eq!(
            check_cooldown(&store, &user(), "ping", 5, T0 + 1000),
            Some(4)
        );
    }

    #[test]
    fn cooldown_expires_after_window() {
        let mut store = InMemoryCooldowns::default();
        set_cooldown(&mut store, &user(), "ping", 5, T0);
        assert!(check_cooldown(&store, &user(), "ping", 5, T0 + 4999).is_some());
        assert_eq!(
            check_cooldown(&store, &user(), "ping", 5, T0 + 5000),
            None,
            "tepat di deadline harus lolos"
        );
    }

    #[test]
    fn cooldown_is_keyed_per_command() {
        let mut store = InMemoryCooldowns::default();
        set_cooldown(&mut store, &user(), "ping", 5, T0);
        assert!(check_cooldown(&store, &user(), "ping", 5, T0).is_some());
        assert_eq!(
            check_cooldown(&store, &user(), "pong", 5, T0),
            None,
            "command lain tidak ikut beku"
        );
    }

    #[test]
    fn cooldown_zero_duration_is_disabled() {
        let mut store = InMemoryCooldowns::default();
        set_cooldown(&mut store, &user(), "ping", 0, T0);
        assert_eq!(check_cooldown(&store, &user(), "ping", 0, T0), None);
        assert_eq!(
            store.cooldown_end(USER, "ping"),
            None,
            "tak ada yang ditulis"
        );
    }

    #[test]
    fn cooldown_owner_is_exempt() {
        let mut store = InMemoryCooldowns::default();
        let mut o = owner();
        o.sender = USER.into();
        set_cooldown(&mut store, &user(), "ping", 5, T0); // user biasa beku dulu
        assert_eq!(check_cooldown(&store, &o, "ping", 5, T0 + 10), None);
        set_cooldown(&mut store, &o, "ping", 5, T0);
        assert_eq!(
            store.cooldown_end(USER, "ping"),
            Some(T0 + 5000),
            "exempt juga berarti tidak pernah SET cooldown"
        );
    }

    #[test]
    fn cooldown_partner_is_exempt() {
        let mut store = InMemoryCooldowns::default();
        set_cooldown(&mut store, &partner(), "ping", 5, T0);
        assert_eq!(check_cooldown(&store, &partner(), "ping", 5, T0), None);
    }

    #[test]
    fn cooldown_premium_is_not_exempt() {
        // Premium is exempt from the rate limiter and auto-work gate, but not
        // from cooldowns.
        let mut store = InMemoryCooldowns::default();
        let p = premium();
        set_cooldown(&mut store, &p, "ping", 5, T0);
        assert!(
            check_cooldown(&store, &p, "ping", 5, T0).is_some(),
            "premium tetap kena cooldown"
        );
    }

    // ---------- Energi ----------

    #[test]
    fn energi_sufficient_balance_deducts_exact_cost_and_reports_remainder() {
        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, 50);
        let d = charge_energi(
            &mut bal,
            &user(),
            &meta("heavy", 7),
            &EnergiSettings::default(),
            &HashMap::new(),
        );
        assert!(d.allowed);
        assert!(!d.unlimited);
        assert_eq!(d.deducted, 7);
        assert_eq!(d.remaining, Some(43));
        assert_eq!(bal.energy(USER), Some(43), "saldo harus benar-benar turun");
    }

    #[test]
    fn energi_insufficient_balance_denies() {
        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, 3);
        let d = charge_energi(
            &mut bal,
            &user(),
            &meta("heavy", 7),
            &EnergiSettings::default(),
            &HashMap::new(),
        );
        assert!(!d.allowed);
        assert_eq!(d.deducted, 0);
        assert_eq!(bal.energy(USER), Some(3), "saldo tak boleh tersentuh");
    }

    #[test]
    fn energi_exact_balance_is_allowed_and_drops_to_zero() {
        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, 7);
        let d = charge_energi(
            &mut bal,
            &user(),
            &meta("heavy", 7),
            &EnergiSettings::default(),
            &HashMap::new(),
        );
        assert!(d.allowed, "saldo pas-pasan cukup");
        assert_eq!(d.remaining, Some(0));
        assert_eq!(bal.energy(USER), Some(0));
    }

    #[test]
    fn energi_override_map_beats_meta() {
        let mut ov = HashMap::new();
        ov.insert("heavy".to_string(), 20);
        assert_eq!(energi_cost(&meta("heavy", 7), &ov), 20);

        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, 50);
        let d = charge_energi(
            &mut bal,
            &user(),
            &meta("heavy", 7),
            &EnergiSettings::default(),
            &ov,
        );
        assert_eq!(d.deducted, 20, "override menang atas meta");
        assert_eq!(bal.energy(USER), Some(30));
    }

    #[test]
    fn energi_zero_override_disables_the_cost() {
        // An explicit override of 0 disables the cost instead of falling back
        // to `meta.energi`.
        let mut ov = HashMap::new();
        ov.insert("heavy".to_string(), 0);
        assert_eq!(energi_cost(&meta("heavy", 7), &ov), 0);

        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, 1);
        let d = charge_energi(
            &mut bal,
            &user(),
            &meta("heavy", 7),
            &EnergiSettings::default(),
            &ov,
        );
        assert!(d.allowed);
        assert_eq!(d.deducted, 0);
        assert_eq!(bal.energy(USER), Some(1));
    }

    #[test]
    fn energi_missing_override_falls_back_to_meta_then_zero() {
        let ov = HashMap::new();
        assert_eq!(energi_cost(&meta("a", 4), &ov), 4);
        assert_eq!(energi_cost(&meta("b", 0), &ov), 0, "meta 0 = gratis");
    }

    #[test]
    fn energi_minus_one_means_unlimited_no_deduction() {
        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, UNLIMITED);
        let d = charge_energi(
            &mut bal,
            &user(),
            &meta("heavy", 7),
            &EnergiSettings::default(),
            &HashMap::new(),
        );
        assert!(d.allowed);
        assert!(d.unlimited);
        assert_eq!(d.deducted, 0);
        assert_eq!(bal.energy(USER), Some(UNLIMITED), "tidak ada penulisan");
    }

    #[test]
    fn energi_minus_one_tier_default_means_unlimited() {
        // `config.energi.owner = -1` → owner/partner tak terbatas tanpa pernah
        // menyentuh record user.
        let mut bal = InMemoryEnergi::default();
        let d = charge_energi(
            &mut bal,
            &owner(),
            &meta("heavy", 7),
            &EnergiSettings::default(),
            &HashMap::new(),
        );
        assert!(d.allowed && d.unlimited);
        assert_eq!(bal.energy(USER), None, "record user tak pernah dibuat");
    }

    #[test]
    fn energi_premium_tier_limit_applies_when_configured() {
        // Kalau `config.energi.premium` diubah jadi angka, premium ikut
        // dipotong seperti user biasa.
        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, 100);
        let settings = EnergiSettings {
            premium: 1_000,
            ..Default::default()
        };
        let d = charge_energi(
            &mut bal,
            &premium(),
            &meta("heavy", 7),
            &settings,
            &HashMap::new(),
        );
        assert_eq!(d.deducted, 7);
        assert_eq!(bal.energy(USER), Some(93));
    }

    #[test]
    fn energi_falls_back_to_tier_default_when_user_has_no_record() {
        let settings = EnergiSettings {
            default: 10,
            owner: UNLIMITED,
            premium: 1_000,
            enabled: true,
        };
        let mut bal = InMemoryEnergi::default();
        let d = charge_energi(
            &mut bal,
            &user(),
            &meta("heavy", 4),
            &settings,
            &HashMap::new(),
        );
        assert!(d.allowed);
        assert_eq!(d.remaining, Some(6));
        assert_eq!(bal.energy(USER), Some(6));
    }

    #[test]
    fn energi_zero_cost_is_a_noop() {
        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, 0);
        let d = charge_energi(
            &mut bal,
            &user(),
            &meta("free", 0),
            &EnergiSettings::default(),
            &HashMap::new(),
        );
        assert!(d.allowed);
        assert!(!d.unlimited);
        assert_eq!(d.deducted, 0);
    }

    #[test]
    fn energi_disabled_is_a_noop() {
        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, 1);
        let settings = EnergiSettings {
            enabled: false,
            ..Default::default()
        };
        let d = charge_energi(
            &mut bal,
            &user(),
            &meta("heavy", 7),
            &settings,
            &HashMap::new(),
        );
        assert!(d.allowed);
        assert_eq!(d.deducted, 0);
        assert_eq!(bal.energy(USER), Some(1));
    }

    /// `deducted` dilaporkan sekali dan saldo ditulis tepat sekali per
    /// dispatch — tidak ada jalan untuk memotong dua kali.
    #[test]
    fn energi_deducts_exactly_once_per_dispatch() {
        struct Counting {
            inner: InMemoryEnergi,
            writes: usize,
        }
        impl EnergiBalance for Counting {
            fn energy(&self, user: &str) -> Option<i64> {
                self.inner.energy(user)
            }
            fn set_energy(&mut self, user: &str, value: i64) {
                self.writes += 1;
                self.inner.set_energy(user, value);
            }
        }

        let mut bal = Counting {
            inner: InMemoryEnergi::default(),
            writes: 0,
        };
        bal.inner.set_energy(USER, 100);

        let d = charge_energi(
            &mut bal,
            &user(),
            &meta("heavy", 7),
            &EnergiSettings::default(),
            &HashMap::new(),
        );
        assert_eq!(d.deducted, 7);
        assert_eq!(bal.writes, 1, "satu dispatch = satu penulisan saldo");
        assert_eq!(bal.energy(USER), Some(93));
    }

    #[test]
    fn update_energi_clamps_at_zero() {
        // Refunds and charges clamp at zero.
        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, 5);
        assert_eq!(
            update_energi(&mut bal, &user(), &EnergiSettings::default(), -50),
            0
        );
        assert_eq!(bal.energy(USER), Some(0));
    }

    #[test]
    fn update_energi_supports_refund_for_games() {
        // Positive deltas support refunds.
        let mut bal = InMemoryEnergi::default();
        bal.set_energy(USER, 5);
        assert_eq!(
            update_energi(&mut bal, &user(), &EnergiSettings::default(), 10),
            15
        );
    }

    #[test]
    fn resolve_energi_enabled_prefers_db_setting() {
        assert!(resolve_energi_enabled(Some(true), false));
        assert!(!resolve_energi_enabled(Some(false), true));
        assert!(resolve_energi_enabled(None, true));
        assert!(!resolve_energi_enabled(None, false));
    }

    #[test]
    fn render_limit_deducted_fills_placeholders() {
        let msg = render_limit_deducted(
            "🔋 Limit berkurang {amount}. Sisa: {sisa}. Jangan dihabiskan terus, b-baka! (˶˃𐃷˂˶)",
            7,
            43,
        );
        assert_eq!(
            msg, "🔋 Limit berkurang 7. Sisa: 43. Jangan dihabiskan terus, b-baka! (˶˃𐃷˂˶)",
            "limit message template"
        );
    }
}
