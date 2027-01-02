mod ai;
mod baseline;
mod baseline_service;
mod cache;
mod commands;
mod ddragon;
mod keychain;
mod lanes;
mod lcu;
mod liveclient;
mod mock;
mod opgg;
mod panel;
mod review;
mod riot;
mod settings;
mod shortcut;
mod state;
mod tray;
mod ugg;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_shortcut(shortcut::DEFAULT_HOTKEY)
                .expect("valid default hotkey")
                .with_handler(shortcut::on_shortcut)
                .build(),
        )
        .manage(state::AppState::default())
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::get_state,
            commands::refresh_baseline,
            commands::openrouter_status,
            commands::connect_openrouter,
            commands::set_openrouter_key,
            commands::request_build,
            commands::ask_follow_up,
            commands::get_conversation,
            commands::reset_conversation,
            commands::cancel_ai,
            commands::codex_status,
            commands::claude_status,
            commands::search_status,
            commands::set_search_key,
            commands::riot_status,
            commands::set_riot_key,
            commands::open_review,
            commands::request_review,
            commands::ask_about_review,
            commands::set_focus,
            commands::openrouter_oauth,
            commands::get_app_info,
            commands::hide_panel,
        ])
        .setup(|app| {
            *app.state::<state::AppState>().settings.lock().unwrap() = settings::load(app.handle());

            tray::setup(app.handle())?;
            lcu::supervisor::start(app.handle());

            // Dev convenience: show the panel on launch so the shell is visible.
            // In release the panel stays hidden until the tray/hotkey asks for it.
            if cfg!(debug_assertions)
                && let Some(window) = app.get_webview_window("main")
            {
                let _ = window.show();
            }

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running OnlyLeague");
}
