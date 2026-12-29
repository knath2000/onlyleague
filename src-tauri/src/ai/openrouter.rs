use crate::ai::{AiSource, ChatMessage};
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "https://openrouter.ai/api/v1/chat/completions";

#[derive(Debug, Clone, Copy)]
pub struct StreamOptions {
    pub web: bool,
    pub max_tokens: u32,
    pub reasoning_effort: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct StreamResult {
    pub text: String,
    pub sources: Vec<AiSource>,
    /// Number of web searches the model performed via the server tool.
    pub web_searches: u32,
}

/// Stream a chat completion from OpenRouter. Content deltas go to `on_content`, reasoning
/// deltas (DeepSeek/other reasoning models) go to `on_reasoning`.
pub async fn stream<F, G>(
    api_key: &str,
    model: &str,
    messages: &[ChatMessage],
    options: StreamOptions,
    mut on_content: F,
    mut on_reasoning: G,
) -> Result<StreamResult, String>
where
    F: FnMut(&str),
    G: FnMut(&str),
{
    // Explicit "high" effort keeps behavior consistent across providers; several models
    // default to max effort (MiniMax M4), which can consume the whole token budget. The
    // max_tokens cap must cover reasoning tokens + the visible answer.
    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
        "max_tokens": options.max_tokens,
        "temperature": 0.5
    });
    if let Some(effort) = options.reasoning_effort {
        body["reasoning"] = json!({ "effort": effort });
    }
    if options.web {
        // Server tool: the model decides when/how often to search, and may search several
        // times when the first results are thin. Runs server-side in OpenRouter (Exa for
        // DeepSeek), so there is no client tool loop. `allowed_domains` is a filter, not a
        // ranking, so u.gg/Mobalytics priority is applied through the research query and
        // system prompt (see `research_query` and `initial_system`).
        body["tools"] = json!([{
            "type": "openrouter:web_search",
            "parameters": {
                "engine": "exa",
                "max_results": 5,
                "max_uses": 2,
                "max_total_results": 10,
                "allowed_domains": crate::ai::research::ALLOWED_DOMAINS
            }
        }]);
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(150))
        .build()
        .map_err(|error| error.to_string())?;

    eprintln!("[onlyleague] openrouter: sending request model={model}");
    let response = client
        .post(ENDPOINT)
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {api_key}"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header("X-Title", "OnlyLeague")
        .json(&body)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    eprintln!("[onlyleague] openrouter: HTTP {}", response.status());

    if !response.status().is_success() {
        let status = response.status();
        let raw = response.text().await.unwrap_or_default();
        return Err(format!("OpenRouter HTTP {status}: {raw}"));
    }

    let mut buffer = String::new();
    let mut text = String::new();
    let mut sources: Vec<AiSource> = Vec::new();
    let mut web_searches = 0u32;
    let mut response = response;
    let mut saw_chunk = false;

    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if !saw_chunk {
            saw_chunk = true;
            eprintln!("[onlyleague] openrouter: first chunk received");
        }
        buffer.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(position) = buffer.find('\n') {
            let line: String = buffer.drain(..=position).collect();
            process_line(
                &line,
                &mut text,
                &mut sources,
                &mut web_searches,
                &mut on_content,
                &mut on_reasoning,
            )?;
        }
    }

    eprintln!(
        "[onlyleague] openrouter: stream done text={} sources={} web_searches={}",
        text.len(),
        sources.len(),
        web_searches
    );

    if !buffer.trim().is_empty() {
        process_line(
            &buffer,
            &mut text,
            &mut sources,
            &mut web_searches,
            &mut on_content,
            &mut on_reasoning,
        )?;
    }

    if text.trim().is_empty() {
        return Err("OpenRouter returned no response text. Try again.".to_string());
    }

    Ok(StreamResult {
        text,
        sources,
        web_searches,
    })
}

fn process_line<F, G>(
    line: &str,
    text: &mut String,
    sources: &mut Vec<AiSource>,
    web_searches: &mut u32,
    on_content: &mut F,
    on_reasoning: &mut G,
) -> Result<(), String>
where
    F: FnMut(&str),
    G: FnMut(&str),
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

    if let Some(error) = value.get("error") {
        return Err(format!("OpenRouter error: {error}"));
    }

    if let Some(count) = value
        .get("usage")
        .and_then(|usage| usage.get("server_tool_use_details"))
        .and_then(|details| details.get("web_search_requests"))
        .and_then(Value::as_u64)
    {
        *web_searches = count as u32;
    }

    if let Some(reasoning) = value
        .get("usage")
        .and_then(|usage| usage.get("completion_tokens_details"))
        .and_then(|details| details.get("reasoning_tokens"))
        .and_then(Value::as_u64)
    {
        eprintln!("[onlyleague] openrouter: reasoning_tokens={reasoning}");
    }

    if let Some(reason) = value
        .get("choices")
        .and_then(|choices| choices.get(0))
        .and_then(|choice| choice.get("finish_reason"))
        .and_then(Value::as_str)
        && !reason.is_empty()
    {
        eprintln!("[onlyleague] openrouter: finish_reason={reason}");
    }

    let Some(delta) = value
        .get("choices")
        .and_then(|choices| choices.get(0))
        .and_then(|choice| choice.get("delta"))
    else {
        return Ok(());
    };

    if let Some(content) = delta.get("content").and_then(Value::as_str)
        && !content.is_empty()
    {
        text.push_str(content);
        on_content(content);
    }

    if let Some(reasoning) = delta.get("reasoning").and_then(Value::as_str)
        && !reasoning.is_empty()
    {
        on_reasoning(reasoning);
    }

    if let Some(annotations) = delta.get("annotations").and_then(Value::as_array) {
        for annotation in annotations {
            if let Some(source) = annotation_to_source(annotation)
                && !sources.iter().any(|existing| existing.url == source.url)
            {
                sources.push(source);
            }
        }
    }

    Ok(())
}

fn annotation_to_source(value: &Value) -> Option<AiSource> {
    let citation = value.get("url_citation")?;
    let url = citation.get("url").and_then(Value::as_str)?.to_string();
    let title = citation
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or(&url)
        .to_string();
    Some(AiSource { title, url })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(user: &str) -> Vec<ChatMessage> {
        vec![
            ChatMessage::system("You are a terse test assistant."),
            ChatMessage::user(user),
        ]
    }

    #[test]
    #[ignore = "hits the live OpenRouter API"]
    fn live_stream_smoke() {
        let api_key = crate::keychain::import_from_opencode().unwrap();
        let mut streamed = String::new();
        let result = tauri::async_runtime::block_on(stream(
            &api_key,
            "deepseek/deepseek-v4.1-flash-1017",
            &messages("Reply with exactly: OK"),
            StreamOptions {
                web: false,
                max_tokens: 200,
                reasoning_effort: None,
            },
            |token| streamed.push_str(token),
            |_| {},
        ))
        .unwrap();

        assert!(result.text.contains("OK"));
        assert_eq!(result.text, streamed);
    }

    #[test]
    #[ignore = "hits the live OpenRouter API"]
    fn live_web_search_smoke() {
        let api_key = crate::keychain::load()
            .or_else(|| crate::keychain::import_from_opencode().ok())
            .expect("an OpenRouter key in the Keychain");
        let result = tauri::async_runtime::block_on(stream(
            &api_key,
            "deepseek/deepseek-v4.1-flash-1017",
            &messages(
                "What is the best first core item for Ahri mid on the current patch? \
                 Answer in one sentence with a source.",
            ),
            StreamOptions {
                web: true,
                max_tokens: 800,
                reasoning_effort: None,
            },
            |_| {},
            |_| {},
        ))
        .unwrap();

        assert!(!result.text.trim().is_empty());
        assert!(
            result.web_searches > 0,
            "expected at least one web search, got 0"
        );
        assert!(
            !result.sources.is_empty(),
            "expected url_citation sources, got none"
        );
    }

    #[test]
    #[ignore = "hits the live OpenRouter API"]
    fn live_gemini_web_search_smoke() {
        let api_key = crate::keychain::load()
            .or_else(|| crate::keychain::import_from_opencode().ok())
            .expect("an OpenRouter key in the Keychain");
        let result = tauri::async_runtime::block_on(stream(
            &api_key,
            "google/gemini-3.8-flash",
            &messages(
                "What is the best first core item for Ahri mid on patch 16.23.1? \
                 Answer in one short sentence with a source.",
            ),
            StreamOptions {
                web: true,
                max_tokens: 6000,
                reasoning_effort: Some("high"),
            },
            |_| {},
            |_| {},
        ))
        .unwrap();

        assert!(!result.text.trim().is_empty());
        assert!(
            result.web_searches > 0,
            "expected at least one web search, got 0"
        );
        assert!(
            !result.sources.is_empty(),
            "expected url_citation sources, got none"
        );
    }

    #[test]
    #[ignore = "hits the live OpenRouter API"]
    fn live_minimax_web_search_smoke() {
        let api_key = crate::keychain::load()
            .or_else(|| crate::keychain::import_from_opencode().ok())
            .expect("an OpenRouter key in the Keychain");
        let result = tauri::async_runtime::block_on(stream(
            &api_key,
            "minimax/minimax-m4",
            &messages(
                "What is the best first core item for Ahri mid on patch 16.23.1? \
                 Answer in one short sentence with a source.",
            ),
            StreamOptions {
                web: true,
                max_tokens: 6000,
                reasoning_effort: Some("high"),
            },
            |_| {},
            |_| {},
        ))
        .unwrap();

        assert!(!result.text.trim().is_empty());
        assert!(
            result.web_searches > 0,
            "expected at least one web search, got 0"
        );
        assert!(
            !result.sources.is_empty(),
            "expected url_citation sources, got none"
        );
    }
}
