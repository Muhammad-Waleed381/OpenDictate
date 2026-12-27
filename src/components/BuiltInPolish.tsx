import { useState } from "react";
import { useStore } from "@/lib/store";
import * as api from "@/lib/api";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { toast } from "@/components/ui/toast";

export const DEFAULT_POLISH_MODEL = "qwen3.5-0.8b";

/** Settings for the built-in polish: which downloaded language model runs it. */
export function BuiltInPolishSettings() {
  const settings = useStore((s) => s.settings);
  const catalog = useStore((s) => s.catalog);
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<string | null>(null);
  const models = catalog.filter((m) => m.kind === "llm");
  const selectedId = settings?.builtin_polish_model || DEFAULT_POLISH_MODEL;
  const selected = models.find((m) => m.id === selectedId);

  const handleModelChange = async (id: string | null) => {
    if (!id || id === selectedId) return;
    useStore.getState().patchSettings({ builtin_polish_model: id });
    setResult(null);
    try {
      await api.setSettings({ builtin_polish_model: id });
    } catch (e) {
      toast.error(`Could not save: ${String(e)}`);
      const latest = await api.getSettings().catch(() => null);
      if (latest) useStore.getState().setSettings(latest);
    }
  };

  const handleTest = async () => {
    setTesting(true);
    setResult(null);
    try {
      setResult(await api.testBuiltinPolish(selectedId));
    } catch (e) {
      toast.error(`Built-in polish test failed: ${String(e)}`);
    } finally {
      setTesting(false);
    }
  };

  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center justify-between gap-2">
        <Label htmlFor="builtin-polish-model" className="text-xs font-medium">
          Model
        </Label>
        <div className="flex items-center gap-2">
          <Select value={selectedId} onValueChange={handleModelChange}>
            <SelectTrigger size="sm" id="builtin-polish-model" className="w-48 bg-background">
              <SelectValue>{selected?.name ?? selectedId}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              {models.map((m) => (
                <SelectItem key={m.id} value={m.id} disabled={!m.available}>
                  {m.name}
                  {!m.available ? " (unavailable)" : m.installed ? "" : " (not downloaded)"}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Button
            size="sm"
            variant="outline"
            onClick={handleTest}
            disabled={testing || !selected?.installed || !selected.available}
          >
            {testing ? "Testing..." : "Test"}
          </Button>
        </div>
      </div>
      {selected && !selected.available ? (
        <p className="text-xs text-notice">The built-in polish is not available on this computer.</p>
      ) : selected && !selected.installed ? (
        <p className="text-xs text-notice">
          Download {selected.name} in the{" "}
          <a href="#models" className="underline">
            Models tab
          </a>{" "}
          first. Until then your words are inserted unchanged.
        </p>
      ) : selected?.outdated ? (
        <p className="text-xs text-notice">
          Update {selected.name} in the <a href="#models" className="underline">Models tab</a> to install the latest model and any missing runtime.
        </p>
      ) : (
        <p className="text-xs text-muted-foreground">
          Runs on this computer with llama.cpp. Nothing is sent anywhere. The 0.8B model is
          quick; the 2B model follows instructions better but is slower without a GPU.
        </p>
      )}
      {result && (
        <div className="rounded-md bg-positive-soft p-2 text-xs text-positive">
          <strong>Test output:</strong> {result}
        </div>
      )}
    </div>
  );
}
