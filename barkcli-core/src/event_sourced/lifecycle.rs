//! Accepted vs Completed: the two-level state model.
//!
//! t3code's sharpest guarantee, adopted here: calling `accept` on a command
//! means *"the intent is durably committed"*, never *"the work finished"*.
//! This module models the two transitions as separate, separately-observable
//! facts so UI, CLI, and automation never mistake one for the other.
//!
//! ```text
//!   command ──► [Accepted] ──► (outbox effects run) ──► [Completed]
//!                   │                                        ▲
//!              receipt durably                      follow-up command
//!              committed                            (gate result, provider
//!                                                     exit, merge ack)
//! ```
//!
//! Two independent lifecycles use this vocabulary:
//!
//! 1. **Command receipt** ([`super::command::CommandReceipt::status`]):
//!    `Accepted` when events + outbox rows commit; `Completed` once the
//!    follow-up command confirms effects; `Rejected` when the pure
//!    orchestrator refuses the command.
//! 2. **Run lifecycle** ([`RunPhase`], a projection over run events):
//!    `Accepted` (turn committed, provider not yet started) is distinct
//!    from `Running` and from `Passed` (gate verified) -- exactly the
//!    separation the old `RunStatus::Passed`-on-ack conflation lacked.

use super::event::StoredEvent;
use super::EventSourcedError;

/// Execution lifecycle of one card run, folded from run events.
///
/// `Accepted` and `Passed` are deliberately far apart: between them lie
/// `Running` and `GatePending`, crossed only by follow-up commands carrying
/// externally-observed outcomes (provider exit, gate verdict).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunPhase {
    /// Nothing committed yet.
    #[default]
    Unknown,
    /// Intent committed; provider turn may not have started.
    Accepted,
    /// Provider process running.
    Running,
    /// Provider finished; gate verdict still owed.
    GatePending,
    /// Gate verified. Only this state authorizes a merge.
    Passed,
    /// Gate failed or provider errored.
    Failed,
    /// User interrupted the run.
    Interrupted,
    /// User cancelled before completion.
    Cancelled,
}

impl RunPhase {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Accepted => "accepted",
            Self::Running => "running",
            Self::GatePending => "gate_pending",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Passed | Self::Failed | Self::Interrupted | Self::Cancelled)
    }

    /// Terminal completion for receipts: a run whose phase is terminal may
    /// mark its originating command `Completed`.
    pub fn is_completed(&self) -> bool {
        self.is_terminal()
    }

    /// True if transitioning from `self` to `next` is a valid lifecycle move.
    /// Terminal phases (`Passed`, `Failed`, `Interrupted`, `Cancelled`) never
    /// allow outgoing transitions, preventing duplicate terminal transitions
    /// and out-of-order overwrites.
    pub fn can_transition_to(self, next: RunPhase) -> bool {
        match (self, next) {
            (Self::Unknown, Self::Accepted) => true,
            (
                Self::Accepted,
                Self::Running
                | Self::GatePending
                | Self::Passed
                | Self::Failed
                | Self::Interrupted
                | Self::Cancelled,
            ) => true,
            (
                Self::Running,
                Self::GatePending
                | Self::Passed
                | Self::Failed
                | Self::Interrupted
                | Self::Cancelled,
            ) => true,
            (
                Self::GatePending,
                Self::Passed | Self::Failed | Self::Interrupted | Self::Cancelled,
            ) => true,
            _ => false,
        }
    }

    /// Attempt to transition from `self` to `next`, returning a typed
    /// validation error on invalid or duplicate terminal transitions.
    pub fn transition(self, next: RunPhase) -> Result<RunPhase, EventSourcedError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(EventSourcedError::Validation(format!(
                "invalid run transition: {} -> {}",
                self.as_str(),
                next.as_str()
            )))
        }
    }
}

/// Execution lifecycle of an individual step within a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepPhase {
    #[default]
    Pending,
    Running,
    Passed,
    Failed,
    Skipped,
    Cancelled,
}

impl StepPhase {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(Self::Pending),
            "running" => Some(Self::Running),
            "passed" => Some(Self::Passed),
            "failed" => Some(Self::Failed),
            "skipped" => Some(Self::Skipped),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Passed | Self::Failed | Self::Skipped | Self::Cancelled)
    }

    /// Valid monotonic transitions for a step:
    /// `Pending -> Running | Skipped | Cancelled | Failed`
    /// `Running -> Passed | Failed | Cancelled`
    /// Terminal phases accept no further transitions.
    pub fn can_transition_to(self, next: StepPhase) -> bool {
        match (self, next) {
            (Self::Pending, Self::Running | Self::Skipped | Self::Cancelled | Self::Failed) => true,
            (Self::Running, Self::Passed | Self::Failed | Self::Cancelled) => true,
            _ => false,
        }
    }

    pub fn transition(self, next: StepPhase) -> Result<StepPhase, EventSourcedError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(EventSourcedError::Validation(format!(
                "invalid step transition: {} -> {}",
                self.as_str(),
                next.as_str()
            )))
        }
    }
}

/// Extract the target [`RunPhase`] implied by an event, if any.
pub(crate) fn event_target_run_phase(event_type: &str, payload: &serde_json::Value) -> Option<RunPhase> {
    match event_type {
        "run_accepted" => Some(RunPhase::Accepted),
        "run_started" => Some(RunPhase::Running),
        "run_completed" => {
            if payload.get("gate_passed").and_then(|value| value.as_bool()) == Some(true) {
                Some(RunPhase::Passed)
            } else {
                Some(RunPhase::GatePending)
            }
        }
        "gate_checked" => {
            if payload.get("passed").and_then(|value| value.as_bool()) == Some(true) {
                Some(RunPhase::Passed)
            } else {
                Some(RunPhase::Failed)
            }
        }
        "run_failed" => Some(RunPhase::Failed),
        "run_interrupted" => Some(RunPhase::Interrupted),
        "run_cancelled" => Some(RunPhase::Cancelled),
        _ => None,
    }
}

/// Fold run events into a [`RunPhase`]. Total, pure, and transition-guarded:
/// out-of-order or duplicate terminal events cannot overwrite a terminal phase.
pub fn phase_from_events(events: &[StoredEvent]) -> RunPhase {
    let mut phase = RunPhase::Unknown;
    for event in events {
        if let Some(next) = event_target_run_phase(&event.event_type, &event.payload) {
            if phase.can_transition_to(next) {
                phase = next;
            }
        }
    }
    phase
}

/// Fold events for a specific `run_id` into its [`RunPhase`].
pub fn run_phase_from_events(events: &[StoredEvent], run_id: &str) -> RunPhase {
    let mut phase = RunPhase::Unknown;
    for event in events {
        if event.payload.get("run_id").and_then(|v| v.as_str()) != Some(run_id) {
            continue;
        }
        if let Some(next) = event_target_run_phase(&event.event_type, &event.payload) {
            if phase.can_transition_to(next) {
                phase = next;
            }
        }
    }
    phase
}

/// Fold events for a specific `(run_id, step_id)` into its [`StepPhase`].
pub fn step_phase_from_events(events: &[StoredEvent], run_id: &str, step_id: &str) -> StepPhase {
    let mut phase = StepPhase::Pending;
    for event in events {
        if event.event_type != "step_transitioned" {
            continue;
        }
        if event.payload.get("run_id").and_then(|v| v.as_str()) != Some(run_id)
            || event.payload.get("step_id").and_then(|v| v.as_str()) != Some(step_id)
        {
            continue;
        }
        if let Some(next) = event
            .payload
            .get("to_phase")
            .and_then(|v| v.as_str())
            .and_then(StepPhase::from_str_opt)
        {
            if phase.can_transition_to(next) {
                phase = next;
            }
        }
    }
    phase
}

/// Guard: only [`RunPhase::Passed`] may authorize a merge. Centralized so no
/// caller re-derives the rule (the old `GateSummary.passed` boolean alone
/// never authorized a merge; this is the event-sourced equivalent).
pub fn merge_authorized(phase: RunPhase) -> bool {
    phase == RunPhase::Passed
}
