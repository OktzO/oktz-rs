//! EXP dan delta energi pending.

use super::*;

impl Pipeline {
    /// Override biaya energi per plugin dari `settings.capenergi`. Dibaca
    /// per-pesan supaya perubahan dari panel langsung berlaku.
    pub(super) fn cap_energi_overrides(&self) -> HashMap<String, i64> {
        self.ctx.energy_overrides()
    }

    fn energi_efektif(stored: Option<i64>, tier: i64, pending: EnergyPending) -> i64 {
        if stored == Some(UNLIMITED) || tier == UNLIMITED {
            UNLIMITED
        } else {
            stored
                .unwrap_or(pending.fallback)
                .saturating_add(pending.delta)
                .max(0)
        }
    }

    /// Cek energi tanpa memotong. React-to-trigger memakainya sebelum
    /// claim lintas pipeline: pipeline yang energinya habis tidak boleh
    /// mengunci pipeline lain yang bisa eksekusi.
    pub(super) fn energi_boleh(
        &self,
        caller: &Caller,
        meta: &oktz_plugin_api::PluginMeta,
        settings: &EnergiSettings,
        overrides: &HashMap<String, i64>,
    ) -> bool {
        let stored = self.ctx.user_energi(&caller.sender);
        let tier = settings.tier_for(caller);
        let pending = self
            .energi_pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&caller.sender)
            .copied()
            .unwrap_or(EnergyPending {
                delta: 0,
                fallback: tier,
            });
        let effective = Self::energi_efektif(stored, tier, pending);
        let mut txn = EnergyTxn {
            current: Some(effective),
            next: None,
        };
        charge_energi(&mut txn, caller, meta, settings, overrides).allowed
    }

    pub(super) fn charge_energi_store(
        &self,
        caller: &Caller,
        meta: &oktz_plugin_api::PluginMeta,
        settings: &EnergiSettings,
        overrides: &HashMap<String, i64>,
    ) -> EnergiDecision {
        let stored = self.ctx.user_energi(&caller.sender);
        let tier = settings.tier_for(caller);
        let mut pending_map = self
            .energi_pending
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let pending = pending_map
            .get(&caller.sender)
            .copied()
            .unwrap_or(EnergyPending {
                delta: 0,
                fallback: tier,
            });
        let effective = Self::energi_efektif(stored, tier, pending);
        let mut txn = EnergyTxn {
            current: Some(effective),
            next: None,
        };
        let decision = charge_energi(&mut txn, caller, meta, settings, overrides);
        if normalize_user_key(&caller.sender).is_none() {
            return decision;
        }
        let next = txn.next.unwrap_or(effective);
        if next != effective {
            if pending_map.len() >= 4_096
                && !pending_map.contains_key(&caller.sender)
                && let Some(k) = pending_map.keys().next().cloned()
            {
                pending_map.remove(&k);
            }
            pending_map.insert(
                caller.sender.clone(),
                EnergyPending {
                    delta: pending.delta.saturating_add(next - effective),
                    fallback: tier,
                },
            );
            drop(pending_map);
            self.exp_notify.notify_one();
        }
        self.gates.set_energy(&caller.sender, next);
        decision
    }

    /// +15 EXP per pesan ber-body, sebelum gate apa pun. Level naik → tulis
    /// stat rpg, notifikasi teks kecuali `levelupNotif` bernilai `false` di
    /// `user.settings`.
    pub(super) async fn tambah_exp_pesan(&self, m: &InboundMessage, caller: &Caller, body: &str) {
        if body.is_empty() || normalize_user_key(&caller.sender).is_none() {
            return;
        }
        const EXP_PER_MESSAGE: i64 = 15;
        const EXP_PER_LEVEL: i64 = 10_000;
        const MAX_EXP: i64 = 9_000_000_000;

        // Defer: exp per-pesan jangan tulis store langsung — tulis per-pesan
        // berarti churn transaksi/alokasi untuk tiap pesan. Tunda di buffer,
        // `flush_exp` menuliskannya sekali; tulisnya write-behind 15 dtk.
        let calculate_level = |exp: i64| exp.div_euclid(EXP_PER_LEVEL) + 1;
        let (old_level, new_level) = {
            let mut g = self.exp_pending.lock().unwrap_or_else(|e| e.into_inner());
            let base = self.exp_dari_buffer(&g, &caller.sender);
            if base == -1 {
                return;
            }
            let new_exp = (base + EXP_PER_MESSAGE).clamp(0, MAX_EXP);
            let old_level = calculate_level(base);
            let new_level = calculate_level(new_exp);
            if g.contains_key(&caller.sender) || g.len() < Self::EXP_PENDING_MAX {
                let delta = g
                    .get(&caller.sender)
                    .map_or(EXP_PER_MESSAGE, |v| v.0.saturating_add(EXP_PER_MESSAGE));
                g.insert(caller.sender.clone(), (delta, old_level, new_level));
                self.exp_notify.notify_one();
            }
            (old_level, new_level)
        };
        if new_level > old_level {
            let user = self.ctx.user_entry(&caller.sender);
            self.kirim_notif_levelup(m, caller, &user, new_level).await;
        }
    }

    pub(super) fn simpan_ulang_exp(
        g: &mut HashMap<String, (i64, i64, i64)>,
        jid: String,
        delta: i64,
        maks: usize,
    ) {
        if let Some(v) = g.get_mut(&jid) {
            v.0 = v.0.saturating_add(delta);
            return;
        }
        if g.len() >= maks {
            return;
        }
        g.insert(jid, (delta, 0, 0));
    }

    pub(super) fn exp_dari_buffer(&self, g: &HashMap<String, (i64, i64, i64)>, jid: &str) -> i64 {
        let base = self.ctx.user_exp(jid).unwrap_or(0);
        if base == -1 {
            return -1;
        }
        match g.get(jid) {
            Some(&(delta, _, _)) => base.saturating_add(delta).clamp(0, 9_000_000_000),
            None => base,
        }
    }

    #[cfg(test)]
    pub(super) fn exp_terkini(&self, jid: &str) -> i64 {
        let g = self.exp_pending.lock().unwrap_or_else(|e| e.into_inner());
        self.exp_dari_buffer(&g, jid)
    }

    /// Task berkala: tulis exp tertunda ke store. Idle-aware tanpa berhenti
    /// permanen: setelah `idle_ticks` berturut-turut kosong, task parkir pada
    /// `exp_notify.notified()` (nol wakeup timer) lalu langsung aktif kembali
    /// begitu pesan baru menambah EXP — mencegah `exp_pending` menumpuk selamanya
    /// setelah bot sempat sepi 2 menit.
    pub(super) async fn run_exp_flush(self: Arc<Self>, idle_ticks: u32) {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut idle = 0u32;
        loop {
            interval.tick().await;
            if self.flush_kosong() {
                idle += 1;
                if idle >= idle_ticks {
                    // Daftarkan waiter sebelum re-check agar tidak kehilangan notify.
                    let notified = self.exp_notify.notified();
                    if self.flush_kosong() {
                        notified.await;
                    }
                    idle = 0;
                    interval.reset();
                }
                continue;
            }
            idle = 0;
            self.flush_exp(now_ms()).await;
        }
    }

    pub(super) fn flush_kosong(&self) -> bool {
        self.exp_pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
            && self
                .energi_pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
    }

    /// Tulis semua exp dan delta energi tertunda ke store. Dipanggil dari
    /// task berkala.
    pub async fn flush_exp(&self, now_ms: i64) {
        let exp_tertunda: Vec<(String, i64)> = {
            let mut g = self.exp_pending.lock().unwrap_or_else(|e| e.into_inner());
            g.drain()
                .filter(|(jid, _)| normalize_user_key(jid).is_some())
                .map(|(jid, (exp, _, _))| (jid, exp))
                .collect()
        };
        let energi_tertunda: Vec<(String, EnergyPending)> = {
            let mut g = self
                .energi_pending
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            g.drain()
                .filter(|(jid, _)| normalize_user_key(jid).is_some())
                .collect()
        };
        if exp_tertunda.is_empty() && energi_tertunda.is_empty() {
            return;
        }
        let mut mutations = Vec::with_capacity(exp_tertunda.len() + energi_tertunda.len());
        for (jid, delta) in &exp_tertunda {
            mutations.push(oktz_plugin_api::Mutation::AddExp {
                jid: jid.clone(),
                amount: *delta,
            });
        }
        for (jid, pending) in &energi_tertunda {
            mutations.push(oktz_plugin_api::Mutation::AddEnergi {
                jid: jid.clone(),
                amount: pending.delta,
                fallback: pending.fallback,
            });
        }
        if let Err(e) = self.ctx.apply_async(&mutations, now_ms).await {
            tracing::warn!(
                error = %e,
                jumlah = mutations.len(),
                "{}",
                i18n::log_text(i18n_log::PIPELINE_EXP_FLUSH_FAILED)
            );
            let mut g = self.exp_pending.lock().unwrap_or_else(|e| e.into_inner());
            for (jid, exp) in exp_tertunda {
                Self::simpan_ulang_exp(&mut g, jid, exp, Self::EXP_PENDING_MAX);
            }
            drop(g);
            let mut g = self
                .energi_pending
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for (jid, pending) in energi_tertunda {
                if let Some(e) = g.get_mut(&jid) {
                    e.delta = e.delta.saturating_add(pending.delta);
                } else if g.len() < 4_096 {
                    g.insert(jid, pending);
                }
            }
        }
    }

    /// Notifikasi level-up versi teks — dipisah dari tulis exp supaya bisa
    /// dipanggil saat flush menemukan level-up tertunda.
    pub(super) async fn kirim_notif_levelup(
        &self,
        _m: &InboundMessage,
        caller: &Caller,
        user: &Value,
        new_level: i64,
    ) {
        if user
            .get("settings")
            .and_then(|s| s.get("levelupNotif"))
            .and_then(Value::as_bool)
            == Some(false)
        {
            return;
        }

        let role = if new_level >= 100 {
            "🐉 Mythic"
        } else if new_level >= 80 {
            "⚔️ Legend"
        } else if new_level >= 60 {
            "💜 Epic"
        } else if new_level >= 40 {
            "💪 Grandmaster"
        } else if new_level >= 20 {
            "🎖️ Master"
        } else if new_level >= 10 {
            "⭐ Elite"
        } else {
            "🛡️ Warrior"
        };
        let lang = self.ctx.lang_for(&caller.chat);
        let teks = teks_levelup(
            &lang,
            ui::nomor(&caller.sender).trim_start_matches('+'),
            new_level,
            role,
            self.parse_opts
                .prefixes
                .first()
                .map(String::as_str)
                .unwrap_or("."),
        );
        let target = ReplyTarget {
            sender: caller.sender.clone(),
            chat: caller.chat.clone(),
            ..Default::default()
        };
        match render_reply(
            &Reply::Text {
                text: teks,
                mentions: vec![caller.sender.clone()],
            },
            &target,
        ) {
            Ok(Some(rendered)) => {
                if let Err(e) = self
                    .sender
                    .send(&caller.chat, rendered.message, rendered.extra_nodes)
                    .await
                {
                    tracing::warn!(
                        error = %e,
                        "{}",
                        i18n::log_text(i18n_log::PIPELINE_LEVELUP_SEND_FAILED)
                    );
                }
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(
                error = %e,
                "{}",
                i18n::log_text(i18n_log::PIPELINE_LEVELUP_RENDER_FAILED)
            ),
        }
    }
}
