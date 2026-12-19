// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatBlock, ChatTurn, JobApprovalCard } from "../../types";
import { useStore } from "../../store";
import ChatMessage from "../ChatMessage";
import { schemaFields } from "../JobApprovalCard";
import { upsertToolCall } from "../useChatStream";

const tauriMocks = vi.hoisted(() => ({ bulkJobApprovalRespond: vi.fn() }));

vi.mock("../../api/tauri", () => ({
  bulkJobApprovalRespond: tauriMocks.bulkJobApprovalRespond,
  chatChangeRevert: vi.fn(),
  codeBridgeOpenFile: vi.fn(),
  fileOpen: vi.fn(),
  fileReadBytes: vi.fn(),
  isTauri: vi.fn(() => false),
}));

const card = (overrides: Partial<JobApprovalCard> = {}): JobApprovalCard => ({
  title: "Fill review speed",
  instruction: "Find the journal's review times on its own pages.",
  itemCount: 2_700,
  itemsSource: "elsevier-journals.elsevier_catalog_items",
  sampleItems: ["0306-2619", "0360-5442"],
  tools: ["WebSearch", "WebFetch"],
  sourcePolicy: "Only pages the publisher's robots.txt allows.",
  outputSchema: {
    type: "object",
    required: ["acceptanceDays"],
    properties: { acceptanceDays: { type: "integer" }, note: { type: "string" } },
  },
  sink: { file: "journals/review-speed.jsonl" },
  limits: { itemMaxIterations: 8, itemMaxSeconds: 300, concurrency: 2 },
  stop: { refusalsPerHost: 3, noProgressItems: 20 },
  model: null,
  digest: "00ab12cd34ef5678",
  ...overrides,
});

const approvalBlock = (value: JobApprovalCard, extra: Partial<Extract<ChatBlock, { kind: "tool" }>> = {}) => ({
  kind: "tool" as const,
  id: "job-1",
  name: "JobStart",
  input: "{}",
  ready: true,
  jobApproval: value,
  ...extra,
});

const renderTurn = (blocks: ChatBlock[], streaming = true) => {
  const turn: ChatTurn = { id: "assistant-job", role: "assistant", streaming, blocks };
  return render(
    <ChatMessage turn={turn} canRetry={false} onEdit={() => undefined} onRetry={() => undefined} onContinue={() => undefined} />,
  );
};

beforeEach(() => {
  useStore.setState({ language: "en" });
  tauriMocks.bulkJobApprovalRespond.mockReset();
  tauriMocks.bulkJobApprovalRespond.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
});

describe("bulk job confirmation card", () => {
  it("shows the items, tools, output, destination and stop rules, and answers with its digest", async () => {
    const user = userEvent.setup();
    renderTurn([approvalBlock(card())]);

    expect(screen.getByText("New bulk job")).toBeTruthy();
    expect(screen.getByText("2700 from elsevier-journals.elsevier_catalog_items")).toBeTruthy();
    expect(screen.getByText(/0306-2619 · 0360-5442 …/)).toBeTruthy();
    expect(screen.getByText("WebSearch, WebFetch")).toBeTruthy();
    expect(screen.getByText("Only pages the publisher's robots.txt allows.")).toBeTruthy();
    expect(screen.getByText("acceptanceDays (integer, required)")).toBeTruthy();
    expect(screen.getByText("Project file journals/review-speed.jsonl (one line per item)")).toBeTruthy();
    expect(screen.getByText(/a website refuses 3 times in a row/)).toBeTruthy();
    expect(screen.getByText("The executor model in Settings")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Start job" }));
    expect(tauriMocks.bulkJobApprovalRespond).toHaveBeenCalledWith("job-1", "00ab12cd34ef5678", true);
  });

  it("declines through the same command and keeps the card open when refused", async () => {
    const user = userEvent.setup();
    tauriMocks.bulkJobApprovalRespond.mockRejectedValueOnce("The job changed after this card was shown; nothing was started.");
    renderTurn([approvalBlock(card())]);
    await user.click(screen.getByRole("button", { name: "Start job" }));
    await waitFor(() => expect(screen.getByText(/nothing was started/)).toBeTruthy());
    await user.click(screen.getByRole("button", { name: "Don't start" }));
    expect(tauriMocks.bulkJobApprovalRespond).toHaveBeenLastCalledWith("job-1", "00ab12cd34ef5678", false);
  });

  it("shows the outcome once the call has finished and offers no buttons", () => {
    renderTurn([approvalBlock(card(), { output: JSON.stringify({ status: "started", jobId: "job-x" }) })], false);
    expect(screen.getByText("Started")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start job" })).toBeNull();
  });

  it("offers no buttons when Auto-approve started the job, and says so", () => {
    const { rerender } = renderTurn([approvalBlock(card({ autoApproved: true }))]);
    expect(screen.getByText("Starting automatically")).toBeTruthy();
    expect(screen.getByText(/in Auto-approve, so the job started without asking you/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start job" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Don't start" })).toBeNull();

    const turn: ChatTurn = {
      id: "assistant-job",
      role: "assistant",
      streaming: false,
      blocks: [approvalBlock(card({ autoApproved: true }), { output: JSON.stringify({ status: "started", approvedBy: "auto-approve" }) })],
    };
    rerender(<ChatMessage turn={turn} canRetry={false} onEdit={() => undefined} onRetry={() => undefined} onContinue={() => undefined} />);
    expect(screen.getByText("Started automatically")).toBeTruthy();
    expect(tauriMocks.bulkJobApprovalRespond).not.toHaveBeenCalled();
  });

  it("keeps the card when a later streamed copy of the call arrives without it", () => {
    const first = upsertToolCall([], { id: "job-1", name: "JobStart", input: "{}", ready: true, jobApproval: card() });
    const again = upsertToolCall(first, { id: "job-1", name: "JobStart", input: "{\"title\":\"x\"}" });
    const block = again[0];
    expect(block.kind === "tool" && block.jobApproval?.digest).toBe("00ab12cd34ef5678");
  });

  it("lists schema fields with their types and enums", () => {
    expect(schemaFields({ properties: { state: { enum: ["a", "b"] }, n: { type: ["integer", "null"] } }, required: ["state"] }, "required"))
      .toEqual(["state (a | b, required)", "n (integer | null)"]);
    expect(schemaFields(undefined, "required")).toEqual([]);
  });
});
