// A draft plugin page drawn for the agent that wrote it: `PluginManager
// preview` with `render: true` opens a window that shows nothing to the user,
// loads this view, waits for the page to settle and takes a screenshot of it.
//
// The page is drawn exactly as the user will see it (the host's header, the
// split beside a site, the sidebar width) from the draft, with the project's
// real data, in memory: nothing is saved and no prompt or task runs. A tool
// the page runs by itself (`auto`) runs from the installed, approved version
// when that version declares it the same way, so a status the page fetches on
// load is in the picture; a click's tools never run.
// What the page ran into (console errors, refused calls) is left on
// `window.__SOMNIQ_PLUGIN_RENDER__` for the backend to read with the picture.
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { pluginsDraftPage, type ActiveUiPanel } from "../api/plugins";
import { isTauri } from "../api/tauri";
import { useStore } from "../store";
import PluginPage from "./PluginPage";
import PluginPageFrame, { type PluginPageReport } from "./PluginPageFrame";
import { uiText } from "./useChatPluginPanels";
import "./PluginPage.css";

export const PLUGIN_RENDER_LABEL_PREFIX = "plugin-render-";
/** Quiet time after the page loaded before it counts as drawn. */
const SETTLE_MS = 1500;
/** The longest a page may take to load before the picture is taken anyway. */
const LOAD_LIMIT_MS = 12000;

interface RenderState { done: boolean; console: string[]; refused: string[]; error?: string; height?: number }
declare global {
  interface Window { __SOMNIQ_PLUGIN_RENDER__?: RenderState; __SOMNIQ_PLUGIN_RENDER_PARAMS__?: Record<string, unknown> }
}

export function isPluginRenderMode(windowLabel?: string): boolean {
  const label = windowLabel ?? (isTauri() ? getCurrentWindow().label : "");
  return label.startsWith(PLUGIN_RENDER_LABEL_PREFIX);
}

export default function PluginRender() {
  // The backend hands the job over before the view loads.
  const params = useMemo(() => {
    const given = window.__SOMNIQ_PLUGIN_RENDER_PARAMS__ ?? {};
    return { get: (key: string) => (typeof given[key] === "string" ? given[key] as string : null) };
  }, []);
  const language = useStore((state) => state.language);
  const projectPath = params.get("project") ?? "";
  const source = params.get("source") ?? "";
  const digest = params.get("digest") ?? "";
  const panelId = params.get("panel") ?? "";
  const draft = useMemo(() => ({ source, digest }), [source, digest]);
  const [found, setFound] = useState<{ panel: ActiveUiPanel; store?: ActiveUiPanel } | null>(null);
  const state = useRef<RenderState>({ done: false, console: [], refused: [] });
  const settle = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  useEffect(() => {
    window.__SOMNIQ_PLUGIN_RENDER__ = state.current;
    const finish = (error?: string) => {
      if (error) state.current.error = error;
      state.current.done = true;
    };
    const limit = setTimeout(() => finish(), LOAD_LIMIT_MS);
    pluginsDraftPage(projectPath, source, digest, panelId).then((draftPage) => {
      // The package's own name: its stored data and approved tools are the real ones.
      const active = (panel: typeof draftPage.panel): ActiveUiPanel => ({ ...panel, pluginName: draftPage.name, packageDigest: digest });
      setFound({ panel: active(draftPage.panel), store: draftPage.store ? active(draftPage.store) : undefined });
    }, (failure) => finish(String(failure)));
    return () => clearTimeout(limit);
  }, [projectPath, source, digest, panelId]);

  // The page has loaded once its frames fire `load`; then it gets a moment
  // for late scripts, fonts and data before it counts as drawn.
  useEffect(() => {
    if (!found) return;
    const frames = () => [...document.querySelectorAll("iframe")];
    const arm = () => {
      clearTimeout(settle.current);
      settle.current = setTimeout(() => {
        state.current.height = document.documentElement.scrollHeight;
        state.current.done = true;
      }, SETTLE_MS);
    };
    const watch = setInterval(() => {
      const shell = frames()[0];
      if (!shell) return;
      clearInterval(watch);
      shell.addEventListener("load", arm, { once: true });
      // A frame that finished before we looked.
      try { if (shell.contentDocument?.readyState === "complete") arm(); } catch { /* not ours to read */ }
    }, 100);
    return () => { clearInterval(watch); clearTimeout(settle.current); };
  }, [found]);

  const onReport = (report: PluginPageReport) => {
    if (report.kind === "console") state.current.console.push(report.text);
    else state.current.refused.push(`${report.method ?? "call"}: ${report.text}`);
  };

  if (!found) return <div className="plugin-render" />;
  const { panel, store } = found;
  const preview = { draft, onReport };
  if (panel.slot === "nav.page") {
    return <div className="plugin-render plugin-render-page">
      <PluginPage panel={panel} store={store} projectPath={projectPath} language={language} onAction={() => undefined} preview={preview} />
    </div>;
  }
  // A sidebar tab or a glance in the project summary: the frame at that width.
  const brief = panel.slot === "chat.brief";
  return <div className={`plugin-render ${brief ? "plugin-render-brief" : "plugin-render-sidebar"}`}>
    <div className="plugin-render-tab">{uiText(panel.title, language)}</div>
    <PluginBox brief={brief}>
      {(onResize) => <PluginPageFrame panel={panel} store={store} projectPath={projectPath} language={language} onAction={() => undefined}
        draft={draft} onReport={onReport} region={brief ? "brief" : "sidebar"} onResize={onResize} />}
    </PluginBox>
  </div>;
}

/** A glance is as tall as its page asks; a sidebar tab fills the window. */
function PluginBox({ brief, children }: { brief: boolean; children: (onResize?: (height: number) => number) => ReactNode }) {
  const [height, setHeight] = useState(120);
  return <div className="plugin-render-box" style={brief ? { height } : undefined}>
    {children(brief ? (asked) => { setHeight(asked); return asked; } : undefined)}
  </div>;
}
