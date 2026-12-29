use crate::baseline::{BaselineStats, ItemPick, MetaBaseline, RunePage};
use crate::cache;
use crate::ddragon::PatchData;
use serde_json::Value;
use std::time::Duration;

const ENDPOINT: &str = "https://stats2.u.gg/lol/1.5";
const API_VERSIONS: &str =
    "https://static.bigbrain.gg/assets/lol/riot_patch_update/prod/ugg/ugg-api-versions.json";
const USER_AGENT: &str = "OnlyLeague/0.1 (+https://onlyleague.app)";
const REGION_WORLD: &str = "12";

/// Stopgap ranking preference: Emerald+, then Platinum+, then overall, then the rest.
const RANKS: [&str; 16] = [
    "17", "10", "8", "11", "15", "14", "12", "7", "6", "5", "4", "16", "3", "2", "13", "1",
];

const ROLE_JUNGLE: &str = "1";
const ROLE_SUPPORT: &str = "2";
const ROLE_ADC: &str = "3";
const ROLE_TOP: &str = "4";
const ROLE_MID: &str = "5";
const ROLE_ARAM: &str = "6";

pub struct UggClient {
    http: reqwest::Client,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RawUggCache {
    pub fetched_at: u64,
    pub raw: Value,
}

impl UggClient {
    pub fn new() -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self { http })
    }

    /// u.gg only carries the standard ranked and ARAM queues in this feed. Everything
    /// else (flex, URF, Nexus Blitz, Arena, …) falls back to OP.GG.
    pub fn supported_mode(game_mode: &str) -> Option<&'static str> {
        match game_mode {
            "ranked" => Some("ranked_solo_5x5"),
            "aram" => Some("normal_aram"),
            _ => None,
        }
    }

    /// Data Dragon `16.23.1` -> u.gg path segment `16_23`.
    pub fn patch_key(patch: &str) -> String {
        let parts = patch.split('.').take(2).collect::<Vec<_>>();
        if parts.is_empty() {
            "unknown".to_string()
        } else {
            parts.join("_")
        }
    }

    async fn api_version(&self, patch_key: &str) -> String {
        if let Ok(response) = self
            .http
            .get(API_VERSIONS)
            .timeout(Duration::from_secs(5))
            .send()
            .await
            && response.status().is_success()
            && let Ok(value) = response.json::<Value>().await
            && let Some(version) = value
                .get(patch_key)
                .and_then(|entry| entry.get("overview"))
                .and_then(Value::as_str)
        {
            return version.to_string();
        }
        "1.5.0".to_string()
    }

    pub async fn overview(
        &self,
        champion_id: i64,
        game_mode: &str,
        patch: &str,
    ) -> Result<Value, String> {
        let mode = Self::supported_mode(game_mode)
            .ok_or_else(|| format!("u.gg has no overview feed for mode {game_mode}"))?;
        let patch_key = Self::patch_key(patch);
        let api_version = self.api_version(&patch_key).await;
        let url =
            format!("{ENDPOINT}/overview/{patch_key}/{mode}/{champion_id}/{api_version}.json");
        self.http
            .get(url)
            .send()
            .await
            .map_err(|error| error.to_string())?
            .error_for_status()
            .map_err(|error| error.to_string())?
            .json::<Value>()
            .await
            .map_err(|error| error.to_string())
    }

    /// Picks the champion's most-played role when champ select did not supply one.
    pub fn infer_role(raw: &Value, game_mode: &str) -> Option<String> {
        if game_mode == "aram" {
            return Some("ARAM".to_string());
        }
        let mut best: Option<(i64, &'static str)> = None;
        for (role_key, app_role) in [
            (ROLE_TOP, "TOP"),
            (ROLE_JUNGLE, "JUNGLE"),
            (ROLE_MID, "MID"),
            (ROLE_ADC, "ADC"),
            (ROLE_SUPPORT, "SUPPORT"),
        ] {
            let Some(overview) = select_overview(raw, role_key) else {
                continue;
            };
            let matches = overview
                .get(6)
                .and_then(Value::as_array)
                .and_then(|totals| totals.get(1))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if best.is_none_or(|(current, _)| matches > current) {
                best = Some((matches, app_role));
            }
        }
        best.map(|(_, role)| role.to_string())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build_baseline(
        &self,
        raw: &Value,
        champion: &str,
        champion_id: i64,
        role: &str,
        game_mode: &str,
        patch: &str,
        data: &PatchData,
    ) -> Result<MetaBaseline, String> {
        let role_key = role_key(role).ok_or_else(|| format!("u.gg has no role for {role}"))?;
        let overview = select_overview(raw, role_key)
            .ok_or_else(|| format!("u.gg overview missing for {champion} {role} {game_mode}"))?;

        let runes = values(overview.get(0));
        let starting = values(overview.get(2));
        let core = values(overview.get(3));
        let abilities = values(overview.get(4));
        let late = values(overview.get(5));
        let totals = values(overview.get(6));
        let shards = values(overview.get(8));

        let starting_ids = ints(starting.get(2));
        let core_ids = ints(core.get(2));
        let total_matches = totals.get(1).and_then(Value::as_i64).unwrap_or(0);

        let boots = find_boots(&starting_ids, &core_ids, late, data);
        let core_ids = match &boots {
            Some((boots_id, _)) => core_ids
                .iter()
                .copied()
                .filter(|id| id != boots_id)
                .collect::<Vec<_>>(),
            None => core_ids.clone(),
        };

        let primary_style = runes.get(2).and_then(Value::as_i64).unwrap_or(0);
        let secondary_style = runes.get(3).and_then(Value::as_i64).unwrap_or(0);
        let rune_ids = ints(runes.get(4));
        let (primary_runes, secondary_runes) =
            split_runes(&rune_ids, primary_style, secondary_style, data);
        let shard_names = shards
            .get(2)
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .filter_map(|id| id.parse::<i64>().ok())
                    .filter_map(shard_name)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        let wins = totals.first().and_then(Value::as_i64).unwrap_or(0);
        let win_rate = if total_matches > 0 {
            wins as f64 / total_matches as f64
        } else {
            0.0
        };

        let skill_order = strings(abilities.get(2));
        let skill_priority = abilities
            .get(3)
            .and_then(Value::as_str)
            .map(|order| order.chars().map(|c| c.to_string()).collect::<Vec<_>>())
            .filter(|priority| !priority.is_empty())
            .unwrap_or_else(|| skill_priority_from_order(&skill_order));

        Ok(MetaBaseline {
            champion: champion.to_string(),
            position: role.to_string(),
            position_source: "assigned".to_string(),
            patch: patch.to_string(),
            game_mode: game_mode.to_string(),
            starting_items: item_names(&starting_ids, data),
            boots: boots.map(|(_, name)| vec![name]).unwrap_or_default(),
            core_items: item_names(&core_ids, data),
            fourth_items: late_picks(late.first(), total_matches, data),
            fifth_items: late_picks(late.get(1), total_matches, data),
            skill_order,
            skill_priority,
            runes: RunePage {
                primary_page: data.tree_name(primary_style).unwrap_or("").to_string(),
                primary_runes,
                secondary_page: data.tree_name(secondary_style).unwrap_or("").to_string(),
                secondary_runes,
                shards: shard_names,
            },
            stats: BaselineStats {
                win_rate,
                pick_rate: 0.0,
                ban_rate: 0.0,
                kda: 0.0,
                tier: 0,
                rank: 0,
                play: total_matches,
            },
            source: "u.gg".to_string(),
            source_url: data.champion_slug(champion_id).map(|slug| {
                format!(
                    "https://u.gg/lol/champions/{}/build",
                    slug.to_ascii_lowercase()
                )
            }),
            fetched_at: cache::now_secs(),
        })
    }
}

fn role_key(role: &str) -> Option<&'static str> {
    match role {
        "TOP" => Some(ROLE_TOP),
        "JUNGLE" => Some(ROLE_JUNGLE),
        "MID" => Some(ROLE_MID),
        "ADC" => Some(ROLE_ADC),
        "SUPPORT" => Some(ROLE_SUPPORT),
        "ARAM" => Some(ROLE_ARAM),
        _ => None,
    }
}

/// `raw` is region -> rank -> role -> [overview, …].
fn select_overview<'a>(raw: &'a Value, role_key: &str) -> Option<&'a Value> {
    RANKS.iter().find_map(|rank| {
        raw.get(REGION_WORLD)?
            .get(*rank)?
            .get(role_key)?
            .as_array()?
            .first()
    })
}

fn values(value: Option<&Value>) -> &[Value] {
    value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn ints(value: Option<&Value>) -> Vec<i64> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn item_names(ids: &[i64], data: &PatchData) -> Vec<String> {
    ids.iter()
        .filter_map(|id| data.item_name(*id).map(str::to_string))
        .collect()
}

fn find_boots(
    starting: &[i64],
    core: &[i64],
    late: &[Value],
    data: &PatchData,
) -> Option<(i64, String)> {
    if let Some(id) = starting
        .iter()
        .chain(core.iter())
        .find(|id| data.is_boots(**id))
    {
        return Some((*id, data.item_name(*id).unwrap_or("").to_string()));
    }
    for options in late.iter().take(2) {
        for entry in values(Some(options)) {
            let id = entry
                .as_array()
                .and_then(|entry| entry.first())
                .and_then(Value::as_i64);
            if let Some(id) = id
                && data.is_boots(id)
            {
                return Some((id, data.item_name(id).unwrap_or("").to_string()));
            }
        }
    }
    None
}

fn late_picks(options: Option<&Value>, total_matches: i64, data: &PatchData) -> Vec<ItemPick> {
    values(options)
        .iter()
        .take(3)
        .filter_map(|entry| {
            let entry = entry.as_array()?;
            let id = entry.first()?.as_i64()?;
            let matches = entry.get(2)?.as_i64().unwrap_or(0);
            let pick_rate = if total_matches > 0 {
                matches as f64 / total_matches as f64
            } else {
                0.0
            };
            Some(ItemPick {
                item: data.item_name(id)?.to_string(),
                pick_rate,
            })
        })
        .collect()
}

fn split_runes(
    ids: &[i64],
    primary_style: i64,
    secondary_style: i64,
    data: &PatchData,
) -> (Vec<String>, Vec<String>) {
    let mut primary = Vec::new();
    let mut secondary = Vec::new();
    for id in ids {
        let Some(rune) = data.rune(*id) else {
            continue;
        };
        if rune.tree_id == primary_style {
            primary.push((rune.slot, rune.name.clone()));
        } else if rune.tree_id == secondary_style {
            secondary.push((rune.slot, rune.name.clone()));
        }
    }
    primary.sort_by_key(|(slot, _)| *slot);
    secondary.sort_by_key(|(slot, _)| *slot);

    let mut primary = primary
        .into_iter()
        .map(|(_, name)| name)
        .collect::<Vec<_>>();
    let mut secondary = secondary
        .into_iter()
        .map(|(_, name)| name)
        .collect::<Vec<_>>();

    // Defensive fallback if the styles are missing or the tree lookup failed.
    if primary.is_empty() && secondary.is_empty() && ids.len() >= 6 {
        primary = ids[..4]
            .iter()
            .filter_map(|id| data.rune(*id).map(|rune| rune.name.clone()))
            .collect();
        secondary = ids[4..]
            .iter()
            .filter_map(|id| data.rune(*id).map(|rune| rune.name.clone()))
            .collect();
    }

    (primary, secondary)
}

fn shard_name(id: i64) -> Option<&'static str> {
    match id {
        5001 => Some("Health"),
        5002 => Some("Armor"),
        5003 => Some("Magic Resist"),
        5005 => Some("Attack Speed"),
        5007 => Some("Ability Haste"),
        5008 => Some("Adaptive Force"),
        5010 => Some("Move Speed"),
        5011 => Some("Health Scaling"),
        5013 => Some("Tenacity"),
        _ => None,
    }
}

fn skill_priority_from_order(order: &[String]) -> Vec<String> {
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
    use crate::ddragon::{ItemInfo, RuneInfo};
    use serde_json::json;

    fn patch_data() -> PatchData {
        let mut data = PatchData::default();
        data.items.insert(
            2003,
            ItemInfo {
                name: "Health Potion".to_string(),
                tags: vec!["Consumable".to_string()],
            },
        );
        data.items.insert(
            3118,
            ItemInfo {
                name: "Malignance".to_string(),
                tags: vec!["SpellDamage".to_string()],
            },
        );
        data.items.insert(
            3020,
            ItemInfo {
                name: "Sorcerer's Shoes".to_string(),
                tags: vec!["Boots".to_string()],
            },
        );
        data.items.insert(
            6655,
            ItemInfo {
                name: "Luden's Companion".to_string(),
                tags: vec!["SpellDamage".to_string()],
            },
        );
        data.items.insert(
            3157,
            ItemInfo {
                name: "Zhonya's Hourglass".to_string(),
                tags: vec!["Armor".to_string()],
            },
        );
        data.items.insert(
            3089,
            ItemInfo {
                name: "Rabadon's Deathcap".to_string(),
                tags: vec!["SpellDamage".to_string()],
            },
        );
        data.runes.insert(
            8112,
            RuneInfo {
                name: "Electrocute".to_string(),
                tree_id: 8100,
                slot: 0,
            },
        );
        data.runes.insert(
            8106,
            RuneInfo {
                name: "Sudden Impact".to_string(),
                tree_id: 8100,
                slot: 1,
            },
        );
        data.runes.insert(
            8139,
            RuneInfo {
                name: "Grisly Mementos".to_string(),
                tree_id: 8100,
                slot: 2,
            },
        );
        data.runes.insert(
            8141,
            RuneInfo {
                name: "Deep Ward".to_string(),
                tree_id: 8100,
                slot: 3,
            },
        );
        data.runes.insert(
            8226,
            RuneInfo {
                name: "Manaflow Band".to_string(),
                tree_id: 8200,
                slot: 1,
            },
        );
        data.runes.insert(
            8237,
            RuneInfo {
                name: "Scorch".to_string(),
                tree_id: 8200,
                slot: 3,
            },
        );
        data.trees.insert(8100, "Domination".to_string());
        data.trees.insert(8200, "Sorcery".to_string());
        data.champions.insert("ahri".to_string(), 103);
        data.champion_ids.insert(103, "Ahri".to_string());
        data
    }

    fn overview_fixture() -> Value {
        json!({
            "12": {
                "17": {
                    "5": [[
                        [10, 6, 8100, 8200, [8112, 8106, 8139, 8141, 8226, 8237]],
                        [10, 6, [4, 14]],
                        [10, 6, [2003, 2003]],
                        [10, 6, [3118, 3020, 6655]],
                        [10, 6, ["Q", "E", "W", "E", "E", "R", "E", "Q", "Q", "W", "R", "Q", "Q", "W", "W", "R", "W", "E"], "EQW"],
                        [
                            [[3157, 5, 6], [3041, 3, 4]],
                            [[3089, 4, 5], [3165, 2, 3]],
                            [[3135, 1, 1]],
                            [],
                            [],
                            []
                        ],
                        [6, 10],
                        false,
                        [6, 6, ["5008", "5008", "5011"]],
                        [],
                        [],
                        [],
                        [],
                        [750000.0]
                    ]]
                },
                "10": {
                    "4": [[
                        [2, 1, 8000, 8100, [8005, 8009, 8014, 8017, 8106, 8112]],
                        [2, 1, [4, 14]],
                        [2, 1, [2003]],
                        [2, 1, [3118]],
                        [2, 1, ["Q", "W", "E"], "QWE"],
                        [[], [], [], [], [], []],
                        [1, 2],
                        false,
                        [2, 1, ["5008", "5008", "5011"]],
                        [], [], [], [],
                        [700000.0]
                    ]]
                }
            }
        })
    }

    #[test]
    fn maps_u_gg_overview_into_a_baseline() {
        let data = patch_data();
        let client = UggClient::new().unwrap();
        let baseline = client
            .build_baseline(
                &overview_fixture(),
                "Ahri",
                103,
                "MID",
                "ranked",
                "16.23.1",
                &data,
            )
            .unwrap();

        assert_eq!(baseline.source, "u.gg");
        assert_eq!(
            baseline.source_url.as_deref(),
            Some("https://u.gg/lol/champions/ahri/build")
        );
        assert_eq!(
            baseline.starting_items,
            vec!["Health Potion", "Health Potion"]
        );
        assert_eq!(baseline.boots, vec!["Sorcerer's Shoes"]);
        assert!(
            !baseline
                .core_items
                .contains(&"Sorcerer's Shoes".to_string())
        );
        assert!(baseline.core_items.contains(&"Malignance".to_string()));
        assert_eq!(baseline.fourth_items[0].item, "Zhonya's Hourglass");
        assert_eq!(baseline.fifth_items[0].item, "Rabadon's Deathcap");
        assert_eq!(baseline.skill_order.first().map(String::as_str), Some("Q"));
        assert_eq!(baseline.skill_priority, vec!["E", "Q", "W"]);
        assert_eq!(baseline.runes.primary_page, "Domination");
        assert!(
            baseline
                .runes
                .primary_runes
                .contains(&"Electrocute".to_string())
        );
        assert_eq!(baseline.runes.secondary_page, "Sorcery");
        assert!(
            baseline
                .runes
                .secondary_runes
                .contains(&"Manaflow Band".to_string())
        );
        assert_eq!(
            baseline.runes.shards,
            vec!["Adaptive Force", "Adaptive Force", "Health Scaling"]
        );
        assert!((baseline.stats.win_rate - 0.6).abs() < f64::EPSILON);
        assert_eq!(baseline.stats.play, 10);
        assert_eq!(baseline.stats.pick_rate, 0.0);
        assert_eq!(baseline.stats.tier, 0);
    }

    #[test]
    fn infers_the_role_with_the_largest_sample() {
        let raw = overview_fixture();
        assert_eq!(
            UggClient::infer_role(&raw, "ranked").as_deref(),
            Some("MID")
        );
        assert_eq!(UggClient::infer_role(&raw, "aram").as_deref(), Some("ARAM"));
    }

    #[test]
    fn patch_and_mode_mapping() {
        assert_eq!(UggClient::patch_key("16.23.1"), "16_23");
        assert_eq!(UggClient::patch_key("16.23"), "16_23");
        assert_eq!(UggClient::supported_mode("ranked"), Some("ranked_solo_5x5"));
        assert_eq!(UggClient::supported_mode("aram"), Some("normal_aram"));
        assert_eq!(UggClient::supported_mode("urf"), None);
    }

    #[test]
    #[ignore = "hits the live u.gg stats endpoint"]
    fn live_ugg_overview_smoke() {
        let client = UggClient::new().unwrap();
        let raw = tauri::async_runtime::block_on(client.overview(103, "ranked", "16.23.1"))
            .expect("u.gg overview request");
        assert!(UggClient::infer_role(&raw, "ranked").is_some());
    }
}
