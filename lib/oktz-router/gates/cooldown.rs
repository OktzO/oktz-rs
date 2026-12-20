use std::collections::HashMap;

use crate::permission::Caller;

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
