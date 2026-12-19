// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { BulkJob, BulkJobItem } from "../types";
import BulkJobs from "./BulkJobs";

const mocks = vi.hoisted(() => ({
  bulkJobsList: vi.fn(),
  bulkJobItems: vi.fn(),
  bulkJobControl: vi.fn(),
  onBulkJobsChanged: vi.fn(),
  confirmDialog: vi.fn(),
}));

vi.mock("../api/tauri", () => ({
  bulkJobsList: mocks.bulkJobsList,
  bulkJobItems: mocks.bulkJobItems,
  bulkJobControl: mocks.bulkJobControl,
  onBulkJobsChanged: mocks.onBulkJobsChanged,
}));
vi.mock("../ui/appDialog", () => ({ confirmDialog: mocks.confirmDialog }));

const job = (overrides: Partial<BulkJob> = {}): BulkJob => ({
  id: "job-1",
  sessionId: "chat-1",
  spec: {
    title: "Fill review speed",
    instruction: "Find review times.",
    tools: ["WebSearch"],
    sink: { file: "journals/speed.jsonl" },
    limits: { itemMaxIterations: 8, itemMaxSeconds: 300, concurrency: 2 },
    stop: { refusalsPerHost: 3, noProgressItems: 20 },
  },
  state: { state: "paused", reason: { kind: "refused", host: "www.sciencedirect.com" } },
  runSeq: 2,
  createdAt: 1,
  updatedAt: 2,
  counts: { total: 10, todo: 3, running: 0, done: 4, empty: 1, failed: 0, refused: 2, skipped: 0 },
  usage: { inputTokens: 900, outputTokens: 100, modelCalls: 7, runningSecs: 30 },
  ...overrides,
});

const item = (key: string, overrides: Partial<BulkJobItem> = {}): BulkJobItem => ({
  key,
  ordinal: 0,
  data: {},
  status: "done",
  attempts: 1,
  result: { acceptanceDays: 127 },
  updatedAt: 1,
  ...overrides,
});

const renderJobs = (showCanceled = false) =>
  render(<BulkJobs projectId="proj-1" language="en" showCanceled={showCanceled} onError={() => undefined} />);

beforeEach(() => {
  for (const mock of Object.values(mocks)) mock.mockReset();
  mocks.onBulkJobsChanged.mockResolvedValue(() => undefined);
  mocks.bulkJobsList.mockResolvedValue([job()]);
  mocks.bulkJobItems.mockResolvedValue([]);
  mocks.bulkJobControl.mockResolvedValue(job({ state: { state: "running" } }));
});

afterEach(() => {
  cleanup();
});

describe("bulk jobs on the To-dos page", () => {
  it("shows progress by outcome and why a refused job paused", async () => {
    renderJobs();
    expect(await screen.findByText("Fill review speed")).toBeTruthy();
    expect(screen.getByText("Paused")).toBeTruthy();
    expect(screen.getByText(/www.sciencedirect.com refused access repeatedly/)).toBeTruthy();
    expect(screen.getByText("Done 4")).toBeTruthy();
    expect(screen.getByText("Refused 2")).toBeTruthy();
    expect(screen.getByText("10 items")).toBeTruthy();
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("7");
    expect(screen.getByText("7 model calls · 1,000 tokens")).toBeTruthy();
  });

  it("asks before resuming a job a website refused, and does nothing on no", async () => {
    mocks.confirmDialog.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    renderJobs();
    fireEvent.click(await screen.findByRole("button", { name: "Resume" }));
    await waitFor(() => expect(mocks.confirmDialog).toHaveBeenCalledTimes(1));
    expect(mocks.confirmDialog.mock.calls[0][0].message).toMatch(/www.sciencedirect.com refused this job's requests/);
    expect(mocks.bulkJobControl).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Resume" }));
    await waitFor(() => expect(mocks.bulkJobControl).toHaveBeenCalledWith("job-1", "resume"));
  });

  it("pauses a running job without asking and offers retry only when items failed", async () => {
    mocks.bulkJobsList.mockResolvedValue([
      job({ state: { state: "running" }, counts: { total: 4, todo: 1, running: 1, done: 1, empty: 0, failed: 1, refused: 0, skipped: 0 } }),
    ]);
    renderJobs();
    fireEvent.click(await screen.findByRole("button", { name: "Pause" }));
    await waitFor(() => expect(mocks.bulkJobControl).toHaveBeenCalledWith("job-1", "pause"));
    expect(mocks.confirmDialog).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Retry 1 failed" }));
    await waitFor(() => expect(mocks.bulkJobControl).toHaveBeenCalledWith("job-1", "retry_failed"));
  });

  it("lists items with their results and filters by status", async () => {
    mocks.bulkJobItems.mockImplementation(async (_id: string, status: string | null) =>
      status === "refused"
        ? [item("0360-5442", { status: "refused", result: undefined, host: "www.sciencedirect.com", reason: "403" })]
        : [item("0306-2619")],
    );
    renderJobs();
    fireEvent.click(await screen.findByRole("button", { name: "Show items" }));
    expect(await screen.findByText("0306-2619")).toBeTruthy();
    expect(screen.getByText("{\"acceptanceDays\":127}")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /^Refused/ }));
    expect(await screen.findByText("www.sciencedirect.com: 403")).toBeTruthy();
    expect(mocks.bulkJobItems).toHaveBeenLastCalledWith("job-1", "refused", 0, 100);
  });

  it("hides cancelled jobs unless asked and shows nothing without jobs", async () => {
    mocks.bulkJobsList.mockResolvedValue([job({ state: { state: "canceled" } })]);
    const { container, unmount } = renderJobs();
    await waitFor(() => expect(mocks.bulkJobsList).toHaveBeenCalled());
    expect(container.querySelector(".bulk-jobs")).toBeNull();
    unmount();
    renderJobs(true);
    expect(await screen.findByText("Cancelled")).toBeTruthy();
  });
});
