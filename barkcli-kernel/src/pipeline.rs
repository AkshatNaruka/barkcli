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
    allow_partial: bool,
    timeout: Duration,
    max_inline_bytes: usize,
}

impl SessionCeiling {
    pub fn new(allowed_tools: Option<BTreeSet<String>>, allow_unsandboxed: bool, timeout: Duration, max_inline_bytes: usize) -> Self {
        Self { allowed_tools, allow_unsandboxed, allow_partial: false, timeout, max_inline_bytes: max_inline_bytes.max(64) }
    }
    /// Builder used while constructing the ceiling (maps `sandbox.mode = "allow-partial"`).
    /// The pipeline takes ownership, so this cannot loosen a running session.
    pub fn with_partial_allowed(mut self, allowed: bool) -> Self {
        self.allow_partial = allowed;
        self
    }
    pub fn allow_partial(&self) -> bool {
        self.allow_partial || self.allow_unsandboxed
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
        let Some((tool, inflight)) = self.parts.registry.get(&call.name) else {
            return deny(format!("unknown tool '{}'", call.name));
        };
        match self.parts.policy.decide(call) {
            PolicyDecision::Allow => {}
            PolicyDecision::Deny { reason } => return deny(format!("denied by policy: {reason}")),
            PolicyDecision::Ask => {
                let Some(approver) = &self.parts.approver else {
                    return deny("denied: approval required and not granted".into());
                };
                // An approval that never comes is a denial (spec §3.4).
                let approved = tokio::select! {
                    v = approver.approve(call) => v,
                    _ = scope.cancelled() => {
                        return ToolResultRecord::error(id, "aborted before dispatch".into(), ToolStatus::AbortedBeforeDispatch);
                    }
                    _ = inflight.scope().cancelled() => {
                        return ToolResultRecord::error(id, "aborted before dispatch: tool unloaded".into(), ToolStatus::AbortedBeforeDispatch);
                    }
                    _ = tokio::time::sleep(self.parts.ceiling.timeout()) => false,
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
        match self.parts.sandbox.enforcement() {
            Enforcement::None if !self.parts.ceiling.allow_unsandboxed() => {
                return deny("denied: sandbox unavailable and unsandboxed execution was not authorized".into());
            }
            Enforcement::Partial if !self.parts.ceiling.allow_partial() => {
                return deny("denied: sandbox enforcement is only partial and sandbox.mode does not allow partial".into());
            }
            _ => {}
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
            _ = inflight.scope().cancelled() => Err(("aborted: tool unloaded".to_string(), ToolStatus::Aborted)),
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
