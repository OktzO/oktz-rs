//! Inti pemrosesan pesan inbound.

use super::*;

/// Cek identitas terhadap semua kandidat JID (`sender`, `sender_alt`, dan —
/// untuk pesan dariMe — JID bot sendiri).
fn any_identity<F>(id: &Identity, identities: &[(String, Option<String>)], check: F) -> bool
where
    F: Fn(&Identity, &str, Option<&str>) -> bool,
{
    identities
        .iter()
        .any(|(jid, alt)| check(id, jid, alt.as_deref()))
}

impl Pipeline {
    /// Semburkan daftar premium/partner baru ke identity tanpa restart.
    ///
    /// Dipanggil setelah mutasi `SetSetting { premiumUsers | partnerUsers }`
    /// diterapkan — `.addpremium` harus langsung berlaku pada pesan berikutnya.
    pub(super) fn refresh_identity_premium(&self, premium: Vec<Value>, partner: Vec<Value>) {
        let mut id = self.identity.write().unwrap_or_else(|e| e.into_inner());
        let now = crate::bot::now_ms();
        id.premium = crate::bot::status_active_ids(&premium, now)
            .into_iter()
            .collect();
        id.partners = crate::bot::status_active_ids(&partner, now)
            .into_iter()
            .collect();
        // Owner dan partner ikut premium.
        let owners = id.owners.clone();
        let partners = id.partners.clone();
        for o in owners {
            id.premium.insert(o);
        }
        for p in partners {
            id.premium.insert(p);
        }
    }

    pub(super) fn refresh_identity_owner(&self, added: Vec<String>) {
        let mut owners: HashSet<String> = self
            .plugin_src
            .config
            .owner
            .number
            .iter()
            .cloned()
            .collect();
        owners.extend(self.ctx.owner_entries());
        owners.extend(added);
        {
            let mut id = self.identity.write().unwrap_or_else(|e| e.into_inner());
            id.owners = owners;
        }
        let settings = self.ctx.settings_entry();
        let entries = |k: &str, legacy: &[&str]| crate::bot::status_entries(&settings, k, legacy);
        self.refresh_identity_premium(
            entries("premiumUsers", &["premium"]),
            entries("partnerUsers", &["partner", "partnerList"]),
        );
    }

    fn refresh_identity_after_mutations(&self, mutations: &[Mutation]) {
        for m in mutations {
            let Mutation::SetSetting { key, .. } = m else {
                continue;
            };
            match key.as_str() {
                "premiumUsers" | "partnerUsers" => {
                    let s = self.ctx.settings_entry();
                    let entries =
                        |k: &str, legacy: &[&str]| crate::bot::status_entries(&s, k, legacy);
                    self.refresh_identity_premium(
                        entries("premiumUsers", &["premium"]),
                        entries("partnerUsers", &["partner", "partnerList"]),
                    );
                }
                "ownerNumbers" => {
                    let nums = self
                        .ctx
                        .setting("ownerNumbers")
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    self.refresh_identity_owner(nums);
                }
                _ => {}
            }
        }
    }

    pub(super) fn sweep_expired_status(&self, now_ms: i64) {
        use std::sync::atomic::Ordering;
        let prev = self.last_sweep_ms.load(Ordering::Acquire);
        if prev != 0 && now_ms.saturating_sub(prev) < 60_000 {
            return;
        }
        if self
            .last_sweep_ms
            .compare_exchange(prev, now_ms, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let settings = self.ctx.settings_entry();
        let premium_entries = crate::bot::status_entries(&settings, "premiumUsers", &["premium"]);
        let partner_entries =
            crate::bot::status_entries(&settings, "partnerUsers", &["partner", "partnerList"]);

        let mut premium_active = Vec::new();
        let mut premium_expired = Vec::new();
        for v in premium_entries {
            if crate::bot::status_is_active(&v, now_ms) {
                premium_active.push(v);
            } else if let Some(id) = crate::bot::status_id(&v) {
                premium_expired.push(id);
            }
        }
        let mut partner_active = Vec::new();
        let mut partner_expired = Vec::new();
        for v in partner_entries {
            if crate::bot::status_is_active(&v, now_ms) {
                partner_active.push(v);
            } else if let Some(id) = crate::bot::status_id(&v) {
                partner_expired.push(id);
            }
        }

        if premium_expired.is_empty() && partner_expired.is_empty() {
            return;
        }

        let inherited: HashSet<String> = {
            let owners = self
                .identity
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .owners
                .clone();
            let partner_aktif: HashSet<String> = partner_active
                .iter()
                .filter_map(crate::bot::status_id)
                .collect();
            id_inherited(&premium_expired, &partner_expired, &owners, &partner_aktif)
        };

        let untuk_cleanup =
            id_jadibot_untuk_cleanup(&premium_expired, &partner_expired, &inherited);

        let mut mutations = Vec::new();
        if !premium_expired.is_empty() {
            mutations.push(Mutation::SetSetting {
                key: "premiumUsers".into(),
                value: Value::Array(premium_active.clone()),
            });
            for n in premium_expired {
                if inherited.contains(&n) {
                    continue;
                }
                mutations.push(Mutation::SetUser {
                    jid: format!("{n}@s.whatsapp.net"),
                    data: serde_json::json!({"isPremium": false}),
                });
            }
        }
        if !partner_expired.is_empty() {
            mutations.push(Mutation::SetSetting {
                key: "partnerUsers".into(),
                value: Value::Array(partner_active.clone()),
            });
            for n in partner_expired {
                if inherited.contains(&n) {
                    continue;
                }
                mutations.push(Mutation::SetUser {
                    jid: format!("{n}@s.whatsapp.net"),
                    data: serde_json::json!({"isPartner": false}),
                });
            }
        }
        if let Err(e) = self.ctx.apply(&mutations, now_ms) {
            tracing::warn!(
                error = %e,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_EXPIRED_SWEEP_FAILED)
            );
            return;
        }
        self.refresh_identity_premium(premium_active, partner_active);

        if !untuk_cleanup.is_empty()
            && let Some(manager) = self.jadibot.clone()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move {
                if let Err(e) = manager.cleanup_expired(&untuk_cleanup).await {
                    tracing::warn!(
                        error = %e,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_JADIBOT_EXPIRED_FAILED)
                    );
                }
            });
        }
    }

    /// Kuota auto-work untuk fitur yang memang memakainya. Dipanggil per-fitur,
    /// bukan per-pesan — lihat catatan modul.
    ///
    /// `message_id` mengikat keputusan ke satu pesan: panggilan kedua pada
    /// pesan yang sama membaca hasil yang tersimpan, jadi kuota tidak dibakar
    /// dua kali.
    pub fn allow_auto_work(
        &self,
        message_id: &str,
        caller: &Caller,
        key: &str,
        user_energi: Option<i64>,
        now_ms: i64,
    ) -> AutoWorkDecision {
        let slot_key = format!("{}_{}", caller.chat, message_id);
        let mut slot = self.auto_work.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(decision) = slot.decisions.get(&slot_key) {
            return *decision;
        }
        let settings = self.auto_work_settings;
        let decision = {
            let mut limiter = self
                .auto_work_limiter
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            consume_auto_work(&mut limiter, caller, key, &settings, user_energi, now_ms)
        };
        if slot.decisions.len() >= 256 {
            slot.decisions.clear();
        }
        slot.decisions.insert(slot_key, decision);
        decision
    }

    /// JID bot sendiri (PN + LID) — dipakai [`quoted_of`] untuk memutuskan
    /// apakah pesan yang DIKUTIP dikirim bot. Kosong kalau pengirim tidak
    /// memegang `Client` (stub test), dan itu membuat `from_me` selalu false.
    pub(super) fn bot_jids(&self) -> Vec<String> {
        let mut v = Vec::with_capacity(2);
        if let Some(c) = self.sender.client() {
            if let Some(pn) = c.pn() {
                v.push(pn.to_string());
            }
            if let Some(lid) = c.lid() {
                v.push(lid.to_string());
            }
        }
        v
    }

    /// Caller dari `MessageInfo.source`.
    pub fn caller_of(&self, m: &InboundMessage) -> Caller {
        let s = &m.info.source;
        let sender_asli = s.sender.to_string();
        // Grup ber-addressing LID mengirim `sender` sebagai `NNNN@lid` dan
        // menaruh PN asli di `sender_alt`. Roster owner/premium menyimpan PN,
        // jadi deteksi tier wajib mencoba kedua identitas — tanpa itu owner
        // terdeteksi Free di grup LID.
        let sender_alt = s.sender_alt.as_ref().map(|j| j.to_string());
        let alt = sender_alt.as_deref();
        // Saat pesan datang dari LID, plugin dan kunci store memakai PN bila
        // `sender_alt` tersedia.
        let sender = match alt {
            Some(a) if sender_asli.ends_with("@lid") && !a.is_empty() && !a.ends_with("@lid") => {
                a.to_string()
            }
            _ => sender_asli,
        };
        let id = self.identity();
        let from_me = s.is_from_me;
        // Dihitung sekali: dipakai untuk kandidat identitas dan kutipan.
        let bot_jids = self.bot_jids();
        let bot_id = self.bot_id_at();
        // Echo fromMe berbasis LID tanpa `sender_alt` membawa digit LID, bukan
        // nomor bot. Pakai PN bot sendiri supaya plugin yang membaca digit
        // `ctx.sender` (mis. validateOwner) tetap mengenali owner saat nomor
        // owner = nomor bot.
        let sender = if from_me && sender.ends_with("@lid") {
            bot_jids
                .iter()
                .find(|j| !j.ends_with("@lid"))
                .cloned()
                .or_else(|| (!bot_id.ends_with("@lid")).then(|| bot_id.clone()))
                .unwrap_or(sender)
        } else {
            sender
        };
        // JID bot sendiri (PN + LID). Pesan dariMe bisa berbasis LID sementara
        // roster menyimpan PN; kandidat ini membuat isOwner tidak hilang saat
        // nomor owner = nomor bot, tanpa menebak nomor dari `sender_alt`.
        let mut identities: Vec<(String, Option<String>)> =
            Vec::with_capacity(1 + bot_jids.len() + usize::from(from_me));
        identities.push((sender.clone(), alt.map(str::to_string)));
        if from_me {
            for j in bot_jids
                .iter()
                .map(String::as_str)
                .chain(std::iter::once(bot_id.as_str()))
            {
                if !identities.iter().any(|(x, _)| x == j) {
                    identities.push((j.to_string(), None));
                }
            }
        }
        let is_owner = any_identity(&id, &identities, Identity::is_owner_any);
        let is_partner = any_identity(&id, &identities, Identity::is_partner_any);
        let is_premium = any_identity(&id, &identities, Identity::is_premium_any);
        // Media pesan + jalur unduhnya. Pengirim stub (test) tidak punya
        // `Client`, jadi `media_fetch` tetap `None` dan `Ctx` memakai
        // `NoMediaFetch` — `Ctx::media` tetap terisi supaya plugin bisa
        // memeriksa `m.isImage` tanpa sesi WA.
        let (media, media_fetch) = crate::media_fetch::ctx_media(
            self.sender.client(),
            m,
            &self.plugin_src.recent_media_data,
        );
        let jadibot_owner = self.plugin_src.jadibot_owner.as_str();
        let is_jadibot = !jadibot_owner.is_empty();
        let norm_owner = normalisasi_nomor(jadibot_owner);
        let norm_bot = if is_jadibot {
            normalisasi_nomor(&bot_id)
        } else {
            String::new()
        };
        let norm_sender = normalisasi_nomor(&sender);
        let norm_alt = alt.map(normalisasi_nomor);
        let is_bot_controller = is_jadibot
            && !norm_sender.is_empty()
            && (norm_sender == norm_owner
                || norm_sender == norm_bot
                || norm_alt
                    .as_deref()
                    .is_some_and(|a| !a.is_empty() && (a == norm_owner || a == norm_bot)));
        Caller {
            sender: sender.clone(),
            chat: s.chat.to_string(),
            trigger_id: m.info.id.as_str().to_string(),
            command: String::new(),
            is_group: s.is_group,
            is_owner,
            is_partner,
            is_premium,
            is_admin: s.is_group && id.is_admin_any(&sender, alt),
            is_bot_admin: false,
            is_jadibot,
            is_bot_controller,
            from_me,
            push_name: m.info.push_name.clone().into(),
            mentioned: mentioned_jids(m),
            quoted: quoted_of(m, &bot_jids),
            // Diisi setelah roster grup dimuat di `process`.
            roster: GroupRoster::default(),
            sender_raw: s.sender.to_string(),
            media,
            media_fetch,
        }
    }

    /// JID nomor bot untuk gate grup: pakai PN klien bila tersedia, atau
    /// bentuk JID dari `bot_id` tanpa suffix device.
    pub(super) fn bot_id_at(&self) -> String {
        if let Some(pn) = self.sender.client().and_then(|client| client.pn()) {
            return pn.to_string();
        }
        if self.bot_id.contains('@') {
            let tanpa_device = self.bot_id.split(':').next().unwrap_or(&self.bot_id);
            return tanpa_device.to_string();
        }
        let id = self.bot_id.split(':').next().unwrap_or(&self.bot_id);
        format!("{id}@s.whatsapp.net")
    }

    /// Caller untuk rantai proteksi grup, dari flag yang sudah dibaca
    /// [`Pipeline::caller_of`] plus sisa field yang cuma group.rs yang baca.
    ///
    /// `is_bot_admin` diisi dari roster, bukan `false` seperti di
    /// [`Pipeline::caller_of`]: tanpa itu, gate yang butuh menghapus pesan akan
    /// selalu melihat "bot bukan admin" dan membalas `NOT_ADMIN`.
    pub(super) fn group_caller_of(
        &self,
        m: &InboundMessage,
        caller: &Caller,
        body: &str,
        parsed: &oktz_router::ParsedCommand,
        roster: &GroupRoster,
    ) -> GroupCaller {
        let sender = caller.sender.clone();
        // `source.sender` di grup LID berisi LID apa adanya. Jangan baca
        // `contextInfo.participant`: itu penulis pesan yang dikutip, sehingga
        // member yang me-reply pesan admin/bot akan dianggap admin/bot oleh
        // gate.
        let participant = Some(sender.clone());
        GroupCaller {
            sender: sender.clone(),
            participant,
            chat: caller.chat.clone(),
            is_group: caller.is_group,
            // `is_newsletter` — grup tidak punya DialogType newsletter, dan
            // `group_guard` sendiri sudah melewati apa pun yang bukan grup.
            is_newsletter: false,
            is_owner: caller.is_owner,
            is_admin: caller.is_admin || roster.participant_is_admin(&sender),
            is_partner: caller.is_partner,
            is_bot_admin: roster.is_bot_admin,
            from_me: m.info.source.is_from_me,
            is_command: parsed.is_command,
            is_document: wire_type_of(&m.message) == MessageKind::Document.wire_type(),
            is_image: m
                .message
                .get_base_message()
                .image_message
                .as_option()
                .is_some(),
            is_video: m
                .message
                .get_base_message()
                .video_message
                .as_option()
                .is_some(),
            is_gif: m
                .message
                .get_base_message()
                .video_message
                .as_option()
                .and_then(|v| v.gif_playback)
                .unwrap_or(false),
            is_audio: m
                .message
                .get_base_message()
                .audio_message
                .as_option()
                .is_some(),
            is_sticker: m
                .message
                .get_base_message()
                .sticker_message
                .as_option()
                .is_some(),
            message_id: m.info.id.as_str().to_string(),
            push_name: caller.push_name.clone(),
            message_type: wire_type_of(&m.message).to_string(),
            body: body.to_string(),
            mentioned_jid: m
                .message
                .get_base_message()
                .extended_text_message
                .as_option()
                .and_then(|e| e.context_info.as_option())
                .map(|c| c.mentioned_jid.clone())
                .unwrap_or_default(),
            participant_count: roster.participants.len(),
            sw_group_type: sw_group_type_of(&m.message, m.info.meta().is_group_status),
            is_group_targeted: m.group_targeted,
        }
    }

    /// Plugin yang AKAN dipanggil router untuk pesan ini, atau `None` kalau
    /// router akan menolak/menolak diam sebelum dispatch.
    ///
    /// Mengulang langkah 1-4 [`Router::route`] (`oktz-router/src/lib.rs:94-139`)
    /// dengan fungsi yang PERSAMA, jadi hasilnya tidak mungkin beda dari
    /// keputusan router. Semua fungsi itu murni — tanpa I/O, tanpa efek
    /// samping — jadi mengulangnya aman; yang tidak boleh diulang adalah
    /// `handler(c)` di langkah 5, dan itulah yang tidak diulang.
    ///
    /// Mengembalikan `Some` berarti gate 4/5 boleh membakar kuota: state bisa
    /// berubah di antara pengecekan dan dispatch, jadi keputusan akhir tetap
    /// diambil router.
    pub(super) fn dispatch_target(
        &self,
        caller: &mut Caller,
        parsed: &oktz_router::ParsedCommand,
        lookup: impl Fn(&str) -> Option<Arc<PluginEntry>>,
        now_ms: i64,
    ) -> Option<Arc<PluginEntry>> {
        use oktz_router::{mode, permission};
        if !parsed.is_command {
            return None;
        }
        // `caller.command` diisi router di `route` (lib.rs:92); diisi di sini
        // juga supaya `start_cooldown` setelah dispatch memakai nama yang
        // sama dengan yang dilihat gate.
        caller.command = parsed.command.clone();

        // 1. Mode global.
        let overrides = if caller.is_group {
            self.ctx.group_overrides(&caller.chat)
        } else {
            None
        };
        mode::check_mode(caller, &self.ctx.mode_settings(), overrides, now_ms).ok()?;

        let entry = lookup(&parsed.command)?;

        // 2. Permission.
        permission::check(
            caller,
            &self.ctx.user_state(&caller.sender),
            &permission::PermissionInput {
                meta: &entry.meta,
                now_ms,
                capprem: self.ctx.capprem(&entry.meta.name),
                group: if caller.is_group {
                    self.ctx.group_state(&caller.chat)
                } else {
                    None
                },
            },
        )
        .ok()?;

        // 3. botMode per-grup.
        if caller.is_group && !caller.is_owner && !caller.is_admin {
            let bot_mode = self.ctx.group_bot_mode(&caller.chat);
            mode::group_feature_mode(caller, &entry.meta, None, &bot_mode, caller.is_jadibot)
                .ok()?;
        }
        Some(entry)
    }

    /// Satu pesan inbound → satu keputusan → satu pengiriman.
    pub async fn process(&self, m: &InboundMessage, now_ms: i64) -> Result<Outcome, PipelineError> {
        // Pesan tanpa body (stiker, media tanpa caption, wrapper tag-status)
        // tetap harus melewati rantai gate grup: proteksi grup berjalan
        // sebelum pembacaan body, dan gate media/stiker/tag-status tidak butuh
        // teks. Tipe lain tanpa body (reaksi, dll) tetap `NoBody`.
        let body = extract_body(&m.message);
        let mut has_body = body.is_some();
        let mut body = body.unwrap_or_default();
        let body_less_di_grup = m.info.source.is_group
            && (!wire_type_of(&m.message).is_empty()
                || sw_group_type_of(&m.message, m.info.meta().is_group_status).is_some());
        let mut caller = self.caller_of(m);
        // React-to-trigger (🗑 → delete, 👙 → kick): reaksi tidak punya body,
        // jadi command disintesis dari emoji dan pesan target dipasang sebagai
        // quoted. Sisanya jalur command biasa — permission plugin, cooldown,
        // dan energi tetap berlaku persis seperti command ketik.
        let react = if has_body {
            None
        } else {
            react_trigger(m, &self.bot_jids())
        }
        .filter(|r| {
            // Reaksi dari AKUN bot sebelah (utama/jadibot) bukan perintah
            // user, dan 👙 ke pesan bot/pemilik jadibot sebelah tidak
            // dieksekusi di sini — pipeline pemiliknya yang menolak dengan
            // teks. Pemilik jadibot sebagai PEREAKSI tidak dibuang: dia
            // manusia, dan nomornya bisa sama dengan nomor bot utama.
            // Reaksi akun bot sendiri (`from_me`, mode self nomor sendiri)
            // juga tidak pernah dibuang pipeline sendiri, walau ada
            // pipeline lain berakun sama.
            let bot_lain = self.nomor_bot_lain();
            let pereaksi_bot_lain = !caller.from_me
                && bot_lain.iter().any(|n| {
                    sama_nomor(n, &caller.sender)
                        || sama_nomor(n, &m.info.source.sender.to_string())
                });
            let target_terlindungi = r.command == "kick"
                && self
                    .nomor_target_terlindungi_lain()
                    .iter()
                    .any(|n| sama_nomor(n, &r.quoted.sender));
            if pereaksi_bot_lain || target_terlindungi {
                // Buangan filter wajib berjejak: diam tanpa log membuat
                // trigger mati tidak bisa dibedakan dari bug.
                tracing::info!(
                    chat = %crate::observability::redaksi_log(&caller.chat),
                    sender = %crate::observability::redaksi_log(&caller.sender),
                    command = %r.command,
                    pereaksi_bot_lain,
                    target_terlindungi,
                    "react trigger dibuang filter bot sebelah"
                );
            }
            !pereaksi_bot_lain && !target_terlindungi
        });
        // Claim lintas pipeline TIDAK di sini: pipeline yang permission-nya
        // ditolak (mis. jadibot bukan admin grup) tidak boleh mengunci
        // pipeline lain yang sebenarnya bisa eksekusi. Claim diambil di
        // gate dispatch setelah permission/mode terbukti lolos.
        let react_trigger = react.is_some();
        if let Some(r) = react {
            let prefix = self
                .parse_opts
                .prefixes
                .iter()
                .find(|p| !p.is_empty())
                .map(String::as_str)
                .unwrap_or(".");
            body = format!("{prefix}{}", r.command);
            has_body = true;
            caller.quoted = Some(r.quoted);
        }
        let wire = wire_type_of(&m.message);
        let lyric_custom_media = if !has_body && matches!(wire, "imageMessage" | "documentMessage")
        {
            let key = format!("lyric_custom:{}", caller.chat);
            let owner_ok = self
                .plugin_src
                .sessions
                .lock()
                .ok()
                .and_then(|s| s.get(&key).cloned())
                .and_then(|v| v.get("owner").and_then(|o| o.as_str()).map(str::to_string))
                .map(|owner| {
                    let owner_user = owner
                        .split('@')
                        .next()
                        .unwrap_or(&owner)
                        .split(':')
                        .next()
                        .unwrap_or(&owner);
                    let mut candidates = vec![caller.sender.clone()];
                    if let Some(alt) = m.info.source.sender_alt.as_ref() {
                        candidates.push(alt.to_string());
                    }
                    candidates.iter().any(|c| {
                        c.split('@')
                            .next()
                            .unwrap_or(c.as_str())
                            .split(':')
                            .next()
                            .unwrap_or(c.as_str())
                            == owner_user
                    })
                })
                .unwrap_or(false);
            owner_ok
        } else {
            false
        };
        if !has_body && !body_less_di_grup && !lyric_custom_media {
            return Ok(Outcome::NoBody);
        }

        if let Some(manager) = &self.jadibot {
            let jid = self
                .bot_jids()
                .into_iter()
                .next()
                .unwrap_or_else(|| self.bot_id.clone());
            manager.sentuh(&jid);
        }

        self.sweep_expired_status(now_ms);
        self.record_recent_media(m);

        // Pelajari timer disappearing per-chat dari pesan masuk
        // (`m.info.ephemeral_expiration` = `contextInfo.expiration` pesan).
        // Pesan tanpa info timer tidak boleh menimpa nilai yang sudah
        // diketahui (reaksi dll. juga tak membawa expiration); chat baru
        // dianggap tanpa timer (0).
        let timers = self.sender.chat_timers();
        {
            let now = now_ms;
            let mut timers = timers.lock().unwrap_or_else(|e| e.into_inner());
            // Peta memo per-chat; tanpa prune tumbuh satu entri per chat unik
            // selamanya (leak lambat di bot berumur panjang). Prune saat
            // membesar: buang entri yang chat-nya tak mengirim >7 hari — nilai
            // hilang hanya berarti "tanpa timer", sama seperti default.
            if timers.len() >= 4096 {
                timers.retain(|_, (_, terlihat)| now - *terlihat < 86_400_000 * 7);
                if timers.len() >= 4096 {
                    let mut urut: Vec<(String, i64)> =
                        timers.iter().map(|(k, (_, t))| (k.clone(), *t)).collect();
                    urut.sort_unstable_by_key(|(_, t)| *t);
                    for (k, _) in urut.into_iter().take(512) {
                        timers.remove(&k);
                    }
                }
                if timers.capacity() > 4 * timers.len().max(64) {
                    timers.shrink_to_fit();
                }
            }
            match m.ephemeral_expiration {
                Some(exp) => {
                    timers.insert(caller.chat.clone(), (exp, now));
                }
                None => {
                    timers.entry(caller.chat.clone()).or_insert((0, now));
                }
            }
        }

        // Filter replay: history-sync setelah (re)connect kirim pesan lama.
        // Pesan >60s sebelum boot dibuang — perintah lama tidak dieksekusi ulang.
        let boot_ms = self.boot_ms.load(std::sync::atomic::Ordering::Relaxed);
        if boot_ms > 0 && Dedup::is_stale_replay(m.info.timestamp.as_secs(), boot_ms) {
            return Ok(Outcome::Deduped);
        }

        // Dedup: bot, chat, pengirim, dan ID pesan.
        let dedup_key = format!(
            "{}_{}_{}_{}",
            self.bot_id, caller.chat, caller.sender, m.info.id
        );
        if self
            .dedup
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .debounce(&dedup_key, now_ms)
        {
            return Ok(Outcome::Deduped);
        }

        // ponytail: UI log rail (ui.rs, desain khusus Rust) — pesan masuk
        // dicetak di sini (setelah dedup/replay) supaya pesan lama & duplikat
        // tidak dobel. Status ✓/✕ menyusul di titik kirim.
        let parsed = parse_command(&body, &self.parse_opts);
        let ui_t0 = Instant::now();
        let tipe = tipe_chat_untuk(caller.is_group, &caller.chat);
        let balasan =
            context_info_of(&m.message).is_some_and(|ci| ci.quoted_message.as_option().is_some());
        let isi = isi_log(parsed.is_command, &body);
        let nama_tampil = if caller.push_name.is_empty() {
            ui::nomor(&caller.sender)
        } else {
            caller.push_name.clone()
        };
        let id = caller
            .sender
            .split(['@', ':'])
            .next()
            .unwrap_or(&caller.sender);
        ui::pesan_masuk(
            chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0).unwrap_or_default(),
            tipe,
            &nama_tampil,
            id,
            balasan,
            isi,
        );

        // Semua pesan ber-body mendapat +15 EXP sebelum gate apa pun.
        // Notifikasi level-up memakai teks. Reaksi pemicu dikecualikan:
        // cabut-pasang reaksi tidak boleh jadi ladang EXP.
        if !react_trigger {
            self.tambah_exp_pesan(m, &caller, &body).await;
        }

        // Roster dimuat SEBELUM gate grup supaya `isBotAdmin` (yang menentukan
        // boleh/tidaknya bot menghapus pesan) benar, dan supaya plugin pertama
        // yang jalan melihat `Ctx` lengkap. Router tidak punya Client maupun
        // store.
        let roster = self.roster_of(&caller.chat, caller.is_group).await;

        // Admin grup berasal dari metadata grup, bukan dari identity global.
        // Samakan di sini supaya plugin `is_admin` bisa jalan untuk admin grup
        // sungguhan.
        if caller.is_group {
            // Grup LID: `sender` bisa `NNNN@lid` sementara `participants[].jid`
            // memakai PN — coba juga `sender_alt` (wacore `messages.rs:1110-1123`).
            // Kebalikannya juga wajib: `caller.sender` sudah diganti PN dari
            // `sender_alt`, sementara roster bisa hanya menyimpan LID tanpa
            // `_pn`; tanpa sender mentah, admin grup asli ditolak diam.
            let sender_alt = m.info.source.sender_alt.as_ref().map(|j| j.to_string());
            caller.is_admin = caller.is_admin
                || roster.participant_is_admin(&caller.sender)
                || roster.participant_is_admin(&m.info.source.sender.to_string())
                || sender_alt
                    .as_deref()
                    .map(|a| roster.participant_is_admin(a))
                    .unwrap_or(false)
                // Pereaksi/pengirim akun bot sendiri (mode self, nomor
                // sendiri): status admin grupnya adalah status bot itu.
                || (caller.from_me && roster.is_bot_admin);
            caller.is_bot_admin = roster.is_bot_admin;
            // Roster yang sama untuk permission dan plugin: plugin tidak
            // membaca ulang cache yang bisa tereviksi di tengah jalan.
            caller.roster = (*roster).clone();
        }

        // --- Gate 1: rantai proteksi grup -----------------------------------
        // Dijalankan untuk setiap pesan grup, sebelum command apa pun. Ini
        // yang membuat `DeleteAndStop` masuk akal: pesan sudah hilang dari
        // grup sebelum plugin pernah melihatnya. Trigger reaksi dikecualikan:
        // body sintesisnya bukan teks user, jadi antispam/slowmode/anticustom
        // tidak boleh menghukum pereaksi; permission plugin tetap di router.
        if caller.is_group && !react_trigger {
            let entry_aktif = self
                .ctx
                .group_with(&caller.chat, pipeline_gate::group_has_active_gates);
            if entry_aktif {
                let entry = self.ctx.group_entry(&caller.chat);
                let settings = pipeline_gate::group_settings_from(&entry);
                let spam_settings = pipeline_gate::group_spam_settings_from(&entry);
                if pipeline_gate::group_spam_eligible(&caller, &settings) {
                    let spam_key = format!("{}_{}", caller.chat, caller.sender);
                    if let Some(action) =
                        self.gates
                            .group_spam_action(&spam_key, &spam_settings, now_ms)
                    {
                        self.execute_group_spam(action, m, &caller, &roster, &spam_key)
                            .await;
                    }
                }
                let env = GateEnv {
                    bot_number: self.bot_id_at(),
                    bot_lid: self
                        .sender
                        .client()
                        .and_then(|client| client.lid())
                        .map(|lid| lid.to_string()),
                    self_mode: self.ctx.mode_settings().mode.eq_ignore_ascii_case("self"),
                    metadata_available: !roster.is_empty(),
                    bot_admin: roster.is_bot_admin,
                    participants: pipeline_gate::participants_from(&roster),
                    now_ms,
                    lang: entry
                        .get("lang")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(oktz_core::i18n::default_lang),
                };
                let gcaller = self.group_caller_of(m, &caller, &body, &parsed, &roster);
                let slow_key = format!("{}_{}", caller.chat, caller.sender);
                let input = group::GateInput {
                    caller: &gcaller,
                    settings: &settings,
                    env: &env,
                    last_message_ms: self.gates.last_message_ms(&slow_key),
                };
                let (decision, record, matched_gate) = self
                    .group_guard
                    .get_or_init(group::default_gate_chain)
                    .run_with_record_gate(&input);
                // Simpan waktu pesan terakhir hanya saat rantai lolos.
                if record {
                    self.gates.record_message(&slow_key, now_ms);
                }
                let anti_on = settings.antilink.as_deref() == Some("on")
                    || settings.antilinkgc.as_deref() == Some("on")
                    || settings.antilinkall.as_deref() == Some("on")
                    || settings.antitagsw.as_deref() == Some("on")
                    || settings.antiswgc.as_deref() == Some("on")
                    || settings.antispr.as_deref() == Some("on");
                let watermark = (anti_on || matched_gate == Some("antispr"))
                    .then(|| group::detect_hidden_watermark(&gcaller.body))
                    .unwrap_or(false);
                if !matches!(decision, group::Decision::Allow) {
                    if matched_gate == Some("antispr") {
                        let reason = if gcaller.is_group_targeted && watermark {
                            "targeted+watermark"
                        } else if gcaller.is_group_targeted {
                            "targeted"
                        } else {
                            "watermark"
                        };
                        tracing::info!(
                            chat = %caller.chat,
                            sender = %caller.sender,
                            id = %m.info.id,
                            reason,
                            "{}",
                            i18n::log_fill(
                                i18n_log::PIPELINE_ANTISPR_DETECTED,
                                &[
                                    ("chat", caller.chat.as_str()),
                                    ("sender", caller.sender.as_str()),
                                    ("id", m.info.id.as_str()),
                                    ("reason", reason),
                                ]
                            )
                        );
                    }
                    return self
                        .execute_group_decision_gate(decision, m, &caller, &roster, matched_gate)
                        .await;
                }
                if settings.antispr.as_deref() == Some("on")
                    && (gcaller.is_group_targeted || watermark)
                {
                    let reason = if gcaller.is_owner || gcaller.from_me {
                        "owner_or_self"
                    } else if !env.metadata_available {
                        "metadata_unavailable"
                    } else if !roster.is_bot_admin {
                        "bot_not_admin"
                    } else {
                        "not_eligible"
                    };
                    tracing::info!(
                        chat = %caller.chat,
                        sender = %caller.sender,
                        id = %m.info.id,
                        reason,
                        "{}",
                        i18n::log_fill(
                            i18n_log::PIPELINE_ANTISPR_SKIPPED,
                            &[
                                ("chat", caller.chat.as_str()),
                                ("sender", caller.sender.as_str()),
                                ("id", m.info.id.as_str()),
                                ("reason", reason),
                            ]
                        )
                    );
                }
                // Diagnostik lapangan: gate anti grup menyala tapi pesan lolos tanpa
                // aksi. Membedakan setting mati / metadata gagal / bot bukan admin.
                if anti_on {
                    tracing::debug!(
                        chat = %caller.chat,
                        sender = %caller.sender,
                        metadata_available = env.metadata_available,
                        bot_admin = env.bot_admin,
                        is_bot_admin = gcaller.is_bot_admin,
                        sender_admin = gcaller.is_admin,
                        self_mode = env.self_mode,
                        antilink = ?settings.antilink,
                        antilinkgc = ?settings.antilinkgc,
                        antilinkall = ?settings.antilinkall,
                        antitagsw = ?settings.antitagsw,
                        antiswgc = ?settings.antiswgc,
                        antispr = ?settings.antispr,
                        is_owner = gcaller.is_owner,
                        from_me = gcaller.from_me,
                        group_targeted = gcaller.is_group_targeted,
                        watermark,
                        body = %gcaller.body,
                        "gate anti grup: pesan lolos tanpa aksi (Allow)"
                    );
                }
            }
        }

        // Body-less hanya lolos sejauh rantai gate; tanpa gate yang memutus,
        // perlakuannya tetap `NoBody` seperti sebelumnya.
        if !has_body && !lyric_custom_media {
            return Ok(Outcome::NoBody);
        }

        let lookup = |cmd: &str| {
            let real = (self.plugin_lookup)(cmd)?;
            // Kunci hanya selama lookup cache; TIDAK dipegang lintas
            // pemanggilan handler, jadi dua pesan paralel tidak saling blokir.
            Some(
                self.wrapped
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_or_insert(&real, &self.plugin_src),
            )
        };

        // --- Entry point kedua: answer handler -----------------------------
        // Answer handler dipanggil untuk jawaban main yang bukan command, jadi
        // router biasa tidak melihatnya. Setiap answer handler memutuskan
        // sendiri dan mengembalikan `None` kalau tidak ada sesi aktif.
        //
        // `ponytail:` kalau nanti sesi game punya store sendiri, pindahkan
        // penjaga ini ke `if session_ada(&caller.chat)` supaya jalur non-game
        // tidak pernah menyentuh rantai ini.
        if !parsed.is_command {
            let router = Router::new(&*self.ctx, self.parse_opts.clone(), now_ms);
            let src = self.plugin_src.clone();
            if let Some(reply) = router
                .answer_with(&caller, &body, move |c| src.fill_answer(c))
                .await
            {
                let (reply, mutations) = reply.into_parts();
                if !mutations.is_empty() {
                    if let Err(e) = self.ctx.apply_async(&mutations, now_ms).await {
                        tracing::error!(
                            error = %e,
                            chat = %crate::observability::redaksi_log(&caller.chat),
                            sender = %crate::observability::redaksi_log(&caller.sender),
                            mutations = mutations.len(),
                            "{}",
                            i18n::log_text(i18n_log::PIPELINE_MUTATION_ANSWER_FAILED)
                        );
                        ui::status_kirim(
                            chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0)
                                .unwrap_or_default(),
                            false,
                            &nama_tampil,
                            ui_t0.elapsed().as_secs_f64() * 1000.0,
                            Some(&i18n::log_text(i18n_log::PIPELINE_STORE_SAVE_FAILED)),
                        );
                        return Ok(Outcome::StoreWriteFailed);
                    }
                    self.refresh_identity_after_mutations(&mutations);
                }
                let mut target = reply_target(m, &caller.sender);
                let key = message_key_of(m);
                target.bot_participant = self
                    .sender
                    .bot_addressing_jid(&caller.chat)
                    .await
                    .ok()
                    .filter(|j| !j.is_empty());
                let media_bytes = reply_media_bytes(&reply);
                let hasil = self
                    .deliver_reply(&caller.chat, &reply, &mut target, &key)
                    .await;
                drop(reply);
                purge_after_large_reply(media_bytes);
                let terkirim = hasil?;
                if terkirim {
                    // ponytail: jawaban game/main non-command tetap kirim bot → ✓
                    ui::status_kirim(
                        chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0)
                            .unwrap_or_default(),
                        true,
                        &nama_tampil,
                        ui_t0.elapsed().as_secs_f64() * 1000.0,
                        None,
                    );
                }
                return Ok(Outcome::Sent);
            }
        }

        // --- Gate 2: rate limiter spam --------------------------------------
        // Hanya untuk command; answer handler sudah selesai di atas. Hanya
        // untuk yang bukan owner/premium — dicek di `is_spamming`. Trigger
        // reaksi tidak mengonsumsi poin spam command.
        if parsed.is_command && !react_trigger {
            let spam_key = format!("{}_{}", self.bot_id, caller.sender);
            if is_spamming(
                &mut self.spam.lock().unwrap_or_else(|e| e.into_inner()),
                &caller,
                &spam_key,
                now_ms,
                self.anti_spam_enabled,
            ) {
                return Ok(Outcome::SpamBlocked);
            }
        }

        // --- Gate 3: kuota auto-work + `AutoWorkGuard` ----------------------
        // Gate-nya dibakar per-fitur yang memakainya, bukan per-pesan: auto-AI,
        // CAI chat, auto-download, auto-join, transkripsi, dan smart trigger.
        // Membakarnya per-pesan akan menguras kuota orang yang cuma mengetik
        // `/menu`. Yang dijaga di sini adalah memoization-nya: satu pesan tidak
        // boleh membakar kuota lebih dari sekali — itu yang
        // [`Pipeline::allow_auto_work`] jamin.
        //
        // --- Gate 4 + 5: cooldown lalu energi, hanya untuk pesan yang akan
        // benar-benar dispatch -------------------------------------------
        // `Router::route` menyatukan permission dan pemanggilan handler. Gate
        // 4/5 butuh `meta` plugin, jadi keduanya hanya jalan setelah router
        // menyatakan pesan ini layak — kalau tidak, user yang permission-nya
        // ditolak akan tetap kehilangan energi dan cooldown-nya dibakar untuk
        // command yang tidak pernah dieksekusi.
        // ------------------------------------------------------------------------
        let mut cooldown_key: Option<(String, u32)> = None;
        let mut command_permit: Option<pipeline_gate::CommandPermit<'_>> = None;
        let mut prefetched: Option<Arc<PluginEntry>> = None;
        let mut reaksi_dimulai = false;
        if let Some(entry) = self.dispatch_target(&mut caller, &parsed, lookup, now_ms) {
            let meta = &entry.meta;
            // Delete pesan orang lain hanya bisa dieksekusi pipeline yang
            // botnya admin (meta delete tidak mensyaratkan bot-admin,
            // plugin yang menolak). Pipeline bukan-admin tidak boleh
            // mengambil claim/cooldown: pipeline sebelah yang botnya
            // admin harus tetap bisa eksekusi reaksi yang sama.
            if react_trigger && meta.name == "delete" && !caller.is_bot_admin {
                let bisa_sendiri = caller.quoted.as_ref().is_some_and(|q| {
                    q.from_me
                        || sama_nomor(&q.sender, &caller.sender)
                        || sama_nomor(&q.sender, &m.info.source.sender.to_string())
                });
                // Pipeline tunggal tidak ada yang dicuri claim-nya:
                // dispatch seperti biasa supaya plugin membalas
                // BOT_NOT_ADMIN, bukan diam.
                if !bisa_sendiri && !self.nomor_bot_lain().is_empty() {
                    tracing::warn!(
                        chat = %crate::observability::redaksi_log(&caller.chat),
                        sender = %crate::observability::redaksi_log(&caller.sender),
                        "react trigger delete dilewati: bot bukan admin grup"
                    );
                    return Ok(Outcome::Denied);
                }
            }
            // Nama plugin, bukan command yang diketik user, jadi alias menulis
            // cooldown yang sama.
            let cmd_key = meta.name.as_str();
            let Some(permit) = self
                .gates
                .begin_command(&caller, cmd_key, meta.cooldown, now_ms)
            else {
                // Reaksi status ke stanza reaksi tidak terlihat; trigger
                // reaksi yang ditolak diam saja.
                if react_trigger {
                    tracing::warn!(
                        chat = %crate::observability::redaksi_log(&caller.chat),
                        command = %meta.name,
                        "react trigger kena cooldown, tidak dieksekusi"
                    );
                }
                if !react_trigger {
                    self.kirim_reaksi_status(&caller.chat, &message_key_of(m), REAKSI_LIMIT)
                        .await;
                }
                return Ok(Outcome::CooldownBlocked);
            };
            command_permit = Some(permit);
            cooldown_key = Some((meta.name.clone(), meta.cooldown));

            // Setting store menang atas config untuk saklar energi global.
            let mut energi = self.energi_settings;
            energi.enabled = resolve_energi_enabled(
                self.ctx.energi_enabled_setting(),
                self.energi_settings.enabled,
            );
            let overrides = self.cap_energi_overrides();
            // Claim trigger reaksi diambil PALING AKHIR, setelah
            // permission/mode, kelayakan delete, cooldown, dan energi
            // terbukti lolos di pipeline ini. Pipeline yang gagal di
            // salah satu gate itu tidak boleh mengunci pipeline sebelah
            // yang sebenarnya bisa eksekusi selama TTL claim.
            if react_trigger && !self.energi_boleh(&caller, meta, &energi, &overrides) {
                tracing::warn!(
                    chat = %crate::observability::redaksi_log(&caller.chat),
                    command = %meta.name,
                    "react trigger energi habis, tidak dieksekusi"
                );
                return Ok(Outcome::EnergiDenied);
            }
            if react_trigger
                && !klaim_react_trigger(
                    // Kunci tanpa pereaksi: satu target satu eksekusi,
                    // dan bentuk LID/PN pereaksi yang beda antar pipeline
                    // tidak menghasilkan claim ganda.
                    &format!(
                        "{}|{}|{}",
                        caller.chat,
                        meta.name,
                        caller.quoted.as_ref().map(|q| q.id.as_str()).unwrap_or("")
                    ),
                    now_ms,
                )
            {
                tracing::info!(
                    chat = %crate::observability::redaksi_log(&caller.chat),
                    command = %meta.name,
                    "react trigger sudah diklaim pipeline lain"
                );
                return Ok(Outcome::Denied);
            }
            let energy = self.charge_energi_store(&caller, meta, &energi, &overrides);
            if !energy.allowed {
                if react_trigger {
                    tracing::warn!(
                        chat = %crate::observability::redaksi_log(&caller.chat),
                        command = %meta.name,
                        "react trigger energi habis, tidak dieksekusi"
                    );
                    return Ok(Outcome::EnergiDenied);
                }
                self.kirim_reaksi_status(&caller.chat, &message_key_of(m), REAKSI_LIMIT)
                    .await;
                let teks = oktz_core::i18n::text(
                    &self.ctx.lang_for(&caller.chat),
                    oktz_core::i18n::keys::SYS_ENERGI_DENIED,
                );
                let reply = Reply::text(&*teks);
                let target = reply_target(m, &caller.sender);
                if let Some(rendered) = self.render_with_reply_variant(&reply, &target)? {
                    self.deliver(&caller.chat, rendered).await?;
                }
                return Ok(Outcome::EnergiDenied);
            }

            if !react_trigger {
                self.kirim_reaksi_status(&caller.chat, &message_key_of(m), REAKSI_PROSES)
                    .await;
                reaksi_dimulai = true;
            }

            // Composing sebelum plugin jalan. Setting store menang; tanpa
            // setting, default `true`.
            if !react_trigger && self.ctx.setting("autoTyping").as_bool().unwrap_or(true) {
                let chat = caller.chat.clone();
                let _ = self
                    .sock_block(move |s| s.presence("composing", &chat))
                    .await;
            }
            prefetched = Some(Arc::clone(&entry));
        }

        {
            // `&*self.ctx`: trait-nya diimplementasikan untuk `StoreContext`, bukan
            // `Arc<StoreContext>` — Arc cuma dipakai supaya bisa dipegang wrapper.
            let router = Router::new(&*self.ctx, self.parse_opts.clone(), now_ms);
            let decision = router
                .route_parsed_with(&mut caller, &parsed, prefetched, lookup)
                .await;
            // Baca+reset tanda panik plugin — jendela antar route sempit,
            // salah label ✕ hanya kosmetik (lihat ponytail di PLUGIN_GAGAL).
            let plugin_gagal = PLUGIN_GAGAL.swap(false, std::sync::atomic::Ordering::Relaxed);
            // Trigger reaksi yang ditolak permission/mode diam saja: member
            // biasa yang iseng react 🗑/👙 tidak boleh memancing bot
            // mengirim teks penolakan ke grup. Owner dikecualikan: dia yang
            // mengoperasikan bot, penolakan untuknya harus terlihat.
            if react_trigger && !caller.is_owner && !matches!(decision, Decision::Handled(_)) {
                // Diam di grup, tapi alasan wajib terlihat di log panel:
                // tanpa ini trigger yang tidak eksekusi tidak bisa dibedakan
                // dari bug.
                tracing::warn!(
                    chat = %crate::observability::redaksi_log(&caller.chat),
                    sender = %crate::observability::redaksi_log(&caller.sender),
                    command = %caller.command,
                    is_owner = caller.is_owner,
                    is_admin = caller.is_admin,
                    is_bot_admin = caller.is_bot_admin,
                    decision = ?decision,
                    "react trigger ditolak, tidak dieksekusi"
                );
                return Ok(Outcome::Denied);
            }
            let reply = decision_to_reply_lang(&decision, &self.ctx.lang_for(&caller.chat));

            // --- Tulis mutasi SEBELUM balasan dikirim --------------------
            // Pada saat user membaca "✅ tersimpan", data harus sudah di disk.
            // Kalau urutannya dibalik, user bisa melihat konfirmasi untuk
            // data yang hilang kalau proses mati di antaranya.
            //
            // Kegagalan TIDAK ditelan: teks balasan plugin hampir selalu
            // mengklaim berhasil ("PRODUK DITAMBAHKAN", "TERSIMPAN"), jadi
            // mengirim pesan itu tanpa data = berbohong ke user. Yang
            // dilakukan: log error dengan konteks penuh dan JANGAN kirim
            // balasan yang menyesatkan. Pesan berikutnya dari user yang
            // sama akan membaca store apa adanya, jadi tidak ada state
            // setengah jadi.
            let (reply, mutations) = reply.into_parts();
            let key = message_key_of(m);
            if !mutations.is_empty() {
                let plugin = match &decision {
                    Decision::Handled(_) => caller.command.clone(),
                    _ => "<router>".to_string(),
                };
                if let Err(e) = self.ctx.apply_async(&mutations, now_ms).await {
                    tracing::error!(
                        error = %e,
                        plugin = %plugin,
                        chat = %caller.chat,
                        sender = %caller.sender,
                        mutations = mutations.len(),
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_MUTATION_PLUGIN_FAILED)
                    );
                    // ponytail: mutasi gagal + balasan dibatalkan = error, tampil ✕
                    ui::status_kirim(
                        chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0)
                            .unwrap_or_default(),
                        false,
                        &nama_tampil,
                        ui_t0.elapsed().as_secs_f64() * 1000.0,
                        Some(&i18n::log_text(i18n_log::PIPELINE_STORE_SAVE_FAILED)),
                    );
                    if reaksi_dimulai {
                        self.kirim_reaksi_status(&caller.chat, &key, REAKSI_SELESAI)
                            .await;
                    }
                    return Ok(Outcome::StoreWriteFailed);
                }
                // Daftar premium/partner berubah → identity langsung di-refresh,
                // supaya `.addpremium` berlaku pada pesan berikutnya tanpa restart.
                self.refresh_identity_after_mutations(&mutations);
            }

            let mut target = reply_target(m, &caller.sender);
            if react_trigger {
                // Jangan quote stanza reaksi: tidak terlihat di klien dan
                // render varian bisa menempelkan kutipan aneh.
                target.quote = None;
                target.trigger_message = None;
            }
            let reply = buang_reaksi(reply);
            // `Reply::Sequence`/`Reply::Reaction` bersarang dikirim berurutan
            // oleh satu jalur rekursif; balasan lain tetap satu render + satu
            // kirim. Mutasi sudah ditulis di atas, jadi tiap elemen boleh
            // langsung dikirim. Kegagalan di tengah menghentikan sisa elemen.
            //
            // `bot_addressing_jid` di-resolve SEKALI di sini: yang dikutip oleh
            // `Reply::TextQuotedPrevious` adalah kiriman bot sendiri, jadi
            // `participant` kutipannya harus jid bot, bukan pengirim pemicu.
            target.bot_participant = self
                .sender
                .bot_addressing_jid(&caller.chat)
                .await
                .ok()
                .filter(|j| !j.is_empty());

            let media_bytes = reply_media_bytes(&reply);
            let ordered = is_ordered(&reply);
            let hasil = self
                .deliver_reply(&caller.chat, &reply, &mut target, &key)
                .await;
            // Video lyric (sampai 15 MiB) hidup di Reply sampai titik ini;
            // drop dulu, baru purge supaya halamannya benar-benar bebas.
            drop(reply);
            purge_after_large_reply(media_bytes);
            let terkirim = match hasil {
                Ok(v) => v,
                Err(e) => {
                    if reaksi_dimulai {
                        self.kirim_reaksi_status(&caller.chat, &key, REAKSI_SELESAI)
                            .await;
                    }
                    self.proses.aktifkan();
                    return Err(e);
                }
            };
            self.proses.aktifkan();
            if reaksi_dimulai {
                self.kirim_reaksi_status(&caller.chat, &key, REAKSI_SELESAI)
                    .await;
            }

            // ponytail: status kirim — ✓ normal, ✕ kalau plugin panik.
            // Chat tanpa balasan (Reply::None) sengaja tak ber-tanda.
            if terkirim {
                ui::status_kirim(
                    chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0)
                        .unwrap_or_default(),
                    !plugin_gagal,
                    &nama_tampil,
                    ui_t0.elapsed().as_secs_f64() * 1000.0,
                    plugin_gagal.then_some("plugin: error"),
                );
            }

            // Paused setelah plugin selesai.
            let chat = caller.chat.clone();
            let _ = self.sock_block(move |s| s.presence("paused", &chat)).await;

            // Cooldown baru mulai setelah handler selesai, jadi command yang
            // gagal di tengah tidak membekukan cooldown.
            if let Some(permit) = command_permit.take()
                && matches!(decision, Decision::Handled(_))
                && let Some((_name, secs)) = cooldown_key
            {
                permit.finish(secs, now_ms);
            }

            if !terkirim && !ordered {
                // `Reply::None`: `DeniedMode::Silent`, `SelfGroup`, `NoPlugin`,
                // `NotACommand`, atau `Reply::None` dari plugin — semua sengaja diam.
                return Ok(if matches!(decision, Decision::Handled(_)) {
                    Outcome::Sent
                } else {
                    Outcome::NotACommand
                });
            }
            Ok(if matches!(decision, Decision::Handled(_)) {
                Outcome::Sent
            } else {
                Outcome::Denied
            })
        }
    }

    /// Kirim pesan error ke user, lalu dirender lewat jalur replyVariant yang
    /// sama dengan balasan sukses.
    ///
    /// Error saat mengirim error dibiarkan jadi log (tidak rekursif): yang
    /// penting user tahu command-nya gagal, kalau jaringan mati ya log.
    pub(super) async fn kirim_pesan_error(&self, m: &InboundMessage, err: &PipelineError) {
        let caller = self.caller_of(m);
        // ponytail: error pipeline (media/kirim) selalu ✕ di UI, meski pesan
        // "kendala"-nya sendiri terkirim ke user.
        ui::status_kirim(
            chrono::DateTime::from_timestamp(m.info.timestamp.as_secs(), 0).unwrap_or_default(),
            false,
            &if caller.push_name.is_empty() {
                ui::nomor(&caller.sender)
            } else {
                caller.push_name.clone()
            },
            0.0,
            Some(err.to_string().as_str()),
        );
        let body = extract_body(&m.message).unwrap_or_default();
        let parsed = parse_command(&body, &self.parse_opts);
        // Prefix yang benar-benar di-match oleh parse (bisa prefix kedua, mis.
        // `!`), bukan selalu `prefixes[0]`.
        let prefix = if parsed.is_command && !parsed.prefix.is_empty() {
            parsed.prefix.clone()
        } else {
            self.parse_opts
                .prefixes
                .first()
                .cloned()
                .unwrap_or_else(|| ".".into())
        };
        let command = if parsed.command.is_empty() {
            preview_command(&body)
        } else {
            parsed.command
        };
        let push_name = if caller.push_name.is_empty() {
            "User".to_string()
        } else {
            caller.push_name.clone()
        };
        let lang = self.ctx.lang_for(&caller.chat);
        let config = &self.plugin_src.config;
        let tpl = if !config.error_template.is_empty()
            && lang == oktz_core::i18n::normalize_lang(&config.lang)
        {
            std::sync::Arc::from(config.error_template.as_str())
        } else {
            oktz_core::i18n::text(&lang, oktz_core::i18n::keys::SYS_ERROR_TEMPLATE)
        };
        let text = oktz_core::i18n::fill(
            &tpl,
            &[
                ("prefix", &prefix),
                ("command", &command),
                ("pushName", &push_name),
            ],
        );
        let reply = Reply::text(text);
        let target = reply_target(m, &caller.sender);
        match self.render_with_reply_variant(&reply, &target) {
            Ok(Some(rendered)) => {
                if let Err(e2) = self.deliver(&caller.chat, rendered).await {
                    tracing::error!(
                        error = %e2,
                        cause = %err,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_ERROR_SEND_FAILED)
                    );
                }
            }
            Ok(None) => {}
            Err(e2) => tracing::error!(
                error = %e2,
                cause = %err,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_ERROR_RENDER_FAILED)
            ),
        }
    }

    pub(super) async fn tidur(&self, ms: u64) {
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
    }

    /// Panggil `Sock` sinkron dari konteks async tanpa menahan worker tokio.
    ///
    /// Handler plugin sudah jalan di thread blocking (router); pipeline ikut
    /// lewat `spawn_blocking` supaya `Sock` yang memakai `crate::bridge::blokir`
    /// aman di runtime current-thread (1 vCPU). Tanpa ini `block_in_place`
    /// panic di sana.
    pub(super) async fn sock_block<T, F>(&self, f: F) -> Result<T, oktz_plugin_api::SockError>
    where
        F: FnOnce(&dyn Sock) -> Result<T, oktz_plugin_api::SockError> + Send + 'static,
        T: Send + 'static,
    {
        let sock = self.plugin_src.sock.clone();
        match tokio::task::spawn_blocking(move || f(&*sock)).await {
            Ok(r) => r,
            Err(e) => Err(oktz_plugin_api::SockError::baru(i18n::log_fill(
                i18n_log::PIPELINE_SOCK_TASK_FAILED,
                &[("error", &e.to_string())],
            ))),
        }
    }
}

/// Kata command untuk pesan error — dari body mentah (parsed.command bisa
/// kosong kalau parse gagal).
pub(super) fn preview_command(body: &str) -> String {
    body.split_whitespace()
        .next()
        .map(|w| {
            w.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '/')
                .to_string()
        })
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| "?".into())
}
