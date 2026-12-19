import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

export type ContextMenuEntry =
  | {
      kind: "divider";
      id: string;
    }
  | {
      kind?: "action";
      id: string;
      label: string;
      disabled?: boolean;
      danger?: boolean;
      onSelect: () => void;
    };

interface Props {
  x: number;
  y: number;
  label: string;
  items: ContextMenuEntry[];
  className?: string;
  onClose: () => void;
}

/**
 * Reusable portalled context menu with viewport clamping, keyboard navigation,
 * native-menu suppression, and dismissal on outside pointer, scroll, resize,
 * blur, or Escape.
 */
export default function ContextMenu({
  x,
  y,
  label,
  items,
  className = "file-path-menu",
  onClose,
}: Props) {
  const [pos, setPos] = useState({ x, y });
  const menuRef = useRef<HTMLDivElement>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;

  useLayoutEffect(() => {
    const el = menuRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const margin = 8;
    const maxX = Math.max(margin, window.innerWidth - rect.width - margin);
    const maxY = Math.max(margin, window.innerHeight - rect.height - margin);
    const nx = Math.min(Math.max(margin, x), maxX);
    const ny = Math.min(Math.max(margin, y), maxY);
    setPos((prev) => (prev.x === nx && prev.y === ny ? prev : { x: nx, y: ny }));
  }, [x, y, items.length]);

  useEffect(() => {
    const onPointerDown = (event: PointerEvent | MouseEvent) => {
      if (!menuRef.current?.contains(event.target as Node)) {
        closeRef.current();
      }
    };
    const onScroll = (event: Event) => {
      if (!menuRef.current?.contains(event.target as Node)) {
        closeRef.current();
      }
    };
    const onDismiss = () => closeRef.current();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        closeRef.current();
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("mousedown", onPointerDown, true);
    document.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onDismiss);
    window.addEventListener("blur", onDismiss);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("mousedown", onPointerDown, true);
      document.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onDismiss);
      window.removeEventListener("blur", onDismiss);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, []);

  if (typeof document === "undefined" || items.length === 0) return null;

  return createPortal(
    <div
      ref={menuRef}
      className={className}
      style={{ left: pos.x, top: pos.y }}
      role="menu"
      aria-label={label}
      onContextMenu={(event) => event.preventDefault()}
      onPointerDown={(event) => event.stopPropagation()}
      onMouseDown={(event) => event.stopPropagation()}
      onKeyDown={(event) => {
        const buttons = Array.from(
          menuRef.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [],
        );
        if (buttons.length === 0) return;
        const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
        if (event.key === "ArrowDown") {
          event.preventDefault();
          buttons[(index + 1) % buttons.length]?.focus();
        } else if (event.key === "ArrowUp") {
          event.preventDefault();
          buttons[(index <= 0 ? buttons.length - 1 : index - 1)]?.focus();
        } else if (event.key === "Home") {
          event.preventDefault();
          buttons[0]?.focus();
        } else if (event.key === "End") {
          event.preventDefault();
          buttons[buttons.length - 1]?.focus();
        }
      }}
    >
      {items.map((entry) =>
        entry.kind === "divider" ? (
          <div key={entry.id} className="file-path-menu-divider" role="separator" />
        ) : (
          <button
            key={entry.id}
            type="button"
            role="menuitem"
            disabled={entry.disabled}
            className={entry.danger ? "danger" : undefined}
            onClick={() => {
              closeRef.current();
              entry.onSelect();
            }}
          >
            {entry.label}
          </button>
        ),
      )}
    </div>,
    document.body,
  );
}
