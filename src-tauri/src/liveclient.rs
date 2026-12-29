use crate::lcu::champselect::ChampSelectState;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveItem {
    pub item_id: i64,
    pub name: String,
    pub count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePlayer {
    pub summoner_name: String,
    pub champion_name: String,
    pub team: String,
    pub position: String,
    pub level: i64,
    pub kills: i64,
    pub deaths: i64,
    pub assists: i64,
    pub creep_score: i64,
    pub ward_score: i64,
    pub is_dead: bool,
    pub respawn_timer: f64,
    pub items: Vec<LiveItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamObjectives {
    pub towers: i64,
    pub inhibs: i64,
    pub dragons: i64,
    pub barons: i64,
    pub heralds: i64,
    pub aces: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Objectives {
    pub my_team: TeamObjectives,
    pub enemy_team: TeamObjectives,
    pub dragon_types: Vec<String>,
    pub first_blood: String,
    pub first_tower: String,
    pub recent_events: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InGameState {
    pub game_mode: String,
    pub game_time: f64,
    pub my_champion: String,
    pub my_level: i64,
    pub my_gold: f64,
    pub my_items: Vec<LiveItem>,
    pub my_role: String,
    pub my_kills: i64,
    pub my_deaths: i64,
    pub my_assists: i64,
    pub my_cs: i64,
    pub my_wards: i64,
    pub objectives: Objectives,
    pub allies: Vec<LivePlayer>,
    pub enemies: Vec<LivePlayer>,
}

pub struct LiveClient {
    http: reqwest::Client,
}

impl LiveClient {
    pub fn new() -> Result<Self, String> {
        let http = reqwest::Client::builder()
            // The Live Client Data API uses a self-signed certificate on localhost.
            .danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self { http })
    }

    pub async fn all_game_data(&self) -> Result<Value, String> {
        let response = self
            .http
            .get("https://127.0.0.1:2999/liveclientdata/allgamedata")
            .send()
            .await
            .map_err(|error| error.to_string())?;
        if !response.status().is_success() {
            return Err(format!("live client returned {}", response.status()));
        }
        response
            .json::<Value>()
            .await
            .map_err(|error| error.to_string())
    }
}

/// Parse `allgamedata` and merge it with the archived draft so roles survive.
pub fn parse(value: &Value, draft: Option<&ChampSelectState>) -> Option<InGameState> {
    let active = value.get("activePlayer")?;
    let all_players = value.get("allPlayers")?.as_array()?;
    let game = value.get("gameData");

    let my_name = active
        .get("summonerName")
        .and_then(Value::as_str)
        .unwrap_or("");
    let my_riot = active.get("riotId").and_then(Value::as_str).unwrap_or("");
    // `activePlayer` does not include championName/items in the real API; those live in
    // `allPlayers`. Keep these as fallbacks for other API shapes.
    let active_champion = active
        .get("championName")
        .and_then(Value::as_str)
        .unwrap_or("");

    let me = all_players.iter().find(|player| {
        let name = player
            .get("summonerName")
            .and_then(Value::as_str)
            .unwrap_or("");
        let riot = player.get("riotId").and_then(Value::as_str).unwrap_or("");
        (!my_name.is_empty() && name == my_name)
            || (!my_riot.is_empty() && riot == my_riot)
            || (!active_champion.is_empty()
                && player.get("championName").and_then(Value::as_str) == Some(active_champion))
    });

    let my_champion = me
        .and_then(|player| player.get("championName"))
        .and_then(Value::as_str)
        .unwrap_or(active_champion);

    let my_team = me
        .and_then(|player| player.get("team"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let roles = draft_roles(draft);

    let mut allies = Vec::new();
    let mut enemies = Vec::new();
    for player in all_players {
        let team = player.get("team").and_then(Value::as_str).unwrap_or("");
        let parsed = parse_player(player, &roles);
        if team == my_team {
            allies.push(parsed);
        } else {
            enemies.push(parsed);
        }
    }

    let my_role = me
        .and_then(|player| player.get("position"))
        .and_then(Value::as_str)
        .filter(|position| !position.is_empty())
        .map(role_label)
        .or_else(|| roles.get(my_champion).cloned())
        .unwrap_or_else(|| "FILL".to_string());

    let game_time = game
        .and_then(|data| data.get("gameTime"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let scores = me.and_then(|player| player.get("scores"));

    Some(InGameState {
        game_mode: game
            .and_then(|data| data.get("gameMode"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        game_time,
        my_champion: my_champion.to_string(),
        my_level: me
            .and_then(|player| player.get("level").and_then(Value::as_i64))
            .or_else(|| active.get("level").and_then(Value::as_i64))
            .unwrap_or(0),
        my_gold: active
            .get("currentGold")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        my_items: me
            .map(|player| parse_items(player.get("items")))
            .unwrap_or_else(|| parse_items(active.get("items"))),
        my_role,
        my_kills: score(scores, "kills"),
        my_deaths: score(scores, "deaths"),
        my_assists: score(scores, "assists"),
        my_cs: score(scores, "creepScore"),
        my_wards: score(scores, "wardScore"),
        objectives: parse_objectives(value.get("events"), all_players, my_team, game_time),
        allies,
        enemies,
    })
}

fn score(scores: Option<&Value>, key: &str) -> i64 {
    scores
        .and_then(|value| value.get(key))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn draft_roles(draft: Option<&ChampSelectState>) -> HashMap<String, String> {
    let mut roles = HashMap::new();
    if let Some(draft) = draft {
        for member in draft.allies.iter().chain(draft.enemies.iter()) {
            if let Some(champion) = &member.champion
                && !champion.is_empty()
            {
                roles.insert(champion.clone(), member.position.clone());
            }
        }
    }
    roles
}

fn parse_player(player: &Value, roles: &HashMap<String, String>) -> LivePlayer {
    let champion = player
        .get("championName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let live_position = player.get("position").and_then(Value::as_str).unwrap_or("");

    let position = if live_position.is_empty() {
        roles.get(&champion).cloned().unwrap_or_default()
    } else {
        role_label(live_position)
    };

    let scores = player.get("scores");
    LivePlayer {
        summoner_name: player
            .get("summonerName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        champion_name: champion,
        team: player
            .get("team")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        position,
        level: player.get("level").and_then(Value::as_i64).unwrap_or(0),
        kills: score(scores, "kills"),
        deaths: score(scores, "deaths"),
        assists: score(scores, "assists"),
        creep_score: score(scores, "creepScore"),
        ward_score: score(scores, "wardScore"),
        is_dead: player
            .get("isDead")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        respawn_timer: player
            .get("respawnTimer")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        items: parse_items(player.get("items")),
    }
}

fn parse_items(value: Option<&Value>) -> Vec<LiveItem> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let item_id = item.get("itemID").and_then(Value::as_i64)?;
                    if item_id <= 0 {
                        return None;
                    }
                    Some(LiveItem {
                        item_id,
                        name: item
                            .get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        count: item.get("count").and_then(Value::as_i64).unwrap_or(1),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn role_label(position: &str) -> String {
    match position.to_ascii_lowercase().as_str() {
        "top" => "TOP",
        "jungle" => "JUNGLE",
        "middle" | "mid" => "MID",
        "bottom" | "adc" => "ADC",
        "utility" | "support" => "SUPPORT",
        _ => "FILL",
    }
    .to_string()
}

/// Parse the cumulative `events.Events[]` list into objectives and a recent activity log.
fn parse_objectives(
    events_root: Option<&Value>,
    all_players: &[Value],
    my_team: &str,
    game_time: f64,
) -> Objectives {
    let mut objectives = Objectives::default();
    let Some(events) = events_root
        .and_then(|root| root.get("Events"))
        .and_then(Value::as_array)
    else {
        return objectives;
    };

    let mut ordered: Vec<&Value> = events.iter().collect();
    ordered.sort_by(|a, b| {
        event_time(a)
            .partial_cmp(&event_time(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let team_of = |name: &str| -> Option<String> {
        all_players
            .iter()
            .find(|player| {
                player.get("summonerName").and_then(Value::as_str) == Some(name)
                    || player.get("riotId").and_then(Value::as_str) == Some(name)
            })
            .and_then(|player| player.get("team"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };

    let mut first_blood_taken = false;
    for event in &ordered {
        let name = event.get("EventName").and_then(Value::as_str).unwrap_or("");
        let killer = event
            .get("KillerName")
            .and_then(Value::as_str)
            .unwrap_or("");
        let team = team_of(killer).or_else(|| {
            // Minions and turrets are not players. Structures encode the team that lost them,
            // so credit the other side.
            event
                .get("TurretKilled")
                .or_else(|| event.get("InhibKilled"))
                .and_then(Value::as_str)
                .and_then(structure_destroyer)
                .map(str::to_string)
        });

        let side = team
            .as_deref()
            .filter(|team| !team.is_empty())
            .map(|team| team_side(team, my_team));

        match name {
            "ChampionKill" => {
                if !first_blood_taken {
                    objectives.first_blood = team.clone().unwrap_or_default();
                    first_blood_taken = true;
                }
            }
            "DragonKill" => {
                if let Some(side) = side {
                    objectives.team(side).dragons += 1;
                }
                if let Some(kind) = event.get("DragonType").and_then(Value::as_str)
                    && !kind.is_empty()
                {
                    objectives.dragon_types.push(kind.to_string());
                }
            }
            "BaronKill" => {
                if let Some(side) = side {
                    objectives.team(side).barons += 1;
                }
            }
            "HeraldKill" => {
                if let Some(side) = side {
                    objectives.team(side).heralds += 1;
                }
            }
            "TurretKilled" => {
                if let Some(side) = side {
                    objectives.team(side).towers += 1;
                }
                if objectives.first_tower.is_empty()
                    && let Some(team) = team.clone()
                {
                    objectives.first_tower = team;
                }
            }
            "InhibKilled" => {
                if let Some(side) = side {
                    objectives.team(side).inhibs += 1;
                }
            }
            "FirstBrick" => {
                if objectives.first_tower.is_empty()
                    && let Some(team) = team.clone()
                {
                    objectives.first_tower = team;
                }
            }
            "Ace" => {
                let acing = event
                    .get("AcingTeam")
                    .and_then(Value::as_str)
                    .filter(|team| !team.is_empty())
                    .map(str::to_string)
                    .or(team);
                if let Some(acing) = acing {
                    objectives.team(team_side(&acing, my_team)).aces += 1;
                }
            }
            _ => {}
        }
    }

    let cutoff = if game_time > 0.0 {
        game_time - 120.0
    } else {
        f64::NEG_INFINITY
    };
    objectives.recent_events = ordered
        .iter()
        .filter(|event| event_time(event) >= cutoff)
        .filter_map(|event| recent_event_text(event))
        .rev()
        .take(12)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    objectives
}

impl Objectives {
    fn team(&mut self, side: Side) -> &mut TeamObjectives {
        match side {
            Side::My => &mut self.my_team,
            Side::Enemy => &mut self.enemy_team,
        }
    }
}

#[derive(Clone, Copy)]
enum Side {
    My,
    Enemy,
}

fn team_side(team: &str, my_team: &str) -> Side {
    if team.eq_ignore_ascii_case(my_team) {
        Side::My
    } else {
        Side::Enemy
    }
}

/// The team that destroyed a structure such as `Turret_T1_L_03_A` (T1 is ORDER's own turret).
fn structure_destroyer(structure: &str) -> Option<&'static str> {
    let prefix = structure.split('_').nth(1)?;
    match prefix {
        "T1" => Some("CHAOS"),
        "T2" => Some("ORDER"),
        _ => None,
    }
}

fn event_time(event: &Value) -> f64 {
    event
        .get("EventTime")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
}

fn recent_event_text(event: &Value) -> Option<String> {
    let name = event.get("EventName").and_then(Value::as_str)?;
    let clock = format_time(event_time(event));
    let killer = event
        .get("KillerName")
        .and_then(Value::as_str)
        .unwrap_or("");
    let victim = event
        .get("VictimName")
        .and_then(Value::as_str)
        .unwrap_or("");
    let stolen = event
        .get("Stolen")
        .and_then(Value::as_str)
        .is_some_and(|value| value.eq_ignore_ascii_case("true"));

    let detail = match name {
        "ChampionKill" if !victim.is_empty() => format!("{killer} killed {victim}"),
        "DragonKill" => {
            let kind = event
                .get("DragonType")
                .and_then(Value::as_str)
                .unwrap_or("dragon");
            format!("{killer} secured {kind} dragon{}", steal_suffix(stolen))
        }
        "BaronKill" => format!("{killer} secured Baron{}", steal_suffix(stolen)),
        "HeraldKill" => format!("{killer} secured Herald{}", steal_suffix(stolen)),
        "TurretKilled" => {
            let structure = event
                .get("TurretKilled")
                .and_then(Value::as_str)
                .unwrap_or("turret");
            format!("{killer} destroyed {structure}")
        }
        "InhibKilled" => {
            let structure = event
                .get("InhibKilled")
                .and_then(Value::as_str)
                .unwrap_or("inhibitor");
            format!("{killer} destroyed {structure}")
        }
        "FirstBrick" => format!("{killer} took the first tower"),
        "Ace" => {
            let acing = event
                .get("AcingTeam")
                .and_then(Value::as_str)
                .unwrap_or("?");
            format!("{acing} aced the enemy team")
        }
        "Multikill" => {
            let streak = event.get("KillStreak").and_then(Value::as_i64).unwrap_or(0);
            format!("{killer} multikill x{streak}")
        }
        _ => return None,
    };
    Some(format!("{clock} {detail}"))
}

fn steal_suffix(stolen: bool) -> &'static str {
    if stolen { " (stolen)" } else { "" }
}

fn format_time(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn champions() -> HashMap<i64, String> {
        [
            (122, "Darius"),
            (254, "Vi"),
            (103, "Ahri"),
            (236, "Jhin"),
            (412, "Thresh"),
            (157, "Yasuo"),
            (64, "Lee Sin"),
            (238, "Zed"),
            (222, "Jinx"),
            (89, "Leona"),
        ]
        .into_iter()
        .map(|(id, name)| (id, name.to_string()))
        .collect()
    }

    #[test]
    fn parses_live_game_and_recovers_roles_from_draft() {
        let draft_value: Value = serde_json::from_str(crate::mock::MOCK_SESSION).unwrap();
        let draft = crate::lcu::champselect::parse(&draft_value, &champions()).unwrap();
        let live_value: Value = serde_json::from_str(crate::mock::MOCK_LIVE_GAME).unwrap();

        let state = parse(&live_value, Some(&draft)).unwrap();

        assert_eq!(state.my_champion, "Ahri");
        assert_eq!(state.my_role, "MID");
        assert_eq!(state.my_level, 9);
        assert!((state.game_time - 612.4).abs() < 1e-9);
        assert_eq!(state.my_items.len(), 3);
        assert_eq!(state.allies.len(), 5);
        assert_eq!(state.enemies.len(), 5);
        assert_eq!(state.my_kills, 4);
        assert_eq!(state.my_deaths, 2);
        assert_eq!(state.my_assists, 3);
        assert_eq!(state.my_cs, 132);
        assert_eq!(state.my_wards, 7);

        let yasuo = state
            .enemies
            .iter()
            .find(|player| player.champion_name == "Yasuo")
            .unwrap();
        assert_eq!(yasuo.position, "TOP");

        let zed = state
            .enemies
            .iter()
            .find(|player| player.champion_name == "Zed")
            .unwrap();
        assert_eq!(zed.position, "MID");
        assert!(zed.is_dead);
    }

    #[test]
    fn parses_objectives_and_event_team_attribution() {
        let live_value: Value = serde_json::from_str(crate::mock::MOCK_LIVE_GAME).unwrap();
        let state = parse(&live_value, None).unwrap();
        let objectives = &state.objectives;

        assert_eq!(objectives.my_team.towers, 1);
        assert_eq!(objectives.my_team.dragons, 1);
        assert_eq!(objectives.my_team.aces, 1);
        assert_eq!(objectives.enemy_team.towers, 0);
        assert_eq!(objectives.enemy_team.dragons, 1);
        assert_eq!(objectives.enemy_team.barons, 1);
        assert_eq!(objectives.first_blood, "ORDER");
        assert_eq!(objectives.first_tower, "ORDER");
        assert_eq!(objectives.dragon_types, vec!["Fire", "Earth"]);
        assert!(
            objectives
                .recent_events
                .iter()
                .any(|event| event.contains("Baron") && event.contains("stolen"))
        );
    }

    #[test]
    fn handles_stolen_as_a_string_and_structure_prefixes() {
        let value: Value = serde_json::from_str(
            r#"{
              "activePlayer": { "summonerName": "Me", "currentGold": 500 },
              "allPlayers": [
                { "summonerName": "Me", "championName": "Ahri", "team": "ORDER", "level": 5,
                  "scores": { "kills": 1, "deaths": 0, "assists": 0, "creepScore": 40, "wardScore": 2 } }
              ],
              "events": { "Events": [
                { "EventID": 0, "EventName": "DragonKill", "EventTime": 100.0,
                  "DragonType": "Ocean", "Stolen": "True", "KillerName": "Me" },
                { "EventID": 1, "EventName": "TurretKilled", "EventTime": 200.0,
                  "TurretKilled": "Turret_T2_M_03_A", "KillerName": "Me" }
              ] },
              "gameData": { "gameMode": "CLASSIC", "gameTime": 220.0 }
            }"#,
        )
        .unwrap();

        let state = parse(&value, None).unwrap();
        assert_eq!(state.objectives.my_team.dragons, 1);
        assert_eq!(state.objectives.my_team.towers, 1);
        assert_eq!(state.objectives.first_tower, "ORDER");
    }

    #[test]
    fn structures_killed_by_minions_count_for_the_attackers() {
        let value: Value = serde_json::from_str(
            r#"{
              "activePlayer": { "summonerName": "Me" },
              "allPlayers": [{ "summonerName": "Me", "championName": "Ahri", "team": "ORDER" }],
              "events": { "Events": [
                { "EventName": "TurretKilled", "EventTime": 100.0,
                  "TurretKilled": "Turret_T1_C_05_A", "KillerName": "Minion_T200L1S01N0001" },
                { "EventName": "InhibKilled", "EventTime": 200.0,
                  "InhibKilled": "Barracks_T2_L1", "KillerName": "Minion_T100L1S01N0001" }
              ] },
              "gameData": { "gameMode": "CLASSIC", "gameTime": 220.0 }
            }"#,
        )
        .unwrap();

        let objectives = parse(&value, None).unwrap().objectives;
        assert_eq!(objectives.enemy_team.towers, 1);
        assert_eq!(objectives.my_team.towers, 0);
        assert_eq!(objectives.first_tower, "CHAOS");
        assert_eq!(objectives.my_team.inhibs, 1);
        assert_eq!(objectives.enemy_team.inhibs, 0);
    }
}
