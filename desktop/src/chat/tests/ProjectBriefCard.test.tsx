// @vitest-environment jsdom

import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { notifyReviewPreferenceUpdated, onReviewPreferenceUpdated } from "../../modelEvents";
import ProjectBriefCard, { isPlaceholderMission, useProjectBrief } from "../ProjectBriefCard";

vi.mock("../ChatImagePreview", () => ({
  default: ({ title }: { title?: string }) => <button type="button">{title}</button>,
}));

const brief = {
  mission: "Build durable research continuity.",
  activity: {
    coreFocus: "Review every project conversation and keep the summary current.",
    relatedWork: ["Refresh only after dialogue changes"],
    conversationCount: 4,
    messageCount: 26,
    questionCount: 13,
    reviewer: "openai / gpt-reviewer",
    sourceFingerprint: "sha256:test",
    reviewedAt: "2026-07-11T00:02:00Z",
  },
  intent: {
    objective: "Build a local-first research workspace with durable continuity.",
    confidence: 78,
    status: "emerging" as const,
    evidenceCount: 2,
    createdAt: "2026-07-11T00:00:00Z",
    updatedAt: "2026-07-11T00:01:00Z",
  },
  goal: {
    objective: "Persist project goals across conversations",
    successCriteria: ["A new chat loads the goal", "Focused tests pass"],
    verifiedCriteria: [{
      criterionIndex: 0,
      evidence: ["Focused continuity test passed"],
      reviewer: "openai / gpt-reviewer",
      verifiedAt: "2026-07-11T00:00:30Z",
    }],
    recentStatus: "Goal persistence is implemented.",
    status: "active" as const,
    createdAt: "2026-07-11T00:00:00Z",
    updatedAt: "2026-07-11T00:01:00Z",
  },
};

afterEach(cleanup);

describe("ProjectBriefCard", () => {
  it("syncs the review preference in both directions", async () => {
    const { result } = renderHook(() => useProjectBrief());
    act(() => notifyReviewPreferenceUpdated(true));
    expect(result.current.reviewEnabled).toBe(true);
    const changed = vi.fn();
    const unsubscribe = onReviewPreferenceUpdated(changed);
    try {
      await act(() => result.current.setReviewEnabled(false));
      expect(changed).toHaveBeenCalledWith(false);
      expect(result.current.reviewEnabled).toBe(false);
    } finally {
      unsubscribe();
    }
  });

  it("leaves out the backend's placeholder mission but shows a real one", () => {
    const { rerender } = render(
      <ProjectBriefCard
        brief={{ ...brief, mission: "Demo: define the durable project mission in AGENTS.md." }}
        language="cn"
        onHide={vi.fn()}
        reviewEnabled
        onReviewEnabledChange={vi.fn()}
      />,
    );
    expect(screen.queryByText("使命")).toBeNull();
    expect(screen.queryByText(/define the durable project mission/)).toBeNull();

    rerender(
      <ProjectBriefCard brief={brief} language="cn" onHide={vi.fn()} reviewEnabled onReviewEnabledChange={vi.fn()} />,
    );
    expect(screen.getByText("使命")).toBeTruthy();
    expect(screen.getByText("Build durable research continuity.")).toBeTruthy();
  });

  it("recognizes the placeholder mission whatever the project is called", () => {
    expect(isPlaceholderMission("扩散模型蛋白质设计: define the durable project mission in AGENTS.md.")).toBe(true);
    expect(isPlaceholderMission("Build durable research continuity.")).toBe(false);
  });

  it("shows last-turn tokens and cost alongside context, with expandable request details", () => {
    const report = { tokens: 800, measured: 1, estimatedUsd: 0.0123, attempts: [{
      request: 1, send: 1, protocol: "chat", outcome: "ok",
      estimate: { tools: 45, skills: 12, instructions: 2, system: 42, messages: 45,
        calls: 0, results: 100, images: 0, commonPrefix: 100, change: "identical" },
      usage: { prompt: 700, output: 100, read: 300, write: 0, fresh: 400 },
    }] };
    const { rerender } = render(
      <ProjectBriefCard brief={null} language="cn" onHide={vi.fn()} reviewEnabled onReviewEnabledChange={vi.fn()}
        contextUsed={800} contextMax={100_000} tokenReport={report} />,
    );
    expect(screen.getByLabelText("本对话上下文")).toBeTruthy();
    expect(screen.getByText("上一轮 Token 统计")).toBeTruthy();
    expect(screen.getByText("800")).toBeTruthy();
    expect(screen.getByText("≈ $0.0123")).toBeTruthy();
    const details = screen.getByText("查看请求明细").closest("details")!;
    expect(details.open).toBe(false);
    fireEvent.click(screen.getByText("查看请求明细"));
    expect(details.open).toBe(true);
    expect(screen.getByRole("combobox", { name: "请求" })).toBeTruthy();
    expect(screen.getByText("700 / 100")).toBeTruthy();
    rerender(<ProjectBriefCard brief={null} language="cn" onHide={vi.fn()} reviewEnabled onReviewEnabledChange={vi.fn()} />);
    expect(screen.queryByText("上一轮 Token 统计")).toBeNull();
  });

  it("shows this chat's context use only when it is tracked", () => {
    const { rerender } = render(
      <ProjectBriefCard brief={null} language="cn" onHide={vi.fn()} reviewEnabled onReviewEnabledChange={vi.fn()}
        contextUsed={309_300} contextMax={350_000} compactionBudget={320_000} />,
    );
    const meter = screen.getByLabelText("本对话上下文");
    expect(meter.getAttribute("aria-valuenow")).toBe("88");
    expect(meter.title).toContain("自动压缩阈值 320K");
    expect(meter.className).toContain("is-full");
    expect(screen.getByText("309.3k / 350.0k")).toBeTruthy();
    expect(screen.getByText("88%")).toBeTruthy();
    rerender(<ProjectBriefCard brief={null} language="cn" onHide={vi.fn()} reviewEnabled onReviewEnabledChange={vi.fn()} />);
    expect(screen.queryByLabelText("本对话上下文")).toBeNull();
  });

  it("shows the current focus and goal, with supporting detail expanded by default", () => {
    render(
      <ProjectBriefCard
        brief={brief}
        language="cn"
        onHide={vi.fn()}
        reviewEnabled
        onReviewEnabledChange={vi.fn()}
      />,
    );

    expect(screen.getByText("Review every project conversation and keep the summary current.")).toBeTruthy();
    expect(screen.getByText("Build a local-first research workspace with durable continuity.")).toBeTruthy();
    expect(screen.getByText("Persist project goals across conversations")).toBeTruthy();
    expect(screen.getByText("标准 1/2")).toBeTruthy();
    // The emerging intent is flagged next to the goal heading.
    expect(screen.getByText("识别中")).toBeTruthy();
    expect(screen.getByText(/已覆盖 4 个对话、13 次提问，共 26 条可见消息/)).toBeTruthy();
    const related = screen.getByRole("button", { name: "相关工作 · 1" });
    const milestone = screen.getByRole("button", { name: /里程碑/ });
    expect(related.getAttribute("aria-expanded")).toBe("true");
    expect(milestone.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("Refresh only after dialogue changes")).toBeTruthy();
    expect(screen.getByText("A new chat loads the goal")).toBeTruthy();
    expect(screen.getByText("Focused tests pass")).toBeTruthy();
    expect(screen.getByText("Goal persistence is implemented.")).toBeTruthy();

    fireEvent.click(related);
    expect(screen.queryByText("Refresh only after dialogue changes")).toBeNull();
    expect(screen.getByText("Goal persistence is implemented.")).toBeTruthy();
    fireEvent.click(milestone);
    expect(screen.queryByText("A new chat loads the goal")).toBeNull();
    expect(screen.queryByText("Goal persistence is implemented.")).toBeNull();
    expect(screen.getByText(brief.goal.objective)).toBeTruthy();
  });

  it("puts drift from the main line at the top of the summary", () => {
    render(
      <ProjectBriefCard
        brief={{
          ...brief,
          activity: {
            ...brief.activity,
            drift: {
              evidence: "The last two chats were about colours.",
              suggestion: "Return to receipt checks.",
              detectedAt: "2026-07-11T00:03:00Z",
            },
          },
        }}
        language="cn"
        onHide={vi.fn()}
        reviewEnabled
        onReviewEnabledChange={vi.fn()}
      />,
    );

    const drift = screen.getByRole("status");
    expect(drift.textContent).toContain("偏离主线");
    expect(drift.textContent).toContain("The last two chats were about colours.");
    const body = drift.parentElement!;
    expect(body.firstElementChild).toBe(drift);
  });

  it("supports retracting the floating summary from its right-side control", () => {
    const onHide = vi.fn();
    render(
      <ProjectBriefCard
        brief={brief}
        language="cn"
        onHide={onHide}
        reviewEnabled
        onReviewEnabledChange={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByLabelText("收回项目摘要"));
    expect(onHide).toHaveBeenCalledTimes(1);
  });

  it("lets the user disable automatic review from the project summary", () => {
    const onReviewEnabledChange = vi.fn();
    render(
      <ProjectBriefCard
        brief={brief}
        language="cn"
        onHide={vi.fn()}
        reviewEnabled
        onReviewEnabledChange={onReviewEnabledChange}
      />,
    );

    const toggle = screen.getByRole("switch", { name: "切换自动审核" });
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect(toggle.title).toContain("执行模型判断有必要");
    fireEvent.click(toggle);
    expect(onReviewEnabledChange).toHaveBeenCalledWith(false);
  });

  it("keeps image-assist progress and returned images inside the project summary", () => {
    const onDismissImageAssistActivity = vi.fn();
    render(
      <ProjectBriefCard
        brief={brief}
        language="cn"
        onHide={vi.fn()}
        reviewEnabled
        onReviewEnabledChange={vi.fn()}
        imageAssistActivity={{
          matchId: "6f0f9b52-4a4d-4e77-9f1f-2c9a8b7d6e5f",
          stage: "completed",
          detail: "已接收 1 张图片",
          prompt: "a wind turbine at dusk",
          aspectRatio: "16:9",
          images: ["C:/project/.somniq/artifacts/image-assist/test.png"],
        }}
        onDismissImageAssistActivity={onDismissImageAssistActivity}
      />,
    );

    expect(screen.getByLabelText("图片互助")).toBeTruthy();
    expect(screen.getByText("图片已传回")).toBeTruthy();
    expect(screen.getByText("a wind turbine at dusk")).toBeTruthy();
    expect(screen.getByText("比例 16:9")).toBeTruthy();
    expect(screen.getByText("打开 test.png")).toBeTruthy();
    fireEvent.click(screen.getByLabelText("关闭图片互助记录"));
    expect(onDismissImageAssistActivity).toHaveBeenCalledTimes(1);
  });

  it("shows byte-level progress while an image is being returned", () => {
    render(
      <ProjectBriefCard
        brief={brief}
        language="cn"
        onHide={vi.fn()}
        reviewEnabled
        onReviewEnabledChange={vi.fn()}
        imageAssistActivity={{
          stage: "transferring",
          transferReceivedBytes: 1_572_864,
          transferTotalBytes: 4_194_304,
          transferCompletedArtifacts: 1,
          transferArtifactCount: 2,
          transferDirection: "sending",
        }}
      />,
    );

    expect(screen.getByRole("progressbar", { name: "图片回传进度" })).toBeTruthy();
    expect(screen.getByText("已发送 1.5 MB / 4 MB · 38%")).toBeTruthy();
    expect(screen.getByText("1 / 2 张")).toBeTruthy();
  });
});
