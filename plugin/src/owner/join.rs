//! Bot join ke grup lewat link invite.

use oktz_plugin_api::{Ctx, Reply, plugin};
use serde_json::Value;

const MAX_JOIN: usize = 2;

/// Prefix link invite yang dikenali.
const PREFIX: [&str; 2] = ["chat.whatsapp.com/", "invite.whatsapp.com/"];

/// Panjang minimum kode invite (`{20,}`).
const MIN_KODE: usize = 20;

/// Teks bantuan.
pub(crate) fn bantuan(prefix: &str) -> String {
    format!(
        "🔗 *Join Grup*\n\n\
         Bot akan join ke grup berdasarkan link invite yang kamu berikan.\n\n\
         *PENGGUNAAN:*\n\
         > *{prefix}join <link>* — Join via link langsung\n\
         > *{prefix}join* (reply pesan) — Join dari link di pesan yang di-reply\n\n\
         *CONTOH:*\n\
         > *{prefix}join https://chat.whatsapp.com/xxx*\n\
         > Reply pesan berisi link lalu ketik *{prefix}join*\n\n\
         _Bot akan mendeteksi semua link grup di pesan dan join satu per satu_"
    )
}

///
pub(crate) fn tanpa_link() -> String {
    String::from(
        "❌ *Tidak Ada Link Grup*\n\n\
         > Bot tidak menemukan link invite grup di pesan tersebut.\n\n\
         *Format link yang didukung:*\n\
         > *https://chat.whatsapp.com/xxx*\n\
         > *https://invite.whatsapp.com/xxx*",
    )
}

///
#[allow(dead_code)] // helper cek member; belum ada di `Ctx`
pub(crate) fn sudah_member(subjek: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.join.k42fc2f725e",
        &[("p0", &format!("{}", subjek))],
    )
}

///
pub(crate) fn gagal_join(pesan: &str) -> String {
    crate::common::i18n_tr_fill("plugins.join.k10fd7ce0a6", &[("p0", &format!("{}", pesan))])
}

///
pub(crate) fn berhasil(subjek: &str, member: i64, owner: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.join.k307e3ee5b4",
        &[
            ("p0", &format!("{}", subjek)),
            ("p1", &format!("{}", member)),
            ("p2", &format!("{}", owner)),
        ],
    )
}

/// `extractAllInviteCodes` — semua kode invite
/// ditemukan, unik dan berurutan kemunculan.
pub(crate) fn kode_invite(teks: &str) -> Vec<String> {
    let lower = teks.to_lowercase();
    let mut hasil: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < lower.len() {
        let Some(prefix) = PREFIX.iter().find(|p| lower[i..].starts_with(**p)) else {
            i += 1;
            continue;
        };
        let start = i + prefix.len();
        let mut j = start;
        let byte = lower.as_bytes();
        while j < byte.len() && (byte[j].is_ascii_alphanumeric()) {
            j += 1;
        }
        let kode = &teks[start..j];
        if kode.chars().count() >= MIN_KODE && !hasil.iter().any(|k| k == kode) {
            hasil.push(kode.to_string());
        }
        i = j.max(i + 1);
    }
    hasil
}

/// Petakan pesan error BAileys ke teks yang sama dengan versi awal.
pub(crate) fn petakan_error(pesan: &str) -> String {
    if pesan.contains("not-authorized") {
        crate::common::i18n_tr("plugins.join.k7d469f3aba")
    } else if pesan.contains("gone") || pesan.contains("item-not-found") || pesan.contains("404") {
        crate::common::i18n_tr("plugins.join.k5eb29c7484")
    } else if pesan.contains("conflict") {
        crate::common::i18n_tr("plugins.join.kabe17eb497")
    } else {
        crate::common::i18n_tr("plugins.join.k457385c13e")
    }
}

/// Hasil percobaan join satu grup.
struct HasilJoin {
    sukses: bool,
    subjek: String,
    member: i64,
    owner: String,
    error: String,
}

/// `joinGroup`.
fn join_grup(ctx: &Ctx, kode: &str) -> HasilJoin {
    let Ok(info) = ctx.sock().info_undangan(kode) else {
        return HasilJoin {
            sukses: false,
            subjek: String::new(),
            member: 0,
            owner: String::new(),
            error: crate::common::i18n_tr("plugins.join.kc44bf95351"),
        };
    };
    let subjek = info
        .get("subject")
        .and_then(Value::as_str)
        .unwrap_or("Unknown")
        .to_string();
    let member = info
        .get("size")
        .and_then(Value::as_i64)
        .or_else(|| {
            info.get("participants")
                .and_then(Value::as_array)
                .map(|a| a.len() as i64)
        })
        .unwrap_or(0);
    let owner = info
        .get("owner")
        .and_then(Value::as_str)
        .map(|s| s.split('@').next().unwrap_or(s).to_string())
        .unwrap_or_else(|| "Unknown".to_string());

    match ctx.sock().terima_undangan(kode) {
        Ok(_) => HasilJoin {
            sukses: true,
            subjek,
            member,
            owner,
            error: String::new(),
        },
        Err(e) => HasilJoin {
            sukses: false,
            subjek,
            member,
            owner,
            error: petakan_error(&e.pesan),
        },
    }
}

#[plugin(
    name = "join",
    alias = ["joingrup", "joingroup", "gabung"],
    category = "owner",
    description = "Bot join ke grup via link invite, support reply pesan yang mengandung link",
    usage = ".join <link> / .join (reply pesan berisi link)",
    example = ".join https://chat.whatsapp.com/xxx",
    cooldown = 30,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn join(ctx: Ctx) -> Reply {
    // `m.args.join(" ").trim()`.
    let input = ctx.args.join(" ").trim().to_string();
    let mut sumber = input;
    if sumber.is_empty()
        && let Some(q) = ctx.quoted()
    {
        sumber = q.text.clone();
    }

    if sumber.is_empty() {
        return Reply::text(bantuan(&ctx.prefix));
    }

    let kode_kode = kode_invite(&sumber);
    if kode_kode.is_empty() {
        return Reply::text(tanpa_link());
    }
    if kode_kode.len() > MAX_JOIN {
        return Reply::text(ctx.tr_fill(
            "plugins.join.k443e845eb4",
            &[("p0", &format!("{}", MAX_JOIN))],
        ));
    }

    if kode_kode.len() == 1 {
        let hasil = join_grup(&ctx, &kode_kode[0]);
        if !hasil.sukses {
            return Reply::text(gagal_join(&hasil.error)).with_reaction("❌");
        }
        return Reply::text(berhasil(&hasil.subjek, hasil.member, &hasil.owner))
            .with_reaction("✅");
    }

    let mut teks = ctx.tr_fill(
        "plugins.join.k93a7fa63ec",
        &[("p0", &format!("{}", kode_kode.len()))],
    );
    let mut sukses = 0usize;
    let mut sudah = 0usize;
    let mut gagal = 0usize;
    for (i, kode) in kode_kode.iter().enumerate() {
        let hasil = join_grup(&ctx, kode);
        if hasil.sukses {
            sukses += 1;
            teks.push_str(&ctx.tr_fill(
                "plugins.join.k0d688ed31c",
                &[
                    ("p0", &format!("{}", i + 1)),
                    ("p1", &hasil.subjek.to_string()),
                ],
            ));
        } else if hasil.error == "Bot sudah menjadi member" {
            sudah += 1;
            teks.push_str(&ctx.tr_fill(
                "plugins.join.k7be987d7f6",
                &[
                    ("p0", &format!("{}", i + 1)),
                    ("p1", &hasil.subjek.to_string()),
                ],
            ));
        } else {
            gagal += 1;
            let potong: String = kode.chars().take(12).collect();
            teks.push_str(&ctx.tr_fill(
                "plugins.join.k26ea4bc5ba",
                &[
                    ("p0", &format!("{}", i + 1)),
                    ("p1", &potong.to_string()),
                    ("p2", &hasil.error.to_string()),
                ],
            ));
        }
    }
    teks.push_str(&ctx.tr_fill(
        "plugins.join.k8068aa3403",
        &[
            ("p0", &format!("{}", sukses)),
            ("p1", &format!("{}", sudah)),
            ("p2", &format!("{}", gagal)),
            ("p3", &format!("{}", kode_kode.len())),
        ],
    ));
    Reply::text(teks).with_reaction(if sukses > 0 { "✅" } else { "❌" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, quoted: Option<&str>) -> Reply {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "join".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            text: text.into(),
            args: text.split_whitespace().map(str::to_string).collect(),
            quoted: quoted.map(|t| oktz_plugin_api::QuotedMessage {
                id: "q1".into(),
                sender: "628999@s.whatsapp.net".into(),
                chat: "628111@s.whatsapp.net".into(),
                text: t.into(),
                kind: oktz_plugin_api::QuotedKind::Text,
                mimetype: None,
                file_name: None,
                from_me: false,
                timestamp: 0,
            }),
            ..Default::default()
        };
        join(ctx)
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    #[test]
    fn meta_dan_alias_sama_dengan_js() {
        let p = oktz_plugin_api::find("join").unwrap();
        assert_eq!(p.meta.name, "join");
        assert_eq!(p.meta.alias, ["joingrup", "joingroup", "gabung"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(
            p.meta.description,
            "Bot join ke grup via link invite, support reply pesan yang mengandung link"
        );
        assert_eq!(
            p.meta.usage,
            ".join <link> / .join (reply pesan berisi link)"
        );
        assert_eq!(p.meta.example, ".join https://chat.whatsapp.com/xxx");
        assert_eq!(p.meta.cooldown, 30);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
    }

    #[test]
    fn lebih_dari_dua_link_ditolak() {
        let a = "AbCdEfGhIjKlMnOpQrStUv";
        let b = "BcDeFgHiJkLmNoPqRsTuV";
        let c = "CdEfGhIjKlMnOpQrStUvW";
        let teks_input = format!(
            "https://chat.whatsapp.com/{a} https://chat.whatsapp.com/{b} https://chat.whatsapp.com/{c}"
        );
        let r = run(&teks_input, None);
        assert!(teks(&r).contains("Maksimal"));
    }

    #[test]
    fn tanpa_link_menampilkan_bantuan() {
        let r = run("", None);
        assert_eq!(
            teks(&r),
            "🔗 *Join Grup*\n\n\
             Bot akan join ke grup berdasarkan link invite yang kamu berikan.\n\n\
             *PENGGUNAAN:*\n\
             > *.join <link>* — Join via link langsung\n\
             > *.join* (reply pesan) — Join dari link di pesan yang di-reply\n\n\
             *CONTOH:*\n\
             > *.join https://chat.whatsapp.com/xxx*\n\
             > Reply pesan berisi link lalu ketik *.join*\n\n\
             _Bot akan mendeteksi semua link grup di pesan dan join satu per satu_"
        );
    }

    #[test]
    fn link_pendek_tidak_dikenali_sebagai_invite() {
        let r = run("https://chat.whatsapp.com/abc", None);
        assert_eq!(teks(&r), tanpa_link());
    }

    #[test]
    fn kode_invite_diekstraksi_dan_dideduplikasi() {
        let kode = "AbCdEfGhIjKlMnOpQrStUvWxYz012345";
        let teks_nya = format!("cek {kode} dan https://invite.whatsapp.com/{kode} lagi");
        let hasil = kode_invite(&teks_nya);
        assert_eq!(hasil.len(), 1);
        assert_eq!(hasil[0], kode);
    }

    #[test]
    fn kode_lebih_dari_20_huruf_diambil_sepenuhnya() {
        let kode = "abcdefghijklmnopqrstuvwxyz0123456789";
        let hasil = kode_invite(&format!("https://chat.whatsapp.com/{kode}"));
        assert_eq!(hasil, vec![kode.to_string()]);
    }

    #[test]
    fn pemetaan_error_sama_dengan_js() {
        assert_eq!(
            petakan_error("not-authorized"),
            "Link sudah tidak valid atau expired"
        );
        assert_eq!(
            petakan_error("item-not-found"),
            "Grup tidak ditemukan (link ngasal/sudah direvoke)"
        );
        assert_eq!(petakan_error("conflict"), "Bot sudah menjadi member");
        assert_eq!(
            petakan_error("lain-lain"),
            "Link tidak valid atau bot dilarang join"
        );
    }
}
