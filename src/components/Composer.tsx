import { useState } from "react";
import { askFollowUp, cancelAi, requestBuild, resetConversation } from "../lib/ipc";
import QuestionBox from "./QuestionBox";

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
      <QuestionBox
        value={note}
        onChange={setNote}
        onSubmit={submit}
        onStop={() => run(cancelAi("build"))}
        disabled={!hasChampion}
        canSend={canAsk}
        streaming={streaming}
        placeholder={hasInitial ? "Ask a follow-up…" : "Best build, or ask something…"}
      />
    </footer>
  );
}
