import { hidePanel, type Snapshot } from "../lib/ipc";
import { formatTime } from "../lib/text";

const STATUS_TEXT: Record<Snapshot["connection"], string> = {
  waitingForClient: "Waiting for League client",
  connecting: "Connecting to client…",
  connected: "Connected",
  disconnected: "Client disconnected",
};

type Props = {
  snapshot: Snapshot | null;
  /** The game is sample data. */
  mock: boolean;
  onOpenSettings: () => void;
};

export default function PanelHeader({ snapshot, mock, onOpenSettings }: Props) {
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
