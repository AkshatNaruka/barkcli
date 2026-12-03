//! barkcli-kernel — the substrate the management layer and native runtime run on.
//!
//! The append-only event log is the only state (spec §3.1). Projections, live
//! streams and crash recovery are all derived from it.

pub mod budget;
pub mod bus;
pub mod cancel;
pub mod config;
pub mod error;
pub mod event;
pub mod log;
pub mod pipeline;
pub mod plugin_host;
pub mod protocol;
pub mod projection;
pub mod recover;
pub mod registry;
pub mod spill;
pub mod retry;
pub mod stream;
pub mod tool;
pub mod writer;

pub use error::{KernelError, Result};
pub use event::{CancelCause, CoreEvent, Event, NewEvent, Seq, SessionId, ToolStatus, TurnEndReason, Usage};

#[cfg(test)]
mod tests {
    #[test]
    fn bundled_sqlite_meets_floor() {
        assert!(
            rusqlite::version_number() >= 3_054_000,
            "bundled sqlite {} < 3.54.0 (WAL-reset fixes required)",
            rusqlite::version()
        );
    }
}
