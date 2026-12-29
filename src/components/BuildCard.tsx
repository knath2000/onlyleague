import type { MetaBaseline } from "../lib/ipc";

type RowProps = {
  label: string;
  items: string[];
  core?: boolean;
};

function BuildRow({ label, items, core }: RowProps) {
  if (items.length === 0) {
    return null;
  }
  return (
    <div className="build-block">
      <span className="build-label">{label}</span>
      <div className="chip-row">
        {items.map((item, index) => (
          <span
            key={`${item}-${index}`}
            className={`item-chip ${core ? "core" : ""}`}
          >
            {item}
          </span>
        ))}
      </div>
    </div>
  );
}

function percent(value: number) {
  return `${Math.round(value * 100)}%`;
}

export default function BuildCard({ baseline }: { baseline: MetaBaseline }) {
  return (
    <div className="build-card">
      <div className="build-stats">
        <span className="build-stat">
          <strong>{percent(baseline.stats.winRate)}</strong> WR
        </span>
        {baseline.stats.pickRate > 0 ? (
          <span className="build-stat">
            <strong>{percent(baseline.stats.pickRate)}</strong> pick
          </span>
        ) : null}
        {baseline.stats.tier > 0 ? (
          <span className="build-stat">
            <strong>T{baseline.stats.tier}</strong> tier
          </span>
        ) : null}
        <span className="build-stat muted">
          {baseline.stats.play.toLocaleString()} games
        </span>
      </div>

      <BuildRow label="Start" items={baseline.startingItems} />
      <BuildRow
        label={baseline.bootsSource ? `Boots · ${baseline.bootsSource}` : "Boots"}
        items={baseline.boots}
      />
      <BuildRow label="Core" items={baseline.coreItems} core />
      <BuildRow
        label="4th"
        items={baseline.fourthItems.map((item) => item.item)}
      />
      <BuildRow
        label="5th"
        items={baseline.fifthItems.map((item) => item.item)}
      />

      <div className="build-block">
        <span className="build-label">Skills</span>
        <span className="skill-order">
          {baseline.skillOrder.slice(0, 9).join(" → ")}
        </span>
        <span className="build-hint">
          Max {baseline.skillPriority.join(" → ")}
        </span>
      </div>

      <div className="build-block">
        <span className="build-label">Runes</span>
        <div className="rune-line">
          <strong>{baseline.runes.primaryPage}</strong>{" "}
          {baseline.runes.primaryRunes.join(" · ")}
        </div>
        <div className="rune-line">
          <strong>{baseline.runes.secondaryPage}</strong>{" "}
          {baseline.runes.secondaryRunes.join(" · ")}
        </div>
        <div className="rune-line shards">
          {baseline.runes.shards.join(" · ")}
        </div>
      </div>

      <div className="build-source">
        {baseline.position}
        {baseline.positionSource === "inferred" ? " (inferred)" : ""}
        {" · "}
        {baseline.source} · patch {baseline.patch}
        {baseline.sourceUrl
          ? ` · ${baseline.sourceUrl.replace(/^https?:\/\//, "")}`
          : ""}
      </div>
    </div>
  );
}
