//! Event loop dan lifecycle pipeline.

use super::*;

pub(super) struct AbortOnDrop(Option<tokio::task::JoinHandle<()>>);

impl AbortOnDrop {
    pub(super) fn new(handle: tokio::task::JoinHandle<()>) -> Self {
        Self(Some(handle))
    }

    pub(super) fn is_finished(&self) -> bool {
        self.0.as_ref().is_some_and(|h| h.is_finished())
    }

    pub(super) async fn wait(mut self) {
        if let Some(handle) = self.0.take() {
            struct AbortOnCancel(tokio::task::AbortHandle);
            impl Drop for AbortOnCancel {
                fn drop(&mut self) {
                    self.0.abort();
                }
            }
            let _guard = AbortOnCancel(handle.abort_handle());
            let _ = handle.await;
        }
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

struct ActiveChild {
    counter: Arc<std::sync::atomic::AtomicUsize>,
    notify: Arc<tokio::sync::Notify>,
}

impl ActiveChild {
    fn new(counter: Arc<std::sync::atomic::AtomicUsize>, notify: Arc<tokio::sync::Notify>) -> Self {
        counter.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Self { counter, notify }
    }
}

impl Drop for ActiveChild {
    fn drop(&mut self) {
        self.counter
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        self.notify.notify_waiters();
    }
}

impl Pipeline {
    /// Kapasitas antrean inbound. Fixed, bukan tak berbatas: `handle_event`
    /// sinkron dan dipanggil INLINE di bus event (wacore-0.7.0
    /// `src/types/events.rs:609-621`), jadi satu-satunya operasi yang aman di
    /// sana adalah `try_send` — `send().await` akan menahan seluruh dispatch
    /// event bot, dan `send_blocking` bisa deadlock kalau handler-nya jalan di
    /// thread tokio worker. Channel tak berbatas (pola `ChannelEventHandler`,
    /// `events.rs:362-370`) bebas deadlock tapi membiarkan memory tumbuh tanpa
    /// batas saat bot tidak mampu mengikuti, jadi dipakai capacity tetap.
    const INGEST_CAPACITY: usize = 256;

    /// Drain antrean: satu pesan → satu [`Pipeline::process`].
    ///
    /// Dipisah dari [`Pipeline::attach`] supaya loop ini bisa diuji dengan
    /// channel buatan sendiri — `attach` sendiri butuh `Arc<Client>` sungguhan.
    ///
    /// Berhenti hanya kalau semua `tx` di-drop, yaitu saat `Pipeline` beserta
    /// task ini dijatuhkan.
    pub async fn run(self: Arc<Self>, rx: IngestRx) {
        use std::collections::HashMap;
        use std::sync::Arc as StdArc;
        // Batas pesan in-flight. Pemrosesan didominasi I/O (kirim WA, HTTP
        // plugin, unduh media), bukan CPU, jadi 4× vCPU dengan lantai 8 dan
        // plafon 32 — 1 vCPU tetap 8, cukup paralel tanpa thrash.
        let sem = StdArc::new(tokio::sync::Semaphore::new(paralel_maks()));
        let pending = StdArc::new(tokio::sync::Semaphore::new(Self::INGEST_CAPACITY));
        let mut tails: HashMap<String, AbortOnDrop> = HashMap::new();
        let mut sejak_prune = 0usize;
        while let Ok(m) = rx.recv().await {
            let sender_raw = m.info.source.sender.to_string();
            let user_key = normalize_user_key(&sender_raw)
                .unwrap_or_else(|| format!("raw:{}:{sender_raw}", m.info.source.chat));
            let prev = tails.remove(&user_key);
            sejak_prune += 1;
            if sejak_prune >= 64 {
                sejak_prune = 0;
                tails.retain(|_, h| !h.is_finished());
                if tails.capacity() > 4 * tails.len().max(64) {
                    tails.shrink_to_fit();
                }
            }
            // Slot pending membatasi task yang menunggu antrean tanpa memakan
            // permit proses — kalau tidak, antrean satu user lambat menyedot
            // semua permit dan user/grup lain ikut mandek.
            let Ok(slot) = pending.clone().acquire_owned().await else {
                break;
            };
            let this = self.clone();
            let sem = sem.clone();
            let active = ActiveChild::new(
                Arc::clone(&self.active_children),
                Arc::clone(&self.children_notify),
            );
            let h = AbortOnDrop::new(tokio::spawn(async move {
                let _active = active;
                let _slot = slot;
                if let Some(p) = prev {
                    p.wait().await;
                }
                let Ok(_permit) = sem.acquire_owned().await else {
                    return;
                };
                match this.process(&m, now_ms()).await {
                    Ok(o) => {
                        tracing::debug!(id = %crate::observability::redaksi_log(&m.info.id), chat = %crate::observability::redaksi_log(&m.info.source.chat.to_string()), sender = %crate::observability::redaksi_log(&m.info.source.sender.to_string()), outcome = ?o, "pesan inbound diproses")
                    }
                    Err(e) => {
                        tracing::error!(
                            error = %e,
                            id = %crate::observability::redaksi_log(&m.info.id),
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_MSG_FAILED)
                        );
                        this.kirim_pesan_error(&m, &e).await;
                    }
                }
            }));
            tails.insert(user_key, h);
        }
        for (_, h) in tails {
            h.wait().await;
        }
        tracing::debug!("antrean pesan ditutup; loop pipeline berhenti");
    }

    pub(super) async fn wait_children_idle(&self) {
        loop {
            let notified = self.children_notify.notified();
            if self
                .active_children
                .load(std::sync::atomic::Ordering::Acquire)
                == 0
            {
                return;
            }
            notified.await;
        }
    }

    /// Lepas semua yang mengikat pipeline ke klien event dan hentikan worker.
    ///
    /// Tanpa ini `PipelineWiring::hentikan` hanya membuang `Arc<Pipeline>` dari
    /// `live`; worker masih memegang `Arc<Pipeline>` → `Subscription` +
    /// `ClientSender` (yang memegang `Arc<Client>`) tidak pernah di-drop.
    pub async fn shutdown(&self) {
        let sub = self
            .subscription
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        drop(sub);
        let lease = self
            .enc_decrypt_failed_lease
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        drop(lease);
        let tasks = {
            let mut slot = self.worker_tasks.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *slot)
        };
        for t in &tasks {
            t.abort();
        }
        for t in tasks {
            let _ = t.await;
        }
        self.wait_children_idle().await;
        // Flush sisa EXP tertunda sebelum membersihkan cache memori.
        self.flush_exp(now_ms()).await;
        // Lepas seluruh cache RAM per-koneksi (penting terutama saat jadibot berhenti).
        self.plugin_src
            .rosters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        {
            let mut m = self
                .plugin_src
                .recent_media
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            m.clear();
            m.shrink_to_fit();
        }
        {
            let mut m = self
                .plugin_src
                .recent_media_data
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            m.clear();
            m.shrink_to_fit();
        }
        {
            let mut m = self
                .plugin_src
                .lid_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *m = None;
        }
        {
            let mut m = self.wrapped.lock().unwrap_or_else(|e| e.into_inner());
            m.map.clear();
            m.map.shrink_to_fit();
        }
        {
            self.dedup.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        self.send_throttle.clear();
        self.gates.clear();
        self.ban.clear_seen();
        {
            let timers = self.sender.chat_timers();
            let mut t = timers.lock().unwrap_or_else(|e| e.into_inner());
            t.clear();
            t.shrink_to_fit();
        }
        {
            let mut s = self
                .plugin_src
                .sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            s.clear();
            s.shrink_to_fit();
        }
        self.ctx.clear_caches();
        {
            self.spam.lock().unwrap_or_else(|e| e.into_inner()).clear();
            self.auto_work_limiter
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            let mut aw = self.auto_work.lock().unwrap_or_else(|e| e.into_inner());
            aw.decisions.clear();
            aw.decisions.shrink_to_fit();
        }
        {
            let mut set = self
                .antispr_retracted
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            set.clear();
            set.shrink_to_fit();
        }
        {
            let mut g = self.exp_pending.lock().unwrap_or_else(|e| e.into_inner());
            if g.is_empty() {
                g.shrink_to_fit();
            }
            let mut g = self
                .energi_pending
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if g.is_empty() {
                g.shrink_to_fit();
            }
        }
    }

    /// Daftarkan handler ke bus event dan mulai task async pemroses.
    ///
    /// Aman dipanggil lebih dari sekali: `Event::Connected` dikirim ulang per
    /// generasi koneksi (`whatsapp-rust/src/client/lifecycle.rs:230`),
    /// jadi reconnect menjalankan `on_ready` lagi. `Subscription` lama di-drop
    /// (`wacore/src/types/events.rs:538-544`) → handler lama unsubscribe
    /// → `tx`-nya hilang → task lama keluar dari [`Pipeline::run`]. Kalau tidak,
    /// dua loop hidup dan satu pesan dibalas dua kali.
    pub fn attach(self: &Arc<Self>, client: &Arc<Client>) {
        // Registry pengirim ghwatch: dispatch memilih bot yang join tujuan.
        self.daftar_pengirim_ghwatch();
        let (tx, rx) = whatsapp_rust::async_channel::bounded(Self::INGEST_CAPACITY);
        let (grup_tx, grup_rx) = whatsapp_rust::async_channel::bounded(Self::INGEST_CAPACITY);
        let (spr_tx, spr_rx) = whatsapp_rust::async_channel::bounded(Self::INGEST_CAPACITY);
        let handler = Arc::new(PipelineHandler {
            tx,
            grup: grup_tx,
            spr: spr_tx,
            ban: Arc::clone(&self.ban),
            call_hub: Some(crate::radiocall::hub_untuk(client)),
        });
        let sub = client.subscribe(
            EventInterest::of(&[
                EventKind::Messages,
                EventKind::GroupUpdate,
                EventKind::TemporaryBan,
                EventKind::ReachoutTimelockUpdate,
                EventKind::EncDecryptFailed,
                EventKind::IncomingCall,
            ]),
            handler,
        );
        {
            let mut lease = self
                .enc_decrypt_failed_lease
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *lease = Some(client.acquire_enc_decrypt_failed_forwarding());
        }
        let mut slot = self.subscription.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(sub);
        drop(slot);
        let old_tasks = {
            let mut tasks = self.worker_tasks.lock().unwrap_or_else(|e| e.into_inner());
            let old = std::mem::take(&mut *tasks);
            for t in &old {
                t.abort();
            }
            old
        };
        let this = Arc::clone(self);
        let coordinator = tokio::spawn(async move {
            for t in old_tasks {
                let _ = t.await;
            }
            this.wait_children_idle().await;
            let mut tasks = this.worker_tasks.lock().unwrap_or_else(|e| e.into_inner());
            tasks.push(tokio::spawn(Arc::clone(&this).run(rx)));
            tasks.push(tokio::spawn(Arc::clone(&this).run_grup(grup_rx)));
            tasks.push(tokio::spawn(Arc::clone(&this).run_spr_markers(spr_rx)));
            tasks.push(tokio::spawn(
                Arc::clone(&this).run_exp_flush(Self::SELF_FLUSH_IDLE_TICKS),
            ));
            tasks.push(tokio::spawn(Arc::clone(&this).run_housekeeping()));
            // Semua pipeline spawn monitor; lock proses-wide di dalamnya
            // memastikan tepat satu poller logis per siklus.
            tasks.push(tokio::spawn(Arc::clone(&this).run_github_monitor()));
        });
        self.worker_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(coordinator);
    }

    /// Task ringan periodik: lepas cache yang TTL-nya habis walau tidak ada
    /// pesan/grup baru (roster) supaya RSS idle turun kembali.
    pub(super) async fn run_housekeeping(self: Arc<Self>) {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            self.plugin_src
                .rosters
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .sweep_expired();
            let ctx = self.ctx.clone();
            let _ = tokio::task::spawn_blocking(move || ctx.shrink_memory()).await;
        }
    }

    pub(super) async fn run_spr_markers(self: Arc<Self>, rx: SprRx) {
        while let Ok(job) = rx.recv().await {
            self.handle_spr_marker(job).await;
        }
    }
}

/// Sisi terima antrean inbound. Alias supaya tanda tangan `run`/`attach`
/// tidak menulis ulang path crate.
pub type IngestRx = whatsapp_rust::async_channel::Receiver<InboundMessage>;
pub(super) type IngestTx = whatsapp_rust::async_channel::Sender<InboundMessage>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SprMarkerJob {
    pub chat: String,
    pub sender: String,
    pub sender_alt: Option<String>,
    pub id: String,
}

pub type SprRx = whatsapp_rust::async_channel::Receiver<SprMarkerJob>;
pub(super) type SprTx = whatsapp_rust::async_channel::Sender<SprMarkerJob>;

/// Sisi terima antrean update peserta grup.
pub type GrupRx = whatsapp_rust::async_channel::Receiver<UpdateGrup>;
pub(super) type GrupTx = whatsapp_rust::async_channel::Sender<UpdateGrup>;

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Batas pesan diproses bersamaan. Didominasi I/O, jadi 4× vCPU dengan lantai 8
/// dan plafon 32; satu vCPU tetap dapat 8 supaya tidak thrash.
pub(super) fn paralel_maks() -> usize {
    let n = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    n.saturating_mul(4).clamp(8, 32)
}

/// Menerima event dan mengantre ke task pemrosesan.
///
/// Satu-satunya pekerjaan di sini adalah `try_send`. Dipanggil inline di
/// thread mana pun yang sedang memproses stanza, jadi tidak boleh-blocking,
/// tidak boleh async, dan tidak boleh panik.
pub(super) struct PipelineHandler {
    pub(super) tx: IngestTx,
    pub(super) grup: GrupTx,
    pub(super) spr: SprTx,
    pub(super) ban: Arc<crate::ban::BanState>,
    pub(super) call_hub: Option<Arc<crate::radiocall::CallHub>>,
}

impl EventHandler for PipelineHandler {
    fn handle_event(&self, event: Arc<Event>) {
        match &*event {
            Event::TemporaryBan(ban) => {
                tracing::warn!(
                    code = %ban.code,
                    detik = ban.expire.as_secs(),
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_WA_LIMITED)
                );
                self.ban
                    .on_temporary_ban(ban.expire, std::time::Instant::now());
                return;
            }
            Event::ReachoutTimelockUpdate(update) => {
                tracing::info!(
                    aktif = ?update.state.is_active,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_REACHOUT_CHANGED)
                );
                self.ban.on_reachout(update.state.is_active);
                return;
            }
            Event::IncomingCall(incoming) => {
                if let Some(hub) = &self.call_hub {
                    hub.spawn_incoming((**incoming).clone());
                }
                return;
            }
            Event::EncDecryptFailed(failed) => {
                let chat = failed.info.source.chat.to_string();
                if failed.info.source.is_group
                    && !failed.info.source.is_from_me
                    && chat.ends_with("@g.us")
                {
                    let enc_type = failed.enc_type.as_deref().unwrap_or("-");
                    let reason = format!("{:?}", failed.reason);
                    tracing::info!(
                        chat = %chat,
                        sender = %failed.info.source.sender,
                        id = %failed.info.id,
                        enc_index = failed.enc_index,
                        enc_type,
                        reason = %reason,
                        "{}",
                        i18n::log_fill(
                            i18n_log::PIPELINE_GROUP_DECRYPT_FAILED,
                            &[
                                ("chat", chat.as_str()),
                                ("sender", failed.info.source.sender.to_string().as_str()),
                                ("id", failed.info.id.as_str()),
                                ("reason", reason.as_str()),
                                ("enc_type", enc_type),
                            ]
                        )
                    );
                    let failure_is_spr_marker = enc_type == "skmsg"
                        && (matches!(
                            failed.reason,
                            whatsapp_rust::wacore::types::events::EncDecryptFailureReason::MalformedNode
                        ) || (matches!(
                            failed.reason,
                            whatsapp_rust::wacore::types::events::EncDecryptFailureReason::NoSenderKey
                        ) && failed.decrypt_fail_hide));
                    if failure_is_spr_marker {
                        let sender = failed.info.source.sender.to_string();
                        let id = failed.info.id.as_str().to_string();
                        let job = SprMarkerJob {
                            chat: chat.clone(),
                            sender: sender.clone(),
                            sender_alt: failed
                                .info
                                .source
                                .sender_alt
                                .as_ref()
                                .map(|j| j.to_string()),
                            id: id.clone(),
                        };
                        if self.spr.try_send(job).is_err() {
                            tracing::warn!(
                                chat = %chat,
                                sender = %sender,
                                id = %id,
                                reason = "queue_full",
                                "{}",
                                i18n::log_fill(
                                    i18n_log::PIPELINE_ANTISPR_SKIPPED,
                                    &[
                                        ("chat", chat.as_str()),
                                        ("sender", sender.as_str()),
                                        ("id", id.as_str()),
                                        ("reason", "queue_full"),
                                    ]
                                )
                            );
                        }
                    }
                }
                return;
            }
            _ => {}
        }
        // Satu langganan dua bentuk: update grup dicoba dulu (murah, cuma
        // cocokkan varian), sisanya jalur pesan seperti sebelumnya.
        if let Some(u) = grup_event::UpdateGrup::dari_event(&event) {
            if let Err(e) = self.grup.try_send(u) {
                tracing::warn!(
                    error = %e,
                    queue = Pipeline::INGEST_CAPACITY,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_GROUP_QUEUE_FULL)
                );
            }
            return;
        }
        let Event::Messages(batch) = &*event else {
            return;
        };
        for m in batch.iter() {
            self.ban.note_inbound(&m.info.source.chat.to_string());
            // Penuh = bot tidak mampu mengikuti. Menunggu di sini akan menahan
            // bus, jadi yang tersisa adalah buang + catat: menelan perintah
            // tanpa jejak jauh lebih sulit dicari daripada satu baris warn.
            if let Err(e) = self.tx.try_send(m.clone()) {
                tracing::warn!(
                    error = %e,
                    id = %m.info.id,
                    chat = %m.info.source.chat,
                    queue = Pipeline::INGEST_CAPACITY,
                    "{}",
                    i18n::log_text(i18n_log::PIPELINE_MSG_QUEUE_FULL)
                );
            }
        }
    }

    fn interest(&self) -> EventInterest {
        EventInterest::of(&[
            EventKind::Messages,
            EventKind::GroupUpdate,
            EventKind::TemporaryBan,
            EventKind::ReachoutTimelockUpdate,
            EventKind::EncDecryptFailed,
            EventKind::IncomingCall,
        ])
    }
}
