//! Manajemen prefix bot (simpan ke database/prefix.json).
//!
//! `Keterbatasan:` `m.command?.toLowerCase()` di versi awal sudah lowercase lewat router,
//! jadi `ctx.command` dipakai langsung.

use oktz_plugin_api::{Ctx, Reply, plugin};
use serde_json::{Map, Value};

const PREF_DB_PATH: &str = "database/prefix.json";
const CONFIG_PREFIX: &str = ".";

/// PluginConfig. Nama pertama array versi awal = "addprefix";
/// sisanya alias (pencocokan nama/alias sama-sama lewat `PluginMeta::matches`).
#[plugin(
    name = "addprefix",
    commands = [
        "gantiprefix", "setprefix", "delprefix", "listprefix", "resetprefix",
    ],
    alias = [],
    category = "owner",
    description = "Manajemen prefix bot",
    usage = ".addprefix <prefix1> <prefix2>...",
    example = ".addprefix ! # $",
    cooldown = 5,
    energi = 0,
    is_owner = true,
    is_premium = false,
    is_group = false,
    is_private = false,
    is_enabled = true
)]
pub fn prefix(ctx: Ctx) -> Reply {
    let data = muat_awalan(&ctx);
    let cmd = ctx.command.as_str();

    match cmd {
        "addprefix" => cmd_addprefix(&ctx, &data),
        "gantiprefix" | "setprefix" => cmd_ganti_awalan(&ctx, &data),
        "delprefix" => cmd_hapus_awalan(&ctx, &data),
        "listprefix" => Reply::text(daftar_awalan(&ctx, &data)),
        "resetprefix" => cmd_reset_awalan(&ctx, &data),
        _ => Reply::text(ctx.tr("plugins.addprefix.k0aa8062f0b").to_string()),
    }
}

/// Baca database/prefix.json, gagal diam-diam → default.
fn muat_awalan(ctx: &Ctx) -> Value {
    match ctx.berkas().baca_teks(PREF_DB_PATH) {
        Ok(teks) => serde_json::from_str(&teks).unwrap_or(Value::Null),
        Err(_) => json_default(),
    }
}

fn json_default() -> Value {
    let mut m = Map::new();
    m.insert("prefixes".to_string(), Value::Array(Vec::new()));
    m.insert("noprefix".to_string(), Value::Bool(false));
    Value::Object(m)
}

/// Tulis JSON, buat folder induk jika perlu.
fn simpan_awalan(ctx: &Ctx, data: &Value) {
    let _ = ctx.berkas().buat_folder("database");
    let _ = ctx.berkas().tulis_teks(
        PREF_DB_PATH,
        &serde_json::to_string_pretty(data).unwrap_or_default(),
    );
}

fn prefixes_arr(data: &Value) -> Vec<String> {
    data.get("prefixes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn noprefix_aktif(data: &Value) -> bool {
    data.get("noprefix")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Gabung config prefix + database, dedup.
fn semua_awalan(_ctx: &Ctx, data: &Value) -> Vec<String> {
    let mut gabung: Vec<String> = vec![CONFIG_PREFIX.to_string()];
    for p in prefixes_arr(data) {
        if !gabung.contains(&p) {
            gabung.push(p);
        }
    }
    gabung
}

/// Addprefix.
fn cmd_addprefix(ctx: &Ctx, data: &Value) -> Reply {
    if ctx.args.is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.addprefix.k35ec401bd2",
            &[
                ("p0", &ctx.prefix.to_string()),
                ("p1", &ctx.prefix.to_string()),
                ("p2", &ctx.prefix.to_string()),
            ],
        ));
    }

    if ctx
        .args
        .iter()
        .any(|a| a == "<noprefix>" || a == "noprefix")
    {
        let mut data = data.clone();
        if let Some(obj) = data.as_object_mut() {
            obj.insert("noprefix".to_string(), Value::Bool(true));
        }
        simpan_awalan(ctx, &data);
        return Reply::text(
            "✅ *ɴᴏᴘʀᴇғɪx ᴅɪᴀᴋᴛɪғᴋᴀɴ*\n\n> Bot sekarang bisa dijalankan tanpa prefix\n> Ketik langsung nama command (misal: `menu`)",
        );
    }

    let baru: Vec<String> = ctx
        .args
        .iter()
        .filter(|p| !p.is_empty() && p.len() <= 5 && !prefixes_arr(data).contains(p))
        .cloned()
        .collect();

    if baru.is_empty() {
        return Reply::text(ctx.tr("plugins.addprefix.ke9358816a2").to_string());
    }

    let mut data = data.clone();
    let mut semua = prefixes_arr(&data);
    for p in &baru {
        if !semua.contains(p) {
            semua.push(p.clone());
        }
    }
    if let Some(obj) = data.as_object_mut() {
        obj.insert(
            "prefixes".to_string(),
            Value::Array(semua.iter().map(|s| Value::String(s.clone())).collect()),
        );
    }
    simpan_awalan(ctx, &data);

    let all = semua_awalan(ctx, &data);
    let noprefix_suffix = if noprefix_aktif(&data) {
        "\n> + *noprefix* aktif"
    } else {
        ""
    };
    Reply::text(format!(
        // "ᴅɪᴛᴀᴍʙᴀʜᴋᴀɴ" = U+029C (ʜ), persis.
        "✅ *ᴘʀᴇғɪx ᴅɪᴛᴀᴍʙᴀʜᴋᴀɴ*\n\n> Added: `{}`\n\n*Semua prefix aktif:*\n> `{}`{}",
        baru.join("` `"),
        all.join("` `"),
        noprefix_suffix
    ))
}

/// Setprefix/gantiprefix.
fn cmd_ganti_awalan(ctx: &Ctx, data: &Value) -> Reply {
    if ctx.args.is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.addprefix.k18463cf3e9",
            &[
                ("p0", &ctx.prefix.to_string()),
                ("p1", &ctx.command.to_string()),
                ("p2", &ctx.prefix.to_string()),
                ("p3", &ctx.command.to_string()),
                ("p4", &ctx.prefix.to_string()),
                ("p5", &ctx.command.to_string()),
                ("p6", &ctx.prefix.to_string()),
                ("p7", &ctx.command.to_string()),
            ],
        ));
    }

    let has_noprefix = ctx
        .args
        .iter()
        .any(|a| a == "<noprefix>" || a == "noprefix");
    let baru: Vec<String> = ctx
        .args
        .iter()
        .filter(|p| *p != "<noprefix>" && *p != "noprefix" && !p.is_empty() && p.len() <= 5)
        .cloned()
        .collect();

    let mut data = data.clone();
    let semua_baru: Vec<Value> = baru.iter().map(|s| Value::String(s.clone())).collect();
    if let Some(obj) = data.as_object_mut() {
        obj.insert("prefixes".to_string(), Value::Array(semua_baru));
        obj.insert("noprefix".to_string(), Value::Bool(has_noprefix));
    }
    simpan_awalan(ctx, &data);

    let mut reply_text = "✅ *ᴘʀᴇғɪx ᴅɪɢᴀɴᴛɪ*\n\n".to_string();
    if !baru.is_empty() {
        reply_text.push_str(&format!("> New prefixes: `{}`\n", baru.join("` `")));
    }
    if has_noprefix {
        reply_text.push_str(&ctx.tr("plugins.addprefix.kafae9b3a03"));
    }
    reply_text.push_str(&ctx.tr("plugins.addprefix.k78785b86c3"));
    let all = semua_awalan(ctx, &data);
    reply_text.push_str(&format!("> `{}`", all.join("` `")));
    if has_noprefix {
        reply_text.push_str(&ctx.tr("plugins.addprefix.k3edbae116d"));
    }
    Reply::text(reply_text)
}

/// Delprefix.
fn cmd_hapus_awalan(ctx: &Ctx, data: &Value) -> Reply {
    if ctx.args.is_empty() {
        return Reply::text(ctx.tr_fill(
            "plugins.addprefix.k8baea10a6a",
            &[
                ("p0", &ctx.prefix.to_string()),
                ("p1", &ctx.prefix.to_string()),
                ("p2", &ctx.prefix.to_string()),
            ],
        ));
    }

    if ctx
        .args
        .iter()
        .any(|a| a == "<noprefix>" || a == "noprefix")
    {
        let mut data = data.clone();
        if let Some(obj) = data.as_object_mut() {
            obj.insert("noprefix".to_string(), Value::Bool(false));
        }
        simpan_awalan(ctx, &data);
        return Reply::text("✅ *ɴᴏᴘʀᴇғɪx ᴅɪɴᴏɴᴀᴋᴛɪғᴋᴀɴ*");
    }

    let mut data = data.clone();
    let semua = prefixes_arr(&data);
    let mut deleted: Vec<String> = Vec::new();
    let sisa: Vec<String> = semua
        .into_iter()
        .filter(|p| {
            if ctx.args.contains(p) {
                deleted.push(p.clone());
                false
            } else {
                true
            }
        })
        .collect();

    if let Some(obj) = data.as_object_mut() {
        obj.insert(
            "prefixes".to_string(),
            Value::Array(sisa.iter().map(|s| Value::String(s.clone())).collect()),
        );
    }
    simpan_awalan(ctx, &data);

    let all = semua_awalan(ctx, &data);
    let noprefix_suffix = if noprefix_aktif(&data) {
        "\n> + *noprefix* aktif"
    } else {
        ""
    };
    Reply::text(
        ctx.tr_fill(
            "plugins.addprefix.k17a6996c1d",
            &[
                (
                    "p0",
                    &(if deleted.is_empty() {
                        "None".to_string()
                    } else {
                        deleted.join("` `")
                    })
                    .to_string(),
                ),
                ("p1", &all.join("` `").to_string()),
                ("p2", noprefix_suffix),
            ],
        ),
    )
}

/// Listprefix.
fn daftar_awalan(ctx: &Ctx, data: &Value) -> String {
    let all = semua_awalan(ctx, data);
    let mut text = ctx.tr_fill(
        "plugins.addprefix.k0713235e8e",
        &[
            ("p0", CONFIG_PREFIX),
            (
                "p1",
                (if noprefix_aktif(data) {
                    "✅ Aktif"
                } else {
                    "❌ Nonaktif"
                }),
            ),
        ],
    );

    let db = prefixes_arr(data);
    if !db.is_empty() {
        text.push_str("╭┈┈⬡「 📁 *ᴅᴀᴛᴀʙᴀsᴇ* 」\n");
        for (i, p) in db.iter().enumerate() {
            text.push_str(&format!("┃ {}. `{}`\n", i + 1, p));
        }
        text.push_str("╰┈┈┈┈┈┈┈┈⬡\n\n");
    }

    text.push_str(&ctx.tr_fill(
        "plugins.addprefix.kcaf5510f98",
        &[("p0", &format!("{}", all.len()))],
    ));
    if noprefix_aktif(data) {
        text.push_str(" + noprefix");
    }
    text.push_str(&format!("\n> `{}`", all.join("` `")));
    text
}

/// Resetprefix.
fn cmd_reset_awalan(ctx: &Ctx, data: &Value) -> Reply {
    let mut data = data.clone();
    if let Some(obj) = data.as_object_mut() {
        obj.insert("prefixes".to_string(), Value::Array(Vec::new()));
        obj.insert("noprefix".to_string(), Value::Bool(false));
    }
    simpan_awalan(ctx, &data);

    Reply::text(ctx.tr_fill("plugins.addprefix.k6581d3bfa7", &[("p0", CONFIG_PREFIX)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::berkas::BerkasPalsu;
    use std::sync::Arc;

    fn ctx() -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "addprefix".into(),
            berkas: Arc::new(BerkasPalsu::baru()),
            ..Ctx::default()
        }
    }

    #[test]
    fn muat_awalan_default_kalau_belum_ada() {
        let c = ctx();
        let d = muat_awalan(&c);
        assert_eq!(prefixes_arr(&d).len(), 0);
        assert!(!noprefix_aktif(&d));
    }

    #[test]
    fn tambah_prefix_baru() {
        // : tanpa argumen handler hanya menampilkan bantuan.
        let c = Ctx {
            args: vec!["!".into()],
            ..ctx()
        };
        let r = cmd_addprefix(&c, &muat_awalan(&c));
        assert!(r.text_body().unwrap().contains("ᴘʀᴇғɪx ᴅɪᴛᴀᴍʙᴀʜᴋᴀɴ"));
    }

    #[test]
    fn daftar_prefix_tampil_database_dan_config() {
        let c = ctx();
        let data = muat_awalan(&c);
        let text = daftar_awalan(&c, &data);
        assert!(text.contains("Default: `.`"));
        assert!(text.contains("*Total prefix aktif:* 1"));
    }

    #[test]
    fn semua_kunci_js_resolve_di_registry() {
        // versi awal `name: ['addprefix', 'gantiprefix', 'setprefix', 'delprefix',
        // 'listprefix', 'resetprefix']` — satu plugin, enam pintu masuk.
        for kunci in [
            "addprefix",
            "gantiprefix",
            "setprefix",
            "delprefix",
            "listprefix",
            "resetprefix",
        ] {
            assert_eq!(
                oktz_plugin_api::find(kunci).unwrap().meta.name,
                "addprefix",
                "kunci {kunci} harus resolve ke plugin addprefix"
            );
        }
        let p = oktz_plugin_api::find("addprefix").unwrap();
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        assert!(p.meta.alias.is_empty(), "alias JS: []");
    }

    #[test]
    fn listprefix_baris_database_pakai_spasi_bukan_tab() {
        // : `┃ ${i + 1}. \`${p}\`` — satu spasi setelah titik.
        let c = ctx();
        let mut data = muat_awalan(&c);
        if let Some(obj) = data.as_object_mut() {
            obj.insert("prefixes".to_string(), serde_json::json!(["!", "#"]));
        }
        let text = daftar_awalan(&c, &data);
        assert!(text.contains("┃ 1. `!`"), "{text}");
        assert!(text.contains("┃ 2. `#`"), "{text}");
        assert!(!text.contains('\t'), "tidak boleh ada tab: {text}");
    }

    #[test]
    fn ganti_dan_reset_prefix_melalui_handler() {
        let mut c = ctx();
        c.command = "gantiprefix".into();
        c.args = vec!["!".into()];
        let r = prefix(c);
        assert!(r.text_body().unwrap().contains("ᴘʀᴇғɪx ᴅɪɢᴀɴᴛɪ"));

        let mut c = ctx();
        c.command = "resetprefix".into();
        let r = prefix(c);
        assert!(r.text_body().unwrap().contains("ᴘʀᴇғɪx ᴅɪʀᴇsᴇᴛ"));

        let mut c = ctx();
        c.command = "listprefix".into();
        let r = prefix(c);
        assert!(r.text_body().unwrap().contains("ʟɪsᴛ ᴘʀᴇғɪx"));
    }
}
