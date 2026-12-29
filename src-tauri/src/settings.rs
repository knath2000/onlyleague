use crate::ai::provider::Provider;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

pub const DEFAULT_MODEL: &str = "deepseek/deepseek-v4.1-flash-1017";
pub const DEFAULT_CODEX_MODEL: &str = "gpt-6-luna";
pub const DEFAULT_WEB_SEARCH: &str = "auto";
pub const DEFAULT_CODEX_TRANSPORT: &str = "auto";
pub const DEFAULT_HISTORY_LIMIT: usize = 12;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub mock_mode: bool,
    pub mock_scenario: String,
    pub provider: Provider,
    /// OpenRouter model slug (kept as `model` for backwards compatibility).
    pub model: String,
    /// Codex model slug. Empty means the built-in default.
    pub model_codex: String,
    /// Claude Code model. Empty means the CLI default.
    pub model_claude: String,
    /// Codex transport: `auto`, `cli`, or `direct`.
    pub codex_transport: String,
    /// Web research mode: `auto`, `openrouter`, `exa`, `parallel`, `firecrawl`,
    /// `native`, or `off`.
    pub web_search: String,
    pub history_limit: usize,
    pub region: String,
    pub hotkey: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mock_mode: false,
            mock_scenario: "draft".to_string(),
            provider: Provider::default(),
            model: DEFAULT_MODEL.to_string(),
            model_codex: String::new(),
            model_claude: String::new(),
            codex_transport: DEFAULT_CODEX_TRANSPORT.to_string(),
            web_search: DEFAULT_WEB_SEARCH.to_string(),
            history_limit: DEFAULT_HISTORY_LIMIT,
            region: String::new(),
            hotkey: "⌘⇧L".to_string(),
        }
    }
}

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(dir.join("settings.json"))
}

pub fn load(app: &AppHandle) -> Settings {
    settings_path(app)
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save(app: &AppHandle, settings: &Settings) -> Result<(), String> {
    let path = settings_path(app)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVED: &str = r#"{
        "mockMode": true, "mockScenario": "inGame", "provider": "codex", "model": "a/b",
        "modelCodex": "c", "modelClaude": "", "codexTransport": "direct", "webSearch": "exa",
        "historyLimit": 5, "region": "euw", "hotkey": "⌘⇧L"
    }"#;

    #[test]
    fn a_saved_file_loads_and_saves_unchanged() {
        let settings: Settings = serde_json::from_str(SAVED).unwrap();
        assert_eq!(settings.provider, Provider::Codex);
        let saved: serde_json::Value = serde_json::from_str(SAVED).unwrap();
        assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    }

    #[test]
    fn an_unknown_provider_keeps_the_other_settings() {
        let settings: Settings =
            serde_json::from_str(&SAVED.replace("codex\"", "gemini\"")).unwrap();
        assert_eq!(settings.provider, Provider::OpenRouter);
        assert_eq!(settings.model, "a/b");
        assert_eq!(settings.history_limit, 5);
    }
}
