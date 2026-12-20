//! Rate limit pengiriman pesan.

use super::*;

pub(super) struct SendThrottle {
    last: Mutex<Option<Instant>>,
    per_chat: Mutex<HashMap<String, Instant>>,
}

impl SendThrottle {
    pub(super) fn new() -> Self {
        Self {
            last: Mutex::new(None),
            per_chat: Mutex::new(HashMap::new()),
        }
    }

    pub(super) async fn wait(&self, chat: &str) {
        let slot = {
            let now = Instant::now();
            let mut g = self.last.lock().unwrap_or_else(|e| e.into_inner());
            let global = reserve_slot(&mut g, now, std::time::Duration::from_millis(300));

            let mut per = self.per_chat.lock().unwrap_or_else(|e| e.into_inner());
            if per.len() >= 2048 {
                per.retain(|_, t| {
                    now.saturating_duration_since(*t) < std::time::Duration::from_secs(60)
                });
                if per.len() >= 2048 {
                    let mut urut: Vec<(String, Instant)> =
                        per.iter().map(|(k, t)| (k.clone(), *t)).collect();
                    urut.sort_unstable_by_key(|(_, t)| *t);
                    for (k, _) in urut.into_iter().take(256) {
                        per.remove(&k);
                    }
                }
                if per.capacity() > 4 * per.len().max(64) {
                    per.shrink_to_fit();
                }
            }
            let seed = jitter_seed(chat, now);
            let interval = jeda_kirim(std::time::Duration::ZERO, seed);
            let start = per.get(chat).copied().map_or(global, |t| t.max(global));
            per.insert(chat.to_string(), start + interval);
            start
        };
        if let Some(wait) = slot.checked_duration_since(Instant::now()) {
            tokio::time::sleep(wait).await;
        }
    }

    pub(super) fn clear(&self) {
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let mut per = self.per_chat.lock().unwrap_or_else(|e| e.into_inner());
        per.clear();
        per.shrink_to_fit();
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.last
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
            && self
                .per_chat
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
    }

    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.per_chat
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .capacity()
    }
}

/// Jeda minimum antar-kiriman di chat yang sama. Jitter supaya polanya tidak
/// seperti metronom; 2-3 detik cukup menahan burst tanpa terasa lambat.
pub(super) const JEDA_CHAT_MS: u64 = 2_000;
pub(super) const JEDA_JITTER_MS: u64 = 1_000;

pub(super) fn jitter_seed(chat: &str, now: std::time::Instant) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    chat.hash(&mut h);
    now.hash(&mut h);
    h.finish()
}

pub(super) fn jeda_kirim(elapsed: std::time::Duration, seed: u64) -> std::time::Duration {
    let jitter = if JEDA_JITTER_MS == 0 {
        0
    } else {
        seed % (JEDA_JITTER_MS + 1)
    };
    std::time::Duration::from_millis(JEDA_CHAT_MS + jitter).saturating_sub(elapsed)
}

pub(super) fn reserve_slot(
    next: &mut Option<Instant>,
    now: Instant,
    gap: std::time::Duration,
) -> Instant {
    let slot = next.map(|t| t.max(now)).unwrap_or(now);
    *next = Some(slot + gap);
    slot
}
