//! Keluar dari grup / hapus grup.

use oktz_plugin_api::{Ctx, Reply, plugin};

/// Kartu pakai saat tidak ada argumen dan bukan di grup, atau JID tidak valid.
fn help() -> String {
    crate::common::i18n_tr("plugins.hapusgrup.kf0892ba410")
}

/// Bersihkan JID: hanya sisakan digit, `@`, dan titik.
fn bersihkan_jid(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_digit() || *c == '@' || *c == '.')
        .collect()
}

/// Bentuk JID grup dari argumen; `None` bila tidak ada karakter yang tersisa.
fn target_jid_dari_arg(raw: &str) -> Option<String> {
    let cleaned = bersihkan_jid(raw);
    let inti = cleaned.trim_end_matches(['@', '.']);
    if inti.is_empty() {
        return None;
    }
    if inti.ends_with("@g.us") {
        Some(inti.to_string())
    } else {
        Some(format!("{inti}@g.us"))
    }
}

#[plugin(
    name = "hapusgrup",
    commands = [
        "deletegrup", "delgrup",
    ],
    alias = [],
    category = "owner",
    description = "Keluar dari grup / hapus grup",
    usage = ".hapusgrup (di dalam grup) atau .hapusgrup <jid>",
    example = ".hapusgrup",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true
)]
pub fn hapusgrup(ctx: Ctx) -> Reply {
    let target_jid = match ctx.args.first() {
        Some(raw) => match target_jid_dari_arg(raw) {
            Some(jid) => jid,
            None => return Reply::text(help()),
        },
        None => {
            if ctx.is_group {
                ctx.chat.clone()
            } else {
                return Reply::text(help());
            }
        }
    };

    if !target_jid.ends_with("@g.us") {
        return Reply::text(help());
    }

    let group_name = match ctx.sock().metadata_grup(&target_jid) {
        Ok(meta) => meta
            .get("subject")
            .and_then(|v| v.as_str())
            .unwrap_or(&target_jid)
            .to_string(),
        Err(_) => target_jid.clone(),
    };

    match ctx.sock().keluar_grup(&target_jid) {
        Ok(()) => Reply::text(ctx.tr_fill(
            "plugins.hapusgrup.kaa1e8b8113",
            &[
                ("p0", &group_name.to_string()),
                ("p1", &target_jid.to_string()),
            ],
        ))
        .with_reaction("✅"),
        Err(err) => Reply::text(ctx.tr_fill(
            "plugins.hapusgrup.k61f6210bab",
            &[("p0", &err.pesan.to_string())],
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx_sock_ok(args: Vec<String>, is_group: bool, chat: &str) -> Ctx {
        Ctx {
            text: args.join(" "),
            args,
            sender: "628111@s.whatsapp.net".into(),
            chat: chat.to_string(),
            prefix: ".".into(),
            command: "hapusgrup".into(),
            is_group,
            is_owner: true,
            ..Ctx::default()
        }
    }

    #[test]
    fn tanpa_argumen_di_bukan_grup_mengembalikan_kontoh_pakai() {
        let ctx = ctx_sock_ok(vec![], false, "628111@s.whatsapp.net");
        let r = hapusgrup(ctx);
        assert!(r.text_body().unwrap().contains("ʜᴀᴘᴜs ɢʀᴜᴘ"));
    }

    #[test]
    fn argumen_tanpa_gus_ditambahi_gus() {
        let ctx = ctx_sock_ok(vec!["1234567890".into()], false, "x");
        let r = hapusgrup(ctx);
        // SockMati: metadata dan groupLeave gagal sehingga keluar jalur error.
        assert_eq!(
            r.text_body().unwrap(),
            "❌ Gagal keluar dari grup: sock tidak tersedia"
        );
    }

    #[test]
    fn argumen_dibersihkan_dan_ditambahi_gus() {
        assert_eq!(
            target_jid_dari_arg("123-456@g.us"),
            Some("123456@g.us".to_string())
        );
        assert_eq!(
            target_jid_dari_arg("1234567890"),
            Some("1234567890@g.us".to_string())
        );
        assert_eq!(target_jid_dari_arg("abc"), None);
    }

    #[test]
    fn argumen_tak_layak_menampilkan_bantuan() {
        let ctx = ctx_sock_ok(vec!["abc".into()], false, "x");
        let r = hapusgrup(ctx);
        assert!(r.text_body().unwrap().contains("ʜᴀᴘᴜs ɢʀᴜᴘ"));
    }

    #[test]
    fn tanpa_argumen_di_grup_memakai_chat_sebagai_target() {
        let ctx = ctx_sock_ok(vec![], true, "123456@g.us");
        let r = hapusgrup(ctx);
        assert_eq!(
            r.text_body().unwrap(),
            "❌ Gagal keluar dari grup: sock tidak tersedia"
        );
    }

    #[test]
    fn terdaftar_dengan_semua_kunci() {
        let p = oktz_plugin_api::find("hapusgrup").expect("hapusgrup terdaftar");
        assert_eq!(p.meta.name, "hapusgrup");
        assert_eq!(p.meta.commands, ["deletegrup", "delgrup"]);
        assert!(p.meta.alias.is_empty());
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        for kunci in ["hapusgrup", "deletegrup", "delgrup"] {
            assert_eq!(
                oktz_plugin_api::find(kunci).unwrap().meta.name,
                "hapusgrup",
                "kunci {kunci} harus resolve ke hapusgrup"
            );
        }
    }
}
