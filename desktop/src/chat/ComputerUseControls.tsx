// Computer-use mode in Chat: the composer toggle, the in-chat banner, the
// window-access card, and the hook that keeps them in sync with the backend.
// The always-on-top pill on every monitor and the frame around the window
// being read are separate windows (control-indicator.html).
import { useCallback, useEffect, useState } from "react";

import {
  chatComputerUseGet,
  chatComputerUseSet,
  computerAccessPending,
  computerAccessRespond,
  computerControlStatus,
  computerControlStop,
  isTauri,
} from "../api/tauri";
import { controlTitle, formatElapsed, type ControlStatus } from "../computerControl/indicatorCopy";
import { tr, type Language } from "../language";
import { SvgIcon } from "../SvgIcon";
import "./ComputerUse.css";

/** One window offered on the access card. Mirrors the helper's `list_windows`. */
export interface AccessWindow {
  hwnd: number;
  pid: number;
  exe: string;
  title: string | null;
  tier: "read_only" | "requires_grant" | string;
  tierReason: string;
  minimized: boolean;
}

/** Mirrors the `computer-access-request` payload. */
export interface ComputerAccessRequest {
  sessionId: string;
  toolUseId: string;
  reason: string;
  intent?: "observe" | "control" | "website";
  website?: {
    origin: string; name: string; project: string;
    preview: { browse: true } | { title: string } | { rows: Array<{ number: string; title: string; status: string; updated: string }> };
  };
  /** Model and endpoint the window's content will be sent to. */
  model: string;
  windows: AccessWindow[];
  hiddenByPolicy?: number;
}

export interface ComputerUseState {
  enabled: boolean;
  busy: boolean;
  /** This session currently has a turn running in computer-use mode. */
  controlling: boolean;
  controlSinceMs: number | null;
  /** Title of the window this session may read right now. */
  observingTitle: string | null;
  pendingAccess: ComputerAccessRequest | null;
  change: (enabled: boolean) => Promise<void>;
  stop: () => Promise<void>;
  respondAccess: (toolUseId: string, hwnd: number | null) => Promise<void>;
}

/** Tool use ids are model-generated: a request is named by its session too. */
function sameRequest(a: { sessionId: string; toolUseId: string }, b: { sessionId: string; toolUseId: string }): boolean {
  return a.sessionId === b.sessionId && a.toolUseId === b.toolUseId;
}

async function subscribe<T>(event: string, handler: (payload: T) => void): Promise<() => void> {
  const { listen } = await import("@tauri-apps/api/event");
  return listen<T>(event, (message) => handler(message.payload));
}

export function useComputerUse(
  sessionId: string,
  onError: (message: string) => void,
): ComputerUseState {
  const [enabled, setEnabled] = useState(false);
  const [busy, setBusy] = useState(false);
  const [control, setControl] = useState<ControlStatus | null>(null);
  const [requests, setRequests] = useState<ComputerAccessRequest[]>([]);

  useEffect(() => {
    if (!isTauri()) {
      setEnabled(false);
      return;
    }
    let live = true;
    chatComputerUseGet(sessionId)
      .then((value) => {
        if (live) setEnabled(value);
      })
      .catch(() => {
        if (live) setEnabled(false);
      });
    // A card sent while this chat was not on screen is still waiting.
    computerAccessPending(sessionId)
      .then((pending) => {
        if (!live) return;
        setRequests((current) => [
          ...current.filter((request) => request.sessionId !== sessionId),
          ...pending,
        ]);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [sessionId]);

  useEffect(() => {
    if (!isTauri()) return;
    let live = true;
    const stops: Array<() => void> = [];
    const keep = (stop: () => void) => {
      if (live) stops.push(stop);
      else stop();
    };
    computerControlStatus()
      .then((status) => {
        if (live) setControl(status);
      })
      .catch(() => undefined);
    // Without these events the UI only misses live updates; the fetches
    // above still show the current state.
    subscribe<ControlStatus>("computer-control-changed", setControl).then(keep).catch(() => undefined);
    subscribe<ComputerAccessRequest>("computer-access-request", (request) =>
      setRequests((current) => [...current.filter((item) => !sameRequest(item, request)), request]),
    ).then(keep).catch(() => undefined);
    subscribe<{ sessionId: string; toolUseId: string }>("computer-access-resolved", (resolved) =>
      setRequests((current) => current.filter((item) => !sameRequest(item, resolved))),
    ).then(keep).catch(() => undefined);
    return () => {
      live = false;
      stops.forEach((stop) => stop());
    };
  }, []);

  const change = useCallback(
    async (next: boolean) => {
      if (!isTauri()) {
        setEnabled(next);
        return;
      }
      setBusy(true);
      try {
        setEnabled(await chatComputerUseSet(sessionId, next));
      } catch (error) {
        onError(String(error));
      } finally {
        setBusy(false);
      }
    },
    [onError, sessionId],
  );

  const stop = useCallback(async () => {
    if (!isTauri()) return;
    try {
      await computerControlStop();
    } catch (error) {
      onError(String(error));
    }
  }, [onError]);

  // The card on screen is always this session's (`pendingAccess` below).
  const respondAccess = useCallback(
    async (toolUseId: string, hwnd: number | null) => {
      setRequests((current) => current.filter((item) => !sameRequest(item, { sessionId, toolUseId })));
      if (!isTauri()) return;
      try {
        await computerAccessRespond(sessionId, toolUseId, hwnd);
      } catch (error) {
        onError(String(error));
      }
    },
    [onError, sessionId],
  );

  const controlling = Boolean(control?.active && control.sessionIds.includes(sessionId));
  const observing = control?.observing && control.observing.sessionId === sessionId ? control.observing : null;
  return {
    enabled,
    busy,
    controlling,
    controlSinceMs: controlling ? control?.sinceMs ?? null : null,
    observingTitle: observing?.title ?? null,
    pendingAccess: requests.find((request) => request.sessionId === sessionId) ?? null,
    change,
    stop,
    respondAccess,
  };
}

export function ComputerUsePill({
  language,
  enabled,
  disabled,
  onChange,
  compact = false,
}: {
  language: Language;
  enabled: boolean;
  disabled: boolean;
  onChange: (enabled: boolean) => void;
  /** Icon only: the composer shows the label only while the mode is on. */
  compact?: boolean;
}) {
  const label = tr(language, "电脑操作", "Computer use", "Uso del ordenador");
  return (
    <button
      type="button"
      className={`chat-pill chat-computer-use-pill${enabled ? " is-on" : ""}${compact ? " is-compact" : ""}`}
      aria-label={label}
      aria-pressed={enabled}
      disabled={disabled}
      onClick={() => onChange(!enabled)}
      title={tr(language,
        `${enabled ? "电脑操作模式已开启" : "开启电脑操作模式"}：默认只读，经确认后可操作支持的桌面窗口。网站请在「设置 → 账号与授权」允许自主浏览，日常浏览器、终端和 IDE 仍只读。Shell、代码执行、MCP、插件和项目 hooks 已停用。`,
        `${enabled ? "Computer use is on" : "Turn on computer use"}: read-only by default. Approve control of a supported app, or allow site browsing in Settings → Accounts & access. Regular browsers, terminals and IDEs stay view-only. Shell, code execution, MCP, plugins and project hooks are disabled in this mode.`,
        `${enabled ? "Uso del ordenador activado" : "Activar uso del ordenador"}: solo lectura por defecto. Autoriza una aplicación compatible o permite la navegación en Ajustes → Cuentas y acceso. Los navegadores habituales, terminales e IDE son de solo lectura. Se desactivan el shell, la ejecución de código, MCP, los complementos y los hooks del proyecto.`)}
    >
      <SvgIcon name="desktop" size={13} />
      {!compact && <span>{label}</span>}
    </button>
  );
}

/**
 * One-line strip shown only while a computer-use turn of this chat is running.
 * When the mode is merely on, the red composer pill is the indicator and its
 * tooltip carries the explanation, so nothing sits above the composer.
 */
export function ComputerUseBanner({
  language,
  controlSinceMs,
  observingTitle = null,
  onStop,
}: {
  language: Language;
  controlSinceMs: number | null;
  observingTitle?: string | null;
  onStop: () => void;
}) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  const title = controlTitle(language, observingTitle);
  return (
    <div className="chat-computer-use-banner" role="status">
      <span className="chat-computer-use-dot" aria-hidden="true" />
      <span className="chat-computer-use-title" title={title}>{title}</span>
      {controlSinceMs ? <span className="chat-computer-use-elapsed">{formatElapsed(now - controlSinceMs)}</span> : null}
      <button type="button" className="chat-computer-use-stop" onClick={onStop}>
        {tr(language, "停止", "Stop", "Detener")}
      </button>
    </div>
  );
}

function tierLabel(language: Language, tier: string): string | null {
  return tier === "read_only"
    ? tr(language, "浏览器/终端/IDE：本来就只能看", "Browser / terminal / IDE: view only", "Navegador / terminal / IDE: solo ver")
    : null;
}

export function ComputerAccessCard({
  language,
  request,
  onRespond,
}: {
  language: Language;
  request: ComputerAccessRequest;
  onRespond: (toolUseId: string, hwnd: number | null) => void;
}) {
  const [selected, setSelected] = useState<number | null>(null);
  useEffect(() => setSelected(null), [request.toolUseId]);
  if (request.intent === "website" && request.website) {
    const { origin, name, project, preview } = request.website;
    if ("browse" in preview) {
      const title = tr(language, "允许本轮自主浏览？", "Allow browsing for this turn?", "¿Permitir navegar durante este turno?");
      return <div className="chat-computer-access-card" role="dialog" aria-label={title}>
        <div className="chat-computer-access-head"><SvgIcon name="desktop" size={15} /><strong>{title}</strong></div>
        <p className="chat-site-source"><bdi>{origin}</bdi> · <bdi>{name}</bdi> · <bdi>{project}</bdi></p>
        <p className="chat-computer-access-note">{tr(language,
          `允许 Agent 在此站点点击链接、搜索、滚动和切换页面。可见文字会发送给 ${request.model} 并进入对话历史，搜索词会发给该网站。最多 60 步或 10 分钟，随时可以停止。下载 PDF 需要另行确认。`,
          `Allow following links, searching, scrolling and switching pages on this site. Visible text goes to ${request.model} and chat history; queries go to the site. Up to 60 steps or 10 minutes. Stop anytime. PDF imports require separate approval.`,
          `Permite seguir enlaces, buscar, desplazarse y cambiar páginas en este sitio. El texto visible va a ${request.model} y al historial; las búsquedas al sitio. Hasta 60 pasos o 10 minutos. Puedes parar en cualquier momento. Los PDF requieren confirmación.`)}</p>
        <div className="chat-computer-access-actions">
          <button type="button" className="chat-computer-access-deny" onClick={() => onRespond(request.toolUseId, null)}>{tr(language,"拒绝","Refuse","Rechazar")}</button>
          <button type="button" className="chat-computer-access-allow" onClick={() => onRespond(request.toolUseId, 1)}>{tr(language,"允许本轮浏览","Allow this turn","Permitir este turno")}</button>
        </div>
      </div>;
    }
    const pdf = "title" in preview;
    const heading = pdf
      ? tr(language, "将这篇 PDF 导入文献库？", "Import this PDF into the library?", "¿Importar este PDF en la biblioteca?")
      : tr(language, "将以下投稿状态发送给模型？", "Share these submissions with the model?", "¿Compartir estos envíos con el modelo?");
    return <div className="chat-computer-access-card" role="dialog" aria-label={heading}>
      <div className="chat-computer-access-head"><SvgIcon name="desktop" size={15} /><strong>{heading}</strong></div>
      <p className="chat-site-source"><bdi>{origin}</bdi> · <bdi>{name}</bdi> · <bdi>{project}</bdi></p>
      <div className="chat-site-preview">
        {pdf ? <bdi>{preview.title}</bdi> : preview.rows.map((row, index) => <div key={index}>
          <bdi>{[row.number, row.title].filter(Boolean).join(" · ")}</bdi><br />
          <strong><bdi>{row.status}</bdi></strong> <bdi>{row.updated}</bdi>
        </div>)}
      </div>
      <p className="chat-computer-access-note">{pdf
        ? tr(language, `请核对登录身份与下载权限。仅从此站点下载一次，核对标题后保存在上述项目。${request.model} 仅收到操作结果，不接收 PDF。`, `Check the account and download rights. Download once from this site, verify the title and save to this project. ${request.model} receives only a receipt, not the PDF.`, `Comprueba la cuenta y el permiso. Se descargará una vez, se verificará el título y se guardará en el proyecto. ${request.model} solo recibe el resultado, no el PDF.`)
        : tr(language, `请核对登录身份和网页内容。以上字段会进入对话历史，发送给 ${request.model}，并可能用于对话压缩。不发送截图。`, `Check the account and site data. These fields enter chat history, go to ${request.model} and may be summarized. No screenshot.`, `Comprueba la cuenta y los datos. Estos campos se guardan en el chat, se envían a ${request.model} y pueden resumirse. Sin capturas.`)}</p>
      <div className="chat-computer-access-actions">
        <button type="button" className="chat-computer-access-deny" onClick={() => onRespond(request.toolUseId, null)}>{tr(language, "拒绝", "Refuse", "Rechazar")}</button>
        <button type="button" className="chat-computer-access-allow" onClick={() => onRespond(request.toolUseId, 1)}>{pdf
          ? tr(language, "确认并导入一次", "Import once", "Importar una vez")
          : tr(language, "仅发送这次预览", "Share this preview once", "Compartir una vez")}</button>
      </div>
    </div>;
  }
  return (
    <div className="chat-computer-access-card" role="dialog" aria-label={tr(language, "查看窗口的请求", "Request to view a window", "Solicitud para ver una ventana")}>
      <div className="chat-computer-access-head">
        <SvgIcon name="desktop" size={15} />
        <strong>{request.intent === "control"
          ? tr(language, "SomniQ 想获得一个窗口的操作权限", "SomniQ wants permission to operate one window", "SomniQ quiere permiso para operar una ventana")
          : tr(language, "SomniQ 想查看你电脑上的一个窗口", "SomniQ wants to view one window on your computer", "SomniQ quiere ver una ventana de tu ordenador")}</strong>
      </div>
      <p className="chat-computer-access-reason">
        <span>{tr(language, "理由：", "Reason: ", "Motivo: ")}</span>{request.reason}
      </p>
      <p className="chat-computer-access-note">
        {tr(
          language,
          request.intent === "control"
            ? `操作授权：SomniQ 只能对所选的非浏览器/终端/IDE 窗口执行低风险控件动作（点击、滚动、选择、展开或收起、切换、填写非密码文本），不能使用真实鼠标键盘；本轮结束后失效。窗口内容会发送给 ${request.model}；原文不会交给审查模型或插件页面，也不会写入项目记忆。窗口列表只给你看。`
            : `只读：能读取所选窗口的控件文字和截图，不能点击或输入；本轮结束后失效。这些内容会发送给 ${request.model}；对话过长需要压缩时，也会交给同一服务的摘要模型。窗口原文不会交给审查模型或插件页面，也不会写入项目记忆。窗口列表只给你看，模型看不到。`,
          request.intent === "control"
            ? `Control approval: SomniQ may send only low-risk control-tree actions (click, scroll, select, expand/collapse, toggle, non-password text entry) to the selected non-browser/non-terminal/non-IDE window; it never uses the real mouse or keyboard. Access ends with this turn. Window content is sent to ${request.model}; raw content is not given to the reviewer or plugin pages and is not saved to project memory. Only you see this list.`
            : `Read-only: it can read the chosen window's controls and take screenshots, never click or type; access ends with this turn. That content is sent to ${request.model}, and to the same service's summary model if the conversation has to be compacted. The raw window content is not given to the reviewer model or plugin pages, and is not saved to project memory. Only you see this list.`,
          request.intent === "control"
            ? `Permiso de control: SomniQ solo puede enviar acciones de bajo riesgo (clic, desplazamiento, selección, expandir/contraer, alternar, texto sin contraseñas) a la ventana seleccionada que no sea navegador, terminal o IDE; nunca usa el ratón o teclado real. El acceso termina con este turno. El contenido se envía a ${request.model}; no se entrega al revisor ni a las páginas de complementos y no se guarda en la memoria. Solo tú ves la lista.`
            : `Solo lectura: puede leer los controles de la ventana elegida y capturarla, nunca hacer clic ni escribir; el acceso termina con este turno. Ese contenido se envía a ${request.model}, y al modelo de resumen del mismo servicio si hay que compactar la conversación. El contenido original de la ventana no se entrega al modelo revisor ni a las páginas de complementos, ni se guarda en la memoria del proyecto. Solo tú ves esta lista.`,
        )}
      </p>
      <ul className="chat-computer-access-list">
        {request.windows.map((window) => {
          const label = tierLabel(language, window.tier);
          const unavailableForControl = request.intent === "control" && window.tier === "read_only";
          return (
            <li key={window.hwnd}>
              <label className={`${selected === window.hwnd ? "is-selected" : ""}${unavailableForControl ? " is-disabled" : ""}`}>
                <input
                  type="radio"
                  name={`computer-access-${request.toolUseId}`}
                  checked={selected === window.hwnd}
                  disabled={unavailableForControl}
                  onChange={() => setSelected(window.hwnd)}
                />
                <span className="chat-computer-access-title">{window.title || tr(language, "（无标题）", "(untitled)", "(sin título)")}</span>
                <span className="chat-computer-access-exe">{window.exe}</span>
                {window.minimized && <span className="chat-computer-access-tag">{tr(language, "已最小化", "Minimized", "Minimizada")}</span>}
                {label && <span className="chat-computer-access-tag">{label}</span>}
                {unavailableForControl && <span className="chat-computer-access-tag">{tr(language, "此应用不能操作", "View only", "Solo lectura")}</span>}
              </label>
            </li>
          );
        })}
      </ul>
      {request.hiddenByPolicy ? (
        <p className="chat-computer-access-hidden">
          {tr(
            language,
            `另有 ${request.hiddenByPolicy} 个窗口不能被查看，已隐藏（SomniQ 自身、系统与凭据界面、密码管理器、聊天邮件、远程桌面与虚拟机、其他 AI 客户端、以管理员身份运行的程序）。`,
            `${request.hiddenByPolicy} more windows cannot be viewed and are hidden (SomniQ itself, system and credential screens, password managers, chat and mail, remote desktops and virtual machines, other AI clients, programs running as administrator).`,
            `Otras ${request.hiddenByPolicy} ventanas no se pueden ver y están ocultas (SomniQ, pantallas del sistema y credenciales, gestores de contraseñas, chat y correo, escritorios remotos y máquinas virtuales, otros clientes de IA, programas ejecutados como administrador).`,
          )}
        </p>
      ) : null}
      <div className="chat-computer-access-actions">
        <button type="button" className="chat-computer-access-deny" onClick={() => onRespond(request.toolUseId, null)}>
          {tr(language, "拒绝", "Refuse", "Rechazar")}
        </button>
        <button
          type="button"
          className="chat-computer-access-allow"
          disabled={selected === null}
          onClick={() => selected !== null && onRespond(request.toolUseId, selected)}
        >
          {request.intent === "control"
            ? tr(language, "允许操作所选窗口", "Allow operating this window", "Permitir operar esta ventana")
            : tr(language, "允许查看所选窗口", "Allow viewing this window", "Permitir ver esta ventana")}
        </button>
      </div>
    </div>
  );
}
