// @vitest-environment jsdom

import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { NewApiAccount } from "../api/tauri";
import { profileStats } from "../api/tauri";
import { PROFILE_AVATAR_CACHE_KEY, writeProfileAvatar } from "../profileAvatar";
import type { ProfileStats } from "../types";
import Profile from "./Profile";
import { PROFILE_STATS_CACHE_KEY, writeCachedProfileStats } from "./profileStatsCache";

const mocks = vi.hoisted(() => ({ backendAvailable: false }));

vi.mock("../api/transport", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api/transport")>()),
  hasNativeBackend: () => mocks.backendAvailable,
}));

vi.mock("../api/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api/tauri")>()),
  profileStats: vi.fn(),
}));

const account: NewApiAccount = {
  username: "real-user",
  displayName: "Real Researcher",
  role: 1,
  isAdmin: false,
  subscriptionName: "Research",
  subscriptionDesc: "",
  subscriptionQuota: 0,
  subscriptionUsedQuota: 0,
  group: "default",
  groupDesc: "",
  groupRatio: "1",
  quota: 0,
  usedQuota: 0,
  models: [],
  model: "gpt-5.5",
};

const stats: ProfileStats = {
  cumulativeTokens: 12_000,
  peakDailyTokens: 1_200,
  totalTurns: 3,
  activeDays: 1,
  currentStreak: 1,
  longestStreak: 1,
  longestTaskSeconds: 7,
  daily: [{ date: "2026-08-26", tokens: 1_200, turns: 3 }],
  byModel: [{ model: "gpt-5.5", provider: "openai", tokens: 12_000, turns: 3 }],
  topSkills: [{ name: "research-wiki", runs: 2 }],
  skillsExplored: 1,
  toolCalls: 4,
  topReasoningEffort: "high",
  metaLoggingEnabled: true,
  since: 1_777_000_000,
};

describe("Settings Profile", () => {
  beforeEach(() => {
    mocks.backendAvailable = false;
    window.localStorage.clear();
    writeCachedProfileStats(null);
    vi.mocked(profileStats).mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
    writeCachedProfileStats(null);
    window.localStorage.clear();
  });

  it("never presents preview identity or generated activity as real data", () => {
    writeCachedProfileStats({ stats, updatedAt: Date.now() });
    render(<Profile account={account} language="cn" />);

    expect(screen.getByText("未登录")).toBeTruthy();
    expect(screen.queryByText("Real Researcher")).toBeNull();
    expect(screen.getByRole("status").textContent).toBe("暂时无法读取本机活动统计。");
    expect(screen.queryByText("/research-wiki")).toBeNull();
    expect(profileStats).not.toHaveBeenCalled();
  });

  it("renders the account and activity returned by the real backend", async () => {
    mocks.backendAvailable = true;
    vi.mocked(profileStats).mockResolvedValue(stats);

    render(<Profile account={account} language="cn" />);

    expect(screen.getByText("Real Researcher")).toBeTruthy();
    expect(screen.getByText("@real-user")).toBeTruthy();
    await screen.findByText("/research-wiki");
    expect(screen.getByRole("tablist", { name: "令牌活动" })).toBeTruthy();
    for (const label of ["累计令牌数", "单日峰值令牌数", "最长任务时长", "当前连续天数", "最长连续天数"]) {
      expect(screen.queryByText(label)).toBeNull();
    }
    expect(screen.queryByText("快速模式")).toBeNull();
  });

  it("aligns skill counts under one heading and scales bars to the most used skill", async () => {
    mocks.backendAvailable = true;
    const longName = "somniq-plugin-development-with-a-long-name";
    vi.mocked(profileStats).mockResolvedValue({ ...stats, topSkills: [
      { name: longName, runs: 2_400 },
      { name: "web-design", runs: 600 },
    ] });
    render(<Profile account={account} language="cn" />);

    const table = await screen.findByRole("table", { name: "最常用的技能" });
    expect(within(table).getByRole("columnheader", { name: "运行次数" })).toBeTruthy();
    expect(within(table).getByTitle(`/${longName}`).textContent).toBe(`/${longName}`);
    expect(within(table).getAllByRole("cell").map((cell) => cell.textContent)).toEqual(["2,400", "600"]);
    const bars = table.querySelectorAll<HTMLElement>(".sp-profile-skill-meter > span");
    expect(Array.from(bars, (bar) => bar.style.width)).toEqual(["100%", "25%"]);
  });

  it("shows an empty message instead of a skill table when no skills were run", async () => {
    mocks.backendAvailable = true;
    vi.mocked(profileStats).mockResolvedValue({ ...stats, topSkills: [] });
    render(<Profile account={account} language="cn" />);

    await screen.findByText("尚无技能调用记录。");
    expect(screen.getByText("最常用的技能")).toBeTruthy();
    expect(screen.queryByText("运行次数")).toBeNull();
  });

  it("loads and removes a locally persisted custom avatar", () => {
    const avatar = "data:image/webp;base64,dGVzdA==";
    expect(writeProfileAvatar(avatar)).toBe(true);

    const { container } = render(<Profile account={account} language="cn" />);
    expect(container.querySelector(".sp-profile-avatar img")?.getAttribute("src")).toBe(avatar);

    fireEvent.click(screen.getByRole("button", { name: "移除" }));
    expect(window.localStorage.getItem(PROFILE_AVATAR_CACHE_KEY)).toBeNull();
    expect(container.querySelector(".sp-profile-avatar img")).toBeNull();
  });

  it("preserves the last snapshot on refresh failure and recovers on retry", async () => {
    mocks.backendAvailable = true;
    vi.useFakeTimers();
    vi.mocked(profileStats).mockResolvedValueOnce(stats).mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce({ ...stats, toolCalls: 9 });
    render(<Profile account={account} language="en" />);
    await act(async () => {});
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    expect(screen.getByText(/Refresh failed/)).toBeTruthy();
    expect(screen.getByText("/research-wiki")).toBeTruthy();
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    expect(screen.queryByText(/Refresh failed/)).toBeNull();
    expect(profileStats).toHaveBeenCalledTimes(3);
    expect(screen.getByText("9")).toBeTruthy();
  });

  it("refreshes on focus and releases listeners when unmounted", async () => {
    mocks.backendAvailable = true;
    vi.useFakeTimers();
    vi.mocked(profileStats).mockResolvedValue(stats);
    const { unmount } = render(<Profile account={account} language="en" />);
    await act(async () => {});
    await act(async () => window.dispatchEvent(new Event("focus")));
    expect(profileStats).toHaveBeenCalledTimes(1);
    vi.setSystemTime(Date.now() + 30_000);
    await act(async () => window.dispatchEvent(new Event("focus")));
    expect(profileStats).toHaveBeenCalledTimes(2);
    unmount();
    window.dispatchEvent(new Event("focus"));
    expect(profileStats).toHaveBeenCalledTimes(2);
  });

  it("shows readable activity without a partial coverage banner", async () => {
    mocks.backendAvailable = true;
    vi.mocked(profileStats).mockResolvedValue({ ...stats, partialData: true });
    render(<Profile account={account} language="en" accountError="Connection failed" />);
    await screen.findByText("gpt-5.5");
    expect(screen.queryByText(/Some historical records could not be read/)).toBeNull();
    expect(screen.getByText("gpt-5.5")).toBeTruthy();
    expect(screen.getByText("/research-wiki")).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toContain("Account refresh failed");
  });

  it("refreshes every 30 seconds without overlapping a pending request", async () => {
    mocks.backendAvailable = true;
    vi.useFakeTimers();
    let resolve!: (value: ProfileStats) => void;
    vi.mocked(profileStats).mockReturnValueOnce(new Promise((done) => { resolve = done; })).mockResolvedValue(stats);
    const { unmount } = render(<Profile account={account} language="en" />);
    await act(async () => { vi.advanceTimersByTime(60_000); });
    expect(profileStats).toHaveBeenCalledTimes(1);
    await act(async () => { resolve(stats); });
    await act(async () => { vi.advanceTimersByTime(30_000); });
    expect(profileStats).toHaveBeenCalledTimes(2);
    unmount();
    vi.advanceTimersByTime(0);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("renders cached activity immediately on re-entry without another scan", async () => {
    mocks.backendAvailable = true;
    vi.mocked(profileStats).mockResolvedValue(stats);
    const first = render(<Profile account={account} language="en" />);
    await screen.findByText("/research-wiki");
    first.unmount();

    render(<Profile account={account} language="en" />);
    expect(screen.getByText("/research-wiki")).toBeTruthy();
    expect(screen.queryByText("Loading…")).toBeNull();
    await act(async () => {});
    expect(profileStats).toHaveBeenCalledTimes(1);
  });

  it("restores a persisted snapshot and refreshes stale activity in the background", async () => {
    mocks.backendAvailable = true;
    window.localStorage.setItem(PROFILE_STATS_CACHE_KEY, JSON.stringify({ stats, updatedAt: Date.now() - 60_000 }));
    let resolve!: (value: ProfileStats) => void;
    vi.mocked(profileStats).mockReturnValue(new Promise((done) => { resolve = done; }));
    render(<Profile account={account} language="en" />);
    expect(screen.getByText("/research-wiki")).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "Cumulative" }));
    expect(screen.getByText(/· 12,000 tokens$/)).toBeTruthy();
    expect(screen.queryByText("Loading…")).toBeNull();
    expect(profileStats).toHaveBeenCalledTimes(1);
    await act(async () => { resolve({ ...stats, cumulativeTokens: 24_000 }); });
    expect(screen.getByText(/· 24,000 tokens$/)).toBeTruthy();
    expect(JSON.parse(window.localStorage.getItem(PROFILE_STATS_CACHE_KEY)!).stats.cumulativeTokens).toBe(24_000);
  });

  it("shares a pending scan across unmounts and caches a result after the page closes", async () => {
    mocks.backendAvailable = true;
    let resolve!: (value: ProfileStats) => void;
    vi.mocked(profileStats).mockReturnValue(new Promise((done) => { resolve = done; }));
    const first = render(<Profile account={account} language="en" />);
    first.unmount();
    const second = render(<Profile account={account} language="en" />);
    expect(profileStats).toHaveBeenCalledTimes(1);
    second.unmount();
    await act(async () => { resolve(stats); });
    render(<Profile account={account} language="en" />);
    expect(screen.getByText("/research-wiki")).toBeTruthy();
    await act(async () => {});
    expect(profileStats).toHaveBeenCalledTimes(1);
  });

  it("keeps the heatmap mode while inactive and stops hidden category polling", async () => {
    mocks.backendAvailable = true;
    vi.useFakeTimers();
    vi.mocked(profileStats).mockResolvedValue(stats);
    const { rerender } = render(<Profile account={account} language="en" />);
    await act(async () => {});
    fireEvent.click(screen.getByRole("tab", { name: "Weekly" }));
    rerender(<Profile account={account} language="en" active={false} />);
    vi.advanceTimersByTime(0);
    expect(vi.getTimerCount()).toBe(0);
    await act(async () => { await vi.advanceTimersByTimeAsync(60_000); window.dispatchEvent(new Event("focus")); });
    expect(profileStats).toHaveBeenCalledTimes(1);
    rerender(<Profile account={account} language="en" />);
    await act(async () => {});
    expect(screen.getByRole("tab", { name: "Weekly" }).getAttribute("aria-selected")).toBe("true");
    expect(profileStats).toHaveBeenCalledTimes(2);
  });

  it("plots 30 UTC days and weights cache hits by prompt volume", async () => {
    mocks.backendAvailable = true;
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-10-05T00:01:00Z"));
    vi.mocked(profileStats).mockResolvedValue({ ...stats, daily: [
      { date: "2026-09-05", tokens: 500, turns: 1, promptTokens: 500, cacheReadTokens: 0 },
      { date: "2026-09-06", tokens: 20, turns: 1, promptTokens: 10, cacheReadTokens: 0 },
      { date: "2026-10-05", tokens: 100, turns: 1, promptTokens: 90, cacheReadTokens: 90 },
    ] });
    render(<Profile account={account} language="en" />);
    await act(async () => {});
    const panel = screen.getByRole("region", { name: "Last 30 days" });
    expect(panel.querySelectorAll("rect")).toHaveLength(30);
    expect(panel.querySelector("strong")?.textContent).toBe("120");
    fireEvent.click(screen.getByRole("button", { name: /Cache hit rate.*90.0%/ }));
    const chart = screen.getByRole("img", { name: /Last 30 days · Cache hit rate/ });
    expect(chart.getAttribute("aria-label")).toContain("100.0%");
    fireEvent.keyDown(chart, { key: "ArrowLeft" });
    expect(chart.getAttribute("aria-label")).toContain("rate —");
    fireEvent.keyDown(chart, { key: "Home" });
    expect(chart.getAttribute("aria-label")).toContain("rate 0.0%");
  });

  it("updates usage and cache rate for presets and inclusive custom UTC dates", async () => {
    mocks.backendAvailable = true;
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-10-05T18:00:00Z"));
    vi.mocked(profileStats).mockResolvedValue({ ...stats, daily: [
      { date: "2026-09-01", tokens: 40, turns: 1, promptTokens: 40, cacheReadTokens: 0 },
      { date: "2026-09-29", tokens: 60, turns: 1, promptTokens: 60, cacheReadTokens: 30 },
    ] });
    render(<Profile account={account} language="en" />);
    await act(async () => {});
    const period = screen.getByRole("combobox", { name: "Date range" });
    const change = (input: HTMLElement, value: string) => fireEvent.change(input, { target: { value } });
    const panel = screen.getByRole("region", { name: "Last 30 days" });
    change(period, "90");
    expect(panel.querySelectorAll("rect")).toHaveLength(90);
    expect(panel.querySelector("strong")?.textContent).toBe("100");
    fireEvent.click(screen.getByRole("button", { name: /Cache hit rate.*30.0%/ }));
    change(period, "7");
    expect(panel.querySelectorAll("rect")).toHaveLength(7);
    expect(panel.querySelector('[aria-pressed="true"]')?.textContent).toContain("50.0%");
    change(period, "custom");
    change(screen.getByLabelText("End date"), "2026-09-29");
    expect(panel.querySelectorAll("rect")).toHaveLength(1);
    change(screen.getByLabelText("Start date"), "2026-09-30");
    expect(screen.getByRole("alert")).toBeTruthy();
    change(screen.getByLabelText("End date"), "2026-10-01");
    expect(panel.textContent).toContain("No usage recorded");
    change(period, "30");
    expect(panel.querySelectorAll("rect")).toHaveLength(30);
    expect(profileStats).toHaveBeenCalledTimes(1);
  });

  it("switches daily cells to weekly bars and a cumulative line with inspectable values", async () => {
    mocks.backendAvailable = true;
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-10-05T12:00:00Z"));
    vi.mocked(profileStats).mockResolvedValue({
      ...stats, cumulativeTokens: 1_050,
      daily: [{ date: "2026-10-04", tokens: 20, turns: 1 }, { date: "2026-10-05", tokens: 30, turns: 1 }],
    });
    render(<Profile account={account} language="en" />);
    await act(async () => {});
    const container = screen.getByRole("tablist", { name: "Token activity" }).closest("section")!;
    expect(container.querySelectorAll(".sp-profile-heatmap .sp-profile-heatmap-cell")).toHaveLength(371);
    expect(container.querySelector(".sp-profile-legend")).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: "Weekly" }));
    expect(container.querySelector(".sp-profile-heatmap")).toBeNull();
    expect(container.querySelector(".sp-profile-legend")).toBeNull();
    expect(container.querySelectorAll(".sp-profile-chart-bar")).toHaveLength(53);
    expect(container.querySelectorAll('.sp-profile-chart-bar[height="0"]')).toHaveLength(52);
    expect(container.querySelector(".sp-profile-chart-detail")?.textContent).toBe("2026-10-04 – 2026-10-05 · 50 tokens");

    fireEvent.click(screen.getByRole("tab", { name: "Cumulative" }));
    expect(container.querySelectorAll(".sp-profile-chart-bar")).toHaveLength(0);
    expect(container.querySelector(".sp-profile-chart-line")).toBeTruthy();
    expect(screen.getByText("2026-10-05 · 1,050 tokens")).toBeTruthy();
    const chart = screen.getByRole("img", { name: /Token activity · Cumulative/ });
    fireEvent.keyDown(chart, { key: "ArrowLeft" });
    expect(screen.getByText("2026-10-04 · 1,020 tokens")).toBeTruthy();
    fireEvent.keyDown(chart, { key: "Home" });
    expect(container.querySelector(".sp-profile-chart-detail")?.textContent).toContain("1,000 tokens");
    fireEvent.keyDown(chart, { key: "End" });
    expect(screen.getByText("2026-10-05 · 1,050 tokens")).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: "Daily" }));
    expect(container.querySelector(".sp-profile-chart")).toBeNull();
    expect(container.querySelectorAll(".sp-profile-heatmap .sp-profile-heatmap-cell")).toHaveLength(371);
    expect(profileStats).toHaveBeenCalledTimes(1);
  });

  it("defers scans until the app window is visible", async () => {
    mocks.backendAvailable = true;
    vi.useFakeTimers();
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
    vi.mocked(profileStats).mockResolvedValue(stats);
    render(<Profile account={account} language="en" />);
    await act(async () => { await vi.advanceTimersByTimeAsync(60_000); window.dispatchEvent(new Event("focus")); });
    expect(profileStats).not.toHaveBeenCalled();
    hidden.mockReturnValue(false);
    await act(async () => document.dispatchEvent(new Event("visibilitychange")));
    expect(screen.getByText("/research-wiki")).toBeTruthy();
    expect(profileStats).toHaveBeenCalledTimes(1);
  });

  it.each(["{invalid json", JSON.stringify({ stats: { daily: null }, updatedAt: 0 })])("ignores an invalid persisted snapshot", async (raw) => {
    mocks.backendAvailable = true;
    window.localStorage.setItem(PROFILE_STATS_CACHE_KEY, raw);
    vi.mocked(profileStats).mockResolvedValue(stats);
    render(<Profile account={account} language="en" />);
    await screen.findByText("/research-wiki");
    expect(profileStats).toHaveBeenCalledTimes(1);
  });

  it("uses its memory snapshot when local storage is unavailable", async () => {
    mocks.backendAvailable = true;
    window.localStorage.setItem(PROFILE_STATS_CACHE_KEY, JSON.stringify({ stats: { ...stats, topReasoningEffort: "low" }, updatedAt: Date.now() - 60_000 }));
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("Storage full"); });
    vi.mocked(profileStats).mockResolvedValue(stats);
    const first = render(<Profile account={account} language="en" />);
    await screen.findByText("high");
    first.unmount();
    const second = render(<Profile account={account} language="en" />);
    expect(screen.getByText("high")).toBeTruthy();
    await act(async () => {});
    expect(profileStats).toHaveBeenCalledTimes(1);
    second.unmount();
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("Storage unavailable"); });
    render(<Profile account={account} language="en" />);
    expect(screen.getByText("/research-wiki")).toBeTruthy();
    await act(async () => {});
    expect(profileStats).toHaveBeenCalledTimes(1);
  });

  it("omits the activity scope, update timestamp and combined refresh action", async () => {
    mocks.backendAvailable = true;
    vi.mocked(profileStats).mockResolvedValue(stats);
    const { container } = render(<Profile account={account} language="en" />);
    await screen.findByText("/research-wiki");
    expect(screen.queryByText("Activity recorded across projects on this device")).toBeNull();
    expect(screen.queryByText(/Updated at/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Refresh profile and statistics" })).toBeNull();
    expect(container.querySelector(".sp-profile-data-head")).toBeNull();
  });
});
