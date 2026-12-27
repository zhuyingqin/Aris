// A plugin panel that embeds a web page (`web` in ui.json), e.g. a local
// tool's web UI. The host draws the frame and its controls; no package code
// runs here, and the embedded site gets no `somniq` bridge and no plugin data.
//
// The site keeps its own origin (`allow-same-origin` makes it the site's,
// never the app's), so it can use its cookies and storage. The backend
// refuses the app's own origins (`*.localhost`, the dev server); Tauri rejects
// commands from every other origin because no capability names a remote one.
// It cannot navigate the app (no `allow-top-navigation`), and the windows it
// opens go to the system browser (the webview's new-window handler).
//
// A site on this computer (localhost, 127.0.0.1, [::1]) is probed before it is
// framed: while it does not answer, the host shows that, keeps checking, and
// frames the site once it is up, so a local service started after the page
// opened appears by itself instead of the browser's "refused to connect" page.
//
// A panel that declares its `service` gets Start in that waiting view and
// Stop beside the address, both drawn by the host and both running the
// package's declared calls. So a plugin that wraps a local tool's site needs
// no control page of its own: while the service runs, only the site shows.
import { useCallback, useEffect, useRef, useState } from "react";
import { openExternalUrl } from "../api/tauri";
import { pluginsUiRunTool, pluginsWebProbe, type ActiveUiPanel } from "../api/plugins";
import { hasNativeBackend } from "../api/transport";
import { tr } from "../language";
import type { Language } from "../store";
import { SvgIcon } from "../SvgIcon";
import { uiText } from "./useChatPluginPanels";
import "./PluginWebFrame.css";

export const WEB_PANEL_SANDBOX = "allow-scripts allow-same-origin allow-forms allow-popups allow-popups-to-escape-sandbox allow-modals allow-downloads";

/** Reload and open-in-browser for a web panel. Many public sites refuse to be
 *  embedded, and the frame cannot tell; the browser is always one click away.
 *  With a declared service, its state and Stop come first. */
export function PluginWebControls({ url, language, onReload, web }: { url: string; language: Language; onReload: () => void; web?: WebPanel }) {
  const host = (() => { try { return new URL(url).host; } catch { return url; } })();
  const service = web?.service ?? null;
  const state = web?.site.state;
  return <span className="plugin-web-controls">
    {service && state && <span className={`plugin-web-service-state is-${service.busy ? "busy" : state}`} role="status">
      <span className="plugin-web-service-dot" aria-hidden="true" />
      <span>{serviceStateLabel(language, service.busy, state)}</span>
    </span>}
    {service?.canStop && state === "up" && !service.busy && <button type="button" className="plugin-web-button" onClick={() => void service.stop()}
      title={tr(language, "停止这个服务", "Stop this service", "Detener este servicio")}>
      <SvgIcon name="stop" size={12} />
      <span>{tr(language, "停止", "Stop", "Detener")}</span>
    </button>}
    <span className="plugin-web-host" title={url}>{host}</span>
    <button type="button" className="plugin-web-button" onClick={onReload}
      title={tr(language, "重新加载", "Reload", "Recargar")} aria-label={tr(language, "重新加载", "Reload", "Recargar")}>
      <SvgIcon name="refresh" size={13} />
    </button>
    <button type="button" className="plugin-web-button" onClick={() => void openExternalUrl(url).catch(() => undefined)}
      title={tr(language, "在浏览器中打开", "Open in browser", "Abrir en el navegador")}>
      <SvgIcon name="externalLink" size={13} />
      <span>{tr(language, "在浏览器中打开", "Open in browser", "Abrir en el navegador")}</span>
    </button>
  </span>;
}

const LOCAL_SITE = /^https?:\/\/(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/|$)/i;
/** How often a local site is checked while it is down, and while it is up. */
export const WEB_PROBE_DOWN_MS = 3000;
export const WEB_PROBE_UP_MS = 15000;

/** Whether a local site answers: "checking" first, then "up" or "down", re-checked while visible. */
function useLocalSite(url: string | undefined, reloadKey: number) {
  const local = Boolean(url && LOCAL_SITE.test(url) && hasNativeBackend());
  const [state, setState] = useState<SiteState>(local ? "checking" : "up");
  const [loads, setLoads] = useState(0);
  const last = useRef(state);
  useEffect(() => {
    if (!local || !url) { setState("up"); last.current = "up"; return; }
    let live = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const check = async () => {
      if (timer) clearTimeout(timer);
      if (document.visibilityState === "hidden") return;
      // A probe that cannot run says nothing about the site: frame it.
      const up = await pluginsWebProbe(url).catch(() => true);
      if (!live) return;
      // Down, then up: load the site again, it was the browser's error page or nothing.
      if (up && last.current === "down") setLoads((value) => value + 1);
      last.current = up ? "up" : "down";
      setState(last.current);
      timer = setTimeout(() => void check(), up ? WEB_PROBE_UP_MS : WEB_PROBE_DOWN_MS);
    };
    const visible = () => { if (document.visibilityState === "visible") void check(); };
    void check();
    document.addEventListener("visibilitychange", visible);
    return () => {
      live = false;
      if (timer) clearTimeout(timer);
      document.removeEventListener("visibilitychange", visible);
    };
    // `reloadKey`: Reload checks again at once.
  }, [local, url, reloadKey]);
  return { state, loads };
}

type SiteState = "checking" | "up" | "down";
type ServiceAction = "start" | "stop";

function serviceStateLabel(language: Language, busy: ServiceAction | null, state: SiteState): string {
  if (busy === "start") return tr(language, "正在启动", "Starting", "Iniciando");
  if (busy === "stop") return tr(language, "正在停止", "Stopping", "Deteniendo");
  if (state === "up") return tr(language, "运行中", "Running", "En marcha");
  if (state === "down") return tr(language, "未运行", "Not running", "Detenido");
  return tr(language, "检查中", "Checking", "Comprobando");
}

/** Start / Stop of a panel's declared service, run by the host. */
export interface WebService {
  canStop: boolean;
  busy: ServiceAction | null;
  /** Why the last start or stop failed, with what the tool printed. */
  error: { message: string; output: string } | null;
  start: () => Promise<void>;
  stop: () => Promise<void>;
}

/** What a web panel's frame and controls share: the probe, reloads and the service. */
export interface WebPanel {
  reloadKey: number;
  reload: () => void;
  site: { state: SiteState; loads: number };
  service: WebService | null;
}

let serviceRuns = 0;

/** The web region's state, for a host that draws both the frame and its controls. */
export function useWebPanel(panel: ActiveUiPanel, projectPath?: string): WebPanel {
  const [reloadKey, setReloadKey] = useState(0);
  const reload = useCallback(() => setReloadKey((value) => value + 1), []);
  const site = useLocalSite(panel.web, reloadKey);
  const [busy, setBusy] = useState<ServiceAction | null>(null);
  const [error, setError] = useState<WebService["error"]>(null);
  const declared = panel.service ?? null;
  const run = useCallback(async (action: ServiceAction) => {
    if (!projectPath) return;
    setBusy(action);
    setError(null);
    try {
      serviceRuns += 1;
      const outcome = await pluginsUiRunTool(projectPath, panel.pluginName, panel.id, "", `service-${Date.now()}-${serviceRuns}`, { from: "service", action });
      const failed = outcome.results.find((result) => result.isError);
      if (outcome.error || failed) {
        setError({ message: outcome.error ?? failed?.tool ?? action, output: failed?.text ?? "" });
      }
    } catch (caught) {
      setError({ message: String(caught), output: "" });
    } finally {
      setBusy(null);
      // Probe again at once: a started site is framed as soon as it answers.
      reload();
    }
  }, [projectPath, panel.pluginName, panel.id, reload]);
  const service: WebService | null = declared && projectPath ? {
    canStop: Boolean(declared.stop),
    busy,
    error,
    start: () => run("start"),
    stop: () => run("stop"),
  } : null;
  return { reloadKey, reload, site, service };
}

export default function PluginWebFrame({ panel, language, web }: { panel: ActiveUiPanel; language: Language; web: WebPanel }) {
  const { site, service, reloadKey } = web;
  if (!panel.web) return null;
  if (site.state !== "up") {
    const host = (() => { try { return new URL(panel.web).host; } catch { return panel.web; } })();
    const title = uiText(panel.title, language);
    const starting = service?.busy === "start";
    return <div className="plugin-web-waiting" role="status">
      {site.state === "checking"
        ? <p>{tr(language, `正在连接 ${host}…`, `Connecting to ${host}…`, `Conectando con ${host}…`)}</p>
        : service ? <>
          <span className="plugin-web-waiting-mark" aria-hidden="true"><SvgIcon name="desktop" size={20} /></span>
          <p className="plugin-web-waiting-title">{starting
            ? tr(language, `正在启动「${title}」…`, `Starting ${title}…`, `Iniciando ${title}…`)
            : tr(language, `「${title}」没有在运行`, `${title} is not running`, `${title} no está en marcha`)}</p>
          <p>{starting
            ? tr(language, "服务一响应，网页就会在这里打开。", "The site opens here as soon as the service answers.", "La web se abrirá aquí en cuanto el servicio responda.")
            : tr(language, `启动后会在这里打开 ${host}。`, `Start it to open ${host} here.`, `Inícialo para abrir ${host} aquí.`)}</p>
          <button type="button" className="plugin-web-start" disabled={service.busy !== null} onClick={() => void service.start()}>
            <SvgIcon name={starting ? "spinner" : "play"} size={14} />
            {starting ? tr(language, "正在启动", "Starting", "Iniciando") : tr(language, "启动", "Start", "Iniciar")}
          </button>
          {service.error && <div className="plugin-web-service-error" role="alert">
            <p>{tr(language, "没有成功。", "That did not work.", "No ha funcionado.")} {!service.error.output.trim() && service.error.message}</p>
            {service.error.output.trim() && <details>
              <summary>{tr(language, "查看工具输出", "Show the tool's output", "Ver la salida de la herramienta")}</summary>
              <pre>{service.error.output.trim()}</pre>
            </details>}
          </div>}
        </> : <>
          <p className="plugin-web-waiting-title">{tr(language, `${host} 没有响应`, `${host} is not answering`, `${host} no responde`)}</p>
          <p>{tr(language, "本机上的这个服务可能还没启动。它一启动，网页会自动在这里打开。", "The service on this computer may not be running yet. The site opens here as soon as it answers.", "Puede que el servicio de este equipo aún no esté en marcha. La web se abrirá aquí en cuanto responda.")}</p>
        </>}
    </div>;
  }
  return <iframe
    key={`${panel.web}#${reloadKey}#${site.loads}`}
    className="plugin-page-frame plugin-web-frame"
    src={panel.web}
    title={uiText(panel.title, language)}
    sandbox={WEB_PANEL_SANDBOX}
    referrerPolicy="no-referrer"
    allow="clipboard-read; clipboard-write; fullscreen"
  />;
}

