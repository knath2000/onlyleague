pub mod claude_code;
pub mod codex;
pub mod codex_auth;
pub mod context;
pub mod conversation;
pub mod lines;
pub mod oauth;
pub mod openrouter;
pub mod prompt;
pub mod provider;
pub mod research;
pub mod subprocess;

use provider::Provider;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiSource {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AiStatus {
    #[default]
    Idle,
    Streaming,
    Done,
    Error,
}

/// A provider-agnostic chat message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".to_string(),
            content: content.into(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
        }
    }
}

/// A request handed to a provider adapter. `messages` always starts with the system
/// message so every provider receives the same transcript.
#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub max_tokens: u32,
    pub reasoning_effort: Option<String>,
    /// Ask the provider to use its own native web search when supported.
    pub web: bool,
}

impl ChatRequest {
    /// All system messages as one text, for providers that take instructions separately.
    pub fn system(&self) -> String {
        self.messages
            .iter()
            .filter(|message| message.role == "system")
            .map(|message| message.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

/// Flatten a conversation into one prompt for a CLI, ending with `closing`.
pub fn transcript<'a>(
    messages: impl IntoIterator<Item = &'a ChatMessage>,
    closing: &str,
) -> String {
    let mut out = String::new();
    for message in messages {
        let label = match message.role.as_str() {
            "system" => "SYSTEM",
            "assistant" => "ASSISTANT",
            _ => "USER",
        };
        out.push_str(&format!("{label}:\n{}\n\n", message.content));
    }
    out.push_str(closing);
    out
}

/// A provider's answer. Adapters fill it in while the answer streams.
#[derive(Debug, Clone, Default)]
pub struct ChatResponse {
    pub text: String,
    pub sources: Vec<AiSource>,
    pub web_searches: u32,
}

impl ChatResponse {
    fn add_source(&mut self, source: AiSource) {
        if !self.sources.iter().any(|known| known.url == source.url) {
            self.sources.push(source);
        }
    }
}

/// One completed follow-up exchange.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTurn {
    pub provider: Provider,
    pub question: String,
    pub answer: String,
    pub sources: Vec<AiSource>,
    pub web_searches: u32,
    pub at: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiState {
    pub status: AiStatus,
    /// Who answers the initial build. Follow-ups keep their own.
    pub provider: Provider,
    /// The finished game this is about. Not set for builds.
    pub match_id: Option<String>,
    pub style: String,
    /// The question typed with the initial build request, so Retry can send it again.
    pub note: String,
    /// The initial build answer.
    pub text: String,
    pub sources: Vec<AiSource>,
    /// Number of web searches for the initial answer.
    pub web_searches: u32,
    pub error: Option<String>,
    /// Completed follow-up turns, oldest first.
    pub turns: Vec<AiTurn>,
    /// The follow-up currently being answered, if any.
    pub pending_question: Option<String>,
    /// The follow-up that stopped or failed last, so Retry can send it again.
    pub failed_question: Option<String>,
    /// Partial text for the in-flight answer. Kept when the request stops or fails.
    pub streaming_text: String,
}

impl Default for AiState {
    fn default() -> Self {
        Self {
            status: AiStatus::Idle,
            provider: Provider::default(),
            match_id: None,
            style: String::new(),
            note: String::new(),
            text: String::new(),
            sources: Vec::new(),
            web_searches: 0,
            error: None,
            turns: Vec::new(),
            pending_question: None,
            failed_question: None,
            streaming_text: String::new(),
        }
    }
}

impl AiState {
    /// Record a failed or stopped request. What was written so far stays in `streaming_text`.
    fn fail(&mut self, message: &str) {
        self.failed_question = self.pending_question.take();
        self.status = AiStatus::Error;
        self.error = Some(message.to_string());
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    pub available: bool,
    pub logged_in: bool,
    /// `cli`, `direct`, or `unavailable`.
    pub mode: String,
    pub hint: String,
}
