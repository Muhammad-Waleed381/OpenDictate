import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useModelCatalog, useStore } from "@/lib/store";
import * as api from "@/lib/api";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirm-dialog";
import { ClipboardPaste, Copy, Download, Pencil, Play, RefreshCw, Search, Square, Trash2 } from "lucide-react";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { calculateWpm, calculateAggregateSpeed, cn, DEFAULT_HOTKEY, formatHotkey, wordsWorthLearning } from "@/lib/utils";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

// Building a formatter is the slow part of toLocaleString, so every row shares
// one. The options match toLocaleString's default output.
const DATE_FORMAT = new Intl.DateTimeFormat(undefined, {
  year: "numeric",
  month: "numeric",
  day: "numeric",
  hour: "numeric",
  minute: "2-digit",
  second: "2-digit",
});

function formatDate(value: string): string {
  const num = Number(value);
  const date = new Date(Number.isFinite(num) && num < 1e12 ? num * 1000 : value);
  if (Number.isNaN(date.getTime())) return value;
  return DATE_FORMAT.format(date);
}

function formatDuration(ms: number): string {
  if (!ms || ms <= 0) return "< 1s";
  const sec = ms / 1000;
  if (ms < 59_950) return `${sec.toFixed(1)}s`;
  const rounded = Math.round(sec);
  const mins = Math.floor(rounded / 60);
  const remSec = rounded % 60;
  return `${mins}m ${remSec}s`;
}

/** The backend returns history in pages of this size. */
const PAGE = 500;
/** Rows drawn at first and added each time the list end scrolls into view. */
const RENDER_STEP = 50;

interface RowProps {
  entry: api.HistoryEntry;
  selected: boolean;
  expanded: boolean;
  editing: boolean;
  editText?: string;
  onEditText?: (text: string) => void;
  onSave?: () => void;
  onCancel?: () => void;
  onToggleSelect: (id: number) => void;
  onToggleExpand: (id: number) => void;
  onBeginEdit: (entry: api.HistoryEntry) => void;
  onInsert: (text: string) => void;
  onCopy: (text: string) => void;
  onDelete: (id: number) => void;
  playing: boolean;
  onPlay: (id: number) => void;
  onReprocess: (entry: api.HistoryEntry) => void;
}

/** Redraws only when its own entry or state changes, not when another row does. */
const HistoryRow = memo(function HistoryRow({
  entry,
  selected,
  expanded,
  editing,
  editText,
  onEditText,
  onSave,
  onCancel,
  onToggleSelect,
  onToggleExpand,
  onBeginEdit,
  onInsert,
  onCopy,
  onDelete,
  playing,
  onPlay,
  onReprocess,
}: RowProps) {
  const wpm = calculateWpm(entry.text, entry.duration_ms);
  return (
    <TableRow className={`group ${selected ? "bg-muted/40" : ""}`}>
      <TableCell>
        <input
          type="checkbox"
          className="size-4 cursor-pointer accent-primary"
          checked={selected}
          onChange={() => onToggleSelect(entry.id)}
          aria-label={`Select dictation ${entry.id}`}
        />
      </TableCell>
      <TableCell className="w-full max-w-0">
        {editing ? (
          <div className="flex min-w-[220px] flex-col gap-2">
            <Textarea
              value={editText}
              onChange={(event) => onEditText?.(event.target.value)}
              rows={3}
              aria-label="Edit dictation text"
            />
            <div className="flex gap-1">
              <Button size="sm" onClick={onSave}>Save</Button>
              <Button size="sm" variant="ghost" onClick={onCancel}>Cancel</Button>
            </div>
          </div>
        ) : (
          <>
            <button
              className={`block w-full cursor-pointer text-left ${expanded ? "whitespace-pre-wrap" : "truncate"}`}
              onClick={() => onToggleExpand(entry.id)}
              title="Click to expand"
            >
              {entry.text}
            </button>
            <p className="mt-0.5 truncate text-xs text-muted-foreground tabular-nums">
              {[formatDate(entry.created_at), formatDuration(entry.duration_ms), entry.source].filter(Boolean).join(" · ")}
            </p>
          </>
        )}
      </TableCell>
      <TableCell className="text-right text-[13px] tabular-nums whitespace-nowrap">
        {wpm ? (
          <span title={`${(wpm / 40).toFixed(1)}× typing speed`}>{wpm} WPM</span>
        ) : (
          <span className="text-muted-foreground">—</span>
        )}
      </TableCell>
      <TableCell className="text-right">
        <div className="flex items-center justify-end gap-0.5 [&_button:not(:hover)]:text-muted-foreground group-hover:[&_button:not(:hover)]:text-foreground group-focus-within:[&_button:not(:hover)]:text-foreground">
          {entry.has_audio && (
            <>
              <Button
                size="icon-sm"
                variant="ghost"
                title={playing ? "Stop" : "Play the recording"}
                onClick={() => onPlay(entry.id)}
              >
                {playing ? <Square /> : <Play />}
              </Button>
              <Button
                size="icon-sm"
                variant="ghost"
                title="Transcribe again"
                onClick={() => onReprocess(entry)}
              >
                <RefreshCw />
              </Button>
            </>
          )}
          <Button size="icon-sm" variant="ghost" title="Edit" onClick={() => onBeginEdit(entry)}>
            <Pencil />
          </Button>
          <Button size="icon-sm" variant="ghost" title="Re-insert: returns to the previous application" onClick={() => onInsert(entry.text)}>
            <ClipboardPaste />
          </Button>
          <Button size="icon-sm" variant="ghost" title="Copy" onClick={() => onCopy(entry.text)}>
            <Copy />
          </Button>
          <Button size="icon-sm" variant="ghost" className="hover:text-destructive" title="Delete" onClick={() => onDelete(entry.id)}>
            <Trash2 />
          </Button>
        </div>
      </TableCell>
    </TableRow>
  );
});

function LearnWords({
  words,
  onDone,
}: {
  words: string[];
  onDone: () => void;
}) {
  const [picked, setPicked] = useState<Set<string>>(() => new Set(words));
  const [saving, setSaving] = useState(false);

  const toggle = (word: string) =>
    setPicked((prev) => {
      const next = new Set(prev);
      if (next.has(word)) next.delete(word);
      else next.add(word);
      return next;
    });

  const add = async () => {
    setSaving(true);
    try {
      const added = await api.addDictionaryWords(picked);
      if (!added) toast.info("These words are already in your Dictionary");
      else if (picked.size === 1) toast.success(`Added "${[...picked][0]}" to your Dictionary`);
      else toast.success(`Added ${added} word${added === 1 ? "" : "s"} to your Dictionary`);
      await useStore.getState().refreshAll();
      onDone();
    } catch (e) {
      toast.error(String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <section
      aria-label="Add corrected words to the Dictionary"
      className="animate-od-slide-up flex flex-col gap-3 panel px-4 py-3"
    >
      <div className="flex flex-col gap-0.5">
        <h2 className="text-sm font-medium">Add your corrections to the Dictionary?</h2>
        <p className="text-xs text-muted-foreground">
          Dictionary words are spelled your way in future dictations.
        </p>
      </div>
      <div className="flex flex-wrap gap-1.5">
        {words.map((word) => (
          <button
            key={word}
            type="button"
            aria-pressed={picked.has(word)}
            onClick={() => toggle(word)}
            className={cn(
              "cursor-pointer rounded-md border px-2 py-1 text-[13px] transition-colors",
              picked.has(word)
                ? "border-transparent bg-positive-soft font-medium text-positive"
                : "border-input text-muted-foreground hover:text-foreground",
            )}
          >
            {word}
          </button>
        ))}
      </div>
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="ghost" onClick={onDone}>
          Not now
        </Button>
        <Button size="sm" disabled={picked.size === 0 || saving} onClick={add}>
          {picked.size === 1 ? "Add 1 word" : `Add ${picked.size} words`}
        </Button>
      </div>
    </section>
  );
}

const CURRENT_MODEL = "__current__";

/** Transcribes a kept recording again, with the current or another model. */
function ReprocessDialog({
  entry,
  onClose,
  onDone,
}: {
  entry: api.HistoryEntry | null;
  onClose: () => void;
  onDone: (id: number, text: string) => void;
}) {
  const catalog = useStore((s) => s.catalog);
  const current = useStore((s) => s.settings?.stt_model);
  const [model, setModel] = useState(CURRENT_MODEL);
  useModelCatalog(entry !== null);
  const [working, setWorking] = useState(false);
  useEffect(() => {
    if (entry) setModel(CURRENT_MODEL);
  }, [entry]);
  // Another streaming model would have to replace the one in use.
  const choices = catalog.filter(
    (m) => m.kind === "stt" && m.installed && m.available && !m.streaming && m.id !== current,
  );
  const label =
    model === CURRENT_MODEL
      ? "The model in use"
      : (choices.find((m) => m.id === model)?.name ?? model);

  const run = async () => {
    if (!entry) return;
    setWorking(true);
    try {
      const text = await api.reprocessHistory(entry.id, model === CURRENT_MODEL ? null : model);
      onDone(entry.id, text);
      toast.success("Transcribed again");
      onClose();
    } catch (e) {
      toast.error(String(e));
    } finally {
      setWorking(false);
    }
  };

  return (
    <Dialog open={entry !== null} onOpenChange={(open) => !open && !working && onClose()}>
      <DialogContent className="max-w-sm">
        <DialogHeader>
          <DialogTitle>Transcribe again</DialogTitle>
          <DialogDescription>
            Replaces this entry's text with a new transcript of its recording. Your dictionary and
            AI voice polish are applied. Nothing is typed.
          </DialogDescription>
        </DialogHeader>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="reprocess-model" className="text-xs font-semibold">
            Model
          </Label>
          <Select value={model} onValueChange={(v) => v && setModel(v)}>
            <SelectTrigger id="reprocess-model" className="w-full">
              <SelectValue>{label}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={CURRENT_MODEL}>The model in use</SelectItem>
              {choices.map((m) => (
                <SelectItem key={m.id} value={m.id}>
                  {m.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {choices.length === 0 && (
            <p className="text-[11px] text-muted-foreground">
              Download other models in the Models tab to compare them here.
            </p>
          )}
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={onClose} disabled={working}>
            Cancel
          </Button>
          <Button onClick={run} disabled={working}>
            {working ? "Transcribing…" : "Transcribe"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function HistoryTab() {
  const history = useStore((s) => s.history);
  const historyRevision = useStore((s) => s.historyRevision);
  const hydrated = useStore((s) => s.hydrated);
  const dictionary = useStore((s) => s.dictionary);
  const hotkey = formatHotkey(useStore((s) => s.settings?.hotkey) ?? DEFAULT_HOTKEY);
  const [query, setQuery] = useState("");
  const [older, setOlder] = useState<api.HistoryEntry[]>([]);
  const [olderDone, setOlderDone] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [results, setResults] = useState<{
    query: string;
    entries: api.HistoryEntry[];
    done: boolean;
    loading: boolean;
  } | null>(null);
  const [searchRun, setSearchRun] = useState(0);
  const [learn, setLearn] = useState<string[] | null>(null);
  const [exported, setExported] = useState<string | null>(null);
  const [expandedId, setExpandedId] = useState<number | null>(null);
  const [editingId, setEditingId] = useState<number | null>(null);
  const [editText, setEditText] = useState("");
  const [selectedIds, setSelectedIds] = useState<Set<number>>(new Set());

  // New dictations push the newest page past older pages already shown, which
  // would leave a gap between the two, so the older pages start over.
  const newestPageEnd = history.length ? history[history.length - 1].id : 0;
  const lastPageEnd = useRef(newestPageEnd);
  const olderRequest = useRef(0);
  useEffect(() => {
    if (newestPageEnd > lastPageEnd.current) {
      olderRequest.current += 1;
      setOlder([]);
      setOlderDone(false);
      setLoadingOlder(false);
    }
    lastPageEnd.current = newestPageEnd;
  }, [newestPageEnd]);

  const loaded = useMemo(() => {
    const ids = new Set(history.map((entry) => entry.id));
    return [...history, ...older.filter((entry) => !ids.has(entry.id))];
  }, [history, older]);

  const trimmedQuery = query.trim();
  // The newest page and any older pages loaded are searched at once; the
  // database search over every entry replaces that when it answers.
  useEffect(() => {
    if (!trimmedQuery) {
      setResults(null);
      return;
    }
    let current = true;
    const timer = window.setTimeout(() => {
      api
        .searchHistory(trimmedQuery)
        .then((entries) => {
          if (current) setResults({ query: trimmedQuery, entries, done: entries.length < PAGE, loading: false });
        })
        .catch((error) => {
          if (current) toast.error(`Could not search history: ${String(error)}`);
        });
    }, 200);
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [trimmedQuery, searchRun, historyRevision]);

  const filtered = useMemo(() => {
    if (!trimmedQuery) return loaded;
    if (results?.query === trimmedQuery) return results.entries;
    const q = trimmedQuery.toLowerCase();
    return loaded.filter((entry) => entry.text.toLowerCase().includes(q));
  }, [loaded, trimmedQuery, results]);

  const matches = results?.query === trimmedQuery ? results : null;
  const showOlderMatches = async () => {
    if (!matches || matches.done || matches.loading) return;
    const beforeId = matches.entries[matches.entries.length - 1]?.id;
    if (beforeId === undefined) return;
    const pending = { ...matches, loading: true };
    setResults(pending);
    try {
      const page = await api.searchHistory(matches.query, beforeId);
      // A different query, edit or new dictation can replace this result
      // while the older page is in flight.
      setResults((current) => current !== pending ? current : {
        query: matches.query,
        entries: [...matches.entries, ...page],
        done: page.length < PAGE,
        loading: false,
      });
    } catch (error) {
      setResults((current) => current === pending ? matches : current);
      toast.error(String(error));
    }
  };

  const canShowOlder = !trimmedQuery && history.length >= PAGE && !olderDone;
  const showOlder = async () => {
    const oldest = loaded[loaded.length - 1];
    if (!oldest || loadingOlder) return;
    const request = ++olderRequest.current;
    setLoadingOlder(true);
    try {
      const page = await api.getHistoryBefore(oldest.id);
      if (request !== olderRequest.current) return;
      setOlder((prev) => [...prev, ...page]);
      if (page.length < PAGE) setOlderDone(true);
    } catch (e) {
      if (request !== olderRequest.current) return;
      toast.error(String(e));
    } finally {
      if (request === olderRequest.current) setLoadingOlder(false);
    }
  };

  // Keeps entries shown outside the newest page in step with an edit or delete.
  const afterChange = useCallback((change: (entries: api.HistoryEntry[]) => api.HistoryEntry[]) => {
    setOlder(change);
    setResults((current) => current && { ...current, entries: change(current.entries), loading: false });
    setSearchRun((n) => n + 1);
  }, []);

  const [visibleCount, setVisibleCount] = useState(RENDER_STEP);
  useEffect(() => setVisibleCount(RENDER_STEP), [trimmedQuery]);
  const visible = filtered.slice(0, visibleCount);
  const moreToDraw = visibleCount < filtered.length;
  const listEnd = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    const end = listEnd.current;
    if (!end || !moreToDraw || typeof IntersectionObserver === "undefined") return;
    const observer = new IntersectionObserver(
      (seen) => {
        if (seen.some((item) => item.isIntersecting)) setVisibleCount((count) => count + RENDER_STEP);
      },
      { rootMargin: "800px 0px" },
    );
    observer.observe(end);
    return () => observer.disconnect();
  }, [moreToDraw, visibleCount]);

  const speedStats = useMemo(() => calculateAggregateSpeed(history), [history]);

  const selectedVisibleCount = filtered.filter((entry) => selectedIds.has(entry.id)).length;
  const allVisibleSelected = filtered.length > 0 && selectedVisibleCount === filtered.length;
  const someVisibleSelected = selectedVisibleCount > 0 && !allVisibleSelected;
  const toggleSelectAll = () => {
    setSelectedIds((previous) => {
      const next = new Set(previous);
      for (const entry of filtered) {
        if (allVisibleSelected) next.delete(entry.id);
        else next.add(entry.id);
      }
      return next;
    });
  };

  const toggleSelectOne = useCallback((id: number) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }, []);

  const [playingId, setPlayingId] = useState<number | null>(null);
  const player = useRef<{ audio: HTMLAudioElement; url: string } | null>(null);
  const playRequest = useRef<{ id: number } | null>(null);
  const stopPlaying = useCallback(() => {
    playRequest.current = null;
    if (player.current) {
      player.current.audio.onended = null;
      player.current.audio.pause();
      URL.revokeObjectURL(player.current.url);
      player.current = null;
    }
    setPlayingId(null);
  }, []);
  useEffect(() => stopPlaying, [stopPlaying]);

  const handlePlay = useCallback(
    async (id: number) => {
      const same = playingId === id;
      stopPlaying();
      if (same) return;
      const request = { id };
      playRequest.current = request;
      try {
        const bytes = await api.getHistoryAudio(id);
        if (playRequest.current !== request) return;
        const url = URL.createObjectURL(new Blob([bytes], { type: "audio/wav" }));
        const audio = new Audio(url);
        player.current = { audio, url };
        audio.onended = stopPlaying;
        setPlayingId(id);
        await audio.play();
      } catch (e) {
        if (playRequest.current !== request) return;
        stopPlaying();
        toast.error(`Could not play the recording: ${String(e)}`);
      }
    },
    [playingId, stopPlaying],
  );

  const removeDeleted = useCallback((deleted: Set<number>) => {
    if (playRequest.current && deleted.has(playRequest.current.id)) stopPlaying();
    setSelectedIds((prev) => new Set([...prev].filter((id) => !deleted.has(id))));
    afterChange((entries) => entries.filter((entry) => !deleted.has(entry.id)));
  }, [afterChange, stopPlaying]);

  const handleBulkDelete = async () => {
    const count = selectedIds.size;
    if (count === 0) return;
    const visibleIds = new Set(filtered.map((entry) => entry.id));
    const hiddenSelected = [...selectedIds].filter((id) => !visibleIds.has(id)).length;
    const ok = await confirmDialog({
      title: `Delete ${count} dictations?`,
      description: `The selected ${count} entries will be permanently removed.${
        hiddenSelected > 0 ? ` ${hiddenSelected} of them are hidden by your search.` : ""
      }`,
      confirmLabel: `Delete (${count})`,
      destructive: true,
    });
    if (!ok) return;
    const deleted = new Set<number>();
    try {
      for (const id of selectedIds) {
        await api.deleteHistory(id);
        deleted.add(id);
        if (playRequest.current?.id === id) stopPlaying();
      }
      toast.success(`Deleted ${count} entries`);
    } catch (e) {
      toast.error(`Deleted ${deleted.size} of ${count} entries. ${String(e)}`);
    } finally {
      if (deleted.size > 0) {
        removeDeleted(deleted);
        await useStore.getState().refreshAll();
      }
    }
  };

  const handleExport = async (kind: api.ExportKind) => {
    try {
      const path = await api.exportHistory(kind);
      setExported(path);
      toast.info(`Exported to ${path}`);
    } catch (e) {
      setExported(null);
      toast.error(String(e));
    }
  };

  const handleReveal = async () => {
    if (!exported) return;
    try {
      await revealItemInDir(exported);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleCopy = useCallback(async (text: string) => {
    try {
      await api.copyText(text);
      toast.success("Copied");
    } catch (e) {
      toast.error(String(e));
    }
  }, []);

  const [reprocessing, setReprocessing] = useState<api.HistoryEntry | null>(null);
  const handleReprocessed = useCallback(
    (id: number, text: string) => {
      afterChange((entries) => entries.map((entry) => (entry.id === id ? { ...entry, text } : entry)));
      void useStore.getState().refreshAll();
    },
    [afterChange],
  );

  const handleInsert = useCallback(async (text: string) => {
    try {
      await api.pasteClipboard(text);
      toast.success("Inserted into the previous application");
    } catch (e) {
      toast.error(String(e));
    }
  }, []);

  const handleDelete = useCallback(async (id: number) => {
    const ok = await confirmDialog({
      title: "Delete dictation?",
      description: "This entry will be removed permanently.",
      confirmLabel: "Delete",
      destructive: true,
    });
    if (!ok) return;
    try {
      await api.deleteHistory(id);
      removeDeleted(new Set([id]));
      toast.success("Deleted");
      await useStore.getState().refreshAll();
    } catch (e) {
      toast.error(String(e));
    }
  }, [removeDeleted]);

  const [editOriginal, setEditOriginal] = useState("");
  const beginEdit = useCallback((entry: api.HistoryEntry) => {
    setEditingId(entry.id);
    setEditText(entry.text);
    setEditOriginal(entry.text);
  }, []);

  const toggleExpand = useCallback((id: number) => setExpandedId((current) => (current === id ? null : id)), []);
  const cancelEdit = useCallback(() => setEditingId(null), []);

  const saveEdit = async () => {
    if (editingId === null || !editText.trim()) return;
    const id = editingId;
    const text = editText.trim();
    try {
      await api.updateHistory(id, text);
      setEditingId(null);
      afterChange((entries) => entries.map((entry) => (entry.id === id ? { ...entry, text } : entry)));
      const words = wordsWorthLearning(editOriginal, text, dictionary.map((entry) => entry.word));
      setLearn(words.length > 0 ? words : null);
      await useStore.getState().refreshAll();
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleClearAll = async () => {
    const ok = await confirmDialog({
      title: "Clear all history?",
      description: "Every dictation entry will be removed permanently. This cannot be undone.",
      confirmLabel: "Clear all",
      destructive: true,
    });
    if (!ok) return;
    try {
      await api.clearHistory();
      stopPlaying();
      setResults(null);
      setLearn(null);
      setEditingId(null);
      setSelectedIds(new Set());
      olderRequest.current += 1;
      setOlder([]);
      setOlderDone(false);
      setLoadingOlder(false);
      setSearchRun((n) => n + 1);
      toast.success("History cleared");
      await useStore.getState().refreshAll();
    } catch (e) {
      toast.error(String(e));
    }
  };

  return (
    <div className="flex flex-col gap-4">
      {speedStats && (
        <div className="panel flex flex-wrap items-center gap-x-6 gap-y-2 px-5 py-4">
          <div className="flex items-baseline gap-2">
            <span className="font-wide text-[34px] leading-none font-extrabold text-brand tabular-nums">
              {speedStats.avgWpm}
            </span>
            <span className="text-sm font-medium text-foreground">WPM average</span>
          </div>
          <div className="flex min-w-0 flex-1 flex-col gap-1">
            <span className="w-fit rounded-full bg-positive-soft px-2.5 py-0.5 text-xs font-semibold text-positive">
              {speedStats.multiplier}× typing speed
            </span>
            <p className="text-xs text-muted-foreground">
              {speedStats.totalWords.toLocaleString()} words across {history.length >= 500 ? "your newest 500" : history.length} session{history.length === 1 ? "" : "s"}, compared with typing at 40 WPM.
            </p>
          </div>
        </div>
      )}

      <div className="flex flex-wrap items-center gap-2">
        <div className="relative flex min-w-56 flex-1 items-center">
          <Search className="pointer-events-none absolute left-2.5 size-3.5 text-muted-foreground" aria-hidden />
          <Input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Search all history…"
            aria-label="Search all history"
            className="h-8 pl-8 text-xs"
          />
        </div>
        <div className="flex items-center gap-0.5">
          <Button size="sm" variant="ghost" onClick={() => handleExport("json")}>
            <Download aria-hidden />
            Export JSON
          </Button>
          <Button size="sm" variant="ghost" onClick={() => handleExport("csv")}>
            <Download aria-hidden />
            Export CSV
          </Button>
          <Button size="sm" variant="ghost" className="text-muted-foreground hover:text-destructive" onClick={handleClearAll}>
            Clear all
          </Button>
        </div>
      </div>

      {exported && (
        <div className="flex flex-wrap items-center gap-2 rounded-md bg-positive-soft px-3 py-2 text-[13px] text-positive ">
          <span className="truncate">Exported to {exported}</span>
          <Button
            size="sm"
            variant="outline"
            className="ml-auto"
            onClick={handleReveal}
          >
            Show in folder
          </Button>
        </div>
      )}

      {learn && <LearnWords key={learn.join("\n")} words={learn} onDone={() => setLearn(null)} />}

      {selectedIds.size > 0 && (
        <div className="flex items-center justify-between panel px-3 py-2">
          <span className="text-xs font-semibold">
            {selectedIds.size} selected
          </span>
          <div className="flex items-center gap-2">
            <Button size="sm" variant="ghost" onClick={() => setSelectedIds(new Set())}>
              Deselect all
            </Button>
            <Button size="sm" variant="destructive" onClick={handleBulkDelete}>
              Delete selected ({selectedIds.size})
            </Button>
          </div>
        </div>
      )}

      {!hydrated && loaded.length === 0 ? (
        <Card>
          <CardContent className="flex flex-col gap-2 p-4">
            {[0, 1, 2, 3].map((i) => (
              <Skeleton key={i} className="h-10 w-full" />
            ))}
          </CardContent>
        </Card>
      ) : filtered.length === 0 ? (
        <div className="rounded-lg border border-dashed border-input p-6 text-center">
          <p className="text-sm font-semibold">
            {loaded.length === 0
              ? "No dictations yet"
              : "No entries match your search"}
          </p>
          <p className="mt-1 text-sm text-muted-foreground">
            {loaded.length === 0
              ? `Press ${hotkey} in any app and speak.`
              : "Try a different query."}
          </p>
        </div>
      ) : (
        <>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-10">
                  <input
                    type="checkbox"
                    className="size-4 cursor-pointer accent-primary"
                    checked={allVisibleSelected}
                    ref={(input) => { if (input) input.indeterminate = someVisibleSelected; }}
                    onChange={toggleSelectAll}
                    aria-label="Select all dictations"
                  />
                </TableHead>
                <TableHead>Text</TableHead>
                <TableHead className="w-24 text-right">Speed</TableHead>
                <TableHead className="w-36 text-right"><span className="sr-only">Actions</span></TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {visible.map((entry) => {
                const editing = editingId === entry.id;
                return (
                  <HistoryRow
                    key={entry.id}
                    entry={entry}
                    selected={selectedIds.has(entry.id)}
                    expanded={expandedId === entry.id}
                    editing={editing}
                    editText={editing ? editText : undefined}
                    onEditText={editing ? setEditText : undefined}
                    onSave={editing ? saveEdit : undefined}
                    onCancel={editing ? cancelEdit : undefined}
                    onToggleSelect={toggleSelectOne}
                    onToggleExpand={toggleExpand}
                    onBeginEdit={beginEdit}
                    onInsert={handleInsert}
                    onCopy={handleCopy}
                    onDelete={handleDelete}
                    playing={playingId === entry.id}
                    onPlay={handlePlay}
                    onReprocess={setReprocessing}
                  />
                );
              })}
            </TableBody>
          </Table>
          {moreToDraw && <div ref={listEnd} aria-hidden className="h-px" />}
          {matches && !matches.done && !moreToDraw && (
            <Button variant="outline" className="self-center" disabled={matches.loading} onClick={showOlderMatches}>
              {matches.loading ? "Loading…" : "Show older matches"}
            </Button>
          )}
          {canShowOlder && !moreToDraw && (
            <Button variant="outline" className="self-center" disabled={loadingOlder} onClick={showOlder}>
              {loadingOlder ? "Loading…" : "Show older dictations"}
            </Button>
          )}
        </>
      )}
      <ReprocessDialog
        entry={reprocessing}
        onClose={() => setReprocessing(null)}
        onDone={handleReprocessed}
      />
    </div>
  );
}
