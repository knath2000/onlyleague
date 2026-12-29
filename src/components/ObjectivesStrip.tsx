import type { Objectives } from "../lib/ipc";

export default function ObjectivesStrip({ objectives }: { objectives: Objectives }) {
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
