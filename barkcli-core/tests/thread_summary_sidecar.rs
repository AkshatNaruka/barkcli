use barkcli_core::models::{Board, Card};
use barkcli_core::threads::{
    append_event_to_dir_returning, delete_thread_file, list_threads, read_events_from_dir,
    ThreadEvent, ThreadEventKind,
};

#[test]
fn list_threads_and_delete_thread_file_use_and_clean_sidecar() {
    let root = std::env::temp_dir().join(format!(
        "bark_integ_sidecar_{}",
        uuid::Uuid::new_v4()
    ));
    let threads_dir = root.join(".board").join("threads");
    std::fs::create_dir_all(&threads_dir).unwrap();

    let mut board = Board::new("Tasks");
    for i in 0..4 {
        let cid = format!("integ-card-{i}");
        board.cards.push(Card::new(&cid, format!("Card {i}"), "todo"));
        let ev = ThreadEvent::new(
            &cid,
            ThreadEventKind::User,
            "alice",
            format!("hello {i}"),
            Some(serde_json::json!({ "project_name": "IntegProj" })),
        );
        append_event_to_dir_returning(&threads_dir, &cid, &ev).unwrap();
    }
    std::fs::write(
        root.join("tasks.board"),
        serde_yaml::to_string(&board).unwrap(),
    )
    .unwrap();

    let orig = std::env::current_dir().unwrap();
    std::env::set_current_dir(&root).unwrap();

    let summaries = list_threads("tasks").unwrap();
    assert_eq!(summaries.len(), 4);
    for s in &summaries {
        let replayed = read_events_from_dir(&threads_dir, &s.id).unwrap();
        assert_eq!(s.event_count, replayed.len());
        assert_eq!(
            s.last_event.as_ref().map(|e| &e.id),
            replayed.last().map(|e| &e.id)
        );
        assert_eq!(s.project_name.as_deref(), Some("IntegProj"));
    }

    let slug = barkcli_core::util::slug::to_slug("integ-card-0");
    assert!(threads_dir.join(format!("{}.jsonl", slug)).exists());
    assert!(threads_dir.join(format!("{}.jsonl.lock", slug)).exists());
    assert!(threads_dir.join(format!("{}.meta.json", slug)).exists());

    assert!(delete_thread_file("integ-card-0").unwrap());
    assert!(!threads_dir.join(format!("{}.jsonl", slug)).exists());
    assert!(!threads_dir.join(format!("{}.jsonl.lock", slug)).exists());
    assert!(!threads_dir.join(format!("{}.meta.json", slug)).exists());

    let _ = std::env::set_current_dir(orig);
    let _ = std::fs::remove_dir_all(&root);
}
