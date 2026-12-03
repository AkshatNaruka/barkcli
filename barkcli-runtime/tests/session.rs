use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use barkcli_kernel::budget::BudgetLimits;
use barkcli_kernel::bus::Bus;
use barkcli_kernel::cancel::{CancelCause, CancelScope};
use barkcli_kernel::event::{CoreEvent, TurnEndReason, Usage};
use barkcli_kernel::log::EventLog;
use barkcli_kernel::retry::{FailureCode, LlmFailure, RetryPolicy};
use barkcli_kernel::tool::BoxFut;
use barkcli_kernel::writer::LogWriter;
use barkcli_runtime::model::*;
use barkcli_runtime::provider::{Delta, Provider};
use barkcli_runtime::sandbox::{OsSandbox, SandboxPolicy};
use barkcli_runtime::context::ContextConfig;
use barkcli_runtime::session::{NativeSession, SessionConfig, Toolset, VERIFY_NUDGE};
use serde_json::json;

type Script = VecDeque<Result<ModelResponse, LlmFailure>>;

#[derive(Clone, Default)]
struct Scripted {
    script: Arc<Mutex<Script>>,
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    delay: Option<Duration>,
    /// Answer for tool-less (summary) requests; None = use the script.
    summary: Option<Result<String, ()>>,
    summary_requests: Arc<Mutex<Vec<ModelRequest>>>,
}

impl Scripted {
    fn new(items: Vec<Result<ModelResponse, LlmFailure>>) -> Self {
        Self { script: Arc::new(Mutex::new(items.into())), ..Default::default() }
    }
}

impl Provider for Scripted {
    fn complete<'a>(&'a self, req: &'a ModelRequest, _d: &'a mut (dyn FnMut(Delta) + Send)) -> BoxFut<'a, Result<ModelResponse, LlmFailure>> {
        Box::pin(async move {
            if !req.allow_tools {
                if let Some(answer) = &self.summary {
                    self.summary_requests.lock().unwrap().push(req.clone());
                    return match answer {
                        Ok(t) => Ok(text(t)),
                        Err(()) => Err(LlmFailure { code: FailureCode::Auth, status: Some(401), retry_after_ms: None, request_id: None, message: "summary failed".into() }),
                    };
                }
            }
            self.requests.lock().unwrap().push(req.clone());
            if let Some(d) = self.delay {
                tokio::time::sleep(d).await;
            }
            self.script.lock().unwrap().pop_front().unwrap_or_else(|| Ok(text("fallback")))
        })
    }
}

fn usage() -> Usage {
    Usage { input_uncached: 100, input_cached: 900, output: 50 }
}

fn text(t: &str) -> ModelResponse {
    ModelResponse { request_id: Some("r".into()), content: vec![ContentBlock::Text { text: t.into() }], stop_reason: StopReason::EndTurn, usage: usage() }
}

fn tool(id: &str, name: &str, input: serde_json::Value, thinking: Option<(&str, &str)>) -> ModelResponse {
    let mut content = vec![];
    if let Some((t, s)) = thinking {
        content.push(ContentBlock::Thinking { thinking: t.into(), signature: s.into() });
    }
    content.push(ContentBlock::ToolUse { id: id.into(), name: name.into(), input });
    ModelResponse { request_id: Some("r".into()), content, stop_reason: StopReason::ToolUse, usage: usage() }
}

struct H {
    dir: tempfile::TempDir,
    root: std::path::PathBuf,
    db: std::path::PathBuf,
    writer: LogWriter,
}

fn h() -> H {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let db = dir.path().join("events.sqlite");
    let (writer, _) = LogWriter::spawn(EventLog::open(&db).unwrap(), vec![], Bus::new(64)).unwrap();
    H { dir, root, db, writer }
}

fn cfg(budget: BudgetLimits) -> SessionConfig {
    SessionConfig {
        context: ContextConfig::default(),
        session_id: "s1".into(),
        model: "deepseek-v4-flash".into(),
        effort: Effort::Max,
        max_tokens: 8192,
        budget,
        verify_rounds: 1,
        retry: RetryPolicy { base: Duration::from_millis(1), max_delay: Duration::from_millis(5), ..RetryPolicy::default() },
        system_prompt: "You are barkcli.".into(),
    }
}

fn session(h: &H, p: &Scripted, budget: BudgetLimits) -> NativeSession {
    session_with(h, p, cfg(budget))
}

fn session_with(h: &H, p: &Scripted, config: SessionConfig) -> NativeSession {
    let sandbox = Arc::new(OsSandbox::none(SandboxPolicy { writable_roots: vec![h.root.clone()], network: false, ..Default::default() }));
    let tools = Toolset::standard(h.root.clone(), sandbox, h.dir.path().join("spill"), true);
    NativeSession::new(config, Arc::new(p.clone()), h.writer.clone(), h.db.clone(), tools)
}

fn kinds(h: &H) -> Vec<String> {
    EventLog::open_read_only(&h.db).unwrap().read("s1", 0, usize::MAX).unwrap().into_iter().map(|e| e.kind).collect()
}

fn user_texts(req: &ModelRequest) -> Vec<String> {
    req.messages.iter().filter(|m| m.role == Role::User).flat_map(|m| m.content.iter()).filter_map(|b| match b {
        ContentBlock::Text { text } => Some(text.clone()),
        _ => None,
    }).collect()
}

#[tokio::test]
async fn completes_simple_turn_with_one_verify_round() {
    let h = h();
    let p = Scripted::new(vec![Ok(text("done?")), Ok(text("verified, done"))]);
    let mut s = session(&h, &p, BudgetLimits::default());
    let out = s.run_turn("say hi", &CancelScope::root()).await.unwrap();
    assert_eq!(out.reason, TurnEndReason::Completed);
    assert_eq!(out.final_text, "verified, done");
    assert_eq!(out.steps, 2);
    let reqs = p.requests.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2);
    assert!(user_texts(&reqs[1]).iter().any(|t| t == VERIFY_NUDGE), "exactly one verify nudge before accepting");
    let k = kinds(&h);
    let core: Vec<&String> = k.iter().filter(|x| !x.starts_with("plugin:")).collect();
    assert_eq!(core.first().map(|s| s.as_str()), Some("session/start"));
    assert_eq!(core.get(1).map(|s| s.as_str()), Some("turn/start"));
    assert!(k.contains(&"plugin:taint/network".to_string()), "unsandboxed sessions are tainted");
    assert_eq!(k.last().map(String::as_str), Some("turn/end"));
    assert_eq!(k.iter().filter(|x| *x == "assistant/attempt").count(), 2);
    assert!(k.contains(&"request/header".to_string()));
}

#[tokio::test]
async fn executes_tool_calls_and_feeds_results_back() {
    let h = h();
    let target = h.root.join("out.txt");
    let p = Scripted::new(vec![
        Ok(tool("t1", "write", json!({"path": target, "content": "hello"}), None)),
        Ok(text("wrote it")),
        Ok(text("verified")),
    ]);
    let mut s = session(&h, &p, BudgetLimits::default());
    let out = s.run_turn("write hello to out.txt", &CancelScope::root()).await.unwrap();
    assert_eq!(out.reason, TurnEndReason::Completed);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "hello");
    let reqs = p.requests.lock().unwrap().clone();
    let second = &reqs[1];
    let has_result = second.messages.iter().flat_map(|m| m.content.iter()).any(|b| matches!(b, ContentBlock::ToolResult { tool_use_id, is_error: false, .. } if tool_use_id == "t1"));
    assert!(has_result, "the tool result must be sent back on the next request");
    assert_eq!(second.tools.len(), 7, "fixed tool set");
    let k = kinds(&h);
    let call_at = k.iter().position(|x| x == "tool/call").unwrap();
    let result_at = k.iter().position(|x| x == "tool/result").unwrap();
    assert!(call_at < result_at);
}

#[tokio::test]
async fn thinking_is_replayed_verbatim_on_next_request() {
    let h = h();
    let p = Scripted::new(vec![
        Ok(tool("t1", "plan", json!({"items": [{"text": "a", "status": "in_progress"}]}), Some(("reasoning...", "SIG==")))),
        Ok(text("ok")),
        Ok(text("ok2")),
    ]);
    let mut s = session(&h, &p, BudgetLimits::default());
    s.run_turn("go", &CancelScope::root()).await.unwrap();
    let reqs = p.requests.lock().unwrap().clone();
    let assistant = reqs[1].messages.iter().find(|m| m.role == Role::Assistant).unwrap();
    assert_eq!(assistant.content[0], ContentBlock::Thinking { thinking: "reasoning...".into(), signature: "SIG==".into() });
    // The plan reaches the model through the (logged) plan tool result.
    let plan_result = reqs[1].messages.iter().flat_map(|m| m.content.iter()).any(|b| matches!(b, ContentBlock::ToolResult { content, .. } if content.contains("[>] a")));
    assert!(plan_result, "plan visible via its tool result");
}

#[tokio::test]
async fn retries_rate_limit_then_succeeds() {
    let h = h();
    let rl = LlmFailure { code: FailureCode::RateLimited, status: Some(429), retry_after_ms: None, request_id: None, message: "slow down".into() };
    let p = Scripted::new(vec![Err(rl), Ok(text("a")), Ok(text("b"))]);
    let mut s = session(&h, &p, BudgetLimits::default());
    let out = s.run_turn("go", &CancelScope::root()).await.unwrap();
    assert_eq!(out.reason, TurnEndReason::Completed);
    assert!(kinds(&h).contains(&"llm/retry".to_string()));
}

#[tokio::test]
async fn non_retryable_failure_ends_turn_with_error() {
    let h = h();
    let auth = LlmFailure { code: FailureCode::Auth, status: Some(401), retry_after_ms: None, request_id: None, message: "bad key".into() };
    let p = Scripted::new(vec![Err(auth)]);
    let mut s = session(&h, &p, BudgetLimits::default());
    let out = s.run_turn("go", &CancelScope::root()).await.unwrap();
    assert!(matches!(out.reason, TurnEndReason::Error { ref message } if message.contains("bad key")), "{:?}", out.reason);
}

#[tokio::test]
async fn budget_exhaustion_ends_turn_with_budget_reason() {
    let h = h();
    let target = h.root.join("x.txt");
    let looping: Vec<_> = (0..20).map(|i| Ok(tool(&format!("t{i}"), "write", json!({"path": target, "content": "x"}), None))).collect();
    let p = Scripted::new(looping);
    let mut s = session(&h, &p, BudgetLimits { total_tokens: Some(2_500), ..Default::default() });
    let out = s.run_turn("loop forever", &CancelScope::root()).await.unwrap();
    assert_eq!(out.reason, TurnEndReason::Budget);
    assert!(out.steps <= 3, "steps {}", out.steps);
}

#[tokio::test]
async fn cancellation_ends_turn_aborted() {
    let h = h();
    let mut p = Scripted::new(vec![Ok(text("slow"))]);
    p.delay = Some(Duration::from_secs(30));
    let mut s = session(&h, &p, BudgetLimits::default());
    let scope = CancelScope::root();
    let c = scope.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        c.cancel(CancelCause::User);
    });
    let out = tokio::time::timeout(Duration::from_secs(5), s.run_turn("go", &scope)).await.unwrap().unwrap();
    assert!(matches!(out.reason, TurnEndReason::Aborted { .. }), "{:?}", out.reason);
    assert_eq!(kinds(&h).last().map(String::as_str), Some("turn/end"));
}

#[tokio::test]
async fn steer_is_delivered_at_next_step() {
    let h = h();
    let target = h.root.join("s.txt");
    let p = Scripted::new(vec![Ok(tool("t1", "write", json!({"path": target, "content": "1"}), None)), Ok(text("a")), Ok(text("b"))]);
    let mut s = session(&h, &p, BudgetLimits::default());
    s.steer_handle().send("use tabs not spaces");
    s.run_turn("go", &CancelScope::root()).await.unwrap();
    let reqs = p.requests.lock().unwrap().clone();
    assert!(user_texts(&reqs[0]).iter().any(|t| t == "use tabs not spaces"), "steer delivered before the next model call");
}

#[tokio::test]
async fn max_tokens_without_tool_use_asks_to_continue() {
    let h = h();
    let mut cut = text("partial...");
    cut.stop_reason = StopReason::MaxTokens;
    let p = Scripted::new(vec![Ok(cut), Ok(text("rest")), Ok(text("verified"))]);
    let mut s = session(&h, &p, BudgetLimits::default());
    let out = s.run_turn("long answer", &CancelScope::root()).await.unwrap();
    assert_eq!(out.reason, TurnEndReason::Completed);
    assert_eq!(p.requests.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn crash_recovery_closers_then_continue() {
    let h = h();
    h.writer.append("s1", vec![
        CoreEvent::TurnStart { turn: 1 }.to_new().unwrap(),
        CoreEvent::UserMessage { text: "old".into() }.to_new().unwrap(),
        CoreEvent::StepStart { turn: 1, step: 1 }.to_new().unwrap(),
    ]).await.unwrap();
    let p = Scripted::new(vec![Ok(text("a")), Ok(text("b"))]);
    let mut s = session(&h, &p, BudgetLimits::default());
    s.recover().await.unwrap();
    let out = s.run_turn("new", &CancelScope::root()).await.unwrap();
    assert_eq!(out.reason, TurnEndReason::Completed);
    let k = kinds(&h);
    assert_eq!(k.iter().filter(|x| *x == "turn/end").count(), 2, "{k:?}");
}

fn assert_append_only(reqs: &[ModelRequest]) {
    for w in reqs.windows(2) {
        let (a, b) = (&w[0].messages, &w[1].messages);
        assert!(b.len() >= a.len(), "history shrank");
        let n = a.len();
        assert_eq!(&a[..n - 1], &b[..n - 1], "an earlier message changed between requests");
        let (last_a, same_b) = (&a[n - 1], &b[n - 1]);
        assert_eq!(last_a.role, same_b.role);
        assert_eq!(&last_a.content[..], &same_b.content[..last_a.content.len()], "the previous last message changed");
    }
}

#[tokio::test]
async fn requests_are_append_only_across_steps() {
    let h = h();
    let target = h.root.join("p.txt");
    let p = Scripted::new(vec![
        Ok(tool("t0", "plan", json!({"items": [{"text": "a", "status": "in_progress"}]}), None)),
        Ok(tool("t1", "write", json!({"path": target, "content": "1"}), None)),
        Ok(tool("t2", "write", json!({"path": target, "content": "2"}), None)),
        Ok(text("done")),
        Ok(text("verified")),
    ]);
    let mut s = session(&h, &p, BudgetLimits::default());
    s.run_turn("go", &CancelScope::root()).await.unwrap();
    let reqs = p.requests.lock().unwrap().clone();
    assert_eq!(reqs.len(), 5);
    assert_append_only(&reqs);
}

#[tokio::test]
async fn plan_is_recited_every_8_steps_not_every_step() {
    let h = h();
    let target = h.root.join("q.txt");
    let mut script = vec![Ok(tool("p", "plan", json!({"items": [{"text": "keep going", "status": "in_progress"}]}), None))];
    for i in 0..11 {
        script.push(Ok(tool(&format!("w{i}"), "write", json!({"path": target, "content": format!("{i}")}), None)));
    }
    script.push(Ok(text("done")));
    script.push(Ok(text("verified")));
    let p = Scripted::new(script);
    let mut s = session(&h, &p, BudgetLimits::default());
    s.run_turn("go", &CancelScope::root()).await.unwrap();
    let recitals = EventLog::open_read_only(&h.db).unwrap().read("s1", 0, usize::MAX).unwrap().into_iter()
        .filter(|e| e.kind == "user/message" && e.payload["text"].as_str().unwrap_or("").starts_with("<plan>"))
        .count();
    assert_eq!(recitals, 1, "one recital after 8 steps without a plan update");
    assert_append_only(&p.requests.lock().unwrap());
}

fn bash_steps(n: usize) -> Vec<Result<ModelResponse, LlmFailure>> {
    let mut v: Vec<_> = (0..n).map(|i| Ok(tool(&format!("b{i}"), "bash", json!({"command": format!("echo step{i}; seq 1 400")}), None))).collect();
    v.push(Ok(text("done")));
    v.push(Ok(text("verified")));
    v
}

fn count(h: &H, kind: &str) -> usize {
    EventLog::open_read_only(&h.db).unwrap().read("s1", 0, usize::MAX).unwrap().into_iter().filter(|e| e.kind == kind).count()
}

fn results(req: &ModelRequest) -> Vec<String> {
    req.messages.iter().flat_map(|m| m.content.iter()).filter_map(|b| match b {
        ContentBlock::ToolResult { content, .. } => Some(content.clone()),
        _ => None,
    }).collect()
}

#[tokio::test]
async fn mask_hides_old_results_keeps_recent_and_is_epoch_logged() {
    let h = h();
    let p = Scripted::new(bash_steps(12));
    let mut c = cfg(BudgetLimits::default());
    c.context = ContextConfig { mask_trigger_tokens: 1_500, keep_recent_steps: 2, compact_trigger_tokens: 10_000_000, min_steps_between_epochs: 3 };
    let mut s = session_with(&h, &p, c);
    let out = s.run_turn("run many commands", &CancelScope::root()).await.unwrap();
    assert_eq!(out.reason, TurnEndReason::Completed);
    let masks = count(&h, "context/mask");
    assert!((1..=4).contains(&masks), "masks logged in epochs, got {masks}");
    let last = p.requests.lock().unwrap().last().unwrap().clone();
    let r = results(&last);
    assert!(r.first().unwrap().starts_with("[tool output hidden"), "{}", r[0]);
    // keep_recent_steps counts every step (tool and text steps), so at the final
    // (verification) request the last tool result (step11) is still verbatim.
    assert!(r[r.len() - 1].contains("step11"), "the most recent result stays verbatim");
}

#[tokio::test]
async fn compaction_replaces_old_steps_with_summary_and_keeps_task() {
    let h = h();
    let mut p = Scripted::new(bash_steps(10));
    p.summary = Some(Ok("SUMMARY: ran echo/seq ten times".into()));
    let mut c = cfg(BudgetLimits::default());
    c.context = ContextConfig { mask_trigger_tokens: 1_000_000, keep_recent_steps: 2, compact_trigger_tokens: 3_000, min_steps_between_epochs: 3 };
    let mut s = session_with(&h, &p, c);
    let out = s.run_turn("THE ORIGINAL TASK", &CancelScope::root()).await.unwrap();
    assert_eq!(out.reason, TurnEndReason::Completed);
    assert!(count(&h, "compaction/summary") >= 1);
    let summary_req = p.summary_requests.lock().unwrap()[0].clone();
    assert!(summary_req.effort == Effort::Off);
    assert!(!summary_req.allow_tools, "summary requests forbid tool calls (tool_choice none)");
    assert_eq!(summary_req.tools.len(), 7, "tool definitions are still sent (history contains tool blocks)");
    let summarized = serde_json::to_string(&summary_req.messages).unwrap();
    assert!(summarized.contains("step0") && !summarized.contains("step9"), "only events up to the cut are summarized");
    let last = p.requests.lock().unwrap().last().unwrap().clone();
    let first_texts: Vec<String> = last.messages[0].content.iter().filter_map(|b| match b { ContentBlock::Text { text } => Some(text.clone()), _ => None }).collect();
    assert_eq!(first_texts[0], "THE ORIGINAL TASK");
    assert!(first_texts.iter().any(|t| t.contains("SUMMARY: ran echo/seq")));
    assert!(!results(&last).iter().any(|r| r.contains("step0")), "compacted steps are gone");
    // The summary call is charged to the turn like any other model call.
    let calls = p.requests.lock().unwrap().len() + p.summary_requests.lock().unwrap().len();
    assert_eq!(out.usage.output, 50 * calls as u64, "summary usage must be counted");
    let ev = EventLog::open_read_only(&h.db).unwrap().read("s1", 0, usize::MAX).unwrap().into_iter().find(|e| e.kind == "compaction/summary").unwrap();
    assert_eq!(ev.payload["usage"]["output"], 50, "compaction spend is auditable in the log");
}

#[tokio::test]
async fn compaction_failure_falls_back_to_masking() {
    let h = h();
    let mut p = Scripted::new(bash_steps(8));
    p.summary = Some(Err(()));
    let mut c = cfg(BudgetLimits::default());
    c.context = ContextConfig { mask_trigger_tokens: 1_500, keep_recent_steps: 2, compact_trigger_tokens: 1_600, min_steps_between_epochs: 3 };
    let mut s = session_with(&h, &p, c);
    let out = s.run_turn("go", &CancelScope::root()).await.unwrap();
    assert_eq!(out.reason, TurnEndReason::Completed);
    assert_eq!(count(&h, "compaction/summary"), 0);
    assert!(count(&h, "context/mask") >= 1);
}

#[tokio::test]
async fn session_start_logged_once_with_cwd() {
    let h = h();
    let p = Scripted::new(vec![Ok(text("a")), Ok(text("b")), Ok(text("c")), Ok(text("d"))]);
    let mut s = session(&h, &p, BudgetLimits::default());
    s.run_turn("one", &CancelScope::root()).await.unwrap();
    s.run_turn("two", &CancelScope::root()).await.unwrap();
    let starts: Vec<_> = EventLog::open_read_only(&h.db).unwrap().read("s1", 0, usize::MAX).unwrap().into_iter().filter(|e| e.kind == "session/start").collect();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].payload["cwd"], h.root.display().to_string());
}

#[tokio::test]
async fn continue_nudges_are_capped() {
    let h = h();
    let cut = || {
        let mut r = text("partial");
        r.stop_reason = StopReason::MaxTokens;
        Ok(r)
    };
    let p = Scripted::new((0..10).map(|_| cut()).collect());
    let mut s = session(&h, &p, BudgetLimits::default());
    let out = s.run_turn("endless", &CancelScope::root()).await.unwrap();
    assert_eq!(out.reason, TurnEndReason::MaxTokens);
    assert_eq!(p.requests.lock().unwrap().len(), 4, "1 call + 3 continue nudges");
}
