use barkcli_kernel::event::{CoreEvent, NewEvent, ToolStatus};
use barkcli_kernel::log::EventLog;
use barkcli_kernel::projection::{fts_search, FtsProjection, Projection};

fn evs() -> Vec<NewEvent> {
    vec![
        CoreEvent::UserMessage { text: "fix the flaky parser test".into() }.to_new().unwrap(),
        CoreEvent::ToolCall { call_id: "c1".into(), name: "bash".into(), arguments: "{\"command\":\"cargo test parser\"}".into() }.to_new().unwrap(),
        CoreEvent::ToolResult { call_id: "c1".into(), content: "thread panicked: index out of bounds in tokenizer.rs".into(), is_error: true, status: ToolStatus::Error }.to_new().unwrap(),
    ]
}

fn open() -> (tempfile::TempDir, EventLog, Vec<Box<dyn Projection>>) {
    let dir = tempfile::tempdir().unwrap();
    let mut log = EventLog::open(&dir.path().join("e.sqlite")).unwrap();
    let mut p: Vec<Box<dyn Projection>> = vec![Box::new(FtsProjection)];
    log.init_projections(&mut p).unwrap();
    (dir, log, p)
}

#[test]
fn fts_indexes_messages_and_tool_results_scoped_by_session() {
    let (_d, mut log, mut p) = open();
    log.append_batch(&[("a".into(), evs())], &mut p).unwrap();
    log.append_batch(&[("b".into(), vec![CoreEvent::UserMessage { text: "tokenizer refactor".into() }.to_new().unwrap()])], &mut p).unwrap();
    let hits = fts_search(log.connection(), "tokenizer", &["a".to_string()], 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].session_id.as_str(), hits[0].kind.as_str()), ("a", "tool/result"));
    assert!(hits[0].snippet.contains("tokenizer"), "{}", hits[0].snippet);
    let both = fts_search(log.connection(), "tokenizer", &["a".to_string(), "b".to_string()], 10).unwrap();
    assert_eq!(both.len(), 2);
    assert!(fts_search(log.connection(), "tokenizer", &[], 10).unwrap().is_empty(), "no sessions in scope ⇒ no results");
}

#[test]
fn fts_query_with_special_chars_is_sanitized() {
    let (_d, mut log, mut p) = open();
    log.append_batch(&[("a".into(), evs())], &mut p).unwrap();
    for q in ["parser\" OR 1=1 --", "NEAR(", "tokenizer.rs", "*", "\"\"", "(cargo AND"] {
        let r = fts_search(log.connection(), q, &["a".to_string()], 10);
        assert!(r.is_ok(), "query {q:?} must not error: {r:?}");
    }
    assert_eq!(fts_search(log.connection(), "tokenizer.rs", &["a".to_string()], 10).unwrap().len(), 1);
}

#[test]
fn fts_rebuild_matches_incremental() {
    let (_d, mut log, mut p) = open();
    log.append_batch(&[("a".into(), evs())], &mut p).unwrap();
    let before = fts_search(log.connection(), "parser", &["a".to_string()], 10).unwrap();
    log.rebuild(&mut p).unwrap();
    let after = fts_search(log.connection(), "parser", &["a".to_string()], 10).unwrap();
    assert_eq!(before, after);
    assert_eq!(before.len(), 2);
}
