//! Rebuild the model-visible conversation from the event log (spec §3.1: the
//! log is the only state; evidence K1, K2).

use barkcli_kernel::event::{CoreEvent, Event};
use barkcli_kernel::Result;

use crate::model::{ContentBlock, Message, Role};

fn push(msgs: &mut Vec<Message>, role: Role, block: ContentBlock) {
    match msgs.last_mut() {
        Some(last) if last.role == role => last.content.push(block),
        _ => msgs.push(Message { role, content: vec![block] }),
    }
}

/// Consecutive same-role content is merged so roles alternate as providers require.
pub fn rebuild(events: &[Event]) -> Result<Vec<Message>> {
    let mut msgs: Vec<Message> = Vec::new();
    for ev in events {
        match CoreEvent::decode(ev)? {
            Some(CoreEvent::UserMessage { text }) => push(&mut msgs, Role::User, ContentBlock::Text { text }),
            Some(CoreEvent::AssistantAttempt { content, text, .. }) => {
                let mut blocks: Vec<ContentBlock> = serde_json::from_value(content).unwrap_or_default();
                if blocks.is_empty() && !text.is_empty() {
                    blocks.push(ContentBlock::Text { text });
                }
                for b in blocks {
                    push(&mut msgs, Role::Assistant, b);
                }
            }
            Some(CoreEvent::ToolResult { call_id, content, is_error, .. }) => push(
                &mut msgs,
                Role::User,
                ContentBlock::ToolResult { tool_use_id: call_id, content, is_error },
            ),
            _ => {}
        }
    }
    Ok(msgs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use barkcli_kernel::event::{CoreEvent, Event, ToolStatus};
    use serde_json::json;

    fn evs(list: Vec<CoreEvent>) -> Vec<Event> {
        list.into_iter()
            .enumerate()
            .map(|(i, c)| {
                let ne = c.to_new().unwrap();
                Event { session_id: "s".into(), seq: i as u64 + 1, ts_ms: 0, kind: ne.kind, ver: ne.ver, ignorable: ne.ignorable, payload: ne.payload }
            })
            .collect()
    }

    fn attempt(content: serde_json::Value) -> CoreEvent {
        CoreEvent::AssistantAttempt { turn: 1, step: 1, request_id: None, text: String::new(), usage: None, content, stop_reason: None }
    }

    #[test]
    fn rebuild_interleaves_tool_results_in_one_user_message() {
        let log = evs(vec![
            CoreEvent::TurnStart { turn: 1 },
            CoreEvent::UserMessage { text: "fix it".into() },
            attempt(json!([
                {"type":"tool_use","id":"a","name":"read","input":{}},
                {"type":"tool_use","id":"b","name":"search","input":{}}
            ])),
            CoreEvent::ToolCall { call_id: "a".into(), name: "read".into(), arguments: "{}".into() },
            CoreEvent::ToolResult { call_id: "a".into(), content: "A".into(), is_error: false, status: ToolStatus::Ok },
            CoreEvent::ToolCall { call_id: "b".into(), name: "search".into(), arguments: "{}".into() },
            CoreEvent::ToolResult { call_id: "b".into(), content: "B".into(), is_error: true, status: ToolStatus::Error },
            CoreEvent::UserMessage { text: "verify".into() },
        ]);
        let msgs = rebuild(&log).unwrap();
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0].role, Role::User);
        assert_eq!(msgs[1].role, Role::Assistant);
        assert_eq!(msgs[2].role, Role::User);
        assert_eq!(msgs[2].content, vec![
            ContentBlock::ToolResult { tool_use_id: "a".into(), content: "A".into(), is_error: false },
            ContentBlock::ToolResult { tool_use_id: "b".into(), content: "B".into(), is_error: true },
            ContentBlock::Text { text: "verify".into() },
        ]);
    }

    #[test]
    fn rebuild_preserves_thinking_signature_bytes() {
        let log = evs(vec![
            CoreEvent::UserMessage { text: "q".into() },
            attempt(json!([{"type":"thinking","thinking":"x y","signature":"AbC=="},{"type":"text","text":"answer"}])),
        ]);
        let msgs = rebuild(&log).unwrap();
        assert_eq!(msgs[1].content[0], ContentBlock::Thinking { thinking: "x y".into(), signature: "AbC==".into() });
    }

    #[test]
    fn empty_attempts_and_unrelated_events_are_skipped() {
        let mut log = evs(vec![
            CoreEvent::UserMessage { text: "q".into() },
            attempt(serde_json::Value::Null),
            CoreEvent::StepEnd { turn: 1, step: 1 },
        ]);
        log.push(Event { session_id: "s".into(), seq: 9, ts_ms: 0, kind: "plugin:x/y".into(), ver: 1, ignorable: true, payload: json!({}) });
        let msgs = rebuild(&log).unwrap();
        assert_eq!(msgs.len(), 1);
    }
}
