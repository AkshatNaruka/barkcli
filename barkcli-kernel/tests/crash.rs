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
