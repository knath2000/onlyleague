//! Everything the AI is told, built from plain data.

use crate::ai::context::Context;
use crate::ai::provider::Provider;
use crate::ai::{AiState, ChatMessage};
use serde_json::{Value, json};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

pub const DEFAULT_FOLLOW_UP: &str = "What should I buy next?";

/// Prompt used when the player presses Ask without typing a question.
const DEFAULT_ASK_PROMPT: &str = "Analyze both team comps and user selected/champ and role to give the best item build path for this game";

/// When the AI should search the web before its first answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchRule {
    Verify,
    VerifyBriefly,
    OnlyIfNeeded,
}

impl SearchRule {
    /// Claude Code searches slowly and gets little more than links, so it only searches for what
    /// the app could not supply.
    pub fn for_provider(provider: Provider, context: &Context) -> Self {
        match provider {
            Provider::ClaudeCode if context.has_two_sources => Self::OnlyIfNeeded,
            Provider::ClaudeCode => Self::VerifyBriefly,
            Provider::OpenRouter | Provider::Codex => Self::Verify,
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::Verify => {
                "Use the web search tool to verify the current patch's item and rune data before \
                 answering; search again if the first results are thin."
            }
            Self::VerifyBriefly => {
                "Use the web search tool to verify the current patch's item and rune data before \
                 answering, with at most two searches in total."
            }
            Self::OnlyIfNeeded => {
                "`baseline` and `secondBaseline` were fetched from two sites for this patch just \
                 now, so treat them as verified and cite their `sourceUrl`. Compare them, and \
                 weigh their sample sizes where they disagree. Do not search the web to confirm \
                 them; search at most once, and only if the player's question needs something \
                 they do not contain."
            }
        }
    }
}

/// Sites use the year for the patch: the client's 16.24 is 26.24 there.
fn patch_names(patch: &str) -> String {
    let mut parts = patch.split('.');
    match (
        parts.next().and_then(|major| major.parse::<u32>().ok()),
        parts.next(),
    ) {
        (Some(major), Some(minor)) if major >= 15 => format!(
            "The game is on patch {patch}, which many sites call {}.{minor}.",
            major + 10
        ),
        _ => format!("The game is on patch {patch}."),
    }
}

fn initial_system(patch: &str, rule: SearchRule) -> String {
    if patch == "unknown" {
        "You are OnlyLeague, a concise League of Legends build coach. \
         Analyze both team compositions, the player's champion, and their assigned role. \
         The current patch is unknown: use the web search tool to establish the current patch \
         before recommending items or runes, and state which patch you used. Do not rely on \
         builds from older patches. Use the provided meta baseline (its `source` field names \
         the site it came from) as the starting point and prefer its real item names; adjust \
         only when the requested style, enemy threats, \
         or live game state justify it. For web verification, prefer u.gg and mobalytics.gg and \
         include both in your search query; use OP.GG, LoLalytics, MetaSRC, and Riot/wiki pages \
         only as fallback. Cite the sources you rely on as [domain](url). Reply \
         in plain text (no JSON, no code fences) and keep it under 220 words. Structure the \
         answer as: Build, Why, Skills/Runes, Pivots. Do not mention that you are an AI; just \
         give the build plan."
            .to_string()
    } else {
        let names = patch_names(patch);
        let search = rule.text();
        format!(
            "You are OnlyLeague, a concise League of Legends build coach. \
             Analyze both team compositions, the player's champion, and their assigned role. \
             {names} Every recommendation must be valid on this patch; \
             treat builds, items, and runes from older patches as outdated. If a web source \
             references a different patch, do not copy it; verify against this patch. Include \
             the patch number in web-search queries. Use the provided meta baseline (its \
             `source` field names the site it came from) as the starting point and prefer its \
             real item names; adjust only when the requested \
             style, enemy threats, or live game state justify it. For web verification, prefer \
             u.gg and mobalytics.gg and include both in your search query; use OP.GG, \
             LoLalytics, MetaSRC, and Riot/wiki pages only as fallback. {search} Cite the sources you rely on as [domain](url). Reply \
             in plain text (no JSON, no code fences) and keep it under 220 words. Structure \
             the answer as: Build, Why, Skills/Runes, Pivots. Do not mention that you are an \
             AI; just give the build plan."
        )
    }
}

fn follow_up_system(patch: &str) -> String {
    if patch == "unknown" {
        "You are OnlyLeague, a concise League of Legends build coach continuing a build \
         consultation. The final user message contains the current game state and a follow-up \
         question; always base your answer on that live state and treat earlier answers as \
         potentially stale. Establish the current patch with web search if it is unknown. \
         Prefer u.gg and mobalytics.gg for web verification and include both in your query; \
         use other sites only as fallback. Answer the follow-up directly in under 160 words; \
         do not repeat the whole build unless asked. Cite web sources as [domain](url). Reply \
         in plain text (no JSON, no code fences)."
            .to_string()
    } else {
        let names = patch_names(patch);
        format!(
            "You are OnlyLeague, a concise League of Legends build coach continuing a build \
             consultation. {names} The final user message contains the current game \
             state and a follow-up question; always base your answer on that live state and \
             treat earlier answers as potentially stale. Answer the follow-up directly in under \
             160 words; do not repeat the whole build unless asked. Search the web only when \
             current item or patch data is needed; prefer u.gg and mobalytics.gg and include \
             both in your query, using other sites only as fallback. Cite sources as \
             [domain](url). Reply in plain text (no JSON, no code fences)."
        )
    }
}

/// The first question about a game.
pub fn first_messages(
    context: &Context,
    style: &str,
    note: &str,
    research_block: &str,
    rule: SearchRule,
) -> Vec<ChatMessage> {
    let state = with_request(&context.state, style, note);
    let mut user = compose_user_prompt(&state, &context.patch_line, style, note);
    if !research_block.is_empty() {
        user.push_str("\n\n");
        user.push_str(research_block);
    }
    vec![
        ChatMessage::system(initial_system(&context.patch, rule)),
        ChatMessage::user(user),
    ]
}

/// The game state with the requested style and question placed before the two teams.
fn with_request(state: &Value, style: &str, note: &str) -> Value {
    let mut result = serde_json::Map::new();
    for (key, value) in state.as_object().into_iter().flatten() {
        if key == "allies" {
            result.insert("style".to_string(), json!(style));
            result.insert("note".to_string(), json!(note));
        }
        result.insert(key.clone(), value.clone());
    }
    Value::Object(result)
}

/// Build the user message: the patch line, game context, the default comp-analysis prompt,
/// the optional style, then the player's own question appended last.
fn compose_user_prompt(state: &Value, patch_line: &str, style: &str, note: &str) -> String {
    let state = pretty(state);
    let mut prompt =
        format!("{patch_line}\n\nCurrent game context (JSON):\n{state}\n\n{DEFAULT_ASK_PROMPT}");

    let style = style.trim();
    if !style.is_empty() && !style.eq_ignore_ascii_case("custom") {
        prompt.push_str(&format!("\n\nRequested style: {style}."));
    }

    let note = note.trim();
    if !note.is_empty() {
        prompt.push_str(&format!("\n\nAdditional question: {note}"));
    }

    prompt
}

pub fn follow_up_messages(
    initial: &AiState,
    history_limit: usize,
    context: &Context,
    question: &str,
    research_block: &str,
) -> Vec<ChatMessage> {
    let mut messages = vec![ChatMessage::system(follow_up_system(&context.patch))];
    if !initial.text.trim().is_empty() {
        messages.push(ChatMessage::assistant(initial.text.clone()));
    }
    let start = initial.turns.len().saturating_sub(history_limit);
    for turn in &initial.turns[start..] {
        messages.push(ChatMessage::user(turn.question.clone()));
        messages.push(ChatMessage::assistant(turn.answer.clone()));
    }
    let patch_line = &context.patch_line;
    let state = pretty(&context.state);
    let mut user = format!(
        "{patch_line}\n\nCurrent game state (JSON):\n{state}\n\nFollow-up question: {question}"
    );
    if !research_block.is_empty() {
        user.push_str("\n\n");
        user.push_str(research_block);
    }
    messages.push(ChatMessage::user(user));
    messages
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

pub fn research_query(
    champion: &str,
    role: &str,
    patch: &str,
    style: &str,
    question: &str,
) -> String {
    let style = if style.trim().is_empty() {
        ""
    } else {
        style.trim()
    };
    let mut query =
        format!("{champion} {role} {patch} {style} League of Legends build items runes");
    if !question.trim().is_empty() {
        query.push(' ');
        query.push_str(question.trim());
    }
    query.push_str(" u.gg mobalytics.gg");
    query
}

/// Everything that can change the answer has to be part of the key.
pub fn cache_key(
    context: &Context,
    provider: Provider,
    model: &str,
    web_search: &str,
    style: &str,
    note: &str,
) -> String {
    let mut enemy_list = context.enemies.clone();
    enemy_list.sort();
    let mut hasher = DefaultHasher::new();
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        context.patch,
        context.game_mode,
        context.champion,
        context.role,
        style,
        note.trim(),
        enemy_list.join(","),
        context.phase,
        provider.as_str(),
        model,
        web_search
    )
    .hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{AiTurn, ChatRequest};
    use std::sync::{Arc, atomic::AtomicBool};

    fn context() -> Context {
        Context {
            patch: "16.23.1".to_string(),
            patch_line: "Current patch: 16.23.1".to_string(),
            champion: "Ahri".to_string(),
            role: "MID".to_string(),
            game_mode: "ranked".to_string(),
            phase: "ChampSelect".to_string(),
            enemies: vec!["Zed".to_string()],
            has_two_sources: false,
            state: json!({ "champion": "Ahri", "gameTime": 842, "gold": 1450 }),
        }
    }

    fn ai_with_turns(count: usize) -> AiState {
        AiState {
            text: "Initial build".to_string(),
            turns: (0..count)
                .map(|index| AiTurn {
                    provider: Provider::Codex,
                    question: format!("q{index}"),
                    answer: format!("a{index}"),
                    sources: Vec::new(),
                    web_searches: 0,
                    at: 0.0,
                })
                .collect(),
            ..AiState::default()
        }
    }

    #[test]
    fn default_prompt_used_when_note_is_empty() {
        let prompt =
            compose_user_prompt(&context().state, "Current patch: 16.23.1", "Custom", "   ");
        assert!(prompt.contains(DEFAULT_ASK_PROMPT));
        assert!(!prompt.contains("Requested style"));
        assert!(!prompt.contains("Additional question"));
        assert!(prompt.contains("\"champion\": \"Ahri\""));
    }

    #[test]
    fn patch_line_is_at_the_top_of_the_prompt() {
        let prompt = compose_user_prompt(
            &context().state,
            "Current patch: 16.23.1",
            "Custom",
            "ap jax",
        );
        assert!(prompt.starts_with("Current patch: 16.23.1"));
        assert!(prompt.contains(DEFAULT_ASK_PROMPT));
        assert!(prompt.ends_with("Additional question: ap jax"));
    }

    #[test]
    fn user_question_is_appended_after_default_prompt() {
        let prompt = compose_user_prompt(
            &context().state,
            "Current patch: 16.23.1",
            "Custom",
            "What if they stack armor?",
        );
        assert!(prompt.contains(DEFAULT_ASK_PROMPT));
        let default_at = prompt.find(DEFAULT_ASK_PROMPT).unwrap();
        let question_at = prompt.find("What if they stack armor?").unwrap();
        assert!(question_at > default_at);
        assert!(prompt.ends_with("Additional question: What if they stack armor?"));
        assert!(!prompt.contains("Requested style"));
    }

    #[test]
    fn style_button_is_included_before_the_question() {
        let prompt = compose_user_prompt(
            &context().state,
            "Current patch: 16.23.1",
            "Tank",
            "Need a third item.",
        );
        assert!(prompt.contains("Requested style: Tank."));
        assert!(prompt.ends_with("Additional question: Need a third item."));
    }

    #[test]
    fn cache_key_changes_with_the_web_search_setting() {
        let context = context();
        let key = |web: &str| cache_key(&context, Provider::OpenRouter, "model", web, "AP", "");
        assert_eq!(key("auto"), key("auto"));
        assert_ne!(key("auto"), key("off"));
    }

    #[test]
    fn prompt_does_not_name_the_wrong_baseline_source() {
        for patch in ["unknown", "16.23.1"] {
            let prompt = initial_system(patch, SearchRule::Verify);
            assert!(!prompt.contains("OP.GG meta baseline"));
            assert!(prompt.contains("`source` field"));
        }
    }

    #[test]
    fn only_claude_skips_the_search_when_two_sources_agree() {
        let mut context = context();
        let rule = |provider, context: &Context| SearchRule::for_provider(provider, context);
        assert_eq!(
            rule(Provider::ClaudeCode, &context),
            SearchRule::VerifyBriefly
        );
        context.has_two_sources = true;
        assert_eq!(
            rule(Provider::ClaudeCode, &context),
            SearchRule::OnlyIfNeeded
        );
        for provider in [Provider::Codex, Provider::OpenRouter] {
            assert_eq!(rule(provider, &context), SearchRule::Verify);
        }
        let system = initial_system("16.24.1", SearchRule::OnlyIfNeeded);
        assert!(system.contains("Do not search the web to confirm"));
        assert!(!system.contains("Use the web search tool"));
    }

    #[test]
    fn the_patch_is_given_in_both_styles() {
        assert!(patch_names("16.24.1").contains("many sites call 26.24."));
        assert_eq!(patch_names("mock"), "The game is on patch mock.");
        assert_eq!(patch_names("14.3.1"), "The game is on patch 14.3.1.");
    }

    #[test]
    fn follow_up_history_is_capped_and_keeps_fresh_state_last() {
        let ai = ai_with_turns(20);
        let messages = follow_up_messages(
            &ai,
            12,
            &context(),
            "What should I buy next?",
            "Web research (patch 16.23.1):\n1. OP.GG — https://op.gg",
        );
        assert_eq!(messages[0].role, "system");
        assert_eq!(messages[1].role, "assistant");
        assert_eq!(messages[1].content, "Initial build");
        // 12 turns x 2 messages + system + initial assistant + final user
        assert_eq!(messages.len(), 1 + 1 + 24 + 1);
        assert!(messages[2].content.starts_with("q8"));
        assert!(messages.last().unwrap().content.ends_with("op.gg"));
        assert!(messages.last().unwrap().content.contains("gameTime"));
    }

    #[test]
    fn the_first_prompt_carries_the_request_and_the_research() {
        let state = json!({ "role": "MID", "allies": ["Vi"], "enemies": ["Zed"] });
        assert_eq!(
            with_request(&state, "Tank", "why?"),
            json!({ "role": "MID", "style": "Tank", "note": "why?", "allies": ["Vi"], "enemies": ["Zed"] })
        );
        let messages = first_messages(
            &context(),
            "Tank",
            "why?",
            "Web research: x",
            SearchRule::Verify,
        );
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].role, "system");
        assert!(
            messages[1]
                .content
                .ends_with("Additional question: why?\n\nWeb research: x")
        );
    }

    #[test]
    fn research_query_includes_champion_patch_and_sites() {
        let query = research_query("Ahri", "MID", "16.23.1", "AP", "Why Void Staff?");
        assert!(query.contains("Ahri MID 16.23.1 AP"));
        assert!(query.contains("Why Void Staff?"));
        assert!(query.contains("u.gg"));
        assert!(query.contains("mobalytics.gg"));
        assert!(!query.contains("op.gg"));
    }

    #[test]
    #[ignore = "hits the live ChatGPT/Codex backend with the local auth.json"]
    fn live_codex_follow_up_smoke() {
        let mut game = context();
        game.state = json!({
            "patch": "16.23.1",
            "champion": "Ahri",
            "role": "MID",
            "inGame": {
                "gameTime": 842,
                "gold": 1450,
                "kda": { "kills": 3, "deaths": 2, "assists": 4 },
                "cs": 110,
                "wards": 4,
                "items": ["Malignance", "Sorcerer's Shoes"],
                "objectives": {
                    "myTeam": { "towers": 3, "dragons": 2, "barons": 0 },
                    "enemyTeam": { "towers": 4, "dragons": 1, "barons": 0 }
                }
            }
        });
        let initial = ai_with_turns(2);
        let messages = follow_up_messages(&initial, 12, &game, "What should I buy next?", "");
        let request = ChatRequest {
            model: crate::ai::codex::default_model().to_string(),
            messages,
            max_tokens: 6000,
            reasoning_effort: Some("low".to_string()),
            web: false,
        };
        let result = tauri::async_runtime::block_on(crate::ai::codex::stream(
            &request,
            "direct",
            Arc::new(AtomicBool::new(false)),
            |_| {},
        ))
        .unwrap();
        assert!(!result.text.trim().is_empty());
    }
}
