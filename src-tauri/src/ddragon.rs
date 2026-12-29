use crate::cache;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use tauri::AppHandle;

const BASE: &str = "https://ddragon.leagueoflegends.com";

#[derive(Debug, Clone)]
pub struct ItemInfo {
    pub name: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct RuneInfo {
    pub name: String,
    pub tree_id: i64,
    pub slot: usize,
}

/// Static patch data needed to turn u.gg's numeric IDs into display names.
#[derive(Debug, Clone, Default)]
pub struct PatchData {
    pub items: HashMap<i64, ItemInfo>,
    pub runes: HashMap<i64, RuneInfo>,
    pub trees: HashMap<i64, String>,
    /// Normalized champion name/id -> Data Dragon numeric key.
    pub champions: HashMap<String, i64>,
    /// Data Dragon numeric key -> canonical slug (e.g. 103 -> "Ahri").
    pub champion_ids: HashMap<i64, String>,
}

impl PatchData {
    pub fn champion_id(&self, name: &str) -> Option<i64> {
        self.champions.get(&normalize(name)).copied()
    }

    pub fn champion_slug(&self, id: i64) -> Option<&str> {
        self.champion_ids.get(&id).map(String::as_str)
    }

    pub fn item_name(&self, id: i64) -> Option<&str> {
        self.items.get(&id).map(|item| item.name.as_str())
    }

    pub fn is_boots(&self, id: i64) -> bool {
        self.items
            .get(&id)
            .is_some_and(|item| item.tags.iter().any(|tag| tag == "Boots"))
    }

    pub fn rune(&self, id: i64) -> Option<&RuneInfo> {
        self.runes.get(&id)
    }

    pub fn tree_name(&self, id: i64) -> Option<&str> {
        self.trees.get(&id).map(String::as_str)
    }
}

fn normalize(name: &str) -> String {
    name.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

pub struct Ddragon {
    http: reqwest::Client,
}

impl Ddragon {
    pub fn new() -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self { http })
    }

    pub async fn latest_version(&self) -> Result<String, String> {
        let versions: Vec<String> = self
            .http
            .get(format!("{BASE}/api/versions.json"))
            .send()
            .await
            .map_err(|error| error.to_string())?
            .error_for_status()
            .map_err(|error| error.to_string())?
            .json()
            .await
            .map_err(|error| error.to_string())?;
        versions
            .into_iter()
            .next()
            .ok_or_else(|| "Data Dragon returned no versions".to_string())
    }

    /// Ensures the champion/item/rune files for a patch exist in the cache.
    pub async fn ensure_patch(&self, app: &AppHandle, version: &str) -> Result<PathBuf, String> {
        let dir = cache::dir(app)?.join("ddragon").join(version);
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;

        for file in ["champion.json", "item.json", "runesReforged.json"] {
            let path = dir.join(file);
            if path.exists() {
                continue;
            }
            let url = format!("{BASE}/cdn/{version}/data/en_US/{file}");
            let raw = self
                .http
                .get(url)
                .send()
                .await
                .map_err(|error| error.to_string())?
                .error_for_status()
                .map_err(|error| error.to_string())?
                .text()
                .await
                .map_err(|error| error.to_string())?;
            std::fs::write(&path, raw).map_err(|error| error.to_string())?;
        }

        Ok(dir)
    }

    /// Loads the cached champion/item/rune files into lookup tables.
    pub async fn load_patch(&self, app: &AppHandle, version: &str) -> Result<PatchData, String> {
        let dir = self.ensure_patch(app, version).await?;
        let champions = read_json(&dir.join("champion.json"))?;
        let items = read_json(&dir.join("item.json"))?;
        let runes = read_json(&dir.join("runesReforged.json"))?;
        Ok(build_patch_data(&champions, &items, &runes))
    }
}

/// The shop of a patch as short text, from the files a baseline already downloaded. `None` for
/// modes with a shop of their own.
pub fn shop(app: &AppHandle, version: &str, game_mode: &str) -> Option<String> {
    let map = match game_mode.to_ascii_uppercase().as_str() {
        "ARAM" => "12",
        "RANKED" | "FLEX" | "CLASSIC" | "PRACTICETOOL" => "11",
        _ => return None,
    };
    let path = cache::dir(app)
        .ok()?
        .join("ddragon")
        .join(version)
        .join("item.json");
    let shop = shop_text(&read_json(&path).ok()?, map);
    (!shop.is_empty()).then_some(shop)
}

/// One line per item: name, full price and what it is built from.
fn shop_text(items: &Value, map: &str) -> String {
    let Some(entries) = items.get("data").and_then(Value::as_object) else {
        return String::new();
    };
    let mut lines: Vec<String> = entries
        .iter()
        // Longer ids are copies for special modes, with other prices.
        .filter(|(id, item)| {
            id.len() == 4 && item["maps"][map] == true && item["gold"]["purchasable"] == true
        })
        .filter_map(|(_, item)| {
            let name = item["name"].as_str()?;
            let price = item["gold"]["total"].as_i64().filter(|price| *price > 0)?;
            let parts: Vec<&str> = item["from"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| entries.get(id.as_str()?)?["name"].as_str())
                .collect();
            Some(if parts.is_empty() {
                format!("{name} {price}")
            } else {
                format!("{name} {price} = {}", parts.join(" + "))
            })
        })
        .collect();
    lines.sort();
    lines.dedup();
    lines.join("\n")
}

fn read_json(path: &std::path::Path) -> Result<Value, String> {
    let raw = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&raw).map_err(|error| error.to_string())
}

fn build_patch_data(champions: &Value, items: &Value, runes: &Value) -> PatchData {
    let mut data = PatchData::default();

    if let Some(entries) = champions.get("data").and_then(Value::as_object) {
        for (slug, entry) in entries {
            let Some(key) = entry
                .get("key")
                .and_then(Value::as_str)
                .and_then(|key| key.parse::<i64>().ok())
            else {
                continue;
            };
            let name = entry.get("name").and_then(Value::as_str).unwrap_or(slug);
            data.champions.insert(normalize(name), key);
            data.champions.insert(normalize(slug), key);
            data.champion_ids.insert(key, slug.clone());
        }
    }

    if let Some(entries) = items.get("data").and_then(Value::as_object) {
        for (id, entry) in entries {
            let Ok(id) = id.parse::<i64>() else {
                continue;
            };
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let tags = entry
                .get("tags")
                .and_then(Value::as_array)
                .map(|tags| {
                    tags.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            data.items.insert(id, ItemInfo { name, tags });
        }
    }

    if let Some(trees) = runes.as_array() {
        for tree in trees {
            let tree_id = tree.get("id").and_then(Value::as_i64).unwrap_or(0);
            let tree_name = tree
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            data.trees.insert(tree_id, tree_name);
            if let Some(slots) = tree.get("slots").and_then(Value::as_array) {
                for (slot, slot_data) in slots.iter().enumerate() {
                    if let Some(runes) = slot_data.get("runes").and_then(Value::as_array) {
                        for rune in runes {
                            let id = rune.get("id").and_then(Value::as_i64).unwrap_or(0);
                            let name = rune
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            data.runes.insert(
                                id,
                                RuneInfo {
                                    name,
                                    tree_id,
                                    slot,
                                },
                            );
                        }
                    }
                }
            }
        }
    }

    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_shop_lists_what_can_be_bought_on_the_map() {
        let item = |name: &str, total: i64, from: &[&str], purchasable: bool, map: &str| {
            json!({
                "name": name,
                "from": from,
                "gold": { "total": total, "purchasable": purchasable },
                "maps": { map: true }
            })
        };
        let items = json!({ "data": {
            "1028": item("Ruby Crystal", 400, &[], true, "11"),
            "3067": item("Kindlegem", 800, &["1028"], true, "11"),
            "3040": item("Seraph's Embrace", 2900, &[], false, "11"),
            "3112": item("Guardian's Orb", 950, &[], true, "12"),
            "323067": item("Kindlegem", 900, &["1028"], true, "11"),
        }});
        assert_eq!(
            shop_text(&items, "11"),
            "Kindlegem 800 = Ruby Crystal\nRuby Crystal 400"
        );
        assert_eq!(shop_text(&items, "12"), "Guardian's Orb 950");
    }
}
