//! Deterministic lifecycle hooks (blueprint P1.3 layer 2).
//!
//! A hook can block an action *before* it executes. The four events mirror the
//! Claude Code lifecycle: `PreToolUse`, `WorktreeCreate`, `SubagentStop`,
//! `Stop`. Hook results are typed receipts, not log strings.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::policy::{Decision, Policy};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HookEvent {
    PreToolUse,
    WorktreeCreate,
    SubagentStop,
    Stop,
}

impl HookEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PreToolUse => "PreToolUse",
            Self::WorktreeCreate => "WorktreeCreate",
            Self::SubagentStop => "SubagentStop",
            Self::Stop => "Stop",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookContext {
    pub event: HookEvent,
    /// Shell command or tool name being attempted.
    pub command: String,
    /// Paths the action would touch.
    #[serde(default)]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookResult {
    pub event: HookEvent,
    pub blocked: bool,
    pub reason: Option<String>,
    pub checked_at: DateTime<Utc>,
}

/// Runs policy checks for lifecycle events.
pub struct HookRunner {
    policy: Policy,
}

impl HookRunner {
    pub fn new(policy: Policy) -> Self {
        Self { policy }
    }

    pub fn run(&self, context: &HookContext) -> HookResult {
        let decision = self.policy.decide(&context.command);
        let blocked = decision == Decision::Deny
            || (context.event == HookEvent::PreToolUse
                && context
                    .paths
                    .iter()
                    .any(|path| self.policy.readonly_paths.iter().any(|ro| path.starts_with(ro))));
        HookResult {
            event: context.event,
            blocked,
            reason: if blocked {
                Some(format!(
                    "{} blocked by sandbox policy for `{}`",
                    context.event.as_str(),
                    context.command
                ))
            } else {
                None
            },
            checked_at: Utc::now(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pre_tool_use_blocks_denied_command_and_readonly_paths() {
        let policy = Policy {
            default: "allow".into(),
            allow: vec![],
            deny: vec!["rm -rf".into()],
            readonly_paths: vec!["tests/".into()],
        };
        let runner = HookRunner::new(policy);
        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "rm -rf /tmp/x".into(),
                paths: vec![],
            })
            .blocked);
        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "vim tests/test.rs".into(),
                paths: vec!["tests/test.rs".into()],
            })
            .blocked);
        assert!(!runner
            .run(&HookContext {
                event: HookEvent::Stop,
                command: "done".into(),
                paths: vec!["tests/test.rs".into()],
            })
            .blocked);
    }
}
