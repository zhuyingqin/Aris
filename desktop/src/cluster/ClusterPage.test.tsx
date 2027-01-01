// @vitest-environment jsdom

import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ClusterBatch, ClusterShard, ClusterSnapshot } from "../api/cluster";
import { useStore } from "../store";
import ClusterPage, { workloadText } from "./ClusterPage";

const mocks = vi.hoisted(() => ({
  clusterSnapshot: vi.fn(),
  clusterBatchCancel: vi.fn(),
  computePeerConnect: vi.fn(),
  computeReadLog: vi.fn(),
  computeResources: vi.fn(),
}));

vi.mock("../api/cluster", () => ({
  CLUSTER_CHANGED_EVENT: "cluster-changed",
  clusterSnapshot: mocks.clusterSnapshot,
  clusterBatchCancel: mocks.clusterBatchCancel,
  clusterApprovalRespond: vi.fn(),
  computeResources: mocks.computeResources,
}));

vi.mock("../api/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api/tauri")>()),
  computePeerConnect: mocks.computePeerConnect,
  computeReadLog: mocks.computeReadLog,
  onComputePeerEvent: vi.fn(() => Promise.resolve(() => undefined)),
}));

vi.mock("../api/transport", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api/transport")>()),
  hasNativeBackend: () => true,
  listen: vi.fn(() => Promise.resolve(() => undefined)),
}));

const NOW = Date.now();

const shard = (index: number, label: string, overrides: Partial<ClusterShard> = {}): ClusterShard => ({
  spec: { index, label, params: {} },
  state: "queued",
  runSeq: 0,
  reassignments: 0,
  attempts: [],
  ...overrides,
});

const attempt = (jobId: string, nodeId: string, nodeName: string, status: string, result?: Record<string, unknown>) => ({
  runSeq: 1,
  jobId,
  nodeId,
  nodeName,
  startedAtUnixMs: NOW - 30_000,
  status: status as never,
  finishedAtUnixMs: status === "running" ? null : NOW - 1000,
  result: result ?? null,
});

const sweep: ClusterBatch = {
  id: "batch-sweep",
  projectId: "p",
  createdAtUnixMs: NOW - 120_000,
  updatedAtUnixMs: NOW,
  spec: {
    displayName: "Seed sweep",
    mode: "sweep",
    replicas: 0,
    artifactGlobs: ["out/*.json"],
    workload: { kind: "python", entrypoint: "train.py", args: ["--seed", "{seed}"] },
    limits: { timeoutSecs: 1800 },
  },
  source: { sha256: "abc", sizeBytes: 3 * 1024 * 1024, bundlePath: "x" },
  status: "running",
  sessionId: "chat-7",
  shards: [
    shard(0, "seed=0", { state: "succeeded", attempts: [attempt("job-0", "peer-a", "Workstation", "succeeded", { exitCode: 0, durationMs: 41_000, metrics: { acc: 0.91 } })] }),
    shard(1, "seed=1", { state: "failed", attempts: [attempt("job-1", "local", "Desk", "failed", { exitCode: 1, durationMs: 8000 })] }),
    shard(2, "seed=2", { state: "running", reassignments: 1, attempts: [attempt("job-2", "peer-a", "Workstation", "running")] }),
    shard(3, "seed=3"),
  ],
};

const replicate: ClusterBatch = {
  ...sweep,
  id: "batch-rep",
  createdAtUnixMs: NOW - 86_400_000,
  status: "completed",
  sessionId: null,
  spec: { ...sweep.spec, displayName: "Baseline reproduction", mode: "replicate", replicas: 2 },
  shards: [
    shard(0, "replica 1", { state: "succeeded", attempts: [attempt("job-r1", "local", "Desk", "succeeded", { exitCode: 0, durationMs: 50_000 })] }),
    shard(1, "replica 2", { state: "succeeded", attempts: [attempt("job-r2", "peer-a", "Workstation", "succeeded", { exitCode: 0, durationMs: 30_000 })] }),
  ],
};

const snapshot = (overrides: Partial<ClusterSnapshot> = {}): ClusterSnapshot => ({
  enabled: true,
  nodes: [
    { nodeId: "local", name: "Desk", online: true, local: true, parallelLimit: 4, running: 1, freeSlots: 3, logicalCpus: 16, platform: "windows", transport: null, coolingDown: false },
    { nodeId: "peer-a", name: "Workstation", online: true, local: false, parallelLimit: 6, running: 1, freeSlots: 5, logicalCpus: 32, platform: "linux", transport: "tcp_relay", coolingDown: false },
    { nodeId: "peer-b", name: "Home PC", online: false, local: false, parallelLimit: 2, running: 0, freeSlots: 0, logicalCpus: null, platform: null, transport: null, coolingDown: false },
  ],
  batches: [replicate, sweep],
  summaries: {
    "batch-rep": {
      batchId: "batch-rep",
      status: "completed",
      counts: { succeeded: 2 },
      shards: [
        { index: 0, label: "replica 1", state: "succeeded", nodeName: "Desk", attempts: 1, exitCode: 0, durationMs: 50_000, metrics: { acc: 0.9 }, artifacts: {} },
        { index: 1, label: "replica 2", state: "succeeded", nodeName: "Workstation", attempts: 1, exitCode: 0, durationMs: 30_000, metrics: { acc: 0.7 }, artifacts: {} },
      ],
      replication: { verdict: "diverged", comparedReplicas: 2, differences: ["metric acc: 0.9 vs 0.7"], environments: [], environmentsDiffer: true },
    },
  },
  ...overrides,
});

beforeEach(() => {
  useStore.setState({ language: "en" });
  for (const mock of Object.values(mocks)) mock.mockReset();
  mocks.clusterSnapshot.mockResolvedValue(snapshot());
  mocks.clusterBatchCancel.mockResolvedValue(undefined);
  mocks.computePeerConnect.mockResolvedValue(undefined);
  mocks.computeReadLog.mockResolvedValue({ text: "line 1\nRuntimeError: boom\n", nextOffset: 30 });
  mocks.computeResources.mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
});

describe("multi-machine page", () => {
  it("shows the pool with slots, transport and offline computers that can be connected", async () => {
    const user = userEvent.setup();
    render(<ClusterPage language="en" />);

    expect(await screen.findByText("2 online · 8/10 slots free")).toBeTruthy();
    const workstation = screen.getByRole("article", { name: "Workstation" });
    expect(within(workstation).getByText("linux · 32 threads · relay")).toBeTruthy();
    // Running shards are listed on the machine that runs them.
    expect(within(workstation).getByText(/seed=2/)).toBeTruthy();
    expect(within(screen.getByRole("article", { name: "This computer" })).getByText("coordinator")).toBeTruthy();

    await user.click(within(screen.getByRole("article", { name: "Home PC" })).getByRole("button", { name: "Connect" }));
    expect(mocks.computePeerConnect).toHaveBeenCalledWith("peer-b");
  });

  it("lists running batches first and opens on the first failed shard with its stderr tail", async () => {
    render(<ClusterPage language="en" />);

    const list = await screen.findByRole("navigation", { name: "Batches" });
    const items = within(list).getAllByRole("button").map((item) => item.textContent ?? "");
    expect(items[0]).toMatch(/Seed sweep/);
    expect(items[1]).toMatch(/Baseline reproduction/);

    const detail = screen.getByRole("region", { name: "Seed sweep" });
    expect(within(detail).getByText("python train.py --seed {seed}")).toBeTruthy();
    expect(within(detail).getByText(/Snapshot 3\.0 MB · each shard ≤ 30 min · brings back out\/\*\.json/)).toBeTruthy();
    expect(within(detail).getByText("1 moved")).toBeTruthy();

    await waitFor(() => expect(mocks.computeReadLog).toHaveBeenCalledWith("job-1", "stderr", 0, 1024 * 1024));
    expect(await within(detail).findByText(/RuntimeError: boom/)).toBeTruthy();
  });

  it("switches shards and log streams", async () => {
    const user = userEvent.setup();
    render(<ClusterPage language="en" />);
    const detail = await screen.findByRole("region", { name: "Seed sweep" });

    await user.click(within(detail).getByRole("button", { name: /^seed=0/ }));
    await waitFor(() => expect(mocks.computeReadLog).toHaveBeenCalledWith("job-0", "stdout", 0, 1024 * 1024));
    expect(within(detail).getByText("acc")).toBeTruthy();

    await user.click(within(detail).getByRole("button", { name: "stderr" }));
    await waitFor(() => expect(mocks.computeReadLog).toHaveBeenCalledWith("job-0", "stderr", 0, 1024 * 1024));
  });

  it("cancels a running batch and opens the conversation that started it", async () => {
    const user = userEvent.setup();
    const onOpenSession = vi.fn();
    render(<ClusterPage language="en" onOpenSession={onOpenSession} />);
    const detail = await screen.findByRole("region", { name: "Seed sweep" });

    await user.click(within(detail).getByRole("button", { name: /Open conversation/ }));
    expect(onOpenSession).toHaveBeenCalledWith("chat-7", "Seed sweep");

    await user.click(within(detail).getByRole("button", { name: "Cancel batch" }));
    expect(mocks.clusterBatchCancel).toHaveBeenCalledWith("batch-sweep");
  });

  it("shows a reproduction verdict as evidence and sorts the results table", async () => {
    const user = userEvent.setup();
    render(<ClusterPage language="en" />);
    await user.click(within(await screen.findByRole("navigation", { name: "Batches" })).getByRole("button", { name: /Baseline reproduction/ }));

    const detail = screen.getByRole("region", { name: "Baseline reproduction" });
    expect(within(detail).getByText("Diverged across machines")).toBeTruthy();
    expect(within(detail).getByText("metric acc: 0.9 vs 0.7")).toBeTruthy();
    expect(within(detail).getByText(/Python environments differ/)).toBeTruthy();
    expect(within(detail).getByText(/evidence, not acceptance/)).toBeTruthy();
    expect(within(detail).queryByRole("button", { name: "Cancel batch" })).toBeNull();

    const rows = () => within(within(detail).getByRole("table")).getAllByRole("row").slice(1).map((row) => row.textContent ?? "");
    expect(rows()[0]).toMatch(/replica 1/);
    await user.click(within(detail).getByRole("button", { name: "acc" }));
    expect(rows()[0]).toMatch(/replica 2/);
    await user.click(within(detail).getByRole("button", { name: /acc ↑/ }));
    expect(rows()[0]).toMatch(/replica 1/);
  });

  it("invites a first batch and explains pairing when the pool is only this computer", async () => {
    mocks.clusterSnapshot.mockResolvedValue(snapshot({
      enabled: false,
      nodes: [snapshot().nodes[0]],
      batches: [],
      summaries: {},
    }));
    render(<ClusterPage language="en" />);

    expect(await screen.findByText("Start your first batch from a conversation")).toBeTruthy();
    expect(screen.getByText("Add computers")).toBeTruthy();
    expect(screen.getByText(/Multi-machine plugin is off/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Open Plugins" })).toBeTruthy();
  });

  it("shows each computer's CPU, memory, GPU and disk, and says when a peer is too old to report", async () => {
    const GB = 1024 ** 3;
    mocks.computeResources.mockResolvedValue([
      {
        nodeId: "local",
        supported: true,
        status: {
          sampledAtUnixMs: NOW,
          cpuModel: "AMD Ryzen 7 5800H",
          physicalCores: 8,
          logicalCpus: 16,
          cpuUsagePercent: 67.6,
          memoryTotalBytes: 32 * GB,
          memoryUsedBytes: 21 * GB,
          diskTotalBytes: 900 * GB,
          diskAvailableBytes: 12 * GB,
          gpus: [{ name: "NVIDIA GeForce RTX 3060 Laptop GPU", utilizationPercent: 29, memoryTotalBytes: 6 * GB, memoryUsedBytes: 2.5 * GB, temperatureCelsius: 59 }],
        },
      },
      { nodeId: "peer-a", supported: false, status: null },
    ]);
    render(<ClusterPage language="en" />);

    const local = await screen.findByRole("article", { name: "This computer" });
    await waitFor(() => expect(within(local).getByText("68%")).toBeTruthy());
    expect(within(local).getByText("21.0/32.0 GB")).toBeTruthy();
    expect(within(local).getByText("29% · VRAM 2.5/6.0 GB · 59°C")).toBeTruthy();
    expect(within(local).getByText("NVIDIA GeForce RTX 3060 Laptop GPU")).toBeTruthy();
    // 12 of 900 GB free is under a tenth: shown as a warning.
    const disk = within(local).getByText("Disk 12.0 GB free of 900 GB");
    expect(disk.className).toContain("is-warning");
    expect(within(local).getByRole("meter", { name: "CPU" }).getAttribute("aria-valuenow")).toBe("68");

    const peer = screen.getByRole("article", { name: "Workstation" });
    expect(within(peer).getByText(/version can't report its load/)).toBeTruthy();
  });

  it("prints each workload the way a user would type it", () => {
    expect(workloadText({ kind: "command", executable: "make", args: ["test"] })).toBe("make test");
    expect(workloadText({ kind: "python", entrypoint: "a.py", interpreter: "py" })).toBe("py a.py");
    expect(workloadText({ kind: "notebook", notebook_path: "n.ipynb" })).toBe("n.ipynb");
  });
});
