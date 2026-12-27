import { useEffect, useState } from "react";
import { useStore } from "@/lib/store";
import * as api from "@/lib/api";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { Badge } from "@/components/ui/badge";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirm-dialog";
import { IS_LINUX } from "@/lib/utils";
import { SettingRow } from "@/components/settings-layout";

export const STYLE_LABELS: Record<api.ModeStyle, string> = {
  default: "Same as above",
  clean: "Clean and grammar",
  bullets: "Executive bullets",
  raw: "No polish",
  custom: "My own instructions",
};

const STYLES = Object.keys(STYLE_LABELS) as api.ModeStyle[];

/** "slack, discord" → ["slack", "discord"] */
export function parseApps(text: string): string[] {
  const apps: string[] = [];
  for (const part of text.split(",")) {
    const app = part.trim();
    if (app && !apps.some((a) => a.toLowerCase() === app.toLowerCase())) apps.push(app);
  }
  return apps;
}

export function newMode(): api.Mode {
  return {
    id: `custom-${Date.now().toString(36)}`,
    name: "New mode",
    enabled: true,
    apps: [],
    style: "custom",
    prompt: "",
    use_clipboard: false,
    press_enter: false,
  };
}

async function saveModes(modes: api.Mode[]): Promise<boolean> {
  useStore.getState().patchSettings({ modes });
  try {
    await api.setSettings({ modes });
    return true;
  } catch (e) {
    toast.error(`Could not save modes: ${String(e)}`);
    const latest = await api.getSettings().catch(() => null);
    if (latest) useStore.getState().setSettings(latest);
    return false;
  }
}

function appName(app: api.ActiveApp | null): string | null {
  if (!app) return null;
  return app.name.trim() || app.title.trim() || null;
}

const DETECT_HELP = IS_LINUX
  ? "This desktop does not say which app is in front. On GNOME, install the Window Calls extension; on KDE, install kdotool. Then try again."
  : "Could not tell which app is in front.";

/** Counts down, then asks which application has the focus. */
function DetectApp() {
  const [lastApp, setLastApp] = useState<api.ActiveApp | null>(null);
  const [countdown, setCountdown] = useState(0);
  const [detected, setDetected] = useState<api.ActiveApp | null>(null);

  useEffect(() => {
    api.lastActiveApp().then(setLastApp).catch(() => {});
  }, []);

  const detect = async () => {
    setDetected(null);
    setCountdown(3);
    const timer = window.setInterval(() => setCountdown((c) => Math.max(c - 1, 0)), 1000);
    try {
      const app = await api.detectActiveApp(3000);
      if (app) setDetected(app);
      else toast.info(DETECT_HELP);
    } catch (e) {
      toast.error(`Could not detect the app: ${String(e)}`);
    } finally {
      window.clearInterval(timer);
      setCountdown(0);
    }
  };

  const shown = detected ?? lastApp;
  return (
    <div className="flex flex-wrap items-center justify-between gap-2 rounded-md bg-muted/50 px-3 py-2 text-xs">
      <span className="text-muted-foreground">
        {detected ? "Detected: " : "Last dictation went into: "}
        {appName(shown) ? (
          <code className="font-semibold text-foreground">{appName(shown)}</code>
        ) : (
          "not known yet"
        )}
        {shown?.title && shown.name && (
          <span className="text-muted-foreground"> ({shown.title})</span>
        )}
      </span>
      <Button size="sm" variant="outline" onClick={detect} disabled={countdown > 0}>
        {countdown > 0 ? `Switch to the app… ${countdown}` : "Detect an app"}
      </Button>
    </div>
  );
}

function ModeEditor({
  mode,
  onSave,
  onCancel,
}: {
  mode: api.Mode;
  onSave: (mode: api.Mode) => void;
  onCancel: () => void;
}) {
  const [draft, setDraft] = useState<api.Mode>(mode);
  const [appsText, setAppsText] = useState(mode.apps.join(", "));
  const set = (patch: Partial<api.Mode>) => setDraft((d) => ({ ...d, ...patch }));
  const custom = draft.style === "custom";
  const field = `mode-${mode.id}`;

  return (
    <div className="flex flex-col gap-2.5 border-t border-border/40 pt-2.5">
      <div className="grid gap-2 sm:grid-cols-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${field}-name`} className="text-xs font-semibold">
            Name
          </Label>
          <Input
            id={`${field}-name`}
            value={draft.name}
            onChange={(e) => set({ name: e.target.value })}
            className="text-xs"
          />
        </div>
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${field}-style`} className="text-xs font-semibold">
            Polish
          </Label>
          <Select value={draft.style} onValueChange={(v) => v && set({ style: v as api.ModeStyle })}>
            <SelectTrigger id={`${field}-style`} className="w-full">
              <SelectValue>{STYLE_LABELS[draft.style]}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              {STYLES.map((style) => (
                <SelectItem key={style} value={style}>
                  {STYLE_LABELS[style]}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      </div>
      <div className="flex flex-col gap-1">
        <Label htmlFor={`${field}-apps`} className="text-xs font-semibold">
          Apps
        </Label>
        <Input
          id={`${field}-apps`}
          value={appsText}
          onChange={(e) => setAppsText(e.target.value)}
          placeholder="slack, discord, gmail"
          className="text-xs font-mono"
        />
        <p className="text-[11px] text-muted-foreground">
          App names, or words from a window title such as "gmail" for Gmail in a browser. Separate
          them with commas.
        </p>
      </div>
      {custom && (
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${field}-prompt`} className="text-xs font-semibold">
            Instructions
          </Label>
          <Textarea
            id={`${field}-prompt`}
            value={draft.prompt}
            onChange={(e) => set({ prompt: e.target.value })}
            rows={4}
            placeholder="Write the dictation as a short, friendly reply."
            className="text-xs"
          />
          <p className="text-[11px] text-muted-foreground">
            The polish model also receives the app name and window title when available.
          </p>
        </div>
      )}
      {custom && (
        <div className="flex items-center justify-between gap-2">
          <div className="flex flex-col gap-0.5">
            <Label htmlFor={`${field}-clipboard`} className="text-xs">
              Use copied text
            </Label>
            <p className="text-[11px] text-muted-foreground">
              Sends the text on your clipboard along, so a reply can refer to the message you copied.
            </p>
          </div>
          <Switch
            id={`${field}-clipboard`}
            checked={draft.use_clipboard}
            onCheckedChange={(v) => set({ use_clipboard: v })}
          />
        </div>
      )}
      <div className="flex items-center justify-between gap-2">
        <div className="flex flex-col gap-0.5">
          <Label htmlFor={`${field}-enter`} className="text-xs">
            Press Enter after inserting
          </Label>
          <p className="text-[11px] text-muted-foreground">Sends chat messages as soon as they are typed.</p>
        </div>
        <Switch
          id={`${field}-enter`}
          checked={draft.press_enter}
          onCheckedChange={(v) => set({ press_enter: v })}
        />
      </div>
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="outline" onClick={onCancel}>
          Cancel
        </Button>
        <Button
          size="sm"
          disabled={!draft.name.trim() || (custom && !draft.prompt.trim())}
          onClick={() => onSave({ ...draft, name: draft.name.trim(), apps: parseApps(appsText) })}
        >
          Save
        </Button>
      </div>
    </div>
  );
}

/** Per-application polish, and editing selected text by voice. */
export function ModesSettings() {
  const settings = useStore((s) => s.settings);
  const modes = settings?.modes ?? [];
  const polishOn = (settings?.polish_provider ?? "off") !== "off";
  const [editing, setEditing] = useState<string | null>(null);
  const [adding, setAdding] = useState<api.Mode | null>(null);

  const replace = (mode: api.Mode) =>
    modes.some((m) => m.id === mode.id)
      ? modes.map((m) => (m.id === mode.id ? mode : m))
      : [...modes, mode];

  const toggle = (mode: api.Mode, enabled: boolean) => saveModes(replace({ ...mode, enabled }));

  const save = async (mode: api.Mode) => {
    if (await saveModes(replace(mode))) {
      setEditing(null);
      setAdding(null);
    }
  };

  const remove = async (mode: api.Mode) => {
    const confirmed = await confirmDialog({
      title: `Delete the "${mode.name}" mode?`,
      description: "Dictations into its apps will use the polish chosen above.",
      confirmLabel: "Delete",
      destructive: true,
    });
    if (confirmed) await saveModes(modes.filter((m) => m.id !== mode.id));
  };

  const handleEditByVoice = async (enabled: boolean) => {
    useStore.getState().patchSettings({ edit_by_voice: enabled });
    try {
      await api.setSettings({ edit_by_voice: enabled });
    } catch (e) {
      toast.error(`Could not save setting, so it was reverted: ${String(e)}`);
      const latest = await api.getSettings().catch(() => null);
      if (latest) useStore.getState().setSettings(latest);
    }
  };

  return (
    <>
      <SettingRow
        label="Modes"
        description="Polish each app's dictations in its own way: an email in Thunderbird, a short message in Slack, no changes in a terminal. Other apps use the polish above."
      >
        {!polishOn && (
          <p className="text-xs text-notice">
            Turn on AI voice polish above to use these styles. "Press Enter after inserting" works
            without it.
          </p>
        )}

        <DetectApp />

        {(modes.length > 0 || adding) && (
          <ul className="flex flex-col divide-y divide-border rounded-md border border-border">
            {modes.map((mode) => (
              <li key={mode.id} className="flex flex-col gap-2 px-3 py-2.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex min-w-0 flex-col gap-0.5">
                    <div className="flex items-center gap-2">
                      <span className="text-sm font-medium text-foreground">{mode.name}</span>
                      <Badge variant="outline">{STYLE_LABELS[mode.style]}</Badge>
                      {mode.press_enter && <Badge variant="outline">Sends</Badge>}
                    </div>
                    <span className="truncate text-xs text-muted-foreground">
                      {mode.apps.length ? mode.apps.join(", ") : "No apps yet"}
                    </span>
                  </div>
                  <div className="flex shrink-0 items-center gap-1">
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => setEditing(editing === mode.id ? null : mode.id)}
                    >
                      Edit
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => remove(mode)}>
                      Delete
                    </Button>
                    <Switch
                      className="ml-2"
                      aria-label={`Use the ${mode.name} mode`}
                      checked={mode.enabled}
                      onCheckedChange={(v) => toggle(mode, v)}
                    />
                  </div>
                </div>
                {editing === mode.id && (
                  <ModeEditor mode={mode} onSave={save} onCancel={() => setEditing(null)} />
                )}
              </li>
            ))}
            {adding && (
              <li className="flex flex-col gap-2 px-3 py-2.5">
                <span className="text-sm font-medium text-foreground">New mode</span>
                <ModeEditor mode={adding} onSave={save} onCancel={() => setAdding(null)} />
              </li>
            )}
          </ul>
        )}
        {!adding && (
          <div>
            <Button size="sm" variant="outline" onClick={() => setAdding(newMode())}>
              Add a mode
            </Button>
          </div>
        )}
      </SettingRow>

      <SettingRow
        label="Edit selected text by voice"
        htmlFor="edit-by-voice"
        description={
          <>
            Select text, then say "make this more formal", "translate this to Spanish" or "turn this
            into bullet points". The result replaces the selection. Needs AI voice polish; not used
            in terminals.
          </>
        }
        control={
          <Switch
            id="edit-by-voice"
            checked={settings?.edit_by_voice ?? false}
            onCheckedChange={handleEditByVoice}
            disabled={!polishOn}
          />
        }
      />
    </>
  );
}
