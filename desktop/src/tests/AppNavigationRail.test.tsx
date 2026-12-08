// @vitest-environment jsdom

import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import AppNavigationRail, { type AppNavigationItem } from "../AppNavigationRail";

const items: AppNavigationItem[] = [
  { id: "chat", label: "对话", icon: <span /> },
  { id: "figures", label: "科研绘图", icon: <span /> },
  { id: "lab", label: "Code", icon: <span /> },
  { id: "typeset", label: "TeX", icon: <span /> },
  { id: "literature", label: "文献库", icon: <span /> },
];
const moreItems: AppNavigationItem[] = [
  { id: "scheduled", label: "定时任务", icon: <span /> },
  { id: "tasks", label: "待办任务", icon: <span /> },
  { id: "workflows", label: "研究流程", icon: <span /> },
  { id: "mail", label: "邮箱", icon: <span /> },
  { id: "settings", label: "设置", icon: <span /> },
];

function rail(overrides: Partial<React.ComponentProps<typeof AppNavigationRail>> = {}) {
  return <AppNavigationRail label="SomniQ 功能" moreLabel="更多功能" items={items} moreItems={moreItems} activeTab="chat" account={<button>用户菜单</button>} onSelect={vi.fn()} onPreload={vi.fn()} {...overrides} />;
}

afterEach(cleanup);

describe("AppNavigationRail", () => {
  it("switches all five workspaces directly and keeps the account in the same rail", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    render(rail({ onSelect }));
    const navigation = screen.getByRole("navigation", { name: "SomniQ 功能" });
    expect(within(navigation).getByRole("button", { name: "用户菜单" })).toBeTruthy();
    for (const item of items) {
      await user.click(screen.getByRole("button", { name: item.label }));
      expect(onSelect).toHaveBeenLastCalledWith(item.id);
    }
    expect(screen.getByRole("button", { name: "对话" }).getAttribute("aria-current")).toBe("page");
  });

  it("preloads a workspace on hover and keyboard focus", async () => {
    const user = userEvent.setup();
    const onPreload = vi.fn();
    render(rail({ onPreload }));
    await user.hover(screen.getByRole("button", { name: "Code" }));
    expect(onPreload).toHaveBeenCalledWith("lab");
    screen.getByRole("button", { name: "TeX" }).focus();
    expect(onPreload).toHaveBeenLastCalledWith("typeset");
  });

  it("opens optional modules with arrow keys and restores focus when dismissed", async () => {
    const user = userEvent.setup();
    render(rail({ activeTab: "mail" }));
    const trigger = screen.getByRole("button", { name: "更多功能" });
    trigger.focus();
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(screen.getByRole("menuitemradio", { name: "邮箱" }));
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(screen.getByRole("menuitemradio", { name: "设置" }));
    await user.keyboard("{Home}");
    expect(document.activeElement).toBe(screen.getByRole("menuitemradio", { name: "定时任务" }));
    await user.keyboard("{ArrowUp}");
    expect(document.activeElement).toBe(screen.getByRole("menuitemradio", { name: "设置" }));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it.each(moreItems)("selects $label through More and closes the menu", async (item) => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    render(rail({ onSelect, activeTab: item.id }));
    expect(screen.getByRole("button", { name: "更多功能" }).classList.contains("active")).toBe(true);
    await user.click(screen.getByRole("button", { name: "更多功能" }));
    const destination = screen.getByRole("menuitemradio", { name: item.label });
    expect(destination.getAttribute("aria-checked")).toBe("true");
    await user.click(destination);
    expect(onSelect).toHaveBeenCalledWith(item.id);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("dismisses the menu when the user clicks outside or switches views elsewhere", async () => {
    const user = userEvent.setup();
    const view = render(rail());
    await user.click(screen.getByRole("button", { name: "更多功能" }));
    await user.click(screen.getByRole("button", { name: "用户菜单" }));
    expect(screen.queryByRole("menu")).toBeNull();
    await user.click(screen.getByRole("button", { name: "更多功能" }));
    view.rerender(rail({ activeTab: "lab" }));
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("only exposes the optional modules supplied by the visibility preferences", async () => {
    const user = userEvent.setup();
    const view = render(rail({ moreItems: moreItems.filter((item) => item.id === "settings") }));
    await user.click(screen.getByRole("button", { name: "更多功能" }));
    expect(screen.queryByRole("menuitemradio", { name: "邮箱" })).toBeNull();
    expect(screen.queryByRole("menuitemradio", { name: "研究流程" })).toBeNull();
    expect(screen.getByRole("menuitemradio", { name: "设置" })).toBeTruthy();
    view.rerender(rail({ moreItems: [] }));
    expect(screen.queryByRole("button", { name: "更多功能" })).toBeNull();
  });

  it("gives plugin pages their own buttons, with the overflow under More", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    const onSelectPlugin = vi.fn();
    const pluginItems = ["Board", "Reading", "Budget", "Fourth"].map((label) => ({ id: `plugin:${label}`, label, icon: <span /> }));
    const view = render(rail({ onSelect, onSelectPlugin, pluginItems, pluginRailCount: 3 }));
    // No plugin page is open: the module stays current.
    expect(screen.getByRole("button", { name: "对话" }).getAttribute("aria-current")).toBe("page");
    await user.click(screen.getByRole("button", { name: "Reading" }));
    expect(onSelectPlugin).toHaveBeenLastCalledWith("plugin:Reading");
    expect(onSelect).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Fourth" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "更多功能" }));
    await user.click(within(screen.getByRole("menu")).getByRole("menuitemradio", { name: "Fourth" }));
    expect(onSelectPlugin).toHaveBeenLastCalledWith("plugin:Fourth");

    // While a plugin page is on screen it is the current page, and no module is.
    view.rerender(rail({ onSelect, onSelectPlugin, pluginItems, pluginRailCount: 3, activeTab: "extensions", activePlugin: "plugin:Board" }));
    expect(screen.getByRole("button", { name: "Board" }).getAttribute("aria-current")).toBe("page");
    expect(screen.getByRole("button", { name: "对话" }).getAttribute("aria-current")).toBeNull();
    // Without plugin pages the rail is what it was.
    view.rerender(rail());
    expect(document.querySelector(".app-rail-divider")).toBeNull();
  });

  it("shows eight plugin pages in the rail by default and keeps More for the rest even with no optional modules", async () => {
    const user = userEvent.setup();
    const pluginItems = Array.from({ length: 9 }, (_, index) => ({ id: `plugin:P${index + 1}`, label: `P${index + 1}`, icon: <span /> }));
    const view = render(rail({ moreItems: [], pluginItems }));
    for (let index = 1; index <= 8; index += 1) expect(screen.getByRole("button", { name: `P${index}` })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "P9" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "更多功能" }));
    const menu = screen.getByRole("menu");
    expect(within(menu).getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["P9"]);
    expect(menu.querySelector(".app-rail-menu-divider")).toBeNull();
    // Exactly eight: nothing overflows, so with no optional modules there is no More.
    view.rerender(rail({ moreItems: [], pluginItems: pluginItems.slice(0, 8) }));
    expect(screen.queryByRole("button", { name: "更多功能" })).toBeNull();
  });

  it("pins footer utility items like Settings in the rail footer", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    render(rail({
      moreItems: moreItems.filter((item) => item.id !== "settings"),
      footerItems: [{ id: "settings", label: "设置", icon: <span /> }],
      activeTab: "settings",
      onSelect,
    }));
    const settingsBtn = screen.getByRole("button", { name: "设置" });
    expect(settingsBtn.getAttribute("aria-current")).toBe("page");
    expect(settingsBtn.closest(".app-rail-footer")).not.toBeNull();
    await user.click(settingsBtn);
    expect(onSelect).toHaveBeenCalledWith("settings");
  });
});
