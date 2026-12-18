//! Satu file untuk tiga command

use oktz_plugin_api::{Ctx, Mutation, Reply, plugin};

use crate::common::{akses_aktif, akses_entries, akses_id, id_dari_target, now_ms, parse_int};
use oktz_wa::bot::status_expired;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const DEFAULT_DAYS: i64 = 30;

/// `text.match(/(\d{10,15})/)` — digit run sepanjang 10..=15, dimulai
/// posisi mana pun di teks gabungan argumen.
fn digits_10_to_15(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if (10..=15).contains(&(i - start)) {
                return Some(chars[start..i].iter().collect());
            }
        } else {
            i += 1;
        }
    }
    None
}

/// `extractNumber` — mention dulu, baru quote, baru nomor di teks argumen.
fn extract_target(ctx: &Ctx) -> Option<String> {
    if let Some(jid) = ctx.mentioned.first() {
        return Some(jid.clone());
    }
    if let Some(q) = ctx.quoted() {
        return Some(q.sender.clone());
    }
    let text = ctx.args.join(" ");
    digits_10_to_15(text.trim()).map(|d| format!("{d}@s.whatsapp.net"))
}

/// Nomor JID ternormalisasi sama seperti gate; JID tanpa digit dibiarkan.
fn to_number(jid: &str) -> String {
    let id = id_dari_target(jid);
    if !id.is_empty() {
        return id;
    }
    jid.chars().take_while(|c| *c != '@').collect()
}

/// `m.args.find(a => /^\d+$/.test(a) && a.length <= 4)`.
fn days_arg(ctx: &Ctx) -> i64 {
    ctx.args
        .iter()
        .find(|a| !a.is_empty() && a.chars().count() <= 4 && a.chars().all(|c| c.is_ascii_digit()))
        .and_then(|a| parse_int(a))
        .unwrap_or(DEFAULT_DAYS)
}

fn add_help(prefix: &str) -> String {
    format!(
        "🤝 *ᴀᴅᴅ ᴘᴀʀᴛɴᴇʀ*\n\n\
         > Cara pakai:\n\
         > `{p}addpartner @tag [hari]`\n\
         > `{p}addpartner 6281xxx 30`\n\n\
         > Default: 30 hari",
        p = prefix
    )
}

pub(crate) const NO_TARGET: &str = "⚠️ Tag atau reply user yang ingin dihapus dari partner.";
pub(crate) const NOT_PARTNER: &str = "⚠️ User tersebut bukan partner.";
pub(crate) const EMPTY: &str = "🤝 *ᴅᴀꜰᴛᴀʀ ᴘᴀʀᴛɴᴇʀ*\n\n> Belum ada partner.";

fn partner_entries(ctx: &Ctx) -> Vec<serde_json::Value> {
    akses_aktif(
        &akses_entries(ctx, "partnerUsers", &["partner", "partnerList"]),
        now_ms(),
    )
}

pub(crate) fn partners(ctx: &Ctx) -> Vec<(String, Option<i64>)> {
    partner_entries(ctx)
        .iter()
        .filter_map(|v| {
            let id = akses_id(v)?;
            Some((id, status_expired(v)))
        })
        .collect()
}

#[plugin(
    name = "addpartner",
    alias = ["delpartner", "listpartner"],
    category = "owner",
    description = "Kelola daftar partner bot",
    usage = ".addpartner <nomor/@tag> [hari]\n.delpartner <nomor/@tag>\n.listpartner\n.cekpartner <nomor/@tag>",
    example = ".addpartner 6281234567890 30",
    cooldown = 3,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn addpartner(ctx: Ctx) -> Reply {
    match ctx.command.as_str() {
        "listpartner" => {
            let list = partners(&ctx);
            if list.is_empty() {
                return Reply::text(EMPTY);
            }
            let now = now_ms();
            let mut txt = ctx.tr("plugins.addpartner.k1f952c19c5").to_string();
            let mut mentions = Vec::new();
            for (i, (id, expired)) in list.iter().enumerate() {
                if let Some(expired) = expired {
                    // `Math.ceil((expired - now) / DAY_MS)` — pembulatan ke atas,
                    // jadi 1 ms sebelum kedaluwarsa masih "1d", bukan "0d".
                    let remaining = (*expired - now).div_euclid(DAY_MS)
                        + i64::from((*expired - now).rem_euclid(DAY_MS) > 0);
                    txt.push_str(&format!(
                        "{}. @{id} — {} ({})\n",
                        i + 1,
                        crate::common::date_long(*expired),
                        if *expired > now {
                            format!("{remaining}d")
                        } else {
                            "Expired".to_string()
                        }
                    ));
                } else {
                    txt.push_str(&format!("{}. @{id} — Permanen\n", i + 1));
                }
                mentions.push(format!("{id}@s.whatsapp.net"));
            }
            txt.push_str(&format!("\nTotal: *{}* partner", list.len()));
            Reply::Text {
                text: txt,
                mentions,
            }
        }
        "delpartner" => {
            let target = match extract_target(&ctx) {
                Some(t) => t,
                None => return Reply::text(NO_TARGET),
            };
            let number = to_number(&target);
            let entries = partner_entries(&ctx);
            let before = entries.len();
            let remaining: Vec<serde_json::Value> = entries
                .into_iter()
                .filter(|v| akses_id(v).as_deref() != Some(number.as_str()))
                .collect();
            if remaining.len() == before {
                return Reply::text(NOT_PARTNER);
            }
            Reply::Text {
                text: ctx.tr_fill(
                    "plugins.addpartner.k2fb57a5862",
                    &[("p0", &number.to_string())],
                ),
                mentions: vec![target],
            }
            .mutating(vec![
                Mutation::SetSetting {
                    key: "partnerUsers".into(),
                    value: serde_json::Value::Array(remaining),
                },
                Mutation::SetUser {
                    jid: format!("{number}@s.whatsapp.net"),
                    data: serde_json::json!({"isPartner": false}),
                },
            ])
        }
        _ => {
            let target = match extract_target(&ctx) {
                Some(t) => t,
                None => return Reply::text(add_help(&ctx.prefix)),
            };
            let number = to_number(&target);
            let now = now_ms();
            let days = days_arg(&ctx);
            let mut list = partner_entries(&ctx);

            let lama = list
                .iter()
                .find(|v| akses_id(v).as_deref() == Some(number.as_str()));
            let renewed = lama.is_some();
            let durasi = days.saturating_mul(DAY_MS);
            let new_expired = match lama.and_then(status_expired) {
                None if renewed => serde_json::Value::Null,
                Some(base) if base > now => serde_json::json!(base.saturating_add(durasi)),
                _ => serde_json::json!(now.saturating_add(durasi)),
            };
            let expired_label = new_expired
                .as_i64()
                .map(crate::common::date_long)
                .unwrap_or_else(|| "Permanen".to_string());
            if renewed {
                list.retain(|v| akses_id(v).as_deref() != Some(number.as_str()));
            }
            list.push(serde_json::json!({
                "id": number,
                "expired": new_expired,
                "addedAt": now,
            }));

            Reply::Text {
                text: ctx.tr_fill(
                    "plugins.addpartner.kaad6db5c55",
                    &[
                        (
                            "p0",
                            (if renewed {
                                "memperpanjang"
                            } else {
                                "menambahkan"
                            }),
                        ),
                        ("p1", &number.to_string()),
                        ("p2", &format!("{}", days)),
                        ("p3", &expired_label.to_string()),
                    ],
                ),
                mentions: vec![target],
            }
            .with_mutation(Mutation::SetSetting {
                key: "partnerUsers".into(),
                value: serde_json::Value::Array(list),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const SENDER: &str = "628111@s.whatsapp.net";

    fn run(command: &str, text: &str, settings: Value, mentioned: Option<&str>) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: command.into(),
            sender: SENDER.into(),
            chat: SENDER.into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            mentioned: mentioned.into_iter().map(String::from).collect(),
            settings,
            ..Default::default()
        };
        (oktz_plugin_api::find(command).unwrap().handler)(ctx)
    }

    fn text_of(r: &Reply) -> &str {
        r.without_mutations().text_body().expect("harus ada teks")
    }

    fn written(r: &Reply) -> Vec<Value> {
        r.mutations()
            .iter()
            .find_map(|m| match m {
                Mutation::SetSetting { key, value } if key == "partnerUsers" => {
                    value.as_array().cloned()
                }
                _ => None,
            })
            .expect("harus ada SetSetting partnerUsers")
    }

    #[test]
    fn registers_with_the_js_plugin_config() {
        let p = oktz_plugin_api::find("addpartner").unwrap();
        assert_eq!(p.meta.name, "addpartner");
        assert_eq!(p.meta.alias, ["delpartner", "listpartner"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.description, "Kelola daftar partner bot");
        assert_eq!(
            p.meta.usage,
            ".addpartner <nomor/@tag> [hari]\n.delpartner <nomor/@tag>\n.listpartner\n.cekpartner <nomor/@tag>"
        );
        assert_eq!(p.meta.example, ".addpartner 6281234567890 30");
        assert_eq!(p.meta.cooldown, 3);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn all_three_commands_reach_the_same_handler() {
        for c in ["addpartner", "delpartner", "listpartner"] {
            assert_eq!(oktz_plugin_api::find(c).unwrap().meta.name, "addpartner");
        }
    }

    #[test]
    fn adding_without_a_target_shows_help_and_writes_nothing() {
        for text in ["", "abc", "123"] {
            let r = run("addpartner", text, serde_json::json!({}), None);
            assert!(
                text_of(&r).starts_with("🤝 *ᴀᴅᴅ ᴘᴀʀᴛɴᴇʀ*"),
                "input {text:?}"
            );
            assert!(r.mutations().is_empty(), "input {text:?}");
        }
    }

    #[test]
    fn a_ten_to_fifteen_digit_number_becomes_a_partner_entry() {
        let r = run(
            "addpartner",
            "6281234567890 30",
            serde_json::json!({}),
            None,
        );
        let list = written(&r);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["id"], serde_json::json!("6281234567890"));
        assert!(text_of(&r).contains("✅ Berhasil menambahkan partner @6281234567890"));
        assert!(text_of(&r).contains("selama *30 hari*"));
    }

    #[test]
    fn addpartner_menulis_partner_users() {
        let before = now_ms();
        let r = run("addpartner", "6281234567890 3", serde_json::json!({}), None);
        let after = now_ms();
        let list = written(&r);
        assert_eq!(list.len(), 1);
        let e = &list[0];
        assert_eq!(e["id"], serde_json::json!("6281234567890"));
        assert_eq!(e["addedAt"].as_i64().is_some_and(|v| v > 0), true);
        let exp = e["expired"].as_i64().expect("expired");
        let dur = 3 * DAY_MS;
        assert!(exp >= before + dur, "{exp} < {}", before + dur);
        assert!(exp <= after + dur, "{exp} > {}", after + dur);
    }

    #[test]
    fn addpartner_migrasi_legacy() {
        let settings = serde_json::json!({"partnerList": [
            {"id": "6282222222222", "expired": null}
        ]});
        let r = run("addpartner", "6283333333333 1", settings, None);
        let ids: Vec<String> = written(&r)
            .iter()
            .map(|v| {
                v.get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        assert_eq!(ids, vec!["6282222222222", "6283333333333"]);
    }

    #[test]
    fn listpartner_hanya_aktif() {
        let settings = serde_json::json!({"partnerUsers": [
            {"id": "6284444444444", "expired": 1}
        ]});
        let r = run("listpartner", "", settings, None);
        assert_eq!(text_of(&r), EMPTY);
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn listpartner_menampilkan_permanen() {
        let settings = serde_json::json!({"partnerUsers": [
            {"id": "6284444444444", "expired": null, "addedAt": 1}
        ]});
        let r = run("listpartner", "", settings, None);
        let t = text_of(&r);
        assert!(t.contains("Permanen"), "{t}");
        assert!(!t.contains("Expired"), "{t}");
        assert!(!t.contains("Invalid Date"), "{t}");
    }

    #[test]
    fn renew_dari_expired_mulai_dari_now() {
        let settings = serde_json::json!({"partnerUsers": [
            {"id": "6281234567890", "expired": 1}
        ]});
        let before = now_ms();
        let r = run("addpartner", "6281234567890 2", settings, None);
        let after = now_ms();
        let exp = written(&r)[0]["expired"].as_i64().expect("expired");
        let dur = 2 * DAY_MS;
        assert!(exp >= before + dur, "{exp} < {}", before + dur);
        assert!(exp <= after + dur, "{exp} > {}", after + dur);
    }

    #[test]
    fn renew_partner_permanen_tetap_permanen() {
        let settings = serde_json::json!({"partnerUsers": [
            {"id": "6281234567890", "expired": null, "addedAt": 1}
        ]});
        let r = run("addpartner", "6281234567890 2", settings, None);
        assert_eq!(written(&r)[0]["expired"], Value::Null);
    }

    #[test]
    fn an_eight_prefixed_number_is_rewritten_to_sixty_two() {
        let r = run("addpartner", "081234567890", serde_json::json!({}), None);
        assert_eq!(written(&r)[0]["id"], serde_json::json!("6281234567890"));
    }

    #[test]
    fn a_mention_wins_over_the_number_in_the_text() {
        let r = run(
            "addpartner",
            "628999000000 5",
            serde_json::json!({}),
            Some("628777@s.whatsapp.net"),
        );
        assert_eq!(written(&r)[0]["id"], serde_json::json!("628777"));
    }

    #[test]
    fn to_number_membuang_sufiks_device() {
        assert_eq!(to_number("628999:3@s.whatsapp.net"), "628999");
        assert_eq!(to_number("0812:5@s.whatsapp.net"), "62812");
    }

    #[test]
    fn renewing_an_existing_partner_replaces_the_expiry_in_place() {
        let existing = serde_json::json!({ "partnerList": [{ "id": "6281234567890", "expired": 4_000_000_000_000i64 }] });
        let r = run("addpartner", "6281234567890 1", existing, None);
        let list = written(&r);
        assert_eq!(list.len(), 1, "tidak boleh menambah entri ganda");
        assert!(text_of(&r).contains("memperpanjang"), "{}", text_of(&r));
    }

    #[test]
    fn deleting_an_unknown_partner_is_refused_and_writes_nothing() {
        let existing =
            serde_json::json!({ "partnerList": [{ "id": "6281234567890", "expired": 1 }] });
        let r = run("delpartner", "628999000000", existing, None);
        assert_eq!(text_of(&r), NOT_PARTNER);
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn deleting_removes_only_the_named_partner() {
        let future = now_ms() + DAY_MS;
        let existing = serde_json::json!({ "partnerList": [
            { "id": "6281234567890", "expired": future },
            { "id": "628999000000", "expired": future },
        ]});
        let r = run("delpartner", "6281234567890", existing, None);
        let list = written(&r);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["id"], serde_json::json!("628999000000"));
        assert!(text_of(&r).contains("✅ Berhasil menghapus @6281234567890"));
    }

    #[test]
    fn deleting_also_disables_the_partner_flag() {
        let future = now_ms() + DAY_MS;
        let existing = serde_json::json!({ "partnerUsers": [
            { "id": "6281234567890", "expired": future }
        ]});
        let r = run("delpartner", "6281234567890", existing, None);
        assert!(r.mutations().iter().any(|m| matches!(
            m,
            Mutation::SetUser { jid, data }
                if jid == "6281234567890@s.whatsapp.net"
                    && data == &serde_json::json!({"isPartner": false})
        )));
    }

    #[test]
    fn deleting_without_a_target_is_refused() {
        let r = run("delpartner", "", serde_json::json!({}), None);
        assert_eq!(text_of(&r), NO_TARGET);
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn listing_an_empty_store_says_so_and_writes_nothing() {
        let r = run("listpartner", "", serde_json::json!({}), None);
        assert_eq!(text_of(&r), EMPTY);
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn listing_numbers_the_partners_and_mentions_each_one() {
        let future = now_ms() + DAY_MS;
        let existing = serde_json::json!({ "partnerList": [
            { "id": "6281234567890", "expired": 4_000_000_000_000i64 },
            { "id": "628999000000", "expired": future },
        ]});
        let r = run("listpartner", "", existing, None);
        let t = text_of(&r);
        assert!(t.starts_with("🤝 *DAFTAR PARTNER*"), "{t}");
        assert!(t.contains("1. @6281234567890"), "{t}");
        assert!(
            !t.contains("Expired"),
            "entry expired tidak boleh tampil: {t}"
        );
        assert!(t.contains("Total: *2* partner"), "{t}");
        match r.without_mutations() {
            Reply::Text { mentions, .. } => {
                assert_eq!(mentions.len(), 2, "satu mention per partner");
                assert_eq!(mentions[0], "6281234567890@s.whatsapp.net");
            }
            other => panic!("harus Text, dapat {other:?}"),
        }
    }

    #[test]
    fn a_malformed_partner_entry_is_skipped_instead_of_panicking() {
        let existing = serde_json::json!({ "partnerList": ["bukan objek", { "expired": 5 }] });
        let r = run("listpartner", "", existing, None);
        assert_eq!(text_of(&r), EMPTY);
        assert!(r.mutations().is_empty());
    }

    #[test]
    fn the_digit_run_scanner_respects_the_ten_to_fifteen_bound() {
        assert_eq!(
            digits_10_to_15("6281234567890"),
            Some("6281234567890".into())
        );
        assert_eq!(
            digits_10_to_15("6281234567890123"),
            None,
            "16 digit ditolak"
        );
        assert_eq!(digits_10_to_15("628123456"), None, "9 digit ditolak");
        assert_eq!(
            digits_10_to_15("halo 6281234567890"),
            Some("6281234567890".into())
        );
    }
}
