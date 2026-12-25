//! Kelola seller/reseller panel.
//!
//! berpengaruh pada balasan.

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::{Map, Value};

const LEGACY_KEY: &str = "cpanelLegacy";

fn legacy_default() -> Value {
    let mut m = Map::new();
    m.insert("sellers".to_string(), Value::Array(Vec::new()));
    m.insert("ownerPanels".to_string(), Value::Array(Vec::new()));
    Value::Object(m)
}

fn muat_legacy(ctx: &Ctx) -> Value {
    ctx.setting(LEGACY_KEY)
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(legacy_default)
}

fn simpan_legacy(data: &Value) -> Mutation {
    Mutation::SetSetting {
        key: LEGACY_KEY.into(),
        value: data.clone(),
    }
}

/// `cleanJid` tanpa LID: JID tanpa `@` diberi `@s.whatsapp.net`.
fn nomor_dari_jid(jid: &str) -> Option<String> {
    let clean = if jid.contains('@') {
        jid.to_string()
    } else if jid.is_empty() {
        return None;
    } else {
        format!("{jid}@s.whatsapp.net")
    };
    let nomor = clean.split('@').next().unwrap_or("").to_string();
    if nomor.is_empty() { None } else { Some(nomor) }
}

/// owner, atau nomor sender ada di `ownerPanels`.
fn punya_akses(ctx: &Ctx, data: &Value) -> bool {
    if ctx.is_owner {
        return true;
    }
    let Some(clean) = nomor_dari_jid(&ctx.sender) else {
        return false;
    };
    data.get("ownerPanels")
        .and_then(Value::as_array)
        .map(|a| a.iter().any(|v| v.as_str() == Some(clean.as_str())))
        .unwrap_or(false)
}

fn daftar_seller(data: &Value) -> Vec<String> {
    data.get("sellers")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn sudah_seller(data: &Value, nomor: &str) -> bool {
    daftar_seller(data).iter().any(|s| s == nomor)
}

/// `:153-162`).
fn balas_dengan_reaksi(text: String) -> Reply {
    Reply::text(text).with_reaction("✅")
}

#[plugin(
    name = "addseller",
    alias = [
        "addreseller", "delseller", "delreseller", "listseller", "listreseller",
    ],
    category = "panel",
    description = "Kelola seller/reseller panel",
    usage = ".addseller @user atau .delseller @user",
    example = ".addseller @user",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn addseller(ctx: Ctx) -> Reply {
    let data = muat_legacy(&ctx);
    let cmd = ctx.command.as_str();

    // Guard akses sebelum cabang mana pun.
    if !punya_akses(&ctx, &data) {
        return Reply::text(
            "❌ *ᴀᴋsᴇs ᴅɪᴛᴏʟᴀᴋ*\n\n> Fitur ini hanya untuk Owner atau Owner Panel.",
        );
    }

    let is_add = cmd == "addseller" || cmd == "addreseller";
    let is_del = cmd == "delseller" || cmd == "delreseller";
    let is_list = cmd == "listseller" || cmd == "listreseller";

    if is_list {
        return cmd_list(&data);
    }

    let target_user = if let Some(q) = ctx.quoted() {
        nomor_dari_jid(&q.sender)
    } else if let Some(jid) = ctx.mentioned.first() {
        nomor_dari_jid(jid)
    } else if !ctx.text.trim().is_empty() {
        let digits: String = ctx.text.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            None
        } else {
            Some(digits)
        }
    } else {
        nomor_dari_jid(&ctx.sender)
    };

    let Some(target) = target_user else {
        let cmd = ctx.command.as_str();
        let prefix = ctx.prefix.as_str();
        return Reply::text(ctx.tr_fill(
            "plugins.addseller.k6623ad9df1",
            &[("p0", prefix), ("p1", cmd), ("p2", prefix), ("p3", cmd)],
        ));
    };

    if is_add {
        return cmd_add(&ctx, &data, &target);
    }
    if is_del {
        return cmd_del(&ctx, &data, &target);
    }
    // handler hanya berhenti tanpa balasan.
    Reply::None
}

/// `isList`.
fn cmd_list(data: &Value) -> Reply {
    let sellers = daftar_seller(data);
    if sellers.is_empty() {
        return Reply::text(crate::common::i18n_tr("plugins.addseller.kdddc4fc7b7"));
    }
    let mut txt = crate::common::i18n_tr_fill(
        "plugins.addseller.k634ba33495",
        &[("p0", &format!("{}", sellers.len()))],
    );
    for (i, s) in sellers.iter().enumerate() {
        txt.push_str(&format!("{}. `{}`\n", i + 1, s));
    }
    txt.push_str(&crate::common::i18n_tr("plugins.addseller.kfaeceaa3a2"));
    Reply::text(txt)
}

/// `isAdd`.
fn cmd_add(ctx: &Ctx, data: &Value, target: &str) -> Reply {
    if sudah_seller(data, target) {
        return Reply::text(ctx.tr_fill("plugins.addseller.kb7db76dfac", &[("p0", target)]));
    }

    let mut data = data.clone();
    let mut role_changed = String::new();
    let owner_panels = data
        .get("ownerPanels")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(pos) = owner_panels.iter().position(|v| v.as_str() == Some(target)) {
        let mut baru = owner_panels;
        baru.remove(pos);
        if let Some(obj) = data.as_object_mut() {
            obj.insert("ownerPanels".to_string(), Value::Array(baru));
        }
        role_changed = crate::common::i18n_tr("plugins.addseller.k9984472236");
    }

    let mut sellers = daftar_seller(&data);
    sellers.push(target.to_string());
    if let Some(obj) = data.as_object_mut() {
        obj.insert(
            "sellers".to_string(),
            Value::Array(sellers.iter().map(|s| Value::String(s.clone())).collect()),
        );
    }

    balas_dengan_reaksi(ctx.tr_fill(
        "plugins.addseller.kc649c061ce",
        &[
            ("p0", target),
            ("p1", &format!("{}", sellers.len())),
            ("p2", &role_changed.to_string()),
        ],
    ))
    .with_mutation(simpan_legacy(&data))
}

/// `isDel`.
fn cmd_del(ctx: &Ctx, data: &Value, target: &str) -> Reply {
    if !sudah_seller(data, target) {
        return Reply::text(ctx.tr_fill("plugins.addseller.kd57a880c3a", &[("p0", target)]));
    }

    let mut data = data.clone();
    let sisa: Vec<String> = daftar_seller(data.get("sellers").unwrap_or(&Value::Null))
        .into_iter()
        .filter(|s| s != target)
        .collect();
    if let Some(obj) = data.as_object_mut() {
        obj.insert(
            "sellers".to_string(),
            Value::Array(sisa.iter().map(|s| Value::String(s.clone())).collect()),
        );
    }

    balas_dengan_reaksi(ctx.tr_fill(
        "plugins.addseller.kd9cba0ad5f",
        &[("p0", target), ("p1", &format!("{}", sisa.len()))],
    ))
    .with_mutation(simpan_legacy(&data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::find;

    fn ctx(command: &str, sender: &str, is_owner: bool) -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: command.into(),
            sender: sender.into(),
            chat: sender.into(),
            is_owner,
            ..Ctx::default()
        }
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .expect("harus ada teks")
            .to_string()
    }

    const OWNER: &str = "628111@s.whatsapp.net";
    const PANEL: &str = "628222@s.whatsapp.net";

    #[test]
    fn semua_enam_kunci_resolve() {
        for kunci in [
            "addseller",
            "addreseller",
            "delseller",
            "delreseller",
            "listseller",
            "listreseller",
        ] {
            assert_eq!(
                find(kunci)
                    .unwrap_or_else(|| panic!("{kunci} tidak terdaftar"))
                    .meta
                    .name,
                "addseller",
                "kunci {kunci}"
            );
        }
        let m = &find("addseller").unwrap().meta;
        assert_eq!(
            m.alias,
            [
                "addreseller",
                "delseller",
                "delreseller",
                "listseller",
                "listreseller"
            ]
        );
        assert_eq!(m.category, "panel");
        assert_eq!(m.description, "Kelola seller/reseller panel");
        assert_eq!(m.cooldown, 5);
        assert!(!m.is_owner, "is_owner false");
        assert!(!m.is_group && !m.is_private);
    }

    #[test]
    fn akses_ditolak_untuk_bukan_owner_dan_bukan_owner_panel() {
        let c = ctx("addseller", "628999@s.whatsapp.net", false);
        let r = addseller(c);
        assert_eq!(
            teks(&r),
            "❌ *ᴀᴋsᴇs ᴅɪᴛᴏʟᴀᴋ*\n\n> Fitur ini hanya untuk Owner atau Owner Panel."
        );
    }

    #[test]
    fn owner_panel_dari_legacy_berhak_akses() {
        let c = Ctx {
            command: "listseller".into(),
            sender: PANEL.into(),
            chat: PANEL.into(),
            is_owner: false,
            settings: serde_json::json!({
                "cpanelLegacy": {"sellers": [], "ownerPanels": ["628222"]}
            }),
            ..Ctx::default()
        };
        let r = addseller(c);
        assert!(
            teks(&r).contains("Belum ada seller terdaftar"),
            "{}",
            teks(&r)
        );
    }

    fn terapkan(ctx: &mut Ctx, r: &Reply) {
        for m in r.mutations() {
            if let Mutation::SetSetting { key, value } = m {
                if key == LEGACY_KEY {
                    ctx.settings[key.clone()] = value.clone();
                }
            }
        }
    }

    #[test]
    fn list_seller_kosong_dan_terisi() {
        let mut c = ctx("listseller", OWNER, true);
        let r = addseller(c.clone());
        assert_eq!(
            teks(&r),
            "📋 *ᴅᴀꜰᴛᴀʀ sᴇʟʟᴇʀ/ʀᴇsᴇʟʟᴇʀ*\n\n> Belum ada seller terdaftar."
        );

        c.command = "addseller".into();
        c.text = "628777".into();
        let r = addseller(c.clone());
        assert!(teks(&r).contains("sᴇʟʟᴇʀ ᴅɪᴛᴀᴍʙᴀʜᴋᴀɴ"), "{}", teks(&r));
        terapkan(&mut c, &r);

        c.command = "listseller".into();
        let t = teks(&addseller(c));
        assert!(t.contains("1. `628777`"), "{t}");
        assert!(t.contains("> Total: *1* seller"), "{t}");
        assert!(
            t.contains("_Seller bisa create server (1gb-10gb v1/v2/v3)_"),
            "{t}"
        );
    }

    #[test]
    fn tambah_seller_lalu_duplikat_ditolak() {
        let mut c = ctx("addseller", OWNER, true);
        c.text = "628777".into();
        let r = addseller(c.clone());
        assert!(teks(&r).contains("✅ *sᴇʟʟᴇʀ ᴅɪᴛᴀᴍʙᴀʜᴋᴀɴ*"));
        assert!(matches!(
            r.without_mutations(),
            Reply::Reaction { emoji, .. } if emoji == "✅"
        ));
        terapkan(&mut c, &r);

        let r = addseller(c);
        assert_eq!(teks(&r), "❌ `628777` sudah menjadi seller.");
    }

    #[test]
    fn tambah_seller_dari_nomor_owner_panel_memicu_downgrade() {
        let mut c = ctx("addreseller", OWNER, true);
        c.settings = serde_json::json!({
            "cpanelLegacy": {"sellers": [], "ownerPanels": ["628777"]}
        });
        c.text = "628777".into();
        let t = teks(&addseller(c));
        assert!(
            t.contains("⚡ Auto-downgrade dari Owner Panel ke Seller"),
            "{t}"
        );
    }

    #[test]
    fn hapus_seller_yang_tidak_ada_dan_yang_ada() {
        let mut c = ctx("delseller", OWNER, true);
        c.text = "628888".into();
        let r = addseller(c.clone());
        assert_eq!(teks(&r), "❌ `628888` bukan seller.");

        // Tambah dulu, lalu hapus.
        c.command = "addseller".into();
        let r = addseller(c.clone());
        terapkan(&mut c, &r);
        c.command = "delreseller".into();
        let r = addseller(c);
        assert!(teks(&r).contains("✅ *sᴇʟʟᴇʀ ᴅɪʜᴀᴘᴜs*"), "{}", teks(&r));
        assert!(teks(&r).contains("> Total: *0* seller"), "{}", teks(&r));
    }

    #[test]
    fn target_dari_mention_dan_quoted() {
        let mut c = ctx("addseller", OWNER, true);
        c.mentioned = vec!["628555:3@s.whatsapp.net".into()];
        let t = teks(&addseller(c));
        assert!(t.contains("ɴᴏᴍᴏʀ: `628555:3`"), "{t}");

        let mut c = ctx("addseller", OWNER, true);
        c.quoted = Some(oktz_plugin_api::QuotedMessage {
            id: "abc".into(),
            sender: "628444@s.whatsapp.net".into(),
            chat: OWNER.into(),
            text: String::new(),
            kind: oktz_plugin_api::QuotedKind::Text,
            mimetype: None,
            file_name: None,
            from_me: false,
            timestamp: 0,
        });
        let t = teks(&addseller(c));
        assert!(t.contains("ɴᴏᴍᴏʀ: `628444`"), "{t}");
    }

    #[test]
    fn tanpa_target_sama_sekali_pakai_nomor_sender() {
        // jadi kartu bantuan hanya muncul bila sender tak bisa dibaca.
        let c = ctx("addseller", "", true);
        let t = teks(&addseller(c));
        assert!(t.contains("⚠️ *ᴄᴀʀᴀ ᴘᴀᴋᴀɪ*"), "{t}");
        assert!(t.contains("`.addseller @user`"), "{t}");
    }
}
