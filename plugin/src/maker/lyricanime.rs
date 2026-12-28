use oktz_lyric::job::Template;
use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "lyricanime",
    alias = ["lyanime"],
    category = "maker",
    description = "Render video lirik anime (audio + gambar + subtitle)",
    usage = ".lyricanime <judul/link YouTube> | <anime/game> | <00:40-01:20>",
    example = ".lyricanime judul - artis | tamako market | 00:40 - 01:20",
    cooldown = 30,
    energi = 1,
    is_owner = false,
    is_premium = false,
    is_group = false,
    is_private = false,
    is_admin = true,
    is_bot_admin = false
)]
pub fn lyricanime(ctx: Ctx) -> Reply {
    super::shared::run_lyric_command(&ctx, Template::Anime)
}
