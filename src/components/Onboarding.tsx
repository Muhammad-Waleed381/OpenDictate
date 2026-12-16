import { useEffect, useRef, useState } from "react";
import { useStore } from "@/lib/store";
import * as api from "@/lib/api";
import { formatHotkey, DEFAULT_HOTKEY } from "@/lib/utils";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { MicTest } from "@/components/MicTest";
import { ArrowLeft, ArrowRight, Check } from "lucide-react";
import { Mark } from "@/components/Mark";
import { ModelCard } from "@/components/ModelCard";
import { toast } from "@/components/ui/toast";
import { markWhatsNewSeen } from "@/lib/whats-new";

const STEPS = ["Microphone", "Speech model", "Shortcut"] as const;

const VAD_MODEL_ID = "silero-vad-v4";

export function Onboarding() {
  const [step, setStep] = useState(1);
  const bodyRef = useRef<HTMLDivElement>(null);
  const [done, setDone] = useState(false);
  const settings = useStore((s) => s.settings);
  const models = useStore((s) => s.models);
  const catalog = useStore((s) => s.catalog);
  const modelDownloads = useStore((s) => s.modelDownloads);
  const modelProgress = useStore((s) => s.modelProgress);

  const selectedModel = catalog.find((model) => model.kind === "stt" && model.id === settings?.stt_model);
  const sttReady = !!(selectedModel?.installed && selectedModel.engine_key === settings?.engine &&
    models?.vad_ready && !modelDownloads.includes(selectedModel.id) &&
    !modelProgress.some((progress) => progress.file === selectedModel.id));

  // Only the step body scrolls now; each step should open at its top, not
  // wherever the previous step was scrolled to.
  useEffect(() => {
    bodyRef.current?.scrollTo({ top: 0 });
  }, [step]);

  useEffect(() => {
    const unlistenPromise = api.onModelsReady(() => {
      useStore.getState().refreshModelState().catch(() => {});
    });
    return () => {
      unlistenPromise.then((fn) => fn()).catch(() => {});
    };
  }, []);

  // Speech detection installs after the model, so a failure there leaves the
  // model showing Installed with Next disabled and nothing to explain why.
  const vadBusy = modelDownloads.includes(VAD_MODEL_ID);
  const vadMissing = !!selectedModel?.installed && models?.vad_ready === false &&
    !modelDownloads.includes(selectedModel.id);
  const handleRetryVad = async () => {
    try {
      await useStore.getState().downloadModel(VAD_MODEL_ID);
    } catch (e) {
      toast.error(`Speech detection download failed: ${String(e)}`);
    }
  };

  const handleDone = async () => {
    setDone(true);
    // A new install has nothing to compare: what is new is everything.
    markWhatsNewSeen();
    try {
      await api.completeOnboarding();
      await useStore.getState().refreshAll();
    } catch {
      setDone(false);
    }
  };

  // ✕ and Escape route through onOpenChange; treat them as skip so the
  // modal backdrop can never swallow every click with no way out.
  const handleDismiss = () => {
    void handleDone();
  };

  return (
    <Dialog open={!done} onOpenChange={(open) => { if (!open) handleDismiss(); }} modal disablePointerDismissal>
      {/* Header and footer are pinned; only the step body scrolls, so the
          Back / Skip / Next row stays reachable however long the model list
          gets. p-0 moves padding onto the three sections so the scroll edge
          runs flush. */}
      <DialogContent className="flex max-h-[85dvh] flex-col gap-0 overflow-hidden p-0 sm:max-w-md [&>[data-slot=dialog-close]]:top-4 [&>[data-slot=dialog-close]]:right-4 [&>[data-slot=dialog-close]]:text-white [&>[data-slot=dialog-close]:hover]:bg-white/15">
        <div className="relative isolate flex flex-col gap-5 overflow-hidden bg-sidebar p-6 pb-5 text-sidebar-foreground">
          <svg
            className="pointer-events-none absolute -top-28 -right-28 -z-10 size-72 opacity-15"
            viewBox="0 0 440 440"
            fill="none"
            stroke="currentColor"
            aria-hidden
          >
            {[60, 110, 160, 210].map((r, i) => (
              <circle key={r} cx="220" cy="220" r={r} strokeWidth={i === 0 ? 28 : 2} />
            ))}
          </svg>
          <DialogHeader>
            <div className="flex items-center gap-3">
              <Mark className="size-9 rounded-[10px] shadow-[0_2px_8px_rgb(0_0_0/0.25)]" />
              <DialogTitle className="font-wide text-xl font-extrabold">Set up in 3 steps</DialogTitle>
            </div>
            <DialogDescription className="text-sidebar-muted">
              Test your microphone, choose how speech is recognized, and learn your shortcut.
            </DialogDescription>
          </DialogHeader>

          <ol className="flex items-center gap-1.5">
            {STEPS.map((label, i) => {
              const n = i + 1;
              const active = n === step;
              const complete = n < step;
              return (
                <li
                  key={label}
                  aria-current={active ? "step" : undefined}
                  className={`flex h-8 min-w-0 flex-1 items-center justify-center gap-1.5 rounded-full px-2 text-xs font-semibold transition-colors duration-200 ease-fluid ${
                    active
                      ? "bg-white text-[#1A1240] shadow-[0_2px_10px_rgb(0_0_0/0.18)]"
                      : complete
                        ? "bg-white/20 text-white"
                        : "bg-white/8 text-sidebar-muted"
                  }`}
                >
                  {complete ? <Check className="size-3.5 shrink-0" strokeWidth={3} aria-hidden /> : <span className="tabular-nums">{n}</span>}
                  <span className="truncate">{label}</span>
                </li>
              );
            })}
          </ol>
        </div>

        <div ref={bodyRef} className="min-h-0 flex-1 overflow-y-auto px-6 py-5">
          <div className="flex flex-col gap-4">
            {step === 1 && <MicTest />}
            {step === 2 && <ModelCard />}
            {step === 2 && vadMissing && (
              <div className="flex items-center justify-between gap-2 rounded-xl bg-notice-soft p-3 text-xs text-notice">
                <span>Speech detection is missing. It is required to continue.</span>
                <Button size="sm" variant="outline" onClick={handleRetryVad} disabled={vadBusy}>
                  {vadBusy ? "Downloading…" : "Retry"}
                </Button>
              </div>
            )}
            {step === 3 && (
              <div className="flex flex-col items-center gap-5 py-4">
                <span className="flex items-center gap-1.5" aria-label={`Hotkey ${formatHotkey(settings?.hotkey ?? DEFAULT_HOTKEY)}`}>
                  {formatHotkey(settings?.hotkey ?? DEFAULT_HOTKEY).split("+").map((key) => (
                    <kbd
                      key={key}
                      className="font-wide flex h-12 min-w-12 items-center justify-center rounded-xl bg-primary px-4 text-lg font-bold text-primary-foreground shadow-float"
                    >
                      {key.trim()}
                    </kbd>
                  ))}
                </span>
                <p className="max-w-80 text-center text-sm text-pretty text-muted-foreground">
                  Press this combination anywhere to start dictating. Press it
                  again to stop, transcribe, and insert the text into whatever
                  app is focused.
                </p>
              </div>
            )}
          </div>
        </div>

        <div className="flex items-center justify-between gap-2 border-t border-border bg-muted px-5 py-4">
          <Button
            variant="ghost"
            onClick={() => setStep((s) => Math.max(1, s - 1))}
            disabled={step === 1}
          >
            <ArrowLeft aria-hidden />
            Back
          </Button>
          <Button variant="ghost" className="text-muted-foreground" onClick={handleDone}>
            Skip setup
          </Button>
          {step < STEPS.length ? (
            <Button
              onClick={() => setStep((s) => Math.min(STEPS.length, s + 1))}
              disabled={step === 2 && !sttReady}
            >
              Next
              <ArrowRight aria-hidden />
            </Button>
          ) : (
            <Button onClick={handleDone} disabled={done}>
              Done
            </Button>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
