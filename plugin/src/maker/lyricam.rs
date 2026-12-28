use oktz_plugin_api::{Ctx, Reply, plugin};
use oktz_lyric::job::Template;

#[plugin(
    name = "lyricam",
    alias = ["lyram"],
    category = "maker",
    description = "Video lirik gaya editan putih-biru",
    usage = ".lyricam <judul/link YouTube> | <anime/game/custom> | <00:40-01:20>",
    example = ".lyricam judul - artis | custom | 00:40 - 01:10",
    cooldown = 30,
    energi = 1,
    is_owner = false,
    is_premium = false,
    is_group = false,
    is_private = false,
    is_admin = true,
    is_bot_admin = false
)]
pub fn lyricam(ctx: Ctx) -> Reply {
    super::shared::run_lyric_command(&ctx, Template::Am)
}
