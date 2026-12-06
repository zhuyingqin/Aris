import { useSyncExternalStore } from "react";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";

/**
 * "A chat turn just finished" alerts: a chime, a bubble in the corner, and a
 * taskbar flash when the window is in the background. Long agent turns run
 * unattended, so the user needs to hear about the end without watching.
 *
 * The preference is a per-device UI choice, so it lives in localStorage like
 * the other display preferences rather than in the runtime config.
 */
export interface TurnDoneNoticePrefs {
  sound: boolean;
  bubble: boolean;
  /** Notification-center alert, only while the window is in the background. */
  system: boolean;
}

const STORAGE_KEY = "somniq-turn-done-notice-v1";
const DEFAULT_PREFS: TurnDoneNoticePrefs = { sound: true, bubble: true, system: true };
const listeners = new Set<() => void>();
let cached: TurnDoneNoticePrefs | null = null;

function readPrefs(): TurnDoneNoticePrefs {
  if (cached) return cached;
  let next = DEFAULT_PREFS;
  try {
    const raw = typeof localStorage === "undefined" ? null : localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<TurnDoneNoticePrefs>;
      next = {
        sound: typeof parsed.sound === "boolean" ? parsed.sound : DEFAULT_PREFS.sound,
        bubble: typeof parsed.bubble === "boolean" ? parsed.bubble : DEFAULT_PREFS.bubble,
        system: typeof parsed.system === "boolean" ? parsed.system : DEFAULT_PREFS.system,
      };
    }
  } catch {
    // A corrupt value falls back to the defaults.
  }
  cached = next;
  return next;
}

export function getTurnDoneNoticePrefs(): TurnDoneNoticePrefs {
  return readPrefs();
}

export function setTurnDoneNoticePrefs(patch: Partial<TurnDoneNoticePrefs>) {
  const next = { ...readPrefs(), ...patch };
  cached = next;
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // Storage may be unavailable; the choice still applies for this run.
  }
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function useTurnDoneNoticePrefs(): TurnDoneNoticePrefs {
  return useSyncExternalStore(subscribe, readPrefs, readPrefs);
}

/** Test seam: forget the cached value so a test can start from storage. */
export function resetTurnDoneNoticePrefsCache() {
  cached = null;
}

let audioContext: AudioContext | null = null;

/**
 * A short two-note chime synthesized on the spot, so no audio asset ships
 * and nothing is fetched. Quiet on purpose: it plays after every turn.
 */
export function playTurnDoneChime(kind: "done" | "error" = "done") {
  try {
    const Ctor = window.AudioContext
      ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!Ctor) return;
    audioContext ??= new Ctor();
    const ctx = audioContext;
    if (ctx.state === "suspended") void ctx.resume().catch(() => {});
    const notes = kind === "done" ? [880, 1318.5] : [659.3, 440];
    const start = ctx.currentTime + 0.02;
    notes.forEach((frequency, index) => {
      const at = start + index * 0.14;
      const oscillator = ctx.createOscillator();
      const gain = ctx.createGain();
      oscillator.type = "sine";
      oscillator.frequency.value = frequency;
      gain.gain.setValueAtTime(0.0001, at);
      gain.gain.exponentialRampToValueAtTime(0.12, at + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, at + 0.32);
      oscillator.connect(gain).connect(ctx.destination);
      oscillator.start(at);
      oscillator.stop(at + 0.34);
    });
  } catch {
    // Audio is best-effort; a missing device must never break the turn.
  }
}

/** One plain-text line of the reply for the bubble. */
export function turnDonePreview(text: string, limit = 90): string {
  const plain = text
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/!\[[^\]]*\]\([^)]*\)/g, " ")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/[#>*_`~|]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  const chars = Array.from(plain);
  return chars.length > limit ? `${chars.slice(0, limit).join("")}…` : plain;
}

let systemPermission: Promise<boolean> | null = null;

/**
 * Post to the OS notification center. Permission is asked once per run; a
 * refusal is remembered so later turns stay quiet instead of asking again.
 * Silent, because the in-app chime already plays.
 */
export async function postTurnDoneSystemNotice(title: string, body: string) {
  try {
    systemPermission ??= (async () => {
      if (await isPermissionGranted()) return true;
      return (await requestPermission()) === "granted";
    })();
    if (!(await systemPermission)) return;
    sendNotification({ title, body: body || title, silent: true });
  } catch {
    systemPermission = null;
  }
}
