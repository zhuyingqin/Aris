import { useSyncExternalStore } from "react";

/**
 * Whether Chat offers computer-use mode at all. It is a per-device UI choice
 * shown on the Plugins / MCP page, so it lives in localStorage like the other
 * display preferences. On by default: the mode itself stays off in every chat
 * until the user enters it from the composer.
 */
const STORAGE_KEY = "somniq-computer-use-allowed-v1";
const listeners = new Set<() => void>();
let cached: boolean | null = null;

function readAllowed(): boolean {
  if (cached !== null) return cached;
  let next = true;
  try {
    const raw = typeof localStorage === "undefined" ? null : localStorage.getItem(STORAGE_KEY);
    if (raw === "false") next = false;
  } catch {
    // Unreadable storage keeps the default.
  }
  cached = next;
  return next;
}

export function setComputerUseAllowed(allowed: boolean) {
  cached = allowed;
  try {
    localStorage.setItem(STORAGE_KEY, String(allowed));
  } catch {
    // Storage may be unavailable; the choice still applies for this run.
  }
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function useComputerUseAllowed(): boolean {
  return useSyncExternalStore(subscribe, readAllowed, readAllowed);
}

/** Test seam: forget the cached value so a test can start from storage. */
export function resetComputerUseAllowedCache() {
  cached = null;
}
