//! The one owner of the AI conversation: its text, its running request and its stop flag.
//! Everything else calls `ask`, `follow_up`, `stop` or `reset`.

use crate::ai::context::{self, Context};
use crate::ai::provider::Provider;
use crate::ai::{
    AiSource, AiState, AiStatus, AiTurn, ChatMessage, ChatRequest, ChatResponse, prompt, research,
};
use crate::cache;
use crate::settings::Settings;
use crate::state::{self, AppState};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager};

const MAX_TOKENS: u32 = 6000;
const REASONING_EFFORT: &str = "high";
const STOPPED: &str = "Stopped.";

/// Ask for a build. Starts a new conversation.
pub fn ask(app: &AppHandle, style: String, note: String) -> Result<(), String> {
    start(app, Question::Build { style, note })
}

/// Ask about the build that is already there.
pub fn follow_up(app: &AppHandle, question: String) -> Result<(), String> {
    let question = match question.trim() {
        "" => prompt::DEFAULT_FOLLOW_UP.to_string(),
        question => question.to_string(),
    };
    start(app, Question::FollowUp { question })
}

/// Stop the current request. Text already written for a first build stays visible.
pub fn stop(app: &AppHandle) {
    let stopped = conversation(app).stop(|ai| {
        let question = Question::current(ai);
        ai.fail(STOPPED);
        question.emit_error(app, ai.provider, STOPPED);
    });
    if stopped {
        state::emit(app);
    }
}

/// Stop any running request and forget the conversation. The caller refreshes the panel.
pub fn reset(app: &AppHandle) {
    conversation(app).clear();
}

fn conversation(app: &AppHandle) -> &Conversation {
    &app.state::<AppState>().inner().conversation
}

#[derive(Default)]
pub struct Conversation(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    ai: AiState,
    request: Option<Request>,
}

/// Each request has its own stop flag, so starting a new request never revives an old one.
struct Request {
    cancel: Arc<AtomicBool>,
    task: Option<JoinHandle<()>>,
}

impl Conversation {
    pub fn snapshot(&self) -> AiState {
        self.lock().ai.clone()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().expect("conversation lock")
    }

    /// Claim the single request slot and apply `update` in one step, so two quick requests
    /// cannot both start. Returns the new request's stop flag.
    fn begin<T>(
        &self,
        update: impl FnOnce(&mut AiState) -> Result<T, String>,
    ) -> Result<(Arc<AtomicBool>, T), String> {
        let mut inner = self.lock();
        if inner.ai.status == AiStatus::Streaming {
            return Err("A request is already streaming.".to_string());
        }
        let result = update(&mut inner.ai)?;
        inner.ai.status = AiStatus::Streaming;
        let cancel = Arc::new(AtomicBool::new(false));
        inner.request = Some(Request {
            cancel: cancel.clone(),
            task: None,
        });
        Ok((cancel, result))
    }

    /// Remember the task so it can be aborted, unless the request was already replaced.
    fn attach(&self, cancel: &Arc<AtomicBool>, task: JoinHandle<()>) {
        match self.lock().request.as_mut() {
            Some(request) if Arc::ptr_eq(&request.cancel, cancel) => request.task = Some(task),
            _ => task.abort(),
        }
    }

    /// Run `update` only if the request has not been stopped. The check and the change share
    /// one lock with stop and clear, so a stopped request can never write to a newer one.
    fn update(&self, cancel: &AtomicBool, update: impl FnOnce(&mut AiState)) -> bool {
        let mut inner = self.lock();
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        update(&mut inner.ai);
        true
    }

    /// Stop the running request, if there is one, and record it with `update`.
    fn stop(&self, update: impl FnOnce(&mut AiState)) -> bool {
        let mut inner = self.lock();
        if inner.ai.status != AiStatus::Streaming {
            return false;
        }
        inner.abort();
        update(&mut inner.ai);
        true
    }

    fn clear(&self) {
        let mut inner = self.lock();
        inner.abort();
        inner.ai = AiState::default();
    }
}

impl Inner {
    fn abort(&mut self) {
        if let Some(request) = self.request.take() {
            request.cancel.store(true, Ordering::SeqCst);
            if let Some(task) = request.task {
                task.abort();
            }
        }
    }
}

/// The two kinds of request. They differ in what is sent and where the answer goes.
#[derive(Clone)]
enum Question {
    Build { style: String, note: String },
    FollowUp { question: String },
}

impl Question {
    /// The question that is being answered right now.
    fn current(ai: &AiState) -> Self {
        match &ai.pending_question {
            Some(question) => Self::FollowUp {
                question: question.clone(),
            },
            None => Self::Build {
                style: ai.style.clone(),
                note: ai.note.clone(),
            },
        }
    }

    /// Put the question into the conversation. Returns the history it builds on.
    fn begin(&self, ai: &mut AiState, provider: Provider) -> Result<AiState, String> {
        match self {
            Self::Build { style, note } => {
                *ai = AiState {
                    provider,
                    style: style.clone(),
                    note: note.clone(),
                    ..AiState::default()
                };
            }
            Self::FollowUp { question } => {
                if ai.text.trim().is_empty() {
                    return Err("Ask for an initial build before following up.".to_string());
                }
                ai.provider = provider;
                ai.pending_question = Some(question.clone());
                ai.streaming_text.clear();
                ai.error = None;
            }
        }
        Ok(ai.clone())
    }

    fn finish(&self, ai: &mut AiState, answer: ChatResponse) {
        match self {
            Self::Build { .. } => {
                ai.text = answer.text;
                ai.sources = answer.sources;
                ai.web_searches = answer.web_searches;
            }
            Self::FollowUp { question } => ai.turns.push(AiTurn {
                question: question.clone(),
                answer: answer.text,
                sources: answer.sources,
                web_searches: answer.web_searches,
                at: now_secs(),
            }),
        }
        ai.status = AiStatus::Done;
        ai.error = None;
        ai.pending_question = None;
        ai.streaming_text.clear();
    }

    fn messages(
        &self,
        history: &AiState,
        history_limit: usize,
        context: &Context,
        research_block: &str,
    ) -> Vec<ChatMessage> {
        match self {
            Self::Build { style, note } => {
                prompt::first_messages(context, style, note, research_block)
            }
            Self::FollowUp { question } => prompt::follow_up_messages(
                history,
                history_limit.max(1),
                context,
                question,
                research_block,
            ),
        }
    }

    fn research_query(&self, context: &Context) -> String {
        let (style, question) = match self {
            Self::Build { style, note } => (style.as_str(), note.trim()),
            Self::FollowUp { question } => ("", question.as_str()),
        };
        prompt::research_query(
            &context.champion,
            &context.role,
            &context.patch,
            style,
            question,
        )
    }

    fn emit(&self, app: &AppHandle, build: &str, chat: &str, mut payload: Value) {
        let event = match self {
            Self::Build { style, note } => {
                payload["style"] = json!(style);
                payload["note"] = json!(note);
                build
            }
            Self::FollowUp { question } => {
                payload["question"] = json!(question);
                chat
            }
        };
        let _ = app.emit(event, payload);
    }

    fn emit_error(&self, app: &AppHandle, provider: Provider, message: &str) {
        self.emit(
            app,
            "build-error",
            "chat-error",
            json!({ "message": message, "provider": provider }),
        );
    }
}

/// A question together with everything needed to answer it.
struct Job {
    question: Question,
    settings: Settings,
    context: Context,
    history: AiState,
    /// Where a first build is cached. Not set for follow-ups or during a game.
    cache_path: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
struct CachedBuild {
    text: String,
    sources: Vec<AiSource>,
    #[serde(default)]
    web_searches: u32,
}

fn start(app: &AppHandle, question: Question) -> Result<(), String> {
    let app_state = app.state::<AppState>();
    let settings = app_state.settings.lock().expect("settings lock").clone();
    let provider = settings.provider;
    provider.ensure_ready(&settings)?;
    let context = context::gather(&app_state.lcu.lock().expect("lcu lock"))?;
    let cache_path = cache_path(app, &question, &settings, &context);

    let conversation = conversation(app);
    let (cancel, history) = conversation.begin(|ai| {
        let history = question.begin(ai, provider)?;
        question.emit(
            app,
            "build-started",
            "chat-started",
            json!({ "provider": provider }),
        );
        Ok(history)
    })?;
    state::emit(app);
    eprintln!(
        "[onlyleague] AI request start: provider={} model={}",
        provider.as_str(),
        provider.model(&settings)
    );

    let job = Job {
        question,
        settings,
        context,
        history,
        cache_path,
    };
    let task = tauri::async_runtime::spawn(run(app.clone(), job, cancel.clone()));
    conversation.attach(&cancel, task);
    Ok(())
}

async fn run(app: AppHandle, job: Job, cancel: Arc<AtomicBool>) {
    let result = answer(&app, &job, &cancel).await;
    let provider = job.settings.provider;
    let current = conversation(&app).update(&cancel, |ai| match result {
        Ok(answer) => {
            job.question.emit(
                &app,
                "build-done",
                "chat-done",
                json!({
                    "text": answer.text,
                    "answer": answer.text,
                    "sources": answer.sources,
                    "webSearches": answer.web_searches,
                    "provider": provider
                }),
            );
            job.question.finish(ai, answer);
        }
        Err(error) => {
            eprintln!("[onlyleague] AI request failed: {error}");
            ai.fail(&error);
            job.question.emit_error(&app, provider, &error);
        }
    });
    if current {
        state::emit(&app);
    }
}

/// Research the question, send it and collect the answer with all its sources.
async fn answer(
    app: &AppHandle,
    job: &Job,
    cancel: &Arc<AtomicBool>,
) -> Result<ChatResponse, String> {
    if let Some(cached) = job
        .cache_path
        .as_ref()
        .and_then(|path| cache::read_typed::<CachedBuild>(path))
    {
        eprintln!("[onlyleague] AI cache hit");
        return Ok(ChatResponse {
            text: cached.text,
            sources: cached.sources,
            web_searches: cached.web_searches,
        });
    }

    let settings = &job.settings;
    let research = research::gather(
        &settings.web_search,
        crate::keychain::SEARCH.get().as_deref(),
        &job.question.research_query(&job.context),
        &job.context.patch,
    )
    .await;
    let request = ChatRequest {
        model: settings.provider.model(settings),
        messages: job.question.messages(
            &job.history,
            settings.history_limit,
            &job.context,
            &research.block,
        ),
        max_tokens: MAX_TOKENS,
        reasoning_effort: Some(REASONING_EFFORT.to_string()),
        web: research.native,
    };
    let on_content = stream_to(app, &job.question, cancel);
    let mut answer = settings
        .provider
        .stream(settings, &request, cancel.clone(), on_content)
        .await?;

    let cited = research::extract_sources(&answer.text);
    answer.sources = research::merge_sources(
        research.sources,
        research::merge_sources(answer.sources, cited),
    );
    answer.web_searches += research.searches;
    if let Some(path) = &job.cache_path
        && !cancel.load(Ordering::SeqCst)
    {
        let _ = cache::write_typed(
            path,
            &CachedBuild {
                text: answer.text.clone(),
                sources: answer.sources.clone(),
                web_searches: answer.web_searches,
            },
        );
    }
    Ok(answer)
}

/// Forward answer text to the panel until the request is stopped.
fn stream_to(
    app: &AppHandle,
    question: &Question,
    cancel: &Arc<AtomicBool>,
) -> impl FnMut(&str) + Send + 'static {
    let app = app.clone();
    let cancel = cancel.clone();
    let event = match question {
        Question::Build { .. } => "build-stream",
        Question::FollowUp { .. } => "chat-stream",
    };
    move |token| {
        conversation(&app).update(&cancel, |ai| {
            ai.streaming_text.push_str(token);
            let _ = app.emit(event, json!({ "channel": "content", "token": token }));
        });
    }
}

fn cache_path(
    app: &AppHandle,
    question: &Question,
    settings: &Settings,
    context: &Context,
) -> Option<PathBuf> {
    let Question::Build { style, note } = question else {
        return None;
    };
    if context.phase == "InProgress" {
        return None;
    }
    let provider = settings.provider;
    let key = prompt::cache_key(
        context,
        provider,
        &provider.model(settings),
        &settings.web_search,
        style,
        note,
    );
    let directory = cache::dir(app).ok()?;
    Some(directory.join("ai").join(format!("{key}.json")))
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

    fn build(note: &str) -> Question {
        Question::Build {
            style: "Tank".to_string(),
            note: note.to_string(),
        }
    }

    fn follow_up(question: &str) -> Question {
        Question::FollowUp {
            question: question.to_string(),
        }
    }

    fn answer(text: &str) -> ChatResponse {
        ChatResponse {
            text: text.to_string(),
            ..ChatResponse::default()
        }
    }

    /// Start `question` the way `start` does, without a window or a provider.
    fn begin(conversation: &Conversation, question: &Question) -> Result<Arc<AtomicBool>, String> {
        conversation
            .begin(|ai| question.begin(ai, Provider::Codex))
            .map(|(cancel, _)| cancel)
    }

    #[test]
    fn only_one_request_can_start() {
        let conversation = Conversation::default();
        assert!(begin(&conversation, &build("")).is_ok());
        assert!(begin(&conversation, &build("")).is_err());
    }

    #[test]
    fn a_stopped_request_cannot_write_into_the_next_one() {
        let conversation = Conversation::default();
        let old = begin(&conversation, &build("")).unwrap();
        assert!(conversation.stop(|ai| ai.fail(STOPPED)));
        assert!(!conversation.stop(|ai| ai.fail(STOPPED)));
        let new = begin(&conversation, &build("")).unwrap();

        assert!(!conversation.update(&old, |ai| ai.streaming_text.push_str("old")));
        assert!(conversation.update(&new, |ai| ai.streaming_text.push_str("new")));
        assert_eq!(conversation.snapshot().streaming_text, "new");
    }

    #[test]
    fn a_reset_forgets_everything_and_silences_the_request() {
        let conversation = Conversation::default();
        let cancel = begin(&conversation, &build("vs 3 tanks")).unwrap();
        conversation.clear();
        assert!(!conversation.update(&cancel, |ai| ai.text.push_str("late")));
        let ai = conversation.snapshot();
        assert_eq!(ai.status, AiStatus::Idle);
        assert!(ai.text.is_empty() && ai.note.is_empty());
    }

    #[test]
    fn a_failed_first_build_keeps_its_partial_text_and_question() {
        let conversation = Conversation::default();
        let cancel = begin(&conversation, &build("vs 3 tanks")).unwrap();
        conversation.update(&cancel, |ai| ai.streaming_text.push_str("Build: Liandry"));
        conversation.stop(|ai| ai.fail(STOPPED));

        let ai = conversation.snapshot();
        assert_eq!(ai.streaming_text, "Build: Liandry");
        assert_eq!(ai.note, "vs 3 tanks");
        assert!(ai.text.is_empty(), "partial text must not allow follow-ups");
        assert!(begin(&conversation, &follow_up("why?")).is_err());
    }

    #[test]
    fn follow_ups_add_turns_and_a_failed_one_leaves_the_rest_alone() {
        let conversation = Conversation::default();
        let first = build("");
        let cancel = begin(&conversation, &first).unwrap();
        conversation.update(&cancel, |ai| first.finish(ai, answer("Build")));

        let second = follow_up("why?");
        let cancel = begin(&conversation, &second).unwrap();
        conversation.update(&cancel, |ai| second.finish(ai, answer("Because")));

        let cancel = begin(&conversation, &follow_up("and boots?")).unwrap();
        conversation.update(&cancel, |ai| {
            ai.streaming_text.push_str("Half an ans");
            ai.fail("offline");
        });

        let ai = conversation.snapshot();
        assert_eq!(ai.text, "Build");
        assert_eq!(ai.turns.len(), 1);
        assert_eq!(ai.turns[0].answer, "Because");
        assert_eq!(ai.error.as_deref(), Some("offline"));
        assert!(ai.streaming_text.is_empty() && ai.pending_question.is_none());
    }
}
