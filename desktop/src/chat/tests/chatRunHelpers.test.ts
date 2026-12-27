// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatTurn } from "../../types";
import {
  completedAssistantBlocks,
  contextForRetry,
  continueStoppedPrompt,
  needsBackendContextReset,
  outgoingMessage,
  visibleTurnError,
} from "../chatRunHelpers";

const apiMocks = vi.hoisted(() => ({
  fileRead: vi.fn(),
  fileReadBytes: vi.fn(),
}));

vi.mock("../../api/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api/tauri")>()),
  ...apiMocks,
}));

beforeEach(() => {
  apiMocks.fileRead.mockReset();
  apiMocks.fileReadBytes.mockReset();
});

describe("chatRunHelpers", () => {
  it.each(["runs.CSV", "papers.json", "报告.DOCX", "答辩.pptx", "scan.PDF"])("sends only the persisted attachment path for %s", async (name) => {
    const file = { id: "table", kind: "file" as const, name, path: `.somniq/uploads/${name}` };
    const request = await outgoingMessage("统计", [file]);
    expect(request.text).toBe(`统计\n\n[Attached file: ${file.path}]`);
    expect(apiMocks.fileRead).not.toHaveBeenCalled();
    for (const path of [undefined, file.path]) {
      const inline = await outgoingMessage("统计", [{ ...file, path, content: "unsaved cells" }]);
      expect(inline.text).toContain("unsaved cells");
    }
  });

  it("does not claim a failed image was attached", async () => {
    apiMocks.fileReadBytes.mockRejectedValue(new Error("missing"));
    const request = await outgoingMessage("", [{ id: "a", kind: "image", name: "a.png", path: "a.png" }]);
    expect(request.images).toEqual([]);
    expect(request.text).not.toContain("included directly");
    expect(request.text).toContain("could not be loaded");
  });

  it("preserves previews for other text attachments", async () => {
    apiMocks.fileRead.mockResolvedValue("methods");
    const request = await outgoingMessage("", [{ id: "a", kind: "file", name: "a.md", path: "a.md" }]);
    expect(request.text).toContain("methods");
    expect(apiMocks.fileRead).toHaveBeenCalledWith("a.md", 500);
  });

  it("passes an uploaded image directly and exposes its exact tool path without inviting search", async () => {
    apiMocks.fileReadBytes.mockResolvedValue(Uint8Array.from([102, 97, 107, 101]).buffer);
    const message = await outgoingMessage("What is shown?", [{
      id: "image-1",
      kind: "image",
      name: "shot.png",
      path: ".somniq/uploads/456-shot.png",
      mimeType: "image/png",
    }]);

    expect(apiMocks.fileReadBytes).toHaveBeenCalledWith(".somniq/uploads/456-shot.png");
    expect(message.images).toEqual([{
      name: "shot.png",
      mimeType: "image/png",
      data: "data:image/png;base64,ZmFrZQ==",
    }]);
    expect(message.text).toContain("local path: .somniq/uploads/456-shot.png");
    expect(message.text).toContain("included directly in this message");
    expect(message.text).toContain("instead of searching the workspace");
  });

  it("rebuilds stopped assistant turns into backend context with tool activity", async () => {
    const messages = await contextForRetry([
      { id: "user-1", role: "user", blocks: [{ kind: "text", text: "Read README" }] },
      {
        id: "assistant-1",
        role: "assistant",
        stopped: true,
        blocks: [
          { kind: "text", text: "I checked the file." },
          { kind: "tool", id: "tool-1", name: "read_file", input: "{\"path\":\"README.md\"}", output: "README body" },
        ],
      },
    ]);

    expect(messages).toEqual([
      { role: "user", text: "Read README", images: [] },
      {
        role: "assistant",
        text: "I checked the file.",
        toolCalls: [{ id: "tool-1", name: "read_file", input: "{\"path\":\"README.md\"}" }],
      },
      {
        role: "tool",
        toolResults: [{ toolUseId: "tool-1", toolName: "read_file", output: "README body", isError: false }],
      },
    ]);
  });

  it("rebuilds completed assistant turns with their tool activity, not text alone", async () => {
    const messages = await contextForRetry([
      { id: "user-1", role: "user", blocks: [{ kind: "text", text: "Read README" }] },
      {
        id: "assistant-1",
        role: "assistant",
        blocks: [
          { kind: "text", text: "I checked the file." },
          { kind: "tool", id: "tool-1", name: "read_file", input: "{\"path\":\"README.md\"}", output: "README body" },
        ],
      },
    ]);

    expect(messages).toEqual([
      { role: "user", text: "Read README", images: [] },
      {
        role: "assistant",
        text: "I checked the file.",
        toolCalls: [{ id: "tool-1", name: "read_file", input: "{\"path\":\"README.md\"}" }],
      },
      {
        role: "tool",
        toolResults: [{ toolUseId: "tool-1", toolName: "read_file", output: "README body", isError: false }],
      },
    ]);
    expect(JSON.stringify(messages)).not.toContain("[Tool call:");
  });

  it("keeps persisted failed-turn context but drops in-flight turns", async () => {
    const messages = await contextForRetry([
      { id: "user-1", role: "user", blocks: [{ kind: "text", text: "Do it" }] },
      { id: "a-streaming", role: "assistant", streaming: true, blocks: [{ kind: "text", text: "partial" }] },
      {
        id: "a-error",
        role: "assistant",
        error: "boom",
        blocks: [
          { kind: "text", text: "failed partial answer" },
          {
            kind: "tool",
            id: "tool-failed",
            name: "read_file",
            input: "{\"path\":\"missing.md\"}",
            output: "read_file failed with stale context",
            isError: true,
          },
        ],
      },
    ]);

    expect(messages).toEqual([
      { role: "user", text: "Do it", images: [] },
      {
        role: "assistant",
        text: "failed partial answer",
        toolCalls: [{ id: "tool-failed", name: "read_file", input: "{\"path\":\"missing.md\"}" }],
      },
      {
        role: "tool",
        toolResults: [{
          toolUseId: "tool-failed",
          toolName: "read_file",
          output: "read_file failed with stale context",
          isError: true,
        }],
      },
    ]);
  });

  it("continue prompt points at the rebuilt context without embedding the partial", () => {
    const prompt = continueStoppedPrompt();

    expect(prompt).toContain("Continue from where the previous turn left off.");
    expect(prompt).toContain("already in the conversation above");
    expect(prompt).toContain("Do not repeat");
    // No partial text is embedded (and therefore never truncated at 12k).
    expect(prompt).not.toContain("Partial stopped response:");
  });

  it("requires backend context reset when rerunning from an earlier turn", () => {
    const current: ChatTurn[] = [
      { id: "u1", role: "user", blocks: [{ kind: "text", text: "first" }] },
      { id: "a1", role: "assistant", blocks: [{ kind: "text", text: "answer one" }] },
      { id: "u2", role: "user", blocks: [{ kind: "text", text: "second" }] },
      { id: "a2", role: "assistant", blocks: [{ kind: "text", text: "answer two" }] },
    ];

    expect(needsBackendContextReset(current, current)).toBe(false);
    expect(needsBackendContextReset(current, current.slice(0, 2))).toBe(true);
    expect(needsBackendContextReset(current, [
      current[0],
      { id: "different", role: "assistant", blocks: [{ kind: "text", text: "rewritten" }] },
      current[2],
      current[3],
    ])).toBe(true);
    expect(needsBackendContextReset(current, current, true)).toBe(true);
    expect(needsBackendContextReset(
      [
        current[0],
        { ...current[1], stopped: true },
      ],
      [
        current[0],
        { ...current[1], stopped: true },
      ],
    )).toBe(false);
    expect(needsBackendContextReset(
      [
        current[0],
        { ...current[1], error: "provider failed" },
      ],
      [
        current[0],
        { ...current[1], error: "provider failed" },
      ],
    )).toBe(false);
  });

  it("hides expected cancel errors but preserves real failures after stop", () => {
    expect(visibleTurnError("interrupted by user", true)).toBeUndefined();
    expect(visibleTurnError("MCP request interrupted by user", true)).toBeUndefined();
    expect(visibleTurnError("provider stream error after partial output", true))
      .toBe("provider stream error after partial output");
    expect(visibleTurnError("provider stream error", false)).toBe("provider stream error");
    expect(visibleTurnError("", false)).toBe("Response stopped unexpectedly before completion.");
    expect(visibleTurnError("", true)).toBeUndefined();
  });

  it("replaces superseded prose but preserves the tool timeline", () => {
    const blocks = completedAssistantBlocks({ id: "a", role: "assistant", blocks: [
      { kind: "text", text: "First draft" }, { kind: "notice", message: "paused" },
      { kind: "text", text: "Second draft" },
    ] }, "Final answer");
    expect(blocks).toEqual([{ kind: "notice", message: "paused" }, { kind: "text", text: "Final answer" }]);
  });

  it("promotes thinking-only completed output to visible text", () => {
    const blocks = completedAssistantBlocks({
      id: "assistant-thinking-only",
      role: "assistant",
      streaming: true,
      blocks: [{ kind: "thinking", thinking: "Final answer was streamed as reasoning_content." }],
    }, "");

    expect(blocks).toEqual([
      { kind: "text", text: "Final answer was streamed as reasoning_content." },
    ]);
  });

  it("keeps a real final reply visible after streamed thinking", () => {
    const blocks = completedAssistantBlocks({
      id: "assistant-thinking-reply",
      role: "assistant",
      streaming: true,
      blocks: [{ kind: "thinking", thinking: "private reasoning" }],
    }, "Visible final answer.");

    expect(blocks).toEqual([
      { kind: "thinking", thinking: "private reasoning" },
      { kind: "text", text: "Visible final answer." },
    ]);
  });
});
