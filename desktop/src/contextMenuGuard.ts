/**
 * Suppress the WebView's raw browser context menu ("Back", "Reload", "Print",
 * "Save as", "Inspect") across desktop surfaces that do not render their own
 * custom context menu, while keeping native copy/paste/cut menus working inside
 * text inputs, editors, and active text selections.
 */

const NON_TEXT_INPUT_TYPES = new Set([
  "button",
  "checkbox",
  "color",
  "file",
  "hidden",
  "image",
  "radio",
  "range",
  "reset",
  "submit",
]);

function isEditableContextTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  const input = target.closest("input");
  if (input) {
    const type = (input.getAttribute("type") ?? "text").toLowerCase();
    return !NON_TEXT_INPUT_TYPES.has(type);
  }
  return Boolean(
    target.closest("textarea, [contenteditable=''], [contenteditable='true'], .cm-content, .monaco-editor"),
  );
}

function hasActiveTextSelectionAt(target: EventTarget | null): boolean {
  const selection = window.getSelection?.();
  if (!selection || selection.isCollapsed || !selection.toString().trim()) return false;
  if (!(target instanceof Node)) return false;
  // Don't leak the browser menu when right-clicking a button/menu chrome even
  // if some unrelated text elsewhere on the page happens to be highlighted.
  if (target instanceof Element && target.closest("button, [role='menu'], [role='menuitem']")) {
    return false;
  }
  for (let i = 0; i < selection.rangeCount; i += 1) {
    const range = selection.getRangeAt(i);
    if (range.intersectsNode(target)) return true;
  }
  return false;
}

export function shouldAllowNativeContextMenu(target: EventTarget | null): boolean {
  return isEditableContextTarget(target) || hasActiveTextSelectionAt(target);
}

export function installContextMenuGuard(): () => void {
  const handle = (event: MouseEvent) => {
    if (event.defaultPrevented) return;
    if (shouldAllowNativeContextMenu(event.target)) return;
    event.preventDefault();
  };
  document.addEventListener("contextmenu", handle);
  return () => document.removeEventListener("contextmenu", handle);
}
