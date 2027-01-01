import { useEffect, useState } from "react";

import {
  configSet,
  isTauri,
  memoryExport,
  memoryStatus,
  memoryV2ConfirmR3,
  memoryV2HistoryPreview,
  memoryV2ImportHistory,
  memoryV2BuildProgress,
  memoryV2PendingR3,
  memoryV2RescreenRejected,
  memoryV2StartBuild,
  memoryV2Status,
  memoryV2Wake,
} from "../api/tauri";
import { formatUserFacingError } from "../errorMessage";
import type {
  MemoryStatusView,
  MemoryV2AtomView,
  MemoryV2BuildProgress,
  MemoryV2HistoryImportResult,
  MemoryV2HistoryPreview,
  MemoryV2StatusView,
} from "../types";
import { tr, useStore, type Language } from "../store";
import { confirmDialog } from "../ui/appDialog";
import { SETTINGS_COPY } from "./i18n";
import MemoryExplorer from "./MemoryExplorer";
import MemoryLessons from "./MemoryLessons";
import MemoryRecallPreview from "./MemoryRecallPreview";

// Browser-only preview data. It is never used inside the app: this page exists
// to tell the user what is actually stored, so showing a plausible-looking
// stand-in while the real query is in flight — or after it failed — is the one
// thing it must not do.
const PREVIEW_STATUS: MemoryStatusView = {
  projectId: "default",
  componentVersion: "research-v1",
  status: "healthy",
  dataPath: "~/.config/SomniQ/memory/builtin/research-memory.sqlite3",
  outboxPending: 0,
  deadLetter: 0,
  l0Count: 2429,
  l1Count: 18,
  l2Count: 6,
  l3Count: 1,
  captureExpected: 12,
  captureCovered: 12,
  captureMissing: 0,
  lastCapturedAt: new Date().toISOString(),
  lastCapturedSessionId: "chat-preview",
};

const PREVIEW_V2_STATUS: MemoryV2StatusView = {
  mode: "legacy_r0_only",
  legacyReadOnly: false,
  dataPath: "~/.config/SomniQ/memory/builtin/research-memory-v2.sqlite3",
  remoteConfigured: false,
  stats: {
    pending_outbox: 0,
    deferred_outbox: 0,
    rejected_candidates: 0,
    r1_active: 0,
    r2_active: 0,
    r3_pending_confirmation: 0,
    r3_confirmed: 0,
  },
  model: "",
  availableModels: ["MiniMax-M3", "deepseek-v4-flash", "gpt-5.6-luna"],
};

interface Props {
  language: Language;
}

export default function MemorySettings({ language }: Props) {
  const copy = SETTINGS_COPY[language].memory;
  const t = <T,>(cn: T, en: T, es: T) => tr(language, cn, en, es);
  const currentProject = useStore((state) => state.currentProject);
  const [status, setStatus] = useState<MemoryStatusView | null>(
    isTauri() ? null : PREVIEW_STATUS,
  );
  const [v2Status, setV2Status] = useState<MemoryV2StatusView | null>(
    isTauri() ? null : PREVIEW_V2_STATUS,
  );
  const [pendingR3, setPendingR3] = useState<MemoryV2AtomView[]>([]);
  const [historyPreview, setHistoryPreview] = useState<MemoryV2HistoryPreview | null>(null);
  const [rescreened, setRescreened] = useState<number | null>(null);
  const [buildModel, setBuildModel] = useState("");
  const [build, setBuild] = useState<MemoryV2BuildProgress | null>(null);
  const [historyImport, setHistoryImport] = useState<MemoryV2HistoryImportResult | null>(null);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");

  const activeProjectId = currentProject?.id ?? status?.projectId ?? "default";

  const refresh = async (interactive = false) => {
    if (!isTauri()) return;
    if (interactive) setBusy("refresh");
    const results = await Promise.allSettled([
      memoryStatus(),
      memoryV2Status(),
      memoryV2PendingR3(),
    ]);
    const [legacyResult, v2Result, pendingR3Result] = results;
    if (legacyResult.status === "fulfilled") setStatus(legacyResult.value);
    if (v2Result.status === "fulfilled") setV2Status(v2Result.value);
    if (pendingR3Result.status === "fulfilled") setPendingR3(pendingR3Result.value);

    const errors = results
      .filter((result): result is PromiseRejectedResult => result.status === "rejected")
      .map((result) => formatUserFacingError(result.reason, language));
    setError(errors.length ? Array.from(new Set(errors)).join(" · ") : "");
    if (interactive) {
      setBusy("");
    }
  };

  useEffect(() => {
    void refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Adopt whatever model the backend has pinned, but never clobber a choice the
  // user is in the middle of making.
  useEffect(() => {
    if (v2Status?.model && !buildModel) setBuildModel(v2Status.model);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [v2Status?.model]);

  // Screening a backlog is minutes of model calls with nothing on screen. Poll
  // the worker while it runs, and pull the counters in when it stops so the
  // library stops showing the numbers from before the build.
  useEffect(() => {
    if (!isTauri() || !build?.running) return;
    let cancelled = false;
    const timer = setInterval(() => {
      void memoryV2BuildProgress()
        .then((progress) => {
          if (cancelled) return;
          setBuild(progress);
          if (!progress.running) void refresh();
        })
        .catch(() => {});
    }, 2000);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [build?.running]);

  const exportMemory = async () => {
    setBusy("export");
    setError("");
    setNotice("");
    try {
      const path = isTauri()
        ? await memoryExport()
        : "~/.config/SomniQ/memory/exports/research-memory-preview.json";
      setNotice(copy.exportedTo(path));
    } catch (reason) {
      setError(formatUserFacingError(reason, language));
    } finally {
      setBusy("");
    }
  };

  const setV2Mode = async (mode: MemoryV2StatusView["mode"]) => {
    setBusy(`mode:${mode}`);
    setError("");
    setNotice("");
    try {
      if (isTauri()) {
        await configSet({ memoryV2Mode: mode });
        await memoryV2Wake();
        await refresh();
      } else {
        setV2Status((current) => current ? { ...current, mode } : current);
      }
    } catch (reason) {
      setError(formatUserFacingError(reason, language));
    } finally {
      setBusy("");
    }
  };

  const confirmR3 = async (atomId: string) => {
    setBusy(`confirm:${atomId}`);
    setError("");
    try {
      if (isTauri()) {
        await memoryV2ConfirmR3(atomId);
        await refresh();
      } else {
        setPendingR3((current) => current.filter((item) => item.id !== atomId));
      }
    } catch (reason) {
      setError(formatUserFacingError(reason, language));
    } finally {
      setBusy("");
    }
  };

  const previewHistory = async () => {
    setBusy("history-preview");
    setError("");
    setNotice("");
    try {
      const preview = isTauri()
        ? await memoryV2HistoryPreview()
        : { sourceSessions: 8, finalTurns: 24, alreadyCaptured: 0, readyToQueue: 24 };
      setHistoryPreview(preview);
      setHistoryImport(null);
    } catch (reason) {
      setError(formatUserFacingError(reason, language));
    } finally {
      setBusy("");
    }
  };

  const importHistory = async () => {
    if (!historyPreview || historyPreview.readyToQueue < 1) return;
    const confirmed = await confirmDialog(t(
      `仅将 ${historyPreview.readyToQueue} 条原始 Session 最终回合加入 v2 待筛队列？后续审核可能消耗模型额度；旧 R1–R3 派生记忆不会被读取或回放。`,
      `Queue ${historyPreview.readyToQueue} raw Session final turns for v2 screening? Review may use model quota; legacy R1–R3 derived memory will not be read or replayed.`,
      `¿Añadir ${historyPreview.readyToQueue} turnos finales de Session sin procesar a la cola de cribado de v2? La revisión puede consumir cuota del modelo; la memoria derivada antigua de R1–R3 no se leerá ni se reproducirá.`));
    if (!confirmed) return;
    setBusy("history-import");
    setError("");
    setNotice("");
    try {
      const result = isTauri()
        ? await memoryV2ImportHistory()
        : {
            sourceSessions: historyPreview.sourceSessions,
            finalTurns: historyPreview.finalTurns,
            queued: historyPreview.readyToQueue,
            alreadyCaptured: historyPreview.alreadyCaptured,
          };
      setHistoryImport(result);
      if (isTauri()) await refresh();
    } catch (reason) {
      setError(formatUserFacingError(reason, language));
    } finally {
      setBusy("");
    }
  };

  // Screening and review policy changes only reach new turns; captures already
  // refused stay refused. This replays the corrected policy over that history.
  const rescreenRejected = async () => {
    const confirmed = await confirmDialog(t(
      "重新筛查此前被拒绝的回合？当前规则仍会拒绝的回合直接跳过，不消耗额度；其余会重新走双重审查并消耗模型额度。已通过的记忆不受影响。",
      "Re-screen previously rejected turns? Turns the current rules still reject are skipped without using quota; the rest re-run both review passes and will use model quota. Already-promoted memory is untouched.",
      "¿Volver a cribar los turnos rechazados? Los que las reglas actuales sigan rechazando se omiten sin consumir cuota; el resto vuelve a pasar por las dos revisiones y consumirá cuota del modelo. La memoria ya aprobada no cambia."));
    if (!confirmed) return;
    setBusy("rescreen");
    setError("");
    setNotice("");
    try {
      const requeued = isTauri() ? await memoryV2RescreenRejected() : 49;
      setRescreened(requeued);
      if (isTauri()) await refresh();
    } catch (reason) {
      setError(formatUserFacingError(reason, language));
    } finally {
      setBusy("");
    }
  };

  const startBuild = async () => {
    setBusy("build");
    setError("");
    setNotice("");
    try {
      if (!isTauri()) {
        setBuild({
          running: true, processed: 0, failed: 0, model: buildModel || "reviewer",
          lastError: "", lastStatement: "", startedAt: new Date().toISOString(), finishedAt: "",
        });
        return;
      }
      const started = await memoryV2StartBuild(buildModel || undefined);
      setNotice(t(
        `已用 ${started.model} 开始构建：重新排队 ${started.requeued} 条，队列共 ${started.pending} 条。`,
        `Started building with ${started.model}: re-queued ${started.requeued}; ${started.pending} in the queue.`,
        `Construyendo con ${started.model}: ${started.requeued} reencolados, ${started.pending} en la cola.`));
      setBuild(await memoryV2BuildProgress());
      await refresh();
    } catch (reason) {
      setError(formatUserFacingError(reason, language));
    } finally {
      setBusy("");
    }
  };

  // An em dash, never a plausible number: an unanswered or failed status query
  // must be visibly empty rather than quietly wrong.
  const layerCount = (value: number | null | undefined) =>
    value === null || value === undefined ? "—" : value.toLocaleString();
  const modeDetails = {
    legacy_r0_only: t(
      ["仅 R0", "停止新捕获与注入；适用于回滚"],
      ["R0 only", "Stops new capture and injection; use to roll back"],
      ["Solo R0", "Detiene la captura y la inyección nuevas; úsalo para revertir"]),
    observe: t(
      ["观察", "运行筛选与审查，但不注入提示词"],
      ["Observe", "Screens and reviews without prompt injection"],
      ["Observar", "Criba y revisa sin inyectar en el prompt"]),
    canary: t(
      ["灰度验证", "受控启用 v2 召回并持续观察队列"],
      ["Canary", "Enables v2 recall for controlled validation"],
      ["Canary", "Activa la recuperación v2 para una validación controlada"]),
    active: t(
      ["正常启用", "在普通对话中使用已审核的 v2 记忆"],
      ["Active", "Uses reviewed v2 memory in normal recall"],
      ["Activo", "Usa la memoria v2 revisada en la recuperación normal"]),
  } as const;
  const modes = ["legacy_r0_only", "observe", "canary", "active"] as const;
  const v2DerivedCount = status
    ? [status.l1Count, status.l2Count, status.l3Count]
      .reduce((total: number, value) => total + (value ?? 0), 0)
    : null;
  const v2Stats = v2Status?.stats;
  const memorySummary = status
    ? t(
      `R0 ${layerCount(status.l0Count)} · v2 R1–R3 ${layerCount(v2DerivedCount)}`,
      `R0 ${layerCount(status.l0Count)} · V2 R1–R3 ${layerCount(v2DerivedCount)}`,
      `R0 ${layerCount(status.l0Count)} · V2 R1–R3 ${layerCount(v2DerivedCount)}`)
    : error
      ? t(`记忆库：${copy.unavailable}`, `Memory library: ${copy.unavailable}`, `Biblioteca de memoria: ${copy.unavailable}`)
      : t("正在读取记忆库…", "Loading memory library…", "Cargando la biblioteca de memoria…");
  const v2StatusLabel = v2Status
    ? modeDetails[v2Status.mode][0]
    : error
      ? copy.unavailable
      : copy.loadingStatus;
  const v2Title = t("记忆运行模式", "Memory mode", "Modo de memoria");
  const v2Subtitle = t(
    "只使用已审核的记忆，保留原始对话。",
    "Uses only reviewed memory and keeps source conversations.",
    "Usa solo memoria revisada y conserva las conversaciones originales.");

  return (
    <div className="sp-general-page memory-settings-page">
      <div className="sp-status-bar memory-status-bar" aria-label={t("智能记忆状态", "Smart memory status", "Estado de la memoria inteligente")}>
        <div className="sp-status-slot">
          <span className={`memory-health-dot memory-health-${v2Status ? "healthy" : "unknown"}`} />
          <span className="sp-status-model">{t("智能记忆 v2", "Smart memory v2", "Memoria inteligente v2")}</span>
          <span className="sp-status-url">{v2StatusLabel}</span>
          <span className="sp-status-note">{memorySummary}</span>
        </div>
        <div className="sp-status-sep" />
        <div className="sp-status-slot">
          <span className="sp-status-tag">R0</span><span className="sp-status-model">{layerCount(status?.l0Count)}</span>
          <span className="sp-status-tag">R1</span><span className="sp-status-model">{layerCount(status?.l1Count)}</span>
          <span className="sp-status-tag">R2</span><span className="sp-status-model">{layerCount(status?.l2Count)}</span>
          <span className="sp-status-tag">R3</span><span className="sp-status-model">{layerCount(status?.l3Count)}</span>
        </div>
        <div className="sp-status-sep" />
        <div className="sp-status-slot">
          <span className="sp-status-tag">{t("队列", "Queue", "Cola")}</span>
          <span className="sp-status-model">{layerCount(v2Stats?.pending_outbox)}</span>
          <button className="sp-btn sp-btn-secondary" type="button" disabled={Boolean(busy)} onClick={() => void refresh(true)}>
            {busy === "refresh" ? t("刷新中…", "Refreshing…", "Actualizando…") : copy.refresh}
          </button>
        </div>
      </div>

      <MemoryExplorer language={language} projectId={activeProjectId} />

      <MemoryRecallPreview language={language} projectId={activeProjectId} />

      <MemoryLessons language={language} />

      <section className="sp-update-section memory-v2-section">
        <div className="sp-section-head memory-v2-heading">
          <div className="sp-section-head-text">
            <div className="sp-section-title">{v2Title}</div>
            <div className="sp-section-sub">{v2Subtitle}</div>
            <div className="sp-section-sub memory-v2-runtime-line">
              {t("检索来源", "Search source", "Fuente de búsqueda")}: {v2Status
                ? v2Status.remoteConfigured
                  ? t("已配置远程记忆库", "Remote memory configured", "Memoria remota configurada")
                  : t("本地记忆库", "Local memory", "Memoria local")
                : v2StatusLabel}
            </div>
          </div>
          <div className="memory-mode-picker" role="radiogroup" aria-label={t("v2 运行模式", "v2 mode", "Modo de ejecución de v2")}>
            {modes.map((mode) => (
              <button
                className={`memory-mode-option${v2Status?.mode === mode ? " active" : ""}`}
                type="button"
                key={mode}
                disabled={Boolean(busy)}
                role="radio"
                aria-checked={v2Status?.mode === mode}
                title={modeDetails[mode][1]}
                onClick={() => void setV2Mode(mode)}
              >
                {modeDetails[mode][0]}
              </button>
            ))}
          </div>
        </div>

        <div className="memory-v2-stats" aria-label={t("v2 记忆状态", "v2 memory status", "Estado de la memoria v2")}>
          <span>{t("队列", "Queue", "Cola")} <strong>{layerCount(v2Stats?.pending_outbox)}</strong></span>
          <span>{t("延迟/失败", "Deferred/failed", "Aplazadas/fallidas")} <strong>{layerCount(v2Stats?.deferred_outbox)}</strong></span>
          <span>R1 <strong>{layerCount(v2Stats?.r1_active)}</strong></span>
          <span>R2 <strong>{layerCount(v2Stats?.r2_active)}</strong></span>
          <span>{t("待确认 R3", "R3 pending", "R3 pendientes")} <strong>{layerCount(v2Stats?.r3_pending_confirmation)}</strong></span>
          <span>{t("已确认 R3", "Confirmed R3", "R3 confirmadas")} <strong>{layerCount(v2Stats?.r3_confirmed)}</strong></span>
        </div>

        {pendingR3.length > 0 && (
          <div className="memory-r3-confirmations">
            <strong>{t("待用户确认的 R3", "R3 awaiting your confirmation", "R3 pendientes de tu confirmación")}</strong>
            {pendingR3.map((atom) => (
              <div className="memory-r3-confirmation" key={atom.id}>
                <div>
                  <span>{atom.statement} · {atom.kind}</span>
                  <small title={atom.sourceEventIds.join(", ")}>{atom.sourceQuote}</small>
                </div>
                <button className="sp-btn sp-btn-secondary" type="button" disabled={Boolean(busy)} onClick={() => void confirmR3(atom.id)}>
                  {t("确认并允许注入", "Confirm and allow injection", "Confirmar y permitir la inyección")}
                </button>
              </div>
            ))}
          </div>
        )}

        <div className="memory-v2-footer">
          <span>{t(
            "筛选、审查或同步失败的记忆不会用于对话。",
            "Memory with screening, review, or sync failures stays out of conversations.",
            "La memoria con errores de cribado, revisión o sincronización no se usa en las conversaciones.")}</span>
          <button className="sp-btn sp-btn-secondary" type="button" disabled={Boolean(busy)} onClick={() => void exportMemory()}>{copy.exportMemory}</button>
        </div>
      </section>

      <section className="sp-update-section memory-history-section">
        <div className="sp-section-head">
          <div className="sp-section-head-text">
            <div className="sp-section-title">{t("补录历史记忆", "Backfill history", "Completar historial")}</div>
            <div className="sp-section-sub">
              {t(
                "本机扫描；补录会调用模型并消耗额度。",
                "Scanned locally; backfilling uses model quota.",
                "Se escanea localmente; completar el historial consume cuota del modelo.")}
            </div>
          </div>
        </div>
        <div className="sp-update-actions memory-action-row memory-history-import-actions">
          <button className="sp-btn sp-btn-secondary" type="button" disabled={Boolean(busy)} onClick={() => void previewHistory()}>
            {busy === "history-preview" ? t("扫描中…", "Scanning…", "Escaneando…") : t("扫描历史", "Scan history", "Escanear historial")}
          </button>
          {historyPreview && historyPreview.readyToQueue > 0 && (
            <button className="sp-btn sp-btn-primary" type="button" disabled={Boolean(busy) || v2Status?.mode === "legacy_r0_only"} onClick={() => void importHistory()}>
              {busy === "history-import" ? t("加入队列中…", "Queueing…", "Añadiendo a la cola…") : t("加入 v2 队列", "Queue for v2", "Añadir a la cola de v2")}
            </button>
          )}
          <button className="sp-btn sp-btn-secondary" type="button" disabled={Boolean(busy) || v2Status?.mode === "legacy_r0_only"} onClick={() => void rescreenRejected()}>
            {busy === "rescreen" ? t("重新筛查中…", "Re-screening…", "Volviendo a cribar…") : t("重新筛查被拒回合", "Re-screen rejected turns", "Volver a cribar turnos rechazados")}
          </button>
        </div>

        <div className="sp-update-actions memory-action-row memory-build-actions">
          <label className="memory-build-model">
            <span>{t("构建模型", "Build model", "Modelo de construcción")}</span>
            <select
              className="sp-select"
              value={buildModel}
              disabled={Boolean(busy)}
              onChange={(event) => setBuildModel(event.target.value)}
            >
              <option value="">{t("跟随审查模型", "Same as review model", "Igual que el modelo de revisión")}</option>
              {(v2Status?.availableModels ?? []).map((model) => (
                <option key={model} value={model}>{model}</option>
              ))}
            </select>
          </label>
          <button
            className="sp-btn sp-btn-primary"
            type="button"
            disabled={Boolean(busy) || build?.running || v2Status?.mode === "legacy_r0_only"}
            onClick={() => void startBuild()}
          >
            {busy === "build"
              ? t("启动中…", "Starting…", "Iniciando…")
              : build?.running
                ? t("补录中…", "Backfilling…", "Completando…")
                : t("补录历史记忆", "Backfill from history", "Completar desde el historial")}
          </button>
        </div>
        {build && (
          <div className="memory-history-import-result" aria-live="polite">
            {t(
              `${build.running ? "构建中" : "已停止"} · 模型 ${build.model} · 已处理 ${build.processed}${build.failed ? `，失败 ${build.failed}` : ""} · 队列剩余 ${layerCount(v2Stats?.pending_outbox)}`,
              `${build.running ? "Building" : "Stopped"} · model ${build.model} · ${build.processed} processed${build.failed ? `, ${build.failed} failed` : ""} · ${layerCount(v2Stats?.pending_outbox)} left in queue`,
              `${build.running ? "Construyendo" : "Detenido"} · modelo ${build.model} · ${build.processed} procesados${build.failed ? `, ${build.failed} fallidos` : ""} · ${layerCount(v2Stats?.pending_outbox)} en cola`)}
            {build.lastError && (
              <div className="memory-build-last-error">
                {t("最近错误：", "Last error: ", "Último error: ")}{build.lastError}
              </div>
            )}
          </div>
        )}
        {rescreened !== null && (
          <div className="memory-history-import-result success" aria-live="polite">
            {t(
              `已按当前规则重新排队 ${rescreened} 个此前被拒绝的回合。`,
              `Re-queued ${rescreened} previously rejected turns under the current rules.`,
              `Se reencolaron ${rescreened} turnos rechazados con las reglas actuales.`)}
          </div>
        )}
        {historyPreview && (
          <div className="memory-history-import-result" aria-live="polite">
            {t(
              `扫描到 ${historyPreview.sourceSessions} 个 Session、${historyPreview.finalTurns} 个最终回合；已捕获 ${historyPreview.alreadyCaptured}，可加入 ${historyPreview.readyToQueue}。`,
              `Found ${historyPreview.sourceSessions} Sessions and ${historyPreview.finalTurns} final turns; ${historyPreview.alreadyCaptured} already captured, ${historyPreview.readyToQueue} ready to queue.`,
              `Se encontraron ${historyPreview.sourceSessions} Sessions y ${historyPreview.finalTurns} turnos finales; ${historyPreview.alreadyCaptured} ya capturados, ${historyPreview.readyToQueue} listos para la cola.`)}
          </div>
        )}
        {historyImport && (
          <div className="memory-history-import-result success" aria-live="polite">
            {t(
              `已将 ${historyImport.queued} 个原始回合加入 v2 待筛队列；${historyImport.alreadyCaptured} 个已存在。`,
              `Queued ${historyImport.queued} raw turns for v2 screening; ${historyImport.alreadyCaptured} were already present.`,
              `Se añadieron ${historyImport.queued} turnos sin procesar a la cola de cribado de v2; ${historyImport.alreadyCaptured} ya existían.`)}
          </div>
        )}
      </section>

      {notice && <div className="memory-migration-summary" aria-live="polite">{notice}</div>}
      {error && <div className="sp-system-prompt-error memory-status-error" role="alert">{error}</div>}
    </div>
  );
}
