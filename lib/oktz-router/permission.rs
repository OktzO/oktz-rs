//! Permission checks for plugin dispatch.
//!
//! Rule order is part of the contract: the first failing rule supplies the
//! denial reason users see. Checks are pure over `&UserState`; pruning expired
//! grants is the caller's responsibility.

use oktz_core::config::Messages;
use oktz_plugin_api::{GroupRoster, IncomingMedia, MediaFetch, PluginMeta, QuotedMessage};
use std::sync::Arc;

/// Caller identity and message flags used by permission and mode checks.
///
/// `PartialEq`/`Eq` are intentionally omitted because `media_fetch` holds an
/// `Arc<dyn MediaFetch>` without meaningful identity.
#[derive(Debug, Clone, Default)]
pub struct Caller {
    pub sender: String,
    pub chat: String,
    /// ID pesan pemicu, diteruskan ke `Ctx.trigger_id`.
    pub trigger_id: String,
    /// Lowercased command name used by feature-mode exemptions.
    pub command: String,
    pub is_group: bool,
    pub is_owner: bool,
    pub is_partner: bool,
    pub is_premium: bool,
    pub is_admin: bool,
    pub is_bot_admin: bool,
    pub is_jadibot: bool,
    pub is_bot_controller: bool,
    /// Pesan ini echo dari bot sendiri (`from_me` WhatsApp). Hanya bot yang
    /// bisa memproduksinya, jadi dipakai untuk membuka mode self dan identitas
    /// owner saat nomor owner = nomor bot (pesan bisa berbasis LID sementara
    /// roster menyimpan PN).
    pub from_me: bool,
    /// Sender display name from the WhatsApp `notify` attribute; may be empty.
    pub push_name: String,
    /// Mentioned JIDs, forwarded unchanged to `Ctx`.
    pub mentioned: Vec<String>,
    /// Quoted message being replied to, forwarded to `Ctx`.
    pub quoted: Option<QuotedMessage>,
    /// Roster grup yang dipakai gate permission untuk pesan ini,
    /// diteruskan ke `Ctx` supaya plugin membaca roster yang sama,
    /// bukan membaca ulang cache yang bisa tereviksi di tengah jalan.
    pub roster: GroupRoster,
    /// Sender mentah dari wire (LID di grup LID, sebelum diganti PN),
    /// diteruskan ke `Ctx` untuk pencocokan pesan sendiri.
    pub sender_raw: String,
    /// Trigger message media, forwarded to `Ctx`.
    pub media: Option<IncomingMedia>,
    /// Media downloader injected by the pipeline. `None` leaves `Ctx` using
    /// [`oktz_plugin_api::NoMediaFetch`].
    pub media_fetch: Option<Arc<dyn MediaFetch>>,
}

/// Per-command access grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessGrant {
    pub cmd: String,
    /// `None` means the grant never expires.
    pub expired: Option<i64>,
}

/// User state read by permission checks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserState {
    pub access: Vec<AccessGrant>,
    pub is_registered: bool,
}

/// Group state used by game/RPG toggles and the NSFW gate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GroupState {
    /// `None` means the group has no stored record, so game/RPG toggles are
    /// skipped rather than treated as disabled.
    pub game: Option<bool>,
    pub rpg: Option<bool>,
    /// Per-group `.nsfw` flag; `None` means never enabled (off).
    pub nsfw: Option<bool>,
}

/// Per-plugin premium override.
#[derive(Debug, Clone)]
pub struct PermissionInput<'a> {
    pub meta: &'a PluginMeta,
    /// Current epoch time in milliseconds for expiration checks.
    pub now_ms: i64,
    /// Override per-plugin; `Some` menang atas `meta.is_premium`.
    pub capprem: Option<bool>,
    pub group: Option<GroupState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DenyReason {
    OwnerOnly,
    PartnerOnly,
    PremiumOnly,
    GroupOnly,
    PrivateOnly,
    AdminOnly,
    BotAdminOnly,
    GameDisabled,
    RpgDisabled,
    NsfwDisabled,
}

impl DenyReason {
    /// Localized denial text from the message catalog.
    pub fn message_with(&self, m: &Messages) -> String {
        match self {
            Self::OwnerOnly => m.owner_only.clone(),
            Self::PartnerOnly => m.partner_only.clone(),
            Self::PremiumOnly => m.premium_only.clone(),
            Self::GroupOnly => m.group_only.clone(),
            Self::PrivateOnly => m.private_only.clone(),
            Self::AdminOnly => m.admin_only.clone(),
            Self::BotAdminOnly => m.bot_admin_only.clone(),
            Self::GameDisabled => m.game_disabled.clone(),
            Self::RpgDisabled => m.rpg_disabled.clone(),
            Self::NsfwDisabled => m.nsfw_disabled.clone(),
        }
    }

    /// Bungkus dengan `Messages::default()` supaya pemanggil yang tidak punya
    /// config tetap bisa menulis pesan.
    pub fn message(&self) -> String {
        self.message_with(&Messages::default())
    }
}

/// Whether the user has any active grant for this command.
fn has_access(user: &UserState, command: &str, now_ms: i64) -> bool {
    user.access
        .iter()
        .any(|a| a.cmd.eq_ignore_ascii_case(command) && a.expired.is_none_or(|exp| exp > now_ms))
}

/// Elevated untuk `check_mode`: owner atau controller jadibot.
///
/// Bukan bypass tier umum: `check` tetap memakai predikat tier aslinya
/// (`is_owner`/`is_partner`/`is_premium`), dan `from_me` tidak otomatis
/// owner. Satu-satunya pengecualian tier di `check`: controller melewati
/// syarat admin grup khusus delete/kick.
pub fn elevated(caller: &Caller) -> bool {
    caller.is_owner || caller.is_bot_controller
}

/// Check plugin permissions in rule order.
pub fn check(
    caller: &Caller,
    user: &UserState,
    input: &PermissionInput<'_>,
) -> Result<(), DenyReason> {
    let m = input.meta;
    let access = has_access(user, &m.name, input.now_ms);

    if m.is_owner && !caller.is_owner && !access {
        return Err(DenyReason::OwnerOnly);
    }

    if m.is_partner && !caller.is_partner && !caller.is_owner && !access {
        return Err(DenyReason::PartnerOnly);
    }

    // An explicit per-plugin override wins over `meta.is_premium`,
    // including `false`.
    let is_premium_feature = input.capprem.unwrap_or(m.is_premium);
    // Group NSFW commands bypass the premium denial so non-premium admins can
    // toggle `.nsfw on`; content-level premium checks stay in the plugin.
    let is_nsfw_group = caller.is_group && m.category == "nsfw";
    if is_premium_feature
        && !caller.is_premium
        && !caller.is_owner
        && !caller.is_partner
        && !access
        && !is_nsfw_group
    {
        return Err(DenyReason::PremiumOnly);
    }

    // Aturan 4/5 tidak punya bypass sama sekali — owner pun ditolak.
    if m.is_group && !caller.is_group {
        return Err(DenyReason::GroupOnly);
    }
    if m.is_private && caller.is_group {
        return Err(DenyReason::PrivateOnly);
    }

    // Pemilik jadibot (controller) mengoperasikan sesi bot ini, jadi
    // delete/kick tidak menuntutnya jadi admin grup. Sengaja hanya dua
    // plugin itu, bukan semua plugin admin: promote/demote/toggle tetap
    // menuntut admin grup sungguhan. Syarat bot-admin tetap tanpa bypass.
    let controller_boleh = caller.is_bot_controller
        && (m.name.eq_ignore_ascii_case("delete") || m.name.eq_ignore_ascii_case("kick"));
    if m.is_admin
        && caller.is_group
        && !caller.is_admin
        && !caller.is_owner
        && !controller_boleh
        && !access
    {
        return Err(DenyReason::AdminOnly);
    }

    // Bot-admin requirement has no owner or access-grant bypass.
    if m.is_bot_admin && caller.is_group && !caller.is_bot_admin {
        return Err(DenyReason::BotAdminOnly);
    }

    // Game/RPG toggle rules apply only when the group record exists.
    if caller.is_group
        && let Some(group) = input.group
    {
        let elevated = caller.is_admin || caller.is_owner || access;
        if !elevated {
            if m.category == "game" && group.game == Some(false) {
                return Err(DenyReason::GameDisabled);
            }
            if m.category == "rpg" && group.rpg == Some(false) {
                return Err(DenyReason::RpgDisabled);
            }
        }
    }

    // Per-group NSFW gate: a group with `.nsfw off` stays off for everyone;
    // the `.nsfw` toggle itself is exempt so admins can re-enable it. Private
    // chats are handled by the premium gate above.
    let is_nsfw = m.category == "nsfw" && m.name != "nsfw";
    let nsfw_on = input.group.is_some_and(|g| g.nsfw == Some(true));
    if is_nsfw && caller.is_group && !nsfw_on {
        return Err(DenyReason::NsfwDisabled);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> PluginMeta {
        PluginMeta::default()
    }

    fn input<'a>(m: &'a PluginMeta, group: Option<GroupState>) -> PermissionInput<'a> {
        PermissionInput {
            meta: m,
            now_ms: 1_000_000,
            capprem: None,
            group,
        }
    }

    fn caller() -> Caller {
        Caller {
            sender: "628123@s.whatsapp.net".into(),
            chat: "628123@s.whatsapp.net".into(),
            ..Default::default()
        }
    }

    fn group_caller() -> Caller {
        Caller {
            is_group: true,
            ..caller()
        }
    }

    fn nsfw_meta() -> PluginMeta {
        PluginMeta {
            name: "ass".into(),
            category: "nsfw".into(),
            is_premium: true,
            ..PluginMeta::default()
        }
    }

    #[test]
    fn plain_plugin_is_allowed_for_anyone() {
        let m = meta();
        assert_eq!(
            check(&caller(), &UserState::default(), &input(&m, None)),
            Ok(())
        );
    }

    #[test]
    fn owner_only_denies_normal_user() {
        let mut m = meta();
        m.is_owner = true;
        assert_eq!(
            check(&caller(), &UserState::default(), &input(&m, None)),
            Err(DenyReason::OwnerOnly)
        );
    }

    #[test]
    fn owner_only_allows_owner() {
        let mut m = meta();
        m.is_owner = true;
        let mut c = caller();
        c.is_owner = true;
        assert_eq!(check(&c, &UserState::default(), &input(&m, None)), Ok(()));
    }

    #[test]
    fn owner_only_denies_non_owner_bot_echo() {
        let mut m = meta();
        m.is_owner = true;
        let mut c = caller();
        c.from_me = true;
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, None)),
            Err(DenyReason::OwnerOnly),
            "echo bot bukan owner tidak boleh jadi pelindung perintah owner"
        );
    }

    #[test]
    fn bot_controller_bukan_owner_untuk_owner_only() {
        let mut m = meta();
        m.is_owner = true;
        let mut c = caller();
        c.is_bot_controller = true;
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, None)),
            Err(DenyReason::OwnerOnly),
            "controller jadibot tidak boleh mewarisi owner-only"
        );
    }

    #[test]
    fn partner_only_allows_partner() {
        let mut m = meta();
        m.is_partner = true;
        let mut c = caller();
        c.is_partner = true;
        assert_eq!(check(&c, &UserState::default(), &input(&m, None)), Ok(()));
    }

    #[test]
    fn premium_allows_premium_and_partner() {
        let mut m = meta();
        m.is_premium = true;
        let mut c = caller();
        c.is_premium = true;
        assert_eq!(check(&c, &UserState::default(), &input(&m, None)), Ok(()));
        let mut p = caller();
        p.is_partner = true;
        assert_eq!(check(&p, &UserState::default(), &input(&m, None)), Ok(()));
    }

    #[test]
    fn unexpired_grant_bypasses_premium() {
        let mut m = meta();
        m.is_premium = true;
        let user = UserState {
            access: vec![AccessGrant {
                cmd: "m".into(),
                expired: Some(1_000_001),
            }],
            ..Default::default()
        };
        m.name = "m".into();
        assert_eq!(check(&caller(), &user, &input(&m, None)), Ok(()));
    }

    #[test]
    fn expired_grant_does_not_bypass() {
        let mut m = meta();
        m.is_premium = true;
        m.name = "m".into();
        let user = UserState {
            access: vec![AccessGrant {
                cmd: "m".into(),
                expired: Some(999_999),
            }],
            ..Default::default()
        };
        assert_eq!(
            check(&caller(), &user, &input(&m, None)),
            Err(DenyReason::PremiumOnly)
        );
    }

    #[test]
    fn active_grant_matches_even_when_earlier_grant_expired() {
        let mut m = meta();
        m.is_premium = true;
        m.name = "m".into();
        let user = UserState {
            access: vec![
                AccessGrant {
                    cmd: "m".into(),
                    expired: Some(999_999),
                },
                AccessGrant {
                    cmd: "m".into(),
                    expired: Some(1_000_001),
                },
            ],
            ..Default::default()
        };
        assert_eq!(check(&caller(), &user, &input(&m, None)), Ok(()));
    }

    #[test]
    fn missing_expiry_grant_never_expires() {
        let mut m = meta();
        m.is_owner = true;
        m.name = "m".into();
        let user = UserState {
            access: vec![AccessGrant {
                cmd: "m".into(),
                expired: None,
            }],
            ..Default::default()
        };
        assert_eq!(check(&caller(), &user, &input(&m, None)), Ok(()));
    }

    #[test]
    fn capprem_false_overrides_is_premium_true() {
        let mut m = meta();
        m.is_premium = true;
        let mut i = input(&m, None);
        i.capprem = Some(false);
        // Caller non-premium: tanpa override ditolak, dengan override lolos.
        assert_eq!(
            check(&caller(), &UserState::default(), &i),
            Ok(()),
            "capprem=false harus mematikan gate premium"
        );
    }

    #[test]
    fn group_only_has_no_bypass_even_for_owner() {
        let mut m = meta();
        m.is_group = true;
        m.is_private = false;
        let mut c = caller();
        c.is_owner = true;
        c.is_group = false;
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, None)),
            Err(DenyReason::GroupOnly),
            "group-only rule has no owner bypass"
        );
    }

    #[test]
    fn private_only_has_no_bypass_even_for_owner() {
        let mut m = meta();
        m.is_private = true;
        let mut c = caller();
        c.is_owner = true;
        c.is_group = true;
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, None)),
            Err(DenyReason::PrivateOnly)
        );
    }

    #[test]
    fn admin_rule_bypassed_by_jadibot_controller_not_bot_admin_rule() {
        // Pemilik jadibot bukan admin grup tetap boleh plugin admin,
        // tapi syarat bot-admin tidak ikut terbuka.
        let mut m = meta();
        m.name = "kick".into();
        m.is_group = true;
        m.is_admin = true;
        let mut c = caller();
        c.is_group = true;
        c.is_bot_controller = true;
        assert_eq!(check(&c, &UserState::default(), &input(&m, None)), Ok(()));
        // Plugin admin lain tidak ikut terbuka untuk controller.
        m.name = "promote".into();
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, None)),
            Err(DenyReason::AdminOnly)
        );
        m.name = "kick".into();
        m.is_bot_admin = true;
        c.is_bot_admin = false;
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, None)),
            Err(DenyReason::BotAdminOnly)
        );
    }

    #[test]
    fn bot_admin_rule_ignores_owner() {
        let mut m = meta();
        m.is_bot_admin = true;
        let mut c = caller();
        c.is_group = true;
        c.is_owner = true;
        c.is_bot_admin = false;
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, None)),
            Err(DenyReason::BotAdminOnly),
            "bot-admin rule has no owner bypass"
        );
    }

    #[test]
    fn game_rule_needs_group_record_to_apply() {
        let mut m = meta();
        m.category = "game".into();
        m.is_private = false;
        let mut c = caller();
        c.is_group = true;
        // Grup tidak ada di DB -> aturan dilewati.
        assert_eq!(check(&c, &UserState::default(), &input(&m, None)), Ok(()));
        // Grup ada dengan game=false -> ditolak.
        let g = Some(GroupState {
            game: Some(false),
            rpg: None,
            nsfw: None,
        });
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, g)),
            Err(DenyReason::GameDisabled)
        );
    }

    #[test]
    fn game_rule_lets_admin_through() {
        let mut m = meta();
        m.category = "game".into();
        m.is_private = false;
        let mut c = caller();
        c.is_group = true;
        c.is_admin = true;
        let g = Some(GroupState {
            game: Some(false),
            rpg: None,
            nsfw: None,
        });
        assert_eq!(check(&c, &UserState::default(), &input(&m, g)), Ok(()));
    }

    #[test]
    fn only_explicit_false_disables_the_toggle() {
        // `game: Some(true)` dan `None` (field tak ada) keduanya BOLEH.
        let mut m = meta();
        m.category = "game".into();
        m.is_private = false;
        let mut c = caller();
        c.is_group = true;
        for g in [None, Some(true)] {
            let g = GroupState {
                game: g,
                rpg: None,
                nsfw: None,
            };
            assert_eq!(
                check(&c, &UserState::default(), &input(&m, Some(g))),
                Ok(())
            );
        }
    }

    #[test]
    fn rule_order_owner_beats_group_only() {
        // Plugin owner-only + group-only, dipanggil dari private oleh user biasa:
        // aturan owner (1) harus menang, bukan group-only (4).
        let mut m = meta();
        m.is_owner = true;
        m.is_group = true;
        assert_eq!(
            check(&caller(), &UserState::default(), &input(&m, None)),
            Err(DenyReason::OwnerOnly)
        );
    }

    #[test]
    fn nsfw_grup_tanpa_flag_menolak_non_premium() {
        let m = nsfw_meta();
        assert_eq!(
            check(&group_caller(), &UserState::default(), &input(&m, None)),
            Err(DenyReason::NsfwDisabled)
        );
    }

    #[test]
    fn nsfw_grup_flag_off_menolak_non_premium() {
        let m = nsfw_meta();
        let g = GroupState {
            nsfw: Some(false),
            ..Default::default()
        };
        assert_eq!(
            check(&group_caller(), &UserState::default(), &input(&m, Some(g))),
            Err(DenyReason::NsfwDisabled)
        );
    }

    #[test]
    fn nsfw_grup_flag_on_mengizinkan_non_premium() {
        let m = nsfw_meta();
        let g = GroupState {
            nsfw: Some(true),
            ..Default::default()
        };
        assert_eq!(
            check(&group_caller(), &UserState::default(), &input(&m, Some(g))),
            Ok(())
        );
    }

    #[test]
    fn nsfw_grup_flag_off_menolak_semua_termasuk_premium_dan_owner() {
        let m = nsfw_meta();
        let g = GroupState {
            nsfw: Some(false),
            ..Default::default()
        };
        let mut c = group_caller();
        c.is_premium = true;
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, Some(g))),
            Err(DenyReason::NsfwDisabled)
        );
        c.is_owner = true;
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, Some(g))),
            Err(DenyReason::NsfwDisabled)
        );
        let g = GroupState {
            nsfw: Some(true),
            ..Default::default()
        };
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, Some(g))),
            Ok(())
        );
    }

    #[test]
    fn nsfw_grup_tanpa_flag_menolak_premium_juga() {
        let m = nsfw_meta();
        let mut c = group_caller();
        c.is_premium = true;
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, None)),
            Err(DenyReason::NsfwDisabled)
        );
    }

    #[test]
    fn nsfw_private_non_premium_ditolak() {
        let m = nsfw_meta();
        let mut c = caller();
        c.is_group = false;
        assert_eq!(
            check(&c, &UserState::default(), &input(&m, None)),
            Err(DenyReason::PremiumOnly)
        );
    }

    #[test]
    fn switch_command_sendiri_tidak_kena_flag_off() {
        let mut m = nsfw_meta();
        m.name = "nsfw".into();
        let g = GroupState {
            nsfw: Some(false),
            ..Default::default()
        };
        assert_eq!(
            check(&group_caller(), &UserState::default(), &input(&m, Some(g))),
            Ok(())
        );
    }

    #[test]
    fn deny_messages_are_non_empty_and_emoji_preserved() {
        for r in [
            DenyReason::OwnerOnly,
            DenyReason::PremiumOnly,
            DenyReason::GameDisabled,
            DenyReason::NsfwDisabled,
        ] {
            assert!(!r.message().is_empty());
        }
        assert!(DenyReason::GameDisabled.message().contains("🎮"));
        assert!(DenyReason::NsfwDisabled.message().contains("🔞"));
    }
}
