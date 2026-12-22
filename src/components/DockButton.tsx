import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent } from "react";
import { GripVertical, Mic, Square, X } from "lucide-react";
import { Mark } from "@/components/Mark";
import { finishDockDrag, moveDock } from "@/lib/api";
import { useStore } from "@/lib/store";
import { cn, DEFAULT_HOTKEY, formatHotkey, meterValue } from "@/lib/utils";

const METER_BARS = 7;
const CONTROL_CLASS = "grid size-6 shrink-0 cursor-pointer place-items-center rounded-[6px] text-[#E3D6F6] transition-colors hover:bg-white/12 hover:text-white disabled:cursor-default disabled:opacity-50";
const STRIP_CLASS = "group flex min-w-0 cursor-grab touch-none select-none items-center gap-1.5 border px-1.5 font-medium text-[#FFF8FF] motion-safe:transition-[height,border-color,box-shadow,background-color] duration-200 active:cursor-grabbing";
const STRIP_TONES = {
  idle: "border-[#6F5AA0] bg-[#1A1240] shadow-[inset_0_1px_0_rgb(255_255_255/0.12),0_1px_3px_rgb(10_6_24/0.45)] hover:border-[#9A84CC]",
  listening: "border-[#A594FF]/85 bg-[#1A1240] shadow-[0_0_0_1px_rgb(165_148_255/0.12),0_2px_10px_rgb(86_47_247/0.38),inset_0_1px_0_rgb(255_255_255/0.12)]",
  recording: "border-[#F354D0]/85 bg-[#1E1235] shadow-[0_0_0_1px_rgb(243_84_208/0.14),0_2px_12px_rgb(243_84_208/0.38),inset_0_1px_0_rgb(255_255_255/0.14)]",
  processing: "border-[#A594FF]/85 bg-[#1A1240] shadow-[0_0_0_1px_rgb(165_148_255/0.12),0_2px_10px_rgb(86_47_247/0.35),inset_0_1px_0_rgb(255_255_255/0.12)]",
  success: "border-[#C6F24E]/70 bg-[#1A1240] shadow-[0_0_0_1px_rgb(198_242_78/0.10),0_2px_10px_rgb(198_242_78/0.22),inset_0_1px_0_rgb(255_255_255/0.12)]",
  error: "border-[#FF7B88]/80 bg-[#241227] shadow-[0_0_0_1px_rgb(255_123_136/0.10),0_2px_10px_rgb(196_36_58/0.35),inset_0_1px_0_rgb(255_255_255/0.12)]",
} as const;

type DockTone = keyof typeof STRIP_TONES;

function useDockDrag(position: string) {
  const drag = useRef<{
    pointer: number;
    grab: [number, number];
    origin: [number, number];
    lastMove: number;
    moved: boolean;
    container: HTMLDivElement;
    strip: Element;
  } | null>(null);

  const sendMove = (current: NonNullable<typeof drag.current>, event: PointerEvent) => {
    const touch: [number, number] | null = event.pointerType === "touch"
      ? [event.screenX, event.screenY] : null;
    return moveDock(current.grab, touch);
  };

  const finish = (current: NonNullable<typeof drag.current>, event: PointerEvent | null) => {
    let shift = 0;
    if (position !== "custom") {
      // Promotion switches the strip from its preset edge to the centred
      // custom alignment. Shift the window by the difference so the strip
      // stays exactly where it was dropped.
      const container = current.container.getBoundingClientRect();
      const strip = current.strip.getBoundingClientRect();
      const centered = (container.width - strip.width) / 2;
      shift = strip.left - container.left - centered;
    }
    const settled = event
      ? sendMove(current, event).catch((cause) => console.warn("could not move dock", cause))
        .then(() => finishDockDrag(shift))
      : finishDockDrag(shift);
    void settled.catch((cause) => console.warn("could not finish dock drag", cause));
  };

  return {
    onPointerDown(event: PointerEvent<HTMLDivElement>) {
      if (!event.isPrimary || event.button !== 0 || !(event.target instanceof Element)) return;
      const strip = event.target.closest("[data-dock-drag]");
      if (!strip || event.target.closest("button")) return;
      event.preventDefault();
      try {
        event.currentTarget.setPointerCapture(event.pointerId);
      } catch {
        // Synthetic pointer events (tests) may not support capture.
      }
      drag.current = {
        pointer: event.pointerId,
        grab: [event.clientX, event.clientY],
        origin: [event.screenX, event.screenY],
        lastMove: -Infinity,
        moved: false,
        container: event.currentTarget,
        strip,
      };
    },
    onPointerMove(event: PointerEvent<HTMLDivElement>) {
      const current = drag.current;
      if (current?.pointer !== event.pointerId) return;
      if (event.timeStamp - current.lastMove < 16) return;
      const distance = Math.hypot(event.screenX - current.origin[0], event.screenY - current.origin[1]);
      if (!current.moved && distance < 3) return;
      current.moved = true;
      current.lastMove = event.timeStamp;
      void sendMove(current, event).catch((cause) => console.warn("could not move dock", cause));
    },
    onPointerUp(event: PointerEvent<HTMLDivElement>) {
      const current = drag.current;
      if (!current || current.pointer !== event.pointerId) return;
      drag.current = null;
      if (current.moved) finish(current, event);
    },
    onPointerCancel(event: PointerEvent<HTMLDivElement>) {
      const current = drag.current;
      if (!current || current.pointer !== event.pointerId) return;
      drag.current = null;
      if (current.moved) finish(current, null);
    },
    onLostPointerCapture(event: PointerEvent<HTMLDivElement>) {
      // Losing capture mid-drag must not leave the dock stuck in drag mode.
      const current = drag.current;
      if (!current || current.pointer !== event.pointerId) return;
      drag.current = null;
      if (current.moved) finish(current, null);
    },
  };
}

function useRecordingMeter(active: boolean, generation: number) {
  const [bars, setBars] = useState<number[]>(() => Array<number>(METER_BARS).fill(0));
  const [seconds, setSeconds] = useState(0);

  useEffect(() => {
    setBars(Array<number>(METER_BARS).fill(0));
    setSeconds(0);
    if (!active) return;
    const started = performance.now();
    const timer = window.setInterval(() => {
      const level = meterValue(useStore.getState().level);
      setBars((previous) => [...previous.slice(1), level]);
      setSeconds(Math.floor((performance.now() - started) / 1000));
    }, 80);
    return () => window.clearInterval(timer);
  }, [active, generation]);

  const minutes = String(Math.floor(seconds / 60)).padStart(2, "0");
  const remainder = String(seconds % 60).padStart(2, "0");
  return { bars, elapsed: minutes + ":" + remainder };
}

export function DockButton() {
  const overlay = useStore((s) => s.overlayState);
  const recording = useStore((s) => s.recording);
  const generation = useStore((s) => s.recordingGeneration);
  const busy = useStore((s) => s.recordingBusy);
  const testing = useStore((s) => s.recordingMode === "test");
  const partial = useStore((s) => s.partial);
  const settings = useStore((s) => s.settings);
  const [error, setError] = useState<string | null>(null);
  const captionRef = useRef<HTMLSpanElement>(null);
  const [captionOverflow, setCaptionOverflow] = useState(false);

  const state = overlay?.state ?? "hidden";
  const processing = state === "transcribing";
  const capturing = !processing && (recording || state === "recording");
  const listening = state === "listening" && !capturing;
  const completed = state === "inserted" && !capturing;
  const failed = state === "error" || error !== null;
  const message = overlay?.message ?? error;
  const saved = /recovered text is in History|saved in History/i.test(message ?? "");
  const { bars, elapsed } = useRecordingMeter(capturing, generation);
  const hotkey = formatHotkey(settings?.hotkey ?? DEFAULT_HOTKEY);
  const position = settings?.dock_position ?? "bottom_right";
  const drag = useDockDrag(position);
  const aligned = position.endsWith("_left") ? "justify-start"
    : position.endsWith("_right") ? "justify-end" : "justify-center";

  useEffect(() => {
    if (error === null) return;
    const timer = window.setTimeout(() => setError(null), 2400);
    return () => window.clearTimeout(timer);
  }, [error]);

  const caption = /^(listening|recording|testing microphone|transcribing|processing|finalizing)(…|\.\.\.)?$/i.test(partial)
    ? "" : partial;

  useLayoutEffect(() => {
    const element = captionRef.current;
    if (!element) return;
    const overflow = element.scrollWidth > element.clientWidth + 1;
    setCaptionOverflow(overflow);
    element.scrollLeft = element.scrollWidth;
  }, [caption, capturing]);

  const toggle = async () => {
    const store = useStore.getState();
    if (store.recordingBusy || store.recordingMode === "test" || processing) return;
    try {
      setError(null);
      if (store.recording) await store.stopRecording();
      else if (!capturing) await store.startRecording("dictate");
    } catch (cause) {
      setError(String(cause));
    }
  };

  const cancel = async () => {
    try {
      await useStore.getState().cancelRecording();
    } catch (cause) {
      setError(String(cause));
    }
  };

  const label = failed ? (saved ? "Saved to History" : "Dictation failed")
    : processing ? "Transcribing"
    : completed ? (caption === "Copied to clipboard" ? "Copied"
      : caption.startsWith("✓ ") ? caption.slice(2)
      : caption ? "Inserted" : "Done")
    : listening ? "Listening"
    : caption;
  const outcome = failed || completed;
  const savedToHistory = failed && saved;
  const tone: DockTone = capturing ? "recording"
    : processing ? "processing"
    : listening ? "listening"
    : savedToHistory ? "success"
    : completed ? "success"
    : failed ? "error"
    : "idle";

  const grip = (
    <span
      className="-ml-0.5 flex h-5 w-4 shrink-0 cursor-grab touch-none items-center justify-center rounded-[4px] text-[#B9A7D8] transition-colors group-hover:text-[#E6D9FA] active:cursor-grabbing"
      title="Drag dock"
    >
      <GripVertical className="size-3.5" aria-hidden="true" />
    </span>
  );

  const cancelControl = (capturing || processing) && !testing && (
    <button
      type="button"
      className={CONTROL_CLASS}
      aria-label="Cancel dictation"
      title="Cancel dictation"
      onMouseDown={(event) => event.preventDefault()}
      onClick={cancel}
    >
      <X className="size-3" strokeWidth={2.5} />
    </button>
  );

  let face;
  if (capturing) {
    face = (
      <>
        <span
          className="flex shrink-0 items-center gap-1 text-[10px] leading-none font-bold tracking-wide text-[#FFD9EF]"
          aria-label={testing ? "Microphone test" : "Recording"}
        >
          <span aria-hidden="true" className="size-[6px] rounded-full bg-[#F354D0] shadow-[0_0_7px_#F354D0] motion-safe:animate-od-blink" />
          {testing ? "Test" : "Rec"}
        </span>
        {caption ? (
          <span
            className="min-w-0 flex-1 overflow-hidden"
            style={captionOverflow ? {
              maskImage: "linear-gradient(to right, transparent, black 12px)",
              WebkitMaskImage: "linear-gradient(to right, transparent, black 12px)",
            } : undefined}
          >
            <span
              ref={captionRef}
              className="block overflow-hidden whitespace-nowrap text-xs leading-none"
              title={caption}
            >
              {caption}
            </span>
          </span>
        ) : (
          <span className="flex h-3 shrink-0 items-center gap-0.5 text-[#F58ED8]" aria-hidden="true">
            {bars.map((level, index) => (
              <span
                key={index}
                className="w-0.5 rounded-full bg-current transition-[height] duration-100 motion-reduce:transition-none"
                  style={{ height: 2 + level * 13 }}
              />
            ))}
          </span>
        )}
        <span className="shrink-0 font-mono text-[11px] tabular-nums text-[#D6C5EA]" aria-label={"Elapsed " + elapsed}>
          {elapsed}
        </span>
        <button
          type="button"
          className={cn(
            CONTROL_CLASS,
            "bg-[#F354D0] text-[#2B0524] shadow-[0_0_10px_rgb(243_84_208/0.55)] hover:bg-[#F76FD9] hover:text-[#2B0524] hover:shadow-[0_0_14px_rgb(243_84_208/0.7)]",
          )}
          aria-label="Stop recording"
          title={"Stop recording (" + hotkey + ")"}
          disabled={busy || testing || !recording}
          onMouseDown={(event) => event.preventDefault()}
          onClick={toggle}
        >
          <Square className="size-2.5 fill-current" />
        </button>
        {cancelControl}
      </>
    );
  } else {
    face = (
      <>
        {outcome ? (
          <span
            key={label}
            className={cn("dock-bloom", failed && !savedToHistory ? "dock-bloom-failure" : "dock-bloom-success")}
            aria-hidden="true"
          >
            <span /><span /><span />
          </span>
        )
          : processing ? <span className="size-1.5 shrink-0 rounded-full bg-[#A594FF] motion-safe:animate-od-blink" />
          : (
            <button
              type="button"
              className={cn(CONTROL_CLASS, listening && "bg-[#562FF7]/40 text-white hover:bg-[#562FF7]/55")}
              aria-label="Start recording"
              title={"Start recording (" + hotkey + ")"}
              disabled={busy || testing}
              onMouseDown={(event) => event.preventDefault()}
              onClick={toggle}
            >
              <Mic className="size-3" />
            </button>
          )}
        <span className="min-w-0 truncate text-xs" role={outcome || processing ? "status" : undefined} title={message ?? label}>
          {label}
        </span>
        {cancelControl}
      </>
    );
  }

  const startControl = (
    <button
      type="button"
      className="grid size-6 shrink-0 cursor-pointer place-items-center rounded-[7px] transition-transform duration-150 hover:scale-105 active:scale-95 motion-reduce:transform-none disabled:cursor-default"
      aria-label="Start recording"
      title={"Start recording (" + hotkey + ")"}
      disabled={busy || testing}
      onMouseDown={(event) => event.preventDefault()}
      onClick={toggle}
    >
      <Mark className="size-[18px] rounded-[5px]" />
    </button>
  );

  return (
    <div {...drag} className={"flex h-full w-full items-end px-1 pb-0.5 " + aligned}>
      <div
        data-dock-drag=""
        className={cn(STRIP_CLASS, STRIP_TONES[tone], tone === "idle" ? "h-[25px] rounded-[9px]" : "h-9 rounded-xl")}
      >
        {grip}
        {capturing || processing || listening || outcome || caption ? face : startControl}
      </div>
    </div>
  );
}
