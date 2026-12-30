import { useState, type CSSProperties, type ReactNode } from "react";

import { setComputerUseAllowed, useComputerUseAllowed } from "../chat/computerUsePrefs";
import { SvgIcon } from "../SvgIcon";
import { useStore, type Language } from "../store";
import OfficialPluginArt, { OFFICIAL_ART_HUES, type OfficialArtId } from "./OfficialPluginArt";
import { OFFICIAL_PLUGIN_NAMES, officialPluginsSet, switchTarget, type OfficialPluginState } from "./officialPlugins";
import "./PluginPackages.css";

const COPY = {
  cn: {
    title: "官方插件",
    description: "这些模块随 SomniQ 一起发布，不需要批准。关掉用不到的模块，它的入口、工具和后台服务会一起停用，模型也就看不到这些工具。",
    alwaysOn: "始终启用",
    alwaysOnHint: "这一版还不能单独关闭。",
    enable: "启用", disable: "关闭",
    nextRun: "开关从下一轮对话起生效，正在进行的对话不受影响。",
    loading: "正在读取官方插件…",
    thisProject: "在本项目",
    followGlobal: (on: boolean) => `跟随全局（${on ? "开启" : "关闭"}）`,
    projectOn: "本项目开启", projectOff: "本项目关闭",
    workspaceOff: "这个项目的 .somniq/plugins/official.json 要求关闭；在本项目单独开启可以覆盖。",
    projectOverride: "本项目使用单独的设置。",
    names: OFFICIAL_PLUGIN_NAMES.cn,
    taglines: {
      literature: "检索论文、获取 PDF、管理文献库", latex: "写 LaTeX，一键编译成 PDF", figures: "生成、审阅和修改论文插图",
      mail: "在对话里查邮件、监听新邮件", team: "多个模型分角色协作完成任务", cluster: "把实验分到多台电脑并行跑",
      ip: "专利与软著申请材料", computerUse: "让对话查看窗口，并在单独同意后操作支持的桌面应用",
    },
    descriptions: {
      literature: "外部文献检索、检索协议、PDF 获取和文献库页面。本地证据检索（项目文献、PDF、已确认知识）属于核心功能，关掉也保留；综述流程需要它。",
      latex: "Typeset 编辑器、LaTeX 编译与渲染工具和 TikZ 绘图指引。关闭后 .tex 文件改在 Code 页打开。",
      figures: "科研绘图页面：论文插图的生成、审阅与编辑。关闭后不能在本项目发起新的绘图请求。",
      mail: "连接 Gmail、Outlook 或 IMAP 邮箱。包括邮件工具、新邮件监听和定时任务的“新邮件”触发；关闭后这些会一起停用，邮箱账号保留。新邮件监听只看全局开关。",
      team: "研究团队（SuperARIS）：本对话做主 Agent，给工程、研究与写作等角色各选一个模型，用 team_assign 派工到角色的常驻会话（后台任务、独立 worktree），完成后自动回报到插件更新栏。默认关闭；角色模型只能在“研究团队”页由你设置。",
      cluster: "多机算力：把一项验证工作（参数扫描、多种子、跨机复现）切成分片，分到本机和“远程控制”里配对的电脑上并行跑，掉线自动改派，结束后汇总比对产物与指标。会在其他电脑上执行项目代码，每个批次都要你在卡片上批准。默认关闭。",
      ip: "专利交底书、现有技术检索、权利要求与说明书、申请文件和审查答复，以及软件著作权登记材料。只有 Skill，没有工具；开启后 Chat 才会在相关请求里使用这些 Skill。默认关闭。",
    },
    computerUse: {
      name: "电脑操作",
      description: "在 Chat 输入框底部提供电脑操作模式的开关。进入该模式后默认只读；你可以对支持的桌面应用单独批准低风险控件动作。浏览器、终端和 IDE 仍只能看，同时停用 Shell、代码执行、MCP、插件和项目 hooks；每个对话默认不进入。",
      offHint: "关闭后输入框不再显示这个开关；已处于电脑操作模式的对话仍可在输入框里退出。",
      scope: "本机所有项目",
    },
  },
  en: {
    title: "Official plugins",
    description: "These modules ship with SomniQ and need no approval. Turn off a module you don't use and its entry, tools and background services stop together, so the model no longer sees those tools.",
    alwaysOn: "Always on",
    alwaysOnHint: "This module can't be turned off in this version yet.",
    enable: "Turn on", disable: "Turn off",
    nextRun: "A switch takes effect from the next turn; a turn in progress keeps what it started with.",
    loading: "Loading official plugins…",
    thisProject: "In this project",
    followGlobal: (on: boolean) => `Use global setting (${on ? "on" : "off"})`,
    projectOn: "On in this project", projectOff: "Off in this project",
    workspaceOff: "This project's .somniq/plugins/official.json asks for it off; turning it on for this project overrides that.",
    projectOverride: "This project uses its own setting.",
    names: OFFICIAL_PLUGIN_NAMES.en,
    taglines: {
      literature: "Search papers, fetch PDFs, keep a library", latex: "Write LaTeX and compile it to PDF", figures: "Generate, review and edit paper figures",
      mail: "Search and watch your mail from chat", team: "Several models work together in roles", cluster: "Run experiments across several computers",
      ip: "Patent and software copyright filings", computerUse: "Let a chat look at one window you pick",
    },
    descriptions: {
      literature: "External literature search, search protocols, PDF acquisition and the library page. Local evidence retrieval (project papers, PDFs, confirmed knowledge) is core and stays when this is off; literature reviews need it.",
      latex: "The Typeset editor, the LaTeX compile and render tools and TikZ diagram guidance. When it is off, .tex files open in Code.",
      figures: "The Figures page: generating, reviewing and editing paper figures. When it is off, this project cannot start new figure requests.",
      mail: "Connect Gmail, Outlook or IMAP mailboxes: the mail tools, new-mail watching and the scheduled tasks' new-mail trigger. Turning it off stops all of them; your accounts are kept. New-mail watching follows the global switch only.",
      team: "Research team (SuperARIS): this conversation leads; engineer, writer and other roles each run on a model you pick, receive work through team_assign in their own resident conversation (background task, isolated worktree) and report back in the plugin updates bar. Off by default; only you set role models, on the Research team page.",
      cluster: "Multi-machine: split a verification task (parameter sweeps, multiple seeds, cross-machine reproduction) into shards across this computer and the computers paired under Remote control, move shards when a machine drops out, and compare artifacts and metrics at the end. Runs the project's code on other computers; you approve each batch on a card. Off by default.",
      ip: "Patent disclosures, prior-art search, claims and specifications, filing drafts and office-action replies, and software copyright registration packages. Skills only, no tools; the Chat uses them for matching requests only while this is on. Off by default.",
    },
    computerUse: {
      name: "Computer use",
      description: "Adds the computer-use switch to the bottom of the Chat composer. In that mode a chat can, with your consent, view one window you pick (read-only), while shell, code execution, MCP, plugins and project hooks are off. Chats start outside the mode.",
      offHint: "When this is off the composer no longer shows the switch; a chat already in computer-use mode can still leave it from the composer.",
      scope: "All projects on this device",
    },
  },
  es: {
    title: "Plugins oficiales",
    description: "Estos módulos vienen con SomniQ y no necesitan aprobación. Desactiva un módulo que no uses y su acceso, sus herramientas y sus servicios en segundo plano se detienen a la vez, así el modelo deja de ver esas herramientas.",
    alwaysOn: "Siempre activado",
    alwaysOnHint: "Esta versión aún no permite desactivarlo.",
    enable: "Activar", disable: "Desactivar",
    nextRun: "El cambio se aplica desde el siguiente turno; un turno en curso conserva lo que tenía al empezar.",
    loading: "Cargando plugins oficiales…",
    thisProject: "En este proyecto",
    followGlobal: (on: boolean) => `Seguir el ajuste global (${on ? "activado" : "desactivado"})`,
    projectOn: "Activado en este proyecto", projectOff: "Desactivado en este proyecto",
    workspaceOff: "El archivo .somniq/plugins/official.json de este proyecto pide desactivarlo; activarlo para este proyecto lo anula.",
    projectOverride: "Este proyecto usa su propio ajuste.",
    names: OFFICIAL_PLUGIN_NAMES.es,
    taglines: {
      literature: "Buscar artículos, obtener PDF, gestionar la biblioteca", latex: "Escribir LaTeX y compilarlo a PDF", figures: "Generar, revisar y editar figuras",
      mail: "Buscar y vigilar tu correo desde el chat", team: "Varios modelos colaboran por roles", cluster: "Ejecutar experimentos en varios equipos",
      ip: "Patentes y registro de software", computerUse: "Que un chat vea una ventana que elijas",
    },
    descriptions: {
      literature: "Búsqueda bibliográfica externa, protocolos de búsqueda, obtención de PDF y la página de la biblioteca. La recuperación de evidencia local (artículos del proyecto, PDF, conocimiento confirmado) es parte del núcleo y se mantiene aunque esto esté desactivado; las revisiones bibliográficas lo necesitan.",
      latex: "El editor Typeset, las herramientas de compilación y renderizado de LaTeX y la guía de diagramas TikZ. Si está desactivado, los archivos .tex se abren en Code.",
      figures: "La página Figures: generar, revisar y editar figuras para artículos. Si está desactivado, este proyecto no puede iniciar nuevas solicitudes de figuras.",
      mail: "Conecta buzones de Gmail, Outlook o IMAP: las herramientas de correo, la vigilancia de correo nuevo y el disparador de correo nuevo de las tareas programadas. Al desactivarlo se detiene todo eso; tus cuentas se conservan. La vigilancia de correo nuevo solo sigue el interruptor global.",
      team: "Equipo de investigación (SuperARIS): esta conversación dirige; ingeniería, redacción y otros roles usan el modelo que elijas, reciben trabajo con team_assign en su propia conversación residente (tarea en segundo plano, worktree aislado) e informan en la barra de actualizaciones. Desactivado por defecto; solo tú eliges los modelos, en la página Equipo de investigación.",
      cluster: "Multimáquina: divide una tarea de verificación (barridos de parámetros, varias semillas, reproducción entre máquinas) en fragmentos entre este equipo y los emparejados en Control remoto, mueve fragmentos si una máquina se desconecta y compara archivos y métricas al final. Ejecuta el código del proyecto en otros equipos; apruebas cada lote en una tarjeta. Desactivado por defecto.",
      ip: "Memorias de invención, búsqueda del estado de la técnica, reivindicaciones y descripciones, borradores de solicitud y respuestas a requerimientos, y paquetes de registro de derechos de autor de software. Solo Skills, sin herramientas; Chat las usa en las solicitudes que correspondan solo mientras esté activado. Desactivado por defecto.",
    },
    computerUse: {
      name: "Uso del ordenador",
      description: "Añade el interruptor del modo de uso del ordenador al pie del cuadro de mensaje de Chat. En ese modo un chat puede, con tu permiso, ver una ventana que elijas (solo lectura), y se desactivan shell, ejecución de código, MCP, complementos y hooks del proyecto. Los chats empiezan fuera de ese modo.",
      offHint: "Si está desactivado, el cuadro de mensaje deja de mostrar el interruptor; un chat que ya esté en ese modo aún puede salir desde el cuadro de mensaje.",
      scope: "Todos los proyectos de este equipo",
    },
  },
} as const;

type ProjectChoice = "follow" | "on" | "off";
const projectChoice = (state: OfficialPluginState): ProjectChoice =>
  state.project === null ? "follow" : state.project ? "on" : "off";

/** The official plugins on the Plugins page: same card as a package, no approval. */
export default function OfficialPluginsSection({ language }: { language: Language }) {
  const copy = COPY[language];
  const states = useStore((state) => state.officialPlugins);
  const projectPath = useStore((state) => state.currentProject?.path);
  const apply = useStore((state) => state.applyOfficialPlugins);
  const setHideMail = useStore((state) => state.setHideMail);
  const setError = useStore((state) => state.setError);
  const [busy, setBusy] = useState(false);
  const computerUseAllowed = useComputerUseAllowed();

  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    try {
      await work();
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(false);
    }
  };

  // Mail's switch goes through the store, which also keeps `hideMail` (the
  // navigation and settings view of it) in step.
  const toggle = (item: OfficialPluginState) => run(async () => {
    if (item.id === "mail") {
      await setHideMail(item.enabled);
    } else if (projectPath) {
      apply(await officialPluginsSet(projectPath, item.id, switchTarget(item), !item.enabled));
    }
  });

  const chooseForProject = (item: OfficialPluginState, choice: ProjectChoice) => run(async () => {
    if (!projectPath) return;
    const value = choice === "follow" ? null : choice === "on";
    apply(await officialPluginsSet(projectPath, item.id, "project", value));
  });

  type Copy = (typeof COPY)[Language];
  const tile = (props: {
    art: OfficialArtId; name: string; tagline: string; description: string; enabled: boolean;
    stateLabel?: string; switchDisabled: boolean; onToggle: () => void; children?: ReactNode;
  }) => <article key={props.art} aria-label={props.name}
    className={`official-tile is-${props.enabled ? "enabled" : "disabled"}`}
    style={{ "--art": OFFICIAL_ART_HUES[props.art] } as CSSProperties}>
    <div className="official-tile-art"><OfficialPluginArt id={props.art} /></div>
    <div className="official-tile-body">
      <div className="official-tile-head">
        <div className="official-tile-name">
          <strong>{props.name}</strong>
          <span>{props.tagline}</span>
        </div>
        {props.stateLabel && <span className="plugin-state">{props.stateLabel}</span>}
        <button type="button" role="switch" className="plugin-switch" aria-checked={props.enabled}
          aria-label={`${props.enabled ? copy.disable : copy.enable} ${props.name}`}
          disabled={props.switchDisabled} onClick={props.onToggle}><span /></button>
      </div>
      <p className="official-tile-desc" title={props.description}>{props.description}</p>
      {props.children}
    </div>
  </article>;
  const taglines: Copy["taglines"] = copy.taglines;

  return <section className="ext-section plugin-packages official-plugins" aria-label={copy.title} aria-busy={busy}>
    <div className="official-plugins-head">
      <h2>{copy.title}</h2>
      <p title={copy.description}>{copy.description}</p>
    </div>
    {!states ? <div className="ext-empty">{copy.loading}</div> : <>
      <div className="official-grid">
        {states.map((item) => tile({
          art: item.id, name: copy.names[item.id], tagline: taglines[item.id],
          description: copy.descriptions[item.id], enabled: item.enabled,
          stateLabel: item.toggleable ? undefined : copy.alwaysOn,
          switchDisabled: busy || !item.toggleable, onToggle: () => void toggle(item),
          children: item.toggleable ? <>
            {item.workspaceOff && item.project === null && <p className="official-tile-note">{copy.workspaceOff}</p>}
            {item.project !== null && <p className="official-tile-note">{copy.projectOverride}</p>}
            <label className="official-plugin-scope">
              <span>{copy.thisProject}</span>
              <select value={projectChoice(item)} disabled={busy || !projectPath}
                onChange={(event) => void chooseForProject(item, event.target.value as ProjectChoice)}>
                <option value="follow">{copy.followGlobal(item.globalEnabled)}</option>
                <option value="on">{copy.projectOn}</option>
                <option value="off">{copy.projectOff}</option>
              </select>
            </label>
          </> : <p className="official-tile-note">{copy.alwaysOnHint}</p>,
        }))}
        {tile({
          art: "computerUse", name: copy.computerUse.name, tagline: taglines.computerUse,
          description: copy.computerUse.description, enabled: computerUseAllowed, switchDisabled: false,
          onToggle: () => setComputerUseAllowed(!computerUseAllowed),
          children: <p className="official-tile-note official-tile-foot">
            {computerUseAllowed ? copy.computerUse.scope : copy.computerUse.offHint}</p>,
        })}
      </div>
      <p className="plugin-footnote"><SvgIcon name="info" size={13} />{copy.nextRun}</p>
    </>}
  </section>;
}
