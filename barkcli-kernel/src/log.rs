//! Append-only SQLite event log — the only state (spec §3.1; evidence K1, K7, K19).

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fs2::FileExt;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction};

use crate::error::{KernelError, Result};
use crate::event::{Event, NewEvent, Seq, SessionId, CORE_KINDS};
use crate::projection::Projection;

pub const FORMAT_GENERATION: u32 = 1;
/// How long `open` waits for another writer to release the lock. Covers a
/// process that is just exiting and the fork-to-exec window in which a child
/// briefly shares the lock file descriptor.
pub const LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(1_500);
pub const MIN_SQLITE_VERSION: i32 = 3_054_000;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS events(
  session_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  ts_ms INTEGER NOT NULL,
  kind TEXT NOT NULL,
  ver INTEGER NOT NULL,
  ignorable INTEGER NOT NULL,
  payload TEXT NOT NULL,
  PRIMARY KEY(session_id, seq)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS events_kind ON events(kind);
";

pub fn check_sqlite_version() -> Result<()> {
    if rusqlite::version_number() < MIN_SQLITE_VERSION {
        return Err(KernelError::SqliteTooOld {
            found: rusqlite::version().to_string(),
            required: "3.54.0".into(),
        });
    }
    Ok(())
}

fn lock_path_for(path: &Path) -> PathBuf {
    let mut s: OsString = path.as_os_str().to_owned();
    s.push(".writer.lock");
    PathBuf::from(s)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn check_generation(value: &str) -> Result<()> {
    let found: u32 = value.parse().unwrap_or(u32::MAX);
    if found > FORMAT_GENERATION {
        return Err(KernelError::FormatTooNew { found, supported: FORMAT_GENERATION });
    }
    Ok(())
}

fn to_i64(seq: Seq) -> i64 {
    i64::try_from(seq).unwrap_or(i64::MAX)
}

fn last_seq_on(conn: &Connection, session: &str) -> Result<Seq> {
    let v: i64 = conn.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM events WHERE session_id = ?1",
        params![session],
        |r| r.get(0),
    )?;
    Ok(u64::try_from(v).unwrap_or(0))
}

pub struct EventLog {
    conn: Connection,
    path: PathBuf,
    _writer_lock: Option<File>,
}

impl EventLog {
    /// Open for writing. Holds an exclusive lock on `<db>.writer.lock` for its lifetime.
    pub fn open(path: &Path) -> Result<Self> {
        check_sqlite_version()?;
        let lock = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(lock_path_for(path))?;
        let deadline = std::time::Instant::now() + LOCK_WAIT;
        while lock.try_lock_exclusive().is_err() {
            if std::time::Instant::now() >= deadline {
                return Err(KernelError::Locked(path.display().to_string()));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_millis(5_000))?;
        let _mode: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(SCHEMA)?;
        let existing: Option<String> = conn
            .query_row("SELECT value FROM meta WHERE key = 'format_generation'", [], |r| r.get(0))
            .optional()?;
        match existing {
            Some(v) => check_generation(&v)?,
            None => {
                conn.execute(
                    "INSERT INTO meta(key, value) VALUES('format_generation', ?1)",
                    params![FORMAT_GENERATION.to_string()],
                )?;
            }
        }
        Ok(Self { conn, path: path.to_path_buf(), _writer_lock: Some(lock) })
    }

    /// Open for reading only; never takes the writer lock.
    pub fn open_read_only(path: &Path) -> Result<Self> {
        check_sqlite_version()?;
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_millis(5_000))?;
        let v: String = conn.query_row(
            "SELECT value FROM meta WHERE key = 'format_generation'",
            [],
            |r| r.get(0),
        )?;
        check_generation(&v)?;
        Ok(Self { conn, path: path.to_path_buf(), _writer_lock: None })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn init_projections(&mut self, projections: &mut [Box<dyn Projection>]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for p in projections.iter_mut() {
            p.init(&tx)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Append one or more sessions' events in a single transaction, applying
    /// projections inside it. All-or-nothing.
    pub fn append_batch(
        &mut self,
        batch: &[(SessionId, Vec<NewEvent>)],
        projections: &mut [Box<dyn Projection>],
    ) -> Result<Vec<Vec<Event>>> {
        let tx = self.conn.transaction()?;
        let mut out = Vec::with_capacity(batch.len());
        for (session, events) in batch {
            let first = last_seq_on(&tx, session)? + 1;
            let mut written = Vec::with_capacity(events.len());
            for (next, ne) in (first..).zip(events.iter()) {
                // This build cannot write a non-ignorable kind it does not understand (K6).
                if !ne.ignorable && !CORE_KINDS.contains(&ne.kind.as_str()) {
                    return Err(KernelError::UnknownKind { kind: ne.kind.clone(), ver: ne.ver });
                }
                let ev = Event {
                    session_id: session.clone(),
                    seq: next,
                    ts_ms: now_ms(),
                    kind: ne.kind.clone(),
                    ver: ne.ver,
                    ignorable: ne.ignorable,
                    payload: ne.payload.clone(),
                };
                // Anything stored must stay decodable by recovery and rebuild.
                if !ev.ignorable {
                    crate::event::CoreEvent::decode(&ev)?;
                }
                insert(&tx, &ev)?;
                for p in projections.iter_mut() {
                    p.apply(&tx, &ev)?;
                }
                written.push(ev);
            }
            out.push(written);
        }
        tx.commit()?;
        Ok(out)
    }

    pub fn read(&self, session: &str, after: Seq, limit: usize) -> Result<Vec<Event>> {
        let limit = i64::try_from(limit).unwrap_or(-1);
        let mut stmt = self.conn.prepare_cached(
            "SELECT session_id, seq, ts_ms, kind, ver, ignorable, payload FROM events
             WHERE session_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![session, to_i64(after), limit], raw_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?.into_event()?);
        }
        Ok(out)
    }

    pub fn last_seq(&self, session: &str) -> Result<Seq> {
        last_seq_on(&self.conn, session)
    }

    pub fn sessions(&self) -> Result<Vec<SessionId>> {
        let mut stmt = self.conn.prepare("SELECT DISTINCT session_id FROM events ORDER BY session_id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Reset projections and replay the whole log into them (one transaction).
    pub fn rebuild(&mut self, projections: &mut [Box<dyn Projection>]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for p in projections.iter_mut() {
            p.reset(&tx)?;
        }
        let events = {
            let mut stmt = tx.prepare(
                "SELECT session_id, seq, ts_ms, kind, ver, ignorable, payload FROM events ORDER BY session_id, seq",
            )?;
            let rows = stmt.query_map([], raw_row)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?.into_event()?);
            }
            out
        };
        for ev in &events {
            for p in projections.iter_mut() {
                p.apply(&tx, ev)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Append closers for anything left open by a crash. Idempotent.
    pub fn recover_session(
        &mut self,
        session: &str,
        projections: &mut [Box<dyn Projection>],
    ) -> Result<Vec<Event>> {
        let events = self.read(session, 0, usize::MAX)?;
        let closers = crate::recover::closers(&events)?;
        if closers.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = self.append_batch(&[(session.to_string(), closers)], projections)?;
        Ok(out.pop().unwrap_or_default())
    }

    /// Durability barrier. Call before gate/merge decisions (spec §3.1).
    ///
    /// Commits one tiny write with `synchronous=FULL`: in WAL mode that commit
    /// fsyncs the WAL, which makes every earlier frame durable too. Unlike a
    /// FULL checkpoint it cannot be blocked (or silently skipped) by readers
    /// holding an old snapshot.
    pub fn barrier(&mut self) -> Result<()> {
        self.conn.pragma_update(None, "synchronous", "FULL")?;
        let result = (|| -> Result<()> {
            let tx = self.conn.transaction()?;
            tx.execute(
                "INSERT INTO meta(key, value) VALUES('barrier', '1')
                 ON CONFLICT(key) DO UPDATE SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT)",
                [],
            )?;
            tx.commit()?;
            Ok(())
        })();
        self.conn.pragma_update(None, "synchronous", "NORMAL")?;
        result
    }
}

fn insert(tx: &Transaction<'_>, ev: &Event) -> Result<()> {
    tx.execute(
        "INSERT INTO events(session_id, seq, ts_ms, kind, ver, ignorable, payload)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            ev.session_id,
            to_i64(ev.seq),
            ev.ts_ms,
            ev.kind,
            i64::from(ev.ver),
            ev.ignorable,
            serde_json::to_string(&ev.payload)?,
        ],
    )?;
    Ok(())
}

pub(crate) struct RawRow {
    session_id: String,
    seq: i64,
    ts_ms: i64,
    kind: String,
    ver: i64,
    ignorable: bool,
    payload: String,
}

pub(crate) fn raw_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawRow> {
    Ok(RawRow {
        session_id: r.get(0)?,
        seq: r.get(1)?,
        ts_ms: r.get(2)?,
        kind: r.get(3)?,
        ver: r.get(4)?,
        ignorable: r.get(5)?,
        payload: r.get(6)?,
    })
}

impl RawRow {
    pub(crate) fn into_event(self) -> Result<Event> {
        Ok(Event {
            session_id: self.session_id,
            seq: u64::try_from(self.seq).unwrap_or(0),
            ts_ms: self.ts_ms,
            kind: self.kind,
            ver: u32::try_from(self.ver).unwrap_or(u32::MAX),
            ignorable: self.ignorable,
            payload: serde_json::from_str(&self.payload)?,
        })
    }
}
