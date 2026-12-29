import { useState } from "react";
import { askFollowUp, requestBuild, resetConversation } from "../lib/ipc";

const STYLES = ["AP", "AD", "Bruiser", "Tank", "Support"] as const;

type Props = {
  canAsk: boolean;
  streaming: boolean;
  /** There is a build to ask follow-up questions about. */
  hasInitial: boolean;
  run: (action: Promise<unknown>) => void;
};

export default function Composer({ canAsk, streaming, hasInitial, run }: Props) {
  const [note, setNote] = useState("");

  const askStyle = (style: string) => {
    setNote("");
    run(requestBuild(style, ""));
  };

  const submit = () => {
    if (!canAsk) {
      return;
    }
    const question = note.trim();
    run(hasInitial ? askFollowUp(question) : requestBuild("Custom", question));
    setNote("");
  };

  const newBuild = () => {
    setNote("");
    run(resetConversation());
  };

  return (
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
          disabled={!canAsk}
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
  );
}
