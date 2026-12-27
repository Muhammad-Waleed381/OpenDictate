import { clsx, type ClassValue } from "clsx"
import { twMerge } from "tailwind-merge"
import type { ModelInfo, ModelsStatus } from "@/lib/api"

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs))
}

/** Model download and disk sizes use decimal units, as in the catalog. */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1_000) return `${Math.round(bytes)} B`;
  if (bytes < 1_000_000) return `${(bytes / 1_000).toFixed(0)} kB`;
  if (bytes < 1_000_000_000) return `${(bytes / 1_000_000).toFixed(1)} MB`;
  return `${(bytes / 1_000_000_000).toFixed(2)} GB`;
}

export const IS_MAC =
  typeof navigator !== "undefined" &&
  /Mac|iPhone|iPad|iPod/.test(navigator.userAgent);

export const IS_LINUX =
  typeof navigator !== "undefined" &&
  !IS_MAC &&
  /linux|x11/i.test(navigator.userAgent) &&
  !/android/i.test(navigator.userAgent);

/**
 * Mirrors `default_hotkey()` in src-tauri/src/state.rs. Only a fallback for
 * render-before-settings-load; the backend remains the source of truth.
 */
export const DEFAULT_HOTKEY = IS_MAC ? "cmd+shift+space" : "ctrl+alt+space";

const MAC_MODIFIER_SYMBOLS: Record<string, string> = {
  cmd: "\u2318",
  command: "\u2318",
  super: "\u2318",
  meta: "\u2318",
  shift: "\u21e7",
  alt: "\u2325",
  option: "\u2325",
  ctrl: "\u2303",
  control: "\u2303",
};

/** Returns the modifier of a `double:<modifier>` shortcut, or null. */
export function parseDoubleTap(hotkey: string): string | null {
  const t = hotkey.trim().toLowerCase();
  return t.startsWith("double:") ? t.slice("double:".length) : null;
}

/** Gestures the backend can watch for. macOS only — see doubletap.rs. */
export const DOUBLE_TAP_OPTIONS = [
  { value: "double:fn", label: "Fn Fn" },
  { value: "double:cmd", label: "\u2318 \u2318" },
  { value: "double:ctrl", label: "\u2303 \u2303" },
  { value: "double:alt", label: "\u2325 \u2325" },
  { value: "double:shift", label: "\u21e7 \u21e7" },
] as const;

const capitalize = (part: string) =>
  part.charAt(0).toUpperCase() + part.slice(1);

/**
 * macOS writes shortcuts as glyphs run together (⌘⇧Space); every other
 * platform spells them out joined by "+".
 */
export function formatHotkey(hotkey: string): string {
  const gesture = parseDoubleTap(hotkey);
  if (gesture) {
    const glyph =
      MAC_MODIFIER_SYMBOLS[gesture] ?? capitalize(gesture === "fn" ? "fn" : gesture);
    return `${glyph} ${glyph}`;
  }
  const parts = hotkey
    .split("+")
    .map((part) => part.trim())
    .filter(Boolean);
  if (!IS_MAC) return parts.map(capitalize).join("+");
  return parts
    .map((part) => MAC_MODIFIER_SYMBOLS[part.toLowerCase()] ?? capitalize(part))
    .join("");
}

/**
 * Maps a raw RMS level (0–1) to a meter position (0–1). Speech RMS is small,
 * so the square root spreads normal speaking levels across the meter. Every
 * level meter uses this, so their numbers agree.
 */
export const meterValue = (level: number) => Math.min(1, Math.sqrt(Math.max(0, level)) * 1.8);

/**
 * Why a captured shortcut cannot be the global hotkey, or null when it can.
 * A global hotkey fires in every app, so it needs a modifier other than
 * Shift: Shift+A is a capital A, and Shift+Space is ordinary typing. Function
 * keys are the exception: F13–F24 work alone (no keyboard types with them),
 * and any F-key works with a modifier, Shift included.
 */
export function hotkeyRejection(combo: string): string | null {
  const parts = combo.toLowerCase().split("+").map((part) => part.trim()).filter(Boolean);
  const key = parts[parts.length - 1] ?? "";
  const mods = parts.slice(0, -1);
  const fKey = /^f([1-9]|1\d|2[0-4])$/.test(key);
  if (mods.length === 0) {
    if (/^f(1[3-9]|2[0-4])$/.test(key)) return null;
    return fKey
      ? "F1–F12 need a modifier. Use Ctrl, Alt or Super with it, or pick F13–F24."
      : "Add Ctrl, Alt or Super. A key on its own would fire while you type.";
  }
  if (fKey) return null;
  if (mods.every((mod) => mod === "shift")) {
    return "Shift alone is not enough: it fires while you type capitals. Add Ctrl, Alt or Super.";
  }
  return null;
}

/**
 * Returns the trailing `maxChars` of `text`, snapped forward to a word
 * boundary, prefixed with an ellipsis. Live-caption surfaces are narrow and
 * must show what is being said NOW, not the sentence's opening words.
 */
export function tailForDisplay(text: string, maxChars: number): string {
  if (text.length <= maxChars) return text;
  let cut = text.slice(-maxChars);
  const firstSpace = cut.indexOf(" ");
  if (firstSpace !== -1 && firstSpace < maxChars * 0.35) {
    cut = cut.slice(firstSpace + 1);
  }
  return `…${cut}`;
}

/**
 * Calculates words per minute (WPM) from text and duration in ms.
 * Returns null if duration is under 500ms or resulting WPM is outside reasonable bounds.
 */
export function calculateWpm(text: string, durationMs: number): number | null {
  if (!durationMs || durationMs < 500) return null;
  const words = text.trim().split(/\s+/).filter(Boolean).length;
  if (words === 0) return null;
  const minutes = durationMs / 60000;
  const wpm = Math.round(words / minutes);
  if (wpm < 5 || wpm > 600) return null;
  return wpm;
}

const EDGE_PUNCTUATION = /^[.,!?;:"'“”‘’()[\]{}]+|[.,!?;:"'“”‘’()[\]{}]+$/g;

/**
 * Words a person typed while correcting a transcript that the recognizer is
 * likely to get wrong again: names, product names and identifiers. A word
 * qualifies when it is new to the text, not already in the dictionary, and
 * looks unusual: a capital after the first letter (OpenDictate, iPhone), a
 * digit, an inner symbol (file.json, C++), or a capital in mid-sentence (Waleed).
 * Plain lowercase fixes ("there" for "their") are left alone.
 */
export function wordsWorthLearning(before: string, after: string, known: string[]): string[] {
  const seen = new Set(before.split(/\s+/).map((w) => w.replace(EDGE_PUNCTUATION, "")));
  const skip = new Set(known.map((w) => w.toLowerCase()));
  const found: string[] = [];
  const tokens = after.split(/\s+/).filter(Boolean);
  tokens.forEach((raw, index) => {
    const word = raw.replace(EDGE_PUNCTUATION, "");
    if (word.length < 2 || /['’]/.test(word) || seen.has(word) || skip.has(word.toLowerCase())) return;
    const startsSentence = index === 0 || /[.!?]["'”’)]*$/.test(tokens[index - 1]);
    const unusual =
      /\p{Lu}/u.test(word.slice(1)) ||
      /\d/.test(word) ||
      /\p{L}[.\-_+#@/]+\S/u.test(word) ||
      /[+#]$/.test(word) ||
      (!startsSentence && /^\p{Lu}/u.test(word));
    if (!unusual) return;
    skip.add(word.toLowerCase());
    found.push(word);
  });
  return found.slice(0, 6);
}

/**
 * Computes aggregate speaking speed statistics across a list of history entries.
 */
export function calculateAggregateSpeed(entries: { text: string; duration_ms: number }[]): {
  avgWpm: number;
  multiplier: string;
  totalWords: number;
  totalDurationMs: number;
} | null {
  let totalWords = 0;
  let totalDurationMs = 0;
  for (const entry of entries) {
    if (entry.duration_ms >= 500) {
      const words = entry.text.trim().split(/\s+/).filter(Boolean).length;
      if (words > 0) {
        totalWords += words;
        totalDurationMs += entry.duration_ms;
      }
    }
  }
  if (totalDurationMs === 0 || totalWords === 0) return null;
  const avgWpm = Math.round((totalWords * 60000) / totalDurationMs);
  if (avgWpm < 5 || avgWpm > 600) return null;
  const multiplier = (avgWpm / 40).toFixed(1);
  return { avgWpm, multiplier, totalWords, totalDurationMs };
}

/**
 * Names the execution provider the speech engine actually runs on, for a
 * status chip. Null when the backend does not report one (older builds, or no
 * engine loaded yet); the caller then shows the saved mode as before.
 */
export function activeProviderLabel(status: ModelsStatus | null | undefined): string | null {
  const provider = status?.active_provider?.trim().toLowerCase();
  if (!provider) return null;
  if (provider === "cuda") return "CUDA";
  if (provider === "coreml") return "CoreML";
  if (provider === "vulkan") return "Vulkan";
  if (provider === "cpu") return "CPU";
  return provider.toUpperCase();
}

/**
 * Upper word counts for heatmap levels 1–3 (level 4 is anything above),
 * taken from the quartiles of the user's own active days so a heavy user's
 * map does not saturate. They never drop below the old fixed steps (2, 5,
 * 10), so a light user's first days still read as light.
 */
export function activityThresholds(dailyWords: number[]): [number, number, number] {
  const active = dailyWords.filter((w) => w > 0).sort((a, b) => a - b);
  const quantile = (q: number) => {
    if (active.length === 0) return 0;
    const index = Math.min(active.length - 1, Math.max(0, Math.ceil(q * active.length) - 1));
    return active[index];
  };
  const t1 = Math.max(2, quantile(0.25));
  const t2 = Math.max(5, t1 + 1, quantile(0.5));
  const t3 = Math.max(10, t2 + 1, quantile(0.75));
  return [t1, t2, t3];
}

/** Heatmap level (0–4) for a day's word count, given `activityThresholds`. */
export function activityLevel(words: number, thresholds: [number, number, number]): number {
  if (words <= 0) return 0;
  if (words <= thresholds[0]) return 1;
  if (words <= thresholds[1]) return 2;
  if (words <= thresholds[2]) return 3;
  return 4;
}

/** What the Language setting offers for the selected model. */
export interface LanguageChoices {
  /** Language codes to list, besides "auto". */
  codes: string[];
  /** Whether the model honours the setting at all. */
  enabled: boolean;
  /** Shown under the picker when the model limits the choice. */
  hint: string | null;
}

/**
 * The languages to offer for `model`, from the catalog's `languages`,
 * `language_auto` and `language_forced`. `fallback` is the full list for an
 * unknown model or an older backend that sends no language data.
 */
export function languageChoices(
  model: Pick<ModelInfo, "name" | "languages" | "language_auto" | "language_forced"> | undefined,
  fallback: string[],
): LanguageChoices {
  if (!model || model.languages === undefined) {
    return { codes: fallback, enabled: true, hint: null };
  }
  const languages = model.languages;
  if (!model.language_forced) {
    const englishOnly = languages.length === 1 && languages[0] === "en";
    return {
      codes: [],
      enabled: false,
      hint: englishOnly
        ? `${model.name} transcribes English only.`
        : `${model.name} detects the spoken language by itself.`,
    };
  }
  return {
    codes: languages.length > 0 ? languages : fallback,
    enabled: true,
    hint: model.language_auto
      ? null
      : `${model.name} cannot detect the language; Auto uses English.`,
  };
}
