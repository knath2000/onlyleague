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
pub fn openrouter_status(app: AppHandle) -> crate::ai::OpenRouterStatus {
    crate::ai::orchestrate::status(&app)
}

#[tauri::command(async)]
pub fn connect_openrouter(app: AppHandle) -> Result<crate::ai::OpenRouterStatus, String> {
    let key = crate::keychain::import_from_opencode()?;
    crate::keychain::save(&key)?;
    state::cache_openrouter_key(&app, &key);
    Ok(crate::ai::OpenRouterStatus {
        connected: true,
        hint: crate::ai::mask_key(&key),
    })
}

#[tauri::command(async)]
pub fn set_openrouter_key(
    app: AppHandle,
    key: String,
) -> Result<crate::ai::OpenRouterStatus, String> {
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err("OpenRouter key is empty".to_string());
    }
    crate::keychain::save(&key)?;
    state::cache_openrouter_key(&app, &key);
    Ok(crate::ai::OpenRouterStatus {
        connected: true,
        hint: crate::ai::mask_key(&key),
    })
}

#[tauri::command(async)]
pub fn request_build(app: AppHandle, style: String, note: String) -> Result<(), String> {
    crate::ai::orchestrate::start(&app, style, note)
}

#[tauri::command(async)]
pub fn ask_follow_up(app: AppHandle, question: String) -> Result<(), String> {
    crate::ai::orchestrate::start_follow_up(&app, question)
}

#[tauri::command]
pub fn reset_conversation(app: AppHandle) {
    state::reset_conversation(&app);
}

#[tauri::command]
pub fn cancel_ai(app: AppHandle) {
    state::cancel_ai(&app);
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
    crate::ai::orchestrate::codex_status(&transport)
}

#[tauri::command(async)]
pub fn claude_status() -> crate::ai::ProviderStatus {
    crate::ai::orchestrate::claude_status()
}

#[tauri::command(async)]
pub fn search_status(app: AppHandle) -> crate::ai::SearchStatus {
    crate::ai::orchestrate::search_status(&app)
}

#[tauri::command(async)]
pub fn set_search_key(app: AppHandle, key: String) -> Result<crate::ai::SearchStatus, String> {
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err("Search key is empty".to_string());
    }
    crate::keychain::save_search(&key)?;
    state::cache_search_key(&app, &key);
    Ok(crate::ai::SearchStatus {
        connected: true,
        hint: crate::ai::mask_key(&key),
    })
}

#[tauri::command]
pub async fn openrouter_oauth(app: AppHandle) -> Result<crate::ai::OpenRouterStatus, String> {
    crate::ai::oauth::openrouter(app).await
}

#[tauri::command]
pub fn hide_panel(app: AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

#[tauri::command]
pub fn toggle_panel(app: AppHandle) {
    crate::panel::toggle(&app);
}
