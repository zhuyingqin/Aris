// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useStore } from "../store";

const pinMocks = vi.hoisted(() => ({
  screenshotPinImage: vi.fn(() => Promise.resolve("data:image/png;base64,iVBORw0KGgo=")),
  screenshotPinReady: vi.fn(() => Promise.resolve()),
  screenshotPinScale: vi.fn(() => Promise.resolve()),
  screenshotPinCopy: vi.fn(() => Promise.resolve()),
  screenshotPinClose: vi.fn(() => Promise.resolve()),
}));

vi.mock("../api/tauri", () => ({
  isTauri: () => false,
  screenshotPinImage: pinMocks.screenshotPinImage,
  screenshotPinReady: pinMocks.screenshotPinReady,
  screenshotPinScale: pinMocks.screenshotPinScale,
  screenshotPinCopy: pinMocks.screenshotPinCopy,
  screenshotPinClose: pinMocks.screenshotPinClose,
}));

vi.mock("./decodeImage", () => ({
  decodeImage: vi.fn(() => Promise.resolve()),
}));

vi.mock("./screenshotPreview", () => ({
  isScreenshotPinPreviewMode: () => true,
  previewPinImage: () => "data:image/png;base64,iVBORw0KGgo=",
}));

import ScreenshotPin from "./ScreenshotPin";

describe("ScreenshotPin context menu", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it("opens a context menu on right-click instead of immediately closing the pin", async () => {
    useStore.setState({ language: "en" });
    const { container } = render(<ScreenshotPin />);
    const surface = container.querySelector<HTMLElement>(".screenshot-pin")!;

    fireEvent.contextMenu(surface, { clientX: 60, clientY: 50 });
    expect(pinMocks.screenshotPinClose).not.toHaveBeenCalled();

    const menu = await screen.findByRole("menu", { name: "Pin options" });
    expect(menu).toBeTruthy();

    fireEvent.click(screen.getByRole("menuitem", { name: "Copy image" }));
    expect(pinMocks.screenshotPinCopy).toHaveBeenCalledOnce();
    expect(screen.queryByRole("menu")).toBeNull();

    fireEvent.contextMenu(surface, { clientX: 60, clientY: 50 });
    fireEvent.click(screen.getByRole("menuitem", { name: "Reset size (100%)" }));
    expect(pinMocks.screenshotPinScale).toHaveBeenCalledWith(1);

    fireEvent.contextMenu(surface, { clientX: 60, clientY: 50 });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(pinMocks.screenshotPinClose).not.toHaveBeenCalled();

    fireEvent.contextMenu(surface, { clientX: 60, clientY: 50 });
    fireEvent.click(screen.getByRole("menuitem", { name: "Close pin" }));
    expect(pinMocks.screenshotPinClose).toHaveBeenCalledOnce();
  });
});
