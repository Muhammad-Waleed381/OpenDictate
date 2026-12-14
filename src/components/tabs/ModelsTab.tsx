import { useStore } from "@/lib/store";
import { ModelCard } from "@/components/ModelCard";
import type { ReactNode } from "react";
import { HardDrive, CheckCircle2, Cpu } from "lucide-react";
import { activeProviderLabel } from "@/lib/utils";

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "0 MB";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export function ModelsTab() {
  const catalog = useStore((s) => s.catalog);
  const settings = useStore((s) => s.settings);
  const modelsStatus = useStore((s) => s.models);

  const installedModels = catalog.filter((m) => m.installed);
  const totalInstalledBytes = installedModels.reduce(
    (sum, m) => sum + (Number.isFinite(m.disk_bytes) ? m.disk_bytes : 0),
    0
  );

  const activeModel = catalog.find((m) => m.id === settings?.stt_model);
  const activeGpuMode = settings?.gpu ?? modelsStatus?.gpu_mode ?? "auto";
  // Prefer what the engine really runs on: "auto" can fall back to the CPU.
  const provider = activeProviderLabel(modelsStatus);

  return (
    <div className="flex w-full max-w-4xl flex-col gap-8 pt-2">
      <div className="flex flex-col gap-2">
        <div className="flex flex-wrap divide-x divide-border panel text-xs">
          <SummaryItem icon={<CheckCircle2 className="size-3.5 text-brand" />} label="In use">
            {activeModel?.name ?? settings?.stt_model ?? "None"}
          </SummaryItem>
          <SummaryItem icon={<HardDrive className="size-3.5" />} label="Installed">
            {installedModels.length} {installedModels.length === 1 ? "model" : "models"},{" "}
            {formatBytes(totalInstalledBytes)}
          </SummaryItem>
          <SummaryItem icon={<Cpu className="size-3.5" />}>
            {provider ? `Running on: ${provider}` : `GPU: ${activeGpuMode.toUpperCase()}`}
          </SummaryItem>
        </div>
        <p className="px-1 text-xs text-muted-foreground">
          Everything is transcribed on this device. The first transcription after opening the app is
          slower while the model loads; after that it is fast.
        </p>
      </div>

      <ModelCard />
    </div>
  );
}

function SummaryItem({ icon, label, children }: { icon: ReactNode; label?: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-1 items-center gap-2 px-4 py-2.5 text-muted-foreground">
      <span className="shrink-0">{icon}</span>
      {label && <span className="shrink-0">{label}</span>}
      <span className="min-w-0 truncate font-medium text-foreground">{children}</span>
    </div>
  );
}
