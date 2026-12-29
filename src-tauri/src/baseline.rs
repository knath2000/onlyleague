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

/// Meta build for a champion/role, sourced from OP.GG and enriched with the patch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaBaseline {
    pub champion: String,
    pub position: String,
    #[serde(default)]
    pub position_source: String,
    pub patch: String,
    pub game_mode: String,
    pub starting_items: Vec<String>,
    pub boots: Vec<String>,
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
