import { useEffect, useRef, useState, type ReactNode } from "react";
import { Check, Mic, X } from "lucide-react";
import { Mark } from "@/components/Mark";
import { useStore } from "@/lib/store";
import { DEFAULT_HOTKEY, formatHotkey, tailForDisplay } from "@/lib/utils";

export function DockButton() {
  const overlayState = useStore((s) => s.overlayState);
  const recording = useStore((s) => s.recording);
  const busy = useStore((s) => s.recordingBusy || s.recordingMode === "test");
  const testing = useStore((s) => s.recordingMode === "test");
  const partial = useStore((s) => s.partial);
  const [error, setError] = useState<string | null>(null);
  const [flash, setFlash] = useState<"inserted" | "error" | null>(null);
  const flashTimer = useRef<number | null>(null);

  const state = overlayState?.state ?? "hidden";

  const scheduleFlashClear = (ms: number) => {
    if (flashTimer.current) window.clearTimeout(flashTimer.current);
    flashTimer.current = window.setTimeout(() => {
      setFlash(null);
      setError(null);
    }, ms);
  };

  useEffect(() => {
    if (state === "inserted") {
      setFlash("inserted");
      scheduleFlashClear(1400);
    } else if (state === "error") {
      setFlash("error");
      scheduleFlashClear(2400);
    } else {
      setFlash(null);
      setError(null);
    }
    return () => {
      if (flashTimer.current) window.clearTimeout(flashTimer.current);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state]);

  const toggle = async () => {
    const store = useStore.getState();
    if (store.recordingBusy || store.recordingMode === "test" || isProcessing) return;
    try {
      setError(null);
      if (store.recording) await store.stopRecording();
      // "listening" without a recording is awake Handsfree, which a click can
      // take over with an explicit recording.
      else if (!active || isListening) await store.startRecording("dictate");
    } catch (e) {
      setError(String(e));
      setFlash("error");
      scheduleFlashClear(2400);
    }
  };

  const isRecording = state === "recording" || (recording && state !== "transcribing");
  const isListening = state === "listening" && !recording;
  const isProcessing = state === "transcribing";
  const isInserted = flash === "inserted";
  const isError = flash === "error" || error != null;

  const active = isRecording || isListening;
  const canStop = (isRecording || recording) && !isProcessing;

  // At rest the dock is the app icon itself; once it is working it becomes a
  // tiny on-air sign: violet while listening, lit pink while recording.
  const atRest = !isInserted && !isError && !isProcessing && !isRecording && !isListening;
  const face = atRest ? "rounded-[7px] bg-transparent ring-0"
    : isInserted ? "rounded-full bg-[#1A1240] ring-[#A594FF]"
    : isError ? "rounded-full bg-[#1A1240] ring-[#F354D0]"
    : isProcessing ? "rounded-full bg-[#1A1240] ring-[#EFECF0]/70"
    : isRecording ? "rounded-full bg-[#F354D0] ring-[#2B0524]/30"
    : "rounded-full bg-[#562FF7] ring-[#A594FF]";

  let content: ReactNode;
  if (isInserted) {
    content = <Check className="size-[16px] text-[#A594FF]" strokeWidth={3} />;
  } else if (isError) {
    content = <X className="size-[16px] text-[#F354D0]" strokeWidth={3} />;
  } else if (isProcessing) {
    content = (
      <span className="flex items-end gap-[1.5px]">
        {[0, 1, 2].map((i) => (
          <span
            key={i}
            className="h-3 w-[2px] animate-od-eq origin-bottom bg-[#EFECF0]"
            style={{
              animationDelay: `${i * 0.15}s`,
              animationDuration: "0.8s",
            }}
          />
        ))}
      </span>
    );
  } else if (isRecording) {
    content = (
      <span className="flex h-[14px] items-end gap-[1.5px]">
        {[0, 1, 2, 3].map((i) => (
          <span
            key={i}
            className="w-[2px] animate-od-eq origin-bottom rounded-full bg-[#2B0524]"
            style={{
              height: 12,
              animationDelay: `${i * 0.18}s`,
              animationDuration: `${0.75 + (i % 2) * 0.2}s`,
            }}
          />
        ))}
      </span>
    );
  } else if (isListening) {
    content = <Mic className="size-[15px] animate-od-blink text-white" strokeWidth={2.5} />;
  } else {
    content = <Mark className="size-6 rounded-[7px]" />;
  }

  const rawLabel =
    partial === "listening…" || partial === "Listening…" ? "Listening"
    : partial === "recording…" || partial === "Recording…" ? "On air"
    : partial === "transcribing…" || partial === "Processing…" ? "Transcribing"
    : partial;
  const pillLabel = tailForDisplay(rawLabel, 46);

  const settings = useStore((s) => s.settings);
  const hotkey = formatHotkey(settings?.hotkey ?? DEFAULT_HOTKEY);
  const dockPosition = settings?.dock_position ?? "bottom_right";
  const isRightAligned = dockPosition === "bottom_right" || dockPosition === "top_right";
  const isLeftAligned = dockPosition === "bottom_left" || dockPosition === "top_left";

  const buttonElement = (
    <div className="relative flex size-6 shrink-0 items-center justify-center">
      {(isRecording || isProcessing) && (
        <span
          key={`${state}-${recording}`}
          className={`pointer-events-none absolute inset-0 animate-od-ping rounded-full ${
            isProcessing ? "bg-[#EFECF0]/40" : "bg-[#F354D0]/60"
          }`}
        />
      )}
      <button
        type="button"
        onClick={toggle}
        // Do not let the click move the keyboard focus into the overlay.
        // The dock lives on every workspace, and a window that holds the
        // focus keeps it across workspace switches, so the focus would stay
        // on the workspace the user just left.
        onMouseDown={(event) => event.preventDefault()}
        disabled={busy || isProcessing}
        className={`relative z-10 flex size-6 cursor-pointer items-center justify-center overflow-hidden shadow-[0_2px_8px_rgb(26_18_64/0.45)] ring-1 transition-[background-color,border-radius,transform] duration-300 hover:scale-110 motion-reduce:hover:scale-100 ${face}`}
        aria-label={canStop ? "Stop recording" : "Start recording"}
        title={`${canStop ? "Stop recording" : "Start recording"} (${hotkey})`}
      >
        {content}
      </button>
    </div>
  );

  // The × lives in the pill: the idle dock window only has room for the mic.
  const cancellable = (isRecording || isProcessing) && !testing;
  const cancel = async () => {
    try {
      await useStore.getState().cancelRecording();
    } catch (e) {
      setError(String(e));
      setFlash("error");
      scheduleFlashClear(2400);
    }
  };

  const pillElement = pillLabel ? (
    <span
      className={`flex min-w-0 items-center gap-2 rounded-full px-3 py-1.5 text-[11px] leading-none font-semibold shadow-[0_2px_10px_rgb(26_18_64/0.45)] ring-1 transition-colors duration-300 ${
        isRecording
          ? "bg-[#F354D0] text-[#2B0524] ring-[#2B0524]/20"
          : isListening
            ? "bg-[#562FF7] text-white ring-white/25"
            : isProcessing
              ? "bg-[#1A1240] text-white ring-[#EFECF0]/40"
              : "bg-[#1A1240] text-white ring-white/10"
      }`}
    >
      {(isRecording || isListening || isProcessing) && (
        <span
          className={`size-2 shrink-0 animate-pulse rounded-full ${
            isRecording ? "bg-[#2B0524]" : isListening ? "bg-white" : "bg-[#EFECF0]"
          }`}
        />
      )}
      <span className="min-w-0 truncate">{pillLabel}</span>
      {(isRecording || isProcessing) && (
        <span className="flex h-3 shrink-0 items-end gap-[1.5px]">
          {[0, 1, 2].map((i) => (
            <span
              key={i}
              className={`w-[2px] animate-od-eq origin-bottom rounded-full ${
                isRecording ? "bg-[#2B0524]" : "bg-[#EFECF0]"
              }`}
              style={{
                height: 10,
                animationDelay: `${i * 0.15}s`,
                animationDuration: "0.7s",
              }}
            />
          ))}
        </span>
      )}
      {cancellable && (
        <button
          type="button"
          onClick={cancel}
          onMouseDown={(event) => event.preventDefault()}
          className={`-my-1.5 -mr-2 flex size-5 shrink-0 cursor-pointer items-center justify-center rounded-full ${
            isRecording ? "text-[#2B0524]/75 hover:bg-black/10 hover:text-[#2B0524]" : "text-white/70 hover:bg-white/15 hover:text-white"
          }`}
          aria-label="Cancel dictation"
          title="Cancel dictation"
        >
          <X className="size-3" strokeWidth={3} />
        </button>
      )}
    </span>
  ) : null;

  return (
    <div
      className={`flex h-full w-full items-end gap-2 ${
        isLeftAligned
          ? "justify-start pl-2 pr-3"
          : isRightAligned
            ? "justify-end pl-3 pr-2"
            : "justify-center px-2"
      }`}
    >
      {isLeftAligned ? (
        <>
          {buttonElement}
          {pillElement}
        </>
      ) : (
        <>
          {pillElement}
          {buttonElement}
        </>
      )}
    </div>
  );
}
