import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";
import { isTauri, onChatDone, onChatError } from "../api/tauri";
import { tr, type Language } from "../store";
import { SvgIcon } from "../SvgIcon";
import { isExpectedStopError } from "./chatRunHelpers";
import type { ChatSession } from "./types";
import { getTurnDoneNoticePrefs, playTurnDoneChime, postTurnDoneSystemNotice, turnDonePreview } from "./turnDoneNotice";
import "./ChatTurnDoneNotice.css";

interface Notice {
  key: number;
  sessionId: string;
  title: string;
  preview: string;
  failed: boolean;
  paused: boolean;
}

interface Props {
  language: Language;
  sessions: ChatSession[];
  currentId: string;
  /** The Chat transcript is the surface on screen right now. */
  chatVisible: boolean;
  onOpen: (sessionId: string) => void;
}

const AUTO_DISMISS_MS = 8000;
const MAX_NOTICES = 3;

function windowFocused() {
  return typeof document !== "undefined"
    && document.visibilityState === "visible"
    && document.hasFocus();
}

/**
 * Corner bubbles + chime for finished chat turns. Mounted once, by the
 * primary window's standalone Chat, so a turn never rings twice.
 */
export default function ChatTurnDoneNotice({ language, sessions, currentId, chatVisible, onOpen }: Props) {
  const [notices, setNotices] = useState<Notice[]>([]);
  const state = useRef({ sessions, currentId, chatVisible, language });
  state.current = { sessions, currentId, chatVisible, language };
  const nextKey = useRef(1);
  const timers = useRef(new Map<number, number>());

  const dismiss = useCallback((key: number) => {
    const timer = timers.current.get(key);
    if (timer != null) window.clearTimeout(timer);
    timers.current.delete(key);
    setNotices((current) => current.filter((notice) => notice.key !== key));
  }, []);

  const arm = useCallback((key: number) => {
    const previous = timers.current.get(key);
    if (previous != null) window.clearTimeout(previous);
    timers.current.set(key, window.setTimeout(() => dismiss(key), AUTO_DISMISS_MS));
  }, [dismiss]);

  const hold = useCallback((key: number) => {
    const timer = timers.current.get(key);
    if (timer != null) window.clearTimeout(timer);
    timers.current.delete(key);
  }, []);

  useEffect(() => {
    const announce = (sessionId: string, text: string, failed: boolean, paused = false) => {
      const { sessions: known, currentId: openId, chatVisible: visible, language: lang } = state.current;
      // Title generation, reviewers and other internal runs use sessions the
      // user never sees; only conversations in the sidebar get an alert.
      const session = known.find((item) => item.id === sessionId);
      if (!session) return;
      const prefs = getTurnDoneNoticePrefs();
      const focused = windowFocused();
      if (prefs.sound && !paused) playTurnDoneChime(failed ? "error" : "done");
      const title = session.title?.trim() || tr(lang, "对话", "Chat", "Chat");
      const preview = failed ? text : turnDonePreview(text);
      if (!focused && isTauri()) {
        void getCurrentWindow().requestUserAttention(UserAttentionType.Informational).catch(() => {});
        if (prefs.system) {
          const heading = paused
            ? tr(lang, "任务已暂停，尚未完成", "Task paused, work remains", "Tarea en pausa, queda trabajo")
            : failed
            ? tr(lang, "对话出错结束", "Chat stopped with an error", "El chat terminó con un error")
            : tr(lang, "对话已完成", "Chat finished", "Chat terminado");
          void postTurnDoneSystemNotice(`${heading} · ${title}`, preview);
        }
      }
      // Someone reading this very conversation already sees the end.
      if (!prefs.bubble || (focused && visible && openId === sessionId)) return;
      const key = nextKey.current++;
      const notice: Notice = {
        key,
        sessionId,
        title,
        preview,
        failed,
        paused,
      };
      setNotices((current) => {
        const kept = current.filter((item) => item.sessionId !== sessionId);
        for (const dropped of current) {
          if (!kept.includes(dropped)) hold(dropped.key);
        }
        const next = [...kept, notice];
        for (const overflow of next.slice(0, Math.max(0, next.length - MAX_NOTICES))) hold(overflow.key);
        return next.slice(-MAX_NOTICES);
      });
      arm(key);
    };

    let disposed = false;
    const unlisteners: (() => void)[] = [];
    const retain = (unlisten: () => void) => {
      if (typeof unlisten !== "function") return;
      if (disposed) unlisten();
      else unlisteners.push(unlisten);
    };
    void Promise.resolve()
      .then(() => onChatDone(({ sessionId, text, outcome }) => announce(sessionId, text ?? "", false, !!outcome && outcome !== "completed")))
      .then(retain).catch(() => {});
    void Promise.resolve()
      .then(() => onChatError(({ sessionId, message }) => {
        // Pressing Stop is the user ending the turn themselves.
        if (isExpectedStopError(message)) return;
        announce(sessionId, turnDonePreview(message, 120), true);
      }))
      .then(retain).catch(() => {});
    const pending = timers.current;
    return () => {
      disposed = true;
      for (const unlisten of unlisteners) unlisten();
      for (const timer of pending.values()) window.clearTimeout(timer);
      pending.clear();
    };
  }, [arm, hold]);

  if (notices.length === 0 || typeof document === "undefined") return null;
  return createPortal(
    <div className="turn-done-stack" role="status" aria-live="polite">
      {notices.map((notice) => (
        <div
          key={notice.key}
          className={`turn-done-bubble${notice.failed ? " failed" : ""}`}
          onMouseEnter={() => hold(notice.key)}
          onMouseLeave={() => arm(notice.key)}
        >
          <span className="turn-done-icon" aria-hidden="true">
            <SvgIcon name={notice.paused ? "clock" : notice.failed ? "close" : "check"} size={14} />
          </span>
          <button
            type="button"
            className="turn-done-body"
            onClick={() => {
              dismiss(notice.key);
              onOpen(notice.sessionId);
            }}
          >
            <span className="turn-done-heading">
              {notice.paused
                ? tr(language, "任务已暂停，尚未完成", "Task paused, work remains", "Tarea en pausa, queda trabajo")
                : notice.failed
                ? tr(language, "对话出错结束", "Chat stopped with an error", "El chat terminó con un error")
                : tr(language, "对话已完成", "Chat finished", "Chat terminado")}
            </span>
            <span className="turn-done-title">{notice.title}</span>
            {notice.preview && <span className="turn-done-preview">{notice.preview}</span>}
            <span className="turn-done-open">{tr(language, "点击查看", "Click to open", "Haz clic para abrir")}</span>
          </button>
          <button
            type="button"
            className="turn-done-close"
            aria-label={tr(language, "关闭", "Dismiss", "Cerrar")}
            onClick={() => dismiss(notice.key)}
          >
            <SvgIcon name="close" size={12} />
          </button>
        </div>
      ))}
    </div>,
    document.body,
  );
}
