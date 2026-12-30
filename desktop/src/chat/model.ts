import type {
  ChatBlock,
  ChatFileChange,
  ChatFileChangeStatus,
  ChatTodoItem,
  ChatTodoStatus,
  ChatTurn,
  DesktopProject,
} from "../types";
import type { ChatSession } from "./types";
import { noteTurnActivity } from "./modelWait";
import { tr, type Language } from "../language";

export const SESSIONS_KEY = "somniq-chat-sessions-v2";
export const LEGACY_SESSIONS_KEY = "aris-chat-sessions-v2";
export const LEGACY_SESSIONS_KEY_V1 = "aris-chat-sessions";
export const CURRENT_KEY = "somniq-chat-current-id";
export const LEGACY_CURRENT_KEY = "aris-chat-current-id";

export function makeId(prefix: string): string {
  return `${prefix}-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
}

type ChatToolBlock = Extract<ChatBlock, { kind: "tool" }>;
type ToolJsonField = "input" | "output";

interface ParsedToolBlockJson {
  input?: unknown;
  output?: unknown;
}

// Streaming replaces only the active tool block. Completed blocks keep their
// identity, so cache their JSON once instead of parsing large tool output on
// every streamed turn update. WeakMap lets old sessions be collected normally.
const parsedToolBlockJson = new WeakMap<ChatToolBlock, ParsedToolBlockJson>();

export function parseToolBlockJson(block: ChatToolBlock, field: ToolJsonField): unknown {
  let cached = parsedToolBlockJson.get(block);
  if (!cached) {
    cached = {};
    parsedToolBlockJson.set(block, cached);
  }
  if (Object.prototype.hasOwnProperty.call(cached, field)) return cached[field];

  const source = block[field];
  if (!source) {
    cached[field] = undefined;
    return undefined;
  }
  try {
    const parsed = JSON.parse(source) as unknown;
    cached[field] = parsed;
    return parsed;
  } catch {
    cached[field] = undefined;
    return undefined;
  }
}

export function parseToolBlockObject(
  block: ChatToolBlock,
  field: ToolJsonField,
): Record<string, unknown> | null {
  const parsed = parseToolBlockJson(block, field);
  return parsed && typeof parsed === "object" && !Array.isArray(parsed)
    ? parsed as Record<string, unknown>
    : null;
}

export function makeSession(projectId = "default"): ChatSession {
  const now = Date.now();
  return {
    id: makeId("chat"),
    projectId,
    title: "New chat",
    model: null,
    turns: [],
    turnsLoaded: true,
    turnsPartial: false,
    turnCount: 0,
    loadedTurnStartIndex: 0,
    questionCountBeforeLoadedTurns: 0,
    draft: "",
    draftAttachments: [],
    pinned: false,
    createdAt: now,
    updatedAt: now,
  };
}

export function patchLastAssistantTurn(
  turns: ChatTurn[],
  fn: (turn: ChatTurn) => ChatTurn,
): ChatTurn[] {
  const copy = turns.slice();
  for (let index = copy.length - 1; index >= 0; index -= 1) {
    if (copy[index].role === "assistant") {
      const previous = copy[index];
      copy[index] = fn(previous);
      // Every live stream update funnels through here; stamping it keeps the
      // model-wait clock honest even while this session is not on screen.
      if (copy[index].blocks !== previous.blocks) noteTurnActivity(copy[index].blocks);
      return copy;
    }
  }
  const created = fn({ id: makeId("turn"), role: "assistant", blocks: [], streaming: true });
  noteTurnActivity(created.blocks);
  copy.push(created);
  return copy;
}

/** Patch the assistant turn that owns tool call `toolId`, falling back to
 * the last assistant turn. Tool events used to always land on the last turn,
 * so a stopped turn's late result was written onto the next turn's card. */
export function patchToolOwnerTurn(
  turns: ChatTurn[],
  toolId: string | undefined,
  fn: (turn: ChatTurn) => ChatTurn,
): ChatTurn[] {
  if (toolId) {
    for (let index = turns.length - 1; index >= 0; index -= 1) {
      const turn = turns[index];
      if (turn.role !== "assistant") continue;
      if (!turn.blocks.some((block) => block.kind === "tool" && block.id === toolId)) continue;
      const copy = turns.slice();
      copy[index] = fn(turn);
      if (copy[index].blocks !== turn.blocks) noteTurnActivity(copy[index].blocks);
      return copy;
    }
  }
  return patchLastAssistantTurn(turns, fn);
}

/** Close the cards of a turn that ended without their results: nothing more
 * will arrive for them, and a spinner would claim work is still going on. */
export function interruptPendingTools(blocks: ChatBlock[]): ChatBlock[] {
  let changed = false;
  const next = blocks.map((block) => {
    if (block.kind !== "tool" || block.output !== undefined) return block;
    changed = true;
    return { ...block, output: "", interrupted: true, queued: false };
  });
  return changed ? next : blocks;
}

export function migrateTurn(raw: Partial<ChatTurn> & Record<string, unknown>): ChatTurn {
  const blocks = Array.isArray(raw.blocks) ? raw.blocks as ChatBlock[] : [];
  if (blocks.length === 0 && typeof raw.text === "string" && raw.text.trim()) {
    blocks.push({ kind: "text", text: raw.text });
  }
  if (Array.isArray(raw.tools)) {
    for (const tool of raw.tools as Record<string, unknown>[]) {
      blocks.push({
        kind: "tool",
        id: typeof tool.id === "string" ? tool.id : undefined,
        name: String(tool.name ?? "tool"),
        input: String(tool.input ?? "{}"),
        output: typeof tool.output === "string" ? tool.output : undefined,
        isError: Boolean(tool.isError),
      });
    }
  }
  return {
    id: typeof raw.id === "string" ? raw.id : makeId("turn"),
    role: raw.role === "assistant" ? "assistant" : "user",
    blocks,
    readOnly: Boolean(raw.readOnly),
    // An app-inserted turn must come back as one, or it reads as the user's.
    origin: raw.origin === "plugin-continuation" || raw.origin === "plugin-ask" ? raw.origin : undefined,
    originPlugin: raw.origin === "plugin-ask" && raw.originPlugin && typeof raw.originPlugin.name === "string"
      ? { name: raw.originPlugin.name, panelTitle: String(raw.originPlugin.panelTitle ?? raw.originPlugin.name) }
      : undefined,
    omittedTurnIndex: typeof raw.omittedTurnIndex === "number" && Number.isFinite(raw.omittedTurnIndex)
      ? raw.omittedTurnIndex
      : undefined,
    // Carried through so a session that round-trips through storage does not
    // come back looking like an un-hydrated placeholder.
    omittedHydrated: raw.omittedHydrated ? true : undefined,
    omittedBytes: typeof raw.omittedBytes === "number" && Number.isFinite(raw.omittedBytes)
      ? raw.omittedBytes
      : undefined,
    streaming: false,
    error: typeof raw.error === "string" ? raw.error : undefined,
    stopped: Boolean(raw.stopped),
    attachments: Array.isArray(raw.attachments) ? raw.attachments : undefined,
  };
}

export function migrateSession(raw: Partial<ChatSession>, fallbackProjectId = "default"): ChatSession {
  const now = Date.now();
  const turns = Array.isArray(raw.turns)
    ? raw.turns.map((turn) => migrateTurn(turn as Partial<ChatTurn> & Record<string, unknown>))
    : [];
  const rawTitle = typeof raw.title === "string" ? raw.title : "";
  const cleanedTitle = cleanChatTitle(rawTitle);
  const title = cleanedTitle && cleanedTitle !== "New chat" ? cleanedTitle : titleFromTurns(turns);
  const turnsLoaded = raw.turnsLoaded === false ? false : true;
  const turnsPartial = Boolean(raw.turnsPartial);
  const turnCount = typeof raw.turnCount === "number" && Number.isFinite(raw.turnCount)
    ? raw.turnCount
    : turns.length;
  const loadedTurnStartIndex = typeof raw.loadedTurnStartIndex === "number"
    && Number.isFinite(raw.loadedTurnStartIndex)
    && raw.loadedTurnStartIndex >= 0
    ? Math.floor(raw.loadedTurnStartIndex)
    : turnsPartial
      ? Math.max(0, turnCount - turns.length)
      : 0;
  const questionCountBeforeLoadedTurns = typeof raw.questionCountBeforeLoadedTurns === "number"
    && Number.isFinite(raw.questionCountBeforeLoadedTurns)
    && raw.questionCountBeforeLoadedTurns >= 0
    ? Math.floor(raw.questionCountBeforeLoadedTurns)
    : 0;
  const partialBaseTurnIds = Array.isArray(raw.partialBaseTurnIds)
    ? raw.partialBaseTurnIds.filter((id): id is string => typeof id === "string")
    : undefined;
  const contextTokens = typeof raw.contextTokens === "number"
    && Number.isFinite(raw.contextTokens)
    && raw.contextTokens >= 0
    ? Math.floor(raw.contextTokens)
    : undefined;
  const contextTokensUserTurnId = typeof raw.contextTokensUserTurnId === "string"
    && raw.contextTokensUserTurnId.trim()
    ? raw.contextTokensUserTurnId
    : undefined;
  const remoteAgent = raw.remoteAgent
    && typeof raw.remoteAgent.nodeId === "string"
    && typeof raw.remoteAgent.nodeName === "string"
    && typeof raw.remoteAgent.projectId === "string"
    && typeof raw.remoteAgent.projectName === "string"
    && typeof raw.remoteAgent.sessionId === "string"
    ? {
        nodeId: raw.remoteAgent.nodeId,
        nodeName: raw.remoteAgent.nodeName,
        projectId: raw.remoteAgent.projectId,
        projectName: raw.remoteAgent.projectName,
        sessionId: raw.remoteAgent.sessionId,
      }
    : null;
  const workflowContextKey = typeof raw.workflowContextKey === "string" && raw.workflowContextKey.trim()
    ? raw.workflowContextKey
    : undefined;
  const workflowRunId = typeof raw.workflowRunId === "string" && raw.workflowRunId.trim()
    ? raw.workflowRunId
    : workflowContextKey?.startsWith("review-workflow:")
      ? workflowContextKey.slice("review-workflow:".length)
      : undefined;
  return {
    id: raw.id || makeId("chat"),
    projectId: raw.projectId || fallbackProjectId,
    title,
    // Sessions written before titles were tracked carry no provenance. They are
    // classified on demand by `chatTitleProvenance`, not guessed here.
    titleSource: raw.titleSource === "user" || raw.titleSource === "auto"
      ? raw.titleSource
      : undefined,
    titleQuestionCount: typeof raw.titleQuestionCount === "number"
      && Number.isFinite(raw.titleQuestionCount)
      && raw.titleQuestionCount >= 0
      ? Math.floor(raw.titleQuestionCount)
      : undefined,
    workflowContextKey,
    workflowRunId,
    ownerKind: raw.ownerKind === "review_workflow" || workflowRunId
      ? "review_workflow"
      : raw.ownerKind === "work_task"
        ? "work_task"
        : undefined,
    workflowContextSnapshot: typeof raw.workflowContextSnapshot === "string"
      ? raw.workflowContextSnapshot
      : undefined,
    workflowProjectionTurnIds: Array.isArray(raw.workflowProjectionTurnIds)
      ? raw.workflowProjectionTurnIds.filter((id): id is string => typeof id === "string")
      : undefined,
    model: typeof raw.model === "string" && raw.model.trim() ? raw.model : null,
    remoteAgent,
    turns,
    turnsLoaded,
    turnsPartial,
    turnCount,
    loadedTurnStartIndex,
    questionCountBeforeLoadedTurns,
    partialBaseTurnIds,
    contextTokens,
    contextTokensUserTurnId,
    draft: raw.draft || "",
    draftAttachments: Array.isArray(raw.draftAttachments) ? raw.draftAttachments : [],
    pinned: Boolean(raw.pinned),
    createdAt: raw.createdAt || now,
    updatedAt: raw.updatedAt || now,
  };
}

export function textFromTurn(turn: ChatTurn): string {
  return turn.blocks
    .filter((block): block is Extract<ChatBlock, { kind: "text" }> => block.kind === "text")
    .map((block) => block.text)
    .join("\n");
}

/** The answer a turn ends with: its text after the last tool call (all of
 *  its text when it called none), without the narration along the way. */
export function finalReplyFromTurn(turn: ChatTurn): string {
  const lastTool = turn.blocks.reduce((last, block, index) => (block.kind === "text" || block.kind === "thinking" ? last : index), -1);
  return turn.blocks
    .slice(lastTool + 1)
    .filter((block): block is Extract<ChatBlock, { kind: "text" }> => block.kind === "text")
    .map((block) => block.text)
    .join("\n")
    .trim();
}

export function transcriptFromTurn(turn: ChatTurn): string {
  const sections: string[] = [];
  for (const block of turn.blocks) {
    if (block.kind === "text") {
      if (block.text.trim()) sections.push(block.text);
      continue;
    }
    if (block.kind === "tool") {
      const label = block.id ? `${block.name} (${block.id})` : block.name;
      const parts = [`[Tool call: ${label}]`];
      if (block.input && block.input !== "{}") parts.push(block.input);
      if (block.output !== undefined) {
        parts.push(`[Tool result: ${block.name}${block.isError ? " failed" : ""}]`);
        if (block.output.trim()) parts.push(block.output);
      } else {
        parts.push(`[Tool result: ${block.name} interrupted before output]`);
      }
      sections.push(parts.join("\n"));
    }
  }
  return sections.join("\n\n");
}

function stripReasoningMarkup(value: string): string {
  let output = "";
  let rest = value;
  while (rest) {
    const lower = rest.toLowerCase();
    const start = lower.indexOf("<think");
    if (start < 0) {
      output += rest;
      break;
    }
    output += rest.slice(0, start);
    const openEnd = lower.indexOf(">", start);
    if (openEnd < 0) break;
    const bodyStart = openEnd + 1;
    const remaining = lower.slice(bodyStart);
    const closeThink = remaining.indexOf("</think>");
    const closeThinking = remaining.indexOf("</thinking>");
    const candidates = [
      closeThink >= 0 ? { index: closeThink, length: "</think>".length } : null,
      closeThinking >= 0 ? { index: closeThinking, length: "</thinking>".length } : null,
    ].filter((item): item is { index: number; length: number } => item !== null);
    if (candidates.length === 0) break;
    const close = candidates.reduce((best, item) => item.index < best.index ? item : best);
    rest = rest.slice(bodyStart + close.index + close.length);
  }
  return output;
}

function isUnusableChatTitle(value: string): boolean {
  const lower = value.replace(/\s+/g, " ").trim().toLowerCase();
  const compact = lower.replace(/\s+/g, "");
  if (!lower) return true;
  if ([
    "new chat",
    "untitled",
    "no title",
    "no subject",
    "(no subject)",
    "无标题",
    "无主题",
  ].includes(lower)) return true;
  // A retrieval verdict is not a conversation topic. In particular, the
  // paper-search response template can start with "状态：未确认"; treating that
  // as a title makes unrelated conversations indistinguishable in the sidebar.
  if (/^(?:状态)?[:：]?(?:未确认|无法确认|待确认|不确定|未知|证据不足)$/u.test(compact)) return true;
  if (/^(?:estado\s*[:：]\s*)?sin confirmar$/i.test(lower)) return true;
  if (/^(?:status\s*[:：]\s*)?(?:unconfirmed|not verified|inconclusive|pending|unknown|insufficient evidence)$/i.test(lower)) return true;
  if (lower.startsWith("<think") || lower.includes("</think")) return true;
  return [
    /^the user (asked|asks|requested|wants|wanted)\b/,
    /^user (asked|asks|requested|wants|wanted)\b/,
    /^chat (title|summary|conversation)\b/,
    /^conversation (title|summary)\b/,
    /^the conversation\b/,
    /^this chat\b/,
  ].some((pattern) => pattern.test(lower));
}

export function cleanChatTitle(raw: string): string {
  // The first line that survives cleaning, not the first line outright: a
  // preamble ahead of the title must not consume the title itself.
  for (const line of stripReasoningMarkup(raw).split(/\r?\n/).filter((item) => item.trim()).slice(0, 6)) {
    const title = cleanChatTitleLine(line);
    if (title) return title;
  }
  return "";
}

function cleanChatTitleLine(raw: string): string {
  let title = raw.trim();
  title = title.replace(/^(?:title|\u6807\u9898)\s*[:\uff1a]\s*/i, "");
  title = title
    .replace(/^[\s"'`*#[\]():;.,!?_\-\u300c\u300d\u201c\u201d\u300a\u300b\u3002\uff0c\uff01\uff1f\uff1a\uff1b]+/, "")
    .replace(/[\s"'`*#[\]():;.,!?_\-\u300c\u300d\u201c\u201d\u300a\u300b\u3002\uff0c\uff01\uff1f\uff1a\uff1b]+$/, "")
    .replace(/\s+/g, " ");
  title = [...title].slice(0, 48).join("");
  return isUnusableChatTitle(title) ? "" : title;
}

const TODO_STATUSES: ChatTodoStatus[] = ["pending", "in_progress", "completed"];
const FILE_CHANGE_TOOL_NAMES = new Set([
  "write_file",
  "append_file",
  "commit_large_write",
  "edit_file",
  "edit_docx",
  "multi_edit",
  "WorkspacePatch",
  "str_replace_based_edit_tool",
  "NotebookEdit",
  "bash",
  "PowerShell",
  "REPL",
  "LaTeXCompile",
  "LaTeXRender",
]);

export function isFileChangeTool(name: string): boolean {
  return FILE_CHANGE_TOOL_NAMES.has(name);
}
const SHELL_TOOL_NAMES = new Set(["bash", "PowerShell"]);
const REPL_TOOL_NAMES = new Set(["REPL", "node_repl", "mcp__node_repl__js"]);
const REPL_SOURCE_EXTENSIONS = "tex|bib|json|md|txt|csv|ts|tsx|js|jsx|css|html|py|ipynb|mmd|svg";
const REPL_ABSOLUTE_FILE_RE = new RegExp(
  String.raw`[A-Za-z]:[\\/][^\r\n"'` + "`" + String.raw`<>|]+?\.(?:${REPL_SOURCE_EXTENSIONS})\b`,
  "gi",
);
const REPL_RELATIVE_FILE_RE = new RegExp(
  String.raw`(?:\.{1,2}[\\/])?[A-Za-z0-9_.-]+(?:[\\/][A-Za-z0-9_.-]+)*\.(?:${REPL_SOURCE_EXTENSIONS})\b`,
  "gi",
);
const REPL_WRITE_RE =
  /(?:\bopen\s*\([^)]*,\s*(?:mode\s*=\s*)?["'][^"']*[wax]|\.(?:write_text|write_bytes)\s*\()/i;

function parseTodoList(block: ChatToolBlock): ChatTodoItem[] | null {
  if (block.isError || block.output === undefined) return null;
  const output = parseToolBlockJson(block, "output") as { newTodos?: unknown; new_todos?: unknown } | null;
  const parsed = parseToolBlockJson(block, "input") as { todos?: unknown } | null;
  const raw = output?.newTodos ?? output?.new_todos ?? parsed?.todos;
  if (!Array.isArray(raw)) return null;
  const todos: ChatTodoItem[] = [];
  for (const entry of raw) {
    if (!entry || typeof entry !== "object") continue;
    const value = entry as Record<string, unknown>;
    const content = typeof value.content === "string" ? value.content : "";
    if (!content) continue;
    const activeForm = typeof value.activeForm === "string" && value.activeForm ? value.activeForm : content;
    const status = TODO_STATUSES.includes(value.status as ChatTodoStatus)
      ? (value.status as ChatTodoStatus)
      : "pending";
    todos.push({ content, activeForm, status });
  }
  return todos;
}

// The latest persisted TodoWrite plan drives the floating workflow box. Plans
// belong to the session, so keep the last snapshot across later user messages
// and reloads instead of making it disappear at the next request boundary.
export function latestTodoSnapshotFromTurns(turns: ChatTurn[]): ChatTodoItem[] | null {
  for (let turnIndex = turns.length - 1; turnIndex >= 0; turnIndex -= 1) {
    const blocks = turns[turnIndex].blocks;
    for (let blockIndex = blocks.length - 1; blockIndex >= 0; blockIndex -= 1) {
      const block = blocks[blockIndex];
      if (block.kind !== "tool" || block.name !== "TodoWrite") continue;
      const todos = parseTodoList(block);
      if (todos !== null) return todos;
    }
  }
  return null;
}

export function latestTodosFromTurns(turns: ChatTurn[]): ChatTodoItem[] {
  return latestTodoSnapshotFromTurns(turns) ?? [];
}

function stringField(record: Record<string, unknown> | null, keys: string[]): string | null {
  if (!record) return null;
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "string" && value.trim()) return value;
  }
  return null;
}

function normalizeFileChangePath(path: string, projectRoot?: string | null): string {
  const trimmed = path.trim().replace(/^[`"'<]+|[`"'>]+$/g, "");
  if (!trimmed) return "";
  const normalized = trimmed.replace(/\\/g, "/");
  const root = projectRoot?.trim().replace(/\\/g, "/").replace(/\/+$/, "");
  if (root) {
    const lowerPath = normalized.toLowerCase();
    const lowerRoot = root.toLowerCase();
    if (lowerPath === lowerRoot) return ".";
    if (lowerPath.startsWith(`${lowerRoot}/`)) return normalized.slice(root.length + 1);
  }
  return normalized.replace(/^\.\//, "");
}

/**
 * Whether a tracked file change and an already-open side-panel path (usually
 * absolute) refer to the same file. Side-panel tabs don't share the
 * project-relative form `latestFileChangesFromTurns` normalizes to, so both
 * sides run through the same normalization before comparing.
 */
export function fileChangePathMatches(
  changePath: string,
  openPath: string,
  projectRoot?: string | null,
): boolean {
  const normalizedChange = normalizeFileChangePath(changePath, projectRoot).toLowerCase();
  const normalizedOpen = normalizeFileChangePath(openPath, projectRoot).toLowerCase();
  return Boolean(normalizedChange) && normalizedChange === normalizedOpen;
}

function unquoteGitStatusPath(path: string): string {
  const trimmed = path.trim();
  if (!trimmed.startsWith('"') || !trimmed.endsWith('"')) return trimmed;
  try {
    const parsed = JSON.parse(trimmed) as unknown;
    return typeof parsed === "string" ? parsed : trimmed;
  } catch {
    return trimmed.slice(1, -1);
  }
}

function statusFromGitCode(code: string): ChatFileChangeStatus | null {
  if (code.includes("R")) return "renamed";
  if (code.includes("D")) return "deleted";
  if (code.includes("A") || code === "??") return "added";
  if (code.includes("M")) return "modified";
  return null;
}

function parseGitStatusChanges(output: string, projectRoot?: string | null): ChatFileChange[] {
  const changes: ChatFileChange[] = [];
  for (const rawLine of output.split(/\r?\n/)) {
    if (!rawLine.trim()) continue;
    const match = rawLine.match(/^(.{2})\s+(.+)$/);
    if (!match) continue;
    const code = match[1];
    if (code === "!!") continue;
    const status = statusFromGitCode(code);
    if (!status) continue;
    const rawPath = match[2].includes(" -> ")
      ? match[2].split(" -> ").pop() ?? match[2]
      : match[2];
    const path = normalizeFileChangePath(unquoteGitStatusPath(rawPath), projectRoot);
    if (path) changes.push({ path, status, sourceTool: "git status" });
  }
  return changes;
}

function toolInputPath(input: Record<string, unknown> | null): string | null {
  return stringField(input, ["path", "file_path", "target_file", "notebook_path"]);
}

function statusFromCodexChangeType(change: Record<string, unknown>): ChatFileChangeStatus | null {
  const type = typeof change.type === "string" ? change.type : "";
  if (type === "add") return "added";
  if (type === "delete") return "deleted";
  if (type === "update") return typeof change.move_path === "string" && change.move_path.trim()
    ? "renamed"
    : "modified";
  return null;
}

function changesFromCodexOutput(
  output: Record<string, unknown> | null,
  sourceTool: string,
  projectRoot?: string | null,
): ChatFileChange[] {
  const rawChanges = output?.changes;
  if (!rawChanges || typeof rawChanges !== "object" || Array.isArray(rawChanges)) return [];
  const changes: ChatFileChange[] = [];
  for (const [rawPath, rawChange] of Object.entries(rawChanges as Record<string, unknown>)) {
    if (!rawPath || !rawChange || typeof rawChange !== "object" || Array.isArray(rawChange)) continue;
    const change = rawChange as Record<string, unknown>;
    const status = statusFromCodexChangeType(change);
    if (!status) continue;
    const path = normalizeFileChangePath(
      typeof change.move_path === "string" && change.move_path.trim() ? change.move_path : rawPath,
      projectRoot,
    );
    if (path) changes.push({ path, status, sourceTool });
  }
  return changes;
}

function changesFromWriteTool(
  block: Extract<ChatBlock, { kind: "tool" }>,
  projectRoot?: string | null,
): ChatFileChange[] {
  if (!isFileChangeTool(block.name) || block.output === undefined) return [];
  const output = parseToolBlockObject(block, "output");
  // A partial patch is an error AND may contain committed files. Never infer
  // these from the requested paths (including cancelled/unpublished targets).
  if (block.name === "WorkspacePatch") {
    return (Array.isArray(output?.results) ? output.results : []).flatMap((item): ChatFileChange[] => {
      if (item?.published !== true || typeof item.filePath !== "string") return [];
      const path = normalizeFileChangePath(item.filePath, projectRoot);
      return path ? [{ path, status: "modified", sourceTool: block.name }] : [];
    });
  }
  if (block.isError) return [];
  const input = parseToolBlockObject(block, "input");
  const codexChanges = changesFromCodexOutput(output, block.name, projectRoot);
  if (codexChanges.length > 0) return codexChanges;

  const outputPath = stringField(output, ["filePath", "path", "target_file", "notebook_path", "notebookPath", "outputPath"]);
  const path = normalizeFileChangePath(outputPath ?? toolInputPath(input) ?? "", projectRoot);
  if (!path) return [];

  const outputKind = stringField(output, ["type"]);
  const created = output?.created === true;
  const status: ChatFileChangeStatus = (
    (block.name === "write_file" && outputKind === "create")
    || (block.name === "commit_large_write" && outputKind === "create")
    || (block.name === "append_file" && created)
  )
    ? "added"
    : "modified";
  return [{ path, status, sourceTool: block.name }];
}

function changesFromShellTool(
  block: Extract<ChatBlock, { kind: "tool" }>,
  projectRoot?: string | null,
): ChatFileChange[] {
  if (!SHELL_TOOL_NAMES.has(block.name) || block.isError || block.output === undefined) return [];
  const input = parseToolBlockObject(block, "input");
  const command = stringField(input, ["command"]) ?? "";
  if (!/\bgit\b[^\r\n;&|]*\bstatus\b/i.test(command) || !/(?:--short|\s-s\b|--porcelain)/i.test(command)) {
    return [];
  }
  const output = parseToolBlockObject(block, "output");
  const stdout = stringField(output, ["stdout"]) ?? block.output;
  return parseGitStatusChanges(stdout, projectRoot);
}

function replCodeFromTool(block: Extract<ChatBlock, { kind: "tool" }>): string {
  const input = parseToolBlockObject(block, "input");
  return stringField(input, ["code", "script", "source", "command"]) ?? block.input ?? "";
}

function addReplPath(
  rawPath: string,
  paths: string[],
  seen: Set<string>,
  projectRoot?: string | null,
) {
  const cleaned = rawPath
    .trim()
    .replace(/\\(["'`])/g, "$1")
    .replace(/^[([{<]+/, "")
    .replace(/[)\],.;:]+$/, "");
  if (!cleaned || cleaned.includes("{") || cleaned.includes("}")) return;
  const path = normalizeFileChangePath(cleaned, projectRoot);
  if (!path || seen.has(path)) return;
  seen.add(path);
  paths.push(path);
}

function collectReplFilePaths(text: string, projectRoot?: string | null): string[] {
  if (!text) return [];
  const paths: string[] = [];
  const seen = new Set<string>();
  const masked = [...text];

  REPL_ABSOLUTE_FILE_RE.lastIndex = 0;
  let absoluteMatch: RegExpExecArray | null;
  while ((absoluteMatch = REPL_ABSOLUTE_FILE_RE.exec(text)) !== null) {
    addReplPath(absoluteMatch[0], paths, seen, projectRoot);
    const end = absoluteMatch.index + absoluteMatch[0].length;
    for (let index = absoluteMatch.index; index < end; index += 1) {
      masked[index] = " ";
    }
  }

  const relativeText = masked.join("");
  REPL_RELATIVE_FILE_RE.lastIndex = 0;
  let relativeMatch: RegExpExecArray | null;
  while ((relativeMatch = REPL_RELATIVE_FILE_RE.exec(relativeText)) !== null) {
    addReplPath(relativeMatch[0], paths, seen, projectRoot);
  }
  return paths;
}

function changesFromReplTool(
  block: Extract<ChatBlock, { kind: "tool" }>,
  projectRoot?: string | null,
): ChatFileChange[] {
  if (!REPL_TOOL_NAMES.has(block.name) || block.isError || block.output === undefined) return [];
  const code = replCodeFromTool(block);
  if (!REPL_WRITE_RE.test(code)) return [];

  const output = parseToolBlockObject(block, "output");
  const stdout = stringField(output, ["stdout"]);
  const stderr = stringField(output, ["stderr"]);
  const paths = collectReplFilePaths([code, stdout, stderr].filter(Boolean).join("\n"), projectRoot);
  return paths.map((path) => ({ path, status: "modified", sourceTool: block.name }));
}

function mergedStatus(
  previous: ChatFileChangeStatus | undefined,
  next: ChatFileChangeStatus,
): ChatFileChangeStatus {
  if (next === "deleted" || next === "renamed") return next;
  if (previous === "added" && next === "modified") return "added";
  return next;
}

function rememberFileChange(changes: Map<string, ChatFileChange>, next: ChatFileChange) {
  const previous = changes.get(next.path);
  changes.set(next.path, {
    ...previous,
    ...next,
    status: mergedStatus(previous?.status, next.status),
  });
}

function latestUserTurnIndex(turns: ChatTurn[]): number {
  for (let index = turns.length - 1; index >= 0; index -= 1) {
    if (turns[index].role === "user") return index;
  }
  return 0;
}

// File changes are scoped to the latest user request. That keeps the floating
// panel focused on "this turn" instead of accumulating old session history.
export function latestFileChangesFromTurns(
  turns: ChatTurn[],
  projectRoot?: string | null,
): ChatFileChange[] {
  const changes = new Map<string, ChatFileChange>();
  const start = latestUserTurnIndex(turns);
  for (const turn of turns.slice(start)) {
    if (turn.role !== "assistant") continue;
    for (const block of turn.blocks) {
      if (block.kind !== "tool") continue;
      for (const direct of changesFromWriteTool(block, projectRoot)) {
        rememberFileChange(changes, direct);
      }
      for (const shellChange of changesFromShellTool(block, projectRoot)) {
        rememberFileChange(changes, shellChange);
      }
      for (const replChange of changesFromReplTool(block, projectRoot)) {
        rememberFileChange(changes, replChange);
      }
    }
  }
  return [...changes.values()];
}

function attachmentTitleFromTurn(turn: ChatTurn): string {
  const attachments = turn.attachments ?? [];
  if (attachments.length === 0) return "";
  const labels = attachments
    .map((attachment) => attachment.path || attachment.name)
    .filter(Boolean);
  if (labels.length === 0) return "";
  return labels.length === 1 ? labels[0] : `${labels[0]} + ${labels.length - 1} files`;
}

// The fallback shows a slice of the raw request, so cut it where a reader would:
// at the first clause boundary. A blind 48-character cut leaves the sidebar
// holding half a sentence ("……给出一个投稿建议的PDF指").
// ASCII terminators only count when a space or the end follows them, so file
// names stay intact ("docs/analysis-report.md"); a preceding digit means a list
// marker or a decimal ("1. 优化字体 2. 去掉边栏"), not the end of a clause.
const CLAUSE_BOUNDARY = /[。！？；，、]|(?<![0-9])[.!?;](?=\s|$)|,(?=\s)/gu;
const MIN_CLAUSE_LENGTH = 6;

function firstClause(value: string): string {
  const line = value.split(/\r?\n/).map((item) => item.trim()).find(Boolean) ?? "";
  CLAUSE_BOUNDARY.lastIndex = 0;
  for (let match = CLAUSE_BOUNDARY.exec(line); match; match = CLAUSE_BOUNDARY.exec(line)) {
    // A boundary in the first few characters ("1. 优化…") is a list marker or an
    // interjection, not the end of the request.
    if (match.index >= MIN_CLAUSE_LENGTH) return line.slice(0, match.index);
  }
  return line;
}

export function titleFromTurns(turns: ChatTurn[]): string {
  const first = turns.find((turn) => turn.role === "user");
  if (!first) return "New chat";
  const text = textFromTurn(first).trim();
  const candidates = [
    text === "Attached context" ? "" : firstClause(text),
    attachmentTitleFromTurn(first),
    firstClause(transcriptFromTurn(first).trim()),
  ];
  for (const candidate of candidates) {
    const title = cleanChatTitle(candidate);
    if (title) return title;
  }
  return "New chat";
}

/// A generated title is refreshed once the conversation has clearly grown past
/// the single request it was named after.
export const TITLE_REFRESH_QUESTION_COUNT = 3;

// Letters and digits only, so a title that merely drops the request's commas
// is still recognised as a slice of it.
function titleKey(value: string): string {
  return value.replace(/[^\p{L}\p{N}]+/gu, "").toLowerCase();
}

/** Where a session's current title came from. Sessions written before titles
 * were tracked carry no marker, so they are classified by shape: a title that
 * is still a slice of the request is one generation never landed on. Titles cut
 * by an older fallback rule have to be recognised too, hence the prefix test. */
export function chatTitleProvenance(session: ChatSession): "user" | "auto" | "fallback" {
  if (session.titleSource === "user") return "user";
  if (session.titleSource === "auto") return "auto";
  const current = cleanChatTitle(session.title);
  if (!current) return "fallback";
  if (session.title === titleFromTurns(session.turns)) return "fallback";
  const firstUserTurn = session.turns.find((turn) => turn.role === "user");
  if (!firstUserTurn) return "auto";
  const key = titleKey(current);
  return key.length >= 8 && titleKey(textFromTurn(firstUserTurn)).startsWith(key)
    ? "fallback"
    : "auto";
}

/** Workflow conversations are named by the surface that owns them. */
function hasOwnedTitle(session: ChatSession): boolean {
  return session.ownerKind === "review_workflow"
    || Boolean(session.workflowRunId)
    || Boolean(session.workflowContextKey);
}

export function shouldRequestChatTitle(session: ChatSession, questionCount: number): boolean {
  if (questionCount < 1 || hasOwnedTitle(session) || session.remoteAgent) return false;
  const provenance = chatTitleProvenance(session);
  if (provenance === "user") return false;
  // A session the generator never reached keeps its raw-request fallback until
  // some later turn backfills it, so never stop at the first exchange.
  if (provenance === "fallback") return true;
  return questionCount >= TITLE_REFRESH_QUESTION_COUNT
    && (session.titleQuestionCount ?? 0) < TITLE_REFRESH_QUESTION_COUNT;
}

export function appendTextDelta(blocks: ChatBlock[], delta: string): ChatBlock[] {
  const copy = blocks.slice();
  const last = copy[copy.length - 1];
  if (last?.kind === "text") copy[copy.length - 1] = { ...last, text: last.text + delta };
  else copy.push({ kind: "text", text: delta });
  return copy;
}

export function appendThinkingDelta(blocks: ChatBlock[], delta: string): ChatBlock[] {
  const copy = blocks.slice();
  const last = copy[copy.length - 1];
  if (last?.kind === "thinking") {
    copy[copy.length - 1] = { ...last, thinking: last.thinking + delta };
  } else {
    copy.push({ kind: "thinking", thinking: delta });
  }
  return copy;
}

function normalizeSearchText(value: string): string {
  return value.toLowerCase().normalize("NFKD");
}

function compactSearchText(value: string): string {
  return value.replace(/[^a-z0-9]+/g, "");
}

function searchTokens(value: string): string[] {
  return value.split(/[^a-z0-9]+/).filter(Boolean);
}

function subsequenceScore(needle: string, haystack: string): number | null {
  let index = 0;
  let first = -1;
  let last = -1;
  let gaps = 0;
  for (let i = 0; i < haystack.length; i += 1) {
    if (haystack[i] !== needle[index]) continue;
    if (first < 0) first = i;
    if (last >= 0) gaps += i - last - 1;
    last = i;
    index += 1;
    if (index === needle.length) return 80 + first + gaps;
  }
  return null;
}

export function fuzzyScore(query: string, value: string): number | null {
  const needle = compactSearchText(normalizeSearchText(query.trim()));
  if (!needle) return 0;
  const haystack = normalizeSearchText(value);
  const compactHaystack = compactSearchText(haystack);
  if (!compactHaystack) return null;

  const tokens = searchTokens(haystack);
  const exactToken = tokens.findIndex((token) => token === needle);
  if (exactToken >= 0) return exactToken;

  const prefixToken = tokens.findIndex((token) => token.startsWith(needle));
  if (prefixToken >= 0) return 10 + prefixToken;

  const contiguous = compactHaystack.indexOf(needle);
  if (contiguous >= 0) return 30 + contiguous;

  const acronym = tokens.map((token) => token[0]).join("");
  if (acronym.startsWith(needle)) return 45;

  return subsequenceScore(needle, compactHaystack);
}

export function fuzzyMatch(query: string, value: string): boolean {
  return fuzzyScore(query, value) !== null;
}

type SessionGroup = { id: string; label: string; sessions: ChatSession[] };

export function groupSessionsByProject(
  sessions: ChatSession[],
  projects: DesktopProject[],
  language: Language = "en",
): SessionGroup[] {
  const names = new Map(projects.map((project) => [project.id, project.name]));
  const order = new Map(projects.map((project, index) => [project.id, index]));
  const grouped = new Map<string, ChatSession[]>();
  for (const session of sessions) {
    const list = grouped.get(session.projectId) ?? [];
    list.push(session);
    grouped.set(session.projectId, list);
  }
  return [...grouped.entries()]
    .sort(([left], [right]) => (order.get(left) ?? Number.MAX_SAFE_INTEGER) - (order.get(right) ?? Number.MAX_SAFE_INTEGER))
    .map(([projectId, projectSessions]) => ({
      id: projectId,
      label: names.get(projectId) ?? (projectId === "default"
        ? "SomniQ Desktop Workspace"
        : tr(language, "未知项目", "Unknown project", "Proyecto desconocido")),
      sessions: projectSessions.sort((left, right) =>
        Number(right.pinned) - Number(left.pinned) || right.updatedAt - left.updatedAt),
    }));
}
