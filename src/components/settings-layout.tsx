import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ComponentType, ReactNode } from "react";
import { Info } from "lucide-react";
import { Label } from "@/components/ui/label";
import { cn } from "@/lib/utils";

type Icon = ComponentType<{ className?: string; "aria-hidden"?: boolean }>;

/**
 * A titled group of settings. The rows sit in one floating panel, separated
 * by hairlines, so related settings read as one block.
 */
export function SettingsSection({
  id,
  title,
  icon: IconComponent,
  description,
  footer,
  className,
  children,
}: {
  id: string;
  title: string;
  icon?: Icon;
  description?: ReactNode;
  footer?: ReactNode;
  className?: string;
  children: ReactNode;
}) {
  return (
    <section
      id={`settings-${id}`}
      aria-labelledby={`${id}-title`}
      className={cn("flex scroll-mt-16 flex-col gap-3.5", className)}
    >
      <div className="flex flex-col gap-1 px-1">
        <h2 id={`${id}-title`} className="flex items-center gap-2.5 font-wide text-lg font-bold text-foreground">
          {IconComponent && <IconComponent className="size-[18px] shrink-0 text-brand" aria-hidden />}
          {title}
        </h2>
        {description && <p className="text-[13px] text-muted-foreground">{description}</p>}
      </div>
      <div className="panel flex flex-col divide-y divide-border overflow-hidden">{children}</div>
      {footer}
    </section>
  );
}

/**
 * One setting: its name and a short explanation on the left, the control on
 * the right. Extra controls that belong to it (revealed when it is on, for
 * example) go in `children`, below.
 */
export function SettingRow({
  label,
  htmlFor,
  description,
  control,
  children,
  className,
}: {
  label: ReactNode;
  htmlFor?: string;
  description?: ReactNode;
  control?: ReactNode;
  children?: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cn(
        "flex flex-col gap-4 px-6 py-[18px] transition-colors duration-150 hover:bg-brand/[0.025]",
        className,
      )}
    >
      <div className="flex items-center justify-between gap-8">
        <div className="flex min-w-0 flex-col gap-1">
          {htmlFor ? (
            <Label htmlFor={htmlFor} className="text-sm leading-snug font-semibold">
              {label}
            </Label>
          ) : (
            <span className="text-sm leading-snug font-semibold text-foreground">{label}</span>
          )}
          {description && (
            <div className="max-w-[68ch] text-[13px] leading-relaxed text-muted-foreground">{description}</div>
          )}
        </div>
        {control && <div className="flex shrink-0 items-center gap-2">{control}</div>}
      </div>
      {children}
    </div>
  );
}

/**
 * Settings revealed by the row above them, set into a tray of the floor's
 * colour, so they read as part of that row rather than a new block.
 */
export function SettingDetails({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div className={cn("flex animate-od-slide-up flex-col gap-4 rounded-2xl bg-background p-4", className)}>
      {children}
    </div>
  );
}

/** A labelled field inside SettingDetails. */
export function DetailField({
  label,
  htmlFor,
  hint,
  children,
  inline = false,
}: {
  label: ReactNode;
  htmlFor?: string;
  hint?: ReactNode;
  children: ReactNode;
  inline?: boolean;
}) {
  if (inline) {
    return (
      <div className="flex items-center justify-between gap-4">
        <div className="flex min-w-0 flex-col gap-0.5">
          <Label htmlFor={htmlFor} className="text-[13px] font-semibold">
            {label}
          </Label>
          {hint && <span className="text-xs leading-relaxed text-muted-foreground">{hint}</span>}
        </div>
        <div className="flex shrink-0 items-center gap-2">{children}</div>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-1.5">
      <Label htmlFor={htmlFor} className="text-[13px] font-semibold">
        {label}
      </Label>
      {children}
      {hint && <span className="text-xs leading-relaxed text-muted-foreground">{hint}</span>}
    </div>
  );
}

/** A tip under a section: an aside, not a setting. */
export function SettingNote({ children }: { children: ReactNode }) {
  return (
    <div className="flex items-start gap-2.5 px-2 text-xs leading-relaxed text-muted-foreground">
      <Info className="mt-px size-3.5 shrink-0 text-brand" aria-hidden />
      <div className="max-w-[80ch]">{children}</div>
    </div>
  );
}

/** A key as it is printed on the keyboard. */
export function Keycap({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <kbd
      className={cn(
        "inline-flex h-7 min-w-7 items-center justify-center rounded-lg border border-border bg-card px-2 font-sans text-xs font-semibold text-foreground shadow-[0_1px_2px_rgb(26_18_64/0.1)]",
        className,
      )}
    >
      {children}
    </kbd>
  );
}

export type SettingsNavItem = { id: string; title: string; icon: Icon };

/**
 * The section index that stays at the top of the page while it scrolls.
 * It follows the reader: the pill of the section in view is lit.
 */
export function SettingsNav({ items }: { items: SettingsNavItem[] }) {
  const [active, setActive] = useState(items[0]?.id);
  const navRef = useRef<HTMLElement>(null);
  // A click scrolls past other sections; they must not steal the highlight.
  const pinned = useRef<number | null>(null);

  useEffect(() => {
    if (typeof IntersectionObserver === "undefined") return;
    const root = navRef.current?.closest("main") ?? null;
    const visible = new Set<string>();
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const id = entry.target.id.replace(/^settings-/, "");
          if (entry.isIntersecting) visible.add(id);
          else visible.delete(id);
        }
        if (pinned.current !== null) return;
        const first = items.find((item) => visible.has(item.id));
        if (first) setActive(first.id);
      },
      { root, rootMargin: "-64px 0px -55% 0px" },
    );
    for (const item of items) {
      const el = document.getElementById(`settings-${item.id}`);
      if (el) observer.observe(el);
    }
    return () => observer.disconnect();
  }, [items]);

  // Narrow windows scroll the bar sideways: the far edge fades to say so.
  const listRef = useRef<HTMLUListElement>(null);
  const [overflowing, setOverflowing] = useState(false);
  useEffect(() => {
    const list = listRef.current;
    if (!list || typeof ResizeObserver === "undefined") return;
    const measure = () => setOverflowing(list.scrollWidth > list.clientWidth + 1);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(list);
    return () => observer.disconnect();
  }, []);

  // And the lit pill is kept in view.
  useEffect(() => {
    const pill = navRef.current?.querySelector<HTMLElement>('[aria-current="true"]');
    const list = pill?.closest("ul");
    if (!pill || !list || list.scrollWidth <= list.clientWidth) return;
    const left = pill.offsetLeft - list.clientWidth / 2 + pill.offsetWidth / 2;
    list.scrollTo?.({ left, behavior: "smooth" });
  }, [active]);

  // The lit pill is one violet thumb that slides from section to section.
  const [thumb, setThumb] = useState<{ left: number; width: number } | null>(null);
  useLayoutEffect(() => {
    const measure = () => {
      const pill = navRef.current?.querySelector<HTMLElement>('[aria-current="true"]');
      if (pill && pill.offsetWidth > 0) setThumb({ left: pill.offsetLeft, width: pill.offsetWidth });
    };
    measure();
    if (typeof ResizeObserver === "undefined" || !listRef.current) return;
    const observer = new ResizeObserver(measure);
    observer.observe(listRef.current);
    return () => observer.disconnect();
  }, [active]);

  const go = (id: string) => {
    setActive(id);
    if (pinned.current !== null) window.clearTimeout(pinned.current);
    pinned.current = window.setTimeout(() => (pinned.current = null), 900);
    const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    document.getElementById(`settings-${id}`)?.scrollIntoView({ behavior: reduce ? "auto" : "smooth", block: "start" });
  };

  return (
    <nav
      ref={navRef}
      aria-label="Settings sections"
      className="sticky -top-1 z-20 -mx-7 mb-1 bg-background/95 px-7 pt-3.5 pb-2.5 backdrop-blur-md"
    >
      <div className="inline-flex max-w-full rounded-full bg-card p-1 shadow-[0_1px_2px_rgb(26_18_64/0.06),0_10px_28px_-14px_rgb(26_18_64/0.35)] ring-1 ring-border/70 dark:shadow-none">
        <ul
          ref={listRef}
          className={cn(
            "relative flex min-w-0 gap-0.5 overflow-x-auto [scrollbar-width:none]",
            overflowing && "[mask-image:linear-gradient(to_right,black_calc(100%-40px),transparent)] pr-8",
          )}
        >
          {thumb && (
            <li
              aria-hidden
              className="pointer-events-none absolute inset-y-0 left-0 rounded-full bg-brand shadow-[0_6px_16px_-6px_rgb(86_47_247/0.75)] transition-[transform,width] duration-500 ease-[cubic-bezier(0.3,1.3,0.45,1)] motion-reduce:transition-none dark:shadow-[0_6px_18px_-6px_rgb(165_148_255/0.6)]"
              style={{ width: thumb.width, transform: `translateX(${thumb.left}px)` }}
            />
          )}
          {items.map(({ id, title, icon: IconComponent }) => {
            const on = id === active;
            return (
              <li key={id} className="shrink-0">
                <button
                  type="button"
                  aria-current={on ? "true" : undefined}
                  onClick={() => go(id)}
                  className={cn(
                    "group relative z-10 inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-full px-3.5 text-[13px] font-semibold whitespace-nowrap transition-colors duration-300 outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    on
                      ? cn("text-brand-foreground", !thumb && "bg-brand")
                      : "text-muted-foreground hover:bg-brand/8 hover:text-brand",
                  )}
                >
                  <IconComponent
                    className={cn(
                      "size-3.5 shrink-0 transition-transform duration-300 ease-fluid",
                      on ? "scale-110" : "group-hover:-rotate-6",
                    )}
                    aria-hidden
                  />
                  {title}
                </button>
              </li>
            );
          })}
        </ul>
      </div>
    </nav>
  );
}
