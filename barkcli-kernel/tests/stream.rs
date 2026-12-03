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
