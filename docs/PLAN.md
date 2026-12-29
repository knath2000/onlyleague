# OnlyLeague — Master Plan (v1)

> Status: implemented through M3 and PLAN-V2; local release build installed 2026-12-06
> Date: 2026-12-06
> Scope: macOS, v1 + follow-up conversation and optional Codex/Claude Code providers
>
> **Implemented next phase:** [PLAN-V2.md](PLAN-V2.md) — follow-up conversation, richer live
> context, and optional ChatGPT/Codex + Claude Code OAuth providers.

## 1. Summary

OnlyLeague is a lightweight macOS background app (tray + floating panel) that:

1. Detects the League of Legends client, waits for champ select, and reads who you locked in
   and which role you were assigned.
2. Immediately shows a meta **baseline build** (items, boots, skill order, runes) for that
   champion + role + patch.
3. On request — by clicking **AP / AD / Bruiser / Tank**, or typing a free-form note like
   "vs 3 tanks, late game" — asks an AI to produce a tailored build path using:
   - **u.gg** meta data (optimal builds, runes, skills; OP.GG fallback),
   - **Data Dragon** static/patch-correct champion and item data,
   - **OpenRouter web search** for patch-specific / situational grounding,
   - its own reasoning over the actual enemy comp and game state.
4. Keeps your champion, role, and both team compositions visible after the game loads by
   switching from the champ-select session to Riot's Live Client Data API, enriched with
   the game clock, your level/gold, current items, objectives, KDA, CS, wards, and deaths.
5. Supports follow-up questions; every turn includes a fresh live snapshot and cited sources.
   OpenRouter is the default provider; ChatGPT/Codex and Claude Code are optional and reuse
   their installed local logins.

Everything is **read-only**. The app never modifies the client, never sends inputs, and never
touches the game process.

## 2. Goals and non-goals

### Goals

- Zero-config detection of champ + role at lock-in.
- Sub-second baseline build from cached meta data.
- Fast, explainable AI build tailored to the specific game, with cited sources.
- Tiny footprint, unobtrusive tray/panel UX, no in-game overlay injection.
- Safe: read-only, no anti-cheat exposure.

### Non-goals (v1)

- In-game build adaptation/pivots (deferred to M6); live state capture is part of M2.
- Writing to the client (rune import, item sets, etc.).
- Input automation, macro assistance, or anything that plays the game for you.
- Support for platforms other than macOS.
- Supporting local LLM providers.

## 3. Locked decisions

| Area | Decision | Rationale |
| --- | --- | --- |
| Platform | macOS only | User's environment; simplifies packaging and paths |
| Stack | Tauri v2 + React/TS/Vite | Small binary, native tray, good background footprint |
| AI providers | **OpenRouter** default; Codex + Claude Code optional | One stable cloud path plus optional plan-backed logins |
| Model | `deepseek/deepseek-v4.1-flash-1017` default, configurable | Already in use; cheap + tool-capable |
| Credential | OpenRouter OAuth/`opencode auth export` → Keychain; Codex/Claude CLI logins | Avoid duplicating keys; use sanctioned OAuth routes |
| v1 scope | Champ select + AI builds + live follow-up conversation | Ship the useful core first |
| Live game state | Events/objectives/KDA/CS/wards in M3.5; automatic pivots in M6 | Keep the draft alive into the match |
| Write policy | Read-only | Zero risk of unwanted client changes |

See [DECISIONS.md](DECISIONS.md) for the full decision log.

## 4. User flows

### Flow A — automatic baseline on lock-in

```
League client opens
  -> app detects lockfile / process, connects to LCU
  -> gameflow phase = ChampSelect
  -> panel opens automatically
  -> user locks in champion
  -> app resolves champion + assigned role
  -> fetches OP.GG champion analysis (cached per patch/role/region)
  -> renders baseline: starting items, core path, boots, skill order, runes
```

### Flow B — on-demand AI build

```
User clicks a style button (e.g. Tank) or types a note
  -> app builds GameContext (champ, role, allies, enemies, patch, note)
  -> pre-fetches OP.GG analysis for the role (if not cached)
  -> sends an OpenRouter streaming request with web search enabled
  -> model reasons over enemy comp + meta + web results
  -> the build plan streams into the panel
  -> sources rendered from url_citation annotations
  -> pre-game result cached; repeat requests are instant
```

### Flow C — failure / degradation

```
Client closed        -> "Waiting for League client" state, retry loop
LCU error / timeout  -> keep last known state, retry with backoff
OP.GG MCP down       -> use cached meta or skip baseline
OpenRouter error     -> show baseline + "AI unavailable" notice
Empty/error AI output -> show the error and keep the baseline cards
```

## 5. Architecture at a glance

```
League client (lockfile)
        │ HTTPS + WSS (Basic auth)
        ▼
  LCU bridge ──► ChampSelectState ──┐
                                     │
Data Dragon (patch data) ───────────┤
OP.GG MCP (meta builds) ────────────┤──► GameContext ──► AI orchestrator ──► Panel
OpenRouter web search ──────────────┘                        │
                                                             ├─► streamed answer
                                                             └─► disk cache
```

Five layers:

1. **Client bridge** — credentials discovery, LCU HTTP + WSS, phase/session parsing.
2. **Knowledge** — Data Dragon + u.gg + OP.GG MCP, cached per patch.
3. **AI orchestrator** — `GameContext` → OpenRouter (streaming + web search) → streamed plan.
4. **UI** — tray, always-on-top panel, hotkey, settings.
5. **Cache / config** — on-disk JSON cache + Keychain for the API key.

Full technical detail lives in [ARCHITECTURE.md](ARCHITECTURE.md).

## 6. Data sources (summary)

| Source | Role | Auth |
| --- | --- | --- |
| LCU API (`lockfile`) | Champ select, lobby, gameflow | Local Basic auth (generated) |
| Live Client Data API (`:2999`) | In-game state + draft continuity (M2) | None (official) |
| Data Dragon | Static champion/item/rune data | None |
| u.gg (`stats2.u.gg`) | Primary meta builds, runes, skills | None |
| OP.GG MCP (`mcp-api.op.gg`) | Fallback meta builds, runes, skills, matchups | None |
| OpenRouter | LLM + web search (u.gg/Mobalytics first) | API key (`sk-or-…`) |

Details, endpoints, and caveats: [ARCHITECTURE.md §3](ARCHITECTURE.md#3-data-sources).

## 7. Milestones

| # | Deliverable | Acceptance | Status |
| --- | --- | --- | --- |
| M0 | Tauri scaffold: tray, panel, settings | `pnpm tauri dev` shows tray; hotkey toggles panel | ✅ |
| M1 | LCU discovery + parsing + mock mode | Correct champ/role on real champ select; works offline | ✅ |
| M2 | Baseline builds + in-game continuity | Correct-patch build at lock-in; picks persist into the game | ✅ |
| M3 | OpenRouter + AI builds + streaming | "Tank build" returns tailored path + sources | ✅ |
| M4 | Caching + resilience + sources UI | Degrades to baseline without crashes | ⬜ |
| M5 | macOS packaging + launch at login | Runs as a normal login app | 🟡 local package installed; login/onboarding pending |
| M6 | In-game build adaptation (pivots) | Build pivots on in-game state | ⬜ deferred (investigated) |

Detailed tasks and exit criteria: [MILESTONES.md](MILESTONES.md). Release build and local
install: [RELEASE.md](RELEASE.md). M6 investigation: [M6-ADAPTIVE-BUILDS.md](M6-ADAPTIVE-BUILDS.md).

## 8. Risks (summary)

| Risk | Mitigation |
| --- | --- |
| LCU API unsupported / changes | Adapter isolation, timeouts, fixtures, graceful degradation |
| OP.GG MCP schema drift / outage | `tools/list` at startup, cache, backoff, baseline fallback |
| OpenRouter cost / latency | Baseline-first, per-context cache, cheap model |
| Web search cost | Result cap + domain filter, use only when needed |
| Key import fragility | `opencode auth export` only; manual paste fallback |
| Anti-cheat | Read-only local HTTP; no injection or automation |
| macOS distribution | Not sandboxed / not Mac App Store; `.dmg`, ad-hoc sign |

Full risk and compliance analysis: [COMPLIANCE.md](COMPLIANCE.md).

## 9. Resolved questions & remaining open items

Resolved:

- Frontend is React + TypeScript + Vite.
- Region is auto-detected from the client, with a manual override.
- `deepseek/deepseek-v4.1-flash-1017` streams and supports the `openrouter:web_search` server
  tool (verified live: 2 searches, 10 citations).
- App name/identifier are fixed: **OnlyLeague**, `com.onlyleague.app`.
- Local release packaging: native arm64 `.app` + `.dmg`, ad-hoc signed, installed to
  `/Applications` ([RELEASE.md](RELEASE.md)).

Still open:

- M4 resilience/chaos coverage.
- Remaining M5 items: branded icon, launch-at-login, first-run onboarding, update policy.
- M6 trigger/cost/UX decisions ([M6-ADAPTIVE-BUILDS.md](M6-ADAPTIVE-BUILDS.md)).
