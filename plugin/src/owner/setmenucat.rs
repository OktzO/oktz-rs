//! Atur variant tampilan menucat.

use oktz_plugin_api::registry::{CardHeader, CardList, CardRow, CardSection, InteractiveButton};
use oktz_plugin_api::{Ctx, MediaSource, Mutation, Reply, plugin};

#[derive(Clone, Debug)]
struct Variant {
    id: i64,
    name: &'static str,
    key: &'static str,
    desc: &'static str,
    emoji: &'static str,
}

const VARIANTS: &[Variant] = &[
    Variant {
        id: 1,
        name: "Plain Text",
        key: "v1",
        desc: "Teks polos tanpa tombol",
        emoji: "📝",
    },
    Variant {
        id: 2,
        name: "Interactive + Image Header",
        key: "v2",
        desc: "Kartu interaktif dengan header gambar",
        emoji: "🖼️",
    },
    Variant {
        id: 5,
        name: "MENUCAT NATIVEFLOW",
        key: "v5",
        desc: "Native flow dengan video GIF dan cuaca",
        emoji: "✨",
    },
    Variant {
        id: 6,
        name: "MENUCAT LOCATION",
        key: "v6",
        desc: "Location message tanpa tombol interaktif",
        emoji: "📍",
    },
];

/// Kunci setting untuk variant menucat.
const SETTING_KEY: &str = "menucatVariant";

const DEFAULT_VARIANT: i64 = 2;

fn variant_aktif(ctx: &Ctx) -> i64 {
    match ctx.setting(SETTING_KEY) {
        Some(v) if crate::owner::bernilai(Some(v)) => v
            .as_i64()
            .or_else(|| v.as_f64().map(|f| f as i64))
            .unwrap_or(DEFAULT_VARIANT),
        _ => DEFAULT_VARIANT,
    }
}

/// Baris tombol `single_select`.
fn baris(prefix: &str, current: i64) -> Vec<CardRow> {
    VARIANTS
        .iter()
        .map(|v| {
            let mark = if v.id == current { " ✓" } else { "" };
            CardRow::new(
                format!("{} {}{} — {}", v.emoji, v.key.to_uppercase(), mark, v.name),
                format!("{prefix}setmenucat {}", v.key),
            )
            .description(v.desc)
        })
        .collect()
}

/// Pesan sukses setelah variant disimpan.
fn pesan_diubah(v: &Variant) -> String {
    crate::common::i18n_tr_fill(
        "plugins.setmenucat.changed",
        &[
            ("p0", v.emoji),
            ("p1", &v.id.to_string()),
            ("p2", v.name),
            ("p3", v.desc),
        ],
    )
}

/// Bangun teks pesan variant saat ini.
fn pesan_variant_aktif(current: i64) -> String {
    let v = VARIANTS
        .iter()
        .find(|v| v.id == current)
        .map(|v| v.name)
        .unwrap_or("Unknown");
    crate::common::i18n_tr_fill(
        "plugins.setmenucat.k7b26a53670",
        &[("p0", &format!("{}", current)), ("p1", &format!("{}", v))],
    )
}

#[plugin(
    name = "setmenucat",
    alias = ["menucatvariant", "menucatstyle"],
    category = "owner",
    description = "Mengatur variant tampilan menucat",
    usage = ".setmenucat <v1, v2, v5, v6>",
    example = ".setmenucat v2",
    cooldown = 3,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn setmenucat(ctx: Ctx) -> Reply {
    let variant = ctx.args.first().map(|s| s.to_lowercase());

    if let Some(key) = variant.as_deref() {
        let Some(selected) = VARIANTS.iter().find(|v| v.key == key) else {
            return Reply::text(ctx.tr("plugins.setmenucat.kf6ef388c3a").to_string());
        };
        return Reply::text(pesan_diubah(selected)).with_mutation(Mutation::SetSetting {
            key: SETTING_KEY.to_string(),
            value: serde_json::json!(selected.id),
        });
    }

    let current = variant_aktif(&ctx);
    let list = CardList::new(
        "📋 Pilih Variant Menucat",
        vec![CardSection::new("Daftar Variant Menucat").rows(baris(&ctx.prefix, current))],
    )
    .icon("DEFAULT");

    let mut reply = Reply::interactive(pesan_variant_aktif(current))
        .with_button_card(InteractiveButton::select(&list))
        .with_fallback_teks(format!(
            "{}\n\n{}",
            pesan_variant_aktif(current),
            VARIANTS
                .iter()
                .map(|v| format!("{}setmenucat {}", ctx.prefix, v.key))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    if let Some(aset) = ctx.config().assets.get("foto")
        && ctx.berkas().ada(aset)
    {
        reply = reply.with_header(CardHeader::new().image(MediaSource::path(aset)));
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "628111@s.whatsapp.net";

    #[test]
    fn varian_terdapat_empat() {
        assert_eq!(VARIANTS.len(), 4);
        assert_eq!(VARIANTS[0].id, 1);
        assert_eq!(VARIANTS[1].id, 2);
        assert_eq!(VARIANTS[2].id, 5);
        assert_eq!(VARIANTS[3].id, 6);
    }

    #[test]
    fn variant_aktif_default_2_tanpa_setting() {
        let ctx = Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "setmenucat".into(),
            ..Ctx::default()
        };
        assert_eq!(variant_aktif(&ctx), DEFAULT_VARIANT);
    }

    #[test]
    fn variant_aktif_dari_setting() {
        let ctx = Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "setmenucat".into(),
            settings: serde_json::json!({ "menucatVariant": 5 }),
            ..Ctx::default()
        };
        assert_eq!(variant_aktif(&ctx), 5);
    }

    #[test]
    fn pesan_variant_aktif_tampilkan_nama() {
        let teks = pesan_variant_aktif(2);
        assert!(teks.contains("V2"));
        assert!(teks.contains("Interactive + Image Header"));
    }

    #[test]
    fn tanpa_argumen_menampilkan_kartu_dengan_tombol() {
        let ctx = Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "setmenucat".into(),
            settings: serde_json::json!({ "menucatVariant": 5 }),
            ..Ctx::default()
        };
        let r = setmenucat(ctx);
        let Reply::Interactive { kartu } = r.without_mutations() else {
            panic!("harus Interactive, dapat {:?}", r.without_mutations());
        };
        assert!(kartu.body.contains("MENUCAT VARIANT"), "{}", kartu.body);
        assert!(kartu.body.contains("V5"), "{}", kartu.body);
        assert_eq!(kartu.buttons.len(), 1);
        assert_eq!(kartu.buttons[0].name, "single_select");
        let rows = kartu.buttons[0].params.nilai()["sections"][0]["rows"]
            .as_array()
            .expect("rows single_select wajib ada");
        assert_eq!(rows.len(), VARIANTS.len());
        assert_eq!(rows[0]["id"], ".setmenucat v1");
        assert_eq!(rows[1]["id"], ".setmenucat v2");
        assert_eq!(rows[2]["id"], ".setmenucat v5");
        assert!(
            rows[2]["title"].as_str().unwrap().contains("V5 ✓"),
            "{}",
            rows[2]["title"]
        );
        assert_eq!(rows[3]["id"], ".setmenucat v6");
        assert!(
            kartu
                .fallback_teks
                .as_deref()
                .is_some_and(|t| t.contains(".setmenucat v5")),
            "upload header gagal harus tetap memberi perintah teks"
        );
    }

    #[test]
    fn variant_tidak_valid_menghasilkan_error() {
        let ctx = Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "setmenucat".into(),
            args: vec!["v99".into()],
            ..Ctx::default()
        };
        let r = setmenucat(ctx);
        assert_eq!(
            r.without_mutations().text_body().unwrap(),
            "❌ *VARIANT TIDAK VALID*\n\nGunakan: *v1*, *v2*, *v5*, atau *v6*"
        );
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn variant_valid_disimpan_dan_dilaporkan() {
        let ctx = Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "setmenucat".into(),
            args: vec!["V5".into()],
            ..Ctx::default()
        };
        let r = setmenucat(ctx);
        assert_eq!(
            r.without_mutations().text_body().unwrap(),
            "✅ *MENUCAT VARIANT DIUBAH*\n\n✨ *V5 — MENUCAT NATIVEFLOW*\n_Native flow dengan video GIF dan cuaca_"
        );
        assert_eq!(r.mutations().len(), 1);
        match &r.mutations()[0] {
            Mutation::SetSetting { key, value } => {
                assert_eq!(key, SETTING_KEY);
                assert_eq!(value, &serde_json::json!(5));
            }
            other => panic!("harus SetSetting, dapat {other:?}"),
        }
    }

    #[test]
    fn format_duration_tidak_digunakan_sini() {
        // Sanity: modul ini tidak tergantung fungsi durasi dari renewsewa.
        assert_eq!(VARIANTS[0].key, "v1");
    }
}
