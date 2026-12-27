// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as api from "../api/plugins";
import * as tauri from "../api/tauri";
import PluginPage from "./PluginPage";
import { PAGE_NETWORK, PLUGIN_PAGE_SANDBOX, pluginPageDocument } from "./pluginPageDocument";

vi.mock("../api/plugins", async (original) => ({
  ...(await original<typeof import("../api/plugins")>()), pluginsUiPage: vi.fn(), pluginsUiStateGet: vi.fn(), pluginsUiStateUpdate: vi.fn(), pluginsUiRunTool: vi.fn(), pluginsUiCancelTool: vi.fn(), pluginsDraftPage: vi.fn(),
}));
vi.mock("../api/tauri", () => ({ openExternalUrl: vi.fn(), workTaskCreate: vi.fn(), workTaskCreateAndStart: vi.fn(), workTaskList: vi.fn(), onWorkTaskChanged: vi.fn() }));
vi.mock("../api/transport", async (original) => ({ ...(await original<typeof import("../api/transport")>()), hasNativeBackend: () => true }));
vi.mock("../chat/MarkdownContent", () => ({ default: ({ text }: { text: string }) => <div>{text}</div> }));

const panel: api.ActiveUiPanel = {
  pluginName: "@local/focus-board", packageDigest: "d1", id: "focus-board", slot: "nav.page", order: 0, scope: "project", icon: "collection",
  title: { en: "Focus board", cn: "专注看板" }, page: "./page.html",
  widgets: [{ id: "cards", type: "json", title: "Cards" }, { id: "todos", type: "todo-list", title: "Todos" }],
};
const theme = { mode: "dark" as const, colors: { bg: "#111" }, font: "Inter" };
const stateOf = (revision: number, cards: unknown): api.UiPanelState => ({ revision, todoLists: { todos: [{ id: "t1", text: "Read", completed: false }] }, notes: {}, data: { cards } });

/** The page document inside the shell's one frame. */
const file = (html: string, assets: api.UiPageFile["assets"] = {}, path = "page.html") => ({ html, path, assets });
const b64 = (text: string) => btoa(String.fromCharCode(...new TextEncoder().encode(text)));
const inner = (shell: string) => new DOMParser().parseFromString(shell, "text/html").querySelector("iframe")!.getAttribute("srcdoc")!;

describe("pluginPageDocument", () => {
  it("lets the page use the network but never the app's own origins", () => {
    const shell = pluginPageDocument(file("<h1>Board</h1>"), "chan", { language: "en", theme, data: {} });
    const outer = new DOMParser().parseFromString(shell, "text/html");
    expect(outer.querySelector("meta[http-equiv]")!.getAttribute("content")).toBe(`frame-src ${PAGE_NETWORK} data: blob:`);
    expect(outer.querySelectorAll("script")).toHaveLength(0);
    const frame = outer.querySelector("iframe")!;
    expect(frame.getAttribute("sandbox")).toBe(PLUGIN_PAGE_SANDBOX);
    expect(PLUGIN_PAGE_SANDBOX).not.toContain("allow-same-origin");
    const page = new DOMParser().parseFromString(frame.getAttribute("srcdoc")!, "text/html");
    const csp = page.querySelector("meta[http-equiv]")!.getAttribute("content")!;
    for (const rule of ["connect-src https: wss: http://localhost:* http://127.0.0.1:*", "script-src https:", "font-src https:"]) expect(csp).toContain(rule);
    // Plain http anywhere would include the app (http://tauri.localhost) and Tauri's IPC (http://ipc.localhost).
    expect(csp).not.toMatch(/(^|\s)(http:|\*)(\s|;|$)/);
    expect(csp).not.toContain("localhost:1420");
    // The host's policy and bootstrap come before anything the package wrote.
    const source = frame.getAttribute("srcdoc")!;
    expect(source.indexOf("Content-Security-Policy")).toBeLessThan(source.indexOf("\"somniq\""));
    expect(source.indexOf("\"somniq\"")).toBeLessThan(source.indexOf("<h1>Board</h1>"));
    expect(page.querySelector("h1")!.textContent).toBe("Board");
  });

  it("keeps data and markup from breaking out of where they are put", () => {
    const hostile = "</script><script>window.escaped = 1</script>\u2028";
    const html = `<p title="a &amp; b" data-x='"quoted"'>ok</p>`;
    const source = inner(pluginPageDocument(file(html), "chan", { language: "cn", theme, data: { cards: hostile } }));
    // One script element of the host's, and the page's markup intact.
    expect(source.match(/<\/script>/g)).toHaveLength(1);
    expect(source).not.toContain("\u2028");
    const page = new DOMParser().parseFromString(source, "text/html");
    expect(page.querySelectorAll("script")).toHaveLength(1);
    expect(page.querySelector("p")!.getAttribute("title")).toBe("a & b");
    expect(page.querySelector("p")!.getAttribute("data-x")).toBe('"quoted"');
  });

  it("inlines the package files the page links to, and nothing outside the package", () => {
    const assets = {
      "ui/page.html": { mime: "text/html", data: "" },
      "ui/app.js": { mime: "text/javascript", data: b64("window.app = '</script>'; ") },
      "ui/lib/chart.mjs": { mime: "text/javascript", data: b64("export const draw = 1;") },
      "ui/main.mjs": { mime: "text/javascript", data: b64("import { draw } from 'pkg:ui/lib/chart.mjs';") },
      "ui/theme.css": { mime: "text/css", data: b64("@import './base.css'; body { background: url(img/bg.png) }") },
      "ui/base.css": { mime: "text/css", data: b64("@font-face { font-family: X; src: url('../fonts/x.woff2') }") },
      "ui/img/bg.png": { mime: "image/png", data: "iVBO" },
      "fonts/x.woff2": { mime: "font/woff2", data: "d09G" },
      "data/runs.json": { mime: "application/json", data: b64("[1,2]") },
    };
    const html = `<html><head><link rel="stylesheet" href="./theme.css"><script src="app.js"></script><script type="module" src="main.mjs"></script></head>
      <body><img src="img/bg.png?v=2" srcset="img/bg.png 2x"><img src="../../outside.png"><img src="https://example.com/x.png"><div style="background:url(img/bg.png)"></div></body></html>`;
    const source = inner(pluginPageDocument(file(html, assets, "ui/page.html"), "chan", { language: "en", theme, data: {} }));
    const page = new DOMParser().parseFromString(source, "text/html");
    // Scripts inline (unable to close their element), stylesheets inline with their imports and urls.
    const scripts = [...page.querySelectorAll("script")];
    expect(scripts.some((script) => script.getAttribute("src"))).toBe(false);
    expect(scripts.find((script) => script.textContent!.includes("window.app"))!.textContent).toContain("<\\/script>");
    expect(scripts.find((script) => script.getAttribute("type") === "module")!.textContent).toBe('import "pkg:ui/main.mjs";');
    const map = JSON.parse(scripts.find((script) => script.getAttribute("type") === "importmap")!.textContent!);
    expect(Object.keys(map.imports)).toEqual(["pkg:ui/lib/chart.mjs", "pkg:ui/main.mjs"]);
    expect(map.imports["pkg:ui/main.mjs"]).toMatch(/^data:text\/javascript;base64,/);
    expect(page.querySelector("link")).toBeNull();
    const style = page.querySelector("style")!.textContent!;
    expect(style).toContain('url("data:font/woff2;base64,d09G")');
    expect(style).toContain('url("data:image/png;base64,iVBO")');
    const images = [...page.querySelectorAll("img")].map((img) => img.getAttribute("src"));
    expect(images).toEqual(["data:image/png;base64,iVBO", "../../outside.png", "https://example.com/x.png"]);
    expect(page.querySelector("img")!.getAttribute("srcset")).toBe("data:image/png;base64,iVBO 2x");
    expect(page.querySelector("div")!.getAttribute("style")).toContain("data:image/png;base64,iVBO");
    // Data files reach script through somniq.asset / somniq.text; code is not copied there.
    const boot = scripts[0].textContent!;
    expect(boot).toContain("data/runs.json");
    expect(boot).not.toContain("main.mjs");
  });
});

describe("PluginPageFrame", () => {
  const post = vi.fn();
  const pageWindow = { postMessage: post };
  const onAction = vi.fn();
  /** Deliver a message as if `source` posted it to the app window. */
  const deliver = async (data: unknown, source: unknown = pageWindow) => {
    const event = new MessageEvent("message", { data });
    Object.defineProperty(event, "source", { value: source });
    await act(async () => { window.dispatchEvent(event); await Promise.resolve(); });
  };
  const mount = async () => {
    render(<PluginPage panel={panel} projectPath="F:/project" language="en" onAction={onAction} />);
    const shell = await screen.findByTitle("Focus board") as HTMLIFrameElement;
    Object.defineProperty(shell, "contentWindow", { value: { 0: pageWindow } });
    return shell;
  };

  beforeEach(() => {
    vi.resetAllMocks();
    vi.spyOn(crypto, "randomUUID").mockReturnValue("chan-chan-chan-chan-chan");
    vi.mocked(api.pluginsUiPage).mockResolvedValue({ html: "<h1>Board</h1>", path: "page.html", assets: {}, packageDigest: "d1" });
    vi.mocked(api.pluginsUiStateGet).mockResolvedValue(stateOf(3, [{ id: "a" }]));
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("runs the reviewed page in a frame with no origin, under the host's header", async () => {
    const shell = await mount();
    expect(screen.getByRole("heading", { level: 1, name: "Focus board" })).toBeTruthy();
    expect(screen.getByText(/@local\/focus-board/)).toBeTruthy();
    expect(api.pluginsUiPage).toHaveBeenCalledWith("F:/project", "@local/focus-board", "focus-board");
    expect(shell.getAttribute("sandbox")).toBe(PLUGIN_PAGE_SANDBOX);
    expect(shell.getAttribute("sandbox")).not.toContain("allow-same-origin");
    const source = inner(shell.getAttribute("srcdoc")!);
    expect(source).toContain("<h1>Board</h1>");
    // The page starts with the project's data, the list with the host's item ids.
    expect(source).toContain(JSON.stringify({ cards: [{ id: "a" }], todos: [{ id: "t1", text: "Read", completed: false }] }));
  });

  it("tells a Spanish page its locale while older pages keep reading en or cn", async () => {
    render(<PluginPage panel={panel} projectPath="F:/project" language="es" onAction={onAction} />);
    const shell = await screen.findByTitle("Focus board") as HTMLIFrameElement;
    const source = inner(shell.getAttribute("srcdoc")!);
    expect(source).toContain('"language":"en"');
    expect(source).toContain('"locale":"es"');
  });

  it("answers only its own page, and saves through the checked widget write", async () => {
    await mount();
    vi.mocked(api.pluginsUiStateUpdate).mockResolvedValue(stateOf(4, [{ id: "b" }]));
    const call = { channel: "chan-chan-chan-chan-chan", type: "call", id: 1, method: "set", args: { widget: "cards", value: [{ id: "b" }] } };
    await deliver(call, { postMessage: vi.fn() });
    await deliver({ ...call, channel: "another" });
    expect(api.pluginsUiStateUpdate).not.toHaveBeenCalled();
    await deliver(call);
    await waitFor(() => expect(post).toHaveBeenCalled());
    expect(api.pluginsUiStateUpdate).toHaveBeenCalledWith("F:/project", "@local/focus-board", "focus-board", "", 3, { type: "widgetSet", widgetId: "cards", value: [{ id: "b" }] });
    expect(post).toHaveBeenLastCalledWith(expect.objectContaining({ channel: "chan-chan-chan-chan-chan", type: "result", id: 1, ok: true, value: expect.objectContaining({ cards: [{ id: "b" }] }) }), "*");

    // A widget the panel does not declare is refused before any write.
    await deliver({ ...call, id: 2, args: { widget: "other", value: 1 } });
    await waitFor(() => expect(post).toHaveBeenLastCalledWith(expect.objectContaining({ id: 2, ok: false }), "*"));
    expect(api.pluginsUiStateUpdate).toHaveBeenCalledTimes(1);
    // A list is written back without the ids it was read with.
    await deliver({ ...call, id: 3, args: { widget: "todos", value: [{ id: "t1", text: "Read", completed: true }] } });
    await waitFor(() => expect(api.pluginsUiStateUpdate).toHaveBeenCalledTimes(2));
    expect(vi.mocked(api.pluginsUiStateUpdate).mock.calls[1][5]).toEqual({ type: "widgetSet", widgetId: "todos", value: [{ text: "Read", completed: true }] });
  });

  it("saves again over another widget's newer write, never over the same widget's", async () => {
    await mount();
    const conflict = "Plugin UI state changed in another window; reload before saving";
    const call = { channel: "chan-chan-chan-chan-chan", type: "call", id: 1, method: "set", args: { widget: "cards", value: [] } };
    const results = (id: number) => post.mock.calls.map(([message]) => message).filter((message) => message.id === id);

    // The agent wrote this very widget in between: the page's save would drop
    // that unseen, so it is refused and the page gets the agent's value.
    vi.mocked(api.pluginsUiStateUpdate).mockRejectedValueOnce(conflict);
    vi.mocked(api.pluginsUiStateGet).mockResolvedValue(stateOf(8, [{ id: "agent" }]));
    await deliver(call);
    await waitFor(() => expect(results(1).at(-1)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("agent changed \"cards\"") })));
    expect(post).toHaveBeenCalledWith(expect.objectContaining({ type: "data", data: expect.objectContaining({ cards: [{ id: "agent" }] }) }), "*");
    expect(api.pluginsUiStateUpdate).toHaveBeenCalledTimes(1);

    // The agent wrote another widget (todos): nothing of it is lost by saving cards again.
    vi.mocked(api.pluginsUiStateUpdate).mockClear();
    vi.mocked(api.pluginsUiStateUpdate)
      .mockRejectedValueOnce(conflict)
      .mockResolvedValueOnce(stateOf(10, []))
      .mockRejectedValueOnce("The json widget cards takes any JSON value: a value is outside the limits");
    vi.mocked(api.pluginsUiStateGet).mockResolvedValue({ ...stateOf(9, [{ id: "agent" }]), todoLists: { todos: [{ id: "t2", text: "Agent's todo", completed: false }] } });
    await deliver({ ...call, id: 2 });
    await waitFor(() => expect(results(2).at(-1)).toEqual(expect.objectContaining({ ok: true })));
    expect(vi.mocked(api.pluginsUiStateUpdate).mock.calls.map((args) => args[4])).toEqual([8, 9]);
    // A refusal that is not a conflict is reported as it is.
    await deliver({ ...call, id: 3 });
    await waitFor(() => expect(results(3).at(-1)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("outside the limits") })));
  });

  it("hands prompts to the composer without ever sending them, and says why when it refuses", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    try {
      await mount();
      const channel = "chan-chan-chan-chan-chan";
      let id = 0;
      // `gesture`: the bootstrap saw the user's own click or key press in the page.
      const ask = async (method: string, args: Record<string, unknown>, gesture = true, source?: Window) => {
        const call = ++id;
        await deliver({ channel, type: "call", id: call, method, args, gesture }, source);
        await act(async () => { await Promise.resolve(); await Promise.resolve(); });
        return post.mock.calls.map(([message]) => message).find((message) => message.type === "result" && message.id === call);
      };
      const later = () => vi.setSystemTime(Date.now() + 1500);
      expect(await ask("prompt", { text: "Plan next steps" })).toMatchObject({ ok: true });
      expect(onAction).toHaveBeenLastCalledWith({ type: "prompt", text: "Plan next steps", send: false });
      later();
      expect(await ask("openFile", { path: "results/log.md" })).toMatchObject({ ok: true });
      expect(onAction).toHaveBeenLastCalledWith({ type: "open-file", path: "results/log.md" });
      // On its own, a page changes nothing the user is looking at, and is told so.
      later();
      expect(await ask("prompt", { text: "Unasked" }, false)).toMatchObject({ ok: false, error: expect.stringContaining("click") });
      expect(await ask("openPanel", { panel: "tasks" }, false)).toMatchObject({ ok: false, error: expect.stringContaining("click") });
      // One a second, even right after a click: not a loop.
      later();
      expect(await ask("openFile", { path: "a.md" })).toMatchObject({ ok: true });
      expect(await ask("openFile", { path: "b.md" })).toMatchObject({ ok: false, error: expect.stringContaining("per second") });
      expect(onAction).toHaveBeenCalledTimes(3);
      expect(onAction).toHaveBeenLastCalledWith({ type: "open-file", path: "a.md" });
      for (const [method, args] of [["prompt", { text: "x".repeat(4001) }], ["prompt", { text: "   " }], ["prompt", { text: 7 }], ["openFile", { path: 7 }]] as const) {
        later();
        expect(await ask(method, args)).toMatchObject({ ok: false });
      }
      // A full page is not sized by its page.
      expect(await ask("resize", { height: 200 })).toMatchObject({ ok: false, error: expect.stringContaining("resizable") });
      later();
      await ask("prompt", { text: "From elsewhere" }, true, window);
      expect(onAction).toHaveBeenCalledTimes(3);
    } finally {
      vi.useRealTimers();
    }
  });

  it("sizes the page above a site to what it asks, and tells it where it is", async () => {
    const split: api.ActiveUiPanel = { ...panel, web: "https://example.org/" };
    const { container } = render(<PluginPage panel={split} projectPath="F:/project" language="en" onAction={onAction} />);
    await waitFor(() => expect(container.querySelector(".plugin-page-split-main iframe")).toBeTruthy());
    const shell = container.querySelector(".plugin-page-split-main iframe") as HTMLIFrameElement;
    Object.defineProperty(shell, "contentWindow", { value: { 0: pageWindow } });
    // The page starts knowing its place and what the host draws around it.
    const source = inner(shell.getAttribute("srcdoc")!);
    expect(source).toContain('"kind":"split"');
    expect(source).toContain('"resizable":true');
    expect(source).toContain('"webAddress"');
    await deliver({ channel: "chan-chan-chan-chan-chan", type: "call", id: 1, method: "resize", args: { height: 200 }, gesture: false });
    await act(async () => { await Promise.resolve(); });
    expect(post).toHaveBeenCalledWith(expect.objectContaining({ type: "result", id: 1, ok: true, value: 200 }), "*");
    const body = container.querySelector(".plugin-page-split-body") as HTMLElement;
    expect(body.style.getPropertyValue("--plugin-split")).toBe("clamp(48px, 200px, 60%)");
  });

  it("keeps a page's localStorage for it across loads", async () => {
    window.localStorage.removeItem("somniq-plugin-page-storage:@local/focus-board:focus-board:F:/project:");
    await mount();
    await deliver({ channel: "chan-chan-chan-chan-chan", type: "storage", entries: { view: "board" } });
    expect(window.localStorage.getItem("somniq-plugin-page-storage:@local/focus-board:focus-board:F:/project:")).toBe('{"view":"board"}');
    cleanup();
    const shell = await mount();
    expect(inner(shell.getAttribute("srcdoc")!)).toContain('"storage":{"view":"board"}');
  });

  it("pushes the agent's writes to the page and stops a page it cannot isolate", async () => {
    await mount();
    vi.mocked(api.pluginsUiStateGet).mockResolvedValue(stateOf(5, [{ id: "agent" }]));
    const change = (detail: api.PluginPanelChange) => act(async () => { window.dispatchEvent(new CustomEvent(api.PLUGIN_PANEL_CHANGED_EVENT, { detail })); await Promise.resolve(); });
    await change({ projectPath: "F:/project", pluginName: "@local/other", panelId: "focus-board" });
    expect(post).not.toHaveBeenCalled();
    await change({ projectPath: "f:\\project\\", pluginName: "@local/focus-board", panelId: "focus-board" });
    await waitFor(() => expect(post).toHaveBeenLastCalledWith(expect.objectContaining({ type: "data", data: expect.objectContaining({ cards: [{ id: "agent" }] }) }), "*"));

    await deliver({ channel: "chan-chan-chan-chan-chan", type: "error", message: "isolation" });
    expect(screen.queryByTitle("Focus board")).toBeNull();
    expect(screen.getByRole("alert").textContent).toContain("could not be isolated");
  });

  it("lets a draft being previewed run only its auto tools, from the installed version", async () => {
    const channel = "chan-chan-chan-chan-chan";
    const tool = (id: number, name: string, gesture: boolean) => ({ channel, type: "call", id, method: "tool", args: { calls: [{ tool: name, arguments: null }], single: true }, gesture });
    const lastResult = (id: number) => post.mock.calls.map(([message]) => message).filter((message) => message.id === id).at(-1);
    const farm: api.ActiveUiPanel = { ...panel, tools: [{ name: "farm_start" }, { name: "farm_status", auto: true }] };
    vi.mocked(api.pluginsDraftPage).mockResolvedValue({ name: "@local/focus-board", page: { ...file("<p>draft</p>"), packageDigest: "dd" }, panel: farm });
    vi.mocked(api.pluginsUiRunTool).mockResolvedValue({ results: [{ tool: "farm_status", text: "Up", isError: false }], cancelled: false });
    render(<PluginPage panel={farm} projectPath="F:/project" language="en" onAction={onAction} preview={{ draft: { source: "F:/draft", digest: "dd" }, onReport: vi.fn() }} />);
    const shell = await screen.findByTitle("Focus board") as HTMLIFrameElement;
    Object.defineProperty(shell, "contentWindow", { value: { 0: pageWindow } });
    // A status the page fetches by itself is in the preview: the backend runs
    // it from the installed version's declaration.
    await deliver(tool(1, "farm_status", false));
    await waitFor(() => expect(lastResult(1)).toEqual(expect.objectContaining({ ok: true })));
    expect(api.pluginsUiRunTool).toHaveBeenLastCalledWith("F:/project", "@local/focus-board", "focus-board", "", expect.any(String), { from: "page", calls: [{ tool: "farm_status", arguments: null }], gesture: false });
    // A click's tools never run in a draft.
    await deliver(tool(2, "farm_start", true));
    await waitFor(() => expect(lastResult(2)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("on a click") })));
    expect(api.pluginsUiRunTool).toHaveBeenCalledTimes(1);
  });

  it("runs a tool the panel declares for its page, and unasked only an auto one", async () => {
    const channel = "chan-chan-chan-chan-chan";
    // As the bootstrap sends somniq.tool(name, args).
    const tool = (id: number, name: string, gesture: boolean, args: unknown = null) => ({ channel, type: "call", id, method: "tool", args: { calls: [{ tool: name, arguments: args }], single: true }, gesture });
    const lastResult = (id: number) => post.mock.calls.map(([message]) => message).filter((message) => message.id === id).at(-1);
    const farm: api.ActiveUiPanel = { ...panel, tools: [{ name: "farm_start" }, { name: "farm_status", auto: true }] };
    vi.mocked(api.pluginsUiRunTool).mockResolvedValue({ results: [{ tool: "farm_status", text: "Up", structured: { up: true }, isError: false }], cancelled: false });
    render(<PluginPage panel={farm} projectPath="F:/project" language="en" onAction={onAction} />);
    const shell = await screen.findByTitle("Focus board") as HTMLIFrameElement;
    Object.defineProperty(shell, "contentWindow", { value: { 0: pageWindow } });

    // A status check the page may run by itself, on load or on a timer.
    await deliver(tool(1, "farm_status", false));
    await waitFor(() => expect(lastResult(1)).toEqual(expect.objectContaining({ ok: true, value: { text: "Up", structured: { up: true } } })));
    expect(api.pluginsUiRunTool).toHaveBeenLastCalledWith("F:/project", "@local/focus-board", "focus-board", "", expect.any(String), { from: "page", calls: [{ tool: "farm_status", arguments: null }], gesture: false });
    // Anything else waits for the user's own click or key press in the page.
    await deliver(tool(2, "farm_start", false));
    await waitFor(() => expect(lastResult(2)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("click or key press") })));
    // A tool the panel does not list is refused before anything runs.
    await deliver(tool(3, "farm_wipe", true));
    await waitFor(() => expect(lastResult(3)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("not in this panel") })));
    expect(api.pluginsUiRunTool).toHaveBeenCalledTimes(1);

    // Unasked runs are a status check now and then, not a loop: 12 a minute.
    for (let id = 100; id < 111; id++) {
      await deliver(tool(id, "farm_status", false));
      await waitFor(() => expect(lastResult(id)).toEqual(expect.objectContaining({ ok: true })));
    }
    await deliver(tool(111, "farm_status", false));
    await waitFor(() => expect(lastResult(111)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("12 times in the last minute") })));
    expect(api.pluginsUiRunTool).toHaveBeenCalledTimes(12);
    // A click is not limited by it.
    await deliver(tool(112, "farm_status", true));
    await waitFor(() => expect(lastResult(112)).toEqual(expect.objectContaining({ ok: true })));
    vi.mocked(api.pluginsUiRunTool).mockClear();
    vi.mocked(api.pluginsUiRunTool).mockResolvedValue({ results: [{ tool: "farm_status", text: "Up", structured: { up: true }, isError: false }], cancelled: false });

    // After a click it runs with the page's arguments; the tool's own error rejects the call.
    vi.mocked(api.pluginsUiRunTool).mockResolvedValueOnce({ results: [{ tool: "farm_start", text: "Port 3007 is busy", isError: true }], error: "farm_start reported an error", cancelled: false });
    await deliver(tool(4, "farm_start", true, { port: 3007 }));
    await waitFor(() => expect(lastResult(4)).toEqual(expect.objectContaining({ ok: false, error: "Port 3007 is busy" })));
    expect(api.pluginsUiRunTool).toHaveBeenLastCalledWith("F:/project", "@local/focus-board", "focus-board", "", expect.any(String), { from: "page", calls: [{ tool: "farm_start", arguments: { port: 3007 } }], gesture: true });

    // Several steps from one click are one run, answered with every result.
    vi.mocked(api.pluginsUiRunTool).mockResolvedValueOnce({ results: [
      { tool: "farm_start", text: "Started", isError: false },
      { tool: "farm_status", text: "Up", isError: false },
    ], cancelled: false });
    const steps = { channel, type: "call", id: 5, method: "tool", args: { calls: [{ tool: "farm_start", arguments: null }, { tool: "farm_status", arguments: null }] }, gesture: true };
    await deliver(steps);
    await waitFor(() => expect(lastResult(5)).toEqual(expect.objectContaining({ ok: true, value: [
      { tool: "farm_start", text: "Started", structured: null },
      { tool: "farm_status", text: "Up", structured: null },
    ] })));
    // Unasked, one step that is not auto refuses the whole run.
    await deliver({ ...steps, id: 6, gesture: false });
    await waitFor(() => expect(lastResult(6)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("farm_start") })));
    // Counted since the rate-limit check above: the click with arguments and the two-step run.
    expect(api.pluginsUiRunTool).toHaveBeenCalledTimes(2);

    // The page can stop what it started, and the call says it was stopped.
    let finish!: (outcome: api.PanelToolOutcome) => void;
    vi.mocked(api.pluginsUiRunTool).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    vi.mocked(api.pluginsUiCancelTool).mockResolvedValue(undefined);
    await deliver(tool(7, "farm_start", true));
    const runId = vi.mocked(api.pluginsUiRunTool).mock.calls.at(-1)![4];
    await deliver({ channel, type: "call", id: 8, method: "stopTools", gesture: false });
    await waitFor(() => expect(lastResult(8)).toEqual(expect.objectContaining({ ok: true, value: 1 })));
    expect(api.pluginsUiCancelTool).toHaveBeenCalledWith(runId);
    await act(async () => finish({ results: [], cancelled: true }));
    await waitFor(() => expect(lastResult(7)).toEqual(expect.objectContaining({ ok: false, error: "The tool run was stopped" })));
  });

  it("asks the user before a page's task proposal becomes a background task", async () => {
    const channel = "chan-chan-chan-chan-chan";
    // `gesture`: the bootstrap saw the user's own click or key press in the page.
    const task = (id: number, args: Record<string, unknown>, gesture = true) => ({ channel, type: "call", id, method: "task", args, gesture });
    const lastResult = (id: number) => post.mock.calls.map(([message]) => message).filter((message) => message.id === id).at(-1);

    // A panel that did not declare proposeTasks is refused, and nothing is shown.
    await mount();
    await deliver(task(1, { title: "Investigate r2", prompt: "Why did r2 diverge?" }));
    await waitFor(() => expect(lastResult(1)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("proposeTasks") })));
    expect(screen.queryByRole("dialog")).toBeNull();
    cleanup();

    vi.mocked(tauri.onWorkTaskChanged).mockResolvedValue(() => undefined);
    const triage: api.ActiveUiPanel = { ...panel, proposeTasks: true, widgets: [...panel.widgets, { id: "findings", type: "markdown", title: "Findings" }] };
    render(<PluginPage panel={triage} projectPath="F:/project" language="en" onAction={onAction} />);
    const shell = await screen.findByTitle("Focus board") as HTMLIFrameElement;
    Object.defineProperty(shell, "contentWindow", { value: { 0: pageWindow } });

    // A page cannot ask on its own, while the user is busy elsewhere.
    await deliver(task(9, { title: "Unasked", prompt: "Unasked" }, false));
    await waitFor(() => expect(lastResult(9)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("click or key press") })));
    expect(screen.queryByRole("dialog")).toBeNull();

    // A report target the panel does not declare is refused before asking anyone.
    await deliver(task(2, { title: "T", prompt: "P", reportTo: "nowhere" }));
    await waitFor(() => expect(lastResult(2)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("nowhere") })));

    await deliver(task(3, { title: "Investigate r2", prompt: "Why did r2 diverge?", reportTo: "findings" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog.textContent).toContain("@local/focus-board");
    expect(dialog.textContent).toContain("findings");
    // The working copy holds files back; what tools do on this computer is not held, and the card says so.
    expect(within(dialog).getByRole("note").textContent).toMatch(/take effect on this computer right away.*cannot be undone/);
    // One proposal at a time: a second ask while the first waits is refused.
    await deliver(task(4, { title: "Again", prompt: "Again" }));
    await waitFor(() => expect(lastResult(4)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("already waiting") })));
    // The page's call has no answer until the user decides.
    expect(lastResult(3)).toBeUndefined();
    // The safe answer has the focus, and accepting waits a moment.
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Decline" }));
    const start = screen.getByRole("button", { name: "Create and start" }) as HTMLButtonElement;
    expect(start.disabled).toBe(true);
    await waitFor(() => expect(start.disabled).toBe(false), { timeout: 3000 });

    vi.mocked(tauri.workTaskList).mockResolvedValue([]);
    vi.mocked(tauri.workTaskCreateAndStart).mockResolvedValue({ id: "task-7" } as Awaited<ReturnType<typeof tauri.workTaskCreateAndStart>>);
    fireEvent.change(screen.getByLabelText("Task title"), { target: { value: "Investigate run r2" } });
    await act(async () => { screen.getByRole("button", { name: "Create and start" }).click(); });
    await waitFor(() => expect(lastResult(3)).toEqual(expect.objectContaining({ ok: true, value: { status: "started", taskId: "task-7" } })));
    const [title, prompt, , origin] = vi.mocked(tauri.workTaskCreateAndStart).mock.calls[0];
    expect(title).toBe("Investigate run r2");
    // The task records which page asked, so that page can follow it.
    expect(origin).toEqual({ pluginName: "@local/focus-board", panelId: "focus-board", reportPanel: "focus-board", reportWidget: "findings" });
    expect(prompt.startsWith("Why did r2 diverge?")).toBe(true);
    // The host, not the page, says where the task came from and where it reports.
    expect(prompt).toContain('proposed by the page "Focus board" of plugin @local/focus-board');
    expect(prompt).toContain("widget findings (markdown) on panel focus-board");
    expect(screen.queryByRole("dialog")).toBeNull();

    // Declining tells the page so and creates nothing.
    await deliver(task(5, { title: "Another", prompt: "Look again" }));
    await act(async () => { (await screen.findByRole("button", { name: "Decline" })).click(); });
    await waitFor(() => expect(lastResult(5)).toEqual(expect.objectContaining({ ok: true, value: { status: "declined" } })));
    expect(tauri.workTaskCreate).not.toHaveBeenCalled();
    // Right after a decline the page cannot ask again, even within its click.
    await deliver(task(6, { title: "Again", prompt: "Again" }));
    await waitFor(() => expect(lastResult(6)).toEqual(expect.objectContaining({ ok: false, error: expect.stringContaining("just declined") })));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(tauri.workTaskCreateAndStart).toHaveBeenCalledTimes(1);
  });

  it("lets a page follow the tasks it proposed, from the board's own records", async () => {
    const channel = "chan-chan-chan-chan-chan";
    const lastResult = (id: number) => post.mock.calls.map(([message]) => message).filter((message) => message.id === id).at(-1);
    const pushes = () => post.mock.calls.map(([message]) => message).filter((message) => message.type === "tasks");
    const base = { prompt: "", sortOrder: 0, runSeq: 1, createdAt: 1, updatedAt: 2 };
    const mine = { pluginName: "@local/focus-board", panelId: "focus-board", reportWidget: "findings" };
    const running = { ...base, id: "t-run", title: "Investigate r2", status: "running", origin: mine, progressMessage: "Reading logs" };
    const other = { ...base, id: "t-other", title: "Someone else's", status: "running", origin: { pluginName: "@local/other", panelId: "focus-board" } };
    const manual = { ...base, id: "t-manual", title: "Made on the board", status: "review" };
    let notify: (() => void) | undefined;
    vi.mocked(tauri.onWorkTaskChanged).mockImplementation(async (handler) => { notify = () => handler({ projectId: "p", revision: 2 } as never); return () => undefined; });
    vi.mocked(tauri.workTaskList).mockResolvedValue([running, other, manual] as never);

    const triage: api.ActiveUiPanel = { ...panel, proposeTasks: true };
    render(<PluginPage panel={triage} projectPath="F:/project" language="en" onAction={onAction} />);
    const shell = await screen.findByTitle("Focus board") as HTMLIFrameElement;
    Object.defineProperty(shell, "contentWindow", { value: { 0: pageWindow } });

    await deliver({ channel, type: "call", id: 1, method: "tasks" });
    await waitFor(() => expect(lastResult(1)?.ok).toBe(true));
    // Only this page's tasks, in terms a page can draw.
    expect(lastResult(1).value).toEqual([expect.objectContaining({ taskId: "t-run", state: "active", phase: "Reading logs", reportTo: "findings" })]);

    // The task finishes and is reviewed: the page is told without asking again.
    vi.mocked(tauri.workTaskList).mockResolvedValue([{
      ...running, status: "review", progressMessage: null, resultSummary: "lr warm-up was removed",
      changes: { filesChanged: 1, additions: 3, deletions: 1 },
      reviewSnapshot: { baseSha: "a", headSha: "b", files: [{ path: "notes/r2.md", changeKind: "added" }], artifacts: [], capturedAt: 0 },
      reviewState: { round: 1, maxRounds: 2, verdict: "pass", summary: "Cause is supported by the log.", issues: [], reviewerModel: "m", exhausted: false, checkedAt: 3 },
    }, other] as never);
    await act(async () => { notify?.(); await Promise.resolve(); });
    await waitFor(() => expect(pushes()).toHaveLength(1));
    const [record] = pushes()[0].tasks;
    expect(record).toEqual(expect.objectContaining({ taskId: "t-run", state: "ready" }));
    expect(record.review).toEqual(expect.objectContaining({ verdict: "pass", summary: "Cause is supported by the log." }));
    expect(record.result).toEqual(expect.objectContaining({ summary: "lr warm-up was removed", filesChanged: 1, files: ["notes/r2.md"], merged: false }));
    expect(record.phase).toBeUndefined();

    // A change elsewhere on the board that leaves this page's tasks as they were sends nothing.
    await act(async () => { notify?.(); await Promise.resolve(); });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(pushes()).toHaveLength(1);
  });

  it("shows why a page did not load and can try again", async () => {
    vi.mocked(api.pluginsUiPage).mockRejectedValueOnce("UI plugin is disabled or blocked; reload the plugin panels");
    render(<PluginPage panel={panel} projectPath="F:/project" language="en" onAction={onAction} />);
    expect((await screen.findByRole("alert")).textContent).toContain("disabled or blocked");
    await act(async () => { screen.getByRole("button", { name: "Reload" }).click(); });
    expect(await screen.findByTitle("Focus board")).toBeTruthy();
  });
});

describe("a page in the Chat sidebar", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    vi.spyOn(crypto, "randomUUID").mockReturnValue("side-side-side-side-side");
    vi.mocked(api.pluginsUiPage).mockResolvedValue({ html: "<h1>Side</h1>", path: "page.html", assets: {}, packageDigest: "d1" });
    vi.mocked(api.pluginsUiStateGet).mockResolvedValue(stateOf(1, null));
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("reads this conversation's copy and hands prompts to the composer unsent", async () => {
    const { default: ChatPluginPanel } = await import("./ChatPluginPanel");
    const onPrompt = vi.fn();
    const side: api.ActiveUiPanel = { ...panel, slot: "chat.sidebar", scope: "session", title: "Side" };
    render(<ChatPluginPanel panel={side} projectPath="F:/project" sessionId="s1" language="en" agentTodos={[]} onPrompt={onPrompt} />);
    const shell = await screen.findByTitle("Side") as HTMLIFrameElement;
    expect(shell.getAttribute("sandbox")).toBe(PLUGIN_PAGE_SANDBOX);
    expect(api.pluginsUiStateGet).toHaveBeenCalledWith("F:/project", "@local/focus-board", "focus-board", "s1");
    const pageWindow = { postMessage: vi.fn() };
    Object.defineProperty(shell, "contentWindow", { value: { 0: pageWindow } });
    const event = new MessageEvent("message", { data: { channel: "side-side-side-side-side", type: "call", id: 1, method: "prompt", args: { text: "Summarize" }, gesture: true } });
    Object.defineProperty(event, "source", { value: pageWindow });
    await act(async () => { window.dispatchEvent(event); });
    expect(onPrompt).toHaveBeenCalledWith("Summarize", false);
  });

  it("waits for a real conversation before a session page stores anything", async () => {
    const { default: ChatPluginPanel } = await import("./ChatPluginPanel");
    render(<ChatPluginPanel panel={{ ...panel, slot: "chat.sidebar", scope: "session" }} projectPath="F:/project" sessionId="chat-home" language="en" agentTodos={[]} />);
    expect(screen.queryByTitle("Focus board")).toBeNull();
    expect(api.pluginsUiPage).not.toHaveBeenCalled();
  });
});
