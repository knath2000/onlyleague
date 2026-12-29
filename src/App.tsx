import { useCallback, useEffect, useState } from "react";
import Panel from "./components/Panel";
import SettingsView from "./components/SettingsView";
import {
  getAppInfo,
  getSettings,
  getState,
  onBuildDone,
  onBuildError,
  onBuildStarted,
  onBuildStream,
  onChatDone,
  onChatError,
  onChatStarted,
  onChatStream,
  onOpenSettings,
  onStateChanged,
  saveSettings,
  type AiState,
  type AppInfo,
  type Settings,
  type Snapshot,
} from "./lib/ipc";
import "./App.css";

type View = "panel" | "settings";

const FALLBACK_INFO: AppInfo = { name: "OnlyLeague", version: "0.1.0", platform: "macos" };

function emptyBuild(provider = "openrouter"): AiState {
  return {
    status: "idle",
    provider,
    style: "",
    note: "",
    text: "",
    sources: [],
    webSearches: 0,
    error: null,
    turns: [],
    pendingQuestion: null,
    streamingText: "",
  };
}

function App() {
  const [view, setView] = useState<View>("panel");
  const [settings, setSettings] = useState<Settings | null>(null);
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [build, setBuild] = useState<AiState | null>(null);
  const [lastQuestion, setLastQuestion] = useState<string | null>(null);
  const [appInfo, setAppInfo] = useState<AppInfo>(FALLBACK_INFO);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    getSettings().then(setSettings).catch(console.error);
    getAppInfo().then(setAppInfo).catch(console.error);
    getState()
      .then((state) => {
        setSnapshot(state);
        setBuild(state.ai);
        if (state.ai.pendingQuestion) {
          setLastQuestion(state.ai.pendingQuestion);
        }
      })
      .catch(console.error);

    const subscriptions = [
      onOpenSettings(() => setView("settings")),
      onStateChanged((next) => {
        setSnapshot(next);
        if (next.ai.status !== "streaming") {
          setBuild(next.ai);
        }
      }),
      onBuildStarted(({ style, note, provider }) =>
        setBuild({
          ...emptyBuild(provider),
          status: "streaming",
          style,
          note,
        }),
      ),
      onBuildStream(({ channel, token }) => {
        if (channel !== "content") {
          return;
        }
        setBuild((current) => {
          const base = current ?? emptyBuild();
          return {
            ...base,
            status: "streaming",
            streamingText: base.streamingText + token,
          };
        });
      }),
      onBuildDone(({ style, text, sources, webSearches, provider }) => {
        setLastQuestion(null);
        setBuild({
          ...emptyBuild(provider),
          status: "done",
          style,
          text,
          sources,
          webSearches,
        });
      }),
      onBuildError(({ message, provider }) =>
        setBuild((current) => ({
          ...(current ?? emptyBuild(provider)),
          status: "error",
          error: message,
          turns: [],
          pendingQuestion: null,
        })),
      ),
      onChatStarted(({ question, provider }) => {
        setLastQuestion(question);
        setBuild((current) => {
          const base = current ?? emptyBuild(provider);
          return {
            ...base,
            status: "streaming",
            provider,
            pendingQuestion: question,
            streamingText: "",
            error: null,
          };
        });
      }),
      onChatStream(({ channel, token }) => {
        if (channel !== "content") {
          return;
        }
        setBuild((current) =>
          current
            ? { ...current, streamingText: current.streamingText + token }
            : current,
        );
      }),
      onChatDone(({ question, answer, sources, webSearches, provider }) => {
        setLastQuestion(null);
        setBuild((current) => {
          const base = current ?? emptyBuild(provider);
          const already = base.turns.some(
            (turn) => turn.question === question && turn.answer === answer,
          );
          const turns = already
            ? base.turns
            : [
                ...base.turns,
                {
                  question,
                  answer,
                  sources,
                  webSearches,
                  at: Date.now() / 1000,
                },
              ];
          return {
            ...base,
            status: "done",
            provider,
            turns,
            pendingQuestion: null,
            streamingText: "",
            error: null,
          };
        });
      }),
      onChatError(({ message, question, provider }) => {
        setLastQuestion(question);
        setBuild((current) => {
          const base = current ?? emptyBuild(provider);
          return {
            ...base,
            status: "error",
            provider,
            error: message,
            pendingQuestion: null,
            streamingText: "",
          };
        });
      }),
    ];
    return () => {
      subscriptions.forEach((subscription) =>
        subscription.then((unlisten) => unlisten()),
      );
    };
  }, []);

  const handleSave = useCallback(async (next: Settings) => {
    setSaving(true);
    try {
      const saved = await saveSettings(next);
      setSettings(saved);
      setView("panel");
    } catch (error) {
      console.error(error);
    } finally {
      setSaving(false);
    }
  }, []);

  return (
    <div className="app">
      <div className="surface">
        {view === "settings" && settings ? (
          <SettingsView
            settings={settings}
            saving={saving}
            onSave={handleSave}
            onCancel={() => setView("panel")}
          />
        ) : (
          <Panel
            snapshot={snapshot}
            build={build}
            settings={settings}
            appInfo={appInfo}
            lastQuestion={lastQuestion}
            onOpenSettings={() => setView("settings")}
          />
        )}
      </div>
    </div>
  );
}

export default App;
