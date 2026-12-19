// @vitest-environment jsdom
import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import TokenReportMenu from "../TokenReportMenu";

test("switches attempts, distinguishes missing usage and closes on session change", () => {
  const estimate = { tools: 45, skills: 12, instructions: 2, system: 42, messages: 45, calls: 0,
    results: 100, images: 0, commonPrefix: 100, change: "tools" };
  const report = { tokens: 800, measured: 1, attempts: [
    { request: 1, send: 1, protocol: "chat", outcome: "resent", estimate },
    { request: 1, send: 2, protocol: "chat", outcome: "ok", estimate: { ...estimate, change: "identical" },
      usage: { prompt: 700, output: 100, read: 300, write: 0, fresh: 400 } },
  ] };
  const view = render(<TokenReportMenu report={report} language="cn" />);
  fireEvent.click(screen.getByRole("button"));
  expect(screen.getByText("内容相同")).toBeTruthy();
  expect(screen.getByText("700 / 100")).toBeTruthy();
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "0" } });
  expect(screen.queryByText("700 / 100")).toBeNull();
  expect(screen.getAllByText("工具定义")).toHaveLength(2);
  view.rerender(<TokenReportMenu report={{ ...report }} language="cn" />);
  expect(screen.queryByRole("combobox")).toBeNull();
});
