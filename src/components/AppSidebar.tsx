import { useEffect } from "react";
import type { LucideIcon } from "lucide-react";
import { Activity, BookOpen, Cpu, FileText, History, House, PanelLeftClose, PanelLeftOpen, Settings } from "lucide-react";
import { useStore } from "@/lib/store";
import { cn } from "@/lib/utils";
import { Mark } from "@/components/Mark";

export type TabId = "home" | "activity" | "dictionary" | "snippets" | "history" | "models" | "settings";

interface NavItem {
  id: TabId;
  label: string;
  icon: LucideIcon;
}

/** Grouped the way people use the app: dictate, tune the words, set it up. */
export const NAV_GROUPS: { label: string; items: NavItem[] }[] = [
  {
    label: "Dictation",
    items: [
      { id: "home", label: "Home", icon: House },
      { id: "history", label: "History", icon: History },
      { id: "activity", label: "Activity", icon: Activity },
    ],
  },
  {
    label: "Words",
    items: [
      { id: "dictionary", label: "Dictionary", icon: BookOpen },
      { id: "snippets", label: "Snippets", icon: FileText },
    ],
  },
  {
    label: "Setup",
    items: [
      { id: "models", label: "Models", icon: Cpu },
      { id: "settings", label: "Settings", icon: Settings },
    ],
  },
];

export const NAV_ITEMS = NAV_GROUPS.flatMap((group) => group.items);

/** Shown beside a link; History loads one page, so a full page reads "500+". */
function useCounts(): Partial<Record<TabId, string>> {
  const history = useStore((s) => s.history.length);
  const dictionary = useStore((s) => s.dictionary.length);
  const snippets = useStore((s) => s.snippets.length);
  const show = (n: number, cap?: number) => (n === 0 ? undefined : cap && n >= cap ? `${cap}+` : String(n));
  return { history: show(history, 500), dictionary: show(dictionary), snippets: show(snippets) };
}

/** True while a real dictation is on air; a microphone test is not. */
function useOnAir(): boolean {
  const recording = useStore((s) => s.recording);
  const mode = useStore((s) => s.recordingMode);
  return recording && mode !== "test";
}

function StatusBlock({ collapsed, onOpenModels, live }: { collapsed: boolean; onOpenModels: () => void; live: boolean }) {
  const recording = useStore((s) => s.recording);
  const ready = useStore((s) => s.models?.stt_ready ?? false);
  const hydrated = useStore((s) => s.hydrated);
  const modelName = useStore((s) => s.catalog.find((m) => m.id === s.settings?.stt_model)?.name);

  const state = recording ? "Recording" : !hydrated ? "Starting" : ready ? "Ready" : "Model needed";
  const dot = recording
    ? "animate-od-blink bg-current"
    : !hydrated
      ? "bg-white/40"
      : ready
        ? "bg-[#C6F24E]"
        : "bg-[#F0C274]";
  const detail = modelName ?? "No model selected";

  return (
    <button
      type="button"
      onClick={onOpenModels}
      title={collapsed ? `${state}: ${detail}` : "Open Models"}
      aria-label={`${state}, ${detail}. Open Models`}
      className={cn(
        "flex w-full cursor-pointer items-center rounded-xl text-left transition-colors duration-150 focus-visible:outline-2 focus-visible:outline-current",
        live ? "bg-black/10 hover:bg-black/15" : "bg-white/10 hover:bg-white/15",
        collapsed ? "size-10 justify-center self-center" : "gap-3 px-3 py-2.5",
      )}
    >
      <span className="relative flex size-2.5 shrink-0" aria-hidden>
        {recording && <span className="absolute inset-0 animate-od-ping rounded-full bg-current" />}
        <span className={cn("relative size-2.5 rounded-full", dot)} />
      </span>
      {!collapsed && (
        <span className="flex min-w-0 flex-col">
          <span className="font-wide text-[13px] font-bold">{recording ? "On air" : state}</span>
          <span className={cn("truncate text-xs", live ? "text-sidebar-live-muted" : "text-sidebar-muted")}>{detail}</span>
        </span>
      )}
    </button>
  );
}

export function AppSidebar({
  tab,
  onSelect,
  collapsed,
  onToggle,
}: {
  tab: TabId;
  onSelect: (tab: TabId) => void;
  collapsed: boolean;
  onToggle: () => void;
}) {
  const counts = useCounts();
  const live = useOnAir();

  // Ctrl+B (Cmd+B on a Mac) folds the sidebar, as in most desktop apps.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "b") {
        event.preventDefault();
        onToggle();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onToggle]);

  const muted = live ? "text-sidebar-live-muted" : "text-sidebar-muted";

  return (
    <aside
      aria-label="Sidebar"
      data-live={live || undefined}
      className={cn(
        "flex shrink-0 flex-col transition-[width,background-color,color] duration-500 ease-(--ease-fluid)",
        live ? "bg-sidebar-live text-sidebar-live-foreground" : "bg-sidebar text-sidebar-foreground",
        collapsed ? "w-16" : "w-54",
      )}
    >
      <div className={cn("flex h-16 shrink-0 items-center gap-2.5", collapsed ? "justify-center" : "px-4")}>
        <Mark className="size-8 rounded-[9px] shadow-[0_2px_8px_rgb(0_0_0/0.25)]" />
        {!collapsed && (
          <span className="flex min-w-0 flex-col leading-tight">
            <span className="font-wide truncate text-[15px] font-extrabold">OpenDictate</span>
            <span className={cn("truncate text-xs", muted)}>Runs on this device</span>
          </span>
        )}
      </div>

      <nav className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-3 pt-3">
        {NAV_GROUPS.map((group, index) => (
          <div key={group.label} role="group" aria-label={group.label} className="flex flex-col gap-0.5">
            {collapsed ? (
              index > 0 && <span className="mx-auto mb-1.5 h-px w-6 bg-current opacity-20" aria-hidden />
            ) : (
              <span className={cn("px-3 pb-1.5 text-xs font-medium", muted)} aria-hidden>
                {group.label}
              </span>
            )}
            {group.items.map((item) => {
              const active = tab === item.id;
              const count = counts[item.id];
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => onSelect(item.id)}
                  title={collapsed ? item.label : undefined}
                  aria-current={active ? "page" : undefined}
                  className={cn(
                    "flex h-9 cursor-pointer items-center rounded-full text-[13.5px] transition-[background-color,color,box-shadow] duration-150 focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-current",
                    collapsed ? "mx-auto w-10 justify-center" : "gap-2.5 px-3",
                    active
                      ? live
                        ? "bg-sidebar-live-foreground font-semibold text-sidebar-live"
                        : "bg-sidebar-primary font-semibold text-sidebar-primary-foreground shadow-[0_2px_10px_rgb(0_0_0/0.18)]"
                      : live
                        ? "text-sidebar-live-foreground hover:bg-black/10"
                        : "text-sidebar-foreground/90 hover:bg-sidebar-accent hover:text-sidebar-foreground",
                  )}
                >
                  <item.icon
                    className={cn("size-4 shrink-0", active && !live && "text-brand dark:text-[#562FF7]")}
                    strokeWidth={active ? 2.25 : 1.75}
                  />
                  {!collapsed && <span className="min-w-0 flex-1 truncate text-left">{item.label}</span>}
                  {!collapsed && count && (
                    <span
                      className={cn(
                        "rounded-full px-1.5 text-[11px] leading-5 font-medium tabular-nums",
                        active ? "bg-black/8 dark:bg-black/10" : live ? "bg-black/10" : "bg-white/15",
                      )}
                      aria-hidden
                    >
                      {count}
                    </span>
                  )}
                </button>
              );
            })}
          </div>
        ))}
      </nav>

      <div className={cn("flex shrink-0 flex-col gap-2 p-3", collapsed && "items-center")}>
        <StatusBlock collapsed={collapsed} live={live} onOpenModels={() => onSelect("models")} />
        <div className={cn("flex items-center", collapsed ? "justify-center" : "justify-between pl-3")}>
          {!collapsed && <span className={cn("text-xs tabular-nums", muted)}>Version {__APP_VERSION__}</span>}
          <button
            type="button"
            onClick={onToggle}
            title={collapsed ? "Expand sidebar (Ctrl+B)" : "Collapse sidebar (Ctrl+B)"}
            aria-label={collapsed ? "Expand sidebar" : "Collapse sidebar"}
            className={cn(
              "flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-full transition-colors focus-visible:outline-2 focus-visible:outline-current",
              live ? "hover:bg-black/10" : "hover:bg-sidebar-accent",
              muted,
            )}
          >
            {collapsed ? <PanelLeftOpen className="size-4" /> : <PanelLeftClose className="size-4" />}
          </button>
        </div>
      </div>
    </aside>
  );
}
