use oktz_lyric::job::Template;
use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "lyrictk",
    alias = ["lytk"],
    category = "maker",
    description = "Video lirik kinetic typography satu kata per layar",
    usage = ".lyrictk <judul/link YouTube> | <00:05-01:05>",
    example = ".lyrictk judul - artis | 00:05-01:05",
    cooldown = 30,
    energi = 1,
    is_owner = false,
    is_premium = true,
    is_group = false,
    is_private = false,
    is_admin = true,
    is_bot_admin = false
)]
pub fn lyrictk(ctx: Ctx) -> Reply {
    super::shared::run_lyric_command(&ctx, Template::Tk)
}
