//! Penjaga kirim saat WhatsApp membatasi akun.
//!
//! Dua status berbeda dengan konsekuensi berbeda:
//! - ban sementara (`<failure reason="402">`) → berhenti kirim total sampai
//!   `expire` habis; retry saat masih banned hanya menaikkan restriction.
//! - reach-out timelock (`463`) → hanya chat yang sudah pernah mengirim ke bot
//!   yang boleh dibalas. Kontak dingin ditahan.

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Batas jumlah chat unik yang dicatat untuk guard reach-out (`463`).
/// Tanpa batas, setiap chat unik yang pernah masuk bertahan di RAM selamanya.
const MAX_SEEN_CHATS: usize = 8_192;

#[derive(Default)]
struct Inner {
    banned_until: Option<Instant>,
    restricted: bool,
    seen: HashSet<String>,
    seen_order: VecDeque<String>,
}

#[derive(Default)]
pub struct BanState {
    inner: Mutex<Inner>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl BanState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_temporary_ban(&self, expire: Duration, now: Instant) {
        lock(&self.inner).banned_until = Some(now + expire);
    }

    pub fn on_reachout(&self, is_active: Option<bool>) {
        if let Some(aktif) = is_active {
            lock(&self.inner).restricted = aktif;
        }
    }

    pub fn note_inbound(&self, chat: &str) {
        let mut inner = lock(&self.inner);
        if inner.seen.contains(chat) {
            return;
        }
        while inner.seen.len() >= MAX_SEEN_CHATS {
            if let Some(oldest) = inner.seen_order.pop_front() {
                inner.seen.remove(&oldest);
            } else {
                inner.seen.clear();
                break;
            }
        }
        let owned = chat.to_string();
        inner.seen_order.push_back(owned.clone());
        inner.seen.insert(owned);
    }

    pub fn clear_seen(&self) {
        let mut inner = lock(&self.inner);
        inner.seen.clear();
        inner.seen.shrink_to_fit();
        inner.seen_order.clear();
        inner.seen_order.shrink_to_fit();
    }

    pub fn temporary_ban_active(&self, now: Instant) -> bool {
        lock(&self.inner)
            .banned_until
            .is_some_and(|until| now < until)
    }

    pub fn restricted(&self) -> bool {
        lock(&self.inner).restricted
    }

    pub fn may_send(&self, chat: &str, now: Instant) -> bool {
        let inner = lock(&self.inner);
        if inner.banned_until.is_some_and(|until| now < until) {
            return false;
        }
        if inner.restricted && !inner.seen.contains(chat) {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_seen_membuang_cache_chat_dan_menyusutkan_alokasi() {
        let b = BanState::new();
        b.note_inbound("chat1@s.whatsapp.net");
        b.on_reachout(Some(true));
        b.clear_seen();
        assert!(!b.may_send("chat1@s.whatsapp.net", Instant::now()));
        let inner = lock(&b.inner);
        assert!(inner.seen.is_empty());
        assert_eq!(inner.seen.capacity(), 0);
        assert!(inner.seen_order.is_empty());
        assert_eq!(inner.seen_order.capacity(), 0);
    }

    #[test]
    fn ban_sementara_menahan_semua_kiriman_sampai_expire() {
        let t0 = Instant::now();
        let b = BanState::new();
        b.note_inbound("6281@s.whatsapp.net");
        b.on_temporary_ban(Duration::from_secs(60), t0);
        assert!(!b.may_send("6281@s.whatsapp.net", t0));
        assert!(!b.may_send("6281@s.whatsapp.net", t0 + Duration::from_secs(59)));
        assert!(b.may_send("6281@s.whatsapp.net", t0 + Duration::from_secs(60)));
        assert!(!b.temporary_ban_active(t0 + Duration::from_secs(60)));
    }

    #[test]
    fn reachout_hanya_menahan_chat_yang_belum_pernah_masuk() {
        let t0 = Instant::now();
        let b = BanState::new();
        b.on_reachout(Some(true));
        assert!(
            !b.may_send("6281@s.whatsapp.net", t0),
            "kontak dingin ditahan"
        );
        b.note_inbound("6281@s.whatsapp.net");
        assert!(
            b.may_send("6281@s.whatsapp.net", t0),
            "chat lama tetap boleh"
        );
        assert!(!b.may_send("6282@s.whatsapp.net", t0));
    }

    #[test]
    fn reachout_selesai_melepas_semua() {
        let t0 = Instant::now();
        let b = BanState::new();
        b.on_reachout(Some(true));
        assert!(!b.may_send("6282@s.whatsapp.net", t0));
        b.on_reachout(Some(false));
        assert!(b.may_send("6282@s.whatsapp.net", t0));
    }

    #[test]
    fn reachout_tanpa_status_tidak_mengubah_apa_pun() {
        let b = BanState::new();
        b.on_reachout(Some(true));
        b.on_reachout(None);
        assert!(b.restricted());
    }

    #[test]
    fn seen_chats_is_strictly_bounded() {
        let ban = BanState::new();
        for i in 0..(MAX_SEEN_CHATS + 500) {
            ban.note_inbound(&format!("628{i}@s.whatsapp.net"));
        }
        let g = ban.inner.lock().unwrap_or_else(|e| e.into_inner());
        assert!(g.seen.len() <= MAX_SEEN_CHATS);
        assert_eq!(g.seen.len(), g.seen_order.len());
    }
}
