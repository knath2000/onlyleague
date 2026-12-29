import type { Snapshot } from "../lib/ipc";
import { roleText } from "../lib/text";
import Baseline from "./Baseline";
import ObjectivesStrip from "./ObjectivesStrip";
import Roster from "./Roster";

type Props = {
  snapshot: Snapshot | null;
  championName: string | null;
  open: boolean;
  /** The chat needs room too, so open details only take part of the panel. */
  sharing: boolean;
  onToggle: () => void;
};

function describe(snapshot: Snapshot | null) {
  const champSelect = snapshot?.champSelect ?? null;
  const inGame = snapshot?.inGame ?? null;
  if (inGame) {
    return [
      roleText(inGame.myRole, inGame.gameMode),
      `Lv ${inGame.myLevel}`,
      `${Math.round(inGame.myGold).toLocaleString()} gold`,
      `${inGame.myKills}/${inGame.myDeaths}/${inGame.myAssists} KDA`,
      `${inGame.myCs} CS`,
    ]
      .filter(Boolean)
      .join(" · ");
  }
  if (!champSelect) {
    return "Waiting for champ select";
  }
  if (snapshot?.phase === "InProgress") {
    return "Loading into game…";
  }
  const role = roleText(champSelect.myRole);
  return `${champSelect.isLockedIn ? "Locked in" : "Picking"}${role ? ` · ${role}` : ""}`;
}

/** One line about the player's champion that opens the teams, objectives and baseline. */
export default function GameBar({
  snapshot,
  championName,
  open,
  sharing,
  onToggle,
}: Props) {
  const inGame = snapshot?.inGame ?? null;
  return (
    <section className={`game ${open ? "open" : ""} ${sharing ? "sharing" : ""}`}>
      <button
        className="game-bar"
        onClick={onToggle}
        aria-expanded={open}
        title={open ? "Hide game details" : "Show game details"}
      >
        <span className={`champ-avatar ${championName ? "active" : ""}`} aria-hidden>
          {championName ? championName.slice(0, 1) : "?"}
        </span>
        <span className="champ-meta">
          <span className="champ-name">{championName ?? "No champion yet"}</span>
          <span className="champ-role">{describe(snapshot)}</span>
        </span>
        <span className="game-chevron" aria-hidden />
      </button>
      {open ? (
        <div className="game-details">
          {inGame ? <ObjectivesStrip objectives={inGame.objectives} /> : null}
          <Roster inGame={inGame} champSelect={snapshot?.champSelect ?? null} />
          <Baseline snapshot={snapshot} />
        </div>
      ) : null}
    </section>
  );
}
