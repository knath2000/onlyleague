use crate::ai::{ChatRequest, ChatResponse, claude_code, codex, openrouter};
use crate::settings::{DEFAULT_CODEX_MODEL, DEFAULT_MODEL, Settings};
use crate::state;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tauri::AppHandle;

const OPENROUTER_MISSING: &str = "OpenRouter is not connected. Add a key in Settings.";

/// Who answers. Saved and sent to the panel as `openrouter`, `codex` or `claude-code`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String")]
pub enum Provider {
    #[default]
    #[serde(rename = "openrouter")]
    OpenRouter,
    #[serde(rename = "codex")]
    Codex,
    #[serde(rename = "claude-code")]
    ClaudeCode,
}

impl From<String> for Provider {
    /// An unknown name falls back to the default, so it cannot invalidate the other settings.
    fn from(name: String) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "openrouter" => Self::OpenRouter,
            "codex" => Self::Codex,
            "claude-code" | "claude" => Self::ClaudeCode,
            _ => {
                eprintln!("[onlyleague] unknown AI provider {name:?}, using OpenRouter");
                Self::default()
            }
        }
    }
}

impl Provider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenRouter => "openrouter",
            Self::Codex => "codex",
            Self::ClaudeCode => "claude-code",
        }
    }

    /// The model chosen in Settings. Empty means the Claude Code default.
    pub fn model(self, settings: &Settings) -> String {
        let (chosen, default) = match self {
            Self::OpenRouter => (&settings.model, DEFAULT_MODEL),
            Self::Codex => (&settings.model_codex, DEFAULT_CODEX_MODEL),
            Self::ClaudeCode => (&settings.model_claude, ""),
        };
        match chosen.trim() {
            "" => default.to_string(),
            model => model.to_string(),
        }
    }

    /// Explain what is missing if a request cannot be sent yet.
    pub fn ensure_ready(self, app: &AppHandle, settings: &Settings) -> Result<(), String> {
        let status = match self {
            Self::OpenRouter => {
                return state::openrouter_key(app)
                    .map(|_| ())
                    .ok_or_else(|| OPENROUTER_MISSING.to_string());
            }
            Self::Codex => codex::status(&settings.codex_transport),
            Self::ClaudeCode => claude_code::status(),
        };
        if status.available && status.logged_in {
            Ok(())
        } else {
            Err(status.hint)
        }
    }

    pub async fn stream<F>(
        self,
        app: &AppHandle,
        settings: &Settings,
        request: &ChatRequest,
        cancel: Arc<AtomicBool>,
        on_content: F,
    ) -> Result<ChatResponse, String>
    where
        F: FnMut(&str) + Send + 'static,
    {
        match self {
            Self::OpenRouter => {
                let key =
                    state::openrouter_key(app).ok_or_else(|| OPENROUTER_MISSING.to_string())?;
                openrouter::stream(&key, request, cancel, on_content).await
            }
            Self::Codex => {
                codex::stream(request, &settings.codex_transport, cancel, on_content).await
            }
            Self::ClaudeCode => claude_code::stream(request, cancel, on_content).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_survive_saving_and_loading() {
        for provider in [Provider::OpenRouter, Provider::Codex, Provider::ClaudeCode] {
            let saved = serde_json::to_string(&provider).unwrap();
            assert_eq!(saved, format!("\"{}\"", provider.as_str()));
            assert_eq!(serde_json::from_str::<Provider>(&saved).unwrap(), provider);
        }
        assert_eq!(Provider::from(" Claude ".to_string()), Provider::ClaudeCode);
    }

    #[test]
    fn an_empty_model_means_the_default() {
        let mut settings = Settings {
            model: " ".to_string(),
            ..Settings::default()
        };
        assert_eq!(Provider::OpenRouter.model(&settings), DEFAULT_MODEL);
        assert_eq!(Provider::Codex.model(&settings), DEFAULT_CODEX_MODEL);
        assert_eq!(Provider::ClaudeCode.model(&settings), "");
        settings.model_codex = " custom ".to_string();
        assert_eq!(Provider::Codex.model(&settings), "custom");
    }
}
