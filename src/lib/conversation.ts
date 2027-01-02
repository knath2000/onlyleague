import { useEffect, useState } from "react";
import {
  getConversation,
  onAnswerToken,
  onConversationChanged,
  type AiState,
  type ChatTarget,
} from "./ipc";

/** Follow one of the conversations, which the backend owns. */
export function useConversation(target: ChatTarget): AiState | null {
  const [conversation, setConversation] = useState<AiState | null>(null);

  useEffect(() => {
    const subscriptions = [
      onConversationChanged(target, setConversation),
      onAnswerToken(target, (token) =>
        setConversation(
          (current) =>
            current && {
              ...current,
              streamingText: current.streamingText + token,
            },
        ),
      ),
    ];
    // Listen first, so no change is missed. Anything already received is newer than this.
    Promise.all(subscriptions)
      .then(() => getConversation(target))
      .then((loaded) => setConversation((current) => current ?? loaded))
      .catch(console.error);
    return () => {
      subscriptions.forEach((subscription) =>
        subscription.then((unlisten) => unlisten()),
      );
    };
  }, [target]);

  return conversation;
}
