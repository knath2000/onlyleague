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

impl LcuState {
    /// Forget the draft and everything derived from it. Returns whether anything changed.
    fn clear_draft(&mut self) -> bool {
        let had_draft = self.champ_select.take().is_some();
        let had_baseline = self.baseline.take().is_some()
            || self.baseline_status != BaselineStatus::Idle
            || self.baseline_key.is_some();
        self.baseline_status = BaselineStatus::Idle;
        self.baseline_error = None;
        self.baseline_key = None;
        self.baseline_context = None;
        self.in_game = None;
        had_draft || had_baseline
    }

    /// The champ-select session is gone. That happens both when a game launches and when
    /// someone dodges, and the event arrives before the phase changes, so the draft is kept
    /// during `ChampSelect` too. A dodge moves to `Lobby`/`Matchmaking`, which clears it.
    fn end_session(&mut self) -> bool {
        if self.phase == "ChampSelect" || is_game_phase(&self.phase) {
            return false;
        }
        self.clear_draft()
    }

    /// The League client is gone. It may close itself during a game, so keep the draft then.
    fn lose_client(&mut self) -> bool {
        if is_game_phase(&self.phase) {
            return false;
        }
        self.clear_draft()
    }
}

/// Phases from the end of champ select until the game is over (ADR-012).
pub fn is_game_phase(phase: &str) -> bool {
    matches!(phase, "GameStart" | "InProgress" | "Reconnect")
}

#[derive(Default)]
pub struct AppState {
    pub settings: Mutex<Settings>,
    pub lcu: Mutex<LcuState>,
    pub ai: Mutex<AiState>,
    pub openrouter_key: Mutex<Option<String>>,
    pub search_key: Mutex<Option<String>>,
    /// The running AI request. Lock order: `ai` before `ai_request`.
    ai_request: Mutex<Option<AiRequest>>,
}

/// Each request has its own stop flag, so starting a new request never revives an old one.
struct AiRequest {
    cancel: Arc<AtomicBool>,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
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

    /// Claim the single AI slot and apply `update` in one step, so two quick requests cannot
    /// both start. Returns the new request's stop flag.
    pub fn begin_ai(&self, update: impl FnOnce(&mut AiState)) -> Result<Arc<AtomicBool>, String> {
        let mut ai = self.ai.lock().expect("ai lock");
        if ai.status == AiStatus::Streaming {
            return Err("A request is already streaming.".to_string());
        }
        update(&mut ai);
        ai.status = AiStatus::Streaming;
        let cancel = Arc::new(AtomicBool::new(false));
        *self.ai_request.lock().expect("ai request lock") = Some(AiRequest {
            cancel: cancel.clone(),
            task: None,
        });
        Ok(cancel)
    }

    /// Remember the task so it can be aborted, unless the request was already replaced.
    pub fn attach_ai_task(
        &self,
        cancel: &Arc<AtomicBool>,
        task: tauri::async_runtime::JoinHandle<()>,
    ) {
        let mut request = self.ai_request.lock().expect("ai request lock");
        match request.as_mut() {
            Some(request) if Arc::ptr_eq(&request.cancel, cancel) => request.task = Some(task),
            _ => task.abort(),
        }
    }

    /// Run `update` only if the request has not been stopped. The check and the change share
    /// one lock with stop and reset, so a stopped request can never write to a newer one.
    pub fn update_ai(&self, cancel: &AtomicBool, update: impl FnOnce(&mut AiState)) -> bool {
        let mut ai = self.ai.lock().expect("ai lock");
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        update(&mut ai);
        true
    }

    fn stop_ai(&self, ai: &mut AiState, update: impl FnOnce(&mut AiState)) {
        if let Some(request) = self.ai_request.lock().expect("ai request lock").take() {
            request.cancel.store(true, Ordering::SeqCst);
            if let Some(task) = request.task {
                task.abort();
            }
        }
        update(ai);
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
        // Not a usable session: leave the draft alone and let the phase decide its fate.
        let Some(next) = crate::lcu::champselect::parse(value, &lcu.champions) else {
            return;
        };
        let previous_champion = lcu.champ_select.as_ref().map(|draft| draft.my_champion_id);
        if previous_champion != Some(next.my_champion_id) {
            reset_ai = true;
        }
        if lcu.champ_select.as_ref() == Some(&next) {
            false
        } else {
            lcu.champ_select = Some(next);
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

/// The client reports no champ-select session; clear the draft unless a game is launching.
pub fn end_session(app: &AppHandle) {
    let changed = app
        .state::<AppState>()
        .lcu
        .lock()
        .expect("lcu lock")
        .end_session();
    if changed {
        reset_ai_silent(app);
        emit(app);
    }
}

/// The League client went away; clear the draft unless a game is running.
pub fn lose_client(app: &AppHandle) {
    let changed = app
        .state::<AppState>()
        .lcu
        .lock()
        .expect("lcu lock")
        .lose_client();
    if changed {
        reset_ai_silent(app);
        emit(app);
    }
}

/// Drop all client and game data, for example when mock mode is switched off.
pub fn reset_lcu(app: &AppHandle) {
    *app.state::<AppState>().lcu.lock().expect("lcu lock") = LcuState::default();
    reset_ai_silent(app);
    emit(app);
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
    let mut ai = state.ai.lock().expect("ai lock");
    state.stop_ai(&mut ai, |ai| *ai = AiState::default());
}

pub fn reset_conversation(app: &AppHandle) {
    reset_ai_silent(app);
    emit(app);
}

/// Stop the current request. Text already written for an initial build stays visible.
pub fn cancel_ai(app: &AppHandle) {
    let state = app.state::<AppState>();
    {
        let mut ai = state.ai.lock().expect("ai lock");
        if ai.status != AiStatus::Streaming {
            return;
        }
        let question = ai.pending_question.clone();
        state.stop_ai(&mut ai, |ai| fail_ai(ai, "Stopped."));
        let provider = ai.provider.clone();
        let _ = match question {
            Some(question) => app.emit(
                "chat-error",
                json!({ "message": "Stopped.", "question": question, "provider": provider }),
            ),
            None => app.emit(
                "build-error",
                json!({ "style": ai.style, "message": "Stopped.", "provider": provider }),
            ),
        };
    }
    emit(app);
}

/// Record a failed or stopped request. A follow-up's partial answer is dropped; an initial
/// build keeps its partial text in `streaming_text`.
pub fn fail_ai(ai: &mut AiState, message: &str) {
    if ai.pending_question.take().is_some() {
        ai.streaming_text.clear();
    }
    ai.status = AiStatus::Error;
    ai.error = Some(message.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drafted(phase: &str) -> LcuState {
        LcuState {
            phase: phase.to_string(),
            champ_select: Some(ChampSelectState::default()),
            baseline_key: Some("Ahri:MID:ranked".to_string()),
            baseline_status: BaselineStatus::Ready,
            ..LcuState::default()
        }
    }

    #[test]
    fn draft_survives_from_champ_select_into_the_game() {
        for phase in ["ChampSelect", "GameStart", "InProgress", "Reconnect"] {
            let mut lcu = drafted(phase);
            assert!(!lcu.end_session(), "{phase}");
            assert!(lcu.champ_select.is_some(), "{phase}");
            assert_eq!(lcu.baseline_status, BaselineStatus::Ready, "{phase}");
        }
    }

    #[test]
    fn draft_is_cleared_after_a_dodge_or_a_finished_game() {
        for phase in ["None", "Lobby", "Matchmaking", "ReadyCheck", "EndOfGame"] {
            let mut lcu = drafted(phase);
            assert!(lcu.end_session(), "{phase}");
            assert!(lcu.champ_select.is_none(), "{phase}");
            assert!(lcu.baseline_key.is_none(), "{phase}");
        }
    }

    #[test]
    fn losing_the_client_only_keeps_the_draft_during_a_game() {
        assert!(drafted("ChampSelect").lose_client());
        assert!(!drafted("InProgress").lose_client());
    }

    #[test]
    fn only_one_ai_request_can_start() {
        let state = AppState::default();
        assert!(state.begin_ai(|_| {}).is_ok());
        assert!(state.begin_ai(|_| {}).is_err());
    }

    #[test]
    fn a_stopped_request_cannot_write_into_the_next_one() {
        let state = AppState::default();
        let old = state.begin_ai(|_| {}).unwrap();
        {
            let mut ai = state.ai.lock().unwrap();
            state.stop_ai(&mut ai, |ai| fail_ai(ai, "Stopped."));
        }
        let new = state.begin_ai(|ai| ai.streaming_text.clear()).unwrap();

        assert!(!state.update_ai(&old, |ai| ai.streaming_text.push_str("old")));
        assert!(state.update_ai(&new, |ai| ai.streaming_text.push_str("new")));
        assert_eq!(state.ai.lock().unwrap().streaming_text, "new");
    }

    #[test]
    fn a_failed_first_build_keeps_its_partial_text_and_question() {
        let mut ai = AiState {
            note: "vs 3 tanks".to_string(),
            streaming_text: "Build: Liandry".to_string(),
            ..AiState::default()
        };
        fail_ai(&mut ai, "Stopped.");
        assert_eq!(ai.streaming_text, "Build: Liandry");
        assert_eq!(ai.note, "vs 3 tanks");
        assert!(ai.text.is_empty(), "partial text must not allow follow-ups");
    }
}
