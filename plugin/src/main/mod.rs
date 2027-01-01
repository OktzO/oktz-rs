pub mod allmenu;
pub mod bataljadibot;
pub mod benefitowner;
pub mod benefitpremium;
pub mod carifitur;
pub mod gacha;
pub mod infojadibot;
pub mod jadibot;
pub mod menu;
pub mod menucat;
pub mod owner;
pub mod rules;
pub mod tqto;

// Ditambahkan.

// Ditambahkan.
pub mod leaderboard;
pub mod ping;
pub mod stopjadibot;

// Ditambahkan.
pub mod donasi;

// Ditambahkan.
pub mod ping2;
pub mod stats;
pub mod totalfitur;

// Ditambahkan.
pub mod sc;

/// Video menu dari folder aset panel, supaya gampang diganti tanpa rebuild.
/// Tidak fallback ke `mp4.mp4` lama: file hilang harus kelihatan, bukan
/// diam-diam menampilkan video lama.
pub(crate) fn aset_video_menu(ctx: &oktz_plugin_api::Ctx) -> Option<&str> {
    let aset = ctx.config().assets.get("allmenu")?;
    ctx.berkas().ada(aset).then_some(aset)
}
