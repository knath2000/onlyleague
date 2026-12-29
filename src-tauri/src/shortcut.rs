use tauri::AppHandle;
use tauri_plugin_global_shortcut::{Shortcut, ShortcutEvent, ShortcutState};

pub const DEFAULT_HOTKEY: &str = "CommandOrControl+Shift+L";

pub fn on_shortcut(app: &AppHandle, _shortcut: &Shortcut, event: ShortcutEvent) {
    if event.state == ShortcutState::Pressed {
        crate::panel::toggle(app);
    }
}
