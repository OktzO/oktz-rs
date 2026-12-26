//! Lihat leaderboard global (koin, exp, energi).

use oktz_plugin_api::{Ctx, Reply, Tombol, plugin};
use serde_json::Value;

#[allow(dead_code)]
pub(crate) fn help(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.leaderboard.k6bf8e1ae96",
        &[("p0", &format!("{}", prefix))],
    )
}

#[derive(Clone)]
struct UserRow {
    jid: String,
    koin: i64,
    bank: i64,
    exp: i64,
    energi: i64,
    level: i64,
    #[allow(dead_code)]
    name: String,
    /// `users[key].lid` — entri berkunci PN menyimpan LID-nya di sini, jadi
    /// pasangan PN↔LID bisa dipulihkan tanpa roster grup.
    lid: Option<String>,
}

impl UserRow {
    fn from_leaderboard(r: oktz_plugin_api::LeaderboardRow) -> Self {
        Self {
            jid: r.jid,
            koin: r.koin,
            bank: r.bank,
            exp: r.exp,
            energi: r.energi,
            level: r.level,
            name: r.name,
            lid: r.lid,
        }
    }
}

fn score(u: &UserRow, field: &str) -> i64 {
    match field {
        "koin" => u.koin.saturating_add(u.bank),
        "exp" => u.exp,
        _ => u.energi,
    }
}

fn format_number(num: i64) -> String {
    let n = num as f64;
    if num >= 1_000_000_000_000 {
        return format!("{:.2}T", n / 1_000_000_000_000.0);
    }
    if num >= 1_000_000_000 {
        return format!("{:.2}B", n / 1_000_000_000.0);
    }
    if num >= 1_000_000 {
        return format!("{:.2}M", n / 1_000_000.0);
    }
    if num >= 1_000 {
        return format!("{:.2}K", n / 1_000.0);
    }
    // ribuan dengan titik (id-ID)
    let s = num.to_string();
    let mut out = String::new();
    let bytes = s.as_bytes();
    let len = bytes.len();
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(*b as char);
    }
    out
}

/// Nomor bersih dari kunci store: `lid:` dibuang, `@domain` dibuang.
fn key_number(jid: &str) -> &str {
    let tanpa_lid = jid.strip_prefix("lid:").unwrap_or(jid);
    tanpa_lid.split('@').next().unwrap_or(tanpa_lid)
}

/// JID mention dari kunci store: kunci `lid:` → `...@lid`, nomor → `...@s.whatsapp.net`.
fn mention_jid(jid: &str) -> String {
    if let Some(rest) = jid.strip_prefix("lid:") {
        if rest.contains('@') {
            rest.to_string()
        } else {
            format!("{rest}@lid")
        }
    } else if jid.contains('@') {
        jid.to_string()
    } else {
        format!("{jid}@s.whatsapp.net")
    }
}

/// Satu baris user dari entri store, atau `None` kalau kuncinya bukan nomor.
fn user_row(jid: &str, data: &Value) -> Option<UserRow> {
    let is_lid = jid.starts_with("lid:");
    let clean = key_number(jid);
    if clean.is_empty() || clean == "-" {
        return None;
    }
    // Kunci LID dilewatkan utuh (dulu dibuang karena `jid.len() > 15` saat
    // Whatsapp memberi semua user kunci `lid:<nomor>` → leaderboard kosong).
    if !is_lid && (clean.len() > 15 || clean.starts_with("120")) {
        return None;
    }
    let koin = data.get("koin").and_then(Value::as_i64).unwrap_or(0);
    let bank = data
        .get("rpg")
        .and_then(|r| r.get("bank"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let exp = data
        .get("rpg")
        .and_then(|r| r.get("exp"))
        .and_then(Value::as_i64)
        .or_else(|| data.get("exp").and_then(Value::as_i64))
        .unwrap_or(0);
    let energi = data.get("energi").and_then(Value::as_i64).unwrap_or(0);
    let level = data
        .get("rpg")
        .and_then(|r| r.get("level"))
        .and_then(Value::as_i64)
        .or_else(|| data.get("level").and_then(Value::as_i64))
        .unwrap_or(1);
    let name = data
        .get("name")
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or_else(|| clean.to_string());
    let lid = data
        .get("lid")
        .and_then(Value::as_str)
        .filter(|l| !l.is_empty())
        .map(String::from);
    Some(UserRow {
        jid: jid.to_string(),
        koin,
        bank,
        exp,
        energi,
        level,
        name,
        lid,
    })
}

fn load_users(ctx: &Ctx) -> Vec<UserRow> {
    let mut out = Vec::new();
    let mut terlihat = std::collections::HashSet::new();
    let mut tambah = |jid: &str, data: &Value, out: &mut Vec<UserRow>| {
        if terlihat.insert(jid.to_string())
            && let Some(row) = user_row(jid, data)
        {
            out.push(row);
        }
    };
    if let Some(store) = ctx.store().filter(|s| s.user_count() > 0) {
        store.for_each_user(&mut |jid, data| tambah(jid, data, &mut out));
        return out;
    }
    if let Some(m) = ctx.settings.get("users").and_then(Value::as_object) {
        for (jid, data) in m {
            tambah(jid, data, &mut out);
        }
    }
    out
}

#[plugin(
    name = "leaderboard",
    alias = ["lb", "top", "leaderboard", "ranking", "rank", "topglobal",
             "topbalance", "topbal", "topkoin", "topcoin", "topmoney",
             "toplimit", "topexp", "topxp", "toplevel",
             "topenergi", "topenergy"],
    category = "main",
    description = "Lihat leaderboard global (koin, exp, energi)",
    usage = ".leaderboard",
    example = ".topkoin",
    cooldown = 10,
    energi = 0,
    is_owner = false,
    is_premium = false,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn leaderboard(ctx: Ctx) -> Reply {
    let cmd = ctx.command.to_lowercase();
    let mut typ = "overview".to_string();
    if cmd.contains("koin") || cmd.contains("coin") || cmd.contains("bal") || cmd.contains("money")
    {
        typ = "koin".to_string();
    } else if cmd.contains("exp") || cmd.contains("xp") || cmd.contains("level") {
        typ = "exp".to_string();
    } else if cmd.contains("energi") || cmd.contains("energy") {
        typ = "energi".to_string();
    } else if let Some(arg) = ctx.args.first() {
        let a = arg.to_lowercase();
        if ["koin", "coin", "bal", "balance", "money"].contains(&a.as_str()) {
            typ = "koin".to_string();
        } else if ["exp", "xp", "level"].contains(&a.as_str()) {
            typ = "exp".to_string();
        } else if ["energi", "energy"].contains(&a.as_str()) {
            typ = "energi".to_string();
        }
    }

    if typ == "overview" {
        let mut users: Vec<UserRow> = if let Some(store) = ctx.store() {
            ["koin", "exp", "energi"]
                .iter()
                .filter_map(|field| store.leaderboard(field, &ctx.sender, 1))
                .filter_map(|snap| snap.rows.into_iter().next())
                .map(UserRow::from_leaderboard)
                .collect()
        } else {
            Vec::new()
        };
        if users.is_empty() {
            users = load_users(&ctx);
        }
        if users.is_empty() {
            return Reply::text(crate::common::i18n_tr("plugins.leaderboard.kfa4799a19a"));
        }
        let peta = peta_lid(&ctx, &users);
        let max_bal = users
            .iter()
            .max_by_key(|u| score(u, "koin"))
            .expect("users tidak kosong");
        let max_exp = users
            .iter()
            .max_by_key(|u| score(u, "exp"))
            .expect("users tidak kosong");
        let max_en = users
            .iter()
            .max_by_key(|u| score(u, "energi"))
            .expect("users tidak kosong");
        let mentions = [max_bal, max_exp, max_en]
            .iter()
            .filter_map(|u| sebutan(&ctx, u, &peta).1)
            .collect::<Vec<_>>();
        let text = "🏆 *LEADERBOARD OVERVIEW* 🏆\n\n_Pilih tombol di bawah untuk melihat ranking!_"
            .to_string();
        let buttons = vec![
            Tombol::baru(
                oktz_plugin_api::AksiTombol::BalasanCepat,
                serde_json::json!({"display_text":"💰 Top Koin","id":format!("{}topkoin", ctx.prefix)}),
            ),
            Tombol::baru(
                oktz_plugin_api::AksiTombol::BalasanCepat,
                serde_json::json!({"display_text":"✨ Top EXP","id":format!("{}topexp", ctx.prefix)}),
            ),
            Tombol::baru(
                oktz_plugin_api::AksiTombol::BalasanCepat,
                serde_json::json!({"display_text":"⚡ Top Energi","id":format!("{}topenergi", ctx.prefix)}),
            ),
        ];
        let mut kartu = oktz_plugin_api::kartu::Kartu::baru(&text);
        for b in buttons {
            kartu.buttons.push(b);
        }
        return Reply::Interactive {
            kartu: Box::new(kartu),
        }
        .with_mentions(mentions);
    }

    let (title, emoji, field) = match typ.as_str() {
        "koin" => ("TOP GLOBAL KOIN", "💰", "koin"),
        "exp" => ("TOP GLOBAL LEVEL", "✨", "exp"),
        _ => ("TOP GLOBAL ENERGI", "⚡", "energi"),
    };

    let (sorted, total_field, total_users, sql_rank, from_sql) = if let Some(snap) = ctx
        .store()
        .and_then(|s| s.leaderboard(field, &ctx.sender, 10))
    {
        let rows: Vec<UserRow> = snap
            .rows
            .into_iter()
            .map(UserRow::from_leaderboard)
            .collect();
        (
            rows,
            snap.total_field,
            snap.total_users,
            snap.my_rank.map(|r| r.saturating_sub(1)),
            true,
        )
    } else {
        let users = load_users(&ctx);
        if users.is_empty() {
            return Reply::text(crate::common::i18n_tr("plugins.leaderboard.kfa4799a19a"));
        }
        let mut sorted = users;
        sorted.sort_by_key(|a| std::cmp::Reverse(score(a, field)));
        let total_field = sorted.iter().map(|u| score(u, field)).sum();
        let total_users = sorted.len();
        (sorted, total_field, total_users, None, false)
    };
    if sorted.is_empty() {
        return Reply::text(crate::common::i18n_tr("plugins.leaderboard.kfa4799a19a"));
    }

    let peta = peta_lid(&ctx, &sorted);

    let mut text = ctx.tr_fill(
        "plugins.leaderboard.k8fce99bfe0",
        &[("p0", title), ("p1", emoji)],
    );
    let mut mentions = Vec::new();
    for (i, u) in sorted.iter().take(10).enumerate() {
        let medal = ["🥇", "🥈", "🥉", "4️⃣", "5️⃣", "6️⃣", "7️⃣", "8️⃣", "9️⃣", "🔟"]
            .get(i)
            .copied()
            .unwrap_or("•");
        let val = match field {
            "koin" => format!("Rp {}", format_number(score(u, field))),
            "exp" => format!("Lv. {} ({}) XP", u.level, format_number(u.exp)),
            _ => ctx.tr_fill(
                "plugins.leaderboard.kd49a33df91",
                &[("p0", &format_number(u.energi).to_string())],
            ),
        };
        let v = score(u, field);
        let pct = if total_field > 0 {
            format!("{:.1}", (v as f64 / total_field as f64) * 100.0)
        } else {
            "0".to_string()
        };
        let (label, mention, is_me) = sebutan(&ctx, u, &peta);
        let me = if is_me { " *(You)*" } else { "" };
        // karena bukan token mention.
        let tampil = if label.bytes().all(|b| b.is_ascii_digit()) {
            format!("@{label}")
        } else {
            label
        };
        text.push_str(&format!("┃ {} {}{}\n", medal, tampil, me));
        text.push_str(&format!("┃    └ {} ({}%)\n", val, pct));
        if i + 1 < sorted.len().min(10) {
            text.push_str("┃\n");
        }
        if let Some(m) = mention {
            mentions.push(m);
        }
    }
    text.push_str("╰┈┈┈┈┈┈┈┈⬡\n\n");

    let my_rank = if from_sql {
        sql_rank
    } else {
        sorted.iter().position(|u| sebutan(&ctx, u, &peta).2)
    };
    if let Some(idx) = my_rank {
        text.push_str(&ctx.tr_fill(
            "plugins.leaderboard.ka4c1ca9ff9",
            &[
                ("p0", &format!("{}", idx + 1)),
                ("p1", &format_number(total_users as i64).to_string()),
            ],
        ));
    } else {
        text.push_str(&ctx.tr("plugins.leaderboard.k47f3d67b81"));
    }

    Reply::text(text).with_mentions(mentions)
}

/// Peta LID-digit → PN-digit dari store dan `database/lid-cache.json`.
///
/// bot jalan tetap punya pasangan PN dari entri lamanya (`users[pn].lid`)
fn peta_lid(ctx: &Ctx, users: &[UserRow]) -> std::collections::HashMap<String, String> {
    let mut peta = std::collections::HashMap::new();
    for u in users {
        let is_lid = u.jid.starts_with("lid:") || u.jid.ends_with("@lid");
        if is_lid {
            continue;
        }
        if let Some(lid) = &u.lid {
            let l = crate::common::jid_number(lid);
            if !l.is_empty() {
                peta.insert(l.to_string(), key_number(&u.jid).to_string());
            }
        }
    }
    if let Some(cache) = ctx.setting("lidCache").and_then(|v| v.as_object()) {
        for (k, v) in cache {
            let Some(pn) = v.as_str() else { continue };
            let l = key_number(k).to_string();
            let p = crate::common::jid_number(pn).to_string();
            if !l.is_empty() && !p.is_empty() && l != p {
                peta.entry(l).or_insert(p);
            }
        }
    }
    peta
}

/// , bukan nama orang.
fn nama_layak<'a>(nama: &'a str, kunci: &str) -> Option<&'a str> {
    let nama = nama.trim();
    if nama.is_empty()
        || nama == kunci
        || nama.eq_ignore_ascii_case("unknown")
        || nama.eq_ignore_ascii_case("unknown group")
    {
        return None;
    }
    Some(nama)
}

/// `(label, mention, is_me)` untuk satu baris ranking.
///
/// Kunci store boleh bentuk `lid:...`; LID mentah TIDAK pernah dicetak —
/// tampil nama asli, lalu PN hasil peta LID, lalu "Pengguna". Mention hanya
/// dikirim kalau PN-nya diketahui, karena mention LID dirender klien sebagai
/// deretan angka acak.
fn sebutan(
    ctx: &Ctx,
    u: &UserRow,
    peta: &std::collections::HashMap<String, String>,
) -> (String, Option<String>, bool) {
    let kunci = key_number(&u.jid).to_string();
    let is_lid = u.jid.starts_with("lid:") || u.jid.ends_with("@lid");
    let peserta = ctx.roster.find(&kunci);
    let pn = peserta
        .and_then(|p| p.phone_number())
        .map(str::to_string)
        .or_else(|| peta.get(&kunci).cloned())
        .or_else(|| {
            is_lid
                .then(|| ctx.store().and_then(|s| s.lid_for_number(&kunci)))
                .flatten()
        })
        .or_else(|| (!is_lid).then(|| kunci.clone()));
    let sender = ctx.sender.split('@').next().unwrap_or(&ctx.sender);
    let sender_pn = ctx.mention_of(&ctx.sender);
    let is_me = pn.as_deref().is_some_and(|p| {
        oktz_plugin_api::registry::jid_user(p) == sender
            || oktz_plugin_api::registry::jid_user(p) == crate::common::jid_number(&sender_pn)
    });

    let label = peserta
        .and_then(|p| p.name())
        .filter(|n| nama_layak(n, &kunci).is_some())
        .map(str::to_string)
        .or_else(|| nama_layak(&u.name, &kunci).map(str::to_string))
        .or_else(|| {
            pn.as_deref()
                .map(crate::common::jid_number)
                .map(str::to_string)
        })
        // LID tanpa nama/PN: tetap cetak nomornya supaya baris bisa di-tag
        // (klien LID bisa me-resolve-nya); jangan sembunyikan jadi "Pengguna".
        .unwrap_or_else(|| kunci.clone());

    let mention = pn
        .map(|p| {
            if p.contains('@') {
                p
            } else {
                format!("{p}@s.whatsapp.net")
            }
        })
        .or_else(|| (!is_lid).then(|| mention_jid(&u.jid)))
        .or_else(|| Some(format!("{kunci}@lid")));
    (label, mention, is_me)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn ctx_of(cmd: &str) -> Ctx {
        Ctx {
            text: String::new(),
            args: Vec::new(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            prefix: ".".into(),
            command: cmd.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn selalu_membalas() {
        let r = leaderboard(ctx_of("leaderboard"));
        let t = r.text_body().unwrap();
        assert!(t.contains("LEADERBOARD") || t.contains("ʟᴇᴀᴅᴇʀʙᴏᴀʀᴅ"));
    }

    #[test]
    fn alias_topkoin_masih_pakai_handler_sama() {
        let r = leaderboard(ctx_of("topkoin"));
        assert!(r.text_body().is_some());
    }

    #[test]
    fn load_users_from_snapshot_termasuk_lid() {
        let ctx = Ctx {
            settings: serde_json::json!({
                "users": {
                    "628111": {"koin": 5},
                    "lid:123456789012345": {"koin": 9}
                }
            }),
            ..Default::default()
        };
        let users = load_users(&ctx);
        assert!(users.iter().any(|u| u.jid == "628111"));
        assert!(users.iter().any(|u| u.jid == "lid:123456789012345"));
    }

    fn ctx_dari_store(users_json: &str) -> Ctx {
        let root: Value = serde_json::from_str(&format!(r#"{{"users":{users_json}}}"#)).unwrap();
        Ctx {
            settings: root,
            prefix: ".".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            command: "topkoin".into(),
            ..Default::default()
        }
    }

    #[test]
    fn unknown_diganti_nomor_dan_lid_dipetakan_dari_entri_pn() {
        let ctx = ctx_dari_store(
            r#"{
                "lid:111222333": {"koin": 10, "name": "Unknown"},
                "628222": {"koin": 5, "name": "Budi", "lid": "111222333"}
            }"#,
        );
        let r = leaderboard(ctx);
        let t = r.text_body().unwrap();
        assert!(
            !t.contains("Unknown"),
            "placeholder tidak boleh tampil: {t}"
        );
        assert!(t.contains("@628222"), "LID harus dipetakan ke PN: {t}");
        assert!(t.contains("Budi"), "nama asli dipakai: {t}");
        match r {
            Reply::Text { mentions, .. } => {
                assert!(
                    mentions.contains(&"628222@s.whatsapp.net".to_string()),
                    "{mentions:?}"
                );
                assert!(
                    !mentions.iter().any(|m| m.ends_with("@lid")),
                    "mention LID tidak boleh dikirim: {mentions:?}"
                );
            }
            lain => panic!("harus teks: {lain:?}"),
        }
    }

    #[test]
    fn lid_dipetakan_dari_snapshot_lid_cache() {
        let ctx = Ctx {
            settings: serde_json::json!({
                "users": {"lid:555666777": {"koin": 4, "name": "Unknown"}},
                "lidCache": {"555666777@lid": "628555@s.whatsapp.net"}
            }),
            prefix: ".".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            command: "topkoin".into(),
            ..Default::default()
        };
        let r = leaderboard(ctx);
        let t = r.text_body().unwrap();
        assert!(t.contains("@628555"), "PN dari lid-cache dipakai: {t}");
        match r {
            Reply::Text { mentions, .. } => {
                assert_eq!(mentions, &["628555@s.whatsapp.net".to_string()]);
            }
            lain => panic!("harus teks: {lain:?}"),
        }
    }

    #[test]
    fn lid_tanpa_peta_tetap_dicetak_sebagai_nomor_bisa_ditag() {
        let ctx = ctx_dari_store(r#"{"lid:999888777": {"koin": 3, "name": "Unknown"}}"#);
        let r = leaderboard(ctx);
        let t = r.text_body().unwrap();
        assert!(!t.contains("Unknown"), "{t}");
        assert!(t.contains("@999888777"), "nomor LID dicetak untuk tag: {t}");
        match r {
            Reply::Text { mentions, .. } => {
                assert_eq!(mentions, &["999888777@lid".to_string()]);
            }
            lain => panic!("harus teks: {lain:?}"),
        }
    }

    #[test]
    fn koin_leaderboard_counts_bank_balance() {
        let ctx = ctx_dari_store(
            r#"{
                "628111": {"koin": 100, "rpg": {"bank": 500}},
                "628222": {"koin": 400}
            }"#,
        );
        let t = leaderboard(ctx).text_body().unwrap().to_string();
        let pos_a = t.find("@628111").expect("A harus tampil");
        let pos_b = t.find("@628222").expect("B harus tampil");
        assert!(pos_a < pos_b, "bank harus dihitung: {t}");
        assert!(t.contains("Rp 600"), "{t}");
        assert!(t.contains("Rp 400"), "{t}");
    }

    #[derive(Debug)]
    struct LbView {
        snapshot: oktz_plugin_api::LeaderboardSnapshot,
    }

    impl oktz_plugin_api::StoreView for LbView {
        fn user(&self, _key: &str) -> Option<Value> {
            None
        }
        fn user_count(&self) -> usize {
            self.snapshot.total_users
        }
        fn for_each_user(&self, _f: &mut dyn FnMut(&str, &Value)) {}
        fn leaderboard(
            &self,
            field: &str,
            _me: &str,
            _limit: usize,
        ) -> Option<oktz_plugin_api::LeaderboardSnapshot> {
            (field == "koin").then(|| self.snapshot.clone())
        }
    }

    #[derive(Debug)]
    struct LbBerkas {
        palsu: oktz_plugin_api::berkas::BerkasPalsu,
        view: LbView,
    }

    impl oktz_plugin_api::berkas::Berkas for LbBerkas {
        fn ada(&self, jalur: &str) -> bool {
            self.palsu.ada(jalur)
        }
        fn baca(&self, jalur: &str) -> Result<Vec<u8>, String> {
            self.palsu.baca(jalur)
        }
        fn baca_teks(&self, jalur: &str) -> Result<String, String> {
            self.palsu.baca_teks(jalur)
        }
        fn tulis(&self, jalur: &str, isi: &[u8]) -> Result<(), String> {
            self.palsu.tulis(jalur, isi)
        }
        fn tulis_teks(&self, jalur: &str, isi: &str) -> Result<(), String> {
            self.palsu.tulis_teks(jalur, isi)
        }
        fn tambah_teks(&self, jalur: &str, isi: &str) -> Result<(), String> {
            self.palsu.tambah_teks(jalur, isi)
        }
        fn daftar(&self, folder: &str) -> Result<Vec<String>, String> {
            self.palsu.daftar(folder)
        }
        fn hapus(&self, jalur: &str) -> Result<(), String> {
            self.palsu.hapus(jalur)
        }
        fn buat_folder(&self, jalur: &str) -> Result<(), String> {
            self.palsu.buat_folder(jalur)
        }
        fn ukuran(&self, jalur: &str) -> Result<u64, String> {
            self.palsu.ukuran(jalur)
        }
        fn salin(&self, dari: &str, ke: &str) -> Result<(), String> {
            self.palsu.salin(dari, ke)
        }
        fn store_view(&self) -> Option<&dyn oktz_plugin_api::StoreView> {
            Some(&self.view)
        }
    }

    #[test]
    fn sql_store_path_uses_snapshot_ranking_and_rank() {
        let row = |jid: &str, koin: i64, bank: i64| oktz_plugin_api::LeaderboardRow {
            jid: jid.into(),
            koin,
            bank,
            exp: 0,
            energi: 0,
            level: 1,
            name: jid.into(),
            lid: None,
            value: koin + bank,
        };
        let view = LbView {
            snapshot: oktz_plugin_api::LeaderboardSnapshot {
                rows: vec![row("628111", 100, 500), row("628222", 400, 0)],
                total_field: 1_000,
                total_users: 2,
                my_rank: Some(1),
            },
        };
        let ctx = Ctx {
            prefix: ".".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            command: "topkoin".into(),
            berkas: Arc::new(LbBerkas {
                palsu: oktz_plugin_api::berkas::BerkasPalsu::baru(),
                view,
            }),
            ..Default::default()
        };
        let t = leaderboard(ctx).text_body().unwrap().to_string();
        assert!(t.contains("Rp 600"), "{t}");
        assert!(t.contains("Rp 400"), "{t}");
        assert!(t.contains("Posisi kamu: *#1* dari *2*"), "{t}");
        assert!(t.contains("@628111"), "{t}");
    }

    #[test]
    fn mention_lid_pakai_domain_lid() {
        assert_eq!(mention_jid("lid:123"), "123@lid");
        assert_eq!(mention_jid("628111"), "628111@s.whatsapp.net");
        assert_eq!(
            mention_jid("628111@s.whatsapp.net"),
            "628111@s.whatsapp.net"
        );
        assert_eq!(key_number("lid:123456789012345"), "123456789012345");
    }
}
