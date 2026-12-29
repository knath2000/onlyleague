use crate::ai::research;
use crate::ai::subprocess::Cli;
use crate::ai::{ChatMessage, ChatRequest, ChatResponse, ProviderStatus, transcript};
use serde_json::Value;
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const CLI: Cli = Cli {
    name: "Claude Code",
    binary: "claude",
    override_env: "CLAUDE_BIN",
    home_folders: &[".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin"],
    login_hint: "Run `claude` to log in first.",
};
const CLOSING: &str = "Answer the final USER message. Cite web sources as [domain](url). Do not \
                       modify files or run shell commands.";

pub fn status() -> ProviderStatus {
    let Some(path) = CLI.detect() else {
        return ProviderStatus {
            available: false,
            logged_in: false,
            mode: "unavailable".to_string(),
            hint: "Claude Code CLI not found. Install it and run `claude` to log in.".to_string(),
        };
    };
    let logged_in = logged_in();
    ProviderStatus {
        available: true,
        logged_in,
        mode: "cli".to_string(),
        hint: if logged_in {
            format!("Claude Code detected at {}", path.display())
        } else {
            "Claude Code detected but not logged in. Run `claude` and sign in.".to_string()
        },
    }
}

/// Run the unmodified official Claude Code CLI using the user's existing login. The app
/// never reads or stores Anthropic tokens.
pub async fn stream<F>(
    request: &ChatRequest,
    cancel: Arc<AtomicBool>,
    on_content: F,
) -> Result<ChatResponse, String>
where
    F: FnMut(&str) + Send + 'static,
{
    let request = request.clone();
    tauri::async_runtime::spawn_blocking(move || stream_blocking(&request, cancel, on_content))
        .await
        .map_err(|error| error.to_string())?
}

fn stream_blocking<F>(
    request: &ChatRequest,
    cancel: Arc<AtomicBool>,
    mut on_content: F,
) -> Result<ChatResponse, String>
where
    F: FnMut(&str),
{
    let path = CLI.detect().ok_or_else(|| {
        "Claude Code CLI is not installed. Install it and run `claude` to log in.".to_string()
    })?;
    let system = request.system();

    let mut command = Command::new(path);
    command
        .arg("-p")
        .arg(prompt(&request.messages))
        .arg("--output-format")
        .arg("stream-json")
        .arg("--verbose")
        .arg("--include-partial-messages")
        .arg("--permission-mode")
        .arg("plan");
    if !request.model.trim().is_empty() {
        command.arg("--model").arg(&request.model);
    }
    if !system.trim().is_empty() {
        command.arg("--append-system-prompt").arg(system);
    }
    if request.web {
        command
            .arg("--allowedTools")
            .arg("WebSearch")
            .arg("WebFetch");
    } else {
        command
            .arg("--disallowedTools")
            .arg("WebSearch")
            .arg("WebFetch");
    }
    command
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN");

    let mut partial = String::new();
    let mut assistant_text = String::new();
    let mut final_result: Option<String> = None;
    let mut result_error: Option<String> = None;
    let mut searches = HashSet::new();

    let exit = CLI.run(&mut command, cancel, |value| {
        match value.get("type").and_then(Value::as_str).unwrap_or("") {
            "stream_event" => {
                let event = value.get("event").unwrap_or(&Value::Null);
                if event.get("type").and_then(Value::as_str) == Some("content_block_start")
                    && let Some(block) = event.get("content_block")
                {
                    record_search(block, &mut searches);
                }
                if event.get("type").and_then(Value::as_str) == Some("content_block_delta")
                    && let Some(delta) = event.get("delta")
                    && delta.get("type").and_then(Value::as_str) == Some("text_delta")
                    && let Some(text) = delta.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    partial.push_str(text);
                    on_content(text);
                }
            }
            "assistant" => {
                if let Some(content) = value
                    .get("message")
                    .and_then(|message| message.get("content"))
                    .and_then(Value::as_array)
                {
                    let mut text = String::new();
                    for part in content {
                        record_search(part, &mut searches);
                        if let Some(piece) = part.get("text").and_then(Value::as_str) {
                            text.push_str(piece);
                        }
                    }
                    if !text.is_empty() {
                        assistant_text = text;
                    }
                }
            }
            "result" => {
                if value
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    result_error = Some(
                        value
                            .get("result")
                            .and_then(Value::as_str)
                            .unwrap_or("Claude Code returned an error.")
                            .to_string(),
                    );
                } else if let Some(result) = value.get("result").and_then(Value::as_str) {
                    final_result = Some(result.to_string());
                }
            }
            _ => {}
        }
        Ok(())
    })?;
    if let Some(error) = result_error {
        return Err(error);
    }
    if !exit.status.success() && partial.is_empty() && final_result.is_none() {
        return Err(format!(
            "Claude Code exited with {}: {}",
            exit.status, exit.stderr
        ));
    }

    let text = if !partial.is_empty() {
        partial
    } else if let Some(result) = final_result.filter(|result| !result.trim().is_empty()) {
        on_content(&result);
        result
    } else if !assistant_text.trim().is_empty() {
        on_content(&assistant_text);
        assistant_text
    } else {
        return Err(format!("Claude Code returned no answer. {}", exit.stderr));
    };

    let sources = research::extract_sources(&text);
    Ok(ChatResponse {
        text,
        sources,
        web_searches: searches.len() as u32,
    })
}

/// Note a web search by its tool-call id. The CLI reports each call twice: when it starts
/// streaming and again in the complete message.
fn record_search(block: &Value, searches: &mut HashSet<String>) {
    if block.get("type").and_then(Value::as_str) == Some("tool_use")
        && block.get("name").and_then(Value::as_str) == Some("WebSearch")
        && let Some(id) = block.get("id").and_then(Value::as_str)
    {
        searches.insert(id.to_string());
    }
}

/// The system messages go to the CLI separately.
fn prompt(messages: &[ChatMessage]) -> String {
    transcript(
        messages.iter().filter(|message| message.role != "system"),
        CLOSING,
    )
}

fn logged_in() -> bool {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    home.as_ref().is_some_and(|home| {
        home.join(".claude.json").exists()
            || home.join(".claude/.credentials.json").exists()
            || home.join(".config/claude/credentials.json").exists()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_web_search_is_counted_once() {
        let started = json!({ "type": "tool_use", "id": "toolu_1", "name": "WebSearch" });
        let complete = json!({
            "type": "tool_use", "id": "toolu_1", "name": "WebSearch", "input": { "query": "ahri" }
        });
        let second = json!({ "type": "tool_use", "id": "toolu_2", "name": "WebSearch" });
        let other = json!({ "type": "tool_use", "id": "toolu_3", "name": "WebFetch" });
        let mut searches = HashSet::new();
        for block in [&started, &complete, &second, &other] {
            record_search(block, &mut searches);
        }
        assert_eq!(searches.len(), 2);
    }

    #[test]
    fn transcript_skips_system_messages() {
        let messages = vec![
            ChatMessage::system("rules"),
            ChatMessage::user("question"),
            ChatMessage::assistant("answer"),
        ];
        let text = prompt(&messages);
        assert!(!text.contains("rules"));
        assert!(text.contains("USER:\nquestion"));
        assert!(text.contains("ASSISTANT:\nanswer"));
    }
}
