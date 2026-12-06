// @vitest-environment jsdom

import { describe, expect, it, vi } from "vitest";

vi.mock("../../api/tauri", () => ({ isTauri: () => false }));

import type { ChatBlock, ChatTurn } from "../../types";
import { interruptPendingTools, patchToolOwnerTurn } from "../model";
import { appendToolOutput, markToolStarted } from "../useChatStream";

const tool = (id: string, name: string, extra: Partial<Extract<ChatBlock, { kind: "tool" }>> = {}) => ({
  kind: "tool" as const,
  id,
  name,
  input: "{}",
  ...extra,
});

describe("tool start / queued state", () => {
  it("marks the started call and the not-yet-started siblings as waiting", () => {
    const blocks: ChatBlock[] = [
      tool("grep", "grep_search"),
      tool("glob", "glob_search"),
      tool("done", "read_file", { output: "ok" }),
    ];

    const next = markToolStarted(blocks, "grep");

    expect(next[0]).toMatchObject({ id: "grep", started: true, queued: false });
    expect(next[1]).toMatchObject({ id: "glob", queued: true });
    expect(next[1]).not.toHaveProperty("started");
    // A finished card is left alone.
    expect(next[2]).toBe(blocks[2]);
  });

  it("a queued call that starts stops being queued", () => {
    const queued = markToolStarted([tool("a", "grep_search"), tool("b", "glob_search")], "a");
    const next = markToolStarted(queued, "b");

    expect(next[1]).toMatchObject({ id: "b", started: true, queued: false });
    // The earlier call keeps running; it is not demoted to waiting.
    expect(next[0]).toMatchObject({ id: "a", started: true, queued: false });
  });

  it("ignores a start for a call this turn does not hold", () => {
    const blocks: ChatBlock[] = [tool("a", "grep_search")];
    expect(markToolStarted(blocks, "elsewhere")).toBe(blocks);
  });
});

describe("tool events land on the turn that owns the call", () => {
  const turns = (): ChatTurn[] => [
    { id: "u1", role: "user", blocks: [{ kind: "text", text: "first" }] },
    {
      id: "a1",
      role: "assistant",
      blocks: interruptPendingTools([tool("old-grep", "grep_search")]),
      stopped: true,
    },
    { id: "u2", role: "user", blocks: [{ kind: "text", text: "second" }] },
    { id: "a2", role: "assistant", blocks: [tool("new-grep", "grep_search")], streaming: true },
  ];

  it("a stopped turn's late result does not take over the next turn's card", () => {
    const next = patchToolOwnerTurn(turns(), "old-grep", (turn) => ({
      ...turn,
      blocks: appendToolOutput(turn.blocks, "old-grep", "grep_search", "interrupted", true),
    }));

    const latest = next[3].blocks[0];
    expect(latest).toMatchObject({ id: "new-grep" });
    expect(latest).not.toHaveProperty("output");
    // The old card stays as it was closed.
    expect(next[1].blocks[0]).toMatchObject({ id: "old-grep", interrupted: true, output: "" });
  });

  it("an unknown id still falls back to the last assistant turn", () => {
    const next = patchToolOwnerTurn(turns(), "new-grep", (turn) => ({
      ...turn,
      blocks: appendToolOutput(turn.blocks, "new-grep", "grep_search", "found", false),
    }));
    expect(next[3].blocks[0]).toMatchObject({ id: "new-grep", output: "found" });
  });
});

describe("interruptPendingTools", () => {
  it("closes only the calls that never returned", () => {
    const blocks: ChatBlock[] = [
      tool("ran", "read_file", { output: "text" }),
      tool("pending", "grep_search", { queued: true }),
      { kind: "text", text: "partial" },
    ];

    const next = interruptPendingTools(blocks);

    expect(next[0]).toBe(blocks[0]);
    expect(next[1]).toMatchObject({ id: "pending", output: "", interrupted: true, queued: false });
    expect(next[2]).toBe(blocks[2]);
  });

  it("returns the same array when nothing is pending", () => {
    const blocks: ChatBlock[] = [tool("ran", "read_file", { output: "text" })];
    expect(interruptPendingTools(blocks)).toBe(blocks);
  });
});
