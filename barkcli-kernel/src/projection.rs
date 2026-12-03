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
