import { useState } from "react";
import type { AiState, AppInfo, Settings, Snapshot } from "../lib/ipc";
import { roleText } from "../lib/text";
import Baseline from "./Baseline";
import Composer from "./Composer";
import Conversation from "./Conversation";
import ObjectivesStrip from "./ObjectivesStrip";
import PanelHeader from "./PanelHeader";
import Roster from "./Roster";

type Props = {
  snapshot: Snapshot | null;
  conversation: AiState | null;
  settings: Settings | null;
  appInfo: AppInfo;
  onOpenSettings: () => void;
};

export default function Panel({
  snapshot,
  conversation,
  settings,
  appInfo,
  onOpenSettings,
}: Props) {
  const [localError, setLocalError] = useState<string | null>(null);
  const champSelect = snapshot?.champSelect ?? null;
  const inGame = snapshot?.inGame ?? null;

  const championName =
    inGame?.myChampion ||
    champSelect?.myChampion ||
    (champSelect?.myChampionId
      ? `Champion #${champSelect.myChampionId}`
      : null);
  const loadingGame = snapshot?.phase === "InProgress" && !inGame && !!champSelect;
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

  const streaming = conversation?.status === "streaming";
  const canAsk = Boolean(championName) && !streaming;

  const run = (action: Promise<unknown>) => {
    setLocalError(null);
    action.catch((error) => setLocalError(String(error)));
  };

  return (
    <div className="panel">
      <PanelHeader snapshot={snapshot} onOpenSettings={onOpenSettings} />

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
        <Roster inGame={inGame} champSelect={champSelect} />
        <Baseline snapshot={snapshot} />
        <Composer
          canAsk={canAsk}
          streaming={streaming}
          hasInitial={Boolean(conversation?.text)}
          run={run}
        />
        <Conversation
          conversation={conversation}
          hasChampion={Boolean(championName)}
          canAsk={canAsk}
          localError={localError}
          run={run}
        />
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
