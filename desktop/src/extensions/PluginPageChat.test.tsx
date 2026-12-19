// @vitest-environment jsdom
// A page's ties to the conversation: what it may ask, read and post, only as
// its panel declared and the user approved.
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as api from "../api/plugins";
import PluginPage from "./PluginPage";
import { publishChatSession, registerPluginAskHandler, type PluginChatSession } from "../chat/pluginChatBridge";

vi.mock("../api/plugins", async (original) => ({
  ...(await original<typeof import("../api/plugins")>()), pluginsUiPage: vi.fn(), pluginsUiStateGet: vi.fn(), pluginsUiStateUpdate: vi.fn(), pluginsUiRunTool: vi.fn(), pluginsUiCancelTool: vi.fn(), pluginsEventsPost: vi.fn(),
}));
vi.mock("../api/tauri", () => ({ openExternalUrl: vi.fn(), workTaskCreate: vi.fn(), workTaskCreateAndStart: vi.fn(), workTaskList: vi.fn(), onWorkTaskChanged: vi.fn() }));
vi.mock("../api/transport", async (original) => ({ ...(await original<typeof import("../api/transport")>()), hasNativeBackend: () => true }));
vi.mock("../chat/MarkdownContent", () => ({ default: ({ text }: { text: string }) => <div>{text}</div> }));

const base: api.ActiveUiPanel = {
  pluginName: "@somniq/team", packageDigest: "d1", id: "board", slot: "nav.page", order: 0, scope: "project",
  title: { en: "Team board", cn: "团队看板" }, page: "./page.html", widgets: [],
};
const channel = "chan-chan-chan-chan-chan";
const session = (projectPath: string, running = false): PluginChatSession => ({
  id: "s1", title: "Main", projectPath, running, plan: [{ content: "Run baseline", status: "in_progress" }], lastReply: "ok", turns: 2,
});

describe("PluginPageFrame chat ties", () => {
  const post = vi.fn();
  const pageWindow = { postMessage: post };
  const deliver = async (data: unknown) => {
    const event = new MessageEvent("message", { data });
    Object.defineProperty(event, "source", { value: pageWindow });
    await act(async () => { window.dispatchEvent(event); await Promise.resolve(); });
  };
  let id = 0;
  const call = async (method: string, args: Record<string, unknown> = {}, gesture = true) => {
    const mine = ++id;
    await deliver({ channel, type: "call", id: mine, method, args, gesture });
    await act(async () => { for (let i = 0; i < 4; i++) await Promise.resolve(); });
    return post.mock.calls.map(([message]) => message).find((message) => message.type === "result" && message.id === mine);
  };
  const mount = async (panel: api.ActiveUiPanel) => {
    render(<PluginPage panel={panel} projectPath="F:/project" language="en" onAction={vi.fn()} />);
    const shell = await screen.findByTitle("Team board") as HTMLIFrameElement;
    Object.defineProperty(shell, "contentWindow", { value: { 0: pageWindow } });
  };

  beforeEach(() => {
    vi.resetAllMocks();
    id = 0;
    vi.spyOn(crypto, "randomUUID").mockReturnValue(channel);
    vi.mocked(api.pluginsUiPage).mockResolvedValue({ html: "<h1>Board</h1>", path: "page.html", assets: {}, packageDigest: "d1" });
    vi.mocked(api.pluginsUiStateGet).mockResolvedValue({ revision: 0, todoLists: {}, notes: {}, data: {} });
    publishChatSession(null);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); publishChatSession(null); });

  it("refuses every conversation call the panel did not declare", async () => {
    await mount(base);
    for (const method of ["ask", "session", "notify"]) {
      expect(await call(method, { text: "hi" })).toMatchObject({ ok: false, error: expect.stringContaining("does not declare") });
    }
    expect(api.pluginsEventsPost).not.toHaveBeenCalled();
  });

  it("asks the conversation only after a click and returns the turn's reply", async () => {
    const handler = vi.fn().mockResolvedValue({ sessionId: "s1", status: "done", reply: "checked" });
    const stop = registerPluginAskHandler(handler);
    try {
      await mount({ ...base, chat: { ask: true } });
      expect(await call("ask", { text: "Check run-1" }, false)).toMatchObject({ ok: false, error: expect.stringContaining("click") });
      expect(await call("ask", { text: "x".repeat(4001) })).toMatchObject({ ok: false });
      expect(await call("ask", { text: "Check run-1" })).toMatchObject({ ok: true, value: { status: "done", reply: "checked" } });
      expect(handler).toHaveBeenCalledWith({ pluginName: "@somniq/team", panelId: "board", panelTitle: "Team board", projectPath: "F:/project", text: "Check run-1" });
    } finally {
      stop();
    }
    // With no conversation open there is nobody to ask.
    expect(await call("ask", { text: "again" })).toMatchObject({ ok: false, error: expect.stringContaining("No conversation") });
  });

  it("shows a session page only its own project's conversation, as it changes", async () => {
    publishChatSession(session("F:/project"));
    await mount({ ...base, chat: { session: true } });
    expect(await call("session", {}, false)).toMatchObject({ ok: true, value: { id: "s1", plan: [{ content: "Run baseline" }] } });
    post.mockClear();
    await act(async () => { publishChatSession(session("F:/project", true)); });
    expect(post).toHaveBeenCalledWith(expect.objectContaining({ type: "session", session: expect.objectContaining({ running: true }) }), "*");
    await act(async () => { publishChatSession(session("F:/other")); });
    expect(post).toHaveBeenLastCalledWith(expect.objectContaining({ type: "session", session: null }), "*");
    expect(await call("session", {}, false)).toMatchObject({ ok: true, value: null });
  });

  it("posts updates without a click, a few a minute", async () => {
    vi.mocked(api.pluginsEventsPost).mockResolvedValue({ id: "e", at: 1, plugin: "@somniq/team", panel: "board", source: "page", text: "done" });
    await mount({ ...base, chat: { events: true } });
    for (let i = 0; i < 6; i++) expect(await call("notify", { text: `update ${i}`, title: "run-1" }, false)).toMatchObject({ ok: true });
    expect(api.pluginsEventsPost).toHaveBeenLastCalledWith("F:/project", "@somniq/team", "board", "update 5", "run-1", null);
    expect(await call("notify", { text: "one more" }, false)).toMatchObject({ ok: false, error: expect.stringContaining("last minute") });
  });

  it("delivers the agent's events to this panel's page only", async () => {
    await mount(base);
    post.mockClear();
    const send = (detail: Partial<api.PluginPageEvent>) => act(async () => {
      window.dispatchEvent(new CustomEvent(api.PLUGIN_PAGE_EVENT, { detail: { projectPath: "F:/project", pluginName: "@somniq/team", panelId: "board", sessionId: "", name: "focus", data: { id: "run-1" }, ...detail } }));
    });
    await send({});
    await send({ panelId: "other" });
    await send({ projectPath: "F:/elsewhere" });
    expect(post.mock.calls.filter(([message]) => message.type === "event")).toEqual([[expect.objectContaining({ type: "event", name: "focus", data: { id: "run-1" } }), "*"]]);
  });

  it("uses separate in/out channels so page scripts cannot forge gesture calls, and strips projectPath from session", async () => {
    vi.spyOn(crypto, "randomUUID")
      .mockReturnValueOnce("out-0000-0000-0000-secret")
      .mockReturnValueOnce("in-0000-0000-0000-visible");
    publishChatSession(session("F:/project"));
    const handler = vi.fn().mockResolvedValue({ sessionId: "s1", status: "done", reply: "ok" });
    const stop = registerPluginAskHandler(handler);
    try {
      await mount({ ...base, chat: { ask: true, session: true } });
      // Forging a call with the host->page channel token must be ignored.
      await deliver({ channel: "in-0000-0000-0000-visible", type: "call", id: 99, method: "ask", args: { text: "forged" }, gesture: true });
      expect(handler).not.toHaveBeenCalled();
      // Legitimate call with outChannel succeeds, and replies carry inChannel (never outChannel).
      await deliver({ channel: "out-0000-0000-0000-secret", type: "call", id: 100, method: "session", args: {}, gesture: false });
      await act(async () => { for (let i = 0; i < 4; i++) await Promise.resolve(); });
      const reply = post.mock.calls.map(([message]) => message).find((message) => message.type === "result" && message.id === 100);
      expect(reply).toMatchObject({ channel: "in-0000-0000-0000-visible", ok: true, value: { id: "s1" } });
      expect(reply.value).not.toHaveProperty("projectPath");
    } finally {
      stop();
    }
  });
});
