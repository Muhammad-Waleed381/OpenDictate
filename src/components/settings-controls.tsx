import { useRef } from "react";
import type { ComponentType, KeyboardEvent } from "react";
import { Check, Grip } from "lucide-react";
import { cn } from "@/lib/utils";

/**
 * Where the floating dock sits, chosen on a small picture of the screen: each
 * spot is a radio, and the chosen one shows the dock itself.
 */
export function DockPositionPicker<T extends string>({
  value,
  onChange,
  positions,
  disabled = false,
}: {
  value: T;
  onChange: (value: T) => void;
  /** In reading order: top row first. */
  positions: readonly { value: T; label: string; spot: string }[];
  disabled?: boolean;
}) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const index = Math.max(0, positions.findIndex((p) => p.value === value));
  const move = (e: KeyboardEvent, step: number) => {
    e.preventDefault();
    const next = (index + step + positions.length) % positions.length;
    onChange(positions[next].value);
    refs.current[next]?.focus();
  };

  return (
    <div className={cn("flex items-center gap-4", disabled && "opacity-45")}>
      <span className="hidden text-xs font-semibold text-foreground sm:inline" aria-hidden>
        {positions[index]?.label}
      </span>
      <div className="flex flex-col items-center">
        <div
          role="radiogroup"
          aria-label="Dock position"
          aria-disabled={disabled || undefined}
          className="relative h-[78px] w-[124px] rounded-xl border-2 border-foreground/15 bg-background"
        >
          {/* The top bar of a desktop, so the picture reads as a screen. */}
          <span aria-hidden className="absolute inset-x-0 top-0 h-2 rounded-t-[10px] bg-foreground/[0.06]" />
          {positions.map((position, i) => {
            const selected = i === index;
            return (
              <button
                key={position.value}
                ref={(el) => {
                  refs.current[i] = el;
                }}
                type="button"
                role="radio"
                aria-checked={selected}
                aria-label={position.label}
                title={position.label}
                tabIndex={selected ? 0 : -1}
                disabled={disabled}
                onClick={() => onChange(position.value)}
                onKeyDown={(e) => {
                  if (e.key === "ArrowRight" || e.key === "ArrowDown") move(e, 1);
                  else if (e.key === "ArrowLeft" || e.key === "ArrowUp") move(e, -1);
                }}
                className={cn(
                  "group absolute flex h-5 w-9 cursor-pointer items-center justify-center rounded-full outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed",
                  position.spot,
                )}
              >
                {position.value === "custom" ? (
                  <Grip aria-hidden className={cn("size-4", selected ? "text-brand" : "text-muted-foreground")} />
                ) : <span
                  aria-hidden
                  className={cn(
                    "block rounded-full transition-all duration-200 ease-fluid motion-reduce:transition-none",
                    selected
                      ? "h-2.5 w-7 bg-brand shadow-[0_2px_6px_-1px_rgb(86_47_247/0.5)]"
                      : "size-2 bg-foreground/20 group-hover:h-2 group-hover:w-5 group-hover:bg-brand/45",
                  )}
                />}
              </button>
            );
          })}
        </div>
        {/* The stand. */}
        <span aria-hidden className="h-1.5 w-5 bg-foreground/15" />
        <span aria-hidden className="h-[3px] w-12 rounded-full bg-foreground/15" />
      </div>
    </div>
  );
}

export type ChoiceCard<T extends string> = {
  value: T;
  title: string;
  meta: string;
  icon: ComponentType<{ className?: string; "aria-hidden"?: boolean }>;
};

/**
 * A choice that deserves a sentence per option: each is a card with an icon,
 * a name and what it means, and the chosen one is outlined in violet.
 */
export function ChoiceCards<T extends string>({
  value,
  onChange,
  options,
  label,
}: {
  value: T;
  onChange: (value: T) => void;
  options: ChoiceCard<T>[];
  label: string;
}) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const index = Math.max(0, options.findIndex((o) => o.value === value));
  const move = (e: KeyboardEvent, step: number) => {
    e.preventDefault();
    const next = (index + step + options.length) % options.length;
    onChange(options[next].value);
    refs.current[next]?.focus();
  };

  return (
    <div className="@container">
      <div role="radiogroup" aria-label={label} className="grid grid-cols-2 gap-2 @xl:grid-cols-4">
        {options.map(({ value: v, title, meta, icon: IconComponent }, i) => {
          const selected = i === index;
          return (
            <button
              key={v}
              ref={(el) => {
                refs.current[i] = el;
              }}
              type="button"
              role="radio"
              aria-checked={selected}
              aria-label={title}
              aria-description={meta}
              tabIndex={selected ? 0 : -1}
              onClick={() => onChange(v)}
              onKeyDown={(e) => {
                if (e.key === "ArrowRight" || e.key === "ArrowDown") move(e, 1);
                else if (e.key === "ArrowLeft" || e.key === "ArrowUp") move(e, -1);
              }}
              className={cn(
                "relative flex cursor-pointer flex-col items-start gap-2.5 rounded-2xl border p-3.5 text-left outline-none transition-[border-color,background-color,box-shadow] duration-150 focus-visible:ring-2 focus-visible:ring-ring",
                selected
                  ? "border-brand bg-brand/[0.06] shadow-[0_0_0_1px_var(--brand)]"
                  : "border-border bg-card hover:border-foreground/25 hover:bg-muted/50",
              )}
            >
              <IconComponent
                className={cn(
                  "size-5 transition-colors duration-150",
                  selected ? "text-brand" : "text-muted-foreground",
                )}
                aria-hidden
              />
              <span className="flex flex-col gap-0.5">
                <span className="text-[13px] font-semibold text-foreground">{title}</span>
                <span className="text-xs leading-snug text-muted-foreground">{meta}</span>
              </span>
              {selected && (
                <span
                  aria-hidden
                  className="absolute top-3 right-3 flex size-4.5 animate-od-pop items-center justify-center rounded-full bg-brand text-brand-foreground"
                >
                  <Check className="size-3" strokeWidth={3} />
                </span>
              )}
            </button>
          );
        })}
      </div>
    </div>
  );
}
