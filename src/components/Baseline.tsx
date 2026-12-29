import { refreshBaseline, type Snapshot } from "../lib/ipc";
import BuildCard from "./BuildCard";

type Props = {
  snapshot: Snapshot | null;
};

export default function Baseline({ snapshot }: Props) {
  const baseline = snapshot?.baseline ?? null;
  const status = snapshot?.baselineStatus ?? "idle";
  const error = snapshot?.baselineError ?? null;
  const pending = Boolean(snapshot?.champSelect?.isLockedIn || snapshot?.inGame);

  return (
    <section className="baseline">
      <div className="baseline-head">
        <span className="section-label">Meta baseline</span>
        <div className="baseline-actions">
          {pending ? (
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

      {status === "ready" && baseline ? (
        <BuildCard baseline={baseline} />
      ) : status === "loading" ? (
        <>
          <div className="placeholder-lines" aria-hidden>
            <span />
            <span />
            <span />
          </div>
          <p className="hint">Fetching meta build…</p>
        </>
      ) : status === "error" ? (
        <p className="hint error">
          {error ?? "Baseline unavailable."}
        </p>
      ) : (
        <>
          <div className="placeholder-lines" aria-hidden>
            <span />
            <span />
            <span />
          </div>
          <p className="hint">
            {pending ? "Preparing build…" : "Appears at lock-in."}
          </p>
        </>
      )}
    </section>
  );
}
