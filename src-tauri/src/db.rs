use std::path::Path;

use rusqlite::{Connection, OptionalExtension};

use crate::state::{DictEntry, HistoryEntry, Settings, SnippetEntry};

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            text TEXT NOT NULL,
            created_at TEXT NOT NULL,
            duration_ms INTEGER NOT NULL,
            source TEXT NOT NULL,
            day TEXT
        );
        CREATE TABLE IF NOT EXISTS dictionary (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            word TEXT NOT NULL UNIQUE,
            created_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS daily_stats (
            day TEXT PRIMARY KEY,
            words INTEGER NOT NULL DEFAULT 0,
            sessions INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS snippets (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            trigger TEXT NOT NULL UNIQUE COLLATE NOCASE,
            text TEXT NOT NULL,
            created_at TEXT NOT NULL
        );",
    )?;
    // Remember the local day each history row was counted under, so a later
    // timezone change cannot make an edit or delete adjust a different day.
    let has_day: bool = {
        let mut stmt = conn.prepare("PRAGMA table_info(history)")?;
        let mut rows = stmt.query([])?;
        let mut found = false;
        while let Some(row) = rows.next()? {
            if row.get::<_, String>(1)? == "day" {
                found = true;
                break;
            }
        }
        found
    };
    if !has_day {
        conn.execute("ALTER TABLE history ADD COLUMN day TEXT", [])?;
    }
    conn.execute(
        "UPDATE history
         SET day = date(created_at, 'unixepoch', 'localtime')
         WHERE day IS NULL OR day = ''",
        [],
    )?;
    // One-time backfill of daily stats from history. Skipped when the user
    // explicitly reset their word stats: an empty `daily_stats` used to look
    // exactly like "first launch after upgrade", so the aggregates were
    // resurrected from history on the next launch, silently undoing the reset.
    let stats_cleared = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = 'stats_cleared'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .is_ok();
    // Old releases recorded that a reset happened, but not which history
    // rows belonged to it. Their post-reset totals are kept as they are; the
    // rows that produced them cannot be identified, so they are excluded from
    // *future* adjustments (an edit or delete of such a row must not change
    // the preserved totals). Newly inserted rows are tracked normally.
    //
    // A consequence of that ambiguity: on a legacy database the aggregates
    // stay frozen at the reset boundary, so deleting a row that was already
    // counted leaves the day's total unchanged. That is deliberate — the
    // alternative would silently rewrite totals the user explicitly reset.
    if stats_cleared {
        conn.execute(
            "INSERT OR IGNORE INTO settings (key, value)
             SELECT 'stats_reset_history_id', CAST(COALESCE(MAX(id), 0) AS TEXT) FROM history",
            [],
        )?;
    }
    let backfilled: i64 = conn.query_row("SELECT COUNT(*) FROM daily_stats", [], |r| r.get(0))?;
    let word_count_migrated = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = 'whitespace_word_counts'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    // The backfill recomputes `daily_stats` from history, so it must not run
    // when a reset already preserved the aggregates: that would resurrect the
    // totals the user cleared.
    if !stats_cleared && (backfilled == 0 || !word_count_migrated) {
        let tx = conn.unchecked_transaction()?;
        tx.execute("DELETE FROM daily_stats", [])?;
        {
            // An invalid legacy timestamp has no local day. Keep the transcript
            // available without assigning its words to an invented date.
            let mut stmt = tx.prepare("SELECT text, day FROM history WHERE day IS NOT NULL")?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (text, day) = row?;
                tx.execute(
                    "INSERT INTO daily_stats (day, words, sessions) VALUES (?1, ?2, 1)
                     ON CONFLICT(day) DO UPDATE SET words = words + excluded.words, sessions = sessions + 1",
                    rusqlite::params![day, count_words(&text)],
                )?;
            }
        }
        tx.commit()?;
    }
    conn.execute(
        "INSERT OR IGNORE INTO settings (key, value) VALUES ('whitespace_word_counts', '1')",
        [],
    )?;
    Ok(conn)
}

pub fn load_settings(conn: &Connection) -> Settings {
    let row: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = 'app'", [], |r| {
            r.get(0)
        })
        .ok();
    let mut settings: Settings = row
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    // Older settings stored the engine and model independently.
    if let Some(engine) = opendictate_core::stt::models::speech_engine_key(&settings.stt_model) {
        settings.engine = engine.into();
    }
    // Earlier versions allowed this placeholder. Normalize its saved value
    // without opting anyone into cloud processing or blocking unrelated edits.
    if settings.polish_provider == "local_slm" {
        settings.polish_provider = "off".into();
    }
    settings
}

pub fn save_settings(conn: &Connection, settings: &Settings) -> rusqlite::Result<()> {
    let json = serde_json::to_string(settings).unwrap_or_default();
    conn.execute(
        "INSERT INTO settings (key, value) VALUES ('app', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [json],
    )?;
    Ok(())
}

pub fn insert_history(conn: &Connection, entry: &HistoryEntry) -> rusqlite::Result<i64> {
    let tx = conn.unchecked_transaction()?;
    let day: String = tx.query_row(
        "SELECT date(?1, 'unixepoch', 'localtime')",
        [entry.created_at.as_str()],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO history (text, created_at, duration_ms, source, day) VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![
            entry.text,
            entry.created_at,
            entry.duration_ms as i64,
            entry.source,
            day
        ],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO daily_stats (day, words, sessions)
         VALUES (?1, ?2, 1)
         ON CONFLICT(day) DO UPDATE SET
             words = words + excluded.words,
             sessions = sessions + excluded.sessions",
        rusqlite::params![day, count_words(&entry.text)],
    )?;
    tx.commit()?;
    Ok(id)
}

pub fn history_exists(conn: &Connection, id: i64) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM history WHERE id = ?1)",
        [id],
        |r| r.get(0),
    )
}

pub fn get_history(conn: &Connection) -> rusqlite::Result<Vec<HistoryEntry>> {
    history_query(
        conn,
        "SELECT id, text, created_at, duration_ms, source FROM history ORDER BY id DESC LIMIT 500",
    )
}

/// One page of history older than `before_id`, newest first.
pub fn get_history_before(
    conn: &Connection,
    before_id: i64,
    limit: i64,
) -> rusqlite::Result<Vec<HistoryEntry>> {
    history_query_with(
        conn,
        "SELECT id, text, created_at, duration_ms, source FROM history
         WHERE id < ?1 ORDER BY id DESC LIMIT ?2",
        rusqlite::params![before_id, limit],
    )
}

/// Match the UI's literal, Unicode lowercase search. SQLite LIKE only
/// ignores case for ASCII. Stop scanning once a page of matches is full.
pub fn search_history(
    conn: &Connection,
    query: &str,
    before_id: Option<i64>,
    limit: usize,
) -> rusqlite::Result<Vec<HistoryEntry>> {
    let needle = query.trim().to_lowercase();
    let mut stmt = conn.prepare(
        "SELECT id, text, created_at, duration_ms, source FROM history
         WHERE id <= ?1 ORDER BY id DESC",
    )?;
    let mut rows = stmt.query([before_id.map_or(i64::MAX, |id| id.saturating_sub(1))])?;
    let mut matches = Vec::new();
    while matches.len() < limit {
        let Some(row) = rows.next()? else { break };
        let text: String = row.get(1)?;
        if text.to_lowercase().contains(&needle) {
            matches.push(history_entry(row, text)?);
        }
    }
    Ok(matches)
}

/// Export is intentionally independent of the recent-history UI limit.
pub fn get_all_history(conn: &Connection) -> rusqlite::Result<Vec<HistoryEntry>> {
    history_query(
        conn,
        "SELECT id, text, created_at, duration_ms, source FROM history ORDER BY id DESC",
    )
}

fn history_query(conn: &Connection, query: &str) -> rusqlite::Result<Vec<HistoryEntry>> {
    history_query_with(conn, query, [])
}

fn history_query_with(
    conn: &Connection,
    query: &str,
    params: impl rusqlite::Params,
) -> rusqlite::Result<Vec<HistoryEntry>> {
    let mut stmt = conn.prepare(query)?;
    let rows = stmt.query_map(params, |row| history_entry(row, row.get(1)?))?;
    rows.collect()
}

fn history_entry(row: &rusqlite::Row<'_>, text: String) -> rusqlite::Result<HistoryEntry> {
    Ok(HistoryEntry {
        id: row.get(0)?,
        text,
        created_at: row.get(2)?,
        duration_ms: row.get::<_, i64>(3)? as u64,
        source: row.get(4)?,
        has_audio: false,
    })
}

fn count_words(text: &str) -> i64 {
    text.split_whitespace().count() as i64
}

fn contributes_to_stats(conn: &Connection, id: i64) -> rusqlite::Result<bool> {
    let cutoff = conn
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'stats_reset_history_id'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0);
    Ok(id > cutoff)
}

fn history_text_and_day(conn: &Connection, id: i64) -> rusqlite::Result<(String, Option<String>)> {
    conn.query_row(
        "SELECT text, COALESCE(day, date(created_at, 'unixepoch', 'localtime'))
         FROM history WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

pub fn delete_history(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    if let Some((text, day)) = history_text_and_day(&tx, id).optional()? {
        tx.execute("DELETE FROM history WHERE id = ?1", [id])?;
        // Rows before the latest reset no longer contribute to these totals.
        if day.is_some() && contributes_to_stats(&tx, id)? {
            tx.execute(
                "UPDATE daily_stats SET
                 words = MAX(words - ?2, 0),
                 sessions = MAX(sessions - 1, 0)
             WHERE day = ?1",
                rusqlite::params![day, count_words(&text)],
            )?;
        }
    }
    tx.commit()
}

pub fn update_history(conn: &Connection, id: i64, text: &str) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    // A recording can be deleted while a long re-transcription is in flight.
    let (old_text, day) = history_text_and_day(&tx, id)?;
    let trimmed = text.trim();
    tx.execute(
        "UPDATE history SET text = ?1 WHERE id = ?2",
        rusqlite::params![trimmed, id],
    )?;
    let delta = count_words(trimmed) - count_words(&old_text);
    if day.is_some() && delta != 0 && contributes_to_stats(&tx, id)? {
        tx.execute(
            "UPDATE daily_stats SET words = MAX(words + ?2, 0)
             WHERE day = ?1",
            rusqlite::params![day, delta],
        )?;
    }
    tx.commit()
}

/// Word stats and the heatmap survive this: the user is deleting transcripts,
/// and `reset_word_stats` is the separate action for clearing stats.
pub fn clear_history(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM history", [])?;
    Ok(())
}

pub fn get_dictionary(conn: &Connection) -> rusqlite::Result<Vec<DictEntry>> {
    let mut stmt =
        conn.prepare("SELECT id, word, created_at FROM dictionary ORDER BY word COLLATE NOCASE")?;
    let rows = stmt.query_map([], |r| {
        Ok(DictEntry {
            id: r.get(0)?,
            word: r.get(1)?,
            created_at: r.get(2)?,
        })
    })?;
    rows.collect()
}

pub fn add_dictionary_word(conn: &Connection, word: &str) -> rusqlite::Result<bool> {
    let inserted = conn.execute(
        "INSERT INTO dictionary (word, created_at)
         SELECT ?1, ?2
         WHERE NOT EXISTS (
             SELECT 1 FROM dictionary WHERE word COLLATE NOCASE = ?1
         )",
        rusqlite::params![word.trim(), now_timestamp()],
    )?;
    Ok(inserted == 1)
}

pub fn remove_dictionary_word(conn: &Connection, word: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM dictionary WHERE word COLLATE NOCASE = ?1",
        [word.trim()],
    )?;
    Ok(())
}

pub fn list_snippets(conn: &Connection) -> rusqlite::Result<Vec<SnippetEntry>> {
    let mut stmt = conn.prepare(
        "SELECT id, trigger, text, created_at FROM snippets ORDER BY trigger COLLATE NOCASE",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(SnippetEntry {
            id: r.get(0)?,
            trigger: r.get(1)?,
            text: r.get(2)?,
            created_at: r.get(3)?,
        })
    })?;
    rows.collect()
}

/// SQLite NOCASE only folds ASCII. Compare the tokens the voice matcher
/// actually hears, including its treatment of quotes and punctuation.
fn trigger_keys(
    conn: &Connection,
    except: Option<i64>,
) -> rusqlite::Result<std::collections::HashSet<String>> {
    let mut stmt = conn.prepare("SELECT trigger FROM snippets WHERE id IS NOT ?1")?;
    let rows = stmt.query_map([except], |row| row.get::<_, String>(0))?;
    rows.map(|trigger| trigger.map(|t| trigger_key(&t)))
        .collect()
}

fn trigger_key(trigger: &str) -> String {
    // Also tolerate multi-word names from older databases.
    opendictate_core::text::snippet_trigger_key(trigger)
        .unwrap_or_else(|| trigger.trim().to_lowercase())
}

/// Read the existing triggers once per import and include earlier rows of
/// this batch in the same duplicate check.
pub fn add_snippets<'a>(
    conn: &Connection,
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> rusqlite::Result<usize> {
    let tx = conn.unchecked_transaction()?;
    let mut keys = trigger_keys(&tx, None)?;
    let mut added = 0;
    {
        let mut insert =
            tx.prepare("INSERT INTO snippets (trigger, text, created_at) VALUES (?1, ?2, ?3)")?;
        for (trigger, text) in entries {
            if keys.insert(trigger_key(trigger)) {
                added += insert.execute(rusqlite::params![
                    trigger.trim(),
                    text.trim(),
                    now_timestamp()
                ])?;
            }
        }
    }
    tx.commit()?;
    Ok(added)
}

pub fn add_snippet(conn: &Connection, trigger: &str, text: &str) -> rusqlite::Result<bool> {
    Ok(add_snippets(conn, [(trigger, text)])? == 1)
}

/// Updates a snippet's trigger and text unless the id is missing or the new
/// trigger collides with a different row. Returns whether a row was updated.
pub fn update_snippet(
    conn: &Connection,
    id: i64,
    trigger: &str,
    text: &str,
) -> rusqlite::Result<bool> {
    if trigger_keys(conn, Some(id))?.contains(&trigger_key(trigger)) {
        return Ok(false);
    }
    let updated = conn.execute(
        "UPDATE snippets SET trigger = ?1, text = ?2
         WHERE id = ?3
           AND NOT EXISTS (
               SELECT 1 FROM snippets WHERE trigger COLLATE NOCASE = ?1 AND id != ?3
           )",
        rusqlite::params![trigger.trim(), text.trim(), id],
    )?;
    Ok(updated == 1)
}

pub fn remove_snippet(conn: &Connection, id: i64) -> rusqlite::Result<bool> {
    let removed = conn.execute("DELETE FROM snippets WHERE id = ?1", [id])?;
    Ok(removed == 1)
}

pub fn word_stats(conn: &Connection) -> rusqlite::Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare("SELECT day, words FROM daily_stats ORDER BY day")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

pub fn reset_word_stats(conn: &Connection) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM daily_stats", [])?;
    // Persist the reset. Without this marker the startup backfill heuristic
    // ("empty daily_stats == first launch after upgrade") resurrected the
    // aggregates from history on the next launch, silently undoing the reset.
    tx.execute(
        "INSERT INTO settings (key, value) VALUES ('stats_cleared', '1')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [],
    )?;
    tx.execute(
        "INSERT INTO settings (key, value)
         SELECT 'stats_reset_history_id', CAST(COALESCE(MAX(id), 0) AS TEXT) FROM history
         WHERE true
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [],
    )?;
    tx.commit()
}

pub fn now_timestamp() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .to_string()
}
#[cfg(test)]
mod tests {
    use super::*;

    fn stats_tables(conn: &Connection) {
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE history (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 text TEXT NOT NULL,
                 created_at TEXT NOT NULL,
                 duration_ms INTEGER NOT NULL,
                 source TEXT NOT NULL,
                 day TEXT
             );
             CREATE TABLE daily_stats (
                 day TEXT PRIMARY KEY,
                 words INTEGER NOT NULL DEFAULT 0,
                 sessions INTEGER NOT NULL DEFAULT 0
             );",
        )
        .unwrap();
    }

    fn day_words(conn: &Connection, day: &str) -> (i64, i64) {
        conn.query_row(
            "SELECT words, sessions FROM daily_stats WHERE day = ?1",
            [day],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((0, 0))
    }

    #[test]
    fn updating_a_deleted_transcript_cannot_report_success() {
        let conn = open(Path::new(":memory:")).unwrap();
        history_rows(&conn, &["original"]);
        delete_history(&conn, 1).unwrap();
        assert!(update_history(&conn, 1, "late reprocessing").is_err());
    }

    #[test]
    fn undated_history_remains_editable_and_deletable_after_migration() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("history.db");
        let conn = Connection::open(&file).unwrap();
        stats_tables(&conn);
        conn.execute_batch(
            "INSERT INTO history (text, created_at, duration_ms, source)
             VALUES ('unknown day', '', 0, 'hotkey');",
        )
        .unwrap();
        drop(conn);
        let conn = open(&file).unwrap();
        update_history(&conn, 1, "updated").unwrap();
        assert_eq!(get_history(&conn).unwrap()[0].text, "updated");
        delete_history(&conn, 1).unwrap();
        assert!(get_history(&conn).unwrap().is_empty());
        assert!(word_stats(&conn).unwrap().is_empty());
    }

    #[test]
    fn saved_speech_model_repairs_a_stale_engine_on_load() {
        let conn = open(Path::new(":memory:")).unwrap();
        let legacy = Settings {
            stt_model: opendictate_core::stt::models::WHISPER_BASE_MODEL_ID.into(),
            engine: "parakeet".into(),
            ..Default::default()
        };
        save_settings(&conn, &legacy).unwrap();
        let loaded = load_settings(&conn);
        assert_eq!(loaded.engine, "whisper");
        assert_eq!(loaded.stt_model, legacy.stt_model);
    }

    #[test]
    fn snippet_import_skips_duplicates_within_the_file_and_database() {
        let conn = open(Path::new(":memory:")).unwrap();
        add_snippet(&conn, "École", "First").unwrap();
        let batch = [("école", "Second"), ("Sig!", "Regards"), ("sig", "Other")];
        assert_eq!(add_snippets(&conn, batch).unwrap(), 1);
        assert_eq!(add_snippets(&conn, batch).unwrap(), 0);
        assert_eq!(list_snippets(&conn).unwrap().len(), 2);
    }

    #[test]
    fn indistinguishable_spoken_snippet_names_cannot_shadow_each_other() {
        let conn = open(Path::new(":memory:")).unwrap();
        assert!(add_snippet(&conn, "École", "First").unwrap());
        assert!(!add_snippet(&conn, "école", "Second").unwrap());
        assert!(!add_snippet(&conn, "École!", "Third").unwrap());
        assert!(add_snippet(&conn, "signature", "Fourth").unwrap());
        let sig = list_snippets(&conn)
            .unwrap()
            .into_iter()
            .find(|s| s.trigger == "signature")
            .unwrap();
        assert!(!update_snippet(&conn, sig.id, "école.", "Changed").unwrap());
        assert!(update_snippet(&conn, sig.id, "Signature", "Updated").unwrap());
    }

    #[test]
    fn history_insert_returns_history_id_when_it_creates_a_stats_row() {
        let conn = open(Path::new(":memory:")).unwrap();
        let mut entry = HistoryEntry {
            id: 0,
            text: "dictation".into(),
            created_at: "1700000000".into(),
            duration_ms: 1000,
            source: "hotkey".into(),
            has_audio: false,
        };
        insert_history(&conn, &entry).unwrap();
        insert_history(&conn, &entry).unwrap();
        entry.created_at = "1700172800".into();
        let id = insert_history(&conn, &entry).unwrap();
        assert_eq!(id, 3);
        assert_eq!(get_history(&conn).unwrap()[0].id, id);
    }

    fn history_rows(conn: &Connection, texts: &[&str]) {
        for text in texts {
            insert_history(
                conn,
                &HistoryEntry {
                    id: 0,
                    text: (*text).into(),
                    created_at: "83".into(),
                    duration_ms: 1000,
                    source: "test".into(),
                    has_audio: false,
                },
            )
            .unwrap();
        }
    }

    #[test]
    fn search_reaches_entries_beyond_the_newest_page() {
        let conn = Connection::open_in_memory().unwrap();
        stats_tables(&conn);
        history_rows(&conn, &["Kubernetes rollout notes"]);
        let filler: Vec<String> = (0..600).map(|i| format!("note {i}")).collect();
        history_rows(
            &conn,
            &filler.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        assert!(get_history(&conn).unwrap().iter().all(|e| e.id != 1));
        let found = search_history(&conn, "kubernetes", None, 500).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, 1);
        let first = search_history(&conn, "note", None, 500).unwrap();
        let last_id = first.last().unwrap().id;
        let rest = search_history(&conn, "note", Some(last_id), 500).unwrap();
        assert_eq!(first.len(), 500);
        assert_eq!(rest.len(), 101);
        assert_eq!(rest[0].id, last_id - 1);
        assert_eq!(rest.last().unwrap().id, 1);
    }

    #[test]
    fn search_treats_wildcards_literally() {
        let conn = Connection::open_in_memory().unwrap();
        stats_tables(&conn);
        history_rows(&conn, &["50% done", "500 done", "snake_case", "snakeXcase"]);
        let texts = |q| -> Vec<String> {
            search_history(&conn, q, None, 500)
                .unwrap()
                .into_iter()
                .map(|e| e.text)
                .collect()
        };
        assert_eq!(texts("50%"), vec!["50% done"]);
        assert_eq!(texts("snake_case"), vec!["snake_case"]);
    }

    #[test]
    fn older_pages_continue_where_the_newest_page_ends() {
        let conn = Connection::open_in_memory().unwrap();
        stats_tables(&conn);
        let rows: Vec<String> = (0..10).map(|i| format!("entry {i}")).collect();
        history_rows(&conn, &rows.iter().map(String::as_str).collect::<Vec<_>>());
        let page = get_history_before(&conn, 6, 3).unwrap();
        assert_eq!(page.iter().map(|e| e.id).collect::<Vec<_>>(), vec![5, 4, 3]);
        assert!(get_history_before(&conn, 1, 3).unwrap().is_empty());
    }

    #[test]
    fn history_search_agrees_with_the_ui_for_multilingual_text() {
        let conn = Connection::open_in_memory().unwrap();
        stats_tables(&conn);
        history_rows(&conn, &["École", "ПРИВЕТ", "mañana"]);
        for query in ["éco", "привет", "MAÑANA"] {
            assert_eq!(
                search_history(&conn, query, None, 500).unwrap().len(),
                1,
                "{query}"
            );
        }
    }

    #[test]
    fn count_words_uses_whitespace_separated_words() {
        assert_eq!(count_words(""), 0);
        assert_eq!(count_words("hello"), 1);
        assert_eq!(count_words("hello world"), 2);
        assert_eq!(count_words("a  b"), 2);
        assert_eq!(count_words("  a\tb\nc\u{2003}d  "), 4);
        assert_eq!(count_words(" \t\n"), 0);
    }

    #[test]
    fn editing_or_deleting_pre_reset_history_preserves_new_stats() {
        let conn = Connection::open_in_memory().unwrap();
        stats_tables(&conn);
        let mut entry = HistoryEntry {
            id: 0,
            text: "old words counted before reset".into(),
            created_at: "83".into(),
            duration_ms: 1000,
            source: "dictate".into(),
            has_audio: false,
        };
        insert_history(&conn, &entry).unwrap();
        reset_word_stats(&conn).unwrap();
        entry.text = "new\twords\nonly".into();
        insert_history(&conn, &entry).unwrap();
        let day = word_stats(&conn).unwrap()[0].0.clone();
        assert_eq!(day_words(&conn, &day), (3, 1));
        update_history(&conn, 1, "old").unwrap();
        assert_eq!(day_words(&conn, &day), (3, 1));
        delete_history(&conn, 1).unwrap();
        assert_eq!(day_words(&conn, &day), (3, 1));
        update_history(&conn, 2, "new words").unwrap();
        assert_eq!(day_words(&conn, &day), (2, 1));
        delete_history(&conn, 2).unwrap();
        assert_eq!(day_words(&conn, &day), (0, 0));
    }

    #[test]
    fn legacy_reset_freezes_the_aggregates_at_the_reset_boundary() {
        // A legacy database recorded that a reset happened but not which
        // history rows belonged to it. The preserved totals must not be
        // rewritten by later edits or deletes of pre-existing rows.
        let conn = Connection::open_in_memory().unwrap();
        stats_tables(&conn);
        insert_history(
            &conn,
            &HistoryEntry {
                id: 0,
                text: "old words before the reset".into(),
                created_at: "83".into(),
                duration_ms: 1000,
                source: "dictate".into(),
                has_audio: false,
            },
        )
        .unwrap();
        // The legacy shape: the reset cleared the aggregates and recorded only
        // the marker, without a history boundary.
        conn.execute("DELETE FROM daily_stats", []).unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('stats_cleared', '1')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO settings (key, value)
             SELECT 'stats_reset_history_id', CAST(COALESCE(MAX(id), 0) AS TEXT) FROM history",
            [],
        )
        .unwrap();

        // The pre-existing row no longer contributes to the aggregates.
        update_history(&conn, 1, "changed").unwrap();
        delete_history(&conn, 1).unwrap();
        assert_eq!(word_stats(&conn).unwrap(), Vec::<(String, i64)>::new());
    }

    #[test]
    fn reset_word_stats_persists_cleared_marker() {
        let conn = Connection::open_in_memory().unwrap();
        stats_tables(&conn);
        reset_word_stats(&conn).unwrap();
        let marker: i64 = conn
            .query_row(
                "SELECT 1 FROM settings WHERE key = 'stats_cleared'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(marker, 1);
        // The backfill heuristic in open() skips when this marker is present;
        // without it the reset was undone on the next launch.
        let backfill_would_run = conn
            .query_row(
                "SELECT 1 FROM settings WHERE key = 'stats_cleared'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .is_err();
        assert!(!backfill_would_run);
    }

    #[test]
    fn history_edits_keep_daily_stats_in_sync() {
        let conn = Connection::open_in_memory().unwrap();
        stats_tables(&conn);
        // 1970-01-01T00:01:23Z
        let entry = HistoryEntry {
            id: 0,
            text: "one two three".into(),
            created_at: "83".into(),
            duration_ms: 1000,
            source: "dictate".into(),
            has_audio: false,
        };
        insert_history(&conn, &entry).unwrap();
        let day = word_stats(&conn).unwrap()[0].0.clone();
        assert_eq!(day_words(&conn, &day), (3, 1));

        // Editing the text adjusts the word count.
        update_history(&conn, 1, "one two three four five").unwrap();
        assert_eq!(day_words(&conn, &day), (5, 1));

        // Deleting the entry zeroes the day out (floored, no negatives).
        delete_history(&conn, 1).unwrap();
        assert_eq!(day_words(&conn, &day), (0, 0));
    }

    #[test]
    fn stats_adjustments_use_the_stored_history_day() {
        let conn = Connection::open_in_memory().unwrap();
        stats_tables(&conn);
        insert_history(
            &conn,
            &HistoryEntry {
                id: 0,
                text: "one two three".into(),
                created_at: "83".into(),
                duration_ms: 1000,
                source: "dictate".into(),
                has_audio: false,
            },
        )
        .unwrap();
        let original_day = word_stats(&conn).unwrap()[0].0.clone();
        // Simulate a timezone move after insertion by rewriting the stored
        // day: adjustments must follow the stored bucket, not today's locale.
        conn.execute("UPDATE history SET day = '2099-01-01' WHERE id = 1", [])
            .unwrap();
        conn.execute(
            "INSERT INTO daily_stats (day, words, sessions) VALUES ('2099-01-01', 10, 2)",
            [],
        )
        .unwrap();
        delete_history(&conn, 1).unwrap();
        assert_eq!(day_words(&conn, &original_day), (3, 1));
        assert_eq!(day_words(&conn, "2099-01-01"), (7, 1));
    }

    #[test]
    fn export_includes_entries_older_than_recent_history_limit() {
        let conn = Connection::open_in_memory().unwrap();
        stats_tables(&conn);
        for n in 0..503 {
            insert_history(
                &conn,
                &HistoryEntry {
                    id: 0,
                    text: format!("entry {n}"),
                    created_at: "83".into(),
                    duration_ms: 10,
                    source: "dictate".into(),
                    has_audio: false,
                },
            )
            .unwrap();
        }
        assert_eq!(get_history(&conn).unwrap().len(), 500);
        let exported = get_all_history(&conn).unwrap();
        assert_eq!(exported.len(), 503);
        assert_eq!(exported.first().unwrap().text, "entry 502");
        assert_eq!(exported.last().unwrap().text, "entry 0");
    }

    #[test]
    fn settings_roundtrip_and_camelcase_migration() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
            .unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('app', ?1)",
            [r#"{"hotkey":"ctrl+k","mic":"default","engine":"parakeet","language":"auto","onboarded":true,"sttModel":"parakeet-tdt-ctc-110m-int8"}"#],
        )
        .unwrap();
        let s = load_settings(&conn);
        assert_eq!(s.hotkey, "ctrl+k");
        assert!(s.onboarded);
        assert_eq!(s.stt_model, "parakeet-tdt-ctc-110m-int8");
        assert_eq!(s.dock_position, "bottom_right");
        assert!(!s.spoken_punctuation);
        assert!(!s.audio_feedback);
        assert_eq!(s.audio_feedback_volume, 0.5);

        save_settings(&conn, &s).unwrap();
        let raw: String = conn
            .query_row("SELECT value FROM settings WHERE key='app'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(raw.contains("\"stt_model\""));
        assert!(!raw.contains("sttModel"));
        assert!(raw.contains("\"spoken_punctuation\""));
        assert!(raw.contains("\"audio_feedback\""));
        assert!(raw.contains("\"dock_position\""));

        let mut patched = s;
        patched.audio_feedback = true;
        patched.audio_feedback_volume = 0.25;
        save_settings(&conn, &patched).unwrap();
        let reloaded = load_settings(&conn);
        assert!(reloaded.audio_feedback);
        assert_eq!(reloaded.audio_feedback_volume, 0.25);
    }

    #[test]
    fn legacy_unavailable_polish_does_not_block_future_settings_changes() {
        let conn = Connection::open_in_memory().unwrap();
        stats_tables(&conn);
        let legacy = Settings {
            polish_provider: "local_slm".into(),
            hotkey: "ctrl+k".into(),
            ..Default::default()
        };
        save_settings(&conn, &legacy).unwrap();
        let mut loaded = load_settings(&conn);
        assert_eq!(loaded.polish_provider, "off");
        assert_eq!(loaded.hotkey, "ctrl+k");
        loaded.audio_feedback = true;
        save_settings(&conn, &loaded).unwrap();
        let reloaded = load_settings(&conn);
        assert!(reloaded.audio_feedback);
        assert_eq!(reloaded.polish_provider, "off");
    }

    #[test]
    fn settings_backwards_compatible_dock_position_default() {
        let json_without_dock =
            r#"{"hotkey":"ctrl+space","engine":"parakeet","language":"auto","onboarded":true}"#;
        let s: Settings = serde_json::from_str(json_without_dock).unwrap();
        assert_eq!(s.dock_position, "bottom_right");

        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
            .unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('app', ?1)",
            [json_without_dock],
        )
        .unwrap();
        let loaded = load_settings(&conn);
        assert_eq!(loaded.dock_position, "bottom_right");
        // Settings saved before the visibility option existed keep the dock.
        assert_eq!(loaded.dock_visibility, "always");
    }

    #[test]
    fn dictionary_preserves_casing_and_deduplicates_case_insensitively() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE dictionary (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                word TEXT NOT NULL UNIQUE,
                created_at TEXT NOT NULL
            );",
        )
        .unwrap();

        assert!(add_dictionary_word(&conn, "iPhone").unwrap());
        assert!(!add_dictionary_word(&conn, "iphone").unwrap());

        let words = get_dictionary(&conn).unwrap();
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].word, "iPhone");
    }

    #[test]
    fn snippets_crud_and_case_insensitive_triggers() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE snippets (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                trigger TEXT NOT NULL UNIQUE COLLATE NOCASE,
                text TEXT NOT NULL,
                created_at TEXT NOT NULL
            );",
        )
        .unwrap();

        assert!(add_snippet(&conn, "Signature", "Best regards").unwrap());
        assert!(
            !add_snippet(&conn, "signature", "Other").unwrap(),
            "duplicate trigger rejected"
        );
        assert!(add_snippet(&conn, "Meeting notes", "Notes").unwrap());

        let mut list = list_snippets(&conn).unwrap();
        assert_eq!(list.len(), 2);
        list.sort_by(|a, b| a.trigger.cmp(&b.trigger));
        assert_eq!(list[0].trigger, "Meeting notes");

        let sig = list_snippets(&conn)
            .unwrap()
            .into_iter()
            .find(|s| s.trigger.eq_ignore_ascii_case("signature"))
            .unwrap();
        assert!(update_snippet(&conn, sig.id, "Signature", "Best, Waleed").unwrap());
        assert!(
            !update_snippet(&conn, sig.id, "meeting notes", "collides").unwrap(),
            "collision rejected"
        );
        assert!(remove_snippet(&conn, sig.id).unwrap());
        assert_eq!(list_snippets(&conn).unwrap().len(), 1);
    }
}
