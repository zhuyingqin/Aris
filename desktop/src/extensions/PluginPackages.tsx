import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { open } from "@tauri-apps/plugin-dialog";

import {
  bridgeBackendPluginChanges, PLUGINS_CHANGED_EVENT, samePluginProject,
  pluginsCheckMcp, pluginsDownloadJournal, pluginsDraftChanges, pluginsWorkspaceFileChanges, pluginsInstall, pluginsList, pluginsPreview, pluginsRemove, pluginsRollback, pluginsRollbackPreview, pluginsSetEnabled, pluginsSetGlobal, pluginsUpgrade,
  type InstalledPlugin, type ListChange, type PackageFileChange, type PluginImportPreview, type PluginLifecycle, type PluginMcpStatus,
  type PluginPreview, type PluginRollbackPreview, type PluginState, type PluginUpgradePlan, type PluginVersion,
} from "../api/plugins";
import { SvgIcon, type SvgIconName } from "../SvgIcon";
import { useStore, type Language } from "../store";
import { languageLocale, tr } from "../language";
import { uiText } from "./useChatPluginPanels";
import { panelCapabilityNotes } from "./pluginPanelNotes";
import { pluginCreationDraft, pluginNeedsRepair, pluginRepairDraft } from "./pluginAuthoringDrafts";
import { officialPluginName } from "./officialPlugins";
import { ChangedFiles } from "./PluginUpgradeReview";
import { CapabilityChanges, EnforcementLegend, ServerCapabilities, SkillScriptsNote } from "./PluginCapabilities";
import "./PluginPackages.css";

const COPY = {
  cn: {
    title: "插件包", scope: "本项目", description: "导入本地插件包，为这个项目添加 Skills、MCP 和 Chat 侧栏面板。",
    add: "导入本地插件包", importTitle: "导入本地插件包", importHint: "先预览来源、版本和能力，确认后再安装。",
    path: "插件包目录", placeholder: "选择包含 package.json 的本地目录", browse: "选择目录",
    preview: "预览", previewKicker: "安装预览", install: "安装并保持停用", cancel: "取消", close: "关闭导入", refresh: "刷新插件包",
    loading: "正在读取插件包…", working: "处理中…",
    emptyTitle: "还没有插件包", empty: "插件包可以为研究项目添加 Skills、MCP 工具和 Chat 侧栏面板。导入前会先展示来源、版本和能力。",
    emptyAction: "从本地目录导入",
    enable: "启用", disable: "停用", remove: "移除", details: "详情", hideDetails: "收起详情",
    history: (n: number) => `历史版本 ${n}`, hideHistory: "收起历史版本", original: "原版", replacedAt: "被替换于",
    rollback: "回退到这个版本", rollbackNote: (to: string, from: string) => `v${to} 会替换当前的 v${from}。当前版本会留在历史里，随时可以再换回来；面板里的数据不受影响。`,
    rollbackStopped: "回退后插件保持停用，需要你再次启用。", confirmRollback: "确认回退",
    source: "本地来源", snapshot: "文件快照", skills: "Skills", mcp: "MCP", ui: "Chat 面板", none: "无",
    noCapabilities: "未声明可用能力",
    compatible: "可接入", blocked: "需要适配", enabled: "已启用", disabled: "已停用", cannotEnable: "无法启用",
    approvalPending: "待本机批准", running: "运行中", failed: "MCP 连接失败", needsRestart: "需重新开始",
    needsOfficial: "缺官方插件",
    needsOfficialHint: (names: string) => `它依赖的官方插件${names}在本项目已关闭，所以没有运行（Skills、MCP、面板都不加载）。在上方“官方插件”里打开后，下一次运行生效。`,
    requires: "依赖官方插件",
    rubrics: "审查细则",
    enabledHint: "下一次运行开始生效。",
    runningHint: (runs: number) => `${runs} 个正在运行的回合或任务在使用这个版本。`,
    restartHint: (runs: number) => `${runs} 个正在运行的回合或任务仍使用开始时的插件集；改动在它们下一次开始时生效。`,
    restartDisabledHint: (runs: number) => `已停用，但 ${runs} 个正在运行的回合或任务会继续使用它，直到结束。`,
    failedHint: "上次连接 MCP 服务失败，Chat 拿不到它的工具。处理后点“检查连接”重试。",
    mcpHealth: "MCP 连接", mcpConnected: (tools: number) => `已连接 · ${tools} 个工具`, mcpFailed: "连接失败",
    mcpUnchecked: "尚未连接（下一次对话开始时连接）", checkMcp: "检查连接", checking: "正在连接…",
    nextRun: "Chat 面板启用后立即出现在 插件页和 Chat 侧栏 + 菜单中；Skills 和 MCP 从下一次运行开始生效。正在运行的回合和工作任务继续使用它们开始时的插件集。",
    previewNote: "安装后默认停用；启用时只接入当前项目，并记录在本机。本地 Skills 优先，SomniQ 自带的 Skill 不会被替换。",
    blockedTitle: "需要 DeepSeek 宿主能力",
    blockedNote: "此包依赖 SomniQ 尚未提供的宿主能力或配置，解决以下问题后才能启用。",
    blockedLocalTitle: "暂时不能启用", blockedLocalNote: "先处理下面的问题，再启用这个包。",
    blockedDeclareTitle: "还没写明需要什么",
    blockedDeclareNote: "SomniQ 只按插件在 package.json 的 somniq.capabilities 里写明的，给它的进程环境变量、网络代理和项目文件。给每个 MCP 服务补上声明（可以点「让 AI 修复」），再升级这个包。",
    approvalRequired: "项目文件要求运行这个包，但本机还没有批准这个版本，所以它不会运行。确认来源可信后打开开关即可批准。",
    confirmRemove: "移除后，此项目不再加载它的 Skills、MCP 和面板。会话中已保存的面板内容会保留。",
    confirm: "确认移除",
    enableMcpTitle: "启用后将在本机运行以下命令",
    enableMcpNote: "这些 MCP 服务会在每次对话开始时以你的身份启动，不在沙箱内运行。只启用你信任来源的插件包。",
    envKeys: "环境变量", confirmEnable: "确认启用",
    upgradeKicker: "升级预览", installedVersion: "已安装",
    change: { upgrade: "升级", downgrade: "降级", "same-version": "同版本号、内容不同", identical: "与已安装版本相同" },
    diffApproved: "与本机已批准的版本相比", diffInstalled: "与已安装的版本相比",
    commands: "运行的命令", noChanges: "Skills、面板、命令和环境变量都没有变化。",
    codeOnly: (n: number) => `声明的 Skills、面板、命令和环境变量没有变化，但有 ${n} 个文件改了：运行的代码可能不同，请看下面的文件改动。`,
    rollbackLoading: "正在读取这个版本的改动…", rollbackBlockedNote: "这个版本现在通不过检查，回退后会保持停用。",
    upgradeApprove: "升级并重新批准", upgradeKeepDisabled: "升级并保持停用", upgradeAndDisable: "升级并停用",
    upgradeApproveNote: "新版本会以你的身份运行上面的命令。新版本就位前，旧版本及其批准一直有效；任一步失败都会回滚。正在运行的回合继续使用旧版本。",
    upgradeDisabledNote: "升级后保持停用，启用时再批准。正在运行的回合不受影响。",
    upgradeBlockedNote: "新版本暂时不能启用，升级后这个包会停用。正在运行的回合继续使用旧版本。",
    identicalNote: "已经安装了完全相同的版本，无需升级。",
    noProject: "选择项目后管理插件包。", retry: "重新加载", loadFailed: "插件包读取失败",
    allProjects: "所有项目", allProjectsBadge: "所有项目",
    globalOnAria: (name: string) => `在所有项目中启用 ${name}`, globalOffAria: (name: string) => `只在本项目启用 ${name}`,
    globalHint: "已对本机所有项目启用；左边的开关只影响本项目。要升级、回退或移除，先关闭“所有项目”。",
    globalOnTitle: "在本机所有项目中启用", globalOnNote: "所有项目都会加载它的 Skills、MCP 和面板，不需要逐个安装和批准；每个项目仍可单独关闭。",
    globalOffTitle: "只在本项目保留", globalOffNote: "它会留在本项目并保持启用，其他项目不再加载它。",
    confirmGlobalOn: "对所有项目启用", confirmGlobalOff: "只在本项目保留",
    globalNeedsEnabled: "先在本项目启用，才能对所有项目启用。",
    askAiCreate: "让 AI 创建插件", askAiCreateHint: "新开一个对话，把需求草稿放进输入框，由你确认后发送。",
    askAiFix: "让 AI 修复", askAiFixHint: "新开一个对话，带上这个包的来源和诊断，由你确认后发送。",
  },
  en: {
    title: "Plugin packages", scope: "This project", description: "Import local packages to add Skills, MCP and Chat side panels to this project.",
    add: "Import local package", importTitle: "Import a local package", importHint: "Preview the source, version and capabilities before installing.",
    path: "Package directory", placeholder: "Local directory containing package.json", browse: "Choose directory",
    preview: "Preview", previewKicker: "Install preview", install: "Install, keep disabled", cancel: "Cancel", close: "Close import", refresh: "Refresh packages",
    loading: "Loading packages…", working: "Working…",
    emptyTitle: "No plugin packages yet", empty: "Packages add Skills, MCP tools and Chat side panels to a research project. You can review the source, version and capabilities before importing.",
    emptyAction: "Import from a folder",
    enable: "Enable", disable: "Disable", remove: "Remove", details: "Details", hideDetails: "Hide details",
    history: (n: number) => `Earlier versions ${n}`, hideHistory: "Hide earlier versions", original: "Original", replacedAt: "Replaced",
    rollback: "Go back to this version", rollbackNote: (to: string, from: string) => `v${to} replaces the current v${from}. The current version stays in this list, so you can switch back any time; panel data is not affected.`,
    rollbackStopped: "It stays disabled after going back; enable it again when you are ready.", confirmRollback: "Go back",
    source: "Local source", snapshot: "File snapshot", skills: "Skills", mcp: "MCP", ui: "Chat panels", none: "None",
    noCapabilities: "No capabilities declared",
    compatible: "Compatible", blocked: "Needs adaptation", enabled: "Enabled", disabled: "Disabled", cannotEnable: "Can't enable",
    approvalPending: "Needs approval", running: "Running", failed: "MCP connection failed", needsRestart: "Restart needed",
    needsOfficial: "Needs an official plugin",
    needsOfficialHint: (names: string) => `The official plugin it depends on (${names}) is off for this project, so it is not running: no Skills, MCP or panels. Turn it on under Official plugins above; it applies from the next run.`,
    requires: "Requires official plugins",
    rubrics: "Review rubrics",
    enabledHint: "Applies from the next run.",
    runningHint: (runs: number) => `In use by ${runs} running ${runs === 1 ? "turn or task" : "turns or tasks"}.`,
    restartHint: (runs: number) => `${runs} running ${runs === 1 ? "turn or task still uses" : "turns or tasks still use"} the set it started with; the change applies when ${runs === 1 ? "it next starts" : "they next start"}.`,
    restartDisabledHint: (runs: number) => `Disabled, but ${runs} running ${runs === 1 ? "turn or task keeps" : "turns or tasks keep"} using it until ${runs === 1 ? "it ends" : "they end"}.`,
    failedHint: "The last connection to its MCP servers failed, so Chat doesn't get their tools. Fix it, then check the connection again.",
    mcpHealth: "MCP connection", mcpConnected: (tools: number) => `Connected · ${tools} ${tools === 1 ? "tool" : "tools"}`, mcpFailed: "Failed",
    mcpUnchecked: "Not connected yet (connects when the next conversation starts)", checkMcp: "Check connection", checking: "Connecting…",
    nextRun: "Enabled Chat panels appear right away on the Plugins page and in the Chat sidebar + menu. Skills and MCP apply from the next run; turns and work tasks already running keep the set they started with.",
    previewNote: "Packages install disabled. Enabling approves them on this computer for this project only. Local Skills take priority, and SomniQ's built-in Skills are never replaced.",
    blockedTitle: "Needs DeepSeek host capabilities",
    blockedNote: "This package relies on host capabilities or configuration SomniQ doesn't provide yet. Resolve these before enabling it.",
    blockedLocalTitle: "Can't enable yet", blockedLocalNote: "Resolve the issues below before enabling this package.",
    blockedDeclareTitle: "Doesn't say what it needs yet",
    blockedDeclareNote: "SomniQ gives a plugin's process only the variables, network proxy and project files it declares under somniq.capabilities in package.json. Add the declaration for each MCP server (Ask AI to fix can do it), then upgrade the package.",
    approvalRequired: "This project's files ask to run this package, but this computer hasn't approved this version, so it won't run. Turn it on once you trust the source to approve it.",
    confirmRemove: "This project will stop loading its Skills, MCP and panels. Panel content saved in conversations is kept.",
    confirm: "Remove package",
    enableMcpTitle: "Enabling runs these commands on this computer",
    enableMcpNote: "These MCP servers start as you at the beginning of every conversation and do not run in the sandbox. Only enable packages from sources you trust.",
    envKeys: "Environment", confirmEnable: "Enable package",
    upgradeKicker: "Upgrade preview", installedVersion: "Installed",
    change: { upgrade: "Upgrade", downgrade: "Downgrade", "same-version": "Same version, different files", identical: "Same as installed" },
    diffApproved: "Compared with the version approved on this computer", diffInstalled: "Compared with the installed version",
    commands: "Commands", noChanges: "No change to Skills, panels, commands or environment keys.",
    codeOnly: (n: number) => `No declared change to Skills, panels, commands or environment keys, but ${n} files changed: the code that runs may differ. See the file changes below.`,
    rollbackLoading: "Reading what this version changes…", rollbackBlockedNote: "This version no longer passes the checks; it stays disabled after going back.",
    upgradeApprove: "Upgrade and re-approve", upgradeKeepDisabled: "Upgrade, keep disabled", upgradeAndDisable: "Upgrade and disable",
    upgradeApproveNote: "The new version runs the commands above as you. The installed version and its approval stay in force until the new one is in place, and any failure rolls back. Runs in progress keep the old version.",
    upgradeDisabledNote: "The package stays disabled; you approve it when you enable it. Runs in progress are not affected.",
    upgradeBlockedNote: "The new version can't be enabled yet, so the package is disabled by the upgrade. Runs in progress keep the old version.",
    identicalNote: "This exact version is already installed; there is nothing to upgrade.",
    noProject: "Select a project to manage packages.", retry: "Reload", loadFailed: "Couldn't load packages",
    allProjects: "All projects", allProjectsBadge: "All projects",
    globalOnAria: (name: string) => `Enable ${name} for all projects`, globalOffAria: (name: string) => `Keep ${name} in this project only`,
    globalHint: "On for every project on this computer; the switch on the left affects this project only. To upgrade, roll back or remove it, turn off All projects first.",
    globalOnTitle: "Enable for every project on this computer", globalOnNote: "Every project loads its Skills, MCP and panels without installing or approving it again; each project can still turn it off.",
    globalOffTitle: "Keep it in this project only", globalOffNote: "It stays installed and enabled here; other projects stop loading it.",
    confirmGlobalOn: "Enable for all projects", confirmGlobalOff: "Keep in this project",
    globalNeedsEnabled: "Enable it in this project first.",
    askAiCreate: "Ask AI to create a plugin", askAiCreateHint: "Opens a new chat with a request draft in the composer; you review and send it.",
    askAiFix: "Ask AI to fix", askAiFixHint: "Opens a new chat with this package's source and diagnostics; you review and send it.",
  },
  es: {
    title: "Paquetes de plugins", scope: "Este proyecto", description: "Importa paquetes locales para añadir Skills, MCP y paneles laterales del Chat a este proyecto.",
    add: "Importar paquete local", importTitle: "Importar un paquete local", importHint: "Revisa el origen, la versión y las capacidades antes de instalar.",
    path: "Carpeta del paquete", placeholder: "Carpeta local que contiene package.json", browse: "Elegir carpeta",
    preview: "Vista previa", previewKicker: "Vista previa de instalación", install: "Instalar desactivado", cancel: "Cancelar", close: "Cerrar importación", refresh: "Actualizar paquetes",
    loading: "Cargando paquetes…", working: "Procesando…",
    emptyTitle: "Aún no hay paquetes de plugins", empty: "Los paquetes añaden Skills, herramientas MCP y paneles laterales del Chat a un proyecto de investigación. Puedes revisar el origen, la versión y las capacidades antes de importar.",
    emptyAction: "Importar desde una carpeta",
    enable: "Activar", disable: "Desactivar", remove: "Quitar", details: "Detalles", hideDetails: "Ocultar detalles",
    history: (n: number) => `Versiones anteriores ${n}`, hideHistory: "Ocultar versiones anteriores", original: "Original", replacedAt: "Reemplazada",
    rollback: "Volver a esta versión", rollbackNote: (to: string, from: string) => `v${to} reemplaza la v${from} actual. La versión actual se queda en esta lista, así que puedes volver a ella cuando quieras; los datos de los paneles no se ven afectados.`,
    rollbackStopped: "Se queda desactivado tras volver atrás; actívalo de nuevo cuando estés listo.", confirmRollback: "Volver",
    source: "Origen local", snapshot: "Instantánea de archivos", skills: "Skills", mcp: "MCP", ui: "Paneles del Chat", none: "Ninguno",
    noCapabilities: "No declara capacidades",
    compatible: "Compatible", blocked: "Necesita adaptación", enabled: "Activado", disabled: "Desactivado", cannotEnable: "No se puede activar",
    approvalPending: "Necesita aprobación", running: "En ejecución", failed: "Fallo de MCP", needsRestart: "Requiere reinicio",
    needsOfficial: "Necesita un plugin oficial",
    needsOfficialHint: (names: string) => `El plugin oficial del que depende (${names}) está desactivado en este proyecto, así que no se ejecuta: no carga Skills, MCP ni paneles. Actívalo en Plugins oficiales, arriba; se aplica desde la próxima ejecución.`,
    requires: "Requiere plugins oficiales",
    rubrics: "Criterios de revisión",
    enabledHint: "Se aplica desde la próxima ejecución.",
    runningHint: (runs: number) => `En uso por ${runs} ${runs === 1 ? "turno o tarea en curso" : "turnos o tareas en curso"}.`,
    restartHint: (runs: number) => `${runs} ${runs === 1 ? "turno o tarea en curso sigue usando" : "turnos o tareas en curso siguen usando"} el conjunto con el que empezó; el cambio se aplica cuando ${runs === 1 ? "vuelva a empezar" : "vuelvan a empezar"}.`,
    restartDisabledHint: (runs: number) => `Desactivado, pero ${runs} ${runs === 1 ? "turno o tarea en curso sigue" : "turnos o tareas en curso siguen"} usándolo hasta que ${runs === 1 ? "termine" : "terminen"}.`,
    failedHint: "La última conexión con sus servidores MCP falló, así que el Chat no recibe sus herramientas. Corrígelo y vuelve a comprobar la conexión.",
    mcpHealth: "Conexión MCP", mcpConnected: (tools: number) => `Conectado · ${tools} ${tools === 1 ? "herramienta" : "herramientas"}`, mcpFailed: "Falló",
    mcpUnchecked: "Aún no conectado (se conecta al empezar la próxima conversación)", checkMcp: "Comprobar conexión", checking: "Conectando…",
    nextRun: "Los paneles del Chat activados aparecen al instante en Plugins y en el menú + de la barra lateral del Chat. Skills y MCP se aplican desde la próxima ejecución; los turnos y las tareas de trabajo en curso conservan el conjunto con el que empezaron.",
    previewNote: "Los paquetes se instalan desactivados. Al activarlos los apruebas en este equipo solo para este proyecto. Las Skills locales tienen prioridad y las Skills integradas de SomniQ nunca se reemplazan.",
    blockedTitle: "Necesita capacidades del host DeepSeek",
    blockedNote: "Este paquete depende de capacidades o configuración del host que SomniQ aún no ofrece. Resuélvelas antes de activarlo.",
    blockedLocalTitle: "Aún no se puede activar", blockedLocalNote: "Resuelve los problemas de abajo antes de activar este paquete.",
    blockedDeclareTitle: "Aún no indica lo que necesita",
    blockedDeclareNote: "SomniQ solo da al proceso de un plugin las variables, el proxy de red y los archivos del proyecto que declara en somniq.capabilities de package.json. Añade la declaración de cada servidor MCP (Pedir a la IA que lo arregle puede hacerlo) y luego actualiza el paquete.",
    approvalRequired: "Los archivos de este proyecto piden ejecutar este paquete, pero este equipo no ha aprobado esta versión, así que no se ejecutará. Actívalo cuando confíes en el origen para aprobarlo.",
    confirmRemove: "Este proyecto dejará de cargar sus Skills, MCP y paneles. El contenido de los paneles guardado en las conversaciones se conserva.",
    confirm: "Quitar paquete",
    enableMcpTitle: "Al activarlo se ejecutan estos comandos en este equipo",
    enableMcpNote: "Estos servidores MCP se inician con tu usuario al comienzo de cada conversación y no se ejecutan en el sandbox. Activa solo paquetes de orígenes en los que confíes.",
    envKeys: "Entorno", confirmEnable: "Activar paquete",
    upgradeKicker: "Vista previa de actualización", installedVersion: "Instalada",
    change: { upgrade: "Actualización", downgrade: "Versión anterior", "same-version": "Misma versión, archivos distintos", identical: "Igual que la instalada" },
    diffApproved: "Comparado con la versión aprobada en este equipo", diffInstalled: "Comparado con la versión instalada",
    commands: "Comandos", noChanges: "Sin cambios en Skills, paneles, comandos ni variables de entorno.",
    codeOnly: (n: number) => `Sin cambios declarados en Skills, paneles, comandos ni variables de entorno, pero cambiaron ${n} archivos: el código que se ejecuta puede ser distinto. Mira los cambios de archivos abajo.`,
    rollbackLoading: "Leyendo lo que cambia esta versión…", rollbackBlockedNote: "Esta versión ya no pasa las comprobaciones; se queda desactivada tras volver atrás.",
    upgradeApprove: "Actualizar y volver a aprobar", upgradeKeepDisabled: "Actualizar y mantener desactivado", upgradeAndDisable: "Actualizar y desactivar",
    upgradeApproveNote: "La nueva versión ejecuta los comandos de arriba con tu usuario. La versión instalada y su aprobación siguen vigentes hasta que la nueva esté lista, y cualquier fallo se revierte. Las ejecuciones en curso conservan la versión anterior.",
    upgradeDisabledNote: "El paquete se queda desactivado; lo apruebas cuando lo actives. Las ejecuciones en curso no se ven afectadas.",
    upgradeBlockedNote: "La nueva versión aún no se puede activar, así que la actualización desactiva el paquete. Las ejecuciones en curso conservan la versión anterior.",
    identicalNote: "Esta misma versión ya está instalada; no hay nada que actualizar.",
    noProject: "Selecciona un proyecto para gestionar paquetes.", retry: "Recargar", loadFailed: "No se pudieron cargar los paquetes",
    allProjects: "Todos los proyectos", allProjectsBadge: "Todos los proyectos",
    globalOnAria: (name: string) => `Activar ${name} en todos los proyectos`, globalOffAria: (name: string) => `Mantener ${name} solo en este proyecto`,
    globalHint: "Activado en todos los proyectos de este equipo; el interruptor de la izquierda solo afecta a este proyecto. Para actualizarlo, volver atrás o quitarlo, desactiva antes Todos los proyectos.",
    globalOnTitle: "Activar en todos los proyectos de este equipo", globalOnNote: "Todos los proyectos cargan sus Skills, MCP y paneles sin instalarlo ni aprobarlo de nuevo; cada proyecto puede seguir desactivándolo.",
    globalOffTitle: "Mantenerlo solo en este proyecto", globalOffNote: "Se queda instalado y activado aquí; los demás proyectos dejan de cargarlo.",
    confirmGlobalOn: "Activar en todos", confirmGlobalOff: "Mantener en este proyecto",
    globalNeedsEnabled: "Actívalo antes en este proyecto.",
    askAiCreate: "Pedir a la IA que cree un plugin", askAiCreateHint: "Abre un chat nuevo con un borrador de la petición en el cuadro de mensaje; tú lo revisas y lo envías.",
    askAiFix: "Pedir a la IA que lo arregle", askAiFixHint: "Abre un chat nuevo con el origen y los diagnósticos de este paquete; tú lo revisas y lo envías.",
  },
};
type Copy = typeof COPY["cn"];

function splitName(name: string) {
  const slash = name.startsWith("@") ? name.indexOf("/") : -1;
  return slash > 0 ? { scope: name.slice(0, slash + 1), base: name.slice(slash + 1) } : { scope: "", base: name };
}

const monogram = (name: string) => (splitName(name).base.match(/[\p{L}\p{N}]/u)?.[0] ?? "?").toUpperCase();

/** The lifecycle the backend reports, or one derived from configuration alone. */
function lifecycleOf(item: InstalledPlugin): PluginLifecycle {
  return item.lifecycle ?? {
    state: item.status === "blocked" ? "blocked" : item.enabled ? "enabled" : "installed",
    activeRuns: 0, staleRuns: 0, mcpServers: [],
  };
}

type StateLabel = "disabled" | "approvalPending" | "cannotEnable" | "enabled" | "running" | "failed" | "needsRestart" | "needsOfficial";
const STATE_LABEL: Record<PluginState, StateLabel> = {
  installed: "disabled", "approval-required": "approvalPending", blocked: "cannotEnable",
  enabled: "enabled", running: "running", failed: "failed", "needs-restart": "needsRestart",
  "needs-official-plugin": "needsOfficial",
};

const officialNames = (ids: string[] | undefined, language: Language) =>
  (ids ?? []).map((id) => tr(language, `「${officialPluginName(id, language)}」`, officialPluginName(id, language), officialPluginName(id, language)))
    .join(tr(language, "", ", ", ", "));

function stateHint(item: InstalledPlugin, lifecycle: PluginLifecycle, copy: Copy, language: Language): string | null {
  switch (lifecycle.state) {
    case "needs-official-plugin": return copy.needsOfficialHint(officialNames(lifecycle.missingOfficial, language));
    case "enabled": return copy.enabledHint;
    case "running": return copy.runningHint(lifecycle.activeRuns);
    case "failed": return copy.failedHint;
    case "needs-restart": return item.enabled ? copy.restartHint(lifecycle.staleRuns) : copy.restartDisabledHint(lifecycle.staleRuns);
    default: return null;
  }
}

function Chip({ icon, label }: { icon: SvgIconName; label: string }) {
  return <span className="plugin-chip"><SvgIcon name={icon} size={12} />{label}</span>;
}

function CapabilityChips({ item, copy }: { item: PluginPreview; copy: Copy }) {
  const { skills, mcpServers, uiPanels } = item.capabilities;
  const chips = [
    uiPanels.length > 0 && <Chip key="ui" icon="panelRight" label={`${uiPanels.length} ${copy.ui}`} />,
    skills.length > 0 && <Chip key="skills" icon="sparkle" label={`${skills.length} ${copy.skills}`} />,
    mcpServers.length > 0 && <Chip key="mcp" icon="lightning" label={`${mcpServers.length} ${copy.mcp}`} />,
    (item.capabilities.reviewRubrics?.length ?? 0) > 0 && <Chip key="rubrics" icon="check" label={`${item.capabilities.reviewRubrics!.length} ${copy.rubrics}`} />,
  ].filter(Boolean);
  return <div className="plugin-chips">{chips.length > 0 ? chips : <span className="plugin-chip is-empty">{copy.noCapabilities}</span>}</div>;
}

function McpServers({ servers, copy, language, capabilities }: {
  servers: PluginPreview["capabilities"]["mcpServers"]; copy: Copy; language: Language; capabilities: PluginPreview["capabilities"];
}) {
  return <>
    <ul className="plugin-servers">{servers.map((server) => {
      const env = Object.keys(server.env ?? {});
      return <li key={server.name}>
        <strong>{server.name}</strong><code>{[server.command, ...server.args].join(" ")}</code>
        {env.length > 0 && <span className="plugin-env">{copy.envKeys}: {env.map((key) => <code key={key}>{key}</code>)}</span>}
        {/* What it declared it needs, each line with how far this computer enforces it. */}
        <ServerCapabilities capability={server.capability} launch={server.launch} enforcement={capabilities.enforcement} language={language} />
      </li>;
    })}</ul>
    <SkillScriptsNote scripts={capabilities.skillScripts} language={language} />
    {capabilities.enforcement && <EnforcementLegend declared language={language} />}
  </>;
}

/** The project files a plugin is handed changed since their copies were
 *  approved: it keeps running on the copies; this shows what changed and
 *  approves the new contents on the user's click. */
function WorkspaceFilesNotice({ item, projectPath, language, busy, onApprove }: {
  item: InstalledPlugin; projectPath: string; language: Language; busy: boolean; onApprove: () => void;
}) {
  const files = item.workspaceFiles ?? [];
  const changed = files.filter((file) => file.approved && file.current !== file.approved);
  const [diff, setDiff] = useState<PackageFileChange[] | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    setDiff(null); setError("");
    if (changed.length) pluginsWorkspaceFileChanges(projectPath, item.name).then((found) => { if (live) setDiff(found); }, (failure) => { if (live) setError(String(failure)); });
    return () => { live = false; };
    // The originals' digest changes when any of them does.
  }, [projectPath, item.name, item.workspaceFilesDigest, changed.length]);
  if (!item.enabled || !changed.length) return null;
  const gone = changed.filter((file) => !file.current).map((file) => file.path);
  return <div className="plugin-confirm is-caution" role="group" aria-label={tr(language, "项目文件有新版本", "Project files changed", "Archivos del proyecto cambiados")}>
    <div className="plugin-confirm-body">
      <strong><SvgIcon name="warning" size={14} />{tr(language, "项目文件有新版本", "Project files changed", "Archivos del proyecto cambiados")}</strong>
      <p>{tr(language,
        `插件仍在用批准时的副本：${changed.map((file) => file.path).join("、")}。看过改动并批准后，它才会用新内容。`,
        `The plugin keeps using the copies you approved of ${changed.map((file) => file.path).join(", ")}. It uses the new contents once you look at the changes and approve them.`,
        `El plugin sigue usando las copias aprobadas de ${changed.map((file) => file.path).join(", ")}. Usará el contenido nuevo cuando revises los cambios y los apruebes.`)}</p>
      {gone.length > 0 && <p>{tr(language, `已不在项目里：${gone.join("、")}。`, `No longer in the project: ${gone.join(", ")}.`, `Ya no están en el proyecto: ${gone.join(", ")}.`)}</p>}
      <ChangedFiles files={diff} error={error} language={language} />
    </div>
    <div className="plugin-confirm-actions">
      <button type="button" className="ext-primary-btn" disabled={busy || !diff || gone.length > 0} onClick={onApprove}>
        {tr(language, "批准新内容", "Approve the new contents", "Aprobar el contenido nuevo")}
      </button>
    </div>
  </div>;
}

function PackageDetails({ item, copy, language, id }: { item: PluginPreview; copy: Copy; language: Language; id?: string }) {
  const { skills, mcpServers, uiPanels } = item.capabilities;
  return <dl className="plugin-details" id={id}>
    <div><dt>{copy.skills}</dt><dd>{skills.length ? <span className="plugin-tags">{skills.map((skill) => <code key={skill}>{skill}</code>)}</span> : copy.none}</dd></div>
    <div><dt>{copy.mcp}</dt><dd>{mcpServers.length ? <McpServers servers={mcpServers} copy={copy} language={language} capabilities={item.capabilities} /> : copy.none}</dd></div>
    <div><dt>{copy.ui}</dt><dd>{uiPanels.length ? panelCapabilityNotes(uiPanels, language, item.name).join(tr(language, "、", ", ", ", ")) : copy.none}</dd></div>
    {(item.capabilities.reviewRubrics?.length ?? 0) > 0 && <div><dt>{copy.rubrics}</dt><dd><ul className="plugin-rubrics">{item.capabilities.reviewRubrics!.map((rubric) => <li key={rubric.id}>
      <strong>{uiText(rubric.title, language)}</strong>{rubric.appliesWhen?.length ? <span className="plugin-rubric-when"> · {tr(language, "触发词", "Triggers", "Activadores")}: {rubric.appliesWhen.join(", ")}</span> : null}
      <ul>{rubric.criteria.map((criterion) => <li key={criterion.id}><code>{criterion.severity}</code> {criterion.check}</li>)}</ul>
    </li>)}</ul></dd></div>}
    {(item.capabilities.requires?.length ?? 0) > 0 && <div><dt>{copy.requires}</dt><dd>{officialNames(item.capabilities.requires, language)}</dd></div>}
    <div><dt>{copy.source}</dt><dd><code className="plugin-path">{item.source}</code></dd></div>
    <div><dt>{copy.snapshot}</dt><dd><code title={item.digest}>{item.digest.slice(0, 16)}</code></dd></div>
  </dl>;
}

/** Blockers SomniQ itself raises; anything else is a DSH host capability it lacks. */
const LOCAL_BLOCKERS = new Set(["integrity", "approvals", "skill-builtin", "skill-alias", "duplicate-capability", "empty", "requires"]);
/** What a package declares its MCP servers need (somniq.capabilities and the
 *  package env it checks): the package must change, not the host. */
const DECLARATION_BLOCKERS = new Set([
  "capabilities-missing", "capabilities-server", "capabilities-field", "env-key", "env-reserved", "env-overlap", "workspace-file", "runtime-fetch",
]);

function Diagnostics({ item, copy }: { item: PluginPreview; copy: Copy }) {
  if (item.canEnable && item.diagnostics.length === 0) return null;
  const errors = item.diagnostics.filter((diagnostic) => diagnostic.severity === "error");
  const all = (codes: Set<string>) => errors.length > 0 && errors.every((diagnostic) => codes.has(diagnostic.code));
  const declare = all(DECLARATION_BLOCKERS);
  const local = !declare && errors.length > 0 && errors.every((diagnostic) => LOCAL_BLOCKERS.has(diagnostic.code) || DECLARATION_BLOCKERS.has(diagnostic.code));
  const [title, note] = declare ? [copy.blockedDeclareTitle, copy.blockedDeclareNote]
    : local ? [copy.blockedLocalTitle, copy.blockedLocalNote] : [copy.blockedTitle, copy.blockedNote];
  const warn = !item.canEnable || item.diagnostics.some((diagnostic) => diagnostic.severity !== "info");
  return <div className={`plugin-callout ${warn ? "is-warning" : "is-info"}`}>
    <SvgIcon name={warn ? "warning" : "info"} size={15} />
    <div>
      {!item.canEnable && <><strong>{title}</strong><p>{note}</p></>}
      {item.diagnostics.length > 0 && <ul>{item.diagnostics.map((diagnostic, index) =>
        <li key={`${diagnostic.code}-${index}`}><code>{diagnostic.code}</code>
          <span>{diagnostic.code === "approval-required" ? copy.approvalRequired : diagnostic.message}</span></li>)}</ul>}
    </div>
  </div>;
}

function PackageHeading({ item, copy, badge, global, children }: {
  item: PluginPreview; copy: Copy; badge?: "compatible" | "blocked"; global?: boolean; children?: ReactNode;
}) {
  const { scope, base } = splitName(item.name);
  return <div className="plugin-card-copy">
    <div className="plugin-card-title">
      <strong title={item.name}>{scope && <span className="plugin-scope">{scope}</span>}{base}</strong>
      <span className="plugin-version">v{item.version}</span>
      {badge && <span className={`plugin-badge ${badge === "blocked" ? "is-warning" : "is-ok"}`}>{copy[badge]}</span>}
      {global && <span className="plugin-badge is-global"><SvgIcon name="desktop" size={11} />{copy.allProjectsBadge}</span>}
    </div>
    {item.description && <p className="plugin-card-desc">{item.description}</p>}
    <div className="plugin-card-meta"><CapabilityChips item={item} copy={copy} />{children}</div>
  </div>;
}

function healthText(server: PluginMcpStatus, copy: Copy) {
  if (server.health === "connected") return copy.mcpConnected(server.toolCount);
  if (server.health === "failed") return copy.mcpFailed;
  return copy.mcpUnchecked;
}

/** What the last real discovery saw for each MCP server of an approved package. */
function McpHealth({ name, servers, copy, canCheck, checking, onCheck }: {
  name: string; servers: PluginMcpStatus[]; copy: Copy; canCheck: boolean; checking: boolean; onCheck: () => void;
}) {
  return <div className="plugin-health" role="group" aria-label={`${copy.mcpHealth} ${name}`}>
    <ul>{servers.map((server) => <li key={server.name} className={`is-${server.health}`}>
      <span className="plugin-health-dot" aria-hidden="true" />
      <strong title={server.runtimeName}>{server.name}</strong>
      <span>{healthText(server, copy)}</span>
      {server.message && <code title={server.message}>{server.message}</code>}
    </li>)}</ul>
    {canCheck && <button type="button" className="ext-secondary-btn plugin-check-btn" disabled={checking} onClick={onCheck}>
      <SvgIcon name={checking ? "spinner" : "refresh"} size={12} />{checking ? copy.checking : copy.checkMcp}
    </button>}
  </div>;
}

/** The versions upgrades replaced, newest first; any of them can come back. */
function VersionHistory({ projectPath, item, copy, language, busy, onRollback }: {
  projectPath: string; item: InstalledPlugin; copy: Copy; language: Language; busy: boolean; onRollback: (version: PluginVersion, approve: boolean) => void;
}) {
  const [confirming, setConfirming] = useState<string | null>(null);
  // The click approves that version's code, so its changes are shown first.
  const [shown, setShown] = useState<PluginRollbackPreview | null>(null);
  const [shownError, setShownError] = useState("");
  useEffect(() => {
    let live = true;
    setShown(null); setShownError("");
    if (confirming) pluginsRollbackPreview(projectPath, item.name, confirming)
      .then((found) => { if (live) setShown(found); }, (failure) => { if (live) setShownError(String(failure)); });
    return () => { live = false; };
  }, [projectPath, item.name, item.digest, confirming]);
  const history = item.history ?? [];
  const when = (seconds: number) => new Date(seconds * 1000).toLocaleString(languageLocale(language), { dateStyle: "medium", timeStyle: "short" });
  return <ol className="plugin-history" aria-label={copy.history(history.length)}>
    {history.map((version) => <li key={version.digest}>
      <div className="plugin-history-row">
        <span className="plugin-version">v{version.version}</span>
        {version.digest === item.originalDigest && <span className="plugin-badge is-ok">{copy.original}</span>}
        <small>{copy.replacedAt} {when(version.replacedAt)}</small>
        <code title={version.digest}>{version.digest.slice(0, 8)}</code>
        <button type="button" className="ext-secondary-btn plugin-history-btn" disabled={busy} aria-expanded={confirming === version.digest}
          onClick={() => setConfirming((value) => value === version.digest ? null : version.digest)}>
          <SvgIcon name="reset" size={12} />{copy.rollback}
        </button>
      </div>
      {confirming === version.digest && <div className="plugin-confirm is-caution" role="group" aria-label={copy.rollback}>
        <p>{copy.rollbackNote(version.version, item.version)}{item.enabled ? "" : ` ${copy.rollbackStopped}`}</p>
        {shownError ? <p className="plugin-review-note is-error" role="alert">{shownError}</p>
          : !shown ? <p className="plugin-review-note">{copy.rollbackLoading}</p>
            : <>
              {!shown.canEnable && item.enabled && <p>{copy.rollbackBlockedNote}</p>}
              <UpgradeDiff plan={shown.plan} copy={copy} files={shown.files} language={language} />
              <ChangedFiles files={shown.files} language={language} />
            </>}
        <div className="plugin-confirm-actions">
          <button type="button" className="ext-secondary-btn" onClick={() => setConfirming(null)}>{copy.cancel}</button>
          <button type="button" className="ext-primary-btn" disabled={busy || !shown || shown.digest !== version.digest}
            onClick={() => { const approve = item.enabled && Boolean(shown?.canEnable); setConfirming(null); onRollback(version, approve); }}>{copy.confirmRollback}</button>
        </div>
      </div>}
    </li>)}
  </ol>;
}

function InstalledCard({ projectPath, item, copy, language, busy, checking, onToggle, onSetGlobal, onRemove, onCheck, onRepair, onRollback, onApproveFiles }: {
  projectPath: string;
  onApproveFiles: () => void;
  item: InstalledPlugin; copy: Copy; language: Language; busy: boolean; checking: boolean;
  onToggle: () => void; onSetGlobal: (global: boolean) => void; onRemove: () => void; onCheck: () => void; onRepair: () => void;
  onRollback: (version: PluginVersion, approve: boolean) => void;
}) {
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [historyOpen, setHistoryOpen] = useState(false);
  const earlier = item.history?.length ?? 0;
  const [confirming, setConfirming] = useState<"remove" | "enable" | "global" | null>(null);
  const global = item.global === true;
  // Becoming global needs a package already approved and running here.
  const canSetGlobal = global || (item.enabled && item.canEnable);
  const detailsId = useId();
  const lifecycle = lifecycleOf(item);
  const blocked = item.status === "blocked";
  const canToggle = item.enabled || item.canEnable;
  const stateLabel = copy[STATE_LABEL[lifecycle.state]];
  const hint = stateHint(item, lifecycle, copy, language);
  const servers = item.capabilities.mcpServers;
  // Enabling a package that declares MCP servers starts local processes outside
  // the sandbox, so the exact commands are shown before the switch flips.
  const requestToggle = () => {
    if (!item.enabled && servers.length > 0) setConfirming((value) => value === "enable" ? null : "enable");
    else onToggle();
  };
  return <article className={`plugin-card is-${item.enabled ? "enabled" : blocked ? "blocked" : "disabled"} is-state-${lifecycle.state}`} aria-label={item.name}>
    <div className="plugin-card-main">
      <span className="plugin-card-mark" aria-hidden="true">{blocked && !item.enabled ? <SvgIcon name="warning" size={16} /> : monogram(item.name)}</span>
      <PackageHeading item={item} copy={copy} badge={blocked ? "blocked" : undefined} global={global}>
        <button type="button" className="plugin-details-toggle" aria-expanded={detailsOpen} aria-controls={detailsId} onClick={() => setDetailsOpen((value) => !value)}>
          {detailsOpen ? copy.hideDetails : copy.details}<SvgIcon name={detailsOpen ? "chevronUp" : "chevronDown"} size={12} />
        </button>
        {earlier > 0 && !global && <button type="button" className="plugin-details-toggle" aria-expanded={historyOpen} onClick={() => setHistoryOpen((value) => !value)}>
          {historyOpen ? copy.hideHistory : copy.history(earlier)}<SvgIcon name={historyOpen ? "chevronUp" : "chevronDown"} size={12} />
        </button>}
      </PackageHeading>
      <div className="plugin-card-controls">
        <span className={`plugin-state is-${lifecycle.state}`}>{stateLabel}</span>
        <button type="button" role="switch" className="plugin-switch" aria-checked={item.enabled}
          aria-label={`${item.enabled ? copy.disable : copy.enable} ${item.name}`}
          disabled={busy || !canToggle} onClick={requestToggle}><span /></button>
        <button type="button" role="switch" className="plugin-global-switch" aria-checked={global}
          aria-label={global ? copy.globalOffAria(item.name) : copy.globalOnAria(item.name)}
          title={canSetGlobal ? (global ? copy.globalOffTitle : copy.globalOnTitle) : copy.globalNeedsEnabled}
          disabled={busy || !canSetGlobal} aria-expanded={confirming === "global"}
          onClick={() => setConfirming((value) => value === "global" ? null : "global")}>
          <SvgIcon name="desktop" size={12} />{copy.allProjects}
        </button>
        {!global && <button type="button" className="plugin-icon-btn is-danger" aria-label={`${copy.remove} ${item.name}`} title={copy.remove}
          disabled={busy} aria-expanded={confirming === "remove"} onClick={() => setConfirming((value) => value === "remove" ? null : "remove")}><SvgIcon name="trash" size={14} /></button>}
      </div>
    </div>
    {hint && <p className={`plugin-state-hint is-${lifecycle.state}`}>{hint}</p>}
    {global && <p className="plugin-state-hint is-global">{copy.globalHint}</p>}
    {confirming === "global" && <div className="plugin-confirm is-caution" role="group" aria-label={global ? copy.globalOffTitle : copy.globalOnTitle}>
      <div className="plugin-confirm-body">
        <strong><SvgIcon name="desktop" size={14} />{global ? copy.globalOffTitle : copy.globalOnTitle}</strong>
        {!global && servers.length > 0 && <><p>{copy.enableMcpTitle}</p><McpServers servers={servers} copy={copy} language={language} capabilities={item.capabilities} /></>}
        <p>{global ? copy.globalOffNote : copy.globalOnNote}</p>
      </div>
      <div className="plugin-confirm-actions">
        <button type="button" className="ext-secondary-btn" onClick={() => setConfirming(null)}>{copy.cancel}</button>
        <button type="button" className="ext-primary-btn" disabled={busy} onClick={() => { setConfirming(null); onSetGlobal(!global); }}>
          {global ? copy.confirmGlobalOff : copy.confirmGlobalOn}
        </button>
      </div>
    </div>}
    {item.enabled && lifecycle.mcpServers.length > 0 && <McpHealth name={item.name} servers={lifecycle.mcpServers} copy={copy}
      canCheck={item.canEnable} checking={checking} onCheck={onCheck} />}
    {confirming === "enable" && <div className="plugin-confirm is-caution" role="group" aria-label={`${copy.enable} ${item.name}`}>
      <div className="plugin-confirm-body">
        <strong><SvgIcon name="warning" size={14} />{copy.enableMcpTitle}</strong>
        <McpServers servers={servers} copy={copy} language={language} capabilities={item.capabilities} />
        <p>{copy.enableMcpNote}</p>
      </div>
      <div className="plugin-confirm-actions">
        <button type="button" className="ext-secondary-btn" onClick={() => setConfirming(null)}>{copy.cancel}</button>
        <button type="button" className="ext-primary-btn" disabled={busy} onClick={() => { setConfirming(null); onToggle(); }}>{copy.confirmEnable}</button>
      </div>
    </div>}
    {confirming === "remove" && <div className="plugin-confirm" role="group" aria-label={`${copy.remove} ${item.name}`}>
      <p>{copy.confirmRemove}</p>
      <div className="plugin-confirm-actions">
        <button type="button" className="ext-secondary-btn" onClick={() => setConfirming(null)}>{copy.cancel}</button>
        <button type="button" className="plugin-danger-btn" disabled={busy} onClick={onRemove}>{copy.confirm}</button>
      </div>
    </div>}
    <Diagnostics item={item} copy={copy} />
    {projectPath && <WorkspaceFilesNotice item={item} projectPath={projectPath} language={language} busy={busy} onApprove={onApproveFiles} />}
    {pluginNeedsRepair(item) && <div className="plugin-repair">
      <button type="button" className="ext-secondary-btn" title={copy.askAiFixHint} onClick={onRepair}>
        <SvgIcon name="sparkle" size={13} />{copy.askAiFix}
      </button>
    </div>}
    {detailsOpen && <PackageDetails item={item} copy={copy} language={language} id={detailsId} />}
    {historyOpen && earlier > 0 && !global && <VersionHistory projectPath={projectPath} item={item} copy={copy} language={language} busy={busy} onRollback={onRollback} />}
  </article>;
}

function Changes({ change, extra }: { change: ListChange; extra?: string[] }) {
  return <span className="plugin-diff-items">
    {change.added.map((value) => <code key={`+${value}`} className="is-added">+ {value}</code>)}
    {change.removed.map((value) => <code key={`-${value}`} className="is-removed">− {value}</code>)}
    {extra?.map((value) => <code key={`~${value}`} className="is-changed">~ {value}</code>)}
  </span>;
}

/** What the new version adds or drops against the installed (approved) one. */
function UpgradeDiff({ plan, copy, files, language }: { plan: PluginUpgradePlan; copy: Copy; files?: PackageFileChange[] | null; language: Language }) {
  const { diff } = plan;
  const title = plan.currentEnabled ? copy.diffApproved : copy.diffInstalled;
  const envChanged = [...new Set(diff.mcpServers.flatMap((server) => server.envChanged))];
  const rows: [string, ListChange, string[]?][] = [
    [copy.skills, diff.skills], [copy.ui, diff.uiPanels], [copy.rubrics, diff.reviewRubrics ?? { added: [], removed: [] }], [copy.commands, diff.commands], [copy.envKeys, diff.envKeys, envChanged],
  ];
  const shown = rows.filter(([, change, extra]) => change.added.length + change.removed.length + (extra?.length ?? 0) > 0);
  return <div className="plugin-diff" role="group" aria-label={title}>
    <strong>{title}</strong>
    {shown.length === 0 && !diff.changed ? <p>{files?.length ? copy.codeOnly(files.length) : copy.noChanges}</p> : <dl className="plugin-details">
      {shown.map(([label, change, extra]) => <div key={label}><dt>{label}</dt><dd><Changes change={change} extra={extra} /></dd></div>)}
    </dl>}
    {/* What each server's declaration gains (highlighted) or drops. */}
    {diff.mcpServers.map((server) => <CapabilityChanges key={server.name} server={server.name} changes={server.capabilities} language={language} />)}
  </div>;
}

function UpgradePreview({ projectPath, preview, plan, copy, language, busy, onCancel, onUpgrade }: {
  projectPath: string; preview: PluginImportPreview; plan: PluginUpgradePlan; copy: Copy; language: Language; busy: boolean;
  onCancel: () => void; onUpgrade: (approve: boolean) => void;
}) {
  // Every changed file, read from the draft checked against this preview's digest.
  const [files, setFiles] = useState<PackageFileChange[] | null>(null);
  const [filesError, setFilesError] = useState("");
  useEffect(() => {
    let live = true;
    setFiles(null); setFilesError("");
    if (plan.change !== "identical") pluginsDraftChanges(projectPath, preview.source, preview.digest)
      .then((found) => { if (live) setFiles(found); }, (failure) => { if (live) setFilesError(String(failure)); });
    return () => { live = false; };
  }, [projectPath, preview.source, preview.digest, plan.change]);
  const identical = plan.change === "identical";
  const approve = plan.currentEnabled && preview.canEnable;
  const action = approve ? copy.upgradeApprove : plan.currentEnabled ? copy.upgradeAndDisable : copy.upgradeKeepDisabled;
  const note = identical ? copy.identicalNote : approve ? copy.upgradeApproveNote : plan.currentEnabled ? copy.upgradeBlockedNote : copy.upgradeDisabledNote;
  return <div className="plugin-import-preview">
    <span className="plugin-import-kicker">{copy.upgradeKicker}</span>
    <article className={`plugin-card is-preview${preview.canEnable ? "" : " is-blocked"}`} aria-label={preview.name}>
      <div className="plugin-card-main">
        <span className="plugin-card-mark" aria-hidden="true">{monogram(preview.name)}</span>
        <PackageHeading item={preview} copy={copy} badge={preview.canEnable ? "compatible" : "blocked"}>
          <span className="plugin-upgrade-versions">{copy.installedVersion} v{plan.currentVersion} → v{preview.version} · {copy.change[plan.change]}</span>
        </PackageHeading>
      </div>
      <Diagnostics item={preview} copy={copy} />
      {!identical && <UpgradeDiff plan={plan} copy={copy} files={files} language={language} />}
      {!identical && <ChangedFiles files={files} error={filesError} language={language} />}
      <PackageDetails item={preview} copy={copy} language={language} />
    </article>
    <div className="plugin-import-actions">
      <p><SvgIcon name="shieldCheck" size={13} />{note}</p>
      <div>
        <button type="button" className="ext-secondary-btn" disabled={busy} onClick={onCancel}>{copy.cancel}</button>
        {!identical && <button type="button" className="ext-primary-btn" disabled={busy} onClick={() => onUpgrade(approve)}>{busy ? copy.working : action}</button>}
      </div>
    </div>
  </div>;
}

export default function PluginPackages({ projectPath, language, onChanged }: {
  projectPath: string | undefined;
  language: Language;
  onChanged: () => void;
}) {
  const copy = COPY[language];
  const [packages, setPackages] = useState<InstalledPlugin[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [checking, setChecking] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [importOpen, setImportOpen] = useState(false);
  const [source, setSource] = useState("");
  const [preview, setPreview] = useState<PluginImportPreview | null>(null);
  const epoch = useRef(0);
  const sourceInput = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    const request = ++epoch.current;
    setPackages([]); setPreview(null); setSource(""); setError(""); setBusy(false); setChecking(null); setImportOpen(false);
    if (!projectPath) { setLoading(false); return; }
    setLoading(true);
    pluginsList(projectPath).then((items) => {
      if (epoch.current === request) setPackages(items);
    }).catch((failure: unknown) => {
      if (epoch.current === request) setError(String(failure));
    }).finally(() => { if (epoch.current === request) setLoading(false); });
    return () => { ++epoch.current; };
  }, [projectPath]);

  useEffect(() => { if (importOpen) sourceInput.current?.focus(); }, [importOpen]);

  // An agent's PluginManager call or an approval card in the Chat changed
  // this project's plugins: show what is installed now.
  useEffect(() => {
    if (!projectPath) return;
    bridgeBackendPluginChanges();
    const changed = (event: Event) => {
      if (!samePluginProject((event as CustomEvent<string>).detail, projectPath)) return;
      const request = epoch.current;
      pluginsList(projectPath).then((items) => {
        if (epoch.current === request) setPackages(items);
      }).catch(() => undefined);
    };
    window.addEventListener(PLUGINS_CHANGED_EVENT, changed);
    return () => window.removeEventListener(PLUGINS_CHANGED_EVENT, changed);
  }, [projectPath]);

  async function act(action: () => Promise<void>) {
    const request = epoch.current;
    setBusy(true); setError("");
    try { await action(); }
    catch (failure) { if (epoch.current === request) setError(String(failure)); }
    finally { if (epoch.current === request) setBusy(false); }
  }

  function bound(action: () => Promise<void>) { void act(action); }

  const replace = (result: InstalledPlugin) =>
    setPackages((items) => items.map((entry) => entry.name === result.name ? result : entry));

  function openImport() { setImportOpen(true); setError(""); }
  function closeImport() { setImportOpen(false); setPreview(null); }

  function downloadJournal() {
    if (!projectPath || busy) return;
    const request = epoch.current;
    bound(async () => {
      const result = await pluginsDownloadJournal(projectPath);
      if (epoch.current !== request) return;
      setSource(result.source);
      setPreview(result);
      setImportOpen(true);
    });
  }

  function inspect() {
    if (!projectPath) return;
    const request = epoch.current;
    setPreview(null);
    bound(async () => {
      const result = await pluginsPreview(projectPath, source.trim());
      if (epoch.current === request) setPreview(result);
    });
  }

  function finishImport() { setPreview(null); setSource(""); setImportOpen(false); onChanged(); }

  function install() {
    if (!projectPath || !preview) return;
    const request = epoch.current;
    bound(async () => {
      const result = await pluginsInstall(projectPath, preview.source, preview.digest);
      if (epoch.current !== request) return;
      setPackages((items) => [...items, result].sort((a, b) => a.name.localeCompare(b.name)));
      finishImport();
    });
  }

  function upgrade(approve: boolean) {
    const plan = preview?.upgrade;
    if (!projectPath || !preview || !plan) return;
    const request = epoch.current;
    bound(async () => {
      const result = await pluginsUpgrade(projectPath, preview.source, preview.digest, plan.currentDigest, approve);
      if (epoch.current !== request) return;
      replace(result);
      finishImport();
    });
  }

  function toggle(item: InstalledPlugin) {
    if (!projectPath) return;
    const request = epoch.current;
    bound(async () => {
      // Turning it on approves the project files as this view showed them.
      const result = await pluginsSetEnabled(projectPath, item.name, !item.enabled, item.digest, item.enabled ? null : item.workspaceFilesDigest);
      if (epoch.current !== request) return;
      replace(result); onChanged();
    });
  }

  /** Approve the project files' new contents, exactly as this view showed them. */
  function approveFiles(item: InstalledPlugin) {
    if (!projectPath) return;
    const request = epoch.current;
    bound(async () => {
      const result = await pluginsSetEnabled(projectPath, item.name, true, item.digest, item.workspaceFilesDigest);
      if (epoch.current !== request) return;
      replace(result); onChanged();
    });
  }

  function setGlobal(item: InstalledPlugin, global: boolean) {
    if (!projectPath) return;
    const request = epoch.current;
    bound(async () => {
      const result = await pluginsSetGlobal(projectPath, item.name, global, item.digest);
      if (epoch.current !== request) return;
      replace(result); onChanged();
    });
  }

  function remove(item: InstalledPlugin) {
    if (!projectPath) return;
    const request = epoch.current;
    bound(async () => {
      await pluginsRemove(projectPath, item.name, item.digest);
      if (epoch.current !== request) return;
      setPackages((items) => items.filter((entry) => entry.name !== item.name)); onChanged();
    });
  }

  /** Put back an earlier version; a running package keeps running on it when
   *  the user approved it after seeing what it changes. */
  function rollback(item: InstalledPlugin, version: PluginVersion, approve: boolean) {
    if (!projectPath) return;
    const request = epoch.current;
    bound(async () => {
      const result = await pluginsRollback(projectPath, item.name, version.digest, item.digest, approve);
      if (epoch.current !== request) return;
      replace(result); onChanged();
    });
  }

  /** A connection check can take a while; it holds only its own card. */
  function checkMcp(item: InstalledPlugin) {
    if (!projectPath) return;
    const request = epoch.current;
    setChecking(item.name); setError("");
    pluginsCheckMcp(projectPath, item.name).then((result) => {
      if (epoch.current === request) replace(result);
    }).catch((failure: unknown) => {
      if (epoch.current === request) setError(String(failure));
    }).finally(() => { if (epoch.current === request) setChecking(null); });
  }

  function refresh() {
    if (!projectPath) return;
    const request = epoch.current;
    bound(async () => {
      const items = await pluginsList(projectPath);
      if (epoch.current === request) setPackages(items);
    });
  }

  const enabledCount = packages.filter((item) => item.enabled).length;

  /** Open a new chat with a draft in its composer; nothing is sent. */
  function askAi(draft: string) {
    const { setPendingNewChatDraft, setTab } = useStore.getState();
    setPendingNewChatDraft(draft);
    setTab("chat");
  }

  return <section className="ext-section plugin-packages" aria-label={copy.title} aria-busy={busy || loading}>
    <div className="ext-section-head">
      <div>
        <span className="ext-section-kicker">{copy.scope}</span>
        <h2>{copy.title}{packages.length > 0 && <span className="plugin-count" title={`${enabledCount} / ${packages.length} ${copy.enabled}`}>{enabledCount}/{packages.length}</span>}</h2>
        <p className="ext-section-sub">{copy.description}</p>
      </div>
      <div className="plugin-head-actions">
        <button type="button" className="ext-secondary-btn plugin-icon-only" disabled={busy || loading || !projectPath} onClick={refresh} aria-label={copy.refresh} title={copy.refresh}><SvgIcon name={busy ? "spinner" : "refresh"} size={14} /></button>
        <button type="button" className="ext-secondary-btn" disabled={!projectPath} title={copy.askAiCreateHint}
          onClick={() => askAi(pluginCreationDraft(language))}><SvgIcon name="sparkle" size={14} />{copy.askAiCreate}</button>
        <button type="button" className="ext-secondary-btn" disabled={busy || loading || !projectPath || importOpen} onClick={openImport}><SvgIcon name="plus" size={14} />{copy.add}</button>
      </div>
    </div>
    {error && <div className="plugin-callout is-error" role="alert">
      <SvgIcon name="error" size={15} />
      <div><strong>{copy.loadFailed}</strong><p>{error}</p></div>
      <button type="button" className="ext-secondary-btn" disabled={busy} onClick={refresh}>{copy.retry}</button>
    </div>}
    {!projectPath ? <div className="plugin-empty"><span className="plugin-empty-mark" aria-hidden="true"><SvgIcon name="folder" size={20} /></span><p>{copy.noProject}</p></div> : <>
      {"__TAURI_INTERNALS__" in window && !loading && !importOpen && !packages.some(item => item.name === "@local/journal-advisor") &&
        <article className="plugin-card plugin-official-download">
          <span className="plugin-card-mark" aria-hidden="true"><SvgIcon name="library" size={18} /></span>
          <div>
            <strong>{tr(language, "选刊助手", "Journal Advisor", "Buscador de revistas")} · SomniQ</strong>
            <p>{tr(language,
              "Go / Plus / Pro 会员专用。每次成功查询 0.01（1 积分），含零结果。下载插件不收费，不含期刊库。",
              "Go / Plus / Pro only. Each successful search costs 0.01 (1 credit), even with no results. Free plugin download, no catalog included.",
              "Solo Go / Plus / Pro. Cada búsqueda correcta cuesta 0.01 (1 crédito), incluso sin resultados. Descarga gratuita sin catálogo.")}</p>
          </div>
          <button type="button" className="ext-secondary-btn" disabled={busy} onClick={downloadJournal}>
            <SvgIcon name="download" size={14} />{tr(language, "下载并预览", "Download and preview", "Descargar y revisar")}
          </button>
        </article>}
      {importOpen && <div className="plugin-import" role="group" aria-label={copy.importTitle}>
        <div className="plugin-import-head">
          <span className="plugin-import-mark" aria-hidden="true"><SvgIcon name="folder" size={16} /></span>
          <div><strong>{copy.importTitle}</strong><p>{copy.importHint}</p></div>
          <button type="button" className="plugin-icon-btn" aria-label={copy.close} title={copy.close} disabled={busy} onClick={closeImport}><SvgIcon name="close" size={14} /></button>
        </div>
        <label htmlFor="plugin-package-source">{copy.path}</label>
        <form className="plugin-import-row" onSubmit={(event) => { event.preventDefault(); if (!busy && source.trim()) inspect(); }}>
          <input id="plugin-package-source" ref={sourceInput} value={source} disabled={busy} placeholder={copy.placeholder} spellCheck={false}
            onChange={(event) => { setSource(event.target.value); setPreview(null); }} />
          {"__TAURI_INTERNALS__" in window && <button type="button" className="ext-secondary-btn" disabled={busy} onClick={() => {
            const request = epoch.current;
            bound(async () => {
              const directory = await open({ directory: true, multiple: false });
              if (typeof directory === "string" && epoch.current === request) { setSource(directory); setPreview(null); }
            });
          }}><SvgIcon name="folder" size={14} />{copy.browse}</button>}
          <button type="submit" className="ext-secondary-btn" disabled={busy || !source.trim()}>{busy && !preview ? copy.working : copy.preview}</button>
        </form>
        {preview && preview.upgrade && projectPath && <UpgradePreview projectPath={projectPath} preview={preview} plan={preview.upgrade} copy={copy} language={language}
          busy={busy} onCancel={closeImport} onUpgrade={upgrade} />}
        {preview && !preview.upgrade && <div className="plugin-import-preview">
          <span className="plugin-import-kicker">{copy.previewKicker}</span>
          <article className={`plugin-card is-preview${preview.canEnable ? "" : " is-blocked"}`} aria-label={preview.name}>
            <div className="plugin-card-main">
              <span className="plugin-card-mark" aria-hidden="true">{monogram(preview.name)}</span>
              <PackageHeading item={preview} copy={copy} badge={preview.canEnable ? "compatible" : "blocked"} />
            </div>
            <Diagnostics item={preview} copy={copy} />
            <PackageDetails item={preview} copy={copy} language={language} />
          </article>
          <div className="plugin-import-actions">
            <p><SvgIcon name="shieldCheck" size={13} />{copy.previewNote}</p>
            <div>
              <button type="button" className="ext-secondary-btn" disabled={busy} onClick={closeImport}>{copy.cancel}</button>
              <button type="button" className="ext-primary-btn" disabled={busy} onClick={install}>{busy ? copy.working : copy.install}</button>
            </div>
          </div>
        </div>}
      </div>}
      {loading ? <div className="plugin-list" role="status" aria-label={copy.loading}>
        <div className="plugin-skeleton" /><div className="plugin-skeleton" />
      </div> : packages.length === 0 ? !importOpen && <div className="plugin-empty">
        <span className="plugin-empty-mark" aria-hidden="true"><SvgIcon name="grid" size={20} /></span>
        <strong>{copy.emptyTitle}</strong>
        <p>{copy.empty}</p>
        <div className="plugin-empty-actions">
          <button type="button" className="ext-secondary-btn" disabled={busy} onClick={openImport}><SvgIcon name="folder" size={14} />{copy.emptyAction}</button>
          <button type="button" className="ext-secondary-btn" title={copy.askAiCreateHint}
            onClick={() => askAi(pluginCreationDraft(language))}><SvgIcon name="sparkle" size={14} />{copy.askAiCreate}</button>
        </div>
      </div> : <div className="plugin-list">
        {packages.map((item) => <InstalledCard key={item.name} projectPath={projectPath ?? ""} item={item} copy={copy} language={language} busy={busy}
          checking={checking === item.name} onToggle={() => toggle(item)} onSetGlobal={(global) => setGlobal(item, global)}
          onRemove={() => remove(item)} onCheck={() => checkMcp(item)}
          onRepair={() => askAi(pluginRepairDraft(item, projectPath, language))} onRollback={(version, approve) => rollback(item, version, approve)} onApproveFiles={() => approveFiles(item)} />)}
      </div>}
      {packages.length > 0 && <p className="plugin-footnote"><SvgIcon name="info" size={13} />{copy.nextRun}</p>}
    </>}
  </section>;
}
