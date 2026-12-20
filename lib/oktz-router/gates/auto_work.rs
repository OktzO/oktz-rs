use std::cell::OnceCell;

use crate::permission::Caller;

use super::energy::UNLIMITED;
use super::rate_limit::RateLimiter;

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
