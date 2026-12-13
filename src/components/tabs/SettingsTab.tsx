import { useEffect, useRef, useState } from "react";
import type { KeyboardEvent } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useStore } from "@/lib/store";
import * as api from "@/lib/api";
import { formatHotkey, hotkeyRejection, DEFAULT_HOTKEY, DOUBLE_TAP_OPTIONS, IS_MAC, IS_LINUX, languageChoices } from "@/lib/utils";
import { Label } from "@/components/ui/label";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Slider } from "@/components/ui/slider";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Input } from "@/components/ui/input";
import { Badge } from "@/components/ui/badge";
import { useTheme } from "@/lib/theme";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirm-dialog";
import { UpdateSettings } from "@/components/UpdatePrompt";
import { BuiltInPolishSettings } from "@/components/BuiltInPolish";
import { ModesSettings } from "@/components/ModesSettings";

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

  return (
    <div className="flex flex-col gap-2">
      <Label htmlFor="hotkey">Global hotkey</Label>
      <div className="flex items-center gap-2">
        <div
          className={`flex h-9 flex-1 items-center rounded-md border border-input bg-card px-3 text-sm font-medium ${
            capturing ? "animate-od-blink" : ""
          }`}
          onClick={() => setCapturing(true)}
        >
          {capturing ? (preview ?? "Press your combination…") : current}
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
          <Button variant="outline" onClick={() => { setCapturing(false); setPreview(null); setError(null); }}>
            Cancel
          </Button>
        ) : (
          <Button onClick={() => { setCapturing(true); setError(null); }}>
            {applied ? "Captured" : "Capture"}
          </Button>
        )}
      </div>
      {IS_MAC && (
        <div className="flex flex-col gap-1.5">
          <span className="text-[11px] font-semibold text-muted-foreground">
            Or double-tap a modifier
          </span>
          <div className="flex flex-wrap gap-1.5">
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
        </div>
      )}
      <p className="text-xs text-muted-foreground">
        {capturing
          ? "Press the keys now. Escape cancels."
          : applied
            ? "Hotkey saved. Works anywhere, even when the app is in the tray."
            : "Click Capture, then press your combination."}
      </p>
      {error && (
        <div role="alert" className="rounded-md bg-destructive/10 px-3 py-2 text-[13px] text-destructive ">
          {error}
        </div>
      )}
    </div>
  );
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

const DOCK_POSITIONS: Record<string, string> = {
  bottom_right: "Bottom right",
  bottom_center: "Bottom center",
  bottom_left: "Bottom left",
  top_right: "Top right",
  top_left: "Top left",
};

const DOCK_VISIBILITY: Record<api.DockVisibility, string> = {
  always: "Always",
  while_dictating: "Only while dictating",
  never: "Never",
};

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

function isLoopbackUrl(url: string): boolean {
  try {
    const host = new URL(url).hostname;
    return host === "localhost" || host === "[::1]" || /^127(\.\d+){3}$/.test(host);
  } catch {
    return true; // Still being typed; saving rejects a bad address.
  }
}

export function SettingsTab() {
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
      .then((supported) => { if (active && supported === false) setHoldToTalkSupported(false); })
      .catch(() => {});
    return () => { active = false; };
  }, []);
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
  const downloadingKws = useStore((s) => s.modelDownloads.includes("kws-zipformer-gigaspeech-3.3m-2024-01-01"));
  const [wakeWordsInput, setWakeWordsInput] = useState(settings?.wake_words ?? "hey dictate, computer");
  const [groqKeyInput, setGroqKeyInput] = useState(settings?.groq_api_key ?? "");
  const [testingGroq, setTestingGroq] = useState(false);
  const [testGroqResult, setTestGroqResult] = useState<string | null>(null);
  const [localUrlInput, setLocalUrlInput] = useState("");
  const [localModelInput, setLocalModelInput] = useState("");
  const [testingLocal, setTestingLocal] = useState(false);
  const [testLocalResult, setTestLocalResult] = useState<string | null>(null);
  const [showVoiceActionsHelp, setShowVoiceActionsHelp] = useState(false);

  const kwsProgress = modelProgress.find((p) => p.file.includes("kws"));

  const handleDownloadKws = async () => {
    try {
      toast.info("Downloading Keyword Spotting model (15MB)...");
      const installed = await useStore.getState().downloadModel("kws-zipformer-gigaspeech-3.3m-2024-01-01");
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

  return (
    <div className="flex flex-col gap-6">
      <UpdateSettings />

      <div className="flex items-center justify-between gap-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor="theme-select">Appearance</Label>
          <p className="text-xs text-muted-foreground">
            Follow the system setting or pick light / dark.
          </p>
        </div>
        <Select value={themePref} onValueChange={(v) => setThemePref(v as "system" | "light" | "dark")}>
          <SelectTrigger id="theme-select" className="w-32">
            <SelectValue>{({system:"System",light:"Light",dark:"Dark"} as Record<string,string>)[themePref] ?? "System"}</SelectValue>
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="system">System</SelectItem>
            <SelectItem value="light">Light</SelectItem>
            <SelectItem value="dark">Dark</SelectItem>
          </SelectContent>
        </Select>
      </div>

      <div className="flex items-center justify-between gap-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor="dock-visibility">Dock visibility</Label>
          <p className="text-xs text-muted-foreground">
            {dockVisibility === "never"
              ? "The dock stays hidden. Use your hotkey or the tray icon to dictate."
              : dockVisibility === "while_dictating"
                ? "The dock appears when you start dictating and hides afterwards, so nothing stays on screen."
                : "Keep the floating dock on screen at all times."}
          </p>
        </div>
        <Select value={dockVisibility} onValueChange={handleDockVisibilityChange}>
          <SelectTrigger id="dock-visibility" className="w-52">
            <SelectValue>{DOCK_VISIBILITY[dockVisibility]}</SelectValue>
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="always">Always</SelectItem>
            <SelectItem value="while_dictating">Only while dictating</SelectItem>
            <SelectItem value="never">Never</SelectItem>
          </SelectContent>
        </Select>
      </div>

      <div className="flex items-center justify-between gap-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor="dock-position">Dock placement</Label>
          <p className="text-xs text-muted-foreground">
            Choose where the floating dock pill anchors on screen.
          </p>
        </div>
        <Select
          value={settings?.dock_position ?? "bottom_right"}
          onValueChange={handleDockPositionChange}
          disabled={dockVisibility === "never"}
        >
          <SelectTrigger id="dock-position" className="w-52">
            <SelectValue>{DOCK_POSITIONS[settings?.dock_position ?? "bottom_right"] ?? "Bottom right"}</SelectValue>
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="bottom_right">Bottom right</SelectItem>
            <SelectItem value="bottom_center">Bottom center</SelectItem>
            <SelectItem value="bottom_left">Bottom left</SelectItem>
            <SelectItem value="top_right">Top right</SelectItem>
            <SelectItem value="top_left">Top left</SelectItem>
          </SelectContent>
        </Select>
      </div>

      {/* --- Intelligent Handsfree Mode Card --- */}
      <div className="flex flex-col gap-3 rounded-lg border border-border bg-card p-4">
        <div className="flex items-center justify-between gap-2">
          <div className="flex flex-col gap-1">
            <div className="flex items-center gap-2">
              <span className="text-sm font-semibold text-foreground">
                Handsfree mode
              </span>
              <Badge variant={settings?.handsfree_mode ? "default" : "outline"}>
                {settings?.handsfree_mode ? "Active" : "Disabled"}
              </Badge>
            </div>
            <p className="text-xs text-muted-foreground">
              Always-on, ultra low-power keyword spotting. Say your wake phrase to start dictating without touching the keyboard.
            </p>
          </div>
          <Switch
            id="handsfree-mode"
            checked={settings?.handsfree_mode ?? false}
            onCheckedChange={handleHandsfreeChange}
          />
        </div>

        {(settings?.handsfree_mode || handsfreeNeedsKws) && (
          <div className="flex flex-col gap-4 border-t border-border/40 pt-3">
            {!models?.kws_ready && (
              <div className="flex flex-col gap-2 rounded-md bg-notice-soft p-3 text-xs text-notice">
                <div className="flex items-center justify-between gap-2">
                  <span>Handsfree needs the wake word model (15 MB).</span>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={downloadingKws || !!kwsProgress}
                    onClick={handleDownloadKws}
                  >
                    {downloadingKws || !!kwsProgress ? "Downloading..." : "Download Model (15MB)"}
                  </Button>
                </div>
                {kwsProgress && kwsProgress.total > 0 && (
                  <div className="flex flex-col gap-1 pt-1">
                    <div className="flex items-center justify-between text-[11px] font-mono">
                      <span>Downloading Zipformer KWS model...</span>
                      <span>{Math.round((kwsProgress.received / kwsProgress.total) * 100)}%</span>
                    </div>
                    <div className="h-1.5 w-full bg-notice/20 overflow-hidden">
                      <div
                        className="h-full bg-notice transition-[width] duration-200"
                        style={{ width: `${Math.round((kwsProgress.received / kwsProgress.total) * 100)}%` }}
                      />
                    </div>
                  </div>
                )}
              </div>
            )}

            <div className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between">
                <Label htmlFor="wake-words" className="text-xs font-semibold ">
                  Wake Phrases (Comma separated)
                </Label>
                <span className="text-[11px] text-muted-foreground">
                  Default: <code className="bg-muted px-1">hey dictate, computer</code>
                </span>
              </div>
              <div className="flex items-center gap-2">
                <Input
                  id="wake-words"
                  value={wakeWordsInput}
                  onChange={(e) => setWakeWordsInput(e.target.value)}
                  placeholder="e.g. hey dictate, computer, transcribe"
                  className="text-xs"
                />
                <Button size="sm" onClick={handleSaveWakeWords}>
                  Save
                </Button>
              </div>
            </div>

            <div className="flex items-center justify-between gap-4">
              <div className="flex flex-col">
                <Label htmlFor="timeout-slider" className="text-xs font-semibold ">
                  Auto-Sleep Inactivity Timeout
                </Label>
                <span className="text-[11px] text-muted-foreground">
                  Puts handsfree back to sleep after silence
                </span>
              </div>
              <div className="flex items-center gap-3 w-48">
                <Slider
                  id="timeout-slider"
                  min={5}
                  max={120}
                  step={5}
                  value={settings?.handsfree_silence_timeout_sec ?? 30}
                  onChange={handleTimeoutChange}
                  className="flex-1"
                />
                <span className="w-10 text-right text-xs font-semibold tabular-nums">
                  {settings?.handsfree_silence_timeout_sec ?? 30}s
                </span>
              </div>
            </div>
          </div>
        )}
      </div>

      {/* --- Voice Actions & In-Place Editing Card --- */}
      <div className="flex flex-col gap-3 rounded-lg border border-border bg-card p-4">
        <div className="flex items-center justify-between gap-2">
          <div className="flex flex-col gap-1">
            <div className="flex items-center gap-2">
              <span className="text-sm font-semibold text-foreground">
                Voice commands
              </span>
              <Badge variant={settings?.voice_actions_enabled ? "default" : "outline"}>
                {settings?.voice_actions_enabled ? "Enabled" : "Off"}
              </Badge>
            </div>
            <p className="text-xs text-muted-foreground">
              Speak natural commands like <code className="bg-muted px-1">"scratch that"</code>, <code className="bg-muted px-1">"undo"</code>, <code className="bg-muted px-1">"new paragraph"</code>, or <code className="bg-muted px-1">"all caps &lt;phrase&gt;"</code>.
            </p>
          </div>
          <Switch
            id="voice-actions"
            checked={settings?.voice_actions_enabled ?? true}
            onCheckedChange={handleVoiceActionsChange}
          />
        </div>

        <div className="flex items-center justify-between pt-1">
          <Button
            size="sm"
            variant="outline"
            onClick={() => setShowVoiceActionsHelp(!showVoiceActionsHelp)}
            className="text-xs"
          >
            {showVoiceActionsHelp ? "Hide Voice Commands" : "View voice commands"}
          </Button>
        </div>

        {showVoiceActionsHelp && (
          <div className="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 gap-2.5 border-t border-border/40 pt-3 text-xs">
            <div className="flex flex-col gap-1 rounded border border-border/60 bg-muted/40 p-2.5">
              <span className="font-semibold text-foreground">Prompts</span>
              <ul className="list-disc pl-4 text-muted-foreground space-y-0.5">
                <li><code className="text-foreground font-semibold">"send prompt &lt;text&gt;"</code> / <code className="text-foreground font-semibold">"ask claude &lt;text&gt;"</code>: Type & auto-send to Claude/Cursor/ChatGPT/CLI</li>
                <li><code className="text-foreground font-semibold">"send"</code> / <code className="text-foreground font-semibold">"submit"</code>: Press Enter to submit prompt</li>
                <li><code className="text-foreground font-semibold">"stop process"</code> / <code className="text-foreground font-semibold">"cancel command"</code>: Ctrl+C interrupt</li>
              </ul>
            </div>

            <div className="flex flex-col gap-1 rounded border border-border/60 bg-muted/40 p-2.5">
              <span className="font-semibold text-foreground">Switching apps</span>
              <ul className="list-disc pl-4 text-muted-foreground space-y-0.5">
                <li><code className="text-foreground font-semibold">"switch to cursor"</code> / <code className="text-foreground font-semibold">"switch to code"</code></li>
                <li><code className="text-foreground font-semibold">"switch to terminal"</code> / <code className="text-foreground font-semibold">"switch to chrome"</code></li>
                <li><code className="text-foreground font-semibold">"switch to slack"</code> / <code className="text-foreground font-semibold">"switch to files"</code></li>
              </ul>
            </div>

            <div className="flex flex-col gap-1 rounded border border-border/60 bg-muted/40 p-2.5">
              <span className="font-semibold text-foreground">Search and tabs</span>
              <ul className="list-disc pl-4 text-muted-foreground space-y-0.5">
                <li><code className="text-foreground font-semibold">"search for &lt;query&gt;"</code> / <code className="text-foreground font-semibold">"google for &lt;query&gt;"</code></li>
                <li><code className="text-foreground font-semibold">"next tab"</code> / <code className="text-foreground font-semibold">"prev tab"</code> / <code className="text-foreground font-semibold">"close tab"</code></li>
                <li><code className="text-foreground font-semibold">"scroll down"</code> / <code className="text-foreground font-semibold">"scroll up"</code> (Page scroll)</li>
              </ul>
            </div>

            <div className="flex flex-col gap-1 rounded border border-border/60 bg-muted/40 p-2.5">
              <span className="font-semibold text-foreground">Undo and corrections</span>
              <ul className="list-disc pl-4 text-muted-foreground space-y-0.5">
                <li><code className="text-foreground font-semibold">"scratch that"</code> / <code className="text-foreground font-semibold">"undo"</code>: Reverts last text</li>
                <li><code className="text-foreground font-semibold">"delete word"</code>: Erases word before cursor</li>
                <li><code className="text-foreground font-semibold">"delete line"</code>: Clears current line</li>
                <li><code className="text-foreground font-semibold">"clear all"</code>: Empties document/input</li>
              </ul>
            </div>

            <div className="flex flex-col gap-1 rounded border border-border/60 bg-muted/40 p-2.5">
              <span className="font-semibold text-foreground">Case and formatting</span>
              <ul className="list-disc pl-4 text-muted-foreground space-y-0.5">
                <li><code className="text-foreground font-semibold">"camel case &lt;phrase&gt;"</code> → camelCase</li>
                <li><code className="text-foreground font-semibold">"snake case &lt;phrase&gt;"</code> → snake_case</li>
                <li><code className="text-foreground font-semibold">"all caps &lt;phrase&gt;"</code> → ALL CAPS</li>
                <li><code className="text-foreground font-semibold">"new line"</code> / <code className="text-foreground font-semibold">"new paragraph"</code> / <code className="text-foreground font-semibold">"bullet point"</code></li>
              </ul>
            </div>

            <div className="flex flex-col gap-1 rounded border border-border/60 bg-muted/40 p-2.5">
              <span className="font-semibold text-foreground">Handsfree and snippets</span>
              <ul className="list-disc pl-4 text-muted-foreground space-y-0.5">
                <li><code className="text-foreground font-semibold">"go to sleep"</code> / <code className="text-foreground font-semibold">"stop listening"</code></li>
                <li><code className="text-foreground font-semibold">"insert snippet &lt;name&gt;"</code>: Expands saved snippet</li>
                <li><code className="text-foreground font-semibold">"git status"</code> / <code className="text-foreground font-semibold">"clear terminal"</code>: Run at once in the Terminal input target</li>
                <li><code className="text-foreground font-semibold">"git push"</code> / <code className="text-foreground font-semibold">"git pull"</code>: Typed only. Say "send" to run</li>
              </ul>
            </div>
          </div>
        )}
      </div>

      {/* --- AI Voice Polish Card --- */}
      <div className="flex flex-col gap-3 rounded-lg border border-border bg-card p-4">
        <div className="flex items-center justify-between gap-2">
          <div className="flex flex-col gap-1">
            <div className="flex items-center gap-2">
              <span className="text-sm font-semibold text-foreground">
                AI voice polish
              </span>
              <Badge variant={polishProvider === "off" ? "outline" : "default"}>
                {POLISH_PROVIDERS[polishProvider]}
              </Badge>
            </div>
            <p className="text-xs text-muted-foreground">
              Removes filler words and false starts and fixes punctuation. If it fails, your words are inserted unchanged.
            </p>
          </div>

          <Select value={polishProvider} onValueChange={handlePolishProviderChange}>
            <SelectTrigger id="polish-provider" className="w-48" aria-label="Polish provider">
              <SelectValue>{POLISH_PROVIDERS[polishProvider]}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="off">Off</SelectItem>
              <SelectItem value="built_in">Built-in (on this computer)</SelectItem>
              <SelectItem value="local_server">Local server</SelectItem>
              <SelectItem value="groq">Groq (cloud)</SelectItem>
            </SelectContent>
          </Select>
        </div>

        {polishProvider === "groq" && (
          <p className="text-xs text-muted-foreground">
            Groq is a cloud service: the text of each dictation is sent to it.
          </p>
        )}
        {polishProvider !== "off" && (
          <div className="flex flex-col gap-3 border-t border-border/40 pt-3">
            <div className="flex items-center justify-between gap-2">
              <Label htmlFor="polish-mode" className="text-xs font-semibold ">
                Polish Output Mode
              </Label>
              <Select
                value={settings?.polish_mode ?? "clean"}
                onValueChange={handlePolishModeChange}
              >
                <SelectTrigger id="polish-mode" className="w-44">
                  <SelectValue>{settings?.polish_mode === "bullets" ? "Executive bullets" : "Clean and grammar"}</SelectValue>
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="clean">Clean and grammar</SelectItem>
                  <SelectItem value="bullets">Executive bullets</SelectItem>
                </SelectContent>
              </Select>
            </div>

            {polishProvider === "built_in" && <BuiltInPolishSettings />}

            {polishProvider === "local_server" && (
              <div className="flex flex-col gap-2.5 rounded border border-border/60 bg-muted/20 p-3">
                <Label htmlFor="local-url" className="text-xs font-semibold">
                  Server address
                </Label>
                <Input
                  id="local-url"
                  value={localUrlInput}
                  onChange={(e) => setLocalUrlInput(e.target.value)}
                  placeholder="http://localhost:11434/v1"
                  className="text-xs font-mono"
                />
                <Label htmlFor="local-model" className="text-xs font-semibold">
                  Model name
                </Label>
                <div className="flex items-center gap-2">
                  <Input
                    id="local-model"
                    value={localModelInput}
                    onChange={(e) => setLocalModelInput(e.target.value)}
                    placeholder="e.g. llama3.2"
                    className="text-xs font-mono"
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
                <p className="text-xs text-muted-foreground">
                  Any OpenAI-compatible server: Ollama, LM Studio or llama.cpp.
                </p>
                {!isLoopbackUrl(localUrlInput) && (
                  <p className="text-xs text-notice">
                    This address is not on this computer. The text of each dictation will be sent to it.
                  </p>
                )}
                {testLocalResult && (
                  <div className="rounded-md bg-positive-soft p-2 text-xs text-positive">
                    <strong>Test Output:</strong> {testLocalResult}
                  </div>
                )}
              </div>
            )}

            {polishProvider === "groq" && (
              <div className="flex flex-col gap-2.5 rounded border border-border/60 bg-muted/20 p-3">
                <div className="flex items-center justify-between">
                  <Label htmlFor="groq-key" className="text-xs font-semibold ">
                    Groq Cloud API Key
                  </Label>
                  <a
                    href="https://console.groq.com/keys"
                    target="_blank"
                    rel="noreferrer"
                    className="text-[11px] text-primary underline"
                  >
                    Get free API key ↗
                  </a>
                </div>
                <div className="flex items-center gap-2">
                  <Input
                    id="groq-key"
                    type="password"
                    value={groqKeyInput}
                    onChange={(e) => setGroqKeyInput(e.target.value)}
                    placeholder="gsk_..."
                    className="text-xs font-mono"
                  />
                  <Button size="sm" onClick={handleSaveGroqKey}>
                    Save Key
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={handleTestGroq}
                    disabled={testingGroq}
                  >
                    {testingGroq ? "Testing..." : "Test"}
                  </Button>
                </div>

                <div className="flex items-center justify-between gap-2 pt-1">
                  <Label htmlFor="groq-model" className="text-xs font-semibold">
                    Groq LLM Model
                  </Label>
                  <Select
                    value={settings?.groq_model ?? "llama-3.1-8b-instant"}
                    onValueChange={handleGroqModelChange}
                  >
                    <SelectTrigger id="groq-model" className="w-56">
                      <SelectValue>{settings?.groq_model ?? "llama-3.1-8b-instant"}</SelectValue>
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="llama-3.1-8b-instant">
                        Llama 3.1 8B Instant (Fastest)
                      </SelectItem>
                      <SelectItem value="llama-3.3-70b-versatile">
                        Llama 3.3 70B Versatile (Quality)
                      </SelectItem>
                    </SelectContent>
                  </Select>
                </div>

                {testGroqResult && (
                  <div className="rounded-md bg-positive-soft p-2 text-xs text-positive">
                    <strong>Test Output:</strong> {testGroqResult}
                  </div>
                )}
              </div>
            )}
          </div>
        )}
      </div>

      <ModesSettings />

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <div className="flex flex-col gap-2 sm:col-span-2">
          <Label htmlFor="input-target">Input target</Label>
          <Select
            value={settings?.input_target ?? "text"}
            onValueChange={handleInputTargetChange}
            disabled={savingInputTarget}
          >
            <SelectTrigger id="input-target" className="w-full">
              <SelectValue>{settings?.input_target === "terminal" ? "Shell (Bash, Zsh)" : "Text fields"}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="text">Text fields</SelectItem>
              <SelectItem value="terminal">Shell (Bash, Zsh)</SelectItem>
            </SelectContent>
          </Select>
          <p className="text-xs text-muted-foreground">
            Text fields use normal editing shortcuts. The shell profile uses terminal paste and readline
            line deletion for default Bash/Zsh editing; custom or vi key maps may differ.
          </p>
        </div>
        <div className="flex flex-col gap-2 sm:col-span-2">
          <Label htmlFor="insert-mode">After transcribing</Label>
          <Select
            value={insertMode}
            onValueChange={handleInsertModeChange}
          >
            <SelectTrigger id="insert-mode" className="w-full">
              <SelectValue>{insertMode === "clipboard" ? "Copy only" : "Paste into the app"}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="auto">Paste into the app</SelectItem>
              <SelectItem value="clipboard">Copy only</SelectItem>
            </SelectContent>
          </Select>
          {insertMode !== "clipboard" && (
            <div className="flex items-center justify-between gap-2 pt-1">
              <div className="flex flex-col gap-1">
                <Label htmlFor="restore-clipboard">Keep my clipboard</Label>
                <p className="text-xs text-muted-foreground">
                  Puts copied text back after pasting and asks clipboard history to skip dictations. Copied images and files are not restored.
                </p>
              </div>
              <Switch
                id="restore-clipboard"
                checked={settings?.restore_clipboard ?? true}
                onCheckedChange={handleRestoreClipboardChange}
              />
            </div>
          )}
          <p className="text-xs text-muted-foreground">
            To cancel a dictation, press Esc, click × on the dock or use the tray menu. Where Esc does not reach
            the app, as in most Wayland windows, bind a desktop shortcut to <code className="bg-muted px-1">opendictate --cancel</code>.
          </p>
        </div>

        <div className="flex flex-col gap-2">
          <Label htmlFor="mic">Microphone</Label>
          <Select value={mic ?? "default"} onValueChange={handleMicChange}>
            <SelectTrigger className="w-full" id="mic">
              <SelectValue>{micLabel(mic, mics)}</SelectValue>
            </SelectTrigger>
            <SelectContent className="w-full">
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
        </div>

        <div className="flex flex-col gap-2">
          <Label htmlFor="language">Language</Label>
          <Select
            value={language}
            onValueChange={handleLanguageChange}
            disabled={!languages.enabled}
          >
            <SelectTrigger className="w-full" id="language">
              <SelectValue>
                {language === "auto"
                  ? "Auto (system default)"
                  : languageName(language)}
              </SelectValue>
            </SelectTrigger>
            <SelectContent className="w-full">
              <SelectItem value="auto">Auto (system default)</SelectItem>
              {languageOptions.map((code) => (
                <SelectItem key={code} value={code}>
                  {languageName(code)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {languages.hint && (
            <p className="text-xs text-muted-foreground">{languages.hint}</p>
          )}
        </div>

        <div className="sm:col-span-2">
          <HotkeyCapture />
        </div>
      </div>

      <div className="flex items-center justify-between gap-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor="continuous">Continuous dictation</Label>
          <p className="text-xs text-muted-foreground">
            Keep listening after each phrase. Press the hotkey again to stop.
          </p>
        </div>
        <Switch
          id="continuous"
          checked={settings?.continuous ?? false}
          onCheckedChange={handleContinuousChange}
        />
      </div>

      <div className="flex items-center justify-between gap-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor="hold-to-talk">Hold-to-talk mode</Label>
          <p className="text-xs text-muted-foreground">
            {holdToTalkSupported
              ? "Hold your global hotkey while speaking and release to type. A quick tap starts a recording that runs until you press again."
              : "Not available on GNOME: its shortcuts only report a key press, so the hotkey toggles dictation."}
          </p>
        </div>
        <Switch
          id="hold-to-talk"
          checked={holdToTalkSupported && (settings?.hold_to_talk ?? false)}
          onCheckedChange={handleHoldToTalkChange}
          disabled={!holdToTalkSupported}
        />
      </div>

      <div className="flex items-center justify-between gap-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor="pause-media">Pause media while dictating</Label>
          <p className="text-xs text-muted-foreground">
            {IS_MAC
              ? "Pauses Music and Spotify while you record, and resumes them afterwards. macOS asks once for permission."
              : IS_LINUX
                ? "Pauses music and videos while you record (any player that shows in your media controls), and resumes them afterwards."
                : "Pauses music and videos while you record (any app in the Windows media controls), and resumes them afterwards."}
          </p>
        </div>
        <Switch
          id="pause-media"
          checked={settings?.pause_media ?? false}
          onCheckedChange={(enabled) => persistToggle("pause_media", enabled)}
        />
      </div>

      <div className="flex items-center justify-between gap-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor="keep-audio">Keep recordings</Label>
          <p className="text-xs text-muted-foreground">
            Saves the audio of each dictation on this computer, so you can play it or transcribe it
            again with another model from History. About 2 MB per minute. Deleting a History entry
            deletes its recording. Not kept for live (streaming) models, continuous dictation or
            Handsfree.
          </p>
        </div>
        <Switch
          id="keep-audio"
          checked={settings?.keep_audio ?? false}
          onCheckedChange={(enabled) => persistToggle("keep_audio", enabled)}
        />
      </div>

      {gpuBuild || vulkanBuild ? (
        <div className="flex items-center justify-between gap-2">
          <div className="flex flex-col gap-1">
            <Label htmlFor="gpu">GPU acceleration</Label>
            <p className="text-xs text-muted-foreground">
              {gpuBuild
                ? "Runs speech models on your NVIDIA GPU. Needs the NVIDIA driver, CUDA 12 and cuDNN 9."
                : "Runs Cohere Transcribe 2 on your GPU through Vulkan; other models use the CPU."}{" "}
              Falls back to the CPU when the GPU can't be used. Changes apply from the next
              dictation.
            </p>
          </div>
          <Select value={settings?.gpu || "auto"} onValueChange={handleGpuChange}>
            <SelectTrigger id="gpu" className="w-40">
              <SelectValue>
                {gpuModes.find((m) => m.value === (settings?.gpu || "auto"))?.label ?? "Auto"}
              </SelectValue>
            </SelectTrigger>
            <SelectContent>
              {gpuModes.map((m) => (
                <SelectItem key={m.value} value={m.value}>
                  {m.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      ) : (
        // CUDA builds are Linux-only for now: sherpa-onnx 2.0.3 publishes no
        // Windows CUDA archive.
        IS_LINUX && (
          <div className="flex items-center justify-between gap-2">
            <div className="flex flex-col gap-1">
              <Label>GPU acceleration</Label>
              <p className="text-xs text-muted-foreground">
                This version runs on the CPU. To use an NVIDIA GPU, install the CUDA build: the
                files ending in -cuda on the releases page, published from v0.4.2 onward.
              </p>
            </div>
            <Button
              size="sm"
              variant="outline"
              onClick={() =>
                openUrl(RELEASES_PAGE).catch((e) => toast.error(`Could not open the releases page: ${String(e)}`))
              }
            >
              Get the CUDA version
            </Button>
          </div>
        )
      )}

      <div className="flex items-center justify-between gap-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor="autostart">Start with system</Label>
          <p className="text-xs text-muted-foreground">
            Keep OpenDictate ready after you sign in.
          </p>
        </div>
        <Switch
          id="autostart"
          checked={settings?.autostart ?? false}
          onCheckedChange={handleAutostartChange}
        />
      </div>

      <div className="flex items-center justify-between gap-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor="spoken-punctuation">Spoken punctuation</Label>
          <p className="text-xs text-muted-foreground">
            Say “period”, “comma”, “question mark”, or “exclamation point” to insert punctuation.
          </p>
        </div>
        <Switch
          id="spoken-punctuation"
          checked={settings?.spoken_punctuation ?? false}
          onCheckedChange={handleSpokenPunctuationChange}
        />
      </div>

      <div className="flex flex-col gap-3">
        <div className="flex items-center justify-between gap-2">
          <div className="flex flex-col gap-1">
            <Label htmlFor="audio-feedback">Audio feedback</Label>
            <p className="text-xs text-muted-foreground">
              Play sounds when dictation starts, inserts text, or runs into an error.
            </p>
          </div>
          <Switch
            id="audio-feedback"
            checked={settings?.audio_feedback ?? false}
            onCheckedChange={handleAudioFeedbackChange}
          />
        </div>

        {settings?.audio_feedback && (
          <div className="flex flex-col gap-2 rounded border border-border/40 bg-card p-3">
            <div className="flex items-center justify-between gap-4">
              <Label htmlFor="audio-feedback-volume" className="shrink-0 text-xs">
                Sound Volume
              </Label>
              <Slider
                id="audio-feedback-volume"
                className="flex-1"
                min={0}
                max={100}
                value={Math.round((settings?.audio_feedback_volume ?? 0.5) * 100)}
                onChange={(v) => handleVolumeChange(v / 100)}
              />
              <span className="w-12 text-right text-xs font-semibold tabular-nums">
                {Math.round((settings?.audio_feedback_volume ?? 0.5) * 100)}%
              </span>
            </div>
            <div className="flex items-center gap-2 pt-1">
              <span className="text-[11px] font-semibold text-muted-foreground ">
                Test audio cues:
              </span>
              <Button size="sm" variant="outline" onClick={() => handlePlaySound("start")}>
                Start
              </Button>
              <Button size="sm" variant="outline" onClick={() => handlePlaySound("insert")}>
                Insert
              </Button>
              <Button size="sm" variant="outline" onClick={() => handlePlaySound("error")}>
                Error
              </Button>
            </div>
          </div>
        )}
      </div>

      <div className="mt-4 flex items-center justify-between border-t border-border pt-4">
        <div className="flex flex-col">
          <span className="text-xs font-semibold text-muted-foreground">
            Factory reset
          </span>
          <span className="text-[11px] text-muted-foreground">
            Restore default shortcuts, engine, and preferences.
          </span>
        </div>
        <Button variant="outline" className="text-destructive hover:bg-destructive hover:text-destructive-foreground" onClick={handleResetSettings}>
          Reset settings to default
        </Button>
      </div>
    </div>
  );
}
