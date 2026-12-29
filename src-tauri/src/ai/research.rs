use crate::ai::AiSource;
use serde_json::{Value, json};
use std::time::Duration;

/// Primary build sites. These are searched first and rank ahead of everything else.
pub const PRIMARY_DOMAINS: [&str; 2] = ["u.gg", "mobalytics.gg"];

/// Fallback build/reference sites, used only to fill gaps left by the primary tier.
pub const SECONDARY_DOMAINS: [&str; 6] = [
    "op.gg",
    "lolalytics.com",
    "leagueoflegends.com",
    "wiki.leagueoflegends.com",
    "metasrc.com",
    "leagueoflegends.fandom.com",
];

pub const ALLOWED_DOMAINS: [&str; 8] = [
    "u.gg",
    "mobalytics.gg",
    "op.gg",
    "lolalytics.com",
    "leagueoflegends.com",
    "wiki.leagueoflegends.com",
    "metasrc.com",
    "leagueoflegends.fandom.com",
];

/// Keep primary results dominant so the injected block does not get diluted.
const PRIMARY_RESULT_CAP: usize = 6;
const SECONDARY_RESULT_CAP: usize = 2;

type SearchResult = (String, String, String);

#[derive(Debug, Clone, Default)]
pub struct Research {
    /// The provider should run its own native web search.
    pub native: bool,
    /// Markdown appended to the final user prompt with pre-fetched results.
    pub block: String,
    /// Sources gathered by the direct search API.
    pub sources: Vec<AiSource>,
    /// Number of direct search API calls (not the number of results).
    pub searches: u32,
}

/// Decide how to ground the answer in current web data.
///
/// `auto` uses OpenRouter's server-side search for OpenRouter and native provider
/// search for Codex/Claude. Explicit `exa`/`parallel`/`firecrawl` modes use a direct
/// search API so every provider can share the same research.
pub async fn gather(
    provider: &str,
    mode: &str,
    api_key: Option<&str>,
    query: &str,
    patch: &str,
) -> Research {
    let mode = mode.trim().to_ascii_lowercase();
    if mode == "off" {
        return Research::default();
    }

    let direct = matches!(mode.as_str(), "exa" | "parallel" | "firecrawl");
    if direct {
        let Some(key) = api_key.filter(|key| !key.is_empty()) else {
            return Research::default();
        };
        return match mode.as_str() {
            "exa" => fetch_exa(key, query, patch).await,
            "parallel" => fetch_parallel(key, query, patch).await,
            "firecrawl" => fetch_firecrawl(key, query, patch).await,
            _ => Research::default(),
        };
    }

    // `auto`, `native`, and `openrouter` are native-search modes.
    let native = match provider {
        "openrouter" => matches!(mode.as_str(), "auto" | "openrouter" | "native"),
        "codex" | "claude-code" => matches!(mode.as_str(), "auto" | "native" | "openrouter"),
        _ => false,
    };
    Research {
        native,
        ..Research::default()
    }
}

async fn fetch_exa(key: &str, query: &str, patch: &str) -> Research {
    let (primary, secondary) = futures_util::future::join(
        exa_search(key, query, &PRIMARY_DOMAINS, PRIMARY_RESULT_CAP),
        exa_search(key, query, &SECONDARY_DOMAINS, SECONDARY_RESULT_CAP),
    )
    .await;
    tiered_research("exa", primary, secondary, patch)
}

async fn exa_search(
    key: &str,
    query: &str,
    domains: &[&str],
    num_results: usize,
) -> Result<Vec<SearchResult>, String> {
    let body = json!({
        "query": query,
        "numResults": num_results,
        "includeDomains": domains,
        "contents": { "text": { "maxCharacters": 700 } }
    });
    let value = post_search("https://api.exa.ai/search", Some(("x-api-key", key)), &body).await?;
    let results = value
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(results
        .iter()
        .map(|result| {
            let title = result
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let url = result
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let snippet = result
                .get("text")
                .or_else(|| result.get("summary"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            (title, url, snippet)
        })
        .collect())
}

async fn fetch_parallel(key: &str, query: &str, patch: &str) -> Research {
    let (primary, secondary) = futures_util::future::join(
        parallel_search(key, query, &PRIMARY_DOMAINS, PRIMARY_RESULT_CAP, true),
        parallel_search(key, query, &SECONDARY_DOMAINS, SECONDARY_RESULT_CAP, false),
    )
    .await;
    tiered_research("parallel", primary, secondary, patch)
}

async fn parallel_search(
    key: &str,
    query: &str,
    domains: &[&str],
    num_results: usize,
    primary: bool,
) -> Result<Vec<SearchResult>, String> {
    let objective = if primary {
        format!("{query}. Prefer u.gg and Mobalytics build pages.")
    } else {
        query.to_string()
    };
    let body = json!({
        "objective": objective,
        "search_queries": [query],
        "max_results": num_results,
        "max_chars_per_result": 700,
        "source_policy": { "include_domains": domains }
    });
    let value = post_search(
        "https://api.parallel.ai/v1beta/search",
        Some(("x-api-key", key)),
        &body,
    )
    .await?;
    let results = value
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(results
        .iter()
        .map(|result| {
            let title = result
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let url = result
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let snippet = result
                .get("excerpts")
                .and_then(Value::as_array)
                .map(|excerpts| {
                    excerpts
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" … ")
                })
                .or_else(|| {
                    result
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_default();
            (title, url, snippet)
        })
        .collect())
}

async fn fetch_firecrawl(key: &str, query: &str, patch: &str) -> Research {
    let (primary, secondary) = futures_util::future::join(
        firecrawl_search(key, query, &PRIMARY_DOMAINS, PRIMARY_RESULT_CAP),
        firecrawl_search(key, query, &SECONDARY_DOMAINS, SECONDARY_RESULT_CAP),
    )
    .await;
    tiered_research("firecrawl", primary, secondary, patch)
}

async fn firecrawl_search(
    key: &str,
    query: &str,
    domains: &[&str],
    num_results: usize,
) -> Result<Vec<SearchResult>, String> {
    let body = json!({
        "query": query,
        "limit": num_results,
        "includeDomains": domains,
        "scrapeOptions": { "formats": ["markdown"] }
    });
    let value = post_search(
        "https://api.firecrawl.dev/v1/search",
        Some(("authorization", &format!("Bearer {key}"))),
        &body,
    )
    .await?;
    let results = value
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(results
        .iter()
        .map(|result| {
            let title = result
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let url = result
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let snippet = result
                .get("description")
                .or_else(|| result.get("markdown"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(700)
                .collect::<String>();
            (title, url, snippet)
        })
        .collect())
}

async fn post_search(
    endpoint: &str,
    header: Option<(&str, &str)>,
    body: &Value,
) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|error| error.to_string())?;
    let mut request = client
        .post(endpoint)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .json(body);
    if let Some((name, value)) = header {
        request = request.header(name, value);
    }
    let response = request.send().await.map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let raw = response.text().await.unwrap_or_default();
        return Err(format!("HTTP {status}: {raw}"));
    }
    response
        .json::<Value>()
        .await
        .map_err(|error| error.to_string())
}

/// Merge the primary and secondary tier searches, then rank primary results first.
fn tiered_research(
    engine: &str,
    primary: Result<Vec<SearchResult>, String>,
    secondary: Result<Vec<SearchResult>, String>,
    patch: &str,
) -> Research {
    let mut results = Vec::new();
    let mut searches = 0;
    match primary {
        Ok(items) => {
            searches += 1;
            results.extend(items);
        }
        Err(error) => eprintln!("[onlyleague] {engine} primary search failed: {error}"),
    }
    match secondary {
        Ok(items) => {
            searches += 1;
            results.extend(items);
        }
        Err(error) => eprintln!("[onlyleague] {engine} secondary search failed: {error}"),
    }
    let mut research = research_from_results(results, patch);
    research.searches = searches;
    research
}

fn research_from_results(results: Vec<SearchResult>, patch: &str) -> Research {
    let mut primary = Vec::new();
    let mut secondary = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    for (title, url, snippet) in results {
        if !is_allowed_url(&url) || seen.iter().any(|existing| existing == &url) {
            continue;
        }
        seen.push(url.clone());
        if is_primary_url(&url) {
            primary.push((title, url, snippet));
        } else {
            secondary.push((title, url, snippet));
        }
    }
    primary.truncate(PRIMARY_RESULT_CAP);
    secondary.truncate(SECONDARY_RESULT_CAP);

    let mut sources = Vec::new();
    let mut lines = Vec::new();
    for (index, (title, url, snippet)) in primary.into_iter().chain(secondary).enumerate() {
        let title = if title.trim().is_empty() {
            host_of(&url).unwrap_or_else(|| url.clone())
        } else {
            title
        };
        sources.push(AiSource {
            title: title.clone(),
            url: url.clone(),
        });
        let snippet = snippet.trim().replace('\n', " ");
        let snippet: String = snippet.chars().take(700).collect();
        lines.push(format!(
            "{}. {title} — {url}\n   {}",
            index + 1,
            if snippet.is_empty() {
                "(no snippet)"
            } else {
                &snippet
            }
        ));
    }

    if lines.is_empty() {
        return Research::default();
    }

    let block = format!(
        "Web research (patch {patch}, pre-fetched; u.gg and Mobalytics prioritized):\n{}\n\n\
         Prefer u.gg and mobalytics.gg as the primary build sources; use the other listed \
         sites only to fill gaps. Cite the sources you rely on as [domain](url); do not \
         invent URLs.",
        lines.join("\n")
    );
    Research {
        native: false,
        block,
        sources,
        searches: 0,
    }
}

/// Pull markdown links and bare URLs out of a model answer.
pub fn extract_sources(text: &str) -> Vec<AiSource> {
    let mut sources: Vec<AiSource> = Vec::new();
    let mut rest = text;

    // [title](https://url)
    while let Some(close_bracket) = rest.find(']') {
        let after = &rest[close_bracket + 1..];
        if let Some(inner) = after.strip_prefix('(')
            && let Some(end) = inner.find(')')
        {
            let url = inner[..end].trim();
            if url.starts_with("http://") || url.starts_with("https://") {
                let before = &rest[..close_bracket];
                let title = before
                    .rfind('[')
                    .map(|start| &before[start + 1..])
                    .unwrap_or("")
                    .trim();
                let title = if title.is_empty() {
                    host_of(url).unwrap_or_else(|| url.to_string())
                } else {
                    title.to_string()
                };
                if !sources.iter().any(|source| source.url == url) {
                    sources.push(AiSource {
                        title,
                        url: url.to_string(),
                    });
                }
            }
        }
        rest = &rest[close_bracket + 1..];
    }

    // Bare URLs, useful for CLI providers that answer without markdown links.
    for token in text.split(|c: char| c.is_whitespace() || c == ')' || c == ']' || c == '}') {
        let url = token.trim_end_matches([',', '.', ';', ':']);
        if (url.starts_with("https://") || url.starts_with("http://"))
            && !sources.iter().any(|source| source.url == url)
        {
            sources.push(AiSource {
                title: host_of(url).unwrap_or_else(|| url.to_string()),
                url: url.to_string(),
            });
        }
    }

    sources
}

pub fn merge_sources(
    mut base: Vec<AiSource>,
    extra: impl IntoIterator<Item = AiSource>,
) -> Vec<AiSource> {
    for source in extra {
        if !base.iter().any(|existing| existing.url == source.url) {
            base.push(source);
        }
    }
    base
}

fn is_allowed_url(url: &str) -> bool {
    host_of(url)
        .map(|host| host_matches(&host, &ALLOWED_DOMAINS))
        .unwrap_or(false)
}

fn is_primary_url(url: &str) -> bool {
    host_of(url)
        .map(|host| host_matches(&host, &PRIMARY_DOMAINS))
        .unwrap_or(false)
}

fn host_matches(host: &str, domains: &[&str]) -> bool {
    domains
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
}

fn host_of(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split('@')
        .next_back()
        .unwrap_or("");
    let host = host.split(':').next().unwrap_or("");
    if host.is_empty() {
        None
    } else {
        Some(host.to_ascii_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_markdown_and_bare_sources_without_duplicates() {
        let text = "Use Malignance ([op.gg](https://op.gg/lol/champions/ahri/build/mid)) \
                    and see https://u.gg/lol/champions/ahri/build?rank=all. \
                    Duplicate: https://op.gg/lol/champions/ahri/build/mid";
        let sources = extract_sources(text);
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].title, "op.gg");
        assert!(sources.iter().any(|source| source.url.contains("u.gg")));
    }

    #[test]
    fn only_allowed_domains_are_kept_in_fetched_research() {
        let research = research_from_results(
            vec![
                (
                    "Ahri build".to_string(),
                    "https://op.gg/lol/champions/ahri/build/mid".to_string(),
                    "core items".to_string(),
                ),
                (
                    "Unrelated".to_string(),
                    "https://example.com/ahri".to_string(),
                    "spam".to_string(),
                ),
            ],
            "16.23.1",
        );
        assert_eq!(research.sources.len(), 1);
        assert!(research.block.contains("patch 16.23.1"));
        assert!(!research.block.contains("example.com"));
    }

    #[test]
    fn host_matching_handles_subdomains() {
        assert!(is_allowed_url("https://www.u.gg/lol/champions/ahri"));
        assert!(is_allowed_url(
            "https://wiki.leagueoflegends.com/en-us/Ahri"
        ));
        assert!(!is_allowed_url("https://notop.gg.example.com/"));
        assert!(is_primary_url("https://mobalytics.gg/lol/champions/ahri"));
        assert!(is_primary_url("https://u.gg/lol/champions/ahri"));
        assert!(!is_primary_url("https://op.gg/lol/champions/ahri"));
    }

    #[test]
    fn primary_sites_rank_before_secondary_and_secondary_is_capped() {
        let research = research_from_results(
            vec![
                (
                    "op.gg".to_string(),
                    "https://op.gg/lol/champions/ahri/build/mid".to_string(),
                    "secondary one".to_string(),
                ),
                (
                    "lolalytics".to_string(),
                    "https://lolalytics.com/lol/ahri/build/".to_string(),
                    "secondary two".to_string(),
                ),
                (
                    "metasrc".to_string(),
                    "https://metasrc.com/lol/champions/ahri/build".to_string(),
                    "secondary three".to_string(),
                ),
                (
                    "u.gg".to_string(),
                    "https://u.gg/lol/champions/ahri/build".to_string(),
                    "primary one".to_string(),
                ),
                (
                    "mobalytics".to_string(),
                    "https://mobalytics.gg/lol/champions/ahri/build".to_string(),
                    "primary two".to_string(),
                ),
            ],
            "16.23.1",
        );

        // Both primary results come first, then at most two secondary results.
        assert_eq!(research.sources.len(), 4);
        assert!(research.sources[0].url.contains("u.gg"));
        assert!(research.sources[1].url.contains("mobalytics.gg"));
        assert!(research.sources[2].url.contains("op.gg"));
        assert!(research.sources[3].url.contains("lolalytics.com"));
        assert!(!research.block.contains("metasrc.com"));
        assert!(research.block.contains("u.gg and Mobalytics prioritized"));
        assert!(research.block.contains("Prefer u.gg and mobalytics.gg"));
    }
}
