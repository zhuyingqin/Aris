import { describe, expect, it } from "vitest";
import { panelCapabilityNotes } from "./pluginPanelNotes";

describe("panelCapabilityNotes", () => {
  it("explains paid desktop queries only for the legacy journal panel", () => {
    const panel = { title: "Advisor", id: "journals", slot: "nav.page", web: "https://ensuanx.com/journals.html" };
    for (const widgets of [0, []]) {
      const [note] = panelCapabilityNotes([{ ...panel, widgets }], "en", "@local/journal-advisor");
      expect(note).toContain("0.01");
      expect(note).not.toContain(panel.web);
    }
    expect(panelCapabilityNotes([{ ...panel, widgets: 1 }], "en", "@local/journal-advisor")[0]).toContain(panel.web);
    expect(panelCapabilityNotes([{ ...panel, widgets: [] }], "en", "@local/other")[0]).toContain(panel.web);
  });

  it("says a page can use the network and send what it sees elsewhere", () => {
    const [note] = panelCapabilityNotes([{ title: "Board", page: true }], "en");
    expect(note).toBe("Board (own page: runs the package's page code; it can use the network and send this panel's data and the package's tool output elsewhere; code it loads from the network is not part of this review)");
    const [cn] = panelCapabilityNotes([{ title: { en: "Console", cn: "控制台" }, page: true, proposeTasks: true }], "cn");
    expect(cn).toBe("控制台（自绘页面：运行插件自带的页面代码，可以联网，能把本面板的数据和本插件工具的输出发到外部；它从网上加载的代码不在本次审阅范围内）（可提议后台任务，每次都需你确认）");
  });

  it("names a site a panel embeds", () => {
    const [, site] = panelCapabilityNotes([
      { title: { en: "Console", cn: "控制台" }, page: true },
      { title: { en: "Farm", cn: "农场" }, web: "http://127.0.0.1:3007" },
    ], "cn");
    expect(site).toBe("农场（嵌入网页：http://127.0.0.1:3007）");
  });

  it("names every tool a panel runs without a conversation, and those its page runs unasked", () => {
    const [sidebar, page] = panelCapabilityNotes([
      { title: "Farm", tools: [{ name: "farm_start" }, { name: "farm_stop" }] },
      { title: "Console", page: true, tools: [{ name: "farm_start" }, { name: "farm_status", auto: true }] },
    ], "cn");
    expect(sidebar).toBe("Farm（点按钮可不经对话直接运行本插件的工具：farm_start、farm_stop）");
    expect(page).toContain("（点按钮可不经对话直接运行本插件的工具：farm_start、farm_status；其中 farm_status 页面可自行运行，不需要你点击）");
    const [english] = panelCapabilityNotes([{ title: "Farm", tools: [{ name: "farm_status", auto: true }] }], "en");
    expect(english).toBe("Farm (a click runs this package's tools directly, with no conversation: farm_status; the page may run farm_status by itself, without your click)");
  });

  it("lists the page, the site and tasks of one panel that combines them", () => {
    const [note] = panelCapabilityNotes([{ title: "Console", page: true, web: "http://localhost:3007", proposeTasks: true }], "en");
    expect(note).toContain("it can use the network");
    expect(note).toContain("(embeds the web page http://localhost:3007)");
    expect(note).toContain("(may propose background tasks; you confirm each one)");
  });
});
