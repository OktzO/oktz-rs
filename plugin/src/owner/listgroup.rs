//! Daftar grup yang di-join bot: nama, ID, jumlah member.
//!
//! Formatter daftarnya dipakai bersama `listch` (urutan field sama persis),
//! jadi tinggal di sini; yang beda hanya kunci i18n dan sumber datanya.

use oktz_plugin_api::{Ctx, Reply, plugin};
use serde_json::Value;

/// Batas entri yang ditampilkan; sisanya dinyatakan sebagai terpotong.
/// shortcut: batas tetap, naikkan/paginasi kalau bot rutin join >100 grup.
pub(crate) const MAKS_TAMPIL: usize = 100;

/// Kunci i18n satu daftar (`header`/`terpotong` menerima `{p0}` jumlah,
/// `item` menerima `{p0}` nomor, `{p1}` nama, `{p2}` ID, `{p3}` member).
pub(crate) struct KunciDaftar {
    pub header: &'static str,
    pub kosong: &'static str,
    pub item: &'static str,
    pub terpotong: &'static str,
    pub gagal: &'static str,
    pub tanpa_nama: &'static str,
}

/// Satu entri daftar: (nama, ID, jumlah member). `None`/0 member dirender
/// `—`: bot yang join/ikut berarti member sebenarnya minimal 1, jadi 0
/// hanya muncul kalau server tidak mengirim angkanya.
pub(crate) type EntriDaftar = (String, String, Option<u64>);

/// Susun teks daftar terurut nama (case-insensitive), terpotong di
/// [`MAKS_TAMPIL`] dengan sisa jumlahnya dinyatakan.
pub(crate) fn format_daftar(ctx: &Ctx, kunci: &KunciDaftar, mut entri: Vec<EntriDaftar>) -> String {
    if entri.is_empty() {
        return ctx.tr(kunci.kosong).to_string();
    }
    entri.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then_with(|| a.1.cmp(&b.1))
    });
    let total = entri.len();
    let mut teks = ctx.tr_fill(kunci.header, &[("p0", &total.to_string())]);
    for (i, (nama, id, member)) in entri.iter().take(MAKS_TAMPIL).enumerate() {
        let nama = if nama.trim().is_empty() {
            ctx.tr(kunci.tanpa_nama).to_string()
        } else {
            // Nama grup/saluran bisa berisi newline: ratakan supaya tidak
            // memalsukan entri daftar berikutnya.
            nama.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let member = match member {
            Some(n) if *n > 0 => n.to_string(),
            _ => "—".to_string(),
        };
        teks.push_str(&ctx.tr_fill(
            kunci.item,
            &[
                ("p0", &(i + 1).to_string()),
                ("p1", &nama),
                ("p2", id),
                ("p3", &member),
            ],
        ));
    }
    if total > MAKS_TAMPIL {
        teks.push_str(&ctx.tr_fill(
            kunci.terpotong,
            &[("p0", &(total - MAKS_TAMPIL).to_string())],
        ));
    }
    teks
}

pub(crate) const KUNCI_GRUP: KunciDaftar = KunciDaftar {
    header: "plugins.listgroup.header",
    kosong: "plugins.listgroup.kosong",
    item: "plugins.listgroup.item",
    terpotong: "plugins.listgroup.terpotong",
    gagal: "plugins.listgroup.gagal",
    tanpa_nama: "plugins.listgroup.tanpa_nama",
};

/// Peta `jid -> metadata` hasil `Sock::semua_grup()` jadi entri daftar.
fn entri_grup(semua: &Value) -> Option<Vec<EntriDaftar>> {
    let obj = semua.as_object()?;
    Some(
        obj.iter()
            .map(|(jid, meta)| {
                let id = meta
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(jid)
                    .to_string();
                let nama = meta
                    .get("subject")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let member = meta
                    .get("size")
                    .and_then(Value::as_u64)
                    .filter(|n| *n > 0)
                    .or_else(|| {
                        meta.get("participants")
                            .and_then(Value::as_array)
                            .map(|p| p.len() as u64)
                            .filter(|n| *n > 0)
                    });
                (nama, id, member)
            })
            .collect(),
    )
}

#[plugin(
    name = "listgroup",
    alias = ["listgc", "listgrup", "grouplist"],
    category = "owner",
    description = "Lihat daftar grup yang di-join bot (nama, ID, jumlah member)",
    usage = ".listgroup",
    example = ".listgroup",
    cooldown = 10,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn listgroup(ctx: Ctx) -> Reply {
    let entri = ctx
        .sock()
        .semua_grup()
        .ok()
        .and_then(|semua| entri_grup(&semua));
    match entri {
        Some(entri) => Reply::text(format_daftar(&ctx, &KUNCI_GRUP, entri)),
        None => Reply::text(ctx.tr(KUNCI_GRUP.gagal).to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::test_sock::CatatSock;
    use serde_json::json;
    use std::sync::Arc;

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .expect("harus ada teks")
            .to_string()
    }

    fn run(grup: Option<Value>) -> String {
        let sock = CatatSock::default();
        *sock.grup.lock().unwrap() = grup;
        teks(&listgroup(Ctx {
            command: "listgroup".into(),
            is_owner: true,
            sock: Arc::new(sock),
            ..Default::default()
        }))
    }

    #[test]
    fn registers_with_expected_plugin_config() {
        let p = oktz_plugin_api::find("listgroup").unwrap();
        assert_eq!(p.meta.name, "listgroup");
        assert_eq!(p.meta.alias, ["listgc", "listgrup", "grouplist"]);
        assert_eq!(p.meta.category, "owner");
        assert!(p.meta.is_owner);
    }

    #[test]
    fn urutan_field_nama_id_member_dan_total() {
        let t = run(Some(json!({
            "120363222@g.us": {"id": "120363222@g.us", "subject": "Grup Beta", "size": 42},
            "120363111@g.us": {"id": "120363111@g.us", "subject": "grup alfa", "participants": [{}, {}, {}]}
        })));
        assert_eq!(
            t,
            "👥 *DAFTAR GRUP BOT*\n\
             📊 Total: *2* grup\n\
             ━━━━━━━━━━━━━━━\n\
             \n1. 🏷️ *Nama:* grup alfa\n   🆔 *ID:* `120363111@g.us`\n   👥 *Jumlah member:* 3\n\
             \n2. 🏷️ *Nama:* Grup Beta\n   🆔 *ID:* `120363222@g.us`\n   👥 *Jumlah member:* 42\n"
        );
    }

    #[test]
    fn kosong_dan_gagal_memberi_pesan_jelas() {
        assert!(run(Some(json!({}))).contains("belum join grup"));
        assert!(run(None).contains("Gagal mengambil daftar grup"));
    }

    #[test]
    fn nama_kosong_dan_member_tidak_diketahui() {
        let t = run(Some(json!({
            "120363111@g.us": {"subject": "", "size": 0}
        })));
        assert!(t.contains("*Nama:* (tanpa nama)"), "{t}");
        assert!(
            t.contains("`120363111@g.us`"),
            "ID jatuh ke kunci peta: {t}"
        );
        assert!(t.contains("*Jumlah member:* —"), "{t}");
    }

    #[test]
    fn daftar_panjang_terpotong_dengan_sisa() {
        let entri: Vec<EntriDaftar> = (0..MAKS_TAMPIL + 5)
            .map(|i| (format!("Grup {i:03}"), format!("{i}@g.us"), Some(1)))
            .collect();
        let t = format_daftar(&Ctx::default(), &KUNCI_GRUP, entri);
        assert!(t.contains(&format!("Total: *{}* grup", MAKS_TAMPIL + 5)));
        assert!(t.contains(&format!("{MAKS_TAMPIL}. 🏷️")));
        assert!(!t.contains(&format!("{}. 🏷️", MAKS_TAMPIL + 1)));
        assert!(t.contains("…dan *5* grup lainnya tidak ditampilkan"), "{t}");
    }
}
