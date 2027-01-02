import { useLayoutEffect, useRef, type ReactNode } from "react";
import type { AiState } from "../lib/ipc";
import { AnswerBubble, AnswerCaption, QuestionBubble } from "./Bubble";

/** How far from the followed position still counts as following, in pixels. */
const NEAR = 24;

type Props = {
  conversation: AiState | null;
  /** The first question in the player's words. Without one, the first answer stands alone. */
  firstQuestion: string | null;
  /** What to do while nothing has been asked. */
  hint: string | null;
  canAsk: boolean;
  /** Why the last action could not even start. */
  localError: string | null;
  /** Send the failed follow-up again, or the first question if it is null. */
  onRetry: (failedQuestion: string | null) => void;
  /** Shown above the chat and scrolls with it. */
  children?: ReactNode;
  /** Shown between the first answer and the questions about it. */
  afterFirst?: ReactNode;
};

/** Keep the newest text in view, without pushing its question off the top. */
function useFollow(questionCount: number) {
  const chat = useRef<HTMLDivElement>(null);
  const lastQuestion = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  const seen = useRef(questionCount);

  const target = () => {
    if (!chat.current) {
      return 0;
    }
    const end = chat.current.scrollHeight - chat.current.clientHeight;
    const question = lastQuestion.current;
    if (!question) {
      // Nothing was asked, so stay where the player is.
      return chat.current.scrollTop;
    }
    return Math.max(0, Math.min(end, question.offsetTop - 8));
  };

  useLayoutEffect(() => {
    if (questionCount !== seen.current) {
      seen.current = questionCount;
      following.current = true;
    }
    if (chat.current && following.current) {
      chat.current.scrollTop = target();
    }
  });

  const onScroll = () => {
    if (chat.current) {
      following.current = Math.abs(chat.current.scrollTop - target()) < NEAR;
    }
  };
  return { chat, lastQuestion, onScroll };
}

export default function Conversation({
  conversation,
  firstQuestion,
  hint,
  canAsk,
  localError,
  onRetry,
  children,
  afterFirst,
}: Props) {
  const asked = conversation !== null && conversation.status !== "idle";
  const streaming = conversation?.status === "streaming";
  const turns = conversation?.turns ?? [];
  // A follow-up that is being answered, or that was stopped or failed.
  const openQuestion = conversation?.pendingQuestion ?? conversation?.failedQuestion ?? null;
  const partial = conversation?.streamingText ?? "";
  const { chat, lastQuestion, onScroll } = useFollow(
    asked ? 1 + turns.length + (openQuestion ? 1 : 0) : 0,
  );

  // An unfinished answer: the dots, the text so far, or nothing if it failed right away.
  const unfinished = streaming || partial ? <AnswerBubble text={partial} /> : null;

  return (
    <div className="chat" ref={chat} onScroll={onScroll}>
      {children}
      {asked ? (
        <>
          {firstQuestion ? (
            <QuestionBubble
              text={firstQuestion}
              ref={turns.length === 0 && !openQuestion ? lastQuestion : undefined}
            />
          ) : null}
          {conversation.text ? (
            <>
              <AnswerBubble text={conversation.text} />
              <AnswerCaption
                provider={conversation.provider}
                sources={conversation.sources}
                webSearches={conversation.webSearches}
              />
            </>
          ) : (
            unfinished
          )}
          {afterFirst}

          {turns.map((turn, index) => (
            <div key={`${turn.at}-${index}`} className="turn">
              <QuestionBubble
                text={turn.question}
                ref={index === turns.length - 1 && !openQuestion ? lastQuestion : undefined}
              />
              <AnswerBubble text={turn.answer} />
              <AnswerCaption
                provider={turn.provider}
                sources={turn.sources}
                webSearches={turn.webSearches}
              />
            </div>
          ))}

          {openQuestion ? (
            <>
              <QuestionBubble text={openQuestion} ref={lastQuestion} />
              {unfinished}
            </>
          ) : null}

          {conversation.status === "error" ? (
            <div className="failed">
              <span>{conversation.error}</span>
              <button onClick={() => onRetry(conversation.failedQuestion)} disabled={!canAsk}>
                Retry
              </button>
            </div>
          ) : null}
        </>
      ) : hint && !localError ? (
        <p className="chat-hint">{hint}</p>
      ) : (
        afterFirst
      )}
      {localError ? <p className="chat-hint error">{localError}</p> : null}
    </div>
  );
}
