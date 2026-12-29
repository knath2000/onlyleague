use crate::ai::{AiState, AiStatus};
use crate::baseline::{BaselineStatus, MetaBaseline};
use crate::lcu::champselect::ChampSelectState;
use crate::lcu::game::{ConnectionStatus, GameEvent, LcuState};
use crate::liveclient::InGameState;
use crate::settings::Settings;
use serde::Serialize;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};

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

/// Apply a game event, then reset the conversation and refresh the panel if the rules say so.
pub fn apply(app: &AppHandle, event: GameEvent) {
    let change = app
        .state::<AppState>()
        .lcu
        .lock()
        .expect("lcu lock")
        .apply(event);
    if change.reset_ai {
        reset_ai_silent(app);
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
