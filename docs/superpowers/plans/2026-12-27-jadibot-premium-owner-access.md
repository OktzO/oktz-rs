> **ARCHIVED — HISTORICAL.** Arsip pengelolaan superpowers lama; bukan sumber kebenaran perilaku saat ini. Rujukan aktif: [`docs/architecture.md`](../../architecture.md) dan kode Rust di repo.

# Akses Owner Terbatas Jadibot Premium Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Pemilik jadibot premium dapat mengontrol `.onlypc`, `.onlygc`, `.self`, `.public`, `.selfthisgc`, `.publicthisgc` hanya untuk botnya, dan `.owner` jadibot menampilkan premium pertama lalu owner asli.

**Architecture:** Flag only pc/gc per bot disimpan sebagai scalar `settings_typed` (`botOnlyPc:<key>` / `botOnlyGc:<key>`) dan dibaca `mode_settings_for_bot`; `onlypc`/`onlygc` jadi handler-gated seperti `self`/`public`. `.owner` punya cabang jadibot yang mengirim teks owner premium + satu stacked `Contacts` (premium dulu, owner asli berikutnya).

**Tech Stack:** Rust 2024 workspace `oktz-rs`, `serde_json`, plugin macro `oktz_plugin_api`, router permission.

**Spec:** `docs/superpowers/specs/2026-12-27-jadibot-premium-owner-access-design.md`

## Global Constraints

- Tanpa dependency baru.
- Bot utama tetap memakai `onlyPc` / `onlyGc` global; jadibot memakai key per-bot, default `false`, tidak mewarisi global.
- Jangan longgarkan `permission.rs` untuk `is_bot_controller`; hanya plugin yang disebut terbuka untuk controller.
- Badge persis `Premium💎` dan `Owner👑`.
- `.private` = `.self`; tidak ada command/alias baru.
- Setelah implementasi: `cargo fmt`, `cargo check`, `cargo clippy`, commit `OktzO <oktznih@outlook.com>`, push, tag release.

## Review Focus

- Nomor premium tidak boleh muncul dua kali sebagai kontak saat nomor itu juga ada di daftar owner asli.
- `settings` tanpa `ownerNames`/tanpa owner asli harus tetap menghasilkan reply valid tanpa panic.
- Toggle `.onlypc`/`.onlygc` dari jadibot tidak boleh menulis key global `onlyPc`/`onlyGc`.
- Pemilik jadibot yang bukan controller (`is_bot_controller = false`) harus ditolak di `onlypc`, `onlygc`, `selfthisgc`, `publicthisgc`.
- Flag `onlyGc` global bot utama tidak boleh membuat jadibot ikut terkunci.

---

### Task 1: Helper flag only pc/gc per bot

**Files:**
- Modify: `lib/oktz-wa/pipeline/store.rs`
- Modify: `lib/oktz-wa/pipeline.rs`
- Test: `lib/oktz-wa/pipeline/tests.rs`

**Interfaces:**
- Consumes: `kunci_bot(bot_id: &str) -> String`, `flag(settings, key) -> bool`.
- Produces:
  - `only_pc_key(bot_id: &str) -> String`
  - `only_gc_key(bot_id: &str) -> String`
  - `only_pc_for(settings: Option<&Value>, bot_id: &str, is_jadibot: bool) -> bool`
  - `only_gc_for(settings: Option<&Value>, bot_id: &str, is_jadibot: bool) -> bool`
  - re-export keempatnya dari `oktz_wa::pipeline`.

- [ ] **Step 1: Tulis test gagal**

Di `lib/oktz-wa/pipeline/tests.rs`:

```rust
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
    assert_eq!(only_pc_for(Some(&serde_json::json!({"onlyPc": true})), "", false), true);
    assert_eq!(only_gc_for(Some(&serde_json::json!({"onlyGc": true})), "628222", true), false);
}
```

- [ ] **Step 2: Jalankan test untuk memastikan gagal**

Run: `cargo test -p oktz-wa mode_settings_jadibot_isolasi_only_gc_dan_only_pc`
Expected: FAIL karena helper belum ada / `mode_settings_for_bot` masih mewarisi global.

- [ ] **Step 3: Implementasi helper di `lib/oktz-wa/pipeline/store.rs`**

```rust
pub fn only_pc_key(bot_id: &str) -> String {
    format!("botOnlyPc:{}", kunci_bot(bot_id))
}

pub fn only_gc_key(bot_id: &str) -> String {
    format!("botOnlyGc:{}", kunci_bot(bot_id))
}

pub fn only_pc_for(settings: Option<&Value>, bot_id: &str, is_jadibot: bool) -> bool {
    if !is_jadibot {
        return flag(settings, "onlyPc");
    }
    flag(settings, &only_pc_key(bot_id))
}

pub fn only_gc_for(settings: Option<&Value>, bot_id: &str, is_jadibot: bool) -> bool {
    if !is_jadibot {
        return flag(settings, "onlyGc");
    }
    flag(settings, &only_gc_key(bot_id))
}
```

Di `mode_settings_for_bot`, setelah override mode/groups:

```rust
m.only_pc = only_pc_for(settings, bot_id, true);
m.only_gc = only_gc_for(settings, bot_id, true);
```

Tambahkan ke `pub use self::store::{...}` di `lib/oktz-wa/pipeline.rs`:
`only_gc_for, only_gc_key, only_pc_for, only_pc_key`.

- [ ] **Step 4: Jalankan test untuk memastikan lulus**

Run: `cargo test -p oktz-wa mode_settings_jadibot_isolasi_only_gc_dan_only_pc` dan `cargo test -p oktz-wa only_pc_dan_only_gc_key_per_bot_memakai_kunci_bot`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add lib/oktz-wa/pipeline/store.rs lib/oktz-wa/pipeline.rs lib/oktz-wa/pipeline/tests.rs
git commit -m "feat(jadibot): isolate onlypc and onlygc flags per bot"
```

---

### Task 2: `.onlypc` / `.onlygc` per-bot + akses controller terbatas

**Files:**
- Modify: `plugin/src/common.rs`
- Modify: `plugin/src/owner/onlypc.rs`
- Modify: `plugin/src/owner/onlygc.rs`

**Interfaces:**
- Consumes: `oktz_wa::pipeline::{only_pc_for, only_gc_for, only_pc_key, only_gc_key}`, `is_jadibot_ctx`, `is_bot_controller_ctx`.
- Produces: `pub(crate) fn can_control_owner_setting(ctx: &Ctx) -> bool` di `plugin/src/common.rs`.

- [ ] **Step 1: Tulis test gagal di `onlypc.rs` dan `onlygc.rs`**

Update helper `run` di kedua file agar `is_owner: true`; ubah assertion metadata menjadi `assert!(!p.meta.is_owner)`. Tambahkan di masing-masing:

```rust
#[test]
fn non_owner_ditolak_tanpa_mutasi() {
    let ctx = Ctx {
        prefix: ".".into(),
        command: "onlypc".into(), // "onlygc" di onlygc.rs
        sender: "628111@s.whatsapp.net".into(),
        chat: "628111@s.whatsapp.net".into(),
        text: "on".into(),
        args: vec!["on".into()],
        is_owner: false,
        settings: serde_json::json!({}),
        ..Default::default()
    };
    let r = (oktz_plugin_api::find("onlypc").unwrap().handler)(ctx);
    assert!(text_of(&r).starts_with("🚫"));
    assert!(r.mutations().is_empty());
}
```

Di `onlypc.rs` tambah:

```rust
#[test]
fn pemilik_jadibot_menulis_onlypc_hanya_untuk_botnya() {
    let ctx = Ctx {
        prefix: ".".into(),
        command: "onlypc".into(),
        sender: "628111@s.whatsapp.net".into(),
        chat: "628222@s.whatsapp.net".into(),
        text: "on".into(),
        args: vec!["on".into()],
        is_jadibot: true,
        jadibot_owner: "628111".into(),
        is_bot_controller: true,
        bot_number: "628222@s.whatsapp.net".into(),
        settings: serde_json::json!({
            "onlyGc": true,
            "onlyPc": false,
            "botOnlyGc:628222": true,
            "botOnlyPc:628222": false
        }),
        ..Default::default()
    };
    let r = (oktz_plugin_api::find("onlypc").unwrap().handler)(ctx);
    assert_eq!(setting_of(&r, "botOnlyPc:628222"), Some(serde_json::json!(true)));
    assert_eq!(setting_of(&r, "botOnlyGc:628222"), Some(serde_json::json!(false)));
    assert_eq!(setting_of(&r, "onlyPc"), None);
    assert_eq!(setting_of(&r, "onlyGc"), None);
}

#[test]
fn jadibot_bukan_controller_tidak_bisa_onlypc() {
    let ctx = Ctx {
        prefix: ".".into(),
        command: "onlypc".into(),
        sender: "628333@s.whatsapp.net".into(),
        chat: "628222@s.whatsapp.net".into(),
        text: "on".into(),
        args: vec!["on".into()],
        is_jadibot: true,
        jadibot_owner: "628111".into(),
        is_bot_controller: false,
        bot_number: "628222@s.whatsapp.net".into(),
        settings: serde_json::json!({}),
        ..Default::default()
    };
    let r = (oktz_plugin_api::find("onlypc").unwrap().handler)(ctx);
    assert!(text_of(&r).starts_with("🚫"));
    assert!(r.mutations().is_empty());
}
```

Di `onlygc.rs` tambah analog `pemilik_jadibot_menulis_onlygc_hanya_untuk_botnya`
dan `jadibot_bukan_controller_tidak_bisa_onlygc` dengan key
`botOnlyGc:628222` / `botOnlyPc:628222` dan command `onlygc`.

- [ ] **Step 2: Jalankan test untuk memastikan gagal**

Run: `cargo test -p oktz-plugins onlypc` dan `cargo test -p oktz-plugins onlygc`
Expected: FAIL karena meta masih `is_owner = true`, belum ada gate handler, dan key masih global.

- [ ] **Step 3: Implementasi**

Di `plugin/src/common.rs` dekat helper controller:

```rust
pub(crate) fn can_control_owner_setting(ctx: &Ctx) -> bool {
    ctx.is_owner || (is_jadibot_ctx(ctx) && is_bot_controller_ctx(ctx))
}
```

Di `plugin/src/owner/onlypc.rs`:
- `current_enabled(ctx)`:
```rust
oktz_wa::pipeline::only_pc_for(
    Some(&ctx.settings),
    &ctx.bot_number,
    crate::common::is_jadibot_ctx(ctx),
)
```
- `set_only_pc(ctx: &Ctx, enabled: bool) -> Reply`; untuk jadibot pakai
  `only_pc_key(&ctx.bot_number)` dan `only_gc_key(&ctx.bot_number)`, untuk main
  pakai `"onlyPc"` / `"onlyGc"`. Saat `enabled`, tulis pasangan key true/false;
  saat off hanya tulis key pc false.
- Handler: cek `if !crate::common::can_control_owner_setting(&ctx) { return Reply::text(crate::owner::public::DENIED); }` sebelum match argumen.
- Meta: ubah ke `is_owner = false`. Panggil `set_only_pc(&ctx, true/false)`.

Di `plugin/src/owner/onlygc.rs` lakukan hal sama dengan `only_gc_for`,
`only_gc_key`, `only_pc_key`, dan `set_only_gc(ctx, enabled)`; import
`crate::common::can_control_owner_setting`, `crate::common::first_keyword`.

- [ ] **Step 4: Jalankan test untuk memastikan lulus**

Run: `cargo test -p oktz-plugins onlypc` dan `cargo test -p oktz-plugins onlygc`
Expected: PASS, termasuk test lama main bot.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/common.rs plugin/src/owner/onlypc.rs plugin/src/owner/onlygc.rs
git commit -m "feat(jadibot): allow premium owner to toggle onlypc and onlygc per bot"
```

---

### Task 3: `.owner` jadibot menampilkan premium + stack contact card

**Files:**
- Modify: `plugin/src/main/owner.rs`

**Interfaces:**
- Consumes: `crate::common::{is_jadibot_ctx, jadibot_owner_ctx}`, helper `owner_numbers`, `owner_name`, `digits`, `bot_name`.
- Produces: helper privat `vcard_named(number: &str, fn_nama: &str) -> String`, `premium_owner_name(ctx: &Ctx, number: &str) -> String`, `owner_text_named(ctx: &Ctx, nama: &str) -> String`, `jadibot_owner_reply(ctx: &Ctx, premium: &str) -> Reply`.

- [ ] **Step 1: Tulis test gagal**

Tambahkan di modul test `plugin/src/main/owner.rs`:

```rust
fn ctx_jadibot(settings: Value) -> Ctx {
    let mut c = ctx(settings);
    c.is_jadibot = true;
    c.jadibot_owner = "628111".into();
    c.bot_number = "628222@s.whatsapp.net".into();
    c
}

#[test]
fn jadibot_owner_pakai_premium_dan_stack_dua_kontak() {
    let c = ctx_jadibot(serde_json::json!({"ownerNames": {"628111": "Zee"}}));
    let r = owner(c);
    let Reply::Sequence(list) = r else {
        panic!("harus sequence: {r:?}");
    };
    assert_eq!(list.len(), 2);
    let Reply::Text { text, .. } = &list[0] else {
        panic!("pesan pertama harus teks: {:?}", list[0]);
    };
    assert!(text.contains("Zee"), "{text}");
    let cs = contacts(&list[1]);
    assert_eq!(cs.len(), 2);
    assert_eq!(
        cs[0],
        "BEGIN:VCARD\nVERSION:3.0\nFN:Zee (Premium💎)\nTEL;type=CELL;type=VOICE;waid=628111:+628111\nEND:VCARD"
    );
    assert_eq!(
        cs[1],
        "BEGIN:VCARD\nVERSION:3.0\nFN:Oktz (Owner👑)\nTEL;type=CELL;type=VOICE;waid=628999:+628999\nEND:VCARD"
    );
}

#[test]
fn jadibot_owner_tanpa_owner_names_pakai_nomor_premium() {
    let c = ctx_jadibot(serde_json::json!({}));
    let r = owner(c);
    let Reply::Sequence(list) = r else {
        panic!("harus sequence: {r:?}");
    };
    let cs = contacts(&list[1]);
    assert!(cs[0].contains("FN:628111 (Premium💎)"), "{}", cs[0]);
}

#[test]
fn jadibot_owner_tidak_duplikasi_nomor_premium_di_kontak() {
    let mut c = ctx_jadibot(serde_json::json!({}));
    let mut config = cfg_with_owner();
    config.owner.number = vec!["628111".into()];
    c.config = std::sync::Arc::new(config);
    let r = owner(c);
    let Reply::Sequence(list) = r else {
        panic!("harus sequence: {r:?}");
    };
    let cs = contacts(&list[1]);
    assert_eq!(cs.len(), 1, "nomor premium tidak boleh jadi kontak owner asli kedua");
}

#[test]
fn jadibot_owner_owner_type_two_tetap_satu_stack() {
    let c = ctx_jadibot(serde_json::json!({"ownerType": 2, "ownerNames": {"628111": "Zee"}}));
    let r = owner(c);
    let Reply::Sequence(list) = r else {
        panic!("harus sequence: {r:?}");
    };
    assert_eq!(list.len(), 2);
    assert!(matches!(list[0], Reply::Text { .. }));
    let cs = contacts(&list[1]);
    assert_eq!(cs.len(), 2);
    assert!(cs[0].contains("(Premium💎)"));
    assert!(cs[1].contains("(Owner👑)"));
}
```

- [ ] **Step 2: Jalankan test untuk memastikan gagal**

Run: `cargo test -p oktz-plugins jadibot_owner_`
Expected: FAIL karena cabang jadibot belum ada.

- [ ] **Step 3: Implementasi di `plugin/src/main/owner.rs`**

Refactor `vcard` agar memanggil helper baru:

```rust
fn vcard_named(number: &str, fn_nama: &str) -> String {
    let clean = digits(number);
    format!(
        "BEGIN:VCARD\nVERSION:3.0\nFN:{fn_nama}\nTEL;type=CELL;type=VOICE;waid={clean}:+{clean}\nEND:VCARD"
    )
}
```

`vcard(ctx, number, normal)` tetap menghasilkan `fn_nama` lama lalu
`vcard_named(number, &fn_nama)`.

Tambahkan:

```rust
fn premium_owner_name(ctx: &Ctx, number: &str) -> String {
    let clean = digits(number);
    ctx.setting("ownerNames")
        .and_then(Value::as_object)
        .and_then(|m| m.get(&clean))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| clean.clone())
}

fn owner_text_named(ctx: &Ctx, nama: &str) -> String {
    ctx.tr_fill(
        "plugins.owner.msg_2",
        &[("p0", nama), ("p1", &bot_name(ctx))],
    )
}

fn jadibot_owner_reply(ctx: &Ctx, premium: &str) -> Reply {
    let premium_nama = premium_owner_name(ctx, premium);
    let premium_digits = digits(premium);
    let mut contacts = vec![vcard_named(
        premium,
        &format!("{premium_nama} (Premium💎)"),
    )];
    for n in owner_numbers(ctx)
        .into_iter()
        .filter(|n| digits(n) != premium_digits)
    {
        let nama = owner_name(ctx, &n);
        contacts.push(vcard_named(&n, &format!("{nama} (Owner👑)")));
    }
    Reply::sequence(vec![
        Reply::text(owner_text_named(ctx, &premium_nama)),
        Reply::Contacts {
            display_name: "Ini adalah owner kami".into(),
            contacts,
        },
    ])
}
```

`owner_text` memanggil `owner_text_named(ctx, &names)`. Di awal handler `owner`:

```rust
if crate::common::is_jadibot_ctx(&ctx)
    && let Some(premium) = crate::common::jadibot_owner_ctx(&ctx)
{
    return jadibot_owner_reply(&ctx, &premium);
}
```

- [ ] **Step 4: Jalankan test untuk memastikan lulus**

Run: `cargo test -p oktz-plugins owner::tests` atau `cargo test -p oktz-plugins owner`
Expected: PASS, termasuk seluruh test `.owner` bot utama.

- [ ] **Step 5: Commit**

```bash
git add plugin/src/main/owner.rs
git commit -m "feat(owner): show premium owner and stacked contacts on jadibot"
```

---

### Task 4: Test isolasi `.self`, `.public`, `.selfthisgc`, `.publicthisgc`

**Files:**
- Modify: `plugin/src/owner/public.rs`
- Modify: `plugin/src/group/selfthisgc.rs`
- Modify: `plugin/src/group/publicthisgc.rs`

**Interfaces:**
- Consumes: perilaku per-bot yang sudah ada (`botModes`, `botSelfGroups`, `botPublicGroups`) dan `can_control_group`.
- Produces: test regresi; tidak ada perubahan API.

- [ ] **Step 1: Tambah test otorisasi/isolasi yang belum ada**

Di `plugin/src/owner/public.rs`:

```rust
#[test]
fn jadibot_bukan_controller_tidak_bisa_public() {
    let ctx = Ctx {
        prefix: ".".into(),
        command: "public".into(),
        sender: "628333@s.whatsapp.net".into(),
        chat: "628222@s.whatsapp.net".into(),
        is_jadibot: true,
        jadibot_owner: "628111".into(),
        is_bot_controller: false,
        bot_number: "628222@s.whatsapp.net".into(),
        settings: serde_json::json!({}),
        ..Default::default()
    };
    let r = (oktz_plugin_api::find("public").unwrap().handler)(ctx);
    assert_eq!(text_of(&r), DENIED);
    assert!(r.mutations().is_empty());
}
```

Di `plugin/src/group/selfthisgc.rs`:

```rust
#[test]
fn jadibot_bukan_controller_tidak_bisa_selfthisgc() {
    let ctx = Ctx {
        prefix: ".".into(),
        command: "selfthisgc".into(),
        sender: "628333@s.whatsapp.net".into(),
        chat: "120363@g.us".into(),
        is_group: true,
        is_jadibot: true,
        jadibot_owner: "628111".into(),
        is_bot_controller: false,
        bot_number: "628222@s.whatsapp.net".into(),
        settings: serde_json::json!({}),
        ..Default::default()
    };
    let r = (oktz_plugin_api::find("selfthisgc").unwrap().handler)(ctx);
    assert_eq!(text_of(&r), crate::owner::public::DENIED);
    assert!(r.mutations().is_empty());
}
```

Di `plugin/src/group/publicthisgc.rs` tambah dua test:

```rust
#[test]
fn jadibot_menulis_pengaturan_grup_per_bot_tanpa_menimpa_bot_lain() {
    let ctx = Ctx {
        prefix: ".".into(),
        command: "publicthisgc".into(),
        sender: "628111@s.whatsapp.net".into(),
        chat: "120363@g.us".into(),
        is_group: true,
        is_jadibot: true,
        jadibot_owner: "628111".into(),
        is_bot_controller: true,
        bot_number: "628222@s.whatsapp.net".into(),
        settings: serde_json::json!({
            "botSelfGroups": {"628222": ["120363@g.us"], "628999": ["x@g.us"]},
            "botPublicGroups": {"628999": ["y@g.us"]}
        }),
        ..Default::default()
    };
    let r = (oktz_plugin_api::find("publicthisgc").unwrap().handler)(ctx);
    assert!(!text_of(&r).starts_with("🚫"));
    let self_map = setting_of(&r, "botSelfGroups");
    assert_eq!(list_of(&self_map["628999"]), ["x@g.us"]);
    assert!(list_of(&self_map["628222"]).is_empty());
    let public_map = setting_of(&r, "botPublicGroups");
    assert_eq!(list_of(&public_map["628999"]), ["y@g.us"]);
    assert_eq!(list_of(&public_map["628222"]), ["120363@g.us"]);
}

#[test]
fn jadibot_bukan_controller_tidak_bisa_publicthisgc() {
    let ctx = Ctx {
        prefix: ".".into(),
        command: "publicthisgc".into(),
        sender: "628333@s.whatsapp.net".into(),
        chat: "120363@g.us".into(),
        is_group: true,
        is_jadibot: true,
        jadibot_owner: "628111".into(),
        is_bot_controller: false,
        bot_number: "628222@s.whatsapp.net".into(),
        settings: serde_json::json!({}),
        ..Default::default()
    };
    let r = (oktz_plugin_api::find("publicthisgc").unwrap().handler)(ctx);
    assert_eq!(text_of(&r), crate::owner::public::DENIED);
    assert!(r.mutations().is_empty());
}
```

- [ ] **Step 2: Jalankan test**

Run: `cargo test -p oktz-plugins jadibot_` dan `cargo test -p oktz-plugins publicthisgc` dan `cargo test -p oktz-plugins selfthisgc`
Expected: PASS. Jika ada yang gagal karena perilaku lama, perbaiki hanya gate yang relevan tanpa membuka plugin owner lain.

- [ ] **Step 3: Commit**

```bash
git add plugin/src/owner/public.rs plugin/src/group/selfthisgc.rs plugin/src/group/publicthisgc.rs
git commit -m "test(jadibot): cover per-bot group and mode access gates"
```

---

### Task 5: Verifikasi, commit final, release

- [ ] **Step 1: Format dan check/clippy**

Run:

```bash
cargo fmt --all
cargo check --workspace
cargo clippy --release --all-targets
```

Expected: `cargo check` sukses; clippy sesuai kemampuan mesin (AGENTS.md menyarankan CI bila lokal terbatas).

- [ ] **Step 2: Test terfokus**

Run:

```bash
cargo test -p oktz-wa mode_settings_jadibot
cargo test -p oktz-wa only_pc_dan_only_gc_key_per_bot
cargo test -p oktz-plugins onlypc
cargo test -p oktz-plugins onlygc
cargo test -p oktz-plugins jadibot_owner_
cargo test -p oktz-plugins publicthisgc
cargo test -p oktz-plugins selfthisgc
```

Expected: semua PASS.

- [ ] **Step 3: Commit docs + push + tag release**

Pastikan identitas `OktzO <oktznih@outlook.com>` dan `git config core.hooksPath .githooks`. Commit perubahan kode + dokumen, push ke branch utama, lalu push tag versi berikutnya (setelah `v0.4.114`, gunakan `v0.4.115`), verifikasi workflow release sukses dan asset `oktz-linux-x64`, `oktz-linux-x64-static`, `ffmpeg-linux-x64-static.gz` + `.sha256` ada di Release.
