/**
 * Asking for a GitHub star: only once OpenDictate has been useful (some
 * dictations in), at most twice, and never again after a star or a second
 * "Not now".
 */
export const REPO_URL = "https://github.com/Muhammad-Waleed381/OpenDictate";

/** Dictations before asking: enough to know whether the app is worth it. */
export const ASK_AFTER_SESSIONS = 10;
/** How long "Not now" waits before asking the one more time. */
export const SNOOZE_MS = 30 * 24 * 60 * 60 * 1000;

const KEY = "od:star-prompt";

export interface StarPromptRecord {
  /** Starred, or declined twice: never ask again. */
  done?: boolean;
  dismissals?: number;
  /** Epoch milliseconds before which it does not ask again. */
  snoozedUntil?: number;
}

export function shouldAskForStar(record: StarPromptRecord, sessions: number, now: number): boolean {
  if (record.done || sessions < ASK_AFTER_SESSIONS) return false;
  return !record.snoozedUntil || now >= record.snoozedUntil;
}

export function afterDismiss(record: StarPromptRecord, now: number): StarPromptRecord {
  const dismissals = (record.dismissals ?? 0) + 1;
  return dismissals >= 2 ? { done: true, dismissals } : { dismissals, snoozedUntil: now + SNOOZE_MS };
}

export function readStarPrompt(): StarPromptRecord {
  try {
    const value = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    return value && typeof value === "object" ? value : {};
  } catch {
    return {};
  }
}

export function writeStarPrompt(record: StarPromptRecord) {
  try {
    localStorage.setItem(KEY, JSON.stringify(record));
  } catch {
    // Storage unavailable: it may ask again, which is harmless.
  }
}
