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
