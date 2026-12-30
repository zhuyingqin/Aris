// Composer-state layer of the Chat controller. Owns everything about the input
// surface: the draft text + attachments (persisted on the session), the
// edit-in-place target, focus requests, composer height, the file-path context
// menu, and drag-and-drop file attaching. Nothing here talks to the run/stream
// backend — it only reads the current session and mutates its draft.

import { useCallback, useEffect, useState } from "react";
import { attachmentFromFile } from "./ChatComposer";
import { isTauri } from "../api/tauri";
import { chatImageMimeType } from "../imageFiles";
import { useStore } from "../store";
import { makeId } from "./model";
import type { ChatSession } from "./types";
import type { ChatAttachment } from "../types";

// Matches relative paths (`desktop/src/chat/Chat.tsx`, `报告/总结.md`, `./src/lib.rs:42`),
// Windows absolute paths (`F:\dir\file.py`), and Unix absolute paths (`/Users/a/file.tex`).
const WINDOWS_ABS_PATH_RE = /^[a-zA-Z]:[\\/][^<>:"|?*\r\n]+$/;
const RELATIVE_OR_UNIX_PATH_RE = /^(\.\.?[\\/]|\/)?([^\s<>:"|?*\r\n\\/]+[\\/])+[^\s<>:"|?*\r\n\\/]+(:\d+(?::\d+)?)?$/;
const URL_SCHEME_RE = /^(https?:|mailto:|tel:|data:|blob:|javascript:)/i;
const NUMERIC_RATIO_RE = /^\d+([\\/]\d+)+$/;

/** Strip trailing `:line` or `:line:col` editor suffixes without touching Windows drive colons. */
export function stripPathLocationSuffix(path: string): string {
  const trimmed = path.trim();
  const match = trimmed.match(/^(.*?)(:\d+(?::\d+)?)$/);
  if (!match) return trimmed;
  const candidate = match[1];
  // Never strip down to an empty string or a bare drive letter like `C:`.
  if (!candidate || /^[a-zA-Z]:$/.test(candidate)) return trimmed;
  return candidate;
}

function isLikelyFilePath(value: string): boolean {
  const trimmed = value.trim();
  if (!trimmed || trimmed.length >= 260 || trimmed.includes("\n") || trimmed.includes("\r")) return false;
  if (URL_SCHEME_RE.test(trimmed)) return false;
  if (NUMERIC_RATIO_RE.test(trimmed)) return false;
  if (/[\\/]$/.test(trimmed)) return false;
  return WINDOWS_ABS_PATH_RE.test(trimmed) || RELATIVE_OR_UNIX_PATH_RE.test(trimmed);
}

function basename(path: string): string {
  return path.replace(/\\/g, "/").split("/").pop() || path;
}

export function detectFilePath(element: HTMLElement): string | null {
  // Local markdown link — use the href (already decoded by MarkdownLink)
  if (element.tagName === "A") {
    const href = element.getAttribute("href");
    if (href && !/^(https?:|#|mailto:)/i.test(href)) {
      const decoded = (() => { try { return decodeURIComponent(href); } catch { return href; } })();
      if (isLikelyFilePath(decoded)) return decoded;
    }
  }
  // Inline code or any element whose entire text looks like a path
  const text = element.textContent?.trim() ?? "";
  if (isLikelyFilePath(text)) return text;
  return null;
}

interface UseChatComposerArgs {
  currentSession: ChatSession | null;
  currentSessionRef: React.MutableRefObject<ChatSession | null>;
  updateSession: (id: string, fn: (session: ChatSession) => ChatSession) => void;
  setDraft: (id: string, draft: string) => void;
}

export function useChatComposer({
  currentSession,
  currentSessionRef,
  updateSession,
  setDraft,
}: UseChatComposerArgs) {
  const [composerHeight, setComposerHeight] = useState(120);
  const [editingTurnId, setEditingTurnId] = useState<string | null>(null);
  const [focusRequest, setFocusRequest] = useState(0);
  const [chatDragging, setChatDragging] = useState(false);
  const [fileMenu, setFileMenu] = useState<{ x: number; y: number; path: string; image?: boolean } | null>(null);

  const input = currentSession?.draft ?? "";
  const attachments = currentSession?.draftAttachments ?? [];

  const language = useStore((state) => state.language);
  const focusComposer = useCallback(() => setFocusRequest((value) => value + 1), []);

  // One-shot composer prefill from other views (e.g. Literature → /arxiv).
  const pendingChatInput = useStore((state) => state.pendingChatInput);
  const setPendingChatInput = useStore((state) => state.setPendingChatInput);
  useEffect(() => {
    const session = currentSessionRef.current;
    if (!pendingChatInput || !session) return;
    setDraft(session.id, pendingChatInput);
    setPendingChatInput(null);
    focusComposer();
  }, [pendingChatInput, setDraft, setPendingChatInput, focusComposer, currentSessionRef]);

  // Attachments queued while another tab was open (region screenshot). Same
  // one-shot contract as `pendingChatInput`: drain once a session exists.
  const pendingChatAttachments = useStore((state) => state.pendingChatAttachments);
  const clearPendingChatAttachments = useStore((state) => state.clearPendingChatAttachments);
  useEffect(() => {
    const session = currentSessionRef.current;
    if (pendingChatAttachments.length === 0 || !session) return;
    updateSession(session.id, (item) => ({
      ...item,
      draftAttachments: [...(item.draftAttachments ?? []), ...pendingChatAttachments],
    }));
    clearPendingChatAttachments();
    focusComposer();
  }, [pendingChatAttachments, clearPendingChatAttachments, focusComposer, updateSession, currentSessionRef]);

  const setAttachments = useCallback((next: ChatAttachment[]) => {
    const session = currentSessionRef.current;
    if (!session) return;
    updateSession(session.id, (item) => ({ ...item, draftAttachments: next }));
  }, [currentSessionRef, updateSession]);

  const addFilesToChat = useCallback(async (files: File[]) => {
    if (!currentSession || files.length === 0) return;
    const sessionId = currentSession.id;
    const next = await Promise.all(
      files.slice(0, 20).map(async (file) => {
        try { return await attachmentFromFile(file, language); }
        catch { return { id: makeId("att"), kind: "file" as const, name: file.name, mimeType: file.type || "application/octet-stream", content: "(File content could not be read.)" }; }
      }),
    );
    updateSession(sessionId, (s) => ({ ...s, draftAttachments: [...(s.draftAttachments ?? []), ...next] }));
    focusComposer();
  }, [currentSession, focusComposer, language, updateSession]);

  const addPathsToChat = useCallback((paths: string[]) => {
    if (!currentSession || paths.length === 0) return;
    const next = paths
      .map((path) => path.trim())
      .filter(Boolean)
      .slice(0, 20)
      .map((path): ChatAttachment => ({
        id: makeId("att"),
        kind: "file",
        name: basename(path),
        path,
      }));
    if (next.length === 0) return;
    updateSession(currentSession.id, (session) => ({
      ...session,
      draftAttachments: [...(session.draftAttachments ?? []), ...next],
    }));
    focusComposer();
  }, [currentSession, focusComposer, updateSession]);

  const attachFileFromMenu = useCallback(async (path: string, content: string, options?: { image?: boolean }) => {
    const session = currentSessionRef.current;
    if (!session) return;
    const cleanPath = stripPathLocationSuffix(path);
    const mimeType = chatImageMimeType(cleanPath);
    const asImage = Boolean(mimeType || (options?.image && !content));
    const attachment: ChatAttachment = asImage
      ? {
          id: makeId("att"),
          kind: "image",
          name: basename(cleanPath),
          path: cleanPath,
          mimeType: mimeType ?? "image/png",
        }
      : {
          id: makeId("att"),
          kind: "file",
          name: basename(cleanPath),
          path: cleanPath,
          content: content || undefined,
        };
    updateSession(session.id, (s) => ({
      ...s,
      draftAttachments: [...(s.draftAttachments ?? []), attachment],
    }));
    focusComposer();
  }, [focusComposer, updateSession, currentSessionRef]);

  const quoteInComposer = useCallback((rawText: string) => {
    const session = currentSessionRef.current;
    const cleaned = rawText.trim();
    if (!session || !cleaned) return;
    const quoted = cleaned
      .split(/\r?\n/)
      .map((line) => `> ${line}`)
      .join("\n");
    const existing = session.draft?.trimEnd() ?? "";
    const nextDraft = existing ? `${existing}\n\n${quoted}\n\n` : `${quoted}\n\n`;
    setDraft(session.id, nextDraft);
    focusComposer();
  }, [currentSessionRef, focusComposer, setDraft]);

  const handleChatContextMenu = useCallback((e: React.MouseEvent<HTMLElement>) => {
    let node = e.target as HTMLElement | null;
    const imagePath = node?.closest("[data-image-path]")?.getAttribute("data-image-path");
    if (imagePath) {
      e.preventDefault();
      setFileMenu({ x: e.clientX, y: e.clientY, path: imagePath, image: true });
      return;
    }
    // Markdown may place syntax-highlight spans inside inline <code>. Check
    // the semantic ancestor first, then walk to this chat surface rather than
    // relying on a fixed wrapper depth.
    const semanticTarget = node?.closest("a, code") as HTMLElement | null;
    const semanticPath = semanticTarget && detectFilePath(semanticTarget);
    if (semanticPath) {
      e.preventDefault();
      setFileMenu({ x: e.clientX, y: e.clientY, path: semanticPath });
      return;
    }
    while (node) {
      const found = detectFilePath(node);
      if (found) {
        e.preventDefault();
        setFileMenu({ x: e.clientX, y: e.clientY, path: found });
        return;
      }
      if (node === e.currentTarget) break;
      node = node.parentElement;
    }
  }, []);

  // OS-level drag/drop (Tauri webview) — attach dropped file paths.
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void import("@tauri-apps/api/webview")
      .then(({ getCurrentWebview }) => getCurrentWebview().onDragDropEvent((event) => {
        if (disposed) return;
        if (event.payload.type === "enter" || event.payload.type === "over") {
          setChatDragging(true);
          return;
        }
        setChatDragging(false);
        if (event.payload.type === "drop") {
          addPathsToChat(event.payload.paths);
        }
      }))
      .then((cleanup) => {
        if (disposed) cleanup();
        else unlisten = cleanup;
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [addPathsToChat]);

  return {
    input,
    attachments,
    composerHeight,
    setComposerHeight,
    editingTurnId,
    setEditingTurnId,
    focusRequest,
    focusComposer,
    chatDragging,
    setChatDragging,
    fileMenu,
    setFileMenu,
    setAttachments,
    addFilesToChat,
    addPathsToChat,
    attachFileFromMenu,
    quoteInComposer,
    handleChatContextMenu,
  };
}
