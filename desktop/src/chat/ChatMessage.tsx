import { Fragment, memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent, type ReactNode } from "react";
import type { ChatBlock, ChatTurn, NoticeRetryState } from "../types";
import ContextMenu, { type ContextMenuEntry } from "../ui/ContextMenu";
import { detectFilePath } from "./useChatComposer";
import { chatChangeRevert } from "../api/tauri";
import { chatPluginApprovalRespond, type PluginApprovalCard } from "../api/plugins";
import PluginUpgradeReview from "../extensions/PluginUpgradeReview";
import { officialPluginName } from "../extensions/officialPlugins";
import { uiText } from "../extensions/useChatPluginPanels";
import { panelCapabilityNotes } from "../extensions/pluginPanelNotes";
import { CapabilityChanges, EnforcementLegend, ServerCapabilities, SkillScriptsNote } from "../extensions/PluginCapabilities";
import { SvgIcon } from "../SvgIcon";
import ChatImagePreview, { isDirectImageSource } from "./ChatImagePreview";
import ChatImageReference from "./ChatImageReference";
import ScheduleApprovalCall, { hasScheduleApproval } from "./ScheduleApprovalCard";
import JobApprovalCall, { hasJobApproval } from "./JobApprovalCard";
import ClusterApprovalCall, { hasClusterApproval } from "./ClusterApprovalCard";
import { imagePreviewKey, normalizeImagePreviewSource, type ImagePreviewScope, type ToolImagePreviews } from "./imagePreviewIdentity";
import MarkdownContent, { markdownImageSources, ThinkBlock, type MarkdownEvidenceSource } from "./MarkdownContent";
import IndependentReviewBadge from "./IndependentReviewBadge";
import ModelWaitIndicator from "./ModelWaitIndicator";
import UserMessageText from "./UserMessageText";
import { userMessageDisclosureKey } from "./userMessageCollapse";
import { AgentSpawnNotice, isAgentSpawn } from "./AgentSpawnNotice";
import { CHAT_COPY } from "./i18n";
import { retryNoticeView } from "./modelRetryNotice";
import { textFromTurn } from "./model";
import { useStore, type Language } from "../store";
import { tr } from "../language";
import { formatImageSize, imageQualityLabel } from "../imageModels";
import { pluginAskSource } from "./pluginChatBridge";
import { useDisclosure } from "./disclosureState";
import { useOpenChatFile } from "./openChatFile";
import { displayLocalFilePath } from "./localFileLinks";
import LocalFileLabel from "./LocalFileLabel";
import {
  diffFromTool,
  evidenceSearchSummaryFromTool,
  evidenceSourcesFromTool,
  formatCount,
  guardRefusalFromTool,
  imagePathsFromTool,
  oracleWebSummaryFromTool,
  somniImageSummaryFromTool,
  webSearchSummaryFromTool,
  type ChatToolBlock,
  type CountedFileChange,
  type TurnFileChangeSummary,
  type TurnFileSummary,
} from "./toolSummaries";

function CopyButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  const language = useStore((state) => state.language);
  const copy = CHAT_COPY[language];
  return (
    <button
      onClick={() => {
        void navigator.clipboard.writeText(text).then(() => {
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1400);
        });
      }}
    >
      {copied ? copy.copied : copy.copy}
    </button>
  );
}

function formatElapsed(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "0s";
  const seconds = Math.floor(ms / 1000);
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  return `${minutes}m ${rest}s`;
}

/** A retry notice whose backoff counts down in real time. The block itself
 * carries only the deadline, so the tick lives here: a stalled "continuing in
 * about 4s" is exactly what makes an automatic retry look like a hang. Once the
 * turn moves past this block the notice settles into a one-line summary of how
 * many retries it stood for. */
function RetryNotice({
  retry,
  active,
}: {
  retry: NoticeRetryState;
  active: boolean;
}) {
  const language = useStore((state) => state.language);
  const [now, setNow] = useState(() => Date.now());
  const resumeAt = retry.resumeAt;
  useEffect(() => {
    if (!active || resumeAt == null) return;
    setNow(Date.now());
    if (resumeAt <= Date.now()) return;
    // Sub-second ticks so the displayed second changes on its real boundary
    // instead of drifting into a visible stall.
    const timer = window.setInterval(() => {
      const current = Date.now();
      setNow(current);
      if (current >= resumeAt) window.clearInterval(timer);
    }, 250);
    return () => window.clearInterval(timer);
  }, [active, resumeAt]);
  const view = retryNoticeView(retry, language, { now, settled: !active });
  const countLabel = tr(language, `本轮自动重试 ${view.count} 次`, `${view.count} automatic retries this turn`, `${view.count} reintentos automáticos en este turno`);
  return (
    <div className={`chat-context-notice chat-retry-notice${view.settled ? " settled" : ""}`}>
      <SvgIcon name="pending" size={14} className="chat-context-notice-icon" />
      <span className="chat-context-notice-message">{view.message}</span>
      {view.count > 1 && (
        <span className="chat-context-notice-count" title={countLabel}>×{view.count}</span>
      )}
    </div>
  );
}

function ToolProgressView({ block }: { block: Extract<ChatBlock, { kind: "tool" }> }) {
  const language = useStore((state) => state.language);
  const progress = block.progress;
  if (!progress || block.output !== undefined) return null;
  const hasTail = Boolean(progress.stdoutTail || progress.stderrTail);
  const timeout = progress.timeoutMs ? ` / ${formatElapsed(progress.timeoutMs)}` : "";
  return (
    <div className={`chat-tool-progress${progress.nearTimeout ? " near-timeout" : ""}`}>
      <div className="chat-tool-progress-line">
        <span>{progress.message || tr(language, "仍在运行", "Still running", "Aún en ejecución")}</span>
        <span>{formatElapsed(progress.elapsedMs)}{timeout}</span>
        {progress.pid != null && <span>PID {progress.pid}</span>}
      </div>
      {hasTail && (
        <div className="chat-tool-progress-tails">
          <ToolProgressLog
            stdoutTail={progress.stdoutTail}
            stderrTail={progress.stderrTail}
          />
        </div>
      )}
    </div>
  );
}

function ToolProgressLog({
  stdoutTail,
  stderrTail,
}: {
  stdoutTail?: string | null;
  stderrTail?: string | null;
}) {
  const language = useStore((state) => state.language);
  const logRef = useRef<HTMLPreElement | null>(null);
  const followEndRef = useRef(true);
  const text = [
    stdoutTail ? `stdout: ${stdoutTail}` : "",
    stderrTail ? `stderr: ${stderrTail}` : "",
  ].filter(Boolean).join("\n\n");

  // Progress events arrive once a second. Keep the live viewport at the latest
  // output without changing the tool card''s outer height; if the reader scrolls
  // upward to inspect a warning, leave their position alone.
  useLayoutEffect(() => {
    const element = logRef.current;
    if (!element || !followEndRef.current) return;
    element.scrollTop = Math.max(0, element.scrollHeight - element.clientHeight);
  }, [text]);

  return (
    <pre
      ref={logRef}
      className="md-view tool-detail tool-progress-tail"
      aria-label={tr(language, "工具实时输出", "Live tool output", "Salida en vivo de la herramienta")}
      onScroll={(event) => {
        const element = event.currentTarget;
        followEndRef.current = element.scrollHeight - element.scrollTop - element.clientHeight <= 8;
      }}
    >
      {text}
    </pre>
  );
}

const NO_TOOL_IMAGE_PREVIEWS: ToolImagePreviews = { paths: [], references: [] };

function ToolImages({ previews }: { previews: ToolImagePreviews }) {
  if (!previews.paths.length && !previews.references.length) return null;
  return (
    <div className="chat-tool-images">
      {previews.paths.map((path) => (
        <ChatImagePreview key={path} src={normalizeImagePreviewSource(path)} alt={path} title={path}
          openPath={isDirectImageSource(path) ? undefined : normalizeImagePreviewSource(path)} className="chat-tool-image" />
      ))}
      {previews.references.map((path) => <ChatImageReference key={path} src={path} />)}
    </div>
  );
}

function ToolCall({ block, imagePreviews }: { block: Extract<ChatBlock, { kind: "tool" }>; imagePreviews?: ToolImagePreviews }) {
  // Kept outside the component so a row that scrolls past the virtual window's
  // overscan margin and comes back remounts at the height it had, instead of
  // collapsing and shrinking the transcript's total height under the reader.
  const [open, setOpen] = useDisclosure(block.id && `tool:${block.id}`);
  const change = useMemo(() => diffFromTool(block), [block]);
  const evidenceSearch = useMemo(() => evidenceSearchSummaryFromTool(block), [block]);
  const webSearch = useMemo(() => webSearchSummaryFromTool(block), [block]);
  const refusal = useMemo(() => guardRefusalFromTool(block), [block]);
  const oracleWeb = useMemo(() => oracleWebSummaryFromTool(block), [block]);
  const somniImage = useMemo(() => somniImageSummaryFromTool(block), [block]);
  const previews = useMemo(() => imagePreviews ?? { paths: imagePathsFromTool(block, change), references: [] }, [block, change, imagePreviews]);
  const openChatFile = useOpenChatFile();
  const language = useStore((state) => state.language);
  const toolCopy = CHAT_COPY[language];
  const running = block.output === undefined;
  // Requested, but a sibling call of the same message is executing first.
  const queued = running && block.queued === true && !block.started;
  const evidenceCount = evidenceSearch?.items.length ?? 0;
  const status = block.interrupted
    ? toolCopy.toolInterrupted
    : queued
    ? toolCopy.toolQueued
    : somniImage
    ? running
      ? tr(language, "正在通过 Somni 生成图片", "Generating through Somni", "Generando con Somni")
      : block.isError
        ? tr(language, "Somni 绘图失败", "Somni drawing failed", "Falló el dibujo con Somni")
        : tr(language, `已生成 ${somniImage.imageCount} 张图片`, `Generated ${somniImage.imageCount} ${somniImage.imageCount === 1 ? "image" : "images"}`, `Se generaron ${somniImage.imageCount} imagen(es)`)
    : oracleWeb
    ? running
      ? oracleWeb.kind === "image"
        ? tr(language, "正在通过 ChatGPT 网页生成图片", "Generating through ChatGPT Web", "Generando con ChatGPT Web")
        : tr(language, "正在咨询 ChatGPT 网页", "Consulting ChatGPT Web", "Consultando ChatGPT Web")
      : block.isError
        ? oracleWeb.kind === "image"
          ? tr(language, "网页图片生成失败", "Web image generation failed", "Falló la generación de la imagen web")
          : tr(language, "网页咨询失败", "Web consultation failed", "Falló la consulta web")
        : oracleWeb.kind === "image"
          ? tr(language, `已生成 ${oracleWeb.imageCount} 张图片`, `Generated ${oracleWeb.imageCount} ${oracleWeb.imageCount === 1 ? "image" : "images"}`, `Se generaron ${oracleWeb.imageCount} imagen(es)`)
          : tr(language, "ChatGPT 网页已回复", "ChatGPT Web replied", "ChatGPT Web respondió")
    : evidenceSearch
      ? running
        ? tr(language, "正在检索", "Searching", "Buscando")
        : block.isError
          ? tr(language, "检索失败", "Search failed", "Falló la búsqueda")
          : evidenceSearch.status === "empty" || evidenceCount === 0
            ? tr(language, "未找到证据", "No evidence", "Sin evidencia")
            : tr(language, `已定位 ${evidenceCount} 条`, `Found ${evidenceCount}`, `${evidenceCount} encontradas`)
      : webSearch
      ? running
        ? tr(language, "正在检索", "Searching", "Buscando")
        : block.isError || webSearch.status === "failed"
          ? tr(language, "网页检索失败", "Web search failed", "Falló la búsqueda web")
          : webSearch.coverage.exhausted
            ? tr(language, `已完成 · ${webSearch.coverage.unique} 条`, `Completed · ${webSearch.coverage.unique}`, `Completada · ${webSearch.coverage.unique}`)
            : tr(language, `部分结果 · ${webSearch.coverage.unique} 条`, `Partial · ${webSearch.coverage.unique}`, `Parcial · ${webSearch.coverage.unique}`)
        : running
          ? toolCopy.toolRunning
          : refusal
            ? tr(language, `已拒绝 · ${refusal.code}`, `Refused · ${refusal.code}`, `Rechazada · ${refusal.code}`)
            : block.isError ? toolCopy.toolFailed : change ? toolCopy.toolModified : toolCopy.toolSucceeded;
  // A refusal outranks the generic error styling: the call never ran, and the
  // amber state says "precondition unmet, reissue it" where red would say
  // "this broke". It stays ahead of `isError` because refusals now carry it.
  const className = queued
    ? "tool-queued"
    : running
    ? "tool-running"
    : block.interrupted
      ? "tool-warning"
      : refusal
      ? "tool-warning"
      : block.isError || webSearch?.status === "failed"
        ? "tool-error"
        : webSearch && !webSearch.coverage.exhausted
          ? "tool-warning"
          : change
            ? "tool-change"
            : "tool-done";
  const evidenceName = tr(language, "本地文献证据", "Local literature evidence", "Evidencia bibliográfica local");
  const toggle = () => {
    if (!running) setOpen((value) => !value);
  };
  return (
    <div className={`chat-tool ${className}`}>
      <div
        className="chat-tool-header"
        role="button"
        tabIndex={running ? -1 : 0}
        aria-disabled={running}
        aria-expanded={open}
        onClick={toggle}
        onKeyDown={(event) => {
          if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            toggle();
          }
        }}
      >
        <span className="tool-status-icon">{queued ? <SvgIcon name="pending" size={11} /> : running ? <SvgIcon name="spinner" size={11} /> : block.interrupted ? <SvgIcon name="warning" size={11} /> : refusal ? <SvgIcon name="warning" size={11} /> : block.isError ? <SvgIcon name="error" size={11} /> : change ? <SvgIcon name="modified" size={11} /> : <SvgIcon name="check" size={11} />}</span>
        <span className="tool-status-label" title={queued ? toolCopy.toolQueuedHint : undefined}>{status}</span>
        {change ? (
          <button
            type="button"
            className="tool-name tool-file-link"
            title={displayLocalFilePath(change.path)}
            onClick={(event) => {
              event.stopPropagation();
              openChatFile(change.path);
            }}
          >
            {displayLocalFilePath(change.path)}
          </button>
        ) : (
          <span className="tool-name">
            {somniImage
              ? tr(language, "Somni 绘图", "Somni drawing", "Dibujo con Somni")
              : oracleWeb
              ? oracleWeb.kind === "image"
                ? tr(language, "ChatGPT 网页图片", "ChatGPT Web image", "Imagen de ChatGPT Web")
                : tr(language, "ChatGPT 网页咨询", "ChatGPT Web consultation", "Consulta en ChatGPT Web")
              : evidenceSearch
              ? `${evidenceName}${evidenceSearch.query ? ` · ${evidenceSearch.query}` : ""}`
              : webSearch
                ? `${tr(language, "网页检索", "Web search", "Búsqueda web")}${webSearch.query ? ` · ${webSearch.query}` : ""}`
              : block.name}
          </span>
        )}
        {!running && <span className="tool-collapse-btn"><SvgIcon name={open ? "chevronDown" : "chevronRight"} size={11} /></span>}
      </div>
      <ToolProgressView block={block} />
      <ToolImages previews={previews} />
      {open && (
        <div className="chat-tool-body">
          {somniImage ? (
            <div className="chat-oracle-web-result">
              {somniImage.model && <p>{tr(language, "绘图模型：", "Drawing model: ", "Modelo de dibujo: ")}{somniImage.model}</p>}
              {(somniImage.size || somniImage.actual) && <p className={somniImage.sizeNote ? "chat-somni-image-size-short" : undefined}>
                {tr(language, "分辨率：", "Resolution: ", "Resolución: ")}
                {somniImage.size ? (somniImage.size === "auto" ? tr(language, "自动", "Auto", "Automático") : formatImageSize(somniImage.size)) : "—"}
                {somniImage.actual && ` → ${somniImage.actual.width}×${somniImage.actual.height}`}
                {` · ${tr(language, "画质：", "Quality: ", "Calidad: ")}${imageQualityLabel(somniImage.quality ?? "auto", (cn, en, es) => tr(language, cn, en, es))}`}
                {somniImage.sizeNote && ` · ${tr(language, "低于请求尺寸，当前绘图通道可能限制了分辨率", "smaller than requested; the drawing channel may cap resolution", "menor que lo pedido; el canal de dibujo puede limitar la resolución")}`}
              </p>}
              {somniImage.prompt && <p>{somniImage.prompt}</p>}
              {block.isError && <pre>{block.output}</pre>}
            </div>
          ) : oracleWeb ? (
            <div className="chat-oracle-web-result">
              <div className="chat-oracle-web-boundary">
                {tr(language, "第三方网页自动化 · 使用已绑定的隔离 ChatGPT 账号", "Third-party web automation · uses your linked, isolated ChatGPT account", "Automatización web de terceros · usa tu cuenta de ChatGPT vinculada y aislada")}
              </div>
              {oracleWeb.output && <p>{oracleWeb.output}</p>}
              {oracleWeb.sessionId && <code>Oracle session: {oracleWeb.sessionId}</code>}
            </div>
          ) : change ? (
            change.diff
              ? <pre className="tool-diff">{displayDiffPaths(change.diff)}</pre>
              : (
                <div className="tool-diff-empty">
                  {change.diffAvailability === "too_large"
                    ? "Exact patch is too large to display; audited line counts are shown."
                    : "Exact patch is unavailable; audited line counts are shown when recorded."}
                </div>
              )
          ) : evidenceSearch ? (
            <div className="chat-evidence-search-details">
              {evidenceSearch.items.length === 0 ? (
                <p>{tr(language, "当前本地索引中没有匹配证据。", "No matching evidence was found in the local index.", "No se encontró evidencia coincidente en el índice local.")}</p>
              ) : (
                <ol>
                  {evidenceSearch.items.map((item, index) => (
                    <li key={`${item.citation ?? item.sourceType}-${index}`}>
                      <div>
                        <strong>
                          {item.sourceType === "confirmedKnowledge"
                            ? tr(language, "已确认知识", "Confirmed knowledge", "Conocimiento confirmado")
                            : tr(language, "PDF 原文", "Original PDF", "PDF original")}
                        </strong>
                        {item.citation && <code>{item.citation}</code>}
                      </div>
                      <p>{item.excerpt.length > 320 ? `${item.excerpt.slice(0, 320)}…` : item.excerpt}</p>
                    </li>
                  ))}
                </ol>
              )}
            </div>
          ) : webSearch ? (
            <div className="chat-web-search-details">
              <div className="chat-web-search-coverage">
                <span>
                  <strong>{tr(language, "覆盖", "Coverage", "Cobertura")}</strong>
                  {webSearch.coverage.exhausted
                    ? tr(language, "已遍历", "Exhausted", "Agotada")
                    : tr(language, "未遍历完", "Incomplete", "Incompleta")}
                </span>
                <span>
                  <strong>{tr(language, "获取", "Fetched", "Obtenidos")}</strong>
                  {webSearch.coverage.fetched}
                </span>
                <span>
                  <strong>{tr(language, "去重", "Unique", "Únicos")}</strong>
                  {webSearch.coverage.unique}
                </span>
                {webSearch.coverage.totalHits !== undefined && (
                  <span>
                    <strong>{tr(language, "总量", "Total", "Total")}</strong>
                    {webSearch.coverage.totalHits}
                  </span>
                )}
                {webSearch.coverage.totalHits !== undefined
                  && webSearch.coverage.totalHits > 0 && (
                  <span>
                    <strong>{tr(language, "覆盖率", "Coverage rate", "Tasa de cobertura")}</strong>
                    {Math.min(
                      100,
                      Math.round(
                        (webSearch.coverage.fetched / webSearch.coverage.totalHits) * 100,
                      ),
                    )}%
                  </span>
                )}
                {webSearch.maxResults !== undefined && (
                  <span>
                    <strong>maxResults</strong>
                    {webSearch.maxResults}
                  </span>
                )}
                {webSearch.cached && <span>{tr(language, "缓存结果", "Cached", "En caché")}</span>}
              </div>
              {webSearch.retrievalControl && (
                <div className="chat-web-search-adaptive">
                  <strong>
                    {tr(language, "LLM 自适应检索", "LLM-adaptive retrieval", "Recuperación adaptativa con LLM")}
                  </strong>
                  <span>
                    {tr(language, `本批 ${webSearch.retrievalControl.batchLimit ?? webSearch.maxResults ?? "?"} 条；50 条仅是单批上下文保护，不是检索总上限。`, `This batch is limited to ${webSearch.retrievalControl.batchLimit ?? webSearch.maxResults ?? "?"}; 50 is only a per-batch context guard, not a total search cap.`, `Este lote está limitado a ${webSearch.retrievalControl.batchLimit ?? webSearch.maxResults ?? "?"}; 50 es solo un límite de contexto por lote, no un tope total de búsqueda.`)}
                  </span>
                  {webSearch.retrievalControl.availableUnsearchedProviders.length > 0 && (
                    <span>
                      {tr(language, "尚未检索：", "Not searched yet: ", "Aún sin buscar: ")}
                      {webSearch.retrievalControl.availableUnsearchedProviders.join(", ")}
                    </span>
                  )}
                  {webSearch.retrievalControl.recommendedAction && (
                    <small>{webSearch.retrievalControl.recommendedAction}</small>
                  )}
                </div>
              )}
              {!webSearch.coverage.exhausted && (
                <p className="chat-web-search-warning">
                  {tr(language,
                    `覆盖尚未完成${webSearch.coverage.truncatedReason ? `：${webSearch.coverage.truncatedReason}` : ""}。不能据此声称“没有更多结果”。`,
                    `Coverage is incomplete${webSearch.coverage.truncatedReason ? `: ${webSearch.coverage.truncatedReason}` : ""}. Do not treat this as an exhaustive result set.`,
                    `La cobertura está incompleta${webSearch.coverage.truncatedReason ? `: ${webSearch.coverage.truncatedReason}` : ""}. No lo trates como un conjunto de resultados exhaustivo.`)}
                </p>
              )}
              {webSearch.attempts.length > 0 && (
                <div className="chat-web-search-attempts">
                  {webSearch.attempts.map((attempt, index) => (
                    <div key={`${attempt.provider}-${index}`} className={`web-attempt web-attempt-${attempt.status}`}>
                      <strong>{attempt.provider}</strong>
                      <span>{attempt.status}</span>
                      <span>{attempt.fetched} / {attempt.unique}</span>
                      {!attempt.exhausted && attempt.truncatedReason && <code>{attempt.truncatedReason}</code>}
                      {attempt.error && <small>{attempt.error}</small>}
                    </div>
                  ))}
                </div>
              )}
              {webSearch.variants.length > 0 && (
                <details>
                  <summary>
                    {tr(language, `查询变体（${webSearch.variants.length}）`, `Query variants (${webSearch.variants.length})`, `Variantes de consulta (${webSearch.variants.length})`)}
                  </summary>
                  <ul className="chat-web-search-variants">
                    {webSearch.variants.map((variant, index) => (
                      <li key={`${variant.kind}-${index}`}>
                        <code>{variant.kind}</code>
                        <span>{variant.query}</span>
                      </li>
                    ))}
                  </ul>
                </details>
              )}
              {webSearch.hits.length === 0 ? (
                <p>{tr(language, "当前页没有可用结果。", "No usable results on this page.", "No hay resultados utilizables en esta página.")}</p>
              ) : (
                <ol className="chat-web-search-results">
                  {webSearch.hits.map((hit, index) => (
                    <li key={`${hit.url}-${index}`}>
                      <div>
                        <a href={hit.url} target="_blank" rel="noreferrer">{hit.title}</a>
                        <span>
                          {hit.provider ?? webSearch.provider}
                          {hit.sourceKind === "community"
                            ? tr(language, " · 社区观点", " · community view", " · opinión de la comunidad")
                            : ""}
                          {hit.authorName ? ` · ${hit.authorName}` : ""}
                          {hit.rank !== undefined ? ` · #${hit.rank}` : ""}
                        </span>
                      </div>
                      {hit.snippet && <p>{hit.snippet}</p>}
                    </li>
                  ))}
                </ol>
              )}
            </div>
          ) : (
            <>
              {block.input && block.input !== "{}" && <pre className="md-view tool-detail">{block.input}</pre>}
              {block.output !== undefined && <pre className="md-view tool-detail tool-output">{block.output}</pre>}
            </>
          )}
        </div>
      )}
    </div>
  );
}

type ChangeRevertPhase = "idle" | "reverting" | "reverted" | "conflict" | "error";

interface ChangeRevertState {
  phase: ChangeRevertPhase;
  message?: string;
}

function displayReviewChange(change: CountedFileChange, language: Language): string {
  if (change.diff) return displayDiffPaths(change.diff);
  if (change.diffAvailability === "too_large") {
    return tr(language,
      "[精确补丁过大，无法显示；行数统计来自审计记录。]",
      "[The exact patch is too large to display; line counts come from the audit record.]",
      "[El parche exacto es demasiado grande para mostrarlo; el recuento de líneas procede del registro de auditoría.]");
  }
  return tr(language,
    "[精确补丁不可用；未根据工具输入推测修改内容。]",
    "[The exact patch is unavailable; no changes were guessed from the tool input.]",
    "[El parche exacto no está disponible; no se dedujeron cambios a partir de la entrada de la herramienta.]");
}

function reviewDiffForFile(file: TurnFileSummary, language: Language): string {
  if (file.changes.length === 1) return displayReviewChange(file.changes[0], language);
  return file.changes
    .map((change, index) => {
      const toolId = change.toolUseId ? ` ${change.toolUseId}` : "";
      return [`# ${index + 1}. ${change.sourceTool}${toolId}`, displayReviewChange(change, language)].join("\n");
    })
    .join("\n\n");
}

function displayDiffPaths(diff: string): string {
  return diff.replace(/^(---|\+\+\+) ([^\r\n]+)$/gm, (_line, marker: string, path: string) => (
    `${marker} ${displayLocalFilePath(path)}`
  ));
}

export function EditedFilesSummary({ summary, compact = false }: { summary: TurnFileChangeSummary; compact?: boolean }) {
  const language = useStore((state) => state.language);
  const openChatFile = useOpenChatFile();
  const summaryKey = summary.changeIds[0] ?? summary.files[0]?.path ?? "";
  const [reviewOpen, setReviewOpen] = useDisclosure(summaryKey && `edited-review:${summaryKey}`);
  const [showAll, setShowAll] = useDisclosure(summaryKey && `edited-all:${summaryKey}`);
  const [selectedPath, setSelectedPath] = useState(summary.files[0]?.path ?? "");
  const [revertState, setRevertState] = useState<ChangeRevertState>({ phase: "idle" });
  const visibleLimit = 3;
  const visibleFiles = showAll ? summary.files : summary.files.slice(0, visibleLimit);
  const hiddenCount = Math.max(0, summary.files.length - visibleFiles.length);
  const selectedFile = summary.files.find((file) => file.path === selectedPath) ?? summary.files[0];
  const hasRevertIds = summary.changeIds.length > 0;
  const title = tr(language,
    `已编辑 ${summary.fileCount} 个文件`,
    `Edited ${summary.fileCount} ${summary.fileCount === 1 ? "file" : "files"}`,
    `${summary.fileCount} ${summary.fileCount === 1 ? "archivo editado" : "archivos editados"}`);
  const undoLabel = revertState.phase === "reverting"
    ? tr(language, "撤销中", "Undoing", "Deshaciendo")
    : revertState.phase === "reverted"
      ? tr(language, "已撤销", "Reverted", "Revertido")
      : tr(language, "撤销", "Undo", "Deshacer");
  const reviewLabel = tr(language, "审核", "Review", "Revisar");

  const revertChanges = async () => {
    if (!hasRevertIds || revertState.phase === "reverting" || revertState.phase === "reverted") return;
    setRevertState({ phase: "reverting" });
    let revertedCount = 0;
    const withPartialProgress = (message: string) => {
      if (revertedCount === 0) return message;
      return tr(language,
        `已撤销 ${revertedCount} 项更改；${message}`,
        `Reverted ${revertedCount} change${revertedCount === 1 ? "" : "s"}; ${message}`,
        `${revertedCount} ${revertedCount === 1 ? "cambio revertido" : "cambios revertidos"}; ${message}`);
    };
    try {
      for (const changeId of [...summary.changeIds].reverse()) {
        const result = await chatChangeRevert(changeId);
        if (result.conflict) {
          setRevertState({ phase: "conflict", message: withPartialProgress(result.conflict) });
          return;
        }
        if (!result.reverted) {
          setRevertState({
            phase: "error",
            message: withPartialProgress(result.reason ?? tr(language, "该改动无法撤销", "This change could not be reverted", "Este cambio no se pudo revertir")),
          });
          return;
        }
        revertedCount += 1;
      }
      setRevertState({ phase: "reverted", message: tr(language, "已回撤本轮文件改动", "Reverted this turn's file edits", "Se revirtieron las ediciones de archivos de este turno") });
    } catch (error) {
      setRevertState({
        phase: "error",
        message: withPartialProgress(error instanceof Error ? error.message : String(error)),
      });
    }
  };

  return (
    <section className="chat-change-summary" aria-label={title}>
      <div className="chat-change-summary-head">
        <span className="chat-change-summary-icon" aria-hidden="true">
          <SvgIcon name="modified" size={18} />
        </span>
        <div className="chat-change-summary-title">
          <strong>{title}</strong>
          <span>
            <span className="chat-change-added">{formatCount(summary.addedLines, "+")}</span>
            <span className="chat-change-removed">{formatCount(summary.removedLines, "-")}</span>
          </span>
        </div>
        <div className="chat-change-summary-actions">
          <button
            type="button"
            disabled={!hasRevertIds || revertState.phase === "reverting" || revertState.phase === "reverted"}
            title={hasRevertIds ? undefined : tr(language, "此记录缺少 changeId", "This record has no changeId", "Este registro no tiene changeId")}
            onClick={() => void revertChanges()}
          >
            {undoLabel}
          </button>
          <button
            type="button"
            aria-expanded={reviewOpen}
            onClick={() => setReviewOpen((value) => !value)}
          >
            {reviewLabel}
          </button>
        </div>
      </div>
      <div className="chat-change-file-list">
        {visibleFiles.map((file) => (
          <div key={file.path} className="chat-change-file-row">
            <button
              type="button"
              className="chat-change-file-path"
              title={displayLocalFilePath(file.path)}
              aria-label={displayLocalFilePath(file.path)}
              onClick={() => openChatFile(file.path)}
            >
              {compact ? <LocalFileLabel path={file.path} /> : displayLocalFilePath(file.path)}
            </button>
            <span className="chat-change-file-stats">
              <span className="chat-change-added">{formatCount(file.addedLines, "+")}</span>
              <span className="chat-change-removed">{formatCount(file.removedLines, "-")}</span>
            </span>
          </div>
        ))}
      </div>
      {summary.files.length > visibleLimit && (
        <button type="button" className="chat-change-more" onClick={() => setShowAll((value) => !value)}>
          {showAll
            ? tr(language, "收起文件", "Show fewer files", "Mostrar menos archivos")
            : tr(language, `再显示 ${hiddenCount} 个文件`, `Show ${hiddenCount} more ${hiddenCount === 1 ? "file" : "files"}`, `Mostrar ${hiddenCount} archivos más`)}
        </button>
      )}
      {revertState.message && (
        <div className={`chat-change-revert-note ${revertState.phase}`}>
          {revertState.message}
        </div>
      )}
      {reviewOpen && selectedFile && (
        <div className="chat-change-review">
          {summary.files.length > 1 && (
            <div className="chat-change-review-tabs" role="tablist" aria-label={tr(language, "文件 diff", "File diffs", "Diffs de archivos")}>
              {summary.files.map((file) => (
                <button
                  key={file.path}
                  type="button"
                  role="tab"
                  aria-selected={file.path === selectedFile.path}
                  title={displayLocalFilePath(file.path)}
                  onClick={() => setSelectedPath(file.path)}
                >
                  {displayLocalFilePath(file.path)}
                </button>
              ))}
            </div>
          )}
          <pre className="tool-diff chat-change-review-diff">{reviewDiffForFile(selectedFile, language)}</pre>
        </div>
      )}
    </section>
  );
}

/**
 * Collapses a run of consecutive calls to the same tool (e.g. 77 × mail_move)
 * into one card with a `current/total` progress counter. Expanding it reveals
 * the individual calls, each still independently expandable.
 */
function ToolGroup({ blocks, imagePreviews, compact = false }: { blocks: Extract<ChatBlock, { kind: "tool" }>[]; imagePreviews: ToolImagePreviews[]; compact?: boolean }) {
  const [open, setOpen] = useDisclosure(blocks[0]?.id && `${compact ? "inspection" : "tool-group"}:${blocks[0].id}`);
  const language = useStore((state) => state.language);
  const copy = CHAT_COPY[language];
  const total = blocks.length;
  const done = blocks.filter((b) => b.output !== undefined).length;
  const running = done < total;
  const anyError = blocks.some((b) => b.isError);
  // A Stop leaves the unfinished calls with an empty output, which counts as
  // done here; the group must not then read as a success.
  const anyInterrupted = blocks.some((b) => b.interrupted);
  const status = running ? copy.toolRunning : anyError ? copy.toolFailed : anyInterrupted ? copy.toolInterrupted : copy.toolSucceeded;
  const className = running ? "tool-running" : anyError ? "tool-error" : anyInterrupted ? "tool-warning" : "tool-done";
  // While running, point at the call in flight (done + 1); when finished, total.
  const current = running ? Math.min(done + 1, total) : total;
  const toggle = () => setOpen((value) => !value);
  return (
    <div className={`chat-tool chat-tool-group ${className}${compact ? " chat-tool-activity" : ""}`}>
      <div
        className="chat-tool-header"
        role="button"
        tabIndex={0}
        aria-expanded={open}
        onClick={toggle}
        onKeyDown={(event) => {
          if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            toggle();
          }
        }}
      >
        <span className="tool-status-icon">{running ? <SvgIcon name="spinner" size={11} /> : anyError ? <SvgIcon name="error" size={11} /> : anyInterrupted ? <SvgIcon name="warning" size={11} /> : <SvgIcon name="check" size={11} />}</span>
        {compact ? (
          <>
            <span className="tool-activity-summary">{copy.inspectedFiles(total)}</span>
            <span className="tool-activity-hint">{copy.inspectionDetails}</span>
          </>
        ) : (
          <>
            <span className="tool-status-label">{status}</span>
            <span className="tool-name">{blocks[0].name}</span>
            <span className="tool-group-count" title={`${current} / ${total}`}>
              {current}/{total}
            </span>
          </>
        )}
        <span className="tool-collapse-btn"><SvgIcon name={open ? "chevronDown" : "chevronRight"} size={11} /></span>
      </div>
      {/* The first preview must remain visible even when the tool group is collapsed. */}
      <ToolImages previews={{ paths: imagePreviews.flatMap((previews) => previews.paths),
        references: [...new Set(imagePreviews.flatMap((previews) => previews.references))] }} />
      {open && (
        <div className="chat-tool-body chat-tool-group-body">
          {blocks.map((b, i) => (
            <ToolCall key={b.id ?? i} block={b} imagePreviews={NO_TOOL_IMAGE_PREVIEWS} />
          ))}
        </div>
      )}
    </div>
  );
}

/**
 * One line standing for a stretch of routine work — reasoning and tool calls
 * with no answer text between them. A long agentic turn otherwise stacks a
 * "Thought / Succeeded bash" card pair per step and buries the answer under
 * dozens of rows. Expanding reveals the exact rows that used to render here.
 */
function ActivityFold({ disclosureKey, blocks, children }: { disclosureKey: string; blocks: ChatBlock[]; children: () => ReactNode }) {
  const [open, setOpen] = useDisclosure(disclosureKey);
  const language = useStore((state) => state.language);
  const copy = CHAT_COPY[language];
  const tools = blocks.filter((block): block is ChatToolBlock => block.kind === "tool" && block.name !== "TodoWrite");
  const thoughts = blocks.filter((block) => block.kind === "thinking" && block.thinking.trim()).length;
  const failed = tools.filter((block) => block.isError).length;
  const running = tools.some((block) => block.output === undefined);
  const counts = new Map<string, number>();
  for (const tool of tools) counts.set(tool.name, (counts.get(tool.name) ?? 0) + 1);
  const ranked = [...counts.entries()].sort((a, b) => b[1] - a[1]);
  const shownTools = ranked.slice(0, 3).map(([name, count]) => (count > 1 ? `${name} ×${count}` : name));
  if (ranked.length > 3) shownTools.push(`+${ranked.length - 3}`);
  const steps = thoughts + tools.length;
  // Own modifiers, not tool-running/tool-error: those style every status icon
  // beneath them and would paint the successful rows inside the fold red.
  const interrupted = tools.some((block) => block.interrupted);
  const className = running ? "is-running" : failed ? "is-error" : interrupted ? "is-warning" : "is-done";
  const toggle = () => setOpen((value) => !value);
  return (
    <div className={`chat-tool chat-activity-fold ${className}`}>
      <div
        className="chat-tool-header"
        role="button"
        tabIndex={0}
        aria-expanded={open}
        onClick={toggle}
        onKeyDown={(event) => {
          if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            toggle();
          }
        }}
      >
        <span className="tool-status-icon">{running ? <SvgIcon name="spinner" size={11} /> : failed ? <SvgIcon name="error" size={11} /> : interrupted ? <SvgIcon name="warning" size={11} /> : <SvgIcon name="check" size={11} />}</span>
        <span className="chat-activity-fold-steps">{copy.activitySteps(steps, running)}</span>
        <span className="chat-activity-fold-detail">
          {[thoughts ? copy.activityThoughts(thoughts) : "", ...shownTools].filter(Boolean).join(" · ")}
        </span>
        {failed > 0 && <span className="chat-activity-fold-failed">{copy.activityFailed(failed)}</span>}
        <span className="tool-collapse-btn"><SvgIcon name={open ? "chevronDown" : "chevronRight"} size={11} /></span>
      </div>
      {open && <div className="chat-activity-fold-body">{children()}</div>}
    </div>
  );
}

function PermissionCall({
  block,
  onPermissionRespond,
}: {
  block: Extract<ChatBlock, { kind: "permission" }>;
  onPermissionRespond: (promptId: string, allow: boolean) => void;
}) {
  const language = useStore((state) => state.language);
  const [open, setOpen] = useDisclosure(`permission:${block.id}`);
  const pending = !block.status || block.status === "pending";
  const status = block.status === "allowed"
    ? tr(language, "已继续", "Continued", "Continuado")
    : block.status === "skipped"
      ? tr(language, "已跳过", "Skipped", "Omitido")
      : tr(language, "等待中", "Waiting", "Esperando");
  return (
    <div className={`chat-tool chat-permission-card ${pending ? "tool-running" : block.status === "skipped" ? "tool-error" : "tool-done"}`}>
      <div className="chat-tool-header">
        <span className="tool-status-icon">{pending ? <SvgIcon name="pending" size={11} /> : block.status === "skipped" ? <SvgIcon name="warning" size={11} /> : <SvgIcon name="check" size={11} />}</span>
        <span className="tool-status-label">{status}</span>
        <span className="tool-name">{block.toolName}</span>
        <span className="tool-status-label">{block.currentMode}{tr(language, " → ", " to ", " a ")}{block.requiredMode}</span>
      </div>
      <div className="chat-permission-actions">
        <button type="button" disabled={!pending} onClick={() => onPermissionRespond(block.id, true)}>
          {tr(language, "继续", "Continue", "Continuar")}
        </button>
        <button type="button" disabled={!pending} onClick={() => onPermissionRespond(block.id, false)}>
          {tr(language, "跳过", "Skip", "Omitir")}
        </button>
        {block.input && (
          <button type="button" onClick={() => setOpen((value) => !value)}>
            {open ? tr(language, "隐藏输入", "Hide input", "Ocultar entrada") : tr(language, "显示输入", "Show input", "Mostrar entrada")}
          </button>
        )}
      </div>
      {open && block.input && (
        <div className="chat-tool-body">
          <pre className="md-view tool-detail">{block.input}</pre>
        </div>
      )}
    </div>
  );
}

interface QuestionOption {
  label: string;
  description?: string;
}

interface QuestionSpec {
  question: string;
  header?: string;
  options: QuestionOption[];
  multiSelect: boolean;
  allowCustom: boolean;
}

/** Parses an `AskUserQuestion` tool input into a renderable question, or null
 *  if it isn't a well-formed question (the caller falls back to a tool card). */
function parseQuestionSpec(input: string): QuestionSpec | null {
  try {
    const value = JSON.parse(input) as Partial<QuestionSpec>;
    if (!value || typeof value.question !== "string" || !Array.isArray(value.options)) return null;
    const options = value.options.filter(
      (option): option is QuestionOption =>
        Boolean(option) && typeof (option as QuestionOption).label === "string",
    );
    if (options.length === 0) return null;
    return {
      question: value.question,
      header: typeof value.header === "string" && value.header.trim() ? value.header : undefined,
      options,
      multiSelect: value.multiSelect === true,
      // Free-form answers are allowed unless the model explicitly opts out.
      allowCustom: value.allowCustom !== false,
    };
  } catch {
    return null;
  }
}

/**
 * Renders an `AskUserQuestion` tool call as an interactive prompt: option
 * buttons (and, by default, a free-text answer) while the backend tool is
 * blocked waiting; once `output` arrives the user's answer is shown read-only.
 */
function QuestionCall({
  block,
  active,
  onQuestionRespond,
}: {
  block: Extract<ChatBlock, { kind: "tool" }>;
  /** The containing turn is still running; the ready handshake below is the
   * per-question gate that decides whether this card can accept an answer. */
  active: boolean;
  onQuestionRespond: (toolUseId: string, answer: string) => Promise<void>;
}) {
  const language = useStore((state) => state.language);
  const spec = useMemo(() => parseQuestionSpec(block.input), [block.input]);
  const [selected, setSelected] = useState<Set<number>>(() => new Set());
  const [custom, setCustom] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [submitError, setSubmitError] = useState("");
  const submittingRef = useRef(false);

  // Not a usable question — show the raw tool call rather than an empty card.
  if (!spec) return <ToolCall block={block} />;

  const resolved = block.output !== undefined;
  const waitingForBackend = !resolved && block.ready !== true;
  // Interactive only while the turn is still running and waiting on this call;
  // a stopped/finished turn leaves the question unanswerable.
  const interactive = !resolved && active && !waitingForBackend;
  const locked = !interactive || submitting || submittingRef.current || !block.id;
  const send = async (answer: string) => {
    const text = answer.trim();
    if (locked || submittingRef.current || !block.id || !text) return;
    // A state update is not visible until the next render. Latch first so two
    // clicks in the same tick cannot answer this tool call twice.
    submittingRef.current = true;
    setSubmitting(true);
    setSubmitError("");
    try {
      await onQuestionRespond(block.id, text);
    } catch {
      // The backend can reject a stale/dismissed prompt. Never leave the card
      // permanently latched in "Sending…"; the ready handshake will keep a
      // not-yet-registered serial question locked until it can accept answers.
      submittingRef.current = false;
      setSubmitting(false);
      setSubmitError(tr(language, "回答未能提交，请重试。", "The answer could not be submitted. Please try again.", "No se pudo enviar la respuesta. Inténtalo de nuevo."));
    }
  };
  const sendSelection = () => {
    const labels = [...selected].sort((a, b) => a - b).map((i) => spec.options[i].label);
    if (spec.allowCustom && custom.trim()) labels.push(custom.trim());
    void send(labels.join(", "));
  };
  const toggle = (index: number) => {
    if (locked) return;
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(index)) next.delete(index);
      else next.add(index);
      return next;
    });
  };
  const canSubmit = spec.multiSelect ? selected.size > 0 || custom.trim().length > 0 : custom.trim().length > 0;
  const answered = resolved && !block.isError;
  // `ready` is the backend's answer-channel handshake. A later question can
  // become ready before an earlier question's tool-result event reaches the
  // UI, so readiness—not the first unresolved block in the transcript—is the
  // source of truth for whether this card may be answered.
  const pending = !resolved && (interactive || waitingForBackend);
  const statusClass = answered ? "tool-done" : pending ? "tool-running" : "tool-error";
  const statusIcon = answered ? <SvgIcon name="check" size={11} /> : pending ? <SvgIcon name="pending" size={11} /> : <SvgIcon name="warning" size={11} />;
  const statusLabel = answered
    ? tr(language, "已回答", "Answered", "Respondida")
    : interactive
      ? tr(language, "等待你的回答", "Awaiting your answer", "Esperando tu respuesta")
      : waitingForBackend
        ? tr(language, "准备中", "Preparing", "Preparando")
        : tr(language, "未回答", "Unanswered", "Sin respuesta");

  return (
    <div className={`chat-tool chat-question-card ${statusClass}`}>
      <div className="chat-tool-header">
        <span className="tool-status-icon">{statusIcon}</span>
        <span className="tool-status-label">{statusLabel}</span>
        {spec.header && <span className="tool-name">{spec.header}</span>}
      </div>
      <div className="chat-question-body">
        <p className="chat-question-text">{spec.question}</p>
        {resolved ? (
          <div className="chat-question-answer">
            <span className="chat-question-answer-label">{block.isError ? tr(language, "未回答", "Not answered", "Sin responder") : tr(language, "你的回答", "You answered", "Respondiste")}</span>
            <span className="chat-question-answer-value">{block.output}</span>
          </div>
        ) : !interactive ? (
          <p className="chat-question-stale">
            {waitingForBackend
              ? tr(language, "正在准备这个问题…", "Preparing this question…", "Preparando esta pregunta…")
              : tr(language, "这个问题已不再等待回答。", "This question is no longer awaiting an answer.", "Esta pregunta ya no espera respuesta.")}
          </p>
        ) : (
          <>
            <div className={`chat-question-options${spec.multiSelect ? " is-multi" : ""}`}>
              {spec.options.map((option, index) => (
                <button
                  key={index}
                  type="button"
                  className={`chat-question-option${selected.has(index) ? " selected" : ""}`}
                  disabled={locked}
                  onClick={() => {
                    if (spec.multiSelect) toggle(index);
                    else void send(option.label);
                  }}
                >
                  <span className="chat-question-option-label">{option.label}</span>
                  {option.description && (
                    <span className="chat-question-option-desc">{option.description}</span>
                  )}
                </button>
              ))}
            </div>
            {spec.allowCustom && (
              <input
                className="chat-question-custom"
                type="text"
                placeholder={tr(language, "或输入你自己的回答…", "Or type your own answer…", "O escribe tu propia respuesta…")}
                value={custom}
                disabled={locked}
                onChange={(event) => setCustom(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    if (spec.multiSelect) sendSelection();
                    else void send(custom);
                  }
                }}
              />
            )}
            {(spec.multiSelect || spec.allowCustom) && (
              <div className="chat-question-actions">
                <button
                  type="button"
                  disabled={locked || !canSubmit}
                  onClick={spec.multiSelect ? sendSelection : () => void send(custom)}
                >
                  {submitting ? tr(language, "提交中…", "Sending…", "Enviando…") : tr(language, "提交", "Submit", "Enviar")}
                </button>
              </div>
            )}
            {submitError && <p className="chat-question-stale">{submitError}</p>}
          </>
        )}
      </div>
    </div>
  );
}

const PLUGIN_APPROVAL_COPY = {
  cn: {
    title: { enable: "启用插件", upgrade: "升级插件", remove: "移除插件" },
    approve: { enable: "批准并启用", upgrade: "批准升级", remove: "移除" },
    reject: { enable: "拒绝", upgrade: "拒绝", remove: "保留" },
    waiting: "等待你的决定",
    preparing: "准备中",
    stale: "这个请求已不再等待你的决定。",
    sending: "提交中…",
    approved: { enable: "已批准，下一回合起可用", upgrade: "已批准，下一回合起用新版本", remove: "已移除，下一回合起不再运行" },
    rejected: { enable: "你拒绝了启用", upgrade: "你拒绝了升级，旧版本照常运行", remove: "你选择了保留" },
    failed: "没有完成",
    skills: "Skill",
    panels: "侧栏面板",
    rubrics: "审查细则",
    rubricsNote: "独立 Reviewer 每次审查都会检查这些条目，Executor 看不到它们",
    commands: "会在这台电脑上运行的命令",
    envKeys: "环境变量（只列名称）",
    envValues: "值改了的环境变量（只列名称）",
    requires: "依赖的官方插件（关闭时它不运行）",
    upgradeFrom: (version: string) => `从 ${version} 升级`,
    executionUnchanged: "运行的命令和环境变量都没有变化",
    added: "新增",
    removedItems: "去掉",
    digest: "摘要",
    nothing: "这个插件不提供 Skill、面板或命令。",
    submitFailed: "没有提交成功，请重试。",
  },
  en: {
    title: { enable: "Enable plugin", upgrade: "Upgrade plugin", remove: "Remove plugin" },
    approve: { enable: "Approve and enable", upgrade: "Approve upgrade", remove: "Remove" },
    reject: { enable: "Decline", upgrade: "Decline", remove: "Keep" },
    waiting: "Waiting for your decision",
    preparing: "Preparing",
    stale: "This request is no longer waiting for your decision.",
    sending: "Sending…",
    approved: { enable: "Approved; available from the next turn", upgrade: "Approved; the new version runs from the next turn", remove: "Removed; it stops from the next turn" },
    rejected: { enable: "You declined to enable it", upgrade: "You declined; the current version keeps running", remove: "You kept it" },
    failed: "Not completed",
    skills: "Skills",
    panels: "Sidebar panels",
    rubrics: "Review rubrics",
    rubricsNote: "The independent Reviewer checks these on every review; the Executor never sees them",
    commands: "Commands this computer will run",
    envKeys: "Environment variables (names only)",
    envValues: "Environment variables whose value changed (names only)",
    requires: "Official plugins it needs (it does not run while one is off)",
    upgradeFrom: (version: string) => `Upgrade from ${version}`,
    executionUnchanged: "No command or environment variable changes",
    added: "Added",
    removedItems: "Removed",
    digest: "Digest",
    nothing: "This plugin contributes no skills, panels or commands.",
    submitFailed: "That did not go through. Please try again.",
  },
  es: {
    title: { enable: "Activar plugin", upgrade: "Actualizar plugin", remove: "Quitar plugin" },
    approve: { enable: "Aprobar y activar", upgrade: "Aprobar actualización", remove: "Quitar" },
    reject: { enable: "Rechazar", upgrade: "Rechazar", remove: "Conservar" },
    waiting: "Esperando tu decisión",
    preparing: "Preparando",
    stale: "Esta solicitud ya no espera tu decisión.",
    sending: "Enviando…",
    approved: { enable: "Aprobado; disponible desde el próximo turno", upgrade: "Aprobado; la nueva versión se ejecuta desde el próximo turno", remove: "Quitado; deja de ejecutarse desde el próximo turno" },
    rejected: { enable: "Rechazaste activarlo", upgrade: "Rechazaste la actualización; la versión actual sigue ejecutándose", remove: "Lo conservaste" },
    failed: "No se completó",
    skills: "Skills",
    panels: "Paneles laterales",
    rubrics: "Rúbricas de revisión",
    rubricsNote: "El Revisor independiente las comprueba en cada revisión; el Ejecutor nunca las ve",
    commands: "Comandos que ejecutará este equipo",
    envKeys: "Variables de entorno (solo nombres)",
    envValues: "Variables de entorno cuyo valor cambió (solo nombres)",
    requires: "Plugins oficiales que necesita (no se ejecuta mientras alguno esté desactivado)",
    upgradeFrom: (version: string) => `Actualizar desde ${version}`,
    executionUnchanged: "Sin cambios en comandos ni variables de entorno",
    added: "Añadido",
    removedItems: "Quitado",
    digest: "Resumen",
    nothing: "Este plugin no aporta skills, paneles ni comandos.",
    submitFailed: "No se pudo enviar. Inténtalo de nuevo.",
  },
} as const satisfies Record<Language, unknown>;

/** The decision a finished `PluginManager` call reports, from its JSON result. */
function pluginApprovalApplication(output: string | undefined): string | null {
  if (!output) return null;
  try {
    const value = JSON.parse(output) as { application?: unknown };
    return typeof value.application === "string" ? value.application : null;
  } catch {
    return null;
  }
}

/**
 * A `PluginManager` call waiting on the user: the package exactly as the
 * backend will apply it (commands, environment key names, the diff on an
 * upgrade) and the only buttons that can let it run. The click goes straight
 * to `chat_plugin_approval_respond`, which accepts this window only and only
 * for the digest shown here.
 */
function PluginApprovalCall({
  block,
  active,
}: {
  block: ChatToolBlock & { pluginApproval: PluginApprovalCard };
  active: boolean;
}) {
  const language = useStore((state) => state.language);
  const projectPath = useStore((state) => state.currentProject?.path);
  const copy = PLUGIN_APPROVAL_COPY[language];
  const card = block.pluginApproval;
  const [submitting, setSubmitting] = useState(false);
  const [submitError, setSubmitError] = useState("");
  const submittingRef = useRef(false);

  const resolved = block.output !== undefined;
  const waitingForBackend = !resolved && block.ready !== true;
  const interactive = !resolved && active && !waitingForBackend && Boolean(block.id);
  const locked = !interactive || submitting;
  const application = resolved && !block.isError ? pluginApprovalApplication(block.output) : null;
  const approved = application === "next-turn";
  const respond = async (approve: boolean) => {
    if (locked || submittingRef.current || !block.id) return;
    submittingRef.current = true;
    setSubmitting(true);
    setSubmitError("");
    try {
      await chatPluginApprovalRespond(block.id, card.digest, approve);
    } catch (error) {
      // An approval that could not be applied also ends the tool call, which
      // then shows the reason; a rejected answer leaves the card open.
      submittingRef.current = false;
      setSubmitting(false);
      setSubmitError(error ? String(error) : copy.submitFailed);
    }
  };

  const statusClass = approved ? "tool-done" : !resolved && (interactive || waitingForBackend) ? "tool-running" : resolved && application === "rejected" ? "tool-done" : "tool-error";
  const statusIcon = approved || application === "rejected"
    ? <SvgIcon name="check" size={11} />
    : !resolved && (interactive || waitingForBackend)
      ? <SvgIcon name="pending" size={11} />
      : <SvgIcon name="warning" size={11} />;
  const statusLabel = resolved
    ? approved
      ? copy.approved[card.kind]
      : application === "rejected"
        ? copy.rejected[card.kind]
        : copy.failed
    : interactive
      ? copy.waiting
      : waitingForBackend
        ? copy.preparing
        : copy.failed;
  const { skills, uiPanels, mcpServers } = card.capabilities;
  const diff = card.kind === "upgrade" ? card.diff : null;
  const listChange = (label: string, change: { added: string[]; removed: string[] } | undefined) =>
    change && (change.added.length > 0 || change.removed.length > 0) ? (
      <div className="chat-plugin-approval-change">
        <span className="chat-plugin-approval-label">{label}</span>
        {change.added.map((item) => <code key={`+${item}`}>+ {item}</code>)}
        {change.removed.map((item) => <code key={`-${item}`}>− {item}</code>)}
      </div>
    ) : null;

  return (
    <div className={`chat-tool chat-plugin-approval-card ${statusClass}`} data-kind={card.kind}>
      <div className="chat-tool-header">
        <span className="tool-status-icon">{statusIcon}</span>
        <span className="tool-status-label">{statusLabel}</span>
        <span className="tool-name">{copy.title[card.kind]}</span>
      </div>
      <div className="chat-plugin-approval-body">
        <p className="chat-plugin-approval-name">
          <strong>{card.name}</strong> <span>{card.version}</span>
          {card.kind === "upgrade" && card.currentVersion && (
            <span className="chat-plugin-approval-muted"> · {copy.upgradeFrom(card.currentVersion)}</span>
          )}
        </p>
        {card.description && <p className="chat-plugin-approval-muted">{card.description}</p>}
        {diff ? (
          card.executionUnchanged ? (
            <p className="chat-plugin-approval-muted">{copy.executionUnchanged}</p>
          ) : (
            <>
              {listChange(copy.commands, diff.commands)}
              {listChange(copy.envKeys, diff.envKeys)}
              {/* Same name, new value: a different address or flag the server runs with. */}
              {(() => {
                const changed = [...new Set((diff.mcpServers ?? []).flatMap((server) => server.envChanged.map((key) => `${key} (${server.name})`)))];
                return changed.length > 0 && <div className="chat-plugin-approval-change">
                  <span className="chat-plugin-approval-label">{copy.envValues}</span>
                  {changed.map((item) => <code key={item}>~ {item}</code>)}
                </div>;
              })()}
              {(diff.mcpServers ?? []).map((server) => <CapabilityChanges key={server.name} server={server.name} changes={server.capabilities} language={language} />)}
            </>
          )
        ) : null}
        {diff ? (
          <>
            {listChange(copy.skills, diff.skills)}
            {listChange(copy.panels, diff.uiPanels)}
            {listChange(copy.rubrics, diff.reviewRubrics)}
          </>
        ) : card.kind !== "remove" && (
          skills.length === 0 && uiPanels.length === 0 && mcpServers.length === 0 && !(card.capabilities.reviewRubrics?.length) ? (
            <p className="chat-plugin-approval-muted">{copy.nothing}</p>
          ) : (
            <dl className="chat-plugin-approval-capabilities">
              {skills.length > 0 && <><dt>{copy.skills}</dt><dd>{skills.join(", ")}</dd></>}
              {uiPanels.length > 0 && <><dt>{copy.panels}</dt><dd>{panelCapabilityNotes(uiPanels, language, card.name).join(", ")}</dd></>}
              {(card.capabilities.reviewRubrics?.length ?? 0) > 0 && (
                <>
                  <dt>{copy.rubrics}</dt>
                  <dd>
                    {card.capabilities.reviewRubrics!.map((rubric) => `${uiText(rubric.title, language)} (${rubric.criteria})`).join(", ")}
                    <span className="chat-plugin-approval-muted"> · {copy.rubricsNote}</span>
                  </dd>
                </>
              )}
              {mcpServers.length > 0 && (
                <>
                  <dt>{copy.commands}</dt>
                  <dd>{mcpServers.map((server) => <code key={server.name}>{[server.command, ...server.args].join(" ")}</code>)}</dd>
                </>
              )}
              {mcpServers.some((server) => server.envKeys.length > 0) && (
                <>
                  <dt>{copy.envKeys}</dt>
                  <dd>{mcpServers.flatMap((server) => server.envKeys).join(", ")}</dd>
                </>
              )}
              {mcpServers.length > 0 && (
                <>
                  {/* Each server's declared needs, with how far this computer enforces each. */}
                  <dt>{tr(language, "能做什么", "What it may do", "Lo que puede hacer")}</dt>
                  <dd>
                    {mcpServers.map((server) => <div key={server.name} className="chat-plugin-approval-server">
                      <strong>{server.name}</strong>
                      <ServerCapabilities capability={server.capability} launch={server.launch} enforcement={card.capabilities.enforcement} language={language} />
                    </div>)}
                    <SkillScriptsNote scripts={card.capabilities.skillScripts} language={language} />
                    {card.capabilities.enforcement && <EnforcementLegend declared language={language} />}
                  </dd>
                </>
              )}
              {(card.capabilities.requires?.length ?? 0) > 0 && (
                <>
                  <dt>{copy.requires}</dt>
                  <dd>{card.capabilities.requires!.map((id) => officialPluginName(id, language)).join(", ")}</dd>
                </>
              )}
            </dl>
          )
        )}
        {/* Try the new pages and read every changed file while the decision is open. */}
        {card.kind === "upgrade" && !resolved && projectPath && (
          <PluginUpgradeReview card={card} projectPath={projectPath} language={language} />
        )}
        <p className="chat-plugin-approval-muted chat-plugin-approval-digest" title={card.digest}>
          {copy.digest} {card.digest.slice(0, 19)}
        </p>
        {resolved ? (
          block.isError && block.output ? <p className="chat-question-stale">{block.output}</p> : null
        ) : interactive ? (
          <div className="chat-permission-actions chat-plugin-approval-actions">
            <button type="button" className="is-primary" disabled={locked} onClick={() => void respond(true)}>
              {submitting ? copy.sending : copy.approve[card.kind]}
            </button>
            <button type="button" disabled={locked} onClick={() => void respond(false)}>
              {copy.reject[card.kind]}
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

const hasPluginApproval = (block: ChatBlock): block is ChatToolBlock & { pluginApproval: PluginApprovalCard } =>
  block.kind === "tool" && block.name === "PluginManager" && block.pluginApproval !== undefined;

interface TurnImagePreviewPlan {
  tools: Map<ChatToolBlock, ToolImagePreviews>;
  markdown: Map<number, ImagePreviewScope>;
}

function imagePreviewsForTurn(turn: ChatTurn, projectPath: string | null): TurnImagePreviewPlan {
  const plan: TurnImagePreviewPlan = { tools: new Map(), markdown: new Map() };
  if (turn.role !== "assistant") return plan;
  const seen = new Set<string>();
  for (let index = 0; index < turn.blocks.length; index += 1) {
    const block = turn.blocks[index];
    if (block.kind === "text" || block.kind === "thinking") {
      const start = index;
      let text = block.kind === "text" ? block.text : "";
      while (index + 1 < turn.blocks.length) {
        const next = turn.blocks[index + 1];
        if (next.kind !== "text" && next.kind !== "thinking") break;
        if (next.kind === "text") text += next.text;
        index += 1;
      }
      plan.markdown.set(start, { precedingKeys: new Set(seen), projectPath });
      markdownImageSources(text).forEach((source) => seen.add(imagePreviewKey(source, projectPath)));
    } else if (block.kind === "tool" && block.name !== "TodoWrite" && block.name !== "AskUserQuestion") {
      const previews: ToolImagePreviews = { paths: [], references: [] };
      const toolKeys = new Set<string>();
      for (const path of imagePathsFromTool(block, diffFromTool(block))) {
        const key = imagePreviewKey(path, projectPath);
        if (toolKeys.has(key)) continue;
        toolKeys.add(key);
        (seen.has(key) ? previews.references : previews.paths).push(path);
        seen.add(key);
      }
      plan.tools.set(block, previews);
    }
  }
  return plan;
}

function renderSingleBlock(
  block: ChatBlock,
  index: number,
  turn: ChatTurn,
  evidenceSources: MarkdownEvidenceSource[],
  imagePreviews: TurnImagePreviewPlan,
  onPermissionRespond: (promptId: string, allow: boolean) => void,
  onQuestionRespond: (toolUseId: string, answer: string) => Promise<void>,
  onOpenIndependentReview: () => void,
) {
  if (block.kind === "text") {
    if (!block.text) return null;
    return turn.role === "assistant" ? (
      <MarkdownContent
        key={index}
        text={block.text}
        evidenceSources={evidenceSources}
        imagePreviewScope={imagePreviews.markdown.get(index)}
        streaming={Boolean(turn.streaming && index === turn.blocks.length - 1)}
      />
    ) : (
      <UserMessageText
        key={userMessageDisclosureKey(turn.id, index)}
        text={block.text}
        disclosureKey={userMessageDisclosureKey(turn.id, index)}
      />
    );
  }
  if (block.kind === "thinking") {
    return block.thinking ? (
      <ThinkBlock
        key={index}
        content={block.thinking}
        streaming={Boolean(turn.streaming && index === turn.blocks.length - 1)}
      />
    ) : null;
  }
  if (block.kind === "notice") {
    if (block.retry) {
      return (
        <RetryNotice
          key={index}
          retry={block.retry}
          active={Boolean(turn.streaming) && index === turn.blocks.length - 1}
        />
      );
    }
    return block.message ? (
      <div key={index} className="chat-context-notice">
        <SvgIcon name="pending" size={14} className="chat-context-notice-icon" />
        <span className="chat-context-notice-message">{block.message}</span>
      </div>
    ) : null;
  }
  if (block.kind === "review") {
    return <IndependentReviewBadge key={index} block={block} onOpen={onOpenIndependentReview} />;
  }
  if (block.kind === "permission") {
    return <PermissionCall key={block.id} block={block} onPermissionRespond={onPermissionRespond} />;
  }
  // TodoWrite plans are surfaced by the floating workflow box, not inline.
  if (block.kind === "tool" && block.name === "TodoWrite") return null;
  if (hasPluginApproval(block)) {
    return <PluginApprovalCall key={block.id ?? index} block={block} active={Boolean(turn.streaming)} />;
  }
  if (hasScheduleApproval(block)) {
    return <ScheduleApprovalCall key={block.id ?? index} block={block} active={Boolean(turn.streaming)} />;
  }
  if (hasClusterApproval(block)) {
    return <ClusterApprovalCall key={block.id ?? index} block={block} active={Boolean(turn.streaming)} />;
  }
  if (hasJobApproval(block)) {
    return <JobApprovalCall key={block.id ?? index} block={block} active={Boolean(turn.streaming)} />;
  }
  if (block.kind === "tool" && block.name === "AskUserQuestion") {
    return (
      <QuestionCall
        key={block.id ?? index}
        block={block}
        active={Boolean(turn.streaming)}
        onQuestionRespond={onQuestionRespond}
      />
    );
  }
  return <ToolCall key={block.id ?? index} block={block} imagePreviews={imagePreviews.tools.get(block)} />;
}

function renderAssistantTextRun(
  blocks: ChatBlock[],
  start: number,
  end: number,
  turn: ChatTurn,
  latestThinkingIndex: number,
  evidenceSources: MarkdownEvidenceSource[],
  imagePreviewScope?: ImagePreviewScope,
) {
  const text = blocks
    .filter((block): block is Extract<ChatBlock, { kind: "text" }> => block.kind === "text")
    .map((block) => block.text)
    .join("");
  const thinking = blocks
    .filter((block): block is Extract<ChatBlock, { kind: "thinking" }> => block.kind === "thinking")
    .map((block) => block.thinking.trim())
    .filter(Boolean)
    .join("\n\n");
  const last = blocks[blocks.length - 1];
  const isTailRun = end === turn.blocks.length;
  return (
    <Fragment key={`assistant-text-run-${start}`}>
      {thinking && (
        <ThinkBlock
          content={thinking}
          streaming={Boolean(turn.streaming && isTailRun && last?.kind === "thinking")}
          revealWhileTurnStreaming={Boolean(
            turn.streaming && latestThinkingIndex >= start && latestThinkingIndex < end
          )}
        />
      )}
      {text.trim() && (
        <MarkdownContent
          text={text}
          evidenceSources={evidenceSources}
          imagePreviewScope={imagePreviewScope}
          streaming={Boolean(turn.streaming && isTailRun && last?.kind === "text")}
        />
      )}
    </Fragment>
  );
}

/**
 * Renders a turn's blocks, collapsing runs of ≥2 consecutive calls to the same
 * tool into a single {@link ToolGroup}. Other blocks render individually.
 */
const INSPECTION_TOOLS = new Set(["read_file", "grep_search", "glob_search", "list_dir"]);
/** Fewer steps than this read fine as plain rows; folding them only adds a click. */
const ACTIVITY_FOLD_MIN_STEPS = 3;

function renderBlocks(
  turn: ChatTurn,
  imagePreviews: TurnImagePreviewPlan,
  onPermissionRespond: (promptId: string, allow: boolean) => void,
  onQuestionRespond: (toolUseId: string, answer: string) => Promise<void>,
  onOpenIndependentReview: () => void,
  compactTools: boolean,
) {
  const blocks = turn.blocks;
  const evidenceSources = blocks
    .filter((block): block is ChatToolBlock => block.kind === "tool")
    .flatMap(evidenceSourcesFromTool);
  let latestThinkingIndex = -1;
  for (let index = blocks.length - 1; index >= 0; index -= 1) {
    if (blocks[index].kind === "thinking") {
      latestThinkingIndex = index;
      break;
    }
  }
  // Text and reasoning that arrive interleaved render as one merged run, so
  // they fold or stay as a unit: a run holding any answer text stays visible.
  const unitEnd = (start: number): number => {
    const kind = blocks[start].kind;
    if (kind !== "text" && kind !== "thinking") return start + 1;
    let end = start + 1;
    while (end < blocks.length && (blocks[end].kind === "text" || blocks[end].kind === "thinking")) end += 1;
    return end;
  };
  // What can hide inside an activity fold: reasoning and tool calls that need
  // nothing from the reader. Anything the user must answer or look at
  // (approvals, questions, permissions, images, sub-agents, answer text,
  // notices, review state) stays on the transcript and ends the fold.
  // Typeset keeps its own quieter inspection summary, which deliberately leaves
  // failures and live calls on the transcript; the fold is the main Chat's.
  const unitFoldable = (start: number, end: number): boolean => {
    if (turn.role !== "assistant" || compactTools) return false;
    const block = blocks[start];
    if (block.kind === "text" || block.kind === "thinking") {
      return blocks.slice(start, end).every((item) => item.kind !== "text" || !item.text.trim());
    }
    if (block.kind !== "tool") return false;
    if (hasPluginApproval(block) || hasScheduleApproval(block) || hasJobApproval(block) || hasClusterApproval(block)) return false;
    if (block.name === "AskUserQuestion" || isAgentSpawn(block)) return false;
    // A call still running (e.g. one of several parallel calls) is live progress.
    if (turn.streaming && block.output === undefined) return false;
    const previews = imagePreviews.tools.get(block);
    return !previews?.paths.length && !previews?.references.length;
  };
  const isStep = (block: ChatBlock): boolean =>
    (block.kind === "thinking" && Boolean(block.thinking.trim()))
    || (block.kind === "tool" && block.name !== "TodoWrite");
  // Find the folds first, then render everything else in one pass per gap, so
  // only a real fold splits a run (a same-tool group must not break just
  // because one of its calls cannot fold).
  const folds: Array<[number, number]> = [];
  let i = 0;
  while (i < blocks.length) {
    let j = i;
    const units: number[] = [];
    while (j < blocks.length) {
      const end = unitEnd(j);
      if (!unitFoldable(j, end)) break;
      units.push(j);
      j = end;
    }
    if (j === i) {
      i = unitEnd(i);
      continue;
    }
    // While the turn is still working on this stretch, its newest unit stays
    // on the transcript below the fold so live progress remains visible.
    let foldEnd = j;
    if (turn.streaming && j === blocks.length) {
      foldEnd = i;
      for (let u = units.length - 1; u >= 0; u -= 1) {
        const end = u + 1 < units.length ? units[u + 1] : j;
        if (blocks.slice(units[u], end).some(isStep)) {
          foldEnd = units[u];
          break;
        }
      }
    }
    if (blocks.slice(i, foldEnd).filter(isStep).length >= ACTIVITY_FOLD_MIN_STEPS) folds.push([i, foldEnd]);
    i = j;
  }
  const out: ReactNode[] = [];
  let cursor = 0;
  for (const [start, end] of folds) {
    out.push(...renderRange(cursor, start));
    out.push(
      <ActivityFold key={`activity-${start}`} disclosureKey={`activity:${turn.id}:${start}`} blocks={blocks.slice(start, end)}>
        {() => renderRange(start, end)}
      </ActivityFold>,
    );
    cursor = end;
  }
  out.push(...renderRange(cursor, blocks.length));
  return out;

  function renderRange(from: number, to: number): ReactNode[] {
  const out: ReactNode[] = [];
  // Multiple AskUserQuestion calls can land in one turn. Each card is gated
  // independently by the backend `ready` handshake because a later card may
  // be registered before an earlier card's result event is rendered.
  let i = from;
  while (i < to) {
    const block = blocks[i];
    // Keep writes, errors, pending calls and image output on their own surface.
    // Only routine successful inspection calls share the quieter disclosure.
    if (compactTools && block.kind === "tool" && INSPECTION_TOOLS.has(block.name)) {
      const canCompact = (candidate: ChatBlock): candidate is ChatToolBlock => {
        if (candidate.kind !== "tool" || !INSPECTION_TOOLS.has(candidate.name)
          || candidate.output === undefined || candidate.isError || guardRefusalFromTool(candidate)) return false;
        const previews = imagePreviews.tools.get(candidate);
        return !previews?.paths.length && !previews?.references.length;
      };
      let j = i;
      while (j < to && canCompact(blocks[j])) j += 1;
      if (j - i > 1) {
        const run = blocks.slice(i, j) as ChatToolBlock[];
        out.push(<ToolGroup key={block.id ?? `inspection-${i}`} blocks={run} compact
          imagePreviews={run.map(() => NO_TOOL_IMAGE_PREVIEWS)} />);
        i = j;
        continue;
      }
    }
    if (block.kind === "tool" && isAgentSpawn(block)) {
      let j = i + 1;
      while (j < to && isAgentSpawn(blocks[j])) j += 1;
      const run = blocks.slice(i, j) as Extract<ChatBlock, { kind: "tool" }>[];
      out.push(<AgentSpawnNotice key={block.id ?? `agents-${i}`} blocks={run}
        fallbacks={run.map(tool => <ToolCall key={tool.id ?? run.indexOf(tool)} block={tool} imagePreviews={imagePreviews.tools.get(tool)} />)} />);
      i = j;
      continue;
    }
    if (turn.role === "assistant" && (block.kind === "text" || block.kind === "thinking")) {
      let j = i + 1;
      while (j < to && (blocks[j].kind === "text" || blocks[j].kind === "thinking")) {
        j += 1;
      }
      out.push(renderAssistantTextRun(
        blocks.slice(i, j),
        i,
        j,
        turn,
        latestThinkingIndex,
        evidenceSources,
        imagePreviews.markdown.get(i),
      ));
      i = j;
      continue;
    }
    // AskUserQuestion is interactive and rendered individually, never collapsed.
    if (
      block.kind === "tool"
      && !(compactTools && INSPECTION_TOOLS.has(block.name))
      && !hasPluginApproval(block)
      && !hasScheduleApproval(block)
      && !hasJobApproval(block)
      && !hasClusterApproval(block)
      && block.name !== "TodoWrite"
      && block.name !== "AskUserQuestion"
      && block.name !== "ProjectEvidenceSearch"
      && block.name !== "WebSearch"
    ) {
      let j = i + 1;
      while (j < to) {
        const next = blocks[j];
        if (next.kind !== "tool" || next.name !== block.name || hasPluginApproval(next) || hasScheduleApproval(next) || hasJobApproval(next) || hasClusterApproval(next)) break;
        j += 1;
      }
      if (j - i > 1) {
        const run = blocks.slice(i, j) as Extract<ChatBlock, { kind: "tool" }>[];
        out.push(<ToolGroup key={block.id ?? `group-${i}`} blocks={run}
          imagePreviews={run.map((tool) => imagePreviews.tools.get(tool) ?? NO_TOOL_IMAGE_PREVIEWS)} />);
        i = j;
        continue;
      }
    }
    out.push(renderSingleBlock(
      block,
      i,
      turn,
      evidenceSources,
      imagePreviews,
      onPermissionRespond,
      onQuestionRespond,
      onOpenIndependentReview,
    ));
    i += 1;
  }
  return out;
  }
}

function hasRenderableContent(turn: ChatTurn): boolean {
  return turn.blocks.some((block) => {
    if (block.kind === "text") return Boolean(block.text.trim());
    if (block.kind === "thinking") return Boolean(block.thinking.trim());
    return true;
  });
}

function renderAttachment(attachment: NonNullable<ChatTurn["attachments"]>[number], imageLabel: string, fileLabel: string) {
  if (attachment.kind === "image" && (attachment.preview || attachment.path)) {
    const src = attachment.preview ?? attachment.path!;
    return (
      <ChatImagePreview
        key={attachment.id}
        src={src}
        alt={attachment.name}
        title={attachment.name}
        openPath={attachment.path}
        mimeType={attachment.mimeType}
        className="chat-user-image"
      />
    );
  }
  return (
    <span key={attachment.id} className="chat-message-attachment-badge">
      {attachment.kind === "image" ? imageLabel : fileLabel}: {attachment.name}
    </span>
  );
}

interface Props {
  turn: ChatTurn;
  canRetry: boolean;
  onEdit: (turn: ChatTurn) => void;
  onRetry: (turn: ChatTurn) => void;
  onContinue: () => void;
  onQuote?: (text: string) => void;
  onPermissionRespond?: (promptId: string, allow: boolean) => void;
  onQuestionRespond?: (toolUseId: string, answer: string) => Promise<void>;
  onOpenIndependentReview?: () => void;
}

function isEditableContextTarget(node: HTMLElement | null): boolean {
  if (!node) return false;
  return Boolean(node.closest("input, textarea, select, [contenteditable=''], [contenteditable='true']"));
}

function isFileOrImageContextTarget(target: HTMLElement | null, boundary: HTMLElement): boolean {
  if (!target) return false;
  if (target.closest("[data-image-path]")) return true;
  const semanticTarget = target.closest("a, code") as HTMLElement | null;
  if (semanticTarget && detectFilePath(semanticTarget)) return true;
  let current: HTMLElement | null = target;
  while (current) {
    if (detectFilePath(current)) return true;
    if (current === boundary) break;
    current = current.parentElement;
  }
  return false;
}

function selectedTextWithin(boundary: HTMLElement): string {
  const selection = window.getSelection?.();
  if (!selection || selection.isCollapsed) return "";
  const selected = selection.toString().trim();
  if (!selected) return "";
  const anchor = selection.anchorNode;
  const focus = selection.focusNode;
  if (anchor && boundary.contains(anchor) && focus && boundary.contains(focus)) {
    return selected;
  }
  return "";
}

function ChatMessage({
  turn,
  canRetry,
  onEdit,
  onRetry,
  onContinue,
  onQuote,
  onPermissionRespond = () => undefined,
  onQuestionRespond = async () => undefined,
  onOpenIndependentReview = () => undefined,
}: Props) {
  const language = useStore((state) => state.language);
  const projectPath = useStore((state) => state.currentProject?.path ?? null);
  const imagePreviews = useMemo(() => imagePreviewsForTurn(turn, projectPath), [turn.blocks, turn.role, projectPath]);
  const copy = CHAT_COPY[language];
  const compactTools = useStore((state) => state.tab === "typeset");
  const text = textFromTurn(turn);
  const hasContent = hasRenderableContent(turn);
  const [messageMenu, setMessageMenu] = useState<{ x: number; y: number; selection: string } | null>(null);
  const [markerExpanded, setMarkerExpanded] = useState(false);
  const blockNodes = renderBlocks(
    turn,
    imagePreviews,
    onPermissionRespond,
    onQuestionRespond,
    onOpenIndependentReview,
    compactTools,
  );
  // The app, not the user, started this turn: show it as a marker.
  if (turn.role === "user" && turn.origin) {
    const longAsk = turn.origin === "plugin-ask" && text.length > 600;
    const shown = longAsk && !markerExpanded ? `${text.slice(0, 600)}…` : text;
    return (
      <article className="chat-turn chat-system-marker" role="note" data-origin={turn.origin}>
        <SvgIcon name={turn.origin === "plugin-ask" ? "box" : "sparkle"} size={13} />
        {turn.origin === "plugin-ask" && turn.originPlugin && <strong className="chat-system-marker-source">{pluginAskSource(turn.originPlugin.panelTitle, language)}</strong>}
        <span>{shown}</span>
        {longAsk && (
          <button
            type="button"
            className="chat-system-marker-toggle"
            onClick={() => setMarkerExpanded((value) => !value)}
          >
            {markerExpanded ? tr(language, "收起", "Show less", "Mostrar menos") : tr(language, "展开完整内容", "Show full prompt", "Mostrar completo")}
          </button>
        )}
      </article>
    );
  }
  const canEditTurn = turn.role === "user" && !turn.readOnly && !turn.streaming;
  const paused = Boolean(turn.outcome && turn.outcome !== "completed");
  const canRetryTurn = turn.role === "assistant" && (canRetry || Boolean(turn.error)) && !turn.streaming && !paused;
  const canContinueTurn = turn.role === "assistant" && !turn.streaming && (Boolean(turn.stopped) || paused);

  const handleMessageContextMenu = (event: ReactMouseEvent<HTMLElement>) => {
    if (event.defaultPrevented) return;
    const target = event.target as HTMLElement | null;
    if (isEditableContextTarget(target)) return;
    // Let FilePathMenu on the parent Chat surface handle file paths and images.
    if (isFileOrImageContextTarget(target, event.currentTarget)) return;
    const selection = selectedTextWithin(event.currentTarget);
    if (!selection && !text && !canEditTurn && !canRetryTurn && !canContinueTurn) return;
    event.preventDefault();
    event.stopPropagation();
    setMessageMenu({ x: event.clientX, y: event.clientY, selection });
  };

  const menuItems: ContextMenuEntry[] = [];
  if (messageMenu) {
    if (messageMenu.selection) {
      menuItems.push({
        id: "copy-selection",
        label: tr(language, "复制选中内容", "Copy selection", "Copiar selección"),
        onSelect: () => { void navigator.clipboard.writeText(messageMenu.selection).catch(() => undefined); },
      });
      if (onQuote) {
        menuItems.push({
          id: "quote-selection",
          label: tr(language, "引用选中内容", "Quote selection", "Citar selección"),
          onSelect: () => onQuote(messageMenu.selection),
        });
      }
      if (text) menuItems.push({ kind: "divider", id: "div-selection" });
    }
    if (text) {
      menuItems.push({
        id: "copy-message",
        label: tr(language, "复制消息", "Copy message", "Copiar mensaje"),
        onSelect: () => { void navigator.clipboard.writeText(text).catch(() => undefined); },
      });
      if (onQuote) {
        menuItems.push({
          id: "quote-message",
          label: tr(language, "引用回复", "Quote reply", "Citar respuesta"),
          onSelect: () => onQuote(text),
        });
      }
    }
    if (canEditTurn || canRetryTurn || canContinueTurn) {
      if (menuItems.length > 0) menuItems.push({ kind: "divider", id: "div-actions" });
      if (canEditTurn) {
        menuItems.push({
          id: "edit",
          label: copy.editAndResend,
          onSelect: () => onEdit(turn),
        });
      }
      if (canRetryTurn) {
        menuItems.push({
          id: "retry",
          label: copy.retry,
          onSelect: () => onRetry(turn),
        });
      }
      if (canContinueTurn) {
        menuItems.push({
          id: "continue",
          label: copy.continue,
          onSelect: () => onContinue(),
        });
      }
    }
  }

  return (
    <article
      className={`chat-turn chat-${turn.role}${turn.error ? " chat-turn-error" : ""}`}
      onContextMenu={handleMessageContextMenu}
    >
      {turn.role === "user" && turn.attachments && turn.attachments.length > 0 && (
        <div className="chat-message-attachments">
          {turn.attachments.map((attachment) => renderAttachment(attachment, copy.image, copy.file))}
        </div>
      )}
      {blockNodes}
      {!turn.streaming && !turn.error && !turn.stopped && !hasContent && turn.role === "assistant" && (
        <div className="chat-empty-response">{copy.emptyResponse}</div>
      )}
      {!turn.streaming && !turn.error && turn.stopped && turn.role === "assistant" && (
        <div className="chat-stopped-card">
          <strong>{copy.responseStopped}</strong>
          <span>{copy.stoppedByUser}</span>
        </div>
      )}
      {turn.streaming && <span className="chat-inline-cursor" aria-hidden="true" />}
      {turn.streaming && turn.role === "assistant" && <ModelWaitIndicator turn={turn} />}
      {turn.error && (
        <div className="chat-error-card">
          <strong>{copy.responseFailed}</strong>
          <span>{turn.error}</span>
          <button onClick={() => onRetry(turn)}>{copy.retry}</button>
        </div>
      )}
      <div className="chat-message-actions">
        {text && <CopyButton text={text} />}
        {canEditTurn && <button onClick={() => onEdit(turn)}>{copy.editAndResend}</button>}
        {canRetryTurn && !turn.error && <button onClick={() => onRetry(turn)}>{copy.retry}</button>}
        {canContinueTurn && <button onClick={onContinue}>{copy.continue}</button>}
      </div>
      {messageMenu && menuItems.length > 0 && (
        <ContextMenu
          x={messageMenu.x}
          y={messageMenu.y}
          label={tr(language, "消息选项", "Message options", "Opciones del mensaje")}
          items={menuItems}
          onClose={() => setMessageMenu(null)}
        />
      )}
    </article>
  );
}

export default memo(ChatMessage);
