use crate::ai::research;
use crate::ai::subprocess::CliProcess;
use crate::ai::{ChatMessage, ChatRequest, ChatResponse, ProviderStatus};
use serde_json::Value;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub fn status() -> ProviderStatus {
    let Some(path) = detect_cli() else {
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
    let path = detect_cli().ok_or_else(|| {
        "Claude Code CLI is not installed. Install it and run `claude` to log in.".to_string()
    })?;
    let prompt = transcript(&request.messages);
    let system = request
        .messages
        .iter()
        .filter(|message| message.role == "system")
        .map(|message| message.content.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");

    let mut command = Command::new(path);
    command
        .arg("-p")
        .arg(prompt)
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
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut process = CliProcess::spawn(&mut command, cancel.clone(), Duration::from_secs(180))
        .map_err(|error| {
            format!("Could not start Claude Code: {error}. Run `claude` to log in first.")
        })?;
    let stdout = process
        .child
        .stdout
        .take()
        .ok_or_else(|| "Claude Code produced no output.".to_string())?;
    let stderr = process.child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            let mut buffer = String::new();
            let _ = BufReader::new(stderr).read_to_string(&mut buffer);
            buffer
        })
    });

    let mut partial = String::new();
    let mut assistant_text = String::new();
    let mut final_result: Option<String> = None;
    let mut result_error: Option<String> = None;
    let mut searches = HashSet::new();

    for line in BufReader::new(stdout).lines() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Stopped.".to_string());
        }
        let Ok(line) = line else { continue };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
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
    }

    let status = process.wait().map_err(|error| error.to_string())?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Stopped.".to_string());
    }
    let stderr = stderr
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if let Some(error) = result_error {
        return Err(error);
    }
    if !status.success() && partial.is_empty() && final_result.is_none() {
        return Err(format!(
            "Claude Code exited with {status}: {}",
            stderr.trim()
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
        return Err(format!("Claude Code returned no answer. {}", stderr.trim()));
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

fn transcript(messages: &[ChatMessage]) -> String {
    let mut out = String::new();
    for message in messages {
        if message.role == "system" {
            continue;
        }
        let label = if message.role == "assistant" {
            "ASSISTANT"
        } else {
            "USER"
        };
        out.push_str(label);
        out.push_str(":\n");
        out.push_str(&message.content);
        out.push_str("\n\n");
    }
    out.push_str(
        "Answer the final USER message. Cite web sources as [domain](url). Do not modify files \
         or run shell commands.",
    );
    out
}

fn detect_cli() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("CLAUDE_BIN") {
        candidates.push(PathBuf::from(path));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        candidates.push(home.join(".local/bin/claude"));
        candidates.push(home.join(".claude/local/claude"));
        candidates.push(home.join(".npm-global/bin/claude"));
        candidates.push(home.join(".bun/bin/claude"));
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin/claude"));
    candidates.push(PathBuf::from("/usr/local/bin/claude"));
    candidates.push(PathBuf::from("claude"));
    candidates.into_iter().find(|path| is_executable(path))
}

fn is_executable(path: &Path) -> bool {
    if path.is_absolute() {
        return path.is_file();
    }
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(path).is_file()))
        .unwrap_or(false)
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
        let text = transcript(&messages);
        assert!(!text.contains("rules"));
        assert!(text.contains("USER:\nquestion"));
        assert!(text.contains("ASSISTANT:\nanswer"));
    }
}
