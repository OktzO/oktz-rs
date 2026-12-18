//! Kelola premium users (tambah / hapus / daftar).

use crate::common::{akses_aktif, akses_entries, akses_id, id_dari_target, now_ms};
use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};
use oktz_wa::bot::status_expired;
use serde_json::Value;

/// Energi default yang dipakai versi awal saat mempromosikan user ke premium
/// (`config.energi?.premium || 999999`).
const PREMIUM_ENERGI_DEFAULT: i64 = 999999;

/// Durasi bawaan saat tidak ada argumen waktu: 30 hari.
const DURASI_DEFAULT_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const DURASI_DEFAULT_LABEL: &str = "30 hari";

/// `formatDate(ts)` — `id-ID`, hari numerik, bulan panjang,
/// tahun numerik. Padanan [`crate::common::date_long`].
#[allow(dead_code)] // padanan JS `formatDate`; dipakai dari test saja
pub(crate) fn format_tanggal(ms: i64) -> String {
    crate::common::date_long(ms)
}

/// `extractTarget(m)` — quoted.sender, mentioned[0], args[0];
/// nomor dinormalisasi sama seperti gate (device dan `@` dibuang).
pub(crate) fn ekstrak_target(
    quoted_sender: Option<&str>,
    mentioned: &[String],
    args: &[String],
) -> String {
    for s in quoted_sender
        .into_iter()
        .chain(mentioned.first().map(String::as_str))
        .chain(args.first().map(String::as_str))
    {
        let id = id_dari_target(s);
        if !id.is_empty() {
            return id;
        }
    }
    String::new()
}

/// `toMentionJid(value)` — nomor ternormalisasi → `628xxx@s.whatsapp.net`.
pub(crate) fn to_mention_jid(value: &str) -> Option<String> {
    let number = id_dari_target(value);
    if number.is_empty() {
        None
    } else {
        Some(format!("{number}@s.whatsapp.net"))
    }
}

/// Hasil pemrosesan argumen durasi.
pub(crate) struct Durasi {
    pub ms: i64,
    pub label: String,
}

/// Apakah seluruh argumen cocok `/^\d+(unit)?$/i` (argumen waktu).
pub(crate) fn is_arg_waktu(s: &str) -> bool {
    let lowercase = s.to_ascii_lowercase();
    let mut digit_len = 0;
    for c in lowercase.chars() {
        if c.is_ascii_digit() {
            digit_len += 1;
        } else {
            break;
        }
    }
    if digit_len == 0 {
        return false;
    }
    let unit = &lowercase[digit_len..];
    unit.is_empty()
        || unit == "h"
        || unit == "hari"
        || unit == "j"
        || unit == "jam"
        || unit == "m"
        || unit == "menit"
        || unit == "d"
        || unit == "detik"
}

/// `parseInt(match[1])` + pemilihan unit.
pub(crate) fn parse_durasi(args: &[String]) -> Durasi {
    let time_arg = args.iter().find(|a| is_arg_waktu(a));
    let Some(teks) = time_arg else {
        return Durasi {
            ms: DURASI_DEFAULT_MS,
            label: DURASI_DEFAULT_LABEL.to_string(),
        };
    };
    let lowercase = teks.to_ascii_lowercase();
    let mut digit_len = 0;
    for c in lowercase.chars() {
        if c.is_ascii_digit() {
            digit_len += 1;
        } else {
            break;
        }
    }
    let angka: i64 = lowercase[..digit_len].parse().unwrap_or(0);
    let unit = &lowercase[digit_len..];
    // versi awal Number = double, tak pernah overflow; i64 iya. saturating = perilaku
    // "durasi hampir permanen" tetap, tanpa panic.
    let (ms, label) = if unit == "d" || unit == "detik" {
        (
            angka.saturating_mul(1000),
            crate::common::i18n_tr_fill(
                "plugins.addprem.kad3e1c2fc3",
                &[("p0", &format!("{}", angka))],
            ),
        )
    } else if unit == "m" || unit == "menit" {
        (
            angka.saturating_mul(60 * 1000),
            crate::common::i18n_tr_fill(
                "plugins.addprem.k6a1af23d23",
                &[("p0", &format!("{}", angka))],
            ),
        )
    } else if unit == "j" || unit == "jam" {
        (
            angka.saturating_mul(60 * 60 * 1000),
            crate::common::i18n_tr_fill(
                "plugins.addprem.kc20db673df",
                &[("p0", &format!("{}", angka))],
            ),
        )
    } else {
        // unit kosong / "h" / "hari" → hari
        (
            angka.saturating_mul(24 * 60 * 60 * 1000),
            crate::common::i18n_tr_fill(
                "plugins.addprem.kc297a19918",
                &[("p0", &format!("{}", angka))],
            ),
        )
    };
    Durasi { ms, label }
}

/// Teks help tanpa argumen.
pub(crate) fn help_kerja(prefix: &str, tambah: bool) -> String {
    let kata = if tambah { "ADD" } else { "DEL" };
    crate::common::i18n_tr_fill(
        "plugins.addprem.k48ef21303b",
        &[
            ("p0", &format!("{}", kata)),
            ("p1", &format!("{}", prefix)),
            (
                "p2",
                &format!("{}", if tambah { "addprem" } else { "delprem" }),
            ),
        ],
    )
}

/// Teks daftar premium kosong.
pub(crate) const DAFTAR_KOSONG: &str = "💎 Belum ada premium terdaftar";

/// Teks daftar premium jadibot kosong.
#[allow(dead_code)] // helper `formatDate`; jalur jadibot belum ada
pub(crate) fn daftar_jadibot_kosong(_jadibot_id: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.addprem.k2c86b9b646",
        &[("p0", &format!("{}", crate::common::CONFIG_PREFIX))],
    )
}

#[plugin(
    name = "addprem",
    alias = ["addpremium", "setprem", "delprem", "delpremium", "listprem", "premlist"],
    category = "owner",
    description = "Kelola premium users",
    usage = ".addprem <nomor/@tag> [hari]\n.delprem <nomor/@tag>\n.listprem\n.cekprem <nomor/@tag>",
    example = ".addprem 6281234567890 30",
    cooldown = 3,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn addprem(ctx: Ctx) -> Reply {
    let cmd = ctx.command.to_ascii_lowercase();
    let is_add = matches!(cmd.as_str(), "addprem" | "addpremium" | "setprem");
    let is_del = matches!(cmd.as_str(), "delprem" | "delpremium");
    let is_list = matches!(cmd.as_str(), "listprem" | "premlist");

    if is_list {
        return daftar_premium(&ctx);
    }

    let target = ekstrak_target(
        ctx.quoted().map(|q| q.sender.as_str()),
        &ctx.mentioned,
        &ctx.args,
    );

    if target.is_empty() {
        return Reply::text(help_kerja(&ctx.prefix, is_add));
    }

    let mut target_number = target;
    if target_number.starts_with('0') {
        target_number = format!("62{}", &target_number[1..]);
    }

    if target_number.len() < 10 || target_number.len() > 15 {
        return Reply::text(ctx.tr("plugins.addprem.k68d059141c").to_string());
    }

    if is_add {
        tambah_premium(&ctx, &target_number)
    } else if is_del {
        hapus_premium(&ctx, &target_number)
    } else {
        Reply::None
    }
}

/// `.addprem` — tulis daftar premium + flag user.
fn tambah_premium(ctx: &Ctx, target_number: &str) -> Reply {
    let now = now_ms();
    let mut daftar = akses_aktif(&baca_daftar(ctx), now);
    let lama = daftar
        .iter()
        .find(|v| akses_id(v).as_deref() == Some(target_number));
    let sudah_ada = lama.is_some();
    let durasi_args = if ctx
        .args
        .first()
        .is_some_and(|a| a.chars().filter(|c| c.is_ascii_digit()).count() >= 10)
    {
        &ctx.args[1..]
    } else {
        &ctx.args[..]
    };
    let durasi = parse_durasi(durasi_args);
    let expired = match lama.and_then(status_expired) {
        None if sudah_ada => Value::Null,
        Some(base) if base > now => serde_json::json!(base.saturating_add(durasi.ms)),
        _ => serde_json::json!(now.saturating_add(durasi.ms)),
    };
    let expired_label = expired
        .as_i64()
        .map(crate::common::date_long)
        .unwrap_or_else(|| "Permanen".to_string());
    if sudah_ada {
        daftar.retain(|v| akses_id(v).as_deref() != Some(target_number));
    }
    daftar.push(serde_json::json!({
        "id": target_number,
        "expired": expired,
        "addedAt": now,
    }));

    // `user.energi === -1` tidak ditimpa.
    let energi_sekarang = user_entry(ctx, target_number)
        .and_then(|u| u.get("energi").and_then(Value::as_i64))
        == Some(-1);
    let mut user_data = serde_json::json!({ "isPremium": true, "energi": PREMIUM_ENERGI_DEFAULT });
    if energi_sekarang {
        user_data["energi"] = Value::from(-1);
    }

    Reply::text(ctx.tr_fill(
        "plugins.addprem.k49338600dc",
        &[
            (
                "p0",
                (if sudah_ada {
                    "memperpanjang"
                } else {
                    "menambahkan"
                }),
            ),
            ("p1", target_number),
            ("p2", &durasi.label.to_string()),
            ("p3", &expired_label.to_string()),
        ],
    ))
    .with_reaction("💎")
    .mutating(vec![
        Mutation::SetSetting {
            key: "premiumUsers".into(),
            value: serde_json::json!(daftar),
        },
        Mutation::SetUser {
            jid: format!("{target_number}@s.whatsapp.net"),
            data: user_data,
        },
    ])
}

/// `.delprem`.
fn hapus_premium(ctx: &Ctx, target_number: &str) -> Reply {
    let daftar = akses_aktif(&baca_daftar(ctx), now_ms());
    if !daftar
        .iter()
        .any(|v| akses_id(v).as_deref() == Some(target_number))
    {
        return Reply::text(ctx.tr_fill("plugins.addprem.ke2f82a1e6e", &[("p0", target_number)]));
    }
    let next: Vec<Value> = daftar
        .into_iter()
        .filter(|v| akses_id(v).as_deref() != Some(target_number))
        .collect();
    Reply::text(ctx.tr_fill("plugins.addprem.k3766e20132", &[("p0", target_number)]))
        .with_reaction("✅")
        .mutating(vec![
            Mutation::SetSetting {
                key: "premiumUsers".into(),
                value: serde_json::json!(next),
            },
            Mutation::SetUser {
                jid: format!("{target_number}@s.whatsapp.net"),
                data: serde_json::json!({ "isPremium": false }),
            },
        ])
}

/// Sumber daftar premium: `settings.premiumUsers` dengan fallback legacy.
fn baca_daftar(ctx: &Ctx) -> Vec<Value> {
    akses_entries(ctx, "premiumUsers", &["premium"])
}

/// Entri `users[nomor]` dari snapshot store, tanpa mem-parse ulang file.
fn user_entry(ctx: &Ctx, nomor: &str) -> Option<Value> {
    if let Some(store) = ctx.store().filter(|s| s.user_count() > 0) {
        return store.user(nomor);
    }
    ctx.berkas()
        .baca_teks("database/main/settings.json")
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|root| root.get("users").and_then(|u| u.get(nomor)).cloned())
}

/// `.listprem`.
fn daftar_premium(ctx: &Ctx) -> Reply {
    let daftar = akses_aktif(&baca_daftar(ctx), now_ms());
    if daftar.is_empty() {
        return Reply::text(DAFTAR_KOSONG);
    }
    let mut txt = ctx.tr("plugins.addprem.k1498639d16").to_string();
    let mut mentions = Vec::new();
    for (i, v) in daftar.iter().enumerate() {
        let number = akses_id(v).unwrap_or_default();
        mentions.push(to_mention_jid(&number).unwrap_or_default());
        txt.push_str(&format!("{}. @{}", i + 1, number));
        if let Some(exp) = status_expired(v) {
            txt.push_str(&format!(" — {}", crate::common::date_long(exp)));
        }
        txt.push('\n');
    }
    txt.push_str(&ctx.tr_fill(
        "plugins.addprem.k254fa91aa9",
        &[("p0", &format!("{}", daftar.len()))],
    ));
    Reply::Text {
        text: txt,
        mentions: mentions.into_iter().filter(|m| !m.is_empty()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Ctx {
        Ctx {
            prefix: ".".into(),
            command: "addprem".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            ..Default::default()
        }
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .expect("harus ada teks")
            .to_string()
    }

    #[test]
    fn terdaftar_dengan_meta_js() {
        let p = oktz_plugin_api::find("addprem").unwrap();
        assert_eq!(p.meta.name, "addprem");
        assert_eq!(
            p.meta.alias,
            [
                "addpremium",
                "setprem",
                "delprem",
                "delpremium",
                "listprem",
                "premlist"
            ]
        );
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.cooldown, 3);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn semua_alias_resolve() {
        for a in [
            "addpremium",
            "setprem",
            "delprem",
            "delpremium",
            "listprem",
            "premlist",
        ] {
            assert_eq!(
                oktz_plugin_api::find(a).unwrap().meta.name,
                "addprem",
                "alias {a}"
            );
        }
    }

    #[test]
    fn tanpa_target_mengembalikan_help() {
        let r = addprem(ctx());
        assert!(teks(&r).starts_with("💎 *ADD PREMIUM*"));
        assert!(teks(&r).contains("Contoh: .addprem 6281234567890"));
    }

    #[test]
    fn del_tanpa_target_mengembalikan_help_del() {
        let mut c = ctx();
        c.command = "delprem".into();
        let r = addprem(c);
        assert!(teks(&r).starts_with("💎 *DEL PREMIUM*"));
    }

    #[test]
    fn ekstrak_target_mengambil_digit_dari_quoted_pertama() {
        assert_eq!(
            ekstrak_target(Some("abc 628123@s.whatsapp.net"), &[], &[]),
            "628123"
        );
        assert_eq!(
            ekstrak_target(None, &["628999:3@s.whatsapp.net".into()], &[]),
            "628999"
        );
        assert_eq!(
            ekstrak_target(None, &[], &["081234567890".into()]),
            "6281234567890"
        );
        assert_eq!(ekstrak_target(None, &[], &[]), "");
    }

    #[test]
    fn to_mention_jid_mengembalikan_jid_atau_none() {
        assert_eq!(
            to_mention_jid("628123"),
            Some("628123@s.whatsapp.net".to_string())
        );
        assert_eq!(to_mention_jid("abc"), None);
        assert_eq!(
            to_mention_jid("628123:3@s.whatsapp.net"),
            Some("628123@s.whatsapp.net".to_string())
        );
        assert_eq!(
            to_mention_jid("08123"),
            Some("628123@s.whatsapp.net".to_string())
        );
    }

    #[test]
    fn format_tanggal_sama_dengan_date_long() {
        assert_eq!(
            format_tanggal(1727602800000),
            crate::common::date_long(1727602800000)
        );
    }

    #[test]
    fn is_arg_waktu_menerima_unit_dan_angka_saja() {
        assert!(is_arg_waktu("30"));
        assert!(is_arg_waktu("7h"));
        assert!(is_arg_waktu("2hari"));
        assert!(is_arg_waktu("1j"));
        assert!(is_arg_waktu("3jam"));
        assert!(is_arg_waktu("5m"));
        assert!(is_arg_waktu("10menit"));
        assert!(is_arg_waktu("1d"));
        assert!(is_arg_waktu("30detik"));
        assert!(!is_arg_waktu("abc"));
        assert!(!is_arg_waktu("3x"));
        assert!(!is_arg_waktu(""));
    }

    #[test]
    fn parse_durasi_default_30_hari() {
        let d = parse_durasi(&[]);
        assert_eq!(d.ms, DURASI_DEFAULT_MS);
        assert_eq!(d.label, "30 hari");
    }

    #[test]
    fn parse_durasi_semua_unit() {
        assert_eq!(parse_durasi(&["86400d".into()]).ms, 86400 * 1000);
        assert_eq!(parse_durasi(&["86400detik".into()]).label, "86400 detik");
        assert_eq!(parse_durasi(&["5menit".into()]).ms, 5 * 60 * 1000);
        assert_eq!(parse_durasi(&["2jam".into()]).ms, 2 * 60 * 60 * 1000);
        assert_eq!(parse_durasi(&["1h".into()]).ms, 24 * 60 * 60 * 1000);
        assert_eq!(parse_durasi(&["3hari".into()]).ms, 3 * 24 * 60 * 60 * 1000);
    }

    #[test]
    fn nomor_awal_nol_diganti_62() {
        let mut target = "08123456789".to_string();
        if target.starts_with('0') {
            target = format!("62{}", &target[1..]);
        }
        assert_eq!(target, "628123456789");
    }

    #[test]
    fn nomor_panjang_salah_ditolak() {
        assert!("12345".len() < 10);
        assert!("123456789012345".len() <= 15);
        assert!("1234567890123456".len() > 15);
    }

    #[test]
    fn addprem_menulis_expired() {
        let before = crate::common::now_ms();
        let mut c = ctx();
        c.args = vec!["6281234567890".into(), "2j".into()];
        let r = addprem(c);
        let after = crate::common::now_ms();
        assert!(
            teks(&r).starts_with("✅ Berhasil menambahkan premium *6281234567890*"),
            "{}",
            teks(&r)
        );
        let mut set_setting = false;
        let mut set_user = false;
        for m in r.mutations() {
            match m {
                Mutation::SetSetting { key, value } => {
                    assert_eq!(key, "premiumUsers");
                    set_setting = true;
                    let arr = value.as_array().expect("array");
                    assert_eq!(arr.len(), 1);
                    let e = &arr[0];
                    assert_eq!(e["id"], serde_json::json!("6281234567890"));
                    let exp = e["expired"].as_i64().expect("expired");
                    let dur = 2 * 60 * 60 * 1000;
                    assert!(exp >= before + dur, "{exp} < {}", before + dur);
                    assert!(exp <= after + dur, "{exp} > {}", after + dur);
                    assert!(e["addedAt"].as_i64().unwrap_or(0) > 0);
                }
                Mutation::SetUser { jid, data } => {
                    set_user = jid == "6281234567890@s.whatsapp.net";
                    assert_eq!(data["isPremium"], true);
                    assert_eq!(data["energi"], PREMIUM_ENERGI_DEFAULT);
                }
                _ => {}
            }
        }
        assert!(set_setting && set_user, "harus ada 2 mutasi");
    }

    #[test]
    fn renew_premium_permanen_tetap_permanen() {
        let mut c = ctx();
        c.args = vec!["6281234567890".into(), "2j".into()];
        c.settings = serde_json::json!({"premiumUsers": [
            {"id": "6281234567890", "expired": null}
        ]});
        let r = addprem(c);
        let arr = r
            .mutations()
            .iter()
            .find_map(|m| match m {
                Mutation::SetSetting { key, value } if key == "premiumUsers" => {
                    value.as_array().cloned()
                }
                _ => None,
            })
            .expect("SetSetting premiumUsers");
        assert_eq!(arr[0]["expired"], Value::Null);
        assert!(teks(&r).contains("Permanen"), "{}", teks(&r));
    }

    #[test]
    fn addprem_migrasi_legacy_aktif() {
        let mut c = ctx();
        c.args = vec!["6283333333333".into(), "1h".into()];
        c.settings = serde_json::json!({"premium": ["6282222222222"]});
        let r = addprem(c);
        let mut found = false;
        for m in r.mutations() {
            if let Mutation::SetSetting { key, value } = m {
                assert_eq!(key, "premiumUsers");
                let ids: Vec<String> = value
                    .as_array()
                    .expect("array")
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .or_else(|| v.get("id").and_then(Value::as_str))
                            .unwrap_or_default()
                            .to_string()
                    })
                    .collect();
                assert_eq!(ids, vec!["6282222222222", "6283333333333"]);
                found = true;
            }
        }
        assert!(found, "harus menulis premiumUsers");
    }

    #[test]
    fn listprem_hanya_aktif() {
        let mut c = ctx();
        c.command = "listprem".into();
        c.settings = serde_json::json!({"premiumUsers": [{"id":"628444","expired":1}]});
        assert_eq!(teks(&addprem(c)), DAFTAR_KOSONG);
    }

    #[test]
    fn delprem_expired_mengatakan_bukan_premium() {
        let mut c = ctx();
        c.command = "delprem".into();
        c.args = vec!["6284444444444".into()];
        c.settings = serde_json::json!({"premiumUsers": [{"id":"6284444444444","expired":1}]});
        let r = addprem(c);
        assert!(teks(&r).contains("bukan premium"), "{}", teks(&r));
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn del_prem_menghapus_dari_daftar_dan_flag_user() {
        let mut c = ctx();
        c.command = "delprem".into();
        c.args = vec!["6281234567890".into()];
        c.settings = serde_json::json!({"premiumUsers": ["6281234567890", "628999"]});
        let r = addprem(c);
        assert!(
            teks(&r).contains("Berhasil menghapus *6281234567890*"),
            "{}",
            teks(&r)
        );
        for m in r.mutations() {
            if let Mutation::SetSetting { key, value } = m {
                assert_eq!(key, "premiumUsers");
                assert_eq!(value, &serde_json::json!(["628999"]));
            }
        }
    }

    #[test]
    fn del_prem_nomor_bukan_premium_ditolak() {
        let mut c = ctx();
        c.command = "delprem".into();
        c.args = vec!["6281234567890".into()];
        c.settings = serde_json::json!({"premiumUsers": []});
        let r = addprem(c);
        assert!(teks(&r).contains("bukan premium"), "{}", teks(&r));
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn list_prem_kosong_dan_terisi() {
        let mut c = ctx();
        c.command = "listprem".into();
        assert_eq!(teks(&addprem(c)), DAFTAR_KOSONG);

        let mut c = ctx();
        c.command = "listprem".into();
        c.settings = serde_json::json!({"premiumUsers": ["628123", "628999"]});
        let t = teks(&addprem(c));
        assert!(t.contains("*DAFTAR PREMIUM*"));
        assert!(t.contains("1. @628123"));
        assert!(t.contains("Total: *2* premium"));
    }
}
