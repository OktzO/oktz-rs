//! Atur variant tampilan reply.
//!
//! Baris tombol dirender sebagai daftar teks di dalam body (`Reply::Interactive`)

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use serde_json::Value;

/// Daftar varian `(key, id, name, desc, emoji)`.
const VARIANTS: &[(&str, i64, &str, &str, &str)] = &[
    ("v1", 1, "BASIC", "", "✨"),
    ("v2", 2, "PREMIUM", "", "🖼️"),
    ("v3", 3, "TITANIUM", "", "📨"),
    ("v4", 4, "LV", "", "💼"),
    (
        "v5",
        5,
        "FAKE ORDER",
        "Teks dengan fake quoted order message",
        "🛒",
    ),
    (
        "v6",
        6,
        "SIMPLE DOCUMENT",
        "Seperti V2 tapi tanpa fake contact quote (quoted ori)",
        "📄",
    ),
    (
        "v7",
        7,
        "FAKE LOCATION",
        "Teks dengan fake quoted location message",
        "📍",
    ),
    (
        "v8",
        8,
        "FAKE SIGNUP",
        "Teks dengan fake quoted signup message",
        "🥠",
    ),
    (
        "v9",
        9,
        "FAKE ORDER",
        "Teks dengan fake quoted order message ( gak direkomendasikan )",
        "🍙",
    ),
    (
        "v10",
        10,
        "TAGIHAN / PAYMENT",
        "Tampilan struk tagihan (Payment Request)",
        "💳",
    ),
    ("v11", 11, "PREVIEW", "Link preview", "🌀"),
    (
        "v12",
        12,
        "ORDER OFFICIAL",
        "Order message dengan participant akun resmi WhatsApp",
        "📦",
    ),
];

/// Cari varian berdasarkan key secara case-sensitive.
fn cari(key: &str) -> Option<(&'static str, i64, &'static str, &'static str, &'static str)> {
    VARIANTS.iter().find(|(k, ..)| *k == key).copied()
}

/// Render satu nilai JSON sebagai teks; angka bulat tanpa `.0`.
fn teks(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_i64().map_or_else(
            || n.as_f64().map(|f| format!("{f}")).unwrap_or_default(),
            |i| i.to_string(),
        ),
        other => other.to_string(),
    }
}

/// Apakah ID varian sama dengan nilai tersimpan.
fn id_sama(id: i64, current: &Value) -> bool {
    current.as_f64().is_some_and(|c| c == id as f64)
}

fn daftar(prefix: &str, current: &Value) -> String {
    let kunci_aktif = format!("v{}", teks(current));
    let nama_aktif = cari(&kunci_aktif).map_or("Unknown", |(_, _, nama, ..)| nama);
    let mut body = crate::common::i18n_tr_fill(
        "plugins.setreply.kc4efc64c5f",
        &[
            ("p0", &format!("{}", teks(current))),
            ("p1", &format!("{}", nama_aktif)),
        ],
    );
    for (key, id, nama, desc, emoji) in VARIANTS {
        let mark = if id_sama(*id, current) { " ✓" } else { "" };
        body.push_str(&crate::common::i18n_tr_fill(
            "plugins.setreply.k883649d757",
            &[
                ("p0", &format!("{}", emoji)),
                ("p1", &format!("{}", key.to_uppercase())),
                ("p2", &format!("{}", mark)),
                ("p3", &format!("{}", nama)),
                ("p4", &format!("{}", desc)),
            ],
        ));
    }
    body.push_str(&crate::common::i18n_tr_fill(
        "plugins.setreply.kd56d6852d7",
        &[("p0", &format!("{}", prefix))],
    ));
    body
}

#[plugin(
    name = "setreply",
    alias = ["replyvariant", "replystyle"],
    category = "owner",
    description = "Mengatur variant tampilan reply",
    usage = ".setreply <v1-v12>",
    example = ".setreply v5",
    cooldown = 3,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn setreply(ctx: Ctx) -> Reply {
    let variant = ctx.text.clone();

    if !variant.is_empty() {
        let Some((_, id, nama, desc, emoji)) = cari(&variant) else {
            return Reply::text(ctx.tr("plugins.setreply.k55c807a155").to_string());
        };
        return Reply::text(ctx.tr_fill(
            "plugins.setreply.ke0f771088e",
            &[
                ("p0", emoji),
                ("p1", &format!("{}", id)),
                ("p2", nama),
                ("p3", desc),
            ],
        ))
        .with_mutation(Mutation::SetSetting {
            key: "replyVariant".to_string(),
            value: serde_json::json!(id),
        });
    }

    let current = ctx
        .setting("replyVariant")
        .filter(|v| crate::owner::bernilai_ref(v))
        .cloned()
        .unwrap_or(serde_json::json!(1));
    let current = if cari(&format!("v{}", teks(&current))).is_some() {
        current
    } else {
        serde_json::json!(1)
    };

    Reply::interactive(daftar(&ctx.prefix, &current))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::find;

    const ME: &str = "628111@s.whatsapp.net";

    fn run(teks: &str, settings: Value) -> Reply {
        setreply(Ctx {
            text: teks.into(),
            args: teks.split_whitespace().map(str::to_string).collect(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "setreply".into(),
            settings,
            ..Ctx::default()
        })
    }

    fn text_of(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    fn variant_tersimpan(r: &Reply) -> Option<Value> {
        r.mutations().iter().find_map(|m| match m {
            Mutation::SetSetting { key, value } if key == "replyVariant" => Some(value.clone()),
            _ => None,
        })
    }

    #[test]
    fn terdaftar_dengan_meta_yang_diharapkan() {
        let p = find("setreply").unwrap();
        assert_eq!(p.meta.name, "setreply");
        assert_eq!(p.meta.alias, ["replyvariant", "replystyle"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.description, "Mengatur variant tampilan reply");
        assert_eq!(p.meta.usage, ".setreply <v1-v12>");
        assert_eq!(p.meta.example, ".setreply v5");
        assert_eq!(p.meta.cooldown, 3);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
        assert!(!p.meta.is_admin);
    }

    #[test]
    fn alias_menunjuk_ke_plugin_ini() {
        for a in ["replyvariant", "replystyle"] {
            assert_eq!(
                find(a).map(|e| e.meta.name.as_str()),
                Some("setreply"),
                "{a}"
            );
        }
    }

    #[test]
    fn v5_menyimpan_id_dan_membalas_sesuai_format() {
        let r = run("v5", Value::Null);
        assert_eq!(
            text_of(&r),
            "✅ *REPLY VARIANT DIUBAH*\n\n\
             🛒 *V5 — FAKE ORDER*\n\
             _Teks dengan fake quoted order message_"
        );
        assert_eq!(variant_tersimpan(&r), Some(serde_json::json!(5)));
    }

    #[test]
    fn v9_punya_desc_dengan_spasi_di_dalam_kurung() {
        let r = run("v9", Value::Null);
        assert!(
            text_of(&r)
                .contains("_Teks dengan fake quoted order message ( gak direkomendasikan )_"),
            "{}",
            text_of(&r)
        );
        assert_eq!(variant_tersimpan(&r), Some(serde_json::json!(9)));
    }

    #[test]
    fn desc_kosong_tetap_menulis_dua_garis_bawah() {
        // V1-V4 punya deskripsi kosong sehingga tetap ada garis bawah ganda.
        let r = run("v1", Value::Null);
        assert_eq!(
            text_of(&r),
            "✅ *REPLY VARIANT DIUBAH*\n\n✨ *V1 — BASIC*\n__"
        );
    }

    #[test]
    fn v12_order_official_dikenal_sebagai_varian_terakhir() {
        let r = run("v12", Value::Null);
        assert!(
            text_of(&r).contains("📦 *V12 — ORDER OFFICIAL*"),
            "{}",
            text_of(&r)
        );
        assert_eq!(variant_tersimpan(&r), Some(serde_json::json!(12)));
    }

    #[test]
    fn pencocokan_variant_case_sensitive() {
        // Pencocokan variant case-sensitive.
        let r = run("V5", Value::Null);
        assert_eq!(
            text_of(&r),
            "❌ *VARIANT TIDAK VALID*\n\nGunakan: *v1* s/d *v12*"
        );
        assert!(variant_tersimpan(&r).is_none());
    }

    #[test]
    fn variant_tidak_dikenal_ditolak() {
        for teks in ["v13", "v0", "abc", "v5 extra", " v5"] {
            let r = run(teks, Value::Null);
            assert_eq!(
                text_of(&r),
                "❌ *VARIANT TIDAK VALID*\n\nGunakan: *v1* s/d *v12*",
                "{teks:?}"
            );
        }
    }

    #[test]
    fn tanpa_teks_menampilkan_daftar_dua_belas_varian() {
        let r = run("", Value::Null);
        let body = text_of(&r);
        assert!(body.contains("💬📨 *REPLY VARIANT*"), "{body}");
        assert!(
            body.contains("Variant aktif saat ini: *V1 — BASIC* 🎯"),
            "{body}"
        );
        assert_eq!(
            body.matches("\n   ").count(),
            12,
            "harus 12 baris tombol: {body}"
        );
        for (_, _, nama, ..) in VARIANTS {
            assert!(body.contains(*nama), "nama varian {nama} tidak ada: {body}");
        }
        assert!(r.mutations().is_empty(), "daftar tidak menulis apa pun");
    }

    #[test]
    fn tanda_aktif_hanya_kalau_nilainya_angka_yang_sama() {
        let r = run("", serde_json::json!({"replyVariant": 3}));
        let body = text_of(&r);
        assert!(body.contains("📨 V3 ✓ — TITANIUM"), "{body}");
        assert!(!body.contains("V1 ✓"), "hanya V3 yang ditandai: {body}");
        assert!(
            body.contains("Variant aktif saat ini: *V3 — TITANIUM* 🎯"),
            "{body}"
        );

        let r = run("", serde_json::json!({"replyVariant": "3"}));
        let body = text_of(&r);
        assert!(!body.contains('✓'), "string tidak menandai apa pun: {body}");
        assert!(
            body.contains("Variant aktif saat ini: *V3 — TITANIUM* 🎯"),
            "{body}"
        );
    }

    #[test]
    fn nilai_tersimpan_bukan_variant_jatuh_ke_v1() {
        let r = run("", serde_json::json!({"replyVariant": "9x"}));
        let body = text_of(&r);
        assert!(
            body.contains("Variant aktif saat ini: *V1 — BASIC* 🎯"),
            "{body}"
        );
        assert!(body.contains("✓"), "{body}");
    }

    #[test]
    fn nilai_kosong_atau_nol_jatuh_ke_v1() {
        for kosong in [Value::Null, serde_json::json!(0), serde_json::json!("")] {
            let r = run("", serde_json::json!({ "replyVariant": kosong }));
            assert!(
                text_of(&r).contains("Variant aktif saat ini: *V1 — BASIC* 🎯"),
                "{kosong:?}"
            );
        }
    }
}
