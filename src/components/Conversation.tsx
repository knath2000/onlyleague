import { useLayoutEffect, useRef } from "react";
import { askFollowUp, requestBuild, type AiState } from "../lib/ipc";
import { firstQuestion } from "../lib/text";
import { AnswerBubble, AnswerCaption, QuestionBubble } from "./Bubble";

/** How far from the followed position still counts as following, in pixels. */
const NEAR = 24;

type Props = {
  conversation: AiState | null;
  hasChampion: boolean;
  canAsk: boolean;
  /** Why the last action could not even start. */
  localError: string | null;
  run: (action: Promise<unknown>) => void;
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
    return Math.max(0, question ? Math.min(end, question.offsetTop - 8) : end);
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
  hasChampion,
  canAsk,
  localError,
  run,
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

  // An unfinished answer: the dots, the text so far, or nothing if it failed right away.
  const unfinished = streaming || partial ? <AnswerBubble text={partial} /> : null;

  return (
    <div className="chat" ref={chat} onScroll={onScroll}>
      {asked ? (
        <>
          <QuestionBubble
            text={firstQuestion(conversation.style, conversation.note)}
            ref={turns.length === 0 && !openQuestion ? lastQuestion : undefined}
          />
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
              <button onClick={retry} disabled={!canAsk}>
                Retry
              </button>
            </div>
          ) : null}
        </>
      ) : localError ? null : (
        <p className="chat-hint">
          {hasChampion
            ? "Pick a style, or just press send to compare both teams."
            : "Lock in a champion first."}
        </p>
      )}
      {localError ? <p className="chat-hint error">{localError}</p> : null}
    </div>
  );
}
