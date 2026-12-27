import { useEffect, useRef, useState } from "react";
import type { KeyboardEvent } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useModelCatalog, useStore } from "@/lib/store";
import * as api from "@/lib/api";
import { formatBytes, formatHotkey, hotkeyRejection, DEFAULT_HOTKEY, DOUBLE_TAP_OPTIONS, IS_MAC, IS_LINUX, languageChoices } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Slider } from "@/components/ui/slider";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Input } from "@/components/ui/input";
import { useTheme } from "@/lib/theme";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirm-dialog";
import { UpdateSettings } from "@/components/UpdatePrompt";
import { BuiltInPolishSettings } from "@/components/BuiltInPolish";
import { ModesSettings } from "@/components/ModesSettings";
import {
  SettingsSection,
  SettingRow,
  SettingDetails,
  DetailField,
  SettingNote,
  Keycap,
  SettingsNav,
} from "@/components/settings-layout";
import type { SettingsNavItem } from "@/components/settings-layout";
import { Segmented } from "@/components/ui/segmented";
import { ChoiceCards, DockPositionPicker } from "@/components/settings-controls";
import type { ChoiceCard } from "@/components/settings-controls";
import {
  AppWindow,
  AudioLines,
  Ban,
  Cloud,
  Cpu,
  Languages,
  Mic,
  Monitor,
  MonitorCog,
  Moon,
  Play,
  RotateCcw,
  Server,
  Sun,
  TextCursorInput,
  Volume2,
  WandSparkles,
} from "lucide-react";

const KEY_NAMES: Record<string, string> = {
  " ": "space",
  Enter: "enter",
  Tab: "tab",
  ArrowUp: "up",
  ArrowDown: "down",
  ArrowLeft: "left",
  ArrowRight: "right",
  Home: "home",
  End: "end",
  PageUp: "pageup",
  PageDown: "pagedown",
  Insert: "insert",
  Delete: "delete",
  Backspace: "backspace",
  PrintScreen: "printscreen",
};

function comboFromEvent(e: KeyboardEvent): string | null {
  e.preventDefault();
  const mods: string[] = [];
  if (e.metaKey) mods.push("super");
  if (e.ctrlKey) mods.push("ctrl");
  if (e.altKey) mods.push("alt");
  if (e.shiftKey) mods.push("shift");

  const key = e.key;
  // The physical key, because modifiers change the character: Option+K gives
  // "˚" on macOS and Shift+1 gives "!".
  const physical = /^(?:Key([A-Z])|Digit(\d))$/.exec(e.code ?? "");
  let name: string | null = null;
  if (/^F([1-9]|1\d|2[0-4])$/.test(key)) {
    name = key.toLowerCase();
  } else if (physical) {
    name = (physical[1] ?? physical[2]).toLowerCase();
  } else if (/^[a-z0-9]$/i.test(key)) {
    name = key.toLowerCase();
  } else {
    name = KEY_NAMES[key] ?? null;
  }
  if (!name) return null;
  return [...mods, name].join("+");
}

// All releases, not /latest: the newest release is not always one that ships
// CUDA builds. Allowed for the opener in src-tauri/capabilities/default.json.
const RELEASES_PAGE = "https://github.com/Muhammad-Waleed381/OpenDictate/releases";

// CUDA runs every model and exists for Linux (Windows once sherpa-onnx
// publishes a Windows CUDA archive again). Vulkan runs the GGUF models on
// Linux and Windows. CoreML is not offered.
const GPU_MODES = [
  { value: "off", label: "Off (CPU)" },
  { value: "auto", label: "Auto" },
  { value: "cuda", label: "CUDA (NVIDIA)" },
  { value: "vulkan", label: "Vulkan" },
] as const;

function HotkeyCapture() {
  const settings = useStore((s) => s.settings);
  const [capturing, setCapturing] = useState(false);
  const [preview, setPreview] = useState<string | null>(null);
  const [applied, setApplied] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const current = formatHotkey(settings?.hotkey ?? DEFAULT_HOTKEY);

  useEffect(() => {
    if (capturing) inputRef.current?.focus();
  }, [capturing]);

  const handleKeyDown = async (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Escape" || (e.key === "Tab" && !e.ctrlKey && !e.altKey && !e.metaKey)) {
      setCapturing(false);
      setPreview(null);
      setError(null);
      return;
    }
    if (e.repeat || ["Control", "Shift", "Alt", "Meta"].includes(e.key)) {
      e.preventDefault();
      return;
    }
    const combo = comboFromEvent(e);
    if (!combo) {
      setError("Unsupported key. Try letters, digits, F1-F24, or arrows with a modifier");
      return;
    }
    const rejection = hotkeyRejection(combo);
    if (rejection) {
      setError(rejection);
      return;
    }
    setError(null);
    setPreview(combo);
    await applyHotkey(combo);
  };

  const applyHotkey = async (combo: string) => {
    try {
      await api.setSettings({ hotkey: combo });
      await useStore.getState().refreshAll();
      setCapturing(false);
      setPreview(null);
      setError(null);
      setApplied(true);
      setTimeout(() => setApplied(false), 1500);
    } catch (err) {
      setError(String(err));
    }
  };

  const stopCapture = () => {
    setCapturing(false);
    setPreview(null);
    setError(null);
  };

  return (
    <SettingRow
      label="Global hotkey"
      htmlFor="hotkey"
      description={
        capturing
          ? "Press the keys now. Escape cancels."
          : applied
            ? "Hotkey saved. Works anywhere, even when the app is in the tray."
            : "Starts and stops dictation from any app. Click Capture, then press your combination."
      }
      control={
        <>
          <div
            className={`flex h-10 min-w-40 cursor-pointer items-center justify-center gap-1 rounded-xl px-2 transition-[background-color,box-shadow] duration-150 ${
              capturing
                ? "animate-od-blink bg-brand/10 ring-2 ring-brand"
                : "bg-background ring-1 ring-border hover:ring-foreground/25"
            }`}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => {
              setCapturing(true);
              setError(null);
              // The input only mounts on the first capture, so the focus
              // effect handles that render; a second click while capturing
              // must refocus the already-mounted input explicitly.
              inputRef.current?.focus();
            }}
          >
            {capturing ? (
              preview ? (
                hotkeyKeys(preview).map((key, i) => <Keycap key={i}>{key}</Keycap>)
              ) : (
                <span className="px-1 text-xs font-semibold text-brand">Press keys…</span>
              )
            ) : (
              <span className="flex items-center gap-1" aria-label={current}>
                {hotkeyKeys(settings?.hotkey ?? DEFAULT_HOTKEY).map((key, i) => (
                  <Keycap key={i}>{key}</Keycap>
                ))}
              </span>
            )}
            {/* Only while capturing: left in place, it kept the focus after a
                capture and rebound the hotkey on the next shortcut pressed. */}
            {capturing && (
              <input
                ref={inputRef}
                id="hotkey"
                className="sr-only"
                value=""
                readOnly
                onKeyDown={handleKeyDown}
                aria-label="Press a key combination"
              />
            )}
          </div>
          {capturing ? (
            <Button size="sm" variant="outline" onClick={stopCapture}>
              Cancel
            </Button>
          ) : (
            <Button size="sm" variant="outline" onClick={() => { setCapturing(true); setError(null); }}>
              {applied ? "Captured" : "Capture"}
            </Button>
          )}
        </>
      }
    >
      {IS_MAC && (
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="mr-1 text-[13px] text-muted-foreground">Or double-tap a modifier:</span>
          {DOUBLE_TAP_OPTIONS.map((option) => (
            <Button
              key={option.value}
              size="sm"
              variant={settings?.hotkey === option.value ? "default" : "outline"}
              onClick={() => applyHotkey(option.value)}
            >
              {option.label}
            </Button>
          ))}
        </div>
      )}
      {error && (
        <div role="alert" className="rounded-xl bg-destructive/10 px-3.5 py-2.5 text-[13px] text-destructive">
          {error}
        </div>
      )}
    </SettingRow>
  );
}

/** The keys of a hotkey, each as printed on its keycap. */
function hotkeyKeys(hotkey: string): string[] {
  if (hotkey.includes("+")) return hotkey.split("+").filter(Boolean).map((part) => formatHotkey(part));
  return formatHotkey(hotkey).split(" ").filter(Boolean);
}

// Every language the multilingual models accept: Whisper Turbo takes all of
// them, Cohere Transcribe takes all but Hindi and Urdu.
const LANGUAGE_NAMES: Record<string, string> = {
  ar: "Arabic",
  zh: "Chinese",
  nl: "Dutch",
  en: "English",
  fr: "French",
  de: "German",
  el: "Greek",
  hi: "Hindi",
  it: "Italian",
  ja: "Japanese",
  ko: "Korean",
  pl: "Polish",
  pt: "Portuguese",
  es: "Spanish",
  ur: "Urdu",
  vi: "Vietnamese",
};

/** English name of a language code, for codes outside LANGUAGE_NAMES. */
function languageName(code: string): string {
  if (LANGUAGE_NAMES[code]) return LANGUAGE_NAMES[code];
  try {
    return new Intl.DisplayNames(["en"], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}

// Spots on the screen picture, top row first, so arrow keys read left to right.
const DOCK_SPOTS = [
  { value: "top_left", label: "Top left", spot: "top-3 left-1" },
  { value: "top_right", label: "Top right", spot: "top-3 right-1" },
  { value: "custom", label: "Custom", spot: "top-1/2 left-1/2 -translate-x-1/2 -translate-y-1/2" },
  { value: "bottom_left", label: "Bottom left", spot: "bottom-1 left-1" },
  { value: "bottom_center", label: "Bottom center", spot: "bottom-1 left-1/2 -translate-x-1/2" },
  { value: "bottom_right", label: "Bottom right", spot: "bottom-1 right-1" },
] as const;

const SECTIONS: SettingsNavItem[] = [
  { id: "dictation", title: "Dictation", icon: Mic },
  { id: "inserting", title: "Inserting", icon: TextCursorInput },
  { id: "voice", title: "Voice", icon: AudioLines },
  { id: "polish", title: "AI polish", icon: WandSparkles },
  { id: "sound", title: "Sound", icon: Volume2 },
  { id: "dock", title: "Appearance", icon: AppWindow },
  { id: "system", title: "System", icon: MonitorCog },
  { id: "reset", title: "Reset", icon: RotateCcw },
];
const sectionIcon = (id: string) => SECTIONS.find((s) => s.id === id)?.icon;

type PolishProvider = keyof typeof POLISH_PROVIDERS;

const micLabel = (mic: string | null, mics: api.MicDevice[]): string => {
  if (mic === null) return mics.find((m) => m.id === "default")?.label ?? "System default";
  const found = mics.find((m) => m.id === mic);
  return found?.label ?? mic;
};

const POLISH_PROVIDERS = {
  off: "Off",
  built_in: "Built-in",
  local_server: "Local server",
  groq: "Groq",
} as const;

const POLISH_CARDS: ChoiceCard<PolishProvider>[] = [
  { value: "off", title: "Off", meta: "Your words go in as you said them", icon: Ban },
  { value: "built_in", title: "Built-in", meta: "A small model on this computer", icon: Cpu },
  { value: "local_server", title: "Local server", meta: "Ollama, LM Studio or llama.cpp", icon: Server },
  { value: "groq", title: "Groq", meta: "Cloud service, needs an API key", icon: Cloud },
];

function isLoopbackUrl(url: string): boolean {
  try {
    const host = new URL(url).hostname;
    return host === "localhost" || host === "[::1]" || /^127(\.\d+){3}$/.test(host);
  } catch {
    return true; // Still being typed; saving rejects a bad address.
  }
}

export function SettingsTab() {
  useModelCatalog();
  const mics = useStore((s) => s.mics);
  const mic = useStore((s) => s.mic);
  const settings = useStore((s) => s.settings);
  const dockVisibility: api.DockVisibility = settings?.dock_visibility ?? "always";
  // Older settings may say "type", which behaves like "auto".
  const insertMode = settings?.insert_mode === "clipboard" ? "clipboard" : "auto";
  const polishProvider = settings?.polish_provider ?? "off";
  const gpuBuild = useStore((s) => s.models?.gpu_build ?? false);
  const vulkanBuild = useStore((s) => s.models?.vulkan_build ?? false);
  const gpuModes = GPU_MODES.filter(
    (m) => (m.value !== "cuda" || gpuBuild) && (m.value !== "vulkan" || vulkanBuild)
  );
  const catalog = useStore((s) => s.catalog);
  const activeModel = catalog.find(
    (m) => m.id === (settings?.stt_model || "parakeet-tdt-ctc-110m-int8"),
  );
  const languages = languageChoices(activeModel, Object.keys(LANGUAGE_NAMES));
  const languageOptions = [...languages.codes].sort((a, b) =>
    languageName(a).localeCompare(languageName(b)),
  );
  // A language saved under another model may not exist for this one; the
  // backend then uses Auto, so the picker says so.
  const language =
    settings?.language && languageOptions.includes(settings.language) ? settings.language : "auto";
  const [savingInputTarget, setSavingInputTarget] = useState(false);
  const themePref = useTheme((s) => s.pref);
  const setThemePref = useTheme((s) => s.setPref);

  const handleMicChange = async (name: string | null) => {
    if (!name) return;
    try {
      await api.setMic(name);
      useStore.getState().setMic(name);
    } catch (e) {
      toast.error(`Microphone switch failed: ${String(e)}`);
    }
  };

  const handleLanguageChange = async (language: string | null) => {
    if (!language) return;
    try {
      await api.setSettings({ language });
      useStore.getState().refreshAll();
    } catch (e) {
      toast.error(`Language change failed: ${String(e)}`);
    }
  };

  const handleInputTargetChange = async (target: string | null) => {
    if (target !== "text" && target !== "terminal") return;
    setSavingInputTarget(true);
    try {
      await api.setSettings({ input_target: target });
      useStore.getState().patchSettings({ input_target: target });
    } catch (e) {
      toast.error(`Input target change failed: ${String(e)}`);
    } finally {
      setSavingInputTarget(false);
    }
  };

  // Shows what the backend actually stored, including values it normalized.
  const syncSavedSettings = async () => {
    const latest = await api.getSettings().catch(() => null);
    if (latest) useStore.getState().setSettings(latest);
  };

  const persistToggle = async (
    key:
      | "continuous"
      | "hold_to_talk"
      | "autostart"
      | "spoken_punctuation"
      | "audio_feedback"
      | "handsfree_mode"
      | "voice_actions_enabled"
      | "pause_media"
      | "keep_audio",
    enabled: boolean,
  ) => {
    const current = useStore.getState().settings;
    if (!current) return;
    useStore.getState().patchSettings({ [key]: enabled });
    try {
      await api.setSettings({ [key]: enabled });
    } catch (e) {
      // Report every failure, even if another switch was flipped since.
      toast.error(`Could not save setting, so it was reverted: ${String(e)}`);
      await syncSavedSettings();
    }
  };

  const handleContinuousChange = (enabled: boolean) => persistToggle("continuous", enabled);
  const handleHoldToTalkChange = (enabled: boolean) => persistToggle("hold_to_talk", enabled);
  const handleAutostartChange = (enabled: boolean) => persistToggle("autostart", enabled);
  const handleSpokenPunctuationChange = (enabled: boolean) =>
    persistToggle("spoken_punctuation", enabled);
  const handleAudioFeedbackChange = (enabled: boolean) =>
    persistToggle("audio_feedback", enabled);
  // Handsfree cannot start without the wake word model, and the download
  // button lives in the panel this switch reveals. Ask for the download first.
  const [handsfreeNeedsKws, setHandsfreeNeedsKws] = useState(false);
  const [holdToTalkSupported, setHoldToTalkSupported] = useState(true);
  useEffect(() => {
    let active = true;
    api.holdToTalkSupported()
      .then((supported) => { if (active) setHoldToTalkSupported(supported !== false); })
      .catch(() => {});
    return () => { active = false; };
  }, [settings?.hotkey]);
  const handleHandsfreeChange = (enabled: boolean) => {
    if (enabled && !useStore.getState().models?.kws_ready) {
      setHandsfreeNeedsKws(true);
      toast.info("Download the wake word model to turn on Handsfree");
      return;
    }
    setHandsfreeNeedsKws(false);
    return persistToggle("handsfree_mode", enabled);
  };
  const handleVoiceActionsChange = (enabled: boolean) =>
    persistToggle("voice_actions_enabled", enabled);

  const modelProgress = useStore((s) => s.modelProgress);
  const kws = catalog.find((model) => model.kind === "kws");
  const kwsId = kws?.id ?? "kws-zipformer-gigaspeech-3.3m-2024-01-01";
  const kwsSize = kws?.size_bytes ? ` (${formatBytes(kws.size_bytes)})` : "";
  const downloadingKws = useStore((s) => s.modelDownloads.includes(kwsId));
  const [wakeWordsInput, setWakeWordsInput] = useState(settings?.wake_words ?? "hey dictate, computer");
  const [groqKeyInput, setGroqKeyInput] = useState(settings?.groq_api_key ?? "");
  const [testingGroq, setTestingGroq] = useState(false);
  const [testGroqResult, setTestGroqResult] = useState<string | null>(null);
  const [localUrlInput, setLocalUrlInput] = useState("");
  const [localModelInput, setLocalModelInput] = useState("");
  const [testingLocal, setTestingLocal] = useState(false);
  const [testLocalResult, setTestLocalResult] = useState<string | null>(null);
  const [showVoiceActionsHelp, setShowVoiceActionsHelp] = useState(false);

  const kwsProgress = modelProgress.find((p) => p.file === kwsId);

  const handleDownloadKws = async () => {
    try {
      toast.info(`Downloading wake word model${kwsSize}…`);
      const installed = await useStore.getState().downloadModel(kwsId);
      if (!installed) return;
      toast.success("Keyword spotting model downloaded and ready!");
      if (handsfreeNeedsKws) {
        setHandsfreeNeedsKws(false);
        await persistToggle("handsfree_mode", true);
      }
    } catch (e) {
      toast.error(`KWS model download failed: ${String(e)}`);
    }
  };

  useEffect(() => {
    if (settings?.wake_words !== undefined) {
      setWakeWordsInput(settings.wake_words);
    }
  }, [settings?.wake_words]);

  useEffect(() => {
    if (settings?.groq_api_key !== undefined) {
      setGroqKeyInput(settings.groq_api_key ?? "");
    }
  }, [settings?.groq_api_key]);

  useEffect(() => {
    setLocalUrlInput(settings?.local_polish_url ?? "http://localhost:11434/v1");
    setLocalModelInput(settings?.local_polish_model ?? "");
  }, [settings?.local_polish_url, settings?.local_polish_model]);

  const handleSaveWakeWords = async () => {
    try {
      await api.setSettings({ wake_words: wakeWordsInput });
      await syncSavedSettings();
      toast.success("Wake words saved");
    } catch (e) {
      toast.error(`Failed to save wake words: ${String(e)}`);
    }
  };

  const timeoutTimer = useRef<number | null>(null);

  // A drag fires on every step: show each value at once, save the last one.
  const handleTimeoutChange = (sec: number) => {
    const current = useStore.getState().settings;
    if (!current) return;
    useStore.getState().patchSettings({ handsfree_silence_timeout_sec: sec });
    if (timeoutTimer.current) window.clearTimeout(timeoutTimer.current);
    timeoutTimer.current = window.setTimeout(async () => {
      try {
        await api.setSettings({ handsfree_silence_timeout_sec: sec });
      } catch (e) {
        toast.error(`Could not save timeout: ${String(e)}`);
        await syncSavedSettings();
      }
    }, 150);
  };

  const handlePolishProviderChange = async (provider: string | null) => {
    if (
      provider !== "off" &&
      provider !== "groq" &&
      provider !== "local_server" &&
      provider !== "built_in"
    )
      return;
    const current = useStore.getState().settings;
    if (!current) return;
    useStore.getState().patchSettings({ polish_provider: provider });
    try {
      await api.setSettings({ polish_provider: provider });
      toast.success(`Voice Polish set to ${POLISH_PROVIDERS[provider]}`);
    } catch (e) {
      // The backend kept the previous provider. Re-read it so the UI does
      // not claim that cloud polishing is enabled when it is not.
      const latest = await api.getSettings().catch(() => null);
      if (latest) useStore.getState().setSettings(latest);
      else useStore.getState().patchSettings({ polish_provider: current.polish_provider });
      toast.error(`Failed to update Polish provider: ${String(e)}`);
    }
  };

  const handlePolishModeChange = async (mode: string | null) => {
    if (!mode) return;
    const current = useStore.getState().settings;
    if (!current) return;
    useStore.getState().patchSettings({
      polish_mode: mode as "clean" | "bullets",
    });
    try {
      await api.setSettings({
        polish_mode: mode as "clean" | "bullets",
      });
    } catch (e) {
      const latest = await api.getSettings().catch(() => null);
      if (latest) useStore.getState().setSettings(latest);
      toast.error(`Failed to update Polish mode: ${String(e)}`);
    }
  };

  const handleGroqModelChange = async (model: string | null) => {
    if (!model) return;
    const current = useStore.getState().settings;
    if (!current) return;
    useStore.getState().patchSettings({
      groq_model: model,
    });
    try {
      await api.setSettings({ groq_model: model });
    } catch (e) {
      const latest = await api.getSettings().catch(() => null);
      if (latest) useStore.getState().setSettings(latest);
      toast.error(`Failed to update Groq model: ${String(e)}`);
    }
  };

  const handleSaveGroqKey = async () => {
    try {
      await api.setSettings({ groq_api_key: groqKeyInput.trim() });
      await syncSavedSettings();
      toast.success("Groq API key saved");
    } catch (e) {
      toast.error(`Failed to save Groq API key: ${String(e)}`);
    }
  };

  const handleTestGroq = async () => {
    if (!groqKeyInput.trim()) {
      toast.error("Please enter a Groq API key first");
      return;
    }
    setTestingGroq(true);
    setTestGroqResult(null);
    try {
      const res = await api.testGroqApiKey(
        groqKeyInput.trim(),
        settings?.groq_model ?? "llama-3.1-8b-instant",
      );
      setTestGroqResult(res);
      toast.success("Groq API key test succeeded");
    } catch (e) {
      toast.error(`Groq API test failed: ${String(e)}`);
    } finally {
      setTestingGroq(false);
    }
  };

  const handleSaveLocalPolish = async () => {
    try {
      await api.setSettings({
        local_polish_url: localUrlInput.trim(),
        local_polish_model: localModelInput.trim(),
      });
      await syncSavedSettings();
      toast.success("Local server saved");
    } catch (e) {
      toast.error(`Failed to save the local server: ${String(e)}`);
    }
  };

  const handleTestLocalPolish = async () => {
    setTestingLocal(true);
    setTestLocalResult(null);
    try {
      setTestLocalResult(
        await api.testLocalPolish(localUrlInput.trim(), localModelInput.trim()),
      );
    } catch (e) {
      toast.error(`Local server test failed: ${String(e)}`);
    } finally {
      setTestingLocal(false);
    }
  };

  const handleInsertModeChange = async (mode: string | null) => {
    if (mode !== "auto" && mode !== "clipboard") return;
    useStore.getState().patchSettings({ insert_mode: mode });
    try {
      await api.setSettings({ insert_mode: mode });
    } catch (e) {
      toast.error(`Could not save: ${String(e)}`);
      await syncSavedSettings();
    }
  };

  const handleRestoreClipboardChange = async (restore: boolean) => {
    useStore.getState().patchSettings({ restore_clipboard: restore });
    try {
      await api.setSettings({ restore_clipboard: restore });
    } catch (e) {
      toast.error(`Could not save: ${String(e)}`);
      await syncSavedSettings();
    }
  };

  const handlePlaySound = async (event: string) => {
    try {
      await api.playTestSound(event, settings?.audio_feedback_volume);
    } catch (e) {
      toast.error(`Sound playback failed: ${String(e)}`);
    }
  };

  const handleResetSettings = async () => {
    const ok = await confirmDialog({
      title: "Reset all settings to default?",
      description:
        "All shortcut combinations, dictation preferences, and audio settings will be reset to factory defaults.",
      confirmLabel: "Reset to default",
      destructive: true,
    });
    if (!ok) return;
    try {
      const defaults = await api.resetSettings();
      useStore.getState().setSettings(defaults);
      toast.success("Settings reset to factory defaults");
      await useStore.getState().refreshAll();
    } catch (e) {
      toast.error(`Reset failed: ${String(e)}`);
    }
  };

  const handleGpuChange = async (mode: string | null) => {
    if (!mode) return;
    const current = useStore.getState().settings;
    if (!current) return;
    useStore.getState().patchSettings({ gpu: mode });
    try {
      await api.setSettings({ gpu: mode });
    } catch {
      const latest = await api.getSettings().catch(() => null);
      if (latest) useStore.getState().setSettings(latest);
      toast.error("Could not save the GPU setting, so it was reverted");
    }
  };

  const handleDockVisibilityChange = async (value: string | null) => {
    if (!value) return;
    const current = useStore.getState().settings;
    if (!current) return;
    const visibility = value as api.DockVisibility;
    useStore.getState().patchSettings({ dock_visibility: visibility });
    try {
      await api.setSettings({ dock_visibility: visibility });
    } catch {
      const latest = await api.getSettings().catch(() => null);
      if (latest) useStore.getState().setSettings(latest);
      toast.error("Could not save the dock visibility, so it was reverted");
    }
  };

  const handleDockPositionChange = async (position: string | null) => {
    if (!position) return;
    const current = useStore.getState().settings;
    if (!current) return;
    const pos = position as api.DockPosition;
    useStore.getState().patchSettings({ dock_position: pos });
    try {
      await api.setSettings({ dock_position: pos });
    } catch {
      const latest = await api.getSettings().catch(() => null);
      if (latest) useStore.getState().setSettings(latest);
      toast.error("Could not save the dock position, so it was reverted");
    }
  };

  const volumeTimer = useRef<number | null>(null);

  const handleVolumeChange = (value: number) => {
    const current = useStore.getState().settings;
    if (!current) return;
    useStore.getState().patchSettings({ audio_feedback_volume: value });
    if (volumeTimer.current) window.clearTimeout(volumeTimer.current);
    volumeTimer.current = window.setTimeout(async () => {
      try {
        await api.setSettings({ audio_feedback_volume: value });
      } catch (e) {
        toast.error(`Could not save volume: ${String(e)}`);
        await syncSavedSettings();
      }
    }, 150);
  };

  const models = useStore((s) => s.models);
  const volumePct = Math.round((settings?.audio_feedback_volume ?? 0.5) * 100);
  const timeoutSec = settings?.handsfree_silence_timeout_sec ?? 30;

  const dictation = (
    <SettingsSection
      id="dictation"
      title="Dictation"
      icon={sectionIcon("dictation")}
      description="How you start dictating, and what it listens to."
    >
      <HotkeyCapture />
      <SettingRow
        label="Hold-to-talk"
        htmlFor="hold-to-talk"
        description={
          holdToTalkSupported
            ? "Hold the hotkey while you speak and release to type. A quick tap starts a recording that runs until you press again."
            : "Not available on GNOME: its shortcuts only report a key press, so the hotkey toggles dictation."
        }
        control={
          <Switch
            id="hold-to-talk"
            checked={holdToTalkSupported && (settings?.hold_to_talk ?? false)}
            onCheckedChange={handleHoldToTalkChange}
            disabled={!holdToTalkSupported}
          />
        }
      />
      <SettingRow
        label="Continuous dictation"
        htmlFor="continuous"
        description="Keep listening after each phrase. Press the hotkey again to stop."
        control={
          <Switch id="continuous" checked={settings?.continuous ?? false} onCheckedChange={handleContinuousChange} />
        }
      />
      <SettingRow
        label="Microphone"
        htmlFor="mic"
        description="The input OpenDictate records from."
        control={
          <Select value={mic ?? "default"} onValueChange={handleMicChange}>
            <SelectTrigger className="w-64" id="mic">
              <Mic className="text-brand" aria-hidden />
              <SelectValue>{micLabel(mic, mics)}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              {mics.length === 0 ? (
                <SelectItem value="__none__" disabled>
                  No microphones found
                </SelectItem>
              ) : (
                mics.map((device) => (
                  <SelectItem key={device.id} value={device.id}>
                    {device.label}
                  </SelectItem>
                ))
              )}
            </SelectContent>
          </Select>
        }
      />
      <SettingRow
        label="Language"
        htmlFor="language"
        description={languages.hint ?? "The language you speak."}
        control={
          <Select value={language} onValueChange={handleLanguageChange} disabled={!languages.enabled}>
            <SelectTrigger className="w-64" id="language">
              <Languages className="text-brand" aria-hidden />
              <SelectValue>{language === "auto" ? "Auto (system default)" : languageName(language)}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="auto">Auto (system default)</SelectItem>
              {languageOptions.map((code) => (
                <SelectItem key={code} value={code}>
                  {languageName(code)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        }
      />
    </SettingsSection>
  );

  const inserting = (
    <SettingsSection
      id="inserting"
      title="Inserting text"
      icon={sectionIcon("inserting")}
      description="What happens to your words once they are transcribed."
      footer={
        <SettingNote>
          To cancel a dictation, press <Keycap className="h-5 min-w-5 rounded-md px-1.5 text-[11px]">Esc</Keycap>,
          click × on the dock or use the tray menu. Where Esc does not reach the app, as in most Wayland
          windows, bind a desktop shortcut to{" "}
          <code className="rounded-md bg-card px-1.5 py-0.5 font-mono text-foreground">opendictate --cancel</code>.
        </SettingNote>
      }
    >
      <SettingRow
        label="After transcribing"
        description={insertMode === "clipboard" ? "Your words wait on the clipboard for you to paste." : "Your words are typed where your cursor is."}
        control={
          <Segmented
            label="After transcribing"
            value={insertMode}
            onChange={handleInsertModeChange}
            options={[
              { value: "auto", label: "Paste into the app" },
              { value: "clipboard", label: "Copy only" },
            ]}
          />
        }
      />
      {insertMode !== "clipboard" && (
        <SettingRow
          label="Keep my clipboard"
          htmlFor="restore-clipboard"
          description="Puts what you had copied back after pasting, and asks clipboard history to skip dictations. Copied images and files are not restored."
          control={
            <Switch
              id="restore-clipboard"
              checked={settings?.restore_clipboard ?? true}
              onCheckedChange={handleRestoreClipboardChange}
            />
          }
        />
      )}
      <SettingRow
        label="Input target"
        description="Text fields use normal editing shortcuts. Shell uses terminal paste and readline line deletion for default Bash/Zsh editing; custom or vi key maps may differ."
        control={
          <Segmented
            label="Input target"
            value={settings?.input_target === "terminal" ? "terminal" : "text"}
            onChange={handleInputTargetChange}
            disabled={savingInputTarget}
            options={[
              { value: "text", label: "Text fields" },
              { value: "terminal", label: "Shell (Bash, Zsh)" },
            ]}
          />
        }
      />
    </SettingsSection>
  );

  const voice = (
    <SettingsSection
      id="voice"
      title="Voice"
      icon={sectionIcon("voice")}
      description="Things you can say besides the words you dictate."
    >
      <SettingRow
        label="Spoken punctuation"
        htmlFor="spoken-punctuation"
        description="Say “period”, “comma”, “question mark” or “exclamation point” to insert punctuation."
        control={
          <Switch
            id="spoken-punctuation"
            checked={settings?.spoken_punctuation ?? false}
            onCheckedChange={handleSpokenPunctuationChange}
          />
        }
      />
      <SettingRow
        label="Voice commands"
        htmlFor="voice-actions"
        description={
          <>
            Say “scratch that”, “new paragraph” or “all caps &lt;phrase&gt;” to edit, format and switch apps.{" "}
            <button
              type="button"
              className="cursor-pointer font-semibold text-brand underline decoration-brand/35 underline-offset-[3px] hover:decoration-brand"
              aria-expanded={showVoiceActionsHelp}
              onClick={() => setShowVoiceActionsHelp(!showVoiceActionsHelp)}
            >
              {showVoiceActionsHelp ? "Hide the list" : "See all commands"}
            </button>
          </>
        }
        control={
          <Switch
            id="voice-actions"
            checked={settings?.voice_actions_enabled ?? true}
            onCheckedChange={handleVoiceActionsChange}
          />
        }
      >
        {showVoiceActionsHelp && <VoiceCommandList />}
      </SettingRow>
      <SettingRow
        label="Handsfree"
        htmlFor="handsfree-mode"
        description="Say a wake phrase to start dictating without touching the keyboard. Listens with a small, low-power keyword model."
        control={
          <Switch id="handsfree-mode" checked={settings?.handsfree_mode ?? false} onCheckedChange={handleHandsfreeChange} />
        }
      >
        {(settings?.handsfree_mode || handsfreeNeedsKws) && (
          <SettingDetails>
            {!models?.kws_ready && (
              <div className="flex flex-col gap-2 rounded-xl bg-notice-soft p-3 text-xs text-notice">
                <div className="flex items-center justify-between gap-2">
                  <span>Handsfree needs the wake word model{kwsSize}.</span>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={downloadingKws || !!kwsProgress}
                    onClick={handleDownloadKws}
                  >
                    {downloadingKws || !!kwsProgress ? "Downloading..." : `Download model${kwsSize}`}
                  </Button>
                </div>
                {kwsProgress && kwsProgress.total > 0 && (
                  <div className="flex flex-col gap-1 pt-1">
                    <div className="flex items-center justify-between font-mono text-[11px]">
                      <span>Downloading the wake word model…</span>
                      <span>{Math.round((kwsProgress.received / kwsProgress.total) * 100)}%</span>
                    </div>
                    <div className="h-1.5 w-full overflow-hidden rounded-full bg-notice/20">
                      <div
                        className="h-full bg-notice transition-[width] duration-200"
                        style={{ width: `${Math.round((kwsProgress.received / kwsProgress.total) * 100)}%` }}
                      />
                    </div>
                  </div>
                )}
              </div>
            )}

            <DetailField
              label="Wake phrases"
              htmlFor="wake-words"
              hint={
                <>
                  Separate phrases with commas. Default:{" "}
                  <code className="rounded-md bg-card px-1.5 py-0.5 font-mono">hey dictate, computer</code>
                </>
              }
            >
              <div className="flex items-center gap-2">
                <Input
                  id="wake-words"
                  value={wakeWordsInput}
                  onChange={(e) => setWakeWordsInput(e.target.value)}
                  placeholder="e.g. hey dictate, computer, transcribe"
                  className="bg-card text-xs"
                />
                <Button size="sm" onClick={handleSaveWakeWords}>
                  Save
                </Button>
              </div>
            </DetailField>

            <DetailField
              inline
              label="Sleep after silence"
              htmlFor="timeout-slider"
              hint="Handsfree goes back to waiting for the wake phrase."
            >
              <Slider
                id="timeout-slider"
                min={5}
                max={120}
                step={5}
                value={timeoutSec}
                onChange={handleTimeoutChange}
                className="w-40"
              />
              <span className="w-11 rounded-full bg-card py-0.5 text-center text-xs font-semibold tabular-nums">{timeoutSec}s</span>
            </DetailField>
          </SettingDetails>
        )}
      </SettingRow>
    </SettingsSection>
  );

  const polish = (
    <SettingsSection
      id="polish"
      title="AI polish"
      icon={sectionIcon("polish")}
      description="Cleans up each dictation before it is inserted. If polishing fails, your words go in unchanged."
    >
      <SettingRow label="AI voice polish" description="Removes filler words and false starts, and fixes punctuation.">
        <ChoiceCards
          label="Polish provider"
          value={polishProvider}
          onChange={handlePolishProviderChange}
          options={POLISH_CARDS}
        />
        {polishProvider !== "off" && (
          <SettingDetails>
            {polishProvider === "groq" && (
              <p className="text-xs text-notice">Groq is a cloud service: the text of each dictation is sent to it.</p>
            )}

            <DetailField inline label="Style">
              <Segmented
                label="Polish style"
                value={settings?.polish_mode === "bullets" ? "bullets" : "clean"}
                onChange={handlePolishModeChange}
                className="bg-card"
                options={[
                  { value: "clean", label: "Clean and grammar" },
                  { value: "bullets", label: "Executive bullets" },
                ]}
              />
            </DetailField>

            {polishProvider === "built_in" && <BuiltInPolishSettings />}

            {polishProvider === "local_server" && (
              <>
                <DetailField label="Server address" htmlFor="local-url">
                  <Input
                    id="local-url"
                    value={localUrlInput}
                    onChange={(e) => setLocalUrlInput(e.target.value)}
                    placeholder="http://localhost:11434/v1"
                    className="bg-card font-mono text-xs"
                  />
                </DetailField>
                <DetailField
                  label="Model name"
                  htmlFor="local-model"
                  hint="Any OpenAI-compatible server: Ollama, LM Studio or llama.cpp."
                >
                  <div className="flex items-center gap-2">
                    <Input
                      id="local-model"
                      value={localModelInput}
                      onChange={(e) => setLocalModelInput(e.target.value)}
                      placeholder="e.g. llama3.2"
                      className="bg-card font-mono text-xs"
                    />
                    <Button size="sm" onClick={handleSaveLocalPolish}>
                      Save
                    </Button>
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={handleTestLocalPolish}
                      disabled={testingLocal || !localModelInput.trim()}
                    >
                      {testingLocal ? "Testing..." : "Test"}
                    </Button>
                  </div>
                </DetailField>
                {!isLoopbackUrl(localUrlInput) && (
                  <p className="text-xs text-notice">
                    This address is not on this computer. The text of each dictation will be sent to it.
                  </p>
                )}
                {testLocalResult && <TestOutput text={testLocalResult} />}
              </>
            )}

            {polishProvider === "groq" && (
              <>
                <DetailField
                  label="Groq API key"
                  htmlFor="groq-key"
                  hint={
                    <a
                      href="https://console.groq.com/keys"
                      target="_blank"
                      rel="noreferrer"
                      className="font-semibold text-brand underline decoration-brand/35 underline-offset-[3px] hover:decoration-brand"
                    >
                      Get a free API key ↗
                    </a>
                  }
                >
                  <div className="flex items-center gap-2">
                    <Input
                      id="groq-key"
                      type="password"
                      value={groqKeyInput}
                      onChange={(e) => setGroqKeyInput(e.target.value)}
                      placeholder="gsk_..."
                      className="bg-card font-mono text-xs"
                    />
                    <Button size="sm" onClick={handleSaveGroqKey}>
                      Save key
                    </Button>
                    <Button size="sm" variant="outline" onClick={handleTestGroq} disabled={testingGroq}>
                      {testingGroq ? "Testing..." : "Test"}
                    </Button>
                  </div>
                </DetailField>
                <DetailField inline label="Model" htmlFor="groq-model">
                  <Select value={settings?.groq_model ?? "llama-3.1-8b-instant"} onValueChange={handleGroqModelChange}>
                    <SelectTrigger size="sm" id="groq-model" className="w-60">
                      <SelectValue>{settings?.groq_model ?? "llama-3.1-8b-instant"}</SelectValue>
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="llama-3.1-8b-instant">Llama 3.1 8B Instant (Fastest)</SelectItem>
                      <SelectItem value="llama-3.3-70b-versatile">Llama 3.3 70B Versatile (Quality)</SelectItem>
                    </SelectContent>
                  </Select>
                </DetailField>
                {testGroqResult && <TestOutput text={testGroqResult} />}
              </>
            )}
          </SettingDetails>
        )}
      </SettingRow>
      <ModesSettings />
    </SettingsSection>
  );

  const sound = (
    <SettingsSection
      id="sound"
      title="Sound"
      icon={sectionIcon("sound")}
      description="What you hear while you dictate."
    >
      <SettingRow
        label="Audio feedback"
        htmlFor="audio-feedback"
        description="Plays a sound when dictation starts, when text is inserted and when something goes wrong."
        control={
          <Switch id="audio-feedback" checked={settings?.audio_feedback ?? false} onCheckedChange={handleAudioFeedbackChange} />
        }
      >
        {settings?.audio_feedback && (
          <SettingDetails>
            <DetailField inline label="Volume" htmlFor="audio-feedback-volume">
              <Volume2 className="size-4 text-muted-foreground" aria-hidden />
              <Slider
                id="audio-feedback-volume"
                className="w-40"
                min={0}
                max={100}
                value={volumePct}
                onChange={(v) => handleVolumeChange(v / 100)}
              />
              <span className="w-11 rounded-full bg-card py-0.5 text-center text-xs font-semibold tabular-nums">{volumePct}%</span>
            </DetailField>
            <div className="flex flex-wrap items-center justify-between gap-3">
              <span className="text-[13px] font-semibold">Preview</span>
              <div className="flex items-center gap-1.5">
                {(
                  [
                    ["start", "Start"],
                    ["insert", "Insert"],
                    ["error", "Error"],
                  ] as const
                ).map(([event, name]) => (
                  <Button key={event} size="sm" variant="outline" onClick={() => handlePlaySound(event)}>
                    <Play className="fill-current text-brand" aria-hidden />
                    {name}
                  </Button>
                ))}
              </div>
            </div>
          </SettingDetails>
        )}
      </SettingRow>
      <SettingRow
        label="Pause media while dictating"
        htmlFor="pause-media"
        description={
          IS_MAC
            ? "Pauses Music and Spotify while you record and resumes them afterwards. macOS asks once for permission."
            : IS_LINUX
              ? "Pauses music and videos while you record (any player in your media controls) and resumes them afterwards."
              : "Pauses music and videos while you record (any app in the Windows media controls) and resumes them afterwards."
        }
        control={
          <Switch
            id="pause-media"
            checked={settings?.pause_media ?? false}
            onCheckedChange={(enabled) => persistToggle("pause_media", enabled)}
          />
        }
      />
    </SettingsSection>
  );

  const dock = (
    <SettingsSection
      id="dock"
      title="Appearance and dock"
      icon={sectionIcon("dock")}
      description="How the window looks, and where the floating dock sits."
    >
      <SettingRow
        label="Appearance"
        control={
          <Segmented
            label="Appearance"
            value={themePref}
            onChange={(v) => setThemePref(v)}
            options={[
              { value: "light", label: "Light", icon: <Sun aria-hidden /> },
              { value: "dark", label: "Dark", icon: <Moon aria-hidden /> },
              { value: "system", label: "System", icon: <Monitor aria-hidden /> },
            ]}
          />
        }
      />
      <SettingRow
        label="Show the dock"
        description={
          dockVisibility === "never"
            ? "The dock stays hidden. Use your hotkey or the tray icon to dictate."
            : dockVisibility === "while_dictating"
              ? "The dock appears when you start dictating and hides afterwards."
              : "The floating dock stays on screen."
        }
        control={
          <Segmented
            label="Show the dock"
            value={dockVisibility}
            onChange={handleDockVisibilityChange}
            options={[
              { value: "always", label: "Always" },
              { value: "while_dictating", label: "While dictating" },
              { value: "never", label: "Never" },
            ]}
          />
        }
      />
      <SettingRow
        label="Dock position"
        description={dockVisibility === "never" ? "Show the dock to choose where it sits."
          : settings?.dock_position === "custom" ? "Drag the grip to move the dock anywhere. Its position is saved."
          : "Drag the grip to move the dock anywhere, or choose a preset."}
        control={
          <DockPositionPicker
            value={(settings?.dock_position ?? "bottom_right") as api.DockPosition}
            onChange={handleDockPositionChange}
            positions={DOCK_SPOTS}
            disabled={dockVisibility === "never"}
          />
        }
      />
    </SettingsSection>
  );

  const system = (
    <SettingsSection
      id="system"
      title="System"
      icon={sectionIcon("system")}
      description="Startup, hardware, recordings and updates."
    >
      <SettingRow
        label="Start with system"
        htmlFor="autostart"
        description="Keep OpenDictate ready after you sign in."
        control={<Switch id="autostart" checked={settings?.autostart ?? false} onCheckedChange={handleAutostartChange} />}
      />
      {gpuBuild || vulkanBuild ? (
        <SettingRow
          label="GPU acceleration"
          htmlFor="gpu"
          description={
            <>
              {gpuBuild
                ? "Runs speech models on your NVIDIA GPU. Needs the NVIDIA driver, CUDA 12 and cuDNN 9."
                : "Runs Cohere Transcribe 2 and Parakeet v3 on your GPU through Vulkan; other models use the CPU. Auto skips graphics built into the processor, which are rarely faster; pick Vulkan to use them."}{" "}
              Falls back to the CPU when the GPU can't be used. Applies from the next dictation.
            </>
          }
          control={
            <Select value={settings?.gpu || "auto"} onValueChange={handleGpuChange}>
              <SelectTrigger className="w-48" id="gpu">
                <Cpu className="text-brand" aria-hidden />
                <SelectValue>{gpuModes.find((m) => m.value === (settings?.gpu || "auto"))?.label ?? "Auto"}</SelectValue>
              </SelectTrigger>
              <SelectContent>
                {gpuModes.map((m) => (
                  <SelectItem key={m.value} value={m.value}>
                    {m.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          }
        />
      ) : (
        // CUDA builds are Linux-only for now: sherpa-onnx 2.0.3 publishes no
        // Windows CUDA archive.
        IS_LINUX && (
          <SettingRow
            label="GPU acceleration"
            description="This version runs on the CPU. To use an NVIDIA GPU, install the CUDA build: the files ending in -cuda on the releases page, from v0.4.2 onward."
            control={
              <Button
                size="sm"
                variant="outline"
                onClick={() =>
                  openUrl(RELEASES_PAGE).catch((e) => toast.error(`Could not open the releases page: ${String(e)}`))
                }
              >
                Get the CUDA version
              </Button>
            }
          />
        )
      )}
      <SettingRow
        label="Keep recordings"
        htmlFor="keep-audio"
        description="Saves each dictation's audio on this computer, so you can replay it or transcribe it again with another model from History. About 2 MB per minute; deleting a History entry deletes its recording. Not kept for live models, continuous dictation or Handsfree."
        control={
          <Switch
            id="keep-audio"
            checked={settings?.keep_audio ?? false}
            onCheckedChange={(enabled) => persistToggle("keep_audio", enabled)}
          />
        }
      />
      <UpdateSettings />
    </SettingsSection>
  );

  const reset = (
    <SettingsSection id="reset" title="Reset" icon={sectionIcon("reset")}>
      <SettingRow
        label="Reset all settings"
        description="Restores the default hotkey, model, modes and preferences. History, dictionary, snippets and downloaded models are kept."
        control={
          <Button
            size="sm"
            variant="outline"
            className="border-destructive/40 text-destructive hover:border-destructive hover:bg-destructive hover:text-destructive-foreground"
            onClick={handleResetSettings}
          >
            <RotateCcw aria-hidden />
            Reset to defaults
          </Button>
        }
      />
    </SettingsSection>
  );

  return (
    <div className="flex w-full flex-col">
      <SettingsNav items={SECTIONS} />
      <div className="mt-3 flex flex-col gap-10">
        {dictation}
        {inserting}
        {voice}
        {polish}
        {sound}
        {dock}
        {system}
        {reset}
      </div>
    </div>
  );
}

function TestOutput({ text }: { text: string }) {
  return (
    <div className="rounded-md bg-positive-soft p-2 text-xs text-positive" role="status">
      <strong>Test output:</strong> {text}
    </div>
  );
}

const VOICE_COMMANDS: { group: string; items: [string, string?][] }[] = [
  {
    group: "Undo and corrections",
    items: [
      ["“scratch that” / “undo”", "reverts the last text"],
      ["“delete word”", "erases the word before the cursor"],
      ["“delete line”", "clears the current line"],
      ["“clear all”", "empties the document or input"],
    ],
  },
  {
    group: "Case and formatting",
    items: [
      ["“camel case <phrase>”", "camelCase"],
      ["“snake case <phrase>”", "snake_case"],
      ["“all caps <phrase>”", "ALL CAPS"],
      ["“title case <phrase>”", "Title Case"],
      ["“new line” / “new paragraph” / “bullet point” / “tab”"],
    ],
  },
  {
    group: "Prompts",
    items: [
      ["“send prompt <text>” / “ask claude <text>”", "types and sends to Claude, Cursor, ChatGPT or a CLI"],
      ["“send” / “submit”", "presses Enter"],
      ["“stop process” / “cancel command”", "Ctrl+C"],
    ],
  },
  {
    group: "Switching apps",
    items: [
      ["“switch to cursor” / “switch to code”"],
      ["“switch to terminal” / “switch to chrome”"],
      ["“switch to slack” / “switch to files”"],
    ],
  },
  {
    group: "Search and tabs",
    items: [
      ["“search for <query>” / “google for <query>”"],
      ["“open website <url>”"],
      ["“new tab” / “next tab” / “prev tab” / “close tab”"],
      ["“scroll down” / “scroll up”", "scrolls the page"],
    ],
  },
  {
    group: "Handsfree and snippets",
    items: [
      ["“go to sleep” / “stop listening”"],
      ["“insert snippet <name>” / “paste snippet <name>”", "expands a saved snippet"],
      ["“git status” / “git diff” / “git log” / “clear terminal”", "run at once in the Shell input target"],
      ["“git push” / “git pull”", "typed only; say “send” to run"],
    ],
  },
];

function VoiceCommandList() {
  return (
    <SettingDetails className="grid grid-cols-1 gap-x-6 gap-y-4 sm:grid-cols-2">
      {VOICE_COMMANDS.map(({ group, items }) => (
        <div key={group} className="flex flex-col gap-1.5">
          <span className="text-xs font-semibold text-foreground">{group}</span>
          <ul className="flex flex-col gap-1 text-xs text-muted-foreground">
            {items.map(([say, does]) => (
              <li key={say}>
                <span className="font-medium text-foreground">{say}</span>
                {does && <> · {does}</>}
              </li>
            ))}
          </ul>
        </div>
      ))}
    </SettingDetails>
  );
}
