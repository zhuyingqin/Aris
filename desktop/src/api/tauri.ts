// Routed through the transport switch so the same calls can target the packaged
// app or `aris-devserver` from a plain browser. See `transport.ts`.
import { Channel, convertFileSrc, invoke as tauriInvoke } from "@tauri-apps/api/core";
import { hasNativeBackend, invoke, listen } from "./transport";
import type { PluginApprovalCard } from "./plugins";

import { notifyChatModelsUpdated } from "../modelEvents";
import { getAccountSessionRevision } from "../accountCache";
import type { PendingChatHandoff } from "../store";
import type { ChatTodoItem } from "../types";
import type { ModelPricingCatalog } from "../types";
import type { CodeShellAction, CodeShellState } from "../code/codeShell";
import {
  isFilePreviewMode,
  previewCreateDir,
  previewDeletePath,
  previewDuplicatePath,
  previewFileTree,
  previewListTypesetDocuments,
  previewRenamePath,
  previewReadBytes,
  previewReadText,
  previewSearchFiles,
  previewWriteText,
} from "./browserPreview";

/** True only inside the Tauri webview; false in a plain browser (vite preview). */
export const isTauri = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** Open or focus the single always-on-top writing companion Chat window.
 * A structured handoff is delivered to that window instead of switching the
 * primary workspace away from its current surface. */
export const openChatCompanion = (handoff?: PendingChatHandoff) => invoke<void>("open_chat_companion", {
  handoff: handoff ?? null,
});

/** Consume the handoff saved while a newly-created companion window loads. */
export const takeChatCompanionHandoff = () => invoke<PendingChatHandoff | null>("take_chat_companion_handoff");

/** Receive a new handoff when an already-open companion window is focused. */
export const onChatCompanionHandoff = (handler: (handoff: PendingChatHandoff) => void) =>
  listen<PendingChatHandoff>("chat-companion-handoff", (event) => handler(event.payload));

export interface SomniImageSettingsView {
  enabled: boolean;
  model: string | null;
  models: string[];
  available: boolean;
  /** Default resolution for requests that do not name one. */
  size: string;
  /** Default quality tier; `auto` sends none. */
  quality: string;
}

export const somniImageSettings = (): Promise<SomniImageSettingsView> => invoke("somni_image_settings");
/** `size`/`quality: null` keep the saved defaults. */
export const somniImageSettingsSet = (enabled: boolean, model: string | null, size: string | null = null, quality: string | null = null): Promise<SomniImageSettingsView> =>
  invoke("somni_image_settings_set", { enabled, model, size, quality });

/** A snap target: a top-level window clipped to this monitor, device pixels. */
export interface ScreenshotWindowRegion {
  x: number;
  y: number;
  width: number;
  height: number;
  title: string;
}

export interface ScreenshotOverlayContext {
  /** Capture size in device pixels, used to scale the CSS-pixel selection. */
  width: number;
  height: number;
  /** Front-to-back window rectangles for click-to-capture-a-window. */
  windows: ScreenshotWindowRegion[];
}

export interface ScreenshotShortcutStatus {
  shortcut: string;
  registered: boolean;
  error: string | null;
}

export interface ScreenshotAttachmentEvent {
  path: string;
  name: string;
  preview: string | null;
}

/** Geometry and snap targets for the overlay window making the call. */
export const screenshotOverlayContext = () =>
  invoke<ScreenshotOverlayContext>("screenshot_overlay_context");

/**
 * Frozen pixels for the overlay window making the call, as a blob URL. The PNG
 * arrives as raw bytes: a full-screen capture is megabytes, and routing it
 * through base64-in-JSON was time the user spent staring at their unchanged
 * desktop after pressing the hotkey.
 */
export const screenshotOverlayImage = async (): Promise<string> => {
  const png = await tauriInvoke<ArrayBuffer>("screenshot_overlay_image");
  return URL.createObjectURL(new Blob([png], { type: "image/png" }));
};

/**
 * The overlay has its capture in the DOM and can be revealed. It is built
 * hidden, so that the user never sees the app's own background paint across the
 * screen while the webview boots.
 */
export const screenshotOverlayReady = () => invoke<void>("screenshot_overlay_ready");

/** Dismiss the overlay without producing an attachment. */
export const screenshotCancel = () => invoke<void>("screenshot_cancel");

/** Put the annotated crop on the system clipboard and dismiss the overlay. */
export const screenshotCopy = (png: string) => invoke<void>("screenshot_copy", { png });
/** Capture the selected browser region while scrolling the original window and stitch it. */
export const screenshotScrollCapture = (rect: ScreenshotPinRect) =>
  invoke<string>("screenshot_scroll_capture", { rect });

/** Hand a staged crop to the main window's chat composer. */
export const screenshotAttach = (path: string, name: string, preview: string | null) =>
  invoke<void>("screenshot_attach", { path, name, preview });

/** A selection rectangle in the capture's device pixels. */
export interface ScreenshotPinRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Float the annotated crop over the desktop and dismiss the overlay. */
export const screenshotPin = (png: string, rect: ScreenshotPinRect) =>
  invoke<void>("screenshot_pin", { png, rect });

/** The pinned image for the pin window making the call, as a blob URL. */
export const screenshotPinImage = async (): Promise<string> => {
  const png = await tauriInvoke<ArrayBuffer>("screenshot_pin_image");
  return URL.createObjectURL(new Blob([png], { type: "image/png" }));
};

/** The pin has its image in the DOM and can be revealed. */
export const screenshotPinReady = () => invoke<void>("screenshot_pin_ready");

/** Resize a pin, as a factor of the size it was pinned at. */
export const screenshotPinScale = (scale: number) =>
  invoke<void>("screenshot_pin_scale", { scale });

/** Put a pin's image back on the clipboard, leaving the pin in place. */
export const screenshotPinCopy = () => invoke<void>("screenshot_pin_copy");

/** Take a pin off the desktop. */
export const screenshotPinClose = () => invoke<void>("screenshot_pin_close");

/** Which accelerator is live, and why it is not if registration failed. */
export const screenshotShortcutStatus = () =>
  invoke<ScreenshotShortcutStatus>("screenshot_shortcut_status");

/** Replace and persist the system-wide binding; registration failures preserve the current one. */
export const screenshotShortcutSet = (shortcut: string) =>
  invoke<ScreenshotShortcutStatus>("screenshot_shortcut_set", { shortcut });

/** A finished region screenshot, on its way to the composer. */
export const onScreenshotAttachment = (handler: (attachment: ScreenshotAttachmentEvent) => void) =>
  listen<ScreenshotAttachmentEvent>("chat-screenshot", (event) => handler(event.payload));

const PREVIEW_LOCAL_ENVIRONMENT_CHECKS: LocalEnvironmentCheck[] = [
  {
    id: "python",
    label: "Python",
    category: "Runtime",
    status: "ready",
    available: true,
    version: "Python 3.12",
    path: "python",
    message: "Python is available in the browser preview sample.",
  },
  {
    id: "jupyter",
    label: "Jupyter",
    category: "Notebook",
    status: "missing",
    available: false,
    version: null,
    path: null,
    message: "Jupyter is not installed in this preview sample.",
  },
  {
    id: "matlab",
    label: "MATLAB",
    category: "Numerical computing",
    status: "warning",
    available: false,
    version: null,
    path: null,
    message: "MATLAB was not detected in this preview sample.",
  },
  {
    id: "latex",
    label: "LaTeX",
    category: "Typesetting",
    status: "missing",
    available: false,
    version: null,
    path: null,
    message: "A system LaTeX toolchain was not detected in this preview sample.",
  },
];

export const openExternalUrl = (url: string) => {
  if (isTauri()) return invoke<void>("open_external_url", { url });
  window.open(url, "_blank", "noopener,noreferrer");
  return Promise.resolve();
};
import type {
  ChatCommandResult,
  ChatEventLogEntry,
  ChatEventsReplay,
  ChatModelOptions,
  ChatReasoningEffortView,
  CodeActiveEditor,
  CodeBridgeAsk,
  CodeServerStatus,
  ChatToolProgress,
  ChatStatus,
  AppUpdateInfo,
  AppUpdateInstallResult,
  AppUpdateProgress,
  BuiltinToolAvailability,
  ConfigPatch,
  ConfigView,
  ComputeJobEvent,
  ComputeJobRecord,
  ComputeLogStream,
  ComputeNodeCapabilities,
  ComputeNodeConfig,
  ComputePairingClaim,
  ComputePeer,
  ComputePeerEvent,
  ComputeSubmitInput,
  RemoteAgentModelSelection,
  RemoteAgentSession,
  RemoteAgentSessions,
  RemoteAgentTranscript,
  RemoteAgentWorkspace,
  DesktopCommandSpec,
  GenericMailAccountInput,
  GenericMailTestResult,
  LocalEnvironmentCheck,
  MailAccount,
  MailAutoconfigResult,
  MailDraft,
  MailFolder,
  MailMessageFull,
  MailMessageList,
  MailNewMessageEvent,
  MailModifyPatch,
  MemoryGovernanceHit,
  MemoryExplorerSnapshot,
  MemoryStatusView,
  MemoryLessonsView,
  MemoryV2AtomView,
  MemoryV2BuildProgress,
  MemoryV2BuildStart,
  MemoryV2HistoryImportResult,
  MemoryV2HistoryPreview,
  MemoryV2StatusView,
  McpConfigView,
  McpStdioServerInput,
  McpTestResult,
  OracleWebAccountModelSetInput,
  OracleWebAccountView,
  OracleWebAccountCreateInput,
  OracleWebLoginLaunchView,
  OracleWebRoleSetInput,
  OracleWebStatusView,
  PermissionModeView,
  PptMasterDeck,
  WorkTask,
  WorkTaskOrigin,
  WorkTaskReviewSnapshot,
  WorkTaskSnapshot,
  ProfileStats,
  ProjectView,
  RemoteInvitationResult,
  RemoteControlStatus,
  RemoteDevice,
  RemotePairingApprovalInput,
  RemotePendingPairing,
  RemoteP2pAnswerInput,
  RemoteP2pDataInput,
  RemoteP2pFailureInput,
  RemoteP2pIceCandidateInput,
  RemoteP2pOfferInput,
  RemoteP2pPendingSnapshot,
  RemoteP2pSessionInput,
  ScheduleApprovalCard,
  JobApprovalCard,
  BulkJob,
  BulkJobItem,
  BulkJobItemStatus,
  ScheduledDeliveryHistory,
  ScheduledTask,
  ScheduledTaskInput,
  ScheduledTaskPreview,
  SessionSummary,
  PptMasterStatus,
  SkillMeta,
  SystemPromptView,
  UserPromptView,
} from "../types";

export const stateDir = () => invoke<string>("state_dir");
export const localEnvironmentChecks = (forceRefresh?: boolean) =>
  !isTauri()
    ? Promise.resolve(PREVIEW_LOCAL_ENVIRONMENT_CHECKS.map((item) => ({ ...item })))
    : invoke<LocalEnvironmentCheck[]>("local_environment_checks", { forceRefresh: forceRefresh ?? false });
export const localEnvironmentCheck = (id: string) =>
  !isTauri()
    ? Promise.resolve({ ...(PREVIEW_LOCAL_ENVIRONMENT_CHECKS.find((item) => item.id === id) ?? PREVIEW_LOCAL_ENVIRONMENT_CHECKS[0]) })
    : invoke<LocalEnvironmentCheck>("local_environment_check", { id });
export const chatResearchProviderAvailability = () =>
  !isTauri()
    ? Promise.resolve([] as BuiltinToolAvailability[])
    : invoke<BuiltinToolAvailability[]>("chat_research_provider_availability");
/** A shell process the agent left running: either a `run_in_background`
 * command or a service a shell forked with `&` that the registry adopted. */
export interface BackgroundProcessView {
  pid: number;
  label: string;
  elapsedMs: number;
  /** Capture file for its stdout/stderr; absent for adopted `&` survivors. */
  logPath?: string | null;
}

export const backgroundProcessesList = () =>
  !isTauri()
    ? Promise.resolve([] as BackgroundProcessView[])
    : invoke<BackgroundProcessView[]>("background_processes_list");

/** Stop one background process and everything it started; resolves with the
 * refreshed list. */
export const backgroundProcessStop = (pid: number) =>
  !isTauri()
    ? Promise.resolve([] as BackgroundProcessView[])
    : invoke<BackgroundProcessView[]>("background_process_stop", { pid });

export const projectsGet = () => invoke<ProjectView>("projects_get");
export const projectAdd = (path: string) =>
  invoke<ProjectView>("project_add", { path });
export const projectSetCurrent = (id: string) =>
  invoke<ProjectView>("project_set_current", { id });
export const projectRemove = (id: string) =>
  invoke<ProjectView>("project_remove", { id });

export interface GitFileChange {
  path: string;
  oldPath?: string | null;
  indexStatus?: string | null;
  worktreeStatus?: string | null;
  staged: boolean;
  unstaged: boolean;
  untracked: boolean;
  conflicted: boolean;
  additions?: number;
  deletions?: number;
}

export interface GitBranch {
  name: string;
  current: boolean;
}

export interface GitWorkspaceSnapshot {
  gitAvailable: boolean;
  gitVersion?: string | null;
  isRepository: boolean;
  workspacePath: string;
  repositoryRoot?: string | null;
  branch?: string | null;
  detached: boolean;
  upstream?: string | null;
  ahead: number;
  behind: number;
  files: GitFileChange[];
  branches: GitBranch[];
  hasConflicts: boolean;
}

export interface GitDiffView {
  path: string;
  staged: boolean;
  content: string;
  truncated: boolean;
}

export interface LocalReviewFileChange {
  changeId: string;
  path: string;
  operation: "create" | "update" | "append" | "delete" | "rename" | "revert" | string;
  status: "applied" | "reverted" | "conflict" | string;
  toolName: string;
  timestamp: string;
  beforeExists: boolean;
  afterExists: boolean;
  additions: number;
  deletions: number;
  unifiedDiff: string;
  truncated: boolean;
  reversible: boolean;
}

export interface LocalReviewSnapshot {
  workspacePath: string;
  ledgerRoot: string;
  files: LocalReviewFileChange[];
  recordCount: number;
}

export const gitStatus = () => invoke<GitWorkspaceSnapshot>("git_status");
export const gitInitialize = () => invoke<GitWorkspaceSnapshot>("git_initialize");
export const gitStage = (paths: string[]) =>
  invoke<GitWorkspaceSnapshot>("git_stage", { paths });
export const gitUnstage = (paths: string[]) =>
  invoke<GitWorkspaceSnapshot>("git_unstage", { paths });
export const gitCommit = (message: string) =>
  invoke<GitWorkspaceSnapshot>("git_commit", { message });
export const gitBranchCreate = (name: string) =>
  invoke<GitWorkspaceSnapshot>("git_branch_create", { name });
export const gitBranchSwitch = (name: string) =>
  invoke<GitWorkspaceSnapshot>("git_branch_switch", { name });
export const gitDiff = (path: string, staged: boolean) =>
  invoke<GitDiffView>("git_diff", { path, staged });
export const localReviewStatus = () =>
  invoke<LocalReviewSnapshot>("local_review_status");

/**
 * Three-way merge performed by `git merge-file`.
 *
 * Neither this nor `textDiffLines` consults a repository: Git's `merge-file`
 * and `diff --no-index` work on loose files, so the user's index, HEAD and
 * history are never read or written. Both are safe on projects that are not
 * repositories at all.
 */
export interface TextMergeResult {
  /** Merged text; carries `<<<<<<<` markers when `clean` is false. */
  content: string;
  conflicts: number;
  clean: boolean;
}
export const textThreeWayMerge = (
  base: string,
  local: string,
  incoming: string,
  pathHint: string,
) => invoke<TextMergeResult>("text_three_way_merge", { base, local, incoming, pathHint });

export interface TextDiffLine {
  kind: "context" | "added" | "removed";
  text: string;
  oldLine: number | null;
  newLine: number | null;
}
export interface TextDiffHunk {
  oldStart: number;
  /** Zero means oldStart is an insertion boundary, not a one-based line. */
  oldLines?: number;
  newStart: number;
  /** Zero means newStart is a deletion boundary, not a one-based line. */
  newLines?: number;
  /** The enclosing `\section{...}` Git's tex driver attributes the hunk to. */
  header: string;
  lines: TextDiffLine[];
}
export interface TextDiffResult {
  added: number;
  removed: number;
  hunks: TextDiffHunk[];
  beforeLineCount?: number;
  afterLineCount?: number;
  beforeEndsWithNewline?: boolean;
  afterEndsWithNewline?: boolean;
  tooLargeToChunk: boolean;
}
export const textDiffLines = (
  before: string,
  after: string,
  pathHint: string,
  contextLines?: number,
) => invoke<TextDiffResult>("text_diff_lines", { before, after, pathHint, contextLines });
export const projectsReorder = (projectIds: string[]) =>
  invoke<ProjectView>("projects_reorder", { projectIds });

// Durable compute jobs. Chat, Code, and automation callers all use this same
// API; transport selection is a job target, not a separate execution model.
export const computeNodeConfigGet = () =>
  invoke<ComputeNodeConfig>("compute_node_config_get");
export const computeNodeConfigSet = (
  acceptRemoteJobs: boolean,
  acceptRemoteAgentChats: boolean,
  maxParallelJobs: number,
  // Omitted means unchanged rather than off, so a caller that does not manage
  // the brokered-image switches cannot silently disable them.
  acceptImageHelp?: boolean,
  imageHelpDailyLimit?: number,
  preferImageHelp?: boolean,
  acceptBatchJobs?: boolean,
  ownerPolicy?: ComputeNodeConfig["ownerPolicy"],
  pauseOnBattery?: boolean,
) => invoke<ComputeNodeConfig>("compute_node_config_set", {
  acceptRemoteJobs,
  acceptRemoteAgentChats,
  maxParallelJobs,
  acceptImageHelp,
  imageHelpDailyLimit,
  preferImageHelp,
  acceptBatchJobs,
  ownerPolicy,
  pauseOnBattery,
});
export const imageAssistPublish = (
  displayName?: string,
  location?: { label: string; latitude: number; longitude: number },
) => invoke<boolean>("image_assist_publish", { displayName, location });
export const imageAssistRoster = () => invoke<void>("image_assist_roster");
export const imageAssistDecide = (matchId: string, accept: boolean) =>
  invoke<void>("image_assist_decide", { matchId, accept });
export const imageAssistConsent = (consentId: string, approve: boolean) =>
  invoke<void>("image_assist_consent", { consentId, approve });
export const computePeersList = () =>
  invoke<ComputePeer[]>("compute_peers_list");
export const computePeerConnect = (nodeId: string) =>
  invoke<void>("compute_peer_connect", { nodeId });
export const computePairingClaim = (pairingLink: string) =>
  invoke<ComputePairingClaim>("compute_pairing_claim", {
    input: { pairingLink },
  });
export const computePairingComplete = (pairingId: string) =>
  invoke<ComputePairingClaim>("compute_pairing_complete", { pairingId });
export const computePeerRevoke = (nodeId: string) =>
  invoke<void>("compute_peer_revoke", { nodeId });
export const computeCapabilities = () =>
  invoke<ComputeNodeCapabilities>("compute_capabilities");
export const computeJobsList = () =>
  invoke<ComputeJobRecord[]>("compute_jobs_list");
export const computeEventsAfter = (jobId: string, afterSequence = 0) =>
  invoke<ComputeJobEvent[]>("compute_events_after", {
    input: { jobId, afterSequence },
  });
export const computeReadLog = (
  jobId: string,
  stream: ComputeLogStream,
  offset = 0,
  maxBytes?: number,
) => invoke<{ text: string; nextOffset: number }>("compute_read_log", {
  input: { jobId, stream, offset, maxBytes: maxBytes ?? null },
});
export const computeSubmit = (input: ComputeSubmitInput) =>
  invoke<ComputeJobRecord>("compute_submit", { input });
export const computeCancel = (jobId: string) =>
  invoke<ComputeJobRecord>("compute_cancel", { jobId });
export const onComputeJobEvent = (handler: (event: ComputeJobEvent) => void) =>
  listen<ComputeJobEvent>("compute-job-event", (event) => handler(event.payload));
export const onComputePeerEvent = (handler: (event: ComputePeerEvent) => void) =>
  listen<ComputePeerEvent>("compute-peer-event", (event) => handler(event.payload));
export const remoteAgentWorkspace = (nodeId: string) =>
  invoke<RemoteAgentWorkspace>("remote_agent_workspace", { nodeId });
export const remoteAgentSessionCreate = (
  nodeId: string,
  projectId: string,
  projectName: string,
) => invoke<RemoteAgentSession>("remote_agent_session_create", {
  input: { nodeId, projectId, projectName },
});
export const remoteAgentSessions = (
  nodeId: string,
  projectId: string,
  projectName: string,
) => invoke<RemoteAgentSessions>("remote_agent_sessions", {
  input: { nodeId, projectId, projectName },
});
export const remoteAgentSessionOpen = (
  nodeId: string,
  projectId: string,
  projectName: string,
  sessionId: string,
) => invoke<RemoteAgentTranscript>("remote_agent_session_open", {
  input: { nodeId, projectId, projectName, sessionId },
});
export const remoteAgentModelOptions = (
  nodeId: string,
  projectId: string,
  sessionId: string,
) => invoke<RemoteAgentModelSelection>("remote_agent_model_options", {
  input: { nodeId, projectId, projectName: "", sessionId },
});
export const remoteAgentModelSet = (
  nodeId: string,
  projectId: string,
  sessionId: string,
  model: string,
) => invoke<RemoteAgentModelSelection>("remote_agent_model_set", {
  input: { nodeId, projectId, sessionId, model },
});
export const remoteAgentChatSend = (input: {
  nodeId: string;
  localSessionId: string;
  projectId: string;
  remoteSessionId: string;
  message: string;
}) => invoke<string>("remote_agent_chat_send", { input });
export const remoteAgentChatCancel = (localSessionId: string) =>
  invoke<void>("remote_agent_chat_cancel", { localSessionId });

// Remote control (P0/P1). These commands configure the desktop-side agent;
// the network transport itself never becomes a frontend-invokable API.
export const remoteControlStatus = () => invoke<RemoteControlStatus>("remote_control_status");
export const remoteControlCreateInvitation = () =>
  invoke<RemoteInvitationResult>("remote_control_create_invitation");
/** Destructive: discards every existing pairing. Only call after explicit consent. */
export const remoteControlResetIdentity = () =>
  invoke<RemoteInvitationResult>("remote_control_reset_identity");
/** Relabels this computer everywhere it appears, including the account's web list. */
export const remoteControlSetDeviceName = (deviceName: string) =>
  invoke<RemoteControlStatus>("remote_control_set_device_name", { deviceName });
export const remoteControlDisable = () => invoke<RemoteControlStatus>("remote_control_disable");
export const remoteControlDevices = () => invoke<RemoteDevice[]>("remote_control_devices");
export const remoteControlPendingPairing = (pairingId: string) =>
  invoke<RemotePendingPairing | null>("remote_control_pending_pairing", { pairingId });
export const remoteControlApprovePairing = (input: RemotePairingApprovalInput) =>
  invoke<RemoteDevice>("remote_control_approve_pairing", { input });
export const remoteControlDiscardPairing = (pairingId: string) =>
  invoke<void>("remote_control_discard_pairing", { pairingId });
export const remoteControlRevokeDevice = (deviceId: string) =>
  invoke<void>("remote_control_revoke_device", { deviceId });

// P2 WebRTC bridge. These are intentionally narrow renderer-to-Rust calls:
// the renderer handles browser RTC APIs, while Rust retains transport keys,
// pairing authorization, replay windows, and the gateway bearer credential.
export const remoteControlP2pPending = () =>
  invoke<RemoteP2pPendingSnapshot>("remote_control_p2p_pending");
export const remoteControlP2pOffer = (input: RemoteP2pOfferInput) =>
  invoke<void>("remote_control_p2p_offer", { input });
export const remoteControlP2pAnswer = (input: RemoteP2pAnswerInput) =>
  invoke<void>("remote_control_p2p_answer", { input });
export const remoteControlP2pIceCandidate = (input: RemoteP2pIceCandidateInput) =>
  invoke<void>("remote_control_p2p_ice_candidate", { input });
export const remoteControlP2pIceComplete = (input: RemoteP2pSessionInput) =>
  invoke<void>("remote_control_p2p_ice_complete", { input });
export const remoteControlP2pOpened = (input: RemoteP2pSessionInput) =>
  invoke<void>("remote_control_p2p_opened", { input });
export const remoteControlP2pFailed = (input: RemoteP2pFailureInput) =>
  invoke<void>("remote_control_p2p_failed", { input });
export const remoteControlP2pFrame = (input: RemoteP2pDataInput) =>
  invoke<void>("remote_control_p2p_frame", { input });
export const remoteControlP2pClosed = (input: RemoteP2pSessionInput) =>
  invoke<void>("remote_control_p2p_closed", { input });

// ── Settings / Skills / Sessions (P1) ─────────────────────────────────────────

export const configGet = () => invoke<ConfigView>("config_get");
export const configSet = (patch: ConfigPatch) =>
  invoke<ConfigView>("config_set", { patch });
export const memoryStatus = () => invoke<MemoryStatusView>("memory_status");
export const memoryV2Status = () => invoke<MemoryV2StatusView>("memory_v2_status");
export const memoryLessonsStatus = () =>
  invoke<MemoryLessonsView>("memory_lessons_status");
export const memoryLessonsSetEnabled = (enabled: boolean) =>
  invoke<void>("memory_lessons_set_enabled", { enabled });
export const memoryLessonDelete = (lessonId: string) =>
  invoke<boolean>("memory_lesson_delete", { lessonId });
export const memoryLessonSetActive = (lessonId: string, active: boolean) =>
  invoke<boolean>("memory_lesson_set_active", { lessonId, active });
export const memoryV2ConfirmR3 = (atomId: string) =>
  invoke<boolean>("memory_v2_confirm_r3", { atomId });
export const memoryV2PendingR3 = () =>
  invoke<MemoryV2AtomView[]>("memory_v2_pending_r3");
export const memoryV2Wake = () => invoke<void>("memory_v2_wake");
export const memoryV2HistoryPreview = () =>
  invoke<MemoryV2HistoryPreview>("memory_v2_history_preview");
export const memoryV2ImportHistory = () =>
  invoke<MemoryV2HistoryImportResult>("memory_v2_import_history");
export const memoryV2RescreenRejected = () =>
  invoke<number>("memory_v2_rescreen_rejected");
export const memoryV2StartBuild = (model?: string) =>
  invoke<MemoryV2BuildStart>("memory_v2_start_build", { model });
export const memoryV2BuildProgress = () =>
  invoke<MemoryV2BuildProgress>("memory_v2_build_progress");
export const memoryExplorerSnapshot = (limit = 50) =>
  invoke<MemoryExplorerSnapshot>("memory_explorer_snapshot", { limit });
export const memoryRecallPreview = (query: string) =>
  invoke<import("../types").MemoryRecallPreview>("memory_recall_preview", { query });
export const memoryGovernanceSearch = (query: string, limit = 10) =>
  invoke<MemoryGovernanceHit[]>("memory_governance_search", { query, limit });
export const memoryGovernanceReadScenario = (path: string) =>
  invoke<string | null>("memory_governance_read_scenario", { path });
export const memoryExport = () => invoke<string>("memory_export");

// Managed desktop login (NewAPI) is distinct from the passwordless remote
// pairing gateway. These calls are used only by the desktop login shell.
export interface NewApiLoginResult {
  /** OpenAI-compatible base URL for the executor (`<base>/v1`). */
  baseUrl: string;
  model: string;
  // The downstream key never reaches the webview; the backend keeps it in the
  // OS credential store.
}

export interface NewApiAuthStatus {
  registerEnabled: boolean;
  passwordRegisterEnabled: boolean;
  passwordLoginEnabled: boolean;
  emailVerification: boolean;
  turnstileCheck: boolean;
  turnstileSiteKey: string;
  userAgreementEnabled: boolean;
  privacyPolicyEnabled: boolean;
}

export interface NewApiUsageLogEntry {
  id: string;
  createdAt: number;
  model: string;
  tokenName: string;
  channel: string;
  requestId: string;
  upstreamRequestId: string;
  promptTokens: number;
  completionTokens: number;
  totalTokens: number;
  quota: number;
  status: string;
  typeLabel: string;
}

export interface NewApiUsageLogPage {
  items: NewApiUsageLogEntry[];
  total: number;
  page: number;
  pageSize: number;
}

export interface NewApiAccount {
  username: string;
  displayName: string;
  role?: number;
  isAdmin?: boolean;
  subscriptionName?: string;
  subscriptionDesc?: string;
  subscriptionQuota?: number;
  subscriptionUsedQuota?: number;
  group: string;
  groupDesc: string;
  groupRatio: string;
  quota: number;
  usedQuota: number;
  models: string[];
  model: string;
}

export const newapiAuthStatus = (baseUrl: string) =>
  invoke<NewApiAuthStatus>("newapi_auth_status", { baseUrl });
export const newapiLogout = () => invoke<void>("newapi_logout");
export const newapiLogin = (
  baseUrl: string,
  model: string,
  username: string,
  password: string,
  twoFactorCode?: string,
) => invoke<NewApiLoginResult>("newapi_login", { baseUrl, model, username, password, twoFactorCode });
export const newapiRegister = (input: {
  baseUrl: string;
  username: string;
  password: string;
  email?: string;
  verificationCode?: string;
  affCode?: string;
  turnstile?: string;
}) => invoke<void>("newapi_register", { input });
export const newapiSendVerification = (input: {
  baseUrl: string;
  email: string;
  turnstile?: string;
}) => invoke<void>("newapi_send_verification", { input });
export const newapiModels = () => invoke<string[]>("newapi_models").then((models) => {
  notifyChatModelsUpdated({ refreshPricing: true });
  return models;
});
export const newapiModelPricing = () => invoke<ModelPricingCatalog>("newapi_model_pricing");

export interface PaymentOffer {
  group: "go" | "plus" | "pro";
  planId: number;
  priceFen: number;
  totalAmount: number;
  originalFen: number;
  promotionFen: number | null;
  studentFen: number | null;
  priceKind: "original" | "promotion" | "student";
  revision: number;
}

export interface PaymentCatalog {
  userId: number;
  purchaseEnabled: boolean;
  pagePayEnabled: boolean;
  studentCheckUnavailable: boolean;
  offers: PaymentOffer[];
}

export interface PaymentSelection {
  userId: number;
  group: PaymentOffer["group"];
  expectedRevision: number;
  expectedFen: number;
  priceKind: PaymentOffer["priceKind"];
}

export interface PaymentCheckout {
  cashierUrl: string;
  tradeNo: string;
}

export const newapiPaymentCatalog = () => invoke<PaymentCatalog>("newapi_payment_catalog");
export const newapiPaymentCheckout = (selection: PaymentSelection) =>
  invoke<PaymentCheckout>("newapi_payment_checkout", { selection });

let newapiBootstrapInFlight: { session: number; promise: Promise<NewApiAccount> } | null = null;

/**
 * AuthenticatedRoot and App both bootstrap the account during startup. Keep
 * those overlapping requests on one native call so macOS does not receive
 * two Keychain reads for the same refresh credential.
 */
export const newapiBootstrap = (): Promise<NewApiAccount> => {
  const session = getAccountSessionRevision();
  if (!newapiBootstrapInFlight || newapiBootstrapInFlight.session !== session) {
    const promise = invoke<NewApiAccount>("newapi_bootstrap")
      .then((account) => {
        // The native command has persisted the reachable model catalog. Startup
        // and App's background account refresh must update Chat just as Settings
        // does, including a successful empty catalog after access is removed.
        if (getAccountSessionRevision() === session) notifyChatModelsUpdated();
        return account;
      })
      .finally(() => {
        if (newapiBootstrapInFlight?.promise === promise) newapiBootstrapInFlight = null;
      });
    newapiBootstrapInFlight = { session, promise };
  }
  return newapiBootstrapInFlight.promise;
};
export const newapiUsageLogs = (page: number, pageSize: number) =>
  invoke<NewApiUsageLogPage>("newapi_usage_logs", { page, pageSize });

export const profileStats = () => invoke<ProfileStats>("profile_stats");

export const appUpdateCheck = async (isChina: boolean): Promise<AppUpdateInfo> => {
  if (!isTauri()) return { available: false };
  return tauriInvoke<AppUpdateInfo>("app_update_check", { isChina });
};
export const appUpdateDownloadAndInstall = async (
  isChina: boolean,
  onProgress?: (progress: AppUpdateProgress) => void,
): Promise<AppUpdateInstallResult> => {
  if (!isTauri()) return { installed: false };
  const progress = new Channel<AppUpdateProgress>();
  progress.onmessage = (event) => onProgress?.(event);
  return tauriInvoke<AppUpdateInstallResult>("app_update_download_and_install", {
    isChina,
    onProgress: progress,
  });
};

export const appRelaunch = async () => {
  if (!isTauri()) return;
  const { relaunch } = await import("@tauri-apps/plugin-process");
  await relaunch();
};
export const scheduledTasksList = () =>
  invoke<ScheduledTask[]>("scheduled_tasks_list");
export const scheduledTaskCreate = (input: ScheduledTaskInput) =>
  invoke<ScheduledTask>("scheduled_task_create", { input });
export const scheduledTaskUpdate = (id: string, input: ScheduledTaskInput) =>
  invoke<ScheduledTask>("scheduled_task_update", { id, input });
export const scheduledTaskSetStatus = (id: string, status: "active" | "paused") =>
  invoke<ScheduledTask>("scheduled_task_set_status", { id, status });
export const scheduledTaskDelete = (id: string) =>
  invoke<void>("scheduled_task_delete", { id });
/** What a rule would do, without saving it — the editor's live preview. */
export const scheduledTaskPreview = (input: ScheduledTaskInput) =>
  invoke<ScheduledTaskPreview>("scheduled_task_preview", { input });
/** Delivery records joined to the work-task cards they produced. */
export const scheduledTaskHistory = (id: string, limit?: number) =>
  invoke<ScheduledDeliveryHistory>("scheduled_task_history", { id, limit: limit ?? null });
/** Queue one run now, outside the rule; refused while a run is in flight. */
export const scheduledTaskRunNow = (id: string) =>
  invoke<ScheduledTask>("scheduled_task_run_now", { id });
export const onScheduledTasksChanged = (handler: () => void) =>
  listen("scheduled-tasks-changed", () => handler());
/** The user's answer on a scheduled-task card in the Chat (main window only). */
export const chatScheduleApprovalRespond = (toolUseId: string, digest: string, approve: boolean) =>
  invoke<void>("chat_schedule_approval_respond", { toolUseId, digest, approve });
/** The user's answer on a `JobStart` card in the Chat (main window only). */
export const bulkJobApprovalRespond = (toolUseId: string, digest: string, approve: boolean) =>
  invoke<void>("bulk_job_approval_respond", { toolUseId, digest, approve });
/** The current project's bulk jobs, newest first. */
export const bulkJobsList = () => invoke<BulkJob[]>("bulk_jobs_list");
export const bulkJobItems = (jobId: string, status?: BulkJobItemStatus | null, offset = 0, limit = 100) =>
  invoke<BulkJobItem[]>("bulk_job_items", { jobId, status: status ?? null, offset, limit });
export type BulkJobAction = "pause" | "resume" | "cancel" | "retry_failed";
export const bulkJobControl = (jobId: string, action: BulkJobAction) =>
  invoke<BulkJob>("bulk_job_control", { jobId, action });
export const onBulkJobsChanged = (handler: (event: { projectId: string; jobId: string }) => void) =>
  listen<{ projectId: string; jobId: string }>("bulk-jobs-changed", (e) => handler(e.payload));
export const mcpConfigGet = () => invoke<McpConfigView>("mcp_config_get");
export const mcpConfigSet = (servers: McpStdioServerInput[]) =>
  invoke<McpConfigView>("mcp_config_set", { servers });
export const mcpConfigTest = () => invoke<McpTestResult>("mcp_config_test");

const PREVIEW_ORACLE_WEB_STATUS: OracleWebStatusView = {
  runtime: {
    status: "missing",
    source: "none",
    version: null,
    commandPath: null,
    nodePath: null,
    installSupported: false,
    message: "Oracle is an optional runtime and is not installed in browser preview mode.",
  },
  browsers: [
    {
      id: "edge-preview",
      name: "Microsoft Edge",
      kind: "edge",
      path: "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
      recommended: true,
    },
  ],
  accounts: [],
  consultAccountId: null,
  reviewerAccountId: null,
  imageAccountId: null,
  dataDir: "~/.config/SomniQ/oracle-web",
};

export const oracleWebStatus = () =>
  !hasNativeBackend()
    ? Promise.resolve(structuredClone(PREVIEW_ORACLE_WEB_STATUS))
    : invoke<OracleWebStatusView>("oracle_web_status");
export const oracleWebRuntimeInstall = () =>
  invoke<OracleWebStatusView>("oracle_web_runtime_install");
export const oracleWebAccountCreate = (input: OracleWebAccountCreateInput) =>
  invoke<OracleWebStatusView>("oracle_web_account_create", { input });
export const oracleWebAccountLogin = (accountId: string) =>
  invoke<OracleWebLoginLaunchView>("oracle_web_account_login", { accountId });
export const oracleWebAccountModelSet = (input: OracleWebAccountModelSetInput) =>
  invoke<OracleWebAccountView>("oracle_web_account_model_set", { input });
export const oracleWebAccountRemove = (accountId: string) =>
  invoke<OracleWebStatusView>("oracle_web_account_remove", { accountId });
export const oracleWebRoleSet = (input: OracleWebRoleSetInput) =>
  invoke<OracleWebStatusView>("oracle_web_role_set", { input });

// ── Mail (Gmail API + Microsoft Graph) ────────────────────────────────────────

export const mailAccountsGet = () => invoke<MailAccount[]>("mail_accounts_get");
export const mailConnect = (provider: "gmail" | "outlook", readOnly = false) =>
  invoke<MailAccount>("mail_connect", { provider, readOnly });
export const mailAutoconfig = (email: string) =>
  invoke<MailAutoconfigResult>("mail_autoconfig", { email });
export const mailGenericTest = (input: GenericMailAccountInput) =>
  invoke<GenericMailTestResult>("mail_generic_test", { input });
export const mailGenericConnect = (input: GenericMailAccountInput) =>
  invoke<MailAccount>("mail_generic_connect", { input });
export const mailDisconnect = (accountId: string) =>
  invoke<MailAccount[]>("mail_disconnect", { accountId });
export const mailFolders = (accountId: string) =>
  invoke<MailFolder[]>("mail_folders", { accountId });
export const mailList = (
  accountId: string,
  folder: string,
  query: string,
  pageToken?: string | null,
) =>
  invoke<MailMessageList>("mail_list", {
    accountId,
    folder,
    query,
    pageToken: pageToken ?? null,
  });
export const mailRead = (accountId: string, messageId: string) =>
  invoke<MailMessageFull>("mail_read", { accountId, messageId });
export const mailModify = (
  accountId: string,
  messageId: string,
  patch: MailModifyPatch,
) => invoke<void>("mail_modify", { accountId, messageId, patch });
export const mailSend = (accountId: string, draft: MailDraft) =>
  invoke<void>("mail_send", { accountId, draft });
export const onMailNewMessage = (handler: (event: MailNewMessageEvent) => void) =>
  listen<MailNewMessageEvent>("mail-new-message", (e) => handler(e.payload));

export interface RemoteChatSessionUpdatedEvent {
  sessionId: string;
  messageId?: string;
  phase?: "created" | "started" | "activity" | "delta" | "completed" | "cancelled" | "error";
  message?: string;
  activity?: "preparing" | "compacting" | "thinking" | "tool";
  delta?: string;
  text?: string;
  error?: string;
  persisted?: boolean;
  /** The backend also emitted ordinary `chat-*` events for this turn. */
  desktopMirrored?: boolean;
}

export interface ChatUiSessionUpdatedEvent {
  sessionId: string;
  operation: "saved" | "deleted";
  latestUserTurnId?: string | null;
  assistantComplete?: boolean;
  contextTokens?: number | null;
  contextTokensUserTurnId?: string | null;
}

/** Keeps multiple desktop windows on the same persisted Chat projection. */
export const onChatUiSessionUpdated = (
  handler: (event: ChatUiSessionUpdatedEvent) => void,
) => listen<ChatUiSessionUpdatedEvent>("chat-ui-session-updated", (event) => handler(event.payload));

export const onRemoteChatSessionUpdated = (
  handler: (event: RemoteChatSessionUpdatedEvent) => void,
) => listen<RemoteChatSessionUpdatedEvent>("remote-chat-session-updated", (e) => handler(e.payload));

/** Emitted after a project is switched locally or by a paired phone. */
export const onProjectChanged = (handler: () => void) =>
  listen("project-changed", () => handler());

export const skillsList = () => invoke<SkillMeta[]>("skills_list");
export const skillView = (name: string) =>
  invoke<string>("skill_view", { name });
export const pptMasterStatus = () =>
  invoke<PptMasterStatus>("ppt_master_status");
// ── Work tasks ───────────────────────────────────────────────────────────────
// Every command resolves the ACTIVE project on the backend, so the board never
// passes a project id that could go stale between a switch and a click.
export const workTaskList = () => invoke<WorkTask[]>("work_task_list");
/** The rows plus the revision they were read at. Prefer this over
 *  `workTaskList`: without the revision the board cannot tell a change event
 *  describing state it already has from one describing state it is missing. */
export const workTaskSnapshot = () =>
  invoke<WorkTaskSnapshot>("work_task_snapshot");
export interface WorkTaskChangedEvent {
  projectId: string;
  /** Store revision this change produced. Monotonic per project. */
  revision: number;
}
export const onWorkTaskChanged = (handler: (event: WorkTaskChangedEvent) => void) =>
  listen<WorkTaskChangedEvent>("work-task-changed", (event) => handler(event.payload));
export const workTaskCreate = (title: string, prompt: string, model?: string | null, origin?: WorkTaskOrigin | null) =>
  invoke<WorkTask>("work_task_create", { title, prompt, model: model ?? null, origin: origin ?? null });
/** Create and queue in one step — the board's default, because a task someone
 *  just described is meant to run. */
export const workTaskCreateAndStart = (
  title: string,
  prompt: string,
  model?: string | null,
  origin?: WorkTaskOrigin | null,
) =>
  invoke<WorkTask>("work_task_create_and_start", {
    title,
    prompt,
    model: model ?? null,
    origin: origin ?? null,
  });
export const workTaskUpdate = (
  taskId: string,
  patch: { title?: string; prompt?: string; model?: string | null },
) => invoke<WorkTask>("work_task_update", { taskId, ...patch });
export const workTaskDelete = (taskId: string) =>
  invoke<void>("work_task_delete", { taskId });
export const workTaskStart = (taskId: string) =>
  invoke<WorkTask>("work_task_start", { taskId });
/** Stop and keep everything: the checkout and the transcript both survive, so
 *  `workTaskResume` continues the same attempt instead of restarting it. */
export const workTaskPause = (taskId: string) =>
  invoke<WorkTask>("work_task_pause", { taskId });
export const workTaskResume = (taskId: string) =>
  invoke<WorkTask>("work_task_resume", { taskId });
/** Answer the question a task is parked on. The blocked turn resumes in place
 *  with the answer as its tool result. */
export const workTaskReply = (taskId: string, answer: string) =>
  invoke<WorkTask>("work_task_reply", { taskId, answer });
export const workTaskCancel = (taskId: string) =>
  invoke<WorkTask>("work_task_cancel", { taskId });
export const workTaskReturnToTodo = (taskId: string) =>
  invoke<WorkTask>("work_task_return_to_todo", { taskId });
export const workTaskAccept = (taskId: string) =>
  invoke<WorkTask>("work_task_accept", { taskId });
/** What the task produced, as a structured file list. Recovers a snapshot for
 *  cards that predate structured review. */
export const workTaskReviewSnapshot = (taskId: string) =>
  invoke<WorkTaskReviewSnapshot>("work_task_review_snapshot", { taskId });
/** Patch text for the whole result, or for one file of it. Reading one file at
 *  a time is what keeps a large result reviewable — the whole-diff cap
 *  truncates without saying which files it dropped. */
export const workTaskReviewPatch = (taskId: string, path?: string) =>
  invoke<string>("work_task_review_patch", { taskId, path: path ?? null });
/** Copy a deliverable out of SomniQ's store. Standalone deliverables are never
 *  merged, so this is how they leave at all. */
export const workTaskArtifactExport = (
  taskId: string,
  artifactId: string,
  destination: string,
) =>
  invoke<WorkTask>("work_task_artifact_export", { taskId, artifactId, destination });

// Both reject with a structured `PptMasterError`, not a string. Callers must
// not stringify the rejection — see `pptMasterErrorText` in extensions/i18n.ts.
export const pptMasterInstall = () =>
  invoke<PptMasterStatus>("ppt_master_install");
export const pptMasterUninstall = () =>
  invoke<PptMasterStatus>("ppt_master_uninstall");
export const pptMasterDecksList = () =>
  invoke<PptMasterDeck[]>("ppt_master_decks_list");

export const sessionsList = () => invoke<SessionSummary[]>("sessions_list");
export const chatUiSessionsList = <T>() => invoke<T[]>("chat_ui_sessions_list");
export const chatUiSessionLoad = <T>(id: string) =>
  invoke<T>("chat_ui_session_load", { id });
export const chatUiTurnLoad = <T>(id: string, turnIndex: number) =>
  invoke<T>("chat_ui_turn_load", { id, turnIndex });
export const chatUiSessionSave = <T>(session: T) =>
  invoke<void>("chat_ui_session_save", { session });
export const chatUiSessionDelete = (id: string) =>
  invoke<void>("chat_ui_session_delete", { id });
export const chatUiSessionsSave = <T>(sessions: T[]) =>
  invoke<void>("chat_ui_sessions_save", { sessions });
export const chatTasksGet = (sessionId: string, projectId?: string) =>
  invoke<ChatTodoItem[]>("chat_tasks_get", { sessionId, projectId: projectId ?? null });

// Durable, project-local research workflows.
export const reviewWorkflowsList = <T>() =>
  invoke<T>("review_workflows_list");
export const reviewWorkflowLoad = <T>(id: string) =>
  invoke<T>("review_workflow_load", { id });
export const reviewWorkflowCreate = <T>(input: unknown) =>
  invoke<T>("review_workflow_create", { input });
export const reviewWorkflowSave = <T>(input: unknown) =>
  invoke<T>("review_workflow_save", { input });
export const reviewWorkflowDriveOnce = <T>(input: unknown) =>
  invoke<T>("review_workflow_drive_once", { input });
export const reviewWorkflowSubmitScopePlan = <T>(input: unknown) =>
  invoke<T>("review_workflow_submit_scope_plan", { input });
export const reviewWorkflowConfirmScopePlan = <T>(input: unknown) =>
  invoke<T>("review_workflow_confirm_scope_plan", { input });
export const reviewWorkflowResetScopePlan = <T>(input: unknown) =>
  invoke<T>("review_workflow_reset_scope_plan", { input });
export const reviewWorkflowTranscript = (runId: string) =>
  invoke<ChatEventsReplay>("review_workflow_transcript", { runId });
export interface ReviewWorkflowTurnResponse {
  text: string;
  model: string;
  sessionId: string;
}
export interface ReviewWorkflowTurnProgressEvent {
  runId: string;
  sessionId: string;
  actionId: string;
  stageId: string;
  actor: string;
  phase: "started" | "text" | "thinking" | "tool" | "completed" | "failed";
  text?: string | null;
  model?: string | null;
}
export interface ReviewWorkflowSessionUpdatedEvent {
  runId: string;
  sessionId: string;
  projectId: string;
}
export const reviewWorkflowExecutorTurn = (input: unknown) =>
  invoke<ReviewWorkflowTurnResponse>("review_workflow_executor_turn", { input });
export const reviewWorkflowDiscuss = (input: unknown) =>
  invoke<ReviewWorkflowTurnResponse>("review_workflow_discuss", { input });
export const reviewWorkflowReviewerTurn = (input: unknown) =>
  invoke<string>("review_workflow_reviewer_turn", { input });
export const listenReviewWorkflowTurnProgress = (
  handler: (event: ReviewWorkflowTurnProgressEvent) => void,
) => listen<ReviewWorkflowTurnProgressEvent>(
  "workflow-turn-progress",
  (event) => handler(event.payload),
);
export const listenReviewWorkflowSessionUpdated = (
  handler: (event: ReviewWorkflowSessionUpdatedEvent) => void,
) => listen<ReviewWorkflowSessionUpdatedEvent>(
  "workflow-session-updated",
  (event) => handler(event.payload),
);
export const reviewWorkflowLeaseAcquire = <T>(id: string, ownerTurnId: string) =>
  invoke<T>("review_workflow_lease_acquire", { id, ownerTurnId });
export const reviewWorkflowLeaseRelease = <T>(id: string, ownerTurnId: string) =>
  invoke<T>("review_workflow_lease_release", { id, ownerTurnId });
export const reviewWorkflowRename = <T>(id: string, title: string) =>
  invoke<T>("review_workflow_rename", { id, title });
export const reviewWorkflowDelete = (id: string) =>
  invoke<void>("review_workflow_delete", { id });

// ── Literature library ────────────────────────────────────────────────────────

export const literatureLoad = <T>(options?: { projectId: string | null; knownRevision: string }) =>
  invoke<T>("literature_load", options);
export const literatureLibraryModel = <T>(projectId?: string | null) =>
  invoke<T>("literature_library_model", { projectId: projectId ?? null });
export const literatureUpdateCollections = <T>(collections: unknown, projectId?: string | null) =>
  invoke<T>("literature_update_collections", { collections, projectId: projectId ?? null });
export const literaturePreferences = <T>(projectId?: string | null) =>
  invoke<T>("literature_preferences", { projectId: projectId ?? null });
export const literatureSetPreferences = <T>(preferences: unknown, projectId?: string | null) =>
  invoke<T>("literature_set_preferences", { preferences, projectId: projectId ?? null });
export const literatureRenameAttachments = <T>(
  recordIds: string[],
  dryRun: boolean,
  projectId?: string | null,
) => invoke<T>("literature_rename_attachments", { recordIds, dryRun, projectId: projectId ?? null });
export const literatureUpdateRelations = <T>(
  recordId: string,
  relations: unknown,
  projectId?: string | null,
) => invoke<T>("literature_update_relations", { recordId, relations, projectId: projectId ?? null });
export const literatureUpdateItem = <T>(itemId: string, patch: unknown, projectId?: string | null) =>
  invoke<T>("literature_update_item", { itemId, patch, projectId: projectId ?? null });
export const literatureCreateItem = <T>(item: unknown, projectId?: string | null) =>
  invoke<T>("literature_create_item", { item, projectId: projectId ?? null });
export const literatureTrashItems = <T>(itemIds: string[], projectId?: string | null) =>
  invoke<T>("literature_trash_items", { itemIds, projectId: projectId ?? null });
export const literatureRestoreItems = <T>(itemIds: string[], projectId?: string | null) =>
  invoke<T>("literature_restore_items", { itemIds, projectId: projectId ?? null });
export const literaturePermanentlyDeleteItems = <T>(itemIds: string[], projectId?: string | null) =>
  invoke<T>("literature_permanently_delete_items", { itemIds, projectId: projectId ?? null });
/** `includeHealth` runs a SQLite integrity check that reads the whole database
 *  — seconds on a large library — so it stays opt-in. */
export const literatureStorageStatus = <T>(includeHealth = false) =>
  invoke<T>("literature_storage_status", { includeHealth });
export const literatureStorageBackup = <T>() => invoke<T>("literature_storage_backup");
export const literatureFullTextSearch = <T>(query: string, limit?: number, offset?: number) =>
  invoke<T>("literature_full_text_search", {
    query,
    limit: limit ?? null,
    offset: offset ?? null,
  });
export const literatureSearchProtocolCreate = <T>(protocol: unknown) =>
  invoke<T>("literature_search_protocol_create", { protocol });
export const literatureSearchProtocolPreview = <T>(protocolId: string) =>
  invoke<T>("literature_search_protocol_preview", { protocolId });
export const literatureSearchProtocolExecute = <T>(
  protocolId: string,
  confirmation: "execute",
  continueRunId?: string,
  /** Remaining corpus quota per query-variant kind for this pass. The protocol
   * ceiling still applies; `0` retires a variant that already filled its quota
   * without spending another provider page on it. */
  variantBudgets?: Record<string, number>,
  /** Caller-minted id that `literatureSearchCancel` can stop this run by. A run
   * started without one cannot be interrupted. */
  requestId?: string,
) => invoke<T>("literature_search_protocol_execute", {
  protocolId,
  confirmation,
  continueRunId: continueRunId ?? null,
  variantBudgets: variantBudgets ?? null,
  requestId: requestId ?? null,
});

/** Stops an in-flight search run at the next source, query variant, or provider
 * page boundary. Returns `false` when the id is unknown (already finished, or
 * not started yet). The run is finished as `partial`, so everything already
 * retrieved keeps its records and cursors and the protocol can be continued. */
export const literatureSearchCancel = (requestId: string) =>
  invoke<boolean>("literature_search_cancel", { requestId });
export interface LiteratureSearchProgressEvent {
  searchRunId: string;
  source: string;
  phase: string;
  message?: string;
  query?: string;
  returnedCount?: number;
  hitCount?: number;
}
export const listenLiteratureSearchProgress = (
  handler: (event: LiteratureSearchProgressEvent) => void,
) => listen<LiteratureSearchProgressEvent>(
  "literature-search-progress",
  (event) => handler(event.payload),
);
export const literatureDuplicateCandidates = <T>() => invoke<T>("literature_duplicate_candidates");
export const literatureMergeDuplicates = <T>(
  primaryRecordId: string,
  duplicateRecordId: string,
  projectId?: string | null,
) => invoke<T>("literature_merge_duplicates", { primaryRecordId, duplicateRecordId, projectId: projectId ?? null });
/** Library writes take the project id captured when the edit was made, so a
 * save that lands after a project switch still reaches the right project. */
export const literatureApplyDelta = <T>(delta: unknown, projectId?: string | null) =>
  invoke<T>("literature_apply_delta", { delta, projectId: projectId ?? null });
export const literatureImportBibliography = <T>(input: {
  sourcePath: string;
  format?: string;
}) => invoke<T>("literature_import_bibliography", { input });
export type ZoteroLocalApiState = "enabled" | "disabled" | "notRunning";
export type ZoteroSource = "localApi" | "database";
export interface ZoteroCounts {
  items: number;
  notes: number;
  standaloneNotes: number;
  standaloneAttachments: number;
  attachments: number;
  annotations: number;
  collections: number;
}
export interface ZoteroProbe {
  dataDir: string | null;
  databaseFound: boolean;
  localApi: ZoteroLocalApiState;
  /** The source an import would use now; `null` when none is usable. */
  source: ZoteroSource | null;
  counts: ZoteroCounts | null;
  blockedReason: string | null;
}
export interface ZoteroImportOptions {
  /** `copy` copies files Zotero stores into the project and keeps linked
   * files linked; `link` leaves every file where Zotero keeps it. */
  attachments?: "copy" | "link";
  dataDir?: string | null;
}
export interface ZoteroImportReport {
  source: ZoteroSource;
  imported: number;
  merged: number;
  skipped: number;
  attachments: number;
  notes: number;
  annotations: number;
  collections: number;
  standaloneNotes: number;
  standaloneAttachments: number;
  drawingAnnotations: number;
  warnings: string[];
  warningCount: number;
  total: number;
  cancelled: boolean;
}
export interface ZoteroImportProgressEvent {
  requestId: string | null;
  projectId: string | null;
  phase: "reading" | "items" | "attachments" | "saving";
  done: number;
  total: number;
}
/** Look for a local Zotero. Reads only this machine: the data directory and
 * Zotero's local API on 127.0.0.1. `withCounts` reads the library once. */
export const literatureZoteroProbe = (withCounts = false, dataDir?: string | null) =>
  invoke<ZoteroProbe>("literature_zotero_probe", { withCounts, dataDir: dataDir ?? null });
/** Import the personal Zotero library into the project it was started in.
 * Zotero's own files are never written. */
export const literatureZoteroImport = (
  projectId: string | null,
  requestId: string,
  options: ZoteroImportOptions,
) => invoke<ZoteroImportReport>("literature_zotero_import", { projectId, requestId, options });
/** Stops a Zotero import between items; what was written stays. */
export const literatureZoteroCancel = (requestId: string) =>
  invoke<boolean>("literature_zotero_cancel", { requestId });
export const listenLiteratureZoteroProgress = (
  handler: (event: ZoteroImportProgressEvent) => void,
) => listen<ZoteroImportProgressEvent>(
  "literature-zotero-progress",
  (event) => handler(event.payload),
);
export const literatureExportBibliography = <T>(input: {
  format: "bibtex" | "biblatex" | "ris" | "csl-json" | "zotero-json";
  recordIds?: string[];
}) => invoke<T>("literature_export_bibliography", { input });
export const literatureWriteBibliographyExport = (destinationPath: string, content: string) =>
  invoke<void>("literature_write_bibliography_export", { destinationPath, content });
/** Import a PDF as a record. Pass `requestId` to make it stoppable with `literatureOcrCancel`. */
export const literatureImportPdfAsRecord = <T>(sourcePath: string, title?: string, requestId?: string) =>
  invoke<T>("literature_import_pdf_as_record", { sourcePath, title: title ?? null, requestId: requestId ?? null });
export const literatureAddIdentifier = <T>(identifier: string) =>
  invoke<T>("literature_add_identifier", { identifier });
export const literatureDownloadPdf = <T>(url: string, fileName: string, projectId?: string | null) =>
  invoke<T>("literature_download_pdf", { url, fileName, projectId: projectId ?? null });
export const literatureImportPdf = <T>(sourcePath: string, fileName: string, projectId?: string | null) =>
  invoke<T>("literature_import_pdf", { sourcePath, fileName, projectId: projectId ?? null });
export const literatureImportAttachment = <T>(sourcePath: string, projectId?: string | null) =>
  invoke<T>("literature_import_attachment", { sourcePath, projectId: projectId ?? null });
export const literatureLlm = (
  system: string,
  prompt: string,
  model?: string | null,
  requestId?: string | null,
) => invoke<string>("literature_llm", {
  system,
  prompt,
  model: model ?? null,
  requestId: requestId ?? null,
});
export const literatureReviewLlm = (
  system: string,
  prompt: string,
  requestId?: string | null,
) => invoke<string>("literature_review_llm", {
  system,
  prompt,
  requestId: requestId ?? null,
});
/** Interrupts an in-flight literature/workflow model call. Resolves `false`
 *  when the request already finished or has not reached the backend yet. */
export const literatureLlmCancel = (requestId: string) =>
  invoke<boolean>("literature_llm_cancel", { requestId });
export interface LiteratureVisionImage {
  page: number;
  mimeType: "image/jpeg" | "image/png" | "image/webp";
  data: string;
  fingerprint: string;
}
export const literatureLlmVision = (
  system: string,
  prompt: string,
  images: LiteratureVisionImage[],
) => invoke<string>("literature_llm_vision", { system, prompt, images });
export interface LiteratureRagIndexResult {
  paperId: string;
  relativePath?: string;
  pageCount: number;
  ocrUsed: boolean;
  indexedForSearch: boolean;
  documentContentHash?: string;
  indexedChunks?: number;
  skippedAsCurrent?: boolean;
  parserEngine?: string;
  parserWarning?: string;
  assetCount?: number;
  stats?: {
    indexedChunks: number;
    skippedAsCurrent: boolean;
    documentContentHash: string;
  };
}
export interface LiteratureRagSearchHit {
  chunk: {
    chunkId: string;
    paperId: string;
    relativePath: string;
    pageStart: number;
    pageEnd: number;
    pageSource: "embedded" | "ocr" | "empty" | "liteparse";
    ordinalOnPage: number;
    text: string;
    contentHash: string;
    chunkerVersion: string;
  };
  retrievalScore: number;
  sourceRank?: number;
  cardRank?: number;
  assetRank?: number;
  citationRank?: number;
  metadataRank?: number;
  matchedQueries: string[];
}
export interface LiteratureRagIndexLibraryResult {
  forceRebuild: boolean;
  total: number;
  indexed: number;
  skipped: number;
  failed: number;
  results: LiteratureRagIndexResult[];
  failures: Array<{ paperId: string; relativePath: string; error: string }>;
}
export interface RetrievalCardPreview {
  chunkId: string;
  paperId: string;
  relativePath: string;
  pageStart: number;
  pageEnd: number;
  updatedAt: string;
  sourcePreview: string;
  card: {
    chunkId: string;
    sourceContentHash: string;
    questions: string[];
    concepts: string[];
    sectionHeadings: string[];
    aliases: string[];
    methods: string[];
    datasets: string[];
    metrics: string[];
    limitations: string[];
    languageTerms: string[];
    generatedBy: string;
    promptVersion: number;
  };
}
export interface LiteratureRagDatabaseStatus {
  exists: boolean;
  indexPath: string;
  relativeIndexPath: string;
  databaseBytes: number;
  documentCount: number;
  chunkCount: number;
  currentCardCount: number;
  staleCardCount: number;
  pendingCardCount: number;
  assetCount: number;
  citationMentionCount: number;
  metadataDocumentCount: number;
  cardPreviews: RetrievalCardPreview[];
}
export const literatureRagIndexPdf = (
  relativePath: string,
  paperId?: string,
) =>
  invoke<LiteratureRagIndexResult>("literature_rag_index_pdf", {
    relativePath,
    paperId: paperId ?? null,
    pages: null,
  });
export const literatureRagIndexLibrary = (forceRebuild = false) =>
  invoke<LiteratureRagIndexLibraryResult>("literature_rag_index_library", {
    forceRebuild,
  });
export const literatureRagStatus = (previewLimit = 12) =>
  invoke<LiteratureRagDatabaseStatus>("literature_rag_status", {
    previewLimit,
  });
export interface LiteratureRetrievalCardPage {
  total: number;
  offset: number;
  limit: number;
  query: string;
  cards: RetrievalCardPreview[];
}
export const literatureRagCards = (
  params: {
    query?: string;
    paperId?: string;
    offset?: number;
    limit?: number;
  } = {},
) =>
  invoke<LiteratureRetrievalCardPage>("literature_rag_cards", {
    query: params.query ?? "",
    paperId: params.paperId && params.paperId.trim() ? params.paperId : null,
    offset: params.offset ?? 0,
    limit: params.limit ?? 20,
  });
/** A library file's bytes. The app sends raw bytes (an ArrayBuffer); a number
 *  array (an older host, a test double) is accepted too. */
export const literaturePdfBytes = async (relativePath: string): Promise<Uint8Array> => {
  const raw = await invoke<ArrayBuffer | number[]>("literature_pdf_bytes", { relativePath });
  return Array.isArray(raw) ? Uint8Array.from(raw) : new Uint8Array(raw);
};
export const literatureImageOcr = (image: number[]) =>
  invoke<string>("literature_image_ocr", { image });
/** Stop an in-flight PDF import and its OCR; `false` when it already finished. */
export const literatureOcrCancel = (requestId: string) =>
  invoke<boolean>("literature_ocr_cancel", { requestId });
export const literaturePdfOpen = (relativePath: string) =>
  invoke<void>("literature_pdf_open", { relativePath });
export const literatureAttachmentOpen = (relativePath: string) =>
  invoke<void>("literature_attachment_open", { relativePath });
export interface LiteratureAttachmentStatus {
  exists: boolean;
  bytes?: number;
  mtime?: number;
}
export const literatureAttachmentStatus = (sourcePath: string) =>
  invoke<LiteratureAttachmentStatus>("literature_attachment_status", { sourcePath });
export const literatureAttachmentOpenExternal = (sourcePath: string) =>
  invoke<void>("literature_attachment_open_external", { sourcePath });
export interface LiteratureAttachmentText {
  path: string;
  sourceName: string;
  mimeType: string;
  content: string;
}
export const literatureAttachmentReadText = (relativePath: string) =>
  invoke<LiteratureAttachmentText>("literature_attachment_read_text", { relativePath });
export const literatureAttachmentReadExternalText = (sourcePath: string) =>
  invoke<LiteratureAttachmentText>("literature_attachment_read_external_text", { sourcePath });
export const literatureIndexAttachmentText = (
  recordId: string,
  attachmentId: string,
  text: string,
) => invoke<void>("literature_index_attachment_text", { recordId, attachmentId, text });

// ── Knowledge base ────────────────────────────────────────────────────────────

export const knowledgeLoad = <T>() => invoke<T>("knowledge_load");
export const knowledgeSearch = <T>(query: string, limit?: number) =>
  invoke<T>("knowledge_search", { query, limit: limit ?? null });
export interface RetrievalQueryPlan {
  originalQuery: string;
  exactTerms: string[];
  aliases: string[];
  subqueries: string[];
  entities: string[];
  answerType?: string;
}
export interface ProjectRagKnowledgeHit {
  rank: number;
  retrievalScore: number;
  matchedQueries: string[];
  knowledge: {
    id: string;
    question: string;
    answer: string;
    statement: string;
    kind?: string;
    sourcePaperId?: string;
    snippet: string;
    evidence: Array<{
      paperId: string;
      page?: number;
      quote: string;
      role?: string;
      annotationId?: string;
      evidenceId?: string;
    }>;
  };
}
export interface ProjectRagSearchResult {
  query: string;
  queryPlan: RetrievalQueryPlan;
  knowledge: {
    query: string;
    retrieval: string;
    results: ProjectRagKnowledgeHit[];
    note: string;
  };
  literature: {
    query: string;
    queryPlan: RetrievalQueryPlan;
    retrieval: string;
    results: LiteratureRagSearchHit[];
  };
  plannerWarning?: string;
  rerank: Array<{ id: string; relevance: number; reason: string }>;
}
export interface ProjectRagAnswerResult extends ProjectRagSearchResult {
  answer: string;
  review: {
    verdict: "pass" | "insufficient" | "fail" | "unavailable";
    findings: string[];
    gapQueries: string[];
  };
}
export interface RetrievalCardBuildResult {
  attempted: number;
  generated: number;
  hasMore: boolean;
  warnings: string[];
  stats: { written: number; unchanged: number; indexPath: string };
}
export const knowledgeRetrievalCardsBuild = (paperId?: string, limit?: number) =>
  invoke<RetrievalCardBuildResult>("knowledge_retrieval_cards_build", {
    paperId: paperId ?? null,
    limit: limit ?? null,
  });
/** Multi-query FTS retrieval keeps confirmed knowledge and PDF citations as separate sources. */
export const projectRagSearch = <T>(query: string, limit?: number) =>
  invoke<T>("project_rag_search", { query, limit: limit ?? null });
/** Retrieve locally, then synthesize an evidence-cited answer with SomniQ's configured executor. */
export const projectRagAnswer = (
  query: string,
  limit?: number,
) => invoke<ProjectRagAnswerResult>("project_rag_answer", {
  query,
  limit: limit ?? null,
});
export const knowledgeUpsert = <T>(points: unknown[]) =>
  invoke<T>("knowledge_upsert", { points });
export const knowledgeConfirm = (kpId: string) =>
  invoke<void>("knowledge_confirm", { kpId });
export const knowledgeReject = (kpId: string) =>
  invoke<boolean>("knowledge_reject", { kpId });
export const knowledgeGenerate = <T>(paperId: string) =>
  invoke<T>("knowledge_generate", { paperId });

const preview = <T>(value: T): Promise<T> => Promise.resolve(value);
const noopUnlisten = () => undefined;

// ── File browser ─────────────────────────────────────────────────────────────

export interface FileTreeEntry {
  name: string;
  path: string;
  isDir: boolean;
}

export interface FileText {
  path: string;
  content: string;
  bytes: number;
  /** Content fingerprint returned by the backend for optimistic save checks. */
  version?: string;
}

export type TypesetDocumentKind = "article" | "beamer" | "poster" | "report";
export type TypesetCompileState = "fresh" | "stale" | "missing";

/** A compilable LaTeX root document, rather than an included chapter file. */
export interface TypesetDocument {
  path: string;
  /** First-level folder owning this document; empty for a loose root source. */
  projectPath: string;
  title: string;
  kind: TypesetDocumentKind;
  modifiedEpochMs: number;
  compileState: TypesetCompileState;
}

/** A first-level workspace folder that holds at least one `.tex` file. */
export interface TypesetProject {
  path: string;
  name: string;
  /** Every `.tex` file below the project, chapter and include files included. */
  texFileCount: number;
  modifiedEpochMs: number;
}

export interface TypesetLibrary {
  projects: TypesetProject[];
  documents: TypesetDocument[];
}

export const fileListDir = (path?: string | null) =>
  isFilePreviewMode()
    ? preview<FileTreeEntry[]>(previewFileTree(path ?? null))
    :
  invoke<FileTreeEntry[]>("file_list_dir", { path: path ?? null });

export const typesetListDocuments = () =>
  isFilePreviewMode()
    ? preview<TypesetLibrary>(previewListTypesetDocuments() as TypesetLibrary)
    : invoke<TypesetLibrary>("typeset_list_documents");

export const fileReadText = (path: string) =>
  isFilePreviewMode()
    ? preview<FileText>(previewReadText(path))
    :
  invoke<FileText>("file_read_text", { path });

export const fileWriteText = (path: string, content: string, expectedVersion?: string | null) =>
  isFilePreviewMode()
    ? preview<FileText>(previewWriteText(path, content, expectedVersion))
    :
  invoke<FileText>("file_write_text", { path, content, expectedVersion: expectedVersion ?? null });

export const fileCreateText = (path: string, content: string) =>
  isFilePreviewMode()
    ? preview<FileText>(previewWriteText(path, content))
    :
  invoke<FileText>("file_create_text", { path, content });

export const fileCreateDir = (path: string) =>
  isFilePreviewMode()
    ? preview<FileTreeEntry>(previewCreateDir(path))
    :
  invoke<FileTreeEntry>("file_create_dir", { path });

export const fileRename = (path: string, newPath: string) =>
  isFilePreviewMode()
    ? preview<FileTreeEntry>(previewRenamePath(path, newPath))
    :
  invoke<FileTreeEntry>("file_rename", { path, newPath });

export const fileDuplicate = (path: string) =>
  isFilePreviewMode()
    ? preview<FileTreeEntry>(previewDuplicatePath(path))
    : invoke<FileTreeEntry>("file_duplicate", { path });

export const fileDelete = (path: string) =>
  isFilePreviewMode() ? previewDeletePath(path) :
  invoke<void>("file_delete", { path });

export const fileReadBytes = (path: string): Promise<ArrayBuffer> =>
  isFilePreviewMode()
    ? previewReadBytes(path).then((bytes) => Uint8Array.from(bytes).buffer)
    : invoke<ArrayBuffer>("file_read_bytes", { path });

/** Write PNG pixels to the native clipboard, independently of browser permissions. */
export const clipboardWriteImage = (png: ArrayBuffer): Promise<void> =>
  tauriInvoke<void>("clipboard_write_image", png);

export interface FileBinaryInfo {
  bytes: number;
}

export const fileReadBytesInfo = (path: string): Promise<FileBinaryInfo> =>
  isFilePreviewMode()
    ? fileReadBytes(path).then((bytes) => ({ bytes: bytes.byteLength }))
    : invoke<FileBinaryInfo>("file_read_bytes_info", { path });

/** Read an exclusive byte range without materialising the whole file. */
export const fileReadBytesRange = (path: string, begin: number, end: number): Promise<ArrayBuffer> =>
  isFilePreviewMode()
    ? fileReadBytes(path).then((bytes) => bytes.slice(begin, end))
    : invoke<ArrayBuffer>("file_read_bytes_range", { path, begin, end });

/**
 * Return a scoped native asset URL for binary previews. In browser preview
 * mode the fallback is an object URL, since the Tauri asset protocol is not
 * available there.
 */
export const fileAssetUrl = (path: string, mimeType = "application/octet-stream"): Promise<string> =>
  isFilePreviewMode()
    ? fileReadBytes(path).then((bytes) => URL.createObjectURL(new Blob([bytes], { type: mimeType })))
    : invoke<string>("file_asset_path", { path }).then((absolutePath) => convertFileSrc(absolutePath));

export const fileSearch = (pattern: string, root?: string) =>
  isFilePreviewMode() ? preview<string[]>(previewSearchFiles(pattern, root ?? null)) :
  invoke<string[]>("file_search", { pattern, root: root ?? null });

export const fileRead = (path: string, limit?: number) =>
  isFilePreviewMode() ? preview<string>(previewReadText(path).content) :
  invoke<string>("file_read", { path, limit: limit ?? null });

export interface ImportedChatAttachment {
  path: string;
  name: string;
  bytes: number;
}

export interface WorkspaceFileChangedEvent {
  /** Workspace-relative path with forward slashes. */
  path: string;
  kind: "create" | "modify" | "remove" | "access" | "other";
  occurredAtMs: number;
}

export const onWorkspaceFileChanged = (handler: (event: WorkspaceFileChangedEvent) => void) =>
  isFilePreviewMode()
    ? preview(noopUnlisten)
    : listen<WorkspaceFileChangedEvent>("workspace-file-changed", (event) => handler(event.payload));

export interface TypesetRecoveryDraft {
  path: string;
  content: string;
  baseContent: string;
  baseVersion: string | null;
  updatedAtMs: number;
}

export type TypesetProposalDecision = "pending" | "accept" | "reject";

export interface TypesetChangeProposal {
  id: string;
  changeSetId?: string;
  path: string;
  baseContent: string;
  baseVersion: string | null;
  localContent: string;
  incomingContent: string;
  incomingVersion: string | null;
  createdAtMs: number;
  decisions: TypesetProposalDecision[];
  /** Stable identities of the exact hunks those decisions refer to. */
  hunkIds?: string[];
  actor?: string;
  origin?: string;
  evidence?: string | null;
  /** No reliable hunk decomposition was available for this proposal. */
  tooLargeToChunk?: boolean;
  /** Complete-file answer, persisted so an interrupted review can resume. */
  wholeFileDecision?: "incoming" | "local" | null;
  /** The reviewer's own edits to the proposed text, persisted so an
   *  interrupted review resumes with that typing still in place. */
  reviewDraft?: string | null;
}

export interface TypesetRevisionFile {
  path: string;
  contentHash: string;
  bytes: number;
}

export interface TypesetRevisionOperation {
  id: string;
  kind: "create" | "modify" | "delete" | "move" | string;
  path: string;
  previousPath: string | null;
  beforeHash: string | null;
  afterHash: string | null;
  bytes: number;
}

export interface TypesetProjectRevision {
  id: string;
  parentRevisionId: string | null;
  label: string | null;
  reason: string;
  actor: string;
  origin: string;
  evidence: string | null;
  createdAtMs: number;
  files: TypesetRevisionFile[];
  comments: TypesetRevisionFile[];
  operations: TypesetRevisionOperation[];
}

export interface TypesetProjectRevisionSummary {
  id: string;
  parentRevisionId: string | null;
  label: string | null;
  reason: string;
  actor: string;
  origin: string;
  evidence: string | null;
  createdAtMs: number;
  fileCount: number;
  commentCount: number;
  operationCount: number;
}

export interface TypesetRevisionComparison {
  baseRevisionId: string;
  targetRevisionId: string;
  operations: TypesetRevisionOperation[];
}

export interface TypesetRevisionCaptureInput {
  label?: string | null;
  reason?: string;
  actor?: string;
  origin?: string;
  evidence?: string | null;
}

export interface TypesetChangeSetDecision {
  operationId: string;
  path: string;
  decision: TypesetProposalDecision | "partial";
  resolvedHash?: string | null;
  resolvedBytes?: number | null;
  hunkDecisions?: Array<Exclude<TypesetProposalDecision, "pending">>;
  hunkIds?: string[];
}

export interface TypesetChangeSet {
  id: string;
  auditedTurn?: { sessionId: string; turnId: string; changeIds: string[] };
  baseRevisionId: string;
  revisionId: string;
  actor: string;
  origin: string;
  evidence: string | null;
  status: string;
  decisions: TypesetChangeSetDecision[];
  resultingRevisionId: string | null;
  createdAtMs: number;
  updatedAtMs: number;
  /** The editing action these writes belong to; only writes from the same one
   *  extend a transaction. Empty for change sets recorded before actions were
   *  tracked. */
  actionId?: string;
  /** An unanswered transaction this one left in place, and the files it
   *  covered. Nothing was written for it — the workspace kept what it already
   *  had — so the reviewer has to be told it was skipped. */
  carriedFrom?: string | null;
  carriedPaths?: string[];
}

export interface TypesetChangeSetTextFile {
  operationId: string;
  kind: "create" | "modify" | "delete" | "move" | string;
  path: string;
  previousPath: string | null;
  baseContent: string | null;
  incomingContent: string | null;
  resolvedContent: string | null;
  baseHash: string | null;
  incomingHash: string | null;
}

export const typesetRecoverySave = (path: string, content: string, baseContent: string, baseVersion?: string | null) =>
  isFilePreviewMode()
    ? preview<TypesetRecoveryDraft>({ path, content, baseContent, baseVersion: baseVersion ?? null, updatedAtMs: Date.now() })
    : invoke<TypesetRecoveryDraft>("typeset_recovery_save", { path, content, baseContent, baseVersion: baseVersion ?? null });

export const typesetRecoveryLoad = (path: string) =>
  isFilePreviewMode()
    ? preview<TypesetRecoveryDraft | null>(null)
    : invoke<TypesetRecoveryDraft | null>("typeset_recovery_load", { path });

export const typesetRecoveryClear = (path: string) =>
  isFilePreviewMode() ? preview(undefined) : invoke<void>("typeset_recovery_clear", { path });

export const typesetChangeProposalSave = (path: string, proposal: TypesetChangeProposal) =>
  isFilePreviewMode()
    ? preview(proposal)
    : invoke<TypesetChangeProposal>("typeset_change_proposal_save", { path, proposal });

export const typesetChangeProposalLoad = (path: string) =>
  isFilePreviewMode()
    ? preview<TypesetChangeProposal | null>(null)
    : invoke<TypesetChangeProposal | null>("typeset_change_proposal_load", { path });

export const typesetChangeProposalClear = (path: string) =>
  isFilePreviewMode() ? preview(undefined) : invoke<void>("typeset_change_proposal_clear", { path });

const previewRevision = (input: TypesetRevisionCaptureInput = {}): TypesetProjectRevision => ({
  id: `preview-rev-${Date.now()}`,
  parentRevisionId: null,
  label: input.label ?? null,
  reason: input.reason ?? "save",
  actor: input.actor ?? "user",
  origin: input.origin ?? "editor",
  evidence: input.evidence ?? null,
  createdAtMs: Date.now(),
  files: [],
  comments: [],
  operations: [],
});

export const typesetRevisionCapture = (input: TypesetRevisionCaptureInput = {}) =>
  isFilePreviewMode()
    ? preview<TypesetProjectRevision>(previewRevision(input))
    : invoke<TypesetProjectRevision>("typeset_revision_capture", { input });

export const typesetRevisionList = () =>
  isFilePreviewMode() ? preview<TypesetProjectRevisionSummary[]>([]) : invoke<TypesetProjectRevisionSummary[]>("typeset_revision_list");

export const typesetRevisionCompare = (baseRevisionId: string, targetRevisionId: string) =>
  isFilePreviewMode()
    ? preview<TypesetRevisionComparison>({ baseRevisionId, targetRevisionId, operations: [] })
    : invoke<TypesetRevisionComparison>("typeset_revision_compare", { baseRevisionId, targetRevisionId });

/** A revision's recorded text for one file (by content hash); null for binary or very large files. */
export const typesetRevisionBlobText = (contentHash: string) =>
  isFilePreviewMode()
    ? preview<string | null>(null)
    : invoke<string | null>("typeset_revision_blob_text", { contentHash });

export const typesetRevisionRestoreFile = (revisionId: string, path: string) =>
  isFilePreviewMode()
    ? preview<TypesetProjectRevision>(previewRevision({ reason: "restore-file", origin: "history" }))
    : invoke<TypesetProjectRevision>("typeset_revision_restore_file", { revisionId, path });

export const typesetRevisionRestoreProject = (revisionId: string) =>
  isFilePreviewMode()
    ? preview<TypesetProjectRevision>(previewRevision({ reason: "restore-project", origin: "history" }))
    : invoke<TypesetProjectRevision>("typeset_revision_restore_project", { revisionId });

export const typesetRevisionExportZip = (revisionId: string, destinationPath: string) =>
  isFilePreviewMode()
    ? preview(destinationPath)
    : invoke<string>("typeset_revision_export_zip", { revisionId, destinationPath });

export const typesetChangeSetCreate = (input: {
  revisionId: string;
  actor?: string;
  origin?: string;
  evidence?: string | null;
  /** Which action these writes belong to. Omitting it makes the backend extend
   *  whatever review is still open, which is the pre-action behaviour. */
  actionId?: string;
}) => isFilePreviewMode()
  ? preview<TypesetChangeSet>({
    id: `preview-changeset-${input.revisionId}`,
    baseRevisionId: "preview-base",
    revisionId: input.revisionId,
    actor: input.actor ?? "external",
    origin: input.origin ?? "watcher",
    evidence: input.evidence ?? null,
    status: "pending",
    decisions: [],
    resultingRevisionId: null,
    createdAtMs: Date.now(),
    updatedAtMs: Date.now(),
    actionId: input.actionId ?? "",
    carriedFrom: null,
    carriedPaths: [],
  })
  : invoke<TypesetChangeSet>("typeset_changeset_create", { input });

export const typesetChangeSetList = () => isFilePreviewMode()
  ? preview<TypesetChangeSet[]>(
      typeof window !== "undefined" && new URLSearchParams(window.location.search).has("typesetReview")
        ? [
            {
              id: "cs-demo",
              baseRevisionId: "base",
              revisionId: "rev",
              actor: "Chat",
              origin: "chat:1",
              evidence: null,
              status: "pending",
              decisions: [
                { operationId: "modify:slides/main.tex", path: "slides/main.tex", decision: "pending" },
                { operationId: "modify:slides/figure.png", path: "slides/figure.png", decision: "pending" },
                { operationId: "modify:slides/chapter2.tex", path: "slides/chapter2.tex", decision: "pending" },
                { operationId: "modify:slides/appendix.tex", path: "slides/appendix.tex", decision: "pending" },
              ],
              resultingRevisionId: null,
              createdAtMs: Date.now() - 60000,
              updatedAtMs: Date.now(),
              actionId: "chat-1",
              // The fixture also stands in for the case this bar has to explain:
              // an earlier review nobody answered, left on disk when this action
              // started rather than folded into it.
              carriedFrom: "cs-earlier",
              carriedPaths: ["slides/intro.tex"],
            },
          ]
        : [],
    )
  : invoke<TypesetChangeSet[]>("typeset_changeset_list");

export const typesetChangeSetReadText = (id: string, path: string) => isFilePreviewMode()
  ? preview<TypesetChangeSetTextFile>({
    operationId: `modify:${path}`,
    kind: "modify",
    path,
    previousPath: null,
    baseContent: "% LaTeX source\n\\documentclass{beamer}\n\\begin{document}\n\\title{Demo}\n\\end{document}",
    incomingContent: "% LaTeX source\n\\documentclass{beamer}\n% Updated by Chat\n\\usepackage{amsmath}\n\\begin{document}\n\\title{Demo}\n\\end{document}",
    resolvedContent: null,
    baseHash: null,
    incomingHash: null,
  })
  : invoke<TypesetChangeSetTextFile>("typeset_changeset_read_text", { id, path });

export const typesetChangeSetStageText = (input: {
  id: string;
  operationId: string;
  path: string;
  content: string;
  hunkDecisions: Array<Exclude<TypesetProposalDecision, "pending">>;
  hunkIds: string[];
}) => isFilePreviewMode()
  ? preview<TypesetChangeSet>({
    id: input.id,
    baseRevisionId: "preview-base",
    revisionId: "preview-revision",
    actor: "external",
    origin: "watcher",
    evidence: null,
    status: "pending",
    decisions: [{
      operationId: input.operationId,
      path: input.path,
      decision: "partial",
      hunkDecisions: input.hunkDecisions,
      hunkIds: input.hunkIds,
    }],
    resultingRevisionId: null,
    createdAtMs: Date.now(),
    updatedAtMs: Date.now(),
  })
  : invoke<TypesetChangeSet>("typeset_changeset_stage_text", { input });

export const typesetChangeSetResolve = (id: string, decisions: TypesetChangeSetDecision[]) =>
  isFilePreviewMode()
    ? preview<TypesetChangeSet>({
      id,
      baseRevisionId: "preview-base",
      revisionId: "preview-revision",
      actor: "external",
      origin: "watcher",
      evidence: null,
      status: "pending",
      decisions,
      resultingRevisionId: null,
      createdAtMs: Date.now(),
      updatedAtMs: Date.now(),
    })
    : invoke<TypesetChangeSet>("typeset_changeset_resolve", { input: { id, decisions } });

export interface TypesetProjectSearchMatch {
  path: string;
  line: number;
  column: number;
  preview: string;
}

export interface TypesetProjectReplaceResult {
  filesChanged: number;
  replacements: number;
}

export interface TypesetComment {
  id: string;
  path: string;
  from: number;
  to: number;
  selectedText: string;
  body: string;
  author: string;
  origin: "user" | "chat" | "reviewer" | string;
  resolved: boolean;
  createdAtMs: number;
  updatedAtMs: number;
  /** The discussion under the comment; absent on comments made before replies. */
  replies?: TypesetCommentReply[];
}

export interface TypesetCommentReply {
  /** Empty for a new reply; the backend stamps id and time. */
  id: string;
  body: string;
  author: string;
  origin: "user" | "chat" | "reviewer" | string;
  createdAtMs: number;
}

/** A tracked insertion or deletion as stored, with its surrounding text. */
export interface TypesetTrackedChangeRecord {
  id: string;
  kind: "insert" | "delete";
  from: number;
  to: number;
  text: string;
  before: string;
  after: string;
  author: string;
  createdAtMs: number;
}

export const typesetTrackedChangesLoad = (path: string) =>
  isFilePreviewMode()
    ? preview<TypesetTrackedChangeRecord[]>([])
    : invoke<TypesetTrackedChangeRecord[]>("typeset_tracked_changes_load", { path });

export const typesetTrackedChangesSave = (path: string, changes: TypesetTrackedChangeRecord[]) =>
  isFilePreviewMode()
    ? preview<void>(undefined)
    : invoke<void>("typeset_tracked_changes_save", { path, changes });

export const typesetCommentsList = (path: string) =>
  isFilePreviewMode() ? preview<TypesetComment[]>([]) : invoke<TypesetComment[]>("typeset_comments_list", { path });

export const typesetCommentUpsert = (path: string, comment: TypesetComment) =>
  isFilePreviewMode()
    ? preview<TypesetComment>({ ...comment, path, id: comment.id || `preview-${Date.now()}`, createdAtMs: comment.createdAtMs || Date.now(), updatedAtMs: Date.now() })
    : invoke<TypesetComment>("typeset_comment_upsert", { path, comment });

export const typesetCommentDelete = (path: string, id: string) =>
  isFilePreviewMode() ? preview(undefined) : invoke<void>("typeset_comment_delete", { path, id });

/** Typeset choices stored with the workspace, so the agent's LaTeXCompile honours them too. */
export interface TypesetProjectSettings {
  mainDocument?: string | null;
  engine?: "pdflatex" | "xelatex" | "lualatex" | null;
}

export const typesetProjectSettingsRead = () =>
  isFilePreviewMode()
    ? preview<TypesetProjectSettings>({})
    : invoke<TypesetProjectSettings>("typeset_project_settings_read");

export const typesetProjectSettingsWrite = (settings: TypesetProjectSettings) =>
  isFilePreviewMode()
    ? preview<void>(undefined)
    : invoke<void>("typeset_project_settings_write", {
      settings: {
        ...(settings.mainDocument ? { mainDocument: settings.mainDocument } : {}),
        ...(settings.engine ? { engine: settings.engine } : {}),
      },
    });

/**
 * Search the LaTeX sources of one project. `scopePath` is the project folder
 * (workspace-relative; `""`/null is the workspace root). Other papers in the
 * workspace are never searched or replaced.
 */
export const typesetProjectSearch = (query: string, caseSensitive = false, scopePath: string | null = null) =>
  isFilePreviewMode()
    ? preview<TypesetProjectSearchMatch[]>([])
    : invoke<TypesetProjectSearchMatch[]>("typeset_project_search", { query, caseSensitive, scopePath });

export const typesetProjectReplace = (query: string, replacement: string, caseSensitive = false, scopePath: string | null = null) =>
  isFilePreviewMode()
    ? preview<TypesetProjectReplaceResult>({ filesChanged: 0, replacements: 0 })
    : invoke<TypesetProjectReplaceResult>("typeset_project_replace", { query, replacement, caseSensitive, scopePath });

/** Copy a user-selected file into the active project's durable chat uploads. */
export const chatImportAttachment = (sourcePath: string) =>
  invoke<ImportedChatAttachment>("chat_import_attachment", { sourcePath });

function utf8Base64(value: string): string {
  const bytes = new TextEncoder().encode(value);
  return btoa(String.fromCharCode(...bytes));
}

/** Persist a browser File that has no operating-system path in project uploads. */
export const chatImportAttachmentData = (sourceName: string, data: Uint8Array) =>
  tauriInvoke<ImportedChatAttachment>("chat_import_attachment_data", data, {
    headers: { "x-somniq-attachment-name": utf8Base64(sourceName) },
  });

export interface ImportedTypesetImage {
  /** Workspace path of the stored image. */
  path: string;
  /** What to write in `\includegraphics`: relative to the root document's folder. */
  includePath?: string;
  name: string;
  bytes: number;
}

/**
 * Store a clipboard image in `figures/` beside `documentPath` (the root
 * document TeX compiles; the workspace's `figures/` when omitted).
 */
export const typesetImportImageData = (sourceName: string, data: Uint8Array, documentPath?: string | null) =>
  tauriInvoke<ImportedTypesetImage>("typeset_import_image_data", data, {
    headers: {
      "x-somniq-image-name": utf8Base64(sourceName),
      ...(documentPath ? { "x-somniq-image-document": utf8Base64(documentPath) } : {}),
    },
  });

export const fileOpen = (path: string) =>
  isFilePreviewMode() ? Promise.resolve() :
  invoke<void>("file_open", { path });
export const fileReveal = (path: string) =>
  isFilePreviewMode() ? Promise.resolve() :
  invoke<void>("file_reveal", { path });

export interface LatexCompileResult {
  success: boolean;
  inputPath: string;
  outputPath: string;
  engine: string;
  stdout: string;
  stderr: string;
  exitCode?: number | null;
  interrupted: boolean;
  timedOut: boolean;
  durationMs: number;
  returnCodeInterpretation?: string | null;
  partialOutput: boolean;
  pdfState: "fresh" | "partial" | "stale" | "missing";
  rootSourceHash: string;
  pdfHash?: string | null;
  compiledAtUnixMs: number;
  diagnostics: LatexDiagnostic[];
}

export interface LatexDiagnostic {
  severity: "error" | "warning" | string;
  code: string;
  message: string;
  filePath?: string | null;
  line?: number | null;
}

export interface LatexCompileProgressEvent {
  runId: string;
  stdout: string;
  stderr: string;
  elapsedMs: number;
}

export const onLatexCompileProgress = (handler: (event: LatexCompileProgressEvent) => void) =>
  isFilePreviewMode() ? Promise.resolve(noopUnlisten) :
  listen<LatexCompileProgressEvent>("latex-compile-progress", (e) => handler(e.payload));

export const latexCompileCancel = (runId: string) =>
  isFilePreviewMode() ? Promise.resolve() : invoke<void>("latex_compile_cancel", { runId });

export interface LatexDocumentContext {
  sourcePath: string;
  rootPath: string;
  outputPath: string;
}

export const latexDocumentContext = (sourcePath: string) =>
  isFilePreviewMode()
    ? Promise.resolve<LatexDocumentContext>({
        sourcePath,
        rootPath: sourcePath,
        outputPath: sourcePath.replace(/\.tex$/i, ".pdf"),
      })
    : invoke<LatexDocumentContext>("latex_document_context", { sourcePath });

export const latexCompile = (
  inputPath: string,
  outputPath?: string | null,
  cleanCache = false,
  runId?: string | null,
  continueOnError = false,
  /** Overrides the engine detected from the source: pdflatex | xelatex | lualatex. */
  engine?: string | null,
  /** Total build budget; null uses the compiler's configured default. */
  timeoutMs?: number | null,
) =>
  isFilePreviewMode()
    ? preview<LatexCompileResult>({
        success: true,
        inputPath,
        outputPath: outputPath ?? inputPath.replace(/\.tex$/i, ".pdf"),
        engine: "xelatex",
        stdout: cleanCache
          ? "LaTeX cache cleared before recompiling. Browser preview is showing the bundled compiled PDF."
          : "Browser preview is showing the bundled compiled PDF.",
        stderr: "",
        exitCode: 0,
        interrupted: false,
        timedOut: false,
        durationMs: 0,
        returnCodeInterpretation: null,
        partialOutput: false,
        pdfState: "fresh",
        rootSourceHash: "browser-preview",
        pdfHash: "browser-preview",
        compiledAtUnixMs: Date.now(),
        diagnostics: [],
      })
    : invoke<LatexCompileResult>("latex_compile", {
        inputPath,
        outputPath: outputPath ?? null,
        cleanCache,
        runId: runId ?? null,
        continueOnError,
        engine: engine ?? null,
        timeoutMs: timeoutMs ?? null,
      });

/** Copy a file from anywhere on disk into the workspace, at a project-relative path. */
export const typesetImportFile = (sourcePath: string, destinationPath: string) =>
  isFilePreviewMode()
    ? Promise.resolve(destinationPath)
    : invoke<string>("typeset_import_file", { sourcePath, destinationPath });

/** Copy a compiled artifact out of the workspace to a path the user picked. */
export const typesetExportFile = (sourcePath: string, destinationPath: string) =>
  isFilePreviewMode()
    ? Promise.resolve(destinationPath)
    : invoke<string>("typeset_export_file", { sourcePath, destinationPath });

/** A LaTeX run's own artifacts sitting beside the compiled PDF. */
export type TypesetOutputFile = { path: string; name: string; bytes: number };

export const typesetOutputFiles = (pdfPath: string) =>
  isFilePreviewMode()
    ? Promise.resolve([] as TypesetOutputFile[])
    : invoke<TypesetOutputFile[]>("typeset_output_files", { pdfPath });

/** Zip the project's source (build artifacts excluded) to a chosen path. */
export const typesetExportProject = (rootPath: string, destinationPath: string) =>
  isFilePreviewMode()
    ? Promise.resolve(destinationPath)
    : invoke<string>("typeset_export_project", { rootPath, destinationPath });

/** A SyncTeX match: `pointX/pointY` is the exact synchronized point (for
 * centering the viewport), `box*` is the enclosing typeset box (for drawing a
 * highlight rectangle). Both are in PDF points, origin at the page's top-left
 * corner — the same convention pdfjs-dist viewports use at zoom 1. */
export interface SyncTexLocation {
  page: number;
  pointX: number;
  pointY: number;
  boxLeft: number;
  boxTop: number;
  boxWidth: number;
  boxHeight: number;
}

export interface ForwardSearchResult {
  found: boolean;
  locations: SyncTexLocation[];
  stderr: string;
}

export const latexForwardSearch = (sourcePath: string, pdfPath: string, line: number, column?: number) =>
  isFilePreviewMode()
    ? Promise.resolve<ForwardSearchResult>({ found: false, locations: [], stderr: "" })
    : invoke<ForwardSearchResult>("latex_forward_search", {
        sourcePath,
        pdfPath,
        line,
        column: column ?? null,
      });

export interface SyncTexSourceLocation {
  sourcePath: string;
  line: number;
  column: number | null;
}

export interface InverseSearchResult {
  found: boolean;
  locations: SyncTexSourceLocation[];
  stderr: string;
}

export const latexInverseSearch = (pdfPath: string, page: number, x: number, y: number) =>
  isFilePreviewMode()
    ? Promise.resolve<InverseSearchResult>({ found: false, locations: [], stderr: "" })
    : invoke<InverseSearchResult>("latex_inverse_search", { pdfPath, page, x, y });

// ── Chat engine (P2) ──────────────────────────────────────────────────────────

export const chatStatus = () => invoke<ChatStatus>("chat_status");
/** The model a chat last ran on according to the usage ledger, or null. */
export const chatSessionLastModel = (id: string) => invoke<string | null>("chat_session_last_model", { id });
export const systemPromptView = () => invoke<SystemPromptView>("system_prompt_view");
export const userPromptView = () => invoke<UserPromptView | null>("user_prompt_view");
export const chatModelOptions = () =>
  invoke<ChatModelOptions>("chat_model_options");
export const chatModelSet = (model: string, persist = true) =>
  invoke<ChatStatus>("chat_model_set", { model, persist });
// Both calls carry the model the session actually runs on: an older session can
// restore its pinned model without changing the saved default, so the backend
// must not answer from the configured executor.
export const chatReasoningEffortGet = (model?: string | null) =>
  invoke<ChatReasoningEffortView>("chat_reasoning_effort_get", { model: model ?? null });
export const chatReasoningEffortSet = (effort: string, model?: string | null) =>
  invoke<ChatReasoningEffortView>("chat_reasoning_effort_set", { effort, model: model ?? null });
export const chatPermissionGet = (sessionId: string, projectId?: string) =>
  invoke<PermissionModeView>("chat_permission_get", { sessionId, projectId: projectId ?? null });
export const chatPermissionSet = (sessionId: string, mode: string) =>
  invoke<PermissionModeView>("chat_permission_set", { sessionId, mode });
/** Computer-use mode: the session's tools shrink to an allow-list and an
 *  on-screen indicator shows while its turns run. In memory, per session. */
export const chatComputerUseGet = (sessionId: string) =>
  invoke<boolean>("chat_computer_use_get", { sessionId });
export const chatComputerUseSet = (sessionId: string, enabled: boolean) =>
  invoke<boolean>("chat_computer_use_set", { sessionId, enabled });
export const computerControlStatus = () =>
  invoke<import("../computerControl/indicatorCopy").ControlStatus>("computer_control_status");
export const computerControlStop = () => invoke<number>("computer_control_stop");
/** Answer a window-access card: the chosen window's handle, or null to refuse. */
export const computerAccessRespond = (sessionId: string, toolUseId: string, hwnd: number | null) =>
  tauriInvoke<void>("computer_access_respond", { sessionId, toolUseId, hwnd });
export const computerAccessPending = (sessionId: string) =>
  tauriInvoke<import("../chat/ComputerUseControls").ComputerAccessRequest[]>("computer_access_pending", { sessionId });
export const chatPermissionRespond = (promptId: string, allow: boolean) =>
  invoke<void>("chat_permission_respond", { promptId, allow });
export const chatQuestionRespond = (toolUseId: string, answer: string) =>
  invoke<void>("chat_question_respond", { toolUseId, answer });

export interface ChatChangeRevertOutput {
  changeId: string;
  filePath: string;
  reverted: boolean;
  revertChangeId?: string | null;
  conflict?: string | null;
  reason?: string | null;
}

export const chatChangeRevert = (changeId: string, sessionId?: string | null) =>
  invoke<ChatChangeRevertOutput>("chat_change_revert", { changeId, sessionId: sessionId ?? null });

export const chatCommandSpecs = () =>
  invoke<DesktopCommandSpec[]>("chat_command_specs");
export const chatRunCommand = (sessionId: string, input: string, projectId?: string) =>
  invoke<ChatCommandResult>("chat_run_command", { sessionId, input, projectId: projectId ?? null });
export interface ChatTitleRequest {
  user: string;
  assistant: string;
  attachments: string[];
  /** Later user questions, oldest to newest, used to re-title a drifted chat. */
  followUps: string[];
}

export const chatSuggestTitle = (request: ChatTitleRequest) =>
  invoke<string>("chat_suggest_title", { request });

export type ProjectGoalStatus = "active" | "paused" | "complete";

export interface ProjectGoalView {
  objective: string;
  successCriteria: string[];
  verifiedCriteria: Array<{
    criterionIndex: number;
    evidence: string[];
    reviewer: string;
    verifiedAt: string;
  }>;
  recentStatus: string;
  status: ProjectGoalStatus;
  sourceSessionId?: string | null;
  createdAt: string;
  updatedAt: string;
}

export type ProjectIntentStatus = "emerging" | "established";

export interface ProjectIntentView {
  objective: string;
  confidence: number;
  status: ProjectIntentStatus;
  evidenceCount: number;
  supportingEvidence?: Array<{
    id: string;
    sessionId: string;
    text: string;
    observedAt: string;
    role: "user" | "assistant";
  }>;
  createdAt: string;
  updatedAt: string;
}

export interface ProjectIntentObservation {
  id: string;
  text: string;
}

export interface ProjectActivityView {
  coreFocus: string;
  relatedWork: string[];
  conversationCount: number;
  messageCount: number;
  questionCount: number;
  sessionCursors?: Record<string, string>;
  contextCheckpoints?: Record<string, {
    contextTokens: number;
    compactionBudget: number;
  }>;
  reviewer: string;
  sourceFingerprint: string;
  reviewedAt: string;
  drift?: ProjectActivityDriftView | null;
}

export interface ProjectActivityDriftView {
  evidence: string;
  suggestion: string;
  detectedAt: string;
}

export interface ProjectBriefView {
  mission: string;
  activity?: ProjectActivityView | null;
  intent?: ProjectIntentView | null;
  goal?: ProjectGoalView | null;
}

export const projectBriefGet = (projectId: string) =>
  invoke<ProjectBriefView>("project_brief_get", { projectId });
export interface ProjectActivityReviewTrigger {
  sessionId: string;
  contextTokens: number;
  compactionBudget: number;
  compacted: boolean;
}
export const projectBriefReview = (
  projectId: string,
  trigger: ProjectActivityReviewTrigger,
) => invoke<ProjectBriefView>("project_brief_review", { projectId, trigger });
export const projectIntentObserve = (
  projectId: string,
  sessionId: string,
  observations: ProjectIntentObservation[],
) => invoke<ProjectBriefView>("project_intent_observe", { projectId, sessionId, observations });

export type IndependentReviewVerdict = "pass" | "revise" | "needs_user" | "unavailable";

export interface IndependentReviewIssue {
  severity: string;
  title: string;
  detail: string;
  evidence: string;
  recommendation: string;
  /** `<package>/<rubric>#<criterion>`: the installed review criterion this issue reports. */
  criterion?: string;
}

export interface IndependentReviewResult {
  verdict: IndependentReviewVerdict;
  summary: string;
  issues: IndependentReviewIssue[];
  evidenceChecked: string[];
  missingChecks: string[];
  revisionInstructions: string[];
  relevantToGoal: boolean;
  progressDelta?: string | null;
  criteriaSatisfied: number[];
  reviewerProvider: string;
  reviewerModel: string;
  executorProvider: string;
  executorModel: string;
  independent: boolean;
  exhausted: boolean;
  /** What a Reviewer thread opened with its own read-only tools, as the controller recorded the calls. Absent for a one-shot review. */
  toolChecks?: string[];
  /** The controller's record of this round's plugin review rubrics: what the packet carried and left out, and the result per criterion. */
  rubrics?: ReviewRubricRecord;
}

export type RubricCheckResult = "met" | "violated" | "not_applicable" | "unverified" | "unreported";

export interface ReviewRubricRecord {
  /** Rubrics (`<package>/<rubric>`) whose criteria were in the packet. */
  delivered?: string[];
  /** Rubrics that applied but were left out for length: never sent, so never checked. */
  omitted?: string[];
  checks?: { criterion: string; severity: string; result: RubricCheckResult; note?: string }[];
  /** Criterion keys the Reviewer cited that the packet never carried. */
  unknownCriteria?: string[];
  /** The controller turned a pass into a revision because a critical criterion was violated. */
  verdictCorrected?: boolean;
}

export interface IndependentReviewEvent {
  sessionId: string;
  phase: "reviewing" | "result" | "revising" | "complete" | "paused" | "cleared";
  attempt: number;
  /** Local automatic-revision index for the current reviewed turn. */
  revision?: number;
  maxRevisions: number;
  reviewerProvider?: string | null;
  reviewerModel?: string | null;
  result?: IndependentReviewResult | null;
}

export interface ChatImageInput {
  name?: string;
  mimeType: string;
  data: string;
}

export interface ChatSendRequest {
  text: string;
  images?: ChatImageInput[];
  model?: string | null;
  projectId?: string | null;
  /** Keep runtime/session traces outside project storage and discard them after each turn. */
  ephemeral?: boolean;
  /** Set only for the first local message after the user pressed Stop. */
  previousTurnCancelled?: boolean;
  editorContext?: ChatEditorContext;
  /** Plugin updates handed to this turn, shown to the model as labelled data. */
  pluginEvents?: import("./plugins").PluginEvent[];
}

export interface ChatEditorContext {
  sourcePath: string;
  rootPath: string;
  version?: string | null;
  selection?: { from: number; to: number; text: string };
  hasUnsavedChanges: boolean;
}

export interface ChatContextToolCall {
  id: string;
  name: string;
  input: string;
}

export interface ChatContextToolResult {
  toolUseId: string;
  toolName: string;
  output: string;
  isError?: boolean;
}

export type ChatContextMessage =
  | { role: "user"; text: string; images?: ChatImageInput[] }
  | { role: "assistant"; text?: string; toolCalls?: ChatContextToolCall[] }
  | { role: "tool"; toolResults: ChatContextToolResult[] };

export interface ChatContextUserMessage {
  text: string;
  images?: ChatImageInput[];
}

export type ChatContextSyncMode = "replace" | "append" | "recover";

export const chatSend = (sessionId: string, message: string | ChatSendRequest) => {
  const request = typeof message === "string" ? { text: message } : message;
  return invoke<string | { text: string; outcome: ChatOutcome }>("chat_send_rich", { sessionId, request, includeOutcome: true });
};

export const chatSetContext = (
  sessionId: string,
  messages: ChatContextMessage[],
  mode: ChatContextSyncMode = "replace",
  projectId?: string,
) => invoke<number>("chat_set_context", { sessionId, messages, mode, projectId: projectId ?? null });
/** Current backend session-history estimate. `null` means this chat has no
 * backend session yet, so callers should retain their local fallback. */
export const chatContextTokens = (sessionId: string, projectId?: string) =>
  invoke<number | null>("chat_context_tokens", { sessionId, projectId: projectId ?? null });
/** Rewind to the server's full context before this one unambiguous user
 * message. `null` means an older/ambiguous session must use the UI fallback. */
export const chatRewindToUserMessage = (sessionId: string, message: ChatContextUserMessage, projectId?: string) =>
  invoke<number | null>("chat_rewind_to_user_message", { sessionId, message, projectId: projectId ?? null });
export const chatDelete = (sessionId: string, projectId?: string) =>
  invoke<void>("chat_delete", { sessionId, projectId: projectId ?? null });
export const chatCancel = (sessionId: string) => invoke<void>("chat_cancel", { sessionId });
/** Number of non-cancelled turns currently owned by this desktop runtime. */
export const chatRunningTurnCount = () => invoke<number>("chat_running_turn_count");
export const chatReviewClear = (sessionId: string) =>
  invoke<void>("chat_review_clear", { sessionId });
/**
 * Read a session's durable event log.
 *
 * Pass the kinds you actually consume: a long session's log is mostly
 * streaming deltas (98 MB / 140k entries for one real chat), and without a
 * filter every one of them is decoded and shipped across the IPC boundary.
 */
export const chatEventsRead = (sessionId: string, kinds?: readonly string[], projectId?: string) =>
  invoke<ChatEventLogEntry[]>("chat_events_read", {
    sessionId,
    kinds: kinds ? [...kinds] : null,
    projectId: projectId ?? null,
  });
export const chatEventsReplay = (sessionId: string, projectId?: string) =>
  invoke<ChatEventsReplay>("chat_events_replay", { sessionId, projectId: projectId ?? null });
export const chatDebugZipExport = (sessionId: string, path?: string | null, projectId?: string) =>
  invoke<string>("chat_debug_zip_export", { sessionId, path: path ?? null, projectId: projectId ?? null });

export interface ChatTextEvent {
  sessionId: string;
  text: string;
}

export interface ChatRunStateEvent {
  runningTurnCount: number;
}

export const onChatRunState = (
  handler: (event: ChatRunStateEvent) => void,
) => listen<ChatRunStateEvent>("chat-run-state", (event) => handler(event.payload));

export interface ChatThinkingEvent {
  sessionId: string;
  thinking: string;
}

export interface ChatPermissionRequestEvent {
  sessionId: string;
  promptId: string;
  toolName: string;
  input: string;
  currentMode: string;
  requiredMode: string;
}

export interface ChatPermissionResolvedEvent {
  sessionId: string;
  promptId: string;
  decision: "allow" | "deny";
}

export const onChatDelta = (handler: (event: ChatTextEvent) => void) =>
  listen<ChatTextEvent>("chat-delta", (e) => handler(e.payload));
export const onChatThinkingDelta = (handler: (event: ChatThinkingEvent) => void) =>
  listen<ChatThinkingEvent>("chat-thinking-delta", (e) => handler(e.payload));
export const onChatTool = (
  handler: (t: ChatToolCallEvent) => void,
) => listen<ChatToolCallEvent>("chat-tool", (e) => handler(e.payload));
/** A streamed or re-announced tool call. `ready` and the approval cards come
 *  only once the backend is waiting on the call. */
export interface ChatToolCallEvent {
  sessionId: string;
  id?: string;
  name: string;
  input: string;
  ready?: boolean;
  pluginApproval?: PluginApprovalCard;
  scheduleApproval?: ScheduleApprovalCard;
  jobApproval?: JobApprovalCard;
  clusterApproval?: import("./cluster").ClusterApprovalCard;
}
/** The backend began executing a call. `chat-tool` only means requested. */
export const onChatToolStart = (
  handler: (t: { sessionId: string; id: string; name: string }) => void,
) => listen<{ sessionId: string; id: string; name: string }>(
  "chat-tool-start",
  (e) => handler(e.payload),
);
export const onChatToolProgress = (
  handler: (t: { sessionId: string; id?: string; name: string } & ChatToolProgress) => void,
) =>
  listen<{ sessionId: string; id?: string; name: string } & ChatToolProgress>(
    "chat-tool-progress",
    (e) => handler(e.payload),
  );
export const onChatToolResult = (
  handler: (t: { sessionId: string; turnId?: string; projectId?: string; id?: string; name: string; output: string; isError: boolean; changeSet?: TypesetChangeSet | null }) => void,
) =>
  listen<{ sessionId: string; turnId?: string; projectId?: string; id?: string; name: string; output: string; isError: boolean; changeSet?: TypesetChangeSet | null }>(
    "chat-tool-result",
    (e) => handler(e.payload),
  );
/** A bounded automatic model retry. Error/provider payload stays in the
 * diagnostics trace; chat receives only safe lifecycle metadata. */
export interface ChatModelRetryEvent {
  sessionId: string;
  action: "retrying" | "adjusting";
  phase: "send" | "stream" | "stream_restart" | "request";
  attempt?: number | null;
  maxAttempts?: number | null;
  retriesRemaining?: number | null;
  backoffMs?: number | null;
}
export const onChatModelRetry = (handler: (event: ChatModelRetryEvent) => void) =>
  listen<ChatModelRetryEvent>("chat-model-retry", (e) => handler(e.payload));
/** The turn is compacting history before it can ask the model. */
export interface ChatCompactionEvent {
  sessionId: string;
  phase: "started" | "finished";
}
export const onChatCompaction = (handler: (event: ChatCompactionEvent) => void) =>
  listen<ChatCompactionEvent>("chat-compaction", (e) => handler(e.payload));
export const onChatPermissionRequest = (handler: (event: ChatPermissionRequestEvent) => void) =>
  listen<ChatPermissionRequestEvent>("chat-permission-request", (e) => handler(e.payload));
export const onChatPermissionResolved = (handler: (event: ChatPermissionResolvedEvent) => void) =>
  listen<ChatPermissionResolvedEvent>("chat-permission-resolved", (e) => handler(e.payload));
export const onChatReview = (handler: (event: IndependentReviewEvent) => void) =>
  listen<IndependentReviewEvent>("chat-review", (e) => handler(e.payload));
export interface TokenReport {
  tokens: number;
  measured: number;
  estimatedUsd?: number | null;
  projection?: { shadow?: boolean; schemaBudget?: number | null; skillBefore?: number; skillAfter?: number };
  attempts: Array<{
    request: number;
    send: number;
    protocol: string;
    model?: string;
    outcome: string;
    estimate: {
      tools: number; skills: number; instructions: number; system: number; messages: number;
      calls: number; results: number; images: number; commonPrefix: number; change: string;
    };
    usage?: { prompt: number; output: number; read: number; write: number; fresh: number };
  }>;
}

export type ChatOutcome = "completed" | "needs_continuation" | "budget_limited" | "blocked";

export interface ChatDoneEvent {
  /** A settled transport is not necessarily a completed task. */
  outcome?: ChatOutcome;
  tokenReport?: TokenReport | null;
  sessionId: string;
  turnId?: string;
  projectId?: string;
  changeSet?: TypesetChangeSet | null;
  text: string;
  /** Backend session-history estimate in the same unit used by the
   * auto-compaction budget. This intentionally excludes fixed prompt/tool
   * overhead and generated output. */
  contextTokens?: number | null;
  providerUsage?: {
    inputTokens: number;
    outputTokens: number;
    cacheCreationInputTokens: number;
    cacheReadInputTokens: number;
    promptTokens: number;
    totalTokens: number;
  } | null;
}
export const onChatDone = (handler: (event: ChatDoneEvent) => void) =>
  listen<ChatDoneEvent>("chat-done", (e) => handler(e.payload));
export interface ChatErrorEvent {
  sessionId: string;
  message: string;
  /** False when the backend could not durably retain the current user turn. */
  sessionPreserved?: boolean;
}
export const onChatError = (handler: (event: ChatErrorEvent) => void) =>
  listen<ChatErrorEvent>("chat-error", (e) => handler(e.payload));

export interface ChatContextCompactedEvent {
  sessionId: string;
  removedMessageCount: number;
  tokensBefore?: number | null;
  /** Post-compaction session-history estimate in the same unit used by the
   * auto-compaction budget. Absent/null leaves the transcript estimate. */
  tokensAfter?: number | null;
  /** `provider_summary_usage` when the compaction model reported output tokens,
   * otherwise `heuristic`. */
  tokensAfterSource?: string | null;
  contextWindow?: number | null;
  compactionBudget?: number | null;
}
export const onChatContextCompacted = (handler: (event: ChatContextCompactedEvent) => void) =>
  listen<ChatContextCompactedEvent>("chat-context-compacted", (e) => handler(e.payload));

export interface ChatContextWarningEvent {
  sessionId: string;
  usedTokens: number;
  contextWindow: number;
  compactionBudget?: number | null;
  usage?: number | null;
}
export const onChatContextWarning = (handler: (event: ChatContextWarningEvent) => void) =>
  listen<ChatContextWarningEvent>("chat-context-warning", (e) => handler(e.payload));

// ── Embedded VS Code runtime (Code page) ────────────────────────────────────
export const codeServerStatus = () =>
  isTauri() ? invoke<CodeServerStatus>("code_server_status") : Promise.resolve(null);
export const codeServerEnsure = (folder: string | null, language: string | null = null) =>
  // The workbench host has to be same-site with whatever origin the app is
  // actually running on: `tauri.localhost` when packaged, `127.0.0.1` under
  // `tauri dev`. Only the frontend knows which.
  //
  // `language` is SomniQ's own setting rather than the operating system's: the
  // workbench would otherwise take its display language from the host's
  // `Accept-Language`, which is a different answer for anyone whose OS and app
  // languages disagree.
  invoke<CodeServerStatus>("code_server_ensure", {
    folder,
    appHost: typeof window === "undefined" ? null : window.location.hostname,
    language,
  });
export const codeServerStop = () => invoke<CodeServerStatus>("code_server_stop");
export const onCodeServerStatus = (handler: (status: CodeServerStatus) => void) =>
  isTauri()
    ? listen<CodeServerStatus>("code-server-status", (e) => handler(e.payload))
    : Promise.resolve(noopUnlisten);

// ── VS Code bridge (aris-code-bridge extension) ─────────────────────────────
export const codeBridgeConnected = () =>
  isTauri() ? invoke<boolean>("code_bridge_connected") : Promise.resolve(false);
export const codeBridgeSetShell = (revision: number, shell: CodeShellState) =>
  isTauri() ? invoke<boolean>("code_bridge_set_shell", { revision, shell }) : Promise.resolve(false);
export const onCodeBridgeShellAction = (handler: (action: CodeShellAction) => void) =>
  isTauri()
    ? listen<CodeShellAction>("code-bridge-shell-action", (e) => handler(e.payload))
    : Promise.resolve(noopUnlisten);
export const onCodeBridgeShellReady = (handler: (revision: number) => void) =>
  isTauri()
    ? listen<number>("code-bridge-shell-ready", (e) => handler(e.payload))
    : Promise.resolve(noopUnlisten);
export const codeBridgeSetTheme = (dark: boolean, colors: Record<string, string>) =>
  isTauri() ? invoke<void>("code_bridge_set_theme", { dark, colors }) : Promise.resolve();
export const onCodeBridgeAsk = (handler: (ask: CodeBridgeAsk) => void) =>
  isTauri()
    ? listen<CodeBridgeAsk>("code-bridge-ask", (e) => handler(e.payload))
    : Promise.resolve(noopUnlisten);
export const onCodeBridgeConnection = (handler: (connected: boolean) => void) =>
  isTauri()
    ? listen<{ connected: boolean }>("code-bridge-connection", (e) => handler(e.payload.connected))
    : Promise.resolve(noopUnlisten);
export const onCodeBridgeActiveEditor = (handler: (editor: CodeActiveEditor) => void) =>
  isTauri()
    ? listen<CodeActiveEditor>("code-bridge-active-editor", (e) => handler(e.payload))
    : Promise.resolve(noopUnlisten);
export const codeBridgeOpenFile = (path: string) =>
  isTauri() ? invoke<boolean>("code_bridge_open_file", { path }) : Promise.resolve(false);
export const codeBridgeOpenDiff = (path: string, staged: boolean) =>
  isTauri() ? invoke<boolean>("code_bridge_open_diff", { path, staged }) : Promise.resolve(false);
