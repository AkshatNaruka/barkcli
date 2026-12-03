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
            .execute("UPDATE meta SET value = ?1 WHERE key = 'format_generation'", [(FORMAT_GENERATION + 1).to_string()])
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

#[test]
fn malformed_core_events_are_refused_on_write() {
    let dir = tempfile::tempdir().unwrap();
    let mut log = EventLog::open(&dir.path().join("events.sqlite")).unwrap();
    let bad_payload = NewEvent { kind: "tool/call".into(), ver: 1, ignorable: false, payload: serde_json::json!({}) };
    assert!(log.append_batch(&[("a".into(), vec![bad_payload])], &mut []).is_err());
    let mut too_new = CoreEvent::TurnStart { turn: 1 }.to_new().unwrap();
    too_new.ver = barkcli_kernel::event::CORE_EVENT_VERSION + 1;
    assert!(log.append_batch(&[("a".into(), vec![too_new])], &mut []).is_err());
    assert_eq!(log.last_seq("a").unwrap(), 0, "rejected events must not be stored");
    // Recovery over the session still works.
    assert!(log.recover_session("a", &mut []).unwrap().is_empty());
}

#[test]
fn barrier_is_durable_and_prompt_even_with_a_reader_on_an_old_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("events.sqlite");
    let mut log = EventLog::open(&db).unwrap();
    log.append_batch(&[("a".into(), vec![msg("1")])], &mut []).unwrap();
    // A reader pins an old snapshot.
    let reader = rusqlite::Connection::open(&db).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let _: i64 = reader.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0)).unwrap();
    log.append_batch(&[("a".into(), vec![msg("2")])], &mut []).unwrap();
    let start = std::time::Instant::now();
    log.barrier().unwrap();
    log.barrier().unwrap();
    assert!(start.elapsed() < std::time::Duration::from_secs(1), "barrier blocked on a reader: {:?}", start.elapsed());
    let n: String = log.connection().query_row("SELECT value FROM meta WHERE key = 'barrier'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, "2", "each barrier must commit a synced write");
}

#[test]
fn open_waits_briefly_for_a_writer_that_is_finishing() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("events.sqlite");
    let first = EventLog::open(&db).unwrap();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(first);
    });
    let second = EventLog::open(&db);
    releaser.join().unwrap();
    assert!(second.is_ok(), "a writer released within the wait window must not cause Locked");
}
