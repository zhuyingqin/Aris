// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "../api/transport";
import OcrModelSettings from "./OcrModelSettings";

vi.mock("../api/transport", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const absent = { installed: false, enabled: false };
const active = { installed: true, enabled: true };
const idle = { installed: true, enabled: false };
const initial = { bundled: true, small: absent, orientation: absent };

afterEach(() => { cleanup(); call.mockReset(); });

it("only requests a download on explicit selection and toggles cached weights offline", async () => {
  call.mockResolvedValueOnce(initial)
    .mockResolvedValueOnce({ ...initial, small: active })
    .mockResolvedValueOnce({ ...initial, small: idle })
    .mockResolvedValueOnce({ ...initial, small: active });
  render(<OcrModelSettings language="cn" />);
  const button = await screen.findByRole("button", { name: /下载并启用.*Small/ });
  expect(call.mock.calls).toEqual([["ocr_models_status"]]);
  fireEvent.click(button);
  fireEvent.click(await screen.findByRole("button", { name: /^停用.*Small/ }));
  fireEvent.click(await screen.findByRole("button", { name: /^启用.*Small/ }));
  await screen.findByRole("button", { name: /^停用.*Small/ });
  expect(call.mock.calls.slice(1)).toEqual([
    ["ocr_model_set", { pack: "small", enabled: true, allowDownload: true }],
    ["ocr_model_set", { pack: "small", enabled: false, allowDownload: false }],
    ["ocr_model_set", { pack: "small", enabled: true, allowDownload: false }],
  ]);
});

it("never downloads a damaged model in response to an offline enable", async () => {
  call.mockResolvedValueOnce({ ...initial, orientation: idle })
    .mockRejectedValueOnce("OCR model missing or damaged; download again")
    .mockResolvedValueOnce({ ...initial, orientation: active });
  render(<OcrModelSettings language="en" />);
  fireEvent.click(await screen.findByRole("button", { name: /^Enable.*orientation/ }));
  await screen.findByRole("alert");
  expect(call).toHaveBeenCalledTimes(2);
  expect(call).toHaveBeenLastCalledWith("ocr_model_set", { pack: "orientation", enabled: true, allowDownload: false });
  fireEvent.click(screen.getByRole("button", { name: /Download again/ }));
  await screen.findByRole("button", { name: /Disable/ });
  expect(call).toHaveBeenLastCalledWith("ocr_model_set", { pack: "orientation", enabled: true, allowDownload: true });
});

it("offers no downloads when the native reader is unavailable", async () => {
  call.mockResolvedValueOnce({ ...initial, bundled: false });
  render(<OcrModelSettings language="es" />);
  await screen.findByText(/OCR del sistema/);
  expect(screen.queryByRole("button")).toBeNull();
});

it("prevents overlapping requests and allows a failed download to be retried", async () => {
  let fail!: (error: Error) => void;
  call.mockResolvedValueOnce(initial).mockReturnValueOnce(new Promise((_, reject) => { fail = reject; }))
    .mockResolvedValueOnce({ ...initial, orientation: active });
  render(<OcrModelSettings language="en" />);
  fireEvent.click(await screen.findByRole("button", { name: /Download.*orientation/ }));
  expect(screen.getByRole("button", { name: /Small/ }).hasAttribute("disabled")).toBe(true);
  fail(new Error("network error"));
  await screen.findByRole("alert");
  fireEvent.click(screen.getByRole("button", { name: /Download.*orientation/ }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  await screen.findByRole("button", { name: /Disable.*orientation/ });
});
