//! Restart proses bot.

use oktz_plugin_api::{Ctx, ProcessAction, Reply, plugin};

pub(crate) fn waktu_id(ms: i64) -> String {
    let (_, _, _, h, mi, s) = crate::common::jakarta_parts(ms);
    format!("{h:02}.{mi:02}.{s:02}")
}

/// Blok info.
pub(crate) fn blok_info(waktu: &str, pid: u32) -> String {
    crate::common::i18n_tr_fill(
        "plugins.restart.kac8be7e4b8",
        &[("p0", &format!("{}", waktu)), ("p1", &format!("{}", pid))],
    )
}

#[plugin(
    name = "restart",
    alias = ["reset", "reboot", "restartbot"],
    category = "owner",
    description = "Restart bot process (real restart)",
    usage = ".restart",
    example = ".restart",
    cooldown = 30,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn restart(ctx: Ctx) -> Reply {
    if !ctx.is_owner {
        return Reply::text(ctx.tr("plugins.restart.k813f6db72b").to_string());
    }

    let waktu = waktu_id(crate::common::now_ms());
    let pid = std::process::id();

    if let Err(e) = ctx.process().request(ProcessAction::Restart) {
        tracing::warn!(error = %e, "permintaan restart gagal dikirim");
    }

    Reply::sequence(vec![
        Reply::None.with_reaction("🔄"),
        Reply::text(blok_info(&waktu, pid)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct KontrolProses {
        aksi: Mutex<Vec<ProcessAction>>,
    }

    impl oktz_plugin_api::ProcessControl for KontrolProses {
        fn request(&self, action: ProcessAction) -> Result<(), String> {
            self.aksi.lock().unwrap().push(action);
            Ok(())
        }
    }

    fn run(is_owner: bool) -> Reply {
        restart(Ctx {
            prefix: ".".into(),
            command: "restart".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            is_owner,
            ..Default::default()
        })
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    #[test]
    fn meta_dan_alias_sesuai() {
        let p = oktz_plugin_api::find("restart").unwrap();
        assert_eq!(p.meta.name, "restart");
        assert_eq!(p.meta.alias, ["reset", "reboot", "restartbot"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.description, "Restart bot process (real restart)");
        assert_eq!(p.meta.usage, ".restart");
        assert_eq!(p.meta.example, ".restart");
        assert_eq!(p.meta.cooldown, 30);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
    }

    #[test]
    fn bukan_owner_menolak() {
        let r = run(false);
        assert_eq!(teks(&r), "❌ *Owner Only!*");
    }

    #[test]
    fn blok_info_pola() {
        let t = blok_info("05.13.20", 4242);
        assert!(t.starts_with("🔄 *ʀᴇsᴛᴀʀᴛɪɴɢ ʙᴏᴛ...*"));
        assert!(t.contains("┃ ⏰ Time: 05.13.20"));
        assert!(t.contains("┃ 🔧 Method: Process Spawn"));
        assert!(t.contains("┃ 📦 PID: 4242"));
        assert!(t.ends_with("> Proses mungkin memakan waktu 10-30 detik"));
    }

    #[test]
    fn waktu_id_format_titik() {
        // 2023-11-15 06:00:00 WIB
        assert_eq!(waktu_id(1_700_002_800_000), "06.00.00");
    }

    #[test]
    fn urutan_balasan_sesuai_format() {
        let r = run(true);
        let Reply::Sequence(list) = r.without_mutations() else {
            panic!("harus Sequence");
        };
        assert_eq!(list.len(), 2);
        assert!(matches!(
            list[0].without_mutations(),
            Reply::Reaction { .. }
        ));
        assert!(
            list[1]
                .text_body()
                .unwrap()
                .starts_with("🔄 *ʀᴇsᴛᴀʀᴛɪɴɢ ʙᴏᴛ...*")
        );
    }

    #[test]
    fn owner_meminta_restart_ke_kontrol_proses() {
        let kontrol = Arc::new(KontrolProses::default());
        let r = restart(Ctx {
            prefix: ".".into(),
            command: "restart".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            is_owner: true,
            process: kontrol.clone(),
            ..Default::default()
        });
        let Reply::Sequence(list) = r.without_mutations() else {
            panic!("harus Sequence");
        };
        assert_eq!(list.len(), 2);
        assert_eq!(*kontrol.aksi.lock().unwrap(), vec![ProcessAction::Restart]);
    }
}
