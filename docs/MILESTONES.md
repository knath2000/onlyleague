# Milestones

Phased delivery plan. Each milestone is independently shippable in dev mode and has explicit
acceptance criteria. See [ARCHITECTURE.md](ARCHITECTURE.md) for implementation detail.

## Status

| # | Milestone | Status |
| --- | --- | --- |
| M0 | Tauri scaffold | ✅ Done* |
| M1 | LCU detection + champ-select parsing | ✅ Done* |
| M2 | Baseline builds + in-game continuity | ✅ Done* |
| M3 | OpenRouter AI builds | ✅ Done* |
| M3.5 | Live context + follow-up conversation + Codex/Claude providers | ✅ Done |
| M4 | Caching + resilience | ⬜ Not started |
| M5 | macOS packaging | 🟡 Partial — local package installed; login/onboarding pending |
| M6 | In-game build adaptation (pivots) | ⬜ Deferred — investigated, not implemented |

Legend: ⬜ not started · 🟡 in progress · ✅ done

\* M0–M3 are implemented and pass automated checks; a local release build (0.1.0, arm64,
ad-hoc signed) is installed at `/Applications/OnlyLeague.app`. The interactive tray/hotkey and
real-client smoke tests still need a manual pass (League was not running during validation).
M3.5 is the plan-v2 implementation; see [PLAN-V2.md](PLAN-V2.md).
See [RELEASE.md](RELEASE.md).

---

## M0 — Tauri scaffold

**Goal:** a runnable background shell with tray, panel, hotkey, and settings.

- [x] Initialize Tauri v2 project with React + TypeScript + Vite.
- [x] Set app identifier `com.onlyleague.app`; app name `OnlyLeague`.
- [x] Configure `pnpm` scripts (`dev`, `build`, `app:dev`, `app:build`).
- [x] Tray icon + menu: Show panel · Settings · Quit.
- [x] Floating panel window: frameless, always-on-top, draggable, `skipTaskbar`,
      transparent, 380×560, hidden by default, no focus steal.
- [x] Global shortcut `⌘⇧L` to toggle the panel.
- [x] Settings persistence to `settings.json` in the app data dir.
- [x] Panel layout shell (header / body / footer placeholders).
- [x] Mock-mode toggle in Settings.

**Acceptance:** `pnpm tauri dev` launches; tray appears; hotkey toggles the panel; settings
survive an app restart; panel floats above other windows without stealing focus.

**Verified:** `pnpm typecheck`, `pnpm build`, `cargo fmt`, `cargo check`, and
`cargo clippy -- -D warnings` all pass; `pnpm tauri dev` launches the app and its WebKit
webview with no runtime errors.

**Remaining (manual):** click the tray and press `⌘⇧L` to confirm toggle, save settings once
and confirm `settings.json` is written, then relaunch and confirm the values persist.

---

## M1 — LCU detection + champ-select parsing

**Goal:** know what the player locked in and which role, live.

- [x] `lcu/credentials.rs`: lockfile parse + `ps` fallback + client-restart re-resolution.
- [x] `lcu/client.rs`: Basic-auth client, self-signed cert scoped to LCU, health check.
- [x] `lcu/events.rs`: WSS subscribe to session + phase, with 1s polling fallback.
- [x] `lcu/champselect.rs`: parse session into `ChampSelectState` (cell, champion, role,
      spells, allies, enemies, bans, lock-in).
- [x] `get_state` command + `state-changed` events to the frontend.
- [x] Fixtures in `mock.rs` + a persisted mock-mode setting.
- [x] Panel header renders champion, role, phase, connection status.

**Acceptance:** with the League client in champ select, the panel shows the correct
champion and role at lock-in; with the client closed it shows "waiting for client"; mock
mode renders fixtures with no client running.

**Verified:** 8 unit tests pass (lockfile/process parsing, role mapping, hover vs lock-in,
bans in both shapes, full mock fixture); `cargo clippy -- -D warnings`,
`pnpm typecheck`, and `pnpm build` are clean; the app launches in mock mode with the
fixture draft and stays stable with no runtime errors.

**Remaining (manual):** with League running, enter champ select and confirm the live
champion/role and the `state-changed` updates (WSS push with 1s polling fallback).

---

## M2 — Baseline builds + in-game continuity

**Goal:** an instant, correct-patch meta build at lock-in, and keep the detected champion,
role, and both team compositions alive after the game loads.

### Part A — Meta baseline

- [x] `ddragon.rs`: resolve latest patch; fetch champions/items/runes; disk cache.
- [x] `opgg.rs`: MCP client over Streamable HTTP (JSON-RPC), tool call + retry, timeout,
      and a parser for OP.GG's compact class-DSL response.
- [x] Normalize OP.GG analysis into `MetaBaseline` (items, boots, skills, runes, spells).
- [x] Cache baseline per `(patch, champion, role, game_mode)` for 24h.
- [x] UI baseline cards (starting items, core path, boots, skill order, runes).
- [x] Auto-fetch at lock-in; show loading/skeleton/error states.

### Part B — In-game continuity (Live Client Data API)

- [x] `liveclient.rs`: poll `https://127.0.0.1:2999/liveclientdata/allgamedata` while
      `phase == InProgress` (1s cadence, self-signed TLS scoped to localhost, 2s timeout).
- [x] Parse into `InGameState`: game clock, my champion/level/gold/items, allies and
      enemies (ORDER/CHAOS), scores, dead/respawn state.
- [x] Persist the last champ-select draft: on session 404 keep it instead of clearing;
      clear only when the phase returns to `None`/`Lobby` or a new `ChampSelect` begins.
- [x] Merge live data with the draft: recover role/positions by champion name when the
      live API leaves `position` blank; keep the stored queue.
- [x] Handle the loading gap: while `InProgress` but `:2999` is not up yet, keep the draft
      and show "Loading into game…".
- [x] In-game UI: status shows the game clock + a Live badge; champion card shows
      level/gold; roster shows both teams with levels; the M2 baseline stays visible.
- [x] App started mid-game: derive state from `:2999` alone (role may be `FILL`).
- [x] Mock scenario selector (Draft / In-game) + a `MOCK_LIVE_GAME` fixture.
- [x] Unit tests for live parsing and draft/merge behavior.

**Acceptance:** at lock-in the current-patch build appears; when the game loads your
champion, role, allies, and enemies persist (now sourced from the live API) with game
clock, level, and gold; starting the app mid-game still detects everyone; game end clears
back to waiting; losing OP.GG or live access degrades without crashing.

**Exit:** build visible within ~1s on a cache hit; patch boundary invalidates cache; the
draft survives the champ-select → loading → in-game transition.

**Verified:** the current suite (21 offline tests plus 6 opt-in live tests) passes, including
the real DSL sample, live baseline fetch, primary-lane inference, live-game merge, OpenRouter
streaming, and server-tool web search; `cargo clippy -- -D warnings`, `pnpm typecheck`, and
`pnpm build` are clean; the app launches in mock in-game mode with no runtime errors.

**Post-M2 fix:** the Live API's `activePlayer` omits `championName`/`items`, so the bridge
now derives them from `allPlayers`. Roleless modes (Practice Tool / Blind / ARAM) no longer
silently skip the baseline: ARAM uses ARAM data, and roleless SR modes infer the champion's
primary lane from OP.GG before fetching.

**Remaining (manual):** with League running, lock in and confirm the baseline fetch (OP.GG
+ Data Dragon cache), then play a game and confirm the draft persists into `:2999` with
game clock/level/gold and clears after the game.

---

## M3 — OpenRouter AI builds

**Goal:** tailored builds on request, streamed with sources.

### Part A — Connection

- [x] `keychain.rs`: store/read the OpenRouter key in the macOS Keychain.
- [x] "Connect OpenRouter": `opencode auth export` import + manual paste fallback.
- [x] OpenRouter status command + Settings UI with a masked key hint.

### Part B — Streaming AI

- [x] `ai/openrouter.rs`: chat completions, SSE streaming, `reasoning` deltas, and the
      `openrouter:web_search` server tool with `url_citation` sources + web-search count.
- [x] `ai/orchestrate.rs`: game context (champion, role, mode, patch, teams, baseline, live
      level/gold/items) → system + user prompt.
- [x] Style buttons (AP/AD/Bruiser/Tank/Support) plus a free-text "Ask" request. An empty Ask
      sends the default "analyze both team comps" prompt; typed text is appended to it.
- [x] Pin the current patch at the top of the prompt and in the system rules; resolve
      live/Data Dragon → baseline → `unknown`, and treat older-patch sources as stale.
- [x] Pin `reasoning.effort = "high"` and raise `max_tokens` to 6000 so reasoning tokens leave
      room for the visible answer; log `reasoning_tokens`/`finish_reason` for tuning.
- [x] Streaming answer UI with a Thinking/Writing indicator, a Web search/source badge, and a
      source list.
- [x] Baseline-first; timeouts/errors show a visible message and keep the baseline.
- [x] Cache pre-game AI answers per context; in-game requests are always fresh.
- [x] Verify the default model streams and supports web search (live test).

**Acceptance:** clicking **Tank** returns a tailored build path, skill/rune adjustments,
situational pivots, and cited sources; the answer streams into the panel; if the model or
network fails, the baseline remains and an error is shown; the key never appears in logs.

**Verified:** 21 offline tests plus 6 opt-in live smoke tests pass (OP.GG baseline, OP.GG
role inference, OpenRouter streaming, OpenRouter web search, Gemini web search, MiniMax web
search); `cargo clippy -- -D warnings`, `pnpm typecheck`, and `pnpm build` are clean. An
end-to-end app run (mock in-game Ahri, **Tank** request) streamed **1,264 characters with 3
cited sources**, then emitted `build-done`; in-game requests are intentionally not cached. The
server-tool path was verified live with DeepSeek (**2 searches → 10 citations**), Gemini 3.8
Flash (**3 searches, 10 citations, `reasoning_tokens=1149`, `finish_reason=stop`**), and
MiniMax M4 (**2 searches, 10 citations, `reasoning_tokens=51`, `finish_reason=stop`**).

**Remaining (manual):** the OpenRouter key is connected (Keychain item present); ask for a
**Tank** build in a live champ select and confirm the streamed answer, Web badge, and sources
in the panel. The installed release may use a different configured model — check Settings.
Grep logs for `sk-or-` before public release.

---

## M3.5 — Live context, conversation, multi-provider

**Goal:** follow-up conversation with fresh game state, plus optional Codex/Claude Code OAuth
providers and shared web research. Full design: [PLAN-V2.md](PLAN-V2.md).

- [x] Parse `events.Events[]`: towers, inhibs, dragons, barons, heralds, aces, first blood/first
      tower, dragon types, recent activity; attribute structures/objectives by killer team.
- [x] Add KDA, CS, wards, deaths/respawn, items, and objectives to `InGameState` and AI context.
- [x] Compact objectives strip in the panel.
- [x] Provider-agnostic `ChatRequest`/`ChatResponse` and dispatch.
- [x] Conversation state (`turns`, `pendingQuestion`, `streamingText`), inline thread, per-turn
      sources, Thinking/Writing, Stop, Retry, New build; 12-turn history cap.
- [x] `ask_follow_up`, `reset_conversation`, `cancel_ai` commands; `chat-*` events.
- [x] OpenRouter OAuth PKCE with loopback callback; Keychain storage.
- [x] Codex provider: CLI transport + experimental direct `~/.codex/auth.json` transport with
      refresh and 401 retry.
- [x] Claude Code provider: official `claude` CLI, stream-json, read-only plan mode, no token
      extraction.
- [x] Shared web research modes (`auto`, `openrouter`, `native`, `exa`, `parallel`,
      `firecrawl`, `off`), allowlist, injected results, citation extraction.
- [x] Settings: provider, per-provider models, Codex transport, web mode/search key, history
      limit.

**Verified:** 32 offline tests (including event parsing, conversation truncation, source
extraction, OAuth query parsing, JWT parsing), 8 opt-in live tests; the Codex direct transport
was live-tested with web search and citations. `cargo clippy -D warnings`, `pnpm typecheck`, and
`pnpm build` are clean. Codex CLI and Claude Code CLI transports are implemented but were not
live-tested because neither CLI was installed on the build machine.

---

## M4 — Caching + resilience

**Goal:** behave well under real-world flakiness.

- [ ] AI result cache keyed by full context hash.
- [ ] Exponential backoff + hard timeouts on every external call.
- [ ] Recover from League client restart (port/token change).
- [ ] Recover from WSS drop (fall back to polling, then re-subscribe).
- [ ] Explicit error/empty states in the panel.
- [ ] Sources UI polish (dedupe, domain labels).
- [ ] Log redaction audit (keys, credentials, prompts optional).

**Acceptance:** restarting the client mid-session reconnects automatically; toggling network
off/on recovers; no unhandled panics across a 30-minute session.

**Exit:** a scripted chaos test (kill client, block network, restart app) passes.

---

## M5 — macOS packaging

**Goal:** a normal, installable login app.

- [ ] Custom branded app icon assets (all required sizes; Tauri defaults exist today).
- [x] `tauri build` produces `.app` and `.dmg`.
- [x] Ad-hoc signing + Gatekeeper notes.
- [ ] Launch-at-login toggle (`tauri-plugin-autostart`).
- [ ] First-run onboarding: Riot developer-portal note + OpenRouter connect.
- [x] README quick start and release/troubleshooting notes.
- [ ] Version + update policy.
- [x] Local install runbook ([RELEASE.md](RELEASE.md)).

**Acceptance:** a fresh machine can install from the `.dmg`, launch at login, connect
OpenRouter, and show a baseline in champ select.

**Exit:** install/uninstall clean; no leftover launch agents.

**Verified locally (2026-12-06):** `pnpm app:build` produced
`OnlyLeague.app` (6.63 MiB, arm64) and `OnlyLeague_0.1.0_aarch64.dmg` (2.64 MiB). The app was
installed to `/Applications/OnlyLeague.app`, ad-hoc signed (`Signature=adhoc`), quarantine
cleared, and launched successfully (hidden in the tray, PID observed). It shares the dev bundle
ID, so the Keychain key, settings, and caches carried over. The build emits a harmless
`rust-objcopy`/`libLLVM.dylib` warning during debug-info stripping. `spctl` reports `rejected`
for an ad-hoc signature, which is expected for a local build. Full commands and caveats:
[RELEASE.md](RELEASE.md).

---

## M6 — In-game build adaptation (later)

**Status:** deferred; feasibility investigated 2026-12-06. Full design notes and event schema:
[M6-ADAPTIVE-BUILDS.md](M6-ADAPTIVE-BUILDS.md). The broader next-phase plan — follow-up
conversation, rich live context, and optional Codex/Claude Code OAuth providers — is in
[PLAN-V2.md](PLAN-V2.md).

**Goal:** adapt recommendations during the match.

- [x] Investigate available live data: objectives/towers/inhibs/dragons/barons come from
      `events.Events[]`; enemy items, KDA, `isDead`/`respawnTimer`, CS and wards are already in
      `allPlayers`.
- [ ] Parse the live event stream and track an `EventID` cursor.
- [ ] Merge objectives/KDA/CS into `GameContext` (gold, items, level, enemy items, game time
      are already merged).
- [ ] Event-driven pivots: death, purchase, enemy item spike, objective swing, manual.
- [ ] Debounce/coalesce (30–60s, ~8–10 per game) and re-run AI only when the context hash
      changes materially.
- [ ] Compact "next buy / why / alternative" pivot card; no full rebuild by default.
- [ ] Per-game budget cap and optional notification when the panel is hidden.

**Acceptance:** during a real game the panel reflects current items/gold/objectives and
suggests a pivot when the enemy stacks a resistance; no performance impact on the game.

**Exit:** stable across a full match; no anti-cheat interaction.

---

## Test strategy

- **Unit tests:** LCU session parser, role mapping, lock-in detection, OP.GG class-DSL
  parser + baseline normalization, live-game parse/merge, JSON extraction, cache hashing.
- **Fixtures:** champ-select session, in-game `allgamedata`, and an OP.GG DSL sample; used
  by mock mode and parser tests.
- **Opt-in live tests** (`cargo test -- --ignored`) hit real services —
  `live_opgg_smoke` and `live_primary_position_smoke` (OP.GG MCP + DSL/normalization),
  `live_stream_smoke` (OpenRouter auth/SSE/reasoning), `live_web_search_smoke` (DeepSeek
  server-tool search), `live_gemini_web_search_smoke`, and `live_minimax_web_search_smoke`.
- **Offline suite** (`pnpm check`, 2026-12-29): 82 Rust tests pass with 9 live tests ignored, and 5
  interface tests pass; type check, formatting and Clippy are clean. The Rust tests replay whole
  matches (`lcu/game.rs`); the interface tests cover streaming, Stop and Retry (`App.test.tsx`).
- **Manual integration:** run against a live client in Practice Tool / blind pick.
- **Release smoke:** install `/Applications/OnlyLeague.app`, confirm the tray/⌘⇧L, Keychain
  status, and a real in-game request. See [RELEASE.md](RELEASE.md).
- **Chaos:** client restart, network loss, MCP outage, malformed AI output.
- **Redaction check:** grep logs for `sk-or-`, passwords, and tokens before release.

## Definition of done (each milestone)

- Acceptance criteria met and demonstrated.
- No new console errors/panics in normal operation.
- Relevant docs updated (`PLAN`, `ARCHITECTURE`, `MILESTONES`).
- Code formatted (`cargo fmt`, Prettier/ESLint) and type-checked (`cargo check`, `tsc`).
