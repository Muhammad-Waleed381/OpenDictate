import { useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Star } from "lucide-react";
import { Button } from "@/components/ui/button";
import { toast } from "@/components/ui/toast";
import { useStore } from "@/lib/store";
import { useWhatsNew } from "@/lib/whats-new";
import {
  REPO_URL,
  afterDismiss,
  readStarPrompt,
  shouldAskForStar,
  writeStarPrompt,
} from "@/lib/star-prompt";

/** Waits a moment after the window opens, so it never arrives with the page. */
const SHOW_DELAY_MS = 2500;

/**
 * A quiet card in the top right asking for a GitHub star, once the app has
 * been used for a while. It blocks nothing and steps aside for What's new.
 */
export function StarPrompt() {
  const sessions = useStore((s) => s.stats?.total_sessions ?? 0);
  const whatsNewOpen = useWhatsNew((s) => s.open);
  const [visible, setVisible] = useState(false);

  useEffect(() => {
    if (visible || whatsNewOpen || !shouldAskForStar(readStarPrompt(), sessions, Date.now())) return;
    const timer = window.setTimeout(() => setVisible(true), SHOW_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [sessions, whatsNewOpen, visible]);

  if (!visible || whatsNewOpen) return null;

  const star = () => {
    writeStarPrompt({ ...readStarPrompt(), done: true });
    setVisible(false);
    openUrl(REPO_URL).catch((e) => toast.error(`Could not open GitHub: ${String(e)}`));
  };

  const notNow = () => {
    writeStarPrompt(afterDismiss(readStarPrompt(), Date.now()));
    setVisible(false);
  };

  return (
    <aside
      aria-label="Star OpenDictate on GitHub"
      className="animate-od-pop fixed top-20 right-5 z-40 flex w-68 flex-col gap-3 rounded-xl border border-(--panel-border) bg-popover p-4 text-popover-foreground shadow-float"
    >
      <div className="flex gap-3">
        <Star className="mt-0.5 size-[18px] shrink-0 fill-brand/15 text-brand" aria-hidden />
        <div className="flex flex-col gap-1">
          <h2 className="text-sm font-semibold">Enjoying OpenDictate?</h2>
          <p className="text-[13px] leading-relaxed text-pretty text-muted-foreground">
            It's free and open source. A star helps other people find it.
          </p>
        </div>
      </div>
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="ghost" onClick={notNow}>
          Not now
        </Button>
        <Button size="sm" onClick={star}>
          <Star aria-hidden />
          Star on GitHub
        </Button>
      </div>
    </aside>
  );
}
