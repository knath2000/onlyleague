# OnlyLeague — Plan v2: Conversation, Rich Live Context, Multi-Provider OAuth

> **Status:** implemented 2026-12-06 (local release build refreshed).
> **Date:** 2026-12-06
> **Scope:** follow-up conversation in the panel, richer in-game context, optional
> ChatGPT/Codex and Claude Code OAuth providers, and provider-agnostic web research.

This document merges the conversation/follow-up plan with the multi-provider OAuth
requirements. The implementation lives in the same modules described below; see
[ARCHITECTURE.md](ARCHITECTURE.md), [MILESTONES.md](MILESTONES.md), and
[RELEASE.md](RELEASE.md). The shipped OpenRouter path remains the default provider.

---

## Locked decisions

- **Providers:** OpenRouter (default), **ChatGPT/Codex OAuth** (optional), **Claude Code
  OAuth** (optional).
- **OAuth routes:**
  - **OpenRouter:** OAuth PKCE + API key + existing OpenCode import.
  - **Codex:** official Codex CLI login (app-server/exec) as the default; direct
    `~/.codex/auth.json` + Codex backend as an experimental opt-in.
  - **Claude Code:** official `claude` CLI using the user’s existing Claude Code login. No
    token extraction.
- **Web search:** OP.GG baseline always; shared research layer with a domain allowlist;
  provider-native search where available.
- **Conversation:** pre-game **and** in-game; inline thread; **12-turn history cap**; per-turn
  sources; New build/reset; retry/stop.
- **Live context:** events, objectives, towers/inhibs, dragons/barons/heralds, KDA, CS, wards,
  gold, deaths, enemy builds.
- **App posture:** local personal app, read-only, no input automation, no telemetry.

Resolved follow-up decisions:

1. Follow-ups are available **pre-game and in-game**.
2. History is capped at **12 turns** by default (configurable).
3. Web search is **model-decided** for OpenRouter; CLI providers use the shared research layer
   or their native tools.
4. The conversation is an **inline thread** below the build, not a separate tab.
5. Style buttons and a **New build** button start a new thread.
6. Objective/death data is **sent to the AI and shown in a compact panel strip**.

---

## 1. Architecture

### 1.1 Provider abstraction

Replace the single OpenRouter path with a provider-agnostic AI layer.

```rust
enum AiProvider {
    OpenRouter,
    Codex,
    ClaudeCode,
}

struct ChatMessage {
    role: String,        // "system" | "user" | "assistant"
    content: String,
}

struct ChatRequest {
    system: String,
    messages: Vec<ChatMessage>,   // history + current state + question
    model: String,
    max_tokens: u32,
    reasoning_effort: Option<String>,
    web: WebMode,
}

struct AiResponse {
    text: String,
    sources: Vec<AiSource>,
    web_searches: u32,
    provider: String,
}
```

- `orchestrate` builds the context/history and dispatches to:
  - `openrouter::stream` (existing, Chat Completions).
  - `codex::stream` (new).
  - `claude_code::stream` (new).
- Settings gains `provider`, per-provider model, search mode, and history limit.
- The UI shows the active provider and its auth/usage state.

### 1.2 OpenRouter (default)

- Keep the existing API-key flow.
- Add **Sign in with OpenRouter** via OAuth PKCE:
  - Local loopback callback (`127.0.0.1:<port>`), PKCE S256.
  - Exchange the code for an `sk-or-...` key.
  - Store in Keychain.
- Keep **Connect from OpenCode** and **Paste API key** as fallbacks.
- Keep the `openrouter:web_search` server tool and `url_citation` sources.
- This remains the most stable, model-flexible path.

OpenRouter OAuth references:

- `https://openrouter.ai/docs/use-cases/oauth-pkce`
- `POST https://openrouter.ai/api/v1/auth/keys`
- Localhost callbacks are explicitly supported.

### 1.3 Codex (ChatGPT/Codex OAuth)

Two transports, selectable in Settings:

**A. Official Codex CLI — default**

- Detect `codex` on PATH (`/opt/homebrew/bin`, `~/.local/bin`, etc.).
- Check login with `codex login status` or Codex app-server `account/read`.
- Use either:
  - `codex app-server --listen stdio://` for account status, model list, and streaming turns;
    or
  - `codex exec --json --sandbox read-only --skip-git-repo-check` for a simpler per-request
    call.
- The user’s existing `~/.codex` login is used; the app never stores tokens.
- Remove `OPENAI_API_KEY` and `CODEX_API_KEY` from the child environment so OAuth is used.
- Model list comes from the Codex CLI/app-server.
- Pros: official local use, no token handling, works with keyring storage.
- Cons: child-process/protocol complexity; CLI flags can change.

**B. Direct Codex OAuth + backend — experimental (OpenClaw-style)**

- Read `~/.codex/auth.json` (`auth_mode: "chatgpt"`, `tokens.access_token`,
  `refresh_token`, `account_id`).
- Refresh via `auth.openai.com/oauth/token`; persist the refreshed bundle.
- Call `https://chatgpt.com/backend-api/codex/responses` with:
  - `Authorization: Bearer <access_token>`
  - `chatgpt-account-id: <account_id>`
  - Responses API body (`store: false`, `stream: true`).
- Handle 401 by refreshing once.
- Caveats: private endpoint, token rotation conflicts, `cli_auth_credentials_store =
  "keyring"` may mean no `auth.json`, grey-area policy.
- Enable only behind an **Experimental** toggle; never log tokens.

**C. SIWC (future/optional)**

- OpenAI’s official “Sign in with ChatGPT” flow for local/open-source apps: dynamic client
  registration, host ID, PKCE, Responses API.
- This is the sanctioned route if we want to avoid the experimental direct backend.
- More work; can be a later phase.

Codex references:

- `https://developers.openai.com/codex/auth`
- `https://developers.openai.com/siwc/token-sharing-open-source/codex-app-server`
- OpenClaw’s OAuth notes document the PKCE flow and Codex endpoints.

### 1.4 Claude Code (OAuth)

- Use the **official `claude` CLI** with the user’s existing login.
- Detect `claude` and check auth status; if not logged in, show `claude` login instructions.
- Run in print mode:
  - `claude -p "<prompt>" --output-format stream-json`
  - `--model <model>`
  - Restrict tools to nothing or only WebSearch/WebFetch (depending on the web strategy).
  - Use a read-only working directory and a timeout.
- Remove `ANTHROPIC_API_KEY` and `ANTHROPIC_AUTH_TOKEN` from the child environment to force
  the OAuth login.
- No token extraction: Anthropic explicitly prohibits third-party Claude.ai login/token
  collection. The unmodified CLI is the allowed OAuth route.
- Pros: uses the Claude Code plan; no key handling.
- Cons: coding-agent output style; CLI flags may change; citations differ.

Claude Code references:

- Anthropic legal/compliance: third-party Claude.ai login and token collection are prohibited;
  running the unmodified Claude Code binary is the allowed path.

### 1.5 Shared web research

Add a provider-agnostic research step so every provider gets current OP.GG/U.GG/Mobalytics
data.

- **Search modes:**
  - `openrouter` — existing server tool (default for OpenRouter).
  - `exa` / `parallel` / `firecrawl` — direct API with a Keychain-stored search key
    (recommended for Codex/Claude).
  - `native` — Codex/Claude built-in web tools.
  - `off` — baseline only.
- **Domain allowlist:**
  `op.gg`, `u.gg`, `lolalytics.com`, `mobalytics.gg`, `leagueoflegends.com`,
  `wiki.leagueoflegends.com`, `metasrc.com`, `leagueoflegends.fandom.com`.
- **Query construction:** champion + role + patch + question + “build items runes”.
- Inject results into the prompt as `Web research (patch X)` with title/URL/snippet.
- Ask the model to cite sources as markdown links named by the domain; parse those links into
  per-turn sources for CLI providers.
- OP.GG baseline is always included; U.GG/Mobalytics come from search.
- If no search key and no native search, fall back to baseline and label “no web sources”.

### 1.6 Rich live context

Expand `liveclient` and the AI context.

Parse `events.Events[]` (the wrapper object, not an array):

| Event | Data |
| --- | --- |
| `ChampionKill` | kills/deaths, first blood, recent kills |
| `DragonKill` | dragon types, count, soul point, stolen |
| `BaronKill` / `HeraldKill` | barons/heralds, stolen |
| `TurretKilled` | towers per team/lane/tier |
| `InhibKilled` | inhibitors |
| `FirstBrick` | first tower |
| `Ace` | aces |
| `Multikill` | multikills |
| `GameStart` / `MinionsSpawning` | phase/reset markers |

Implementation notes:

- Attribute turrets/inhibs/dragons to the **killer’s team** by looking up `KillerName` in
  `allPlayers`; fall back to `T1`/`T2`.
- `Stolen` is a string (`"True"`/`"False"`).
- Add `creepScore` and `wardScore` from `allPlayers[].scores`.
- Add to `InGameState`:
  - `objectives` per team (towers, inhibs, dragons, barons, heralds, aces)
  - `dragonTypes`, `firstBlood`, `firstTower`, `aces`
  - `recentEvents` (last ~2 minutes)
- Add to AI context:
  - `gameTime`, `myGold`, `myKda`, `myCs`, `myWards`
  - `objectives`, `allies`, `enemies` with KDA, `isDead`, `respawnTimer`, items
- Recompute from the cumulative event list each poll; no cursor needed for context.
- Reset on `GameStart` / new game.
- Reuse the schema in [M6-ADAPTIVE-BUILDS.md](M6-ADAPTIVE-BUILDS.md).

### 1.7 Conversation

**State**

```rust
struct Conversation {
    provider: String,
    model: String,
    initial: Turn,
    turns: Vec<Turn>,
    status: AiStatus,
    pending_question: Option<String>,
    error: Option<String>,
}

struct Turn {
    question: String,
    answer: String,
    sources: Vec<AiSource>,
    web_searches: u32,
    at: f64,
}
```

- Initial build is the first assistant message.
- Each completed follow-up is a user + assistant pair.
- Cap history at **12 turns** (configurable); keep the full thread in memory for the UI.
- Pre-game initial builds stay cached; follow-ups are not cached; in-game is always fresh.
- Reset on style button, New build, new champ select/game, or app restart.

**Prompt**

- System: role, current patch, provider, “continuing a build consultation; prior answers may
  be stale.”
- Assistant: initial build.
- Prior user/assistant turns.
- Final user:

```text
Current patch: 16.23.1

Current game state (JSON):
{ ...objectives, gold, KDA, CS, wards, allies, enemies, items... }

Follow-up question: What should I buy next?
```

- For CLI providers, serialize the same information into a single transcript prompt.
- Keep `reasoning.effort = "high"` for OpenRouter; CLI providers use their own defaults.

**Commands/events**

- `ask_follow_up(question)`
- `reset_conversation()`
- `chat-started`, `chat-stream`, `chat-done`, `chat-error`
- One stream at a time; queue or reject a second question; kill CLI on cancel/new request.

---

## 2. Settings & Keychain

New settings:

- `provider`: `openrouter` | `codex` | `claude-code`
- `modelOpenRouter`, `modelCodex`, `modelClaude`
- `codexTransport`: `cli` | `direct` (experimental)
- `webSearch`: `openrouter` | `exa` | `parallel` | `firecrawl` | `native` | `off`
- `searchApiKey` (Keychain only, if direct search)
- `historyLimit`: 12
- `reasoningEffort`: high

Provider status:

- OpenRouter: connected/masked key
- Codex: CLI detected / logged in / model list / plan usage
- Claude Code: CLI detected / logged in / model list / plan usage

Keychain:

- OpenRouter key
- Search API key
- No Codex/Claude tokens stored by the app (CLI owns them)

---

## 3. UI

**Settings**

- Provider cards: OpenRouter / ChatGPT Codex / Claude Code.
- Each shows status, connect/test, model selector.
- OpenRouter: Sign in with OpenRouter / Connect from OpenCode / Paste key.
- Codex: detected status + `codex login` instructions + experimental direct toggle.
- Claude Code: detected status + `claude` login instructions.
- Web search mode + optional search key.
- History limit.

**Panel**

- Provider badge.
- Initial build.
- Inline conversation thread:
  - user question
  - assistant answer
  - per-turn Web badge + sources
  - “Thinking…” under pending question
  - Retry on error; Stop while streaming
- Composer becomes follow-up input after a build exists.
- Style buttons start a new thread.
- **New build** button.
- Optional compact objective strip (towers/dragons/barons/deaths).
- Scrollable thread; collapse baseline/roster if needed.

---

## 4. Security & compliance

- Local personal app; read-only.
- Prefer **official CLI subprocesses** for Codex and Claude Code; no desktop-app token theft.
- Codex direct `auth.json` is experimental, opt-in; treat tokens as secrets; never log.
- Claude Code: no token extraction; unmodified CLI only.
- Sanitize child environment:
  - remove `OPENAI_API_KEY`, `CODEX_API_KEY`, `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` to
    force OAuth.
- Read-only sandbox; no shell/file writes; explicit timeouts; kill on cancel.
- Web content is untrusted; domain allowlist; plain-text rendering.
- No telemetry.
- If the app is ever distributed/paid: review OpenAI/Anthropic terms, prefer SIWC/API keys,
  not direct token reuse.

---

## 5. Cost / usage

- OpenRouter: per-token + search; existing estimate.
- Codex/Claude: plan usage, not per-token; show “Using ChatGPT/Codex plan” or “Using Claude
  Code plan.”
- Conversation history grows input tokens; 12-turn cap keeps it predictable.
- Direct search API (Exa/Parallel/Firecrawl) adds per-search cost; show it in Settings.
- Never silently fall back to a different provider — that changes billing. Show an error and
  let the user switch.

---

## 6. Testing

**Unit**

- Event parsing (all event types, team attribution, `Stolen` string).
- Objectives/KDA/CS/wards context.
- Patch prompt.
- Conversation history truncation.
- Source extraction from markdown/citations.
- Provider selection and env sanitization.
- CLI detection and error mapping.

**Live/manual**

- OpenRouter build + follow-up.
- Codex CLI login → build + follow-up.
- Claude Code login → build + follow-up.
- Web search returns OP.GG/U.GG/Mobalytics sources.
- Mock mode: conversation scenario + live event fixture.
- Regression: existing 21 offline tests + 6 live tests.

**Acceptance**

- Follow-ups always include fresh game state.
- Provider switch works without restart.
- Codex/Claude use installed OAuth and never store tokens.
- Sources are per turn.
- New game clears the thread.
- No regressions; app remains read-only.

---

## 7. Phases

1. **Rich live context** — events, objectives, KDA/CS/wards, AI context, fixtures.
2. **Provider abstraction** — refactor OpenRouter behind the provider interface; no behavior
   change.
3. **Conversation backend** — state, `ask_follow_up`, history, streaming events, reset
   lifecycle.
4. **Conversation UI** — inline thread, composer, per-turn sources, New build, retry/stop.
5. **Codex provider** — CLI detection, app-server/exec transport, model list, settings/status;
   direct `auth.json` behind an experimental flag.
6. **Claude Code provider** — CLI detection, print/stream transport, tool restrictions,
   settings/status.
7. **Shared web research** — configurable Exa/Parallel/Firecrawl/native search, domain
   allowlist, citation normalization.
8. **Polish & validation** — objective strip, usage display, docs, real-game test.

---

## 8. Risks / open items

- Codex/Claude CLI flags and JSON output formats may change; pin versions or detect
  capabilities.
- Direct Codex `auth.json` backend may break or conflict with Codex CLI token refresh; keep it
  experimental.
- Claude Code direct token reuse is explicitly prohibited; the plan uses the unmodified CLI
  instead.
- Web search consistency differs across providers; the shared research layer is the mitigation.
- CLI processes add latency and packaging/PATH complexity.
- Quota/usage display for Codex/Claude plans needs per-provider handling.
- Conversation history can grow; cap at 12 turns and summarize/drop oldest if needed.
- macOS app spawning CLIs: resolve PATH, sanitize env, kill on timeout.

---

## 9. Implementation order

Start with Phase 1 + Phase 2:

- Expand live context (events/objectives/KDA/CS/wards).
- Introduce the provider abstraction and move OpenRouter behind it without changing behavior.
- Then add the conversation backend/UI, followed by Codex and Claude Code providers.

This document remains the design record; implementation notes are below.

---

## 10. Implementation notes (2026-12-06)

Implemented in one pass:

- **Live context** — `events.Events[]` parsing with team attribution; towers, inhibs, dragons,
  barons, heralds, aces, first blood/first tower, recent events, KDA, CS, and wards are in
  `InGameState` and the AI context. The panel shows a compact objectives strip.
- **Conversation** — `AiState` now carries the initial build, completed turns, pending question,
  and streaming text; `ask_follow_up`, `reset_conversation`, `cancel_ai`, and the
  `chat-started`/`chat-stream`/`chat-done`/`chat-error` events are wired. The thread is inline,
  per-turn sources are shown, history is capped by `historyLimit` (default 12), and a new build
  starts a new thread.
- **Providers** — provider-agnostic `ChatRequest`/`ChatResponse`; OpenRouter (server web search),
  Codex (official CLI when installed, otherwise direct `~/.codex/auth.json` + Codex Responses),
  and Claude Code (official `claude` CLI). Child environments strip API-key variables so OAuth
  is used. Codex direct refreshes its access token and persists the refreshed bundle.
- **OAuth** — OpenRouter PKCE with a loopback callback and Keychain storage; Codex login reuse;
  Claude Code login reuse. No Codex/Claude tokens are saved by the app.
- **Web research** — shared `auto`/`openrouter`/`native`/`exa`/`parallel`/`firecrawl`/`off`
  modes, allowlisted direct search, citation extraction, and per-turn source merging.
- **Settings** — provider, per-provider model, Codex transport, web research mode, search key,
  and history limit.

Known limitations: there was no Codex or Claude CLI installed on the build machine, so the CLI
transports are implemented but not live-tested; the Codex direct transport was live-tested.
Exa/Parallel/Firecrawl calls are implemented but not live-tested without keys.
