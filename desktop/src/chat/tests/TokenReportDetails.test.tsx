// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import type { TokenReport } from "../../api/tauri";
import TokenReportDetails from "../TokenReportDetails";

const estimate = { tools: 45, skills: 12, instructions: 2, system: 42, messages: 45, calls: 0,
  results: 100, images: 0, commonPrefix: 100, change: "tools" };
const report: TokenReport = { tokens: 800, measured: 1, estimatedUsd: 0.0123, attempts: [
  { request: 1, send: 1, protocol: "chat", outcome: "resent", estimate },
  { request: 1, send: 2, protocol: "chat", outcome: "ok", estimate: { ...estimate, change: "identical" },
    usage: { prompt: 700, output: 100, read: 300, write: 0, fresh: 400 } },
] };

afterEach(cleanup);

test("switches attempts and distinguishes missing usage in the project summary", () => {
  render(<TokenReportDetails report={report} language="cn" />);
  fireEvent.click(screen.getByText("查看请求明细"));
  expect(screen.getByText("内容相同")).toBeTruthy();
  expect(screen.getByText("700 / 100")).toBeTruthy();
  expect(screen.getByText("300 / 0")).toBeTruthy();
  expect(screen.getByText("800")).toBeTruthy();
  expect(screen.getByText("≈ $0.0123")).toBeTruthy();
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "0" } });
  expect(screen.queryByText("700 / 100")).toBeNull();
  expect(screen.getByText("此请求未返回用量，不计入合计。")).toBeTruthy();
  expect(screen.getAllByText("工具定义")).toHaveLength(2);
});

test("does not report zero or a cost when all requests lack usage", () => {
  render(<TokenReportDetails language="cn" report={{ ...report, tokens: 0, measured: 0,
    attempts: [report.attempts[0]] }} />);
  expect(screen.getByText("—")).toBeTruthy();
  expect(screen.queryByText("≈ $0.0123")).toBeNull();
  expect(screen.getByText("此请求未返回用量，不计入合计。")).toBeTruthy();
});

test("leaves out an empty report", () => {
  render(<TokenReportDetails report={{ tokens: 0, measured: 0, attempts: [] }} language="cn" />);
  expect(screen.queryByText("上一轮 Token 统计")).toBeNull();
});

test("resets request selection when the inline report is replaced", () => {
  const view = render(<TokenReportDetails report={report} language="cn" />);
  expect(screen.getByText("800")).toBeTruthy();
  expect(screen.getByText("查看请求明细").closest("details")?.open).toBe(false);
  const select = screen.getByLabelText("请求") as HTMLSelectElement;
  fireEvent.change(select, { target: { value: "0" } });
  expect(select.value).toBe("0");
  view.rerender(<TokenReportDetails report={{ ...report }} language="cn" />);
  expect(select.value).toBe("1");
  expect(screen.getByText("700 / 100")).toBeTruthy();
});
