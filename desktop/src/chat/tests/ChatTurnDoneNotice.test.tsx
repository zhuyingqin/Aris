// @vitest-environment jsdom

import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatSession } from "../types";

const mocks = vi.hoisted(() => ({
  done: null as null | ((event: { sessionId: string; text: string; outcome?: string }) => void),
  error: null as null | ((event: { sessionId: string; message: string }) => void),
  chime: vi.fn(),
  system: vi.fn(),
  attention: vi.fn(() => Promise.resolve()),
}));

vi.mock("../../api/tauri", () => ({
  isTauri: () => true,
  onChatDone: vi.fn(async (handler: typeof mocks.done) => { mocks.done = handler; return () => { mocks.done = null; }; }),
  onChatError: vi.fn(async (handler: typeof mocks.error) => { mocks.error = handler; return () => { mocks.error = null; }; }),
}));

vi.mock("@tauri-apps/api/window", () => ({
  UserAttentionType: { Critical: 1, Informational: 2 },
  getCurrentWindow: () => ({ requestUserAttention: mocks.attention }),
}));

vi.mock("../turnDoneNotice", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../turnDoneNotice")>();
  return { ...actual, playTurnDoneChime: mocks.chime, postTurnDoneSystemNotice: mocks.system };
});

import ChatTurnDoneNotice from "../ChatTurnDoneNotice";
import { resetTurnDoneNoticePrefsCache, setTurnDoneNoticePrefs, turnDonePreview } from "../turnDoneNotice";

function session(id: string, title: string): ChatSession {
  return { id, projectId: "p", title, turns: [], draft: "", draftAttachments: [], pinned: false, createdAt: 0, updatedAt: 0 } as ChatSession;
}

const sessions = [session("s1", "文献综述"), session("s2", "实验计划")];

async function mount(props: Partial<Parameters<typeof ChatTurnDoneNotice>[0]> = {}) {
  const onOpen = vi.fn();
  render(<ChatTurnDoneNotice language="cn" sessions={sessions} currentId="s2" chatVisible onOpen={onOpen} {...props} />);
  await act(async () => { for (let i = 0; i < 5; i += 1) await Promise.resolve(); });
  return onOpen;
}

describe("ChatTurnDoneNotice", () => {
  beforeEach(() => {
    localStorage.clear();
    resetTurnDoneNoticePrefsCache();
    mocks.chime.mockClear();
    mocks.attention.mockClear();
    mocks.system.mockClear();
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  it("never signals success on a partial delivery", async () => {
    await mount();
    act(() => mocks.done?.({ sessionId: "s1", text: "Partial", outcome: "needs_continuation" }));
    expect(screen.getByText("任务已暂停，尚未完成")).toBeTruthy();
    expect(screen.queryByText("对话已完成")).toBeNull();
    expect(mocks.chime).not.toHaveBeenCalled();
  });

  it("chimes and shows a bubble that opens the finished chat", async () => {
    const onOpen = await mount();
    act(() => mocks.done?.({ sessionId: "s1", text: "## 结论\n已整理 **12 篇** 文献。" }));
    expect(mocks.chime).toHaveBeenCalledWith("done");
    expect(screen.getByText("对话已完成")).toBeTruthy();
    expect(screen.getByText("文献综述")).toBeTruthy();
    expect(screen.getByText("结论 已整理 12 篇 文献。")).toBeTruthy();
    fireEvent.click(screen.getByText("点击查看"));
    expect(onOpen).toHaveBeenCalledWith("s1");
    expect(screen.queryByText("对话已完成")).toBeNull();
  });

  it("skips the bubble for the chat being read but still chimes", async () => {
    await mount();
    act(() => mocks.done?.({ sessionId: "s2", text: "ok" }));
    expect(mocks.chime).toHaveBeenCalledTimes(1);
    expect(screen.queryByText("对话已完成")).toBeNull();
    expect(mocks.attention).not.toHaveBeenCalled();
  });

  it("flashes the taskbar when the window is in the background", async () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
    await mount();
    act(() => mocks.done?.({ sessionId: "s2", text: "ok" }));
    expect(mocks.attention).toHaveBeenCalledWith(2);
    expect(mocks.system).toHaveBeenCalledWith("对话已完成 · 实验计划", "ok");
    expect(screen.getByText("实验计划")).toBeTruthy();
  });

  it("keeps the notification center quiet in the foreground or when switched off", async () => {
    await mount();
    act(() => mocks.done?.({ sessionId: "s1", text: "ok" }));
    expect(mocks.system).not.toHaveBeenCalled();
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
    setTurnDoneNoticePrefs({ system: false });
    act(() => mocks.done?.({ sessionId: "s1", text: "ok" }));
    expect(mocks.system).not.toHaveBeenCalled();
    expect(mocks.attention).toHaveBeenCalled();
  });

  it("ignores internal sessions and the user's own Stop", async () => {
    await mount();
    act(() => mocks.done?.({ sessionId: "title-gen", text: "x" }));
    act(() => mocks.error?.({ sessionId: "s1", message: "Turn interrupted by user" }));
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("reports a failed turn", async () => {
    await mount();
    act(() => mocks.error?.({ sessionId: "s1", message: "provider returned 502" }));
    expect(mocks.chime).toHaveBeenCalledWith("error");
    expect(screen.getByText("对话出错结束")).toBeTruthy();
  });

  it("respects the switches and auto-dismisses", async () => {
    vi.useFakeTimers();
    setTurnDoneNoticePrefs({ sound: false });
    await mount();
    act(() => mocks.done?.({ sessionId: "s1", text: "done" }));
    expect(mocks.chime).not.toHaveBeenCalled();
    expect(screen.getByText("文献综述")).toBeTruthy();
    act(() => { vi.advanceTimersByTime(8100); });
    expect(screen.queryByText("文献综述")).toBeNull();
    setTurnDoneNoticePrefs({ bubble: false });
    act(() => mocks.done?.({ sessionId: "s1", text: "done" }));
    expect(screen.queryByText("文献综述")).toBeNull();
  });

  it("previews plain text", () => {
    expect(turnDonePreview("见 [论文](http://x) 和 `code`\n\n```py\nx\n```")).toBe("见 论文 和 code");
  });
});
