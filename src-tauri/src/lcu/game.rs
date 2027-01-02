//! The rules for following a match from champ select to the end of the game. Everything here is
//! plain data in, data out: `state.rs` locks, applies an event and tells the panel.

use crate::baseline::{BaselineStatus, MetaBaseline};
use crate::lcu::champselect::{self, ChampSelectState};
use crate::lcu::client::Game;
use crate::liveclient::{self, InGameState};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;

/// A live clock this far behind the previous one means a different game.
const NEW_GAME_SECONDS: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionStatus {
    #[default]
    WaitingForClient,
    Connecting,
    Connected,
    Disconnected,
}

#[derive(Default)]
pub struct LcuState {
    pub connection: ConnectionStatus,
    pub phase: String,
    pub champ_select: Option<ChampSelectState>,
    pub champions: HashMap<i64, String>,
    pub in_game: Option<InGameState>,
    pub patch: Option<String>,
    pub queue_id: Option<i64>,
    pub baseline: Option<MetaBaseline>,
    /// The same pick according to OP.GG, when `baseline` is from u.gg.
    pub second_baseline: Option<MetaBaseline>,
    pub baseline_status: BaselineStatus,
    pub baseline_error: Option<String>,
    pub baseline_key: Option<String>,
    pub baseline_context: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub enum GameEvent<'a> {
    Connection(ConnectionStatus),
    Phase(&'a str),
    Patch(&'a str),
    Queue(i64),
    /// The client's champion list, used to turn ids into names.
    Champions(&'a [Value]),
    /// A raw champ-select session.
    Session(&'a Value),
    SessionEnded,
    /// Raw `allgamedata` from the Live Client Data API.
    LiveData(&'a Value),
    LiveDataCleared,
    ClientLost,
    MockEnded,
}

/// What the app has to do after an event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Change {
    /// The panel needs the new state.
    pub changed: bool,
    /// The conversation belongs to an earlier champion or game.
    pub reset_ai: bool,
}

impl Change {
    fn update(changed: bool) -> Self {
        Self {
            changed,
            reset_ai: false,
        }
    }

    fn reset(changed: bool) -> Self {
        Self {
            changed,
            reset_ai: changed,
        }
    }
}

/// Phases from the end of champ select until the game is over (ADR-012).
pub fn is_game_phase(phase: &str) -> bool {
    matches!(phase, "GameStart" | "InProgress" | "Reconnect")
}

/// Notices when a game is over. It outlives the connection, because the client may restart.
#[derive(Debug, Default)]
pub struct GameWatch {
    playing: Option<Game>,
}

impl GameWatch {
    /// Whether the client still has to be asked which game this is. Before the game runs it may
    /// still name the previous one.
    pub fn needs_game(&self, phase: &str) -> bool {
        matches!(phase, "InProgress" | "Reconnect") && self.playing.is_none()
    }

    pub fn started(&mut self, game: Game) {
        // Without a number there is nothing to look up later.
        self.playing = Some(game).filter(|game| game.number.is_some());
    }

    /// Returns the game once, when the client has moved on from it.
    pub fn ended(&mut self, phase: &str) -> Option<Game> {
        if is_game_phase(phase) {
            return None;
        }
        self.playing.take()
    }
}

/// Store `next` and return whether it is different.
fn replace<T: PartialEq>(slot: &mut T, next: T) -> bool {
    let changed = *slot != next;
    *slot = next;
    changed
}

impl LcuState {
    pub fn apply(&mut self, event: GameEvent) -> Change {
        match event {
            GameEvent::Connection(status) => Change::update(replace(&mut self.connection, status)),
            GameEvent::Phase(phase) => Change::update(replace(&mut self.phase, phase.to_string())),
            GameEvent::Patch(patch) => {
                Change::update(replace(&mut self.patch, Some(patch.to_string())))
            }
            GameEvent::Queue(id) => Change::update(replace(&mut self.queue_id, Some(id))),
            GameEvent::Champions(summary) => {
                self.name_champions(summary);
                Change::update(true)
            }
            GameEvent::Session(value) => self.follow_session(value),
            // The session disappears both when a game launches and when someone dodges, and the
            // event arrives before the phase changes, so keep the draft during `ChampSelect`
            // too. A dodge moves on to `Lobby` or `Matchmaking`, which clears it.
            GameEvent::SessionEnded => {
                let keep = self.phase == "ChampSelect" || is_game_phase(&self.phase);
                Change::reset(!keep && self.clear_draft())
            }
            GameEvent::LiveData(value) => self.follow_live_game(value),
            GameEvent::LiveDataCleared => Change::reset(self.in_game.take().is_some()),
            // The client may close itself during a game, so keep the draft then.
            GameEvent::ClientLost => {
                Change::reset(!is_game_phase(&self.phase) && self.clear_draft())
            }
            GameEvent::MockEnded => {
                *self = Self::default();
                Change::reset(true)
            }
        }
    }

    fn follow_session(&mut self, value: &Value) -> Change {
        // Not a usable session: leave the draft alone and let the phase decide its fate.
        let Some(next) = champselect::parse(value, &self.champions) else {
            return Change::default();
        };
        let previous = self.champ_select.as_ref().map(|draft| draft.my_champion_id);
        let reset_ai = previous != Some(next.my_champion_id);
        Change {
            changed: replace(&mut self.champ_select, Some(next)),
            reset_ai,
        }
    }

    fn follow_live_game(&mut self, value: &Value) -> Change {
        let next = liveclient::parse(value, self.champ_select.as_ref());
        let new_game = match (&self.in_game, &next) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(previous), Some(next)) => next.game_time + NEW_GAME_SECONDS < previous.game_time,
        };
        Change {
            changed: replace(&mut self.in_game, next),
            reset_ai: new_game,
        }
    }

    /// Forget the draft and everything derived from it. Returns whether anything changed.
    fn clear_draft(&mut self) -> bool {
        let had_draft = self.champ_select.take().is_some();
        let had_baseline = self.baseline.take().is_some()
            || self.baseline_status != BaselineStatus::Idle
            || self.baseline_key.is_some();
        self.second_baseline = None;
        self.baseline_status = BaselineStatus::Idle;
        self.baseline_error = None;
        self.baseline_key = None;
        self.baseline_context = None;
        self.in_game = None;
        had_draft || had_baseline
    }

    /// Add OP.GG's view of the pick `key`, and its boots if u.gg lists none. Returns whether the
    /// pick is still the current one.
    pub fn add_second_baseline(&mut self, key: &str, second: MetaBaseline) -> bool {
        if self.baseline_key.as_deref() != Some(key) {
            return false;
        }
        let Some(baseline) = self.baseline.as_mut() else {
            return false;
        };
        if baseline.boots.is_empty() && !second.boots.is_empty() {
            baseline.boots = second.boots.clone();
            baseline.boots_source = Some(second.source.clone());
        }
        self.second_baseline = Some(second);
        true
    }

    fn name_champions(&mut self, summary: &[Value]) {
        self.champions = summary
            .iter()
            .filter_map(|entry| {
                let id = entry.get("id").and_then(Value::as_i64)?;
                let name = entry.get("name").and_then(Value::as_str)?;
                (id >= 0).then(|| (id, name.to_string()))
            })
            .collect();

        if let Some(draft) = self.champ_select.as_mut() {
            draft.my_champion = self.champions.get(&draft.my_champion_id).cloned();
            for member in draft.allies.iter_mut().chain(draft.enemies.iter_mut()) {
                member.champion = self.champions.get(&member.champion_id).cloned();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MOCK_LIVE_GAME, MOCK_SESSION};
    use serde_json::json;

    const NOTHING: Change = Change {
        changed: false,
        reset_ai: false,
    };

    fn session() -> Value {
        serde_json::from_str(MOCK_SESSION).unwrap()
    }

    fn live(game_time: f64) -> Value {
        let mut value: Value = serde_json::from_str(MOCK_LIVE_GAME).unwrap();
        value["gameData"]["gameTime"] = json!(game_time);
        value
    }

    /// A finished draft with a baseline, still in champ select.
    fn drafted() -> LcuState {
        let mut lcu = LcuState::default();
        lcu.apply(GameEvent::Champions(&[
            json!({ "id": 103, "name": "Ahri" }),
        ]));
        lcu.apply(GameEvent::Phase("ChampSelect"));
        lcu.apply(GameEvent::Session(&session()));
        lcu.baseline_key = Some("Ahri:MID:ranked".to_string());
        lcu.baseline_status = BaselineStatus::Ready;
        lcu
    }

    #[test]
    fn a_whole_match_keeps_the_draft_until_it_is_over() {
        let mut lcu = drafted();
        assert_eq!(lcu.apply(GameEvent::SessionEnded), NOTHING);
        lcu.apply(GameEvent::Phase("GameStart"));
        assert_eq!(lcu.apply(GameEvent::SessionEnded), NOTHING);
        lcu.apply(GameEvent::Phase("InProgress"));

        // The game starts a new conversation, later updates do not.
        assert!(lcu.apply(GameEvent::LiveData(&live(10.0))).reset_ai);
        let update = lcu.apply(GameEvent::LiveData(&live(11.0)));
        assert!(update.changed && !update.reset_ai);
        assert_eq!(lcu.apply(GameEvent::LiveData(&live(11.0))), NOTHING);

        lcu.apply(GameEvent::Phase("Reconnect"));
        assert_eq!(lcu.apply(GameEvent::SessionEnded), NOTHING);
        assert!(lcu.champ_select.is_some() && lcu.in_game.is_some());
        assert_eq!(lcu.baseline_status, BaselineStatus::Ready);

        lcu.apply(GameEvent::Phase("EndOfGame"));
        assert!(lcu.apply(GameEvent::LiveDataCleared).reset_ai);
        assert!(lcu.apply(GameEvent::SessionEnded).reset_ai);
        assert!(lcu.champ_select.is_none() && lcu.baseline_key.is_none());
    }

    #[test]
    fn a_finished_game_is_reported_once() {
        let game = Game {
            number: Some(7),
            queue_id: 420,
        };
        let mut watch = GameWatch::default();
        // The client still names the previous game in the lobby, so nobody asks there.
        assert!(!watch.needs_game("Lobby") && !watch.needs_game("ChampSelect"));
        assert!(!watch.needs_game("GameStart"));
        assert!(watch.needs_game("InProgress"));
        watch.started(game);
        assert!(!watch.needs_game("InProgress"));
        assert_eq!(watch.ended("Reconnect"), None);
        assert_eq!(watch.ended("WaitForStats"), Some(game));
        assert_eq!(watch.ended("EndOfGame"), None);

        watch.started(Game {
            number: None,
            ..game
        });
        assert!(watch.needs_game("InProgress"));
    }

    #[test]
    fn a_dodge_clears_the_draft_once_the_phase_moves_on() {
        for phase in ["None", "Lobby", "Matchmaking", "ReadyCheck"] {
            let mut lcu = drafted();
            assert_eq!(lcu.apply(GameEvent::SessionEnded), NOTHING, "{phase}");
            lcu.apply(GameEvent::Phase(phase));
            assert!(lcu.apply(GameEvent::SessionEnded).reset_ai, "{phase}");
            assert!(lcu.champ_select.is_none(), "{phase}");
        }
    }

    #[test]
    fn losing_the_client_only_keeps_the_draft_during_a_game() {
        assert!(drafted().apply(GameEvent::ClientLost).changed);

        let mut lcu = drafted();
        lcu.apply(GameEvent::Phase("InProgress"));
        assert_eq!(lcu.apply(GameEvent::ClientLost), NOTHING);
        assert!(lcu.champ_select.is_some());
    }

    #[test]
    fn only_a_new_champion_restarts_the_conversation() {
        let mut lcu = drafted();
        assert_eq!(lcu.apply(GameEvent::Session(&session())), NOTHING);

        let mut swapped_role = session();
        swapped_role["myTeam"][2]["assignedPosition"] = json!("top");
        let change = lcu.apply(GameEvent::Session(&swapped_role));
        assert!(change.changed && !change.reset_ai);

        let mut new_champion = session();
        new_champion["myTeam"][2]["championId"] = json!(238);
        assert!(lcu.apply(GameEvent::Session(&new_champion)).reset_ai);
    }

    #[test]
    fn an_unusable_session_does_not_drop_the_draft() {
        let mut lcu = drafted();
        assert_eq!(lcu.apply(GameEvent::Session(&Value::Null)), NOTHING);
        assert!(lcu.champ_select.is_some());
    }

    #[test]
    fn a_clock_that_jumps_back_is_a_new_game() {
        let mut lcu = drafted();
        lcu.apply(GameEvent::LiveData(&live(900.0)));
        assert!(!lcu.apply(GameEvent::LiveData(&live(897.0))).reset_ai);
        assert!(lcu.apply(GameEvent::LiveData(&live(3.0))).reset_ai);
    }

    #[test]
    fn leaving_mock_mode_forgets_everything() {
        let mut lcu = drafted();
        lcu.apply(GameEvent::Patch("mock"));
        assert!(lcu.apply(GameEvent::MockEnded).reset_ai);
        assert!(lcu.patch.is_none() && lcu.champ_select.is_none() && lcu.phase.is_empty());
    }

    #[test]
    fn a_second_baseline_only_fills_missing_boots_of_the_current_pick() {
        let boots = |names: &[&str]| MetaBaseline {
            boots: names.iter().map(|name| name.to_string()).collect(),
            ..crate::mock::baseline_fixture()
        };
        let mut lcu = drafted();
        lcu.baseline = Some(boots(&[]));
        assert!(!lcu.add_second_baseline("Zed:MID:ranked", boots(&["Swiftness"])));
        assert!(lcu.second_baseline.is_none());

        assert!(lcu.add_second_baseline("Ahri:MID:ranked", boots(&["Swiftness"])));
        let baseline = lcu.baseline.as_ref().unwrap();
        assert_eq!(baseline.boots, ["Swiftness"]);
        assert_eq!(baseline.boots_source.as_deref(), Some("OP.GG"));

        lcu.baseline = Some(boots(&["Sorcerer's Shoes"]));
        lcu.add_second_baseline("Ahri:MID:ranked", boots(&["Swiftness"]));
        let baseline = lcu.baseline.as_ref().unwrap();
        assert_eq!(baseline.boots, ["Sorcerer's Shoes"]);
        assert!(baseline.boots_source.is_none());

        lcu.apply(GameEvent::Phase("Lobby"));
        lcu.apply(GameEvent::SessionEnded);
        assert!(lcu.second_baseline.is_none());
    }

    #[test]
    fn champion_names_that_arrive_late_fill_in_the_draft() {
        let mut lcu = LcuState::default();
        lcu.apply(GameEvent::Session(&session()));
        assert!(lcu.champ_select.as_ref().unwrap().my_champion.is_none());
        lcu.apply(GameEvent::Champions(&[
            json!({ "id": 103, "name": "Ahri" }),
        ]));
        let draft = lcu.champ_select.unwrap();
        assert_eq!(draft.my_champion.as_deref(), Some("Ahri"));
        assert_eq!(draft.allies[2].champion.as_deref(), Some("Ahri"));
    }
}
