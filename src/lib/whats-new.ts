import type { LucideIcon } from "lucide-react";
import { AudioLines, Cpu, Gauge, GripVertical, Languages, Palette, Sparkles, Wrench } from "lucide-react";
import { create } from "zustand";

/**
 * What a release changed, in a few lines, shown once after updating to it.
 * The full notes live in docs/release-notes/v<version>.md; this is the short
 * version for people who just want to know what is different. Add an entry
 * when you bump the version. A version without one shows nothing.
 */
export interface Highlight {
  icon: LucideIcon;
  title: string;
  body: string;
}

export interface ReleaseHighlights {
  summary: string;
  highlights: Highlight[];
}

export const WHATS_NEW: Record<string, ReleaseHighlights> = {
  "0.5.3": {
    summary: "Telegram TinyASR arrives as one compact multilingual model, plus a broad round of fixes across the app. Happy New Year from OpenDictate!",
    highlights: [
      {
        icon: AudioLines,
        title: "TinyASR speech model",
        body: "Choose Telegram in Models and download one 33 MB model for English, Russian and Ukrainian. Use While you speak for live typing or After you stop for full-recording transcription.",
      },
      {
        icon: Languages,
        title: "Automatic language detection",
        body: "With Language set to Auto, TinyASR identifies English, Russian or Ukrainian using TinyLID and listens again after each phrase. Pick a specific language for faster startup.",
      },
      {
        icon: Wrench,
        title: "A steadier app all around",
        body: "Your Custom dock position sticks every time, History search reaches older and multilingual matches, and dictation, dictionary imports, model updates and microphone selection are more reliable.",
      },
      {
        icon: Sparkles,
        title: "Happy New Year!",
        body: "Thank you for typing with OpenDictate this year. Here's to clearer, calmer dictation in 2027.",
      },
    ],
  },
  "0.5.2": {
    summary: "A dock you can drag anywhere, longer recordings that keep going, and a lighter startup.",
    highlights: [
      {
        icon: GripVertical,
        title: "A dock you can place anywhere",
        body: "Drag the new grip to any spot on screen and it saves as Custom. The strip now shows a waveform or live caption, an elapsed timer, and stop and cancel controls.",
      },
      {
        icon: AudioLines,
        title: "Recordings that keep going",
        body: "Long manual recordings are transcribed in parts while you keep talking. If one part fails, the text already captured is saved in History instead of discarded.",
      },
      {
        icon: Gauge,
        title: "Lighter startup and updates",
        body: "The Parakeet speed check waits until Models opens and reuses its result. The model catalog loads on demand, ONNX validation is cached, and history and stats updates are batched.",
      },
      {
        icon: Wrench,
        title: "Fixes across desktops",
        body: "Your custom dock position now survives While dictating, macOS double-tap gestures no longer fire after another key or click, Windows app switching no longer flashes a console, and the app follows your system theme by default.",
      },
    ],
  },
  "0.5.1": {
    summary: "Live models type as you speak, Parakeet v3 is twice as fast, and the app has a new look.",
    highlights: [
      {
        icon: AudioLines,
        title: "Words appear while you speak",
        body: "Live models now type each phrase as you say it, instead of waiting for a pause. With AI polish on, phrases still arrive whole.",
      },
      {
        icon: Gauge,
        title: "Parakeet v3, twice as fast",
        body: "A faster engine doubles its speed, and it starts in under a second. Your install keeps working; Models offers the update.",
      },
      {
        icon: Palette,
        title: "A new look and sound",
        body: "A new icon and typefaces, simpler Settings and Models pages, and short musical cues in place of the beeps.",
      },
      {
        icon: Cpu,
        title: "Better GPU choice",
        body: "Auto no longer uses graphics built into the processor, which were rarely faster. Choose Vulkan to use them anyway.",
      },
    ],
  },
};

const SEEN_KEY = "od:whats-new-seen";

export function releaseNotesUrl(version: string): string {
  return `https://github.com/Muhammad-Waleed381/OpenDictate/releases/tag/v${version}`;
}

/** Compares dotted version numbers; a part that is not a number counts as 0. */
export function compareVersions(a: string, b: string): number {
  const pa = a.split(".").map((n) => Number.parseInt(n, 10) || 0);
  const pb = b.split(".").map((n) => Number.parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const diff = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (diff !== 0) return Math.sign(diff);
  }
  return 0;
}

/**
 * Whether to show what is new in `current`. Only people who updated see it:
 * a fresh install marks it seen when onboarding ends. Someone updating from a
 * version older than this feature has nothing stored, but has onboarded.
 */
export function shouldShowWhatsNew(seen: string | null, current: string, onboarded: boolean): boolean {
  if (!onboarded || !WHATS_NEW[current]) return false;
  return seen === null || compareVersions(seen, current) < 0;
}

export function readSeenVersion(): string | null {
  try {
    return localStorage.getItem(SEEN_KEY);
  } catch {
    return null;
  }
}

export function markWhatsNewSeen(version: string = __APP_VERSION__) {
  try {
    localStorage.setItem(SEEN_KEY, version);
  } catch {
    // Storage unavailable: it shows again next time, which is harmless.
  }
}

interface WhatsNewStore {
  open: boolean;
  show: () => void;
  close: () => void;
}

/** Lets Settings reopen the dialog that App hosts. */
export const useWhatsNew = create<WhatsNewStore>()((set) => ({
  open: false,
  show: () => set({ open: true }),
  close: () => {
    markWhatsNewSeen();
    set({ open: false });
  },
}));
