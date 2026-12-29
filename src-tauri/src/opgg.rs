mod dsl;

use crate::baseline::{BaselineStats, ItemPick, MetaBaseline, RunePage};
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "https://mcp-api.op.gg/mcp";
const APP_NAME: &str = "OnlyLeague/0.1.0";
const PROTOCOL_VERSION: &str = "2025-06-18";

/// Client for OP.GG's remote MCP server. A fresh session is opened per tool call, which is
/// cheap (one lock-in per game) and avoids stale session ids.
pub struct OpggClient {
    http: reqwest::Client,
}

impl OpggClient {
    pub fn new() -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self { http })
    }

    pub async fn champion_analysis(
        &self,
        champion: &str,
        role: &str,
        game_mode: &str,
        patch: &str,
    ) -> Result<MetaBaseline, String> {
        let fields = [
            "champion",
            "position",
            "data.starter_items.{ids[],ids_names[],pick_rate}",
            "data.boots.{ids[],ids_names[],pick_rate}",
            "data.core_items.{ids[],ids_names[],pick_rate}",
            "data.fourth_items[].{ids[],ids_names[],pick_rate}",
            "data.fifth_items[].{ids[],ids_names[],pick_rate}",
            "data.skills.{order[]}",
            "data.skill_masteries.builds[].{order[]}",
            "data.runes.{primary_page_name,primary_rune_names[],secondary_page_name,\
             secondary_rune_names[],stat_mod_names[]}",
            "data.summary.average_stats.{win_rate,pick_rate,ban_rate,kda,tier,rank,play}",
        ];

        let arguments = json!({
            "champion": champion_slug(champion),
            "position": role_to_opgg(role),
            "game_mode": game_mode,
            "lang": "en_US",
            "client_app": APP_NAME,
            "desired_output_fields": fields,
        });

        let (text, source_url) = self
            .call_tool("lol_get_champion_analysis", arguments)
            .await?;
        let parsed = dsl::parse(&text).map_err(|error| format!("OP.GG parse error: {error}"))?;
        let mut baseline = build_baseline(&parsed, champion, role, game_mode)?;
        baseline.patch = patch.to_string();
        baseline.source_url = source_url;
        baseline.fetched_at = crate::cache::now_secs();
        Ok(baseline)
    }

    /// When a mode has no assigned lane (Practice Tool / Blind / Quickplay), ask OP.GG for
    /// the champion's most-played position and return it uppercase (e.g. "MID").
    pub async fn primary_position(
        &self,
        champion: &str,
        game_mode: &str,
    ) -> Result<Option<String>, String> {
        let fields = [
            "champion",
            "position",
            "data.summary.positions[].{name,stats.play,stats.role_rate,stats.win_rate}",
        ];
        let arguments = json!({
            "champion": champion_slug(champion),
            "position": "mid",
            "game_mode": game_mode,
            "lang": "en_US",
            "client_app": APP_NAME,
            "desired_output_fields": fields,
        });

        let (text, _) = self
            .call_tool("lol_get_champion_analysis", arguments)
            .await?;
        let parsed = dsl::parse(&text).map_err(|error| format!("OP.GG parse error: {error}"))?;
        Ok(pick_primary_position(&parsed))
    }

    async fn call_tool(
        &self,
        name: &str,
        arguments: Value,
    ) -> Result<(String, Option<String>), String> {
        let mut last_error = String::from("OP.GG request failed");
        for _ in 0..2 {
            let session = match self.initialize().await {
                Ok(session) => session,
                Err(error) => {
                    last_error = error;
                    continue;
                }
            };
            let _ = self.notify_initialized(&session).await;

            let body = json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": name, "arguments": arguments },
            });

            match self.post_json(&session, &body).await {
                Ok(value) => {
                    if let Some(error) = value.get("error") {
                        last_error = serde_json::to_string(error).unwrap_or_default();
                        continue;
                    }
                    let Some(result) = value.get("result") else {
                        last_error = "missing MCP result".to_string();
                        continue;
                    };
                    let mut text = String::new();
                    let mut source_url = None;
                    if let Some(content) = result.get("content").and_then(Value::as_array) {
                        for item in content {
                            if let Some(piece) = item.get("text").and_then(Value::as_str) {
                                if piece.trim_start().starts_with("class ") {
                                    text.push_str(piece);
                                } else if let Some(index) = piece.find("http") {
                                    source_url = Some(piece[index..].trim().to_string());
                                } else {
                                    text.push_str(piece);
                                }
                            }
                        }
                    }
                    if text.is_empty() {
                        last_error = "empty OP.GG response".to_string();
                        continue;
                    }
                    return Ok((text, source_url));
                }
                Err(error) => last_error = error,
            }
        }
        Err(last_error)
    }

    async fn initialize(&self) -> Result<String, String> {
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "OnlyLeague", "version": "0.1.0" },
            },
        });

        let response = self
            .http
            .post(ENDPOINT)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(
                reqwest::header::ACCEPT,
                "application/json, text/event-stream",
            )
            .json(&body)
            .send()
            .await
            .map_err(|error| error.to_string())?;

        let status = response.status();
        let session = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let raw = response.text().await.map_err(|error| error.to_string())?;

        if !status.is_success() {
            return Err(format!("OP.GG initialize HTTP {status}"));
        }
        let value = parse_json_rpc(&raw)?;
        if let Some(error) = value.get("error") {
            return Err(serde_json::to_string(error).unwrap_or_default());
        }
        session.ok_or_else(|| "missing MCP session id".to_string())
    }

    async fn notify_initialized(&self, session: &str) -> Result<(), String> {
        let body = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let response = self.post_raw(session, &body).await?;
        if !response.status().is_success() {
            return Err(format!(
                "notifications/initialized returned {}",
                response.status()
            ));
        }
        Ok(())
    }

    async fn post_json(&self, session: &str, body: &Value) -> Result<Value, String> {
        let response = self.post_raw(session, body).await?;
        let status = response.status();
        let raw = response.text().await.map_err(|error| error.to_string())?;
        if !status.is_success() {
            return Err(format!("MCP HTTP {status}: {raw}"));
        }
        parse_json_rpc(&raw)
    }

    async fn post_raw(&self, session: &str, body: &Value) -> Result<reqwest::Response, String> {
        self.http
            .post(ENDPOINT)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(
                reqwest::header::ACCEPT,
                "application/json, text/event-stream",
            )
            .header("mcp-session-id", session)
            .json(body)
            .send()
            .await
            .map_err(|error| error.to_string())
    }
}

fn parse_json_rpc(raw: &str) -> Result<Value, String> {
    if let Ok(value) = serde_json::from_str::<Value>(raw) {
        return Ok(value);
    }
    for line in raw.lines() {
        let line = line.trim();
        if let Some(data) = line.strip_prefix("data:")
            && let Ok(value) = serde_json::from_str::<Value>(data.trim())
        {
            return Ok(value);
        }
    }
    Err("invalid JSON-RPC response".to_string())
}

/// UPPER_SNAKE_CASE expected by OP.GG, e.g. "Lee Sin" -> "LEE_SIN", "Kai'Sa" -> "KAI_SA".
pub fn champion_slug(name: &str) -> String {
    let mut out = String::new();
    let mut separator = false;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            out.push(character.to_ascii_uppercase());
            separator = false;
        } else if !separator && !out.is_empty() {
            out.push('_');
            separator = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

pub fn role_to_opgg(role: &str) -> &'static str {
    match role {
        "TOP" => "top",
        "JUNGLE" => "jungle",
        "ADC" => "adc",
        "SUPPORT" => "support",
        _ => "mid",
    }
}

pub fn game_mode_for_queue(queue_id: Option<i64>) -> &'static str {
    match queue_id {
        Some(440) => "flex",
        Some(450) => "aram",
        Some(900) | Some(1900) => "urf",
        Some(1300) => "nexus_blitz",
        _ => "ranked",
    }
}

fn build_baseline(
    value: &Value,
    champion: &str,
    role: &str,
    game_mode: &str,
) -> Result<MetaBaseline, String> {
    let data = value.get("data").ok_or("OP.GG response has no data")?;

    let runes = &data["runes"];
    let skills = strings(&data["skills"]["order"]);
    let stats = &data["summary"]["average_stats"];

    Ok(MetaBaseline {
        champion: champion.to_string(),
        position: role.to_string(),
        position_source: "assigned".to_string(),
        patch: String::new(),
        game_mode: game_mode.to_string(),
        starting_items: names(&data["starter_items"]),
        boots: names(&data["boots"]),
        core_items: names(&data["core_items"]),
        fourth_items: picks(&data["fourth_items"]),
        fifth_items: picks(&data["fifth_items"]),
        skill_order: skills.clone(),
        skill_priority: skill_priority(&skills),
        runes: RunePage {
            primary_page: string_or_empty(&runes["primary_page_name"]),
            primary_runes: strings(&runes["primary_rune_names"]),
            secondary_page: string_or_empty(&runes["secondary_page_name"]),
            secondary_runes: strings(&runes["secondary_rune_names"]),
            shards: strings(&runes["stat_mod_names"]),
        },
        stats: BaselineStats {
            win_rate: number_or(&stats["win_rate"], 0.0),
            pick_rate: number_or(&stats["pick_rate"], 0.0),
            ban_rate: number_or(&stats["ban_rate"], 0.0),
            kda: number_or(&stats["kda"], 0.0),
            tier: number_or(&stats["tier"], 0.0) as i64,
            rank: number_or(&stats["rank"], 0.0) as i64,
            play: number_or(&stats["play"], 0.0) as i64,
        },
        source: "OP.GG".to_string(),
        source_url: None,
        fetched_at: 0,
    })
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn names(value: &Value) -> Vec<String> {
    strings(&value["ids_names"])
}

fn picks(value: &Value) -> Vec<ItemPick> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let name = strings(&item["ids_names"]).join(" + ");
                    if name.is_empty() {
                        None
                    } else {
                        Some(ItemPick {
                            item: name,
                            pick_rate: number_or(&item["pick_rate"], 0.0),
                        })
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn number_or(value: &Value, fallback: f64) -> f64 {
    value.as_f64().unwrap_or(fallback)
}

fn string_or_empty(value: &Value) -> String {
    value.as_str().unwrap_or("").to_string()
}

fn skill_priority(order: &[String]) -> Vec<String> {
    let mut counts: Vec<(String, usize, usize)> = Vec::new();
    for (index, skill) in order.iter().enumerate() {
        if skill == "R" {
            continue;
        }
        if let Some(entry) = counts.iter_mut().find(|(name, _, _)| name == skill) {
            entry.1 += 1;
        } else {
            counts.push((skill.clone(), 1, index));
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
    counts.into_iter().map(|(name, _, _)| name).collect()
}

fn pick_primary_position(value: &Value) -> Option<String> {
    let positions = value
        .get("data")?
        .get("summary")?
        .get("positions")?
        .as_array()?;

    let mut best: Option<(String, f64, f64, f64)> = None;
    for position in positions {
        let Some(name) = position.get("name").and_then(Value::as_str) else {
            continue;
        };
        let stats = position.get("stats");
        let play = stats
            .and_then(|value| value.get("play"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let role_rate = stats
            .and_then(|value| value.get("role_rate"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let win_rate = stats
            .and_then(|value| value.get("win_rate"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);

        let better = match &best {
            None => true,
            Some((_, best_play, best_role, best_win)) => {
                (play, role_rate, win_rate) > (*best_play, *best_role, *best_win)
            }
        };
        if better {
            best = Some((name.to_uppercase(), play, role_rate, win_rate));
        }
    }

    best.map(|(name, _, _, _)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AHRI_SAMPLE: &str = r#"class LolGetChampionAnalysis: champion,position,data
class Data: summary,core_items,boots,starter_items,fourth_items,fifth_items,runes,skills,skill_masteries
class Summary: average_stats
class AverageStats: play,win_rate,pick_rate,ban_rate,kda,tier,rank
class CoreItems: ids,ids_names,play,win,pick_rate
class Runes: id,primary_page_id,primary_page_name,primary_rune_ids,primary_rune_names,secondary_page_id,secondary_page_name,secondary_rune_ids,secondary_rune_names,stat_mod_ids,stat_mod_names,play,win,pick_rate
class Skills: order,play,win,pick_rate
class SkillMasteries: builds

LolGetChampionAnalysis("AHRI","MID",Data(Summary(AverageStats(406022,0.51,0.12,0.04,2.55,1,1)),CoreItems([3118,4645,3157],["Malignance","Shadowflame","Zhonya's Hourglass"],30106,15933,0.13),CoreItems([3020],["Sorcerer's Shoes"],213296,111115,0.58),CoreItems([1056,2003,2003],["Doran's Ring","Health Potion","Health Potion"],372331,191548,0.99),[CoreItems([3089],["Rabadon's Deathcap"],26846,15589,0.33),CoreItems([3157],["Zhonya's Hourglass"],20416,12184,0.25),CoreItems([3041],["Mejai's Soulstealer"],6738,5333,0.08)],[CoreItems([3089],["Rabadon's Deathcap"],4456,2789,0.21),CoreItems([3135],["Void Staff"],3412,1901,0.16),CoreItems([3157],["Zhonya's Hourglass"],3144,1920,0.15)],Runes(8112,8100,"Domination",[8112,8139,8140,8106],["Electrocute","Taste of Blood","Grisly Mementos","Ultimate Hunter"],8200,"Sorcery",[8210,8226],["Transcendence","Manaflow Band"],[5005,5008,5001],[5005,5008,5001],183344,93091,0.48),Skills(["W","Q","E","Q","Q","R","Q","W","Q","W","R","W","W","E","E"],154747,90018,0.6),SkillMasteries([Skills(["W","Q","E","Q","Q","R","Q","W","Q","W","R","W","W","E","E"],154747,90018,0.64)])))"#;

    #[test]
    fn normalizes_champion_slugs() {
        assert_eq!(champion_slug("Ahri"), "AHRI");
        assert_eq!(champion_slug("Lee Sin"), "LEE_SIN");
        assert_eq!(champion_slug("Kai'Sa"), "KAI_SA");
        assert_eq!(champion_slug("Dr. Mundo"), "DR_MUNDO");
        assert_eq!(champion_slug("Nunu & Willump"), "NUNU_WILLUMP");
        assert_eq!(champion_slug("K'Sante"), "K_SANTE");
    }

    #[test]
    fn picks_the_most_played_position() {
        let sample = r#"class LolGetChampionAnalysis: champion,position,data
class Data: summary
class Summary: positions
class Position: name,stats
class Stats: play,role_rate,win_rate

LolGetChampionAnalysis("PANTH","MID",Data(Summary([Position("TOP",Stats(1000,0.4,0.5)),Position("JUNGLE",Stats(5000,0.45,0.52)),Position("MID",Stats(2000,0.1,0.5))])))"#;
        let value = dsl::parse(sample).unwrap();
        assert_eq!(pick_primary_position(&value), Some("JUNGLE".to_string()));
    }

    #[test]
    fn aram_uses_the_mid_request_with_aram_mode() {
        assert_eq!(role_to_opgg("ARAM"), "mid");
        assert_eq!(game_mode_for_queue(Some(450)), "aram");
    }

    #[test]
    fn builds_a_baseline_from_opgg_sample() {
        let value = dsl::parse(AHRI_SAMPLE).unwrap();
        let baseline = build_baseline(&value, "Ahri", "MID", "ranked").unwrap();

        assert_eq!(baseline.champion, "Ahri");
        assert_eq!(baseline.position, "MID");
        assert_eq!(
            baseline.core_items,
            vec!["Malignance", "Shadowflame", "Zhonya's Hourglass"]
        );
        assert_eq!(baseline.boots, vec!["Sorcerer's Shoes"]);
        assert_eq!(baseline.starting_items.len(), 3);
        assert_eq!(baseline.runes.primary_page, "Domination");
        assert_eq!(baseline.runes.primary_runes[0], "Electrocute");
        assert_eq!(baseline.runes.secondary_page, "Sorcery");
        assert_eq!(baseline.skill_priority, vec!["W", "Q", "E"]);
        assert_eq!(baseline.fourth_items[0].item, "Rabadon's Deathcap");
        assert!((baseline.stats.win_rate - 0.51).abs() < 1e-9);
    }

    #[test]
    #[ignore = "hits the live OP.GG MCP endpoint"]
    fn live_opgg_smoke() {
        let baseline = tauri::async_runtime::block_on(async {
            let client = OpggClient::new()?;
            client
                .champion_analysis("Ahri", "MID", "ranked", "test-patch")
                .await
        })
        .unwrap();

        assert_eq!(baseline.champion, "Ahri");
        assert!(!baseline.core_items.is_empty());
        assert!(!baseline.skill_order.is_empty());
        assert!(!baseline.runes.primary_runes.is_empty());
        assert!(baseline.source_url.is_some());
    }

    #[test]
    #[ignore = "hits the live OP.GG MCP endpoint"]
    fn live_primary_position_smoke() {
        let position = tauri::async_runtime::block_on(async {
            let client = OpggClient::new()?;
            client.primary_position("Ahri", "ranked").await
        })
        .unwrap();
        assert_eq!(position.as_deref(), Some("MID"));
    }
}
