import { useEffect } from "react";
import { create } from "zustand";
import * as api from "@/lib/api";

export interface ModelProgress {
  file: string;
  received: number;
  total: number;
  speedBytesPerSec?: number;
  etaSeconds?: number;
  lastUpdated?: number;
  lastSampleBytes?: number;
}

interface OpenDictateStore {
  level: number;
  overlayState: api.OverlayState | null;
  models: api.ModelsStatus | null;
  catalog: api.ModelInfo[];
  settings: api.Settings | null;
  history: api.HistoryEntry[];
  historyRevision: number;
  dictionary: api.DictEntry[];
  snippets: api.SnippetEntry[];
  recording: boolean;
  recordingBusy: boolean;
  recordingMode: api.RecordingMode | null;
  recordingFeedback: api.RecordingStatus["feedback"];
  recordingRevision: number;
  recordingGeneration: number;
  recordingOperation: number;
  mic: string | null;
  mics: api.MicDevice[];
  modelProgress: ModelProgress[];
  modelDownloads: string[];
  cancellingModels: string[];
  lastResult: api.TranscriptResult | null;
  stats: api.WordStats | null;
  partial: string;
  settingsRevision: number;
  hydrated: boolean;

  setLevel: (level: number) => void;
  setOverlayState: (overlayState: api.OverlayState) => void;
  setModels: (models: api.ModelsStatus) => void;
  setCatalog: (catalog: api.ModelInfo[]) => void;
  setSettings: (settings: api.Settings) => void;
  patchSettings: (patch: Partial<api.Settings>) => void;
  setHistory: (history: api.HistoryEntry[]) => void;
  applyHistoryChange: (change: api.HistoryChange) => void;
  refreshHistory: () => Promise<void>;
  setDictionary: (dictionary: api.DictEntry[]) => void;
  setSnippets: (snippets: api.SnippetEntry[]) => void;
  setRecording: (recording: boolean, feedback?: api.RecordingStatus["feedback"]) => void;
  startRecording: (mode: api.RecordingMode) => Promise<boolean>;
  stopRecording: () => Promise<api.TranscriptResult | null>;
  cancelRecording: () => Promise<void>;
  setMic: (mic: string | null) => void;
  setMics: (mics: api.MicDevice[]) => void;
  setModelProgress: (modelProgress: ModelProgress[]) => void;
  addModelProgress: (progress: ModelProgress) => void;
  removeModelProgress: (file: string) => void;
  clearModelProgress: (file?: string) => void;
  setPartial: (text: string) => void;
  refreshStats: () => Promise<void>;

  refreshModels: () => Promise<void>;
  refreshModelState: () => Promise<void>;
  /** Resolves to whether the model is installed; false if the user cancelled. */
  downloadModel: (id: string) => Promise<boolean>;
  cancelModel: (id: string) => Promise<void>;
  finishModel: (id: string) => void;
  refreshCatalog: (force?: boolean) => Promise<void>;
  refreshAll: () => Promise<void>;
}

type RefreshGroup = "settings" | "data" | "mic" | "mics";

/** Orders overlapping `refreshAll` calls; see there. */
const refreshSequence: { issued: number; applied: Record<RefreshGroup, number> } = {
  issued: 0,
  applied: { settings: 0, data: 0, mic: 0, mics: 0 },
};

let catalogRequest: Promise<void> | undefined;
let catalogSequence = 0;
let historySequence = 0;
let statsSequence = 0;
let modelsSequence = 0;
const HISTORY_PAGE = 500;

export function selectCurrentModel(state: OpenDictateStore): api.ModelInfo | undefined {
  const selected = state.models?.selected_model;
  if (selected && selected.id === state.settings?.stt_model) return selected;
  return state.catalog.find((model) => model.id === state.settings?.stt_model);
}

export function useModelCatalog(enabled = true) {
  useEffect(() => {
    if (enabled) useStore.getState().refreshCatalog().catch(() => {});
  }, [enabled]);
}

export const useStore = create<OpenDictateStore>()((set, get) => ({
  level: 0,
  overlayState: null,
  models: null,
  catalog: [],
  settings: null,
  settingsRevision: 0,
  history: [],
  historyRevision: 0,
  dictionary: [],
  snippets: [],
  recording: false,
  recordingBusy: false,
  recordingMode: null,
  recordingFeedback: null,
  recordingRevision: 0,
  recordingGeneration: 0,
  recordingOperation: 0,
  mic: null,
  mics: [],
  modelProgress: [],
  modelDownloads: [],
  cancellingModels: [],
  lastResult: null,
  stats: null,
  partial: "",
  hydrated: false,

  setLevel: (level) => set({ level }),
  setOverlayState: (overlayState) => set({ overlayState }),
  setModels: (models) => set({ models }),
  setCatalog: (catalog) => set({ catalog }),
  setSettings: (settings) =>
    set((state) => ({ settings, settingsRevision: state.settingsRevision + 1 })),
  // Merges a single change into the settings that are current *at write
  // time*. Writing a whole snapshot back would revert a change another
  // handler made while this one was in flight.
  patchSettings: (patch) =>
    set((state) => {
      if (!state.settings) return state;
      return {
        settings: { ...state.settings, ...patch },
        settingsRevision: state.settingsRevision + 1,
      };
    }),
  setHistory: (history) => set((state) => ({ history, historyRevision: state.historyRevision + 1 })),
  applyHistoryChange: (change) => set((state) => {
    const historyRevision = state.historyRevision + 1;
    if (change.kind === "inserted") {
      const entry = change.entry;
      const history = state.history.filter((row) => row.id !== entry.id);
      const index = history.findIndex((row) => row.id < entry.id);
      history.splice(index === -1 ? history.length : index, 0, entry);
      return { history: history.slice(0, HISTORY_PAGE), historyRevision };
    }
    const history = state.history.map((entry) => {
      if (entry.id !== change.id) return entry;
      return change.kind === "audio"
        ? { ...entry, has_audio: true }
        : { ...entry, text: change.text };
    });
    return { history, historyRevision };
  }),
  refreshHistory: async () => {
    const seq = ++historySequence;
    while (seq === historySequence) {
      const revision = get().historyRevision;
      const history = await api.getHistory();
      if (seq !== historySequence) return;
      if (revision === get().historyRevision) {
        set({ history });
        return;
      }
      // A delta arrived after the request. Retry the snapshot instead of
      // reverting the new row, its text, or its audio status.
    }
  },
  setDictionary: (dictionary) => set({ dictionary }),
  setSnippets: (snippets) => set({ snippets }),
  setRecording: (recording, feedback) => set((state) => ({
    recording,
    // A cancelled session never emits its final zero, and a stale level would
    // count as signal in the next microphone test.
    level: recording ? state.level : 0,
    recordingMode: recording
      ? (feedback ? (feedback === "test" ? "test" : "dictate") : state.recordingMode ?? "dictate")
      : null,
    recordingFeedback: recording ? feedback ?? null : null,
    recordingRevision: state.recordingRevision + 1,
    recordingGeneration: state.recordingGeneration + (recording && !state.recording ? 1 : 0),
  })),
  startRecording: async (mode) => {
    if (get().recordingBusy || get().recording) return false;
    const operation = get().recordingOperation + 1;
    const revision = get().recordingRevision;
    set({ recordingBusy: true, recordingOperation: operation, recordingMode: mode });
    try {
      await api.startRecording(mode);
      if (get().recordingOperation !== operation) return false;
      if (get().recordingRevision === revision) get().setRecording(true);
      return get().recording;
    } catch (error) {
      // Always clear the mode on a failed start. A native event that landed
      // while the start was in flight bumps the revision, and skipping the
      // reset would leave `recordingMode` latched on "test" — which keeps the
      // Record button and the microphone test permanently disabled.
      if (get().recordingOperation === operation) set({ recordingMode: null });
      throw error;
    } finally {
      if (get().recordingOperation === operation) set({ recordingBusy: false });
    }
  },
  stopRecording: async () => {
    if (get().recordingBusy || !get().recording) return null;
    const operation = get().recordingOperation + 1;
    const revision = get().recordingRevision;
    const mode = get().recordingMode;
    const generation = get().recordingGeneration;
    const lastResult = get().lastResult;
    set({ recordingBusy: true, recordingOperation: operation });
    try {
      const result = await api.stopRecording();
      if (get().recordingOperation !== operation || get().recordingGeneration !== generation) return null;
      if (get().recordingRevision === revision) get().setRecording(false);
      // A transcript event may already have published this result. Never
      // replace a newer session or a newer transcript with an IPC response.
      if (mode !== "test" && !get().recording && result?.text && get().lastResult === lastResult) {
        set({ lastResult: result });
      }
      return result;
    } finally {
      if (get().recordingOperation === operation) set({ recordingBusy: false });
    }
  },
  cancelRecording: async () => {
    const operation = get().recordingOperation + 1;
    const revision = get().recordingRevision;
    set({ recordingBusy: true, recordingOperation: operation });
    try {
      await api.cancelRecording();
      if (get().recordingOperation === operation && get().recordingRevision === revision) {
        get().setRecording(false);
      }
    } finally {
      if (get().recordingOperation === operation) set({ recordingBusy: false });
    }
  },
  setMic: (mic) => {
    refreshSequence.applied.mic = ++refreshSequence.issued;
    set({ mic });
  },
  setMics: (mics) => {
    refreshSequence.applied.mics = ++refreshSequence.issued;
    set({ mics });
  },
  setModelProgress: (modelProgress) => set({ modelProgress }),
  removeModelProgress: (file) =>
    set((state) => ({
      modelProgress: state.modelProgress.filter((p) => p.file !== file),
    })),
  clearModelProgress: (file) =>
    set((state) => ({
      modelProgress: file
        ? state.modelProgress.filter((p) => p.file !== file)
        : [],
    })),
  addModelProgress: (progress) =>
    set((state) => {
      const existing = state.modelProgress.find((p) => p.file === progress.file);
      const now = Date.now();
      // A restarted download starts from 0 again: drop the stale speed/ETA
      // from the previous attempt instead of carrying it over.
      if (existing && progress.received < existing.received) {
        const rest = state.modelProgress.filter((p) => p.file !== progress.file);
        return {
          modelProgress: [
            ...rest,
            {
              ...progress,
              lastUpdated: now,
              lastSampleBytes: progress.received,
              speedBytesPerSec: 0,
              etaSeconds: undefined,
            },
          ],
        };
      }

      let speedBytesPerSec = existing?.speedBytesPerSec;
      let etaSeconds = existing?.etaSeconds;
      let lastUpdated = existing?.lastUpdated ?? now;
      let lastSampleBytes = existing?.lastSampleBytes ?? (existing?.received ?? progress.received);

      if (existing && existing.lastUpdated && now > existing.lastUpdated) {
        const dt = (now - existing.lastUpdated) / 1000;
        if (dt >= 0.25) {
          const sampleBytes = existing.lastSampleBytes ?? existing.received;
          const db = progress.received - sampleBytes;
          if (db >= 0) {
            const currentSpeed = db / dt;
            // Smooth speed with exponential moving average (60% previous, 40% current)
            speedBytesPerSec =
              existing.speedBytesPerSec && existing.speedBytesPerSec > 0
                ? existing.speedBytesPerSec * 0.6 + currentSpeed * 0.4
                : currentSpeed;
            if (speedBytesPerSec > 0 && progress.total > progress.received) {
              etaSeconds = Math.max(1, Math.round((progress.total - progress.received) / speedBytesPerSec));
            }
          }
          lastUpdated = now;
          lastSampleBytes = progress.received;
        }
      } else {
        lastUpdated = now;
        lastSampleBytes = progress.received;
      }

      const rest = state.modelProgress.filter((p) => p.file !== progress.file);
      return {
        modelProgress: [
          ...rest,
          {
            ...progress,
            speedBytesPerSec,
            etaSeconds,
            lastUpdated,
            lastSampleBytes,
          },
        ],
      };
    }),

  setPartial: (text) => set({ partial: text }),

  refreshModels: async () => {
    const seq = ++modelsSequence;
    const models = await api.getModelsStatus();
    if (seq === modelsSequence) set({ models });
  },

  refreshModelState: async () => {
    await Promise.all([
      get().refreshModels(),
      get().catalog.length > 0 || catalogRequest ? get().refreshCatalog(true) : undefined,
    ]);
  },

  finishModel: (id) => set((state) => ({
    modelDownloads: state.modelDownloads.filter((file) => file !== id),
    cancellingModels: state.cancellingModels.filter((file) => file !== id),
    modelProgress: state.modelProgress.filter((progress) => progress.file !== id && progress.file !== "silero-vad-v4" && progress.file !== "silero_vad"),
  })),

  downloadModel: async (id) => {
    if (get().modelDownloads.includes(id)) throw new Error("This model is already installing");
    set((state) => ({ modelDownloads: [...state.modelDownloads, id] }));
    try {
      // Resolves after extraction and required dependencies, not at 100% bytes.
      await api.ensureModel(id);
      return true;
    } catch (error) {
      if (get().cancellingModels.includes(id)) return false;
      throw error;
    } finally {
      // A dependency may have changed even if installation was cancelled or failed.
      await get().refreshModelState().catch(() => {});
      get().finishModel(id);
      // VAD may be installed as a dependency of this model.
      get().removeModelProgress("silero-vad-v4");
      get().removeModelProgress("silero_vad");
    }
  },

  cancelModel: async (id) => {
    if (get().cancellingModels.includes(id)) return;
    // Only an in-flight installation can be cancelled. A dependency such as
    // the VAD model is not registered separately, so cancelling it would
    // never be acknowledged and the "cancelling" state would never clear.
    if (!get().modelDownloads.includes(id)) return;
    set((state) => ({ cancellingModels: [...state.cancellingModels, id] }));
    try {
      await api.cancelModelDownload(id);
      // Cancellation only flags the worker; its terminal event/ensureModel
      // settlement clears the busy state after disk cleanup has finished.
    } catch (error) {
      set((state) => ({ cancellingModels: state.cancellingModels.filter((file) => file !== id) }));
      throw error;
    }
  },

  refreshStats: async () => {
    const seq = ++statsSequence;
    const stats = await api.getWordStats();
    if (seq === statsSequence) set({ stats });
  },

  refreshCatalog: (force = false) => {
    if (catalogRequest && !force) return catalogRequest;
    const seq = ++catalogSequence;
    catalogRequest = api.getModelsCatalog().then((catalog) => {
      if (seq === catalogSequence) set({ catalog });
    }).finally(() => {
      if (seq === catalogSequence) catalogRequest = undefined;
    });
    return catalogRequest;
  },

  refreshAll: async () => {
    // Fetch settings independently and always apply it, so a failure in any
    // other call (stats, history, etc.) can't block the UI from reflecting
    // the real backend state.
    //
    // Overlapping refreshes (a settings save while the app opens, two quick
    // saves) can settle out of order. Each refresh takes a sequence number,
    // and each group of results is applied only when no newer refresh has
    // applied that group already, so an old snapshot can never restore
    // deleted history or revert newer state.
    const seq = ++refreshSequence.issued;
    const isNewest = (group: RefreshGroup) => {
      if (seq < refreshSequence.applied[group]) return false;
      refreshSequence.applied[group] = seq;
      return true;
    };
    const revision = get().settingsRevision;
    const recordingRevision = get().recordingRevision;
    // Microphones come from the audio server, which can hang: they are
    // fetched on their own so a slow listing never holds back the rest.
    const micsDone = Promise.all([
      api.listMics().then((mics) => {
        if (isNewest("mics")) set({ mics });
      }).catch(() => {}),
      api.getMic().then((mic) => {
        if (isNewest("mic")) set({ mic });
      }).catch(() => {}),
    ]);
    const settings = await api.getSettings().catch(() => null);
    if (settings && get().settingsRevision === revision && isNewest("settings")) set({ settings });
    const [dictionary, snippets, recordingStatus] = await Promise.all([
      api.getDictionary().catch(() => null),
      api.listSnippets().catch(() => null),
      api.getRecordingStatus().catch(() => null),
      get().refreshModels().catch(() => {}),
      get().refreshHistory().catch(() => {}),
      get().refreshStats().catch(() => {}),
    ]);
    if (isNewest("data")) {
      if (recordingStatus && get().recordingRevision === recordingRevision) {
        const { recording, feedback } = recordingStatus;
        if (get().recording !== recording || (recording && get().recordingFeedback !== feedback)) {
          get().setRecording(recording, feedback);
        }
      }
      set({
        ...(dictionary && { dictionary }),
        ...(snippets && { snippets }),
        hydrated: true,
      });
    }
    await micsDone;
  },
}));
