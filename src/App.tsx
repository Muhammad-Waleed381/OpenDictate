import { useCallback, useEffect, useState } from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { useStore } from "@/lib/store";
import * as api from "@/lib/api";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Mic, Square } from "lucide-react";
import { AppSidebar, NAV_ITEMS, type TabId } from "@/components/AppSidebar";
import { Onboarding } from "@/components/Onboarding";
import { Toaster, toast } from "@/components/ui/toast";
import { ConfirmDialogHost } from "@/components/ui/confirm-dialog";
import { DockButton } from "@/components/DockButton";
import { UpdatePrompt } from "@/components/UpdatePrompt";
import { WhatsNew } from "@/components/WhatsNew";
import { StarPrompt } from "@/components/StarPrompt";
import { useRecording } from "@/lib/useRecording";
import { HomeTab } from "@/components/tabs/HomeTab";
import { SettingsTab } from "@/components/tabs/SettingsTab";
import { DictionaryTab } from "@/components/tabs/DictionaryTab";
import { HistoryTab } from "@/components/tabs/HistoryTab";
import { HeatmapTab } from "@/components/tabs/HeatmapTab";
import { SnippetsTab } from "@/components/tabs/SnippetsTab";
import { ModelsTab } from "@/components/tabs/ModelsTab";



/**
 * A terminal model event (ready, cancelled, error). When this window started
 * the installation, `downloadModel` is still awaiting `ensure_model` and its
 * `finally` owns the cleanup: finishing here first would clear
 * `cancellingModels` before the rejection arrives and turn a cancel into a
 * reported failure. Installs started elsewhere are finished here.
 */
function settleModelEvent(file: string | undefined) {
  const store = useStore.getState();
  if (file && store.modelDownloads.includes(file)) return;
  if (file) store.finishModel(file);
  store.removeModelProgress("silero-vad-v4");
  store.removeModelProgress("silero_vad");
  store.refreshModelState().catch(() => {});
}

function useOpenDictateEvents(trackHistory = false) {
  useEffect(() => {
    const store = useStore.getState();
    let statsTimer: number | undefined;
    const onHistoryChange = (change: api.HistoryChange) => {
      store.applyHistoryChange(change);
      if (change.kind === "audio" || statsTimer !== undefined) return;
      // Continuous dictation may commit several phrases in one interval.
      statsTimer = window.setTimeout(() => {
        statsTimer = undefined;
        store.refreshStats().catch(() => {});
      }, 1000);
    };
    const onDockState = (event: Event) => {
      store.setOverlayState((event as CustomEvent<api.OverlayState>).detail);
    };
    const onDockPartial = (event: Event) => {
      store.setPartial((event as CustomEvent<api.PartialPayload>).detail.text);
    };
    window.addEventListener("opendictate:overlay-state", onDockState);
    window.addEventListener("opendictate:partial", onDockPartial);
    const subs: Promise<UnlistenFn>[] = [
      api.onOverlayState((payload) => store.setOverlayState(payload)),
      api.onAudioLevel((payload) => store.setLevel(payload.rms)),
      api.onModelProgress((payload) => store.addModelProgress(payload)),
      api.onModelCancelled((payload) => settleModelEvent(payload.file)),
      api.onModelError((payload) => settleModelEvent(payload.file)),
      api.onModelsReady((payload) => settleModelEvent(payload.file)),
      api.onModelsStatusChanged(() => store.refreshModels().catch(() => {})),
      ...(trackHistory ? [api.onHistoryUpdated(onHistoryChange)] : []),
      api.onPartial((payload) => store.setPartial(payload.text)),
      api.onRecordingChanged((payload) => {
        // The live caption belongs to one recording.
        store.setPartial("");
        store.setRecording(payload.recording, payload.feedback);
      }),
      api.onDictationError((payload) => toast.error(payload.message)),
      api.onDockPosition((pos) => {
        const cur = useStore.getState().settings;
        if (cur) {
          useStore.getState().setSettings({ ...cur, dock_position: pos });
        }
      }),
    ];
    let cancelled = false;
    const unlisteners: UnlistenFn[] = [];
    subs.forEach((sub) => {
      sub
        .then((unlisten) => {
          if (cancelled) unlisten();
          else unlisteners.push(unlisten);
        })
        .catch(() => {
          // Event API unavailable (e.g. window teardown): nothing to clean up.
        });
    });
    return () => {
      cancelled = true;
      window.clearTimeout(statsTimer);
      unlisteners.forEach((unlisten) => unlisten());
      window.removeEventListener("opendictate:overlay-state", onDockState);
      window.removeEventListener("opendictate:partial", onDockPartial);
    };
  }, [trackHistory]);
}

function RecordingButton() {
  const { recording, busy, toggle } = useRecording();

  return (
    <Button
      onClick={toggle}
      disabled={busy}
      size="sm"
      className={
        recording
          ? "border-transparent bg-record-live-foreground text-record-live hover:bg-record-live-foreground/90"
          : "border-transparent bg-record text-record-foreground shadow-[0_2px_10px_-2px_rgb(243_84_208/0.6)] hover:bg-record-hover dark:shadow-none"
      }
    >
      {recording ? <Square className="size-3 fill-current" aria-hidden /> : <Mic aria-hidden />}
      {recording ? "Stop" : "Record"}
    </Button>
  );
}

function Header({ title, showRecord }: { title: string; showRecord: boolean }) {
  const recording = useStore((s) => s.recording);

  return (
    <header className="flex h-18 shrink-0 items-center gap-3 px-7 pt-1 text-foreground">
      <h1 className="font-wide truncate text-[26px] leading-none font-extrabold">{title}</h1>
      <span
        className={cn(
          "ml-auto flex h-7 items-center gap-2 rounded-full px-3 text-xs font-semibold transition-colors duration-300",
          recording ? "bg-record-live text-record-live-foreground" : "bg-card text-muted-foreground shadow-panel",
        )}
      >
        <span className="relative flex size-2" aria-hidden>
          {recording && <span className="absolute inset-0 animate-od-ping rounded-full bg-current" />}
          <span className={cn("relative size-2 rounded-full", recording ? "bg-current" : "bg-input")} />
        </span>
        {recording ? "Recording" : "Idle"}
      </span>
      {(showRecord || recording) && <RecordingButton />}
    </header>
  );
}

export function MainApp() {
  const settings = useStore((s) => s.settings);
  // Tabs are deep-linkable via location.hash (#settings, #activity, …).
  const [tab, setTab] = useState<TabId>(() => {
    const h = window.location.hash.slice(1) as TabId;
    return NAV_ITEMS.some((t) => t.id === h) ? h : "home";
  });
  const [collapsed, setCollapsed] = useState<boolean>(
    () => localStorage.getItem("od:sidebar") === "collapsed",
  );

  const switchTab = (t: TabId) => {
    setTab(t);
    window.history.replaceState(null, "", `#${t}`);
  };

  const toggleSidebar = useCallback(() => {
    setCollapsed((c) => {
      localStorage.setItem("od:sidebar", c ? "expanded" : "collapsed");
      return !c;
    });
  }, []);

  useOpenDictateEvents(true);

  useEffect(() => {
    useStore.getState().refreshAll().catch(() => {});
  }, []);

  // Headsets come and go while the app is open.
  useEffect(() => {
    const refreshMics = () => {
      api
        .listMics()
        .then((mics) => useStore.getState().setMics(mics))
        .catch(() => {});
    };
    window.addEventListener("focus", refreshMics);
    return () => window.removeEventListener("focus", refreshMics);
  }, []);

  // In-app links such as "Change model" navigate by hash.
  useEffect(() => {
    const onHashChange = () => {
      const next = window.location.hash.slice(1) as TabId;
      if (NAV_ITEMS.some((t) => t.id === next)) setTab(next);
    };
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, []);

  useEffect(() => {
    const unlistenPromise = api.onTranscript((payload) => {
      // The event is the authoritative outcome of an insertion, so it also
      // carries the recording duration.
      useStore.setState({
        lastResult: { ...payload, duration_ms: payload.duration_ms ?? 0 },
      });
    });
    const unlistenUndone = api.onLastInsertUndone(() => {
      useStore.setState((state) =>
        state.lastResult
          ? {
              lastResult: {
                ...state.lastResult,
                injected: false,
                copied: false,
                undone: true,
              },
            }
          : {},
      );
    });
    return () => {
      unlistenPromise.then((fn) => fn()).catch(() => {});
      unlistenUndone.then((fn) => fn()).catch(() => {});
    };
  }, []);

  return (
    <div className="flex h-screen flex-col bg-background text-foreground">
      <div className="flex min-h-0 flex-1">
        <AppSidebar tab={tab} onSelect={switchTab} collapsed={collapsed} onToggle={toggleSidebar} />
        <div className="flex min-w-0 flex-1 flex-col">
          <Header
            title={NAV_ITEMS.find((t) => t.id === tab)?.label ?? "OpenDictate"}
            showRecord={tab !== "home"}
          />
          <main className="flex-1 overflow-y-auto px-7 pt-1 pb-8">
            <div key={tab} className="animate-od-slide-up">
              {tab === "home" && <HomeTab />}
              {tab === "activity" && <HeatmapTab />}
              {tab === "dictionary" && <DictionaryTab />}
              {tab === "snippets" && <SnippetsTab />}
              {tab === "history" && <HistoryTab />}
              {tab === "models" && <ModelsTab />}
              {tab === "settings" && <SettingsTab />}
            </div>
          </main>
        </div>
      </div>
      {settings && !settings.onboarded && <Onboarding />}
      {settings?.onboarded && settings.check_updates !== false && <UpdatePrompt />}
      <WhatsNew />
      {settings?.onboarded && <StarPrompt />}
      <Toaster />
      <ConfirmDialogHost />
    </div>
  );
}

export function DockApp() {
  useOpenDictateEvents();

  useEffect(() => {
    // The dock is its own window with its own store: it reloads settings
    // whenever any window changes them, so the hotkey in its tooltip and
    // its position stay current.
    let requested = 0;
    const load = () => {
      const request = ++requested;
      api
        .getSettings()
        .then((s) => {
          if (request === requested) useStore.getState().setSettings(s);
        })
        .catch(() => {});
    };
    load();
    let active = true;
    let unlisten: UnlistenFn | undefined;
    api
      .onSettingsChanged(load)
      .then((off) => (active ? (unlisten = off) : off()))
      .catch(() => {});
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  return (
    <div className="fixed inset-x-0 bottom-0 h-10 w-full overflow-hidden">
      <DockButton />
    </div>
  );
}
