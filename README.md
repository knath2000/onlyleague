# OnlyLeague

A lightweight macOS background app that reads League of Legends champ select and the live
game, and gives you an **AI-tailored item build** on demand — grounded in u.gg meta data
(with OP.GG as a fallback), Riot's Data Dragon, and live web search that prioritizes u.gg and
Mobalytics. It supports follow-up conversation with fresh game state and optional
ChatGPT/Codex and Claude Code logins.

> **Status:** **M3 + PLAN-V2 complete + local release installed.** Pick a style (AP / AD /
> Bruiser / Tank / Support) or type a request, then keep asking follow-ups; the model gets a
> fresh live snapshot (objectives, KDA, CS, wards, items) on every turn. Providers: OpenRouter
> (default), ChatGPT/Codex, and Claude Code. A native arm64 release (0.1.0, ad-hoc signed) is
> installed at `/Applications/OnlyLeague.app` — see [docs/RELEASE.md](docs/RELEASE.md).
> Remaining: **M4** (caching/resilience polish) and the rest of **M5** (launch-at-login,
> onboarding, branded icon).

## What it does

- Detects the running League client and its champ select through the local **LCU API**.
- At lock-in, shows your champion, role, and an instant meta baseline build (items, boots,
  skill order, runes).
- Keeps your champion, role, and both team compositions on screen after the game loads via
  Riot's read-only Live Client Data API (game clock, level, gold, items).
- On request, asks an AI to tailor the build to your exact enemy composition and situation,
  streaming the answer with cited sources.
- Keeps a follow-up conversation; every turn includes the current objectives, KDA, CS, wards,
  gold, items, deaths, and enemy builds, so "what should I buy next?" stays current.
- After a ranked game, the **Review** tab shows the moments that mattered, habits over your last 20
  ranked games and one goal to work on. It needs your own Riot API key.
- Optional ChatGPT/Codex and Claude Code providers use their existing local logins.
- Runs quietly as a **tray app** with a hotkey-summoned floating panel.

## Key decisions

| Area | Choice |
| --- | --- |
| Platform | macOS only |
| Stack | Tauri v2 (Rust backend + React/TypeScript/Vite frontend) |
| AI providers | **OpenRouter** (default), **ChatGPT/Codex**, **Claude Code** (optional) |
| Default model | `deepseek/deepseek-v4.1-flash-1017` (slug configurable) |
| Credential | OpenRouter OAuth/API key/OpenCode import; Codex and Claude reuse their installed CLI logins |
| v1 scope | Champ-select detection + on-demand AI builds + live follow-up conversation |
| Live game state | Objectives/events, KDA, CS, wards, items, deaths (Live Client Data) |
| Write policy | **Read-only** — no client writes, no input automation, no game-process injection |

## Documentation

| Document | Contents |
| --- | --- |
| [docs/PLAN.md](docs/PLAN.md) | Master plan: goals, scope, flows, decisions, roadmap |
| [docs/PLAN-V2.md](docs/PLAN-V2.md) | Implemented plan: follow-up conversation, rich live context, multi-provider OAuth |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | System design, modules, data sources, AI orchestration, schemas |
| [docs/MILESTONES.md](docs/MILESTONES.md) | Phased deliverables with acceptance criteria |
| [docs/RELEASE.md](docs/RELEASE.md) | Release build, `/Applications` install, signing, troubleshooting |
| [docs/M6-ADAPTIVE-BUILDS.md](docs/M6-ADAPTIVE-BUILDS.md) | M6 investigation: live events, triggers, cost, phased design |
| [docs/COMPLIANCE.md](docs/COMPLIANCE.md) | Riot/LCU compliance, anti-cheat safety, security, distribution |
| [docs/DECISIONS.md](docs/DECISIONS.md) | Decision log (ADR-style) |

## Roadmap at a glance

| Milestone | Outcome | Status |
| --- | --- | --- |
| M0 | Tauri scaffold: tray, floating panel, settings | ✅ |
| M1 | League client detection + champ-select parsing (+ mock mode) | ✅ |
| M2 | Baseline builds + in-game continuity (draft persists via Live Client Data) | ✅ |
| M3 | OpenRouter AI builds with style buttons + streaming | ✅ |
| M3.5 | Live context expansion + follow-up conversation + Codex/Claude providers | ✅ |
| M4 | Caching, resilience, sources UI | ⬜ |
| M5 | macOS packaging, launch at login | 🟡 local package installed; login/onboarding pending |
| M6 *(later)* | In-game build adaptation (pivots on items/gold/enemy comp) | ⬜ deferred (investigated) |

## Tech stack

- **Backend:** Rust, Tauri v2, `reqwest`, `tokio-tungstenite`, MCP over Streamable HTTP,
  `serde`.
- **Frontend:** React + TypeScript + Vite.
- **Tooling:** pnpm, `cargo`, Tauri CLI.
- **Integrations:** LCU API, Live Client Data API, Data Dragon, u.gg, OP.GG MCP, OpenRouter Chat
  Completions.

## Requirements (end user)

- macOS with the League of Legends client installed.
- Apple Silicon for the current installed release (the local build is arm64; source builds
  follow the host architecture).
- An AI provider: OpenRouter account/key (default), or an installed ChatGPT/Codex login, or an
  installed Claude Code login. OpenRouter keys can be imported from OpenCode or created with
  the built-in OAuth flow.
- A registered app on Riot's developer portal (required for LCU use; see
  [docs/COMPLIANCE.md](docs/COMPLIANCE.md)).

## Safety & compliance

OnlyLeague is strictly read-only with respect to the game:

- No memory reading, no DirectX hooking, no input automation.
- Uses only local HTTP endpoints: LCU, and Riot's official Live Client Data API (read-only).
- API keys are stored in the macOS Keychain and never logged.

See [docs/COMPLIANCE.md](docs/COMPLIANCE.md) for details.

## Quick start

Prerequisites: macOS, Node.js (with `pnpm`), and a Rust stable toolchain.

```bash
pnpm install
pnpm app:dev
```

`app:dev` adds `$HOME/.cargo/bin` to `PATH` for Tauri's Rust toolchain, so you don't need to
export it yourself. In dev the panel is shown on launch; in release it starts hidden in the
tray. Use `pnpm app:dev` (or `pnpm tauri dev` if `cargo` is already on your `PATH`).

Other useful commands:

```bash
pnpm check       # type check, all offline tests, formatting and Clippy
pnpm typecheck   # TypeScript
pnpm test        # interface tests
pnpm build       # vite production build
pnpm app:build   # macOS .app / .dmg bundle
```

### Release build

`pnpm app:build` produces `src-tauri/target/release/bundle/macos/OnlyLeague.app` and a `.dmg`.
The current local install is `/Applications/OnlyLeague.app` (arm64, ad-hoc signed). It starts
hidden in the menu bar; open the panel from the tray icon or with **⌘⇧L**. To install or update,
replace the bundle and re-run the ad-hoc signing step — full commands, verification, and
troubleshooting are in [docs/RELEASE.md](docs/RELEASE.md).

The release shares the dev bundle ID (`com.onlyleague.app`), so settings, caches, and the
Keychain OpenRouter key carry over without reconnecting. Ad-hoc signing is for this Mac only;
public distribution would need Developer ID signing and notarization.

> With League closed the panel shows "Waiting for League client". Enable **Settings → Mock
> mode** to preview a sample draft or the in-game view.
>
> First AI request: **Settings → AI provider**. OpenRouter supports **Sign in with
> OpenRouter**, **Connect from OpenCode**, or a pasted key. Codex uses an installed `codex`
> login (or `~/.codex/auth.json` via the experimental direct transport); Claude Code uses an
> installed `claude` login. Then pick a style in the panel or type a request. An empty **Ask**
> analyzes both team comps by default; typed text is appended to that prompt.
>
> After a build exists, the same input becomes a follow-up composer. Every follow-up includes a
> fresh live snapshot and a compact objectives strip appears during a game. **New build** or a
> style button starts a new thread.
>
> Practice Tool / ARAM / Blind Pick have no assigned roles; the app infers the champion's
> primary lane (or uses ARAM data) so the baseline still appears.

## License

TBD.
