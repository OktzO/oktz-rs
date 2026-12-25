//! Tipe pendukung mutation typed (non-JSON).

#[derive(Debug, Clone, PartialEq)]
pub enum Scalar {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Text(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RpgStat {
    Stamina,
    MaxStamina,
    Health,
    MaxHealth,
    Mana,
    MaxMana,
    Attack,
    Defense,
    Luck,
    Bank,
}

impl RpgStat {
    pub fn column(self) -> &'static str {
        match self {
            Self::Stamina => "stamina",
            Self::MaxStamina => "max_stamina",
            Self::Health => "health",
            Self::MaxHealth => "max_health",
            Self::Mana => "mana",
            Self::MaxMana => "max_mana",
            Self::Attack => "attack",
            Self::Defense => "defense",
            Self::Luck => "luck",
            Self::Bank => "bank",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserFlag {
    Premium,
    Partner,
    Banned,
    Registered,
}

impl UserFlag {
    pub fn column(self) -> &'static str {
        match self {
            Self::Premium => "is_premium",
            Self::Partner => "is_partner",
            Self::Banned => "is_banned",
            Self::Registered => "is_registered",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserSettingKey {
    LevelupNotif,
    RpgLevelupNotif,
}

impl UserSettingKey {
    pub fn column(self) -> &'static str {
        match self {
            Self::LevelupNotif => "levelup_notif",
            Self::RpgLevelupNotif => "rpg_levelup_notif",
        }
    }
}
