use crate::ai::codex_auth::{
    self, ensure_fresh_access, read_auth, refresh_access, resolve_account_id,
};
use crate::ai::lines;
use crate::ai::research;
use crate::ai::subprocess::Cli;
use crate::ai::{AiSource, ChatRequest, ChatResponse, ProviderStatus, transcript};
use serde_json::{Value, json};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const CLI: Cli = Cli {
    name: "the Codex CLI",
    binary: "codex",
    override_env: "CODEX_BIN",
    home_folders: &[".codex/bin", ".local/bin", ".npm-global/bin"],
    login_hint: "Run `codex login` first.",
};
const CLOSING: &str = "Answer the final USER message using the conversation above. Cite web \
                       sources as [domain](url).";
const RESPONSES_URL: &str = "https://chatgpt.com/backend-api/codex/responses";
const CLIENT_VERSION: &str = "1.0.0";
const CLI_MISSING: &str = "Codex CLI is not installed. Install it and run `codex login`, or \
                           switch the Codex transport to Direct.";

pub fn default_model() -> &'static str {
    crate::settings::DEFAULT_CODEX_MODEL
}

pub fn status(transport: &str) -> ProviderStatus {
    let cli = CLI.detect();
    let cli_ready = cli.as_ref().is_some_and(|path| cli_logged_in(path));
    status_for(transport, cli.as_deref(), cli_ready, codex_auth::exists())
}

fn status_for(
    transport: &str,
    cli: Option<&Path>,
    cli_ready: bool,
    has_auth: bool,
) -> ProviderStatus {
    let transport = transport.trim().to_ascii_lowercase();
    let mode = match transport.as_str() {
        "cli" => "cli",
        "direct" => "direct",
        _ => {
            if cli_ready {
                "cli"
            } else if has_auth {
                "direct"
            } else if cli.is_some() {
                "cli"
            } else {
                "unavailable"
            }
        }
    };

    match mode {
        "cli" => {
            let Some(path) = cli else {
                return ProviderStatus {
                    available: false,
                    logged_in: false,
                    mode: "unavailable".to_string(),
                    hint: CLI_MISSING.to_string(),
                };
            };
            ProviderStatus {
                available: true,
                logged_in: cli_ready,
                mode: "cli".to_string(),
                hint: if cli_ready {
                    format!("Codex CLI detected at {}", path.display())
                } else {
                    "Codex CLI detected but not logged in. Run `codex login`.".to_string()
                },
            }
        }
        "direct" => ProviderStatus {
            available: true,
            logged_in: true,
            mode: "direct".to_string(),
            hint: "Using the ChatGPT/Codex login from ~/.codex/auth.json".to_string(),
        },
        _ => ProviderStatus {
            available: false,
            logged_in: false,
            mode: "unavailable".to_string(),
            hint: "No Codex CLI or ~/.codex/auth.json found. Install Codex and run `codex login`."
                .to_string(),
        },
    }
}

/// Stream a Codex response. `auto` prefers the official CLI when installed and otherwise
/// uses the same ChatGPT OAuth session as `~/.codex/auth.json`.
pub async fn stream<F>(
    request: &ChatRequest,
    transport: &str,
    cancel: Arc<AtomicBool>,
    mut on_content: F,
) -> Result<ChatResponse, String>
where
    F: FnMut(&str) + Send + 'static,
{
    let transport = resolve_transport(transport)?;
    if transport == "cli" {
        let request = request.clone();
        return tauri::async_runtime::spawn_blocking(move || {
            stream_cli(&request, cancel, &mut on_content)
        })
        .await
        .map_err(|error| error.to_string())?;
    }
    stream_direct(request, cancel, on_content).await
}

fn resolve_transport(transport: &str) -> Result<String, String> {
    let transport = transport.trim().to_ascii_lowercase();
    match transport.as_str() {
        "cli" => {
            if CLI.detect().is_none() {
                return Err(CLI_MISSING.to_string());
            }
            Ok("cli".to_string())
        }
        "direct" => {
            if !codex_auth::exists() {
                return Err("No ~/.codex/auth.json found. Run `codex login` first.".to_string());
            }
            Ok("direct".to_string())
        }
        _ => {
            if CLI
                .detect()
                .as_ref()
                .is_some_and(|path| cli_logged_in(path))
            {
                Ok("cli".to_string())
            } else if codex_auth::exists() {
                Ok("direct".to_string())
            } else if CLI.detect().is_some() {
                Ok("cli".to_string())
            } else {
                Err(
                    "Codex is not available. Install the Codex CLI and run `codex login`."
                        .to_string(),
                )
            }
        }
    }
}

fn cli_logged_in(path: &Path) -> bool {
    Command::new(path)
        .args(["login", "status"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn stream_cli<F>(
    request: &ChatRequest,
    cancel: Arc<AtomicBool>,
    on_content: &mut F,
) -> Result<ChatResponse, String>
where
    F: FnMut(&str),
{
    let path = CLI
        .detect()
        .ok_or_else(|| "Codex CLI is not installed.".to_string())?;
    let model = if request.model.trim().is_empty() {
        default_model().to_string()
    } else {
        request.model.clone()
    };
    let mut command = Command::new(path);
    command
        .arg("exec")
        .arg("--json")
        .arg("--sandbox")
        .arg("read-only")
        .arg("--skip-git-repo-check")
        .arg("--model")
        .arg(model)
        .arg("-c")
        .arg(if request.web {
            "web_search=\"live\""
        } else {
            "web_search=\"disabled\""
        })
        .arg(transcript(&request.messages, CLOSING))
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY");

    let mut answer = ChatResponse::default();
    let exit = CLI.run(&mut command, cancel, |event| {
        apply_cli_event(event, &mut answer)
    })?;
    if !exit.status.success() {
        return Err(format!(
            "Codex CLI exited with {}: {}",
            exit.status, exit.stderr
        ));
    }
    if answer.text.trim().is_empty() {
        return Err(format!("Codex CLI returned no answer. {}", exit.stderr));
    }
    on_content(&answer.text);
    answer.sources = research::extract_sources(&answer.text);
    Ok(answer)
}

/// Codex may first say what it is about to do. Only its last message is the answer.
fn apply_cli_event(value: &Value, answer: &mut ChatResponse) -> Result<(), String> {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "item.completed" => {
            let item = value.get("item").unwrap_or(&Value::Null);
            let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
            if item_type == "agent_message" {
                if let Some(message) = item.get("text").and_then(Value::as_str)
                    && !message.is_empty()
                {
                    answer.text = message.to_string();
                }
            } else if item_type.contains("web_search") {
                answer.web_searches += 1;
            }
        }
        "message" => {
            if value.get("role").and_then(Value::as_str) == Some("assistant")
                && let Some(content) = value.get("content").and_then(Value::as_array)
            {
                let mut chunk = String::new();
                for part in content {
                    if let Some(piece) = part.get("text").and_then(Value::as_str) {
                        chunk.push_str(piece);
                    }
                }
                if !chunk.is_empty() {
                    answer.text = chunk;
                }
            }
        }
        "error" => {
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Codex CLI error");
            return Err(message.to_string());
        }
        _ => {}
    }
    Ok(())
}

async fn stream_direct<F>(
    request: &ChatRequest,
    cancel: Arc<AtomicBool>,
    mut on_content: F,
) -> Result<ChatResponse, String>
where
    F: FnMut(&str),
{
    let mut auth = read_auth()?;
    let mut access = ensure_fresh_access(&mut auth).await?;
    let account_id = resolve_account_id(&auth, &access);
    let mut response = post_responses(&access, account_id.as_deref(), request).await?;

    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        eprintln!("[onlyleague] codex: access token rejected, refreshing once");
        access = refresh_access(&mut auth).await?;
        let account_id = resolve_account_id(&auth, &access);
        response = post_responses(&access, account_id.as_deref(), request).await?;
    }

    if !response.status().is_success() {
        let status = response.status();
        let raw = response.text().await.unwrap_or_default();
        return Err(format!(
            "Codex HTTP {status}: {}. Try running `codex login` again.",
            raw.chars().take(800).collect::<String>()
        ));
    }

    let mut answer = ChatResponse::default();
    let mut commentary = None;
    lines::read_events(response, &cancel, |event| {
        apply_event(event, &mut answer, &mut commentary, &mut on_content)
    })
    .await?;
    if answer.text.trim().is_empty() {
        return Err("Codex returned no answer. Try again.".to_string());
    }
    let cited = research::extract_sources(&answer.text);
    answer.sources = research::merge_sources(answer.sources, cited);
    Ok(answer)
}

/// `commentary` is the id of a message that says what Codex is about to do. It is not part of
/// the answer.
fn apply_event(
    value: &Value,
    answer: &mut ChatResponse,
    commentary: &mut Option<String>,
    on_content: &mut impl FnMut(&str),
) -> Result<(), String> {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");

    match kind {
        "response.output_item.added" => {
            let item = value.get("item").unwrap_or(&Value::Null);
            if item.get("phase").and_then(Value::as_str) == Some("commentary") {
                *commentary = item.get("id").and_then(Value::as_str).map(str::to_string);
            }
        }
        "response.output_text.delta" => {
            let id = value.get("item_id").and_then(Value::as_str);
            if let Some(delta) = value.get("delta").and_then(Value::as_str)
                && !delta.is_empty()
                && (id.is_none() || id != commentary.as_deref())
            {
                answer.text.push_str(delta);
                on_content(delta);
            }
        }
        "response.web_search_call.completed" => {
            answer.web_searches += 1;
        }
        "response.output_item.done" => {
            let item = value.get("item").unwrap_or(&Value::Null);
            collect_search_call_sources(item, answer);
            collect_message_sources(item, answer);
        }
        "response.completed" => {
            if let Some(response) = value.get("response") {
                for item in response
                    .get("output")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    collect_search_call_sources(item, answer);
                }
                if let Some(requests) = response
                    .get("tool_usage")
                    .and_then(|usage| usage.get("web_search"))
                    .and_then(|search| search.get("num_requests"))
                    .and_then(Value::as_u64)
                {
                    answer.web_searches = requests as u32;
                }
            }
        }
        "response.failed" | "response.incomplete" => {
            let message = value
                .get("response")
                .and_then(|response| response.get("error"))
                .or_else(|| value.get("error"))
                .map(|error| error.to_string())
                .unwrap_or_else(|| kind.to_string());
            return Err(format!("Codex response failed: {message}"));
        }
        "error" => {
            return Err(format!("Codex error: {value}"));
        }
        _ => {}
    }
    Ok(())
}

fn collect_search_call_sources(item: &Value, answer: &mut ChatResponse) {
    if item.get("type").and_then(Value::as_str) != Some("web_search_call") {
        return;
    }
    for source in item
        .get("action")
        .and_then(|action| action.get("sources"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let url = source
            .get("url")
            .or_else(|| source.get("link"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !url.starts_with("http") {
            continue;
        }
        let title = source
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(url)
            .to_string();
        answer.add_source(AiSource {
            title,
            url: url.to_string(),
        });
    }
}

/// The Responses API attaches `url_citation` annotations to the final message.
fn collect_message_sources(item: &Value, answer: &mut ChatResponse) {
    for content in item
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for annotation in content
            .get("annotations")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            // The Responses API puts `url` and `title` on the annotation itself; Chat
            // Completions nests them under `url_citation`.
            let citation = annotation.get("url_citation").unwrap_or(annotation);
            let url = citation.get("url").and_then(Value::as_str).unwrap_or("");
            if !url.starts_with("http") {
                continue;
            }
            let title = citation
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or(url)
                .to_string();
            answer.add_source(AiSource {
                title,
                url: url.to_string(),
            });
        }
    }
}

async fn post_responses(
    access: &str,
    account_id: Option<&str>,
    request: &ChatRequest,
) -> Result<reqwest::Response, String> {
    let input = request
        .messages
        .iter()
        .filter(|message| message.role != "system")
        .map(|message| {
            let content_type = if message.role == "assistant" {
                "output_text"
            } else {
                "input_text"
            };
            json!({
                "type": "message",
                "role": message.role,
                "content": [{ "type": content_type, "text": message.content }]
            })
        })
        .collect::<Vec<_>>();
    let mut body = json!({
        "model": request.model,
        "instructions": request.system(),
        "input": input,
        "stream": true,
        "store": false,
        "reasoning": { "effort": request.reasoning_effort.as_deref().unwrap_or("high") },
        "text": { "verbosity": "low" }
    });
    if request.web {
        body["tools"] = json!([{ "type": "web_search" }]);
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(150))
        .build()
        .map_err(|error| error.to_string())?;
    let mut builder = client
        .post(RESPONSES_URL)
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {access}"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::ACCEPT, "text/event-stream")
        .header("originator", "codex_cli_rs")
        .header("version", CLIENT_VERSION)
        .header(
            reqwest::header::USER_AGENT,
            format!("codex_cli_rs/{CLIENT_VERSION} (macOS; arm64) OnlyLeague"),
        )
        .json(&body);
    if let Some(account_id) = account_id.filter(|id| !id.is_empty()) {
        builder = builder.header("chatgpt-account-id", account_id);
    }
    builder.send().await.map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::ChatMessage;

    #[test]
    fn choosing_the_cli_without_codex_installed_is_not_a_crash() {
        let status = status_for("cli", None, false, true);
        assert!(!status.available);
        assert_eq!(status.hint, CLI_MISSING);
        assert_eq!(status_for("auto", None, false, true).mode, "direct");
        assert_eq!(status_for("auto", None, false, false).mode, "unavailable");
    }

    #[test]
    fn reads_citations_and_search_sources_from_responses_events() {
        let mut answer = ChatResponse::default();
        for event in [
            r#"{"type":"response.output_item.done","item":{"type":"web_search_call","action":{"type":"search","sources":[{"type":"url","url":"https://u.gg/a"}]}}}"#,
            r#"{"type":"response.output_item.done","item":{"type":"message","content":[{"type":"output_text","text":"x","annotations":[{"type":"url_citation","start_index":0,"end_index":1,"url":"https://u.gg/b","title":"B"}]}]}}"#,
        ] {
            let event = serde_json::from_str(event).unwrap();
            apply_event(&event, &mut answer, &mut None, &mut |_| {}).unwrap();
        }
        let urls: Vec<_> = answer
            .sources
            .iter()
            .map(|source| source.url.as_str())
            .collect();
        assert_eq!(urls, ["https://u.gg/a", "https://u.gg/b"]);
        assert_eq!(answer.sources[1].title, "B");
    }

    #[test]
    fn only_the_last_cli_message_is_the_answer() {
        let mut answer = ChatResponse::default();
        for event in [
            json!({ "type": "item.completed", "item": { "type": "agent_message", "text": "I'll check." } }),
            json!({ "type": "item.completed", "item": { "type": "web_search" } }),
            json!({ "type": "item.completed", "item": { "type": "agent_message", "text": "Build: x" } }),
        ] {
            apply_cli_event(&event, &mut answer).unwrap();
        }
        assert_eq!(answer.text, "Build: x");
        assert_eq!(answer.web_searches, 1);
    }

    #[test]
    fn commentary_is_left_out_of_a_direct_answer() {
        let mut answer = ChatResponse::default();
        let mut commentary = None;
        let mut shown = String::new();
        for event in [
            json!({ "type": "response.output_item.added", "item": { "type": "message", "id": "a", "phase": "commentary" } }),
            json!({ "type": "response.output_text.delta", "item_id": "a", "delta": "I'll check." }),
            json!({ "type": "response.output_item.added", "item": { "type": "message", "id": "b", "phase": "final_answer" } }),
            json!({ "type": "response.output_text.delta", "item_id": "b", "delta": "Build: x" }),
        ] {
            apply_event(&event, &mut answer, &mut commentary, &mut |text| {
                shown.push_str(text)
            })
            .unwrap();
        }
        assert_eq!(answer.text, "Build: x");
        assert_eq!(shown, "Build: x");
    }

    #[test]
    fn transcript_includes_every_role() {
        let messages = vec![
            ChatMessage::system("rules"),
            ChatMessage::user("question"),
            ChatMessage::assistant("answer"),
        ];
        let text = transcript(&messages, CLOSING);
        assert!(text.contains("SYSTEM:\nrules"));
        assert!(text.contains("USER:\nquestion"));
        assert!(text.contains("ASSISTANT:\nanswer"));
    }

    #[test]
    #[ignore = "hits the live ChatGPT/Codex backend with the local auth.json"]
    fn live_codex_direct_smoke() {
        let request = ChatRequest {
            model: default_model().to_string(),
            messages: vec![
                ChatMessage::system(
                    "You are a terse League coach. Use web search and cite sources as \
                     [domain](url).",
                ),
                ChatMessage::user(
                    "What is Ahri mid's best first item on the current patch? One short \
                     sentence with a source.",
                ),
            ],
            max_tokens: 6000,
            reasoning_effort: Some("low".to_string()),
            web: true,
        };
        let result = tauri::async_runtime::block_on(stream(
            &request,
            "direct",
            Arc::new(AtomicBool::new(false)),
            |_| {},
        ))
        .unwrap();
        assert!(!result.text.trim().is_empty());
        assert!(result.web_searches > 0, "expected native web search");
        assert!(!result.sources.is_empty(), "expected cited sources");
    }
}
