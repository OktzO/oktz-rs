//! Identitas owner/premium/partner/admin.

use super::*;

/// Identitas pemanggil. Sumber roster TIDAK ada di crate ini — `oktz_core::Config`
/// hanya punya `owner_numbers`, dan premium/admin tidak punya accessor sama sekali.
/// Semua default kosong (bukan siapa pun owner/premium/admin) sampai caller
/// mengisinya; mencocokkan menerima JID penuh ATAU nomor saja.
#[derive(Debug, Clone, Default)]
pub struct Identity {
    pub owners: HashSet<String>,
    pub premium: HashSet<String>,
    pub partners: HashSet<String>,
    pub admins: HashSet<String>,
}

/// Cocok dengan JID penuh, bagian sebelum `@`, atau nomor tanpa sufiks
/// perangkat (`6281:9@s.whatsapp.net` → `6281`).
pub(super) fn listed(set: &HashSet<String>, jid: &str) -> bool {
    if set.contains(jid) {
        return true;
    }
    let user = jid.split('@').next().unwrap_or(jid);
    set.contains(user) || set.contains(user.split(':').next().unwrap_or(user))
}

impl Identity {
    pub fn is_owner(&self, jid: &str) -> bool {
        listed(&self.owners, jid)
    }
    pub fn is_premium(&self, jid: &str) -> bool {
        listed(&self.premium, jid)
    }
    pub fn is_partner(&self, jid: &str) -> bool {
        listed(&self.partners, jid)
    }
    pub fn is_admin(&self, jid: &str) -> bool {
        listed(&self.admins, jid)
    }

    /// Versi ganda: cocokkan `jid` lalu `alt`. Grup ber-addressing LID
    /// mengirim `sender` sebagai `NNNN@lid` dan menaruh PN asli di
    /// `sender_alt` (wacore `messages.rs:1110-1123`), sedangkan roster
    /// owner/premium menyimpan PN. Tanpa pemeriksaan ganda, owner terdeteksi
    /// Free di grup LID.
    pub fn is_owner_any(&self, jid: &str, alt: Option<&str>) -> bool {
        self.is_owner(jid) || alt.is_some_and(|a| self.is_owner(a))
    }
    pub fn is_admin_any(&self, jid: &str, alt: Option<&str>) -> bool {
        self.is_admin(jid) || alt.is_some_and(|a| self.is_admin(a))
    }
    pub fn is_premium_any(&self, jid: &str, alt: Option<&str>) -> bool {
        self.is_premium(jid) || alt.is_some_and(|a| self.is_premium(a))
    }
    pub fn is_partner_any(&self, jid: &str, alt: Option<&str>) -> bool {
        self.is_partner(jid) || alt.is_some_and(|a| self.is_partner(a))
    }
}


pub(super) fn id_inherited(
    premium_expired: &[String],
    partner_expired: &[String],
    owners: &HashSet<String>,
    partner_aktif: &HashSet<String>,
) -> HashSet<String> {
    premium_expired
        .iter()
        .chain(partner_expired)
        .filter(|n| listed(owners, &format!("{n}@s.whatsapp.net")) || partner_aktif.contains(*n))
        .cloned()
        .collect()
}

pub(super) fn id_jadibot_untuk_cleanup(
    premium_expired: &[String],
    partner_expired: &[String],
    inherited: &HashSet<String>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in premium_expired.iter().chain(partner_expired) {
        if inherited.contains(id) || out.contains(id) {
            continue;
        }
        out.push(id.clone());
    }
    out
}

