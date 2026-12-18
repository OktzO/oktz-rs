use crate::common::{CONFIG_PREFIX, registry_command_lines};
use oktz_plugin_api::{Ctx, Reply, plugin};

/// Badan pesan `benefitowner` — dipisah dari handler supaya cabang daftar
/// kosong / terisi bisa diuji tanpa mengubah registry.
pub(crate) fn owner_message_lang(lang: &str, command_list: &[String]) -> String {
    let total_commands = command_list.len();
    let tr = |key: &str| oktz_core::i18n::text(lang, key);

    let mut message = String::new();
    message.push_str(&tr("plugins.benefitowner.header"));
    message.push_str(&tr("plugins.benefitowner.intro"));
    message.push_str(&tr("plugins.benefitowner.priv_header"));
    for key in [
        "plugins.benefitowner.priv_all",
        "plugins.benefitowner.priv_limit",
        "plugins.benefitowner.priv_cooldown",
        "plugins.benefitowner.priv_control",
        "plugins.benefitowner.priv_manage",
        "plugins.benefitowner.priv_panel",
    ] {
        message.push_str(&tr(key));
    }
    message.push_str(&tr("plugins.benefitowner.box_end"));
    message.push_str(&tr("plugins.benefitowner.how_header"));
    message.push_str(&tr("plugins.benefitowner.how_added"));
    message.push_str(&oktz_core::i18n::fill(
        &tr("plugins.benefitowner.how_cmd"),
        &[("prefix", CONFIG_PREFIX)],
    ));
    message.push_str(&tr("plugins.benefitowner.how_config"));
    message.push_str(&tr("plugins.benefitowner.box_end"));
    message.push_str(&tr("plugins.benefitowner.list_header"));
    message.push_str(&format!(
        "{}",
        oktz_core::i18n::fill(
            &tr("plugins.benefitowner.total"),
            &[("total", &total_commands.to_string())],
        )
    ));
    message.push_str(&tr("plugins.benefitowner.list_sep"));
    let listed: Vec<String> = command_list.iter().map(|c| format!("┃ {c}")).collect();
    message.push_str(&listed.join("\n"));
    message.push_str(&tr("plugins.benefitowner.list_end"));
    message.push_str(&tr("plugins.benefitowner.footer"));
    message
}

#[cfg(test)]
pub(crate) fn owner_message(command_list: &[String]) -> String {
    owner_message_lang(oktz_core::i18n::DEFAULT_LANG, command_list)
}

#[plugin(
    name = "benefitowner",
    alias = ["ownerbenefits", "ownerfitur"],
    category = "main",
    description = "Lihat penjelasan dan daftar fitur khusus Owner",
    usage = ".benefitowner",
    example = "",
    cooldown = 3,
    energi = 0,
    is_private = false
)]
pub fn benefitowner(ctx: Ctx) -> Reply {
    Reply::text(owner_message_lang(
        &ctx.lang(),
        &registry_command_lines(|m| m.is_owner && m.is_enabled),
    ))
}
