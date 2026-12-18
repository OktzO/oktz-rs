//! Menghapus semua sampah di folder `temp`.

use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "sampah",
    alias = ["clearsampah", "cleartemp", "deltemp"],
    category = "owner",
    description = "Menghapus semua sampah di temp",
    usage = ".sampah",
    example = ".sampah",
    cooldown = 60,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = true
)]
pub fn sampah(ctx: Ctx) -> Reply {
    let berkas = ctx.berkas();

    if !berkas.ada("temp") {
        return Reply::text(ctx.tr("plugins.sampah.k7a74e63390").to_string());
    }

    let files = match berkas.daftar("temp") {
        Ok(list) => list,
        Err(_) => return Reply::text(ctx.tr("plugins.sampah.k64c5420d28").to_string()),
    };

    if files.is_empty() {
        return Reply::text(ctx.tr("plugins.sampah.k3b2538da37").to_string());
    }

    let mut deleted = 0usize;
    for nama in &files {
        let path = ctx.tr_fill("plugins.sampah.k4e7b74d8d3", &[("p0", &nama.to_string())]);
        if berkas.hapus(&path).is_ok() {
            deleted += 1;
        }
    }

    Reply::text(ctx.tr_fill(
        "plugins.sampah.k5ec3cebfe2",
        &[("p0", &format!("{}", deleted))],
    ))
    .with_reaction("✅")
}

#[cfg(test)]
mod tests {
    use super::*;
    use oktz_plugin_api::berkas::{Berkas, BerkasPalsu};

    fn ctx_sampah(berkas: std::sync::Arc<dyn oktz_plugin_api::berkas::Berkas>) -> Ctx {
        Ctx {
            text: String::new(),
            args: Vec::new(),
            sender: "628111@s.whatsapp.net".into(),
            chat: "628111@s.whatsapp.net".into(),
            prefix: ".".into(),
            command: "sampah".into(),
            is_owner: true,
            berkas,
            ..Ctx::default()
        }
    }

    #[test]
    fn folder_temp_tidak_ada_mengembalikan_pesan() {
        let b = BerkasPalsu::baru();
        let r = sampah(ctx_sampah(std::sync::Arc::new(b)));
        assert_eq!(r.text_body().unwrap(), "❌ Folder temp tidak ditemukan!");
    }

    #[test]
    fn folder_temp_kosong_mengembalikan_pesan() {
        let b = BerkasPalsu::baru();
        // BerkasPalsu tidak punya folder nyata; entri "temp" dipakai sebagai
        // penanda keberadaannya (`ada("temp")`).
        b.tulis_teks("temp", "").unwrap();
        let r = sampah(ctx_sampah(std::sync::Arc::new(b)));
        assert_eq!(r.text_body().unwrap(), "📁 Folder temp sudah kosong!");
    }

    #[test]
    fn menghapus_file_dalam_temp() {
        let b = std::sync::Arc::new(BerkasPalsu::baru());
        b.tulis_teks("temp", "").unwrap();
        b.tulis_teks("temp/a.txt", "isi a").unwrap();
        b.tulis_teks("temp/b.txt", "isi b").unwrap();
        let r = sampah(ctx_sampah(b.clone()));
        let text = r.text_body().unwrap();
        assert!(text.contains("dihapus: *2*"));
        assert!(!b.ada("temp/a.txt"));
        assert!(!b.ada("temp/b.txt"));
    }
}
