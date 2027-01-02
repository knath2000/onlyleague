//! The one owner of the AI conversations: their text, running requests and stop flags. There is one
//! about the build and one about the last game. Everything else calls `ask`, `review`,
//! `follow_up`, `stop` or `reset`.

use crate::ai::context::{self, Context};
use crate::ai::prompt::SearchRule;
use crate::ai::provider::Provider;
use crate::ai::research::Research;
use crate::ai::{
    AiSource, AiState, AiStatus, AiTurn, ChatMessage, ChatRequest, ChatResponse, prompt, research,
};
use crate::cache;
use crate::ddragon;
use crate::review::{self, coach, coach::Brief};
use crate::settings::Settings;
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager};

const MAX_TOKENS: u32 = 6000;
const REASONING_EFFORT: &str = "high";

/// Which of the two conversations is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Target {
    /// The build for the current draft or game. Reset with each new champion or game.
    Build,
    /// The review of a finished game.
    Review,
}

impl Target {
    pub fn conversation(self, app: &AppHandle) -> &Conversation {
        let state = app.state::<AppState>().inner();
        match self {
            Self::Build => &state.conversation,
            Self::Review => &state.review_conversation,
        }
    }

    fn changed_event(self) -> &'static str {
        match self {
            Self::Build => "conversation-changed",
            Self::Review => "review-conversation-changed",
        }
    }

    fn token_event(self) -> &'static str {
        match self {
            Self::Build => "answer-token",
            Self::Review => "review-answer-token",
        }
    }

    /// Send the conversation to the panel. Call this while it is locked, so that the panel gets
    /// every change and every piece of text in the order they happened.
    fn publish(self, app: &AppHandle, ai: &AiState) {
        let _ = app.emit(self.changed_event(), ai);
    }
}

/// Ask for a build. Starts a new conversation.
pub fn ask(app: &AppHandle, style: String, note: String) -> Result<(), String> {
    start(app, Target::Build, Question::First { style, note })
}

/// Review the newest game. Starts a new conversation.
pub fn review(app: &AppHandle) -> Result<(), String> {
    let question = Question::First {
        style: String::new(),
        note: String::new(),
    };
    start(app, Target::Review, question)
}

/// Ask about the build or review that is already there.
pub fn follow_up(app: &AppHandle, target: Target, question: String) -> Result<(), String> {
    let question = match (question.trim(), target) {
        ("", Target::Build) => prompt::DEFAULT_FOLLOW_UP.to_string(),
        ("", Target::Review) => return Err("Type a question about the game first.".to_string()),
        (question, _) => question.to_string(),
    };
    start(app, target, Question::FollowUp { question })
}

/// Stop the current request. Text that is already written stays visible.
pub fn stop(app: &AppHandle, target: Target) {
    target.conversation(app).stop(|ai| {
        ai.fail("Stopped.");
        target.publish(app, ai);
    });
}

/// Stop any running build request and forget that conversation. Reviews stay.
pub fn reset(app: &AppHandle) {
    let target = Target::Build;
    target.conversation(app).clear(|ai| target.publish(app, ai));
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
    fn stop(&self, update: impl FnOnce(&mut AiState)) {
        let mut inner = self.lock();
        if inner.ai.status == AiStatus::Streaming {
            inner.abort();
            update(&mut inner.ai);
        }
    }

    fn clear(&self, then: impl FnOnce(&AiState)) {
        let mut inner = self.lock();
        inner.abort();
        inner.ai = AiState::default();
        then(&inner.ai);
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
enum Question {
    /// A build or a review. Reviews have no style and no note.
    First {
        style: String,
        note: String,
    },
    FollowUp {
        question: String,
    },
}

impl Question {
    /// Put the question into the conversation. Returns the history it builds on.
    fn begin(
        &self,
        ai: &mut AiState,
        provider: Provider,
        match_id: Option<String>,
    ) -> Result<AiState, String> {
        match self {
            Self::First { style, note } => {
                *ai = AiState {
                    provider,
                    match_id,
                    style: style.clone(),
                    note: note.clone(),
                    ..AiState::default()
                };
            }
            Self::FollowUp { question } => {
                if ai.text.trim().is_empty() {
                    return Err("Wait for the first answer before following up.".to_string());
                }
                ai.pending_question = Some(question.clone());
                ai.streaming_text.clear();
                ai.error = None;
                ai.failed_question = None;
            }
        }
        ai.status = AiStatus::Streaming;
        Ok(ai.clone())
    }

    fn finish(&self, ai: &mut AiState, provider: Provider, answer: ChatResponse) {
        match self {
            Self::First { .. } => {
                ai.text = answer.text;
                ai.sources = answer.sources;
                ai.web_searches = answer.web_searches;
            }
            Self::FollowUp { question } => ai.turns.push(AiTurn {
                provider,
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
}

/// What a question is about.
enum Subject {
    Build(Context),
    Review(Brief),
}

impl Subject {
    fn gather(
        app: &AppHandle,
        target: Target,
        question: &Question,
        settings: &Settings,
    ) -> Result<Self, String> {
        match target {
            Target::Build => {
                let state = app.state::<AppState>();
                let mut context = context::gather(&state.lcu.lock().expect("lcu lock"))?;
                context.shop = ddragon::shop(app, &context.patch, &context.game_mode);
                Ok(Self::Build(context))
            }
            Target::Review => {
                // A question belongs to the game that was reviewed, even if there is a newer one.
                let reviewed = match question {
                    Question::First { .. } => None,
                    Question::FollowUp { .. } => target.conversation(app).snapshot().match_id,
                };
                Brief::new(&review::games(app), reviewed.as_deref(), settings.provider)
                    .map(Self::Review)
            }
        }
    }

    fn messages(
        &self,
        question: &Question,
        history: &AiState,
        settings: &Settings,
        research_block: &str,
    ) -> Vec<ChatMessage> {
        let history_limit = settings.history_limit.max(1);
        match (self, question) {
            (Self::Build(context), Question::First { style, note }) => {
                let rule = SearchRule::for_provider(settings.provider, context);
                prompt::first_messages(context, style, note, research_block, rule)
            }
            (Self::Build(context), Question::FollowUp { question }) => prompt::follow_up_messages(
                history,
                history_limit,
                context,
                question,
                research_block,
            ),
            (Self::Review(brief), Question::First { .. }) => coach::first_messages(brief),
            (Self::Review(brief), Question::FollowUp { question }) => {
                coach::follow_up_messages(brief, history, history_limit, question)
            }
        }
    }

    /// Look the question up on the web. A review only explains the game's own numbers.
    async fn research(&self, question: &Question, settings: &Settings) -> Research {
        let Self::Build(context) = self else {
            return Research::default();
        };
        let (style, question) = match question {
            Question::First { style, note } => (style.as_str(), note.trim()),
            Question::FollowUp { question } => ("", question.as_str()),
        };
        let query = prompt::research_query(
            &context.champion,
            &context.role,
            &context.patch,
            style,
            question,
        );
        research::gather(
            &settings.web_search,
            crate::keychain::SEARCH.get().as_deref(),
            &query,
            &context.patch,
        )
        .await
    }

    /// Where the first answer is kept. Not set for follow-ups or during a game.
    fn cache_path(
        &self,
        app: &AppHandle,
        question: &Question,
        settings: &Settings,
    ) -> Option<PathBuf> {
        let Question::First { style, note } = question else {
            return None;
        };
        match self {
            Self::Build(context) => build_cache_path(app, settings, context, style, note),
            Self::Review(brief) => brief.answer_path.clone(),
        }
    }
}

/// A question together with everything needed to answer it.
struct Job {
    target: Target,
    question: Question,
    settings: Settings,
    subject: Subject,
    history: AiState,
    cache_path: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
struct CachedBuild {
    text: String,
    sources: Vec<AiSource>,
    #[serde(default)]
    web_searches: u32,
}

fn start(app: &AppHandle, target: Target, question: Question) -> Result<(), String> {
    let app_state = app.state::<AppState>();
    let settings = app_state.settings.lock().expect("settings lock").clone();
    let provider = settings.provider;
    provider.ensure_ready(&settings)?;
    let subject = Subject::gather(app, target, &question, &settings)?;
    let cache_path = subject.cache_path(app, &question, &settings);
    let match_id = match &subject {
        Subject::Build(_) => None,
        Subject::Review(brief) => Some(brief.match_id.clone()),
    };

    let conversation = target.conversation(app);
    let (cancel, history) = conversation.begin(|ai| {
        let history = question.begin(ai, provider, match_id)?;
        target.publish(app, ai);
        Ok(history)
    })?;
    eprintln!(
        "[onlyleague] AI request start: provider={} model={}",
        provider.as_str(),
        model_name(&provider.model(&settings))
    );

    let job = Job {
        target,
        question,
        settings,
        subject,
        history,
        cache_path,
    };
    let task = tauri::async_runtime::spawn(run(app.clone(), job, cancel.clone()));
    conversation.attach(&cancel, task);
    Ok(())
}

async fn run(app: AppHandle, job: Job, cancel: Arc<AtomicBool>) {
    let result = answer(&app, &job, &cancel).await;
    job.target.conversation(&app).update(&cancel, |ai| {
        match result {
            Ok(answer) => job.question.finish(ai, job.settings.provider, answer),
            Err(error) => {
                eprintln!("[onlyleague] AI request failed: {error}");
                ai.fail(&error);
            }
        }
        job.target.publish(&app, ai);
    });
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

    let started = Instant::now();
    let settings = &job.settings;
    let research = job.subject.research(&job.question, settings).await;
    let request = ChatRequest {
        model: settings.provider.model(settings),
        messages: job
            .subject
            .messages(&job.question, &job.history, settings, &research.block),
        max_tokens: MAX_TOKENS,
        reasoning_effort: Some(REASONING_EFFORT.to_string()),
        web: research.native,
    };
    let sent = Instant::now();
    let first_text = Arc::new(OnceLock::new());
    let mut show = stream_to(app, job.target, cancel);
    let on_content = {
        let first_text = first_text.clone();
        move |text: &str| {
            first_text.get_or_init(|| sent.elapsed());
            show(text);
        }
    };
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
    eprintln!(
        "[onlyleague] AI answer: provider={} model={} research={:.1}s first_text={:.1}s \
         total={:.1}s searches={}",
        settings.provider.as_str(),
        model_name(&request.model),
        (sent - started).as_secs_f64(),
        (sent - started + first_text.get().copied().unwrap_or(Duration::ZERO)).as_secs_f64(),
        started.elapsed().as_secs_f64(),
        answer.web_searches
    );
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

/// For the log: Claude Code picks the model itself unless one is set.
fn model_name(model: &str) -> &str {
    if model.is_empty() { "default" } else { model }
}

/// Forward answer text to the panel until the request is stopped.
fn stream_to(
    app: &AppHandle,
    target: Target,
    cancel: &Arc<AtomicBool>,
) -> impl FnMut(&str) + Send + 'static {
    let app = app.clone();
    let cancel = cancel.clone();
    move |token| {
        target.conversation(&app).update(&cancel, |ai| {
            ai.streaming_text.push_str(token);
            let _ = app.emit(target.token_event(), token);
        });
    }
}

fn build_cache_path(
    app: &AppHandle,
    settings: &Settings,
    context: &Context,
    style: &str,
    note: &str,
) -> Option<PathBuf> {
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
        Question::First {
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
            .begin(|ai| question.begin(ai, Provider::Codex, None))
            .map(|(cancel, _)| cancel)
    }

    #[test]
    fn only_one_request_can_start() {
        let conversation = Conversation::default();
        assert!(begin(&conversation, &build("")).is_ok());
        assert!(begin(&conversation, &build("")).is_err());
    }

    #[test]
    fn a_review_remembers_its_game_through_questions() {
        let conversation = Conversation::default();
        let first = build("");
        let id = Some("NA1_7".to_string());
        let (cancel, _) = conversation
            .begin(|ai| first.begin(ai, Provider::Codex, id.clone()))
            .unwrap();
        conversation.update(&cancel, |ai| {
            first.finish(ai, Provider::Codex, answer("Review"))
        });
        begin(&conversation, &follow_up("why?")).unwrap();
        assert_eq!(conversation.snapshot().match_id, id);
    }

    #[test]
    fn a_stopped_request_cannot_write_into_the_next_one() {
        let conversation = Conversation::default();
        let old = begin(&conversation, &build("")).unwrap();
        conversation.stop(|ai| ai.fail("Stopped."));
        conversation.stop(|_| panic!("nothing is running any more"));
        let new = begin(&conversation, &build("")).unwrap();

        assert!(!conversation.update(&old, |ai| ai.streaming_text.push_str("old")));
        assert!(conversation.update(&new, |ai| ai.streaming_text.push_str("new")));
        assert_eq!(conversation.snapshot().streaming_text, "new");
    }

    #[test]
    fn a_reset_forgets_everything_and_silences_the_request() {
        let conversation = Conversation::default();
        let cancel = begin(&conversation, &build("vs 3 tanks")).unwrap();
        conversation.clear(|ai| assert_eq!(ai.status, AiStatus::Idle));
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
        conversation.stop(|ai| ai.fail("Stopped."));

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
        conversation.update(&cancel, |ai| {
            first.finish(ai, Provider::Codex, answer("Build"))
        });

        let second = follow_up("why?");
        let cancel = begin(&conversation, &second).unwrap();
        conversation.update(&cancel, |ai| {
            second.finish(ai, Provider::ClaudeCode, answer("Because"))
        });

        let cancel = begin(&conversation, &follow_up("and boots?")).unwrap();
        conversation.update(&cancel, |ai| {
            ai.streaming_text.push_str("Half an ans");
            ai.fail("offline");
        });

        let ai = conversation.snapshot();
        assert_eq!(ai.text, "Build");
        assert_eq!(ai.turns.len(), 1);
        assert_eq!(ai.turns[0].answer, "Because");
        assert_eq!(ai.provider, Provider::Codex);
        assert_eq!(ai.turns[0].provider, Provider::ClaudeCode);
        assert_eq!(ai.error.as_deref(), Some("offline"));
        assert_eq!(ai.streaming_text, "Half an ans");
        assert!(ai.pending_question.is_none());
        assert_eq!(ai.failed_question.as_deref(), Some("and boots?"));

        begin(&conversation, &follow_up("and boots?")).unwrap();
        let ai = conversation.snapshot();
        assert!(ai.failed_question.is_none() && ai.streaming_text.is_empty());
    }
}
