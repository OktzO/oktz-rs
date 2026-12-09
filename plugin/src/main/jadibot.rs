use oktz_plugin_api::registry::InteractiveButton;
use oktz_plugin_api::{Ctx, Reply, plugin};
use std::sync::Arc;

const KODE_PAIRING: &str = "OKTZMIAW";

fn kode_pairing() -> String {
    if let Ok(c) = std::env::var("OKTZ_PAIRING_CODE")
        && c.len() == 8
        && c.chars().all(|ch| ch.is_ascii_alphanumeric())
    {
        return c.to_ascii_uppercase();
    }
    KODE_PAIRING.to_string()
}

fn instruksi(kode: &str) -> String {
    format!(
        "╭┈┈⬡「 🤖 *ᴊᴀᴅɪʙᴏᴛ* 」\n\
         ┃\n\
         ┃  *Kode Pairing*\n\
         ┃  ┏━━━━━━━━━━┓\n\
         ┃  ┃ *{kode}* ┃\n\
         ┃  ┗━━━━━━━━━━┛\n\
         ┃\n\
         ╰┈┈⬡\n\n\
         ╭┈┈⬡「 📲 *ᴄᴀʀᴀ ᴛᴀᴜᴛᴋᴀɴ* 」\n\
         ┃ 1. Buka WhatsApp di nomor tujuan\n\
         ┃ 2. Perangkat Tertaut → Tautkan perangkat\n\
         ┃ 3. Pilih \"Tautkan dengan nomor telepon\"\n\
         ┃ 4. Masukkan kode di atas\n\
         ╰┈┈⬡\n\n\
         > Kode berlaku ±3 menit. Jangan bagikan ke siapa pun."
    )
}

fn pesan_gagal(err: &str) -> String {
    let lower = err.to_lowercase();
    if lower.contains("rate-overlimit") || lower.contains("429") {
        "❌ WhatsApp menolak permintaan kode (rate-overlimit/429).\n\n\
         > Tunggu ±1 jam sebelum mencoba lagi. Permintaan berturut-turut akan selalu gagal."
            .to_string()
    } else {
        format!("❌ Gagal memulai jadibot: {err}")
    }
}

#[plugin(
    name = "jadibot",
    category = "main",
    description = "Jadikan nomor WhatsApp sebagai jadibot",
    usage = ".jadibot [nomor]",
    example = ".jadibot 628xxx",
    cooldown = 600,
    energi = 0,
    is_group = false,
    is_private = true,
    is_owner = false,
    is_premium = true,
    is_admin = false,
    is_bot_admin = false
)]
pub fn jadibot(ctx: Ctx) -> Reply {
    let owner = crate::common::id_dari_target(&ctx.sender);
    let kode = kode_pairing();
    let number = match ctx.args.first() {
        Some(target) => crate::common::id_dari_target(target),
        None => owner.clone(),
    };
    if number.is_empty() {
        return Reply::text("❌ Nomor tidak valid. Contoh: `.jadibot 628xxx`");
    }

    match ctx
        .jadibot()
        .jadibot_start(&owner, &number, &kode, &ctx.chat, Arc::clone(&ctx.sock))
    {
        Err(e) => Reply::text(pesan_gagal(&e)),
        Ok(kode) if ctx.args.is_empty() => {
            Reply::interactive(instruksi(&kode)).with_button_card(InteractiveButton::quick_reply(
                "Batalkan",
                format!("{}bataljadibot {number}", ctx.prefix),
            ))
        }
        Ok(kode) => {
            let jid = format!("{number}@s.whatsapp.net");
            match ctx.sock().kirim_ke(&jid, &instruksi(&kode)) {
                Ok(()) => Reply::interactive(format!(
                    "╭┈┈⬡「 ✅ *ᴋᴏᴅᴇ ᴛᴇʀᴋɪʀɪᴍ* 」\n\
                     ┃ Nomor : *{number}*\n\
                     ┃ Status : *Terkirim*\n\
                     ╰┈┈⬡\n\n\
                     > Buka WhatsApp di nomor itu, lalu masukkan kode yang diterima.\n\
                     > Kode berlaku ±3 menit."
                ))
                .with_button_card(InteractiveButton::quick_reply(
                    "Batalkan",
                    format!("{}bataljadibot {number}", ctx.prefix),
                )),
                Err(e) => Reply::interactive(format!("❌ Gagal mengirim kode ke {number}: {e}"))
                    .with_button_card(InteractiveButton::quick_reply(
                        "Batalkan",
                        format!("{}bataljadibot {number}", ctx.prefix),
                    )),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_jadibot::{StubJadibot, StubSock};
    use std::sync::Arc;

    const ME: &str = "628111@s.whatsapp.net";

    fn ctx(args: &[&str], jadibot: Arc<StubJadibot>, sock: Arc<StubSock>) -> Ctx {
        Ctx {
            text: args.join(" "),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            sender: ME.into(),
            chat: ME.into(),
            prefix: ".".into(),
            command: "jadibot".into(),
            jadibot,
            sock,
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
    fn kode_pairing_default_oktzmiaw() {
        assert_eq!(kode_pairing(), "OKTZMIAW");
        assert_eq!(kode_pairing().len(), 8);
        assert!(
            kode_pairing()
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()),
            "kode harus A-Z0-9 agar diterima vendor"
        );
    }

    #[test]
    fn meta_premium_dan_cooldown_panjang() {
        let p = oktz_plugin_api::find("jadibot").unwrap();
        assert_eq!(p.meta.name, "jadibot");
        assert_eq!(p.meta.category, "main");
        assert_eq!(p.meta.cooldown, 600);
        assert!(p.meta.is_premium);
        assert!(!p.meta.is_owner);
        assert!(!p.meta.is_group && p.meta.is_private);
    }

    #[test]
    fn tanpa_argumen_memulai_untuk_pengirim_dan_membalas_kode() {
        let api = Arc::new(StubJadibot::default());
        let sock = Arc::new(StubSock::default());
        let r = jadibot(ctx(&[], Arc::clone(&api), Arc::clone(&sock)));

        let calls = api.dimulai.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "628111");
        assert_eq!(calls[0].1, "628111");
        assert_eq!(calls[0].2.len(), 8);

        assert!(teks(&r).contains("OKTZZLAH"));
        assert!(sock.terkirim.lock().unwrap().is_empty());
    }

    #[test]
    fn satu_argumen_mengirim_kode_ke_nomor_tujuan() {
        let api = Arc::new(StubJadibot::default());
        let sock = Arc::new(StubSock::default());
        let r = jadibot(ctx(&["6282"], Arc::clone(&api), Arc::clone(&sock)));

        let calls = api.dimulai.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "628111");
        assert_eq!(calls[0].1, "6282");

        let terkirim = sock.terkirim.lock().unwrap();
        assert_eq!(terkirim.len(), 1);
        assert_eq!(terkirim[0].0, "6282@s.whatsapp.net");
        assert!(terkirim[0].1.contains("OKTZZLAH"));

        assert!(teks(&r).contains("6282"));
        assert!(!teks(&r).contains("OKTZZLAH"));
    }

    fn tombol_batal(r: &Reply) -> (String, String) {
        match r.without_mutations() {
            Reply::Interactive { kartu } => (
                kartu.buttons[0].params["display_text"]
                    .as_str()
                    .unwrap()
                    .into(),
                kartu.buttons[0].params["id"].as_str().unwrap().into(),
            ),
            _ => panic!("harus interactive"),
        }
    }

    #[test]
    fn balasan_kode_punya_tombol_batal() {
        let api = Arc::new(StubJadibot::default());
        let r = jadibot(ctx(&[], api, Arc::new(StubSock::default())));
        assert_eq!(
            tombol_batal(&r),
            ("Batalkan".into(), ".bataljadibot 628111".into())
        );
    }

    #[test]
    fn tombol_batal_memakai_prefix_ctx() {
        let api = Arc::new(StubJadibot::default());
        let mut c = ctx(&[], api, Arc::new(StubSock::default()));
        c.prefix = "!".into();
        let r = jadibot(c);
        assert_eq!(
            tombol_batal(&r),
            ("Batalkan".into(), "!bataljadibot 628111".into())
        );
    }

    #[test]
    fn target_reply_tanpa_kode_dan_ada_tombol() {
        let api = Arc::new(StubJadibot::default());
        let r = jadibot(ctx(&["6282"], api, Arc::new(StubSock::default())));
        assert!(!teks(&r).contains("OKTZZLAH"));
        assert_eq!(
            tombol_batal(&r),
            ("Batalkan".into(), ".bataljadibot 6282".into())
        );
    }

    #[test]
    fn target_gagal_kirim_tanpa_bocor_kode_dan_ada_tombol() {
        let api = Arc::new(StubJadibot::default());
        let sock = Arc::new(StubSock {
            gagal: true,
            ..Default::default()
        });
        let r = jadibot(ctx(&["6282"], api, sock));
        assert!(!teks(&r).contains("OKTZZLAH"));
        assert_eq!(
            tombol_batal(&r),
            ("Batalkan".into(), ".bataljadibot 6282".into())
        );
    }

    #[test]
    fn kode_429_diterjemahkan() {
        let api = Arc::new(StubJadibot::default());
        *api.hasil_start.lock().unwrap() =
            Err("rate-overlimit (429): too many pairing requests".into());
        let sock = Arc::new(StubSock::default());
        let r = jadibot(ctx(&[], api, sock));
        assert!(teks(&r).contains("Tunggu"), "teks: {}", teks(&r));
    }
}
