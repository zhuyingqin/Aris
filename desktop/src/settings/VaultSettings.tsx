import { useEffect, useState } from "react";
import { chatUiSessionsList, isTauri, mailFolders } from "../api/tauri";
import { vaultManage, type VaultChange, type VaultView } from "../api/vault";
import type { ChatSession } from "../chat/types";
import type { MailFolder } from "../types";
import { useStore, type Language } from "../store";
import { SettingRow, SettingsFeedback, SettingsSection } from "./SettingsPrimitives";
import "./VaultSettings.css";

const primary = "sp-btn sp-btn-primary";
const secondary = "sp-btn sp-btn-secondary";
const translate = (language: Language) => (cn: string, en: string, es: string) => ({ cn, en, es })[language];
const stamp = (seconds: number) => new Date(seconds * 1000).toLocaleString();

type Target = { id: string; label: string; mail: boolean };
type Save = (change: VaultChange) => Promise<boolean>;

function GrantForm({ target, sessions, save, close, busy }: {
  target: Target; sessions: ChatSession[]; save: Save; close: () => void; busy: boolean;
}) {
  const project = useStore(s => s.currentProject);
  const t = translate(useStore(s => s.language));
  const [session, setSession] = useState("");
  const [folder, setFolder] = useState("");
  const [folders, setFolders] = useState<MailFolder[]>([]);
  const [failed, setFailed] = useState(false);
  const [body, setBody] = useState(false);
  const [browse, setBrowse] = useState(false);
  const [hours, setHours] = useState(1);
  useEffect(() => {
    if (!target.mail) return;
    let live = true;
    mailFolders(target.id).then(rows => {
      if (live) { setFolders(rows); setFailed(!rows.length); }
    }).catch(() => { if (live) setFailed(true); });
    return () => { live = false; };
  }, [target.mail, target.id]);
  return <form className="vault-form" onSubmit={async e => {
    e.preventDefault();
    if (!project || !session || (target.mail && !folder)) return;
    if (await save({ kind: "grant", project: project.id, session, account: target.id, hours, folder, body, ...(target.mail ? {} : { browse }) })) close();
  }}>
    <strong>{target.label} · {project?.name}</strong>
    <p>{t("从下一轮开始，所选对话在授权期间只使用账号工具。请选择专用的本地对话，不要绑定共享会话。", "Starting next turn, this chat uses account tools only while authorized. Choose a dedicated, private local chat.", "Desde el próximo turno, el chat solo usará herramientas de cuentas mientras tenga permiso. Elige un chat local privado.")}</p>
    {!sessions.length && <p>{t("请先在当前项目创建一个普通对话，返回后刷新。", "Create a local chat in this project, then refresh.", "Crea un chat local en el proyecto y actualiza.")}</p>}
    <div className="vault-fields">
      <label>{t("授权对话", "Chat", "Chat")}<select required value={session} onChange={e => setSession(e.target.value)}>
        <option value="">{t("选择对话", "Choose a chat", "Elegir chat")}</option>
        {sessions.map(s => <option key={s.id} value={s.id}>{s.title} · {s.id.slice(-6)}</option>)}
      </select></label>
      {target.mail && <label>{t("邮件文件夹", "Mail folder", "Carpeta")}<select required value={folder} onChange={e => setFolder(e.target.value)}>
        <option value="">{t("选择文件夹", "Choose a folder", "Elegir carpeta")}</option>
        {folders.map(f => <option key={f.id} value={f.id}>{f.name}</option>)}
      </select></label>}
      <label>{t("有效期", "Duration", "Duración")}<select value={hours} onChange={e => setHours(Number(e.target.value))}>
        {[1,24,168,720].map(h => <option key={h} value={h}>{h === 1 ? t("1 小时", "1 hour", "1 hora") : `${h / 24} ${t("天", "day(s)", "día(s)")}`}</option>)}
      </select></label>
    </div>
    {failed && <p role="alert">{t("无法加载文件夹，请检查邮箱连接。", "Could not load folders. Check the mail connection.", "No se pudieron cargar las carpetas. Revisa la conexión.")}</p>}
    {target.mail ? <>
      <label className="vault-check"><input type="checkbox" checked={body} onChange={e => setBody(e.target.checked)} />{t("同时允许读取纯文本正文", "Also allow plain-text message bodies", "Permitir también el texto de los mensajes")}</label>
      <p>{t("发件人、标题、日期及获准的正文会进入对话历史，并发送给当前模型。不能发信、修改邮件或读取附件。", "Sender, subject, date and permitted text go to chat history and the current model. No sending, edits or attachments.", "El remitente, asunto, fecha y texto autorizado se envían al modelo y al historial. Sin envíos, cambios ni adjuntos.")}</p>
    </> : <>
      <label className="vault-check"><input type="checkbox" checked={browse} onChange={e => setBrowse(e.target.checked)} />{t("允许自主浏览", "Allow autonomous browsing", "Permitir navegación autónoma")}</label>
      <p>{browse ? t("在指定对话开启「电脑操作」。每轮确认一次后，Agent 可在此站内查看页面、点击链接、搜索和翻页。可见文本将发送给当前模型并进入对话历史。下载 PDF 仍需单独确认，登录和敏感操作由你接管。", "Enable Computer use in this chat. One approval per turn allows reading, following links, searching and paging on this site. Visible text goes to the model and chat history. PDF import requires confirmation. Sign in and handle sensitive steps yourself.", "Activa Uso del ordenador en este chat. Una aprobación por turno permite leer, buscar y seguir enlaces en el sitio. El texto visible se envía al modelo y al historial. Confirma los PDF y realiza tú el acceso y los pasos sensibles.") : t("默认只能打开网站，不能读取或操作页面。", "Open only by default. No page access.", "Por defecto solo se abre el sitio, sin acceder al contenido.")}</p>
    </>}
    <div className="vault-actions"><button type="button" className={secondary} disabled={busy} onClick={close}>{t("取消", "Cancel", "Cancelar")}</button>
      <button className={primary} disabled={busy || !session || (target.mail && !folder)}>{t("确认授权", "Confirm access", "Confirmar permiso")}</button></div>
  </form>;
}

export function VaultSettings({ onMail }: { onMail: () => void }) {
  const language = useStore(s => s.language);
  const t = translate(language);
  const project = useStore(s => s.currentProject);
  const hideMail = useStore(s => s.hideMail);
  const [data, setData] = useState<VaultView>();
  const [sessions, setSessions] = useState<ChatSession[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState("");
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [clock, setClock] = useState(Date.now());
  const native = isTauri();
  const save: Save = async change => {
    setError(""); setBusy(true);
    try {
      setData(await vaultManage(change));
      if (change.kind === "inspect") {
        const rows = await chatUiSessionsList<ChatSession>();
        setSessions(rows.filter(s => (s.projectId || "default") === project?.id && !s.ownerKind && !s.remoteAgent && !s.workflowRunId));
      }
      setClock(Date.now());
      return true;
    } catch (e) { setError(String(e)); return false; }
    finally { setBusy(false); }
  };
  useEffect(() => {
    setEditing("");
    if (native) void save({ kind: "inspect" });
    const timer = window.setInterval(() => setClock(Date.now()), 30000);
    return () => window.clearInterval(timer);
  }, [native, project?.id]);
  const cancel = () => setEditing("");
  const empty = (text: string) => <p className="sp-field-hint">{text}</p>;
  const button = (label: string, action: () => void, disabled = false) => <button type="button" className={secondary} disabled={busy || disabled} onClick={action}>{label}</button>;
  const grantButton = (id: string, disabled = false) => button(t("授权", "Grant access", "Autorizar"), () => setEditing(id), disabled || !project);
  const grant = (target: Target) => editing === target.id && <GrantForm key={target.id} target={target} save={save} close={cancel} sessions={sessions} busy={busy} />;
  const alias = (id: string) => data?.sites.find(s => s.id === id)?.name ?? data?.accounts.find(a => a.id === id)?.email ?? id;
  const chat = (id: string) => sessions.find(s => s.id === id)?.title || id.slice(-8);
  const actions: Record<string,string> = {
    grant: t("授权", "Granted", "Autorizado"), revoke: t("撤销", "Revoked", "Revocado"), addSite: t("添加网站", "Website added", "Sitio añadido"),
    removeSite: t("移除网站", "Website removed", "Sitio eliminado"), openSite: t("打开网站", "Website opened", "Sitio abierto"),
    mail_search: t("检索邮件", "Mail search", "Buscar correo"), mail_read: t("读取邮件", "Read mail", "Leer correo"), mail_folders: t("查看文件夹", "List folders", "Ver carpetas"),
    oauthClient: t("更新 OAuth 客户端", "Updated OAuth client", "Cliente OAuth actualizado"),
    website_submission_status: t("查询投稿状态", "Check submissions", "Consultar envíos"),
    website_import_pdf: t("网站导入 PDF", "Import website PDF", "Importar PDF web"),
    "browser.observe": t("查看页面", "View page", "Ver página"), "browser.click": t("打开链接", "Open link", "Abrir enlace"),
    "browser.search": t("站内搜索", "Search site", "Buscar en el sitio"), "browser.back": t("返回上一页", "Go back", "Volver"),
    "browser.scroll_down": t("向下滚动", "Scroll down", "Bajar"), "browser.scroll_up": t("向上滚动", "Scroll up", "Subir"),
    "browser.open_tab": t("新开页面", "Open tab", "Abrir pestaña"), "browser.switch_tab": t("切换页面", "Switch tab", "Cambiar pestaña"),
    "browser.close_tab": t("关闭页面", "Close tab", "Cerrar pestaña"),
    website_open: t("对话打开网站", "Chat opened website", "Chat abrió sitio"),
  };
  return <>
    <SettingsSection title={t("邮箱账号", "Mail accounts", "Cuentas de correo")} description={t("邮箱凭据与授权在本机加密保存。连接账号不会自动授权给 Agent。", "Mail credentials and grants are encrypted locally. Connecting an account does not give agents access.", "Credenciales y permisos cifrados localmente. Conectar no autoriza al agente.")}
      actions={<>{native && button(t("刷新", "Refresh", "Actualizar"), () => void save({ kind: "inspect" }))}{button(hideMail ? t("启用邮箱", "Enable Mail", "Activar correo") : t("管理邮箱", "Manage mail", "Gestionar correo"), onMail)}</>}>
      {!native && empty(t("请在桌面应用中管理账号。", "Manage accounts in the desktop app.", "Gestiona las cuentas en la aplicación de escritorio."))}
      {error && <SettingsFeedback state="error" message={error} />}
      {busy && !data && empty(t("正在读取账号…", "Loading accounts…", "Cargando cuentas…"))}
      {data && !data.accounts.length && empty(t("尚未连接邮箱。可从「管理邮箱」添加。", "Connect your first account in Mail settings.", "Añade una cuenta en la configuración de correo."))}
      {data?.accounts.map(a => <SettingRow key={a.id} title={a.email} description={`${a.provider.toUpperCase()} · ${data.readOnly.includes(a.id) ? t("只读连接", "Read-only", "Solo lectura") : a.connected ? t("已连接", "Connected", "Conectado") : t("需要重连", "Reconnect", "Reconectar")}`} feedback={grant({ id:a.id, label:a.email, mail:true })}>
        {grantButton(a.id, hideMail || !a.connected)}
      </SettingRow>)}
      {data && <OAuthClient data={data} save={save} busy={busy} />}
    </SettingsSection>
    {data && <>
      <SettingsSection title={t("网站账号", "Website accounts", "Cuentas web")} description={t("每个账号使用独立的浏览器目录。首次打开后手动登录，后续复用网站保留的会话。仅允许同源导航，不支持跨站单点登录。", "Each account has a separate browser profile. Sign in manually; the site controls session persistence. Same-origin navigation only, no cross-site SSO.", "Cada cuenta tiene un perfil separado. Inicia sesión manualmente. Solo se permite navegar en el mismo origen, sin SSO externo.")}
        actions={data.webSupported && button(t("添加网站", "Add website", "Añadir sitio"), () => setEditing("new"))}>
        {!data.webSupported ? empty(t("独立网站窗口目前仅支持 Windows。", "Separate website windows currently require Windows.", "Las ventanas independientes requieren Windows.")) : editing === "new" ? <form className="vault-form" onSubmit={async e => {
          e.preventDefault(); if (await save({ kind:"addSite", name:name.trim(), url:url.trim() })) { setName("");setUrl("");cancel(); }
        }}>
          <div className="vault-fields"><label>{t("账号别名", "Account alias", "Alias")}<input required maxLength={64} value={name} onChange={e => setName(e.target.value)} /></label>
          <label>{t("登录网址", "Login URL", "Dirección de acceso")}<input required type="url" placeholder="https://example.org/login" value={url} onChange={e => setUrl(e.target.value)} /></label></div>
          <p>{t("可直接填写登录后使用的作者中心或文章页。仅使用可信的 HTTPS 地址，不要填写密码、令牌或带参数的链接。", "You can save an author dashboard or article page. Use trusted HTTPS without passwords, tokens or query parameters.", "Puedes guardar el panel de autor o el artículo. Usa HTTPS sin contraseñas, tokens ni parámetros.")}</p>
          <div className="vault-actions">{button(t("取消", "Cancel", "Cancelar"), cancel)}<button className={primary} disabled={busy || !name.trim() || !url.trim()}>{t("保存网站", "Save website", "Guardar sitio")}</button></div>
        </form> : !data.sites.length && empty(t("尚未添加网站账号。", "No website accounts yet.", "Aún no hay cuentas web."))}
        {data.sites.map(site => <SettingRow key={site.id} title={site.name} description={site.url} feedback={editing === `remove:${site.id}` ? <div className="vault-form">
          <p>{t("请先关闭该网站窗口。移除会撤销全部关联授权并清除本地浏览数据，不会注销网站账号。", "Close this website first. Removal revokes its grants and clears local browsing data, not the online account.", "Cierra la ventana. Se revocarán sus permisos y se borrarán los datos locales, no la cuenta web.")}</p>
          <div className="vault-actions">{button(t("取消", "Cancel", "Cancelar"), cancel)}{button(t("确认移除", "Confirm removal", "Confirmar"), async () => {if (await save({kind:"removeSite",id:site.id})) cancel();})}</div>
        </div> : grant({id:site.id,label:site.name,mail:false})}>
          <div className="vault-actions">{button(t("打开登录窗口", "Open login", "Abrir acceso"), () => void save({kind:"openSite",id:site.id}))}{grantButton(site.id)}{button(t("移除", "Remove", "Eliminar"), () => setEditing(`remove:${site.id}`))}</div>
        </SettingRow>)}
      </SettingsSection>
      <SettingsSection title={t("对话授权", "Chat access", "Permisos de chat")} description={t("撤销阻止后续访问，不会删除已经写入的对话记录。", "Revoking blocks future access, not previously recorded chat history.", "Revocar impide accesos posteriores, no borra el historial.")}>
        {!data.grants.length && empty(t("暂无授权。", "No grants.", "Sin permisos."))}
        {data.grants.map(g => <SettingRow key={g.id} title={`${alias(g.account)} · ${chat(g.session)}`} description={[
          g.project === project?.id ? project.name : g.project, g.folder, g.folder ? (g.body ? t("含正文", "With body", "Con texto") : t("仅邮件列表", "Headers only", "Solo cabeceras")) : (!g.browse && !g.status && !g.pdf && t("仅打开", "Open only", "Solo abrir")),
          g.browse && t("自主浏览", "Autonomous browsing", "Navegación autónoma"), g.status && actions.website_submission_status, g.pdf && actions.website_import_pdf,
          `${g.expires*1000 <= clock ? t("已过期", "Expired", "Caducado") : t("到期", "Expires", "Caduca")} ${stamp(g.expires)}`,
        ].filter(Boolean).join(" · ")}>{button(t("撤销", "Revoke", "Revocar"), () => void save({kind:"revoke",id:g.id}))}</SettingRow>)}
      </SettingsSection>
      <SettingsSection title={t("最近活动", "Recent activity", "Actividad reciente")} description={t("保留最近 100 条记录，不记录邮件内容。", "Last 100 actions, without message content.", "Últimas 100 acciones, sin contenido de correo.")}>
        {!data.events.length && empty(t("暂无活动。", "No activity.", "Sin actividad."))}
        <div className="vault-log">{data.events.map((ev,i) => <div key={i}><span>{actions[ev.action] ?? ev.action} · {alias(ev.target)} {ev.session && `· ${chat(ev.session)}`}</span><span>{ev.result === "ok" ? t("成功", "OK", "Correcto") : ev.result === "denied" ? t("拒绝", "Denied", "Denegado") : t("失败", "Failed", "Error")} · {stamp(ev.at)}</span></div>)}</div>
      </SettingsSection>
    </>}
  </>;
}
function OAuthClient({ data, save, busy }: { data: VaultView; save: Save; busy: boolean }) {
  const t = translate(useStore(s => s.language));
  const [provider, setProvider] = useState<"gmail" | "outlook">("gmail");
  const [clear, setClear] = useState(false);
  const gmail = provider === "gmail";
  const configured = gmail ? data.gmailConfigured : data.outlookConfigured;
  const fixed = !gmail && data.outlookBundled;
  const connected = data.accounts.some(a => a.provider === provider);
  return <details className="vault-client" onToggle={e => {
    if (!e.currentTarget.open) { e.currentTarget.querySelector("form")?.reset(); setClear(false); }
  }}>
    <summary>{t("OAuth 客户端配置", "OAuth clients", "Clientes OAuth")}</summary>
    <form className="vault-form" autoComplete="off" onSubmit={async e => {
      e.preventDefault();
      const form = e.currentTarget;
      const values = new FormData(form);
      const client = String(values.get("client") ?? "").trim();
      const secret = String(values.get("secret") ?? "").trim();
      if (!client || (gmail && !secret)) return;
      form.reset();
      await save({ kind: "oauthClient", provider, client, secret });
    }}>
      <p>{t("仅填写你自己注册的桌面 OAuth 应用信息，不是邮箱密码。已保存的密钥不会回显。", "Use your own desktop OAuth app, not your mail password. Saved secrets are never displayed.", "Usa tu aplicación OAuth de escritorio, no la contraseña del correo. No se muestran secretos guardados.")}</p>
      <div className="vault-actions">
        <select aria-label="OAuth" value={provider} onChange={e => { setProvider(e.target.value as typeof provider); setClear(false); }}>
          <option value="gmail">Gmail</option><option value="outlook">Outlook</option>
        </select>
        <span>{fixed ? t("应用内置", "Bundled", "Integrado") : configured ? t("已配置", "Configured", "Configurado") : t("未配置", "Not configured", "Sin configurar")}</span>
      </div>
      {connected && !fixed && <p>{t("更换客户端前，请先断开该服务的邮箱。", "Disconnect this provider’s accounts before changing its client.", "Desconecta las cuentas antes de cambiar el cliente.")}</p>}
      {!fixed && !connected && <>
        <div className="vault-fields" key={provider}>
          <label>Client ID<input required name="client" maxLength={512} /></label>
          {gmail && <label>Client Secret<input required name="secret" type="password" autoComplete="new-password" maxLength={2048} /></label>}
        </div>
        <div className="vault-actions">
          {configured && <button className={secondary} type="button" disabled={busy} onClick={async () => {
            if (clear) await save({kind:"oauthClient", provider, client:"", secret:""}); setClear(!clear);
          }}>{clear ? t("确认清除", "Confirm removal", "Confirmar") : t("清除配置", "Remove client", "Eliminar cliente")}</button>}
          <button className={primary} disabled={busy}>{t("保存客户端", "Save client", "Guardar cliente")}</button>
        </div>
      </>}
    </form>
  </details>;
}
