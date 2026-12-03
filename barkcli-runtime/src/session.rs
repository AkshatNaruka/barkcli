//! Native session: the turn/step loop (spec §4.2, §4.4). Everything the model
//! sees is rebuilt from the event log each step (K1, K2); tool calls go
//! through the kernel pipeline (K5, K9); retries are owned here (K12).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use barkcli_kernel::budget::{BudgetLedger, BudgetLimits, Price};
use barkcli_kernel::cancel::{CancelCause, CancelScope};
use barkcli_kernel::event::{CoreEvent, TurnEndReason, Usage};
use barkcli_kernel::log::EventLog;
use barkcli_kernel::pipeline::{PipelineParts, Policy, PolicyDecision, Sandbox, SessionCeiling, ToolPipeline};
use barkcli_kernel::recover;
use barkcli_kernel::registry::{Disposer, Registry};
use barkcli_kernel::retry::{RetryDecision, RetryPolicy};
use barkcli_kernel::spill::Spill;
use barkcli_kernel::tool::{Tool, ToolCall};
use barkcli_kernel::writer::LogWriter;
use barkcli_kernel::Result;

use crate::context::{self, ContextConfig};
use crate::history;
use crate::model::{ContentBlock, Effort, ModelRequest, ModelResponse, StopReason, ToolSpec};
use crate::provider::{Delta, Provider};
use crate::sandbox::OsSandbox;
use crate::tools::bash::BashTool;
use crate::tools::fs::{EditTool, ReadTool, WriteTool};
use crate::tools::plan::{PlanState, PlanTool};
use crate::tools::search::SearchTool;
use crate::tools::spill::FetchSpillTool;
use crate::tools::NativeTool;

/// Injected once per turn when the model first tries to finish (spec §4.4).
pub const VERIFY_NUDGE: &str = "Before you finish, verify your work: re-read the original task, confirm every required output exists with the expected content, and run the relevant tests or checks if any exist. If anything is missing or failing, fix it now. When everything is verified, reply with a short summary and stop.";
pub const CONTINUE_NUDGE: &str = "Your previous response was cut off by the output token limit. Continue exactly where you stopped.";

const TOOL_CEILING_TIMEOUT: Duration = Duration::from_secs(5 * 3600);
/// Steps without a plan update before the plan is recited again (logged).
pub const RECITE_EVERY: u32 = 8;
/// Continue-after-truncation nudges allowed per turn before ending with MaxTokens.
pub const MAX_CONTINUE_NUDGES: u32 = 3;
const MAX_INLINE_BYTES: usize = 30_000;

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub session_id: String,
    pub model: String,
    pub effort: Effort,
    pub max_tokens: u32,
    pub budget: BudgetLimits,
    pub verify_rounds: u32,
    pub retry: RetryPolicy,
    pub system_prompt: String,
    pub context: ContextConfig,
}

/// Native tools run with the sandbox confining them; the policy allows them.
pub struct AllowAll;

impl Policy for AllowAll {
    fn decide(&self, _call: &ToolCall) -> PolicyDecision {
        PolicyDecision::Allow
    }
}

/// The fixed tool set for a session plus the state the loop needs.
pub struct Toolset {
    pub root: PathBuf,
    pub registry: Arc<Registry>,
    pub specs: Vec<ToolSpec>,
    pub plan: PlanState,
    pub sandbox: Arc<OsSandbox>,
    pub spill_dir: PathBuf,
    pub allow_unsandboxed: bool,
    /// Frozen core-memory snapshot (taken once per session).
    pub memory: Option<crate::memory::Snapshot>,
    /// The session may hold untrusted external content (network access, no
    /// sandbox, or handed off from such a session).
    pub tainted: bool,
    _disposers: Vec<Disposer>,
}

impl Toolset {
    /// bash, read, edit, write, search, plan, fetch_spill — in that order.
    pub fn standard(root: PathBuf, sandbox: Arc<OsSandbox>, spill_dir: PathBuf, allow_unsandboxed: bool) -> Toolset {
        Self::standard_with_tmp(root, sandbox, spill_dir, allow_unsandboxed, None)
    }

    /// As [`Toolset::standard`], with the shell's `TMPDIR` set to `shell_tmp`.
    pub fn standard_with_tmp(root: PathBuf, sandbox: Arc<OsSandbox>, spill_dir: PathBuf, allow_unsandboxed: bool, shell_tmp: Option<PathBuf>) -> Toolset {
        let plan = PlanState::default();
        let mut bash = BashTool::new(root.clone(), Arc::clone(&sandbox));
        if let Some(dir) = shell_tmp {
            bash = bash.with_tmpdir(dir);
        }
        let tools: Vec<Arc<dyn NativeTool>> = vec![
            Arc::new(bash),
            Arc::new(ReadTool::new(root.clone())),
            Arc::new(EditTool::new(root.clone())),
            Arc::new(WriteTool::new(root.clone())),
            Arc::new(SearchTool::new(root.clone())),
            Arc::new(PlanTool::new(plan.clone())),
            Arc::new(FetchSpillTool::new(Arc::new(Spill::new(spill_dir.clone())))),
        ];
        let registry = Registry::new();
        let mut specs = Vec::new();
        let mut disposers = Vec::new();
        for t in tools {
            specs.push(t.spec());
            let as_tool: Arc<dyn Tool> = t;
            if let Ok(d) = registry.register(as_tool) {
                disposers.push(d);
            }
        }
        let tainted = sandbox.policy().network || sandbox.enforcement() == barkcli_kernel::pipeline::Enforcement::None;
        Toolset { root, registry, specs, plan, sandbox, spill_dir, allow_unsandboxed, memory: None, tainted, _disposers: disposers }
    }

    /// Add project memory (`memory`, `memory_search`) and freeze its snapshot
    /// for this session. `external` = the session can reach the network.
    pub fn with_memory(mut self, db: PathBuf, writer: LogWriter, session: String, external: bool) -> Toolset {
        let external = external || self.tainted;
        self.tainted = external;
        let snapshot = crate::memory::MemoryStore::load(&db, &self.root).map(|s| s.snapshot()).ok();
        let tools: Vec<Arc<dyn NativeTool>> = vec![
            Arc::new(crate::memory::MemoryTool::new(db.clone(), self.root.clone(), writer, session.clone(), external)),
            Arc::new(crate::memory::MemorySearchTool::new(db, self.root.clone(), session)),
        ];
        for t in tools {
            self.specs.push(t.spec());
            let as_tool: Arc<dyn Tool> = t;
            if let Ok(d) = self.registry.register(as_tool) {
                self._disposers.push(d);
            }
        }
        self.memory = snapshot;
        self
    }
}

#[derive(Clone, Default)]
pub struct SteerHandle(Arc<Mutex<VecDeque<String>>>);

impl SteerHandle {
    /// Delivered as a user message at the next step boundary.
    pub fn send(&self, text: impl Into<String>) {
        if let Ok(mut q) = self.0.lock() {
            q.push_back(text.into());
        }
    }

    fn drain(&self) -> Vec<String> {
        self.0.lock().map(|mut q| q.drain(..).collect()).unwrap_or_default()
    }
}

/// Running totals for one turn.
#[derive(Debug, Clone, Default)]
struct Tally {
    steps: u32,
    usage: Usage,
    cost: f64,
    final_text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TurnOutcome {
    pub reason: TurnEndReason,
    pub steps: u32,
    pub usage: Usage,
    pub cost_usd: f64,
    pub final_text: String,
}

pub struct NativeSession {
    cfg: SessionConfig,
    provider: Arc<dyn Provider>,
    writer: LogWriter,
    db: PathBuf,
    pipeline: ToolPipeline,
    tools: Toolset,
    steer: SteerHandle,
    price: Option<Price>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn jitter_unit() -> f64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    f64::from(nanos % 1_000) / 1_000.0
}

fn text_of(blocks: &[ContentBlock]) -> String {
    blocks
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}

impl NativeSession {
    pub fn new(mut cfg: SessionConfig, provider: Arc<dyn Provider>, writer: LogWriter, db: PathBuf, tools: Toolset) -> Self {
        if let Some(snap) = tools.memory.as_ref().filter(|s| !s.rendered.is_empty()) {
            cfg.system_prompt.push_str("\n\nProject memory from earlier sessions:\n");
            cfg.system_prompt.push_str(&crate::history::untrusted_block("project-memory", &snap.rendered));
        }
        let sandbox: Arc<dyn Sandbox> = tools.sandbox.clone();
        let pipeline = ToolPipeline::new(PipelineParts {
            registry: Arc::clone(&tools.registry),
            policy: Arc::new(AllowAll),
            approver: None,
            guards: vec![],
            sandbox,
            ceiling: SessionCeiling::new(None, tools.allow_unsandboxed, TOOL_CEILING_TIMEOUT, MAX_INLINE_BYTES),
            spill: Spill::new(tools.spill_dir.clone()),
            writer: writer.clone(),
            session: cfg.session_id.clone(),
        });
        Self { cfg, provider, writer, db, pipeline, tools, steer: SteerHandle::default(), price: None }
    }

    pub fn with_price(mut self, price: Price) -> Self {
        self.price = Some(price);
        self
    }

    pub fn steer_handle(&self) -> SteerHandle {
        self.steer.clone()
    }

    /// (loaded ids, stale ids) of the frozen memory snapshot.
    pub fn memory_disclosure(&self) -> (Vec<String>, Vec<String>) {
        self.tools.memory.as_ref().map(|s| (s.ids.clone(), s.stale.clone())).unwrap_or_default()
    }

    pub fn tool_specs(&self) -> &[ToolSpec] {
        &self.tools.specs
    }

    fn events(&self) -> Result<Vec<barkcli_kernel::event::Event>> {
        match EventLog::open_read_only(&self.db) {
            Ok(log) => log.read(&self.cfg.session_id, 0, usize::MAX),
            Err(_) => Ok(Vec::new()),
        }
    }

    async fn append(&self, ev: CoreEvent) -> Result<()> {
        self.writer.append(self.cfg.session_id.clone(), vec![ev.to_new()?]).await?;
        Ok(())
    }

    /// Close anything a crash left open (storage never repairs — K8).
    pub async fn recover(&self) -> Result<usize> {
        let closers = recover::closers(&self.events()?)?;
        let n = closers.len();
        if n > 0 {
            self.writer.append(self.cfg.session_id.clone(), closers).await?;
        }
        Ok(n)
    }

    fn next_turn(&self, events: &[barkcli_kernel::event::Event]) -> u32 {
        events
            .iter()
            .filter_map(|e| match CoreEvent::decode(e) {
                Ok(Some(CoreEvent::TurnStart { turn })) => Some(turn),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1
    }

    /// Apply the pressure ladder before a request: log a `context/mask` epoch
    /// and, if still too large, a `compaction/summary` epoch. Returns the
    /// (possibly updated) events.
    async fn manage_context(&self, mut events: Vec<barkcli_kernel::event::Event>, scope: &CancelScope, budget: &BudgetLedger, tally: &mut (Usage, f64)) -> Result<Vec<barkcli_kernel::event::Event>> {
        let cc = self.cfg.context;
        let estimate = context::estimate_tokens(&history::rebuild(&events)?);
        if estimate <= cc.mask_trigger_tokens && estimate <= cc.compact_trigger_tokens {
            return Ok(events);
        }
        let Some(cut) = context::boundary(&events, cc.keep_recent_steps) else { return Ok(events) };
        let last = context::last_epoch(&events);
        if cut <= last || (last > 0 && context::steps_after(&events, last) < cc.keep_recent_steps.saturating_add(cc.min_steps_between_epochs)) {
            return Ok(events);
        }
        if estimate > cc.mask_trigger_tokens {
            self.append(CoreEvent::ContextMask { upto_seq: cut, keep_recent_steps: cc.keep_recent_steps as u32, reason: format!("estimated {estimate} tokens > {}", cc.mask_trigger_tokens) }).await?;
            events = self.events()?;
        }
        let estimate = context::estimate_tokens(&history::rebuild(&events)?);
        if estimate > cc.compact_trigger_tokens && budget.check().is_none() {
            // Summarize only what the summary will replace (events up to the cut).
            let upto: Vec<barkcli_kernel::event::Event> = events.iter().filter(|e| e.seq <= cut).cloned().collect();
            if let Some((summary, used)) = self.summarize(&upto, scope).await {
                let spend = self.price.map(|p| p.cost(&used)).unwrap_or(0.0);
                budget.charge(&used, spend);
                tally.0.input_uncached += used.input_uncached;
                tally.0.input_cached += used.input_cached;
                tally.0.output += used.output;
                tally.1 += spend;
                self.append(CoreEvent::CompactionSummary { upto_seq: cut, summary, model: self.cfg.model.clone(), usage: Some(used) }).await?;
                events = self.events()?;
            }
        }
        Ok(events)
    }

    /// One tool-less, thinking-off request for a summary; `None` on any failure
    /// (the loop then continues with masking only).
    async fn summarize(&self, events: &[barkcli_kernel::event::Event], scope: &CancelScope) -> Option<(String, Usage)> {
        let mut messages = history::rebuild(events).ok()?;
        match messages.last_mut() {
            Some(last) if last.role == crate::model::Role::User => last.content.push(ContentBlock::Text { text: context::SUMMARY_REQUEST.into() }),
            _ => messages.push(crate::model::Message { role: crate::model::Role::User, content: vec![ContentBlock::Text { text: context::SUMMARY_REQUEST.into() }] }),
        }
        // Tools are declared (providers reject tool blocks without them) but
        // may not be called.
        let req = ModelRequest {
            model: self.cfg.model.clone(),
            system: self.cfg.system_prompt.clone(),
            messages,
            tools: self.tools.specs.clone(),
            max_tokens: 4_096,
            effort: Effort::Off,
            allow_tools: false,
        };
        let mut sink = |_d: Delta| {};
        let resp = tokio::select! {
            r = self.provider.complete(&req, &mut sink) => r.ok()?,
            _ = scope.cancelled() => return None,
        };
        let text = text_of(&resp.content);
        if text.trim().is_empty() { None } else { Some((text, resp.usage)) }
    }

    /// Build the opening prompt for a fresh session that takes over from
    /// `old_session`: original task, an LLM summary of the old session and its
    /// last plan, then the new instruction (fresh-thread handoff, spec §5.1).
    pub async fn handoff_prompt(&self, old_session: &str, new_task: &str, scope: &CancelScope) -> Result<String> {
        let old = match EventLog::open_read_only(&self.db) {
            Ok(log) => log.read(old_session, 0, usize::MAX)?,
            Err(e) => return Err(e),
        };
        let task = old.iter().find_map(|e| match CoreEvent::decode(e) {
            Ok(Some(CoreEvent::UserMessage { text })) => Some(text),
            _ => None,
        });
        let plan_names: std::collections::HashSet<String> = old
            .iter()
            .filter_map(|e| match CoreEvent::decode(e) {
                Ok(Some(CoreEvent::ToolCall { call_id, name, .. })) if name == "plan" => Some(call_id),
                _ => None,
            })
            .collect();
        let plan = old.iter().rev().find_map(|e| match CoreEvent::decode(e) {
            Ok(Some(CoreEvent::ToolResult { call_id, content, is_error: false, .. })) if plan_names.contains(&call_id) => Some(content),
            _ => None,
        });
        let summary = self.summarize(&old, scope).await.map(|(t, _)| t).unwrap_or_else(|| "(summary unavailable)".into());
        let mut prompt = String::new();
        if let Some(task) = task {
            prompt.push_str(&format!("Original task:\n{task}\n\n"));
        }
        prompt.push_str(&format!("You are continuing work from a previous session ({old_session}).\n{}\n\n", crate::history::untrusted_summary(&summary)));
        if let Some(plan) = plan {
            prompt.push_str(&format!("Last plan from that session:\n{}\n\n", crate::history::untrusted_block("previous-plan", &plan)));
        }
        prompt.push_str(&format!("New instruction:\n{new_task}"));
        Ok(prompt)
    }

    /// Requests are append-only between context epochs: nothing volatile is
    /// added to a historical message at request time (cache stability).
    fn build_request(&self, events: &[barkcli_kernel::event::Event]) -> Result<ModelRequest> {
        let messages = history::rebuild(events)?;
        Ok(ModelRequest {
            model: self.cfg.model.clone(),
            system: self.cfg.system_prompt.clone(),
            messages,
            tools: self.tools.specs.clone(),
            max_tokens: self.cfg.max_tokens,
            effort: self.cfg.effort,
            allow_tools: true,
        })
    }

    async fn finish(&self, turn: u32, step_open: Option<u32>, reason: TurnEndReason, t: Tally) -> Result<TurnOutcome> {
        if let Some(step) = step_open {
            self.append(CoreEvent::StepEnd { turn, step }).await?;
        }
        self.append(CoreEvent::TurnEnd { turn, reason: reason.clone() }).await?;
        Ok(TurnOutcome { reason, steps: t.steps, usage: t.usage, cost_usd: t.cost, final_text: t.final_text })
    }

    /// Call the provider once per attempt; retries and their events live here.
    async fn call_model(&self, req: &ModelRequest, scope: &CancelScope) -> std::result::Result<ModelResponse, std::result::Result<TurnEndReason, barkcli_kernel::KernelError>> {
        let mut retry_number = 0u32;
        loop {
            let mut sink = |_d: Delta| {};
            let result = tokio::select! {
                r = self.provider.complete(req, &mut sink) => r,
                _ = scope.cancelled() => return Err(Ok(TurnEndReason::Aborted { cause: scope.cause().unwrap_or(CancelCause::User) })),
            };
            match result {
                Ok(resp) => return Ok(resp),
                Err(failure) => {
                    retry_number += 1;
                    match self.cfg.retry.decide(retry_number, &failure, jitter_unit()) {
                        RetryDecision::Retry { delay } => {
                            let ev = CoreEvent::LlmRetry { attempt: retry_number, delay_ms: u64::try_from(delay.as_millis()).unwrap_or(u64::MAX), failure };
                            if let Err(e) = self.append(ev).await {
                                return Err(Err(e));
                            }
                            tokio::select! {
                                _ = tokio::time::sleep(delay) => {}
                                _ = scope.cancelled() => return Err(Ok(TurnEndReason::Aborted { cause: scope.cause().unwrap_or(CancelCause::User) })),
                            }
                        }
                        RetryDecision::GiveUp => {
                            return Err(Ok(TurnEndReason::Error { message: format!("{:?}: {}", failure.code, failure.message) }));
                        }
                    }
                }
            }
        }
    }

    pub async fn run_turn(&mut self, prompt: &str, scope: &CancelScope) -> Result<TurnOutcome> {
        let events = self.events()?;
        let turn = self.next_turn(&events);
        if !events.iter().any(|e| e.kind == "session/start") {
            // Allowlist marker: only sessions that start offline are ever surfaced
            // to other sessions by memory_search.
            let profile = if self.tools.tainted { "native-network" } else { "native-offline" };
            self.append(CoreEvent::SessionStart { cwd: self.tools.root.display().to_string(), profile: profile.into() }).await?;
        }
        if self.tools.tainted {
            // Recorded on every tainted run, so continuing an offline session
            // with network access taints it from then on.
            self.writer
                .append(self.cfg.session_id.clone(), vec![barkcli_kernel::event::NewEvent::plugin("taint", "network", 1, serde_json::json!({}))])
                .await?;
        }
        self.append(CoreEvent::TurnStart { turn }).await?;
        self.append(CoreEvent::UserMessage { text: prompt.to_string() }).await?;
        let budget = BudgetLedger::root(self.cfg.budget);
        let mut usage = Usage::default();
        let mut cost = 0.0;
        let mut steps = 0u32;
        let mut verify_left = self.cfg.verify_rounds;
        let mut final_text = String::new();
        let mut since_plan = 0u32;
        let mut continues = 0u32;
        let system_hash = sha256_hex(self.cfg.system_prompt.as_bytes());
        let tools_hash = sha256_hex(serde_json::to_string(&self.tools.specs).unwrap_or_default().as_bytes());
        loop {
            if scope.is_cancelled() {
                let cause = scope.cause().unwrap_or(CancelCause::User);
                return self.finish(turn, None, TurnEndReason::Aborted { cause }, Tally { steps, usage, cost, final_text }).await;
            }
            if budget.check().is_some() {
                return self.finish(turn, None, TurnEndReason::Budget, Tally { steps, usage, cost, final_text }).await;
            }
            for text in self.steer.drain() {
                self.append(CoreEvent::UserMessage { text }).await?;
            }
            steps += 1;
            let step = steps;
            self.append(CoreEvent::StepStart { turn, step }).await?;
            self.append(CoreEvent::RequestHeader {
                model: self.cfg.model.clone(),
                effort: self.cfg.effort.as_str().to_string(),
                system_hash: system_hash.clone(),
                tools_hash: tools_hash.clone(),
            })
            .await?;
            let mut spent = (usage, cost);
            let events = self.manage_context(self.events()?, scope, &budget, &mut spent).await?;
            (usage, cost) = spent;
            let req = self.build_request(&events)?;
            let resp = match self.call_model(&req, scope).await {
                Ok(r) => r,
                Err(Ok(reason)) => return self.finish(turn, Some(step), reason, Tally { steps, usage, cost, final_text }).await,
                Err(Err(e)) => return Err(e),
            };
            usage.input_uncached += resp.usage.input_uncached;
            usage.input_cached += resp.usage.input_cached;
            usage.output += resp.usage.output;
            let step_cost = self.price.map(|p| p.cost(&resp.usage)).unwrap_or(0.0);
            cost += step_cost;
            budget.charge(&resp.usage, step_cost);
            let text = text_of(&resp.content);
            if !text.is_empty() {
                final_text = text.clone();
            }
            self.append(CoreEvent::AssistantAttempt {
                turn,
                step,
                request_id: resp.request_id.clone(),
                text,
                usage: Some(resp.usage),
                content: serde_json::to_value(&resp.content).unwrap_or_default(),
                stop_reason: Some(resp.stop_reason.as_str().to_string()),
            })
            .await?;
            let calls: Vec<ToolCall> = resp
                .content
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::ToolUse { id, name, input } => Some(ToolCall { call_id: id.clone(), name: name.clone(), arguments: input.clone() }),
                    _ => None,
                })
                .collect();
            for call in &calls {
                self.pipeline.call(call.clone(), scope).await?;
            }
            if calls.iter().any(|c| c.name == "plan") {
                since_plan = 0;
            } else if !calls.is_empty() {
                since_plan += 1;
                let plan = self.tools.plan.render();
                if since_plan >= RECITE_EVERY && !plan.is_empty() {
                    // Logged, so it becomes stable history (merges into the tool-result turn).
                    self.append(CoreEvent::UserMessage { text: format!("<plan>\n{plan}</plan>") }).await?;
                    since_plan = 0;
                }
            }
            self.append(CoreEvent::StepEnd { turn, step }).await?;
            if !calls.is_empty() {
                continue;
            }
            match resp.stop_reason {
                StopReason::MaxTokens if continues >= MAX_CONTINUE_NUDGES => {
                    return self.finish(turn, None, TurnEndReason::MaxTokens, Tally { steps, usage, cost, final_text }).await;
                }
                StopReason::MaxTokens => {
                    continues += 1;
                    self.append(CoreEvent::UserMessage { text: CONTINUE_NUDGE.into() }).await?;
                }
                StopReason::Refusal => return self.finish(turn, None, TurnEndReason::Blocked, Tally { steps, usage, cost, final_text }).await,
                _ if verify_left > 0 => {
                    verify_left -= 1;
                    self.append(CoreEvent::UserMessage { text: VERIFY_NUDGE.into() }).await?;
                }
                _ => return self.finish(turn, None, TurnEndReason::Completed, Tally { steps, usage, cost, final_text }).await,
            }
        }
    }
}
