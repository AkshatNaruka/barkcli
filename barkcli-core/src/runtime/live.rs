//! Live input to a running provider process (M4b, spec §4.7).
//!
//! Only providers whose CLI truly accepts input after start use this. Claude
//! Code started with `--print --input-format stream-json` reads one JSON user
//! message per stdin line, answers each response with a `result` message, and
//! exits once its turn is done and stdin is closed (Claude Code docs:
//! "Run Claude Code programmatically" and Agent SDK "Send messages to a
//! running agent"). A message sent mid-turn may be answered in the same
//! response as the earlier one, so each message carries a `uuid` and a result
//! retires the uuids listed in its `user_message_uuids` (all pending ones if
//! the field is absent). When nothing is pending, stdin is closed so the
//! process can finish; later input is refused, never silently dropped.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use serde_json::Value;

/// How long a run may sit silent after a `result` while messages are still
/// unanswered before its input is closed. Claude Code documents that a message
/// blocked by a `UserPromptSubmit` hook gets no result at all, so waiting for
/// every uuid alone could keep stdin (and the run) open forever.
pub const IDLE_GRACE: Duration = Duration::from_secs(120);

pub struct LiveInput {
    stdin: Mutex<Option<ChildStdin>>,
    pending: Mutex<HashSet<String>>,
    last_activity: Mutex<Instant>,
    saw_result: AtomicBool,
    idle_grace: Duration,
}

impl LiveInput {
    pub fn new(stdin: ChildStdin) -> Arc<Self> {
        Self::with_idle_grace(stdin, IDLE_GRACE)
    }

    pub fn with_idle_grace(stdin: ChildStdin, idle_grace: Duration) -> Arc<Self> {
        Arc::new(Self {
            stdin: Mutex::new(Some(stdin)),
            pending: Mutex::new(HashSet::new()),
            last_activity: Mutex::new(Instant::now()),
            saw_result: AtomicBool::new(false),
            idle_grace,
        })
    }

    pub fn is_open(&self) -> bool {
        self.stdin.lock().map(|s| s.is_some()).unwrap_or(false)
    }

    /// True when a result has arrived, messages are still pending, and the
    /// process has printed nothing for `idle_grace`: the remaining messages
    /// will not be answered, so input should close.
    pub(crate) fn idle_after_result(&self) -> bool {
        self.saw_result.load(Ordering::SeqCst)
            && self.pending.lock().map(|p| !p.is_empty()).unwrap_or(false)
            && self.last_activity.lock().map(|t| t.elapsed() >= self.idle_grace).unwrap_or(false)
    }

    /// Poll interval for the watchdog thread.
    pub(crate) fn watch_interval(&self) -> Duration {
        (self.idle_grace / 4).clamp(Duration::from_millis(20), Duration::from_secs(1))
    }

    /// Write one stream-json user message. Errors when the run no longer
    /// accepts input (stdin closed or the process went away).
    pub fn send_user(&self, text: &str) -> Result<()> {
        let mut stdin = self.stdin.lock().map_err(|_| anyhow!("live input lock poisoned"))?;
        let pipe = stdin.as_mut().ok_or_else(|| anyhow!("run is not accepting live input: its input channel is closed"))?;
        let id = uuid::Uuid::new_v4().to_string();
        let line = serde_json::json!({
            "type": "user",
            "message": {"role": "user", "content": text},
            "parent_tool_use_id": null,
            "uuid": id,
        });
        // Register before writing so a fast result cannot race past it.
        self.pending.lock().map_err(|_| anyhow!("live input lock poisoned"))?.insert(id.clone());
        let written = writeln!(pipe, "{line}").and_then(|_| pipe.flush());
        if let Err(e) = written {
            if let Ok(mut p) = self.pending.lock() {
                p.remove(&id);
            }
            *stdin = None;
            return Err(anyhow!("run is not accepting live input: {e}"));
        }
        Ok(())
    }

    /// Feed one parsed stdout message; a `result` retires the messages it
    /// answered and closes stdin when none remain.
    pub(crate) fn on_stdout(&self, value: &Value) {
        if let Ok(mut t) = self.last_activity.lock() {
            *t = Instant::now();
        }
        if value.get("type").and_then(Value::as_str) != Some("result") {
            return;
        }
        self.saw_result.store(true, Ordering::SeqCst);
        let Ok(mut pending) = self.pending.lock() else { return };
        match value.get("user_message_uuids").and_then(Value::as_array) {
            Some(ids) => {
                for id in ids.iter().filter_map(Value::as_str) {
                    pending.remove(id);
                }
            }
            None => pending.clear(),
        }
        if pending.is_empty() {
            drop(pending);
            self.close();
        }
    }

    /// Close stdin (EOF): the process finishes its turn and exits.
    pub(crate) fn close(&self) {
        if let Ok(mut stdin) = self.stdin.lock() {
            *stdin = None;
        }
    }
}

fn registry() -> &'static Mutex<HashMap<String, Arc<LiveInput>>> {
    static REG: OnceLock<Mutex<HashMap<String, Arc<LiveInput>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register(run_id: &str, input: Arc<LiveInput>) {
    if let Ok(mut reg) = registry().lock() {
        reg.insert(run_id.to_string(), input);
    }
}

pub fn unregister(run_id: &str) {
    if let Ok(mut reg) = registry().lock() {
        reg.remove(run_id);
    }
}

/// Steer a running run by id. Ok means the text was written to the agent's
/// input; Err means it was not delivered (no live run, or input closed).
pub fn steer(run_id: &str, text: &str) -> Result<()> {
    let input = registry()
        .lock()
        .map_err(|_| anyhow!("live input registry poisoned"))?
        .get(run_id)
        .cloned()
        .ok_or_else(|| anyhow!("run '{run_id}' is not accepting live input (not running, or its provider has no live input)"))?;
    input.send_user(text)
}
