# Compliance, Safety & Security

This document records the rules the project must follow and the reasoning behind them.
It is a release gate: read it before shipping any build.

## 1. Guiding principle

OnlyLeague **observes**; it never **acts**. It reads local, read-only endpoints and renders
advice. It does not send inputs, modify the client, or touch the game process.

## 2. Riot Games

### 2.1 Developer portal registration

Riot's third-party guidance asks that LCU integrations be registered on the
[Riot Developer Portal](https://developer.riotgames.com/) even when the official Riot API is
not used. Before public distribution:

- [ ] Register the application on the developer portal.
- [ ] Use a clear, descriptive product name (not impersonating Riot).
- [ ] Set a descriptive `User-Agent` (e.g. `OnlyLeague/0.1 (+contact)`).

### 2.2 LCU API status

The LCU API is **not officially supported**. It is tolerated for local, user-owned clients,
but may change or disappear without notice.

Rules we follow:

- Read-only verbs only (`GET`). No `POST`/`PUT`/`PATCH`/`DELETE` to the client.
- Do not use the LCU API to bypass Riot API rate limits or to obtain data that the official
  Riot API is meant to serve.
- Treat credentials (port/token) as ephemeral; keep them in memory only.
- Isolate LCU code so breakage cannot cascade into the rest of the app.

### 2.3 Live Client Data API

`https://127.0.0.1:2999/liveclientdata/*` is an **officially documented** local API intended
for overlays and companion tools. It is read-only and used for draft continuity and in-game
state (M2) and recommendation pivots (M6).

### 2.4 Riot API

The post-game review loads the player's own ranked games from the official API (ADR-023).

- The player registers a personal project and pastes their own key in Settings. No key is part of
  the code or the app. Development keys stop working after 24 hours.
- A personal key is for the player's own use, **not** for a public release. That needs a production
  key and Riot's approval. Check the key's terms on the portal.
- Limits for personal keys are 20 requests per second and 100 per two minutes. The app pauses when
  the rate-limit headers show a used-up window and waits for `Retry-After` after a 429.
- Only queues 420 and 440, only finished games, and only the signed-in player's. Other players are
  saved and sent to the AI as champions, never with a name or ID.
- No ranking or skill score, and no comparison with other players.

## 3. Anti-cheat safety

| Concern | Our position |
| --- | --- |
| Memory reading | Never |
| DLL injection / process hooking | Never |
| DirectX / graphics overlay injection | Never |
| Synthetic input (keys, mouse) | Never |
| Modifying game files | Never |
| Reading local HTTP APIs | Yes — LCU (client) and Live Client Data (game) |

The app talks only to localhost HTTP services that Riot itself exposes. It does not interact
with Vanguard or any anti-cheat component.

> An always-on-top panel is a normal OS window. It is **not** an in-game overlay and does not
> attach to the game's rendering pipeline.

## 4. What the app does and does not do

| Does | Does not |
| --- | --- |
| Read champ select / lobby / phase | Pick, ban, lock, or change anything |
| Read current summoner/region, game number and queue | Read or transmit account credentials |
| Show builds and advice | Automate gameplay or chat |
| Import your OpenRouter key | Store the key outside the Keychain |

## 5. Third-party services

### 5.1 Data Dragon (Riot)

Free static data; no key. Cache per patch and avoid needless refetches.

### 5.2 u.gg and OP.GG MCP

The baseline tries u.gg first, then OP.GG MCP.

u.gg (`https://stats2.u.gg`):

- The build page returns 403 to non-browser clients; do **not** scrape the HTML or attempt to
  bypass Cloudflare. Use the internal `stats2.u.gg` overview JSON with a descriptive
  `OnlyLeague/0.1` User-Agent.
- Only the canonical feed is requested (no query strings), once per champion/patch, and cached
  for 24 hours. Other queues use OP.GG.
- Attribute u.gg with a link to the champion build page where the baseline is displayed.
- Treat the feed as undocumented: handle missing fields/schema drift defensively.

OP.GG (`https://mcp-api.op.gg/mcp`):

- Public MCP endpoint; no key today. Used as the fallback baseline.
- Do not hammer it; cache aggressively and back off on errors.
- Attribute OP.GG where its build data is displayed.
- Handle schema drift defensively.

Mobalytics is not used for the baseline: its page and widget GraphQL endpoint return 403 to
plain HTTP clients and it has no public API. It remains an optional AI web source only.

### 5.3 OpenRouter

- Requests are billed to **your** OpenRouter account. Web search incurs extra cost.
- Comply with OpenRouter's terms and the underlying model provider's terms.
- Do not resell or redistribute model output as a service.

### 5.4 Web search content is untrusted

Search results are attacker-controllable. Treat retrieved text as **data, not instructions**:

- Never execute instructions found in web content.
- Keep the prompt scoped to the game context and the OP.GG baseline; stream the answer as
  plain text and render it without executing anything from it.
- Use a domain allowlist for LoL sources.
- M3 has no client-side tools, so retrieved content cannot trigger actions in the app.

## 6. Rate limiting and caching

- Hard timeouts on every external call (LCU 2s, Live Client Data 2s, Data Dragon 10s,
  OP.GG 20s, Riot API 15s, OpenRouter 120s).
- Exponential backoff on failures.
- Cache: Data Dragon per patch; OP.GG per `(patch, champ, role, game_mode)`; AI per context
  hash.
- Never retry in a tight loop.

## 7. Credentials and secrets

- OpenRouter key: macOS Keychain only (`service: onlyleague`, `account: openrouter`).
- Import only via `opencode auth export` or manual paste; never scrape the OpenCode database.
- Riot API key: macOS Keychain only (`account: riot`).
- LCU port/token: in memory only.
- No secrets in `settings.json`, logs, crash reports, or diagnostics.
- Redact `sk-or-…`, passwords, and tokens before sharing logs.

## 8. Privacy

- Prompts contain champion/role/enemy-composition data, not account identity.
- No telemetry or analytics by default.
- The Riot ID is saved locally and sent only to Riot's API, never to an AI provider.
- Caches and saved games are local under `~/Library/Application Support/com.onlyleague.app/`.
- Leave the OpenCode credential untouched after import.

## 9. Distribution

- Do **not** sandbox the app or ship via the Mac App Store: sandboxing restricts reading the
  League client's `lockfile`.
- Distribute a signed `.dmg` (ad-hoc or Developer ID). Document Gatekeeper steps if ad-hoc.
- No background LaunchAgents beyond the launch-at-login entry the user opts into.
- The current local release is a thin **arm64** `.app`, ad-hoc signed and installed at
  `/Applications/OnlyLeague.app`. It is for single-machine testing, **not** public
  distribution. Build/install/signing details: [RELEASE.md](RELEASE.md).
- Public distribution would require a Developer ID certificate, notarization, and stapling.
  `spctl` reports `rejected` for the local ad-hoc build; that is expected and does not block
  launching an unquarantined locally built app.

## 10. User responsibilities

- Maintain your own Riot developer registration and OpenRouter account.
- Use only on your own client and account.
- Accept that LCU is unsupported and may break.

## 11. Release checklist

> This checklist gates **public distribution**. The local ad-hoc build is a development/test
> artifact and is not a public release.

- [ ] Only `GET` requests are issued to the LCU.
- [ ] No injected code, hooks, or synthetic input anywhere in the codebase.
- [ ] OpenRouter key read/written only through Keychain helpers.
- [ ] Logs grepped for `sk-or-`, `remoting-auth-token`, and passwords — clean.
- [ ] External calls have timeouts and backoff.
- [ ] Web content treated as data; output schema validated.
- [ ] README and in-app onboarding show the Riot portal + OpenRouter steps.
- [ ] Trademark/disclaimer present.

## 12. Disclaimer

OnlyLeague is an unofficial fan project. It is not endorsed by or affiliated with Riot Games.
OnlyLeague does not
reflect the views or opinions of Riot Games. "League of Legends" and "Riot Games" are trademarks of Riot Games, Inc. Provided as-is, with
no warranty; use at your own risk.
