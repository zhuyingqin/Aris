// What each UI panel of a package can do, as the approval cards tell the user:
// the Chat card and the Plugins page say the same thing in the same words.
import type { UiPanelChat, UiPanelTool, UiText } from "../api/plugins";
import { tr } from "../language";
import type { Language } from "../store";
import { uiText } from "./useChatPluginPanels";

export interface PanelCapability {
  id?: string;
  slot?: string;
  widgets?: number | readonly unknown[];
  title: UiText;
  /** An approval card says whether there is a page; an installed panel names its file. */
  page?: boolean | string;
  web?: string | null;
  proposeTasks?: boolean;
  chat?: UiPanelChat;
  tools?: UiPanelTool[];
}

// The released 0.9.0 package uses a legacy web address as its panel ID.
// An unrelated package or a split view is still an ordinary untrusted web panel.
export function isJournalPanel(name: string | undefined, panel: PanelCapability): boolean {
  const count = typeof panel.widgets === "number" ? panel.widgets : panel.widgets?.length;
  return name === "@local/journal-advisor" && panel.id === "journals" && panel.slot === "nav.page"
    && panel.web === "https://ensuanx.com/journals.html" && !panel.page && count === 0;
}

/** Each panel's title with what it runs, embeds or may ask for. A page may
 *  use the network like any web page: the card says it can send what it sees
 *  (its panel's data, its tools' output) elsewhere, and that code it loads
 *  from the network is not part of what the user reviews. */
export function panelCapabilityNotes(panels: PanelCapability[], language: Language, packageName?: string): string[] {
  return panels.map((panel) => {
    let note = uiText(panel.title, language);
    if (panel.page) {
      note += tr(language,
        "（自绘页面：运行插件自带的页面代码，可以联网，能把本面板的数据和本插件工具的输出发到外部；它从网上加载的代码不在本次审阅范围内）",
        " (own page: runs the package's page code; it can use the network and send this panel's data and the package's tool output elsewhere; code it loads from the network is not part of this review)",
        " (página propia: ejecuta el código de página del paquete; puede usar la red y enviar a otro lugar los datos de este panel y la salida de las herramientas del paquete; el código que cargue de la red no forma parte de esta revisión)");
    }
    if (isJournalPanel(packageName, panel)) {
      note += tr(language,
        "（桌面插件，仅向服务器发送检索词与筛选条件。Go、Plus、Pro 每次成功查询 0.01，含零结果）",
        " (desktop plugin: sends only search terms and filters. Go, Plus or Pro, 0.01 per successful search including zero matches)",
        " (plugin de escritorio: solo envía términos y filtros. Go, Plus o Pro, 0.01 por consulta correcta, incluso sin resultados)");
    } else if (panel.web) {
      note += tr(language, `（嵌入网页：${panel.web}）`, ` (embeds the web page ${panel.web})`, ` (incrusta la página web ${panel.web})`);
    }
    if (panel.proposeTasks) {
      note += tr(language,
        "（可提议后台任务，每次都需你确认）",
        " (may propose background tasks; you confirm each one)",
        " (puede proponer tareas en segundo plano; confirmas cada una)");
    }
    // What the page may do with the conversation: each switch, in words.
    const chat = panel.chat ?? {};
    if (chat.ask) {
      note += tr(language,
        "（点击后可向当前对话发消息并读取回复）",
        " (after your click, may send a message to the current conversation and read the reply)",
        " (tras tu clic, puede enviar un mensaje a la conversación actual y leer la respuesta)");
    }
    if (chat.session) {
      note += tr(language,
        "（可读取当前对话的任务计划和最后一条回复）",
        " (may read the current conversation's task plan and last reply)",
        " (puede leer el plan de tareas y la última respuesta de la conversación actual)");
    }
    if (chat.events) {
      note += tr(language,
        "（可推送插件更新，你会看到，下一轮对话会把它作为数据读入）",
        " (may post plugin updates, which you see and the next turn reads as data)",
        " (puede publicar actualizaciones del plugin, que ves y el siguiente turno lee como datos)");
    }
    const tools = panel.tools ?? [];
    if (tools.length) {
      // These run the package's own programs on this computer when clicked,
      // with no conversation in between: the card names each one.
      const names = tools.map((tool) => tool.name);
      const auto = tools.filter((tool) => tool.auto).map((tool) => tool.name);
      note += tr(language,
        `（点按钮可不经对话直接运行本插件的工具：${names.join("、")}`,
        ` (a click runs this package's tools directly, with no conversation: ${names.join(", ")}`,
        ` (un clic ejecuta directamente, sin conversación, las herramientas de este paquete: ${names.join(", ")}`);
      if (auto.length) {
        note += tr(language,
          `；其中 ${auto.join("、")} 页面可自行运行，不需要你点击`,
          `; the page may run ${auto.join(", ")} by itself, without your click`,
          `; la página puede ejecutar ${auto.join(", ")} por sí sola, sin tu clic`);
      }
      note += tr(language, "）", ")", ")");
    }
    return note;
  });
}
