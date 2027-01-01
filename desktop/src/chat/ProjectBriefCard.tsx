import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import {
  backgroundProcessStop,
  backgroundProcessesList,
  configGet,
  configSet,
  gitStatus,
  isTauri,
  projectBriefGet,
  type BackgroundProcessView,
  type GitWorkspaceSnapshot,
  type ProjectBriefView,
  type ProjectIntentStatus,
  type TokenReport,
} from "../api/tauri";
import type { Language } from "../store";
import { tr } from "../language";
import { notifyReviewPreferenceUpdated, onReviewPreferenceUpdated } from "../modelEvents";
import { SvgIcon } from "../SvgIcon";
import { subscribeGitWorkspaceStatus } from "../git/workspaceStatusEvents";
import ChatImagePreview from "./ChatImagePreview";
import TokenReportDetails from "./TokenReportDetails";
import type { ImageAssistActivity } from "../remote/imageAssistActivity";

const PROJECT_BRIEF_UPDATED_EVENT = "somniq:project-brief-updated";

export function notifyProjectBriefUpdated() {
  window.dispatchEvent(new CustomEvent(PROJECT_BRIEF_UPDATED_EVENT));
}

interface ProjectBriefPreference {
  hidden: boolean;
}

// v2: the summary starts collapsed and opens only when the user clicks the
// toggle. Bumping the key drops v1 records, which were mostly the old
// open-by-default state rather than a deliberate choice.
function preferenceKey(projectId: string) {
  return `somniq-project-brief-v2:${projectId}`;
}

function loadPreference(projectId: string): ProjectBriefPreference {
  try {
    const raw = localStorage.getItem(preferenceKey(projectId));
    if (!raw) return { hidden: true };
    const parsed = JSON.parse(raw) as Partial<ProjectBriefPreference>;
    return { hidden: parsed.hidden !== false };
  } catch {
    return { hidden: true };
  }
}

export function useProjectBrief(projectId?: string | null) {
  const id = projectId ?? "default";
  const [brief, setBrief] = useState<ProjectBriefView | null>(null);
  const [repository, setRepository] = useState<GitWorkspaceSnapshot | null>(null);
  const [preference, setPreference] = useState<ProjectBriefPreference>(() => loadPreference(id));
  const [reviewEnabled, setReviewEnabledState] = useState(false);
  const [reviewSaving, setReviewSaving] = useState(false);
  const [reviewError, setReviewError] = useState<string | null>(null);
  const projectIdRef = useRef(id);
  projectIdRef.current = id;

  const refresh = useCallback(async () => {
    if (!isTauri()) return null;
    const [nextBrief, nextRepository] = await Promise.all([
      projectBriefGet(id).catch(() => null),
      gitStatus().catch(() => null),
    ]);
    if (projectIdRef.current === id) {
      setBrief(nextBrief);
      setRepository(nextRepository);
    }
    return nextBrief;
  }, [id]);

  useEffect(() => {
    setPreference(loadPreference(id));
    setBrief(null);
    setRepository(null);
    void refresh();
  }, [id, refresh]);

  useEffect(() => {
    let active = true;
    const unsubscribe = onReviewPreferenceUpdated((enabled) => {
      active = false; // A confirmed change supersedes an older configGet.
      setReviewEnabledState(enabled);
      setReviewError(null);
    });
    if (!isTauri()) return unsubscribe;
    void configGet()
      .then((config) => {
        if (active) setReviewEnabledState(config.reviewEnabled === true);
      })
      .catch((error) => {
        if (active) setReviewError(String(error));
      });
    return () => {
      active = false;
      unsubscribe();
    };
  }, []);

  useEffect(() => {
    const listener = () => void refresh();
    window.addEventListener(PROJECT_BRIEF_UPDATED_EVENT, listener);
    return () => window.removeEventListener(PROJECT_BRIEF_UPDATED_EVENT, listener);
  }, [refresh]);

  useEffect(() => subscribeGitWorkspaceStatus(setRepository), []);

  useEffect(() => {
    const listener = () => void refresh();
    window.addEventListener("focus", listener);
    return () => window.removeEventListener("focus", listener);
  }, [refresh]);

  const updatePreference = useCallback((patch: Partial<ProjectBriefPreference>) => {
    setPreference((current) => {
      const next = { ...current, ...patch };
      try {
        localStorage.setItem(preferenceKey(id), JSON.stringify(next));
      } catch {
        // The visible in-memory preference still works when storage is blocked.
      }
      return next;
    });
  }, [id]);

  const setHidden = useCallback((hidden: boolean) => updatePreference({ hidden }), [updatePreference]);

  const setReviewEnabled = useCallback(async (enabled: boolean) => {
    setReviewSaving(true);
    setReviewError(null);
    try {
      const confirmed = isTauri() ? (await configSet({ reviewEnabled: enabled })).reviewEnabled : enabled;
      notifyReviewPreferenceUpdated(confirmed);
    } catch (error) {
      setReviewError(String(error));
    } finally {
      setReviewSaving(false);
    }
  }, []);

  return {
    brief,
    repository,
    hidden: preference.hidden,
    reviewEnabled,
    reviewSaving,
    reviewError,
    refresh,
    setHidden,
    setReviewEnabled,
  };
}

const BACKGROUND_POLL_MS = 3_000;

/** Shell services the agent left running — `run_in_background` commands plus
 * services a shell forked with `&` and the registry adopted. Polled because a
 * background process starts and exits outside any UI event. */
export function useBackgroundProcesses(pollMs: number = BACKGROUND_POLL_MS) {
  const [processes, setProcesses] = useState<BackgroundProcessView[]>([]);
  const [stopping, setStopping] = useState<number[]>([]);

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    const poll = () => {
      backgroundProcessesList()
        .then((next) => {
          if (active) setProcesses(next);
        })
        .catch(() => {
          if (active) setProcesses([]);
        });
    };
    poll();
    const timer = window.setInterval(poll, pollMs);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [pollMs]);

  const stop = useCallback(async (pid: number) => {
    setStopping((current) => (current.includes(pid) ? current : [...current, pid]));
    try {
      setProcesses(await backgroundProcessStop(pid));
    } catch {
      // Leave the entry in place; the next poll reports what really happened.
    } finally {
      setStopping((current) => current.filter((item) => item !== pid));
    }
  }, []);

  return { processes, stopping, stop };
}

/** The registry's marker for a service a shell forked with `&`. */
const ADOPTED_MARKER = " [left running by the shell]";

/** `bash background: npm run dev` → shell `bash`, command `npm run dev`. The
 * adopted marker becomes a flag so it does not crowd out the command. */
export function describeBackgroundProcess(label: string) {
  const adopted = label.endsWith(ADOPTED_MARKER);
  const base = adopted ? label.slice(0, -ADOPTED_MARKER.length) : label;
  const separator = base.indexOf(": ");
  if (separator < 0) return { shell: "", command: base, adopted };
  return {
    shell: base.slice(0, separator).replace(/ background$/, ""),
    command: base.slice(separator + 2),
    adopted,
  };
}

export function formatElapsed(elapsedMs: number) {
  const seconds = Math.max(0, Math.floor(elapsedMs / 1_000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

const COPY = {
  cn: {
    title: "项目摘要",
    mission: "使命",
    criteria: "成功标准",
    hide: "收回项目摘要",
    review: "自动审核",
    reviewShort: "审核",
    reviewOn: "已开启",
    reviewOff: "已关闭",
    reviewToggle: "切换自动审核",
    reviewHintOn: "仅当执行模型判断有必要时，由独立 Reviewer 核对是否按要求完成",
    reviewHintOff: "后续聊天将跳过自动 Reviewer",
    context: "本对话上下文",
    contextShort: "上下文",
    running: "后台运行中",
    runningHint: "由代理启动；退出应用时会连同它启动的子进程一起结束",
    runningStop: "停止",
    runningStopping: "停止中",
    runningLog: "日志",
    runningNoLog: "无输出日志（由 shell 的 & 启动，未重定向）",
    runningAdopted: "shell 遗留",
  },
  en: {
    title: "Project summary",
    mission: "Mission",
    criteria: "Success criteria",
    hide: "Hide project summary",
    review: "Automatic review",
    reviewShort: "Review",
    reviewOn: "On",
    reviewOff: "Off",
    reviewToggle: "Toggle automatic review",
    reviewHintOn: "The Executor requests an independent check against your requirements only when needed",
    reviewHintOff: "Future chat turns will skip the automatic Reviewer",
    context: "This chat's context",
    contextShort: "Context",
    running: "Running in background",
    runningHint: "Started by the agent; stops with its child processes when the app quits",
    runningStop: "Stop",
    runningStopping: "Stopping…",
    runningLog: "Log",
    runningNoLog: "No output log (started in the background with & and not redirected)",
    runningAdopted: "left by the shell",
  },
  es: {
    title: "Resumen del proyecto",
    mission: "Misión",
    criteria: "Criterios de éxito",
    hide: "Ocultar el resumen del proyecto",
    review: "Revisión automática",
    reviewShort: "Revisión",
    reviewOn: "Activada",
    reviewOff: "Desactivada",
    reviewToggle: "Activar o desactivar la revisión automática",
    reviewHintOn: "El Ejecutor solicita una revisión independiente de los requisitos solo cuando es necesario",
    reviewHintOff: "Los próximos turnos del chat omitirán el Revisor automático",
    context: "Contexto de este chat",
    contextShort: "Contexto",
    running: "En ejecución en segundo plano",
    runningHint: "Iniciado por el agente; se detiene junto con sus procesos hijos al cerrar la app",
    runningStop: "Detener",
    runningStopping: "Deteniendo…",
    runningLog: "Registro",
    runningNoLog: "Sin registro de salida (lanzado por la shell con &, sin redirigir)",
    runningAdopted: "dejado por la shell",
  },
} satisfies Record<Language, Record<string, string>>;

function intentStatusLabel(status: ProjectIntentStatus | undefined, language: Language) {
  return status === "established"
    ? tr(language, "已形成", "Established", "Consolidado")
    : tr(language, "识别中", "Emerging", "En formación");
}

/** The backend's stand-in when AGENTS.md has no mission section
 * (`project_brief` in crates/runtime/src/project_goal.rs). It carries no
 * information, so the summary leaves it out. */
const PLACEHOLDER_MISSION_SUFFIX = ": define the durable project mission in AGENTS.md.";

export function isPlaceholderMission(mission: string) {
  return mission.trim().endsWith(PLACEHOLDER_MISSION_SUFFIX);
}

function RowIcon({ kind }: { kind: "goal" | "status" | "running" }) {
  const common = {
    width: 16,
    height: 16,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.7,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
    "aria-hidden": true,
  };
  if (kind === "goal") return <svg {...common}><path d="M5 4h14v16H5z" /><path d="m8 12 2.2 2.2L16 8.5" /></svg>;
  if (kind === "running") return <svg {...common}><rect x="3" y="4.5" width="18" height="15" rx="2.5" /><path d="m7.5 10 2.5 2-2.5 2M12.5 14h4" /></svg>;
  return <svg {...common}><path d="M4 18V6M4 18h16" /><path d="m7 14 4-4 3 2 5-6" /></svg>;
}

const IMAGE_ASSIST_STAGE_LABELS: Record<string, Record<Language, string>> = {
  matching: { cn: "正在匹配互助用户", en: "Matching a helper", es: "Buscando a alguien que ayude" },
  sent: { cn: "已发送，等待接受", en: "Sent, awaiting acceptance", es: "Enviado, esperando aceptación" },
  awaiting_approval: { cn: "等待对方接受", en: "Waiting for the helper to accept", es: "Esperando a que la otra persona acepte" },
  awaiting_acceptance: { cn: "等待你确认", en: "Awaiting your approval", es: "Esperando tu aprobación" },
  accepted: { cn: "已接受，正在建立会话", en: "Accepted, connecting", es: "Aceptado, conectando" },
  connecting: { cn: "正在建立临时会话", en: "Setting up a temporary session", es: "Conectando la sesión temporal" },
  connected: { cn: "临时会话已连接", en: "Temporary session connected", es: "Sesión temporal conectada" },
  requesting: { cn: "请求已送达", en: "Request delivered", es: "Solicitud entregada" },
  generating: { cn: "正在生成图片", en: "Generating image", es: "Generando imagen" },
  transferring: { cn: "正在安全回传图片", en: "Returning image securely", es: "Devolviendo la imagen de forma segura" },
  completed: { cn: "图片已传回", en: "Image received", es: "Imagen recibida" },
  declined: { cn: "请求被拒绝", en: "Request declined", es: "Solicitud rechazada" },
  failed: { cn: "图片互助失败", en: "Image assist failed", es: "Image Assist falló" },
  closed: { cn: "图片互助已结束", en: "Image assist ended", es: "Image Assist finalizado" },
};

function imageName(path: string) {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

function transferSize(bytes: number, language: Language) {
  if (bytes < 1024) return tr(language, `${bytes} 字节`, `${bytes} B`, `${bytes} B`);
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 10 || Number.isInteger(value) ? 0 : 1)} ${units[unit]}`;
}

function formatTokens(value: number): string {
  return value >= 1000 ? `${(value / 1000).toFixed(1)}k` : String(Math.round(value));
}

/** Same thresholds and rounding as the composer's context ring. */
function contextUse(used: number, max: number) {
  const ratio = max > 0 ? used / max : 0;
  return {
    percent: Math.min(100, Math.max(0, ratio * 100)),
    label: used === 0 ? "0%" : ratio < 0.01 ? "<1%" : `${Math.round(ratio * 100)}%`,
    tone: ratio < 0.5 ? "ok" : ratio < 0.8 ? "warn" : "full",
  };
}

/** A one-line row that opens a detail block below it. */
function Disclosure({ open, onToggle, className, children }: {
  open: boolean;
  onToggle: () => void;
  className?: string;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      className={`project-brief-disclosure${className ? ` ${className}` : ""}`}
      aria-expanded={open}
      onClick={onToggle}
    >
      <SvgIcon name="chevronRight" size={11} className="project-brief-disclosure-chevron" />
      {children}
    </button>
  );
}

/**
 * The summary answers two questions: what is this project doing now, and does
 * anything need me. Live items that may need the user (drift, running
 * processes, agents, image assist) come first and only when present; then the
 * current focus and goal. Show the supporting detail on first open; users
 * can fold related work and milestone details independently.
 */
export default function ProjectBriefCard({
  brief,
  language,
  onHide,
  reviewEnabled,
  reviewSaving,
  reviewError,
  onReviewEnabledChange,
  contextUsed,
  contextMax,
  compactionBudget,
  tokenReport,
  agentTasks,
  glances,
  backgroundProcesses = [],
  stoppingBackgroundPids = [],
  onStopBackgroundProcess,
  onOpenBackgroundLog,
  imageAssistActivity,
  onDismissImageAssistActivity,
}: {
  /** Null before the first substantive request; the card can still be shown
   * for background processes alone. */
  brief: ProjectBriefView | null;
  language: Language;
  onHide: () => void;
  reviewEnabled: boolean;
  reviewSaving?: boolean;
  reviewError?: string | null;
  onReviewEnabledChange: (enabled: boolean) => void;
  /** This chat's context window use; `null`/absent hides the row. */
  contextUsed?: number;
  contextMax?: number | null;
  compactionBudget?: number | null;
  tokenReport?: TokenReport | null;
  agentTasks?: ReactNode;
  /** Plugin glances (the `chat.brief` slot). */
  glances?: ReactNode;
  backgroundProcesses?: BackgroundProcessView[];
  stoppingBackgroundPids?: number[];
  onStopBackgroundProcess?: (pid: number) => void;
  onOpenBackgroundLog?: (path: string) => void;
  imageAssistActivity?: ImageAssistActivity | null;
  onDismissImageAssistActivity?: () => void;
}) {
  const copy = COPY[language];
  const labels = tr(language, {
      goal: "目标",
      milestone: "里程碑",
      status: "最近进展",
      coreFocus: "当前核心工作",
      relatedWork: "相关工作",
      drift: "偏离主线",
      criteriaProgress: (verified: number, total: number) => `标准 ${verified}/${total}`,
      reviewCoverage: (conversations: number, questions: number, messages: number) =>
        `Reviewer 按上下文 Token 增量复核 · 已覆盖 ${conversations} 个对话、${questions} 次提问，共 ${messages} 条可见消息`,
      noGoal: "SomniQ 正在从持续对话中识别本项目的长期目标。",
      noCriteria: "尚未记录可核验的成功标准",
    }, {
      goal: "Goal",
      milestone: "Milestone",
      status: "Recent progress",
      coreFocus: "Current core work",
      relatedWork: "Related work",
      drift: "Off the main line",
      criteriaProgress: (verified: number, total: number) => `${verified}/${total} criteria`,
      reviewCoverage: (conversations: number, questions: number, messages: number) =>
        `Incremental Reviewer update by context tokens · ${conversations} conversations, ${questions} questions, ${messages} visible messages`,
      noGoal: "SomniQ is identifying this project's long-term goal from your ongoing conversations.",
      noCriteria: "No verifiable success criteria recorded",
    }, {
      goal: "Objetivo",
      milestone: "Hito",
      status: "Progreso reciente",
      coreFocus: "Trabajo principal actual",
      relatedWork: "Trabajo relacionado",
      drift: "Fuera de la línea principal",
      criteriaProgress: (verified: number, total: number) => `${verified}/${total} criterios`,
      reviewCoverage: (conversations: number, questions: number, messages: number) =>
        `Revisión incremental del Revisor por tokens de contexto · ${conversations} conversaciones, ${questions} preguntas, ${messages} mensajes visibles`,
      noGoal: "SomniQ está identificando el objetivo a largo plazo de este proyecto a partir de tus conversaciones.",
      noCriteria: "No hay criterios de éxito verificables registrados",
    });
  const [relatedOpen, setRelatedOpen] = useState(true);
  const [milestoneOpen, setMilestoneOpen] = useState(true);
  const intent = brief?.intent ?? null;
  const activity = brief?.activity ?? null;
  const milestone = brief?.goal ?? null;
  const mission = brief && !isPlaceholderMission(brief.mission) ? brief.mission : null;
  const running = backgroundProcesses;
  const verifiedCriteria = milestone
    ? milestone.successCriteria.filter((_, index) => milestone.verifiedCriteria?.some((item) => item.criterionIndex === index)).length
    : 0;
  const context = contextMax != null && contextMax > 0 ? contextUse(contextUsed ?? 0, contextMax) : null;
  const transferTotal = imageAssistActivity?.transferTotalBytes ?? 0;
  const transferReceived = Math.min(imageAssistActivity?.transferReceivedBytes ?? 0, transferTotal);
  const transferProgress = transferTotal > 0 ? Math.round((transferReceived / transferTotal) * 100) : 0;
  const isTransferring = imageAssistActivity?.stage === "transferring" && transferTotal > 0;
  const transferIsSending = imageAssistActivity?.transferDirection === "sending";
  return (
    <section className="project-brief-card" aria-label={copy.title}>
      <div className="project-brief-head">
        <div className="project-brief-heading">
          <RowIcon kind="goal" />
          <span className="project-brief-title">{copy.title}</span>
        </div>
        <button
          type="button"
          role="switch"
          className={`project-brief-review-switch${reviewEnabled ? " enabled" : ""}`}
          aria-checked={reviewEnabled}
          aria-label={copy.reviewToggle}
          title={`${copy.review}: ${reviewEnabled ? copy.reviewOn : copy.reviewOff}\n${reviewEnabled ? copy.reviewHintOn : copy.reviewHintOff}`}
          disabled={reviewSaving}
          onClick={() => onReviewEnabledChange(!reviewEnabled)}
        >
          <span className="project-brief-review-switch-label">{copy.reviewShort}</span>
          <span className="project-brief-review-switch-track" aria-hidden="true">
            <span />
          </span>
        </button>
        <button type="button" className="project-brief-hide" onClick={onHide} title={copy.hide} aria-label={copy.hide}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <rect x="3.5" y="4" width="17" height="16" rx="2.5" />
            <path d="M15.5 4v16M11.5 9l-3 3 3 3" />
          </svg>
        </button>
      </div>
      {reviewError && <p className="project-brief-review-error" role="alert">{reviewError}</p>}
      {context && contextMax != null && (
        <div
          className={`project-brief-context is-${context.tone}`}
          role="meter"
          aria-label={copy.context}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(context.percent)}
          title={[`${copy.context}: ${formatTokens(contextUsed ?? 0)} / ${formatTokens(contextMax)} tokens`,
            compactionBudget ? `${tr(language, "自动压缩阈值", "Auto-compaction threshold", "Umbral de compactación")} ${compactionBudget / 1000}K` : "",
          ].filter(Boolean).join(" · ")}
        >
          <span>{copy.contextShort}</span>
          <small>{`${formatTokens(contextUsed ?? 0)} / ${formatTokens(contextMax)}`}</small>
          <span className="project-brief-context-bar" aria-hidden="true">
            <span style={{ width: `${context.percent}%` }} />
          </span>
          <strong>{context.label}</strong>
        </div>
      )}
      {tokenReport && <TokenReportDetails report={tokenReport} language={language} />}
      <div className="project-brief-body">
        {activity?.drift && (
          <div className="project-brief-row project-brief-tile project-brief-drift" role="status">
            <SvgIcon name="warning" size={16} />
            <div>
              <span>{labels.drift}</span>
              <p title={activity.drift.evidence}>{activity.drift.evidence}</p>
              <p className="project-brief-drift-suggestion" title={activity.drift.suggestion}>{activity.drift.suggestion}</p>
            </div>
          </div>
        )}
        {running.length > 0 && (
          <div className="project-brief-row project-brief-tile project-brief-running">
            <RowIcon kind="running" />
            <div>
              {/* The lifetime note is a tooltip: it is the same for every
                  process and used to cost two lines under the list. */}
              <span title={copy.runningHint}>{`${copy.running} · ${running.length}`}</span>
              <ul aria-label={copy.running} title={copy.runningHint}>
                {running.map((process) => {
                  const { shell, command, adopted } = describeBackgroundProcess(process.label);
                  const stopping = stoppingBackgroundPids.includes(process.pid);
                  const meta = [
                    shell,
                    formatElapsed(process.elapsedMs),
                    adopted ? copy.runningAdopted : "",
                  ].filter(Boolean).join(" · ");
                  return (
                    <li key={process.pid} title={`PID ${process.pid} · ${process.label}`}>
                      <em aria-hidden="true" />
                      <code>{command}</code>
                      <small>{meta}</small>
                      <div className="project-brief-running-actions">
                        {process.logPath
                          ? (
                            <button
                              type="button"
                              onClick={() => onOpenBackgroundLog?.(process.logPath ?? "")}
                              title={process.logPath}
                            >
                              {copy.runningLog}
                            </button>
                          )
                          : <span title={copy.runningNoLog}>—</span>}
                        <button
                          type="button"
                          className="project-brief-running-stop"
                          disabled={stopping}
                          onClick={() => onStopBackgroundProcess?.(process.pid)}
                        >
                          {stopping ? copy.runningStopping : copy.runningStop}
                        </button>
                      </div>
                    </li>
                  );
                })}
              </ul>
            </div>
          </div>
        )}
        {agentTasks}
        {imageAssistActivity && (
          <section className={`project-brief-image-assist is-${imageAssistActivity.stage}`} aria-label={tr(language, "图片互助", "Image assist", "Image Assist")}>
            <div className="project-brief-image-assist-head">
              <span className="project-brief-image-assist-icon" aria-hidden="true">
                <SvgIcon name={imageAssistActivity.stage === "completed" ? "check" : "image"} size={14} />
              </span>
              <div>
                <strong>{IMAGE_ASSIST_STAGE_LABELS[imageAssistActivity.stage]?.[language] ?? (tr(language, "图片互助处理中", "Image assist in progress", "Image Assist en curso"))}</strong>
                {imageAssistActivity.detail && <small>{imageAssistActivity.detail}</small>}
              </div>
              <button
                type="button"
                className="project-brief-image-assist-dismiss"
                onClick={onDismissImageAssistActivity}
                aria-label={tr(language, "关闭图片互助记录", "Dismiss image assist record", "Cerrar registro de Image Assist")}
                title={tr(language, "关闭记录，不会中断传输", "Dismiss record without interrupting transfer", "Cerrar el registro sin interrumpir la transferencia")}
              >
                <SvgIcon name="close" size={14} />
              </button>
            </div>
            {imageAssistActivity.prompt && (
              <p className="project-brief-image-assist-prompt" title={imageAssistActivity.prompt}>
                {imageAssistActivity.prompt}
              </p>
            )}
            <div className="project-brief-image-assist-meta">
              {imageAssistActivity.aspectRatio && <span>{tr(language, `比例 ${imageAssistActivity.aspectRatio}`, imageAssistActivity.aspectRatio, imageAssistActivity.aspectRatio)}</span>}
              {imageAssistActivity.matchId && <code>{`#${imageAssistActivity.matchId.slice(0, 8)}`}</code>}
            </div>
            {isTransferring && (
              <div className="project-brief-image-assist-transfer">
                <progress value={transferReceived} max={transferTotal} aria-label={tr(language, "图片回传进度", "Image return progress", "Progreso de devolución de imágenes")} />
                <div>
                  <span>{tr(language, `${transferIsSending ? "已发送" : "已接收"} ${transferSize(transferReceived, language)} / ${transferSize(transferTotal, language)} · ${transferProgress}%`, `${transferSize(transferReceived, language)} / ${transferSize(transferTotal, language)} ${transferIsSending ? "sent" : "received"} · ${transferProgress}%`, `${transferSize(transferReceived, language)} / ${transferSize(transferTotal, language)} ${transferIsSending ? "enviados" : "recibidos"} · ${transferProgress}%`)}</span>
                  {imageAssistActivity.transferArtifactCount != null && imageAssistActivity.transferCompletedArtifacts != null && (
                    <small>{tr(language, `${imageAssistActivity.transferCompletedArtifacts} / ${imageAssistActivity.transferArtifactCount} 张`, `${imageAssistActivity.transferCompletedArtifacts} / ${imageAssistActivity.transferArtifactCount} images`, `${imageAssistActivity.transferCompletedArtifacts} / ${imageAssistActivity.transferArtifactCount} imágenes`)}</small>
                  )}
                </div>
              </div>
            )}
            {imageAssistActivity.images && imageAssistActivity.images.length > 0 && (
              <div className="project-brief-image-assist-results" aria-label={tr(language, "已传回图片", "Received images", "Imágenes recibidas")}>
                {imageAssistActivity.images.map((path) => (
                  <ChatImagePreview
                    key={path}
                    src={path}
                    openPath={path}
                    title={tr(language, `打开 ${imageName(path)}`, `Open ${imageName(path)}`, `Abrir ${imageName(path)}`)}
                    alt={tr(language, "已传回的图片", "Received image", "Imagen recibida")}
                    className="project-brief-image-assist-thumbnail"
                  />
                ))}
              </div>
            )}
          </section>
        )}
        {activity && (
          <div className="project-brief-row project-brief-activity">
            <RowIcon kind="status" />
            <div>
              <span>{labels.coreFocus}</span>
              <p>{activity.coreFocus}</p>
              <small className="project-brief-coverage" title={`${activity.reviewer} · ${activity.reviewedAt}`}>
                {labels.reviewCoverage(activity.conversationCount, activity.questionCount ?? 0, activity.messageCount)}
              </small>
              {activity.relatedWork.length > 0 && (
                <>
                  <Disclosure open={relatedOpen} onToggle={() => setRelatedOpen((open) => !open)}>
                    <span>{`${labels.relatedWork} · ${activity.relatedWork.length}`}</span>
                  </Disclosure>
                  {relatedOpen && (
                    <ul className="project-brief-related">
                      {activity.relatedWork.map((item) => <li key={item} title={item}>{item}</li>)}
                    </ul>
                  )}
                </>
              )}
            </div>
          </div>
        )}
        {brief && (
          <div className="project-brief-row project-brief-goal">
            <RowIcon kind="goal" />
            <div>
              <span title={intent ? intentStatusLabel(intent.status, language) : undefined}>
                {labels.goal}
                {intent && intent.status !== "established" && (
                  <em className="project-brief-goal-status">{intentStatusLabel(intent.status, language)}</em>
                )}
              </span>
              <p className={intent ? undefined : "is-placeholder"} title={intent?.objective}>
                {intent?.objective ?? labels.noGoal}
              </p>
              {mission && (
                <div className="project-brief-mission">
                  <small>{copy.mission}</small>
                  <p title={mission}>{mission}</p>
                </div>
              )}
              {milestone && (
                <>
                  <Disclosure
                    open={milestoneOpen}
                    onToggle={() => setMilestoneOpen((open) => !open)}
                    className="project-brief-milestone"
                  >
                    <small className="project-brief-milestone-label">{labels.milestone}</small>
                    {!milestoneOpen && <span className="project-brief-milestone-text">{milestone.objective}</span>}
                    {milestone.successCriteria.length > 0 && (
                      <small className={`project-brief-milestone-progress${verifiedCriteria === milestone.successCriteria.length ? " done" : ""}`}>
                        {labels.criteriaProgress(verifiedCriteria, milestone.successCriteria.length)}
                      </small>
                    )}
                  </Disclosure>
                  {milestoneOpen && (
                    <div className="project-brief-milestone-details">
                      <p className="project-brief-milestone-objective">{milestone.objective}</p>
                      {milestone.recentStatus && (
                        <>
                          <span className="project-brief-related-label">{labels.status}</span>
                          <p>{milestone.recentStatus}</p>
                        </>
                      )}
                      <span className="project-brief-related-label">{copy.criteria}</span>
                      {milestone.successCriteria.length > 0 ? (
                        <ul className="project-brief-criteria">
                          {milestone.successCriteria.map((criterion, index) => {
                            const verification = milestone.verifiedCriteria?.find((item) => item.criterionIndex === index);
                            return (
                              <li key={criterion} className={verification ? "verified" : "pending"}>
                                <span aria-hidden="true"><SvgIcon name={verification ? "check" : "circle"} size={12} /></span>
                                <span>{criterion}</span>
                                {verification && <small title={verification.evidence.join("\n")}>{verification.reviewer}</small>}
                              </li>
                            );
                          })}
                        </ul>
                      ) : (
                        <p>{labels.noCriteria}</p>
                      )}
                    </div>
                  )}
                </>
              )}
            </div>
          </div>
        )}
      </div>
      {glances}
    </section>
  );
}
