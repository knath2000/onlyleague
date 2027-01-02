# Decision Log

Architecture decisions in ADR style. Format: context → decision → consequences.

---

## ADR-001 — Target macOS only

**Status:** accepted · 2026-12-06

**Context:** The user develops and plays on macOS, and a single-platform target removes
path, packaging, and window-management branching.

**Decision:** Ship v1 for macOS only.

**Consequences:** Simpler lockfile paths and packaging; no Windows support. LCU discovery
still handles custom install locations via the process fallback.

---

## ADR-002 — Use Tauri v2

**Status:** accepted · 2026-12-06

**Context:** "Very lightweight background app" rules out Electron's runtime. The app needs a
tray, an always-on-top frameless panel, a global hotkey, and native OS access (lockfile,
process list, Keychain).

**Decision:** Tauri v2 with a Rust backend and React/TypeScript/Vite frontend.

**Consequences:** Small binary and low idle footprint; Rust handles HTTP/WSS/MCP cleanly.
Frontend work is web-standard. Tauri's plugin ecosystem covers tray, shortcuts, autostart.

---

## ADR-003 — OpenRouter cloud only (no local models)

**Status:** accepted · 2026-12-06

**Context:** The user already pays for and uses OpenRouter. Supporting local models adds
provider abstraction, model-quality variance, and GPU requirements for no immediate benefit.

**Decision:** The only AI provider is OpenRouter (OpenAI-compatible Chat Completions).

**Consequences:** One code path (`ai/openrouter.rs`), consistent tool calling and web search.
No offline AI. Model choice is a slug change. Requires an OpenRouter key and internet.

---

## ADR-004 — Reuse the OpenCode OpenRouter key via `opencode auth export`

**Status:** accepted · 2026-12-06

**Context:** The user's OpenRouter credential is already configured for OpenCode. Reusing it
avoids a second account/key and preserves existing billing. OpenCode v2 stores credentials in
SQLite; `opencode auth export` is its sanctioned way to emit secrets as JSON.

**Decision:** On first run, run `opencode auth export`, select the active `openrouter` entry
with `value.type === "key"`, and store the key in the macOS Keychain. Provide manual paste as
fallback.

**Consequences:** Zero-duplication onboarding. The export format is internal and may change,
so manual entry must always work and failures must be reported clearly. Never read the
database directly.

---

## ADR-005 — Read-only integration

**Status:** accepted · 2026-12-06

**Context:** Writing to the client (rune import, item sets) or automating input risks unwanted
changes and anti-cheat exposure, for little v1 value.

**Decision:** No writes to the LCU, no synthetic input, no game-process interaction. Only
local read-only HTTP endpoints.

**Consequences:** Near-zero anti-cheat risk and a simpler compliance story. Rune import and
similar features are explicitly out of scope.

---

## ADR-006 — v1 is champ select only; live in-game deferred

**Status:** superseded by ADR-012 · 2026-12-06

**Context:** The highest-value flow is pre-game: know your champ/role and get a build before
you need it. In-game adaptation adds a second data source and more complex UX.

**Decision:** v1 covers champ select + on-demand AI builds. Build *adaptation* (pivots) is
M6; live state capture moved into M2 (see ADR-012).

**Consequences:** Faster path to a useful product. The AI layer is designed so live state can
later be merged into `GameContext` without rearchitecting.

---

## ADR-007 — Use the OP.GG MCP server instead of scraping build sites

**Status:** accepted · 2026-12-06 · revised 2026-12-08

**Context:** Scraping op.gg/u.gg is brittle, may violate terms, and yields unstructured HTML.
OP.GG publishes an official-ish MCP server exposing structured builds, runes, skills, and
matchups.

**Decision:** Use `https://mcp-api.op.gg/mcp` as the meta-build source.

**Revision — u.gg primary:** u.gg now supplies the primary baseline from its internal
`stats2.u.gg` overview JSON (World, Emerald+), which is structured and reachable with a
descriptive User-Agent. OP.GG MCP remains the fallback for unsupported queues, missing Data
Dragon data, or u.gg failure. The u.gg page is not scraped (403 to plain clients), and
Mobalytics is not used for the baseline (Cloudflare 403, no public API). The feed is
undocumented, so parsing is defensive, only `ranked_solo_5x5`/`normal_aram` are used, and
results are cached 24h per champion/patch.

**Consequences:** Structured, stable-ish data with less legal/technical risk. Dependency on a
third-party service; must cache, back off, and fall back to cached data.

---

## ADR-008 — Data Dragon for static and patch data

**Status:** accepted · 2026-12-06

**Context:** Champion-ID mapping, item text, rune definitions, and the current patch are
needed and available for free from Riot.

**Decision:** Use Data Dragon with a per-patch disk cache.

**Consequences:** No API key, authoritative patch data. Extra fetch per patch; must handle
patch rollovers and cache invalidation.

---

## ADR-009 — Web grounding via the OpenRouter web-search server tool

**Status:** accepted · 2026-12-06 · revised 2026-12-08

**Context:** Situational/patch-specific advice benefits from current web data, but building
our own scraping/search stack is heavy.

**Decision:** Enable OpenRouter's `openrouter:web_search` server tool with the Exa engine, a
LoL domain allowlist, `max_results: 5`, and `max_uses: 2`. The model decides when to search and
may search more than once per request; results surface as `url_citation` annotations, which we
render as sources alongside a Web search/source badge.

**Revision — source priority:** The allowlist is tiered. `u.gg` and `mobalytics.gg` are primary;
OP.GG, LoLalytics, MetaSRC, and Riot/wiki pages are fallbacks. Direct Exa/Parallel/Firecrawl modes
run two searches (primary + secondary), rank primary results first, and cap them at 6/2. The
server tool only exposes a domain filter, not a weight, so the OpenRouter and native-search paths
are best-effort via the research query and system prompt.

**Consequences:** Better grounding than the deprecated `plugins: [{id:"web"}]` plugin, which
always searched exactly once with three results. Slightly higher latency/cost when the model
searches (direct modes add a second search call per turn); untrusted-content risk mitigated in
COMPLIANCE.md.

---

## ADR-010 — Baseline-first, cache, degrade gracefully

**Status:** accepted · 2026-12-06

**Context:** AI latency and cost should not block the basic "what do I build" answer.

**Decision:** Always render the OP.GG baseline first; AI-tailored builds are on demand and
cached. Any external failure degrades to baseline with a visible notice.

**Consequences:** Instant useful output; AI adds depth rather than gating it. Requires careful
cache-key design and clear UI states.

---

## ADR-011 — Secrets in macOS Keychain

**Status:** accepted · 2026-12-06

**Context:** The OpenRouter key must persist across launches without living in plain text.

**Decision:** Store it in the Keychain (`service: onlyleague`, `account: openrouter`), never in
`settings.json` or logs.

**Consequences:** Standard macOS security model. Keychain prompts may appear in some cases;
must handle access failures gracefully. How keys are written is covered by ADR-019.

---

## ADR-012 — Capture live game state in M2 for draft continuity

**Status:** accepted · 2026-12-06

**Context:** The champ-select session 404s as the game loads, so the app lost the detected
champion, role, and both team compositions right when the player entered the game.

**Decision:** In M2, archive the last `ChampSelectState` instead of clearing it on session
404, and poll Riot's official Live Client Data API (`https://127.0.0.1:2999/liveclientdata/
allgamedata`) while `phase == InProgress`. Merge the live roster (ORDER/CHAOS, levels, items,
gold, game clock) with the archived draft so role/queue stay known. Clear on `None`/`Lobby`
or a new `ChampSelect`. Build *adaptation/pivots* remains M6.

**Consequences:** Champion/role/team/enemy comp persist through the match and the baseline
stays visible. Adds a second read-only poller and merge logic; live `position` is often
blank, so the draft role is carried by champion name. No anti-cheat exposure (official local
API, read-only).

---

## ADR-013 — Stream a plain-text plan; no client tool loop in M3

**Status:** accepted · 2026-12-06

**Context:** The original plan called for a structured JSON `BuildRecommendation` and
client-side tools. In practice, OP.GG returns a compact class-DSL (parsed for the baseline),
and OpenRouter's web-search server tool provides grounded citations server-side. Streaming JSON
is hard to render incrementally, and a client tool loop adds latency and complexity.

**Decision:** In M3 the AI streams a concise plain-text plan (Build / Why / Skills-Runes /
Pivots) with `url_citation` sources; the structured OP.GG baseline cards remain the
authoritative item/rune view. No client-side function tools in M3 — web search is the
OpenRouter server tool. Client tools can be added later.

**Consequences:** Fast incremental UX and simpler reliability; less machine-parseable AI
output. The AI answer is advisory and layered over the deterministic baseline.

---

## ADR-014 — Local macOS release: native arm64, ad-hoc signed, installed to `/Applications`

**Status:** accepted · 2026-12-06

**Context:** The app needs to be exercised as a real release build (not `tauri dev`) on this
machine. There is no Developer ID certificate or notarization pipeline, and public distribution
is out of scope for v1.

**Decision:** Build with `pnpm app:build` for the native architecture (arm64), produce the
`.app` and `.dmg`, install the `.app` to `/Applications/OnlyLeague.app`, and ad-hoc sign the
installed copy (`codesign --force --deep --sign -`). Keep the same bundle ID
(`com.onlyleague.app`) so settings, caches, and the Keychain entry are shared with dev. Document
the full workflow in [RELEASE.md](RELEASE.md).

**Consequences:** Fast local release testing with no Apple account dependency. The build is
arm64-only and not notarized; `spctl` reports `rejected` for the ad-hoc signature, which is
expected on the build machine. Public distribution would require Developer ID signing and
notarization.

---

## ADR-015 — Defer in-game pivot automation; use event-driven triggers when built

**Status:** accepted · 2026-12-06

**Context:** A live match exposes enough local data to analyze objectives, towers, enemy items,
KDA, and deaths, and to periodically revise the build path. The open questions are cost,
latency, trigger frequency, and UX, so implementation is on hold.

**Decision:** Defer M6. When implemented, use **event-driven** triggers rather than a timer:
player death (primary), item purchase, enemy item spike, objective swing, and a manual
re-analyze. Debounce/coalesce (30–60s, ~8–10 per game), trigger only on a material context-hash
change, and output a compact "next buy / why / alternative" pivot rather than a full rebuild.
Default pivots to **no web search** for latency/cost, with web verification on demand. Full
design and event schema: [M6-ADAPTIVE-BUILDS.md](M6-ADAPTIVE-BUILDS.md).

**Consequences:** No automatic pivots in v1. The investigation is preserved so M6 can start
without re-research; the app remains read-only and advisory.

---

## ADR-016 — Multi-provider AI with local OAuth logins and follow-up conversation

**Status:** accepted · 2026-12-06

**Context:** The user wants the option to use an existing ChatGPT/Codex or Claude Code login
instead of (or alongside) OpenRouter, and wants to continue the conversation with a fresh live
snapshot on every turn. Local personal app; grey-area OAuth reuse is acceptable, but token theft
from non-CLI desktop apps is not.

**Decision:**

- Keep **OpenRouter** as the default provider and add **Codex** and **Claude Code** as optional
  providers behind a provider selector. Never silently fall back across providers.
- **Codex:** use the official `codex exec` CLI when installed (`auto`); offer the experimental
  direct transport (`~/.codex/auth.json` + Codex Responses) as an explicit setting. The direct
  transport refreshes tokens, persists the refreshed bundle, and retries once on 401. It is a
  private endpoint and shares the Codex refresh token.
- **Claude Code:** only run the unmodified official `claude` CLI with the user's login; do not
  extract tokens. Strip API-key env vars so the login is used.
- **OpenRouter OAuth:** implement PKCE with a loopback callback and Keychain storage.
- **Conversation:** inline thread, fresh `Current game state (JSON)` on every turn, 12-turn
  history cap, per-turn sources, Stop/Retry/New build. Reset on new build, style change, new
  champ select/game, or app restart.
- **Live context:** parse `events.Events[]` and scores for objectives/KDA/CS/wards/deaths; send
  them to the model and show a compact objectives strip.
- **Web research:** shared modes (native server tool, provider-native, direct Exa/Parallel/
  Firecrawl, off), allowlisted League domains for direct search, citation extraction for CLI
  providers.

**Consequences:** One context/prompt pipeline serves all providers. Codex/Claude usage draws
from the user's plan allowance, not OpenRouter credits; the UI shows the active provider. The
Codex direct endpoint and CLI flags can change, so they are isolated behind adapters and
status diagnostics. Claude Code direct token reuse remains prohibited; running the CLI is the
allowed route.

---

## ADR-017 — One owner for the AI conversation; the panel only displays it

**Status:** accepted · 2026-12-29

**Context:** The conversation was changed from two backend files and rebuilt a second time in the
panel from eight events. Stop, Retry and quick repeated requests broke where those copies
disagreed.

**Decision:** `ai/conversation.rs` owns the conversation and its running request, with four
actions: ask, follow up, stop, reset. It sends the whole conversation after every change
(`conversation-changed`) and answer text as it arrives (`answer-token`), both while holding the
lock. The panel shows what it receives and keeps no copy of its own. Providers are an enum with one
`stream` function; an unknown provider name in `settings.json` falls back to OpenRouter without
affecting the other settings.

**Consequences:** First builds and follow-ups cannot drift apart, and a stopped request cannot
write into a newer one. The whole conversation is sent on each change, which is fine at its size
(12 turns of short text).

---

## ADR-018 — Game rules as one function from event to change

**Status:** accepted · 2026-12-29

**Context:** The rules for keeping or clearing the draft were spread over the poller, the WebSocket
listener and the shared state. They depend on the order in which the client sends things, which
could only be tried in a real match.

**Decision:** `lcu/game.rs` holds `LcuState::apply(event)`, which has no access to the app, network
or clock. The poller and listener send events; `state.rs` acts on the returned change.

**Consequences:** Draft → loading → game → end, dodges, reconnects and client restarts are replayed
in offline tests. A real match is still needed to confirm that the client sends what the tests
assume.

---

## ADR-019 — Write Keychain entries through `security -i`

**Status:** accepted · 2026-12-29 · refines ADR-011

**Context:** Passing a key to `security add-generic-password` as an argument makes it visible to
other local processes while the command runs.

**Decision:** Start `security -i` and send the command over stdin. Reject keys with quotes,
backslashes, spaces or control characters, because they could change the command. `security -i`
exits with 0 even when its command failed, so read the key back before reporting success.

**Consequences:** Keys stay out of the process list, and a failed save is reported instead of
looking like success.

---

## ADR-020 — Chat layout with the question box at the bottom

**Status:** accepted · 2026-12-29

**Context:** The question box sat above the answers and the game details above both, so follow-ups
meant scrolling back and forth in a 380×560 panel.

**Decision:** Make the panel a chat in the style of iOS Messages, with the question box fixed at
the bottom. The game details fold into one line above the chat. Each answer names the provider that
wrote it, so `AiTurn` stores its provider and follow-ups no longer change the first answer's. The
version moves to Settings, and a MOCK tag in the status row marks sample data.

**Consequences:** Seeing the baseline during a chat takes one click. Answers support a small,
fixed part of Markdown.

---

## ADR-021 — Start Claude Code clean and give it two sources

**Status:** accepted · 2026-12-29 · refines ADR-016

**Context:** A build request through Claude Code took 66 seconds. It started with the player's
whole personal setup (49,000 tokens), and 40 seconds went to a helper agent whose page reader u.gg
and Mobalytics refuse, although u.gg's build was already in the prompt.

**Decision:** Run it with `--safe-mode`, its own system prompt, medium effort and `WebSearch` as the
only tool. Load OP.GG's build next to u.gg's, and let Claude skip the search when both are there for
the current patch with at least 1,000 games. Do not work around the sites' blocks.

**Consequences:** The same question took 6 to 11 seconds in three runs, with the same items and both
sites cited; a question that needs the web took about 19. The player's Claude Code customizations
no longer affect answers. Requires a Claude Code version with `--safe-mode`.

---

## ADR-022 — Both teams and the game state decide the advice

**Status:** accepted · 2026-12-29

**Context:** In a real game Claude gave a good build but never mentioned the player's own team, and
the follow-up prompt did not mention teams at all. Asking what the current gold buys made Claude
search the web for prices, which took 20 to 30 seconds.

**Decision:** One block of instructions, `WEIGH_THE_GAME`, goes into the first prompt and every
follow-up for all providers. The sites' builds are the starting point; the enemy team, the player's
team and the live state decide what changes, and the answer says why. The prompt includes the
patch's shop, so prices and components need no search. Saved draft answers also depend on the
allies and on `PROMPT_VERSION`.

**Consequences:** About 4,000 more tokens per question. In replays of that game, the next item
changed with the fed enemy, and Claude answered in 11 to 15 seconds without searching. Raise
`PROMPT_VERSION` when the instructions change.

---

## ADR-023 — Review finished games with Riot's API, and let code find the patterns

**Status:** accepted · 2027-01-01

**Context:** Players want to know what decided their last game and what they keep doing wrong. The
client has match history too, but COMPLIANCE.md forbids using it for data Riot's API is meant to
serve. An AI that reads raw match data miscounts and invents habits.

**Decision:** Use the client only for the Riot ID, region, game number, queue and the end of a game.
Games come from Riot's API with the player's own key, and are saved without names or player IDs.
Tested functions calculate every moment, habit and goal, and the panel shows those directly. The AI
gets the results and only explains them, without web search. They include both teams' final scores
and roles and how each lane stood at 10:00 and 15:00, for questions about allies. A habit needs 2 games and 30%; under 10
games they are called early signs. The player is compared only with their own games in the same role.
The review has its own conversation, because a new draft resets the build chat.

Ward events in Riot's timeline have no position (0 of 252 in a real game), so nothing is said about
vision near a place. "Without placing a ward in the 2 minutes before" stands in for it. "No ally
nearby" is an estimate, because positions are known once a minute.

**Consequences:** One AI request per game and provider, when the tab is opened; the answer is saved.
A game that ends while the tab is open waits for a click. Player IDs differ per API key, so the
account is looked up by Riot ID every time. Raise `RECORD_VERSION` when a saved game needs more
data, and `COACH_VERSION` when the instructions change.
