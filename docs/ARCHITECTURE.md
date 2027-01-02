# Architecture

Technical design for OnlyLeague v1. See [PLAN.md](PLAN.md) for goals and scope.

## 1. Overview

```mermaid
flowchart LR
    LC["League client<br/>(lockfile)"] -->|HTTPS + WSS<br/>Basic auth| B[LCU bridge]
    B --> CS[ChampSelectState]
    DD["Data Dragon"] --> K[Knowledge layer]
    OG["OP.GG MCP"] --> K
    RA["Riot API"] --> RV[Review<br/>moments + habits]
    LC -->|Riot ID, game over| RV
    RV --> AI
    RV --> UI
    K --> GC[GameContext]
    CS --> GC
    GC --> AI[AI conversation]
    OR["OpenRouter<br/>LLM + web search"] <--> AI
    CX["Codex OAuth<br/>CLI or direct"] <--> AI
    CC["Claude Code CLI<br/>OAuth"] <--> AI
    WEB["Shared web research<br/>allowlisted"] <--> AI
    AI -->|stream| UI[Panel UI]
    AI --> CACHE[(Disk cache)]
    K --> CACHE
```

Resolved layer order at runtime:

1. **Client bridge** — discovers and talks to the League client.
2. **Knowledge** — Data Dragon and OP.GG meta data, patch-scoped.
3. **AI conversation** — assembles context/history, runs shared web research, dispatches to
   OpenRouter/Codex/Claude Code, and streams a tailored plan with per-turn sources.
4. **UI** — tray + floating panel + settings.
5. **Cache/config** — JSON cache on disk, secrets in Keychain.

## 2. Repository layout

```
onlyleague/
├─ docs/                           # this documentation set
├─ src-tauri/
│  ├─ Cargo.toml
│  ├─ tauri.conf.json
│  ├─ capabilities/default.json
│  └─ src/
│     ├─ main.rs, lib.rs           # start-up, plugins, command list
│     ├─ tray.rs, panel.rs, shortcut.rs
│     ├─ state.rs                  # shared state; applies game events, updates the panel
│     ├─ commands.rs               # Tauri commands
│     ├─ settings.rs               # settings.json
│     ├─ lanes.rs                  # role + game-mode names for every data source
│     ├─ lcu/
│     │  ├─ credentials.rs         # lockfile + ps fallback, restart handling
│     │  ├─ client.rs              # reqwest Basic-auth client
│     │  ├─ supervisor.rs          # connection loop and polling
│     │  ├─ events.rs              # WSS subscriptions
│     │  ├─ champselect.rs         # session -> domain state
│     │  └─ game.rs                # the rules from draft to end of game
│     ├─ liveclient.rs             # Live Client Data (:2999) -> in-game state
│     ├─ ddragon.rs                # static data + patch cache
│     ├─ riot/                     # the player's ranked games (ADR-023)
│     │  ├─ mod.rs                 # account, servers and hosts
│     │  ├─ client.rs              # Riot API with rate limits
│     │  ├─ record.rs              # match + timeline -> what a review needs
│     │  ├─ store.rs               # one file per game
│     │  └─ sync.rs                # load new games: tab opened, game over
│     ├─ review/
│     │  ├─ mod.rs                 # what the Review tab shows, the chosen goal
│     │  ├─ metrics.rs             # one game -> deaths, lane, moments
│     │  ├─ habits.rs              # several games -> habits, goal, averages
│     │  └─ coach.rs               # what the AI is told
│     ├─ baseline.rs               # MetaBaseline + skill priority
│     ├─ baseline_service.rs       # when and where to fetch a baseline
│     ├─ ugg.rs, opgg.rs           # the two build sources
│     ├─ ai/
│     │  ├─ mod.rs                 # AiState, turns, sources, request/response types
│     │  ├─ conversation.rs        # the one owner of the build chat and the review chat
│     │  ├─ context.rs             # game state -> what the AI needs to know
│     │  ├─ prompt.rs              # system rules, messages, cache key
│     │  ├─ provider.rs            # Provider enum: model, readiness, stream
│     │  ├─ openrouter.rs          # Chat Completions + web-search server tool
│     │  ├─ codex.rs               # Codex CLI + direct ChatGPT/Codex Responses
│     │  ├─ codex_auth.rs          # ~/.codex/auth.json and token refresh
│     │  ├─ claude_code.rs         # official Claude Code CLI
│     │  ├─ subprocess.rs          # find, run and stop a provider CLI
│     │  ├─ lines.rs               # shared event-stream reader
│     │  ├─ research.rs            # shared web research + citation parsing
│     │  └─ oauth.rs               # OpenRouter PKCE loopback flow
│     ├─ cache.rs                  # disk cache
│     ├─ keychain.rs               # stored API keys (macOS Keychain)
│     └─ mock.rs                   # offline fixtures
├─ src/                            # React + TS + Vite
│  ├─ main.tsx, App.tsx, App.test.tsx, Review.test.tsx
│  ├─ components/
│  │  ├─ Panel.tsx                 # layout; the parts below fill it
│  │  ├─ PanelHeader.tsx           # title and connection status
│  │  ├─ GameBar.tsx               # champion line that opens the game details
│  │  ├─ Roster.tsx, ObjectivesStrip.tsx, Baseline.tsx, BuildCard.tsx
│  │  ├─ Conversation.tsx          # the chat: order, following new text, Retry
│  │  ├─ Bubble.tsx, AnswerText.tsx # bubbles, sources, formatting
│  │  ├─ Composer.tsx              # style chips above the question box
│  │  ├─ QuestionBox.tsx           # question field, Send/Stop
│  │  ├─ ReviewView.tsx            # last game, habits, focus, review chat
│  │  └─ SettingsView.tsx
│  └─ lib/
│     ├─ ipc.ts                    # commands, events, types
│     ├─ conversation.ts           # follows the backend's conversation
│     └─ text.ts                   # display helpers
├─ package.json / vite.config.ts / tsconfig.json
└─ README.md
```

## 3. Data sources

### 3.1 LCU (League Client) API

The client writes a `lockfile` while running:

```
LeagueClient:PID:port:password:https
```

- **macOS path:** `/Applications/League of Legends.app/Contents/LoL/lockfile`
- **Fallback discovery:** `ps ax -o pid,command | grep LeagueClientUx`, then regex
  `--app-port=(\d+)` and `--remoting-auth-token=([\w-]+)`.
- **Auth:** HTTP Basic `riot:<password>` against `https://127.0.0.1:<port>`.
- **Cert:** self-signed. The client must accept invalid certs *only* for LCU requests
  (`reqwest::ClientBuilder::danger_accept_invalid_certs(true)` scoped to this client).
- **WSS:** `wss://127.0.0.1:<port>/`, same Basic auth.

Endpoints used:

| Method | Endpoint | Purpose |
| --- | --- | --- |
| GET | `/lol-gameflow/v1/gameflow-phase` | Current phase |
| GET | `/lol-champ-select/v1/session` | Full champ-select session |
| GET | `/lol-champ-select/v1/current-champion` | Hovered champion id |
| GET | `/lol-lobby/v2/lobby` | Queue/lobby info |
| GET | `/lol-summoner/v1/current-summoner` | Riot ID |
| GET | `/riotclient/region-locale` | Region |
| GET | `/lol-gameflow/v1/session` | Queue and game number |

WSS subscriptions (subscribe by sending `[5, "<event>"]`; events arrive as
`[8, "<event>", {eventType, uri, data}]`):

- `OnJsonApiEvent_lol-champ-select_v1_session`
- `OnJsonApiEvent_lol-gameflow_v1_gameflow-phase`

Poll every ~1s as a fallback if the WSS connection drops.

> LCU is unsupported by Riot. Isolate it behind an adapter, add hard timeouts, and never
> rely on undocumented behavior without a fallback.

### 3.2 Live Client Data API (M2)

`https://127.0.0.1:2999/liveclientdata/allgamedata` while a game is in progress. Provides
the active player's level/gold and every player's champion/team/level/items/scores plus
`gameTime`. It also includes `events` as an **object** wrapping an `Events` array
(`ChampionKill`, `TurretKilled`, `DragonKill`, `BaronKill`, etc.). Officially documented and
read-only.

Note: `activePlayer` does **not** include `championName` or `items`; those must be read from
the matching `allPlayers` entry (by summoner/riot id). The parser now reads `events.Events[]`
and derives objectives, first blood/tower, aces, dragon types, and a recent activity log,
plus KDA/CS/wards from `allPlayers[].scores`.

M2 uses it for **draft continuity**: the champ-select session disappears at game load, so
the last draft is archived and merged with live data so your champion, role, and both team
compositions stay on screen. M6 would add event-driven recommendation pivots on top of the same
data; see [M6-ADAPTIVE-BUILDS.md](M6-ADAPTIVE-BUILDS.md).

### 3.3 Data Dragon

| Endpoint | Data |
| --- | --- |
| `/api/versions.json` | Patch list (first = latest) |
| `/cdn/{ver}/data/en_US/champion.json` | Champions (numeric `key` → name/id) |
| `/cdn/{ver}/data/en_US/item.json` | Items |
| `/cdn/{ver}/data/en_US/runesReforged.json` | Runes |

No key required. Cached per patch.

### 3.4 OP.GG MCP

- Endpoint: `https://mcp-api.op.gg/mcp` (Streamable HTTP; no API key or env required).
- Client: JSON-RPC over Streamable HTTP (`initialize` → `notifications/initialized` →
  `tools/call`). A fresh session is opened per tool call to avoid stale session ids.
- Tool output: a compact **class-DSL** (`class X: fields` + `X(...)`), parsed into JSON by
  `opgg/dsl.rs`.
- Tools:

| Tool | Use |
| --- | --- |
| `lol_get_champion_analysis` | Meta items, runes, skills, spells, counters |
| `lol_get_lane_matchup_guide` | Specific lane matchup (M3) |
| `lol_list_champion_details` | Ability/stat metadata |
| `lol_list_items` | Item metadata |

Champion names are normalized to OP.GG's `UPPER_SNAKE_CASE` (e.g. `Lee Sin` → `LEE_SIN`,
`Kai'Sa` → `KAI_SA`). Cache results per `(patch, champion, role, game_mode)`.

> **Baseline order:** u.gg is the primary baseline source, with OP.GG MCP as the fallback.
> u.gg is read from its internal JSON feed
> (`https://stats2.u.gg/lol/1.5/overview/{patch}/{mode}/{championId}/{apiVersion}.json`),
> not by scraping the page. The feed is keyed by region → rank → role and carries items, runes,
> shards, skill order, and win/loss totals. Only `ranked_solo_5x5` and `normal_aram` are used;
> other queues fall back to OP.GG. The page itself returns 403 to non-browser clients, and
> Mobalytics is not used for the baseline (Cloudflare 403, no public API).

### 3.5 OpenRouter

- Base: `https://openrouter.ai/api/v1` (OpenAI-compatible Chat Completions).
- Auth: `Authorization: Bearer sk-or-...`.
- Default model: `deepseek/deepseek-v4.1-flash-1017`.
- Tool calling enabled via `tools: [{type:"function", function:{...}}]`.
- Web search via the `openrouter:web_search` server tool (Exa for DeepSeek). The model decides
  when to search and may search more than once; results surface as `message.annotations[]` of
  type `url_citation`.
- Web grounding is allowlisted to League sites, with `u.gg` and `mobalytics.gg` as the primary
  sources and OP.GG, LoLalytics, MetaSRC, and Riot/wiki pages as fallbacks. The server tool's
  `allowed_domains` is a filter, not a ranking, so the primary-site preference is applied through
  the research query and system prompt (best-effort for this path).

### 3.6 Riot API

The player's own ranked games, with their key in `X-Riot-Token`. The regional host follows from the
server (`Platform`).

| Endpoint | Purpose |
| --- | --- |
| `/riot/account/v1/accounts/by-riot-id/{name}/{tag}` | Player ID for this key |
| `/lol/match/v5/matches/by-puuid/{id}/ids?type=ranked` | Newest games |
| `/lol/match/v5/matches/{match}` and `…/timeline` | One game |

Opening the Review tab and the end of a ranked game start a sync. It fetches only games that are not
saved yet, until 20 count; remakes are saved but do not count. Riot lists a game a little after it
ended, so the app looks up to six times over about 16 minutes.

## 4. LCU bridge

### 4.1 Credential lifecycle

```text
app start / timer
  ├─ try lockfile at known macOS path
  │    └─ if PID alive -> parse port/password
  ├─ else run ps fallback -> parse args
  ├─ connect: GET /lol-gameflow/v1/gameflow-phase (health check)
  └─ on failure: retry with backoff; re-resolve on client restart
```

Store the last known credentials in memory only. Never persist them.

### 4.2 Champ-select parsing

```ts
type ChampSelectState = {
  phase: "None" | "Lobby" | "Matchmaking" | "ChampSelect" | "InProgress";
  myCellId: number;
  myChampionId: number;          // 0 if not picked
  myRole: "TOP" | "JUNGLE" | "MID" | "ADC" | "SUPPORT" | "FILL";
  mySpells: number[];
  allies: { cellId: number; championId: number; position: string }[];
  enemies: { cellId: number; championId: number }[];
  bans: number[];
  isLockedIn: boolean;
};
```

Rules:

- `myCellId = localPlayerCellId`.
- `myChampionId = myTeam[myCellId].championId`.
- Role from `myTeam[myCellId].assignedPosition`:
  `top → TOP`, `jungle → JUNGLE`, `middle → MID`, `bottom → ADC`, `utility → SUPPORT`,
  empty → `FILL`.
- Lock-in: flatten `actions[]`, find `actorCellId === myCellId && type === "pick" && completed`.
- Enemies from `theirTeam[].championId` (draft reveals after lock-in; blind hides until
  game start).

### 4.3 Mock mode

**Mock mode** (Settings → Mock mode, persisted in `settings.json`) loads fixtures instead of
contacting the client, so the UI can be developed and tested without LoL running.

### 4.4 In-game continuity

The champ-select session 404s as the game loads, so the bridge must not throw the draft away.
All rules live in `lcu/game.rs` as one function: `LcuState::apply(event)` changes the state and
returns whether the panel needs an update and whether the conversation has to be reset. The
supervisor and the WebSocket listener only send events, so whole matches can be replayed in tests.

- **Archive, don't clear:** when the session endpoint returns 404, keep the last
  `ChampSelectState` during `ChampSelect`, `GameStart`, `InProgress` and `Reconnect`. The event
  arrives before the phase changes, so a dodge is recognised by the next phase (`Lobby`,
  `Matchmaking`, …), which clears the draft.
- **Client closed:** losing the client clears the draft too, except during a game.
- **Live overlay:** while `phase == InProgress`, `liveclient.rs` polls `:2999` every second
  and parses `InGameState` (game clock, my champion/level/gold/items, allies, enemies,
  scores, respawn state).
- **Champion identity:** `activePlayer` omits `championName`/`items`; resolve them from the
  `allPlayers` entry matched by summoner/riot id (gold/level still come from `activePlayer`
  where available).
- **Merge:** my team is the team (ORDER/CHAOS) of the active player. Live `position` is
  often blank in non-ranked modes, so recover role/positions by matching `championName`
  against the archived draft; carry the stored queue/role when live data cannot provide it.
- **Loading gap:** between champ select and the live client being ready, `InProgress` with
  no `:2999` data keeps the draft visible with a "Loading into game…" status.
- **App starts mid-game:** no draft exists; derive everything from `:2999` (role may be
  `FILL`) and fetch the baseline for the detected champion.
- **Cleanup:** leaving `InProgress` clears `InGameState` and, once back in `None`/`Lobby`,
  the archived draft.

`Snapshot` therefore carries both `champSelect` (archived draft) and `inGame` (live state);
the panel prefers `inGame` when present.

## 5. Knowledge layer

### 5.1 Data Dragon

- Resolve the latest patch once, then fetch champions/items/runes.
- Refresh when the patch changes.
- Map numeric champion IDs (from LCU) to Data Dragon names.

### 5.2 Baseline (u.gg → OP.GG)

- On lock-in, try u.gg first for `(champion, role, game_mode)`.
- u.gg uses the current Data Dragon patch (`16.23.1` → `16_23`), World region, Emerald+ rank,
  and the requested role. The raw feed is cached per `(patch, champion, game_mode)` because it
  contains every role; the mapped `MetaBaseline` is cached per `(patch, champion, role, mode)`.
- Only `ranked` and `aram` use u.gg. Other queues, missing Data Dragon data, or a u.gg failure
  fall through to OP.GG's `lol_get_champion_analysis` (also cached, fresh then stale).
- **Role resolution:** use the assigned position when available. ARAM uses u.gg's role `6` and
  displays `ARAM`. Roleless Summoner's Rift modes pick the u.gg role with the largest sample,
  then fall back to OP.GG's `data.summary.positions[]`.
- Normalize either source into a `MetaBaseline` (items/runes/skills/spells) for the UI. The AI
  layer receives the same data as structured context.
- u.gg supplies win rate and game count only; pick rate and tier stay at 0 and are hidden in the
  card. OP.GG fallback still fills all stats.
- Between equally levelled skills, the one maxed first is listed first, for both sources.
- **Second source:** once a u.gg baseline is shown, OP.GG's build for the same pick is loaded in
  the background. It fills in boots when u.gg lists none (labelled `Boots · OP.GG`) and is sent to
  the AI as `secondBaseline`. A failure changes nothing, and a late result for an earlier pick is
  dropped.
- Cache 24h per `(patch, champion, role, game_mode)`, plus a hard patch boundary.

### 5.3 Region

u.gg is read from its World aggregate and OP.GG's analysis tool does not take a region, so the
baseline is region-agnostic. The Settings region override is retained for future Riot API
personalization.

## 6. AI layer (OpenRouter, Codex, Claude Code)

`ai/conversation.rs` is the only code that changes the conversation. `ask` and `follow_up` share
one path: claim the single request slot, research, build the messages, stream, store the answer.
Every request has its own stop flag, checked under the same lock as every change, so a stopped
request can never write into a newer one.

Every provider receives the same `ChatRequest` (system + transcript) through
`Provider::stream`:

- **OpenRouter** — Chat Completions, default provider. Server-side web search.
- **Codex** — official `codex exec` when the CLI is installed (`auto`), otherwise the
  experimental direct transport that reuses `~/.codex/auth.json` and calls the Codex Responses
  backend. The app never stores Codex tokens; the direct transport refreshes and writes the
  refreshed bundle back to `auth.json`.
- **Claude Code** — runs the unmodified official `claude` CLI with the user's existing login.
  No token extraction or storage.

Requests never silently fall back to a different provider: billing/usage would change. The user
must switch providers in Settings.

### 6.1 Credential flow

OpenRouter:

1. **Sign in with OpenRouter** runs OAuth PKCE with a loopback callback (`127.0.0.1:<port>`),
   exchanges the code for an `sk-or-...` key, and stores it in the Keychain.
2. **Connect from OpenCode** spawns `opencode auth export`; parse the JSON list, select the
   `integrationID === "openrouter"` entry with `value.type === "key"`, and store `value.key`.
3. Fallback: manual key paste.
4. Never log the key; Settings shows only a masked prefix.

Codex:

- `auto` uses the Codex CLI if found, else `~/.codex/auth.json`.
- Codex may first say what it is about to do. Only its last message (CLI) or the messages not
  marked `commentary` (direct) are shown.
- `cli` runs `codex exec --json --sandbox read-only ...`; `OPENAI_API_KEY`/`CODEX_API_KEY` are
  removed from the child environment so the login is used.
- `direct` sends a streamed Responses request to `chatgpt.com/backend-api/codex/responses` with
  `Authorization: Bearer <access>` and `chatgpt-account-id`. It refreshes via
  `auth.openai.com/oauth/token` when the JWT expires and retries once on 401.
- The direct transport is experimental; it is a private endpoint and shares the same refresh
  token as the Codex CLI.

Claude Code:

- Runs `claude -p ... --output-format stream-json --verbose --include-partial-messages
  --safe-mode --effort medium --system-prompt ...`. Safe mode keeps the login but leaves out the
  player's plugins, MCP servers, skills and `CLAUDE.md`.
- Strips `ANTHROPIC_API_KEY`/`ANTHROPIC_AUTH_TOKEN` from the child environment.
- `--tools WebSearch` when web research is on, otherwise no tools at all. There is no `WebFetch`:
  u.gg and Mobalytics refuse Claude Code's page reader (403).
- No Anthropic tokens are read, stored, or logged.

### 6.2 Game context

```ts
type GameContext = {
  patch: string;
  gameMode: string;
  phase: string;
  champion: string;
  role: string;
  style: "AP" | "AD" | "Bruiser" | "Tank" | "Support" | "Custom";
  note: string;
  allies: string[];
  enemies: string[];
  baseline: MetaBaseline | null;
  secondBaseline: MetaBaseline | null; // OP.GG, when the baseline is from u.gg
  inGame: {
    gameTime: number;
    level: number;
    gold: number;
    kda: { kills: number; deaths: number; assists: number };
    cs: number;
    wards: number;
    items: string[];
    objectives: {
      myTeam: TeamObjectives;
      enemyTeam: TeamObjectives;
      dragonTypes: string[];
      firstBlood: string;
      firstTower: string;
      recentEvents: string[];
    };
    allies: LivePlayerContext[];
    enemies: LivePlayerContext[];
  } | null;
};
```

In both baselines `fourthItems`/`fifthItems` are sent as `nextAfterCore`/`laterItems`, because u.gg
counts boots as an item slot and OP.GG does not. The user message starts with the `Shop`: every item
that can be bought on the map, with price and components, from the cached Data Dragon files
(`ddragon::shop`). It is left out for modes with their own shop.

`WEIGH_THE_GAME` in `prompt.rs` is part of the first prompt and of every follow-up (ADR-022).

The user message starts with `Current patch: <patch>` — resolved from the live/Data Dragon
patch, then the baseline patch, else `unknown` — followed by `Current game context (JSON)` and
the default comp-analysis prompt. Style buttons append `Requested style: <style>.`; the
free-text box is appended last as `Additional question: <text>`. Pressing **Ask** with an empty
box sends the default prompt unchanged. If the baseline reports a different patch label, the
first line includes it (e.g. `Current patch: 16.23.1 (baseline label: 16.23)`).

### 6.3 Orchestration

1. Read the current game context from state (draft or live) and the OP.GG baseline.
2. Resolve the current patch (live/Data Dragon → baseline → `unknown`) and pin it in both the
   system rules and the top of the user prompt; older-patch sources are treated as stale.
3. For an initial build, inject the full context as JSON and the default comp-analysis prompt.
   For a follow-up, send the initial assistant answer, the last `historyLimit` turns (default
   12), and a fresh `Current game state (JSON)` block plus the question. Prior answers are
   labelled potentially stale.
4. Run the shared research step: `auto` uses OpenRouter's server tool for OpenRouter and native
   provider search for Codex/Claude; explicit `exa`/`parallel`/`firecrawl` run two allowlisted
   searches — primary `u.gg`/`mobalytics.gg`, then the secondary sites — and inject the merged,
   primary-first results as `Web research (patch X)`. The primary tier is capped at 6 results and
   the secondary tier at 2 so fallback sites cannot dilute the answer.
5. Dispatch to the selected provider. OpenRouter enables the `openrouter:web_search` server tool
   (Exa engine, 5 results, 2 searches max, 8-domain allowlist ordered primary-first); Codex direct
   enables its native `web_search` tool; Claude Code allows `WebSearch`. The system
   prompt tells every provider to prefer u.gg/Mobalytics and include both in its query.
   `SearchRule` decides when to search: Codex and OpenRouter verify first, Claude searches at most
   twice, or only for what is missing when both sites' builds for the patch are in the prompt.
6. Stream answer text to the UI. Reasoning is not shown; the panel says Thinking until text
   arrives.
7. Collect provider citations plus markdown links into per-turn sources, and show them
   under each answer. One log line per answer gives provider, model, time to first text, total time
   and searches.
8. On timeout/error/empty output → keep the baseline and show the error with Retry.

### 6.4 Output

The model returns a concise plain-text build plan (no JSON):
`Build`, `Why`, `Skills/Runes`, `Pivots`, with inline citations when web results are used.
`AnswerText.tsx` shows headings, lists, bold and links as React elements; anything else, HTML
included, stays plain text. A caption such as `Claude · 2 sources · 1 search` opens the source list.
The structured baseline cards remain the authoritative item/rune view.

### 6.5 Request shape

```json
POST https://openrouter.ai/api/v1/chat/completions
Authorization: Bearer sk-or-...
{
  "model": "deepseek/deepseek-v4.1-flash-1017",
  "messages": [
    { "role": "system", "content": "You are OnlyLeague, a concise build coach…" },
    { "role": "user", "content": "<GameContext JSON + default prompt + style + question>" }
  ],
  "stream": true,
  "max_tokens": 6000,
  "temperature": 0.5,
  "reasoning": { "effort": "high" },
  "tools": [
    { "type": "openrouter:web_search",
      "parameters": {
        "engine": "exa",
        "max_results": 5,
        "max_uses": 2,
        "max_total_results": 10,
        "allowed_domains": ["u.gg","mobalytics.gg","op.gg","lolalytics.com",
                            "leagueoflegends.com","wiki.leagueoflegends.com",
                            "metasrc.com","leagueoflegends.fandom.com"] } }
  ]
}
```

### 6.6 Caching

- AI results are cached only for pre-game (champ-select) initial builds:
  `hash(patch, gameMode, champion, role, style, note, sortedEnemies, phase, provider, model,
  webSearch)`.
- Follow-up turns and in-game requests are always fresh so live gold/items/enemy items and the
  latest objectives are respected.
- Baseline and Data Dragon caches are separate and always available.

### 6.7 Model and provider configuration

- **OpenRouter** `model` defaults to `deepseek/deepseek-v4.1-flash-1017`. The installed app uses
  whatever slug is in `settings.json`.
- **Codex** `modelCodex` defaults to `gpt-6-luna` when blank.
- **Claude Code** `modelClaude` blank means the CLI default.
- The request pins `reasoning.effort = "high"` for OpenRouter/Codex direct — supported by the
  models checked (Gemini, MiniMax, DeepSeek, Claude, GPT) — and `max_tokens` is **6000** so
  reasoning tokens leave room for the visible answer.
- Conversation history is capped by `historyLimit` (default 12) to bound cost; the full thread
  remains in memory for the UI.
- `finish_reason` and `usage.completion_tokens_details.reasoning_tokens` are logged for tuning.
- If a provider/model does not support streaming or web search, the request fails visibly; the
  baseline stays available.

## 7. UI layer

- **Tray:** Show panel · Settings · Quit (`tauri-plugin-tray`).
- **Panel:** frameless, always-on-top, draggable, `skipTaskbar`, transparent, 380×560,
  shown without stealing focus, hidden until needed.
- **Hotkey:** `⌘⇧L` toggles the panel (`tauri-plugin-global-shortcut`).
- **Auto behavior:**
  - `ChampSelect` → show panel, fetch session, render baseline at lock-in.
  - `InProgress` → keep the archived draft, poll Live Client Data, show game clock /
    level / gold / both teams (no hiding; the panel is the companion view).
  - `None` / `Lobby` → "Waiting for champ select" and clear the previous game.
- **Panel sections:** header → status → game bar → chat → question box (ADR-020).
  - **Game bar:** one line with champion and live stats. It opens the objectives, teams and
    baseline. Open while nothing has been asked, folded by every question, open again after
    **New build**.
  - **Chat:** questions on the right, answers on the left, three dots until the first text. New
    text is followed until its question reaches the top or the player scrolls up. A stopped or
    failed question keeps its bubble and partial text, with the reason and **Retry**.
  - **Question box:** fixed at the bottom. **AP / AD / Bruiser / Tank / Support** start a new chat;
    an empty question sends the default "analyze both comps" prompt. Send turns into Stop while an
    answer is written.
- **Review tab:** last game with its moments → AI review → focus → habits → questions. Opening it
  asks for one review per game (ADR-023).
- **Settings:** Riot API key, provider (OpenRouter / ChatGPT Codex / Claude Code), per-provider models, Codex
  transport (`auto`/`cli`/`direct`), web research mode + optional direct search key,
  conversation history limit, region override, hotkey, mock mode/scenario, and OpenRouter
  connection (OAuth, Connect from OpenCode, manual key, masked status).
- **Launch at login:** `tauri-plugin-autostart`.

## 8. IPC (Tauri commands & events)

Commands:

| Command | Description |
| --- | --- |
| `get_state()` | Phase + archived draft + in-game state + baseline |
| `request_build({style, note})` | Start a streaming initial build |
| `ask_follow_up({question})` | Continue the conversation with fresh game state |
| `get_conversation({target})` | The whole `build` or `review` chat |
| `open_review()` | Everything in the Review tab; also looks for new games |
| `request_review()` / `ask_about_review({question})` | Review the newest game / ask about it |
| `set_focus({kind})` | Choose the goal to work on, or `null` for none |
| `riot_status()` / `set_riot_key(key)` | Riot API key status/storage |
| `reset_conversation()` | Clear the thread |
| `cancel_ai({target})` | Stop the request of the `build` or `review` chat |
| `get_settings()` / `save_settings(settings)` | Read/write non-secret settings |
| `refresh_baseline()` | Re-fetch the meta baseline |
| `openrouter_status()` | Key connected flag + masked hint |
| `openrouter_oauth()` | Run OpenRouter PKCE and store the key |
| `connect_openrouter()` | Import the OpenCode key and save it to the Keychain |
| `set_openrouter_key(key)` | Manual key entry |
| `codex_status()` / `claude_status()` | Provider detection/login status |
| `search_status()` / `set_search_key(key)` | Direct search key status/storage |

Events to the frontend:

| Event | Payload |
| --- | --- |
| `state-changed` | Phase + draft + in-game + baseline |
| `conversation-changed` | The whole conversation (`AiState`), after every change except new text |
| `answer-token` | The next piece of answer text |
| `review-conversation-changed`, `review-answer-token` | The same for the review chat |
| `review-changed` | Newly loaded games with their habits and goal |
| `open-settings` | – |

`conversation-changed` and `answer-token` are sent while the conversation is locked, so they
arrive in order and the panel never has to work out the conversation itself.

## 9. Storage

App data directory: `~/Library/Application Support/com.onlyleague.app/`

```
settings.json                       # non-secret settings
cache/
  ddragon/{patch}/champion.json
  ddragon/{patch}/item.json
  ddragon/{patch}/runesReforged.json
  ugg/{patch}/{champion}-{role}-{game_mode}.json
  ugg/raw/{patch}/{champion}-{game_mode}.json
  opgg/{patch}/{champion}-{role}-{game_mode}.json
  ai/{hash}.json
review/                             # kept, not a cache
  account.json
  {account}/matches/{match}.json    # without names or player IDs
  {account}/answers/{match}-{provider}-v{n}.json
  {account}/focus.json
```

Keychain: service `onlyleague`, accounts `openrouter`, `riot` and `search` (direct
Exa/Parallel/Firecrawl key). Codex and Claude tokens are owned by their CLIs and are never stored by the app.

The release and dev builds share this directory and Keychain entry because the bundle ID is
unchanged (`com.onlyleague.app`); installing a release does not require reconnecting OpenRouter.

## 10. Error handling & state

- LCU errors are non-fatal: keep last state, retry with exponential backoff.
- Live Client Data errors while `InProgress` keep the archived draft and retry; the
  "Loading into game…" state covers the gap.
- Knowledge failures fall back to cached data, then to "baseline unavailable".
- AI failures always degrade to the baseline plus a visible notice.
- All external calls have hard timeouts (LCU 2s, Live Client 2s, Data Dragon 10s, OP.GG
  20s, OpenRouter 120s).

## 11. Security

- Read-only LCU usage; no write verbs are issued.
- OpenRouter/search keys in Keychain only; redacted from logs and diagnostics. Keys are saved
  by sending the command to `security -i` over stdin, so they never appear in the process list,
  and are read back to confirm that they were stored (ADR-019).
- Codex direct transport treats `~/.codex/auth.json` as a password. Tokens are never logged or
  returned to the frontend; refresh writes the updated bundle back to the same file. The direct
  transport is opt-in/experimental.
- Claude Code is run as the unmodified official CLI; the app does not read Anthropic tokens.
- Child CLIs get `OPENAI_API_KEY`, `CODEX_API_KEY`, `ANTHROPIC_API_KEY`, and
  `ANTHROPIC_AUTH_TOKEN` removed so OAuth/plan logins are used.
- LCU credentials (port/password) held in memory only.
- User-Agent identifies the app; no spoofing.

## 12. Build & release

- `pnpm check` runs everything that has to pass before a commit: type check, interface tests,
  formatting, Clippy, and the offline Rust tests.
- `pnpm app:build` = `PATH="$HOME/.cargo/bin:$PATH" tauri build`; runs `pnpm build`
  (`tsc && vite build`), then the Rust release build and macOS bundling.
- Outputs `OnlyLeague.app` and `OnlyLeague_0.1.0_aarch64.dmg` under
  `src-tauri/target/release/bundle/`.
- The local release is a thin **arm64** binary, ad-hoc signed
  (`codesign --force --deep --sign -`), and installed to `/Applications/OnlyLeague.app`.
- Release starts hidden in the tray (`visible: false`); the panel is shown from the tray or
  `⌘⇧L`.
- Same bundle ID (`com.onlyleague.app`) as dev, so settings, caches, and the Keychain entry are
  shared; no re-connect is needed.
- `spctl` reports `rejected` for an ad-hoc signature — expected for a local, non-notarized
  build. Not suitable for public distribution.
- Builds may warn that `rust-objcopy` cannot load `libLLVM.dylib` while stripping debug info;
  this is non-fatal and the app still runs.
- Exact commands, verification, updating, and troubleshooting: [RELEASE.md](RELEASE.md).

## 13. Deferred: in-game pivots (M6)

Live-state capture and the richer event/objective context are shipped; automatic build pivots
are still deferred. The design note covers triggers (death, purchase, enemy item spike,
objectives), debounce/budget rules, cost/latency, and phased work:
[M6-ADAPTIVE-BUILDS.md](M6-ADAPTIVE-BUILDS.md).
