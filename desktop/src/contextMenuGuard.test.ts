// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { installContextMenuGuard } from "./contextMenuGuard";

describe("installContextMenuGuard", () => {
  let uninstall: (() => void) | null = null;

  afterEach(() => {
    uninstall?.();
    uninstall = null;
    document.body.innerHTML = "";
    window.getSelection()?.removeAllRanges();
  });

  it("blocks the native menu on generic chrome and non-text inputs", () => {
    uninstall = installContextMenuGuard();
    const button = document.createElement("button");
    const checkbox = document.createElement("input");
    checkbox.type = "checkbox";
    document.body.append(button, checkbox);

    const buttonEvent = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    button.dispatchEvent(buttonEvent);
    expect(buttonEvent.defaultPrevented).toBe(true);

    const checkboxEvent = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    checkbox.dispatchEvent(checkboxEvent);
    expect(checkboxEvent.defaultPrevented).toBe(true);
  });

  it("allows the native menu inside text inputs, textareas, and contenteditable editors", () => {
    uninstall = installContextMenuGuard();
    const input = document.createElement("input");
    input.type = "text";
    const textarea = document.createElement("textarea");
    const editable = document.createElement("div");
    editable.setAttribute("contenteditable", "true");
    document.body.append(input, textarea, editable);

    for (const target of [input, textarea, editable]) {
      const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
      target.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(false);
    }
  });

  it("allows the native menu on active text selections but still blocks buttons", () => {
    uninstall = installContextMenuGuard();
    const paragraph = document.createElement("p");
    paragraph.textContent = "Selectable research note";
    const button = document.createElement("button");
    button.textContent = "Action";
    document.body.append(paragraph, button);

    const range = document.createRange();
    range.selectNodeContents(paragraph);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);

    const textEvent = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    paragraph.dispatchEvent(textEvent);
    expect(textEvent.defaultPrevented).toBe(false);

    const buttonEvent = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    button.dispatchEvent(buttonEvent);
    expect(buttonEvent.defaultPrevented).toBe(true);
  });
});
