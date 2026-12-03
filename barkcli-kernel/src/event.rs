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
    /// One durable record per model call (K4). `content` holds the full
    /// provider content blocks so the next request is byte-reconstructable (K2).
    #[serde(rename = "assistant/attempt")]
    AssistantAttempt {
        turn: u32,
        step: u32,
        request_id: Option<String>,
        text: String,
        usage: Option<Usage>,
        #[serde(default)]
        content: Value,
        #[serde(default)]
        stop_reason: Option<String>,
    },
    /// Model-visible request envelope (K2): what was asked, by hash.
    #[serde(rename = "request/header")]
    RequestHeader { model: String, effort: String, system_hash: String, tools_hash: String },
    /// Context epoch: tool results logged at or before `upto_seq` are shown
    /// to the model as placeholders from now on (spec §5.1 rung 2).
    #[serde(rename = "context/mask")]
    ContextMask { upto_seq: u64, keep_recent_steps: u32, reason: String },
    /// Context epoch: everything at or before `upto_seq` (a step boundary) is
    /// replaced by `summary` in the model-visible history (K13).
    /// Core-memory change (add | patch | retire); memory is folded from these
    /// deltas, never rewritten wholesale (ACE, spec §5.2).
    #[serde(rename = "memory/delta")]
    MemoryDelta {
        op: String,
        id: String,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        anchors: Vec<String>,
        #[serde(default)]
        session: Option<String>,
        #[serde(default)]
        commit: Option<String>,
    },
    #[serde(rename = "compaction/summary")]
    CompactionSummary {
        upto_seq: u64,
        summary: String,
        model: String,
        /// Spend of the summarization call (auditable).
        #[serde(default)]
        usage: Option<Usage>,
    },
    #[serde(rename = "tool/call")]
    ToolCall { call_id: String, name: String, arguments: String },
    #[serde(rename = "tool/result")]
    ToolResult { call_id: String, content: String, is_error: bool, status: ToolStatus },
    #[serde(rename = "llm/retry")]
    LlmRetry { attempt: u32, delay_ms: u64, failure: crate::retry::LlmFailure },
}

pub const CORE_KINDS: &[&str] = &[
    "session/start", "turn/start", "turn/end", "step/start", "step/end",
    "user/message", "assistant/attempt", "tool/call", "tool/result", "llm/retry", "request/header",
    "context/mask", "compaction/summary", "memory/delta",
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
    fn assistant_attempt_round_trips_blocks_and_request_header() {
        let blocks = serde_json::json!([
            {"type":"thinking","thinking":"hmm","signature":"sig=="},
            {"type":"tool_use","id":"t1","name":"read","input":{"path":"/a"}}
        ]);
        let ev = CoreEvent::AssistantAttempt {
            turn: 1, step: 2, request_id: Some("r".into()), text: String::new(), usage: None,
            content: blocks.clone(), stop_reason: Some("tool_use".into()),
        };
        let back = CoreEvent::decode(&logged(ev.to_new().unwrap(), 1)).unwrap().unwrap();
        assert_eq!(back, ev);
        let hdr = CoreEvent::RequestHeader { model: "m".into(), effort: "max".into(), system_hash: "a".into(), tools_hash: "b".into() };
        let ne = hdr.to_new().unwrap();
        assert_eq!(ne.kind, "request/header");
        assert_eq!(CoreEvent::decode(&logged(ne, 2)).unwrap(), Some(hdr));
    }

    #[test]
    fn context_events_round_trip() {
        for ev in [
            CoreEvent::ContextMask { upto_seq: 42, keep_recent_steps: 10, reason: "tokens".into() },
            CoreEvent::CompactionSummary { upto_seq: 99, summary: "did x".into(), model: "m".into(), usage: None },
        ] {
            let ne = ev.to_new().unwrap();
            assert!(ne.kind == "context/mask" || ne.kind == "compaction/summary");
            assert_eq!(CoreEvent::decode(&logged(ne, 1)).unwrap(), Some(ev));
        }
    }

    #[test]
    fn tool_status_strings_are_stable() {
        assert_eq!(ToolStatus::AbortedBeforeDispatch.as_str(), "aborted_before_dispatch");
        assert_eq!(serde_json::to_value(ToolStatus::Interrupted).unwrap(), "interrupted");
    }
}
