//! The app's names for roles and game modes, and what each data source calls them.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Role {
    /// No data, for example in the live game of a mode without lanes.
    #[default]
    #[serde(rename = "")]
    Unknown,
    /// The client is there but did not assign a lane.
    Fill,
    Top,
    Jungle,
    Mid,
    Adc,
    Support,
    /// Build sources list ARAM builds under a role of their own.
    Aram,
}

impl Role {
    /// Read a lane name from champ select, the live game or OP.GG.
    pub fn from_name(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "top" => Self::Top,
            "jungle" => Self::Jungle,
            "middle" | "mid" => Self::Mid,
            "bottom" | "adc" => Self::Adc,
            "utility" | "support" => Self::Support,
            _ => Self::Fill,
        }
    }

    /// The role, if it says anything about which build to look up.
    pub fn assigned(self) -> Option<Self> {
        (!matches!(self, Self::Unknown | Self::Fill)).then_some(self)
    }

    /// The name used in the panel, prompts and cache keys.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "",
            Self::Fill => "FILL",
            Self::Top => "TOP",
            Self::Jungle => "JUNGLE",
            Self::Mid => "MID",
            Self::Adc => "ADC",
            Self::Support => "SUPPORT",
            Self::Aram => "ARAM",
        }
    }

    /// OP.GG wants a lane even for ARAM.
    pub fn opgg(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Jungle => "jungle",
            Self::Adc => "adc",
            Self::Support => "support",
            Self::Mid | Self::Aram | Self::Unknown | Self::Fill => "mid",
        }
    }

    /// The key in u.gg's stats feed.
    pub fn ugg(self) -> Option<&'static str> {
        match self {
            Self::Jungle => Some("1"),
            Self::Support => Some("2"),
            Self::Adc => Some("3"),
            Self::Top => Some("4"),
            Self::Mid => Some("5"),
            Self::Aram => Some("6"),
            Self::Unknown | Self::Fill => None,
        }
    }
}

/// The modes that have builds of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameMode {
    Ranked,
    Flex,
    Aram,
    Urf,
    NexusBlitz,
}

impl GameMode {
    /// Queues without builds of their own use the ranked ones.
    pub fn for_queue(queue_id: Option<i64>) -> Self {
        match queue_id {
            Some(440) => Self::Flex,
            Some(450) => Self::Aram,
            Some(900 | 1900) => Self::Urf,
            Some(1300) => Self::NexusBlitz,
            _ => Self::Ranked,
        }
    }

    /// The name used by OP.GG, prompts and cache keys.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ranked => "ranked",
            Self::Flex => "flex",
            Self::Aram => "aram",
            Self::Urf => "urf",
            Self::NexusBlitz => "nexus_blitz",
        }
    }

    /// u.gg only carries the standard ranked and ARAM queues in its stats feed. Everything
    /// else (flex, URF, Nexus Blitz, …) falls back to OP.GG.
    pub fn ugg(self) -> Option<&'static str> {
        match self {
            Self::Ranked => Some("ranked_solo_5x5"),
            Self::Aram => Some("normal_aram"),
            Self::Flex | Self::Urf | Self::NexusBlitz => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_the_lane_names_of_every_source() {
        for (names, role) in [
            (["top", "TOP"], Role::Top),
            (["jungle", "JUNGLE"], Role::Jungle),
            (["middle", "MID"], Role::Mid),
            (["bottom", "ADC"], Role::Adc),
            (["utility", "SUPPORT"], Role::Support),
            (["", "Invalid"], Role::Fill),
        ] {
            for name in names {
                assert_eq!(Role::from_name(name), role, "{name}");
            }
        }
        assert_eq!(Role::Fill.assigned(), None);
        assert_eq!(Role::Unknown.assigned(), None);
        assert_eq!(Role::Mid.assigned(), Some(Role::Mid));
    }

    #[test]
    fn saved_names_match_the_displayed_ones() {
        for role in [
            Role::Unknown,
            Role::Fill,
            Role::Top,
            Role::Jungle,
            Role::Mid,
            Role::Adc,
            Role::Support,
            Role::Aram,
        ] {
            assert_eq!(serde_json::to_value(role).unwrap(), role.as_str());
        }
        for mode in [
            GameMode::Ranked,
            GameMode::Flex,
            GameMode::Aram,
            GameMode::Urf,
            GameMode::NexusBlitz,
        ] {
            assert_eq!(serde_json::to_value(mode).unwrap(), mode.as_str());
        }
    }

    #[test]
    fn aram_uses_the_mid_request_with_aram_mode() {
        assert_eq!(Role::Aram.opgg(), "mid");
        assert_eq!(GameMode::for_queue(Some(450)), GameMode::Aram);
        assert_eq!(GameMode::for_queue(Some(420)), GameMode::Ranked);
        assert_eq!(GameMode::for_queue(None), GameMode::Ranked);
    }

    #[test]
    fn u_gg_only_has_ranked_and_aram() {
        assert_eq!(GameMode::Ranked.ugg(), Some("ranked_solo_5x5"));
        assert_eq!(GameMode::Aram.ugg(), Some("normal_aram"));
        assert_eq!(GameMode::Urf.ugg(), None);
    }
}
