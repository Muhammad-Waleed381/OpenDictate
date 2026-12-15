import { useEffect, useRef } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowUpRight } from "lucide-react";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Mark } from "@/components/Mark";
import { toast } from "@/components/ui/toast";
import { useStore } from "@/lib/store";
import {
  WHATS_NEW,
  readSeenVersion,
  releaseNotesUrl,
  shouldShowWhatsNew,
  useWhatsNew,
} from "@/lib/whats-new";

/**
 * What changed in this version, once, the first time the window opens after
 * an update. Settings → Updates opens it again.
 */
export function WhatsNew({ version = __APP_VERSION__ }: { version?: string }) {
  const onboarded = useStore((s) => s.settings?.onboarded ?? false);
  const open = useWhatsNew((s) => s.open);
  const close = useWhatsNew((s) => s.close);
  const notes = WHATS_NEW[version];
  // Focus starts on the way out, not on the link to GitHub.
  const gotIt = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (shouldShowWhatsNew(readSeenVersion(), version, onboarded)) {
      useWhatsNew.getState().show();
    }
  }, [version, onboarded]);

  if (!notes) return null;

  const openNotes = () => {
    openUrl(releaseNotesUrl(version)).catch((e) =>
      toast.error(`Could not open the release notes: ${String(e)}`),
    );
  };

  return (
    <Dialog open={open} onOpenChange={(next) => !next && close()}>
      <DialogContent
        initialFocus={gotIt}
        className="flex max-h-[calc(100dvh-3rem)] flex-col gap-0 overflow-hidden p-0 sm:max-w-lg [&>[data-slot=dialog-close]]:top-4 [&>[data-slot=dialog-close]]:right-4 [&>[data-slot=dialog-close]]:text-white [&>[data-slot=dialog-close]:hover]:bg-white/15">
        <div className="relative isolate shrink-0 overflow-hidden bg-sidebar p-6 pb-5 text-sidebar-foreground">
          {/* The broadcast rings of the On air wall, sending out the version. */}
          <svg
            className="pointer-events-none absolute -top-28 -right-28 -z-10 size-72 opacity-15"
            viewBox="0 0 440 440"
            fill="none"
            stroke="currentColor"
            aria-hidden
          >
            {[60, 110, 160, 210].map((r, i) => (
              <circle
                key={r}
                cx="220"
                cy="220"
                r={r}
                strokeWidth={i === 0 ? 28 : 2}
                className="animate-od-ring"
                style={{ animationDelay: `${i * 90}ms` }}
              />
            ))}
          </svg>
          <DialogHeader>
            <div className="flex items-center gap-3">
              <Mark className="size-9 rounded-[10px] shadow-[0_2px_8px_rgb(0_0_0/0.25)]" />
              <DialogTitle className="font-wide text-xl font-extrabold">What's new in {version}</DialogTitle>
            </div>
            <DialogDescription className="text-pretty text-sidebar-muted">{notes.summary}</DialogDescription>
          </DialogHeader>
        </div>

        <ul className="min-h-0 flex-1 divide-y divide-border overflow-y-auto px-6">
          {notes.highlights.map(({ icon: Icon, title, body }, i) => (
            <li
              key={title}
              className="animate-od-slide-up flex gap-3.5 py-3"
              style={{ animationDelay: `${120 + i * 60}ms` }}
            >
              <Icon className="mt-0.5 size-[18px] shrink-0 text-brand" aria-hidden />
              <div className="flex min-w-0 flex-col gap-1">
                <h3 className="text-sm leading-snug font-semibold text-foreground">{title}</h3>
                <p className="text-[13px] leading-relaxed text-pretty text-muted-foreground">{body}</p>
              </div>
            </li>
          ))}
        </ul>

        <div className="flex shrink-0 items-center justify-between gap-2 border-t border-border bg-muted px-5 py-3.5">
          <Button variant="ghost" className="text-muted-foreground" onClick={openNotes}>
            Full release notes
            <ArrowUpRight aria-hidden />
          </Button>
          <Button ref={gotIt} onClick={close}>
            Got it
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
