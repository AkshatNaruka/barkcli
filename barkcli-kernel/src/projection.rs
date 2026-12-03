//! Read models maintained from the log inside the append transaction (evidence K19).

use rusqlite::Transaction;

use crate::error::Result;
use crate::event::Event;

/// A projection must be a pure function of per-session event order so that
/// `EventLog::rebuild` reproduces it exactly (spec §8 replay determinism).
pub trait Projection: Send {
    fn name(&self) -> &'static str;
    fn init(&mut self, tx: &Transaction<'_>) -> Result<()>;
    fn reset(&mut self, tx: &Transaction<'_>) -> Result<()>;
    fn apply(&mut self, tx: &Transaction<'_>, ev: &Event) -> Result<()>;
}

use rusqlite::params;

use crate::event::CoreEvent;

/// `tool_calls` read model: one row per tool call with its latest status.
pub struct ToolCallsProjection;

impl Projection for ToolCallsProjection {
    fn name(&self) -> &'static str {
        "tool_calls"
    }

    fn init(&mut self, tx: &Transaction<'_>) -> Result<()> {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS tool_calls(
               session_id TEXT NOT NULL,
               call_id TEXT NOT NULL,
               name TEXT NOT NULL,
               status TEXT NOT NULL,
               call_seq INTEGER NOT NULL,
               result_seq INTEGER,
               PRIMARY KEY(session_id, call_id)
             );",
        )?;
        Ok(())
    }

    fn reset(&mut self, tx: &Transaction<'_>) -> Result<()> {
        tx.execute("DELETE FROM tool_calls", [])?;
        Ok(())
    }

    fn apply(&mut self, tx: &Transaction<'_>, ev: &Event) -> Result<()> {
        let seq = i64::try_from(ev.seq).unwrap_or(i64::MAX);
        match CoreEvent::decode(ev)? {
            Some(CoreEvent::ToolCall { call_id, name, .. }) => {
                tx.execute(
                    "INSERT OR REPLACE INTO tool_calls(session_id, call_id, name, status, call_seq, result_seq)
                     VALUES(?1, ?2, ?3, 'pending', ?4, NULL)",
                    params![ev.session_id, call_id, name, seq],
                )?;
            }
            Some(CoreEvent::ToolResult { call_id, status, .. }) => {
                tx.execute(
                    "UPDATE tool_calls SET status = ?1, result_seq = ?2 WHERE session_id = ?3 AND call_id = ?4",
                    params![status.as_str(), seq, ev.session_id, call_id],
                )?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// Full-text index over model-visible text (episodic memory, spec §5.2).
pub struct FtsProjection;

const FTS_TEXT_CAP: usize = 4_000;

fn cap(s: &str) -> String {
    let mut end = s.len().min(FTS_TEXT_CAP);
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

impl Projection for FtsProjection {
    fn name(&self) -> &'static str {
        "events_fts"
    }

    fn init(&mut self, tx: &Transaction<'_>) -> Result<()> {
        tx.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS events_fts USING fts5(session_id UNINDEXED, seq UNINDEXED, kind UNINDEXED, text);",
        )?;
        Ok(())
    }

    fn reset(&mut self, tx: &Transaction<'_>) -> Result<()> {
        tx.execute("DELETE FROM events_fts", [])?;
        Ok(())
    }

    fn apply(&mut self, tx: &Transaction<'_>, ev: &Event) -> Result<()> {
        let text = match CoreEvent::decode(ev)? {
            Some(CoreEvent::UserMessage { text }) => text,
            Some(CoreEvent::AssistantAttempt { text, .. }) => text,
            Some(CoreEvent::ToolCall { name, arguments, .. }) => format!("{name} {arguments}"),
            Some(CoreEvent::ToolResult { content, .. }) => content,
            _ => return Ok(()),
        };
        if text.trim().is_empty() {
            return Ok(());
        }
        let seq = i64::try_from(ev.seq).unwrap_or(i64::MAX);
        tx.execute(
            "INSERT INTO events_fts(session_id, seq, kind, text) VALUES(?1, ?2, ?3, ?4)",
            params![ev.session_id, seq, ev.kind, cap(&text)],
        )?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtsHit {
    pub session_id: String,
    pub seq: u64,
    pub kind: String,
    pub snippet: String,
}

/// Turn free text into a safe FTS5 query: every term quoted (no operators).
fn fts_query(raw: &str) -> Option<String> {
    let terms: Vec<String> = raw
        .split_whitespace()
        .map(|t| t.chars().filter(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/')).collect::<String>())
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{}\"", t.replace('"', "")))
        .collect();
    if terms.is_empty() { None } else { Some(terms.join(" ")) }
}

/// Search the full-text index, restricted to `sessions` (empty ⇒ no results).
pub fn fts_search(conn: &rusqlite::Connection, query: &str, sessions: &[String], limit: usize) -> Result<Vec<FtsHit>> {
    let Some(q) = fts_query(query) else { return Ok(Vec::new()) };
    if sessions.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders: Vec<String> = (0..sessions.len()).map(|i| format!("?{}", i + 3)).collect();
    let sql = format!(
        "SELECT session_id, seq, kind, snippet(events_fts, 3, '[', ']', '…', 16) FROM events_fts
         WHERE events_fts MATCH ?1 AND session_id IN ({}) ORDER BY rank LIMIT ?2",
        placeholders.join(", ")
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut values: Vec<rusqlite::types::Value> = vec![q.into(), (i64::try_from(limit).unwrap_or(50)).into()];
    values.extend(sessions.iter().map(|s| rusqlite::types::Value::from(s.clone())));
    let rows = stmt.query_map(rusqlite::params_from_iter(values), |r| {
        Ok(FtsHit {
            session_id: r.get(0)?,
            seq: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
            kind: r.get(2)?,
            snippet: r.get(3)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}
