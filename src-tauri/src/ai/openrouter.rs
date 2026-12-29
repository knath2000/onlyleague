use crate::ai::lines;
use crate::ai::{AiSource, ChatRequest, ChatResponse};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const ENDPOINT: &str = "https://openrouter.ai/api/v1/chat/completions";

/// Stream a chat completion from OpenRouter.
pub async fn stream<F>(
    api_key: &str,
    request: &ChatRequest,
    cancel: Arc<AtomicBool>,
    mut on_content: F,
) -> Result<ChatResponse, String>
where
    F: FnMut(&str),
{
    // Explicit "high" effort keeps behavior consistent across providers; several models
    // default to max effort (MiniMax M4), which can consume the whole token budget. The
    // max_tokens cap must cover reasoning tokens + the visible answer.
    let mut body = json!({
        "model": request.model,
        "messages": request.messages,
        "stream": true,
        "max_tokens": request.max_tokens,
        "temperature": 0.5
    });
    if let Some(effort) = &request.reasoning_effort {
        body["reasoning"] = json!({ "effort": effort });
    }
    if request.web {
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
                "allowed_domains": crate::ai::research::allowed_domains()
            }
        }]);
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(150))
        .build()
        .map_err(|error| error.to_string())?;

    eprintln!(
        "[onlyleague] openrouter: sending request model={}",
        request.model
    );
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

    let mut answer = ChatResponse::default();
    lines::read_events(response, &cancel, |event| {
        apply_event(event, &mut answer, &mut on_content)
    })
    .await?;
    eprintln!(
        "[onlyleague] openrouter: stream done text={} sources={} web_searches={}",
        answer.text.len(),
        answer.sources.len(),
        answer.web_searches
    );
    if answer.text.trim().is_empty() {
        return Err("OpenRouter returned no response text. Try again.".to_string());
    }
    Ok(answer)
}

fn apply_event(
    value: &Value,
    answer: &mut ChatResponse,
    on_content: &mut impl FnMut(&str),
) -> Result<(), String> {
    if let Some(error) = value.get("error") {
        return Err(format!("OpenRouter error: {error}"));
    }

    if let Some(count) = value
        .get("usage")
        .and_then(|usage| usage.get("server_tool_use_details"))
        .and_then(|details| details.get("web_search_requests"))
        .and_then(Value::as_u64)
    {
        answer.web_searches = count as u32;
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
        answer.text.push_str(content);
        on_content(content);
    }

    if let Some(annotations) = delta.get("annotations").and_then(Value::as_array) {
        for annotation in annotations {
            if let Some(source) = annotation_to_source(annotation) {
                answer.add_source(source);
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
    use crate::ai::ChatMessage;

    fn ask(
        api_key: &str,
        model: &str,
        user: &str,
        (web, max_tokens, effort): (bool, u32, Option<&str>),
        on_content: impl FnMut(&str),
    ) -> ChatResponse {
        let request = ChatRequest {
            model: model.to_string(),
            messages: vec![
                ChatMessage::system("You are a terse test assistant."),
                ChatMessage::user(user),
            ],
            max_tokens,
            reasoning_effort: effort.map(str::to_string),
            web,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        tauri::async_runtime::block_on(stream(api_key, &request, cancel, on_content)).unwrap()
    }

    #[test]
    fn reads_text_sources_and_search_count_from_events() {
        let mut answer = ChatResponse::default();
        let mut streamed = String::new();
        let citation = json!({ "url_citation": { "url": "https://u.gg/a", "title": "A" } });
        for event in [
            json!({ "choices": [{ "delta": { "content": "Build ", "reasoning": "hmm" } }] }),
            json!({ "choices": [{ "delta": { "content": "Luden", "annotations": [citation, citation] } }] }),
            json!({ "usage": { "server_tool_use_details": { "web_search_requests": 2 } } }),
        ] {
            apply_event(&event, &mut answer, &mut |token| streamed.push_str(token)).unwrap();
        }
        assert_eq!(answer.text, "Build Luden");
        assert_eq!(streamed, answer.text);
        assert_eq!(answer.sources.len(), 1);
        assert_eq!(answer.web_searches, 2);
        let error = json!({ "error": { "message": "no credit" } });
        assert!(apply_event(&error, &mut answer, &mut |_| {}).is_err());
    }

    #[test]
    #[ignore = "hits the live OpenRouter API"]
    fn live_stream_smoke() {
        let api_key = crate::keychain::import_from_opencode().unwrap();
        let mut streamed = String::new();
        let result = ask(
            &api_key,
            "deepseek/deepseek-v4.1-flash-1017",
            "Reply with exactly: OK",
            (false, 200, None),
            |token| streamed.push_str(token),
        );

        assert!(result.text.contains("OK"));
        assert_eq!(result.text, streamed);
    }

    #[test]
    #[ignore = "hits the live OpenRouter API"]
    fn live_web_search_smoke() {
        let api_key = crate::keychain::OPENROUTER
            .get()
            .or_else(|| crate::keychain::import_from_opencode().ok())
            .expect("an OpenRouter key in the Keychain");
        let result = ask(
            &api_key,
            "deepseek/deepseek-v4.1-flash-1017",
            "What is the best first core item for Ahri mid on the current patch? \
                 Answer in one sentence with a source.",
            (true, 800, None),
            |_| {},
        );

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
        let api_key = crate::keychain::OPENROUTER
            .get()
            .or_else(|| crate::keychain::import_from_opencode().ok())
            .expect("an OpenRouter key in the Keychain");
        let result = ask(
            &api_key,
            "google/gemini-3.8-flash",
            "What is the best first core item for Ahri mid on patch 16.23.1? \
                 Answer in one short sentence with a source.",
            (true, 6000, Some("high")),
            |_| {},
        );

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
        let api_key = crate::keychain::OPENROUTER
            .get()
            .or_else(|| crate::keychain::import_from_opencode().ok())
            .expect("an OpenRouter key in the Keychain");
        let result = ask(
            &api_key,
            "minimax/minimax-m4",
            "What is the best first core item for Ahri mid on patch 16.23.1? \
                 Answer in one short sentence with a source.",
            (true, 6000, Some("high")),
            |_| {},
        );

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
