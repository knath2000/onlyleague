use crate::ai::{AiState, AiStatus};
use crate::baseline::{BaselineStatus, MetaBaseline};
use crate::lcu::champselect::ChampSelectState;
use crate::liveclient::InGameState;
use crate::settings::Settings;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};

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
    pub baseline_status: BaselineStatus,
    pub baseline_error: Option<String>,
    pub baseline_key: Option<String>,
    pub baseline_context: Option<String>,
}

#[derive(Default)]
pub struct AppState {
    pub settings: Mutex<Settings>,
    pub lcu: Mutex<LcuState>,
    pub ai: Mutex<AiState>,
    pub openrouter_key: Mutex<Option<String>>,
    pub search_key: Mutex<Option<String>>,
    pub ai_cancel: Arc<AtomicBool>,
    pub ai_task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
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
    pub ai: AiState,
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
            ai: self.ai.lock().expect("ai lock").clone(),
        }
    }
}

/// Push the current snapshot to the frontend.
pub fn emit(app: &AppHandle) {
    let snapshot = app.state::<AppState>().snapshot();
    let _ = app.emit("state-changed", snapshot);
}

pub fn set_connection(app: &AppHandle, connection: ConnectionStatus) {
    let state = app.state::<AppState>();
    {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        if lcu.connection == connection {
            return;
        }
        lcu.connection = connection;
    }
    emit(app);
}

pub fn apply_phase(app: &AppHandle, phase: &str) {
    let state = app.state::<AppState>();
    {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        if lcu.phase == phase {
            return;
        }
        lcu.phase = phase.to_string();
    }
    emit(app);
}

pub fn set_patch(app: &AppHandle, patch: &str) {
    let state = app.state::<AppState>();
    {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        if lcu.patch.as_deref() == Some(patch) {
            return;
        }
        lcu.patch = Some(patch.to_string());
    }
    emit(app);
}

pub fn set_queue_id(app: &AppHandle, queue_id: Option<i64>) {
    let state = app.state::<AppState>();
    {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        if lcu.queue_id == queue_id {
            return;
        }
        lcu.queue_id = queue_id;
    }
    emit(app);
}

pub fn apply_session(app: &AppHandle, value: &Value) {
    let state = app.state::<AppState>();
    let mut reset_ai = false;
    let changed = {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        let previous_champion = lcu.champ_select.as_ref().map(|draft| draft.my_champion_id);
        let next = crate::lcu::champselect::parse(value, &lcu.champions);
        let next_champion = next.as_ref().map(|draft| draft.my_champion_id);
        if previous_champion != next_champion && next_champion.is_some() {
            reset_ai = true;
        }
        if lcu.champ_select == next {
            false
        } else {
            lcu.champ_select = next;
            true
        }
    };
    if reset_ai {
        reset_ai_silent(app);
    }
    if changed {
        emit(app);
    }
}

/// Keep the draft while the game is loading/in progress; clear it when the phase resets.
pub fn clear_session(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (changed, had_session) = {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        if lcu.phase == "InProgress" {
            (false, false)
        } else {
            let had_draft = lcu.champ_select.take().is_some();
            let had_baseline = lcu.baseline.take().is_some()
                || lcu.baseline_status != BaselineStatus::Idle
                || lcu.baseline_key.is_some();
            lcu.baseline_status = BaselineStatus::Idle;
            lcu.baseline_error = None;
            lcu.baseline_key = None;
            lcu.baseline_context = None;
            lcu.in_game = None;
            (had_draft || had_baseline, had_draft || had_baseline)
        }
    };
    if changed {
        if had_session {
            reset_ai_silent(app);
        }
        emit(app);
    }
}

pub fn apply_in_game(app: &AppHandle, value: &Value) {
    let state = app.state::<AppState>();
    let (changed, starting) = {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        let next = crate::liveclient::parse(value, lcu.champ_select.as_ref());
        let starting = match (lcu.in_game.as_ref(), next.as_ref()) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(previous), Some(next)) => next.game_time + 5.0 < previous.game_time,
        };
        if lcu.in_game == next {
            (false, false)
        } else {
            lcu.in_game = next;
            (true, starting)
        }
    };
    if starting {
        reset_ai_silent(app);
    }
    if changed {
        emit(app);
    }
}

pub fn clear_in_game(app: &AppHandle) {
    let state = app.state::<AppState>();
    let changed = {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        lcu.in_game.take().is_some()
    };
    if changed {
        reset_ai_silent(app);
        emit(app);
    }
}

pub fn set_champions(app: &AppHandle, summary: &[Value]) {
    let mut champions = HashMap::new();
    for entry in summary {
        if let (Some(id), Some(name)) = (
            entry.get("id").and_then(Value::as_i64),
            entry.get("name").and_then(Value::as_str),
        ) && id >= 0
        {
            champions.insert(id, name.to_string());
        }
    }

    let state = app.state::<AppState>();
    let mut lcu = state.lcu.lock().expect("lcu lock");
    lcu.champions = champions;

    let resolved = lcu.champions.clone();
    if let Some(champ_select) = lcu.champ_select.as_mut() {
        champ_select.my_champion = resolved.get(&champ_select.my_champion_id).cloned();
        for member in champ_select
            .allies
            .iter_mut()
            .chain(champ_select.enemies.iter_mut())
        {
            member.champion = resolved.get(&member.champion_id).cloned();
        }
    }
    drop(lcu);
    emit(app);
}

pub fn set_baseline_loading(app: &AppHandle, key: String, context: String) {
    let state = app.state::<AppState>();
    {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        lcu.baseline_key = Some(key);
        lcu.baseline_context = Some(context);
        lcu.baseline_status = BaselineStatus::Loading;
        lcu.baseline = None;
        lcu.baseline_error = None;
    }
    emit(app);
}

pub fn clear_baseline(app: &AppHandle) {
    let state = app.state::<AppState>();
    {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        lcu.baseline = None;
        lcu.baseline_status = BaselineStatus::Idle;
        lcu.baseline_error = None;
        lcu.baseline_key = None;
        lcu.baseline_context = None;
    }
    emit(app);
}

pub fn set_baseline(app: &AppHandle, key: &str, baseline: MetaBaseline) {
    let state = app.state::<AppState>();
    {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        if lcu.baseline_key.as_deref() != Some(key) {
            return;
        }
        lcu.baseline = Some(baseline.clone());
        lcu.baseline_status = BaselineStatus::Ready;
        lcu.baseline_error = None;
        if lcu.patch.is_none() && !baseline.patch.is_empty() {
            lcu.patch = Some(baseline.patch.clone());
        }
    }
    let _ = app.emit("baseline-ready", baseline);
    emit(app);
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
    }
    emit(app);
}

/// Load the OpenRouter key once, cache it in memory, and return it.
pub fn openrouter_key(app: &AppHandle) -> Option<String> {
    let state = app.state::<AppState>();
    if let Some(key) = state
        .openrouter_key
        .lock()
        .expect("openrouter key lock")
        .clone()
    {
        return Some(key);
    }
    let key = crate::keychain::load()?;
    eprintln!("[onlyleague] keychain: OpenRouter key loaded");
    *state.openrouter_key.lock().expect("openrouter key lock") = Some(key.clone());
    Some(key)
}

pub fn cache_openrouter_key(app: &AppHandle, key: &str) {
    *app.state::<AppState>()
        .openrouter_key
        .lock()
        .expect("openrouter key lock") = Some(key.to_string());
}

/// Load the direct web-search key once, cache it in memory, and return it.
pub fn search_key(app: &AppHandle) -> Option<String> {
    let state = app.state::<AppState>();
    if let Some(key) = state.search_key.lock().expect("search key lock").clone() {
        return Some(key);
    }
    let key = crate::keychain::load_search()?;
    eprintln!("[onlyleague] keychain: search key loaded");
    *state.search_key.lock().expect("search key lock") = Some(key.clone());
    Some(key)
}

pub fn cache_search_key(app: &AppHandle, key: &str) {
    *app.state::<AppState>()
        .search_key
        .lock()
        .expect("search key lock") = Some(key.to_string());
}

/// Stop any in-flight AI work and clear the whole conversation.
pub fn reset_ai_silent(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.ai_cancel.store(true, Ordering::SeqCst);
    if let Some(handle) = state.ai_task.lock().expect("ai task lock").take() {
        handle.abort();
    }
    *state.ai.lock().expect("ai lock") = AiState::default();
}

pub fn reset_conversation(app: &AppHandle) {
    reset_ai_silent(app);
    emit(app);
}

/// Stop the current request and leave the answer text in place.
pub fn cancel_ai(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.ai_cancel.store(true, Ordering::SeqCst);
    if let Some(handle) = state.ai_task.lock().expect("ai task lock").take() {
        handle.abort();
    }

    let (was_chat, style) = {
        let mut ai = state.ai.lock().expect("ai lock");
        let was_chat = ai.pending_question.take().is_some();
        ai.streaming_text.clear();
        ai.status = AiStatus::Error;
        ai.error = Some("Stopped.".to_string());
        (was_chat, ai.style.clone())
    };
    if was_chat {
        let _ = app.emit("chat-error", json!({ "message": "Stopped." }));
    } else {
        let _ = app.emit(
            "build-error",
            json!({ "style": style, "message": "Stopped." }),
        );
    }
    emit(app);
}
