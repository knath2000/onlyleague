import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { AiState, Snapshot } from "./lib/ipc";

// The backend is replaced by a list of calls and a way to send events.
const backend = vi.hoisted(() => ({
  calls: [] as Array<[string, unknown]>,
  replies: {} as Record<string, unknown>,
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (command: string, args?: unknown) => {
    backend.calls.push([command, args]);
    const reply = backend.replies[command];
    if (reply instanceof Error) {
      throw reply.message;
    }
    return reply;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
    backend.listeners.set(name, handler);
    return () => backend.listeners.delete(name);
  },
}));

import App from "./App";

const IDLE: AiState = {
  status: "idle",
  provider: "codex",
  matchId: null,
  style: "",
  note: "",
  text: "",
  sources: [],
  webSearches: 0,
  error: null,
  turns: [],
  pendingQuestion: null,
  failedQuestion: null,
  streamingText: "",
};

const DRAFT: Snapshot = {
  connection: "connected",
  phase: "ChampSelect",
  champSelect: {
    myCellId: 0,
    myChampionId: 103,
    myChampion: "Ahri",
    myRole: "MID",
    mySpells: [],
    allies: [{ cellId: 0, championId: 103, champion: "Ahri", position: "MID" }],
    enemies: [{ cellId: 5, championId: 238, champion: "Zed", position: "MID" }],
    bans: [],
    isLockedIn: true,
  },
  inGame: null,
  patch: "16.23.1",
  baseline: null,
  baselineStatus: "loading",
  baselineError: null,
};

const send = (name: string, payload: unknown) =>
  act(async () => backend.listeners.get(name)?.({ payload }));
const update = (changes: Partial<AiState>) =>
  send("conversation-changed", { ...IDLE, ...changes });
const click = (name: string) =>
  act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });
/** Every bubble in order, the player's marked with `>`. */
const messages = () =>
  [...document.querySelectorAll(".message")].map(
    (message) =>
      (message.classList.contains("mine") ? "> " : "") + message.textContent,
  );
const lastCall = () => backend.calls[backend.calls.length - 1];

async function open(conversation: Partial<AiState> = {}) {
  backend.replies = {
    get_settings: null,
    get_app_info: { name: "OnlyLeague", version: "1", platform: "macos" },
    get_state: DRAFT,
    get_conversation: { ...IDLE, ...conversation },
  };
  await act(async () => {
    render(<App />);
  });
}

beforeEach(() => {
  backend.calls.length = 0;
});
afterEach(cleanup);

test("shows the draft and the text of a first build as it is written", async () => {
  await open();
  expect(screen.getByText("Locked in · MID")).toBeTruthy();
  expect(screen.getByText("Zed · MID")).toBeTruthy();

  await update({ status: "streaming", style: "Tank" });
  expect(screen.getByText("Tank build")).toBeTruthy();
  expect(screen.getByRole("status", { name: "Thinking…" })).toBeTruthy();
  await send("answer-token", "Build: ");
  await send("answer-token", "Luden");
  expect(screen.getByText("Build: Luden")).toBeTruthy();
  expect(screen.queryByRole("status")).toBeNull();
  expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();

  await update({ status: "done", style: "Tank", text: "Build: Luden, Void" });
  expect(screen.getByText("Build: Luden, Void")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Send" })).toBeTruthy();
});

test("picks up an answer that was already being written", async () => {
  await open({ status: "streaming", streamingText: "Build: " });
  await send("answer-token", "Luden");
  expect(screen.getByText("Build: Luden")).toBeTruthy();
});

test("stop keeps the partial text, and retry sends the same first question", async () => {
  await open();
  fireEvent.change(screen.getByRole("textbox"), { target: { value: " vs 3 tanks " } });
  await click("Send");
  const request = ["request_build", { style: "Custom", note: "vs 3 tanks" }];
  expect(lastCall()).toEqual(request);

  const asked = { style: "Custom", note: "vs 3 tanks" };
  await update({ ...asked, status: "streaming" });
  await send("answer-token", "Build: Lia");
  await click("Stop");
  expect(lastCall()[0]).toBe("cancel_ai");

  await update({
    ...asked,
    status: "error",
    error: "Stopped.",
    streamingText: "Build: Lia",
  });
  expect(screen.getByText("Build: Lia")).toBeTruthy();
  expect(screen.getByText("Stopped.")).toBeTruthy();
  await click("Retry");
  expect(lastCall()).toEqual(request);
});

test("retry sends a failed follow-up again, not a new build", async () => {
  const done = { status: "done", style: "AP", text: "First build" } as const;
  await open(done);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "and boots?" } });
  await click("Send");
  const request = ["ask_follow_up", { question: "and boots?" }];
  expect(lastCall()).toEqual(request);

  await update({ ...done, status: "streaming", pendingQuestion: "and boots?" });
  await send("answer-token", "Sorc");
  expect(screen.getByText("Sorc")).toBeTruthy();
  expect(screen.getByText("First build")).toBeTruthy();

  await update({
    ...done,
    status: "error",
    error: "offline",
    failedQuestion: "and boots?",
    streamingText: "Sorc",
  });
  expect(screen.getByText("Sorc")).toBeTruthy();
  expect(messages()).toEqual(["> AP build", "First build", "> and boots?", "Sorc"]);
  await click("Retry");
  expect(lastCall()).toEqual(request);
});

test("a request that cannot start says why", async () => {
  await open();
  backend.replies.request_build = new Error("OpenRouter is not connected.");
  await click("Tank");
  expect(lastCall()).toEqual(["request_build", { style: "Tank", note: "" }]);
  expect(screen.getByText("OpenRouter is not connected.")).toBeTruthy();
});

test("the chat shows every question and answer in order, with its own provider", async () => {
  const source = { title: "Ahri Build", url: "https://u.gg/lol/champions/ahri/build" };
  await open({
    status: "done",
    text: "Luden",
    webSearches: 1,
    provider: "claude-code",
    sources: [source, { title: "Runes", url: "https://op.gg" }],
    turns: [
      { provider: "codex", question: "boots?", answer: "Sorcs", sources: [], webSearches: 0, at: 1 },
    ],
  });
  expect(messages()).toEqual(["> Best build for this game", "Luden", "> boots?", "Sorcs"]);
  expect(screen.getByText("Codex")).toBeTruthy();
  expect(screen.queryByText(source.url)).toBeNull();
  await click("Claude · 2 sources · 1 search");
  expect(screen.getByText(source.url)).toBeTruthy();
});

test("game details fold away for an answer and come back for a new build", async () => {
  await open();
  const bar = () => screen.getByRole("button", { name: /Ahri/ });
  expect(bar().getAttribute("aria-expanded")).toBe("true");

  await update({ status: "streaming" });
  expect(screen.queryByText("Zed · MID")).toBeNull();
  await act(async () => {
    fireEvent.click(bar());
  });
  await update({ status: "done", text: "Luden" });
  expect(screen.getByText("Zed · MID")).toBeTruthy();

  await update({ status: "streaming", text: "Luden", pendingQuestion: "why?" });
  expect(screen.queryByText("Zed · MID")).toBeNull();
  await update({});
  expect(screen.getByText("Zed · MID")).toBeTruthy();
});

test("answers are formatted, and HTML in them is only text", async () => {
  await open({
    status: "done",
    text: "**Build**\n- **Core:** Luden [u.gg](https://u.gg/x)\nWhy\n<img src=x onerror=alert(1)>",
  });
  expect(screen.getAllByRole("heading").map((node) => node.textContent)).toEqual([
    "Build",
    "Why",
  ]);
  expect(screen.getByText("Core:").tagName).toBe("STRONG");
  expect(screen.getByText("u.gg").title).toBe("https://u.gg/x");
  expect(screen.getByText("<img src=x onerror=alert(1)>")).toBeTruthy();
  expect(document.querySelector("img")).toBeNull();
});

test("new text is followed until the player scrolls up", async () => {
  await open({ status: "streaming", streamingText: "Build" });
  const chat = document.querySelector(".chat") as HTMLElement;
  let height = 500;
  Object.defineProperty(chat, "clientHeight", { get: () => 200 });
  Object.defineProperty(chat, "scrollHeight", { get: () => height });
  // The question sits far enough down that following means going to the end.
  const question = document.querySelector(".mine") as HTMLElement;
  Object.defineProperty(question, "offsetTop", { get: () => 700 });

  await send("answer-token", " more");
  expect(chat.scrollTop).toBe(300);

  chat.scrollTop = 40;
  fireEvent.scroll(chat);
  height = 600;
  await send("answer-token", " and more");
  expect(chat.scrollTop).toBe(40);

  await update({ status: "streaming", text: "Build", pendingQuestion: "why?" });
  expect(chat.scrollTop).toBeGreaterThanOrEqual(0);
  expect(chat.scrollTop).not.toBe(40);
});
