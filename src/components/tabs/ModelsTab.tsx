import { useEffect } from "react";
import { benchmarkStreaming } from "@/lib/api";
import { useModelCatalog, useStore } from "@/lib/store";
import { ModelCard, MetaList, ModelGlyph, languageSummary } from "@/components/ModelCard";
import { SettingNote } from "@/components/settings-layout";
import type { ReactNode } from "react";
import { activeProviderLabel } from "@/lib/utils";

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "0 MB";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function gpuModeLabel(mode: string): string {
  if (mode === "auto") return "Auto";
  if (mode === "off") return "Off";
  return mode.toUpperCase();
}

export function ModelsTab() {
  useModelCatalog();
  const catalog = useStore((s) => s.catalog);
  const settings = useStore((s) => s.settings);
  const modelsStatus = useStore((s) => s.models);
  const recording = useStore((s) => s.recording);

  const installedModels = catalog.filter((m) => m.installed);
  const benchmarkModel = installedModels.find((model) =>
    model.id === "parakeet-unified-en-0.6b-int8-streaming-560ms"
  );
  useEffect(() => {
    if (benchmarkModel && !recording) benchmarkStreaming().catch(() => {});
  }, [benchmarkModel, recording]);
  const totalInstalledBytes = installedModels.reduce(
    (sum, m) => sum + (Number.isFinite(m.disk_bytes) ? m.disk_bytes : 0),
    0
  );

  const activeModel = catalog.find((m) => m.id === settings?.stt_model);
  const activeGpuMode = settings?.gpu ?? modelsStatus?.gpu_mode ?? "auto";
  // Prefer what the engine really runs on: "auto" can fall back to the CPU.
  const provider = activeProviderLabel(modelsStatus);
  const activeName = activeModel?.name ?? settings?.stt_model ?? null;
  const activeMeta = activeModel
    ? [
        activeModel.company,
        languageSummary(activeModel),
        activeModel.streaming ? "Types while you speak" : "Transcribes after you stop",
      ]
    : [];

  return (
    <div className="flex w-full flex-col gap-10 pt-2">
      <div className="flex flex-col gap-3">
        <section
          aria-label="Current model"
          className="@container panel flex flex-wrap items-center justify-between gap-x-10 gap-y-5 px-6 py-5"
        >
          <div className="flex min-w-0 items-center gap-4">
            <ModelGlyph company={activeModel?.company} className="size-7 shrink-0 text-brand" />
            <div className="flex min-w-0 flex-col gap-0.5">
              <span className="text-[13px] font-medium text-muted-foreground">Dictating with</span>
              <span className="truncate font-wide text-xl font-bold text-foreground">
                {activeName ?? "No model yet"}
              </span>
              <span className="truncate text-[13px] text-muted-foreground">
                {activeName ? <MetaList items={activeMeta} /> : "Pick one below to start dictating."}
              </span>
            </div>
          </div>
          <dl className="flex gap-8 pl-11 @2xl:border-l @2xl:border-border @2xl:pl-10">
            <Stat label="Installed" sub={formatBytes(totalInstalledBytes)}>
              {installedModels.length} {installedModels.length === 1 ? "model" : "models"}
            </Stat>
            {provider ? (
              <Stat label="Runs on">{provider}</Stat>
            ) : (
              <Stat label="GPU mode">{gpuModeLabel(activeGpuMode)}</Stat>
            )}
          </dl>
        </section>
        <SettingNote>
          Everything is transcribed offline, on this computer. The first dictation after opening the app is slower
          while the model loads; after that it is fast.
        </SettingNote>
      </div>

      <ModelCard />
    </div>
  );
}

function Stat({ label, sub, children }: { label: string; sub?: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-0.5">
      <dt className="text-[13px] font-medium text-muted-foreground">{label}</dt>
      <dd className="font-wide text-lg font-bold whitespace-nowrap tabular-nums text-foreground">
        {children}
        {sub && <span className="ml-1.5 font-sans text-[13px] font-medium text-muted-foreground">{sub}</span>}
      </dd>
    </div>
  );
}
