//! SQLite persistence for settings, history, and per-model facts. Versioned migrations
//! (`PRAGMA user_version`), parameterized queries only. Model weights never go in here.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection, OptionalExtension};

use super::{HistoryEntry, Settings};
use crate::models::ModelRuntimeFacts;

static ROW_ID_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_row_id(prefix: &str) -> String {
    format!(
        "{prefix}-{}-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
        ROW_ID_SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

fn escape_like_pattern(query: &str) -> String {
    let lowered = query.trim().to_lowercase();
    let mut out = String::with_capacity(lowered.len() + 2);
    out.push('%');
    for ch in lowered.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

fn map_vocab_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<VocabWord> {
    Ok(VocabWord {
        word: r.get(0)?,
        lemma: r.get(1)?,
        pos: r.get(2)?,
        definition: r.get(3)?,
        register: r.get(4)?,
        example: r.get(5)?,
        original_phrase: r.get(6)?,
        reason: r.get(7)?,
        differences: r.get(8)?,
        status: r.get(9)?,
        practice_count: r.get::<_, i64>(10)? as u32,
        updated_at: r.get(11)?,
        ai_example: r.get(12)?,
    })
}

fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Each entry upgrades the schema by one version. Never edit a shipped migration; append.
const MIGRATIONS: &[&str] = &[
    // v1
    "CREATE TABLE settings (
         id    INTEGER PRIMARY KEY CHECK (id = 1),
         json  TEXT NOT NULL
     );
     CREATE TABLE history (
         id             TEXT PRIMARY KEY,
         created_at     TEXT NOT NULL,
         raw_transcript TEXT NOT NULL,      -- recognizer output; never updated after insert
         edited_text    TEXT,               -- user/AI edits live here, separately
         duration_ms    INTEGER NOT NULL,
         language       TEXT
     );
     CREATE INDEX history_created_at ON history(created_at);
     CREATE TABLE model_facts (
         model_id          TEXT PRIMARY KEY,
         verified_size     INTEGER,         -- file size + mtime the hash check applied to
         verified_mtime    INTEGER,
         measured_rtf      REAL,
         measured_backend  TEXT
     );
     CREATE TRIGGER history_raw_immutable BEFORE UPDATE OF raw_transcript ON history
     BEGIN SELECT RAISE(ABORT, 'raw_transcript is immutable'); END;",
    // v2: P3 vocabulary coach + P4/P5 security policy audit log + metadata
    "CREATE TABLE vocab_words (
         word            TEXT PRIMARY KEY,
         lemma           TEXT NOT NULL,
         pos             TEXT NOT NULL DEFAULT '',
         definition      TEXT NOT NULL DEFAULT '',
         register        TEXT NOT NULL DEFAULT 'everyday',
         example         TEXT NOT NULL DEFAULT '',
         original_phrase TEXT NOT NULL DEFAULT '',
         reason          TEXT NOT NULL DEFAULT '',
         differences     TEXT NOT NULL DEFAULT '',
         status          TEXT NOT NULL,
         practice_count  INTEGER NOT NULL DEFAULT 0,
         updated_at      TEXT NOT NULL
     );
     CREATE INDEX vocab_status ON vocab_words(status);
     CREATE TABLE policy_audit_log (
         id          INTEGER PRIMARY KEY AUTOINCREMENT,
         created_at  TEXT NOT NULL,
         tool_name   TEXT NOT NULL,
         args_sha256 TEXT NOT NULL,
         decision    TEXT NOT NULL,
         reason      TEXT NOT NULL
     );
     CREATE TABLE kv_meta (
         key   TEXT PRIMARY KEY,
         value TEXT NOT NULL
     );",
    "ALTER TABLE vocab_words ADD COLUMN ai_example INTEGER NOT NULL DEFAULT 0;
     CREATE TABLE vocab_seen (word TEXT PRIMARY KEY, batch INTEGER NOT NULL);
     INSERT INTO vocab_seen SELECT lower(word), 1 FROM vocab_words WHERE status = 'suggested';",
    // v4: Snippets & Personal Dictionary
    "CREATE TABLE snippets (
         id          TEXT PRIMARY KEY,
         trigger     TEXT NOT NULL COLLATE NOCASE UNIQUE,
         expansion   TEXT NOT NULL,
         enabled     INTEGER NOT NULL DEFAULT 1,
         created_at  TEXT NOT NULL,
         updated_at  TEXT NOT NULL
     );
     CREATE TABLE personal_dictionary (
         id          TEXT PRIMARY KEY,
         spoken      TEXT NOT NULL DEFAULT '',
         term        TEXT NOT NULL,
         enabled     INTEGER NOT NULL DEFAULT 1,
         created_at  TEXT NOT NULL,
         updated_at  TEXT NOT NULL
     );
     CREATE UNIQUE INDEX personal_dictionary_pair ON personal_dictionary(lower(spoken), lower(term));",
];

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug, thiserror::Error)]
#[error("storage: {0}")]
pub struct StoreError(String);

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError(e.to_string())
    }
}

type R<T> = Result<T, StoreError>;

impl Store {
    pub fn open(path: &Path) -> R<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| StoreError(e.to_string()))?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> R<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> R<Self> {
        conn.pragma_update(None, "busy_timeout", 3000)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn schema_version(&self) -> R<u32> {
        Ok(self.conn.lock().unwrap().query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    // ---- settings ----

    pub fn load_settings(&self) -> R<Option<Settings>> {
        let json: Option<String> = self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT json FROM settings WHERE id = 1", [], |r| r.get(0))
            .optional()?;
        // Unknown/missing fields fall back to defaults (`#[serde(default)]`), so old rows load.
        Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
    }

    pub fn save_settings(&self, s: &Settings) -> R<()> {
        let json = serde_json::to_string(s).map_err(|e| StoreError(e.to_string()))?;
        self.conn.lock().unwrap().execute(
            "INSERT INTO settings (id, json) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET json = excluded.json",
            params![json],
        )?;
        Ok(())
    }

    // ---- history ----

    pub fn insert_history(&self, e: &HistoryEntry) -> R<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO history (id, created_at, raw_transcript, edited_text, duration_ms, language)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![e.id, e.created_at, e.raw_transcript, e.edited_text, e.duration_ms as i64, e.language],
        )?;
        Ok(())
    }

    pub fn list_history(&self) -> R<Vec<HistoryEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, created_at, raw_transcript, edited_text, duration_ms, language
             FROM history ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(HistoryEntry {
                id: r.get(0)?,
                created_at: r.get(1)?,
                raw_transcript: r.get(2)?,
                edited_text: r.get(3)?,
                duration_ms: r.get::<_, i64>(4)? as u64,
                language: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn get_history_entry(&self, id: &str) -> R<Option<HistoryEntry>> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(
                "SELECT id, created_at, raw_transcript, edited_text, duration_ms, language
                 FROM history WHERE id = ?1",
                params![id],
                |r| {
                    Ok(HistoryEntry {
                        id: r.get(0)?,
                        created_at: r.get(1)?,
                        raw_transcript: r.get(2)?,
                        edited_text: r.get(3)?,
                        duration_ms: r.get::<_, i64>(4)? as u64,
                        language: r.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    /// Set (or clear with None) the edited version. The raw transcript is untouched (and a trigger
    /// makes changing it impossible).
    pub fn set_edit(&self, id: &str, edited: Option<&str>) -> R<Option<HistoryEntry>> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute("UPDATE history SET edited_text = ?2 WHERE id = ?1", params![id, edited])?;
        if n == 0 {
            return Ok(None);
        }
        Ok(conn
            .query_row(
                "SELECT id, created_at, raw_transcript, edited_text, duration_ms, language
                 FROM history WHERE id = ?1",
                params![id],
                |r| {
                    Ok(HistoryEntry {
                        id: r.get(0)?,
                        created_at: r.get(1)?,
                        raw_transcript: r.get(2)?,
                        edited_text: r.get(3)?,
                        duration_ms: r.get::<_, i64>(4)? as u64,
                        language: r.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    /// Lightweight summary for the Home dashboard: avoids sending the entire history table over
    /// IPC just to count today's stats and show the latest few entries.
    pub fn dashboard_summary(&self, since_iso: &str, recent_limit: usize) -> R<DashboardSummary> {
        let since_dt = chrono::DateTime::parse_from_rfc3339(since_iso)
            .map_err(|e| StoreError(format!("invalid since timestamp: {e}")))?;
        // Pad the SQL range by 1 day on the low side so mixed UTC-offset RFC-3339 timestamps are
        // still checked exactly in Rust without scanning the full table.
        let sql_floor = (since_dt - chrono::Duration::days(1))
            .with_timezone(&chrono::Utc)
            .to_rfc3339();
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, created_at, raw_transcript, edited_text, duration_ms, language
             FROM history ORDER BY created_at DESC, rowid DESC LIMIT ?1",
        )?;
        let recent: Vec<HistoryEntry> = stmt
            .query_map(params![recent_limit as i64], |r| {
                Ok(HistoryEntry {
                    id: r.get(0)?,
                    created_at: r.get(1)?,
                    raw_transcript: r.get(2)?,
                    edited_text: r.get(3)?,
                    duration_ms: r.get::<_, i64>(4)? as u64,
                    language: r.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;

        let mut today_stmt = conn.prepare(
            "SELECT created_at, raw_transcript, edited_text, duration_ms
             FROM history WHERE created_at >= ?1 ORDER BY created_at DESC, rowid DESC",
        )?;
        let mut rows = today_stmt.query(params![sql_floor])?;
        let mut dictations = 0usize;
        let mut words = 0usize;
        let mut audio_ms = 0u64;
        while let Some(r) = rows.next()? {
            let created_at: String = r.get(0)?;
            let Ok(ts) = chrono::DateTime::parse_from_rfc3339(&created_at) else {
                continue;
            };
            if ts < since_dt {
                continue;
            }
            let raw: String = r.get(1)?;
            let edited: Option<String> = r.get(2)?;
            let dur: i64 = r.get(3)?;
            dictations += 1;
            words += count_words(edited.as_deref().unwrap_or(&raw));
            audio_ms = audio_ms.saturating_add(dur.max(0) as u64);
        }

        Ok(DashboardSummary {
            dictations,
            words,
            audio_ms,
            recent,
        })
    }

    pub fn delete_history(&self, id: &str) -> R<bool> {
        Ok(self.conn.lock().unwrap().execute("DELETE FROM history WHERE id = ?1", params![id])? > 0)
    }

    pub fn clear_history(&self) -> R<usize> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute("DELETE FROM history", [])?;
        // Reclaim pages and WAL space so deleted text does not linger on disk.
        conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(n)
    }

    /// Delete entries older than `days` (relative to `now_rfc3339`). Returns how many were removed.
    pub fn purge_older_than(&self, days: u32, now: chrono::DateTime<chrono::Utc>) -> R<usize> {
        let cutoff = (now - chrono::Duration::days(days as i64)).to_rfc3339();
        Ok(self
            .conn
            .lock()
            .unwrap()
            .execute("DELETE FROM history WHERE created_at < ?1", params![cutoff])?)
    }

    // ---- model facts ----

    pub fn load_model_facts(&self) -> R<Vec<(String, Option<(u64, i64)>, ModelRuntimeFacts)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT model_id, verified_size, verified_mtime, measured_rtf, measured_backend FROM model_facts",
        )?;
        let rows = stmt.query_map([], |r| {
            let size: Option<i64> = r.get(1)?;
            let mtime: Option<i64> = r.get(2)?;
            Ok((
                r.get::<_, String>(0)?,
                size.zip(mtime).map(|(s, m)| (s as u64, m)),
                ModelRuntimeFacts {
                    integrity_verified: false, // re-derived by the caller from size/mtime
                    measured_rtf: r.get::<_, Option<f64>>(3)?.map(|v| v as f32),
                    measured_backend: r.get(4)?,
                },
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn save_model_facts(&self, id: &str, verified_file: Option<(u64, i64)>, f: &ModelRuntimeFacts) -> R<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO model_facts (model_id, verified_size, verified_mtime, measured_rtf, measured_backend)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(model_id) DO UPDATE SET verified_size = excluded.verified_size,
                 verified_mtime = excluded.verified_mtime, measured_rtf = excluded.measured_rtf,
                 measured_backend = excluded.measured_backend",
            params![
                id,
                verified_file.map(|v| v.0 as i64),
                verified_file.map(|v| v.1),
                f.measured_rtf.map(|v| v as f64),
                f.measured_backend
            ],
        )?;
        Ok(())
    }

    // ---- history search ----

    pub fn search_history(&self, query: &str, limit: usize) -> R<Vec<HistoryEntry>> {
        let conn = self.conn.lock().unwrap();
        let needle = escape_like_pattern(query);
        let mut stmt = conn.prepare(
            "SELECT id, created_at, raw_transcript, edited_text, duration_ms, language
             FROM history
             WHERE lower(raw_transcript) LIKE ?1 ESCAPE '\\' OR lower(coalesce(edited_text, '')) LIKE ?1 ESCAPE '\\'
             ORDER BY created_at DESC, rowid DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![needle, limit as i64], |r| {
            Ok(HistoryEntry {
                id: r.get(0)?,
                created_at: r.get(1)?,
                raw_transcript: r.get(2)?,
                edited_text: r.get(3)?,
                duration_ms: r.get::<_, i64>(4)? as u64,
                language: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // ---- P3 vocabulary ----

    pub fn upsert_vocab_word(&self, w: &VocabWord) -> R<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO vocab_words (word, lemma, pos, definition, register, example, original_phrase, reason, differences, status, practice_count, updated_at, ai_example)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(word) DO UPDATE SET
                 lemma = excluded.lemma,
                 pos = excluded.pos,
                 definition = excluded.definition,
                 register = excluded.register,
                 example = excluded.example,
                 original_phrase = excluded.original_phrase,
                 reason = excluded.reason,
                 differences = excluded.differences,
                 status = excluded.status,
                 practice_count = excluded.practice_count,
                 updated_at = excluded.updated_at,
                 ai_example = excluded.ai_example",
            params![
                w.word,
                w.lemma,
                w.pos,
                w.definition,
                w.register,
                w.example,
                w.original_phrase,
                w.reason,
                w.differences,
                w.status,
                w.practice_count as i64,
                w.updated_at, w.ai_example
            ],
        )?;
        Ok(())
    }

    pub fn vocab_seen(&self) -> R<std::collections::HashMap<String, i64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT word, batch FROM vocab_seen")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Publish one ranked discovery batch atomically. A concurrent save, dismissal or
    /// profile reset takes precedence over the snapshot used during model inference.
    pub fn replace_vocab_suggestions(&self, words: Vec<VocabWord>, reset_at: Option<&str>) -> R<Vec<VocabWord>> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let current: Option<String> = tx.query_row(
            "SELECT value FROM kv_meta WHERE key = 'vocab_reset_at'", [], |r| r.get(0)
        ).optional()?;
        if current.as_deref() != reset_at { return Ok(Vec::new()); }
        tx.execute("DELETE FROM vocab_words WHERE status = 'suggested'", [])?;
        let batch: i64 = tx.query_row("SELECT coalesce(max(batch), 0) + 1 FROM vocab_seen", [], |r| r.get(0))?;
        let mut added = Vec::new();
        {
            let mut stmt = tx.prepare(
                "INSERT INTO vocab_words (word, lemma, pos, definition, register, example, original_phrase, reason, differences, status, practice_count, updated_at, ai_example)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'suggested', 0, ?10, ?11
                 WHERE NOT EXISTS (SELECT 1 FROM vocab_words WHERE word = ?1 COLLATE NOCASE)"
            )?;
            for w in words {
                if stmt.execute(params![w.word, w.lemma, w.pos, w.definition, w.register, w.example,
                    w.original_phrase, w.reason, w.differences, w.updated_at, w.ai_example])? > 0 {
                    tx.execute("INSERT OR REPLACE INTO vocab_seen (word, batch) VALUES (lower(?1), ?2)", params![w.word, batch])?;
                    added.push(w);
                }
            }
        }
        tx.commit()?;
        Ok(added)
    }

    pub fn set_vocab_status(&self, word: &str, status: &str, increment_practice: bool) -> R<bool> {
        let now = chrono::Utc::now().to_rfc3339();
        let n = if increment_practice {
            self.conn.lock().unwrap().execute(
                "UPDATE vocab_words SET status = ?2, practice_count = practice_count + 1, updated_at = ?3 WHERE lower(word) = lower(?1)",
                params![word, status, now],
            )?
        } else {
            self.conn.lock().unwrap().execute(
                "UPDATE vocab_words SET status = ?2, updated_at = ?3 WHERE lower(word) = lower(?1)",
                params![word, status, now],
            )?
        };
        Ok(n > 0)
    }

    pub fn list_vocab_words(&self, status_filter: Option<&str>) -> R<Vec<VocabWord>> {
        let conn = self.conn.lock().unwrap();
        if let Some(st) = status_filter {
            let mut stmt = conn.prepare(
                "SELECT word, lemma, pos, definition, register, example, original_phrase, reason, differences, status, practice_count, updated_at, ai_example
                 FROM vocab_words WHERE status = ?1 ORDER BY updated_at DESC, rowid",
            )?;
            let rows = stmt.query_map(params![st], map_vocab_row)?;
            Ok(rows.collect::<Result<_, _>>()?)
        } else {
            let mut stmt = conn.prepare(
                "SELECT word, lemma, pos, definition, register, example, original_phrase, reason, differences, status, practice_count, updated_at, ai_example
                 FROM vocab_words ORDER BY updated_at DESC, rowid",
            )?;
            let rows = stmt.query_map([], map_vocab_row)?;
            Ok(rows.collect::<Result<_, _>>()?)
        }
    }

    pub fn get_vocab_word(&self, word: &str) -> R<Option<VocabWord>> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(
                "SELECT word, lemma, pos, definition, register, example, original_phrase, reason, differences, status, practice_count, updated_at, ai_example
                 FROM vocab_words WHERE lower(word) = lower(?1)",
                params![word],
                map_vocab_row,
            )
            .optional()?)
    }

    pub fn search_vocab_words(&self, query: &str, limit: usize) -> R<Vec<VocabWord>> {
        let conn = self.conn.lock().unwrap();
        let needle = escape_like_pattern(query);
        let mut stmt = conn.prepare(
            "SELECT word, lemma, pos, definition, register, example, original_phrase, reason, differences, status, practice_count, updated_at, ai_example
             FROM vocab_words
             WHERE lower(word) LIKE ?1 ESCAPE '\\' OR lower(definition) LIKE ?1 ESCAPE '\\' OR lower(reason) LIKE ?1 ESCAPE '\\'
             ORDER BY updated_at DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![needle, limit as i64], map_vocab_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn delete_vocab_profile(&self) -> R<usize> {
        let now = chrono::Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM vocab_seen", [])?;
        let n = tx.execute("DELETE FROM vocab_words", [])?;
        tx.execute(
            "INSERT INTO kv_meta (key, value) VALUES ('vocab_reset_at', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![now],
        )?;
        tx.commit()?;
        conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(n)
    }

    /// History entries eligible for Word Coach analysis (excludes transcripts prior to the last
    /// profile reset, without touching the user's History).
    pub fn list_history_for_vocab(&self) -> R<Vec<HistoryEntry>> {
        self.recent_history_for_vocab(usize::MAX)
    }

    pub fn recent_history_for_vocab(&self, limit: usize) -> R<Vec<HistoryEntry>> {
        let conn = self.conn.lock().unwrap();
        let reset_at: Option<String> = conn
            .query_row("SELECT value FROM kv_meta WHERE key = 'vocab_reset_at'", [], |r| r.get(0))
            .optional()?;
        let cutoff = reset_at.as_deref().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok());
        let mut entries = Vec::new();
        if let Some(reset) = &reset_at {
            let mut stmt = conn.prepare(
                "SELECT id, created_at, raw_transcript, duration_ms, language
                 FROM history ORDER BY created_at DESC, rowid DESC",
            )?;
            let mut rows = stmt.query([])?;
            while entries.len() < limit {
                let Some(row) = rows.next()? else { break };
                let created_at: String = row.get(1)?;
                let after_reset = match (chrono::DateTime::parse_from_rfc3339(&created_at), cutoff) {
                    (Ok(ts), Some(cut)) => ts > cut,
                    _ => &created_at > reset,
                };
                if !after_reset {
                    continue;
                }
                entries.push(HistoryEntry {
                    id: row.get(0)?,
                    created_at,
                    raw_transcript: row.get(2)?,
                    edited_text: None,
                    duration_ms: row.get::<_, i64>(3)? as u64,
                    language: row.get(4)?,
                });
            }
        } else {
            let sql_limit = (limit.min(i64::MAX as usize)) as i64;
            let mut stmt = conn.prepare(
                "SELECT id, created_at, raw_transcript, duration_ms, language
                 FROM history ORDER BY created_at DESC, rowid DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![sql_limit], |row| {
                Ok(HistoryEntry {
                    id: row.get(0)?,
                    created_at: row.get(1)?,
                    raw_transcript: row.get(2)?,
                    edited_text: None,
                    duration_ms: row.get::<_, i64>(3)? as u64,
                    language: row.get(4)?,
                })
            })?;
            entries = rows.collect::<Result<_, _>>()?;
        }
        Ok(entries)
    }

    // ---- P4/P5 policy audit log & metadata ----

    pub fn append_audit_log(&self, rec: &AuditRecord) -> R<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO policy_audit_log (created_at, tool_name, args_sha256, decision, reason)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![rec.created_at, rec.tool_name, rec.args_sha256, rec.decision, rec.reason],
        )?;
        Ok(())
    }

    pub fn list_audit_log(&self, limit: usize) -> R<Vec<AuditRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT created_at, tool_name, args_sha256, decision, reason
             FROM policy_audit_log ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(AuditRecord {
                created_at: r.get(0)?,
                tool_name: r.get(1)?,
                args_sha256: r.get(2)?,
                decision: r.get(3)?,
                reason: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn get_meta(&self, key: &str) -> R<Option<String>> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT value FROM kv_meta WHERE key = ?1", params![key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> R<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO kv_meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    // ---- Snippets & Personal Dictionary ----

    pub fn list_snippets(&self) -> R<Vec<Snippet>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, trigger, expansion, enabled, created_at, updated_at
             FROM snippets ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Snippet {
                id: r.get(0)?,
                trigger: r.get(1)?,
                expansion: r.get(2)?,
                enabled: r.get::<_, i64>(3)? != 0,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn upsert_snippet(
        &self,
        id: Option<&str>,
        trigger: &str,
        expansion: &str,
        enabled: bool,
    ) -> R<Snippet> {
        let trig = trigger.trim();
        let exp = expansion.trim();
        if trig.is_empty() {
            return Err(StoreError("snippet trigger cannot be empty".into()));
        }
        if exp.is_empty() {
            return Err(StoreError("snippet expansion cannot be empty".into()));
        }
        let now = chrono::Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        if let Some(existing_id) = id.map(str::trim).filter(|s| !s.is_empty()) {
            let n = conn.execute(
                "UPDATE snippets SET trigger = ?2, expansion = ?3, enabled = ?4, updated_at = ?5 WHERE id = ?1",
                params![existing_id, trig, exp, i64::from(enabled), now],
            )?;
            if n == 0 {
                return Err(StoreError("snippet not found".into()));
            }
            let created_at: String = conn.query_row(
                "SELECT created_at FROM snippets WHERE id = ?1",
                params![existing_id],
                |r| r.get(0),
            )?;
            return Ok(Snippet {
                id: existing_id.to_string(),
                trigger: trig.to_string(),
                expansion: exp.to_string(),
                enabled,
                created_at,
                updated_at: now,
            });
        }
        let new_id = next_row_id("snip");
        conn.execute(
            "INSERT INTO snippets (id, trigger, expansion, enabled, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![new_id, trig, exp, i64::from(enabled), now, now],
        )?;
        Ok(Snippet {
            id: new_id,
            trigger: trig.to_string(),
            expansion: exp.to_string(),
            enabled,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn delete_snippet(&self, id: &str) -> R<bool> {
        let n = self
            .conn
            .lock()
            .unwrap()
            .execute("DELETE FROM snippets WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    pub fn list_dictionary_entries(&self) -> R<Vec<DictionaryEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, spoken, term, enabled, created_at, updated_at
             FROM personal_dictionary ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(DictionaryEntry {
                id: r.get(0)?,
                spoken: r.get(1)?,
                term: r.get(2)?,
                enabled: r.get::<_, i64>(3)? != 0,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn upsert_dictionary_entry(
        &self,
        id: Option<&str>,
        spoken: &str,
        term: &str,
        enabled: bool,
    ) -> R<DictionaryEntry> {
        let sp = spoken.trim();
        let tm = term.trim();
        if tm.is_empty() {
            return Err(StoreError("dictionary term cannot be empty".into()));
        }
        let now = chrono::Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        if let Some(existing_id) = id.map(str::trim).filter(|s| !s.is_empty()) {
            let n = conn.execute(
                "UPDATE personal_dictionary SET spoken = ?2, term = ?3, enabled = ?4, updated_at = ?5 WHERE id = ?1",
                params![existing_id, sp, tm, i64::from(enabled), now],
            )?;
            if n == 0 {
                return Err(StoreError("dictionary entry not found".into()));
            }
            let created_at: String = conn.query_row(
                "SELECT created_at FROM personal_dictionary WHERE id = ?1",
                params![existing_id],
                |r| r.get(0),
            )?;
            return Ok(DictionaryEntry {
                id: existing_id.to_string(),
                spoken: sp.to_string(),
                term: tm.to_string(),
                enabled,
                created_at,
                updated_at: now,
            });
        }
        let new_id = next_row_id("dict");
        conn.execute(
            "INSERT INTO personal_dictionary (id, spoken, term, enabled, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![new_id, sp, tm, i64::from(enabled), now, now],
        )?;
        Ok(DictionaryEntry {
            id: new_id,
            spoken: sp.to_string(),
            term: tm.to_string(),
            enabled,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn delete_dictionary_entry(&self, id: &str) -> R<bool> {
        let n = self
            .conn
            .lock()
            .unwrap()
            .execute("DELETE FROM personal_dictionary WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub id: String,
    pub trigger: String,
    pub expansion: String,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryEntry {
    pub id: String,
    pub spoken: String,
    pub term: String,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VocabWord {
    pub word: String,
    pub lemma: String,
    pub pos: String,
    pub definition: String,
    pub register: String,
    pub example: String,
    pub original_phrase: String,
    pub reason: String,
    pub differences: String,
    #[serde(default)]
    pub ai_example: bool,
    pub status: String,
    pub practice_count: u32,
    pub updated_at: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardSummary {
    pub dictations: usize,
    pub words: usize,
    pub audio_ms: u64,
    pub recent: Vec<HistoryEntry>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuditRecord {
    pub created_at: String,
    pub tool_name: String,
    pub args_sha256: String,
    pub decision: String,
    pub reason: String,
}

fn migrate(conn: &mut Connection) -> R<()> {
    let current: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current as usize > MIGRATIONS.len() {
        return Err(StoreError(format!(
            "database schema v{current} is newer than this app (v{}); refusing to touch it",
            MIGRATIONS.len()
        )));
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as u32)?;
        tx.commit()?;
    }
    Ok(())
}

/// File identity used to decide whether a past SHA-256 verification still applies.
pub fn file_stamp(path: &Path) -> Option<(u64, i64)> {
    let m = std::fs::metadata(path).ok()?;
    let mtime = m
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    Some((m.len(), mtime))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, at: &str, raw: &str) -> HistoryEntry {
        HistoryEntry {
            id: id.into(),
            created_at: at.into(),
            raw_transcript: raw.into(),
            edited_text: None,
            duration_ms: 1200,
            language: Some("en".into()),
        }
    }

    #[test]
    fn migrates_fresh_db_to_latest_and_is_idempotent() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.schema_version().unwrap(), MIGRATIONS.len() as u32);
        migrate(&mut s.conn.lock().unwrap()).unwrap(); // second run is a no-op
        assert_eq!(s.schema_version().unwrap(), MIGRATIONS.len() as u32);
    }

    #[test]
    fn data_survives_reopening_the_file() {
        let dir = std::env::temp_dir().join(format!("voxelle-db-{}", std::process::id()));
        let path = dir.join("nested").join("voxelle.db");
        {
            let s = Store::open(&path).unwrap();
            let mut st = Settings::default();
            st.toggle_hotkey = Some("F9".into());
            s.save_settings(&st).unwrap();
            s.insert_history(&entry("h1", "2026-10-14T10:00:00+00:00", "kept")).unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.load_settings().unwrap().unwrap().toggle_hotkey.as_deref(), Some("F9"));
        assert_eq!(s.list_history().unwrap()[0].raw_transcript, "kept");
        drop(s);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn refuses_a_newer_schema() {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
        assert!(Store::init(conn).is_err());
    }

    #[test]
    fn settings_round_trip_and_tolerate_missing_fields() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.load_settings().unwrap().is_none());
        let mut st = Settings::default();
        st.language = "gu".into();
        st.store_transcripts = false;
        s.save_settings(&st).unwrap();
        let back = s.load_settings().unwrap().unwrap();
        assert_eq!(back.language, "gu");
        assert!(!back.store_transcripts);
        // A row written by an older version with fewer fields still loads (defaults fill in).
        s.conn.lock().unwrap().execute("UPDATE settings SET json = '{\"language\":\"fr\"}'", []).unwrap();
        let old = s.load_settings().unwrap().unwrap();
        assert_eq!(old.language, "fr");
        assert_eq!(old.toggle_hotkey, Settings::default().toggle_hotkey);
    }

    #[test]
    fn edits_never_overwrite_the_raw_transcript() {
        let s = Store::open_in_memory().unwrap();
        s.insert_history(&entry("h1", "2026-10-14T10:00:00+00:00", "recognized text")).unwrap();
        let e = s.set_edit("h1", Some("corrected text")).unwrap().unwrap();
        assert_eq!(e.raw_transcript, "recognized text");
        assert_eq!(e.edited_text.as_deref(), Some("corrected text"));
        // Even a direct UPDATE of raw_transcript is rejected by the trigger.
        let err = s
            .conn
            .lock()
            .unwrap()
            .execute("UPDATE history SET raw_transcript = 'x' WHERE id = 'h1'", []);
        assert!(err.is_err());
        assert!(s.set_edit("missing", Some("x")).unwrap().is_none());
    }

    #[test]
    fn list_delete_clear() {
        let s = Store::open_in_memory().unwrap();
        s.insert_history(&entry("a", "2026-10-14T10:00:00+00:00", "first")).unwrap();
        s.insert_history(&entry("b", "2026-10-14T11:00:00+00:00", "second")).unwrap();
        let ids: Vec<_> = s.list_history().unwrap().into_iter().map(|e| e.id).collect();
        assert_eq!(ids, vec!["b", "a"], "newest first");
        assert!(s.delete_history("a").unwrap());
        assert!(!s.delete_history("a").unwrap());
        assert_eq!(s.clear_history().unwrap(), 1);
        assert!(s.list_history().unwrap().is_empty());
    }

    #[test]
    fn hostile_text_is_stored_verbatim_not_executed() {
        let s = Store::open_in_memory().unwrap();
        let evil = "'); DROP TABLE history; --";
        s.insert_history(&entry("x", "2026-10-14T10:00:00+00:00", evil)).unwrap();
        assert_eq!(s.list_history().unwrap()[0].raw_transcript, evil);
    }

    #[test]
    fn retention_purges_only_old_entries() {
        let s = Store::open_in_memory().unwrap();
        s.insert_history(&entry("old", "2026-09-01T10:00:00+00:00", "old")).unwrap();
        s.insert_history(&entry("new", "2026-10-13T10:00:00+00:00", "new")).unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-10-14T10:00:00+00:00").unwrap().with_timezone(&chrono::Utc);
        assert_eq!(s.purge_older_than(30, now).unwrap(), 1);
        assert_eq!(s.list_history().unwrap()[0].id, "new");
    }

    #[test]
    fn model_facts_round_trip() {
        let s = Store::open_in_memory().unwrap();
        let f = ModelRuntimeFacts { integrity_verified: true, measured_rtf: Some(0.2), measured_backend: Some("GPU".into()) };
        s.save_model_facts("m", Some((10, 20)), &f).unwrap();
        let rows = s.load_model_facts().unwrap();
        assert_eq!(rows[0].0, "m");
        assert_eq!(rows[0].1, Some((10, 20)));
        assert_eq!(rows[0].2.measured_backend.as_deref(), Some("GPU"));
        assert!(!rows[0].2.integrity_verified, "caller re-derives verification from the file stamp");
    }

    #[test]
    fn snippets_and_dictionary_round_trip() {
        let s = Store::open_in_memory().unwrap();
        let sn = s
            .upsert_snippet(None, "my email address", "user@example.com", true)
            .unwrap();
        assert_eq!(s.list_snippets().unwrap().len(), 1);
        let updated = s
            .upsert_snippet(Some(&sn.id), "my email address", "new@example.com", false)
            .unwrap();
        assert_eq!(updated.expansion, "new@example.com");
        assert!(!updated.enabled);
        assert!(s.delete_snippet(&sn.id).unwrap());
        assert!(s.list_snippets().unwrap().is_empty());

        let d1 = s.upsert_dictionary_entry(None, "", "Acme Cloud", true).unwrap();
        let d2 = s
            .upsert_dictionary_entry(None, "btw", "by the way", true)
            .unwrap();
        assert_eq!(s.list_dictionary_entries().unwrap().len(), 2);
        let d2_upd = s
            .upsert_dictionary_entry(Some(&d2.id), "btw", "by the way", false)
            .unwrap();
        assert!(!d2_upd.enabled);
        assert!(s.delete_dictionary_entry(&d1.id).unwrap());
        assert!(s.delete_dictionary_entry(&d2.id).unwrap());
    }

    #[test]
    fn like_search_escapes_wildcards_and_dashboard_summary_counts_correctly() {
        let s = Store::open_in_memory().unwrap();
        s.insert_history(&entry("old", "2026-10-13T10:00:00Z", "yesterday words here")).unwrap();
        s.insert_history(&entry("p1", "2026-10-14T08:00:00Z", "discount 50% off")).unwrap();
        s.insert_history(&entry("p2", "2026-10-14T09:00:00Z", "plain five zero zero")).unwrap();
        s.set_edit("p2", Some("one two three four")).unwrap();

        let hits = s.search_history("50%", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "p1");

        let sum = s.dashboard_summary("2026-10-14T00:00:00Z", 2).unwrap();
        assert_eq!(sum.dictations, 2);
        assert_eq!(sum.words, 7); // "discount 50% off" (3) + edited "one two three four" (4)
        assert_eq!(sum.audio_ms, 2400);
        assert_eq!(sum.recent.len(), 2);
        assert_eq!(sum.recent[0].id, "p2");

        // Rapid consecutive inserts never collide on IDs.
        let a = s.upsert_snippet(None, "trig1", "exp1", true).unwrap();
        let b = s.upsert_snippet(None, "trig2", "exp2", true).unwrap();
        assert_ne!(a.id, b.id);
    }
}
