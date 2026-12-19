//! Bikin gambar facepalm dari foto.
//!
//! Renderer canvas belum tersedia di `Ctx`; handler saat ini mengembalikan `Reply::None`.

use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "facepalm",
    alias = [],
    category = "canvas",
    description = "Bikin gambar facepalm dari fotomu (DIBLOKIR: butuh canvas API + download media + sock)",
    usage = ".facepalm (reply/kirim foto)",
    example = ".facepalm",
    cooldown = 5,
    energi = 2,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn facepalm(_ctx: Ctx) -> Reply {
    Reply::None
}

#[cfg(test)]
mod tests {
    #[test]
    fn plugin_registers_with_expected_metadata() {
        let p = oktz_plugin_api::find("facepalm").unwrap();
        assert_eq!(p.meta.name, "facepalm");
        assert!(p.meta.alias.is_empty());
        assert_eq!(p.meta.category, "canvas");
        assert_eq!(p.meta.cooldown, 5);
        assert_eq!(p.meta.energi, 2);
        assert!(!p.meta.is_owner && !p.meta.is_group && !p.meta.is_private);
    }
}
