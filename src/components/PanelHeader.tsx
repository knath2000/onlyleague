import { hidePanel, type Snapshot } from "../lib/ipc";
import { formatTime } from "../lib/text";

const STATUS_TEXT: Record<Snapshot["connection"], string> = {
  waitingForClient: "Waiting for League client",
  connecting: "Connecting to client…",
  connected: "Connected",
  disconnected: "Client disconnected",
};

export type Tab = "build" | "review";

const TABS: { tab: Tab; label: string }[] = [
  { tab: "build", label: "Build" },
  { tab: "review", label: "Review" },
];

type Props = {
  snapshot: Snapshot | null;
  /** The game is sample data. */
  mock: boolean;
  tab: Tab;
  onOpenSettings: () => void;
  onSelectTab: (tab: Tab) => void;
};

export default function PanelHeader({
  snapshot,
  mock,
  tab,
  onOpenSettings,
  onSelectTab,
}: Props) {
  const connection = snapshot?.connection ?? "waitingForClient";
  const phase = snapshot?.phase ?? "";
  const inGame = snapshot?.inGame ?? null;
  const statusText = inGame
    ? `Live · ${formatTime(inGame.gameTime)}`
    : connection === "connected"
      ? `Connected${phase ? ` · ${phase}` : ""}`
      : STATUS_TEXT[connection];

  return (
    <>
      <header className="titlebar" data-tauri-drag-region>
        <div className="brand" data-tauri-drag-region>
          <span className="brand-mark" aria-hidden />
          <span className="brand-name" data-tauri-drag-region>
            OnlyLeague
          </span>
        </div>
        <nav className="tabs" aria-label="View">
          {TABS.map((entry) => (
            <button
              key={entry.tab}
              aria-current={entry.tab === tab ? "page" : undefined}
              onClick={() => onSelectTab(entry.tab)}
            >
              {entry.label}
            </button>
          ))}
        </nav>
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
        {mock ? <span className="phase-pill mock">MOCK</span> : null}
        {inGame ? (
          <span className="phase-pill live">LIVE</span>
        ) : connection === "connected" && phase ? (
          <span className="phase-pill">{phase}</span>
        ) : null}
      </div>
    </>
  );
}
