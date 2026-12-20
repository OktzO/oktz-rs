use super::*;

use std::collections::HashMap;

use oktz_plugin_api::PluginMeta;

use crate::permission::Caller;

const USER: &str = "628123@s.whatsapp.net";
const T0: i64 = 1_000_000;

fn user() -> Caller {
    Caller {
        sender: USER.into(),
        chat: USER.into(),
        ..Default::default()
    }
}

fn owner() -> Caller {
    Caller {
        is_owner: true,
        ..user()
    }
}

fn premium() -> Caller {
    Caller {
        is_premium: true,
        ..user()
    }
}

fn partner() -> Caller {
    Caller {
        is_partner: true,
        ..user()
    }
}

fn meta(name: &str, energi: i64) -> PluginMeta {
    PluginMeta {
        name: name.into(),
        energi,
        ..Default::default()
    }
}

// ---------- Rate limiter ----------

#[test]
fn rate_limiter_allows_eight_then_blocks_the_ninth() {
    let mut rl = RateLimiter::command_global();
    for i in 0..8 {
        assert!(
            rl.consume(USER, T0).is_ok(),
            "command ke-{} harus lolos",
            i + 1
        );
    }
    let blocked = rl.consume(USER, T0).unwrap_err();
    assert_eq!(blocked.consumed_points, 9);
}

#[test]
fn rate_limiter_block_expires_after_block_duration() {
    let mut rl = RateLimiter::command_global();
    for _ in 0..9 {
        let _ = rl.consume(USER, T0);
    }
    assert!(rl.consume(USER, T0 + 1999).is_err(), "masih diblokir");
    // The block overwrites the entry with a 2-second TTL, so a fresh
    // window starts exactly at 2000 ms.
    assert!(
        rl.consume(USER, T0 + 2000).is_ok(),
        "setelah blockDuration harus boleh lagi"
    );
}

#[test]
fn rate_limiter_rejected_calls_still_consume_points() {
    // Rejected calls still consume points, keeping sustained spam under
    // pressure until the window expires.
    let mut rl = RateLimiter::command_global();
    for _ in 0..9 {
        let _ = rl.consume(USER, T0);
    }
    let err = rl.consume(USER, T0).unwrap_err();
    assert_eq!(err.consumed_points, 10);
    assert_eq!(rl.peek(USER, T0), Some(10));
}

#[test]
fn rate_limiter_does_not_extend_block_on_extra_calls() {
    // Extra calls while blocked do not install a new block period.
    let mut rl = RateLimiter::command_global();
    for _ in 0..9 {
        let _ = rl.consume(USER, T0);
    }
    let _ = rl.consume(USER, T0 + 1000); // masih dalam blokir
    assert!(
        rl.consume(USER, T0 + 1999).is_err(),
        "blokir tidak boleh diperpanjang oleh panggilan tambahan"
    );
    assert!(rl.consume(USER, T0 + 2000).is_ok());
}

#[test]
fn rate_limiter_owner_is_exempt() {
    let mut rl = RateLimiter::command_global();
    for _ in 0..20 {
        assert!(!is_spamming(&mut rl, &owner(), USER, T0, true));
    }
    assert_eq!(
        rl.peek(USER, T0),
        None,
        "exempt tak boleh menyentuh limiter"
    );
}

#[test]
fn rate_limiter_premium_is_exempt() {
    let mut rl = RateLimiter::command_global();
    for _ in 0..20 {
        assert!(!is_spamming(&mut rl, &premium(), USER, T0, true));
    }
    assert_eq!(rl.peek(USER, T0), None);
}

#[test]
fn rate_limiter_partner_with_premium_flag_is_exempt() {
    // Identity loading marks partners as premium, so real partner callers
    // see `is_premium = true` and are exempt like owners.
    let mut p = partner();
    p.is_premium = true;
    let mut rl = RateLimiter::command_global();
    for _ in 0..20 {
        assert!(!is_spamming(&mut rl, &p, USER, T0, true));
    }
    assert_eq!(rl.peek(USER, T0), None);
}

#[test]
fn rate_limiter_disabled_never_blocks() {
    let mut rl = RateLimiter::command_global();
    for _ in 0..50 {
        assert!(!is_spamming(&mut rl, &user(), USER, T0, false));
    }
    assert_eq!(rl.peek(USER, T0), None);
}

#[test]
fn rate_limiter_is_keyed_per_sender() {
    let mut rl = RateLimiter::command_global();
    for _ in 0..8 {
        assert!(rl.consume(USER, T0).is_ok());
    }
    assert!(rl.consume(USER, T0).is_err());
    assert!(
        rl.consume("628999@s.whatsapp.net", T0).is_ok(),
        "sender lain punya ember sendiri"
    );
}

// ---------- Kuota auto-work ----------

#[test]
fn auto_work_limit_rejects_eleventh_message() {
    let mut rl = RateLimiter::auto_work();
    let s = AutoWorkSettings {
        cost: 0, // fokus ke limiter
        ..Default::default()
    };
    for i in 0..10 {
        assert!(
            consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0).allowed,
            "pesan ke-{} harus lolos",
            i + 1
        );
    }
    assert!(
        !consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0).allowed,
        "pesan ke-11 harus kena limit"
    );
}

#[test]
fn auto_work_limiter_still_blocks_while_energy_is_charged() {
    // Urutan itu load-bearing: cek saldo harus TIDAK menggantikan limiter.
    // Kalau `cost > 0` dan saldo masih cukup, kuota habis harus tetap menolak
    // (dan tidak boleh memotong energi).
    let mut rl = RateLimiter::auto_work();
    let s = AutoWorkSettings {
        cost: 2,
        ..Default::default()
    };
    for i in 0..10 {
        assert!(consume_auto_work(&mut rl, &user(), "k", &s, Some(10_000), T0).allowed);
        assert_eq!(rl.peek("k", T0), Some(i as u32 + 1));
    }
    let d = consume_auto_work(&mut rl, &user(), "k", &s, Some(10_000), T0);
    assert!(
        !d.allowed,
        "limit auto-work tetap berlaku saat energi dipotong"
    );
    assert_eq!(d.deduct, 0, "pesan yang ditolak limiter tak boleh dipotong");
}

#[test]
fn auto_work_resets_after_window() {
    let mut rl = RateLimiter::auto_work();
    let s = AutoWorkSettings {
        cost: 0,
        ..Default::default()
    };
    for _ in 0..11 {
        let _ = consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0);
    }
    assert!(consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0 + 60_000).allowed);
}

#[test]
fn auto_work_owner_skips_limiter_entirely() {
    let mut rl = RateLimiter::auto_work();
    for _ in 0..50 {
        let d = consume_auto_work(
            &mut rl,
            &owner(),
            "k",
            &AutoWorkSettings::default(),
            Some(0),
            T0,
        );
        assert!(d.allowed, "owner selalu boleh");
        assert_eq!(d.deduct, 0, "owner tidak dipotong energi");
    }
    assert_eq!(rl.peek("k", T0), None, "limiter tak boleh tersentuh");
}

#[test]
fn auto_work_premium_skips_limiter_entirely() {
    let mut rl = RateLimiter::auto_work();
    for _ in 0..50 {
        let d = consume_auto_work(
            &mut rl,
            &premium(),
            "k",
            &AutoWorkSettings::default(),
            Some(0),
            T0,
        );
        assert!(d.allowed);
        assert_eq!(d.deduct, 0);
    }
    assert_eq!(rl.peek("k", T0), None);
}

#[test]
fn auto_work_unlimited_energy_skips_balance_check_but_consumes_limiter_point() {
    let mut rl = RateLimiter::auto_work();
    let s = AutoWorkSettings::default(); // cost 1
    // Saldo -1: cek SALDO dilewati...
    let d = consume_auto_work(&mut rl, &user(), "k", &s, Some(UNLIMITED), T0);
    assert!(d.allowed);
    // ...tapi titik limiter tetap terpakai.
    assert_eq!(rl.peek("k", T0), Some(1));
    // `update_energi` itself skips rewriting an unlimited balance.
    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, UNLIMITED);
    assert_eq!(
        update_energi(&mut bal, &user(), &EnergiSettings::default(), -1),
        UNLIMITED
    );
    assert_eq!(
        bal.energy(USER),
        Some(UNLIMITED),
        "saldo -1 tak boleh berubah"
    );
}

#[test]
fn auto_work_insufficient_energy_denies_without_touching_limiter() {
    let mut rl = RateLimiter::auto_work();
    let s = AutoWorkSettings {
        cost: 5,
        ..Default::default()
    };
    let d = consume_auto_work(&mut rl, &user(), "k", &s, Some(3), T0);
    assert!(!d.allowed);
    assert_eq!(rl.peek("k", T0), None, "cek saldo gagal BEFORE limiter");
}

#[test]
fn auto_work_charges_energy_when_sufficient() {
    let mut rl = RateLimiter::auto_work();
    let s = AutoWorkSettings {
        cost: 3,
        ..Default::default()
    };
    let d = consume_auto_work(&mut rl, &user(), "k", &s, Some(10), T0);
    assert!(d.allowed);
    assert_eq!(d.deduct, 3);
}

#[test]
fn auto_work_disabled_skips_everything() {
    let mut rl = RateLimiter::auto_work();
    let s = AutoWorkSettings {
        enabled: false,
        cost: 10,
        ..Default::default()
    };
    for _ in 0..50 {
        let d = consume_auto_work(&mut rl, &user(), "k", &s, Some(0), T0);
        assert!(d.allowed);
        assert_eq!(d.deduct, 0);
    }
    assert_eq!(rl.peek("k", T0), None);
}

#[test]
fn auto_work_guard_charges_once_per_message() {
    let mut rl = RateLimiter::auto_work();
    let s = AutoWorkSettings::default();
    let mut guard = AutoWorkGuard::new();
    let mut charges = 0;

    // Six work paths on the same message must share one quota point.
    for _ in 0..6 {
        let d = guard.allow(|| {
            charges += 1;
            consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0)
        });
        assert!(d.allowed);
        assert_eq!(d.deduct, 1);
    }
    assert_eq!(charges, 1, "guard hanya boleh charge sekali");
    assert!(guard.is_decided());
    assert_eq!(rl.peek("k", T0), Some(1), "satu titik limiter terpakai");
}

#[test]
fn auto_work_guard_memoizes_denial_too() {
    // Denials are memoized as well, so repeated calls spend no more quota.
    let mut rl = RateLimiter::auto_work();
    let s = AutoWorkSettings {
        cost: 0,
        ..Default::default()
    };
    for _ in 0..10 {
        let _ = rl.consume("k", T0);
    }
    let mut guard = AutoWorkGuard::new();
    let mut charges = 0;
    for _ in 0..5 {
        assert!(
            !guard
                .allow(|| {
                    charges += 1;
                    consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0)
                })
                .allowed
        );
    }
    assert_eq!(charges, 1);
}

#[test]
fn auto_work_guard_memoizes_per_instance() {
    let mut rl = RateLimiter::auto_work();
    let s = AutoWorkSettings {
        cost: 0,
        ..Default::default()
    };
    let mut charges = 0;
    for _ in 0..3 {
        let mut guard = AutoWorkGuard::new();
        guard.allow(|| {
            charges += 1;
            consume_auto_work(&mut rl, &user(), "k", &s, Some(100), T0)
        });
    }
    assert_eq!(charges, 3, "guard baru = pesan baru = kuota baru");
}

// ---------- Cooldown ----------

#[test]
fn cooldown_first_call_allowed() {
    let mut store = InMemoryCooldowns::default();
    assert_eq!(check_cooldown(&store, &user(), "ping", 5, T0), None);
    set_cooldown(&mut store, &user(), "ping", 5, T0);
}

#[test]
fn cooldown_second_call_returns_remaining_seconds() {
    let mut store = InMemoryCooldowns::default();
    set_cooldown(&mut store, &user(), "ping", 5, T0);
    let remaining = check_cooldown(&store, &user(), "ping", 5, T0 + 1000).expect("harus ditolak");
    assert_eq!(remaining, 4, "ceil((5000-1000)/1000)");
}

#[test]
fn cooldown_rounds_up_partial_seconds() {
    let mut store = InMemoryCooldowns::default();
    set_cooldown(&mut store, &user(), "ping", 5, T0);
    // Remaining milliseconds round up: 1 ms becomes 1 second.
    assert_eq!(
        check_cooldown(&store, &user(), "ping", 5, T0 + 4999),
        Some(1)
    );
    assert_eq!(
        check_cooldown(&store, &user(), "ping", 5, T0 + 1000),
        Some(4)
    );
}

#[test]
fn cooldown_expires_after_window() {
    let mut store = InMemoryCooldowns::default();
    set_cooldown(&mut store, &user(), "ping", 5, T0);
    assert!(check_cooldown(&store, &user(), "ping", 5, T0 + 4999).is_some());
    assert_eq!(
        check_cooldown(&store, &user(), "ping", 5, T0 + 5000),
        None,
        "tepat di deadline harus lolos"
    );
}

#[test]
fn cooldown_is_keyed_per_command() {
    let mut store = InMemoryCooldowns::default();
    set_cooldown(&mut store, &user(), "ping", 5, T0);
    assert!(check_cooldown(&store, &user(), "ping", 5, T0).is_some());
    assert_eq!(
        check_cooldown(&store, &user(), "pong", 5, T0),
        None,
        "command lain tidak ikut beku"
    );
}

#[test]
fn cooldown_zero_duration_is_disabled() {
    let mut store = InMemoryCooldowns::default();
    set_cooldown(&mut store, &user(), "ping", 0, T0);
    assert_eq!(check_cooldown(&store, &user(), "ping", 0, T0), None);
    assert_eq!(
        store.cooldown_end(USER, "ping"),
        None,
        "tak ada yang ditulis"
    );
}

#[test]
fn cooldown_owner_is_exempt() {
    let mut store = InMemoryCooldowns::default();
    let mut o = owner();
    o.sender = USER.into();
    set_cooldown(&mut store, &user(), "ping", 5, T0); // user biasa beku dulu
    assert_eq!(check_cooldown(&store, &o, "ping", 5, T0 + 10), None);
    set_cooldown(&mut store, &o, "ping", 5, T0);
    assert_eq!(
        store.cooldown_end(USER, "ping"),
        Some(T0 + 5000),
        "exempt juga berarti tidak pernah SET cooldown"
    );
}

#[test]
fn cooldown_partner_is_exempt() {
    let mut store = InMemoryCooldowns::default();
    set_cooldown(&mut store, &partner(), "ping", 5, T0);
    assert_eq!(check_cooldown(&store, &partner(), "ping", 5, T0), None);
}

#[test]
fn cooldown_premium_is_not_exempt() {
    // Premium is exempt from the rate limiter and auto-work gate, but not
    // from cooldowns.
    let mut store = InMemoryCooldowns::default();
    let p = premium();
    set_cooldown(&mut store, &p, "ping", 5, T0);
    assert!(
        check_cooldown(&store, &p, "ping", 5, T0).is_some(),
        "premium tetap kena cooldown"
    );
}

// ---------- Energi ----------

#[test]
fn energi_sufficient_balance_deducts_exact_cost_and_reports_remainder() {
    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, 50);
    let d = charge_energi(
        &mut bal,
        &user(),
        &meta("heavy", 7),
        &EnergiSettings::default(),
        &HashMap::new(),
    );
    assert!(d.allowed);
    assert!(!d.unlimited);
    assert_eq!(d.deducted, 7);
    assert_eq!(d.remaining, Some(43));
    assert_eq!(bal.energy(USER), Some(43), "saldo harus benar-benar turun");
}

#[test]
fn energi_insufficient_balance_denies() {
    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, 3);
    let d = charge_energi(
        &mut bal,
        &user(),
        &meta("heavy", 7),
        &EnergiSettings::default(),
        &HashMap::new(),
    );
    assert!(!d.allowed);
    assert_eq!(d.deducted, 0);
    assert_eq!(bal.energy(USER), Some(3), "saldo tak boleh tersentuh");
}

#[test]
fn energi_exact_balance_is_allowed_and_drops_to_zero() {
    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, 7);
    let d = charge_energi(
        &mut bal,
        &user(),
        &meta("heavy", 7),
        &EnergiSettings::default(),
        &HashMap::new(),
    );
    assert!(d.allowed, "saldo pas-pasan cukup");
    assert_eq!(d.remaining, Some(0));
    assert_eq!(bal.energy(USER), Some(0));
}

#[test]
fn energi_override_map_beats_meta() {
    let mut ov = HashMap::new();
    ov.insert("heavy".to_string(), 20);
    assert_eq!(energi_cost(&meta("heavy", 7), &ov), 20);

    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, 50);
    let d = charge_energi(
        &mut bal,
        &user(),
        &meta("heavy", 7),
        &EnergiSettings::default(),
        &ov,
    );
    assert_eq!(d.deducted, 20, "override menang atas meta");
    assert_eq!(bal.energy(USER), Some(30));
}

#[test]
fn energi_zero_override_disables_the_cost() {
    // An explicit override of 0 disables the cost instead of falling back
    // to `meta.energi`.
    let mut ov = HashMap::new();
    ov.insert("heavy".to_string(), 0);
    assert_eq!(energi_cost(&meta("heavy", 7), &ov), 0);

    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, 1);
    let d = charge_energi(
        &mut bal,
        &user(),
        &meta("heavy", 7),
        &EnergiSettings::default(),
        &ov,
    );
    assert!(d.allowed);
    assert_eq!(d.deducted, 0);
    assert_eq!(bal.energy(USER), Some(1));
}

#[test]
fn energi_missing_override_falls_back_to_meta_then_zero() {
    let ov = HashMap::new();
    assert_eq!(energi_cost(&meta("a", 4), &ov), 4);
    assert_eq!(energi_cost(&meta("b", 0), &ov), 0, "meta 0 = gratis");
}

#[test]
fn energi_minus_one_means_unlimited_no_deduction() {
    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, UNLIMITED);
    let d = charge_energi(
        &mut bal,
        &user(),
        &meta("heavy", 7),
        &EnergiSettings::default(),
        &HashMap::new(),
    );
    assert!(d.allowed);
    assert!(d.unlimited);
    assert_eq!(d.deducted, 0);
    assert_eq!(bal.energy(USER), Some(UNLIMITED), "tidak ada penulisan");
}

#[test]
fn energi_minus_one_tier_default_means_unlimited() {
    // `config.energi.owner = -1` → owner/partner tak terbatas tanpa pernah
    // menyentuh record user.
    let mut bal = InMemoryEnergi::default();
    let d = charge_energi(
        &mut bal,
        &owner(),
        &meta("heavy", 7),
        &EnergiSettings::default(),
        &HashMap::new(),
    );
    assert!(d.allowed && d.unlimited);
    assert_eq!(bal.energy(USER), None, "record user tak pernah dibuat");
}

#[test]
fn energi_premium_tier_limit_applies_when_configured() {
    // Kalau `config.energi.premium` diubah jadi angka, premium ikut
    // dipotong seperti user biasa.
    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, 100);
    let settings = EnergiSettings {
        premium: 1_000,
        ..Default::default()
    };
    let d = charge_energi(
        &mut bal,
        &premium(),
        &meta("heavy", 7),
        &settings,
        &HashMap::new(),
    );
    assert_eq!(d.deducted, 7);
    assert_eq!(bal.energy(USER), Some(93));
}

#[test]
fn energi_falls_back_to_tier_default_when_user_has_no_record() {
    let settings = EnergiSettings {
        default: 10,
        owner: UNLIMITED,
        premium: 1_000,
        enabled: true,
    };
    let mut bal = InMemoryEnergi::default();
    let d = charge_energi(
        &mut bal,
        &user(),
        &meta("heavy", 4),
        &settings,
        &HashMap::new(),
    );
    assert!(d.allowed);
    assert_eq!(d.remaining, Some(6));
    assert_eq!(bal.energy(USER), Some(6));
}

#[test]
fn energi_zero_cost_is_a_noop() {
    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, 0);
    let d = charge_energi(
        &mut bal,
        &user(),
        &meta("free", 0),
        &EnergiSettings::default(),
        &HashMap::new(),
    );
    assert!(d.allowed);
    assert!(!d.unlimited);
    assert_eq!(d.deducted, 0);
}

#[test]
fn energi_disabled_is_a_noop() {
    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, 1);
    let settings = EnergiSettings {
        enabled: false,
        ..Default::default()
    };
    let d = charge_energi(
        &mut bal,
        &user(),
        &meta("heavy", 7),
        &settings,
        &HashMap::new(),
    );
    assert!(d.allowed);
    assert_eq!(d.deducted, 0);
    assert_eq!(bal.energy(USER), Some(1));
}

/// `deducted` dilaporkan sekali dan saldo ditulis tepat sekali per
/// dispatch — tidak ada jalan untuk memotong dua kali.
#[test]
fn energi_deducts_exactly_once_per_dispatch() {
    struct Counting {
        inner: InMemoryEnergi,
        writes: usize,
    }
    impl EnergiBalance for Counting {
        fn energy(&self, user: &str) -> Option<i64> {
            self.inner.energy(user)
        }
        fn set_energy(&mut self, user: &str, value: i64) {
            self.writes += 1;
            self.inner.set_energy(user, value);
        }
    }

    let mut bal = Counting {
        inner: InMemoryEnergi::default(),
        writes: 0,
    };
    bal.inner.set_energy(USER, 100);

    let d = charge_energi(
        &mut bal,
        &user(),
        &meta("heavy", 7),
        &EnergiSettings::default(),
        &HashMap::new(),
    );
    assert_eq!(d.deducted, 7);
    assert_eq!(bal.writes, 1, "satu dispatch = satu penulisan saldo");
    assert_eq!(bal.energy(USER), Some(93));
}

#[test]
fn update_energi_clamps_at_zero() {
    // Refunds and charges clamp at zero.
    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, 5);
    assert_eq!(
        update_energi(&mut bal, &user(), &EnergiSettings::default(), -50),
        0
    );
    assert_eq!(bal.energy(USER), Some(0));
}

#[test]
fn update_energi_supports_refund_for_games() {
    // Positive deltas support refunds.
    let mut bal = InMemoryEnergi::default();
    bal.set_energy(USER, 5);
    assert_eq!(
        update_energi(&mut bal, &user(), &EnergiSettings::default(), 10),
        15
    );
}

#[test]
fn resolve_energi_enabled_prefers_db_setting() {
    assert!(resolve_energi_enabled(Some(true), false));
    assert!(!resolve_energi_enabled(Some(false), true));
    assert!(resolve_energi_enabled(None, true));
    assert!(!resolve_energi_enabled(None, false));
}

#[test]
fn render_limit_deducted_fills_placeholders() {
    let msg = render_limit_deducted(
        "🔋 Limit berkurang {amount}. Sisa: {sisa}. Jangan dihabiskan terus, b-baka! (˶˃𐃷˂˶)",
        7,
        43,
    );
    assert_eq!(
        msg, "🔋 Limit berkurang 7. Sisa: 43. Jangan dihabiskan terus, b-baka! (˶˃𐃷˂˶)",
        "limit message template"
    );
}

#[test]
fn rate_limiter_clear_clears_entries_and_shrinks() {
    let mut rl = RateLimiter::command_global();
    for i in 0..64 {
        assert!(rl.consume(&format!("user{i}"), T0).is_ok());
    }
    assert_eq!(rl.live_keys(T0), 64);
    rl.clear();
    assert_eq!(rl.live_keys(T0), 0);
    assert_eq!(rl.peek(USER, T0), None);
    assert_eq!(rl.entries.capacity(), 0);
}
