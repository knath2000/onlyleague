import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Settings = {
  mockMode: boolean;
  mockScenario: string;
  provider: string;
  model: string;
  modelCodex: string;
  modelClaude: string;
  codexTransport: string;
  webSearch: string;
  historyLimit: number;
  region: string;
  hotkey: string;
};

export type AppInfo = {
  name: string;
  version: string;
  platform: string;
};

export type ConnectionStatus =
  | "waitingForClient"
  | "connecting"
  | "connected"
  | "disconnected";

export type TeamMember = {
  cellId: number;
  championId: number;
  champion: string | null;
  position: string;
};

export type ChampSelectState = {
  myCellId: number;
  myChampionId: number;
  myChampion: string | null;
  myRole: string;
  mySpells: number[];
  allies: TeamMember[];
  enemies: TeamMember[];
  bans: number[];
  isLockedIn: boolean;
};

export type BaselineStatus = "idle" | "loading" | "ready" | "error";

export type ItemPick = {
  item: string;
  pickRate: number;
};

export type RunePage = {
  primaryPage: string;
  primaryRunes: string[];
  secondaryPage: string;
  secondaryRunes: string[];
  shards: string[];
};

export type BaselineStats = {
  winRate: number;
  pickRate: number;
  banRate: number;
  kda: number;
  tier: number;
  rank: number;
  play: number;
};

export type MetaBaseline = {
  champion: string;
  position: string;
  positionSource: string;
  patch: string;
  gameMode: string;
  startingItems: string[];
  boots: string[];
  coreItems: string[];
  fourthItems: ItemPick[];
  fifthItems: ItemPick[];
  skillOrder: string[];
  skillPriority: string[];
  runes: RunePage;
  stats: BaselineStats;
  source: string;
  sourceUrl: string | null;
  fetchedAt: number;
};

export type LiveItem = {
  itemId: number;
  name: string;
  count: number;
};

export type LivePlayer = {
  summonerName: string;
  championName: string;
  team: string;
  position: string;
  level: number;
  kills: number;
  deaths: number;
  assists: number;
  creepScore: number;
  wardScore: number;
  isDead: boolean;
  respawnTimer: number;
  items: LiveItem[];
};

export type TeamObjectives = {
  towers: number;
  inhibs: number;
  dragons: number;
  barons: number;
  heralds: number;
  aces: number;
};

export type Objectives = {
  myTeam: TeamObjectives;
  enemyTeam: TeamObjectives;
  dragonTypes: string[];
  firstBlood: string;
  firstTower: string;
  recentEvents: string[];
};

export type InGameState = {
  gameMode: string;
  gameTime: number;
  myChampion: string;
  myLevel: number;
  myGold: number;
  myItems: LiveItem[];
  myRole: string;
  myKills: number;
  myDeaths: number;
  myAssists: number;
  myCs: number;
  myWards: number;
  objectives: Objectives;
  allies: LivePlayer[];
  enemies: LivePlayer[];
};

export type AiStatus = "idle" | "streaming" | "done" | "error";

export type AiSource = {
  title: string;
  url: string;
};

export type AiTurn = {
  question: string;
  answer: string;
  sources: AiSource[];
  webSearches: number;
  at: number;
};

export type AiState = {
  status: AiStatus;
  provider: string;
  style: string;
  /** The question typed with the initial build request. */
  note: string;
  text: string;
  sources: AiSource[];
  webSearches: number;
  error: string | null;
  turns: AiTurn[];
  pendingQuestion: string | null;
  streamingText: string;
};

export type OpenRouterStatus = {
  connected: boolean;
  hint: string;
};

export type ProviderStatus = {
  available: boolean;
  loggedIn: boolean;
  mode: string;
  hint: string;
};

export type SearchStatus = {
  connected: boolean;
  hint: string;
};

export type Snapshot = {
  connection: ConnectionStatus;
  phase: string;
  champSelect: ChampSelectState | null;
  inGame: InGameState | null;
  patch: string | null;
  baseline: MetaBaseline | null;
  baselineStatus: BaselineStatus;
  baselineError: string | null;
  ai: AiState;
};

export const getSettings = () => invoke<Settings>("get_settings");

export const saveSettings = (settings: Settings) =>
  invoke<Settings>("save_settings", { settings });

export const getAppInfo = () => invoke<AppInfo>("get_app_info");

export const getState = () => invoke<Snapshot>("get_state");

export const refreshBaseline = () => invoke<void>("refresh_baseline");

export const requestBuild = (style: string, note: string) =>
  invoke<void>("request_build", { style, note });

export const askFollowUp = (question: string) =>
  invoke<void>("ask_follow_up", { question });

export const resetConversation = () => invoke<void>("reset_conversation");

export const cancelAi = () => invoke<void>("cancel_ai");

export const getOpenRouterStatus = () =>
  invoke<OpenRouterStatus>("openrouter_status");

export const connectOpenRouter = () =>
  invoke<OpenRouterStatus>("connect_openrouter");

export const openRouterOAuth = () =>
  invoke<OpenRouterStatus>("openrouter_oauth");

export const setOpenRouterKey = (key: string) =>
  invoke<OpenRouterStatus>("set_openrouter_key", { key });

export const getCodexStatus = (transport?: string) =>
  invoke<ProviderStatus>("codex_status", { transport });

export const getClaudeStatus = () => invoke<ProviderStatus>("claude_status");

export const getSearchStatus = () => invoke<SearchStatus>("search_status");

export const setSearchKey = (key: string) =>
  invoke<SearchStatus>("set_search_key", { key });

export const onBuildStarted = (
  cb: (payload: { style: string; note: string; provider: string }) => void,
): Promise<UnlistenFn> =>
  listen("build-started", (e) =>
    cb(e.payload as { style: string; note: string; provider: string }),
  );

export const onBuildStream = (
  cb: (payload: { channel: string; token: string }) => void,
): Promise<UnlistenFn> =>
  listen("build-stream", (e) =>
    cb(e.payload as { channel: string; token: string }),
  );

export const onBuildDone = (
  cb: (payload: {
    style: string;
    text: string;
    sources: AiSource[];
    webSearches: number;
    provider: string;
  }) => void,
): Promise<UnlistenFn> =>
  listen("build-done", (e) =>
    cb(
      e.payload as {
        style: string;
        text: string;
        sources: AiSource[];
        webSearches: number;
        provider: string;
      },
    ),
  );

export const onBuildError = (
  cb: (payload: { style: string; message: string; provider: string }) => void,
): Promise<UnlistenFn> =>
  listen("build-error", (e) =>
    cb(e.payload as { style: string; message: string; provider: string }),
  );

export const onChatStarted = (
  cb: (payload: { question: string; provider: string }) => void,
): Promise<UnlistenFn> =>
  listen("chat-started", (e) =>
    cb(e.payload as { question: string; provider: string }),
  );

export const onChatStream = (
  cb: (payload: { channel: string; token: string }) => void,
): Promise<UnlistenFn> =>
  listen("chat-stream", (e) =>
    cb(e.payload as { channel: string; token: string }),
  );

export const onChatDone = (
  cb: (payload: {
    question: string;
    answer: string;
    sources: AiSource[];
    webSearches: number;
    provider: string;
  }) => void,
): Promise<UnlistenFn> =>
  listen("chat-done", (e) =>
    cb(
      e.payload as {
        question: string;
        answer: string;
        sources: AiSource[];
        webSearches: number;
        provider: string;
      },
    ),
  );

export const onChatError = (
  cb: (payload: { message: string; question: string; provider: string }) => void,
): Promise<UnlistenFn> =>
  listen("chat-error", (e) =>
    cb(e.payload as { message: string; question: string; provider: string }),
  );

export const hidePanel = () => invoke<void>("hide_panel");

export const togglePanel = () => invoke<void>("toggle_panel");

export const onOpenSettings = (cb: () => void): Promise<UnlistenFn> =>
  listen("open-settings", () => cb());

export const onStateChanged = (
  cb: (snapshot: Snapshot) => void,
): Promise<UnlistenFn> =>
  listen<Snapshot>("state-changed", (event) => cb(event.payload));

export const onBaselineReady = (
  cb: (baseline: MetaBaseline) => void,
): Promise<UnlistenFn> =>
  listen<MetaBaseline>("baseline-ready", (event) => cb(event.payload));
