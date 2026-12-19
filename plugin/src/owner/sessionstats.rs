//! Menampilkan status penyimpanan sesi.
//!
//! `Ctx` tidak membawa koneksi Turso atau metadata snapshot `session_state`,
//! jadi cabang yang bisa ditampilkan adalah status belum ada sesi tersimpan.

use oktz_plugin_api::{Ctx, Reply, plugin};

fn tanpa_key() -> String {
    crate::common::i18n_tr("plugins.sessionstats.k9ff7c569f5")
}

#[plugin(
    name = "sessionstats",
    alias = ["sessionstat", "statkeys"],
    category = "owner",
    description = "Menampilkan status penyimpanan sesi",
    usage = ".sessionstats",
    example = ".sessionstats",
    cooldown = 30,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn sessionstats(_ctx: Ctx) -> Reply {
    Reply::text(tanpa_key()).with_reaction("📊")
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::find;

    #[test]
    fn terdaftar_dengan_meta() {
        let p = find("sessionstats").unwrap();
        assert_eq!(p.meta.name, "sessionstats");
        assert_eq!(p.meta.alias, ["sessionstat", "statkeys"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.description, "Menampilkan status penyimpanan sesi");
        assert_eq!(p.meta.usage, ".sessionstats");
        assert_eq!(p.meta.example, ".sessionstats");
        assert_eq!(p.meta.cooldown, 30);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn alias_menunjuk_ke_plugin_ini() {
        for a in ["sessionstat", "statkeys"] {
            assert_eq!(
                find(a).map(|e| e.meta.name.as_str()),
                Some("sessionstats"),
                "{a}"
            );
        }
    }

    #[test]
    fn output_status_tanpa_sesi() {
        let r = sessionstats(Ctx {
            command: "sessionstats".into(),
            ..Ctx::default()
        });
        assert_eq!(
            r.without_mutations().text_body(),
            Some(
                "╭┈┈⬡「 📊 *sᴇssɪᴏɴ sᴛᴀᴛs* 」\n┃\n┃ ɴᴏ ᴋᴇʏ ᴛᴇʀsɪᴍᴘᴀɴ\n> _Turso tidak aktif atau belum ada key._\n╰┈┈⬡"
            )
        );
        match r.without_mutations() {
            Reply::Reaction { emoji, .. } => assert_eq!(emoji, "📊"),
            other => panic!("harus Reaction, dapat {other:?}"),
        }
    }
}
