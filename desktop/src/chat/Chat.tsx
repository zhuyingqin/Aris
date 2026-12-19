import { primaryModifier, isMacOS } from "../platform";
import AgentTaskCards, { AgentTaskList, isAgentTaskActive } from "./AgentTaskCards";
import { AgentTaskIdentity, agentTaskDisplayName } from "./agentTaskPresentation";
import { AgentTaskNavigation } from "./AgentSpawnNotice";
import AgentTaskPanel from "./AgentTaskPanel";
import { useAgentTasks } from "./useAgentTasks";
import type { AgentTaskCard } from "../api/agentTasks";
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { createPortal } from "react-dom";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import {
  chatReviewClear,
  chatTasksGet,
  chatUiTurnLoad,
  computePeersList,
  gitBranchCreate,
  gitBranchSwitch,
  gitInitialize,
  isTauri,
  onComputePeerEvent,
  onWorkTaskChanged,
  remoteAgentSessionOpen,
  remoteAgentSessionCreate,
  remoteAgentSessions,
  remoteAgentWorkspace,
  workTaskList,
} from "../api/tauri";
import {
  useStore,
  type Language,
  type PendingChatHandoff,
  type SidePanelEvidenceTarget,
} from "../store";
import { tr } from "../language";
import type { TeamRoleView } from "../api/team";
import { roleLabel } from "../team/roleLabel";
import { SvgIcon } from "../SvgIcon";
import { useComputerUse } from "./ComputerUseControls";
import { useComputerUseAllowed } from "./computerUsePrefs";
import type {
  ChatTurn,
  ChatTodoItem,
  ComputePeer,
  RemoteAgentSessions,
  RemoteAgentTranscript,
  RemoteAgentWorkspace,
  WorkTask,
} from "../types";
import { publishGitWorkspaceStatus } from "../git/workspaceStatusEvents";
import { TASKS_COPY } from "../tasks/i18n";

const Tasks = lazy(() => import("../tasks/Tasks"));
const TeamPage = lazy(() => import("../team/TeamPage"));
const ClusterPage = lazy(() => import("../cluster/ClusterPage"));
import ChatComposer from "./ChatComposer";
import { ChatHeaderControls } from "./ChatSessionControls";
import CommandSelection from "./CommandSelection";
import ChatSidebar from "./ChatSidebar";
import { officialPluginEnabled, officialPluginName } from "../extensions/officialPlugins";
import ChatThread, { type ChatStarter } from "./ChatThread";
import FilePathMenu from "./FilePathMenu";
import { CHAT_COPY } from "./i18n";
import {
  fileChangePathMatches,
  latestFileChangesFromTurns,
  latestTodoSnapshotFromTurns,
  makeId,
  makeSession,
  migrateTurn,
  textFromTurn,
  finalReplyFromTurn,
} from "./model";
import { fileChangeSummaryFromTurns } from "./toolSummaries";
import WorkflowFlow from "./WorkflowFlow";
import ChatPluginPanel from "../extensions/ChatPluginPanel";
import ChatBriefGlances from "../extensions/ChatBriefGlances";
import PluginPanelIcon from "../extensions/PluginPanelIcon";
import { PLUGIN_PAGE_ACTION_EVENT, requestPluginPage, uiPanelKey, uiText, useChatPluginPanels, type PluginPageAction } from "../extensions/useChatPluginPanels";
import { PLUGIN_PANEL_OPEN_EVENT, samePluginProject, type PluginPanelOpen } from "../api/plugins";
import PluginEventsBar, { pluginEventsPrompt, usePluginEvents } from "./PluginEventsBar";
import { MAX_SESSION_PLAN_STEPS, MAX_SESSION_REPLY_CHARS, publishChatSession, registerPluginAskHandler } from "./pluginChatBridge";
import type { ActiveUiPanel } from "../api/plugins";
import ScheduledTasks from "../scheduled/ScheduledTasks";
import { useChatSessions } from "./useChatSessions";
import ChatTurnDoneNotice from "./ChatTurnDoneNotice";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useChatComposer } from "./useChatComposer";
import { useChatRun } from "./useChatRun";
import { NO_QUEUED_MESSAGES, queuePausedByTurns, useMessageQueue, type QueuedMessage } from "./useMessageQueue";
import { useModelPricing } from "../useModelPricing";
import { useChatCommands } from "./useChatCommands";
import { useChatSessionController } from "./useChatSessionController";
import ProjectBriefCard, { useBackgroundProcesses, useProjectBrief } from "./ProjectBriefCard";
import ChatNavigationTabs, { type ChatNavigationTab } from "./ChatNavigationTabs";
import SideTaskPanel, { clearStoredSideTaskState } from "./SideTaskPanel";
import SideFileViewer from "./SideFileViewer";
import { sideFileTitle, sidePanelHandoff, type SidePanelMetadata } from "./sidePanelFiles";
import { useOpenChatFile } from "./openChatFile";
import IndependentReviewPanel from "./IndependentReviewPanel";
import ImageWorkflowPanel from "./ImageWorkflowPanel";
import IpWorkspacePanel from "./IpWorkspacePanel";
import { ipActivityInTurns } from "./ipWorkspaceModel";
import { useIndependentReview } from "./useIndependentReview";
import { useScopedSelectAll } from "./useScopedSelectAll";
import type { ChatSession } from "./types";
import {
  IMAGE_ASSIST_ACTIVITY_EVENT,
  imageAssistActivitySnapshot,
  publishImageAssistActivity,
  type ImageAssistActivity,
} from "../remote/imageAssistActivity";

const CodeReviewPanel = lazy(() => import("../git/GitWorkspace"));
const CHAT_UI_EARLIER_TURN_BATCH_SIZE = 12;
const encodeRemoteTargetPart = (value: string) => encodeURIComponent(value);
const remoteAgentNewTargetValue = (nodeId: string, projectId: string) =>
  `remote-new|${encodeRemoteTargetPart(nodeId)}|${encodeRemoteTargetPart(projectId)}`;
const remoteAgentHistoryTargetValue = (nodeId: string, projectId: string) =>
  `remote-history|${encodeRemoteTargetPart(nodeId)}|${encodeRemoteTargetPart(projectId)}`;
const remoteAgentSessionTargetValue = (nodeId: string, projectId: string, sessionId: string) =>
  `remote-session|${encodeRemoteTargetPart(nodeId)}|${encodeRemoteTargetPart(projectId)}|${encodeRemoteTargetPart(sessionId)}`;
const remoteAgentHistoryKey = (nodeId: string, projectId: string) =>
  `${nodeId}\u0000${projectId}`;

function turnsFromRemoteTranscript(transcript: RemoteAgentTranscript): ChatTurn[] {
  return transcript.messages.map((message, index) => ({
    id: `remote-history-${transcript.sessionId}-${index}`,
    role: message.role,
    blocks: message.blocks.map((block) => {
      if (block.kind === "text") return { kind: "text" as const, text: block.text };
      if (block.kind === "thinking") {
        return { kind: "thinking" as const, thinking: block.thinking };
      }
      return {
        kind: "tool" as const,
        id: block.id ?? undefined,
        name: block.name,
        input: block.input,
        output: block.output ?? undefined,
        isError: block.isError ?? undefined,
        progress: block.progress ?? undefined,
      };
    }),
  }));
}

const CHAT_STARTERS: Record<Language, ChatStarter[]> = {
  cn: [
    {
      id: "literature",
      label: "文献检索",
      hint: "搜索近年论文，梳理研究脉络",
      badge: "深度检索",
      prompt: "请围绕当前项目主题检索近5年的高相关论文，筛选权威来源并梳理研究脉络、代表性方法与尚未解决的问题。",
    },
    {
      id: "patent",
      label: "构建中国专利",
      hint: "从技术材料形成交底书与申请文件",
      badge: "交底与申请",
      prompt: "/patent-disclosure-skill 请根据当前项目中的技术材料构建中国专利，交底申请一起做：先梳理技术方案与专利点、核查相关现有技术，再形成交底书、权利要求书、说明书、摘要与说明书附图。若已有交底目录，优先沿用；缺少必要技术事实时先向我提问，不得编造。",
    },
    {
      id: "review",
      label: "论文审查",
      hint: "检查逻辑、方法与表达",
      badge: "审稿视角",
      prompt: "请审查当前论文，重点检查研究问题、方法设计、证据链、逻辑结构和语言表达，并给出可执行的修改建议。",
    },
    {
      id: "writing",
      label: "论文写作",
      hint: "搭建结构并完善关键段落",
      badge: "LaTeX 排版",
      prompt: "请根据当前项目材料梳理论文结构，补全章节大纲，明确每一节的核心论点和下一步需要写作的段落。",
    },
  ],
  en: [
    {
      id: "literature",
      label: "Literature search",
      hint: "Find recent papers and map the field",
      badge: "Deep search",
      prompt: "Search for highly relevant papers from the last five years on this project's topic, prioritize authoritative sources, and map methods, themes, and open problems.",
    },
    {
      id: "patent",
      label: "Draft a Chinese patent",
      hint: "Turn technical materials into filing documents",
      badge: "CN patents",
      prompt: "/patent-disclosure-skill Build a Chinese patent from this project's technical materials, drafting the disclosure and application documents together (交底申请一起做). Identify the technical solution and patentable features, check relevant prior art, then prepare the disclosure, claims, specification, abstract, and drawings in Chinese. Reuse an existing disclosure directory when available. Ask me for missing technical facts; do not invent them.",
    },
    {
      id: "review",
      label: "Paper review",
      hint: "Check logic, methods, and clarity",
      badge: "Reviewer",
      prompt: "Review the current paper for its research question, method design, evidence chain, structure, and writing quality, then give actionable revision suggestions.",
    },
    {
      id: "writing",
      label: "Paper writing",
      hint: "Build the outline and key sections",
      badge: "LaTeX typesetting",
      prompt: "Use the current project materials to build a paper outline, define the core claim of each section, and identify the next paragraphs to write.",
    },
  ],
  es: [
    {
      id: "literature",
      label: "Búsqueda bibliográfica",
      hint: "Encuentra artículos recientes y traza el panorama del campo",
      badge: "Búsqueda profunda",
      prompt: "Busca artículos muy relevantes de los últimos cinco años sobre el tema de este proyecto, prioriza fuentes reconocidas y traza los métodos, las líneas de investigación y los problemas abiertos.",
    },
    {
      id: "patent",
      label: "Redactar una patente china",
      hint: "Convierte materiales técnicos en documentos de solicitud",
      badge: "Patentes CN",
      prompt: "/patent-disclosure-skill Elabora una patente china a partir de los materiales técnicos de este proyecto, redactando juntos la divulgación y los documentos de solicitud (交底申请一起做). Identifica la solución técnica y los aspectos patentables, revisa el estado de la técnica relevante y luego prepara en chino la divulgación, las reivindicaciones, la descripción, el resumen y los dibujos. Reutiliza un directorio de divulgación existente si lo hay. Pregúntame por los datos técnicos que falten; no los inventes.",
    },
    {
      id: "review",
      label: "Revisión del artículo",
      hint: "Revisa la lógica, los métodos y la claridad",
      badge: "Revisor",
      prompt: "Revisa el artículo actual en cuanto a pregunta de investigación, diseño del método, cadena de evidencias, estructura y calidad de la redacción, y luego da sugerencias de revisión concretas.",
    },
    {
      id: "writing",
      label: "Redacción del artículo",
      hint: "Construye el esquema y las secciones clave",
      badge: "Maquetación LaTeX",
      prompt: "Usa los materiales del proyecto actual para construir un esquema del artículo, definir la afirmación central de cada sección e identificar los próximos párrafos que hay que escribir.",
    },
  ],
};

/**
 * Takes the patent card's place while the official Patents & copyright
 * plugin is off: that card starts a skill the plugin gates, so offering it
 * would only lead to a refusal.
 */
const RESEARCH_STARTER: Record<Language, ChatStarter> = {
  cn: {
    id: "research",
    label: "资料搜集",
    hint: "汇总资料、数据与可靠来源",
    badge: "证据链",
    prompt: "请搜集与当前项目相关的权威资料、数据集和公开来源，按主题整理，并标注每条资料可以支持的研究判断。",
  },
  en: {
    id: "research",
    label: "Research materials",
    hint: "Collect sources, data, and evidence",
    badge: "Evidence",
    prompt: "Collect authoritative sources, datasets, and public materials related to this project, organize them by theme, and explain what each source can support.",
  },
  es: {
    id: "research",
    label: "Recopilar materiales",
    hint: "Reúne fuentes, datos y evidencias",
    badge: "Evidencias",
    prompt: "Recopila fuentes autorizadas, conjuntos de datos y materiales públicos relacionados con este proyecto, organízalos por tema y explica qué afirmación de investigación puede respaldar cada uno.",
  },
};

/** The home starter cards, with the patent card only while its plugin is on. */
export function chatStarters(language: Language, ipOff: boolean): ChatStarter[] {
  const starters = CHAT_STARTERS[language];
  return ipOff
    ? starters.map((starter) => (starter.id === "patent" ? RESEARCH_STARTER[language] : starter))
    : starters;
}

/**
 * The right pane is a small workspace, not only a side-task chat: a tab is
 * Every right-pane surface is represented by the same closable descriptor.
 * This keeps creation, selection, restoration, and disposal independent of
 * whether the surface is a chat, file, code review, image workflow, or the
 * session-bound independent Reviewer.
 */
type SidePanelTab =
  | { kind: "task"; id: string; projectId: string; title: string; handoff: string | null }
  | { kind: "agent"; id: string; projectId: string; title: string; handoff: null; rootSessionId: string; childSessionId: string }
  | { kind: "agents"; id: string; projectId: string; title: string; handoff: null; rootSessionId: string }
  | { kind: "reviewer"; id: string; projectId: string; title: string; handoff: null }
  | { kind: "review"; id: string; projectId: string; title: string; handoff: null }
  | { kind: "image-workflow"; id: string; projectId: string; title: string; handoff: null }
  | { kind: "ip"; id: string; projectId: string; title: string; handoff: null }
  | { kind: "plugin"; id: string; projectId: string; title: string; handoff: null; pluginName: string; panelId: string }
  | {
      kind: "file";
      id: string;
      projectId: string;
      path: string;
      title: string;
      handoff: string | null;
      evidence?: SidePanelEvidenceTarget;
    };

const SIDE_PANEL_WIDTH_KEY = "somniq-side-panel-width";
/** Conversations whose patents & copyright tab was already brought up once. */
const IP_PANEL_SHOWN_KEY = "somniq-ip-panel-shown-v1";
const SIDE_PANEL_STATE_KEY = "somniq-side-panel-state-v1";
const SIDE_PANEL_MIN_WIDTH = 320;
/** Minimum width the main conversation keeps while the side panel is open. */
const SIDE_PANEL_MAIN_MIN_WIDTH = 480;

type StoredSidePanelState = {
  tabs: SidePanelTab[];
  activeId: string | null;
  open: boolean;
  sequence: number;
};

function sidePanelStateKey(projectId: string, sessionId: string): string {
  return `${SIDE_PANEL_STATE_KEY}:${encodeURIComponent(projectId)}:${encodeURIComponent(sessionId)}`;
}

function isStoredSidePanelTab(value: unknown, projectId: string, sessionId: string): value is SidePanelTab {
  if (!value || typeof value !== "object") return false;
  const tab = value as Partial<SidePanelTab>;
  if (tab.projectId !== projectId || typeof tab.id !== "string" || typeof tab.title !== "string") return false;
  if (tab.kind === "task" || tab.kind === "reviewer" || tab.kind === "review" || tab.kind === "image-workflow" || tab.kind === "ip") return true;
  if (tab.kind === "agent") return tab.rootSessionId === sessionId && typeof tab.childSessionId === "string" && tab.childSessionId.length > 0;
  if (tab.kind === "agents") return tab.rootSessionId === sessionId;
  if (tab.kind === "plugin") return typeof tab.pluginName === "string" && typeof tab.panelId === "string"
    && tab.id === uiPanelKey({ pluginName: tab.pluginName, id: tab.panelId });
  return tab.kind === "file" && typeof (tab as { path?: unknown }).path === "string";
}

function readStoredSidePanelState(key: string, projectId: string, sessionId: string): StoredSidePanelState {
  const empty: StoredSidePanelState = { tabs: [], activeId: null, open: false, sequence: 0 };
  if (typeof window === "undefined") return empty;
  try {
    const parsed = JSON.parse(window.localStorage?.getItem(key) ?? "null") as Partial<StoredSidePanelState> | null;
    if (!parsed) return empty;
    const tabs = Array.isArray(parsed.tabs) ? parsed.tabs.filter((tab) => isStoredSidePanelTab(tab, projectId, sessionId)) : [];
    const activeId = typeof parsed.activeId === "string" && tabs.some((tab) => tab.id === parsed.activeId)
      ? parsed.activeId
      : tabs.at(-1)?.id ?? null;
    return {
      tabs,
      activeId,
      open: Boolean(parsed.open && activeId),
      sequence: Number.isFinite(parsed.sequence) ? Math.max(0, Number(parsed.sequence)) : 0,
    };
  } catch {
    return empty;
  }
}

/**
 * `sharedWidth` is the width the main conversation and the side panel split
 * between them (the chat root minus the rail and a docked session list), so a
 * narrow window can never squeeze the conversation below its minimum.
 */
export function clampSidePanelWidth(width: number, sharedWidth: number): number {
  const maximum = Math.max(
    SIDE_PANEL_MIN_WIDTH,
    Math.floor(sharedWidth) - SIDE_PANEL_MAIN_MIN_WIDTH,
  );
  return Math.max(SIDE_PANEL_MIN_WIDTH, Math.min(Math.round(width), maximum));
}

function storedSidePanelWidth(): number | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = window.localStorage?.getItem(SIDE_PANEL_WIDTH_KEY);
    const parsed = raw ? Number(raw) : NaN;
    return Number.isFinite(parsed) && parsed >= SIDE_PANEL_MIN_WIDTH ? Math.round(parsed) : null;
  } catch {
    return null;
  }
}

function MemoryBadge({ count }: { count: number }) {
  if (count === 0) return null;
  return (
    <div className="mem-badge" title={`${count} active memory item${count !== 1 ? "s" : ""} loaded`}>
      <span className="mem-badge-icon"><SvgIcon name="memory" size={10} /></span>
      <span className="mem-badge-count">{count}</span>
    </div>
  );
}

function mergeWorkflowHandoffDraft(session: ChatSession, handoff: PendingChatHandoff) {
  if (!handoff.draft) return session.draft;
  const previousSnapshot = session.workflowContextSnapshot ?? "";
  // Migrate the old handoff behavior, which put the whole generated snapshot
  // into the composer. A real user draft is always left untouched.
  if (!session.draft.trim() || session.draft === previousSnapshot) return handoff.draft;
  return session.draft;
}

function workTaskStatusDescription(task: WorkTask | null, language: Language): string {
  if (!task) return tr(language, "正在读取任务状态…", "Loading task status…", "Cargando estado de la tarea…");
  if (language === "cn") {
    switch (task.status) {
      case "todo": return "任务尚未开始。";
      case "queued": return "任务正在排队，等待执行名额。";
      case "preparing": return "正在准备独立工作树。";
      case "running": return "任务正在后台继续执行，会话内容会实时更新。";
      case "pausing": return "已请求暂停，正在等这一轮安全停下。";
      case "paused": return "任务已暂停，工作树和会话都保留着；继续时会接着往下做。";
      case "awaiting_input": return "任务问了你一个问题；当前轮次已结束并释放执行名额，回答后会在同一会话和工作树继续。";
      case "reviewing": return "执行已完成，独立 Reviewer 正在核对提交出来的结果。";
      case "revising": return "Reviewer 提了意见，执行方正在同一个工作树里按意见修改。";
      case "review": return "执行已完成，等待你确认并决定是否合并。";
      case "merging": return "合并 Agent 正在处理冲突并将确认的改动落到当前分支。";
      case "interrupted": return "SomniQ 关闭时这一轮被打断了；工作树还在，继续即可接着做。";
      case "done": return "任务已完成并合并。";
      case "failed": return task.lastError ? `执行已停止：${task.lastError}` : "执行失败，已停止自动推进。";
      case "canceled": return "任务已停止。";
    }
  }
  if (language === "es") {
    switch (task.status) {
      case "todo": return "La tarea aún no ha empezado.";
      case "queued": return "La tarea está en cola, esperando un hueco de ejecución.";
      case "preparing": return "Preparando el árbol de trabajo aislado.";
      case "running": return "La tarea sigue en segundo plano; esta conversación se actualiza en vivo.";
      case "pausing": return "Se pidió una pausa; el turno se está deteniendo en un punto seguro.";
      case "paused": return "En pausa, con su árbol de trabajo y su conversación conservados; al reanudar sigue desde aquí.";
      case "awaiting_input": return "La tarea te hizo una pregunta y liberó su hueco de ejecución; al responder continúa en la misma sesión y árbol de trabajo.";
      case "reviewing": return "La ejecución terminó; un Revisor independiente está comprobando el resultado entregado.";
      case "revising": return "El Revisor pidió cambios y el Ejecutor los está aplicando en el mismo árbol de trabajo.";
      case "review": return "La ejecución terminó y espera tu confirmación antes de fusionar.";
      case "merging": return "El agente de fusión está resolviendo conflictos e integrando los cambios confirmados.";
      case "interrupted": return "SomniQ se cerró a mitad de la ejecución; el árbol de trabajo sigue intacto, así que al reanudar continúa.";
      case "done": return "La tarea está completada y fusionada.";
      case "failed": return task.lastError ? `La ejecución se detuvo: ${task.lastError}` : "La ejecución falló y se detuvo.";
      case "canceled": return "La tarea se detuvo.";
    }
  }
  switch (task.status) {
    case "todo": return "The task has not started.";
    case "queued": return "The task is queued and waiting for an execution slot.";
    case "preparing": return "Preparing the isolated worktree.";
    case "running": return "The task is continuing in the background; this transcript updates live.";
    case "pausing": return "A pause was requested; the turn is winding down to a safe point.";
    case "paused": return "Paused, with its worktree and transcript kept — resuming carries on from here.";
    case "awaiting_input": return "The task asked a question and released its execution slot; answering starts a continuation in the same session and checkout.";
    case "reviewing": return "Execution finished; an independent Reviewer is checking the committed result.";
    case "revising": return "The Reviewer asked for changes and the executor is making them in the same worktree.";
    case "review": return "Execution finished and is waiting for your confirmation before merge.";
    case "merging": return "The merge Agent is resolving conflicts and landing the confirmed changes.";
    case "interrupted": return "SomniQ closed part-way through the run; the worktree is intact, so resuming carries on.";
    case "done": return "The task is complete and merged.";
    case "failed": return task.lastError ? `Execution stopped: ${task.lastError}` : "Execution failed and stopped.";
    case "canceled": return "The task has been stopped.";
  }
}

/**
 * Chat is the thin composition root. Product state is owned by four controller
 * hooks — session data (`useChatSessions` + `useChatSessionController`), turn
 * execution (`useChatRun`), slash commands (`useChatCommands`), and composer
 * state (`useChatComposer`) — leaving this component to wire them together and
 * render. Adding a capability should land in the relevant controller, not here.
 */
export interface ChatProps {
  embedded?: boolean;
  prepareEditorContext?: (projectId: string) => Promise<import("../api/tauri").ChatEditorContext | undefined>;
}

function isPrimaryChatWindow() {
  if (!isTauri()) return true;
  try {
    return getCurrentWindow().label === "main";
  } catch {
    return false;
  }
}

export default function Chat({ embedded = false, prepareEditorContext }: ChatProps = {}) {
  const language = useStore((state) => state.language);
  const tab = useStore((state) => state.tab);
  const copy = CHAT_COPY[language];
  const setTab = useStore((state) => state.setTab);
  const pendingSidePanelFilePath = useStore((state) => state.pendingSidePanelFilePath);
  const setPendingSidePanelFilePath = useStore((state) => state.setPendingSidePanelFilePath);
  const pendingSidePanelEvidence = useStore((state) => state.pendingSidePanelEvidence);
  const setPendingSidePanelEvidence = useStore((state) => state.setPendingSidePanelEvidence);
  const pendingChatHandoff = useStore((state) => state.pendingChatHandoff);
  const setPendingChatHandoff = useStore((state) => state.setPendingChatHandoff);
  const setError = useStore((state) => state.setError);
  const projects = useStore((state) => state.projects);
  const currentProject = useStore((state) => state.currentProject);
  const projectBusy = useStore((state) => state.projectBusy);
  const switchProject = useStore((state) => state.switchProject);
  const removeProject = useStore((state) => state.removeProject);
  const reorderProjects = useStore((state) => state.reorderProjects);

  const {
    allSessions,
    currentId,
    currentSession,
    currentSessionLoading,
    sessionsHydrated,
    setCurrentId,
    materializeCurrentSession,
    createSession,
    createSessionInProject,
    updateSession,
    patchTurns,
    hydrateOmittedTurn,
    prependEarlierTurns,
    newSession,
    setDraft,
    renameSession,
    togglePinned,
    removeSession,
    upsertSession,
    restoreSession,
    isRemoteSessionStreaming,
  } = useChatSessions(currentProject?.id);

  useEffect(() => {
    if (!pendingChatHandoff || !currentProject || !sessionsHydrated) return;
    if (pendingChatHandoff.projectId !== currentProject.id) return;

    const existing = allSessions.find((session) => (
      session.projectId === currentProject.id
      && (
        session.workflowContextKey === pendingChatHandoff.conversationKey
        || Boolean(pendingChatHandoff.sessionId && session.id === pendingChatHandoff.sessionId)
      )
    ));
    const activate = pendingChatHandoff.activate !== false;
    const workflowRunId = pendingChatHandoff.workflowRunId
      ?? pendingChatHandoff.conversationKey.replace(/^review-workflow:/, "");
    if (existing) {
      if (activate) setCurrentId(existing.id);
      updateSession(existing.id, (session) => ({
        ...session,
        title: pendingChatHandoff.title,
        // Remove the legacy synthetic stage cards and then replay the real
        // append-only runtime transcript from the workflow session event log.
        turns: session.turns.filter((turn) => !(session.workflowProjectionTurnIds ?? []).includes(turn.id)),
        turnsLoaded: false,
        turnsPartial: false,
        turnCount: 0,
        workflowContextKey: pendingChatHandoff.conversationKey,
        workflowRunId,
        ownerKind: "review_workflow",
        workflowContextSnapshot: undefined,
        workflowProjectionTurnIds: undefined,
        draft: activate ? mergeWorkflowHandoffDraft(session, pendingChatHandoff) : session.draft,
        updatedAt: Date.now(),
      }));
    } else {
      const fresh = makeSession(currentProject.id);
      if (pendingChatHandoff.sessionId) fresh.id = pendingChatHandoff.sessionId;
      upsertSession({
        ...fresh,
        title: pendingChatHandoff.title,
        workflowContextKey: pendingChatHandoff.conversationKey,
        workflowRunId,
        ownerKind: "review_workflow",
        turns: [],
        turnsLoaded: false,
        turnsPartial: false,
        turnCount: 0,
        draft: activate ? pendingChatHandoff.draft ?? "" : "",
        updatedAt: Date.now(),
      }, activate);
    }
    setPendingChatHandoff(null);
  }, [
    allSessions,
    currentProject,
    pendingChatHandoff,
    sessionsHydrated,
    setCurrentId,
    setPendingChatHandoff,
    upsertSession,
    updateSession,
  ]);

  // Shared "latest value" refs so the controllers can read current state from
  // async callbacks without re-subscribing.
  const currentSessionRef = useRef(currentSession);
  const modelPricing = useModelPricing(!currentSession?.remoteAgent);
  currentSessionRef.current = currentSession;
  const allSessionsRef = useRef(allSessions);
  allSessionsRef.current = allSessions;
  const chatMainRef = useRef<HTMLElement | null>(null);
  useScopedSelectAll(chatMainRef);

  const composer = useChatComposer({ currentSession, currentSessionRef, updateSession, setDraft });
  // Plugin updates go with the next turn of a conversation of their project (primary Chat only).
  const pluginEventsProject = useRef<string | undefined>(undefined);
  const pluginEventsApi = useRef<{ refresh: () => Promise<import("../api/plugins").PluginEvent[]>; take: (ids?: string[]) => Promise<import("../api/plugins").PluginEvent[]> } | null>(null);
  const preparePluginEvents = useCallback(async (projectId: string) => {
    if (embedded || !pluginEventsProject.current || projectId !== currentProject?.id) return undefined;
    const pending = await pluginEventsApi.current?.refresh();
    if (!pending?.length) return undefined;
    const ids = pending.map((event) => event.id);
    return {
      events: pending,
      confirm: async () => { await pluginEventsApi.current?.take(ids); },
    };
  }, [currentProject?.id, embedded]);
  const run = useChatRun({
    prepareEditorContext,
    preparePluginEvents,
    materializeCurrentSession,
    currentId,
    currentSession,
    currentSessionRef,
    allSessionsRef,
    patchTurns,
    updateSession,
    setEditingTurnId: composer.setEditingTurnId,
  });
  const computerUse = useComputerUse(currentId, setError);
  const computerUseAllowed = useComputerUseAllowed();
  const commands = useChatCommands({
    currentId,
    currentSessionRef,
    runningSessionIdsRef: run.runningSessionIdsRef,
    currentChatBusy: run.currentChatBusy,
    patchTurns,
    updateSession,
    createSession,
    setEditingTurnId: composer.setEditingTurnId,
    focusComposer: composer.focusComposer,
    beginRun: run.beginRun,
    refreshStatus: run.refreshStatus,
    applyContextTokens: run.applyContextTokens,
  });
  const sessionCtl = useChatSessionController({ removeSession, restoreSession });
  const projectBrief = useProjectBrief(currentProject?.id);
  const background = useBackgroundProcesses();
  const [imageAssistActivity, setImageAssistActivity] = useState<ImageAssistActivity | null>(
    () => imageAssistActivitySnapshot(),
  );
  const independentReview = useIndependentReview(currentSession?.id ?? "", currentSession?.projectId);
  const pluginProjectPath = currentSession && currentSession.projectId === currentProject?.id && !currentSession.remoteAgent
    ? currentProject.path : undefined;
  const pluginPanels = useChatPluginPanels(pluginProjectPath);
  const pluginEvents = usePluginEvents(embedded ? undefined : pluginProjectPath);
  pluginEventsProject.current = embedded ? undefined : pluginProjectPath;
  pluginEventsApi.current = embedded ? null : { refresh: pluginEvents.refresh, take: pluginEvents.take };
  const briefGlances = useChatPluginPanels(pluginProjectPath, "chat.brief");
  const [sideTaskTabs, setSideTaskTabs] = useState<SidePanelTab[]>([]);
  const [activeSideTaskId, setActiveSideTaskId] = useState<string | null>(null);
  const [sideTaskPaneOpen, setSideTaskPaneOpen] = useState(false);
  const sideSlotRef = useRef<HTMLElement>(null);
  const panelToolsRef = useRef<HTMLDivElement>(null);
  // True once the header's panel-tools group spans the side panel: the tab
  // strip then sits in that header row instead of taking a row of its own.
  const [sideTabsInHeader, setSideTabsInHeader] = useState(false);
  const [hydratedSidePanelKey, setHydratedSidePanelKey] = useState<string | null>(null);
  // The remembered preference; the applied width is clamped to the space the
  // conversation and the panel currently share, so shrinking the window never
  // rewrites the preference.
  const [sidePanelWidth, setSidePanelWidth] = useState<number | null>(storedSidePanelWidth);
  const [sidePanelSharedWidth, setSidePanelSharedWidth] = useState<number | null>(null);
  const [agentPeers, setAgentPeers] = useState<ComputePeer[]>([]);
  const [agentWorkspaces, setAgentWorkspaces] = useState<Record<string, RemoteAgentWorkspace>>({});
  const [agentSessionLists, setAgentSessionLists] = useState<Record<string, RemoteAgentSessions>>({});
  const [agentTargetBusy, setAgentTargetBusy] = useState(false);
  const [sidebarWorkspaceNodeId, setSidebarWorkspaceNodeId] = useState<string | null>(
    currentSession?.remoteAgent?.nodeId ?? null,
  );
  const sideTaskSequenceRef = useRef(0);
  const agentTargetLoadingRef = useRef(false);
  const agentPeerRefreshRunningRef = useRef(false);
  const lastRemoteWorkspaceProbeRef = useRef<string | null>(null);
  const lastLocalSessionIdRef = useRef<string | null>(
    currentSession && !currentSession.remoteAgent ? currentSession.id : null,
  );

  useEffect(() => {
    const onActivity = (event: Event) => {
      const activity = (event as CustomEvent<ImageAssistActivity | null>).detail;
      // Record the activity for the summary, but leave opening it to the user.
      setImageAssistActivity(activity);
    };
    window.addEventListener(IMAGE_ASSIST_ACTIVITY_EVENT, onActivity);
    return () => window.removeEventListener(IMAGE_ASSIST_ACTIVITY_EVENT, onActivity);
  }, []);

  const refreshAgentPeers = useCallback(async () => {
    if (!isTauri() || agentPeerRefreshRunningRef.current) return;
    agentPeerRefreshRunningRef.current = true;
    try {
      const next = await computePeersList();
      setAgentPeers(next);
      setAgentWorkspaces((current) => {
        const connected = new Set(next.filter((peer) => peer.connected).map((peer) => peer.nodeId));
        return Object.fromEntries(Object.entries(current).filter(([nodeId]) => connected.has(nodeId)));
      });
      setAgentSessionLists((current) => {
        const connected = new Set(next.filter((peer) => peer.connected).map((peer) => peer.nodeId));
        return Object.fromEntries(
          Object.entries(current).filter(([, value]) => connected.has(value.nodeId)),
        );
      });
    } finally {
      agentPeerRefreshRunningRef.current = false;
    }
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void onComputePeerEvent(() => {
      if (!disposed) void refreshAgentPeers().catch(() => undefined);
    }).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [refreshAgentPeers]);

  const loadAgentTargets = useCallback(async () => {
    if (!isTauri() || agentTargetLoadingRef.current) return [] as string[];
    agentTargetLoadingRef.current = true;
    setAgentTargetBusy(true);
    try {
      const peers = await computePeersList();
      setAgentPeers(peers);
      const candidates = peers.filter((peer) => peer.connected && peer.agentChatAuthorized);
      const loaded = await Promise.allSettled(candidates.map((peer) => remoteAgentWorkspace(peer.nodeId)));
      const next: Record<string, RemoteAgentWorkspace> = {};
      loaded.forEach((result) => {
        if (result.status === "fulfilled") next[result.value.nodeId] = result.value;
      });
      setAgentWorkspaces(next);
      return Object.keys(next);
    } catch {
      return [] as string[];
    } finally {
      agentTargetLoadingRef.current = false;
      setAgentTargetBusy(false);
    }
  }, []);

  useEffect(() => {
    if (!sidebarWorkspaceNodeId) {
      lastRemoteWorkspaceProbeRef.current = null;
      return;
    }
    const peer = agentPeers.find((candidate) => candidate.nodeId === sidebarWorkspaceNodeId);
    if (!peer?.connected || !peer.agentChatAuthorized) {
      if (lastRemoteWorkspaceProbeRef.current === sidebarWorkspaceNodeId) {
        lastRemoteWorkspaceProbeRef.current = null;
      }
      return;
    }
    if (lastRemoteWorkspaceProbeRef.current === sidebarWorkspaceNodeId) return;
    lastRemoteWorkspaceProbeRef.current = sidebarWorkspaceNodeId;
    void loadAgentTargets().then((loadedNodeIds) => {
      if (
        !loadedNodeIds.includes(sidebarWorkspaceNodeId)
        && lastRemoteWorkspaceProbeRef.current === sidebarWorkspaceNodeId
      ) {
        // A channel can be established a moment before the remote Agent is
        // ready. Clear the guard so the next user-triggered or peer-event
        // refresh can perform another application-level probe.
        lastRemoteWorkspaceProbeRef.current = null;
      }
    });
  }, [agentPeers, loadAgentTargets, sidebarWorkspaceNodeId]);

  useEffect(() => {
    if (currentSession?.remoteAgent) {
      setSidebarWorkspaceNodeId(currentSession.remoteAgent.nodeId);
      return;
    }
    if (currentSession) lastLocalSessionIdRef.current = currentSession.id;
    setSidebarWorkspaceNodeId(null);
  }, [currentId, currentSession?.remoteAgent?.nodeId]);

  const currentAgentTargetValue = currentSession?.remoteAgent
    ? remoteAgentSessionTargetValue(
        currentSession.remoteAgent.nodeId,
        currentSession.remoteAgent.projectId,
        currentSession.remoteAgent.sessionId,
      )
    : "local";

  const changeAgentTarget = useCallback(async (value: string) => {
    if (value === currentAgentTargetValue) return;
    if (value === "local") {
      createSession();
      return;
    }
    const [kind, encodedNodeId, encodedProjectId, encodedSessionId] = value.split("|");
    if (!encodedNodeId || !encodedProjectId) return;
    const nodeId = decodeURIComponent(encodedNodeId);
    const projectId = decodeURIComponent(encodedProjectId);
    const workspace = agentWorkspaces[nodeId];
    const project = workspace?.projects.find((item) => item.projectId === projectId);
    if (!workspace || !project) return;
    setAgentTargetBusy(true);
    try {
      if (kind === "remote-history") {
        const history = await remoteAgentSessions(nodeId, projectId, project.title);
        setAgentSessionLists((current) => ({
          ...current,
          [remoteAgentHistoryKey(nodeId, projectId)]: history,
        }));
        return;
      }
      if (kind === "remote-session" && encodedSessionId) {
        const remoteSessionId = decodeURIComponent(encodedSessionId);
        const transcript = await remoteAgentSessionOpen(
          nodeId,
          projectId,
          project.title,
          remoteSessionId,
        );
        const localProjectId = currentProject?.id ?? "default";
        const existing = allSessionsRef.current.find((session) => (
          session.projectId === localProjectId
          && session.remoteAgent?.nodeId === nodeId
          && session.remoteAgent.projectId === projectId
          && session.remoteAgent.sessionId === remoteSessionId
        ));
        const local = existing ?? makeSession(localProjectId);
        const turns = turnsFromRemoteTranscript(transcript);
        upsertSession({
          ...local,
          projectId: localProjectId,
          title: transcript.title || local.title,
          model: transcript.model ?? null,
          remoteAgent: {
            nodeId: transcript.nodeId,
            nodeName: transcript.nodeName,
            projectId: transcript.projectId,
            projectName: transcript.projectName,
            sessionId: transcript.sessionId,
          },
          turns,
          turnsLoaded: true,
          turnsPartial: transcript.hasMore,
          turnCount: turns.length,
          loadedTurnStartIndex: 0,
          questionCountBeforeLoadedTurns: 0,
          partialBaseTurnIds: undefined,
          updatedAt: Date.now(),
        });
        return;
      }
      if (kind === "remote-new") {
        const remote = await remoteAgentSessionCreate(nodeId, projectId, project.title);
        const local = createSession();
        updateSession(local.id, (session) => ({
          ...session,
          title: remote.title || session.title,
          model: remote.model ?? null,
          remoteAgent: {
            nodeId: remote.nodeId,
            nodeName: remote.nodeName,
            projectId: remote.projectId,
            projectName: remote.projectName,
            sessionId: remote.sessionId,
          },
          updatedAt: Date.now(),
        }));
      }
    } catch (error) {
      setError(String(error));
    } finally {
      setAgentTargetBusy(false);
    }
  }, [
    agentWorkspaces,
    allSessionsRef,
    createSession,
    currentAgentTargetValue,
    currentProject?.id,
    setError,
    updateSession,
    upsertSession,
  ]);

  const selectSidebarWorkspace = useCallback(async (nodeId: string | null) => {
    setSidebarWorkspaceNodeId(nodeId);
    if (nodeId) {
      await loadAgentTargets();
      return;
    }
    const remembered = lastLocalSessionIdRef.current
      ? allSessionsRef.current.find((session) => (
          session.id === lastLocalSessionIdRef.current && !session.remoteAgent
        ))
      : null;
    const local = remembered ?? allSessionsRef.current
      .filter((session) => !session.remoteAgent)
      .sort((left, right) => right.updatedAt - left.updatedAt)[0];
    if (!local) {
      setCurrentId(newSession());
      return;
    }
    if (local.projectId !== currentProject?.id) {
      try {
        await switchProject(local.projectId);
      } catch {
        return;
      }
    }
    setCurrentId(local.id);
  }, [
    allSessionsRef,
    currentProject?.id,
    loadAgentTargets,
    newSession,
    setCurrentId,
    switchProject,
  ]);

  const openWorkTaskSession = useCallback((task: WorkTask) => {
    if (!currentProject) return;
    if (!task.sessionId) return;
    setCurrentId(task.sessionId);
    if (!allSessions.some((session) => session.id === task.sessionId)) {
      restoreSession({
        id: task.sessionId,
        projectId: currentProject.id,
        title: task.title,
        ownerKind: "work_task",
        turns: [],
        draft: "",
        draftAttachments: [],
        pinned: false,
        createdAt: task.createdAt,
        updatedAt: task.updatedAt,
      });
    }
    setTab("chat");
  }, [currentProject, restoreSession, setCurrentId, setTab]);

  /**
   * Bring a scheduled task's conversation into view. A fixed-session target is
   * an ordinary chat already in the sidebar; a reserved or per-delivery one
   * exists only as the work task's transcript, so it is restored the way the
   * task board restores a card's session.
   */
  const openScheduledSession = useCallback((sessionId: string, title: string) => {
    if (!currentProject) return;
    setCurrentId(sessionId);
    if (!allSessions.some((session) => session.id === sessionId)) {
      const now = Date.now();
      restoreSession({
        id: sessionId,
        projectId: currentProject.id,
        title,
        ownerKind: "work_task",
        turns: [],
        draft: "",
        draftAttachments: [],
        pinned: false,
        createdAt: now,
        updatedAt: now,
      });
    }
    setTab("chat");
  }, [allSessions, currentProject, restoreSession, setCurrentId, setTab]);

  /**
   * Open a research team role's resident conversation as an ordinary chat on
   * the role's model, so the user can talk to that member directly. Its
   * background tasks' turns are in the same conversation.
   */
  const openTeamSession = useCallback((role: TeamRoleView) => {
    if (!currentProject || !role.session) return;
    const sessionId = role.session;
    setCurrentId(sessionId);
    if (!allSessions.some((session) => session.id === sessionId)) {
      const now = Date.now();
      restoreSession({
        id: sessionId,
        projectId: currentProject.id,
        title: tr(language, `团队 · ${roleLabel(role.role, language)}`, `Team · ${roleLabel(role.role, language)}`, `Equipo · ${roleLabel(role.role, language)}`),
        model: role.model,
        turns: [],
        draft: "",
        draftAttachments: [],
        pinned: false,
        createdAt: now,
        updatedAt: now,
      });
    }
    setTab("chat");
  }, [allSessions, currentProject, language, restoreSession, setCurrentId, setTab]);

  /**
   * Open the conversation that started a multi-machine batch. It is normally
   * an ordinary chat already in the sidebar; restore a stub if it is not.
   */
  const openClusterSession = useCallback((sessionId: string, title: string) => {
    if (!currentProject) return;
    setCurrentId(sessionId);
    if (!allSessions.some((session) => session.id === sessionId)) {
      const now = Date.now();
      restoreSession({
        id: sessionId,
        projectId: currentProject.id,
        title,
        turns: [],
        draft: "",
        draftAttachments: [],
        pinned: false,
        createdAt: now,
        updatedAt: now,
      });
    }
    setTab("chat");
  }, [allSessions, currentProject, restoreSession, setCurrentId, setTab]);

  /**
   * Bring the session the user just picked into view.
   *
   * From the standalone Chat tab that means switching to it. Embedded in
   * Typeset's AI rail it means doing nothing at all: that Chat is already the
   * visible surface, so switching tabs navigated the whole app away from the
   * document being written — clicking "new chat" in the writing assistant threw
   * the user out of Typeset.
   */
  const revealChatSurface = useCallback(() => {
    if (embedded || tab === "chat") return;
    setTab("chat");
  }, [embedded, setTab, tab]);

  const initializeGitWorkspace = useCallback(async () => {
    publishGitWorkspaceStatus(await gitInitialize());
  }, []);

  const switchGitBranch = useCallback(async (branch: string) => {
    publishGitWorkspaceStatus(await gitBranchSwitch(branch));
  }, []);

  const createGitBranch = useCallback(async (branch: string) => {
    publishGitWorkspaceStatus(await gitBranchCreate(branch));
  }, []);

  const selectRemoteProject = useCallback((nodeId: string, projectId: string) => (
    changeAgentTarget(remoteAgentHistoryTargetValue(nodeId, projectId))
  ), [changeAgentTarget]);

  const createRemoteChat = useCallback((nodeId: string, projectId: string) => (
    changeAgentTarget(remoteAgentNewTargetValue(nodeId, projectId))
  ), [changeAgentTarget]);

  const openRemoteChat = useCallback((nodeId: string, projectId: string, sessionId: string) => (
    changeAgentTarget(remoteAgentSessionTargetValue(nodeId, projectId, sessionId))
  ), [changeAgentTarget]);

  const addSideTask = useCallback(() => {
    if (!currentProject) return;
    sideTaskSequenceRef.current += 1;
    const sideTaskNumber = sideTaskSequenceRef.current;
    const sideTask: SidePanelTab = {
      kind: "task",
      id: makeId("side-task-tab"),
      projectId: currentProject.id,
      title: tr(language, `侧边任务 ${sideTaskNumber}`, `Side task ${sideTaskNumber}`, `Tarea lateral ${sideTaskNumber}`),
      handoff: null,
    };
    setSideTaskTabs((current) => [...current, sideTask]);
    setActiveSideTaskId(sideTask.id);
    setSideTaskPaneOpen(true);
  }, [currentProject, language]);

  const openAgentList = useCallback(() => {
    if (!currentProject || !currentId) return;
    const id = `agent-list:${currentId}`;
    setSideTaskTabs(current => current.some(task => task.id === id) ? current : [...current, {
      kind: "agents", id, projectId: currentProject.id, rootSessionId: currentId,
      title: tr(language, "子智能体", "Agents", "Agentes"), handoff: null,
    }]);
    setActiveSideTaskId(id);
    setSideTaskPaneOpen(true);
  }, [currentProject, currentId, language]);

  const openAgentTask = useCallback((agent: AgentTaskCard) => {
    if (!currentProject || agent.rootSessionId !== currentId || (agent.projectId && agent.projectId !== currentProject.id)) return;
    const id = `agent-task:${agent.sessionId}`;
    setSideTaskTabs(current => current.some(tab => tab.id === id) ? current : [...current, {
      kind: "agent", id, projectId: currentProject.id, title: agentTaskDisplayName(agent, language), handoff: null,
      rootSessionId: currentId, childSessionId: agent.sessionId,
    }]);
    setActiveSideTaskId(id);
    setSideTaskPaneOpen(true);
  }, [currentProject, currentId, language]);

  const addCodeReview = useCallback(() => {
    if (!currentProject) return;
    const existing = sideTaskTabs.find((tab) => tab.kind === "review");
    if (existing) {
      setActiveSideTaskId(existing.id);
      setSideTaskPaneOpen(true);
      return;
    }
    const tab: SidePanelTab = {
      kind: "review",
      id: makeId("side-review-tab"),
      projectId: currentProject.id,
      title: "Review",
      handoff: null,
    };
    setSideTaskTabs((current) => [...current, tab]);
    setActiveSideTaskId(tab.id);
    setSideTaskPaneOpen(true);
  }, [currentProject, sideTaskTabs]);

  const addImageWorkflow = useCallback(() => {
    if (!currentProject) return;
    const existing = sideTaskTabs.find((tab) => tab.kind === "image-workflow");
    if (existing) {
      setActiveSideTaskId(existing.id);
      setSideTaskPaneOpen(true);
      return;
    }
    const tab: SidePanelTab = {
      kind: "image-workflow",
      id: makeId("side-image-workflow-tab"),
      projectId: currentProject.id,
      title: tr(language, "图片工作流", "Image workflow", "Flujo de imágenes"),
      handoff: null,
    };
    setSideTaskTabs((current) => [...current, tab]);
    setActiveSideTaskId(tab.id);
    setSideTaskPaneOpen(true);
  }, [currentProject, language, sideTaskTabs]);

  /** Patents & copyright progress: one tab per conversation, re-focused when it exists. */
  const addIpWorkspace = useCallback(() => {
    if (!currentProject) return;
    const existing = sideTaskTabs.find((tab) => tab.kind === "ip");
    if (existing) {
      setActiveSideTaskId(existing.id);
      setSideTaskPaneOpen(true);
      return;
    }
    const tab: SidePanelTab = {
      kind: "ip",
      id: makeId("side-ip-tab"),
      projectId: currentProject.id,
      title: officialPluginName("ip", language),
      handoff: null,
    };
    setSideTaskTabs((current) => [...current, tab]);
    setActiveSideTaskId(tab.id);
    setSideTaskPaneOpen(true);
  }, [currentProject, language, sideTaskTabs]);

  const openIndependentReview = useCallback(() => {
    if (!currentProject || !independentReview) return;
    const existing = sideTaskTabs.find((tab) => tab.kind === "reviewer");
    if (existing) {
      setActiveSideTaskId(existing.id);
      setSideTaskPaneOpen(true);
      return;
    }
    const tab: SidePanelTab = {
      kind: "reviewer",
      id: makeId("side-reviewer-tab"),
      projectId: currentProject.id,
      title: tr(language, "独立 Reviewer", "Independent Reviewer", "Revisor independiente"),
      handoff: null,
    };
    setSideTaskTabs((current) => [...current, tab]);
    setActiveSideTaskId(tab.id);
    setSideTaskPaneOpen(true);
  }, [currentProject, independentReview, language, sideTaskTabs]);

  /** Open (or re-focus) a file as a reading tab in the side panel. */
  const openSideFile = useCallback((path: string) => {
    if (!currentProject) return;
    const existing = sideTaskTabs.find((tab) => tab.kind === "file" && tab.path === path);
    if (existing) {
      setActiveSideTaskId(existing.id);
      setSideTaskPaneOpen(true);
      return;
    }
    const fileTab: SidePanelTab = {
      kind: "file",
      id: makeId("side-file-tab"),
      projectId: currentProject.id,
      path,
      title: sideFileTitle(path),
      handoff: null,
    };
    setSideTaskTabs((current) => [...current, fileTab]);
    setActiveSideTaskId(fileTab.id);
    setSideTaskPaneOpen(true);
  }, [currentProject, sideTaskTabs]);

  /** Open a cited PDF at its source page and refresh its evidence overlay. */
  const openSideEvidence = useCallback((evidence: SidePanelEvidenceTarget) => {
    if (!currentProject) return;
    const existing = sideTaskTabs.find(
      (tab) => tab.kind === "file" && tab.path === evidence.path,
    );
    if (existing) {
      setSideTaskTabs((current) => current.map((tab) =>
        tab.id === existing.id && tab.kind === "file"
          ? { ...tab, evidence }
          : tab
      ));
      setActiveSideTaskId(existing.id);
      setSideTaskPaneOpen(true);
      return;
    }
    const fileTab: SidePanelTab = {
      kind: "file",
      id: makeId("side-file-tab"),
      projectId: currentProject.id,
      path: evidence.path,
      title: sideFileTitle(evidence.path),
      handoff: null,
      evidence,
    };
    setSideTaskTabs((current) => [...current, fileTab]);
    setActiveSideTaskId(fileTab.id);
    setSideTaskPaneOpen(true);
  }, [currentProject, sideTaskTabs]);

  const pickSideFile = useCallback(async () => {
    if (!isTauri()) return;
    try {
      const selected = await openFileDialog({
        multiple: false,
        directory: false,
        defaultPath: currentProject?.path ?? undefined,
      });
      if (typeof selected === "string") openSideFile(selected);
    } catch (pickError) {
      setError(String(pickError));
    }
  }, [currentProject?.path, openSideFile, setError]);

  const openPluginPanel = useCallback((panel: ActiveUiPanel) => {
    if (!currentProject || !pluginProjectPath) return;
    const id = uiPanelKey(panel);
    setSideTaskTabs((current) => current.some((item) => item.id === id) ? current : [...current, {
      kind: "plugin", id, projectId: currentProject.id, title: uiText(panel.title, language),
      handoff: null, pluginName: panel.pluginName, panelId: panel.id,
    }]);
    setActiveSideTaskId(id);
    setSideTaskPaneOpen(true);
  }, [currentProject, pluginProjectPath, language]);

  const closeSideTask = useCallback((taskId: string) => {
    const closingTask = sideTaskTabs.find((task) => task.id === taskId);
    if (closingTask?.kind === "task") clearStoredSideTaskState(closingTask.projectId, closingTask.id);
    setSideTaskTabs((current) => {
      const closingIndex = current.findIndex((task) => task.id === taskId);
      const next = current.filter((task) => task.id !== taskId);
      if (activeSideTaskId === taskId) {
        const replacement = next[Math.min(Math.max(closingIndex, 0), next.length - 1)];
        setActiveSideTaskId(replacement?.id ?? null);
        if (!replacement) setSideTaskPaneOpen(false);
      }
      return next;
    });
  }, [activeSideTaskId, sideTaskTabs]);

  const updateSideTaskMetadata = useCallback((taskId: string, metadata: SidePanelMetadata) => {
    setSideTaskTabs((current) => {
      const target = current.find((task) => task.id === taskId);
      if (!target || (target.title === metadata.title && target.handoff === metadata.handoff)) return current;
      return current.map((task) => {
        if (task.id !== taskId || (task.kind !== "task" && task.kind !== "file")) return task;
        return { ...task, ...metadata };
      });
    });
  }, []);

  // Drag the divider between the main chat and the side panel. The width lands
  // on `.chat-root` as a CSS variable and is remembered across sessions.
  const startSidePanelResize = useCallback((event: ReactPointerEvent<HTMLDivElement>) => {
    event.preventDefault();
    const pointerId = event.pointerId;
    const handle = event.currentTarget;
    handle.setPointerCapture?.(pointerId);
    const slot = sideSlotRef.current;
    const main = chatMainRef.current;
    const slotRight = slot?.getBoundingClientRect().right ?? window.innerWidth;
    const shared = main && slot
      ? slotRight - main.getBoundingClientRect().left
      : window.innerWidth;
    const onMove = (moveEvent: PointerEvent) => {
      const next = Math.round(slotRight - moveEvent.clientX);
      setSidePanelWidth(clampSidePanelWidth(next, shared));
    };
    const onUp = () => {
      handle.releasePointerCapture?.(pointerId);
      handle.removeEventListener("pointermove", onMove);
      handle.removeEventListener("pointerup", onUp);
      handle.removeEventListener("pointercancel", onUp);
      document.body.classList.remove("somniq-resizing-col");
    };
    document.body.classList.add("somniq-resizing-col");
    handle.addEventListener("pointermove", onMove);
    handle.addEventListener("pointerup", onUp);
    handle.addEventListener("pointercancel", onUp);
  }, []);

  // Track the width the conversation and the side panel share (the main
  // column plus the open panel), so the applied width follows window resizes,
  // session-list drags and sidebar collapse alike.
  const sidePanelVisible = sideTaskPaneOpen && tab === "chat";
  useEffect(() => {
    const main = chatMainRef.current;
    if (!main) return;
    const measure = () => {
      const slot = sideSlotRef.current;
      const slotWidth = sidePanelVisible && slot && !slot.hidden ? slot.getBoundingClientRect().width : 0;
      const shared = Math.round(main.getBoundingClientRect().width + slotWidth);
      if (shared > 0) setSidePanelSharedWidth((current) => (current === shared ? current : shared));
    };
    measure();
    if (typeof ResizeObserver === "undefined") {
      window.addEventListener("resize", measure);
      return () => window.removeEventListener("resize", measure);
    }
    const observer = new ResizeObserver(measure);
    observer.observe(main);
    if (sideSlotRef.current) observer.observe(sideSlotRef.current);
    return () => observer.disconnect();
  }, [sidePanelVisible]);
  const appliedSidePanelWidth = sidePanelWidth === null || sidePanelSharedWidth === null
    ? sidePanelWidth
    : clampSidePanelWidth(sidePanelWidth, sidePanelSharedWidth);

  useEffect(() => {
    if (sidePanelWidth === null) return;
    try {
      window.localStorage?.setItem(SIDE_PANEL_WIDTH_KEY, String(sidePanelWidth));
    } catch {
      // Resizing remains available when local storage cannot be written.
    }
  }, [sidePanelWidth]);

  // File links rendered deep inside the thread (tool cards, markdown links) ask
  // for the side panel through the store rather than prop-drilling a callback.
  useEffect(() => {
    if (!pendingSidePanelFilePath) return;
    openSideFile(pendingSidePanelFilePath);
    setPendingSidePanelFilePath(null);
  }, [openSideFile, pendingSidePanelFilePath, setPendingSidePanelFilePath]);

  useEffect(() => {
    if (!pendingSidePanelEvidence) return;
    openSideEvidence(pendingSidePanelEvidence);
    setPendingSidePanelEvidence(null);
  }, [openSideEvidence, pendingSidePanelEvidence, setPendingSidePanelEvidence]);

  const currentProjectId = currentProject?.id ?? null;
  const sidePanelStorageKey = currentProjectId && currentId
    ? sidePanelStateKey(currentProjectId, currentId)
    : null;

  useEffect(() => {
    setHydratedSidePanelKey(null);
    if (!sidePanelStorageKey || !currentProjectId) {
      sideTaskSequenceRef.current = 0;
      setSideTaskTabs([]);
      setActiveSideTaskId(null);
      setSideTaskPaneOpen(false);
      return;
    }
    const restored = readStoredSidePanelState(sidePanelStorageKey, currentProjectId, currentId);
    sideTaskSequenceRef.current = restored.sequence;
    setSideTaskTabs(restored.tabs);
    setActiveSideTaskId(restored.activeId);
    setSideTaskPaneOpen(restored.open);
    setHydratedSidePanelKey(sidePanelStorageKey);
  }, [currentProjectId, currentId, sidePanelStorageKey]);

  // Disabled/removed packages release their UI contribution. Keep state files
  // so re-enabling the package can restore the user's session checklist.
  useEffect(() => {
    if (!pluginPanels.loaded || pluginPanels.error || hydratedSidePanelKey !== sidePanelStorageKey) return;
    const allowed = new Set(pluginPanels.panels.map(uiPanelKey));
    const next = sideTaskTabs.filter((item) => item.kind !== "plugin" || allowed.has(item.id));
    if (next.length === sideTaskTabs.length) return;
    setSideTaskTabs(next);
    if (!next.some((item) => item.id === activeSideTaskId)) {
      setActiveSideTaskId(next.at(-1)?.id ?? null);
      if (next.length === 0) setSideTaskPaneOpen(false);
    }
  }, [pluginPanels.loaded, pluginPanels.error, pluginPanels.panels, hydratedSidePanelKey, sidePanelStorageKey, sideTaskTabs, activeSideTaskId]);

  useEffect(() => {
    if (!sidePanelStorageKey || hydratedSidePanelKey !== sidePanelStorageKey) return;
    const value: StoredSidePanelState = {
      tabs: sideTaskTabs,
      activeId: activeSideTaskId,
      open: sideTaskPaneOpen,
      sequence: sideTaskSequenceRef.current,
    };
    try {
      window.localStorage?.setItem(sidePanelStorageKey, JSON.stringify(value));
    } catch {
      // The side panel still works when storage is unavailable or at quota.
    }
  }, [activeSideTaskId, hydratedSidePanelKey, sidePanelStorageKey, sideTaskPaneOpen, sideTaskTabs]);

  useEffect(() => {
    if (!sessionCtl.sidebarOpen) return;
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") sessionCtl.setSidebarOpen(false);
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => window.removeEventListener("keydown", closeOnEscape);
  }, [sessionCtl.sidebarOpen, sessionCtl.setSidebarOpen]);

  useEffect(() => {
    document.body.classList.toggle("somniq-chat-sidebar-open", sessionCtl.sidebarOpen);
    return () => document.body.classList.remove("somniq-chat-sidebar-open");
  }, [sessionCtl.sidebarOpen]);

  useEffect(() => {
    const toggleSideTask = (event: KeyboardEvent) => {
      if (!primaryModifier(event) || !event.altKey || event.key.toLowerCase() !== "b") return;
      event.preventDefault();
      if (sideTaskPaneOpen) {
        setSideTaskPaneOpen(false);
        return;
      }
      const latestSideTask = sideTaskTabs[sideTaskTabs.length - 1];
      if (latestSideTask) {
        setActiveSideTaskId((current) => current ?? latestSideTask.id);
        setSideTaskPaneOpen(true);
      } else {
        addSideTask();
      }
    };
    window.addEventListener("keydown", toggleSideTask);
    return () => window.removeEventListener("keydown", toggleSideTask);
  }, [addSideTask, sideTaskPaneOpen, sideTaskTabs]);

  const ipOff = useStore((state) => officialPluginEnabled(state.officialPlugins, "ip") === false);
  const starters = useMemo(() => chatStarters(language, ipOff), [language, ipOff]);
  // A conversation that starts building a patent or software copyright brings
  // the progress tab up once; closing it is respected for that conversation.
  const ipActive = useMemo(() => !ipOff && ipActivityInTurns(currentSession?.turns ?? []), [ipOff, currentSession?.turns]);
  useEffect(() => {
    if (!ipActive || embedded || !currentId || !sidePanelStorageKey || hydratedSidePanelKey !== sidePanelStorageKey) return;
    const key = `${IP_PANEL_SHOWN_KEY}:${currentId}`;
    try {
      if (window.localStorage?.getItem(key)) return;
      window.localStorage?.setItem(key, "1");
    } catch {
      return;
    }
    if (!sideTaskTabs.some((tab) => tab.kind === "ip")) addIpWorkspace();
  }, [ipActive, embedded, currentId, sidePanelStorageKey, hydratedSidePanelKey, sideTaskTabs, addIpWorkspace]);
  const welcomeCopy = tr(language, {
      title: <>梦中<span className="chat-welcome-highlight chat-welcome-highlight-cyan">求索</span>，醒时<span className="chat-welcome-highlight chat-welcome-highlight-purple">有获</span></>,
      description: "SomniQ 在后台持续推理、检索、分析与生成，把问题推进成答案。",
    }, {
      title: <>Seek in <span className="chat-welcome-highlight chat-welcome-highlight-cyan">Dreams</span>, harvest on <span className="chat-welcome-highlight chat-welcome-highlight-purple">waking</span></>,
      description: "SomniQ keeps reasoning, searching, analyzing, and generating in the background—turning questions into progress.",
    }, {
      title: <>Busca en <span className="chat-welcome-highlight chat-welcome-highlight-cyan">sueños</span>, cosecha al <span className="chat-welcome-highlight chat-welcome-highlight-purple">despertar</span></>,
      description: "SomniQ sigue razonando, buscando, analizando y generando en segundo plano, convirtiendo preguntas en avances.",
    });
  const [loadingOmittedTurns, setLoadingOmittedTurns] = useState<Set<string>>(() => new Set());
  const loadingOmittedTurnKeysRef = useRef<Set<string>>(new Set());
  const [loadingEarlierSessions, setLoadingEarlierSessions] = useState<Set<string>>(() => new Set());
  const loadingEarlierSessionsRef = useRef<Set<string>>(new Set());

  const turns = currentSession?.turns ?? [];
  const [persistedTodos, setPersistedTodos] = useState<Record<string, ChatTodoItem[]>>({});
  const workflowSession = Boolean(
    currentSession?.ownerKind === "review_workflow"
    || currentSession?.workflowContextKey?.startsWith("review-workflow:"),
  );
  const workTaskSession = Boolean(
    (currentSession ?? allSessions.find((session) => session.id === currentId))?.ownerKind === "work_task",
  );
  const [currentWorkTask, setCurrentWorkTask] = useState<WorkTask | null>(null);
  useEffect(() => {
    if (!isTauri() || !workTaskSession || !currentProject) {
      setCurrentWorkTask(null);
      return;
    }
    let active = true;
    const refresh = async () => {
      try {
        const tasks = await workTaskList();
        if (active) setCurrentWorkTask(tasks.find((task) => task.sessionId === currentId) ?? null);
      } catch {
        // The transcript remains readable if the board store is temporarily
        // unavailable; the next task event or fallback poll retries it.
      }
    };
    void refresh();
    const timer = window.setInterval(() => void refresh(), 3_000);
    const unlisten = onWorkTaskChanged((event) => {
      if (event.projectId === currentProject.id) void refresh();
    });
    return () => {
      active = false;
      window.clearInterval(timer);
      void unlisten.then((stop) => stop());
    };
  }, [currentId, currentProject, workTaskSession]);
  const { editingTurnId, focusComposer, setEditingTurnId } = composer;
  const { status, activeModel } = run;
  // Remote phone turns are rendered from the encrypted bridge rather than the
  // local stream hook. Read only the bridge's live buffer here: persisted turn
  // flags cannot prove that a transport is still active after a crash.
  const currentChatBusy = run.currentChatBusy || isRemoteSessionStreaming(currentId);
  const agentTasks = useAgentTasks(currentSession?.id ?? "", currentSession?.projectId, currentChatBusy, Boolean(currentSession && !currentSession.remoteAgent && isTauri()));
  const agentNavigation = useMemo(() => ({
    rootSessionId: currentId, agents: agentTasks.agents, language,
    onOpenList: openAgentList, onOpenTask: openAgentTask,
  }), [currentId, agentTasks.agents, language, openAgentList, openAgentTask]);
  const resumeAgentTask = useCallback((target: string) => {
    const session = currentSessionRef.current;
    if (!session || currentChatBusy) return;
    const lock = run.acquireSendLock(session.id);
    if (lock == null) return;
    void run.beginRun(session, session.turns,
      tr(language, `继续子任务 ${target}，在原有子会话中续派；先核对已完成结果和检查点，不重复交付，也不要重放状态不明的外部操作。`, `Continue subtask ${target} in its original child session. Check completed results and checkpoints first; do not redeliver work or replay external operations whose outcome is unclear.`, `Continúa la subtarea ${target} en su sesión original. Revisa primero los resultados completados y los puntos de control; no vuelvas a entregar resultados ya consumidos ni repitas operaciones externas de estado incierto.`), [])
      .finally(() => run.releaseSendLock(session.id, lock));
  }, [currentSessionRef, currentChatBusy, language, run.acquireSendLock, run.beginRun, run.releaseSendLock]);
  const { pendingCommandSelection, setPendingCommandSelection } = commands;

  const turnTodos = useMemo(() => latestTodoSnapshotFromTurns(turns), [turns]);
  useEffect(() => {
    if (!isTauri() || !currentSession || currentSession.remoteAgent) return;
    let active = true;
    void chatTasksGet(currentSession.id, currentSession.projectId)
      .then((todos) => {
        if (active) {
          setPersistedTodos((current) => ({ ...current, [currentSession.id]: todos }));
        }
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [currentSession?.id, currentSession?.remoteAgent]);
  const workflowTodos = turnTodos ?? persistedTodos[currentId] ?? [];
  // What plugin pages with `chat.session` see of the primary conversation.
  const lastReply = useMemo(() => {
    for (let index = turns.length - 1; index >= 0; index--) {
      const turn = turns[index];
      if (turn.role === "assistant" && !turn.streaming && !turn.error) {
        const reply = finalReplyFromTurn(turn) || textFromTurn(turn);
        // The end of a long answer is its conclusion.
        return reply.length > MAX_SESSION_REPLY_CHARS ? `…${reply.slice(-MAX_SESSION_REPLY_CHARS)}` : reply;
      }
    }
    return "";
  }, [turns]);
  // In computer-use mode replies and plans can repeat what was on screen,
  // which the user let only the chat's own model see: pages get neither.
  const computerUseOn = computerUse.enabled;
  useEffect(() => {
    if (embedded) return;
    publishChatSession(currentSession && !currentSession.remoteAgent ? {
      id: currentSession.id,
      title: currentSession.title,
      projectPath: pluginProjectPath ?? null,
      running: currentChatBusy,
      plan: computerUseOn ? [] : workflowTodos.slice(0, MAX_SESSION_PLAN_STEPS).map((todo) => ({ content: todo.content.slice(0, 240), status: todo.status })),
      lastReply: computerUseOn ? "" : lastReply,
      turns: currentSession.turnCount ?? turns.length,
    } : null);
  }, [embedded, currentSession?.id, currentSession?.title, currentSession?.remoteAgent, currentSession?.turnCount, pluginProjectPath, currentChatBusy, workflowTodos, lastReply, turns.length, computerUseOn]);
  // A plugin page's question becomes a turn in the primary Chat (see pluginChatBridge).
  const askFromPlugin = run.askFromPlugin;
  useEffect(() => {
    if (embedded) return;
    return registerPluginAskHandler((request) => {
      if (!currentSessionRef.current) {
        return Promise.reject(new Error("No conversation is open to ask"));
      }
      if (!pluginProjectPath || !samePluginProject(request.projectPath, pluginProjectPath)) {
        return Promise.reject(new Error("The open conversation belongs to another project"));
      }
      // Its reply would come back to the page.
      if (computerUseOn) {
        return Promise.reject(new Error("The open conversation is in computer-use mode"));
      }
      return askFromPlugin(request);
    });
  }, [embedded, askFromPlugin, pluginProjectPath, currentSessionRef, computerUseOn]);
  const workflowFileChanges = useMemo(
    () => latestFileChangesFromTurns(turns, currentProject?.path),
    [currentProject?.path, turns],
  );
  // A file already open as a side-panel reading tab (a compiled PDF, most
  // commonly) doesn't otherwise notice the agent regenerated it mid-turn —
  // the tab keeps rendering whatever it first loaded. Bump a per-tab
  // remount generation once the turn that touched it finishes, rather than
  // on every intermediate change, so a compile/fix/recompile loop within one
  // turn doesn't remount the viewer repeatedly.
  const [sideFileReloadGenerations, setSideFileReloadGenerations] = useState<Record<string, number>>({});
  const wasChatBusyRef = useRef(currentChatBusy);
  useEffect(() => {
    const wasBusy = wasChatBusyRef.current;
    wasChatBusyRef.current = currentChatBusy;
    if (wasBusy && !currentChatBusy) void projectBrief.refresh();
    if (!wasBusy || currentChatBusy || workflowFileChanges.length === 0) return;
    setSideFileReloadGenerations((current) => {
      let changed = false;
      const next = { ...current };
      for (const tab of sideTaskTabs) {
        if (tab.kind !== "file") continue;
        const touched = workflowFileChanges.some((change) => fileChangePathMatches(change.path, tab.path, currentProject?.path));
        if (!touched) continue;
        next[tab.id] = (next[tab.id] ?? 0) + 1;
        changed = true;
      }
      return changed ? next : current;
    });
  }, [currentChatBusy, currentProject?.path, projectBrief.refresh, sideTaskTabs, workflowFileChanges]);

  const workflowFileChangeSummary = useMemo(
    () => fileChangeSummaryFromTurns(turns),
    [turns],
  );

  const navigationCopy = tr(language, {
      label: "侧栏导航",
      add: "新增侧栏标签",
      addTask: "新建侧边任务",
      addTaskHint: "继承项目上下文的只读旁路对话",
      addReview: "查看代码修改",
      addReviewHint: "在侧栏查看当前工作树和分支 diff",
      addImage: "打开图片工作流",
      addImageHint: "在侧栏组织图片生成与编辑节点",
      addFile: "打开文件…",
      addFileHint: "在侧栏阅读 PDF、Markdown、代码等",
      close: "关闭侧栏标签",
      toggle: "显示或隐藏侧栏",
      handoff: "发送到主任务",
      resize: "调整侧栏宽度",
    }, {
      label: "Side panel navigation",
      add: "Add side panel tab",
      addTask: "New side task",
      addTaskHint: "Read-only detour that inherits project context",
      addReview: "Review changes",
      addReviewHint: "Inspect the current worktree and branch diff",
      addImage: "Open image workflow",
      addImageHint: "Organize image generation and editing nodes",
      addFile: "Open file…",
      addFileHint: "Read PDFs, markdown, and code beside the chat",
      close: "Close side panel tab",
      toggle: "Show or hide side panel",
      handoff: "Send to main task",
      resize: "Resize side panel",
    }, {
      label: "Navegación del panel lateral",
      add: "Añadir pestaña al panel lateral",
      addTask: "Nueva tarea lateral",
      addTaskHint: "Desvío de solo lectura que hereda el contexto del proyecto",
      addReview: "Revisar cambios",
      addReviewHint: "Inspecciona el árbol de trabajo actual y el diff de la rama",
      addImage: "Abrir flujo de imágenes",
      addImageHint: "Organiza nodos de generación y edición de imágenes",
      addFile: "Abrir archivo…",
      addFileHint: "Lee PDF, Markdown y código junto al chat",
      close: "Cerrar pestaña del panel lateral",
      toggle: "Mostrar u ocultar el panel lateral",
      handoff: "Enviar a la tarea principal",
      resize: "Cambiar el ancho del panel lateral",
    });
  const navigationTabs = useMemo<ChatNavigationTab[]>(() => (
    sideTaskTabs.map((sideTask) => {
      const agent = sideTask.kind === "agent" ? agentTasks.agents.find(item => item.sessionId === sideTask.childSessionId) : undefined;
      const contribution = sideTask.kind === "plugin" ? pluginPanels.panels.find((panel) => uiPanelKey(panel) === sideTask.id) : undefined;
      const title = contribution ? uiText(contribution.title, language) : sideTask.kind === "agents" ? (tr(language, "子智能体", "Agents", "Agentes"))
        : agent ? agentTaskDisplayName(agent, language) : sideTask.title;
      return {
        id: sideTask.id,
        label: title,
        icon: sideTask.kind === "agent"
          ? <AgentTaskIdentity agent={agent ?? { sessionId: sideTask.childSessionId, status: { state: "pending_init" } }} size={18} showStatus={Boolean(agent)} />
          : sideTask.kind === "plugin" && contribution ? <PluginPanelIcon panel={contribution} size={13} />
          : <SvgIcon name={
            sideTask.kind === "file" ? "document"
              : sideTask.kind === "agents" ? "branch"
                : sideTask.kind === "reviewer" || sideTask.kind === "review" ? "target"
                  : sideTask.kind === "image-workflow" ? "graph" : sideTask.kind === "ip" ? "shieldCheck" : sideTask.kind === "plugin" ? "grid" : "sparkle"
          } size={13} />,
        title: sideTask.kind === "file" ? sideTask.path : agent ? `${title} · ${agent.path}` : title,
        closable: true,
        closeLabel: `${navigationCopy.close}: ${title}`,
      };
    })
  ), [navigationCopy.close, sideTaskTabs, agentTasks.agents, language, pluginPanels.panels]);
  const activeSideTask = sideTaskTabs.find((sideTask) => sideTask.id === activeSideTaskId);

  const sendHandoffToMain = useCallback((content: string) => {
    const session = currentSessionRef.current;
    if (!session) return;
    const nextDraft = session.draft.trim()
      ? `${session.draft.trim()}\n\n${content}`
      : content;
    setDraft(session.id, nextDraft);
    focusComposer();
  }, [focusComposer, setDraft]);

  // A queued message runs as the same ordinary user turn a direct send would.
  const dispatchQueued = useCallback(async (session: ChatSession, item: QueuedMessage) => {
    if (await commands.runSlashCommand(session, item.text, item.attachments)) return;
    await run.beginRun(session, session.turns, item.text, item.attachments);
  }, [commands.runSlashCommand, run.beginRun]);
  const statusReadyRef = useRef(Boolean(status?.ready));
  statusReadyRef.current = Boolean(status?.ready);
  const canRunQueued = useCallback((session: ChatSession, item: QueuedMessage) => (
    statusReadyRef.current
    || Boolean(session.remoteAgent)
    || (item.text.trim().startsWith("/") && item.attachments.length === 0)
  ), []);
  const messageQueue = useMessageQueue({
    allSessionsRef,
    runningSessionIds: run.runningSessionIds,
    runningSessionIdsRef: run.runningSessionIdsRef,
    sendLocks: run.sendLocks,
    acquireSendLock: run.acquireSendLock,
    releaseSendLock: run.releaseSendLock,
    canRun: canRunQueued,
    dispatch: dispatchQueued,
  });
  const currentQueue = (currentSession && messageQueue.queues[currentSession.id]) || NO_QUEUED_MESSAGES;
  const queuePaused = currentQueue.length > 0 && !currentChatBusy && queuePausedByTurns(turns);

  const send = async () => {
    if (!currentSession || (!composer.input.trim() && composer.attachments.length === 0)) return;
    if (currentSession.remoteAgent && composer.attachments.length > 0) {
      setError(tr(language, "远程 Agent 对话暂不支持附件；请先移除附件再发送。", "Remote agent chats don't support attachments yet. Remove them before sending.", "El chat con el agente remoto aún no admite adjuntos. Quítalos antes de enviar."));
      return;
    }
    // While this chat is still answering, line the message up instead of
    // dropping it; it goes out as soon as the current turn finishes.
    if (currentChatBusy || run.sendLocks.current.has(currentSession.id)) {
      if (editingTurnId) return;
      const sessionId = currentSession.id;
      messageQueue.enqueue(sessionId, composer.input, composer.attachments);
      updateSession(sessionId, (item) => ({ ...item, draft: "", draftAttachments: [] }));
      window.setTimeout(() => messageQueue.drain(sessionId), 0);
      return;
    }
    let sessionId = currentSession.id;
    let sendLock = run.acquireSendLock(sessionId);
    if (sendLock == null) return;
    try {
      if (!status?.ready && !currentSession.remoteAgent && (!composer.input.trim().startsWith("/") || composer.attachments.length > 0)) return;
      const session = materializeCurrentSession();
      if (!session) return;
      // The home draft is shared by every new chat. Once it becomes a real
      // session, keep its send lock on that session so another new chat can
      // send while this turn is still preparing or running.
      if (session.id !== sessionId) {
        const materializedLock = run.acquireSendLock(session.id);
        run.releaseSendLock(sessionId, sendLock);
        if (materializedLock == null) return;
        sessionId = session.id;
        sendLock = materializedLock;
      }
      if (await commands.runSlashCommand(session, composer.input, composer.attachments)) return;
      if (editingTurnId) {
        const index = session.turns.findIndex((turn) => turn.id === editingTurnId);
        const prefix = index >= 0 ? session.turns.slice(0, index) : session.turns;
        const editedUser = index >= 0 && session.turns[index]?.role === "user"
          ? session.turns[index]
          : undefined;
        await run.beginRun(
          session,
          prefix,
          composer.input,
          composer.attachments,
          true,
          undefined,
          editedUser,
        );
        return;
      }
      await run.beginRun(session, session.turns, composer.input, composer.attachments);
    } finally {
      run.releaseSendLock(sessionId, sendLock);
    }
  };

  // Pull a queued message back into the composer to change it before it goes.
  const editQueued = useCallback((id: string) => {
    const session = currentSessionRef.current;
    if (!session) return;
    const item = messageQueue.take(session.id, id);
    if (!item) return;
    updateSession(session.id, (current) => ({
      ...current,
      draft: current.draft.trim() ? `${current.draft.trim()}\n\n${item.text}` : item.text,
      draftAttachments: [...(current.draftAttachments ?? []), ...item.attachments],
    }));
    focusComposer();
  }, [currentSessionRef, focusComposer, messageQueue.take, updateSession]);
  const removeQueued = useCallback((id: string) => {
    const session = currentSessionRef.current;
    if (session) messageQueue.remove(session.id, id);
  }, [currentSessionRef, messageQueue.remove]);
  const resumeQueue = useCallback(() => {
    const session = currentSessionRef.current;
    if (session) messageQueue.resume(session.id);
  }, [currentSessionRef, messageQueue.resume]);

  // Keep the composer's submit prop stable while its latest implementation
  // continues to read the current stream/session state.
  const sendRef = useRef(send);
  sendRef.current = send;
  const submitComposer = useCallback(() => {
    void sendRef.current();
  }, []);

  const edit = useCallback((turn: ChatTurn) => {
    const session = currentSessionRef.current;
    if (!session || run.runningSessionIdsRef.current.has(session.id)) return;
    if (session.remoteAgent) {
      setError(tr(language, "远程 Agent 的历史轮次不能在本机重写；可以继续发送一条更正消息。", "Remote agent history can't be rewritten on this computer; send a correction as a new message.", "El historial del agente remoto no se puede reescribir localmente; envía la corrección como un mensaje nuevo."));
      return;
    }
    setDraft(session.id, textFromTurn(turn));
    updateSession(session.id, (item) => ({ ...item, draftAttachments: turn.attachments ?? [] }));
    setEditingTurnId(turn.id);
    focusComposer();
  }, [focusComposer, language, run.runningSessionIdsRef, setDraft, setEditingTurnId, setError, updateSession]);

  // A plugin panel's button or form: the text goes through the composer, so
  // what it asks for runs as an ordinary turn of the user's. `send` only sends
  // when the composer held nothing else; otherwise the user reviews and sends.
  const [panelSend, setPanelSend] = useState<{ sessionId: string; text: string } | null>(null);
  const runPanelPrompt = useCallback((prompt: string, sendNow: boolean) => {
    const session = currentSessionRef.current;
    if (!session || !prompt) return;
    const draft = session.draft.trim();
    setDraft(session.id, draft ? `${draft}\n\n${prompt}` : prompt);
    focusComposer();
    if (sendNow && !draft) setPanelSend({ sessionId: session.id, text: prompt });
  }, [currentSessionRef, focusComposer, setDraft]);
  useEffect(() => {
    if (!panelSend) return;
    setPanelSend(null);
    // Send only the text the click put there, in the conversation it was
    // clicked in. A busy chat queues it behind the running turn.
    if (currentSession?.id === panelSend.sessionId && composer.input === panelSend.text && composer.attachments.length === 0) void sendRef.current();
  }, [panelSend, currentSession?.id, composer.input, composer.attachments.length]);

  // The backend only accepts project-relative panel paths; the viewer reads absolute ones.
  const openPanelFile = useCallback((path: string) => {
    const root = currentProject?.path.replace(/[\\/]+$/, "");
    if (root) openSideFile(`${root}${root.includes("\\") ? "\\" : "/"}${root.includes("\\") ? path.replace(/\//g, "\\") : path}`);
  }, [currentProject?.path, openSideFile]);
  // A plugin page in the navigation rail hands its clicks here. Only the
  // primary Chat handles them, and only for the page's own project.
  useEffect(() => {
    if (embedded) return;
    const act = (event: Event) => {
      const action = (event as CustomEvent<PluginPageAction>).detail;
      if (action.type === "prompt") runPanelPrompt(action.text, action.send && Boolean(pluginProjectPath));
      else if (action.type === "open-file") openPanelFile(action.path);
    };
    window.addEventListener(PLUGIN_PAGE_ACTION_EVENT, act);
    return () => window.removeEventListener(PLUGIN_PAGE_ACTION_EVENT, act);
  }, [embedded, runPanelPrompt, openPanelFile, pluginProjectPath]);
  // The agent asked to show a panel (`PluginPanel open`): only from the
  // conversation the user is in, and only a panel of its project.
  useEffect(() => {
    if (embedded) return;
    const open = (event: Event) => {
      const asked = (event as CustomEvent<PluginPanelOpen>).detail;
      if (!asked || !pluginProjectPath || !samePluginProject(asked.projectPath, pluginProjectPath)) return;
      if (asked.sessionId && asked.sessionId !== currentSessionRef.current?.id) return;
      const sidebar = pluginPanels.panels.find((panel) => panel.pluginName === asked.pluginName && panel.id === asked.panelId);
      if (sidebar) {
        openPluginPanel(sidebar);
        setTab("chat");
        return;
      }
      const brief = briefGlances.panels.find((panel) => panel.pluginName === asked.pluginName && panel.id === asked.panelId);
      if (brief) {
        setSideTaskPaneOpen(false);
        projectBrief.setHidden(false);
        setTab("chat");
        return;
      }
      requestPluginPage(asked.pluginName, asked.panelId);
    };
    window.addEventListener(PLUGIN_PANEL_OPEN_EVENT, open);
    return () => window.removeEventListener(PLUGIN_PANEL_OPEN_EVENT, open);
  }, [embedded, pluginProjectPath, pluginPanels.panels, briefGlances.panels, openPluginPanel, projectBrief, setTab, currentSessionRef]);

  const startFromPrompt = useCallback((prompt: string) => {
    const session = currentSessionRef.current;
    if (!session) return;
    setDraft(session.id, prompt);
    focusComposer();
  }, [currentSessionRef, focusComposer, setDraft]);

  const openWorkflowFile = useOpenChatFile();

  const loadOmittedTurn = useCallback(async (turnIndex: number) => {
    const session = currentSessionRef.current;
    if (!session || !isTauri()) return;
    const key = `${session.id}:${turnIndex}`;
    if (loadingOmittedTurnKeysRef.current.has(key)) return;
    loadingOmittedTurnKeysRef.current.add(key);
    setLoadingOmittedTurns((current) => {
      if (current.has(key)) return current;
      const next = new Set(current);
      next.add(key);
      return next;
    });
    try {
      const raw = await chatUiTurnLoad<Partial<ChatTurn> & Record<string, unknown>>(session.id, turnIndex);
      hydrateOmittedTurn(session.id, turnIndex, migrateTurn(raw));
    } catch (error) {
      setError(tr(language, `加载已保存的回合失败：${String(error)}`, `Failed to load saved turn: ${String(error)}`, `No se pudo cargar el turno guardado: ${String(error)}`));
    } finally {
      loadingOmittedTurnKeysRef.current.delete(key);
      setLoadingOmittedTurns((current) => {
        const next = new Set(current);
        next.delete(key);
        return next;
      });
    }
  }, [hydrateOmittedTurn, language, setError]);

  const isOmittedTurnLoading = useCallback((turnIndex: number) => (
    loadingOmittedTurns.has(`${currentId}:${turnIndex}`)
  ), [currentId, loadingOmittedTurns]);

  const loadEarlierTurns = useCallback(async () => {
    const session = currentSessionRef.current;
    if (!session || !isTauri() || loadingEarlierSessionsRef.current.has(session.id)) return;
    const total = session.turnCount ?? session.turns.length;
    const loadedTurnStartIndex = session.loadedTurnStartIndex
      ?? Math.max(0, total - session.turns.length);
    if (!session.turnsPartial || loadedTurnStartIndex === 0) return;
    const startIndex = Math.max(0, loadedTurnStartIndex - CHAT_UI_EARLIER_TURN_BATCH_SIZE);
    loadingEarlierSessionsRef.current.add(session.id);
    setLoadingEarlierSessions((current) => new Set(current).add(session.id));
    try {
      const rawTurns = await Promise.all(
        Array.from(
          { length: loadedTurnStartIndex - startIndex },
          (_, offset) => chatUiTurnLoad<Partial<ChatTurn> & Record<string, unknown>>(
            session.id,
            startIndex + offset,
          ),
        ),
      );
      prependEarlierTurns(session.id, startIndex, rawTurns.map(migrateTurn));
    } catch (error) {
      setError(tr(language, `加载更早的消息失败：${String(error)}`, `Failed to load earlier messages: ${String(error)}`, `No se pudieron cargar los mensajes anteriores: ${String(error)}`));
    } finally {
      loadingEarlierSessionsRef.current.delete(session.id);
      setLoadingEarlierSessions((current) => {
        const next = new Set(current);
        next.delete(session.id);
        return next;
      });
    }
  }, [language, prependEarlierTurns, setError]);

  const updateComposerInput = useCallback((value: string) => {
    if (pendingCommandSelection) setPendingCommandSelection(null);
    const session = currentSessionRef.current;
    if (session) setDraft(session.id, value);
  }, [currentSessionRef, pendingCommandSelection, setDraft, setPendingCommandSelection]);

  const stopComposer = useCallback(() => {
    run.cancelSendLock(currentId);
    void run.stop(currentId);
  }, [currentId, run.cancelSendLock, run.stop]);

  const cancelEdit = useCallback(() => setEditingTurnId(null), [setEditingTurnId]);

  // A running background process is worth showing even before the first brief
  // exists — that is exactly when an unnoticed dev server is easiest to lose.
  // Context usage lives in the project summary rather than the window header.
  // The repository alone does not open it: the header's Git menu shows that.
  const sessionContextTracked = !(currentSession?.remoteAgent || workflowSession);
  const briefContextMax = sessionContextTracked && run.contextMax != null && run.contextMax > 0 ? run.contextMax : null;
  const projectBriefAvailable = projectBrief.brief !== null
    || briefContextMax !== null
    || background.processes.length > 0
    || agentTasks.agents.length > 0
    || Boolean(agentTasks.error)
    || imageAssistActivity !== null
    || briefGlances.panels.length > 0;
  const runningTaskCount = background.processes.length + agentTasks.agents.filter(isAgentTaskActive).length;
  const projectBriefVisible = tab === "chat"
    && !sideTaskPaneOpen
    && !projectBrief.hidden
    && projectBriefAvailable;

  // Per-chat controls (permission, computer use, Git, context). The main chat
  // shows them in the window header; an embedded chat has no header, so its
  // composer keeps them.
  const headerPortal = !embedded && tab === "chat" ? document.getElementById("app-chat-actions-portal") : null;
  const sessionPermission = currentSession?.remoteAgent || workflowSession ? null : run.permission;
  // Only a local chat the user drives: remote agents, workflows and work tasks
  // run elsewhere or unattended.
  const computerUseAvailable = !(currentSession?.remoteAgent || workflowSession || workTaskSession);
  const sessionGitWorkspace = !currentSession?.remoteAgent && currentProject ? projectBrief.repository : undefined;

  // With the side panel open, the header's last group (project summary, panel
  // toggle) spans exactly the panel's width, so everything before it — this
  // chat's controls, export and delete — stays above the main chat it acts on.
  // When that column is too narrow, the controls first drop their labels, and
  // if even that does not fit the header keeps its natural layout. Set on the
  // elements directly: it is re-measured on resize and must not re-render.
  const sidePanelShown = Boolean(headerPortal) && sideTaskPaneOpen && navigationTabs.length > 0;
  useLayoutEffect(() => {
    const slot = sideSlotRef.current;
    const tools = panelToolsRef.current;
    if (!tools) return;
    const row = tools.closest<HTMLElement>(".app-head-actions");
    const session = () => row?.querySelector<HTMLElement>(".chat-head-session") ?? null;
    const reset = () => {
      tools.style.minWidth = "";
      const controls = session();
      controls?.classList.remove("is-compact");
      if (controls) controls.style.flexShrink = "";
    };
    if (!sidePanelShown || !slot || !row || typeof ResizeObserver === "undefined") {
      reset();
      setSideTabsInHeader(false);
      return;
    }
    const head = row.closest<HTMLElement>(".app-head");
    // The flex items of the header row; the portal wrapper is `display: contents`.
    const items = () => Array.from(row.children).flatMap((child) => (
      getComputedStyle(child).display === "contents" ? Array.from(child.children) : [child]
    )).filter((item) => item !== tools);
    const tryWidth = (width: number) => {
      const natural = items().map((item) => item.getBoundingClientRect().width);
      const headHeight = head?.getBoundingClientRect().height ?? 0;
      // The project name gives way first; the controls keep their size.
      const controls = session();
      if (controls) controls.style.flexShrink = "0";
      tools.style.minWidth = `${width}px`;
      // Nothing may be squeezed, except that the project name may truncate a little.
      const fits = (head?.getBoundingClientRect().height ?? 0) <= headHeight + 1
        && row.scrollWidth <= row.clientWidth + 1
        && items().every((item, index) => {
          const before = natural[index] ?? 0;
          const floor = item.matches(".project-switcher") ? Math.min(before, 160) : before;
          return item.getBoundingClientRect().width >= floor - 0.5;
        });
      if (!fits) tools.style.minWidth = "";
      return fits;
    };
    // The header tab host has zero basis width, so it never changes the
    // natural widths measured here.
    const fit = () => {
      reset();
      const slotRect = slot.getBoundingClientRect();
      const toolsRect = tools.getBoundingClientRect();
      const width = Math.round(toolsRect.right - slotRect.left);
      if (slotRect.width === 0 || width <= toolsRect.width) return false;
      if (tryWidth(width)) return true;
      session()?.classList.add("is-compact");
      if (tryWidth(width)) return true;
      reset();
      return false;
    };
    const measure = () => setSideTabsInHeader(fit());
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(slot);
    window.addEventListener("resize", measure);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", measure);
      reset();
      setSideTabsInHeader(false);
    };
  }, [
    sidePanelShown,
    currentId,
    language,
    computerUseAvailable,
    computerUse.enabled,
    sessionPermission?.mode,
    sessionGitWorkspace?.branch,
    sessionGitWorkspace?.files?.length,
  ]);

  // Only the primary window's standalone Chat rings when a turn ends; the
  // Typeset rail and the companion window run the same listeners.
  const turnDoneNoticeHost = !embedded && isPrimaryChatWindow();
  const openSessionFromNotice = useCallback(async (id: string) => {
    const target = allSessions.find((session) => session.id === id);
    if (target && target.projectId !== currentProject?.id) {
      try {
        await switchProject(target.projectId);
      } catch {
        return;
      }
    }
    setCurrentId(id);
    setTab("chat");
  }, [allSessions, currentProject?.id, setCurrentId, setTab, switchProject]);

  const navigationStrip = navigationTabs.length > 0 ? (
    <ChatNavigationTabs
      tabs={navigationTabs}
      activeTabId={activeSideTaskId ?? navigationTabs[0]?.id ?? ""}
      label={navigationCopy.label}
      addLabel={navigationCopy.add}
      addOptions={[
        { id: "task", label: navigationCopy.addTask, hint: navigationCopy.addTaskHint, icon: <SvgIcon name="sparkle" size={13} />, onSelect: addSideTask },
        { id: "review", label: navigationCopy.addReview, hint: navigationCopy.addReviewHint, icon: <SvgIcon name="target" size={13} />, onSelect: addCodeReview },
        { id: "image-workflow", label: navigationCopy.addImage, hint: navigationCopy.addImageHint, icon: <SvgIcon name="graph" size={13} />, onSelect: addImageWorkflow },
        ...(ipOff ? [] : [{ id: "ip", label: officialPluginName("ip", language), hint: tr(language, "看对话已写出的专利、交底书和软著材料", "See the patent, disclosure and copyright files the chat has written", "Ver los archivos de patente y registro que ha escrito el chat"), icon: <SvgIcon name="shieldCheck" size={13} />, onSelect: addIpWorkspace }]),
        { id: "file", label: navigationCopy.addFile, hint: navigationCopy.addFileHint, icon: <SvgIcon name="document" size={13} />, onSelect: () => void pickSideFile() },
        ...pluginPanels.panels.map((panel) => ({ id: uiPanelKey(panel), label: uiText(panel.title, language), hint: panel.pluginName, icon: <PluginPanelIcon panel={panel} size={13} />, onSelect: () => openPluginPanel(panel) })),
      ]}
      action={activeSideTask?.handoff
        ? {
          label: navigationCopy.handoff,
          // Read at click time: a reading tab keeps its live text (a PDF's
          // current page) out of state so scrolling it cannot re-render the
          // chat. `handoff` in state is the persisted fallback.
          onClick: () => sendHandoffToMain(
            sidePanelHandoff(activeSideTask.id, activeSideTask.handoff) ?? activeSideTask.handoff!,
          ),
        }
        : undefined}
      onSelect={setActiveSideTaskId}
      onClose={closeSideTask}
      onAdd={addSideTask}
    />
  ) : null;

  return (
    <div
      className={`chat-root chat-background-surface${projectBriefVisible ? " chat-project-brief-open" : ""}${sideTaskPaneOpen && tab === "chat" ? " side-task-open" : ""}`}
      style={{
        "--chat-sidebar-w": `${sessionCtl.chatSidebarWidth}px`,
        ...(appliedSidePanelWidth === null ? {} : { "--side-panel-w": `${appliedSidePanelWidth}px` }),
      } as CSSProperties}
    >
      {turnDoneNoticeHost && (
        <ChatTurnDoneNotice
          language={language}
          sessions={allSessions}
          currentId={currentId}
          chatVisible={tab === "chat"}
          onOpen={(id) => void openSessionFromNotice(id)}
        />
      )}
      {sessionCtl.sidebarOpen && (
        <button
          className="chat-sidebar-backdrop"
          type="button"
          aria-label={copy.closeSidebar}
          onClick={() => sessionCtl.setSidebarOpen(false)}
        />
      )}
      <ChatSidebar
        sessions={allSessions}
        projects={projects}
        currentId={currentId}
        currentProjectId={currentProject?.id ?? null}
        open={sessionCtl.sidebarOpen}
        busy={projectBusy}
        runningSessionIds={run.runningSessionIds}
        sessionsHydrated={sessionsHydrated}
        onClose={() => sessionCtl.setSidebarOpen(false)}
        onNew={async (projectId, prompt = "") => {
          setSidebarWorkspaceNodeId(null);
          composer.setEditingTurnId(null);
          revealChatSurface();
          let createdSessionId: string;
          if (!projectId || projectId === currentProject?.id) {
            createdSessionId = newSession();
            setCurrentId(createdSessionId);
          } else {
            try {
              await switchProject(projectId);
              const fresh = createSessionInProject(projectId);
              createdSessionId = fresh.id;
              setCurrentId(createdSessionId);
            } catch {
              return;
            }
          }
          if (prompt.trim()) setDraft(createdSessionId, prompt.trim());
          sessionCtl.setSidebarOpen(false);
        }}
        onOpen={async (id) => {
          setSidebarWorkspaceNodeId(null);
          const target = allSessions.find((session) => session.id === id);
          if (target && target.projectId !== currentProject?.id) {
            try {
              await switchProject(target.projectId);
            } catch {
              return;
            }
          }
          composer.setEditingTurnId(null);
          revealChatSurface();
          setCurrentId(id);
          sessionCtl.setSidebarOpen(false);
        }}
        onRename={renameSession}
        onTogglePinned={togglePinned}
        onDelete={sessionCtl.deleteSession}
        onDeleteProject={removeProject}
        onReorderProjects={reorderProjects}
        remotePeers={agentPeers}
        remoteWorkspaces={agentWorkspaces}
        remoteSessionLists={agentSessionLists}
        selectedWorkspaceNodeId={sidebarWorkspaceNodeId}
        currentRemoteAgent={currentSession?.remoteAgent}
        remoteBusy={agentTargetBusy}
        onLoadRemoteTargets={() => { void loadAgentTargets(); }}
        onWorkspaceSelect={(nodeId) => { void selectSidebarWorkspace(nodeId); }}
        onRemoteProjectSelect={selectRemoteProject}
        onNewRemote={createRemoteChat}
        onOpenRemote={openRemoteChat}
      />
      <div
        className="chat-sidebar-resize-handle"
        onPointerDown={sessionCtl.onChatSidebarResizeStart}
        onPointerMove={sessionCtl.onChatSidebarResizeMove}
        onPointerUp={sessionCtl.onChatSidebarResizeEnd}
        onPointerCancel={sessionCtl.onChatSidebarResizeEnd}
      />
      <main
        ref={chatMainRef}
        className={`chat${turns.length === 0 ? " chat-empty" : ""}`}
        onContextMenu={composer.handleChatContextMenu}
        onDragEnter={(e) => { e.preventDefault(); composer.setChatDragging(true); }}
        onDragOver={(e) => e.preventDefault()}
        onDragLeave={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node)) composer.setChatDragging(false); }}
        onDrop={(e) => { e.preventDefault(); composer.setChatDragging(false); void composer.addFilesToChat(Array.from(e.dataTransfer.files)); }}
      >
        <button
          className={`chat-sidebar-open${sessionCtl.sidebarOpen ? " is-open" : ""}`}
          type="button"
          aria-label={copy.openSidebar}
          aria-controls="chat-session-sidebar"
          aria-expanded={sessionCtl.sidebarOpen}
          onClick={() => sessionCtl.setSidebarOpen(true)}
        >
          <svg width="17" height="17" viewBox="0 0 16 16" fill="none" stroke="currentColor"
            strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <rect x="2.25" y="3" width="11.5" height="10" rx="2" />
            <path d="M6.25 3v10" />
          </svg>
        </button>
        {tab === "chat" && composer.chatDragging && (
          <div
            className="chat-drop-full"
            onDragOver={(e) => e.preventDefault()}
            onDragLeave={(e) => {
              if (!(e.currentTarget.parentElement?.contains(e.relatedTarget as Node) ?? false)) {
                composer.setChatDragging(false);
              }
            }}
            onDrop={(e) => {
              e.preventDefault();
              e.stopPropagation();
              composer.setChatDragging(false);
              void composer.addFilesToChat(Array.from(e.dataTransfer.files));
            }}
          >
            <span className="chat-drop-full-icon"><SvgIcon name="attachment" size={32} /></span>
            <span>{copy.dropFiles}</span>
          </div>
        )}

        {headerPortal && createPortal(
          <>
          {!workTaskSession && (
            <ChatHeaderControls
              busy={currentChatBusy}
              permission={sessionPermission}
              permissionBusy={run.permissionBusy}
              onPermissionChange={run.changePermission}
              gitWorkspace={sessionGitWorkspace}
              onOpenGit={addCodeReview}
              onRefreshGit={async () => { await projectBrief.refresh(); }}
              onInitializeGit={initializeGitWorkspace}
              onSwitchGitBranch={switchGitBranch}
              onCreateGitBranch={createGitBranch}
            />
          )}
          <div className="chat-head-actions" data-tauri-drag-region style={{ display: "flex", alignItems: "center", gap: "6px" }}>
            {status?.memoryFiles != null && status.memoryFiles > 0 && (
              <MemoryBadge count={status.memoryFiles} />
            )}
            <div className="chat-head-actions-group">
              <button
                className="chat-export-btn"
                onClick={() => void commands.exportCurrentChat()}
                disabled={currentChatBusy || commands.exporting || commands.debugExporting || turns.length === 0}
                title={copy.exportChat}
                aria-label={copy.exportChat}
              >
                {commands.exporting ? (
                  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg" className="spinner">
                    <circle cx="12" cy="12" r="10" stroke="currentColor" strokeWidth="2" strokeDasharray="31.4 31.4" strokeLinecap="round" opacity="0.5"/>
                  </svg>
                ) : (
                  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg">
                    <path d="M12 15V3M12 15L8 11M12 15L16 11M21 21H3" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"/>
                  </svg>
                )}
              </button>
              <button
                className="chat-export-btn chat-debug-btn"
                onClick={() => void commands.exportDebugZip()}
                disabled={commands.exporting || commands.debugExporting || turns.length === 0}
                title={copy.exportDebugZip ?? "Export debug zip"}
                aria-label={copy.exportDebugZip ?? "Export debug zip"}
              >
                {commands.debugExporting ? (
                  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg" className="spinner">
                    <circle cx="12" cy="12" r="10" stroke="currentColor" strokeWidth="2" strokeDasharray="31.4 31.4" strokeLinecap="round" opacity="0.5"/>
                  </svg>
                ) : (
                  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg">
                    <path d="M4 7H20M6 7L7 20H17L18 7M9 7V4H15V7M9 11H15M9 15H13" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"/>
                  </svg>
                )}
              </button>
            </div>
            {!status?.ready && <button onClick={() => setTab("settings")}>{copy.settings}</button>}
            <div ref={panelToolsRef} className="chat-head-actions-group chat-head-panel-tools">
              {sidePanelShown && (
                <div className="chat-head-side-tabs" hidden={!sideTabsInHeader}>
                  {sideTabsInHeader && navigationStrip}
                </div>
              )}
              {(pluginPanels.panels.length > 0 || pluginPanels.error) && (
                <button type="button" className="chat-export-btn" aria-label={tr(language, "打开插件面板", "Open plugin panel", "Abrir panel del plugin")}
                  title={pluginPanels.error || (tr(language, "打开插件面板", "Open plugin panel", "Abrir panel del plugin"))}
                  onClick={() => { const panel = pluginPanels.panels[0]; if (panel) openPluginPanel(panel); else void pluginPanels.refresh(); }}>
                  <SvgIcon name="grid" size={16} />
                </button>
              )}
              {projectBriefAvailable && (
                <button
                  type="button"
                  className={`chat-project-brief-toggle${projectBriefVisible ? " active" : ""}`}
                  onClick={() => { setSideTaskPaneOpen(false); projectBrief.setHidden(projectBriefVisible); }}
                  title={!projectBriefVisible
                    ? (tr(language, "显示项目摘要", "Show project summary", "Mostrar resumen del proyecto"))
                    : (tr(language, "收起项目摘要", "Collapse project summary", "Contraer resumen del proyecto"))}
                  aria-label={!projectBriefVisible
                    ? (tr(language, "显示项目摘要", "Show project summary", "Mostrar resumen del proyecto"))
                    : (tr(language, "收起项目摘要", "Collapse project summary", "Contraer resumen del proyecto"))}
                  aria-pressed={projectBriefVisible}
                  aria-controls="project-brief-popover"
                >
                  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                    <path d="M5 4h14v16H5z" /><path d="M8 8h8M8 12h8M8 16h5" />
                  </svg>
                  {runningTaskCount > 0 && (
                    <span
                      className="chat-project-brief-badge"
                      title={tr(language, `${runningTaskCount} 个任务正在运行`, `${runningTaskCount} ${runningTaskCount === 1 ? "task" : "tasks"} running`, `${runningTaskCount} ${runningTaskCount === 1 ? "tarea" : "tareas"} en curso`)}
                    >
                      {runningTaskCount}
                    </span>
                  )}
                </button>
              )}
              <button
                type="button"
                className={`chat-side-task-toggle${sideTaskPaneOpen ? " active" : ""}`}
                onClick={() => {
                  if (sideTaskPaneOpen) setSideTaskPaneOpen(false);
                  else if (sideTaskTabs.length > 0) {
                    setActiveSideTaskId((current) => current ?? sideTaskTabs.at(-1)?.id ?? null);
                    setSideTaskPaneOpen(true);
                  } else addSideTask();
                }}
                title={`${navigationCopy.toggle} (${isMacOS() ? "⌘⌥B" : "Ctrl+Alt+B"})`}
                aria-label={navigationCopy.toggle}
                aria-pressed={sideTaskPaneOpen}
                aria-controls="side-task-panel"
              >
                <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                  <rect x="3.5" y="4" width="17" height="16" rx="2.5" />
                  <path d="M14.5 4v16" />
                </svg>
              </button>
            </div>
          </div>
          </>,
          headerPortal,
        )}
        {tab === "scheduled" ? (
          <ScheduledTasks onOpenSession={openScheduledSession} />
        ) : tab === "tasks" ? (
          <Suspense fallback={<div className="tasks-empty"><span className="app-loading-spinner" /></div>}>
            <Tasks onOpenSession={openWorkTaskSession} />
          </Suspense>
        ) : tab === "team" ? (
          <Suspense fallback={<div className="tasks-empty"><span className="app-loading-spinner" /></div>}>
            <TeamPage language={language} onOpenSession={openTeamSession} />
          </Suspense>
        ) : tab === "cluster" ? (
          <Suspense fallback={<div className="tasks-empty"><span className="app-loading-spinner" /></div>}>
            <ClusterPage language={language} onOpenSession={openClusterSession} />
          </Suspense>
        ) : (
          <>
        <AgentTaskNavigation.Provider value={agentNavigation}>
        <ChatThread
          key={currentId}
          sessionId={currentId}
          visible={embedded || tab === "chat"}
          language={language}
          turns={turns}
          loading={currentSessionLoading}
          composerHeight={workTaskSession ? 64 : composer.composerHeight}
          starters={starters}
          welcomeTitle={welcomeCopy.title}
          welcomeDescription={welcomeCopy.description}
          onStarter={startFromPrompt}
          onEdit={edit}
          onRetry={run.retry}
          onContinue={run.continueStopped}
          onQuote={composer.quoteInComposer}
          onLoadOmittedTurn={loadOmittedTurn}
          isOmittedTurnLoading={isOmittedTurnLoading}
          hasEarlierTurns={Boolean(
            currentSession?.turnsPartial
            && (currentSession.loadedTurnStartIndex
              ?? Math.max(0, (currentSession.turnCount ?? turns.length) - turns.length)) > 0
          )}
          loadingEarlierTurns={loadingEarlierSessions.has(currentId)}
          onLoadEarlierTurns={loadEarlierTurns}
          onPermissionRespond={run.respondPermission}
          onQuestionRespond={run.respondQuestion}
          onOpenIndependentReview={openIndependentReview}
        />
        </AgentTaskNavigation.Provider>
        {(workflowTodos.length > 0 || workflowFileChanges.length > 0 || workflowFileChangeSummary) && !pendingCommandSelection && (
          <WorkflowFlow
            todos={workflowTodos}
            fileChanges={workflowFileChanges}
            fileChangeSummary={workflowFileChangeSummary}
            bottomOffset={(workTaskSession ? 68 : composer.composerHeight) + 14}
            active={currentChatBusy}
            onOpenFile={openWorkflowFile}
          />
        )}
        {pendingCommandSelection && pendingCommandSelection.sessionId === currentId && (
          <CommandSelection
            selection={pendingCommandSelection.selection}
            bottomOffset={composer.composerHeight + 12}
            onSelect={(value) => void commands.selectCommandOption(value)}
            onCancel={() => {
              commands.setPendingCommandSelection(null);
              focusComposer();
            }}
          />
        )}
        {workTaskSession ? (
          <div className="chat-input-wrap work-task-chat-wrap">
            <div
              className={`work-task-chat-notice${currentWorkTask ? ` work-task-chat-notice-${currentWorkTask.status}` : ""}`}
              role="status"
              aria-live="polite"
            >
              <div className="work-task-chat-state">
                <span className="work-task-chat-dot" aria-hidden="true">
                  <i />
                </span>
                <div className="work-task-chat-texts">
                  <div className="work-task-chat-title">
                    <strong>{tr(language, "任务状态：", "Task status: ", "Estado de la tarea: ")}</strong>
                    <span className="work-task-chat-badge">
                      {currentWorkTask ? TASKS_COPY[language].statuses[currentWorkTask.status] : (tr(language, "读取中", "Loading…", "Cargando…"))}
                    </span>
                  </div>
                  <small className="work-task-chat-desc">{workTaskStatusDescription(currentWorkTask, language)}</small>
                </div>
              </div>
              <button
                type="button"
                className="work-task-chat-back-btn"
                onClick={() => setTab("tasks")}
                aria-label={tr(language, "返回待办任务", "Back to To-dos", "Volver a Pendientes")}
              >
                <SvgIcon name="chevronLeft" size={13} />
                <span>{tr(language, "返回待办任务", "Back to To-dos", "Volver a Pendientes")}</span>
              </button>
            </div>
          </div>
        ) : (
        <ChatComposer
          above={!embedded && pluginProjectPath ? (
            <PluginEventsBar
              events={pluginEvents.events}
              language={language}
              busy={currentChatBusy}
              onDismiss={(ids) => { void pluginEvents.take(ids); }}
              onSend={() => runPanelPrompt(pluginEventsPrompt(language), true)}
            />
          ) : undefined}
          input={composer.input}
          commands={commands.desktopCommands}
          skills={commands.skills}
          attachments={composer.attachments}
          busy={currentChatBusy}
          ready={Boolean(status?.ready)}
          editing={Boolean(editingTurnId)}
          focusRequest={composer.focusRequest}
          sessionControlsInHeader={Boolean(headerPortal)}
          permission={sessionPermission}
          permissionBusy={run.permissionBusy}
          onPermissionChange={run.changePermission}
          computerUse={!computerUseAvailable
            ? null
            : {
                enabled: computerUse.enabled,
                // The Plugins page decides whether Chat offers the mode; a chat
                // already in it keeps the switch so it can always leave.
                showToggle: computerUseAllowed || computerUse.enabled,
                busy: computerUse.busy,
                controlling: computerUse.controlling,
                controlSinceMs: computerUse.controlSinceMs,
                observingTitle: computerUse.observingTitle,
                pendingAccess: computerUse.pendingAccess,
                onChange: (enabled) => void computerUse.change(enabled),
                onStop: () => void computerUse.stop(),
                onRespondAccess: (toolUseId, hwnd) => void computerUse.respondAccess(toolUseId, hwnd),
              }}
          modelName={activeModel}
          modelOptions={workflowSession ? [] : run.modelSelectOptions}
          modelPricing={modelPricing}
          modelBusy={run.modelBusy}
          canSwitchModel={!workflowSession && run.canSwitchModel}
          onModelChange={run.changeModel}
          reasoningSupported={!workflowSession && !currentSession?.remoteAgent && run.reasoning.supported}
          reasoningApplied={run.reasoning.applied}
          reasoningMessage={run.reasoning.message}
          reasoningEffort={run.reasoning.effort}
          reasoningOptions={run.reasoning.options}
          reasoningBusy={run.reasoningBusy}
          onReasoningEffortChange={run.changeReasoningEffort}
          tokenReport={sessionContextTracked ? run.tokenReport : undefined}
          contextUsed={sessionContextTracked ? run.estimatedTokens : undefined}
          contextMax={sessionContextTracked ? run.contextMax : null}
          compactionBudget={status?.compactionBudget}
          onInputChange={updateComposerInput}
          onAttachmentsChange={composer.setAttachments}
          attachmentsEnabled={!currentSession?.remoteAgent && !workflowSession}
          gitWorkspace={sessionGitWorkspace}
          onOpenGit={addCodeReview}
          onRefreshGit={async () => { await projectBrief.refresh(); }}
          onInitializeGit={initializeGitWorkspace}
          onSwitchGitBranch={switchGitBranch}
          onCreateGitBranch={createGitBranch}
          queuedMessages={currentQueue}
          queuePaused={queuePaused}
          onEditQueued={editQueued}
          onRemoveQueued={removeQueued}
          onResumeQueue={resumeQueue}
          onSubmit={submitComposer}
          onStop={stopComposer}
          onCancelEdit={cancelEdit}
          onHeightChange={composer.setComposerHeight}
        />
        )}
          </>
        )}
      </main>
      {navigationTabs.length > 0 && (
        <aside
          ref={sideSlotRef}
          id="side-task-panel"
          className="side-task-slot"
          aria-label={navigationCopy.label}
          hidden={!sideTaskPaneOpen || tab !== "chat"}
        >
          <div
            className="side-panel-resizer"
            role="separator"
            aria-orientation="vertical"
            aria-label={navigationCopy.resize}
            onPointerDown={startSidePanelResize}
            onDoubleClick={() => setSidePanelWidth(null)}
          />
          {!sideTabsInHeader && navigationStrip}
          <div className="side-task-workspaces">
            {sideTaskTabs.map((sideTask) => (
              <section
                key={sideTask.id}
                id={`chat-workspace-${sideTask.id}`}
                className="chat-workspace-view"
                role="tabpanel"
                aria-label={sideTask.title}
                hidden={activeSideTaskId !== sideTask.id}
              >
                {sideTask.kind === "plugin" ? (
                  (() => {
                    const panel = pluginPanels.panels.find((item) => uiPanelKey(item) === sideTask.id);
                    return panel && pluginProjectPath
                      ? <ChatPluginPanel panel={panel} projectPath={pluginProjectPath} sessionId={currentId} language={language} agentTodos={workflowTodos} onPrompt={runPanelPrompt} onOpenFile={openPanelFile} />
                      : <div className="chat-plugin-panel"><p role={pluginPanels.error ? "alert" : "status"}>{pluginPanels.error || (tr(language, "正在读取插件面板…", "Loading plugin panel…", "Cargando panel del plugin…"))}</p><button type="button" className="chat-plugin-button" onClick={() => void pluginPanels.refresh()}>{tr(language, "重新加载", "Reload", "Recargar")}</button></div>;
                  })()
                ) : sideTask.kind === "file" ? (
                  <SideFileViewer
                    key={`${sideTask.id}::${sideFileReloadGenerations[sideTask.id] ?? 0}`}
                    tabId={sideTask.id}
                    path={sideTask.path}
                    evidence={sideTask.evidence}
                    onOpenInWorkspace={openWorkflowFile}
                    onMetadataChange={updateSideTaskMetadata}
                  />
                ) : sideTask.kind === "agents" ? (
                  <AgentTaskList agents={agentTasks.agents} language={language} error={agentTasks.error} onOpenTask={openAgentTask} />
                ) : sideTask.kind === "agent" ? (
                  <AgentTaskPanel
                    sessionId={sideTask.rootSessionId}
                    projectId={sideTask.projectId}
                    childSessionId={sideTask.childSessionId}
                    agent={agentTasks.agents.find(agent => agent.sessionId === sideTask.childSessionId)}
                    language={language}
                    visible={sideTaskPaneOpen && tab === "chat" && activeSideTaskId === sideTask.id}
                    busy={currentChatBusy}
                    stopping={agentTasks.stopping === sideTask.childSessionId}
                    error={agentTasks.error}
                    onStop={agent => void agentTasks.stop(agent)}
                    onResume={resumeAgentTask}
                    onOpenEvidence={openSideFile}
                    onOpenList={openAgentList}
                  />
                ) : sideTask.kind === "review" ? (
                  sideTaskPaneOpen && activeSideTaskId === sideTask.id && (
                    <Suspense fallback={<div className="git-empty" role="status"><span className="app-loading-spinner" /></div>}>
                      <CodeReviewPanel embedded />
                    </Suspense>
                  )
                ) : sideTask.kind === "ip" ? (
                  sideTaskPaneOpen && activeSideTaskId === sideTask.id && (
                    <IpWorkspacePanel turns={turns} language={language} onOpenFile={openPanelFile} onPrompt={runPanelPrompt} />
                  )
                ) : sideTask.kind === "image-workflow" ? (
                  sideTaskPaneOpen && activeSideTaskId === sideTask.id && (
                    <ImageWorkflowPanel
                      sessionId={currentId}
                      turns={turns}
                      language={language}
                      onSendToChat={sendHandoffToMain}
                    />
                  )
                ) : sideTask.kind === "reviewer" ? (
                  independentReview && (
                    <IndependentReviewPanel
                      state={independentReview}
                      language={language}
                      onClear={() => {
                        if (currentId) void chatReviewClear(currentId).catch(() => undefined);
                      }}
                    />
                  )
                ) : (
                  <SideTaskPanel
                    taskId={sideTask.id}
                    initialTitle={sideTask.title}
                    projectId={sideTask.projectId}
                    model={activeModel}
                    ready={Boolean(status?.ready)}
                    onMetadataChange={updateSideTaskMetadata}
                  />
                )}
              </section>
            ))}
          </div>
        </aside>
      )}
      {projectBriefVisible && (
        <aside
          id="project-brief-popover"
          className="chat-project-brief-sidebar"
          aria-label={tr(language, "项目摘要", "Project summary", "Resumen del proyecto")}
        >
          <ProjectBriefCard
            brief={projectBrief.brief}
            language={language}
            onHide={() => projectBrief.setHidden(true)}
            reviewEnabled={projectBrief.reviewEnabled}
            reviewSaving={projectBrief.reviewSaving}
            reviewError={projectBrief.reviewError}
            onReviewEnabledChange={(enabled) => void projectBrief.setReviewEnabled(enabled)}
            contextUsed={briefContextMax !== null ? run.estimatedTokens : undefined}
            contextMax={briefContextMax}
            compactionBudget={status?.compactionBudget}
            agentTasks={<AgentTaskCards agents={agentTasks.agents} error={agentTasks.error} language={language} onOpenList={openAgentList} />}
            glances={pluginProjectPath && briefGlances.panels.length > 0
              ? <ChatBriefGlances panels={briefGlances.panels} all={briefGlances.all} projectPath={pluginProjectPath} language={language} onPrompt={runPanelPrompt} onOpenFile={openPanelFile} />
              : undefined}
            backgroundProcesses={background.processes}
            stoppingBackgroundPids={background.stopping}
            onStopBackgroundProcess={(pid) => void background.stop(pid)}
            onOpenBackgroundLog={openSideFile}
            imageAssistActivity={imageAssistActivity}
            onDismissImageAssistActivity={() => publishImageAssistActivity(null)}
          />
        </aside>
      )}
      {sessionCtl.deleted && (
        <div className="chat-undo">
          {copy.deleted(sessionCtl.deleted.title)}
          <button onClick={sessionCtl.undoDelete}>{copy.undo}</button>
        </div>
      )}
      {composer.fileMenu && (
        <FilePathMenu
          x={composer.fileMenu.x}
          y={composer.fileMenu.y}
          path={composer.fileMenu.path}
          image={composer.fileMenu.image}
          projectRoot={currentProject?.path}
          onOpenInWorkspace={openWorkflowFile}
          onOpenInSidePanel={openSideFile}
          onClose={() => composer.setFileMenu(null)}
          onAttach={(path, content, options) => void composer.attachFileFromMenu(path, content, options)}
        />
      )}
    </div>
  );
}
