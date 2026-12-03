mod common;

use barkcli_runtime::acp::{serve, AcpConfig};
use barkcli_runtime::cli::AgentArgs;
use common::*;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

async fn harness(url: &str, dir: &std::path::Path) -> (tokio::io::DuplexStream, BufReader<tokio::io::DuplexStream>) {
    let (client_out, server_in) = tokio::io::duplex(1 << 16);
    let (server_out, client_in) = tokio::io::duplex(1 << 16);
    let base = AgentArgs {
        base_url: Some(url.to_string()),
        api_key: Some("k".into()),
        no_sandbox: true,
        db: Some(dir.join("events.sqlite")),
        ..Default::default()
    };
    tokio::spawn(serve(BufReader::new(server_in), server_out, AcpConfig { base }));
    (client_out, BufReader::new(client_in))
}

async fn send(w: &mut tokio::io::DuplexStream, v: Value) {
    w.write_all(format!("{v}\n").as_bytes()).await.unwrap();
}

async fn next(r: &mut BufReader<tokio::io::DuplexStream>) -> Value {
    let mut line = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(10), r.read_line(&mut line)).await.expect("no reply").unwrap();
    serde_json::from_str(&line).unwrap()
}

#[tokio::test]
async fn acp_initialize_new_prompt_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let (url, _) = serve_mock().await;
    let (mut w, mut r) = harness(&url, dir.path()).await;
    send(&mut w, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}})).await;
    let init = next(&mut r).await;
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["protocolVersion"], 1);
    send(&mut w, json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd": work, "mcpServers": []}})).await;
    let created = next(&mut r).await;
    let sid = created["result"]["sessionId"].as_str().unwrap().to_string();
    send(&mut w, json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"sessionId": sid, "prompt":[{"type":"text","text":"say hello"}]}})).await;
    let update = next(&mut r).await;
    assert_eq!(update["method"], "session/update");
    assert_eq!(update["params"]["sessionId"], sid);
    assert_eq!(update["params"]["update"]["sessionUpdate"], "agent_message_chunk");
    assert!(update["params"]["update"]["content"]["text"].as_str().unwrap().contains("verified"));
    let done = next(&mut r).await;
    assert_eq!(done["id"], 3);
    assert_eq!(done["result"]["stopReason"], "end_turn");
}

async fn serve_mock() -> (String, Captured) {
    serve_script(vec![text_response("m1", "hello"), text_response("m2", "verified hello")]).await
}

async fn serve_script(script: Vec<Scripted>) -> (String, Captured) {
    common::serve(script).await
}

#[tokio::test]
async fn acp_malformed_line_returns_parse_error_and_keeps_serving() {
    let dir = tempfile::tempdir().unwrap();
    let (url, _) = serve_mock().await;
    let (mut w, mut r) = harness(&url, dir.path()).await;
    w.write_all(b"this is not json\n").await.unwrap();
    let err = next(&mut r).await;
    assert_eq!(err["error"]["code"], -32700);
    send(&mut w, json!({"jsonrpc":"2.0","id":9,"method":"no/such"})).await;
    assert_eq!(next(&mut r).await["error"]["code"], -32601);
    send(&mut w, json!({"jsonrpc":"2.0","id":10,"method":"session/prompt","params":{"sessionId":"missing","text":"x"}})).await;
    assert_eq!(next(&mut r).await["error"]["code"], -32602);
}

#[tokio::test]
async fn acp_legacy_text_param_still_works() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let (url, _) = serve_mock().await;
    let (mut w, mut r) = harness(&url, dir.path()).await;
    send(&mut w, json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd": work}})).await;
    let sid = next(&mut r).await["result"]["sessionId"].as_str().unwrap().to_string();
    send(&mut w, json!({"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{"sessionId": sid, "text":"hi"}})).await;
    assert_eq!(next(&mut r).await["method"], "session/update");
    assert_eq!(next(&mut r).await["result"]["stopReason"], "end_turn");
}

#[tokio::test]
async fn acp_cancel_stops_a_running_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let (url, _) = serve_script(vec![
        tool_response("m1", "t1", "bash", json!({"command": "sleep 30"})),
        text_response("m2", "should not be needed"),
    ]).await;
    let (mut w, mut r) = harness(&url, dir.path()).await;
    send(&mut w, json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd": work}})).await;
    let sid = next(&mut r).await["result"]["sessionId"].as_str().unwrap().to_string();
    let started = std::time::Instant::now();
    send(&mut w, json!({"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{"sessionId": sid, "text":"run the long job"}})).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    send(&mut w, json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId": sid}})).await;
    let mut done = Value::Null;
    for _ in 0..5 {
        let msg = next(&mut r).await;
        if msg["id"] == 2 {
            done = msg;
            break;
        }
    }
    assert_eq!(done["result"]["stopReason"], "cancelled", "{done}");
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "cancel must stop the turn promptly");
}

#[tokio::test]
async fn acp_two_sessions_can_prompt_concurrently() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let (url, _) = serve_script(vec![
        tool_response("a1", "t1", "bash", json!({"command": "sleep 2"})),
        text_response("x1", "done"), text_response("x2", "done"), text_response("x3", "done"), text_response("x4", "done"),
    ]).await;
    let (mut w, mut r) = harness(&url, dir.path()).await;
    send(&mut w, json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd": work}})).await;
    let a = next(&mut r).await["result"]["sessionId"].as_str().unwrap().to_string();
    send(&mut w, json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd": work}})).await;
    let b = next(&mut r).await["result"]["sessionId"].as_str().unwrap().to_string();
    send(&mut w, json!({"jsonrpc":"2.0","id":10,"method":"session/prompt","params":{"sessionId": a, "text":"long"}})).await;
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    send(&mut w, json!({"jsonrpc":"2.0","id":11,"method":"session/prompt","params":{"sessionId": b, "text":"short"}})).await;
    let mut results = std::collections::HashMap::new();
    while results.len() < 2 {
        let msg = next(&mut r).await;
        if let Some(id) = msg["id"].as_i64() {
            results.insert(id, msg);
        }
    }
    assert_eq!(results[&10]["result"]["stopReason"], "end_turn", "{}", results[&10]);
    assert_eq!(results[&11]["result"]["stopReason"], "end_turn", "{}", results[&11]);
}
