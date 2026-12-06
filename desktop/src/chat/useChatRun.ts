// Run controller of the Chat controller stack. Owns turn execution and
// everything the backend session needs to run one: the streaming wiring
// (`useChatStream`), assistant-turn patching, backend-context sync/reset
// bookkeeping, context-window token accounting + notices, and the execution
// configuration surfaced in the header (status, model, permission). The
// cancellation-sensitive logic here is moved verbatim from the old Chat
// component — behaviour is unchanged, only its home is.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  chatCancel,
  chatContextTokens,
  chatModelOptions,
  chatModelSet,
  chatPermissionGet,
  chatPermissionRespond,
  chatPermissionSet,
  chatQuestionRespond,
  chatReasoningEffortGet,
  chatReasoningEffortSet,
  chatRewindToUserMessage,
  chatSessionLastModel,
  chatSetContext,
  chatStatus,
  chatSuggestTitle,
  isTauri,
  onChatUiSessionUpdated,
  projectBriefReview,
  projectIntentObserve,
  remoteAgentChatCancel,
  remoteAgentChatSend,
  remoteAgentModelOptions,
  remoteAgentModelSet,
  reviewWorkflowDiscuss,
  type ChatSendRequest,
  type ChatTitleRequest,
} from "../api/tauri";
import { tr, useStore } from "../store";
import { isImageGenerationModel } from "../imageModels";
import type {
  ChatAttachment, ChatModelOption, ChatReasoningEffortView, ChatStatus, ChatTurn, PermissionModeView,
} from "../types";
import { CHAT_COPY } from "./i18n";
import {
  cleanChatTitle,
  patchLastAssistantTurn,
  patchToolOwnerTurn,
  interruptPendingTools,
  shouldRequestChatTitle,
  textFromTurn,
  finalReplyFromTurn,
} from "./model";
import type { ChatSession } from "./types";
import { useChatStream } from "./useChatStream";
import { formatUserFacingError } from "../errorMessage";
import { onChatModelsUpdated } from "../modelEvents";
import { notifyProjectBriefUpdated } from "./ProjectBriefCard";
import {
  isUserQuestion,
  needsPluginContinuation,
  openPlanSteps,
  PLUGIN_CONTINUATION_ORIGIN,
  pluginContinuationLabel,
  pluginContinuationPrompt,
} from "./pluginContinuation";
import { awaitAskedTurn, hasAskedTurn, pluginAskPrompt, settleAskedTurn, PLUGIN_ASK_ORIGIN, type PluginAskRequest, type PluginAskResult } from "./pluginChatBridge";
import {
  assistantTurn,
  completedAssistantBlocks,
  continueStoppedPrompt,
  contextForRetry,
  deferHeavyUiWork,
  emptyAssistantResponse,
  estimateTokens,
  formatCompactTokens,
  needsBackendContextReset,
  outgoingMessage,
  ringTokens,
  userTurn,
  visibleTurnError,
  type ContextNotice,
  type ContextOverride,
} from "./chatRunHelpers";

export interface PreparedPluginEvents {
  events: NonNullable<ChatSendRequest["pluginEvents"]>;
  /** Remove these exact updates once the turn is ready to send. */
  confirm: () => Promise<void>;
}

interface UseChatRunArgs {
  prepareEditorContext?: (projectId: string) => Promise<ChatSendRequest["editorContext"]>;
  /** Peek pending plugin updates and return a confirm callback to take them once ready to send. */
  preparePluginEvents?: (projectId: string) => Promise<PreparedPluginEvents | undefined>;
  materializeCurrentSession?: () => ChatSession | null;
  currentId: string;
  currentSession: ChatSession | null;
  currentSessionRef: React.MutableRefObject<ChatSession | null>;
  allSessionsRef: React.MutableRefObject<ChatSession[]>;
  patchTurns: (id: string, fn: (turns: ChatTurn[]) => ChatTurn[]) => void;
  updateSession: (id: string, fn: (session: ChatSession) => ChatSession) => void;
  setEditingTurnId: (id: string | null) => void;
}

const MAX_TITLE_ATTEMPTS = 4;
const MAX_TITLE_REQUEST_TEXT = 4000;
const MAX_TITLE_ANSWER_TEXT = 1500;
const MAX_TITLE_FOLLOW_UPS = 4;
/** 100 ms apart: how long a plugin follow-up waits for the finished run to
 * release the session before giving up. */
const PLUGIN_CONTINUATION_ATTEMPTS = 100;

/** Assemble the evidence the backend titles a conversation from: the anchor
 * request with its attachments, the answer to it, and the later questions that
 * show where a long conversation actually went. */
function titleRequestFromTurns(turns: ChatTurn[]): ChatTitleRequest | null {
  const userTurns = turns.filter(isUserQuestion);
  const first = userTurns[0];
  if (!first) return null;
  const user = textFromTurn(first).trim().slice(0, MAX_TITLE_REQUEST_TEXT);
  const attachments = (first.attachments ?? [])
    .map((attachment) => attachment.path || attachment.name)
    .filter((label): label is string => Boolean(label));
  if (!user && attachments.length === 0) return null;
  const answer = turns.find((turn) => (
    turn.role === "assistant" && !turn.error && !turn.stopped && textFromTurn(turn).trim()
  ));
  const followUps = userTurns
    .slice(1)
    .map((turn) => textFromTurn(turn).trim())
    .filter(Boolean)
    .slice(-MAX_TITLE_FOLLOW_UPS)
    .map((text) => text.slice(0, MAX_TITLE_REQUEST_TEXT));
  return {
    user,
    assistant: answer ? textFromTurn(answer).trim().slice(0, MAX_TITLE_ANSWER_TEXT) : "",
    attachments: attachments.slice(0, 6),
    followUps,
  };
}

// Shown when no model is running that exposes a reasoning tier (browser
// preview, remote agents, or a backend that reports the model as unsupported).
const REASONING_UNSUPPORTED: ChatReasoningEffortView = {
  supported: false,
  applied: false,
  effort: "high",
  options: [],
  transport: "unsupported",
};

function workflowRunIdForSession(session: ChatSession) {
  if (session.workflowRunId?.trim()) return session.workflowRunId;
  const key = session.workflowContextKey ?? "";
  return key.startsWith("review-workflow:")
    ? key.slice("review-workflow:".length)
    : null;
}

export function useChatRun({
  prepareEditorContext,
  preparePluginEvents,
  materializeCurrentSession,
  currentId,
  currentSession,
  currentSessionRef,
  allSessionsRef,
  patchTurns,
  updateSession,
  setEditingTurnId,
}: UseChatRunArgs) {
  const language = useStore((state) => state.language);
  const copy = CHAT_COPY[language];
  const setError = useStore((state) => state.setError);

  const [status, setStatus] = useState<ChatStatus | null>(null);
  const [permission, setPermission] = useState<PermissionModeView | null>(null);
  const [permissionBusy, setPermissionBusy] = useState(false);
  const [modelOptions, setModelOptions] = useState<ChatModelOption[]>([]);
  const [configuredModel, setConfiguredModel] = useState<string | null>(null);
  const [modelBusy, setModelBusy] = useState(false);
  const [reasoning, setReasoning] = useState<ChatReasoningEffortView>(REASONING_UNSUPPORTED);
  const [reasoningBusy, setReasoningBusy] = useState(false);
  // Status and catalog refreshes can overlap during startup, session switches,
  // and Settings model updates. Only the newest request may update shared UI
  // state; otherwise a slower stale failure can hide the current model picker.
  const statusRequestIdRef = useRef(0);
  const modelOptionsRequestIdRef = useRef(0);
  // Visible history survives compaction. Keep a live pin here and persist the
  // same backend value on the ChatSession for reloads and app restarts.
  const [contextOverrides, setContextOverrides] = useState<Map<string, ContextOverride>>(() => new Map());
  const [contextNotice, setContextNotice] = useState<ContextNotice | null>(null);
  const [estimatedContext, setEstimatedContext] = useState<{ sessionId: string; tokens: number }>({
    sessionId: "",
    tokens: 0,
  });

  const titleRequests = useRef(new Set<string>());
  const titleAttempts = useRef(new Map<string, number>());
  const intentRequests = useRef(new Set<string>());
  const pendingActivityReviews = useRef(new Map<string, {
    projectId: string;
    userTurnId: string;
    compactionBudget: number;
  }>());
  const activityReviewRequests = useRef(new Set<string>());
  const compactedActivitySessions = useRef(new Set<string>());
  const sendLocks = useRef(new Set<string>());
  // Assigned below `beginRun`, which `onComplete` cannot depend on directly.
  const pluginContinuation = useRef<(sessionId: string) => void>(() => undefined);
  // Context repair can await while the user presses Stop. A monotonically
  // increasing token lets Stop release the composer without an old send's
  // finally block deleting a newer send's lock later.
  const sendLockGenerations = useRef(new Map<string, number>());
  const syncedTurnIds = useRef(new Map<string, Set<string>>());
  const backendContextNeedsReset = useRef(new Set<string>());
  const unsavedBackendTurns = useRef(new Map<string, ChatTurn[]>());
  const contextHydrationRequests = useRef(new Set<string>());
  const contextOverridesRef = useRef(contextOverrides);
  contextOverridesRef.current = contextOverrides;

  const acquireSendLock = useCallback((sessionId: string): number | null => {
    if (sendLocks.current.has(sessionId)) return null;
    const generation = (sendLockGenerations.current.get(sessionId) ?? 0) + 1;
    sendLockGenerations.current.set(sessionId, generation);
    sendLocks.current.add(sessionId);
    return generation;
  }, []);

  const releaseSendLock = useCallback((sessionId: string, generation: number) => {
    if (sendLockGenerations.current.get(sessionId) !== generation) return;
    sendLocks.current.delete(sessionId);
  }, []);

  const cancelSendLock = useCallback((sessionId: string) => {
    sendLockGenerations.current.set(
      sessionId,
      (sendLockGenerations.current.get(sessionId) ?? 0) + 1,
    );
    sendLocks.current.delete(sessionId);
  }, []);

  useEffect(() => {
    setContextNotice((notice) => notice && notice.sessionId === currentId ? notice : null);
  }, [currentId]);

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    void onChatUiSessionUpdated((event) => {
      if (
        event.operation !== "saved"
        || event.assistantComplete !== true
        || !event.latestUserTurnId
      ) return;
      const pending = pendingActivityReviews.current.get(event.sessionId);
      if (!pending || pending.userTurnId !== event.latestUserTurnId) return;
      if (event.contextTokens == null) return;
      if (event.contextTokensUserTurnId !== pending.userTurnId) return;
      pendingActivityReviews.current.delete(event.sessionId);
      const requestKey = `${pending.projectId}:${pending.userTurnId}`;
      if (activityReviewRequests.current.has(requestKey)) return;
      activityReviewRequests.current.add(requestKey);
      const compacted = compactedActivitySessions.current.delete(event.sessionId);
      void projectBriefReview(pending.projectId, {
        sessionId: event.sessionId,
        contextTokens: event.contextTokens,
        compactionBudget: pending.compactionBudget,
        compacted,
      })
        .then(notifyProjectBriefUpdated)
        .catch(() => undefined)
        .finally(() => activityReviewRequests.current.delete(requestKey));
    }).then((next) => {
      if (active) unlisten = next;
      else next();
    }).catch(() => undefined);
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const markBackendContextSynced = useCallback((sessionId: string, turnsToMark: ChatTurn[]) => {
    const known = syncedTurnIds.current.get(sessionId) ?? new Set<string>();
    for (const turn of turnsToMark) known.add(turn.id);
    syncedTurnIds.current.set(sessionId, known);
  }, []);

  const patchAssistant = useCallback((
    sessionId: string,
    fn: (turn: ChatTurn) => ChatTurn,
    afterPatch?: (turns: ChatTurn[]) => void,
  ) => {
    patchTurns(sessionId, (turns) => {
      const copy = patchLastAssistantTurn(turns, fn);
      if (afterPatch) afterPatch(copy);
      return copy;
    });
  }, [patchTurns]);

  const patchToolTurn = useCallback((
    sessionId: string,
    toolId: string | undefined,
    fn: (turn: ChatTurn) => ChatTurn,
  ) => {
    patchTurns(sessionId, (turns) => patchToolOwnerTurn(turns, toolId, fn));
  }, [patchTurns]);

  const suggestTitle = useCallback((sessionId: string, nextTurns: ChatTurn[]) => {
    if (!isTauri() || titleRequests.current.has(sessionId)) return;
    const session = allSessionsRef.current.find((item) => item.id === sessionId);
    if (!session) return;
    // A long conversation loads only its recent turns, so the visible user
    // turns undercount the questions asked. The refresh gate needs the real one.
    const questionCount = (session.questionCountBeforeLoadedTurns ?? 0)
      + nextTurns.filter(isUserQuestion).length;
    if (!shouldRequestChatTitle(session, questionCount)) return;
    // Generation can fail for reasons that outlive one turn (provider outage,
    // an interrupted background turn). Retrying every turn forever would just
    // repeat the failure, so cap the attempts for this app run.
    const attempts = titleAttempts.current.get(sessionId) ?? 0;
    if (attempts >= MAX_TITLE_ATTEMPTS) return;
    const request = titleRequestFromTurns(nextTurns);
    if (!request) return;
    titleRequests.current.add(sessionId);
    titleAttempts.current.set(sessionId, attempts + 1);
    void chatSuggestTitle(request)
      .then((title) => {
        const trimmed = cleanChatTitle(title);
        if (!trimmed) return;
        updateSession(sessionId, (current) => (
          // Re-check against the live session: a rename typed while the request
          // was in flight owns the title.
          shouldRequestChatTitle(current, questionCount)
            ? { ...current, title: trimmed, titleSource: "auto", titleQuestionCount: questionCount }
            : current
        ));
      })
      .catch(() => undefined)
      .finally(() => {
        titleRequests.current.delete(sessionId);
      });
  }, [allSessionsRef, updateSession]);

  const syncProjectContinuity = useCallback((sessionId: string, nextTurns: ChatTurn[]) => {
    if (!isTauri()) return;
    const session = allSessionsRef.current.find((item) => item.id === sessionId);
    const projectId = session?.projectId;
    if (!projectId || session.remoteAgent) return;
    const userTurns = nextTurns.filter(isUserQuestion);
    const latestUser = userTurns[userTurns.length - 1];
    const newestObservation = latestUser
      ? { id: latestUser.id, text: textFromTurn(latestUser).trim() }
      : null;
    if (newestObservation) {
      const requestKey = `${sessionId}:${newestObservation.id}`;
      if (!intentRequests.current.has(requestKey)) {
        intentRequests.current.add(requestKey);
        pendingActivityReviews.current.set(sessionId, {
          projectId,
          userTurnId: newestObservation.id,
          compactionBudget: status?.compactionBudget ?? status?.contextWindow ?? 0,
        });
        void projectIntentObserve(projectId, sessionId, [newestObservation])
          .then(() => {
            notifyProjectBriefUpdated();
          })
          .catch(() => {
            intentRequests.current.delete(requestKey);
          });
      }
    }
  }, [allSessionsRef, status?.compactionBudget, status?.contextWindow]);

  const onComplete = useCallback((sessionId: string, reply: string) => {
    let settledAsk = false;
    patchAssistant(
      sessionId,
      (turn) => {
        const hasAssistantContent = turn.blocks.some((block) => (
          (block.kind === "text" && block.text.trim())
          || (block.kind === "thinking" && block.thinking.trim())
        ));
        // A successful invoke with neither final text nor streamed thinking is
        // an abnormal/empty termination, not a successful empty answer.
        if (!reply.trim() && !hasAssistantContent) {
          return {
            ...turn,
            streaming: false,
            error: emptyAssistantResponse(),
            stopped: false,
          };
        }
        return {
          ...turn,
          blocks: completedAssistantBlocks(turn, reply),
          streaming: false,
          error: undefined,
          stopped: false,
        };
      },
      (nextTurns) => {
        if (hasAskedTurn(sessionId)) {
          settledAsk = true;
          const last = nextTurns[nextTurns.length - 1];
          settleAskedTurn(sessionId, last?.error
            ? { status: "failed", reply: "", error: last.error }
            : { status: "done", reply: last ? finalReplyFromTurn(last) || textFromTurn(last) : reply });
        }
        markBackendContextSynced(sessionId, nextTurns);
        suggestTitle(sessionId, nextTurns);
        syncProjectContinuity(sessionId, nextTurns);
        if (needsPluginContinuation(nextTurns)) pluginContinuation.current(sessionId);
      },
    );
    if (!settledAsk && hasAskedTurn(sessionId)) {
      settleAskedTurn(sessionId, { status: "done", reply });
    }
  }, [markBackendContextSynced, patchAssistant, suggestTitle, syncProjectContinuity]);

  const onError = useCallback((
    sessionId: string,
    error: string,
    stopped: boolean,
    sessionPreserved?: boolean,
  ) => {
    // A build/panic/pre-worker failure has no authoritative backend copy of
    // the UI's just-added user turn. Reconcile it before the next send so it
    // cannot disappear from model context.
    const needsBackendRepair = sessionPreserved === false;
    if (needsBackendRepair) backendContextNeedsReset.current.add(sessionId);
    const visibleError = visibleTurnError(error, stopped);
    settleAskedTurn(sessionId, visibleError || !stopped
      ? { status: "failed", reply: "", error: visibleError ?? error }
      : { status: "stopped", reply: "" });
    patchAssistant(
      sessionId,
      (turn) => {
        // A late rejected invoke can arrive after the backend's authoritative
        // chat-error event. Do not let the subsequent expected cancellation
        // overwrite that real error with an empty stopped state.
        const nextError = visibleError ?? (stopped ? turn.error : undefined);
        return {
          ...turn,
          // No result will come for a call the ended turn never answered.
          blocks: interruptPendingTools(turn.blocks),
          streaming: false,
          error: nextError,
          stopped: stopped && !nextError,
        };
      },
      needsBackendRepair
        ? (turns) => {
          const assistantIndex = turns.length - 1;
          const user = turns[assistantIndex - 1];
          const assistant = turns[assistantIndex];
          if (user?.role === "user" && assistant?.role === "assistant") {
            unsavedBackendTurns.current.set(sessionId, [user, assistant]);
          }
        }
        : undefined,
    );
  }, [patchAssistant]);

  // Pin the ContextRing to an authoritative backend token count — reported
  // after every turn (real usage) and after compaction — anchored at the
  // current turn count so later turns still accrue on top. Same override the
  // `/compact` path uses; the anchor guard in `ringTokens` self-heals if the
  // transcript is later truncated.
  const applyContextTokens = useCallback((sessionId: string, tokens: number) => {
    const session = allSessionsRef.current.find((item) => item.id === sessionId);
    const anchor = session ? session.turns.length : 0;
    setContextOverrides((prev) => new Map(prev).set(sessionId, { tokens, anchor }));
    updateSession(sessionId, (item) => {
      const contextTokensUserTurnId = [...item.turns]
        .reverse()
        .find((turn) => turn.role === "user")?.id;
      return item.contextTokens === tokens
        && item.contextTokensUserTurnId === contextTokensUserTurnId
        ? item
        : { ...item, contextTokens: tokens, contextTokensUserTurnId };
    });
  }, [allSessionsRef, updateSession]);

  const handleContextCompacted = useCallback((sessionId: string, tokensAfter: number) => {
    compactedActivitySessions.current.add(sessionId);
    applyContextTokens(sessionId, tokensAfter);
    // useChatStream already records the compaction in the conversation.
    // Clear the resolved warning instead of showing a duplicate popup.
    setContextNotice((notice) => notice?.sessionId === sessionId ? null : notice);
  }, [applyContextTokens]);

  const handleContextWarning = useCallback((event: {
    sessionId: string;
    usedTokens: number;
    contextWindow?: number | null;
    compactionBudget?: number | null;
  }) => {
    const budget = event.compactionBudget ?? event.contextWindow ?? status?.compactionBudget ?? status?.contextWindow ?? null;
    const pct = budget && budget > 0 ? Math.round((event.usedTokens / budget) * 100) : null;
    setContextNotice({
      kind: "warning",
      sessionId: event.sessionId,
      message: tr(
        language,
        "上下文已接近自动压缩预算。",
        "Context is close to the auto-compact budget.",
        "El contexto está cerca del presupuesto de compactación automática.",
      ),
      detail: budget
        ? `${formatCompactTokens(event.usedTokens)} / ${formatCompactTokens(budget)} tokens${pct != null ? ` (${pct}%)` : ""}${tr(language, "。", ".", ".")}`
        : tr(
          language,
          `上下文中有 ${formatCompactTokens(event.usedTokens)} tokens。`,
          `${formatCompactTokens(event.usedTokens)} tokens in context.`,
          `${formatCompactTokens(event.usedTokens)} tokens en el contexto.`,
        ),
      createdAt: Date.now(),
    });
  }, [language, status?.compactionBudget, status?.contextWindow]);

  // Current ring value for a session, so the compaction notice can report how
  // much context was freed (before → after).
  const readContextTokens = useCallback((sessionId: string): number | null => {
    const session = allSessionsRef.current.find((item) => item.id === sessionId);
    if (!session) return null;
    return contextOverridesRef.current.get(sessionId)?.tokens
      ?? session.contextTokens
      ?? ringTokens(session.turns, undefined);
  }, [allSessionsRef]);

  const { run, stop, runningSessionIds } = useChatStream({
    language,
    patchAssistant,
    patchToolTurn,
    onComplete,
    onError,
    onContextCompacted: handleContextCompacted,
    onContextTokens: applyContextTokens,
    onContextWarning: handleContextWarning,
    getContextTokens: readContextTokens,
  });
  const runningSessionIdsRef = useRef(runningSessionIds);
  runningSessionIdsRef.current = runningSessionIds;

  const currentChatBusy = runningSessionIds.has(currentId);
  const turns = currentSession?.turns ?? [];
  const currentContextOverride = contextOverrides.get(currentId);
  const authoritativeContextTokens = currentContextOverride?.tokens ?? currentSession?.contextTokens;
  const estimatedTokens = authoritativeContextTokens
    ?? (estimatedContext.sessionId === currentId ? estimatedContext.tokens : 0);
  const contextMax = status?.ready
    ? (status.contextWindow ?? status.compactionBudget ?? null)
    : null;
  const currentContextNotice = contextNotice?.sessionId === currentId ? contextNotice : null;
  const dismissContextNotice = useCallback(() => {
    setContextNotice((notice) => notice?.sessionId === currentId ? null : notice);
  }, [currentId]);

  useEffect(() => {
    if (authoritativeContextTokens != null) {
      setEstimatedContext({ sessionId: currentId, tokens: authoritativeContextTokens });
      return;
    }
    setEstimatedContext((current) => current.sessionId === currentId
      ? current
      : { sessionId: currentId, tokens: 0 });
    return deferHeavyUiWork(() => {
      setEstimatedContext({ sessionId: currentId, tokens: estimateTokens(turns) });
    });
  }, [authoritativeContextTokens, currentId, turns]);

  // Hydrate chats saved before `contextTokens` was part of the UI projection.
  // Without this, a reload falls back to the complete visible transcript even
  // if the backend had already compacted its separate execution session.
  useEffect(() => {
    if (
      !isTauri()
      || !currentSession
      || Boolean(currentSession.remoteAgent)
      || Boolean(workflowRunIdForSession(currentSession))
      || currentSession.contextTokens != null
      || currentChatBusy
      || contextHydrationRequests.current.has(currentSession.id)
    ) return;
    contextHydrationRequests.current.add(currentSession.id);
    let disposed = false;
    void chatContextTokens(currentSession.id, currentSession.projectId)
      .then((tokens) => {
        if (!disposed && tokens != null) applyContextTokens(currentSession.id, tokens);
      })
      .catch(() => {
        contextHydrationRequests.current.delete(currentSession.id);
      });
    return () => {
      disposed = true;
    };
  }, [applyContextTokens, currentChatBusy, currentSession, currentSession?.contextTokens]);

  const refreshStatus = useCallback((model?: string | null) => {
    const requestId = ++statusRequestIdRef.current;
    if (!isTauri()) {
      setStatus({ ready: true, model: copy.previewModel, provider: copy.browserProvider });
      return;
    }
    const request = model ? chatModelSet(model, false) : chatStatus();
    request
      .then((nextStatus) => {
        if (requestId === statusRequestIdRef.current) setStatus(nextStatus);
      })
      .catch((error) => {
        if (requestId === statusRequestIdRef.current) {
          setStatus({ ready: false, message: formatUserFacingError(error, language) });
        }
      });
  }, [copy.browserProvider, copy.previewModel, language]);

  const refreshModelOptions = useCallback(() => {
    const requestId = ++modelOptionsRequestIdRef.current;
    if (!isTauri()) {
      setModelOptions([]);
      setConfiguredModel(null);
      return;
    }
    chatModelOptions()
      .then((opts) => {
        if (requestId !== modelOptionsRequestIdRef.current) return;
        setModelOptions(opts.options);
        setConfiguredModel(opts.current?.trim() || null);
      })
      .catch(() => {
        // A transient IPC/backend failure must not erase a catalog that was
        // already usable. The next refresh can replace it after recovery.
      });
  }, []);

  // A session without a pinned model still runs one — the configured executor —
  // so leave the empty case to the backend instead of hiding the pill.
  const refreshReasoning = useCallback((model?: string | null) => {
    if (!isTauri()) {
      setReasoning(REASONING_UNSUPPORTED);
      return;
    }
    chatReasoningEffortGet(model).then(setReasoning).catch(() => {
      setReasoning(REASONING_UNSUPPORTED);
    });
  }, []);

  useEffect(() => {
    if (currentSession?.remoteAgent) {
      let disposed = false;
      const binding = currentSession.remoteAgent;
      // Invalidate local refreshes that may still be resolving for the session
      // we just left, so they cannot overwrite the remote model selection.
      statusRequestIdRef.current += 1;
      modelOptionsRequestIdRef.current += 1;
      setConfiguredModel(null);
      setStatus({
        ready: true,
        model: currentSession.model ?? `${binding.nodeName} Agent`,
        provider: tr(useStore.getState().language, "远程电脑", "Remote computer", "Equipo remoto"),
      });
      setPermission(null);
      setModelOptions([]);
      setReasoning(REASONING_UNSUPPORTED);
      if (!isTauri()) return () => { disposed = true; };
      setModelBusy(true);
      void remoteAgentModelOptions(binding.nodeId, binding.projectId, binding.sessionId)
        .then((selection) => {
          if (disposed) return;
          setModelOptions(selection.options);
          setStatus({
            ready: true,
            model: selection.model ?? `${binding.nodeName} Agent`,
            provider: tr(useStore.getState().language, "远程电脑", "Remote computer", "Equipo remoto"),
          });
          const selectedModel = selection.model ?? null;
          if (selectedModel !== (currentSession.model ?? null)) {
            updateSession(currentSession.id, (session) => ({
              ...session,
              model: selectedModel,
            }));
          }
        })
        .catch((error) => {
          if (!disposed) setError(String(error));
        })
        .finally(() => {
          if (!disposed) setModelBusy(false);
        });
      return () => {
        disposed = true;
      };
    }
    refreshStatus(currentSession?.model ?? null);
    if (!isTauri()) {
      setPermission({
        mode: "danger-full-access",
        label: copy.permissionLabels["danger-full-access"],
        description: copy.previewPermissionDescription,
      });
      return;
    }
    chatPermissionGet(currentId, currentSessionRef.current?.projectId).then(setPermission).catch(() => setPermission(null));
    refreshModelOptions();
  }, [
    copy.permissionLabels,
    copy.previewPermissionDescription,
    currentId,
    currentSession?.id,
    currentSession?.model,
    currentSession?.projectId,
    currentSession?.remoteAgent,
    refreshModelOptions,
    refreshStatus,
    setError,
    updateSession,
  ]);

  useEffect(() => onChatModelsUpdated(() => {
    if (currentSessionRef.current?.remoteAgent) return;
    refreshModelOptions();
    refreshStatus(currentSessionRef.current?.model ?? null);
  }), [refreshModelOptions, refreshStatus, currentSessionRef]);

  // Chats saved before sessions pinned their model have none, and would keep
  // following the app-wide default that other chats change. Recover the model
  // each one actually last ran on from the usage ledger, once per session.
  const legacyModelLookups = useRef(new Set<string>());
  const legacySessionId = currentSession
    && !currentSession.model
    && !currentSession.remoteAgent
    && ((currentSession.turnCount ?? 0) > 0 || currentSession.turns.length > 0)
    ? currentSession.id
    : null;
  useEffect(() => {
    if (!legacySessionId || !isTauri() || legacyModelLookups.current.has(legacySessionId)) return;
    legacyModelLookups.current.add(legacySessionId);
    void Promise.resolve()
      .then(() => chatSessionLastModel(legacySessionId))
      .then((model) => {
        if (!model) return;
        // Not a user edit, so the sidebar order (updatedAt) stays put.
        updateSession(legacySessionId, (session) => (session.model ? session : { ...session, model }));
      })
      .catch(() => {
        // Without a ledger row the chat keeps the default; its next send pins it.
      });
  }, [legacySessionId, updateSession]);

  const activeModel = currentSession?.model || status?.model || configuredModel || null;

  // Reasoning capability belongs to the model the session actually runs, which
  // is the composer's model once one is pinned and the configured executor
  // before that. Keying the refresh on it covers session switches, model
  // switches, and the status roundtrip of a brand-new chat alike.
  useEffect(() => {
    if (currentSession?.remoteAgent) return;
    refreshReasoning(activeModel);
  }, [activeModel, currentSession?.remoteAgent, refreshReasoning]);

  // Options for the header model dropdown — the verified models from Settings,
  // plus the active model so the select never renders blank (e.g. a custom id,
  // an unverified running model, or the browser preview).
  const modelSelectOptions = useMemo(() => {
    const items = modelOptions.filter((option) => !isImageGenerationModel(option.value)).map((option) => ({
      value: option.value,
      label: option.label,
      description: option.description ?? null,
    }));
    const current = activeModel;
    if (current && !items.some((item) => item.value === current)) {
      items.unshift({ value: current, label: current, description: null });
    }
    return items;
  }, [activeModel, modelOptions]);

  // Only meaningful to switch when there is more than the running model on offer.
  const canSwitchModel = modelSelectOptions.length > 1;

  const changeModel = useCallback(async (model: string) => {
    if (!model || !currentSession) return;
    if (currentSession.remoteAgent) {
      if (model === activeModel) return;
      setModelBusy(true);
      try {
        const binding = currentSession.remoteAgent;
        const selection = await remoteAgentModelSet(
          binding.nodeId,
          binding.projectId,
          binding.sessionId,
          model,
        );
        setModelOptions(selection.options);
        setStatus({
          ready: true,
          model: selection.model ?? model,
          provider: tr(useStore.getState().language, "远程电脑", "Remote computer", "Equipo remoto"),
        });
        updateSession(currentSession.id, (session) => ({
          ...session,
          model: selection.model ?? model,
          updatedAt: Date.now(),
        }));
      } catch (error) {
        setError(String(error));
      } finally {
        setModelBusy(false);
      }
      return;
    }
    if (!isTauri()) {
      statusRequestIdRef.current += 1;
      updateSession(currentSession.id, (session) => ({ ...session, model, updatedAt: Date.now() }));
      setStatus({ ready: true, model, provider: "Browser" });
      return;
    }
    const requestId = ++statusRequestIdRef.current;
    setModelBusy(true);
    try {
      // An explicit choice also becomes the default for new chats and app
      // restarts. Restoring an existing session above remains non-persistent.
      const nextStatus = await chatModelSet(model, true);
      if (requestId === statusRequestIdRef.current) setStatus(nextStatus);
      updateSession(currentSession.id, (session) => ({
        ...session,
        model: nextStatus.model ?? model,
        updatedAt: Date.now(),
      }));
    } catch (error) {
      setError(String(error));
    } finally {
      setModelBusy(false);
    }
  }, [activeModel, currentSession, setError, updateSession]);

  const changeReasoningEffort = useCallback(async (effort: string) => {
    if (!reasoning.supported || effort === reasoning.effort || !isTauri()) return;
    setReasoningBusy(true);
    try {
      // The answer describes the running model, so it can replace the view
      // wholesale — no need to carry `supported` over from the stale state.
      setReasoning(await chatReasoningEffortSet(effort, activeModel));
    } catch (error) {
      setError(String(error));
    } finally {
      setReasoningBusy(false);
    }
  }, [activeModel, reasoning.effort, reasoning.supported, setError]);

  const changePermission = useCallback(async (mode: string) => {
    if (!isTauri()) {
      const label = copy.permissionLabels[mode] ?? mode;
      setPermission({ mode, label, description: "" });
      return;
    }
    setPermissionBusy(true);
    try {
      setPermission(await chatPermissionSet(currentId, mode));
    } catch (error) {
      setError(String(error));
    } finally {
      setPermissionBusy(false);
    }
  }, [copy.permissionLabels, currentId, setError]);

  const respondPermission = useCallback(async (promptId: string, allow: boolean) => {
    if (!isTauri()) return;
    try {
      await chatPermissionRespond(promptId, allow);
    } catch (error) {
      setError(String(error));
    }
  }, [setError]);

  const respondQuestion = useCallback(async (toolUseId: string, answer: string) => {
    if (!isTauri()) return;
    try {
      await chatQuestionRespond(toolUseId, answer);
    } catch (error) {
      setError(String(error));
      throw error;
    }
  }, [setError]);

  const beginRun = useCallback(async (
    session: ChatSession,
    prefix: ChatTurn[],
    text: string,
    attached: ChatAttachment[],
    resetContext = false,
    promptOverride?: string | ChatSendRequest,
    rewindFromUser?: ChatTurn,
    origin?: ChatTurn["origin"],
    originPlugin?: ChatTurn["originPlugin"],
  ) => {
    // Render the submitted turn before *any* asynchronous preparation. Reading
    // a path attachment and rebuilding an edited/retried backend context can
    // both take noticeable time; holding this patch until they finish makes a
    // send look like it was ignored. The streaming assistant placeholder also
    // makes the composer enter its busy/Stop state immediately.
    const expectedLock = sendLockGenerations.current.get(session.id);
    patchTurns(session.id, () => [...prefix, { ...userTurn(text, attached, origin), ...(originPlugin ? { originPlugin } : {}) }, assistantTurn()]);
    if (origin !== PLUGIN_ASK_ORIGIN) {
      updateSession(session.id, (item) => ({ ...item, draft: "", draftAttachments: [] }));
      setEditingTurnId(null);
    }

    if (!isTauri()) {
      patchAssistant(session.id, (turn) => ({
        ...turn,
        blocks: [{ kind: "text", text: copy.previewResponse }],
        streaming: false,
      }));
      if (hasAskedTurn(session.id)) {
        settleAskedTurn(session.id, { status: "done", reply: copy.previewResponse });
      }
      return;
    }
    const shouldResetContext = backendContextNeedsReset.current.has(session.id)
      || needsBackendContextReset(session.turns, prefix, resetContext);
    try {
      if (session.remoteAgent) {
        if (attached.length > 0) {
          throw new Error(tr(
            language,
            "远程 Agent 对话暂不支持附件。",
            "Remote agent chats don't support attachments yet.",
            "El chat con el agente remoto aún no admite adjuntos.",
          ));
        }
        const prompt = typeof promptOverride === "string"
          ? promptOverride
          : promptOverride?.text ?? text;
        const binding = session.remoteAgent;
        await run(session.id, prompt, {
          send: (_sessionId, message) => remoteAgentChatSend({
            nodeId: binding.nodeId,
            localSessionId: session.id,
            projectId: binding.projectId,
            remoteSessionId: binding.sessionId,
            message: typeof message === "string" ? message : message.text,
          }),
          cancel: (localSessionId) => remoteAgentChatCancel(localSessionId),
        });
        return;
      }
      const basePrompt = typeof promptOverride === "string"
        ? { text: promptOverride }
        : promptOverride ?? (await outgoingMessage(text, attached));
      // A chat keeps the model it first ran on. Without a pin it would follow
      // the app-wide default, which changes whenever *another* chat picks a
      // model — an old DeepSeek conversation would silently continue on GPT.
      // The configured default is read before `status`, which can still hold
      // the previous chat's model while a session switch is resolving.
      const selectedModel = session.model || configuredModel || status?.model || undefined;
      if (!session.model && selectedModel) {
        updateSession(session.id, (item) => (item.model ? item : { ...item, model: selectedModel }));
      }
      const workflowRunId = workflowRunIdForSession(session);
      if (workflowRunId) {
        if (attached.length > 0 || basePrompt.images?.length) {
          throw new Error(tr(
            language,
            "工作流讨论暂不接受附件。",
            "Workflow discussion does not accept attachments yet.",
            "La conversación del flujo de trabajo aún no acepta adjuntos.",
          ));
        }
        if (shouldResetContext) {
          throw new Error(tr(
            language,
            "工作流对话只能追加；请改为从当前阶段重试。",
            "Workflow conversations are append-only; retry from the current stage instead.",
            "Las conversaciones del flujo de trabajo solo admiten añadir mensajes; reintenta desde la etapa actual.",
          ));
        }
        await run(session.id, basePrompt.text, {
          send: async (_sessionId, message) => {
            const userText = typeof message === "string" ? message : message.text;
            const reply = await reviewWorkflowDiscuss({
              runId: workflowRunId,
              text: userText,
            });
            return reply.text;
          },
          cancel: (sessionId) => chatCancel(sessionId),
        });
        return;
      }
      const prompt = basePrompt;
      const request: ChatSendRequest = {
        ...prompt,
        projectId: session.projectId,
        ...(selectedModel ? { model: selectedModel } : {}),
        editorContext: await prepareEditorContext?.(session.projectId),
      };
      if (shouldResetContext) {
        // Retry/edit normally truncate history before an earlier user turn. Ask
        // the backend to rewind its authoritative session first; this retains
        // compaction summaries and untruncated tool content. Old or ambiguous
        // sessions safely fall back to the existing UI reconstruction.
        const recoveryTurns = unsavedBackendTurns.current.get(session.id);
        let tokens = recoveryTurns
          ? await chatSetContext(session.id, await contextForRetry(recoveryTurns), "append", session.projectId).catch(() => null)
          : null;
        const rewindMessage = rewindFromUser
          ? await outgoingMessage(textFromTurn(rewindFromUser), rewindFromUser.attachments ?? [])
          : undefined;
        if (rewindMessage) {
          const rewindTokens = await chatRewindToUserMessage(session.id, rewindMessage, session.projectId).catch(() => null);
          // Rewind must succeed for an edit/retry; a repaired append alone would
          // leave the rejected user turn at the end of the session.
          tokens = rewindTokens;
        }
        if (tokens == null) {
          tokens = await chatSetContext(session.id, await contextForRetry(prefix), "replace", session.projectId);
        }
        applyContextTokens(session.id, tokens);
        markBackendContextSynced(session.id, prefix);
        backendContextNeedsReset.current.delete(session.id);
        unsavedBackendTurns.current.delete(session.id);
      } else {
        markBackendContextSynced(session.id, prefix);
      }
      // If Stop was pressed while preparing context/editor data, abort before
      // starting a backend turn or consuming pending plugin updates.
      if (expectedLock !== undefined && sendLockGenerations.current.get(session.id) !== expectedLock) {
        return;
      }
      const preparedEvents = await preparePluginEvents?.(session.projectId).catch(() => undefined);
      if (expectedLock !== undefined && sendLockGenerations.current.get(session.id) !== expectedLock) {
        return;
      }
      if (preparedEvents?.events.length) {
        request.pluginEvents = preparedEvents.events;
        await preparedEvents.confirm().catch(() => undefined);
      }
      await run(session.id, request);
    } catch (error) {
      // Context rebuilding is local preparation, not a stream error, so the
      // stream hook cannot surface this rejection for us. The optimistic pair
      // is already visible; finish its placeholder through the normal error
      // path and mark the backend for repair on the next send.
      const detail = formatUserFacingError(error, language);
      onError(
        session.id,
        shouldResetContext
          ? tr(
            language,
            `无法重置对话上下文：${detail}`,
            `Unable to reset chat context: ${detail}`,
            `No se pudo restablecer el contexto del chat: ${detail}`,
          )
          : detail,
        false,
        false,
      );
    }
  }, [applyContextTokens, configuredModel, copy.previewResponse, language, markBackendContextSynced, onError, patchAssistant, patchTurns, prepareEditorContext, preparePluginEvents, run, status?.model, updateSession, setEditingTurnId]);

  // Resume a stopped OR failed turn without discarding its work: append a
  // continuation on top of the current transcript and let the backend reuse its
  // preserved session (an unpreserved failure is instead reconstructed by
  // `beginRun`'s repair path). Shared by the stopped-turn "Continue" action and
  // the failed-turn "Retry" action.
  const resumeSession = useCallback(async (session: ChatSession) => {
    if (runningSessionIdsRef.current.has(session.id) || sendLocks.current.has(session.id)) return;
    const sendLock = acquireSendLock(session.id);
    if (sendLock == null) return;
    try {
      await beginRun(
        session,
        session.turns,
        tr(language, "从中断处继续。", "Continue from where you stopped.", "Continúa desde donde te detuviste."),
        [],
        false,
        continueStoppedPrompt(),
      );
    } finally {
      releaseSendLock(session.id, sendLock);
    }
  }, [acquireSendLock, beginRun, language, releaseSendLock]);

  const retry = useCallback(async (assistant: ChatTurn) => {
    const session = currentSessionRef.current;
    if (!session || runningSessionIdsRef.current.has(session.id) || sendLocks.current.has(session.id)) return;
    // A failed turn keeps every tool call/edit it finished before the error —
    // the backend persists them (session_preserved). Recover by resuming on top
    // of that work instead of rewinding to the user message and re-running,
    // which would overwrite everything the turn already did. The destructive
    // rewind stays only for a deliberate regenerate of a turn that did NOT fail.
    if (assistant.error) {
      await resumeSession(session);
      return;
    }
    const assistantIndex = session.turns.findIndex((turn) => turn.id === assistant.id);
    const userIndex = assistantIndex - 1;
    const previousUser = session.turns[userIndex];
    if (userIndex < 0 || previousUser?.role !== "user") return;
    const sendLock = acquireSendLock(session.id);
    if (sendLock == null) return;
    try {
      await beginRun(
        session,
        session.turns.slice(0, userIndex),
        textFromTurn(previousUser),
        previousUser.attachments ?? [],
        true,
        undefined,
        previousUser,
      );
    } finally {
      releaseSendLock(session.id, sendLock);
    }
  }, [acquireSendLock, beginRun, resumeSession, currentSessionRef, releaseSendLock]);

  const continueStopped = useCallback(async () => {
    const session = currentSessionRef.current;
    if (session) await resumeSession(session);
  }, [resumeSession, currentSessionRef]);

  // One verification turn after a plugin approval. `onComplete` fires while
  // the finished run still holds its send lock, so wait for it to release;
  // give up if the user starts something else first.
  pluginContinuation.current = (sessionId: string) => {
    const finishedTurnCount = allSessionsRef.current.find((item) => item.id === sessionId)?.turns.length;
    let attempts = 0;
    const attempt = () => {
      const session = allSessionsRef.current.find((item) => item.id === sessionId);
      if (!session || session.turns.length !== finishedTurnCount) return;
      if (runningSessionIdsRef.current.has(sessionId) || sendLocks.current.has(sessionId)) {
        if (++attempts < PLUGIN_CONTINUATION_ATTEMPTS) window.setTimeout(attempt, 100);
        return;
      }
      if (!needsPluginContinuation(session.turns)) return;
      const sendLock = acquireSendLock(sessionId);
      if (sendLock == null) return;
      void beginRun(
        session,
        session.turns,
        pluginContinuationLabel(language),
        [],
        false,
        pluginContinuationPrompt(openPlanSteps(session.turns)),
        undefined,
        PLUGIN_CONTINUATION_ORIGIN,
      ).finally(() => releaseSendLock(sessionId, sendLock));
    };
    window.setTimeout(attempt, 0);
  };

  /**
   * A plugin page asks the conversation, after the user's click in it: one
   * turn marked with the plugin, in the session the user is in, only when it
   * is idle. Resolves when that turn ends, with its reply.
   */
  const askFromPlugin = useCallback(async (request: PluginAskRequest): Promise<PluginAskResult> => {
    const current = currentSessionRef.current;
    if (!current) throw new Error("No conversation is open to ask");
    if (current.remoteAgent) throw new Error("A remote agent's conversation cannot be asked from a plugin page");
    if (current.ownerKind === "work_task") throw new Error("A background task conversation cannot be asked from a plugin page");
    if (isTauri() && !status?.ready) throw new Error("Configure a model in Settings before asking the conversation");
    if (runningSessionIdsRef.current.has(current.id) || sendLocks.current.has(current.id) || hasAskedTurn(current.id)) {
      throw new Error("The conversation is busy; ask again when its current turn ends");
    }
    const session = materializeCurrentSession?.() ?? current;
    if (runningSessionIdsRef.current.has(session.id) || sendLocks.current.has(session.id) || hasAskedTurn(session.id)) {
      throw new Error("The conversation is busy; ask again when its current turn ends");
    }
    const sendLock = acquireSendLock(session.id);
    if (sendLock == null) throw new Error("The conversation is busy; ask again when its current turn ends");
    const finished = awaitAskedTurn(session.id);
    void beginRun(
      session,
      session.turns,
      request.text,
      [],
      false,
      pluginAskPrompt(request),
      undefined,
      PLUGIN_ASK_ORIGIN,
      { name: request.pluginName, panelTitle: request.panelTitle },
    ).catch((failure) => settleAskedTurn(session.id, { status: "failed", reply: "", error: String(failure) }))
      .finally(() => {
        if (hasAskedTurn(session.id)) {
          settleAskedTurn(session.id, { status: "failed", reply: "", error: "The conversation turn ended without a reply" });
        }
        releaseSendLock(session.id, sendLock);
      });
    return finished;
  }, [acquireSendLock, beginRun, currentSessionRef, materializeCurrentSession, releaseSendLock, runningSessionIdsRef, status?.ready]);

  return {
    askFromPlugin,
    // stream
    run,
    stop,
    runningSessionIds,
    runningSessionIdsRef,
    currentChatBusy,
    sendLocks,
    acquireSendLock,
    releaseSendLock,
    cancelSendLock,
    // execution config (status / model / permission)
    status,
    setStatus,
    permission,
    setPermission,
    permissionBusy,
    changePermission,
    respondPermission,
    respondQuestion,
    modelBusy,
    reasoning,
    reasoningBusy,
    activeModel,
    modelSelectOptions,
    canSwitchModel,
    changeModel,
    changeReasoningEffort,
    refreshStatus,
    refreshModelOptions,
    // context accounting
    contextOverrides,
    applyContextTokens,
    estimatedTokens,
    contextMax,
    currentContextNotice,
    dismissContextNotice,
    // turn execution
    beginRun,
    retry,
    continueStopped,
  };
}
