use oktz_plugin_api::registry::{CardList, CardRow, CardSection, InteractiveButton};
use oktz_plugin_api::{Ctx, InfoJadibot, Reply, plugin};

fn owner_tampil(i: &InfoJadibot) -> String {
    let owner = crate::common::id_dari_target(&i.owner);
    if owner.is_empty() {
        i.owner.clone()
    } else {
        owner
    }
}

fn menu(ctx: &Ctx, entri: &[InfoJadibot]) -> Reply {
    let mut pemilik: Vec<String> = Vec::new();
    for i in entri {
        let owner = owner_tampil(i);
        if !pemilik.contains(&owner) {
            pemilik.push(owner);
        }
    }
    pemilik.sort();

    let mut teks = ctx.tr("plugins.stopjadibot.menu_title").to_string();
    teks.push_str("\n\n");
    let mut sections = Vec::new();
    for owner in &pemilik {
        let judul = ctx.tr_fill("plugins.stopjadibot.menu_section", &[("p0", owner)]);
        teks.push_str(&judul);
        teks.push('\n');
        let mut rows = Vec::new();
        for i in entri.iter().filter(|i| owner_tampil(i) == *owner) {
            let nomor = i.number.to_string();
            let emoji = if i.online { "🟢" } else { "🔴" };
            let status = if i.online { "online" } else { "offline" };
            let uptime = crate::common::format_uptime_detik(i.uptime_secs);
            teks.push_str(&ctx.tr_fill(
                "plugins.stopjadibot.menu_row",
                &[
                    ("p0", &nomor),
                    ("p1", emoji),
                    ("p2", status),
                    ("p3", &uptime),
                    ("p4", owner),
                ],
            ));
            rows.push(
                CardRow::new(
                    format!("{nomor} • {status}"),
                    format!("{}stopjadibot {nomor}", ctx.prefix),
                )
                .description(format!("Pemilik: {owner}")),
            );
        }
        sections.push(CardSection::new(judul).rows(rows));
    }
    let contoh = entri
        .first()
        .map(|i| i.number.to_string())
        .unwrap_or_default();
    teks.push_str(&ctx.tr_fill(
        "plugins.stopjadibot.menu_hint",
        &[("p0", &ctx.prefix), ("p1", &contoh)],
    ));
    let list = CardList::new("🛑 Stop Jadibot", sections).icon("DEFAULT");
    Reply::interactive(teks).with_button_card(InteractiveButton::select(&list))
}

#[plugin(
    name = "stopjadibot",
    alias = ["berhentijadibot", "stopbot", "unjadibot"],
    category = "main",
    description = "Hentikan sesi jadibot kamu",
    usage = ".stopjadibot [nomor]",
    example = ".stopjadibot 628xxx",
    cooldown = 10,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn stopjadibot(ctx: Ctx) -> Reply {
    let entri = crate::common::jadibot_terlihat(&ctx);
    if entri.is_empty() {
        return Reply::text(ctx.tr("plugins.stopjadibot.msg_4").to_string());
    }

    let Some(target) = ctx.args.first() else {
        return menu(&ctx, &entri);
    };
    let target = target.trim();
    let nomor_target = crate::common::id_dari_target(target);
    let cocok: Vec<&InfoJadibot> = entri
        .iter()
        .filter(|i| {
            if target.starts_with("main:jadibot:") {
                i.scope == target
            } else {
                !nomor_target.is_empty() && crate::common::id_dari_target(&i.number) == nomor_target
            }
        })
        .collect();
    if cocok.is_empty() {
        let tampil = if !nomor_target.is_empty() {
            nomor_target
        } else {
            target.to_string()
        };
        return Reply::text(ctx.tr_fill("plugins.stopjadibot.not_found", &[("p0", &tampil)]));
    }

    let mut berhasil = 0;
    let mut gagal = Vec::new();
    for i in &cocok {
        match ctx.jadibot().jadibot_stop(&i.scope) {
            Ok(()) => berhasil += 1,
            Err(e) => gagal.push(e),
        }
    }

    if berhasil == 0 {
        return Reply::text(ctx.tr_fill("plugins.stopjadibot.msg_1", &[("p0", &gagal.join("; "))]));
    }
    let mut teks = if cocok.len() == 1 && gagal.is_empty() {
        ctx.tr_fill(
            "plugins.stopjadibot.stopped_number",
            &[("p0", &cocok[0].number.to_string())],
        )
    } else {
        ctx.tr_fill(
            "plugins.stopjadibot.msg_2",
            &[("p0", &format!("{}", berhasil))],
        )
    };
    if !gagal.is_empty() {
        teks.push_str(&ctx.tr_fill(
            "plugins.stopjadibot.msg_3",
            &[
                ("p0", &format!("{}", gagal.len())),
                ("p1", &gagal.join("; ").to_string()),
            ],
        ));
    }
    Reply::text(teks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_jadibot::{StubJadibot, sesi};
    use std::sync::Arc;

    const ME: &str = "628111@s.whatsapp.net";

    fn ctx(jadibot: Arc<StubJadibot>) -> Ctx {
        Ctx {
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "stopjadibot".into(),
            jadibot,
            ..Default::default()
        }
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .expect("harus ada teks")
            .to_string()
    }

    fn stub_dua() -> Arc<StubJadibot> {
        let j = StubJadibot::default();
        *j.info.lock().unwrap() = vec![
            sesi("628111", "628111", true, 61),
            sesi("628111", "628112", false, 0),
        ];
        Arc::new(j)
    }

    #[test]
    fn meta_tidak_premium_supaya_bisa_dihapus_saat_premium_habis() {
        let p = oktz_plugin_api::find("stopjadibot").unwrap();
        assert_eq!(p.meta.category, "main");
        assert!(!p.meta.is_premium);
        assert!(!p.meta.is_owner);
        assert_eq!(p.meta.alias, ["berhentijadibot", "stopbot", "unjadibot"]);
    }

    #[test]
    fn tanpa_argumen_menampilkan_menu_tanpa_menghapus() {
        let jadibot = stub_dua();
        let r = stopjadibot(ctx(Arc::clone(&jadibot)));
        assert!(jadibot.dihentikan.lock().unwrap().is_empty());
        let t = teks(&r);
        assert!(t.contains("628111") && t.contains("628112"), "{t}");
        assert!(t.contains("stopjadibot"), "{t}");
    }

    #[test]
    fn menu_punya_pilihan_nomor_yang_bisa_diklik() {
        let r = stopjadibot(ctx(stub_dua()));
        let Reply::Interactive { kartu } = r.without_mutations() else {
            panic!("harus interactive");
        };
        let button = &kartu.buttons[0];
        assert_eq!(button.name, "single_select");
        let ids: Vec<&str> = button.params["sections"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["rows"].as_array().unwrap())
            .filter_map(|row| row["id"].as_str())
            .collect();
        assert!(ids.contains(&".stopjadibot 628111"), "{ids:?}");
        assert!(ids.contains(&".stopjadibot 628112"), "{ids:?}");
    }

    #[test]
    fn menghentikan_hanya_scope_yang_dipilih() {
        let jadibot = stub_dua();
        let mut c = ctx(Arc::clone(&jadibot));
        c.args = vec!["628112".into()];
        let r = stopjadibot(c);

        assert_eq!(
            *jadibot.dihentikan.lock().unwrap(),
            ["main:jadibot:628111:628112"]
        );
        assert!(teks(&r).contains("628112"));
    }

    #[test]
    fn owner_bisa_menghentikan_jadibot_milik_orang_lain() {
        let jadibot = StubJadibot::default();
        *jadibot.info.lock().unwrap() = vec![
            sesi("628111", "628111", true, 10),
            sesi("628222", "628222", false, 5),
        ];
        let jadibot = Arc::new(jadibot);
        let mut c = ctx(Arc::clone(&jadibot));
        c.is_owner = true;
        c.args = vec!["628222".into()];
        let r = stopjadibot(c);
        assert_eq!(
            *jadibot.dihentikan.lock().unwrap(),
            ["main:jadibot:628222:628222"]
        );
        assert!(teks(&r).contains("628222"));
    }

    #[test]
    fn premium_tidak_bisa_menghentikan_milik_orang_lain() {
        let jadibot = stub_dua();
        let mut c = ctx(Arc::clone(&jadibot));
        c.is_premium = true;
        c.args = vec!["628222".into()];
        let r = stopjadibot(c);
        assert!(jadibot.dihentikan.lock().unwrap().is_empty());
        assert!(teks(&r).to_lowercase().contains("tidak ditemukan"));
    }

    #[test]
    fn tanpa_sesi_memberi_pesan_jelas() {
        let jadibot = Arc::new(StubJadibot::default());
        let r = stopjadibot(ctx(jadibot));
        assert!(teks(&r).to_lowercase().contains("tidak ada"));
    }
}
