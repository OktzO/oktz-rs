use std::collections::HashMap;

use oktz_plugin_api::PluginMeta;

use crate::permission::Caller;

/// Sentinel for unlimited energy.
pub const UNLIMITED: i64 = -1;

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
