import { useLayoutEffect, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import { cn } from "@/lib/utils";

export type SegmentedOption<T extends string> = {
  value: T;
  label: ReactNode;
  /** Accessible name when the label is not plain text. */
  name?: string;
  icon?: ReactNode;
};

/**
 * A row of mutually exclusive choices, all visible at once: the chosen one
 * sits on a raised thumb that slides between them. For two to four short
 * options; longer lists stay in a Select.
 */
export function Segmented<T extends string>({
  value,
  onChange,
  options,
  label,
  disabled = false,
  tone = "plain",
  className,
}: {
  value: T;
  onChange: (value: T) => void;
  options: SegmentedOption<T>[];
  /** Names the group for assistive technology. */
  label: string;
  disabled?: boolean;
  /** "brand" lights the chosen option violet, for view switches. */
  tone?: "plain" | "brand";
  className?: string;
}) {
  const brand = tone === "brand";
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const [thumb, setThumb] = useState<{ left: number; width: number } | null>(null);
  const index = Math.max(0, options.findIndex((o) => o.value === value));

  useLayoutEffect(() => {
    const measure = () => {
      const el = refs.current[index];
      if (el && el.offsetWidth > 0) setThumb({ left: el.offsetLeft, width: el.offsetWidth });
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    refs.current.forEach((el) => el && observer.observe(el));
    return () => observer.disconnect();
  }, [index, options.length]);

  const move = (e: KeyboardEvent, step: number) => {
    e.preventDefault();
    const next = (index + step + options.length) % options.length;
    onChange(options[next].value);
    refs.current[next]?.focus();
  };

  return (
    <div
      role="radiogroup"
      aria-label={label}
      aria-disabled={disabled || undefined}
      data-slot="segmented"
      className={cn(
        "relative inline-flex shrink-0 items-center gap-0.5 rounded-full p-1",
        brand
          ? "bg-card shadow-[0_1px_2px_rgb(26_18_64/0.06),0_10px_28px_-14px_rgb(26_18_64/0.35)] ring-1 ring-border/70 dark:shadow-none"
          : "bg-muted ring-1 ring-border/70 ring-inset",
        disabled && "opacity-50",
        className,
      )}
    >
      {thumb && (
        <span
          aria-hidden
          className={cn(
            "pointer-events-none absolute top-1 bottom-1 rounded-full transition-[transform,width] duration-500 ease-[cubic-bezier(0.3,1.3,0.45,1)] motion-reduce:transition-none",
            brand
              ? "bg-brand shadow-[0_6px_16px_-6px_rgb(86_47_247/0.75)] dark:shadow-[0_6px_18px_-6px_rgb(165_148_255/0.6)]"
              : "bg-card shadow-[0_1px_2px_rgb(26_18_64/0.12),0_4px_10px_-4px_rgb(26_18_64/0.25)] ring-1 ring-border/80 dark:bg-secondary",
          )}
          style={{ width: thumb.width, transform: `translateX(${thumb.left - 4}px)`, left: 4 }}
        />
      )}
      {options.map((option, i) => {
        const selected = i === index;
        return (
          <button
            key={option.value}
            ref={(el) => {
              refs.current[i] = el;
            }}
            type="button"
            role="radio"
            aria-checked={selected}
            aria-label={option.name}
            tabIndex={selected ? 0 : -1}
            disabled={disabled}
            onClick={() => onChange(option.value)}
            onKeyDown={(e) => {
              if (e.key === "ArrowRight" || e.key === "ArrowDown") move(e, 1);
              else if (e.key === "ArrowLeft" || e.key === "ArrowUp") move(e, -1);
            }}
            className={cn(
              "relative z-10 inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-full px-3 text-xs font-semibold whitespace-nowrap transition-colors duration-300 outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed [&_svg]:size-3.5 [&_svg]:shrink-0",
              selected
                ? brand
                  ? "text-brand-foreground"
                  : "text-foreground"
                : brand
                  ? "text-muted-foreground hover:text-brand"
                  : "text-muted-foreground hover:text-foreground",
              // Before the first measure, the chosen option draws its own thumb.
              selected && !thumb && (brand ? "bg-brand" : "bg-card shadow-sm dark:bg-secondary"),
            )}
          >
            {option.icon}
            {option.label}
          </button>
        );
      })}
    </div>
  );
}
