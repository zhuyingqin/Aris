// @vitest-environment jsdom

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  ChatUiSessionUpdatedEvent,
  ProjectBriefView,
  ProjectIntentObservation,
} from "../../api/tauri";
import type { AgentTaskCard } from "../../api/agentTasks";
import PluginPanelShortcuts from "../../extensions/PluginPanelShortcuts";
import type { ActiveUiPanel } from "../../api/plugins";
import type {
  ChatReasoningEffortView,
  ChatTodoItem,
  ChatTurn,
  ComputePeer,
  DesktopProject,
  WorkTask,
} from "../../types";

const apiMocks = vi.hoisted(() => ({
  isTauri: vi.fn(() => true),
  chatStatus: vi.fn(() => Promise.resolve({ ready: true, model: "MiniMax-M3", provider: "anthropic-compat", contextWindow: 120_000, compactionBudget: 100_000 })),
  chatPermissionGet: vi.fn(() => Promise.resolve({ mode: "workspace-write", label: "Accept edits", description: "Read and edit workspace files" })),
  chatPermissionSet: vi.fn((_sessionId: string, mode: string) => Promise.resolve({ mode, label: mode, description: "" })),
  chatPermissionRespond: vi.fn(() => Promise.resolve()),
  chatComputerUseGet: vi.fn(() => Promise.resolve(false)),
  chatComputerUseSet: vi.fn((_sessionId: string, enabled: boolean) => Promise.resolve(enabled)),
  computerControlStatus: vi.fn(() => Promise.resolve({ active: false, sessionIds: [], sinceMs: null, language: "en" })),
  computerControlStop: vi.fn(() => Promise.resolve(0)),
  computerAccessPending: vi.fn(() => Promise.resolve([])),
  computerAccessRespond: vi.fn(() => Promise.resolve()),
  chatQuestionRespond: vi.fn(() => Promise.resolve()),
  chatCommandSpecs: vi.fn(() => Promise.resolve([])),
  skillsList: vi.fn(() => Promise.resolve([])),
  chatRunCommand: vi.fn(),
  chatSuggestTitle: vi.fn(() => Promise.resolve("Concise title")),
  configGet: vi.fn(() => Promise.resolve({ reviewEnabled: true })),
  configSet: vi.fn((patch: { reviewEnabled?: boolean }) => Promise.resolve({ reviewEnabled: patch.reviewEnabled ?? true })),
  gitStatus: vi.fn(() => Promise.resolve({ isRepository: false })),
  projectBriefGet: vi.fn(() => Promise.resolve({ mission: "Test project mission", goal: null })),
  projectSetCurrent: vi.fn<(id: string) => Promise<{ projects: DesktopProject[]; currentProject: DesktopProject }>>(),
  stateDir: vi.fn(() => Promise.resolve("F:/SomniQState")),
  backgroundProcessesList: vi.fn(() => Promise.resolve([])),
  projectBriefReview: vi.fn(() => Promise.resolve({ mission: "Test project mission", activity: null, goal: null })),
  projectIntentObserve: vi.fn<(
    projectId: string,
    sessionId: string,
    observations: ProjectIntentObservation[],
  ) => Promise<ProjectBriefView>>(() => Promise.resolve({ mission: "Test project mission", intent: null, goal: null })),
  chatRewindToUserMessage: vi.fn(() => Promise.resolve<number | null>(null)),
  chatSetContext: vi.fn((_sessionId: string, _messages: unknown[], _mode?: string) => Promise.resolve(0)),
  chatContextTokens: vi.fn(() => Promise.resolve<number | null>(null)),
  chatSessionLastModel: vi.fn((_id: string) => Promise.resolve<string | null>(null)),
  chatTasksGet: vi.fn<(_sessionId: string) => Promise<ChatTodoItem[]>>(() => Promise.resolve([])),
  chatDelete: vi.fn(() => Promise.resolve()),
  chatEventsReplay: vi.fn(() => Promise.resolve({ sessionId: "chat", eventCount: 0, lastSeq: 0, turns: [] })),
  chatEventsRead: vi.fn((_sessionId: string) => Promise.resolve([] as Array<{ kind: string; payload: unknown }>)),
  reviewWorkflowsList: vi.fn(() => Promise.resolve([])),
  reviewWorkflowTranscript: vi.fn<() => Promise<{
    sessionId: string;
    eventCount: number;
    lastSeq: number;
    turns: ChatTurn[];
  }>>(() => Promise.resolve({ sessionId: "wf", eventCount: 0, lastSeq: 0, turns: [] })),
  reviewWorkflowDiscuss: vi.fn(() => Promise.resolve({ text: "Workflow discussion reply", model: "MiniMax-M3", sessionId: "wf" })),
  chatUiSessionsList: vi.fn<() => Promise<unknown[]>>(() => Promise.resolve([])),
  chatUiSessionLoad: vi.fn<(_sessionId: string) => Promise<unknown | null>>(() => Promise.resolve(null)),
  chatUiTurnLoad: vi.fn<(_sessionId: string, _turnIndex: number) => Promise<unknown | null>>(
    () => Promise.resolve(null),
  ),
  chatUiSessionSave: vi.fn(() => Promise.resolve()),
  chatUiSessionDelete: vi.fn(() => Promise.resolve()),
  chatUiSessionsSave: vi.fn(() => Promise.resolve()),
  fileRead: vi.fn(() => Promise.resolve("")),
  fileReadText: vi.fn(() => Promise.resolve({ path: "notes.md", content: "# Notes", bytes: 7, version: "v1" })),
  fileReadBytes: vi.fn(() => Promise.resolve(new ArrayBuffer(0))),
  fileOpen: vi.fn(() => Promise.resolve()),
  fileReveal: vi.fn(() => Promise.resolve()),
  fileSearch: vi.fn(() => Promise.resolve([])),
  chatSend: vi.fn((_sessionId: string, _message: unknown) => Promise.resolve("")),
  chatModelOptions: vi.fn(() => Promise.resolve({ provider: "anthropic-compat", current: "MiniMax-M3", options: [{ value: "MiniMax-M3", label: "MiniMax-M3", description: null }] })),
  chatModelSet: vi.fn((model: string, _persist?: boolean) => Promise.resolve({ ready: true, model, provider: "anthropic-compat" })),
  chatReasoningEffortGet: vi.fn<(model?: string | null) => Promise<ChatReasoningEffortView>>(),
  chatReasoningEffortSet: vi.fn<(
    effort: string,
    model?: string | null,
  ) => Promise<ChatReasoningEffortView>>(),
  chatCancel: vi.fn(() => Promise.resolve()),
  chatReviewClear: vi.fn(() => Promise.resolve()),
  computePeersList: vi.fn<() => Promise<ComputePeer[]>>(() => Promise.resolve([])),
  onComputePeerEvent: vi.fn(() => Promise.resolve(() => undefined)),
  remoteAgentWorkspace: vi.fn(),
  remoteAgentSessions: vi.fn(),
  remoteAgentSessionOpen: vi.fn(),
  remoteAgentSessionCreate: vi.fn(),
  remoteAgentModelOptions: vi.fn(() => Promise.resolve({
    nodeId: "node-a",
    projectId: "project-a",
    sessionId: "remote-session-a",
    model: "Remote-M3",
    options: [{ value: "Remote-M3", label: "Remote-M3", description: null }],
  })),
  remoteAgentModelSet: vi.fn(),
  remoteAgentChatSend: vi.fn(),
  remoteAgentChatCancel: vi.fn(() => Promise.resolve()),
  workTaskList: vi.fn<() => Promise<WorkTask[]>>(() => Promise.resolve([])),
  onWorkTaskChanged: vi.fn<(
    handler: (event: { projectId: string }) => void,
  ) => Promise<() => void>>(() => Promise.resolve(() => undefined)),
  onChatDelta: vi.fn(() => Promise.resolve(() => undefined)),
  onChatThinkingDelta: vi.fn(() => Promise.resolve(() => undefined)),
  onChatTool: vi.fn(() => Promise.resolve(() => undefined)),
  onChatToolProgress: vi.fn(() => Promise.resolve(() => undefined)),
  onChatToolStart: vi.fn(() => Promise.resolve(() => undefined)),
  onChatToolResult: vi.fn(() => Promise.resolve(() => undefined)),
  onChatModelRetry: vi.fn(() => Promise.resolve(() => undefined)),
  onChatCompaction: vi.fn(() => Promise.resolve(() => undefined)),
  onChatPermissionRequest: vi.fn(() => Promise.resolve(() => undefined)),
  onChatPermissionResolved: vi.fn(() => Promise.resolve(() => undefined)),
  onChatReview: vi.fn(() => Promise.resolve(() => undefined)),
  onChatDone: vi.fn(() => Promise.resolve(() => undefined)),
  onChatError: vi.fn<(
    handler: (event: { sessionId: string; message: string; sessionPreserved?: boolean }) => void,
  ) => Promise<() => void>>(() => Promise.resolve(() => undefined)),
  onChatContextCompacted: vi.fn(() => Promise.resolve(() => undefined)),
  onChatContextWarning: vi.fn(() => Promise.resolve(() => undefined)),
  onRemoteChatSessionUpdated: vi.fn(() => Promise.resolve(() => undefined)),
  onChatUiSessionUpdated: vi.fn<(
    handler: (event: ChatUiSessionUpdatedEvent) => void,
  ) => Promise<() => void>>(() => Promise.resolve(() => undefined)),
  listenReviewWorkflowSessionUpdated: vi.fn(() => Promise.resolve(() => undefined)),
}));

const dialogMocks = vi.hoisted(() => ({
  open: vi.fn(() => Promise.resolve<string | null>("F:/project/docs/plan.md")),
}));

const agentMocks = vi.hoisted(() => ({
  chatAgentList: vi.fn<(...args: unknown[]) => Promise<AgentTaskCard[]>>(() => Promise.resolve([])),
  chatAgentDetail: vi.fn(() => Promise.resolve({ transcript: "Saved agent conversation" })),
  chatAgentInterrupt: vi.fn(() => Promise.resolve()),
  onChatAgents: vi.fn(() => Promise.resolve(() => undefined)),
  onChatAgentActivity: vi.fn(() => Promise.resolve(() => undefined)),
}));

const pluginMocks = vi.hoisted(() => ({
  usePanels: vi.fn<() => { panels: ActiveUiPanel[]; loaded: boolean; error: string; refresh: () => Promise<void> }>(),
  stateGet: vi.fn(() => Promise.resolve({ revision: 0, todoLists: {}, notes: {} })),
}));
vi.mock("../../extensions/useChatPluginPanels", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../extensions/useChatPluginPanels")>(),
  useChatPluginPanels: pluginMocks.usePanels,
}));
vi.mock("../../api/plugins", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../api/plugins")>(),
  pluginsUiStateGet: pluginMocks.stateGet,
}));
vi.mock("../../api/tauri", () => apiMocks);
vi.mock("../../api/agentTasks", () => agentMocks);
vi.mock("@tauri-apps/plugin-dialog", () => dialogMocks);
vi.mock("../../git/GitWorkspace", () => ({
  default: ({ embedded }: { embedded?: boolean }) => (
    <div data-testid="code-review-workspace" data-embedded={String(Boolean(embedded))}>Code review changes</div>
  ),
}));

vi.mock("../ChatThread", () => ({
  default: ({
    turns,
    visible,
    onContinue,
    onRetry,
    onOpenIndependentReview,
    hasEarlierTurns,
    loadingEarlierTurns,
    onLoadEarlierTurns,
  }: {
    turns: ChatTurn[];
    visible?: boolean;
    onContinue: () => void;
    onRetry: (turn: ChatTurn) => void;
    onOpenIndependentReview?: () => void;
    hasEarlierTurns?: boolean;
    loadingEarlierTurns?: boolean;
    onLoadEarlierTurns?: () => void | Promise<void>;
  }) => (
    <div data-testid="chat-thread" data-visible={String(visible)}>
      <div
        data-testid="chat-history-scroll"
        onScroll={(event) => {
          if (hasEarlierTurns && !loadingEarlierTurns && event.currentTarget.scrollTop <= 96) {
            void onLoadEarlierTurns?.();
          }
        }}
      />
      {turns.map((turn) => (
        <article key={turn.id} data-role={turn.role} data-origin={turn.origin}>
          {turn.blocks.map((block, index) => (
            block.kind === "text"
              ? <div key={index}>{block.text}</div>
              : block.kind === "review"
                ? <button key={index} aria-label="Open Reviewer status" onClick={onOpenIndependentReview}>Reviewer Agent</button>
                : null
          ))}
          {turn.stopped && <button onClick={onContinue}>Continue</button>}
          {turn.role === "assistant" && turn.error && <div role="alert">{turn.error}</div>}
          {turn.role === "assistant" && turn.error && <button onClick={() => onRetry(turn)}>Retry</button>}
        </article>
      ))}
    </div>
  ),
}));

vi.mock("../ChatComposer", () => ({
  default: ({
    input,
    busy,
    ready,
    modelName,
    modelOptions,
    onModelChange,
    onInputChange,
    onSubmit,
    reasoningSupported,
    reasoningApplied,
    reasoningEffort,
    onReasoningEffortChange,
    queuedMessages,
    queuePaused,
    onRemoveQueued,
    onResumeQueue,
  }: {
    queuedMessages?: ReadonlyArray<{ id: string; text: string }>;
    queuePaused?: boolean;
    onRemoveQueued?: (id: string) => void;
    onResumeQueue?: () => void;
    input: string;
    busy: boolean;
    ready?: boolean;
    modelName?: string | null;
    modelOptions?: Array<{ value: string; label: string }>;
    onModelChange?: (value: string) => void;
    onInputChange: (value: string) => void;
    onSubmit: () => void;
    reasoningSupported?: boolean;
    reasoningApplied?: boolean;
    reasoningEffort?: string;
    onReasoningEffortChange?: (value: string) => void;
  }) => (
    <div data-testid="chat-composer" data-busy={String(busy)} data-ready={String(ready)}>
      {modelName && <div>Model: {modelName}</div>}
      {queuedMessages?.map((item) => (
        <div key={item.id} data-testid="queued-message">
          {item.text}
          <button onClick={() => onRemoveQueued?.(item.id)}>Remove queued: {item.text}</button>
        </div>
      ))}
      {queuePaused && <button onClick={onResumeQueue}>Resume queue</button>}
      {modelOptions?.map((option) => (
        <button key={option.value} onClick={() => onModelChange?.(option.value)}>
          Model option: {option.label}
        </button>
      ))}
      {reasoningSupported && (
        // Mirrors the real pill, which falls back to the provider-default label
        // whenever the backend reports the effort as not applied.
        <div data-testid="reasoning-pill">
          Reasoning: {reasoningApplied ? reasoningEffort : "provider default"}
          <button onClick={() => onReasoningEffortChange?.("medium")}>Reasoning option: Medium</button>
        </div>
      )}
      <textarea
        aria-label="Message SomniQ"
        value={input}
        onChange={(event) => onInputChange(event.currentTarget.value)}
      />
      <button onClick={onSubmit}>Send message</button>
    </div>
  ),
}));

vi.mock("../ChatSidebar", () => ({
  default: ({
    sessions,
    onOpen,
    onNew,
    remotePeers = [],
    remoteWorkspaces = {},
    remoteSessionLists = {},
    selectedWorkspaceNodeId,
    onLoadRemoteTargets,
    onWorkspaceSelect,
    onRemoteProjectSelect,
    onOpenRemote,
  }: {
    sessions: { id: string; title: string }[];
    onOpen: (id: string) => void | Promise<void>;
    onNew: (projectId?: string, prompt?: string) => void | Promise<void>;
    remotePeers?: Array<{ nodeId: string; displayName: string }>;
    remoteWorkspaces?: Record<string, {
      projects: Array<{ projectId: string; title: string }>;
    }>;
    remoteSessionLists?: Record<string, {
      nodeId: string;
      projectId: string;
      sessions: Array<{ sessionId: string; title: string }>;
    }>;
    selectedWorkspaceNodeId?: string | null;
    onLoadRemoteTargets?: () => void;
    onWorkspaceSelect?: (nodeId: string | null) => void;
    onRemoteProjectSelect?: (nodeId: string, projectId: string) => void | Promise<void>;
    onOpenRemote?: (nodeId: string, projectId: string, sessionId: string) => void | Promise<void>;
  }) => (
    <aside data-testid="chat-sidebar">
      <button onClick={() => void onNew()}>Start new chat</button>
      <button onClick={onLoadRemoteTargets}>Switch local or remote computer</button>
      {remotePeers.map((peer) => (
        <button key={peer.nodeId} onClick={() => onWorkspaceSelect?.(peer.nodeId)}>
          Remote computer: {peer.displayName}
        </button>
      ))}
      {selectedWorkspaceNodeId && remoteWorkspaces[selectedWorkspaceNodeId]?.projects.map((project) => (
        <button
          key={project.projectId}
          onClick={() => void onRemoteProjectSelect?.(selectedWorkspaceNodeId, project.projectId)}
        >
          Remote project: {project.title}
        </button>
      ))}
      {selectedWorkspaceNodeId && Object.values(remoteSessionLists)
        .filter((history) => history.nodeId === selectedWorkspaceNodeId)
        .flatMap((history) => history.sessions.map((session) => (
          <button
            key={session.sessionId}
            onClick={() => void onOpenRemote?.(history.nodeId, history.projectId, session.sessionId)}
          >
            {session.title}
          </button>
        )))}
      {sessions.map((session) => (
        <button key={session.id} onClick={() => void onOpen(session.id)}>
          {session.title}
        </button>
      ))}
    </aside>
  ),
}));

import Chat, { chatStarters, clampSidePanelWidth } from "../Chat";
import { CURRENT_KEY, SESSIONS_KEY, makeSession } from "../model";
import { useStore } from "../../store";

const defaultProject: DesktopProject = {
  id: "default",
  name: "Default",
  path: "F:\\Agent\\Aris",
  addedAt: 0,
  lastOpenedAt: 0,
};

// Initial configured executor used by the reasoning-capability fixtures.
// A restored session can still run its own pinned model.
const CONFIGURED_EXECUTOR_MODEL = "MiniMax-M3";

// Mirrors `chat_reasoning_effort_get`/`_set`: the capability describes the model
// the caller names, and only a caller that names none gets answered from the
// configured executor.
function reasoningViewFor(model: string | null | undefined, effort: string): ChatReasoningEffortView {
  const target = model?.trim() || CONFIGURED_EXECUTOR_MODEL;
  const supported = /gpt-5|claude/i.test(target);
  return {
    supported,
    applied: supported,
    effort,
    options: supported ? ["none", "low", "medium", "high", "xhigh"] : [],
    transport: supported ? "provider_native" : "unsupported",
    message: supported ? undefined : "The active model does not expose a configurable reasoning effort.",
  };
}

function mockModelPreference(initialModel = CONFIGURED_EXECUTOR_MODEL) {
  let savedModel = initialModel;
  const statusFor = (model: string) => ({
    ready: true, model, provider: "anthropic-compat",
    contextWindow: 120_000, compactionBudget: 100_000,
  });
  apiMocks.chatStatus.mockImplementation(() => Promise.resolve(statusFor(savedModel)));
  apiMocks.chatModelOptions.mockImplementation(() => Promise.resolve({
    provider: "anthropic-compat", current: savedModel,
    options: [CONFIGURED_EXECUTOR_MODEL, "gpt-6.1-sol"].map((model) => ({
      value: model, label: model, description: null,
    })),
  }));
  apiMocks.chatModelSet.mockImplementation(async (model, persist) => {
    if (persist) savedModel = model;
    return statusFor(model);
  });
  return () => savedModel;
}

function seedChatWithTurns() {
  const session = makeSession("default");
  session.id = "session-export";
  session.title = "Export test";
  session.turns = [
    { id: "turn-user", role: "user", blocks: [{ kind: "text", text: "hello" }] },
  ];
  localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
  localStorage.setItem(CURRENT_KEY, session.id);
  return session;
}

describe("Chat export action", () => {
  beforeEach(() => {
    localStorage.clear();
    const portal = document.createElement("div");
    portal.id = "app-chat-actions-portal";
    document.body.appendChild(portal);
    vi.clearAllMocks();
    pluginMocks.usePanels.mockReturnValue({ panels: [], loaded: true, error: "", refresh: async () => {} });
    apiMocks.isTauri.mockReturnValue(true);
    agentMocks.chatAgentList.mockResolvedValue([]);
    apiMocks.chatStatus.mockResolvedValue({ ready: true, model: "MiniMax-M3", provider: "anthropic-compat", contextWindow: 120_000, compactionBudget: 100_000 });
    apiMocks.chatModelOptions.mockResolvedValue({
      provider: "anthropic-compat", current: CONFIGURED_EXECUTOR_MODEL,
      options: [{ value: CONFIGURED_EXECUTOR_MODEL, label: CONFIGURED_EXECUTOR_MODEL, description: null }],
    });
    // Mirrors the backend: a non-persistent switch still reports the model's
    // context budget, which chats pinned to a model rely on.
    apiMocks.chatModelSet.mockImplementation(async (model) => ({
      ready: true, model, provider: "anthropic-compat", contextWindow: 120_000, compactionBudget: 100_000,
    }));
    apiMocks.chatPermissionGet.mockResolvedValue({ mode: "workspace-write", label: "Accept edits", description: "Read and edit workspace files" });
    apiMocks.chatCommandSpecs.mockResolvedValue([]);
    apiMocks.skillsList.mockResolvedValue([]);
    apiMocks.chatUiSessionsList.mockResolvedValue([]);
    apiMocks.projectSetCurrent.mockImplementation(async (id) => {
      const projects = useStore.getState().projects;
      const currentProject = projects.find((project) => project.id === id);
      if (!currentProject) throw new Error(`Unknown project: ${id}`);
      return { projects, currentProject };
    });
    apiMocks.chatEventsReplay.mockResolvedValue({ sessionId: "chat", eventCount: 0, lastSeq: 0, turns: [] });
    apiMocks.chatEventsRead.mockResolvedValue([]);
    apiMocks.reviewWorkflowsList.mockResolvedValue([]);
    apiMocks.reviewWorkflowTranscript.mockResolvedValue({ sessionId: "wf", eventCount: 0, lastSeq: 0, turns: [] });
    apiMocks.reviewWorkflowDiscuss.mockResolvedValue({ text: "Workflow discussion reply", model: "MiniMax-M3", sessionId: "wf" });
    apiMocks.chatContextTokens.mockResolvedValue(null);
    apiMocks.chatSessionLastModel.mockResolvedValue(null);
    let storedEffort = "high";
    apiMocks.chatReasoningEffortGet.mockImplementation((model) =>
      Promise.resolve(reasoningViewFor(model, storedEffort)));
    apiMocks.chatReasoningEffortSet.mockImplementation((effort, model) => {
      storedEffort = effort;
      return Promise.resolve(reasoningViewFor(model, storedEffort));
    });
    apiMocks.chatTasksGet.mockResolvedValue([]);
    apiMocks.workTaskList.mockResolvedValue([]);
    apiMocks.onWorkTaskChanged.mockImplementation(() => Promise.resolve(() => undefined));
    apiMocks.chatUiSessionLoad.mockResolvedValue(null);
    apiMocks.chatUiSessionSave.mockResolvedValue(undefined);
    apiMocks.chatUiSessionDelete.mockResolvedValue(undefined);
    apiMocks.chatUiSessionsSave.mockResolvedValue(undefined);
    apiMocks.onChatUiSessionUpdated.mockImplementation(() => Promise.resolve(() => undefined));
    useStore.setState({
      tab: "chat",
      language: "en",
      pendingChatInput: null,
      pendingChatHandoff: null,
      pendingChatRunInput: null,
      pendingSidePanelFilePath: null,
      pendingSidePanelEvidence: null,
      // Sidebar visibility is store-owned (the titlebar toggles it), so it
      // outlives an unmount and has to be reset between cases.
      chatSidebarOpen: false,
      chatSidebarCollapsed: false,
      error: null,
      projects: [defaultProject],
      currentProject: defaultProject,
      projectBusy: false,
    });
  });

  afterEach(() => {
    cleanup();
    document.getElementById("app-chat-actions-portal")?.remove();
  });

  it("clamps a remembered side-panel width so the main task remains visible", () => {
    expect(clampSidePanelWidth(1_400, 1_150)).toBe(670);
    expect(clampSidePanelWidth(500, 1_150)).toBe(500);
    expect(clampSidePanelWidth(200, 1_150)).toBe(320);
    expect(clampSidePanelWidth(900, 600)).toBe(320);
  });

  it("offers the patent starter only while the Patents & copyright plugin is on", () => {
    for (const language of ["cn", "en", "es"] as const) {
      const on = chatStarters(language, false).map((starter) => starter.id);
      const off = chatStarters(language, true).map((starter) => starter.id);
      expect(on).toEqual(["literature", "patent", "review", "writing"]);
      expect(off).toEqual(["literature", "research", "review", "writing"]);
      expect(chatStarters(language, true).some((starter) => starter.prompt.includes("/patent"))).toBe(false);
    }
  });

  it("opens a user plugin in the existing sidebar and unloads it after disable", async () => {
    apiMocks.isTauri.mockReturnValue(false);
    const session = seedChatWithTurns();
    const contribution: ActiveUiPanel = {
      pluginName: "@lab/custom-desk", packageDigest: "abc", id: "desk", slot: "chat.sidebar", order: 0,
      title: { en: "My research desk", cn: "我的研究台" },
      widgets: [{ id: "todo", type: "todo-list", title: "Custom checklist" }],
    };
    pluginMocks.usePanels.mockReturnValue({ panels: [contribution], loaded: true, error: "", refresh: async () => {} });
    const view = render(<Chat />);
    expect(screen.queryByRole("button", { name: "Open plugin panel" })).toBeNull();
    render(<PluginPanelShortcuts panels={[contribution]} projectPath={defaultProject.path} language="en" />);
    fireEvent.click(screen.getByRole("button", { name: "My research desk" }));
    await screen.findByRole("tab", { name: "My research desk" });
    await screen.findByRole("region", { name: "Custom checklist" });
    expect(pluginMocks.stateGet).toHaveBeenCalledWith(defaultProject.path, "@lab/custom-desk", "desk", session.id);
    fireEvent.click(screen.getByRole("button", { name: "My research desk" }));
    expect(screen.getAllByRole("tab", { name: "My research desk" })).toHaveLength(1);
    pluginMocks.usePanels.mockReturnValue({ panels: [], loaded: true, error: "", refresh: async () => {} });
    view.rerender(<Chat />);
    await waitFor(() => expect(screen.queryByRole("region", { name: "Custom checklist" })).toBeNull());
    expect(screen.queryByRole("tab", { name: "My research desk" })).toBeNull();
  });

  it("reserves a right-side lane for the summary and exposes the side-panel toggle", async () => {
    render(<Chat />);

    // The summary starts collapsed; only the user's click opens it.
    await userEvent.click(await screen.findByRole("button", { name: "Show project summary" }));
    await waitFor(() => {
      expect(document.querySelector(".chat-project-brief-sidebar .project-brief-card")).toBeTruthy();
    });
    expect(document.querySelector(".chat-root")?.classList.contains("chat-project-brief-open")).toBe(true);
    expect(document.getElementById("project-brief-popover")).toBeTruthy();
    expect(document.querySelector(".chat > .project-brief-card")).toBeNull();
    expect(document.querySelector(".chat-head-actions .chat-project-brief-toggle")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Show or hide side panel" })).toBeTruthy();
    expect(screen.queryByRole("navigation", { name: "Side panel navigation" })).toBeNull();

    await userEvent.click(screen.getByRole("button", { name: "Collapse project summary" }));
    await waitFor(() => expect(document.getElementById("project-brief-popover")).toBeNull());
    expect(document.querySelector(".chat-root")?.classList.contains("chat-project-brief-open")).toBe(false);
  });

  it("keeps the project summary collapsed until the user opens it, then remembers the choice", async () => {
    const first = render(<Chat />);
    const toggle = await screen.findByRole("button", { name: "Show project summary" });
    expect(document.getElementById("project-brief-popover")).toBeNull();
    expect(toggle.getAttribute("aria-pressed")).toBe("false");

    await userEvent.click(toggle);
    await waitFor(() => expect(document.getElementById("project-brief-popover")).toBeTruthy());
    first.unmount();

    render(<Chat />);
    await waitFor(() => expect(document.getElementById("project-brief-popover")).toBeTruthy());
  });

  it("launches agent conversations from the summary, reuses tabs, and restores them without running a new chat", async () => {
    const session = makeSession("default");
    session.id = "session-delegation";
    session.title = "Delegation test";
    session.turns = [{ id: "delegation-user", role: "user", blocks: [{ kind: "text", text: "Check the research evidence" }] }];
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatUiSessionsList.mockResolvedValue([session]);
    apiMocks.chatUiSessionLoad.mockResolvedValue(session);
    const agent: AgentTaskCard = {
      revision: 1, sessionId: "agent-survey", rootSessionId: session.id, path: "/root/survey_agent", projectId: "default",
      status: { state: "running" }, pendingMail: 0,
      task: { reason: "Independent evidence", task: "Review recent time-series research", inputs: "Research sources", deliverable: "Evidence summary", stopCondition: "Sources checked", model: "configured-executor", connection: "local config", permission: "read-only", workspace: "F:/project", maxIterations: 16, maxSeconds: 600 },
      lastActivity: "read_file", interruptionReason: null, sessionPath: "F:/project/agents/survey.json", evidencePath: "F:/project/agents/survey.events.jsonl",
    };
    agentMocks.chatAgentList.mockImplementation(async (id) => id === session.id ? [agent] : []);
    const first = render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: session.title }));
    await userEvent.click(await screen.findByRole("button", { name: "Show project summary" }));
    const summary = within(document.getElementById("project-brief-popover")!);
    const launchList = await summary.findByRole("button", { name: "View agents" });
    expect(document.querySelector(".project-brief-body")?.contains(launchList)).toBe(true);
    expect(summary.queryByRole("button", { name: /Open agent/ })).toBeNull();
    expect(document.querySelector("main.chat .agent-task-cards")).toBeNull();
    expect(agentMocks.chatAgentDetail).not.toHaveBeenCalled();
    await userEvent.click(launchList);
    expect(await screen.findByRole("tab", { name: "Agents" })).toBeTruthy();
    const launch = await screen.findByRole("button", { name: "Open agent Literature search" });
    await userEvent.click(launch);
    expect(await screen.findByRole("tab", { name: "Literature search" })).toBeTruthy();
    expect(await screen.findByText("Saved agent conversation")).toBeTruthy();
    expect(agentMocks.chatAgentDetail).toHaveBeenCalledWith(session.id, "default", agent.sessionId);
    expect(document.getElementById("project-brief-popover")).toBeNull();

    await userEvent.click(screen.getByRole("button", { name: "Show project summary" }));
    await userEvent.click(within(document.getElementById("project-brief-popover")!).getByRole("button", { name: "View agents" }));
    await userEvent.click(await screen.findByRole("button", { name: "Open agent Literature search" }));
    expect(screen.getAllByRole("tab", { name: "Literature search" })).toHaveLength(1);
    expect(document.querySelector(".side-task-panel")).toBeNull();
    await waitFor(() => expect(localStorage.getItem(`somniq-side-panel-state-v1:default:${session.id}`)).toContain('"kind":"agent"'));
    first.unmount();
    localStorage.setItem(CURRENT_KEY, session.id);
    render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: session.title }));
    expect(await screen.findByRole("tab", { name: "Literature search" })).toBeTruthy();
    expect(await screen.findByText("Saved agent conversation")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Close side panel tab: Literature search" }));
    expect(screen.queryByRole("tab", { name: "Literature search" })).toBeNull();
    expect(await screen.findByRole("button", { name: "Open agent Literature search" })).toBeTruthy();
    expect(agentMocks.chatAgentInterrupt).not.toHaveBeenCalled();
    expect(apiMocks.chatSend).not.toHaveBeenCalled();
  });

  it("does not portal head actions into the header when embedded", () => {
    render(<Chat embedded />);
    expect(document.querySelectorAll(".chat-head-actions")).toHaveLength(0);
  });

  it("tells the kept-alive transcript when the Chat page is reopened", () => {
    render(<Chat />);
    expect(screen.getByTestId("chat-thread").dataset.visible).toBe("true");
    act(() => useStore.setState({ tab: "typeset" }));
    expect(screen.getByTestId("chat-thread").dataset.visible).toBe("false");
    act(() => useStore.setState({ tab: "chat" }));
    expect(screen.getByTestId("chat-thread").dataset.visible).toBe("true");
  });

  it("keeps an embedded transcript visible on its host page", () => {
    useStore.setState({ tab: "typeset" });
    render(<Chat embedded />);
    expect(screen.getByTestId("chat-thread").dataset.visible).toBe("true");
  });

  it("keeps the host tab when an embedded Chat starts a session", async () => {
    // Typeset's writing assistant embeds this Chat. Starting a new chat there
    // used to switch the app to the Chat tab, throwing the user out of the
    // document they were writing. Opening an existing session runs through the
    // same helper.
    useStore.setState({ tab: "typeset" });
    render(<Chat embedded />);

    await userEvent.click(screen.getByRole("button", { name: "Start new chat" }));
    expect(useStore.getState().tab).toBe("typeset");
  });

  it("switches to the Chat tab when a standalone Chat starts a session", async () => {
    useStore.setState({ tab: "typeset" });
    render(<Chat />);

    await userEvent.click(screen.getByRole("button", { name: "Start new chat" }));
    await waitFor(() => expect(useStore.getState().tab).toBe("chat"));
  });

  it("shows the authoritative live status of an opened work-task transcript", async () => {
    const changedHandlers: Array<(event: { projectId: string }) => void> = [];
    apiMocks.onWorkTaskChanged.mockImplementation((handler) => {
      changedHandlers.push(handler);
      return Promise.resolve(() => undefined);
    });
    const session = {
      ...makeSession("default"),
      id: "work-task-task-a-1",
      title: "Build survey",
      ownerKind: "work_task" as const,
    };
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatUiSessionsList.mockResolvedValue([{
      ...session,
      turns: [],
      turnsLoaded: false,
    }]);
    apiMocks.chatUiSessionLoad.mockResolvedValue({
      ...session,
      turnsLoaded: true,
    });
    apiMocks.workTaskList.mockResolvedValue([{
      id: "task-a",
      title: session.title,
      prompt: "Build it",
      status: "running",
      sortOrder: 0,
      runSeq: 1,
      sessionId: session.id,
      createdAt: 1,
      updatedAt: 2,
    }]);

    render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: session.title }));

    const status = await screen.findByRole("status");
    expect(status.textContent).toContain("Task status: Running");
    expect(screen.getByText(/continuing in the background/)).toBeTruthy();

    apiMocks.workTaskList.mockResolvedValue([{
      id: "task-a",
      title: session.title,
      prompt: "Build it",
      status: "review",
      sortOrder: 0,
      runSeq: 1,
      sessionId: session.id,
      createdAt: 1,
      updatedAt: 3,
    }]);
    changedHandlers.forEach((handler) => handler({ projectId: "default" }));

    await waitFor(() => expect(status.textContent).toContain("Task status: Awaiting your review"));
    expect(screen.getByText(/waiting for your confirmation/)).toBeTruthy();
  });

  it("restores the current session task plan when loaded turns contain no TodoWrite block", async () => {
    const session = makeSession("default");
    session.id = "session-persisted-tasks";
    session.title = "Persisted task recovery";
    session.turns = [
      { id: "turn-user", role: "user", blocks: [{ kind: "text", text: "Continue the repair" }] },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatTasksGet.mockImplementation((sessionId: string) => Promise.resolve(
      sessionId === session.id
        ? [{
            content: "Repair task persistence",
            activeForm: "Repairing task persistence",
            status: "in_progress" as const,
          }]
        : [],
    ));

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: session.title }));
    await waitFor(() => expect(apiMocks.chatTasksGet).toHaveBeenCalledWith(session.id, session.projectId));
    const workflow = await screen.findByTitle("Repairing task persistence");
    await userEvent.click(workflow);
    expect(screen.getByRole("list").textContent).toContain("Repairing task persistence");
  });

  it("does not restore a stale persisted plan after a successful clear in the transcript", async () => {
    const session = makeSession("default");
    session.id = "session-cleared-tasks";
    session.title = "Cleared task recovery";
    session.turns = [{
      id: "clear-plan", role: "assistant", blocks: [{
        kind: "tool", name: "TodoWrite", input: JSON.stringify({ todos: [] }), output: JSON.stringify({ newTodos: [] }),
      }],
    }];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatTasksGet.mockResolvedValue([{
      content: "Old incomplete step", activeForm: "Running old incomplete step", status: "in_progress",
    }]);
    render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: session.title }));
    await waitFor(() => expect(apiMocks.chatTasksGet).toHaveBeenCalledWith(session.id, session.projectId));
    expect(screen.queryByTitle("Running old incomplete step")).toBeNull();
  });

  it("asks the backend to review project activity after a completed user question", async () => {
    const sessionUpdateHandlers: Array<(event: ChatUiSessionUpdatedEvent) => void> = [];
    apiMocks.onChatUiSessionUpdated.mockImplementation((handler) => {
      sessionUpdateHandlers.push(handler);
      return Promise.resolve(() => undefined);
    });
    const session = makeSession("default");
    session.id = "session-project-review";
    session.title = "Project review cadence";
    session.turns = [
      { id: "prior-user", role: "user", blocks: [{ kind: "text", text: "Earlier question" }] },
      { id: "prior-assistant", role: "assistant", blocks: [{ kind: "text", text: "Earlier answer" }] },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatSend.mockResolvedValue("Completed answer");

    render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: "Project review cadence" }));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "What is our core focus now?");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() => expect(apiMocks.projectIntentObserve).toHaveBeenCalledWith(
      "default",
      session.id,
      [expect.objectContaining({ text: "What is our core focus now?" })],
    ));
    expect(apiMocks.projectBriefReview).not.toHaveBeenCalled();
    const observation = apiMocks.projectIntentObserve.mock.calls.at(0)?.[2]?.[0];
    if (!observation) throw new Error("Expected a project-intent observation");
    for (const handler of sessionUpdateHandlers) {
      handler({
        sessionId: session.id,
        operation: "saved",
        latestUserTurnId: observation.id,
        assistantComplete: true,
        contextTokens: 80_000,
        contextTokensUserTurnId: "prior-user",
      });
    }
    expect(apiMocks.projectBriefReview).not.toHaveBeenCalled();
    for (const handler of sessionUpdateHandlers) {
      handler({
        sessionId: session.id,
        operation: "saved",
        latestUserTurnId: observation.id,
        assistantComplete: true,
        contextTokens: 90_000,
        contextTokensUserTurnId: observation.id,
      });
    }
    await waitFor(() => expect(apiMocks.projectBriefReview).toHaveBeenCalledWith("default", {
      sessionId: session.id,
      contextTokens: 90_000,
      compactionBudget: 100_000,
      compacted: false,
    }));
  });

  it("reuses the Chat session owned by the same workflow handoff", async () => {
    useStore.setState({
      pendingChatHandoff: {
        projectId: defaultProject.id,
        conversationKey: "review-workflow:wf-1",
        sessionId: "wf-wf-1",
        title: "Workflow · Evidence review",
        input: "First workflow snapshot",
        projectedTurns: [{
          id: "workflow-stage:wf-1:scope",
          role: "assistant",
          readOnly: true,
          blocks: [{ kind: "text", text: "Scope stage is ready" }],
        }],
        projectedTurnIds: ["workflow-stage:wf-1:scope"],
        draft: "Review the current stage",
        activate: true,
      },
    });
    render(<Chat />);

    const composer = await screen.findByRole("textbox", { name: "Message SomniQ" }) as HTMLTextAreaElement;
    await waitFor(() => expect(composer.value).toBe("Review the current stage"));
    expect(screen.queryByText("Scope stage is ready")).toBeNull();
    await waitFor(() => expect(apiMocks.reviewWorkflowTranscript).toHaveBeenCalledWith("wf-1"));
    await waitFor(() => expect(apiMocks.chatUiSessionSave).toHaveBeenCalledWith(
      expect.objectContaining({
        id: "wf-wf-1",
        workflowContextKey: "review-workflow:wf-1",
      }),
    ));
    const savedSessions = apiMocks.chatUiSessionSave.mock.calls as unknown as Array<[
      { id: string; workflowContextKey?: string },
    ]>;
    const firstSession = savedSessions
      .map(([session]) => session as { id: string; workflowContextKey?: string })
      .find((session) => session.workflowContextKey === "review-workflow:wf-1");
    expect(firstSession).toBeTruthy();

    fireEvent.change(composer, { target: { value: "My unsent workflow question" } });

    act(() => {
      useStore.getState().setPendingChatHandoff({
        projectId: defaultProject.id,
        conversationKey: "review-workflow:wf-1",
        sessionId: "wf-wf-1",
        title: "Workflow · Evidence review",
        input: "Updated workflow snapshot",
        projectedTurns: [{
          id: "workflow-stage:wf-1:scope",
          role: "assistant",
          readOnly: true,
          blocks: [{ kind: "text", text: "Scope stage passed" }],
        }],
        projectedTurnIds: ["workflow-stage:wf-1:scope"],
        draft: "Review the current stage",
        activate: true,
      });
    });

    await waitFor(() => {
      expect(composer.value).toBe("My unsent workflow question");
      expect(screen.queryByText("Scope stage passed")).toBeNull();
    });
    await waitFor(() => {
      const matchingIds = new Set(
        (apiMocks.chatUiSessionSave.mock.calls as unknown as Array<[
          { id: string; workflowContextKey?: string },
        ]>)
          .map(([session]) => session as { id: string; workflowContextKey?: string })
          .filter((session) => session.workflowContextKey === "review-workflow:wf-1")
          .map((session) => session.id),
      );
      expect(matchingIds).toEqual(new Set([firstSession!.id]));
    });

    fireEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.reviewWorkflowDiscuss).toHaveBeenCalledWith(
      expect.objectContaining({
        runId: "wf-1",
        text: "My unsent workflow question",
      }),
    ));
    expect(apiMocks.chatSend).not.toHaveBeenCalled();
  });

  it("replays a project-scoped workflow transcript instead of a cached projection", async () => {
    const stored = makeSession(defaultProject.id);
    stored.id = "wf-lazy-review";
    stored.title = "Workflow · Stored review";
    stored.workflowContextKey = "review-workflow:lazy-review";
    stored.workflowProjectionTurnIds = ["workflow-stage:lazy-review:scope"];
    stored.turns = [{
      id: "workflow-stage:lazy-review:scope",
      role: "assistant",
      readOnly: true,
      blocks: [{ kind: "text", text: "Old scope projection" }],
    }];
    stored.turnCount = stored.turns.length;
    apiMocks.chatUiSessionsList.mockResolvedValue([{ ...stored, turns: [], turnsLoaded: false }]);
    apiMocks.reviewWorkflowTranscript.mockResolvedValue({
      sessionId: "wf-lazy-review",
      eventCount: 4,
      lastSeq: 4,
      turns: [
        { id: "event-1-user", role: "user", blocks: [{ kind: "text", text: "Real executor request" }] },
        { id: "event-2-assistant", role: "assistant", blocks: [{ kind: "text", text: "Real executor response" }] },
      ],
    });
    useStore.setState({
      pendingChatHandoff: {
        projectId: defaultProject.id,
        conversationKey: "review-workflow:lazy-review",
        sessionId: "wf-lazy-review",
        workflowRunId: "lazy-review",
        title: "Workflow · Updated review",
        input: "",
        activate: true,
      },
    });

    render(<Chat />);

    expect(await screen.findByText("Real executor response")).toBeTruthy();
    expect(screen.queryByText("Old scope projection")).toBeNull();
    expect(apiMocks.reviewWorkflowTranscript).toHaveBeenCalledWith("lazy-review");
    expect(apiMocks.chatUiSessionLoad).not.toHaveBeenCalledWith("wf-lazy-review");
  });

  it("hydrates and persists backend context tokens for a legacy compacted chat", async () => {
    const session = seedChatWithTurns();
    apiMocks.chatContextTokens.mockResolvedValue(32_768);

    render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: "Export test" }));

    await waitFor(() => expect(apiMocks.chatContextTokens).toHaveBeenCalledWith(session.id, session.projectId));
    await waitFor(() => expect(apiMocks.chatUiSessionSave).toHaveBeenCalledWith(
      expect.objectContaining({ id: session.id, contextTokens: 32_768 }),
    ));
  });

  it("loads earlier restart-preview turns from upward scrolling in bounded batches", async () => {
    const allTurns = Array.from({ length: 30 }, (_, index): ChatTurn => ({
      id: `saved-turn-${index}`,
      role: index % 2 === 0 ? "user" : "assistant",
      blocks: [{ kind: "text", text: `saved message ${index}` }],
    }));
    const partial = {
      ...makeSession("default"),
      id: "partial-chat",
      title: "Long saved chat",
      turns: allTurns.slice(18),
      turnsLoaded: true,
      turnsPartial: true,
      turnCount: allTurns.length,
      loadedTurnStartIndex: 18,
      questionCountBeforeLoadedTurns: 9,
      partialBaseTurnIds: allTurns.slice(18).map((turn) => turn.id),
    };
    apiMocks.chatUiSessionsList.mockResolvedValue([{
      ...partial,
      turns: [],
      turnsLoaded: false,
    }]);
    apiMocks.chatUiSessionLoad.mockResolvedValue(partial);
    apiMocks.chatUiTurnLoad.mockImplementation((_sessionId: string, turnIndex: number) => (
      Promise.resolve(allTurns[turnIndex])
    ));
    localStorage.setItem(CURRENT_KEY, partial.id);

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Long saved chat" }));
    expect(screen.queryByRole("button", { name: "Load earlier messages" })).toBeNull();
    const history = screen.getByTestId("chat-history-scroll");
    Object.defineProperty(history, "scrollTop", { configurable: true, value: 0 });
    fireEvent.scroll(history);
    await waitFor(() => expect(apiMocks.chatUiTurnLoad).toHaveBeenCalledTimes(12));
    expect(apiMocks.chatUiTurnLoad.mock.calls.map((call) => call[1])).toEqual(
      Array.from({ length: 12 }, (_, index) => index + 6),
    );
    expect(await screen.findByText("saved message 6")).toBeTruthy();

    fireEvent.scroll(history);
    await waitFor(() => expect(apiMocks.chatUiTurnLoad).toHaveBeenCalledTimes(18));
    expect(apiMocks.chatUiTurnLoad.mock.calls.slice(12).map((call) => call[1])).toEqual(
      Array.from({ length: 6 }, (_, index) => index),
    );
    expect(await screen.findByText("saved message 0")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Load earlier messages" })).toBeNull();
  });

  it("persists the automatic review toggle from the project summary", async () => {
    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Show project summary" }));
    const toggle = await screen.findByRole("switch", { name: "Toggle automatic review" });
    expect(toggle.getAttribute("aria-checked")).toBe("true");

    await userEvent.click(toggle);

    await waitFor(() => expect(apiMocks.configSet).toHaveBeenCalledWith({ reviewEnabled: false }));
    await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("false"));
    // The switch sits in the summary header; what the state means is its tooltip.
    expect(toggle.getAttribute("title")).toContain("Future chat turns will skip the automatic Reviewer");
  });

  it("keeps the main task visible beside a hideable, extensible side panel", async () => {
    render(<Chat />);

    expect(document.getElementById("side-task-panel")).toBeNull();
    expect(screen.queryByRole("tab", { name: "Review" })).toBeNull();
    expect(screen.queryByRole("tab", { name: "Image workflow" })).toBeNull();
    expect(document.querySelector(".image-workflow-panel")).toBeNull();

    await userEvent.click(await screen.findByRole("button", { name: "Show project summary" }));
    await waitFor(() => expect(document.getElementById("project-brief-popover")).toBeTruthy());
    await userEvent.click(screen.getByRole("button", { name: "Show or hide side panel" }));

    await waitFor(() => expect(screen.getByRole("tab", { name: "Side task 1" })).toBeTruthy());
    expect(document.getElementById("project-brief-popover")).toBeNull();
    expect(document.querySelector(".chat-root")?.classList.contains("side-task-open")).toBe(true);
    expect(document.querySelector(".chat-root")?.classList.contains("chat-project-brief-open")).toBe(false);
    expect(document.querySelector('.chat > [data-testid="chat-thread"]')).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Side task 1" }).getAttribute("aria-selected")).toBe("true");

    await userEvent.click(screen.getByRole("button", { name: "Add side panel tab" }));
    await userEvent.click(screen.getByRole("menuitem", { name: /Review changes/ }));
    expect(screen.getByRole("tab", { name: "Review" }).getAttribute("aria-selected")).toBe("true");
    expect(await screen.findByTestId("code-review-workspace")).toBeTruthy();
    expect(screen.getByTestId("code-review-workspace").getAttribute("data-embedded")).toBe("true");

    await userEvent.click(screen.getByRole("button", { name: "Add side panel tab" }));
    await userEvent.click(screen.getByRole("menuitem", { name: /Open image workflow/ }));
    expect(screen.getAllByRole("tab")).toHaveLength(3);
    expect(screen.getByRole("tab", { name: "Image workflow" }).getAttribute("aria-selected")).toBe("true");
    expect(document.querySelector(".image-workflow-panel")).toBeTruthy();

    await userEvent.click(screen.getByRole("button", { name: "Add side panel tab" }));
    await userEvent.click(screen.getByRole("menuitem", { name: /New side task/ }));
    expect(screen.getAllByRole("tab")).toHaveLength(4);
    expect(screen.getByRole("tab", { name: "Side task 2" }).getAttribute("aria-selected")).toBe("true");

    // The side-panel toggle has a single home in the app toolbar, so the
    // tab strip remains compact and every toolbar icon shares one alignment.
    expect(screen.queryByRole("button", { name: "Hide side panel" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Show or hide side panel" }));
    expect(document.querySelector(".chat-root")?.classList.contains("side-task-open")).toBe(false);
    expect(document.getElementById("side-task-panel")?.hidden).toBe(true);
    expect(document.querySelectorAll(".side-task-panel")).toHaveLength(2);

    await userEvent.click(screen.getByRole("button", { name: "Show or hide side panel" }));
    expect(document.querySelector(".chat-root")?.classList.contains("side-task-open")).toBe(true);
    expect(screen.getByRole("tab", { name: "Side task 2" }).getAttribute("aria-selected")).toBe("true");

    await userEvent.click(screen.getByRole("button", { name: "Close side panel tab: Side task 2" }));
    expect(screen.queryByRole("tab", { name: "Side task 2" })).toBeNull();
    expect(screen.getByRole("tab", { name: "Image workflow" }).getAttribute("aria-selected")).toBe("true");
  });

  it("opens a picked file as a reading tab in the side panel", async () => {
    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Show or hide side panel" }));
    await waitFor(() => expect(screen.getByRole("tab", { name: "Side task 1" })).toBeTruthy());

    await userEvent.click(screen.getByRole("button", { name: "Add side panel tab" }));
    await userEvent.click(screen.getByRole("menuitem", { name: /Open file/ }));

    await waitFor(() => expect(screen.getByRole("tab", { name: "plan.md" })).toBeTruthy());
    expect(screen.getByRole("tab", { name: "plan.md" }).getAttribute("aria-selected")).toBe("true");
    await waitFor(() => expect(apiMocks.fileReadText).toHaveBeenCalledWith("F:/project/docs/plan.md"));
    // A reading tab always offers its path back to the main task.
    expect(await screen.findByRole("button", { name: "Send to main task" })).toBeTruthy();
  });

  it("restores side task tabs and the active workspace for the same main task", async () => {
    const session = makeSession("default");
    session.id = "session-side-panel-state";
    session.title = "Side panel state";
    session.turns = [
      { id: "side-panel-state-user", role: "user", blocks: [{ kind: "text", text: "Keep this task" }] },
    ];
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatUiSessionsList.mockResolvedValue([{
      ...session,
      turns: [],
      turnsLoaded: false,
    }]);
    apiMocks.chatUiSessionLoad.mockResolvedValue({
      ...session,
      turnsLoaded: true,
    });
    const firstView = render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: session.title }));
    await userEvent.click(screen.getByRole("button", { name: "Show or hide side panel" }));
    await waitFor(() => expect(screen.getByRole("tab", { name: "Side task 1" })).toBeTruthy());
    await userEvent.click(screen.getByRole("button", { name: "Add side panel tab" }));
    await userEvent.click(screen.getByRole("menuitem", { name: /Review changes/ }));
    expect(await screen.findByTestId("code-review-workspace")).toBeTruthy();

    await waitFor(() => {
      const key = Array.from({ length: localStorage.length }, (_, index) => localStorage.key(index))
        .find((candidate) => (
          candidate?.startsWith("somniq-side-panel-state-v1:")
          && candidate.endsWith(":" + encodeURIComponent(session.id))
        ));
      expect(key).toBeTruthy();
      const stored = JSON.parse(localStorage.getItem(key!) ?? "{}") as {
        tabs?: Array<{ kind: string }>;
        activeId?: string | null;
        open?: boolean;
      };
      expect(stored.tabs?.map((tab) => tab.kind)).toEqual(["task", "review"]);
      expect(stored.activeId).toBeTruthy();
      expect(stored.open).toBe(true);
    });

    firstView.unmount();
    localStorage.setItem(CURRENT_KEY, session.id);
    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: session.title }));
    await waitFor(() => expect(screen.getByRole("tab", { name: "Review" })).toBeTruthy());
    expect(screen.getByRole("tab", { name: "Side task 1" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Review" }).getAttribute("aria-selected")).toBe("true");
    expect(document.querySelector(".chat-root")?.classList.contains("side-task-open")).toBe(true);
    expect(await screen.findByTestId("code-review-workspace")).toBeTruthy();
  });

  it("consumes a reading request raised from inside the thread", async () => {
    render(<Chat />);
    await waitFor(() => expect(document.querySelector(".chat-root")).toBeTruthy());

    // File links in tool cards and markdown ask through the store; PDFs route
    // here instead of taking over the LaTeX workspace.
    useStore.setState({ pendingSidePanelFilePath: "F:/project/docs/report.md" });

    await waitFor(() => expect(screen.getByRole("tab", { name: "report.md" })).toBeTruthy());
    expect(document.querySelector(".chat-root")?.classList.contains("side-task-open")).toBe(true);
    expect(useStore.getState().pendingSidePanelFilePath).toBeNull();
  });

  it("opens a cited PDF evidence request in the existing side-panel workspace", async () => {
    render(<Chat />);
    await waitFor(() => expect(document.querySelector(".chat-root")).toBeTruthy());

    useStore.setState({
      pendingSidePanelEvidence: {
        path: "F:/project/papers/paper-1.pdf",
        paperId: "paper-1",
        page: 7,
        citation: "[paper-1 p.7]",
        quotes: ["Only 20 samples were used in the evaluation."],
        requestKey: "evidence-request-1",
      },
    });

    await waitFor(() => expect(screen.getByRole("tab", { name: "paper-1.pdf" })).toBeTruthy());
    expect(document.querySelector(".chat-root")?.classList.contains("side-task-open")).toBe(true);
    expect(useStore.getState().pendingSidePanelEvidence).toBeNull();
  });

  it("keeps Reviewer details closed until the in-chat Agent badge is clicked", async () => {
    const session = makeSession("default");
    session.id = "session-independent-review";
    session.title = "Reviewed task";
    session.turns = [
      { id: "review-user", role: "user", blocks: [{ kind: "text", text: "Implement and verify this change" }] },
      {
        id: "review-assistant",
        role: "assistant",
        streaming: true,
        blocks: [{
          kind: "review",
          phase: "reviewing",
          attempt: 1,
          maxRevisions: 2,
          reviewerProvider: "openai",
          reviewerModel: "gpt-5-reviewer",
        }],
      },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatEventsRead.mockResolvedValue([{
      kind: "independent_review",
      payload: {
        sessionId: session.id,
        phase: "reviewing",
        attempt: 1,
        maxRevisions: 2,
        reviewerProvider: "openai",
        reviewerModel: "gpt-5-reviewer",
      },
    }]);

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Reviewed task" }));
    expect(screen.queryByRole("tab", { name: "Review", hidden: true })).toBeNull();
    expect(screen.queryByRole("tab", { name: "Independent Reviewer", hidden: true })).toBeNull();
    expect(document.querySelector(".chat-root")?.classList.contains("side-task-open")).toBe(false);
    expect(document.getElementById("side-task-panel")).toBeNull();

    await userEvent.click(screen.getByRole("button", { name: "Open Reviewer status" }));

    await waitFor(() => expect(document.querySelector(".chat-root")?.classList.contains("side-task-open")).toBe(true));
    expect(screen.getByRole("tab", { name: "Independent Reviewer" }).getAttribute("aria-selected")).toBe("true");
    expect(screen.queryByRole("tab", { name: "Review" })).toBeNull();
    expect(document.getElementById("side-task-panel")?.hidden).toBe(false);
  });

  it("runs /export for the current chat and appends the exported path", async () => {
    const session = seedChatWithTurns();
    apiMocks.chatRunCommand.mockResolvedValue({
      handled: true,
      message: "Exported conversation to C:\\Users\\wt\\chat.md",
      prompt: null,
      selection: null,
      replaceTurns: false,
      openSettings: false,
      refreshStatus: false,
    });

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Export test" }));
    await userEvent.click(await screen.findByRole("button", { name: /^(Export|导出)$/ }));
    expect(screen.getByRole("button", { name: /Export debug bundle|故障调试包/ })).toBeTruthy();
    const exportButton = await screen.findByRole("button", { name: /Export current chat|导出当前对话/ });
    expect((exportButton as HTMLButtonElement).disabled).toBe(false);

    await userEvent.click(exportButton);

    await waitFor(() => expect(apiMocks.chatRunCommand).toHaveBeenCalledWith(session.id, "/export", session.projectId));
    expect(await screen.findByText("Exported conversation to C:\\Users\\wt\\chat.md")).toBeTruthy();
  });

  it("runs pending slash-command handoffs from other views", async () => {
    const session = seedChatWithTurns();
    apiMocks.chatRunCommand.mockResolvedValue({
      handled: true,
      message: "Agent search started",
      prompt: null,
      selection: null,
      replaceTurns: false,
      openSettings: false,
      refreshStatus: false,
    });
    useStore.setState({ pendingChatRunInput: '/research-lit "retrieval agents"' });

    render(<Chat />);

    await waitFor(() =>
      expect(apiMocks.chatRunCommand).toHaveBeenCalledWith(
        expect.any(String),
        '/research-lit "retrieval agents"',
        session.projectId,
      ),
    );
    expect(apiMocks.chatRunCommand.mock.calls[0][0]).not.toBe(session.id);
    expect(useStore.getState().pendingChatRunInput).toBeNull();
    expect(await screen.findByText("Agent search started")).toBeTruthy();
  });

  it("continues a stopped assistant turn from the preserved backend session", async () => {
    const session = makeSession("default");
    session.id = "session-stopped";
    session.title = "Stopped task";
    session.turns = [
      { id: "turn-user", role: "user", blocks: [{ kind: "text", text: "Draft the implementation plan" }] },
      {
        id: "turn-assistant",
        role: "assistant",
        stopped: true,
        blocks: [{ kind: "text", text: "Partial answer: first finish the context reset path" }],
      },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatSend.mockResolvedValue("Continued answer");

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Stopped task" }));
    await userEvent.click(await screen.findByRole("button", { name: "Continue" }));

    // A cancelled turn's full session is already durable in the backend.
    // Continue must not replace it with the UI's shortened transcript.
    expect(apiMocks.chatSetContext).not.toHaveBeenCalled();
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalled());
    const request = apiMocks.chatSend.mock.calls[0][1] as { text: string };
    // The continue prompt no longer embeds (or truncates) the partial — it
    // points at the rebuilt conversation instead.
    expect(request.text).not.toContain("Partial stopped response:");
    expect(request.text).toContain("already in the conversation above");
    expect(request.text).toContain("Do not repeat the completed portion");
  });

  it("runs one verification turn after a plugin approval, shown as the app's marker", async () => {
    const session = makeSession("default");
    session.id = "session-plugin";
    session.title = "Plugin task";
    session.turns = [
      { id: "turn-user", role: "user", blocks: [{ kind: "text", text: "Earlier question" }] },
      { id: "turn-assistant", role: "assistant", blocks: [{ kind: "text", text: "Earlier answer" }] },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);
    let toolHandler: ((event: unknown) => void) | undefined;
    let resultHandler: ((event: unknown) => void) | undefined;
    (apiMocks.onChatTool as ReturnType<typeof vi.fn>).mockImplementation((handler: (event: unknown) => void) => {
      toolHandler = handler;
      return Promise.resolve(() => undefined);
    });
    (apiMocks.onChatToolResult as ReturnType<typeof vi.fn>).mockImplementation((handler: (event: unknown) => void) => {
      resultHandler = handler;
      return Promise.resolve(() => undefined);
    });
    const card = {
      kind: "enable", name: "@local/notes", version: "0.1.0", description: "", digest: "sha256:a", source: "x",
      capabilities: { skills: [], uiPanels: [], mcpServers: [] }, approveOn: "desktop",
    };
    (apiMocks.chatSend as ReturnType<typeof vi.fn>)
      .mockImplementationOnce(async (sessionId: string) => {
        toolHandler?.({ sessionId, id: "pm-1", name: "PluginManager", input: "{}", ready: true, pluginApproval: card });
        resultHandler?.({
          sessionId, id: "pm-1", name: "PluginManager", isError: false,
          output: JSON.stringify({ action: "request_enable", application: "next-turn" }),
        });
        return "Approved; it applies from the next turn.";
      })
      .mockResolvedValue("Verified the plugin.");

    render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: "Plugin task" }));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Make a notes panel plugin");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(2));
    const followUp = apiMocks.chatSend.mock.calls[1][1] as { text: string };
    expect(followUp.text).toContain("approved the plugin change");
    expect(followUp.text).toContain("PluginManager list");
    // The app's turn is a marker, not a user message the user could edit.
    const marker = (await screen.findByText("Plugin enabled · continuing verification")).closest("article");
    expect(marker?.getAttribute("data-origin")).toBe("plugin-continuation");
    // The app's turn is not read as the user's question.
    expect(apiMocks.projectIntentObserve).not.toHaveBeenCalledWith(
      "default",
      session.id,
      [expect.objectContaining({ text: "Plugin enabled · continuing verification" })],
    );
    await screen.findByText("Verified the plugin.");
    // One follow-up per approval: the verification turn starts no other.
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(apiMocks.chatSend).toHaveBeenCalledTimes(2);
  });

  it("opens a new chat with a draft handed over from another view, without sending it", async () => {
    const session = makeSession("default");
    session.id = "session-existing";
    session.title = "Existing chat";
    session.turns = [
      { id: "turn-user", role: "user", blocks: [{ kind: "text", text: "Earlier question" }] },
      { id: "turn-assistant", role: "assistant", blocks: [{ kind: "text", text: "Earlier answer" }] },
    ];
    session.draft = "my unsent words";
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);

    render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: "Existing chat" }));
    act(() => useStore.setState({ pendingNewChatDraft: "Use the somniq-plugin-development skill to build me a plugin" }));

    await waitFor(() => expect((screen.getByRole("textbox", { name: "Message SomniQ" }) as HTMLTextAreaElement).value)
      .toBe("Use the somniq-plugin-development skill to build me a plugin"));
    expect(useStore.getState().pendingNewChatDraft).toBeNull();
    expect(apiMocks.chatSend).not.toHaveBeenCalled();
    // The existing chat keeps its own draft: the hand-off opened a new one.
    expect(screen.queryByText("Earlier question")).toBeNull();
  });

  it("does not follow up a turn whose plugin card was declined", async () => {
    const session = makeSession("default");
    session.id = "session-plugin-declined";
    session.title = "Declined plugin";
    session.turns = [
      { id: "turn-user", role: "user", blocks: [{ kind: "text", text: "Earlier question" }] },
      { id: "turn-assistant", role: "assistant", blocks: [{ kind: "text", text: "Earlier answer" }] },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);
    let toolHandler: ((event: unknown) => void) | undefined;
    let resultHandler: ((event: unknown) => void) | undefined;
    (apiMocks.onChatTool as ReturnType<typeof vi.fn>).mockImplementation((handler: (event: unknown) => void) => {
      toolHandler = handler;
      return Promise.resolve(() => undefined);
    });
    (apiMocks.onChatToolResult as ReturnType<typeof vi.fn>).mockImplementation((handler: (event: unknown) => void) => {
      resultHandler = handler;
      return Promise.resolve(() => undefined);
    });
    const card = {
      kind: "enable", name: "@local/notes", version: "0.1.0", description: "", digest: "sha256:a", source: "x",
      capabilities: { skills: [], uiPanels: [], mcpServers: [] }, approveOn: "desktop",
    };
    (apiMocks.chatSend as ReturnType<typeof vi.fn>).mockImplementationOnce(async (sessionId: string) => {
      toolHandler?.({ sessionId, id: "pm-1", name: "PluginManager", input: "{}", ready: true, pluginApproval: card });
      resultHandler?.({
        sessionId, id: "pm-1", name: "PluginManager", isError: false,
        output: JSON.stringify({ action: "request_enable", application: "rejected" }),
      });
      return "You declined.";
    });

    render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: "Declined plugin" }));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Make a notes panel plugin");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));

    await screen.findByText("You declined.");
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(apiMocks.chatSend).toHaveBeenCalledTimes(1);
    expect(document.querySelector("[data-origin]")).toBeNull();
  });

  it("resumes a failed turn from the preserved backend session instead of discarding its work", async () => {
    const session = makeSession("default");
    session.id = "session-retry";
    session.title = "Retry task";
    session.turns = [
      { id: "turn-user", role: "user", blocks: [{ kind: "text", text: "Inspect the implementation" }] },
      {
        id: "turn-assistant",
        role: "assistant",
        error: "provider failed",
        blocks: [{ kind: "text", text: "Partial diagnostic" }],
      },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatSend.mockResolvedValue("Resumed answer");

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Retry task" }));
    await userEvent.click(await screen.findByRole("button", { name: "Retry" }));

    // Retry on a failed turn must NOT rewind or replace history: the backend
    // already preserved the turn's work (session_preserved), so recovery resumes
    // on top of it. The failed turn's partial output stays visible.
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalled());
    expect(apiMocks.chatRewindToUserMessage).not.toHaveBeenCalled();
    expect(apiMocks.chatSetContext).not.toHaveBeenCalled();
    expect(screen.getByText("Partial diagnostic")).toBeTruthy();
    const request = apiMocks.chatSend.mock.calls[0][1] as { text: string };
    expect(request.text).toContain("already in the conversation above");
    expect(request.text).toContain("Do not repeat the completed portion");
  });

  it("renders an attached message and clears its draft before file preparation finishes", async () => {
    const session = makeSession("default");
    session.id = "session-slow-attachment";
    session.title = "Slow attachment";
    session.turns = [{
      id: "prior-turn",
      role: "assistant",
      blocks: [{ kind: "text", text: "Prior response" }],
    }];
    session.draft = "Summarize the attached notes";
    session.draftAttachments = [{
      id: "attachment-notes",
      kind: "file",
      name: "notes.md",
      path: "F:\\Agent\\Aris\\notes.md",
    }];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);

    let resolveFileRead: ((value: string) => void) | undefined;
    apiMocks.fileRead.mockImplementationOnce(() => new Promise<string>((resolve) => {
      resolveFileRead = resolve;
    }));
    apiMocks.chatRewindToUserMessage.mockResolvedValue(null);
    apiMocks.chatSend.mockResolvedValue("Attachment summary");

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Slow attachment" }));
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() => expect(screen.getByText("Summarize the attached notes")).toBeTruthy());
    expect((screen.getByRole("textbox", { name: "Message SomniQ" }) as HTMLTextAreaElement).value).toBe("");
    expect(apiMocks.chatSend).not.toHaveBeenCalled();

    // The send is still preparing its attachments when the user moves to
    // another project. Its request must retain the originating session.
    const otherProject = { ...defaultProject, id: "project-bbbbbbbbbbbbbbbb", name: "Other", path: "F:/Other" };
    act(() => useStore.setState({ projects: [defaultProject, otherProject], currentProject: otherProject }));
    resolveFileRead?.("# Notes");
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledWith(
      session.id,
      expect.objectContaining({ text: expect.stringContaining("# Notes"), projectId: session.projectId }),
    ));
  });

  it("sends a second new chat in the same project while the first new chat is still running", async () => {
    let finishFirst: ((reply: string) => void) | undefined;
    let finishSecond: ((reply: string) => void) | undefined;
    apiMocks.chatSend
      .mockImplementationOnce(() => new Promise<string>((resolve) => { finishFirst = resolve; }))
      .mockImplementationOnce(() => new Promise<string>((resolve) => { finishSecond = resolve; }));

    render(<Chat />);
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.ready).toBe("true"));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "First new chat question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(1));
    const firstId = apiMocks.chatSend.mock.calls[0][0];
    expect(firstId).not.toBe("chat-home");
    expect(screen.getByTestId("chat-composer").dataset.busy).toBe("true");

    await userEvent.click(screen.getByRole("button", { name: "Start new chat" }));
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.busy).toBe("false"));
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.ready).toBe("true"));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Second new chat question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(2));

    const secondId = apiMocks.chatSend.mock.calls[1][0];
    expect(secondId).not.toBe("chat-home");
    expect(secondId).not.toBe(firstId);
    expect(apiMocks.chatSend).toHaveBeenNthCalledWith(1, firstId, expect.objectContaining({
      text: "First new chat question", projectId: defaultProject.id,
    }));
    expect(apiMocks.chatSend).toHaveBeenNthCalledWith(2, secondId, expect.objectContaining({
      text: "Second new chat question", projectId: defaultProject.id,
    }));
    expect(apiMocks.chatCancel).not.toHaveBeenCalled();

    await act(async () => finishFirst?.("First new chat answer"));
    expect(screen.queryByText("First new chat answer")).toBeNull();
    expect(screen.getByTestId("chat-composer").dataset.busy).toBe("true");
    await act(async () => finishSecond?.("Second new chat answer"));
    expect(await screen.findByText("Second new chat answer")).toBeTruthy();
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.busy).toBe("false"));
  });

  it("keeps two existing chats in the same project sending and completing independently", async () => {
    const first = {
      ...makeSession(defaultProject.id),
      id: "chat-same-project-first",
      title: "First research chat",
      titleSource: "user" as const,
      model: "MiniMax-M3",
    };
    const second = {
      ...makeSession(defaultProject.id),
      id: "chat-same-project-second",
      title: "Second research chat",
      titleSource: "user" as const,
      model: "gpt-6.1-sol",
    };
    first.turns = [{ id: "first-history", role: "assistant", blocks: [{ kind: "text", text: "First chat history" }] }];
    second.turns = [{ id: "second-history", role: "assistant", blocks: [{ kind: "text", text: "Second chat history" }] }];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([first, second]));
    localStorage.setItem(CURRENT_KEY, first.id);

    let finishFirst: ((reply: string) => void) | undefined;
    let finishSecond: ((reply: string) => void) | undefined;
    apiMocks.chatSend
      .mockImplementationOnce(() => new Promise<string>((resolve) => { finishFirst = resolve; }))
      .mockImplementationOnce(() => new Promise<string>((resolve) => { finishSecond = resolve; }));

    render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: first.title }));
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.ready).toBe("true"));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "First chat question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledWith(
      first.id,
      expect.objectContaining({ text: "First chat question", projectId: defaultProject.id, model: first.model }),
    ));
    expect(screen.getByTestId("chat-composer").dataset.busy).toBe("true");

    await userEvent.click(screen.getByRole("button", { name: second.title }));
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.busy).toBe("false"));
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.ready).toBe("true"));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Second chat question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledWith(
      second.id,
      expect.objectContaining({ text: "Second chat question", projectId: defaultProject.id, model: second.model }),
    ));
    expect(apiMocks.chatSend).toHaveBeenCalledTimes(2);
    expect(apiMocks.chatCancel).not.toHaveBeenCalled();

    await act(async () => finishFirst?.("First chat answer"));
    await waitFor(() => expect(apiMocks.chatUiSessionSave).toHaveBeenCalledWith(
      expect.objectContaining({
        id: first.id,
        projectId: defaultProject.id,
        turns: expect.arrayContaining([expect.objectContaining({
          role: "assistant",
          blocks: expect.arrayContaining([{ kind: "text", text: "First chat answer" }]),
        })]),
      }),
    ));
    expect(screen.queryByText("First chat answer")).toBeNull();
    expect(screen.getByTestId("chat-composer").dataset.busy).toBe("true");

    // A first-chat completion must not release the second chat's send lock.
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Wait for second answer");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    expect(apiMocks.chatSend).toHaveBeenCalledTimes(2);

    await act(async () => finishSecond?.("Second chat answer"));
    expect(await screen.findByText("Second chat answer")).toBeTruthy();
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.busy).toBe("false"));
    await userEvent.click(screen.getByRole("button", { name: first.title }));
    expect(await screen.findByText("First chat answer")).toBeTruthy();
    expect(screen.queryByText("Second chat answer")).toBeNull();
    expect(screen.getByTestId("chat-composer").dataset.busy).toBe("false");
    expect(useStore.getState().currentProject?.id).toBe(defaultProject.id);
  });

  it("queues messages sent while answering and sends them in order afterwards", async () => {
    const finishers: Array<(reply: string) => void> = [];
    for (let index = 0; index < 3; index += 1) {
      apiMocks.chatSend.mockImplementationOnce(() => new Promise<string>((resolve) => { finishers.push(resolve); }));
    }
    render(<Chat />);
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.ready).toBe("true"));
    const box = () => screen.getByRole("textbox", { name: "Message SomniQ" });
    await userEvent.type(box(), "First question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(1));
    const sessionId = apiMocks.chatSend.mock.calls[0][0];

    await userEvent.type(box(), "Second question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await userEvent.type(box(), "Third question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    expect(screen.getAllByTestId("queued-message").map((item) => item.firstChild?.textContent))
      .toEqual(["Second question", "Third question"]);
    expect((box() as HTMLTextAreaElement).value).toBe("");
    expect(apiMocks.chatSend).toHaveBeenCalledTimes(1);

    await act(async () => finishers[0]?.("First answer"));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(2));
    expect(apiMocks.chatSend).toHaveBeenLastCalledWith(sessionId, expect.objectContaining({ text: "Second question" }));
    expect(screen.getAllByTestId("queued-message")).toHaveLength(1);

    await act(async () => finishers[1]?.("Second answer"));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(3));
    expect(apiMocks.chatSend).toHaveBeenLastCalledWith(sessionId, expect.objectContaining({ text: "Third question" }));
    expect(screen.queryByTestId("queued-message")).toBeNull();
    await act(async () => finishers[2]?.("Third answer"));
    expect(await screen.findByText("Third answer")).toBeTruthy();
  });

  it("drops a removed queued message", async () => {
    let finish: ((reply: string) => void) | undefined;
    apiMocks.chatSend.mockImplementationOnce(() => new Promise<string>((resolve) => { finish = resolve; }));
    render(<Chat />);
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.ready).toBe("true"));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "First question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(1));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Never mind");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove queued: Never mind" }));
    await act(async () => finish?.("First answer"));
    expect(await screen.findByText("First answer")).toBeTruthy();
    await act(async () => new Promise((resolve) => setTimeout(resolve, 150)));
    expect(apiMocks.chatSend).toHaveBeenCalledTimes(1);
  });

  it("pauses the queue after a failed turn until the user resumes it", async () => {
    let fail: ((error: Error) => void) | undefined;
    apiMocks.chatSend
      .mockImplementationOnce(() => new Promise<string>((_resolve, reject) => { fail = reject; }))
      .mockResolvedValueOnce("Queued answer");
    render(<Chat />);
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.ready).toBe("true"));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "First question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(1));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Follow-up");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));

    await act(async () => fail?.(new Error("upstream exploded")));
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.busy).toBe("false"));
    await act(async () => new Promise((resolve) => setTimeout(resolve, 150)));
    expect(apiMocks.chatSend).toHaveBeenCalledTimes(1);
    expect(screen.getAllByTestId("queued-message")).toHaveLength(1);

    await userEvent.click(screen.getByRole("button", { name: "Resume queue" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(2));
    expect(apiMocks.chatSend).toHaveBeenLastCalledWith(expect.any(String), expect.objectContaining({ text: "Follow-up" }));
    expect(await screen.findByText("Queued answer")).toBeTruthy();
  });

  it("keeps a chat on its first model after another chat switches the default", async () => {
    const savedModel = mockModelPreference();
    apiMocks.chatSuggestTitle
      .mockResolvedValueOnce("Old model chat")
      .mockResolvedValueOnce("New model chat");
    render(<Chat />);
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.ready).toBe("true"));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Old chat question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(1));
    const oldId = apiMocks.chatSend.mock.calls[0][0];
    expect(apiMocks.chatSend.mock.calls[0][1]).toEqual(expect.objectContaining({ model: CONFIGURED_EXECUTOR_MODEL }));
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.busy).toBe("false"));

    // A different chat picks GPT, which also becomes the app-wide default.
    await userEvent.click(screen.getByRole("button", { name: "Start new chat" }));
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.ready).toBe("true"));
    await userEvent.click(await screen.findByRole("button", { name: "Model option: gpt-6.1-sol" }));
    await waitFor(() => expect(savedModel()).toBe("gpt-6.1-sol"));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "New chat question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(2));
    expect(apiMocks.chatSend.mock.calls[1][1]).toEqual(expect.objectContaining({ model: "gpt-6.1-sol" }));
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.busy).toBe("false"));

    await userEvent.click(await screen.findByRole("button", { name: "Old model chat" }));
    await waitFor(() => expect(screen.getByText(`Model: ${CONFIGURED_EXECUTOR_MODEL}`)).toBeTruthy());
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Old chat follow-up");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(3));
    expect(apiMocks.chatSend).toHaveBeenLastCalledWith(oldId, expect.objectContaining({
      text: "Old chat follow-up", model: CONFIGURED_EXECUTOR_MODEL,
    }));
  });

  it("pins a legacy chat without a saved model to the model it last ran on", async () => {
    mockModelPreference("gpt-6.1-sol");
    const legacy = {
      ...makeSession(defaultProject.id),
      id: "chat-legacy-model",
      title: "Legacy chat",
      titleSource: "user" as const,
      model: null,
    };
    legacy.turns = [{ id: "legacy-history", role: "assistant", blocks: [{ kind: "text", text: "Legacy history" }] }];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([legacy]));
    localStorage.setItem(CURRENT_KEY, legacy.id);
    apiMocks.chatSessionLastModel.mockResolvedValue(CONFIGURED_EXECUTOR_MODEL);

    render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: legacy.title }));
    await waitFor(() => expect(apiMocks.chatSessionLastModel).toHaveBeenCalledWith(legacy.id));
    await waitFor(() => expect(screen.getByText(`Model: ${CONFIGURED_EXECUTOR_MODEL}`)).toBeTruthy());
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Legacy follow-up");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledWith(legacy.id, expect.objectContaining({
      text: "Legacy follow-up", model: CONFIGURED_EXECUTOR_MODEL,
    })));
  });

  it("sends new home chats concurrently across project switches and preserves their owning projects", async () => {
    const firstProject = { ...defaultProject, id: "project-aaaaaaaaaaaaaaaa", name: "First", path: "F:/First" };
    const secondProject = { ...defaultProject, id: "project-bbbbbbbbbbbbbbbb", name: "Second", path: "F:/Second" };
    useStore.setState({ projects: [firstProject, secondProject], currentProject: firstProject });
    mockModelPreference();
    apiMocks.chatSuggestTitle
      .mockResolvedValueOnce("First new project chat")
      .mockResolvedValueOnce("Second new project chat");
    let finishFirst: ((reply: string) => void) | undefined;
    let finishSecond: ((reply: string) => void) | undefined;
    apiMocks.chatSend
      .mockImplementationOnce(() => new Promise<string>((resolve) => { finishFirst = resolve; }))
      .mockImplementationOnce(() => new Promise<string>((resolve) => { finishSecond = resolve; }));

    render(<Chat />);
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.ready).toBe("true"));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "First project home question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(1));
    const firstId = apiMocks.chatSend.mock.calls[0][0];

    // Exercise the real store action used by the app's project switcher.
    // Switching to an empty project reuses chat-home, unlike the sidebar's
    // project-specific New action, which directly creates a real session.
    await act(async () => useStore.getState().switchProject(secondProject.id));
    expect(apiMocks.projectSetCurrent).toHaveBeenCalledWith(secondProject.id);
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.busy).toBe("false"));
    await userEvent.click(await screen.findByRole("button", { name: "Model option: gpt-6.1-sol" }));
    await waitFor(() => expect(screen.getByText("Model: gpt-6.1-sol")).toBeTruthy());
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Second project home question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledTimes(2));
    const secondId = apiMocks.chatSend.mock.calls[1][0];
    expect(firstId).not.toBe("chat-home");
    expect(secondId).not.toBe("chat-home");
    expect(secondId).not.toBe(firstId);
    expect(apiMocks.chatSend).toHaveBeenNthCalledWith(1, firstId, expect.objectContaining({
      text: "First project home question", projectId: firstProject.id, model: CONFIGURED_EXECUTOR_MODEL,
    }));
    expect(apiMocks.chatSend).toHaveBeenNthCalledWith(2, secondId, expect.objectContaining({
      text: "Second project home question", projectId: secondProject.id, model: "gpt-6.1-sol",
    }));
    expect(apiMocks.chatCancel).not.toHaveBeenCalled();

    await act(async () => finishFirst?.("First project home answer"));
    await waitFor(() => expect(apiMocks.chatUiSessionSave).toHaveBeenCalledWith(
      expect.objectContaining({
        id: firstId,
        projectId: firstProject.id,
        turns: expect.arrayContaining([expect.objectContaining({
          role: "assistant",
          blocks: expect.arrayContaining([{ kind: "text", text: "First project home answer" }]),
        })]),
      }),
    ));
    expect(screen.queryByText("First project home answer")).toBeNull();
    expect(screen.getByTestId("chat-composer").dataset.busy).toBe("true");

    await act(async () => finishSecond?.("Second project home answer"));
    expect(await screen.findByText("Second project home answer")).toBeTruthy();
    await waitFor(() => expect(apiMocks.chatUiSessionSave).toHaveBeenCalledWith(
      expect.objectContaining({
        id: secondId,
        projectId: secondProject.id,
        turns: expect.arrayContaining([expect.objectContaining({
          role: "assistant",
          blocks: expect.arrayContaining([{ kind: "text", text: "Second project home answer" }]),
        })]),
      }),
    ));
    await userEvent.click(await screen.findByRole("button", { name: "First new project chat" }));
    expect(apiMocks.projectSetCurrent).toHaveBeenLastCalledWith(firstProject.id);
    expect(useStore.getState().currentProject?.id).toBe(firstProject.id);
    expect(await screen.findByText("First project home answer")).toBeTruthy();
    expect(screen.queryByText("Second project home answer")).toBeNull();
    expect(screen.getByTestId("chat-composer").dataset.busy).toBe("false");
    expect(apiMocks.chatCancel).not.toHaveBeenCalled();
  });

  it("keeps concurrent chats and completed replies in their independent projects", async () => {
    const firstProject = { ...defaultProject, id: "project-aaaaaaaaaaaaaaaa", name: "First", path: "F:/First" };
    const secondProject = { ...defaultProject, id: "project-bbbbbbbbbbbbbbbb", name: "Second", path: "F:/Second" };
    const first = { ...makeSession(firstProject.id), id: "chat-first-project", title: "First project chat" };
    const second = { ...makeSession(secondProject.id), id: "chat-second-project", title: "Second project chat" };
    first.turns = [{ id: "first-history", role: "assistant", blocks: [{ kind: "text", text: "First history" }] }];
    second.turns = [{ id: "second-history", role: "assistant", blocks: [{ kind: "text", text: "Second history" }] }];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([first, second]));
    localStorage.setItem(CURRENT_KEY, first.id);
    useStore.setState({ projects: [firstProject, secondProject], currentProject: firstProject });

    let finishFirst: ((reply: string) => void) | undefined;
    let finishSecond: ((reply: string) => void) | undefined;
    apiMocks.chatSend
      .mockImplementationOnce(() => new Promise<string>((resolve) => { finishFirst = resolve; }))
      .mockImplementationOnce(() => new Promise<string>((resolve) => { finishSecond = resolve; }));

    render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: first.title }));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "First project question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledWith(
      first.id, expect.objectContaining({ projectId: firstProject.id }),
    ));

    act(() => useStore.setState({ currentProject: secondProject }));
    await userEvent.click(await screen.findByRole("button", { name: second.title }));
    await waitFor(() => expect(screen.getByTestId("chat-composer").dataset.busy).toBe("false"));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "Second project question");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledWith(
      second.id, expect.objectContaining({ projectId: secondProject.id }),
    ));
    expect(apiMocks.chatCancel).not.toHaveBeenCalled();

    act(() => finishFirst?.("First project answer"));
    await waitFor(() => expect(apiMocks.chatUiSessionSave).toHaveBeenCalledWith(
      expect.objectContaining({
        id: first.id,
        projectId: firstProject.id,
        turns: expect.arrayContaining([expect.objectContaining({
          role: "assistant",
          blocks: expect.arrayContaining([{ kind: "text", text: "First project answer" }]),
        })]),
      }),
    ));
    expect(screen.queryByText("First project answer")).toBeNull();
    expect(screen.getByTestId("chat-composer").dataset.busy).toBe("true");

    act(() => finishSecond?.("Second project answer"));
    expect(await screen.findByText("Second project answer")).toBeTruthy();
    await waitFor(() => expect(apiMocks.chatUiSessionSave).toHaveBeenCalledWith(
      expect.objectContaining({
        id: second.id,
        projectId: secondProject.id,
        turns: expect.arrayContaining([expect.objectContaining({
          role: "assistant",
          blocks: expect.arrayContaining([{ kind: "text", text: "Second project answer" }]),
        })]),
      }),
    ));
    act(() => useStore.setState({ currentProject: firstProject }));
    await userEvent.click(screen.getByRole("button", { name: first.title }));
    expect(await screen.findByText("First project answer")).toBeTruthy();
    expect(screen.queryByText("Second project answer")).toBeNull();
  });

  it("resumes an unpreserved failed turn by appending its work, never replacing history", async () => {
    let errorHandler:
      | ((event: { sessionId: string; message: string; sessionPreserved?: boolean }) => void)
      | undefined;
    apiMocks.onChatError.mockImplementation((handler) => {
      errorHandler = handler;
      return Promise.resolve(() => undefined);
    });
    const session = makeSession("default");
    session.id = "session-reset-failure";
    session.title = "Reset failure";
    session.turns = [
      { id: "turn-user", role: "user", blocks: [{ kind: "text", text: "Retry this request" }] },
      {
        id: "turn-assistant",
        role: "assistant",
        error: "provider failed",
        blocks: [{ kind: "text", text: "Partial answer" }],
      },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatSetContext.mockResolvedValue(77);
    apiMocks.chatSend.mockResolvedValue("Resumed answer");

    render(<Chat />);
    await waitFor(() => expect(apiMocks.onChatError).toHaveBeenCalled());
    // The backend could not persist this failed turn, so recovery must rebuild
    // its work by APPENDING the preserved pair — never replacing history and
    // never losing what the turn already produced.
    errorHandler?.({ sessionId: session.id, message: "provider failed", sessionPreserved: false });

    await userEvent.click(await screen.findByRole("button", { name: "Reset failure" }));
    await userEvent.click(await screen.findByRole("button", { name: "Retry" }));

    await waitFor(() => expect(apiMocks.chatSetContext).toHaveBeenCalledWith(
      session.id,
      [
        { role: "user", text: "Retry this request", images: [] },
        { role: "assistant", text: "Partial answer" },
      ],
      "recover",
      session.projectId,
    ));
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalled());
    expect(screen.getByText("Partial answer")).toBeTruthy();
  });

  it("appends only an unpreserved failed turn instead of replacing backend history", async () => {
    let errorHandler:
      | ((event: { sessionId: string; message: string; sessionPreserved?: boolean }) => void)
      | undefined;
    apiMocks.onChatError.mockImplementation((handler) => {
      errorHandler = handler;
      return Promise.resolve(() => undefined);
    });
    const session = makeSession("default");
    session.id = "session-unsaved";
    session.title = "Unsaved failure";
    session.turns = [
      { id: "turn-user", role: "user", blocks: [{ kind: "text", text: "Keep this user request" }] },
      {
        id: "turn-assistant",
        role: "assistant",
        error: "invalid API key",
        blocks: [{ kind: "text", text: "Partial answer" }],
      },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatSetContext.mockResolvedValue(99);
    apiMocks.chatSend.mockResolvedValue("Follow-up answer");

    render(<Chat />);
    await waitFor(() => expect(apiMocks.onChatError).toHaveBeenCalled());
    errorHandler?.({
      sessionId: session.id,
      message: "invalid API key",
      sessionPreserved: false,
    });

    await userEvent.click(await screen.findByRole("button", { name: "Unsaved failure" }));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "What next?");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() => expect(apiMocks.chatSetContext).toHaveBeenCalledWith(
      session.id,
      [
        { role: "user", text: "Keep this user request", images: [] },
        { role: "assistant", text: "Partial answer" },
      ],
      "recover",
      session.projectId,
    ));
  });

  it("keeps a stopped turn's backend transcript for a normal follow-up", async () => {
    const session = makeSession("default");
    session.id = "session-stopped-follow-up";
    session.title = "Stopped follow-up";
    session.turns = [
      { id: "turn-user", role: "user", blocks: [{ kind: "text", text: "Inspect the repo" }] },
      {
        id: "turn-assistant",
        role: "assistant",
        stopped: true,
        blocks: [{ kind: "text", text: "I found the chat context reset path." }],
      },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatSend.mockResolvedValue("Follow-up answer");

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Stopped follow-up" }));
    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "What should I change?");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));

    expect(apiMocks.chatSetContext).not.toHaveBeenCalled();
    await waitFor(() => expect(apiMocks.chatSend).toHaveBeenCalledWith(
      session.id,
      expect.objectContaining({ text: "What should I change?", model: "MiniMax-M3" }),
    ));
  });

  it("does not leave the composer busy because an older assistant turn has a stale streaming flag", async () => {
    const session = makeSession("default");
    session.id = "session-stale-streaming";
    session.title = "Stale streaming state";
    session.turns = [
      { id: "turn-user-old", role: "user", blocks: [{ kind: "text", text: "Old request" }] },
      {
        id: "turn-assistant-old",
        role: "assistant",
        streaming: true,
        blocks: [{ kind: "text", text: "Old partial answer" }],
      },
      { id: "turn-user-current", role: "user", blocks: [{ kind: "text", text: "Current request" }] },
      {
        id: "turn-assistant-current",
        role: "assistant",
        streaming: false,
        stopped: true,
        blocks: [{ kind: "text", text: "Current stopped answer" }],
      },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Stale streaming state" }));
    await waitFor(() => expect(screen.getByTestId("chat-composer").getAttribute("data-busy")).toBe("false"));
  });

  it("does not treat a persisted local streaming flag as an active remote turn", async () => {
    const session = makeSession("default");
    session.id = "session-last-stale-streaming";
    session.title = "Last stale streaming state";
    session.turns = [
      { id: "turn-user", role: "user", blocks: [{ kind: "text", text: "Interrupted request" }] },
      {
        id: "turn-assistant-local",
        role: "assistant",
        streaming: true,
        blocks: [{ kind: "text", text: "Persisted partial answer" }],
      },
    ];
    localStorage.setItem(SESSIONS_KEY, JSON.stringify([session]));
    localStorage.setItem(CURRENT_KEY, session.id);

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Last stale streaming state" }));
    await waitFor(() => expect(screen.getByTestId("chat-composer").getAttribute("data-busy")).toBe("false"));
  });

  it("uses the configured LLM to create a concise title after the first reply", async () => {
    apiMocks.chatSend.mockResolvedValue("我会帮你组织成摘要、方法和实验三个部分。");
    apiMocks.chatSuggestTitle.mockResolvedValue("贝叶斯写作计划");

    render(<Chat />);

    await userEvent.type(screen.getByRole("textbox", { name: "Message SomniQ" }), "帮我写贝叶斯估计论文");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(apiMocks.chatSuggestTitle).toHaveBeenCalledWith({
        user: "帮我写贝叶斯估计论文",
        assistant: expect.stringContaining("摘要"),
        attachments: [],
        followUps: [],
      }),
    );
    expect((await screen.findAllByText("贝叶斯写作计划")).length).toBeGreaterThanOrEqual(1);
  });

  it("retries title generation on a later turn after the first attempt fails", async () => {
    apiMocks.chatSend.mockResolvedValue("好的。");
    apiMocks.chatSuggestTitle.mockRejectedValueOnce(new Error("provider offline"));

    render(<Chat />);

    const composer = screen.getByRole("textbox", { name: "Message SomniQ" });
    await userEvent.type(composer, "看看这个视觉比例是不是很奇怪");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(apiMocks.chatSuggestTitle).toHaveBeenCalledTimes(1));

    apiMocks.chatSuggestTitle.mockResolvedValue("视觉比例排查");
    await userEvent.type(composer, "顺便看看边栏");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() => expect(apiMocks.chatSuggestTitle).toHaveBeenCalledTimes(2));
    expect(apiMocks.chatSuggestTitle).toHaveBeenLastCalledWith(expect.objectContaining({
      user: "看看这个视觉比例是不是很奇怪",
      followUps: ["顺便看看边栏"],
    }));
    expect((await screen.findAllByText("视觉比例排查")).length).toBeGreaterThanOrEqual(1);
  });

  it("checks paired-computer availability when the computer switcher is clicked", async () => {
    apiMocks.computePeersList.mockResolvedValue([]);
    render(<Chat />);

    expect(apiMocks.computePeersList).not.toHaveBeenCalled();
    await userEvent.click(await screen.findByRole("button", {
      name: "Switch local or remote computer",
    }));

    await waitFor(() => expect(apiMocks.computePeersList).toHaveBeenCalledTimes(1));
  });

  it("opens a remote history session and switches its remote model", async () => {
    apiMocks.computePeersList.mockResolvedValue([{
      endpointId: "endpoint-a",
      nodeId: "node-a",
      displayName: "Lab computer",
      gatewayUrl: "https://gateway.example",
      connected: true,
      transport: "p2p",
      pairedAtUnixMs: 1,
      lastSeenAtUnixMs: 2,
      direction: "invited",
      agentChatAuthorized: true,
    }]);
    apiMocks.remoteAgentWorkspace.mockResolvedValue({
      nodeId: "node-a",
      nodeName: "Lab computer",
      projects: [{
        projectId: "project-a",
        title: "Remote Project",
        phase: "research",
        isActive: true,
      }],
    });
    apiMocks.remoteAgentSessions.mockResolvedValue({
      nodeId: "node-a",
      nodeName: "Lab computer",
      projectId: "project-a",
      projectName: "Remote Project",
      sessions: [{
        nodeId: "node-a",
        nodeName: "Lab computer",
        projectId: "project-a",
        projectName: "Remote Project",
        sessionId: "remote-session-a",
        title: "Earlier research",
        model: "Remote-M3",
        updatedAtUnixMs: 42,
      }],
      hasMore: false,
    });
    apiMocks.remoteAgentSessionOpen.mockResolvedValue({
      nodeId: "node-a",
      nodeName: "Lab computer",
      projectId: "project-a",
      projectName: "Remote Project",
      sessionId: "remote-session-a",
      title: "Earlier research",
      updatedAtUnixMs: 42,
      messages: [
        { role: "user", blocks: [{ kind: "text", text: "Remote earlier question" }] },
        { role: "assistant", blocks: [{ kind: "text", text: "Remote earlier answer" }] },
      ],
      hasMore: false,
      model: "Remote-M3",
      modelOptions: [
        { value: "Remote-M3", label: "Remote-M3", description: null },
        { value: "Remote-GPT", label: "Remote-GPT", description: null },
      ],
    });
    apiMocks.remoteAgentModelOptions.mockResolvedValue({
      nodeId: "node-a",
      projectId: "project-a",
      sessionId: "remote-session-a",
      model: "Remote-M3",
      options: [
        { value: "Remote-M3", label: "Remote-M3", description: null },
        { value: "Remote-GPT", label: "Remote-GPT", description: null },
      ],
    });
    apiMocks.remoteAgentModelSet.mockImplementation(async () => {
      const selection = {
        nodeId: "node-a",
        projectId: "project-a",
        sessionId: "remote-session-a",
        model: "Remote-GPT",
        options: [
          { value: "Remote-M3", label: "Remote-M3", description: null },
          { value: "Remote-GPT", label: "Remote-GPT", description: null },
        ],
      };
      apiMocks.remoteAgentModelOptions.mockResolvedValue(selection);
      return selection;
    });

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Switch local or remote computer" }));
    await waitFor(() => expect(apiMocks.remoteAgentWorkspace).toHaveBeenCalledWith("node-a"));
    await userEvent.click(await screen.findByRole("button", { name: "Remote computer: Lab computer" }));
    await userEvent.click(await screen.findByRole("button", { name: "Remote project: Remote Project" }));
    await waitFor(() => expect(apiMocks.remoteAgentSessions).toHaveBeenCalledWith(
      "node-a",
      "project-a",
      "Remote Project",
    ));
    await userEvent.click(await screen.findByRole("button", { name: /Earlier research/ }));

    expect(await screen.findByText("Remote earlier question")).toBeTruthy();
    expect(await screen.findByText("Remote earlier answer")).toBeTruthy();
    await waitFor(() => expect(apiMocks.remoteAgentModelOptions).toHaveBeenCalledWith(
      "node-a",
      "project-a",
      "remote-session-a",
    ));

    await userEvent.click(await screen.findByRole("button", { name: "Model option: Remote-GPT" }));
    await waitFor(() => expect(apiMocks.remoteAgentModelSet).toHaveBeenCalledWith(
      "node-a",
      "project-a",
      "remote-session-a",
      "Remote-GPT",
    ));
    expect(await screen.findByText("Model: Remote-GPT")).toBeTruthy();
  });

  it("opens and closes the conversation list from the compact-layout control", async () => {
    render(<Chat />);

    const openButton = screen.getByRole("button", { name: "Open chat list" });
    expect(openButton.getAttribute("aria-expanded")).toBe("false");

    await userEvent.click(openButton);
    expect(openButton.getAttribute("aria-expanded")).toBe("true");
    expect(document.body.classList.contains("somniq-chat-sidebar-open")).toBe(true);

    await userEvent.click(screen.getByRole("button", { name: "Close chat sidebar" }));
    expect(openButton.getAttribute("aria-expanded")).toBe("false");
    expect(document.body.classList.contains("somniq-chat-sidebar-open")).toBe(false);
  });

  it("switches thinking depth on the session's own model instead of the configured executor", async () => {
    apiMocks.chatModelOptions.mockResolvedValue({
      provider: "anthropic-compat",
      current: CONFIGURED_EXECUTOR_MODEL,
      options: [
        { value: CONFIGURED_EXECUTOR_MODEL, label: CONFIGURED_EXECUTOR_MODEL, description: null },
        { value: "gpt-5.6", label: "gpt-5.6", description: null },
      ],
    });

    render(<Chat />);

    // The configured executor exposes no reasoning tier, so no pill yet.
    await waitFor(() => expect(apiMocks.chatReasoningEffortGet)
      .toHaveBeenCalledWith(CONFIGURED_EXECUTOR_MODEL));
    expect(screen.queryByTestId("reasoning-pill")).toBeNull();

    // Explicit picks persist the default, but reasoning still targets the
    // session's model rather than a possibly stale configured-model snapshot.
    await userEvent.click(await screen.findByRole("button", { name: "Model option: gpt-5.6" }));
    expect(await screen.findByText(/Reasoning: high/)).toBeTruthy();

    await userEvent.click(screen.getByRole("button", { name: "Reasoning option: Medium" }));

    // Answering from the configured executor instead reported gpt-5.6 as
    // unsupported, and the pill fell back to the provider default.
    await waitFor(() => expect(apiMocks.chatReasoningEffortSet)
      .toHaveBeenCalledWith("medium", "gpt-5.6"));
    expect(await screen.findByText(/Reasoning: medium/)).toBeTruthy();
    expect(screen.queryByText(/provider default/)).toBeNull();
  });

  it("uses the last explicit model choice for a new chat", async () => {
    const savedModel = mockModelPreference();
    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: "Model option: gpt-6.1-sol" }));
    await waitFor(() => expect(savedModel()).toBe("gpt-6.1-sol"));
    expect(apiMocks.chatModelSet).toHaveBeenCalledWith("gpt-6.1-sol", true);

    fireEvent.change(screen.getByRole("textbox", { name: "Message SomniQ" }), {
      target: { value: "A draft that will be cleared" },
    });
    const statusCalls = apiMocks.chatStatus.mock.calls.length;
    await userEvent.click(screen.getByRole("button", { name: "Start new chat" }));

    await waitFor(() => expect(apiMocks.chatStatus.mock.calls.length).toBeGreaterThan(statusCalls));
    expect(await screen.findByText("Model: gpt-6.1-sol")).toBeTruthy();
    expect((screen.getByRole("textbox", { name: "Message SomniQ" }) as HTMLTextAreaElement).value).toBe("");
  });

  it("restores the saved model after Chat is remounted without a started session", async () => {
    const savedModel = mockModelPreference();
    const first = render(<Chat />);
    await userEvent.click(await screen.findByRole("button", { name: "Model option: gpt-6.1-sol" }));
    await waitFor(() => expect(savedModel()).toBe("gpt-6.1-sol"));
    first.unmount();

    apiMocks.chatModelSet.mockClear();
    render(<Chat />);

    expect(await screen.findByText("Model: gpt-6.1-sol")).toBeTruthy();
    expect(apiMocks.chatModelSet).not.toHaveBeenCalled();
  });

  it("does not overwrite the saved default when opening an older model session", async () => {
    const savedModel = mockModelPreference("gpt-6.1-sol");
    const session = { ...makeSession("default"), id: "older-model-session", title: "Earlier model", model: CONFIGURED_EXECUTOR_MODEL };
    apiMocks.chatUiSessionsList.mockResolvedValue([{ ...session, turnsLoaded: false }]);
    apiMocks.chatUiSessionLoad.mockResolvedValue(session);
    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: session.title }));
    await waitFor(() => expect(apiMocks.chatModelSet).toHaveBeenCalledWith(CONFIGURED_EXECUTOR_MODEL, false));
    expect(await screen.findByText(`Model: ${CONFIGURED_EXECUTOR_MODEL}`)).toBeTruthy();
    expect(savedModel()).toBe("gpt-6.1-sol");

    await userEvent.click(screen.getByRole("button", { name: "Start new chat" }));
    expect(await screen.findByText("Model: gpt-6.1-sol")).toBeTruthy();
    expect(apiMocks.chatModelSet.mock.calls.every(([, persist]) => persist === false)).toBe(true);
  });

  it("remembers an explicit pick of the model already active in a saved session", async () => {
    const savedModel = mockModelPreference("gpt-6.1-sol");
    const session = { ...makeSession("default"), id: "reselected-model-session", title: "Reselect model", model: CONFIGURED_EXECUTOR_MODEL };
    apiMocks.chatUiSessionsList.mockResolvedValue([{ ...session, turnsLoaded: false }]);
    apiMocks.chatUiSessionLoad.mockResolvedValue(session);
    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: session.title }));
    expect(await screen.findByText(`Model: ${CONFIGURED_EXECUTOR_MODEL}`)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: `Model option: ${CONFIGURED_EXECUTOR_MODEL}` }));

    await waitFor(() => expect(savedModel()).toBe(CONFIGURED_EXECUTOR_MODEL));
    expect(apiMocks.chatModelSet).toHaveBeenCalledWith(CONFIGURED_EXECUTOR_MODEL, true);
  });

  it("keeps the previous model when saving a new selection fails", async () => {
    const savedModel = mockModelPreference();
    render(<Chat />);
    const option = await screen.findByRole("button", { name: "Model option: gpt-6.1-sol" });
    apiMocks.chatModelSet.mockRejectedValueOnce(new Error("Could not save model preference"));

    await userEvent.click(option);

    await waitFor(() => expect(useStore.getState().error).toContain("Could not save model preference"));
    expect(savedModel()).toBe(CONFIGURED_EXECUTOR_MODEL);
    expect(screen.getByText(`Model: ${CONFIGURED_EXECUTOR_MODEL}`)).toBeTruthy();
  });

  it("keeps model choices visible when a saved session model cannot restore", async () => {
    const session = makeSession("default");
    session.id = "session-retired-model";
    session.title = "Retired model session";
    session.model = "retired-model";
    localStorage.setItem(CURRENT_KEY, session.id);
    apiMocks.chatUiSessionsList.mockResolvedValue([{
      ...session,
      turns: [],
      turnsLoaded: false,
    }]);
    apiMocks.chatUiSessionLoad.mockResolvedValue({
      ...session,
      turnsLoaded: true,
    });
    apiMocks.chatModelOptions.mockResolvedValue({
      provider: "anthropic-compat",
      current: CONFIGURED_EXECUTOR_MODEL,
      options: [
        { value: CONFIGURED_EXECUTOR_MODEL, label: CONFIGURED_EXECUTOR_MODEL, description: null },
        { value: "gpt-5.6", label: "gpt-5.6", description: null },
      ],
    });
    apiMocks.chatModelSet.mockRejectedValueOnce(new Error("Saved model is no longer available"));

    render(<Chat />);

    await userEvent.click(await screen.findByRole("button", { name: session.title }));
    await waitFor(() => expect(apiMocks.chatModelSet).toHaveBeenCalledWith("retired-model", false));
    await waitFor(() => expect(screen.getByTestId("chat-composer").getAttribute("data-ready")).toBe("false"));
    expect(screen.getByText("Model: retired-model")).toBeTruthy();
    expect(screen.getByRole("button", { name: `Model option: ${CONFIGURED_EXECUTOR_MODEL}` })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Model option: gpt-5.6" })).toBeTruthy();
  });

  it("keeps the last usable model catalog when a refresh fails", async () => {
    apiMocks.chatModelOptions.mockResolvedValue({
      provider: "anthropic-compat",
      current: CONFIGURED_EXECUTOR_MODEL,
      options: [
        { value: CONFIGURED_EXECUTOR_MODEL, label: CONFIGURED_EXECUTOR_MODEL, description: null },
        { value: "gpt-5.6", label: "gpt-5.6", description: null },
      ],
    });

    render(<Chat />);

    expect(await screen.findByRole("button", { name: "Model option: gpt-5.6" })).toBeTruthy();
    const callsBeforeRefresh = apiMocks.chatModelOptions.mock.calls.length;
    apiMocks.chatModelOptions.mockRejectedValueOnce(new Error("Temporary model catalog failure"));

    window.dispatchEvent(new Event("somniq-chat-models-updated"));

    await waitFor(() => expect(apiMocks.chatModelOptions.mock.calls.length).toBeGreaterThan(callsBeforeRefresh));
    expect(screen.getByRole("button", { name: `Model option: ${CONFIGURED_EXECUTOR_MODEL}` })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Model option: gpt-5.6" })).toBeTruthy();
  });
});
