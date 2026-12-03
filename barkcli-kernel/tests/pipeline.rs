use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use barkcli_kernel::bus::Bus;
use barkcli_kernel::cancel::{CancelCause, CancelScope};
use barkcli_kernel::event::ToolStatus;
use barkcli_kernel::log::EventLog;
use barkcli_kernel::pipeline::*;
use barkcli_kernel::registry::{Disposer, Registry};
use barkcli_kernel::spill::Spill;
use barkcli_kernel::tool::{BoxFut, Tool, ToolCall};
use barkcli_kernel::writer::LogWriter;
use proptest::prelude::*;
use serde_json::{json, Value};

struct FnTool<F: Fn(&Value) -> Result<String, String> + Send + Sync> {
    name: &'static str,
    f: F,
}

/// Passing the closure through a function lets Rust infer its higher-ranked `Fn(&Value)` signature.
fn fn_tool<F>(name: &'static str, f: F) -> Arc<dyn Tool>
where
    F: Fn(&Value) -> Result<String, String> + Send + Sync + 'static,
{
    Arc::new(FnTool { name, f })
}

impl<F: Fn(&Value) -> Result<String, String> + Send + Sync> Tool for FnTool<F> {
    fn name(&self) -> &str {
        self.name
    }
    fn call<'a>(&'a self, args: &'a Value, _s: &'a CancelScope) -> BoxFut<'a, Result<String, String>> {
        let r = (self.f)(args);
        Box::pin(async move { r })
    }
}

struct SlowTool(Arc<AtomicBool>);
impl Tool for SlowTool {
    fn name(&self) -> &str {
        "slow"
    }
    fn call<'a>(&'a self, _a: &'a Value, _s: &'a CancelScope) -> BoxFut<'a, Result<String, String>> {
        let ran = Arc::clone(&self.0);
        Box::pin(async move {
            ran.store(true, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok("late".into())
        })
    }
}

struct PanicTool;
impl Tool for PanicTool {
    fn name(&self) -> &str {
        "panic"
    }
    fn call<'a>(&'a self, _a: &'a Value, _s: &'a CancelScope) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async { panic!("boom") })
    }
}

/// Reads the log during execution to prove tool/call was durable first.
struct ProbeTool {
    db: PathBuf,
    saw_call: Arc<AtomicBool>,
}
impl Tool for ProbeTool {
    fn name(&self) -> &str {
        "probe"
    }
    fn call<'a>(&'a self, _a: &'a Value, _s: &'a CancelScope) -> BoxFut<'a, Result<String, String>> {
        let events = EventLog::open_read_only(&self.db).unwrap().read("s", 0, usize::MAX).unwrap();
        self.saw_call.store(events.iter().any(|e| e.kind == "tool/call"), Ordering::SeqCst);
        Box::pin(async { Ok("probed".into()) })
    }
}

struct FixedPolicy(fn() -> PolicyDecision);
impl Policy for FixedPolicy {
    fn decide(&self, _c: &ToolCall) -> PolicyDecision {
        (self.0)()
    }
}
struct FixedApprover(bool);
impl Approver for FixedApprover {
    fn approve<'a>(&'a self, _c: &'a ToolCall) -> BoxFut<'a, bool> {
        let v = self.0;
        Box::pin(async move { v })
    }
}
struct FixedGuard(bool);
impl Guard for FixedGuard {
    fn check(&self, _c: &ToolCall) -> GuardVerdict {
        if self.0 { GuardVerdict::Deny { reason: "nope".into() } } else { GuardVerdict::Abstain }
    }
}
struct FixedSandbox(Enforcement);
impl Sandbox for FixedSandbox {
    fn enforcement(&self) -> Enforcement {
        self.0
    }
}

struct Harness {
    _dir: tempfile::TempDir,
    db: PathBuf,
    registry: Arc<Registry>,
    writer: LogWriter,
    disposers: Vec<Disposer>,
}

fn harness() -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("e.sqlite");
    let (writer, _h) = LogWriter::spawn(EventLog::open(&db).unwrap(), vec![], Bus::new(64)).unwrap();
    Harness { _dir: dir, db, registry: Registry::new(), writer, disposers: Vec::new() }
}

impl Harness {
    fn add(&mut self, tool: Arc<dyn Tool>) {
        self.disposers.push(self.registry.register(tool).unwrap());
    }
    fn pipeline(&self, policy: PolicyDecision, approver: Option<bool>, guards: Vec<bool>, enforcement: Enforcement, ceiling: SessionCeiling) -> ToolPipeline {
        let policy: Arc<dyn Policy> = match policy {
            PolicyDecision::Allow => Arc::new(FixedPolicy(|| PolicyDecision::Allow)),
            PolicyDecision::Ask => Arc::new(FixedPolicy(|| PolicyDecision::Ask)),
            PolicyDecision::Deny { .. } => Arc::new(FixedPolicy(|| PolicyDecision::Deny { reason: "policy".into() })),
        };
        ToolPipeline::new(PipelineParts {
            registry: Arc::clone(&self.registry),
            policy,
            approver: approver.map(|v| Arc::new(FixedApprover(v)) as Arc<dyn Approver>),
            guards: guards.into_iter().map(|d| Arc::new(FixedGuard(d)) as Arc<dyn Guard>).collect(),
            sandbox: Arc::new(FixedSandbox(enforcement)),
            ceiling,
            spill: Spill::new(self.db.parent().unwrap().join("spill")),
            writer: self.writer.clone(),
            session: "s".into(),
        })
    }
    fn kinds(&self) -> Vec<String> {
        EventLog::open_read_only(&self.db).unwrap().read("s", 0, usize::MAX).unwrap().into_iter().map(|e| e.kind).collect()
    }
}

fn ceiling() -> SessionCeiling {
    SessionCeiling::new(None, false, Duration::from_secs(5), 1_000)
}

fn call(name: &str) -> ToolCall {
    ToolCall { call_id: format!("c-{name}"), name: name.into(), arguments: json!({"x": 1}) }
}

fn echo() -> Arc<dyn Tool> {
    fn_tool("echo", |a| Ok(a.to_string()))
}

#[tokio::test]
async fn allowed_call_is_logged_before_and_after() {
    let mut h = harness();
    let saw = Arc::new(AtomicBool::new(false));
    h.add(Arc::new(ProbeTool { db: h.db.clone(), saw_call: Arc::clone(&saw) }));
    let p = h.pipeline(PolicyDecision::Allow, None, vec![], Enforcement::Full, ceiling());
    let r = p.call(call("probe"), &CancelScope::root()).await.unwrap();
    assert_eq!((r.status, r.is_error, r.content.as_str()), (ToolStatus::Ok, false, "probed"));
    assert!(saw.load(Ordering::SeqCst), "tool/call must be durable before the tool runs");
    assert_eq!(h.kinds(), vec!["tool/call", "tool/result"]);
}

#[tokio::test]
async fn ask_without_approver_denies_and_with_approval_runs() {
    let mut h = harness();
    h.add(echo());
    let denied = h.pipeline(PolicyDecision::Ask, None, vec![], Enforcement::Full, ceiling()).call(call("echo"), &CancelScope::root()).await.unwrap();
    assert!(denied.is_error && denied.content.contains("approval"), "{}", denied.content);
    let refused = h.pipeline(PolicyDecision::Ask, Some(false), vec![], Enforcement::Full, ceiling()).call(call("echo"), &CancelScope::root()).await.unwrap();
    assert!(refused.is_error);
    let ok = h.pipeline(PolicyDecision::Ask, Some(true), vec![], Enforcement::Full, ceiling()).call(call("echo"), &CancelScope::root()).await.unwrap();
    assert!(!ok.is_error);
}

#[tokio::test]
async fn policy_deny_and_allowlist_ceiling() {
    let mut h = harness();
    h.add(echo());
    let r = h.pipeline(PolicyDecision::Deny { reason: String::new() }, None, vec![], Enforcement::Full, ceiling()).call(call("echo"), &CancelScope::root()).await.unwrap();
    assert!(r.is_error && r.content.contains("policy"));
    let only_read = SessionCeiling::new(Some(BTreeSet::from(["read".to_string()])), false, Duration::from_secs(5), 1_000);
    let r = h.pipeline(PolicyDecision::Allow, None, vec![], Enforcement::Full, only_read).call(call("echo"), &CancelScope::root()).await.unwrap();
    assert!(r.is_error && r.content.contains("allowlist"));
}

#[tokio::test]
async fn sandbox_unavailable_fails_closed_unless_authorized() {
    let mut h = harness();
    h.add(echo());
    let r = h.pipeline(PolicyDecision::Allow, None, vec![], Enforcement::None, ceiling()).call(call("echo"), &CancelScope::root()).await.unwrap();
    assert!(r.is_error && r.content.contains("sandbox"));
    let authorized = SessionCeiling::new(None, true, Duration::from_secs(5), 1_000);
    let r = h.pipeline(PolicyDecision::Allow, None, vec![], Enforcement::None, authorized).call(call("echo"), &CancelScope::root()).await.unwrap();
    assert!(!r.is_error);
}

#[tokio::test]
async fn panic_becomes_error_result() {
    let mut h = harness();
    h.add(Arc::new(PanicTool));
    let r = h.pipeline(PolicyDecision::Allow, None, vec![], Enforcement::Full, ceiling()).call(call("panic"), &CancelScope::root()).await.unwrap();
    assert!(r.is_error && r.content.contains("panicked"));
    assert_eq!(h.kinds(), vec!["tool/call", "tool/result"]);
}

#[tokio::test]
async fn cancellation_before_and_during_dispatch() {
    let mut h = harness();
    let ran = Arc::new(AtomicBool::new(false));
    h.add(Arc::new(SlowTool(Arc::clone(&ran))));
    let p = h.pipeline(PolicyDecision::Allow, None, vec![], Enforcement::Full, ceiling());
    let pre = CancelScope::root();
    pre.cancel(CancelCause::User);
    let r = p.call(call("slow"), &pre).await.unwrap();
    assert_eq!(r.status, ToolStatus::AbortedBeforeDispatch);
    assert!(!ran.load(Ordering::SeqCst), "a tool cancelled before dispatch must not run");

    let scope = CancelScope::root();
    let canceller = scope.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        canceller.cancel(CancelCause::User);
    });
    let r = p.call(call("slow"), &scope).await.unwrap();
    assert_eq!(r.status, ToolStatus::Aborted);
}

#[tokio::test]
async fn timeout_returns_error_result() {
    let mut h = harness();
    h.add(Arc::new(SlowTool(Arc::new(AtomicBool::new(false)))));
    let short = SessionCeiling::new(None, false, Duration::from_millis(50), 1_000);
    let r = h.pipeline(PolicyDecision::Allow, None, vec![], Enforcement::Full, short).call(call("slow"), &CancelScope::root()).await.unwrap();
    assert!(r.is_error && r.content.contains("timed out"));
}

#[tokio::test]
async fn oversize_output_is_spilled_with_head_tail() {
    let mut h = harness();
    let big = "a".repeat(3_000) + &"z".repeat(3_000);
    let big_clone = big.clone();
    h.add(fn_tool("big", move |_| Ok(big_clone.clone())));
    let r = h.pipeline(PolicyDecision::Allow, None, vec![], Enforcement::Full, ceiling()).call(call("big"), &CancelScope::root()).await.unwrap();
    let loc = r.spill_locator.clone().expect("spilled");
    assert!(r.content.starts_with('a') && r.content.ends_with('z'));
    assert!(r.content.contains("bytes omitted") && r.content.contains(&loc));
    let spill = Spill::new(h.db.parent().unwrap().join("spill"));
    assert_eq!(spill.read(&loc).unwrap(), big);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn guards_are_deny_only(guards in prop::collection::vec(any::<bool>(), 0..6)) {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let mut h = harness();
            h.add(echo());
            let any_deny = guards.iter().any(|d| *d);
            let r = h.pipeline(PolicyDecision::Allow, None, guards.clone(), Enforcement::Full, ceiling())
                .call(call("echo"), &CancelScope::root()).await.unwrap();
            prop_assert_eq!(r.is_error, any_deny);
            // A guard can never turn a policy denial into an allow.
            let r = h.pipeline(PolicyDecision::Deny { reason: String::new() }, None, guards, Enforcement::Full, ceiling())
                .call(call("echo"), &CancelScope::root()).await.unwrap();
            prop_assert!(r.is_error);
            Ok::<(), TestCaseError>(())
        })?;
    }
}

struct NeverApprover;
impl Approver for NeverApprover {
    fn approve<'a>(&'a self, _c: &'a ToolCall) -> BoxFut<'a, bool> {
        Box::pin(std::future::pending())
    }
}

fn pipeline_with_approver(h: &Harness, approver: Arc<dyn Approver>, ceiling: SessionCeiling) -> ToolPipeline {
    ToolPipeline::new(PipelineParts {
        registry: Arc::clone(&h.registry),
        policy: Arc::new(FixedPolicy(|| PolicyDecision::Ask)),
        approver: Some(approver),
        guards: vec![],
        sandbox: Arc::new(FixedSandbox(Enforcement::Full)),
        ceiling,
        spill: Spill::new(h.db.parent().unwrap().join("spill")),
        writer: h.writer.clone(),
        session: "s".into(),
    })
}

#[tokio::test]
async fn unanswered_approval_is_a_denial_and_respects_cancellation() {
    let mut h = harness();
    h.add(echo());
    let short = SessionCeiling::new(None, false, Duration::from_millis(100), 1_000);
    let p = pipeline_with_approver(&h, Arc::new(NeverApprover), short);
    let r = tokio::time::timeout(Duration::from_secs(5), p.call(call("echo"), &CancelScope::root())).await.expect("hung on approval").unwrap();
    assert!(r.is_error && r.content.contains("approval"), "{}", r.content);

    let long = SessionCeiling::new(None, false, Duration::from_secs(60), 1_000);
    let p = pipeline_with_approver(&h, Arc::new(NeverApprover), long);
    let scope = CancelScope::root();
    let canceller = scope.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        canceller.cancel(CancelCause::User);
    });
    let r = tokio::time::timeout(Duration::from_secs(5), p.call(call("echo"), &scope)).await.expect("cancel ignored during approval").unwrap();
    assert_eq!(r.status, ToolStatus::AbortedBeforeDispatch);
}

#[tokio::test]
async fn dispose_cancels_in_flight_calls() {
    let mut h = harness();
    let ran = Arc::new(AtomicBool::new(false));
    let disposer = h.registry.register(Arc::new(SlowTool(Arc::clone(&ran)))).unwrap();
    let p = Arc::new(h.pipeline(PolicyDecision::Allow, None, vec![], Enforcement::Full, SessionCeiling::new(None, false, Duration::from_secs(60), 1_000)));
    let p2 = Arc::clone(&p);
    let call_task = tokio::spawn(async move { p2.call(call("slow"), &CancelScope::root()).await.unwrap() });
    while !ran.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::timeout(Duration::from_secs(5), disposer.dispose()).await.expect("dispose waited for a 30s tool instead of cancelling it");
    let r = call_task.await.unwrap();
    assert_eq!(r.status, ToolStatus::Aborted);
    let _ = &mut h.disposers;
}

#[tokio::test]
async fn partial_enforcement_refuses_unless_allowed() {
    let mut h = harness();
    h.add(echo());
    let r = h.pipeline(PolicyDecision::Allow, None, vec![], Enforcement::Partial, ceiling()).call(call("echo"), &CancelScope::root()).await.unwrap();
    assert!(r.is_error && r.content.contains("partial"), "{}", r.content);
    let allowed = ceiling().with_partial_allowed(true);
    let r = h.pipeline(PolicyDecision::Allow, None, vec![], Enforcement::Partial, allowed).call(call("echo"), &CancelScope::root()).await.unwrap();
    assert!(!r.is_error);
}
