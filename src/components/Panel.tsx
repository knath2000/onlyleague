import { useEffect, useState } from "react";
import { askFollowUp, requestBuild, type AiState, type Snapshot } from "../lib/ipc";
import { firstQuestion } from "../lib/text";
import Composer from "./Composer";
import Conversation from "./Conversation";
import GameBar from "./GameBar";
import PanelHeader, { type Tab } from "./PanelHeader";

type Props = {
  snapshot: Snapshot | null;
  conversation: AiState | null;
  mock: boolean;
  onOpenSettings: () => void;
  onSelectTab: (tab: Tab) => void;
};

export default function Panel({
  snapshot,
  conversation,
  mock,
  onOpenSettings,
  onSelectTab,
}: Props) {
  const asked = conversation !== null && conversation.status !== "idle";
  const streaming = conversation?.status === "streaming";
  const [localError, setLocalError] = useState<string | null>(null);
  const [detailsOpen, setDetailsOpen] = useState(!asked);

  // Every question makes room for its answer, and an empty chat has room to spare.
  useEffect(() => setDetailsOpen(!asked), [asked]);
  useEffect(() => {
    if (streaming) {
      setDetailsOpen(false);
    }
  }, [streaming]);

  const champSelect = snapshot?.champSelect ?? null;
  const championName =
    snapshot?.inGame?.myChampion ||
    champSelect?.myChampion ||
    (champSelect?.myChampionId ? `Champion #${champSelect.myChampionId}` : null);
  const canAsk = Boolean(championName) && !streaming;

  const run = (action: Promise<unknown>) => {
    setLocalError(null);
    action.catch((error) => setLocalError(String(error)));
  };

  return (
    <div className="panel">
      <PanelHeader
        snapshot={snapshot}
        mock={mock}
        tab="build"
        onOpenSettings={onOpenSettings}
        onSelectTab={onSelectTab}
      />
      <GameBar
        snapshot={snapshot}
        championName={championName}
        open={detailsOpen}
        sharing={asked}
        onToggle={() => setDetailsOpen(!detailsOpen)}
      />
      <Conversation
        conversation={conversation}
        firstQuestion={conversation && firstQuestion(conversation.style, conversation.note)}
        hint={
          championName
            ? "Pick a style, or just press send to compare both teams."
            : "Lock in a champion first."
        }
        canAsk={canAsk}
        localError={localError}
        onRetry={(failedQuestion) =>
          run(
            failedQuestion
              ? askFollowUp(failedQuestion)
              : requestBuild(conversation?.style || "Custom", conversation?.note ?? ""),
          )
        }
      />
      <Composer
        hasChampion={Boolean(championName)}
        canAsk={canAsk}
        streaming={streaming}
        hasInitial={Boolean(conversation?.text)}
        run={run}
      />
    </div>
  );
}
