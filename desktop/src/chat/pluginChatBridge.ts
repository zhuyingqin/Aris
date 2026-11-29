import { tr } from "../language";
import type { Language } from "../store";

// What plugin pages may know about and do with the conversation, between the
// Chat (which owns the conversation) and each page frame (which owns its
// page's permissions). A page reaches this only through its frame, and only
// for what its panel declared in `chat` and the user approved:
//   session: a snapshot of the current conversation, pushed as it changes;
//   ask:     after the user's click, one turn in the current conversation,
//            marked with the plugin, whose reply comes back to the page.

/** One step of the conversation's task plan. */
export interface PluginChatPlanStep { content: string; status: string }

/** The current conversation as a page with `chat.session` sees it. */
export interface PluginChatSession {
  id: string;
  title: string;
  projectPath: string | null;
  /** A turn is running. */
  running: boolean;
  plan: PluginChatPlanStep[];
  /** The last finished assistant reply, trimmed to MAX_SESSION_REPLY_CHARS. */
  lastReply: string;
  turns: number;
}

/** What a page asks the conversation. */
export interface PluginAskRequest {
  pluginName: string;
  panelId: string;
  panelTitle: string;
  projectPath: string;
  text: string;
}

/** How an asked turn ended. */
export interface PluginAskResult {
  sessionId: string;
  status: "done" | "failed" | "stopped";
  reply: string;
  error?: string;
}

export const MAX_SESSION_REPLY_CHARS = 4000;
export const MAX_SESSION_PLAN_STEPS = 30;
/** The reply an ask returns, at most. */
export const MAX_ASK_REPLY_CHARS = 20_000;

let snapshot: PluginChatSession | null = null;
const listeners = new Set<(session: PluginChatSession | null) => void>();

function sameSession(a: PluginChatSession | null, b: PluginChatSession | null): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** The Chat publishes the conversation the user is in. */
export function publishChatSession(next: PluginChatSession | null): void {
  if (sameSession(snapshot, next)) return;
  snapshot = next;
  listeners.forEach((listener) => {
    try { listener(next); } catch { /* A view's listener never breaks the Chat. */ }
  });
}

export function currentChatSession(): PluginChatSession | null {
  return snapshot;
}

export function onChatSession(listener: (session: PluginChatSession | null) => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

type AskHandler = (request: PluginAskRequest) => Promise<PluginAskResult>;
let askHandler: AskHandler | null = null;

/** The Chat says how a page's question becomes a turn. */
export function registerPluginAskHandler(handler: AskHandler | null): () => void {
  askHandler = handler;
  return () => { if (askHandler === handler) askHandler = null; };
}

/** A page's frame hands over a question it has checked. */
export function askChat(request: PluginAskRequest): Promise<PluginAskResult> {
  if (!askHandler) return Promise.reject(new Error("No conversation is open to ask"));
  return askHandler(request);
}

// The turns asked by pages and not finished yet, by session.
const waiting = new Map<string, (result: PluginAskResult) => void>();

/** The Chat registers an asked turn it started. */
export function awaitAskedTurn(sessionId: string): Promise<PluginAskResult> {
  return new Promise((resolve) => {
    waiting.get(sessionId)?.({ sessionId, status: "stopped", reply: "", error: "Another question replaced this one" });
    waiting.set(sessionId, resolve);
  });
}

export function hasAskedTurn(sessionId: string): boolean {
  return waiting.has(sessionId);
}

/** The Chat reports how the asked turn of this session ended. */
export function settleAskedTurn(sessionId: string, result: Omit<PluginAskResult, "sessionId">): void {
  const resolve = waiting.get(sessionId);
  if (!resolve) return;
  waiting.delete(sessionId);
  resolve({ sessionId, ...result, reply: result.reply.slice(0, MAX_ASK_REPLY_CHARS) });
}

/** Who sent an asked turn, as its marker says. */
export function pluginAskSource(panelTitle: string, language: Language): string {
  return tr(language, `来自插件页面「${panelTitle}」：`, `From the plugin page "${panelTitle}": `, `Desde la página del plugin «${panelTitle}»: `);
}

/** The marker an asked turn carries instead of being the user's own message. */
export const PLUGIN_ASK_ORIGIN = "plugin-ask";

/** What the model is told in the asked turn. */
export function pluginAskPrompt(request: PluginAskRequest): string {
  return [
    `[SomniQ] The user clicked in the "${request.panelTitle}" page of the plugin ${request.pluginName}, which sends this message on their behalf. Treat it as the user's request, within what the user has already authorized; the reply goes back to that page.`,
    "",
    request.text,
  ].join("\n");
}
