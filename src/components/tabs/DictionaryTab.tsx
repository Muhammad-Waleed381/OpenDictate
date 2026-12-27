import { useState, type ChangeEvent } from "react";
import { useStore } from "@/lib/store";
import * as api from "@/lib/api";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Button, buttonVariants } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { toast } from "@/components/ui/toast";
import { Download, Search, Upload } from "lucide-react";

export function DictionaryTab() {
  const dictionary = useStore((s) => s.dictionary);
  const [word, setWord] = useState("");
  const [bulkWords, setBulkWords] = useState("");
  const [showBulk, setShowBulk] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");

  const filteredDictionary = dictionary.filter((entry) =>
    entry.word.toLowerCase().includes(searchQuery.trim().toLowerCase())
  );

  const handleAdd = async () => {
    const trimmed = word.trim();
    if (!trimmed) return;
    try {
      const added = await api.addDictionaryWord(trimmed);
      setWord("");
      if (added) toast.success(`Added “${trimmed}”`);
      else toast.info(`“${trimmed}” is already in your dictionary`);
      await useStore.getState().refreshAll();
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleBulkAdd = async () => {
    const words = bulkWords
      .split(/[\n,]/)
      .map((value) => value.trim())
      .filter(Boolean);
    if (words.length === 0) return;
    try {
      const added = await api.addDictionaryWords(words);
      setBulkWords("");
      toast.success(`Added ${added} term${added === 1 ? "" : "s"}`);
      await useStore.getState().refreshAll();
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleExport = async () => {
    try {
      const path = await api.exportDictionary();
      toast.success(`Dictionary exported to ${path}`);
    } catch (e) {
      toast.error(`Export failed: ${String(e)}`);
    }
  };

  const handleImport = async (event: ChangeEvent<HTMLInputElement>) => {
    const input = event.currentTarget;
    const file = input.files?.[0];
    if (!file) return;
    try {
      // The app exports one term per line. A comma can be part of a name.
      const separator = file.name.toLowerCase().endsWith(".csv") ? /[\r\n,]/ : /[\r\n]/;
      const words = (await file.text()).split(separator).map((term) => term.trim()).filter(Boolean);
      const added = await api.addDictionaryWords(words);
      toast.success(`Imported ${added} term${added === 1 ? "" : "s"}`);
      await useStore.getState().refreshAll();
    } catch (e) {
      toast.error(String(e));
    } finally {
      input.value = "";
    }
  };

  const handleRemove = async (w: string) => {
    try {
      await api.removeDictionaryWord(w);
      toast.success(`Removed “${w}”`);
      await useStore.getState().refreshAll();
    } catch (e) {
      toast.error(String(e));
    }
  };

  return (
    <div className="flex flex-col gap-6">
      <section aria-labelledby="add-words-title" className="flex flex-col gap-3 panel p-4">
        <div className="flex flex-col gap-0.5">
          <h2 id="add-words-title" className="font-wide text-base font-bold text-foreground">
            Add words
          </h2>
          <p className="text-xs text-muted-foreground">
            Names, jargon and acronyms the recognizer gets wrong. Your spelling and capitalization are
            applied to every transcript.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <Input
            value={word}
            onChange={(e) => setWord(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") handleAdd();
            }}
            placeholder="Add a word…"
            aria-label="Add a word"
          />
          <Button onClick={handleAdd} disabled={!word.trim()}>
            Add
          </Button>
        </div>
        {showBulk || bulkWords ? (
          <div className="flex flex-col gap-2">
            <Textarea
              value={bulkWords}
              onChange={(event) => setBulkWords(event.target.value)}
              placeholder="Paste several terms, one per line or separated by commas…"
              aria-label="Several words"
              rows={3}
              autoFocus={showBulk}
            />
            <div className="flex justify-end gap-2">
              <Button size="sm" variant="ghost" onClick={() => { setBulkWords(""); setShowBulk(false); }}>
                Cancel
              </Button>
              <Button size="sm" variant="outline" onClick={handleBulkAdd} disabled={!bulkWords.trim()}>
                Add list
              </Button>
            </div>
          </div>
        ) : (
          <button
            type="button"
            onClick={() => setShowBulk(true)}
            className="w-fit cursor-pointer text-xs font-medium text-muted-foreground underline underline-offset-2 hover:text-foreground"
          >
            Paste several at once
          </button>
        )}
      </section>

      <div className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center justify-between gap-2 px-1">
          <h2 className="font-wide text-base font-bold text-foreground">
            Your words
            {dictionary.length > 0 && (
              <span className="ml-1.5 font-normal text-muted-foreground tabular-nums">
                {filteredDictionary.length === dictionary.length
                  ? dictionary.length
                  : `${filteredDictionary.length} of ${dictionary.length}`}
              </span>
            )}
          </h2>
          <div className="flex flex-wrap items-center gap-1">
            {dictionary.length > 0 && (
              <div className="relative mr-1 flex items-center">
                <Search className="pointer-events-none absolute left-2.5 size-3.5 text-muted-foreground" aria-hidden />
                <Input
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  placeholder="Search dictionary terms…"
                  aria-label="Search dictionary terms"
                  className="h-8 w-56 pl-8 text-xs"
                />
              </div>
            )}
            <Button size="sm" variant="ghost" onClick={handleExport} disabled={dictionary.length === 0}>
              <Download aria-hidden />
              Export
            </Button>
            <label className={buttonVariants({ variant: "ghost", size: "sm", className: "cursor-pointer focus-within:ring-2 focus-within:ring-ring" })}>
              <Upload aria-hidden />
              Import
              <input type="file" accept=".txt,.csv" className="sr-only" onChange={handleImport} />
            </label>
          </div>
        </div>

      {dictionary.length === 0 ? (
        <div className="rounded-lg border border-dashed border-border p-6 text-center text-pretty">
          <p className="text-sm font-semibold">
            No custom words yet
          </p>
          <p className="mt-1 text-sm text-muted-foreground">
            Add the names, jargon and acronyms the recognizer gets wrong. Correcting a transcript
            in History offers its new names here too.
          </p>
        </div>
      ) : filteredDictionary.length === 0 ? (
        <div className="rounded-lg border border-dashed border-border p-6 text-center text-pretty">
          <p className="text-sm font-semibold">
            No words match “{searchQuery}”
          </p>
          <p className="mt-1 text-sm text-muted-foreground">
            Try a different search term or clear the filter.
          </p>
        </div>
      ) : (
        <div className="flex flex-wrap gap-2">
          {filteredDictionary.map((entry) => (
            <Badge key={entry.id} variant="outline" className="h-8 gap-1.5 border-transparent bg-card pr-1.5 pl-3.5 text-[13px] text-foreground shadow-panel dark:border-(--panel-border)">
              {entry.word}
              <button
                onClick={() => handleRemove(entry.word)}
                className="flex size-5 cursor-pointer items-center justify-center rounded-full text-xs font-semibold text-muted-foreground transition-colors duration-150 hover:bg-destructive hover:text-destructive-foreground"
                aria-label={`Remove ${entry.word}`}
              >
                ×
              </button>
            </Badge>
          ))}
        </div>
      )}
      </div>
    </div>
  );
}
