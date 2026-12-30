//! Daftar saluran (channel/newsletter) yang diikuti bot: nama, ID, jumlah
//! member. Urutan field dan formatter sama persis dengan `listgroup`.

use oktz_plugin_api::{Ctx, Reply, plugin};

use super::listgroup::{EntriDaftar, KunciDaftar, format_daftar};

const KUNCI_SALURAN: KunciDaftar = KunciDaftar {
    header: "plugins.listch.header",
    kosong: "plugins.listch.kosong",
    item: "plugins.listch.item",
    terpotong: "plugins.listch.terpotong",
    gagal: "plugins.listch.gagal",
    tanpa_nama: "plugins.listch.tanpa_nama",
};

#[plugin(
    name = "listch",
    alias = ["listchannel", "listsaluran", "channellist"],
    category = "owner",
    description = "Lihat daftar saluran yang diikuti bot (nama, ID, jumlah member)",
    usage = ".listch",
    example = ".listch",
    cooldown = 10,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn listch(ctx: Ctx) -> Reply {
    match ctx.sock().semua_saluran() {
        Ok(saluran) => {
            let entri: Vec<EntriDaftar> = saluran
                .into_iter()
                .map(|s| (s.nama, s.jid, Some(s.member)))
                .collect();
            Reply::text(format_daftar(&ctx, &KUNCI_SALURAN, entri))
        }
        Err(_) => Reply::text(ctx.tr(KUNCI_SALURAN.gagal).to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::test_sock::CatatSock;
    use oktz_plugin_api::Saluran;
    use std::sync::Arc;

    fn run(saluran: Option<Vec<Saluran>>) -> String {
        let sock = CatatSock::default();
        *sock.saluran.lock().unwrap() = saluran;
        listch(Ctx {
            command: "listch".into(),
            is_owner: true,
            sock: Arc::new(sock),
            ..Default::default()
        })
        .without_mutations()
        .text_body()
        .expect("harus ada teks")
        .to_string()
    }

    fn saluran(nama: &str, jid: &str, member: u64) -> Saluran {
        Saluran {
            jid: jid.into(),
            nama: nama.into(),
            member,
        }
    }

    #[test]
    fn registers_with_expected_plugin_config() {
        let p = oktz_plugin_api::find("listch").unwrap();
        assert_eq!(p.meta.name, "listch");
        assert_eq!(p.meta.alias, ["listchannel", "listsaluran", "channellist"]);
        assert_eq!(p.meta.category, "owner");
        assert!(p.meta.is_owner);
    }

    #[test]
    fn urutan_field_sama_dengan_listgroup() {
        let t = run(Some(vec![
            saluran("Saluran Beta", "120363222@newsletter", 1_234),
            saluran("saluran alfa", "120363111@newsletter", 0),
        ]));
        assert_eq!(
            t,
            "📢 *DAFTAR SALURAN BOT*\n\
             📊 Total: *2* saluran\n\
             ━━━━━━━━━━━━━━━\n\
             \n1. 🏷️ *Nama:* saluran alfa\n   🆔 *ID:* `120363111@newsletter`\n   👥 *Jumlah member:* —\n\
             \n2. 🏷️ *Nama:* Saluran Beta\n   🆔 *ID:* `120363222@newsletter`\n   👥 *Jumlah member:* 1234\n"
        );
    }

    #[test]
    fn kosong_dan_gagal_memberi_pesan_jelas() {
        assert!(run(Some(vec![])).contains("belum mengikuti saluran"));
        assert!(run(None).contains("Gagal mengambil daftar saluran"));
    }
}
