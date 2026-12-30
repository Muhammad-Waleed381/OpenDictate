import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface ModelsStatus {
  stt_ready: boolean;
  selected_model?: ModelInfo | null;
  vad_ready: boolean;
  caption_ready: boolean;
  kws_ready: boolean;
  gpu_mode: string;
  gpu_active: boolean;
  /** True in the CUDA build; the standard build can only use the CPU. */
  gpu_build?: boolean;
  /** True when the GGUF models (Cohere Transcribe 2) can run on a Vulkan GPU. */
  vulkan_build?: boolean;
  /**
   * The execution provider the loaded STT engine really runs on ("cpu",
   * "cuda", "coreml", "vulkan"); null before an engine has loaded. Absent
   * from older backends, so callers fall back to `gpu_mode`.
   */
  active_provider?: string | null;
  streaming_rtf_x100: number;
}

export interface ModelInfo {
  id: string;
  name: string;
  kind: "stt" | "vad" | "caption" | "kws" | "llm";
  engine_key: string | null;
  company?: string | null;
  size_bytes: number;
  disk_bytes: number;
  installed: boolean;
  available: boolean;
  streaming: boolean;
  /** ISO 639 codes the model transcribes; empty means any language. */
  languages?: string[];
  /** The model detects the spoken language by itself. */
  language_auto?: boolean;
  /** The model honours the Language setting. */
  language_forced?: boolean;
  /** Installed from an archive the catalog has replaced; download to update. */
  outdated?: boolean;
}

export type DockVisibility = "always" | "while_dictating" | "never";

export type DockPosition =
  | "bottom_right"
  | "bottom_center"
  | "bottom_left"
  | "top_right"
  | "top_left"
  | "custom";

export interface Settings {
  gpu?: string;
  hotkey: string;
  mic: string | null;
  engine: string;
  language: string;
  onboarded: boolean;
  stt_model: string;
  insert_mode: string;
  input_target: "text" | "terminal";
  heatmap_color: string;
  vad_sensitivity: number;
  tinyasr_live?: boolean;
  continuous: boolean;
  hold_to_talk: boolean;
  autostart: boolean;
  spoken_punctuation: boolean;
  audio_feedback: boolean;
  audio_feedback_volume: number;
  handsfree_mode: boolean;
  wake_words: string;
  handsfree_silence_timeout_sec: number;
  voice_actions_enabled: boolean;
  polish_provider: "off" | "groq" | "local_server" | "built_in";
  /** The Models tab language model the built-in polish runs. */
  builtin_polish_model?: string;
  restore_clipboard?: boolean;
  local_polish_url?: string;
  local_polish_model?: string;
  polish_mode: "clean" | "bullets";
  groq_api_key?: string | null;
  groq_model?: string | null;
  dock_position?: DockPosition;
  dock_visibility?: DockVisibility;
  check_updates?: boolean;
  /** Per-application polish, used when AI voice polish is on. */
  modes?: Mode[];
  /** "Make this more formal" rewrites the selected text. */
  edit_by_voice?: boolean;
  /** Pause music and videos while recording. */
  pause_media?: boolean;
  /** Keep the audio of each dictation in History. */
  keep_audio?: boolean;
}

export type ModeStyle = "default" | "clean" | "bullets" | "raw" | "custom";

export interface Mode {
  id: string;
  name: string;
  enabled: boolean;
  /** Application names or window-title words; case is ignored. */
  apps: string[];
  style: ModeStyle;
  /** The instructions of a custom mode. */
  prompt: string;
  use_clipboard: boolean;
  press_enter: boolean;
}

export interface ActiveApp {
  name: string;
  title: string;
}

export type SettingsPatch = Partial<
  Pick<
    Settings,
    | "gpu"
    | "hotkey"
    | "engine"
    | "language"
    | "stt_model"
    | "insert_mode"
    | "input_target"
    | "heatmap_color"
    | "vad_sensitivity"
    | "tinyasr_live"
    | "continuous"
    | "hold_to_talk"
    | "autostart"
    | "spoken_punctuation"
    | "audio_feedback"
    | "audio_feedback_volume"
    | "handsfree_mode"
    | "wake_words"
    | "handsfree_silence_timeout_sec"
    | "voice_actions_enabled"
    | "restore_clipboard"
    | "local_polish_url"
    | "local_polish_model"
    | "builtin_polish_model"
    | "polish_provider"
    | "polish_mode"
    | "groq_api_key"
    | "groq_model"
    | "dock_position"
    | "dock_visibility"
    | "check_updates"
    | "modes"
    | "edit_by_voice"
    | "pause_media"
    | "keep_audio"
  >
>;

export interface HistoryEntry {
  id: number;
  text: string;
  created_at: string;
  duration_ms: number;
  source: string;
  /** The recording was kept, so it can be played or transcribed again. */
  has_audio?: boolean;
}

export type HistoryChange =
  | { kind: "inserted"; entry: HistoryEntry }
  | { kind: "text"; id: number; text: string }
  | { kind: "audio"; id: number };

export interface DictEntry {
  id: number;
  word: string;
  created_at: string;
}

export interface SnippetEntry {
  id: number;
  trigger: string;
  text: string;
  created_at: string;
}

export interface TranscriptResult {
  text: string;
  duration_ms: number;
  injected?: boolean;
  copied?: boolean;
  error?: string;
  /** Set when the last inserted text was undone outside Home. */
  undone?: boolean;
}

export interface DayWords {
  day: string;
  words: number;
}

export interface WordStats {
  daily: DayWords[];
  total_words: number;
  total_sessions: number;
  streak_days: number;
  best_day: string | null;
  best_words: number;
}

export type OverlayStateValue =
  | "listening"
  | "recording"
  | "transcribing"
  | "inserted"
  | "error"
  | "hidden";

export interface OverlayState {
  state: OverlayStateValue;
  message?: string;
}

export interface AudioLevelPayload {
  rms: number;
}

export interface ModelProgressPayload {
  file: string;
  received: number;
  total: number;
}

export interface ModelsReadyPayload { file?: string }

export interface TranscriptPayload {
  text: string;
  injected: boolean;
  copied?: boolean;
  error?: string;
  duration_ms?: number;
}

export interface PartialPayload {
  text: string;
  streaming: boolean;
}

export interface MicDevice {
  id: string;
  label: string;
}

export type RecordingMode = "dictate" | "test";

export interface UpdateInfo {
  current_version: string;
  latest_version: string;
  update_available: boolean;
  /** True when this copy can download and install the update itself. */
  can_install?: boolean;
  download_size?: number | null;
}

export interface UpdateProgress {
  stage: "downloading" | "verifying" | "installing";
  downloaded: number;
  total: number;
}

/** Downloads, checks and installs the newest release, then restarts the app. */
export function installUpdate(): Promise<void> {
  return invoke("install_update");
}

export function onUpdateProgress(cb: (p: UpdateProgress) => void): Promise<UnlistenFn> {
  return listen<UpdateProgress>("update-progress", (event) => cb(event.payload));
}

export function checkForUpdate(): Promise<UpdateInfo> {
  return invoke<UpdateInfo>("check_for_update");
}

export function openUpdatePage(): Promise<void> {
  return invoke("open_update_page");
}

export function listMics(): Promise<MicDevice[]> {
  return invoke<MicDevice[]>("list_mics");
}

export function getMic(): Promise<string | null> {
  return invoke<string | null>("get_mic");
}

export function setMic(name: string): Promise<void> {
  return invoke<void>("set_mic", { name });
}

export function getModelsStatus(): Promise<ModelsStatus> {
  return invoke<ModelsStatus>("models_status");
}

export function benchmarkStreaming(): Promise<void> {
  return invoke<void>("benchmark_streaming");
}

export function onModelsStatusChanged(cb: () => void): Promise<UnlistenFn> {
  return listen<unknown>("models-status-changed", cb);
}

export function getModelsCatalog(): Promise<ModelInfo[]> {
  return invoke<ModelInfo[]>("models_catalog");
}

export function ensureModel(id: string): Promise<void> {
  return invoke<void>("ensure_model", { id });
}

export function cancelModelDownload(id: string): Promise<void> {
  return invoke<void>("cancel_model_download", { id });
}

export function playTestSound(event: string, volume?: number): Promise<void> {
  return invoke<void>("play_test_sound", { event, volume });
}

export function resetSettings(): Promise<Settings> {
  return invoke<Settings>("reset_settings");
}

export function removeModel(id: string): Promise<void> {
  return invoke<void>("remove_model", { id });
}

export function startRecording(mode: RecordingMode): Promise<void> {
  return invoke<void>("start_recording", { mode });
}

export function stopRecording(): Promise<TranscriptResult> {
  return invoke<TranscriptResult>("stop_recording");
}

export function cancelRecording(): Promise<void> {
  return invoke<void>("cancel_recording");
}

export interface RecordingStatus {
  recording: boolean;
  feedback?: "test" | "live" | "pauses" | "after_stop" | null;
}

export function getRecordingStatus(): Promise<RecordingStatus> {
  return invoke<RecordingStatus>("is_recording");
}

export function moveDock(grab: [number, number], touch: [number, number] | null): Promise<void> {
  return invoke<void>("move_dock", { grab, touch });
}

export function finishDockDrag(shift: number): Promise<void> {
  return invoke<void>("finish_dock_drag", { shift });
}

export function getSettings(): Promise<Settings> {
  return invoke<Settings>("get_settings");
}

export function setSettings(settings: SettingsPatch): Promise<void> {
  return invoke<void>("set_settings", { settings });
}

export function completeOnboarding(): Promise<void> {
  return invoke<void>("complete_onboarding");
}

export function getHistory(): Promise<HistoryEntry[]> {
  return invoke<HistoryEntry[]>("get_history");
}

/** Entries older than `beforeId`, newest first, one page at a time. */
export function getHistoryBefore(beforeId: number): Promise<HistoryEntry[]> {
  return invoke<HistoryEntry[]>("get_history_before", { beforeId });
}

/** Searches all history, not only the loaded page. */
export function searchHistory(query: string, beforeId?: number): Promise<HistoryEntry[]> {
  return invoke<HistoryEntry[]>("search_history", { query, beforeId });
}

export function deleteHistory(id: number): Promise<void> {
  return invoke<void>("delete_history", { id });
}

export function updateHistory(id: number, text: string): Promise<void> {
  return invoke<void>("update_history", { id, text });
}

export function clearHistory(): Promise<void> {
  return invoke<void>("clear_history");
}

/** The kept recording of a history entry, as WAV bytes. */
export function getHistoryAudio(id: number): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("get_history_audio", { id });
}

/** Transcribes a kept recording again; returns the entry's new text. */
export function reprocessHistory(id: number, modelId?: string | null): Promise<string> {
  return invoke<string>("reprocess_history", { id, modelId: modelId ?? null });
}

export function lastActiveApp(): Promise<ActiveApp | null> {
  return invoke<ActiveApp | null>("last_active_app");
}

/** The focused application after `delayMs`, so the user can switch to it. */
export function detectActiveApp(delayMs: number): Promise<ActiveApp | null> {
  return invoke<ActiveApp | null>("detect_active_app", { delayMs });
}

export function getDictionary(): Promise<DictEntry[]> {
  return invoke<DictEntry[]>("get_dictionary");
}

/** False if the term was already in the dictionary. */
export function addDictionaryWord(word: string): Promise<boolean> {
  return invoke<boolean>("add_dictionary_word", { word });
}

export async function addDictionaryWords(words: Iterable<string>): Promise<number> {
  let added = 0;
  for (const word of words) {
    if (await addDictionaryWord(word)) added++;
  }
  return added;
}

export function removeDictionaryWord(word: string): Promise<void> {
  return invoke<void>("remove_dictionary_word", { word });
}

export function listSnippets(): Promise<SnippetEntry[]> {
  return invoke<SnippetEntry[]>("list_snippets");
}

export function addSnippet(trigger: string, text: string): Promise<void> {
  return invoke<void>("add_snippet", { trigger, text });
}

export function updateSnippet(id: number, trigger: string, text: string): Promise<void> {
  return invoke<void>("update_snippet", { id, trigger, text });
}

export function removeSnippet(id: number): Promise<void> {
  return invoke<void>("remove_snippet", { id });
}

export function importSnippets(contents: string): Promise<number> {
  return invoke<number>("import_snippets", { contents });
}

export function holdToTalkSupported(): Promise<boolean> {
  return invoke<boolean>("hold_to_talk_supported");
}

export function exportDictionary(): Promise<string> {
  return invoke<string>("export_dictionary");
}

export function exportSnippets(): Promise<string> {
  return invoke<string>("export_snippets");
}

export function pasteClipboard(text: string): Promise<void> {
  return invoke<void>("paste_clipboard", { text });
}

export function testSnippet(text: string): Promise<void> {
  return invoke<void>("test_snippet", { text });
}

export function copyText(text: string): Promise<void> {
  return invoke<void>("copy_text", { text });
}

export function undoLastInsert(): Promise<void> {
  return invoke<void>("undo_last_insert");
}

export function toggleHandsfree(enabled: boolean): Promise<void> {
  return invoke<void>("toggle_handsfree", { enabled });
}

export function testGroqApiKey(apiKey: string, model?: string): Promise<string> {
  return invoke<string>("test_groq_api_key", { apiKey, model });
}

export function testLocalPolish(url: string, model: string): Promise<string> {
  return invoke<string>("test_local_polish", { url, model });
}

export function testBuiltinPolish(model: string): Promise<string> {
  return invoke<string>("test_builtin_polish", { model });
}

export function warmupModel(engineKey: string): Promise<void> {
  return invoke<void>("warmup_model", { engineKey });
}

export function getWordStats(): Promise<WordStats> {
  return invoke<WordStats>("word_stats");
}

export function resetWordStats(): Promise<void> {
  return invoke<void>("reset_word_stats");
}

export type ExportKind = "json" | "csv";

export function exportHistory(kind: ExportKind): Promise<string> {
  return invoke<string>("export_history", { kind });
}

export function onOverlayState(
  cb: (payload: OverlayState) => void
): Promise<UnlistenFn> {
  return listen<OverlayState>("overlay-state", (event) => cb(event.payload));
}

export function onAudioLevel(
  cb: (payload: AudioLevelPayload) => void
): Promise<UnlistenFn> {
  return listen<AudioLevelPayload>("audio-level", (event) => cb(event.payload));
}

export function onModelProgress(
  cb: (payload: ModelProgressPayload) => void
): Promise<UnlistenFn> {
  return listen<ModelProgressPayload>("model-progress", (event) =>
    cb(event.payload)
  );
}

export function onModelsReady(
  cb: (payload: ModelsReadyPayload) => void
): Promise<UnlistenFn> {
  return listen<ModelsReadyPayload>("models-ready", (event) => cb(event.payload));
}

export function onModelCancelled(
  cb: (payload: { file: string }) => void
): Promise<UnlistenFn> {
  return listen<{ file: string }>("model-cancelled", (event) => cb(event.payload));
}

export function onModelError(
  cb: (payload: { file: string; error: string }) => void
): Promise<UnlistenFn> {
  return listen<{ file: string; error: string }>("model-error", (event) =>
    cb(event.payload)
  );
}

export function onTranscript(
  cb: (payload: TranscriptPayload) => void
): Promise<UnlistenFn> {
  return listen<TranscriptPayload>("transcript", (event) => cb(event.payload));
}

/** Emitted when Undo ran from the tray or by voice, clearing the undo slot. */
export function onLastInsertUndone(cb: () => void): Promise<UnlistenFn> {
  return listen<unknown>("last-insert-undone", () => cb());
}

export function onDictationError(
  cb: (payload: { message: string }) => void,
): Promise<UnlistenFn> {
  return listen<{ message: string }>("dictation-error", (e) => cb(e.payload));
}

export function onHistoryUpdated(cb: (change: HistoryChange) => void): Promise<UnlistenFn> {
  return listen<HistoryChange>("history-updated", (event) => cb(event.payload));
}

export function onPartial(
  cb: (payload: PartialPayload) => void
): Promise<UnlistenFn> {
  return listen<PartialPayload>("partial", (event) => cb(event.payload));
}

/// Emitted whenever a user dictation session opens or closes on the backend
/// (hotkey toggle, hold-to-talk, UI button). The frontend store's `recording`
/// flag must mirror this or the header shows "Idle" while the hotkey records.
export function onRecordingChanged(
  cb: (payload: RecordingStatus) => void
): Promise<UnlistenFn> {
  return listen<RecordingStatus>("recording-changed", (event) =>
    cb(event.payload)
  );
}

/** Emitted by the backend after a settings change, whichever window made it. */
export function onSettingsChanged(cb: () => void): Promise<UnlistenFn> {
  return listen<unknown>("settings-changed", () => cb());
}

export function onDockPosition(
  cb: (pos: Settings["dock_position"]) => void
): Promise<UnlistenFn> {
  return listen<Settings["dock_position"]>("dock-position", (event) =>
    cb(event.payload)
  );
}
