// Multi-machine compute (official plugin `cluster`): batches of shards spread
// over this computer and paired computers. Backend: desktop cluster.rs and
// compute::batch. Design: docs/development-logic/distributed-compute.md.
import { invoke } from "./transport";

export const CLUSTER_CHANGED_EVENT = "cluster-changed";

export interface ClusterNode {
  nodeId: string;
  name: string;
  online: boolean;
  local: boolean;
  parallelLimit: number;
  running: number;
  freeSlots: number;
  logicalCpus?: number | null;
  platform?: string | null;
  transport?: string | null;
  coolingDown: boolean;
}

export type ClusterMode = "sweep" | "replicate";
export type ClusterBatchStatus = "running" | "completed" | "cancelled";
export type ClusterShardState = "queued" | "running" | "succeeded" | "failed" | "timed_out" | "cancelled" | "lost";
export type ClusterJobStatus = "queued" | "preparing" | "running" | "succeeded" | "failed" | "cancelled" | "timed_out" | "lost";

export interface ClusterAttemptResult {
  exitCode?: number | null;
  durationMs?: number | null;
  metrics?: Record<string, unknown>;
  environmentFingerprint?: string | null;
  workerName?: string | null;
  error?: string | null;
}

export interface ClusterAttempt {
  runSeq: number;
  jobId: string;
  nodeId: string;
  nodeName: string;
  startedAtUnixMs: number;
  status: ClusterJobStatus;
  finishedAtUnixMs?: number | null;
  result?: ClusterAttemptResult | null;
}

/** What each shard runs; mirrors `ComputeWorkload` in compute::protocol. */
export type ClusterWorkload =
  | { kind: "command"; executable: string; args?: string[] }
  | { kind: "python"; entrypoint: string; args?: string[]; interpreter?: string | null }
  | { kind: "notebook"; notebook_path: string };

export interface ClusterShard {
  spec: { index: number; label: string; params: Record<string, unknown> };
  state: ClusterShardState;
  runSeq: number;
  reassignments: number;
  attempts: ClusterAttempt[];
  note?: string | null;
}

export interface ClusterBatch {
  id: string;
  projectId: string;
  createdAtUnixMs: number;
  updatedAtUnixMs: number;
  spec: {
    displayName: string;
    mode: ClusterMode;
    replicas: number;
    artifactGlobs: string[];
    workload?: ClusterWorkload;
    workingDirectory?: string;
    limits?: { timeoutSecs: number };
    matrix?: Record<string, unknown[]>;
    nodes?: string[] | null;
  };
  source: { sha256: string; sizeBytes: number; bundlePath: string };
  status: ClusterBatchStatus;
  shards: ClusterShard[];
  sessionId?: string | null;
}

export interface ClusterShardSummary {
  index: number;
  label: string;
  state: ClusterShardState;
  nodeName?: string | null;
  attempts: number;
  exitCode?: number | null;
  durationMs?: number | null;
  metrics: Record<string, unknown>;
  artifacts: Record<string, string>;
  environmentFingerprint?: string | null;
  error?: string | null;
  jobId?: string | null;
}

export interface ClusterReplication {
  verdict: "consistent" | "diverged" | "insufficient";
  comparedReplicas: number;
  differences: string[];
  environments: string[];
  environmentsDiffer: boolean;
}

export interface ClusterSummary {
  batchId: string;
  status: ClusterBatchStatus;
  counts: Record<string, number>;
  shards: ClusterShardSummary[];
  replication?: ClusterReplication | null;
}

export interface ClusterSnapshot {
  enabled: boolean;
  nodes: ClusterNode[];
  batches: ClusterBatch[];
  summaries: Record<string, ClusterSummary>;
}

/** A `cluster_run` call waiting on the user's click: the batch as it will run. */
export interface ClusterApprovalCard {
  title: string;
  mode: ClusterMode;
  shardCount: number;
  sampleShards: string[];
  command: string;
  workingDirectory: string;
  nodes: Array<{ name: string; online: boolean; local: boolean; slots: number }>;
  replicas?: number | null;
  timeoutSecs: number;
  artifactGlobs: string[];
  sourceBytes: number;
  sourceSha256: string;
  digest: string;
  autoApproved?: boolean;
}

export const clusterSnapshot = () => invoke<ClusterSnapshot>("cluster_snapshot");

export const clusterBatchCancel = (batchId: string, shards?: number[]) =>
  invoke<void>("cluster_batch_cancel", { batchId, shards: shards ?? null });

export const clusterApprovalRespond = (toolUseId: string, digest: string, approve: boolean) =>
  invoke<void>("cluster_approval_respond", { toolUseId, digest, approve });
