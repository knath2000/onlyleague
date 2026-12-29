import { useCallback, useEffect, useState } from "react";
import Panel from "./components/Panel";
import SettingsView from "./components/SettingsView";
import {
  getAppInfo,
  getSettings,
  getState,
  onOpenSettings,
  onStateChanged,
  saveSettings,
  type AppInfo,
  type Settings,
  type Snapshot,
} from "./lib/ipc";
import { useConversation } from "./lib/conversation";
import "./App.css";

type View = "panel" | "settings";

const FALLBACK_INFO: AppInfo = { name: "OnlyLeague", version: "0.1.0", platform: "macos" };

function App() {
  const [view, setView] = useState<View>("panel");
  const [settings, setSettings] = useState<Settings | null>(null);
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const conversation = useConversation();
  const [appInfo, setAppInfo] = useState<AppInfo>(FALLBACK_INFO);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    getSettings().then(setSettings).catch(console.error);
    getAppInfo().then(setAppInfo).catch(console.error);
    getState().then(setSnapshot).catch(console.error);

    const subscriptions = [
      onOpenSettings(() => setView("settings")),
      onStateChanged(setSnapshot),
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
            appInfo={appInfo}
            saving={saving}
            onSave={handleSave}
            onCancel={() => setView("panel")}
          />
        ) : (
          <Panel
            snapshot={snapshot}
            conversation={conversation}
            mock={settings?.mockMode ?? false}
            onOpenSettings={() => setView("settings")}
          />
        )}
      </div>
    </div>
  );
}

export default App;
