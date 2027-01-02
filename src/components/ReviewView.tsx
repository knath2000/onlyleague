import { useEffect, useRef, useState } from "react";
import { useConversation } from "../lib/conversation";
import {
  askAboutReview,
  cancelAi,
  onReviewChanged,
  openReview,
  requestReview,
  setFocus,
  type Focus,
  type Habit,
  type LastGame,
  type ReviewState,
  type Snapshot,
} from "../lib/ipc";
import { formatTime } from "../lib/text";
import Conversation from "./Conversation";
import PanelHeader, { type Tab } from "./PanelHeader";
import QuestionBox from "./QuestionBox";

type Props = {
  snapshot: Snapshot | null;
  mock: boolean;
  onOpenSettings: () => void;
  onSelectTab: (tab: Tab) => void;
};

export default function ReviewView({ snapshot, mock, onOpenSettings, onSelectTab }: Props) {
  const [review, setReview] = useState<ReviewState | null>(null);
  const conversation = useConversation("review");
  const [localError, setLocalError] = useState<string | null>(null);
  const [question, setQuestion] = useState("");
  // Opening the tab pays for one review. A game that ends while it is open waits for a click.
  const mayStart = useRef(true);

  const run = (action: Promise<unknown>) => {
    setLocalError(null);
    action.catch((error) => setLocalError(String(error)));
  };

  useEffect(() => {
    const subscription = onReviewChanged(setReview);
    // Listen first. Anything already received is newer than this.
    subscription
      .then(openReview)
      .then((loaded) => setReview((current) => current ?? loaded))
      .catch((error) => setLocalError(String(error)));
    return () => {
      subscription.then((unlisten) => unlisten());
    };
  }, []);

  const last = review?.last ?? null;
  const loading = review?.loading ?? true;
  const reviewed = last !== null && conversation?.matchId === last.id;
  const streaming = conversation?.status === "streaming";

  useEffect(() => {
    if (!mayStart.current || loading || !last || !conversation) {
      return;
    }
    mayStart.current = false;
    if (!reviewed && !streaming) {
      run(requestReview());
    }
  }, [loading, last, conversation, reviewed, streaming]);

  const canAsk = reviewed && !streaming;
  const canFollowUp = canAsk && Boolean(conversation?.text);
  const submit = () => {
    if (canFollowUp && question.trim()) {
      run(askAboutReview(question.trim()));
      setQuestion("");
    }
  };
  const chooseFocus = (kind: string | null) => run(setFocus(kind).then(setReview));

  return (
    <div className="panel">
      <PanelHeader
        snapshot={snapshot}
        mock={mock}
        tab="review"
        onOpenSettings={onOpenSettings}
        onSelectTab={onSelectTab}
      />
      <Conversation
        conversation={reviewed ? conversation : null}
        firstQuestion={null}
        hint={null}
        canAsk={canAsk}
        localError={localError}
        onRetry={(failed) => run(failed ? askAboutReview(failed) : requestReview())}
        afterFirst={
          <div className="review-more">
            {review?.focus ? (
              <FocusCard focus={review.focus} onStop={() => chooseFocus(null)} />
            ) : null}
            {review && last ? <HabitsCard review={review} onFocus={chooseFocus} /> : null}
          </div>
        }
      >
        {review ? <Notice review={review} onOpenSettings={onOpenSettings} /> : null}
        {last ? <LastGameCard game={last} /> : null}
        {last && !loading && conversation && !reviewed && !mayStart.current ? (
          <button
            className="btn ghost small review-start"
            onClick={() => run(requestReview())}
            disabled={streaming}
          >
            Review this game
          </button>
        ) : null}
      </Conversation>
      <footer className="composer">
        <QuestionBox
          value={question}
          onChange={setQuestion}
          onSubmit={submit}
          onStop={() => run(cancelAi("review"))}
          disabled={!reviewed}
          canSend={canFollowUp && Boolean(question.trim())}
          streaming={streaming}
          placeholder="Ask about this game…"
        />
      </footer>
    </div>
  );
}

/** What is missing, loading or wrong. */
function Notice({
  review,
  onOpenSettings,
}: {
  review: ReviewState;
  onOpenSettings: () => void;
}) {
  if (!review.hasKey) {
    return (
      <p className="chat-hint">
        To review your ranked games, add a Riot API key.{" "}
        <button className="link-btn" onClick={onOpenSettings}>
          Open Settings
        </button>
      </p>
    );
  }
  if (!review.hasAccount) {
    return (
      <p className="chat-hint">
        Open the League client and sign in once, so OnlyLeague knows whose games to load.
      </p>
    );
  }
  if (review.loading) {
    return (
      <p className="chat-hint" role="status">
        {review.loaded > 0
          ? `Loading your ranked games… ${review.loaded} new`
          : "Looking for new ranked games…"}
      </p>
    );
  }
  if (review.error) {
    return <p className="chat-hint error">{review.error}</p>;
  }
  return review.last ? null : <p className="chat-hint">No ranked games found yet.</p>;
}

function LastGameCard({ game }: { game: LastGame }) {
  return (
    <section className="review-card" aria-label="Last game">
      <h2>
        <span className={game.won ? "won" : undefined}>{game.won ? "Win" : "Loss"}</span>{" "}
        {game.champion}
        {game.opponent ? ` vs ${game.opponent}` : ""}
      </h2>
      <p className="review-facts">
        {[
          game.role,
          `${game.kills}/${game.deaths}/${game.assists}`,
          `${game.cs} cs`,
          formatTime(game.duration),
        ]
          .filter(Boolean)
          .join(" · ")}
      </p>
      {game.moments.length > 0 ? (
        <ul className="review-list">
          {game.moments.map((moment) => (
            <li key={moment.at}>
              <time className={moment.good ? "good" : undefined}>{formatTime(moment.at)}</time>
              <span>{moment.text}</span>
            </li>
          ))}
        </ul>
      ) : null}
      {game.comparisons.length > 0 ? (
        <details>
          <summary>
            You vs. your average <span>{game.role}</span>
          </summary>
          <table>
            <thead>
              <tr>
                <th />
                <th>This game</th>
                <th>Average</th>
              </tr>
            </thead>
            <tbody>
              {game.comparisons.map((row) => (
                <tr key={row.label}>
                  <th title={`Average of ${row.games} other games`}>{row.label}</th>
                  <td>{row.value}</td>
                  <td>{row.average}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </details>
      ) : null}
    </section>
  );
}

function HabitsCard({
  review,
  onFocus,
}: {
  review: ReviewState;
  onFocus: (kind: string) => void;
}) {
  const games = `${review.games} ranked ${review.games === 1 ? "game" : "games"}`;
  return (
    <section className="review-card" aria-label="Habits">
      <h2>{review.early ? "Early signs" : "Habits"}</h2>
      <p className="review-facts">
        {review.habits.length > 0
          ? `From your last ${games}`
          : `Nothing stands out in your last ${games}.`}
      </p>
      <ul className="review-list">
        {review.habits.map((habit: Habit) => (
          <li key={habit.kind}>
            <span className="review-count">
              {habit.count} of {habit.games}
            </span>
            <span>{habit.title}</span>
            {review.focus?.kind === habit.kind ? null : (
              <button
                className="link-btn"
                onClick={() => onFocus(habit.kind)}
                title={habit.goal}
                aria-label={`Focus on: ${habit.goal}`}
              >
                Focus
              </button>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

function FocusCard({ focus, onStop }: { focus: Focus; onStop: () => void }) {
  const checked = focus.results.filter((result) => result.met !== null);
  const met = checked.filter((result) => result.met).length;
  const latest = focus.results[focus.results.length - 1];
  const outcome =
    latest?.met === undefined
      ? "Checked after your next ranked game."
      : latest.met === null
        ? `The last game (${latest.champion}) could not be checked.`
        : `${latest.met ? "Met" : "Missed"} in your last game (${latest.champion}) · ${met} of ${checked.length} met`;
  return (
    <section className="review-card" aria-label="Focus">
      <h2>Focus</h2>
      <p className="review-goal">
        <span>{focus.goal}</span>
        <button className="link-btn" onClick={onStop}>
          Stop
        </button>
      </p>
      <p className="review-facts">{outcome}</p>
    </section>
  );
}
