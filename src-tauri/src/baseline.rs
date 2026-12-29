use crate::lanes::{GameMode, Role};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemPick {
    pub item: String,
    pub pick_rate: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunePage {
    pub primary_page: String,
    pub primary_runes: Vec<String>,
    pub secondary_page: String,
    pub secondary_runes: Vec<String>,
    pub shards: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaselineStats {
    pub win_rate: f64,
    pub pick_rate: f64,
    pub ban_rate: f64,
    pub kda: f64,
    pub tier: i64,
    pub rank: i64,
    pub play: i64,
}

/// Meta build for a champion/role, sourced from u.gg or OP.GG.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaBaseline {
    pub champion: String,
    pub position: Role,
    #[serde(default)]
    pub position_source: String,
    pub patch: String,
    pub game_mode: GameMode,
    pub starting_items: Vec<String>,
    pub boots: Vec<String>,
    /// Set when the boots come from a different site than the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boots_source: Option<String>,
    pub core_items: Vec<String>,
    pub fourth_items: Vec<ItemPick>,
    pub fifth_items: Vec<ItemPick>,
    pub skill_order: Vec<String>,
    pub skill_priority: Vec<String>,
    pub runes: RunePage,
    pub stats: BaselineStats,
    pub source: String,
    pub source_url: Option<String>,
    pub fetched_at: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BaselineStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Error,
}

/// Which skill to max first. Between equally levelled skills, the one finished first wins.
pub fn skill_priority(order: &[String]) -> Vec<String> {
    let mut counts: Vec<(String, usize, usize)> = Vec::new();
    for (index, skill) in order.iter().enumerate() {
        if skill == "R" {
            continue;
        }
        if let Some(entry) = counts.iter_mut().find(|(name, _, _)| name == skill) {
            entry.1 += 1;
            entry.2 = index;
        } else {
            counts.push((skill.clone(), 1, index));
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
    counts.into_iter().map(|(name, _, _)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn priority(order: &str) -> String {
        let order: Vec<String> = order.chars().map(|skill| skill.to_string()).collect();
        skill_priority(&order).concat()
    }

    #[test]
    fn skills_rank_by_points_then_by_which_is_maxed_first() {
        assert_eq!(priority("QWEQQRQEQEREEWW"), "QEW");
        // W is learned first, but Q is maxed first.
        assert_eq!(priority("WQEQQRQWQWRWWEE"), "QWE");
        assert_eq!(priority(""), "");
    }
}
