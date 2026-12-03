# M1a — Kernel Core (Event Log, Writer, Projections, Bus, Cancellation) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship the `barkcli-kernel` crate's foundation: an append-only SQLite event log that is the sole source of truth, a group-committing writer actor, transactional projections with replay determinism, crash recovery via closers, a never-blocking per-subscriber bus with gap-free resume, and a typed cancellation tree.

**Architecture:** New workspace crate `barkcli-kernel` with no domain logic (spec §3). Synchronous `EventLog` over rusqlite owns storage; `LogWriter` runs it on a dedicated OS thread fed by a bounded tokio channel, commits batches, then publishes to the `Bus`. Readers (`SessionStream`) subscribe first, then read the log, so they never miss or duplicate an event. Nothing else in the workspace depends on the kernel yet (strangler migration, spec §6.3).

**Tech Stack:** Rust 2021, rusqlite (bundled SQLite ≥ 3.54, WAL), tokio (sync/rt), tokio-util (`CancellationToken`), fs2 (cross-process writer lock), serde/serde_json, thiserror; dev: tempfile, proptest.

**Spec:** `docs/superpowers/specs/2026-12-03-best-in-class-harness-design.md` §3.1–§3.3, §7, §8. Evidence rules K1–K8, K11, K17, K19 in `docs/research/2026-12-03-harness-evidence.md` §2–§3.

## Global Constraints

- Kernel crate contains no domain logic (no git, boards, models, providers).
- The log is the only state: projections must be rebuildable by replay and must depend only on **per-session** event order.
- Event kinds are versioned; unknown kinds are refused unless `ignorable`; plugin kinds are `plugin:<name>/<event>` and always ignorable.
- No per-token events; one durable record per model attempt (`assistant/attempt`).
- `tool/call` is durable before side effects; recovery marks orphaned calls `interrupted`, never re-runs them.
- Storage never repairs; the resuming owner appends closers.
- Single writer per database file, enforced by an exclusive lock on `<db>.writer.lock`.
- `synchronous=NORMAL` in WAL; `barrier()` (FULL checkpoint) before gate/merge decisions.
- Bundled SQLite must be ≥ 3.54.0 (`MIN_SQLITE_VERSION = 3_054_000`).
- No `unwrap()/expect()/panic!` in non-test kernel code (skill `rust-no-panic`); `tokio::sync::mpsc::channel(0)` panics — always clamp capacity to ≥ 1.
- `cargo test --workspace` stays green throughout.
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Kernel-only commits don't touch app surfaces, so the Mac app deploy is not required until a later plan wires the kernel into `barkcli-server`/`barkcli-cli`.

## Skills to use

| When | Skill |
|---|---|
| Before starting | `superpowers:using-git-worktrees` (branch `feat/m1a-kernel-core`) |
| Every task | `superpowers:test-driven-development`, `rust-no-panic` |
| Tasks 6–7 | `exec-and-process-safety` (thread/actor lifecycle, no orphaned work) |
| Before each "done" claim | `superpowers:verification-before-completion` |
| End of plan | `code-review` (high), `security-review-barkcli` (lock/permissions), `superpowers:finishing-a-development-branch` |

## Review Focus

1. **Two processes open the same log for writing** (e.g. `barkcli serve` and `barkcli run` at once) — the second must get `KernelError::Locked`, never interleave writes. → test in Task 3.
2. **A log written by a newer barkcli is opened by an older one** — open must fail with `FormatTooNew`, not misread events. → test in Task 3.
3. **The process is killed (`kill -9`) mid-append** — reopen must pass `PRAGMA integrity_check`, seqs must be contiguous, and recovery must close the open tool call/step/turn exactly once. → test in Task 5.
4. **A UI client stops reading while an agent streams events** — the writer must never block; the client's stream is evicted and resumes from the log with no gaps or duplicates. → tests in Tasks 6 and 8.
5. **One caller appends an invalid event in the same group commit as valid callers** — only the invalid caller gets an error; the others' events commit with correct seqs. → test in Task 7.

---

### Task 1: Workspace rusqlite upgrade + kernel crate scaffold + errors

**Files:**
- Modify: `Cargo.toml` (workspace members + `[workspace.dependencies]`)
- Modify: `barkcli-core/Cargo.toml:32`, `barkcli-claims/Cargo.toml:11`, `barkcli-graph/Cargo.toml:11`
- Create: `barkcli-kernel/Cargo.toml`, `barkcli-kernel/src/lib.rs`, `barkcli-kernel/src/error.rs`

**Interfaces:**
- Produces: `barkcli_kernel::{KernelError, Result}` with variants `Sqlite(rusqlite::Error)`, `Json(serde_json::Error)`, `Io(std::io::Error)`, `UnknownKind{kind,ver}`, `FormatTooNew{found,supported}`, `SqliteTooOld{found,required}`, `Locked(String)`, `Write(String)`, `WriterStopped`.

- [ ] **Step 1: Move rusqlite to a workspace dependency (no version change yet)**

In root `Cargo.toml` add `"barkcli-kernel",` to `members` and append:

```toml
[workspace.dependencies]
rusqlite = { version = "0.32", features = ["bundled"] }
```
In `barkcli-core`, `barkcli-claims`, `barkcli-graph` replace the rusqlite line with `rusqlite = { workspace = true }` (keep the trailing comment in core).

Run: `cargo build --workspace` — Expected: build fails only because `barkcli-kernel` does not exist yet. Continue to Step 2 before re-running.

- [ ] **Step 2: Create the crate**

`barkcli-kernel/Cargo.toml`:

```toml
[package]
name = "barkcli-kernel"
description = "barkcli kernel: append-only event log, projections, bus and cancellation — the substrate of the management layer for AI agents"
version = "0.4.72"
edition = "2021"
license = "MIT"
repository = "https://github.com/AkshatNaruka/barkcli"

[dependencies]
rusqlite = { workspace = true }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
thiserror = "1"
tokio = { version = "1", features = ["sync", "rt", "macros", "time"] }
tokio-util = "0.7"
fs2 = "0.4"

[dev-dependencies]
tempfile = "3"
proptest = "1"
tokio = { version = "1", features = ["sync", "rt", "rt-multi-thread", "macros", "time"] }
```

`barkcli-kernel/src/error.rs`:

```rust
use thiserror::Error;

#[derive(Debug, Error)]
pub enum KernelError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("unknown event kind '{kind}' v{ver} (not ignorable)")]
    UnknownKind { kind: String, ver: u32 },
    #[error("log format generation {found} is newer than this build supports ({supported})")]
    FormatTooNew { found: u32, supported: u32 },
    #[error("bundled sqlite {found} is older than required {required}")]
    SqliteTooOld { found: String, required: String },
    #[error("event log '{0}' is locked by another writer")]
    Locked(String),
    #[error("append failed: {0}")]
    Write(String),
    #[error("log writer has stopped")]
    WriterStopped,
}

pub type Result<T> = std::result::Result<T, KernelError>;
```

`barkcli-kernel/src/lib.rs`:

```rust
//! barkcli-kernel — the substrate the management layer and native runtime run on.
//!
//! The append-only event log is the only state (spec §3.1). Projections, live
//! streams and crash recovery are all derived from it.

pub mod error;

pub use error::{KernelError, Result};
```

- [ ] **Step 3: Build and test the unchanged workspace**

Run: `cargo build --workspace && cargo test --workspace`
Expected: PASS, same test count as before (768).

- [ ] **Step 4: Upgrade rusqlite and pin the SQLite floor** — write the failing test first. Append to `barkcli-kernel/src/lib.rs`:

```rust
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
```
Run: `cargo test -p barkcli-kernel bundled_sqlite_meets_floor` — Expected: FAIL (0.32 bundles 3.46).

Find the newest rusqlite: `cargo search rusqlite --limit 1`. Set it in `[workspace.dependencies]` (research saw 0.43.0 on 2026-12-03), then:

Run: `cargo build --workspace 2>&1 | grep -E "^error" | sort | uniq -c`
Fix each compile error in `barkcli-core`, `barkcli-claims`, `barkcli-graph` (consult the rusqlite CHANGELOG for that release for renamed APIs). Do not change behavior.

Run: `cargo test -p barkcli-kernel bundled_sqlite_meets_floor && cargo test --workspace`
Expected: PASS. If the newest rusqlite still bundles < 3.54, stop and report to the user (spec risk), do not lower the floor silently.

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml Cargo.lock barkcli-kernel barkcli-core/Cargo.toml barkcli-claims/Cargo.toml barkcli-graph/Cargo.toml barkcli-core/src barkcli-claims/src barkcli-graph/src
git commit -m "feat(kernel): scaffold barkcli-kernel and upgrade workspace rusqlite (sqlite >= 3.54)

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 2: Event model

**Files:**
- Create: `barkcli-kernel/src/event.rs`
- Modify: `barkcli-kernel/src/lib.rs`

**Interfaces:**
- Produces: `type SessionId = String; type Seq = u64;` `const CORE_EVENT_VERSION: u32 = 1;` `struct Event { session_id, seq, ts_ms: i64, kind: String, ver: u32, ignorable: bool, payload: serde_json::Value }`; `struct NewEvent { kind, ver, ignorable, payload }` with `NewEvent::plugin(plugin, name, ver, payload)`; enums `CancelCause { User, Parent, Hook{reason}, Budget, Disposed }`, `TurnEndReason { Completed, Aborted{cause}, Blocked, Error{message}, MaxTokens, Budget, Interrupted }`, `ToolStatus { Ok, Error, AbortedBeforeDispatch, Aborted, Interrupted }` (+ `ToolStatus::as_str()`), `Usage { input_uncached, input_cached, output }`; `enum CoreEvent { SessionStart{cwd,profile}, TurnStart{turn}, TurnEnd{turn,reason}, StepStart{turn,step}, StepEnd{turn,step}, UserMessage{text}, AssistantAttempt{turn,step,request_id,text,usage}, ToolCall{call_id,name,arguments}, ToolResult{call_id,content,is_error,status} }` with `to_new(&self) -> Result<NewEvent>` and `decode(&Event) -> Result<Option<CoreEvent>>`.

- [ ] **Step 1: Write the failing tests** — `barkcli-kernel/src/event.rs` (tests at the bottom; implementation goes above them in Step 3):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn logged(ne: NewEvent, seq: Seq) -> Event {
        Event { session_id: "s".into(), seq, ts_ms: 0, kind: ne.kind, ver: ne.ver, ignorable: ne.ignorable, payload: ne.payload }
    }

    #[test]
    fn core_event_round_trips_through_new_event() {
        let ev = CoreEvent::TurnEnd { turn: 3, reason: TurnEndReason::Aborted { cause: CancelCause::Hook { reason: "deny".into() } } };
        let ne = ev.to_new().unwrap();
        assert_eq!(ne.kind, "turn/end");
        assert_eq!(ne.ver, CORE_EVENT_VERSION);
        assert!(!ne.ignorable);
        assert_eq!(CoreEvent::decode(&logged(ne, 1)).unwrap(), Some(ev));
    }

    #[test]
    fn unknown_non_ignorable_kind_is_refused() {
        let ev = Event { session_id: "s".into(), seq: 1, ts_ms: 0, kind: "future/thing".into(), ver: 1, ignorable: false, payload: serde_json::json!({}) };
        assert!(matches!(CoreEvent::decode(&ev), Err(KernelError::UnknownKind { .. })));
    }

    #[test]
    fn plugin_events_are_ignorable() {
        let ne = NewEvent::plugin("memory", "note", 2, serde_json::json!({"x": 1}));
        assert_eq!(ne.kind, "plugin:memory/note");
        assert!(ne.ignorable);
        assert_eq!(CoreEvent::decode(&logged(ne, 1)).unwrap(), None);
    }

    #[test]
    fn newer_core_version_is_refused_unless_ignorable() {
        let mut ne = CoreEvent::TurnStart { turn: 1 }.to_new().unwrap();
        ne.ver = CORE_EVENT_VERSION + 1;
        assert!(matches!(CoreEvent::decode(&logged(ne.clone(), 1)), Err(KernelError::UnknownKind { .. })));
        ne.ignorable = true;
        assert_eq!(CoreEvent::decode(&logged(ne, 1)).unwrap(), None);
    }

    #[test]
    fn tool_status_strings_are_stable() {
        assert_eq!(ToolStatus::AbortedBeforeDispatch.as_str(), "aborted_before_dispatch");
        assert_eq!(serde_json::to_value(ToolStatus::Interrupted).unwrap(), "interrupted");
    }
}
```

Add `pub mod event;` to `lib.rs`.

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel event` — Expected: compile errors (types missing).

- [ ] **Step 3: Implement** — top of `barkcli-kernel/src/event.rs`:

```rust
//! Kernel event model. Kinds are versioned; unknown kinds are refused unless
//! ignorable (spec §3.1, evidence K6). Stream deltas are never events (K4).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{KernelError, Result};

pub type SessionId = String;
pub type Seq = u64;

/// Highest core event version this build understands.
pub const CORE_EVENT_VERSION: u32 = 1;
pub const PLUGIN_PREFIX: &str = "plugin:";

/// A durable event as stored in the log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub session_id: SessionId,
    pub seq: Seq,
    pub ts_ms: i64,
    pub kind: String,
    pub ver: u32,
    pub ignorable: bool,
    pub payload: Value,
}

/// An event before the log assigns `session_id`, `seq` and `ts_ms`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewEvent {
    pub kind: String,
    pub ver: u32,
    pub ignorable: bool,
    pub payload: Value,
}

impl NewEvent {
    /// Plugin-private event: namespaced and always ignorable by other readers.
    pub fn plugin(plugin: &str, name: &str, ver: u32, payload: Value) -> Self {
        Self { kind: format!("{PLUGIN_PREFIX}{plugin}/{name}"), ver, ignorable: true, payload }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CancelCause {
    User,
    Parent,
    Hook { reason: String },
    Budget,
    Disposed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TurnEndReason {
    Completed,
    Aborted { cause: CancelCause },
    Blocked,
    Error { message: String },
    MaxTokens,
    Budget,
    /// Only synthesized by crash recovery.
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Ok,
    Error,
    AbortedBeforeDispatch,
    Aborted,
    /// Only synthesized by crash recovery.
    Interrupted,
}

impl ToolStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ToolStatus::Ok => "ok",
            ToolStatus::Error => "error",
            ToolStatus::AbortedBeforeDispatch => "aborted_before_dispatch",
            ToolStatus::Aborted => "aborted",
            ToolStatus::Interrupted => "interrupted",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_uncached: u64,
    pub input_cached: u64,
    pub output: u64,
}

/// Core event kinds every reader understands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "payload")]
pub enum CoreEvent {
    #[serde(rename = "session/start")]
    SessionStart { cwd: String, profile: String },
    #[serde(rename = "turn/start")]
    TurnStart { turn: u32 },
    #[serde(rename = "turn/end")]
    TurnEnd { turn: u32, reason: TurnEndReason },
    #[serde(rename = "step/start")]
    StepStart { turn: u32, step: u32 },
    #[serde(rename = "step/end")]
    StepEnd { turn: u32, step: u32 },
    #[serde(rename = "user/message")]
    UserMessage { text: String },
    #[serde(rename = "assistant/attempt")]
    AssistantAttempt { turn: u32, step: u32, request_id: Option<String>, text: String, usage: Option<Usage> },
    #[serde(rename = "tool/call")]
    ToolCall { call_id: String, name: String, arguments: String },
    #[serde(rename = "tool/result")]
    ToolResult { call_id: String, content: String, is_error: bool, status: ToolStatus },
}

pub const CORE_KINDS: &[&str] = &[
    "session/start", "turn/start", "turn/end", "step/start", "step/end",
    "user/message", "assistant/attempt", "tool/call", "tool/result",
];

impl CoreEvent {
    pub fn to_new(&self) -> Result<NewEvent> {
        let v = serde_json::to_value(self)?;
        let kind = v.get("kind").and_then(Value::as_str).unwrap_or_default().to_string();
        let payload = v.get("payload").cloned().unwrap_or(Value::Null);
        Ok(NewEvent { kind, ver: CORE_EVENT_VERSION, ignorable: false, payload })
    }

    /// Decode a logged event. `Ok(None)` means an ignorable event this build does not model.
    pub fn decode(ev: &Event) -> Result<Option<CoreEvent>> {
        let known = CORE_KINDS.contains(&ev.kind.as_str());
        if !known || ev.ver > CORE_EVENT_VERSION {
            if ev.ignorable {
                return Ok(None);
            }
            return Err(KernelError::UnknownKind { kind: ev.kind.clone(), ver: ev.ver });
        }
        let v = serde_json::json!({ "kind": ev.kind, "payload": ev.payload });
        Ok(Some(serde_json::from_value(v)?))
    }
}
```

In `lib.rs` add the re-export:
```rust
pub use event::{CancelCause, CoreEvent, Event, NewEvent, Seq, SessionId, ToolStatus, TurnEndReason, Usage};
```

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel event` — Expected: 5 PASS.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): versioned event model with core kinds and plugin namespace

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 3: EventLog storage (open, lock, generation, append, read, barrier)

**Files:**
- Create: `barkcli-kernel/src/log.rs`, `barkcli-kernel/src/projection.rs` (trait only)
- Create: `barkcli-kernel/tests/log.rs`
- Modify: `barkcli-kernel/src/lib.rs`

**Interfaces:**
- Consumes: Task 2 types.
- Produces:
  - `trait Projection: Send { fn name(&self) -> &'static str; fn init(&mut self, tx: &rusqlite::Transaction<'_>) -> Result<()>; fn reset(&mut self, tx: &rusqlite::Transaction<'_>) -> Result<()>; fn apply(&mut self, tx: &rusqlite::Transaction<'_>, ev: &Event) -> Result<()>; }`
  - `const FORMAT_GENERATION: u32 = 1; const MIN_SQLITE_VERSION: i32 = 3_054_000; fn check_sqlite_version() -> Result<()>`
  - `EventLog::open(&Path) -> Result<EventLog>` (writer; takes lock), `EventLog::open_read_only(&Path) -> Result<EventLog>`, `append_batch(&mut self, batch: &[(SessionId, Vec<NewEvent>)], projections: &mut [Box<dyn Projection>]) -> Result<Vec<Vec<Event>>>`, `init_projections(&mut self, &mut [Box<dyn Projection>]) -> Result<()>`, `read(&self, session: &str, after: Seq, limit: usize) -> Result<Vec<Event>>`, `last_seq(&self, session: &str) -> Result<Seq>`, `sessions(&self) -> Result<Vec<SessionId>>`, `barrier(&self) -> Result<()>`, `connection(&self) -> &rusqlite::Connection`, `path(&self) -> &Path`.

- [ ] **Step 1: Write the failing tests** — `barkcli-kernel/tests/log.rs`:

```rust
use barkcli_kernel::event::{CoreEvent, NewEvent};
use barkcli_kernel::log::{EventLog, FORMAT_GENERATION};
use barkcli_kernel::KernelError;

fn msg(t: &str) -> NewEvent {
    CoreEvent::UserMessage { text: t.into() }.to_new().unwrap()
}

#[test]
fn append_assigns_contiguous_per_session_seqs_and_persists() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("events.sqlite");
    {
        let mut log = EventLog::open(&db).unwrap();
        let out = log
            .append_batch(&[("a".into(), vec![msg("1"), msg("2")]), ("b".into(), vec![msg("x")]), ("a".into(), vec![msg("3")])], &mut [])
            .unwrap();
        assert_eq!(out[0].iter().map(|e| e.seq).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(out[1][0].seq, 1);
        assert_eq!(out[2][0].seq, 3);
    }
    let log = EventLog::open_read_only(&db).unwrap();
    let a = log.read("a", 0, usize::MAX).unwrap();
    assert_eq!(a.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(log.read("a", 1, 1).unwrap()[0].seq, 2);
    assert_eq!(log.last_seq("a").unwrap(), 3);
    assert_eq!(log.last_seq("missing").unwrap(), 0);
    assert_eq!(log.sessions().unwrap(), vec!["a".to_string(), "b".to_string()]);
}

#[test]
fn second_writer_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("events.sqlite");
    let _first = EventLog::open(&db).unwrap();
    assert!(matches!(EventLog::open(&db), Err(KernelError::Locked(_))));
    // Readers are always allowed.
    EventLog::open_read_only(&db).unwrap();
}

#[test]
fn newer_format_generation_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("events.sqlite");
    {
        let log = EventLog::open(&db).unwrap();
        log.connection()
            .execute("UPDATE meta SET value = ?1 WHERE key = 'format_generation'", [ (FORMAT_GENERATION + 1).to_string() ])
            .unwrap();
    }
    assert!(matches!(EventLog::open(&db), Err(KernelError::FormatTooNew { .. })));
    assert!(matches!(EventLog::open_read_only(&db), Err(KernelError::FormatTooNew { .. })));
}

#[test]
fn wal_mode_and_barrier() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("events.sqlite");
    let mut log = EventLog::open(&db).unwrap();
    let mode: String = log.connection().query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(mode.to_lowercase(), "wal");
    log.append_batch(&[("a".into(), vec![msg("1")])], &mut []).unwrap();
    log.barrier().unwrap();
}

#[test]
fn payload_and_flags_survive_storage() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("events.sqlite");
    let mut log = EventLog::open(&db).unwrap();
    let ne = NewEvent::plugin("memory", "note", 3, serde_json::json!({"k": [1, 2]}));
    log.append_batch(&[("a".into(), vec![ne.clone()])], &mut []).unwrap();
    let ev = &log.read("a", 0, 10).unwrap()[0];
    assert_eq!((ev.kind.as_str(), ev.ver, ev.ignorable), ("plugin:memory/note", 3, true));
    assert_eq!(ev.payload, ne.payload);
    assert!(ev.ts_ms > 0);
}
```

Add `pub mod log; pub mod projection;` to `lib.rs`.

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel --test log` — Expected: compile errors.

- [ ] **Step 3: Implement** `barkcli-kernel/src/projection.rs`:

```rust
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
```

`barkcli-kernel/src/log.rs`:

```rust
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
        lock.try_lock_exclusive()
            .map_err(|_| KernelError::Locked(path.display().to_string()))?;
        let conn = Connection::open(path)?;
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
            let mut next = last_seq_on(&tx, session)? + 1;
            let mut written = Vec::with_capacity(events.len());
            for ne in events {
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
                insert(&tx, &ev)?;
                for p in projections.iter_mut() {
                    p.apply(&tx, &ev)?;
                }
                written.push(ev);
                next += 1;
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

    /// Durability barrier: checkpoint the WAL with a full sync. Call before
    /// gate/merge decisions (spec §3.1).
    pub fn barrier(&self) -> Result<()> {
        self.conn.query_row("PRAGMA wal_checkpoint(FULL)", [], |_| Ok(()))?;
        Ok(())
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

struct RawRow {
    session_id: String,
    seq: i64,
    ts_ms: i64,
    kind: String,
    ver: i64,
    ignorable: bool,
    payload: String,
}

fn raw_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawRow> {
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
    fn into_event(self) -> Result<Event> {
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
```
If `pragma_update_and_check` or `prepare_cached` signatures differ in the upgraded rusqlite, adapt to the equivalent API from its docs — keep semantics.

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel --test log` — Expected: 5 PASS.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): SQLite WAL event log with writer lock, format generation and barrier

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 4: Projections — tool_calls read model, rebuild, replay-determinism property test

**Files:**
- Modify: `barkcli-kernel/src/projection.rs` (add `ToolCallsProjection`)
- Modify: `barkcli-kernel/src/log.rs` (add `rebuild`)
- Create: `barkcli-kernel/tests/projection.rs`

**Interfaces:**
- Produces: `pub struct ToolCallsProjection;` maintaining table `tool_calls(session_id, call_id, name, status, call_seq, result_seq)` (status `pending` until a result arrives, then `ToolStatus::as_str()`); `EventLog::rebuild(&mut self, projections: &mut [Box<dyn Projection>]) -> Result<()>` (reset + replay all events ordered by `session_id, seq`, one transaction).

- [ ] **Step 1: Write the failing tests** — `barkcli-kernel/tests/projection.rs`:

```rust
use barkcli_kernel::event::{CoreEvent, NewEvent, ToolStatus};
use barkcli_kernel::log::EventLog;
use barkcli_kernel::projection::{Projection, ToolCallsProjection};
use proptest::prelude::*;

type Row = (String, String, String, String, i64, Option<i64>);

fn snapshot(log: &EventLog) -> Vec<Row> {
    let mut stmt = log
        .connection()
        .prepare("SELECT session_id, call_id, name, status, call_seq, result_seq FROM tool_calls ORDER BY session_id, call_id")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn projections() -> Vec<Box<dyn Projection>> {
    vec![Box::new(ToolCallsProjection)]
}

#[test]
fn tool_call_then_result_updates_status() {
    let dir = tempfile::tempdir().unwrap();
    let mut log = EventLog::open(&dir.path().join("e.sqlite")).unwrap();
    let mut p = projections();
    log.init_projections(&mut p).unwrap();
    let call = CoreEvent::ToolCall { call_id: "c1".into(), name: "bash".into(), arguments: "{}".into() }.to_new().unwrap();
    log.append_batch(&[("s".into(), vec![call])], &mut p).unwrap();
    assert_eq!(snapshot(&log)[0].3, "pending");
    let res = CoreEvent::ToolResult { call_id: "c1".into(), content: "ok".into(), is_error: false, status: ToolStatus::Ok }.to_new().unwrap();
    log.append_batch(&[("s".into(), vec![res])], &mut p).unwrap();
    let rows = snapshot(&log);
    assert_eq!((rows[0].3.as_str(), rows[0].4, rows[0].5), ("ok", 1, Some(2)));
}

#[derive(Debug, Clone)]
enum Op {
    Call(u8),
    Result(u8, u8),
    Msg,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0u8..6).prop_map(Op::Call),
        (0u8..6, 0u8..5).prop_map(|(c, s)| Op::Result(c, s)),
        Just(Op::Msg),
    ]
}

fn to_new(op: &Op) -> NewEvent {
    const STATUSES: [ToolStatus; 5] = [ToolStatus::Ok, ToolStatus::Error, ToolStatus::AbortedBeforeDispatch, ToolStatus::Aborted, ToolStatus::Interrupted];
    match op {
        Op::Call(c) => CoreEvent::ToolCall { call_id: format!("c{c}"), name: "t".into(), arguments: "{}".into() },
        Op::Result(c, s) => CoreEvent::ToolResult { call_id: format!("c{c}"), content: String::new(), is_error: false, status: STATUSES[*s as usize] },
        Op::Msg => CoreEvent::UserMessage { text: "m".into() },
    }
    .to_new()
    .unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn incremental_projection_equals_rebuild(
        ops in prop::collection::vec((prop::bool::ANY, op()), 1..80),
        chunk in 1usize..10,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let mut log = EventLog::open(&dir.path().join("e.sqlite")).unwrap();
        let mut p = projections();
        log.init_projections(&mut p).unwrap();
        for group in ops.chunks(chunk) {
            let batch: Vec<(String, Vec<NewEvent>)> = group
                .iter()
                .map(|(second, op)| (if *second { "s2" } else { "s1" }.to_string(), vec![to_new(op)]))
                .collect();
            log.append_batch(&batch, &mut p).unwrap();
        }
        let incremental = snapshot(&log);
        log.rebuild(&mut p).unwrap();
        prop_assert_eq!(incremental, snapshot(&log));
    }
}
```

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel --test projection` — Expected: compile errors (`ToolCallsProjection`, `rebuild`).

- [ ] **Step 3: Implement** — append to `projection.rs`:

```rust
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
```

Append to `impl EventLog` in `log.rs`:

```rust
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
```

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel --test projection` — Expected: 2 PASS (property test 64 cases).

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): transactional projections with replay-determinism property test

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 5: Crash recovery — closers + kill -9 test

**Files:**
- Create: `barkcli-kernel/src/recover.rs`
- Modify: `barkcli-kernel/src/log.rs` (add `recover_session`), `barkcli-kernel/src/lib.rs`
- Create: `barkcli-kernel/tests/crash.rs`

**Interfaces:**
- Produces: `recover::closers(events: &[Event]) -> Result<Vec<NewEvent>>` — for each `tool/call` without a `tool/result` (in call order) a `tool/result{is_error:true, status:Interrupted}`, then `step/end` for an open step, then `turn/end{reason:Interrupted}` for an open turn; empty when nothing is open. `EventLog::recover_session(&mut self, session: &str, projections: &mut [Box<dyn Projection>]) -> Result<Vec<Event>>` appends them (idempotent: a second call appends nothing).

- [ ] **Step 1: Write unit tests** — bottom of `barkcli-kernel/src/recover.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{CoreEvent, TurnEndReason};

    fn ev(seq: u64, c: CoreEvent) -> Event {
        let ne = c.to_new().unwrap();
        Event { session_id: "s".into(), seq, ts_ms: 0, kind: ne.kind, ver: ne.ver, ignorable: ne.ignorable, payload: ne.payload }
    }

    #[test]
    fn closes_open_tool_step_and_turn_in_order() {
        let events = vec![
            ev(1, CoreEvent::TurnStart { turn: 1 }),
            ev(2, CoreEvent::StepStart { turn: 1, step: 1 }),
            ev(3, CoreEvent::ToolCall { call_id: "a".into(), name: "bash".into(), arguments: "{}".into() }),
            ev(4, CoreEvent::ToolCall { call_id: "b".into(), name: "read".into(), arguments: "{}".into() }),
            ev(5, CoreEvent::ToolResult { call_id: "a".into(), content: "x".into(), is_error: false, status: ToolStatus::Ok }),
        ];
        let out = closers(&events).unwrap();
        let kinds: Vec<&str> = out.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["tool/result", "step/end", "turn/end"]);
        assert_eq!(out[0].payload["call_id"], "b");
        assert_eq!(out[0].payload["status"], "interrupted");
        assert_eq!(out[0].payload["is_error"], true);
        assert_eq!(out[2].payload["reason"], serde_json::to_value(TurnEndReason::Interrupted).unwrap());
    }

    #[test]
    fn nothing_open_means_no_closers() {
        let events = vec![
            ev(1, CoreEvent::TurnStart { turn: 1 }),
            ev(2, CoreEvent::TurnEnd { turn: 1, reason: TurnEndReason::Completed }),
        ];
        assert!(closers(&events).unwrap().is_empty());
    }
}
```

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel recover` — Expected: compile error.

- [ ] **Step 3: Implement** — top of `recover.rs`:

```rust
//! Crash repair. Storage never repairs; the resuming owner appends closers
//! (spec §3.1, evidence K5, K8). Orphaned tool calls are never re-run.

use crate::error::Result;
use crate::event::{CoreEvent, Event, NewEvent, ToolStatus, TurnEndReason};

pub const INTERRUPTED_TOOL_MESSAGE: &str =
    "interrupted: the process ended before this tool finished; it was not re-run";

pub fn closers(events: &[Event]) -> Result<Vec<NewEvent>> {
    let mut open_turn: Option<u32> = None;
    let mut open_step: Option<(u32, u32)> = None;
    let mut pending: Vec<String> = Vec::new();
    for ev in events {
        match CoreEvent::decode(ev)? {
            Some(CoreEvent::TurnStart { turn }) => open_turn = Some(turn),
            Some(CoreEvent::TurnEnd { .. }) => {
                open_turn = None;
                open_step = None;
            }
            Some(CoreEvent::StepStart { turn, step }) => open_step = Some((turn, step)),
            Some(CoreEvent::StepEnd { .. }) => open_step = None,
            Some(CoreEvent::ToolCall { call_id, .. }) => pending.push(call_id),
            Some(CoreEvent::ToolResult { call_id, .. }) => pending.retain(|c| c != &call_id),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for call_id in pending {
        out.push(
            CoreEvent::ToolResult {
                call_id,
                content: INTERRUPTED_TOOL_MESSAGE.into(),
                is_error: true,
                status: ToolStatus::Interrupted,
            }
            .to_new()?,
        );
    }
    if let Some((turn, step)) = open_step {
        out.push(CoreEvent::StepEnd { turn, step }.to_new()?);
    }
    if let Some(turn) = open_turn {
        out.push(CoreEvent::TurnEnd { turn, reason: TurnEndReason::Interrupted }.to_new()?);
    }
    Ok(out)
}
```

Add `pub mod recover;` to `lib.rs`. Append to `impl EventLog`:

```rust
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
```

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel recover` — Expected: 2 PASS.

- [ ] **Step 5: Write the kill -9 integration test** — `barkcli-kernel/tests/crash.rs`:

```rust
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use barkcli_kernel::event::CoreEvent;
use barkcli_kernel::log::EventLog;

const CHILD_ENV: &str = "BARKCLI_KERNEL_CRASH_CHILD_DB";

/// Child half: only acts when spawned by `kill_mid_write_then_recover`.
#[test]
fn crash_child_entry() {
    let Ok(db) = std::env::var(CHILD_ENV) else { return };
    let mut log = EventLog::open(Path::new(&db)).unwrap();
    let opening = vec![
        CoreEvent::TurnStart { turn: 1 }.to_new().unwrap(),
        CoreEvent::StepStart { turn: 1, step: 1 }.to_new().unwrap(),
        CoreEvent::ToolCall { call_id: "c1".into(), name: "bash".into(), arguments: "{}".into() }.to_new().unwrap(),
    ];
    log.append_batch(&[("s1".into(), opening)], &mut []).unwrap();
    println!("READY");
    std::io::stdout().flush().unwrap();
    loop {
        let m = CoreEvent::UserMessage { text: "x".repeat(512) }.to_new().unwrap();
        log.append_batch(&[("s1".into(), vec![m])], &mut []).unwrap();
    }
}

#[test]
fn kill_mid_write_then_recover() {
    if std::env::var(CHILD_ENV).is_ok() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("events.sqlite");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["crash_child_entry", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD_ENV, &db)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).unwrap() > 0, "child exited before READY");
        if line.contains("READY") {
            break;
        }
    }
    std::thread::sleep(Duration::from_millis(300));
    child.kill().unwrap(); // SIGKILL on Unix
    child.wait().unwrap();

    let mut log = EventLog::open(&db).unwrap(); // OS released the dead child's lock
    let integrity: String = log.connection().query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    assert_eq!(integrity, "ok");
    let events = log.read("s1", 0, usize::MAX).unwrap();
    assert!(events.len() > 3, "child should have appended messages before the kill");
    for (i, e) in events.iter().enumerate() {
        assert_eq!(e.seq, i as u64 + 1, "seqs must be contiguous after a crash");
    }
    let closed = log.recover_session("s1", &mut []).unwrap();
    let kinds: Vec<&str> = closed.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["tool/result", "step/end", "turn/end"]);
    assert!(log.recover_session("s1", &mut []).unwrap().is_empty(), "recovery must be idempotent");
}
```

- [ ] **Step 6: Run** `cargo test -p barkcli-kernel --test crash` — Expected: 2 PASS. Run it 5 times (`for i in 1 2 3 4 5; do cargo test -q -p barkcli-kernel --test crash || break; done`) to confirm it is not flaky.

- [ ] **Step 7: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): crash recovery closers with kill -9 integration test

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 6: Bus — per-subscriber bounded fan-out, never blocks

**Files:**
- Create: `barkcli-kernel/src/bus.rs`
- Modify: `barkcli-kernel/src/lib.rs`

**Interfaces:**
- Produces: `#[derive(Clone)] pub struct Bus`; `Bus::new(capacity: usize) -> Bus` (capacity clamped to ≥ 1); `Bus::subscribe(&self, session: Option<SessionId>) -> Subscription`; `Bus::publish(&self, events: &[Event]) -> usize` (returns number of evicted subscribers; never awaits); `Bus::subscriber_count(&self) -> usize`; `Subscription { pub id: u64 }` with `async fn recv(&mut self) -> Option<Arc<Event>>` (`None` = evicted or bus gone) and `fn try_recv(&mut self) -> Option<Arc<Event>>`.

- [ ] **Step 1: Write the failing tests** — bottom of `bus.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn ev(session: &str, seq: u64) -> Event {
        Event { session_id: session.into(), seq, ts_ms: 0, kind: "user/message".into(), ver: 1, ignorable: false, payload: serde_json::json!({"text": "x"}) }
    }

    #[tokio::test]
    async fn filters_by_session() {
        let bus = Bus::new(8);
        let mut a = bus.subscribe(Some("a".into()));
        let mut all = bus.subscribe(None);
        bus.publish(&[ev("b", 1), ev("a", 1)]);
        assert_eq!(a.recv().await.unwrap().session_id, "a");
        assert!(a.try_recv().is_none());
        assert_eq!(all.recv().await.unwrap().session_id, "b");
        assert_eq!(all.recv().await.unwrap().session_id, "a");
    }

    #[tokio::test]
    async fn slow_subscriber_is_evicted_and_publisher_never_blocks() {
        let bus = Bus::new(2);
        let mut slow = bus.subscribe(None);
        let mut fast = bus.subscribe(None);
        let mut evicted = 0;
        for seq in 1..=5 {
            evicted += bus.publish(&[ev("s", seq)]); // synchronous: cannot block
            assert_eq!(fast.recv().await.unwrap().seq, seq);
        }
        assert_eq!(evicted, 1);
        assert_eq!(bus.subscriber_count(), 1);
        // The evicted stream drains what it had, then ends.
        assert_eq!(slow.recv().await.unwrap().seq, 1);
        assert_eq!(slow.recv().await.unwrap().seq, 2);
        assert!(slow.recv().await.is_none());
    }

    #[test]
    fn zero_capacity_is_clamped() {
        let bus = Bus::new(0);
        let _s = bus.subscribe(None);
        assert_eq!(bus.publish(&[ev("s", 1)]), 0);
    }
}
```

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel bus` — Expected: compile error.

- [ ] **Step 3: Implement** — top of `bus.rs`:

```rust
//! Live fan-out. Encode once, one bounded queue per subscriber; a subscriber
//! that falls behind is evicted and resumes from the log. The publisher never
//! blocks (spec §3.2, evidence K17).

use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::mpsc;

use crate::event::{Event, SessionId};

struct Sub {
    id: u64,
    session: Option<SessionId>,
    tx: mpsc::Sender<Arc<Event>>,
}

struct Inner {
    next_id: u64,
    subs: Vec<Sub>,
}

#[derive(Clone)]
pub struct Bus {
    inner: Arc<Mutex<Inner>>,
    capacity: usize,
}

pub struct Subscription {
    pub id: u64,
    rx: mpsc::Receiver<Arc<Event>>,
}

impl Subscription {
    /// `None` means this subscription was evicted (or the bus is gone):
    /// resubscribe and catch up from the log.
    pub async fn recv(&mut self) -> Option<Arc<Event>> {
        self.rx.recv().await
    }

    pub fn try_recv(&mut self) -> Option<Arc<Event>> {
        self.rx.try_recv().ok()
    }
}

impl Bus {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner { next_id: 1, subs: Vec::new() })),
            capacity: capacity.max(1),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub fn subscribe(&self, session: Option<SessionId>) -> Subscription {
        let (tx, rx) = mpsc::channel(self.capacity);
        let mut inner = self.lock();
        let id = inner.next_id;
        inner.next_id += 1;
        inner.subs.push(Sub { id, session, tx });
        Subscription { id, rx }
    }

    /// Deliver events to matching subscribers. Never awaits; returns how many
    /// subscribers were evicted because their queue was full or closed.
    pub fn publish(&self, events: &[Event]) -> usize {
        let arcs: Vec<Arc<Event>> = events.iter().cloned().map(Arc::new).collect();
        let mut inner = self.lock();
        let before = inner.subs.len();
        inner.subs.retain(|sub| {
            for ev in &arcs {
                if let Some(s) = &sub.session {
                    if s != &ev.session_id {
                        continue;
                    }
                }
                if sub.tx.try_send(Arc::clone(ev)).is_err() {
                    return false;
                }
            }
            true
        });
        before - inner.subs.len()
    }

    pub fn subscriber_count(&self) -> usize {
        self.lock().subs.len()
    }
}
```
The `id` field on `Sub` is kept for diagnostics; if clippy flags it as unused, add `#[allow(dead_code)]` with a comment rather than removing `Subscription.id`.

Add `pub mod bus;` to `lib.rs`.

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel bus` — Expected: 3 PASS.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): never-blocking bus with per-subscriber bounded queues and eviction

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 7: LogWriter actor — group commit, publish after commit, per-caller error isolation

**Files:**
- Create: `barkcli-kernel/src/writer.rs`
- Modify: `barkcli-kernel/src/lib.rs`
- Create: `barkcli-kernel/tests/writer.rs`

**Interfaces:**
- Consumes: `EventLog`, `Projection`, `Bus`.
- Produces: `pub const MAX_BATCH: usize = 256;` `#[derive(Clone)] pub struct LogWriter`; `LogWriter::spawn(log: EventLog, projections: Vec<Box<dyn Projection>>, bus: Bus) -> Result<(LogWriter, std::thread::JoinHandle<()>)>` (initializes projections; thread named `barkcli-log-writer`; exits when every `LogWriter` clone is dropped); `async fn append(&self, session: impl Into<SessionId>, events: Vec<NewEvent>) -> Result<Vec<Event>>`; `async fn barrier(&self) -> Result<()>`; `fn commits(&self) -> u64`.

- [ ] **Step 1: Write the failing tests.** Unit test for batching, bottom of `writer.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_collects_up_to_max_batch() {
        let (tx, mut rx) = mpsc::channel::<Cmd>(1024);
        for _ in 0..300 {
            let (reply, _rx) = oneshot::channel();
            tx.try_send(Cmd::Barrier { reply }).unwrap();
        }
        let first = rx.try_recv().unwrap();
        assert_eq!(drain(&mut rx, first).len(), MAX_BATCH);
        let first = rx.try_recv().unwrap();
        assert_eq!(drain(&mut rx, first).len(), 300 - MAX_BATCH);
    }
}
```

`barkcli-kernel/tests/writer.rs`:

```rust
use barkcli_kernel::bus::Bus;
use barkcli_kernel::event::{CoreEvent, NewEvent};
use barkcli_kernel::log::EventLog;
use barkcli_kernel::projection::{Projection, ToolCallsProjection};
use barkcli_kernel::writer::LogWriter;

fn msg(t: String) -> NewEvent {
    CoreEvent::UserMessage { text: t }.to_new().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_appends_get_contiguous_seqs() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("e.sqlite");
    let (w, handle) = LogWriter::spawn(EventLog::open(&db).unwrap(), vec![], Bus::new(16)).unwrap();
    let mut tasks = Vec::new();
    for t in 0..50 {
        let w = w.clone();
        tasks.push(tokio::spawn(async move {
            for i in 0..20 {
                w.append("s1", vec![msg(format!("{t}-{i}"))]).await.unwrap();
            }
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    assert!(w.commits() >= 1 && w.commits() <= 1000);
    drop(w);
    handle.join().unwrap();
    let log = EventLog::open_read_only(&db).unwrap();
    let evs = log.read("s1", 0, usize::MAX).unwrap();
    assert_eq!(evs.len(), 1000);
    for (i, e) in evs.iter().enumerate() {
        assert_eq!(e.seq, i as u64 + 1);
    }
}

#[tokio::test]
async fn publishes_only_after_commit() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("e.sqlite");
    let bus = Bus::new(16);
    let mut sub = bus.subscribe(Some("s1".into()));
    let (w, _h) = LogWriter::spawn(EventLog::open(&db).unwrap(), vec![], bus).unwrap();
    let written = w.append("s1", vec![msg("hi".into())]).await.unwrap();
    let live = sub.recv().await.unwrap();
    assert_eq!(live.seq, written[0].seq);
    let stored = EventLog::open_read_only(&db).unwrap().read("s1", 0, 10).unwrap();
    assert_eq!(stored[0].seq, live.seq, "a published event must already be durable in the log");
}

#[tokio::test]
async fn invalid_append_fails_alone() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("e.sqlite");
    let projections: Vec<Box<dyn Projection>> = vec![Box::new(ToolCallsProjection)];
    let (w, _h) = LogWriter::spawn(EventLog::open(&db).unwrap(), projections, Bus::new(16)).unwrap();
    let bogus = NewEvent { kind: "bogus/kind".into(), ver: 1, ignorable: false, payload: serde_json::json!({}) };
    let (bad, good) = tokio::join!(w.append("s1", vec![bogus]), w.append("s1", vec![msg("ok".into())]));
    assert!(bad.is_err(), "unknown non-ignorable kind must be rejected");
    assert_eq!(good.unwrap()[0].seq, 1, "the valid caller commits and the rejected one consumes no seq");
    w.barrier().await.unwrap();
}
```

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel --test writer && cargo test -p barkcli-kernel writer` — Expected: compile errors.

- [ ] **Step 3: Implement** — top of `writer.rs`:

```rust
//! Single writer actor per database: group commit, then publish (spec §3.1–§3.2).
//! Runs on a dedicated OS thread because SQLite calls block.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use tokio::sync::{mpsc, oneshot};

use crate::bus::Bus;
use crate::error::{KernelError, Result};
use crate::event::{Event, NewEvent, SessionId};
use crate::log::EventLog;
use crate::projection::Projection;

pub const MAX_BATCH: usize = 256;
const QUEUE_CAPACITY: usize = 1024;

enum Cmd {
    Append {
        session: SessionId,
        events: Vec<NewEvent>,
        reply: oneshot::Sender<Result<Vec<Event>>>,
    },
    Barrier {
        reply: oneshot::Sender<Result<()>>,
    },
}

fn drain(rx: &mut mpsc::Receiver<Cmd>, first: Cmd) -> Vec<Cmd> {
    let mut cmds = vec![first];
    while cmds.len() < MAX_BATCH {
        match rx.try_recv() {
            Ok(c) => cmds.push(c),
            Err(_) => break,
        }
    }
    cmds
}

#[derive(Clone)]
pub struct LogWriter {
    tx: mpsc::Sender<Cmd>,
    commits: Arc<AtomicU64>,
}

impl LogWriter {
    pub fn spawn(
        mut log: EventLog,
        mut projections: Vec<Box<dyn Projection>>,
        bus: Bus,
    ) -> Result<(LogWriter, JoinHandle<()>)> {
        log.init_projections(&mut projections)?;
        let (tx, mut rx) = mpsc::channel::<Cmd>(QUEUE_CAPACITY);
        let commits = Arc::new(AtomicU64::new(0));
        let commits_thread = Arc::clone(&commits);
        let handle = std::thread::Builder::new()
            .name("barkcli-log-writer".into())
            .spawn(move || {
                while let Some(first) = rx.blocking_recv() {
                    let mut batch: Vec<(SessionId, Vec<NewEvent>)> = Vec::new();
                    let mut replies: Vec<oneshot::Sender<Result<Vec<Event>>>> = Vec::new();
                    let mut barriers: Vec<oneshot::Sender<Result<()>>> = Vec::new();
                    for cmd in drain(&mut rx, first) {
                        match cmd {
                            Cmd::Append { session, events, reply } => {
                                batch.push((session, events));
                                replies.push(reply);
                            }
                            Cmd::Barrier { reply } => barriers.push(reply),
                        }
                    }
                    if !batch.is_empty() {
                        commit_group(&mut log, &mut projections, &bus, &commits_thread, &batch, replies);
                    }
                    for reply in barriers {
                        let _ = reply.send(log.barrier());
                    }
                }
            })?;
        Ok((LogWriter { tx, commits }, handle))
    }

    pub async fn append(&self, session: impl Into<SessionId>, events: Vec<NewEvent>) -> Result<Vec<Event>> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Cmd::Append { session: session.into(), events, reply })
            .await
            .map_err(|_| KernelError::WriterStopped)?;
        rx.await.map_err(|_| KernelError::WriterStopped)?
    }

    pub async fn barrier(&self) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Cmd::Barrier { reply })
            .await
            .map_err(|_| KernelError::WriterStopped)?;
        rx.await.map_err(|_| KernelError::WriterStopped)?
    }

    pub fn commits(&self) -> u64 {
        self.commits.load(Ordering::Relaxed)
    }
}

/// Commit the whole group in one transaction; if that fails, retry each
/// append alone so one bad caller cannot fail the others.
fn commit_group(
    log: &mut EventLog,
    projections: &mut [Box<dyn Projection>],
    bus: &Bus,
    commits: &AtomicU64,
    batch: &[(SessionId, Vec<NewEvent>)],
    replies: Vec<oneshot::Sender<Result<Vec<Event>>>>,
) {
    match log.append_batch(batch, projections) {
        Ok(written) => {
            commits.fetch_add(1, Ordering::Relaxed);
            for events in &written {
                bus.publish(events);
            }
            for (reply, events) in replies.into_iter().zip(written) {
                let _ = reply.send(Ok(events));
            }
        }
        Err(_) => {
            for (item, reply) in batch.iter().zip(replies) {
                let result = log.append_batch(std::slice::from_ref(item), projections).map(|mut w| {
                    commits.fetch_add(1, Ordering::Relaxed);
                    let events = w.pop().unwrap_or_default();
                    bus.publish(&events);
                    events
                });
                let _ = reply.send(result.map_err(|e| KernelError::Write(e.to_string())));
            }
        }
    }
}
```

Note on `invalid_append_fails_alone`: if both appends land in one group, the group transaction fails and is retried per caller; if they land in separate groups, each is independent. Both paths satisfy the test.

Add `pub mod writer;` to `lib.rs`.

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel --test writer && cargo test -p barkcli-kernel writer` — Expected: 4 PASS.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): group-committing log writer actor with publish-after-commit

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 8: SessionStream — gap-free catch-up and resume after eviction

**Files:**
- Create: `barkcli-kernel/src/stream.rs`
- Modify: `barkcli-kernel/src/lib.rs`
- Create: `barkcli-kernel/tests/stream.rs`

**Interfaces:**
- Consumes: `Bus`, `EventLog::open_read_only`, `LogWriter` (tests).
- Produces: `SessionStream::open(db: &Path, bus: &Bus, session: &str, after: Seq) -> Result<SessionStream>` (subscribes **before** reading the log); `async fn next(&mut self) -> Result<Event>` (strictly increasing, contiguous seqs; resubscribes + refills from the log after eviction); `fn last_seq(&self) -> Seq`.

- [ ] **Step 1: Write the failing tests** — `barkcli-kernel/tests/stream.rs`:

```rust
use std::time::Duration;

use barkcli_kernel::bus::Bus;
use barkcli_kernel::event::{CoreEvent, NewEvent};
use barkcli_kernel::log::EventLog;
use barkcli_kernel::stream::SessionStream;
use barkcli_kernel::writer::LogWriter;

fn msg(i: u32) -> NewEvent {
    CoreEvent::UserMessage { text: format!("m{i}") }.to_new().unwrap()
}

async fn next(s: &mut SessionStream) -> u64 {
    tokio::time::timeout(Duration::from_secs(5), s.next()).await.expect("stream stalled").unwrap().seq
}

#[tokio::test]
async fn catches_up_from_log_then_follows_live() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("e.sqlite");
    let bus = Bus::new(64);
    let (w, _h) = LogWriter::spawn(EventLog::open(&db).unwrap(), vec![], bus.clone()).unwrap();
    for i in 0..5 {
        w.append("s1", vec![msg(i)]).await.unwrap();
    }
    let mut s = SessionStream::open(&db, &bus, "s1", 2).unwrap();
    for expected in 3..=5 {
        assert_eq!(next(&mut s).await, expected);
    }
    w.append("s1", vec![msg(9)]).await.unwrap();
    assert_eq!(next(&mut s).await, 6);
}

#[tokio::test]
async fn resumes_without_gaps_or_duplicates_after_eviction() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("e.sqlite");
    let bus = Bus::new(4);
    let (w, _h) = LogWriter::spawn(EventLog::open(&db).unwrap(), vec![], bus.clone()).unwrap();
    let mut s = SessionStream::open(&db, &bus, "s1", 0).unwrap();
    for i in 0..3 {
        w.append("s1", vec![msg(i)]).await.unwrap();
    }
    for expected in 1..=3 {
        assert_eq!(next(&mut s).await, expected);
    }
    // Stop reading while 20 more events arrive: the 4-slot queue overflows and the stream is evicted.
    for i in 0..20 {
        w.append("s1", vec![msg(100 + i)]).await.unwrap();
    }
    for expected in 4..=23 {
        assert_eq!(next(&mut s).await, expected);
    }
    assert_eq!(s.last_seq(), 23);
}
```

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel --test stream` — Expected: compile error.

- [ ] **Step 3: Implement** `barkcli-kernel/src/stream.rs`:

```rust
//! Per-session reader: catch up from the log, follow the bus, and resume from
//! the log after eviction — never a gap, never a duplicate (spec §3.2).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use crate::bus::{Bus, Subscription};
use crate::error::Result;
use crate::event::{Event, Seq, SessionId};
use crate::log::EventLog;

pub struct SessionStream {
    db: PathBuf,
    bus: Bus,
    session: SessionId,
    last_seq: Seq,
    sub: Subscription,
    backlog: VecDeque<Event>,
}

impl SessionStream {
    pub fn open(db: &Path, bus: &Bus, session: &str, after: Seq) -> Result<Self> {
        // Subscribe first so nothing committed after the log read is missed.
        let sub = bus.subscribe(Some(session.to_string()));
        let backlog: VecDeque<Event> = EventLog::open_read_only(db)?.read(session, after, usize::MAX)?.into();
        Ok(Self {
            db: db.to_path_buf(),
            bus: bus.clone(),
            session: session.to_string(),
            last_seq: after,
            sub,
            backlog,
        })
    }

    pub fn last_seq(&self) -> Seq {
        self.last_seq
    }

    pub async fn next(&mut self) -> Result<Event> {
        loop {
            if let Some(ev) = self.backlog.pop_front() {
                if ev.seq == self.last_seq + 1 {
                    self.last_seq = ev.seq;
                    return Ok(ev);
                }
                if ev.seq <= self.last_seq {
                    continue;
                }
                // A hole in the backlog: re-read from the log.
                self.backlog.clear();
                self.refill()?;
                continue;
            }
            match self.sub.recv().await {
                Some(ev) if ev.seq <= self.last_seq => continue,
                Some(ev) if ev.seq == self.last_seq + 1 => {
                    self.last_seq = ev.seq;
                    return Ok((*ev).clone());
                }
                Some(_) => self.refill()?,
                None => {
                    // Evicted for falling behind: resubscribe, then catch up from the log.
                    self.sub = self.bus.subscribe(Some(self.session.clone()));
                    self.refill()?;
                }
            }
        }
    }

    fn refill(&mut self) -> Result<()> {
        let events = EventLog::open_read_only(&self.db)?.read(&self.session, self.last_seq, usize::MAX)?;
        self.backlog.extend(events);
        Ok(())
    }
}
```

Add `pub mod stream;` to `lib.rs`.

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel --test stream` — Expected: 2 PASS. Repeat 10× to check for flakiness: `for i in $(seq 10); do cargo test -q -p barkcli-kernel --test stream || break; done`.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): gap-free session streams with log catch-up after eviction

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 9: Cancellation tree with typed causes

**Files:**
- Create: `barkcli-kernel/src/cancel.rs`
- Modify: `barkcli-kernel/src/lib.rs`

**Interfaces:**
- Produces: `#[derive(Clone, Debug)] pub struct CancelScope`; `CancelScope::root()`, `child(&self) -> CancelScope`, `cancel(&self, cause: CancelCause)` (first cause wins), `is_cancelled(&self) -> bool`, `cause(&self) -> Option<CancelCause>` (own cause, else `Parent` when cancelled through an ancestor), `async fn cancelled(&self)`. Re-exports `CancelCause`.

- [ ] **Step 1: Write the failing tests** — bottom of `cancel.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn parent_cancel_propagates_with_parent_cause() {
        let root = CancelScope::root();
        let turn = root.child();
        let tool = turn.child();
        root.cancel(CancelCause::User);
        assert_eq!(root.cause(), Some(CancelCause::User));
        assert_eq!(turn.cause(), Some(CancelCause::Parent));
        assert_eq!(tool.cause(), Some(CancelCause::Parent));
    }

    #[test]
    fn child_cancel_does_not_affect_parent_and_first_cause_wins() {
        let root = CancelScope::root();
        let tool = root.child();
        tool.cancel(CancelCause::Hook { reason: "deny".into() });
        tool.cancel(CancelCause::Budget);
        assert_eq!(tool.cause(), Some(CancelCause::Hook { reason: "deny".into() }));
        assert!(!root.is_cancelled());
        assert_eq!(root.cause(), None);
    }

    #[tokio::test]
    async fn cancelled_future_resolves() {
        let root = CancelScope::root();
        let child = root.child();
        let waiter = tokio::spawn(async move { child.cancelled().await; child.cause() });
        tokio::time::sleep(Duration::from_millis(10)).await;
        root.cancel(CancelCause::Disposed);
        assert_eq!(waiter.await.unwrap(), Some(CancelCause::Parent));
    }
}
```

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel cancel` — Expected: compile error.

- [ ] **Step 3: Implement** — top of `cancel.rs`:

```rust
//! Cancellation tree: root → session → turn → tool, each with a typed cause
//! (spec §3.3, evidence K11). Hard-killing processes is the exec layer's job;
//! this only signals.

use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

pub use crate::event::CancelCause;

#[derive(Clone, Debug)]
pub struct CancelScope {
    token: CancellationToken,
    cause: Arc<Mutex<Option<CancelCause>>>,
}

impl CancelScope {
    pub fn root() -> Self {
        Self { token: CancellationToken::new(), cause: Arc::new(Mutex::new(None)) }
    }

    pub fn child(&self) -> Self {
        Self { token: self.token.child_token(), cause: Arc::new(Mutex::new(None)) }
    }

    /// Cancel this scope and its descendants. The first cause recorded wins.
    pub fn cancel(&self, cause: CancelCause) {
        if let Ok(mut slot) = self.cause.lock() {
            if slot.is_none() {
                *slot = Some(cause);
            }
        }
        self.token.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    pub fn cause(&self) -> Option<CancelCause> {
        if !self.token.is_cancelled() {
            return None;
        }
        let own = self.cause.lock().ok().and_then(|slot| slot.clone());
        Some(own.unwrap_or(CancelCause::Parent))
    }

    pub async fn cancelled(&self) {
        self.token.cancelled().await;
    }
}
```

Add `pub mod cancel;` to `lib.rs`.

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel cancel` — Expected: 3 PASS.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): cancellation tree with typed causes

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 10: Close M1a — docs, lint, full verification

**Files:**
- Modify: `AGENTS.md` (repository layout block), `README.md` (architecture section: one line marking `barkcli-kernel` as in progress — no capability claims), `tasks/harness-v1-roadmap.md`
- Create: `barkcli-kernel/README.md`

- [ ] **Step 1: Lint** — `cargo clippy -p barkcli-kernel --all-targets -- -D warnings` — fix every warning. Then `grep -n "unwrap()\|expect(\|panic!" barkcli-kernel/src/*.rs | grep -v "#\[cfg(test)\]" ` and confirm every hit is inside a `mod tests` block (skill `rust-no-panic`).
- [ ] **Step 2: Write `barkcli-kernel/README.md`** — purpose (one paragraph), module map (`event`, `log`, `projection`, `recover`, `bus`, `writer`, `stream`, `cancel`), the invariants from Global Constraints, and links to spec §3 and evidence §2.
- [ ] **Step 3: Update `AGENTS.md`** layout block with `├── barkcli-kernel/      # Kernel: event log, projections, bus, cancellation (M1, in progress)`; README architecture: add the same line under the crate list. Use skill `docs-truth-sync` — no claim beyond what tests prove.
- [ ] **Step 4: Tick M1a items** in `tasks/harness-v1-roadmap.md` M1 (event log, session actor/bus, cancellation) and note "M1b: pipeline, registry, retry, budget, config, protocol, plugin host".
- [ ] **Step 5: Full verification** (skill `superpowers:verification-before-completion`):

```bash
cargo test --workspace
cargo test -p barkcli-kernel -- --test-threads=1
cargo clippy -p barkcli-kernel --all-targets -- -D warnings
```
Expected: all pass; record the kernel test count in the commit message.

- [ ] **Step 6: Commit, review, finish**

```bash
git add AGENTS.md README.md barkcli-kernel/README.md tasks/harness-v1-roadmap.md
git commit -m "docs(kernel): document barkcli-kernel core and close M1a

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```
Then run `code-review` (high) on the branch, `security-review-barkcli` focused on the lock file and DB permissions, and `superpowers:finishing-a-development-branch`.
