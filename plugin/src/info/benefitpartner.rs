use oktz_plugin_api::{Ctx, Reply, plugin};

// `Keterbatasan:` `config.bot.name` / `config.owner.name` di-hardcode
// karena `Ctx` tidak membawa config. Ganti dengan config runtime
// kalau router someday menyediakannya.
pub(crate) const BOT_NAME: &str = "Oktz Bot";

pub(crate) const OWNER_NAME: &str = "Oktz";

#[plugin(
    name = "benefitpartner",
    alias = ["partnerbenefits", "keuntunganpartner"],
    category = "info",
    description = "Lihat keuntungan menjadi partner bot",
    usage = ".benefitpartner",
    example = ".benefitpartner",
    cooldown = 5,
    energi = 0,
    is_private = false
)]
pub fn benefitpartner(ctx: Ctx) -> Reply {
    let prefix = ctx.prefix.as_str();

    let mut txt = ctx.tr("plugins.benefitpartner.kf923c49e7e").to_string();
    txt.push_str(&format!("Keuntungan menjadi partner {BOT_NAME}:\n\n"));

    txt.push_str(&*ctx.tr("plugins.benefitpartner.k1f18e7e1a8"));
    txt.push_str(&*ctx.tr("plugins.benefitpartner.k2ae7076bd4"));
    txt.push_str(&*ctx.tr("plugins.benefitpartner.k9d6641b0b7"));
    txt.push_str(&*ctx.tr("plugins.benefitpartner.k495c83b599"));
    txt.push_str("└ Prioritas support\n\n");

    txt.push_str(&*ctx.tr("plugins.benefitpartner.k36d5a0f673"));
    txt.push_str(&*ctx.tr("plugins.benefitpartner.kb81faf3e3a"));
    txt.push_str("├ Akses panel management\n");
    txt.push_str(&*ctx.tr("plugins.benefitpartner.kd9ad36fd53"));

    txt.push_str(&*ctx.tr("plugins.benefitpartner.kdc36d55d6c"));
    txt.push_str(&*ctx.tr("plugins.benefitpartner.k016ba11289"));
    txt.push_str(&*ctx.tr("plugins.benefitpartner.k78dcc86194"));
    txt.push_str(&*ctx.tr("plugins.benefitpartner.k763646ef92"));
    txt.push_str("└ Akses early feature\n\n");

    txt.push_str(&*ctx.tr("plugins.benefitpartner.k5d80ac4883"));
    txt.push_str(&ctx.tr_fill("plugins.benefitpartner.k6d2e734983", &[("p0", &format!("{}", OWNER_NAME))]));
    txt.push_str(&*ctx.tr("plugins.benefitpartner.k955869f399"));
    txt.push_str(&ctx.tr_fill("plugins.benefitpartner.kfc9d9635b0", &[("p0", &format!("{}", prefix))]));

    txt.push_str(&*ctx.tr("plugins.benefitpartner.k24897baf07"));
    txt.push_str(&ctx.tr_fill("plugins.benefitpartner.k2edd57f682", &[("p0", &format!("{}", prefix))]));
    txt.push_str(&ctx.tr_fill("plugins.benefitpartner.ka318246467", &[("p0", &format!("{}", prefix))]));
    txt.push_str(&ctx.tr_fill("plugins.benefitpartner.k636915fec6", &[("p0", &format!("{}", prefix))]));
    txt.push_str(&ctx.tr_fill("plugins.benefitpartner.k9026a85a98", &[("p0", &format!("{}", prefix))]));

    txt.push_str(&*ctx.tr("plugins.benefitpartner.k41bb9bf731"));

    Reply::text(txt)
}
