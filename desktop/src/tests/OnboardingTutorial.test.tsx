// @vitest-environment jsdom

import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import OnboardingTutorial, { ONBOARDING_STORAGE_KEY, placeCard, replayOnboarding, type Rect } from "../OnboardingTutorial";
import { useStore } from "../store";

beforeEach(() => {
  localStorage.clear();
  useStore.setState({ language: "cn" });
});

afterEach(() => {
  cleanup();
  localStorage.clear();
});

async function advanceUntil(user: ReturnType<typeof userEvent.setup>, heading: RegExp) {
  for (let step = 0; step < 10; step += 1) {
    if (screen.queryByRole("dialog", { name: heading })) return;
    const primary = screen.getAllByRole("button").find((button) => button.classList.contains("onboarding-primary"));
    await user.click(primary!);
  }
  throw new Error(`never reached ${heading}`);
}

describe("OnboardingTutorial", () => {
  it("opens with a welcome step for first-time users", () => {
    render(<OnboardingTutorial />);

    expect(screen.getByRole("dialog", { name: /欢迎使用 SomniQ Studio/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: "跳过引导" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "开始了解" })).toBeTruthy();
    expect(screen.getByText("交代任务")).toBeTruthy();
  });

  it("renders the tutorial in Spanish", () => {
    useStore.setState({ language: "es" });
    render(<OnboardingTutorial />);

    expect(screen.getByRole("dialog", { name: /Te damos la bienvenida/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Omitir recorrido" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Muéstrame" })).toBeTruthy();
  });

  it("persists the seen flag when skipped", async () => {
    const user = userEvent.setup();
    render(<OnboardingTutorial />);

    await user.click(screen.getByRole("button", { name: "跳过引导" }));

    expect(screen.queryByRole("dialog")).toBeNull();
    expect(localStorage.getItem(ONBOARDING_STORAGE_KEY)).toBe("done");
  });

  it("closes from the header close button and Escape", async () => {
    const user = userEvent.setup();
    render(<OnboardingTutorial />);

    await user.click(screen.getByRole("button", { name: "关闭引导" }));
    expect(screen.queryByRole("dialog")).toBeNull();

    act(() => replayOnboarding());
    expect(screen.getByRole("dialog")).toBeTruthy();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("does not show again after completion", () => {
    localStorage.setItem(ONBOARDING_STORAGE_KEY, "done");

    render(<OnboardingTutorial />);

    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("does not interrupt users with existing local app state", () => {
    localStorage.setItem("aris-chat-current-id", "chat-existing");

    render(<OnboardingTutorial />);

    expect(screen.queryByRole("dialog")).toBeNull();
    expect(localStorage.getItem(ONBOARDING_STORAGE_KEY)).toBe("done");
  });

  it("walks every step and closes after the last one", async () => {
    const user = userEvent.setup();
    render(<OnboardingTutorial modules={["对话", "代码", "文献"]} />);

    await advanceUntil(user, /先选好项目文件夹/);
    await advanceUntil(user, /在这里交代研究任务/);
    await advanceUntil(user, /左侧图标栏/);
    expect(screen.getByText("代码")).toBeTruthy();
    expect(screen.getByText("文献")).toBeTruthy();
    await advanceUntil(user, /设置与账户/);

    await user.click(screen.getByRole("button", { name: "开始使用" }));

    expect(screen.queryByRole("dialog")).toBeNull();
    expect(localStorage.getItem(ONBOARDING_STORAGE_KEY)).toBe("done");
  });

  it("can return to the previous step with the button or the left arrow", async () => {
    const user = userEvent.setup();
    render(<OnboardingTutorial />);

    await user.click(screen.getByRole("button", { name: "开始了解" }));
    expect(screen.getByRole("dialog", { name: /先选好项目文件夹/ })).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "上一步" }));
    expect(screen.getByRole("dialog", { name: /欢迎使用/ })).toBeTruthy();

    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("dialog", { name: /先选好项目文件夹/ })).toBeTruthy();
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByRole("dialog", { name: /欢迎使用/ })).toBeTruthy();
  });

  it("can be replayed after it was completed", () => {
    localStorage.setItem(ONBOARDING_STORAGE_KEY, "done");
    render(<OnboardingTutorial />);
    expect(screen.queryByRole("dialog")).toBeNull();

    act(() => replayOnboarding());

    expect(screen.getByRole("dialog", { name: /欢迎使用/ })).toBeTruthy();
  });
});

describe("placeCard", () => {
  const rect = (left: number, top: number, width: number, height: number): Rect =>
    ({ left, top, width, height, right: left + width, bottom: top + height });
  const card = { width: 360, height: 260 };
  const covers = (position: { left: number; top: number }, target: Rect) =>
    position.left < target.right && position.left + card.width > target.left
    && position.top < target.bottom && position.top + card.height > target.top;

  it("puts the card beside the target when it fits", () => {
    const rail = rect(0, 40, 56, 400);
    const position = placeCard(rail, card, ["right"], { width: 1440, height: 900 });
    expect(position.placement).toBe("right");
    expect(covers(position, rail)).toBe(false);
  });

  it("tries the next placement when the first one runs off screen", () => {
    const composer = rect(160, 40, 800, 60);
    const position = placeCard(composer, card, ["top", "bottom"], { width: 1093, height: 590 });
    expect(position.placement).toBe("bottom");
    expect(position.top + card.height).toBeLessThanOrEqual(590);
  });

  it("falls back to the corner that hides the least of a large target on a small screen", () => {
    const composer = rect(160, 200, 800, 100);
    const position = placeCard(composer, card, ["top", "right", "left"], { width: 1093, height: 450 });
    expect(position.placement).toBe("corner");
    expect(position.left).toBeGreaterThanOrEqual(12);
    expect(position.top).toBeGreaterThanOrEqual(12);
    expect(position.top + card.height).toBeLessThanOrEqual(450);
  });

  it("stays inside the viewport", () => {
    const button = rect(1000, 8, 60, 28);
    const position = placeCard(button, card, ["bottom"], { width: 1093, height: 590 });
    expect(position.left + card.width).toBeLessThanOrEqual(1093 - 12);
    expect(position.top).toBeGreaterThan(36);
  });
});
