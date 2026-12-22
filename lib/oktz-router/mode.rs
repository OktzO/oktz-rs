//! Global access mode checks and per-group feature-mode gating.
//!
//! Keep these two mechanisms separate:
//! - `check_mode`: global access policy (`public`/`self`, AFK, group filters).
//! - `group_feature_mode`: per-group plugin category filtering (`all`, `md`,
//!   `cpanel`, ...).

use oktz_plugin_api::PluginMeta;

use crate::permission::{Caller, GroupState};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BotMode {
    #[default]
    Public,
    SelfOnly,
    /// Unrecognized mode values fail open for backward compatibility.
    Unknown,
}

impl BotMode {
    pub fn parse(s: &str) -> Self {
        match s {
            "public" => Self::Public,
            "self" => Self::SelfOnly,
            _ => Self::Unknown,
        }
    }
}

/// Global settings read by [`check_mode`].
#[derive(Debug, Clone, Default)]
pub struct ModeSettings {
    pub mode: String,
    pub afk_active: bool,
    pub only_gc: bool,
    pub only_pc: bool,
    /// When set, only this group chat is allowed (owners bypass).
    pub only_this_group: Option<String>,
    /// Reason included in the AFK denial reply.
    pub afk_reason: String,
    /// AFK start time in epoch milliseconds.
    pub afk_since_ms: i64,
    /// Display name and link for the allowed group, included in its denial
    /// reply.
    pub only_this_group_name: String,
    pub only_this_group_link: String,
    pub self_groups: Vec<String>,
    pub public_groups: Vec<String>,
    pub self_admin: bool,
    pub public_admin: bool,
    pub only_admin: bool,
}

/// Per-group overrides that take precedence over global mode settings.
#[derive(Debug, Clone, Copy, Default)]
pub struct GroupOverrides {
    pub self_admin: Option<bool>,
    pub public_admin: Option<bool>,
    pub only_admin: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DenyMode {
    Silent,
    /// Blocked while AFK; carries the configured reason and elapsed time for
    /// the denial reply.
    Afk {
        reason: String,
        elapsed_ms: i64,
    },
    /// Blocked outside the configured primary group; carries its name/link.
    OnlyThisGroup {
        name: String,
        link: String,
    },
    SelfGroup,
}

/// Default-language AFK duration formatter.
pub fn format_afk_duration(ms: i64) -> String {
    format_afk_duration_lang(oktz_core::i18n::DEFAULT_LANG, ms)
}

pub fn format_afk_duration_lang(lang: &str, ms: i64) -> String {
    use oktz_core::i18n::keys::router as k;
    let unit = |one: &'static str, many: &'static str, n: i64| {
        oktz_core::i18n::text(lang, if n == 1 { one } else { many })
    };
    let seconds = ms / 1000;
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    if days > 0 {
        return format!(
            "{} {} {} {}",
            days,
            unit(k::UNIT_DAY, k::UNIT_DAYS, days),
            hours % 24,
            unit(k::UNIT_HOUR, k::UNIT_HOURS, hours % 24)
        );
    }
    if hours > 0 {
        return format!(
            "{} {} {} {}",
            hours,
            unit(k::UNIT_HOUR, k::UNIT_HOURS, hours),
            minutes % 60,
            unit(k::UNIT_MINUTE, k::UNIT_MINUTES, minutes % 60)
        );
    }
    if minutes > 0 {
        return format!(
            "{minutes} {}",
            unit(k::UNIT_MINUTE, k::UNIT_MINUTES, minutes)
        );
    }
    format!(
        "{seconds} {}",
        unit(k::UNIT_SECOND, k::UNIT_SECONDS, seconds)
    )
}

/// Check global access policy in rule order.
pub fn check_mode(
    caller: &Caller,
    settings: &ModeSettings,
    group_overrides: Option<GroupOverrides>,
    now_ms: i64,
) -> Result<(), DenyMode> {
    let mode = BotMode::parse(if settings.mode.is_empty() {
        "public"
    } else {
        &settings.mode
    });

    // Explicit per-group overrides win, including `false`.
    let resolve = |global: bool, group: Option<bool>| group.unwrap_or(global);
    let (self_admin, public_admin, only_admin) = match group_overrides {
        Some(g) => (
            resolve(settings.self_admin, g.self_admin),
            resolve(settings.public_admin, g.public_admin),
            resolve(settings.only_admin, g.only_admin),
        ),
        None => (
            settings.self_admin,
            settings.public_admin,
            settings.only_admin,
        ),
    };

    // Echo bot sendiri boleh pakai command di mode self (lihat SELF_TEXT
    // "Bot sendiri (fromMe)"), tapi tidak menggantikan owner untuk membuka
    // mode di mode lain.
    let elevated = crate::permission::elevated(caller);
    let self_echo = caller.from_me && matches!(mode, BotMode::SelfOnly);

    // 1. AFK — hanya owner lolos.
    if settings.afk_active && !elevated {
        let reason = if settings.afk_reason.is_empty() {
            "AFK".to_string()
        } else {
            settings.afk_reason.clone()
        };
        return Err(DenyMode::Afk {
            reason,
            elapsed_ms: now_ms.saturating_sub(settings.afk_since_ms),
        });
    }

    // 2/3. onlyGc / onlyPc.
    if settings.only_gc && !caller.is_group && !elevated {
        return Err(DenyMode::Silent);
    }
    if settings.only_pc && caller.is_group && !elevated {
        return Err(DenyMode::Silent);
    }

    // 4. onlyThisGroup.
    if let Some(only) = &settings.only_this_group
        && caller.is_group
        && !elevated
        && &caller.chat != only
    {
        return Err(DenyMode::OnlyThisGroup {
            name: settings.only_this_group_name.clone(),
            link: settings.only_this_group_link.clone(),
        });
    }

    // 5. selfGroups: owner lolos, selain itu tolok diam.
    if caller.is_group && settings.self_groups.contains(&caller.chat) && !elevated {
        return Err(DenyMode::SelfGroup);
    }

    // 6. publicGroups: short-circuit sebelum cek mode.
    if caller.is_group && settings.public_groups.contains(&caller.chat) {
        return Ok(());
    }

    match mode {
        // 7. mode self: hanya owner.
        BotMode::SelfOnly => {
            if elevated || self_echo {
                Ok(())
            } else {
                Err(DenyMode::Silent)
            }
        }
        // 8/9/10. mode public + variant admin.
        BotMode::Public => {
            if only_admin {
                if elevated || !caller.is_group || caller.is_admin {
                    Ok(())
                } else {
                    Err(DenyMode::Silent)
                }
            } else if self_admin {
                if elevated || (caller.is_group && caller.is_admin) {
                    Ok(())
                } else {
                    Err(DenyMode::Silent)
                }
            } else if public_admin {
                if elevated || !caller.is_group || caller.is_admin {
                    Ok(())
                } else {
                    Err(DenyMode::Silent)
                }
            } else {
                Ok(())
            }
        }
        // Unknown modes fail open.
        BotMode::Unknown => Ok(()),
    }
}

// ---------- Per-group feature-mode gate ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBotMode {
    All,
    Md,
    Cpanel,
    Pushkontak,
    Store,
    Otp,
}

impl GroupBotMode {
    pub fn parse(s: &str) -> Self {
        match s {
            "md" => Self::Md,
            "cpanel" => Self::Cpanel,
            "pushkontak" => Self::Pushkontak,
            "store" => Self::Store,
            "otp" => Self::Otp,
            // Unknown values fall back to permissive `All`.
            _ => Self::All,
        }
    }

    fn display_name(&self) -> &'static str {
        match self {
            Self::All => "All Features",
            Self::Md => "Multi Device",
            Self::Cpanel => "CPanel",
            Self::Pushkontak => "Push Kontak",
            Self::Store => "Store",
            Self::Otp => "OTP",
        }
    }

    /// Categories excluded by this mode (only `md` uses a deny-list).
    fn excluded(&self) -> Option<&'static [&'static str]> {
        match self {
            Self::Md => Some(&["pushkontak", "store", "panel", "otp"]),
            _ => None,
        }
    }

    /// Categories allowed by this mode; `All` and `Md` use no allow-list.
    fn allowed(&self) -> Option<Vec<&'static str>> {
        let base = ["main", "group", "sticker", "owner"];
        match self {
            Self::All | Self::Md => None,
            Self::Cpanel => Some(base.iter().copied().chain(["tools", "panel"]).collect()),
            Self::Pushkontak => Some(base.iter().copied().chain(["pushkontak"]).collect()),
            Self::Store => Some(base.iter().copied().chain(["store"]).collect()),
            Self::Otp => Some(base.iter().copied().chain(["otp"]).collect()),
        }
    }
}

/// Suggested mode for a category in denial messages.
fn suggested_mode(category: &str) -> &'static str {
    match category {
        "download" | "search" | "ai" | "fun" | "game" | "media" | "utility" | "tools"
        | "ephoto" | "religi" | "info" | "jpm" => "md",
        "panel" => "cpanel",
        "pushkontak" => "pushkontak",
        "store" => "store",
        "otp" => "otp",
        _ => "all",
    }
}

/// Penanda command diblokir mode fitur grup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupFeatureDenied;

/// Gate fitur per-grup. `Err(GroupFeatureDenied)` = command diblokir mode ini.
pub fn group_feature_mode(
    caller: &Caller,
    meta: &PluginMeta,
    group: Option<GroupState>,
    bot_mode: &str,
    is_jadibot: bool,
) -> Result<(), GroupFeatureDenied> {
    // Jadibot sessions always use permissive `All` mode.
    let mode = if is_jadibot {
        GroupBotMode::All
    } else {
        GroupBotMode::parse(bot_mode)
    };

    // Game/RPG toggles are handled by permission; this gate only filters
    // plugin categories. Admin and owner callers never reach this gate.
    let _ = group;

    let category = meta.category.to_lowercase();

    // Command yang selalu lolos: `botmode`, `menu`, `menucat`.
    if matches!(caller.command.as_str(), "botmode" | "menu" | "menucat") {
        return Ok(());
    }

    let blocked = match mode.allowed() {
        Some(allowed) => !allowed.iter().any(|c| *c == category),
        None => mode
            .excluded()
            .is_some_and(|ex| ex.contains(&category.as_str())),
    };

    if blocked {
        Err(GroupFeatureDenied)
    } else {
        Ok(())
    }
}

/// Denial message for the feature-mode gate (default language).
pub fn group_mode_denied_message(
    mode: &GroupBotMode,
    category: &str,
    prefix: &str,
    command: &str,
) -> String {
    group_mode_denied_message_lang(
        oktz_core::i18n::DEFAULT_LANG,
        mode,
        category,
        prefix,
        command,
    )
}

pub fn group_mode_denied_message_lang(
    lang: &str,
    mode: &GroupBotMode,
    category: &str,
    prefix: &str,
    command: &str,
) -> String {
    let suggested = suggested_mode(category);
    let suggested_name = GroupBotMode::parse(suggested).display_name();
    oktz_core::i18n::fill(
        &oktz_core::i18n::text(lang, oktz_core::i18n::keys::router::GROUP_MODE_DENIED),
        &[
            ("mode", mode.display_name()),
            ("prefix", prefix),
            ("command", command),
            ("suggested_name", suggested_name),
            ("suggested", suggested),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caller() -> Caller {
        Caller {
            sender: "628123@s.whatsapp.net".into(),
            chat: "628123@s.whatsapp.net".into(),
            ..Default::default()
        }
    }

    fn group_caller() -> Caller {
        Caller {
            sender: "628123@s.whatsapp.net".into(),
            chat: "120363@g.us".into(),
            is_group: true,
            ..Default::default()
        }
    }

    #[test]
    fn public_mode_allows_everyone() {
        let s = ModeSettings {
            mode: "public".into(),
            ..Default::default()
        };
        assert_eq!(check_mode(&caller(), &s, None, 0), Ok(()));
    }

    #[test]
    fn afk_blocks_non_owner() {
        let s = ModeSettings {
            mode: "public".into(),
            afk_active: true,
            ..Default::default()
        };
        assert_eq!(
            check_mode(&caller(), &s, None, 0),
            Err(DenyMode::Afk {
                reason: "AFK".into(),
                elapsed_ms: 0
            })
        );
    }

    #[test]
    fn afk_allows_owner() {
        let s = ModeSettings {
            mode: "public".into(),
            afk_active: true,
            ..Default::default()
        };
        let mut c = caller();
        c.is_owner = true;
        assert_eq!(check_mode(&c, &s, None, 0), Ok(()));
    }

    #[test]
    fn only_gc_blocks_private() {
        let s = ModeSettings {
            mode: "public".into(),
            only_gc: true,
            ..Default::default()
        };
        assert_eq!(check_mode(&caller(), &s, None, 0), Err(DenyMode::Silent));
        assert_eq!(check_mode(&group_caller(), &s, None, 0), Ok(()));
    }

    #[test]
    fn only_pc_blocks_group() {
        let s = ModeSettings {
            mode: "public".into(),
            only_pc: true,
            ..Default::default()
        };
        assert_eq!(
            check_mode(&group_caller(), &s, None, 0),
            Err(DenyMode::Silent)
        );
        assert_eq!(check_mode(&caller(), &s, None, 0), Ok(()));
    }

    #[test]
    fn public_group_short_circuits_before_mode() {
        // Grup public harus lolos walau mode=self.
        let s = ModeSettings {
            mode: "self".into(),
            public_groups: vec!["120363@g.us".into()],
            ..Default::default()
        };
        assert_eq!(check_mode(&group_caller(), &s, None, 0), Ok(()));
    }

    #[test]
    fn self_mode_blocks_non_owner() {
        let s = ModeSettings {
            mode: "self".into(),
            ..Default::default()
        };
        assert_eq!(check_mode(&caller(), &s, None, 0), Err(DenyMode::Silent));
    }

    #[test]
    fn self_mode_allows_jadibot_controller() {
        let s = ModeSettings {
            mode: "self".into(),
            ..Default::default()
        };
        let mut c = caller();
        c.is_bot_controller = true;
        assert_eq!(check_mode(&c, &s, None, 0), Ok(()));
    }

    #[test]
    fn self_mode_allows_bot_echo() {
        let s = ModeSettings {
            mode: "self".into(),
            ..Default::default()
        };
        let mut c = caller();
        c.from_me = true;
        assert_eq!(check_mode(&c, &s, None, 0), Ok(()));
    }

    #[test]
    fn self_echo_tidak_bypass_gate_lain() {
        let mut c = caller();
        c.from_me = true;
        let afk = ModeSettings {
            mode: "self".into(),
            afk_active: true,
            ..Default::default()
        };
        assert!(matches!(
            check_mode(&c, &afk, None, 0),
            Err(DenyMode::Afk { .. })
        ));
        let only_gc = ModeSettings {
            mode: "self".into(),
            only_gc: true,
            ..Default::default()
        };
        assert_eq!(check_mode(&c, &only_gc, None, 0), Err(DenyMode::Silent));
    }

    #[test]
    fn only_admin_blocks_group_non_admin() {
        let s = ModeSettings {
            mode: "public".into(),
            only_admin: true,
            ..Default::default()
        };
        assert_eq!(
            check_mode(&group_caller(), &s, None, 0),
            Err(DenyMode::Silent)
        );
        // Private tetap lolos walau onlyAdmin.
        assert_eq!(check_mode(&caller(), &s, None, 0), Ok(()));
    }

    #[test]
    fn self_admin_blocks_private() {
        let s = ModeSettings {
            mode: "public".into(),
            self_admin: true,
            ..Default::default()
        };
        // selfAdmin: private DITOLAK (berbeda dari publicAdmin).
        assert_eq!(check_mode(&caller(), &s, None, 0), Err(DenyMode::Silent));
    }

    #[test]
    fn group_override_false_beats_global_true() {
        // An explicit `false` group override wins over global `true`.
        let s = ModeSettings {
            mode: "public".into(),
            only_admin: true,
            ..Default::default()
        };
        let g = GroupOverrides {
            only_admin: Some(false),
            ..Default::default()
        };
        // Override false -> only_admin efektif false -> grup non-admin lolos.
        assert_eq!(check_mode(&group_caller(), &s, Some(g), 0), Ok(()));
    }

    #[test]
    fn unknown_mode_fails_open() {
        let s = ModeSettings {
            mode: "entah".into(),
            ..Default::default()
        };
        assert_eq!(check_mode(&caller(), &s, None, 0), Ok(()));
    }

    #[test]
    fn self_group_blocks_non_owner_silently() {
        let s = ModeSettings {
            mode: "public".into(),
            self_groups: vec!["120363@g.us".into()],
            ..Default::default()
        };
        assert_eq!(
            check_mode(&group_caller(), &s, None, 0),
            Err(DenyMode::SelfGroup)
        );
    }

    // ---------- group feature mode ----------

    fn meta_cat(cat: &str) -> PluginMeta {
        PluginMeta {
            category: cat.into(),
            ..Default::default()
        }
    }

    #[test]
    fn md_mode_excludes_pushkontak_and_store() {
        let m = meta_cat("store");
        let mut c = group_caller();
        c.command = "store".into();
        assert_eq!(
            group_feature_mode(&c, &m, None, "md", false),
            Err(GroupFeatureDenied),
            "category store di-exclude di mode md"
        );
    }

    #[test]
    fn md_mode_allows_main() {
        let m = meta_cat("main");
        let mut c = group_caller();
        c.command = "ping".into();
        assert_eq!(group_feature_mode(&c, &m, None, "md", false), Ok(()));
    }

    #[test]
    fn cpanel_allows_base_plus_panel() {
        let panel = meta_cat("panel");
        let tools = meta_cat("tools");
        let main = meta_cat("main");
        let mut c = group_caller();
        c.command = "x".into();
        assert_eq!(
            group_feature_mode(&c, &panel, None, "cpanel", false),
            Ok(())
        );
        assert_eq!(
            group_feature_mode(&c, &tools, None, "cpanel", false),
            Ok(())
        );
        assert_eq!(group_feature_mode(&c, &main, None, "cpanel", false), Ok(()));
    }

    #[test]
    fn menu_bypasses_mode_entirely() {
        let m = meta_cat("store");
        let mut c = group_caller();
        c.command = "menu".into();
        //(menu di mode md, store di-exclude, tapi menu exempt)
        assert_eq!(group_feature_mode(&c, &m, None, "md", false), Ok(()));
    }

    #[test]
    fn jadibot_forces_all_mode() {
        let m = meta_cat("store");
        let mut c = group_caller();
        c.command = "store".into();
        // Tanpa jadibot, md mode memblokir store. Dengan jadibot, lolos.
        assert_eq!(
            group_feature_mode(&c, &m, None, "md", false),
            Err(GroupFeatureDenied)
        );
        assert_eq!(group_feature_mode(&c, &m, None, "md", true), Ok(()));
    }

    #[test]
    fn unknown_bot_mode_is_permissive() {
        let m = meta_cat("store");
        let mut c = group_caller();
        c.command = "store".into();
        assert_eq!(group_feature_mode(&c, &m, None, "entah", false), Ok(()));
    }

    #[test]
    fn group_mode_denied_message_en_is_english() {
        let msg = group_mode_denied_message_lang("en", &GroupBotMode::Md, "store", ".", "store");
        assert!(msg.contains("COMMAND UNAVAILABLE"), "{msg}");
        assert!(msg.contains("Contact a group admin"), "{msg}");
    }

    #[test]
    fn format_afk_duration_en() {
        assert_eq!(format_afk_duration_lang("en", 93_600_000), "1 day 2 hours");
        assert_eq!(
            format_afk_duration_lang("en", 11_040_000),
            "3 hours 4 minutes"
        );
        assert_eq!(format_afk_duration_lang("en", 300_000), "5 minutes");
        assert_eq!(format_afk_duration_lang("en", 6_000), "6 seconds");
    }

    #[test]
    fn denied_message_reports_current_and_suggested_modes() {
        // Kategori `store` di-block di mode md, dan categoryModeMap["store"]
        // = "store" — sarannya mode store, BUKAN md.
        let msg = group_mode_denied_message(&GroupBotMode::Md, "store", ".", "store");
        assert!(
            msg.contains("Multi Device"),
            "mode saat ini harus disebut: {msg}"
        );
        assert!(
            msg.contains(".botmode store"),
            "saran harus mengikuti categoryModeMap: {msg}"
        );

        // Kategori yang tidak punya entri di map -> saran "all".
        let ai = group_mode_denied_message(&GroupBotMode::Cpanel, "ai", ".", "ai");
        assert!(ai.contains(".botmode md"), "ai -> md: {ai}");

        // Prefix ikut dipakai di kedua tempat.
        let bang = group_mode_denied_message(&GroupBotMode::Md, "store", "!", "store");
        assert!(bang.contains("`!store`"), "prefix custom: {bang}");
        assert!(bang.contains("`!botmode store`"), "prefix custom: {bang}");
    }
}
