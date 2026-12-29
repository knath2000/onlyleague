use crate::ai::lines::LineBuffer;
use crate::ai::research;
use crate::ai::subprocess::CliProcess;
use crate::ai::{AiSource, ChatMessage, ChatRequest, ChatResponse, ProviderStatus};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
const RESPONSES_URL: &str = "https://chatgpt.com/backend-api/codex/responses";
const CLIENT_VERSION: &str = "1.0.0";
const CLI_MISSING: &str = "Codex CLI is not installed. Install it and run `codex login`, or \
                           switch the Codex transport to Direct.";

pub fn default_model() -> &'static str {
    crate::settings::DEFAULT_CODEX_MODEL
}

pub fn status(transport: &str) -> ProviderStatus {
    let cli = detect_cli();
    let auth = auth_path().filter(|path| path.exists());
    let cli_ready = cli.as_ref().is_some_and(|path| cli_logged_in(path));
    status_for(transport, cli.as_deref(), cli_ready, auth.is_some())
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
            if detect_cli().is_none() {
                return Err(CLI_MISSING.to_string());
            }
            Ok("cli".to_string())
        }
        "direct" => {
            if auth_path().filter(|path| path.exists()).is_none() {
                return Err("No ~/.codex/auth.json found. Run `codex login` first.".to_string());
            }
            Ok("direct".to_string())
        }
        _ => {
            if detect_cli()
                .as_ref()
                .is_some_and(|path| cli_logged_in(path))
            {
                Ok("cli".to_string())
            } else if auth_path().filter(|path| path.exists()).is_some() {
                Ok("direct".to_string())
            } else if detect_cli().is_some() {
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

fn detect_cli() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("CODEX_BIN") {
        candidates.push(PathBuf::from(path));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        candidates.push(home.join(".codex/bin/codex"));
        candidates.push(home.join(".local/bin/codex"));
        candidates.push(home.join(".npm-global/bin/codex"));
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin/codex"));
    candidates.push(PathBuf::from("/usr/local/bin/codex"));
    candidates.push(PathBuf::from("codex"));
    candidates.into_iter().find(|path| is_executable(path))
}

fn is_executable(path: &Path) -> bool {
    if path.is_absolute() {
        return path.is_file();
    }
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                let candidate = dir.join(path);
                candidate.is_file()
            })
        })
        .unwrap_or(false)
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

fn auth_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex/auth.json"))
}

fn stream_cli<F>(
    request: &ChatRequest,
    cancel: Arc<AtomicBool>,
    on_content: &mut F,
) -> Result<ChatResponse, String>
where
    F: FnMut(&str),
{
    let path = detect_cli().ok_or_else(|| "Codex CLI is not installed.".to_string())?;
    let model = if request.model.trim().is_empty() {
        default_model().to_string()
    } else {
        request.model.clone()
    };
    let prompt = transcript(&request.messages);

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
        .arg(prompt)
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut process = CliProcess::spawn(&mut command, cancel.clone(), Duration::from_secs(180))
        .map_err(|error| {
            format!("Could not start the Codex CLI: {error}. Run `codex login` first.")
        })?;
    let stdout = process
        .child
        .stdout
        .take()
        .ok_or_else(|| "Codex CLI produced no output.".to_string())?;
    let stderr = process.child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            let mut buffer = String::new();
            let _ = BufReader::new(stderr).read_to_string(&mut buffer);
            buffer
        })
    });

    let mut text = String::new();
    let mut web_searches = 0u32;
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
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "item.completed" => {
                let item = value.get("item").unwrap_or(&Value::Null);
                let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
                if item_type == "agent_message" {
                    if let Some(message) = item.get("text").and_then(Value::as_str)
                        && !message.is_empty()
                    {
                        text.push_str(message);
                        on_content(message);
                    }
                } else if item_type.contains("web_search") {
                    web_searches += 1;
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
                        text.push_str(&chunk);
                        on_content(&chunk);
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
    }

    let status = process.wait().map_err(|error| error.to_string())?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Stopped.".to_string());
    }
    let stderr = stderr
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if !status.success() {
        return Err(format!("Codex CLI exited with {status}: {}", stderr.trim()));
    }
    if text.trim().is_empty() {
        return Err(format!("Codex CLI returned no answer. {}", stderr.trim()));
    }

    let sources = research::extract_sources(&text);
    Ok(ChatResponse {
        text,
        sources,
        web_searches,
    })
}

fn transcript(messages: &[ChatMessage]) -> String {
    let mut out = String::new();
    for message in messages {
        let label = match message.role.as_str() {
            "system" => "SYSTEM",
            "assistant" => "ASSISTANT",
            _ => "USER",
        };
        out.push_str(label);
        out.push_str(":\n");
        out.push_str(&message.content);
        out.push_str("\n\n");
    }
    out.push_str(
        "Answer the final USER message using the conversation above. Cite web sources as \
         [domain](url).",
    );
    out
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

    let mut buffer = LineBuffer::default();
    let mut text = String::new();
    let mut sources: Vec<AiSource> = Vec::new();
    let mut web_searches = 0u32;

    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if cancel.load(Ordering::Relaxed) {
            return Err("Stopped.".to_string());
        }
        for line in buffer.push(&chunk) {
            process_sse_line(
                &line,
                &mut text,
                &mut sources,
                &mut web_searches,
                &mut on_content,
            )?;
        }
    }
    if let Some(line) = buffer.finish() {
        process_sse_line(
            &line,
            &mut text,
            &mut sources,
            &mut web_searches,
            &mut on_content,
        )?;
    }

    if text.trim().is_empty() {
        return Err("Codex returned no answer. Try again.".to_string());
    }
    let sources = research::merge_sources(sources, research::extract_sources(&text));
    Ok(ChatResponse {
        text,
        sources,
        web_searches,
    })
}

fn process_sse_line<F>(
    line: &str,
    text: &mut String,
    sources: &mut Vec<AiSource>,
    web_searches: &mut u32,
    on_content: &mut F,
) -> Result<(), String>
where
    F: FnMut(&str),
{
    let line = line.trim();
    let Some(data) = line.strip_prefix("data:") else {
        return Ok(());
    };
    let data = data.trim();
    if data == "[DONE]" {
        return Ok(());
    }
    let Ok(value) = serde_json::from_str::<Value>(data) else {
        return Ok(());
    };
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");

    match kind {
        "response.output_text.delta" => {
            if let Some(delta) = value.get("delta").and_then(Value::as_str)
                && !delta.is_empty()
            {
                text.push_str(delta);
                on_content(delta);
            }
        }
        "response.web_search_call.completed" => {
            *web_searches += 1;
        }
        "response.output_item.done" => {
            let item = value.get("item").unwrap_or(&Value::Null);
            collect_search_call_sources(item, sources);
            collect_message_sources(item, sources);
        }
        "response.completed" => {
            if let Some(response) = value.get("response") {
                for item in response
                    .get("output")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    collect_search_call_sources(item, sources);
                }
                if let Some(requests) = response
                    .get("tool_usage")
                    .and_then(|usage| usage.get("web_search"))
                    .and_then(|search| search.get("num_requests"))
                    .and_then(Value::as_u64)
                {
                    *web_searches = requests as u32;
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

fn collect_search_call_sources(item: &Value, sources: &mut Vec<AiSource>) {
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
        if !sources.iter().any(|existing| existing.url == url) {
            sources.push(AiSource {
                title,
                url: url.to_string(),
            });
        }
    }
}

/// The Responses API attaches `url_citation` annotations to the final message.
fn collect_message_sources(item: &Value, sources: &mut Vec<AiSource>) {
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
            if !sources.iter().any(|existing| existing.url == url) {
                sources.push(AiSource {
                    title,
                    url: url.to_string(),
                });
            }
        }
    }
}

async fn post_responses(
    access: &str,
    account_id: Option<&str>,
    request: &ChatRequest,
) -> Result<reqwest::Response, String> {
    let instructions = request
        .messages
        .iter()
        .filter(|message| message.role == "system")
        .map(|message| message.content.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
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
        "instructions": instructions,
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

struct AuthFile {
    path: PathBuf,
    value: Value,
}

fn read_auth() -> Result<AuthFile, String> {
    let path = auth_path().ok_or_else(|| "HOME is not set.".to_string())?;
    let raw = std::fs::read_to_string(&path).map_err(|_| {
        "No ~/.codex/auth.json found. Install Codex and run `codex login` first.".to_string()
    })?;
    let value: Value = serde_json::from_str(&raw)
        .map_err(|error| format!("Could not parse ~/.codex/auth.json: {error}"))?;
    Ok(AuthFile { path, value })
}

fn token(value: &Value, key: &str) -> Option<String> {
    value
        .get("tokens")
        .and_then(|tokens| tokens.get(key))
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
}

fn resolve_account_id(auth: &AuthFile, access: &str) -> Option<String> {
    token(&auth.value, "account_id")
        .or_else(|| {
            token(&auth.value, "id_token")
                .as_deref()
                .and_then(account_id_from_id_token)
        })
        .or_else(|| account_id_from_id_token(access))
}

fn account_id_from_id_token(id_token: &str) -> Option<String> {
    let payload = jwt_payload(id_token)?;
    payload
        .get("https://api.openai.com/auth")
        .and_then(|auth| auth.get("chatgpt_account_id"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn token_expiry(token: &str) -> Option<i64> {
    jwt_payload(token)?.get("exp").and_then(Value::as_i64)
}

async fn ensure_fresh_access(auth: &mut AuthFile) -> Result<String, String> {
    let access = token(&auth.value, "access_token")
        .ok_or_else(|| "~/.codex/auth.json has no access token. Run `codex login`.".to_string())?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    if token_expiry(&access).is_some_and(|expiry| expiry > now + 120) {
        return Ok(access);
    }
    refresh_access(auth).await
}

async fn refresh_access(auth: &mut AuthFile) -> Result<String, String> {
    let refresh = token(&auth.value, "refresh_token")
        .ok_or_else(|| "Codex login has expired. Run `codex login` again.".to_string())?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .post(TOKEN_URL)
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
            ("client_id", CLIENT_ID),
        ])
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let raw = response.text().await.unwrap_or_default();
        return Err(format!(
            "Could not refresh the Codex login (HTTP {status}). Run `codex login` again. {}",
            raw.chars().take(400).collect::<String>()
        ));
    }
    let tokens: Value = response.json().await.map_err(|error| error.to_string())?;
    let access = tokens
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| "Codex refresh returned no access token.".to_string())?
        .to_string();

    if !auth.value.get("tokens").is_some_and(Value::is_object) {
        auth.value["tokens"] = json!({});
    }
    auth.value["tokens"]["access_token"] = json!(access);
    if let Some(refresh) = tokens.get("refresh_token").and_then(Value::as_str) {
        auth.value["tokens"]["refresh_token"] = json!(refresh);
    }
    if let Some(id_token) = tokens.get("id_token").and_then(Value::as_str) {
        auth.value["tokens"]["id_token"] = json!(id_token);
    }
    let raw = serde_json::to_string_pretty(&auth.value).map_err(|error| error.to_string())?;
    replace_private_file(&auth.path, &raw)
        .map_err(|error| format!("Could not save refreshed Codex login: {error}"))?;
    eprintln!("[onlyleague] codex: refreshed ChatGPT access token");
    Ok(access)
}

/// Replace a secret file in one step, so an interrupted write cannot leave it half-written.
fn replace_private_file(path: &Path, contents: &str) -> std::io::Result<()> {
    // Follow a symlinked auth.json instead of replacing the link.
    let path = std::fs::canonicalize(path)?;
    let temporary = path.with_extension(format!("onlyleague-{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&temporary);
    let result = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)
        .and_then(|mut file| {
            file.write_all(contents.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temporary, &path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut text = String::new();
        let mut sources = Vec::new();
        let mut searches = 0;
        for line in [
            r#"data: {"type":"response.output_item.done","item":{"type":"web_search_call","action":{"type":"search","sources":[{"type":"url","url":"https://u.gg/a"}]}}}"#,
            r#"data: {"type":"response.output_item.done","item":{"type":"message","content":[{"type":"output_text","text":"x","annotations":[{"type":"url_citation","start_index":0,"end_index":1,"url":"https://u.gg/b","title":"B"}]}]}}"#,
        ] {
            process_sse_line(line, &mut text, &mut sources, &mut searches, &mut |_| {}).unwrap();
        }
        let urls: Vec<_> = sources.iter().map(|source| source.url.as_str()).collect();
        assert_eq!(urls, ["https://u.gg/a", "https://u.gg/b"]);
        assert_eq!(sources[1].title, "B");
    }

    #[test]
    fn login_file_is_replaced_whole_and_stays_private() {
        use std::os::unix::fs::PermissionsExt;
        let directory =
            std::env::temp_dir().join(format!("onlyleague-auth-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let real = directory.join("real.json");
        let link = directory.join("auth.json");
        std::fs::write(&real, "old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        replace_private_file(&link, "new").unwrap();

        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(real.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn transcript_includes_every_role() {
        let messages = vec![
            ChatMessage::system("rules"),
            ChatMessage::user("question"),
            ChatMessage::assistant("answer"),
        ];
        let text = transcript(&messages);
        assert!(text.contains("SYSTEM:\nrules"));
        assert!(text.contains("USER:\nquestion"));
        assert!(text.contains("ASSISTANT:\nanswer"));
    }

    #[test]
    fn decodes_jwt_payload() {
        // {"exp": 123, "https://api.openai.com/auth":{"chatgpt_account_id":"abc"}}
        let payload = URL_SAFE_NO_PAD
            .encode(br#"{"exp":123,"https://api.openai.com/auth":{"chatgpt_account_id":"abc"}}"#);
        let token = format!("header.{payload}.signature");
        assert_eq!(token_expiry(&token), Some(123));
        assert_eq!(account_id_from_id_token(&token).as_deref(), Some("abc"));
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
