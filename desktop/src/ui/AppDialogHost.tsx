import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { tr } from "../language";
import { useStore } from "../store";
import { subscribeAppDialogs, type AppDialogRequest } from "./appDialog";
import "./AppDialog.css";

function defaultTitle(request: AppDialogRequest, language: "cn" | "en" | "es"): string {
  if (request.title) return request.title;
  if (request.kind === "alert") return tr(language, "提示", "Notice", "Aviso");
  if (request.kind === "prompt") return tr(language, "输入信息", "Enter value", "Introducir valor");
  if (request.tone === "danger") return tr(language, "确认操作", "Confirm action", "Confirmar acción");
  return tr(language, "确认", "Confirm", "Confirmar");
}

export default function AppDialogHost() {
  const language = useStore((state) => state.language);
  const [queue, setQueue] = useState<AppDialogRequest[]>([]);
  const [inputValue, setInputValue] = useState("");
  const current = queue[0] ?? null;
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const confirmButtonRef = useRef<HTMLButtonElement | null>(null);
  const cancelButtonRef = useRef<HTMLButtonElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const titleId = useId();
  const bodyId = useId();

  useEffect(() => subscribeAppDialogs((request) => {
    setQueue((prev) => [...prev, request]);
  }), []);

  useEffect(() => {
    if (!current) return;
    previousFocusRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (current.kind === "prompt") {
      setInputValue(current.defaultValue);
    }
    const frame = window.requestAnimationFrame(() => {
      if (current.kind === "prompt") {
        inputRef.current?.focus();
        inputRef.current?.select();
      } else if (current.kind === "confirm" && current.tone === "danger") {
        cancelButtonRef.current?.focus();
      } else {
        confirmButtonRef.current?.focus();
      }
    });
    return () => window.cancelAnimationFrame(frame);
  }, [current]);

  const finish = useCallback((accepted: boolean) => {
    if (!current) return;
    const active = current;
    setQueue((prev) => prev.slice(1));
    if (active.kind === "confirm") {
      active.resolve(accepted);
    } else if (active.kind === "prompt") {
      active.resolve(accepted ? inputValue : null);
    } else {
      active.resolve();
    }
    const previous = previousFocusRef.current;
    previousFocusRef.current = null;
    if (previous && previous.isConnected) {
      window.requestAnimationFrame(() => previous.focus());
    }
  }, [current, inputValue]);

  useEffect(() => {
    if (!current) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        finish(false);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [current, finish]);

  if (!current) return null;

  const title = defaultTitle(current, language);
  const confirmLabel = current.confirmLabel ?? (
    current.kind === "alert"
      ? tr(language, "知道了", "OK", "Entendido")
      : tr(language, "确定", "Confirm", "Confirmar")
  );
  const cancelLabel = current.kind !== "alert"
    ? (current.cancelLabel ?? tr(language, "取消", "Cancel", "Cancelar"))
    : null;
  const isDanger = current.kind !== "alert" && current.tone === "danger";

  const handleDialogKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Tab") return;
    const container = dialogRef.current;
    if (!container) return;
    const focusables = Array.from(
      container.querySelectorAll<HTMLElement>(
        'button:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])',
      ),
    );
    if (focusables.length === 0) return;
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  const content = (
    <div
      className="app-dialog-backdrop"
      role="presentation"
      onPointerDown={(event) => {
        if (event.target === event.currentTarget) finish(false);
      }}
    >
      <div
        ref={dialogRef}
        className={`app-dialog${isDanger ? " is-danger" : ""}`}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={bodyId}
        onKeyDown={handleDialogKeyDown}
      >
        <h2 id={titleId} className="app-dialog-title">{title}</h2>
        <p id={bodyId} className="app-dialog-message">{current.message}</p>
        {current.kind === "prompt" && (
          <input
            ref={inputRef}
            className="app-dialog-input"
            type="text"
            value={inputValue}
            placeholder={current.placeholder}
            aria-label={title}
            onChange={(event) => setInputValue(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                finish(true);
              }
            }}
          />
        )}
        <div className="app-dialog-actions">
          {cancelLabel && (
            <button
              ref={cancelButtonRef}
              type="button"
              className="app-dialog-btn"
              onClick={() => finish(false)}
            >
              {cancelLabel}
            </button>
          )}
          <button
            ref={confirmButtonRef}
            type="button"
            className={`app-dialog-btn ${isDanger ? "app-dialog-btn-danger" : "app-dialog-btn-primary"}`}
            onClick={() => finish(true)}
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );

  return typeof document !== "undefined" ? createPortal(content, document.body) : null;
}
