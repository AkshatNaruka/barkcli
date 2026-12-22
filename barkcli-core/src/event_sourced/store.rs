//! Event store: the abstract log plus two implementations.
//!
//! [`EventStore`] is the read-side contract (positions, streams, receipts).
//! [`OutboxStore`] is the outbox delivery contract.
//! [`InMemoryEventStore`] is a `Mutex`-guarded in-process log (tests, REPL).
//! [`SqliteEventStore`] persists to SQLite (the production default, mirroring
//! t3code's `statev2.sqlite` layout: events + receipts + outbox in one file).
//!
//! Writing is done through [`super::sink::EventSink`], which commits events,
//! receipt, outbox, and projection checkpoints in one transaction. The raw
//! `append` on [`EventStore`] exists for callers that only need the log.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, ErrorCode, OpenFlags, OptionalExtension, TransactionBehavior};
use uuid::Uuid;

/// Default SQLite busy timeout (10 seconds) so parallel agent workers and
/// concurrent server readers wait out write lock contention instead of
/// failing immediately with `SQLITE_BUSY`.
pub const DEFAULT_BUSY_TIMEOUT_MS: u64 = 10_000;

/// Maximum application-level retries on transient `SQLITE_BUSY` / `SQLITE_LOCKED`
/// errors as defense-in-depth beyond SQLite's own `busy_timeout`.
const MAX_BUSY_RETRIES: u32 = 8;

use super::command::{CommandId, CommandReceipt};
use super::event::{EventId, NewEvent, StoredEvent, StreamId};
use super::outbox::OutboxMessage;
use super::EventSourcedError;

/// Read-side contract over the committed event log and receipts.
pub trait EventStore: Send + Sync {
    /// Last per-stream sequence (0 when the stream is empty).
    fn stream_version(&self, stream_id: &str) -> Result<u64, EventSourcedError>;
    /// Events of `stream_id` with `stream_seq > from_seq`, in order.
    fn read_stream(&self, stream_id: &str, from_seq: u64) -> Result<Vec<StoredEvent>, EventSourcedError>;
    /// Events with `global_seq > from_global_seq`, in order, up to `limit`.
    fn read_all(&self, from_global_seq: u64, limit: usize) -> Result<Vec<StoredEvent>, EventSourcedError>;
    /// Latest assigned global position (0 when the log is empty).
    fn global_seq(&self) -> Result<u64, EventSourcedError>;
    fn find_receipt(&self, command_id: &CommandId) -> Result<Option<CommandReceipt>, EventSourcedError>;
    /// Flip a receipt to `Completed` (see [`super::lifecycle`]).
    fn mark_receipt_completed(&self, command_id: &CommandId, at: DateTime<Utc>) -> Result<(), EventSourcedError>;
    /// Append committed events to `stream_id`, checking `expected_version`
    /// (the caller's view of the stream version) for optimistic concurrency.
    /// Prefer [`super::sink::EventSink::commit`] when a receipt or outbox
    /// rows must land in the same transaction.
    fn append(
        &self,
        stream_id: &str,
        expected_version: Option<u64>,
        events: &[NewEvent],
    ) -> Result<Vec<StoredEvent>, EventSourcedError>;
}

/// Outbox delivery contract.
pub trait OutboxStore: Send + Sync {
    fn fetch_outbox_due(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<OutboxMessage>, EventSourcedError>;
    fn mark_outbox_dispatched(&self, id: Uuid, at: DateTime<Utc>) -> Result<(), EventSourcedError>;
    fn mark_outbox_failed(&self, id: Uuid, error: String, next_retry_at: DateTime<Utc>) -> Result<(), EventSourcedError>;
    fn count_outbox_pending(&self) -> Result<usize, EventSourcedError>;
}

// ---------------------------------------------------------------------------
// In-memory implementation
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(crate) struct InMemoryInner {
    /// Global log in `global_seq` order.
    pub(crate) events: Vec<StoredEvent>,
    /// Per-stream `stream_seq` counter (last assigned).
    pub(crate) stream_versions: HashMap<StreamId, u64>,
    pub(crate) receipts: HashMap<CommandId, CommandReceipt>,
    /// P0.1: SHA-256 chain of accepted command receipts.
    pub(crate) chain: Vec<super::receipt_chain::ChainEntry>,
    pub(crate) outbox: Vec<OutboxMessage>,
    pub(crate) checkpoints: HashMap<String, u64>,
}

/// In-process event store. Correct for tests and single-process tools; use
/// [`SqliteEventStore`] for durability.
#[derive(Default)]
pub struct InMemoryEventStore {
    pub(crate) inner: Mutex<InMemoryInner>,
}

impl InMemoryEventStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl EventStore for InMemoryEventStore {
    fn stream_version(&self, stream_id: &str) -> Result<u64, EventSourcedError> {
        Ok(*self.inner.lock().unwrap().stream_versions.get(stream_id).unwrap_or(&0))
    }

    fn read_stream(&self, stream_id: &str, from_seq: u64) -> Result<Vec<StoredEvent>, EventSourcedError> {
        let inner = self.inner.lock().unwrap();
        Ok(inner
            .events
            .iter()
            .filter(|event| event.stream_id == stream_id && event.stream_seq > from_seq)
            .cloned()
            .collect())
    }

    fn read_all(&self, from_global_seq: u64, limit: usize) -> Result<Vec<StoredEvent>, EventSourcedError> {
        let inner = self.inner.lock().unwrap();
        Ok(inner
            .events
            .iter()
            .filter(|event| event.global_seq > from_global_seq)
            .take(limit)
            .cloned()
            .collect())
    }

    fn global_seq(&self) -> Result<u64, EventSourcedError> {
        Ok(self.inner.lock().unwrap().events.last().map(|event| event.global_seq).unwrap_or(0))
    }

    fn find_receipt(&self, command_id: &CommandId) -> Result<Option<CommandReceipt>, EventSourcedError> {
        Ok(self.inner.lock().unwrap().receipts.get(command_id).cloned())
    }

    fn mark_receipt_completed(&self, command_id: &CommandId, at: DateTime<Utc>) -> Result<(), EventSourcedError> {
        let mut inner = self.inner.lock().unwrap();
        let receipt = inner
            .receipts
            .get_mut(command_id)
            .ok_or_else(|| EventSourcedError::ReceiptNotFound(command_id.clone()))?;
        match receipt.status {
            super::command::ReceiptStatus::Accepted => {
                receipt.status = super::command::ReceiptStatus::Completed;
                receipt.completed_at = Some(at);
                Ok(())
            }
            super::command::ReceiptStatus::Completed => Ok(()),
            super::command::ReceiptStatus::Rejected => Err(EventSourcedError::Validation(format!(
                "cannot mark rejected command `{command_id}` as completed"
            ))),
        }
    }

    fn append(
        &self,
        stream_id: &str,
        expected_version: Option<u64>,
        events: &[NewEvent],
    ) -> Result<Vec<StoredEvent>, EventSourcedError> {
        append_in_memory(self, stream_id, expected_version, events)
    }
}

impl OutboxStore for InMemoryEventStore {
    fn fetch_outbox_due(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<OutboxMessage>, EventSourcedError> {
        let inner = self.inner.lock().unwrap();
        Ok(inner
            .outbox
            .iter()
            .filter(|message| message.is_due(now))
            .take(limit)
            .cloned()
            .collect())
    }

    fn mark_outbox_dispatched(&self, id: Uuid, at: DateTime<Utc>) -> Result<(), EventSourcedError> {
        let mut inner = self.inner.lock().unwrap();
        let message = inner
            .outbox
            .iter_mut()
            .find(|message| message.id == id)
            .ok_or_else(|| EventSourcedError::Store(format!("outbox message {id} not found")))?;
        message.status = super::outbox::OutboxStatus::Dispatched;
        message.dispatched_at = Some(at);
        Ok(())
    }

    fn mark_outbox_failed(&self, id: Uuid, error: String, next_retry_at: DateTime<Utc>) -> Result<(), EventSourcedError> {
        let mut inner = self.inner.lock().unwrap();
        let message = inner
            .outbox
            .iter_mut()
            .find(|message| message.id == id)
            .ok_or_else(|| EventSourcedError::Store(format!("outbox message {id} not found")))?;
        message.attempts += 1;
        message.status = super::outbox::OutboxStatus::Failed;
        message.last_error = Some(error);
        message.next_retry_at = next_retry_at;
        Ok(())
    }

    fn count_outbox_pending(&self) -> Result<usize, EventSourcedError> {
        let inner = self.inner.lock().unwrap();
        Ok(inner
            .outbox
            .iter()
            .filter(|message| message.status != super::outbox::OutboxStatus::Dispatched)
            .count())
    }
}

// ---------------------------------------------------------------------------
// SQLite implementation
// ---------------------------------------------------------------------------

/// SQLite-backed event store (production default). A single connection is
/// serialized behind a `Mutex`, and [`super::sink::EventSink::commit`] runs
/// `BEGIN IMMEDIATE` so the four-table commit either lands whole or not at
/// all.
pub struct SqliteEventStore {
    conn: Mutex<Connection>,
}

/// Open (or create) the append-only event log for a project root.
///
/// Phase 0 blueprint P0.1: `.board/events.sqlite` is the durable source of
/// truth; existing `*.board` YAML files remain the readable projection.
pub fn open_project_event_store(root: &Path) -> Result<SqliteEventStore, EventSourcedError> {
    let dir = root.join(".board");
    std::fs::create_dir_all(&dir).map_err(|e| EventSourcedError::Store(e.to_string()))?;
    SqliteEventStore::open(dir.join("events.sqlite"))
}

impl SqliteEventStore {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, EventSourcedError> {
        Self::open_with_busy_timeout(path, Duration::from_millis(DEFAULT_BUSY_TIMEOUT_MS))
    }

    /// Open (or create) a SQLite event store with an explicit `busy_timeout`.
    pub fn open_with_busy_timeout<P: AsRef<Path>>(
        path: P,
        busy_timeout: Duration,
    ) -> Result<Self, EventSourcedError> {
        let conn = Connection::open(path).map_err(storage_error)?;
        Self::initialize(conn, busy_timeout)
    }

    /// Open an existing SQLite event store in read-only mode with `busy_timeout`
    /// configured, so concurrent server readers never block writers or hit
    /// `SQLITE_BUSY` during WAL checkpoints.
    pub fn open_read_only<P: AsRef<Path>>(path: P) -> Result<Self, EventSourcedError> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(storage_error)?;
        conn.busy_timeout(Duration::from_millis(DEFAULT_BUSY_TIMEOUT_MS))
            .map_err(storage_error)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn in_memory() -> Result<Self, EventSourcedError> {
        let conn = Connection::open_in_memory().map_err(storage_error)?;
        Self::initialize(conn, Duration::from_millis(DEFAULT_BUSY_TIMEOUT_MS))
    }

    /// Inspect the active SQLite `journal_mode` pragma (e.g. `"wal"`).
    pub fn journal_mode(&self) -> Result<String, EventSourcedError> {
        let conn = self.lock_conn();
        conn.query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
            .map_err(storage_error)
    }

    /// Inspect the active SQLite `busy_timeout` pragma in milliseconds.
    pub fn busy_timeout_ms(&self) -> Result<i64, EventSourcedError> {
        let conn = self.lock_conn();
        conn.query_row("PRAGMA busy_timeout", [], |row| row.get::<_, i64>(0))
            .map_err(storage_error)
    }

    /// Verify every typed receipt in this store is chained and untampered.
    pub fn verify_receipt_chain(&self) -> Result<(), EventSourcedError> {
        let conn = self.lock_conn();
        super::receipt_chain::verify_receipt_chain(&conn)
    }

    fn initialize(conn: Connection, busy_timeout: Duration) -> Result<Self, EventSourcedError> {
        // Configure busy_timeout BEFORE any PRAGMA or DDL so simultaneous
        // openers on a fresh database wait out initial WAL setup instead of
        // failing with SQLITE_BUSY.
        conn.busy_timeout(busy_timeout).map_err(storage_error)?;
        let conn = Mutex::new(conn);
        {
            let guard = conn.lock().unwrap();
            retry_on_busy(|| {
                guard
                    .execute_batch(
                        "
                        PRAGMA journal_mode = WAL;
                        PRAGMA synchronous = NORMAL;
                        PRAGMA foreign_keys = ON;
                        PRAGMA temp_store = MEMORY;
                        PRAGMA wal_autocheckpoint = 1000;
                        CREATE TABLE IF NOT EXISTS events (
                            global_seq   INTEGER PRIMARY KEY AUTOINCREMENT,
                            event_id     TEXT NOT NULL UNIQUE,
                            stream_id    TEXT NOT NULL,
                            stream_seq   INTEGER NOT NULL,
                            event_type   TEXT NOT NULL,
                            payload      TEXT NOT NULL,
                            occurred_at  TEXT NOT NULL,
                            correlation_id TEXT,
                            causation_id TEXT,
                            UNIQUE(stream_id, stream_seq)
                        );
                        CREATE INDEX IF NOT EXISTS idx_events_stream
                            ON events(stream_id, stream_seq);
                        CREATE TABLE IF NOT EXISTS command_receipts (
                            command_id   TEXT PRIMARY KEY,
                            command_type TEXT NOT NULL,
                            stream_id    TEXT NOT NULL,
                            status       TEXT NOT NULL,
                            reason       TEXT,
                            result_event_ids TEXT NOT NULL,
                            command_payload  TEXT NOT NULL,
                            issued_at    TEXT NOT NULL,
                            accepted_at  TEXT NOT NULL,
                            completed_at TEXT
                        );
                        CREATE TABLE IF NOT EXISTS outbox (
                            id             TEXT PRIMARY KEY,
                            topic          TEXT NOT NULL,
                            payload        TEXT NOT NULL,
                            status         TEXT NOT NULL,
                            attempts       INTEGER NOT NULL,
                            created_at     TEXT NOT NULL,
                            next_retry_at  TEXT NOT NULL,
                            dispatched_at  TEXT,
                            last_error     TEXT
                        );
                        CREATE INDEX IF NOT EXISTS idx_outbox_due
                            ON outbox(status, next_retry_at);
                        CREATE TABLE IF NOT EXISTS projection_checkpoints (
                            name           TEXT PRIMARY KEY,
                            last_global_seq INTEGER NOT NULL
                        );
                        -- P0.1: append-only SHA-256 receipt chain. Never UPDATE or
                        -- DELETE rows here; a broken chain is a tamper signal.
                        CREATE TABLE IF NOT EXISTS receipt_chain (
                            seq              INTEGER PRIMARY KEY,
                            command_id       TEXT NOT NULL UNIQUE,
                            command_type     TEXT NOT NULL,
                            stream_id        TEXT NOT NULL,
                            result_event_ids TEXT NOT NULL,
                            payload_hash     TEXT NOT NULL,
                            prev_hash        TEXT NOT NULL,
                            hash             TEXT NOT NULL UNIQUE,
                            accepted_at      TEXT NOT NULL
                        );
                        ",
                    )
                    .map_err(storage_error)
            })?;
        }
        Ok(Self { conn })
    }

    pub(crate) fn lock_conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap()
    }
}

impl EventStore for SqliteEventStore {
    fn stream_version(&self, stream_id: &str) -> Result<u64, EventSourcedError> {
        let conn = self.lock_conn();
        let version = conn
            .query_row(
                "SELECT COALESCE(MAX(stream_seq), 0) FROM events WHERE stream_id = ?1",
                params![stream_id],
                |row| row.get::<_, i64>(0),
            )
            .map_err(storage_error)?;
        Ok(version.max(0) as u64)
    }

    fn read_stream(&self, stream_id: &str, from_seq: u64) -> Result<Vec<StoredEvent>, EventSourcedError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare(
                "SELECT * FROM events WHERE stream_id = ?1 AND stream_seq > ?2 ORDER BY stream_seq",
            )
            .map_err(storage_error)?;
        let rows = stmt
            .query_map(params![stream_id, from_seq], decode_event_row)
            .map_err(storage_error)?;
        rows.map(|row| row.map_err(storage_error)).collect()
    }

    fn read_all(&self, from_global_seq: u64, limit: usize) -> Result<Vec<StoredEvent>, EventSourcedError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare(
                "SELECT * FROM events WHERE global_seq > ?1 ORDER BY global_seq LIMIT ?2",
            )
            .map_err(storage_error)?;
        let rows = stmt
            .query_map(params![from_global_seq, limit as i64], decode_event_row)
            .map_err(storage_error)?;
        rows.map(|row| row.map_err(storage_error)).collect()
    }

    fn global_seq(&self) -> Result<u64, EventSourcedError> {
        let conn = self.lock_conn();
        let seq = conn
            .query_row(
                "SELECT COALESCE(MAX(global_seq), 0) FROM events",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map_err(storage_error)?;
        Ok(seq.max(0) as u64)
    }

    fn find_receipt(&self, command_id: &CommandId) -> Result<Option<CommandReceipt>, EventSourcedError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare("SELECT * FROM command_receipts WHERE command_id = ?1")
            .map_err(storage_error)?;
        let mut rows = stmt
            .query_map(params![command_id.to_string()], decode_receipt_row)
            .map_err(storage_error)?;
        rows.next().transpose().map_err(storage_error)
    }

    fn mark_receipt_completed(&self, command_id: &CommandId, at: DateTime<Utc>) -> Result<(), EventSourcedError> {
        let mut conn = self.lock_conn();
        retry_on_busy(|| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(storage_error)?;
            let status: Option<String> = tx
                .query_row(
                    "SELECT status FROM command_receipts WHERE command_id = ?1",
                    params![command_id.to_string()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(storage_error)?;
            match status.as_deref() {
                None => return Err(EventSourcedError::ReceiptNotFound(command_id.clone())),
                Some("completed") => {
                    tx.commit().map_err(storage_error)?;
                    return Ok(());
                }
                Some("rejected") => {
                    return Err(EventSourcedError::Validation(format!(
                        "cannot mark rejected command `{command_id}` as completed"
                    )));
                }
                Some(_) => {
                    tx.execute(
                        "UPDATE command_receipts SET status = 'completed', completed_at = ?1 \
                         WHERE command_id = ?2 AND status = 'accepted'",
                        params![at.to_rfc3339(), command_id.to_string()],
                    )
                    .map_err(storage_error)?;
                    tx.commit().map_err(storage_error)?;
                    Ok(())
                }
            }
        })
    }

    fn append(
        &self,
        stream_id: &str,
        expected_version: Option<u64>,
        events: &[NewEvent],
    ) -> Result<Vec<StoredEvent>, EventSourcedError> {
        append_in_sqlite(self, stream_id, expected_version, events)
    }
}

impl OutboxStore for SqliteEventStore {
    fn fetch_outbox_due(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<OutboxMessage>, EventSourcedError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare(
                "SELECT * FROM outbox \
                 WHERE status != 'dispatched' AND next_retry_at <= ?1 \
                 ORDER BY created_at LIMIT ?2",
            )
            .map_err(storage_error)?;
        let rows = stmt
            .query_map(params![now.to_rfc3339(), limit as i64], decode_outbox_row)
            .map_err(storage_error)?;
        rows.map(|row| row.map_err(storage_error)).collect()
    }

    fn mark_outbox_dispatched(&self, id: Uuid, at: DateTime<Utc>) -> Result<(), EventSourcedError> {
        let mut conn = self.lock_conn();
        retry_on_busy(|| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(storage_error)?;
            let updated = tx
                .execute(
                    "UPDATE outbox SET status = 'dispatched', dispatched_at = ?1 WHERE id = ?2",
                    params![at.to_rfc3339(), id.to_string()],
                )
                .map_err(storage_error)?;
            if updated == 0 {
                return Err(EventSourcedError::Store(format!("outbox message {id} not found")));
            }
            tx.commit().map_err(storage_error)?;
            Ok(())
        })
    }

    fn mark_outbox_failed(&self, id: Uuid, error: String, next_retry_at: DateTime<Utc>) -> Result<(), EventSourcedError> {
        let mut conn = self.lock_conn();
        retry_on_busy(|| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(storage_error)?;
            let updated = tx
                .execute(
                    "UPDATE outbox SET status = 'failed', attempts = attempts + 1, \
                     last_error = ?1, next_retry_at = ?2 WHERE id = ?3",
                    params![error, next_retry_at.to_rfc3339(), id.to_string()],
                )
                .map_err(storage_error)?;
            if updated == 0 {
                return Err(EventSourcedError::Store(format!("outbox message {id} not found")));
            }
            tx.commit().map_err(storage_error)?;
            Ok(())
        })
    }

    fn count_outbox_pending(&self) -> Result<usize, EventSourcedError> {
        let conn = self.lock_conn();
        let count = conn
            .query_row(
                "SELECT COUNT(*) FROM outbox WHERE status != 'dispatched'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map_err(storage_error)?;
        Ok(count.max(0) as usize)
    }
}

// ---------------------------------------------------------------------------
// Row decoding helpers (used by store reads and sink-committed reads)
// ---------------------------------------------------------------------------

pub(crate) fn decode_event_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredEvent> {
    let event_id: String = row.get(1)?;
    let causation: Option<String> = row.get(8)?;
    Ok(StoredEvent {
        global_seq: row.get::<_, i64>(0)? as u64,
        event_id: EventId::parse(&event_id).map_err(|_| rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, "bad event_id"))))?,
        stream_id: row.get(2)?,
        stream_seq: row.get::<_, i64>(3)? as u64,
        event_type: row.get(4)?,
        payload: serde_json::from_str(&row.get::<_, String>(5)?).map_err(|_| rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, "bad payload"))))?,
        occurred_at: parse_time(&row.get::<_, String>(6)?),
        correlation_id: row.get(7)?,
        causation_id: causation.and_then(|id| CommandId::parse(&id).ok()),
    })
}

pub(crate) fn decode_receipt_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CommandReceipt> {
    let status: String = row.get(3)?;
    let result_ids: String = row.get::<_, String>(5)?;
    let completed: Option<String> = row.get(9)?;
    Ok(CommandReceipt {
        command_id: CommandId::parse(&row.get::<_, String>(0)?)
            .map_err(|_| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, "bad command_id"))))?,
        command_type: row.get(1)?,
        stream_id: row.get(2)?,
        status: match status.as_str() {
            "completed" => super::command::ReceiptStatus::Completed,
            "rejected" => super::command::ReceiptStatus::Rejected,
            _ => super::command::ReceiptStatus::Accepted,
        },
        reason: row.get(4)?,
        result_event_ids: serde_json::from_str(&result_ids).unwrap_or_default(),
        command_payload: serde_json::from_str(&row.get::<_, String>(6)?).unwrap_or(serde_json::Value::Null),
        issued_at: parse_time(&row.get::<_, String>(7)?),
        accepted_at: parse_time(&row.get::<_, String>(8)?),
        completed_at: completed.map(|value| parse_time(&value)),
    })
}

pub(crate) fn decode_outbox_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<OutboxMessage> {
    let status: String = row.get(3)?;
    Ok(OutboxMessage {
        id: row.get::<_, String>(0)?.parse().map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, "bad outbox id")))
        })?,
        topic: row.get(1)?,
        payload: serde_json::from_str(&row.get::<_, String>(2)?).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, "bad payload")))
        })?,
        status: match status.as_str() {
            "dispatched" => super::outbox::OutboxStatus::Dispatched,
            "failed" => super::outbox::OutboxStatus::Failed,
            _ => super::outbox::OutboxStatus::Pending,
        },
        attempts: row.get::<_, i64>(4)? as u32,
        created_at: parse_time(&row.get::<_, String>(5)?),
        next_retry_at: parse_time(&row.get::<_, String>(6)?),
        dispatched_at: row.get::<_, Option<String>>(7)?.map(|value| parse_time(&value)),
        last_error: row.get(8)?,
    })
}

/// Parse an RFC3339 timestamp written by this module. Legacy/garbage rows
/// decode to UTC epoch rather than failing the whole read.
pub(crate) fn parse_time(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .map(|parsed| parsed.with_timezone(&Utc))
        .unwrap_or_else(|_| DateTime::<Utc>::from_timestamp(0, 0).unwrap())
}

pub(crate) fn storage_error(error: rusqlite::Error) -> EventSourcedError {
    if let rusqlite::Error::SqliteFailure(ref err, _) = error {
        if matches!(err.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) {
            return EventSourcedError::Store(format!("SQLITE_BUSY: {error}"));
        }
    }
    EventSourcedError::Store(error.to_string())
}

fn is_busy_error(error: &EventSourcedError) -> bool {
    match error {
        EventSourcedError::Store(msg) => {
            msg.contains("SQLITE_BUSY")
                || msg.contains("database is locked")
                || msg.contains("database table is locked")
        }
        _ => false,
    }
}

/// Retry a SQLite write closure on transient `SQLITE_BUSY` / `SQLITE_LOCKED`
/// errors with bounded exponential backoff (defense-in-depth beyond SQLite's
/// native `busy_timeout`).
pub(crate) fn retry_on_busy<T, F>(mut f: F) -> Result<T, EventSourcedError>
where
    F: FnMut() -> Result<T, EventSourcedError>,
{
    let mut attempt = 0u32;
    loop {
        match f() {
            Ok(value) => return Ok(value),
            Err(err) if is_busy_error(&err) && attempt < MAX_BUSY_RETRIES => {
                attempt += 1;
                let backoff_ms = 10u64.saturating_mul(1u64 << attempt.min(5));
                std::thread::sleep(Duration::from_millis(backoff_ms));
            }
            Err(err) => return Err(err),
        }
    }
}

/// Insert one new event into `conn` under `stream_id`, assigning the
/// per-stream sequence. Callers own the surrounding transaction.
pub(crate) fn insert_event(
    conn: &Connection,
    stream_id: &str,
    event: &NewEvent,
) -> Result<StoredEvent, EventSourcedError> {
    let next = conn
        .query_row(
            "SELECT COALESCE(MAX(stream_seq), 0) + 1 FROM events WHERE stream_id = ?1",
            params![stream_id],
            |row| row.get::<_, i64>(0),
        )
        .map_err(storage_error)?;
    conn.execute(
        "INSERT INTO events (event_id, stream_id, stream_seq, event_type, payload, occurred_at, correlation_id, causation_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            event.event_id.to_string(),
            stream_id,
            next,
            event.event_type,
            serde_json::to_string(&event.payload).unwrap_or_else(|_| "null".into()),
            event.occurred_at.to_rfc3339(),
            event.correlation_id,
            event.causation_id.as_ref().map(|id| id.to_string()),
        ],
    )
    .map_err(storage_error)?;
    let global_seq = conn.last_insert_rowid() as u64;
    Ok(StoredEvent {
        event_id: event.event_id.clone(),
        stream_id: stream_id.to_string(),
        global_seq,
        stream_seq: next as u64,
        event_type: event.event_type.clone(),
        payload: event.payload.clone(),
        occurred_at: event.occurred_at,
        correlation_id: event.correlation_id.clone(),
        causation_id: event.causation_id.clone(),
    })
}

/// Append `events` to the in-memory log under one lock (a single logical
/// transaction: either every event lands or — on a concurrency failure —
// none does).
pub(crate) fn append_in_memory(
    store: &InMemoryEventStore,
    stream_id: &str,
    expected_version: Option<u64>,
    events: &[NewEvent],
) -> Result<Vec<StoredEvent>, EventSourcedError> {
    let mut inner = store.inner.lock().unwrap();
    if let Some(expected) = expected_version {
        let actual = inner.stream_versions.get(stream_id).copied().unwrap_or(0);
        if actual != expected {
            return Err(EventSourcedError::Concurrency {
                stream_id: stream_id.to_string(),
                expected,
                actual,
            });
        }
    }
    let mut stored = Vec::with_capacity(events.len());
    for event in events {
        let stream_seq = inner.stream_versions.get(stream_id).copied().unwrap_or(0) + 1;
        let global_seq = inner.events.len() as u64 + 1;
        let mut stored_event: StoredEvent = event.clone().into();
        stored_event.stream_id = stream_id.to_string();
        stored_event.global_seq = global_seq;
        stored_event.stream_seq = stream_seq;
        inner.stream_versions.insert(stream_id.to_string(), stream_seq);
        inner.events.push(stored_event.clone());
        stored.push(stored_event);
    }
    Ok(stored)
}

/// Append `events` to SQLite inside a single `BEGIN IMMEDIATE` transaction
/// with bounded retry on transient `SQLITE_BUSY` contention.
pub(crate) fn append_in_sqlite(
    store: &SqliteEventStore,
    stream_id: &str,
    expected_version: Option<u64>,
    events: &[NewEvent],
) -> Result<Vec<StoredEvent>, EventSourcedError> {
    let mut conn = store.lock_conn();
    retry_on_busy(|| {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        if let Some(expected) = expected_version {
            let actual = tx
                .query_row(
                    "SELECT COALESCE(MAX(stream_seq), 0) FROM events WHERE stream_id = ?1",
                    params![stream_id],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(storage_error)?
                .max(0) as u64;
            if actual != expected {
                return Err(EventSourcedError::Concurrency {
                    stream_id: stream_id.to_string(),
                    expected,
                    actual,
                });
            }
        }
        let mut stored = Vec::with_capacity(events.len());
        for event in events {
            stored.push(insert_event(&tx, stream_id, event)?);
        }
        tx.commit().map_err(storage_error)?;
        Ok(stored)
    })
}

#[cfg(test)]
pub(super) fn event_type_of(event: &NewEvent) -> &str {
    &event.event_type
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event_sourced::event::NewEvent;
    use serde_json::json;

    fn temp_project(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "bark_eval_{}_{}",
            tag,
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn project_event_store_is_append_only_and_replayable() {
        let root = temp_project("event_store");
        let store = open_project_event_store(&root).unwrap();
        let db = root.join(".board").join("events.sqlite");
        assert!(db.exists(), "event store must be created under .board/");

        let created = NewEvent::new(
            "card_created",
            json!({ "card_id": "eval-1", "title": "Eval task" }),
            Utc::now(),
        );
        let stored = store.append("card:eval-1", Some(0), &[created]).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].stream_seq, 1);
        assert_eq!(store.stream_version("card:eval-1").unwrap(), 1);
        assert_eq!(store.global_seq().unwrap(), 1);
        assert_eq!(store.read_stream("card:eval-1", 0).unwrap().len(), 1);

        // A stale expected version is rejected: the log is append-only and
        // optimistic-concurrency guarded, never silently overwritten.
        let moved = NewEvent::new("card_moved", json!({ "column": "doing" }), Utc::now());
        assert!(store.append("card:eval-1", Some(0), &[moved.clone()]).is_err());
        store.append("card:eval-1", Some(1), &[moved]).unwrap();
        assert_eq!(store.stream_version("card:eval-1").unwrap(), 2);
        assert_eq!(store.read_stream("card:eval-1", 1).unwrap().len(), 1);

        // Durability: a fresh handle replays the same committed facts.
        let reopened = SqliteEventStore::open(&db).unwrap();
        assert_eq!(reopened.global_seq().unwrap(), 2);
        assert_eq!(reopened.read_all(0, 10).unwrap().len(), 2);

        std::fs::remove_dir_all(root).ok();
    }
}
