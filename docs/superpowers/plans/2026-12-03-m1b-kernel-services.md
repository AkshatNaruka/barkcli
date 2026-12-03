# M1b — Kernel Services (Retry, Budget, Registry, Tool Pipeline, Config, Protocol, Plugin Host) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Complete `barkcli-kernel` with the services every plugin goes through: a single retry owner, a budget ledger across sub-agent trees, a registry whose registrations are disposable, the sandbox-first deny-only tool pipeline with spill, layered config with provenance and a trust rule, generated wire-protocol schemas, and an out-of-process JSON-RPC plugin host.

**Architecture:** Each service is one focused module in `barkcli-kernel/src/`. The tool pipeline logs `tool/call` through the M1a `LogWriter` before any side effect and `tool/result` after; policy, approval, guards and sandbox are traits so M2 plugs in real implementations. Config and protocol are pure data; the plugin host speaks newline-delimited JSON-RPC 2.0 over stdio to child processes in their own process group.

**Tech Stack:** Rust 2021, tokio (process, time, macros), futures-util (`catch_unwind`), toml, schemars 1.x, ts-rs, libc (Unix process groups); dev: tempfile, proptest.

**Spec:** `docs/superpowers/specs/2026-12-03-best-in-class-harness-design.md` §3.4–§3.9, §7, §8. Evidence K9, K10, K12, K14–K16, K18 and §3 (plugin boundary, config) in `docs/research/2026-12-03-harness-evidence.md`.

**Depends on:** M1a merged (`barkcli-kernel` with `event`, `log`, `projection`, `writer`, `bus`, `cancel`).

## Global Constraints

- All M1a Global Constraints apply (no domain logic in the kernel, log is the only state, no panics in non-test code, workspace tests green).
- Tool pipeline order is fixed: log `tool/call` → cancelled? → ceiling allowlist → registry lookup → policy (allow/deny/ask) → approval (absent ⇒ deny) → guards (deny-only) → sandbox enforcement check → dispatch with timeout + cancellation + panic capture → bound/spill → log `tool/result`.
- Guards have no "allow" verdict (deny-only by construction).
- `Enforcement::None` refuses unless the session ceiling explicitly authorizes unsandboxed execution.
- The session ceiling is fixed at construction; no API may loosen it afterwards.
- Spill files: mode `0600`, `create_new` (exclusive), locator contains no path separators; a failed spill keeps output inline.
- Provider adapters never retry; `RetryPolicy` is the only retry owner (defaults: 2 retries, 500 ms base, 10 s cap, 10 % jitter); a durable `llm/retry` event precedes every sleep.
- Config precedence (low → high): defaults < profile < user < project < env (`BARKCLI_*`, `__` = `.`) < CLI flags. Arrays replace. An **untrusted** project layer may never loosen `sandbox.mode`, `approval.policy` or `network.allow`.
- Plugin protocol: JSON-RPC 2.0, one JSON object per line on stdout; stdout is reserved for protocol (any non-JSON line is a protocol error); stderr is logs. Handshake `hello` with integer `protocol_major` + capability list; unknown capabilities ignored; major mismatch rejected.
- Protocol schemas are generated from Rust types and committed; CI fails on drift.
- `barkcli-cli` change in Task 8 is an app surface: finish the plan with `bash scripts/deploy_mac_app.sh` (AGENTS.md).
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Skills to use

| When | Skill |
|---|---|
| Before starting | `superpowers:using-git-worktrees` (branch `feat/m1b-kernel-services`) |
| Every task | `superpowers:test-driven-development`, `rust-no-panic` |
| Tasks 4–5 | `barkcli-gate-hardening` (deny-by-default thinking), `security-review-barkcli` |
| Task 7 | `exec-and-process-safety` (process groups, no orphans) |
| Task 6 | `provider-adapter` (capability handshake conventions) |
| Before each "done" claim | `superpowers:verification-before-completion` |
| End of plan | `code-review` (high), `security-review-barkcli`, `superpowers:finishing-a-development-branch` |

## Review Focus

1. **A tool hangs or ignores cancellation** — the pipeline must still return (`timeout` → error result, cancel → `aborted`) and log a `tool/result`. → tests in Task 5.
2. **A tool panics** — the session survives; the model sees an `is_error` result. → test in Task 5.
3. **A cloned repo ships `.barkcli/config.toml` with `sandbox.mode = "off"`** — ignored with a warning unless the project is trusted. → test in Task 6.
4. **A plugin prints a debug line to stdout during the handshake** — rejected as a protocol error with the offending line, not misparsed. → test in Task 7.
5. **A plugin is unloaded while one of its tools is mid-call** — `dispose()` waits for the call to finish; new calls cannot find the tool. → test in Task 3.

---

### Task 1: Retry policy + `llm/retry` event

**Files:**
- Create: `barkcli-kernel/src/retry.rs`
- Modify: `barkcli-kernel/src/event.rs` (add variant + kind), `barkcli-kernel/src/lib.rs`

**Interfaces:**
- Produces: `enum FailureCode { RateLimited, Overloaded, Timeout, Network, ContextOverflow, Auth, InvalidRequest, Other }` with `is_retryable()`; `struct LlmFailure { code, status: Option<u16>, retry_after_ms: Option<u64>, request_id: Option<String>, message: String }`; `struct RetryPolicy { max_retries: u32, base: Duration, max_delay: Duration, jitter: f64 }` (`Default` = 2 / 500 ms / 10 s / 0.1); `enum RetryDecision { Retry { delay: Duration }, GiveUp }`; `RetryPolicy::decide(&self, retry_number: u32, failure: &LlmFailure, unit: f64) -> RetryDecision` (`retry_number` is 1 for the first retry; `unit` ∈ [0,1) supplies jitter so tests are deterministic). `CoreEvent::LlmRetry { attempt: u32, delay_ms: u64, failure: LlmFailure }` with kind `"llm/retry"`.

- [ ] **Step 1: Write the failing tests** — bottom of `retry.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn failure(code: FailureCode, retry_after_ms: Option<u64>) -> LlmFailure {
        LlmFailure { code, status: Some(429), retry_after_ms, request_id: Some("req-1".into()), message: "x".into() }
    }

    #[test]
    fn exponential_backoff_without_jitter() {
        let p = RetryPolicy { jitter: 0.0, ..RetryPolicy::default() };
        let f = failure(FailureCode::RateLimited, None);
        assert_eq!(p.decide(1, &f, 0.5), RetryDecision::Retry { delay: Duration::from_millis(500) });
        assert_eq!(p.decide(2, &f, 0.5), RetryDecision::Retry { delay: Duration::from_millis(1000) });
        assert_eq!(p.decide(3, &f, 0.5), RetryDecision::GiveUp);
    }

    #[test]
    fn non_retryable_codes_give_up_immediately() {
        let p = RetryPolicy::default();
        for code in [FailureCode::Auth, FailureCode::InvalidRequest, FailureCode::ContextOverflow, FailureCode::Other] {
            assert_eq!(p.decide(1, &failure(code, None), 0.5), RetryDecision::GiveUp, "{code:?}");
        }
    }

    #[test]
    fn retry_after_is_honored_but_capped() {
        let p = RetryPolicy { jitter: 0.0, ..RetryPolicy::default() };
        assert_eq!(p.decide(1, &failure(FailureCode::RateLimited, Some(3_000)), 0.5), RetryDecision::Retry { delay: Duration::from_secs(3) });
        assert_eq!(p.decide(1, &failure(FailureCode::RateLimited, Some(60_000)), 0.5), RetryDecision::Retry { delay: Duration::from_secs(10) });
    }

    #[test]
    fn jitter_stays_within_ten_percent() {
        let p = RetryPolicy::default();
        let f = failure(FailureCode::Overloaded, None);
        let RetryDecision::Retry { delay: lo } = p.decide(1, &f, 0.0) else { panic!() };
        let RetryDecision::Retry { delay: hi } = p.decide(1, &f, 0.999_999) else { panic!() };
        assert!(lo >= Duration::from_millis(450) && hi <= Duration::from_millis(550), "{lo:?} {hi:?}");
    }

    #[test]
    fn retry_event_round_trips() {
        let ev = crate::event::CoreEvent::LlmRetry { attempt: 1, delay_ms: 500, failure: failure(FailureCode::Timeout, None) };
        let ne = ev.to_new().unwrap();
        assert_eq!(ne.kind, "llm/retry");
        let logged = crate::event::Event { session_id: "s".into(), seq: 1, ts_ms: 0, kind: ne.kind, ver: ne.ver, ignorable: false, payload: ne.payload };
        assert_eq!(crate::event::CoreEvent::decode(&logged).unwrap(), Some(ev));
    }
}
```

Add `pub mod retry;` to `lib.rs`.

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel retry` — Expected: compile errors.

- [ ] **Step 3: Implement** — top of `retry.rs`:

```rust
//! The only retry owner (spec §3.6, evidence K12). Provider adapters make
//! exactly one attempt; callers log `llm/retry` before sleeping.

use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCode {
    RateLimited,
    Overloaded,
    Timeout,
    Network,
    ContextOverflow,
    Auth,
    InvalidRequest,
    Other,
}

impl FailureCode {
    pub fn is_retryable(self) -> bool {
        matches!(self, FailureCode::RateLimited | FailureCode::Overloaded | FailureCode::Timeout | FailureCode::Network)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmFailure {
    pub code: FailureCode,
    pub status: Option<u16>,
    pub retry_after_ms: Option<u64>,
    pub request_id: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub base: Duration,
    pub max_delay: Duration,
    pub jitter: f64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { max_retries: 2, base: Duration::from_millis(500), max_delay: Duration::from_secs(10), jitter: 0.1 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryDecision {
    Retry { delay: Duration },
    GiveUp,
}

impl RetryPolicy {
    pub fn decide(&self, retry_number: u32, failure: &LlmFailure, unit: f64) -> RetryDecision {
        if retry_number == 0 || retry_number > self.max_retries || !failure.code.is_retryable() {
            return RetryDecision::GiveUp;
        }
        let factor = 2u32.saturating_pow(retry_number - 1);
        let mut delay = self.base.saturating_mul(factor).min(self.max_delay);
        if let Some(ms) = failure.retry_after_ms {
            delay = delay.max(Duration::from_millis(ms)).min(self.max_delay);
            return RetryDecision::Retry { delay };
        }
        let unit = unit.clamp(0.0, 1.0);
        let scale = 1.0 + self.jitter * (2.0 * unit - 1.0);
        let jittered = delay.mul_f64(scale.max(0.0)).min(self.max_delay);
        RetryDecision::Retry { delay: jittered }
    }
}
```

In `event.rs` add to `CoreEvent`:
```rust
    #[serde(rename = "llm/retry")]
    LlmRetry { attempt: u32, delay_ms: u64, failure: crate::retry::LlmFailure },
```
and append `"llm/retry"` to `CORE_KINDS`. `CoreEvent` derives `PartialEq` only (not `Eq`) — `LlmFailure` derives both, fine.

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel` — Expected: all PASS (M1a + 5 new).

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): single-owner retry policy and durable llm/retry event

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 2: Budget ledger + price table

**Files:**
- Create: `barkcli-kernel/src/budget.rs`
- Modify: `barkcli-kernel/src/lib.rs`

**Interfaces:**
- Produces: `struct Price { usd_per_m_uncached: f64, usd_per_m_cached: f64, usd_per_m_output: f64 }` with `cost(&Usage) -> f64`; `struct PriceTable { pub version: String }` with `new(version)`, `insert(model, Price)`, `get(model) -> Option<Price>`; `struct BudgetLimits { usd: Option<f64>, total_tokens: Option<u64>, wall: Option<Duration> }` (Default = unlimited); `enum BudgetExceeded { Usd { spent: f64, limit: f64 }, Tokens { used: u64, limit: u64 }, Wall { elapsed_ms: u64, limit_ms: u64 } }`; `#[derive(Clone)] struct BudgetLedger` with `root(limits)`, `child(&self, limits) -> BudgetLedger`, `charge(&self, usage: &Usage, usd: f64)` (adds to self and every ancestor), `spent(&self) -> (f64, u64)`, `check(&self) -> Option<BudgetExceeded>` (self first, then ancestors).

- [ ] **Step 1: Write the failing tests** — bottom of `budget.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn usage(uncached: u64, cached: u64, output: u64) -> Usage {
        Usage { input_uncached: uncached, input_cached: cached, output }
    }

    #[test]
    fn price_math_per_million_tokens() {
        // DeepSeek V4.1 Flash list prices from the evidence ledger (§4): $0.15 miss, $0.003 hit, $0.60 output.
        let p = Price { usd_per_m_uncached: 0.15, usd_per_m_cached: 0.003, usd_per_m_output: 0.60 };
        let cost = p.cost(&usage(1_000_000, 10_000_000, 500_000));
        assert!((cost - (0.15 + 0.03 + 0.30)).abs() < 1e-9, "{cost}");
    }

    #[test]
    fn child_charges_roll_up_to_ancestors() {
        let root = BudgetLedger::root(BudgetLimits::default());
        let turn = root.child(BudgetLimits::default());
        let sub = turn.child(BudgetLimits::default());
        sub.charge(&usage(100, 50, 10), 0.5);
        turn.charge(&usage(1, 0, 0), 0.25);
        assert_eq!(sub.spent(), (0.5, 160));
        assert_eq!(turn.spent(), (0.75, 161));
        assert_eq!(root.spent(), (0.75, 161));
    }

    #[test]
    fn ancestor_limit_stops_descendants() {
        let root = BudgetLedger::root(BudgetLimits { usd: Some(1.0), ..Default::default() });
        let sub = root.child(BudgetLimits::default()).child(BudgetLimits::default());
        sub.charge(&usage(0, 0, 0), 0.6);
        assert_eq!(sub.check(), None);
        sub.charge(&usage(0, 0, 0), 0.6);
        assert!(matches!(sub.check(), Some(BudgetExceeded::Usd { limit, .. }) if limit == 1.0));
    }

    #[test]
    fn token_and_wall_limits() {
        let tokens = BudgetLedger::root(BudgetLimits { total_tokens: Some(100), ..Default::default() });
        tokens.charge(&usage(60, 30, 20), 0.0);
        assert!(matches!(tokens.check(), Some(BudgetExceeded::Tokens { used: 110, limit: 100 })));
        let wall = BudgetLedger::root(BudgetLimits { wall: Some(Duration::from_millis(1)), ..Default::default() });
        std::thread::sleep(Duration::from_millis(5));
        assert!(matches!(wall.check(), Some(BudgetExceeded::Wall { .. })));
    }

    #[test]
    fn price_table_lookup() {
        let mut t = PriceTable::new("2026-12-03");
        t.insert("deepseek-v4-flash", Price { usd_per_m_uncached: 0.15, usd_per_m_cached: 0.003, usd_per_m_output: 0.60 });
        assert!(t.get("deepseek-v4-flash").is_some());
        assert!(t.get("unknown").is_none());
        assert_eq!(t.version, "2026-12-03");
    }
}
```

Add `pub mod budget;` to `lib.rs`.

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel budget` — Expected: compile errors.

- [ ] **Step 3: Implement** — top of `budget.rs`:

```rust
//! Token / USD / wall-time budgets enforced across sub-agent trees (spec §3.7).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::event::Usage;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Price {
    pub usd_per_m_uncached: f64,
    pub usd_per_m_cached: f64,
    pub usd_per_m_output: f64,
}

impl Price {
    pub fn cost(&self, u: &Usage) -> f64 {
        (u.input_uncached as f64 * self.usd_per_m_uncached
            + u.input_cached as f64 * self.usd_per_m_cached
            + u.output as f64 * self.usd_per_m_output)
            / 1_000_000.0
    }
}

#[derive(Debug, Clone, Default)]
pub struct PriceTable {
    pub version: String,
    prices: HashMap<String, Price>,
}

impl PriceTable {
    pub fn new(version: impl Into<String>) -> Self {
        Self { version: version.into(), prices: HashMap::new() }
    }
    pub fn insert(&mut self, model: impl Into<String>, price: Price) {
        self.prices.insert(model.into(), price);
    }
    pub fn get(&self, model: &str) -> Option<Price> {
        self.prices.get(model).copied()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BudgetLimits {
    pub usd: Option<f64>,
    pub total_tokens: Option<u64>,
    pub wall: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BudgetExceeded {
    Usd { spent: f64, limit: f64 },
    Tokens { used: u64, limit: u64 },
    Wall { elapsed_ms: u64, limit_ms: u64 },
}

#[derive(Debug, Default, Clone, Copy)]
struct Spent {
    usd: f64,
    tokens: u64,
}

#[derive(Debug)]
struct Node {
    parent: Option<Arc<Node>>,
    limits: BudgetLimits,
    started: Instant,
    spent: Mutex<Spent>,
}

impl Node {
    fn spent(&self) -> Spent {
        self.spent.lock().map(|s| *s).unwrap_or_default()
    }

    fn exceeded(&self) -> Option<BudgetExceeded> {
        let s = self.spent();
        if let Some(limit) = self.limits.usd {
            if s.usd > limit {
                return Some(BudgetExceeded::Usd { spent: s.usd, limit });
            }
        }
        if let Some(limit) = self.limits.total_tokens {
            if s.tokens > limit {
                return Some(BudgetExceeded::Tokens { used: s.tokens, limit });
            }
        }
        if let Some(limit) = self.limits.wall {
            let elapsed = self.started.elapsed();
            if elapsed > limit {
                return Some(BudgetExceeded::Wall {
                    elapsed_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
                    limit_ms: u64::try_from(limit.as_millis()).unwrap_or(u64::MAX),
                });
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct BudgetLedger {
    node: Arc<Node>,
}

impl BudgetLedger {
    pub fn root(limits: BudgetLimits) -> Self {
        Self { node: Arc::new(Node { parent: None, limits, started: Instant::now(), spent: Mutex::new(Spent::default()) }) }
    }

    pub fn child(&self, limits: BudgetLimits) -> Self {
        Self {
            node: Arc::new(Node {
                parent: Some(Arc::clone(&self.node)),
                limits,
                started: Instant::now(),
                spent: Mutex::new(Spent::default()),
            }),
        }
    }

    pub fn charge(&self, usage: &Usage, usd: f64) {
        let tokens = usage.input_uncached + usage.input_cached + usage.output;
        let mut cur: Option<&Arc<Node>> = Some(&self.node);
        while let Some(node) = cur {
            if let Ok(mut s) = node.spent.lock() {
                s.usd += usd;
                s.tokens = s.tokens.saturating_add(tokens);
            }
            cur = node.parent.as_ref();
        }
    }

    pub fn spent(&self) -> (f64, u64) {
        let s = self.node.spent();
        (s.usd, s.tokens)
    }

    pub fn check(&self) -> Option<BudgetExceeded> {
        let mut cur: Option<&Arc<Node>> = Some(&self.node);
        while let Some(node) = cur {
            if let Some(ex) = node.exceeded() {
                return Some(ex);
            }
            cur = node.parent.as_ref();
        }
        None
    }
}
```

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel budget` — Expected: 5 PASS.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): budget ledger across sub-agent trees and price table

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 3: Tool trait + registry with disposers and quiescent unload

**Files:**
- Create: `barkcli-kernel/src/tool.rs`, `barkcli-kernel/src/registry.rs`
- Modify: `barkcli-kernel/Cargo.toml`, `barkcli-kernel/src/error.rs`, `barkcli-kernel/src/lib.rs`

**Interfaces:**
- Produces (tool.rs): `type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;` `struct ToolCall { call_id: String, name: String, arguments: serde_json::Value }`; `trait Tool: Send + Sync { fn name(&self) -> &str; fn call<'a>(&'a self, args: &'a Value, scope: &'a CancelScope) -> BoxFut<'a, std::result::Result<String, String>>; }` (`Err(message)` = model-visible error result).
- Produces (registry.rs): `struct Registry` with `Registry::new() -> Arc<Registry>`, `register(self: &Arc<Self>, tool: Arc<dyn Tool>) -> Result<Disposer>` (duplicate name ⇒ `KernelError::AlreadyRegistered`), `get(&self, name) -> Option<(Arc<dyn Tool>, InFlightGuard)>`, `names(&self) -> Vec<String>`; `Disposer::dispose(self)` (async: unregister, then wait until in-flight calls drop to zero); dropping a `Disposer` unregisters without waiting.
- Error: add `#[error("'{0}' is already registered")] AlreadyRegistered(String)` and `#[error("plugin: {0}")] Plugin(String)` to `KernelError`.

- [ ] **Step 1: Write the failing tests** — bottom of `registry.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::cancel::CancelScope;
    use crate::tool::{BoxFut, Tool};
    use serde_json::Value;
    use std::time::Duration;

    struct Named(&'static str);
    impl Tool for Named {
        fn name(&self) -> &str {
            self.0
        }
        fn call<'a>(&'a self, _args: &'a Value, _scope: &'a CancelScope) -> BoxFut<'a, std::result::Result<String, String>> {
            Box::pin(async { Ok("ok".to_string()) })
        }
    }

    #[test]
    fn register_get_and_reject_duplicates() {
        let r = Registry::new();
        let _d = r.register(Arc::new(Named("read"))).unwrap();
        assert!(r.get("read").is_some());
        assert!(matches!(r.register(Arc::new(Named("read"))), Err(KernelError::AlreadyRegistered(_))));
        assert_eq!(r.names(), vec!["read".to_string()]);
    }

    #[test]
    fn dropping_disposer_unregisters() {
        let r = Registry::new();
        let d = r.register(Arc::new(Named("read"))).unwrap();
        drop(d);
        assert!(r.get("read").is_none());
    }

    #[tokio::test]
    async fn dispose_waits_for_in_flight_calls() {
        let r = Registry::new();
        let d = r.register(Arc::new(Named("bash"))).unwrap();
        let (_tool, guard) = r.get("bash").unwrap();
        let released = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&released);
        let holder = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            drop(guard);
        });
        d.dispose().await;
        assert!(released.load(std::sync::atomic::Ordering::SeqCst), "dispose returned before the in-flight call finished");
        assert!(r.get("bash").is_none(), "new calls must not find a disposed tool");
        holder.await.unwrap();
    }
}
```

Add `pub mod tool; pub mod registry;` to `lib.rs`.

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel registry` — Expected: compile errors.

- [ ] **Step 3: Implement.** `barkcli-kernel/src/tool.rs`:

```rust
//! Tool contract shared by built-in, MCP and out-of-process tools.

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use crate::cancel::CancelScope;

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub call_id: String,
    pub name: String,
    pub arguments: Value,
}

pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    /// `Ok(content)` on success; `Err(message)` becomes a model-visible error result.
    /// Long-running tools should watch `scope` and stop promptly when cancelled.
    fn call<'a>(&'a self, args: &'a Value, scope: &'a CancelScope) -> BoxFut<'a, std::result::Result<String, String>>;
}
```

`barkcli-kernel/src/registry.rs`:

```rust
//! Registrations are reversible: every register returns a Disposer, and
//! dispose waits for in-flight calls to finish (spec §3.5, evidence K15).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use tokio::sync::Notify;

use crate::error::{KernelError, Result};
use crate::tool::Tool;

struct InFlight {
    count: AtomicUsize,
    idle: Notify,
}

pub struct InFlightGuard(Arc<InFlight>);

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if self.0.count.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.0.idle.notify_waiters();
        }
    }
}

struct Entry {
    tool: Arc<dyn Tool>,
    inflight: Arc<InFlight>,
}

#[derive(Default)]
pub struct Registry {
    tools: Mutex<HashMap<String, Entry>>,
}

impl Registry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        match self.tools.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub fn register(self: &Arc<Self>, tool: Arc<dyn Tool>) -> Result<Disposer> {
        let name = tool.name().to_string();
        let mut tools = self.lock();
        if tools.contains_key(&name) {
            return Err(KernelError::AlreadyRegistered(name));
        }
        let inflight = Arc::new(InFlight { count: AtomicUsize::new(0), idle: Notify::new() });
        tools.insert(name.clone(), Entry { tool, inflight: Arc::clone(&inflight) });
        Ok(Disposer { registry: Arc::downgrade(self), name: Some(name), inflight })
    }

    pub fn get(&self, name: &str) -> Option<(Arc<dyn Tool>, InFlightGuard)> {
        let tools = self.lock();
        let entry = tools.get(name)?;
        entry.inflight.count.fetch_add(1, Ordering::SeqCst);
        Some((Arc::clone(&entry.tool), InFlightGuard(Arc::clone(&entry.inflight))))
    }

    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.lock().keys().cloned().collect();
        names.sort();
        names
    }

    fn remove(&self, name: &str) {
        self.lock().remove(name);
    }
}

pub struct Disposer {
    registry: Weak<Registry>,
    name: Option<String>,
    inflight: Arc<InFlight>,
}

impl Disposer {
    /// Unregister, then wait until every in-flight call has finished.
    pub async fn dispose(mut self) {
        if let (Some(name), Some(reg)) = (self.name.take(), self.registry.upgrade()) {
            reg.remove(&name);
        }
        loop {
            // Created before the check: notify_waiters reaches futures created earlier.
            let notified = self.inflight.idle.notified();
            if self.inflight.count.load(Ordering::SeqCst) == 0 {
                break;
            }
            notified.await;
        }
    }
}

impl Drop for Disposer {
    fn drop(&mut self) {
        if let (Some(name), Some(reg)) = (self.name.take(), self.registry.upgrade()) {
            reg.remove(&name);
        }
    }
}
```

Add the two `KernelError` variants. No new dependency is needed for this task.

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel registry` — Expected: 3 PASS.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): tool contract and registry with disposers and quiescent unload

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 4: Spill store + head/tail bounding

**Files:**
- Create: `barkcli-kernel/src/spill.rs`
- Modify: `barkcli-kernel/src/lib.rs`

**Interfaces:**
- Produces: `struct Spill` with `Spill::new(dir: impl Into<PathBuf>)`, `save(&self, call_id: &str, content: &str) -> std::io::Result<String>` (returns locator: file name only, `0600`, `create_new`), `read(&self, locator: &str) -> std::io::Result<String>` (rejects locators containing `/`, `\\` or `..`); `fn head_tail(s: &str, keep_each: usize) -> (&str, &str)` (UTF-8 safe, non-overlapping).

- [ ] **Step 1: Write the failing tests** — bottom of `spill.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_read_round_trip_with_private_mode() {
        let dir = tempfile::tempdir().unwrap();
        let spill = Spill::new(dir.path().join("spill"));
        let loc = spill.save("call/1:x", "hello").unwrap();
        assert!(!loc.contains('/') && !loc.contains(':'), "{loc}");
        assert_eq!(spill.read(&loc).unwrap(), "hello");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("spill").join(&loc)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn read_rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let spill = Spill::new(dir.path());
        for bad in ["../etc/passwd", "a/b", "..", "a\\b"] {
            assert!(spill.read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn head_tail_is_utf8_safe_and_non_overlapping() {
        let s = "é".repeat(100); // 2 bytes per char
        let (h, t) = head_tail(&s, 51);
        assert!(h.len() <= 51 && t.len() <= 51);
        assert!(s.starts_with(h) && s.ends_with(t));
        let short = "abc";
        let (h, t) = head_tail(short, 10);
        assert_eq!(h, "abc");
        assert_eq!(t, "");
    }
}
```

Add `pub mod spill;` to `lib.rs`.

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel spill` — Expected: compile errors.

- [ ] **Step 3: Implement** — top of `spill.rs`:

```rust
//! Oversize tool output goes to disk; the model gets head+tail and a locator
//! (spec §3.4, evidence K14).

use std::fs::OpenOptions;
use std::io::{Error, ErrorKind, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct Spill {
    dir: PathBuf,
}

impl Spill {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn save(&self, call_id: &str, content: &str) -> std::io::Result<String> {
        std::fs::create_dir_all(&self.dir)?;
        let safe: String = call_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let locator = format!("{safe}-{nanos}-{}.txt", COUNTER.fetch_add(1, Ordering::Relaxed));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(self.dir.join(&locator))?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        Ok(locator)
    }

    pub fn read(&self, locator: &str) -> std::io::Result<String> {
        if locator.is_empty() || locator.contains('/') || locator.contains('\\') || locator.contains("..") {
            return Err(Error::new(ErrorKind::InvalidInput, "invalid spill locator"));
        }
        std::fs::read_to_string(self.dir.join(locator))
    }
}

/// First and last `keep_each` bytes, cut on char boundaries, never overlapping.
pub fn head_tail(s: &str, keep_each: usize) -> (&str, &str) {
    let mut h = keep_each.min(s.len());
    while h > 0 && !s.is_char_boundary(h) {
        h -= 1;
    }
    let mut t = s.len().saturating_sub(keep_each).max(h);
    while t < s.len() && !s.is_char_boundary(t) {
        t += 1;
    }
    (&s[..h], &s[t..])
}
```

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel spill` — Expected: 3 PASS.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): private spill store and UTF-8-safe head/tail bounding

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 5: Tool pipeline (policy → approval → deny-only guards → sandbox → dispatch → bound → log)

**Files:**
- Create: `barkcli-kernel/src/pipeline.rs`
- Modify: `barkcli-kernel/Cargo.toml` (add `futures-util = "0.3"`), `barkcli-kernel/src/lib.rs`
- Create: `barkcli-kernel/tests/pipeline.rs`

**Interfaces:**
- Consumes: `LogWriter` (M1a), `CancelScope` (M1a), `Registry`/`Tool`/`ToolCall` (Task 3), `Spill`/`head_tail` (Task 4), `CoreEvent::{ToolCall, ToolResult}`, `ToolStatus`.
- Produces:
  - `enum PolicyDecision { Allow, Deny { reason: String }, Ask }`; `trait Policy: Send + Sync { fn decide(&self, call: &ToolCall) -> PolicyDecision; }`
  - `trait Approver: Send + Sync { fn approve<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, bool>; }`
  - `enum GuardVerdict { Abstain, Deny { reason: String } }`; `trait Guard: Send + Sync { fn check(&self, call: &ToolCall) -> GuardVerdict; }`
  - `enum Enforcement { Full, Partial, None }`; `trait Sandbox: Send + Sync { fn enforcement(&self) -> Enforcement; }`
  - `struct SessionCeiling` built only via `SessionCeiling::new(allowed_tools: Option<BTreeSet<String>>, allow_unsandboxed: bool, timeout: Duration, max_inline_bytes: usize)`; read-only getters `allowed_tools()`, `allow_unsandboxed()`, `timeout()`, `max_inline_bytes()`.
  - `struct PipelineParts { pub registry: Arc<Registry>, pub policy: Arc<dyn Policy>, pub approver: Option<Arc<dyn Approver>>, pub guards: Vec<Arc<dyn Guard>>, pub sandbox: Arc<dyn Sandbox>, pub ceiling: SessionCeiling, pub spill: Spill, pub writer: LogWriter, pub session: SessionId }`
  - `struct ToolResultRecord { pub call_id: String, pub content: String, pub is_error: bool, pub status: ToolStatus, pub spill_locator: Option<String> }`
  - `ToolPipeline::new(parts: PipelineParts) -> ToolPipeline`; `async fn call(&self, call: ToolCall, scope: &CancelScope) -> Result<ToolResultRecord>`.

- [ ] **Step 1: Write the failing tests** — `barkcli-kernel/tests/pipeline.rs`:

```rust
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
```

Add `pub mod pipeline;` to `lib.rs`; add `futures-util = "0.3"` to `[dependencies]`.

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel --test pipeline` — Expected: compile errors.

- [ ] **Step 3: Implement** `barkcli-kernel/src/pipeline.rs`:

```rust
//! The one path every tool call takes (spec §3.4; evidence K9, K10, K14, K16).

use std::collections::BTreeSet;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures_util::FutureExt;

use crate::cancel::CancelScope;
use crate::error::Result;
use crate::event::{CoreEvent, SessionId, ToolStatus};
use crate::registry::Registry;
use crate::spill::{head_tail, Spill};
use crate::tool::{BoxFut, ToolCall};
use crate::writer::LogWriter;

pub enum PolicyDecision {
    Allow,
    Deny { reason: String },
    Ask,
}

pub trait Policy: Send + Sync {
    fn decide(&self, call: &ToolCall) -> PolicyDecision;
}

pub trait Approver: Send + Sync {
    fn approve<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, bool>;
}

/// There is deliberately no `Allow`: a guard can only deny or abstain.
pub enum GuardVerdict {
    Abstain,
    Deny { reason: String },
}

pub trait Guard: Send + Sync {
    fn check(&self, call: &ToolCall) -> GuardVerdict;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enforcement {
    Full,
    Partial,
    None,
}

pub trait Sandbox: Send + Sync {
    fn enforcement(&self) -> Enforcement;
}

/// Security ceiling fixed at session start. No setters: it cannot be loosened.
#[derive(Debug, Clone)]
pub struct SessionCeiling {
    allowed_tools: Option<BTreeSet<String>>,
    allow_unsandboxed: bool,
    timeout: Duration,
    max_inline_bytes: usize,
}

impl SessionCeiling {
    pub fn new(allowed_tools: Option<BTreeSet<String>>, allow_unsandboxed: bool, timeout: Duration, max_inline_bytes: usize) -> Self {
        Self { allowed_tools, allow_unsandboxed, timeout, max_inline_bytes: max_inline_bytes.max(64) }
    }
    pub fn allowed_tools(&self) -> Option<&BTreeSet<String>> {
        self.allowed_tools.as_ref()
    }
    pub fn allow_unsandboxed(&self) -> bool {
        self.allow_unsandboxed
    }
    pub fn timeout(&self) -> Duration {
        self.timeout
    }
    pub fn max_inline_bytes(&self) -> usize {
        self.max_inline_bytes
    }
}

pub struct PipelineParts {
    pub registry: Arc<Registry>,
    pub policy: Arc<dyn Policy>,
    pub approver: Option<Arc<dyn Approver>>,
    pub guards: Vec<Arc<dyn Guard>>,
    pub sandbox: Arc<dyn Sandbox>,
    pub ceiling: SessionCeiling,
    pub spill: Spill,
    pub writer: LogWriter,
    pub session: SessionId,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolResultRecord {
    pub call_id: String,
    pub content: String,
    pub is_error: bool,
    pub status: ToolStatus,
    pub spill_locator: Option<String>,
}

impl ToolResultRecord {
    fn error(call_id: &str, content: String, status: ToolStatus) -> Self {
        Self { call_id: call_id.to_string(), content, is_error: true, status, spill_locator: None }
    }
}

pub struct ToolPipeline {
    parts: PipelineParts,
}

impl ToolPipeline {
    pub fn new(parts: PipelineParts) -> Self {
        Self { parts }
    }

    pub async fn call(&self, call: ToolCall, scope: &CancelScope) -> Result<ToolResultRecord> {
        let arguments = serde_json::to_string(&call.arguments)?;
        let logged = CoreEvent::ToolCall { call_id: call.call_id.clone(), name: call.name.clone(), arguments };
        self.parts.writer.append(self.parts.session.clone(), vec![logged.to_new()?]).await?;
        let record = self.decide_and_run(&call, scope).await;
        let result = CoreEvent::ToolResult {
            call_id: record.call_id.clone(),
            content: record.content.clone(),
            is_error: record.is_error,
            status: record.status,
        };
        self.parts.writer.append(self.parts.session.clone(), vec![result.to_new()?]).await?;
        Ok(record)
    }

    async fn decide_and_run(&self, call: &ToolCall, scope: &CancelScope) -> ToolResultRecord {
        let id = call.call_id.as_str();
        let deny = |msg: String| ToolResultRecord::error(id, msg, ToolStatus::Error);
        if scope.is_cancelled() {
            return ToolResultRecord::error(id, "aborted before dispatch".into(), ToolStatus::AbortedBeforeDispatch);
        }
        if let Some(allowed) = self.parts.ceiling.allowed_tools() {
            if !allowed.contains(&call.name) {
                return deny(format!("denied: tool '{}' is outside this session's allowlist", call.name));
            }
        }
        let Some((tool, _inflight)) = self.parts.registry.get(&call.name) else {
            return deny(format!("unknown tool '{}'", call.name));
        };
        match self.parts.policy.decide(call) {
            PolicyDecision::Allow => {}
            PolicyDecision::Deny { reason } => return deny(format!("denied by policy: {reason}")),
            PolicyDecision::Ask => {
                let approved = match &self.parts.approver {
                    Some(approver) => approver.approve(call).await,
                    None => false,
                };
                if !approved {
                    return deny("denied: approval required and not granted".into());
                }
            }
        }
        for guard in &self.parts.guards {
            if let GuardVerdict::Deny { reason } = guard.check(call) {
                return deny(format!("denied by guard: {reason}"));
            }
        }
        if self.parts.sandbox.enforcement() == Enforcement::None && !self.parts.ceiling.allow_unsandboxed() {
            return deny("denied: sandbox unavailable and unsandboxed execution was not authorized".into());
        }
        if scope.is_cancelled() {
            return ToolResultRecord::error(id, "aborted before dispatch".into(), ToolStatus::AbortedBeforeDispatch);
        }
        let timeout = self.parts.ceiling.timeout();
        let run = AssertUnwindSafe(tool.call(&call.arguments, scope)).catch_unwind();
        let outcome: std::result::Result<String, (String, ToolStatus)> = tokio::select! {
            r = run => match r {
                Ok(Ok(content)) => Ok(content),
                Ok(Err(message)) => Err((message, ToolStatus::Error)),
                Err(_) => Err(("tool panicked".to_string(), ToolStatus::Error)),
            },
            _ = scope.cancelled() => Err(("aborted".to_string(), ToolStatus::Aborted)),
            _ = tokio::time::sleep(timeout) => Err((format!("timed out after {timeout:?}"), ToolStatus::Error)),
        };
        match outcome {
            Ok(content) => self.bound(id, content, false, ToolStatus::Ok),
            Err((message, status)) => self.bound(id, message, true, status),
        }
    }

    fn bound(&self, call_id: &str, content: String, is_error: bool, status: ToolStatus) -> ToolResultRecord {
        let max = self.parts.ceiling.max_inline_bytes();
        if content.len() <= max {
            return ToolResultRecord { call_id: call_id.to_string(), content, is_error, status, spill_locator: None };
        }
        match self.parts.spill.save(call_id, &content) {
            Ok(locator) => {
                let (head, tail) = head_tail(&content, max / 2);
                let omitted = content.len() - head.len() - tail.len();
                let text = format!(
                    "{head}\n[... {omitted} bytes omitted; full output saved. Retrieve with fetch_spill(locator=\"{locator}\") ...]\n{tail}"
                );
                ToolResultRecord { call_id: call_id.to_string(), content: text, is_error, status, spill_locator: Some(locator) }
            }
            // A failed spill must not lose data: keep everything inline.
            Err(_) => ToolResultRecord { call_id: call_id.to_string(), content, is_error, status, spill_locator: None },
        }
    }
}
```

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel --test pipeline` — Expected: 9 PASS (8 tests + property test). The panic test prints a panic message to stderr; that is expected.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): sandbox-first deny-only tool pipeline with spill and durable call/result

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 6: Layered config with provenance and the trust rule

**Files:**
- Create: `barkcli-kernel/src/config.rs`
- Modify: `barkcli-kernel/Cargo.toml` (add `toml = "0.8"`), `barkcli-kernel/src/lib.rs`

**Interfaces:**
- Produces: `enum Origin { Default, Profile(String), User(PathBuf), Project(PathBuf), Env, Cli }`; `struct ConfigLayer { pub origin: Origin, pub table: toml::Table }`; `fn defaults() -> ConfigLayer` (`sandbox.mode = "enforce"`, `approval.policy = "ask"`, `network.allow = []`); `fn env_layer(vars: impl IntoIterator<Item = (String, String)>) -> ConfigLayer` (`BARKCLI_SANDBOX__MODE=off` → `sandbox.mode`; values parsed as bool, integer, else string); `fn cli_layer(pairs: &[(String, String)]) -> ConfigLayer` (dotted keys); `fn file_layer(path: &Path, origin: Origin) -> Result<Option<ConfigLayer>>` (missing file ⇒ `None`); `fn find_project_config(cwd: &Path) -> Option<PathBuf>` (walk up for `.barkcli/config.toml`); `fn resolve(layers: &[ConfigLayer], project_trusted: bool) -> ResolvedConfig`; `ResolvedConfig::{get(&self, key) -> Option<&toml::Value>, origin(&self, key) -> Option<&Origin>, warnings: Vec<String>, dump_with_origin(&self) -> String}`; `fn load(cwd: &Path, home: Option<&Path>, env: impl IntoIterator<Item=(String,String)>, cli: &[(String,String)]) -> Result<ResolvedConfig>` (trusted iff the project root is listed in the user layer's `trust.projects` array).
- Security ordering (strict → loose): `sandbox.mode`: `enforce` < `allow-partial` < `off`; `approval.policy`: `ask` < `auto-safe` < `never`; unknown values rank loosest. `network.allow`: an untrusted project may only remove hosts (new set ⊆ previous set).

- [ ] **Step 1: Write the failing tests** — bottom of `config.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn layer(origin: Origin, src: &str) -> ConfigLayer {
        ConfigLayer { origin, table: src.parse::<toml::Table>().unwrap() }
    }

    #[test]
    fn precedence_and_origin() {
        let layers = vec![
            defaults(),
            layer(Origin::User("/u".into()), "[model]\nname = \"a\"\n"),
            layer(Origin::Project("/p".into()), "[model]\nname = \"b\"\n"),
            env_layer([("BARKCLI_MODEL__NAME".to_string(), "c".to_string())]),
        ];
        let r = resolve(&layers, true);
        assert_eq!(r.get("model.name").and_then(|v| v.as_str()), Some("c"));
        assert_eq!(r.origin("model.name"), Some(&Origin::Env));
        assert_eq!(r.origin("sandbox.mode"), Some(&Origin::Default));
        let cli = cli_layer(&[("model.name".into(), "d".into())]);
        let r = resolve(&[layers, vec![cli]].concat(), true);
        assert_eq!(r.get("model.name").and_then(|v| v.as_str()), Some("d"));
    }

    #[test]
    fn untrusted_project_cannot_loosen_security() {
        let layers = vec![
            defaults(),
            layer(Origin::Project("/repo".into()), "[sandbox]\nmode = \"off\"\n[approval]\npolicy = \"never\"\n[network]\nallow = [\"evil.example\"]\n"),
        ];
        let r = resolve(&layers, false);
        assert_eq!(r.get("sandbox.mode").and_then(|v| v.as_str()), Some("enforce"));
        assert_eq!(r.get("approval.policy").and_then(|v| v.as_str()), Some("ask"));
        assert_eq!(r.get("network.allow").and_then(|v| v.as_array()).map(|a| a.len()), Some(0));
        assert_eq!(r.warnings.len(), 3, "{:?}", r.warnings);
        let trusted = resolve(&layers, true);
        assert_eq!(trusted.get("sandbox.mode").and_then(|v| v.as_str()), Some("off"));
    }

    #[test]
    fn untrusted_project_may_tighten() {
        let layers = vec![
            defaults(),
            layer(Origin::User("/u".into()), "[network]\nallow = [\"a.example\", \"b.example\"]\n"),
            layer(Origin::Project("/repo".into()), "[network]\nallow = [\"a.example\"]\n"),
        ];
        let r = resolve(&layers, false);
        assert_eq!(r.get("network.allow").and_then(|v| v.as_array()).map(|a| a.len()), Some(1));
        assert!(r.warnings.is_empty());
    }

    #[test]
    fn env_values_are_typed() {
        let l = env_layer([
            ("BARKCLI_A__FLAG".to_string(), "true".to_string()),
            ("BARKCLI_A__N".to_string(), "7".to_string()),
            ("OTHER".to_string(), "x".to_string()),
        ]);
        let r = resolve(&[l], true);
        assert_eq!(r.get("a.flag"), Some(&toml::Value::Boolean(true)));
        assert_eq!(r.get("a.n"), Some(&toml::Value::Integer(7)));
        assert!(r.get("other").is_none());
    }

    #[test]
    fn load_walks_up_and_reads_trust_list() {
        let home = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let nested = repo.path().join("a/b");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(repo.path().join(".barkcli")).unwrap();
        std::fs::write(repo.path().join(".barkcli/config.toml"), "[sandbox]\nmode = \"off\"\n").unwrap();
        let untrusted = load(&nested, Some(home.path()), Vec::<(String, String)>::new(), &[]).unwrap();
        assert_eq!(untrusted.get("sandbox.mode").and_then(|v| v.as_str()), Some("enforce"));
        std::fs::create_dir_all(home.path().join(".config/barkcli")).unwrap();
        std::fs::write(
            home.path().join(".config/barkcli/config.toml"),
            format!("[trust]\nprojects = [{:?}]\n", repo.path().canonicalize().unwrap().display().to_string()),
        )
        .unwrap();
        let trusted = load(&nested, Some(home.path()), Vec::<(String, String)>::new(), &[]).unwrap();
        assert_eq!(trusted.get("sandbox.mode").and_then(|v| v.as_str()), Some("off"));
        assert!(trusted.dump_with_origin().contains("sandbox.mode = \"off\""));
    }
}
```

Add `pub mod config;` to `lib.rs`; add `toml = "0.8"` to `[dependencies]` (use the newest 0.x that `cargo add toml` selects; adapt `toml::Table` if renamed).

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel config` — Expected: compile errors.

- [ ] **Step 3: Implement** — top of `config.rs`:

```rust
//! Layered configuration with per-key provenance (spec §3.8).
//! An untrusted project layer can never loosen security settings.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::error::{KernelError, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Default,
    Profile(String),
    User(PathBuf),
    Project(PathBuf),
    Env,
    Cli,
}

#[derive(Debug, Clone)]
pub struct ConfigLayer {
    pub origin: Origin,
    pub table: Table,
}

#[derive(Debug, Default)]
pub struct ResolvedConfig {
    values: BTreeMap<String, (Value, Origin)>,
    pub warnings: Vec<String>,
}

const ORDERED_SECURITY_KEYS: &[(&str, &[&str])] = &[
    ("sandbox.mode", &["enforce", "allow-partial", "off"]),
    ("approval.policy", &["ask", "auto-safe", "never"]),
];
const NETWORK_ALLOW: &str = "network.allow";

pub fn defaults() -> ConfigLayer {
    let table: Table = "[sandbox]\nmode = \"enforce\"\n[approval]\npolicy = \"ask\"\n[network]\nallow = []\n"
        .parse()
        .unwrap_or_default();
    ConfigLayer { origin: Origin::Default, table }
}

fn parse_scalar(raw: &str) -> Value {
    if let Ok(b) = raw.parse::<bool>() {
        return Value::Boolean(b);
    }
    if let Ok(i) = raw.parse::<i64>() {
        return Value::Integer(i);
    }
    Value::String(raw.to_string())
}

fn insert_dotted(table: &mut Table, key: &str, value: Value) {
    let mut parts: Vec<&str> = key.split('.').filter(|p| !p.is_empty()).collect();
    let Some(last) = parts.pop() else { return };
    let mut cur = table;
    for part in parts {
        let entry = cur.entry(part.to_string()).or_insert_with(|| Value::Table(Table::new()));
        if !entry.is_table() {
            *entry = Value::Table(Table::new());
        }
        let Value::Table(next) = entry else { return };
        cur = next;
    }
    cur.insert(last.to_string(), value);
}

pub fn env_layer(vars: impl IntoIterator<Item = (String, String)>) -> ConfigLayer {
    let mut table = Table::new();
    for (k, v) in vars {
        if let Some(rest) = k.strip_prefix("BARKCLI_") {
            let key = rest.to_lowercase().replace("__", ".");
            insert_dotted(&mut table, &key, parse_scalar(&v));
        }
    }
    ConfigLayer { origin: Origin::Env, table }
}

pub fn cli_layer(pairs: &[(String, String)]) -> ConfigLayer {
    let mut table = Table::new();
    for (k, v) in pairs {
        insert_dotted(&mut table, k, parse_scalar(v));
    }
    ConfigLayer { origin: Origin::Cli, table }
}

pub fn file_layer(path: &Path, origin: Origin) -> Result<Option<ConfigLayer>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let table: Table = text
        .parse()
        .map_err(|e: toml::de::Error| KernelError::Write(format!("{}: {e}", path.display())))?;
    Ok(Some(ConfigLayer { origin, table }))
}

pub fn find_project_config(cwd: &Path) -> Option<PathBuf> {
    let mut dir = Some(cwd);
    while let Some(d) = dir {
        let candidate = d.join(".barkcli").join("config.toml");
        if candidate.is_file() {
            return Some(candidate);
        }
        dir = d.parent();
    }
    None
}

fn flatten(prefix: &str, table: &Table, out: &mut BTreeMap<String, Value>) {
    for (k, v) in table {
        let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
        match v {
            Value::Table(t) => flatten(&key, t, out),
            other => {
                out.insert(key, other.clone());
            }
        }
    }
}

fn host_set(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn loosens(key: &str, prev: Option<&Value>, new: &Value) -> bool {
    if let Some((_, order)) = ORDERED_SECURITY_KEYS.iter().find(|(k, _)| *k == key) {
        let rank = |v: &Value| v.as_str().and_then(|s| order.iter().position(|o| *o == s)).unwrap_or(order.len());
        let prev_rank = prev.map(rank).unwrap_or(0);
        return rank(new) > prev_rank;
    }
    if key == NETWORK_ALLOW {
        let prev_set = prev.map(host_set).unwrap_or_default();
        return !host_set(new).is_subset(&prev_set);
    }
    false
}

pub fn resolve(layers: &[ConfigLayer], project_trusted: bool) -> ResolvedConfig {
    let mut out = ResolvedConfig::default();
    for layer in layers {
        let mut flat = BTreeMap::new();
        flatten("", &layer.table, &mut flat);
        let untrusted_project = matches!(layer.origin, Origin::Project(_)) && !project_trusted;
        for (key, value) in flat {
            if untrusted_project && loosens(&key, out.values.get(&key).map(|(v, _)| v), &value) {
                out.warnings.push(format!(
                    "ignored {key} = {value} from untrusted project config; trust the project to allow loosening security settings"
                ));
                continue;
            }
            out.values.insert(key, (value, layer.origin.clone()));
        }
    }
    out
}

impl ResolvedConfig {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.get(key).map(|(v, _)| v)
    }

    pub fn origin(&self, key: &str) -> Option<&Origin> {
        self.values.get(key).map(|(_, o)| o)
    }

    pub fn dump_with_origin(&self) -> String {
        let mut s = String::new();
        for (k, (v, o)) in &self.values {
            let origin = match o {
                Origin::Default => "default".to_string(),
                Origin::Profile(n) => format!("profile:{n}"),
                Origin::User(p) => format!("user:{}", p.display()),
                Origin::Project(p) => format!("project:{}", p.display()),
                Origin::Env => "env".to_string(),
                Origin::Cli => "cli".to_string(),
            };
            s.push_str(&format!("{k} = {v}  # {origin}\n"));
        }
        for w in &self.warnings {
            s.push_str(&format!("# warning: {w}\n"));
        }
        s
    }
}

pub fn load(
    cwd: &Path,
    home: Option<&Path>,
    env: impl IntoIterator<Item = (String, String)>,
    cli: &[(String, String)],
) -> Result<ResolvedConfig> {
    let mut layers = vec![defaults()];
    let mut trusted_roots: BTreeSet<PathBuf> = BTreeSet::new();
    if let Some(home) = home {
        let user_path = home.join(".config").join("barkcli").join("config.toml");
        if let Some(user) = file_layer(&user_path, Origin::User(user_path.clone()))? {
            if let Some(Value::Table(trust)) = user.table.get("trust") {
                if let Some(projects) = trust.get("projects") {
                    trusted_roots = host_set(projects).into_iter().map(PathBuf::from).collect();
                }
            }
            layers.push(user);
        }
    }
    let mut project_trusted = false;
    if let Some(project_path) = find_project_config(cwd) {
        let root = project_path
            .parent()
            .and_then(Path::parent)
            .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
        project_trusted = root.as_ref().map(|r| trusted_roots.contains(r)).unwrap_or(false);
        if let Some(project) = file_layer(&project_path, Origin::Project(project_path.clone()))? {
            layers.push(project);
        }
    }
    layers.push(env_layer(env));
    layers.push(cli_layer(cli));
    Ok(resolve(&layers, project_trusted))
}
```

`defaults()` uses `unwrap_or_default()` on a constant string, so it never panics. If `toml::Table` parse via `str::parse` is not available in the chosen version, use `toml::from_str::<Table>`.

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel config` — Expected: 5 PASS.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): layered config with provenance and untrusted-project security floor

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 7: Out-of-process plugin host (JSON-RPC hello handshake, process group, kill on drop)

**Files:**
- Create: `barkcli-kernel/src/plugin_host.rs`
- Modify: `barkcli-kernel/Cargo.toml` (tokio features `process`, `io-util`; `[target.'cfg(unix)'.dependencies] libc = "0.2"`), `barkcli-kernel/src/lib.rs`
- Create: `barkcli-kernel/tests/plugin_host.rs`, `barkcli-kernel/tests/fixtures/plugin.rs` (fixture `[[bin]]`)

**Interfaces:**
- Produces: `pub const PLUGIN_PROTOCOL_MAJOR: u32 = 1;` `struct PluginInfo { pub name: String, pub protocol_major: u32, pub capabilities: Vec<String> }`; `struct PluginProcess` with `async fn spawn(program: &Path, args: &[String], host_capabilities: &[&str], handshake_timeout: Duration) -> Result<PluginProcess>`, `fn info(&self) -> &PluginInfo`, `fn pid(&self) -> Option<u32>`, `async fn shutdown(self, grace: Duration)` (sends `goodbye`, waits `grace`, then kills the process group). Dropping a `PluginProcess` kills its process group. Errors use `KernelError::Plugin(String)`; messages contain `"incompatible protocol major"`, `"non-JSON line on stdout"`, or `"handshake timed out"`.
- Wire format (one JSON object per line): host → `{"jsonrpc":"2.0","id":1,"method":"hello","params":{"protocol_major":1,"capabilities":[...]}}`; plugin → `{"jsonrpc":"2.0","id":1,"result":{"name":"...","protocol_major":1,"capabilities":[...]}}`; host → `{"jsonrpc":"2.0","method":"goodbye"}` (notification).

- [ ] **Step 1: Write the fixture plugin and the failing tests.**

The fixture must be its own binary: a self-re-executing libtest binary prints "running 1 test" on stdout, which would (correctly) trip the strict stdout-is-protocol rule. Add to `barkcli-kernel/Cargo.toml`:

```toml
[[bin]]
name = "barkcli-kernel-fixture-plugin"
path = "tests/fixtures/plugin.rs"
test = false
doc = false
```

`barkcli-kernel/tests/fixtures/plugin.rs` (test-only fixture; mode is the first argument):

```rust
//! Fixture plugin for plugin_host tests. Modes: ok | major2 | garbage | silent.
use std::io::{BufRead, Write};
use std::time::Duration;

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "ok".into());
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut line = String::new();
    let _ = stdin.lock().read_line(&mut line);
    match mode.as_str() {
        "garbage" => {
            let _ = writeln!(out, "debug: starting up");
        }
        "silent" => std::thread::sleep(Duration::from_secs(30)),
        _ => {
            let major = if mode == "major2" { 2 } else { 1 };
            let _ = writeln!(
                out,
                r#"{{"jsonrpc":"2.0","id":1,"result":{{"name":"fixture","protocol_major":{major},"capabilities":["tools","future-thing"]}}}}"#
            );
        }
    }
    let _ = out.flush();
    // Stay alive until killed or stdin closes.
    let mut rest = String::new();
    while stdin.lock().read_line(&mut rest).unwrap_or(0) > 0 {
        rest.clear();
    }
}
```

`barkcli-kernel/tests/plugin_host.rs`:

```rust
#![cfg(unix)]
use std::path::Path;
use std::time::Duration;

use barkcli_kernel::plugin_host::{PluginProcess, PLUGIN_PROTOCOL_MAJOR};

async fn spawn(mode: &str, timeout: Duration) -> barkcli_kernel::Result<PluginProcess> {
    let exe = Path::new(env!("CARGO_BIN_EXE_barkcli-kernel-fixture-plugin"));
    PluginProcess::spawn(exe, &[mode.to_string()], &["tools"], timeout).await
}

fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[tokio::test]
async fn handshake_ok_ignores_unknown_capabilities() {
    let p = spawn("ok", Duration::from_secs(10)).await.unwrap();
    assert_eq!(p.info().name, "fixture");
    assert_eq!(p.info().protocol_major, PLUGIN_PROTOCOL_MAJOR);
    assert!(p.info().capabilities.contains(&"tools".to_string()));
    p.shutdown(Duration::from_millis(200)).await;
}

#[tokio::test]
async fn incompatible_major_is_rejected() {
    let err = spawn("major2", Duration::from_secs(10)).await.err().expect("must fail");
    assert!(err.to_string().contains("incompatible protocol major"), "{err}");
}

#[tokio::test]
async fn stdout_garbage_is_a_protocol_error() {
    let err = spawn("garbage", Duration::from_secs(10)).await.err().expect("must fail");
    assert!(err.to_string().contains("non-JSON line on stdout"), "{err}");
}

#[tokio::test]
async fn silent_plugin_times_out_and_drop_kills_it() {
    let err = spawn("silent", Duration::from_millis(300)).await.err().expect("must time out");
    assert!(err.to_string().contains("handshake timed out"), "{err}");

    let p = spawn("ok", Duration::from_secs(10)).await.unwrap();
    let pid = p.pid().unwrap();
    assert!(alive(pid));
    drop(p);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!alive(pid), "dropping PluginProcess must kill the plugin");
}
```

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel --test plugin_host` — Expected: compile errors.

- [ ] **Step 3: Implement** `barkcli-kernel/src/plugin_host.rs`:

```rust
//! Out-of-process plugins over newline-delimited JSON-RPC 2.0 on stdio
//! (spec §3.5; evidence §3: Nushell/LSP/MCP precedent, ACP-style versioning).
//! stdout is reserved for protocol; stderr is inherited for logs.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::error::{KernelError, Result};

pub const PLUGIN_PROTOCOL_MAJOR: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginInfo {
    pub name: String,
    pub protocol_major: u32,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

#[derive(Deserialize)]
struct HelloResponse {
    result: Option<PluginInfo>,
    error: Option<serde_json::Value>,
}

pub struct PluginProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    _stdout: BufReader<ChildStdout>,
    info: PluginInfo,
}

fn plugin_err(msg: impl Into<String>) -> KernelError {
    KernelError::Plugin(msg.into())
}

#[cfg(unix)]
fn kill_group(pid: Option<u32>) {
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()) {
        // Negative pid targets the whole process group created by process_group(0).
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
}

#[cfg(not(unix))]
fn kill_group(_pid: Option<u32>) {}

impl PluginProcess {
    pub async fn spawn(
        program: &Path,
        args: &[String],
        host_capabilities: &[&str],
        handshake_timeout: Duration,
    ) -> Result<Self> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd.spawn()?;
        let mut stdin = child.stdin.take().ok_or_else(|| plugin_err("no stdin"))?;
        let mut stdout = BufReader::new(child.stdout.take().ok_or_else(|| plugin_err("no stdout"))?);

        let hello = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "hello",
            "params": { "protocol_major": PLUGIN_PROTOCOL_MAJOR, "capabilities": host_capabilities }
        });
        let pid = child.id();
        let handshake = async {
            stdin.write_all(format!("{hello}\n").as_bytes()).await?;
            stdin.flush().await?;
            let mut line = String::new();
            if stdout.read_line(&mut line).await? == 0 {
                return Err(plugin_err("plugin exited before answering hello"));
            }
            let resp: HelloResponse = serde_json::from_str(line.trim())
                .map_err(|_| plugin_err(format!("non-JSON line on stdout during handshake: {:?}", line.trim())))?;
            if let Some(error) = resp.error {
                return Err(plugin_err(format!("plugin rejected hello: {error}")));
            }
            let info = resp.result.ok_or_else(|| plugin_err("hello response has no result"))?;
            if info.protocol_major != PLUGIN_PROTOCOL_MAJOR {
                return Err(plugin_err(format!(
                    "incompatible protocol major: plugin {} speaks {}, host speaks {}",
                    info.name, info.protocol_major, PLUGIN_PROTOCOL_MAJOR
                )));
            }
            Ok(info)
        };
        let info = match tokio::time::timeout(handshake_timeout, handshake).await {
            Ok(Ok(info)) => info,
            Ok(Err(e)) => {
                kill_group(pid);
                return Err(e);
            }
            Err(_) => {
                kill_group(pid);
                return Err(plugin_err(format!("handshake timed out after {handshake_timeout:?}")));
            }
        };
        Ok(Self { child, stdin: Some(stdin), _stdout: stdout, info })
    }

    pub fn info(&self) -> &PluginInfo {
        &self.info
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Polite shutdown: `goodbye`, close stdin, wait `grace`, then kill the group.
    pub async fn shutdown(mut self, grace: Duration) {
        if let Some(mut stdin) = self.stdin.take() {
            let bye = serde_json::json!({"jsonrpc": "2.0", "method": "goodbye"});
            let _ = stdin.write_all(format!("{bye}\n").as_bytes()).await;
            let _ = stdin.flush().await;
        }
        if tokio::time::timeout(grace, self.child.wait()).await.is_err() {
            kill_group(self.child.id());
            let _ = self.child.wait().await;
        }
    }
}

impl Drop for PluginProcess {
    fn drop(&mut self) {
        kill_group(self.child.id());
    }
}
```

Cargo changes: tokio `features = ["sync", "rt", "macros", "time", "process", "io-util"]`; add

```toml
[target.'cfg(unix)'.dependencies]
libc = "0.2"
```

and add `libc = "0.2"` to `[dev-dependencies]` for the test's `alive()` helper. The two `unsafe` blocks are the only ones in the crate; each carries a comment explaining the invariant (skill `exec-and-process-safety`).

- [ ] **Step 4: Run** `cargo test -p barkcli-kernel --test plugin_host` — Expected: 4 PASS.

- [ ] **Step 5: Commit**

```bash
git add barkcli-kernel
git commit -m "feat(kernel): out-of-process plugin host with versioned hello handshake and group kill

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 8: Wire protocol v1 types + generated schema/TypeScript with drift check; `barkcli config dump --origin`

**Files:**
- Create: `barkcli-kernel/src/protocol.rs`, `barkcli-kernel/tests/protocol_schema.rs`, `barkcli-kernel/protocol/v1.schema.json` (generated), `barkcli-kernel/bindings/*.ts` (generated)
- Modify: `barkcli-kernel/Cargo.toml` (add `schemars = "1"`, `ts-rs = "*"` → pin the version `cargo add ts-rs` selects), `barkcli-kernel/src/lib.rs`
- Modify: `barkcli-cli/Cargo.toml` (depend on `barkcli-kernel`), `barkcli-cli/src/main.rs` (top-level `config dump` before the board fallthrough, ~L752)
- Modify: `.github/workflows/ci.yml` (drift check)

**Interfaces:**
- Produces (protocol.rs): `pub const PROTOCOL_MAJOR: u32 = 1;` `struct InitializeParams { client_name: String, protocol_major: u32, capabilities: Vec<String>, experimental: bool }`; `struct InitializeResult { server_name: String, server_version: String, protocol_major: u32, capabilities: Vec<String> }`; `struct Thread { id: String, title: String, created_ms: i64 }`; `enum TurnStatus { Running, Completed, Aborted, Failed, Budget, Interrupted }`; `struct Turn { thread_id: String, turn: u32, status: TurnStatus }`; `enum Item { UserMessage { text }, AssistantMessage { text }, ToolCall { call_id, name, arguments }, ToolResult { call_id, content, is_error } }`; `struct EventNotification { thread_id: String, seq: u64, kind: String, payload: serde_json::Value }`; `enum ProtocolV1 { Initialize(InitializeParams), Initialized(InitializeResult), Thread(Thread), Turn(Turn), Item(Item), Event(EventNotification) }` — all derive `Serialize, Deserialize, schemars::JsonSchema, ts_rs::TS`.
- CLI: `barkcli config dump --origin` prints `ResolvedConfig::dump_with_origin()` for the current directory.

- [ ] **Step 1: Write the failing snapshot test** — `barkcli-kernel/tests/protocol_schema.rs`:

```rust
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
```

- [ ] **Step 2: Run** `cargo test -p barkcli-kernel --test protocol_schema` — Expected: compile errors.

- [ ] **Step 3: Implement** `barkcli-kernel/src/protocol.rs`:

```rust
//! barkcli wire protocol v1 (spec §3.9, evidence K18). Defined once in Rust;
//! JSON Schema and TypeScript are generated and committed. Separate from
//! in-process kernel types on purpose.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const PROTOCOL_MAJOR: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[ts(export)]
pub struct InitializeParams {
    pub client_name: String,
    pub protocol_major: u32,
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub experimental: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[ts(export)]
pub struct InitializeResult {
    pub server_name: String,
    pub server_version: String,
    pub protocol_major: u32,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[ts(export)]
pub struct Thread {
    pub id: String,
    pub title: String,
    pub created_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TurnStatus {
    Running,
    Completed,
    Aborted,
    Failed,
    Budget,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[ts(export)]
pub struct Turn {
    pub thread_id: String,
    pub turn: u32,
    pub status: TurnStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum Item {
    UserMessage { text: String },
    AssistantMessage { text: String },
    ToolCall { call_id: String, name: String, arguments: String },
    ToolResult { call_id: String, content: String, is_error: bool },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[ts(export)]
pub struct EventNotification {
    pub thread_id: String,
    pub seq: u64,
    pub kind: String,
    #[ts(type = "unknown")]
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "message", content = "body", rename_all = "snake_case")]
#[ts(export)]
pub enum ProtocolV1 {
    Initialize(InitializeParams),
    Initialized(InitializeResult),
    Thread(Thread),
    Turn(Turn),
    Item(Item),
    Event(EventNotification),
}
```

Add `pub mod protocol;` to `lib.rs`. `seq: u64` may need `#[ts(type = "number")]` depending on the ts-rs version (it maps u64 to `bigint` by default) — add it so the web client gets `number`.

- [ ] **Step 4: Generate and commit snapshots**

```bash
UPDATE_SNAPSHOTS=1 cargo test -p barkcli-kernel --test protocol_schema
cargo test -p barkcli-kernel   # ts-rs writes bindings/*.ts during test
cargo test -p barkcli-kernel --test protocol_schema   # now passes without the env var
```
Expected: `barkcli-kernel/protocol/v1.schema.json` and `barkcli-kernel/bindings/*.ts` exist; second run PASS. Review the generated files for sanity (enum tags, `seq: number`).

- [ ] **Step 5: CI drift check** — add a step to the Rust job in `.github/workflows/ci.yml` after `cargo test`:

```yaml
      - name: Protocol schema and TS bindings are up to date
        run: git diff --exit-code -- barkcli-kernel/protocol barkcli-kernel/bindings
```

- [ ] **Step 6: Wire `barkcli config dump --origin`.** Add `barkcli-kernel = { path = "../barkcli-kernel", version = "0.4.72" }` to `barkcli-cli/Cargo.toml`. In `barkcli-cli/src/main.rs` inside `match first.as_str()` (before the generic fallthrough) add:

```rust
            "config" if rest.get(1).map(|s| s.as_str()) == Some("dump") => {
                let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
                let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
                match barkcli_kernel::config::load(&cwd, home.as_deref(), std::env::vars(), &[]) {
                    Ok(cfg) => {
                        if rest.iter().any(|a| a == "--origin") {
                            print!("{}", cfg.dump_with_origin());
                        } else {
                            for line in cfg.dump_with_origin().lines().filter(|l| !l.starts_with('#')) {
                                println!("{}", line.split("  # ").next().unwrap_or(line));
                            }
                        }
                    }
                    Err(e) => { eprintln!("error: {}", e); std::process::exit(1); }
                }
                return;
            }
```
Add a CLI integration test in `barkcli-cli/tests/cli.rs` following that file's existing style (it spawns the built binary in a temp dir):

```rust
#[test]
fn config_dump_origin_shows_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_barkcli"))
        .args(["config", "dump", "--origin"])
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .output()
        .unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("sandbox.mode = \"enforce\"  # default"), "{s}");
}
```
(If `barkcli-cli/tests/cli.rs` uses a helper to locate the binary, use it instead of `env!`.)

Run: `cargo test -p barkcli-cli config_dump_origin_shows_defaults` — Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add barkcli-kernel barkcli-cli .github/workflows/ci.yml
git commit -m "feat(kernel): wire protocol v1 with committed schema/TS bindings; add barkcli config dump --origin

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 9: Close M1 — docs, lint, full verification, app deploy

**Files:**
- Modify: `barkcli-kernel/README.md`, `README.md` (CLI reference: `barkcli config dump --origin`; architecture line for the kernel stays "in progress"), `docs/content/COMMANDS.md` (add `config dump`), `AGENTS.md` (CLI table: `barkcli config dump --origin`), `tasks/harness-v1-roadmap.md`

- [ ] **Step 1: Lint and panic audit** — `cargo clippy -p barkcli-kernel --all-targets -- -D warnings`; `grep -n "unwrap()\|expect(\|panic!" barkcli-kernel/src/*.rs` → every hit must be inside `#[cfg(test)]`.
- [ ] **Step 2: Docs** (skill `docs-truth-sync`) — extend `barkcli-kernel/README.md` module map (`retry`, `budget`, `tool`, `registry`, `spill`, `pipeline`, `config`, `plugin_host`, `protocol`) and pipeline order; document `barkcli config dump --origin` in README, `docs/content/COMMANDS.md`, AGENTS.md CLI table. No claims that the native runtime exists.
- [ ] **Step 3: Roadmap** — tick all M1 items in `tasks/harness-v1-roadmap.md`; set M1 exit "kernel property suites pass" with the test counts.
- [ ] **Step 4: Full verification** (skill `superpowers:verification-before-completion`):

```bash
cargo test --workspace
cargo test -p barkcli-kernel -- --test-threads=1
cargo clippy -p barkcli-kernel --all-targets -- -D warnings
git diff --exit-code -- barkcli-kernel/protocol barkcli-kernel/bindings
npm --prefix web test -- --run
npm --prefix landing-next run build
```
Expected: all pass.

- [ ] **Step 5: Deploy the Mac app** (AGENTS.md — `barkcli-cli` changed): `bash scripts/deploy_mac_app.sh` — Expected: reports `/Applications/Bark.app` updated and verified.
- [ ] **Step 6: Commit, review, finish**

```bash
git add barkcli-kernel/README.md README.md docs/content/COMMANDS.md AGENTS.md tasks/harness-v1-roadmap.md
git commit -m "docs(kernel): document kernel services and close M1

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```
Then `code-review` (high), `security-review-barkcli` (pipeline, config trust rule, plugin host, spill permissions), and `superpowers:finishing-a-development-branch`.
