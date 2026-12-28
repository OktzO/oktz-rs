use oktz_plugin_api::{Ctx, Reply, plugin};
use oktz_lyric::job::Template;

#[plugin(
    name = "lyricmp",
    alias = ["lyrmp"],
    category = "maker",
    description = "Video lirik tipografi 3D hitam-putih-marun",
    usage = ".lyricmp <judul/link YouTube> | <anime/game/custom> | <00:40-01:20>",
    example = ".lyricmp judul - artis | custom | 00:40 - 01:10",
    cooldown = 30,
    energi = 1,
    is_owner = false,
    is_premium = false,
    is_group = false,
    is_private = false,
    is_admin = true,
    is_bot_admin = false
)]
pub fn lyricmp(ctx: Ctx) -> Reply {
    super::shared::run_lyric_command(&ctx, Template::Mp)
}
