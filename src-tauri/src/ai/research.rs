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

/// Every site that may be used as a source, primary sites first.
pub fn allowed_domains() -> Vec<&'static str> {
    [&PRIMARY_DOMAINS[..], &SECONDARY_DOMAINS[..]].concat()
}

/// Keep primary results dominant so the injected block does not get diluted.
const PRIMARY_RESULT_CAP: usize = 6;
const SECONDARY_RESULT_CAP: usize = 2;
const SNIPPET_LENGTH: usize = 700;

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
pub async fn gather(mode: &str, api_key: Option<&str>, query: &str, patch: &str) -> Research {
    let mode = mode.trim().to_ascii_lowercase();
    if mode == "off" {
        return Research::default();
    }

    if let Some(engine) = Engine::from_mode(&mode) {
        return match api_key.filter(|key| !key.is_empty()) {
            Some(key) => engine.research(key, query, patch).await,
            None => Research::default(),
        };
    }

    // `auto`, `native`, and `openrouter` all mean the provider's own search.
    Research {
        native: matches!(mode.as_str(), "auto" | "native" | "openrouter"),
        ..Research::default()
    }
}

/// A direct search API. They differ only in the request and in how a result is read.
#[derive(Debug, Clone, Copy)]
enum Engine {
    Exa,
    Parallel,
    Firecrawl,
}

impl Engine {
    fn from_mode(mode: &str) -> Option<Self> {
        match mode {
            "exa" => Some(Self::Exa),
            "parallel" => Some(Self::Parallel),
            "firecrawl" => Some(Self::Firecrawl),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Exa => "exa",
            Self::Parallel => "parallel",
            Self::Firecrawl => "firecrawl",
        }
    }

    /// Search both tiers at the same time.
    async fn research(self, key: &str, query: &str, patch: &str) -> Research {
        let objective = format!("{query}. Prefer u.gg and Mobalytics build pages.");
        let (primary, secondary) = futures_util::future::join(
            self.search(
                key,
                self.body(query, &objective, &PRIMARY_DOMAINS, PRIMARY_RESULT_CAP),
            ),
            self.search(
                key,
                self.body(query, query, &SECONDARY_DOMAINS, SECONDARY_RESULT_CAP),
            ),
        )
        .await;
        tiered_research(self.name(), primary, secondary, patch)
    }

    /// `objective` is the goal in words, which only Parallel uses.
    fn body(self, query: &str, objective: &str, domains: &[&str], limit: usize) -> Value {
        match self {
            Self::Exa => json!({
                "query": query,
                "numResults": limit,
                "includeDomains": domains,
                "contents": { "text": { "maxCharacters": SNIPPET_LENGTH } }
            }),
            Self::Parallel => json!({
                "objective": objective,
                "search_queries": [query],
                "max_results": limit,
                "max_chars_per_result": SNIPPET_LENGTH,
                "source_policy": { "include_domains": domains }
            }),
            Self::Firecrawl => json!({
                "query": query,
                "limit": limit,
                "includeDomains": domains,
                "scrapeOptions": { "formats": ["markdown"] }
            }),
        }
    }

    async fn search(self, key: &str, body: Value) -> Result<Vec<SearchResult>, String> {
        let request = reqwest::Client::builder()
            .timeout(Duration::from_secs(25))
            .build()
            .map_err(|error| error.to_string())?;
        let request = match self {
            Self::Exa => request
                .post("https://api.exa.ai/search")
                .header("x-api-key", key),
            Self::Parallel => request
                .post("https://api.parallel.ai/v1beta/search")
                .header("x-api-key", key),
            Self::Firecrawl => request
                .post("https://api.firecrawl.dev/v1/search")
                .bearer_auth(key),
        };
        let response = request
            .json(&body)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        if !response.status().is_success() {
            let status = response.status();
            let raw = response.text().await.unwrap_or_default();
            return Err(format!("HTTP {status}: {raw}"));
        }
        let value = response.json().await.map_err(|error| error.to_string())?;
        Ok(self.results(&value))
    }

    fn results(self, value: &Value) -> Vec<SearchResult> {
        let list = match self {
            Self::Exa | Self::Parallel => &value["results"],
            Self::Firecrawl => &value["data"],
        };
        list.as_array()
            .into_iter()
            .flatten()
            .map(|result| {
                let text = |key: &str| result[key].as_str().unwrap_or("").to_string();
                (text("title"), text("url"), self.snippet(result))
            })
            .collect()
    }

    fn snippet(self, result: &Value) -> String {
        let (first, second) = match self {
            Self::Exa => ("text", "summary"),
            Self::Parallel => ("excerpts", "text"),
            Self::Firecrawl => ("description", "markdown"),
        };
        match result.get(first).or_else(|| result.get(second)) {
            Some(Value::Array(excerpts)) => excerpts
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" … "),
            other => other.and_then(Value::as_str).unwrap_or("").to_string(),
        }
    }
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
        let snippet: String = snippet.chars().take(SNIPPET_LENGTH).collect();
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
        .map(|host| host_matches(&host, &allowed_domains()))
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
    fn reads_the_results_of_every_search_engine() {
        let expected = [(
            "Ahri".to_string(),
            "https://u.gg/a".to_string(),
            "one … two".to_string(),
        )];
        let page = json!({ "title": "Ahri", "url": "https://u.gg/a" });
        for (engine, list, key, snippet) in [
            (Engine::Exa, "results", "text", json!("one … two")),
            (Engine::Exa, "results", "summary", json!("one … two")),
            (
                Engine::Parallel,
                "results",
                "excerpts",
                json!(["one", "two"]),
            ),
            (Engine::Parallel, "results", "text", json!("one … two")),
            (Engine::Firecrawl, "data", "description", json!("one … two")),
            (Engine::Firecrawl, "data", "markdown", json!("one … two")),
        ] {
            let mut result = page.clone();
            result[key] = snippet;
            assert_eq!(
                engine.results(&json!({ list: [result] })),
                expected,
                "{engine:?} {key}"
            );
            assert!(engine.results(&json!({})).is_empty());
        }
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
