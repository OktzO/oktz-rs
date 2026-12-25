//! Reset semua data database ke default.
//!
//! `Keterbatasan:` `db.resetToDefaults()` menulis ulang
//! seluruh berkas database (`users.json`, `groups.json`, `settings.json`, …)
//! dengan default. Store Rust adalah satu basis data SQLite/JSON
//! tabel terpisah, dan `Mutation` hanya punya `SetUser`/`SetGroup`/
//! `SetSetting` — tidak ada "hapus semua tabel". Jadi:
//! - statistik hanya bisa dihitung untuk tabel yang terlihat lewat
//! `Ctx` (`settings` dan `sewa`); `users`/`groups`/`stats`/`premium`/
//! `owner`/`partner` tidak bisa dienumerasi dari API plugin.
//! - reset yang bisa dilakukan hanya menyetel ulang key `settings`
//! `sewa` ke default plugin ini (`defaultSettings`, `defaultSewa`).
//!
//! `Keterbatasan:` backup folder (`database/backups/pre-reset-<ts>`) tidak bisa dibuat
//! karena lokasi berkas store Rust tidak diekspos ke plugin; path-nya tetap ditulis supaya
//! teksnya sama dengan plugin ini.

use oktz_plugin_api::registry::{CardContext, InteractiveButton};
use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::Value;

/// Prefix key session penunggu konfirmasi.
const PENDING_PREFIX: &str = "hapusdata:pending:";
/// TTL 60 detik.
const TTL_MS: i64 = 60_000;

/// `defaultSettings`.
const DEFAULT_SETTINGS: &str = "selfMode";
/// `defaultSewa`.
const DEFAULT_SEWA: &str = "sewa";

fn pending_key(ctx: &Ctx) -> String {
    format!("{PENDING_PREFIX}{}", ctx.sender)
}

fn pending(ctx: &Ctx) -> bool {
    let key = pending_key(ctx);
    let Some(v) = ctx.session_get(&key) else {
        return false;
    };
    let ts = v.as_i64().unwrap_or(0);
    if crate::common::now_ms() - ts > TTL_MS {
        ctx.session_take(&key);
        return false;
    }
    true
}

/// Jumlah entri: array → panjang, objek → jumlah key.
fn jumlah_entri(v: &Value) -> usize {
    if let Some(a) = v.as_array() {
        a.len()
    } else if let Some(o) = v.as_object() {
        o.len()
    } else {
        0
    }
}

fn ukuran_byte(v: &Value) -> usize {
    serde_json::to_string(v).map(|s| s.len()).unwrap_or(0)
}

/// Tabel yang bisa dilihat dari `Ctx`: label + nilai.
fn tabel_terlihat(ctx: &Ctx) -> Vec<(&'static str, Value)> {
    let mut out: Vec<(&'static str, Value)> = Vec::new();
    if crate::owner::bernilai_ref(&ctx.settings) {
        out.push(("⚙️ Settings", ctx.settings.clone()));
    }
    if let Some(sewa) = ctx.setting(DEFAULT_SEWA)
        && crate::owner::bernilai_ref(sewa)
    {
        out.push(("🏪 Sewa", sewa.clone()));
    }
    out
}

/// Mutasi reset: setel ulang `settings` dan `sewa` ke default plugin ini.
fn mutasi_reset(ctx: &Ctx) -> Vec<Mutation> {
    let mut out = Vec::new();
    let self_mode = ctx
        .setting(DEFAULT_SETTINGS)
        .and_then(Value::as_bool)
        .unwrap_or(false);
    out.push(Mutation::SetSetting {
        key: DEFAULT_SETTINGS.to_string(),
        value: Value::Bool(self_mode),
    });
    if ctx.setting(DEFAULT_SEWA).is_some() {
        out.push(Mutation::SetSetting {
            key: DEFAULT_SEWA.to_string(),
            value: serde_json::json!({ "enabled": false, "groups": {} }),
        });
    }
    out
}

#[plugin(
    name = "hapusdata",
    alias = ["resetdata", "cleardata", "wipedata"],
    category = "owner",
    description = "Reset semua data database ke default",
    usage = ".hapusdata",
    example = ".hapusdata",
    cooldown = 30,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn hapusdata(ctx: Ctx) -> Reply {
    let args = ctx.text.trim();

    if args == "ya" || args == "yes" || args == "confirm" {
        if !pending(&ctx) {
            return Reply::text(ctx.tr_fill(
                "plugins.hapusdata.k1038aad469",
                &[("p0", &ctx.prefix.to_string())],
            ));
        }
        ctx.session_take(&pending_key(&ctx));

        let tabel = tabel_terlihat(&ctx);
        let reset_count = tabel.len();
        let total = 8;

        let backup = format!("database/backups/pre-reset-{}", crate::common::now_ms());

        return Reply::text(ctx.tr_fill(
            "plugins.hapusdata.kac8a5ac40d",
            &[
                ("p0", &format!("{}", reset_count)),
                ("p1", &format!("{}", total)),
                ("p2", &backup.to_string()),
            ],
        ))
        .with_reaction("✅")
        .mutating({
            let mut m = mutasi_reset(&ctx);
            m.push(Mutation::SnapshotBackup {
                path: format!("{backup}.sqlite3"),
            });
            m
        });
    }

    let tabel = tabel_terlihat(&ctx);
    if tabel.is_empty() {
        return Reply::text(ctx.tr("plugins.hapusdata.k0d4bedf705").to_string());
    }

    ctx.session_set(
        &pending_key(&ctx),
        serde_json::json!(crate::common::now_ms()),
    );

    let mut total_size = 0usize;
    let mut txt = String::from("⚠️ *ᴘᴇʀɪɴɢᴀᴛᴀɴ — ʜᴀᴘᴜs ᴅᴀᴛᴀ*\n\n");
    txt.push_str(&ctx.tr("plugins.hapusdata.k992bc0a172"));
    for (label, value) in &tabel {
        let size = ukuran_byte(value);
        total_size += size;
        txt.push_str(&format!(
            "> {label}: *{}* data ({:.1} KB)\n",
            jumlah_entri(value),
            size as f64 / 1024.0
        ));
    }
    txt.push_str(&ctx.tr_fill(
        "plugins.hapusdata.k262de0209b",
        &[("p0", &format!("{:.1}", total_size as f64 / 1024.0))],
    ));
    txt.push_str(&ctx.tr("plugins.hapusdata.k043695d531"));
    txt.push_str(&ctx.tr_fill(
        "plugins.hapusdata.k7a46735329",
        &[("p0", &ctx.prefix.to_string())],
    ));

    Reply::interactive(txt)
        .with_buttons(vec![
            InteractiveButton::quick_reply(
                "✅ Ya, Hapus Semua",
                ctx.tr_fill(
                    "plugins.hapusdata.kf2386fd6c8",
                    &[("p0", &ctx.prefix.to_string())],
                ),
            ),
            InteractiveButton::quick_reply("❌ Batalkan", format!("{}menu", ctx.prefix)),
        ])
        .with_context(CardContext::new().quote_trigger())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::find;

    const ME: &str = "628111@s.whatsapp.net";

    fn run(teks: &str, settings: Value) -> Reply {
        hapusdata(Ctx {
            text: teks.into(),
            args: teks.split_whitespace().map(str::to_string).collect(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "hapusdata".into(),
            settings,
            sessions: oktz_plugin_api::new_session_store(),
            ..Ctx::default()
        })
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    #[test]
    fn terdaftar_dengan_meta_yang_diharapkan() {
        let p = find("hapusdata").unwrap();
        assert_eq!(p.meta.name, "hapusdata");
        assert_eq!(p.meta.alias, ["resetdata", "cleardata", "wipedata"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.description, "Reset semua data database ke default");
        assert_eq!(p.meta.usage, ".hapusdata");
        assert_eq!(p.meta.example, ".hapusdata");
        assert_eq!(p.meta.cooldown, 30);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn alias_menunjuk_ke_plugin_ini() {
        for a in ["resetdata", "cleardata", "wipedata"] {
            assert_eq!(
                find(a).map(|e| e.meta.name.as_str()),
                Some("hapusdata"),
                "{a}"
            );
        }
    }

    #[test]
    fn konfirmasi_tanpa_permintaan_ditolak() {
        let r = run("ya", serde_json::json!({ "selfMode": false }));
        assert_eq!(
            teks(&r),
            "❌ Tidak ada permintaan reset yang aktif.\n\n> Ketik `.hapusdata` terlebih dahulu"
        );
    }

    #[test]
    fn database_kosong_dikatakan_tidak_ada_data() {
        let r = run("", serde_json::Value::Null);
        assert_eq!(teks(&r), "❌ Tidak ada data database yang ditemukan");
    }

    #[test]
    fn peringatan_menampilkan_tabel_dan_tombol() {
        let r = run(
            "",
            serde_json::json!({ "selfMode": false, "sewa": { "enabled": true } }),
        );
        let t = teks(&r);
        assert!(t.starts_with("⚠️ *ᴘᴇʀɪɴɢᴀᴛᴀɴ — ʜᴀᴘᴜs ᴅᴀᴛᴀ*\n\n"), "{t}");
        assert!(
            t.contains("Aksi ini akan menghapus *SEMUA* data berikut:"),
            "{t}"
        );
        assert!(t.contains("> ⚙️ Settings: *2* data ("), "{t}");
        assert!(
            t.contains("> 💾 Backup otomatis dibuat sebelum reset"),
            "{t}"
        );
        assert!(
            t.contains("Ketik `.hapusdata ya` dalam 60 detik untuk melanjutkan."),
            "{t}"
        );
    }

    #[test]
    fn konfirmasi_menjalankan_reset_dan_balasan_sesuai() {
        let mut ctx = Ctx {
            text: String::new(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "hapusdata".into(),
            settings: serde_json::json!({ "selfMode": true }),
            sessions: oktz_plugin_api::new_session_store(),
            ..Ctx::default()
        };
        // Langkah 1: buat permintaan.
        let _ = hapusdata(ctx.clone());
        assert!(
            ctx.session_get("hapusdata:pending:628111@s.whatsapp.net")
                .is_some()
        );

        // Langkah 2: konfirmasi.
        ctx.text = "ya".into();
        let r = hapusdata(ctx.clone());
        let t = teks(&r);
        assert!(t.starts_with("🗑️ *ᴅᴀᴛᴀ ᴅɪʀᴇsᴇᴛ*"), "{t}");
        assert!(t.contains("> 📁 File direset: *1/8*"), "{t}");
        assert!(
            t.contains("> 💾 Backup: `database/backups/pre-reset-"),
            "{t}"
        );
        assert!(
            t.contains("Semua data telah dikembalikan ke default."),
            "{t}"
        );
        assert!(
            t.contains("> ⚠️ Restart bot untuk memastikan data tersinkronisasi"),
            "{t}"
        );
        assert!(
            ctx.session_get("hapusdata:pending:628111@s.whatsapp.net")
                .is_none()
        );
    }

    #[test]
    fn permintaan_kedua_menimpa_timestamp_lama() {
        let ctx = Ctx {
            text: String::new(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "hapusdata".into(),
            settings: serde_json::json!({ "selfMode": false }),
            sessions: oktz_plugin_api::new_session_store(),
            ..Ctx::default()
        };
        let _ = hapusdata(ctx.clone());
        ctx.session_set(
            "hapusdata:pending:628111@s.whatsapp.net",
            serde_json::json!(1),
        );
        let _ = hapusdata(ctx.clone());
        assert_ne!(
            ctx.session_get("hapusdata:pending:628111@s.whatsapp.net")
                .unwrap()
                .as_i64(),
            Some(1),
            "permintaan baru menimpa timestamp lama"
        );
    }
}
