// Shared JSON shapes used by the desktop frontend.
import type { PluginApprovalCard } from "./api/plugins";

export interface DesktopCommandSpec {
  name: string;
  description: string;
  argumentHint?: string | null;
}

export interface BuiltinToolAvailability {
  name: string;
  available: boolean;
  reason: string;
}

export interface ChatCommandSelectionItem {
  value: string;
  label: string;
  description?: string | null;
  isCurrent: boolean;
}

export interface ChatCommandSelection {
  command: string;
  title: string;
  subtitle?: string | null;
  current?: string | null;
  items: ChatCommandSelectionItem[];
}

export interface ChatCommandResult {
  handled: boolean;
  message?: string | null;
  prompt?: string | null;
  selection?: ChatCommandSelection | null;
  replaceTurns: boolean;
  openSettings: boolean;
  refreshStatus: boolean;
  refreshProjectBrief?: boolean;
  /** Backend session-history token estimate in the same unit as the
   * auto-compaction budget. Null/absent leaves the ring's own transcript
   * estimate in place. */
  contextTokens?: number | null;
}

// ── Settings / Skills / Sessions (P1) ─────────────────────────────────────────

export interface ConfigView {
  appVersion: string;
  configPath: string;
  /** Explicitly trusted Python/Conda environment root or interpreter path. */
  pythonEnvironmentPath?: string | null;
  executorProvider?: string | null;
  executorModel?: string | null;
  executorBaseUrl?: string | null;
  /** Model used to summarize context on compaction; empty/absent = "Auto". */
  summarizerModel?: string | null;
  gptCompactionK?: string | null;
  /** Model used to generate retrieval cards; empty/absent follows the executor. */
  retrievalCardModel?: string | null;
  summarizerProvider?: string | null;
  summarizerBaseUrl?: string | null;
  hasSummarizerKey: boolean;
  summarizerKeyMasked?: string | null;
  hasExecutorKey: boolean;
  executorKeyMasked?: string | null;
  reviewerProvider?: string | null;
  reviewerModel?: string | null;
  reviewerBaseUrl?: string | null;
  reviewEnabled: boolean;
  /** `thread`: a resident Reviewer that is sent only what changed and checks the project itself; `oneshot`: the stateless fallback. */
  reviewMode?: "thread" | "oneshot";
  hasReviewerKey: boolean;
  reviewerKeyMasked?: string | null;
  hasScopusKey: boolean;
  scopusKeyMasked?: string | null;
  hasOpenalexKey: boolean;
  openalexKeyMasked?: string | null;
  hasBochaApiKey?: boolean;
  bochaApiKeyMasked?: string | null;
  hasBraveSearchKey: boolean;
  braveSearchKeyMasked?: string | null;
  hasExaKey: boolean;
  exaKeyMasked?: string | null;
  hasZhihuAccessSecret: boolean;
  zhihuAccessSecretMasked?: string | null;
  /** Optional explicit HTTP(S) proxy for WebSearch and WebFetch; blank means direct. */
  webProxyUrl?: string | null;
  language?: string | null;
  memoryWriteApproval: boolean;
  memoryV2Mode: "legacy_r0_only" | "observe" | "canary" | "active";
  managedModels?: string[];
  executorTransport?: string | null;
  verifiedExecutors?: {
    provider: string;
    model: string;
    baseUrl: string;
    /** Probed endpoint capability: "responses" | "chat_completions" | "" when unprobed. */
    transport?: string;
  }[];
}

export type ScheduleKind = "once" | "interval" | "cron" | "rrule";
export type ScheduleTargetMode = "session" | "new_once" | "new";
export type ScheduleMissedPolicy = "run_latest" | "skip";

/** What the scheduler did with one occurrence. Proves the run was queued (or
 *  deliberately not) — never that it finished; that is `outcome`. */
export interface ScheduledDelivery {
  /** Occurrence identity; one record per key. */
  key: string;
  trigger: "schedule" | "manual" | "mail" | string;
  /** Epoch ms: the scheduled instant, or the request time for manual/mail. */
  occurrenceAt: number;
  /** Earlier occurrences folded into this one by the missed-run policy. */
  coalesced: number;
  firstMissedAt?: number | null;
  status: "queued" | "missed" | "skipped" | "failed" | string;
  recordedAt: number;
  projectId?: string | null;
  workTaskId?: string | null;
  targetSessionId?: string | null;
  error?: string | null;
  /** Written after a restart for a card that was already queued. */
  recovered?: boolean;
}

/** How the work task a delivery produced went, read from the card itself. */
export interface ScheduledDeliveryOutcome {
  /** The card's status, or `missing` when the card was deleted. */
  status: WorkTaskStatus | "missing";
  reviewVerdict?: WorkTaskVerdict | null;
  reviewExhausted?: boolean;
  summary?: string | null;
  error?: string | null;
  sessionId?: string | null;
  updatedAt?: number | null;
}

export interface ScheduledDeliveryView extends ScheduledDelivery {
  outcome?: ScheduledDeliveryOutcome | null;
}

export interface ScheduledDeliveryHistory {
  deliveries: ScheduledDeliveryView[];
  earlierPruned: boolean;
}

export interface ScheduledTaskPreview {
  timeZone: string;
  /** Epoch ms as strings. */
  occurrences: string[];
  recurrence?: string | null;
  startLocal?: string | null;
}

/** One scheduled task as a confirmation card shows it. */
export interface ScheduleApprovalTask {
  title: string;
  prompt: string;
  /** As the click leaves it: a paused task edited stays paused. */
  status: "active" | "paused" | "ended" | string;
  scheduleLabel: string;
  trigger: "schedule" | "mail" | string;
  timeZone: string;
  /** Epoch ms as strings, the next run first. */
  nextOccurrences: string[];
  /** Where runs go, seen from the conversation that asked. */
  target: "this_session" | "other_session" | "new_once" | "new" | string;
  sessionId?: string | null;
  projectId?: string | null;
  missedPolicy: ScheduleMissedPolicy | string;
}

/** A `ScheduleCreate` / `ScheduleEdit` call waiting on the user's click. */
export interface ScheduleApprovalCard {
  action: "create" | "update" | "resume" | "delete";
  taskId?: string | null;
  digest: string;
  /** Changes to a saved task: its revision when the card was drawn. */
  revision?: string;
  task: ScheduleApprovalTask;
  /** `update` only: the task as it is now. */
  before?: ScheduleApprovalTask;
  /** `delete` only: delivery records that go with it. */
  recordedRuns?: number;
  approveOn?: "desktop" | string;
}

/** Where a bulk job's results go besides its own ledger. */
export interface BulkJobSink {
  /** A `.jsonl` file under the project, one line per settled item. */
  file?: string;
  pluginTool?: { plugin: string; tool: string; arguments: unknown };
}

export interface BulkJobLimits {
  itemMaxIterations: number;
  itemMaxSeconds: number;
  concurrency: number;
  maxJobMinutes?: number;
  maxJobTokens?: number;
}

export interface BulkJobStopPolicy {
  refusalsPerHost: number;
  noProgressItems: number;
}

/** A `JobStart` call waiting on the user's click: the job exactly as it will run. */
export interface JobApprovalCard {
  title: string;
  instruction: string;
  itemCount: number;
  /** Where the items came from, as one line. */
  itemsSource: string;
  /** The first few item keys. */
  sampleItems: string[];
  tools: string[];
  sourcePolicy?: string | null;
  outputSchema?: unknown;
  sink: BulkJobSink;
  limits: BulkJobLimits;
  stop: BulkJobStopPolicy;
  model?: string | null;
  digest: string;
  /** Auto-approve was on: the job started without a click; the card is a record. */
  autoApproved?: boolean;
}

export type BulkJobPauseReason =
  | { kind: "user" }
  | { kind: "interrupted" }
  | { kind: "refused"; host: string }
  | { kind: "noProgress"; items: number }
  | { kind: "budget"; what: string };

export type BulkJobState =
  | { state: "running" }
  | { state: "paused"; reason: BulkJobPauseReason }
  | { state: "done" }
  | { state: "canceled" }
  | { state: "failed"; error: string };

export type BulkJobItemStatus = "todo" | "running" | "done" | "empty" | "failed" | "refused" | "skipped";

export interface BulkJobCounts {
  total: number;
  todo: number;
  running: number;
  done: number;
  empty: number;
  failed: number;
  refused: number;
  skipped: number;
}

export interface BulkJob {
  id: string;
  sessionId: string;
  spec: {
    title: string;
    instruction: string;
    outputSchema?: unknown;
    tools: string[];
    sourcePolicy?: string;
    sink: BulkJobSink;
    limits: BulkJobLimits;
    stop: BulkJobStopPolicy;
    model?: string;
  };
  state: BulkJobState;
  runSeq: number;
  /** Epoch ms. */
  createdAt: number;
  updatedAt: number;
  counts: BulkJobCounts;
  usage: { inputTokens: number; outputTokens: number; modelCalls: number; runningSecs: number };
}

export interface BulkJobItem {
  key: string;
  ordinal: number;
  data: unknown;
  status: BulkJobItemStatus;
  attempts: number;
  result?: unknown;
  reason?: string;
  host?: string;
  sources?: unknown[];
  updatedAt: number;
}

export interface ScheduledTask {
  id: string;
  title: string;
  scheduleLabel?: string;
  status?: string; // "active" | "paused" | "ended"
  sessionId?: string | null;
  model?: string | null;
  prompt?: string;
  rrule?: string;
  intervalValue?: number;
  intervalUnit?: "minutes" | "hours" | "days" | string;
  createdAt?: string | null;
  updatedAt?: string | null;
  lastRunAt?: string | null;
  lastError?: string | null;
  nextRun?: string | null;
  /** `schedule` (on a calendar rule; v1 called it `interval`) or `mail`. */
  triggerKind?: "schedule" | "interval" | "mail" | string;
  mailAccountId?: string;
  mailKeywords?: string[];
  scheduleKind?: ScheduleKind | string;
  /** Explicit IANA zone the rule is read in. */
  timeZone?: string;
  /** Wall-clock start in `timeZone`, `YYYY-MM-DDTHH:MM`. */
  startLocal?: string | null;
  cron?: string;
  /** Normalised `DTSTART…
RRULE:…`. */
  recurrence?: string;
  /** Just the RRULE body, for the editor. */
  rruleRule?: string;
  /** Upcoming occurrences (epoch ms strings), the committed one first. */
  nextOccurrences?: string[];
  missedPolicy?: ScheduleMissedPolicy | string;
  targetMode?: ScheduleTargetMode | string;
  projectId?: string | null;
  /** A due occurrence is held because the previous run is still going. */
  waitingReason?: string | null;
  /** The stored rule does not compile; the task cannot fire until saved. */
  scheduleError?: string | null;
  lastDelivery?: ScheduledDelivery | null;
}

export interface ScheduledTaskInput {
  title: string;
  prompt: string;
  /** The conversation for the `session` target; ignored otherwise. */
  sessionId: string;
  model?: string;
  intervalValue: number;
  intervalUnit: "minutes" | "hours" | "days";
  status?: "active" | "paused";
  triggerKind?: "schedule" | "mail";
  mailAccountId?: string;
  mailKeywords?: string[];
  scheduleKind?: ScheduleKind;
  timeZone?: string;
  startLocal?: string;
  cron?: string;
  rrule?: string;
  missedPolicy?: ScheduleMissedPolicy;
  targetMode?: ScheduleTargetMode;
  /** Where `new_once` / `new` targets run. */
  projectId?: string;
}

export interface ConfigPatch {
  pythonEnvironmentPath?: string;
  executorProvider?: string;
  executorModel?: string;
  executorBaseUrl?: string;
  summarizerProvider?: string;
  summarizerModel?: string;
  gptCompactionK?: string;
  retrievalCardModel?: string;
  summarizerBaseUrl?: string;
  reviewerProvider?: string;
  reviewerModel?: string;
  reviewerBaseUrl?: string;
  reviewEnabled?: boolean;
  reviewMode?: "thread" | "oneshot";
  webProxyUrl?: string;
  language?: string;
  memoryWriteApproval?: boolean;
  memoryV2Mode?: "legacy_r0_only" | "observe" | "canary" | "active";
}

export interface MemoryStatusView {
  projectId: string;
  componentVersion: string;
  /** `starting` means the Session projection is still rebuilding in the background. */
  status: "starting" | "healthy";
  message?: string | null;
  dataPath: string;
  outboxPending: number;
  deadLetter: number;
  l0Count?: number | null;
  l1Count?: number | null;
  l2Count?: number | null;
  l3Count?: number | null;
  /** Atoms produced by an older extraction rule set; non-zero means a replay would change what this project remembers. */
  staleAtoms?: number | null;
  /** Completed final responses visible in authoritative Sessions. */
  captureExpected: number;
  /** Expected responses with a completed, pending, or dead-letter outbox row. */
  captureCovered: number;
  captureMissing: number;
  lastCapturedAt?: string | null;
  lastCapturedSessionId?: string | null;
}

export interface MemoryGovernanceHit {
  source: "l0" | "l1" | "l2" | "l3";
  id: string;
  content: string;
  sessionId?: string | null;
  role?: string | null;
  scoreMillis: number;
}

export interface MemoryExplorerItem {
  layer: "l0" | "l1" | "l2" | "l3";
  id: string;
  /** Human-readable name; only R2 episodes have one. */
  title?: string | null;
  content?: string | null;
  kind?: string | null;
  role?: string | null;
  sessionId?: string | null;
  path?: string | null;
  version?: string | null;
  background?: string | null;
  createdAt?: string | null;
  updatedAt?: string | null;
  timestamp?: string | null;
  status?: string | null;
  confidenceMillis?: number | null;
  sourceEventIds?: string[];
  artifactPaths?: string[];
  supersedesId?: string | null;
  subjectKey?: string | null;
  /** Applies to R1. R3 reports this per lineage line instead. */
  standingInjected?: boolean | null;
  lineage?: MemoryLineageView[];
}

export interface MemoryV2Stats {
  pending_outbox: number;
  deferred_outbox: number;
  rejected_candidates: number;
  r1_active: number;
  r2_active: number;
  r3_pending_confirmation: number;
  r3_confirmed: number;
}

export interface MemoryV2StatusView {
  mode: "legacy_r0_only" | "observe" | "canary" | "active";
  legacyReadOnly: boolean;
  dataPath: string;
  remoteConfigured: boolean;
  stats: MemoryV2Stats;
  /** Empty means the pipeline follows the configured reviewer model. */
  model: string;
  availableModels: string[];
}

/** A lesson learned from a fixed tool failure (`runtime::LessonView`). */
export interface MemoryLessonView {
  id: string;
  projectId: string;
  tool: string;
  statement: string;
  seen: number;
  recalled: number;
  /** `active`, `stale` (stopped helping) or `archived` (unused or switched off). */
  status: "active" | "stale" | "archived" | string;
  lastSeenAtMs: number;
  lastRecalledAtMs: number;
  sources: number;
}

export interface MemoryLessonsView {
  enabled: boolean;
  lessons: MemoryLessonView[];
}

export interface MemoryV2AtomView {
  id: string;
  kind: string;
  statement: string;
  status: string;
  sourceEventIds: string[];
  sourceQuote: string;
}

/** Scope preview for a user-triggered import of raw historic Session turns. */
export interface MemoryV2HistoryPreview {
  sourceSessions: number;
  finalTurns: number;
  alreadyCaptured: number;
  readyToQueue: number;
}

export interface MemoryV2HistoryImportResult {
  sourceSessions: number;
  finalTurns: number;
  queued: number;
  alreadyCaptured: number;
}

/** Result of asking the pipeline to (re)build the derived layers. */
export interface MemoryV2BuildStart {
  requeued: number;
  pending: number;
  model: string;
}

/** Live view of the background screening worker, polled while a build runs. */
export interface MemoryV2BuildProgress {
  running: boolean;
  processed: number;
  failed: number;
  model: string;
  lastError: string;
  lastStatement: string;
  startedAt: string;
  finishedAt: string;
}

export interface MemoryLineageView {
  atomId: string;
  statement: string;
  kind: string;
  status: string;
  subjectKey?: string | null;
  sourceSessionId: string;
  sourceEventIds: string[];
  /** Whether this R1 rule is actually injected unconditionally through R3. */
  standingInjected: boolean;
}

export type MemoryRecallLayerCode = "R0" | "R1" | "R2" | "R3";

export interface MemoryRecallLayer {
  code: MemoryRecallLayerCode;
  /** Null for R0, which receives whatever the derived layers leave behind. */
  quotaChars: number | null;
  usedChars: number;
  admitted: number;
  skipped: number;
}

export interface MemoryRecallEntry {
  layer: MemoryRecallLayerCode;
  label: string;
  text: string;
  chars: number;
  anchor: boolean;
  sourceSessionId?: string | null;
}

export interface MemoryRecallSkip {
  layer: MemoryRecallLayerCode;
  label: string;
  reason: "duplicate" | "budget" | "not_standing";
  text: string;
}

export interface MemoryRecallReport {
  budgetChars: number;
  usedChars: number;
  layers: MemoryRecallLayer[];
  entries: MemoryRecallEntry[];
  skipped: MemoryRecallSkip[];
}

export interface MemoryRecallPreview {
  projectId: string;
  query: string;
  report: MemoryRecallReport;
  rendered: string;
  empty: boolean;
  candidateAtoms: number;
  candidateCards: number;
  candidateSessions: number;
  latencyMs: number;
}

export interface MemoryExplorerSnapshot {
  projectId: string;
  loadedAt: string;
  l0: MemoryExplorerItem[];
  l1: MemoryExplorerItem[];
  l2: MemoryExplorerItem[];
  l3: MemoryExplorerItem[];
  l0Total: number;
  l1Total: number;
  l2Total: number;
  l3Total: number;
  partialErrors: string[];
}

// ── Remote control (P0/P1) ────────────────────────────────────────────────

export type RemoteScope =
  | "read_project_state"
  | "read_task_timeline"
  | "send_chat_messages"
  | "stop_runs"
  | "read_review_conclusions"
  | "compute_jobs";

export interface RemoteDevice {
  id: string;
  /** Endpoint class projected from the signed v1 transport descriptor. */
  kind: "desktop" | "mobile" | "compute_node";
  label: string;
  fingerprint: string;
  scopes: RemoteScope[];
  pairedAt: number;
  lastSeenAt?: number | null;
  revokedAt?: number | null;
}

export interface RemoteControlStatus {
  enabled: boolean;
  gatewayUrl?: string | null;
  deviceId?: string | null;
  deviceName?: string | null;
  /** Explicit public STUN endpoints used for direct P2P candidate gathering. */
  iceServers: string[];
  pairedDeviceCount: number;
  activeDeviceCount: number;
}

export interface RemotePairingInvitation {
  pairingId: string;
  expiresAt: number;
  qrCodeDataUrl: string;
  pairingLink?: string;
}

/** One managed endpoint invitation. A phone scans the QR while another
 * computer may paste the equivalent pairing link. */
export interface RemoteInvitationResult {
  status: RemoteControlStatus;
  pairing: RemotePairingInvitation;
}

export interface RemotePendingPairing {
  pairingId: string;
  claimId: string;
  deviceId: string;
  kind: "desktop" | "mobile" | "compute_node";
  label: string;
  fingerprint: string;
  requestedScopes: RemoteScope[];
  requestedAt: number;
}

export interface RemotePairingApprovalInput {
  pairingId: string;
}

// ── Durable local / remote compute jobs ─────────────────────────────────────

export type ComputeJobStatus =
  | "queued"
  | "preparing"
  | "running"
  | "succeeded"
  | "failed"
  | "cancelled"
  | "timed_out"
  | "lost";

export type ComputeLogStream = "stdout" | "stderr" | "system";

export type ComputeWorkload =
  | { kind: "command"; executable: string; args?: string[] }
  | { kind: "python"; entrypoint: string; args?: string[]; interpreter?: string | null }
  | {
      kind: "notebook";
      notebook_path: string;
      kernel?: string | null;
      parameters?: Record<string, unknown>;
      stop_on_error?: boolean;
    };

export interface ComputeResourceLimits {
  timeoutSecs: number;
  maxOutputBytes?: number | null;
  maxArtifactBytes?: number | null;
}

export interface ComputeJobRequest {
  protocolVersion: number;
  jobId: string;
  projectId: string;
  displayName: string;
  workload: ComputeWorkload;
  workingDirectory: string;
  environment: Record<string, string>;
  artifactGlobs: string[];
  limits: ComputeResourceLimits;
  sourceDigest?: string | null;
  inputBundleDigest?: string | null;
}

export type ComputeTarget =
  | { kind: "local" }
  | { kind: "remote"; node_id: string; node_name: string };

export interface ComputeArtifact {
  path: string;
  sizeBytes: number;
  sha256: string;
  mediaType?: string | null;
}

export interface ComputeResultManifest {
  jobId: string;
  status: ComputeJobStatus;
  exitCode?: number | null;
  startedAtUnixMs?: number | null;
  finishedAtUnixMs: number;
  durationMs?: number | null;
  stdoutBytes: number;
  stderrBytes: number;
  artifacts: ComputeArtifact[];
  metrics: Record<string, unknown>;
  error?: string | null;
  workerDeviceId?: string | null;
  workerName?: string | null;
  environmentFingerprint?: string | null;
}

export interface ComputeJobRecord {
  protocolVersion: number;
  request: ComputeJobRequest;
  target: ComputeTarget;
  status: ComputeJobStatus;
  createdAtUnixMs: number;
  updatedAtUnixMs: number;
  startedAtUnixMs?: number | null;
  finishedAtUnixMs?: number | null;
  lastSequence: number;
  result?: ComputeResultManifest | null;
}

export type ComputeJobEventPayload =
  | { kind: "status"; status: ComputeJobStatus; message?: string | null }
  | { kind: "log"; stream: ComputeLogStream; text: string; offset: number }
  | { kind: "metric"; name: string; value: unknown }
  | { kind: "artifact"; artifact: ComputeArtifact }
  | { kind: "completed"; result: ComputeResultManifest };

export interface ComputeJobEvent {
  protocolVersion: number;
  jobId: string;
  sequence: number;
  emittedAtUnixMs: number;
  payload: ComputeJobEventPayload;
}

export interface ComputeNodeCapabilities {
  nodeId: string;
  displayName: string;
  platform: string;
  architecture: string;
  logicalCpus: number;
  supportsCommand: boolean;
  supportsPython: boolean;
  supportsNotebook: boolean;
  maxParallelJobs: number;
  workerVersion: string;
}

export interface ComputeNodeConfig {
  acceptRemoteJobs: boolean;
  acceptRemoteAgentChats: boolean;
  maxParallelJobs: number;
  /** Whether this computer generates images for users it has never paired
   * with. Separate from the two switches above: those admit machines the same
   * person owns, while this one admits strangers and spends the local user's
   * own ChatGPT quota. */
  acceptImageHelp: boolean;
  /** Brokered images this computer will generate per local day. There is no
   * matching parallelism setting: Oracle serializes browser jobs, so brokered
   * concurrency is one. */
  imageHelpDailyLimit: number;
  /** Ask another user to generate images even though this computer has a
   * ChatGPT account of its own. Off by default; the local account wins unless
   * the user explicitly chooses otherwise. */
  preferImageHelp: boolean;
  /** Take shards of multi-machine batches (the `cluster` plugin) from paired
   * computers. Only matters while `acceptRemoteJobs` is on; on by default so
   * turning on remote jobs is enough to join the pool. */
  acceptBatchJobs: boolean;
  /** When batch shards may run here: any time at below-normal priority, or
   * only while nobody uses the computer (shards are handed back when its
   * owner returns). */
  ownerPolicy: "low_priority" | "idle_only";
  /** Take no batch shards, and hand running ones back, on battery. */
  pauseOnBattery: boolean;
}

export interface ComputePeer {
  endpointId: string;
  nodeId: string;
  displayName: string;
  gatewayUrl: string;
  connected: boolean;
  transport?: string | null;
  platform?: string | null;
  architecture?: string | null;
  logicalCpus?: number | null;
  pairedAtUnixMs: number;
  lastSeenAtUnixMs?: number | null;
  direction: "claimed" | "invited";
  agentChatAuthorized: boolean;
}

export interface ComputePeerEvent {
  nodeId: string;
  connected: boolean;
  transport?: string | null;
}

export interface ComputePairingClaim {
  pairingId: string;
  desktopName: string;
  status: "awaiting_approval" | "completed";
  completionExpiresAtUnixMs: number;
}

export interface RemoteAgentProject {
  projectId: string;
  title: string;
  phase: string;
  isActive: boolean;
}

export interface RemoteAgentWorkspace {
  nodeId: string;
  nodeName: string;
  projects: RemoteAgentProject[];
}

export interface RemoteAgentSession {
  nodeId: string;
  nodeName: string;
  projectId: string;
  projectName: string;
  sessionId: string;
  title: string;
  model?: string | null;
  updatedAtUnixMs: number;
}

export interface RemoteAgentSessions {
  nodeId: string;
  nodeName: string;
  projectId: string;
  projectName: string;
  sessions: RemoteAgentSession[];
  hasMore: boolean;
}

export interface RemoteAgentModelSelection {
  nodeId: string;
  projectId: string;
  sessionId: string;
  model?: string | null;
  options: ChatModelOption[];
}

export type RemoteAgentTranscriptBlock =
  | { kind: "text"; text: string }
  | { kind: "thinking"; thinking: string }
  | {
      kind: "tool";
      id?: string | null;
      name: string;
      input: string;
      output?: string | null;
      isError?: boolean | null;
      progress?: ChatToolProgress | null;
    };

export interface RemoteAgentTranscriptMessage {
  role: "user" | "assistant";
  blocks: RemoteAgentTranscriptBlock[];
}

export interface RemoteAgentTranscript {
  nodeId: string;
  nodeName: string;
  projectId: string;
  projectName: string;
  sessionId: string;
  title: string;
  updatedAtUnixMs: number;
  messages: RemoteAgentTranscriptMessage[];
  hasMore: boolean;
  model?: string | null;
  modelOptions: ChatModelOption[];
}

export interface ComputeSubmitInput {
  displayName: string;
  workload: ComputeWorkload;
  workingDirectory?: string;
  environment?: Record<string, string>;
  artifactGlobs?: string[];
  timeoutSecs?: number | null;
  maxOutputBytes?: number | null;
  maxArtifactBytes?: number | null;
  targetNodeId?: string | null;
}

/** Gateway-to-renderer WebRTC offer. It contains negotiation metadata only;
 * encrypted control payloads remain opaque `SecureEnvelope` binary frames. */
export interface RemoteP2pOffer {
  deviceId: string;
  sessionId: string;
  sdp: string;
  iceServers: string[];
  /** True when this session was brokered between two users who never paired.
   * The bridge then suppresses host and mDNS candidates so a stranger never
   * learns this machine's internal network. Paired sessions keep every
   * candidate: both machines belong to one person, and dropping host
   * candidates there would push same-LAN peers onto STUN or the relay for no
   * privacy gain. */
  brokered?: boolean;
}

export interface RemoteP2pStart {
  deviceId: string;
  sessionId: string;
  iceServers: string[];
  /** See {@link RemoteP2pOffer.brokered}. */
  brokered?: boolean;
}

export interface RemoteP2pIceCandidate {
  deviceId: string;
  sessionId: string;
  candidate: string;
  sdpMid?: string | null;
  sdpMLineIndex?: number | null;
  usernameFragment?: string | null;
}

/** Recovery snapshot used when an offer arrived before the desktop WebView
 * finished registering its Tauri event listeners. */
export interface RemoteP2pPendingSnapshot {
  starts: RemoteP2pStart[];
  offers: RemoteP2pOffer[];
  answers: RemoteP2pAnswerInput[];
  candidates: RemoteP2pIceCandidate[];
  iceCompletes: RemoteP2pSessionInput[];
}

export interface RemoteP2pSessionInput {
  deviceId: string;
  sessionId: string;
}

export interface RemoteP2pAnswerInput extends RemoteP2pSessionInput {
  sdp: string;
}

export interface RemoteP2pOfferInput extends RemoteP2pSessionInput {
  sdp: string;
}

export interface RemoteP2pIceCandidateInput extends RemoteP2pSessionInput {
  candidate: string;
  sdpMid?: string | null;
  sdpMLineIndex?: number | null;
  usernameFragment?: string | null;
}

export type RemoteP2pFailureReason =
  | "ice_timeout"
  | "ice_failed"
  | "negotiation_failed"
  | "data_channel_failed"
  | "cancelled";

export interface RemoteP2pFailureInput extends RemoteP2pSessionInput {
  reason: RemoteP2pFailureReason;
}

export interface RemoteP2pDataInput extends RemoteP2pSessionInput {
  dataBase64: string;
}

export interface LocalEnvironmentCheck {
  id: string;
  label: string;
  category: string;
  status: "ready" | "warning" | "missing" | string;
  available: boolean;
  version?: string | null;
  path?: string | null;
  message: string;
  detail?: string | null;
}

export interface AppUpdateInfo {
  available: boolean;
  currentVersion?: string;
  version?: string;
  date?: string;
  body?: string;
}

export interface AppUpdateProgress {
  stage: "started" | "progress" | "finished";
  downloadedBytes: number;
  contentLength?: number | null;
  percent?: number | null;
}

export interface AppUpdateInstallResult {
  installed: boolean;
  version?: string;
}

// ── Mail (Gmail API + Microsoft Graph) ───────────────────────────────────────

export type MailProvider = "gmail" | "outlook" | "imap";

export interface MailAccount {
  id: string;
  provider: MailProvider;
  email: string;
  displayName: string;
  connected: boolean;
}

export interface MailFolder {
  id: string;
  name: string;
  /** inbox | sent | drafts | trash | spam | archive | starred | important |
   *  promotions | social | updates | forums | custom */
  kind: string;
  unreadCount: number;
}

export interface MailMessageSummary {
  id: string;
  threadId: string;
  from: string;
  fromName: string;
  to: string;
  subject: string;
  snippet: string;
  date: string;
  unread: boolean;
  starred: boolean;
  hasAttachments: boolean;
  labels: string[];
}

export interface MailMessageList {
  messages: MailMessageSummary[];
  nextPageToken?: string | null;
}

export interface MailNewMessageEvent {
  accountId: string;
  provider: MailProvider;
  folder: string;
  message: MailMessageSummary;
  detectedAt: number;
}

export interface MailAttachment {
  id: string;
  filename: string;
  mimeType: string;
  size: number;
}

export interface MailMessageFull {
  id: string;
  threadId: string;
  from: string;
  fromName: string;
  to: string;
  cc: string;
  subject: string;
  date: string;
  unread: boolean;
  starred: boolean;
  labels: string[];
  bodyHtml?: string | null;
  bodyText: string;
  attachments: MailAttachment[];
}

export interface MailModifyPatch {
  unread?: boolean;
  starred?: boolean;
  archive?: boolean;
  trash?: boolean;
  moveTo?: string;
}

export interface MailDraft {
  to: string;
  cc?: string;
  bcc?: string;
  subject: string;
  body: string;
  attachments?: MailDraftAttachment[];
}

export interface MailDraftAttachment {
  path: string;
  filename?: string;
  mimeType?: string;
}

export type MailSocketSecurity = "tls" | "starttls" | "none";

export interface GenericMailAccountInput {
  email: string;
  displayName?: string;
  imapHost: string;
  imapPort: number;
  imapSecurity: MailSocketSecurity;
  imapUsername: string;
  imapPassword: string;
  smtpEnabled: boolean;
  smtpHost?: string;
  smtpPort?: number;
  smtpSecurity?: MailSocketSecurity;
  smtpUsername?: string;
  smtpPassword?: string;
}

export interface GenericMailTestResult {
  ok: boolean;
  imapOk: boolean;
  smtpOk: boolean;
  message: string;
}

export interface MailAutoconfigResult {
  source: string;
  displayName: string;
  imapHost: string;
  imapPort: number;
  imapSecurity: MailSocketSecurity;
  imapUsername: string;
  smtpEnabled: boolean;
  smtpHost: string;
  smtpPort: number;
  smtpSecurity: MailSocketSecurity;
  smtpUsername: string;
  notes: string[];
}

export interface PermissionModeView {
  mode: "read-only" | "workspace-write" | "danger-full-access" | string;
  label: string;
  description: string;
}

export interface McpStdioServerInput {
  name: string;
  command: string;
  args: string[];
  env: Record<string, string>;
  requestTimeoutSecs?: number | null;
}

export interface McpServerSummary {
  name: string;
  source: string;
  transport: string;
  command?: string | null;
}

export interface McpConfigView {
  configPath: string;
  servers: McpStdioServerInput[];
  mergedServers: McpServerSummary[];
  managedServers: ManagedMcpServerSummary[];
  presets: McpPresetSummary[];
  verification?: McpVerificationView | null;
}

export interface McpVerificationView {
  testedAt: number;
  result: McpTestResult;
}

export interface McpPresetSummary {
  id: string;
  available: boolean;
  message: string;
  /** Actual bundled launcher path, or the path the installation should contain when missing. */
  installPath?: string | null;
  server?: McpStdioServerInput | null;
}

export interface ManagedMcpServerSummary {
  name: string;
  source: "managed" | string;
  transport: string;
  command?: string | null;
  status: "ready" | "missing" | "incompatible" | string;
  message: string;
  installSupported: boolean;
  capabilities: string[];
}

export interface McpServerTestResult {
  name: string;
  ok: boolean;
  transport: string;
  tools: string[];
  message: string;
}

export interface McpTestResult {
  ok: boolean;
  servers: McpServerTestResult[];
}

export interface OracleBrowserView {
  id: string;
  name: string;
  kind: string;
  path: string;
  recommended: boolean;
}

export interface OracleRuntimeView {
  status: "ready" | "missing" | "incompatible" | string;
  source: "managed" | "system" | "environment" | "none" | string;
  version?: string | null;
  commandPath?: string | null;
  nodePath?: string | null;
  installSupported: boolean;
  message: string;
}

export interface OracleWebAccountView {
  id: string;
  displayName: string;
  browserName: string;
  browserKind: string;
  browserPath: string;
  profilePath: string;
  createdAt: number;
  lastLoginLaunchedAt?: number | null;
  loginConfirmedAt?: number | null;
  /** The account-level ChatGPT browser model, or the model currently selected in ChatGPT. */
  model?: string | null;
}

export interface OracleWebStatusView {
  runtime: OracleRuntimeView;
  browsers: OracleBrowserView[];
  accounts: OracleWebAccountView[];
  consultAccountId?: string | null;
  reviewerAccountId?: string | null;
  imageAccountId?: string | null;
  dataDir: string;
}

export interface OracleWebAccountCreateInput {
  displayName: string;
  browserPath: string;
}

export interface OracleWebRoleSetInput {
  role: "consult" | "reviewer" | "image";
  accountId?: string | null;
}

export interface OracleWebAccountModelSetInput {
  accountId: string;
  model?: string | null;
}

export interface OracleWebLoginLaunchView {
  account: OracleWebAccountView;
  pid: number;
  message: string;
}

export interface DesktopProject {
  id: string;
  name: string;
  path: string;
  addedAt: number;
  lastOpenedAt: number;
}

export interface ProjectView {
  projects: DesktopProject[];
  currentProject: DesktopProject;
}

// tools::SkillMeta serializes with snake_case field names.
export interface SkillMeta {
  name: string;
  description?: string | null;
  argument_hint?: string | null;
  allowed_tools?: string | null;
  path: string;
}

export interface PptMasterStatus {
  status: "missing" | "unmanaged" | "updateAvailable" | "broken" | "ready";
  installed: boolean;
  managed: boolean;
  current: boolean;
  dependenciesReady: boolean;
  installSupported: boolean;
  version?: string | null;
  availableVersion: string;
  commit?: string | null;
  skillPath: string;
  pythonPath?: string | null;
  message: string;
}

/** Mirrors `PptMasterErrorCode` in `desktop/src-tauri/src/ppt_master.rs`. The
 *  Rust test `installer_error_codes_are_exhaustive` pins the wire values. */
export type PptMasterErrorCode =
  | "unmanaged"
  | "pythonMissing"
  | "venvFailed"
  | "dependenciesFailed"
  | "attributionFailed"
  | "downloadFailed"
  | "checksumMismatch"
  | "archiveRejected"
  | "packageIncomplete"
  | "filesystemFailed"
  | "notReady";

export type PptMasterFix =
  | { kind: "openUrl"; url: string }
  | { kind: "revealPath"; path: string }
  | { kind: "retry" };

/** A failed installer step. `code` + `params` carry the meaning and are
 *  localized; `detail` is untranslated evidence (a subprocess's stderr tail)
 *  shown as secondary text. */
export interface PptMasterError {
  code: PptMasterErrorCode;
  params: Record<string, string>;
  detail: string;
  fix?: PptMasterFix | null;
}

/** Mirrors `WorkTaskStatus` in `desktop/src-tauri/src/work_task/model.rs`.
 *  The Rust test `work_task_statuses_are_exhaustive` pins the wire values, and
 *  `boardColumns.test.ts` pins that every one of them has a column. */
export type WorkTaskStatus =
  | "todo"
  | "queued"
  | "preparing"
  | "running"
  | "pausing"
  | "paused"
  | "awaiting_input"
  | "reviewing"
  | "revising"
  | "review"
  | "merging"
  | "interrupted"
  | "done"
  | "failed"
  | "canceled";

export interface WorkTaskWorktree {
  path: string;
  branch: string;
  baseBranch: string;
  baseSha: string;
  /** Present when the project is a plain folder: the private repository
   *  SomniQ keeps for it outside the folder. */
  shadowGitDir?: string;
}

/** A merge that was started and may not have finished. Present only while
 *  `status === "merging"`; a leftover one means the process was interrupted. */
export interface WorkTaskMergeIntent {
  branch: string;
  baseBranch: string;
  baseHead: string;
  startedAt: number;
}

export interface WorkTaskChanges {
  filesChanged: number;
  additions: number;
  deletions: number;
}

/** Why the last stop was asked for. Only `cancel` discards the checkout, which
 *  is what separates "stop and keep going later" from "throw this away". */
export type WorkTaskStopReason = "cancel" | "pause" | "shutdown";

/** What the independent Reviewer concluded about a committed result.
 *  `unavailable` is deliberately distinct from `pass`: a result nobody checked
 *  must never be presented as one that was checked and approved. */
export type WorkTaskVerdict = "pass" | "revise" | "needs_user" | "unavailable";

export interface WorkTaskReviewIssue {
  severity: string;
  title: string;
  detail: string;
  recommendation: string;
  /** The installed review criterion (`<package>/<rubric>#<id>`) this issue reports. */
  criterion?: string;
}

/** The independent review a task's result went through. */
export interface WorkTaskReviewState {
  round: number;
  maxRounds: number;
  verdict: WorkTaskVerdict;
  summary: string;
  issues: WorkTaskReviewIssue[];
  /** Which model checked it — the executor is not allowed to be its own
   *  reviewer, and this is how a user can tell that it was not. */
  reviewerModel: string;
  /** Ran out of rounds with issues outstanding, rather than being satisfied. */
  exhausted: boolean;
  checkedAt: number;
  /** The controller's record of the plugin review rubrics this round used. */
  rubrics?: import("./api/tauri").ReviewRubricRecord;
}

export type WorkTaskFileChangeKind =
  | "added"
  | "modified"
  | "deleted"
  | "renamed"
  | "copied"
  | "type_changed"
  | "other";

/** One file in a task's result. */
export interface WorkTaskReviewFile {
  path: string;
  /** Where it came from, for a rename or a copy. */
  previousPath?: string | null;
  changeKind: WorkTaskFileChangeKind;
  /** Git reported no line counts. The panel must offer something other than a
   *  patch for these — a PDF has changed without changing any lines. */
  binary?: boolean;
  /** `null` exactly when `binary`: no counts is not the same as zero. */
  additions?: number | null;
  deletions?: number | null;
  /** Size in the result; absent for a deletion. */
  byteSize?: number | null;
}

/** Why a result has nothing to show. Each of these used to render as the same
 *  "no changes were produced", which is true for one of them. */
export type WorkTaskEmptyReason =
  | "no_repository_changes"
  | "artifacts_only"
  | "nothing_produced"
  | "worktree_missing"
  | "snapshot_failed";

/** A deliverable that is not part of the project's files — a report, a deck,
 *  an export. Never merged; exported. */
export interface WorkTaskArtifact {
  id: string;
  relativePath: string;
  title: string;
  /** Inside SomniQ's managed store, not somewhere the user browses. */
  managedPath: string;
  exportedPath?: string | null;
  byteSize: number;
  sha256: string;
  createdAt: number;
}

/** An immutable description of what a task produced, pinned at the revisions
 *  that produced it. Holds no patch text — that is fetched per file. */
export interface WorkTaskReviewSnapshot {
  baseSha: string;
  headSha: string;
  files: WorkTaskReviewFile[];
  artifacts: WorkTaskArtifact[];
  emptyReason?: WorkTaskEmptyReason | null;
  capturedAt: number;
}

/** Something the task cannot get past without a human answering. Present
 *  exactly while `status === "awaiting_input"`. */
export type WorkTaskPendingAction = {
  kind: "question";
  /** The model's tool-use id, retained as a durable transcript anchor. The
   *  answer starts a new turn in the same session and checkout. */
  toolUseId: string;
  header?: string | null;
  question: string;
  options: string[];
  askedAt: number;
};

/** The board's load: the rows, and the store revision they were read at. */
export interface WorkTaskSnapshot {
  revision: number;
  tasks: WorkTask[];
}

/** One card on the work-task board. */
export interface WorkTaskOrigin {
  pluginName: string;
  panelId: string;
  reportPanel?: string | null;
  reportWidget?: string | null;
}

export interface WorkTask {
  id: string;
  title: string;
  prompt: string;
  status: WorkTaskStatus;
  sortOrder: number;
  /** Launch generation. A settle carrying a stale one writes nothing, which is
   *  what stops a cancelled card reappearing when its turn finishes late. */
  runSeq: number;
  worktree?: WorkTaskWorktree | null;
  /** Derived on every read: the recorded checkout is gone from disk, so the
   *  work cannot be reviewed or merged at all. Distinct from `lastError`,
   *  which may just be why the last attempt failed. */
  worktreeMissing?: boolean;
  sessionId?: string | null;
  resultSummary?: string | null;
  changes?: WorkTaskChanges | null;
  /** What the run produced. Absent on cards made before structured review
   *  existed; those are snapshotted on first view. */
  reviewSnapshot?: WorkTaskReviewSnapshot | null;
  /** What the independent Reviewer concluded, and after how many rounds. */
  reviewState?: WorkTaskReviewState | null;
  lastError?: string | null;
  mergeCommit?: string | null;
  mergeIntent?: WorkTaskMergeIntent | null;
  model?: string | null;
  /** The automation that produced this task, when one did. */
  scheduledTaskId?: string | null;
  /** The plugin page that proposed this task, recorded by the host. */
  origin?: WorkTaskOrigin | null;
  /** The one occurrence of that automation this card was queued for. */
  scheduledOccurrenceKey?: string | null;
  /** Conversation the automation's target mode chose for the run. */
  targetSessionId?: string | null;
  /** What the run is doing right now, in one phrase. Coarse: set at the phase
   *  boundaries the engine can vouch for, never inferred. */
  progressMessage?: string | null;
  /** Last time the run proved it was alive. Absent on a card no run has
   *  touched; stale on one whose process is gone. */
  lastHeartbeatAt?: number | null;
  pendingAction?: WorkTaskPendingAction | null;
  stopReason?: WorkTaskStopReason | null;
  createdAt: number;
  updatedAt: number;
}

export interface PptMasterSlide {
  number: number;
  name: string;
  path: string;
}

export interface PptMasterDeck {
  id: string;
  title: string;
  rootPath: string;
  slides: PptMasterSlide[];
  exportPath?: string | null;
  modifiedEpochMs: number;
}

export interface SessionSummary {
  id: string;
  messageCount: number;
  modifiedEpochSecs: number;
}

// ── Chat engine (P2) ──────────────────────────────────────────────────────────

export interface ChatStatus {
  ready: boolean;
  model?: string | null;
  provider?: string | null;
  message?: string | null;
  contextWindow?: number | null;
  compactionBudget?: number | null;
  memoryFiles?: number | null;
}

export interface SystemPromptView {
  model: string;
  fullToolRegistry: boolean;
  sections: number;
  characters: number;
  prompt: string;
}

export interface UserPromptView {
  sessionId: string;
  surface: string;
  capturedAt: number;
  blocks: number;
  images: number;
  characters: number;
  prompt: string;
}

export interface ModelPrice {
  model: string;
  billing: "tokens" | "per_request" | "tiered" | "unknown";
  inputRate: number | null;
  outputRate: number | null;
  cacheReadRate: number | null;
  cacheCreationRate: number | null;
  tier: string | null;
}

export interface ModelPricingCatalog {
  username: string;
  group: string;
  fetchedAt: number;
  validUntil: number;
  referenceInputTokens: number;
  peakBaseline: ModelPrice | null;
  models: ModelPrice[];
}

export interface ChatModelOption {
  value: string;
  label: string;
  description?: string | null;
}

export interface ChatModelOptions {
  provider: string;
  current: string;
  options: ChatModelOption[];
}

/** Live state of the one notice that stands in for a burst of automatic model
 * retries. A flaky connection fires one event per attempt and per request in
 * the turn, so the notice is updated in place and counts itself instead of
 * stacking one banner per attempt. */
export interface NoticeRetryState {
  /** Attempt now being made, when the provider reports a bounded count. */
  attempt?: number;
  maxAttempts?: number;
  /** Automatic retries left, for providers reporting a remaining count. */
  remaining?: number;
  /** Epoch ms when the backoff ends; drives the rendered countdown. */
  resumeAt?: number;
  /** Retries this notice has absorbed since it appeared. */
  count: number;
}

// Ordered blocks within an assistant turn – rendered in arrival order so
// "text → tool → text → tool → final text" displays correctly.
export type ChatBlock =
  | { kind: "text"; text: string }
  | { kind: "thinking"; thinking: string }
  | { kind: "notice"; message: string; retry?: NoticeRetryState }
  | {
      kind: "review";
      phase: "reviewing" | "result" | "revising" | "complete" | "paused";
      attempt: number;
      revision?: number;
      maxRevisions: number;
      reviewerProvider?: string;
      reviewerModel?: string;
      verdict?: "pass" | "revise" | "needs_user" | "unavailable";
    }
  | {
      kind: "permission";
      id: string;
      toolName: string;
      input: string;
      currentMode: string;
      requiredMode: string;
      status?: "pending" | "allowed" | "skipped";
    }
  | {
      kind: "tool";
      id?: string;
      name: string;
      input: string;
      output?: string;
      isError?: boolean;
      progress?: ChatToolProgress;
      /** AskUserQuestion only: backend answer channel is registered. */
      ready?: boolean;
      /** PluginManager only: the approval card this call waits on. */
      pluginApproval?: PluginApprovalCard;
      /** ScheduleCreate / ScheduleEdit only: the confirmation card it waits on. */
      scheduleApproval?: ScheduleApprovalCard;
      /** JobStart only: the job it asks to start. */
      jobApproval?: JobApprovalCard;
      /** cluster_run only: the multi-machine batch it asks to start. */
      clusterApproval?: import("./api/cluster").ClusterApprovalCard;
      /** The backend began executing this call (`chat-tool-start`). */
      started?: boolean;
      /** Requested but waiting behind a sibling call that is executing. */
      queued?: boolean;
      /** The turn ended (Stop or failure) before this call returned. */
      interrupted?: boolean;
    };

export interface ChatToolProgress {
  elapsedMs: number;
  timeoutMs?: number | null;
  pid?: number | null;
  stdoutTail?: string | null;
  stderrTail?: string | null;
  nearTimeout?: boolean;
  message?: string;
}

// A single step of a TodoWrite plan, surfaced as the floating workflow box.
export type ChatTodoStatus = "pending" | "in_progress" | "completed";

export interface ChatTodoItem {
  content: string;
  activeForm: string;
  status: ChatTodoStatus;
}

export type ChatFileChangeStatus = "added" | "modified" | "deleted" | "renamed";

export interface ChatFileChange {
  path: string;
  status: ChatFileChangeStatus;
  sourceTool?: string;
}

export interface ChatAttachment {
  id: string;
  kind: "file" | "image";
  name: string;
  path?: string;
  mimeType?: string;
  content?: string;
  preview?: string;
}

export interface ChatTurn {
  outcome?: import("./api/tauri").ChatOutcome;
  id: string;
  role: "user" | "assistant";
  blocks: ChatBlock[];
  /** Product-owned transcript entries are visible but cannot be edited/retried. */
  readOnly?: boolean;
  /**
   * Set on a user-role turn the app inserted instead of the user, such as the
   * verification turn after a plugin approval. It renders as a marker and is
   * not read as the user's question.
   */
  origin?: "plugin-continuation" | "plugin-ask";
  /** For a `plugin-ask` turn: the plugin page that sent it. */
  originPlugin?: { name: string; panelTitle: string };
  /**
   * Absolute index of a turn the quick preview omitted because it was too large
   * (`large_turn_placeholder` in sessions.rs). It survives hydration so the
   * virtualizer's measurement cache keeps one stable key for the slot — see
   * `turnVirtualKey`. `omittedHydrated` is what distinguishes "still a
   * placeholder" from "already loaded in place".
   */
  omittedTurnIndex?: number;
  omittedHydrated?: boolean;
  omittedBytes?: number;
  streaming?: boolean;
  /**
   * When the backend began compacting history before this turn could ask
   * the model (`chat-compaction`). Live state only: never restored on load.
   */
  compactingSince?: number;
  error?: string;
  stopped?: boolean;
  attachments?: ChatAttachment[];
}

export interface ChatReasoningEffortView {
  supported: boolean;
  applied: boolean;
  /** The level the active model will actually run at. */
  effort: string;
  /** Levels the active model accepts, weakest → strongest. */
  options: string[];
  transport: string;
  message?: string | null;
}

export interface ChatEventLogEntry {
  version: number;
  seq: number;
  ts: number;
  sessionId: string;
  kind: string;
  payload: unknown;
}

export interface ChatEventsReplay {
  sessionId: string;
  eventCount: number;
  lastSeq: number;
  turns: ChatTurn[];
}

/** One day's aggregated activity, for the Profile Token-activity heatmap. */
export interface ProfileDailyBucket {
  /** UTC calendar date, `YYYY-MM-DD`. */
  date: string;
  /** Absent in snapshots saved before cache reporting. */
  promptTokens?: number;
  cacheReadTokens?: number;
  tokens: number;
  turns: number;
}

export interface ProfileModelUsage {
  model: string;
  provider: string;
  tokens: number;
  turns: number;
}

export interface ProfileSkillCount {
  name: string;
  runs: number;
}

/**
 * Aggregated local telemetry for the Settings → Profile page. Derived from
 * `usage-log.jsonl` (tokens/heatmap/streaks/models) plus best-effort session
 * event logs (skills/tools). Fields that the app does not yet track are
 * `null`, so the UI can fall back gracefully instead of showing fake data.
 */
export interface ProfileStats {
  cumulativeTokens: number;
  peakDailyTokens: number;
  totalTurns: number;
  activeDays: number;
  currentStreak: number;
  longestStreak: number;
  /** Longest completed turn's wall time; request latency is the legacy fallback. */
  longestTaskSeconds: number | null;
  /** Chronological daily buckets (up to ~53 weeks) for the heatmap. */
  daily: ProfileDailyBucket[];
  byModel: ProfileModelUsage[];
  topSkills: ProfileSkillCount[];
  skillsExplored: number;
  toolCalls: number;
  /** `null` until reasoning-effort telemetry accrues. */
  topReasoningEffort: string | null;
  /** Historical activity coverage from durable chat events or optional metadata. */
  metaLoggingEnabled: boolean;
  /** Some logs were unreadable or malformed; totals cover only readable records. */
  partialData?: boolean;
  /** Epoch seconds of the earliest recorded activity, or `null` when empty. */
  since: number | null;
}

/** Lifecycle of the embedded VS Code runtime (`code_server_status`). */
export type CodeServerPhase =
  | "idle"
  | "downloading"
  | "extracting"
  | "extensions"
  | "starting"
  | "ready"
  | "failed";

export interface CodeServerStatus {
  phase: CodeServerPhase;
  version: string;
  /** Whether the runtime is on disk. Independent of `phase`. */
  installed: boolean;
  port: number | null;
  /**
   * Workbench URL for the iframe, including the connection token. Only set at
   * `ready`. Always addresses `code.tauri.localhost` rather than `127.0.0.1`
   * so the server's `SameSite=Lax` token cookie is same-site with the app.
   */
  url: string | null;
  message: string | null;
  downloadedBytes: number;
  totalBytes: number;
}

/** Payload of the `code-bridge-ask` event (see `codebridge.rs`). */
export interface CodeBridgeAsk {
  path: string;
  startLine: number;
  endLine: number;
  text: string;
  languageId: string;
  /** The selection was cut to fit; say so rather than passing off a fragment. */
  truncated: boolean;
}

/** Payload of the `code-bridge-active-editor` event. */
export interface CodeActiveEditor {
  /** `null` when nothing file-backed is focused in the workbench. */
  path: string | null;
  isNotebook: boolean;
}
