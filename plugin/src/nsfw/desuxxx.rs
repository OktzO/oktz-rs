use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "desuxxx",
    alias = ["desu", "doujinx"],
    category = "nsfw",
    description = "DoujinDesu.XXX — mode OKTZ API + fallback direct",
    usage = ".desu <query> | .desu latest | .desu detail <slug> | .desu chapter <id> | .desu read <id>",
    example = ".desu big shot",
    cooldown = 8,
    energi = 2,
    is_enabled = true,
    is_owner = false,
    is_premium = true,
    is_group = false,
    is_private = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn desuxxx(ctx: Ctx) -> Reply {
    super::doujindesu::jalankan(ctx)
}
