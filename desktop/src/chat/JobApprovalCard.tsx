import { useRef, useState } from "react";
import { bulkJobApprovalRespond } from "../api/tauri";
import { SvgIcon } from "../SvgIcon";
import { useStore, type Language } from "../store";
import type { ChatBlock, JobApprovalCard as Card } from "../types";
import type { ChatToolBlock } from "./toolSummaries";
import "./ScheduleApprovalCard.css";

const COPY = {
  cn: {
    title: "新建批量作业",
    approve: "开始作业",
    reject: "不开始",
    done: { started: "已开始", declined: "你没有同意，作业没有开始" },
    waiting: "等待你确认",
    preparing: "准备中",
    autoStarting: "自动开始中",
    autoStarted: "已自动开始",
    autoNote: "当前对话是「自动批准」模式，所以作业没有等你确认就开始了。可以在「待办」页暂停或取消。",
    stale: "这个请求已不再等待你的确认。",
    sending: "提交中…",
    failed: "没有开始",
    submitFailed: "没有提交成功，请重试。",
    items: "条目",
    itemCount: (count: number, source: string) => `${count} 条，来自 ${source}`,
    sample: "例如",
    instruction: "每条要做的事",
    tools: "可用工具",
    readOnly: "只读：不能改文件、不能运行命令、不能开子任务",
    noTools: "不用工具，只凭条目本身作答",
    sourcePolicy: "来源规则",
    output: "每条交回",
    required: "必填",
    noSchema: "自由格式",
    sink: "结果写到",
    ledger: "只记在作业里（在「待办」页查看）",
    file: (path: string) => `项目文件 ${path}（每条一行）`,
    pluginTool: (name: string) => `插件工具 ${name}`,
    limits: "速度与上限",
    concurrency: (count: number) => `同时 ${count} 条`,
    perItem: (steps: number, seconds: number) => `每条最多 ${steps} 步、${Math.round(seconds / 60)} 分钟`,
    jobMinutes: (minutes: number) => `整个作业最多 ${minutes} 分钟`,
    jobTokens: (tokens: number) => `最多 ${tokens.toLocaleString()} token`,
    stop: "自动暂停",
    refusals: (count: number) => `同一网站连续拒绝 ${count} 次`,
    noProgress: (count: number) => `连续 ${count} 条没有新结果`,
    model: "模型",
    defaultModel: "设置里的执行模型",
    note: "作业在后台运行：每条是一次独立的短对话，结果先由 SomniQ 按上面的格式检查再写入，跑过的条目不会重跑。网站拒绝访问时作业会暂停，只有你能在「待办」页让它继续。可随时在那里暂停、继续或取消。",
  },
  en: {
    title: "New bulk job",
    approve: "Start job",
    reject: "Don't start",
    done: { started: "Started", declined: "You declined; the job did not start" },
    waiting: "Waiting for your confirmation",
    preparing: "Preparing",
    autoStarting: "Starting automatically",
    autoStarted: "Started automatically",
    autoNote: "This chat is in Auto-approve, so the job started without asking you. You can pause or cancel it on the To-dos page.",
    stale: "This request is no longer waiting for your confirmation.",
    sending: "Sending…",
    failed: "Not started",
    submitFailed: "Could not send. Try again.",
    items: "Items",
    itemCount: (count: number, source: string) => `${count} from ${source}`,
    sample: "For example",
    instruction: "For each item",
    tools: "Tools",
    readOnly: "Read-only: no file edits, commands or sub-agents",
    noTools: "No tools; answers from the item alone",
    sourcePolicy: "Source rules",
    output: "Each item returns",
    required: "required",
    noSchema: "Free-form",
    sink: "Results go to",
    ledger: "The job only (see the To-dos page)",
    file: (path: string) => `Project file ${path} (one line per item)`,
    pluginTool: (name: string) => `Plugin tool ${name}`,
    limits: "Pace and limits",
    concurrency: (count: number) => `${count} at a time`,
    perItem: (steps: number, seconds: number) => `each item at most ${steps} steps, ${Math.round(seconds / 60)} min`,
    jobMinutes: (minutes: number) => `whole job at most ${minutes} min`,
    jobTokens: (tokens: number) => `at most ${tokens.toLocaleString()} tokens`,
    stop: "Pauses itself when",
    refusals: (count: number) => `a website refuses ${count} times in a row`,
    noProgress: (count: number) => `${count} items in a row bring nothing new`,
    model: "Model",
    defaultModel: "The executor model in Settings",
    note: "The job runs in the background: each item is a short conversation of its own, SomniQ checks the result against the format above before saving it, and finished items never run again. If a website refuses access the job pauses, and only you can continue it from the To-dos page, where you can also pause, resume or cancel it.",
  },
  es: {
    title: "Nuevo trabajo por lotes",
    approve: "Iniciar trabajo",
    reject: "No iniciar",
    done: { started: "Iniciado", declined: "No lo aceptaste; el trabajo no se inició" },
    waiting: "Esperando tu confirmación",
    preparing: "Preparando",
    autoStarting: "Iniciando automáticamente",
    autoStarted: "Iniciado automáticamente",
    autoNote: "Este chat está en aprobación automática, así que el trabajo empezó sin preguntarte. Puedes pausarlo o cancelarlo en la página de pendientes.",
    stale: "Esta solicitud ya no espera tu confirmación.",
    sending: "Enviando…",
    failed: "No se inició",
    submitFailed: "No se pudo enviar. Inténtalo de nuevo.",
    items: "Elementos",
    itemCount: (count: number, source: string) => `${count} de ${source}`,
    sample: "Por ejemplo",
    instruction: "Para cada elemento",
    tools: "Herramientas",
    readOnly: "Solo lectura: sin editar archivos, ejecutar comandos ni subagentes",
    noTools: "Sin herramientas; responde solo con el elemento",
    sourcePolicy: "Reglas de fuentes",
    output: "Cada elemento devuelve",
    required: "obligatorio",
    noSchema: "Formato libre",
    sink: "Los resultados van a",
    ledger: "Solo el trabajo (ver la página de pendientes)",
    file: (path: string) => `Archivo del proyecto ${path} (una línea por elemento)`,
    pluginTool: (name: string) => `Herramienta del plugin ${name}`,
    limits: "Ritmo y límites",
    concurrency: (count: number) => `${count} a la vez`,
    perItem: (steps: number, seconds: number) => `cada elemento como máximo ${steps} pasos, ${Math.round(seconds / 60)} min`,
    jobMinutes: (minutes: number) => `todo el trabajo como máximo ${minutes} min`,
    jobTokens: (tokens: number) => `como máximo ${tokens.toLocaleString()} tokens`,
    stop: "Se pausa solo cuando",
    refusals: (count: number) => `un sitio web lo rechaza ${count} veces seguidas`,
    noProgress: (count: number) => `${count} elementos seguidos no aportan nada nuevo`,
    model: "Modelo",
    defaultModel: "El modelo ejecutor de Ajustes",
    note: "El trabajo corre en segundo plano: cada elemento es una conversación corta propia, SomniQ comprueba el resultado con el formato de arriba antes de guardarlo y los elementos terminados no se repiten. Si un sitio web niega el acceso, el trabajo se pausa y solo tú puedes continuarlo desde la página de pendientes, donde también puedes pausarlo, reanudarlo o cancelarlo.",
  },
} as const satisfies Record<Language, unknown>;

type DoneStatus = keyof (typeof COPY)["en"]["done"];

function resultStatus(output: string | undefined): DoneStatus | null {
  if (!output) return null;
  try {
    const value = JSON.parse(output) as { status?: unknown };
    return typeof value.status === "string" && value.status in COPY.en.done ? (value.status as DoneStatus) : null;
  } catch {
    return null;
  }
}

/** The fields a result must carry, as "name (type, required)". */
export function schemaFields(schema: unknown, requiredLabel: string): string[] {
  if (!schema || typeof schema !== "object") return [];
  const value = schema as { properties?: Record<string, { type?: unknown; enum?: unknown[] }>; required?: unknown };
  const required = new Set(Array.isArray(value.required) ? value.required.filter((key): key is string => typeof key === "string") : []);
  return Object.entries(value.properties ?? {}).map(([name, field]) => {
    const type = Array.isArray(field?.enum)
      ? field.enum.map(String).join(" | ")
      : Array.isArray(field?.type)
        ? field.type.join(" | ")
        : typeof field?.type === "string"
          ? field.type
          : "";
    const notes = [type, required.has(name) ? requiredLabel : ""].filter(Boolean).join(", ");
    return notes ? `${name} (${notes})` : name;
  });
}

/**
 * A `JobStart` call waiting on the user: every item it will run, what each
 * worker may use and must return, where results go and when it stops by
 * itself — and the only buttons that start it. The click goes to
 * `bulk_job_approval_respond`, which accepts the main window only and only for
 * the digest shown here. In Auto-approve the host starts the job at once and
 * the card, marked `autoApproved`, is only a record: it has no buttons.
 */
export default function JobApprovalCall({
  block,
  active,
}: {
  block: ChatToolBlock & { jobApproval: Card };
  active: boolean;
}) {
  const language = useStore((state) => state.language);
  const copy = COPY[language];
  const card = block.jobApproval;
  const [submitting, setSubmitting] = useState(false);
  const [submitError, setSubmitError] = useState("");
  const submittingRef = useRef(false);

  const resolved = block.output !== undefined;
  const auto = card.autoApproved === true;
  const waitingForBackend = !resolved && block.ready !== true;
  const interactive = !auto && !resolved && active && !waitingForBackend && Boolean(block.id);
  const locked = !interactive || submitting;
  const status = resolved && !block.isError ? resultStatus(block.output) : null;

  const respond = async (approve: boolean) => {
    if (locked || submittingRef.current || !block.id) return;
    submittingRef.current = true;
    setSubmitting(true);
    setSubmitError("");
    try {
      await bulkJobApprovalRespond(block.id, card.digest, approve);
    } catch (error) {
      submittingRef.current = false;
      setSubmitting(false);
      setSubmitError(error ? String(error) : copy.submitFailed);
    }
  };

  const pending = !resolved && (interactive || waitingForBackend || auto);
  const statusClass = status === "started" ? "tool-done" : status === "declined" || pending ? "tool-running" : "tool-error";
  const statusIcon = status === "started"
    ? <SvgIcon name="check" size={11} />
    : pending || status === "declined"
      ? <SvgIcon name="pending" size={11} />
      : <SvgIcon name="warning" size={11} />;
  const statusLabel = status === "started" && auto
    ? copy.autoStarted
    : status
      ? copy.done[status]
      : resolved
        ? copy.failed
        : auto
          ? copy.autoStarting
          : interactive
            ? copy.waiting
            : waitingForBackend
              ? copy.preparing
              : copy.failed;

  const fields = schemaFields(card.outputSchema, copy.required);
  const sinks = [
    card.sink.file ? copy.file(card.sink.file) : null,
    card.sink.pluginTool ? copy.pluginTool(`${card.sink.pluginTool.plugin}.${card.sink.pluginTool.tool}`) : null,
  ].filter((line): line is string => Boolean(line));
  const limits = [
    copy.concurrency(card.limits.concurrency),
    copy.perItem(card.limits.itemMaxIterations, card.limits.itemMaxSeconds),
    card.limits.maxJobMinutes ? copy.jobMinutes(card.limits.maxJobMinutes) : null,
    card.limits.maxJobTokens ? copy.jobTokens(card.limits.maxJobTokens) : null,
  ].filter((line): line is string => Boolean(line));

  return (
    <div className={`chat-tool chat-plugin-approval-card chat-schedule-approval-card chat-job-approval-card ${statusClass}`}>
      <div className="chat-tool-header">
        <span className="tool-status-icon">{statusIcon}</span>
        <span className="tool-status-label">{statusLabel}</span>
        <span className="tool-name">{copy.title}</span>
      </div>
      <div className="chat-plugin-approval-body">
        <p className="chat-plugin-approval-name"><strong>{card.title}</strong></p>
        <dl className="chat-plugin-approval-capabilities">
          <dt>{copy.items}</dt>
          <dd>
            <span>{copy.itemCount(card.itemCount, card.itemsSource)}</span>
            {card.sampleItems.length > 0 && (
              <span className="chat-schedule-approval-was">
                {copy.sample}: {card.sampleItems.join(" · ")}{card.itemCount > card.sampleItems.length ? " …" : ""}
              </span>
            )}
          </dd>
          <dt>{copy.instruction}</dt>
          <dd><div className="chat-schedule-approval-prompt">{card.instruction}</div></dd>
          <dt>{copy.tools}</dt>
          <dd>
            <span>{card.tools.length > 0 ? card.tools.join(", ") : copy.noTools}</span>
            <span className="chat-schedule-approval-was">{copy.readOnly}</span>
          </dd>
          {card.sourcePolicy && (
            <>
              <dt>{copy.sourcePolicy}</dt>
              <dd><div className="chat-schedule-approval-prompt">{card.sourcePolicy}</div></dd>
            </>
          )}
          <dt>{copy.output}</dt>
          <dd>
            {fields.length > 0 ? (
              <ul className="chat-schedule-approval-runs">{fields.map((field) => <li key={field}>{field}</li>)}</ul>
            ) : (
              <span className="chat-plugin-approval-muted">{copy.noSchema}</span>
            )}
          </dd>
          <dt>{copy.sink}</dt>
          <dd>
            {sinks.length > 0
              ? sinks.map((line) => <span key={line}>{line}</span>)
              : <span className="chat-plugin-approval-muted">{copy.ledger}</span>}
          </dd>
          <dt>{copy.limits}</dt>
          <dd><span>{limits.join("; ")}</span></dd>
          <dt>{copy.stop}</dt>
          <dd><span>{[copy.refusals(card.stop.refusalsPerHost), copy.noProgress(card.stop.noProgressItems)].join("; ")}</span></dd>
          <dt>{copy.model}</dt>
          <dd><span>{card.model || copy.defaultModel}</span></dd>
        </dl>
        <p className="chat-plugin-approval-muted">{copy.note}</p>
        {auto && <p className="chat-plugin-approval-muted">{copy.autoNote}</p>}
        {resolved ? (
          block.isError && block.output ? <p className="chat-question-stale">{block.output}</p> : null
        ) : auto ? null : interactive ? (
          <div className="chat-permission-actions chat-plugin-approval-actions">
            <button type="button" className="is-primary" disabled={locked} onClick={() => void respond(true)}>
              {submitting ? copy.sending : copy.approve}
            </button>
            <button type="button" disabled={locked} onClick={() => void respond(false)}>
              {copy.reject}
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

export const hasJobApproval = (block: ChatBlock): block is ChatToolBlock & { jobApproval: Card } =>
  block.kind === "tool" && block.name === "JobStart" && block.jobApproval !== undefined;
