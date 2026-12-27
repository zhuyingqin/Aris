// Per-chat session controls: permission mode, computer use, Git and the
// context meter. The main chat shows them in the window header; the side
// panel and embedded chats have no header and keep them in the composer.
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";

import type { GitWorkspaceSnapshot } from "../api/tauri";
import { tr } from "../language";
import { useStore } from "../store";
import { SvgIcon } from "../SvgIcon";
import type { PermissionModeView } from "../types";
import { ComputerUsePill } from "./ComputerUseControls";
import { CHAT_COPY } from "./i18n";
import "./ChatComposerGit.css";
import "./ChatSessionControls.css";

/** Where the controls sit; menus open away from the edge they are on. */
export type ChatControlsPlacement = "header" | "footer";

const PERMISSION_OPTIONS = [
  { value: "read-only" },
  { value: "workspace-write" },
  { value: "prompt" },
  { value: "danger-full-access" },
];

/** Closes a popup on a click outside `ref` or on Escape. */
function useDismiss(open: boolean, ref: RefObject<HTMLElement | null>, close: () => void) {
  useEffect(() => {
    if (!open) return;
    const onMouseDown = (event: MouseEvent) => {
      if (ref.current && !ref.current.contains(event.target as Node)) close();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    document.addEventListener("mousedown", onMouseDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onMouseDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open, ref, close]);
}

export function ChatExportMenu({ busy, empty, exporting, onChat, onDebug }: {
  busy: boolean; empty: boolean; exporting: boolean; onChat: () => void; onDebug: () => void;
}) {
  const language = useStore((state) => state.language);
  const copy = CHAT_COPY[language];
  const label = tr(language, "导出", "Export", "Exportar");
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const close = useRef(() => setOpen(false)).current;
  useDismiss(open, ref, close);
  return (
    <div ref={ref} className="chat-pill-wrap chat-export-menu">
      <button type="button" className="chat-export-btn" disabled={empty || exporting}
        aria-label={label} title={label} aria-expanded={open} onClick={() => setOpen(value => !value)}>
        <SvgIcon name={exporting ? "spinner" : "download"} size={16} />
      </button>
      {open && <div className="chat-pill-menu chat-pill-menu-right" role="group" aria-label={label}>
        <button type="button" className="chat-pill-menu-item" disabled={busy || empty || exporting}
          onClick={() => { close(); onChat(); }}>{copy.exportChat}</button>
        <button type="button" className="chat-pill-menu-item" disabled={empty || exporting}
          onClick={() => { close(); onDebug(); }}>{copy.exportDebugZip}</button>
      </div>}
    </div>
  );
}

export function ContextRing({ used, max, budget }: { used: number; max: number; budget?: number | null }) {
  const language = useStore((state) => state.language);
  const rawPct = max > 0 ? used / max : 0;
  const pct = Math.min(1, Math.max(0, rawPct));
  const radius = 9;
  const circ = 2 * Math.PI * radius;
  const dash = pct * circ;
  const stroke = rawPct < 0.5 ? "var(--green)" : rawPct < 0.8 ? "var(--amber)" : "var(--red)";
  const label = used === 0 ? "0%" : rawPct < 0.01 ? "<1%" : `${Math.round(rawPct * 100)}%`;
  const usedK = used >= 1000 ? `${(used / 1000).toFixed(0)}k` : String(used);
  const maxK = max >= 1000 ? `${(max / 1000).toFixed(0)}k` : String(max);
  const usage = tr(language, `上下文已用 ${label}（${usedK} / ${maxK} tokens）`, `Context window: ${label} used (${usedK} / ${maxK} tokens)`, `Ventana de contexto: ${label} usado (${usedK} / ${maxK} tokens)`);
  const hint = budget ? tr(language, "自动压缩阈值", "Auto-compaction threshold", "Umbral de compactación") : "";
  return (
    <div className="ctx-ring" title={budget ? `${usage} · ${hint} ${budget / 1000}K` : usage}>
      <svg width="22" height="22" viewBox="0 0 22 22" aria-hidden="true">
        <circle cx="11" cy="11" r={radius} fill="none" stroke="var(--border)" strokeWidth="2.5" />
        {pct > 0 && (
          <circle
            cx="11" cy="11" r={radius}
            fill="none" stroke={stroke} strokeWidth="2.5"
            strokeDasharray={`${dash} ${circ}`}
            strokeLinecap="round"
            transform="rotate(-90 11 11)"
          />
        )}
      </svg>
      <span className="ctx-ring-label">{label}</span>
    </div>
  );
}

export function PermissionMenu({
  permission,
  disabled,
  onChange,
}: {
  permission: PermissionModeView;
  disabled: boolean;
  onChange: (mode: string) => void;
}) {
  const language = useStore((state) => state.language);
  const copy = CHAT_COPY[language];
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const close = useRef(() => setOpen(false)).current;
  useDismiss(open, ref, close);
  return (
    <div className="chat-pill-wrap" ref={ref} data-onboarding-target="permission">
      <button
        className={`chat-pill chat-perm-pill chat-perm-${permission.mode}`}
        onClick={() => setOpen((value) => !value)}
        disabled={disabled}
        title={permission.description ?? copy.permissionMode}
        aria-haspopup="menu"
        aria-expanded={open}
      >
        {copy.permissionLabels[permission.mode] ?? permission.label}
        <span className="chat-pill-chevron"><SvgIcon name="chevronDown" size={12} /></span>
      </button>
      {open && (
        <div className="chat-pill-menu" role="menu">
          {PERMISSION_OPTIONS.map((option) => (
            <button
              key={option.value}
              className={`chat-pill-menu-item${permission.mode === option.value ? " active" : ""}`}
              role="menuitem"
              onClick={() => {
                void onChange(option.value);
                setOpen(false);
              }}
            >
              {copy.permissionLabels[option.value] ?? option.value}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

export interface GitMenuProps {
  repository: GitWorkspaceSnapshot | null;
  placement: ChatControlsPlacement;
  onOpenGit?: () => void;
  onRefreshGit?: () => void | Promise<void>;
  onInitializeGit?: () => void | Promise<void>;
  onSwitchGitBranch?: (branch: string) => void | Promise<void>;
  onCreateGitBranch?: (branch: string) => void | Promise<void>;
}

export function GitMenu({
  repository,
  placement,
  onOpenGit,
  onRefreshGit,
  onInitializeGit,
  onSwitchGitBranch,
  onCreateGitBranch,
}: GitMenuProps) {
  const language = useStore((state) => state.language);
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const [branchesOpen, setBranchesOpen] = useState(false);
  const [creatingBranch, setCreatingBranch] = useState(false);
  const [newBranch, setNewBranch] = useState("");
  const [actionBusy, setActionBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const anchorRef = useRef<HTMLDivElement>(null);
  const popupRef = useRef<HTMLDivElement>(null);
  const [layout, setLayout] = useState({ left: 0, maxHeight: 430 });
  const close = useRef(() => setOpen(false)).current;
  useDismiss(open, anchorRef, close);

  const label = repository
    ? !repository.gitAvailable
      ? (tr(language, "Git 不可用", "Git unavailable", "Git no disponible"))
      : !repository.isRepository
        ? (tr(language, "未初始化 Git", "No Git repository", "Sin repositorio Git"))
        : repository.detached
          ? "Detached HEAD"
          : (repository.branch ?? (tr(language, "未知分支", "Unknown branch", "Rama desconocida")))
    : (tr(language, "正在读取 Git…", "Reading Git…", "Leyendo Git…"));
  const changeCount = repository?.isRepository ? repository.files.length : 0;
  const filteredBranches = (repository?.branches ?? []).filter((branch) => (
    branch.name.toLowerCase().includes(search.trim().toLowerCase())
  ));
  const showBranches = branchesOpen || Boolean(search.trim());

  useLayoutEffect(() => {
    const anchor = anchorRef.current;
    const popup = popupRef.current;
    if (!open || !anchor || !popup) return;
    const positionMenu = () => {
      const rect = anchor.getBoundingClientRect();
      const width = popup.getBoundingClientRect().width;
      const viewportLeft = Math.max(8, Math.min(rect.left, window.innerWidth - width - 8));
      const left = viewportLeft - rect.left;
      // Opens upward from the composer and downward from the header.
      const room = placement === "header" ? window.innerHeight - rect.bottom : rect.top;
      const maxHeight = Math.max(0, Math.min(430, room - 15));
      setLayout(previous => Math.abs(previous.left - left) < 0.5 && Math.abs(previous.maxHeight - maxHeight) < 0.5
        ? previous : { left, maxHeight });
    };
    positionMenu();
    const observer = new ResizeObserver(positionMenu);
    observer.observe(anchor);
    observer.observe(popup);
    window.addEventListener("resize", positionMenu);
    return () => { observer.disconnect(); window.removeEventListener("resize", positionMenu); };
  }, [open, placement]);

  const runAction = async (action?: () => void | Promise<void>, closeAfter = false) => {
    if (!action || actionBusy) return;
    setActionBusy(true);
    setError(null);
    try {
      await action();
      if (closeAfter) setOpen(false);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setActionBusy(false);
    }
  };
  const submitNewBranch = () => {
    const branch = newBranch.trim();
    if (!branch || !onCreateGitBranch) return;
    void runAction(async () => {
      await onCreateGitBranch(branch);
      setNewBranch("");
      setCreatingBranch(false);
    }, true);
  };

  return (
    <div className="chat-workspace-bar" aria-label={tr(language, "Git 工作区", "Git workspace", "Espacio de trabajo Git")}>
      <div className="chat-git-menu-anchor" ref={anchorRef}>
        <button
          type="button"
          className={`chat-workspace-item chat-workspace-git${repository?.hasConflicts ? " has-conflicts" : ""}`}
          onClick={() => {
            setOpen((value) => !value);
            setError(null);
          }}
          aria-haspopup="menu"
          aria-expanded={open}
          aria-label={tr(language, `Git 菜单，${label}`, `Git menu, ${label}`, `Menú de Git, ${label}`)}
          title={label}
        >
          <SvgIcon name="branch" size={14} />
          <span className="chat-workspace-branch">{label}</span>
          {changeCount > 0 && <span className="chat-workspace-change-count">{changeCount}</span>}
          <SvgIcon name="chevronDown" size={11} className="chat-workspace-chevron" />
        </button>
        {open && (
          <div className="chat-git-menu" ref={popupRef} style={layout} role="menu" aria-label={tr(language, "Git 操作", "Git actions", "Acciones de Git")}>
            <label className="chat-git-menu-search">
              <SvgIcon name="search" size={14} />
              <input
                type="search"
                value={search}
                autoFocus
                placeholder={tr(language, "搜索分支和操作", "Search branches and actions", "Buscar ramas y acciones")}
                aria-label={tr(language, "搜索分支和操作", "Search branches and actions", "Buscar ramas y acciones")}
                onChange={(event) => setSearch(event.target.value)}
              />
            </label>
            <div className="chat-git-menu-actions">
              <button
                type="button"
                role="menuitem"
                disabled={actionBusy || !onRefreshGit}
                onClick={() => void runAction(onRefreshGit)}
              >
                <SvgIcon name="refresh" size={14} />
                <span>{tr(language, "刷新 Git 状态", "Refresh Git status", "Actualizar estado de Git")}</span>
              </button>
              {repository?.isRepository ? (
                <>
                  <button
                    type="button"
                    role="menuitem"
                    disabled={!onOpenGit}
                    onClick={() => {
                      setOpen(false);
                      onOpenGit?.();
                    }}
                  >
                    <SvgIcon name="modified" size={14} />
                    <span>{tr(language, "查看更改与提交…", "View changes and commit…", "Ver cambios y hacer commit…")}</span>
                  </button>
                  <button
                    type="button"
                    role="menuitem"
                    disabled={actionBusy || !onCreateGitBranch}
                    onClick={() => setCreatingBranch((value) => !value)}
                  >
                    <SvgIcon name="branch" size={14} />
                    <span>{tr(language, "新建分支…", "New branch…", "Nueva rama…")}</span>
                  </button>
                </>
              ) : repository?.gitAvailable ? (
                <button
                  type="button"
                  role="menuitem"
                  disabled={actionBusy || !onInitializeGit}
                  onClick={() => void runAction(onInitializeGit)}
                >
                  <SvgIcon name="plus" size={14} />
                  <span>{tr(language, "初始化 Git 仓库", "Initialize Git repository", "Inicializar repositorio Git")}</span>
                </button>
              ) : null}
            </div>
            {creatingBranch && repository?.isRepository && (
              <div className="chat-git-new-branch">
                <input
                  value={newBranch}
                  placeholder={tr(language, "新分支名称", "New branch name", "Nombre de la nueva rama")}
                  aria-label={tr(language, "新分支名称", "New branch name", "Nombre de la nueva rama")}
                  disabled={actionBusy}
                  onChange={(event) => setNewBranch(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") submitNewBranch();
                  }}
                />
                <button type="button" disabled={actionBusy || !newBranch.trim()} onClick={submitNewBranch}>
                  {tr(language, "创建", "Create", "Crear")}
                </button>
              </div>
            )}
            {repository?.isRepository && (
              <section className="chat-git-branch-section">
                <button
                  type="button"
                  className="chat-git-branch-heading"
                  aria-expanded={showBranches}
                  onClick={() => setBranchesOpen((value) => !value)}
                >
                  <SvgIcon name={showBranches ? "chevronDown" : "chevronRight"} size={12} />
                  <span>{tr(language, "本地分支", "Local branches", "Ramas locales")}</span>
                  <small>{repository.branches.length}</small>
                </button>
                {showBranches && (
                  <div className="chat-git-branch-list">
                    {filteredBranches.map((branch) => (
                      <button
                        type="button"
                        role="menuitem"
                        key={branch.name}
                        className={branch.current ? "active" : ""}
                        disabled={actionBusy || branch.current || !onSwitchGitBranch}
                        onClick={() => void runAction(() => onSwitchGitBranch?.(branch.name), true)}
                      >
                        <SvgIcon name="branch" size={13} />
                        <span>{branch.name}</span>
                        {branch.current && <SvgIcon name="check" size={13} />}
                      </button>
                    ))}
                    {filteredBranches.length === 0 && (
                      <p>{tr(language, "没有匹配的本地分支", "No matching local branches", "No hay ramas locales que coincidan")}</p>
                    )}
                  </div>
                )}
              </section>
            )}
            {error && <div className="chat-git-menu-error" role="alert">{error}</div>}
          </div>
        )}
      </div>
    </div>
  );
}

export interface ChatSessionControlsProps extends Omit<GitMenuProps, "repository" | "placement"> {
  /** A turn is running: permission and computer use are fixed until it ends. */
  busy: boolean;
  permission?: PermissionModeView | null;
  permissionBusy?: boolean;
  onPermissionChange?: (mode: string) => void;
  computerUse?: { enabled: boolean; busy: boolean; onChange: (enabled: boolean) => void } | null;
  /** `undefined` hides Git; `null` means it is still being read. */
  gitWorkspace?: GitWorkspaceSnapshot | null;
  contextUsed?: number;
  contextMax?: number | null;
}

/** The whole set in one row, for the window header. */
export function ChatHeaderControls({
  busy,
  permission,
  permissionBusy,
  onPermissionChange,
  computerUse,
  gitWorkspace,
  contextUsed,
  contextMax,
  ...git
}: ChatSessionControlsProps) {
  const language = useStore((state) => state.language);
  const showContext = contextMax != null && contextMax > 0;
  const showPermission = permission != null && Boolean(onPermissionChange);
  if (!showPermission && !computerUse && gitWorkspace === undefined && !showContext) return null;
  return (
    <div className="chat-head-session" data-tauri-drag-region aria-label={tr(language, "本对话设置", "This chat's settings", "Ajustes de este chat")}>
      {showPermission && onPermissionChange && permission && (
        <PermissionMenu permission={permission} disabled={Boolean(permissionBusy) || busy} onChange={onPermissionChange} />
      )}
      {computerUse && (
        <ComputerUsePill
          language={language}
          enabled={computerUse.enabled}
          // Fixed for a running turn: the backend refuses the switch then.
          disabled={computerUse.busy || busy}
          onChange={computerUse.onChange}
        />
      )}
      {gitWorkspace !== undefined && <GitMenu repository={gitWorkspace} placement="header" {...git} />}
      {showContext && <ContextRing used={contextUsed ?? 0} max={contextMax} />}
    </div>
  );
}
