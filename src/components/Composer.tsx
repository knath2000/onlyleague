import { useState } from "react";
import { askFollowUp, cancelAi, requestBuild, resetConversation } from "../lib/ipc";

const STYLES = ["AP", "AD", "Bruiser", "Tank", "Support"] as const;

type Props = {
  hasChampion: boolean;
  canAsk: boolean;
  streaming: boolean;
  /** There is a build to ask follow-up questions about. */
  hasInitial: boolean;
  run: (action: Promise<unknown>) => void;
};

export default function Composer({
  hasChampion,
  canAsk,
  streaming,
  hasInitial,
  run,
}: Props) {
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
    <footer className="composer">
      <div className="chips">
        {STYLES.map((style) => (
          <button
            key={style}
            className="chip"
            disabled={!canAsk}
            onClick={() => askStyle(style)}
            title={`Start a new chat with a build for ${style}`}
          >
            {style}
          </button>
        ))}
        {hasInitial ? (
          <button className="chip new" onClick={newBuild} disabled={streaming}>
            New build
          </button>
        ) : null}
      </div>
      <div className="composer-row">
        <input
          value={note}
          onChange={(event) => setNote(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.nativeEvent.isComposing) {
              submit();
            }
          }}
          disabled={!hasChampion}
          aria-label="Question"
          placeholder={hasInitial ? "Ask a follow-up…" : "Best build, or ask something…"}
        />
        {streaming ? (
          <button
            className="send stop"
            onClick={() => run(cancelAi())}
            aria-label="Stop"
            title="Stop"
          >
            <span aria-hidden />
          </button>
        ) : (
          <button
            className="send"
            onClick={submit}
            disabled={!canAsk}
            aria-label="Send"
            title="Send"
          >
            <svg viewBox="0 0 16 16" aria-hidden>
              <path d="M8 13V3.5M3.8 7.4 8 3.2l4.2 4.2" />
            </svg>
          </button>
        )}
      </div>
    </footer>
  );
}
