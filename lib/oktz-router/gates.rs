//! Stateful and time-based gates: rate limiter, auto-work quota, cooldown, and
//! energy.
//!
//! Time enters as `now_ms`; balances are read/written through caller-provided
//! traits, so this module performs no I/O and its tests are synchronous.

mod auto_work;
mod cooldown;
mod energy;
mod rate_limit;

#[cfg(test)]
mod tests;

pub use auto_work::{AutoWorkDecision, AutoWorkGuard, AutoWorkSettings, consume_auto_work};
pub use cooldown::{
    CooldownStore, InMemoryCooldowns, check_cooldown, is_cooldown_exempt, set_cooldown,
};
pub use energy::{
    EnergiBalance, EnergiDecision, EnergiSettings, EnergyTxn, InMemoryEnergi, UNLIMITED,
    charge_energi, energi_cost, render_limit_deducted, resolve_energi_enabled, update_energi,
};
pub use rate_limit::{ConsumeErr, ConsumeOk, RateLimiter, is_spam_exempt, is_spamming};
