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
  /** Set when the boots come from a different site than the rest. */
  bootsSource?: string;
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
  provider: string;
  question: string;
  answer: string;
  sources: AiSource[];
  webSearches: number;
  at: number;
};

export type AiState = {
  status: AiStatus;
  provider: string;
  /** The finished game this is about. Not set for builds. */
  matchId: string | null;
  style: string;
  /** The question typed with the initial build request. */
  note: string;
  text: string;
  sources: AiSource[];
  webSearches: number;
  error: string | null;
  turns: AiTurn[];
  pendingQuestion: string | null;
  /** The follow-up that stopped or failed last. */
  failedQuestion: string | null;
  streamingText: string;
};

/** The two conversations the backend keeps: about the build and about the last game. */
export type ChatTarget = "build" | "review";

export type Moment = {
  /** Seconds into the game. */
  at: number;
  good: boolean;
  text: string;
};

export type Comparison = {
  label: string;
  value: number;
  /** The player's own average in the same role. */
  average: number;
  games: number;
};

export type LastGame = {
  id: string;
  champion: string;
  role: string;
  opponent: string | null;
  won: boolean;
  kills: number;
  deaths: number;
  assists: number;
  cs: number;
  /** Seconds. */
  duration: number;
  moments: Moment[];
  comparisons: Comparison[];
};

export type Habit = {
  kind: string;
  title: string;
  goal: string;
  count: number;
  games: number;
};

export type Focus = {
  kind: string;
  goal: string;
  /** Games since the goal was chosen, oldest first. `met` is null if a game cannot tell. */
  results: { id: string; champion: string; met: boolean | null }[];
};

export type ReviewState = {
  hasKey: boolean;
  hasAccount: boolean;
  loading: boolean;
  loaded: number;
  error: string | null;
  last: LastGame | null;
  games: number;
  /** Too few games to call a pattern a habit. */
  early: boolean;
  habits: Habit[];
  focus: Focus | null;
};

export type RiotStatus = {
  connected: boolean;
  hint: string;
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

export const getConversation = (target: ChatTarget) =>
  invoke<AiState>("get_conversation", { target });

export const resetConversation = () => invoke<void>("reset_conversation");

export const cancelAi = (target: ChatTarget) =>
  invoke<void>("cancel_ai", { target });

/** Everything in the Review tab. Also looks for new games. */
export const openReview = () => invoke<ReviewState>("open_review");

/** Let the AI review the newest game. */
export const requestReview = () => invoke<void>("request_review");

export const askAboutReview = (question: string) =>
  invoke<void>("ask_about_review", { question });

export const setFocus = (kind: string | null) =>
  invoke<ReviewState>("set_focus", { kind });

export const getRiotStatus = () => invoke<RiotStatus>("riot_status");

export const setRiotKey = (key: string) =>
  invoke<RiotStatus>("set_riot_key", { key });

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

const CHAT_EVENTS: Record<ChatTarget, { changed: string; token: string }> = {
  build: { changed: "conversation-changed", token: "answer-token" },
  review: { changed: "review-conversation-changed", token: "review-answer-token" },
};

/** The conversation after every change except new answer text. */
export const onConversationChanged = (
  target: ChatTarget,
  cb: (conversation: AiState) => void,
): Promise<UnlistenFn> =>
  listen<AiState>(CHAT_EVENTS[target].changed, (event) => cb(event.payload));

/** The next piece of the answer that is being written. */
export const onAnswerToken = (
  target: ChatTarget,
  cb: (token: string) => void,
): Promise<UnlistenFn> =>
  listen<string>(CHAT_EVENTS[target].token, (event) => cb(event.payload));

/** Newly loaded games, and everything that follows from them. */
export const onReviewChanged = (
  cb: (review: ReviewState) => void,
): Promise<UnlistenFn> =>
  listen<ReviewState>("review-changed", (event) => cb(event.payload));

export const hidePanel = () => invoke<void>("hide_panel");

export const onOpenSettings = (cb: () => void): Promise<UnlistenFn> =>
  listen("open-settings", () => cb());

export const onStateChanged = (
  cb: (snapshot: Snapshot) => void,
): Promise<UnlistenFn> =>
  listen<Snapshot>("state-changed", (event) => cb(event.payload));
