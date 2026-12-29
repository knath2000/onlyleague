import type {
  ChampSelectState,
  InGameState,
  LivePlayer,
  TeamMember,
} from "../lib/ipc";
import { roleText } from "../lib/text";

type RosterEntry = {
  key: string;
  label: string;
  self: boolean;
};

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

type Props = {
  inGame: InGameState | null;
  champSelect: ChampSelectState | null;
};

export default function Roster({ inGame, champSelect }: Props) {
  const roster = rosterFor(inGame, champSelect);
  if (roster.allies.length === 0 && roster.enemies.length === 0) {
    return null;
  }
  return (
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
  );
}
