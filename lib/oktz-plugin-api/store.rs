//! Akses baca ke snapshot store yang sudah di-parse pipeline.

use serde_json::Value;

/// Satu baris ranking leaderboard yang dihitung SQLite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaderboardRow {
    pub jid: String,
    pub koin: i64,
    pub bank: i64,
    pub exp: i64,
    pub energi: i64,
    pub level: i64,
    pub name: String,
    pub lid: Option<String>,
    pub value: i64,
}

/// Hasil query leaderboard: top-N, total field, jumlah user, rank pemanggil.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaderboardSnapshot {
    pub rows: Vec<LeaderboardRow>,
    pub total_field: i64,
    pub total_users: usize,
    pub my_rank: Option<usize>,
}

/// Snapshot store yang dipakai gate permission, dibagikan ke plugin tanpa
/// menyalin pohon JSON.
///
/// `settings.json` bisa belasan kali lebih besar setelah di-parse; plugin yang
/// mem-parse ulang file itu untuk setiap command (leaderboard, daftar user,
/// profil user lain) menggandakan puncak memori. Implementasi produksi
/// membungkus `Arc` snapshot yang sama dengan pipeline.
pub trait StoreView: Send + Sync + std::fmt::Debug {
    /// Nilai user untuk kunci store apa adanya.
    fn user(&self, key: &str) -> Option<Value>;

    /// Jumlah user di store.
    fn user_count(&self) -> usize;

    /// Iterasi seluruh user tanpa menyalin nilainya.
    fn for_each_user(&self, f: &mut dyn FnMut(&str, &Value));

    /// Jumlah grup di store.
    fn group_count(&self) -> usize {
        0
    }

    /// Iterasi seluruh grup tanpa menyalin nilainya.
    fn for_each_group(&self, _f: &mut dyn FnMut(&str, &Value)) {}

    /// Cari user berdasarkan JID/mention; implementasi produksi menormalkan LID.
    fn user_by_jid(&self, jid: &str) -> Option<Value> {
        let clean = jid.split('@').next()?;
        self.user(clean)
    }

    /// Cari user lewat nomor; kunci store menyimpan nomor tanpa server.
    fn user_by_phone(&self, phone: &str) -> Option<Value> {
        let mut found = None;
        self.for_each_user(&mut |key, value| {
            if found.is_none() && key.split('@').next().unwrap_or(key) == phone {
                found = Some(value.clone());
            }
        });
        found
    }

    /// Cari PN untuk satu LID tanpa memuat seluruh tabel `lid_cache`.
    fn lid_for_number(&self, _lid: &str) -> Option<String> {
        None
    }

    /// Ranking top-N + total + posisi `me` dihitung backend store.
    /// `field`: `"koin"` (koin + bank), `"exp"`, atau `"energi"`.
    /// `None` = backend tidak mendukung; plugin memakai fallback in-memory.
    fn leaderboard(&self, _field: &str, _me: &str, _limit: usize) -> Option<LeaderboardSnapshot> {
        None
    }
}
