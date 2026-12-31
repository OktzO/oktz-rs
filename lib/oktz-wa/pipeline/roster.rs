//! Roster grup dan cache-nya.

use super::*;

/// Sumber roster grup. Pipeline yang tidak punya `Client` (test, mode offline)
/// memakai [`NoRoster`] dan dapat roster kosong — sama dengan "tidak diketahui",
/// bukan "grup ini kosong".
///
/// Implementasi sungguhan adalah [`ClientSender`], yang memanggil
/// `Client::groups().fetch_metadata()` (`whatsapp-rust-0.8.0/src/features/groups.rs:1770`).
pub trait RosterSource: Send + Sync {
    fn roster(&self, chat: &str) -> SendBoxRoster<'_>;
}

pub type SendBoxRoster<'a> = Pin<Box<dyn Future<Output = Result<GroupRoster, String>> + Send + 'a>>;

/// Default: tidak ada yang bisa tahu roster. Selalu kosong, bukan error —
/// pesan dari grup tetap diproses, plugin `listadmin` yang perlu jailed.
pub struct NoRoster;

impl RosterSource for NoRoster {
    fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
        Box::pin(async { Ok(GroupRoster::default()) })
    }
}

impl RosterSource for ClientSender {
    /// `fetch_metadata` mengembalikan `GroupMetadata.participants` berisi
    /// `GroupParticipant` dengan `participant_type` tri-state:
    /// `Member | Admin | SuperAdmin`.
    fn roster(&self, chat: &str) -> SendBoxRoster<'_> {
        let client = self.client.clone();
        let chat = chat.to_string();
        Box::pin(async move {
            let jid: Jid = chat.parse::<Jid>().map_err(|e| {
                i18n::log_fill(
                    i18n_log::PIPELINE_JID_GROUP_INVALID,
                    &[("jid", &chat), ("error", &e.to_string())],
                )
            })?;
            let meta = client
                .groups()
                .fetch_metadata(&jid)
                .await
                .map_err(|e| e.to_string())?;

            // Bot sendiri dihitung dari daftar peserta: JID bot tidak pernah
            // datang di `MessageInfo`, jadi satu-satunya sumber yang benar
            // adalah roster itu sendiri.
            let mut bot_jids: Vec<String> = Vec::new();
            if let Some(pn) = client.pn() {
                bot_jids.push(pn.to_string());
            }
            if let Some(lid) = client.lid() {
                bot_jids.push(lid.to_string());
            }
            Ok(roster_from(&meta, &bot_jids))
        })
    }
}

/// Direktori store/cache: `DATABASE_PATH` atau `database`. Dipakai untuk
/// menyimpan `database/lid-cache.json`.
pub(super) fn db_dir() -> String {
    std::env::var("DATABASE_PATH")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "database".to_string())
}

/// Identitas roster yang tidak ada di objek user store: PN asli + nama grup.
///
/// Disimpan di `data` (bukan field `Participant` baru) supaya literal
/// `Participant` di seluruh plugin — termasuk test — tidak berubah bentuk.
pub(crate) fn roster_identitas(pn: Option<String>, nama: Option<String>) -> Value {
    let mut obj = serde_json::Map::new();
    if let Some(pn) = pn {
        obj.insert(
            oktz_plugin_api::registry::PN_KEY.to_string(),
            Value::String(pn),
        );
    }
    if let Some(nama) = nama.filter(|n| !n.trim().is_empty()) {
        obj.insert(
            oktz_plugin_api::registry::NAME_KEY.to_string(),
            Value::String(nama),
        );
    }
    Value::Object(obj)
}

pub(super) fn gabung_identitas(identitas: Value, entri: Value) -> Value {
    match (identitas, entri) {
        (Value::Object(mut a), Value::Object(b)) => {
            for (k, v) in b {
                a.insert(k, v);
            }
            Value::Object(a)
        }
        (Value::Object(a), _) => Value::Object(a),
        (_, b) => b,
    }
}

/// `GroupMetadata` → `Ctx::roster`.
///
/// Dipisah dari I/O supaya pemetaannya bisa diuji terhadap tipe asli
/// `whatsapp_rust` tanpa `Client`. `ParticipantType` (`Member | Admin |
/// SuperAdmin`) dibaca lewat `is_admin()`/`is_super_admin()`.
pub fn roster_from(meta: &GroupMetadata, bot_jids: &[String]) -> GroupRoster {
    // Kecocokan admin memakai digit nomor, bukan string JID mentah: di grup
    // LID, JID bot bisa membawa suffix device (`123:16@lid`) sedangkan peserta
    // metadata tidak (`123@lid`), dan PN/LID bisa beda server untuk orang yang
    // sama. Buang server/device/agent dulu, baru ambil digitnya.
    let angka = |s: &str| -> String {
        let tanpa_server = s.split('@').next().unwrap_or(s);
        let tanpa_device = tanpa_server.split(':').next().unwrap_or(tanpa_server);
        let tanpa_agent = tanpa_device.split('.').next().unwrap_or(tanpa_device);
        tanpa_agent.chars().filter(|c| c.is_ascii_digit()).collect()
    };
    let bot_nums: Vec<String> = bot_jids
        .iter()
        .map(|b| angka(b))
        .filter(|n| !n.is_empty())
        .collect();
    let cocok_bot = |p: &GroupParticipant| -> bool {
        if bot_nums.is_empty() {
            return false;
        }
        let mut nums = vec![angka(&p.jid.to_string())];
        if let Some(phone) = &p.phone_number {
            nums.push(angka(&phone.to_string()));
        }
        if let Some(lid) = &p.lid {
            nums.push(angka(&lid.to_string()));
        }
        nums.retain(|n| !n.is_empty());
        bot_nums.iter().any(|bn| {
            nums.iter().any(|n| {
                n == bn
                    || (n.len() >= 8
                        && bn.len() >= 8
                        && (n.ends_with(bn.as_str()) || bn.ends_with(n.as_str())))
            })
        })
    };
    GroupRoster {
        is_bot_admin: meta
            .participants
            .iter()
            .any(|p| p.is_admin() && cocok_bot(p)),
        participants: meta
            .participants
            .iter()
            .map(|p| Participant {
                jid: p.jid.to_string(),
                is_admin: p.is_admin(),
                is_owner: p.is_super_admin(),
                data: crate::pipeline::roster_identitas(
                    p.phone_number.as_ref().map(|pn| pn.to_string()),
                    p.details
                        .as_ref()
                        .and_then(|d| d.display_name.as_ref().map(|s| s.to_string())),
                ),
            })
            .collect(),
    }
}

/// Roster grup hasil baca, per chat, supaya satu grup tidak di-query ulang
/// untuk tiap pesan.
#[derive(Default)]
pub(super) struct RosterCache {
    pub(super) map: HashMap<String, (Instant, Arc<GroupRoster>)>,
    pub(super) ttl: std::time::Duration,
}

impl RosterCache {
    /// TTL default: roster berubah jarang dan `fetch_metadata` selalu unduh
    /// penuh, jadi cache menyeimbangkan biaya jaringan dan staleness.
    pub(super) const DEFAULT_TTL: std::time::Duration = std::time::Duration::from_secs(300);
    /// Batas atas jumlah grup di cache roster agar grup besar tidak menumpuk RAM.
    const MAX_ENTRIES: usize = 64;

    #[cfg(test)]
    pub(super) fn get(&self, chat: &str) -> Option<GroupRoster> {
        self.get_arc(chat).map(|r| (*r).clone())
    }

    pub(super) fn get_arc(&self, chat: &str) -> Option<Arc<GroupRoster>> {
        let (at, r) = self.map.get(chat)?;
        (at.elapsed() < self.ttl).then(|| Arc::clone(r))
    }

    #[cfg(test)]
    pub(super) fn put(&mut self, chat: &str, roster: GroupRoster) {
        self.put_arc(chat, Arc::new(roster));
    }

    /// Buang entri kedaluwarsa tanpa menunggu insert grup baru. Dipanggil
    /// task housekeeping periodik supaya roster grup tidak aktif tidak
    /// menahan RAM selamanya saat bot idle.
    pub(super) fn sweep_expired(&mut self) -> usize {
        let before = self.map.len();
        self.map.retain(|_, (at, _)| at.elapsed() < self.ttl);
        let removed = before - self.map.len();
        if removed > 0 && self.map.capacity() > 4 * self.map.len().max(32) {
            self.map.shrink_to_fit();
        }
        removed
    }

    pub(super) fn put_arc(&mut self, chat: &str, roster: Arc<GroupRoster>) {
        self.sweep_expired();
        while !self.map.contains_key(chat) && self.map.len() >= Self::MAX_ENTRIES {
            let oldest = self
                .map
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    self.map.remove(&k);
                }
                None => break,
            }
        }
        self.map.insert(chat.to_string(), (Instant::now(), roster));
        if self.map.capacity() > 4 * self.map.len().max(32) {
            self.map.shrink_to_fit();
        }
    }

    /// Buang satu grup — roster grup itu berubah.
    pub(super) fn invalidate(&mut self, chat: &str) {
        self.map.remove(chat);
    }

    pub(super) fn clear(&mut self) {
        self.map.clear();
        self.map.shrink_to_fit();
    }
}
