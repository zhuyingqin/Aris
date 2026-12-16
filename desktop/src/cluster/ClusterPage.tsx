// The Multi-machine page (official plugin `cluster`): the pool of computers a
// batch can use (this one and those paired under Remote control) with their
// slots, then this project's batches as a list and the selected batch in
// detail — shards with their machine and state, a shard's attempts and log
// tail, the reproduction verdict and the results table. Batches are started
// by the agent (`cluster_run`, approved on a card) and can be cancelled here.
// Design: docs/development-logic/distributed-compute.md.
import { useCallback, useEffect, useMemo, useState } from "react";

import {
  CLUSTER_CHANGED_EVENT, clusterBatchCancel, clusterSnapshot, computeResources,
  type ClusterAttempt, type ClusterBatch, type ClusterNode, type ClusterShard, type ClusterShardState,
  type ClusterSnapshot, type ClusterSummary, type ClusterWorkload, type ComputeGpuStatus, type NodeResources,
} from "../api/cluster";
import { computePeerConnect, computeReadLog, onComputePeerEvent } from "../api/tauri";
import { hasNativeBackend, listen } from "../api/transport";
import { tr } from "../language";
import { SETTINGS_TAB_REQUEST_EVENT, SETTINGS_TAB_REQUEST_KEY } from "../settingsTabRequest";
import { useStore, type Language } from "../store";
import { SvgIcon } from "../SvgIcon";
import "./ClusterPage.css";

type Labels = [string, string, string];

const STATE_LABELS: Record<ClusterShardState, Labels> = {
  queued: ["排队", "Queued", "En cola"],
  running: ["运行中", "Running", "En curso"],
  succeeded: ["成功", "Succeeded", "Correcto"],
  failed: ["失败", "Failed", "Fallido"],
  timed_out: ["超时", "Timed out", "Tiempo agotado"],
  cancelled: ["已取消", "Cancelled", "Cancelado"],
  lost: ["丢失", "Lost", "Perdido"],
};

/** Order of the progress bar and the count chips: done first, waiting last. */
const STATE_ORDER: ClusterShardState[] = ["succeeded", "failed", "timed_out", "lost", "cancelled", "running", "queued"];

const VERDICT_LABELS: Record<string, Labels> = {
  consistent: ["各机结果一致", "Consistent across machines", "Coherente entre máquinas"],
  diverged: ["各机结果不一致", "Diverged across machines", "Diverge entre máquinas"],
  insufficient: ["可比较的副本不足两个", "Fewer than two replicas to compare", "Menos de dos réplicas comparables"],
};

const LOG_TAIL_LINES = 60;
const LOG_READ_BYTES = 1024 * 1024;

const pick = (language: Language, labels: Labels) => tr(language, ...labels);

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function formatDuration(ms?: number | null): string {
  if (ms == null || ms < 0) return "—";
  if (ms < 1000) return `${ms} ms`;
  const seconds = Math.round(ms / 1000);
  if (seconds < 60) return `${seconds} s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}:${String(seconds % 60).padStart(2, "0")}`;
  return `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

function formatWhen(language: Language, unixMs: number, now: number): string {
  const minutes = Math.round((now - unixMs) / 60_000);
  if (minutes < 1) return tr(language, "刚刚", "just now", "ahora");
  if (minutes < 60) return tr(language, `${minutes} 分钟前`, `${minutes} min ago`, `hace ${minutes} min`);
  const hours = Math.round(minutes / 60);
  if (hours < 24) return tr(language, `${hours} 小时前`, `${hours} h ago`, `hace ${hours} h`);
  return new Date(unixMs).toLocaleDateString();
}

function metricText(value: unknown): string {
  if (typeof value === "number") return Number.isInteger(value) ? String(value) : value.toPrecision(4);
  return String(value);
}

/** The command a shard runs, as a user would type it. */
export function workloadText(workload?: ClusterWorkload): string {
  if (!workload) return "";
  const args = "args" in workload && workload.args?.length ? ` ${workload.args.join(" ")}` : "";
  if (workload.kind === "command") return `${workload.executable}${args}`;
  if (workload.kind === "python") return `${workload.interpreter || "python"} ${workload.entrypoint}${args}`;
  return workload.notebook_path;
}

function lastAttempt(shard: ClusterShard): ClusterAttempt | undefined {
  return shard.attempts[shard.attempts.length - 1];
}

function shardCounts(batch: ClusterBatch): Partial<Record<ClusterShardState, number>> {
  const counts: Partial<Record<ClusterShardState, number>> = {};
  for (const shard of batch.shards) counts[shard.state] = (counts[shard.state] ?? 0) + 1;
  return counts;
}

const isActive = (batch: ClusterBatch) => batch.status === "running";

function openSettingsPage(setTab: (tab: "settings") => void, page: string) {
  try { sessionStorage.setItem(SETTINGS_TAB_REQUEST_KEY, page); } catch { /* Session storage may be disabled. */ }
  window.dispatchEvent(new CustomEvent(SETTINGS_TAB_REQUEST_EVENT, { detail: page }));
  setTab("settings");
}

/** A segmented bar of shard states: one flex segment per state, in STATE_ORDER. */
function ProgressBar({ batch, size = "small" }: { batch: ClusterBatch; size?: "small" | "large" }) {
  const counts = shardCounts(batch);
  return (
    <div className={`cluster-progress is-${size}`} aria-hidden>
      {STATE_ORDER.filter((state) => counts[state]).map((state) => (
        <span key={state} className={`cluster-progress-part is-${state}`} style={{ flexGrow: counts[state] }} />
      ))}
    </div>
  );
}

function SlotMeter({ node }: { node: ClusterNode }) {
  const slots = Math.max(1, Math.min(node.parallelLimit, 16));
  const busy = Math.min(node.running, slots);
  return (
    <div className={`cluster-slots${node.coolingDown ? " is-full" : ""}`} aria-hidden>
      {Array.from({ length: slots }, (_, index) => (
        <span key={index} className={index < busy || node.coolingDown ? "is-busy" : ""} />
      ))}
    </div>
  );
}

/** How often the page asks for load while it is open and visible. */
const RESOURCE_POLL_MS = 5000;
/** Below this share of free space the disk line turns amber. */
const LOW_DISK_SHARE = 0.1;

function formatGigabytes(bytes: number): string {
  const gb = bytes / 1024 ** 3;
  return gb >= 100 ? `${Math.round(gb)} GB` : `${gb.toFixed(1)} GB`;
}

const percent = (value: number) => `${Math.round(value)}%`;

function Meter({ label, value, detail, title, warn }: {
  label: string;
  value: number | null;
  detail: string;
  title?: string;
  warn?: boolean;
}) {
  const share = value == null ? 0 : Math.max(0, Math.min(100, value));
  const level = warn || share >= 90 ? "is-high" : share >= 70 ? "is-mid" : "";
  return (
    <div className="cluster-meter" title={title}>
      <span className="cluster-meter-label">{label}</span>
      <span className={`cluster-meter-bar ${level}`} role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={value == null ? undefined : Math.round(share)}>
        <span style={{ width: `${share}%` }} />
      </span>
      <span className="cluster-meter-detail">{detail}</span>
    </div>
  );
}

function gpuLine(gpu: ComputeGpuStatus, language: Language): string {
  return [
    gpu.utilizationPercent != null ? percent(gpu.utilizationPercent) : null,
    gpu.memoryTotalBytes
      ? tr(
        language,
        `显存 ${gpu.memoryUsedBytes != null ? formatGigabytes(gpu.memoryUsedBytes).replace(" GB", "") + "/" : ""}${formatGigabytes(gpu.memoryTotalBytes)}`,
        `VRAM ${gpu.memoryUsedBytes != null ? formatGigabytes(gpu.memoryUsedBytes).replace(" GB", "") + "/" : ""}${formatGigabytes(gpu.memoryTotalBytes)}`,
        `VRAM ${gpu.memoryUsedBytes != null ? formatGigabytes(gpu.memoryUsedBytes).replace(" GB", "") + "/" : ""}${formatGigabytes(gpu.memoryTotalBytes)}`,
      )
      : null,
    gpu.temperatureCelsius != null ? `${Math.round(gpu.temperatureCelsius)}°C` : null,
  ].filter(Boolean).join(" · ");
}

/** CPU, memory, disk and GPU of one computer, from `compute_resources`. */
export function ResourceMeters({ resources, language }: { resources?: NodeResources; language: Language }) {
  if (!resources) return null;
  if (!resources.supported) {
    return <p className="cluster-resource-note">{tr(language, "对方版本较旧，看不到负载；升级后显示。", "This computer's version can't report its load yet; update it to see CPU, memory and GPU.", "La versión de este equipo aún no informa de su carga; actualízalo para verla.")}</p>;
  }
  const status = resources.status;
  if (!status) {
    return <p className="cluster-resource-note">{tr(language, "读取负载…", "Reading load…", "Leyendo carga…")}</p>;
  }
  const memoryShare = status.memoryTotalBytes > 0 ? (status.memoryUsedBytes / status.memoryTotalBytes) * 100 : null;
  const diskLow = status.diskTotalBytes && status.diskAvailableBytes != null
    ? status.diskAvailableBytes / status.diskTotalBytes < LOW_DISK_SHARE
    : false;
  const cores = status.physicalCores
    ? tr(language, `${status.physicalCores} 核 ${status.logicalCpus} 线程`, `${status.physicalCores} cores, ${status.logicalCpus} threads`, `${status.physicalCores} núcleos, ${status.logicalCpus} hilos`)
    : tr(language, `${status.logicalCpus} 线程`, `${status.logicalCpus} threads`, `${status.logicalCpus} hilos`);
  return (
    <div className="cluster-resources">
      <Meter
        label="CPU"
        value={status.cpuUsagePercent ?? null}
        detail={status.cpuUsagePercent != null ? percent(status.cpuUsagePercent) : "—"}
        title={[status.cpuModel, cores].filter(Boolean).join(" · ")}
      />
      <Meter
        label={tr(language, "内存", "RAM", "RAM")}
        value={memoryShare}
        detail={`${formatGigabytes(status.memoryUsedBytes).replace(" GB", "")}/${formatGigabytes(status.memoryTotalBytes)}`}
      />
      {status.gpus.map((gpu, index) => (
        <Meter
          key={`${gpu.name}-${index}`}
          label="GPU"
          value={gpu.utilizationPercent ?? null}
          detail={gpuLine(gpu, language) || tr(language, "无负载数据", "no load data", "sin datos")}
          title={gpu.name}
        />
      ))}
      {status.gpus.length > 0 && (
        <div className="cluster-resource-gpu-names" title={status.gpus.map((gpu) => gpu.name).join("\n")}>
          {status.gpus.map((gpu) => gpu.name).join(" · ")}
        </div>
      )}
      {status.diskAvailableBytes != null && (
        <div className={`cluster-resource-disk${diskLow ? " is-warning" : ""}`}>
          {tr(
            language,
            `磁盘剩余 ${formatGigabytes(status.diskAvailableBytes)}${status.diskTotalBytes ? ` / ${formatGigabytes(status.diskTotalBytes)}` : ""}`,
            `Disk ${formatGigabytes(status.diskAvailableBytes)} free${status.diskTotalBytes ? ` of ${formatGigabytes(status.diskTotalBytes)}` : ""}`,
            `Disco ${formatGigabytes(status.diskAvailableBytes)} libres${status.diskTotalBytes ? ` de ${formatGigabytes(status.diskTotalBytes)}` : ""}`,
          )}
        </div>
      )}
    </div>
  );
}

function NodeCard({ node, shards, resources, language, connecting, onConnect }: {
  node: ClusterNode;
  shards: string[];
  resources?: NodeResources;
  language: Language;
  connecting: boolean;
  onConnect: (node: ClusterNode) => void;
}) {
  const meta = [
    node.platform,
    node.logicalCpus ? tr(language, `${node.logicalCpus} 线程`, `${node.logicalCpus} threads`, `${node.logicalCpus} hilos`) : null,
    // Transport names come from peer_connected: p2p_webrtc, p2p_tcp, tcp_relay.
    node.local || !node.transport ? null : node.transport.includes("relay")
      ? tr(language, "中继", "relay", "relé")
      : tr(language, "直连", "direct", "directo"),
  ].filter(Boolean).join(" · ");
  const status = node.online ? (node.coolingDown ? "full" : node.running > 0 ? "busy" : "idle") : "offline";
  return (
    <article className={`cluster-node is-${status}`} aria-label={node.local ? tr(language, "本机", "This computer", "Este equipo") : node.name}>
      <header className="cluster-node-head">
        <span className="cluster-dot" aria-hidden />
        <strong title={node.name}>{node.local ? tr(language, "本机", "This computer", "Este equipo") : node.name}</strong>
        {node.local && <span className="cluster-tag">{tr(language, "协调机", "coordinator", "coordinador")}</span>}
      </header>
      <div className="cluster-node-meta">{meta || tr(language, "还没连接过", "Not connected yet", "Aún sin conectar")}</div>
      {node.online ? (
        <>
          <SlotMeter node={node} />
          <div className={`cluster-node-foot${node.coolingDown ? " is-warning" : ""}`}>
            {node.coolingDown
              ? tr(language, "已满 · 稍后再派", "Full · retrying soon", "Lleno · se reintentará")
              : tr(language, `${node.running}/${node.parallelLimit} 槽位`, `${node.running}/${node.parallelLimit} slots`, `${node.running}/${node.parallelLimit} huecos`)}
            {shards.length > 0 && <span className="cluster-node-shards" title={shards.join(", ")}> · {shards.slice(0, 3).join(", ")}{shards.length > 3 ? " …" : ""}</span>}
          </div>
          <ResourceMeters resources={resources} language={language} />
        </>
      ) : (
        <button type="button" className="cluster-button cluster-node-connect" disabled={connecting} onClick={() => onConnect(node)}>
          {connecting ? tr(language, "连接中…", "Connecting…", "Conectando…") : tr(language, "连接", "Connect", "Conectar")}
        </button>
      )}
    </article>
  );
}

function AddComputerCard({ language, onOpenRemote }: { language: Language; onOpenRemote: () => void }) {
  return (
    <article className="cluster-node cluster-node-add">
      <header className="cluster-node-head">
        <SvgIcon name="plus" size={14} />
        <strong>{tr(language, "加入更多电脑", "Add computers", "Añadir equipos")}</strong>
      </header>
      <ol className="cluster-steps">
        <li>{tr(language, "在“设置 → 远程控制”配对另一台电脑", "Pair a computer under Settings → Remote control", "Empareja un equipo en Ajustes → Control remoto")}</li>
        <li>{tr(language, "在那台电脑打开“接受远程代码任务”和“加入多机算力池”", "On it, turn on 'Accept remote code jobs' and 'Join the multi-machine pool'", "En él, activa 'Aceptar trabajos remotos' y 'Unirse al grupo multimáquina'")}</li>
      </ol>
      <button type="button" className="cluster-button" onClick={onOpenRemote}>
        {tr(language, "打开远程控制", "Open Remote control", "Abrir Control remoto")}
      </button>
    </article>
  );
}

function BatchListItem({ batch, summary, selected, language, now, onSelect }: {
  batch: ClusterBatch;
  summary?: ClusterSummary;
  selected: boolean;
  language: Language;
  now: number;
  onSelect: () => void;
}) {
  const counts = shardCounts(batch);
  const done = batch.shards.length - (counts.running ?? 0) - (counts.queued ?? 0);
  // A reproduction batch is about agreement, not exit codes: say the verdict.
  const verdict = !isActive(batch) ? summary?.replication?.verdict : undefined;
  const status = verdict
    ? pick(language, VERDICT_LABELS[verdict])
    : isActive(batch)
    ? tr(language, `${done}/${batch.shards.length} 完成`, `${done}/${batch.shards.length} done`, `${done}/${batch.shards.length} hechos`)
    : batch.status === "cancelled"
      ? tr(language, "已取消", "Cancelled", "Cancelado")
      : counts.succeeded === batch.shards.length
        ? tr(language, "全部成功", "All succeeded", "Todo correcto")
        : tr(language, `${counts.succeeded ?? 0}/${batch.shards.length} 成功`, `${counts.succeeded ?? 0}/${batch.shards.length} succeeded`, `${counts.succeeded ?? 0}/${batch.shards.length} correctos`);
  return (
    <li>
      <button type="button" className={`cluster-batch-item${selected ? " is-selected" : ""}`} aria-pressed={selected} onClick={onSelect}>
        <span className="cluster-batch-item-title">
          {isActive(batch) && <span className="cluster-live" aria-hidden />}
          <strong>{batch.spec.displayName}</strong>
        </span>
        <ProgressBar batch={batch} />
        <span className={`cluster-batch-item-meta${verdict ? ` is-${verdict}` : ""}`}>
          {batch.spec.mode === "replicate" ? tr(language, "跨机复现", "Reproduce", "Réplica") : tr(language, "参数扫描", "Sweep", "Barrido")}
          {" · "}{status}{" · "}{formatWhen(language, batch.createdAtUnixMs, now)}
        </span>
      </button>
    </li>
  );
}

function ShardTile({ shard, selected, language, now, onSelect }: {
  shard: ClusterShard;
  selected: boolean;
  language: Language;
  now: number;
  onSelect: () => void;
}) {
  const attempt = lastAttempt(shard);
  const result = attempt?.result;
  const detail = shard.state === "queued"
    ? pick(language, STATE_LABELS.queued)
    : shard.state === "running" && attempt
      ? formatDuration(now - attempt.startedAtUnixMs)
      : shard.state === "succeeded"
        ? formatDuration(result?.durationMs)
        : result?.exitCode != null
          ? tr(language, `退出 ${result.exitCode}`, `exit ${result.exitCode}`, `salida ${result.exitCode}`)
          : pick(language, STATE_LABELS[shard.state]);
  return (
    <button
      type="button"
      className={`cluster-shard is-${shard.state}${selected ? " is-selected" : ""}`}
      aria-pressed={selected}
      title={[shard.spec.label, pick(language, STATE_LABELS[shard.state]), shard.note].filter(Boolean).join("\n")}
      onClick={onSelect}
    >
      <span className="cluster-shard-label">{shard.spec.label}</span>
      <span className="cluster-shard-meta">
        {attempt ? attempt.nodeName : "—"} · {detail}
        {shard.reassignments > 0 && <span className="cluster-shard-moved" title={tr(language, `改派 ${shard.reassignments} 次`, `moved ${shard.reassignments}×`, `movido ${shard.reassignments}×`)}> ↻{shard.reassignments}</span>}
      </span>
    </button>
  );
}

type LogStream = "stderr" | "stdout";

function ShardDetail({ shard, language, now, live }: { shard: ClusterShard; language: Language; now: number; live: boolean }) {
  const attempt = lastAttempt(shard);
  const failed = shard.state === "failed" || shard.state === "timed_out" || shard.state === "lost";
  const [stream, setStream] = useState<LogStream>(failed ? "stderr" : "stdout");
  const [log, setLog] = useState<{ text: string; truncated: boolean } | null>(null);
  const [logError, setLogError] = useState<string | null>(null);
  const jobId = attempt?.jobId;

  const load = useCallback(async () => {
    if (!jobId) return;
    try {
      const { text } = await computeReadLog(jobId, stream, 0, LOG_READ_BYTES);
      const lines = text.replace(/\s+$/, "").split(/\r?\n/);
      setLog({ text: lines.slice(-LOG_TAIL_LINES).join("\n"), truncated: lines.length > LOG_TAIL_LINES });
      setLogError(null);
    } catch (cause) {
      setLog(null);
      setLogError(String(cause));
    }
  }, [jobId, stream]);

  useEffect(() => {
    setLog(null);
    void load();
  }, [load]);

  // A running shard's log grows; follow it while the shard runs.
  useEffect(() => {
    if (!live || shard.state !== "running") return;
    const timer = window.setInterval(() => { void load(); }, 3000);
    return () => window.clearInterval(timer);
  }, [live, load, shard.state]);

  const metrics = Object.entries(attempt?.result?.metrics ?? {});
  return (
    <section className="cluster-shard-detail" aria-label={shard.spec.label}>
      <header className="cluster-shard-detail-head">
        <strong>{shard.spec.label}</strong>
        <span className={`cluster-state is-${shard.state}`}>{pick(language, STATE_LABELS[shard.state])}</span>
        <div className="cluster-segmented" role="group" aria-label={tr(language, "日志", "Log", "Registro")}>
          {(["stderr", "stdout"] as LogStream[]).map((name) => (
            <button key={name} type="button" aria-pressed={stream === name} className={stream === name ? "is-on" : ""} onClick={() => setStream(name)}>
              {name}
            </button>
          ))}
          <button type="button" aria-label={tr(language, "刷新日志", "Refresh log", "Actualizar registro")} onClick={() => void load()}>
            <SvgIcon name="refresh" size={12} />
          </button>
        </div>
      </header>
      {shard.attempts.length > 0 && (
        <ol className="cluster-attempts">
          {shard.attempts.map((item) => (
            <li key={item.jobId}>
              <span>{tr(language, `第 ${item.runSeq} 次`, `Attempt ${item.runSeq}`, `Intento ${item.runSeq}`)}</span>
              <span>{item.nodeName}</span>
              <span className={`cluster-state is-${item.status}`}>{item.status === "running" || item.status === "preparing"
                ? formatDuration(now - item.startedAtUnixMs)
                : item.result?.exitCode != null
                  ? tr(language, `退出码 ${item.result.exitCode}`, `exit ${item.result.exitCode}`, `salida ${item.result.exitCode}`)
                  : item.status}</span>
              <span>{formatDuration(item.result?.durationMs ?? (item.finishedAtUnixMs ? item.finishedAtUnixMs - item.startedAtUnixMs : null))}</span>
            </li>
          ))}
        </ol>
      )}
      {shard.note && <p className="cluster-shard-note">{shard.note}</p>}
      {attempt?.result?.error && <p className="cluster-shard-note is-error">{attempt.result.error}</p>}
      {metrics.length > 0 && (
        <div className="cluster-metric-chips">
          {metrics.map(([name, value]) => <span key={name}><code>{name}</code> {metricText(value)}</span>)}
        </div>
      )}
      {!jobId ? (
        <p className="cluster-muted">{tr(language, "还没派出，没有日志。", "Not started yet; no log.", "Aún sin iniciar; sin registro.")}</p>
      ) : logError ? (
        <p className="cluster-muted">{logError}</p>
      ) : log === null ? (
        <p className="cluster-muted">{tr(language, "读取日志…", "Reading log…", "Leyendo registro…")}</p>
      ) : log.text ? (
        <>
          {log.truncated && <p className="cluster-muted">{tr(language, `只显示最后 ${LOG_TAIL_LINES} 行`, `Last ${LOG_TAIL_LINES} lines`, `Últimas ${LOG_TAIL_LINES} líneas`)}</p>}
          <pre className="cluster-log">{log.text}</pre>
        </>
      ) : (
        <p className="cluster-muted">{tr(language, `${stream} 为空。`, `${stream} is empty.`, `${stream} está vacío.`)}</p>
      )}
    </section>
  );
}

type SortKey = { column: string; descending: boolean };

function ResultsTable({ summary, language }: { summary: ClusterSummary; language: Language }) {
  const metricNames = useMemo(
    () => Array.from(new Set(summary.shards.flatMap((shard) => Object.keys(shard.metrics)))).slice(0, 8),
    [summary],
  );
  const [sort, setSort] = useState<SortKey | null>(null);
  const rows = useMemo(() => {
    if (!sort) return summary.shards;
    const value = (shard: ClusterSummary["shards"][number]): unknown =>
      sort.column === "#duration" ? shard.durationMs : shard.metrics[sort.column];
    return [...summary.shards].sort((a, b) => {
      const left = value(a);
      const right = value(b);
      // Missing values always sink, whichever way the column is sorted.
      if (left == null) return right == null ? 0 : 1;
      if (right == null) return -1;
      const order = typeof left === "number" && typeof right === "number"
        ? left - right
        : String(left).localeCompare(String(right));
      return sort.descending ? -order : order;
    });
  }, [sort, summary.shards]);

  const header = (column: string, text: string) => (
    <th aria-sort={sort?.column === column ? (sort.descending ? "descending" : "ascending") : "none"}>
      <button type="button" onClick={() => setSort((current) => ({ column, descending: current?.column === column ? !current.descending : false }))}>
        {text}{sort?.column === column ? (sort.descending ? " ↓" : " ↑") : ""}
      </button>
    </th>
  );

  return (
    <div className="cluster-table-wrap">
      <table className="cluster-table">
        <thead>
          <tr>
            <th>{tr(language, "分片", "Shard", "Fragmento")}</th>
            <th>{tr(language, "机器", "Machine", "Máquina")}</th>
            <th>{tr(language, "状态", "State", "Estado")}</th>
            <th>{tr(language, "退出码", "Exit", "Salida")}</th>
            {header("#duration", tr(language, "耗时", "Time", "Tiempo"))}
            {metricNames.map((name) => <th key={name} className="is-number" aria-sort={sort?.column === name ? (sort.descending ? "descending" : "ascending") : "none"}>
              <button type="button" onClick={() => setSort((current) => ({ column: name, descending: current?.column === name ? !current.descending : false }))}>
                <code>{name}</code>{sort?.column === name ? (sort.descending ? " ↓" : " ↑") : ""}
              </button>
            </th>)}
          </tr>
        </thead>
        <tbody>
          {rows.map((shard) => (
            <tr key={shard.index} title={[shard.error, shard.environmentFingerprint].filter(Boolean).join("\n")}>
              <td>{shard.label}</td>
              <td>{shard.nodeName ?? "—"}</td>
              <td className={`cluster-state is-${shard.state}`}>{pick(language, STATE_LABELS[shard.state])}</td>
              <td>{shard.exitCode ?? "—"}</td>
              <td>{formatDuration(shard.durationMs)}</td>
              {metricNames.map((name) => <td key={name} className="is-number">{name in shard.metrics ? metricText(shard.metrics[name]) : "—"}</td>)}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function Verdict({ summary, language }: { summary: ClusterSummary; language: Language }) {
  const replication = summary.replication;
  if (!replication) return null;
  return (
    <div className={`cluster-verdict is-${replication.verdict}`} role="status">
      <div className="cluster-verdict-head">
        <SvgIcon name={replication.verdict === "consistent" ? "check" : "warning"} size={14} />
        <strong>{pick(language, VERDICT_LABELS[replication.verdict])}</strong>
        <span className="cluster-muted">
          {tr(language, `比较了 ${replication.comparedReplicas} 份`, `${replication.comparedReplicas} replicas compared`, `${replication.comparedReplicas} réplicas comparadas`)}
        </span>
      </div>
      {replication.environmentsDiffer && (
        <p>{tr(
          language,
          "注意：各机的 Python 环境不同（版本或已装包），结论要结合环境看。",
          "Note: the machines' Python environments differ (version or packages); read the verdict with that in mind.",
          "Nota: los entornos Python de las máquinas difieren; tenlo en cuenta al leer el resultado.",
        )}</p>
      )}
      {replication.differences.length > 0 && (
        <ul>{replication.differences.slice(0, 12).map((line) => <li key={line}>{line}</li>)}</ul>
      )}
      <p className="cluster-muted">{tr(
        language,
        "这是证据，不是验收：仍需审阅日志与产物后判断。",
        "This is evidence, not acceptance: a review of the logs and artifacts still decides.",
        "Esto es evidencia, no aceptación: la revisión de registros y archivos decide.",
      )}</p>
    </div>
  );
}

function BatchDetail({ batch, summary, language, now, onCancel, onOpenSession }: {
  batch: ClusterBatch;
  summary?: ClusterSummary;
  language: Language;
  now: number;
  onCancel: (batch: ClusterBatch) => void;
  onOpenSession?: (sessionId: string, title: string) => void;
}) {
  const counts = shardCounts(batch);
  const active = isActive(batch);
  // Open on the first failure (else a running shard) once; the parent keys this
  // component by batch id, so later refreshes never steal the user's pick.
  const [selected, setSelected] = useState<number | null>(() => {
    const failed = batch.shards.find((shard) => ["failed", "timed_out", "lost"].includes(shard.state));
    return (failed ?? batch.shards.find((shard) => shard.state === "running"))?.spec.index ?? null;
  });
  const shard = batch.shards.find((item) => item.spec.index === selected);
  const moved = batch.shards.reduce((total, item) => total + item.reassignments, 0);
  const command = workloadText(batch.spec.workload);
  const facts = [
    tr(language, `快照 ${formatBytes(batch.source.sizeBytes)}`, `Snapshot ${formatBytes(batch.source.sizeBytes)}`, `Instantánea ${formatBytes(batch.source.sizeBytes)}`),
    batch.spec.limits?.timeoutSecs
      ? tr(language, `每片最长 ${Math.round(batch.spec.limits.timeoutSecs / 60)} 分钟`, `each shard ≤ ${Math.round(batch.spec.limits.timeoutSecs / 60)} min`, `cada fragmento ≤ ${Math.round(batch.spec.limits.timeoutSecs / 60)} min`)
      : null,
    batch.spec.artifactGlobs.length
      ? tr(language, `带回 ${batch.spec.artifactGlobs.join(", ")}`, `brings back ${batch.spec.artifactGlobs.join(", ")}`, `devuelve ${batch.spec.artifactGlobs.join(", ")}`)
      : tr(language, "只收日志与指标", "logs and metrics only", "solo registros y métricas"),
    batch.spec.nodes?.length
      ? tr(language, `只用 ${batch.spec.nodes.join(", ")}`, `only ${batch.spec.nodes.join(", ")}`, `solo ${batch.spec.nodes.join(", ")}`)
      : null,
  ].filter(Boolean).join(" · ");

  return (
    <section className="cluster-detail" aria-label={batch.spec.displayName}>
      <header className="cluster-detail-head">
        <h2>{batch.spec.displayName}</h2>
        <span className="cluster-chip">{batch.spec.mode === "replicate"
          ? tr(language, `跨机复现 ×${batch.spec.replicas}`, `Reproduce ×${batch.spec.replicas}`, `Réplica ×${batch.spec.replicas}`)
          : tr(language, `参数扫描 ${batch.shards.length} 片`, `Sweep · ${batch.shards.length} shards`, `Barrido · ${batch.shards.length} fragmentos`)}</span>
        <span className="cluster-detail-actions">
          {batch.sessionId && onOpenSession && (
            <button type="button" className="cluster-button is-ghost" onClick={() => onOpenSession(batch.sessionId!, batch.spec.displayName)}>
              <SvgIcon name="messageCircle" size={12} /> {tr(language, "打开对话", "Open conversation", "Abrir conversación")}
            </button>
          )}
          {active && (
            <button type="button" className="cluster-button is-danger" onClick={() => onCancel(batch)}>
              {tr(language, "取消批次", "Cancel batch", "Cancelar lote")}
            </button>
          )}
        </span>
      </header>
      {command && <code className="cluster-command">{command}</code>}
      <p className="cluster-muted">{facts}</p>

      <ProgressBar batch={batch} size="large" />
      <div className="cluster-counts">
        {STATE_ORDER.filter((state) => counts[state]).map((state) => (
          <span key={state} className={`cluster-state is-${state}`}>{pick(language, STATE_LABELS[state])} {counts[state]}</span>
        ))}
        {moved > 0 && <span className="cluster-muted">{tr(language, `改派 ${moved} 次`, `${moved} moved`, `${moved} movidos`)}</span>}
        {active && <span className="cluster-muted">{tr(language, `已运行 ${formatDuration(now - batch.createdAtUnixMs)}`, `running for ${formatDuration(now - batch.createdAtUnixMs)}`, `en curso ${formatDuration(now - batch.createdAtUnixMs)}`)}</span>}
      </div>

      {summary && <Verdict summary={summary} language={language} />}

      <div className="cluster-shards" role="list">
        {batch.shards.map((item) => (
          <div role="listitem" key={item.spec.index}>
            <ShardTile
              shard={item}
              selected={item.spec.index === selected}
              language={language}
              now={now}
              onSelect={() => setSelected((current) => (current === item.spec.index ? null : item.spec.index))}
            />
          </div>
        ))}
      </div>

      {shard
        ? <ShardDetail key={`${batch.id}:${shard.spec.index}:${lastAttempt(shard)?.jobId ?? ""}`} shard={shard} language={language} now={now} live={active} />
        : <p className="cluster-muted">{tr(language, "点一个分片查看它的尝试记录和日志。", "Pick a shard to see its attempts and log.", "Elige un fragmento para ver sus intentos y registro.")}</p>}

      {summary && !active && (
        <div className="cluster-results">
          <h3>{tr(language, "结果", "Results", "Resultados")}</h3>
          <ResultsTable summary={summary} language={language} />
        </div>
      )}
    </section>
  );
}

export default function ClusterPage({ language, onOpenSession }: {
  language: Language;
  onOpenSession?: (sessionId: string, title: string) => void;
}) {
  const setTab = useStore((state) => state.setTab);
  const [snapshot, setSnapshot] = useState<ClusterSnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [connecting, setConnecting] = useState<Set<string>>(() => new Set());
  const [selectedBatch, setSelectedBatch] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const [resources, setResources] = useState<Map<string, NodeResources>>(() => new Map());

  const refresh = useCallback(async () => {
    if (!hasNativeBackend()) return;
    try {
      setSnapshot(await clusterSnapshot());
      setError(null);
    } catch (cause) {
      setError(String(cause));
    }
  }, []);

  useEffect(() => {
    void refresh();
    if (!hasNativeBackend()) return;
    const stops = [
      listen(CLUSTER_CHANGED_EVENT, () => { void refresh(); }),
      onComputePeerEvent(() => { void refresh(); }),
    ];
    const focus = () => { void refresh(); };
    window.addEventListener("focus", focus);
    return () => {
      window.removeEventListener("focus", focus);
      for (const stop of stops) void stop.then((unlisten) => unlisten());
    };
  }, [refresh]);

  const batches = useMemo(() => {
    const list = snapshot?.batches ?? [];
    // Running batches first, then newest first.
    return [...list].sort((a, b) => Number(isActive(b)) - Number(isActive(a)) || b.createdAtUnixMs - a.createdAtUnixMs);
  }, [snapshot]);
  const anyActive = batches.some(isActive);

  // Load is asked for only while this page is open and the window visible;
  // a slow round (peers answer within ~2.5 s) never overlaps the next one.
  useEffect(() => {
    if (!hasNativeBackend()) return;
    let stopped = false;
    let timer: number | undefined;
    const poll = async () => {
      if (document.visibilityState === "visible") {
        try {
          const views = await computeResources();
          if (!stopped) setResources(new Map(views.map((view) => [view.nodeId, view])));
        } catch {
          // Load is a nicety: keep the last reading rather than an error banner.
        }
      }
      if (!stopped) timer = window.setTimeout(() => { void poll(); }, RESOURCE_POLL_MS);
    };
    void poll();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, []);

  // Elapsed times tick only while something runs.
  useEffect(() => {
    setNow(Date.now());
    if (!anyActive) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [anyActive]);

  const connect = useCallback(async (nodes: ClusterNode[]) => {
    setConnecting((current) => new Set([...current, ...nodes.map((node) => node.nodeId)]));
    try {
      for (const node of nodes) {
        try {
          await computePeerConnect(node.nodeId);
        } catch (cause) {
          setError(tr(language, `连接 ${node.name} 失败：${String(cause)}`, `Could not connect ${node.name}: ${String(cause)}`, `No se pudo conectar ${node.name}: ${String(cause)}`));
        }
      }
      await refresh();
    } finally {
      setConnecting((current) => {
        const next = new Set(current);
        for (const node of nodes) next.delete(node.nodeId);
        return next;
      });
    }
  }, [language, refresh]);

  const cancel = useCallback(async (batch: ClusterBatch) => {
    try {
      await clusterBatchCancel(batch.id);
      await refresh();
    } catch (cause) {
      setError(String(cause));
    }
  }, [refresh]);

  if (!hasNativeBackend()) {
    return <div className="cluster-page"><p className="cluster-muted">{tr(language, "多机算力需要桌面应用。", "Multi-machine compute needs the desktop app.", "El cómputo multimáquina necesita la aplicación de escritorio.")}</p></div>;
  }

  const nodes = snapshot?.nodes ?? [];
  const peers = nodes.filter((node) => !node.local);
  const offline = peers.filter((node) => !node.online);
  const online = nodes.filter((node) => node.online);
  const totalSlots = online.reduce((total, node) => total + node.parallelLimit, 0);
  const freeSlots = online.reduce((total, node) => total + node.freeSlots, 0);
  const shardsByNode = new Map<string, string[]>();
  for (const batch of batches) {
    for (const shard of batch.shards) {
      const attempt = lastAttempt(shard);
      if (shard.state !== "running" || !attempt) continue;
      shardsByNode.set(attempt.nodeId, [...(shardsByNode.get(attempt.nodeId) ?? []), shard.spec.label]);
    }
  }
  const current = batches.find((batch) => batch.id === selectedBatch) ?? batches[0];
  const openRemote = () => openSettingsPage(setTab, "remote");

  return (
    <div className="cluster-page">
      <header className="cluster-header">
        <span className="cluster-heading-icon"><SvgIcon name="cpu" size={16} /></span>
        <div className="cluster-header-text">
          <h1>{tr(language, "多机算力", "Multi-machine", "Multimáquina")}</h1>
          <p>{tr(
            language,
            "把验证工作切成分片，分到本机和配对电脑上并行跑。批次由对话发起、经你批准；机器掉线时分片自动改派。",
            "Split verification work into shards across this computer and your paired computers. Conversations start batches after you approve them; shards move when a machine drops out.",
            "Divide el trabajo de verificación en fragmentos entre este equipo y los emparejados. Las conversaciones inician lotes tras tu aprobación; los fragmentos se mueven si una máquina se desconecta.",
          )}</p>
        </div>
        <div className="cluster-header-actions">
          {snapshot && (
            <span className="cluster-pool-summary">
              {tr(language, `${online.length} 台在线 · 空闲 ${freeSlots}/${totalSlots} 槽位`, `${online.length} online · ${freeSlots}/${totalSlots} slots free`, `${online.length} en línea · ${freeSlots}/${totalSlots} huecos libres`)}
            </span>
          )}
          {offline.length > 0 && (
            <button type="button" className="cluster-button" disabled={connecting.size > 0} onClick={() => void connect(offline)}>
              {connecting.size > 0 ? tr(language, "连接中…", "Connecting…", "Conectando…") : tr(language, "连接全部", "Connect all", "Conectar todos")}
            </button>
          )}
          <button type="button" className="cluster-button is-ghost" onClick={openRemote}>
            <SvgIcon name="settings" size={12} /> {tr(language, "远程控制", "Remote control", "Control remoto")}
          </button>
        </div>
      </header>

      {snapshot && !snapshot.enabled && (
        <div className="cluster-notice">
          <span>{tr(
            language,
            "此项目未开启“多机算力”插件，对话里没有 cluster_* 工具，已有批次仍会显示。",
            "The Multi-machine plugin is off for this project, so conversations have no cluster_* tools. Existing batches still show here.",
            "El complemento Multimáquina está desactivado en este proyecto; las conversaciones no tienen herramientas cluster_*.",
          )}</span>
          <button type="button" className="cluster-button" onClick={() => setTab("extensions")}>
            {tr(language, "去插件页开启", "Open Plugins", "Abrir Complementos")}
          </button>
        </div>
      )}
      {error && <p className="cluster-error" role="alert">{error}</p>}

      <section className="cluster-section" aria-label={tr(language, "算力池", "Pool", "Grupo")}>
        <div className="cluster-nodes">
          {nodes.map((node) => (
            <NodeCard
              key={node.nodeId}
              node={node}
              shards={shardsByNode.get(node.nodeId) ?? []}
              language={language}
              connecting={connecting.has(node.nodeId)}
              resources={resources.get(node.nodeId)}
              onConnect={(item) => void connect([item])}
            />
          ))}
          {snapshot && peers.length < 2 && <AddComputerCard language={language} onOpenRemote={openRemote} />}
        </div>
      </section>

      {snapshot && batches.length === 0 ? (
        <section className="cluster-empty">
          <SvgIcon name="lightning" size={18} />
          <div>
            <strong>{tr(language, "在对话里发起第一个批次", "Start your first batch from a conversation", "Inicia tu primer lote desde una conversación")}</strong>
            <p>{tr(
              language,
              "例如：“把 seed 0–7 分到我的几台电脑上跑 train.py”，或“在另一台机器上复现这个结果”。SomniQ 会先给你一张批准卡片。",
              "For example: “run train.py for seeds 0–7 across my computers” or “reproduce this result on another machine”. SomniQ shows you an approval card first.",
              "Por ejemplo: “ejecuta train.py con semillas 0–7 en mis equipos” o “reproduce este resultado en otra máquina”. SomniQ te muestra antes una tarjeta de aprobación.",
            )}</p>
          </div>
        </section>
      ) : current ? (
        <section className="cluster-batches">
          <nav className="cluster-batch-list" aria-label={tr(language, "批次", "Batches", "Lotes")}>
            <h2>{tr(language, "批次", "Batches", "Lotes")}</h2>
            <ul>
              {batches.map((batch) => (
                <BatchListItem
                  key={batch.id}
                  batch={batch}
                  summary={snapshot?.summaries[batch.id]}
                  selected={batch.id === current.id}
                  language={language}
                  now={now}
                  onSelect={() => setSelectedBatch(batch.id)}
                />
              ))}
            </ul>
          </nav>
          <BatchDetail
            key={current.id}
            batch={current}
            summary={snapshot?.summaries[current.id]}
            language={language}
            now={now}
            onCancel={(batch) => void cancel(batch)}
            onOpenSession={onOpenSession}
          />
        </section>
      ) : null}
    </div>
  );
}
