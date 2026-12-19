import { useCallback, useEffect, useRef, useState } from "react";

import { bulkJobControl, bulkJobItems, bulkJobsList, onBulkJobsChanged, type BulkJobAction } from "../api/tauri";
import type { Language } from "../store";
import { SvgIcon } from "../SvgIcon";
import type { BulkJob, BulkJobItem, BulkJobItemStatus, BulkJobState } from "../types";
import { confirmDialog } from "../ui/appDialog";

const COPY = {
  cn: {
    heading: "批量作业",
    states: { running: "运行中", paused: "已暂停", done: "已完成", canceled: "已取消", failed: "出错" },
    statuses: { todo: "待做", running: "进行中", done: "完成", empty: "无数据", failed: "失败", refused: "被拒", skipped: "跳过" },
    of: (total: number) => `共 ${total} 条`,
    pause: "暂停",
    resume: "继续",
    retryFailed: (count: number) => `重试失败的 ${count} 条`,
    cancel: "取消作业",
    showItems: "查看条目",
    hideItems: "收起条目",
    all: "全部",
    loadMore: "加载更多",
    noItems: "没有这类条目",
    key: "条目",
    status: "状态",
    result: "结果 / 原因",
    attempts: "次数",
    resultFile: "结果文件",
    usage: (calls: number, tokens: number) => `${calls} 次模型调用 · ${tokens.toLocaleString()} token`,
    reasons: {
      user: "你暂停了这个作业。",
      interrupted: "SomniQ 关闭时作业中断了；继续会从没做完的条目接着跑。",
      refused: (host: string) => `${host} 连续拒绝了访问，作业已暂停。只有你能让它继续。`,
      noProgress: (items: number) => `连续 ${items} 条没有新结果，作业已暂停。`,
      budget: (what: string) => `预算用完（${what}），作业已暂停。`,
    },
    resumeRefused: (host: string) =>
      `${host} 此前拒绝了这个作业的访问。只有在你确认可以访问时（例如你有权限，或网站规则已改变）才应继续；继续后，网站再次拒绝时作业会再次暂停。现在继续吗？`,
    cancelConfirm: (title: string) => `取消「${title}」？已有的结果会保留，没做的条目不会再跑。`,
  },
  en: {
    heading: "Bulk jobs",
    states: { running: "Running", paused: "Paused", done: "Done", canceled: "Cancelled", failed: "Failed" },
    statuses: { todo: "To do", running: "Running", done: "Done", empty: "No data", failed: "Failed", refused: "Refused", skipped: "Skipped" },
    of: (total: number) => `${total} items`,
    pause: "Pause",
    resume: "Resume",
    retryFailed: (count: number) => `Retry ${count} failed`,
    cancel: "Cancel job",
    showItems: "Show items",
    hideItems: "Hide items",
    all: "All",
    loadMore: "Load more",
    noItems: "No items like this",
    key: "Item",
    status: "Status",
    result: "Result / reason",
    attempts: "Tries",
    resultFile: "Results file",
    usage: (calls: number, tokens: number) => `${calls} model calls · ${tokens.toLocaleString()} tokens`,
    reasons: {
      user: "You paused this job.",
      interrupted: "The job stopped when SomniQ closed; resuming picks up the unfinished items.",
      refused: (host: string) => `${host} refused access repeatedly, so the job paused. Only you can continue it.`,
      noProgress: (items: number) => `${items} items in a row brought nothing new, so the job paused.`,
      budget: (what: string) => `The budget ran out (${what}), so the job paused.`,
    },
    resumeRefused: (host: string) =>
      `${host} refused this job's requests. Continue only if you know access is allowed (you have permission, or the site's rules changed); if it refuses again the job pauses again. Continue now?`,
    cancelConfirm: (title: string) => `Cancel "${title}"? Results so far stay; the remaining items will not run.`,
  },
  es: {
    heading: "Trabajos por lotes",
    states: { running: "En curso", paused: "En pausa", done: "Terminado", canceled: "Cancelado", failed: "Error" },
    statuses: { todo: "Pendiente", running: "En curso", done: "Hecho", empty: "Sin datos", failed: "Fallido", refused: "Rechazado", skipped: "Omitido" },
    of: (total: number) => `${total} elementos`,
    pause: "Pausar",
    resume: "Reanudar",
    retryFailed: (count: number) => `Reintentar ${count} fallidos`,
    cancel: "Cancelar trabajo",
    showItems: "Ver elementos",
    hideItems: "Ocultar elementos",
    all: "Todos",
    loadMore: "Cargar más",
    noItems: "No hay elementos así",
    key: "Elemento",
    status: "Estado",
    result: "Resultado / motivo",
    attempts: "Intentos",
    resultFile: "Archivo de resultados",
    usage: (calls: number, tokens: number) => `${calls} llamadas al modelo · ${tokens.toLocaleString()} tokens`,
    reasons: {
      user: "Pausaste este trabajo.",
      interrupted: "El trabajo se detuvo al cerrar SomniQ; al reanudarlo sigue con los elementos sin terminar.",
      refused: (host: string) => `${host} negó el acceso varias veces seguidas y el trabajo se pausó. Solo tú puedes continuarlo.`,
      noProgress: (items: number) => `${items} elementos seguidos no aportaron nada nuevo y el trabajo se pausó.`,
      budget: (what: string) => `Se agotó el presupuesto (${what}) y el trabajo se pausó.`,
    },
    resumeRefused: (host: string) =>
      `${host} rechazó las solicitudes de este trabajo. Continúa solo si sabes que el acceso está permitido (tienes permiso o cambiaron las reglas del sitio); si vuelve a rechazarlas, el trabajo se pausará otra vez. ¿Continuar ahora?`,
    cancelConfirm: (title: string) => `¿Cancelar «${title}»? Los resultados obtenidos se conservan; los elementos restantes no se ejecutarán.`,
  },
} as const satisfies Record<Language, unknown>;

type Copy = (typeof COPY)[Language];

/** Bar segments in the order they fill: settled outcomes first, then work in flight, then what waits. */
const SEGMENTS: BulkJobItemStatus[] = ["done", "empty", "failed", "refused", "skipped", "running", "todo"];
const FILTERS: (BulkJobItemStatus | null)[] = [null, "done", "empty", "failed", "refused", "todo"];
const PAGE = 100;

export function pauseExplanation(state: BulkJobState, copy: Copy): string | null {
  if (state.state === "failed") return state.error;
  if (state.state !== "paused") return null;
  const reason = state.reason;
  switch (reason.kind) {
    case "user":
      return copy.reasons.user;
    case "interrupted":
      return copy.reasons.interrupted;
    case "refused":
      return copy.reasons.refused(reason.host);
    case "noProgress":
      return copy.reasons.noProgress(reason.items);
    case "budget":
      return copy.reasons.budget(reason.what);
  }
}

/** One line for an item: its result, or why it has none. */
function itemLine(item: BulkJobItem): string {
  if (item.result !== undefined && item.result !== null) {
    const text = typeof item.result === "string" ? item.result : JSON.stringify(item.result);
    return text.length > 240 ? `${text.slice(0, 240)}…` : text;
  }
  return [item.host, item.reason].filter(Boolean).join(": ");
}

function JobItems({ job, copy }: { job: BulkJob; copy: Copy }) {
  const [filter, setFilter] = useState<BulkJobItemStatus | null>(null);
  const [items, setItems] = useState<BulkJobItem[] | null>(null);
  const [more, setMore] = useState(false);
  const generation = useRef(0);

  const load = useCallback(
    async (offset: number) => {
      const asked = generation.current;
      try {
        const page = await bulkJobItems(job.id, filter, offset, PAGE);
        if (asked !== generation.current) return;
        setItems((current) => (offset === 0 ? page : [...(current ?? []), ...page]));
        setMore(page.length === PAGE);
      } catch {
        if (asked === generation.current) setItems([]);
      }
    },
    [job.id, filter],
  );

  // Reload from the top when the filter changes or the job moves on.
  useEffect(() => {
    generation.current += 1;
    void load(0);
  }, [load, job.updatedAt]);

  return (
    <div className="bulk-job-items">
      <div className="bulk-job-filters" role="group">
        {FILTERS.map((status) => (
          <button
            key={status ?? "all"}
            type="button"
            className={filter === status ? "is-active" : undefined}
            onClick={() => setFilter(status)}
          >
            {status ? copy.statuses[status] : copy.all}
            <span>{status ? job.counts[status] : job.counts.total}</span>
          </button>
        ))}
      </div>
      {items === null ? (
        <div className="bulk-job-items-empty"><span className="app-loading-spinner" /></div>
      ) : items.length === 0 ? (
        <div className="bulk-job-items-empty">{copy.noItems}</div>
      ) : (
        <table>
          <thead>
            <tr>
              <th>{copy.key}</th>
              <th>{copy.status}</th>
              <th>{copy.result}</th>
              <th>{copy.attempts}</th>
            </tr>
          </thead>
          <tbody>
            {items.map((item) => (
              <tr key={item.key} className={`bulk-job-item-${item.status}`}>
                <td title={typeof item.data === "object" ? JSON.stringify(item.data) : String(item.data ?? "")}>{item.key}</td>
                <td><span className="bulk-job-item-status">{copy.statuses[item.status]}</span></td>
                <td className="bulk-job-item-result">{itemLine(item)}</td>
                <td>{item.attempts}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {more && items && (
        <button type="button" className="bulk-job-more" onClick={() => void load(items.length)}>{copy.loadMore}</button>
      )}
    </div>
  );
}

function JobCard({
  job,
  copy,
  busy,
  onAct,
}: {
  job: BulkJob;
  copy: Copy;
  busy: boolean;
  onAct: (job: BulkJob, action: BulkJobAction) => void;
}) {
  const [open, setOpen] = useState(false);
  const { counts } = job;
  const state = job.state.state;
  const explanation = pauseExplanation(job.state, copy);
  const settled = counts.done + counts.empty + counts.failed + counts.refused + counts.skipped;
  const tokens = job.usage.inputTokens + job.usage.outputTokens;
  return (
    <article className={`bulk-job bulk-job-${state}`}>
      <header>
        <div className="tasks-card-title">
          <span className="tasks-agent-mark"><SvgIcon name="list" size={12} /></span>
          <strong title={job.spec.instruction}>{job.spec.title}</strong>
        </div>
        <span className="tasks-status">{copy.states[state]}</span>
      </header>

      <div
        className="bulk-job-bar"
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={counts.total}
        aria-valuenow={settled}
        aria-label={`${settled} / ${counts.total}`}
      >
        {SEGMENTS.map((status) =>
          counts[status] > 0 ? (
            <span
              key={status}
              className={`bulk-job-seg-${status}`}
              style={{ width: `${(counts[status] / Math.max(1, counts.total)) * 100}%` }}
              title={`${copy.statuses[status]} ${counts[status]}`}
            />
          ) : null,
        )}
      </div>
      <p className="bulk-job-counts">
        {SEGMENTS.filter((status) => counts[status] > 0).map((status) => (
          <span key={status} className={`bulk-job-count-${status}`}>{copy.statuses[status]} {counts[status]}</span>
        ))}
        <span className="bulk-job-total">{copy.of(counts.total)}</span>
      </p>
      {explanation && (
        <p className={state === "failed" || (job.state.state === "paused" && job.state.reason.kind === "refused") ? "tasks-card-error" : "bulk-job-note"}>
          {explanation}
        </p>
      )}
      <p className="tasks-card-meta bulk-job-meta">
        {job.spec.sink.file && <span title={job.spec.sink.file}>{copy.resultFile}: {job.spec.sink.file}</span>}
        <span>{copy.usage(job.usage.modelCalls, tokens)}</span>
      </p>

      <footer className="tasks-card-actions">
        {state === "running" && (
          <button type="button" disabled={busy} onClick={() => onAct(job, "pause")}>
            <SvgIcon name="stop" size={12} />{copy.pause}
          </button>
        )}
        {state === "paused" && (
          <button type="button" className="tasks-action-primary" disabled={busy} onClick={() => onAct(job, "resume")}>
            <SvgIcon name="play" size={12} />{copy.resume}
          </button>
        )}
        {counts.failed > 0 && state !== "canceled" && (
          <button type="button" disabled={busy} onClick={() => onAct(job, "retry_failed")}>
            <SvgIcon name="reset" size={12} />{copy.retryFailed(counts.failed)}
          </button>
        )}
        <button type="button" onClick={() => setOpen((value) => !value)}>
          <SvgIcon name="list" size={12} />{open ? copy.hideItems : copy.showItems}
        </button>
        {(state === "running" || state === "paused") && (
          <div className="tasks-card-more">
            <button type="button" disabled={busy} onClick={() => onAct(job, "cancel")}>
              <SvgIcon name="close" size={12} />{copy.cancel}
            </button>
          </div>
        )}
      </footer>
      {open && <JobItems job={job} copy={copy} />}
    </article>
  );
}

/**
 * Bulk jobs of the current project: progress by outcome, why a paused job
 * stopped, and the controls. Resuming a job a website refused asks first —
 * that decision is the user's, never the model's.
 */
export default function BulkJobs({
  projectId,
  language,
  showCanceled,
  onError,
}: {
  projectId: string | null;
  language: Language;
  showCanceled: boolean;
  onError: (message: string) => void;
}) {
  const copy = COPY[language];
  const [jobs, setJobs] = useState<BulkJob[]>([]);
  const [busyId, setBusyId] = useState<string | null>(null);
  const projectRef = useRef(projectId);
  projectRef.current = projectId;

  const refresh = useCallback(async () => {
    const asked = projectId;
    try {
      const list = await bulkJobsList();
      if (projectRef.current === asked) setJobs(list);
    } catch {
      // No project open: there are no jobs to show.
      if (projectRef.current === asked) setJobs([]);
    }
  }, [projectId]);

  useEffect(() => {
    let disposed = false;
    let stop: (() => void) | null = null;
    setJobs([]);
    void (async () => {
      stop = await onBulkJobsChanged((event) => {
        if (projectId && event.projectId !== projectId) return;
        void refresh();
      });
      if (disposed) {
        stop();
        stop = null;
        return;
      }
      await refresh();
    })();
    return () => {
      disposed = true;
      stop?.();
    };
  }, [projectId, refresh]);

  const act = async (job: BulkJob, action: BulkJobAction) => {
    if (action === "resume" && job.state.state === "paused" && job.state.reason.kind === "refused") {
      if (!(await confirmDialog({ message: copy.resumeRefused(job.state.reason.host) }))) return;
    }
    if (action === "cancel" && !(await confirmDialog({ message: copy.cancelConfirm(job.spec.title), tone: "danger" }))) return;
    setBusyId(job.id);
    try {
      await bulkJobControl(job.id, action);
    } catch (error) {
      onError(String(error));
    } finally {
      setBusyId(null);
      await refresh();
    }
  };

  const shown = jobs.filter((job) => showCanceled || job.state.state !== "canceled");
  if (shown.length === 0) return null;
  return (
    <section className="bulk-jobs" aria-label={copy.heading}>
      <div className="tasks-column-heading">
        <span className="tasks-column-marker" aria-hidden="true" />
        <h2>{copy.heading}</h2>
        <span className="tasks-count">{shown.length}</span>
      </div>
      <div className="bulk-jobs-list">
        {shown.map((job) => (
          <JobCard key={job.id} job={job} copy={copy} busy={busyId === job.id} onAct={(target, action) => void act(target, action)} />
        ))}
      </div>
    </section>
  );
}
