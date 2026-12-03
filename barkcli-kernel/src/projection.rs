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
