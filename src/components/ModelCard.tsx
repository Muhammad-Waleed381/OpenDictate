import { Fragment, useEffect, useRef, useState } from "react";
import type { ComponentType, ReactNode } from "react";
import { useStore, type ModelProgress as ProgressEntry } from "@/lib/store";
import * as api from "@/lib/api";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/segmented";
import { Input } from "@/components/ui/input";
import { Progress } from "@/components/ui/progress";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirm-dialog";
import { Send, AudioLines, Box, Captions, Check, Download, Loader2, RefreshCw, Search, Trash2, WandSparkles, X } from "lucide-react";
import { formatBytes, cn } from "@/lib/utils";
import { languageName } from "@/lib/languageNames";
import { DEFAULT_POLISH_MODEL } from "@/components/BuiltInPolish";

function modelSize(model: { installed: boolean; disk_bytes: number; size_bytes: number }): number | null {
  if (model.installed && Number.isFinite(model.disk_bytes) && model.disk_bytes > 0) {
    return model.disk_bytes;
  }
  if (Number.isFinite(model.size_bytes) && model.size_bytes > 0) {
    return model.size_bytes;
  }
  return null;
}

function progressPercent(received: number, total: number): number {
  if (!Number.isFinite(received) || !Number.isFinite(total) || total <= 0) return 0;
  return Math.min(100, Math.round((received / total) * 100));
}

const SECTION_HINTS: Record<"streaming" | "non-streaming", string> = {
  streaming:
    "These models type while you speak. Best for fast back-and-forth dictation.",
  "non-streaming":
    "These models transcribe after you stop speaking. Best for longer recordings and accuracy.",
};

const SECTION_LABELS: Record<"streaming" | "non-streaming", string> = {
  streaming: "While you speak",
  "non-streaming": "After you stop",
};

const RECOMMENDED: Record<string, string> = {
  "parakeet-tdt-ctc-110m-int8": "Recommended · balanced default",
  "whisper-turbo-en": "Recommended · high accuracy",
  "nemo-streaming-fastconformer-ctc-en-80ms": "Recommended · speed",
};

/** What a speech model understands, in a few words; null when unknown. */
export function languageSummary(model: api.ModelInfo): string | null {
  if (model.kind !== "stt" || !model.languages) return null;
  const codes = model.languages;
  if (model.engine_key === "tinyasr" && codes.length > 1) return "Auto language detection";
  if (codes.length === 0) return model.language_auto ? "Many languages" : null;
  if (codes.length === 1 && codes[0] === "en") return "English";
  if (codes.length === 1) return "1 language";
  return `${codes.length} languages${model.language_auto ? ", detected automatically" : ""}`;
}

export function NvidiaLogo({ className = "size-3.5" }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      <path d="M8.948 7.37c-.368.188-.8.472-1.28.852C6.46 9.176 5.37 10.74 5.37 12.35c0 1.25.688 2.378 1.83 3.013.25.138.48.232.7.286-.34-.53-.526-1.16-.526-1.832 0-1.895 1.54-3.435 3.435-3.435.534 0 1.036.126 1.487.345.545-.584.97-1.33 1.233-2.18-.846-.66-2.92-1.428-4.59-1.178zm6.54 3.738c-.378.89-1.002 1.62-1.78 2.096.347.45.556 1.01.556 1.62 0 1.44-1.17 2.61-2.61 2.61-.43 0-.834-.108-1.19-.294.49.262 1.05.414 1.65.414 1.89 0 3.43-1.54 3.43-3.43 0-1.13-.55-2.13-1.39-2.75l1.33-.266zm-4.71-6.14c-4.47.53-8.03 4.23-8.32 8.87-.29 4.63 2.76 8.78 7.23 9.87 4.46 1.08 9.07-1.14 10.96-5.27-2.6 3.49-7.01 4.79-11.02 3.25-4-1.54-6.3-5.74-5.46-9.98.84-4.25 4.64-7.37 8.97-7.42 1.23-.01 2.45.24 3.58.74-1.74-.29-4.32-.32-5.94.27v-.33z" />
    </svg>
  );
}

export function OpenAiLogo({ className = "size-3.5" }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      <path d="M22.282 9.821a5.985 5.985 0 0 0-.516-4.91 6.046 6.046 0 0 0-6.51-2.9A6.065 6.065 0 0 0 4.981 4.18a5.985 5.985 0 0 0-3.998 2.9 6.046 6.046 0 0 0 .743 7.097 5.98 5.98 0 0 0 .51 4.911 6.051 6.051 0 0 0 6.515 2.9A5.985 5.985 0 0 0 13.26 24a6.056 6.056 0 0 0 5.772-4.206 5.99 5.99 0 0 0 3.997-2.9 6.056 6.056 0 0 0-.747-7.073zM13.26 22.43a4.476 4.476 0 0 1-2.876-1.04l.141-.081 4.779-2.758a.795.795 0 0 0 .392-.681v-6.737l2.02 1.168a.071.071 0 0 1 .038.052v5.583a4.504 4.504 0 0 1-4.494 4.494zM3.6 18.304a4.47 4.47 0 0 1-.535-3.014l.142.085 4.783 2.759a.771.771 0 0 0 .78 0l5.843-3.369v2.332a.08.08 0 0 1-.033.062L9.74 19.95a4.5 4.5 0 0 1-6.14-1.646zM2.34 8.937a4.485 4.485 0 0 1 2.366-1.973V12.6a.766.766 0 0 0 .388.677l5.815 3.355-2.02 1.168a.076.076 0 0 1-.071 0l-4.83-2.786A4.504 4.504 0 0 1 2.34 8.937zm16.597 3.855l-5.833-3.387L15.119 8.24a.076.076 0 0 1 .071 0l4.83 2.791a4.494 4.494 0 0 1-.676 8.105v-5.678a.79.79 0 0 0-.407-.666zm2.01-3.023l-.141-.085-4.774-2.782a.776.776 0 0 0-.785 0L9.409 10.27V7.934a.08.08 0 0 1 .033-.061l4.84-2.796a4.5 4.5 0 0 1 6.669 4.689v.004zM8.308 14.898L6.289 13.73a.076.076 0 0 1-.038-.057V8.09a4.5 4.5 0 0 1 7.37-3.454l-.142.08L8.7 7.475a.79.79 0 0 0-.392.681zm1.096-3.465l3.447-1.988 3.445 1.988v3.978l-3.445 1.988-3.447-1.988z" />
    </svg>
  );
}

export function MetaLogo({ className = "size-3.5" }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      <path d="M12 9.09c-.93-1.54-2.37-2.49-4.04-2.49-3.22 0-5.96 2.87-5.96 6.4 0 3.51 2.74 6.4 5.96 6.4 1.75 0 3.24-1.04 4.04-2.49.8 1.45 2.29 2.49 4.04 2.49 3.22 0 5.96-2.89 5.96-6.4 0-3.53-2.74-6.4-5.96-6.4-1.67 0-3.11.95-4.04 2.49zm-4.04 8.01c-2.02 0-3.7-1.87-3.7-4.1 0-2.22 1.68-4.1 3.7-4.1 1.71 0 3.19 1.34 3.65 3.14-.38 1.48-1.67 3.06-3.65 3.06zm8.08 0c-1.98 0-3.27-1.58-3.65-3.06.46-1.8 1.94-3.14 3.65-3.14 2.02 0 3.7 1.88 3.7 4.1 0 2.23-1.68 4.1-3.7 4.1z" />
    </svg>
  );
}

export function CohereLogo({ className = "size-3.5" }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      <path d="M12 2C6.477 2 2 6.477 2 12c0 2.414.856 4.629 2.285 6.365l.08.093A9.957 9.957 0 0 0 12 22c5.523 0 10-4.477 10-10S17.523 2 12 2zm-4.8 5.6a4.4 4.4 0 0 1 7.218 3.398c-.01 1.847-1.157 3.447-2.83 4.015A4.402 4.402 0 0 1 7.2 11.2a4.38 4.38 0 0 1 0-3.6z" />
      <circle cx="12" cy="12" r="3.2" />
    </svg>
  );
}

export function CompanyLogo({ company, className = "size-3.5" }: { company: string; className?: string }) {
  const norm = company.trim().toLowerCase();
  if (norm === "telegram") return <Send className={className} aria-hidden />;
  if (norm.includes("nvidia")) return <NvidiaLogo className={className} />;
  if (norm.includes("openai") || norm.includes("whisper")) return <OpenAiLogo className={className} />;
  if (norm.includes("meta")) return <MetaLogo className={className} />;
  if (norm.includes("cohere")) return <CohereLogo className={className} />;
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <circle cx="12" cy="12" r="10" />
      <path d="M12 16v-4" />
      <path d="M12 8h.01" />
    </svg>
  );
}

/** Shared by every mounted ModelCard so cancelling a batch survives a tab switch. */
let bulkDownloadRun = 0;

export function ModelCard() {
  const catalog = useStore((s) => s.catalog);
  const settings = useStore((s) => s.settings);
  const modelProgress = useStore((s) => s.modelProgress);
  const modelsStatus = useStore((s) => s.models);
  const recording = useStore((s) => s.recording || s.recordingBusy);
  const startingDownloads = useStore((s) => s.modelDownloads);
  const cancellingDownloads = useStore((s) => s.cancellingModels);
  const [downloadAllStatus, setDownloadAllStatus] = useState<{
    current: number;
    total: number;
    name: string;
  } | null>(null);
  const cancelAllRef = useRef(false);
  const [error, setError] = useState<string | null>(null);
  const [searchQuery, setSearchQuery] = useState("");
  const [selectedCompany, setSelectedCompany] = useState<string | null>(null);
  const [tinyPack, setTinyPack] = useState("");
  const active = catalog.find((m) => m.id === settings?.stt_model);
  const activeView = active?.streaming || (active?.engine_key === "tinyasr" && settings?.tinyasr_live)
    ? "streaming" : "non-streaming";
  const [view, setView] = useState<"streaming" | "non-streaming">(activeView);

  const isModelDownloading = (id: string) =>
    startingDownloads.includes(id) || modelProgress.some((p) => p.file === id);

  const isModelCancelling = (id: string) => cancellingDownloads.includes(id);

  const anyDownloading = modelProgress.length > 0 || startingDownloads.length > 0;

  // The initial state above runs before the catalog is loaded (it starts as
  // []), so the tab defaulted to "non-streaming" even when the active model
  // was streaming. Re-sync once the catalog/settings arrive.
  // The catalog gets a new array after every refresh, so depending on it would
  // switch the user's tab whenever a download finished.
  useEffect(() => {
    if (active) setView(activeView);
  }, [active?.id, activeView]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;

    api.onModelError((payload) => {
      setError(payload.error);
      toast.error(`Model download failed: ${payload.error}`);
    }).then((fn) => {
      if (cancelled) {
        fn();
      } else {
        unlisten = fn;
      }
    }).catch(() => {});

    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, []);

  const handleDownload = async (id: string) => {
    setError(null);
    try {
      await useStore.getState().downloadModel(id);
    } catch (e) {
      // The model-error listener above has already raised the toast.
      setError(String(e));
    }
  };

  const handleCancelDownload = async (id: string) => {
    bulkDownloadRun += 1;
    cancelAllRef.current = true;
    try {
      await useStore.getState().cancelModel(id);
    } catch (e) {
      toast.error(`Could not cancel download: ${String(e)}`);
    }
  };

  const handleDownloadAll = async () => {
    const missing = visibleModels.filter((m) => m.available && !m.installed);
    if (missing.length === 0) return;
    const run = ++bulkDownloadRun;
    cancelAllRef.current = false;
    setError(null);
    for (let i = 0; i < missing.length; i++) {
      if (cancelAllRef.current || run !== bulkDownloadRun) break;
      const model = missing[i];
      setDownloadAllStatus({ current: i + 1, total: missing.length, name: model.name });
      try {
        const installed = await useStore.getState().downloadModel(model.id);
        if (!installed || cancelAllRef.current || run !== bulkDownloadRun) break;
      } catch (e) {
        if (!cancelAllRef.current && run === bulkDownloadRun) {
          setError(String(e));
          toast.error(`Failed downloading ${model.name}: ${String(e)}`);
        }
        setDownloadAllStatus(null);
        return;
      }
    }
    setDownloadAllStatus(null);
    await useStore.getState().refreshAll();
  };

  const handleCancelAll = async () => {
    bulkDownloadRun += 1;
    cancelAllRef.current = true;
    const store = useStore.getState();
    const activeFiles = new Set([...store.modelDownloads, ...store.modelProgress.map((p) => p.file)]);
    for (const id of activeFiles) {
      await handleCancelDownload(id).catch(() => {});
    }
  };

  const handleUse = async (modelId: string, engineKey: string) => {
    if (useStore.getState().recording || useStore.getState().recordingBusy || isModelDownloading(modelId)) return;
    try {
      await api.setSettings({
        engine: engineKey, stt_model: modelId,
        ...(engineKey === "tinyasr" && { tinyasr_live: view === "streaming" }),
      });
      if (engineKey === "tinyasr") setTinyPack(modelId);
      await useStore.getState().refreshAll();
      api.warmupModel(engineKey).catch(() => {});
    } catch (e) {
      setError(String(e));
    }
  };

  const handleUseForPolish = async (modelId: string) => {
    try {
      await api.setSettings({ polish_provider: "built_in", builtin_polish_model: modelId });
      await useStore.getState().refreshAll();
      toast.success("AI voice polish now uses this model");
    } catch (e) {
      setError(String(e));
    }
  };

  const handleDelete = async (id: string) => {
    if (useStore.getState().recording || useStore.getState().recordingBusy || isModelDownloading(id)) return;
    const isModelInUse = settings?.stt_model === id;
    const ok = await confirmDialog({
      title: isModelInUse ? "Delete active model in use?" : "Delete model?",
      description: isModelInUse
        ? `“${id}” is currently selected for dictation. If deleted, you will need to choose another model before dictating.`
        : `“${id}” will be removed from disk.`,
      confirmLabel: "Delete",
      destructive: true,
    });
    if (!ok) return;
    if (useStore.getState().recording || useStore.getState().recordingBusy || isModelDownloading(id)) return;
    try {
      await api.removeModel(id);
      toast.success(`Deleted ${id}`);
      await useStore.getState().refreshModelState();
    } catch (e) {
      toast.error(String(e));
    }
  };

  const sttModels = catalog.filter((m) => m.kind === "stt");
  const polishModels = catalog.filter((m) => m.kind === "llm");
  const polishModelId = settings?.builtin_polish_model || DEFAULT_POLISH_MODEL;
  const captionModel = catalog.find((m) => m.kind === "caption");
  const captionProgress = captionModel ? modelProgress.find((p) => p.file === captionModel.id) : undefined;
  const captionBusy = captionModel ? isModelDownloading(captionModel.id) : false;
  const captionCancelling = captionModel ? isModelCancelling(captionModel.id) : false;
  const q = searchQuery.trim().toLowerCase();

  const COMPANY_ORDER = ["NVIDIA", "Telegram", "OpenAI", "Meta", "Cohere", "Next-gen Kaldi", "Silero"];
  const availableCompanies = Array.from(
    new Set(
      sttModels
        .map((m) => m.company)
        .filter((c): c is string => Boolean(c))
    )
  ).sort((a, b) => {
    const ia = COMPANY_ORDER.indexOf(a);
    const ib = COMPANY_ORDER.indexOf(b);
    if (ia !== -1 && ib !== -1) return ia - ib;
    if (ia !== -1) return -1;
    if (ib !== -1) return 1;
    return a.localeCompare(b);
  });

  const tabModels = sttModels
    .filter((m) => m.engine_key === "tinyasr" || m.streaming === (view === "streaming"))
    .filter((m) => (selectedCompany ? m.company === selectedCompany : true));

  const matches = q
    ? tabModels.filter(
        (m) =>
          m.name.toLowerCase().includes(q) ||
          m.id.toLowerCase().includes(q) ||
          (m.engine_key ?? "").toLowerCase().includes(q) ||
          (m.company ?? "").toLowerCase().includes(q) ||
          (m.engine_key === "tinyasr" && m.languages?.some((code) =>
            code.toLowerCase() === q || languageName(code).toLowerCase().includes(q)))
      )
    : tabModels;
  // Both modes share one installation. Bulk download includes only the displayed pack.
  const packs = matches.filter((m) => m.engine_key === "tinyasr");
  const pack = packs.find((m) => m.id === tinyPack)
    ?? packs.find((m) => isModelDownloading(m.id))
    ?? packs.find((m) => m.id === settings?.stt_model)
    ?? packs.find((m) => m.installed)
    ?? packs.find((m) => m.id === "tinyasr-en-ru-uk")
    ?? packs[0];
  const visibleModels = matches.filter((m) => m.engine_key !== "tinyasr" || m === pack);
  const missingCount = visibleModels.filter((m) => m.available && !m.installed).length;
  const otherTab = view === "streaming" ? "non-streaming" : "streaming";
  const otherTabMatches = q
    ? sttModels
        .filter((m) => m.engine_key !== "tinyasr" && m.streaming === (otherTab === "streaming"))
        .filter((m) => (selectedCompany ? m.company === selectedCompany : true))
        .filter(
          (m) =>
            m.name.toLowerCase().includes(q) ||
            m.id.toLowerCase().includes(q) ||
            (m.engine_key ?? "").toLowerCase().includes(q) ||
            (m.company ?? "").toLowerCase().includes(q)
        ).length
    : 0;

  const sortedModels = [...visibleModels].sort((a, b) => Number(b.installed) - Number(a.installed));
  const firstAvailable = sortedModels.findIndex((m) => !m.installed);
  const hasInstalled = sortedModels.some((m) => m.installed);

  const regular = sttModels.filter((m) => m.engine_key !== "tinyasr");
  const grouped = Number(regular.length !== sttModels.length);
  const viewCounts = {
    streaming: regular.filter((m) => m.streaming).length + grouped,
    "non-streaming": regular.filter((m) => !m.streaming).length + grouped,
  };
  const installedCount = sortedModels.filter((m) => m.installed).length;

  // Download all lives in the "Available to download" heading. If a search
  // hides that heading mid-run, the progress and Cancel all drop below the list.
  const bulk = downloadAllStatus ? (
    <div className="flex flex-wrap items-center gap-2">
      <span className="text-xs font-medium tabular-nums text-muted-foreground">
        Downloading {downloadAllStatus.current} of {downloadAllStatus.total} ({downloadAllStatus.name})…
      </span>
      <Button size="sm" variant="outline" className={CANCEL_CLASS} onClick={handleCancelAll}>
        Cancel all
      </Button>
    </div>
  ) : missingCount > 0 ? (
    <Button size="sm" variant="ghost" onClick={handleDownloadAll} disabled={anyDownloading}>
      <Download aria-hidden />
      Download all missing ({missingCount})
    </Button>
  ) : null;

  const updateAction = (model: api.ModelInfo) => {
    if (isModelDownloading(model.id)) {
      return <CancelButton cancelling={isModelCancelling(model.id)} onClick={() => handleCancelDownload(model.id)} />;
    }
    if (!model.outdated || !model.available) return null;
    return (
      <Button
        size="sm"
        variant="outline"
        title="Update this model and install any missing runtime"
        onClick={() => handleDownload(model.id)}
        disabled={recording || anyDownloading}
      >
        <RefreshCw aria-hidden />
        Update
      </Button>
    );
  };

  const listRows: ReactNode[] = [];
  sortedModels.forEach((model, i) => {
    if (i === 0 && hasInstalled) {
      listRows.push(
        <ListHeading key="h-installed" count={installedCount}>
          On this computer
        </ListHeading>
      );
    }
    if (i === firstAvailable) {
      listRows.push(
        <ListHeading key="h-available" count={sortedModels.length - installedCount} action={bulk}>
          Available to download
        </ListHeading>
      );
    }
    const progress = modelProgress.find((p) => p.file === model.id);
    const isActive =
      model.engine_key != null && settings?.engine === model.engine_key && settings?.stt_model === model.id &&
      (model.engine_key !== "tinyasr" || Boolean(settings.tinyasr_live) === (view === "streaming"));
    const busy = isModelDownloading(model.id);
    const cancelling = isModelCancelling(model.id);
    const recommended = RECOMMENDED[model.id];
    const languages = languageSummary(model);
    const slowParakeet =
      model.id === "parakeet-unified-en-0.6b-int8-streaming-560ms" &&
      !modelsStatus?.gpu_active &&
      (modelsStatus?.streaming_rtf_x100 ?? 0) > 150;

    if (model === pack) {
      listRows.push(
        <label key="tinyasr-pack" className="flex flex-wrap items-center gap-3 px-4 py-3 text-sm">
          TinyASR language pack
          <select className="min-w-0 max-w-full rounded-md border border-border bg-background px-2 py-1"
            value={pack.id} onChange={(event) => setTinyPack(event.target.value)}>
            {packs.map((m) => (
              <option key={m.id} value={m.id}>
                {m.name.replace("TinyASR · ", "")}
                {isModelDownloading(m.id) ? " · Downloading" : m.installed ? " · Installed" : ""}
              </option>
            ))}
          </select>
          <span className="text-xs text-muted-foreground">
            {pack.languages?.length === 1 ? "Single-language pack." : "Auto detects speech within this pack."}
            {" "}One download covers both modes.
          </span>
        </label>
      );
    }
    listRows.push(
      <ModelRow
        key={model.id}
        glyph={<ModelGlyph company={model.company} />}
        name={model.name}
        tag={recommended && <RecommendedTag text={recommended} />}
        meta={[model.company, languages]}
        size={modelSize(model)}
        installed={model.installed}
        active={isActive}
        dim={!model.available}
        actions={
          model.installed ? (
            <>
              {updateAction(model)}
              <DeleteButton onClick={() => handleDelete(model.id)} disabled={recording || busy} />
              {!model.available ? (
                <StatusPill>Not available on this computer</StatusPill>
              ) : model.engine_key != null && isActive ? (
                <InUse />
              ) : (
                <Button
                  size="sm"
                  variant="outline"
                  className="min-w-16"
                  onClick={() => handleUse(model.id, model.engine_key!)}
                  disabled={recording || busy || model.engine_key == null}
                >
                  Use
                </Button>
              )}
            </>
          ) : model.available ? (
            busy ? (
              <CancelButton cancelling={cancelling} onClick={() => handleCancelDownload(model.id)} />
            ) : (
              <Button size="sm" variant="outline" onClick={() => handleDownload(model.id)} disabled={anyDownloading}>
                <Download aria-hidden />
                Download
              </Button>
            )
          ) : (
            <StatusPill>Not available on this computer</StatusPill>
          )
        }
      >
        {slowParakeet && (
          <p className="text-xs leading-relaxed text-notice">
            The Parakeet CPU benchmark was slower than real time. Live captions may be delayed; other models and GPU
            performance have not been measured.
          </p>
        )}
        <DownloadProgress progress={progress} busy={busy} cancelling={cancelling} />
      </ModelRow>
    );
  });

  return (
    <div className="flex flex-col gap-10">
      <ModelSection id="stt" title="Speech-to-text" icon={AudioLines} description={SECTION_HINTS[view]}>
        <div className="flex flex-col gap-3">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <Segmented
              tone="brand"
              label="Model type"
              value={view}
              onChange={setView}
              className="[&_button]:h-9 [&_button]:px-4 [&_button]:text-[13px]"
              options={(["non-streaming", "streaming"] as const).map((tab) => ({
                value: tab,
                name: SECTION_LABELS[tab],
                label: (
                  <>
                    {SECTION_LABELS[tab]}
                    <span className="ml-1.5 tabular-nums opacity-60">{viewCounts[tab]}</span>
                  </>
                ),
              }))}
            />
            <div className="relative flex min-w-52 flex-1 items-center sm:max-w-80">
              <Search className="pointer-events-none absolute left-3.5 size-4 text-muted-foreground" aria-hidden />
              <Input
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder="Filter models"
                aria-label="Filter models"
                className="h-9 rounded-full pr-10 pl-10 text-[13px] shadow-[0_1px_2px_rgb(26_18_64/0.06)] hover:border-foreground/25 focus-visible:border-brand focus-visible:ring-3 focus-visible:ring-brand/15"
              />
              {searchQuery && (
                <button
                  type="button"
                  onClick={() => setSearchQuery("")}
                  className="absolute right-2 flex size-6 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                  aria-label="Clear search"
                >
                  <X className="size-3.5" aria-hidden />
                </button>
              )}
            </div>
          </div>
          {availableCompanies.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5" role="toolbar" aria-label="Filter by company">
              <button
                type="button"
                aria-pressed={selectedCompany === null}
                onClick={() => setSelectedCompany(null)}
                className={companyPillClass(selectedCompany === null)}
              >
                All
              </button>
              {availableCompanies.map((comp) => {
                const isSelected = selectedCompany === comp;
                return (
                  <button
                    key={comp}
                    type="button"
                    aria-pressed={isSelected}
                    onClick={() => setSelectedCompany(isSelected ? null : comp)}
                    className={companyPillClass(isSelected)}
                  >
                    <CompanyLogo company={comp} className="size-3.5 shrink-0" />
                    <span>{comp}</span>
                  </button>
                );
              })}
            </div>
          )}
        </div>

        {(tabModels.length > 0 || (searchQuery.trim() && catalog.length > 0)) &&
          (sortedModels.length > 0 ? (
            <div className="@container panel flex flex-col divide-y divide-border overflow-hidden">{listRows}</div>
          ) : (
            <div className="flex flex-col items-center gap-3 rounded-[18px] border border-dashed border-border px-6 py-10 text-center">
              <Search className="size-5 text-muted-foreground" aria-hidden />
              <p className="text-sm text-muted-foreground">
                No models match “<span className="font-semibold text-foreground">{searchQuery}</span>”
              </p>
              <div className="flex flex-wrap items-center justify-center gap-2">
                <Button variant="outline" size="sm" onClick={() => setSearchQuery("")}>
                  Clear search
                </Button>
                {otherTabMatches > 0 && (
                  <Button variant="ghost" size="sm" onClick={() => setView(otherTab)}>
                    Show {otherTabMatches} in “{SECTION_LABELS[otherTab]}”
                  </Button>
                )}
              </div>
            </div>
          ))}

        {firstAvailable === -1 && bulk && <div className="flex justify-end px-1">{bulk}</div>}

        {error && (
          <div role="alert" className="rounded-xl bg-destructive/10 px-4 py-3 text-[13px] text-destructive">
            {error}
          </div>
        )}
      </ModelSection>

      {captionModel && (
        <ModelSection
          id="captions"
          title="Live captions"
          icon={Captions}
          description="Powers live captions during dictation and works with every model. Downloaded automatically at startup when missing."
        >
          <div className="@container panel flex flex-col overflow-hidden">
            <ModelRow
              glyph={<ModelGlyph company={captionModel.company} />}
              name={captionModel.name}
              meta={["Built-in"]}
              size={modelSize(captionModel)}
              installed={captionModel.installed}
              actions={
                captionModel.installed ? (
                  updateAction(captionModel) ?? (
                    <StatusPill tone="positive">
                      <Check className="size-3.5" strokeWidth={2.5} aria-hidden />
                      Ready
                    </StatusPill>
                  )
                ) : captionBusy ? (
                  <CancelButton
                    cancelling={captionCancelling}
                    title="Cancel download"
                    onClick={() => handleCancelDownload(captionModel.id)}
                  />
                ) : (
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => handleDownload(captionModel.id)}
                    disabled={anyDownloading}
                  >
                    <Download aria-hidden />
                    Download
                  </Button>
                )
              }
            >
              <DownloadProgress progress={captionProgress} busy={captionBusy} cancelling={captionCancelling} />
            </ModelRow>
          </div>
        </ModelSection>
      )}

      {polishModels.length > 0 && (
        <ModelSection
          id="polish-models"
          title="AI polish models"
          icon={WandSparkles}
          description="Small language models that tidy up what you said. They run on this computer through llama.cpp, which downloads with the first model."
        >
          <div className="@container panel flex flex-col divide-y divide-border overflow-hidden">
            {polishModels.map((model) => {
              const progress = modelProgress.find((p) => p.file === model.id);
              const busy = isModelDownloading(model.id);
              const cancelling = isModelCancelling(model.id);
              const inUse = settings?.polish_provider === "built_in" && polishModelId === model.id;
              return (
                <ModelRow
                  key={model.id}
                  glyph={<ModelGlyph company={model.company} />}
                  name={model.name}
                  meta={[model.company]}
                  size={modelSize(model)}
                  installed={model.installed}
                  active={inUse}
                  dim={!model.available}
                  actions={
                    model.installed ? (
                      <>
                        {updateAction(model)}
                        <DeleteButton onClick={() => handleDelete(model.id)} disabled={recording || busy} />
                        {!model.available ? (
                          <StatusPill>Not available on this computer</StatusPill>
                        ) : inUse ? (
                          <InUse />
                        ) : (
                          <Button size="sm" variant="outline" onClick={() => handleUseForPolish(model.id)} disabled={busy}>
                            Use for polish
                          </Button>
                        )}
                      </>
                    ) : !model.available ? (
                      <StatusPill>Not available on this computer</StatusPill>
                    ) : busy ? (
                      <CancelButton cancelling={cancelling} onClick={() => handleCancelDownload(model.id)} />
                    ) : (
                      <Button size="sm" variant="outline" onClick={() => handleDownload(model.id)} disabled={anyDownloading}>
                        <Download aria-hidden />
                        Download
                      </Button>
                    )
                  }
                >
                  <DownloadProgress progress={progress} busy={busy} cancelling={cancelling} />
                </ModelRow>
              );
            })}
          </div>
        </ModelSection>
      )}
    </div>
  );
}

type Icon = ComponentType<{ className?: string; "aria-hidden"?: boolean }>;

/** A titled group on the Models page, styled like a Settings section. */
function ModelSection({
  id,
  title,
  icon: IconComponent,
  description,
  children,
}: {
  id: string;
  title: string;
  icon: Icon;
  description?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section aria-labelledby={`${id}-title`} className="flex flex-col gap-3.5">
      <div className="flex flex-col gap-1 px-1">
        <h2 id={`${id}-title`} className="flex items-center gap-2.5 font-wide text-lg font-bold text-foreground">
          <IconComponent className="size-[18px] shrink-0 text-brand" aria-hidden />
          {title}
        </h2>
        {description && <p className="max-w-[80ch] text-[13px] text-muted-foreground">{description}</p>}
      </div>
      {children}
    </section>
  );
}

/** The maker's logo, or a plain box for makers without one. */
export function ModelGlyph({ company, className = "size-5" }: { company?: string | null; className?: string }) {
  const norm = (company ?? "").toLowerCase();
  const known = ["nvidia", "openai", "whisper", "meta", "cohere"].some((k) => norm.includes(k));
  return known ? <CompanyLogo company={company!} className={className} /> : <Box className={className} aria-hidden />;
}

/**
 * One model: logo, name and details, then its size in a right-aligned column
 * (folded into the details when the list is narrow), then its actions.
 * Progress and notes go in `children`, under the name.
 */
function ModelRow({
  glyph,
  name,
  tag,
  meta,
  size,
  installed,
  active = false,
  dim = false,
  actions,
  children,
}: {
  glyph: ReactNode;
  name: string;
  tag?: ReactNode;
  meta: (string | null | undefined)[];
  size: number | null;
  installed: boolean;
  active?: boolean;
  dim?: boolean;
  actions: ReactNode;
  children?: ReactNode;
}) {
  const sizeText = size !== null ? formatBytes(size) : "Size unknown";
  const sizeNote = size === null ? null : installed ? "on disk" : "download";
  return (
    <div
      className={cn(
        "grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-4 gap-y-3 px-5 py-3.5 transition-colors duration-150 ease-fluid @2xl:grid-cols-[auto_minmax(0,1fr)_6.5rem_auto]",
        active ? "bg-brand/[0.06]" : dim ? "bg-muted/40" : "hover:bg-brand/[0.025]"
      )}
    >
      <span className={cn("flex size-5 items-center justify-center", active ? "text-brand" : "text-muted-foreground")}>
        {glyph}
      </span>
      <div className="flex min-w-0 flex-col gap-1">
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
          <span className="text-[15px] font-semibold text-foreground">{name}</span>
          {tag}
        </div>
        <p className="min-w-0 text-[13px] text-muted-foreground">
          <MetaList items={meta} tail={<span className="tabular-nums">{sizeText}{sizeNote && ` ${sizeNote}`}</span>} />
        </p>
      </div>
      <div className="hidden flex-col items-end text-right @2xl:flex">
        <span className="text-[13px] font-semibold tabular-nums text-foreground">{sizeText}</span>
        {sizeNote && <span className="text-[11px] text-muted-foreground">{sizeNote}</span>}
      </div>
      <div className="flex shrink-0 items-center justify-end gap-1.5 justify-self-end @2xl:min-w-[8.75rem]">{actions}</div>
      {children && <div className="col-[2/-1] empty:hidden">{children}</div>}
    </div>
  );
}

const CANCEL_CLASS = "hover:border-destructive/45 hover:text-destructive hover:shadow-none";

function CancelButton({ cancelling, onClick, title }: { cancelling: boolean; onClick: () => void; title?: string }) {
  return (
    <Button size="sm" variant="outline" className={CANCEL_CLASS} title={title} disabled={cancelling} onClick={onClick}>
      {cancelling ? <Loader2 className="animate-spin" aria-hidden /> : <X aria-hidden />}
      {cancelling ? "Cancelling…" : "Cancel"}
    </Button>
  );
}

function DeleteButton({ onClick, disabled }: { onClick: () => void; disabled: boolean }) {
  return (
    <Button
      size="icon-sm"
      variant="ghost"
      aria-label="Delete"
      title="Delete model"
      className="size-8 border-transparent text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
      onClick={onClick}
      disabled={disabled}
    >
      <Trash2 aria-hidden />
    </Button>
  );
}

function RecommendedTag({ text }: { text: string }) {
  const [lead, ...rest] = text.split(" · ");
  return (
    <span className="inline-flex items-center gap-1 rounded-full bg-positive-soft px-2 py-0.5 text-[11px] font-semibold text-positive">
      {lead}
      {rest.length > 0 && <span className="font-medium opacity-80">· {rest.join(" · ")}</span>}
    </span>
  );
}

function StatusPill({ children, tone = "muted" }: { children: ReactNode; tone?: "muted" | "positive" }) {
  return (
    <span
      className={cn(
        "inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-xs font-semibold whitespace-nowrap",
        tone === "positive" ? "bg-positive-soft text-positive" : "bg-muted text-muted-foreground"
      )}
    >
      {children}
    </span>
  );
}

function companyPillClass(selected: boolean): string {
  return `inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-full border px-3.5 text-xs font-semibold transition-[transform,box-shadow,background-color,border-color,color] duration-200 ease-fluid active:scale-[0.96] motion-reduce:transform-none ${
    selected
      ? "border-transparent bg-foreground text-background shadow-[0_6px_14px_-8px_rgb(26_18_64/0.7)]"
      : "border-border bg-card text-muted-foreground shadow-[0_1px_2px_rgb(26_18_64/0.06)] hover:-translate-y-px hover:border-brand/45 hover:text-brand"
  }`;
}

function ListHeading({ children, count, action }: { children: ReactNode; count: number; action?: ReactNode }) {
  return (
    <div className="flex min-h-14 flex-wrap items-center justify-between gap-x-4 gap-y-2 bg-muted/50 px-5 py-2.5">
      <h3 className="flex items-center gap-2 font-wide text-[15px] font-bold text-foreground">
        {children}
        <span className="rounded-full bg-card px-2 py-px font-sans text-[11px] font-semibold tabular-nums text-muted-foreground ring-1 ring-border">
          {count}
        </span>
      </h3>
      {action}
    </div>
  );
}

/**
 * Details separated by middle dots. Each detail stays on one line and carries
 * the dot after it, so a wrapped line never starts with a dot. `tail` shows
 * only while the row is narrow (the size, which has its own column when wide).
 */
export function MetaList({ items, tail }: { items: (string | null | undefined)[]; tail?: ReactNode }) {
  const shown = items.filter((item): item is string => Boolean(item));
  return (
    <>
      {shown.map((item, i) => {
        const last = i === shown.length - 1;
        return (
          <Fragment key={item}>
            <span className="whitespace-nowrap">
              {item}
              {(!last || tail) && (
                <span aria-hidden className={cn("mr-0.5 ml-1.5", last && "@2xl:hidden")}>
                  ·
                </span>
              )}
            </span>{" "}
          </Fragment>
        );
      })}
      {tail && <span className="whitespace-nowrap @2xl:hidden">{tail}</span>}
    </>
  );
}

function InUse() {
  return (
    <span className="inline-flex h-8 items-center gap-1.5 rounded-full bg-brand px-3.5 text-xs font-semibold text-brand-foreground shadow-[0_4px_12px_-6px_var(--brand)]">
      <Check className="size-3.5" strokeWidth={2.5} aria-hidden />
      In use
    </span>
  );
}

function formatEta(eta: number): string {
  return eta < 60 ? `${eta}s left` : `${Math.floor(eta / 60)}m ${eta % 60}s left`;
}

function DownloadProgress({
  progress,
  busy,
  cancelling,
}: {
  progress: ProgressEntry | undefined;
  busy: boolean;
  cancelling: boolean;
}) {
  if (progress) {
    const eta = progress.etaSeconds;
    const percent = progressPercent(progress.received, progress.total);
    const details = [
      `${formatBytes(progress.received)}${progress.total > 0 ? ` of ${formatBytes(progress.total)}` : " so far"}`,
      progress.speedBytesPerSec && progress.speedBytesPerSec > 0 ? `${formatBytes(progress.speedBytesPerSec)}/s` : null,
      eta != null && eta > 0 ? formatEta(eta) : null,
    ].filter(Boolean);
    return (
      <div className="flex flex-col gap-2 rounded-xl bg-background px-3.5 py-3">
        <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1 text-xs tabular-nums">
          <span className="flex items-baseline gap-2">
            <span className="font-semibold text-foreground">
              {cancelling
                ? "Cancelling…"
                : progress.total > 0 && progress.received >= progress.total
                  ? "Installing…"
                  : "Downloading…"}
            </span>
            {progress.total > 0 && <span className="font-wide text-sm font-bold text-brand">{percent}%</span>}
          </span>
          <span className="text-muted-foreground">{details.join(" · ")}</span>
        </div>
        <Progress value={percent} className="w-full [&_[data-slot=progress-track]]:h-1.5" />
      </div>
    );
  }
  if (!busy) return null;
  return (
    <div className="flex flex-col gap-2 rounded-xl bg-background px-3.5 py-3">
      <span className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
        <Loader2 className="size-3.5 animate-spin text-brand" aria-hidden />
        <span>{cancelling ? "Cancelling…" : "Connecting…"}</span>
      </span>
      <div className="h-1.5 w-full overflow-hidden rounded-full bg-secondary">
        <div className="h-full w-full animate-od-shimmer bg-brand/25" />
      </div>
    </div>
  );
}
