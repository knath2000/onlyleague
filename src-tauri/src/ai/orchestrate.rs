use crate::ai::{
    AiSource, AiState, AiStatus, AiTurn, ChatMessage, ChatRequest, ChatResponse, DEFAULT_FOLLOW_UP,
    OpenRouterStatus, ProviderStatus, claude_code, codex, mask_key,
    openrouter::{self, StreamOptions},
    research,
};
use crate::cache;
use crate::liveclient::LivePlayer;
use crate::settings::{DEFAULT_CODEX_MODEL, DEFAULT_MODEL, Settings};
use crate::state::{self, AppState};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

const MAX_TOKENS: u32 = 6000;
const REASONING_EFFORT: &str = "high";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedBuild {
    text: String,
    sources: Vec<AiSource>,
    #[serde(default)]
    web_searches: u32,
}

struct BuildRequest {
    model: String,
    style: String,
    system: String,
    user: String,
    cache_path: Option<PathBuf>,
    cache_allowed: bool,
}

struct Context {
    patch: String,
    patch_line: String,
    champion: String,
    role: String,
    game_mode: String,
    phase: String,
    value: Value,
    state: Value,
}

pub fn status(app: &AppHandle) -> OpenRouterStatus {
    match state::openrouter_key(app) {
        Some(key) => OpenRouterStatus {
            connected: true,
            hint: mask_key(&key),
        },
        None => OpenRouterStatus {
            connected: false,
            hint: String::new(),
        },
    }
}

pub fn codex_status(transport: &str) -> ProviderStatus {
    codex::status(transport)
}

pub fn claude_status() -> ProviderStatus {
    claude_code::status()
}

pub fn search_status(app: &AppHandle) -> crate::ai::SearchStatus {
    match state::search_key(app) {
        Some(key) => crate::ai::SearchStatus {
            connected: true,
            hint: mask_key(&key),
        },
        None => crate::ai::SearchStatus {
            connected: false,
            hint: String::new(),
        },
    }
}

pub fn start(app: &AppHandle, style: String, note: String) -> Result<(), String> {
    let settings = app
        .state::<AppState>()
        .settings
        .lock()
        .expect("settings lock")
        .clone();
    let (provider, model) = provider_and_model(&settings);
    ensure_provider_ready(app, &settings, &provider)?;

    let context = gather_context(app, &style, &note)?;
    let request = build_request(app, &settings, &provider, &model, &context, &style, &note)?;
    eprintln!(
        "[onlyleague] AI request start: provider={provider} model={model} style={style} note={note}"
    );

    let cancel = app.state::<AppState>().begin_ai(|ai| {
        *ai = AiState {
            provider: provider.clone(),
            style: style.clone(),
            note: note.clone(),
            ..AiState::default()
        };
    })?;
    let task_cancel = cancel.clone();
    let _ = app.emit(
        "build-started",
        json!({ "style": style, "note": note, "provider": provider }),
    );
    state::emit(app);

    let app_for_task = app.clone();
    let provider_for_task = provider.clone();
    let handle = tauri::async_runtime::spawn(async move {
        if request.cache_allowed
            && let Some(path) = &request.cache_path
            && let Some(cached) = cache::read_typed::<CachedBuild>(path)
        {
            eprintln!("[onlyleague] AI cache hit");
            finish_initial(
                &app_for_task,
                &cancel,
                &provider_for_task,
                &request,
                cached.text,
                cached.sources,
                cached.web_searches,
            );
            return;
        }

        let search_key = state::search_key(&app_for_task);
        let query = research_query(
            &context.champion,
            &context.role,
            &context.patch,
            &style,
            note.trim(),
        );
        let research = research::gather(
            &provider_for_task,
            &settings.web_search,
            search_key.as_deref(),
            &query,
            &context.patch,
        )
        .await;

        let mut user = request.user.clone();
        if !research.block.is_empty() {
            user.push_str("\n\n");
            user.push_str(&research.block);
        }
        let messages = vec![
            ChatMessage::system(request.system.clone()),
            ChatMessage::user(user),
        ];
        let chat_request = ChatRequest {
            model: request.model.clone(),
            messages,
            max_tokens: MAX_TOKENS,
            reasoning_effort: Some(REASONING_EFFORT.to_string()),
            web: research.native,
        };

        let result = run_provider(
            &app_for_task,
            &provider_for_task,
            &chat_request,
            cancel.clone(),
            stream_to(&app_for_task, &cancel, "build-stream"),
        )
        .await;

        if cancel.load(Ordering::SeqCst) {
            return;
        }

        match result {
            Ok(output) => {
                let sources = research::merge_sources(
                    research.sources,
                    research::merge_sources(
                        output.sources,
                        research::extract_sources(&output.text),
                    ),
                );
                let web_searches = output.web_searches + research.searches;
                if request.cache_allowed
                    && let Some(path) = &request.cache_path
                {
                    let _ = cache::write_typed(
                        path,
                        &CachedBuild {
                            text: output.text.clone(),
                            sources: sources.clone(),
                            web_searches,
                        },
                    );
                }
                finish_initial(
                    &app_for_task,
                    &cancel,
                    &provider_for_task,
                    &request,
                    output.text,
                    sources,
                    web_searches,
                );
            }
            Err(error) => {
                eprintln!("[onlyleague] AI build failed: {error}");
                fail_initial(&app_for_task, &cancel, &provider_for_task, &request, &error);
            }
        }
    });
    app.state::<AppState>().attach_ai_task(&task_cancel, handle);

    Ok(())
}

pub fn start_follow_up(app: &AppHandle, question: String) -> Result<(), String> {
    let question = if question.trim().is_empty() {
        DEFAULT_FOLLOW_UP.to_string()
    } else {
        question.trim().to_string()
    };

    let settings = app
        .state::<AppState>()
        .settings
        .lock()
        .expect("settings lock")
        .clone();
    let (provider, model) = provider_and_model(&settings);
    ensure_provider_ready(app, &settings, &provider)?;

    let (initial, turns, style) = {
        let state = app.state::<AppState>();
        let ai = state.ai.lock().expect("ai lock");
        if ai.text.trim().is_empty() {
            return Err("Ask for an initial build before following up.".to_string());
        }
        (ai.text.clone(), ai.turns.clone(), ai.style.clone())
    };

    let context = gather_context(app, &style, "")?;
    let system = follow_up_system(&context.patch);
    let history_limit = settings.history_limit.max(1);

    let cancel = app.state::<AppState>().begin_ai(|ai| {
        ai.provider = provider.clone();
        ai.pending_question = Some(question.clone());
        ai.streaming_text.clear();
        ai.error = None;
    })?;
    let task_cancel = cancel.clone();
    let _ = app.emit(
        "chat-started",
        json!({ "question": question, "provider": provider }),
    );
    state::emit(app);

    let app_for_task = app.clone();
    let provider_for_task = provider.clone();
    let question_for_task = question.clone();
    let handle = tauri::async_runtime::spawn(async move {
        let search_key = state::search_key(&app_for_task);
        let query = research_query(
            &context.champion,
            &context.role,
            &context.patch,
            "",
            &question_for_task,
        );
        let research = research::gather(
            &provider_for_task,
            &settings.web_search,
            search_key.as_deref(),
            &query,
            &context.patch,
        )
        .await;

        let ai_snapshot = AiState {
            text: initial,
            turns,
            ..AiState::default()
        };
        let messages = follow_up_messages(
            &ai_snapshot,
            history_limit,
            system,
            &context.state,
            &context.patch_line,
            &question_for_task,
            &research.block,
        );
        let chat_request = ChatRequest {
            model,
            messages,
            max_tokens: MAX_TOKENS,
            reasoning_effort: Some(REASONING_EFFORT.to_string()),
            web: research.native,
        };

        let result = run_provider(
            &app_for_task,
            &provider_for_task,
            &chat_request,
            cancel.clone(),
            stream_to(&app_for_task, &cancel, "chat-stream"),
        )
        .await;

        match result {
            Ok(output) => {
                let sources = research::merge_sources(
                    research.sources,
                    research::merge_sources(
                        output.sources,
                        research::extract_sources(&output.text),
                    ),
                );
                finish_follow_up(
                    &app_for_task,
                    &cancel,
                    &provider_for_task,
                    &question_for_task,
                    output.text,
                    sources,
                    output.web_searches + research.searches,
                );
            }
            Err(error) => {
                eprintln!("[onlyleague] AI follow-up failed: {error}");
                fail_follow_up(
                    &app_for_task,
                    &cancel,
                    &provider_for_task,
                    &question_for_task,
                    &error,
                );
            }
        }
    });
    app.state::<AppState>().attach_ai_task(&task_cancel, handle);

    Ok(())
}

/// Forward answer text to the panel until the request is stopped.
fn stream_to(
    app: &AppHandle,
    cancel: &Arc<AtomicBool>,
    event: &'static str,
) -> impl FnMut(&str) + Send + 'static {
    let app = app.clone();
    let cancel = cancel.clone();
    move |token| {
        app.state::<AppState>().update_ai(&cancel, |ai| {
            ai.streaming_text.push_str(token);
            let _ = app.emit(event, json!({ "channel": "content", "token": token }));
        });
    }
}

fn ensure_provider_ready(
    app: &AppHandle,
    settings: &Settings,
    provider: &str,
) -> Result<(), String> {
    match provider {
        "openrouter" => state::openrouter_key(app)
            .map(|_| ())
            .ok_or_else(|| "OpenRouter is not connected. Add a key in Settings.".to_string()),
        "codex" => {
            let status = codex::status(&settings.codex_transport);
            if !status.available {
                return Err(status.hint);
            }
            if !status.logged_in {
                return Err(status.hint);
            }
            Ok(())
        }
        "claude-code" => {
            let status = claude_code::status();
            if !status.available {
                return Err(status.hint);
            }
            if !status.logged_in {
                return Err(status.hint);
            }
            Ok(())
        }
        _ => Err(format!("Unknown AI provider: {provider}")),
    }
}

fn provider_and_model(settings: &Settings) -> (String, String) {
    let provider = match settings.provider.trim().to_ascii_lowercase().as_str() {
        "codex" => "codex",
        "claude-code" | "claude" => "claude-code",
        _ => "openrouter",
    }
    .to_string();
    let model = match provider.as_str() {
        "codex" => {
            if settings.model_codex.trim().is_empty() {
                DEFAULT_CODEX_MODEL.to_string()
            } else {
                settings.model_codex.trim().to_string()
            }
        }
        "claude-code" => settings.model_claude.trim().to_string(),
        _ => {
            if settings.model.trim().is_empty() {
                DEFAULT_MODEL.to_string()
            } else {
                settings.model.trim().to_string()
            }
        }
    };
    (provider, model)
}

fn build_request(
    app: &AppHandle,
    settings: &Settings,
    provider: &str,
    model: &str,
    context: &Context,
    style: &str,
    note: &str,
) -> Result<BuildRequest, String> {
    let cache_key = cache_key(context, provider, model, &settings.web_search, style, note);
    let cache_path = cache::dir(app)
        .ok()
        .map(|directory| directory.join("ai").join(format!("{cache_key}.json")));
    let cache_allowed = context.phase != "InProgress";

    Ok(BuildRequest {
        model: model.to_string(),
        style: style.to_string(),
        system: initial_system(&context.patch),
        user: compose_user_prompt(&context.value, &context.patch_line, style, note),
        cache_path,
        cache_allowed,
    })
}

/// Everything that can change the answer has to be part of the key.
fn cache_key(
    context: &Context,
    provider: &str,
    model: &str,
    web_search: &str,
    style: &str,
    note: &str,
) -> String {
    let mut enemy_list = context
        .value
        .get("enemies")
        .and_then(Value::as_array)
        .map(|enemies| {
            enemies
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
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
        provider,
        model,
        web_search
    )
    .hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn gather_context(app: &AppHandle, style: &str, note: &str) -> Result<Context, String> {
    let state = app.state::<AppState>();
    let lcu = state.lcu.lock().expect("lcu lock");

    let champion = lcu
        .in_game
        .as_ref()
        .map(|game| game.my_champion.clone())
        .filter(|champion| !champion.is_empty())
        .or_else(|| {
            lcu.champ_select
                .as_ref()
                .and_then(|draft| draft.my_champion.clone())
        })
        .ok_or_else(|| "No champion locked in yet.".to_string())?;

    let role = lcu
        .in_game
        .as_ref()
        .map(|game| game.my_role.clone())
        .filter(|role| !role.is_empty() && role != "FILL")
        .or_else(|| {
            lcu.champ_select
                .as_ref()
                .map(|draft| draft.my_role.clone())
                .filter(|role| !role.is_empty() && role != "FILL")
        })
        .or_else(|| {
            lcu.baseline
                .as_ref()
                .map(|baseline| baseline.position.clone())
                .filter(|role| !role.is_empty())
        })
        .unwrap_or_else(|| "UNKNOWN".to_string());

    let game_mode = lcu
        .in_game
        .as_ref()
        .map(|game| game.game_mode.clone())
        .filter(|mode| !mode.is_empty())
        .unwrap_or_else(|| crate::opgg::game_mode_for_queue(lcu.queue_id).to_string());

    let (allies, enemies) = if let Some(game) = lcu.in_game.as_ref() {
        (
            game.allies
                .iter()
                .filter(|player| !player.champion_name.is_empty())
                .map(|player| player.champion_name.clone())
                .collect::<Vec<_>>(),
            game.enemies
                .iter()
                .filter(|player| !player.champion_name.is_empty())
                .map(|player| player.champion_name.clone())
                .collect::<Vec<_>>(),
        )
    } else if let Some(draft) = lcu.champ_select.as_ref() {
        (
            draft
                .allies
                .iter()
                .filter_map(|m| m.champion.clone())
                .collect(),
            draft
                .enemies
                .iter()
                .filter_map(|m| m.champion.clone())
                .collect(),
        )
    } else {
        (Vec::new(), Vec::new())
    };

    let baseline = lcu.baseline.clone();
    let in_game = lcu.in_game.clone();
    let baseline_patch = baseline
        .as_ref()
        .map(|baseline| baseline.patch.clone())
        .filter(|patch| !patch.is_empty());
    let patch = resolve_patch(lcu.patch.as_deref(), baseline_patch.as_deref());
    let baseline_label = baseline_patch
        .as_deref()
        .filter(|label| *label != patch.as_str());
    let patch_line = match baseline_label {
        Some(label) => format!("Current patch: {patch} (baseline label: {label})"),
        None => format!("Current patch: {patch}"),
    };
    let phase = lcu.phase.clone();
    drop(lcu);

    let in_game_context = in_game.as_ref().map(game_context);
    let value = json!({
        "patch": patch.clone(),
        "gameMode": game_mode.clone(),
        "phase": phase.clone(),
        "champion": champion.clone(),
        "role": role.clone(),
        "style": style,
        "note": note,
        "allies": allies.clone(),
        "enemies": enemies.clone(),
        "baseline": baseline.clone(),
        "inGame": in_game_context.clone(),
    });
    let state_value = json!({
        "patch": patch.clone(),
        "gameMode": game_mode.clone(),
        "phase": phase.clone(),
        "champion": champion.clone(),
        "role": role.clone(),
        "allies": allies,
        "enemies": enemies,
        "baseline": baseline,
        "inGame": in_game_context,
    });

    Ok(Context {
        patch,
        patch_line,
        champion,
        role,
        game_mode,
        phase,
        value,
        state: state_value,
    })
}

fn game_context(game: &crate::liveclient::InGameState) -> Value {
    json!({
        "gameTime": game.game_time,
        "level": game.my_level,
        "gold": game.my_gold,
        "kda": {
            "kills": game.my_kills,
            "deaths": game.my_deaths,
            "assists": game.my_assists
        },
        "cs": game.my_cs,
        "wards": game.my_wards,
        "items": game.my_items.iter().map(|item| item.name.clone()).collect::<Vec<_>>(),
        "objectives": game.objectives,
        "allies": players_json(&game.allies),
        "enemies": players_json(&game.enemies)
    })
}

fn players_json(players: &[LivePlayer]) -> Vec<Value> {
    players
        .iter()
        .filter(|player| !player.champion_name.is_empty())
        .map(|player| {
            json!({
                "champion": player.champion_name,
                "position": player.position,
                "level": player.level,
                "kda": {
                    "kills": player.kills,
                    "deaths": player.deaths,
                    "assists": player.assists
                },
                "cs": player.creep_score,
                "wards": player.ward_score,
                "isDead": player.is_dead,
                "respawnTimer": player.respawn_timer,
                "items": player.items.iter().map(|item| json!({
                    "name": item.name,
                    "count": item.count
                })).collect::<Vec<_>>()
            })
        })
        .collect()
}

/// Prompt used when the player presses Ask without typing a question.
pub(crate) const DEFAULT_ASK_PROMPT: &str = "Analyze both team comps and user selected/champ and role to give the best item build path for this game";

/// Resolve the patch used for the AI prompt. Prefer the live/Data Dragon patch, then the
/// baseline's patch, and finally "unknown" when neither is available.
fn resolve_patch(current: Option<&str>, baseline: Option<&str>) -> String {
    current
        .filter(|patch| !patch.is_empty() && *patch != "unknown")
        .or_else(|| baseline.filter(|patch| !patch.is_empty() && *patch != "unknown"))
        .unwrap_or("unknown")
        .to_string()
}

fn initial_system(patch: &str) -> String {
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
        format!(
            "You are OnlyLeague, a concise League of Legends build coach. \
             Analyze both team compositions, the player's champion, and their assigned role. \
             The game is on patch {patch}. Every recommendation must be valid on this patch; \
             treat builds, items, and runes from older patches as outdated. If a web source \
             references a different patch, do not copy it; verify against this patch. Include \
             the patch number in web-search queries. Use the provided meta baseline (its \
             `source` field names the site it came from) as the starting point and prefer its \
             real item names; adjust only when the requested \
             style, enemy threats, or live game state justify it. For web verification, prefer \
             u.gg and mobalytics.gg and include both in your search query; use OP.GG, \
             LoLalytics, MetaSRC, and Riot/wiki pages only as fallback. Use the web search tool \
             to verify the current patch's item and rune data before answering; search again if \
             the first results are thin. Cite the sources you rely on as [domain](url). Reply \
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
        format!(
            "You are OnlyLeague, a concise League of Legends build coach continuing a build \
             consultation on patch {patch}. The final user message contains the current game \
             state and a follow-up question; always base your answer on that live state and \
             treat earlier answers as potentially stale. Answer the follow-up directly in under \
             160 words; do not repeat the whole build unless asked. Search the web only when \
             current item or patch data is needed; prefer u.gg and mobalytics.gg and include \
             both in your query, using other sites only as fallback. Cite sources as \
             [domain](url). Reply in plain text (no JSON, no code fences)."
        )
    }
}

/// Build the user message: the patch line, game context, the default comp-analysis prompt,
/// the optional style, then the player's own question appended last.
fn compose_user_prompt(context: &Value, patch_line: &str, style: &str, note: &str) -> String {
    let context = serde_json::to_string_pretty(context).unwrap_or_else(|_| context.to_string());
    let mut prompt =
        format!("{patch_line}\n\nCurrent game context (JSON):\n{context}\n\n{DEFAULT_ASK_PROMPT}");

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

fn follow_up_messages(
    initial: &AiState,
    history_limit: usize,
    system: String,
    state: &Value,
    patch_line: &str,
    question: &str,
    research_block: &str,
) -> Vec<ChatMessage> {
    let mut messages = vec![ChatMessage::system(system)];
    if !initial.text.trim().is_empty() {
        messages.push(ChatMessage::assistant(initial.text.clone()));
    }
    let start = initial.turns.len().saturating_sub(history_limit);
    for turn in &initial.turns[start..] {
        messages.push(ChatMessage::user(turn.question.clone()));
        messages.push(ChatMessage::assistant(turn.answer.clone()));
    }
    let state = serde_json::to_string_pretty(state).unwrap_or_else(|_| state.to_string());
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

fn research_query(champion: &str, role: &str, patch: &str, style: &str, question: &str) -> String {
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

async fn run_provider<F>(
    app: &AppHandle,
    provider: &str,
    request: &ChatRequest,
    cancel: Arc<AtomicBool>,
    mut on_content: F,
) -> Result<ChatResponse, String>
where
    F: FnMut(&str) + Send + 'static,
{
    match provider {
        "openrouter" => {
            let api_key = state::openrouter_key(app)
                .ok_or_else(|| "OpenRouter is not connected. Add a key in Settings.".to_string())?;
            let result = openrouter::stream(
                &api_key,
                &request.model,
                &request.messages,
                StreamOptions {
                    web: request.web,
                    max_tokens: request.max_tokens,
                    reasoning_effort: Some(REASONING_EFFORT),
                },
                |token| on_content(token),
                |_| {},
            )
            .await?;
            Ok(ChatResponse {
                text: result.text,
                sources: result.sources,
                web_searches: result.web_searches,
            })
        }
        "codex" => {
            let transport = app
                .state::<AppState>()
                .settings
                .lock()
                .expect("settings lock")
                .codex_transport
                .clone();
            codex::stream(request, &transport, cancel, on_content).await
        }
        "claude-code" => claude_code::stream(request, cancel, on_content).await,
        _ => Err(format!("Unknown AI provider: {provider}")),
    }
}

fn finish_initial(
    app: &AppHandle,
    cancel: &AtomicBool,
    provider: &str,
    request: &BuildRequest,
    text: String,
    sources: Vec<AiSource>,
    web_searches: u32,
) {
    let current = app.state::<AppState>().update_ai(cancel, |ai| {
        ai.status = AiStatus::Done;
        ai.provider = provider.to_string();
        ai.style = request.style.clone();
        ai.text = text.clone();
        ai.sources = sources.clone();
        ai.web_searches = web_searches;
        ai.error = None;
        ai.pending_question = None;
        ai.streaming_text.clear();
        let _ = app.emit(
            "build-done",
            json!({
                "style": request.style,
                "text": text,
                "sources": sources,
                "webSearches": web_searches,
                "provider": provider
            }),
        );
    });
    if current {
        state::emit(app);
    }
}

fn fail_initial(
    app: &AppHandle,
    cancel: &AtomicBool,
    provider: &str,
    request: &BuildRequest,
    message: &str,
) {
    let current = app.state::<AppState>().update_ai(cancel, |ai| {
        state::fail_ai(ai, message);
        let _ = app.emit(
            "build-error",
            json!({
                "style": request.style,
                "message": message,
                "provider": provider
            }),
        );
    });
    if current {
        state::emit(app);
    }
}

fn finish_follow_up(
    app: &AppHandle,
    cancel: &AtomicBool,
    provider: &str,
    question: &str,
    answer: String,
    sources: Vec<AiSource>,
    web_searches: u32,
) {
    let current = app.state::<AppState>().update_ai(cancel, |ai| {
        ai.turns.push(AiTurn {
            question: question.to_string(),
            answer: answer.clone(),
            sources: sources.clone(),
            web_searches,
            at: now_secs(),
        });
        ai.status = AiStatus::Done;
        ai.provider = provider.to_string();
        ai.error = None;
        ai.pending_question = None;
        ai.streaming_text.clear();
        let _ = app.emit(
            "chat-done",
            json!({
                "question": question,
                "answer": answer,
                "sources": sources,
                "webSearches": web_searches,
                "provider": provider
            }),
        );
    });
    if current {
        state::emit(app);
    }
}

fn fail_follow_up(
    app: &AppHandle,
    cancel: &AtomicBool,
    provider: &str,
    question: &str,
    message: &str,
) {
    let current = app.state::<AppState>().update_ai(cancel, |ai| {
        state::fail_ai(ai, message);
        let _ = app.emit(
            "chat-error",
            json!({
                "message": message,
                "question": question,
                "provider": provider
            }),
        );
    });
    if current {
        state::emit(app);
    }
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Value {
        json!({ "champion": "Ahri", "role": "MIDDLE", "enemies": ["Zed"] })
    }

    fn patch_line() -> &'static str {
        "Current patch: 16.23.1"
    }

    fn ai_with_turns(count: usize) -> AiState {
        AiState {
            text: "Initial build".to_string(),
            turns: (0..count)
                .map(|index| AiTurn {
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
        let prompt = compose_user_prompt(&context(), patch_line(), "Custom", "   ");
        assert!(prompt.contains(DEFAULT_ASK_PROMPT));
        assert!(!prompt.contains("Requested style"));
        assert!(!prompt.contains("Additional question"));
        assert!(prompt.contains("\"champion\": \"Ahri\""));
    }

    #[test]
    fn patch_line_is_at_the_top_of_the_prompt() {
        let prompt = compose_user_prompt(&context(), patch_line(), "Custom", "ap jax");
        assert!(prompt.starts_with("Current patch: 16.23.1"));
        assert!(prompt.contains(DEFAULT_ASK_PROMPT));
        assert!(prompt.ends_with("Additional question: ap jax"));
    }

    #[test]
    fn user_question_is_appended_after_default_prompt() {
        let prompt = compose_user_prompt(
            &context(),
            patch_line(),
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
        let prompt = compose_user_prompt(&context(), patch_line(), "Tank", "Need a third item.");
        assert!(prompt.contains("Requested style: Tank."));
        assert!(prompt.ends_with("Additional question: Need a third item."));
    }

    #[test]
    fn patch_resolution_prefers_live_then_baseline_then_unknown() {
        assert_eq!(resolve_patch(Some("16.23.1"), Some("16.23")), "16.23.1");
        assert_eq!(resolve_patch(None, Some("16.23")), "16.23");
        assert_eq!(resolve_patch(Some("unknown"), Some("16.23")), "16.23");
        assert_eq!(resolve_patch(Some(""), Some("")), "unknown");
        assert_eq!(resolve_patch(None, None), "unknown");
    }

    #[test]
    fn cache_key_changes_with_the_web_search_setting() {
        let context = Context {
            patch: "16.23.1".to_string(),
            patch_line: patch_line().to_string(),
            champion: "Ahri".to_string(),
            role: "MID".to_string(),
            game_mode: "ranked".to_string(),
            phase: "ChampSelect".to_string(),
            value: context(),
            state: context(),
        };
        let key = |web: &str| cache_key(&context, "openrouter", "model", web, "AP", "");
        assert_eq!(key("auto"), key("auto"));
        assert_ne!(key("auto"), key("off"));
    }

    #[test]
    fn prompt_does_not_name_the_wrong_baseline_source() {
        for patch in ["unknown", "16.23.1"] {
            let prompt = initial_system(patch);
            assert!(!prompt.contains("OP.GG meta baseline"));
            assert!(prompt.contains("`source` field"));
        }
    }

    #[test]
    fn follow_up_history_is_capped_and_keeps_fresh_state_last() {
        let ai = ai_with_turns(20);
        let messages = follow_up_messages(
            &ai,
            12,
            follow_up_system("16.23.1"),
            &json!({ "gameTime": 842, "gold": 1450 }),
            patch_line(),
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
        let initial = ai_with_turns(2);
        let messages = follow_up_messages(
            &initial,
            12,
            follow_up_system("16.23.1"),
            &json!({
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
            }),
            patch_line(),
            "What should I buy next?",
            "",
        );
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
