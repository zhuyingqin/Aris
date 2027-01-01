// A plugin page that draws itself: the package's HTML in a sandboxed frame,
// and the only bridge it has to the app. The page may use the network like
// any web page; it reaches the app only through this bridge: its own panel's
// data, a prompt for the composer, a project file or page to open, its height,
// its package's declared tools and task proposals. A call that is refused is
// rejected with the reason, so the page (and the agent that wrote it) can see why.
import { useCallback, useEffect, useRef, useState } from "react";
import { PLUGIN_PAGE_EVENT, PLUGIN_PANEL_CHANGED_EVENT, pluginsDraftPage, pluginsEventsPost, type PluginPageEvent, pluginsUiCancelTool, pluginsUiPage, pluginsUiRunTool, pluginsUiStateGet, pluginsUiStateUpdate, samePluginProject, type ActiveUiPanel, type PluginPanelChange, type UiPanel, type UiPanelState, type UiPanelTool } from "../api/plugins";
import type { Language } from "../store";
import { hasNativeBackend } from "../api/transport";
import { onWorkTaskChanged, workTaskList } from "../api/tauri";
import { pluginTaskRecords, type PluginTaskRecord } from "./pluginTaskRecords";
import { PLUGIN_PAGE_SANDBOX, pluginPageDocument, type PluginPageTheme } from "./pluginPageDocument";
import PluginTaskProposal, { MAX_TASK_PROMPT_CHARS, MAX_TASK_TITLE_CHARS, type TaskOutcome, type TaskProposal } from "./PluginTaskProposal";
import { pluginTextLanguage, uiText, type PluginPageAction } from "./useChatPluginPanels";
import { askChat, currentChatSession, onChatSession, type PluginChatSession } from "../chat/pluginChatBridge";

const COPY = {
  cn: { loading: "正在打开页面…", retry: "重新加载", isolation: "无法隔离这个页面，已停止运行它。" },
  en: { loading: "Opening page…", retry: "Reload", isolation: "This page could not be isolated, so it was not run." },
  es: { loading: "Abriendo página…", retry: "Recargar", isolation: "No se pudo aislar esta página, así que no se ejecutó." },
};
const MAX_PROMPT_CHARS = 4000;
/** After the user declines a proposal, the page waits this long before it may
 *  ask again, longer than a click in the page counts as one (5 s). */
export const TASK_DECLINE_COOLDOWN_MS = 6000;
/** Tool runs one page may have going at once (a long one and a status check). */
export const MAX_PAGE_TOOL_RUNS = 2;
/** Calls one `somniq.tool` run may make; the backend holds the same limit. */
export const MAX_PAGE_TOOL_CALLS = 8;
/** Runs a page may start without the user's click in one minute: a status
 *  check now and then, not a loop that keeps a server busy. */
export const MAX_UNASKED_TOOL_RUNS_PER_MINUTE = 12;
/** The least time between two of a page's prompt / open-file / open-panel requests. */
export const PAGE_ACTION_INTERVAL_MS = 1000;
/** Updates one page may post in a minute (`somniq.notify`). */
export const MAX_PAGE_NOTIFY_PER_MINUTE = 6;
const MAX_ASK_CHARS = 4000;
const MAX_PATH_CHARS = 1024;
const THEME_TOKENS = { bg: "--bg-1", surface: "--bg-2", raised: "--bg-3", border: "--border", text: "--text", muted: "--text-dim", accent: "--accent" };

function readTheme(): PluginPageTheme {
  const root = window.document.documentElement;
  const style = getComputedStyle(root);
  return {
    mode: root.dataset.theme === "light" ? "light" : "dark",
    colors: Object.fromEntries(Object.entries(THEME_TOKENS).map(([name, token]) => [name, style.getPropertyValue(token).trim()])),
    font: style.getPropertyValue("--font-sans").trim(),
  };
}

/** Every declared widget's value by id, whichever store the host keeps it in. */
function pageData(panel: Pick<UiPanel, "widgets">, state: UiPanelState): Record<string, unknown> {
  return Object.fromEntries(panel.widgets.map((widget) => [widget.id,
    widget.type === "todo-list" ? state.todoLists[widget.id] ?? [] : widget.type === "notes" ? state.notes[widget.id] ?? "" : state.data?.[widget.id] ?? null]));
}

const PANEL_ID = /^[A-Za-z0-9_-]{1,64}$/;
/** The heights a glance in the project summary may ask for. */
export const GLANCE_HEIGHT = { min: 40, max: 320 };
/** The most a page's localStorage keeps, in UTF-16 code units (the bootstrap holds 1 MiB). */
const MAX_PAGE_STORAGE_CHARS = 1_100_000;

/** Where a page is drawn. `split` is the page's half of a page shared with a web site. */
export type PluginPageRegion = "page" | "split" | "sidebar" | "brief";

function regionOf(panel: Pick<UiPanel, "slot">, region?: PluginPageRegion): PluginPageRegion {
  if (region) return region;
  return panel.slot === "chat.brief" ? "brief" : panel.slot === "chat.sidebar" ? "sidebar" : "page";
}

/** What the host draws around the page, so the page does not draw it again. */
function hostDraws(panel: Pick<ActiveUiPanel, "web">, region: PluginPageRegion): string[] {
  if (region === "brief") return ["title"];
  if (region === "sidebar") return ["title", "icon"];
  const own = ["title", "icon", "pluginName", "editButton"];
  return panel.web ? [...own, "webAddress", "webReload", "webOpenInBrowser", "divider"] : own;
}

function storageKey(pluginName: string, panelId: string, projectPath: string, sessionId: string) {
  return `somniq-plugin-page-storage:${pluginName}:${panelId}:${projectPath}:${sessionId}`;
}

function readStorage(key: string): Record<string, string> {
  try {
    const value = JSON.parse(window.localStorage?.getItem(key) ?? "{}") as unknown;
    if (!value || typeof value !== "object" || Array.isArray(value)) return {};
    return Object.fromEntries(Object.entries(value as Record<string, unknown>).filter(([, item]) => typeof item === "string")) as Record<string, string>;
  } catch {
    return {};
  }
}

const EMPTY_STATE: UiPanelState = { revision: 0, todoLists: {}, notes: {}, data: {} };

/** Something a page ran into: a console error, or a call the host refused. */
export interface PluginPageReport { kind: "console" | "refused"; text: string; method?: string }

export default function PluginPageFrame({ panel, store, projectPath, language, onAction, onResize, region: regionProp, sessionId = "", draft, onReport }: {
  panel: ActiveUiPanel; projectPath: string; language: Language; onAction: (action: PluginPageAction) => void;
  /** The panel whose data the page reads and writes (its `dataPanel`); the panel itself by default. */
  store?: ActiveUiPanel;
  /** The page asked for a height; only a frame sized by its page passes this. Returns the height given. */
  onResize?: (height: number) => number | void;
  /** Where the frame is drawn; from the panel's slot by default. */
  region?: PluginPageRegion;
  /** The conversation a session-scoped panel belongs to; "" for a project panel. */
  sessionId?: string;
  /** Try a draft before approving it: the page comes from the draft (checked
   *  against the digest the card shows), starts from the project's real data,
   *  and keeps every change in memory. Nothing is saved and no action runs. */
  draft?: { source: string; digest: string };
  /** Errors and refused calls, for a preview rendered for the agent. */
  onReport?: (report: PluginPageReport) => void;
}) {
  const copy = COPY[language];
  const shell = useRef<HTMLIFrameElement>(null);
  // Separate tokens for page->host (`channel`) and host->page (`inChannel`) so
  // untrusted page scripts observing incoming `message` events cannot learn
  // `channel` and forge `gesture: true` calls.
  const channel = useRef("");
  const inChannel = useRef("");
  const state = useRef<UiPanelState | null>(null);
  // One write at a time: each needs the revision the one before it produced.
  const writes = useRef<Promise<unknown>>(Promise.resolve());
  const act = useRef(onAction); act.current = onAction;
  const resize = useRef(onResize); resize.current = onResize;
  const reportTo = useRef(onReport); reportTo.current = onReport;
  // The panel list is re-read on every window focus; only a new package
  // version (its digest) is a reason to load the page again.
  const declared = useRef<Pick<UiPanel, "widgets">>(store ?? panel); declared.current = store ?? panel;
  // A draft's own declarations, and what trying it has written so far.
  const drafted = useRef<{ shape: Pick<UiPanel, "widgets">; storeId: string } | null>(null);
  const tried = useRef<Record<string, unknown> | null>(null);
  const shape = () => drafted.current?.shape ?? declared.current;
  const [source, setSource] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  // A task the page proposed, waiting for the user; the page's call waits with it.
  const [proposal, setProposal] = useState<TaskProposal | null>(null);
  const asking = useRef<((outcome: TaskOutcome) => void) | null>(null);
  /** When the user last declined this page's proposal. */
  const declinedAt = useRef(0);
  const policy = useRef<{ proposeTasks: boolean; title: string; projectScope: boolean; tools: UiPanelTool[]; ask: boolean; session: boolean; events: boolean }>({ proposeTasks: false, title: "", projectScope: false, tools: [], ask: false, session: false, events: false });
  policy.current = {
    proposeTasks: panel.proposeTasks === true, title: uiText(panel.title, language), projectScope: (store ?? panel).scope === "project", tools: panel.tools ?? [],
    ask: panel.chat?.ask === true, session: panel.chat?.session === true, events: panel.chat?.events === true,
  };
  /** The conversation as a `chat.session` page sees it: only one of this page's project, with local `projectPath` stripped. */
  const sessionView = (): Omit<PluginChatSession, "projectPath"> | null => {
    const session = currentChatSession();
    if (!session || !samePluginProject(session.projectPath, projectPath)) return null;
    const { projectPath: _omit, ...publicView } = session;
    return publicView;
  };
  /** When the page last posted updates. */
  const notified = useRef<number[]>([]);
  /** The page has a question in the conversation. */
  const askingChat = useRef(false);
  /** Tool runs this page has going, by run id. */
  const toolRuns = useRef(new Set<string>());
  /** When the page last started runs without the user's click. */
  const unaskedRuns = useRef<number[]>([]);
  /** When the page last filled the composer or opened a file or page. */
  const lastSwitch = useRef(0);
  const { pluginName, id: pageId } = panel;
  // The data lives with the store panel; the page's files with this one.
  const panelId = store?.id ?? pageId;
  const region = regionOf(panel, regionProp);
  /** What the page is told about where it is; sizes are filled in once the frame is laid out. */
  const context = useRef({ width: 0, height: 0 });
  const contextOf = () => ({
    panel: { id: pageId, slot: panel.slot, web: panel.web ?? null, webLayout: panel.webLayout ?? null, tools: (panel.tools ?? []).map((tool) => tool.name) },
    region: { kind: region, width: context.current.width, height: context.current.height, resizable: Boolean(onResize) },
    hostDraws: hostDraws(panel, region),
  });
  const contextRef = useRef(contextOf); contextRef.current = contextOf;
  const storeKey = storageKey(pluginName, pageId, projectPath, sessionId);

  const load = useCallback(async () => {
    if (draft) {
      if (tried.current) return tried.current;
      // The installed version may not have this panel yet: start empty then.
      const real = await pluginsUiStateGet(projectPath, pluginName, drafted.current?.storeId ?? panelId, sessionId).catch(() => EMPTY_STATE);
      tried.current = pageData(shape(), real);
      return tried.current;
    }
    state.current = await pluginsUiStateGet(projectPath, pluginName, panelId, sessionId);
    return pageData(shape(), state.current);
    // `draft` is fixed for a mounted frame, so it is not a dependency.
  }, [projectPath, pluginName, panelId, sessionId]);
  /** The page's window: the one frame inside the shell. Never the shell, which runs nothing. */
  const page = useCallback((): Window | null => {
    try { return (shell.current?.contentWindow as (Window & Record<number, Window>) | null | undefined)?.[0] ?? null; } catch { return null; }
  }, []);
  const send = useCallback((message: Record<string, unknown>) => {
    const target = page();
    if (!target) return false;
    target.postMessage({ ...message, channel: inChannel.current }, "*");
    return true;
  }, [page]);

  useEffect(() => {
    let live = true;
    channel.current = crypto.randomUUID();
    inChannel.current = crypto.randomUUID();
    setSource(null); setError("");
    const opened = draft
      ? pluginsDraftPage(projectPath, draft.source, draft.digest, pageId).then(async (found) => {
        drafted.current = { shape: found.store ?? found.panel, storeId: found.store?.id ?? found.panel.id };
        tried.current = null;
        return [found.page, await load()] as const;
      })
      : Promise.all([pluginsUiPage(projectPath, pluginName, pageId), load()]);
    opened.then(([file, data]) => {
      if (live) setSource(pluginPageDocument(file, { out: channel.current, in: inChannel.current }, { language: pluginTextLanguage(language), locale: language, theme: readTheme(), data, context: contextRef.current(), storage: draft ? {} : readStorage(storeKey), session: !draft && policy.current.session ? sessionView() : null }));
    }).catch((failure) => { if (live) setError(String(failure)); });
    return () => { live = false; };
    // `panel.packageDigest`: an upgraded package is a different page.
  }, [projectPath, pluginName, pageId, panel.packageDigest, language, load, attempt]);

  useEffect(() => {
    const write = async (widgetId: unknown, value: unknown) => {
      const widget = shape().widgets.find((item) => item.id === widgetId);
      if (!widget) throw new Error(`This panel declares no widget "${String(widgetId)}"`);
      if (draft) {
        tried.current = { ...(tried.current ?? {}), [widget.id]: value };
        return tried.current;
      }
      // A list is read with the ids the host gave its items and written without them.
      const next = widget.type === "todo-list" && Array.isArray(value)
        ? value.map((item) => ({ text: (item as { text?: unknown })?.text, completed: Boolean((item as { completed?: unknown })?.completed) })) : value;
      for (let tries = 0; ; tries++) {
        if (!state.current) await load();
        try {
          state.current = await pluginsUiStateUpdate(projectPath, pluginName, panelId, sessionId, state.current!.revision, { type: "widgetSet", widgetId: widget.id, value: next });
          // Other views of the same data (a glance, the full page) pick it up.
          window.dispatchEvent(new CustomEvent<PluginPanelChange>(PLUGIN_PANEL_CHANGED_EVENT, { detail: { projectPath, pluginName, panelId, origin: channel.current } }));
          return pageData(shape(), state.current);
        } catch (failure) {
          if (tries > 0 || !/reload before saving/i.test(String(failure))) throw failure;
          // Someone (the agent) wrote in between. A write to another widget
          // is no reason to refuse this one: take the new revision and save
          // again. A write to this widget is: saving over it would drop it
          // unseen, so the page gets the new value and decides.
          const seen = state.current ? JSON.stringify(pageData(shape(), state.current)[widget.id] ?? null) : null;
          state.current = null;
          const fresh = await load();
          if (seen !== null && JSON.stringify(fresh[widget.id] ?? null) !== seen) {
            send({ type: "data", data: fresh });
            throw new Error(`The agent changed "${widget.id}" while the page was saving it; the page now has the agent's value. Save again if yours should replace it`);
          }
        }
      }
    };
    /**
     * The page asks for a background task. Only a panel that declared
     * `proposeTasks` may ask, one proposal at a time, and the answer is the
     * user's: the call resolves when they decide. A draft being tried is
     * always declined, without showing anything.
     */
    const propose = (args: { title?: unknown; prompt?: unknown; reportTo?: unknown } | undefined, gesture: boolean): Promise<TaskOutcome> => {
      if (draft) return Promise.resolve({ status: "declined" });
      const { proposeTasks, title: panelTitle, projectScope } = policy.current;
      if (!proposeTasks) return Promise.reject(new Error('This panel does not declare "proposeTasks": true'));
      if (!hasNativeBackend()) return Promise.reject(new Error("Background tasks need the SomniQ desktop app"));
      if (asking.current) return Promise.reject(new Error("A task proposal is already waiting for the user"));
      // The bootstrap reports whether the user clicked or typed in this page in
      // the last few seconds; a page cannot fake that. Without it a proposal
      // would pop up while the user types elsewhere, or over and over.
      if (!gesture) return Promise.reject(new Error("somniq.task must follow the user's click or key press in this page"));
      if (Date.now() - declinedAt.current < TASK_DECLINE_COOLDOWN_MS) return Promise.reject(new Error("The user just declined a task proposal; wait before asking again"));
      const title = typeof args?.title === "string" ? args.title.trim() : "";
      const prompt = typeof args?.prompt === "string" ? args.prompt.trim() : "";
      if (!title || title.length > MAX_TASK_TITLE_CHARS) return Promise.reject(new Error(`A task title must contain 1..${MAX_TASK_TITLE_CHARS} characters`));
      if (!prompt || prompt.length > MAX_TASK_PROMPT_CHARS) return Promise.reject(new Error(`A task prompt must contain 1..${MAX_TASK_PROMPT_CHARS} characters`));
      let report: TaskProposal["report"];
      if (args?.reportTo != null) {
        const widget = shape().widgets.find((item) => item.id === args.reportTo);
        if (!widget) return Promise.reject(new Error(`reportTo: this panel declares no widget "${String(args.reportTo)}"`));
        // A task runs in a session of its own, so only project data is one it can reach.
        if (!projectScope) return Promise.reject(new Error('reportTo needs a panel with "scope": "project"'));
        report = { panelId, widgetId: widget.id, widgetType: widget.type };
      }
      return new Promise((resolve) => {
        asking.current = resolve;
        setProposal({ pluginName, pageId, panelTitle, title, prompt, report });
      });
    };
    /**
     * The page runs one MCP tool of its package, with no conversation. The
     * tool must be in the panel's `tools`; without the user's click or key
     * press in the page it must be declared `auto`. The backend checks both
     * again against the reviewed declaration.
     */
    const runTool = async (args: { calls?: unknown; single?: unknown } | undefined, gesture: boolean) => {
      // A draft runs only what the page runs by itself on load, and the
      // backend runs it from the installed version, which must declare the
      // same tool `auto` on this panel: approved code, never the draft's.
      if (draft && gesture) throw new Error("A draft being tried does not run tools on a click");
      if (!hasNativeBackend()) throw new Error("Tools need the SomniQ desktop app");
      const asked = Array.isArray(args?.calls) ? args.calls as { tool?: unknown; arguments?: unknown }[] : [];
      if (!asked.length || asked.length > MAX_PAGE_TOOL_CALLS) throw new Error(`somniq.tool runs 1..${MAX_PAGE_TOOL_CALLS} calls at a time`);
      const calls = asked.map((call) => ({ tool: typeof call?.tool === "string" ? call.tool : "", arguments: call?.arguments ?? null }));
      for (const { tool } of calls) {
        const declared = policy.current.tools.find((item) => item.name === tool);
        if (!declared) throw new Error(`${tool || "(no name)"} is not in this panel's "tools"`);
        if (!gesture && !declared.auto) throw new Error(`somniq.tool("${tool}") must follow the user's click or key press in this page, or the tool must be declared with "auto": true`);
      }
      if (toolRuns.current.size >= MAX_PAGE_TOOL_RUNS) throw new Error(`This page already has ${MAX_PAGE_TOOL_RUNS} tool runs going`);
      if (!gesture) {
        const now = Date.now();
        unaskedRuns.current = unaskedRuns.current.filter((at) => now - at < 60_000);
        if (unaskedRuns.current.length >= MAX_UNASKED_TOOL_RUNS_PER_MINUTE) {
          throw new Error(`This page ran tools by itself ${MAX_UNASKED_TOOL_RUNS_PER_MINUTE} times in the last minute; wait before the next run`);
        }
        unaskedRuns.current.push(now);
      }
      const runId = crypto.randomUUID();
      toolRuns.current.add(runId);
      try {
        // One click, one run: the steps after a long first one still count as asked.
        const outcome = await pluginsUiRunTool(projectPath, pluginName, pageId, sessionId, runId, { from: "page", calls, gesture });
        const failed = outcome.results.find((result) => result.isError);
        if (outcome.cancelled) throw new Error("The tool run was stopped");
        if (outcome.error || failed || outcome.results.length < calls.length) throw new Error(failed?.text.trim() || outcome.error || "The tool run did not finish");
        const results = outcome.results.map((result) => ({ tool: result.tool, text: result.text, structured: result.structured ?? null }));
        return args?.single === true ? { text: results[0].text, structured: results[0].structured } : results;
      } finally {
        toolRuns.current.delete(runId);
      }
    };
    /** Stopping needs no click: it only ends what this page started. */
    const stopTools = async () => {
      const runs = [...toolRuns.current];
      await Promise.all(runs.map((runId) => pluginsUiCancelTool(runId).catch(() => undefined)));
      return runs.length;
    };
    // A draft being tried, or a page outside the desktop app, has no board.
    const hasBoard = !draft && hasNativeBackend();
    // Only a page that may propose tasks is told about them unasked.
    const followsTasks = () => hasBoard && policy.current.proposeTasks;
    /** The tasks this page proposed, as the board has them. */
    const tasks = async (): Promise<PluginTaskRecord[]> => {
      if (!hasBoard) return [];
      return pluginTaskRecords(await workTaskList(), pluginName, pageId);
    };
    /**
     * Filling the composer, opening a file or a page all change what the user
     * is looking at: only right after their own click or key press in the
     * page, and one per second, so a page cannot do it on its own or in a loop.
     */
    const switchView = (name: string, gesture: boolean) => {
      if (draft) throw new Error(`${name} does nothing in a draft being tried`);
      if (!gesture) throw new Error(`${name} must follow the user's click or key press in this page (within 5 seconds); call it from a button's click handler`);
      const now = Date.now();
      if (now - lastSwitch.current < PAGE_ACTION_INTERVAL_MS) throw new Error(`${name}: at most one prompt, file or page opened per second`);
      lastSwitch.current = now;
    };
    const prompt = async (args: { text?: unknown } | undefined, gesture: boolean) => {
      const text = typeof args?.text === "string" ? args.text : "";
      if (!text.trim() || text.length > MAX_PROMPT_CHARS) throw new Error(`somniq.prompt takes 1..${MAX_PROMPT_CHARS} characters of text`);
      switchView("somniq.prompt", gesture);
      // The page asks; the user sends. A page never sends a message by itself.
      act.current({ type: "prompt", text, send: false });
      return true;
    };
    const openFile = async (args: { path?: unknown } | undefined, gesture: boolean) => {
      const path = typeof args?.path === "string" ? args.path : "";
      if (!path || path.length > MAX_PATH_CHARS) throw new Error(`somniq.openFile takes a project-relative path of 1..${MAX_PATH_CHARS} characters`);
      switchView("somniq.openFile", gesture);
      act.current({ type: "open-file", path });
      return true;
    };
    const openPanel = async (args: { panel?: unknown } | undefined, gesture: boolean) => {
      const id = typeof args?.panel === "string" ? args.panel : "";
      if (!PANEL_ID.test(id)) throw new Error("somniq.openPanel takes the id of a nav.page panel of this package");
      switchView("somniq.openPanel", gesture);
      // A panel of this same package only; the app opens it only if it is a page of the rail.
      act.current({ type: "open-panel", pluginName, panelId: id });
      return true;
    };
    /**
     * The page asks the conversation. Only a panel that declared `chat.ask`,
     * right after the user's click in the page, one question at a time; the
     * Chat refuses while a turn runs. Resolves when the asked turn ends.
     */
    const ask = async (args: { text?: unknown } | undefined, gesture: boolean) => {
      if (draft) throw new Error("somniq.ask does nothing in a draft being tried");
      if (!policy.current.ask) throw new Error('This panel does not declare "chat": { "ask": true }');
      const text = typeof args?.text === "string" ? args.text.trim() : "";
      if (!text || text.length > MAX_ASK_CHARS) throw new Error(`somniq.ask takes 1..${MAX_ASK_CHARS} characters of text`);
      if (!gesture) throw new Error("somniq.ask must follow the user's click or key press in this page (within 5 seconds)");
      if (askingChat.current) throw new Error("This page already has a question in the conversation");
      askingChat.current = true;
      try {
        return await askChat({ pluginName, panelId: pageId, panelTitle: policy.current.title, projectPath, text });
      } finally {
        askingChat.current = false;
      }
    };
    const session = async () => {
      if (!policy.current.session) throw new Error('This panel does not declare "chat": { "session": true }');
      return draft ? null : sessionView();
    };
    /** An update for the conversation, rate-limited per page. */
    const notify = async (args: { text?: unknown; title?: unknown; data?: unknown } | undefined) => {
      if (draft) throw new Error("somniq.notify does nothing in a draft being tried");
      if (!policy.current.events) throw new Error('This panel does not declare "chat": { "events": true }');
      if (!hasNativeBackend()) throw new Error("Plugin updates need the SomniQ desktop app");
      const now = Date.now();
      notified.current = notified.current.filter((at) => now - at < 60_000);
      if (notified.current.length >= MAX_PAGE_NOTIFY_PER_MINUTE) throw new Error(`This page posted ${MAX_PAGE_NOTIFY_PER_MINUTE} updates in the last minute; wait before the next`);
      notified.current.push(now);
      const text = typeof args?.text === "string" ? args.text : "";
      const title = typeof args?.title === "string" ? args.title : null;
      return pluginsEventsPost(projectPath, pluginName, pageId, text, title, args?.data ?? null);
    };
    const sizeTo = async (args: { height?: unknown } | undefined) => {
      const height = typeof args?.height === "number" ? args.height : Number.NaN;
      if (!Number.isFinite(height)) throw new Error("somniq.resize takes a height in CSS pixels, as a number");
      if (!resize.current) throw new Error(`This page fills its region (${region}); somniq.resize applies where context().region.resizable is true`);
      const asked = Math.round(region === "brief" ? Math.min(GLANCE_HEIGHT.max, Math.max(GLANCE_HEIGHT.min, height)) : Math.min(10_000, Math.max(0, height)));
      const given = resize.current(asked);
      return typeof given === "number" ? given : asked;
    };
    const receive = (event: MessageEvent) => {
      const from = page();
      const message = event.data as { channel?: unknown; type?: unknown; id?: unknown; method?: unknown; args?: { widget?: unknown; value?: unknown }; gesture?: unknown; entries?: unknown } | null;
      if (!from || event.source !== from || !message || typeof message !== "object" || message.channel !== channel.current) return;
      if (message.type === "error") { setSource(null); setError(copy.isolation); return; }
      if (message.type === "console") {
        const text = (message as { text?: unknown }).text;
        if (typeof text === "string") reportTo.current?.({ kind: "console", text: text.slice(0, 2000) });
        return;
      }
      if (message.type === "storage") {
        // A draft being tried keeps its storage in the page only.
        if (draft || !message.entries || typeof message.entries !== "object") return;
        try {
          const text = JSON.stringify(message.entries);
          if (text.length <= MAX_PAGE_STORAGE_CHARS) window.localStorage?.setItem(storeKey, text);
        } catch {
          // The page keeps its copy; it is lost on reload.
        }
        return;
      }
      if (message.type !== "call" || typeof message.id !== "number") return;
      const { id, method, args } = message;
      const gesture = message.gesture === true;
      const work = method === "data" ? load() : method === "set" ? (writes.current = writes.current.catch(() => undefined).then(() => write(args?.widget, args?.value)))
        : method === "task" ? propose(args as { title?: unknown; prompt?: unknown; reportTo?: unknown } | undefined, gesture).then((outcome) => { if (outcome.status !== "declined") void pushTasks(); return outcome; })
        : method === "tasks" ? tasks()
        : method === "tool" ? runTool(args as { calls?: unknown; single?: unknown } | undefined, gesture)
        : method === "stopTools" ? stopTools()
        : method === "prompt" ? prompt(args as { text?: unknown } | undefined, gesture)
        : method === "openFile" ? openFile(args as { path?: unknown } | undefined, gesture)
        : method === "openPanel" ? openPanel(args as { panel?: unknown } | undefined, gesture)
        : method === "resize" ? sizeTo(args as { height?: unknown } | undefined)
        : method === "ask" ? ask(args as { text?: unknown } | undefined, gesture)
        : method === "session" ? session()
        : method === "notify" ? notify(args as { text?: unknown; title?: unknown; data?: unknown } | undefined)
        : Promise.reject(new Error(`Unknown call: ${String(method)}`));
      const mine = channel.current;
      void (work as Promise<unknown>).then(
        (value) => { if (mine === channel.current) send({ type: "result", id, ok: true, value }); },
        (failure) => {
          const error = failure instanceof Error ? failure.message : String(failure);
          reportTo.current?.({ kind: "refused", method: String(method), text: error });
          if (mine === channel.current) send({ type: "result", id, ok: false, error });
        },
      );
    };
    // The agent's writes reach the page as they happen.
    const changed = (event: Event) => {
      const change = (event as CustomEvent<PluginPanelChange>).detail;
      if (draft) return;
      if (change?.pluginName !== pluginName || change.panelId !== panelId || !samePluginProject(change.projectPath, projectPath) || change.origin === channel.current) return;
      const mine = channel.current;
      void load().then((data) => { if (mine === channel.current) send({ type: "data", data }); }, () => undefined);
    };
    // A proposed task's progress reaches the page as the board records it.
    // Only what changed is sent, and only to a page that can propose tasks.
    let sentTasks = "";
    let live = true;
    const pushTasks = async () => {
      if (!followsTasks()) return;
      const mine = channel.current;
      const records = await tasks().catch(() => null);
      if (!live || !records || mine !== channel.current) return;
      const text = JSON.stringify(records);
      if (text === sentTasks) return;
      sentTasks = text;
      send({ type: "tasks", tasks: records });
    };
    const unlisten = followsTasks()
      ? onWorkTaskChanged(() => { void pushTasks(); }).catch(() => () => undefined)
      : null;
    // The agent's events for this page (`PluginPanel send`): this panel, this
    // project, and for a session panel only its own conversation's.
    const pageEvent = (event: Event) => {
      const sent = (event as CustomEvent<PluginPageEvent>).detail;
      if (draft || !sent || sent.pluginName !== pluginName || sent.panelId !== pageId || !samePluginProject(sent.projectPath, projectPath)) return;
      if (sessionId && sent.sessionId && sent.sessionId !== sessionId) return;
      send({ type: "event", name: sent.name, data: sent.data ?? null });
    };
    // A `chat.session` page follows the conversation as it changes.
    let sentSession = "";
    const stopSession = !draft && policy.current.session
      ? onChatSession(() => {
        if (!policy.current.session) return;
        const view = sessionView();
        const text = JSON.stringify(view);
        if (text === sentSession) return;
        if (send({ type: "session", session: view })) sentSession = text;
      })
      : null;
    window.addEventListener("message", receive);
    window.addEventListener(PLUGIN_PANEL_CHANGED_EVENT, changed);
    window.addEventListener(PLUGIN_PAGE_EVENT, pageEvent);
    return () => {
      live = false;
      stopSession?.();
      void unlisten?.then((stop) => stop());
      window.removeEventListener("message", receive);
      window.removeEventListener(PLUGIN_PANEL_CHANGED_EVENT, changed);
      window.removeEventListener(PLUGIN_PAGE_EVENT, pageEvent);
      // The page that asked is going away: its proposal goes with it.
      asking.current?.({ status: "declined" });
      asking.current = null;
      setProposal(null);
    };
  }, [projectPath, pluginName, pageId, panelId, panel.packageDigest, panel.chat?.session, panel.proposeTasks, sessionId, load, page, send, copy.isolation, region, storeKey]);

  // The page learns its region's size as it changes.
  useEffect(() => {
    const frame = shell.current;
    if (!source || !frame || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => {
      const width = Math.round(entry.contentRect.width), height = Math.round(entry.contentRect.height);
      if (width === context.current.width && height === context.current.height) return;
      context.current = { width, height };
      send({ type: "context", context: contextRef.current() });
    });
    observer.observe(frame);
    return () => observer.disconnect();
  }, [source, send]);

  useEffect(() => {
    if (!source) return;
    const observer = new MutationObserver(() => send({ type: "theme", theme: readTheme() }));
    observer.observe(window.document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-ui-color", "data-custom-accent", "data-surface", "data-ui-font", "style"] });
    return () => observer.disconnect();
  }, [source, send]);

  if (error) return <div className="plugin-page-frame-status chat-plugin-error" role="alert"><p>{error}</p><button type="button" className="chat-plugin-button" onClick={() => setAttempt((value) => value + 1)}>{copy.retry}</button></div>;
  if (!source) return <p className="plugin-page-frame-status chat-plugin-empty" role="status">{copy.loading}</p>;
  // No `allow-same-origin`: the shell and the page inside it have no origin
  // and no way to reach this document.
  const decided = (outcome: TaskOutcome) => {
    if (outcome.status === "declined") declinedAt.current = Date.now();
    asking.current?.(outcome);
    asking.current = null;
    setProposal(null);
  };
  return <>
    <iframe ref={shell} className="plugin-page-frame" title={uiText(panel.title, language)} sandbox={PLUGIN_PAGE_SANDBOX} referrerPolicy="no-referrer" srcDoc={source} />
    {proposal && <PluginTaskProposal proposal={proposal} language={language} onDone={decided} />}
  </>;
}
