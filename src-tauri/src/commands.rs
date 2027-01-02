use crate::ai::AiState;
use crate::ai::conversation::{self, Target};
use crate::keychain::{self, KeyStatus};
use crate::review::{self, ReviewState, habits::HabitKind};
use crate::settings::{self, Settings};
use crate::state::{self, AppState};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

// `command(async)` runs a command off the main thread. Use it for anything that starts a process
// or touches the Keychain, which would otherwise freeze the window.

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings.lock().expect("settings lock").clone()
}

#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: Settings,
) -> Result<Settings, String> {
    settings::save(&app, &settings)?;
    *state.settings.lock().expect("settings lock") = settings.clone();
    Ok(settings)
}

#[tauri::command]
pub fn get_state(state: State<'_, AppState>) -> state::Snapshot {
    state.snapshot()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    name: String,
    version: String,
    platform: String,
}

#[tauri::command]
pub fn get_app_info(app: AppHandle) -> AppInfo {
    let package = app.package_info();
    AppInfo {
        name: package.name.clone(),
        version: package.version.to_string(),
        platform: std::env::consts::OS.to_string(),
    }
}

#[tauri::command]
pub fn refresh_baseline(app: AppHandle) {
    crate::baseline_service::refresh(&app);
}

#[tauri::command(async)]
pub fn openrouter_status() -> KeyStatus {
    keychain::OPENROUTER.status()
}

#[tauri::command(async)]
pub fn connect_openrouter() -> Result<KeyStatus, String> {
    keychain::OPENROUTER.save(&keychain::import_from_opencode()?)
}

#[tauri::command(async)]
pub fn set_openrouter_key(key: String) -> Result<KeyStatus, String> {
    keychain::OPENROUTER.save(&key)
}

#[tauri::command(async)]
pub fn request_build(app: AppHandle, style: String, note: String) -> Result<(), String> {
    conversation::ask(&app, style, note)
}

#[tauri::command(async)]
pub fn ask_follow_up(app: AppHandle, question: String) -> Result<(), String> {
    conversation::follow_up(&app, Target::Build, question)
}

#[tauri::command]
pub fn get_conversation(app: AppHandle, target: Target) -> AiState {
    target.conversation(&app).snapshot()
}

#[tauri::command]
pub fn reset_conversation(app: AppHandle) {
    conversation::reset(&app);
}

#[tauri::command]
pub fn cancel_ai(app: AppHandle, target: Target) {
    conversation::stop(&app, target);
}

#[tauri::command(async)]
pub fn codex_status(
    state: State<'_, AppState>,
    transport: Option<String>,
) -> crate::ai::ProviderStatus {
    let transport = transport.unwrap_or_else(|| {
        state
            .settings
            .lock()
            .expect("settings lock")
            .codex_transport
            .clone()
    });
    crate::ai::codex::status(&transport)
}

#[tauri::command(async)]
pub fn claude_status() -> crate::ai::ProviderStatus {
    crate::ai::claude_code::status()
}

#[tauri::command(async)]
pub fn search_status() -> KeyStatus {
    keychain::SEARCH.status()
}

#[tauri::command(async)]
pub fn set_search_key(key: String) -> Result<KeyStatus, String> {
    keychain::SEARCH.save(&key)
}

#[tauri::command(async)]
pub fn riot_status() -> KeyStatus {
    keychain::RIOT.status()
}

#[tauri::command(async)]
pub fn set_riot_key(key: String) -> Result<KeyStatus, String> {
    keychain::RIOT.save(&key)
}

/// Everything in the Review tab. Also looks for new games.
#[tauri::command(async)]
pub fn open_review(app: AppHandle) -> ReviewState {
    let mock = app
        .state::<AppState>()
        .settings
        .lock()
        .expect("settings lock")
        .mock_mode;
    if !mock {
        crate::riot::sync::start(&app);
    }
    review::snapshot(&app)
}

#[tauri::command(async)]
pub fn request_review(app: AppHandle) -> Result<(), String> {
    conversation::review(&app)
}

#[tauri::command(async)]
pub fn ask_about_review(app: AppHandle, question: String) -> Result<(), String> {
    conversation::follow_up(&app, Target::Review, question)
}

#[tauri::command(async)]
pub fn set_focus(app: AppHandle, kind: Option<HabitKind>) -> Result<ReviewState, String> {
    review::set_focus(&app, kind)
}

#[tauri::command]
pub async fn openrouter_oauth() -> Result<KeyStatus, String> {
    crate::ai::oauth::openrouter().await
}

#[tauri::command]
pub fn hide_panel(app: AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}
