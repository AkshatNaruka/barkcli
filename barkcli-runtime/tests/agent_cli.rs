mod common;

use barkcli_runtime::cli::{parse_args, run_agent, AgentArgs};
use common::*;
use serde_json::json;

fn args(base: &str, dir: &std::path::Path) -> AgentArgs {
    // Sandbox stays on (macOS Seatbelt in tests) so runs are not network-tainted.
    let mut a = parse_args(&["--cwd".into(), dir.join("work").display().to_string(), "write the file".into()]).unwrap();
    a.base_url = Some(base.to_string());
    a.api_key = Some("test-key".into());
    a.db = Some(dir.join("events.sqlite"));
    a
}

#[tokio::test]
async fn agent_run_against_mock_server_completes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let target = dir.path().join("work").canonicalize().unwrap().join("hello.txt");
    let (url, cap) = serve(vec![
        tool_response("m1", "t1", "write", json!({"path": target, "content": "hi from barkcli"})),
        text_response("m2", "Created hello.txt"),
        text_response("m3", "Verified: hello.txt exists."),
    ])
    .await;
    let summary = run_agent(args(&url, dir.path())).await.unwrap();
    assert_eq!(summary.reason, "completed");
    assert_eq!(summary.steps, 3);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "hi from barkcli");
    assert!(summary.final_text.contains("Verified"));
    assert!(summary.usage.input_cached > 0);
    let expect = summary.usage.input_cached as f64 / (summary.usage.input_cached + summary.usage.input_uncached) as f64;
    assert!((summary.cache_hit_rate - expect).abs() < 1e-9 && summary.cache_hit_rate > 0.0 && summary.cache_hit_rate < 1.0, "{}", summary.cache_hit_rate);
    let first = cap.bodies.lock().unwrap()[0].clone();
    assert!(first["system"][0]["text"].as_str().unwrap().contains("barkcli"), "default system prompt is sent");
    assert_eq!(first["tools"].as_array().unwrap().len(), 9, "7 core tools + memory + memory_search");
}

#[test]
fn parse_args_reads_flags_and_task() {
    let a = parse_args(&[
        "--model".into(), "m".into(), "--effort".into(), "high".into(), "--max-usd".into(), "2.5".into(),
        "--provider".into(), "anthropic".into(), "--writable".into(), "/data".into(), "--network".into(), "do".into(), "it".into(),
    ]).unwrap();
    assert_eq!(a.model.as_deref(), Some("m"));
    assert_eq!(a.effort.as_deref(), Some("high"));
    assert_eq!(a.max_usd, Some(2.5));
    assert_eq!(a.provider.as_deref(), Some("anthropic"));
    assert_eq!(a.writable, vec![std::path::PathBuf::from("/data")]);
    assert!(a.network);
    assert_eq!(a.task, "do it");
    assert!(parse_args(&["--effort".into(), "extreme".into(), "x".into()]).is_err());
    assert!(parse_args(&[]).is_err(), "a task is required");
}

#[tokio::test]
async fn missing_api_key_fails_clearly() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let mut a = args("http://127.0.0.1:1", dir.path());
    a.api_key = None;
    a.api_key_env = Some("BARKCLI_TEST_SURELY_UNSET_KEY".into());
    let err = run_agent(a).await.unwrap_err();
    assert!(err.contains("BARKCLI_TEST_SURELY_UNSET_KEY"), "{err}");
}

#[tokio::test]
async fn continue_appends_turn_to_existing_session() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let (url, cap) = serve(vec![
        text_response("a1", "first answer"), text_response("a2", "first verified"),
        text_response("b1", "second answer"), text_response("b2", "second verified"),
    ]).await;
    let first = run_agent(args(&url, dir.path())).await.unwrap();
    let mut a = args(&url, dir.path());
    a.task = "follow-up question".into();
    a.continue_session = Some(first.session.clone());
    let second = run_agent(a).await.unwrap();
    assert_eq!(second.session, first.session);
    let bodies = cap.bodies.lock().unwrap().clone();
    let third = bodies[2]["messages"].to_string();
    assert!(third.contains("write the file") && third.contains("first verified") && third.contains("follow-up question"), "{third}");
}

#[tokio::test]
async fn handoff_seeds_new_session_with_summary_and_task() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let (url, cap) = serve(vec![
        text_response("a1", "worked on it"), text_response("a2", "verified part 1"),
        text_response("s", "SUMMARY-OF-OLD-SESSION"),
        text_response("c1", "continuing"), text_response("c2", "all verified"),
    ]).await;
    let first = run_agent(args(&url, dir.path())).await.unwrap();
    let mut a = args(&url, dir.path());
    a.task = "finish the remaining work".into();
    a.handoff_from = Some(first.session.clone());
    let second = run_agent(a).await.unwrap();
    assert_ne!(second.session, first.session);
    assert_eq!(second.reason, "completed");
    let bodies = cap.bodies.lock().unwrap().clone();
    assert_eq!(bodies[2]["tool_choice"]["type"], "none", "summary request may not call tools");
    let seeded = bodies[3]["messages"][0].to_string();
    assert!(seeded.contains("write the file") && seeded.contains("SUMMARY-OF-OLD-SESSION") && seeded.contains("finish the remaining work"), "{seeded}");
    assert!(!bodies[3]["messages"].to_string().contains("verified part 1"), "fresh thread: old messages not replayed");
}

#[tokio::test]
async fn ollama_provider_runs_without_api_key_and_requires_model() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let chunk = |t: &str| json!({"id":"c","choices":[{"index":0,"delta":{"content":t},"finish_reason":"stop"}]});
    let (url, _) = serve(vec![oai(&[chunk("answer")]), oai(&[chunk("verified")])]).await;
    let mut a = args(&url, dir.path());
    a.provider = Some("ollama".into());
    a.api_key = None;
    let err = run_agent(a.clone()).await.unwrap_err();
    assert!(err.contains("--model"), "{err}");
    a.model = Some("qwen3-coder".into());
    let s = run_agent(a).await.unwrap();
    assert_eq!(s.reason, "completed");
    assert_eq!(s.final_text, "verified");
}

#[tokio::test]
async fn memory_search_finds_past_session_and_not_other_projects() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    std::fs::create_dir_all(dir.path().join("other")).unwrap();
    let (url, cap) = serve(vec![
        text_response("a1", "noted the zebrafish config"), text_response("a2", "verified"),
        tool_response("b1", "s1", "memory_search", json!({"query": "zebrafish"})), text_response("b2", "found it"), text_response("b3", "verified"),
        tool_response("c1", "s2", "memory_search", json!({"query": "zebrafish"})), text_response("c2", "nothing"), text_response("c3", "verified"),
    ]).await;
    let mut first = args(&url, dir.path());
    first.task = "remember the zebrafish config lives in conf/zf.toml".into();
    run_agent(first).await.unwrap();
    let second = run_agent(args(&url, dir.path())).await.unwrap();
    assert_eq!(second.reason, "completed");
    let bodies = cap.bodies.lock().unwrap().clone();
    let hit = bodies[3]["messages"].to_string();
    assert!(hit.contains("zebrafish") && hit.contains("tool_result"), "past session found: {hit}");
    let mut third = args(&url, dir.path());
    third.cwd = Some(dir.path().join("other"));
    run_agent(third).await.unwrap();
    let other = bodies_len_after(&cap, 7);
    assert!(other.contains("0 matches"), "other project must not see this project's sessions (and the current session is excluded): {other}");
}

fn bodies_len_after(cap: &Captured, i: usize) -> String {
    cap.bodies.lock().unwrap()[i]["messages"].to_string()
}

#[tokio::test]
async fn summary_discloses_memory_and_snapshot_is_in_system_prompt() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let (url, cap) = serve(vec![
        tool_response("a1", "m1", "memory", json!({"action": "add", "kind": "rule", "text": "always run make lint"})), text_response("a2", "saved"), text_response("a3", "verified"),
        text_response("b1", "ok"), text_response("b2", "verified"),
    ]).await;
    let first = run_agent(args(&url, dir.path())).await.unwrap();
    assert!(first.memory_ids.is_empty(), "memory added during a session is visible from the next one");
    let bodies = cap.bodies.lock().unwrap().clone();
    assert_eq!(bodies[0]["system"], bodies[2]["system"], "snapshot frozen within the session");
    let second = run_agent(args(&url, dir.path())).await.unwrap();
    assert_eq!(second.memory_ids.len(), 1);
    let sys = cap.bodies.lock().unwrap()[3]["system"].to_string();
    assert!(sys.contains("always run make lint") && sys.contains("project-memory"), "{sys}");
}

#[tokio::test]
async fn network_sessions_are_not_surfaced_by_memory_search() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let (url, cap) = serve(vec![
        text_response("a1", "fetched the quokka page"), text_response("a2", "verified"),
        tool_response("b1", "s1", "memory_search", json!({"query": "quokka"})), text_response("b2", "x"), text_response("b3", "verified"),
    ]).await;
    let mut first = args(&url, dir.path());
    first.task = "read about quokka online".into();
    first.network = true;
    run_agent(first).await.unwrap();
    run_agent(args(&url, dir.path())).await.unwrap();
    let seen = cap.bodies.lock().unwrap()[3]["messages"].to_string();
    assert!(seen.contains("0 matches"), "content from a network session must not reach other sessions: {seen}");
}

#[tokio::test]
async fn network_taint_is_recorded_per_run_and_carried_through_handoff() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let (url, cap) = serve(vec![
        text_response("a1", "offline start"), text_response("a2", "verified"),
        text_response("b1", "now online wombat"), text_response("b2", "verified"),
        text_response("s", "SUMMARY wombat"), text_response("c1", "handoff"), text_response("c2", "verified"),
        tool_response("d1", "q", "memory_search", json!({"query": "wombat"})), text_response("d2", "x"), text_response("d3", "verified"),
    ]).await;
    let first = run_agent(args(&url, dir.path())).await.unwrap();
    let mut cont = args(&url, dir.path());
    cont.continue_session = Some(first.session.clone());
    cont.no_sandbox = true; // unsandboxed = unconfined network → tainted
    cont.task = "check the wombat docs".into();
    run_agent(cont).await.unwrap();
    let mut ho = args(&url, dir.path());
    ho.handoff_from = Some(first.session.clone());
    ho.task = "continue".into();
    run_agent(ho).await.unwrap();
    run_agent(args(&url, dir.path())).await.unwrap();
    let seen = cap.bodies.lock().unwrap()[8]["messages"].to_string();
    assert!(seen.contains("0 matches"), "tainted session (continued unsandboxed) and its handoff must be excluded: {seen}");
}

#[tokio::test]
async fn continuing_a_tainted_session_cannot_write_memory() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let (url, cap) = serve(vec![
        text_response("a1", "online work"), text_response("a2", "verified"),
        tool_response("b1", "m", "memory", json!({"action": "add", "kind": "rule", "text": "use make"})), text_response("b2", "x"), text_response("b3", "verified"),
    ]).await;
    let mut first = args(&url, dir.path());
    first.no_sandbox = true;
    let s1 = run_agent(first).await.unwrap();
    let mut cont = args(&url, dir.path()); // sandbox on this time
    cont.continue_session = Some(s1.session);
    run_agent(cont).await.unwrap();
    let result = cap.bodies.lock().unwrap()[3]["messages"].to_string();
    assert!(result.contains("memory writes are disabled"), "taint must carry over --continue: {result}");
}

#[tokio::test]
async fn max_usd_requires_a_known_price() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let mut a = args("http://127.0.0.1:1", dir.path());
    a.provider = Some("anthropic".into());
    a.model = Some("some-unpriced-model".into());
    a.max_usd = Some(1.0);
    let err = run_agent(a).await.unwrap_err();
    assert!(err.contains("price"), "a USD cap must not be silently unenforced: {err}");
}

#[tokio::test]
async fn chat_providers_default_to_effort_off() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let chunk = |t: &str| json!({"id":"c","choices":[{"index":0,"delta":{"content":t},"finish_reason":"stop"}]});
    let (url, cap) = serve(vec![oai(&[chunk("a")]), oai(&[chunk("b")])]).await;
    let mut a = args(&url, dir.path());
    a.provider = Some("openai".into());
    a.model = Some("some-model".into());
    run_agent(a).await.unwrap();
    let body = cap.bodies.lock().unwrap()[0].clone();
    assert!(body.get("reasoning_effort").is_none(), "no reasoning_effort unless --effort is given: {body}");
}
