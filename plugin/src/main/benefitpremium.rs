use crate::common::{CONFIG_PREFIX, registry_command_lines};
use oktz_plugin_api::{Ctx, Reply, plugin};

// `config.limits` tidak ada, jadi `|| 25` dan `|| 100`
// selalu dipakai — angka di bawah bukan tebakan, itu hasil runtime versi awal.
pub(crate) const LIMIT_DEFAULT: u32 = 25;

pub(crate) const LIMIT_PREMIUM: u32 = 100;

// `Keterbatasan:` `config.owner.number` di-hardcode.
pub(crate) const OWNER_NUMBERS: [&str; 1] = ["6285608953677"];

/// Badan pesan `benefitpremium` — cabang `total > 0`vs`total == 0` di sini,
/// bukan di handler, supaya kedua-duanya bisa diuji.
pub(crate) fn premium_message_lang(lang: &str, command_list: &[String]) -> String {
    let total_commands = command_list.len();
    let tr = |key: &str| oktz_core::i18n::text(lang, key);

    let mut message = String::new();
    message.push_str(&tr("plugins.benefitpremium.header"));
    message.push_str(&tr("plugins.benefitpremium.intro"));
    message.push_str(&tr("plugins.benefitpremium.priv_header"));
    message.push_str(&format!(
        "{}",
        oktz_core::i18n::fill(
            &tr("plugins.benefitpremium.limit"),
            &[
                ("premium", &LIMIT_PREMIUM.to_string()),
                ("default", &LIMIT_DEFAULT.to_string()),
            ],
        )
    ));
    for key in [
        "plugins.benefitpremium.cooldown",
        "plugins.benefitpremium.exclusive",
        "plugins.benefitpremium.priority",
        "plugins.benefitpremium.watermark",
        "plugins.benefitpremium.support",
    ] {
        message.push_str(&tr(key));
    }
    message.push_str(&tr("plugins.benefitpremium.box_end"));
    message.push_str(&tr("plugins.benefitpremium.how_header"));
    message.push_str(&tr("plugins.benefitpremium.how_intro"));
    message.push_str(&tr("plugins.benefitpremium.how_owner"));
    message.push_str(&oktz_core::i18n::fill(
        &tr("plugins.benefitpremium.how_cmd"),
        &[("prefix", CONFIG_PREFIX)],
    ));
    message.push_str(&tr("plugins.benefitpremium.how_example"));
    message.push_str(&tr("plugins.benefitpremium.box_end"));
    message.push_str(&tr("plugins.benefitpremium.list_header"));
    message.push_str(&format!(
        "{}",
        oktz_core::i18n::fill(
            &tr("plugins.benefitpremium.total"),
            &[("total", &total_commands.to_string())],
        )
    ));
    message.push_str(&tr("plugins.benefitpremium.list_sep"));
    if total_commands > 0 {
        let listed: Vec<String> = command_list.iter().map(|c| format!("┃ {c}")).collect();
        message.push_str(&listed.join("\n"));
    } else {
        message.push_str(&tr("plugins.benefitpremium.no_commands"));
    }
    message.push_str(&tr("plugins.benefitpremium.list_end"));
    let wa_links: Vec<String> = OWNER_NUMBERS
        .iter()
        .map(|n| format!("- wa.me/{n}"))
        .collect();
    message.push_str(&oktz_core::i18n::fill(
        &tr("plugins.benefitpremium.upgrade"),
        &[("links", &wa_links.join("\n"))],
    ));
    message
}

#[cfg(test)]
pub(crate) fn premium_message(command_list: &[String]) -> String {
    premium_message_lang(oktz_core::i18n::DEFAULT_LANG, command_list)
}

#[plugin(
    name = "benefitpremium",
    alias = ["premiumbenefits", "premiumfitur", "benefitprem"],
    category = "main",
    description = "Lihat penjelasan dan daftar fitur khusus Premium",
    usage = ".benefitpremium",
    example = "",
    cooldown = 3,
    energi = 0,
    is_private = false
)]
pub fn benefitpremium(ctx: Ctx) -> Reply {
    Reply::text(premium_message_lang(
        &ctx.lang(),
        &registry_command_lines(|m| m.is_premium && m.is_enabled),
    ))
}
