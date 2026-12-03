use std::path::PathBuf;

use barkcli_kernel::protocol::ProtocolV1;

fn snapshot_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("protocol").join("v1.schema.json")
}

#[test]
fn schema_matches_committed_snapshot() {
    let schema = schemars::schema_for!(ProtocolV1);
    let generated = serde_json::to_string_pretty(&schema).unwrap() + "\n";
    let path = snapshot_path();
    if std::env::var("UPDATE_SNAPSHOTS").is_ok() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &generated).unwrap();
    }
    let committed = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("missing {} — run UPDATE_SNAPSHOTS=1 cargo test -p barkcli-kernel --test protocol_schema", path.display()));
    assert_eq!(committed, generated, "protocol schema drifted; regenerate with UPDATE_SNAPSHOTS=1 and review the diff");
}

#[test]
fn notification_round_trips() {
    let v = ProtocolV1::Event(barkcli_kernel::protocol::EventNotification {
        thread_id: "t1".into(),
        seq: 7,
        kind: "tool/result".into(),
        payload: serde_json::json!({"is_error": false}),
    });
    let s = serde_json::to_string(&v).unwrap();
    assert_eq!(serde_json::from_str::<ProtocolV1>(&s).unwrap(), v);
}
