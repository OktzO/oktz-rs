//! Ganti gambar foto2.jpg.

use oktz_plugin_api::{Ctx, Reply, plugin};

/// Judul kartu.
const JUDUL: &str = "🖼️ *ɢᴀɴᴛɪ ꜰᴏᴛᴏ2.ᴊᴘɢ*";
/// Path aset.
const FILE: &str = "assets/image/foto2.jpeg";

#[plugin(
    name = "ganti-foto2.jpg",
    alias = ["gantifoto2", "setfoto2"],
    category = "owner",
    description = "Ganti gambar foto2.jpg",
    usage = ".ganti-foto2.jpg (reply/kirim gambar)",
    example = ".ganti-foto2.jpg",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn ganti_foto2(ctx: Ctx) -> Reply {
    if !crate::owner::aset::adalah_gambar(&ctx) {
        return Reply::text(crate::owner::aset::pakai(JUDUL, FILE));
    }

    let Some(buffer) = crate::owner::aset::unduh_media(&ctx) else {
        return Reply::text(ctx.tr("plugins.ganti-foto2.jpg.k07eb989318").to_string());
    };

    match crate::owner::aset::tulis_aset(&ctx, "foto2", "foto2.jpeg", &buffer) {
        Ok(new_url) => Reply::text(ctx.tr_fill(
            "plugins.ganti-foto2.jpg.k3055317a0b",
            &[("p0", &new_url.to_string())],
        )),
        Err(e) => Reply::text(ctx.tr_fill(
            "plugins.ganti-foto2.jpg.k51a6c881a4",
            &[("p0", &e.to_string())],
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::IncomingMedia;
    use oktz_plugin_api::berkas::{Berkas, BerkasPalsu};
    use oktz_plugin_api::find;
    use std::sync::Arc;

    const ME: &str = "628111@s.whatsapp.net";

    #[derive(Debug, Default)]
    struct StubFetch {
        ok: bool,
        bytes: Vec<u8>,
    }

    impl oktz_plugin_api::MediaFetch for StubFetch {
        fn download(
            &self,
            _: oktz_plugin_api::MediaOrigin,
        ) -> Result<Vec<u8>, oktz_plugin_api::MediaError> {
            if self.ok {
                Ok(self.bytes.clone())
            } else {
                Err(oktz_plugin_api::MediaError {
                    message: "gagal".into(),
                })
            }
        }
    }

    fn run(is_image: bool, download_ok: bool) -> (Reply, Arc<BerkasPalsu>) {
        let media = if is_image {
            Some(IncomingMedia {
                kind: oktz_plugin_api::IncomingKind::Image,
                mimetype: Some("image/jpeg".into()),
                file_name: None,
                caption: String::new(),
            })
        } else {
            None
        };
        let berkas = Arc::new(BerkasPalsu::baru());
        let ctx = Ctx {
            prefix: ".".into(),
            command: "ganti-foto2.jpg".into(),
            sender: ME.into(),
            chat: ME.into(),
            media,
            media_fetch: Arc::new(StubFetch {
                ok: download_ok,
                bytes: b"IMG".to_vec(),
            }),
            berkas: berkas.clone(),
            ..Ctx::default()
        };
        (ganti_foto2(ctx), berkas)
    }

    fn teks(r: &Reply) -> String {
        r.without_mutations()
            .text_body()
            .unwrap_or_default()
            .to_string()
    }

    #[test]
    fn terdaftar_dengan_meta_yang_diharapkan() {
        let p = find("ganti-foto2.jpg").unwrap();
        assert_eq!(p.meta.name, "ganti-foto2.jpg");
        assert_eq!(p.meta.alias, ["gantifoto2", "setfoto2"]);
        assert_eq!(p.meta.category, "owner");
        assert_eq!(p.meta.description, "Ganti gambar foto2.jpg");
        assert_eq!(p.meta.usage, ".ganti-foto2.jpg (reply/kirim gambar)");
        assert_eq!(p.meta.example, ".ganti-foto2.jpg");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 0);
        assert!(p.meta.is_owner);
        assert!(!p.meta.is_group && !p.meta.is_private);
    }

    #[test]
    fn alias_menunjuk_ke_plugin_ini() {
        for a in ["gantifoto2", "setfoto2"] {
            assert_eq!(
                find(a).map(|e| e.meta.name.as_str()),
                Some("ganti-foto2.jpg"),
                "{a}"
            );
        }
    }

    #[test]
    fn bukan_gambar_tampil_kartu_pakai() {
        let (r, _b) = run(false, true);
        assert_eq!(
            teks(&r),
            "🖼️ *ɢᴀɴᴛɪ ꜰᴏᴛᴏ2.ᴊᴘɢ*\n\n\
             > Kirim/reply gambar untuk mengganti\n\
             > File: assets/image/foto2.jpeg"
        );
    }

    #[test]
    fn gagal_unduh_memberi_pesan() {
        let (r, _b) = run(true, false);
        assert_eq!(teks(&r), "❌ Gagal mendownload gambar");
    }

    #[test]
    fn gambar_ditulis_ke_aset_dan_dilaporkan() {
        let (r, b) = run(true, true);
        assert_eq!(
            teks(&r),
            "✅ *ʙᴇʀʜᴀsɪʟ*\n\n\
             > Gambar foto2.jpeg telah diganti ke URL baru:\n\
             > ./assets/image/foto2.jpeg\n\
             > Config telah diupdate secara realtime!"
        );
        assert!(
            b.ada("assets/image/foto2.jpeg"),
            "berkas aset harus ditulis"
        );
    }
}
