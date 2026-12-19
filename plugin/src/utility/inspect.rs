//! Info grup atau saluran WhatsApp via link.
//!
//! yang tidak ada di `Ctx`; handler untuk teks tidak kosong diakhiri dengan
//! `src/utility/mod.rs` secara manual (mod.rs milik plugin lain — dilarang menyentuh per
//! brief).

use oktz_plugin_api::{Ctx, Reply, plugin};

/// Kartu pakai.
pub(crate) fn pakai(prefix: &str) -> String {
    crate::common::i18n_tr_fill(
        "plugins.inspect.k2db9ff69f5",
        &[
            ("p0", &format!("{}", prefix)),
            ("p1", &format!("{}", prefix)),
        ],
    )
}

#[cfg(test)]
pub(crate) fn kode_undangan_grup(text: &str) -> Option<String> {
    // Regex sederhana tanpa dependency: cari `chat.whatsapp.com/` lalu ambil
    let marker = "chat.whatsapp.com/";
    let pos = text.find(marker)?;
    let setelah = &text[pos + marker.len()..];
    let mut kode = String::new();
    for c in setelah.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            kode.push(c);
        } else {
            break;
        }
    }
    if kode.is_empty() { None } else { Some(kode) }
}

#[cfg(test)]
pub(crate) fn id_saluran(text: &str) -> Option<String> {
    let marker = "whatsapp.com/channel/";
    let pos = text.find(marker)?;
    let setelah = &text[pos + marker.len()..];
    let mut id = String::new();
    for c in setelah.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            id.push(c);
        } else {
            break;
        }
    }
    if id.is_empty() { None } else { Some(id) }
}

#[cfg(test)]
pub(crate) fn adalah_id_angka(text: &str) -> bool {
    let bersih = text.trim();
    !bersih.is_empty() && bersih.bytes().all(|b| b.is_ascii_digit())
}

/// Saluran valid: cocok pola, atau berakhir `@newsletter`, atau ID angka.
#[cfg(test)]
pub(crate) fn saluran_valid(text: &str) -> bool {
    id_saluran(text).is_some() || text.ends_with("@newsletter") || adalah_id_angka(text)
}

#[plugin(
    name = "inspect",
    alias = ["cekgrup", "ceksaluran", "channelinfo"],
    category = "utility",
    description = "Inspect info grup atau saluran WhatsApp via link",
    usage = ".inspect <link grup/saluran>",
    example = ".inspect https://chat.whatsapp.com/xxx",
    cooldown = 10,
    energi = 1,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn inspect(ctx: Ctx) -> Reply {
    let text = ctx.text.trim();
    if text.is_empty() {
        return Reply::text(pakai(&ctx.prefix));
    }

    Reply::text(crate::common::error_template(&ctx)).with_reaction("☢")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_dan_alias() {
        // , jadi `.inspect` menunjuk plugin
        // ini walau `q` juga memakai `inspect` sebagai alias
        // registrasi, jadi lookup di sini harus lewat nama.
        let p = oktz_plugin_api::all_plugins()
            .iter()
            .copied()
            .find(|p| p.meta.name == "inspect")
            .unwrap();
        assert_eq!(p.meta.name, "inspect");
        assert_eq!(p.meta.alias, ["cekgrup", "ceksaluran", "channelinfo"]);
        assert_eq!(p.meta.category, "utility");
        assert_eq!(p.meta.cooldown, 10);
        assert_eq!(p.meta.energi, 1);
    }

    #[test]
    fn tanpa_text_tampilkan_pakai() {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "inspect".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            ..Ctx::default()
        };
        let r = inspect(ctx);
        let teks = r.without_mutations().text_body().unwrap();
        assert_eq!(teks, pakai("."));
    }

    #[test]
    fn kode_undangan_grup_ambil_token_setelah_marker() {
        assert_eq!(
            kode_undangan_grup("https://chat.whatsapp.com/Abc123"),
            Some("Abc123".to_string())
        );
        assert_eq!(
            kode_undangan_grup("https://chat.whatsapp.com/Abc123&extra"),
            Some("Abc123".to_string())
        );
        assert_eq!(kode_undangan_grup("https://example.com/x"), None);
        assert_eq!(kode_undangan_grup("chat.whatsapp.com/"), None);
    }

    #[test]
    fn id_saluran_ambil_token_setelah_marker() {
        assert_eq!(
            id_saluran("https://whatsapp.com/channel/0029Vb8z7S0KrWQvCa8i0J0I"),
            Some("0029Vb8z7S0KrWQvCa8i0J0I".to_string())
        );
        assert_eq!(id_saluran("https://chat.whatsapp.com/x"), None);
    }

    #[test]
    fn saluran_valid_accepts_link_newsletter_or_numeric_id() {
        assert!(saluran_valid(
            "https://whatsapp.com/channel/0029Vb8z7S0KrWQvCa8i0J0I"
        ));
        assert!(saluran_valid("120363411617217441@newsletter"));
        assert!(saluran_valid("123"));
        assert!(!saluran_valid(""));
        assert!(!saluran_valid(" "));
        assert!(!saluran_valid("abc"));
        assert!(!saluran_valid("https://chat.whatsapp.com/xxx"));
    }

    #[test]
    fn adalah_id_angka_accepts_only_digits() {
        assert!(adalah_id_angka("123"));
        assert!(!adalah_id_angka(""));
        assert!(!adalah_id_angka(" "));
        assert!(!adalah_id_angka("abc"));
        assert!(!adalah_id_angka("12abc"));
    }

    #[test]
    fn link_grup_atau_saluran_tanpa_sock_akhir_error_template() {
        let ctx = Ctx {
            prefix: ".".into(),
            command: "inspect".into(),
            text: "https://chat.whatsapp.com/Abc123".into(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            ..Ctx::default()
        };
        let r = inspect(ctx);
        let teks = r.without_mutations().text_body().unwrap();
        assert_eq!(teks, crate::common::error_template_bawaan(".", "inspect"));
        assert!(
            matches!(
                r.without_mutations(),
                Reply::Reaction { emoji, .. } if emoji == "☢"
            ),
            "harus bereaksi ☢"
        );
    }
}
