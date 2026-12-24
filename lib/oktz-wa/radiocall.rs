//! Manajer voice chat / radiocall per koneksi WhatsApp.
//!
//! Satu [`CallHub`] per `Client`: menyimpan sesi berdasarkan JID grup, daftar
//! auto-join, log, dan pemutar audio PCM 16 kHz. Event `IncomingCall` dari
//! pipeline masuk ke [`CallHub::spawn_incoming`]; perintah plugin masuk lewat
//! [`crate::sock_client::SockKlien`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use whatsapp_rust::voip::{AudioSink, AudioSource, CallEvent, CallHandle};
use whatsapp_rust::wacore::messages::MessageUtils;
use whatsapp_rust::wacore::proto_helpers::MessageBuilderExt;
use whatsapp_rust::wacore::types::call::{CallAction, IncomingCall};
use whatsapp_rust::wacore::types::group_call::GROUP_CALL_MAX_REMOTE_PARTICIPANTS;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{Client, Jid, SendRequest};

const WAIT_ACTIVE_MS: u64 = 90_000;
const FRAME_SAMPLES: usize = 960;
const FRAME_MS: u64 = 60;
const MAX_LOG: usize = 50;
const MAX_EVENT_LOG: usize = 50;

/// Semua hub per klien, dikunci alamat `Arc<Client>` agar `SockKlien` dan
/// handler event pipeline berbagi instance yang sama.
static HUBS: OnceLock<Mutex<HashMap<usize, Weak<CallHub>>>> = OnceLock::new();

pub fn hub_untuk(client: &Arc<Client>) -> Arc<CallHub> {
    let kunci = Arc::as_ptr(client) as usize;
    let map = HUBS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hub) = guard.get(&kunci).and_then(Weak::upgrade) {
        return hub;
    }
    if guard.len() > 32 {
        guard.retain(|_, w| w.strong_count() > 0);
    }
    let hub = Arc::new(CallHub::new(client.clone()));
    guard.insert(kunci, Arc::downgrade(&hub));
    hub
}

fn waktu_log() -> String {
    chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

fn peserta_dari_roster(
    participants: &[Jid],
    own_lid: Option<&Jid>,
    own_pn: Option<&Jid>,
) -> Vec<Jid> {
    let mut peserta = Vec::new();
    let mut seen = HashSet::new();
    for j in participants {
        let bare = j.to_non_ad();
        if own_lid.is_some_and(|o| &bare == o) || own_pn.is_some_and(|o| &bare == o) {
            continue;
        }
        if seen.insert(bare.user.to_string()) {
            peserta.push(bare);
        }
    }
    peserta
}

fn pilih_target_voice_chat(roster: &[Jid], target: &Jid) -> Vec<Jid> {
    let target = target.to_non_ad();
    let mut hasil = Vec::with_capacity(GROUP_CALL_MAX_REMOTE_PARTICIPANTS);
    if roster.iter().any(|j| j == &target) {
        hasil.push(target);
    }
    for j in roster {
        if hasil.len() >= GROUP_CALL_MAX_REMOTE_PARTICIPANTS {
            break;
        }
        if !hasil.iter().any(|h| h == j) {
            hasil.push(j.clone());
        }
    }
    hasil
}

fn phash_grup(participants: &[Jid]) -> Option<String> {
    MessageUtils::participant_list_hash(participants)
        .ok()
        .map(|hash| hash.to_string())
}

fn jadwal_berikut(jadwal: Instant, sekarang: Instant, frame_ms: u64) -> (Instant, Duration) {
    let frame = Duration::from_millis(frame_ms);
    let target = jadwal + frame;
    if sekarang >= target {
        (sekarang + frame, sekarang.duration_since(jadwal))
    } else {
        (target, Duration::ZERO)
    }
}

struct Track {
    samples: Arc<Vec<i16>>,
    pos: usize,
}

struct CallAudio {
    track: Mutex<Option<Track>>,
    ended: AtomicBool,
    abort: Mutex<Option<tokio::task::AbortHandle>>,
    frame_terkirim: AtomicU64,
    pacing_telat: AtomicU64,
    pacing_telat_maks_ms: AtomicU64,
}

impl CallAudio {
    fn baru() -> Self {
        Self {
            track: Mutex::new(None),
            ended: AtomicBool::new(false),
            abort: Mutex::new(None),
            frame_terkirim: AtomicU64::new(0),
            pacing_telat: AtomicU64::new(0),
            pacing_telat_maks_ms: AtomicU64::new(0),
        }
    }

    fn catat_frame(&self) {
        self.frame_terkirim.fetch_add(1, Ordering::Relaxed);
    }

    fn catat_telat(&self, telat: Duration) {
        self.pacing_telat.fetch_add(1, Ordering::Relaxed);
        let ms = telat.as_millis() as u64;
        self.pacing_telat_maks_ms.fetch_max(ms, Ordering::Relaxed);
    }

    fn pasang_abort(&self, handle: tokio::task::AbortHandle) {
        *self.abort.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
    }

    fn putar(&self, samples: Arc<Vec<i16>>) {
        let lama = {
            let mut g = self.track.lock().unwrap_or_else(|e| e.into_inner());
            g.replace(Track { samples, pos: 0 })
        };
        drop(lama);
    }

    /// Hentikan track aktif tanpa mematikan call. `true` = ada lagu yang terpotong.
    fn hentikan_track(&self) -> bool {
        let lama = {
            let mut g = self.track.lock().unwrap_or_else(|e| e.into_inner());
            g.take()
        };
        let ada = lama.is_some();
        drop(lama);
        ada
    }

    /// Matikan pemutar untuk selamanya.
    fn akhiri(&self) -> bool {
        self.ended.store(true, Ordering::Relaxed);
        let ada = self.hentikan_track();
        if let Some(a) = self.abort.lock().unwrap_or_else(|e| e.into_inner()).take() {
            a.abort();
        }
        ada
    }

    /// Satu frame 60 ms (960 sampel mono) + tanda track baru selesai.
    fn frame_berikut(&self) -> (Vec<i16>, bool) {
        let (frame, selesai, lama) = {
            let mut g = self.track.lock().unwrap_or_else(|e| e.into_inner());
            let Some(track) = g.as_mut() else {
                return (vec![0; FRAME_SAMPLES], false);
            };
            let sisa = track.samples.len().saturating_sub(track.pos);
            let ambil = sisa.min(FRAME_SAMPLES);
            let mut frame = vec![0i16; FRAME_SAMPLES];
            if ambil > 0 {
                frame[..ambil].copy_from_slice(&track.samples[track.pos..track.pos + ambil]);
                track.pos += ambil;
            }
            let selesai = track.pos >= track.samples.len();
            let lama = selesai.then(|| g.take()).flatten();
            (frame, selesai, lama)
        };
        drop(lama);
        (frame, selesai)
    }
}

impl Drop for CallAudio {
    fn drop(&mut self) {
        if let Ok(mut g) = self.abort.lock()
            && let Some(a) = g.take()
        {
            a.abort();
        }
    }
}

struct PcmSource {
    rx: whatsapp_rust::async_channel::Receiver<Vec<i16>>,
}

impl AudioSource for PcmSource {
    fn frames(&self) -> whatsapp_rust::async_channel::Receiver<Vec<i16>> {
        self.rx.clone()
    }
}

struct PcmSink {
    tx: whatsapp_rust::async_channel::Sender<Vec<i16>>,
    /// Receiver sengaja disimpan supaya channel tetap terbuka; frame masuk
    /// dibuang saat penuh (VoIP loss-tolerant).
    _rx: whatsapp_rust::async_channel::Receiver<Vec<i16>>,
}

impl AudioSink for PcmSink {
    fn playout(&self) -> whatsapp_rust::async_channel::Sender<Vec<i16>> {
        self.tx.clone()
    }
}

struct Session {
    call: CallHandle,
    title: Mutex<String>,
    audio: Arc<CallAudio>,
    active: AtomicBool,
    ended: AtomicBool,
    event_task: Mutex<Option<tokio::task::AbortHandle>>,
}

impl Session {
    fn aktif(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn hentikan_event_task(&self) {
        if let Some(a) = self
            .event_task
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            a.abort();
        }
    }
}

#[derive(Default)]
struct HubState {
    sessions: HashMap<String, Arc<Session>>,
    auto_join: HashSet<String>,
    logs: VecDeque<String>,
    events: VecDeque<String>,
}

pub struct CallHub {
    client: Weak<Client>,
    inner: Mutex<HubState>,
    rt: Option<tokio::runtime::Handle>,
}

impl CallHub {
    fn new(client: Arc<Client>) -> Self {
        Self {
            client: Arc::downgrade(&client),
            inner: Mutex::new(HubState::default()),
            rt: tokio::runtime::Handle::try_current().ok(),
        }
    }

    fn push_log(&self, teks: impl Into<String>) {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.logs
            .push_back(format!("{} {}", waktu_log(), teks.into()));
        while st.logs.len() > MAX_LOG {
            st.logs.pop_front();
        }
    }

    fn push_event(&self, teks: impl Into<String>) {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.events.push_back(teks.into());
        while st.events.len() > MAX_EVENT_LOG {
            st.events.pop_front();
        }
    }

    pub fn catat(&self, teks: &str) {
        self.push_log(teks);
    }

    pub fn log_teks(&self) -> String {
        let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut lines: Vec<String> = st.logs.iter().rev().take(15).cloned().collect();
        lines.reverse();
        let mut events: Vec<String> = st.events.iter().rev().take(8).cloned().collect();
        events.reverse();
        lines.extend(events);
        lines.join("\n")
    }

    pub fn status(&self, group: &str) -> Option<String> {
        let sesi = {
            let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            st.sessions.get(group).cloned()
        };
        sesi.map(|s| s.title.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    pub fn atur_auto_join(&self, group: &str, aktif: bool) {
        {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if aktif {
                st.auto_join.insert(group.to_string());
            } else {
                st.auto_join.remove(group);
            }
        }
        if aktif {
            self.push_log(format!("auto-join on {group}"));
        }
    }

    fn sesi(&self, group: &str) -> Option<Arc<Session>> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sessions
            .get(group)
            .cloned()
    }

    fn siapkan_audio(
        &self,
    ) -> (
        Arc<CallAudio>,
        PcmSource,
        PcmSink,
        whatsapp_rust::async_channel::Sender<Vec<i16>>,
    ) {
        let (mic_tx, mic_rx) = whatsapp_rust::async_channel::bounded::<Vec<i16>>(8);
        let (spk_tx, spk_rx) = whatsapp_rust::async_channel::bounded::<Vec<i16>>(4);
        let audio = Arc::new(CallAudio::baru());
        (
            audio,
            PcmSource { rx: mic_rx },
            PcmSink {
                tx: spk_tx,
                _rx: spk_rx,
            },
            mic_tx,
        )
    }

    /// Pemutar baru dijalankan setelah call benar-benar terbuka, jadi call
    /// yang gagal/dibatalkan saat setup tidak meninggalkan task yatim.
    fn jalankan_pemutar(
        self: &Arc<Self>,
        group: &str,
        audio: &Arc<CallAudio>,
        mic_tx: whatsapp_rust::async_channel::Sender<Vec<i16>>,
    ) {
        let Some(rt) = self
            .rt
            .clone()
            .or_else(|| tokio::runtime::Handle::try_current().ok())
        else {
            audio.akhiri();
            return;
        };
        let weak = Arc::downgrade(self);
        let group2 = group.to_string();
        let audio2 = Arc::downgrade(audio);
        let join = rt.spawn(async move {
            let mut jadwal = Instant::now();
            let mut log_telat_terakhir: Option<Instant> = None;
            loop {
                tokio::time::sleep_until(tokio::time::Instant::from_std(jadwal)).await;
                let (berikut, telat) = jadwal_berikut(jadwal, Instant::now(), FRAME_MS);
                jadwal = berikut;
                let Some(audio) = audio2.upgrade() else {
                    break;
                };
                if audio.ended.load(Ordering::Relaxed) {
                    break;
                }
                if !telat.is_zero() {
                    audio.catat_telat(telat);
                    let sekarang = Instant::now();
                    if log_telat_terakhir
                        .is_none_or(|t| sekarang.duration_since(t) >= Duration::from_secs(1))
                        && let Some(hub) = weak.upgrade()
                    {
                        hub.push_log(format!("pacing telat {}ms", telat.as_millis()));
                        log_telat_terakhir = Some(sekarang);
                    }
                }
                let (frame, selesai) = audio.frame_berikut();
                audio.catat_frame();
                drop(audio);
                // Jangan pakai try_send: frame yang dibuang bikin lompatan audio
                // (patah-patah). Backpressure lebih baik daripada audio hilang.
                if mic_tx.send(frame).await.is_err() {
                    break;
                }
                if selesai && let Some(hub) = weak.upgrade() {
                    hub.push_log("audio berhenti selesai");
                    let group3 = group2.clone();
                    tokio::spawn(async move {
                        hub.kirim_teks(&group3, "Audio berhenti: selesai").await;
                    });
                }
            }
        });
        audio.pasang_abort(join.abort_handle());
    }

    fn pasang_sesi(self: &Arc<Self>, group: String, call: CallHandle, audio: Arc<CallAudio>) {
        let sesi = Arc::new(Session {
            call: call.clone(),
            title: Mutex::new(String::new()),
            audio,
            active: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            event_task: Mutex::new(None),
        });
        sesi.active
            .store(self.peserta_lain_terhubung(&sesi) > 0, Ordering::Release);
        {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            st.sessions.insert(group.clone(), Arc::clone(&sesi));
        }
        self.push_log(format!("state {group} active"));
        let Some(rt) = self
            .rt
            .clone()
            .or_else(|| tokio::runtime::Handle::try_current().ok())
        else {
            return;
        };
        let weak = Arc::downgrade(self);
        let group2 = group.clone();
        // Drain antrean event call terus-menerus: payload event (mis. snapshot
        // grup) langsung dibuang setelah dibaca, bukan menumpuk sampai call
        // berakhir. Error penting tetap masuk log radiocall.
        if let Some(mut events) = call.take_events() {
            let weak_ev = Arc::downgrade(self);
            let sesi_ev = Arc::downgrade(&sesi);
            let task = rt.spawn(async move {
                while let Ok(ev) = events.recv().await {
                    let teks = match ev {
                        CallEvent::RelayAllocated => "relay allocated".to_string(),
                        CallEvent::MediaConnected => "media connected".to_string(),
                        CallEvent::GroupUpdated(update) => {
                            if let Some(hub) = weak_ev.upgrade()
                                && let Some(sesi_ev) = sesi_ev.upgrade()
                            {
                                sesi_ev.active.store(
                                    hub.hitung_peserta_lain(&update) > 0,
                                    Ordering::Release,
                                );
                            }
                            format!(
                                "group update tx={} relayTx={:?} rekey={} peserta={} connected={} pids={}",
                                update.transaction_id,
                                update.relay.as_ref().map(|r| r.transaction_id),
                                update.rekey_requested,
                                update.participants.len(),
                                update.participants.iter().filter(|p| p.is_connected()).count(),
                                update.connected_pids_complete()
                            )
                        }
                        CallEvent::MediaSetupFailed(err) => {
                            format!("error media setup gagal: {err}")
                        }
                        CallEvent::RelayAllocateFailed(code) => {
                            format!("error relay allocate gagal: {code}")
                        }
                        CallEvent::RelayAllocateTimedOut => {
                            "error relay allocate timeout".to_string()
                        }
                        CallEvent::RelayReconnectTimedOut => {
                            "error relay reconnect timeout".to_string()
                        }
                        CallEvent::OutboundMediaDropped {
                            video_access_units,
                            packets,
                        } => format!(
                            "drop outbound packets={packets} videoAu={video_access_units}"
                        ),
                        CallEvent::AudioSilent {
                            silent_for_ms,
                            rtp_received,
                            frames_produced,
                            dominant_reason,
                        } => format!(
                            "audio silent {silent_for_ms}ms rtp={rtp_received} produced={frames_produced} alasan={dominant_reason:?}"
                        ),
                        CallEvent::AudioReceptionStalled { silent_for_ms } => {
                            format!("audio reception stalled {silent_for_ms}ms")
                        }
                        CallEvent::GroupRekeyFailed => {
                            "error group rekey gagal".to_string()
                        }
                        CallEvent::GroupControlRejected { control } => {
                            format!("error grup control ditolak: {control:?}")
                        }
                        CallEvent::AudioCodecSwitched {
                            from,
                            to,
                            source,
                            packets_observed,
                        } => format!(
                            "codec switch {from:?}->{to:?} sumber={source:?} paket={packets_observed}"
                        ),
                        CallEvent::AudioCodecSourceIsFixed {
                            sending,
                            peer_expects,
                            source,
                        } => format!(
                            "error codec fixed kirim={sending:?} peer={peer_expects:?} sumber={source:?}"
                        ),
                        CallEvent::AudioFormatMismatch {
                            expected_rate,
                            received_rates,
                        } => format!(
                            "error format mismatch harap={expected_rate} terima={received_rates:?}"
                        ),
                        CallEvent::Closed(reason) => {
                            format!("media closed: {reason:?}")
                        }
                        _ => continue,
                    };
                    if let Some(hub) = weak_ev.upgrade() {
                        hub.push_log(teks);
                    }
                }
            });
            *sesi.event_task.lock().unwrap_or_else(|e| e.into_inner()) = Some(task.abort_handle());
            drop(task);
        }
        rt.spawn(async move {
            call.wait_ended().await;
            sesi.hentikan_event_task();
            sesi.ended.store(true, Ordering::Relaxed);
            let was_playing = sesi.audio.akhiri();
            let frames = sesi.audio.frame_terkirim.load(Ordering::Relaxed);
            let pacing_telat = sesi.audio.pacing_telat.load(Ordering::Relaxed);
            let pacing_maks = sesi.audio.pacing_telat_maks_ms.load(Ordering::Relaxed);
            let stats = sesi.call.media_stats();
            let hub = weak.upgrade();
            let masih = if let Some(hub) = &hub {
                let mut st = hub.inner.lock().unwrap_or_else(|e| e.into_inner());
                let current = st
                    .sessions
                    .get(&group2)
                    .is_some_and(|s| Arc::ptr_eq(s, &sesi));
                if current {
                    st.sessions.remove(&group2);
                }
                if st.sessions.is_empty() {
                    st.sessions.shrink_to_fit();
                }
                current
            } else {
                false
            };
            if let Some(hub) = hub {
                hub.push_log(format!("state {group2} ended"));
                hub.push_log(format!(
                    "stats {group2} frame={frames} pacingTelat={pacing_telat} pacingMaksMs={pacing_maks} rtpMasuk={} decode={} foreignDecode={} conceal={} tanpaEncoder={} trimSamples={} srtpGagal={} inboundDrop={} sinkDrop={} codecSwitch={} ptTakDikenal={}",
                    stats.rtp_received,
                    stats.audio_frames_decoded,
                    stats.foreign_frames_decoded,
                    stats.audio_frames_concealed,
                    stats.outbound_frames_without_encoder,
                    stats.playout_trimmed_samples,
                    stats.srtp_unprotect_failed,
                    stats.inbound_pipe_dropped,
                    stats.audio_sink_dropped,
                    stats.codec_switches,
                    stats.rtp_payload_type_unexpected,
                ));
                if masih && was_playing {
                    hub.kirim_teks(&group2, "Audio berhenti: call ended").await;
                }
            }
        });
    }

    async fn coba_group_call_mode(
        self: &Arc<Self>,
        client: &Arc<Client>,
        group_jid: Option<&Jid>,
        targets: &[Jid],
        group: &str,
        voice_chat: bool,
        phash: Option<&str>,
    ) -> Result<(CallHandle, Arc<CallAudio>), String> {
        let (audio, source, sink, mic_tx) = self.siapkan_audio();
        let voip = client.voip();
        let mut builder = voip.group_call(targets);
        if let Some(group_jid) = group_jid {
            builder = builder.group(group_jid.clone());
            if voice_chat {
                builder = builder.voice_chat();
            }
        }
        if let Some(phash) = phash {
            builder = builder.phash(phash);
        }
        let hasil = builder.audio(source, sink).start().await;
        match hasil {
            Ok(call) => {
                self.jalankan_pemutar(group, &audio, mic_tx);
                Ok((call, audio))
            }
            Err(e) => {
                audio.akhiri();
                Err(e.to_string())
            }
        }
    }

    async fn coba_group_call(
        self: &Arc<Self>,
        client: &Arc<Client>,
        group_jid: &Jid,
        targets: &[Jid],
        group: &str,
        phash: Option<&str>,
        fallback_biasa: bool,
    ) -> Result<(CallHandle, Arc<CallAudio>), String> {
        match self
            .coba_group_call_mode(client, Some(group_jid), targets, group, true, phash)
            .await
        {
            Err(err)
                if fallback_biasa
                    && (err.contains("call service request timed out")
                        || (err.contains("rejected with error") && !err.contains("412"))) =>
            {
                self.push_log(format!(
                    "voice chat gagal ({err}), fallback panggilan grup biasa {group}"
                ));
                self.coba_group_call_mode(client, Some(group_jid), targets, group, false, None)
                    .await
            }
            hasil => hasil,
        }
    }

    pub async fn mulai(self: &Arc<Self>, group: &str, target: &str) -> Result<(), String> {
        let client = self
            .client
            .upgrade()
            .ok_or_else(|| "klien WhatsApp tidak tersedia".to_string())?;
        let group_jid: Jid = group
            .parse()
            .map_err(|e| format!("JID grup tidak valid: {e}"))?;
        let target_jid: Jid = target
            .parse()
            .map_err(|e| format!("JID target tidak valid: {e}"))?;
        if self.sesi(group).is_some() {
            return Err("voice chat sudah berjalan".into());
        }
        let own_lid = client.lid().map(|j| j.to_non_ad());
        let own_pn = client.pn().map(|j| j.to_non_ad());
        let mut peserta = match client.groups().refresh_routing_info(&group_jid).await {
            Ok(fresh) => {
                peserta_dari_roster(&fresh.participants, own_lid.as_ref(), own_pn.as_ref())
            }
            Err(e) => {
                self.push_log(format!("refresh roster gagal: {e}, pakai target {target}"));
                vec![target_jid.clone()]
            }
        };
        if peserta.is_empty() {
            let msg = "roster grup kosong".to_string();
            self.push_log(format!("start gagal {msg}"));
            return Err(msg);
        }
        let mut besar = peserta.len() > GROUP_CALL_MAX_REMOTE_PARTICIPANTS;
        let target_offer = pilih_target_voice_chat(&peserta, &target_jid);
        let Some(utama) = target_offer.first().cloned() else {
            let msg = "roster grup kosong".to_string();
            self.push_log(format!("start gagal {msg}"));
            return Err(msg);
        };
        let mut jumlah_offer = target_offer.len();
        self.push_log(format!(
            "mulai voice chat {group} dengan {} peserta ({} target offer)",
            peserta.len(),
            jumlah_offer
        ));
        let (call, audio) = match self
            .coba_group_call(&client, &group_jid, &target_offer, group, None, !besar)
            .await
        {
            Ok(v) => v,
            Err(err) if err.contains("412") => {
                self.push_log(format!("start 412 refresh roster {group} lalu retry"));
                let fresh = match client.groups().refresh_routing_info(&group_jid).await {
                    Ok(v) => v,
                    Err(e) => {
                        let msg = format!("refresh grup gagal: {e}");
                        self.push_log(format!("start gagal {msg}"));
                        return Err(msg);
                    }
                };
                peserta =
                    peserta_dari_roster(&fresh.participants, own_lid.as_ref(), own_pn.as_ref());
                let phash = phash_grup(&fresh.participants);
                if peserta.is_empty() {
                    let msg = "roster grup kosong setelah refresh".to_string();
                    self.push_log(format!("start gagal {msg}"));
                    return Err(msg);
                }
                besar = peserta.len() > GROUP_CALL_MAX_REMOTE_PARTICIPANTS;
                let target_utama = pilih_target_voice_chat(&peserta, &target_jid);
                let utama = target_utama
                    .first()
                    .cloned()
                    .unwrap_or_else(|| utama.clone());
                jumlah_offer = 1;
                self.push_log(format!(
                    "retry voice chat {group} dengan 1 target ({} peserta)",
                    peserta.len()
                ));
                match self
                    .coba_group_call(
                        &client,
                        &group_jid,
                        std::slice::from_ref(&utama),
                        group,
                        None,
                        !besar,
                    )
                    .await
                {
                    Ok(v) => v,
                    Err(err) if err.contains("412") && besar => {
                        let Some(phash) = phash.as_deref() else {
                            let msg = format!("phash grup tidak tersedia: {err}");
                            self.push_log(format!("start gagal {msg}"));
                            return Err(msg);
                        };
                        tokio::time::sleep(Duration::from_millis(350)).await;
                        self.push_log(format!(
                            "retry voice chat {group} dengan group_info phash {phash}"
                        ));
                        let mulai_phash = Instant::now();
                        match self
                            .coba_group_call(
                                &client,
                                &group_jid,
                                std::slice::from_ref(&utama),
                                group,
                                Some(phash),
                                false,
                            )
                            .await
                        {
                            Ok(v) => v,
                            Err(e) => {
                                self.push_log(format!(
                                    "start gagal {e} ({}ms)",
                                    mulai_phash.elapsed().as_millis()
                                ));
                                return Err(e);
                            }
                        }
                    }
                    Err(e) => {
                        self.push_log(format!("start gagal {e}"));
                        return Err(e);
                    }
                }
            }
            Err(err) => {
                self.push_log(format!("start gagal {err}"));
                return Err(err);
            }
        };
        let cid = call.call_id().to_string();
        self.push_log(format!(
            "start {group} target={target} peserta={} targetOffer={} callId={cid}",
            peserta.len(),
            jumlah_offer
        ));
        self.pasang_sesi(group.to_string(), call, audio);
        Ok(())
    }

    pub async fn putar(
        self: &Arc<Self>,
        group: &str,
        samples: Vec<i16>,
        judul: &str,
    ) -> Result<(), String> {
        let sesi = self
            .sesi(group)
            .ok_or_else(|| "voice chat belum aktif".to_string())?;
        let deadline = Instant::now() + Duration::from_millis(WAIT_ACTIVE_MS);
        loop {
            if sesi.ended.load(Ordering::Relaxed) {
                return Err("voice chat sudah berakhir".into());
            }
            if sesi.aktif() {
                break;
            }
            if Instant::now() >= deadline {
                return Err("timeout menunggu voice chat aktif".into());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        sesi.audio.putar(Arc::new(samples));
        *sesi.title.lock().unwrap_or_else(|e| e.into_inner()) = judul.to_string();
        Ok(())
    }

    fn hitung_peserta_lain(
        &self,
        update: &whatsapp_rust::wacore::types::group_call::GroupCallUpdate,
    ) -> usize {
        let Some(client) = self.client.upgrade() else {
            return 0;
        };
        let own_lid = client.lid().map(|j| j.to_non_ad());
        let own_pn = client.pn().map(|j| j.to_non_ad());
        update
            .participants
            .iter()
            .filter(|p| p.is_connected())
            .filter(|p| {
                let cocok = |j: &Jid| {
                    let bare = j.to_non_ad();
                    Some(&bare) == own_lid.as_ref() || Some(&bare) == own_pn.as_ref()
                };
                !(cocok(&p.jid) || p.pn.as_ref().is_some_and(cocok))
            })
            .count()
    }

    fn peserta_lain_terhubung(&self, sesi: &Session) -> usize {
        let state = sesi.call.group_state();
        let Some(snapshot) = state.as_ref().and_then(|s| s.snapshot()) else {
            return 0;
        };
        self.hitung_peserta_lain(snapshot)
    }

    pub async fn hentikan(&self, group: &str) -> bool {
        let sesi = {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            st.auto_join.remove(group);
            st.sessions.get(group).cloned()
        };
        let Some(sesi) = sesi else {
            self.push_log(format!("stop {group}"));
            return false;
        };
        let lain = if sesi.ended.load(Ordering::Relaxed) {
            0
        } else {
            self.peserta_lain_terhubung(&sesi)
        };
        if lain > 0 {
            let terpotong = sesi.audio.hentikan_track();
            *sesi.title.lock().unwrap_or_else(|e| e.into_inner()) = String::new();
            self.push_log(format!(
                "stop {group} audio (tetap di call, peserta lain={lain}, lagu={terpotong})"
            ));
            return true;
        }
        {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if st
                .sessions
                .get(group)
                .is_some_and(|s| Arc::ptr_eq(s, &sesi))
            {
                st.sessions.remove(group);
            }
            if st.sessions.is_empty() {
                st.sessions.shrink_to_fit();
            }
        }
        sesi.hentikan_event_task();
        sesi.ended.store(true, Ordering::Relaxed);
        sesi.audio.akhiri();
        let _ = sesi.call.terminate().await;
        self.push_log(format!("stop {group}"));
        true
    }

    async fn kirim_teks(&self, group: &str, teks: &str) {
        let Some(client) = self.client.upgrade() else {
            return;
        };
        let Ok(jid) = group.parse::<Jid>() else {
            return;
        };
        if let Err(e) = client
            .send(SendRequest::new(&jid, wa::Message::text(teks)))
            .await
        {
            tracing::warn!(target: "radiocall", error = %e, "gagal kirim pesan voice chat");
        }
    }

    pub fn spawn_incoming(self: &Arc<Self>, incoming: IncomingCall) {
        let hub = Arc::clone(self);
        let fut = async move {
            hub.proses_incoming(incoming).await;
        };
        if let Some(rt) = &self.rt {
            rt.spawn(fut);
        } else if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(fut);
        } else {
            self.push_log("incoming gagal: tidak ada runtime tokio");
        }
    }

    async fn proses_incoming(self: &Arc<Self>, incoming: IncomingCall) {
        match &incoming.action {
            CallAction::GroupUpdate { update } => {
                if let Some(group) = update.group_jid.as_ref()
                    && update.joinable
                {
                    let g = group.to_string();
                    let dipantau = self
                        .inner
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .auto_join
                        .contains(&g);
                    if dipantau {
                        self.push_event(format!("voiceChatStarted group={g}"));
                        self.push_log(format!("wave {g} callId={}", update.call_id));
                    }
                }
                return;
            }
            CallAction::Offer {
                call_id,
                joinable,
                group_jid,
                ..
            } => {
                let group = group_jid
                    .clone()
                    .or_else(|| incoming.group.as_ref().and_then(|u| u.group_jid.clone()));
                let group_s = group.as_ref().map(|g| g.to_string());
                let voice_chat = incoming.group.is_some();
                let joinable = *joinable || incoming.group.as_ref().is_some_and(|g| g.joinable);
                let garis = format!(
                    "incoming voiceChat={voice_chat} joinable={joinable} group={}",
                    group_s.as_deref().unwrap_or("-")
                );
                self.push_log(garis);
                if !voice_chat || !joinable {
                    return;
                }
                let Some(group) = group else {
                    return;
                };
                let g = group.to_string();
                self.push_event(format!("voiceChatStarted group={g}"));
                self.push_log(format!("wave {g} callId={call_id}"));
                let boleh = self
                    .inner
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .auto_join
                    .contains(&g);
                if !boleh || self.sesi(&g).is_some() {
                    return;
                }
                let Some(client) = self.client.upgrade() else {
                    self.push_log("join gagal klien WhatsApp tidak tersedia");
                    return;
                };
                let (audio, source, sink, mic_tx) = self.siapkan_audio();
                let hasil = client
                    .voip()
                    .accept(&incoming)
                    .audio(source, sink)
                    .start()
                    .await;
                match hasil {
                    Ok(call) => {
                        let cid = call.call_id().to_string();
                        self.jalankan_pemutar(&g, &audio, mic_tx);
                        self.push_log(format!("joined {g} callId={cid}"));
                        self.pasang_sesi(g, call, audio);
                    }
                    Err(e) => {
                        audio.akhiri();
                        self.push_log(format!("join gagal {e}"));
                    }
                }
                return;
            }
            CallAction::OfferNotice {
                call_id, is_group, ..
            } => {
                self.push_event(format!("offerNotice group={is_group} callId={call_id}"));
                return;
            }
            _ => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roster_besar_tidak_dipotong() {
        let participants: Vec<Jid> = (0..40)
            .map(|i| format!("1000{i}@lid").parse().expect("jid"))
            .collect();
        let peserta = peserta_dari_roster(&participants, None, None);
        assert_eq!(peserta.len(), 40);
    }

    #[test]
    fn pilih_target_voice_chat_besar_utamakan_target_dan_batasi_31() {
        let target: Jid = "200002@lid".parse().expect("target");
        let roster: Vec<Jid> = (0..40)
            .map(|i| format!("1000{i}@lid").parse().expect("jid"))
            .chain(std::iter::once(target.clone()))
            .collect();
        let hasil = pilih_target_voice_chat(&roster, &target);
        assert_eq!(hasil.len(), 31);
        assert_eq!(hasil[0], target);
        assert_ne!(hasil[0], hasil[1]);
        assert_eq!(
            hasil.iter().collect::<HashSet<_>>().len(),
            hasil.len(),
            "target offer tidak boleh duplikat"
        );
    }

    #[test]
    fn phash_grup_besar_dihitung_dari_seluruh_roster() {
        let roster: Vec<Jid> = (0..40)
            .map(|i| format!("1000{i}@lid").parse().expect("jid"))
            .collect();
        let phash = phash_grup(&roster).expect("phash");
        assert_eq!(phash.len(), 10);
        assert!(phash.starts_with("2:"));
    }

    #[test]
    fn state_voice_chat_menerima_roster_lebih_dari_32() {
        use whatsapp_rust::wacore::types::group_call::{
            GroupCallDevice, GroupCallParticipant, GroupCallUpdate,
        };
        use whatsapp_rust::wacore::voip_control::group::{GroupCallState, GroupStateApply};

        let creator: Jid = "100001:1@lid".parse().expect("creator");
        let participants: Vec<GroupCallParticipant> = (0..40u32)
            .map(|i| {
                let jid: Jid = format!("2{i:05}@lid").parse().expect("peserta");
                let mut device = GroupCallDevice::new(jid.clone().with_device(1));
                device.pid = Some(i);
                let mut p = GroupCallParticipant::new(jid, vec![device]);
                p.state = Some("connected".into());
                p
            })
            .collect();
        let update = GroupCallUpdate::builder()
            .call_id("CALL".into())
            .call_creator(creator.clone())
            .transaction_id(1)
            .media("audio".into())
            .connected_limit(256)
            .joinable(true)
            .av_upgradable(false)
            .rekey_requested(false)
            .participants(participants)
            .build();
        let mut state = GroupCallState::new("CALL", creator);
        assert_eq!(state.apply_update(update), GroupStateApply::Applied);
    }

    #[test]
    fn offer_voice_chat_senyap_lightweight() {
        use whatsapp_rust::wacore::stanza::group_call::{
            InitialGroupOfferParams, build_initial_group_offer,
        };
        use whatsapp_rust::wacore::types::group_call::{GroupCallDevice, GroupCallParticipant};

        let creator: Jid = "100001:1@lid".parse().expect("creator");
        let group: Jid = "1234567890-1111111111@g.us".parse().expect("group");
        let participants = [
            GroupCallParticipant::new(
                "100001@lid".parse().expect("participant"),
                vec![GroupCallDevice::new(creator.clone())],
            ),
            GroupCallParticipant::new(
                "200002@lid".parse().expect("peer"),
                vec![GroupCallDevice::new(
                    "200002:2@lid".parse().expect("peer device"),
                )],
            ),
        ];
        let node = build_initial_group_offer(&InitialGroupOfferParams {
            call_id: "00aabbccddeeff001122334455667788",
            id: "REQ-1",
            call_creator: &creator,
            group_jid: Some(&group),
            participants: &participants,
            audio_rate: 16_000,
            video: false,
            voice_chat: true,
            phash: Some("2:abcdef"),
        })
        .expect("offer voice chat");

        let node_ref = node.as_node_ref();
        let offer = &node_ref.children().expect("aksi call")[0];
        assert_eq!(
            offer.attrs().optional_string("lightweight").as_deref(),
            Some("1")
        );
        assert_eq!(offer.attrs().optional_string("phash"), None);
        let group_info = offer
            .get_optional_child("group_info")
            .expect("anak group_info");
        assert_eq!(
            group_info.attrs().optional_string("phash").as_deref(),
            Some("2:abcdef")
        );
        let children = offer.children().expect("anak offer");
        assert_eq!(children[0].attrs().optional_u64("rate"), Some(8_000));
        assert_eq!(children[1].attrs().optional_u64("rate"), Some(16_000));
        let silence_idx = children
            .iter()
            .position(|child| child.tag == "silence")
            .expect("anak silence");
        let net_idx = children
            .iter()
            .position(|child| child.tag == "net")
            .expect("anak net");
        assert!(silence_idx < net_idx);
        assert_eq!(
            children[silence_idx]
                .attrs()
                .optional_string("reason")
                .as_deref(),
            Some("lightweight")
        );
    }

    #[test]
    fn frame_memutar_lagu_lalu_kembali_sunyi() {
        let audio = CallAudio::baru();
        audio.putar(Arc::new(vec![7i16; 1000]));
        let (frame, selesai) = audio.frame_berikut();
        assert_eq!(frame.len(), FRAME_SAMPLES);
        assert_eq!(frame[0], 7);
        assert_eq!(frame[959], 7);
        assert!(!selesai);

        let (frame, selesai) = audio.frame_berikut();
        assert_eq!(frame.len(), FRAME_SAMPLES);
        assert_eq!(frame[0], 7);
        assert_eq!(frame[39], 7);
        assert_eq!(frame[40], 0);
        assert!(selesai);

        let (frame, selesai) = audio.frame_berikut();
        assert_eq!(frame, vec![0; FRAME_SAMPLES]);
        assert!(!selesai);
    }

    #[test]
    fn jadwal_berikut_tidak_mengejar_tick_telat() {
        let t0 = Instant::now();
        let (next, telat) = jadwal_berikut(t0, t0 + Duration::from_millis(15), 60);
        assert_eq!(next, t0 + Duration::from_millis(60));
        assert!(telat.is_zero());

        let (next, telat) = jadwal_berikut(t0, t0 + Duration::from_millis(200), 60);
        assert_eq!(next, t0 + Duration::from_millis(260));
        assert_eq!(telat, Duration::from_millis(200));
    }

    #[test]
    fn tabel_mlow_tertanam_valid() {
        let mut dec = whatsapp_rust::wacore::voip::MlowDecoder::new();
        let out = dec.decode(&[0x58, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x11, 0x22]);
        assert_eq!(out.len(), 1_920);
    }

    #[test]
    fn buffer_lagu_lama_dilepas_saat_ganti_lagu() {
        let audio = CallAudio::baru();
        let lama = Arc::new(vec![1i16; FRAME_SAMPLES]);
        let lemah = Arc::downgrade(&lama);
        audio.putar(lama);
        audio.putar(Arc::new(vec![2i16; FRAME_SAMPLES]));
        assert!(
            lemah.upgrade().is_none(),
            "buffer lagu lama harus langsung bebas dari RAM saat lagu diganti"
        );
    }

    #[test]
    fn roster_grup_memuat_semua_anggota_kecuali_bot() {
        let own: Jid = "100001@lid".parse().expect("own");
        let pn: Jid = "628111@s.whatsapp.net".parse().expect("pn");
        let a: Jid = "200002@lid".parse().expect("a");
        let b: Jid = "300003@s.whatsapp.net".parse().expect("b");
        let peserta = peserta_dari_roster(
            &[own.clone(), pn.clone(), a.clone(), b.clone(), a.clone()],
            Some(&own),
            Some(&pn),
        );
        assert_eq!(peserta, vec![a, b]);
    }

    #[test]
    fn musik_panjang_tetap_frame_aktif_tidak_jadi_noise() {
        let mut enc = whatsapp_rust::wacore::voip::MlowEncoder::new();
        let mut frame = Vec::new();
        for f in 0..240usize {
            let pcm: Vec<i16> = (0..FRAME_SAMPLES)
                .map(|i| {
                    let t = (f * FRAME_SAMPLES + i) as f32 / 16000.0;
                    (3000.0 * (2.0 * std::f32::consts::PI * 220.0 * t).sin()
                        + 2000.0 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                        + 1200.0 * (2.0 * std::f32::consts::PI * 880.0 * t).sin())
                        as i16
                })
                .collect();
            enc.encode_i16_into(&pcm, &mut frame).unwrap();
            if f >= 30 {
                assert!(
                    matches!(frame[0], 0x50 | 0x12),
                    "musik panjang tidak boleh turun ke background-noise pada frame {f}: toc={:#04x}",
                    frame[0]
                );
            }
        }
        let sunyi = vec![0i16; FRAME_SAMPLES];
        for _ in 0..20 {
            enc.encode_i16_into(&sunyi, &mut frame).unwrap();
        }
        assert_eq!(frame[0], 0x10, "sunyi digital tetap inactive");
    }

    #[test]
    fn akhiri_menghentikan_track_dan_pemutar() {
        let audio = CallAudio::baru();
        audio.putar(Arc::new(vec![1i16; 10]));
        assert!(audio.akhiri());
        assert!(audio.ended.load(Ordering::Relaxed));
        assert!(!audio.akhiri());
    }
}
