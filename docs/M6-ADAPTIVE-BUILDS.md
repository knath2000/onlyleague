# M6 Investigation — In-Game Build Adaptation (Pivots)

**Status:** investigated 2026-12-06; **deferred** (automatic pivots not implemented).
**Update:** the richer live state is now implemented in PLAN-V2 — `events.Events[]` is parsed,
objectives/KDA/CS/wards are in `InGameState` and the AI context, and the panel shows an
objectives strip. Pivot triggers and automatic re-analysis remain deferred.
**Scope:** whether the app can analyze the live match (objectives, towers, enemy items/deaths)
and periodically update the recommended item path — for example, every time the player dies.

## Verdict

Yes, it is feasible and is a natural extension of the existing Live Client Data integration.
Most raw data is already available locally; the app already polls it every second. The missing
pieces are event parsing, a trigger/change-detection layer, an "adapt the current build" prompt,
and a pivot UI.

The app is read-only: it can **recommend** an updated path, never buy items or modify the game.

## What already exists

- **1s polling** of `allgamedata` (`src-tauri/src/lcu/supervisor.rs`).
- **Live player state** (`src-tauri/src/liveclient.rs`): champion, role, level, current gold,
  own items, allies/enemies, KDA, `isDead`, `respawnTimer`, game time.
- **Enemy items are already parsed** and already included in the in-game AI context
  (champion, level, items per enemy).
- **State emits** to the UI only when the parsed game state changes
  (`state.rs::apply_in_game`), so a "changed → react" path already exists.

## What is missing

1. ~~**The event stream is ignored.**~~ **Done:** `events.Events[]` is parsed for objectives,
   first blood/tower, aces, dragon types, and a recent activity log.
2. **No event cursor.** Events are cumulative. Process only new `EventID`s and reset the cursor
   on `GameStart` / a new game. (Context summaries recompute from the cumulative list; a cursor
   is only needed for triggers.)
3. **No trigger engine.** Nothing decides when re-analysis is worthwhile.
4. **No pivot prompt/UI.** The current AI request produces a full plan or answers a follow-up; a
   pivot should say "keep the build, change the next purchase."

## Event schema (Riot official sample)

From `https://static.developer.riotgames.com/docs/lol/liveclientdata_events.json` (wrapped in
`{ "Events": [...] }`):

| Event | Fields | Use |
| --- | --- | --- |
| `ChampionKill` | KillerName, VictimName, Assisters | kills; detect **your death**; enemy deaths |
| `TurretKilled` | `TurretKilled` (`Turret_T2_L_03_A`), KillerName, Assisters | towers per team/lane/tier |
| `InhibKilled` | `InhibKilled` (`Barracks_T2_R1`), KillerName, Assisters | inhibitors |
| `DragonKill` | DragonType, Stolen (`"True"`/`"False"`), KillerName | dragons, soul point, steals |
| `BaronKill` / `HeraldKill` | Stolen, KillerName, Assisters | barons/heralds |
| `FirstBrick` | KillerName | first tower (first blood = first `ChampionKill`) |
| `Ace` | Acer, AcingTeam | aces |
| `Multikill` | KillerName, KillStreak | multikills |
| `GameStart`, `MinionsSpawning` | — | phase markers |

Notes:

- `TurretKilled` / `InhibKilled` encode team and lane in the string (`T1`/`T2` = ORDER/CHAOS).
  Map them against `allPlayers[].team` to count your team's vs the enemy's structures.
- `Stolen` is a **string**, not a bool.
- `allPlayers[].scores` also exposes `creepScore` and `wardScore` (currently not parsed).

## Trigger design

A timer is the wrong default: noisy, expensive, and often inaccurate. Use event-driven triggers
with coalescing.

**Primary — your death.** `isDead` false → true (or `ChampionKill` with `VictimName` = you).
You are dead and about to shop, so the timing is natural. Debounce once per death.

**Secondary — your purchase.** When `my_items` changes, recompute the *next* buy. This is
arguably the best moment because it directly affects the build path.

**Secondary — enemy item spike.** When a key enemy completes an item (or two), re-evaluate
resistances/threats.

**Secondary — objective swing.** Enemy soul point, baron, 2+ towers down, ace. Coalesce.

**Always — manual.** A "Re-analyze" button/hotkey.

**Guards:** minimum 30–60s between AI calls, max ~8–10 pivots per game, skip if a context hash
has not materially changed (bucket gold/time, ignore small CS deltas), and queue at most one
follow-up while a request is streaming.

## Output and UX

Keep the baseline and the original build visible. Add a compact **Live pivot** card:

```
Next buy: Void Staff (instead of Rabadon's)
Why: Yasuo + Leona stacked MR; you already have Malignance + Sorcs.
Alternative: Zhonya's if Zed keeps diving you.
Trigger: died at 14:32 · enemy completed Shieldbow
```

This is cheaper, faster, and more actionable than regenerating a full build on every trigger.

## Cost and latency

- With web search: roughly **5–20s and ~$0.01–0.02** per pivot; ~$0.10–0.20 per game at 8
  deaths.
- Without web search (OP.GG baseline + live state only): **2–5s and under a cent**.
- Early death timers are ~6–10s, so a web-searching pivot may arrive after respawn. Recommended
  default: **no web search for pivots**, with a manual "verify with web" action.
- The API exposes **your** gold, not enemy/team gold. Enemy item value can be estimated from
  Data Dragon item costs, but true gold difference is unavailable.

## Constraints

- Official Live Client Data API, read-only; no injection or input automation. Same compliance
  posture as today.
- Riot policy discourages apps that "dictate player decisions"; present options and reasoning,
  not a single forced instruction.
- Reuse the existing 1s poll and cheap JSON parsing; only the debounced AI call is new work.

## Proposed phases (when M6 starts)

1. **M6a — richer live state (no AI):** parse `events`, derive objectives/towers/inhibs/
   dragons/barons, add KDA/CS/wards, expose in the snapshot; fixture tests.
2. **M6b — trigger engine (no AI):** death/purchase/objective detection, event cursor,
   debounce, context hash, settings toggles; emit `pivot-due` and log it.
3. **M6c — adaptive AI + UI:** short "next buy / why / alternative" prompt, separate cache,
   streaming pivot card, manual re-analyze.
4. **M6d — polish:** mock death scenario, per-game budget cap, optional notification when the
   panel is hidden, full-match validation.

## Open decisions

1. Auto-run on death vs ask-first. (Cost vs convenience.)
2. Output scope: next 1–2 purchases, or a revised full path.
3. Web search on pivots: off by default for speed/cost, or on for freshness.
4. Which triggers: death only, or death + purchase + enemy spike + objectives.
5. Per-game pivots/budget cap (e.g. 8 calls).
