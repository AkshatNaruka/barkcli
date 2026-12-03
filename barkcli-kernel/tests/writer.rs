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
