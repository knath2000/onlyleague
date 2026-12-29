use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMember {
    pub cell_id: i64,
    pub champion_id: i64,
    pub champion: Option<String>,
    pub position: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChampSelectState {
    pub my_cell_id: i64,
    pub my_champion_id: i64,
    pub my_champion: Option<String>,
    pub my_role: String,
    pub my_spells: Vec<i64>,
    pub allies: Vec<TeamMember>,
    pub enemies: Vec<TeamMember>,
    pub bans: Vec<i64>,
    pub is_locked_in: bool,
}

/// Convert a raw LCU champ-select session into the app's domain model.
pub fn parse(value: &Value, champions: &HashMap<i64, String>) -> Option<ChampSelectState> {
    let my_cell_id = value.get("localPlayerCellId")?.as_i64()?;
    let my_team = value
        .get("myTeam")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let me = my_team
        .iter()
        .find(|member| member.get("cellId").and_then(Value::as_i64) == Some(my_cell_id));

    let my_champion_id = me
        .and_then(|member| member.get("championId"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let assigned_position = me
        .and_then(|member| member.get("assignedPosition"))
        .and_then(Value::as_str)
        .unwrap_or("");

    let actions = value.get("actions");
    let is_locked_in = my_champion_id != 0
        && (!has_pick_action(actions, my_cell_id) || pick_completed(actions, my_cell_id));

    Some(ChampSelectState {
        my_cell_id,
        my_champion_id,
        my_champion: champions.get(&my_champion_id).cloned(),
        my_role: role_for(assigned_position).to_string(),
        my_spells: me.map(spells).unwrap_or_default(),
        allies: my_team
            .iter()
            .filter_map(|member| parse_member(member, champions))
            .collect(),
        enemies: value
            .get("theirTeam")
            .and_then(Value::as_array)
            .map(|team| {
                team.iter()
                    .filter_map(|member| parse_member(member, champions))
                    .collect()
            })
            .unwrap_or_default(),
        bans: parse_bans(value.get("bans")),
        is_locked_in,
    })
}

fn parse_member(member: &Value, champions: &HashMap<i64, String>) -> Option<TeamMember> {
    let cell_id = member.get("cellId").and_then(Value::as_i64)?;
    let champion_id = member
        .get("championId")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    Some(TeamMember {
        cell_id,
        champion_id,
        champion: champions.get(&champion_id).cloned(),
        position: role_for(
            member
                .get("assignedPosition")
                .and_then(Value::as_str)
                .unwrap_or(""),
        )
        .to_string(),
    })
}

fn spells(member: &Value) -> Vec<i64> {
    ["spell1Id", "spell2Id"]
        .iter()
        .filter_map(|key| member.get(*key).and_then(Value::as_i64))
        .filter(|id| *id != 0)
        .collect()
}

fn parse_bans(value: Option<&Value>) -> Vec<i64> {
    match value {
        Some(Value::Array(bans)) => bans.iter().filter_map(Value::as_i64).collect(),
        Some(Value::Object(bans)) => {
            let mut ids = Vec::new();
            for key in ["myTeamBans", "theirTeamBans"] {
                if let Some(list) = bans.get(key).and_then(Value::as_array) {
                    ids.extend(list.iter().filter_map(Value::as_i64));
                }
            }
            ids
        }
        _ => Vec::new(),
    }
}

fn flatten_actions(actions: Option<&Value>) -> Vec<&Value> {
    actions
        .and_then(Value::as_array)
        .map(|groups| {
            groups
                .iter()
                .filter_map(Value::as_array)
                .flatten()
                .collect()
        })
        .unwrap_or_default()
}

fn has_pick_action(actions: Option<&Value>, cell_id: i64) -> bool {
    flatten_actions(actions).into_iter().any(|action| {
        action.get("actorCellId").and_then(Value::as_i64) == Some(cell_id)
            && action.get("type").and_then(Value::as_str) == Some("pick")
    })
}

fn pick_completed(actions: Option<&Value>, cell_id: i64) -> bool {
    flatten_actions(actions).into_iter().any(|action| {
        action.get("actorCellId").and_then(Value::as_i64) == Some(cell_id)
            && action.get("type").and_then(Value::as_str) == Some("pick")
            && action.get("completed").and_then(Value::as_bool) == Some(true)
            && action
                .get("championId")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                != 0
    })
}

pub fn role_for(position: &str) -> &'static str {
    match position {
        "top" => "TOP",
        "jungle" => "JUNGLE",
        "middle" => "MID",
        "bottom" => "ADC",
        "utility" => "SUPPORT",
        _ => "FILL",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn parses_the_mock_session() {
        let value: Value = serde_json::from_str(crate::mock::MOCK_SESSION).unwrap();
        let state = parse(&value, &champions()).unwrap();

        assert_eq!(state.my_cell_id, 2);
        assert_eq!(state.my_champion_id, 103);
        assert_eq!(state.my_champion.as_deref(), Some("Ahri"));
        assert_eq!(state.my_role, "MID");
        assert!(state.is_locked_in);
        assert_eq!(state.my_spells, vec![4, 14]);
        assert_eq!(state.allies.len(), 5);
        assert_eq!(state.enemies.len(), 5);
        assert_eq!(state.bans, vec![24, 90, 99, 17]);
        assert_eq!(state.allies[0].champion.as_deref(), Some("Darius"));
        assert_eq!(state.enemies[1].champion.as_deref(), Some("Lee Sin"));
    }

    #[test]
    fn maps_all_roles() {
        assert_eq!(role_for("top"), "TOP");
        assert_eq!(role_for("jungle"), "JUNGLE");
        assert_eq!(role_for("middle"), "MID");
        assert_eq!(role_for("bottom"), "ADC");
        assert_eq!(role_for("utility"), "SUPPORT");
        assert_eq!(role_for(""), "FILL");
    }

    #[test]
    fn hover_is_not_locked_in() {
        let mut value: Value = serde_json::from_str(crate::mock::MOCK_SESSION).unwrap();
        value["actions"][0][0]["completed"] = Value::Bool(false);
        let state = parse(&value, &champions()).unwrap();
        assert!(!state.is_locked_in);
    }

    #[test]
    fn bans_accept_an_array_too() {
        let mut value: Value = serde_json::from_str(crate::mock::MOCK_SESSION).unwrap();
        value["bans"] = serde_json::json!([5, 6, 7]);
        let state = parse(&value, &champions()).unwrap();
        assert_eq!(state.bans, vec![5, 6, 7]);
    }
}
