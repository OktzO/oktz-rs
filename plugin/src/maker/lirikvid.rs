use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "lirikvid",
    alias = ["lyricvid", "vidlirik"],
    category = "maker",
    description = "Video lirik lagu penuh dengan visualizer spectrum",
    usage = ".lirikvid <artis - judul / link YouTube> [--1080] [--nolirik] [--offset=2]",
    example = ".lirikvid Nadin Amizah - Bertaut --1080",
    cooldown = 30,
    energi = 1,
    is_owner = false,
    is_premium = true,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn lirikvid(ctx: Ctx) -> Reply {
    super::vid::run_lirikvid(&ctx)
}
