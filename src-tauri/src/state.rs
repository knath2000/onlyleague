use crate::ai::conversation::{self, Conversation};
use crate::baseline::{BaselineStatus, MetaBaseline};
use crate::lcu::champselect::ChampSelectState;
use crate::lcu::game::{ConnectionStatus, GameEvent, LcuState};
use crate::liveclient::InGameState;
use crate::riot::sync::Sync;
use crate::settings::Settings;
use serde::Serialize;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub struct AppState {
    pub settings: Mutex<Settings>,
    pub lcu: Mutex<LcuState>,
    pub conversation: Conversation,
    /// The chat about the last game. Separate, because a new draft resets the other one.
    pub review_conversation: Conversation,
    pub sync: Sync,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub connection: ConnectionStatus,
    pub phase: String,
    pub champ_select: Option<ChampSelectState>,
    pub in_game: Option<InGameState>,
    pub patch: Option<String>,
    pub baseline: Option<MetaBaseline>,
    pub baseline_status: BaselineStatus,
    pub baseline_error: Option<String>,
}

impl AppState {
    pub fn snapshot(&self) -> Snapshot {
        let lcu = self.lcu.lock().expect("lcu lock");
        Snapshot {
            connection: lcu.connection,
            phase: lcu.phase.clone(),
            champ_select: lcu.champ_select.clone(),
            in_game: lcu.in_game.clone(),
            patch: lcu.patch.clone(),
            baseline: lcu.baseline.clone(),
            baseline_status: lcu.baseline_status,
            baseline_error: lcu.baseline_error.clone(),
        }
    }
}

/// Push the current snapshot to the frontend.
pub fn emit(app: &AppHandle) {
    let snapshot = app.state::<AppState>().snapshot();
    let _ = app.emit("state-changed", snapshot);
}

/// Apply a game event, then reset the conversation and refresh the panel if the rules say so.
pub fn apply(app: &AppHandle, event: GameEvent) {
    let change = app
        .state::<AppState>()
        .lcu
        .lock()
        .expect("lcu lock")
        .apply(event);
    if change.reset_ai {
        conversation::reset(app);
    }
    if change.changed {
        emit(app);
    }
}

pub fn set_baseline_loading(app: &AppHandle, key: String, context: String) {
    let state = app.state::<AppState>();
    {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        lcu.baseline_key = Some(key);
        lcu.baseline_context = Some(context);
        lcu.baseline_status = BaselineStatus::Loading;
        lcu.baseline = None;
        lcu.second_baseline = None;
        lcu.baseline_error = None;
    }
    emit(app);
}

/// Whether `key` is still the baseline being loaded or shown.
pub fn is_current_baseline(app: &AppHandle, key: &str) -> bool {
    let state = app.state::<AppState>();
    let lcu = state.lcu.lock().expect("lcu lock");
    lcu.baseline_key.as_deref() == Some(key)
}

pub fn set_baseline(app: &AppHandle, key: &str, baseline: MetaBaseline) {
    let state = app.state::<AppState>();
    {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        if lcu.baseline_key.as_deref() != Some(key) {
            return;
        }
        if lcu.patch.is_none() && !baseline.patch.is_empty() {
            lcu.patch = Some(baseline.patch.clone());
        }
        lcu.baseline = Some(baseline);
        lcu.second_baseline = None;
        lcu.baseline_status = BaselineStatus::Ready;
        lcu.baseline_error = None;
    }
    emit(app);
}

pub fn add_second_baseline(app: &AppHandle, key: &str, baseline: MetaBaseline) {
    let added = app
        .state::<AppState>()
        .lcu
        .lock()
        .expect("lcu lock")
        .add_second_baseline(key, baseline);
    if added {
        emit(app);
    }
}

pub fn set_baseline_error(app: &AppHandle, key: &str, error: &str) {
    let state = app.state::<AppState>();
    {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        if lcu.baseline_key.as_deref() != Some(key) {
            return;
        }
        lcu.baseline_status = BaselineStatus::Error;
        lcu.baseline_error = Some(error.to_string());
        lcu.baseline = None;
        lcu.second_baseline = None;
    }
    emit(app);
}
