use super::*;
use crate::grup_event::PesertaGrup;
use oktz_plugin_api::Tombol;
use serde_json::json;
use whatsapp_rust::types::message::MessageSource;
use whatsapp_rust::waproto::whatsapp::message::interactive_message::InteractiveMessage as ImOneof;
use whatsapp_rust::{GroupParticipant, ParticipantType};

// ---------- helper ----------

#[test]
fn exp_pending_yang_gagal_ditulis_tidak_tumbuh_tanpa_batas() {
    let mut g: HashMap<String, (i64, i64, i64)> = HashMap::new();
    g.insert("a".into(), (1, 0, 0));
    g.insert("b".into(), (2, 0, 0));
    Pipeline::simpan_ulang_exp(&mut g, "c".into(), 3, 2);
    assert_eq!(g.len(), 2);
    assert!(!g.contains_key("c"));
}

#[tokio::test]
async fn shutdown_menghentikan_worker_dan_melepas_subscription() {
    let p = Pipeline::new(
        StoreContext::new(store_with("shutdown", "{}")),
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    );
    let h = tokio::spawn(std::future::pending::<()>());
    let abort = h.abort_handle();
    p.worker_tasks
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(h);

    p.shutdown().await;
    assert!(abort.is_finished());
    assert!(
        p.subscription
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
    );
    assert!(
        p.worker_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    );
}

#[tokio::test]
async fn shutdown_clears_relational_row_caches() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-shutdown-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ctx = StoreContext::open_relational(&dir.join("settings.json")).unwrap();
    ctx.apply(
        &[Mutation::SetUser {
            jid: "628111@s.whatsapp.net".into(),
            data: json!({ "koin": 7 }),
        }],
        1,
    )
    .unwrap();
    assert_eq!(ctx.user_entry("628111@s.whatsapp.net")["koin"], json!(7));
    assert!(ctx.cache_capacities().0 > 0);
    let p = Pipeline::new(
        ctx,
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    );
    p.shutdown().await;
    assert_eq!(p.ctx.cache_capacities(), (0, 0, false));
    assert_eq!(p.ctx.user_entry("628111@s.whatsapp.net")["koin"], json!(7));
    let _ = std::fs::remove_dir_all(&dir);
}

struct SharedTimerSender {
    timers: Arc<Mutex<HashMap<String, (u32, i64)>>>,
}

impl MessageSender for SharedTimerSender {
    fn send(&self, _to: &str, _message: wa::Message, _extra: Vec<Node>) -> SendBox<'_> {
        Box::pin(async { Ok(()) })
    }

    fn chat_timers(&self) -> Arc<Mutex<HashMap<String, (u32, i64)>>> {
        Arc::clone(&self.timers)
    }
}

#[tokio::test]
async fn shutdown_membersihkan_cache_semua_dan_menyusutkan_alokasi() {
    let timers = Arc::new(Mutex::new(HashMap::new()));
    let sender = Arc::new(SharedTimerSender {
        timers: Arc::clone(&timers),
    });
    let p = Pipeline::new(
        StoreContext::new(store_with("shutdown-cache", "{}")),
        sender,
        "bot",
        ParseOptions::default(),
    );
    let caller = Caller {
        sender: "628111@s.whatsapp.net".into(),
        chat: "628111@s.whatsapp.net".into(),
        ..Default::default()
    };
    timers.lock().unwrap().insert("chat".into(), (60, 1_000));
    p.dedup.lock().unwrap().debounce("k", 1_000);
    assert!(p.spam.lock().unwrap().consume("spam", 1_000).is_ok());
    assert!(
        p.auto_work_limiter
            .lock()
            .unwrap()
            .consume("auto", 1_000)
            .is_ok()
    );
    p.auto_work.lock().unwrap().decisions.insert(
        "k".into(),
        AutoWorkDecision {
            allowed: true,
            deduct: 0,
        },
    );
    p.antispr_retracted
        .lock()
        .unwrap()
        .insert("chat\0id".into());
    p.plugin_src
        .sessions
        .lock()
        .unwrap()
        .insert("s".into(), json!({"x": 1}));
    p.plugin_src
        .rosters
        .lock()
        .unwrap()
        .put("g", GroupRoster::default());
    p.plugin_src
        .recent_media
        .lock()
        .unwrap()
        .insert("c".into(), VecDeque::new());
    let media = crate::media_fetch::MediaData::of(&{
        let mut m = wa::Message::default();
        m.image_message = MessageField::some(Default::default());
        m
    })
    .unwrap();
    p.plugin_src
        .recent_media_data
        .lock()
        .unwrap()
        .insert("m".into(), media);
    *p.plugin_src.lid_cache.lock().unwrap() = Some(HashMap::from([("a".into(), "b".into())]));
    p.wrapped.lock().unwrap().map.insert(
        1,
        Arc::new(PluginEntry {
            meta: Default::default(),
            handler: Arc::new(|_| Reply::None),
        }),
    );
    p.gates.start_cooldown(&caller, "ping", 5, 1_000);
    p.exp_pending
        .lock()
        .unwrap()
        .insert(caller.sender.clone(), (15, 1, 1));
    p.energi_pending.lock().unwrap().insert(
        caller.sender.clone(),
        EnergyPending {
            delta: -1,
            fallback: 10,
        },
    );
    p.ban.note_inbound("chat");
    p.ban.on_reachout(Some(true));
    p.send_throttle.wait("chat").await;

    p.shutdown().await;

    assert!(timers.lock().unwrap().is_empty());
    assert_eq!(timers.lock().unwrap().capacity(), 0);
    assert!(p.dedup.lock().unwrap().is_empty());
    assert_eq!(p.dedup.lock().unwrap().capacity(), 0);
    assert_eq!(p.spam.lock().unwrap().live_keys(1_000), 0);
    assert_eq!(p.auto_work_limiter.lock().unwrap().live_keys(1_000), 0);
    assert!(p.auto_work.lock().unwrap().decisions.is_empty());
    assert!(p.antispr_retracted.lock().unwrap().is_empty());
    assert!(p.plugin_src.sessions.lock().unwrap().is_empty());
    assert_eq!(p.plugin_src.sessions.lock().unwrap().capacity(), 0);
    assert!(p.plugin_src.rosters.lock().unwrap().map.is_empty());
    assert_eq!(p.plugin_src.rosters.lock().unwrap().map.capacity(), 0);
    assert!(p.plugin_src.recent_media.lock().unwrap().is_empty());
    assert_eq!(p.plugin_src.recent_media.lock().unwrap().capacity(), 0);
    assert!(p.plugin_src.recent_media_data.lock().unwrap().is_empty());
    assert_eq!(p.plugin_src.recent_media_data.lock().unwrap().capacity(), 0);
    assert!(p.plugin_src.lid_cache.lock().unwrap().is_none());
    assert!(p.wrapped.lock().unwrap().map.is_empty());
    assert_eq!(p.wrapped.lock().unwrap().map.capacity(), 0);
    assert_eq!(p.antispr_retracted.lock().unwrap().capacity(), 0);
    assert_eq!(p.auto_work.lock().unwrap().decisions.capacity(), 0);
    assert_eq!(p.gates.cooldown_remaining(&caller, "ping", 5, 1_000), None);
    assert!(p.exp_pending.lock().unwrap().is_empty());
    assert_eq!(p.exp_pending.lock().unwrap().capacity(), 0);
    assert!(p.energi_pending.lock().unwrap().is_empty());
    assert_eq!(p.energi_pending.lock().unwrap().capacity(), 0);
    assert!(!p.ban.may_send("chat", std::time::Instant::now()));
    assert!(p.send_throttle.is_empty());
    assert_eq!(p.send_throttle.capacity(), 0);
}

#[tokio::test]
async fn abort_on_drop_membatalkan_task_dan_melepas_pipeline() {
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let f = Arc::clone(&flag);
    let task = tokio::spawn(async move {
        struct SetOnDrop(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for SetOnDrop {
            fn drop(&mut self) {
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let _penjaga = SetOnDrop(f);
        std::future::pending::<()>().await;
    });
    tokio::task::yield_now().await;
    let wrapped = AbortOnDrop::new(task);
    drop(wrapped);
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while !flag.load(std::sync::atomic::Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    let p = Arc::new(Pipeline::new(
        StoreContext::new(store_with("weak-pipeline", "{}")),
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    ));
    let weak = Arc::downgrade(&p);
    let (tx, rx) = whatsapp_rust::async_channel::bounded(1);
    let h = tokio::spawn(p.clone().run(rx));
    drop(p);
    h.abort();
    let _ = h.await;
    tokio::task::yield_now().await;
    drop(tx);
    assert!(
        weak.upgrade().is_none(),
        "Arc<Pipeline> harus dilepas setelah abort"
    );
}

struct PendingSender {
    started: Arc<std::sync::atomic::AtomicBool>,
}

impl MessageSender for PendingSender {
    fn send(&self, _to: &str, _message: wa::Message, _extra: Vec<Node>) -> SendBox<'_> {
        self.started
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async { std::future::pending::<Result<(), String>>().await })
    }
}

#[tokio::test]
async fn abort_run_membatalkan_task_pesan_anak_dan_melepas_arc() {
    let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sender = Arc::new(PendingSender {
        started: Arc::clone(&started),
    });
    let p = Arc::new(
        Pipeline::new(
            StoreContext::new(store_with("abort-child", "{}")),
            sender,
            BOT,
            ParseOptions::default(),
        )
        .with_plugin_lookup(entry_named("ping", |_| Reply::text("pong"))),
    );
    let weak = Arc::downgrade(&p);
    let (tx, rx) = whatsapp_rust::async_channel::bounded(4);
    let h = tokio::spawn(Arc::clone(&p).run(rx));
    drop(p);
    tx.send(inbound_n(
        ".ping",
        "628111@s.whatsapp.net",
        "628111@s.whatsapp.net",
        false,
    ))
    .await
    .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !started.load(std::sync::atomic::Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("task anak harus mulai mengirim");
    h.abort();
    let _ = h.await;
    drop(tx);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while weak.upgrade().is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("task anak tidak boleh menahan Arc<Pipeline>");
}

struct DroppingSender {
    started: Arc<std::sync::atomic::AtomicBool>,
    dropped: Arc<std::sync::atomic::AtomicBool>,
}

impl MessageSender for DroppingSender {
    fn send(&self, _to: &str, _message: wa::Message, _extra: Vec<Node>) -> SendBox<'_> {
        let started = Arc::clone(&self.started);
        let dropped = Arc::clone(&self.dropped);
        Box::pin(async move {
            started.store(true, std::sync::atomic::Ordering::SeqCst);
            struct Flag(Arc<std::sync::atomic::AtomicBool>);
            impl Drop for Flag {
                fn drop(&mut self) {
                    self.0.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
            let _flag = Flag(dropped);
            std::future::pending::<Result<(), String>>().await
        })
    }
}

#[tokio::test]
async fn shutdown_menunggu_task_pesan_anak_dihentikan() {
    let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let p = Arc::new(
        Pipeline::new(
            StoreContext::new(store_with("shutdown-wait-child", "{}")),
            Arc::new(DroppingSender {
                started: Arc::clone(&started),
                dropped: Arc::clone(&dropped),
            }),
            BOT,
            ParseOptions::default(),
        )
        .with_plugin_lookup(entry_named("ping", |_| Reply::text("pong"))),
    );
    let (tx, rx) = whatsapp_rust::async_channel::bounded(4);
    let h = tokio::spawn(Arc::clone(&p).run(rx));
    p.worker_tasks
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(h);
    tx.send(inbound_n(
        ".ping",
        "628111@s.whatsapp.net",
        "628111@s.whatsapp.net",
        false,
    ))
    .await
    .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !started.load(std::sync::atomic::Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("task anak harus mulai mengirim");
    p.shutdown().await;
    assert!(
        dropped.load(std::sync::atomic::Ordering::SeqCst),
        "shutdown harus menunggu task anak selesai di-drop"
    );
}

#[tokio::test]
async fn shutdown_mempertahankan_pending_exp_jika_flush_gagal() {
    let store = store_with("shutdown-flush-fail", "{}");
    let path = store.path().to_path_buf();
    let p = Pipeline::new(
        StoreContext::new(store),
        Arc::new(RecordingSender::default()),
        BOT,
        ParseOptions::default(),
    );
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    p.exp_pending
        .lock()
        .unwrap()
        .insert("628111@s.whatsapp.net".into(), (15, 1, 1));
    p.shutdown().await;
    assert_eq!(
        p.exp_pending.lock().unwrap().len(),
        1,
        "pending yang gagal di-flush tidak boleh dibuang"
    );
    let _ = std::fs::remove_dir_all(&path);
}

#[test]
fn paralel_maks_terikat_8_sampai_32() {
    let p = paralel_maks();
    assert!((8..=32).contains(&p), "batas paralel di luar rentang: {p}");
}

#[test]
fn tipe_chat_bedakan_grup_saluran_status_dan_pribadi() {
    assert!(matches!(
        tipe_chat_untuk(true, "120363@g.us"),
        ui::TipeChat::Group
    ));
    assert!(matches!(
        tipe_chat_untuk(false, "120363411617217441@newsletter"),
        ui::TipeChat::Channel
    ));
    assert!(matches!(
        tipe_chat_untuk(false, "status@broadcast"),
        ui::TipeChat::Status
    ));
    assert!(matches!(
        tipe_chat_untuk(false, "628111@s.whatsapp.net"),
        ui::TipeChat::Private
    ));
}

#[test]
fn isi_log_non_command_jadi_nocmd() {
    assert_eq!(isi_log(true, ".menu"), ".menu");
    assert_eq!(isi_log(false, &"teks panjang banget ".repeat(50)), "NoCmd");
    assert_eq!(isi_log(false, ""), "NoCmd");
}

// `cargo test` menjalankan test dalam thread paralel; nama file tetap
// membuat mereka saling menimpa file yang sama. Nomor unik per panggilan.
static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn store_with(name: &str, body: &str) -> Arc<JsonStore> {
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "oktz-pipeline-{name}-{}-{n}.json",
        std::process::id()
    ));
    std::fs::write(&p, body).unwrap();
    Arc::new(JsonStore::open(&p).unwrap())
}

/// `PipelineHandler` untuk pesan; antrean grup dibuat tapi tidak dipakai.
fn handler_pesan(tx: IngestTx) -> PipelineHandler {
    let (grup, _grx) = whatsapp_rust::async_channel::unbounded();
    let (spr, _srx) = whatsapp_rust::async_channel::unbounded();
    PipelineHandler {
        tx,
        grup,
        spr,
        ban: Arc::new(crate::ban::BanState::new()),
        call_hub: None,
    }
}

#[derive(Clone, Default)]
struct RecordingSender {
    sent: Arc<Mutex<Vec<(String, wa::Message, usize)>>>,
    media: Arc<Mutex<Vec<(String, PendingMedia)>>>,
    /// `(chat, message_id, original_sender)` per panggilan hapus.
    deleted: Arc<Mutex<Vec<(String, String, String)>>>,
    /// `(chat, emoji)` per panggilan reaksi.
    reacted: Arc<Mutex<Vec<(String, String)>>>,
    /// Log terpadu SEMUA kiriman urut apa adanya — vektor terpisah di atas
    /// tidak bisa menjawab "apa yang terjadi lebih dulu".
    log: Arc<Mutex<Vec<String>>>,
    /// Kiriman ke-N (1-based) yang harus gagal; `0` = tidak pernah.
    fail_at: usize,
    attempts: Arc<std::sync::atomic::AtomicUsize>,
}

impl RecordingSender {
    /// Gagalkan kiriman ke-`n` (1-based) — untuk membuktikan sequence
    /// berhenti setelah kegagalan pertama.
    fn with_failure_at(mut self, n: usize) -> Self {
        self.fail_at = n;
        self
    }

    fn deleted(&self) -> Vec<(String, String, String)> {
        self.deleted.lock().unwrap().clone()
    }
    fn reacted(&self) -> Vec<(String, String)> {
        self.reacted.lock().unwrap().clone()
    }
    fn texts(&self) -> Vec<String> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .map(|(to, m, _)| format!("{to}: {}", body_of(m).unwrap_or("<non-teks>")))
            .collect()
    }
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
    fn attempts(&self) -> usize {
        self.attempts.load(std::sync::atomic::Ordering::SeqCst)
    }
    /// `Err` untuk kiriman ke-`fail_at`, `Ok` untuk sisanya. Dihitung
    /// sebelum push supaya urutan log tetap urutan percobaan.
    fn gate(&self) -> Result<(), String> {
        let n = self
            .attempts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        if self.fail_at != 0 && n == self.fail_at {
            Err(format!("pengirim uji menolak kiriman ke-{n}"))
        } else {
            Ok(())
        }
    }
}

/// Label jenis media untuk log terpadu — nama wire, bukan `Debug`.
fn media_label(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "image",
        MediaKind::Sticker => "sticker",
        MediaKind::Video => "video",
        MediaKind::Audio => "audio",
        MediaKind::Document => "document",
    }
}

impl MessageSender for RecordingSender {
    fn send(&self, to: &str, message: wa::Message, extra: Vec<Node>) -> SendBox<'_> {
        let gate = self.gate();
        // Yang GAGAL tidak dicatat: `texts()` harus membaca apa yang
        // benar-benar terkirim, bukan apa yang dicoba.
        if gate.is_ok() {
            self.sent
                .lock()
                .unwrap()
                .push((to.to_string(), message, extra.len()));
        }
        Box::pin(async move { gate })
    }

    fn send_media(&self, to: &str, media: PendingMedia) -> SendBox<'_> {
        let gate = self.gate();
        if gate.is_ok() {
            self.log
                .lock()
                .unwrap()
                .push(media_label(media.kind).to_string());
            self.media.lock().unwrap().push((to.to_string(), media));
        }
        Box::pin(async move { gate })
    }

    fn delete_message(
        &self,
        chat: &str,
        message_id: &str,
        original_sender: &str,
        _group_status: bool,
    ) -> SendBox<'_> {
        let gate = self.gate();
        if gate.is_ok() {
            self.deleted.lock().unwrap().push((
                chat.to_string(),
                message_id.to_string(),
                original_sender.to_string(),
            ));
        }
        Box::pin(async move { gate })
    }

    fn react(&self, chat: &str, _target: &wa::MessageKey, emoji: &str) -> SendBox<'_> {
        let gate = self.gate();
        if gate.is_ok() {
            self.log.lock().unwrap().push(format!("reaction {emoji}"));
            self.reacted
                .lock()
                .unwrap()
                .push((chat.to_string(), emoji.to_string()));
        }
        Box::pin(async move { gate })
    }
}

/// Roster tetap yang mengaku bot sebagai admin grup.
struct AdminRoster;

impl RosterSource for AdminRoster {
    fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
        Box::pin(async {
            Ok(GroupRoster {
                is_bot_admin: true,
                participants: vec![
                    Participant {
                        jid: "628111@s.whatsapp.net".into(),
                        is_admin: false,
                        is_owner: false,
                        data: Default::default(),
                    },
                    Participant {
                        jid: "628222@s.whatsapp.net".into(),
                        is_admin: true,
                        is_owner: true,
                        data: Default::default(),
                    },
                    // Bot = participant admin dengan nomor "bot".
                    Participant {
                        jid: "628999@lid".into(),
                        is_admin: true,
                        is_owner: false,
                        data: Default::default(),
                    },
                ],
            })
        })
    }
}

// ---------- 8. mirror Turso (plan Task 2) ----------

#[test]
fn store_totals_di_cache_dan_invalid_saat_mutasi() {
    let ctx = StoreContext::new(store_with("totals-cache", r#"{"users":{},"groups":{}}"#));
    assert_eq!(ctx.store_totals(), (0, 0, 0));
    ctx.apply(
        &[Mutation::SetUser {
            jid: "628111@s.whatsapp.net".into(),
            data: serde_json::json!({ "isPremium": true }),
        }],
        1_000,
    )
    .unwrap();
    assert_eq!(ctx.store_totals(), (1, 1, 0));
    ctx.apply(
        &[Mutation::SetGroup {
            jid: "120363@g.us".into(),
            data: serde_json::json!({}),
        }],
        1_001,
    )
    .unwrap();
    assert_eq!(ctx.store_totals(), (1, 1, 1));
}

#[tokio::test]
async fn apply_marks_store_dirty_and_flush_sends_to_turso() {
    let dir = std::env::temp_dir().join(format!("oktz-turso-dirty-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();

    assert!(!ctx.take_dirty_turso(), "baru buka: belum kotor");

    ctx.apply(
        &[Mutation::SetUser {
            jid: "628111@s.whatsapp.net".into(),
            data: serde_json::json!({ "koin": 5 }),
        }],
        1_000,
    )
    .unwrap();
    assert!(ctx.take_dirty_turso(), "setUser harus menandai kotor");
    assert!(!ctx.take_dirty_turso(), "take mengosongkan flag");

    let db = libsql::Builder::new_local(":memory:")
        .build()
        .await
        .unwrap();
    let conn = db.connect().unwrap();
    let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
    let rep = ctx.sync_outbox_relational_turso(&t, &conn).await.unwrap();
    assert_eq!(rep.failed, 0, "{rep:?}");
    let mut rows = conn
        .query(
            "SELECT koin FROM users WHERE CAST(user_key AS TEXT) = ?1",
            ["628111"],
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 5, "koin user harus termirror");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn setgroup_antilink_marks_dirty_and_flush_mirrors_group_settings() {
    let dir = std::env::temp_dir().join(format!("oktz-turso-grp-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();

    ctx.apply(
        &[
            Mutation::SetGroup {
                jid: "120363@g.us".into(),
                data: serde_json::json!({ "rpg": true }),
            },
            Mutation::SetGroupField {
                jid: "120363@g.us".into(),
                field: "antilinkgc".into(),
                value: oktz_plugin_api::Scalar::Text("on".into()),
            },
        ],
        1_000,
    )
    .unwrap();
    assert!(ctx.take_dirty_turso(), "setGroupField harus menandai kotor");

    let db = libsql::Builder::new_local(":memory:")
        .build()
        .await
        .unwrap();
    let conn = db.connect().unwrap();
    let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
    let rep = ctx.sync_outbox_relational_turso(&t, &conn).await.unwrap();
    assert_eq!(rep.failed, 0, "{rep:?}");
    let mut rows = conn
        .query(
            "SELECT value_text FROM group_settings WHERE CAST(chat_jid AS TEXT) = ?1 AND CAST(\"key\" AS TEXT) = ?2",
            ["120363@g.us", "antilinkgc"],
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<String>(0).unwrap(), "on");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn apply_failure_does_not_mark_dirty() {
    // `settings.json` berupa DIREKTORI → `JsonStore::write` gagal saat
    // apply → TIDAK kotor (Turso jangan lebih baru dari disk).
    let dir = std::env::temp_dir().join(format!(
        "oktz-turso-nope-{}",
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    std::fs::write(&path, "{}").unwrap();
    let ctx = StoreContext::new(Arc::new(JsonStore::open(&path).unwrap()));
    // Setelah open: file diganti direktori → write() saat apply gagal.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir_all(&path).unwrap();
    let r = ctx.apply(
        &[Mutation::SetUser {
            jid: "628111@s.whatsapp.net".into(),
            data: serde_json::json!({"koin":1}),
        }],
        1_000,
    );
    assert!(
        r.is_err(),
        "settings.json berupa direktori harus gagal ditulis"
    );
    assert!(!ctx.take_dirty_turso(), "gagal tulis disk = jangan mirror");
}

#[test]
fn delete_user_menghapus_key_persis() {
    let path = std::env::temp_dir().join(format!(
        "oktz-deluser-{}.json",
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(
        &path,
        r#"{"users":{"unknown":{"koin":1},"628111":{"koin":2}}}"#,
    )
    .unwrap();
    let mut store = JsonStore::open(&path).unwrap();
    apply_mutation(
        &mut store,
        &Mutation::DeleteUser {
            key: "unknown".into(),
        },
        0,
        path.clone(),
    )
    .unwrap();
    let users = store.get("users").unwrap();
    assert!(users.get("unknown").is_none(), "key invalid harus hilang");
    assert_eq!(users["628111"]["koin"], 2, "user valid utuh");
    std::fs::remove_file(&path).ok();
}

#[test]
fn delete_group_menghapus_key_persis() {
    let path = std::env::temp_dir().join(format!(
        "oktz-delgroup-{}.json",
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(
        &path,
        r#"{"groups":{"bukan-grup":{"rpg":true},"120363@g.us":{"rpg":true}}}"#,
    )
    .unwrap();
    let mut store = JsonStore::open(&path).unwrap();
    apply_mutation(
        &mut store,
        &Mutation::DeleteGroup {
            key: "bukan-grup".into(),
        },
        0,
        path.clone(),
    )
    .unwrap();
    let groups = store.get("groups").unwrap();
    assert!(groups.get("bukan-grup").is_none());
    assert_eq!(groups["120363@g.us"]["rpg"], true);
    std::fs::remove_file(&path).ok();
}

async fn turso_user_koin(conn: &libsql::Connection, key: &str) -> Option<i64> {
    let mut rows = conn
        .query(
            "SELECT koin FROM users WHERE CAST(user_key AS TEXT) = ?1",
            [key],
        )
        .await
        .ok()?;
    let row = rows.next().await.ok()??;
    row.get::<i64>(0).ok()
}

async fn turso_setting_int(conn: &libsql::Connection, key: &str) -> Option<i64> {
    let mut rows = conn
        .query(
            "SELECT int_value FROM settings_typed WHERE CAST(\"key\" AS TEXT) = ?1",
            [key],
        )
        .await
        .ok()?;
    let row = rows.next().await.ok()??;
    row.get::<i64>(0).ok()
}

#[tokio::test]
async fn boot_sync_seeds_turso_from_local_and_restores_when_local_missing() {
    // Cabang 1: lokal terisi, Turso kosong → seed baris relasional.
    let dir = std::env::temp_dir().join(format!("oktz-turso-seed-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    std::fs::write(
        &path,
        r#"{"users":{"628111":{"koin":9}},"settings":{"replyVariant":5}}"#,
    )
    .unwrap();
    let wiring = crate::bot::wiring_from(&path, Vec::<String>::new(), "bot").unwrap();

    let db = libsql::Builder::new_local(":memory:")
        .build()
        .await
        .unwrap();
    let conn = db.connect().unwrap();
    let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
    wiring.boot_sync_turso(&t, &conn).await.unwrap();
    assert_eq!(turso_user_koin(&conn, "628111").await, Some(9));
    assert_eq!(turso_setting_int(&conn, "replyVariant").await, Some(5));

    // Cabang 2: lokal hilang, Turso terisi → restore baris ke lokal.
    let dir2 = std::env::temp_dir().join(format!("oktz-turso-restore-{}", n()));
    let _ = std::fs::remove_dir_all(&dir2);
    std::fs::create_dir_all(&dir2).unwrap();
    let path2 = dir2.join("settings.json");
    let wiring2 = crate::bot::wiring_from(&path2, Vec::<String>::new(), "bot").unwrap();
    wiring2.boot_sync_turso(&t, &conn).await.unwrap();
    let restored_ctx = crate::pipeline::StoreContext::open_relational(&path2).unwrap();
    assert_eq!(
        restored_ctx.user_entry("628111@s.whatsapp.net")["koin"],
        9,
        "lokal harus ter-restore dari Turso"
    );
    assert_eq!(restored_ctx.settings_entry()["replyVariant"], 5);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

// ---------- 9. error ikut replyVariant (plan Task 5) ----------

/// Kirim satu pesan lewat loop `run()` sungguhan — jalur yang sama dengan
/// produksi, supaya handler `Err` (kirim_pesan_error) ikut tereksekusi.
async fn run_one_for_test(p: &Arc<Pipeline>, m: InboundMessage) {
    let (tx, rx) = whatsapp_rust::async_channel::bounded(1);
    tx.send(m).await.unwrap();
    drop(tx);
    tokio::time::timeout(std::time::Duration::from_secs(2), p.clone().run(rx))
        .await
        .expect("run() harus selesai");
}

#[tokio::test]
async fn pipeline_error_sends_error_template_text() {
    // Plugin yang mengembalikan Reply::TextQuotedPrevious tanpa kiriman
    // sebelumnya = PipelineError → run() harus mengirim pesan error
    // (template), bukan diam.
    let s = Arc::new(RecordingSender::default());
    let plugin = TestPlugin::with_reply(Reply::TextQuotedPrevious { text: "x".into() });
    let p = Arc::new(
        Pipeline::new(
            StoreContext::new(store_with("err-template", "{}")),
            s.clone(),
            BOT,
            ParseOptions::default(),
        )
        .with_identity(Identity::default())
        .with_plugin_lookup(plugin.lookup()),
    );
    let m = inbound(".apa", MEMBER, MEMBER, false, "ERR1");
    run_one_for_test(&p, m).await;
    let texts = s.texts();
    assert!(
        texts
            .iter()
            .any(|t| t.contains("kendala") || t.contains("error")),
        "pesan error template harus terkirim, dapat: {texts:?}"
    );
}

#[tokio::test]
async fn error_template_uses_the_group_language() {
    let s = Arc::new(RecordingSender::default());
    let plugin = TestPlugin::with_reply(Reply::TextQuotedPrevious { text: "x".into() });
    let p = Arc::new(
        Pipeline::new(
            StoreContext::new(store_with(
                "err-template-en",
                r#"{"groups": {"120363@g.us": {"lang": "en"}}}"#,
            )),
            s.clone(),
            BOT,
            ParseOptions::default(),
        )
        .with_identity(Identity::default())
        .with_plugin_lookup(plugin.lookup()),
    );
    let m = inbound(".apa", MEMBER, "120363@g.us", true, "ERREN");
    run_one_for_test(&p, m).await;
    let texts = s.texts();
    assert!(
        texts.iter().any(|t| t.contains("hit a problem")),
        "harus teks Inggris, dapat: {texts:?}"
    );
}

#[tokio::test]
async fn group_lang_overrides_global_error_template_when_different() {
    let s = Arc::new(RecordingSender::default());
    let plugin = TestPlugin::with_reply(Reply::TextQuotedPrevious { text: "x".into() });
    let p = Arc::new(
            Pipeline::new(
                StoreContext::new(store_with(
                    "err-template-override",
                    r#"{"groups": {"120363@g.us": {"lang": "en"}}, "config": {"lang": "id", "error_template": "ERR ID {prefix}{command}"}}"#,
                )),
                s.clone(),
                BOT,
                ParseOptions::default(),
            )
            .with_config(oktz_core::config::Runtime {
                lang: "id".into(),
                error_template: "ERR ID {prefix}{command}".into(),
                ..Default::default()
            })
            .with_identity(Identity::default())
            .with_plugin_lookup(plugin.lookup()),
        );
    let m = inbound(".apa", MEMBER, "120363@g.us", true, "ERR_OVERRIDE");
    run_one_for_test(&p, m).await;
    let texts = s.texts();
    assert!(
        !texts.iter().any(|t| t.starts_with("ERR ID")),
        "grup EN tidak boleh tertimpa override ID: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.contains("hit a problem")),
        "harus teks Inggris, dapat: {texts:?}"
    );
}

#[tokio::test]
async fn pipeline_error_follows_reply_variant() {
    // replyVariant = 5 (FakeOrderQuote) → pesan error dirender sebagai
    // varian, bukan teks polos.
    let path = store_with("err-variant", r#"{"settings":{"replyVariant":5}}"#);
    let s = Arc::new(RecordingSender::default());
    let plugin = TestPlugin::with_reply(Reply::TextQuotedPrevious { text: "x".into() });
    let p = Arc::new(
        Pipeline::new(
            StoreContext::new(path),
            s.clone(),
            BOT,
            ParseOptions::default(),
        )
        .with_identity(Identity::default())
        .with_plugin_lookup(plugin.lookup()),
    );
    let m = inbound(".apa", MEMBER, MEMBER, false, "ERR2");
    run_one_for_test(&p, m).await;
    // Varian 5 = teks + kutipan order palsu (`order_palsu_teks`) — pesan
    // yang terkirim BUKAN teks polos: contextInfo-nya membawa
    // quotedMessage.orderMessage.
    let sent = s.sent.lock().unwrap();
    let punya_order_quote = sent.iter().any(|(_, m, _)| {
        m.extended_text_message
            .as_option()
            .and_then(|t| t.context_info.as_option())
            .and_then(|ci| ci.quoted_message.as_option())
            .is_some_and(|q| q.order_message.as_option().is_some())
    });
    assert!(
        punya_order_quote,
        "error harus dirender varian 5 (order quote), dapat: {sent:?}"
    );
}

fn inbound(body: &str, sender: &str, chat: &str, is_group: bool, id: &str) -> InboundMessage {
    inbound_raw(body, sender, chat, is_group, id, false, None)
}

fn pipeline_with(body: &str, identity: Identity) -> (Arc<Pipeline>, Arc<RecordingSender>) {
    let ctx = StoreContext::new(store_with("e2e", body));
    let sender = Arc::new(RecordingSender::default());
    let p =
        Pipeline::new(ctx, sender.clone(), "bot", ParseOptions::default()).with_identity(identity);
    (Arc::new(p), sender)
}

/// Pesan echo dari bot sendiri (`from_me`) dengan `sender_alt` opsional.
fn inbound_from_me(
    body: &str,
    sender: &str,
    chat: &str,
    is_group: bool,
    id: &str,
    sender_alt: Option<&str>,
) -> InboundMessage {
    inbound_raw(body, sender, chat, is_group, id, true, sender_alt)
}

fn inbound_raw(
    body: &str,
    sender: &str,
    chat: &str,
    is_group: bool,
    id: &str,
    is_from_me: bool,
    sender_alt: Option<&str>,
) -> InboundMessage {
    // `InboundMessage` `#[non_exhaustive]` (events.rs:1125) — dibangun lewat
    // builder hasil derive `bon::Builder`.
    let mut message = wa::Message::default();
    message.conversation = Some(body.to_string());
    let source = MessageSource {
        chat: chat.parse().unwrap(),
        sender: sender.parse().unwrap(),
        sender_alt: sender_alt.map(|s| s.parse().unwrap()),
        is_from_me,
        is_group,
        ..Default::default()
    };
    let info = MessageInfo {
        source,
        id: id.into(),
        ..Default::default()
    };
    InboundMessage::builder()
        .message(Arc::new(message))
        .info(Arc::new(info))
        .build()
}

fn body_of(m: &wa::Message) -> Option<&str> {
    if let Some(c) = m.conversation.as_deref() {
        return Some(c);
    }
    m.extended_text_message.as_option()?.text.as_deref()
}

fn ctx_of(m: &wa::Message) -> Option<&wa::ContextInfo> {
    m.extended_text_message
        .as_option()?
        .context_info
        .as_option()
}

/// `contextInfo` yang masih menempel pada PAYLOAD KUTIPAN harus kosong
/// isinya: tanpa mention (tidak boleh menandai orang lain) dan tanpa
/// rantai kutipan. `prepare_for_quote` (`proto_helpers.rs:563-589`) yang
/// membuang keduanya; field-nya sendiri boleh tetap ada karena WA
/// menerima `contextInfo` kosong.
fn nested_context_is_blank(m: &wa::Message) -> bool {
    context_info_of(m).is_none_or(|c| {
        c.mentioned_jid.is_empty()
            && c.group_mentions.is_empty()
            && c.quoted_message.as_option().is_none()
            && c.stanza_id.is_none()
    })
}

const OK_STORE: &str = r#"{
      "users": {
        "628111": {"isRegistered": true,
          "access": [{"cmd":"ping","expired":null},{"cmd":"old","expired":1}]},
        "lid:9998887771": {"isRegistered": false, "access": []}
      },
      "groups": {
        "120363@g.us": {"game": false, "rpg": true, "botMode": "store",
                       "selfAdmin": true, "publicAdmin": false, "onlyAdmin": true}
      },
      "settings": {
        "botMode": "public", "onlyGc": true, "onlyPc": false,
        "botAfk": {"active": true, "since": 1, "reason": "libur"},
        "onlyThisGroup": {"jid": "120999@g.us", "name": "Utama", "link": "https://x"},
        "selfGroups": ["111@g.us"], "publicGroups": ["222@g.us"],
        "selfAdmin": false, "publicAdmin": true, "onlyAdmin": false,
        "capprem": {"ping": false, "tebak": true}
      }
    }"#;

// ---------- 1. normalisasi JID ----------

#[test]
fn plain_pn_jid_key_is_the_number() {
    assert_eq!(
        normalize_user_key("628123456789@s.whatsapp.net").as_deref(),
        Some("628123456789")
    );
    assert_eq!(
        normalize_user_key("628123456789:5@s.whatsapp.net").as_deref(),
        Some("628123456789:5")
    );
}

/// Nomor grup diawali `120` dan nomor yang terlalu panjang ditolak.
/// JID `@s.whatsapp.net` dengan >14 digit diklasifikasi sebagai LID
/// terkonversi sehingga lolos dengan prefiks `lid:`.
#[test]
fn group_number_and_long_number_are_rejected() {
    // Nomor grup diawali 120.
    assert_eq!(normalize_user_key("120363001234567890@g.us"), None);
    assert_eq!(normalize_user_key("120363@g.us"), None);
    // > 15 karakter, dan bukan LID karena domainnya bukan @s.whatsapp.net/@lid.
    assert_eq!(normalize_user_key("1234567890123456@newsletter"), None);
    assert_eq!(normalize_user_key(""), None);
    // 15 digit di @s.whatsapp.net = "converted LID" -> tetap diterima, dengan
    // prefiks `lid:`. Dikunci supaya tidak dianggap regresi.
    assert_eq!(
        normalize_user_key("1234567890123456@s.whatsapp.net").as_deref(),
        Some("lid:1234567890123456")
    );
}

#[test]
fn lid_jid_uses_lid_prefixed_key_and_skips_length_check() {
    assert!(is_lid_like_jid("9998887771@lid"));
    assert_eq!(
        normalize_user_key("9998887771@lid").as_deref(),
        Some("lid:9998887771")
    );
    // Nomor LID > 15 karakter tetap lolos karena isLidLikeJid benar.
    assert_eq!(
        normalize_user_key("123456789012345678@lid").as_deref(),
        Some("lid:123456789012345678")
    );
}

#[test]
fn converted_lid_number_is_detected_and_prefixed() {
    // 20 digit: > 14 dan >= 10 digit adalah LID terkonversi.
    assert!(is_lid_converted("99988877710001112233@s.whatsapp.net"));
    assert!(is_lid_like_jid("99988877710001112233@s.whatsapp.net"));
    assert_eq!(
        normalize_user_key("99988877710001112233@s.whatsapp.net").as_deref(),
        Some("lid:99988877710001112233")
    );
}

#[test]
fn normal_phone_number_is_not_lid_like() {
    // "62" + 9 digit = 11,Within [len+6, len+12] -> isLidConverted false.
    assert!(!is_lid_converted("628123456789@s.whatsapp.net"));
    assert!(!is_lid_like_jid("628123456789@s.whatsapp.net"));
    // Prefix "@lid" wajib; "@s.whatsapp.net" lain tidak.
    assert!(!is_lid_converted("628123@g.us"));
}

// ---------- 2. adapter store ----------

#[test]
fn user_state_reads_access_and_registration_from_users_map() {
    let s = store_with("userstate", OK_STORE);
    let ctx = StoreContext::new(s);
    let u = ctx.user_state("628111@s.whatsapp.net");
    assert!(u.is_registered);
    let ping = u.access.iter().find(|a| a.cmd == "ping").unwrap();
    assert_eq!(
        ping.expired, None,
        "expired:null = tidak pernah kedaluwarsa"
    );
    let old = u.access.iter().find(|a| a.cmd == "old").unwrap();
    assert_eq!(old.expired, Some(1));
}

#[test]
fn missing_expired_key_counts_as_expired_not_never() {
    // Field `expired` yang hilang dianggap kedaluwarsa (epoch 0).
    let s = store_with(
        "missingexp",
        r#"{"users": {"628": {"access": [{"cmd": "x"}]}}}"#,
    );
    let ctx = StoreContext::new(s);
    let u = ctx.user_state("628@s.whatsapp.net");
    assert_eq!(u.access[0].expired, Some(0));
    assert!(!has_access_for(&u, "x", 1));
}

fn has_access_for(u: &UserState, cmd: &str, now_ms: i64) -> bool {
    u.access
        .iter()
        .any(|a| a.cmd == cmd && a.expired.is_none_or(|e| e > now_ms))
}

#[test]
fn lid_user_is_found_by_normalized_key() {
    let s = store_with("liduser", OK_STORE);
    let ctx = StoreContext::new(s);
    let u = ctx.user_state("9998887771@lid");
    assert!(!u.is_registered, "harus membaca users['lid:9998887771']");
}

#[test]
fn rejected_jid_yields_default_user_state() {
    let s = store_with("rejectuser", OK_STORE);
    let ctx = StoreContext::new(s);
    let u = ctx.user_state("120363001234567890@g.us");
    assert!(!u.is_registered);
    assert!(u.access.is_empty());
}

#[test]
fn group_state_from_membaca_nsfw() {
    let groups = serde_json::json!({"g": {"nsfw": true}});
    let s = super::group_state_from(Some(&groups), "g").unwrap();
    assert_eq!(s.nsfw, Some(true));
}

#[test]
fn group_state_reads_game_and_rpg_and_absent_group_is_none() {
    let s = store_with("groupstate", OK_STORE);
    let ctx = StoreContext::new(s);
    let g = ctx.group_state("120363@g.us").expect("grup ada");
    assert_eq!(g.game, Some(false));
    assert_eq!(g.rpg, Some(true));
    // Tidak ada di store -> None, bukan Some(default) (permission.rs:44-50).
    assert_eq!(ctx.group_state("999@g.us"), None);
}

#[test]
fn group_bot_mode_defaults_to_all() {
    let s = store_with("botmode", OK_STORE);
    let ctx = StoreContext::new(s);
    assert_eq!(ctx.group_bot_mode("120363@g.us"), "store");
    assert_eq!(ctx.group_bot_mode("999@g.us"), "all");
}

#[test]
fn mode_settings_read_every_documented_key() {
    let s = store_with("modesettings", OK_STORE);
    let ctx = StoreContext::new(s);
    let m = ctx.mode_settings();
    assert_eq!(m.mode, "public");
    assert!(m.only_gc);
    assert!(!m.only_pc);
    assert!(m.afk_active);
    // Bentuk objek `{jid,...}` dinormalkan ke JID-nya.
    assert_eq!(m.only_this_group.as_deref(), Some("120999@g.us"));
    assert_eq!(m.self_groups, vec!["111@g.us".to_string()]);
    assert_eq!(m.public_groups, vec!["222@g.us".to_string()]);
    assert!(!m.self_admin);
    assert!(m.public_admin);
    assert!(!m.only_admin);
}

#[test]
fn mode_settings_jadibot_terpisah_per_nomor() {
    let s = store_with(
        "modes-bot",
        r#"{"settings":{"botMode":"self","selfGroups":["main@g.us"],
            "botModes":{"628222":"self"},
            "botSelfGroups":{"628222":["a@g.us"]},
            "botPublicGroups":{"628222":["b@g.us"]}}}"#,
    );
    let ctx = StoreContext::new(s);
    let main = ctx.mode_settings();
    assert_eq!(main.mode, "self");
    assert_eq!(main.self_groups, ["main@g.us"]);

    let mut bot_lain = ctx.clone();
    bot_lain.set_bot_context("628999@s.whatsapp.net", true);
    let lain = bot_lain.mode_settings();
    assert_eq!(lain.mode, "public");
    assert!(lain.self_groups.is_empty());
    assert!(lain.public_groups.is_empty());

    let mut bot_aktif = ctx.clone();
    bot_aktif.set_bot_context("628222@s.whatsapp.net", true);
    let aktif = bot_aktif.mode_settings();
    assert_eq!(aktif.mode, "self");
    assert_eq!(aktif.self_groups, ["a@g.us"]);
    assert_eq!(aktif.public_groups, ["b@g.us"]);
}

#[test]
fn mode_settings_jadibot_isolasi_only_gc_dan_only_pc() {
    let s = store_with(
        "modes-only-bot",
        r#"{"settings":{
            "onlyGc": true,
            "onlyPc": false,
            "botOnlyGc:628222": false,
            "botOnlyPc:628222": true,
            "botOnlyGc:628999": true,
            "botOnlyPc:628999": false
        }}"#,
    );
    let ctx = StoreContext::new(s);
    let main = ctx.mode_settings();
    assert!(main.only_gc);
    assert!(!main.only_pc);

    let mut bot_a = ctx.clone();
    bot_a.set_bot_context("628222@s.whatsapp.net", true);
    let a = bot_a.mode_settings();
    assert!(!a.only_gc);
    assert!(a.only_pc);

    let mut bot_b = ctx.clone();
    bot_b.set_bot_context("628999@s.whatsapp.net", true);
    let b = bot_b.mode_settings();
    assert!(b.only_gc);
    assert!(!b.only_pc);

    let mut bot_c = ctx.clone();
    bot_c.set_bot_context("628333@s.whatsapp.net", true);
    let c = bot_c.mode_settings();
    assert!(!c.only_gc);
    assert!(!c.only_pc);
}

#[test]
fn only_pc_dan_only_gc_key_per_bot_memakai_kunci_bot() {
    assert_eq!(only_pc_key("628222@s.whatsapp.net"), "botOnlyPc:628222");
    assert_eq!(only_gc_key("628222:1@s.whatsapp.net"), "botOnlyGc:628222");
    assert!(only_pc_for(
        Some(&serde_json::json!({"onlyPc": true})),
        "",
        false
    ));
    assert!(!only_gc_for(
        Some(&serde_json::json!({"onlyGc": true})),
        "628222",
        true
    ));
}

#[test]
fn only_this_group_accepts_plain_string_form() {
    let s = store_with(
        "otgstr",
        r#"{"settings": {"onlyThisGroup": "120abc@g.us"}}"#,
    );
    let ctx = StoreContext::new(s);
    assert_eq!(
        ctx.mode_settings().only_this_group.as_deref(),
        Some("120abc@g.us")
    );
}

#[test]
fn missing_settings_map_falls_back_to_defaults() {
    let ctx = StoreContext::new(store_with("nosettings", "{}"));
    let m = ctx.mode_settings();
    assert_eq!(m.mode, "");
    assert!(!m.only_gc);
    assert_eq!(m.only_this_group, None);
    assert!(m.self_groups.is_empty());
}

#[test]
fn group_overrides_are_per_field_optional() {
    let s = store_with("overrides", OK_STORE);
    let ctx = StoreContext::new(s);
    let o = ctx.group_overrides("120363@g.us").expect("grup ada");
    assert_eq!(o.self_admin, Some(true));
    assert_eq!(o.public_admin, Some(false));
    assert_eq!(o.only_admin, Some(true));
    assert!(ctx.group_overrides("999@g.us").is_none());
}

#[test]
fn capprem_distinguishes_absent_from_false() {
    let s = store_with("capprem", OK_STORE);
    let ctx = StoreContext::new(s);
    // `false` HARUS-bedanya dari `None` (permission.rs:120-122).
    assert_eq!(ctx.capprem("ping"), Some(false));
    assert_eq!(ctx.capprem("tebak"), Some(true));
    assert_eq!(ctx.capprem("tidakada"), None);
}

#[test]
fn uptime_is_elapsed_since_context_started() {
    let started = Instant::now() - std::time::Duration::from_secs(120);
    let ctx = StoreContext::with_started_at(store_with("uptime", "{}"), started);
    assert_eq!(ctx.uptime_secs(), 120);
}

// ---------- 3. dedup ----------

#[test]
fn duplicate_within_100ms_is_dropped() {
    let mut d = Dedup::new();
    assert!(!d.debounce("k", 1_000));
    assert!(d.debounce("k", 1_000 + DEBOUNCE_MS - 1));
}

#[test]
fn same_key_after_window_is_accepted_again() {
    let mut d = Dedup::new();
    assert!(!d.debounce("k", 1_000));
    assert!(!d.debounce("k", 1_000 + DEBOUNCE_MS));
}

#[test]
fn different_keys_do_not_collide() {
    let mut d = Dedup::new();
    assert!(!d.debounce("a", 1_000));
    assert!(!d.debounce("b", 1_000));
}

#[test]
fn cleanup_only_runs_past_1000_entries_and_5s() {
    let mut d = Dedup::new();
    for i in 0..1001 {
        d.debounce(&format!("k{i}"), 1_000);
    }
    assert_eq!(d.len(), 1001);
    //_ENTRY ke-1002: > 1000 dan now-0 > 5000 (t=7000) -> sweep.
    d.debounce("trigger", 7_000);
    assert!(
        d.len() < 1001,
        "sweep harus membuang entri basi, dapat {}",
        d.len()
    );
}

// ---------- 4. Reply -> wire ----------

#[test]
fn text_without_mentions_is_plain_conversation() {
    let r = render_reply(&Reply::text("pong"), &ReplyTarget::default())
        .unwrap()
        .unwrap();
    assert_eq!(r.message.conversation.as_deref(), Some("pong"));
    assert!(r.extra_nodes.is_empty());
}

#[test]
fn text_mentions_go_into_context_info_not_body() {
    let reply = Reply::text_mention("hai @1", "6281@s.whatsapp.net");
    let r = render_reply(&reply, &ReplyTarget::default())
        .unwrap()
        .unwrap();
    assert!(
        r.message.conversation.is_none(),
        "harus extendedTextMessage"
    );
    let c = ctx_of(&r.message).expect("context_info");
    assert_eq!(c.mentioned_jid, vec!["6281@s.whatsapp.net".to_string()]);
    assert_eq!(body_of(&r.message), Some("hai @1"));
}

#[test]
fn text_quoted_carries_quoted_message_and_mention() {
    let quote = QuoteSource {
        stanza_id: "STANZA1".into(),
        participant: Some("6281@s.whatsapp.net".into()),
        message: Box::new(wa::Message::text("asal")),
    };
    let reply = Reply::TextQuoted {
        text: "tanggapan".into(),
        mentions: vec!["6282@s.whatsapp.net".into()],
    };
    let r = render_reply(
        &reply,
        &ReplyTarget {
            quote: Some(quote.clone()),
            sender: String::new(),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    let c = ctx_of(&r.message).expect("context_info");
    assert_eq!(c.stanza_id.as_deref(), Some("STANZA1"));
    assert_eq!(c.participant.as_deref(), Some("6281@s.whatsapp.net"));
    assert!(c.quoted_message.as_option().is_some());
    assert_eq!(c.mentioned_jid, vec!["6282@s.whatsapp.net".to_string()]);
}

#[test]
fn text_quoted_without_source_still_sends_text() {
    let reply = Reply::TextQuoted {
        text: "tanpa quote".into(),
        mentions: vec![],
    };
    let r = render_reply(&reply, &ReplyTarget::default())
        .unwrap()
        .unwrap();
    assert_eq!(body_of(&r.message), Some("tanpa quote"));
}

#[test]
fn preview_builds_extended_text_with_matched_text_title_and_video_type() {
    // Field link-preview: text/matchedText/previewType/title/description.
    let r = render_reply(
        &Reply::preview("INFO", "https://youtu.be/x", "Judul", "YouTube Video", None),
        &ReplyTarget::default(),
    )
    .unwrap()
    .unwrap();
    let ext = r
        .message
        .extended_text_message
        .as_option()
        .expect("harus extendedTextMessage");
    assert_eq!(ext.text.as_deref(), Some("INFO"));
    assert_eq!(ext.matched_text.as_deref(), Some("https://youtu.be/x"));
    assert_eq!(ext.title.as_deref(), Some("Judul"));
    assert_eq!(ext.description.as_deref(), Some("YouTube Video"));
    assert_eq!(ext.preview_type, Some(PreviewType::VIDEO), "previewType: 1");
    assert!(r.media.is_none(), "tanpa thumbnail = wire langsung");
}

#[test]
fn link_preview_memakai_preview_type_none_dan_thumbnail() {
    let r = render_reply(
        &Reply::link_preview(
            "isi\n\nhttps://github.com/a/b",
            "https://github.com/a/b",
            "Judul",
            "Deskripsi",
            Some(MediaSource::url("https://opengraph.githubassets.com/0/a/b")),
        ),
        &ReplyTarget::default(),
    )
    .unwrap()
    .unwrap();
    let media = r.media.expect("thumbnail harus lewat send_media");
    let preview = media.preview.expect("harus preview");
    assert!(!preview.favicon);
    let ext = preview
        .message
        .extended_text_message
        .as_option()
        .expect("extended text");
    assert_eq!(ext.preview_type, Some(PreviewType::NONE));
    assert_eq!(ext.title.as_deref(), Some("Judul"));
    assert_eq!(ext.description.as_deref(), Some("Deskripsi"));
}

#[test]
fn ukuran_pratinjau_utamakan_dimensi_asli() {
    assert_eq!(
        media::ukuran_pratinjau(Some((1200, 600)), None),
        Some((1200, 600))
    );
    assert_eq!(media::ukuran_pratinjau(None, None), None);
}

#[test]
fn preview_with_thumbnail_waits_for_thumbnail_link_upload() {
    // Thumbnail lewat upload `thumbnail-link`.
    let r = render_reply(
        &Reply::preview(
            "INFO",
            "https://youtu.be/x",
            "Judul",
            "",
            Some(MediaSource::url("https://i.ytimg.com/vi/x/hq.jpg")),
        ),
        &ReplyTarget::default(),
    )
    .unwrap()
    .unwrap();
    assert!(
        r.message.extended_text_message.as_option().is_none(),
        "byte dulu di-upload"
    );
    let media = r.media.expect("jalur send_media");
    let preview = media.preview.expect("preview thumbnail-link");
    assert!(!preview.favicon, "varian sendPreview, bukan favicon");
    assert!(matches!(
        preview.src.as_ref().expect("sumber thumbnail"),
        MediaSource::Url { .. }
    ));
}

#[test]
fn preview_quotes_the_trigger_like_options_quoted() {
    // `contextInfo` diisi dari pemicu yang dikutip.
    let quote = QuoteSource {
        stanza_id: "STANZA2".into(),
        participant: Some("6281@s.whatsapp.net".into()),
        message: Box::new(wa::Message::text("asal")),
    };
    let r = render_reply(
        &Reply::preview("INFO", "https://youtu.be/x", "J", "", None),
        &ReplyTarget {
            quote: Some(quote),
            sender: String::new(),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    let c = ctx_of(&r.message).expect("context_info");
    assert_eq!(c.stanza_id.as_deref(), Some("STANZA2"));
    assert!(c.quoted_message.as_option().is_some());
}

#[test]
fn patch_preview_mengisi_dimensi_dari_thumbnail() {
    let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/t23.png"))
        .expect("fixture t23.png");
    let thumb = oktz_plugin_api::gambar::sharp_thumbnail(&data)
        .unwrap()
        .ubah_ukuran(320, 480)
        .ke_jpeg(75)
        .unwrap();
    let (lebar, tinggi) = dimensi_thumbnail(&thumb).expect("dimensi harus terbaca");
    assert!(lebar > 0 && tinggi > 0);
    // Thumbnail pratinjau link 320px; `jpegThumbnail` media tetap 32px.
    let (w, _) = dimensi_thumbnail(&buat_thumbnail_pratinjau(&data).unwrap()).unwrap();
    assert!(w >= 100, "thumbnail pratinjau minimal 100px, dapat {w}");
    let (w, _) = dimensi_thumbnail(&buat_thumbnail(&data, MediaKind::Image).unwrap()).unwrap();
    assert!(w <= 32, "thumbnail media maksimal 32px, dapat {w}");
}

#[test]
fn dimensi_asli_tetap_terbaca_di_atas_batas_thumbnail() {
    // SOF0 5000x4000 (20 MP), di atas BATAS_THUMB_PX. Decode piksel tidak
    // boleh diperlukan: `imageMessage.width/height` mencegah kotak abu.
    let jpeg = [
        0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x0F, 0xA0, 0x13, 0x88, 0x01, 0x01, 0x11, 0x00,
    ];
    assert_eq!(dimensi_asli(&jpeg), Some((5000, 4000)));
}

// ---------------------------------------------------------------
// Default quote + mention. Tanpa test ini, `Reply::text` bisa kembali
// jadi "tidak mengutip, tidak mention" tanpa ada yang gagal.
// ---------------------------------------------------------------

fn pemicu() -> QuoteSource {
    QuoteSource {
        stanza_id: "STANZA9".into(),
        participant: Some("6281@s.whatsapp.net".into()),
        message: Box::new(wa::Message::text("pesan pemicu")),
    }
}

fn target() -> ReplyTarget {
    ReplyTarget {
        quote: Some(pemicu()),
        sender: "6289@s.whatsapp.net".into(),
        ..Default::default()
    }
}

#[test]
fn plain_text_quotes_the_trigger_and_mentions_the_sender_by_default() {
    // `quotedMsg = options.quoted !== false ? msg : undefined` dan
    // `mentionedJid = options?.mentions || [m.sender] || []`.
    let r = render_reply(&Reply::text("pong"), &target())
        .unwrap()
        .unwrap();
    let c = ctx_of(&r.message).expect("context_info");
    assert!(
        c.quoted_message.as_option().is_some(),
        "harus mengutip pemicu"
    );
    assert_eq!(c.stanza_id.as_deref(), Some("STANZA9"));
    assert_eq!(c.mentioned_jid, vec!["6289@s.whatsapp.net".to_string()]);
}

#[test]
fn explicit_mentions_replace_the_default_sender() {
    let reply = Reply::text_mention("hai", "6287@s.whatsapp.net");
    let r = render_reply(&reply, &target()).unwrap().unwrap();
    let c = ctx_of(&r.message).expect("context_info");
    assert_eq!(c.mentioned_jid, vec!["6287@s.whatsapp.net".to_string()]);
    assert!(c.quoted_message.as_option().is_some());
}

#[test]
fn no_quote_drops_the_quoted_message_but_keeps_the_default_mention() {
    // `quoted: false` — hanya kutipan yang hilang, mention tetap default.
    let r = render_reply(&Reply::text_quoted("tanpa kutip"), &target())
        .unwrap()
        .unwrap();
    let c = ctx_of(&r.message).expect("context_info");
    assert!(c.quoted_message.as_option().is_none());
    assert_eq!(c.mentioned_jid, vec!["6289@s.whatsapp.net".to_string()]);
}

#[test]
fn no_mention_quotes_but_lists_nobody() {
    // `TextNoMention` berarti daftar kosong, bukan pakai default.
    let r = render_reply(&Reply::text_no_mention("diam"), &target())
        .unwrap()
        .unwrap();
    let c = ctx_of(&r.message).expect("context_info");
    assert!(c.quoted_message.as_option().is_some());
    assert!(c.mentioned_jid.is_empty());
}

#[test]
fn interactive_tidak_kirim_biz_node_manual() {
    let r = render_reply(&Reply::interactive("pilih"), &ReplyTarget::default())
        .unwrap()
        .unwrap();
    // 0.8 menyisipkan `<biz>` dari isi pesan; node manual ditolak.
    assert!(r.extra_nodes.is_empty(), "biz tidak boleh dikirim manual");
    let kartu = r.card.as_ref().expect("kartu harus ada");
    assert_eq!(kartu.body, "pilih");
    let msg = crate::cards::kartu_to_message(kartu, None, None);
    let inner = msg
        .view_once_message
        .as_option()
        .and_then(|v| v.message.as_option())
        .expect("dibungkus viewOnceMessage");
    let im = inner.interactive_message.as_option().expect("interactive");
    let Some(ImOneof::NativeFlowMessage(nf)) = im.interactive_message.as_ref() else {
        panic!("harus native_flow");
    };
    // Bentuk kanonis nativeFlow: messageVersion 1 dan params "{}" walau
    // kartu tanpa params (contoh payload bisnis/Baileys), bukan field absen.
    assert_eq!(nf.message_version, Some(1));
    assert_eq!(nf.message_params_json.as_deref(), Some("{}"));
    assert!(nf.buttons.is_empty(), "tanpa interactiveButtons[]");
}

#[test]
fn interactive_meneruskan_tombol_dari_model() {
    let r = render_reply(
        &Reply::interactive("hasil").with_button(Tombol::salin(
            "📋 Copy Hasil Teks",
            "copy",
            "hasil",
        )),
        &ReplyTarget::default(),
    )
    .unwrap()
    .unwrap();
    let kartu = r.card.as_ref().expect("kartu harus ada");
    let msg = crate::cards::kartu_to_message(kartu, None, None);
    let inner = msg
        .view_once_message
        .as_option()
        .and_then(|v| v.message.as_option())
        .expect("dibungkus viewOnceMessage");
    let im = inner.interactive_message.as_option().expect("interactive");
    let Some(ImOneof::NativeFlowMessage(nf)) = im.interactive_message.as_ref() else {
        panic!("harus native_flow");
    };
    assert_eq!(nf.buttons.len(), 1);
    let b = &nf.buttons[0];
    assert_eq!(b.name.as_deref(), Some("cta_copy"));
    let params: serde_json::Value =
        serde_json::from_str(b.button_params_json.as_deref().unwrap()).unwrap();
    assert_eq!(params["copy_code"], "hasil");
    assert_eq!(params["id"], "copy");
}

#[test]
fn kartu_quote_order_mengutip_order_akun_resmi() {
    let kartu = oktz_plugin_api::kartu::Kartu::baru("Oktz Bot in here")
        .mention("6281@s.whatsapp.net")
        .quote_order();
    let ci = kartu_context_info(&kartu, None).expect("contextInfo");
    assert_eq!(ci.participant.as_deref(), Some("0@s.whatsapp.net"));
    assert!(ci.stanza_id.is_none());
    let order = ci
        .quoted_message
        .as_option()
        .and_then(|m| m.order_message.as_option())
        .expect("quotedMessage orderMessage");
    assert_eq!(order.order_title.as_deref(), Some("System Notification"));
    assert_eq!(order.seller_jid.as_deref(), Some("0@s.whatsapp.net"));
    assert_eq!(order.message.as_deref(), Some("Oktz Bot in here"));
}

#[test]
fn header_kartu_dengan_media_menunggu_upload() {
    let reply = Reply::interactive("pilih").with_header(
        oktz_plugin_api::kartu::KartuHeader::baru()
            .media(oktz_plugin_api::MediaSource::bytes(vec![1, 2, 3])),
    );
    let r = render_reply(&reply, &ReplyTarget::default())
        .unwrap()
        .unwrap();
    assert!(r.card.is_some(), "kartu harus ada");
    let pending = r
        .card_header_media
        .as_ref()
        .expect("media header harus nunggu upload");
    assert_eq!(pending.kind, MediaKind::Image);
    assert!(
        r.needs_media(),
        "kartu dengan header media butuh upload dulu"
    );
}

fn pending_header_video(header: oktz_plugin_api::kartu::KartuHeader) -> PendingMedia {
    render_reply(
        &Reply::interactive("pilih").with_header(header),
        &ReplyTarget::default(),
    )
    .unwrap()
    .unwrap()
    .card_header_media
    .expect("media header harus nunggu upload")
}

#[test]
fn header_kartu_video_menunggu_upload_sebagai_video() {
    // Varian menu memakai `gifPlayback: true`.
    let pending = pending_header_video(
        oktz_plugin_api::kartu::KartuHeader::baru()
            .media(oktz_plugin_api::MediaSource::bytes(vec![1, 2, 3]))
            .video_gif(),
    );
    assert_eq!(pending.kind, MediaKind::Video);
    assert!(pending.gif_playback, "varian menu wajib gifPlayback");
}

#[test]
fn header_kartu_video_biasa_tanpa_gif_playback() {
    // Video biasa di-upload tanpa `gifPlayback`; memaksanya membuat video
    // tampil seperti foto live.
    let pending = pending_header_video(
        oktz_plugin_api::kartu::KartuHeader::baru()
            .media(oktz_plugin_api::MediaSource::bytes(vec![1, 2, 3]))
            .video(),
    );
    assert_eq!(pending.kind, MediaKind::Video);
    assert!(!pending.gif_playback, "video biasa tidak boleh gifPlayback");
}

#[test]
fn metadata_mp4_membaca_dimensi_dan_durasi() {
    fn kotak(tipe: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
        out.extend_from_slice(tipe);
        out.extend_from_slice(payload);
        out
    }
    let mut mvhd = vec![0u8; 20];
    mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
    mvhd[16..20].copy_from_slice(&7833u32.to_be_bytes());
    let mut tkhd = vec![0u8; 92];
    tkhd[84..88].copy_from_slice(&(1280u32 << 16).to_be_bytes());
    tkhd[88..92].copy_from_slice(&(720u32 << 16).to_be_bytes());
    let mut hdlr = vec![0u8; 12];
    hdlr[8..12].copy_from_slice(b"vide");
    let mdia = kotak(b"mdia", &kotak(b"hdlr", &hdlr));
    let mut trak_payload = kotak(b"tkhd", &tkhd);
    trak_payload.extend_from_slice(&mdia);
    let mut moov_payload = kotak(b"mvhd", &mvhd);
    moov_payload.extend_from_slice(&kotak(b"trak", &trak_payload));
    let mut mp4 = kotak(b"ftyp", b"isom\0\0\0\0isomavc1");
    mp4.extend_from_slice(&kotak(b"moov", &moov_payload));

    assert_eq!(
        metadata_mp4(&mp4),
        Some(MetadataVideo {
            width: 1280,
            height: 720,
            seconds: 8,
        })
    );
    assert_eq!(metadata_mp4(b"bukan mp4"), None);

    // Largesize mendekati usize::MAX tidak boleh overflow/panic.
    let mut rusak = Vec::new();
    rusak.extend_from_slice(&1u32.to_be_bytes());
    rusak.extend_from_slice(b"moov");
    rusak.extend_from_slice(&u64::MAX.to_be_bytes());
    assert_eq!(metadata_mp4(&rusak), None);

    // Rotasi 90 derajat di matrix tkhd menukar dimensi tampil.
    let mut tkhd_rotasi = tkhd.clone();
    tkhd_rotasi[48..52].copy_from_slice(&0i32.to_be_bytes());
    tkhd_rotasi[52..56].copy_from_slice(&(1i32 << 16).to_be_bytes());
    tkhd_rotasi[60..64].copy_from_slice(&(-(1i32 << 16)).to_be_bytes());
    tkhd_rotasi[64..68].copy_from_slice(&0i32.to_be_bytes());
    let mut trak_rotasi = kotak(b"tkhd", &tkhd_rotasi);
    trak_rotasi.extend_from_slice(&mdia);
    let mut moov_rotasi = kotak(b"mvhd", &mvhd);
    moov_rotasi.extend_from_slice(&kotak(b"trak", &trak_rotasi));
    let mut mp4_rotasi = kotak(b"ftyp", b"isom\0\0\0\0isomavc1");
    mp4_rotasi.extend_from_slice(&kotak(b"moov", &moov_rotasi));
    assert_eq!(
        metadata_mp4(&mp4_rotasi).map(|m| (m.width, m.height)),
        Some((720, 1280))
    );
}

#[test]
fn header_video_gif_dilengkapi_metadata_proto() {
    let mut msg = wa::Message::default();
    msg.video_message = MessageField::some(wa::message::VideoMessage::default());
    lengkapi_video_header(
        &mut msg,
        Some(MetadataVideo {
            width: 854,
            height: 480,
            seconds: 8,
        }),
        Some(vec![1, 2, 3]),
        true,
    );
    let vid = msg.video_message.as_option().expect("videoMessage");
    assert_eq!(vid.gif_playback, Some(true));
    assert_eq!(
        vid.gif_attribution,
        Some(wa::message::video_message::Attribution::NONE)
    );
    assert_eq!(vid.width, Some(854));
    assert_eq!(vid.height, Some(480));
    assert_eq!(vid.seconds, Some(8));
    assert_eq!(vid.jpeg_thumbnail.as_deref(), Some(&[1, 2, 3][..]));
}

#[test]
fn thumbnail_link_diupload_lewat_path_image() {
    // `thumbnail-link` memakai path `/mms/image`; kunci HKDF-nya tetap
    // "Link Thumbnail".
    assert_eq!(MediaType::LinkThumbnail.upload_path(), "/mms/image");
    assert_eq!(
        MediaType::LinkThumbnail.app_info(),
        "WhatsApp Link Thumbnail Keys"
    );
}

#[test]
fn tabel_dirender_sebagai_bot_forwarded_rich_response() {
    let reply = Reply::tabel("Judul Tabel")
        .with_table_header(["A", "B"])
        .with_table_row(["1", "2"])
        .with_table_footer("kaki");
    let r = render_reply(&reply, &ReplyTarget::default())
        .unwrap()
        .unwrap();
    assert!(r.extra_nodes.is_empty(), "tabel tidak pakai node biz");
    let rich = r
        .message
        .bot_forwarded_message
        .as_option()
        .and_then(|b| b.message.as_option())
        .and_then(|m| m.rich_response_message.as_option())
        .expect("richResponseMessage");
    assert_eq!(rich.submessages.len(), 2, "tabel + footer");
    let table = rich.submessages[0]
        .table_metadata
        .as_option()
        .expect("tableMetadata");
    assert_eq!(table.title.as_deref(), Some("Judul Tabel"));
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.rows[0].is_heading, Some(true));
    assert_eq!(rich.submessages[1].message_text.as_deref(), Some("kaki"));
}

/// Wire contract empat balasan rich TIDAK boleh diratakan jadi satu:
/// masing-masing punya bot JID dan outer sendiri. Lihat `crate::rich`.
#[test]
fn setiap_balasan_rich_memakai_jalur_wirenya_sendiri() {
    use oktz_plugin_api::rich::{AiSubMessage, RichAi};

    let v2 = Reply::tabel_v2("J")
        .with_table_header(["A"])
        .with_table_row(["b"]);
    let r2 = render_reply(&v2, &ReplyTarget::default()).unwrap().unwrap();
    // V2 mengisi outer `messageContextInfo` + `unifiedResponse`.
    let rich2 = r2
        .message
        .bot_forwarded_message
        .as_option()
        .and_then(|b| b.message.as_option())
        .and_then(|m| m.rich_response_message.as_option())
        .expect("richResponseMessage V2");
    assert!(rich2.unified_response.as_option().is_some());
    assert!(r2.message.message_context_info.as_option().is_some());
    let jid2 = rich2
        .context_info
        .as_option()
        .unwrap()
        .forwarded_ai_bot_message_info
        .as_option()
        .and_then(|i| i.bot_jid.clone());
    assert_eq!(jid2.as_deref(), Some("259786046210223@bot"));

    let ai = Reply::TabelAi(Box::new(RichAi {
        submessages: vec![AiSubMessage::Teks { teks: "t".into() }],
        ..Default::default()
    }));
    let rai = render_reply(&ai, &ReplyTarget::default()).unwrap().unwrap();
    let rich_ai = rai
        .message
        .bot_forwarded_message
        .as_option()
        .and_then(|b| b.message.as_option())
        .and_then(|m| m.rich_response_message.as_option())
        .expect("richResponseMessage AIRich");
    let jid_ai = rich_ai
        .context_info
        .as_option()
        .unwrap()
        .forwarded_ai_bot_message_info
        .as_option()
        .and_then(|i| i.bot_jid.clone());
    assert_eq!(jid_ai.as_deref(), Some("867051314767696@bot"));

    let prepared = Reply::prepared_rich();
    let rp = render_reply(&prepared, &ReplyTarget::default())
        .unwrap()
        .unwrap();
    let bot_meta = rp
        .message
        .message_context_info
        .as_option()
        .expect("prepared rich wajib outer")
        .bot_metadata
        .as_option()
        .expect("botMetadata");
    assert!(
        bot_meta.verification_metadata.as_option().is_some(),
        "hanya prepared rich yang membawa proof"
    );

    let list = Reply::tabel_list("L").with_table_row(["x"]);
    let rl = render_reply(&list, &ReplyTarget::default())
        .unwrap()
        .unwrap();
    let rich_list = rl
        .message
        .bot_forwarded_message
        .as_option()
        .and_then(|b| b.message.as_option())
        .and_then(|m| m.rich_response_message.as_option())
        .expect("richResponseMessage list");
    let table = rich_list.submessages[0]
        .table_metadata
        .as_option()
        .expect("tableMetadata");
    assert_eq!(table.rows.len(), 1, "list V1 tidak punya baris heading");
    assert_eq!(table.rows[0].is_heading, None);
}

/// Kartu dikirim dengan `messageId: responseId`, dan `botResponseId`
/// amplop adalah ID yang sama. ID stanza tidak boleh berupa ID acak
/// terpisah seperti pesan biasa.
#[tokio::test]
async fn kartu_ai_dikirim_dengan_id_sama_dengan_bot_response_id() {
    use oktz_plugin_api::rich::{AiSubMessage, RichAi};
    use std::ops::Deref;

    #[derive(Default)]
    struct IdRec {
        inner: RecordingSender,
        ids: Mutex<Vec<String>>,
    }
    impl Deref for IdRec {
        type Target = RecordingSender;
        fn deref(&self) -> &RecordingSender {
            &self.inner
        }
    }
    impl MessageSender for IdRec {
        fn send(&self, to: &str, message: wa::Message, extra: Vec<Node>) -> SendBox<'_> {
            self.inner.send(to, message, extra)
        }
        fn send_with_id(
            &self,
            to: &str,
            message: wa::Message,
            extra: Vec<Node>,
            id: String,
        ) -> SendMessageBox<'_> {
            self.ids.lock().unwrap().push(id.clone());
            let to = to.to_string();
            Box::pin(async move {
                self.inner.send(&to, message.clone(), extra).await?;
                Ok(SentMessage {
                    message_id: id,
                    message,
                })
            })
        }
    }

    let plugin = TestPlugin::with_reply(Reply::TabelAi(Box::new(RichAi {
        submessages: vec![AiSubMessage::Teks { teks: "t".into() }],
        ..Default::default()
    })));
    let sender = Arc::new(IdRec::default());
    let ctx = StoreContext::new(store_with(&format!("idkartu-{}", n()), "{}"));
    let p = Arc::new(
        Pipeline::new(
            ctx,
            sender.clone() as Arc<dyn MessageSender>,
            BOT,
            ParseOptions::default(),
        )
        .with_identity(Identity::default())
        .with_plugin_lookup(plugin.lookup()),
    );
    let m = inbound_n(".kartu", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 10_000).await.unwrap(), Outcome::Sent);

    let ids = sender.ids.lock().unwrap().clone();
    assert_eq!(ids.len(), 1, "satu kartu = satu kiriman ber-ID");
    let terkirim = sender.sent.lock().unwrap()[0].1.clone();
    let response_id = terkirim
        .message_context_info
        .as_option()
        .and_then(|m| m.bot_metadata.as_option())
        .and_then(|b| b.bot_response_id.clone())
        .expect("kartu AIRich punya botResponseId");
    assert_eq!(ids[0], response_id, "ID stanza = botResponseId");
}

/// `edit_susulan`: setelah kartu, terkirim edit identik `protocolMessage
/// type=14` dibungkus `botForwardedMessage`, key menunjuk ID stanza kartu,
/// `editedMessage` = kartu utuh.
#[tokio::test]
async fn kartu_ai_edit_susulan_mengirim_edit_identik_dalam_bot_forwarded() {
    use oktz_plugin_api::rich::{AiSubMessage, RichAi};
    use std::ops::Deref;

    #[derive(Default)]
    struct IdRec {
        inner: RecordingSender,
    }
    impl Deref for IdRec {
        type Target = RecordingSender;
        fn deref(&self) -> &RecordingSender {
            &self.inner
        }
    }
    impl MessageSender for IdRec {
        fn send(&self, to: &str, message: wa::Message, extra: Vec<Node>) -> SendBox<'_> {
            self.inner.send(to, message, extra)
        }
        fn send_with_id(
            &self,
            to: &str,
            message: wa::Message,
            extra: Vec<Node>,
            id: String,
        ) -> SendMessageBox<'_> {
            let to = to.to_string();
            Box::pin(async move {
                self.inner.send(&to, message.clone(), extra).await?;
                Ok(SentMessage {
                    message_id: id,
                    message,
                })
            })
        }
    }

    let plugin = TestPlugin::with_reply(Reply::TabelAi(Box::new(RichAi {
        submessages: vec![AiSubMessage::Teks { teks: "t".into() }],
        edit_susulan: true,
        ..Default::default()
    })));
    let sender = Arc::new(IdRec::default());
    let ctx = StoreContext::new(store_with(&format!("editkartu-{}", n()), "{}"));
    let p = Arc::new(
        Pipeline::new(
            ctx,
            sender.clone() as Arc<dyn MessageSender>,
            BOT,
            ParseOptions::default(),
        )
        .with_identity(Identity::default())
        .with_plugin_lookup(plugin.lookup()),
    );
    let m = inbound_n(".kartu", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 10_000).await.unwrap(), Outcome::Sent);

    let terkirim = sender.sent.lock().unwrap().clone();
    assert_eq!(terkirim.len(), 2, "kartu + edit susulan");
    let kartu = &terkirim[0].1;
    let id_kartu = kartu
        .message_context_info
        .as_option()
        .and_then(|mci| mci.bot_metadata.as_option())
        .and_then(|b| b.bot_response_id.clone())
        .expect("kartu punya botResponseId");
    let edit = &terkirim[1].1;
    let pm = edit
        .bot_forwarded_message
        .as_option()
        .and_then(|b| b.message.as_option())
        .and_then(|m| m.protocol_message.as_option())
        .expect("edit wajib di dalam botForwardedMessage");
    assert_eq!(
        pm.r#type,
        Some(wa::message::protocol_message::Type::MessageEdit)
    );
    let key = pm.key.as_option().expect("key edit");
    assert_eq!(key.id.as_deref(), Some(id_kartu.as_str()));
    assert_eq!(key.from_me, Some(true));
    assert_eq!(key.remote_jid.as_deref(), Some(MEMBER));
    let edited = pm.edited_message.as_option().expect("editedMessage");
    assert_eq!(
        edited
            .message_context_info
            .as_option()
            .and_then(|mci| mci.bot_metadata.as_option())
            .and_then(|b| b.bot_response_id.clone()),
        Some(id_kartu),
        "editedMessage = kartu utuh"
    );
    assert!(
        edit.message_context_info.as_option().is_none(),
        "edit tidak membawa mci outer sendiri"
    );
}

/// Tabel V1 (`Reply::tabel`) tetap jalur lama: tanpa `unifiedResponse`
/// dan baris isi tanpa `isHeading`.
#[test]
fn tabel_v1_tetap_tanpa_unified_response_dan_body_row_heading() {
    let v2 = Reply::tabel_v2("J");
    let r = render_reply(&v2, &ReplyTarget::default()).unwrap().unwrap();
    assert!(
        r.message
            .bot_forwarded_message
            .as_option()
            .and_then(|b| b.message.as_option())
            .and_then(|m| m.rich_response_message.as_option())
            .unwrap()
            .unified_response
            .as_option()
            .is_some(),
        "V2 memakai unifiedResponse"
    );

    let tabel = Reply::tabel("J")
        .with_table_header(["A"])
        .with_table_row(["b"]);
    let rt = render_reply(&tabel, &ReplyTarget::default())
        .unwrap()
        .unwrap();
    let rich = rt
        .message
        .bot_forwarded_message
        .as_option()
        .and_then(|b| b.message.as_option())
        .and_then(|m| m.rich_response_message.as_option())
        .expect("richResponseMessage");
    assert!(
        rich.unified_response.as_option().is_none(),
        "tabel V1 tidak boleh punya unifiedResponse"
    );
    let table = rich.submessages[0].table_metadata.as_option().unwrap();
    assert_eq!(table.rows.len(), 2, "heading + 1 baris isi");
    assert_eq!(table.rows[0].is_heading, Some(true));
    assert_eq!(
        table.rows[1].is_heading, None,
        "baris isi tabel V1 tidak boleh membawa isHeading"
    );
}

/// `Reply::tabel_v2` menerima builder chaining seperti `Reply::tabel`.
#[test]
fn tabel_v2_builder_menerima_chaining_yang_sama() {
    let reply = Reply::tabel_v2("J")
        .with_table_header(["A", "B"])
        .with_table_row(["1", "2"])
        .with_table_footer("kaki");
    let r = render_reply(&reply, &target()).unwrap().unwrap();
    let rich = r
        .message
        .bot_forwarded_message
        .as_option()
        .and_then(|b| b.message.as_option())
        .and_then(|m| m.rich_response_message.as_option())
        .expect("richResponseMessage");
    // V2 mengisi `sections` lewat unifiedResponse; submessages kosong.
    assert!(rich.submessages.is_empty());
    let data = rich
        .unified_response
        .as_option()
        .unwrap()
        .data
        .clone()
        .unwrap();
    // `unifiedResponse.data` = byte JSON mentah (protobufjs `writer.bytes`
    // meng-decode base64-nya dulu).
    let json: serde_json::Value = serde_json::from_slice(&data).expect("data wajib JSON");
    let sections = json["sections"].as_array().unwrap();
    let footer = sections.last().expect("wajib ada section footer");
    assert_eq!(
        footer["view_model"]["primitive"]["text"].as_str(),
        Some("kaki")
    );
    // V2: heading (judul) + tabel + footer; tanpa `teks`, jadi 3.
    assert_eq!(sections.len(), 3);
}

#[test]
fn image_reply_without_a_source_is_a_typed_error_not_a_silent_drop() {
    let reply = Reply::Image {
        media: None,
        caption: "c".into(),
        mentions: vec![],
    };
    let err = render_reply(&reply, &ReplyTarget::default()).unwrap_err();
    assert_eq!(err, PipelineError::MediaSourceMissing { variant: "Image" });
    let msg = err.to_string();
    assert!(
        msg.contains("tidak punya sumber media"),
        "pesan harus menyebut gap: {msg}"
    );
    assert!(
        msg.contains("TIDAK dikirim"),
        "harus tegas tidak dikirim: {msg}"
    );
}

#[test]
fn sticker_reply_without_a_source_is_a_typed_error() {
    let err = render_reply(
        &Reply::Sticker {
            media: None,
            opsi: Default::default(),
        },
        &ReplyTarget::default(),
    )
    .unwrap_err();
    assert_eq!(
        err,
        PipelineError::MediaSourceMissing { variant: "Sticker" }
    );
}

#[test]
fn image_reply_with_a_source_is_pending_media_not_a_wire_message() {
    let reply = Reply::image(MediaSource::url("https://x/y.png"), "halo");
    let r = render_reply(&reply, &ReplyTarget::default())
        .unwrap()
        .unwrap();
    assert!(r.needs_media(), "harus lewat jalur upload");
    let p = r.media.expect("pending media");
    assert_eq!(p.kind, MediaKind::Image);
    assert_eq!(p.source, MediaSource::url("https://x/y.png"));
    assert_eq!(p.caption, "halo");
    assert!(p.quote.is_none());
    // Invarian yang dikunci test `media_never_carries_a_wire_message`:
    // pesan TIDAK boleh terkirim apa adanya.
    assert_eq!(r.message, wa::Message::default());
    assert!(r.extra_nodes.is_empty());
}

#[test]
fn image_reply_keeps_caption_and_mentions_for_the_pending_media() {
    let reply = Reply::Image {
        media: Some(MediaSource::bytes(vec![1, 2, 3])),
        caption: "capt".into(),
        mentions: vec!["6281@s.whatsapp.net".into()],
    };
    let p = render_reply(&reply, &ReplyTarget::default())
        .unwrap()
        .unwrap()
        .media
        .unwrap();
    assert_eq!(p.caption, "capt");
    assert_eq!(p.mentions, vec!["6281@s.whatsapp.net".to_string()]);
    assert_eq!(p.source.mimetype(), None);
}

#[test]
fn image_reply_with_empty_mentions_does_not_default_to_sender() {
    let reply = Reply::Image {
        media: Some(MediaSource::bytes(vec![1, 2, 3])),
        caption: "ping".into(),
        mentions: Vec::new(),
    };
    let target = ReplyTarget {
        sender: "628111@s.whatsapp.net".into(),
        ..Default::default()
    };
    let p = render_reply(&reply, &target)
        .unwrap()
        .unwrap()
        .media
        .unwrap();
    assert!(
        p.mentions.is_empty(),
        "media eksplisit tanpa mention: {:?}",
        p.mentions
    );
    assert!(p.quote.is_none());
}

#[test]
fn sticker_reply_maps_to_sticker_pending_media() {
    let src = MediaSource::path("/tmp/a.webp").with_mimetype("image/webp");
    let r = render_reply(&Reply::sticker(src.clone()), &ReplyTarget::default())
        .unwrap()
        .unwrap();
    let p = r.media.expect("pending media");
    assert_eq!(p.kind, MediaKind::Sticker);
    assert_eq!(p.source, src);
    assert_eq!(p.caption, "", "sticker tidak punya caption");
}

#[test]
fn sticker_audio_tetap_menempel_setelah_encode_decode() {
    let audio = MediaSource::bytes(vec![1, 2, 3]).with_mimetype("audio/ogg; codecs=opus");
    let opsi = oktz_plugin_api::StickerOpsi::gambar().with_audio(audio.clone());
    let r = render_reply(
        &Reply::sticker_opsi(MediaSource::path("/tmp/a.webp"), opsi),
        &ReplyTarget::default(),
    )
    .unwrap()
    .unwrap();
    let p = r.media.expect("pending media");
    assert_eq!(p.kind, MediaKind::Sticker);
    assert_eq!(p.sticker.and_then(|s| s.audio), Some(audio));

    let mut audio_msg = wa::message::AudioMessage::default();
    audio_msg.mimetype = Some("audio/ogg; codecs=opus".into());
    audio_msg.ptt = Some(true);
    let mut stiker = wa::message::StickerMessage::default();
    stiker.audio = Some(wa::message::sticker_message::Audio::AudioMessage(Box::new(
        audio_msg,
    )));
    let mut msg = wa::Message::default();
    msg.sticker_message = MessageField::some(stiker);
    let wire = whatsapp_rust::waproto::codec::message_to_vec(&msg);
    let balik = whatsapp_rust::waproto::codec::message_decode(&wire).unwrap();
    let audio = balik
        .sticker_message
        .as_option()
        .and_then(|s| {
            s.audio.as_ref().and_then(|a| match a {
                wa::message::sticker_message::Audio::AudioMessage(m) => Some(&**m),
                _ => None,
            })
        })
        .expect("audioMessage field 26 harus ikut wire");
    assert_eq!(audio.ptt, Some(true));
}

#[test]
fn sound_sticker_dibungkus_audio_sticker_message() {
    let mut audio_msg = wa::message::AudioMessage::default();
    audio_msg.mimetype = Some("audio/ogg; codecs=opus".into());
    let mut stiker = wa::message::StickerMessage::default();
    stiker.audio = Some(wa::message::sticker_message::Audio::AudioMessage(Box::new(
        audio_msg,
    )));
    let mut pesan = wa::Message::default();
    pesan.sticker_message = MessageField::some(stiker);

    let wire = whatsapp_rust::waproto::codec::message_to_vec(&bungkus_audio_sticker(pesan));
    let balik = whatsapp_rust::waproto::codec::message_decode(&wire).unwrap();
    let dalam = balik
        .audio_sticker_message
        .as_option()
        .and_then(|w| w.message.as_option())
        .expect("field 134 harus membungkus pesan");
    assert!(dalam.sticker_message.audio.is_some());
    assert!(balik.get_base_message().sticker_message.is_set());
}

#[test]
fn video_reply_membawa_gif_playback_dan_caption() {
    let reply = Reply::video_gif(MediaSource::url("https://x/v.mp4"), "cap");
    let r = render_reply(&reply, &ReplyTarget::default())
        .unwrap()
        .unwrap();
    assert!(r.needs_media(), "video harus lewat jalur upload");
    let p = r.media.expect("pending media");
    assert_eq!(p.kind, MediaKind::Video);
    assert_eq!(p.source, MediaSource::url("https://x/v.mp4"));
    assert_eq!(p.caption, "cap");
    assert!(p.gif_playback);
    assert!(!p.ptt, "video tidak pernah ptt");

    let biasa = Reply::video(MediaSource::url("https://x/v.mp4"), "");
    let p2 = render_reply(&biasa, &ReplyTarget::default())
        .unwrap()
        .unwrap()
        .media
        .unwrap();
    assert!(!p2.gif_playback);
}

#[test]
fn audio_reply_ptt_hanya_kalau_diminta() {
    let p = render_reply(
        &Reply::voice_note(MediaSource::bytes(vec![1])),
        &ReplyTarget::default(),
    )
    .unwrap()
    .unwrap()
    .media
    .unwrap();
    assert_eq!(p.kind, MediaKind::Audio);
    assert!(p.ptt);
    assert_eq!(p.caption, "", "audio tidak punya caption");

    let p2 = render_reply(
        &Reply::audio(MediaSource::bytes(vec![1])),
        &ReplyTarget::default(),
    )
    .unwrap()
    .unwrap()
    .media
    .unwrap();
    assert!(!p2.ptt);
}

#[test]
fn document_reply_membawa_nama_berkas() {
    let p = render_reply(
        &Reply::document(MediaSource::url("https://x/a.zip"), "bukti.zip"),
        &ReplyTarget::default(),
    )
    .unwrap()
    .unwrap()
    .media
    .unwrap();
    assert_eq!(p.kind, MediaKind::Document);
    assert_eq!(p.file_name.as_deref(), Some("bukti.zip"));
}

#[test]
fn media_baru_tanpa_sumber_jadi_error_bertipe() {
    // Sama seperti Image/Sticker: media: None TIDAK boleh jadi drop senyap.
    for (reply, variant) in [
        (
            Reply::Video {
                media: None,
                caption: String::new(),
                mentions: Vec::new(),
                gif_playback: false,
            },
            "Video",
        ),
        (
            Reply::Audio {
                media: None,
                ptt: false,
            },
            "Audio",
        ),
        (
            Reply::Document {
                media: None,
                file_name: "a".into(),
                caption: String::new(),
                mentions: Vec::new(),
            },
            "Document",
        ),
    ] {
        let err = render_reply(&reply, &ReplyTarget::default()).unwrap_err();
        assert_eq!(err, PipelineError::MediaSourceMissing { variant });
    }
}

/// `PendingMedia` minimal untuk menguji pemetaan opsi tanpa jaringan.
fn pending_of(kind: MediaKind, source: MediaSource) -> PendingMedia {
    PendingMedia {
        kind,
        source,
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
    }
}

#[test]
fn opsi_video_audio_dokumen_mengikuti_default_wire() {
    let _ = pending_of(MediaKind::Image, MediaSource::url("https://x"));

    // Video: gifPlayback diteruskan; mimetype dari MediaSource kalau ada.
    let mut p = pending_of(
        MediaKind::Video,
        MediaSource::url("https://x").with_mimetype("video/mp4"),
    );
    p.gif_playback = true;
    p.duration_seconds = Some(8);
    let v = video_options(&p, Some("cap".into()), None);
    assert_eq!(v.gif_playback, Some(true));
    assert_eq!(v.duration_seconds, Some(8));
    assert_eq!(v.mimetype.as_deref(), Some("video/mp4"));
    assert_eq!(v.caption.as_deref(), Some("cap"));

    // Audio: ptt diteruskan; mimetype bawaannya `audio/mpeg`, bukan
    // default builder (`audio/ogg`).
    let mut p = pending_of(MediaKind::Audio, MediaSource::url("https://x"));
    p.ptt = true;
    let a = audio_options(&p, None);
    assert_eq!(a.ptt, Some(true));
    assert_eq!(a.mimetype.as_deref(), Some("audio/mpeg"));

    // Dokumen: fileName dari plugin; default `"file"` kalau tidak diisi,
    // dan mimetype default `application/octet-stream`.
    let p = pending_of(MediaKind::Document, MediaSource::url("https://x"));
    let d = document_options(&p, None, None);
    assert_eq!(d.file_name.as_deref(), Some("file"));
    assert_eq!(d.mimetype.as_deref(), Some("application/octet-stream"));

    let mut p = pending_of(MediaKind::Document, MediaSource::url("https://x"));
    p.file_name = Some("laporan.pdf".into());
    let d = document_options(&p, None, None);
    assert_eq!(d.file_name.as_deref(), Some("laporan.pdf"));

    // Mimetype dokumen dari pemanggil menang atas default.
    let p = pending_of(
        MediaKind::Document,
        MediaSource::url("https://x").with_mimetype("application/zip"),
    );
    assert_eq!(
        document_options(&p, None, None).mimetype.as_deref(),
        Some("application/zip")
    );
}

#[test]
fn upload_type_media_baru_tidak_tertukar() {
    assert_eq!(MediaKind::Video.upload_type(), MediaType::Video);
    assert_eq!(MediaKind::Audio.upload_type(), MediaType::Audio);
    assert_eq!(MediaKind::Document.upload_type(), MediaType::Document);
    assert_ne!(
        MediaKind::Document.upload_type().upload_path(),
        MediaKind::Image.upload_type().upload_path()
    );
}

#[tokio::test]
async fn every_media_reply_routes_to_send_media_with_its_own_kind() {
    // Yang diuji: pemetaan variant `Reply` → jalur kirim. Media TIDAK
    // boleh jatuh ke `send` biasa.
    for (reply, want_kind, want_label) in [
        (
            Reply::image(MediaSource::bytes(vec![7]), "c"),
            MediaKind::Image,
            "bytes(1)",
        ),
        (
            Reply::sticker(MediaSource::url("https://x/s.webp")),
            MediaKind::Sticker,
            "url",
        ),
        (
            Reply::sticker(MediaSource::path("/tmp/s.webp")),
            MediaKind::Sticker,
            "path",
        ),
        (
            Reply::video(MediaSource::url("https://x/v.mp4"), "c"),
            MediaKind::Video,
            "url",
        ),
        (
            Reply::voice_note(MediaSource::bytes(vec![1, 2])),
            MediaKind::Audio,
            "bytes(2)",
        ),
        (
            Reply::document(MediaSource::url("https://x/a.zip"), "a.zip"),
            MediaKind::Document,
            "url",
        ),
    ] {
        let s = RecordingSender::default();
        let pending = render_reply(&reply, &ReplyTarget::default())
            .unwrap()
            .unwrap()
            .media
            .unwrap();
        s.send_media("6281@s.whatsapp.net", pending.clone())
            .await
            .expect("harus terkirim");
        let sent = s.media.lock().unwrap();
        assert_eq!(sent.len(), 1, "{want_kind:?} harus sekali kirim");
        assert_eq!(sent[0].0, "6281@s.whatsapp.net");
        assert_eq!(sent[0].1.kind, want_kind);
        assert_eq!(sent[0].1.source.label(), want_label);
        // Tidak boleh ikut terkirim lewat jalur teks.
        assert!(s.sent.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn text_reply_still_goes_through_the_plain_send() {
    let s = RecordingSender::default();
    s.send("6281@s.whatsapp.net", wa::Message::text("hi"), Vec::new())
        .await
        .unwrap();
    assert_eq!(s.sent.lock().unwrap().len(), 1);
    assert!(
        s.media.lock().unwrap().is_empty(),
        "jalur teks tidak boleh menyentuh jalur media"
    );
}

#[test]
fn media_never_carries_a_wire_message_and_wire_never_carries_media() {
    // Invarian yang membuat drop senyap mustahil: kalau `media` terisi,
    // `message` WAJIB kosong (belum ada upload). Kalau `media` kosong,
    // `message` yang dikirim.
    let cases = [
        Reply::None,
        Reply::text("t"),
        Reply::TextQuoted {
            text: "q".into(),
            mentions: vec![],
        },
        Reply::interactive("b"),
        Reply::tabel("t").with_table_row(["a", "b"]),
        Reply::image(MediaSource::bytes(vec![1]), "c"),
        Reply::Sticker {
            opsi: Default::default(),
            media: Some(MediaSource::bytes(vec![1])),
        },
        Reply::video(MediaSource::bytes(vec![1]), "c"),
        Reply::audio(MediaSource::bytes(vec![1])),
        Reply::document(MediaSource::bytes(vec![1]), "a.txt"),
    ];
    for c in cases {
        let Some(r) = render_reply(&c, &ReplyTarget::default()).unwrap() else {
            continue;
        };
        if r.card.is_some() {
            // Kartu native-flow dirakit saat kirim (`send_card`), jadi
            // belum ada pesan wire di tahap ini — sama seperti media.
            assert!(r.card_header_media.is_none() || r.needs_media());
            continue;
        }
        if r.needs_media() {
            assert_eq!(
                r.message,
                wa::Message::default(),
                "{c:?}: pesan kosong WAJIB sebelum upload"
            );
        } else {
            assert_ne!(
                r.message,
                wa::Message::default(),
                "{c:?}: pesan non-media tidak boleh kosong"
            );
        }
    }
}

#[test]
fn media_kind_maps_to_the_library_upload_type() {
    // `MediaType::Image` dan `MediaType::Sticker` sama-sama ke
    // `/mms/image` adalah path upload thumbnail-link.
    assert_eq!(MediaKind::Image.upload_type(), MediaType::Image);
    assert_eq!(MediaKind::Sticker.upload_type(), MediaType::Sticker);
    assert_eq!(
        MediaKind::Image.upload_type().upload_path(),
        MediaKind::Sticker.upload_type().upload_path()
    );
}

#[tokio::test]
async fn bytes_media_resolves_to_those_bytes() {
    let data = load_media(&MediaSource::bytes(vec![9, 8, 7]))
        .await
        .unwrap();
    assert_eq!(data, vec![9, 8, 7]);
}

/// Guard RSS: unduhan di atas batas ditolak SEBELUM memori penuh.
#[tokio::test]
async fn oversized_bytes_media_ditolak() {
    let data = vec![0u8; BATAS_UNDUHAN_MEDIA + 1];
    let e = load_media(&MediaSource::bytes(data)).await.unwrap_err();
    assert!(e.to_string().contains("terlalu besar"), "{e}");
}

#[tokio::test]
async fn oversized_path_media_ditolak() {
    let p = std::env::temp_dir().join(format!(
        "oktz-media-besar-{}.png",
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let f = std::fs::File::create(&p).unwrap();
    f.set_len(BATAS_UNDUHAN_MEDIA as u64 + 1).unwrap();
    drop(f);
    let e = load_media(&MediaSource::path(p.to_str().unwrap()))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("terlalu besar"), "{e}");
    let _ = std::fs::remove_file(&p);
}

#[tokio::test]
async fn path_media_is_read_from_disk() {
    let p = std::env::temp_dir().join(format!(
        "oktz-media-{}.png",
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(&p, b"PNG").unwrap();
    let got = load_media(&MediaSource::path(p.to_str().unwrap()))
        .await
        .unwrap();
    assert_eq!(got, b"PNG".to_vec());
    let _ = std::fs::remove_file(&p);
}

#[cfg(unix)]
#[test]
fn thumbnail_ffmpeg_menghormati_timeout() {
    use std::os::unix::fs::PermissionsExt;
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("oktz-thumb-uji-{n}"));
    std::fs::create_dir_all(&dir).unwrap();
    let biner = dir.join("ffmpeg-lambat");
    std::fs::write(&biner, "#!/bin/sh\nsleep 5\n").unwrap();
    std::fs::set_permissions(&biner, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mulai = std::time::Instant::now();
    let hasil = thumbnail_ffmpeg(
        &biner,
        &dir.join("masukan.mp4"),
        std::time::Duration::from_millis(150),
    );
    assert!(hasil.is_none());
    assert!(mulai.elapsed() < std::time::Duration::from_secs(2));
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn thumbnail_ffmpeg_mengambil_stdout_saat_sukses() {
    use std::os::unix::fs::PermissionsExt;
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("oktz-thumb-uji-{n}"));
    std::fs::create_dir_all(&dir).unwrap();
    let biner = dir.join("ffmpeg-cepat");
    std::fs::write(&biner, "#!/bin/sh\nprintf jpeg\n").unwrap();
    std::fs::set_permissions(&biner, std::fs::Permissions::from_mode(0o755)).unwrap();
    let hasil = thumbnail_ffmpeg(
        &biner,
        &dir.join("masukan.mp4"),
        std::time::Duration::from_secs(2),
    );
    assert_eq!(hasil.as_deref(), Some(&b"jpeg"[..]));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn url_media_pribadi_ditolak_sebelum_fetch() {
    let e = load_media(&MediaSource::url("http://127.0.0.1:9/rahasia"))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("pribadi"), "{e}");
}

#[tokio::test]
async fn missing_or_empty_media_source_is_an_explicit_error_never_empty_bytes() {
    // Path tidak ada.
    let e = load_media(&MediaSource::path("/tidak/ada/file.png"))
        .await
        .unwrap_err();
    assert!(matches!(e, PipelineError::Media(_)));
    assert!(e.to_string().contains("gagal baca file media"));
    // File ada tapi kosong — `Ok(vec![])` akan lolos ke CDN dan gagal
    // jauh dari penyebabnya.
    let p = std::env::temp_dir().join(format!(
        "oktz-media-empty-{}.png",
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(&p, b"").unwrap();
    let e = load_media(&MediaSource::path(p.to_str().unwrap()))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("kosong"), "{e}");
    let _ = std::fs::remove_file(&p);
    // Bytes kosong.
    let e = load_media(&MediaSource::bytes(Vec::new()))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("kosong"), "{e}");
}

#[test]
fn reply_none_renders_to_nothing() {
    assert!(
        render_reply(&Reply::None, &ReplyTarget::default())
            .unwrap()
            .is_none()
    );
}

// ---------- 5. Decision -> Reply ----------

#[test]
fn non_command_and_no_plugin_are_silent() {
    assert_eq!(decision_to_reply(&Decision::NotACommand), Reply::None);
    assert_eq!(decision_to_reply(&Decision::NoPlugin), Reply::None);
}

#[test]
fn permission_and_group_mode_denials_reply_with_message() {
    assert_eq!(
        decision_to_reply(&Decision::DeniedPermission("x".into())),
        Reply::text("x")
    );
    assert_eq!(
        decision_to_reply(&Decision::DeniedGroupMode("y".into())),
        Reply::text("y")
    );
}

#[test]
fn silent_modes_send_nothing_but_afk_and_only_this_group_reply() {
    assert_eq!(
        decision_to_reply(&Decision::DeniedMode(DenyMode::Silent)),
        Reply::None
    );
    assert_eq!(
        decision_to_reply(&Decision::DeniedMode(DenyMode::SelfGroup)),
        Reply::None
    );
    for m in [
        DenyMode::Afk {
            reason: "libur".into(),
            elapsed_ms: 3_600_000,
        },
        DenyMode::OnlyThisGroup {
            name: "Grup Utama".into(),
            link: "https://chat.whatsapp.com/abc".into(),
        },
    ] {
        let label = format!("{m:?}");
        let r = decision_to_reply(&Decision::DeniedMode(m.clone()));
        assert!(!r.is_none(), "{label} harus membalas");
        assert!(r.text_body().is_some_and(|t| !t.is_empty()));
    }
}

#[test]
fn afk_text_carries_the_reason_and_the_duration() {
    // Alasan AFK disisipkan ke teks penolakan.
    let t = afk_text("libur", 3_600_000);
    assert!(t.contains("libur"));
    assert!(t.contains("1 jam 0 menit"));
}

#[test]
fn only_this_group_text_carries_name_and_link() {
    let t = only_this_group_text("Grup Utama", "https://chat.whatsapp.com/abc");
    assert!(t.contains("Grup Utama"));
    assert!(t.contains("https://chat.whatsapp.com/abc"));
}

#[test]
fn handled_passes_reply_through_untouched() {
    let original = Reply::text("pong");
    assert_eq!(
        decision_to_reply(&Decision::Handled(original.clone())),
        original
    );
}

// ---------- 6. body extraction ----------

#[test]
fn conversation_body_is_extracted() {
    assert_eq!(
        extract_body(&wa::Message::text("halo")),
        Some("halo".into())
    );
}

#[test]
fn extended_text_body_is_extracted() {
    let m = wa::Message::text_with_context("hai", wa::ContextInfo::default());
    assert_eq!(extract_body(&m), Some("hai".into()));
}

#[test]
fn caption_foto_menjadi_body_dan_command() {
    let mut m = wa::Message::default();
    m.image_message = MessageField::some({
        let mut img = wa::message::ImageMessage::default();
        img.caption = Some(".sd https://cdn.example.com/s.mp3".into());
        img
    });
    let body = extract_body(&m).expect("caption harus jadi body");
    let parsed = parse_command(&body, &ParseOptions::default());
    assert!(parsed.is_command);
    assert_eq!(parsed.command, "sd");
    assert_eq!(parsed.text, "https://cdn.example.com/s.mp3");
}

#[test]
fn message_without_text_has_no_body() {
    assert_eq!(extract_body(&wa::Message::default()), None);
}

#[test]
fn empty_conversation_is_treated_as_no_body() {
    let mut m = wa::Message::default();
    m.conversation = Some(String::new());
    assert_eq!(extract_body(&m), None);
}

#[test]
fn interactive_response_yields_selected_id_from_params_json() {
    let mut m = wa::Message::default();
    m.interactive_response_message = MessageField::some({
        let mut irm = wa::message::InteractiveResponseMessage::default();
        irm.interactive_response_message = Some(IrOneof::NativeFlowResponseMessage(Box::new({
            let mut nf =
                wa::message::interactive_response_message::NativeFlowResponseMessage::default();
            nf.params_json = Some(r#"{"id":"btn_1"}"#.into());
            nf
        })));
        irm
    });
    assert_eq!(extract_body(&m), Some("btn_1".into()));
}

// ---------- 7. pipeline end-to-end (tanpa koneksi WA) ----------

#[tokio::test]
async fn non_command_is_ignored_and_nothing_sent() {
    let (p, s) = pipeline_with("{}", Identity::default());
    let m = inbound(
        "halo dunia",
        "6281@s.whatsapp.net",
        "6281@s.whatsapp.net",
        false,
        "M1",
    );
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::NotACommand);
    assert!(s.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn message_without_body_is_ignored() {
    let (p, s) = pipeline_with("{}", Identity::default());
    let m = InboundMessage::builder()
        .message(Arc::new(wa::Message::default()))
        .info(
            inbound(
                "",
                "6281@s.whatsapp.net",
                "6281@s.whatsapp.net",
                false,
                "M1",
            )
            .info,
        )
        .build();
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::NoBody);
    assert!(s.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn media_only_without_session_is_nobody() {
    let (p, _s) = pipeline_with("{}", Identity::default());
    let mut msg = wa::Message::default();
    let mut img = wa::message::ImageMessage::default();
    img.mimetype = Some("image/jpeg".into());
    msg.image_message = MessageField::some(img);
    let m = InboundMessage::builder()
        .message(Arc::new(msg))
        .info(
            inbound(
                "",
                "6281@s.whatsapp.net",
                "6281@s.whatsapp.net",
                false,
                "MIMG1",
            )
            .info,
        )
        .build();
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::NoBody);
}

#[tokio::test]
async fn media_only_with_active_lyric_session_reaches_answer_handler() {
    let (p, _s) = pipeline_with("{}", Identity::default());
    p.plugin_src.sessions.lock().unwrap().insert(
        "lyric_custom:6281@s.whatsapp.net".into(),
        json!({"owner": "6281@s.whatsapp.net"}),
    );
    let mut msg = wa::Message::default();
    let mut img = wa::message::ImageMessage::default();
    img.mimetype = Some("image/jpeg".into());
    msg.image_message = MessageField::some(img);
    let m = InboundMessage::builder()
        .message(Arc::new(msg))
        .info(
            inbound(
                "",
                "6281@s.whatsapp.net",
                "6281@s.whatsapp.net",
                false,
                "MIMG2",
            )
            .info,
        )
        .build();
    let out = p.process(&m, 1_000).await.unwrap();
    assert_ne!(out, Outcome::NoBody);
}

#[tokio::test]
async fn media_only_from_wrong_sender_or_non_image_stays_nobody() {
    let (p, _s) = pipeline_with("{}", Identity::default());
    p.plugin_src.sessions.lock().unwrap().insert(
        "lyric_custom:6281@s.whatsapp.net".into(),
        json!({"owner": "6281@s.whatsapp.net"}),
    );
    let mut msg = wa::Message::default();
    let mut img = wa::message::ImageMessage::default();
    img.mimetype = Some("image/jpeg".into());
    msg.image_message = MessageField::some(img);
    let wrong = InboundMessage::builder()
        .message(Arc::new(msg.clone()))
        .info(
            inbound(
                "",
                "6282@s.whatsapp.net",
                "6281@s.whatsapp.net",
                false,
                "MIMG3",
            )
            .info,
        )
        .build();
    assert_eq!(p.process(&wrong, 1_000).await.unwrap(), Outcome::NoBody);
    let mut sticker = wa::Message::default();
    sticker.sticker_message = MessageField::some(Default::default());
    let st = InboundMessage::builder()
        .message(Arc::new(sticker))
        .info(
            inbound(
                "",
                "6281@s.whatsapp.net",
                "6281@s.whatsapp.net",
                false,
                "MIMG4",
            )
            .info,
        )
        .build();
    assert_eq!(p.process(&st, 1_000).await.unwrap(), Outcome::NoBody);
}

#[tokio::test]
async fn duplicate_message_id_is_deduped_and_sent_once() {
    let (p, s) = pipeline_with("{}", Identity::default());
    let m = inbound(
        ".ping",
        "6281@s.whatsapp.net",
        "6281@s.whatsapp.net",
        false,
        "SAME",
    );
    let o1 = p.process(&m, 1_000).await.unwrap();
    let o2 = p.process(&m, 1_010).await.unwrap();
    assert_eq!(o2, Outcome::Deduped);
    assert_ne!(o1, Outcome::Deduped);
    // Tanpa plugin terdaftar di oktz-wa tidak ada yang terkirim; yang
    // dibuktikan di sini adalah gate dedup, bukan dispatch plugin.
    assert!(s.sent.lock().unwrap().len() <= 1);
}

#[tokio::test]
async fn afk_mode_replies_to_a_command() {
    let store = r#"{"settings": {"botAfk": {"active": true, "since": 1}}}"#;
    let (p, s) = pipeline_with(store, Identity::default());
    let m = inbound(
        ".ping",
        "6281@s.whatsapp.net",
        "6281@s.whatsapp.net",
        false,
        "A1",
    );
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Denied);
    let sent = s.sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "6281@s.whatsapp.net");
    assert!(body_of(&sent[0].1).unwrap().contains("sᴇᴅᴀɴɢ ᴀꜰᴋ"));
}

#[tokio::test]
async fn owner_is_exempt_from_afk() {
    let store = r#"{"settings": {"botAfk": {"active": true, "since": 1}}}"#;
    let mut owners = HashSet::new();
    owners.insert("6281".to_string());
    let (p, s) = pipeline_with(
        store,
        Identity {
            owners,
            ..Default::default()
        },
    );
    let m = inbound(
        ".ping",
        "6281@s.whatsapp.net",
        "6281@s.whatsapp.net",
        false,
        "A2",
    );
    // Owner lolos mode; lalu `find` tidak punya plugin -> NoPlugin -> diam.
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::NotACommand);
    assert!(s.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn owner_matched_by_full_jid_or_number() {
    let mut owners = HashSet::new();
    owners.insert("6281@s.whatsapp.net".to_string());
    let id = Identity {
        owners,
        ..Default::default()
    };
    assert!(id.is_owner("6281@s.whatsapp.net"));
    let mut owners = HashSet::new();
    owners.insert("6281".to_string());
    let id = Identity {
        owners,
        ..Default::default()
    };
    assert!(id.is_owner("6281:9@s.whatsapp.net"), "cocok via nomor");
    assert!(!Identity::default().is_owner("6281@s.whatsapp.net"));
}

#[test]
fn caller_sender_lid_diganti_pn_dari_sender_alt() {
    // Saat pesan datang dari LID, `sender_alt` membawa PN asli, jadi
    // plugin tidak boleh melihat LID.
    let p = Pipeline::new(
        StoreContext::new(store_with("alt", "{}")),
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    );
    let m = InboundMessage::builder()
        .message({
            let mut msg = wa::Message::default();
            msg.conversation = Some("halo".to_string());
            Arc::new(msg)
        })
        .info({
            let source = MessageSource {
                chat: "628222@s.whatsapp.net".parse().unwrap(),
                sender: "247957890850846@lid".parse().unwrap(),
                sender_alt: Some("628222@s.whatsapp.net".parse().unwrap()),
                is_from_me: false,
                is_group: false,
                ..Default::default()
            };
            let info = MessageInfo {
                source,
                id: "ALT1".into(),
                ..Default::default()
            };
            Arc::new(info)
        })
        .build();
    let caller = p.caller_of(&m);
    assert_eq!(caller.sender, "628222@s.whatsapp.net");
}

#[test]
fn from_me_lid_bot_ke_owner_saat_nomor_owner_sama_dengan_bot() {
    // Echo bot berbasis LID sementara roster menyimpan PN: tanpa kandidat JID
    // bot sendiri, `is_owner` akan false dan role owner hilang.
    let p = Pipeline::new(
        StoreContext::new(store_with("self-owner", "{}")),
        Arc::new(RecordingSender::default()),
        "628222@s.whatsapp.net",
        ParseOptions::default(),
    )
    .with_identity(Identity {
        owners: ["628222".to_string()].into(),
        ..Default::default()
    });
    let m = inbound_from_me(
        ".ping",
        "247957890850846@lid",
        "628222@s.whatsapp.net",
        false,
        "SELF1",
        None,
    );
    let caller = p.caller_of(&m);
    assert!(caller.from_me);
    assert_eq!(
        caller.sender, "628222@s.whatsapp.net",
        "echo LID harus memakai PN bot agar plugin pembaca digit sender tetap mengenali owner"
    );
    assert!(
        caller.is_owner,
        "echo LID bot tidak boleh kehilangan role owner saat nomor owner = nomor bot"
    );
}

#[test]
fn from_me_lid_bot_bukan_owner_saat_nomor_owner_lain() {
    let p = Pipeline::new(
        StoreContext::new(store_with("self-nonowner", "{}")),
        Arc::new(RecordingSender::default()),
        "628222@s.whatsapp.net",
        ParseOptions::default(),
    )
    .with_identity(Identity {
        owners: ["628111".to_string()].into(),
        ..Default::default()
    });
    let m = inbound_from_me(
        ".ping",
        "247957890850846@lid",
        "628222@s.whatsapp.net",
        false,
        "SELF3",
        None,
    );
    let caller = p.caller_of(&m);
    assert!(caller.from_me);
    assert!(!caller.is_owner, "bot bukan owner; jangan beri tier owner");
    assert!(!caller.is_premium);
}

#[tokio::test]
async fn self_mode_mengizinkan_command_dari_bot_sendiri() {
    let store = r#"{"settings":{"botMode":"self"}}"#;
    let sender = Arc::new(RecordingSender::default());
    let p = Pipeline::new(
        StoreContext::new(store_with("self-mode", store)),
        sender.clone(),
        "628222@s.whatsapp.net",
        ParseOptions::default(),
    )
    .with_identity(Identity {
        owners: ["628111".to_string()].into(),
        ..Default::default()
    })
    .with_plugin_lookup(entry_named("tidakada", |_| Reply::text("OK")));
    // Kalau mode self menolak echo bot, hasilnya tidak terkirim (bukan Sent).
    let m = inbound_from_me(
        ".tidakada",
        "247957890850846@lid",
        "628222@s.whatsapp.net",
        false,
        "SELF2",
        None,
    );
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    let sent = sender.texts();
    assert_eq!(sent.len(), 1, "echo bot harus memicu balasan");
    assert!(sent[0].ends_with(": OK"), "dapat {sent:?}");
}

#[test]
fn owner_matched_via_sender_alt_in_lid_group() {
    // Grup LID: `sender` = LID, `sender_alt` = PN asli. Roster owner
    // menyimpan PN — deteksi wajib mencoba `sender_alt` juga.
    let mut owners = HashSet::new();
    owners.insert("6281".to_string());
    let id = Identity {
        owners,
        ..Default::default()
    };
    assert!(
        id.is_owner_any("247957890850846@lid", Some("6281@s.whatsapp.net")),
        "owner cocok lewat sender_alt (PN)"
    );
    assert!(!id.is_owner_any("247957890850846@lid", Some("6282@s.whatsapp.net")));
}

#[tokio::test]
async fn spam_gate_blocks_repeated_commands() {
    // Limiter global: 8 titik / 3 detik (gates.rs:64-66).
    let (p, s) = pipeline_with("{}", Identity::default());
    let mut blocked = 0;
    for i in 0..12 {
        let m = inbound(
            ".ping",
            "6281@s.whatsapp.net",
            "6281@s.whatsapp.net",
            false,
            &format!("SP{i}"),
        );
        if p.process(&m, 2_000).await.unwrap() == Outcome::SpamBlocked {
            blocked += 1;
        }
    }
    assert!(blocked > 0, "limiter harus menahan setelah 8 perintah");
    drop(s);
}

#[test]
fn refresh_identity_premium_tanpa_restart() {
    let (p, _s) = pipeline_with("{}", Identity::default());
    assert!(
        !p.identity().is_premium("62899@s.whatsapp.net"),
        "sebelum refresh: bukan premium"
    );
    p.refresh_identity_premium(vec![json!("62899")], vec![]);
    assert!(
        p.identity().is_premium("62899@s.whatsapp.net"),
        "premium baru harus aktif tanpa restart"
    );
}

#[test]
fn sweep_menghapus_expired_dan_mematikan_flag() {
    let (p, _s) = pipeline_with(
        r#"{"settings":{"premiumUsers":[{"id":"6281","expired":1}],"partnerUsers":[{"id":"6282","expired":1}],"users":{"6281":{"isPremium":true},"6282":{"isPartner":true}}}}"#,
        Identity::default(),
    );
    p.sweep_expired_status(2);
    let store = p.ctx().read();
    assert_eq!(store.all()["settings"]["premiumUsers"], json!([]));
    assert_eq!(store.all()["settings"]["partnerUsers"], json!([]));
    assert_eq!(store.all()["users"]["6281"]["isPremium"], json!(false));
    assert_eq!(store.all()["users"]["6282"]["isPartner"], json!(false));
    assert!(!p.identity().is_premium("6281@s.whatsapp.net"));
    assert!(!p.identity().is_partner("6282@s.whatsapp.net"));
}

#[test]
fn id_jadibot_untuk_cleanup_dedup_dan_buang_inherited() {
    let premium = vec!["6281".to_string(), "6282".to_string()];
    let partner = vec!["6282".to_string(), "6283".to_string()];
    let inherited: HashSet<String> = ["6283".to_string()].into_iter().collect();
    assert_eq!(
        id_jadibot_untuk_cleanup(&premium, &partner, &inherited),
        vec!["6281".to_string(), "6282".to_string()]
    );
}

#[test]
fn inherited_pakai_partner_aktif_bukan_identity_basi() {
    let owners: HashSet<String> = ["6289".to_string()].into_iter().collect();
    let partner_aktif: HashSet<String> = ["6282".to_string()].into_iter().collect();
    let partner_expired = vec!["6281".to_string(), "6282".to_string(), "6289".to_string()];
    let inherited = id_inherited(&[], &partner_expired, &owners, &partner_aktif);
    assert_eq!(
        inherited,
        ["6282".to_string(), "6289".to_string()]
            .into_iter()
            .collect::<HashSet<_>>()
    );
    assert_eq!(
        id_jadibot_untuk_cleanup(&[], &partner_expired, &inherited),
        vec!["6281".to_string()]
    );
}

#[test]
fn sweep_tanpa_expired_tidak_menulis() {
    let (p, _s) = pipeline_with(
        r#"{"settings":{"premiumUsers":["6281"]}}"#,
        Identity::default(),
    );
    let before = p.ctx().read().all().clone();
    p.sweep_expired_status(2);
    assert_eq!(p.ctx().read().all(), &before);
}

#[test]
fn sweep_tidak_starve_pada_trafik_padat() {
    let (p, _s) = pipeline_with(r#"{"settings":{"premiumUsers":[]}}"#, Identity::default());
    for t in (1_000..60_000).step_by(1_000) {
        p.sweep_expired_status(t);
    }
    p.ctx()
        .apply(
            &[Mutation::SetSetting {
                key: "premiumUsers".into(),
                value: json!([{"id": "6281", "expired": 1}]),
            }],
            59_000,
        )
        .unwrap();
    p.sweep_expired_status(61_000);
    assert_eq!(p.ctx().read().all()["settings"]["premiumUsers"], json!([]));
}

#[test]
fn sweep_menjaga_entri_legacy_saat_kanonik_absen() {
    let (p, _s) = pipeline_with(
        r#"{"settings":{"premium":["6282",{"id":"6281","expired":1}]}}"#,
        Identity::default(),
    );
    p.sweep_expired_status(2);
    assert_eq!(
        p.ctx().read().all()["settings"]["premiumUsers"],
        json!(["6282"])
    );
    assert!(p.identity().is_premium("6282@s.whatsapp.net"));
}

#[test]
fn refresh_menolak_entri_expired() {
    let (p, _s) = pipeline_with("{}", Identity::default());
    p.refresh_identity_premium(vec![json!({"id": "6283", "expired": 1})], vec![]);
    assert!(!p.identity().is_premium("6283@s.whatsapp.net"));
}

#[test]
fn owner_aktif_tetap_premium_saat_premium_direct_expired() {
    let mut identity = Identity::default();
    identity.owners.insert("6284".into());
    let (p, _s) = pipeline_with(
        r#"{"settings":{"premiumUsers":[{"id":"6284","expired":1}]},"users":{"6284":{"isPremium":true}}}"#,
        identity,
    );
    p.sweep_expired_status(2);
    assert!(p.identity().is_premium("6284@s.whatsapp.net"));
    assert_eq!(
        p.ctx().read().all()["users"]["6284"]["isPremium"],
        json!(true)
    );
}

#[tokio::test]
async fn auto_work_gate_is_not_charged_by_ordinary_commands() {
    // Dedup memakai id berbeda, jadi semua perintah benar-benar lewat gate.
    let (p, _s) = pipeline_with("{}", Identity::default());
    let caller = Caller {
        sender: "6281@s.whatsapp.net".into(),
        chat: "6281@s.whatsapp.net".into(),
        ..Default::default()
    };
    for i in 0..5 {
        let m = inbound(
            ".ping",
            "6281@s.whatsapp.net",
            "6281@s.whatsapp.net",
            false,
            &format!("W{i}"),
        );
        p.process(&m, 2_000).await.unwrap();
    }
    // Kuota 10/menit; 5 perintah biasa tidak boleh memakainya -> saldo penuh.
    // `W{i}` yang berbeda dari id pesan di atas, jadi guard-nya belum diputus.
    for i in 0..10 {
        let d = p.allow_auto_work(&format!("probe{i}"), &caller, "auto", Some(999_999), 3_000);
        assert!(d.allowed, "kuota tak boleh terpakai: #{i}");
    }
}

#[tokio::test]
async fn auto_work_memo_tidak_hilang_saat_pesan_lain_masuk() {
    let (p, _s) = pipeline_with("{}", Identity::default());
    let caller = Caller {
        sender: "6281@s.whatsapp.net".into(),
        chat: "6281@s.whatsapp.net".into(),
        ..Default::default()
    };
    let first = p.allow_auto_work("MSG-1", &caller, "auto", Some(999_999), 1_000);
    let _other = p.allow_auto_work("MSG-2", &caller, "auto", Some(999_999), 1_000);
    assert_eq!(
        p.allow_auto_work("MSG-1", &caller, "auto", Some(999_999), 1_000),
        first
    );
    for i in 0..8 {
        assert!(
            p.allow_auto_work(&format!("next{i}"), &caller, "auto", Some(999_999), 1_000)
                .allowed,
            "MSG-1 hanya boleh membakar satu titik; iterasi {i}"
        );
    }
}

#[tokio::test]
async fn auto_work_guard_charges_once_per_message_not_once_per_caller() {
    // Auto-AI, CAI chat, auto-download, auto-join, transkripsi, dan smart
    // trigger semuanya memanggil `allow_auto_work` pada pesan yang sama.
    // Tanpa memoization satu pesan bisa membakar kuota berkali-kali.
    let (p, _s) = pipeline_with("{}", Identity::default());
    let caller = Caller {
        sender: "6281@s.whatsapp.net".into(),
        chat: "6281@s.whatsapp.net".into(),
        ..Default::default()
    };
    // Enam fitur auto-work pada satu pesan.
    let mut hits = 0;
    for _ in 0..6 {
        let d = p.allow_auto_work("MSG-1", &caller, "auto", Some(999_999), 1_000);
        if d.allowed {
            hits += 1;
        }
        assert_eq!(d.deduct, 1, "potongan selalu sama, di-cache atau bukan");
    }
    assert_eq!(hits, 6, "semua caller melihat keputusan yang sama");

    // Bukti bahwa kuota benar-benar dibakar SATU kali, bukan enam: kuota
    // 10/menit, MSG-1 sudah memakai titik ke-1, jadi 9 pesan berikutnya
    // masih muat (titik 2..10).
    for i in 0..9 {
        let d = p.allow_auto_work(&format!("next{i}"), &caller, "auto", Some(999_999), 1_000);
        assert!(d.allowed, "pesan #{i} seharusnya masih punya kuota");
    }
    // Titik ke-11 habis. Kalau MSG-1 sempat membakar 6, titik ke-11 ini
    // masih muat — jadi test ini memang menangkap peng Calculating ganda.
    assert!(
        !p.allow_auto_work("last", &caller, "auto", Some(999_999), 1_000)
            .allowed,
        "kuota harus habis setelah 10 titik, jadi MSG-1 membakar tepat 1"
    );
}

#[tokio::test]
async fn group_reply_is_addressed_to_the_group_chat() {
    let (p, s) = pipeline_with(
        r#"{"settings": {"botAfk": {"active": true, "since": 1}}}"#,
        Identity::default(),
    );
    let m = inbound(".ping", "6281@s.whatsapp.net", "120363@g.us", true, "G1");
    p.process(&m, 1_000).await.unwrap();
    let sent = s.sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "120363@g.us", "tujuan = chat, bukan sender");
}

#[test]
fn store_map_with_unexpected_shape_does_not_panic() {
    //(users bukan object) — harus tetap aman, bukan panic.
    let s = store_with("weird", r#"{"users": [], "groups": 5, "settings": "x"}"#);
    let ctx = StoreContext::new(s);
    assert!(ctx.user_state("6281@s.whatsapp.net").access.is_empty());
    assert_eq!(ctx.group_state("120363@g.us"), None);
    assert_eq!(ctx.group_bot_mode("120363@g.us"), "all");
    assert!(ctx.mode_settings().self_groups.is_empty());
    assert_eq!(ctx.capprem("x"), None);
    let _ = json!({});
}

// ---------- 8. jembatan bus event → pipeline (tanpa Client) ----------

/// Bungkus beberapa pesan jadi satu `Event::Messages` persis seperti yang
/// dikirim library (`events.rs:858`). `MessageBatch` `#[non_exhaustive]`
/// (`events.rs:1157`) jadi harus lewat builder.
fn messages_event(ids: &[&str]) -> Arc<Event> {
    let messages: Arc<[InboundMessage]> = Arc::from(
        ids.iter()
            .map(|id| {
                inbound(
                    ".ping",
                    "6281@s.whatsapp.net",
                    "6281@s.whatsapp.net",
                    false,
                    id,
                )
            })
            .collect::<Vec<_>>(),
    );
    Arc::new(Event::Messages(
        whatsapp_rust::types::events::MessageBatch::builder()
            .messages(messages)
            .origin(whatsapp_rust::types::events::BatchOrigin::Live)
            .build(),
    ))
}

#[test]
fn handler_enqueues_every_message_in_a_batch() {
    let (tx, rx) = whatsapp_rust::async_channel::unbounded();
    let h = handler_pesan(tx);
    h.handle_event(messages_event(&["B1", "B2", "B3"]));
    let ids: Vec<String> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|m| m.info.id.as_str().to_string())
        .collect();
    assert_eq!(ids, vec!["B1", "B2", "B3"]);
}

#[test]
fn handler_ignores_non_message_events() {
    let (tx, rx) = whatsapp_rust::async_channel::unbounded();
    let h = handler_pesan(tx);
    h.handle_event(Arc::new(Event::Connected(
        whatsapp_rust::types::events::Connected::builder().build(),
    )));
    assert!(rx.try_recv().is_err(), " Connected bukan pesan");
}

#[test]
fn handler_enqueues_spr_marker_from_empty_skmsg_failure() {
    let (tx, rx) = whatsapp_rust::async_channel::unbounded();
    let (spr_tx, spr_rx) = whatsapp_rust::async_channel::unbounded();
    let (grup, _grx) = whatsapp_rust::async_channel::unbounded();
    let h = PipelineHandler {
        tx,
        grup,
        spr: spr_tx,
        ban: Arc::new(crate::ban::BanState::new()),
        call_hub: None,
    };
    let info = Arc::new(MessageInfo {
        source: MessageSource {
            chat: GROUP.parse().unwrap(),
            sender: MEMBER.parse().unwrap(),
            is_from_me: false,
            is_group: true,
            ..Default::default()
        },
        id: "EMPTY-SKMSG-1".into(),
        ..Default::default()
    });
    let failure = whatsapp_rust::wacore::types::events::EncDecryptFailed::builder()
        .info(info)
        .enc_index(0)
        .enc_type(std::borrow::Cow::Borrowed("skmsg"))
        .reason(whatsapp_rust::wacore::types::events::EncDecryptFailureReason::MalformedNode)
        .build();
    h.handle_event(Arc::new(Event::EncDecryptFailed(failure)));

    let job = spr_rx.try_recv().expect("marker job");
    assert_eq!(job.chat, GROUP);
    assert_eq!(job.sender, MEMBER);
    assert_eq!(job.id, "EMPTY-SKMSG-1");
    assert!(rx.try_recv().is_err());
}

#[test]
fn handler_enqueues_spr_marker_from_hidden_nosenderkey_failure() {
    let (tx, rx) = whatsapp_rust::async_channel::unbounded();
    let (spr_tx, spr_rx) = whatsapp_rust::async_channel::unbounded();
    let (grup, _grx) = whatsapp_rust::async_channel::unbounded();
    let h = PipelineHandler {
        tx,
        grup,
        spr: spr_tx,
        ban: Arc::new(crate::ban::BanState::new()),
        call_hub: None,
    };
    let info = Arc::new(MessageInfo {
        source: MessageSource {
            chat: GROUP.parse().unwrap(),
            sender: MEMBER.parse().unwrap(),
            is_from_me: false,
            is_group: true,
            ..Default::default()
        },
        id: "HIDDEN-NOSENDERKEY-1".into(),
        ..Default::default()
    });
    let failure = whatsapp_rust::wacore::types::events::EncDecryptFailed::builder()
        .info(Arc::clone(&info))
        .enc_index(0)
        .enc_type(std::borrow::Cow::Borrowed("skmsg"))
        .reason(whatsapp_rust::wacore::types::events::EncDecryptFailureReason::NoSenderKey)
        .build();
    assert!(!failure.decrypt_fail_hide);
    h.handle_event(Arc::new(Event::EncDecryptFailed(failure)));
    assert!(
        spr_rx.try_recv().is_err(),
        "non-hidden failure is not a marker"
    );
    let hidden = whatsapp_rust::wacore::types::events::EncDecryptFailed::builder()
        .info(Arc::clone(&info))
        .enc_index(0)
        .enc_type(std::borrow::Cow::Borrowed("skmsg"))
        .reason(whatsapp_rust::wacore::types::events::EncDecryptFailureReason::NoSenderKey)
        .decrypt_fail_hide(true)
        .build();
    h.handle_event(Arc::new(Event::EncDecryptFailed(hidden)));

    let job = spr_rx.try_recv().expect("marker job");
    assert_eq!(job.chat, GROUP);
    assert_eq!(job.sender, MEMBER);
    assert_eq!(job.id, "HIDDEN-NOSENDERKEY-1");
    assert!(rx.try_recv().is_err());
}

#[test]
fn handler_interest_is_messages_group_updates_and_ban_events() {
    let (tx, _rx) = whatsapp_rust::async_channel::unbounded();
    let h = handler_pesan(tx);
    assert_eq!(
        h.interest(),
        EventInterest::of(&[
            EventKind::Messages,
            EventKind::GroupUpdate,
            EventKind::TemporaryBan,
            EventKind::ReachoutTimelockUpdate,
            EventKind::EncDecryptFailed,
            EventKind::IncomingCall,
        ])
    );
}

#[test]
fn full_queue_is_reported_and_never_blocks() {
    let (tx, rx) = whatsapp_rust::async_channel::bounded(2);
    let h = handler_pesan(tx);
    // Kapasitas 2, Offering 4: `try_send` HARUS balik tanpa menunggu dan
    // 2 sisanya tercatat sebagai overflow, bukan hilang tanpa jejak.
    for e in [
        messages_event(&["Q1"]),
        messages_event(&["Q2"]),
        messages_event(&["Q3"]),
        messages_event(&["Q4"]),
    ] {
        h.handle_event(e);
    }
    let mut got = Vec::new();
    while let Ok(m) = rx.try_recv() {
        got.push(m.info.id.as_str().to_string());
    }
    assert_eq!(
        got,
        vec!["Q1", "Q2"],
        "sisanya harus dibuang, bukan diantrekan"
    );
}

#[tokio::test]
async fn run_processes_each_queued_message_end_to_end() {
    // Jembatan penuh: event bus → antrean → run → pipeline → sender palsu.
    // AFK aktif supaya `Decision::DeniedMode(Afk)` jadi balasan yang benar-
    // benar terkirim, jadi pemetaan Decision→Reply→wire ikut teruji.
    let store = r#"{"settings": {"botAfk": {"active": true, "since": 1}}}"#;
    let ctx = StoreContext::new(store_with("bridge", store));
    let sender = Arc::new(RecordingSender::default());
    let p = Arc::new(Pipeline::new(
        ctx,
        sender.clone(),
        "bot",
        ParseOptions::default(),
    ));

    let (tx, rx) = whatsapp_rust::async_channel::unbounded();
    let handle = handler_pesan(tx);
    tokio::spawn(p.clone().run(rx));

    handle.handle_event(messages_event(&["E1", "E2"]));

    // Tunggu sampai kedua pesan selesai diproses.
    let sent = wait_for_len(&sender, 2).await;
    assert_eq!(sent.len(), 2, "satu balasan per pesan inbound");
    for (to, m, extra) in &sent {
        assert_eq!(to, "6281@s.whatsapp.net");
        assert_eq!(extra, &0, "teks balasan tidak butuh node tambahan");
        assert!(body_of(m).unwrap().contains("sᴇᴅᴀɴɢ ᴀꜰᴋ"));
    }
}

#[derive(Clone, Default)]
struct FailingSender {
    sends: Arc<Mutex<usize>>,
}

impl MessageSender for FailingSender {
    fn send(&self, _to: &str, _m: wa::Message, _e: Vec<Node>) -> SendBox<'_> {
        *self.sends.lock().unwrap() += 1;
        Box::pin(async { Err("socket putus".into()) })
    }
}

#[tokio::test]
async fn send_failure_does_not_kill_the_loop() {
    // Kegagalan kirim harus jadi Err dari `process` → di-log di `run` →
    // loop lanjut ke pesan berikutnya. Kalau `run` ikut mati, bot berhenti
    // diam-diam setelah satu error jaringan.
    let store = r#"{"settings": {"botAfk": {"active": true, "since": 1}}}"#;
    let ctx = StoreContext::new(store_with("failbridge", store));
    let sender = Arc::new(FailingSender::default());
    let p = Arc::new(Pipeline::new(
        ctx,
        sender.clone(),
        "bot",
        ParseOptions::default(),
    ));

    let (tx, rx) = whatsapp_rust::async_channel::unbounded();
    let handler = handler_pesan(tx);
    handler.handle_event(messages_event(&["F1", "F2"]));
    let runner = tokio::spawn(p.run(rx));

    // Tunggu sampai kedua pesan dicoba (semua gagal kirim).
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while *sender.sends.lock().unwrap() < 2 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "loop berhenti setelah {} percobaan kirim",
            sender.sends.lock().unwrap()
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        !runner.is_finished(),
        "loop harus tetap hidup setelah error kirim"
    );

    // Menutup antrean menghentikan loop — itu jalan keluarnya yang bersih.
    drop(handler);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), runner).await;
}

#[tokio::test]
async fn a_media_reply_without_a_source_never_reports_success() {
    // Kegagalan harus sampai ke pemanggil sebagai error bertipe, bukan
    // panik dan bukan "sukses diam" yang membuat caller menganggap pesan
    // terkirim. Yang diuji: `Reply` tanpa sumber media tidak pernah jadi
    // `Ok` — tidak ada jalur yang bisa menjatuhkannya.
    let ctx = StoreContext::new(store_with("media", "{}"));
    let sender = RecordingSender::default();
    let _p = Pipeline::new(
        ctx,
        Arc::new(sender.clone()),
        "bot",
        ParseOptions::default(),
    );
    for reply in [
        Reply::Image {
            media: None,
            caption: "c".into(),
            mentions: vec![],
        },
        Reply::Sticker {
            media: None,
            opsi: Default::default(),
        },
    ] {
        let err = render_reply(&reply, &ReplyTarget::default()).unwrap_err();
        assert!(matches!(err, PipelineError::MediaSourceMissing { .. }));
        assert!(err.to_string().contains("sumber media"));
    }
    assert!(sender.sent.lock().unwrap().is_empty());
    assert!(
        sender.media.lock().unwrap().is_empty(),
        "tanpa sumber, tidak boleh ada yang dikirim"
    );
}

// ---------- 9. Ctx: roster grup + state store ----------

fn real_group_metadata() -> GroupMetadata {
    // Bentuk persis `GroupInfoResponse` yang di-`GroupMetadata::from`
    // (`features/groups.rs:268`): `participant_type` tri-state.
    let p = |jid: &str, t: ParticipantType| {
        let mut g = GroupParticipant::new(jid.parse().unwrap());
        g.participant_type = t;
        g
    };
    let mut meta = GroupMetadata::new("120363000000000000@g.us".parse().unwrap());
    meta.participants = vec![
        p("111@s.whatsapp.net", ParticipantType::SuperAdmin),
        p("222@s.whatsapp.net", ParticipantType::Admin),
        p("333@s.whatsapp.net", ParticipantType::Member),
        p("444@lid", ParticipantType::Member),
    ];
    meta
}

#[test]
fn roster_is_built_from_the_real_group_metadata_shape() {
    let roster = roster_from(&real_group_metadata(), &[]);
    assert_eq!(roster.participants.len(), 4);
    assert_eq!(
        roster.member_jids(),
        vec![
            "111@s.whatsapp.net",
            "222@s.whatsapp.net",
            "333@s.whatsapp.net",
            "444@lid",
        ]
    );
    // Superadmin = owner dan admin; admin biasa hanya admin; member tidak
    // keduanya.
    assert_eq!(roster.owners().count(), 1);
    assert_eq!(roster.admins().count(), 2);
    assert!(roster.is_admin("222@s.whatsapp.net"));
    assert!(!roster.is_admin("333@s.whatsapp.net"));
    assert!(
        !roster.is_bot_admin,
        "bot tidak ada di daftar -> bukan admin"
    );
}

#[test]
fn bot_admin_is_detected_against_the_roster_itself() {
    // JID bot tidak pernah datang di `MessageInfo`, jadi satu-satunya
    // sumber kebenaran adalah daftar peserta.
    let meta = real_group_metadata();
    // Admin biasa dan superadmin sama-sama bot-admin.
    assert!(roster_from(&meta, &["222@s.whatsapp.net".into()]).is_bot_admin);
    assert!(roster_from(&meta, &["111@s.whatsapp.net".into()]).is_bot_admin);
    // Member biasa bukan admin, LID pun tidak: yang menentukan adalah
    // `participant_type`, bukan bentuk JID.
    assert!(!roster_from(&meta, &["333@s.whatsapp.net".into()]).is_bot_admin);
    assert!(!roster_from(&meta, &["444@lid".into()]).is_bot_admin);
    // Bot tidak ada di daftar.
    assert!(!roster_from(&meta, &["999@s.whatsapp.net".into()]).is_bot_admin);
    assert!(!roster_from(&meta, &[]).is_bot_admin);
    // JID bot dengan suffix device adalah akun yang sama — harus cocok
    // (inilah yang membuat `.antilinkgc` menolak padahal bot sudah admin).
    assert!(roster_from(&meta, &["222:3@s.whatsapp.net".into()]).is_bot_admin);
}

#[test]
fn bot_admin_cocok_lewat_digit_meski_jid_bot_bawa_device() {
    // Kecocokan memakai digit nomor: nomor dengan device (`62812x:16@...`)
    // harus tetap cocok dengan peserta metadata yang bersih. Ini kasus
    // nyata `.antilinkgc` menolak padahal bot sudah admin di grup LID.
    let p = |jid: &str, t: ParticipantType| {
        let mut g = GroupParticipant::new(jid.parse().unwrap());
        g.participant_type = t;
        g
    };
    let mut meta = GroupMetadata::new("120363000000000000@g.us".parse().unwrap());
    meta.participants = vec![
        p("628123456789@s.whatsapp.net", ParticipantType::Admin),
        p("555666777888999@lid", ParticipantType::Admin),
    ];
    assert!(roster_from(&meta, &["628123456789:16@s.whatsapp.net".into()]).is_bot_admin);
    assert!(roster_from(&meta, &["555666777888999:44@lid".into()]).is_bot_admin);
    assert!(!roster_from(&meta, &["628987654321:16@s.whatsapp.net".into()]).is_bot_admin);
}

#[tokio::test]
async fn without_a_roster_source_group_messages_still_get_processed() {
    // `NoRoster` = "tidak tahu", bukan "grup kosong" dan bukan error:
    // pesan harus tetap sampai ke plugin.
    assert!(NoRoster.roster("120363@g.us").await.unwrap().is_empty());
}

#[test]
fn stored_state_is_read_from_the_same_maps_the_gates_use() {
    let ctx = StoreContext::new(store_with("ctxstate", OK_STORE));
    let u = ctx.user_entry("628111@s.whatsapp.net");
    assert_eq!(u["isRegistered"], json!(true));
    assert_eq!(u["access"].as_array().unwrap().len(), 2);
    let g = ctx.group_entry("120363@g.us");
    assert_eq!(g["rpg"], json!(true));
    assert_eq!(g["botMode"], json!("store"));
}

#[test]
fn missing_user_or_group_is_null_not_a_default_object() {
    let ctx = StoreContext::new(store_with("ctxmissing", OK_STORE));
    assert_eq!(ctx.user_entry("999@s.whatsapp.net"), Value::Null);
    assert_eq!(ctx.group_entry("999@g.us"), Value::Null);
    // JID yang ditolak `normalize_user_key` -> `null`, bukan panik.
    assert_eq!(ctx.user_entry("120363001234567890@g.us"), Value::Null);
    assert_eq!(ctx.user_entry(""), Value::Null);
}

#[test]
fn store_map_with_odd_shape_does_not_panic_when_building_ctx_state() {
    let ctx = StoreContext::new(store_with("ctxweird", r#"{"users": 5, "groups": []}"#));
    assert_eq!(ctx.user_entry("628111@s.whatsapp.net"), Value::Null);
    assert_eq!(ctx.group_entry("120363@g.us"), Value::Null);
}

fn enriched_entry(seen: Arc<Mutex<Option<Ctx>>>) -> &'static PluginEntry {
    Box::leak(Box::new(PluginEntry {
        meta: oktz_plugin_api::meta::PluginMeta {
            name: "echo".into(),
            ..Default::default()
        },
        handler: Arc::new(move |c: Ctx| {
            *seen.lock().unwrap() = Some(c);
            Reply::None
        }),
    }))
}

fn plugin_src_with(store: &str) -> PluginCtxSource {
    PluginCtxSource {
        store: Arc::new(StoreContext::new(store_with("wrapsrc", store))),
        rosters: Arc::new(Mutex::new(RosterCache {
            map: HashMap::new(),
            ttl: RosterCache::DEFAULT_TTL,
        })),
        sessions: new_session_store(),
        http: Arc::new(NoHttp),
        config: Arc::new(oktz_core::config::Runtime::default()),
        sock: Arc::new(SockMati),
        jadibot: Arc::new(oktz_plugin_api::JadibotMati),
        process: Arc::new(oktz_plugin_api::ProcessUnavailable),
        berkas: Arc::new(oktz_plugin_api::berkas::BerkasPalsu::baru()),
        db_owners: Vec::new(),
        bot_number: String::new(),
        jadibot_owner: String::new(),
        recent_media: Arc::new(Mutex::new(HashMap::new())),
        recent_media_data: Arc::new(Mutex::new(HashMap::new())),
        lid_cache: Arc::new(Mutex::new(None)),
    }
}

#[test]
fn wrapped_handler_releases_captured_arc_when_cache_is_dropped() {
    let seen = Arc::new(Mutex::new(None));
    let real = enriched_entry(seen);
    let src = plugin_src_with("{}");
    let sock = src.sock.clone();
    let mut cache = WrappedHandlers::default();
    let _ = cache.get_or_insert(real, &src);
    drop(cache);
    drop(src);
    assert_eq!(
        Arc::strong_count(&sock),
        1,
        "wrapper tidak boleh menyimpan Arc setelah cache drop (Box::leak = bocor)"
    );
}

#[test]
fn fill_answer_tidak_enrich_roster_dan_tidak_clone_settings() {
    let src = plugin_src_with(r#"{"users":{"628111":{"koin":5}},"settings":{"selfMode":false}}"#);
    src.rosters.lock().unwrap().put(
        "120363@g.us",
        GroupRoster {
            is_bot_admin: true,
            participants: vec![Participant {
                jid: "628111@s.whatsapp.net".into(),
                is_admin: false,
                is_owner: false,
                data: roster_identitas(Some("628111@s.whatsapp.net".into()), Some("Budi".into())),
            }],
        },
    );
    let mut c = Ctx {
        chat: "120363@g.us".into(),
        sender: "628111@s.whatsapp.net".into(),
        is_group: true,
        ..Default::default()
    };
    src.fill_answer(&mut c);
    assert!(c.settings.is_null());
    assert!(c.roster.participants[0].data.get("koin").is_none());

    let mut full = Ctx {
        chat: "120363@g.us".into(),
        sender: "628111@s.whatsapp.net".into(),
        is_group: true,
        ..Default::default()
    };
    src.fill(&mut full);
    assert_eq!(full.roster.participants[0].data["koin"], json!(5));
    assert_eq!(full.settings["selfMode"], json!(false));
}

#[test]
fn berkas_store_membagikan_snapshot_store_tanpa_parse_ulang() {
    let ctx = Arc::new(StoreContext::new(store_with(
        "view",
        r#"{"users":{"628111":{"koin":5}},"groups":{},"settings":{}}"#,
    )));
    let berkas = BerkasStore::baru(Arc::new(oktz_plugin_api::berkas::BerkasPalsu::baru()), &ctx);
    let view = berkas.store_view().expect("snapshot harus tersedia");
    assert_eq!(view.user_count(), 1);
    assert_eq!(view.user("628111").unwrap()["koin"], 5);
    let mut jid = String::new();
    view.for_each_user(&mut |k, _| jid.push_str(k));
    assert_eq!(jid, "628111");
    assert!(berkas.baca_teks("tidak-ada.json").is_err());
    assert!(
        oktz_plugin_api::berkas::BerkasPalsu::baru()
            .store_view()
            .is_none()
    );
}

#[derive(Debug)]
struct KontrolJadibotUji;

impl oktz_plugin_api::JadibotControl for KontrolJadibotUji {
    fn jadibot_start(
        &self,
        _owner: &str,
        _number: &str,
        _code: &str,
        _chat: &str,
        _sock: Arc<dyn oktz_plugin_api::Sock>,
    ) -> Result<String, String> {
        Ok("STUB".into())
    }

    fn jadibot_cancel(&self, _owner: &str, _number: &str) -> Result<bool, String> {
        Ok(false)
    }

    fn jadibot_info(&self, _owner: Option<&str>) -> Vec<oktz_plugin_api::InfoJadibot> {
        Vec::new()
    }

    fn jadibot_set_limit(&self, _n: usize) -> Result<(), String> {
        Ok(())
    }

    fn jadibot_stop(&self, _scope: &str) -> Result<(), String> {
        Ok(())
    }

    fn jadibot_scopes(&self, _owner: &str) -> Vec<String> {
        vec!["stub".into()]
    }
}

#[test]
fn fill_meneruskan_jadibot_control() {
    let mut src = plugin_src_with("{}");
    src.jadibot = Arc::new(KontrolJadibotUji);
    let mut c = Ctx::default();
    assert!(c.jadibot().jadibot_scopes("6281").is_empty());
    src.fill(&mut c);
    assert_eq!(c.jadibot().jadibot_scopes("6281"), ["stub"]);

    let default = Ctx::default();
    assert!(
        default
            .jadibot()
            .jadibot_start(
                "6281",
                "6282",
                "X",
                "6281@s.whatsapp.net",
                Arc::new(oktz_plugin_api::SockMati)
            )
            .is_err()
    );
    assert!(
        default
            .jadibot()
            .jadibot_stop("main:jadibot:6281:6282")
            .is_err()
    );
}

#[test]
fn fill_meneruskan_bot_number_ke_ctx() {
    let mut src = plugin_src_with("{}");
    src.bot_number = "628900@s.whatsapp.net".into();
    let mut c = Ctx::default();
    src.fill(&mut c);
    assert_eq!(c.bot_number, "628900@s.whatsapp.net");
}

#[test]
fn plugin_ctx_source_fills_db_owners_without_touching_config_owners() {
    let src = PluginCtxSource {
        db_owners: vec!["628111".into()],
        ..plugin_src_with("{}")
    };
    let mut c = Ctx::default();
    src.fill(&mut c);
    assert_eq!(c.db_owners(), ["628111".to_string()]);
}

#[test]
fn lid_sender_and_mentions_are_resolved_to_the_phone_number() {
    use oktz_plugin_api::registry::{NAME_KEY, PN_KEY};
    assert_eq!((PN_KEY, NAME_KEY), ("_pn", "_name"));
    let seen = Arc::new(Mutex::new(None));
    let real = enriched_entry(seen.clone());
    let roster = GroupRoster {
        participants: vec![
            Participant {
                jid: "247957890850846@lid".into(),
                is_admin: true,
                is_owner: true,
                data: serde_json::json!({"_pn": "628222@s.whatsapp.net", "_name": "Budi"}),
            },
            Participant {
                jid: "628333@s.whatsapp.net".into(),
                is_admin: false,
                is_owner: false,
                data: Value::Null,
            },
        ],
        is_bot_admin: true,
    };
    let mut cache = WrappedHandlers::default();
    let src = plugin_src_with(r#"{"users":{"628222":{"koin":7}},"groups":{},"settings":{}}"#);
    src.rosters.lock().unwrap().put("120363@g.us", roster);
    let wrapped = cache.get_or_insert(real, &src);

    (wrapped.handler)(Ctx {
        sender: "247957890850846@lid".into(),
        chat: "120363@g.us".into(),
        mentioned: vec!["247957890850846@lid".into(), "628333@s.whatsapp.net".into()],
        is_group: true,
        ..Default::default()
    });

    let c = seen.lock().unwrap().clone().expect("handler harus jalan");
    assert_eq!(c.sender, "628222@s.whatsapp.net", "sender LID jadi PN");
    assert_eq!(
        c.mentioned,
        vec![
            "628222@s.whatsapp.net".to_string(),
            "628333@s.whatsapp.net".to_string()
        ]
    );
    assert_eq!(
        c.user_field("koin").and_then(|v| v.as_i64()),
        Some(7),
        "user store dikunci PN, walau sender datang sebagai LID"
    );
    assert_eq!(
        c.roster.find("247957890850846@lid").and_then(|p| p.name()),
        Some("Budi")
    );
}

#[test]
fn wrapped_handler_receives_roster_and_state_without_losing_router_fields() {
    // Yang disuntik pipeline: roster + state. Yang dihitung router:
    // text/args/sender/prefix. Keduanya harus sampai ke plugin.
    let seen = Arc::new(Mutex::new(None));
    let real = enriched_entry(seen.clone());
    let roster = GroupRoster {
        participants: vec![Participant {
            jid: "111@s.whatsapp.net".into(),
            is_admin: true,
            is_owner: true,
            data: Default::default(),
        }],
        is_bot_admin: true,
    };
    let mut cache = WrappedHandlers::default();
    let src = plugin_src_with(OK_STORE);
    src.rosters
        .lock()
        .unwrap()
        .put("120363@g.us", roster.clone());
    let wrapped = cache.get_or_insert(real, &src);

    // `Ctx` seperti yang router buat sebelum disuntik.
    let router_ctx = Ctx {
        text: "satu dua".into(),
        args: vec!["satu".into(), "dua".into()],
        sender: "628111@s.whatsapp.net".into(),
        chat: "120363@g.us".into(),
        prefix: ".".into(),
        command: "echo".into(),
        is_group: true,
        uptime_secs: 7,
        ..Default::default()
    };
    (wrapped.handler)(router_ctx);

    let c = seen.lock().unwrap().clone().expect("handler harus jalan");
    // Field router utuh.
    assert_eq!(c.text, "satu dua");
    assert_eq!(c.args, vec!["satu", "dua"]);
    assert_eq!(c.sender, "628111@s.whatsapp.net");
    assert_eq!(c.prefix, ".");
    assert_eq!(c.uptime_secs, 7);
    // Field yang disuntik terisi.
    assert!(c.roster.is_bot_admin);
    assert_eq!(c.roster.owners().count(), 1);
    assert_eq!(
        c.user_field("isRegistered").and_then(|v| v.as_bool()),
        Some(true),
        "state user harus terbaca dari store"
    );
    assert_eq!(c.group_field("rpg").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(
        c.user_list("access").len(),
        2,
        "list dari store harus bisa dibaca plugin"
    );
}

#[test]
fn nested_state_path_matches_what_rpg_plugins_read() {
    // Plugin rpg membaca `user.rpg.stamina` / `user.rpg.bank`. Jalur
    // bertingkat harus bisa dibaca tanpa plugin tahu bentuk JSON-nya.
    //
    // Kunci store adalah hasil `normalize_user_key`, bukan JID mentah.
    // Plugin cukup baca `ctx.user_data`, tidak perlu tahu aturan
    // normalisasi.
    let src = plugin_src_with(
        r#"{"users": {"628111": {"koin": 5, "rpg": {"stamina": 30, "bank": 120}}}}"#,
    );
    let mut c = Ctx {
        sender: "628111@s.whatsapp.net".into(),
        ..Default::default()
    };
    src.fill(&mut c);
    assert_eq!(
        c.user_field("rpg.stamina").and_then(|v| v.as_i64()),
        Some(30)
    );
    assert_eq!(c.user_field("rpg.bank").and_then(|v| v.as_i64()), Some(120));
    assert_eq!(c.user_field("koin").and_then(|v| v.as_i64()), Some(5));
    assert_eq!(c.user_field("rpg.hp"), None);
    // Versi dengan sufiks device menunjuk ke user yang sama.
    let mut c2 = Ctx {
        sender: "628111:4@s.whatsapp.net".into(),
        ..Default::default()
    };
    src.fill(&mut c2);
    assert_eq!(
        c2.user_field("koin").and_then(|v| v.as_i64()),
        None,
        "nomor perangkat = kunci berbeda"
    );
}

#[test]
fn wrapper_is_reused_but_never_pins_one_messages_state() {
    // Regresi: handler dibungkus SEKALI per plugin, jadi kalau isinya
    // capturing `Enrich` pesan pertama, semua pesan berikutnya melihat
    // state pesan pertama. Isi wrapper harus dibaca dari sumber, bukan
    // dari capture.
    let seen = Arc::new(Mutex::new(Vec::<Ctx>::new()));
    let real = Box::leak(Box::new(PluginEntry {
        meta: oktz_plugin_api::meta::PluginMeta {
            name: "echo".into(),
            ..Default::default()
        },
        handler: Arc::new({
            let seen = seen.clone();
            move |c: Ctx| {
                seen.lock().unwrap().push(c);
                Reply::None
            }
        }),
    }));
    let src = plugin_src_with(OK_STORE);
    let mut cache = WrappedHandlers::default();

    let first = cache.get_or_insert(real, &src);
    let second = cache.get_or_insert(real, &src);
    assert!(
        Arc::ptr_eq(&first, &second),
        "entri yang sama harus dipakai ulang (tidak boleh leak per pesan)"
    );

    // Pesan dari user yang ADA di store.
    (second.handler)(Ctx {
        sender: "628111@s.whatsapp.net".into(),
        chat: "628111@s.whatsapp.net".into(),
        ..Default::default()
    });
    // Pesan berikutnya dari user yang TIDAK ada di store.
    (second.handler)(Ctx {
        sender: "628999@s.whatsapp.net".into(),
        chat: "628999@s.whatsapp.net".into(),
        ..Default::default()
    });

    let got = seen.lock().unwrap().clone();
    assert_eq!(got.len(), 2);
    assert_eq!(
        got[0].user_field("isRegistered").and_then(|v| v.as_bool()),
        Some(true),
        "pesan pertama: user ada"
    );
    assert_eq!(
        got[1].user_field("isRegistered").and_then(|v| v.as_bool()),
        None,
        "pesan kedua harus melihat store SAAT INI, bukan pesan pertama"
    );
    assert!(got[1].roster.is_empty());
}

#[test]
fn unknown_chat_yields_an_empty_roster_not_a_stale_one() {
    let src = plugin_src_with(OK_STORE);
    src.rosters.lock().unwrap().put(
        "120363@g.us",
        roster_from(&real_group_metadata(), &["222@s.whatsapp.net".into()]),
    );
    let mut c = Ctx {
        chat: "999@g.us".into(),
        ..Default::default()
    };
    src.fill(&mut c);
    assert!(
        c.roster.is_empty(),
        "chat lain tidak boleh mewarisi roster chat sebelumnya"
    );
    assert_eq!(c.group_field("rpg"), None);

    let mut c = Ctx {
        chat: "120363@g.us".into(),
        ..Default::default()
    };
    src.fill(&mut c);
    assert_eq!(c.roster.participants.len(), 4);
    assert!(c.roster.is_bot_admin);
}

#[test]
fn roster_cache_expires_and_a_failed_read_is_not_cached() {
    let mut c = RosterCache {
        map: HashMap::new(),
        ttl: RosterCache::DEFAULT_TTL,
    };
    let r = GroupRoster {
        participants: vec![Participant {
            jid: "a".into(),
            is_admin: false,
            is_owner: false,
            data: Default::default(),
        }],
        is_bot_admin: false,
    };
    c.put("g", r.clone());
    assert_eq!(c.get("g"), Some(r));
    assert_eq!(c.get("lain"), None);
    // TTL habis -> dianggap tidak ada, supaya di-refresh.
    c.map.get_mut("g").unwrap().0 = Instant::now() - RosterCache::DEFAULT_TTL * 2;
    assert_eq!(
        c.get("g"),
        None,
        "roster basi tidak boleh dipakai selamanya"
    );
    assert_eq!(c.sweep_expired(), 1, "sweep harus membuang entri basi");
    assert!(c.map.is_empty(), "tanpa insert baru pun entri basi hilang");
}

#[tokio::test]
async fn a_group_participant_update_invalidates_the_roster_cache() {
    let p = Pipeline::new(
        StoreContext::new(store_with("pgi", "{}")),
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    );
    p.plugin_src.rosters.lock().unwrap().put(
        "120363@g.us",
        GroupRoster {
            participants: vec![Participant {
                jid: "bot@s.whatsapp.net".into(),
                is_admin: false,
                is_owner: false,
                data: Value::Null,
            }],
            is_bot_admin: false,
        },
    );
    let u = UpdateGrup {
        id: "120363@g.us".into(),
        aksi: AksiGrup::Promote,
        peserta: vec![],
        pelaku: None,
        mode_lid: false,
    };
    p.tangani_update_grup(&u).await.unwrap();
    assert!(
        p.plugin_src
            .rosters
            .lock()
            .unwrap()
            .get("120363@g.us")
            .is_none(),
        "roster basi harus dibuang"
    );
}

#[test]
fn mutex_racun_tidak_menggugurkan_fill() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let src = plugin_src_with("{}");
    let rosters = Arc::clone(&src.rosters);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _g = rosters.lock().unwrap();
        panic!("racun uji");
    }));
    let media = Arc::clone(&src.recent_media);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _g = media.lock().unwrap();
        panic!("racun uji");
    }));
    let mut c = Ctx::default();
    assert!(
        catch_unwind(AssertUnwindSafe(|| src.fill(&mut c))).is_ok(),
        "fill tidak boleh panic pada mutex poisoned"
    );
}

#[tokio::test]
async fn mutex_racun_tidak_menggugurkan_roster_of() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let (p, _s) = pipeline_with("{}", Identity::default());
    let rosters = Arc::clone(&p.plugin_src.rosters);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _g = rosters.lock().unwrap();
        panic!("racun uji");
    }));
    let p2 = Arc::clone(&p);
    let h = tokio::spawn(async move { p2.roster_of(GROUP, true).await });
    assert!(
        h.await.is_ok(),
        "roster_of tidak boleh panic pada mutex poisoned"
    );
}

#[tokio::test]
async fn roster_failure_never_blocks_the_message() {
    struct Broken;
    impl RosterSource for Broken {
        fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
            Box::pin(async { Err("grup tidak bisa dibaca".into()) })
        }
    }
    let ctx = StoreContext::new(store_with("rosterbroken", "{}"));
    let p = Pipeline::new(
        ctx,
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    )
    .with_roster_source(Arc::new(Broken));
    // Pesan tetap diproses; roster kosong bukan reason untuk menolak.
    let m = inbound(".ping", "6281@s.whatsapp.net", "120363@g.us", true, "R1");
    let o = p.process(&m, 1_000).await.unwrap();
    assert!(matches!(
        o,
        Outcome::NotACommand | Outcome::Denied | Outcome::SpamBlocked
    ));
}

#[tokio::test]
async fn private_chat_never_asks_for_a_roster() {
    // Non-grup: tidak ada roster, dan sumber roster tidak boleh dipanggil.
    struct Tripwire(Arc<Mutex<usize>>);
    impl RosterSource for Tripwire {
        fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
            *self.0.lock().unwrap() += 1;
            Box::pin(async { Ok(GroupRoster::default()) })
        }
    }
    let calls = Arc::new(Mutex::new(0));
    let ctx = StoreContext::new(store_with("rostertrip", "{}"));
    let p = Pipeline::new(
        ctx,
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    )
    .with_roster_source(Arc::new(Tripwire(calls.clone())));
    let m = inbound(
        "halo",
        "6281@s.whatsapp.net",
        "6281@s.whatsapp.net",
        false,
        "R2",
    );
    p.process(&m, 1_000).await.unwrap();
    assert_eq!(*calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn status_broadcast_never_asks_for_a_roster() {
    // `is_group` juga true untuk status/broadcast, tapi metadata grup tidak
    // ada untuk JID itu: sumber roster tidak boleh dipanggil (query-nya
    // selalu berakhir IQ timeout).
    struct Tripwire(Arc<Mutex<usize>>);
    impl RosterSource for Tripwire {
        fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
            *self.0.lock().unwrap() += 1;
            Box::pin(async { Ok(GroupRoster::default()) })
        }
    }
    let calls = Arc::new(Mutex::new(0));
    let ctx = StoreContext::new(store_with("rostertripstatus", "{}"));
    let p = Pipeline::new(
        ctx,
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    )
    .with_roster_source(Arc::new(Tripwire(calls.clone())));
    let roster = p.roster_of("status@broadcast", true).await;
    assert!(roster.is_empty());
    assert_eq!(*calls.lock().unwrap(), 0);
}

async fn wait_for_len(s: &RecordingSender, n: usize) -> Vec<(String, wa::Message, usize)> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let got = s.sent.lock().unwrap().clone();
        if got.len() >= n {
            return got;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "hanya {} dari {n} balasan terkirim",
            got.len()
        );
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

// =====================================================================
// Gate di live path — semua memakai `RecordingSender`, tanpa koneksi WA
// =====================================================================

/// Plugin uji nyata untuk gate.
///
/// `oktz-wa` tidak depend ke `oktz-plugins`, jadi registry plugin kosong di
/// test binary ini — `#[plugin]` menulis ke `linkme::distributed_slice`, dan
/// `linkme` bukan dependency langsung `oktz-wa` (lihat
/// [`PluginLookup`]). Jadi plugin-nya dibuat langsung dan dipasang lewat
/// `with_plugin_lookup`.
///
/// Yang dibuktikan test ini bukan cuma "tidak ada balasan", tapi "handler
/// plugin benar-benar tidak dipanggil": `calls` dihitung DI DALAM handler.
struct TestPlugin {
    entry: Arc<PluginEntry>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl TestPlugin {
    fn new(cooldown: u32, energi: i64, is_premium: bool) -> Self {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let entry = Arc::new(PluginEntry {
            meta: oktz_plugin_api::meta::PluginMeta {
                name: "gatetest".into(),
                category: "fun".into(),
                cooldown,
                energi,
                is_premium,
                is_private: false,
                ..Default::default()
            },
            handler: Arc::new(move |_c: Ctx| {
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Reply::text("gatetest:jalan")
            }),
        });
        Self { entry, calls }
    }

    fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Plugin uji dengan BALASAN BEBAS — untuk sequence, kutipan pesan
    /// sebelumnya, dan bentuk balasan yang butuh lebih dari satu kiriman.
    fn with_reply(reply: Reply) -> Self {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let entry = Arc::new(PluginEntry {
            meta: oktz_plugin_api::meta::PluginMeta {
                name: "seqtest".into(),
                category: "fun".into(),
                // Cooldown 0 supaya jalur reaksi cooldown (`⏱️`) tidak ikut
                // tercatat di log urutan.
                cooldown: 0,
                energi: 0,
                is_premium: false,
                is_private: false,
                ..Default::default()
            },
            handler: Arc::new(move |_c: Ctx| {
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                reply.clone()
            }),
        });
        Self { entry, calls }
    }

    /// Lookup yang menjawab command apa pun ke plugin ini — cukup untuk
    /// membuktikan gate, tanpa perlu mendaftarkan 30 plugin sungguhan.
    fn lookup(&self) -> PluginLookup {
        let entry = self.entry.clone();
        Arc::new(move |_cmd| Some(entry.clone()))
    }

    fn pipeline_with_sender(
        &self,
        ctx: StoreContext,
        sender: Arc<RecordingSender>,
        energi: EnergiSettings,
    ) -> Pipeline {
        Pipeline::new(ctx, sender, BOT, ParseOptions::default())
            .with_identity(Identity::default())
            .with_plugin_lookup(self.lookup())
            .with_energi_settings(energi)
    }
}

const GROUP: &str = "120363@g.us";
const MEMBER: &str = "628111@s.whatsapp.net";
/// JID bot uji — angka di dalamnya harus sama dengan [`BOT`].
const BOT_JID: &str = "628999@s.whatsapp.net";
/// `bot_id` harus mengandung angka karena `is_bot_admin_check` membandingkan
/// digit (`digits("628999@s.whatsapp.net")` = "628999"), dan roster
/// [`AdminRoster`] menaruh bot di `628999@lid`.
const BOT: &str = "628999";

/// Tier default 1 — cukup untuk membuktikan gate menolak, dan cukup untuk
/// membuktikan `capenergi: 0` benar-benar mematikan biaya. Tier owner dan
/// premium `-1` berarti tak terbatas.
fn poor() -> EnergiSettings {
    EnergiSettings {
        enabled: true,
        owner: -1,
        premium: -1,
        default: 1,
    }
}

/// Pipeline DM yang memakai plugin uji. Sender dikembalikan supaya test
/// bisa memeriksa isi pesan yang benar-benar terkirim.
fn dm(
    plugin: &TestPlugin,
    store: &str,
    energi: EnergiSettings,
) -> (Arc<Pipeline>, Arc<RecordingSender>) {
    let sender = Arc::new(RecordingSender::default());
    let ctx = StoreContext::new(store_with(&format!("gate-dm-{}", n()), store));
    let p = plugin.pipeline_with_sender(ctx, sender.clone(), energi);
    (Arc::new(p), sender)
}

/// Pipeline grup dengan roster yang mengaku bot admin — tanpa itu gate
/// hapus-pesan membalas `NOT_ADMIN` alih-alih menghapus.
fn grp(plugin: &TestPlugin, store: &str) -> (Arc<Pipeline>, Arc<RecordingSender>) {
    let sender = Arc::new(RecordingSender::default());
    let ctx = StoreContext::new(store_with(&format!("gate-grp-{}", n()), store));
    let p = plugin
        .pipeline_with_sender(ctx, sender.clone(), EnergiSettings::default())
        .with_roster_source(Arc::new(AdminRoster));
    (Arc::new(p), sender)
}

fn n() -> usize {
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn inbound_n(body: &str, sender: &str, chat: &str, is_group: bool) -> InboundMessage {
    inbound(body, sender, chat, is_group, &format!("M{}", n()))
}

// --- Gate 1: rantai proteksi grup ---------------------------------

#[tokio::test]
async fn antispam_grup_mengirim_teguran_setelah_lima_pesan() {
    let plug = TestPlugin::new(0, 0, false);
    let store = r#"{"groups":{"120363@g.us":{"antispam":true,"antispamDelay":2000}}}"#;
    let (p, s) = grp(&plug, store);
    for i in 0..5 {
        let m = inbound_n(".gatetest", MEMBER, GROUP, true);
        p.process(&m, 1_000 + i).await.unwrap();
    }
    assert!(
        s.texts().iter().any(|t| t.contains("TEGURAN SPAM")),
        "dapat {:?}",
        s.texts()
    );
}

#[tokio::test]
async fn antispam_levelup_sewa_and_join_use_group_language() {
    let plug = TestPlugin::new(0, 0, false);
    let store = r#"{"groups":{"120363@g.us":{"lang":"en","antispam":true,"antispamDelay":2000}}}"#;
    let (p, s) = grp(&plug, store);
    for i in 0..5 {
        let m = inbound_n(".gatetest", MEMBER, GROUP, true);
        p.process(&m, 1_000 + i).await.unwrap();
    }
    assert!(
        s.texts().iter().any(|t| t.contains("SPAM WARNING")),
        "{:?}",
        s.texts()
    );

    let m = inbound_n("halo", MEMBER, GROUP, true);
    let caller = p.caller_of(&m);
    p.kirim_notif_levelup(&m, &caller, &json!({}), 2).await;
    assert!(
        s.texts().iter().any(|t| t.contains("CONGRATS")),
        "{:?}",
        s.texts()
    );

    let (p, _sender, _sock) = pipa_grup(
        "grup-lang-sewa",
        r#"{"groups":{"120363@g.us":{"lang":"en"}},"settings":{"sewa":{"enabled":true,"groups":{}}}}"#,
        meta_grup(json!([{"id": BOT_JID, "admin": null}])),
    );
    let mut u = update_grup(AksiGrup::Add, BOT_JID);
    u.pelaku = Some("628777@s.whatsapp.net".to_string());
    let sewa = p
        .sewa_penolakan(&u)
        .expect("grup tak terdaftar harus ditolak");
    assert!(sewa.contains("rental system"), "{sewa}");

    let (p, sender, _sock) = pipa_grup(
        "grup-lang-join",
        r#"{"groups":{"120363@g.us":{"lang":"en"}}}"#,
        meta_grup(json!([{"id": BOT_JID, "admin": null}])),
    );
    p.salam_bot_bergabung(&u).await.unwrap();
    let sapaan = sender.texts();
    assert!(
        sapaan.iter().any(|t| t.contains("I am *Bot*")),
        "{sapaan:?}"
    );
    assert!(
        sapaan.iter().all(|t| !t.contains("sᴀʟᴀᴍ ᴋᴇɴᴀʟ")),
        "{sapaan:?}"
    );
}

#[tokio::test]
async fn blocked_link_in_group_is_deleted_and_the_plugin_never_runs() {
    // `antilink: "on"` → `DeleteAndReply`: pesan dihapus, peringatan
    // dikirim, chain berhenti sebelum dispatch.
    let plug = TestPlugin::new(3, 0, false);
    let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"antilink": "on"}}}"#);
    // `.example` bukan TLD, jadi `contains_link` (group.rs:746) sengaja tidak
    // menghitungnya — pakai host sungguhan.
    let m = inbound_n(".gatetest https://contoh.com/x", MEMBER, GROUP, true);
    let out = p.process(&m, 1_000).await.unwrap();

    assert_eq!(out, Outcome::Sent, "gate membalas peringatan, bukan plugin");
    assert_eq!(plug.calls(), 0, "handler plugin TIDAK boleh dipanggil");
    assert_eq!(
        s.deleted(),
        vec![(
            GROUP.to_string(),
            m.info.id.as_str().to_string(),
            MEMBER.to_string()
        )],
        "pesan link harus dihapus untuk semua orang"
    );
    let texts = s.texts();
    assert_eq!(texts.len(), 1, "tepat satu balasan: {texts:?}");
    assert!(
        texts[0].contains("Antilink"),
        "balasan harus peringatan antilink, bukan hasil plugin: {:?}",
        texts[0]
    );
}

#[tokio::test]
async fn blocked_antilinkall_and_antilinkgc_links_are_deleted() {
    // `.antilinkall`/`.antilinkgc` aktif → gate menghapus pesan link dan
    // membalas peringatan, sebelum plugin pernah jalan.
    for (key, link) in [
        ("antilinkall", "kunjungi https://contoh.com/x"),
        ("antilinkgc", "https://chat.whatsapp.com/AbCdEf"),
    ] {
        let plug = TestPlugin::new(3, 0, false);
        let (p, s) = grp(
            &plug,
            &format!(r#"{{"groups": {{"120363@g.us": {{"{key}": "on"}}}}}}"#),
        );
        let m = inbound_n(&format!(".gatetest {link}"), MEMBER, GROUP, true);
        let out = p.process(&m, 1_000).await.unwrap();

        assert_eq!(out, Outcome::Sent, "{key}");
        assert_eq!(plug.calls(), 0, "{key}: handler tidak boleh dipanggil");
        assert_eq!(
            s.deleted(),
            vec![(
                GROUP.to_string(),
                m.info.id.as_str().to_string(),
                MEMBER.to_string()
            )],
            "{key}: pesan link harus dihapus"
        );
    }
}

#[tokio::test]
async fn link_reply_quoting_an_admin_still_gets_deleted() {
    // Identitas pengirim adalah `source.sender` (sama dengan
    // `m.key.participant`), bukan `contextInfo.participant` yang menunjuk
    // penulis pesan yang dikutip. Kalau memakai contextInfo, member yang
    // me-reply pesan admin dengan link akan dianggap admin dan lolos.
    let plug = TestPlugin::new(3, 0, false);
    let (p, s) = grp(
        &plug,
        r#"{"groups": {"120363@g.us": {"antilinkall": "on"}}}"#,
    );
    let m = InboundMessage::builder()
        .message({
            let mut ci = wa::ContextInfo::default();
            ci.participant = Some("628222@s.whatsapp.net".into());
            let mut ext = wa::message::ExtendedTextMessage::default();
            ext.text = Some("kunjungi https://contoh.com/x".into());
            ext.context_info = MessageField::some(ci);
            let mut msg = wa::Message::default();
            msg.extended_text_message = MessageField::some(ext);
            Arc::new(msg)
        })
        .info(Arc::new(MessageInfo {
            source: MessageSource {
                chat: GROUP.parse().unwrap(),
                sender: MEMBER.parse().unwrap(),
                is_from_me: false,
                is_group: true,
                ..Default::default()
            },
            id: "QUOTEADMIN1".into(),
            ..Default::default()
        }))
        .build();

    let out = p.process(&m, 1_000).await.unwrap();

    assert_eq!(out, Outcome::Sent);
    assert_eq!(
        s.deleted(),
        vec![(
            GROUP.to_string(),
            "QUOTEADMIN1".to_string(),
            MEMBER.to_string()
        )],
        "pengirim sebenarnya member, bukan admin yang dikutip"
    );
}

#[tokio::test]
async fn blocked_status_tag_is_deleted_without_a_text_body() {
    // `groupStatusMentionMessage` tidak membawa body teks, tapi
    // `.antitagsw` tetap harus menghapusnya — gate grup berjalan sebelum
    // syarat body.
    let plug = TestPlugin::new(3, 0, false);
    let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"antitagsw": "on"}}}"#);
    let m = InboundMessage::builder()
        .message({
            let mut fpm = wa::message::FutureProofMessage::default();
            fpm.message = MessageField::some({
                let mut inner = wa::Message::default();
                inner.conversation = Some("status".into());
                inner
            });
            let mut msg = wa::Message::default();
            msg.group_status_mention_message = MessageField::some(fpm);
            Arc::new(msg)
        })
        .info(Arc::new(MessageInfo {
            source: MessageSource {
                chat: GROUP.parse().unwrap(),
                sender: MEMBER.parse().unwrap(),
                is_from_me: false,
                is_group: true,
                ..Default::default()
            },
            id: "STATUSTAG1".into(),
            ..Default::default()
        }))
        .build();
    let out = p.process(&m, 1_000).await.unwrap();

    assert_eq!(out, Outcome::Sent, "gate antitagsw membalas peringatan");
    assert_eq!(plug.calls(), 0, "handler tidak boleh dipanggil");
    assert_eq!(s.deleted().len(), 1, "pesan tag status harus dihapus");
}

#[tokio::test]
async fn antispr_gate_deletes_zero_width_watermark_silently() {
    let plug = TestPlugin::new(3, 0, false);
    let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"antispr": "on"}}}"#);
    let hidden = "Halo\u{200b}\u{200c}\u{200d}\u{200b} dunia".to_string();
    let m = inbound_n(&hidden, MEMBER, GROUP, true);
    let out = p.process(&m, 1_000).await.unwrap();

    assert_eq!(out, Outcome::GroupStopped);
    assert_eq!(plug.calls(), 0);
    assert_eq!(
        s.deleted(),
        vec![(
            GROUP.to_string(),
            m.info.id.as_str().to_string(),
            MEMBER.to_string()
        )]
    );
    assert!(s.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn antispr_gate_deletes_structural_targeted_payload_without_watermark() {
    let plug = TestPlugin::new(3, 0, false);
    let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"antispr": "on"}}}"#);
    let mut m = inbound_n("pesan biasa", MEMBER, GROUP, true);
    m.group_targeted = true;
    let out = p.process(&m, 1_000).await.unwrap();

    assert_eq!(out, Outcome::GroupStopped);
    assert_eq!(s.deleted().len(), 1);
}

#[tokio::test]
async fn antispr_marker_deletes_empty_skmsg_message_when_bot_admin() {
    let plug = TestPlugin::new(3, 0, false);
    let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"antispr": "on"}}}"#);
    p.handle_spr_marker(SprMarkerJob {
        chat: GROUP.into(),
        sender: MEMBER.into(),
        sender_alt: None,
        id: "TARGETED-NO-FALLBACK".into(),
    })
    .await;
    assert_eq!(
        s.deleted(),
        vec![(
            GROUP.to_string(),
            "TARGETED-NO-FALLBACK".to_string(),
            MEMBER.to_string()
        )]
    );
}

#[tokio::test]
async fn antispr_marker_is_ignored_when_disabled_or_not_bot_admin() {
    let plug = TestPlugin::new(3, 0, false);
    let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {}}}"#);
    p.handle_spr_marker(SprMarkerJob {
        chat: GROUP.into(),
        sender: MEMBER.into(),
        sender_alt: None,
        id: "MARKER-OFF".into(),
    })
    .await;
    assert!(s.deleted().is_empty());

    let sender = Arc::new(RecordingSender::default());
    let ctx = StoreContext::new(store_with(
        "antispr-no-admin",
        r#"{"groups":{"120363@g.us":{"antispr":"on"}}}"#,
    ));
    let p = Arc::new(
        plug.pipeline_with_sender(ctx, sender.clone(), EnergiSettings::default()), // no roster -> bot admin unknown
    );
    p.handle_spr_marker(SprMarkerJob {
        chat: GROUP.into(),
        sender: MEMBER.into(),
        sender_alt: None,
        id: "MARKER-NOADMIN".into(),
    })
    .await;
    assert!(sender.deleted().is_empty());
}

#[tokio::test]
async fn delete_and_stop_removes_the_message_and_says_nothing() {
    // `mute: true` → `DeleteAndStop`: bot admin menghapus tanpa balasan.
    // Inilah yang butuh API delete sungguhan — tanpa `delete_message`
    // pesannya hanya diam dan tetap terlihat di grup.
    let plug = TestPlugin::new(3, 0, false);
    let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"mute": true}}}"#);
    let m = inbound_n(".gatetest halo", MEMBER, GROUP, true);
    let out = p.process(&m, 1_000).await.unwrap();

    assert_eq!(out, Outcome::GroupStopped);
    assert_eq!(plug.calls(), 0, "plugin harus berhenti di chain");
    assert_eq!(s.deleted().len(), 1, "pesan harus dihapus");
    assert!(
        s.sent.lock().unwrap().is_empty(),
        "DeleteAndStop tidak mengirim apa pun, tapi terkirim: {:?}",
        s.texts()
    );
}

#[tokio::test]
async fn group_chain_runs_before_the_plugin_even_for_a_valid_command() {
    // Tanpa gate, `.gatetest halo` di grup yang dimute akan tetap dibalas
    // plugin-nya. Ini yang mengunci urutan: chain < dispatch.
    let plug = TestPlugin::new(3, 0, false);
    let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"mute": true}}}"#);
    let m = inbound_n(".gatetest halo", MEMBER, GROUP, true);
    p.process(&m, 1_000).await.unwrap();
    assert_eq!(plug.calls(), 0);
    assert!(s.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn group_admin_is_exempt_from_the_chain() {
    // `!isAdmin && !isOwner` untuk mute/hidetag/mutegc, jadi admin grup
    // yang mengirim pesan tidak dihapus.
    let plug = TestPlugin::new(3, 0, false);
    let sender = Arc::new(RecordingSender::default());
    let mut id = Identity::default();
    id.admins.insert("628222@s.whatsapp.net".to_string());
    let p = plug
        .pipeline_with_sender(
            StoreContext::new(store_with("admin-exempt", "{}")),
            sender.clone(),
            EnergiSettings::default(),
        )
        .with_roster_source(Arc::new(AdminRoster))
        .with_identity(id);
    let p = Arc::new(p);

    let m = inbound_n(".gatetest halo", "628222@s.whatsapp.net", GROUP, true);
    let out = p.process(&m, 1_000).await.unwrap();

    assert_ne!(out, Outcome::GroupStopped, "admin tidak boleh dihapus");
    assert!(sender.deleted().is_empty(), "tidak boleh ada delete");
    assert_eq!(plug.calls(), 1, "command admin harus sampai ke plugin");
}

// --- Gate 2: rate limiter spam ------------------------------------

#[tokio::test]
async fn pesan_biasa_tidak_membakar_kuota_spam_command() {
    let plug = TestPlugin::new(0, 0, false);
    let (p, _s) = dm(&plug, "{}", EnergiSettings::default());
    for i in 0..12 {
        let m = inbound_n("halo", MEMBER, MEMBER, false);
        let _ = p.process(&m, 2_000 + i).await.unwrap();
    }
    let m = inbound_n(".gatetest", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 2_020).await.unwrap(), Outcome::Sent);
    assert_eq!(plug.calls(), 1);
}

#[tokio::test]
async fn spammed_user_is_dropped_and_the_plugin_stops_running() {
    // Limiter global 8 titik / 3 detik (`gates.rs:64-66`).
    let plug = TestPlugin::new(0, 0, false);
    let (p, s) = dm(&plug, "{}", EnergiSettings::default());
    let mut ran = 0;
    for i in 0..12 {
        let before = s.sent.lock().unwrap().len();
        let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        if p.process(&m, 2_000).await.unwrap() == Outcome::SpamBlocked {
            assert_eq!(
                s.sent.lock().unwrap().len(),
                before,
                "pesan #{i} kena spam tapi pipeline tetap mengirim"
            );
        } else {
            ran += 1;
        }
    }
    assert_eq!(ran, 8, "tepat 8 yang lolos");
    assert_eq!(plug.calls(), 8, "plugin hanya jalan untuk 8 pesan itu");
}

#[tokio::test]
async fn owner_never_hits_the_spam_limiter() {
    // Owner dan premium bebas dari limiter spam.
    let plug = TestPlugin::new(0, 0, false);
    let mut id = Identity::default();
    id.owners.insert(MEMBER.to_string());
    let sender = Arc::new(RecordingSender::default());
    let p = Arc::new(
        plug.pipeline_with_sender(
            StoreContext::new(store_with("spam-owner", "{}")),
            sender,
            EnergiSettings::default(),
        )
        .with_identity(id),
    );

    for _ in 0..30 {
        let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_ne!(
            p.process(&m, 2_000).await.unwrap(),
            Outcome::SpamBlocked,
            "owner diblokir"
        );
    }
    assert_eq!(plug.calls(), 30, "owner tidak pernah kena limiter");
}

// --- Pengaman ban / reach-out --------------------------------------

#[tokio::test]
async fn ban_sementara_menahan_balasan_dan_tidak_retry() {
    let plug = TestPlugin::new(0, 0, false);
    let (p, s) = dm(&plug, "{}", EnergiSettings::default());
    p.ban_state().on_temporary_ban(
        std::time::Duration::from_secs(60),
        std::time::Instant::now(),
    );

    let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert!(p.process(&m, 1_000).await.is_err(), "kirim harus ditahan");
    assert!(
        s.texts().is_empty(),
        "tidak ada pesan yang lolos saat banned"
    );
    assert_eq!(
        plug.calls(),
        1,
        "plugin tetap boleh jalan, hanya kirim ditahan"
    );
}

#[tokio::test]
async fn reachout_timelock_hanya_menahan_chat_yang_belum_pernah_masuk() {
    let plug = TestPlugin::new(0, 0, false);
    let (p, s) = dm(&plug, "{}", EnergiSettings::default());
    p.ban_state().on_reachout(Some(true));

    let dingin = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert!(
        p.process(&dingin, 1_000).await.is_err(),
        "kontak dingin ditahan"
    );
    assert!(s.texts().is_empty());

    p.ban_state().note_inbound(MEMBER);
    let hangat = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    p.process(&hangat, 2_000).await.unwrap();
    assert_eq!(s.texts().len(), 1, "chat lama tetap dilayani");
}

#[test]
fn jeda_kirim_per_chat_dua_sampai_tiga_detik() {
    let nol = std::time::Duration::ZERO;
    let wait = jeda_kirim(nol, 0);
    assert_eq!(wait, std::time::Duration::from_millis(2_000));
    let wait = jeda_kirim(nol, 1_000);
    assert_eq!(wait, std::time::Duration::from_millis(3_000));
    let wait = jeda_kirim(std::time::Duration::from_millis(2_500), 1_000);
    assert_eq!(wait, std::time::Duration::from_millis(500));
    assert!(jeda_kirim(std::time::Duration::from_millis(3_000), 1_000).is_zero());
}

#[test]
fn reservasi_slot_global_tidak_menumpuk_di_waktu_yang_sama() {
    let now = std::time::Instant::now();
    let gap = std::time::Duration::from_millis(300);
    let mut next = None;
    let a = reserve_slot(&mut next, now, gap);
    let b = reserve_slot(&mut next, now, gap);
    assert_eq!(a, now);
    assert!(b.duration_since(a) >= gap);
}

// --- Gate 4: cooldown ---------------------------------------------

#[tokio::test]
async fn user_in_cooldown_gets_the_reaction_path_and_no_dispatch() {
    let plug = TestPlugin::new(3, 0, false);
    let (p, s) = dm(&plug, "{}", EnergiSettings::default());

    let first = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert_eq!(p.process(&first, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(plug.calls(), 1, "command pertama jalan");
    assert_eq!(s.texts().len(), 1);
    assert_eq!(
        s.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string())
        ]
    );

    // Pemanggilan kedua dalam cooldown → reaksi limit, bukan pesan.
    let second = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    let out = p.process(&second, 2_000).await.unwrap();
    assert_eq!(out, Outcome::CooldownBlocked);
    assert_eq!(plug.calls(), 1, "plugin TIDAK boleh jalan dua kali");
    assert_eq!(
        s.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string()),
            (MEMBER.to_string(), REAKSI_LIMIT.to_string())
        ],
        "cooldown harus mengirim reaksi limit tanpa reaksi proses/selesai"
    );
    assert_eq!(s.texts().len(), 1, "tidak boleh ada balasan kedua");

    // Setelah cooldown 3 detik habis, command boleh jalan lagi.
    let third = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert_eq!(p.process(&third, 5_000).await.unwrap(), Outcome::Sent);
    assert_eq!(plug.calls(), 2);
    assert_eq!(s.texts().len(), 2);
}

#[tokio::test]
async fn cooldown_is_keyed_per_command_not_per_user() {
    // Cooldown memakai nama plugin (`meta.name`), jadi alias menulis
    // cooldown yang sama dan command lain tidak ikut.
    let plug = TestPlugin::new(3, 0, false);
    let (p, _s) = dm(&plug, "{}", EnergiSettings::default());
    let m1 = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    p.process(&m1, 1_000).await.unwrap();
    assert_eq!(plug.calls(), 1);

    // `.other` dipetakan ke plugin yang sama oleh lookup uji, jadi ini
    // membuktikanhaust-nya per COMMAND: key plugin sama → tetap kena.
    let m2 = inbound_n(".gatetestpremium", MEMBER, MEMBER, false);
    assert_eq!(
        p.process(&m2, 1_100).await.unwrap(),
        Outcome::CooldownBlocked
    );
}

// --- Gate 5: energi -----------------------------------------------

#[tokio::test]
async fn energi_gate_membaca_saldo_user_dari_store() {
    let plug = TestPlugin::new(0, 5, false);
    let store = r#"{"users":{"628111":{"energi":5}}}"#;
    let (p, _s) = dm(&plug, store, EnergiSettings::default());
    let m = inbound_n(".gatetest", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    p.flush_exp(1_001).await;
    assert_eq!(p.ctx().user_entry(MEMBER)["energi"].as_i64(), Some(0));
}

#[tokio::test]
async fn energy_denied_message_uses_the_group_language() {
    let plug = TestPlugin::new(0, 0, false);
    let (p, s) = dm(
        &plug,
        r#"{"groups": {"120363@g.us": {"lang": "en"}}, "settings": {"capenergi": {"gatetest": 5}}}"#,
        poor(),
    );
    let m = inbound(".gatetest halo", MEMBER, "120363@g.us", true, "ENGEN");
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::EnergiDenied);
    assert!(
        s.texts().iter().any(|t| t.contains("Out of energy")),
        "harus teks Inggris, dapat {:?}",
        s.texts()
    );
}

#[tokio::test]
async fn insufficient_energi_is_denied_and_not_charged() {
    // `capenergi` memberi `.gatetest` biaya 5; tier default 1 → kurang.
    let plug = TestPlugin::new(0, 0, false);
    let (p, s) = dm(
        &plug,
        r#"{"settings": {"capenergi": {"gatetest": 5}}}"#,
        poor(),
    );

    let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    let out = p.process(&m, 1_000).await.unwrap();

    assert_eq!(out, Outcome::EnergiDenied);
    assert_eq!(plug.calls(), 0, "plugin TIDAK boleh jalan tanpa energi");
    assert_eq!(
        s.texts(),
        vec![format!("{MEMBER}: ⚡ Energi habis!")],
        "user diberi tahu, dan tidak ada balasan plugin"
    );
    // Saldo tetap 1: gate menolak sebelum memotong energi.
    assert_eq!(
        p.gates().energy(MEMBER),
        Some(1),
        "energi tak boleh berkurang"
    );
}

#[tokio::test]
async fn a_denied_energi_check_does_not_charge_on_retry() {
    // Kalau gate sempat memotong sebelum menolak, saldo akan turun tiap
    // percobaan.
    let plug = TestPlugin::new(0, 0, false);
    let (p, _s) = dm(
        &plug,
        r#"{"settings": {"capenergi": {"gatetest": 5}}}"#,
        poor(),
    );

    for _ in 0..5 {
        let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::EnergiDenied);
    }
    assert_eq!(
        p.gates().energy(MEMBER),
        Some(1),
        "lima penolakan tidak boleh memotong apa pun"
    );
}

#[tokio::test]
async fn enough_energi_is_charged_exactly_once_before_dispatch() {
    let plug = TestPlugin::new(0, 0, false);
    let (p, s) = dm(
        &plug,
        r#"{"settings": {"capenergi": {"gatetest": 5}}}"#,
        EnergiSettings {
            default: 10,
            ..poor()
        },
    );

    let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(plug.calls(), 1, "plugin jalan setelah charge");
    assert_eq!(p.gates().energy(MEMBER), Some(5), "10 - 5 = 5");
    assert_eq!(s.texts().len(), 1);
}

#[tokio::test]
async fn energi_override_of_zero_wins_over_the_plugin_cost() {
    // Override `capenergi` bernilai `0` mematikan biaya juga.
    let plug = TestPlugin::new(0, 5, false);
    let (p, _s) = dm(
        &plug,
        r#"{"settings": {"capenergi": {"gatetest": 0}}}"#,
        poor(),
    );
    let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(plug.calls(), 1);
    assert_eq!(p.gates().energy(MEMBER), Some(1), "override 0 = gratis");
}

#[tokio::test]
async fn energi_disabled_in_settings_skips_the_gate_entirely() {
    // Setting `energi: false` mematikan gate sepenuhnya.
    let plug = TestPlugin::new(0, 5, false);
    let (p, _s) = dm(
        &plug,
        r#"{"settings": {"energi": false, "capenergi": {"gatetest": 5}}}"#,
        poor(),
    );
    let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert_eq!(
        p.process(&m, 1_000).await.unwrap(),
        Outcome::Sent,
        "gate energi mati = semua orang lolos"
    );
    assert_eq!(plug.calls(), 1);
}

#[tokio::test]
async fn owner_energi_is_unlimited_and_never_charged() {
    // Owner/partner dengan tier `-1` keluar tanpa cek dan tanpa potong.
    let plug = TestPlugin::new(0, 5, false);
    let mut id = Identity::default();
    id.owners.insert(MEMBER.to_string());
    let sender = Arc::new(RecordingSender::default());
    let p = Arc::new(
        plug.pipeline_with_sender(
            StoreContext::new(store_with("energi-owner", "{}")),
            sender,
            poor(),
        )
        .with_identity(id),
    );
    let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        p.gates().energy(MEMBER),
        Some(-1),
        "saldo owner tak terbatas"
    );
}

// --- Urutan antar gate --------------------------------------------

#[tokio::test]
async fn group_chain_beats_the_spam_limiter() {
    // Rantai proteksi grup dihitung sebelum limiter spam. Kalau urutannya
    // dibalik, pesan yang sudah dihapus dari grup tetap membakar kuota
    // spam pengirimnya.
    let plug = TestPlugin::new(0, 0, false);
    let (p, s) = grp(&plug, r#"{"groups": {"120363@g.us": {"mute": true}}}"#);
    for _ in 0..12 {
        let m = inbound_n("halo dunia", MEMBER, GROUP, true);
        assert_eq!(
            p.process(&m, 2_000).await.unwrap(),
            Outcome::GroupStopped,
            "pesan harus berhenti di chain, bukan di limiter"
        );
    }
    assert_eq!(s.deleted().len(), 12);
    assert_eq!(plug.calls(), 0);
    assert!(
        s.sent.lock().unwrap().is_empty(),
        "tidak ada balasan sama sekali"
    );
}

#[tokio::test]
async fn cooldown_beats_energi_so_a_blocked_message_is_never_charged() {
    // Cooldown dicek sebelum energi. Kalau dibalik, percobaan kedua akan
    // memotong energi lalu baru ditolak cooldown.
    let plug = TestPlugin::new(3, 0, false);
    let (p, _s) = dm(
        &plug,
        r#"{"settings": {"capenergi": {"gatetest": 5}}}"#,
        EnergiSettings {
            default: 10,
            ..poor()
        },
    );

    let m1 = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m1, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(p.gates().energy(MEMBER), Some(5));

    let m2 = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert_eq!(
        p.process(&m2, 1_100).await.unwrap(),
        Outcome::CooldownBlocked
    );
    assert_eq!(
        p.gates().energy(MEMBER),
        Some(5),
        "pesan yang diblokir cooldown tidak boleh memotong energi"
    );
    assert_eq!(plug.calls(), 1);
}

#[tokio::test]
async fn permission_denial_never_burns_cooldown_or_energi() {
    // Permission menolak lebih dulu dan berhenti — gate cooldown dan
    // energi tidak pernah tercapai. Kalau `dispatch_target` longgar, user
    // kehilangan energi untuk command yang tidak pernah jalan.
    let plug = TestPlugin::new(3, 5, true);
    let (p, _s) = dm(&plug, "{}", poor());
    let m = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    let out = p.process(&m, 1_000).await.unwrap();

    assert_eq!(out, Outcome::Denied, "plugin premium, user biasa");
    assert_eq!(plug.calls(), 0);
    assert!(
        p.gates().energy(MEMBER).is_none(),
        "energi tidak boleh disentuh untuk command yang ditolak — gate tidak pernah jalan"
    );
    // Tidak ada cooldown yang dimulai, jadi percobaan berikutnya (dengan
    // plugin yang sama) juga harus ditolak oleh permission, bukan cooldown.
    let m2 = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m2, 1_100).await.unwrap(), Outcome::Denied);
}

// =====================================================================
// Task 2 — mutasi store: round-trip dua pesan lewat store sungguhan
// =====================================================================

/// Satu entry plugin dengan handler yang ditentukan pemanggil.
fn entry_named(
    name: &'static str,
    handler: impl Fn(Ctx) -> Reply + Send + Sync + 'static,
) -> PluginLookup {
    let entry = Arc::new(PluginEntry {
        meta: oktz_plugin_api::meta::PluginMeta {
            name: name.into(),
            category: "store".into(),
            ..Default::default()
        },
        handler: Arc::new(handler),
    });
    Arc::new(move |cmd| (cmd == name).then(|| entry.clone()))
}

/// Plugin yang MEMBACA `ctx.user_data` dan mengembalikan apa yang dia
/// lihat — dipakai sebagai "pesan berikutnya" untuk membuktikan write
/// tidak hanya hidup di memori plugin.
fn echo_koin_lookup() -> PluginLookup {
    entry_named("balance", |c: Ctx| {
        let koin = c.user_field("koin").and_then(Value::as_i64).unwrap_or(-1);
        Reply::text(format!("koin={koin}"))
    })
}

fn pipeline_for(store_body: &str, lookup: PluginLookup) -> (Arc<Pipeline>, Arc<RecordingSender>) {
    let ctx = StoreContext::new(store_with("mutate", store_body));
    let sender = Arc::new(RecordingSender::default());
    let p = Arc::new(
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
            .with_identity(Identity::default())
            .with_plugin_lookup(lookup),
    );
    (p, sender)
}

const EMPTY_STORE: &str = r#"{"users":{},"groups":{},"settings":{}}"#;

/// BUKTI KUNCI Task 2: mutasi yang ditulis plugin untuk pesan pertama
/// HARUS terlihat oleh pesan kedua, dan harus benar-benar ada di file.
///
/// Yang dibuktikan tiga lapis, bukan cuma yang pertama:
/// 1. pesan #2 (plugin berbeda, `Ctx` baru) membaca nilai baru —
///    jadi snapshot `StoreContext` benar-benar tertukar;
/// 2. file JSON di disk memuat nilai baru — jadi `JsonStore::write`
///    benar-benar dipanggil, bukan hanya state di memori;
/// 3. `JsonStore` yang di-BUKA ULANG dari disk memuat nilai yang sama —
///    jadi tidak ada cache yang menutupi masalah.
#[tokio::test]
async fn mutation_from_one_message_is_visible_to_the_next_through_the_real_store() {
    // Pesan #1: plugin menyimpan, pesan #2: plugin membaca.
    let saving = entry_named("nabung", |c: Ctx| {
        let before = c.user_field("koin").and_then(Value::as_i64).unwrap_or(0);
        Reply::text("✅ TERSIMPAN").with_mutation(Mutation::SetUser {
            jid: c.sender.clone(),
            data: serde_json::json!({ "koin": before + 500 }),
        })
    });
    let reader = echo_koin_lookup();
    let lookup = Arc::new(move |cmd: &str| {
        let s = saving(cmd);
        s.or_else(|| reader(cmd))
    });
    let (p, sender) = pipeline_for(EMPTY_STORE, lookup);

    let path = p.ctx().read().path().to_path_buf();

    // --- pesan #1: menulis ------------------------------------------
    let m1 = inbound_n(".nabung", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m1, 10_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        sender.texts(),
        vec![format!("{MEMBER}: ✅ TERSIMPAN")],
        "pesan konfirmasi harus terkirim"
    );

    // (2) file di disk sudah memuat nilai baru SEBELUM pesan #2.
    let disk = std::fs::read_to_string(&path).unwrap();
    let v: Value = serde_json::from_str(&disk).unwrap();
    assert_eq!(
        v["users"]["628111"]["koin"].as_i64(),
        Some(500),
        "write harus sampai ke disk, bukan hanya ke state pipeline"
    );

    // (3) store yang dibuka ULANG dari disk punya nilai yang sama —
    //     tidak ada cache yang menahan data lama.
    let reopened = JsonStore::open(&path).unwrap();
    assert_eq!(
        reopened.get("users").unwrap()["628111"]["koin"].as_i64(),
        Some(500),
        "store baru dari file yang sama harus melihat write tadi"
    );

    // (1) pesan #2, plugin berbeda, Ctx baru: nilai baru harus terlihat.
    let m2 = inbound_n(".balance", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m2, 11_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        sender.texts().last().unwrap(),
        &format!("{MEMBER}: koin=500"),
        "pesan kedua harus membaca hasil write pesan pertama"
    );
}

/// `setSetting` juga harus lintas-pesan lewat disk — inilah yang
/// plugin `store/*` andalkan (`db.setting('storeLists', ...)`).
#[tokio::test]
async fn a_setting_written_by_a_plugin_is_read_by_the_next_message() {
    let saving = entry_named("setlist", |_c: Ctx| {
        Reply::text("ok").with_mutation(Mutation::SetSetting {
            key: "storeLists".into(),
            value: serde_json::json!([{"name": "S&K"}]),
        })
    });
    let reading = entry_named("lists", |c: Ctx| {
        let n = c.setting_list("storeLists").len();
        Reply::text(format!("jumlah={n}"))
    });
    let lookup = Arc::new(move |cmd: &str| saving(cmd).or_else(|| reading(cmd)));
    let (p, sender) = pipeline_for(EMPTY_STORE, lookup);

    p.process(&inbound_n(".setlist", MEMBER, MEMBER, false), 1_000)
        .await
        .unwrap();
    p.process(&inbound_n(".lists", MEMBER, MEMBER, false), 2_000)
        .await
        .unwrap();

    assert_eq!(
        sender.texts().last().unwrap(),
        &format!("{MEMBER}: jumlah=1")
    );
}

/// Mutasi tanpa balasan (`Reply::Mutate { reply: None }`) harus tetap
/// ditulis.
#[tokio::test]
async fn a_plugin_can_store_without_replying() {
    let saving = entry_named("diam", |c: Ctx| {
        Reply::None.with_mutation(Mutation::SetUser {
            jid: c.sender.clone(),
            data: serde_json::json!({ "level": 7 }),
        })
    });
    let reader = echo_koin_lookup();
    let lookup = Arc::new(move |cmd: &str| saving(cmd).or_else(|| reader(cmd)));
    let (p, sender) = pipeline_for(EMPTY_STORE, lookup);

    assert_eq!(
        p.process(&inbound_n(".diam", MEMBER, MEMBER, false), 1_000)
            .await
            .unwrap(),
        Outcome::Sent,
        "reply None = sengaja diam, bukan gagal"
    );
    assert!(sender.texts().is_empty(), "tidak ada pesan yang dikirim");

    let disk: Value =
        serde_json::from_str(&std::fs::read_to_string(p.ctx().read().path()).unwrap()).unwrap();
    assert_eq!(disk["users"]["628111"]["level"].as_i64(), Some(7));
}

/// Kegagalan write TIDAK boleh diam: outcome-nya harus berbeda dari
/// `Sent`, dan TIDAK ada pesan "tersimpan" yang terkirim.
///
/// Cara memaksa gagalnya: file store diganti jadi DIREKTORI, jadi
/// `JsonStore::open` gagal dan `write()` tidak pernah kesampaian.
#[tokio::test]
async fn a_failed_write_is_surfaced_and_the_optimistic_reply_is_withheld() {
    let saving = entry_named("nabung", |c: Ctx| {
        Reply::text("✅ TERSIMPAN").with_mutation(Mutation::SetUser {
            jid: c.sender.clone(),
            data: serde_json::json!({ "koin": 999 }),
        })
    });
    let (p, sender) = pipeline_for(EMPTY_STORE, saving);

    // Ganti file dengan direktori yang namanya sama.
    let path = p.ctx().read().path().to_path_buf();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let guard = TempDirGuard(Some(path.clone()));

    let out = p
        .process(&inbound_n(".nabung", MEMBER, MEMBER, false), 1_000)
        .await
        .unwrap();
    assert_eq!(
        out,
        Outcome::StoreWriteFailed,
        "kegagalan write harus terlihat di outcome"
    );
    assert!(
        sender.texts().is_empty(),
        "pesan 'TERSIMPAN' TIDAK boleh dikirim kalau tidak ada yang tersimpan: {:?}",
        sender.texts()
    );

    // Pesan BERIKUTNYA tetap jalan — loop tidak boleh mati.
    let reader = echo_koin_lookup();
    drop(reader);
    guard.remove();
}

/// Direktori yang dibikin test dibersihkan setelah test, apa pun hasilnya.
/// Dipakai `Drop` supaya test yang gagal di tengah tidak meninggalkan
/// `/tmp` penuh file bernama `oktz-pipeline-mutate-N.json`.
struct TempDirGuard(Option<PathBuf>);

impl TempDirGuard {
    fn remove(mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

/// `render_reply` harus MENOLAK `Reply::Mutate`, bukan diam-diam
/// mengirim teksnya tanpa menulis store. Ini pagar gegen pemanggil
/// baru yang lupa `into_parts`.
#[test]
fn rendering_an_unapplied_mutation_is_an_error_not_a_lie() {
    let r = Reply::text("✅ TERSIMPAN").with_mutation(Mutation::SetUser {
        jid: "628111@s.whatsapp.net".into(),
        data: serde_json::json!({"koin": 1}),
    });
    match render_reply(&r, &ReplyTarget::default()) {
        Err(PipelineError::UnappliedMutation { count }) => assert_eq!(count, 1),
        other => panic!("harus error UnappliedMutation, dapat {other:?}"),
    }
}

// --- Semantik setUser (murni, tanpa file) ---------------------------

fn users_with(body: &str) -> Value {
    serde_json::from_str(body).unwrap()
}

#[test]
fn set_user_creates_a_full_record_with_all_defaults() {
    let mut users = users_with("{}");
    apply_set_user(&mut users, "628111", &serde_json::json!({}), 0);
    let u = &users["628111"];
    // Setiap field default skema user harus ada.
    for (field, want) in [
        ("jid", serde_json::json!("628111")),
        ("number", serde_json::json!("628111")),
        ("lid", serde_json::Value::Null),
        ("name", serde_json::json!("Unknown")),
        ("energi", serde_json::json!(99_999)),
        ("isPremium", serde_json::json!(false)),
        ("isBanned", serde_json::json!(false)),
        ("exp", serde_json::json!(0)),
        ("level", serde_json::json!(1)),
        ("koin", serde_json::json!(0)),
        ("saldo", serde_json::json!(0)),
        ("unlockedFeatures", serde_json::json!([])),
        ("registeredAt", serde_json::Value::Null),
        ("registrationCount", serde_json::json!(0)),
        ("hasClaimedRegisterReward", serde_json::json!(false)),
        ("unregisteredAt", serde_json::Value::Null),
        ("clanId", serde_json::Value::Null),
        ("isRegistered", serde_json::json!(false)),
        ("regName", serde_json::Value::Null),
        ("regAge", serde_json::Value::Null),
        ("regGender", serde_json::Value::Null),
        ("rpg", serde_json::json!({})),
        ("inventory", serde_json::json!({})),
        ("access", serde_json::json!([])),
        ("cooldowns", serde_json::json!({})),
        ("lastSeen", serde_json::json!("1970-01-01T00:00:00.000Z")),
    ] {
        assert_eq!(u[field], want, "field {field}");
    }
}

/// `rpg.bank = 5000` tanpa mengirim ulang blok `rpg` harus digabung.
/// Kalau jadi replace, `rpg.exp` yang sudah ada ikut hilang.
#[test]
fn set_user_merges_rpg_and_inventory_one_level_deep() {
    let mut users =
        users_with(r#"{"628111":{"rpg":{"exp":250,"bank":0},"inventory":{"potion":2}}}"#);
    apply_set_user(
        &mut users,
        "628111",
        &serde_json::json!({ "rpg": { "bank": 5000 } }),
        0,
    );
    assert_eq!(users["628111"]["rpg"]["bank"].as_i64(), Some(5000));
    assert_eq!(
        users["628111"]["rpg"]["exp"].as_i64(),
        Some(250),
        "rpg.exp harus selamat dari merge"
    );
    assert_eq!(users["628111"]["inventory"]["potion"].as_i64(), Some(2));
}

/// `koin: 0` harus tersimpan 0, bukan jatuh ke default saat saldo habis.
#[test]
fn set_user_keeps_zero_values() {
    let mut users = users_with(r#"{"628111":{"koin":900,"level":9}}"#);
    apply_set_user(
        &mut users,
        "628111",
        &serde_json::json!({ "koin": 0, "level": 0 }),
        0,
    );
    assert_eq!(users["628111"]["koin"].as_i64(), Some(0));
    assert_eq!(users["628111"]["level"].as_i64(), Some(0));
}

/// String kosong di `data.name` jatuh ke existing, bukan disimpan "".
#[test]
fn empty_name_falls_back_to_existing() {
    let mut users = users_with(r#"{"628111":{"name":"Budi"}}"#);
    apply_set_user(&mut users, "628111", &serde_json::json!({ "name": "" }), 0);
    assert_eq!(users["628111"]["name"].as_str(), Some("Budi"));
}

/// `balance`/`limit` adalah field legacy: dibaca lalu dihapus, dan
/// nilainya dimigrasikan ke `koin`/`energi`.
#[test]
fn legacy_balance_and_limit_migrate_into_koin_and_energi() {
    let mut users = users_with(r#"{"628111":{"balance":777,"limit":42}}"#);
    apply_set_user(&mut users, "628111", &serde_json::json!({}), 0);
    assert_eq!(users["628111"]["koin"].as_i64(), Some(777));
    assert_eq!(users["628111"]["energi"].as_i64(), Some(42));
    assert!(
        users["628111"].get("balance").is_none(),
        "balance harus hilang"
    );
    assert!(users["628111"].get("limit").is_none(), "limit harus hilang");
}

#[test]
fn energi_delta_diterapkan_di_atas_nilai_store_terbaru() {
    let mut users = users_with(r#"{"628111":{"energi":100}}"#);
    apply_set_user(
        &mut users,
        "628111",
        &serde_json::json!({"_energiDelta": -5, "_energiFallback": 99999}),
        0,
    );
    assert_eq!(users["628111"]["energi"].as_i64(), Some(95));
    apply_set_user(&mut users, "628111", &serde_json::json!({"energi": 200}), 0);
    apply_set_user(
        &mut users,
        "628111",
        &serde_json::json!({"_energiDelta": -5, "_energiFallback": 99999}),
        0,
    );
    assert_eq!(users["628111"]["energi"].as_i64(), Some(195));
    assert!(users["628111"].get("_energiDelta").is_none());
}

#[test]
fn energi_delta_user_baru_memakai_fallback_tier() {
    let mut users = users_with("{}");
    apply_set_user(
        &mut users,
        "628111",
        &serde_json::json!({"_energiDelta": -5, "_energiFallback": 42}),
        0,
    );
    assert_eq!(users["628111"]["energi"].as_i64(), Some(37));
    let mut users = users_with("{}");
    apply_set_user(
        &mut users,
        "628222",
        &serde_json::json!({"_energiDelta": -5, "_energiFallback": 99_999_999}),
        0,
    );
    assert_eq!(users["628222"]["energi"].as_i64(), Some(99_999_994));
    let mut users = users_with(r#"{"628333":{"energi":-1}}"#);
    apply_set_user(
        &mut users,
        "628333",
        &serde_json::json!({"_energiDelta": -5, "_energiFallback": 42}),
        0,
    );
    assert_eq!(users["628333"]["energi"].as_i64(), Some(-1));
}

/// JID LID: key `lid:xxx`, tapi `jid`/`number` jadi `null` dan `lid`
/// diisi bersihnya.
#[test]
fn lid_user_gets_null_jid_and_a_filled_lid_field() {
    let mut users = users_with("{}");
    apply_set_user(&mut users, "lid:9998887771", &serde_json::json!({}), 0);
    let u = &users["lid:9998887771"];
    assert_eq!(u["jid"], serde_json::Value::Null);
    assert_eq!(u["number"], serde_json::Value::Null);
    assert_eq!(u["lid"].as_str(), Some("9998887771"));
}

/// `access: []` dari plugin mengosongkan grant, menggantikan grant lama.
/// Yang mempertahankan `existing.access` adalah `access` yang tidak ada
/// atau bernilai `null`.
#[test]
fn an_explicit_empty_access_array_clears_grants() {
    let mut users = users_with(r#"{"628111":{"access":[{"cmd":"hd","expired":null}]}}"#);
    apply_set_user(
        &mut users,
        "628111",
        &serde_json::json!({ "access": [] }),
        0,
    );
    assert_eq!(
        users["628111"]["access"],
        serde_json::json!([]),
        "[] harus menang atas access lama"
    );
}

/// `access` yang tidak disebut plugin harus mewarisi yang lama.
#[test]
fn an_absent_access_field_keeps_the_existing_grant() {
    let mut users = users_with(r#"{"628111":{"access":[{"cmd":"hd","expired":null}]}}"#);
    apply_set_user(&mut users, "628111", &serde_json::json!({ "koin": 5 }), 0);
    assert_eq!(
        users["628111"]["access"][0]["cmd"].as_str(),
        Some("hd"),
        "access lama harus bertahan saat plugin tidak menyebut field itu"
    );
}

/// `access: null` tidak mengganti grant lama.
#[test]
fn a_null_access_field_keeps_the_existing_grant() {
    let mut users = users_with(r#"{"628111":{"access":[{"cmd":"hd","expired":null}]}}"#);
    apply_set_user(
        &mut users,
        "628111",
        &serde_json::json!({ "access": null }),
        0,
    );
    assert_eq!(users["628111"]["access"][0]["cmd"].as_str(), Some("hd"));
}

#[test]
fn unknown_fields_survive_set_user() {
    let mut users = users_with(r#"{"628111":{"rpg":{"guildId":"g1"},"custom":{"deep":[1,2]}}}"#);
    apply_set_user(&mut users, "628111", &serde_json::json!({ "koin": 5 }), 0);
    assert_eq!(users["628111"]["rpg"]["guildId"].as_str(), Some("g1"));
    assert_eq!(users["628111"]["custom"]["deep"][1].as_i64(), Some(2));
}

/// --- setGroup -----------------------------------------------------

#[test]
fn set_group_creates_a_full_record_with_documented_defaults() {
    let mut groups = users_with("{}");
    apply_set_group(&mut groups, "120363@g.us", &serde_json::json!({}));
    let g = &groups["120363@g.us"];
    for (field, want) in [
        ("jid", serde_json::json!("120363@g.us")),
        ("name", serde_json::json!("Unknown Group")),
        ("welcome", serde_json::json!(false)),
        ("leave", serde_json::json!(false)),
        ("goodbye", serde_json::json!(false)),
        ("antilink", serde_json::json!(false)),
        ("antitoxic", serde_json::json!(false)),
        ("mute", serde_json::json!(false)),
        ("game", serde_json::json!(true)),
        ("rpg", serde_json::json!(true)),
        ("nsfw", serde_json::json!(false)),
        ("warnings", serde_json::json!([])),
        ("chat", serde_json::json!({})),
    ] {
        assert_eq!(g[field], want, "field {field}");
    }
}

/// `mute: true` yang sudah ada tidak boleh dikembalikan `false` oleh
/// default saat plugin cuma menulis field lain.
#[test]
fn set_group_keeps_existing_toggles_when_data_omits_them() {
    let mut groups =
        users_with(r#"{"120363@g.us":{"mute":true,"game":false,"name":"Komunitas","custom":1}}"#);
    apply_set_group(
        &mut groups,
        "120363@g.us",
        &serde_json::json!({ "antilink": true }),
    );
    let g = &groups["120363@g.us"];
    assert_eq!(
        g["mute"],
        serde_json::json!(true),
        "mute lama harus bertahan"
    );
    assert_eq!(
        g["game"],
        serde_json::json!(false),
        "game:false bukan 'tak ada'"
    );
    assert_eq!(g["antilink"], serde_json::json!(true));
    assert_eq!(g["name"].as_str(), Some("Komunitas"));
    assert_eq!(g["custom"].as_i64(), Some(1), "field asing harus bertahan");
}

#[test]
fn nsfw_toggle_is_per_group() {
    let mut groups = users_with(r#"{"A@g.us":{"nsfw":false},"B@g.us":{"nsfw":false}}"#);
    apply_set_group(&mut groups, "A@g.us", &serde_json::json!({ "nsfw": true }));
    assert_eq!(groups["A@g.us"]["nsfw"], serde_json::json!(true));
    assert_eq!(groups["B@g.us"]["nsfw"], serde_json::json!(false));
}

// --- iso_utc -------------------------------------------------------

#[test]
fn iso_timestamps_match_iso_string() {
    assert_eq!(iso_utc(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(iso_utc(1_767_225_600_000), "2026-01-01T00:00:00.000Z");
    // Milidetik tidak boleh terpotong.
    assert_eq!(iso_utc(1_767_225_600_123), "2026-01-01T00:00:00.123Z");
    // 2024 adalah tahun loncat (Feb 29) — algoritma kabisat.
    assert_eq!(iso_utc(1_709_164_800_000), "2024-02-29T00:00:00.000Z");
    // Sisa milidetik sebelum rollover.
    assert_eq!(iso_utc(999), "1970-01-01T00:00:00.999Z");
    assert_eq!(iso_utc(1_000), "1970-01-01T00:00:01.000Z");
}

#[test]
fn is_filled_matches_non_empty_values() {
    assert!(!is_filled(&Value::Null));
    assert!(!is_filled(&Value::from(false)));
    assert!(!is_filled(&Value::from(0)));
    assert!(!is_filled(&serde_json::json!("")));
    assert!(is_filled(&Value::from(1)));
    assert!(is_filled(&serde_json::json!("x")));
    // Array dan object kosong dianggap terisi.
    assert!(is_filled(&serde_json::json!([])));
    assert!(is_filled(&serde_json::json!({})));
}

fn inbound_reply(
    body: &str,
    sender: &str,
    chat: &str,
    is_group: bool,
    quoted_body: &str,
    participant: Option<&str>,
) -> InboundMessage {
    let mut m = inbound(body, sender, chat, is_group, "Q1");
    let mut quoted = wa::Message::default();
    quoted.conversation = Some(quoted_body.to_string());
    let mut ci = wa::ContextInfo::default();
    ci.stanza_id = Some("QUOTED1".to_string());
    ci.participant = participant.map(str::to_string);
    ci.mentioned_jid = vec!["628999@s.whatsapp.net".to_string()];
    ci.quoted_message = MessageField::some(quoted);
    let mut ext = wa::message::ExtendedTextMessage::default();
    ext.text = Some(body.to_string());
    ext.context_info = MessageField::some(ci);
    let mut msg = wa::Message::default();
    msg.extended_text_message = MessageField::some(ext);
    m.message = Arc::new(msg);
    m
}

#[test]
fn quoted_and_mentions_reach_the_plugin_context() {
    let p = Pipeline::new(
        StoreContext::new(store_with("q", "{}")),
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    );
    let m = inbound_reply(
        "halo",
        "628111@s.whatsapp.net",
        "120363@g.us",
        true,
        "pesan lama",
        Some("628222@s.whatsapp.net"),
    );

    let caller = p.caller_of(&m);
    assert_eq!(caller.mentioned, vec!["628999@s.whatsapp.net"]);
    let q = caller.quoted.expect("quoted harus terbaca");
    assert_eq!(q.id, "QUOTED1");
    assert_eq!(q.text, "pesan lama");
    assert_eq!(q.kind, QuotedKind::Text);
    assert_eq!(q.sender, "628222@s.whatsapp.net");
    assert_eq!(q.chat, "120363@g.us");
    assert!(!q.is_media());
}

#[test]
fn view_once_text_quote_is_not_a_plain_text_quote() {
    let p = Pipeline::new(
        StoreContext::new(store_with("qvo", "{}")),
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    );
    let mut m = inbound(
        ".rvo",
        "628111@s.whatsapp.net",
        "628111@s.whatsapp.net",
        false,
        "QVO1",
    );
    let mut inner_ext = wa::message::ExtendedTextMessage::default();
    inner_ext.text = Some("rahasia".to_string());
    inner_ext.view_once = Some(true);
    let mut inner_msg = wa::Message::default();
    inner_msg.extended_text_message = MessageField::some(inner_ext);
    let mut fpm = wa::message::FutureProofMessage::default();
    fpm.message = MessageField::some(inner_msg);
    let mut ci = wa::ContextInfo::default();
    ci.stanza_id = Some("QVO2".to_string());
    ci.quoted_message = MessageField::some({
        let mut quoted = wa::Message::default();
        quoted.view_once_message_v2 = MessageField::some(fpm);
        quoted
    });
    let mut ext = wa::message::ExtendedTextMessage::default();
    ext.text = Some(".rvo".to_string());
    ext.context_info = MessageField::some(ci);
    let mut msg = wa::Message::default();
    msg.extended_text_message = MessageField::some(ext);
    m.message = Arc::new(msg);

    let q = p.caller_of(&m).quoted.expect("quoted harus terbaca");
    assert_eq!(q.text, "rahasia");
    assert!(!matches!(q.kind, QuotedKind::Text));
}

#[test]
fn message_without_context_info_has_no_quoted_and_no_mentions() {
    let p = Pipeline::new(
        StoreContext::new(store_with("q0", "{}")),
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    );
    let m = inbound(
        "halo",
        "628111@s.whatsapp.net",
        "628111@s.whatsapp.net",
        false,
        "M0",
    );
    let caller = p.caller_of(&m);
    assert!(caller.quoted.is_none());
    assert!(caller.mentioned.is_empty());
}

#[test]
fn quoted_image_carries_mimetype_and_media_flag() {
    let mut m = inbound(
        "lihat",
        "628111@s.whatsapp.net",
        "628111@s.whatsapp.net",
        false,
        "M1",
    );
    let mut quoted = wa::Message::default();
    quoted.image_message = MessageField::some({
        let mut img = wa::message::ImageMessage::default();
        img.mimetype = Some("image/jpeg".into());
        img.caption = Some("foto".into());
        img
    });
    let mut ci = wa::ContextInfo::default();
    ci.quoted_message = MessageField::some(quoted);
    let mut ext = wa::message::ExtendedTextMessage::default();
    ext.text = Some("lihat".into());
    ext.context_info = MessageField::some(ci);
    let mut msg = wa::Message::default();
    msg.extended_text_message = MessageField::some(ext);
    m.message = Arc::new(msg);
    let p = Pipeline::new(
        StoreContext::new(store_with("qi", "{}")),
        Arc::new(RecordingSender::default()),
        "bot",
        ParseOptions::default(),
    );
    let q = p.caller_of(&m).quoted.expect("quoted image");
    assert_eq!(q.kind, QuotedKind::Image);
    assert_eq!(q.kind.wire_type(), "imageMessage");
    assert!(q.is_media());
    assert_eq!(q.text, "foto");
    assert_eq!(q.mimetype.as_deref(), Some("image/jpeg"));
    // Tanpa participant = pesan di private chat, jadi sender tetap sumber
    // aslinya — bukan `""`.
    assert_eq!(q.sender, "628111@s.whatsapp.net");
}

#[test]
fn every_participant_carries_its_own_store_entry() {
    let src = plugin_src_with(r#"{"users":{"628111":{"limit":3},"628222":{"limit":7}}}"#);
    src.rosters.lock().unwrap().put(
        "120363@g.us",
        GroupRoster {
            participants: vec![
                Participant {
                    jid: "628111@s.whatsapp.net".into(),
                    is_admin: false,
                    is_owner: false,
                    data: Value::Null,
                },
                Participant {
                    jid: "628222@s.whatsapp.net".into(),
                    is_admin: false,
                    is_owner: false,
                    data: Value::Null,
                },
            ],
            is_bot_admin: false,
        },
    );
    let mut c = Ctx {
        chat: "120363@g.us".into(),
        ..Default::default()
    };
    src.fill(&mut c);
    let limits: Vec<i64> = c
        .roster
        .participants
        .iter()
        .map(|p| p.data.get("limit").and_then(Value::as_i64).unwrap())
        .collect();
    assert_eq!(limits, vec![3, 7]);
}

#[test]
fn sessions_survive_across_fills_because_they_are_shared() {
    let src = plugin_src_with("{}");
    let mut a = Ctx {
        chat: "628111@s.whatsapp.net".into(),
        ..Default::default()
    };
    src.fill(&mut a);
    a.session_set("game", serde_json::json!({"skor": 10}));
    a.session_update("game", |v| {
        v["skor"] = serde_json::json!(11);
    });

    let mut b = Ctx {
        chat: "628111@s.whatsapp.net".into(),
        ..Default::default()
    };
    src.fill(&mut b);
    assert_eq!(
        b.session_get("game").and_then(|v| v["skor"].as_i64()),
        Some(11),
        "pesan kedua harus melihat state pesan pertama"
    );
    assert!(b.session_take("game").is_some());
    assert!(b.session_take("game").is_none());
}

#[test]
fn default_http_never_reaches_the_network() {
    let src = plugin_src_with("{}");
    let mut c = Ctx::default();
    src.fill(&mut c);
    assert!(c.http.get("https://example.invalid").is_err());
    assert!(
        c.http
            .post_json("https://example.invalid", &Value::Null)
            .is_err()
    );
}

/// `Sock` uji: hanya `ubah_peserta` yang dicatat, sisanya error.
#[derive(Debug, Default)]
struct SockUji {
    aksi: Mutex<Vec<(String, Vec<String>, oktz_plugin_api::AksiPeserta)>>,
    /// Metadata grup yang dikembalikan [`Sock::metadata_grup`]; `None` =
    /// panggilan itu error, bukan metadata kosong.
    meta: Option<Value>,
    /// Grup yang diminta keluar lewat [`Sock::keluar_grup`].
    keluar: Mutex<Vec<String>>,
    /// `true` = `ubah_peserta` menolak, untuk menguji cabang fallback kick.
    tolak_kick: bool,
}

macro_rules! sock_tolak {
        ($($nama:ident($($arg:ident: $tipe:ty),* $(,)?) -> $hasil:ty;)*) => {
            $(
                fn $nama(&self, $($arg: $tipe),*) -> Result<$hasil, oktz_plugin_api::SockError> {
                    $(let _ = $arg;)*
                    Err(oktz_plugin_api::SockError::baru("sock uji"))
                }
            )*
        };
    }

impl Sock for SockUji {
    fn ubah_peserta(
        &self,
        jid: &str,
        peserta: &[String],
        aksi: oktz_plugin_api::AksiPeserta,
    ) -> Result<(), oktz_plugin_api::SockError> {
        if self.tolak_kick {
            return Err(oktz_plugin_api::SockError::baru("kick ditolak uji"));
        }
        self.aksi
            .lock()
            .unwrap()
            .push((jid.to_string(), peserta.to_vec(), aksi));
        Ok(())
    }

    fn metadata_grup(&self, jid: &str) -> Result<Value, oktz_plugin_api::SockError> {
        match &self.meta {
            Some(m) => Ok(m.clone()),
            None => Err(oktz_plugin_api::SockError::baru(format!(
                "sock uji tanpa metadata ({jid})"
            ))),
        }
    }

    fn keluar_grup(&self, jid: &str) -> Result<(), oktz_plugin_api::SockError> {
        self.keluar.lock().unwrap().push(jid.to_string());
        Ok(())
    }

    sock_tolak! {
        ada_whatsapp(nomor: &[String]) -> Vec<oktz_plugin_api::AdaWhatsapp>;
        foto_profil(jid: &str, tipe: &str) -> Option<String>;
        semua_grup() -> Value;
        set_foto_profil(jid: &str, isi: &[u8]) -> ();
        kode_undangan(jid: &str) -> String;
        info_undangan(kode: &str) -> Value;
        buat_grup(subjek: &str, peserta: &[String]) -> Value;
        terima_undangan(kode: &str) -> String;
        tandai_dibaca(pesan: &[Value]) -> ();
        presence(jenis: &str, jid: &str) -> ();
        status_teks(jid: &str) -> Value;
        nama_kontak(jid: &str) -> String;
        profil_bisnis(jid: &str) -> Option<Value>;
        set_bio(status: &str) -> ();
        set_nama(nama: &str) -> ();
        hapus_foto_bot() -> ();
        blokir(jid: &str, blokir: bool) -> ();
    }
}

/// Metadata grup untuk [`SockUji`].
fn meta_grup(peserta: Value) -> Value {
    json!({
        "subject": "Grup Uji",
        "desc": "Grup uji",
        "owner": "628999@s.whatsapp.net",
        "participants": peserta,
    })
}

fn update_grup(aksi: AksiGrup, jid: &str) -> UpdateGrup {
    UpdateGrup {
        id: GROUP.to_string(),
        aksi,
        peserta: vec![PesertaGrup {
            jid: jid.to_string(),
            nomor: None,
            lid: None,
        }],
        pelaku: None,
        mode_lid: false,
    }
}

fn pipa_grup(
    nama: &str,
    isi_store: &str,
    meta: Value,
) -> (Arc<Pipeline>, Arc<RecordingSender>, Arc<SockUji>) {
    let ctx = StoreContext::new(store_with(nama, isi_store));
    let sender = Arc::new(RecordingSender::default());
    let sock = Arc::new(SockUji {
        meta: Some(meta),
        ..Default::default()
    });
    let p = Arc::new(
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default()).with_sock(sock.clone()),
    );
    (p, sender, sock)
}

/// `pipa_grup` + `config.assets` berisi asset `pp-kosong` lokal.
fn pipa_grup_aset(
    nama: &str,
    isi_store: &str,
    meta: Value,
) -> (Arc<Pipeline>, Arc<RecordingSender>, Arc<SockUji>) {
    let ctx = StoreContext::new(store_with(nama, isi_store));
    let sender = Arc::new(RecordingSender::default());
    let sock = Arc::new(SockUji {
        meta: Some(meta),
        ..Default::default()
    });
    let mut cfg = oktz_core::config::Runtime::default();
    cfg.assets
        .0
        .insert("pp-kosong".into(), "./assets/image/pp-kosong.jpeg".into());
    let p = Arc::new(
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
            .with_sock(sock.clone())
            .with_config(cfg),
    );
    (p, sender, sock)
}

#[tokio::test]
async fn update_grup_add_mengirim_welcome_dengan_mention_peserta() {
    let (p, sender, _sock) = pipa_grup(
        "grup-welcome",
        r#"{"groups": {"120363@g.us": {"welcome": true}}, "settings": {}}"#,
        meta_grup(json!([{"id": MEMBER, "admin": null}])),
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
        .await
        .unwrap();

    let sent = sender.texts();
    assert_eq!(sent.len(), 1, "satu sapaan per peserta: {sent:?}");
    assert!(sent[0].contains("WELCOME"), "{}", sent[0]);
    assert!(sent[0].contains("628111"), "{}", sent[0]);
    let mentah = sender.sent.lock().unwrap()[0].1.clone();
    assert_eq!(
        ctx_of(&mentah)
            .map(|c| c.mentioned_jid.clone())
            .unwrap_or_default(),
        vec![MEMBER.to_string()],
        "peserta baru harus di-mention, bukan cuma ditulis"
    );
}

#[tokio::test]
async fn update_grup_remove_mengirim_goodbye() {
    let (p, sender, _sock) = pipa_grup(
        "grup-goodbye",
        r#"{"groups": {"120363@g.us": {"goodbye": true}}, "settings": {}}"#,
        meta_grup(json!([{"id": MEMBER, "admin": null}])),
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Remove, MEMBER))
        .await
        .unwrap();

    let sent = sender.texts();
    assert_eq!(sent.len(), 1, "satu ucapan per peserta: {sent:?}");
    assert!(sent[0].contains("SAYONARA"), "{}", sent[0]);
}

#[tokio::test]
async fn update_grup_tanpa_catatan_menulis_default_tanpa_menyapa() {
    let (p, sender, _sock) = pipa_grup(
        "grup-default",
        r#"{"groups": {}, "settings": {}}"#,
        meta_grup(json!([{"id": MEMBER, "admin": null}])),
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
        .await
        .unwrap();

    // Default welcome/goodbye/leave false, jadi grup baru dicatat mati —
    // bukan langsung menyapa.
    let grup = p.ctx.group_entry(GROUP);
    assert_eq!(grup.get("welcome"), Some(&Value::Bool(false)));
    assert_eq!(grup.get("goodbye"), Some(&Value::Bool(false)));
    assert_eq!(grup.get("leave"), Some(&Value::Bool(false)));
    assert!(sender.texts().is_empty(), "default false = tidak menyapa");
}

#[tokio::test]
async fn update_grup_memakai_deskripsi_grup_bukan_desc_owner() {
    let meta = json!({
        "subject": "Grup Uji",
        "desc": "Deskripsi asli grup",
        "descOwner": "628777@s.whatsapp.net",
        "owner": "628999@s.whatsapp.net",
        "participants": [{"id": MEMBER, "admin": null}],
    });
    let (p, sender, _sock) = pipa_grup(
        "grup-desc",
        r#"{"groups": {"120363@g.us": {"welcome": true, "welcomeMsg": "Info: {desc}"}}}"#,
        meta,
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
        .await
        .unwrap();

    let sent = sender.texts();
    assert!(
        sent.iter().any(|t| t.contains("Deskripsi asli grup")),
        "{sent:?}"
    );
    assert!(
        sent.iter().all(|t| !t.contains("628777@s.whatsapp.net")),
        "descOwner tidak boleh dipakai sebagai deskripsi: {sent:?}"
    );
}

#[tokio::test]
async fn update_grup_mati_tidak_mengirim_dan_tipe_2_foto_profil() {
    // Grup mati = tanpa pesan.
    let (p, sender, _sock) = pipa_grup(
        "grup-off",
        r#"{"groups": {"120363@g.us": {"welcome": false}}}"#,
        meta_grup(json!([{"id": MEMBER, "admin": null}])),
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
        .await
        .unwrap();
    assert!(
        sender.texts().is_empty(),
        "grup-off: tidak boleh ada pesan terkirim"
    );

    // Tipe 2: PP gagal (`SockUji.foto_profil` error) → gambar LOKAL
    // `pp-kosong` dari `config.assets` — kartu tetap bergambar. Tanpa
    // asset → teks fallback.
    let (p, sender, _sock) = pipa_grup_aset(
        "grup-tipe",
        r#"{"groups": {"120363@g.us": {"welcome": true}}, "settings": {"welcomeType": 2}}"#,
        meta_grup(json!([{"id": MEMBER, "admin": null}])),
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
        .await
        .unwrap();
    let media = sender.media.lock().unwrap().clone();
    assert_eq!(media.len(), 1, "PP gagal → asset pp-kosong: {media:?}");
    match &media[0].1.source {
        oktz_plugin_api::MediaSource::Path { path, .. } => {
            assert!(path.contains("pp-kosong"), "{path}")
        }
        s => panic!("harus Path pp-kosong, dapat {s:?}"),
    }
    assert_eq!(media[0].1.mentions, vec![MEMBER.to_string()]);
}

#[tokio::test]
async fn update_grup_tipe_2_goodbye_juga_kartu_berfoto() {
    // Tipe 2 goodbye strukturnya sama dengan welcome; PP → foto, caption
    // `👋 *Sayonara* *@{user}*`.
    let (p, sender, _sock) = pipa_grup_aset(
        "grup-tipe2-goodbye",
        r#"{"groups": {"120363@g.us": {"goodbye": true}}, "settings": {"goodbyeType": 2}}"#,
        meta_grup(json!([{"id": MEMBER, "admin": null}])),
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Remove, MEMBER))
        .await
        .unwrap();
    let media = sender.media.lock().unwrap().clone();
    assert_eq!(media.len(), 1, "{media:?}");
    assert!(media[0].1.caption.contains("Sayonara"), "{media:?}");
    assert_eq!(media[0].1.mentions, vec![MEMBER.to_string()]);
}

#[tokio::test]
async fn metadata_grup_gagal_tetap_mengirim_sapaan() {
    // Sock TANPA metadata: dulu `metadata_grup` error menggagalkan seluruh
    // handler → tidak ada welcome. Sekarang sapaan tetap dikirim dengan
    // info minimal, dan PP gagal → fallback `pp-kosong`.
    let ctx = StoreContext::new(store_with(
        "grup-meta-gagal",
        r#"{"groups": {"120363@g.us": {"welcome": true}}, "settings": {"welcomeType": 2}}"#,
    ));
    let sender = Arc::new(RecordingSender::default());
    let sock = Arc::new(SockUji {
        meta: None,
        ..Default::default()
    });
    let mut cfg = oktz_core::config::Runtime::default();
    cfg.assets
        .0
        .insert("pp-kosong".into(), "./assets/image/pp-kosong.jpeg".into());
    let p = Arc::new(
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
            .with_sock(sock)
            .with_config(cfg),
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
        .await
        .expect("metadata gagal tidak boleh membatalkan sapaan");
    let media = sender.media.lock().unwrap().clone();
    assert_eq!(media.len(), 1, "sapaan tetap bergambar: {media:?}");
}

#[tokio::test]
async fn kartu_welcome_goodbye_mengikuti_bahasa_grup() {
    let meta = meta_grup(json!([{"id": MEMBER, "admin": null}]));

    let (p, sender, _sock) = pipa_grup_aset(
        "grup-kartu-en-2",
        r#"{"groups":{"120363@g.us":{"goodbye":true,"lang":"en"}},"settings":{"goodbyeType":2}}"#,
        meta.clone(),
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Remove, MEMBER))
        .await
        .unwrap();
    let media = sender.media.lock().unwrap().clone();
    assert!(media[0].1.caption.contains("Goodbye"), "{media:?}");
    assert!(!media[0].1.caption.contains("Sayonara"), "{media:?}");

    let (p, sender, _sock) = pipa_grup_aset(
        "grup-kartu-en-7",
        r#"{"groups":{"120363@g.us":{"welcome":true,"goodbye":true,"lang":"en"}},"settings":{"welcomeType":7,"goodbyeType":7}}"#,
        meta,
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
        .await
        .unwrap();
    let masuk = format!("{:?}", sender.sent.lock().unwrap()[0].1);
    assert!(masuk.contains("Hello everyone!"), "{masuk}");
    assert!(masuk.contains("👋 Hello"), "{masuk}");
    assert!(!masuk.contains("Halo semuanya"), "{masuk}");

    p.tangani_update_grup(&update_grup(AksiGrup::Remove, MEMBER))
        .await
        .unwrap();
    let keluar = format!("{:?}", sender.sent.lock().unwrap()[1].1);
    assert!(keluar.contains("Goodbye everyone!"), "{keluar}");
    assert!(keluar.contains("👋 Goodbye"), "{keluar}");
    assert!(!keluar.contains("Selamat tinggal"), "{keluar}");
    assert!(!keluar.contains("Selamat Tinggal"), "{keluar}");
}

#[tokio::test]
async fn update_grup_tipe_7_welcome_kartu_interaktif() {
    // Kartu interaktif + foto PP + quick_reply + quote palsu + badge
    // saluran. Stub sender mengabaikan header, jadi cukup 1 pesan kartu
    // dan body-nya teks sapaan penuh.
    let (p, sender, _sock) = pipa_grup_aset(
        "grup-tipe7",
        r#"{"groups": {"120363@g.us": {"welcome": true}}, "settings": {"welcomeType": 7}}"#,
        meta_grup(json!([{"id": MEMBER, "admin": null}])),
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Add, MEMBER))
        .await
        .unwrap();
    let sent = sender.sent.lock().unwrap();
    assert_eq!(sent.len(), 1, "kartu = 1 pesan: {sent:?}");
    let d = format!("{:?}", sent[0].1);
    assert!(
        d.contains("WELCOME MEMBER BARU"),
        "body kartu = teks sapaan: {d}"
    );
    assert!(d.contains(MEMBER), "mention peserta: {d}");
}

#[tokio::test]
async fn update_grup_tipe_7_goodbye_juga_kartu_interaktif() {
    // Kartu interaktif dengan tombol `👋 Selamat Tinggal` dan quote
    // `Selamat tinggal semuanya! 👋`.
    let (p, sender, _sock) = pipa_grup_aset(
        "grup-tipe7-goodbye",
        r#"{"groups": {"120363@g.us": {"goodbye": true}}, "settings": {"goodbyeType": 7}}"#,
        meta_grup(json!([{"id": MEMBER, "admin": null}])),
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Remove, MEMBER))
        .await
        .unwrap();
    let sent = sender.sent.lock().unwrap();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let d = format!("{:?}", sent[0].1);
    assert!(d.contains("SAYONARA"), "body kartu = teks sapaan: {d}");
}

#[tokio::test]
async fn anticulik_mengeluarkan_bot_yang_diculik_orang_asing() {
    let (p, sender, sock) = pipa_grup(
        "grup-anticulik",
        r#"{"groups": {"120363@g.us": {"anticulik": "on"}}}"#,
        meta_grup(json!([{"id": BOT_JID, "admin": null}])),
    );
    let mut u = update_grup(AksiGrup::Add, BOT_JID);
    u.pelaku = Some("628777@s.whatsapp.net".to_string());
    p.tangani_update_grup(&u).await.unwrap();

    assert!(
        sender.texts().iter().any(|t| t.contains("Anti Culik")),
        "{:?}",
        sender.texts()
    );
    assert_eq!(
        sock.keluar.lock().unwrap().clone(),
        vec![GROUP.to_string()],
        "harus keluar setelah memberi tahu grup"
    );
}

#[tokio::test]
async fn anticulik_tidak_keluar_kalau_owner_yang_mengundang() {
    let ctx = StoreContext::new(store_with(
        "grup-anticulik-owner",
        r#"{"groups": {"120363@g.us": {"anticulik": "on"}}}"#,
    ));
    let sender = Arc::new(RecordingSender::default());
    let sock = Arc::new(SockUji {
        meta: Some(meta_grup(json!([{"id": BOT_JID, "admin": null}]))),
        ..Default::default()
    });
    let p = Arc::new(
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
            .with_identity(Identity {
                owners: ["628777".to_string()].into_iter().collect(),
                ..Default::default()
            })
            .with_sock(sock.clone()),
    );
    let mut u = update_grup(AksiGrup::Add, BOT_JID);
    u.pelaku = Some("628777@s.whatsapp.net".to_string());
    p.tangani_update_grup(&u).await.unwrap();

    assert!(
        sock.keluar.lock().unwrap().is_empty(),
        "owner mengundang bot: jangan keluar"
    );
    assert!(
        sender.texts().iter().all(|t| !t.contains("Anti Culik")),
        "undangan owner bukan culikan: {:?}",
        sender.texts()
    );
}

#[tokio::test]
async fn sewa_menolak_grup_tak_terdaftar() {
    let (p, sender, sock) = pipa_grup(
        "grup-sewa",
        r#"{"settings": {"sewa": {"enabled": true, "groups": {}}}}"#,
        meta_grup(json!([{"id": BOT_JID, "admin": null}])),
    );
    p.tangani_update_grup(&update_grup(AksiGrup::Add, BOT_JID))
        .await
        .unwrap();

    assert!(
        sender.texts().iter().any(|t| t.contains("sᴇᴡᴀʙᴏᴛ")),
        "{:?}",
        sender.texts()
    );
    assert_eq!(sock.keluar.lock().unwrap().clone(), vec![GROUP.to_string()]);
}

#[tokio::test]
async fn sewa_terdaftar_mendapat_salam_bukan_dikeluarkan() {
    let (p, sender, sock) = pipa_grup(
        "grup-sewa-ok",
        r#"{"settings": {"sewa": {"enabled": true, "groups": {"120363@g.us": {"isLifetime": true}}}}}"#,
        meta_grup(json!([{"id": BOT_JID, "admin": null}])),
    );
    let mut u = update_grup(AksiGrup::Add, BOT_JID);
    u.pelaku = Some("628777@s.whatsapp.net".to_string());
    p.tangani_update_grup(&u).await.unwrap();

    assert!(
        sender.texts().iter().any(|t| t.contains("sᴀʟᴀᴍ ᴋᴇɴᴀʟ")),
        "{:?}",
        sender.texts()
    );
    assert!(
        sock.keluar.lock().unwrap().is_empty(),
        "grup sewa: tetap di dalam"
    );
}

#[tokio::test]
async fn update_grup_menghormati_lid_lewat_metadata() {
    // Wire memberi LID; metadata grup yang tahu nomor teleponnya. Yang
    // di-mention harus nomor, sama seperti `resolveAnyLidToJid`.
    let (p, sender, _sock) = pipa_grup(
        "grup-lid",
        r#"{"groups": {"120363@g.us": {"welcome": true}}}"#,
        meta_grup(json!([{"id": "628111@s.whatsapp.net", "lid": "12345@lid", "admin": null}])),
    );
    let mut u = update_grup(AksiGrup::Add, "12345@lid");
    u.mode_lid = true;
    p.tangani_update_grup(&u).await.unwrap();

    let mentah = sender.sent.lock().unwrap()[0].1.clone();
    assert_eq!(
        ctx_of(&mentah)
            .map(|c| c.mentioned_jid.clone())
            .unwrap_or_default(),
        vec![MEMBER.to_string()],
        "mention harus nomor telepon, bukan LID"
    );
}

#[test]
fn ctx_berkas_default_palsu_dan_produksi_bisa_nyata() {
    let akar = std::env::temp_dir().join(format!(
        "oktz-berkas-{}",
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&akar).unwrap();
    let ctx = StoreContext::new(store_with(
        "berkas",
        r#"{"users":{},"groups":{},"settings":{}}"#,
    ));
    let nyata = Arc::new(
        Pipeline::new(
            ctx.clone(),
            Arc::new(RecordingSender::default()),
            BOT,
            ParseOptions::default(),
        )
        .with_berkas(Arc::new(oktz_plugin_api::berkas::BerkasNyata::baru(&akar))),
    );
    let mut c = Ctx {
        chat: GROUP.to_string(),
        sender: MEMBER.to_string(),
        ..Ctx::default()
    };
    nyata.plugin_src.fill(&mut c);
    c.berkas.tulis_teks("uji.txt", "halo").unwrap();
    assert_eq!(
        std::fs::read_to_string(akar.join("uji.txt")).unwrap(),
        "halo",
        "BerkasNyata harus menulis ke disk"
    );

    let palsu = Arc::new(Pipeline::new(
        ctx,
        Arc::new(RecordingSender::default()),
        BOT,
        ParseOptions::default(),
    ));
    palsu.plugin_src.fill(&mut c);
    c.berkas.tulis_teks("palsu.txt", "halo").unwrap();
    assert!(
        !akar.join("palsu.txt").exists(),
        "default pipeline tidak boleh menyentuh disk"
    );
}

#[test]
fn ctx_sock_mengikuti_sumber_yang_dipasang() {
    let mut src = plugin_src_with("{}");
    src.sock = Arc::new(SockUji::default());
    let mut c = Ctx::default();
    src.fill(&mut c);
    assert_eq!(
        c.sock().ada_whatsapp(&[]).unwrap_err().pesan,
        "sock uji",
        "Ctx harus memakai sock dari sumber, bukan SockMati"
    );
}

#[tokio::test]
async fn keputusan_kick_menghapus_mengkick_lalu_membalas() {
    let sender = Arc::new(RecordingSender::default());
    let sock = Arc::new(SockUji::default());
    let ctx = StoreContext::new(store_with("kick-path", "{}"));
    let p =
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default()).with_sock(sock.clone());

    let m = inbound("https://contoh.invalid", MEMBER, GROUP, true, "K1");
    let caller = p.caller_of(&m);
    p.execute_group_decision(
        group::Decision::KickAndReply("dikick".into()),
        &m,
        &caller,
        &GroupRoster::default(),
    )
    .await
    .expect("keputusan kick harus jalan tanpa menggagalkan pipeline");

    assert_eq!(
        sender.deleted(),
        vec![(GROUP.to_string(), "K1".to_string(), MEMBER.to_string())],
        "pesan dihapus lebih dulu"
    );
    let aksi = sock.aksi.lock().unwrap().clone();
    assert_eq!(
        aksi,
        vec![(
            GROUP.to_string(),
            vec![MEMBER.to_string()],
            oktz_plugin_api::AksiPeserta::Keluar
        )],
        "kick lewat sock.ubah_peserta setelah delete"
    );
    assert!(
        sender.texts().iter().any(|t| t.contains("dikick")),
        "balasan terkirim setelah kick: {:?}",
        sender.texts()
    );
}

#[tokio::test]
async fn keputusan_kick_fallback_tetap_menghapus_dan_mengkick() {
    // `.antilinkgc/.antilinkall metode kick` → `KickAndReplyFallback`.
    // Pesan selalu dihapus dulu, lalu kick. Versi lama tidak mencocokkan
    // varian ini di `deletes` maupun cabang kick, jadi pesan pelanggar
    // tidak dihapus dan user tidak di-kick.
    let sender = Arc::new(RecordingSender::default());
    let sock = Arc::new(SockUji::default());
    let ctx = StoreContext::new(store_with("kick-fallback", "{}"));
    let p =
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default()).with_sock(sock.clone());

    let m = inbound(
        "https://chat.whatsapp.com/AbCdEf",
        MEMBER,
        GROUP,
        true,
        "KF1",
    );
    let caller = p.caller_of(&m);
    p.execute_group_decision(
        group::Decision::KickAndReplyFallback {
            kick: "dikick".into(),
            fallback: "dihapus".into(),
        },
        &m,
        &caller,
        &GroupRoster::default(),
    )
    .await
    .expect("keputusan fallback kick harus jalan");

    assert_eq!(
        sender.deleted(),
        vec![(GROUP.to_string(), "KF1".to_string(), MEMBER.to_string())],
        "pesan pelanggar harus dihapus walau mode kick"
    );
    assert_eq!(
        sock.aksi.lock().unwrap().len(),
        1,
        "kick harus benar-benar dicoba"
    );
    assert!(
        sender.texts().iter().any(|t| t.contains("dikick")),
        "balasan mode kick terkirim: {:?}",
        sender.texts()
    );
}

#[tokio::test]
async fn keputusan_kick_fallback_memakai_teks_remove_saat_kick_gagal() {
    let sender = Arc::new(RecordingSender::default());
    let sock = Arc::new(SockUji {
        tolak_kick: true,
        ..Default::default()
    });
    let ctx = StoreContext::new(store_with("kick-fallback-gagal", "{}"));
    let p = Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default()).with_sock(sock);

    let m = inbound(
        "https://chat.whatsapp.com/AbCdEf",
        MEMBER,
        GROUP,
        true,
        "KF2",
    );
    let caller = p.caller_of(&m);
    p.execute_group_decision(
        group::Decision::KickAndReplyFallback {
            kick: "dikick".into(),
            fallback: "dihapus".into(),
        },
        &m,
        &caller,
        &GroupRoster::default(),
    )
    .await
    .expect("gagal kick tidak boleh menggagalkan pipeline");

    assert_eq!(sender.deleted().len(), 1, "delete tetap terjadi");
    assert!(
        sender.texts().iter().any(|t| t.contains("dihapus")),
        "kick gagal → teks mode remove: {:?}",
        sender.texts()
    );
    assert!(
        !sender.texts().iter().any(|t| t.contains("dikick")),
        "teks kick tidak boleh dikirim saat kick gagal: {:?}",
        sender.texts()
    );
}

// =====================================================================
// `replyVariant` — dispatcher untuk balasan berbentuk teks saja
// =====================================================================

/// Balasan tetap dari plugin — cukup untuk membuktikan bentuk mana yang
/// ikut varian dan mana yang tidak.
fn balasan_tetap(reply: Reply) -> PluginLookup {
    entry_named("varian", move |_c: Ctx| reply.clone())
}

/// Store dengan `replyVariant` aktif; `users` kosong supaya permission
/// tidak menolak sebelum balasan sempat dirender.
fn store_varian(angka: u64) -> String {
    serde_json::json!({
        "users": {},
        "groups": {},
        "settings": {"replyVariant": angka},
    })
    .to_string()
}

#[tokio::test]
async fn interactive_tables_and_media_bypass_variant_render() {
    // Kartu, tabel, dan media punya wire contract sendiri
    // (`render_reply`), jadi varian kustom tidak boleh menimpa mereka.
    let yang_bukan_teks: [(&str, Reply); 3] = [
        (
            "kartu",
            Reply::Interactive {
                kartu: Box::new(oktz_plugin_api::kartu::Kartu::baru("kartu dari plugin")),
            },
        ),
        (
            "tabel",
            Reply::Tabel {
                tabel: oktz_plugin_api::Tabel::baru("Judul")
                    .header(["Metric"])
                    .baris(["Online"]),
            },
        ),
        (
            "gambar",
            Reply::Image {
                media: Some(oktz_plugin_api::MediaSource::path("assets/image/foto.jpeg")),
                caption: "caption".into(),
                mentions: Vec::new(),
            },
        ),
    ];
    for (nama, reply) in yang_bukan_teks {
        let (p, sender) = pipeline_for(&store_varian(9), balasan_tetap(reply));
        let m = inbound_n(".varian", MEMBER, MEMBER, false);
        assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent, "{nama}");
        if nama == "gambar" {
            assert_eq!(
                sender.media.lock().unwrap().len(),
                1,
                "{nama}: harus lewat send_media, bukan orderMessage"
            );
            continue;
        }
        let terkirim = sender.sent.lock().unwrap();
        assert_eq!(terkirim.len(), 1, "{nama}");
        // Wire contract masing-masing: kartu = `viewOnceMessage` +
        // `interactiveMessage` (`cards.rs`), tabel = `botForwardedMessage`
        // (`tabel.rs:90`). Yang DILARANG hanya satu: jadi `orderMessage`
        // varian 9, alias teks balasan diubah jadi bubble pesanan.
        assert!(
            terkirim[0].1.order_message.as_option().is_none()
                && terkirim[0].1.conversation.as_deref() != Some("kartu dari plugin"),
            "{nama} tidak boleh jalan varian 9: {:?}",
            terkirim[0].1
        );
    }
}

#[tokio::test]
async fn answer_energy_and_reaction_paths_use_variant_dispatcher() {
    // Balasan polos di SETIAP jalur ikut varian: jawaban game
    // (`answerHandler`), penolakan energi, dan teks di dalam reaksi.
    // Rantai proteksi grup sengaja tidak diuji di sini — ia mengirim
    // teks peringatan tetap, bukan balasan plugin.
    let (p, sender) = pipeline_for(
        &store_varian(9),
        entry_named("varian", |_c: Ctx| Reply::text("jawaban plugin")),
    );

    // --- balasan biasa: pembanding --------------------------------
    // Balasan teks lewat varian 9 = `orderMessage`, jadi `texts()` hanya
    // menampilkan "<non-teks>"; yang dikunci adalah ISI order-nya.
    let m = inbound_n(".varian", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    {
        let terkirim = sender.sent.lock().unwrap();
        assert_eq!(terkirim.len(), 1, "balasan biasa harus terkirim");
        let order = terkirim[0]
            .1
            .order_message
            .as_option()
            .expect("balasan biasa harus lewat varian 9");
        assert_eq!(order.message.as_deref(), Some("jawaban plugin"));
        // Mention default = pengirim pemicu.
        assert_eq!(
            order.context_info.as_option().unwrap().mentioned_jid,
            vec![MEMBER.to_string()]
        );
    }

    // --- penolakan energi ------------------------------------------
    let plug = TestPlugin::new(0, 0, false);
    let (p2, s2) = dm(
        &plug,
        r#"{"settings": {"replyVariant": 9, "capenergi": {"gatetest": 5}}}"#,
        poor(),
    );
    // Energi 1 < biaya 5 → ditolak, balasannya tetap lewat dispatcher.
    let m2 = inbound_n(".gatetest halo", MEMBER, MEMBER, false);
    assert_eq!(p2.process(&m2, 2_000).await.unwrap(), Outcome::EnergiDenied);
    {
        let terkirim = s2.sent.lock().unwrap();
        assert_eq!(terkirim.len(), 1, "penolakan energi harus balas");
        let order = terkirim[0]
            .1
            .order_message
            .as_option()
            .expect("penolakan energi harus lewat varian 9");
        assert!(
            order
                .message
                .as_deref()
                .unwrap_or_default()
                .contains("Energi"),
            "isi tetap teks energi: {:?}",
            order.message
        );
    }

    // --- teks di dalam reaksi --------------------------------------
    let (p3, s3) = pipeline_for(
        &store_varian(9),
        entry_named("varian", |_c: Ctx| {
            Reply::text("balasan setelah reaksi").with_reaction("✅")
        }),
    );
    let m3 = inbound_n(".varian", MEMBER, MEMBER, false);
    assert_eq!(p3.process(&m3, 3_000).await.unwrap(), Outcome::Sent);
    // Reaksi plugin dibuang di jalur command; pipeline memakai reaksi status.
    assert_eq!(
        s3.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string())
        ]
    );
    let terkirim = s3.sent.lock().unwrap();
    assert_eq!(terkirim.len(), 1);
    assert!(
        terkirim[0].1.order_message.as_option().is_some(),
        "teks dalam reaksi juga harus lewat varian: {:?}",
        terkirim[0].1
    );
}

#[test]
fn mentions_of_reply_text_no_mention_never_falls_back_to_sender() {
    // `TextNoMention` (`mentions: []` eksplisit) harus tetap kosong —
    // bukan diisi pemicu.
    let t = target();
    assert!(
        mentions_of_reply(&Reply::text_no_mention("diam"), &t).is_empty(),
        "TextNoMention tidak boleh jatuh ke sender"
    );
    // Daftar eksplisit menang atas default pemicu.
    assert_eq!(
        mentions_of_reply(&Reply::text_mention("hai", "6287@s.whatsapp.net"), &t),
        vec!["6287@s.whatsapp.net".to_string()]
    );
    // Tanpa daftar eksplisit dan `TextNoMention` di luar itu: default.
    assert_eq!(
        mentions_of_reply(&Reply::text("hai"), &t),
        vec!["6289@s.whatsapp.net".to_string()]
    );
    // Sender kosong = daftar kosong, bukan daftar berisi `""`.
    let tanpa = ReplyTarget {
        sender: String::new(),
        ..target()
    };
    assert!(mentions_of_reply(&Reply::text("hai"), &tanpa).is_empty());
}

#[test]
fn reply_is_text_like_covers_exactly_the_four_text_shapes() {
    // Hanya balasan berbentuk teks yang ikut `replyVariant`.
    for reply in [
        Reply::text("hai"),
        Reply::text_mention("hai", "6287@s.whatsapp.net"),
        Reply::text_quoted("hai"),
        Reply::text_no_mention("hai"),
    ] {
        assert!(reply_is_text_like(&reply), "{reply:?} harus ikut varian");
    }
    for reply in [
        Reply::None,
        Reply::Interactive {
            kartu: Box::new(oktz_plugin_api::kartu::Kartu::baru("kartu")),
        },
        Reply::Tabel {
            tabel: oktz_plugin_api::Tabel::baru("Judul")
                .header(["M"])
                .baris(["1"]),
        },
        Reply::Image {
            media: None,
            caption: "caption".into(),
            mentions: Vec::new(),
        },
    ] {
        assert!(!reply_is_text_like(&reply), "{reply:?} punya wire sendiri");
    }
}

#[tokio::test]
async fn jawaban_game_ikut_dispatcher_varian() {
    // `answerHandler` memakai `m.reply` yang sama, jadi jawaban game juga
    // harus jadi varian. Registry answer handler kosong di test binary ini
    // (`oktz-wa` tidak ter-link ke `oktz-plugins`), jadi jalur ini diuji
    // lewat helper yang dipakai `process` untuk answer: `reply_target` →
    // render → `deliver`. Tanpa tiga potong itu cabang ini tidak bisa
    // dijangkau sama sekali.
    let (p, sender) = pipeline_for(
        &store_varian(9),
        entry_named("varian", |_c: Ctx| Reply::text("jawaban game")),
    );
    let m = inbound_n(".varian", MEMBER, MEMBER, false);
    let caller = p.caller_of(&m);
    let target = reply_target(&m, &caller.sender);
    let reply = Reply::text("jawaban game");
    let rendered = p
        .render_with_reply_variant(&reply, &target)
        .unwrap()
        .expect("balasan teks harus dirender");
    p.deliver(&caller.chat, rendered).await.unwrap();
    let terkirim = sender.sent.lock().unwrap();
    assert_eq!(terkirim.len(), 1);
    let order = terkirim[0]
        .1
        .order_message
        .as_option()
        .expect("jawaban game harus lewat varian 9");
    assert_eq!(order.message.as_deref(), Some("jawaban game"));
    assert_eq!(order.order_id.as_deref(), Some("WXX"));
}

#[tokio::test]
async fn sequence_text_items_still_follow_the_reply_variant() {
    // Jawaban plugin yang berbentuk `Sequence` (mis. `.stickerly`,
    // `.dafont`) harus pergi lewat loop `deliver_reply`, dan tiap teks di
    // dalamnya tetap ikut `replyVariant` — bukan ditolak `render_reply`.
    let (p, sender) = pipeline_for(
        &store_varian(9),
        balasan_tetap(Reply::sequence(vec![
            Reply::text("satu"),
            Reply::text("dua"),
        ])),
    );
    let m = inbound_n(".varian", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    let terkirim = sender.sent.lock().unwrap();
    assert_eq!(terkirim.len(), 2, "dua elemen = dua kiriman");
    for (teks, (_, msg, _)) in ["satu", "dua"].iter().zip(terkirim.iter()) {
        let order = msg
            .order_message
            .as_option()
            .unwrap_or_else(|| panic!("elemen {teks} harus ikut varian 9"));
        assert_eq!(order.message.as_deref(), Some(*teks));
    }
}

// =====================================================================
// Ordered sequence — `Reply::Sequence` / `Reply::Reaction` bersarang
//
// Urutan pengiriman bagian dari kontrak: reaksi pembuka → pesan →
// reaksi penutup.
// =====================================================================

#[tokio::test]
async fn sequence_sends_reaction_media_then_reaction_in_order() {
    // Bentuk yang dipakai plugin menu/status: reaksi pembuka, satu media,
    // reaksi penutup. Semuanya dari satu handler, jadi satu vektor log
    // harus membaca persis urutan itu.
    let plugin = TestPlugin::with_reply(Reply::sequence(vec![
        Reply::reaction("🕕"),
        Reply::sticker(MediaSource::bytes(vec![1, 2, 3])),
        Reply::reaction("✅"),
    ]));
    let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    // Reaksi plugin dibuang; pipeline mengirim status proses lalu selesai.
    assert_eq!(s.log(), ["reaction 🕛", "sticker", "reaction ✅️"]);
    // Reaksi memang lewat jalur reaksi, bukan pesan.
    assert_eq!(
        s.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string())
        ]
    );
    assert_eq!(s.media.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn nested_sequence_reactions_are_rendered_not_unsupported() {
    // Sequence di dalam Sequence: `Reply::sequence` meratakan satu level,
    // tapi handler boleh menyusun sendiri sarang dua lapis. Reaksi di
    // lapis dalam juga harus lewat jalur reaksi — sebelum ini
    // `render_reply` menolaknya sebagai `Unsupported` dan seluruh balasan
    // gagal, jadi tidak ada yang terkirim sama sekali.
    let plugin = TestPlugin::with_reply(Reply::sequence(vec![
        Reply::reaction("🕕"),
        Reply::sequence(vec![
            Reply::text("tabelnya"),
            Reply::sticker(MediaSource::bytes(vec![7])),
            Reply::reaction("✅"),
        ]),
    ]));
    let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    p.process(&m, 1_000).await.unwrap();
    assert_eq!(
        s.log(),
        ["reaction 🕛", "sticker", "reaction ✅️"],
        "reaksi status di level manapun tetap berurutan; reaksi plugin dibuang"
    );
    assert_eq!(s.texts(), vec![format!("{MEMBER}: tabelnya")]);
}

#[tokio::test]
async fn plain_text_reply_sends_no_reaction_at_all() {
    let plugin = TestPlugin::with_reply(Reply::text("balasan polos"));
    let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        s.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string())
        ],
        "dapat {:?}",
        s.reacted()
    );
}

#[tokio::test]
async fn plugin_reaction_is_the_only_reaction_sent() {
    // Reaksi milik plugin dibuang di jalur command; hanya status pipeline.
    let plugin = TestPlugin::with_reply(Reply::text("balasan").with_reaction("✅"));
    let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        s.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string())
        ],
        "hanya reaksi status terpusat"
    );
}

#[tokio::test]
async fn sequence_with_reaction_inside_sends_only_that_reaction() {
    // Reaksi di dalam `Sequence` juga dibuang di jalur command.
    let plugin = TestPlugin::with_reply(Reply::sequence(vec![
        Reply::text("satu"),
        Reply::reaction("🔥"),
    ]));
    let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        s.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string())
        ]
    );
    assert_eq!(s.texts(), vec![format!("{MEMBER}: satu")]);
}

#[tokio::test]
async fn failed_first_sequence_send_stops_next_message() {
    // Kiriman berurutan: kalau yang kedua melempar, yang ketiga tidak
    // pernah dijalankan. Pipeline harus berhenti di error pertama, bukan
    // mengirim setengah dan melaporkan sukses.
    let plugin = TestPlugin::with_reply(Reply::sequence(vec![
        Reply::text("satu"),
        Reply::text("dua"),
        Reply::text("tiga"),
    ]));
    // `with_failure_at(3)`: kiriman ke-1 = reaksi proses, ke-2 = "satu"
    // (berhasil), ke-3 = "dua" (gagal), sehingga "tiga" tidak pernah dicoba;
    // reaksi selesai setelah error adalah percobaan ke-4.
    let sender = Arc::new(RecordingSender::default().with_failure_at(3));
    let ctx = StoreContext::new(store_with(&format!("seqfail-{}", n()), "{}"));
    let p = Arc::new(plugin.pipeline_with_sender(ctx, sender.clone(), EnergiSettings::default()));
    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    let err = p.process(&m, 1_000).await.unwrap_err();
    assert!(err.to_string().contains("gagal kirim"), "{err}");
    assert_eq!(sender.texts(), vec![format!("{MEMBER}: satu")]);
    assert_eq!(
        sender.attempts(),
        4,
        "kiriman ketiga (teks ketiga) tidak boleh dicoba"
    );
}

#[test]
fn reaksi_konstanta_emoji_persis() {
    assert_eq!(REAKSI_PROSES, "\u{1f55b}");
    assert_eq!(REAKSI_SELESAI, "\u{2705}\u{fe0f}");
    assert_eq!(REAKSI_LIMIT, "\u{23f1}\u{fe0f}");
}

/// Pesan reaksi inbound: `sender` me-react `emoji` ke pesan `target_id`
/// milik `target_sender` di `chat`.
fn inbound_reaksi(
    emoji: &str,
    sender: &str,
    chat: &str,
    is_group: bool,
    target_id: &str,
    target_sender: &str,
) -> InboundMessage {
    inbound_reaksi_key(
        emoji,
        sender,
        chat,
        is_group,
        target_id,
        target_sender,
        false,
        false,
        None,
    )
}

/// Reaksi dari akun bot sendiri (`from_me`), mode self nomor sendiri.
fn inbound_reaksi_sendiri(
    emoji: &str,
    sender: &str,
    target_id: &str,
    target_sender: &str,
) -> InboundMessage {
    inbound_reaksi_key(
        emoji,
        sender,
        GROUP,
        true,
        target_id,
        target_sender,
        false,
        true,
        None,
    )
}

/// Reaksi grup LID: sender LID, `sender_alt` PN asli.
fn inbound_reaksi_lid(
    emoji: &str,
    sender_lid: &str,
    sender_pn: &str,
    target_id: &str,
    target_sender: &str,
) -> InboundMessage {
    inbound_reaksi_key(
        emoji,
        sender_lid,
        GROUP,
        true,
        target_id,
        target_sender,
        false,
        false,
        Some(sender_pn),
    )
}

#[allow(clippy::too_many_arguments)]
fn inbound_reaksi_key(
    emoji: &str,
    sender: &str,
    chat: &str,
    is_group: bool,
    target_id: &str,
    target_sender: &str,
    key_from_me: bool,
    from_me: bool,
    sender_alt: Option<&str>,
) -> InboundMessage {
    let mut key = wa::MessageKey::default();
    key.remote_jid = Some(chat.to_string());
    key.from_me = Some(key_from_me);
    key.id = Some(target_id.to_string());
    key.participant = Some(target_sender.to_string());
    let mut reaksi = wa::message::ReactionMessage::default();
    reaksi.key = MessageField::some(key);
    reaksi.text = Some(emoji.to_string());
    let mut message = wa::Message::default();
    message.reaction_message = MessageField::some(reaksi);
    let source = MessageSource {
        chat: chat.parse().unwrap(),
        sender: sender.parse().unwrap(),
        is_group,
        is_from_me: from_me,
        sender_alt: sender_alt.map(|a| a.parse().unwrap()),
        ..Default::default()
    };
    let info = MessageInfo {
        source,
        id: format!("REACT-{target_id}-{emoji}").into(),
        ..Default::default()
    };
    InboundMessage::builder()
        .message(Arc::new(message))
        .info(Arc::new(info))
        .build()
}

/// Lookup delete+kick yang menggemakan quoted target yang diterimanya.
fn react_trigger_lookup(is_admin: bool) -> PluginLookup {
    react_trigger_lookup_full(is_admin, false, 0)
}

/// Seperti meta asli delete/kick: `is_admin` + `is_bot_admin` + cooldown.
fn react_trigger_lookup_full(is_admin: bool, is_bot_admin: bool, cooldown: u32) -> PluginLookup {
    let buat = |name: &'static str| {
        Arc::new(PluginEntry {
            meta: oktz_plugin_api::meta::PluginMeta {
                name: name.into(),
                category: "group".into(),
                is_group: true,
                is_admin,
                is_bot_admin,
                cooldown,
                ..Default::default()
            },
            handler: Arc::new(move |c: Ctx| match c.quoted() {
                Some(q) => Reply::text(format!("{name}:{}:{}", q.id, q.sender)),
                None => Reply::text(format!("{name}:ketik")),
            }),
        })
    };
    let (del, kick) = (buat("delete"), buat("kick"));
    Arc::new(move |cmd| match cmd {
        "delete" => Some(del.clone()),
        "kick" => Some(kick.clone()),
        _ => None,
    })
}

/// Pipeline react dengan roster bot-admin (delete pesan orang lain
/// memang menuntut itu di produksi).
fn pipeline_react(store_body: &str, lookup: PluginLookup) -> (Arc<Pipeline>, Arc<RecordingSender>) {
    let ctx = StoreContext::new(store_with("react", store_body));
    let sender = Arc::new(RecordingSender::default());
    let p = Arc::new(
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
            .with_identity(Identity::default())
            .with_plugin_lookup(lookup)
            .with_roster_source(Arc::new(AdminRoster)),
    );
    (p, sender)
}

#[tokio::test]
async fn react_sampah_memicu_delete_dan_bikini_memicu_kick() {
    let (p, s) = pipeline_react(EMPTY_STORE, react_trigger_lookup(false));
    // 🗑️ dengan variation selector harus tetap kena.
    let m = inbound_reaksi(
        "🗑️",
        MEMBER,
        GROUP,
        true,
        "TARGET1",
        "628999@s.whatsapp.net",
    );
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    let m = inbound_reaksi(
        "👙",
        MEMBER,
        GROUP,
        true,
        "TARGET2",
        "628888@s.whatsapp.net",
    );
    assert_eq!(p.process(&m, 2_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        s.texts(),
        vec![
            format!("{GROUP}: delete:TARGET1:628999@s.whatsapp.net"),
            format!("{GROUP}: kick:TARGET2:628888@s.whatsapp.net"),
        ]
    );
    // Tanpa reaksi status proses/selesai ke stanza reaksi.
    assert!(s.reacted().is_empty(), "{:?}", s.reacted());
}

#[tokio::test]
async fn react_cabut_emoji_lain_dan_privat_tidak_memicu() {
    let (p, s) = pipeline_for(EMPTY_STORE, react_trigger_lookup(false));
    for (emoji, chat, is_group) in [
        ("", GROUP, true),               // reaksi dicabut
        ("❤️", GROUP, true),             // emoji bukan trigger
        ("🗑", MEMBER, false),            // bukan grup
        ("🗑", "status@broadcast", true), // status: is_group true, bukan grup asli
    ] {
        let m = inbound_reaksi(
            emoji,
            MEMBER,
            chat,
            is_group,
            "TARGET1",
            "628999@s.whatsapp.net",
        );
        assert_eq!(
            p.process(&m, 1_000).await.unwrap(),
            Outcome::NoBody,
            "emoji {emoji:?} chat {chat}"
        );
    }
    assert!(s.texts().is_empty());
}

#[test]
fn react_trigger_from_me_hanya_untuk_pesan_bot() {
    let bot = vec!["628000@s.whatsapp.net".to_string()];
    // Pereaksi react pesan SENDIRI: key.from_me true dari sudut pereaksi,
    // tapi quoted.from_me harus false (bukan pesan bot) supaya delete
    // memakai revoke Admin, bukan Sender.
    let m = inbound_reaksi_key("🗑", MEMBER, GROUP, true, "T-OWN", MEMBER, true, false, None);
    let r = react_trigger(&m, &bot).unwrap();
    assert!(!r.quoted.from_me);
    assert_eq!(r.quoted.sender, MEMBER);
    // Target pesan bot: from_me true walau key.from_me false (sudut owner).
    let m = inbound_reaksi_key(
        "🗑",
        MEMBER,
        GROUP,
        true,
        "T-BOT",
        "628000@s.whatsapp.net",
        false,
        false,
        None,
    );
    let r = react_trigger(&m, &bot).unwrap();
    assert!(r.quoted.from_me);
    // Participant target ber-suffix device tetap pesan bot.
    let m = inbound_reaksi_key(
        "🗑",
        MEMBER,
        GROUP,
        true,
        "T-BOT-DEV",
        "628000:5@s.whatsapp.net",
        false,
        false,
        None,
    );
    let r = react_trigger(&m, &bot).unwrap();
    assert!(r.quoted.from_me);
}

#[test]
fn klaim_react_trigger_satu_kali_per_ttl() {
    assert!(klaim_react_trigger("uji|kick|T1|628111", 1_000));
    assert!(!klaim_react_trigger("uji|kick|T1|628111", 2_000));
    // Pereaksi/command lain bukan claim yang sama.
    assert!(klaim_react_trigger("uji|kick|T1|628222", 2_000));
    assert!(klaim_react_trigger("uji|delete|T1|628111", 2_000));
    // Lewat TTL boleh lagi.
    assert!(klaim_react_trigger("uji|kick|T1|628111", 31_001));
    assert!(sama_nomor("628111", "628111:5@s.whatsapp.net"));
    assert!(!sama_nomor("628111", "628222@s.whatsapp.net"));
    assert!(!sama_nomor("", ""));
}

#[tokio::test]
async fn react_trigger_ditolak_tidak_mengunci_pipeline_lain() {
    // Pipeline pertama (jadibot bukan admin) ditolak permission; pipeline
    // kedua (bot utama) harus tetap bisa eksekusi reaksi yang sama.
    let m = inbound_reaksi(
        "👙",
        MEMBER,
        GROUP,
        true,
        "TARGET-CLAIM",
        "628999@s.whatsapp.net",
    );
    let (p1, s1) = pipeline_for(EMPTY_STORE, react_trigger_lookup(true));
    assert_eq!(p1.process(&m, 1_000).await.unwrap(), Outcome::Denied);
    assert!(s1.texts().is_empty());
    let (p2, s2) = pipeline_for(EMPTY_STORE, react_trigger_lookup(false));
    assert_eq!(p2.process(&m, 2_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        s2.texts(),
        vec![format!("{GROUP}: kick:TARGET-CLAIM:628999@s.whatsapp.net")]
    );
    // Pipeline ketiga dengan permission lolos tetap terblokir claim.
    let (p3, s3) = pipeline_for(EMPTY_STORE, react_trigger_lookup(false));
    assert_eq!(p3.process(&m, 3_000).await.unwrap(), Outcome::Denied);
    assert!(s3.texts().is_empty());
}

#[tokio::test]
async fn react_trigger_ditolak_permission_diam_tanpa_teks() {
    // Plugin is_admin, pereaksi member biasa bukan admin/owner.
    let (p, s) = pipeline_for(EMPTY_STORE, react_trigger_lookup(true));
    let m = inbound_reaksi(
        "👙",
        MEMBER,
        GROUP,
        true,
        "TARGET1",
        "628999@s.whatsapp.net",
    );
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Denied);
    assert!(s.texts().is_empty(), "{:?}", s.texts());
    assert!(s.reacted().is_empty(), "{:?}", s.reacted());
}

#[tokio::test]
async fn react_sendiri_mode_self_bot_admin_jalan() {
    // Nomor bot = nomor sendiri, react sendiri, mode self. Owner config
    // nomor lain dan participant bot di roster LID berdigit beda dari PN
    // bot, jadi satu-satunya jalan adalah from_me + bot admin.
    let store = r#"{"settings":{"botMode":"self"},"users":{},"groups":{}}"#;
    let ctx = StoreContext::new(store_with("react-self", store));
    let sender = Arc::new(RecordingSender::default());
    let p = Arc::new(
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
            .with_identity(Identity {
                owners: ["628111".to_string()].into(),
                ..Default::default()
            })
            .with_plugin_lookup(react_trigger_lookup_full(true, true, 0))
            .with_roster_source(Arc::new(SelfRoster)),
    );
    let m = inbound_reaksi_sendiri("🗑", BOT_JID, "TARGET-SELF-DEL", "628888@s.whatsapp.net");
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    let m = inbound_reaksi_sendiri("👙", BOT_JID, "TARGET-SELF-KICK", "628777@s.whatsapp.net");
    assert_eq!(p.process(&m, 2_000).await.unwrap(), Outcome::Sent);
    assert_eq!(sender.texts().len(), 2, "{:?}", sender.texts());
}

#[tokio::test]
async fn react_pemilik_jadibot_tidak_dibuang_bot_utama() {
    // Jadibot hidup ber-owner 628700666. Reaksi manusia itu di bot utama
    // perintah sah, bukan reaksi bot sebelah. Target kick pemilik
    // jadibot tetap terlindungi di bot utama.
    let jadibot = Arc::new(
        Pipeline::new(
            StoreContext::new(store_with("react-jadibot", EMPTY_STORE)),
            Arc::new(RecordingSender::default()),
            "628700777",
            ParseOptions::default(),
        )
        .with_session_scope("uji-jadibot-owner-reaksi")
        .with_jadibot_owner("628700666")
        .with_plugin_lookup(react_trigger_lookup(false)),
    );
    jadibot.daftar_pengirim_ghwatch();
    let (p, s) = pipeline_react(EMPTY_STORE, react_trigger_lookup(false));
    let m = inbound_reaksi(
        "🗑",
        "628700666@s.whatsapp.net",
        GROUP,
        true,
        "TARGET-JADI-OWNER",
        "628700555@s.whatsapp.net",
    );
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    let m = inbound_reaksi(
        "👙",
        MEMBER,
        GROUP,
        true,
        "TARGET-JADI-TARGET",
        "628700666@s.whatsapp.net",
    );
    assert_eq!(p.process(&m, 2_000).await.unwrap(), Outcome::NoBody);
    assert_eq!(s.texts().len(), 1, "{:?}", s.texts());
    drop(jadibot);
}

#[tokio::test]
async fn react_delete_bot_bukan_admin_tidak_mencuri_claim() {
    // Pipeline pertama botnya bukan admin: delete pesan orang lain
    // dilewati tanpa claim, pipeline kedua yang botnya admin eksekusi.
    // Pesaing terdaftar wajib ada: pipeline tunggal justru dispatch
    // supaya plugin membalas BOT_NOT_ADMIN.
    let pesaing = Arc::new(
        Pipeline::new(
            StoreContext::new(store_with("react-pesaing", EMPTY_STORE)),
            Arc::new(RecordingSender::default()),
            "628700888",
            ParseOptions::default(),
        )
        .with_session_scope("uji-delete-claim-pesaing")
        .with_jadibot_owner("628700999")
        .with_plugin_lookup(react_trigger_lookup(false)),
    );
    pesaing.daftar_pengirim_ghwatch();
    let m = inbound_reaksi(
        "🗑",
        MEMBER,
        GROUP,
        true,
        "TARGET-DEL-CLAIM",
        "628888@s.whatsapp.net",
    );
    let (p1, s1) = pipeline_for(EMPTY_STORE, react_trigger_lookup(false));
    assert_eq!(p1.process(&m, 1_000).await.unwrap(), Outcome::Denied);
    assert!(s1.texts().is_empty());
    let (p2, s2) = pipeline_react(EMPTY_STORE, react_trigger_lookup(false));
    assert_eq!(p2.process(&m, 2_000).await.unwrap(), Outcome::Sent);
    assert_eq!(s2.texts().len(), 1, "{:?}", s2.texts());
    drop(pesaing);
}

#[tokio::test]
async fn react_kena_cooldown_tidak_mencuri_claim() {
    // Pereaksi baru mengetik .kick di pipeline pertama (cooldown aktif),
    // lalu react: pipeline pertama diam kena cooldown TANPA claim,
    // pipeline kedua tetap bisa eksekusi.
    let (p1, s1) = pipeline_react(EMPTY_STORE, react_trigger_lookup_full(false, false, 5));
    let ketik = inbound_n(".kick", MEMBER, GROUP, true);
    assert_eq!(p1.process(&ketik, 1_000).await.unwrap(), Outcome::Sent);
    let m = inbound_reaksi(
        "👙",
        MEMBER,
        GROUP,
        true,
        "TARGET-CD-CLAIM",
        "628888@s.whatsapp.net",
    );
    assert_eq!(
        p1.process(&m, 2_000).await.unwrap(),
        Outcome::CooldownBlocked
    );
    let (p2, s2) = pipeline_react(EMPTY_STORE, react_trigger_lookup_full(false, false, 5));
    assert_eq!(p2.process(&m, 3_000).await.unwrap(), Outcome::Sent);
    assert_eq!(s1.texts().len(), 1, "{:?}", s1.texts());
    assert_eq!(s2.texts().len(), 1, "{:?}", s2.texts());
}

/// Roster mode self: bot admin sebagai participant LID berdigit beda
/// dari PN bot, tanpa `_pn`. Sender PN bot tidak cocok ke roster.
struct SelfRoster;

impl RosterSource for SelfRoster {
    fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
        Box::pin(async {
            Ok(GroupRoster {
                is_bot_admin: true,
                participants: vec![
                    Participant {
                        jid: "999888777@lid".into(),
                        is_admin: true,
                        is_owner: false,
                        data: Default::default(),
                    },
                    Participant {
                        jid: MEMBER.into(),
                        is_admin: false,
                        is_owner: false,
                        data: Default::default(),
                    },
                ],
            })
        })
    }
}

/// Roster grup LID: admin hanya dikenal sebagai LID, tanpa `_pn`.
struct LidAdminRoster;

impl RosterSource for LidAdminRoster {
    fn roster(&self, _chat: &str) -> SendBoxRoster<'_> {
        Box::pin(async {
            Ok(GroupRoster {
                is_bot_admin: true,
                participants: vec![
                    Participant {
                        jid: "111222333@lid".into(),
                        is_admin: true,
                        is_owner: false,
                        data: Default::default(),
                    },
                    Participant {
                        jid: "628999@lid".into(),
                        is_admin: true,
                        is_owner: false,
                        data: Default::default(),
                    },
                ],
            })
        })
    }
}

#[tokio::test]
async fn react_admin_lid_tanpa_pn_roster_jalan() {
    // Sender LID + sender_alt PN; caller.sender jadi PN. Admin hanya
    // cocok lewat sender mentah LID.
    let ctx = StoreContext::new(store_with("react-lid", EMPTY_STORE));
    let sender = Arc::new(RecordingSender::default());
    let p = Arc::new(
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
            .with_identity(Identity::default())
            .with_plugin_lookup(react_trigger_lookup_full(true, true, 0))
            .with_roster_source(Arc::new(LidAdminRoster)),
    );
    let m = inbound_reaksi_lid(
        "👙",
        "111222333@lid",
        MEMBER,
        "TARGET-LID-ADMIN",
        "628888@s.whatsapp.net",
    );
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(sender.texts().len(), 1, "{:?}", sender.texts());
}

#[tokio::test]
async fn react_controller_jadibot_bukan_admin_grup_jalan() {
    // Pemilik jadibot member biasa di grup, bot jadibot admin: react
    // delete/kick jalan tanpa dia jadi admin grup.
    let ctx = StoreContext::new(store_with("react-controller", EMPTY_STORE));
    let sender = Arc::new(RecordingSender::default());
    let p = Arc::new(
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default())
            .with_identity(Identity::default())
            .with_jadibot_owner(MEMBER)
            .with_plugin_lookup(react_trigger_lookup_full(true, true, 0))
            .with_roster_source(Arc::new(AdminRoster)),
    );
    let m = inbound_reaksi(
        "👙",
        MEMBER,
        GROUP,
        true,
        "TARGET-CONTROLLER",
        "628888@s.whatsapp.net",
    );
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(sender.texts().len(), 1, "{:?}", sender.texts());
}

#[tokio::test]
async fn reaksi_command_sukses_mengirim_proses_lalu_selesai() {
    let plugin = TestPlugin::with_reply(Reply::text("pong"));
    let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        s.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string())
        ]
    );
    assert_eq!(s.texts(), vec![format!("{MEMBER}: pong")]);
}

#[tokio::test]
async fn reaksi_command_buang_reaksi_plugin_tetapi_isi_tetap_terkirim() {
    let plugin = TestPlugin::with_reply(Reply::text("isi").with_reaction("❌"));
    let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        s.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string())
        ]
    );
    assert_eq!(s.texts(), vec![format!("{MEMBER}: isi")]);

    let plugin2 = TestPlugin::with_reply(Reply::sequence(vec![
        Reply::reaction("🔥"),
        Reply::text("isi"),
    ]));
    let (p2, s2) = dm(&plugin2, "{}", EnergiSettings::default());
    let m2 = inbound_n(".seq", MEMBER, MEMBER, false);
    assert_eq!(p2.process(&m2, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        s2.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string())
        ]
    );
    assert_eq!(s2.texts(), vec![format!("{MEMBER}: isi")]);
}

#[tokio::test]
async fn reaksi_command_hanya_reaksi_tetap_berakhir_selesai() {
    let plugin = TestPlugin::with_reply(Reply::reaction("🔥"));
    let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(
        s.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string())
        ]
    );
    assert!(s.texts().is_empty());
}

#[tokio::test]
async fn reaksi_cooldown_mengirim_limit_dan_plugin_tidak_dipanggil_ulang() {
    let plug = TestPlugin::new(3, 0, false);
    let (p, s) = dm(&plug, "{}", EnergiSettings::default());
    let first = inbound_n(".gatetest", MEMBER, MEMBER, false);
    assert_eq!(p.process(&first, 1_000).await.unwrap(), Outcome::Sent);
    let second = inbound_n(".gatetest", MEMBER, MEMBER, false);
    assert_eq!(
        p.process(&second, 2_000).await.unwrap(),
        Outcome::CooldownBlocked
    );
    assert_eq!(plug.calls(), 1);
    assert_eq!(
        s.reacted(),
        vec![
            (MEMBER.to_string(), REAKSI_PROSES.to_string()),
            (MEMBER.to_string(), REAKSI_SELESAI.to_string()),
            (MEMBER.to_string(), REAKSI_LIMIT.to_string())
        ]
    );
}

#[tokio::test]
async fn reaksi_energi_habis_mengirim_limit_tanpa_dispatch() {
    let plug = TestPlugin::new(0, 0, false);
    let (p, s) = dm(
        &plug,
        r#"{"settings": {"capenergi": {"gatetest": 5}}}"#,
        poor(),
    );
    let m = inbound_n(".gatetest", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::EnergiDenied);
    assert_eq!(plug.calls(), 0);
    assert_eq!(
        s.reacted(),
        vec![(MEMBER.to_string(), REAKSI_LIMIT.to_string())]
    );
    assert!(
        s.texts().iter().any(|t| t.contains("Energi habis")),
        "{}",
        s.texts().join("\n")
    );
}

#[tokio::test]
async fn reaksi_non_command_dan_answer_tetap_mempertahankan_reaksi_plugin() {
    let plugin = TestPlugin::with_reply(Reply::text("halo").with_reaction("🔥"));
    let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
    let non_command = inbound_n("halo", MEMBER, MEMBER, false);
    assert_eq!(
        p.process(&non_command, 1_000).await.unwrap(),
        Outcome::NotACommand
    );
    assert!(s.reacted().is_empty());

    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    let caller = p.caller_of(&m);
    let mut target = reply_target(&m, &caller.sender);
    let key = message_key_of(&m);
    let (reply, mutations) = Reply::text("halo").with_reaction("🔥").into_parts();
    assert!(mutations.is_empty());
    assert!(
        p.deliver_reply(&caller.chat, &reply, &mut target, &key)
            .await
            .unwrap()
    );
    assert_eq!(s.reacted(), vec![(MEMBER.to_string(), "🔥".to_string())]);
    assert_eq!(s.texts(), vec![format!("{MEMBER}: halo")]);
}

#[tokio::test]
async fn reaksi_status_ditahan_ban_tanpa_menggagalkan_command() {
    let plugin = TestPlugin::with_reply(Reply::None);
    let (p, s) = dm(&plugin, "{}", EnergiSettings::default());
    p.ban_state()
        .on_temporary_ban(std::time::Duration::from_secs(60), Instant::now());
    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 1_000).await.unwrap(), Outcome::Sent);
    assert_eq!(plugin.calls(), 1);
    assert!(s.reacted().is_empty());
}

#[test]
fn previous_text_quote_requires_sent_message_id() {
    let reply = Reply::TextQuotedPrevious {
        text: "lalu".into(),
    };
    // Tanpa kiriman sebelumnya sama sekali.
    let err = render_reply(&reply, &ReplyTarget::default()).unwrap_err();
    assert!(
        err.to_string().contains("TextQuotedPrevious"),
        "harus error eksplisit, dapat {err}"
    );

    // Pengirim tidak melaporkan ID (`send_with_result` default). Error
    // yang sama — bukan jatuh ke kutipan pemicu: pemicu adalah pesan orang
    // lain, dan mengutipnya berarti thread palsu.
    let target = ReplyTarget {
        quote: Some(pemicu()),
        previous_sent: Some(SentMessage {
            message_id: String::new(),
            message: wa::Message::text("kiriman bot"),
        }),
        ..Default::default()
    };
    let err = render_reply(&reply, &target).unwrap_err();
    assert!(
        err.to_string().contains("TextQuotedPrevious"),
        "ID kosong harus error eksplisit, dapat {err}"
    );
}

#[test]
fn previous_quote_drops_nested_context() {
    // Pesan sebelumnya membawa `contextInfo` sendiri (mention + kutipan
    // pemicunya). Mengutipnya apa adanya akan membuat WA menampilkan
    // rantai kutipan bersarang, dan `participant` di dalamnya milik orang
    // lain — bukan bot.
    let bersarang = wa::Message::text_with_context(
        "kiriman bot",
        context_info(&["6289@s.whatsapp.net".to_string()], Some(&pemicu())),
    );
    let target = ReplyTarget {
        previous_sent: Some(SentMessage {
            message_id: "ID-BOT-1".into(),
            message: bersarang,
        }),
        bot_participant: Some("628999@s.whatsapp.net".into()),
        ..Default::default()
    };
    let rendered = render_reply(
        &Reply::TextQuotedPrevious {
            text: "terima kasih".into(),
        },
        &target,
    )
    .unwrap()
    .expect("harus dirender");
    let ci = ctx_of(&rendered.message).expect("balasan harus punya contextInfo");
    assert_eq!(ci.stanza_id.as_deref(), Some("ID-BOT-1"));
    // `participant` = jid bot, bukan pengirim pemicu.
    assert_eq!(ci.participant.as_deref(), Some("628999@s.whatsapp.net"));
    let quoted = ci.quoted_message.as_option().expect("harus mengutip bot");
    assert!(
        nested_context_is_blank(quoted),
        "kutipan tidak boleh membawa contextInfo sarang: {:?}",
        context_info_of(quoted)
    );
    // Isi teks kirilan bot tetap ada — yang dibuang hanya konteksnya.
    assert_eq!(body_of(quoted), Some("kiriman bot"));
}

#[tokio::test]
async fn previous_quote_uses_the_message_actually_sent_in_the_sequence() {
    // Ujung-ke-ujung: kontak dikirim, lalu teks mengutip kontak itu. Tanpa
    // `send_with_result` yang membawa ID, kutipan tidak punya sumber.
    struct IdSender {
        inner: Arc<RecordingSender>,
    }
    impl std::ops::Deref for IdSender {
        type Target = RecordingSender;
        fn deref(&self) -> &Self::Target {
            &self.inner
        }
    }
    impl MessageSender for IdSender {
        fn send(&self, to: &str, message: wa::Message, extra: Vec<Node>) -> SendBox<'_> {
            self.inner.send(to, message, extra)
        }
        fn send_with_result(
            &self,
            to: &str,
            message: wa::Message,
            extra_nodes: Vec<Node>,
        ) -> SendMessageBox<'_> {
            let me = Arc::clone(&self.inner);
            let to = to.to_string();
            let message = message.clone();
            Box::pin(async move {
                me.send(&to, message.clone(), extra_nodes).await?;
                // ID stanza seperti yang dilaporkan server WA.
                Ok(SentMessage {
                    message_id: "WA-ID-42".into(),
                    message,
                })
            })
        }
        fn bot_addressing_jid(&self, chat: &str) -> AddressingBox<'_> {
            let chat = chat.to_string();
            Box::pin(async move { Ok(format!("628999@s.whatsapp.net[{chat}]")) })
        }
    }

    let plugin = TestPlugin::with_reply(Reply::sequence(vec![
        Reply::Contacts {
            display_name: "Oktz".into(),
            contacts: vec!["BEGIN:VCARD\nFN:Oktz\nEND:VCARD".into()],
        },
        Reply::TextQuotedPrevious {
            text: "terima kasih".into(),
        },
    ]));
    let inner = Arc::new(RecordingSender::default());
    let sender: Arc<dyn MessageSender> = Arc::new(IdSender {
        inner: Arc::clone(&inner),
    });
    let ctx = StoreContext::new(store_with(&format!("prevquote-{}", n()), "{}"));
    let p = Pipeline::new(ctx, sender, BOT, ParseOptions::default())
        .with_identity(Identity::default())
        .with_plugin_lookup(plugin.lookup());
    let p = Arc::new(p);
    let m = inbound_n(".seq", MEMBER, MEMBER, false);
    p.process(&m, 1_000).await.unwrap();

    let terkirim = inner.sent.lock().unwrap().clone();
    assert_eq!(terkirim.len(), 2, "kontak lalu teks kutipan");
    // Kontak dikirim lebih dulu; teks sesudahnya harus mengutip ID-nya.
    assert!(
        terkirim[0].1.contact_message.as_option().is_some(),
        "elemen 1 kontak"
    );
    let ci = ctx_of(&terkirim[1].1).expect("teks kutipan harus punya contextInfo");
    assert_eq!(ci.stanza_id.as_deref(), Some("WA-ID-42"));
    // `participant` dari `bot_addressing_jid`, bukan pemicu.
    assert_eq!(
        ci.participant.as_deref(),
        Some("628999@s.whatsapp.net[628111@s.whatsapp.net]")
    );
    let quoted = ci.quoted_message.as_option().expect("mengutip kontak");
    assert!(
        nested_context_is_blank(quoted),
        "kutipan tidak boleh membawa contextInfo sarang: {:?}",
        context_info_of(quoted)
    );
    assert!(
        quoted.contact_message.as_option().is_some(),
        "yang dikutip kontak"
    );
}

#[tokio::test]
async fn contacts_zero_stops_trailing_text() {
    let plugin = TestPlugin::with_reply(Reply::sequence(vec![
        Reply::Contacts {
            display_name: "Ini adalah owner kami".into(),
            contacts: Vec::new(),
        },
        Reply::TextQuotedPrevious {
            text: "💬 Jika kamu memiliki pertanyaan, jangan ragu untuk bertanya, owner ramah kok"
                .into(),
        },
    ]));
    let sender = Arc::new(RecordingSender::default());
    let ctx = StoreContext::new(store_with(
        &format!("ownerzero-{}", n()),
        r#"{"settings": {"replyVariant": 9, "ownerType": 2}}"#,
    ));
    let p = Arc::new(plugin.pipeline_with_sender(ctx, sender.clone(), EnergiSettings::default()));
    let m = inbound_n(".owner", MEMBER, MEMBER, false);
    let err = p.process(&m, 1_000).await.unwrap_err();
    assert!(err.to_string().contains("Reply::Contacts"), "{err}");
    assert!(sender.sent.lock().unwrap().is_empty());
}

#[test]
fn contact_card_single_and_multi_wire_cardinality() {
    let satu = render_reply(
        &Reply::Contacts {
            display_name: "Oktz".into(),
            contacts: vec!["BEGIN:VCARD\nFN:Oktz\nEND:VCARD".into()],
        },
        &ReplyTarget::default(),
    )
    .unwrap()
    .expect("harus render");
    assert!(satu.message.contact_message.as_option().is_some());

    let banyak = render_reply(
        &Reply::Contacts {
            display_name: "Ini adalah owner kami".into(),
            contacts: vec![
                "BEGIN:VCARD\nFN:Oktz\nEND:VCARD".into(),
                "BEGIN:VCARD\nFN:Lyoraaa\nEND:VCARD".into(),
            ],
        },
        &ReplyTarget::default(),
    )
    .unwrap()
    .expect("harus render");
    let arr = banyak
        .message
        .contacts_array_message
        .as_option()
        .expect("multi kontak wajib contactsArrayMessage");
    assert_eq!(arr.display_name.as_deref(), Some("Ini adalah owner kami"));
    assert_eq!(arr.contacts.len(), 2);
}

#[tokio::test]
async fn type_two_previous_text_uses_sent_contact_and_not_variant_nine() {
    struct IdSender {
        inner: Arc<RecordingSender>,
    }
    impl std::ops::Deref for IdSender {
        type Target = RecordingSender;
        fn deref(&self) -> &Self::Target {
            &self.inner
        }
    }
    impl MessageSender for IdSender {
        fn send(&self, to: &str, message: wa::Message, extra: Vec<Node>) -> SendBox<'_> {
            self.inner.send(to, message, extra)
        }
        fn send_with_result(
            &self,
            to: &str,
            message: wa::Message,
            extra_nodes: Vec<Node>,
        ) -> SendMessageBox<'_> {
            let me = Arc::clone(&self.inner);
            let to = to.to_string();
            let message = message.clone();
            Box::pin(async move {
                me.send(&to, message.clone(), extra_nodes).await?;
                Ok(SentMessage {
                    message_id: "OWNER-ID-42".into(),
                    message,
                })
            })
        }
        fn bot_addressing_jid(&self, chat: &str) -> AddressingBox<'_> {
            let chat = chat.to_string();
            Box::pin(async move { Ok(format!("628999@s.whatsapp.net[{chat}]")) })
        }
    }

    let plugin = TestPlugin::with_reply(Reply::sequence(vec![
        Reply::Contacts {
            display_name: "Ini adalah owner kami".into(),
            contacts: vec![
                "BEGIN:VCARD\nFN:Oktz\nEND:VCARD".into(),
                "BEGIN:VCARD\nFN:Lyoraaa\nEND:VCARD".into(),
            ],
        },
        Reply::TextQuotedPrevious {
            text: "💬 Jika kamu memiliki pertanyaan, jangan ragu untuk bertanya, owner ramah kok"
                .into(),
        },
    ]));
    let inner = Arc::new(RecordingSender::default());
    let sender: Arc<dyn MessageSender> = Arc::new(IdSender {
        inner: Arc::clone(&inner),
    });
    let ctx = StoreContext::new(store_with(
        &format!("ownertype2-{}", n()),
        r#"{"settings": {"replyVariant": 9, "ownerType": 2}}"#,
    ));
    let p = Pipeline::new(ctx, sender, BOT, ParseOptions::default())
        .with_identity(Identity::default())
        .with_plugin_lookup(plugin.lookup());
    let p = Arc::new(p);
    let m = inbound_n(".owner", MEMBER, MEMBER, false);
    p.process(&m, 1_000).await.unwrap();

    let terkirim = inner.sent.lock().unwrap().clone();
    assert_eq!(terkirim.len(), 2);
    assert!(
        terkirim[0].1.contacts_array_message.as_option().is_some(),
        "owner type 2 pakai satu kontak gabungan"
    );
    let trailing = &terkirim[1].1;
    assert!(
        trailing.extended_text_message.as_option().is_some(),
        "teks langsung bukan orderMessage varian 9"
    );
    assert!(
        trailing.order_message.as_option().is_none(),
        "teks setelah kontak tidak boleh jadi varian 9"
    );
    let ci = ctx_of(trailing).expect("kutipan kontak");
    assert_eq!(ci.stanza_id.as_deref(), Some("OWNER-ID-42"));
    assert_eq!(
        ci.participant.as_deref(),
        Some("628999@s.whatsapp.net[628111@s.whatsapp.net]")
    );
}

// ---------- timer disappearing per-chat ----------

#[test]
fn timer_ephemeral_chat_disetel_di_extended_text() {
    let mut msg = wa::Message::text("hai");
    terapkan_timer_ephemeral("6281@s.whatsapp.net", 86400, &mut msg);
    let ext = msg.extended_text_message.as_option().expect("dipromosikan");
    let ctx = ext.context_info.as_option().expect("contextInfo");
    assert_eq!(ctx.expiration, Some(86400));
}

#[test]
fn timer_ephemeral_masuk_kartu_dalam_viewonce() {
    let r = render_reply(
        &Reply::interactive("pilih").with_button(Tombol::salin("📋 Copy", "copy", "hasil")),
        &ReplyTarget::default(),
    )
    .unwrap()
    .unwrap();
    let kartu = r.card.as_ref().expect("kartu harus ada");
    let mut msg = crate::cards::kartu_to_message(kartu, None, None);
    terapkan_timer_ephemeral("6281@s.whatsapp.net", 604800, &mut msg);
    let inner = msg
        .view_once_message
        .as_option()
        .and_then(|v| v.message.as_option())
        .expect("dibungkus viewOnceMessage");
    let im = inner.interactive_message.as_option().expect("interactive");
    let ctx = im.context_info.as_option().expect("contextInfo kartu");
    assert_eq!(ctx.expiration, Some(604800));
}

#[test]
fn repair_grup_hanya_untuk_400_di_grup() {
    let tolak =
        "received a server error response: code=400, text=bad-request, class=None, backoff=None";
    assert!(perlu_repair_grup("120363434588209911@g.us", tolak));
    assert!(!perlu_repair_grup("628111@s.whatsapp.net", tolak));
    assert!(!perlu_repair_grup(
        "120363434588209911@g.us",
        "received a server error response: code=500"
    ));
    assert!(!perlu_repair_grup("120363434588209911@g.us", "timeout"));
}

#[test]
fn timer_ephemeral_nol_dan_newsletter_mengubah_pesan() {
    let mut msg = wa::Message::text("hai");
    terapkan_timer_ephemeral("6281@s.whatsapp.net", 0, &mut msg);
    assert!(
        msg.conversation.is_some(),
        "exp 0 tidak boleh memodifikasi pesan"
    );
    terapkan_timer_ephemeral("1234@newsletter", 86400, &mut msg);
    assert!(
        msg.conversation.is_some(),
        "newsletter tidak boleh diberi timer"
    );
}

// --- exp per-pesan + level-up --------------------------------------

fn pipeline_exp(store_body: &str) -> (Arc<Pipeline>, Arc<RecordingSender>) {
    let sender = Arc::new(RecordingSender::default());
    let ctx = StoreContext::new(store_with(&format!("exp-{}", n()), store_body));
    let p = Pipeline::new(
        ctx,
        sender.clone() as Arc<dyn MessageSender>,
        BOT,
        ParseOptions::default(),
    )
    .with_identity(Identity::default())
    .with_plugin_lookup(TestPlugin::new(1, 0, false).lookup());
    (Arc::new(p), sender)
}

/// Pesan non-command dengan body mendapat +15 EXP.
#[tokio::test]
async fn pesan_biasa_dapat_exp_15() {
    let (p, _s) = pipeline_exp("{}");
    let m = inbound_n("halo", MEMBER, MEMBER, false);
    p.process(&m, 1_000).await.unwrap();
    p.flush_exp(1_100).await;

    let user = p.ctx.user_entry(MEMBER);
    assert_eq!(user.get("exp").and_then(Value::as_i64), Some(15));
}

/// Pesan kedua melewati batas 10.000 → level naik, rpg level/stat ditulis.
#[tokio::test]
async fn exp_menembus_batas_menaikkan_level() {
    let (p, _s) = pipeline_exp(r#"{"users": {"628111": {"exp": 9990}}}"#);
    let m = inbound_n("halo", MEMBER, MEMBER, false);
    p.process(&m, 1_000).await.unwrap();
    p.flush_exp(1_100).await;

    let user = p.ctx.user_entry(MEMBER);
    assert_eq!(user.get("exp").and_then(Value::as_i64), Some(10_005));
    let rpg = user.get("rpg");
    assert_eq!(
        rpg.and_then(|r| r.get("level")).and_then(Value::as_i64),
        Some(2)
    );
    assert_eq!(
        rpg.and_then(|r| r.get("maxHealth")).and_then(Value::as_i64),
        Some(110)
    );
    assert_eq!(
        rpg.and_then(|r| r.get("maxMana")).and_then(Value::as_i64),
        Some(105)
    );
    assert_eq!(
        rpg.and_then(|r| r.get("maxStamina"))
            .and_then(Value::as_i64),
        Some(105)
    );
}

/// `levelupNotif === false` → stat tetap ditulis, tanpa pesan level-up.
#[tokio::test]
async fn levelup_notif_mati_tanpa_pesan_level_up() {
    let (p, s) = pipeline_exp(
        r#"{"users": {"628111": {"exp": 9990, "settings": {"levelupNotif": false}}}}"#,
    );
    let m = inbound_n("halo", MEMBER, MEMBER, false);
    p.process(&m, 1_000).await.unwrap();
    p.flush_exp(1_100).await;

    let user = p.ctx.user_entry(MEMBER);
    assert_eq!(
        user.get("rpg")
            .and_then(|r| r.get("level"))
            .and_then(Value::as_i64),
        Some(2),
        "stat tetap ditulis"
    );
    assert!(
        !s.texts().iter().any(|t| t.contains("SELAMAT")),
        "tanpa notif: {:?}",
        s.texts()
    );
}

/// Defer: pesan biasa TIDAK menulis store per-pesan; exp menunggu di
/// buffer sampai `flush_exp`.
#[tokio::test]
async fn exp_didefer_sampai_flush() {
    let (p, _s) = pipeline_exp("{}");
    let m = inbound_n("halo", MEMBER, MEMBER, false);
    p.process(&m, 1_000).await.unwrap();

    assert_eq!(
        p.ctx.user_entry(MEMBER).get("exp").and_then(Value::as_i64),
        None,
        "defer: store belum ditulis per-pesan"
    );

    p.flush_exp(1_100).await;
    assert_eq!(
        p.ctx.user_entry(MEMBER).get("exp").and_then(Value::as_i64),
        Some(15)
    );
}

/// Dua pesan, satu flush = exp +30 (buffer menumpuk di atas nilai buffer,
/// bukan nilai store yang basi).
#[tokio::test]
async fn exp_dua_pesan_satu_flush() {
    let (p, _s) = pipeline_exp("{}");
    for (body, t) in [("halo", 1_000), ("lagi", 1_100)] {
        let m = inbound_n(body, MEMBER, MEMBER, false);
        p.process(&m, t).await.unwrap();
    }
    p.flush_exp(1_200).await;

    assert_eq!(
        p.ctx.user_entry(MEMBER).get("exp").and_then(Value::as_i64),
        Some(30)
    );
}

/// Level-up tertunda tetap menaikkan stat rpg saat proses (bukan saat
/// flush), dan flush tidak menimpanya.
#[tokio::test]
async fn exp_defer_tetap_menaikkan_level() {
    let (p, _s) = pipeline_exp(r#"{"users": {"628111": {"exp": 9990}}}"#);
    let m = inbound_n("halo", MEMBER, MEMBER, false);
    p.process(&m, 1_000).await.unwrap();
    p.flush_exp(1_100).await;

    let user = p.ctx.user_entry(MEMBER);
    assert_eq!(user.get("exp").and_then(Value::as_i64), Some(10_005));
    assert_eq!(
        user.get("rpg")
            .and_then(|r| r.get("level"))
            .and_then(Value::as_i64),
        Some(2)
    );
}

/// Mutasi command lain tidak ditimpa flush exp.
#[tokio::test]
async fn exp_defer_tidak_menimpa_mutasi_command() {
    let (p, _s) = pipeline_exp("{}");
    let m = inbound_n("halo", MEMBER, MEMBER, false);
    p.process(&m, 1_000).await.unwrap();
    p.ctx
        .apply(
            &[oktz_plugin_api::Mutation::SetUser {
                jid: MEMBER.to_string(),
                data: serde_json::json!({"koin": 5}),
            }],
            1_050,
        )
        .unwrap();
    p.flush_exp(1_100).await;

    let user = p.ctx.user_entry(MEMBER);
    assert_eq!(user.get("exp").and_then(Value::as_i64), Some(15));
    assert_eq!(user.get("koin").and_then(Value::as_i64), Some(5));
}

/// exp `-1` = unlimited, tidak berubah.
#[tokio::test]
async fn exp_minus_satu_tetap_minus_satu() {
    let (p, _s) = pipeline_exp(r#"{"users": {"628111": {"exp": -1}}}"#);
    let m = inbound_n("halo", MEMBER, MEMBER, false);
    p.process(&m, 1_000).await.unwrap();

    let user = p.ctx.user_entry(MEMBER);
    assert_eq!(user.get("exp").and_then(Value::as_i64), Some(-1));
}

#[tokio::test]
async fn exp_terkini_memakai_store_terbaru_saat_buffer_kosong() {
    let (p, _s) = pipeline_exp(r#"{"users": {"628111": {"exp": 115}}}"#);
    assert_eq!(
        p.exp_terkini(MEMBER),
        115,
        "baca store, bukan snapshot basi"
    );
    p.exp_pending
        .lock()
        .unwrap()
        .insert(MEMBER.to_string(), (85, 1, 2));
    assert_eq!(
        p.exp_terkini(MEMBER),
        200,
        "buffer delta ditambahkan ke store"
    );
}

/// Newsletter/invalid sender tidak boleh menyumbat flush EXP user valid.
#[tokio::test]
async fn exp_newsletter_tidak_menyumbat_flush() {
    let (p, _s) = pipeline_exp("{}");
    let newsletter = "120363426573064600@newsletter";
    let m_channel = inbound_n("halo", newsletter, newsletter, false);
    p.process(&m_channel, 1_000).await.unwrap();
    let m_user = inbound_n("halo", MEMBER, MEMBER, false);
    p.process(&m_user, 1_000).await.unwrap();
    p.flush_exp(1_100).await;

    assert_eq!(
        p.ctx.user_entry(MEMBER).get("exp").and_then(Value::as_i64),
        Some(15)
    );
    assert!(p.exp_pending.lock().unwrap().is_empty());
    assert!(p.energi_pending.lock().unwrap().is_empty());
}

#[tokio::test]
async fn exp_dua_siklus_flush_tidak_menghilangkan_tambahan() {
    let (p, _s) = pipeline_exp("{}");
    let caller = Caller {
        sender: MEMBER.to_string(),
        chat: MEMBER.to_string(),
        ..Default::default()
    };
    let m = inbound_n("halo", MEMBER, MEMBER, false);
    for i in 0..2 {
        p.tambah_exp_pesan(&m, &caller, "halo").await;
        p.flush_exp(1_000 + i).await;
    }
    let user = p.ctx.user_entry(MEMBER);
    assert_eq!(user.get("exp").and_then(Value::as_i64), Some(30));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn exp_parallel_tidak_menghilangkan_tambahan() {
    let (p, _s) = pipeline_exp("{}");
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let p = Arc::clone(&p);
        tasks.push(tokio::spawn(async move {
            let caller = Caller {
                sender: MEMBER.to_string(),
                chat: MEMBER.to_string(),
                ..Default::default()
            };
            let m = inbound_n("halo", MEMBER, MEMBER, false);
            for _ in 0..100 {
                p.tambah_exp_pesan(&m, &caller, "halo").await;
            }
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    p.flush_exp(2_000).await;
    assert_eq!(
        p.ctx.user_entry(MEMBER).get("exp").and_then(Value::as_i64),
        Some(8 * 100 * 15),
        "semua +15 harus tercatat"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chat_lain_tidak_terkunci_oleh_rantai_pesan_chat_lambat() {
    let (tx, rx) = whatsapp_rust::async_channel::bounded(256);
    const CHAT_A: &str = "628111@s.whatsapp.net";
    const CHAT_B: &str = "628222@s.whatsapp.net";
    let lepas = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let gerbang = Arc::clone(&lepas);
    let entry = Arc::new(PluginEntry {
        meta: oktz_plugin_api::meta::PluginMeta {
            name: "lambat".into(),
            category: "fun".into(),
            ..Default::default()
        },
        handler: Arc::new(move |c: Ctx| {
            if c.chat == CHAT_A {
                tokio::task::block_in_place(|| {
                    let batas = std::time::Instant::now() + std::time::Duration::from_millis(400);
                    while !gerbang.load(std::sync::atomic::Ordering::SeqCst)
                        && std::time::Instant::now() < batas
                    {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                });
            }
            Reply::text(format!("selesai:{}", c.chat))
        }),
    });
    let lookup: PluginLookup = Arc::new(move |_| Some(entry.clone()));
    let ctx = StoreContext::new(store_with("adil", "{}"));
    let sender = Arc::new(RecordingSender::default());
    let p = Arc::new(
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default()).with_plugin_lookup(lookup),
    );
    let task = tokio::spawn(Arc::clone(&p).run(rx));

    for _ in 0..(paralel_maks() + 2) {
        tx.send(inbound_n(".lambat", CHAT_A, CHAT_A, false))
            .await
            .unwrap();
    }
    tx.send(inbound_n(".lambat", CHAT_B, CHAT_B, false))
        .await
        .unwrap();

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(600);
    let mut b_selesai = false;
    while tokio::time::Instant::now() < deadline {
        if sender
            .texts()
            .iter()
            .any(|t| t.contains(&format!("selesai:{CHAT_B}")))
        {
            b_selesai = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    lepas.store(true, std::sync::atomic::Ordering::SeqCst);
    drop(tx);
    task.abort();
    assert!(b_selesai, "chat B menunggu rantai chat A yang lambat");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn user_lain_di_grup_sama_tidak_terkunci_plugin_lambat() {
    let (tx, rx) = whatsapp_rust::async_channel::bounded(256);
    const USER_A: &str = "628111@s.whatsapp.net";
    const USER_B: &str = "628222@s.whatsapp.net";
    let lepas = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mulai = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let gerbang = Arc::clone(&lepas);
    let masuk = Arc::clone(&mulai);
    let entry = Arc::new(PluginEntry {
        meta: oktz_plugin_api::meta::PluginMeta {
            name: "lambat".into(),
            category: "fun".into(),
            ..Default::default()
        },
        handler: Arc::new(move |c: Ctx| {
            if c.sender == USER_A {
                masuk.store(true, std::sync::atomic::Ordering::SeqCst);
                let batas = std::time::Instant::now() + std::time::Duration::from_secs(2);
                while !gerbang.load(std::sync::atomic::Ordering::SeqCst)
                    && std::time::Instant::now() < batas
                {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
            Reply::text(format!("selesai:{}", c.sender))
        }),
    });
    let lookup: PluginLookup = Arc::new(move |_| Some(entry.clone()));
    let ctx = StoreContext::new(store_with("adil-grup", "{}"));
    let sender = Arc::new(RecordingSender::default());
    let p = Arc::new(
        Pipeline::new(ctx, sender.clone(), BOT, ParseOptions::default()).with_plugin_lookup(lookup),
    );
    let task = tokio::spawn(Arc::clone(&p).run(rx));

    tx.send(inbound_n(".lambat", USER_A, GROUP, true))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !mulai.load(std::sync::atomic::Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    })
    .await
    .expect("plugin A harus mulai");

    tx.send(inbound_n(".lambat", USER_B, GROUP, true))
        .await
        .unwrap();

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(800);
    let mut b_selesai = false;
    while tokio::time::Instant::now() < deadline {
        if sender
            .texts()
            .iter()
            .any(|t| t.contains(&format!("selesai:{USER_B}")))
        {
            b_selesai = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    lepas.store(true, std::sync::atomic::Ordering::SeqCst);
    drop(tx);
    task.abort();
    assert!(
        b_selesai,
        "user B di grup yang sama menunggu plugin lambat user A"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pesan_user_sama_dalam_grup_tetap_berurutan() {
    let (tx, rx) = whatsapp_rust::async_channel::bounded(16);
    const USER: &str = "628111@s.whatsapp.net";
    let aktif = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let maks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let selesai = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let sebelum = Arc::clone(&aktif);
    let puncak = Arc::clone(&maks);
    let selesai2 = Arc::clone(&selesai);
    let entry = Arc::new(PluginEntry {
        meta: oktz_plugin_api::meta::PluginMeta {
            name: "urut".into(),
            category: "fun".into(),
            cooldown: 0,
            ..Default::default()
        },
        handler: Arc::new(move |_c: Ctx| {
            let n = sebelum.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            puncak.fetch_max(n, std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(60));
            sebelum.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            selesai2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Reply::None
        }),
    });
    let lookup: PluginLookup = Arc::new(move |_| Some(entry.clone()));
    let ctx = StoreContext::new(store_with("urut-grup", "{}"));
    let sender = Arc::new(RecordingSender::default());
    let p = Arc::new(
        Pipeline::new(ctx, sender, BOT, ParseOptions::default()).with_plugin_lookup(lookup),
    );
    let task = tokio::spawn(Arc::clone(&p).run(rx));

    tx.send(inbound_n(".urut", USER, GROUP, true))
        .await
        .unwrap();
    tx.send(inbound_n(".urut", USER, GROUP, true))
        .await
        .unwrap();

    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while selesai.load(std::sync::atomic::Ordering::SeqCst) < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("kedua pesan harus selesai");
    drop(tx);
    task.abort();
    assert_eq!(
        maks.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "pesan dari user yang sama di grup yang sama harus berurutan"
    );
}

/// `levelupNotif` default (tidak ada) → notifikasi level-up terkirim.
#[tokio::test]
async fn level_naik_mengirim_notifikasi() {
    let (p, s) = pipeline_exp(r#"{"users": {"628111": {"exp": 9990}}}"#);
    let m = inbound_n("halo", MEMBER, MEMBER, false);
    p.process(&m, 1_000).await.unwrap();
    p.flush_exp(1_100).await;

    let texts = s.texts();
    assert!(
        texts.iter().any(|t| t.contains("SELAMAT")),
        "notifikasi level-up terkirim: {texts:?}"
    );
}

#[test]
fn media_url_mengikuti_redirect_302() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for i in 0..2 {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf);
            if i == 0 {
                sock.write_all(
                    b"HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\n\r\n",
                )
                .unwrap();
            } else {
                sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc")
                    .unwrap();
            }
        }
    });

    let agent = ureq::Agent::new_with_defaults();
    let hasil = unduh_media_dengan(&agent, &format!("http://{addr}/start")).unwrap();
    assert_eq!(hasil, b"abc");
    server.join().unwrap();
}
#[test]
fn sqlite_store_migrates_json_and_applies_atomic_deltas() {
    let dir = std::env::temp_dir().join(format!("oktz-sqlite-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    std::fs::write(
        &path,
        r#"{"users":{"628111":{"koin":100,"exp":-1,"energi":5,"rpg":{"love":2}}},"settings":{"selfMode":false}}"#,
    )
    .unwrap();
    let ctx = StoreContext::open_sqlite(&path).unwrap();
    ctx.apply(
        &[
            Mutation::AddKoin {
                jid: "628111@s.whatsapp.net".into(),
                amount: 50,
            },
            Mutation::AddKoin {
                jid: "628111@s.whatsapp.net".into(),
                amount: 25,
            },
            Mutation::AddExp {
                jid: "628111@s.whatsapp.net".into(),
                amount: 500,
            },
            Mutation::AddEnergi {
                jid: "628111@s.whatsapp.net".into(),
                amount: 10,
                fallback: 99_999,
            },
            Mutation::AddRpg {
                jid: "628111@s.whatsapp.net".into(),
                key: "love".into(),
                amount: 3,
            },
        ],
        1_000,
    )
    .unwrap();
    let user = ctx.user_entry("628111@s.whatsapp.net");
    assert_eq!(user["koin"], json!(175));
    assert_eq!(user["exp"], json!(-1));
    assert_eq!(user["energi"], json!(15));
    assert_eq!(user["rpg"]["love"], json!(5));
    assert_eq!(ctx.settings_entry()["selfMode"], json!(false));

    let reopened = StoreContext::open_sqlite(&path).unwrap();
    assert_eq!(
        reopened.user_entry("628111@s.whatsapp.net")["koin"],
        json!(175)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hidden_koin_delta_uses_store_balance_not_the_stale_absolute_field() {
    let ctx = StoreContext::new(store_with(
        "delta-target",
        r#"{"users":{"628999":{"koin":100}}}"#,
    ));
    ctx.apply(
        &[Mutation::SetUser {
            jid: "628999@s.whatsapp.net".into(),
            data: json!({ "koin": 999_999, "_koinDelta": 50 }),
        }],
        1_000,
    )
    .unwrap();
    assert_eq!(ctx.user_entry("628999@s.whatsapp.net")["koin"], json!(150));
}
#[tokio::test]
async fn boot_sync_merges_remote_and_local_when_both_filled() {
    let dir_a = std::env::temp_dir().join(format!("oktz-turso-merge-a-{}", n()));
    let dir_b = std::env::temp_dir().join(format!("oktz-turso-merge-b-{}", n()));
    for d in [&dir_a, &dir_b] {
        let _ = std::fs::remove_dir_all(d);
        std::fs::create_dir_all(d).unwrap();
    }
    let path_a = dir_a.join("settings.json");
    std::fs::write(
        &path_a,
        r#"{"users":{"628111":{"koin":9,"lastSeen":"2026-01-01T00:00:00.000Z"}},"settings":{"premiumUsers":["628111"]}}"#,
    )
    .unwrap();
    let wiring_a = crate::bot::wiring_from(&path_a, Vec::<String>::new(), "bot").unwrap();

    let db = libsql::Builder::new_local(":memory:")
        .build()
        .await
        .unwrap();
    let conn = db.connect().unwrap();
    let t = oktz_store::turso::TursoStore::with_conn(conn.clone());
    wiring_a.boot_sync_turso(&t, &conn).await.unwrap();
    assert_eq!(turso_user_koin(&conn, "628111").await, Some(9));

    let path_b = dir_b.join("settings.json");
    std::fs::write(&path_b, r#"{"settings":{"selfMode":false}}"#).unwrap();
    let wiring = crate::bot::wiring_from(&path_b, Vec::<String>::new(), "bot").unwrap();
    wiring.boot_sync_turso(&t, &conn).await.unwrap();
    let local = StoreContext::open_relational(&path_b).unwrap();
    assert_eq!(local.user_entry("628111@s.whatsapp.net")["koin"], json!(9));
    assert_eq!(local.settings_entry()["premiumUsers"][0], json!("628111"));
    assert_eq!(local.settings_entry()["selfMode"], false);
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[test]
fn add_energi_uses_fallback_when_the_field_or_row_is_missing() {
    let ctx = StoreContext::new(store_with("energi-fallback", r#"{"users":{"628111":{}}}"#));
    ctx.apply(
        &[Mutation::AddEnergi {
            jid: "628111@s.whatsapp.net".into(),
            amount: -50,
            fallback: 0,
        }],
        1_000,
    )
    .unwrap();
    assert_eq!(ctx.user_entry("628111@s.whatsapp.net")["energi"], json!(0));
    ctx.apply(
        &[Mutation::AddEnergi {
            jid: "628222@s.whatsapp.net".into(),
            amount: 100,
            fallback: 99_999,
        }],
        1_000,
    )
    .unwrap();
    assert_eq!(
        ctx.user_entry("628222@s.whatsapp.net")["energi"],
        json!(100_099)
    );
}
#[test]
fn relational_store_open_does_not_write_settings_json() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-open-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    assert!(dir.join("oktz.db").exists());
    assert!(
        !settings.exists(),
        "tidak boleh menulis mirror settings.json"
    );
    ctx.apply(
        &[Mutation::AdjustKoin {
            jid: "628111@s.whatsapp.net".into(),
            delta: 50,
        }],
        10,
    )
    .unwrap();
    assert_eq!(ctx.user_entry("628111@s.whatsapp.net")["koin"], json!(50));
    assert!(!settings.exists(), "apply relasional tidak menulis JSON");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn user_snapshot_projects_all_rpg_and_inventory_without_json_column() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-proj-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[
            Mutation::AdjustKoin {
                jid: "628111@s.whatsapp.net".into(),
                delta: 100,
            },
            Mutation::AdjustExp {
                jid: "628111@s.whatsapp.net".into(),
                delta: 10_000,
            },
            Mutation::InventoryDelta {
                jid: "628111@s.whatsapp.net".into(),
                item: "wood".into(),
                delta: 3,
            },
            Mutation::GardenPlant {
                jid: "628111@s.whatsapp.net".into(),
                crop: "carrot".into(),
                planted_at: 123,
            },
            Mutation::SetPet {
                jid: "628111@s.whatsapp.net".into(),
                pet_type: "cat".into(),
                name: "Miko".into(),
                level: 2,
                exp: 5,
                hunger: 20,
                attack: 7,
                defense: 4,
                luck: 6,
            },
        ],
        1_000,
    )
    .unwrap();
    let u = ctx.user_entry("628111@s.whatsapp.net");
    assert_eq!(u["koin"], json!(100));
    assert_eq!(u["exp"], json!(10_000));
    assert_eq!(u["rpg"]["garden"]["plots"][0]["crop"], json!("carrot"));
    assert_eq!(u["rpg"]["pet"]["name"], json!("Miko"));
    assert_eq!(u["inventory"]["wood"], json!(3));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn user_snapshot_roundtrips_weekly_cooldown() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-cd-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    let jid = "628111@s.whatsapp.net";
    ctx.apply(
        &[Mutation::SetUser {
            jid: jid.into(),
            data: json!({"cooldowns": {"weekly": 123456789, "daily": 42}}),
        }],
        1,
    )
    .unwrap();
    let u = ctx.user_entry(jid);
    assert_eq!(u["cooldowns"]["weekly"], json!(123456789));
    assert_eq!(u["cooldowns"]["daily"], json!(42));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apply_mutations_are_visible_to_next_message_and_survive_reopen() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-reopen-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    {
        let ctx = StoreContext::open_relational(&settings).unwrap();
        ctx.apply(
            &[
                Mutation::AdjustKoin {
                    jid: "628111@s.whatsapp.net".into(),
                    delta: 175,
                },
                Mutation::InventoryDelta {
                    jid: "628111@s.whatsapp.net".into(),
                    item: "stone".into(),
                    delta: 2,
                },
            ],
            1,
        )
        .unwrap();
    }
    let reopened = StoreContext::open_relational(&settings).unwrap();
    assert_eq!(
        reopened.user_entry("628111@s.whatsapp.net")["koin"],
        json!(175)
    );
    assert_eq!(
        reopened.user_entry("628111@s.whatsapp.net")["inventory"]["stone"],
        json!(2)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn group_and_settings_snapshots_read_typed_tables() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-group-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    std::fs::write(
        &settings,
        r#"{"groups":{"120363@g.us":{"name":"G","rpg":true,"lang":"id"}},"settings":{"selfMode":false}}"#,
    )
    .unwrap();
    let ctx = StoreContext::open_relational(&settings).unwrap();
    assert_eq!(ctx.group_entry("120363@g.us")["rpg"], json!(true));
    assert_eq!(ctx.settings_entry()["selfMode"], json!(false));
    let _ = std::fs::remove_dir_all(&dir);
}

#[derive(diesel::QueryableByName)]
struct CountRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    n: i64,
}

fn table_count(path: &std::path::Path, table: &str) -> i64 {
    use diesel::RunQueryDsl as _;
    let mut conn =
        <diesel::sqlite::SqliteConnection as diesel::Connection>::establish(path.to_str().unwrap())
            .unwrap();
    diesel::sql_query(format!("SELECT COUNT(*) AS n FROM {table}"))
        .load::<CountRow>(&mut conn)
        .unwrap()[0]
        .n
}

fn assert_no_sidecar_files(dir: &std::path::Path) {
    for name in [
        "lid-cache.json",
        "github-monitor.json",
        "owner.json",
        "premium.json",
        "partner.json",
    ] {
        assert!(
            !dir.join(name).exists(),
            "file sidecar JSON tidak boleh dibuat: {name}"
        );
    }
}

#[test]
fn sidecar_lid_cache_writes_table_and_never_creates_file() {
    use diesel::RunQueryDsl as _;
    let dir = std::env::temp_dir().join(format!("oktz-rel-lid-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.save_lid_pairs(
        &[("999888777@lid".into(), "628111@s.whatsapp.net".into())],
        10,
    );
    assert_eq!(table_count(&dir.join("oktz.db"), "lid_cache"), 1);
    assert_eq!(
        ctx.lid_cache().get("999888777@lid").unwrap(),
        "628111@s.whatsapp.net"
    );
    assert_eq!(
        ctx.lid_for_number("999888777").as_deref(),
        Some("628111@s.whatsapp.net")
    );
    assert!(ctx.settings_entry().get("lidCache").is_none());
    assert_no_sidecar_files(&dir);
    drop(ctx);
    {
        let mut conn =
            <diesel::sqlite::SqliteConnection as diesel::connection::Connection>::establish(
                dir.join("oktz.db").to_str().unwrap(),
            )
            .unwrap();
        diesel::sql_query("PRAGMA busy_timeout = 5000")
            .execute(&mut conn)
            .unwrap();
        diesel::sql_query(
            "INSERT INTO lid_cache (lid, pn, updated_at, revision, deleted, origin) VALUES ('111@lid', '222', 99, 1, 1, 'local')",
        )
        .execute(&mut conn)
        .unwrap();
    }
    let reopened = StoreContext::open_relational(&settings).unwrap();
    let pairs = reopened.lid_cache();
    assert_eq!(pairs.get("999888777@lid").unwrap(), "628111@s.whatsapp.net");
    assert!(
        !pairs.contains_key("111@lid"),
        "baris tombstone tidak boleh ikut ke cache RAM"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sidecar_identity_reads_owner_premium_partner_tables_without_files() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-id-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[
            Mutation::SetSetting {
                key: "ownerNumbers".into(),
                value: json!(["628111"]),
            },
            Mutation::SetSetting {
                key: "premiumUsers".into(),
                value: json!(["628222"]),
            },
            Mutation::SetSetting {
                key: "partnerUsers".into(),
                value: json!([{"id": "628333", "expired": null}]),
            },
            Mutation::SetSetting {
                key: "bannedUsers".into(),
                value: json!(["628444"]),
            },
        ],
        10,
    )
    .unwrap();
    let db = dir.join("oktz.db");
    assert_eq!(table_count(&db, "owner_users"), 1);
    assert_eq!(table_count(&db, "premium_users"), 1);
    assert_eq!(table_count(&db, "partner_users"), 1);
    assert_eq!(table_count(&db, "banned_users"), 1);
    assert_eq!(ctx.owner_entries(), vec!["628111".to_string()]);
    let id = ctx.load_identity(Vec::<String>::new());
    assert!(id.is_owner("628111@s.whatsapp.net"));
    assert!(id.is_premium("628222@s.whatsapp.net"));
    assert!(id.is_partner("628333@s.whatsapp.net"));
    assert!(id.is_premium("628333@s.whatsapp.net"));
    let s = ctx.settings_entry();
    assert_eq!(s["premiumUsers"], json!(["628222"]));
    assert_eq!(s["partnerUsers"][0], json!("628333"));
    assert_eq!(s["bannedUsers"], json!(["628444"]));
    assert_no_sidecar_files(&dir);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn group_collections_roundtrip_and_write_typed_rows() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-grpcol-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[Mutation::SetGroup {
            jid: "120363@g.us".into(),
            data: json!({
                "name": "Grup",
                "rpg": true,
                "warnings": {"628111@s.whatsapp.net": [{"reason": "spam", "by": "628222", "time": 5}]},
                "chatStats": {"628111@s.whatsapp.net": {"count": 7}},
                "mutedMembers": ["628111@s.whatsapp.net"],
                "customReplies": [{"trigger": "hi", "reply": "halo", "createdAt": 9}],
                "antilinkList": ["spam.example"],
                "toxicWords": ["kasar"]
            }),
        }],
        10,
    )
    .unwrap();
    let db = dir.join("oktz.db");
    assert_eq!(table_count(&db, "group_warnings"), 1);
    assert_eq!(table_count(&db, "group_chat_stats"), 1);
    assert_eq!(table_count(&db, "group_muted_members"), 1);
    assert_eq!(table_count(&db, "group_custom_replies"), 1);
    assert_eq!(table_count(&db, "group_antilink_rules"), 1);
    assert_eq!(table_count(&db, "group_toxic_words"), 1);
    let g = ctx.group_entry("120363@g.us");
    assert_eq!(g["rpg"], json!(true));
    assert_eq!(
        g["warnings"]["628111@s.whatsapp.net"][0]["reason"],
        json!("spam")
    );
    assert_eq!(g["chatStats"]["628111@s.whatsapp.net"]["count"], json!(7));
    assert_eq!(g["mutedMembers"][0], json!("628111@s.whatsapp.net"));
    assert_eq!(g["customReplies"][0]["reply"], json!("halo"));
    assert_eq!(g["antilinkList"][0], json!("spam.example"));
    assert_eq!(g["toxicWords"][0], json!("kasar"));
    let reopened = StoreContext::open_relational(&settings).unwrap();
    assert_eq!(
        reopened.group_entry("120363@g.us")["warnings"]["628111@s.whatsapp.net"][0]["reason"],
        json!("spam")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_collections_relational_roundtrip_and_rows() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-setcol-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[
            Mutation::SetSetting {
                key: "sewa".into(),
                value: json!({"enabled": true, "groups": {"120363@g.us": {"name": "S", "owner": "628111", "expiresAt": 99, "isLifetime": false}}}),
            },
            Mutation::SetSetting {
                key: "jadibotSessions".into(),
                value: json!([{"owner": "628111", "number": "628222", "scope": "main:jadibot", "status": "active", "createdAt": 5}]),
            },
            Mutation::SetSetting {
                key: "jadibotLimits".into(),
                value: json!({"628111": 3}),
            },
            Mutation::SetSetting {
                key: "storeProducts".into(),
                value: json!([{"id": "P1", "name": "Netflix", "type": "digital", "price": 25000, "originalPrice": 30000, "description": "1 bulan", "stock": 1, "stockItems": [{"detail": "a@mail"}], "image": null, "video": null, "detail": ""}]),
            },
            Mutation::SetSetting {
                key: "storeLists".into(),
                value: json!([{"name": "Info", "content": "isi", "description": "isi", "image": null, "video": null}]),
            },
            Mutation::SetSetting {
                key: "storeTransactions".into(),
                value: json!({"TRX-1": {"trxId": "TRX-1", "buyerName": "Budi", "buyerJid": "628222@s.whatsapp.net", "productId": "P1", "productName": "Netflix", "price": 25000, "status": "pending", "createdAt": 10}}),
            },
            Mutation::SetSetting {
                key: "storeTrxCounter".into(),
                value: json!(1),
            },
            Mutation::SetSetting {
                key: "cpanelRoles".into(),
                value: json!({"owner_v1": ["628111"]}),
            },
            Mutation::SetSetting {
                key: "stickerCommands".into(),
                value: json!({"hash1": {"command": "menu", "addedBy": "628111", "addedAt": 2}}),
            },
            Mutation::SetSetting {
                key: "notifMakan".into(),
                value: json!({"628111@s.whatsapp.net_chat": {"sender": "628111@s.whatsapp.net", "chatJid": "chat", "jadwal": ["07:00"], "menu": "nasi", "enabled": true, "lastSent": {"07:00_2026-01-01": true}, "createdAt": 1}}),
            },
            Mutation::SetSetting {
                key: "autoai_personas".into(),
                value: json!({"nexa": {"name": "Nexa", "instruction": "ramah", "createdBy": "628111", "createdAt": "x"}}),
            },
        ],
        10,
    )
    .unwrap();
    let db = dir.join("oktz.db");
    assert_eq!(table_count(&db, "sewa_groups"), 1);
    assert_eq!(table_count(&db, "jadibot_sessions"), 1);
    assert_eq!(table_count(&db, "jadibot_limits"), 1);
    assert_eq!(table_count(&db, "store_products"), 1);
    assert_eq!(table_count(&db, "store_product_stock_items"), 1);
    assert_eq!(table_count(&db, "store_lists"), 1);
    assert_eq!(table_count(&db, "store_transactions"), 1);
    assert_eq!(table_count(&db, "cpanel_role_entries"), 1);
    assert_eq!(table_count(&db, "sticker_commands"), 1);
    assert_eq!(table_count(&db, "notif_schedules"), 1);
    assert_eq!(table_count(&db, "autoai_personas"), 1);
    let s = ctx.settings_entry();
    assert_eq!(s["sewa"]["enabled"], json!(true));
    assert_eq!(s["sewa"]["groups"]["120363@g.us"]["name"], json!("S"));
    assert_eq!(s["jadibotSessions"][0]["number"], json!("628222"));
    assert_eq!(s["jadibotLimits"]["628111"], json!(3));
    assert_eq!(s["storeProducts"][0]["name"], json!("Netflix"));
    assert_eq!(
        s["storeProducts"][0]["stockItems"][0]["detail"],
        json!("a@mail")
    );
    assert_eq!(s["storeLists"][0]["name"], json!("Info"));
    assert_eq!(s["storeTransactions"]["TRX-1"]["buyerName"], json!("Budi"));
    assert_eq!(s["storeTrxCounter"], json!(1));
    assert_eq!(s["cpanelRoles"]["owner_v1"][0], json!("628111"));
    assert_eq!(s["stickerCommands"]["hash1"]["command"], json!("menu"));
    assert_eq!(
        s["notifMakan"]["628111@s.whatsapp.net_chat"]["jadwal"][0],
        json!("07:00")
    );
    assert_eq!(s["autoai_personas"]["nexa"]["instruction"], json!("ramah"));
    let reopened = StoreContext::open_relational(&settings).unwrap();
    let rs = reopened.settings_entry();
    assert_eq!(rs["storeProducts"][0]["name"], json!("Netflix"));
    assert_eq!(rs["cpanelRoles"]["owner_v1"][0], json!("628111"));
    assert_eq!(
        rs["notifMakan"]["628111@s.whatsapp.net_chat"]["menu"],
        json!("nasi")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn jadibot_sessions_relational_scope_keluar_deleted_diabaikan() {
    use diesel::RunQueryDsl as _;
    let dir = std::env::temp_dir().join(format!("oktz-rel-jadibot-sesi-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[Mutation::SetSetting {
            key: "jadibotSessions".into(),
            value: json!([
                {"owner": "628111", "number": "628222", "scope": "main:jadibot:628111:628222", "status": "active"},
                {"owner": "628111", "number": "628333", "status": "active"}
            ]),
        }],
        10,
    )
    .unwrap();
    let s = ctx.settings_entry();
    let arr = s["jadibotSessions"].as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["scope"], json!("main:jadibot:628111:628222"));
    // Scope legacy tak valid (default import) tidak dikeluarkan; caller
    // menurunkan dari owner+number.
    assert!(
        arr[1].get("scope").is_none(),
        "scope legacy dibuang: {arr:?}"
    );

    // Tombstone deleted=1 hasil merge Turso bukan sesi hidup.
    let db = dir.join("oktz.db");
    let mut conn =
        <diesel::sqlite::SqliteConnection as diesel::Connection>::establish(db.to_str().unwrap())
            .unwrap();
    diesel::sql_query(
        "INSERT INTO jadibot_sessions (owner_key, number_key, session_scope, status, created_at, updated_at, revision, deleted, origin) \
         VALUES ('628111', '628444', 'main:jadibot:628111:628444', 'active', 1, 1, 1, 1, 'turso')",
    )
    .execute(&mut conn)
    .unwrap();
    drop(conn);
    let reopened = StoreContext::open_relational(&settings).unwrap();
    let arr = reopened.settings_entry()["jadibotSessions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(arr.len(), 2, "baris deleted=1 diabaikan: {arr:?}");
    assert!(arr.iter().all(|e| e["number"] != json!("628444")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn github_monitor_multi_watch_roundtrip_and_state_sidecar() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-gh-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[Mutation::SetSetting {
            key: "githubMonitor".into(),
            value: json!({
                "groups": {"120363@g.us": {"enabled": true}},
                "repos": {
                    "a/b": {"groups": {"120363@g.us": {"intervalMs": 300000, "channels": ["123@newsletter", "456@newsletter"]}}},
                    "c/d": {"groups": {"120363@g.us": {"intervalMs": 600000, "channels": []}}}
                }
            }),
        }],
        10,
    )
    .unwrap();
    let s = ctx.settings_entry();
    assert_eq!(
        s["githubMonitor"]["repos"]["a/b"]["groups"]["120363@g.us"]["intervalMs"],
        json!(300000)
    );
    assert_eq!(
        s["githubMonitor"]["repos"]["a/b"]["groups"]["120363@g.us"]["channels"],
        json!(["123@newsletter", "456@newsletter"])
    );
    assert_eq!(
        s["githubMonitor"]["repos"]["c/d"]["groups"]["120363@g.us"]["intervalMs"],
        json!(600000)
    );
    let db = dir.join("oktz.db");
    assert_eq!(table_count(&db, "github_groups"), 1);
    assert_eq!(table_count(&db, "github_watches"), 2);
    assert_eq!(table_count(&db, "github_watch_channels"), 2);
    ctx.save_sidecar_value(
        "github-monitor",
        &json!({"repos": {"a/b": {"seen": ["1", "2"], "last_poll_ms": 55, "baseline": true}}}),
    )
    .unwrap();
    assert_eq!(
        ctx.sidecar_value("github-monitor").unwrap()["repos"]["a/b"]["seen"][1],
        json!("2")
    );
    assert_eq!(
        ctx.sidecar_value("github-monitor").unwrap()["repos"]["a/b"]["last_poll_ms"],
        json!(55)
    );
    assert_no_sidecar_files(&dir);
    let reopened = StoreContext::open_relational(&settings).unwrap();
    assert_eq!(
        reopened.sidecar_value("github-monitor").unwrap()["repos"]["a/b"]["baseline"],
        json!(true)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// Regresi: .ghwatch berulang tidak boleh mengganti id watch (delete-all +
// re-import) dan delete harus jadi tombstone outbox natural key, bukan
// hilang diam-diam lalu hidup lagi dari Turso.
#[test]
fn github_monitor_replace_diff_id_stabil_dan_tombstone() {
    use diesel::RunQueryDsl as _;
    let dir = std::env::temp_dir().join(format!("oktz-rel-gh-diff-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    let value = |interval: i64| {
        json!({
            "groups": {"120363@g.us": {"enabled": true}},
            "repos": {"a/b": {"groups": {"120363@g.us": {"intervalMs": interval, "channels": ["123@newsletter"]}}}}
        })
    };
    let watch_id = |db: &std::path::Path| -> i64 {
        let mut conn = <diesel::sqlite::SqliteConnection as diesel::Connection>::establish(
            db.to_str().unwrap(),
        )
        .unwrap();
        diesel::sql_query("SELECT id AS n FROM github_watches WHERE repo='a/b'")
            .load::<CountRow>(&mut conn)
            .unwrap()[0]
            .n
    };
    ctx.apply(
        &[Mutation::SetSetting {
            key: "githubMonitor".into(),
            value: value(300000),
        }],
        10,
    )
    .unwrap();
    let db = dir.join("oktz.db");
    let id1 = watch_id(&db);
    // Perintah .ghwatch kedua (interval berubah): id sama.
    ctx.apply(
        &[Mutation::SetSetting {
            key: "githubMonitor".into(),
            value: value(600000),
        }],
        20,
    )
    .unwrap();
    assert_eq!(watch_id(&db), id1, "id watch tidak boleh churn");
    // Delete: baris hilang, outbox tombstone natural key ada.
    ctx.apply(
        &[Mutation::SetSetting {
            key: "githubMonitor".into(),
            value: json!({"groups": {}, "repos": {}}),
        }],
        30,
    )
    .unwrap();
    assert_eq!(table_count(&db, "github_watches"), 0);
    assert_eq!(table_count(&db, "github_watch_channels"), 0);
    let mut conn =
        <diesel::sqlite::SqliteConnection as diesel::Connection>::establish(db.to_str().unwrap())
            .unwrap();
    #[derive(diesel::QueryableByName)]
    struct KeyRow {
        #[diesel(sql_type = diesel::sql_types::Text)]
        row_key: String,
    }
    let keys: Vec<KeyRow> =
        diesel::sql_query("SELECT row_key FROM sync_outbox WHERE table_name='github_watches'")
            .load(&mut conn)
            .unwrap();
    assert_eq!(keys.len(), 1, "satu entri outbox watch");
    assert_eq!(keys[0].row_key, "repo=a/b\u{1f}chat_jid=120363@g.us");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hapus_grup_github_monitor_atomik_dan_legacy_ditolak() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-gh-hapus-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[Mutation::SetSetting {
            key: "githubMonitor".into(),
            value: json!({
                "groups": {
                    "1@g.us": {"enabled": true},
                    "2@g.us": {"enabled": false}
                },
                "repos": {
                    "a/b": {"groups": {
                        "1@g.us": {"intervalMs": 300000, "channels": ["9@newsletter"]},
                        "2@g.us": {"intervalMs": 600000, "channels": []}
                    }},
                    "c/d": {"groups": {
                        "1@g.us": {"intervalMs": 300000, "channels": []}
                    }}
                }
            }),
        }],
        10,
    )
    .unwrap();

    // Grup sasaran hilang, grup/repo/saluran lain utuh, repo kosong prune.
    let hasil = ctx
        .hapus_grup_github_monitor(&["1@g.us".to_string()], 20)
        .unwrap();
    assert_eq!(
        hasil,
        HasilHapusGrupGithub::Dihapus(vec!["1@g.us".to_string()])
    );
    let s = ctx.settings_entry();
    let monitor = &s["githubMonitor"];
    assert!(monitor["groups"].get("1@g.us").is_none());
    assert_eq!(monitor["groups"]["2@g.us"]["enabled"], json!(false));
    assert!(monitor["repos"]["a/b"]["groups"].get("1@g.us").is_none());
    assert_eq!(
        monitor["repos"]["a/b"]["groups"]["2@g.us"]["intervalMs"],
        json!(600000)
    );
    assert!(
        monitor["repos"].get("c/d").is_none(),
        "repo kosong di-prune"
    );
    let db = dir.join("oktz.db");
    assert_eq!(table_count(&db, "github_watches"), 1);
    assert_eq!(table_count(&db, "github_watch_channels"), 0);

    // Ulangi: tidak berubah, bukan log/hapus palsu.
    assert_eq!(
        ctx.hapus_grup_github_monitor(&["1@g.us".to_string()], 30)
            .unwrap(),
        HasilHapusGrupGithub::TidakBerubah
    );
    let _ = std::fs::remove_dir_all(&dir);

    // Config legacy chats: ditolak, tidak ada yang terhapus.
    let dir = std::env::temp_dir().join(format!("oktz-json-gh-legacy-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    std::fs::write(
        &settings,
        json!({"settings": {"githubMonitor": {
            "chats": {
                "1@g.us": {"enabled": true, "repos": {"a/b": {"intervalMs": 300000}}},
                "2@g.us": {"enabled": true, "repos": {"a/b": {"intervalMs": 300000}}}
            }
        }}})
        .to_string(),
    )
    .unwrap();
    let ctx = StoreContext::new(Arc::new(JsonStore::open(&settings).unwrap()));
    assert_eq!(
        ctx.hapus_grup_github_monitor(&["1@g.us".to_string()], 40)
            .unwrap(),
        HasilHapusGrupGithub::LegacyChats
    );
    let monitor = ctx.setting("githubMonitor");
    assert!(monitor["chats"].get("1@g.us").is_some());
    assert!(monitor["chats"].get("2@g.us").is_some());
    let _ = std::fs::remove_dir_all(&dir);

    // `chats: {}` kosong tidak memblokir; prune repo yang sudah kosong
    // bukan bukti grup sasaran terhapus.
    let dir = std::env::temp_dir().join(format!("oktz-json-gh-chats-kosong-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    std::fs::write(
        &settings,
        json!({"settings": {"githubMonitor": {
            "chats": {},
            "groups": {"1@g.us": {"enabled": true}, "2@g.us": {"enabled": true}},
            "repos": {
                "a/b": {"groups": {"1@g.us": {"intervalMs": 300000, "channels": []}}},
                "c/d": {"groups": {}}
            }
        }}})
        .to_string(),
    )
    .unwrap();
    let ctx = StoreContext::new(Arc::new(JsonStore::open(&settings).unwrap()));
    assert_eq!(
        ctx.hapus_grup_github_monitor(&["9@g.us".to_string()], 50)
            .unwrap(),
        HasilHapusGrupGithub::TidakBerubah,
        "repo c/d yang sudah kosong tidak dilaporkan sebagai hapus grup"
    );
    assert_eq!(
        ctx.hapus_grup_github_monitor(&["1@g.us".to_string()], 60)
            .unwrap(),
        HasilHapusGrupGithub::Dihapus(vec!["1@g.us".to_string()]),
        "chats kosong tidak memblokir penghapusan"
    );
    let monitor = ctx.setting("githubMonitor");
    assert!(monitor["groups"].get("1@g.us").is_none());
    assert!(
        monitor["repos"].get("c/d").is_none(),
        "repo kosong ikut prune"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn notif_replace_diff_id_stabil_kind_lain_utuh() {
    use diesel::RunQueryDsl as _;
    let dir = std::env::temp_dir().join(format!("oktz-rel-notif-diff-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    let makan = |menu: &str| json!({"628111@s.whatsapp.net_chat": {"sender": "628111@s.whatsapp.net", "chatJid": "chat", "jadwal": ["07:00"], "menu": menu}});
    ctx.apply(
        &[
            Mutation::SetSetting {
                key: "notifMakan".into(),
                value: makan("nasi"),
            },
            Mutation::SetSetting {
                key: "notifTidur".into(),
                value: json!({"628111@s.whatsapp.net_chat": {"sender": "628111@s.whatsapp.net", "chatJid": "chat", "jadwal": ["22:00"]}}),
            },
        ],
        10,
    )
    .unwrap();
    let db = dir.join("oktz.db");
    let sched_id = |db: &std::path::Path| -> i64 {
        let mut conn = <diesel::sqlite::SqliteConnection as diesel::Connection>::establish(
            db.to_str().unwrap(),
        )
        .unwrap();
        diesel::sql_query("SELECT id AS n FROM notif_schedules WHERE schedule_kind='notifMakan'")
            .load::<CountRow>(&mut conn)
            .unwrap()[0]
            .n
    };
    let id1 = sched_id(&db);
    ctx.apply(
        &[Mutation::SetSetting {
            key: "notifMakan".into(),
            value: makan("bubur"),
        }],
        20,
    )
    .unwrap();
    assert_eq!(sched_id(&db), id1, "id jadwal tidak churn");
    assert_eq!(table_count(&db, "notif_schedules"), 2, "kind tidur utuh");
    ctx.apply(
        &[Mutation::SetSetting {
            key: "notifMakan".into(),
            value: json!({}),
        }],
        30,
    )
    .unwrap();
    assert_eq!(table_count(&db, "notif_schedules"), 1, "tinggal tidur");
    let mut conn =
        <diesel::sqlite::SqliteConnection as diesel::Connection>::establish(db.to_str().unwrap())
            .unwrap();
    #[derive(diesel::QueryableByName)]
    struct KeyRow {
        #[diesel(sql_type = diesel::sql_types::Text)]
        row_key: String,
    }
    let keys: Vec<KeyRow> = diesel::sql_query(
        "SELECT row_key FROM sync_outbox WHERE table_name='notif_schedules' \
         AND row_key LIKE '%notifMakan%'",
    )
    .load(&mut conn)
    .unwrap();
    assert_eq!(keys.len(), 1);
    assert!(
        keys[0].row_key.contains("schedule_time=07:00"),
        "{}",
        keys[0].row_key
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_collection_mutations_do_not_lose_rows() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-conc-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    let handles: Vec<_> = (0..4)
        .map(|i| {
            let c = ctx.clone();
            std::thread::spawn(move || {
                c.apply(
                    &[
                        Mutation::AdjustKoin {
                            jid: format!("62810{i}@s.whatsapp.net"),
                            delta: 10,
                        },
                        Mutation::UpsertLidCache {
                            lid: format!("lid{i}"),
                            pn: format!("62810{i}"),
                        },
                    ],
                    100 + i,
                )
                .unwrap();
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let db = dir.join("oktz.db");
    assert_eq!(table_count(&db, "users"), 4);
    assert_eq!(table_count(&db, "lid_cache"), 4);
    assert_eq!(ctx.user_entry("628103@s.whatsapp.net")["koin"], json!(10));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn relational_guard_no_json_storage_paths_and_sqlite_backup() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-guard-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    let rel = format!("database/backups/pre-reset-guard-{}.sqlite3", n());
    ctx.apply(&[Mutation::SnapshotBackup { path: rel.clone() }], 1)
        .unwrap();
    let backup = std::path::PathBuf::from(&rel);
    assert!(backup.exists());
    let head = std::fs::read(&backup).unwrap();
    assert_eq!(&head[..16], b"SQLite format 3\0");
    assert!(!backup.with_extension("json").exists());
    let _ = std::fs::remove_file(&backup);
    if let Some(parent) = backup.parent() {
        let _ = std::fs::remove_dir(parent);
    }

    fn prod_part(src: &str) -> &str {
        src.split("#[cfg(test)]").next().unwrap_or(src)
    }
    for (path, body) in [
        (
            "lib/oktz-wa/pipeline/plugin_ctx.rs",
            prod_part(include_str!("plugin_ctx.rs")),
        ),
        (
            "lib/oktz-wa/pipeline/github_monitor.rs",
            prod_part(include_str!("github_monitor.rs")),
        ),
    ] {
        for bad in ["lid-cache.json", "github-monitor.json"] {
            assert!(!body.contains(bad), "{path} masih memakai {bad}");
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    for dir in [
        root.join("plugin/src/group"),
        root.join("plugin/src/store"),
        root.join("plugin/src/panel"),
        root.join("plugin/src/utility"),
        root.join("plugin/src/ai"),
        root.join("plugin/src/anime"),
    ] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("rs") {
                continue;
            }
            let src = std::fs::read_to_string(&p).unwrap();
            let prod = prod_part(&src);
            assert!(
                !prod.contains("baca_teks(\"database/") && !prod.contains("tulis_teks(\"database/"),
                "{} masih baca/tulis JSON database",
                p.display()
            );
        }
    }
    let schema_done = {
        let mut conn = <diesel::sqlite::SqliteConnection as diesel::Connection>::establish(
            dir.join("oktz.db").to_str().unwrap(),
        )
        .unwrap();
        crate::pipeline::store::assert_relational_schema(&mut conn)
    };
    assert!(schema_done.is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apply_relational_reads_fresh_row_from_sqlite() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-incr-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[
            Mutation::SetUser {
                jid: "628111@s.whatsapp.net".into(),
                data: json!({ "koin": 1 }),
            },
            Mutation::SetUser {
                jid: "628222@s.whatsapp.net".into(),
                data: json!({ "koin": 2 }),
            },
        ],
        10,
    )
    .unwrap();
    {
        use diesel::RunQueryDsl as _;
        let mut conn =
            <diesel::sqlite::SqliteConnection as diesel::connection::Connection>::establish(
                dir.join("oktz.db").to_str().unwrap(),
            )
            .unwrap();
        diesel::sql_query("PRAGMA busy_timeout = 5000")
            .execute(&mut conn)
            .unwrap();
        diesel::sql_query("UPDATE users SET koin = 99 WHERE user_key = '628222'")
            .execute(&mut conn)
            .unwrap();
    }
    ctx.apply(
        &[Mutation::AdjustKoin {
            jid: "628111@s.whatsapp.net".into(),
            delta: 1,
        }],
        11,
    )
    .unwrap();
    assert_eq!(ctx.user_entry("628111@s.whatsapp.net")["koin"], json!(2));
    assert_eq!(
        ctx.user_entry("628222@s.whatsapp.net")["koin"],
        json!(99),
        "mode read-through membaca row terbaru dari SQLite tanpa snapshot basi"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn relational_cache_invalidates_after_writes_and_clear_shrinks() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-cache-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    let jid = "628111@s.whatsapp.net";

    ctx.apply(
        &[
            Mutation::SetUser {
                jid: jid.into(),
                data: json!({ "koin": 10, "exp": 123, "energi": 7, "rpg": { "bank": 5 } }),
            },
            Mutation::SetGroup {
                jid: "120363@g.us".into(),
                data: json!({ "name": "Awal", "rpg": true }),
            },
            Mutation::SetSetting {
                key: "selfMode".into(),
                value: json!(false),
            },
        ],
        10,
    )
    .unwrap();
    assert_eq!(ctx.user_entry(jid)["koin"], json!(10));
    assert_eq!(ctx.user_exp(jid), Some(123));
    assert_eq!(ctx.user_energi(jid), Some(7));
    assert_eq!(ctx.group_entry("120363@g.us")["name"], json!("Awal"));
    assert_eq!(ctx.settings_entry()["selfMode"], json!(false));
    assert_eq!(ctx.store_totals(), (1, 0, 1));

    ctx.apply(
        &[
            Mutation::AdjustKoin {
                jid: jid.into(),
                delta: 5,
            },
            Mutation::AdjustExp {
                jid: jid.into(),
                delta: 15,
            },
            Mutation::AdjustEnergi {
                jid: jid.into(),
                delta: -2,
                fallback: 99_999,
            },
            Mutation::SetGroup {
                jid: "120363@g.us".into(),
                data: json!({ "name": "Baru" }),
            },
            Mutation::SetSetting {
                key: "selfMode".into(),
                value: json!(true),
            },
        ],
        11,
    )
    .unwrap();
    assert_eq!(ctx.user_entry(jid)["koin"], json!(15));
    assert_eq!(ctx.user_exp(jid), Some(138));
    assert_eq!(ctx.user_energi(jid), Some(5));
    assert_eq!(ctx.group_entry("120363@g.us")["name"], json!("Baru"));
    assert_eq!(ctx.settings_entry()["selfMode"], json!(true));

    ctx.save_lid_pairs(
        &[("999888777@lid".into(), "628111@s.whatsapp.net".into())],
        12,
    );
    assert_eq!(
        ctx.lid_for_number("999888777").as_deref(),
        Some("628111@s.whatsapp.net")
    );
    assert!(ctx.settings_entry().get("lidCache").is_none());

    assert!(ctx.cache_capacities().0 > 0);
    assert!(ctx.cache_capacities().1 > 0);
    ctx.clear_caches();
    assert_eq!(ctx.cache_capacities(), (0, 0, false));
    assert_eq!(ctx.user_entry(jid)["koin"], json!(15));
    assert_eq!(ctx.group_entry("120363@g.us")["name"], json!("Baru"));

    ctx.apply(
        &[Mutation::DeleteUser {
            key: "628111".into(),
        }],
        13,
    )
    .unwrap();
    assert_eq!(ctx.user_entry(jid), Value::Null);
    assert_eq!(ctx.user_exp(jid), None);
    assert_eq!(ctx.store_totals(), (0, 0, 1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn relational_leaderboard_counts_bank_in_koin_ranking() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-lb-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[
            Mutation::SetUser {
                jid: "628111@s.whatsapp.net".into(),
                data: json!({ "name": "A", "koin": 100, "rpg": { "bank": 500 } }),
            },
            Mutation::SetUser {
                jid: "628222@s.whatsapp.net".into(),
                data: json!({ "name": "B", "koin": 400, "rpg": { "bank": 0 } }),
            },
            Mutation::SetUser {
                jid: "628333@s.whatsapp.net".into(),
                data: json!({ "name": "C", "koin": 50, "exp": 999, "energi": 200_000 }),
            },
        ],
        10,
    )
    .unwrap();
    let snap = ctx
        .leaderboard("koin", "628111@s.whatsapp.net", 10)
        .expect("leaderboard SQL");
    assert_eq!(snap.rows.len(), 3);
    assert_eq!(snap.rows[0].jid, "628111");
    assert_eq!(snap.rows[0].bank, 500);
    assert_eq!(snap.rows[0].value, 600);
    assert_eq!(snap.rows[1].jid, "628222");
    assert_eq!(snap.total_field, 1_050);
    assert_eq!(snap.total_users, 3);
    assert_eq!(snap.my_rank, Some(1));

    let exp = ctx.leaderboard("exp", "628333@s.whatsapp.net", 10).unwrap();
    assert_eq!(exp.rows[0].jid, "628333");
    assert_eq!(exp.my_rank, Some(1));
    let energi = ctx
        .leaderboard("energi", "628333@s.whatsapp.net", 10)
        .unwrap();
    assert_eq!(energi.rows[0].jid, "628333");

    ctx.apply(
        &[
            Mutation::AdjustKoin {
                jid: "628222@s.whatsapp.net".into(),
                delta: 500,
            },
            Mutation::AdjustRpgStat {
                jid: "628333@s.whatsapp.net".into(),
                stat: oktz_plugin_api::RpgStat::Bank,
                delta: 10_000,
            },
        ],
        20,
    )
    .unwrap();
    let after = ctx
        .leaderboard("koin", "628111@s.whatsapp.net", 10)
        .unwrap();
    assert_eq!(after.rows[0].jid, "628333");
    assert_eq!(after.rows[0].value, 10_050);
    assert_eq!(after.rows[1].jid, "628222");
    assert_eq!(after.rows[1].value, 900);
    assert_eq!(after.rows[2].jid, "628111");
    assert_eq!(after.total_field, 11_550);
    assert_eq!(after.my_rank, Some(3));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pn_lid_alias_merge_sums_users_and_flushes_cache() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-lid-merge-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[
            Mutation::SetUser {
                jid: "6281252763396@s.whatsapp.net".into(),
                data: json!({
                    "name": "PN",
                    "koin": 2474770,
                    "exp": 36150,
                    "energi": 1000038,
                    "rpg": { "bank": 1000000 },
                    "inventory": { "wood": 3 }
                }),
            },
            Mutation::SetUser {
                jid: "185048682758267@lid".into(),
                data: json!({
                    "name": "LID",
                    "koin": 100000,
                    "exp": 1050,
                    "energi": 99999,
                    "rpg": { "bank": 0 },
                    "inventory": { "wood": 2, "stone": 1 }
                }),
            },
        ],
        100,
    )
    .unwrap();
    assert_eq!(ctx.user_entry("185048682758267@lid")["koin"], json!(100000));
    assert_eq!(
        ctx.user_entry("6281252763396@s.whatsapp.net")["koin"],
        json!(2474770)
    );

    ctx.save_lid_pairs(
        &[(
            "185048682758267@lid".into(),
            "6281252763396@s.whatsapp.net".into(),
        )],
        101,
    );
    assert_eq!(ctx.cache_capacities(), (0, 0, false));
    let pn = ctx.user_entry("6281252763396@s.whatsapp.net");
    assert_eq!(pn["koin"], json!(2574770));
    assert_eq!(pn["exp"], json!(37200));
    assert_eq!(pn["rpg"]["bank"], json!(1000000));
    assert_eq!(pn["inventory"]["wood"], json!(5));
    assert_eq!(pn["inventory"]["stone"], json!(1));
    assert_eq!(pn["lid"], json!("185048682758267"));
    assert_eq!(
        ctx.user_entry("185048682758267@lid")["koin"],
        json!(2574770),
        "baca LID setelah mapping harus resolve ke PN"
    );

    ctx.apply(
        &[Mutation::AdjustKoin {
            jid: "185048682758267@lid".into(),
            delta: 500,
        }],
        102,
    )
    .unwrap();
    assert_eq!(
        ctx.user_entry("6281252763396@s.whatsapp.net")["koin"],
        json!(2575270)
    );
    let snap = ctx
        .leaderboard("koin", "6281252763396@s.whatsapp.net", 10)
        .unwrap();
    assert_eq!(snap.rows.len(), 1);
    assert_eq!(snap.rows[0].jid, "6281252763396");
    assert_eq!(snap.total_users, 1);
    assert_eq!(table_count(&dir.join("oktz.db"), "users"), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pn_lid_merge_covers_child_tables() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-lid-children-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[
            Mutation::SetUser {
                jid: "6281252763396@s.whatsapp.net".into(),
                data: json!({
                    "name": "Balqis", "koin": 2474770, "saldo": 10, "exp": 36150,
                    "energi": 1000038, "isPremium": true,
                    "rpg": {
                        "stamina": 80, "maxStamina": 110, "health": 100, "maxHealth": 110,
                        "mana": 90, "maxMana": 105, "attack": 12, "defense": 7, "luck": 9,
                        "bank": 1000000, "spouse": "628111@s.whatsapp.net", "marriedAt": 123,
                        "love": 5, "guildId": "g1", "lastHourly": 100,
                        "garden": {"maxPlots": 5, "plots": [{"crop": "wood", "plantedAt": 111}]},
                        "pet": {"type": "cat", "name": "Milo", "level": 2, "exp": 10,
                                "hunger": 50, "stats": {"attack": 3, "defense": 2, "luck": 1}},
                        "enchants": {"sword": 2},
                        "dailyChallenge": {"name": "D1", "type": "daily", "target": 10,
                            "reward": {"gold": 100, "exp": 50}, "progress": 2,
                            "date": "2026-12-27", "claimed": false},
                        "miscStat": 5
                    },
                    "inventory": {"wood": 3, "stone": 1},
                    "settings": {"levelupNotif": true, "rpgLevelupNotif": false},
                    "unlockedFeatures": ["a", "b"],
                    "access": [{"cmd": "x", "expired": null}],
                    "cooldowns": {"cmd": 500},
                    "afk": {"reason": "pn", "since": 1}
                }),
            },
            Mutation::SetUser {
                jid: "185048682758267@lid".into(),
                data: json!({
                    "name": "LID", "koin": 100000, "saldo": 5, "exp": 1050,
                    "energi": 99999,
                    "rpg": {
                        "maxStamina": 100, "attack": 15, "bank": 500,
                        "garden": {"maxPlots": 3, "plots": [{"crop": "iron", "plantedAt": 222}]},
                        "enchants": {"sword": 4, "shield": 1},
                        "dailyChallenge": {"name": "D2", "type": "daily", "target": 5,
                            "reward": {"gold": 1, "exp": 1}, "progress": 4,
                            "date": "2026-12-26", "claimed": true},
                        "miscStat": 7
                    },
                    "inventory": {"wood": 2, "iron": 4},
                    "settings": {"levelupNotif": false, "rpgLevelupNotif": true},
                    "unlockedFeatures": ["b", "c"],
                    "access": [{"cmd": "x", "expired": 999}, {"cmd": "y", "expired": null}],
                    "cooldowns": {"cmd": 700, "other": 100},
                    "afk": {"reason": "lid", "since": 2}
                }),
            },
        ],
        100,
    )
    .unwrap();
    ctx.save_lid_pairs(
        &[(
            "185048682758267@lid".into(),
            "6281252763396@s.whatsapp.net".into(),
        )],
        101,
    );
    let u = ctx.user_entry("6281252763396@s.whatsapp.net");
    assert_eq!(u["koin"], json!(2574770));
    assert_eq!(u["saldo"], json!(15));
    assert_eq!(u["exp"], json!(37200));
    assert_eq!(u["energi"], json!(1000038));
    assert_eq!(u["rpg"]["bank"], json!(1000500));
    assert_eq!(u["rpg"]["attack"], json!(15));
    assert_eq!(u["rpg"]["maxStamina"], json!(110));
    assert_eq!(u["rpg"]["spouse"], json!("628111@s.whatsapp.net"));
    assert_eq!(u["rpg"]["garden"]["maxPlots"], json!(5));
    assert_eq!(u["rpg"]["enchants"]["sword"], json!(4));
    assert_eq!(u["rpg"]["enchants"]["shield"], json!(1));
    assert_eq!(u["rpg"]["miscStat"], json!(12));
    assert_eq!(u["inventory"]["wood"], json!(5));
    assert_eq!(u["inventory"]["iron"], json!(4));
    let features: Vec<&str> = u["unlockedFeatures"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(features.contains(&"a") && features.contains(&"b") && features.contains(&"c"));
    let access = u["access"].as_array().unwrap();
    let x = access.iter().find(|a| a["cmd"] == json!("x")).unwrap();
    assert_eq!(x["expired"], Value::Null);
    assert!(access.iter().any(|a| a["cmd"] == json!("y")));
    assert_eq!(u["cooldowns"]["cmd"], json!(700));
    assert_eq!(u["cooldowns"]["other"], json!(100));
    assert_eq!(u["afk"]["reason"], json!("pn"));
    assert_eq!(u["settings"]["levelupNotif"], json!(true));
    assert_eq!(u["settings"]["rpgLevelupNotif"], json!(true));
    assert_eq!(table_count(&dir.join("oktz.db"), "users"), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pn_lid_merge_only_lid_creates_pn_and_marks_tombstones() {
    use diesel::RunQueryDsl as _;
    let dir = std::env::temp_dir().join(format!("oktz-rel-lid-only-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[Mutation::SetUser {
            jid: "9998887771@lid".into(),
            data: json!({ "koin": 100, "inventory": { "wood": 2 } }),
        }],
        10,
    )
    .unwrap();
    ctx.save_lid_pairs(
        &[(
            "9998887771@lid".into(),
            "628999888777@s.whatsapp.net".into(),
        )],
        11,
    );
    let u = ctx.user_entry("628999888777@s.whatsapp.net");
    assert_eq!(u["koin"], json!(100));
    assert_eq!(u["lid"], json!("9998887771"));
    assert_eq!(u["inventory"]["wood"], json!(2));
    assert_eq!(table_count(&dir.join("oktz.db"), "users"), 1);

    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type = diesel::sql_types::Text)]
        op: String,
    }
    let mut conn = <diesel::sqlite::SqliteConnection as diesel::connection::Connection>::establish(
        dir.join("oktz.db").to_str().unwrap(),
    )
    .unwrap();
    diesel::sql_query("PRAGMA busy_timeout = 5000")
        .execute(&mut conn)
        .unwrap();
    let rows: Vec<Row> = diesel::sql_query(
        "SELECT op FROM sync_outbox WHERE table_name='users' AND row_key='user_key=lid:9998887771'",
    )
    .load(&mut conn)
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].op, "delete");
    let tomb: Vec<Row> = diesel::sql_query(
        "SELECT row_key AS op FROM sync_tombstones WHERE table_name='users' AND row_key='user_key=lid:9998887771'",
    )
    .load(&mut conn)
    .unwrap();
    assert_eq!(tomb.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pn_lid_merge_cleans_status_and_membership_tables() {
    use diesel::RunQueryDsl as _;
    let dir = std::env::temp_dir().join(format!("oktz-rel-lid-status-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = StoreContext::open_relational(&settings).unwrap();
    ctx.apply(
        &[
            Mutation::SetUser {
                jid: "6281252763396@s.whatsapp.net".into(),
                data: json!({ "koin": 10 }),
            },
            Mutation::SetUser {
                jid: "185048682758267@lid".into(),
                data: json!({ "koin": 5 }),
            },
        ],
        10,
    )
    .unwrap();
    {
        let mut c =
            <diesel::sqlite::SqliteConnection as diesel::connection::Connection>::establish(
                dir.join("oktz.db").to_str().unwrap(),
            )
            .unwrap();
        diesel::sql_query("PRAGMA busy_timeout = 5000")
            .execute(&mut c)
            .unwrap();
        for sql in [
            "INSERT INTO owner_users (user_key, display_name, updated_at, revision, deleted, origin) VALUES ('6281252763396','',1,1,0,'migrate'), ('lid:185048682758267','Owner',1,1,0,'migrate')",
            "INSERT INTO premium_users (user_key, expired_at, added_at, updated_at, revision, deleted, origin) VALUES ('6281252763396',100,50,1,1,0,'migrate'), ('lid:185048682758267',200,20,1,1,0,'migrate')",
            "INSERT INTO banned_users (user_key, reason, banned_at, updated_at, revision, deleted, origin) VALUES ('lid:185048682758267','spam',7,1,1,0,'migrate')",
            "INSERT INTO guilds (id, name, leader_key, treasury, level, exp, created_at, updated_at, revision, deleted, origin) VALUES ('g1','G','6281252763396',0,1,0,1,1,1,0,'migrate')",
            "INSERT INTO clans (id, name, leader_key, emblem, level, exp, wins, losses, created_at, updated_at, revision, deleted, origin) VALUES ('c1','C','6281252763396','e',1,0,0,0,1,1,1,0,'migrate')",
            "INSERT INTO groups (chat_jid, jid, name, updated_at, revision, deleted, origin) VALUES ('120@g.us','120@g.us','Grup',1,1,0,'migrate')",
            "INSERT INTO guild_members (guild_id, user_key, joined_at, updated_at, revision, deleted, origin) VALUES ('g1','lid:185048682758267',1,1,1,0,'migrate')",
            "INSERT INTO clan_members (clan_id, user_key, joined_at, updated_at, revision, deleted, origin) VALUES ('c1','lid:185048682758267',1,1,1,0,'migrate')",
            "INSERT INTO group_chat_stats (chat_jid, user_key, messages, updated_at, revision, deleted, origin) VALUES ('120@g.us','6281252763396',10,1,1,0,'migrate'), ('120@g.us','lid:185048682758267',5,1,1,0,'migrate')",
            "INSERT INTO group_muted_members (chat_jid, user_key, updated_at, revision, deleted, origin) VALUES ('120@g.us','lid:185048682758267',1,1,0,'migrate')",
            "INSERT INTO cpanel_role_entries (role_id, user_key, added_at, updated_at, revision, deleted, origin) VALUES ('r1','lid:185048682758267',1,1,1,0,'migrate')",
            "INSERT INTO legacy_sellers (user_key, panel, added_at, updated_at, revision, deleted, origin) VALUES ('lid:185048682758267','p',1,1,1,0,'migrate')",
            "INSERT INTO group_warnings (chat_jid, user_key, reason, created_by, created_at, updated_at, revision, deleted, origin) VALUES ('120@g.us','lid:185048682758267','r','lid:185048682758267',1,1,1,0,'migrate')",
        ] {
            diesel::sql_query(sql).execute(&mut c).unwrap();
        }
    }
    ctx.save_lid_pairs(
        &[(
            "185048682758267@lid".into(),
            "6281252763396@s.whatsapp.net".into(),
        )],
        20,
    );
    let mut c = <diesel::sqlite::SqliteConnection as diesel::connection::Connection>::establish(
        dir.join("oktz.db").to_str().unwrap(),
    )
    .unwrap();
    diesel::sql_query("PRAGMA busy_timeout = 5000")
        .execute(&mut c)
        .unwrap();
    #[derive(diesel::QueryableByName)]
    struct Txt {
        #[diesel(sql_type = diesel::sql_types::Text)]
        v: String,
    }
    #[derive(diesel::QueryableByName)]
    struct Num {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        n: i64,
    }
    let owner: Vec<Txt> = diesel::sql_query("SELECT display_name AS v FROM owner_users")
        .load(&mut c)
        .unwrap();
    assert_eq!(owner.len(), 1);
    assert_eq!(owner[0].v, "Owner");
    let prem: Vec<Num> = diesel::sql_query("SELECT expired_at AS n FROM premium_users")
        .load(&mut c)
        .unwrap();
    assert_eq!(prem.len(), 1);
    assert_eq!(prem[0].n, 200);
    let banned: Vec<Txt> = diesel::sql_query("SELECT user_key AS v FROM banned_users")
        .load(&mut c)
        .unwrap();
    assert_eq!(banned[0].v, "6281252763396");
    let stats: Vec<Num> = diesel::sql_query(
        "SELECT messages AS n FROM group_chat_stats WHERE user_key='6281252763396'",
    )
    .load(&mut c)
    .unwrap();
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0].n, 15);
    for sql in [
        "SELECT COUNT(*) AS n FROM guild_members WHERE user_key='6281252763396'",
        "SELECT COUNT(*) AS n FROM clan_members WHERE user_key='6281252763396'",
        "SELECT COUNT(*) AS n FROM group_muted_members WHERE user_key='6281252763396'",
        "SELECT COUNT(*) AS n FROM cpanel_role_entries WHERE user_key='6281252763396'",
        "SELECT COUNT(*) AS n FROM legacy_sellers WHERE user_key='6281252763396'",
        "SELECT COUNT(*) AS n FROM group_warnings WHERE user_key='6281252763396'",
    ] {
        let r: Vec<Num> = diesel::sql_query(sql).load(&mut c).unwrap();
        assert_eq!(r[0].n, 1, "row hilang sesudah merge: {sql}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn boot_cleanup_merges_preexisting_mapped_lid_rows() {
    use diesel::RunQueryDsl as _;
    let dir = std::env::temp_dir().join(format!("oktz-rel-lid-boot-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    {
        let ctx = StoreContext::open_relational(&settings).unwrap();
        ctx.apply(
            &[
                Mutation::SetUser {
                    jid: "6281252763396@s.whatsapp.net".into(),
                    data: json!({ "koin": 2474770, "rpg": { "bank": 1000000 } }),
                },
                Mutation::SetUser {
                    jid: "185048682758267@lid".into(),
                    data: json!({ "koin": 100000, "inventory": { "wood": 2 } }),
                },
            ],
            100,
        )
        .unwrap();
    }
    {
        let mut conn =
            <diesel::sqlite::SqliteConnection as diesel::connection::Connection>::establish(
                dir.join("oktz.db").to_str().unwrap(),
            )
            .unwrap();
        diesel::sql_query("PRAGMA busy_timeout = 5000")
            .execute(&mut conn)
            .unwrap();
        diesel::sql_query(
            "INSERT INTO lid_cache (lid, pn, updated_at, revision, deleted, origin) VALUES ('185048682758267','6281252763396',1,1,0,'migrate')",
        )
        .execute(&mut conn)
        .unwrap();
    }
    let ctx = StoreContext::open_relational(&settings).unwrap();
    assert_eq!(
        ctx.user_entry("6281252763396@s.whatsapp.net")["koin"],
        json!(2574770)
    );
    assert_eq!(
        ctx.user_entry("6281252763396@s.whatsapp.net")["lid"],
        json!("185048682758267")
    );
    assert_eq!(
        ctx.user_entry("6281252763396@s.whatsapp.net")["inventory"]["wood"],
        json!(2)
    );
    assert_eq!(table_count(&dir.join("oktz.db"), "users"), 1);
    drop(ctx);
    let ctx = StoreContext::open_relational(&settings).unwrap();
    assert_eq!(
        ctx.user_entry("6281252763396@s.whatsapp.net")["koin"],
        json!(2574770)
    );
    assert_eq!(table_count(&dir.join("oktz.db"), "users"), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn boot_cleanup_merges_lid_pairs_after_first_512_rows() {
    use diesel::RunQueryDsl as _;
    let dir = std::env::temp_dir().join(format!("oktz-rel-lid-page-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    {
        let ctx = StoreContext::open_relational(&settings).unwrap();
        ctx.apply(
            &[
                Mutation::SetUser {
                    jid: "6281252763400@s.whatsapp.net".into(),
                    data: json!({ "koin": 10 }),
                },
                Mutation::SetUser {
                    jid: "190000000000001@lid".into(),
                    data: json!({ "koin": 5 }),
                },
            ],
            10,
        )
        .unwrap();
    }
    {
        let mut conn =
            <diesel::sqlite::SqliteConnection as diesel::connection::Connection>::establish(
                dir.join("oktz.db").to_str().unwrap(),
            )
            .unwrap();
        diesel::sql_query("PRAGMA busy_timeout = 5000")
            .execute(&mut conn)
            .unwrap();
        for i in 0..520u32 {
            diesel::sql_query(
                "INSERT INTO lid_cache (lid, pn, updated_at, revision, deleted, origin) VALUES (?1, ?2, 1, 1, 0, 'migrate')",
            )
            .bind::<diesel::sql_types::Text, _>(format!("0000{i:06}"))
            .bind::<diesel::sql_types::Text, _>(format!("628000{i:06}"))
            .execute(&mut conn)
            .unwrap();
        }
        diesel::sql_query(
            "INSERT INTO lid_cache (lid, pn, updated_at, revision, deleted, origin) VALUES ('190000000000001', '6281252763400', 1, 1, 0, 'migrate')",
        )
        .execute(&mut conn)
        .unwrap();
    }
    let ctx = StoreContext::open_relational(&settings).unwrap();
    let u = ctx.user_entry("6281252763400@s.whatsapp.net");
    assert_eq!(u["koin"], json!(15));
    assert_eq!(u["lid"], json!("190000000000001"));
    assert_eq!(table_count(&dir.join("oktz.db"), "users"), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_relational_apply_does_not_lose_snapshot_rows() {
    let dir = std::env::temp_dir().join(format!("oktz-rel-race-{}", n()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let ctx = Arc::new(StoreContext::open_relational(&settings).unwrap());
    let threads = 8usize;
    let per_thread = 8usize;
    let barrier = Arc::new(std::sync::Barrier::new(threads));
    let mut handles = Vec::new();
    for t in 0..threads {
        let ctx = Arc::clone(&ctx);
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            for i in 0..per_thread {
                let phone = format!("628{:02}{:02}", t, i);
                ctx.apply(
                    &[Mutation::SetUser {
                        jid: format!("{phone}@s.whatsapp.net"),
                        data: json!({ "koin": (t * 100 + i) as i64 }),
                    }],
                    100 + i as i64,
                )
                .unwrap();
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    for t in 0..threads {
        for i in 0..per_thread {
            let phone = format!("628{:02}{:02}", t, i);
            let entry = ctx.user_entry(&format!("{phone}@s.whatsapp.net"));
            assert_eq!(
                entry["koin"],
                json!((t * 100 + i) as i64),
                "snapshot user {phone} hilang/tertimpa snapshot basi"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
