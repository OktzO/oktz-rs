# Ratelimit Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Menyambungkan konfigurasi rate limit ke produksi, memperbaiki gate energi dan antispam grup, serta menutup race state gate tanpa menambah beban RAM/CPU berarti.

**Architecture:** `Config` membawa limit settings ke `Pipeline` lewat `PipelineWiring`. Energi memakai store sebagai sumber kebenaran dengan delta batch yang ikut flush exp. Antispam grup hidup di `GateState`; aksi dijalankan pipeline sebelum chain slowmode. Race memoization dan throttle ditutup dengan map kecil dan reservasi slot.

**Tech Stack:** Rust 2024, `oktz-core`, `oktz-router`, `oktz-wa`, `oktz-store`, `tokio`, `serde_json`.

**Spec:** `docs/superpowers/specs/2026-12-09-ratelimit-hardening-design.md`

## Global Constraints

- Target produksi: 1 GB RAM / 1 vCPU. RAM tambahan normal < 2 MB.
- Tanpa dependency baru.
- Tanpa task Tokio baru.
- Tanpa tulis `database.json` tambahan; energi ikut flush exp.
- Cap: antispam 1.024 key, auto-work 256, cooldown in-flight 1.024.
- `cargo fmt`, `cargo check --workspace`, `cargo clippy --release --all-targets` harus hijau.
- Tidak menjalankan bot di panel produksi.

## Review Focus

- User dengan `users[].energi = -1` tidak boleh dipotong atau ditimpa.
- User yang membeli energi saat delta pending belum flush tidak boleh kehilangan pembelian.
- Pesan non-command tidak boleh menambah poin limiter command.
- Antispam grup tidak boleh menendang admin/owner atau mengenai grup yang fiturnya mati.
- Command yang gagal di tengah tidak boleh meninggalkan cooldown in-flight permanen.

---

### Task 1: Config limit settings dan wiring

**Files:**
- Modify: `lib/oktz-core/config.rs:435-455`, `:662-683`, `:720-802`, `:841-975`
- Modify: `lib/oktz-router/gates.rs:183-200`
- Modify: `lib/oktz-wa/bot.rs:350-470`, `:805-832`
- Modify: `lib/oktz-wa/pipeline.rs:4449-4564`
- Test: `lib/oktz-core/config.rs` tests, `lib/oktz-wa/bot.rs` tests

**Interfaces:**
- Produces: `Features { anti_spam: bool }`, `AutoWork { enabled: bool, points: u32, duration_secs: u64, energi: i64 }`
- Produces: `Config::limit_settings(&self) -> LimitSettings`
- Produces: `AutoWorkSettings { enabled, cost, energi_enabled, default_energi, points, duration_secs }`
- Produces: `PipelineWiring.limits`, `Pipeline::with_auto_work_settings` mereset limiter.

- [ ] **Step 1: Tulis test config**

Tambahkan di modul test `lib/oktz-core/config.rs`:

```rust
#[test]
fn apply_file_membaca_features_dan_auto_work() {
    let mut cfg = Config::default();
    cfg.apply_file(&serde_json::json!({
        "features": {"antiSpam": false},
        "autoWork": {"enabled": false, "points": 4, "durationSec": 15, "energi": 2}
    })).unwrap();
    assert!(!cfg.features.anti_spam);
    assert!(!cfg.auto_work.enabled);
    assert_eq!(cfg.auto_work.points, 4);
    assert_eq!(cfg.auto_work.duration_secs, 15);
    assert_eq!(cfg.auto_work.energi, 2);
}
```

- [ ] **Step 2: Jalankan test, pastikan gagal**

Run: `cargo test -p oktz-core apply_file_membaca_features_dan_auto_work`
Expected: FAIL karena field belum ada.

- [ ] **Step 3: Implement Features/AutoWork dan parser**

Tambahkan struct + `Default`:

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Features { pub anti_spam: bool }

impl Default for Features { fn default() -> Self { Self { anti_spam: true } } }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoWork {
    pub enabled: bool,
    pub points: u32,
    pub duration_secs: u64,
    pub energi: i64,
}

impl Default for AutoWork {
    fn default() -> Self {
        Self { enabled: true, points: 10, duration_secs: 60, energi: 1 }
    }
}
```

Tambahkan `pub features: Features, pub auto_work: AutoWork` ke `Config`.
Di `from_env`: `features: Features::default()` dan `auto_work: AutoWork { enabled: env_bool("AUTO_WORK_ENABLED", true), points: env_u32("AUTO_WORK_POINTS", 10), duration_secs: env_u64("AUTO_WORK_DURATION_SEC", 60), energi: env_i64("AUTO_WORK_ENERGI", 1) }`.
Di `apply_file`, parse `features.antiSpam`, lalu `autoWork.enabled/points/durationSec/energi`.

- [ ] **Step 4: Jalankan test config**

Run: `cargo test -p oktz-core`
Expected: PASS.

- [ ] **Step 5: Tulis test limit settings**

Di `lib/oktz-wa/bot.rs` tests:

```rust
#[test]
fn limit_settings_memakai_nilai_config() {
    let mut cfg = oktz_core::config::Config::default();
    cfg.energi.default = 42;
    cfg.energi.owner = -1;
    cfg.features.anti_spam = false;
    cfg.auto_work.points = 7;
    cfg.auto_work.duration_secs = 30;
    let l = limit_settings_from(&cfg);
    assert_eq!(l.energi.default, 42);
    assert_eq!(l.energi.owner, -1);
    assert!(!l.anti_spam);
    assert_eq!(l.auto_work.points, 7);
    assert_eq!(l.auto_work.duration_secs, 30);
}
```

- [ ] **Step 6: Implement LimitSettings dan wiring**

Di `lib/oktz-router/gates.rs`, tambahkan `points: u32` dan `duration_secs: u64` ke `AutoWorkSettings`, default 10/60.

Di `lib/oktz-wa/bot.rs`:

```rust
#[derive(Clone, Copy)]
pub(crate) struct LimitSettings {
    pub energi: EnergiSettings,
    pub anti_spam: bool,
    pub auto_work: AutoWorkSettings,
}

impl Default for LimitSettings { /* default router gates */ }

pub(crate) fn limit_settings_from(cfg: &oktz_core::config::Config) -> LimitSettings { /* mapping */ }
```

Tambahkan `limits: LimitSettings` ke `PipelineWiring`, init default di konstruktor.
Di `connect_device_with_params`, setelah wiring dibuat: `w.limits = limit_settings_from(&cfg);`.
Di `attach`, tambahkan:

```rust
.with_energi_settings(self.limits.energi)
.with_anti_spam(self.limits.anti_spam)
.with_auto_work_settings(self.limits.auto_work)
```

`with_auto_work_settings` harus membuat ulang limiter:

```rust
self.auto_work_limiter = Mutex::new(RateLimiter::new(
    settings.points,
    (settings.duration_secs as i64) * 1000,
    0,
));
```

- [ ] **Step 7: Jalankan test dan check**

Run: `cargo test -p oktz-wa limit_settings_memakai_nilai_config`
Run: `cargo check --workspace`
Expected: PASS.

- [ ] **Step 8: Commit**

```bash
git add lib/oktz-core/config.rs lib/oktz-router/gates.rs lib/oktz-wa/bot.rs lib/oktz-wa/pipeline.rs
git commit -m "feat(ratelimit): sambungkan config energi, antispam, dan auto-work"
```

---

### Task 2: Energi membaca saldo store dan flush delta

**Files:**
- Modify: `lib/oktz-router/gates.rs:456-606`
- Modify: `lib/oktz-wa/pipeline.rs:4326-4380`, `:4771-4793`, `:5900-5908`, `:6425-6484`
- Modify: `lib/oktz-wa/pipeline_gate.rs:54-124`
- Test: `lib/oktz-wa/pipeline.rs`

**Interfaces:**
- Produces: `EnergiSettings::tier_for(&self, &Caller) -> i64` (public)
- Produces: `EnergyTxn { current: Option<i64>, next: Option<i64> }` implements `EnergiBalance`
- Produces: `Pipeline::charge_energi_store(&self, ...) -> EnergiDecision`
- Consumes: `StoreContext::user_entry`, `Mutation::SetUser`

- [ ] **Step 1: Tulis test saldo store**

Di `lib/oktz-wa/pipeline.rs` tests:

```rust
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
```

- [ ] **Step 2: Jalankan test, pastikan gagal**

Run: `cargo test -p oktz-wa energi_gate_membaca_saldo_user_dari_store`
Expected: FAIL, saldo tetap 5.

- [ ] **Step 3: Implement EnergyTxn dan tier publik**

Di `gates.rs`, ubah `tier_for` menjadi `pub fn tier_for`.
Tambahkan:

```rust
#[derive(Debug, Clone, Copy)]
pub struct EnergyTxn {
    pub current: Option<i64>,
    pub next: Option<i64>,
}

impl EnergiBalance for EnergyTxn {
    fn energy(&self, _user: &str) -> Option<i64> { self.current }
    fn set_energy(&mut self, _user: &str, value: i64) { self.next = Some(value); }
}
```

- [ ] **Step 4: Implement store charge + pending**

Di `Pipeline` tambahkan:

```rust
struct EnergyPending { delta: i64, fallback: i64 }
energi_pending: Mutex<HashMap<String, EnergyPending>>,
```

`charge_energi_store`:

1. Baca `ctx.user_entry(&caller.sender)["energi"]`.
2. Baca pending user.
3. `effective = stored.unwrap_or(tier) + delta`, clamp 0; `-1` tetap `-1`.
4. Jalankan `charge_energi` dengan `EnergyTxn { current: Some(effective), next: None }`.
5. Jika `next` ada, simpan `delta += next - effective` dan `fallback = tier`.
6. Cap 4.096; notify `exp_notify`.

Ganti pemanggilan `self.gates.charge_energi(...)` di `process` dengan method baru.

- [ ] **Step 5: Flush energi bersama exp**

Di `flush_exp`, drain `energi_pending` dan buat `Mutation::SetUser { data: {"energi": next} }`:

```rust
let next = match current {
    Some(-1) => -1,
    _ => current.unwrap_or(pending.fallback).saturating_add(pending.delta).max(0),
};
```

Jika apply gagal, kembalikan delta ke map.
Di `run_exp_flush`, cek `exp_pending` DAN `energi_pending` sebelum idle.

- [ ] **Step 6: Jalankan test energi**

Run: `cargo test -p oktz-wa energi_gate_membaca_saldo_user_dari_store`
Run: `cargo test -p oktz-wa --lib`
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add lib/oktz-router/gates.rs lib/oktz-wa/pipeline.rs lib/oktz-wa/pipeline_gate.rs
git commit -m "fix(energi): gate membaca saldo user dan flush delta batch"
```

---

### Task 3: Limiter command hanya untuk command

**Files:**
- Modify: `lib/oktz-wa/pipeline.rs:5746-5860`
- Test: `lib/oktz-wa/pipeline.rs`

**Interfaces:**
- Consumes: `parse_command(&body, &self.parse_opts)`
- Produces: gate spam hanya jika `parsed.is_command`.

- [ ] **Step 1: Tulis test non-command**

```rust
#[tokio::test]
async fn pesan_biasa_tidak_membakar_kuota_spam_command() {
    let plug = TestPlugin::new(0, 0, false);
    let (p, _s) = dm(&plug, "{}", EnergiSettings::default());
    for i in 0..12 {
        let m = inbound_n("halo", MEMBER, MEMBER, false);
        let _ = p.process(&m, 2_000 + i as i64).await.unwrap();
    }
    let m = inbound_n(".gatetest", MEMBER, MEMBER, false);
    assert_eq!(p.process(&m, 2_020).await.unwrap(), Outcome::Sent);
    assert_eq!(plug.calls(), 1);
}
```

- [ ] **Step 2: Jalankan test, pastikan gagal**

Run: `cargo test -p oktz-wa pesan_biasa_tidak_membakar_kuota_spam_command`
Expected: FAIL dengan `SpamBlocked`.

- [ ] **Step 3: Pindahkan gate**

Hitung `let parsed = parse_command(&body, &self.parse_opts);` sebelum gate.
Pindahkan blok `is_spamming` ke setelah blok `if !parsed.is_command { answer_with... }`, dan bungkus:

```rust
if parsed.is_command {
    let spam_key = format!("{}_{}", self.bot_id, caller.sender);
    if is_spamming(...) { return Ok(Outcome::SpamBlocked); }
}
```

- [ ] **Step 4: Jalankan test**

Run: `cargo test -p oktz-wa pesan_biasa_tidak_membakar_kuota_spam_command`
Run: `cargo test -p oktz-wa spam`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-wa/pipeline.rs
git commit -m "fix(ratelimit): batasi limiter spam ke command saja"
```

---

### Task 4: Antispam grup

**Files:**
- Modify: `lib/oktz-wa/pipeline_gate.rs:54-160`, `:225-282`
- Modify: `lib/oktz-wa/pipeline.rs:5682-5750`
- Test: `lib/oktz-wa/pipeline_gate.rs`, `lib/oktz-wa/pipeline.rs`

**Interfaces:**
- Produces: `GroupSpamSettings { enabled: bool, delay_ms: i64, action: String }`
- Produces: `GateState::group_spam_action(key, settings, now) -> Option<GroupSpamAction>`
- Produces: `GateState::clear_spam`, `GateState::reset_spam_count`
- Produces: `enum GroupSpamAction { Warn(u32), MaxWarn, Kick, Delete }`

- [ ] **Step 1: Tulis test state antispam**

Di `pipeline_gate.rs`:

```rust
#[test]
fn lima_pesan_cepat_memicu_warning_dan_reset() {
    let g = GateState::new();
    let s = GroupSpamSettings { enabled: true, delay_ms: 2_000, action: "warning".into() };
    for i in 0..5 {
        assert!(g.group_spam_action("c_u", &s, 1_000 + i).is_none());
    }
    assert!(matches!(
        g.group_spam_action("c_u", &s, 1_005),
        Some(GroupSpamAction::Warn(1))
    ));
    assert!(g.group_spam_action("c_u", &s, 1_006).is_none());
}
```

- [ ] **Step 2: Jalankan, pastikan gagal**

Run: `cargo test -p oktz-wa lima_pesan_cepat_memicu_warning_dan_reset`
Expected: FAIL.

- [ ] **Step 3: Implement settings dan state**

`group_spam_settings_from(entry)` membaca `antispam` bool, `antispamDelay` default 2000, `antispamAction` default `warning`.

`GateData` tambah `spam: HashMap<String, SpamEntry>`, cap 1.024, prune 10 menit.
Logika `group_spam_action` meniru `checkSpam` + `handleSpamAction` JS:
count naik saat jeda < delay; reset warning saat `Warn`; `MaxWarn` reset total.

- [ ] **Step 4: Jalankan test state**

Run: `cargo test -p oktz-wa lima_pesan_cepat_memicu_warning_dan_reset`
Expected: PASS.

- [ ] **Step 5: Tulis test pipeline antispam**

```rust
#[tokio::test]
async fn antispam_grup_mengirim_teguran_setelah_lima_pesan() {
    let plug = TestPlugin::new(0, 0, false);
    let store = r#"{"groups":{"120363@g.us":{"antispam":true,"antispamDelay":2000}}}"#;
    let (p, s) = grp(&plug, store);
    for i in 0..5 {
        let m = inbound_n(".gatetest", MEMBER, GROUP, true);
        p.process(&m, 1_000 + i).await.unwrap();
    }
    let m = inbound_n(".gatetest", MEMBER, GROUP, true);
    p.process(&m, 1_005).await.unwrap();
    assert!(s.texts().iter().any(|t| t.contains("TEGURAN SPAM")));
}
```

- [ ] **Step 6: Implement aksi pipeline**

Sebelum `run_with_record`, jika grup dan settings memenuhi syarat, panggil state.
Skip jika admin/owner, `mutegc` aktif (kecuali partner), `mute`, atau muted member.
Jalankan `warning/kick/delete` lewat `Reply` + `sender`; setelah kick sukses panggil `clear_spam`.

- [ ] **Step 7: Jalankan test**

Run: `cargo test -p oktz-wa antispam`
Expected: PASS.

- [ ] **Step 8: Commit**

```bash
git add lib/oktz-wa/pipeline_gate.rs lib/oktz-wa/pipeline.rs
git commit -m "feat(antispam): tegakkan antispam grup di pipeline"
```

---

### Task 5: Race memoization, cooldown, throttle, prune

**Files:**
- Modify: `lib/oktz-wa/pipeline.rs:4320-4345`, `:4771-4793`, `:5076-5118`, `:5885-6051`
- Modify: `lib/oktz-wa/pipeline_gate.rs:54-160`
- Modify: `lib/oktz-router/gates.rs:43-135`
- Test: unit tests masing-masing

**Interfaces:**
- `AutoWorkSlot { decisions: HashMap<String, AutoWorkDecision> }`
- `CommandPermit<'a>` dengan `finish(self, secs, now)` dan `Drop` abort.
- `throttle_send` mereservasi `next_allowed`.

- [ ] **Step 1: Test auto-work antar-pesan**

```rust
#[tokio::test]
async fn auto_work_memo_tidak_hilang_saat_pesan_lain_masuk() {
    let (p, _s) = pipeline_with("{}", Identity::default());
    let caller = Caller { sender: "6281@s.whatsapp.net".into(), chat: "6281@s.whatsapp.net".into(), ..Default::default() };
    let first = p.allow_auto_work("MSG-1", &caller, "auto", Some(999_999), 1_000);
    let _other = p.allow_auto_work("MSG-2", &caller, "auto", Some(999_999), 1_000);
    assert_eq!(p.allow_auto_work("MSG-1", &caller, "auto", Some(999_999), 1_000), first);
}
```

- [ ] **Step 2: Implement map auto-work**

Ganti `AutoWorkSlot` menjadi map; key `format!("{}_{}", caller.chat, message_id)`; cap 256 dengan `clear` saat penuh.

- [ ] **Step 3: Test cooldown permit**

Di `pipeline_gate.rs`:

```rust
#[test]
fn command_permit_memblokir_pemanggilan_kedua_sampai_selesai() {
    let g = GateState::new();
    let c = user();
    let permit = g.begin_command(&c, "ping", 5, 1_000).expect("pertama lolos");
    assert!(g.begin_command(&c, "ping", 5, 1_001).is_none());
    permit.finish(5, 1_002);
    assert!(g.begin_command(&c, "ping", 5, 1_003).is_none());
    assert!(g.begin_command(&c, "ping", 5, 6_003).is_some());
}
```

- [ ] **Step 4: Implement CommandPermit**

Tambah `in_flight: HashSet<(String, String)>` di `GateData`. `begin_command` cek cooldown + in-flight, insert; `CommandPermit::Drop` menghapus, `finish` set cooldown lalu hapus. Ganti gate cooldown di pipeline dengan permit; pastikan semua jalur `?` tetap drop permit.

- [ ] **Step 5: Test throttle reservation**

Ekstrak helper:

```rust
fn reserve_slot(next: &mut Option<Instant>, now: Instant, gap: Duration) -> Instant {
    let slot = next.map(|t| t.max(now)).unwrap_or(now);
    *next = Some(slot + gap);
    slot
}
```

Test dua reservasi berurutan menghasilkan selisih >= gap.

- [ ] **Step 6: Implement throttle slot dan prune limiter**

Throttle memakai `reserve_slot` untuk global dan per-chat, lalu sleep sampai slot.
`RateLimiter` tambah `last_prune_ms`; prune hanya saat `len >= 64 && now - last_prune >= 1000`.

- [ ] **Step 7: Jalankan test**

Run: `cargo test -p oktz-router`
Run: `cargo test -p oktz-wa`
Expected: PASS.

- [ ] **Step 8: Commit**

```bash
git add lib/oktz-router/gates.rs lib/oktz-wa/pipeline_gate.rs lib/oktz-wa/pipeline.rs
git commit -m "fix(ratelimit): tutup race memo, cooldown, dan throttle"
```

---

### Task 6: Verifikasi penuh dan rilis

**Files:**
- Modify: `README.md` jika env baru perlu didokumentasikan
- Test: seluruh workspace

- [ ] **Step 1: Format dan lint**

Run: `cargo fmt --all`
Run: `cargo check --workspace`
Run: `cargo clippy --release --all-targets`
Expected: tanpa error/warning baru.

- [ ] **Step 2: Test terarah**

Run: `cargo test -p oktz-router`
Run: `cargo test -p oktz-wa`
Run: `cargo test -p oktz-core`
Expected: semua PASS.

- [ ] **Step 3: Test workspace**

Run: `cargo test --workspace`
Expected: semua PASS. Jika terlalu berat, jalankan di CI.

- [ ] **Step 4: Commit sisa dan push**

```bash
git add -A
git commit -m "test(ratelimit): verifikasi hardening rate limit"
git push origin main
```

- [ ] **Step 5: Tag dan Release**

```bash
git tag v0.1.0-ratelimit-hardening
git push origin v0.1.0-ratelimit-hardening
```

Verifikasi GitHub Actions `ci.yml` dan `release.yml` sukses, lalu cek asset
`oktz-linux-x64-static`, `oktz-linux-x64`, dan `ffmpeg-linux-x64-static.gz`
ada di Release.
