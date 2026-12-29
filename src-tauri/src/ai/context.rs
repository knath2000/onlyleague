use crate::lcu::game::LcuState;
use crate::liveclient::{InGameState, LivePlayer};
use serde_json::{Value, json};

/// The game as the AI sees it when a question is asked.
pub struct Context {
    pub patch: String,
    /// First line of every prompt.
    pub patch_line: String,
    pub champion: String,
    pub role: String,
    pub game_mode: String,
    pub phase: String,
    pub enemies: Vec<String>,
    /// Everything known about the game, sent as JSON.
    pub state: Value,
}

/// Collect what the AI needs to know about the draft or the running game.
pub fn gather(lcu: &LcuState) -> Result<Context, String> {
    let champion = lcu
        .in_game
        .as_ref()
        .map(|game| game.my_champion.clone())
        .filter(|champion| !champion.is_empty())
        .or_else(|| {
            lcu.champ_select
                .as_ref()
                .and_then(|draft| draft.my_champion.clone())
        })
        .ok_or_else(|| "No champion locked in yet.".to_string())?;

    let role = lcu
        .in_game
        .as_ref()
        .map(|game| game.my_role.clone())
        .filter(|role| !role.is_empty() && role != "FILL")
        .or_else(|| {
            lcu.champ_select
                .as_ref()
                .map(|draft| draft.my_role.clone())
                .filter(|role| !role.is_empty() && role != "FILL")
        })
        .or_else(|| {
            lcu.baseline
                .as_ref()
                .map(|baseline| baseline.position.clone())
                .filter(|role| !role.is_empty())
        })
        .unwrap_or_else(|| "UNKNOWN".to_string());

    let game_mode = lcu
        .in_game
        .as_ref()
        .map(|game| game.game_mode.clone())
        .filter(|mode| !mode.is_empty())
        .unwrap_or_else(|| crate::opgg::game_mode_for_queue(lcu.queue_id).to_string());

    let (allies, enemies) = if let Some(game) = lcu.in_game.as_ref() {
        (
            game.allies
                .iter()
                .filter(|player| !player.champion_name.is_empty())
                .map(|player| player.champion_name.clone())
                .collect::<Vec<_>>(),
            game.enemies
                .iter()
                .filter(|player| !player.champion_name.is_empty())
                .map(|player| player.champion_name.clone())
                .collect::<Vec<_>>(),
        )
    } else if let Some(draft) = lcu.champ_select.as_ref() {
        (
            draft
                .allies
                .iter()
                .filter_map(|m| m.champion.clone())
                .collect(),
            draft
                .enemies
                .iter()
                .filter_map(|m| m.champion.clone())
                .collect(),
        )
    } else {
        (Vec::new(), Vec::new())
    };

    let baseline = lcu.baseline.clone();
    let in_game = lcu.in_game.clone();
    let baseline_patch = baseline
        .as_ref()
        .map(|baseline| baseline.patch.clone())
        .filter(|patch| !patch.is_empty());
    let patch = resolve_patch(lcu.patch.as_deref(), baseline_patch.as_deref());
    let baseline_label = baseline_patch
        .as_deref()
        .filter(|label| *label != patch.as_str());
    let patch_line = match baseline_label {
        Some(label) => format!("Current patch: {patch} (baseline label: {label})"),
        None => format!("Current patch: {patch}"),
    };
    let phase = lcu.phase.clone();

    let in_game_context = in_game.as_ref().map(game_context);
    let state = json!({
        "patch": patch.clone(),
        "gameMode": game_mode.clone(),
        "phase": phase.clone(),
        "champion": champion.clone(),
        "role": role.clone(),
        "allies": allies,
        "enemies": enemies.clone(),
        "baseline": baseline,
        "inGame": in_game_context,
    });

    Ok(Context {
        patch,
        patch_line,
        champion,
        role,
        game_mode,
        phase,
        enemies,
        state,
    })
}

fn game_context(game: &InGameState) -> Value {
    json!({
        "gameTime": game.game_time,
        "level": game.my_level,
        "gold": game.my_gold,
        "kda": {
            "kills": game.my_kills,
            "deaths": game.my_deaths,
            "assists": game.my_assists
        },
        "cs": game.my_cs,
        "wards": game.my_wards,
        "items": game.my_items.iter().map(|item| item.name.clone()).collect::<Vec<_>>(),
        "objectives": game.objectives,
        "allies": players_json(&game.allies),
        "enemies": players_json(&game.enemies)
    })
}

fn players_json(players: &[LivePlayer]) -> Vec<Value> {
    players
        .iter()
        .filter(|player| !player.champion_name.is_empty())
        .map(|player| {
            json!({
                "champion": player.champion_name,
                "position": player.position,
                "level": player.level,
                "kda": {
                    "kills": player.kills,
                    "deaths": player.deaths,
                    "assists": player.assists
                },
                "cs": player.creep_score,
                "wards": player.ward_score,
                "isDead": player.is_dead,
                "respawnTimer": player.respawn_timer,
                "items": player.items.iter().map(|item| json!({
                    "name": item.name,
                    "count": item.count
                })).collect::<Vec<_>>()
            })
        })
        .collect()
}

/// Resolve the patch used for the AI prompt. Prefer the live/Data Dragon patch, then the
/// baseline's patch, and finally "unknown" when neither is available.
fn resolve_patch(current: Option<&str>, baseline: Option<&str>) -> String {
    current
        .filter(|patch| !patch.is_empty() && *patch != "unknown")
        .or_else(|| baseline.filter(|patch| !patch.is_empty() && *patch != "unknown"))
        .unwrap_or("unknown")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lcu::game::GameEvent;
    use crate::mock::{MOCK_LIVE_GAME, MOCK_SESSION};

    #[test]
    fn context_follows_the_draft_and_then_the_live_game() {
        let mut lcu = LcuState::default();
        assert!(gather(&lcu).is_err());

        let champions = [
            json!({ "id": 103, "name": "Ahri" }),
            json!({ "id": 238, "name": "Zed" }),
        ];
        lcu.apply(GameEvent::Champions(&champions));
        lcu.apply(GameEvent::Queue(450));
        lcu.apply(GameEvent::Session(
            &serde_json::from_str(MOCK_SESSION).unwrap(),
        ));
        let draft = gather(&lcu).unwrap();
        assert_eq!(
            (draft.champion.as_str(), draft.role.as_str()),
            ("Ahri", "MID")
        );
        assert_eq!(draft.game_mode, "aram");
        assert_eq!(draft.enemies, ["Zed"]);
        assert!(draft.state["inGame"].is_null());

        lcu.apply(GameEvent::LiveData(
            &serde_json::from_str(MOCK_LIVE_GAME).unwrap(),
        ));
        let live = gather(&lcu).unwrap();
        assert_eq!(live.enemies.len(), 5);
        assert!(live.state["inGame"]["gold"].is_number());
    }

    #[test]
    fn patch_resolution_prefers_live_then_baseline_then_unknown() {
        assert_eq!(resolve_patch(Some("16.23.1"), Some("16.23")), "16.23.1");
        assert_eq!(resolve_patch(None, Some("16.23")), "16.23");
        assert_eq!(resolve_patch(Some("unknown"), Some("16.23")), "16.23");
        assert_eq!(resolve_patch(Some(""), Some("")), "unknown");
        assert_eq!(resolve_patch(None, None), "unknown");
    }
}
