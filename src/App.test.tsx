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
  expect(screen.getByText("Thinking…")).toBeTruthy();
  await send("answer-token", "Build: ");
  await send("answer-token", "Luden");
  expect(screen.getByText("Build: Luden")).toBeTruthy();
  expect(screen.getByText("Writing…")).toBeTruthy();

  await update({ status: "done", style: "Tank", text: "Build: Luden, Void" });
  expect(screen.getByText("Build: Luden, Void")).toBeTruthy();
  expect(screen.queryByText("Writing…")).toBeNull();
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
  await click("Ask");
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
  });
  expect(screen.queryByText("Sorc")).toBeNull();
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
