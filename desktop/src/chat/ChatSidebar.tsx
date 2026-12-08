import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { createPortal } from "react-dom";
import { fileReveal } from "../api/tauri";
import type {
  ComputePeer,
  DesktopProject,
  RemoteAgentSessions,
  RemoteAgentWorkspace,
} from "../types";
import { useStore } from "../store";
import { tr } from "../language";
import { SvgIcon } from "../SvgIcon";
import { CHAT_COPY } from "./i18n";
import ChatWorkspaceSwitcher from "./ChatWorkspaceSwitcher";
import { groupSessionsByProject } from "./model";
import type { ChatSession, RemoteAgentBinding } from "./types";

interface Props {
  sessions: ChatSession[];
  projects: DesktopProject[];
  currentId: string;
  /** The project the app has switched to (the header's project). "New task"
   * opens there, even before that project has any conversation. */
  currentProjectId?: string | null;
  open: boolean;
  busy: boolean;
  /** Conversations with a turn in flight right now, including background ones. */
  runningSessionIds?: ReadonlySet<string>;
  sessionsHydrated?: boolean;
  onClose: () => void;
  onNew: (projectId?: string, prompt?: string) => void | Promise<void>;
  onOpen: (id: string) => void | Promise<void>;
  onRename: (id: string, title: string) => void;
  onTogglePinned: (id: string) => void;
  onDelete: (id: string) => void;
  onDeleteProject?: (id: string) => void | Promise<void>;
  onReorderProjects: (ids: string[]) => Promise<void>;
  remotePeers?: ComputePeer[];
  remoteWorkspaces?: Record<string, RemoteAgentWorkspace>;
  remoteSessionLists?: Record<string, RemoteAgentSessions>;
  selectedWorkspaceNodeId?: string | null;
  currentRemoteAgent?: RemoteAgentBinding | null;
  remoteBusy?: boolean;
  onLoadRemoteTargets?: () => void;
  onWorkspaceSelect?: (nodeId: string | null) => void;
  onRemoteProjectSelect?: (nodeId: string, projectId: string) => void | Promise<void>;
  onNewRemote?: (nodeId: string, projectId: string) => void | Promise<void>;
  onOpenRemote?: (nodeId: string, projectId: string, sessionId: string) => void | Promise<void>;
}

export const CHAT_SIDEBAR_SEARCH_EVENT = "somniq:chat-sidebar-search";

const COLLAPSED_SESSION_COUNT = 5;
const PINNED_SESSION_GROUP_ID = "__pinned__";
const EMPTY_RUNNING_SESSION_IDS: ReadonlySet<string> = new Set<string>();

/**
 * A finished run is "read" only if the reader was actually looking at that
 * transcript: the Chat surface must be the visible tab and the conversation the
 * open one. Everything else — another conversation, another tab — earns a dot.
 */
export function finishedRunsNeedingAttention(
  previousRunning: ReadonlySet<string>,
  running: ReadonlySet<string>,
  viewedSessionId: string | null,
): string[] {
  const finished: string[] = [];
  previousRunning.forEach((id) => {
    if (!running.has(id) && id !== viewedSessionId) finished.push(id);
  });
  return finished;
}

/**
 * A collapsed project shows its most recent conversations, plus any the reader
 * still needs: the open one, the ones still running, and the ones that finished
 * without being read. Those must never hide behind "show more" — the whole point
 * of their dot is to be seen.
 */
export function sessionsForCollapsedGroup(
  sessions: ChatSession[],
  currentId: string,
  pinnedVisibleIds: ReadonlySet<string> = new Set(),
) {
  const keep = new Set(
    sessions
      .filter((session) => session.id === currentId || pinnedVisibleIds.has(session.id))
      .map((session) => session.id),
  );
  for (const session of sessions) {
    if (keep.size >= COLLAPSED_SESSION_COUNT) break;
    keep.add(session.id);
  }
  return sessions.filter((session) => keep.has(session.id));
}

function moveProjectId(
  ids: string[],
  draggedId: string,
  targetId: string,
  placeAfter: boolean,
) {
  if (draggedId === targetId) return ids;
  const next = ids.filter((id) => id !== draggedId);
  const targetIndex = next.indexOf(targetId);
  if (targetIndex === -1 || next.length === ids.length) return ids;
  next.splice(placeAfter ? targetIndex + 1 : targetIndex, 0, draggedId);
  return next;
}

function sameProjectOrder(left: string[], right: string[]) {
  return left.length === right.length && left.every((id, index) => id === right[index]);
}

function latestConversationAtByProject(sessions: ChatSession[]) {
  const latest = new Map<string, number>();
  for (const session of sessions) {
    if (session.remoteAgent) continue;
    latest.set(
      session.projectId,
      Math.max(latest.get(session.projectId) ?? 0, session.updatedAt),
    );
  }
  return latest;
}

type MenuAnchor = {
  kind: "session" | "project";
  id: string;
  rect: Pick<DOMRect, "top" | "right" | "bottom" | "left">;
};

type MenuPosition = {
  top: number;
  left: number;
};

function FolderIcon({ open = false }: { open?: boolean }) {
  return (
    <svg className="chat-project-folder" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" focusable="false">
      <path d="M3.25 17.25v-11A1.75 1.75 0 0 1 5 4.5h4.25l2 2H19a1.75 1.75 0 0 1 1.75 1.75v9A1.75 1.75 0 0 1 19 19H5a1.75 1.75 0 0 1-1.75-1.75Z" fill="currentColor" fillOpacity="0.1" />
      <path
        d={open
          ? "M4.25 9h15.5a1.5 1.5 0 0 1 1.47 1.8l-1.27 6.5A2.1 2.1 0 0 1 17.89 19H6.11a2.1 2.1 0 0 1-2.06-1.7l-1.27-6.5A1.5 1.5 0 0 1 4.25 9Z"
          : "M3.25 9h17.5v8.25A1.75 1.75 0 0 1 19 19H5a1.75 1.75 0 0 1-1.75-1.75Z"}
        fill="currentColor"
        fillOpacity="0.2"
      />
    </svg>
  );
}

function untransformedTop(element: HTMLElement) {
  const previousTransform = element.style.transform;
  if (previousTransform) element.style.transform = "none";
  const top = element.getBoundingClientRect().top;
  if (previousTransform) element.style.transform = previousTransform;
  return top;
}

export default function ChatSidebar({
  sessions,
  projects,
  currentId,
  currentProjectId,
  open,
  busy,
  runningSessionIds = EMPTY_RUNNING_SESSION_IDS,
  sessionsHydrated = true,
  onClose,
  onNew,
  onOpen,
  onRename,
  onTogglePinned,
  onDelete,
  onDeleteProject,
  onReorderProjects,
  remotePeers = [],
  remoteWorkspaces = {},
  remoteSessionLists = {},
  selectedWorkspaceNodeId = null,
  currentRemoteAgent = null,
  remoteBusy = false,
  onLoadRemoteTargets,
  onWorkspaceSelect,
  onRemoteProjectSelect,
  onNewRemote,
  onOpenRemote,
}: Props) {
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [draggedProjectId, setDraggedProjectId] = useState<string | null>(null);
  const [draggedProjectOffsetY, setDraggedProjectOffsetY] = useState(0);
  const [projectOrderPreview, setProjectOrderPreview] = useState<string[] | null>(null);
  const [openMenu, setOpenMenu] = useState<MenuAnchor | null>(null);
  const [menuPosition, setMenuPosition] = useState<MenuPosition | null>(null);
  const [unreadIds, setUnreadIds] = useState<Set<string>>(new Set());
  const [expandedSessionGroups, setExpandedSessionGroups] = useState<Set<string>>(new Set());
  const [collapsedProjectIds, setCollapsedProjectIds] = useState<Set<string>>(new Set());
  const [selectedRemoteProjectId, setSelectedRemoteProjectId] = useState<string | null>(null);
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const language = useStore((s) => s.language);
  const tab = useStore((s) => s.tab);
  const copy = CHAT_COPY[language];
  const sessionListRef = useRef<HTMLDivElement | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const groupRefs = useRef(new Map<string, HTMLElement>());
  const selectedWorkspaceRef = useRef<string | null>(null);
  const requestedRemoteHistoryRef = useRef<string | null>(null);
  const projectOrderPreviewRef = useRef<string[] | null>(null);
  const projectActivityRef = useRef<Map<string, number> | null>(null);
  const projectDragRef = useRef<{
    id: string;
    pointerId: number;
    startX: number;
    startY: number;
    currentY: number;
    grabOffsetY: number;
    moved: boolean;
  } | null>(null);
  const openMenuId = openMenu?.id ?? null;
  const normalizedSearch = searchQuery.trim().toLowerCase();
  const isSearching = normalizedSearch.length > 0;
  useEffect(() => {
    const handleOpenSearch = () => {
      setSearchOpen(true);
      window.requestAnimationFrame(() => {
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
      });
    };
    window.addEventListener(CHAT_SIDEBAR_SEARCH_EVENT, handleOpenSearch);
    return () => window.removeEventListener(CHAT_SIDEBAR_SEARCH_EVENT, handleOpenSearch);
  }, []);
  const pinnedSessions = useMemo(
    () => sessions
      .filter((session) => session.pinned && !session.remoteAgent)
      .filter((session) => !isSearching || session.title.toLowerCase().includes(normalizedSearch))
      .sort((left, right) => right.updatedAt - left.updatedAt),
    [isSearching, normalizedSearch, sessions],
  );
  const groups = useMemo(
    () => groupSessionsByProject(
      sessions.filter((session) => !session.pinned && !session.remoteAgent),
      projects,
      language,
    ),
    [language, projects, sessions],
  );
  const orderedGroups = useMemo(() => {
    const order = new Map(
      (projectOrderPreview ?? projects.map((project) => project.id))
        .map((id, index) => [id, index]),
    );
    const sorted = groups
      .slice()
      .sort((left, right) =>
        (order.get(left.id) ?? Number.MAX_SAFE_INTEGER) -
        (order.get(right.id) ?? Number.MAX_SAFE_INTEGER),
      );
    if (!isSearching) return sorted;
    return sorted
      .map((group) => {
        if (group.label.toLowerCase().includes(normalizedSearch)) return group;
        const matchingSessions = group.sessions.filter((session) =>
          session.title.toLowerCase().includes(normalizedSearch),
        );
        return { ...group, sessions: matchingSessions };
      })
      .filter((group) => group.sessions.length > 0);
  }, [groups, isSearching, normalizedSearch, projectOrderPreview, projects]);
  const attentionIds = useMemo(
    () => new Set([...runningSessionIds, ...unreadIds]),
    [runningSessionIds, unreadIds],
  );
  const canReorderProjects = !busy && projects.length > 1;
  const remoteMode = selectedWorkspaceNodeId !== null;
  const selectedRemotePeer = remoteMode
    ? remotePeers.find((peer) => peer.nodeId === selectedWorkspaceNodeId) ?? null
    : null;
  const selectedRemoteWorkspace = remoteMode
    ? remoteWorkspaces[selectedWorkspaceNodeId] ?? null
    : null;
  const selectedRemoteProject = selectedRemoteWorkspace?.projects.find(
    (project) => project.projectId === selectedRemoteProjectId,
  ) ?? null;
  const selectedRemoteHistory = remoteMode && selectedRemoteProjectId
    ? Object.values(remoteSessionLists).find((history) => (
        history.nodeId === selectedWorkspaceNodeId
        && history.projectId === selectedRemoteProjectId
      )) ?? null
    : null;
  // The header's project first: a project with no conversation yet has no
  // session to infer it from, and falling through to projects[0] used to send
  // the new task (and its tools and files) to an unrelated project.
  const defaultNewTaskProjectId = (currentProjectId && projects.some((project) => project.id === currentProjectId)
    ? currentProjectId
    : undefined)
    ?? sessions.find((session) => session.id === currentId && !session.remoteAgent)?.projectId
    ?? projects[0]?.id
    ?? "default";
  const workspaceName = remoteMode
    ? (selectedRemotePeer?.displayName ?? selectedRemoteWorkspace?.nodeName
      ?? (tr(language, "远程电脑", "Remote computer", "Equipo remoto")))
    : (tr(language, "本机", "This computer", "Este equipo"));
  const workspaceDescription = remoteMode
    ? (selectedRemoteProject?.title
      ?? (remoteBusy
        ? (tr(language, "正在读取远程项目…", "Loading remote projects…", "Cargando proyectos remotos…"))
        : (tr(language, "选择远程项目", "Choose a remote project", "Elige un proyecto remoto"))))
    : (projects.find((project) => project.id === defaultNewTaskProjectId)?.name
      ?? (tr(language, "项目、模型与工具", "Projects, models, and tools", "Proyectos, modelos y herramientas")));

  const requestLocalNewChat = useCallback((projectId?: string) => {
    const targetProjectId = projectId ?? defaultNewTaskProjectId;
    setCollapsedProjectIds((current) => {
      if (!current.has(targetProjectId)) return current;
      const next = new Set(current);
      next.delete(targetProjectId);
      return next;
    });
    void onNew(targetProjectId);
  }, [defaultNewTaskProjectId, onNew]);

  useEffect(() => {
    if (!sessionsHydrated) {
      projectActivityRef.current = null;
      return;
    }
    const nextActivity = latestConversationAtByProject(sessions);
    const previousActivity = projectActivityRef.current;
    projectActivityRef.current = nextActivity;
    if (!previousActivity) return;

    const activatedProjectIds = projects
      .filter((project) => (
        (nextActivity.get(project.id) ?? 0) > (previousActivity.get(project.id) ?? 0)
      ))
      .sort((left, right) => (
        (nextActivity.get(right.id) ?? 0) - (nextActivity.get(left.id) ?? 0)
      ))
      .map((project) => project.id);
    if (activatedProjectIds.length === 0) return;

    const activated = new Set(activatedProjectIds);
    const nextOrder = [
      ...activatedProjectIds,
      ...projects.map((project) => project.id).filter((id) => !activated.has(id)),
    ];
    if (sameProjectOrder(nextOrder, projects.map((project) => project.id))) return;
    void onReorderProjects(nextOrder).catch(() => undefined);
  }, [onReorderProjects, projects, sessions, sessionsHydrated]);

  useEffect(() => {
    if (!selectedWorkspaceNodeId || !selectedRemoteWorkspace) {
      selectedWorkspaceRef.current = selectedWorkspaceNodeId;
      setSelectedRemoteProjectId(null);
      return;
    }
    const workspaceChanged = selectedWorkspaceRef.current !== selectedWorkspaceNodeId;
    selectedWorkspaceRef.current = selectedWorkspaceNodeId;
    const boundProjectId = currentRemoteAgent?.nodeId === selectedWorkspaceNodeId
      ? currentRemoteAgent.projectId
      : null;
    const preferredProjectId = boundProjectId
      ?? selectedRemoteWorkspace.projects.find((project) => project.isActive)?.projectId
      ?? selectedRemoteWorkspace.projects[0]?.projectId
      ?? null;
    setSelectedRemoteProjectId((current) => {
      if (workspaceChanged) return preferredProjectId;
      if (current && selectedRemoteWorkspace.projects.some((project) => project.projectId === current)) {
        return current;
      }
      return preferredProjectId;
    });
  }, [currentRemoteAgent, selectedRemoteWorkspace, selectedWorkspaceNodeId]);

  useEffect(() => {
    if (
      !selectedWorkspaceNodeId
      || !selectedRemoteProjectId
      || selectedRemoteHistory
      || !onRemoteProjectSelect
    ) return;
    const key = `${selectedWorkspaceNodeId}\u0000${selectedRemoteProjectId}`;
    if (requestedRemoteHistoryRef.current === key) return;
    requestedRemoteHistoryRef.current = key;
    void Promise.resolve(
      onRemoteProjectSelect(selectedWorkspaceNodeId, selectedRemoteProjectId),
    ).catch(() => {
      if (requestedRemoteHistoryRef.current === key) requestedRemoteHistoryRef.current = null;
    });
  }, [
    onRemoteProjectSelect,
    selectedRemoteHistory,
    selectedRemoteProjectId,
    selectedWorkspaceNodeId,
  ]);

  const closeMenu = useCallback(() => {
    setOpenMenu(null);
    setMenuPosition(null);
  }, []);

  const beginRename = useCallback((session: ChatSession) => {
    setRenamingId(session.id);
    setRenameValue(session.title);
  }, []);

  const finishRename = useCallback(() => {
    if (renamingId) onRename(renamingId, renameValue);
    setRenamingId(null);
  }, [onRename, renameValue, renamingId]);

  const toggleUnread = useCallback((id: string) => {
    setUnreadIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }, []);

  const markRead = useCallback((id: string) => {
    setUnreadIds((prev) => {
      if (!prev.has(id)) return prev;
      const next = new Set(prev);
      next.delete(id);
      return next;
    });
  }, []);

  const handleOpen = useCallback((id: string) => {
    markRead(id);
    void onOpen(id);
    onClose();
  }, [markRead, onClose, onOpen]);

  // A background conversation that finishes while the reader is elsewhere keeps
  // a dot until they come back to it.
  const previousRunningRef = useRef<ReadonlySet<string>>(runningSessionIds);
  useEffect(() => {
    const previousRunning = previousRunningRef.current;
    previousRunningRef.current = runningSessionIds;
    const finished = finishedRunsNeedingAttention(
      previousRunning,
      runningSessionIds,
      tab === "chat" ? currentId : null,
    );
    if (finished.length === 0) return;
    setUnreadIds((prev) => {
      const next = new Set(prev);
      for (const id of finished) next.add(id);
      return next;
    });
  }, [currentId, runningSessionIds, tab]);

  // Reaching the conversation by any route — sidebar click, workflow handoff,
  // a restored session — counts as reading it.
  useEffect(() => {
    if (tab !== "chat") return;
    markRead(currentId);
  }, [currentId, markRead, tab]);

  useEffect(() => {
    if (!openMenu) return;
    const handler = (e: MouseEvent) => {
      const target = e.target as HTMLElement;
      if (!target.closest(".chat-session-menu") && !target.closest(".chat-session-menu-btn")) {
        closeMenu();
      }
    };
    document.addEventListener("mousedown", handler);
    return () => document.removeEventListener("mousedown", handler);
  }, [closeMenu, openMenu]);

  useEffect(() => {
    if (!openMenu) return;
    const handleKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        closeMenu();
        return;
      }
      if ((event.target as HTMLElement)?.tagName === "INPUT") return;
      if (event.ctrlKey || event.metaKey || event.altKey) return;
      if (openMenu.kind === "session") {
        const session = sessions.find((s) => s.id === openMenu.id);
        if (!session) return;
        const key = event.key.toLowerCase();
        if (key === "p") {
          event.preventDefault();
          onTogglePinned(session.id);
          closeMenu();
        } else if (key === "u") {
          event.preventDefault();
          toggleUnread(session.id);
          closeMenu();
        } else if (key === "r") {
          event.preventDefault();
          beginRename(session);
          closeMenu();
        } else if (key === "d") {
          event.preventDefault();
          onDelete(session.id);
          closeMenu();
        }
      }
    };
    window.addEventListener("resize", closeMenu);
    window.addEventListener("scroll", closeMenu, true);
    document.addEventListener("keydown", handleKey);
    return () => {
      window.removeEventListener("resize", closeMenu);
      window.removeEventListener("scroll", closeMenu, true);
      document.removeEventListener("keydown", handleKey);
    };
  }, [beginRename, closeMenu, onDelete, onTogglePinned, openMenu, sessions]);

  useEffect(() => {
    return () => {
      document.removeEventListener("pointermove", handleDocumentProjectMove, true);
      document.removeEventListener("pointerup", handleDocumentProjectUp, true);
      document.removeEventListener("pointercancel", handleDocumentProjectCancel, true);
    };
  }, []);

  useLayoutEffect(() => {
    if (!openMenu || !menuRef.current) {
      setMenuPosition(null);
      return;
    }
    const menuRect = menuRef.current.getBoundingClientRect();
    const margin = 8;
    const gap = 4;
    const maxLeft = Math.max(margin, window.innerWidth - menuRect.width - margin);
    const isPoint = Math.abs(openMenu.rect.left - openMenu.rect.right) < 1;
    const left = isPoint
      ? Math.min(Math.max(margin, openMenu.rect.left), maxLeft)
      : Math.min(Math.max(margin, openMenu.rect.right - menuRect.width), maxLeft);
    const belowTop = openMenu.rect.bottom + gap;
    const aboveTop = openMenu.rect.top - menuRect.height - gap;
    const fitsBelow = belowTop + menuRect.height <= window.innerHeight - margin;
    const top = fitsBelow ? belowTop : Math.max(margin, aboveTop);
    setMenuPosition((current) => (
      current && Math.abs(current.top - top) < 0.5 && Math.abs(current.left - left) < 0.5
        ? current
        : { top, left }
    ));
  }, [openMenu]);

  const setGroupRef = (id: string) => (element: HTMLElement | null) => {
    if (element) groupRefs.current.set(id, element);
    else groupRefs.current.delete(id);
  };

  const removeProjectDragListeners = () => {
    document.removeEventListener("pointermove", handleDocumentProjectMove, true);
    document.removeEventListener("pointerup", handleDocumentProjectUp, true);
    document.removeEventListener("pointercancel", handleDocumentProjectCancel, true);
  };

  const resetProjectDrag = () => {
    projectDragRef.current = null;
    projectOrderPreviewRef.current = null;
    setDraggedProjectId(null);
    setDraggedProjectOffsetY(0);
    setProjectOrderPreview(null);
  };

  const updateProjectDragOffset = (clientY: number) => {
    const drag = projectDragRef.current;
    if (!drag) return;
    drag.currentY = clientY;
    const element = groupRefs.current.get(drag.id);
    if (!element) return;
    const baseTop = untransformedTop(element);
    const nextOffset = clientY - drag.grabOffsetY - baseTop;
    if (!Number.isFinite(nextOffset)) return;
    setDraggedProjectOffsetY((current) => (
      Math.abs(nextOffset - current) < 0.5 ? current : nextOffset
    ));
  };

  const animateProjectOrderPreview = (ids: string[]) => {
    const draggedId = projectDragRef.current?.id ?? null;
    const previousTop = new Map<string, number>();
    groupRefs.current.forEach((element, id) => {
      if (id === draggedId) return;
      previousTop.set(id, element.getBoundingClientRect().top);
    });
    projectOrderPreviewRef.current = ids;
    setProjectOrderPreview(ids);
    window.requestAnimationFrame(() => {
      const drag = projectDragRef.current;
      if (drag) updateProjectDragOffset(drag.currentY);
      groupRefs.current.forEach((element, id) => {
        if (id === draggedId) return;
        const from = previousTop.get(id);
        if (from === undefined) return;
        const delta = from - element.getBoundingClientRect().top;
        if (Math.abs(delta) < 1) return;
        element.animate(
          [
            { transform: `translateY(${delta}px)` },
            { transform: "translateY(0)" },
          ],
          {
            duration: 190,
            easing: "cubic-bezier(0.2, 0, 0, 1)",
          },
        );
      });
    });
  };

  const projectOrderFromPointer = (clientY: number, draggedId: string) => {
    const labels = Array.from(
      sessionListRef.current?.querySelectorAll<HTMLElement>(
        "[data-chat-project-label-id]",
      ) ?? [],
    ).filter((label) => label.dataset.chatProjectLabelId !== draggedId);
    if (labels.length === 0) return null;
    const currentIds = projectOrderPreviewRef.current ?? projects.map((project) => project.id);
    const before = labels.find((label) => {
      const rect = label.getBoundingClientRect();
      return clientY < rect.top + rect.height / 2;
    });
    if (before?.dataset.chatProjectLabelId) {
      return moveProjectId(currentIds, draggedId, before.dataset.chatProjectLabelId, false);
    }
    const last = labels[labels.length - 1]?.dataset.chatProjectLabelId;
    return last ? moveProjectId(currentIds, draggedId, last, true) : currentIds;
  };

  const startProjectDrag = (
    event: ReactPointerEvent<HTMLElement>,
    id: string,
  ) => {
    if (!canReorderProjects || event.button !== 0) return;
    if (projectDragRef.current) return;
    const rect = groupRefs.current.get(id)?.getBoundingClientRect();
    projectDragRef.current = {
      id,
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      currentY: event.clientY,
      grabOffsetY: rect ? event.clientY - rect.top : 0,
      moved: false,
    };
    event.currentTarget.setPointerCapture(event.pointerId);
    document.addEventListener("pointermove", handleDocumentProjectMove, true);
    document.addEventListener("pointerup", handleDocumentProjectUp, true);
    document.addEventListener("pointercancel", handleDocumentProjectCancel, true);
  };

  const handleDocumentProjectMove = (event: PointerEvent) =>
    documentProjectHandlersRef.current.move(event);
  const handleDocumentProjectUp = (event: PointerEvent) =>
    documentProjectHandlersRef.current.up(event);
  const handleDocumentProjectCancel = (event: PointerEvent) =>
    documentProjectHandlersRef.current.cancel(event);

  const documentProjectHandlersRef = useRef<{
    move: (event: PointerEvent) => void;
    up: (event: PointerEvent) => void;
    cancel: (event: PointerEvent) => void;
  }>({
    move: () => undefined,
    up: () => undefined,
    cancel: () => undefined,
  });
  documentProjectHandlersRef.current.move = (event) => {
    const drag = projectDragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    if (!drag.moved) {
      const deltaX = Math.abs(event.clientX - drag.startX);
      const deltaY = Math.abs(event.clientY - drag.startY);
      if (deltaX + deltaY < 4) return;
      drag.moved = true;
      const ids = projects.map((project) => project.id);
      projectOrderPreviewRef.current = ids;
      setProjectOrderPreview(ids);
      setDraggedProjectId(drag.id);
    }
    event.preventDefault();
    event.stopPropagation();
    updateProjectDragOffset(event.clientY);
    const currentIds = projectOrderPreviewRef.current ?? projects.map((project) => project.id);
    const ids = projectOrderFromPointer(event.clientY, drag.id);
    if (!ids || sameProjectOrder(ids, currentIds)) return;
    animateProjectOrderPreview(ids);
  };
  documentProjectHandlersRef.current.up = (event) => {
    const drag = projectDragRef.current;
    if (!drag) return;
    if (drag.pointerId !== event.pointerId) return;
    removeProjectDragListeners();
    if (drag.moved) {
      event.preventDefault();
      event.stopPropagation();
    }
    const ids = projectOrderPreviewRef.current;
    resetProjectDrag();
    if (ids && drag.moved && !sameProjectOrder(ids, projects.map((project) => project.id))) {
      void onReorderProjects(ids).catch(() => undefined);
    }
  };
  documentProjectHandlersRef.current.cancel = (event) => {
    const drag = projectDragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    removeProjectDragListeners();
    resetProjectDrag();
  };

  const handleSessionContextMenu = (
    event: ReactMouseEvent<HTMLElement>,
    id: string,
  ) => {
    event.preventDefault();
    event.stopPropagation();
    setMenuPosition(null);
    setOpenMenu({
      kind: "session",
      id,
      rect: {
        top: event.clientY,
        right: event.clientX,
        bottom: event.clientY,
        left: event.clientX,
      },
    });
  };

  const handleProjectContextMenu = (
    event: ReactMouseEvent<HTMLElement>,
    id: string,
  ) => {
    event.preventDefault();
    event.stopPropagation();
    setMenuPosition(null);
    setOpenMenu({
      kind: "project",
      id,
      rect: {
        top: event.clientY,
        right: event.clientX,
        bottom: event.clientY,
        left: event.clientX,
      },
    });
  };

  const toggleSessionMenu = (
    event: ReactMouseEvent<HTMLButtonElement>,
    id: string,
  ) => {
    event.stopPropagation();
    const rect = event.currentTarget.getBoundingClientRect();
    setMenuPosition(null);
    setOpenMenu((current) => (
      current?.id === id && current.kind === "session"
        ? null
        : {
          kind: "session",
          id,
          rect: {
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            left: rect.left,
          },
        }
    ));
  };

  const toggleSessionGroup = (groupId: string) => {
    setExpandedSessionGroups((current) => {
      const next = new Set(current);
      if (next.has(groupId)) next.delete(groupId);
      else next.add(groupId);
      return next;
    });
  };

  const toggleProject = (projectId: string) => {
    setCollapsedProjectIds((current) => {
      const next = new Set(current);
      if (next.has(projectId)) next.delete(projectId);
      else next.add(projectId);
      return next;
    });
  };

  const renderSessionGroupToggle = (
    groupId: string,
    totalCount: number,
    visibleCount: number,
    expanded: boolean,
  ) => {
    if (totalCount <= COLLAPSED_SESSION_COUNT) return null;
    const hiddenCount = Math.max(0, totalCount - visibleCount);
    return (
      <button
        className="chat-session-collapsed-summary"
        type="button"
        aria-expanded={expanded}
        onClick={() => toggleSessionGroup(groupId)}
      >
        <span>{expanded
          ? copy.showFewerChats
          : `${copy.showMoreChats} (${hiddenCount})`}</span>
        <SvgIcon name={expanded ? "chevronUp" : "chevronDown"} size={12} />
      </button>
    );
  };

  const menuStyle = openMenu
    ? {
      top: menuPosition?.top ?? openMenu.rect.bottom + 4,
      left: menuPosition?.left ?? openMenu.rect.left,
      visibility: menuPosition ? "visible" : "hidden",
    } as const
    : undefined;

  const renderSessionItem = (session: ChatSession) => {
    const running = runningSessionIds.has(session.id);
    const unread = !running && unreadIds.has(session.id);
    return (
    <div
      key={session.id}
      className={`chat-session-item${session.id === currentId ? " active" : ""}${unread ? " unread" : ""}${running ? " running" : ""}`}
      onClick={() => handleOpen(session.id)}
      onDoubleClick={() => beginRename(session)}
      onContextMenu={(event) => handleSessionContextMenu(event, session.id)}
      role="button"
      tabIndex={0}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          handleOpen(session.id);
        }
      }}
    >
      {renamingId === session.id ? (
        <input
          className="chat-session-rename"
          value={renameValue}
          autoFocus
          onClick={(event) => event.stopPropagation()}
          onChange={(event) => setRenameValue(event.target.value)}
          onBlur={finishRename}
          onKeyDown={(event) => {
            event.stopPropagation();
            if (event.key === "Enter") finishRename();
            if (event.key === "Escape") setRenamingId(null);
          }}
        />
      ) : (
        <div className="chat-session-title" title={session.title}>
          {running && <span className="chat-running-dot" role="img" aria-label={copy.running} title={copy.running} />}
          {unread && <span className="chat-unread-dot" role="img" aria-label={copy.unread} title={copy.unread} />}
          {session.title}
        </div>
      )}
      <button
        className="chat-session-menu-btn"
        onClick={(event) => toggleSessionMenu(event, session.id)}
        aria-label={tr(language, "会话选项", "Session options", "Opciones de la sesión")}
        aria-haspopup="true"
        aria-expanded={openMenuId === session.id && openMenu?.kind === "session"}
      >
        ···
      </button>
    </div>
    );
  };

  const renderRemoteSessionItem = (session: RemoteAgentSessions["sessions"][number]) => {
    const active = currentRemoteAgent?.nodeId === session.nodeId
      && currentRemoteAgent.projectId === session.projectId
      && currentRemoteAgent.sessionId === session.sessionId;
    return (
      <button
        key={session.sessionId}
        type="button"
        className={`chat-session-item chat-remote-session-item${active ? " active" : ""}`}
        onClick={() => {
          if (!onOpenRemote) return;
          void onOpenRemote(session.nodeId, session.projectId, session.sessionId);
        }}
      >
        <span className="chat-session-title" title={session.title}>{session.title || (tr(language, "未命名对话", "Untitled chat", "Chat sin título"))}</span>
        {session.model && <small className="chat-remote-session-meta">{session.model}</small>}
      </button>
    );
  };

  return (
    <aside
      id="chat-session-sidebar"
      className={`chat-sidebar${open ? " open" : ""}`}
    >
      <div className="chat-sidebar-container">
        <div className="chat-sidebar-top-group">
          <ChatWorkspaceSwitcher
            language={language}
            visible={tab === "chat" || tab === "scheduled" || tab === "tasks" || tab === "team" || tab === "cluster"}
            workspaceName={workspaceName}
            workspaceDescription={workspaceDescription}
            selectedNodeId={selectedWorkspaceNodeId}
            peers={remotePeers}
            busy={remoteBusy}
            onLoad={onLoadRemoteTargets}
            onSelect={onWorkspaceSelect}
          />
          <div className="chat-sidebar-head">
            <div className="chat-sidebar-top-row">
              <button
                className="chat-new-btn"
                onClick={() => {
                  if (remoteMode && selectedWorkspaceNodeId && selectedRemoteProjectId && onNewRemote) {
                    void onNewRemote(selectedWorkspaceNodeId, selectedRemoteProjectId);
                  } else if (!remoteMode) {
                    requestLocalNewChat();
                  }
                }}
                disabled={busy || remoteBusy || (remoteMode && !selectedRemoteProjectId)}
              >
                <span className="chat-new-icon"><SvgIcon name="plus" size={14} /></span>
                <span>{copy.newChat}</span>
              </button>
              <button className="chat-sidebar-close" onClick={onClose} aria-label={copy.closeSidebar}><SvgIcon name="close" size={15} /></button>
            </div>
            {(searchOpen || isSearching) && (
              <div className="chat-sidebar-search">
                <SvgIcon name="search" size={13} className="chat-sidebar-search-icon" />
                <input
                  ref={searchInputRef}
                  type="search"
                  value={searchQuery}
                  placeholder={tr(language, "搜索对话…", "Search chats…", "Buscar chats…")}
                  aria-label={tr(language, "搜索对话", "Search chats", "Buscar chats")}
                  onChange={(event) => setSearchQuery(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Escape") {
                      event.preventDefault();
                      setSearchQuery("");
                      setSearchOpen(false);
                    }
                  }}
                />
                <button
                  type="button"
                  className="chat-sidebar-search-clear"
                  aria-label={tr(language, "关闭搜索", "Close search", "Cerrar búsqueda")}
                  onClick={() => {
                    setSearchQuery("");
                    setSearchOpen(false);
                  }}
                >
                  <SvgIcon name="close" size={12} />
                </button>
              </div>
            )}
          </div>
        </div>
        <div className="chat-session-list" ref={sessionListRef}>
          {remoteMode ? (
            <>
              <div className="chat-sidebar-label chat-projects-label">
                {tr(language, "远程项目", "Remote projects", "Proyectos remotos")}
              </div>
              {!selectedRemoteWorkspace && (
                <div className="chat-session-empty">
                  {selectedRemotePeer && !selectedRemotePeer.connected
                    ? (tr(language, "这台电脑当前离线。", "This computer is offline.", "Este equipo está sin conexión."))
                    : remoteBusy
                      ? (tr(language, "正在读取远程项目…", "Loading remote projects…", "Cargando proyectos remotos…"))
                      : (tr(language, "远程项目暂不可用。", "Remote projects are unavailable.", "Los proyectos remotos no están disponibles."))}
                </div>
              )}
              {selectedRemoteWorkspace?.projects.map((project) => {
                const selected = selectedRemoteProjectId === project.projectId;
                const history = Object.values(remoteSessionLists).find((item) => (
                  item.nodeId === selectedWorkspaceNodeId && item.projectId === project.projectId
                ));
                return (
                  <section
                    className="chat-session-group chat-remote-project-group"
                    key={project.projectId}
                  >
                    <div className="chat-sidebar-label chat-project-label">
                      <button
                        className="chat-project-toggle"
                        type="button"
                        aria-expanded={selected}
                        onClick={() => {
                          setSelectedRemoteProjectId(project.projectId);
                          requestedRemoteHistoryRef.current = `${selectedWorkspaceNodeId}\u0000${project.projectId}`;
                          if (selectedWorkspaceNodeId && onRemoteProjectSelect) {
                            void onRemoteProjectSelect(selectedWorkspaceNodeId, project.projectId);
                          }
                        }}
                      >
                        <span className="chat-project-caret" aria-hidden="true">
                          <FolderIcon open={selected} />
                        </span>
                        <span className="chat-project-label-text" title={project.title}>{project.title}</span>
                      </button>
                      <button
                        className="chat-project-add"
                        type="button"
                        aria-label={copy.newChatInProject(project.title)}
                        title={copy.newChatInThisProject}
                        disabled={remoteBusy}
                        onClick={() => {
                          if (!selectedWorkspaceNodeId || !onNewRemote) return;
                          setSelectedRemoteProjectId(project.projectId);
                          void onNewRemote(selectedWorkspaceNodeId, project.projectId);
                        }}
                      >
                        <SvgIcon name="plus" size={11} />
                      </button>
                    </div>
                    {selected && (
                      <div className="chat-project-sessions chat-remote-project-sessions">
                        {!history && (
                          <div className="chat-session-empty chat-remote-loading">
                            <SvgIcon name="spinner" size={13} />
                            {tr(language, "正在读取远程会话…", "Loading remote conversations…", "Cargando conversaciones remotas…")}
                          </div>
                        )}
                        {history?.sessions
                          .filter((session) => !isSearching || (session.title || "").toLowerCase().includes(normalizedSearch) || (session.model || "").toLowerCase().includes(normalizedSearch))
                          .map(renderRemoteSessionItem)}
                        {history && history.sessions.length === 0 && (
                          <div className="chat-session-empty">
                            {tr(language, "这个项目还没有对话。", "No conversations in this project yet.", "Este proyecto aún no tiene conversaciones.")}
                          </div>
                        )}
                        {history?.hasMore && (
                          <div className="chat-session-empty">
                            {tr(language, "显示最近 50 个会话", "Showing the latest 50 conversations", "Mostrando las 50 conversaciones más recientes")}
                          </div>
                        )}
                      </div>
                    )}
                  </section>
                );
              })}
            </>
          ) : (
            <>
              {pinnedSessions.length > 0 && (() => {
                const expanded = isSearching || expandedSessionGroups.has(PINNED_SESSION_GROUP_ID);
                const visibleSessions = expanded
                  ? pinnedSessions
                  : sessionsForCollapsedGroup(pinnedSessions, currentId, attentionIds);
                return (
                  <section className="chat-session-group chat-pinned-group">
                    <div className="chat-sidebar-label">{copy.pinnedSection}</div>
                    {visibleSessions.map((session) => renderSessionItem(session))}
                    {!isSearching && renderSessionGroupToggle(
                      PINNED_SESSION_GROUP_ID,
                      pinnedSessions.length,
                      visibleSessions.length,
                      expanded,
                    )}
                  </section>
                );
              })()}
              <div className="chat-sidebar-label chat-projects-label">
                {tr(language, "本机项目", "Local projects", "Proyectos locales")}
              </div>
              {orderedGroups.length === 0 && (isSearching ? pinnedSessions.length === 0 : groups.length === 0) && (
                <div className="chat-session-empty">{copy.noMatchingChats}</div>
              )}
              {orderedGroups.map((group) => {
                const collapsed = !isSearching && collapsedProjectIds.has(group.id);
                const expanded = isSearching || expandedSessionGroups.has(group.id);
                const visibleSessions = expanded
                  ? group.sessions
                  : sessionsForCollapsedGroup(group.sessions, currentId, attentionIds);
                const dragStyle: CSSProperties | undefined = draggedProjectId === group.id
                  ? { transform: `translateY(${draggedProjectOffsetY}px)` }
                  : undefined;
                return (
                  <section
                    className={`chat-session-group chat-local-project-group${draggedProjectId === group.id ? " dragging" : ""}`}
                    key={group.id}
                    data-chat-project-id={group.id}
                    ref={setGroupRef(group.id)}
                    style={dragStyle}
                  >
                    <div
                      className={`chat-sidebar-label chat-project-label${canReorderProjects ? " can-reorder" : ""}`}
                      data-chat-project-label-id={group.id}
                      onPointerDown={(event) => startProjectDrag(event, group.id)}
                      onContextMenu={(event) => handleProjectContextMenu(event, group.id)}
                    >
                      <div
                        className="chat-project-toggle"
                        role="heading"
                        aria-level={2}
                        aria-label={`${group.label}, ${copy.chatsCount(group.sessions.length)}`}
                      >
                        <span className="chat-project-caret" aria-hidden="true">
                          <FolderIcon open={!collapsed} />
                        </span>
                        <span className="chat-project-label-text" title={group.label}>{group.label}</span>
                        <button
                          className="chat-project-collapse"
                          type="button"
                          aria-label={collapsed ? copy.expandProject(group.label) : copy.collapseProject(group.label)}
                          title={collapsed ? copy.expandProject(group.label) : copy.collapseProject(group.label)}
                          aria-expanded={!collapsed}
                          aria-controls={`chat-project-sessions-${group.id}`}
                          onPointerDown={(event) => event.stopPropagation()}
                          onClick={(event) => {
                            event.stopPropagation();
                            toggleProject(group.id);
                          }}
                        >
                          <SvgIcon name={collapsed ? "chevronRight" : "chevronDown"} size={12} />
                        </button>
                      </div>
                      <button
                        className="chat-project-add"
                        type="button"
                        aria-label={copy.newChatInProject(group.label)}
                        title={copy.newChatInThisProject}
                        disabled={busy}
                        onPointerDown={(event) => event.stopPropagation()}
                        onClick={(event) => {
                          event.preventDefault();
                          event.stopPropagation();
                          requestLocalNewChat(group.id);
                        }}
                      >
                        <SvgIcon name="plus" size={11} />
                      </button>
                    </div>
                    <div
                      className="chat-project-sessions"
                      id={`chat-project-sessions-${group.id}`}
                      hidden={collapsed}
                    >
                      {visibleSessions.map((session) => renderSessionItem(session))}
                      {!isSearching && renderSessionGroupToggle(
                        group.id,
                        group.sessions.length,
                        visibleSessions.length,
                        expanded,
                      )}
                    </div>
                  </section>
                );
              })}
            </>
          )}
        </div>
      </div>
      {openMenu && createPortal(
        <div
          ref={menuRef}
          className="chat-session-menu"
          role="menu"
          style={menuStyle}
          onClick={(event) => event.stopPropagation()}
          onContextMenu={(event) => event.preventDefault()}
        >
          {openMenu.kind === "session" && (() => {
            const session = sessions.find((s) => s.id === openMenu.id);
            if (!session) return null;
            return (
              <>
                <button
                  role="menuitem"
                  className={session.pinned ? "active" : ""}
                  onClick={(event) => {
                    event.stopPropagation();
                    onTogglePinned(session.id);
                    closeMenu();
                  }}
                >
                  {session.pinned
                    ? (tr(language, "取消置顶", "Unpin", "Desfijar"))
                    : (tr(language, "置顶", "Pin", "Fijar"))}
                  <span className="chat-session-menu-key">P</span>
                </button>
                <button
                  role="menuitem"
                  onClick={(event) => {
                    event.stopPropagation();
                    toggleUnread(session.id);
                    closeMenu();
                  }}
                >
                  {unreadIds.has(session.id)
                    ? (tr(language, "标为已读", "Mark as read", "Marcar como leído"))
                    : (tr(language, "标为未读", "Mark as unread", "Marcar como no leído"))}
                  <span className="chat-session-menu-key">U</span>
                </button>
                <button
                  role="menuitem"
                  onClick={(event) => {
                    event.stopPropagation();
                    beginRename(session);
                    closeMenu();
                  }}
                >
                  {tr(language, "重命名", "Rename", "Cambiar nombre")}
                  <span className="chat-session-menu-key">R</span>
                </button>
                <div className="chat-session-menu-divider" role="separator" />
                <button
                  role="menuitem"
                  className="danger"
                  onClick={(event) => {
                    event.stopPropagation();
                    onDelete(session.id);
                    closeMenu();
                  }}
                >
                  {tr(language, "删除", "Delete", "Eliminar")}
                  <span className="chat-session-menu-key">D</span>
                </button>
              </>
            );
          })()}
          {openMenu.kind === "project" && (() => {
            const project = projects.find((p) => p.id === openMenu.id);
            const isRemovable = openMenu.id !== "default" && Boolean(onDeleteProject);
            return (
              <>
                <button
                  role="menuitem"
                  onClick={(event) => {
                    event.stopPropagation();
                    requestLocalNewChat(openMenu.id);
                    closeMenu();
                  }}
                >
                  {tr(language, "新建任务", "New task", "Nueva tarea")}
                </button>
                {project?.path && (
                  <button
                    role="menuitem"
                    onClick={(event) => {
                      event.stopPropagation();
                      void fileReveal(project.path).catch(() => undefined);
                      closeMenu();
                    }}
                  >
                    {tr(language, "在资源管理器中显示", "Reveal in Explorer", "Mostrar en el Explorador")}
                  </button>
                )}
                {isRemovable && (
                  <>
                    <div className="chat-session-menu-divider" role="separator" />
                    <button
                      role="menuitem"
                      className="danger"
                      onClick={(event) => {
                        event.stopPropagation();
                        void onDeleteProject?.(openMenu.id);
                        closeMenu();
                      }}
                    >
                      {tr(language, "从列表中移除项目", "Remove project", "Quitar proyecto")}
                    </button>
                  </>
                )}
              </>
            );
          })()}
        </div>,
        document.body,
      )}
    </aside>
  );
}
