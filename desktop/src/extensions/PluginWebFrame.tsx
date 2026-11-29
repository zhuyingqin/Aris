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
import { useEffect, useRef, useState } from "react";
import { openExternalUrl } from "../api/tauri";
import { pluginsWebProbe, type ActiveUiPanel } from "../api/plugins";
import { hasNativeBackend } from "../api/transport";
import { tr } from "../language";
import type { Language } from "../store";
import { SvgIcon } from "../SvgIcon";
import { uiText } from "./useChatPluginPanels";
import "./PluginWebFrame.css";

export const WEB_PANEL_SANDBOX = "allow-scripts allow-same-origin allow-forms allow-popups allow-popups-to-escape-sandbox allow-modals allow-downloads";

/** Reload and open-in-browser for a web panel. Many public sites refuse to be
 *  embedded, and the frame cannot tell; the browser is always one click away. */
export function PluginWebControls({ url, language, onReload }: { url: string; language: Language; onReload: () => void }) {
  const host = (() => { try { return new URL(url).host; } catch { return url; } })();
  return <span className="plugin-web-controls">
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
  const [state, setState] = useState<"checking" | "up" | "down">(local ? "checking" : "up");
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

export default function PluginWebFrame({ panel, language, reloadKey = 0 }: { panel: ActiveUiPanel; language: Language; reloadKey?: number }) {
  const site = useLocalSite(panel.web, reloadKey);
  if (!panel.web) return null;
  if (site.state !== "up") {
    const host = (() => { try { return new URL(panel.web).host; } catch { return panel.web; } })();
    return <div className="plugin-web-waiting" role="status">
      {site.state === "checking"
        ? <p>{tr(language, `正在连接 ${host}…`, `Connecting to ${host}…`, `Conectando con ${host}…`)}</p>
        : <>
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

/** The frame plus its reload counter, for hosts that draw the controls. */
export function useWebPanelReload() {
  const [reloadKey, setReloadKey] = useState(0);
  return { reloadKey, reload: () => setReloadKey((value) => value + 1) };
}
