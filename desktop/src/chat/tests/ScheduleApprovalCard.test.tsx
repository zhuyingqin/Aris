// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatBlock, ChatTurn, ScheduleApprovalCard, ScheduleApprovalTask } from "../../types";
import { useStore } from "../../store";
import ChatMessage from "../ChatMessage";
import { upsertToolCall } from "../useChatStream";

const tauriMocks = vi.hoisted(() => ({ chatScheduleApprovalRespond: vi.fn() }));

vi.mock("../../api/tauri", () => ({
  chatChangeRevert: vi.fn(),
  chatScheduleApprovalRespond: tauriMocks.chatScheduleApprovalRespond,
  codeBridgeOpenFile: vi.fn(),
  fileOpen: vi.fn(),
  fileReadBytes: vi.fn(),
  isTauri: vi.fn(() => false),
}));

// 2026-11-27 09:00 and 2026-11-28 09:00 in Shanghai.
const NINE_AM = ["1795741200000", "1795827600000"];

const task = (overrides: Partial<ScheduleApprovalTask> = {}): ScheduleApprovalTask => ({
  title: "Summarise new papers",
  prompt: "Summarise the papers added since yesterday.",
  status: "active",
  scheduleLabel: "Cron 0 9 * * * · Asia/Shanghai",
  trigger: "schedule",
  timeZone: "Asia/Shanghai",
  nextOccurrences: NINE_AM,
  target: "this_session",
  sessionId: "chat-1",
  projectId: "proj-1",
  missedPolicy: "run_latest",
  ...overrides,
});

const createCard = (overrides: Partial<ScheduleApprovalCard> = {}): ScheduleApprovalCard => ({
  action: "create",
  taskId: null,
  digest: "00ab12cd34ef5678",
  task: task(),
  approveOn: "desktop",
  ...overrides,
});

const approvalBlock = (card: ScheduleApprovalCard, extra: Partial<Extract<ChatBlock, { kind: "tool" }>> = {}) => ({
  kind: "tool" as const,
  id: "schedule-1",
  name: card.action === "create" ? "ScheduleCreate" : "ScheduleEdit",
  input: "{}",
  ready: true,
  scheduleApproval: card,
  ...extra,
});

const renderTurn = (blocks: ChatBlock[], streaming = true) => {
  const turn: ChatTurn = { id: "assistant-schedule", role: "assistant", streaming, blocks };
  return render(
    <ChatMessage
      turn={turn}
      canRetry={false}
      onEdit={() => undefined}
      onRetry={() => undefined}
      onContinue={() => undefined}
    />,
  );
};

beforeEach(() => {
  useStore.setState({ language: "en" });
  tauriMocks.chatScheduleApprovalRespond.mockReset();
  tauriMocks.chatScheduleApprovalRespond.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
});

describe("scheduled-task confirmation card", () => {
  it("shows the rule, next runs in the task's zone, target and prompt, and answers with its digest", async () => {
    const user = userEvent.setup();
    renderTurn([approvalBlock(createCard())]);

    expect(screen.getByText("New scheduled task")).toBeTruthy();
    expect(screen.getByText("Waiting for your confirmation")).toBeTruthy();
    expect(screen.getByText("Cron 0 9 * * * · Asia/Shanghai")).toBeTruthy();
    expect(screen.getByText("This conversation (each run continues it)")).toBeTruthy();
    expect(screen.getByText("Summarise the papers added since yesterday.")).toBeTruthy();
    const runs = screen.getAllByRole("listitem").map((item) => item.textContent ?? "");
    expect(runs).toHaveLength(2);
    expect(runs[0]).toMatch(/09:00/);
    expect(runs[0]).toMatch(/GMT\+8/);

    await user.click(screen.getByRole("button", { name: "Create" }));
    expect(tauriMocks.chatScheduleApprovalRespond).toHaveBeenCalledWith("schedule-1", "00ab12cd34ef5678", true);
  });

  it("declines through the same command", async () => {
    const user = userEvent.setup();
    renderTurn([approvalBlock(createCard())]);
    await user.click(screen.getByRole("button", { name: "Don't create" }));
    expect(tauriMocks.chatScheduleApprovalRespond).toHaveBeenCalledWith("schedule-1", "00ab12cd34ef5678", false);
  });

  it("keeps the card open and shows why when the answer is refused", async () => {
    const user = userEvent.setup();
    tauriMocks.chatScheduleApprovalRespond.mockRejectedValueOnce("This card no longer matches the change it asks about.");
    renderTurn([approvalBlock(createCard())]);
    await user.click(screen.getByRole("button", { name: "Create" }));
    await waitFor(() => expect(screen.getByText("This card no longer matches the change it asks about.")).toBeTruthy());
    expect((screen.getByRole("button", { name: "Create" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("shows what an update changes against the task as it is", () => {
    renderTurn([
      approvalBlock(
        createCard({
          action: "update",
          taskId: "task-1",
          before: task({ prompt: "Old instruction.", target: "new_once" }),
        }),
      ),
    ]);
    expect(screen.getByText("Change scheduled task")).toBeTruthy();
    expect(screen.getByText("Was: Old instruction.")).toBeTruthy();
    expect(screen.getByText(/Was: One new conversation/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Save changes" })).toBeTruthy();
  });

  it("says a paused task stays paused, names its project, and shows a moved first run and zone", () => {
    useStore.setState({ projects: [{ id: "proj-1", name: "Protein design", path: "D:/p", addedAt: 0, lastOpenedAt: 0 }] });
    renderTurn([
      approvalBlock(
        createCard({
          action: "update",
          taskId: "task-1",
          task: task({ status: "paused", scheduleLabel: "Every 2 hours", nextOccurrences: [] }),
          before: task({ status: "paused", scheduleLabel: "Every 2 hours", timeZone: "Europe/Berlin" }),
        }),
      ),
    ]);
    expect(screen.getByText(/Paused: it stays paused after saving/)).toBeTruthy();
    expect(screen.getByText("Every 2 hours · Asia/Shanghai")).toBeTruthy();
    expect(screen.getByText("Was: Every 2 hours · Europe/Berlin")).toBeTruthy();
    expect(screen.getByText(/Next run was:/)).toBeTruthy();
    expect(screen.getByText("Protein design")).toBeTruthy();
  });

  it("reports the outcome once the call finishes and offers no buttons", () => {
    renderTurn([
      approvalBlock(createCard(), { output: JSON.stringify({ status: "created", task: { id: "task-1" } }) }),
    ], false);
    expect(screen.getByText("Created")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Create" })).toBeNull();
  });

  it("is not answerable before the backend registers it or after the turn stopped", () => {
    renderTurn([approvalBlock(createCard(), { ready: false })]);
    // Header status and the body line both say so.
    expect(screen.getAllByText("Preparing").length).toBeGreaterThan(0);
    expect(screen.queryByRole("button", { name: "Create" })).toBeNull();
    cleanup();
    renderTurn([approvalBlock(createCard())], false);
    expect(screen.getByText("This request is no longer waiting for your confirmation.")).toBeTruthy();
  });

  it("keeps the card when a later streamed copy of the call arrives", () => {
    const card = createCard();
    const first = upsertToolCall([], { id: "schedule-1", name: "ScheduleCreate", input: "{}", ready: true, scheduleApproval: card });
    const second = upsertToolCall(first, { id: "schedule-1", name: "ScheduleCreate", input: "{\"prompt\":\"x\"}" });
    const block = second[0];
    expect(block.kind === "tool" && block.scheduleApproval).toEqual(card);
  });
});
