import JournalAdvisor, { type Results } from "../journals/JournalAdvisor";
import { invoke } from "../api/transport";
import { openExternalUrl } from "../api/tauri";
// A plugin panel in the `nav.page` slot: a page of its own, opened from the
// navigation rail. Either the same declared panel the Chat sidebar draws, laid
// out in columns, or (a panel with a `page`) the package's own HTML in a
// sandboxed frame, or (a panel with `web`) a site the host embeds. A panel may
// pair its page or widgets with a site: the host shows both, split by a divider
// the user drags. All of them show project data only: a button, a form or the
// page hands a prompt to Chat, where the work happens as an ordinary turn.
import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from "react";
import type { ActiveUiPanel } from "../api/plugins";
import type { Language } from "../store";
import { tr } from "../language";
import ChatPluginPanel from "./ChatPluginPanel";
import PluginEditButton from "./PluginEditButton";
import PluginPageFrame, { type PluginPageReport } from "./PluginPageFrame";
import PluginWebFrame, { PluginWebControls, useWebPanel } from "./PluginWebFrame";
import { isJournalPanel } from "./pluginPanelNotes";
import PluginPanelIcon from "./PluginPanelIcon";
import { SvgIcon } from "../SvgIcon";
import { uiText, type PluginPageAction } from "./useChatPluginPanels";
import "./PluginPage.css";

/** The share of the page the panel's own page or widgets take beside a site,
 *  until the user moves the divider; above a site, the page's own height
 *  (between SPLIT_CONTENT_MIN px and SPLIT_CONTENT_MAX %) comes first. */
const SPLIT_DEFAULT = 40;
const SPLIT_CONTENT_MIN = 48;
const SPLIT_CONTENT_MAX = 60;
const SPLIT_MIN = 15;
const SPLIT_MAX = 85;
const SPLIT_STEP = 5;

function splitKey(panel: ActiveUiPanel) {
  return `somniq-plugin-split:${panel.pluginName}:${panel.id}`;
}

function clampSplit(value: number) {
  return Math.min(SPLIT_MAX, Math.max(SPLIT_MIN, Math.round(value)));
}

/** The divider the user left, or null when they never moved it. */
function storedSplit(panel: ActiveUiPanel): number | null {
  try {
    const stored = Number(window.localStorage?.getItem(splitKey(panel)));
    return Number.isFinite(stored) && stored > 0 ? clampSplit(stored) : null;
  } catch {
    return null;
  }
}

function collapseKey(panel: ActiveUiPanel) {
  return `somniq-plugin-split-collapsed:${panel.pluginName}:${panel.id}`;
}

function storedCollapsed(panel: ActiveUiPanel) {
  try {
    return window.localStorage?.getItem(collapseKey(panel)) === "1";
  } catch {
    return false;
  }
}

/** A panel whose page or widgets share the page with an embedded site. */
function sharesPageWithWeb(panel: ActiveUiPanel) {
  return Boolean(panel.web) && (Boolean(panel.page) || panel.widgets.length > 0);
}

/** A draft drawn for a preview (nothing saved, nothing run), and what its page ran into. */
export interface PluginPagePreview { draft: { source: string; digest: string }; onReport?: (report: PluginPageReport) => void }

export default function PluginPage({ panel, store, projectPath, language, onAction, preview }: {
  panel: ActiveUiPanel;
  /** The panel named by `dataPanel`, whose widgets the page reads and writes. */
  store?: ActiveUiPanel;
  projectPath: string; language: Language; onAction: (action: PluginPageAction) => void;
  preview?: PluginPagePreview;
}) {
  const title = uiText(panel.title, language);
  const web = useWebPanel(panel, projectPath);
  const edit = <PluginEditButton panel={panel} language={language} onPrompt={(text) => onAction({ type: "prompt", text, send: false })} />;
  if (sharesPageWithWeb(panel)) return <SplitPage key={`${panel.pluginName}:${panel.id}`} panel={panel} store={store} projectPath={projectPath} language={language} onAction={onAction} preview={preview} />;
  // Studio 0.5.2 identifies the manifest-only panel by its legacy web URL.
  // This is not a webview: never navigate there or give a package the session.
  if (isJournalPanel(panel.pluginName, panel)) {
    if (preview) return <p className="plugin-page-frame-status">{tr(language,
      "预览时无法进行付费查询。", "Paid searches are unavailable in previews.", "Las consultas de pago no están disponibles en la vista previa.")}</p>;
    return <div className="plugin-page plugin-page-own" aria-label={title}>
      <JournalAdvisor key={projectPath} language={language} open={openExternalUrl}
        search={input => invoke<Results>("journal_search", { input })} />
    </div>;
  }
  // The host's header stays above a page that draws itself, so the user can
  // always tell which package is on screen, and above an embedded site, so
  // they can always tell which address it is.
  if (panel.web) return <div className="plugin-page plugin-page-own plugin-page-web" aria-label={title}>
    <header className="plugin-page-head">
      <span className="plugin-page-icon" aria-hidden="true"><PluginPanelIcon panel={panel} size={16} /></span>
      <h1>{title}</h1>
      <span className="plugin-page-source" title={panel.pluginName}>{tr(language, "插件网页", "Plugin web page", "Página web del plugin")} · {panel.pluginName}</span>
      <PluginWebControls url={panel.web} language={language} onReload={web.reload} web={web} />
      {edit}
    </header>
    <PluginWebFrame panel={panel} language={language} web={web} />
  </div>;
  if (panel.page) return <div className="plugin-page plugin-page-own" aria-label={title}>
    <header className="plugin-page-head">
      <span className="plugin-page-icon" aria-hidden="true"><PluginPanelIcon panel={panel} size={16} /></span>
      <h1>{title}</h1>
      <span className="plugin-page-source" title={panel.pluginName}>{tr(language, "插件页面", "Plugin page", "Página del plugin")} · {panel.pluginName}</span>
      {edit}
    </header>
    <PluginPageFrame key={`${projectPath}:${panel.pluginName}:${panel.id}:${panel.packageDigest}`} panel={panel} store={store} projectPath={projectPath} language={language} onAction={onAction} draft={preview?.draft} onReport={preview?.onReport} />
  </div>;
  return <div className="plugin-page" aria-label={title}>
    <header className="plugin-page-head">
      <span className="plugin-page-icon" aria-hidden="true"><PluginPanelIcon panel={panel} size={18} /></span>
      <h1>{title}</h1>
      <span className="plugin-page-source" title={panel.pluginName}>{tr(language, "插件页面", "Plugin page", "Página del plugin")} · {panel.pluginName}</span>
      {edit}
    </header>
    <div className="plugin-page-body">
      <PanelWidgets panel={panel} projectPath={projectPath} language={language} onAction={onAction} />
    </div>
  </div>;
}

function PanelWidgets({ panel, projectPath, language, onAction }: {
  panel: ActiveUiPanel; projectPath: string; language: Language; onAction: (action: PluginPageAction) => void;
}) {
  return <ChatPluginPanel
    key={`${projectPath}:${panel.pluginName}:${panel.id}:${panel.packageDigest}`}
    panel={panel} projectPath={projectPath} sessionId="" language={language} agentTodos={[]}
    onPrompt={(text, send) => onAction({ type: "prompt", text, send })}
    onOpenFile={(path) => onAction({ type: "open-file", path })}
  />;
}

/** The panel's page or widgets and its site, in two regions. They stay two
 *  frames: the bridge goes only to the package's page, never to the site. */
function SplitPage({ panel, store, projectPath, language, onAction, preview }: {
  panel: ActiveUiPanel; store?: ActiveUiPanel; projectPath: string; language: Language; onAction: (action: PluginPageAction) => void;
  preview?: PluginPagePreview;
}) {
  const title = uiText(panel.title, language);
  const web = useWebPanel(panel, projectPath);
  const layout = panel.webLayout === "right" ? "right" : "below";
  const key = splitKey(panel);
  // The divider the user chose; until then, above a site, the page's own height.
  const [chosen, setChosen] = useState<number | null>(() => storedSplit(panel));
  const [asked, setAsked] = useState<number | null>(null);
  const [collapsed, setCollapsed] = useState(() => storedCollapsed(panel));
  const [dragging, setDragging] = useState(false);
  const body = useRef<HTMLDivElement>(null);
  const widgets = useRef<HTMLDivElement>(null);
  const split = chosen ?? SPLIT_DEFAULT;
  const setSplit = (next: number | ((current: number) => number)) => {
    setChosen((current) => {
      const value = clampSplit(typeof next === "function" ? next(current ?? SPLIT_DEFAULT) : next);
      try {
        window.localStorage?.setItem(key, String(value));
      } catch {
        // The divider still moves when local storage cannot be written.
      }
      return value;
    });
  };
  const resetSplit = () => {
    try {
      window.localStorage?.removeItem(key);
    } catch {
      // Nothing was stored.
    }
    setChosen(null);
  };
  const toggleCollapsed = () => setCollapsed((current) => {
    try {
      window.localStorage?.setItem(collapseKey(panel), current ? "0" : "1");
    } catch {
      // Folding still works for this visit.
    }
    return !current;
  });
  // Declared widgets above a site are as tall as their content, like a page that asks.
  useEffect(() => {
    const box = widgets.current?.firstElementChild;
    if (panel.page || layout !== "below" || !box || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => setAsked(Math.ceil(box.getBoundingClientRect().height) + 24));
    observer.observe(box);
    return () => observer.disconnect();
  }, [panel.page, layout]);
  const firstRegion = collapsed ? "0px"
    : chosen === null && layout === "below" && asked !== null ? `clamp(${SPLIT_CONTENT_MIN}px, ${asked}px, ${SPLIT_CONTENT_MAX}%)`
    : `${split}%`;
  /** The page asks for its height: it gets it above a site until the user moves the divider. */
  const onPageResize = (height: number) => {
    const given = Math.max(SPLIT_CONTENT_MIN, Math.round(height));
    setAsked(given);
    return given;
  };

  const startDrag = (event: ReactPointerEvent<HTMLDivElement>) => {
    const box = body.current?.getBoundingClientRect();
    if (!box) return;
    event.preventDefault();
    const handle = event.currentTarget;
    const pointerId = event.pointerId;
    handle.setPointerCapture?.(pointerId);
    const onMove = (move: PointerEvent) => {
      const share = layout === "right"
        ? (move.clientX - box.left) / Math.max(1, box.width)
        : (move.clientY - box.top) / Math.max(1, box.height);
      setSplit(clampSplit(share * 100));
    };
    const onUp = () => {
      handle.releasePointerCapture?.(pointerId);
      handle.removeEventListener("pointermove", onMove);
      handle.removeEventListener("pointerup", onUp);
      handle.removeEventListener("pointercancel", onUp);
      setDragging(false);
    };
    // Frames swallow pointer events; while dragging they ignore the pointer.
    setDragging(true);
    handle.addEventListener("pointermove", onMove);
    handle.addEventListener("pointerup", onUp);
    handle.addEventListener("pointercancel", onUp);
  };

  const onKey = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const less = layout === "right" ? "ArrowLeft" : "ArrowUp";
    const more = layout === "right" ? "ArrowRight" : "ArrowDown";
    if (event.key !== less && event.key !== more) return;
    event.preventDefault();
    setSplit((current) => clampSplit(current + (event.key === more ? SPLIT_STEP : -SPLIT_STEP)));
  };

  // The widgets keep their own sidebar drawing; only the site moves out of it.
  const widgetsOnly: ActiveUiPanel = { ...panel, web: undefined, webLayout: undefined };
  return <div className={`plugin-page plugin-page-own plugin-page-split${dragging ? " is-dragging" : ""}`} data-layout={layout} aria-label={title}>
    <header className="plugin-page-head">
      <span className="plugin-page-icon" aria-hidden="true"><PluginPanelIcon panel={panel} size={16} /></span>
      <h1>{title}</h1>
      <span className="plugin-page-source" title={panel.pluginName}>{tr(language, "插件页面", "Plugin page", "Página del plugin")} · {panel.pluginName}</span>
      {panel.web && <PluginWebControls url={panel.web} language={language} onReload={web.reload} web={web} />}
      <button type="button" className="plugin-web-button" onClick={toggleCollapsed} aria-pressed={collapsed}
        title={collapsed ? tr(language, "显示插件区域", "Show the plugin's area", "Mostrar el área del plugin") : tr(language, "收起插件区域，只看网页", "Fold the plugin's area to see only the site", "Plegar el área del plugin y ver solo la web")}>
        <SvgIcon name={collapsed ? "chevronDown" : "chevronUp"} size={13} />
        <span>{collapsed ? tr(language, "显示面板", "Show panel", "Mostrar panel") : tr(language, "收起面板", "Fold panel", "Plegar panel")}</span>
      </button>
      <PluginEditButton panel={panel} language={language} onPrompt={(text) => onAction({ type: "prompt", text, send: false })} />
    </header>
    <div ref={body} className={`plugin-page-split-body${collapsed ? " is-collapsed" : ""}`} style={{ "--plugin-split": firstRegion } as CSSProperties}>
      <section className="plugin-page-split-main" aria-label={title} hidden={collapsed}>
        {panel.page
          ? <PluginPageFrame panel={panel} store={store} projectPath={projectPath} language={language} onAction={onAction} region="split" onResize={layout === "below" ? onPageResize : undefined} draft={preview?.draft} onReport={preview?.onReport} />
          : <div ref={widgets} className="plugin-page-split-widgets"><PanelWidgets panel={widgetsOnly} projectPath={projectPath} language={language} onAction={onAction} /></div>}
      </section>
      <div
        className="plugin-page-split-handle"
        role="separator"
        tabIndex={0}
        aria-orientation={layout === "right" ? "vertical" : "horizontal"}
        aria-valuemin={SPLIT_MIN}
        aria-valuemax={SPLIT_MAX}
        aria-valuenow={split}
        hidden={collapsed}
        aria-label={tr(language, "调整页面与网页的分隔", "Resize the page and the web page", "Ajustar la división entre la página y la web")}
        onPointerDown={startDrag}
        onKeyDown={onKey}
        onDoubleClick={resetSplit}
      />
      <section className="plugin-page-split-web" aria-label={panel.web}>
        <PluginWebFrame panel={panel} language={language} web={web} />
      </section>
    </div>
  </div>;
}
