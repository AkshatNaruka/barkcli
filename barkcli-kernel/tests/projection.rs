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
