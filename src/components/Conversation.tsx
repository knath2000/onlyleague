import {
  askFollowUp,
  cancelAi,
  requestBuild,
  type AiSource,
  type AiState,
} from "../lib/ipc";
import { displayText } from "../lib/text";

function providerLabel(provider: string) {
  switch (provider) {
    case "codex":
      return "Codex";
    case "claude-code":
      return "Claude Code";
    default:
      return "OpenRouter";
  }
}

function SourceList({
  sources,
  webSearches,
}: {
  sources: AiSource[];
  webSearches: number;
}) {
  if (sources.length === 0 && webSearches === 0) {
    return null;
  }
  return (
    <div className="ai-sources">
      <div className="ai-sources-head">
        <span className="ai-web-badge">Web</span>
        <span className="ai-sources-meta">
          {sources.length} source
          {sources.length === 1 ? "" : "s"}
          {webSearches > 0
            ? ` · ${webSearches} search${webSearches === 1 ? "" : "es"}`
            : ""}
        </span>
      </div>
      {sources.map((source) => (
        <span key={source.url} className="ai-source">
          {source.title} — {source.url}
        </span>
      ))}
    </div>
  );
}

type Props = {
  conversation: AiState | null;
  hasChampion: boolean;
  canAsk: boolean;
  /** Why the last action could not even start. */
  localError: string | null;
  run: (action: Promise<unknown>) => void;
};

export default function Conversation({
  conversation,
  hasChampion,
  canAsk,
  localError,
  run,
}: Props) {
  const streaming = conversation?.status === "streaming";
  // An unfinished first build streams into `streamingText` and stays there if it stops.
  const initialText =
    conversation?.text ||
    (conversation?.pendingQuestion ? "" : (conversation?.streamingText ?? ""));
  const showHint = !localError && (!conversation || conversation.status === "idle");

  const retry = () => {
    if (!conversation) {
      return;
    }
    const { failedQuestion, style, note } = conversation;
    run(
      failedQuestion
        ? askFollowUp(failedQuestion)
        : requestBuild(style || "Custom", note),
    );
  };

  return (
    <section className="ai">
      <div className="styles-head">
        <div className="section-label">AI build</div>
        <div className="ai-head-actions">
          {conversation?.provider ? (
            <span className="provider-badge">{providerLabel(conversation.provider)}</span>
          ) : null}
          {streaming ? (
            <button
              className="btn ghost small"
              onClick={() => run(cancelAi())}
            >
              Stop
            </button>
          ) : null}
        </div>
      </div>

      {streaming && !conversation?.pendingQuestion ? (
        <div className="ai-status">
          {initialText ? "Writing…" : "Thinking…"}
        </div>
      ) : null}
      {initialText ? (
        <pre className="ai-text">{displayText(initialText)}</pre>
      ) : null}
      {conversation ? (
        <SourceList
          sources={conversation.sources}
          webSearches={conversation.webSearches}
        />
      ) : null}
      {conversation?.status === "done" &&
      conversation.text &&
      conversation.sources.length === 0 &&
      conversation.webSearches === 0 ? (
        <p className="composer-hint">No web sources · meta baseline only.</p>
      ) : null}

      {conversation?.turns.map((turn, index) => (
        <div className="turn" key={`${turn.at}-${index}`}>
          <div className="turn-question">{turn.question}</div>
          <pre className="ai-text turn-answer">{displayText(turn.answer)}</pre>
          <SourceList
            sources={turn.sources}
            webSearches={turn.webSearches}
          />
        </div>
      ))}

      {conversation?.pendingQuestion ? (
        <div className="turn pending">
          <div className="turn-question">{conversation.pendingQuestion}</div>
          <div className="ai-status">
            {conversation.streamingText ? "Writing…" : "Thinking…"}
          </div>
          {conversation.streamingText ? (
            <pre className="ai-text turn-answer">
              {displayText(conversation.streamingText)}
            </pre>
          ) : null}
        </div>
      ) : null}

      {conversation?.status === "error" && conversation.error ? (
        <div className="ai-error">
          <p className="hint error">{conversation.error}</p>
          <button className="btn ghost small" onClick={retry} disabled={!canAsk}>
            Retry
          </button>
        </div>
      ) : null}
      {localError ? <p className="hint error">{localError}</p> : null}
      {showHint ? (
        <p className="hint">
          {hasChampion
            ? "Pick a style, or press Ask to analyze both comps."
            : "Lock in a champion first."}
        </p>
      ) : null}
    </section>
  );
}
