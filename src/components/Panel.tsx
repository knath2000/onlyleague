import { useState } from "react";
import type {
  AiSource,
  AiState,
  AppInfo,
  ChampSelectState,
  InGameState,
  LivePlayer,
  Objectives,
  Settings,
  Snapshot,
  TeamMember,
} from "../lib/ipc";
import {
  askFollowUp,
  cancelAi,
  hidePanel,
  refreshBaseline,
  requestBuild,
  resetConversation,
} from "../lib/ipc";
import BuildCard from "./BuildCard";

type Props = {
  snapshot: Snapshot | null;
  build: AiState | null;
  settings: Settings | null;
  appInfo: AppInfo;
  lastQuestion: string | null;
  onOpenSettings: () => void;
};

type RosterEntry = {
  key: string;
  label: string;
  self: boolean;
};

const STYLES = ["AP", "AD", "Bruiser", "Tank", "Support"] as const;
const DEFAULT_FOLLOW_UP = "What should I buy next?";

const STATUS_TEXT: Record<Snapshot["connection"], string> = {
  waitingForClient: "Waiting for League client",
  connecting: "Connecting to client…",
  connected: "Connected",
  disconnected: "Client disconnected",
};

function formatTime(seconds: number) {
  const total = Math.max(0, Math.floor(seconds));
  const minutes = Math.floor(total / 60);
  const rest = total % 60;
  return `${minutes}:${String(rest).padStart(2, "0")}`;
}

function displayText(text: string) {
  return text
    .replace(/\[([^\]]+)\]\((https?:\/\/[^)]+)\)/g, "$1 ($2)")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/^#{1,6}\s*/gm, "")
    .replace(/`([^`]+)`/g, "$1");
}

function providerLabel(provider: string) {
  switch (provider) {
    case "codex":
      return "Codex";
    case "claude-code":
      return "Claude Code";
    default:
      return "OpenRouter";
  }
}

function roleText(position: string, gameMode = "") {
  if (position && position !== "FILL") {
    return position;
  }
  if (gameMode.toUpperCase().includes("ARAM")) {
    return "ARAM";
  }
  return "";
}

function liveRoster(
  players: LivePlayer[],
  myChampion: string,
  gameMode: string,
): RosterEntry[] {
  return players
    .filter((player) => player.championName)
    .map((player) => ({
      key: `${player.summonerName}-${player.championName}`,
      label: [
        player.championName,
        roleText(player.position, gameMode),
        player.level ? `Lv ${player.level}` : "",
        player.isDead ? "dead" : "",
      ]
        .filter(Boolean)
        .join(" · "),
      self: player.championName === myChampion,
    }));
}

function draftRoster(
  members: TeamMember[],
  myCellId: number,
): RosterEntry[] {
  return members
    .filter((member) => member.championId)
    .map((member) => ({
      key: String(member.cellId),
      label: [member.champion ?? `#${member.championId}`, roleText(member.position)]
        .filter(Boolean)
        .join(" · "),
      self: member.cellId === myCellId,
    }));
}

function rosterFor(
  inGame: InGameState | null,
  champSelect: ChampSelectState | null,
) {
  if (inGame) {
    return {
      allies: liveRoster(inGame.allies, inGame.myChampion, inGame.gameMode),
      enemies: liveRoster(inGame.enemies, inGame.myChampion, inGame.gameMode),
    };
  }
  if (champSelect) {
    return {
      allies: draftRoster(champSelect.allies, champSelect.myCellId),
      enemies: draftRoster(champSelect.enemies, champSelect.myCellId),
    };
  }
  return { allies: [], enemies: [] };
}

function SourceList({
  sources,
  webSearches,
}: {
  sources: AiSource[];
  webSearches: number;
}) {
  if (sources.length === 0 && webSearches === 0) {
    return null;
  }
  return (
    <div className="ai-sources">
      <div className="ai-sources-head">
        <span className="ai-web-badge">Web</span>
        <span className="ai-sources-meta">
          {sources.length} source
          {sources.length === 1 ? "" : "s"}
          {webSearches > 0
            ? ` · ${webSearches} search${webSearches === 1 ? "" : "es"}`
            : ""}
        </span>
      </div>
      {sources.map((source) => (
        <span key={source.url} className="ai-source">
          {source.title} — {source.url}
        </span>
      ))}
    </div>
  );
}

function ObjectivesStrip({ objectives }: { objectives: Objectives }) {
  const rows: Array<[string, number, number]> = [
    ["Towers", objectives.myTeam.towers, objectives.enemyTeam.towers],
    ["Dragons", objectives.myTeam.dragons, objectives.enemyTeam.dragons],
    ["Barons", objectives.myTeam.barons, objectives.enemyTeam.barons],
    ["Inhibs", objectives.myTeam.inhibs, objectives.enemyTeam.inhibs],
    ["Aces", objectives.myTeam.aces, objectives.enemyTeam.aces],
  ];
  return (
    <section className="objectives">
      <div className="section-label">Objectives</div>
      <div className="objective-row">
        {rows.map(([label, mine, theirs]) => (
          <span key={label} className="objective-chip">
            {label} <strong>{mine}</strong>–{theirs}
          </span>
        ))}
      </div>
      {objectives.dragonTypes.length > 0 ? (
        <div className="objective-dragons">
          Dragons: {objectives.dragonTypes.join(" · ")}
        </div>
      ) : null}
    </section>
  );
}

export default function Panel({
  snapshot,
  build,
  settings,
  appInfo,
  lastQuestion,
  onOpenSettings,
}: Props) {
  const [note, setNote] = useState("");
  const [localError, setLocalError] = useState<string | null>(null);
  const connection = snapshot?.connection ?? "waitingForClient";
  const phase = snapshot?.phase ?? "";
  const champSelect: ChampSelectState | null = snapshot?.champSelect ?? null;
  const inGame: InGameState | null = snapshot?.inGame ?? null;
  const baseline = snapshot?.baseline ?? null;
  const baselineStatus = snapshot?.baselineStatus ?? "idle";
  const baselineError = snapshot?.baselineError ?? null;

  const championName =
    inGame?.myChampion ||
    champSelect?.myChampion ||
    (champSelect?.myChampionId
      ? `Champion #${champSelect.myChampionId}`
      : null);
  const loadingGame = phase === "InProgress" && !inGame && !!champSelect;
  const baselinePending = Boolean(champSelect?.isLockedIn || inGame);

  const gameRole = inGame ? roleText(inGame.myRole, inGame.gameMode) : "";
  const draftRole = roleText(champSelect?.myRole ?? "");

  const subtitle = inGame
    ? [
        gameRole,
        `Lv ${inGame.myLevel}`,
        `${Math.round(inGame.myGold).toLocaleString()} gold`,
        `${inGame.myKills}/${inGame.myDeaths}/${inGame.myAssists} KDA`,
        `${inGame.myCs} CS`,
      ]
        .filter(Boolean)
        .join(" · ")
    : loadingGame
      ? "Loading into game…"
      : champSelect
        ? `${champSelect.isLockedIn ? "Locked in" : "Picking"}${
            draftRole ? ` · ${draftRole}` : ""
          }`
        : "Waiting for champ select";

  const statusText = inGame
    ? `Live · ${formatTime(inGame.gameTime)}`
    : connection === "connected"
      ? `Connected${phase ? ` · ${phase}` : ""}`
      : STATUS_TEXT[connection];

  const roster = rosterFor(inGame, champSelect);
  const hasRoster = roster.allies.length > 0 || roster.enemies.length > 0;
  const streaming = build?.status === "streaming";
  const hasInitial = Boolean(build?.text);
  // An unfinished first build streams into `streamingText` and stays there if it stops.
  const initialText =
    build?.text || (build?.pendingQuestion ? "" : (build?.streamingText ?? ""));
  const canAsk = Boolean(championName) && !streaming;
  const showAiHint =
    !localError && (!build || (build.status === "idle" && !build.text));

  const run = (action: Promise<unknown>) => {
    setLocalError(null);
    action.catch((error) => setLocalError(String(error)));
  };

  const askStyle = (style: string) => {
    if (!canAsk) {
      return;
    }
    setNote("");
    run(requestBuild(style, ""));
  };

  const submit = () => {
    if (!canAsk) {
      return;
    }
    const question = note.trim();
    if (hasInitial) {
      run(askFollowUp(question || DEFAULT_FOLLOW_UP));
    } else {
      run(requestBuild("Custom", question));
    }
    setNote("");
  };

  const retry = () => {
    if (!canAsk) {
      return;
    }
    if (hasInitial) {
      run(askFollowUp(lastQuestion || note.trim() || DEFAULT_FOLLOW_UP));
    } else {
      run(requestBuild(build?.style || "Custom", build?.note ?? ""));
    }
  };

  const newBuild = () => {
    setNote("");
    setLocalError(null);
    run(resetConversation());
  };

  return (
    <div className="panel">
      <header className="titlebar" data-tauri-drag-region>
        <div className="brand" data-tauri-drag-region>
          <span className="brand-mark" aria-hidden />
          <span className="brand-name" data-tauri-drag-region>
            OnlyLeague
          </span>
        </div>
        <div className="titlebar-actions">
          <button
            className="icon-btn"
            onClick={onOpenSettings}
            title="Settings"
            aria-label="Settings"
          >
            ⚙
          </button>
          <button
            className="icon-btn"
            onClick={() => hidePanel()}
            title="Hide panel"
            aria-label="Hide panel"
          >
            ✕
          </button>
        </div>
      </header>

      <div className="status-row">
        <span className={`status-dot ${inGame ? "live" : connection}`} />
        <span className="status-text">{statusText}</span>
        {inGame ? (
          <span className="phase-pill live">LIVE</span>
        ) : connection === "connected" && phase ? (
          <span className="phase-pill">{phase}</span>
        ) : null}
      </div>

      <div className="panel-scroll">
        <section className="champ-card">
          <div
            className={`champ-avatar ${championName ? "active" : ""}`}
            aria-hidden
          >
            {championName ? championName.slice(0, 1) : "?"}
          </div>
          <div className="champ-meta">
            <div className="champ-name">{championName ?? "No champion yet"}</div>
            <div className="champ-role">{subtitle}</div>
          </div>
        </section>

        {inGame ? <ObjectivesStrip objectives={inGame.objectives} /> : null}

        {hasRoster ? (
          <section className="roster">
            <div className="section-label">Your team</div>
            <div className="roster-row">
              {roster.allies.map((entry) => (
                <span
                  key={entry.key}
                  className={`roster-chip ${entry.self ? "self" : ""}`}
                >
                  {entry.label}
                  {entry.self ? <span className="you-badge">You</span> : null}
                </span>
              ))}
            </div>
            <div className="section-label">Enemies</div>
            <div className="roster-row enemy">
              {roster.enemies.map((entry) => (
                <span key={entry.key} className="roster-chip">
                  {entry.label}
                </span>
              ))}
            </div>
          </section>
        ) : null}

        <section className="baseline">
          <div className="baseline-head">
            <span className="section-label">Meta baseline</span>
            <div className="baseline-actions">
              {baselinePending ? (
                <button
                  className="icon-btn"
                  onClick={() => refreshBaseline()}
                  title="Refresh build"
                  aria-label="Refresh build"
                >
                  ↻
                </button>
              ) : null}
              {snapshot?.patch ? (
                <span className="baseline-patch">{snapshot.patch}</span>
              ) : null}
            </div>
          </div>

          {baselineStatus === "ready" && baseline ? (
            <BuildCard baseline={baseline} />
          ) : baselineStatus === "loading" ? (
            <>
              <div className="placeholder-lines" aria-hidden>
                <span />
                <span />
                <span />
              </div>
              <p className="hint">Fetching meta build…</p>
            </>
          ) : baselineStatus === "error" ? (
            <p className="hint error">
              {baselineError ?? "Baseline unavailable."}
            </p>
          ) : (
            <>
              <div className="placeholder-lines" aria-hidden>
                <span />
                <span />
                <span />
              </div>
              <p className="hint">
                {baselinePending ? "Preparing build…" : "Appears at lock-in."}
              </p>
            </>
          )}
        </section>

        <section className="styles">
          <div className="styles-head">
            <div className="section-label">Ask for a build</div>
            {hasInitial ? (
              <button className="btn ghost small" onClick={newBuild} disabled={streaming}>
                New build
              </button>
            ) : null}
          </div>
          <div className="style-grid">
            {STYLES.map((style) => (
              <button
                key={style}
                className="style-btn"
                disabled={!canAsk}
                onClick={() => askStyle(style)}
                title={`Ask for a ${style.toLowerCase()} build`}
              >
                {style}
              </button>
            ))}
          </div>
          <div className="note-row">
            <input
              className="note-input"
              value={note}
              onChange={(event) => setNote(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  submit();
                }
              }}
              disabled={!championName || streaming}
              placeholder={
                hasInitial
                  ? "Ask a follow-up…"
                  : "Optional: add a specific question…"
              }
            />
            <button
              className="btn primary small"
              onClick={submit}
              disabled={!canAsk}
            >
              {hasInitial ? "Send" : "Ask"}
            </button>
          </div>
          {hasInitial ? (
            <p className="composer-hint">
              Follow-ups always send the current game state. Style buttons start a new
              thread.
            </p>
          ) : null}
        </section>

        <section className="ai">
          <div className="styles-head">
            <div className="section-label">AI build</div>
            <div className="ai-head-actions">
              {build?.provider ? (
                <span className="provider-badge">{providerLabel(build.provider)}</span>
              ) : null}
              {streaming ? (
                <button
                  className="btn ghost small"
                  onClick={() => run(cancelAi())}
                >
                  Stop
                </button>
              ) : null}
            </div>
          </div>

          {streaming && !build?.pendingQuestion ? (
            <div className="ai-status">
              {initialText ? "Writing…" : "Thinking…"}
            </div>
          ) : null}
          {initialText ? (
            <pre className="ai-text">{displayText(initialText)}</pre>
          ) : null}
          {build ? (
            <SourceList
              sources={build.sources}
              webSearches={build.webSearches}
            />
          ) : null}
          {build?.status === "done" &&
          build.text &&
          build.sources.length === 0 &&
          build.webSearches === 0 ? (
            <p className="composer-hint">No web sources · meta baseline only.</p>
          ) : null}

          {build?.turns.map((turn, index) => (
            <div className="turn" key={`${turn.at}-${index}`}>
              <div className="turn-question">{turn.question}</div>
              <pre className="ai-text turn-answer">{displayText(turn.answer)}</pre>
              <SourceList
                sources={turn.sources}
                webSearches={turn.webSearches}
              />
            </div>
          ))}

          {build?.pendingQuestion ? (
            <div className="turn pending">
              <div className="turn-question">{build.pendingQuestion}</div>
              <div className="ai-status">
                {build.streamingText ? "Writing…" : "Thinking…"}
              </div>
              {build.streamingText ? (
                <pre className="ai-text turn-answer">
                  {displayText(build.streamingText)}
                </pre>
              ) : null}
            </div>
          ) : null}

          {build?.status === "error" && build.error ? (
            <div className="ai-error">
              <p className="hint error">{build.error}</p>
              <button className="btn ghost small" onClick={retry} disabled={streaming}>
                Retry
              </button>
            </div>
          ) : null}
          {localError ? <p className="hint error">{localError}</p> : null}
          {showAiHint ? (
            <p className="hint">
              {championName
                ? "Pick a style, or press Ask to analyze both comps."
                : "Lock in a champion first."}
            </p>
          ) : null}
        </section>
      </div>

      <footer className="footer">
        <span>
          {appInfo.name} v{appInfo.version}
        </span>
        <span className="footer-meta">
          {appInfo.platform}
          {settings?.mockMode ? ` · mock ${settings.mockScenario}` : ""}
        </span>
      </footer>
    </div>
  );
}
