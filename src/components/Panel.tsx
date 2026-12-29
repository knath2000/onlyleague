import { useEffect, useState } from "react";
import type { AiState, Snapshot } from "../lib/ipc";
import Composer from "./Composer";
import Conversation from "./Conversation";
import GameBar from "./GameBar";
import PanelHeader from "./PanelHeader";

type Props = {
  snapshot: Snapshot | null;
  conversation: AiState | null;
  mock: boolean;
  onOpenSettings: () => void;
};

export default function Panel({ snapshot, conversation, mock, onOpenSettings }: Props) {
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
      <PanelHeader snapshot={snapshot} mock={mock} onOpenSettings={onOpenSettings} />
      <GameBar
        snapshot={snapshot}
        championName={championName}
        open={detailsOpen}
        sharing={asked}
        onToggle={() => setDetailsOpen(!detailsOpen)}
      />
      <Conversation
        conversation={conversation}
        hasChampion={Boolean(championName)}
        canAsk={canAsk}
        localError={localError}
        run={run}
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
