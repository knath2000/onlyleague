import { useEffect, useState } from "react";
import {
  connectOpenRouter,
  getClaudeStatus,
  getCodexStatus,
  getOpenRouterStatus,
  getRiotStatus,
  getSearchStatus,
  openRouterOAuth,
  setOpenRouterKey,
  setRiotKey,
  setSearchKey,
  type AppInfo,
  type OpenRouterStatus,
  type ProviderStatus,
  type RiotStatus,
  type SearchStatus,
  type Settings,
} from "../lib/ipc";

type Props = {
  settings: Settings;
  appInfo: AppInfo;
  saving: boolean;
  onSave: (settings: Settings) => void;
  onCancel: () => void;
};

const PROVIDERS = [
  { value: "openrouter", label: "OpenRouter" },
  { value: "codex", label: "ChatGPT / Codex" },
  { value: "claude-code", label: "Claude Code" },
];

const SEARCH_MODES = [
  { value: "auto", label: "Auto (native per provider)" },
  { value: "openrouter", label: "OpenRouter web search" },
  { value: "native", label: "Provider-native web search" },
  { value: "exa", label: "Exa API key" },
  { value: "parallel", label: "Parallel API key" },
  { value: "firecrawl", label: "Firecrawl API key" },
  { value: "off", label: "Off (baseline only)" },
];

function statusLine(status: ProviderStatus | null) {
  if (!status) {
    return "Checking…";
  }
  if (!status.available) {
    return status.hint;
  }
  return `${status.loggedIn ? "Logged in" : "Not logged in"} · ${status.mode} · ${status.hint}`;
}

export default function SettingsView({
  settings,
  appInfo,
  saving,
  onSave,
  onCancel,
}: Props) {
  const [draft, setDraft] = useState<Settings>(settings);
  const [orStatus, setOrStatus] = useState<OpenRouterStatus | null>(null);
  const [orError, setOrError] = useState<string | null>(null);
  const [orBusy, setOrBusy] = useState(false);
  const [orMessage, setOrMessage] = useState<string | null>(null);
  const [keyInput, setKeyInput] = useState("");

  const [codex, setCodex] = useState<ProviderStatus | null>(null);
  const [claude, setClaude] = useState<ProviderStatus | null>(null);
  const [search, setSearch] = useState<SearchStatus | null>(null);
  const [searchInput, setSearchInput] = useState("");
  const [searchBusy, setSearchBusy] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);

  const [riot, setRiot] = useState<RiotStatus | null>(null);
  const [riotInput, setRiotInput] = useState("");
  const [riotBusy, setRiotBusy] = useState(false);
  const [riotError, setRiotError] = useState<string | null>(null);

  useEffect(() => {
    setDraft(settings);
  }, [settings]);

  useEffect(() => {
    getOpenRouterStatus()
      .then(setOrStatus)
      .catch((error) => setOrError(String(error)));
    getClaudeStatus()
      .then(setClaude)
      .catch(() => setClaude(null));
    getSearchStatus()
      .then(setSearch)
      .catch(() => setSearch(null));
    getRiotStatus()
      .then(setRiot)
      .catch(() => setRiot(null));
  }, []);

  useEffect(() => {
    getCodexStatus(draft.codexTransport)
      .then(setCodex)
      .catch(() => setCodex(null));
  }, [draft.codexTransport]);

  const update = <K extends keyof Settings>(key: K, value: Settings[K]) => {
    setDraft((current) => ({ ...current, [key]: value }));
  };

  const connect = async () => {
    setOrBusy(true);
    setOrError(null);
    setOrMessage(null);
    try {
      setOrStatus(await connectOpenRouter());
      setKeyInput("");
    } catch (error) {
      setOrError(String(error));
    } finally {
      setOrBusy(false);
    }
  };

  const oauth = async () => {
    setOrBusy(true);
    setOrError(null);
    setOrMessage("Waiting for your browser…");
    try {
      setOrStatus(await openRouterOAuth());
      setKeyInput("");
      setOrMessage("Connected.");
    } catch (error) {
      setOrError(String(error));
      setOrMessage(null);
    } finally {
      setOrBusy(false);
    }
  };

  const saveOpenRouterKey = async () => {
    const key = keyInput.trim();
    if (!key) {
      return;
    }
    setOrBusy(true);
    setOrError(null);
    try {
      setOrStatus(await setOpenRouterKey(key));
      setKeyInput("");
    } catch (error) {
      setOrError(String(error));
    } finally {
      setOrBusy(false);
    }
  };

  const saveSearchKey = async () => {
    const key = searchInput.trim();
    if (!key) {
      return;
    }
    setSearchBusy(true);
    setSearchError(null);
    try {
      setSearch(await setSearchKey(key));
      setSearchInput("");
    } catch (error) {
      setSearchError(String(error));
    } finally {
      setSearchBusy(false);
    }
  };

  const saveRiotKey = async () => {
    const key = riotInput.trim();
    if (!key) {
      return;
    }
    setRiotBusy(true);
    setRiotError(null);
    try {
      setRiot(await setRiotKey(key));
      setRiotInput("");
    } catch (error) {
      setRiotError(String(error));
    } finally {
      setRiotBusy(false);
    }
  };

  const directSearch = ["exa", "parallel", "firecrawl"].includes(draft.webSearch);

  return (
    <div className="settings">
      <header className="titlebar" data-tauri-drag-region>
        <div className="brand" data-tauri-drag-region>
          <span className="brand-mark" aria-hidden />
          <span className="brand-name" data-tauri-drag-region>
            Settings
          </span>
        </div>
        <div className="titlebar-actions">
          <button className="icon-btn" onClick={onCancel} title="Back" aria-label="Back">
            ←
          </button>
        </div>
      </header>

      <div className="settings-body">
        <label className="field">
          <span className="field-label">AI provider</span>
          <select
            value={draft.provider}
            onChange={(event) => update("provider", event.target.value)}
          >
            {PROVIDERS.map((provider) => (
              <option key={provider.value} value={provider.value}>
                {provider.label}
              </option>
            ))}
          </select>
          <span className="field-help">
            Requests never silently fall back to another provider.
          </span>
        </label>

        <label className="field">
          <span className="field-label">OpenRouter model</span>
          <input
            value={draft.model}
            onChange={(event) => update("model", event.target.value)}
            spellCheck={false}
          />
          <span className="field-help">OpenRouter model slug.</span>
        </label>

        <div className="settings-note">
          <strong>OpenRouter</strong>
          <span className="openrouter-status">
            {orStatus?.connected
              ? `Connected · ${orStatus.hint}`
              : "Not connected"}
          </span>
          <button className="btn ghost small" onClick={oauth} disabled={orBusy}>
            {orBusy ? orMessage ?? "Waiting…" : "Sign in with OpenRouter"}
          </button>
          <button className="btn ghost small" onClick={connect} disabled={orBusy}>
            Connect from OpenCode
          </button>
          <div className="key-row">
            <input
              type="password"
              value={keyInput}
              onChange={(event) => setKeyInput(event.target.value)}
              placeholder="sk-or-…"
              spellCheck={false}
            />
            <button
              className="btn ghost small"
              onClick={saveOpenRouterKey}
              disabled={orBusy || !keyInput.trim()}
            >
              Save key
            </button>
          </div>
          {orMessage && !orError ? (
            <span className="field-help">{orMessage}</span>
          ) : null}
          {orError ? <span className="field-help error">{orError}</span> : null}
          <span className="field-help">
            OAuth uses a localhost callback; the key is stored in the macOS Keychain.
          </span>
        </div>

        <div className="settings-note">
          <strong>ChatGPT / Codex</strong>
          <span className="openrouter-status">{statusLine(codex)}</span>
          <label className="field compact">
            <span className="field-label">Transport</span>
            <select
              value={draft.codexTransport}
              onChange={(event) => update("codexTransport", event.target.value)}
            >
              <option value="auto">Auto (CLI, then direct)</option>
              <option value="cli">Official Codex CLI</option>
              <option value="direct">Direct auth.json (experimental)</option>
            </select>
          </label>
          <label className="field compact">
            <span className="field-label">Codex model</span>
            <input
              value={draft.modelCodex}
              onChange={(event) => update("modelCodex", event.target.value)}
              placeholder="gpt-6-luna"
              spellCheck={false}
            />
          </label>
          <span className="field-help">
            Uses your installed Codex login. Usage draws from your ChatGPT/Codex plan
            allowance. The app never stores or logs Codex tokens.
          </span>
        </div>

        <div className="settings-note">
          <strong>Claude Code</strong>
          <span className="openrouter-status">{statusLine(claude)}</span>
          <label className="field compact">
            <span className="field-label">Claude model</span>
            <input
              value={draft.modelClaude}
              onChange={(event) => update("modelClaude", event.target.value)}
              placeholder="CLI default"
              spellCheck={false}
            />
          </label>
          <span className="field-help">
            Runs the official `claude` CLI with your existing login; usage draws from your
            Claude Code plan allowance. No token extraction.
          </span>
        </div>

        <label className="field">
          <span className="field-label">Web research</span>
          <select
            value={draft.webSearch}
            onChange={(event) => update("webSearch", event.target.value)}
          >
            {SEARCH_MODES.map((mode) => (
              <option key={mode.value} value={mode.value}>
                {mode.label}
              </option>
            ))}
          </select>
          <span className="field-help">
            The meta baseline is always included. Direct search is restricted to approved
            League sites.
          </span>
        </label>

        {directSearch ? (
          <div className="settings-note">
            <strong>Search API key</strong>
            <span className="openrouter-status">
              {search?.connected ? `Connected · ${search.hint}` : "Not connected"}
            </span>
            <div className="key-row">
              <input
                type="password"
                value={searchInput}
                onChange={(event) => setSearchInput(event.target.value)}
                placeholder={`${draft.webSearch} API key`}
                spellCheck={false}
              />
              <button
                className="btn ghost small"
                onClick={saveSearchKey}
                disabled={searchBusy || !searchInput.trim()}
              >
                Save key
              </button>
            </div>
            {searchError ? (
              <span className="field-help error">{searchError}</span>
            ) : null}
            <span className="field-help">
              Stored in the macOS Keychain and used only for League research.
            </span>
          </div>
        ) : null}

        <div className="settings-note">
          <strong>Riot API</strong>
          <span className="openrouter-status">
            {riot?.connected ? `Connected · ${riot.hint}` : "Not connected"}
          </span>
          <div className="key-row">
            <input
              type="password"
              value={riotInput}
              onChange={(event) => setRiotInput(event.target.value)}
              aria-label="Riot API key"
              placeholder="RGAPI-…"
              spellCheck={false}
            />
            <button
              className="btn ghost small"
              onClick={saveRiotKey}
              disabled={riotBusy || !riotInput.trim()}
            >
              Save key
            </button>
          </div>
          {riotError ? <span className="field-help error">{riotError}</span> : null}
          <span className="field-help">
            Loads your own ranked games for the Review tab. Register a personal project at
            developer.riotgames.com; its development key stops working after 24 hours. Stored
            in the macOS Keychain.
          </span>
        </div>

        <label className="field">
          <span className="field-label">Conversation history</span>
          <input
            type="number"
            min={1}
            max={40}
            value={draft.historyLimit}
            onChange={(event) =>
              update("historyLimit", Number(event.target.value) || 12)
            }
          />
          <span className="field-help">
            Number of prior follow-up turns sent to the model. The full thread stays on
            screen.
          </span>
        </label>

        <label className="field">
          <span className="field-label">Region</span>
          <input
            value={draft.region}
            onChange={(event) => update("region", event.target.value)}
            placeholder="auto"
            spellCheck={false}
          />
          <span className="field-help">Leave blank to auto-detect from the client.</span>
        </label>

        <label className="field">
          <span className="field-label">Toggle hotkey</span>
          <input
            value={draft.hotkey}
            onChange={(event) => update("hotkey", event.target.value)}
            spellCheck={false}
          />
          <span className="field-help">Hotkey rebinding lands in a later milestone.</span>
        </label>

        <label className="toggle-row">
          <div>
            <span className="field-label">Mock mode</span>
            <span className="field-help">
              Show a sample draft instead of the live client.
            </span>
          </div>
          <input
            type="checkbox"
            checked={draft.mockMode}
            onChange={(event) => update("mockMode", event.target.checked)}
          />
        </label>

        {draft.mockMode ? (
          <label className="field">
            <span className="field-label">Mock scenario</span>
            <select
              value={draft.mockScenario}
              onChange={(event) => update("mockScenario", event.target.value)}
            >
              <option value="draft">Draft (champ select)</option>
              <option value="ingame">In-game (live view)</option>
            </select>
            <span className="field-help">
              Preview the in-game continuity view without playing.
            </span>
          </label>
        ) : null}

        <p className="app-version">
          {appInfo.name} v{appInfo.version} · {appInfo.platform}
        </p>
      </div>

      <footer className="footer settings-footer">
        <button className="btn ghost" onClick={onCancel} disabled={saving}>
          Cancel
        </button>
        <button className="btn primary" onClick={() => onSave(draft)} disabled={saving}>
          {saving ? "Saving…" : "Save"}
        </button>
      </footer>
    </div>
  );
}
