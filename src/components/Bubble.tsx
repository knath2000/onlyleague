import { useState, type Ref } from "react";
import type { AiSource } from "../lib/ipc";
import AnswerText from "./AnswerText";

const PROVIDERS: Record<string, string> = {
  openrouter: "OpenRouter",
  codex: "Codex",
  "claude-code": "Claude",
};

export function QuestionBubble({ text, ref }: { text: string; ref?: Ref<HTMLDivElement> }) {
  return (
    <div className="message mine" ref={ref}>
      <div className="bubble">{text}</div>
    </div>
  );
}

/** Three dots until the first words arrive. */
export function AnswerBubble({ text }: { text: string }) {
  return (
    <div className="message theirs">
      <div className="bubble">
        {text ? (
          <AnswerText text={text} />
        ) : (
          <div className="dots" role="status" aria-label="Thinking…">
            <span />
            <span />
            <span />
          </div>
        )}
      </div>
    </div>
  );
}

type CaptionProps = {
  provider: string;
  sources: AiSource[];
  webSearches: number;
};

/** Who answered and what it is based on. */
export function AnswerCaption({ provider, sources, webSearches }: CaptionProps) {
  const [open, setOpen] = useState(false);
  const count = (amount: number, one: string, many: string) =>
    amount > 0 ? `${amount} ${amount === 1 ? one : many}` : "";
  const text = [
    PROVIDERS[provider] ?? provider,
    count(sources.length, "source", "sources"),
    count(webSearches, "search", "searches"),
  ]
    .filter(Boolean)
    .join(" · ");

  if (sources.length === 0) {
    return <div className="caption">{text}</div>;
  }
  return (
    <div className="caption">
      <button onClick={() => setOpen(!open)} aria-expanded={open}>
        {text}
      </button>
      {open
        ? sources.map((source) => (
            <div key={source.url} className="source">
              {source.title}
              <span>{source.url}</span>
            </div>
          ))
        : null}
    </div>
  );
}
