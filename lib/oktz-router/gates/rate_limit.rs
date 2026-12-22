use std::collections::HashMap;

use crate::permission::Caller;

#[derive(Debug, Clone, Copy)]
pub(super) struct Entry {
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
    pub(super) entries: HashMap<String, Entry>,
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

    pub fn clear(&mut self) {
        self.entries.clear();
        self.entries.shrink_to_fit();
        self.last_prune_ms = 0;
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

/// Owners, premium callers and bot echoes are exempt from the command rate
/// limiter.
///
/// Cooldown exemptions differ: owners and partners are exempt, premium is not.
pub fn is_spam_exempt(caller: &Caller) -> bool {
    caller.is_owner || caller.is_premium || caller.from_me
}
