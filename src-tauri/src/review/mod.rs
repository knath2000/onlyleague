//! The post-game review: what the Review tab shows, and the goal the player is working on.
//! Code finds the patterns; the AI in `coach` only explains them.

pub mod coach;
pub mod habits;
pub mod metrics;

use crate::cache;
use crate::keychain;
use crate::mock;
use crate::riot::record::Record;
use crate::riot::store::{self, Store};
use crate::riot::sync::SyncState;
use crate::state::AppState;
use habits::{Comparison, ENOUGH_GAMES, Focus, FocusProgress, Habit, HabitKind};
use metrics::{Metrics, Moment};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewState {
    pub has_key: bool,
    /// The League client has told us whose games to load.
    pub has_account: bool,
    pub loading: bool,
    /// Games loaded so far.
    pub loaded: usize,
    pub error: Option<String>,
    pub last: Option<LastGame>,
    /// How many games the habits are based on.
    pub games: usize,
    /// Too few games to call a pattern a habit.
    pub early: bool,
    pub habits: Vec<Habit>,
    pub focus: Option<FocusProgress>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastGame {
    pub id: String,
    pub champion: String,
    pub role: &'static str,
    pub opponent: Option<String>,
    pub won: bool,
    pub kills: u32,
    pub deaths: u32,
    pub assists: u32,
    pub cs: u32,
    /// Seconds.
    pub duration: u64,
    pub moments: Vec<Moment>,
    pub comparisons: Vec<Comparison>,
}

impl LastGame {
    fn new(game: &Metrics, games: &[Metrics]) -> Self {
        Self {
            id: game.id.clone(),
            champion: game.me.champion.clone(),
            role: game.role.map_or("", |role| role.as_str()),
            opponent: game.opponent.clone(),
            won: game.me.won,
            kills: game.me.kills,
            deaths: game.me.deaths,
            assists: game.me.assists,
            cs: game.me.cs,
            duration: game.duration / 1000,
            moments: game.moments.clone(),
            comparisons: habits::compare(game, games),
        }
    }
}

/// The player's newest games, and where things about them are saved.
pub struct Games {
    /// Newest first.
    pub records: Vec<Record>,
    pub metrics: Vec<Metrics>,
    pub focus: Option<Focus>,
    /// Missing in mock mode, which saves nothing.
    pub store: Option<Store>,
}

fn is_mock(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    state.settings.lock().expect("settings lock").mock_mode
}

pub fn games(app: &AppHandle) -> Games {
    let (records, store) = if is_mock(app) {
        (mock::ranked_games(), None)
    } else {
        let store = store::account(app).and_then(|account| Store::open(app, &account).ok());
        let records = store.as_ref().map(Store::recent).unwrap_or_default();
        (records, store)
    };
    Games {
        metrics: records.iter().filter_map(metrics::measure).collect(),
        records,
        focus: store
            .as_ref()
            .and_then(|store| cache::read_typed(&store.focus_path())),
        store,
    }
}

pub fn snapshot(app: &AppHandle) -> ReviewState {
    let mock = is_mock(app);
    let sync = if mock {
        SyncState::default()
    } else {
        app.state::<AppState>().sync.snapshot()
    };
    let games = games(app);
    ReviewState {
        has_key: mock || keychain::RIOT.get().is_some(),
        has_account: games.store.is_some() || mock,
        ..build(&games, sync)
    }
}

fn build(games: &Games, sync: SyncState) -> ReviewState {
    let metrics = &games.metrics;
    ReviewState {
        has_key: true,
        has_account: true,
        loading: sync.running,
        loaded: sync.loaded,
        error: sync.error,
        last: metrics.first().map(|game| LastGame::new(game, metrics)),
        games: metrics.len(),
        early: metrics.len() < ENOUGH_GAMES,
        habits: habits::find(metrics),
        focus: games
            .focus
            .as_ref()
            .map(|focus| habits::check(focus, metrics)),
    }
}

/// Tell the panel about new games.
pub fn publish(app: &AppHandle) {
    let _ = app.emit("review-changed", snapshot(app));
}

/// Choose the goal to work on, or none. Games that are already over do not count towards it.
pub fn set_focus(app: &AppHandle, kind: Option<HabitKind>) -> Result<ReviewState, String> {
    let store = games(app)
        .store
        .ok_or_else(|| "A goal can only be saved for your own games.".to_string())?;
    let focus = kind.map(|kind| Focus {
        kind,
        since: cache::now_secs() * 1000,
    });
    cache::write_typed(&store.focus_path(), &focus)?;
    Ok(snapshot(app))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_games(count: usize) -> Games {
        let records: Vec<Record> = mock::ranked_games().into_iter().take(count).collect();
        Games {
            metrics: records.iter().filter_map(metrics::measure).collect(),
            records,
            focus: None,
            store: None,
        }
    }

    #[test]
    fn the_sample_games_show_every_part_of_the_tab() {
        let state = build(&mock_games(20), SyncState::default());
        let last = state.last.unwrap();
        assert!(!state.early && state.games >= ENOUGH_GAMES);
        assert!((2..=3).contains(&last.moments.len()), "{:?}", last.moments);
        assert!(!last.comparisons.is_empty() && last.opponent.is_some());
        for game in &mock_games(20).metrics {
            assert!(game.kill_participation.unwrap() <= 1.0);
        }
        assert!(state.habits.len() >= 2, "{:?}", state.habits);
    }

    #[test]
    fn few_games_are_early_signs_and_no_games_are_no_error() {
        assert!(build(&mock_games(9), SyncState::default()).early);
        assert!(!build(&mock_games(10), SyncState::default()).early);
        let empty = build(&mock_games(0), SyncState::default());
        assert!(empty.last.is_none() && empty.habits.is_empty());
    }
}
