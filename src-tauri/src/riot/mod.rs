//! The player's own ranked games, from Riot's official API.

pub mod client;
pub mod record;
pub mod store;
pub mod sync;

use serde::{Deserialize, Serialize};

/// Whose games to load. Learned from the League client and kept, so reviews also work without it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub game_name: String,
    pub tag_line: String,
    pub platform: Platform,
}

/// The servers Riot's API knows, by the names used in match IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Platform {
    Na1,
    Br1,
    La1,
    La2,
    Kr,
    Jp1,
    Eun1,
    Euw1,
    Me1,
    Tr1,
    Ru,
    Oc1,
    Ph2,
    Sg2,
    Th2,
    Tw2,
    Vn2,
}

impl Platform {
    /// Read the client's region, which is a short name such as `NA` or `LAN`.
    pub fn from_region(region: &str) -> Option<Self> {
        Some(match region.to_ascii_uppercase().as_str() {
            "NA" | "NA1" => Self::Na1,
            "BR" | "BR1" => Self::Br1,
            "LAN" | "LA1" => Self::La1,
            "LAS" | "LA2" => Self::La2,
            "KR" => Self::Kr,
            "JP" | "JP1" => Self::Jp1,
            "EUNE" | "EUN1" => Self::Eun1,
            "EUW" | "EUW1" => Self::Euw1,
            "ME" | "ME1" => Self::Me1,
            "TR" | "TR1" => Self::Tr1,
            "RU" => Self::Ru,
            "OCE" | "OC1" => Self::Oc1,
            "PH" | "PH2" => Self::Ph2,
            "SG" | "SG2" => Self::Sg2,
            "TH" | "TH2" => Self::Th2,
            "TW" | "TW2" => Self::Tw2,
            "VN" | "VN2" => Self::Vn2,
            _ => return None,
        })
    }

    /// The host that has this server's matches.
    pub fn match_host(self) -> &'static str {
        match self {
            Self::Na1 | Self::Br1 | Self::La1 | Self::La2 => "americas",
            Self::Kr | Self::Jp1 => "asia",
            Self::Eun1 | Self::Euw1 | Self::Me1 | Self::Tr1 | Self::Ru => "europe",
            Self::Oc1 | Self::Ph2 | Self::Sg2 | Self::Th2 | Self::Tw2 | Self::Vn2 => "sea",
        }
    }

    /// The host to look up a Riot ID. Any of them knows every account, but `sea` has no lookup.
    pub fn account_host(self) -> &'static str {
        match self.match_host() {
            "sea" => "asia",
            host => host,
        }
    }
}

/// Solo/duo and flex. Nothing else is reviewed.
pub fn is_ranked(queue: i64) -> bool {
    matches!(queue, 420 | 440)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_regions_lead_to_the_right_hosts() {
        let hosts = |region: &str| {
            let platform = Platform::from_region(region).unwrap();
            (platform.match_host(), platform.account_host())
        };
        assert_eq!(hosts("NA"), ("americas", "americas"));
        assert_eq!(hosts("euw"), ("europe", "europe"));
        assert_eq!(hosts("KR"), ("asia", "asia"));
        assert_eq!(hosts("OC1"), ("sea", "asia"));
        assert_eq!(Platform::from_region("PBE"), None);
    }
}
