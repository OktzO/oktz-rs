//! Runtime proteksi dan update grup.

use super::*;

impl Pipeline {
    /// Eksekusi aksi antispam grup. Kegagalan I/O hanya dicatat dan pesan
    /// tetap lanjut.
    pub(super) async fn execute_group_spam(
        &self,
        action: pipeline_gate::GroupSpamAction,
        m: &InboundMessage,
        caller: &Caller,
        roster: &GroupRoster,
        key: &str,
    ) {
        let nomor = caller.sender.split('@').next().unwrap_or(&caller.sender);
        let lang = self.ctx.lang_for(&caller.chat);
        match action {
            pipeline_gate::GroupSpamAction::Warn(level) => {
                let text = teks_antispam_warn(&lang, level, nomor);
                self.send_group_spam_text(&text, m, caller, roster).await;
            }
            pipeline_gate::GroupSpamAction::MaxWarn => {
                let text = teks_antispam_max_warn(&lang, nomor);
                self.send_group_spam_text(&text, m, caller, roster).await;
            }
            pipeline_gate::GroupSpamAction::Kick => {
                if caller.is_bot_admin {
                    let text = teks_antispam_kick(&lang, nomor);
                    self.send_group_spam_text(&text, m, caller, roster).await;
                    let chat = caller.chat.clone();
                    let sender = caller.sender.clone();
                    match self
                        .sock_block(move |s| {
                            s.ubah_peserta(
                                &chat,
                                std::slice::from_ref(&sender),
                                oktz_plugin_api::AksiPeserta::Keluar,
                            )
                        })
                        .await
                    {
                        Ok(_) => self.gates.clear_spam(key),
                        Err(e) => {
                            tracing::warn!(
                                error = %e,
                                "{}",
                                i18n::log_text(i18n_log::PIPELINE_ANTISPAM_KICK_FAILED)
                            );
                            self.gates.reset_spam_count(key);
                        }
                    }
                } else {
                    let text = teks_antispam_not_admin(&lang, nomor);
                    self.send_group_spam_text(&text, m, caller, roster).await;
                    self.gates.reset_spam_count(key);
                }
            }
            pipeline_gate::GroupSpamAction::Delete => {
                if caller.is_bot_admin {
                    if let Err(e) = self
                        .sender
                        .delete_message(&caller.chat, m.info.id.as_str(), &caller.sender, false)
                        .await
                    {
                        tracing::warn!(
                            error = %e,
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_ANTISPAM_DELETE_FAILED)
                        );
                        self.gates.reset_spam_count(key);
                    }
                } else {
                    self.gates.reset_spam_count(key);
                }
            }
        }
    }

    pub(super) async fn send_group_spam_text(
        &self,
        text: &str,
        m: &InboundMessage,
        caller: &Caller,
        roster: &GroupRoster,
    ) {
        let reply = Reply::text(text).with_mentions(vec![roster.mention_jid(&caller.sender)]);
        let target = reply_target(m, &caller.sender);
        match render_reply(&reply, &target) {
            Ok(Some(rendered)) => {
                if let Err(e) = self.deliver(&caller.chat, rendered).await {
                    tracing::warn!(
                        error = %e,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_ANTISPAM_WARN_SEND_FAILED)
                    );
                }
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(
                error = %e,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_ANTISPAM_WARN_RENDER_FAILED)
            ),
        }
    }

    /// Eksekusi keputusan rantai proteksi grup di live path.
    ///
    /// Urutan delete → kick → reply. Reply tanpa delete dikirim apa adanya;
    /// `DeleteAndStop` tidak mengirim apa pun. Kegagalan delete tidak
    /// membatalkan reply dan tidak menggagalkan pipeline.
    #[cfg(test)]
    pub(super) async fn execute_group_decision(
        &self,
        decision: group::Decision,
        m: &InboundMessage,
        caller: &Caller,
        roster: &GroupRoster,
    ) -> Result<Outcome, PipelineError> {
        self.execute_group_decision_gate(decision, m, caller, roster, None)
            .await
    }

    pub(super) async fn execute_group_decision_gate(
        &self,
        decision: group::Decision,
        m: &InboundMessage,
        caller: &Caller,
        roster: &GroupRoster,
        gate: Option<&'static str>,
    ) -> Result<Outcome, PipelineError> {
        let deletes = matches!(
            decision,
            group::Decision::DeleteAndStop
                | group::Decision::DeleteAndReply(_)
                | group::Decision::KickAndReply(_)
                | group::Decision::KickAndReplyFallback { .. }
        );
        let participant = m.info.source.sender.to_string();
        // Balasan "bot bukan admin" dari gate status tidak boleh spam:
        // status grup jauh lebih sering daripada notif tag, jadi satu
        // peringatan per grup per 10 menit cukup (claim set yang sama
        // dengan dedup delete).
        if matches!(decision, group::Decision::Reply(_))
            && matches!(gate, Some("antiswgc" | "antitagsw"))
        {
            let bucket = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() / 600)
                .unwrap_or(0);
            if !self.claim_group_delete(
                &caller.chat,
                gate.unwrap_or("-"),
                &format!("not-admin:{bucket}"),
            ) {
                return Ok(Outcome::GroupStopped);
            }
        }
        if deletes {
            if self.claim_group_delete(&caller.chat, &participant, m.info.id.as_str()) {
                // Status grup murni butuh meta is_group_status di stanza
                // delete; notif tagsw/pesan biasa tidak.
                let group_status = sw_group_type_of(&m.message, m.info.meta().is_group_status)
                    .is_some_and(|t| is_group_status_type(&t));
                let result = self
                    .sender
                    .delete_message(&caller.chat, m.info.id.as_str(), &participant, group_status)
                    .await;
                if result.is_err() {
                    self.release_group_delete(&caller.chat, &participant, m.info.id.as_str());
                }
                if gate == Some("antispr") {
                    match result {
                        Ok(()) => tracing::info!(
                            chat = %caller.chat,
                            sender = %participant,
                            id = %m.info.id,
                            "{}",
                            i18n::log_fill(
                                i18n_log::PIPELINE_ANTISPR_DELETED,
                                &[
                                    ("chat", caller.chat.as_str()),
                                    ("sender", participant.as_str()),
                                    ("id", m.info.id.as_str()),
                                ]
                            )
                        ),
                        Err(e) => tracing::warn!(
                            error = %e,
                            chat = %caller.chat,
                            sender = %participant,
                            id = %m.info.id,
                            "{}",
                            i18n::log_fill(
                                i18n_log::PIPELINE_ANTISPR_DELETE_FAILED,
                                &[
                                    ("chat", caller.chat.as_str()),
                                    ("id", m.info.id.as_str()),
                                    ("error", &e.to_string()),
                                ]
                            )
                        ),
                    }
                } else if let Err(e) = result {
                    tracing::warn!(
                        error = %e,
                        chat = %caller.chat,
                        sender = %participant,
                        id = %m.info.id,
                        gate = gate.unwrap_or("-"),
                        group_status,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_FORBIDDEN_DELETE_FAILED)
                    );
                }
            } else if gate == Some("antispr") {
                tracing::info!(
                    chat = %caller.chat,
                    sender = %participant,
                    id = %m.info.id,
                    reason = "duplicate",
                    "{}",
                    i18n::log_fill(
                        i18n_log::PIPELINE_ANTISPR_SKIPPED,
                        &[
                            ("chat", caller.chat.as_str()),
                            ("sender", participant.as_str()),
                            ("id", m.info.id.as_str()),
                            ("reason", "duplicate"),
                        ]
                    )
                );
            }
        }
        // Urutan delete → kick → reply. Kegagalan kick ditelan supaya pesan
        // peringatan tetap terkirim.
        //
        // `KickAndReplyFallback` (antilinkgc/antilinkall/judol/phising/custom
        // mode kick) juga harus lewat cabang ini: hapus pesan lebih dulu, lalu
        // kalau kick gagal tetap membalas teks mode-remove.
        let mut kick_failed = false;
        if matches!(
            decision,
            group::Decision::KickAndReply(_) | group::Decision::KickAndReplyFallback { .. }
        ) {
            let chat = caller.chat.clone();
            let sender = caller.sender.clone();
            if let Err(e) = self
                .sock_block(move |s| {
                    s.ubah_peserta(
                        &chat,
                        std::slice::from_ref(&sender),
                        oktz_plugin_api::AksiPeserta::Keluar,
                    )
                })
                .await
            {
                tracing::warn!(
                    error = %e,
                    chat = %caller.chat,
                    peserta = %caller.sender,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_GROUP_KICK_FAILED)
                );
                kick_failed = true;
            }
        }
        // Kick gagal: `KickAndReplyFallback` mengirim teks remove;
        // `KickAndReply` tidak punya fallback → jangan kirim apa pun.
        let text = if kick_failed {
            decision.kick_fallback()
        } else {
            decision.reply_text()
        };
        match text {
            Some(text) => {
                // Mention lewat PN dari roster — mention LID dirender klien
                // sebagai angka acak (registry.rs:1139-1145).
                let reply =
                    Reply::text(text).with_mentions(vec![roster.mention_jid(&caller.sender)]);
                let target = reply_target(m, &caller.sender);
                if let Some(rendered) = render_reply(&reply, &target)? {
                    self.deliver(&caller.chat, rendered).await?;
                }
                Ok(Outcome::Sent)
            }
            None => Ok(Outcome::GroupStopped),
        }
    }

    /// Roster untuk chat ini, dari cache atau dari jaringan.
    ///
    /// Gagal membaca metadata tidak menggagalkan pesan — plugin tanpa roster
    /// tetap jalan, hanya `Ctx::roster` kosong.
    pub(super) async fn roster_of(&self, chat: &str, is_group: bool) -> Arc<GroupRoster> {
        // `is_group` juga true untuk status/broadcast list (`parse_message_info`
        // menandai semua stanza dari `status@broadcast` sebagai grup), padahal
        // metadata grup hanya ada untuk chat `@g.us` sungguhan; query ke JID lain
        // tidak pernah dijawab server dan berakhir IQ timeout.
        if !is_group || !chat.ends_with("@g.us") {
            return Arc::new(GroupRoster::default());
        }
        if let Some(r) = self
            .plugin_src
            .rosters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_arc(chat)
        {
            return r;
        }
        let roster = match self.roster.roster(chat).await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    chat = %chat,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_ROSTER_FETCH_FAILED)
                );
                GroupRoster::default()
            }
        };
        let roster = Arc::new(roster);
        // Kosong tidak dicache: hasil gagal baca harus dicoba ulang, bukan
        // dikunci jadi "grup ini tidak punya anggota" selama TTL.
        if !roster.is_empty() {
            self.plugin_src
                .rosters
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .put_arc(chat, Arc::clone(&roster));
        }
        roster
    }

    /// Batas atas cache media terakhir — tanpa ini jumlah chat (dan jumlah
    /// `MediaData`) tumbuh tanpa batas seumur proses.
    const RECENT_MEDIA_MAX_CHATS: usize = 512;
    /// Jumlah item album per chat yang disimpan (`album_media` plugin).
    const RECENT_MEDIA_PER_CHAT: usize = 30;
    /// Batas atas `recent_media_data` (message-id → `MediaData`).
    const RECENT_MEDIA_DATA_MAX: usize = 512;
    /// Jumlah entri yang dibuang per eviksi — HashMap tanpa urutan, jadi
    /// eviksi bersifat arbitrer; cache "recent" memang boleh kehilangan item.
    const RECENT_MEDIA_EVICT_BATCH: usize = 128;
    /// Chat yang item terbarunya lebih tua dari ini dianggap basi saat prune.
    const RECENT_MEDIA_STALE_SECS: i64 = 300;

    pub(super) fn record_recent_media(&self, m: &InboundMessage) {
        let Some(data) = crate::media_fetch::MediaData::of(&m.message) else {
            return;
        };
        let chat = m.info.source.chat.to_string();
        let now_secs = m.info.timestamp.as_secs();
        let item = oktz_plugin_api::AlbumMedia {
            id: m.info.id.as_str().to_string(),
            timestamp: now_secs,
            from_me: m.info.source.is_from_me,
            media: None,
        };
        let mut guard = self
            .plugin_src
            .recent_media
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // Chat baru saat cache penuh: buang chat basi dulu (item terbaru
        // lebih tua dari 300 dtk), lalu buang arbitrer 128 sebagai backstop.
        if !guard.contains_key(&chat) && guard.len() >= Self::RECENT_MEDIA_MAX_CHATS {
            guard.retain(|_, items| {
                items.back().is_some_and(|it| {
                    now_secs.saturating_sub(it.timestamp) < Self::RECENT_MEDIA_STALE_SECS
                })
            });
            if guard.len() >= Self::RECENT_MEDIA_MAX_CHATS {
                let buang: Vec<String> = guard
                    .keys()
                    .take(Self::RECENT_MEDIA_EVICT_BATCH)
                    .cloned()
                    .collect();
                for k in buang {
                    guard.remove(&k);
                }
            }
        }
        let entry = guard.entry(chat).or_default();
        entry.push_back(item);
        while entry.len() > Self::RECENT_MEDIA_PER_CHAT {
            entry.pop_front();
        }
        drop(guard);
        let mut data_guard = self
            .plugin_src
            .recent_media_data
            .lock()
            .unwrap_or_else(|e: std::sync::PoisonError<_>| e.into_inner());
        data_guard.insert(m.info.id.as_str().to_string(), data);
        // `MediaData` tidak punya timestamp — eviksi arbitrer 128 entri,
        // kecuali entri yang baru dimasukkan.
        if data_guard.len() > Self::RECENT_MEDIA_DATA_MAX {
            let buang: Vec<String> = data_guard
                .keys()
                .filter(|k| k.as_str() != m.info.id.as_str())
                .take(Self::RECENT_MEDIA_EVICT_BATCH)
                .cloned()
                .collect();
            for k in buang {
                data_guard.remove(&k);
            }
        }
    }

    pub(super) fn group_delete_key(chat: &str, sender: &str, id: &str) -> String {
        format!("{chat}\0{sender}\0{id}")
    }

    pub(super) fn claim_group_delete(&self, chat: &str, sender: &str, id: &str) -> bool {
        let mut set = self
            .antispr_retracted
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if set.len() >= 4_096 {
            set.clear();
        }
        set.insert(Self::group_delete_key(chat, sender, id))
    }

    pub(super) fn release_group_delete(&self, chat: &str, sender: &str, id: &str) {
        let mut set = self
            .antispr_retracted
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        set.remove(&Self::group_delete_key(chat, sender, id));
    }

    pub(super) async fn handle_spr_marker(&self, job: SprMarkerJob) {
        let entry = self.ctx.group_entry(&job.chat);
        let settings = pipeline_gate::group_settings_from(&entry);
        if settings.antispr.as_deref() != Some("on") {
            return;
        }
        let log_skip = |reason: &str| {
            tracing::info!(
                chat = %job.chat,
                sender = %job.sender,
                id = %job.id,
                reason,
                "{}",
                i18n::log_fill(
                    i18n_log::PIPELINE_ANTISPR_SKIPPED,
                    &[
                        ("chat", job.chat.as_str()),
                        ("sender", job.sender.as_str()),
                        ("id", job.id.as_str()),
                        ("reason", reason),
                    ]
                )
            );
        };
        let roster = self.roster_of(&job.chat, true).await;
        if !roster.is_bot_admin {
            log_skip("bot_not_admin");
            return;
        }
        let identity = self.identity();
        if identity.is_owner_any(&job.sender, job.sender_alt.as_deref()) {
            log_skip("owner");
            return;
        }
        let bot_jids = self.bot_jids();
        if bot_jids
            .iter()
            .any(|b| b == &job.sender || job.sender_alt.as_deref() == Some(b.as_str()))
        {
            log_skip("self");
            return;
        }
        if !self.claim_group_delete(&job.chat, &job.sender, &job.id) {
            log_skip("duplicate");
            return;
        }
        tracing::info!(
            chat = %job.chat,
            sender = %job.sender,
            id = %job.id,
            reason = "skmsg_marker",
            "{}",
            i18n::log_fill(
                i18n_log::PIPELINE_ANTISPR_DETECTED,
                &[
                    ("chat", job.chat.as_str()),
                    ("sender", job.sender.as_str()),
                    ("id", job.id.as_str()),
                    ("reason", "skmsg_marker"),
                ]
            )
        );
        match self
            .sender
            .delete_message(&job.chat, &job.id, &job.sender, false)
            .await
        {
            Ok(()) => tracing::info!(
                chat = %job.chat,
                sender = %job.sender,
                id = %job.id,
                "{}",
                i18n::log_fill(
                    i18n_log::PIPELINE_ANTISPR_DELETED,
                    &[
                        ("chat", job.chat.as_str()),
                        ("sender", job.sender.as_str()),
                        ("id", job.id.as_str()),
                    ]
                )
            ),
            Err(e) => {
                self.release_group_delete(&job.chat, &job.sender, &job.id);
                tracing::warn!(
                    error = %e,
                    chat = %job.chat,
                    sender = %job.sender,
                    id = %job.id,
                    "{}",
                    i18n::log_fill(
                        i18n_log::PIPELINE_ANTISPR_DELETE_FAILED,
                        &[
                            ("chat", job.chat.as_str()),
                            ("id", job.id.as_str()),
                            ("error", &e.to_string()),
                        ]
                    )
                )
            }
        }
    }

    /// Drain antrean update peserta grup → [`Pipeline::tangani_update_grup`].
    ///
    /// Pisah dari [`Pipeline::run`] karena bentuk datanya beda; dua-duanya
    /// berbagi satu `Subscription` supaya reconnect tidak meninggalkan
    /// langganan yatim.
    pub async fn run_grup(self: Arc<Self>, rx: GrupRx) {
        while let Ok(u) = rx.recv().await {
            if let Err(e) = self.tangani_update_grup(&u).await {
                tracing::warn!(
                    error = %e,
                    grup = %u.id,
                    aksi = ?u.aksi,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_GROUP_UPDATE_FAILED)
                );
            }
        }
        tracing::debug!("antrean update grup ditutup");
    }

    /// Bot sendiri ada di daftar peserta yang baru masuk?
    ///
    /// Kandidat dicocokkan lewat nomor polos, substring `bot_id`, atau
    /// substring kandidat supaya JID dengan suffix device tetap terdeteksi.
    pub(super) fn bot_baru_ditambahkan(&self, u: &UpdateGrup) -> bool {
        u.aksi == AksiGrup::Add
            && u.peserta.iter().any(|p| {
                let kandidat = p.nomor.as_deref().unwrap_or(&p.jid);
                let nomor = grup_event::nomor_jid(kandidat);
                nomor == self.bot_id
                    || self.bot_id.contains(&nomor)
                    || kandidat.contains(&self.bot_id)
            })
    }

    /// `true` berarti bot ditambahkan orang asing dan sudah dijadwalkan keluar.
    /// Badge newsletter tidak ikut — jalur context itu belum ada.
    pub(super) async fn anticulik_menolak(&self, u: &UpdateGrup) -> Result<bool, PipelineError> {
        let grup = self.ctx.group_entry(&u.id);
        let setting = self.ctx.settings_entry();
        let status = grup
            .get("anticulik")
            .and_then(Value::as_str)
            .or_else(|| setting.get("anticulik").and_then(Value::as_str))
            .unwrap_or("off");
        if status != "on" {
            return Ok(false);
        }

        let pelaku = u.pelaku.clone().unwrap_or_default();
        // Pelaku bisa berupa LID; owner yang mengundang tidak boleh dianggap
        // orang asing.
        if !pelaku.is_empty()
            && (self.identity().is_owner(&pelaku) || grup_event::nomor_jid(&pelaku) == self.bot_id)
        {
            return Ok(false);
        }

        let sebut = if pelaku.is_empty() {
            "seseorang".to_string()
        } else {
            format!("@{}", grup_event::nomor_jid(&pelaku))
        };
        let teks = format!(
            "🛡️ *Anti Culik*\n\nMinimal izin dulu ya bang, jangan asal culik 🗿\n\n\
             > Bot ditambah oleh {sebut} tanpa izin\n\
             > Bot akan keluar dari grup ini\n\n\
             _Hubungi owner untuk menambahkan bot dengan cara yang benar_"
        );
        self.kirim_teks(
            &u.id,
            &teks,
            (!pelaku.is_empty()).then_some(pelaku.as_str()),
        )
        .await?;
        // Beri jeda 2 detik supaya pesan sempat terkirim sebelum keluar.
        self.tidur(2000).await;
        let id = u.id.clone();
        self.sock_block(move |s| s.keluar_grup(&id))
            .await
            .map_err(|e| {
                PipelineError::Other(i18n::log_fill(
                    i18n_log::PIPELINE_LEAVE_GROUP_ANTICULIK_FAILED,
                    &[("jid", &u.id), ("error", &e.to_string())],
                ))
            })?;
        tracing::warn!(
            grup = %u.id,
            pelaku = %pelaku,
            "{}",
            i18n::log_text(i18n_log::PIPELINE_ANTICULIK_LEAVE)
        );
        Ok(true)
    }

    /// Grup di luar daftar sewa ditinggalkan.
    ///
    /// `Some(teks)` = kirim teks itu lalu keluar; `None` = boleh tinggal.
    pub(super) fn sewa_penolakan(&self, u: &UpdateGrup) -> Option<String> {
        let setting = self.ctx.settings_entry();
        let sewa = setting.get("sewa")?;
        if sewa.get("enabled").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        let grup = sewa.get("groups").and_then(|g| g.get(&u.id));
        let terdaftar = grup
            .map(|g| {
                g.get("isLifetime").and_then(Value::as_bool) == Some(true)
                    || g.get("expiredAt")
                        .and_then(Value::as_i64)
                        .map(|t| t > now_ms())
                        .unwrap_or(false)
            })
            .unwrap_or(false);
        if terdaftar {
            return None;
        }
        // Kontak fallback: developer dari config, atau "owner" bila kosong.
        let kontak = {
            let dev = self.plugin_src.config.bot.developer.trim();
            if dev.is_empty() {
                "owner".to_string()
            } else {
                dev.to_string()
            }
        };
        let lang = self.ctx.lang_for(&u.id);
        Some(teks_sewa_ditolak(&lang, &kontak))
    }

    /// Salam saat bot baru dimasukkan ke grup.
    pub(super) async fn salam_bot_bergabung(&self, u: &UpdateGrup) -> Result<(), PipelineError> {
        let lang = self.ctx.lang_for(&u.id);
        let pelaku = u.pelaku.clone().unwrap_or_default();
        let sebut = if pelaku.is_empty() {
            i18n::text(&lang, i18n_pipeline::BOT_JOINED_SOMEONE).to_string()
        } else {
            format!("@{}", grup_event::nomor_jid(&pelaku))
        };
        let id = u.id.clone();
        let meta = self.sock_block(move |s| s.metadata_grup(&id)).await;
        let nama_grup = meta
            .ok()
            .and_then(|m| m.get("subject").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| {
                i18n::text(&lang, i18n_pipeline::BOT_JOINED_FALLBACK_GROUP).to_string()
            });
        let prefix = self
            .parse_opts
            .prefixes
            .first()
            .cloned()
            .unwrap_or_else(|| ".".to_string());
        let dev = {
            let d = self.plugin_src.config.bot.developer.trim();
            if d.is_empty() {
                "Lucky Archz".to_string()
            } else {
                d.to_string()
            }
        };
        let nama_bot = {
            let n = self.plugin_src.config.bot.name.trim();
            if n.is_empty() {
                "Bot".to_string()
            } else {
                n.to_string()
            }
        };
        let teks = teks_bot_bergabung(&lang, &nama_bot, &nama_grup, &sebut, &dev, &prefix);
        self.kirim_teks(
            &u.id,
            &teks,
            (!pelaku.is_empty()).then_some(pelaku.as_str()),
        )
        .await?;
        tracing::info!(
            grup = %u.id,
            nama = %nama_grup,
            "{}",
            i18n::log_text(i18n_log::PIPELINE_GROUP_JOINED)
        );
        Ok(())
    }

    /// Proses event update peserta grup: grup tanpa catatan diberi default,
    /// gerbang `welcome`/`goodbye` per grup, terjemahan LID → JID lewat
    /// metadata, lalu kirim pesan teks (tipe 1) dengan mention peserta.
    ///
    /// `welcomeType`/`goodbyeType` 2..8 ditangani sebagian di jalur ini;
    /// banner `promote`/`demote` dilewati dengan `warn`.
    pub(super) async fn tangani_update_grup(&self, u: &UpdateGrup) -> Result<(), PipelineError> {
        // Roster grup baru saja berubah — buang cache supaya cek isBotAdmin
        // berikutnya baca ulang dari jaringan.
        self.plugin_src
            .rosters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .invalidate(&u.id);
        match u.aksi {
            AksiGrup::Promote | AksiGrup::Demote => {
                tracing::warn!(
                    grup = %u.id,
                    aksi = ?u.aksi,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_BANNER_SKIPPED)
                );
                return Ok(());
            }
            AksiGrup::Add | AksiGrup::Remove => {}
            AksiGrup::Modify | AksiGrup::Lain => return Ok(()),
        }

        // Event yang sama memicu jalur bot-bergabung (anticulik, sewa, salam)
        // dan jalur welcome/goodbye; keduanya berjalan tanpa early-return
        // setelah jalur bot.
        if self.bot_baru_ditambahkan(u) {
            self.anticulik_menolak(u).await?;
            if let Some(teks) = self.sewa_penolakan(u) {
                self.kirim_teks(&u.id, &teks, None).await?;
                self.tidur(2000).await;
                let id = u.id.clone();
                self.sock_block(move |s| s.keluar_grup(&id))
                    .await
                    .map_err(|e| {
                        PipelineError::Other(i18n::log_fill(
                            i18n_log::PIPELINE_LEAVE_GROUP_SEWA_FAILED,
                            &[("jid", &u.id), ("error", &e.to_string())],
                        ))
                    })?;
                tracing::warn!(
                    grup = %u.id,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_SEWA_LEAVE)
                );
            } else {
                self.salam_bot_bergabung(u).await?;
            }
        }

        if self.ctx.group_entry(&u.id).is_null() {
            self.ctx
                .apply(
                    &[Mutation::SetGroup {
                        jid: u.id.clone(),
                        data: grup_event::default_grup(),
                    }],
                    now_ms(),
                )
                .map_err(|e| {
                    PipelineError::Other(i18n::log_fill(
                        i18n_log::PIPELINE_WRITE_GROUP_DEFAULT_FAILED,
                        &[("error", &e.to_string())],
                    ))
                })?;
        }
        let grup = self.ctx.group_entry(&u.id);
        let masuk = u.aksi == AksiGrup::Add;
        let boleh = if masuk {
            grup_event::boleh_welcome(&grup)
        } else {
            grup_event::boleh_goodbye(&grup)
        };
        if !boleh {
            return Ok(());
        }
        let setting = self.ctx.settings_entry();
        let tipe = if masuk {
            grup_event::tipe_welcome(&setting)
        } else {
            grup_event::tipe_goodbye(&setting)
        };
        if !(1..=8).contains(&tipe) {
            tracing::warn!(
                grup = %u.id,
                tipe,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_SALAM_TYPE_UNKNOWN)
            );
        }

        // Metadata gagal tidak menggagalkan sapaan; lanjut dengan info apa
        // adanya supaya satu kegagalan jaringan tidak membatalkan
        // welcome/goodbye seluruh grup.
        let id = u.id.clone();
        let meta = match self.sock_block(move |s| s.metadata_grup(&id)).await {
            Ok(meta) => meta,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    grup = %u.id,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_GROUP_META_FAILED)
                );
                Value::Null
            }
        };
        let peserta_meta = meta.get("participants").cloned().unwrap_or(Value::Null);
        let jumlah = peserta_meta.as_array().map(Vec::len).unwrap_or(0);
        let nama_grup = meta
            .get("subject")
            .and_then(Value::as_str)
            .unwrap_or("Grup")
            .to_string();
        let deskripsi = meta
            .get("desc")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let owner = meta
            .get("owner")
            .and_then(Value::as_str)
            .map(grup_event::nomor_jid)
            .unwrap_or_default();
        let waktu = grup_event::waktu_lokal();
        let prefix = self
            .parse_opts
            .prefixes
            .first()
            .cloned()
            .unwrap_or_else(|| ".".to_string());
        let bot_nama = self.plugin_src.config.bot.name.clone();
        let custom = if masuk {
            grup.get("welcomeMsg")
        } else {
            grup.get("goodbyeMsg")
        }
        .and_then(Value::as_str)
        .map(str::to_string);
        // Jam dinding sebagai seed supaya pilihan tips berganti tiap pesan
        // tanpa crate rng.
        let acak = now_ms() as u64;
        let lang = self.ctx.lang_for(&u.id);

        for p in &u.peserta {
            let jid = grup_event::jid_peserta(p, &peserta_meta);
            let nomor = grup_event::nomor_jid(&jid);
            let k = KonteksPesan {
                nomor: &nomor,
                nama_grup: &nama_grup,
                deskripsi: deskripsi.as_deref(),
                jumlah_member: jumlah,
                owner_grup: &owner,
                prefix: &prefix,
                bot_nama: &bot_nama,
                tanggal: &waktu.tanggal,
                jam: &waktu.jam,
                hari: &waktu.hari,
            };
            let teks = if masuk {
                pesan_grup::welcome_lang(&lang, custom.as_deref(), &k, acak)
            } else {
                pesan_grup::goodbye_lang(&lang, custom.as_deref(), &k, acak)
            };
            let target = ReplyTarget {
                quote: None,
                sender: jid.clone(),
                ..Default::default()
            };

            // Foto profil peserta: PP dulu; kalau kosong/gagal kirim, pakai
            // asset lokal `pp-kosong` supaya sapaan tetap bergambar. Hanya
            // tipe bergambar yang perlu PP; tipe teks tidak memanggil jaringan
            // sama sekali.
            let sumber_pp: Vec<MediaSource> = if tipe == 2 || tipe == 7 {
                let id = jid.clone();
                let pp_url = self
                    .sock_block(move |s| s.foto_profil(&id, "image"))
                    .await
                    .ok()
                    .flatten()
                    .filter(|url| !url.is_empty())
                    .map(|url| MediaSource::Url {
                        url,
                        mimetype: Some("image/jpeg".to_string()),
                    });
                // Path literal dipakai kalau `config.assets` tak memuat
                // kuncinya. Keberadaan berkas TIDAK dicek di sini: loader
                // berkas pipeline (atau `Berkas` virtual) yang memutuskan;
                // kalau hilang, `send_media` gagal dan loop mencoba kandidat
                // berikut → teks.
                let pp_kosong_jalur = self
                    .plugin_src
                    .config
                    .assets
                    .get("pp-kosong")
                    .unwrap_or("./assets/image/pp-kosong.jpeg");
                // Kandidat gambar: PP peserta dulu, lalu pp-kosong.
                [pp_url, Some(MediaSource::path(pp_kosong_jalur))]
                    .into_iter()
                    .flatten()
                    .collect()
            } else {
                Vec::new()
            };

            // Tipe 2 = gambar + caption.
            if tipe == 2 {
                let kunci = if masuk {
                    i18n_pipeline::WELCOME_CARD_CAPTION
                } else {
                    i18n_pipeline::GOODBYE_CARD_CAPTION
                };
                let caption = i18n::fill(&i18n::text(&lang, kunci), &[("user", &nomor)]);
                let mut terkirim = false;
                for sumber in sumber_pp.clone() {
                    let pending = PendingMedia {
                        kind: MediaKind::Image,
                        source: sumber,
                        caption: caption.clone(),
                        mentions: vec![jid.clone()],
                        quote: None,
                        gif_playback: false,
                        ptt: false,
                        file_name: None,
                        jpeg_thumbnail: None,
                        file_length: None,
                        preview: None,
                        sticker: None,
                        sticker_pack: None,
                        width: None,
                        height: None,
                        duration_seconds: None,
                    };
                    match self.sender.send_media(&u.id, pending).await {
                        Ok(()) => {
                            terkirim = true;
                            break;
                        }
                        Err(e) => tracing::warn!(
                            error = %e,
                            grup = %u.id,
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_WELCOME_CARD_RETRY)
                        ),
                    }
                }
                if terkirim {
                    continue;
                }
            }

            // Tipe 7 = kartu interaktif + foto PP: body = teks sapaan penuh,
            // header foto, quick_reply, quote palsu dari peserta, badge
            // saluran (score 9 + forwardedNewsletterMessageInfo).
            if tipe == 7 {
                let (kutipan, tombol_teks, tombol_id) = if masuk {
                    (
                        i18n::text(&lang, i18n_pipeline::WELCOME_CARD_QUOTE).to_string(),
                        i18n::text(&lang, i18n_pipeline::WELCOME_CARD_BUTTON).to_string(),
                        "hi",
                    )
                } else {
                    (
                        i18n::text(&lang, i18n_pipeline::GOODBYE_CARD_QUOTE).to_string(),
                        i18n::text(&lang, i18n_pipeline::GOODBYE_CARD_BUTTON).to_string(),
                        "bye",
                    )
                };
                let mut kartu = oktz_plugin_api::kartu::Kartu::baru(teks.clone())
                    .footer(bot_nama.clone())
                    .header(
                        oktz_plugin_api::kartu::KartuHeader::baru()
                            .judul("")
                            .subjudul(""),
                    )
                    .tombol(oktz_plugin_api::kartu::Tombol::balas_cepat(
                        tombol_teks,
                        tombol_id,
                    ))
                    .mention(jid.clone())
                    .forwarded()
                    .forwarding_score(9)
                    .participant(jid.clone())
                    .quote_teks(kutipan)
                    .saluran(
                        self.plugin_src.config.saluran.id.clone(),
                        self.plugin_src.config.saluran.name.clone(),
                        127,
                    );
                kartu.fallback_teks = Some(teks.clone());
                let mut terkirim = false;
                for sumber in sumber_pp.clone() {
                    let header = Some(PendingMedia {
                        kind: MediaKind::Image,
                        source: sumber,
                        caption: String::new(),
                        mentions: Vec::new(),
                        quote: None,
                        gif_playback: false,
                        ptt: false,
                        file_name: None,
                        jpeg_thumbnail: None,
                        file_length: None,
                        preview: None,
                        sticker: None,
                        sticker_pack: None,
                        width: None,
                        height: None,
                        duration_seconds: None,
                    });
                    match self
                        .sender
                        .send_card(&u.id, kartu.clone(), header, None, Vec::new())
                        .await
                    {
                        Ok(()) => {
                            terkirim = true;
                            break;
                        }
                        Err(e) => tracing::warn!(
                            error = %e,
                            grup = %u.id,
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_WELCOME_HEADER_RETRY)
                        ),
                    }
                }
                // Upload PP gagal → kartu tanpa media tetap dikirim. Kartu
                // yang gagal total → senyap, cukup dicatat di log.
                if !terkirim
                    && let Err(e) = self
                        .sender
                        .send_card(&u.id, kartu, None, None, Vec::new())
                        .await
                {
                    tracing::warn!(
                        error = %e,
                        grup = %u.id,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_WELCOME_CARD_FAILED)
                    );
                    continue;
                }
                continue;
            }

            let rendered = render_reply(&Reply::text(teks), &target)?;
            if let Some(r) = rendered
                && let Err(e) = self.sender.send(&u.id, r.message, r.extra_nodes).await
            {
                // Satu peserta gagal kirim tidak boleh membatalkan sapaan
                // peserta lain di event yang sama.
                tracing::warn!(
                    error = %e,
                    grup = %u.id,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_SALAM_TEXT_FAILED)
                );
            }
        }
        Ok(())
    }
}

pub(super) fn teks_antispam_warn(lang: &str, level: u32, nomor: &str) -> String {
    let level = level.to_string();
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::ANTISPAM_WARN),
        &[("level", &level), ("user", nomor)],
    )
}

pub(super) fn teks_antispam_max_warn(lang: &str, nomor: &str) -> String {
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::ANTISPAM_MAX_WARN),
        &[("user", nomor)],
    )
}

pub(super) fn teks_antispam_kick(lang: &str, nomor: &str) -> String {
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::ANTISPAM_KICK),
        &[("user", nomor)],
    )
}

pub(super) fn teks_antispam_not_admin(lang: &str, nomor: &str) -> String {
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::ANTISPAM_NOT_ADMIN),
        &[("user", nomor)],
    )
}

pub(super) fn teks_levelup(
    lang: &str,
    nomor: &str,
    level: i64,
    rank: &str,
    prefix: &str,
) -> String {
    let level = level.to_string();
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::LEVELUP),
        &[
            ("user", nomor),
            ("level", &level),
            ("rank", rank),
            ("prefix", prefix),
        ],
    )
}

pub(super) fn teks_sewa_ditolak(lang: &str, kontak: &str) -> String {
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::SEWA_DENIED),
        &[("contact", kontak)],
    )
}

pub(super) fn teks_bot_bergabung(
    lang: &str,
    bot: &str,
    grup: &str,
    pengundang: &str,
    developer: &str,
    prefix: &str,
) -> String {
    i18n::fill(
        &i18n::text(lang, i18n_pipeline::BOT_JOINED),
        &[
            ("bot", bot),
            ("group", grup),
            ("invited_by", pengundang),
            ("developer", developer),
            ("prefix", prefix),
        ],
    )
}
