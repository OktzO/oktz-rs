//! Sumber konteks plugin dan pembungkus handler.

use super::*;

/// Sumber plugin untuk satu command. Default-nya registry global
/// [`oktz_plugin_api::find`].
///
/// Ada sebagai seam, bukan sebagai kebutuhan produksi: `oktz-wa` tidak
/// depend ke `oktz-plugins`, jadi registry plugin KOSONG di test binary crate
/// ini — `#[plugin]` menulis ke `linkme::distributed_slice`, dan `linkme` bukan
/// dependency langsung `oktz-wa`. Tanpa seam, gate cooldown dan energi tidak
/// bisa diuji sama sekali karena keduanya butuh `meta.cooldown` / `meta.energi`
/// dari plugin yang benar-benar terdaftar.
pub type PluginLookup = Arc<dyn Fn(&str) -> Option<Arc<PluginEntry>> + Send + Sync>;

/// Apa yang boleh dibaca handler plugin untuk mengisi `Ctx`.
///
/// Dipisah dari pipeline supaya handler yang sudah dibungkus bisa memegangnya
/// sendiri: handler bertipe `&'static`, jadi data per-pesan TIDAK boleh
/// ditangkap di dalam handler — hanya sumber yang Deterministik dari `Ctx`
/// (chat/sender) boleh.
#[derive(Clone)]
pub(super) struct PluginCtxSource {
    pub(super) store: Arc<StoreContext>,
    pub(super) rosters: Arc<Mutex<RosterCache>>,
    pub(super) sessions: SessionStore,
    pub(super) http: Arc<dyn HttpGet>,
    /// `config` runtime untuk `ctx.config()`. Default-nya `Runtime::default()`
    /// yang kosong; produksi memasang lewat `Pipeline::with_config`.
    pub(super) config: Arc<oktz_core::config::Runtime>,
    /// `sock` untuk `ctx.sock()`. Default [`SockMati`].
    pub(super) sock: Arc<dyn Sock>,
    /// Manajemen sesi jadibot untuk plugin. Default [`JadibotMati`](oktz_plugin_api::JadibotMati).
    pub(super) jadibot: Arc<dyn oktz_plugin_api::JadibotControl>,
    pub(super) process: Arc<dyn oktz_plugin_api::ProcessControl>,
    /// `fs` untuk plugin. Default [`BerkasPalsu`]; produksi memasang
    /// [`BerkasNyata`] berakar ke direktori kerja.
    pub(super) berkas: Arc<dyn Berkas>,
    /// `db.data.owner` (`owner.json`) untuk `.owner`. Bukan daftar config dan
    /// bukan daftar otorisasi — keduanya punya sumber berbeda.
    pub(super) db_owners: Vec<String>,
    /// JID akun yang menangani pesan — diisi dari `Pipeline::bot_id`.
    pub(super) bot_number: String,
    /// Nomor pemilik sesi jadibot; kosong untuk bot utama.
    pub(super) jadibot_owner: String,
    pub(super) recent_media: Arc<Mutex<HashMap<String, VecDeque<AlbumMedia>>>>,
    pub(super) recent_media_data: Arc<Mutex<HashMap<String, crate::media_fetch::MediaData>>>,
    /// Peta LID-digit → PN-digit yang dipersist ke tabel relasional `lid_cache`.
    /// `None` = belum dibaca dari disk. Leaderboard membacanya supaya user di
    /// luar grup (bahkan di chat pribadi) tetap bisa di-tag nomornya.
    pub(super) lid_cache: Arc<Mutex<Option<HashMap<String, String>>>>,
}

/// Pasangan LID→PN dari roster (hanya yang benar-benar LID).
pub(super) fn c_roster_pairs(roster: &GroupRoster) -> Vec<(String, String)> {
    roster
        .participants
        .iter()
        .filter_map(|p| {
            let pn = p.phone_number()?;
            if !p.jid.ends_with("@lid") {
                return None;
            }
            Some((jid_user_string(&p.jid), jid_user_string(pn)))
        })
        .collect()
}

pub(super) fn jid_user_string(jid: &str) -> String {
    oktz_plugin_api::registry::jid_user(jid).to_string()
}

impl PluginCtxSource {
    pub(super) fn simpan_peta_lid(&self, pasangan: Vec<(String, String)>) {
        if pasangan.is_empty() {
            return;
        }
        let baru: Vec<(String, String)> = {
            let mut guard = self.lid_cache.lock().unwrap_or_else(|e| e.into_inner());
            let map = guard.get_or_insert_with(|| self.store.lid_cache());
            let mut baru = Vec::new();
            for (lid, pn) in pasangan {
                if lid.is_empty() || pn.is_empty() || lid == pn {
                    continue;
                }
                if map.get(&lid) != Some(&pn) {
                    map.insert(lid.clone(), pn.clone());
                    baru.push((lid, pn));
                }
            }
            if baru.is_empty() {
                return;
            }
            const MAX_LID_CACHE: usize = 8_192;
            if map.len() > MAX_LID_CACHE {
                let buang: Vec<String> = map
                    .keys()
                    .take(map.len() - MAX_LID_CACHE / 2)
                    .cloned()
                    .collect();
                for k in buang {
                    map.remove(&k);
                }
                map.shrink_to_fit();
            }
            baru
        };
        self.store.save_lid_pairs(&baru, crate::pipeline::now_ms());
    }

    /// Isi field `Ctx` yang tidak bisa dihitung router: roster grup + state
    /// store. Idempoten dan bebas I/O — semua sudah ada di memori.
    ///
    /// `settings` ikut diisi karena plugin membacanya dari snapshot yang sama
    /// dengan gate permission. Kalau plugin membaca settings lewat jalur lain,
    /// ia bisa melihat override yang tidak dipakai gate untuk pesan yang sama.
    pub(super) fn fill(&self, c: &mut Ctx) {
        self.fill_with(c, true, true);
    }

    /// Jalur answer handler (non-command): jangan enrich seluruh roster dan
    /// jangan clone settings; handler yang butuh data peserta query per-user.
    pub(super) fn fill_answer(&self, c: &mut Ctx) {
        self.fill_with(c, false, false);
    }

    fn fill_with(&self, c: &mut Ctx, enrich_roster: bool, with_settings: bool) {
        // Roster dari caller adalah roster yang dipakai gate permission;
        // cache hanya cadangan untuk Ctx yang tidak membawanya. Membaca
        // ulang cache bisa kosong saat grup tereviksi di antara dispatch
        // dan handler, membuat delete/kick gagal palsu.
        let mut roster = if c.roster.is_empty() {
            let roster_arc = self
                .rosters
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_arc(&c.chat)
                .unwrap_or_default();
            (*roster_arc).clone()
        } else {
            c.roster.clone()
        };
        if enrich_roster && !roster.participants.is_empty() {
            for p in &mut roster.participants {
                let identitas = std::mem::take(&mut p.data);
                // Grup LID menyimpan user dengan kunci PN, jadi PN peserta dicoba
                // kalau kunci LID tidak punya entri.
                let mut entri = self.store.user_entry(&p.jid);
                if entri.is_null()
                    && let Some(pn) = p.phone_number()
                {
                    entri = self.store.user_entry(pn);
                }
                p.data = gabung_identitas(identitas, entri);
            }
        }
        // Simpan PN yang sudah diketahui supaya leaderboard bisa men-tag user
        // ini walau pesannya datang dari grup lain / chat pribadi.
        let mut pasangan = c_roster_pairs(&roster);
        let asal = c.sender.clone();
        c.roster = roster;
        c.sender = c.roster.mention_jid(&c.sender);
        if asal != c.sender {
            pasangan.push((jid_user_string(&asal), jid_user_string(&c.sender)));
        }
        self.simpan_peta_lid(pasangan);
        // Entri lama bisa tersimpan dengan kunci LID; coba kunci asli dulu.
        c.user_data = self.store.user_entry(&asal);
        // JID disebut selalu dalam bentuk PN bila mapping diketahui; LID
        // mentah tidak boleh bocor ke teks balasan. Kalau mapping tidak
        // diketahui, biarkan apa adanya (tidak mengarang nomor).
        for jid in &mut c.mentioned {
            *jid = c.roster.mention_jid(jid);
        }
        if c.user_data.is_null() {
            c.user_data = self.store.user_entry(&c.sender);
        }
        c.group_data = self.store.group_entry(&c.chat);
        if with_settings {
            c.settings = self.store.settings_entry();
        }
        c.sessions = self.sessions.clone();
        c.http = self.http.clone();
        c.config = self.config.clone();
        c.sock = self.sock.clone();
        c.jadibot = self.jadibot.clone();
        c.process = self.process.clone();
        c.jadibot_owner = self.jadibot_owner.clone();
        c.is_jadibot = !self.jadibot_owner.is_empty() || c.is_jadibot;
        c.berkas = self.berkas.clone();
        c.db_owners = self.db_owners.clone();
        c.bot_number = self.bot_number.clone();
        let album = self
            .recent_media
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&c.chat)
            .cloned()
            .unwrap_or_default();
        c.album_media = album.into_iter().collect();
        // Jumlah seluruh store, bukan entri pengirim; plugin tidak punya akses
        // store sendiri.
        let (users, premium, groups) = self.store.store_totals();
        c.store_users = users;
        c.store_premium = premium;
        c.store_groups = groups;
    }
}

/// Handler asli + pembungkus yang mengisi `Ctx`. Satu per plugin.
///
/// Dibuat sekali per plugin per `Pipeline`, bukan per pesan. `Arc` dipakai
/// supaya wrapper ikut dilepas saat `Pipeline` di-drop — jadibot membuat
/// pipeline baru tiap sesi; `Box::leak` di sini menahan `Arc<Client>` sesi
/// lama hidup selamanya.
#[derive(Default)]
pub(super) struct WrappedHandlers {
    pub(super) map: HashMap<usize, Arc<PluginEntry>>,
}

impl WrappedHandlers {
    pub(super) fn get_or_insert(
        &mut self,
        real: &PluginEntry,
        src: &PluginCtxSource,
    ) -> Arc<PluginEntry> {
        let key = std::ptr::from_ref(real) as usize;
        if let Some(e) = self.map.get(&key) {
            return e.clone();
        }
        let handler = real.handler.clone();
        let src = src.clone();
        let entry = Arc::new(PluginEntry {
            meta: real.meta.clone(),
            handler: Arc::new(move |mut c: Ctx| {
                src.fill(&mut c);
                handler(c)
            }),
        });
        self.map.insert(key, entry.clone());
        entry
    }
}
