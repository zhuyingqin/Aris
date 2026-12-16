import { useRef, useState } from "react";
import { clusterApprovalRespond, type ClusterApprovalCard as Card } from "../api/cluster";
import { SvgIcon } from "../SvgIcon";
import { useStore, type Language } from "../store";
import type { ChatBlock } from "../types";
import type { ChatToolBlock } from "./toolSummaries";
import "./ScheduleApprovalCard.css";

const COPY = {
  cn: {
    title: "多机批次",
    approve: "开始批次",
    reject: "不开始",
    done: { started: "已开始", declined: "你没有同意，批次没有开始" },
    waiting: "等待你确认",
    preparing: "准备中",
    autoStarting: "自动开始中",
    autoStarted: "已自动开始",
    autoNote: "当前对话是「自动批准」模式，所以批次没有等你确认就开始了。可以在「多机算力」页取消。",
    stale: "这个请求已不再等待你的确认。",
    sending: "提交中…",
    failed: "没有开始",
    submitFailed: "没有提交成功，请重试。",
    mode: "方式",
    sweep: (count: number) => `参数扫描，共 ${count} 个分片`,
    replicate: (count: number) => `跨机复现：同一任务在 ${count} 台不同电脑上各跑一次，再比对产物与指标`,
    shards: "分片",
    command: "每个分片运行",
    workingDirectory: (dir: string) => `工作目录 ${dir || "项目根目录"}`,
    machines: "会用到的电脑",
    thisComputer: "本机",
    offline: "离线",
    slots: (count: number) => `${count} 个槽位`,
    upload: "上传的项目快照",
    uploadLine: (size: string, sha: string) => `${size}（SHA-256 ${sha}）；不含 .git、.venv、.env*、密钥文件`,
    timeout: (seconds: number) => `每个分片最多 ${Math.round(seconds / 60)} 分钟`,
    needs: "每个分片需要",
    cpus: (n: number) => `${n} 核 CPU`,
    gpus: (n: number) => `${n} 块 GPU`,
    retries: (n: number) => `失败或超时最多重跑 ${n} 次`,
    noRetries: "失败不重跑",
    artifacts: "带回的文件",
    noArtifacts: "不带回文件，只收日志与指标",
    note: "项目代码会在上面这些电脑上执行。只有你自己配对、且对方开启了“接受远程代码任务”的电脑会参与。机器掉线时分片会改派到其他电脑；代码本身失败不会重试。",
  },
  en: {
    title: "Multi-machine batch",
    approve: "Start batch",
    reject: "Don't start",
    done: { started: "Started", declined: "You declined; the batch did not start" },
    waiting: "Waiting for your confirmation",
    preparing: "Preparing",
    autoStarting: "Starting automatically",
    autoStarted: "Started automatically",
    autoNote: "This chat is in Auto-approve, so the batch started without asking you. You can cancel it on the Multi-machine page.",
    stale: "This request is no longer waiting for your confirmation.",
    sending: "Sending…",
    failed: "Not started",
    submitFailed: "Could not send. Try again.",
    mode: "Mode",
    sweep: (count: number) => `Parameter sweep, ${count} shards`,
    replicate: (count: number) => `Reproduction check: the same job once on each of ${count} different computers, then artifacts and metrics are compared`,
    shards: "Shards",
    command: "Each shard runs",
    workingDirectory: (dir: string) => `in ${dir || "the project root"}`,
    machines: "Computers",
    thisComputer: "This computer",
    offline: "offline",
    slots: (count: number) => `${count} slots`,
    upload: "Project snapshot sent",
    uploadLine: (size: string, sha: string) => `${size} (SHA-256 ${sha}); without .git, .venv, .env* or key files`,
    timeout: (seconds: number) => `each shard at most ${Math.round(seconds / 60)} min`,
    needs: "Each shard needs",
    cpus: (n: number) => `${n} CPU${n === 1 ? "" : "s"}`,
    gpus: (n: number) => `${n} GPU${n === 1 ? "" : "s"}`,
    retries: (n: number) => `rerun up to ${n} time${n === 1 ? "" : "s"} if it fails or times out`,
    noRetries: "failures are not rerun",
    artifacts: "Files brought back",
    noArtifacts: "None; logs and metrics only",
    note: "The project's code runs on the computers above. Only computers you paired yourself, with 'Accept remote code jobs' on, take part. If a computer drops out its shards move elsewhere; a failure of the code itself is not retried.",
  },
  es: {
    title: "Lote multimáquina",
    approve: "Iniciar lote",
    reject: "No iniciar",
    done: { started: "Iniciado", declined: "No lo aceptaste; el lote no se inició" },
    waiting: "Esperando tu confirmación",
    preparing: "Preparando",
    autoStarting: "Iniciando automáticamente",
    autoStarted: "Iniciado automáticamente",
    autoNote: "Esta conversación está en aprobación automática, así que el lote empezó sin preguntarte. Puedes cancelarlo en la página Multimáquina.",
    stale: "Esta solicitud ya no espera tu confirmación.",
    sending: "Enviando…",
    failed: "No iniciado",
    submitFailed: "No se pudo enviar. Inténtalo de nuevo.",
    mode: "Modo",
    sweep: (count: number) => `Barrido de parámetros, ${count} fragmentos`,
    replicate: (count: number) => `Comprobación de reproducción: el mismo trabajo una vez en ${count} equipos distintos y luego se comparan archivos y métricas`,
    shards: "Fragmentos",
    command: "Cada fragmento ejecuta",
    workingDirectory: (dir: string) => `en ${dir || "la raíz del proyecto"}`,
    machines: "Equipos",
    thisComputer: "Este equipo",
    offline: "sin conexión",
    slots: (count: number) => `${count} huecos`,
    upload: "Instantánea del proyecto enviada",
    uploadLine: (size: string, sha: string) => `${size} (SHA-256 ${sha}); sin .git, .venv, .env* ni archivos de claves`,
    timeout: (seconds: number) => `cada fragmento como máximo ${Math.round(seconds / 60)} min`,
    needs: "Cada fragmento necesita",
    cpus: (n: number) => `${n} CPU`,
    gpus: (n: number) => `${n} GPU`,
    retries: (n: number) => `se repite hasta ${n} ${n === 1 ? "vez" : "veces"} si falla o agota el tiempo`,
    noRetries: "los fallos no se repiten",
    artifacts: "Archivos devueltos",
    noArtifacts: "Ninguno; solo registros y métricas",
    note: "El código del proyecto se ejecuta en los equipos de arriba. Solo participan equipos que emparejaste tú, con 'Aceptar trabajos de código remotos' activado. Si un equipo se desconecta sus fragmentos se mueven; un fallo del propio código no se reintenta.",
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

function formatMemory(bytes: number): string {
  const gb = bytes / 1024 ** 3;
  return gb >= 1 ? `${gb.toFixed(1)} GB` : formatBytes(bytes);
}

function formatBytes(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/**
 * A `cluster_run` call waiting on the user: the shards, the computers the
 * project's code will run on, what is uploaded and brought back — and the
 * only buttons that start it. The click goes to `cluster_approval_respond`,
 * which accepts the main window only and only for the digest shown here.
 */
export default function ClusterApprovalCall({
  block,
  active,
}: {
  block: ChatToolBlock & { clusterApproval: Card };
  active: boolean;
}) {
  const language = useStore((state) => state.language);
  const copy = COPY[language];
  const card = block.clusterApproval;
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
      await clusterApprovalRespond(block.id, card.digest, approve);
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

  return (
    <div className={`chat-tool chat-plugin-approval-card chat-schedule-approval-card chat-cluster-approval-card ${statusClass}`}>
      <div className="chat-tool-header">
        <span className="tool-status-icon">{statusIcon}</span>
        <span className="tool-status-label">{statusLabel}</span>
        <span className="tool-name">{copy.title}</span>
      </div>
      <div className="chat-plugin-approval-body">
        <p className="chat-plugin-approval-name"><strong>{card.title}</strong></p>
        <dl className="chat-plugin-approval-capabilities">
          <dt>{copy.mode}</dt>
          <dd>
            <span>{card.mode === "replicate" ? copy.replicate(card.replicas ?? card.shardCount) : copy.sweep(card.shardCount)}</span>
            {card.mode === "sweep" && card.sampleShards.length > 0 && (
              <span className="chat-schedule-approval-was">
                {card.sampleShards.join(" · ")}{card.shardCount > card.sampleShards.length ? " …" : ""}
              </span>
            )}
          </dd>
          <dt>{copy.command}</dt>
          <dd>
            <div className="chat-schedule-approval-prompt">{card.command}</div>
            <span className="chat-schedule-approval-was">{copy.workingDirectory(card.workingDirectory)}; {copy.timeout(card.timeoutSecs)}</span>
          </dd>
          {card.requirements && (
            <>
              <dt>{copy.needs}</dt>
              <dd>
                <span>
                  {[
                    card.requirements.cpus ? copy.cpus(card.requirements.cpus) : null,
                    card.requirements.memoryBytes ? formatMemory(card.requirements.memoryBytes) : null,
                    card.requirements.gpus > 0 ? copy.gpus(card.requirements.gpus) : null,
                  ].filter(Boolean).join(" · ") || "—"}
                </span>
                <span className="chat-schedule-approval-was">
                  {card.requirements.retries > 0 ? copy.retries(card.requirements.retries) : copy.noRetries}
                </span>
              </dd>
            </>
          )}
          <dt>{copy.machines}</dt>
          <dd>
            <ul className="chat-schedule-approval-runs">
              {card.nodes.map((node) => (
                <li key={node.name}>
                  {node.local ? copy.thisComputer : node.name} — {node.online ? copy.slots(node.slots) : copy.offline}
                </li>
              ))}
            </ul>
          </dd>
          <dt>{copy.upload}</dt>
          <dd><span>{copy.uploadLine(formatBytes(card.sourceBytes), card.sourceSha256.slice(0, 12))}</span></dd>
          <dt>{copy.artifacts}</dt>
          <dd>
            {card.artifactGlobs.length > 0
              ? <span>{card.artifactGlobs.join(", ")}</span>
              : <span className="chat-plugin-approval-muted">{copy.noArtifacts}</span>}
          </dd>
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

export const hasClusterApproval = (block: ChatBlock): block is ChatToolBlock & { clusterApproval: Card } =>
  block.kind === "tool" && block.name === "cluster_run" && block.clusterApproval !== undefined;
