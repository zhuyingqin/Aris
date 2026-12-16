import { useRef, useState } from "react";
import { chatScheduleApprovalRespond } from "../api/tauri";
import { formatInZone } from "../scheduled/scheduleFormat";
import { SvgIcon } from "../SvgIcon";
import { useStore, type Language } from "../store";
import type { ChatBlock, ScheduleApprovalCard as Card, ScheduleApprovalTask } from "../types";
import type { ChatToolBlock } from "./toolSummaries";
import "./ScheduleApprovalCard.css";

type Action = Card["action"];

const COPY = {
  cn: {
    title: { create: "新建定时任务", update: "修改定时任务", resume: "恢复定时任务", delete: "删除定时任务" },
    approve: { create: "创建", update: "保存修改", resume: "恢复", delete: "删除" },
    reject: { create: "不创建", update: "不修改", resume: "保持暂停", delete: "保留" },
    done: { created: "已创建", updated: "已保存修改", resumed: "已恢复", deleted: "已删除", declined: "你没有同意，什么都没改" },
    waiting: "等待你确认",
    preparing: "准备中",
    stale: "这个请求已不再等待你的确认。",
    sending: "提交中…",
    failed: "没有保存",
    submitFailed: "没有提交成功，请重试。",
    rule: "规则",
    nextRuns: "接下来运行",
    noRuns: "没有排定的运行",
    mailRule: "收到邮件时运行",
    where: "在哪里运行",
    targets: {
      this_session: "这个对话（每次运行接着这段对话）",
      other_session: "另一个对话",
      new_once: "一个新对话（第一次运行时创建，之后都在里面）",
      new: "每次运行开一个新对话",
    } as Record<string, string>,
    missed: "错过的运行",
    missedPolicies: { run_latest: "SomniQ 重新打开后补跑最近一次", skip: "跳过" } as Record<string, string>,
    prompt: "每次运行执行",
    project: "项目",
    status: "状态",
    statuses: { paused: "已暂停：保存后仍是暂停，恢复后才会运行", ended: "已结束：没有剩下的运行" } as Record<string, string>,
    wasNextRun: "原来下次运行",
    was: "原来",
    recordedRuns: (count: number) => `这个任务的 ${count} 条运行记录会一起删除；已经在待办任务板上的运行不受影响。`,
    note: "SomniQ 开着时才会运行。每次运行是待办任务板上的一个后台任务，在项目的隔离副本里进行（开启独立审查时会经过审查），改动要你在任务板上确认后才合入项目。之后可以在「定时任务」页暂停、修改或删除。",
  },
  en: {
    title: { create: "New scheduled task", update: "Change scheduled task", resume: "Resume scheduled task", delete: "Delete scheduled task" },
    approve: { create: "Create", update: "Save changes", resume: "Resume", delete: "Delete" },
    reject: { create: "Don't create", update: "Keep as is", resume: "Keep paused", delete: "Keep" },
    done: { created: "Created", updated: "Changes saved", resumed: "Resumed", deleted: "Deleted", declined: "You declined; nothing changed" },
    waiting: "Waiting for your confirmation",
    preparing: "Preparing",
    stale: "This request is no longer waiting for your confirmation.",
    sending: "Sending…",
    failed: "Not saved",
    submitFailed: "Could not send. Try again.",
    rule: "Rule",
    nextRuns: "Next runs",
    noRuns: "No runs scheduled",
    mailRule: "Runs when mail arrives",
    where: "Runs in",
    targets: {
      this_session: "This conversation (each run continues it)",
      other_session: "Another conversation",
      new_once: "One new conversation (opened at the first run, reused after)",
      new: "A new conversation for every run",
    } as Record<string, string>,
    missed: "Missed runs",
    missedPolicies: { run_latest: "Run the latest one when SomniQ reopens", skip: "Skip them" } as Record<string, string>,
    prompt: "Each run does",
    project: "Project",
    status: "Status",
    statuses: { paused: "Paused: it stays paused after saving and runs only once resumed", ended: "Ended: no runs left" } as Record<string, string>,
    wasNextRun: "Next run was",
    was: "Was",
    recordedRuns: (count: number) => `Its ${count} run records go with it; runs already on the task board stay.`,
    note: "Runs only while SomniQ is open. Each run is a background task on the task board, in an isolated copy of the project (reviewed independently when review is on); its changes reach the project only after you accept them on the board. Pause, edit or delete it later on the Scheduled tasks page.",
  },
  es: {
    title: { create: "Nueva tarea programada", update: "Cambiar tarea programada", resume: "Reanudar tarea programada", delete: "Eliminar tarea programada" },
    approve: { create: "Crear", update: "Guardar cambios", resume: "Reanudar", delete: "Eliminar" },
    reject: { create: "No crear", update: "Dejar como está", resume: "Mantener en pausa", delete: "Conservar" },
    done: { created: "Creada", updated: "Cambios guardados", resumed: "Reanudada", deleted: "Eliminada", declined: "No la aceptaste; no cambió nada" },
    waiting: "Esperando tu confirmación",
    preparing: "Preparando",
    stale: "Esta solicitud ya no espera tu confirmación.",
    sending: "Enviando…",
    failed: "No se guardó",
    submitFailed: "No se pudo enviar. Inténtalo de nuevo.",
    rule: "Regla",
    nextRuns: "Próximas ejecuciones",
    noRuns: "No hay ejecuciones programadas",
    mailRule: "Se ejecuta al llegar un correo",
    where: "Se ejecuta en",
    targets: {
      this_session: "Esta conversación (cada ejecución la continúa)",
      other_session: "Otra conversación",
      new_once: "Una conversación nueva (abierta en la primera ejecución y reutilizada)",
      new: "Una conversación nueva en cada ejecución",
    } as Record<string, string>,
    missed: "Ejecuciones perdidas",
    missedPolicies: { run_latest: "Ejecutar la más reciente al reabrir SomniQ", skip: "Omitirlas" } as Record<string, string>,
    prompt: "Cada ejecución hace",
    project: "Proyecto",
    status: "Estado",
    statuses: { paused: "En pausa: sigue en pausa al guardar y solo se ejecuta al reanudarla", ended: "Terminada: no quedan ejecuciones" } as Record<string, string>,
    wasNextRun: "La próxima ejecución era",
    was: "Antes",
    recordedRuns: (count: number) => `Se eliminan sus ${count} registros de ejecución; las ejecuciones ya en el tablero se quedan.`,
    note: "Solo se ejecuta con SomniQ abierto. Cada ejecución es una tarea en segundo plano del tablero, en una copia aislada del proyecto (con revisión independiente si está activada); sus cambios llegan al proyecto solo cuando los aceptas en el tablero. Puedes pausarla, editarla o eliminarla en la página de tareas programadas.",
  },
} as const satisfies Record<Language, unknown>;

type DoneStatus = keyof (typeof COPY)["en"]["done"];

/** The `status` a finished call reports, from its JSON result. */
function resultStatus(output: string | undefined): DoneStatus | null {
  if (!output) return null;
  try {
    const value = JSON.parse(output) as { status?: unknown };
    return typeof value.status === "string" && value.status in COPY.en.done ? (value.status as DoneStatus) : null;
  } catch {
    return null;
  }
}

function TaskFields({
  task,
  before,
  language,
}: {
  task: ScheduleApprovalTask;
  before?: ScheduleApprovalTask;
  language: Language;
}) {
  const copy = COPY[language];
  const projects = useStore((state) => state.projects);
  const changed = (key: keyof ScheduleApprovalTask) => before !== undefined && before[key] !== task[key];
  const projectName = (id: string | null | undefined) =>
    id ? projects.find((project) => project.id === id)?.name ?? id : null;
  const ruleText = (value: ScheduleApprovalTask) =>
    value.scheduleLabel.includes(value.timeZone) ? value.scheduleLabel : `${value.scheduleLabel} · ${value.timeZone}`;
  const firstRun = (value: ScheduleApprovalTask) =>
    value.nextOccurrences[0] ? formatInZone(value.nextOccurrences[0], value.timeZone, language, { withYear: true }) : null;
  const beforeFirstRun = before ? firstRun(before) : null;
  const was = (text: string) => <span className="chat-schedule-approval-was">{copy.was}: {text}</span>;
  const runs = task.nextOccurrences
    .map((at) => formatInZone(at, task.timeZone, language, { withYear: true }))
    .filter((text): text is string => Boolean(text));
  const mail = task.trigger === "mail";
  return (
    <dl className="chat-plugin-approval-capabilities">
      {task.status !== "active" && (
        <>
          <dt>{copy.status}</dt>
          <dd><span>{copy.statuses[task.status] ?? task.status}</span></dd>
        </>
      )}
      <dt>{copy.rule}</dt>
      <dd>
        <span>{mail ? copy.mailRule : ruleText(task)}</span>
        {!mail && (changed("scheduleLabel") || changed("timeZone")) && was(ruleText(before!))}
      </dd>
      {!mail && (
        <>
          <dt>{copy.nextRuns}</dt>
          <dd>
            {runs.length > 0 ? (
              <ul className="chat-schedule-approval-runs">
                {runs.map((run) => <li key={run}>{run}</li>)}
              </ul>
            ) : (
              <span className="chat-plugin-approval-muted">{copy.noRuns}</span>
            )}
            {beforeFirstRun && beforeFirstRun !== firstRun(task) && (
              <span className="chat-schedule-approval-was">{copy.wasNextRun}: {beforeFirstRun}</span>
            )}
          </dd>
        </>
      )}
      <dt>{copy.where}</dt>
      <dd>
        <span>{copy.targets[task.target] ?? task.target}</span>
        {changed("target") && was(copy.targets[before!.target] ?? before!.target)}
      </dd>
      {task.projectId && (
        <>
          <dt>{copy.project}</dt>
          <dd>
            <span>{projectName(task.projectId)}</span>
            {changed("projectId") && before!.projectId && was(projectName(before!.projectId) ?? "")}
          </dd>
        </>
      )}
      {!mail && (
        <>
          <dt>{copy.missed}</dt>
          <dd>
            <span>{copy.missedPolicies[task.missedPolicy] ?? task.missedPolicy}</span>
            {changed("missedPolicy") && was(copy.missedPolicies[before!.missedPolicy] ?? before!.missedPolicy)}
          </dd>
        </>
      )}
      <dt>{copy.prompt}</dt>
      <dd>
        <div className="chat-schedule-approval-prompt">{task.prompt}</div>
        {changed("prompt") && <div className="chat-schedule-approval-prompt is-before">{copy.was}: {before!.prompt}</div>}
      </dd>
    </dl>
  );
}

/**
 * A `ScheduleCreate` / `ScheduleEdit` call waiting on the user: the task
 * exactly as it will be saved — rule, next runs in its own zone, where runs
 * go, the instruction — and the only buttons that save it. The click goes to
 * `chat_schedule_approval_respond`, which accepts the main window only and only
 * for the digest shown here.
 */
export default function ScheduleApprovalCall({
  block,
  active,
}: {
  block: ChatToolBlock & { scheduleApproval: Card };
  active: boolean;
}) {
  const language = useStore((state) => state.language);
  const copy = COPY[language];
  const card = block.scheduleApproval;
  const action: Action = card.action;
  const [submitting, setSubmitting] = useState(false);
  const [submitError, setSubmitError] = useState("");
  const submittingRef = useRef(false);

  const resolved = block.output !== undefined;
  const waitingForBackend = !resolved && block.ready !== true;
  const interactive = !resolved && active && !waitingForBackend && Boolean(block.id);
  const locked = !interactive || submitting;
  const status = resolved && !block.isError ? resultStatus(block.output) : null;

  const respond = async (approve: boolean) => {
    if (locked || submittingRef.current || !block.id) return;
    submittingRef.current = true;
    setSubmitting(true);
    setSubmitError("");
    try {
      await chatScheduleApprovalRespond(block.id, card.digest, approve);
    } catch (error) {
      // A confirmed change that could not be saved also ends the call, which
      // then shows the reason; a refused answer leaves the card open.
      submittingRef.current = false;
      setSubmitting(false);
      setSubmitError(error ? String(error) : copy.submitFailed);
    }
  };

  const pending = !resolved && (interactive || waitingForBackend);
  const statusClass = status ? "tool-done" : pending ? "tool-running" : "tool-error";
  const statusIcon = status
    ? <SvgIcon name="check" size={11} />
    : pending
      ? <SvgIcon name="pending" size={11} />
      : <SvgIcon name="warning" size={11} />;
  const statusLabel = status
    ? copy.done[status]
    : resolved
      ? copy.failed
      : interactive
        ? copy.waiting
        : waitingForBackend
          ? copy.preparing
          : copy.failed;

  return (
    <div className={`chat-tool chat-plugin-approval-card chat-schedule-approval-card ${statusClass}`} data-action={action}>
      <div className="chat-tool-header">
        <span className="tool-status-icon">{statusIcon}</span>
        <span className="tool-status-label">{statusLabel}</span>
        <span className="tool-name">{copy.title[action]}</span>
      </div>
      <div className="chat-plugin-approval-body">
        <p className="chat-plugin-approval-name">
          <strong>{card.task.title}</strong>
          {card.before && card.before.title !== card.task.title && (
            <span className="chat-plugin-approval-muted"> · {copy.was}: {card.before.title}</span>
          )}
        </p>
        <TaskFields task={card.task} before={card.before} language={language} />
        {action === "delete" && (
          <p className="chat-plugin-approval-muted">{copy.recordedRuns(card.recordedRuns ?? 0)}</p>
        )}
        {action !== "delete" && <p className="chat-plugin-approval-muted">{copy.note}</p>}
        {resolved ? (
          block.isError && block.output ? <p className="chat-question-stale">{block.output}</p> : null
        ) : interactive ? (
          <div className="chat-permission-actions chat-plugin-approval-actions">
            <button type="button" className={action === "delete" ? "is-danger" : "is-primary"} disabled={locked} onClick={() => void respond(true)}>
              {submitting ? copy.sending : copy.approve[action]}
            </button>
            <button type="button" disabled={locked} onClick={() => void respond(false)}>
              {copy.reject[action]}
            </button>
          </div>
        ) : (
          <p className="chat-question-stale">{waitingForBackend ? copy.preparing : copy.stale}</p>
        )}
        {submitError && <p className="chat-question-stale">{submitError}</p>}
      </div>
    </div>
  );
}

export const hasScheduleApproval = (block: ChatBlock): block is ChatToolBlock & { scheduleApproval: Card } =>
  block.kind === "tool"
  && (block.name === "ScheduleCreate" || block.name === "ScheduleEdit")
  && block.scheduleApproval !== undefined;
