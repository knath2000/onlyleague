import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { AiState, ReviewState } from "./lib/ipc";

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

const LAST: NonNullable<ReviewState["last"]> = {
  id: "NA1_7",
  champion: "Ahri",
  role: "MID",
  opponent: "Zed",
  won: false,
  kills: 2,
  deaths: 3,
  assists: 4,
  cs: 180,
  duration: 1700,
  moments: [{ at: 492, good: false, text: "You died alone to 2 enemies." }],
  comparisons: [{ label: "Deaths", value: 3, average: 2.1, games: 9 }],
};

const REVIEW: ReviewState = {
  hasKey: true,
  hasAccount: true,
  loading: false,
  loaded: 0,
  error: null,
  last: LAST,
  games: 20,
  early: false,
  habits: [
    { kind: "deathsInLane", title: "Died early", goal: "Die less", count: 11, games: 20 },
  ],
  focus: null,
};

const send = (name: string, payload: unknown) =>
  act(async () => backend.listeners.get(name)?.({ payload }));
const click = (name: string) =>
  act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });
const count = (command: string) =>
  backend.calls.filter(([name]) => name === command).length;

async function open(review: Partial<ReviewState> = {}, conversation: Partial<AiState> = {}) {
  Object.assign(backend.replies, {
    get_settings: null,
    get_app_info: { name: "OnlyLeague", version: "1", platform: "macos" },
    get_state: null,
    get_conversation: { ...IDLE, ...conversation },
    open_review: { ...REVIEW, ...review },
  });
  await act(async () => {
    render(<App />);
  });
  await click("Review");
}

beforeEach(() => {
  backend.calls.length = 0;
  backend.replies = {};
});
afterEach(cleanup);

test("opening the tab shows the game and asks for one review", async () => {
  await open();
  expect(screen.getByText("8:12")).toBeTruthy();
  expect(screen.getByText("You died alone to 2 enemies.")).toBeTruthy();
  expect(screen.getByText("11 of 20")).toBeTruthy();
  expect(screen.getByRole("heading", { name: "Habits" })).toBeTruthy();
  expect(count("request_review")).toBe(1);

  const running = { ...IDLE, status: "streaming", matchId: "NA1_7" };
  await send("review-conversation-changed", running);
  await send("review-answer-token", "You were ");
  await send("review-answer-token", "caught out.");
  // The review comes right after the game, before the habits.
  const answer = screen.getByText("You were caught out.");
  const habits = screen.getByRole("heading", { name: "Habits" });
  expect(answer.compareDocumentPosition(habits)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  await click("Stop");
  expect(backend.calls[backend.calls.length - 1]).toEqual(["cancel_ai", { target: "review" }]);
  expect(count("request_review")).toBe(1);
});

test("the review waits until the games are loaded", async () => {
  await open({ loading: true, last: null, games: 0, habits: [] });
  expect(count("request_review")).toBe(0);
  await send("review-changed", { ...REVIEW, loading: true, loaded: 3 });
  expect(screen.getByText("Loading your ranked games… 3 new")).toBeTruthy();
  expect(count("request_review")).toBe(0);
  await send("review-changed", REVIEW);
  expect(count("request_review")).toBe(1);
});

test("a game that ends while the tab is open costs nothing until it is asked for", async () => {
  await open({}, { status: "done", matchId: "NA1_7", text: "Old review" });
  expect(screen.getByText("Old review")).toBeTruthy();
  expect(count("request_review")).toBe(0);

  await send("review-changed", { ...REVIEW, last: { ...LAST, id: "NA1_8" } });
  expect(screen.queryByText("Old review")).toBeNull();
  expect(count("request_review")).toBe(0);
  await click("Review this game");
  expect(count("request_review")).toBe(1);
});

test("a review that cannot start says why and can be asked for again", async () => {
  backend.replies.request_review = new Error("OpenRouter is not connected.");
  await open();
  expect(screen.getByText("OpenRouter is not connected.")).toBeTruthy();
  await click("Review this game");
  expect(count("request_review")).toBe(2);
});

test("questions and their retries go to the review, not the build", async () => {
  const done = { status: "done", matchId: "NA1_7", text: "The review" } as const;
  await open({}, done);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: " why? " } });
  await click("Send");
  const request = ["ask_about_review", { question: "why?" }];
  expect(backend.calls[backend.calls.length - 1]).toEqual(request);

  await send("review-conversation-changed", {
    ...IDLE,
    ...done,
    status: "error",
    error: "offline",
    failedQuestion: "why?",
  });
  await click("Retry");
  expect(backend.calls[backend.calls.length - 1]).toEqual(request);
});

test("without a key the tab leads to Settings and asks nothing", async () => {
  await open({ hasKey: false, last: null, games: 0, habits: [] });
  expect(screen.getByRole("button", { name: "Open Settings" })).toBeTruthy();
  expect(count("request_review")).toBe(0);
});

test("few games are early signs, and a goal can be chosen and dropped", async () => {
  await open({ early: true, games: 6 });
  expect(screen.getByRole("heading", { name: "Early signs" })).toBeTruthy();

  const focus = { kind: "deathsInLane", goal: "Die less", results: [] };
  backend.replies.set_focus = { ...REVIEW, focus };
  await click("Focus on: Die less");
  expect(backend.calls[backend.calls.length - 1]).toEqual([
    "set_focus",
    { kind: "deathsInLane" },
  ]);
  expect(screen.getByText("Checked after your next ranked game.")).toBeTruthy();

  const results = [
    { id: "1", champion: "Ahri", met: false },
    { id: "2", champion: "Zed", met: true },
  ];
  await send("review-changed", { ...REVIEW, focus: { ...focus, results } });
  expect(screen.getByText("Met in your last game (Zed) · 1 of 2 met")).toBeTruthy();

  backend.replies.set_focus = REVIEW;
  await click("Stop");
  expect(backend.calls[backend.calls.length - 1]).toEqual(["set_focus", { kind: null }]);
  expect(screen.queryByText("Die less")).toBeNull();
});
