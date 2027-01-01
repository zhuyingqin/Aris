// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ClusterApprovalCard } from "../../api/cluster";
import type { ChatBlock, ChatTurn } from "../../types";
import { useStore } from "../../store";
import ChatMessage from "../ChatMessage";
import { upsertToolCall } from "../useChatStream";

const clusterMocks = vi.hoisted(() => ({ clusterApprovalRespond: vi.fn() }));

vi.mock("../../api/cluster", () => ({
  CLUSTER_CHANGED_EVENT: "cluster-changed",
  clusterApprovalRespond: clusterMocks.clusterApprovalRespond,
  clusterBatchCancel: vi.fn(),
  clusterSnapshot: vi.fn(),
}));

vi.mock("../../api/tauri", () => ({
  chatChangeRevert: vi.fn(),
  codeBridgeOpenFile: vi.fn(),
  fileOpen: vi.fn(),
  fileReadBytes: vi.fn(),
  isTauri: vi.fn(() => false),
}));

const createCard = (overrides: Partial<ClusterApprovalCard> = {}): ClusterApprovalCard => ({
  title: "Seed sweep",
  mode: "sweep",
  shardCount: 6,
  sampleShards: ["seed=0", "seed=1", "seed=2"],
  command: "python train.py --seed {seed}",
  workingDirectory: "",
  nodes: [
    { name: "Workstation A", online: true, local: true, slots: 2 },
    { name: "Laptop B", online: false, local: false, slots: 4 },
  ],
  timeoutSecs: 1800,
  artifactGlobs: ["out/*.json"],
  sourceBytes: 3 * 1024 * 1024,
  sourceSha256: "abcdef0123456789abcdef",
  digest: "cafe0123beef4567",
  ...overrides,
});

const approvalBlock = (card: ClusterApprovalCard, extra: Partial<Extract<ChatBlock, { kind: "tool" }>> = {}) => ({
  kind: "tool" as const,
  id: "cluster-1",
  name: "cluster_run",
  input: "{}",
  ready: true,
  clusterApproval: card,
  ...extra,
});

const renderTurn = (blocks: ChatBlock[], streaming = true) => {
  const turn: ChatTurn = { id: "assistant-cluster", role: "assistant", streaming, blocks };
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
  clusterMocks.clusterApprovalRespond.mockReset();
  clusterMocks.clusterApprovalRespond.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
});

describe("multi-machine batch card", () => {
  it("shows shards, computers, upload and command, and answers with its digest", async () => {
    const user = userEvent.setup();
    renderTurn([approvalBlock(createCard())]);

    expect(screen.getByText("Multi-machine batch")).toBeTruthy();
    expect(screen.getByText("Waiting for your confirmation")).toBeTruthy();
    expect(screen.getByText("Parameter sweep, 6 shards")).toBeTruthy();
    expect(screen.getByText("seed=0 · seed=1 · seed=2 …")).toBeTruthy();
    expect(screen.getByText("python train.py --seed {seed}")).toBeTruthy();
    const machines = screen.getAllByRole("listitem").map((item) => item.textContent ?? "");
    expect(machines).toEqual(["This computer — 2 slots", "Laptop B — offline"]);
    expect(screen.getByText(/3\.0 MB \(SHA-256 abcdef012345\)/)).toBeTruthy();
    expect(screen.getByText("out/*.json")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Start batch" }));
    expect(clusterMocks.clusterApprovalRespond).toHaveBeenCalledWith("cluster-1", "cafe0123beef4567", true);
  });

  it("declines through the same command", async () => {
    const user = userEvent.setup();
    renderTurn([approvalBlock(createCard())]);
    await user.click(screen.getByRole("button", { name: "Don't start" }));
    expect(clusterMocks.clusterApprovalRespond).toHaveBeenCalledWith("cluster-1", "cafe0123beef4567", false);
  });

  it("keeps the card open and shows why when the answer is refused", async () => {
    const user = userEvent.setup();
    clusterMocks.clusterApprovalRespond.mockRejectedValueOnce("This card no longer matches the batch it asks about.");
    renderTurn([approvalBlock(createCard())]);
    await user.click(screen.getByRole("button", { name: "Start batch" }));
    await waitFor(() => expect(screen.getByText("This card no longer matches the batch it asks about.")).toBeTruthy());
    expect((screen.getByRole("button", { name: "Start batch" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("states what each shard needs and whether failures are rerun, only when the batch asked", () => {
    renderTurn([approvalBlock(createCard({
      requirements: { cpus: 4, memoryBytes: 16 * 1024 ** 3, gpus: 1, retries: 2 },
    }))]);
    expect(screen.getByText("Each shard needs")).toBeTruthy();
    expect(screen.getByText(/^4 CPUs · 16\.0 GB · 1 GPU$/)).toBeTruthy();
    expect(screen.getByText("rerun up to 2 times if it fails or times out")).toBeTruthy();
    cleanup();

    renderTurn([approvalBlock(createCard())]);
    expect(screen.queryByText("Each shard needs")).toBeNull();
  });

  it("describes a reproduction check by its replica count", () => {
    renderTurn([approvalBlock(createCard({ mode: "replicate", replicas: 2, shardCount: 2, sampleShards: [] }))]);
    expect(screen.getByText(/the same job once on each of 2 different computers/)).toBeTruthy();
  });

  it("offers no buttons in auto-approve and once the call has finished", () => {
    renderTurn([approvalBlock(createCard({ autoApproved: true }))]);
    expect(screen.getByText("Starting automatically")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start batch" })).toBeNull();
    cleanup();
    renderTurn([approvalBlock(createCard(), { output: JSON.stringify({ status: "started", batchId: "b-1" }) })], false);
    expect(screen.getByText("Started")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start batch" })).toBeNull();
  });

  it("is not answerable before the backend registers it or after the turn stopped", () => {
    renderTurn([approvalBlock(createCard(), { ready: false })]);
    expect(screen.getAllByText("Preparing").length).toBeGreaterThan(0);
    expect(screen.queryByRole("button", { name: "Start batch" })).toBeNull();
    cleanup();
    renderTurn([approvalBlock(createCard())], false);
    expect(screen.getByText("This request is no longer waiting for your confirmation.")).toBeTruthy();
  });

  it("keeps the card when a later streamed copy of the call arrives", () => {
    const card = createCard();
    const first = upsertToolCall([], { id: "cluster-1", name: "cluster_run", input: "{}", ready: true, clusterApproval: card });
    const second = upsertToolCall(first, { id: "cluster-1", name: "cluster_run", input: "{\"mode\":\"sweep\"}" });
    const block = second[0];
    expect(block.kind === "tool" && block.clusterApproval).toEqual(card);
  });
});
